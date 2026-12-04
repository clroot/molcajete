//! Off-thread video encoder worker with latest-wins input coalescing.
//!
//! Session loops call [`VideoWorker::submit`] during `Display::flush` without
//! blocking on `ffmpeg`, `VideoToolbox`, or `OpenH264`. If the worker is still
//! encoding an earlier frame when a new frame arrives, pending input updates
//! coalesce into the single waiting slot (merging dirty rectangles so no pixel
//! change or key-frame request is lost) while already-encoded outputs remain
//! strictly ordered in the output queue.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use molcajete_protocol::video::VideoCodec;
use tokio::sync::Notify;

use crate::video::{DirtyRect, EncodedFrame, VideoEncoder, VideoError};

pub(super) struct EncodeOutput {
    pub result: Result<EncodedFrame, VideoError>,
    pub encode_time: Duration,
    pub started: Instant,
    pub timestamp_ms: u32,
    pub moving: bool,
    pub pixels: u64,
}

enum FramePatch {
    Full(Vec<u8>),
    Rects(Vec<(DirtyRect, Vec<u8>)>),
}

struct EncodeJob {
    patch: FramePatch,
    force_key: bool,
    started: Instant,
    timestamp_ms: u32,
    moving: bool,
    pixels: u64,
}

struct WorkerState {
    pending: Option<EncodeJob>,
    live_bitrate: Option<u32>,
    recycled: Option<Vec<u8>>,
    closed: bool,
}

pub(super) struct VideoWorker {
    state: Arc<(Mutex<WorkerState>, Condvar)>,
    outputs: Arc<Mutex<VecDeque<EncodeOutput>>>,
    notify: Arc<Notify>,
    codec: VideoCodec,
    live_bitrate: bool,
    width: usize,
    height: usize,
    _handle: Option<JoinHandle<()>>,
}

impl VideoWorker {
    pub(super) fn spawn(encoder: Box<dyn VideoEncoder>, width: u32, height: u32) -> Self {
        let codec = encoder.codec();
        let live_bitrate = encoder.supports_live_bitrate();
        let state = Arc::new((
            Mutex::new(WorkerState {
                pending: None,
                live_bitrate: None,
                recycled: None,
                closed: false,
            }),
            Condvar::new(),
        ));
        let outputs = Arc::new(Mutex::new(VecDeque::new()));
        let notify = Arc::new(Notify::new());

        let w_state = Arc::clone(&state);
        let w_outputs = Arc::clone(&outputs);
        let w_notify = Arc::clone(&notify);
        let (w, h) = (width as usize, height as usize);
        let handle = thread::Builder::new()
            .name("video-encode".into())
            .spawn(move || worker_loop(encoder, w, h, w_state, w_outputs, w_notify))
            .expect("spawn video-encode thread");

        Self {
            state,
            outputs,
            notify,
            codec,
            live_bitrate,
            width: w,
            height: h,
            _handle: Some(handle),
        }
    }

    pub(super) fn codec(&self) -> VideoCodec {
        self.codec
    }

    pub(super) fn supports_live_bitrate(&self) -> bool {
        self.live_bitrate
    }

    pub(super) fn set_bitrate(&self, bitrate_kbps: u32) -> bool {
        if !self.live_bitrate {
            return false;
        }
        let (lock, cvar) = &*self.state;
        let mut guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
        guard.live_bitrate = Some(bitrate_kbps);
        cvar.notify_one();
        true
    }

    pub(super) fn notify(&self) -> Arc<Notify> {
        Arc::clone(&self.notify)
    }

