//! Video mode for busy regions.
//!
//! Large, colourful areas that change continuously (video playback,
//! animations, 3D views) are expensive as images, even as JPEG. Once such an
//! area is found it is covered by a dedicated layer that receives a
//! compressed video stream (framed as described in `molcajete_protocol::video`),
//! and the area is left out of the normal image diff.
//!
//! The mirror of the default layer is not touched while the video plays, so
//! it keeps describing what the client's default layer holds underneath.
//! When the area calms down (or the busy area moves elsewhere), the video
//! layer is disposed and the default layer is brought up to date losslessly
//! in the same frame: the client never shows stale or lossy content for long.
//!
//! A user can ask for the whole screen instead ([`VideoMode::FullScreen`],
//! from the session menu): the video then covers the display as soon as it
//! moves, and restarts only when the display is resized.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use molcajete_protocol::video::{VideoCodec, encode_frame};
use molcajete_protocol::{InstructionBuilder, Status};
use tokio::sync::Notify;
use tracing::{debug, info, warn};

use super::video_worker::{EncodeOutput, VideoWorker};
use super::{Display, FlushStats, FormatStats, Rect, TILE};
use crate::io::Output;
use crate::video::{DirtyRect, EncoderConfig, VideoEncoder, VideoError};

/// Creates encoders for the codec chosen at connection time.
pub type EncoderFactory =
    Box<dyn FnMut(&EncoderConfig) -> Result<Box<dyn VideoEncoder>, VideoError> + Send>;

/// Layer covering the video area (above the default layer).
const VIDEO_LAYER: i32 = 1;
/// Stream carrying the video (image streams use 0..63, clipboard 100).
pub(super) const VIDEO_STREAM: i32 = 101;
/// Motion score at which a tile counts as busy. The score grows by one per
/// frame in which the tile had to be sent as pixels and halves every second,
/// so this is reached after ~0.3 s at 30 fps, ~0.6 s at 15 fps, and never
/// below ~6 updates per second.
pub(super) const MOTION_HOT: f32 = 8.0;
/// Motion score at which a tile counts as busy when it is part of a large
/// area. A remote server refreshes a large picture only a few times per
/// second (Windows sent a 7 MP player 2.4 times per second, in pieces), and
/// sent that often a tile settles near 3.5, far below [`MOTION_HOT`], while
/// every refresh costs megapixels of JPEG. This score is held from about 1.4
/// updates per second.
const MOTION_WARM: f32 = 2.0;
/// Busy tiles (≈ 0.5 MP) from which an area counts as large.
const LARGE_TILES: usize = 128;
/// How long a large area must stay busy before its video starts. A page
/// that is painted three times while it loads is as busy for a moment, but
/// not for this long.
const SUSTAINED: Duration = Duration::from_millis(1000);
/// Smallest busy area worth a video stream, in tiles (≈ 25k pixels).
const MIN_TILES: usize = 6;
/// Shortest side of a video. A strip (a taskbar animation, a progress bar)
/// is cheap as images, and hardware encoders refuse frames this flat:
/// VideoToolbox fails on 1216×96.
const MIN_SIDE: u32 = 3 * TILE;
/// Busy tiles must cover at least this share of their bounding box.
const MIN_DENSITY: f32 = 0.5;
/// Areas with fewer distinct colours (text, UI) are left to the lossless
/// encodings, which handle them better.
const MIN_COLORS: usize = 256;
/// The video ends after this long without changes.
const IDLE: Duration = Duration::from_millis(1000);
/// Frames in which the busy area must extend beyond the video before the
/// video is restarted over the new area.
const REGROW_FRAMES: u32 = 8;
/// Frames in which the busy area must not grow any further before the video
/// is restarted over it: a window that is still opening or being resized
/// would otherwise restart the stream every few frames.
const SETTLE_FRAMES: u32 = 10;
/// Frames after which the video is restarted over the busy area even if it
/// keeps growing (meanwhile, the part outside the video goes as images).
const MAX_OUTGROWN_FRAMES: u32 = 60;
/// Encoder errors after which video mode is given up for the session.
const MAX_FAILURES: u32 = 3;
/// Nominal frame rate given to rate control, which spends the bitrate per
/// frame: slower content uses fewer bits per second, and content the remote
/// server updates faster uses more. Frames are not held to this rate. They
/// follow the remote server's own, and a limit at about the rate of the
/// content merged a frame whenever two of the server's fell into one
/// interval, which showed as stutter (GH-116).
pub(super) const FPS: u32 = 30;
/// Target bits per pixel and frame for H.264; the other codecs reach the
/// same quality with fewer bits.
const H264_BITS_PER_PIXEL: f32 = 0.1;
const MIN_BITRATE_KBPS: u32 = 300;
const MAX_BITRATE_KBPS: u32 = 16_000;
/// Frames after which a video looks at how many of them its encoder left
/// out to hold the bitrate.
const SKIP_WINDOW: u32 = 30;
/// Share of skipped frames (one in this many) from which the bitrate is
/// raised: content that costs more than the area's bitrate allows (noise, a
/// terminal repainting colours) otherwise plays at a fraction of its frame
/// rate.
const SKIPPED_SHARE: u32 = 4;
/// The bitrate is doubled at most this many times, to 8 times what the
/// area's size asks for (and never beyond [`MAX_BITRATE_KBPS`]).
const MAX_RAISES: u32 = 3;
/// Tiles that must change in one frame for a full-screen video to start or
/// to count as still moving: a blinking caret or a clock (one or two tiles)
/// neither starts the stream nor keeps a settled screen lossy.
const FULL_SCREEN_MIN_TILES: usize = MIN_TILES;
/// Smoothed frame acknowledgement lag above which a pipelined client counts as
/// congested (`CONGESTION_UNACKED` frames in flight).
const CONGESTION_LAG: Duration = Duration::from_millis(120);
/// Lag above which congestion is severe and bitrate halves rather than steps
/// down by a third.
const SEVERE_LAG: Duration = Duration::from_millis(250);
/// Unacknowledged frames required alongside high lag to signal network
/// congestion (avoids reacting to a single idle RTT sample).
const CONGESTION_UNACKED: usize = 3;
/// Client `apply-us` interval above which client decoding itself is falling
/// behind.
const CONGESTION_APPLY: Duration = Duration::from_millis(50);
/// Consecutive congested video frames before lowering the bitrate.
const CONGESTION_FRAMES: u32 = 8;
/// Consecutive clean frames before stepping a lowered bitrate back up.
const RECOVERY_FRAMES: u32 = 30;
/// Lag below which a frame counts as clean for bitrate recovery.
const RECOVERY_LAG: Duration = Duration::from_millis(80);
/// Client apply time below which a frame counts as clean for bitrate recovery.
const RECOVERY_APPLY: Duration = Duration::from_millis(25);
/// Minimum interval between congestion-triggered bitrate drops.
const ADAPT_COOLDOWN: Duration = Duration::from_secs(2);
/// Minimum interval before stepping a lowered bitrate back up.
const RECOVERY_COOLDOWN: Duration = Duration::from_secs(4);

/// Result of draining completed frames from an off-thread [`VideoWorker`].
#[derive(Default, Debug)]
pub struct VideoDrain {
    pub stats: FlushStats,
    /// True when the video stream ended or restarted (e.g. worker error or
    /// encoder recreation) and the session should run a flush immediately.
    pub needs_flush: bool,
}

/// The client parameter (`argv`) that chooses the [`VideoMode`] during a
/// session, and the opcode of the instruction that tells the client which
/// mode is in use. Both are molcajete extensions: only a session with video
/// sends the instruction, and only a client that got it shows the choice.
pub const VIDEO_MODE: &str = "video-mode";

/// How a session finds what to send as video.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VideoMode {
    /// The largest busy area, once it qualifies (`auto`, the default).
    #[default]
    Auto,
    /// The whole display, as soon as enough of it moves (`full-screen`).
    FullScreen,
}

impl VideoMode {
    /// The mode named by a `video-mode` value; anything else (empty or
    /// unknown) is [`VideoMode::Auto`].
    pub fn from_param(value: Option<&str>) -> Self {
        match value.map(str::trim) {
            Some(v) if v.eq_ignore_ascii_case("full-screen") => Self::FullScreen,
            _ => Self::Auto,
        }
    }

    /// The `video-mode` value, also the `mode` label of the video metrics.
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::FullScreen => "full-screen",
        }
    }
}

// Encoders and the factory sit in a `Mutex` only to make `Display` `Sync`
// (sessions hold `&Display` across awaits); access is always through
// `&mut self` and `Mutex::get_mut`, which never locks.

pub(super) struct VideoSupport {
    /// Usable codecs, most preferred first, each with the largest frame (in
    /// pixels) its encoder handles in real time.
    pub(super) codecs: Vec<(VideoCodec, u64)>,
    factory: Mutex<EncoderFactory>,
    failures: u32,
    /// Since when a large area has been busy at [`MOTION_WARM`] without a
    /// pause.
    large_since: Option<Instant>,
    /// Whether the user asked for full-screen video. An encoder failure
    /// turns it off again (the client is told).
    full_screen: bool,
    /// Whether the client still has to be told the mode.
    announce: bool,
    /// The display size for which falling back to busy areas was last
    /// logged, so that it is logged once per size.
    too_large: Option<(u32, u32)>,
    /// Temporarily suppressed while MS-RDPEGFX H.264 passthrough owns the screen.
    suppressed: bool,
}

impl VideoSupport {
    /// The most preferred codec that can encode `pixels` in real time, or
    /// the fastest one if none can.
    fn codec_for(&self, pixels: u64) -> VideoCodec {
        self.codecs
            .iter()
            .find(|(_, max)| pixels <= *max)
            .or_else(|| self.codecs.iter().max_by_key(|(_, max)| *max))
            .map(|(codec, _)| *codec)
            .expect("at least one codec")
    }

    /// Whether some codec encodes `pixels` in real time.
    fn realtime(&self, pixels: u64) -> bool {
        self.codecs.iter().any(|(_, max)| pixels <= *max)
    }
}

enum VideoBackend {
    Sync(Mutex<Box<dyn VideoEncoder>>),
    Async(VideoWorker),
}

impl VideoBackend {
    fn codec(&self) -> VideoCodec {
        match self {
            Self::Sync(enc) => enc.lock().unwrap_or_else(|e| e.into_inner()).codec(),
            Self::Async(worker) => worker.codec(),
        }
    }

    fn supports_live_bitrate(&self) -> bool {
        match self {
            Self::Sync(enc) => enc
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .supports_live_bitrate(),
            Self::Async(worker) => worker.supports_live_bitrate(),
        }
    }

    fn set_bitrate(&mut self, bitrate_kbps: u32) -> bool {
        match self {
            Self::Sync(enc) => enc
                .get_mut()
                .unwrap_or_else(|e| e.into_inner())
                .set_bitrate(bitrate_kbps),
            Self::Async(worker) => worker.set_bitrate(bitrate_kbps),
        }
    }

    fn notify(&self) -> Option<Arc<Notify>> {
        match self {
            Self::Sync(_) => None,
            Self::Async(worker) => Some(worker.notify()),
        }
    }
}

pub(super) struct ActiveVideo {
    /// Screen area covered by the video layer (tile-aligned, clipped).
    pub(super) rect: Rect,
    /// Encoded size: `rect` rounded up to whole 16×16 macroblocks (the
    /// layer is as large; the part beyond the screen edge is never visible).
    width: u32,
    height: u32,
    backend: VideoBackend,
    /// Covers the whole display ([`VideoMode::FullScreen`]).
    full_screen: bool,
    started: Instant,
    last_change: Instant,
    /// The frame given to the encoder (RGBA at the encoded size, the
    /// padding repeating the last column and row). Kept up to date tile by
    /// tile, which also tells whether anything changed.
    frame: Vec<u8>,
    /// Consecutive frames in which the busy area extended beyond `rect`.
    outgrown: u32,
    /// Everything the busy area covered during those frames.
    outgrown_area: Option<Rect>,
    /// Consecutive frames in which `outgrown_area` did not grow.
    settled: u32,
    frames: u64,
    bytes: usize,
    /// How the encoder is set up (the bitrate as adapted so far).
    config: EncoderConfig,
    /// Initial bitrate chosen for this area and codec; congestion recovery
    /// climbs back up toward this ceiling.
    base_bitrate_kbps: u32,
    /// When the bitrate was last adjusted due to congestion or recovery.
    last_bitrate_change: Instant,
    /// Consecutive video frames observed under congestion.
    congested_frames: u32,
    /// Consecutive clean frames observed while below `base_bitrate_kbps`.
    clean_frames: u32,
    /// Whether the link/client is currently congested (blocks starvation raises).
    congested: bool,
    /// Times the bitrate was doubled due to encoder frame skips.
    raises: u32,
    /// Frames given to the encoder since the bitrate was last looked at,
    /// and those of them it left out.
    encoded: u32,
    skipped: u32,
    /// The next frame starts the stream anew.
    key_next: bool,
}

impl ActiveVideo {
    /// Counts a frame the encoder took (`skipped`: and left out); returns
    /// whether the bitrate should be raised, which is looked at once every
    /// [`SKIP_WINDOW`] frames.
    fn starved(&mut self, skipped: bool) -> bool {
        self.encoded += 1;
        self.skipped += u32::from(skipped);
        if self.encoded < SKIP_WINDOW {
            return false;
        }
        let starved = self.skipped * SKIPPED_SHARE >= self.encoded;
        self.encoded = 0;
        self.skipped = 0;
        starved && self.raises < MAX_RAISES && self.config.bitrate_kbps < MAX_BITRATE_KBPS
    }