    pub(super) fn drain_outputs(&self) -> VecDeque<EncodeOutput> {
        let mut out = self.outputs.lock().unwrap_or_else(PoisonError::into_inner);
        std::mem::take(&mut *out)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn submit(
        &self,
        frame_rgba: &[u8],
        dirty: Option<&[DirtyRect]>,
        force_key: bool,
        started: Instant,
        timestamp_ms: u32,
        moving: bool,
        pixels: u64,
    ) {
        let frame_bytes = self.width * self.height * 4;
        let use_rects = dirty.is_some_and(|rects| {
            !rects.is_empty()
                && rects
                    .iter()
                    .map(|r| r.w as usize * r.h as usize)
                    .sum::<usize>()
                    * 2
                    < self.width * self.height
        });

        let mut incoming = if use_rects {
            let rects = dirty.expect("checked above");
            let stride = self.width * 4;
            let patches = rects
                .iter()
                .map(|&r| {
                    let row_bytes = r.w as usize * 4;
                    let mut buf = Vec::with_capacity(row_bytes * r.h as usize);
                    for row in 0..r.h as usize {
                        let off = (r.y as usize + row) * stride + r.x as usize * 4;
                        buf.extend_from_slice(&frame_rgba[off..off + row_bytes]);
                    }
                    (r, buf)
                })
                .collect();
            FramePatch::Rects(patches)
        } else {
            let mut buf = {
                let (lock, _) = &*self.state;
                let mut guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
                guard.recycled.take().unwrap_or_default()
            };
            buf.resize(frame_bytes, 0);
            buf.copy_from_slice(frame_rgba);
            FramePatch::Full(buf)
        };

        let (lock, cvar) = &*self.state;
        let mut guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(old) = guard.pending.take() {
            let force_key = force_key || old.force_key;
            let moving = moving || old.moving;
            let patch = match (old.patch, &mut incoming) {
                (FramePatch::Full(old_buf), FramePatch::Full(_)) => {
                    if guard.recycled.is_none() {
                        guard.recycled = Some(old_buf);
                    }
                    incoming
                }
                (FramePatch::Rects(_), FramePatch::Full(_)) => incoming,
                (FramePatch::Full(mut old_buf), FramePatch::Rects(new_rects)) => {
                    let stride = self.width * 4;
                    for (rect, pix) in new_rects.drain(..) {
                        copy_rect_into(&mut old_buf, stride, rect, &pix);
                    }
                    FramePatch::Full(old_buf)
                }
                (FramePatch::Rects(mut old_rects), FramePatch::Rects(new_rects)) => {
                    old_rects.append(new_rects);
                    let total_bytes: usize = old_rects.iter().map(|(_, p)| p.len()).sum();
                    if total_bytes >= frame_bytes {
                        let mut buf = guard.recycled.take().unwrap_or_default();
                        buf.resize(frame_bytes, 0);
                        buf.copy_from_slice(frame_rgba);
                        FramePatch::Full(buf)
                    } else {
                        FramePatch::Rects(old_rects)
                    }
                }
            };
            guard.pending = Some(EncodeJob {
                patch,
                force_key,
                started,
                timestamp_ms,
                moving,
                pixels,
            });
        } else {
            guard.pending = Some(EncodeJob {
                patch: incoming,
                force_key,
                started,
                timestamp_ms,
                moving,
                pixels,
            });
        }
        cvar.notify_one();
    }
}

impl Drop for VideoWorker {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.state;
        let mut guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
        guard.closed = true;
        guard.pending = None;
        cvar.notify_all();
    }
}

fn copy_rect_into(dst: &mut [u8], dst_stride: usize, rect: DirtyRect, src: &[u8]) {
    let row_bytes = rect.w as usize * 4;
    for row in 0..rect.h as usize {
        let dst_off = (rect.y as usize + row) * dst_stride + rect.x as usize * 4;
        let src_off = row * row_bytes;
        dst[dst_off..dst_off + row_bytes].copy_from_slice(&src[src_off..src_off + row_bytes]);
    }
}

fn worker_loop(
    mut encoder: Box<dyn VideoEncoder>,
    width: usize,
    height: usize,
    state: Arc<(Mutex<WorkerState>, Condvar)>,
    outputs: Arc<Mutex<VecDeque<EncodeOutput>>>,
    notify: Arc<Notify>,
) {
    let frame_bytes = width * height * 4;
    let stride = width * 4;
    let mut rgba = Vec::new();
    let mut dirty_rects = Vec::new();
    let (lock, cvar) = &*state;

    loop {
        let (job, bitrate) = {
            let mut guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
            while !guard.closed && guard.pending.is_none() && guard.live_bitrate.is_none() {
                guard = cvar.wait(guard).unwrap_or_else(PoisonError::into_inner);
            }
            if guard.closed {
                return;
            }
            (guard.pending.take(), guard.live_bitrate.take())
        };

        if let Some(kbps) = bitrate {
            let _ = encoder.set_bitrate(kbps);
        }
        let Some(job) = job else {
            continue;
        };

        let dirty = match job.patch {
            FramePatch::Full(mut buf) => {
                std::mem::swap(&mut rgba, &mut buf);
                if buf.len() == frame_bytes {
                    let mut guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
                    if guard.recycled.is_none() {
                        guard.recycled = Some(buf);
                    }
                }
                None
            }
            FramePatch::Rects(rects) => {
                if rgba.len() != frame_bytes {
                    rgba.resize(frame_bytes, 0);
                }
                dirty_rects.clear();
                for (rect, pixels) in rects {
                    copy_rect_into(&mut rgba, stride, rect, &pixels);
                    dirty_rects.push(rect);
                }
                dirty_rects.sort_unstable_by_key(|r| (r.y, r.x, r.w, r.h));
                dirty_rects.dedup();
                Some(dirty_rects.as_slice())
            }
        };

        let start = Instant::now();
        let result = encoder.encode_dirty(&rgba, dirty, job.force_key);
        let encode_time = start.elapsed();
        let failed = result.is_err();
        {
            let mut out = outputs.lock().unwrap_or_else(PoisonError::into_inner);
            out.push_back(EncodeOutput {
                result,
                encode_time,
                started: job.started,
                timestamp_ms: job.timestamp_ms,
                moving: job.moving,
                pixels: job.pixels,
            });
        }
        notify.notify_one();
        if failed {
            return;
        }
    }
}