    /// Records the busy area `candidate` of this frame; returns the area
    /// the video should be restarted over, if it should.
    ///
    /// The busy area has to extend beyond the video for [`REGROW_FRAMES`]
    /// and then stop growing for [`SETTLE_FRAMES`] (or keep extending
    /// beyond it for [`MAX_OUTGROWN_FRAMES`]). When it grew from the
    /// video, the new area is extended by as much again on the sides where
    /// it grew, so that a window that keeps growing needs fewer restarts.
    fn regrow(&mut self, candidate: Option<Rect>, screen: (u32, u32)) -> Option<Rect> {
        let Some(candidate) = candidate.filter(|c| !contains(&self.rect, c)) else {
            self.outgrown = 0;
            self.outgrown_area = None;
            self.settled = 0;
            return None;
        };
        self.outgrown += 1;
        match self.outgrown_area {
            Some(area) if contains(&area, &candidate) => self.settled += 1,
            Some(area) => {
                self.outgrown_area = Some(union(&area, &candidate));
                self.settled = 0;
            }
            None => {
                self.outgrown_area = Some(candidate);
                self.settled = 0;
            }
        }
        let due = (self.outgrown >= REGROW_FRAMES && self.settled >= SETTLE_FRAMES)
            || self.outgrown >= MAX_OUTGROWN_FRAMES;
        if !due {
            return None;
        }
        let area = self.outgrown_area.expect("set above");
        if !overlaps(&self.rect, &area) {
            // The busy area moved elsewhere.
            return Some(area);
        }
        let old = &self.rect;
        let left = area.x.saturating_sub(old.x.saturating_sub(area.x));
        let top = area.y.saturating_sub(old.y.saturating_sub(area.y));
        let right = area.right() + area.right().saturating_sub(old.right());
        let bottom = area.bottom() + area.bottom().saturating_sub(old.bottom());
        let (left, top) = (left / TILE * TILE, top / TILE * TILE);
        Some(Rect::new(left, top, right - left, bottom - top).clip(screen.0, screen.1))
    }
}

/// The smallest rectangle covering both.
fn union(a: &Rect, b: &Rect) -> Rect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    Rect::new(
        x,
        y,
        a.right().max(b.right()) - x,
        a.bottom().max(b.bottom()) - y,
    )
}

fn overlaps(a: &Rect, b: &Rect) -> bool {
    a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
}

fn bitrate_kbps(codec: VideoCodec, width: u32, height: u32) -> u32 {
    let factor = match codec {
        VideoCodec::H264 => 1.0,
        VideoCodec::H265 => 0.7,
        VideoCodec::Av1 => 0.6,
    };
    let bits = width as f32 * height as f32 * FPS as f32 * H264_BITS_PER_PIXEL * factor;
    ((bits / 1000.0) as u32).clamp(MIN_BITRATE_KBPS, MAX_BITRATE_KBPS)
}

fn contains(outer: &Rect, inner: &Rect) -> bool {
    outer.x <= inner.x
        && outer.y <= inner.y
        && outer.right() >= inner.right()
        && outer.bottom() >= inner.bottom()
}

impl Display {
    /// Enables video mode: busy areas are sent as video produced by
    /// encoders from `factory`, using the first of `codecs` (codec, largest
    /// frame in pixels it encodes in real time) that suits the area. Ignored
    /// for lossless sessions. The client is told at the next flush that it
    /// may ask for the whole screen ([`Display::set_video_mode`]).
    pub fn enable_video(&mut self, codecs: Vec<(VideoCodec, u64)>, factory: EncoderFactory) {
        if self.lossless || codecs.is_empty() {
            return;
        }
        self.video_support = Some(VideoSupport {
            codecs,
            factory: Mutex::new(factory),
            failures: 0,
            large_since: None,
            full_screen: false,
            announce: true,
            too_large: None,
            suppressed: false,
        });
    }

    /// Suppresses or restores [`Display`] video encoding. Used while
    /// MS-RDPEGFX H.264 passthrough drives the client display directly.
    pub fn set_video_suppressed(&mut self, suppressed: bool, out: &mut Output) {
        let Some(support) = &mut self.video_support else {
            return;
        };
        if support.suppressed == suppressed {
            return;
        }
        if suppressed {
            let was_announced = !support.announce;
            support.suppressed = true;
            self.stop_video(out);
            if was_announced {
                *out += &InstructionBuilder::new(VIDEO_MODE).str_arg("").finish();
            }
        } else {
            support.suppressed = false;
            support.announce = true;
        }
    }

    /// The video mode in use, if video is enabled.
    pub(crate) fn video_mode(&self) -> Option<VideoMode> {
        self.video_support
            .as_ref()
            .filter(|s| !s.suppressed)
            .map(|s| {
                if s.full_screen {
                    VideoMode::FullScreen
                } else {
                    VideoMode::Auto
                }
            })
    }

    /// Switches between busy areas and the whole screen, as the client
    /// asked (`argv video-mode`), and confirms the mode in use. Ignored
    /// when the session has no video: the client was never offered it.
    ///
    /// A full-screen video starts with the next frame that changes enough
    /// of the screen; one that runs ends at the next flush, which sends the
    /// screen again losslessly.
    pub fn set_video_mode(&mut self, mode: VideoMode, out: &mut Output) {
        let Some(support) = &mut self.video_support else {
            debug!(mode = mode.label(), "video mode asked for without video");
            return;
        };
        if support.suppressed {
            debug!(mode = mode.label(), "video mode asked for while suppressed");
            return;
        }
        support.full_screen = mode == VideoMode::FullScreen;
        support.too_large = None;
        info!(mode = mode.label(), "client changed the video mode");
        self.announce_video_mode(out);
    }

    /// Tells the client the video mode in use.
    fn announce_video_mode(&mut self, out: &mut Output) {
        let Some(mode) = self.video_mode() else {
            return;
        };
        if let Some(support) = &mut self.video_support {
            support.announce = false;
        }
        *out += &InstructionBuilder::new(VIDEO_MODE)
            .str_arg(mode.label())
            .finish();
    }

    /// Whether tile (`tx`, `ty`) lies inside the video area.
    pub(super) fn tile_in_video(&self, tx: u32, ty: u32) -> bool {
        self.video.as_ref().is_some_and(|v| {
            let (x, y) = (tx * TILE, ty * TILE);
            x >= v.rect.x && x < v.rect.right() && y >= v.rect.y && y < v.rect.bottom()
        })
    }

    /// When the video should be checked even if nothing else changes (to
    /// end it once the area is idle).
    pub(super) fn video_deadline(&self) -> Option<Instant> {
        let full_screen = self.video_support.as_ref().is_some_and(|s| s.full_screen);
        self.video.as_ref().map(|v| {
            if v.full_screen && !full_screen {
                // Full-screen video was turned off: end it now.
                Instant::now()
            } else {
                v.last_change + IDLE
            }
        })
    }

    /// Handles an `ack` from the client: an error for the video stream means
    /// the client cannot play it, so video mode is turned off for good.
    pub fn stream_ack(&mut self, stream: i32, status: Status, out: &mut Output) {
        if stream == VIDEO_STREAM && status.is_error() && self.video.is_some() {
            warn!(
                status = status.code(),
                "client rejected the video stream; video mode disabled"
            );
            self.disable_video(out);
        }
    }

    /// The largest group of adjoining tiles with a motion score of `score`
    /// or more: its bounding box (tile-aligned, clipped) and tile count.
    ///
    /// Only one group is looked at, so that something else moving on the
    /// screen (a taskbar animation under a player) neither stretches the
    /// box nor thins it out.
    fn busy_area(&self, score: f32) -> Option<(Rect, usize)> {
        let (cols, rows) = (self.tile_cols as usize, self.tile_rows as usize);
        let mut seen = vec![false; cols * rows];
        let mut stack = Vec::new();
        // (tile count, first column, first row, end column, end row)
        let mut best: Option<(usize, usize, usize, usize, usize)> = None;
        for start in 0..cols * rows {
            if seen[start] || self.motion[start] < score {
                continue;
            }
            seen[start] = true;
            stack.push(start);
            let (mut count, mut x0, mut y0, mut x1, mut y1) = (0, cols, rows, 0, 0);
            while let Some(i) = stack.pop() {
                let (tx, ty) = (i % cols, i / cols);
                count += 1;
                x0 = x0.min(tx);
                y0 = y0.min(ty);
                x1 = x1.max(tx + 1);
                y1 = y1.max(ty + 1);
                let neighbours = [
                    (tx > 0).then(|| i - 1),
                    (tx + 1 < cols).then(|| i + 1),
                    (ty > 0).then(|| i - cols),
                    (ty + 1 < rows).then(|| i + cols),
                ];
                for n in neighbours.into_iter().flatten() {
                    if !seen[n] && self.motion[n] >= score {
                        seen[n] = true;
                        stack.push(n);
                    }
                }
            }
            if best.is_none_or(|(most, ..)| count > most) {
                best = Some((count, x0, y0, x1, y1));
            }
        }
        let (count, x0, y0, x1, y1) = best?;
        let rect = Rect::new(
            x0 as u32 * TILE,
            y0 as u32 * TILE,
            (x1 - x0) as u32 * TILE,
            (y1 - y0) as u32 * TILE,
        )
        .clip(self.width, self.height);
        Some((rect, count))
    }

    /// The busy area at `score`, if it has `min_tiles` busy tiles and the
    /// shape and content of a video.
    fn video_area(&self, score: f32, min_tiles: usize) -> Option<Rect> {
        let (rect, count) = self.busy_area(score)?;
        let tiles = (rect.w.div_ceil(TILE) * rect.h.div_ceil(TILE)) as usize;
        if count < min_tiles || (count as f32) < MIN_DENSITY * tiles as f32 {
            return None;
        }
        if rect.w < MIN_SIDE || rect.h < MIN_SIDE {
            return None;
        }
        (self.sampled_colors(&rect) > MIN_COLORS).then_some(rect)
    }

    /// The whole display, when the session streams it as one video: the
    /// user asked for it, no encoder failed since, and some codec encodes
    /// the display in real time. A display too large for that falls back to
    /// busy areas until it is resized.
    fn full_screen(&mut self) -> Option<Rect> {
        let (width, height) = (self.width, self.height);
        let support = self.video_support.as_mut()?;
        if !support.full_screen || width == 0 || height == 0 {
            return None;
        }
        let pixels = width.next_multiple_of(16) as u64 * height.next_multiple_of(16) as u64;
        if !support.realtime(pixels) {
            if support.too_large != Some((width, height)) {
                support.too_large = Some((width, height));
                info!(
                    width,
                    height,
                    reason = "no real-time encoder for the display size",
                    "full-screen video falls back to busy areas"
                );
            }
            return None;
        }
        Some(Rect::new(0, 0, width, height))
    }

    /// Whether at least `min` touched tiles differ from what the client
    /// shows, so that a full-screen video is worth starting.
    fn tiles_changed(&self, min: usize) -> bool {
        let mut found = 0;
        for ty in 0..self.tile_rows {
            for tx in 0..self.tile_cols {
                if !self.dirty[(ty * self.tile_cols + tx) as usize] {
                    continue;
                }
                let tile =
                    Rect::new(tx * TILE, ty * TILE, TILE, TILE).clip(self.width, self.height);
                let differs = (tile.y..tile.bottom()).any(|y| {
                    self.segment(&self.pixels, y, tile.x, tile.right())
                        != self.segment(&self.sent, y, tile.x, tile.right())
                });
                if differs {
                    found += 1;
                    if found >= min {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// The busy area, if it qualifies for a video stream: at once when its
    /// tiles are sent many times per second, and after [`SUSTAINED`] when it
    /// is large and sent a few times per second.
    fn video_candidate(&mut self, now: Instant) -> Option<Rect> {
        let large = self.video_area(MOTION_WARM, LARGE_TILES);
        let support = self.video_support.as_mut()?;
        let since = match large {
            Some(_) => Some(*support.large_since.get_or_insert(now)),
            None => support.large_since.take(),
        };
        let sustained = since.is_some_and(|since| now >= since + SUSTAINED);
        // The large area contains the hot one wherever both exist.
        large
            .filter(|_| sustained)
            .or_else(|| self.video_area(MOTION_HOT, MIN_TILES))
    }

    /// Distinct colours among ~2048 pixels sampled evenly from `rect` (like
    /// `encode::color_complexity`, without copying the area out first).
    fn sampled_colors(&self, rect: &Rect) -> usize {
        let area = rect.area() as usize;
        let step = (area / 2048).max(1);
        let mut seen = std::collections::HashSet::with_capacity(512);
        for i in (0..area).step_by(step) {
            let x = rect.x + (i % rect.w as usize) as u32;
            let y = rect.y + (i / rect.w as usize) as u32;
            let p = self.segment(&self.pixels, y, x, x + 1);
            seen.insert([p[0], p[1], p[2]]);
            if seen.len() > MIN_COLORS {
                break;
            }
        }
        seen.len()
    }

    /// Starts, feeds or stops the video. Runs first in every flush; tiles
    /// inside the video area are then skipped by the image diff.
    pub(super) fn update_video(&mut self, out: &mut Output) -> FlushStats {
        let Some(support) = &self.video_support else {
            return FlushStats::default();
        };
        if support.suppressed {
            return FlushStats::default();
        }
        if support.announce {
            self.announce_video_mode(out);
        }
        let now = Instant::now();
        if let Some(screen) = self.full_screen() {
            return self.update_full_screen(screen, now, out);
        }
        if self.video.as_ref().is_some_and(|v| v.full_screen) {
            // Full-screen video was turned off, or the display is now too
            // large for it: busy areas from here on.
            self.stop_video(out);
            return FlushStats::default();
        }
        let candidate = self.video_candidate(now);

        let Some(active) = &mut self.video else {
            return match candidate {
                Some(rect) => self.start_video(rect, now, out),
                None => FlushStats::default(),
            };
        };
        if now >= active.last_change + IDLE {
            self.stop_video(out);
            return FlushStats::default();
        }
        #[cfg(test)]
        let regrow = if crate::video::LEGACY.get() {
            legacy_regrow(active, candidate)
        } else {
            active.regrow(candidate, (self.width, self.height))
        };
        #[cfg(not(test))]
        let regrow = active.regrow(candidate, (self.width, self.height));
        if let Some(rect) = regrow {
            // The busy area moved or grew: start over where it is now.
            self.stop_video(out);
            return self.start_video(rect, now, out);
        }
        self.video_frame(now, false, out)
    }

    /// Starts, feeds or stops a video over the whole display (`screen`).
    /// It starts once [`FULL_SCREEN_MIN_TILES`] tiles differ from what the
    /// client shows (at once after a resize that changed them), and ends after
    /// [`IDLE`] without such a frame, when the screen is sent again
    /// losslessly; smaller changes meanwhile still reach the video.
    fn update_full_screen(&mut self, screen: Rect, now: Instant, out: &mut Output) -> FlushStats {
        match &self.video {
            Some(active) if active.full_screen && active.rect == screen => {
                if now >= active.last_change + IDLE {
                    self.stop_video(out);
                    return FlushStats::default();
                }
                self.video_frame(now, false, out)
            }
            active => {
                if active.is_some() {
                    self.stop_video(out);
                }
                if self.tiles_changed(FULL_SCREEN_MIN_TILES) {
                    self.start_video(screen, now, out)
                } else {
                    FlushStats::default()
                }
            }
        }
    }

    fn start_video(&mut self, rect: Rect, now: Instant, out: &mut Output) -> FlushStats {
        let full_screen = self.full_screen() == Some(rect);
        let Some(support) = &mut self.video_support else {
            return FlushStats::default();
        };
        let mode = if full_screen {
            VideoMode::FullScreen
        } else {
            VideoMode::Auto
        };
        let (width, height) = (rect.w.next_multiple_of(16), rect.h.next_multiple_of(16));
        let codec = support.codec_for(width as u64 * height as u64);
        let config = EncoderConfig {
            codec,
            width,
            height,
            fps: FPS,
            bitrate_kbps: bitrate_kbps(codec, width, height),
        };
        let factory = support.factory.get_mut().unwrap_or_else(|e| e.into_inner());
        let encoder = match factory(&config) {
            Ok(encoder) => encoder,
            Err(err) => {
                self.video_failed(&err, out);
                return FlushStats::default();
            }
        };
        metrics::counter!(
            "molcajeted_video_streams_total",
            "codec" => super::metrics::codec_label(config.codec),
            "mode" => mode.label(),
        )
        .increment(1);
        info!(
            codec = ?config.codec,
            mode = mode.label(),
            x = rect.x,
            y = rect.y,
            width,
            height,
            kbps = config.bitrate_kbps,
            "video mode started"
        );
        *out += &InstructionBuilder::new("size")
            .arg(VIDEO_LAYER)
            .arg(width)
            .arg(height)
            .finish();
        *out += &InstructionBuilder::new("move")
            .arg(VIDEO_LAYER)
            .arg(0)
            .arg(rect.x)
            .arg(rect.y)
            .arg(1)
            .finish();
        *out += &InstructionBuilder::new("video")
            .arg(VIDEO_STREAM)
            .arg(VIDEO_LAYER)
            .str_arg(config.codec.mimetype())
            .finish();
        let backend = if self.async_video {
            VideoBackend::Async(VideoWorker::spawn(encoder, width, height))
        } else {
            VideoBackend::Sync(Mutex::new(encoder))
        };
        let base_bitrate_kbps = config.bitrate_kbps;
        self.video = Some(ActiveVideo {
            rect,
            width,
            height,
            backend,
            full_screen,
            started: now,
            last_change: now,
            frame: Vec::new(),
            outgrown: 0,
            outgrown_area: None,
            settled: 0,
            frames: 0,
            bytes: 0,
            config,
            base_bitrate_kbps,
            last_bitrate_change: now,
            congested_frames: 0,
            clean_frames: 0,
            congested: false,
            raises: 0,
            encoded: 0,
            skipped: 0,
            key_next: false,
        });
        self.video_frame(now, true, out)
    }

    /// Ends the video stream and disposes its layer. The default layer
    /// underneath is re-compared in full at this flush.
    pub(super) fn stop_video(&mut self, out: &mut Output) {
        let Some(video) = self.video.take() else {
            return;
        };
        debug!(
            frames = video.frames,
            bytes = video.bytes,
            seconds = video.started.elapsed().as_secs_f32(),
            "video mode ended"
        );
        *out += &InstructionBuilder::new("end").arg(VIDEO_STREAM).finish();
        *out += &InstructionBuilder::new("dispose").arg(VIDEO_LAYER).finish();
        let (cols, rows) = self.tiles_of(&video.rect);
        for ty in rows {
            for tx in cols.clone() {
                let i = (ty * self.tile_cols + tx) as usize;
                self.dirty[i] = true;
                // The refresh below is lossless (not JPEG), and the area
                // has to prove busy again before the next video starts.
                self.motion[i] = 0.0;
                self.heat[i] = 0.0;
            }
        }
    }

    fn video_failed(&mut self, err: &VideoError, out: &mut Output) {
        if let Some(support) = &mut self.video_support {
            support.failures += 1;
            metrics::counter!("molcajeted_video_failures_total").increment(1);
            warn!(error = %err, failures = support.failures, "video encoder failed");
            let full_screen = support.full_screen;
            support.full_screen = false;
            if full_screen {
                info!(
                    width = self.width,
                    height = self.height,
                    reason = "encoder failed",
                    "full-screen video falls back to busy areas"
                );
            }
            if support.failures >= MAX_FAILURES {
                warn!("video mode disabled after repeated encoder failures");
                self.disable_video(out);
            } else if full_screen {
                self.announce_video_mode(out);
            }
        }
    }

    /// Turns video off for the session and tells the client, which then
    /// stops offering the choice of mode.
    fn disable_video(&mut self, out: &mut Output) {
        self.video_support = None;
        self.stop_video(out);
        *out += &InstructionBuilder::new(VIDEO_MODE).str_arg("").finish();
    }

    /// Notification handle fired whenever the off-thread [`VideoWorker`]
    /// finishes encoding a frame.
    pub fn video_notify(&self) -> Option<Arc<Notify>> {
        self.video.as_ref().and_then(|v| v.backend.notify())
    }

    /// Drains any completed video frames from the off-thread worker into `out`,
    /// recording stats on `self` and calling `frame_started` when frames are
    /// emitted.
    pub fn drain_video(&mut self, out: &mut Output) -> VideoDrain {
        if self.detached {
            return VideoDrain::default();
        }
        let (drain, last_started) = self.drain_video_inner(out);
        if let Some(started) = last_started
            && !out.is_empty()
        {
            self.clock.frame_started(started);
        }
        self.frame_bytes += drain.stats.bytes;
        self.frame_images += drain.stats.images;
        drain
    }

    fn drain_video_inner(&mut self, out: &mut Output) -> (VideoDrain, Option<Instant>) {
        let outputs = match self.video.as_ref().map(|v| &v.backend) {
            Some(VideoBackend::Async(worker)) => worker.drain_outputs(),
            _ => return (VideoDrain::default(), None),
        };
        if outputs.is_empty() {
            return (VideoDrain::default(), None);
        }
        let now = Instant::now();
        let mut stats = FlushStats::default();
        let mut needs_flush = false;
        let mut last_started = None;
        for output in outputs {
            let started = output.started;
            match self.emit_video_output(output, now, out) {
                Ok((frame_stats, restarted)) => {
                    stats.add(frame_stats);
                    needs_flush |= restarted;
                    if frame_stats.images > 0 {
                        last_started = Some(started);
                    }
                    if restarted {
                        // Any remaining outputs belong to the replaced encoder
                        // and must not go out onto the restarted stream before
                        // its key frame.
                        break;
                    }
                }
                Err(()) => {
                    needs_flush = true;
                    break;
                }
            }
        }
        if self.video.as_ref().is_some_and(|v| v.key_next) {
            needs_flush = true;
        }
        (VideoDrain { stats, needs_flush }, last_started)
    }

    /// Encodes the video area if it changed (always when `key` is set).
    fn video_frame(&mut self, now: Instant, key: bool, out: &mut Output) -> FlushStats {
        let mut stats = FlushStats::default();
        if self
            .video
            .as_ref()
            .is_some_and(|v| matches!(v.backend, VideoBackend::Async(_)))
        {
            let (drain, _) = self.drain_video_inner(out);
            stats.add(drain.stats);
            if self.video.is_none() {
                // Worker errored and `stop_video` marked tiles dirty for this flush.
                return stats;
            }
        }
        let Some(mut video) = self.video.take() else {
            return stats;
        };
        #[cfg(test)]
        let (changed, dirty) = if crate::video::LEGACY.get() {
            (self.legacy_changed_tiles(&mut video, key), None)
        } else {
            self.changed_tiles(&mut video)
        };
        #[cfg(not(test))]
        let (changed, dirty) = self.changed_tiles(&mut video);
        let key = key || video.key_next;
        video.key_next = false;
        self.video = Some(video);
        if changed.is_empty() && !key {
            return stats;
        }
        // A full-screen video goes on while frames change more than a
        // caret or a clock; anything else that changed keeps it going.
        let moving = match &self.video {
            Some(v) if v.full_screen => changed.len() >= FULL_SCREEN_MIN_TILES,
            _ => true,
        };
        // Changed tiles stay busy, which keeps the video going.
        for i in changed {
            self.motion[i] += 1.0;
        }
        let video = self.video.as_mut().expect("put back above");
        let rect = video.rect;
        let timestamp_ms = now.duration_since(video.started).as_millis() as u32;
        match &mut video.backend {
            VideoBackend::Sync(encoder) => {
                let encoder = encoder.get_mut().unwrap_or_else(|e| e.into_inner());
                let frame = &video.frame;
                let (result, encode_time) =
                    super::metrics::timed(|| encoder.encode_dirty(frame, dirty.as_deref(), key));
                if let Ok((frame_stats, _)) = self.emit_video_output(
                    EncodeOutput {
                        result,
                        encode_time,
                        started: now,
                        timestamp_ms,
                        moving,
                        pixels: rect.area(),
                    },
                    now,
                    out,
                ) {
                    stats.add(frame_stats);
                }
                stats
            }
            VideoBackend::Async(worker) => {
                if moving || key {
                    video.last_change = now;
                }
                worker.submit(
                    &video.frame,
                    dirty.as_deref(),
                    key,
                    now,
                    timestamp_ms,
                    moving,
                    rect.area(),
                );
                stats
            }
        }
    }

    fn emit_video_output(
        &mut self,
        output: EncodeOutput,
        now: Instant,
        out: &mut Output,
    ) -> Result<(FlushStats, bool), ()> {
        let encoded = match output.result {
            Ok(encoded) => encoded,
            Err(err) => {
                self.stop_video(out);
                self.video_failed(&err, out);
                return Err(());
            }
        };
        let Some(video) = self.video.as_mut() else {
            return Ok((FlushStats::default(), false));
        };
        let codec = video.backend.codec();
        let mode = if video.full_screen {
            VideoMode::FullScreen
        } else {
            VideoMode::Auto
        };
        if output.moving || encoded.key {
            video.last_change = video.last_change.max(now);
        }
        let skipped = encoded.data.is_empty();
        if skipped {
            // The encoder left this frame out to hold its bitrate; what it
            // shows comes with the next one.
            self.metrics.video_frame_skipped(codec);
            let restarted = self.adapt_bitrate(now, true, out);
            return Ok((FlushStats::default(), restarted));
        }
        let mut framed = Vec::with_capacity(encoded.data.len() + 9);
        encode_frame(&mut framed, output.timestamp_ms, encoded.key, &encoded.data);
        video.frames += 1;
        video.bytes += framed.len();
        self.metrics
            .video_frame(codec, mode, encoded.key, output.encode_time, framed.len());
        out.blob(VIDEO_STREAM, &framed);
        let restarted = self.adapt_bitrate(now, false, out);
        Ok((
            FlushStats {
                images: 1,
                bytes: framed.len(),
                pixels: output.pixels,
                video: FormatStats {
                    count: 1,
                    bytes: framed.len(),
                },
                ..FlushStats::default()
            },
            restarted,
        ))
    }

    /// Detects whether the client or network link is backed up (`(congested, severe)`).
    fn is_congested(&self, now: Instant) -> (bool, bool) {
        let unacked = self.clock.unacked();
        let lag = self.clock.lag();
        let oldest = self.clock.oldest_unacked_age(now).unwrap_or(Duration::ZERO);
        let apply = if self.clock.reports_apply() {
            self.clock.client_interval(now)
        } else {
            Duration::ZERO
        };
        let budget = !self.clock.budget_wait().is_zero();
        let congested = (unacked >= CONGESTION_UNACKED
            && (lag >= CONGESTION_LAG || oldest >= CONGESTION_LAG))
            || apply >= CONGESTION_APPLY
            || budget;
        let severe = lag >= SEVERE_LAG || oldest >= SEVERE_LAG || apply >= CONGESTION_APPLY * 2;
        (congested, severe)
    }

    /// Adapts the video bitrate to network/client backpressure (down when
    /// congested, stepping back up once clean) and encoder skips (raising
    /// only while uncongested). Returns `true` if the stream was restarted.
    fn adapt_bitrate(&mut self, now: Instant, skipped: bool, out: &mut Output) -> bool {
        let (congested, severe) = self.is_congested(now);
        let unacked = self.clock.unacked();
        let lag = self.clock.lag();
        let apply = if self.clock.reports_apply() {
            self.clock.client_interval(now)
        } else {
            Duration::ZERO
        };

        let Some(video) = self.video.as_mut() else {
            return false;
        };
        let current = video.config.bitrate_kbps;
        video.congested = congested;
        if congested {
            video.congested_frames += 1;
            video.clean_frames = 0;
            if video.congested_frames >= CONGESTION_FRAMES
                && now >= video.last_bitrate_change + ADAPT_COOLDOWN
                && current > MIN_BITRATE_KBPS
            {
                let new_kbps =
                    if severe { current / 2 } else { current * 2 / 3 }.max(MIN_BITRATE_KBPS);
                video.congested_frames = 0;
                video.encoded = 0;
                video.skipped = 0;
                return self.change_bitrate(new_kbps, now, false, out);
            }
            return false;
        }

        video.congested_frames = 0;
        if current < video.base_bitrate_kbps {
            if unacked <= 1 && lag < RECOVERY_LAG && apply < RECOVERY_APPLY {
                video.clean_frames += 1;
            } else {
                video.clean_frames = 0;
            }
            if video.clean_frames >= RECOVERY_FRAMES
                && now >= video.last_bitrate_change + RECOVERY_COOLDOWN
            {
                let step = (current * 5 / 4).max(current + 100);
                let new_kbps = if step * 100 >= video.base_bitrate_kbps * 85 {
                    video.base_bitrate_kbps
                } else {
                    step.min(video.base_bitrate_kbps)
                };
                video.clean_frames = 0;
                return self.change_bitrate(new_kbps, now, true, out);
            }
        } else {
            video.clean_frames = 0;
        }

        if video.starved(skipped) {
            let new_kbps = (current * 2).min(MAX_BITRATE_KBPS);
            video.raises += 1;
            return self.change_bitrate(new_kbps, now, true, out);
        }
        false
    }

    /// Updates the video encoder's bitrate to `new_kbps` (in place if the
    /// backend supports live updates, or by recreating the encoder and
    /// restarting the stream). Returns `true` if the stream was restarted.
    fn change_bitrate(
        &mut self,
        new_kbps: u32,
        now: Instant,
        is_raise: bool,
        out: &mut Output,
    ) -> bool {
        let (Some(video), Some(support)) = (&mut self.video, &mut self.video_support) else {
            return false;
        };
        if new_kbps == video.config.bitrate_kbps {
            return false;
        }
        let codec = video.config.codec;
        let metric_name = if is_raise {
            "molcajeted_video_bitrate_raises_total"
        } else {
            "molcajeted_video_bitrate_drops_total"
        };
        if video.backend.supports_live_bitrate() && video.backend.set_bitrate(new_kbps) {
            video.config.bitrate_kbps = new_kbps;
            video.last_bitrate_change = now;
            info!(
                ?codec,
                width = video.config.width,
                height = video.config.height,
                kbps = new_kbps,
                live = true,
                direction = if is_raise { "up" } else { "down" },
                "video bitrate adjusted"
            );
            metrics::counter!(
                metric_name,
                "codec" => super::metrics::codec_label(codec),
            )
            .increment(1);
            return false;
        }

        let config = EncoderConfig {
            bitrate_kbps: new_kbps,
            ..video.config.clone()
        };
        let factory = support.factory.get_mut().unwrap_or_else(|e| e.into_inner());
        let encoder = match factory(&config) {
            Ok(encoder) => encoder,
            Err(err) => {
                debug!(error = %err, kbps = config.bitrate_kbps, "no encoder for adjusted bitrate");
                return false;
            }
        };
        info!(
            ?codec,
            width = config.width,
            height = config.height,
            kbps = config.bitrate_kbps,
            live = false,
            direction = if is_raise { "up" } else { "down" },
            "video bitrate adjusted"
        );
        metrics::counter!(
            metric_name,
            "codec" => super::metrics::codec_label(codec),
        )
        .increment(1);
        *out += &InstructionBuilder::new("end").arg(VIDEO_STREAM).finish();
        *out += &InstructionBuilder::new("video")
            .arg(VIDEO_STREAM)
            .arg(VIDEO_LAYER)
            .str_arg(config.codec.mimetype())
            .finish();
        video.backend = if self.async_video {
            VideoBackend::Async(VideoWorker::spawn(encoder, config.width, config.height))
        } else {
            VideoBackend::Sync(Mutex::new(encoder))
        };
        video.config = config;
        video.last_bitrate_change = now;
        video.key_next = true;
        true
    }

    /// Brings `video.frame` up to date with the framebuffer and returns the
    /// tiles (indices) that changed and were touched since the last flush,
    /// together with coalesced dirty rectangles relative to `video.rect`
    /// (`None` on the first frame so the encoder initializes its full buffer).
    ///
    /// Only touched tiles can differ, so only they are compared and copied,
    /// a run of adjacent touched tiles one pixel row at a time; once every
    /// tile of a run is known to differ, the rest of it is only copied. A
    /// new video's frame is filled in full.
    fn changed_tiles(&self, video: &mut ActiveVideo) -> (Vec<usize>, Option<Vec<DirtyRect>>) {
        let rect = video.rect;
        let (width, height) = (video.width as usize, video.height as usize);
        let stride = width * 4;
        let fresh = video.frame.is_empty();
        if fresh {
            video.frame = vec![0; stride * height];
        }
        let (cols, rows) = self.tiles_of(&rect);
        let mut changed = Vec::new();
        let mut dirty_rects = (!fresh).then(Vec::new);
        let mut copied = false;
        let mut differs = Vec::with_capacity(cols.len());
        for ty in rows {
            let row_start = (ty * self.tile_cols) as usize;
            let (y0, y1) = (ty * TILE, ((ty + 1) * TILE).min(rect.bottom()));
            let mut tx = cols.start;
            while tx < cols.end {
                if !fresh && !self.dirty[row_start + tx as usize] {
                    tx += 1;
                    continue;
                }
                let first = tx;
                while tx < cols.end && (fresh || self.dirty[row_start + tx as usize]) {
                    tx += 1;
                }
                let (x0, x1) = (first * TILE, (tx * TILE).min(rect.right()));
                let column = (x0 - rect.x) as usize * 4;
                differs.clear();
                differs.resize((tx - first) as usize, false);
                let mut known = 0;
                for y in y0..y1 {
                    let src = self.segment(&self.pixels, y, x0, x1);
                    let dst =
                        &mut video.frame[(y - rect.y) as usize * stride + column..][..src.len()];
                    if known < differs.len() {
                        if dst == src {
                            continue;
                        }
                        let tiles = src
                            .chunks(TILE as usize * 4)
                            .zip(dst.chunks(TILE as usize * 4));
                        for (seen, (s, d)) in differs.iter_mut().zip(tiles) {
                            if !*seen && s != d {
                                *seen = true;
                                known += 1;
                            }
                        }
                    }
                    dst.copy_from_slice(src);
                }
                copied |= known > 0;
                let run = row_start + first as usize..row_start + tx as usize;
                changed.extend(
                    run.zip(&differs)
                        .filter(|&(i, &seen)| seen && self.dirty[i])
                        .map(|(i, _)| i),
                );
                if let Some(rects) = &mut dirty_rects {
                    let mut idx = 0;
                    while idx < differs.len() {
                        if !differs[idx] {
                            idx += 1;
                            continue;
                        }
                        let start = idx;
                        while idx < differs.len() && differs[idx] {
                            idx += 1;
                        }
                        let tc0 = first + start as u32;
                        let tc1 = first + idx as u32;
                        let rx = (tc0 * TILE).saturating_sub(rect.x) & !1;
                        let rx_end = if tc1 * TILE >= rect.right() {
                            video.width
                        } else {
                            ((tc1 * TILE).saturating_sub(rect.x))
                                .next_multiple_of(2)
                                .min(video.width)
                        };
                        let ry = (ty * TILE).saturating_sub(rect.y) & !1;
                        let ry_end = if (ty + 1) * TILE >= rect.bottom() {
                            video.height
                        } else {
                            (((ty + 1) * TILE).saturating_sub(rect.y))
                                .next_multiple_of(2)
                                .min(video.height)
                        };
                        if rx_end > rx && ry_end > ry {
                            rects.push(DirtyRect {
                                x: rx,
                                y: ry,
                                w: rx_end - rx,
                                h: ry_end - ry,
                            });
                        }
                    }
                }
            }
        }
        if copied {
            pad(
                &mut video.frame,
                stride,
                rect.w as usize,
                rect.h as usize,
                height,
            );
        }
        (changed, dirty_rects)
    }

    /// The frame as it was prepared before GH-37 (a full copy of the area,
    /// compared with the previous one), for the benchmarks.
    #[cfg(test)]
    fn legacy_changed_tiles(&self, video: &mut ActiveVideo, key: bool) -> Vec<usize> {
        let rect = video.rect;
        let (cols, rows) = self.tiles_of(&rect);
        let dirty: Vec<usize> = rows
            .flat_map(|ty| {
                cols.clone()
                    .map(move |tx| (ty * self.tile_cols + tx) as usize)
            })
            .filter(|&i| self.dirty[i])
            .collect();
        if dirty.is_empty() && !key {
            return dirty;
        }
        let mut frame = Vec::with_capacity((video.width * video.height * 4) as usize);
        for y in 0..video.height {
            let row = self.segment(
                &self.pixels,
                rect.y + y.min(rect.h - 1),
                rect.x,
                rect.right(),
            );
            frame.extend_from_slice(row);
            for _ in rect.w..video.width {
                frame.extend_from_slice(&row[row.len() - 4..]);
            }
        }
        if frame == video.frame {
            return Vec::new();
        }
        video.frame = frame;
        dirty
    }

    /// Marks the tiles of `rect` hot enough to start a video stream at the
    /// next flush, regardless of how slowly frames encode. Tile motion halves
    /// every second of wall-clock time, so restarting the decay at twice
    /// [`MOTION_HOT`] keeps the area hot for a full second.
    #[cfg(test)]
    pub(crate) fn make_hot(&mut self, rect: Rect) {
        self.last_decay = Instant::now();
        let (cols, rows) = self.tiles_of(&rect);
        for ty in rows {
            for tx in cols.clone() {
                self.motion[(ty * self.tile_cols + tx) as usize] = 2.0 * MOTION_HOT;
            }
        }
    }
}

/// Fills the padding of a frame (rows of `stride` bytes, the picture
/// `w` × `h` pixels in the top left, `height` rows in all) by repeating the
/// last column and the last row.
fn pad(frame: &mut [u8], stride: usize, w: usize, h: usize, height: usize) {
    if stride > w * 4 {
        for row in frame.chunks_exact_mut(stride).take(h) {
            let (picture, padding) = row.split_at_mut(w * 4);
            let last: [u8; 4] = picture[picture.len() - 4..].try_into().expect("4 bytes");
            for px in padding.as_chunks_mut::<4>().0 {
                *px = last;
            }
        }
    }
    let (picture, padding) = frame.split_at_mut(h * stride);
    let last = &picture[picture.len() - stride..];
    for row in padding.chunks_exact_mut(stride).take(height - h) {
        row.copy_from_slice(last);
    }
}

#[cfg(test)]
fn legacy_regrow(active: &mut ActiveVideo, candidate: Option<Rect>) -> Option<Rect> {
    let outgrown = candidate.is_some_and(|c| !contains(&active.rect, &c));
    active.outgrown = if outgrown { active.outgrown + 1 } else { 0 };
    candidate.filter(|_| active.outgrown >= REGROW_FRAMES)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display::{ImageFormats, Pacing, SyncReply};
    use crate::video::EncodedFrame;
    use std::sync::{Arc, Mutex};

    /// (width, height, key) of every encoded frame.
    type EncodeLog = Arc<Mutex<Vec<(u32, u32, bool)>>>;

    #[test]
    fn large_areas_use_the_faster_codec() {
        let support = VideoSupport {
            codecs: vec![(VideoCodec::Av1, 1000), (VideoCodec::H265, 5000)],
            factory: Mutex::new(Box::new(|c| Err(VideoError::Unavailable(c.codec)))),
            failures: 0,
            large_since: None,
            full_screen: false,
            announce: false,
            too_large: None,
            suppressed: false,
        };
        assert_eq!(support.codec_for(1000), VideoCodec::Av1);
        assert_eq!(support.codec_for(1001), VideoCodec::H265);
        // Too large for all: the fastest one.
        assert_eq!(support.codec_for(9000), VideoCodec::H265);
    }

    /// Records what it was asked to encode.
    struct FakeEncoder {
        log: EncodeLog,
        config: EncoderConfig,
    }

    impl VideoEncoder for FakeEncoder {
        fn codec(&self) -> VideoCodec {
            self.config.codec
        }

        fn encode(&mut self, rgba: &[u8], force_key: bool) -> Result<EncodedFrame, VideoError> {
            assert_eq!(
                rgba.len(),
                (self.config.width * self.config.height * 4) as usize
            );
            self.log
                .lock()
                .unwrap()
                .push((self.config.width, self.config.height, force_key));
            Ok(EncodedFrame {
                data: vec![0, 0, 0, 1, 0x65, rgba[0]],
                key: force_key,
            })
        }
    }

    /// Leaves out every frame whose index is in `skip`, as an encoder
    /// holding its bitrate does.
    struct SkippingEncoder {
        skip: Vec<u32>,
        frames: u32,
    }

    impl VideoEncoder for SkippingEncoder {
        fn codec(&self) -> VideoCodec {
            VideoCodec::H264
        }

        fn encode(&mut self, rgba: &[u8], force_key: bool) -> Result<EncodedFrame, VideoError> {
            let index = self.frames;
            self.frames += 1;
            let data = if self.skip.contains(&index) {
                Vec::new()
            } else {
                vec![0, 0, 0, 1, 0x65, rgba[0]]
            };
            Ok(EncodedFrame {
                data,
                key: force_key,
            })
        }
    }

    #[test]
    fn a_frame_the_encoder_skips_is_left_out_and_the_video_goes_on() {
        let mut display = Display::new(
            ImageFormats {
                jpeg: true,
                zstd: false,
            },
            false,
        );
        display.enable_video(
            vec![(VideoCodec::H264, u64::MAX)],
            Box::new(|_| {
                Ok(Box::new(SkippingEncoder {
                    skip: vec![2, 3, 6],
                    frames: 0,
                }))
            }),
        );
        let mut out = Output::text();
        display.resize(640, 480, &mut out);
        display.flush(&mut out);
        display.make_hot(Rect::new(100, 70, 300, 200));
        let (mut starts, mut blobs, mut silent) = (0, 0, 0);
        for frame in 0..20u32 {
            let mut out = Output::text();
            display.put(100, 70, 300, 200, &noise(frame, 300, 200));
            display.flush(&mut out);
            starts += u32::from(out.contains("5.video"));
            assert!(!out.contains("3.end,3.101;"), "frame {frame}: {out}");
            if starts > 0 {
                // Nothing else is sent for the area of a skipped frame.
                assert!(!out.contains("3.img"), "frame {frame}: {out}");
                blobs += u32::from(out.contains("4.blob,3.101,"));
                silent += u32::from(!out.contains("4.blob,3.101,"));
            }
        }
        assert_eq!(starts, 1);
        assert_eq!(silent, 3);
        assert!(blobs > 10, "video frames: {blobs}");
        assert!(display.video.is_some());
        assert_eq!(display.video_support.as_ref().unwrap().failures, 0);
    }

    /// Leaves out every other frame while its bitrate is below `enough`.
    struct StarvedEncoder {
        config: EncoderConfig,
        enough: u32,
        frames: u32,
    }

    impl VideoEncoder for StarvedEncoder {
        fn codec(&self) -> VideoCodec {
            self.config.codec
        }

        fn encode(&mut self, rgba: &[u8], force_key: bool) -> Result<EncodedFrame, VideoError> {
            self.frames += 1;
            let key = force_key || self.frames == 1;
            let skip = self.config.bitrate_kbps < self.enough && self.frames.is_multiple_of(2);
            Ok(EncodedFrame {
                data: if skip {
                    Vec::new()
                } else {
                    vec![0, 0, 0, 1, 0x65, rgba[0]]
                },
                key: key && !skip,
            })
        }
    }

    /// Plays 150 busy frames through an encoder that needs `enough` kbps;
    /// returns the bitrates it was created with and what was sent.
    fn play_starved(enough: u32) -> (Vec<u32>, String) {
        let created = Arc::new(Mutex::new(Vec::new()));
        let mut display = Display::new(
            ImageFormats {
                jpeg: true,
                zstd: false,
            },
            false,
        );
        let log = created.clone();
        display.enable_video(
            vec![(VideoCodec::H264, u64::MAX)],
            Box::new(move |config| {
                log.lock().unwrap().push(config.bitrate_kbps);
                Ok(Box::new(StarvedEncoder {
                    config: config.clone(),
                    enough,
                    frames: 0,
                }))
            }),
        );
        let mut out = Output::text();
        display.resize(640, 480, &mut out);
        display.flush(&mut out);
        display.make_hot(Rect::new(100, 70, 300, 200));
        let mut sent = String::new();
        for frame in 0..150u32 {
            let mut out = Output::text();
            display.put(100, 70, 300, 200, &noise(frame, 300, 200));
            display.flush(&mut out);
            sent += &out.to_string();
        }
        assert!(display.video.is_some());
        assert_eq!(display.video_support.as_ref().unwrap().failures, 0);
        let created = created.lock().unwrap().clone();
        (created, sent)
    }

    #[test]
    fn the_bitrate_is_raised_while_the_encoder_skips_many_frames() {
        // 384×256 asks for the smallest bitrate.
        let (created, sent) = play_starved(1000);
        assert_eq!(created, [300, 600, 1200]);
        // Each time the stream starts anew on the layer, which stays.
        assert_eq!(sent.matches("5.video,3.101,1.1,").count(), 3, "{sent}");
        assert_eq!(sent.matches("3.end,3.101;").count(), 2);
        assert!(!sent.contains("7.dispose"));
        // The area never goes back to images in between.
        let video = &sent[sent.find("5.video").expect("a video")..];
        assert!(!video.contains("3.img"));
    }

    #[test]
    fn the_bitrate_is_raised_only_so_far() {
        let (created, _) = play_starved(u32::MAX);
        assert_eq!(created, [300, 600, 1200, 2400]);
    }

    fn display_with_video() -> (Display, EncodeLog) {
        display_of(640, 480)
    }

    fn display_of(width: u32, height: u32) -> (Display, EncodeLog) {
        display_in(VideoMode::Auto, width, height)
    }

    fn display_in(mode: VideoMode, width: u32, height: u32) -> (Display, EncodeLog) {
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut display = Display::new(
            ImageFormats {
                jpeg: true,
                zstd: false,
            },
            false,
        );
        let factory_log = log.clone();
        display.enable_video(
            vec![(VideoCodec::Av1, 300 * 300), (VideoCodec::H264, u64::MAX)],
            Box::new(move |config| {
                Ok(Box::new(FakeEncoder {
                    log: factory_log.clone(),
                    config: config.clone(),
                }))
            }),
        );
        let mut out = Output::text();
        display.resize(width, height, &mut out);
        if mode == VideoMode::FullScreen {
            // Something on the screen: the first frame starts the video.
            display.set_video_mode(mode, &mut out);
            display.put(0, 0, width, height, &noise(7, width, height));
        }
        display.flush(&mut out);
        (display, log)
    }

    /// A 1280×800 display showing colourful content, whose tiles under
    /// `rect` (tile-aligned) have the motion score `score`.
    fn display_with_motion(rect: Rect, score: f32) -> Display {
        let (mut display, _log) = display_of(1280, 800);
        display.put(0, 0, 1280, 800, &noise(1, 1280, 800));
        set_motion(&mut display, rect, score);
        display
    }

    fn set_motion(display: &mut Display, rect: Rect, score: f32) {
        let (cols, rows) = display.tiles_of(&rect);
        for ty in rows {
            for tx in cols.clone() {
                display.motion[(ty * display.tile_cols + tx) as usize] = score;
            }
        }
    }

    /// The score a tile settles at when it is sent `per_second` times per
    /// second: one more each time, halved every second.
    fn settled(per_second: f32) -> f32 {
        per_second / std::f32::consts::LN_2
    }

    const SECOND: Duration = Duration::from_secs(1);

    /// What a Windows host does with a large player: every tile a few
    /// times per second, never often enough to be hot.
    #[test]
    fn a_large_area_repainted_slowly_becomes_a_video() {
        let player = Rect::new(64, 64, 1024, 512);
        let score = settled(2.4);
        assert!(score < MOTION_HOT);
        let mut display = display_with_motion(player, score);
        let t0 = Instant::now();
        assert_eq!(display.video_candidate(t0), None);
        assert_eq!(display.video_candidate(t0 + SECOND / 2), None);
        assert_eq!(display.video_candidate(t0 + SECOND), Some(player));
    }

    #[test]
    fn a_small_area_repainted_slowly_stays_images() {
        let mut display = display_with_motion(Rect::new(64, 64, 448, 256), settled(2.4));
        let t0 = Instant::now();
        assert_eq!(display.video_candidate(t0), None);
        assert_eq!(display.video_candidate(t0 + 5 * SECOND), None);
    }

    /// A page that is painted three times while it loads: as busy as a
    /// video for a moment, and a second later it is not.
    #[test]
    fn a_large_area_repainted_briefly_stays_images() {
        let page = Rect::new(64, 64, 1024, 512);
        let mut display = display_with_motion(page, 3.0);
        let t0 = Instant::now();
        assert_eq!(display.video_candidate(t0), None);
        set_motion(&mut display, page, 3.0 / 2.0);
        assert_eq!(display.video_candidate(t0 + SECOND), None);
        // Busy again later: the second counts from then.
        set_motion(&mut display, page, 3.0);
        assert_eq!(display.video_candidate(t0 + 10 * SECOND), None);
        assert_eq!(display.video_candidate(t0 + 11 * SECOND), Some(page));
    }

    #[test]
    fn a_hot_area_becomes_a_video_at_once() {
        let player = Rect::new(64, 64, 320, 256);
        let mut display = display_with_motion(player, MOTION_HOT);
        assert_eq!(display.video_candidate(Instant::now()), Some(player));
    }

    /// Something else that moves (here a strip along the bottom, wider than
    /// the player) is not part of the video and does not keep it from
    /// starting.
    #[test]
    fn the_largest_busy_group_is_the_video() {
        let player = Rect::new(64, 64, 512, 320);
        let mut display = display_with_motion(player, MOTION_HOT);
        set_motion(&mut display, Rect::new(0, 704, 1280, 64), MOTION_HOT);
        assert_eq!(display.video_candidate(Instant::now()), Some(player));
    }

    /// Noisy, colourful content that changes every frame.
    fn noise(seed: u32, w: u32, h: u32) -> Vec<u8> {
        let mut state = seed.wrapping_mul(2_654_435_761).wrapping_add(1);
        (0..w * h)
            .flat_map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                let [r, g, b, _] = state.to_le_bytes();
                [r, g, b, 255]
            })
            .collect()
    }

    #[test]
    fn video_frames_are_paced_like_any_other_frame() {
        let (display, _log) = display_with_video();
        let mut display = display.with_pacing(Pacing::DESKTOP);
        display.make_hot(Rect::new(100, 70, 300, 200));
        let mut sent = Instant::now();
        for frame in 0..10u32 {
            let mut out = Output::text();
            display.put(100, 70, 300, 200, &noise(frame, 300, 200));
            display.flush(&mut out);
            display.sync(&mut out);
            sent = Instant::now();
            // The client keeps up: no frame waits for an acknowledgement.
            display.ack(display.last_sync.unwrap(), sent);
        }
        assert!(display.video.is_some());
        // The profile's interval (60 frames per second), not the encoder's
        // nominal rate.
        assert!(display.next_frame_at() <= sent + Duration::from_millis(16));
    }

    #[test]
    fn busy_area_switches_to_video_and_back() {
        let (mut display, log) = display_with_video();
        let mut started_at = None;
        for frame in 0..40u32 {
            let mut out = Output::text();
            // Prevent slow debug encoding from decaying tile motion between
            // frames while still exercising accumulation through flush.
            display.last_decay = Instant::now();
            display.put(100, 70, 300, 200, &noise(frame, 300, 200));
            display.last_decay = Instant::now();
            display.flush(&mut out);
            display.sync(&mut out);
            if out.contains("5.video") {
                started_at = Some(frame);
                // The layer covers the tile-aligned busy area.
                assert!(out.contains("4.size,1.1,3.384,3.256;"), "{out}");
                assert!(out.contains("4.move,1.1,1.0,2.64,2.64,1.1;"), "{out}");
                // 384×256 is beyond what AV1 may encode here.
                assert!(out.contains("10.video/h264;"), "{out}");
            }
            if started_at.is_some_and(|s| frame > s) {
                // No images for the video area once the video runs.
                assert!(!out.contains("3.img"), "frame {frame}: {out}");
                assert!(out.contains("4.blob,3.101,"), "frame {frame}");
            }
        }
        let started_at = started_at.expect("video mode never started");
        assert!(started_at < 20, "started late: {started_at}");
        let encoded = log.lock().unwrap().clone();
        assert!(encoded[0].2, "first frame must be a key frame");
        assert!(encoded[1..].iter().all(|f| !f.2));
        assert_eq!((encoded[0].0, encoded[0].1), (384, 256));

        // Once idle, the video ends and the area is sent losslessly.
        std::thread::sleep(IDLE + Duration::from_millis(50));
        let mut out = Output::text();
        display.flush(&mut out);
        assert!(out.contains("3.end,3.101;"), "{out}");
        assert!(out.contains("7.dispose,1.1;"), "{out}");
        assert!(out.contains("9.image/png"), "{out}");
        assert!(!out.contains("10.image/jpeg"), "{out}");
        assert!(display.video.is_none());
        assert_eq!(display.pixels, display.sent);
    }

    #[test]
    fn text_like_content_stays_lossless() {
        let (mut display, log) = display_with_video();
        let area = Rect::new(100, 70, 300, 200);
        display.make_hot(area);
        let mut out = Output::text();
        // Two-colour content (e.g. a terminal).
        let data: Vec<u8> = noise(1, 300, 200)
            .chunks_exact(4)
            .flat_map(|p| {
                if p[0] & 1 == 0 {
                    [0, 0, 0, 255]
                } else {
                    [255; 4]
                }
            })
            .collect();
        display.put(area.x, area.y, area.w, area.h, &data);
        display.flush(&mut out);
        display.sync(&mut out);
        assert!(display.busy_area(MOTION_HOT).is_some());
        assert!(display.video.is_none());
        assert!(log.lock().unwrap().is_empty());
    }

    #[test]
    fn a_strip_stays_images() {
        let (mut display, log) = display_with_video();
        let strip = Rect::new(64, 320, 512, 96);
        display.make_hot(strip);
        let mut out = Output::text();
        // Eight tiles wide, less than two high: a taskbar animation.
        display.put(
            strip.x,
            strip.y,
            strip.w,
            strip.h,
            &noise(1, strip.w, strip.h),
        );
        display.flush(&mut out);
        display.sync(&mut out);
        assert!(!out.contains("5.video"), "{out}");
        assert!(display.busy_area(MOTION_HOT).is_some());
        assert!(display.video.is_none());
        assert!(log.lock().unwrap().is_empty());
    }

    #[test]
    fn rejected_stream_disables_video() {
        let (mut display, log) = display_with_video();
        let area = Rect::new(0, 0, 256, 256);
        let mut out = Output::text();
        display.make_hot(area);
        display.put(0, 0, 256, 256, &noise(1, 256, 256));
        display.flush(&mut out);
        display.sync(&mut out);
        assert!(display.video.is_some());
        let mut out = Output::text();
        display.stream_ack(VIDEO_STREAM, Status::CLIENT_BAD_TYPE, &mut out);
        assert!(out.contains("7.dispose,1.1;"));
        assert!(display.video.is_none());
        let before = log.lock().unwrap().len();
        display.make_hot(area);
        display.put(0, 0, 256, 256, &noise(2, 256, 256));
        display.flush(&mut out);
        display.sync(&mut out);
        assert_eq!(log.lock().unwrap().len(), before);
        assert!(display.video.is_none());
    }

    /// The video area copied out in full, with the padding: what the
    /// encoder must be given.
    fn expected_frame(display: &Display) -> Vec<u8> {
        let video = display.video.as_ref().unwrap();
        let rect = video.rect;
        let mut data = Vec::new();
        for y in 0..video.height {
            let row = display.segment(
                &display.pixels,
                rect.y + y.min(rect.h - 1),
                rect.x,
                rect.right(),
            );
            data.extend_from_slice(row);
            for _ in rect.w..video.width {
                data.extend_from_slice(&row[row.len() - 4..]);
            }
        }
        data
    }

    #[test]
    fn frame_follows_touched_tiles_and_skips_unchanged_ones() {
        let (mut display, log) = display_with_video();
        let mut out = Output::text();
        // The area ends at the screen edge, inside a macroblock: padded.
        display.resize(630, 470, &mut out);
        display.flush(&mut out);
        let rect = Rect::new(384, 320, 246, 150);
        display.put(rect.x, rect.y, rect.w, rect.h, &noise(1, rect.w, rect.h));
        display.flush(&mut out);
        display.start_video(rect, Instant::now(), &mut out);
        display.dirty.fill(false);
        assert_eq!(display.video.as_ref().unwrap().width, 256);
        assert_eq!(display.video.as_ref().unwrap().height, 160);
        assert_eq!(
            display.video.as_ref().unwrap().frame,
            expected_frame(&display)
        );
        assert_eq!(log.lock().unwrap().len(), 1);

        // A small change inside one tile.
        let tile = ((rect.y / TILE + 1) * display.tile_cols + rect.x / TILE + 1) as usize;
        display.last_decay = Instant::now();
        let motion = display.motion.clone();
        display.put(rect.x + 70, rect.y + 70, 10, 10, &noise(2, 10, 10));
        display.flush(&mut out);
        assert_eq!(log.lock().unwrap().len(), 2);
        assert_eq!(
            display.video.as_ref().unwrap().frame,
            expected_frame(&display)
        );
        for (i, (before, after)) in motion.iter().zip(&display.motion).enumerate() {
            assert_eq!(after > before, i == tile, "tile {i}");
        }

        // The same pixels again: touched, but unchanged.
        display.put(rect.x + 70, rect.y + 70, 10, 10, &noise(2, 10, 10));
        display.flush(&mut out);
        assert_eq!(log.lock().unwrap().len(), 2);

        // Two tiles touched, only the right one changed.
        let mut data = Vec::new();
        for y in rect.y..rect.y + 10 {
            data.extend_from_slice(display.segment(&display.pixels, y, rect.x, rect.x + 64));
            data.extend_from_slice(&noise(y, 64, 1));
        }
        display.last_decay = Instant::now();
        let motion = display.motion.clone();
        display.put(rect.x, rect.y, 128, 10, &data);
        display.flush(&mut out);
        assert_eq!(log.lock().unwrap().len(), 3);
        assert_eq!(
            display.video.as_ref().unwrap().frame,
            expected_frame(&display)
        );
        let right = ((rect.y / TILE) * display.tile_cols + rect.x / TILE + 1) as usize;
        for (i, (before, after)) in motion.iter().zip(&display.motion).enumerate() {
            assert_eq!(after > before, i == right, "tile {i}");
        }

        // The bottom right corner: the padding follows.
        display.put(620, 460, 10, 10, &noise(3, 10, 10));
        display.flush(&mut out);
        assert_eq!(log.lock().unwrap().len(), 4);
        assert_eq!(
            display.video.as_ref().unwrap().frame,
            expected_frame(&display)
        );
    }

    fn active(rect: Rect) -> ActiveVideo {
        let config = EncoderConfig {
            codec: VideoCodec::H264,
            width: rect.w.next_multiple_of(16),
            height: rect.h.next_multiple_of(16),
            fps: FPS,
            bitrate_kbps: 1000,
        };
        ActiveVideo {
            rect,
            width: config.width,
            height: config.height,
            base_bitrate_kbps: config.bitrate_kbps,
            last_bitrate_change: Instant::now(),
            congested_frames: 0,
            clean_frames: 0,
            congested: false,
            config: config.clone(),
            raises: 0,
            encoded: 0,
            skipped: 0,
            key_next: false,
            backend: VideoBackend::Sync(Mutex::new(Box::new(FakeEncoder {
                log: EncodeLog::default(),
                config,
            }))),
            full_screen: false,
            started: Instant::now(),
            last_change: Instant::now(),
            frame: Vec::new(),
            outgrown: 0,
            outgrown_area: None,
            settled: 0,
            frames: 0,
            bytes: 0,
        }
    }

    const SCREEN: (u32, u32) = (5120, 5120);

    #[test]
    fn video_is_not_restarted_while_the_busy_area_keeps_growing() {
        let mut video = active(Rect::new(640, 640, 640, 640));
        // One more tile row every fourth frame.
        let candidate = |frame: u32| Rect::new(640, 640, 640, 640 + (frame / 4 + 1) * TILE);
        for frame in 1..MAX_OUTGROWN_FRAMES {
            assert_eq!(
                video.regrow(Some(candidate(frame)), SCREEN),
                None,
                "frame {frame}"
            );
        }
        // Not forever: the area so far, extended by as much again below.
        let last = candidate(MAX_OUTGROWN_FRAMES);
        let rect = video.regrow(Some(last), SCREEN).unwrap();
        assert_eq!(rect, Rect::new(640, 640, 640, 2 * last.h - 640));
    }

    #[test]
    fn video_is_restarted_once_the_busy_area_settles() {
        let mut video = active(Rect::new(640, 640, 640, 640));
        // A tile more on the left and below.
        let grown = Rect::new(576, 640, 704, 704);
        for frame in 1..=SETTLE_FRAMES {
            // Edge tiles flicker in and out: still within the grown area.
            let candidate = if frame % 3 == 0 {
                Rect::new(576, 640, 640, 704)
            } else {
                grown
            };
            assert_eq!(video.regrow(Some(candidate), SCREEN), None, "frame {frame}");
        }
        // Extended by one more tile on those sides.
        let restarted = video.regrow(Some(grown), SCREEN);
        assert_eq!(restarted, Some(Rect::new(512, 640, 768, 768)));
    }

    #[test]
    fn busy_area_back_inside_the_video_resets_the_count() {
        let mut video = active(Rect::new(640, 640, 640, 640));
        let grown = Rect::new(640, 640, 704, 640);
        for _ in 0..SETTLE_FRAMES {
            assert_eq!(video.regrow(Some(grown), SCREEN), None);
        }
        assert_eq!(video.regrow(None, SCREEN), None);
        assert_eq!(
            video.regrow(Some(Rect::new(640, 640, 64, 64)), SCREEN),
            None
        );
        for _ in 0..SETTLE_FRAMES {
            assert_eq!(video.regrow(Some(grown), SCREEN), None);
        }
        assert!(video.regrow(Some(grown), SCREEN).is_some());
    }

    #[test]
    fn video_follows_a_busy_area_that_moved() {
        let mut video = active(Rect::new(0, 0, 640, 640));
        let elsewhere = Rect::new(1280, 1280, 640, 640);
        let mut restarted = None;
        for _ in 0..REGROW_FRAMES + SETTLE_FRAMES {
            restarted = restarted.or(video.regrow(Some(elsewhere), SCREEN));
        }
        assert_eq!(restarted, Some(elsewhere));
    }

    /// Starts of the video stream while a busy window grows from 832×960 to
    /// 1280×2176 over three seconds at 30 frames per second, then plays on
    /// for two seconds; frames are flushed like `Display::flush` does
    /// (without the time-based decay, so the run is deterministic).
    fn starts_while_growing(legacy: bool) -> usize {
        let (mut display, _) = display_with_video();
        let mut out = Output::text();
        display.resize(1600, 2400, &mut out);
        display.dirty.fill(false);
        let (x, y) = (64, 64);
        // Alternating content: the same noise, shifted by one pixel.
        let content = noise(1, 1280, 2176 + 1);
        crate::video::LEGACY.set(legacy);
        let mut starts = 0;
        for frame in 0..150u32 {
            let t = frame.min(90) as f32 / 90.0;
            let w = (832.0 + 448.0 * t) as u32 & !1;
            let h = (960.0 + 1216.0 * t) as u32 & !1;
            let shift = (frame % 2) as usize * 4;
            display.put(x, y, w, h, &content[shift..][..(w * h * 4) as usize]);
            let mut out = Output::text();
            display.update_video(&mut out);
            starts += out.matches("5.video,").count();
            // The image diff: tiles outside the video go as images.
            for ty in 0..display.tile_rows {
                for tx in 0..display.tile_cols {
                    let i = (ty * display.tile_cols + tx) as usize;
                    if display.dirty[i] && !display.tile_in_video(tx, ty) {
                        display.motion[i] += 1.0;
                    }
                }
            }
            display.dirty.fill(false);
        }
        crate::video::LEGACY.set(false);
        starts
    }

    /// Content of a playing video: gradients moving at different speeds
    /// over a fixed texture.
    fn movie_frame(w: u32, h: u32, index: u32) -> Vec<u8> {
        (0..w * h)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                let texture = ((x * 7) ^ (y * 13)) as u8 & 0x1f;
                [
                    ((x + 6 * index) / 4) as u8 ^ texture,
                    ((y + 3 * index) / 5) as u8,
                    ((x + y + 9 * index) / 3) as u8,
                    255,
                ]
            })
            .collect()
    }

    /// Passes frames on and adds up the time spent in the encoder.
    struct Timed {
        inner: Box<dyn VideoEncoder>,
        spent: Arc<Mutex<Duration>>,
    }

    impl VideoEncoder for Timed {
        fn codec(&self) -> VideoCodec {
            self.inner.codec()
        }

        fn encode(&mut self, rgba: &[u8], force_key: bool) -> Result<EncodedFrame, VideoError> {
            self.encode_dirty(rgba, None, force_key)
        }

        fn encode_dirty(
            &mut self,
            rgba: &[u8],
            dirty: Option<&[DirtyRect]>,
            force_key: bool,
        ) -> Result<EncodedFrame, VideoError> {
            let start = Instant::now();
            let result = self.inner.encode_dirty(rgba, dirty, force_key);
            *self.spent.lock().unwrap() += start.elapsed();
            result
        }

        fn supports_live_bitrate(&self) -> bool {
            self.inner.supports_live_bitrate()
        }

        fn set_bitrate(&mut self, bitrate_kbps: u32) -> bool {
            self.inner.set_bitrate(bitrate_kbps)
        }
    }

    /// Time per frame of the video phase of a flush (preparing the frame
    /// and encoding it) with the encoders found here, before GH-37 and now:
    ///
    /// `cargo test --release -p molcajete-daemon display::video::tests::video_phase_speed -- --ignored --nocapture --test-threads=1`
    ///
    /// For each backend and area size it prints the median over the delta
    /// frames and over the key frames of the whole phase, and of the part
    /// spent in `VideoEncoder::encode` (RGBA to YUV conversion included).
    #[test]
    #[ignore = "benchmark"]
    fn video_phase_speed() {
        use crate::video::VideoEncoders;

        let encoders = VideoEncoders::detect(None);
        eprintln!("{}", encoders.describe());
        let wanted = [
            (VideoCodec::H265, "VideoToolbox"),
            (VideoCodec::H264, "VideoToolbox"),
            (VideoCodec::H264, "libx264"),
        ];
        const DELTA: usize = 30;
        const KEYS: usize = 5;
        let median = |mut times: Vec<Duration>| {
            times.sort();
            times[times.len() / 2].as_secs_f64() * 1000.0
        };
        for (codec, name) in wanted {
            let Some(backend) = encoders
                .backends_for(codec)
                .find(|b| b.name().contains(name))
                .cloned()
            else {
                eprintln!("{name} {codec:?}: not available here");
                continue;
            };
            for (w, h) in [(1920, 1080), (1344, 2176)] {
                let movie: Vec<Vec<u8>> = (0..8).map(|i| movie_frame(w, h, i)).collect();
                let mut results = Vec::new();
                for legacy in [true, false] {
                    let spent = Arc::new(Mutex::new(Duration::ZERO));
                    let mut display = Display::new(
                        ImageFormats {
                            jpeg: true,
                            zstd: false,
                        },
                        false,
                    );
                    let (backend, factory_spent) = (backend.clone(), spent.clone());
                    display.enable_video(
                        vec![(codec, u64::MAX)],
                        Box::new(move |config| {
                            Ok(Box::new(Timed {
                                inner: backend.create(config)?,
                                spent: factory_spent.clone(),
                            }))
                        }),
                    );
                    let mut out = Output::text();
                    display.resize(2560, 2304, &mut out);
                    let rect = Rect::new(64, 64, w, h);
                    display.put(rect.x, rect.y, w, h, &movie[0]);
                    display.dirty.fill(false);
                    crate::video::LEGACY.set(legacy);
                    display.start_video(rect, Instant::now(), &mut out);
                    let measure = |display: &mut Display, index: usize, key: bool| {
                        display.put(rect.x, rect.y, w, h, &movie[index % movie.len()]);
                        *spent.lock().unwrap() = Duration::ZERO;
                        let mut out = Output::text();
                        let start = Instant::now();
                        if key {
                            display.video_frame(Instant::now(), true, &mut out);
                        } else {
                            display.update_video(&mut out);
                        }
                        let total = start.elapsed();
                        assert!(display.video.is_some() && !out.is_empty());
                        display.dirty.fill(false);
                        (total, *spent.lock().unwrap())
                    };
                    let delta: Vec<_> = (1..=DELTA)
                        .map(|i| measure(&mut display, i, false))
                        .collect();
                    let keys: Vec<_> = (1..=KEYS).map(|i| measure(&mut display, i, true)).collect();
                    crate::video::LEGACY.set(false);
                    let split = |runs: Vec<(Duration, Duration)>| {
                        let (total, encode): (Vec<_>, Vec<_>) = runs.into_iter().unzip();
                        (median(total), median(encode))
                    };
                    results.push((split(delta), split(keys)));
                }
                let [(old_delta, old_key), (new_delta, new_key)] = results[..] else {
                    unreachable!()
                };
                eprintln!(
                    "{} {codec:?} {w}x{h}: delta frame {:.2} ms (encode {:.2}) before GH-37, {:.2} ms (encode {:.2}) now; \
                     key frame {:.2} ms (encode {:.2}) before, {:.2} ms (encode {:.2}) now",
                    backend.name(),
                    old_delta.0,
                    old_delta.1,
                    new_delta.0,
                    new_delta.1,
                    old_key.0,
                    old_key.1,
                    new_key.0,
                    new_key.1,
                );
            }
        }
    }

    /// Time to bring the frame for the encoder up to date after the whole
    /// area changed, and after one tile changed, before GH-37 and now:
    ///
    /// `cargo test --release -p molcajete-daemon display::video::tests::frame_prep_speed -- --ignored --nocapture --test-threads=1`
    #[test]
    #[ignore = "benchmark"]
    fn frame_prep_speed() {
        for (w, h) in [(1920, 1080), (1344, 2176)] {
            let movie: Vec<Vec<u8>> = (0..2).map(|i| movie_frame(w, h, i)).collect();
            let (mut display, _) = display_with_video();
            let mut out = Output::text();
            display.resize(2560, 2304, &mut out);
            let rect = Rect::new(64, 64, w, h);
            display.put(rect.x, rect.y, w, h, &movie[0]);
            display.start_video(rect, Instant::now(), &mut out);
            let mut video = display.video.take().unwrap();
            let mut time = |legacy: bool, whole: bool| {
                let mut times: Vec<Duration> = (1..=40)
                    .map(|i| {
                        if whole {
                            display.put(rect.x, rect.y, w, h, &movie[i % 2]);
                        } else {
                            display.put(rect.x + 100, rect.y + 100, 4, 4, &noise(i as u32, 4, 4));
                        }
                        let start = Instant::now();
                        let changed = if legacy {
                            display.legacy_changed_tiles(&mut video, false)
                        } else {
                            display.changed_tiles(&mut video).0
                        };
                        let elapsed = start.elapsed();
                        assert!(!changed.is_empty());
                        display.dirty.fill(false);
                        elapsed
                    })
                    .collect();
                times.sort();
                times[times.len() / 2].as_secs_f64() * 1000.0
            };
            let (old_whole, new_whole) = (time(true, true), time(false, true));
            let (old_tile, new_tile) = (time(true, false), time(false, false));
            eprintln!(
                "frame prep {w}x{h}: whole area changed {old_whole:.3} ms before GH-37, {new_whole:.3} ms now; \
                 one tile changed {old_tile:.3} ms before, {new_tile:.3} ms now (median of 40)"
            );
        }
    }

    #[test]
    fn video_mode_parameter() {
        assert_eq!(VideoMode::from_param(None), VideoMode::Auto);
        assert_eq!(VideoMode::from_param(Some("auto")), VideoMode::Auto);
        assert_eq!(VideoMode::from_param(Some("bogus")), VideoMode::Auto);
        assert_eq!(
            VideoMode::from_param(Some(" Full-Screen ")),
            VideoMode::FullScreen
        );
        assert_eq!(VideoMode::FullScreen.label(), "full-screen");
    }

    /// A flush of one frame: (instructions, encoder calls so far).
    fn frame(display: &mut Display, log: &EncodeLog) -> (String, usize) {
        let mut out = Output::text();
        display.flush(&mut out);
        display.sync(&mut out);
        (out.to_string(), log.lock().unwrap().len())
    }

    #[test]
    fn video_frames_are_counted_apart_from_images() {
        let (mut display, _log) = display_in(VideoMode::FullScreen, 640, 480);
        display.put(0, 0, 640, 480, &noise(2, 640, 480));
        let stats = display.flush(&mut Output::text());
        assert_eq!(stats.images, 1);
        assert_eq!(stats.video.count, 1);
        assert_eq!(stats.video.bytes, stats.bytes);
        assert_eq!(stats.png.count + stats.jpeg.count + stats.zstd.count, 0);
        assert_eq!(stats.largest_image_pixels, 0);
    }

    #[test]
    fn full_screen_video_covers_the_display_from_the_first_frame() {
        let mut out = Output::text();
        let (mut display, log) = display_in(VideoMode::FullScreen, 1, 1);
        display.resize(630, 470, &mut out);
        display.put(0, 0, 630, 470, &noise(1, 630, 470));
        let (out, _) = frame(&mut display, &log);
        assert!(out.contains("4.size,1.1,3.640,3.480;"), "{out}");
        assert!(out.contains("4.move,1.1,1.0,1.0,1.0,1.1;"), "{out}");
        // Not AV1: 640×480 is beyond its real-time limit here.
        assert!(out.contains("10.video/h264;"), "{out}");
        assert!(!out.contains("3.img"), "{out}");
        let video = display.video.as_ref().unwrap();
        assert!(video.full_screen);
        assert_eq!(video.rect, Rect::new(0, 0, 630, 470));
        assert_eq!(log.lock().unwrap()[0], (640, 480, true));

        // Text-like content moving around: still the same stream, no images.
        for i in 0..20u32 {
            let data = vec![if i % 2 == 0 { 0 } else { 255 }; 200 * 30 * 4];
            display.put(10 + 20 * i, 10 + 15 * i, 200, 30, &data);
            let (out, _) = frame(&mut display, &log);
            assert!(!out.contains("5.video"), "frame {i}: {out}");
            assert!(!out.contains("3.img") && !out.contains("4.copy"), "{out}");
        }
        assert_eq!(log.lock().unwrap().len(), 21);
        assert!(log.lock().unwrap()[1..].iter().all(|f| !f.2));
    }

    #[test]
    fn full_screen_video_restarts_on_resize_only() {
        let (mut display, log) = display_in(VideoMode::FullScreen, 640, 480);
        assert!(display.video.as_ref().unwrap().full_screen);
        let mut out = Output::text();
        display.resize(800, 600, &mut out);
        assert!(out.to_string().contains("7.dispose,1.1;"));
        assert!(display.video.is_none());
        let (out, encoded) = frame(&mut display, &log);
        // The resize changed every tile: the new size starts at once.
        assert!(out.contains("4.size,1.1,3.800,3.608;"), "{out}");
        assert_eq!(log.lock().unwrap()[encoded - 1], (800, 608, true));
    }

    /// A client that asks for the whole screen again (GH-182) lost the
    /// video's layer too: the stream ends at once, and the next frame
    /// starts a new one with a key frame.
    #[test]
    fn a_refresh_ends_the_video_and_the_next_starts_with_a_key_frame() {
        let (mut display, log) = display_in(VideoMode::FullScreen, 640, 480);
        assert!(display.video.is_some());
        let mut out = Output::text();
        display.refresh(&mut out);
        assert!(out.contains("3.end,3.101;"), "{out}");
        assert!(out.contains("7.dispose,1.1;"), "{out}");
        assert!(display.video.is_none());
        let (out, encoded) = frame(&mut display, &log);
        assert!(out.contains("5.video"), "{out}");
        assert_eq!(log.lock().unwrap()[encoded - 1], (640, 480, true));
    }

    #[test]
    fn a_settled_full_screen_ends_losslessly_and_a_caret_does_not_restart_it() {
        let (mut display, log) = display_in(VideoMode::FullScreen, 640, 480);
        display.put(0, 0, 640, 480, &noise(1, 640, 480));
        frame(&mut display, &log);
        // A blinking caret: one tile, every 100 ms. It reaches the video,
        // but does not keep it going.
        let caret = |display: &mut Display, on: bool| {
            display.put(100, 100, 2, 16, &[if on { 255 } else { 0 }; 2 * 16 * 4]);
        };
        let started = Instant::now();
        let mut blink = false;
        while display.video.is_some() {
            assert!(started.elapsed() < 3 * IDLE, "the video never ended");
            blink = !blink;
            caret(&mut display, blink);
            frame(&mut display, &log);
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(started.elapsed() >= IDLE);
        // Ended losslessly: the client shows exactly the framebuffer.
        assert_eq!(display.pixels, display.sent);
        assert!(display.lossy.iter().all(|l| !l));
        // The caret goes on as images, without a new stream.
        let before = log.lock().unwrap().len();
        for _ in 0..5 {
            blink = !blink;
            caret(&mut display, blink);
            let (out, encoded) = frame(&mut display, &log);
            assert!(!out.contains("5.video"), "{out}");
            assert!(out.contains("3.img") || out.contains("5.cfill"), "{out}");
            assert_eq!(encoded, before);
        }
        // Motion over a larger part starts it again, with a key frame.
        display.put(0, 0, 320, 192, &noise(2, 320, 192));
        let (out, encoded) = frame(&mut display, &log);
        assert!(out.contains("5.video"), "{out}");
        assert_eq!(log.lock().unwrap()[encoded - 1], (640, 480, true));
    }

    #[test]
    fn full_screen_falls_back_to_busy_areas_when_too_large() {
        let log = EncodeLog::default();
        let mut display = Display::new(ImageFormats::default(), false);
        let factory_log = log.clone();
        display.enable_video(
            vec![(VideoCodec::Av1, 1280 * 736)],
            Box::new(move |config| {
                Ok(Box::new(FakeEncoder {
                    log: factory_log.clone(),
                    config: config.clone(),
                }))
            }),
        );
        display.set_video_mode(VideoMode::FullScreen, &mut Output::text());
        let mut out = Output::text();
        display.resize(1920, 1080, &mut out);
        let (out, encoded) = frame(&mut display, &log);
        assert!(!out.contains("5.video"), "{out}");
        assert_eq!(encoded, 0);
        // Busy areas still become videos.
        let player = Rect::new(64, 64, 320, 256);
        display.make_hot(player);
        display.put(64, 64, 320, 256, &noise(1, 320, 256));
        frame(&mut display, &log);
        let video = display.video.as_ref().expect("a video over the busy area");
        assert!(!video.full_screen);
        assert_eq!(video.rect, player);
        // A display the encoder handles goes full screen again.
        let mut out = Output::text();
        display.resize(1280, 720, &mut out);
        let (out, _) = frame(&mut display, &log);
        assert!(out.contains("4.size,1.1,4.1280,3.720;"), "{out}");
        assert!(display.video.as_ref().unwrap().full_screen);
    }

    #[test]
    fn full_screen_falls_back_to_busy_areas_when_the_encoder_fails() {
        let log = EncodeLog::default();
        let mut display = Display::new(ImageFormats::default(), false);
        let factory_log = log.clone();
        display.enable_video(
            vec![(VideoCodec::H264, u64::MAX)],
            Box::new(move |config| {
                if config.width == 640 {
                    // A hardware encoder refusing the frame size.
                    return Err(VideoError::Unavailable(config.codec));
                }
                Ok(Box::new(FakeEncoder {
                    log: factory_log.clone(),
                    config: config.clone(),
                }))
            }),
        );
        display.set_video_mode(VideoMode::FullScreen, &mut Output::text());
        let mut out = Output::text();
        display.resize(640, 480, &mut out);
        display.put(0, 0, 640, 480, &noise(1, 640, 480));
        let (out, _) = frame(&mut display, &log);
        assert!(!out.contains("5.video"), "{out}");
        assert!(out.contains("3.img"), "{out}");
        // The client is told: its menu shows the switch off again.
        assert!(out.contains("10.video-mode,4.auto;"), "{out}");
        assert!(display.video.is_none());
        // A busy area still becomes a video of its own.
        let player = Rect::new(64, 64, 320, 256);
        display.make_hot(player);
        display.put(64, 64, 320, 256, &noise(21, 320, 256));
        frame(&mut display, &log);
        let video = display.video.as_ref().expect("busy area video");
        assert!(!video.full_screen);
        assert_eq!(video.rect, player);
        assert_eq!(display.video_mode(), Some(VideoMode::Auto));
    }

    #[test]
    fn lossless_sessions_get_no_full_screen_video() {
        let mut display = Display::new(ImageFormats::default(), true);
        display.enable_video(
            vec![(VideoCodec::H264, u64::MAX)],
            Box::new(|c| Err(VideoError::Unavailable(c.codec))),
        );
        let mut out = Output::text();
        display.set_video_mode(VideoMode::FullScreen, &mut out);
        assert_eq!(display.video_mode(), None);
        assert!(out.is_empty());
    }

    #[test]
    fn the_client_is_told_the_video_mode() {
        let (mut display, log) = display_of(640, 480);
        // `display_of` flushed once: that frame said so.
        let (out, _) = frame(&mut display, &log);
        assert!(!out.contains("10.video-mode"), "{out}");
        let mut out = Output::text();
        display.set_video_mode(VideoMode::FullScreen, &mut out);
        assert_eq!(out.to_string(), "10.video-mode,11.full-screen;");
        // Without video there is nothing to choose.
        let mut images_only = Display::new(ImageFormats::default(), false);
        let mut out = Output::text();
        images_only.resize(64, 64, &mut out);
        images_only.flush(&mut out);
        images_only.set_video_mode(VideoMode::FullScreen, &mut out);
        assert!(!out.to_string().contains("video-mode"), "{out}");
    }

    #[test]
    fn turning_full_screen_off_ends_its_video_losslessly() {
        let (mut display, log) = display_in(VideoMode::FullScreen, 640, 480);
        assert!(display.video.as_ref().unwrap().full_screen);
        let mut out = Output::text();
        display.set_video_mode(VideoMode::Auto, &mut out);
        assert!(display.idle_deadline().unwrap() <= Instant::now() + Duration::from_millis(200));
        let (out, _) = frame(&mut display, &log);
        assert!(out.contains("7.dispose,1.1;"), "{out}");
        assert!(display.video.is_none());
        assert_eq!(display.pixels, display.sent);
        assert!(display.lossy.iter().all(|l| !l));
    }

    #[test]
    fn a_rejected_stream_withdraws_the_choice_of_mode() {
        let (mut display, _log) = display_in(VideoMode::FullScreen, 640, 480);
        let mut out = Output::text();
        display.stream_ack(VIDEO_STREAM, Status::CLIENT_BAD_TYPE, &mut out);
        assert!(out.to_string().ends_with("10.video-mode,0.;"), "{out}");
        assert_eq!(display.video_mode(), None);
    }

    #[test]
    fn growing_window_restarts_the_video_rarely() {
        let before = starts_while_growing(true);
        let now = starts_while_growing(false);
        eprintln!("video starts while a window grows: before GH-37 {before}, now {now}");
        assert!(now <= 2, "{now} starts");
        assert!(now < before, "{now} starts, {before} before GH-37");
    }

    #[test]
    fn changed_tiles_reports_even_dirty_rects_including_padding() {
        let (mut display, _log) = display_in(VideoMode::FullScreen, 630, 470);
        // Rightmost (x=576..630 -> padded 640) and bottommost (y=448..470 -> padded 480).
        display.put(580, 450, 20, 15, &noise(9, 20, 15));
        let mut video = display.video.take().unwrap();
        let (changed, dirty) = display.changed_tiles(&mut video);
        assert_eq!(changed.len(), 1);
        let rects = dirty.expect("partial dirty rects after first frame");
        assert_eq!(
            rects,
            vec![DirtyRect {
                x: 576,
                y: 448,
                w: 64,
                h: 32,
            }]
        );
        // Verify padded region was updated from the last column/row too.
        let stride = video.width as usize * 4;
        for pad_x in 630..640 {
            assert_eq!(
                &video.frame[455 * stride + pad_x * 4..][..4],
                &video.frame[455 * stride + 629 * 4..][..4],
                "right padding at {pad_x}"
            );
        }
        for pad_y in 470..480 {
            assert_eq!(
                &video.frame[pad_y * stride + 585 * 4..][..4],
                &video.frame[469 * stride + 585 * 4..][..4],
                "bottom padding at {pad_y}"
            );
        }
    }

    #[test]
    fn congested_client_drops_bitrate_and_recovers_when_clear() {
        let created = Arc::new(Mutex::new(Vec::new()));
        let mut display = Display::new(
            ImageFormats {
                jpeg: true,
                zstd: false,
            },
            false,
        );
        let log = created.clone();
        display.enable_video(
            vec![(VideoCodec::H264, u64::MAX)],
            Box::new(move |config| {
                log.lock().unwrap().push(config.bitrate_kbps);
                Ok(Box::new(StarvedEncoder {
                    config: config.clone(),
                    enough: u32::MAX,
                    frames: 0,
                }))
            }),
        );
        let frames = [noise(1, 640, 480), noise(2, 640, 480)];
        let mut out = Output::text();
        display.set_video_mode(VideoMode::FullScreen, &mut out);
        display.resize(640, 480, &mut out);
        display.put(0, 0, 640, 480, &frames[0]);
        display.flush(&mut out);

        let base = created.lock().unwrap()[0];
        assert!(base > MIN_BITRATE_KBPS);

        // Keep sync + slow apply samples fresh on each frame so APPLY_MEMORY
        // cannot expire on slower CI runners.
        let push_ack = |display: &mut Display, apply_ms: u64| {
            let mut sync_out = Output::text();
            display.sync(&mut sync_out);
            display.ack(
                display.last_sync.unwrap(),
                SyncReply {
                    at: Instant::now(),
                    apply: Some(Duration::from_millis(apply_ms)),
                },
            );
        };
        push_ack(&mut display, 150);

        for i in 2..=CONGESTION_FRAMES + 2 {
            let mut out = Output::text();
            display.put(0, 0, 640, 480, &frames[i as usize % 2]);
            if i == CONGESTION_FRAMES + 1 {
                display.video.as_mut().unwrap().last_bitrate_change =
                    Instant::now() - ADAPT_COOLDOWN - Duration::from_millis(1);
            }
            push_ack(&mut display, 150);
            display.flush(&mut out);
        }

        let dropped = display.video.as_ref().unwrap().config.bitrate_kbps;
        assert!(dropped < base, "expected drop from {base}, got {dropped}");

        // Continue skipping under congestion: starvation must not raise while congested.
        for i in 20..20 + SKIP_WINDOW + 2 {
            let mut out = Output::text();
            display.put(0, 0, 640, 480, &frames[i as usize % 2]);
            push_ack(&mut display, 150);
            display.flush(&mut out);
        }
        assert_eq!(
            display.video.as_ref().unwrap().config.bitrate_kbps,
            dropped,
            "congested stream must not raise on skips"
        );

        // Clear congestion with fast apply times and verify recovery steps back up.
        // Push enough fast acks to evict the 8-sample median window, then
        // sustain RECOVERY_FRAMES clean frames.
        display.video.as_mut().unwrap().last_bitrate_change =
            Instant::now() - RECOVERY_COOLDOWN - Duration::from_millis(1);
        for i in 100..100 + 8 + RECOVERY_FRAMES + 2 {
            let mut out = Output::text();
            display.put(0, 0, 640, 480, &frames[i as usize % 2]);
            push_ack(&mut display, 5);
            display.flush(&mut out);
        }
        let recovered = display.video.as_ref().unwrap().config.bitrate_kbps;
        assert!(
            recovered > dropped && recovered <= base,
            "expected recovery above {dropped} up to {base}, got {recovered}"
        );
    }

    #[test]
    fn live_bitrate_encoder_adapts_without_restarting_stream() {
        struct LiveEncoder {
            bitrate_log: Arc<Mutex<Vec<u32>>>,
            bitrate: u32,
        }
        impl VideoEncoder for LiveEncoder {
            fn codec(&self) -> VideoCodec {
                VideoCodec::H264
            }
            fn encode(&mut self, rgba: &[u8], force_key: bool) -> Result<EncodedFrame, VideoError> {
                Ok(EncodedFrame {
                    data: vec![0, 0, 0, 1, 0x65, rgba[0]],
                    key: force_key,
                })
            }
            fn supports_live_bitrate(&self) -> bool {
                true
            }
            fn set_bitrate(&mut self, bitrate_kbps: u32) -> bool {
                self.bitrate = bitrate_kbps;
                self.bitrate_log.lock().unwrap().push(bitrate_kbps);
                true
            }
        }

        let bitrate_log = Arc::new(Mutex::new(Vec::new()));
        let created = Arc::new(Mutex::new(0u32));
        let mut display = Display::new(ImageFormats::default(), false);
        let (bl, cr) = (bitrate_log.clone(), created.clone());
        display.enable_video(
            vec![(VideoCodec::H264, u64::MAX)],
            Box::new(move |config| {
                *cr.lock().unwrap() += 1;
                Ok(Box::new(LiveEncoder {
                    bitrate_log: bl.clone(),
                    bitrate: config.bitrate_kbps,
                }))
            }),
        );
        let frames = [noise(1, 640, 480), noise(2, 640, 480)];
        let mut out = Output::text();
        display.set_video_mode(VideoMode::FullScreen, &mut out);
        display.resize(640, 480, &mut out);
        display.put(0, 0, 640, 480, &frames[0]);
        display.flush(&mut out);

        let mut all_out = out.to_string();
        for i in 2..=CONGESTION_FRAMES + 2 {
            let mut out = Output::text();
            display.put(0, 0, 640, 480, &frames[i as usize % 2]);
            if i == CONGESTION_FRAMES + 1 {
                display.video.as_mut().unwrap().last_bitrate_change =
                    Instant::now() - ADAPT_COOLDOWN - Duration::from_millis(1);
            }
            display.sync(&mut out);
            display.ack(
                display.last_sync.unwrap(),
                SyncReply {
                    at: Instant::now(),
                    apply: Some(Duration::from_millis(120)),
                },
            );
            display.flush(&mut out);
            all_out += &out.to_string();
        }
        assert_eq!(*created.lock().unwrap(), 1);
        assert_eq!(bitrate_log.lock().unwrap().len(), 1);
        assert_eq!(all_out.matches("5.video,").count(), 1);
        assert!(!all_out.contains("3.end,3.101;"), "{all_out}");
    }

    #[test]
    fn async_video_worker_encodes_off_thread_and_coalesces_latest_frame() {
        use std::sync::Condvar;

        type RecordedDirty = Arc<Mutex<Vec<(Vec<DirtyRect>, u8, u8)>>>;
        struct Gate {
            release: bool,
            in_first: bool,
        }
        struct GatedEncoder {
            gate: Arc<(Mutex<Gate>, Condvar)>,
            recorded: RecordedDirty,
            frames: u32,
        }
        impl VideoEncoder for GatedEncoder {
            fn codec(&self) -> VideoCodec {
                VideoCodec::H264
            }
            fn encode(&mut self, rgba: &[u8], force_key: bool) -> Result<EncodedFrame, VideoError> {
                self.encode_dirty(rgba, None, force_key)
            }
            fn encode_dirty(
                &mut self,
                rgba: &[u8],
                dirty: Option<&[DirtyRect]>,
                force_key: bool,
            ) -> Result<EncodedFrame, VideoError> {
                if self.frames == 0 {
                    let (lock, cvar) = &*self.gate;
                    let mut g = lock.lock().unwrap();
                    g.in_first = true;
                    cvar.notify_all();
                    while !g.release {
                        g = cvar.wait(g).unwrap();
                    }
                }
                self.frames += 1;
                let tile0_r = rgba[0];
                let tile2_1_r = rgba[(64 * 256 + 128) * 4];
                self.recorded.lock().unwrap().push((
                    dirty.unwrap_or(&[]).to_vec(),
                    tile0_r,
                    tile2_1_r,
                ));
                Ok(EncodedFrame {
                    data: vec![0, 0, 0, 1, 0x65, tile0_r],
                    key: force_key,
                })
            }
        }

        let gate = Arc::new((
            Mutex::new(Gate {
                release: false,
                in_first: false,
            }),
            Condvar::new(),
        ));
        let recorded = Arc::new(Mutex::new(Vec::new()));
        let mut display = Display::new(ImageFormats::default(), false).with_async_video();
        let (g, rec) = (gate.clone(), recorded.clone());
        display.enable_video(
            vec![(VideoCodec::H264, u64::MAX)],
            Box::new(move |_| {
                Ok(Box::new(GatedEncoder {
                    gate: g.clone(),
                    recorded: rec.clone(),
                    frames: 0,
                }))
            }),
        );
        let mut out = Output::text();
        display.set_video_mode(VideoMode::FullScreen, &mut out);
        display.resize(256, 256, &mut out);
        display.put(0, 0, 256, 256, &vec![10; 256 * 256 * 4]);
        let stats0 = display.flush(&mut out);
        // Off-thread: flush returns immediately without waiting for encode.
        assert_eq!(stats0.video.count, 0);
        assert!(out.contains("5.video,"));

        // Wait until worker is inside frame 0 encode.
        {
            let (lock, cvar) = &*gate;
            let mut g = lock.lock().unwrap();
            while !g.in_first {
                g = cvar.wait(g).unwrap();
            }
        }

        // Submit three partial updates while worker is blocked on frame 0.
        let mut scratch = Output::text();
        display.put(0, 0, 64, 64, &[42, 0, 0, 255].repeat(64 * 64));
        display.flush(&mut scratch);
        display.put(128, 64, 64, 64, &[99, 0, 0, 255].repeat(64 * 64));
        display.flush(&mut scratch);
        display.put(0, 0, 64, 64, &[77, 0, 0, 255].repeat(64 * 64));
        display.flush(&mut scratch);

        let notify = display.video_notify().expect("async video notify");
        {
            let (lock, cvar) = &*gate;
            lock.lock().unwrap().release = true;
            cvar.notify_all();
        }

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let mut drained_frames = 0u32;
        let deadline = Instant::now() + Duration::from_secs(2);
        while drained_frames < 2 && Instant::now() < deadline {
            let mut out = Output::text();
            let drain = display.drain_video(&mut out);
            drained_frames += drain.stats.video.count;
            if drained_frames >= 2 {
                break;
            }
            rt.block_on(async {
                let _ = tokio::time::timeout(Duration::from_millis(50), notify.notified()).await;
            });
        }
        assert_eq!(drained_frames, 2);
        let rec = recorded.lock().unwrap();
        assert_eq!(rec.len(), 2, "expected frame 0 + 1 coalesced frame");
        assert_eq!(rec[0].1, 10);
        assert_eq!(rec[1].1, 77);
        assert_eq!(rec[1].2, 99);
        assert!(rec[1].0.contains(&DirtyRect {
            x: 0,
            y: 0,
            w: 64,
            h: 64
        }));
        assert!(rec[1].0.contains(&DirtyRect {
            x: 128,
            y: 64,
            w: 64,
            h: 64
        }));
    }

    #[test]
    fn async_video_worker_error_triggers_fallback_flush() {
        struct FailingEncoder;
        impl VideoEncoder for FailingEncoder {
            fn codec(&self) -> VideoCodec {
                VideoCodec::H264
            }
            fn encode(&mut self, _: &[u8], _: bool) -> Result<EncodedFrame, VideoError> {
                Err(VideoError::Encoder("boom".into()))
            }
        }

        let mut display = Display::new(ImageFormats::default(), false).with_async_video();
        display.enable_video(
            vec![(VideoCodec::H264, u64::MAX)],
            Box::new(|_| Ok(Box::new(FailingEncoder))),
        );
        let mut out = Output::text();
        display.set_video_mode(VideoMode::FullScreen, &mut out);
        display.resize(256, 256, &mut out);
        display.put(0, 0, 256, 256, &noise(5, 256, 256));
        display.flush(&mut out);
        let notify = display.video_notify().expect("async video notify");

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let mut drain = VideoDrain::default();
        let mut drain_out = Output::text();
        let deadline = Instant::now() + Duration::from_secs(2);
        while !drain.needs_flush && Instant::now() < deadline {
            drain = display.drain_video(&mut drain_out);
            if drain.needs_flush {
                break;
            }
            rt.block_on(async {
                let _ = tokio::time::timeout(Duration::from_millis(50), notify.notified()).await;
            });
        }
        assert!(drain.needs_flush);
        assert!(display.video.is_none());
        assert!(drain_out.contains("3.end,3.101;"), "{drain_out}");
        assert!(drain_out.contains("7.dispose,1.1;"), "{drain_out}");

        let mut fallback = Output::text();
        display.flush(&mut fallback);
        assert!(fallback.contains("3.img"), "{fallback}");
    }
}
