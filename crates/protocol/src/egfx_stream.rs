//! Framing of MS-RDPEGFX H.264 passthrough commands carried in a Guacamole
//! `video` stream ([`crate::video::MIMETYPE_EGFX_H264`]).
//!
//! Each record carries one EGFX surface operation, H.264 access unit, or frame
//! commit in network byte order:
//!
//! ```text
//! u32 BE  record_len (1 + payload.len(), >= 1, <= MAX_RECORD_LEN)
//! u8      tag        (0x01 ..= 0x0D)
//! [payload]          operation-specific fields
//! ```
//!
//! Every frame ends with [`EgfxOp::Commit`] (`0x0D`), after which the daemon
//! sends `sync`.

/// Size of the record length prefix in bytes (`u32` big-endian).
pub const RECORD_LEN_BYTES: usize = 4;
/// Upper bound for a single record (guards against corrupt streams).
pub const MAX_RECORD_LEN: usize = 64 * 1024 * 1024;
const BIT_KEY: u8 = 1 << 0;

/// Pixel rectangle with exclusive `right` and `bottom` bounds (`RDPGFX_RECT16`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect16 {
    pub left: u16,
    pub top: u16,
    pub right: u16,
    pub bottom: u16,
}

/// AVC444 auxiliary chroma packing version ([MS-RDPEGFX] 2.2.4.5 / 2.2.4.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Avc444Version {
    V1 = 1,
    V2 = 2,
}

impl Avc444Version {
    fn from_byte(b: u8) -> Result<Self, &'static str> {
        match b {
            1 => Ok(Self::V1),
            2 => Ok(Self::V2),
            _ => Err("invalid AVC444 version"),
        }
    }
}

/// Sub-stream role inside an AVC444 / AVC444v2 update.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Avc444View {
    Main = 0,
    Aux = 1,
}

impl Avc444View {
    fn from_byte(b: u8) -> Result<Self, &'static str> {
        match b {
            0 => Ok(Self::Main),
            1 => Ok(Self::Aux),
            _ => Err("invalid AVC444 view"),
        }
    }
}

/// One operation carried inside an EGFX H.264 passthrough stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EgfxOp {
    ResetGraphics {
        width: u16,
        height: u16,
    },
    CreateSurface {
        surface_id: u16,
        width: u16,
        height: u16,
    },
    DeleteSurface {
        surface_id: u16,
    },
    /// Maps `surface_id` onto the graphics output. Zero `target_width` and
    /// `target_height` indicate an unscaled 1:1 mapping.
    MapSurface {
        surface_id: u16,
        origin_x: u16,
        origin_y: u16,
        target_width: u16,
        target_height: u16,
    },
    Avc420 {
        surface_id: u16,
        key: bool,
        rects: Vec<Rect16>,
        data: Vec<u8>,
    },
    Avc444 {
        surface_id: u16,
        version: Avc444Version,
        view: Avc444View,
        key: bool,
        rects: Vec<Rect16>,
        data: Vec<u8>,
    },
    SolidFill {
        surface_id: u16,
        rgba: [u8; 4],
        rects: Vec<Rect16>,
    },
    SurfaceToSurface {
        src_surface_id: u16,
        dst_surface_id: u16,
        src_rect: Rect16,
        dst_points: Vec<(u16, u16)>,
    },
    SurfaceToCache {
        surface_id: u16,
        cache_slot: u16,
        src_rect: Rect16,
    },
    CacheToSurface {
        cache_slot: u16,
        surface_id: u16,
        dst_points: Vec<(u16, u16)>,
    },
    EvictCache {
        cache_slot: u16,
    },
    /// Fallback RGBA bitmap for non-H.264 updates mixed into a frame, encoded
    /// with [`crate::zimage`].
    BitmapZstd {
        surface_id: u16,
        rect: Rect16,
        data: Vec<u8>,
    },
    Commit,
}

impl EgfxOp {
    fn tag(&self) -> u8 {
        match self {
            Self::ResetGraphics { .. } => 0x01,
            Self::CreateSurface { .. } => 0x02,
            Self::DeleteSurface { .. } => 0x03,
            Self::MapSurface { .. } => 0x04,
            Self::Avc420 { .. } => 0x05,
            Self::Avc444 { .. } => 0x06,
            Self::SolidFill { .. } => 0x07,
            Self::SurfaceToSurface { .. } => 0x08,
            Self::SurfaceToCache { .. } => 0x09,
            Self::CacheToSurface { .. } => 0x0A,
            Self::EvictCache { .. } => 0x0B,
            Self::BitmapZstd { .. } => 0x0C,
            Self::Commit => 0x0D,
        }
    }
}

fn push_u16(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn push_rect(out: &mut Vec<u8>, r: Rect16) {
    push_u16(out, r.left);
    push_u16(out, r.top);
    push_u16(out, r.right);
    push_u16(out, r.bottom);
}

fn push_rects(out: &mut Vec<u8>, rects: &[Rect16]) {
    let count = u16::try_from(rects.len()).expect("rect count fits u16");
    push_u16(out, count);
    for &r in rects {
        push_rect(out, r);
    }
}

fn push_points(out: &mut Vec<u8>, points: &[(u16, u16)]) {
    let count = u16::try_from(points.len()).expect("point count fits u16");
    push_u16(out, count);
    for &(x, y) in points {
        push_u16(out, x);
        push_u16(out, y);
    }
}

/// Appends one framed EGFX stream operation to `out`.
pub fn encode_op(out: &mut Vec<u8>, op: &EgfxOp) {
    let len_at = out.len();
    out.extend_from_slice(&[0; RECORD_LEN_BYTES]);
    out.push(op.tag());
    match op {
        EgfxOp::ResetGraphics { width, height } => {
            push_u16(out, *width);
            push_u16(out, *height);
        }
        EgfxOp::CreateSurface {
            surface_id,
            width,
            height,
        } => {
            push_u16(out, *surface_id);
            push_u16(out, *width);
            push_u16(out, *height);
        }
        EgfxOp::DeleteSurface { surface_id } => {
            push_u16(out, *surface_id);
        }
        EgfxOp::MapSurface {
            surface_id,
            origin_x,
            origin_y,
            target_width,
            target_height,
        } => {
            push_u16(out, *surface_id);
            push_u16(out, *origin_x);
            push_u16(out, *origin_y);
            push_u16(out, *target_width);
            push_u16(out, *target_height);
        }
        EgfxOp::Avc420 {
            surface_id,
            key,
            rects,
            data,
        } => {
            push_u16(out, *surface_id);
            out.push(u8::from(*key));
            push_rects(out, rects);
            out.extend_from_slice(data);
        }
        EgfxOp::Avc444 {
            surface_id,
            version,
            view,
            key,
            rects,
            data,
        } => {
            push_u16(out, *surface_id);
            out.push(*version as u8);
            out.push(*view as u8);
            out.push(u8::from(*key));
            push_rects(out, rects);
            out.extend_from_slice(data);
        }
        EgfxOp::SolidFill {
            surface_id,
            rgba,
            rects,
        } => {
            push_u16(out, *surface_id);
            out.extend_from_slice(rgba);
            push_rects(out, rects);
        }
        EgfxOp::SurfaceToSurface {
            src_surface_id,
            dst_surface_id,
            src_rect,
            dst_points,
        } => {
            push_u16(out, *src_surface_id);
            push_u16(out, *dst_surface_id);
            push_rect(out, *src_rect);
            push_points(out, dst_points);
        }
        EgfxOp::SurfaceToCache {
            surface_id,
            cache_slot,
            src_rect,
        } => {
            push_u16(out, *surface_id);
            push_u16(out, *cache_slot);
            push_rect(out, *src_rect);
        }
        EgfxOp::CacheToSurface {
            cache_slot,
            surface_id,
            dst_points,
        } => {
            push_u16(out, *cache_slot);
            push_u16(out, *surface_id);
            push_points(out, dst_points);
        }
        EgfxOp::EvictCache { cache_slot } => {
            push_u16(out, *cache_slot);
        }
        EgfxOp::BitmapZstd {
            surface_id,
            rect,
            data,
        } => {
            push_u16(out, *surface_id);
            push_rect(out, *rect);
            out.extend_from_slice(data);
        }
        EgfxOp::Commit => {}
    }
    let record_len =
        u32::try_from(out.len() - len_at - RECORD_LEN_BYTES).expect("EGFX record length fits u32");
    assert!(record_len as usize <= MAX_RECORD_LEN);
    out[len_at..len_at + RECORD_LEN_BYTES].copy_from_slice(&record_len.to_be_bytes());
}

struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], &'static str> {
        if self.0.len() < n {
            return Err("truncated EGFX stream record");
        }
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        Ok(head)
    }

    fn u8(&mut self) -> Result<u8, &'static str> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, &'static str> {
        let b = self.take(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }

    fn rect(&mut self) -> Result<Rect16, &'static str> {
        Ok(Rect16 {
            left: self.u16()?,
            top: self.u16()?,
            right: self.u16()?,
            bottom: self.u16()?,
        })
    }

    fn rects(&mut self) -> Result<Vec<Rect16>, &'static str> {
        let count = usize::from(self.u16()?);
        if self.0.len() < count * 8 {
            return Err("truncated EGFX rect list");
        }
        let mut rects = Vec::with_capacity(count);
        for _ in 0..count {
            rects.push(self.rect()?);
        }
        Ok(rects)
    }

    fn points(&mut self) -> Result<Vec<(u16, u16)>, &'static str> {
        let count = usize::from(self.u16()?);
        if self.0.len() < count * 4 {
            return Err("truncated EGFX point list");
        }
        let mut points = Vec::with_capacity(count);
        for _ in 0..count {
            points.push((self.u16()?, self.u16()?));
        }
        Ok(points)
    }

    fn finish(&self) -> Result<(), &'static str> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err("trailing bytes in EGFX stream record")
        }
    }
}

/// Validates and parses the 4-byte record length prefix.
pub fn parse_record_len(prefix: &[u8; RECORD_LEN_BYTES]) -> Result<usize, &'static str> {
    let len = u32::from_be_bytes(*prefix) as usize;
    if len == 0 || len > MAX_RECORD_LEN {
        return Err("invalid EGFX stream record length");
    }
    Ok(len)
}

/// Decodes one complete record body (tag + payload, without the 4-byte length
/// prefix).
pub fn decode_record(record: &[u8]) -> Result<EgfxOp, &'static str> {
    let mut c = Cursor(record);
    let tag = c.u8()?;
    let op = match tag {
        0x01 => {
            let width = c.u16()?;
            let height = c.u16()?;
            c.finish()?;
            EgfxOp::ResetGraphics { width, height }
        }
        0x02 => {
            let surface_id = c.u16()?;
            let width = c.u16()?;
            let height = c.u16()?;
            c.finish()?;
            EgfxOp::CreateSurface {
                surface_id,
                width,
                height,
            }
        }
        0x03 => {
            let surface_id = c.u16()?;
            c.finish()?;
            EgfxOp::DeleteSurface { surface_id }
        }
        0x04 => {
            let surface_id = c.u16()?;
            let origin_x = c.u16()?;
            let origin_y = c.u16()?;
            let target_width = c.u16()?;
            let target_height = c.u16()?;
            c.finish()?;
            EgfxOp::MapSurface {
                surface_id,
                origin_x,
                origin_y,
                target_width,
                target_height,
            }
        }
        0x05 => {
            let surface_id = c.u16()?;
            let key = c.u8()? & BIT_KEY != 0;
            let rects = c.rects()?;
            EgfxOp::Avc420 {
                surface_id,
                key,
                rects,
                data: c.0.to_vec(),
            }
        }
        0x06 => {
            let surface_id = c.u16()?;
            let version = Avc444Version::from_byte(c.u8()?)?;
            let view = Avc444View::from_byte(c.u8()?)?;
            let key = c.u8()? & BIT_KEY != 0;
            let rects = c.rects()?;
            EgfxOp::Avc444 {
                surface_id,
                version,
                view,
                key,
                rects,
                data: c.0.to_vec(),
            }
        }
        0x07 => {
            let surface_id = c.u16()?;
            let rgba: [u8; 4] = c.take(4)?.try_into().expect("rgba len");
            let rects = c.rects()?;
            c.finish()?;
            EgfxOp::SolidFill {
                surface_id,
                rgba,
                rects,
            }
        }
        0x08 => {
            let src_surface_id = c.u16()?;
            let dst_surface_id = c.u16()?;
            let src_rect = c.rect()?;
            let dst_points = c.points()?;
            c.finish()?;
            EgfxOp::SurfaceToSurface {
                src_surface_id,
                dst_surface_id,
                src_rect,
                dst_points,
            }
        }
        0x09 => {
            let surface_id = c.u16()?;
            let cache_slot = c.u16()?;
            let src_rect = c.rect()?;
            c.finish()?;
            EgfxOp::SurfaceToCache {
                surface_id,
                cache_slot,
                src_rect,
            }
        }
        0x0A => {
            let cache_slot = c.u16()?;
            let surface_id = c.u16()?;
            let dst_points = c.points()?;
            c.finish()?;
            EgfxOp::CacheToSurface {
                cache_slot,
                surface_id,
                dst_points,
            }
        }
        0x0B => {
            let cache_slot = c.u16()?;
            c.finish()?;
            EgfxOp::EvictCache { cache_slot }
        }
        0x0C => {
            let surface_id = c.u16()?;
            let rect = c.rect()?;
            EgfxOp::BitmapZstd {
                surface_id,
                rect,
                data: c.0.to_vec(),
            }
        }
        0x0D => {
            c.finish()?;
            EgfxOp::Commit
        }
        _ => return Err("unknown EGFX stream opcode"),
    };
    Ok(op)
}

/// Reassembles EGFX operations from stream data arriving in arbitrary pieces.
#[derive(Default)]
pub struct EgfxStreamReader {
    buf: Vec<u8>,
}

impl EgfxStreamReader {
    pub fn push(&mut self, data: &[u8]) {
        self.buf.extend_from_slice(data);
    }

    /// No partial record is buffered: the next byte pushed starts a record
    /// length prefix.
    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    /// Next complete operation, `Ok(None)` if more data is needed, or `Err` on
    /// corrupt framing.
    pub fn next_op(&mut self) -> Result<Option<EgfxOp>, &'static str> {
        if self.buf.len() < RECORD_LEN_BYTES {
            return Ok(None);
        }
        let prefix: &[u8; RECORD_LEN_BYTES] = self.buf[..RECORD_LEN_BYTES]
            .try_into()
            .expect("prefix length");
        let len = parse_record_len(prefix)?;
        if self.buf.len() < RECORD_LEN_BYTES + len {
            return Ok(None);
        }
        let op = decode_record(&self.buf[RECORD_LEN_BYTES..RECORD_LEN_BYTES + len])?;
        self.buf.drain(..RECORD_LEN_BYTES + len);
        Ok(Some(op))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_ops() -> Vec<EgfxOp> {
        let r = |left, top, right, bottom| Rect16 {
            left,
            top,
            right,
            bottom,
        };
        vec![
            EgfxOp::ResetGraphics {
                width: 1920,
                height: 1080,
            },
            EgfxOp::CreateSurface {
                surface_id: 7,
                width: 1920,
                height: 1080,
            },
            EgfxOp::MapSurface {
                surface_id: 7,
                origin_x: 0,
                origin_y: 0,
                target_width: 0,
                target_height: 0,
            },
            EgfxOp::Avc420 {
                surface_id: 7,
                key: true,
                rects: vec![r(0, 0, 100, 50), r(10, 60, 200, 120)],
                data: vec![0, 0, 0, 1, 0x67, 0x64],
            },
            EgfxOp::Avc444 {
                surface_id: 7,
                version: Avc444Version::V2,
                view: Avc444View::Main,
                key: true,
                rects: vec![r(0, 0, 1920, 1080)],
                data: vec![0, 0, 0, 1, 0x65],
            },
            EgfxOp::Avc444 {
                surface_id: 7,
                version: Avc444Version::V1,
                view: Avc444View::Aux,
                key: false,
                rects: vec![],
                data: vec![0, 0, 1, 0x41],
            },
            EgfxOp::SolidFill {
                surface_id: 7,
                rgba: [10, 20, 30, 255],
                rects: vec![r(1, 2, 3, 4)],
            },
            EgfxOp::SurfaceToSurface {
                src_surface_id: 7,
                dst_surface_id: 8,
                src_rect: r(0, 10, 100, 200),
                dst_points: vec![(0, 0), (50, 50)],
            },
            EgfxOp::SurfaceToCache {
                surface_id: 8,
                cache_slot: 42,
                src_rect: r(0, 0, 64, 64),
            },
            EgfxOp::CacheToSurface {
                cache_slot: 42,
                surface_id: 7,
                dst_points: vec![(128, 256)],
            },
            EgfxOp::EvictCache { cache_slot: 42 },
            EgfxOp::BitmapZstd {
                surface_id: 7,
                rect: r(10, 20, 30, 40),
                data: vec![1, 2, 3, 4],
            },
            EgfxOp::DeleteSurface { surface_id: 8 },
            EgfxOp::Commit,
        ]
    }

    #[test]
    fn round_trips_all_ops_across_every_split() {
        let ops = sample_ops();
        let mut encoded = Vec::new();
        for op in &ops {
            encode_op(&mut encoded, op);
        }
        for split in 0..=encoded.len() {
            let mut reader = EgfxStreamReader::default();
            reader.push(&encoded[..split]);
            let mut out = Vec::new();
            while let Some(op) = reader.next_op().unwrap() {
                out.push(op);
            }
            reader.push(&encoded[split..]);
            while let Some(op) = reader.next_op().unwrap() {
                out.push(op);
            }
            assert!(reader.is_empty());
            assert_eq!(out, ops, "split at {split}");
        }
    }

    #[test]
    fn byte_by_byte_feeding_matches_bulk() {
        let ops = sample_ops();
        let mut encoded = Vec::new();
        for op in &ops {
            encode_op(&mut encoded, op);
        }
        let mut reader = EgfxStreamReader::default();
        let mut out = Vec::new();
        for &b in &encoded {
            reader.push(&[b]);
            while let Some(op) = reader.next_op().unwrap() {
                out.push(op);
            }
        }
        assert_eq!(out, ops);
    }

    #[test]
    fn rejects_invalid_records() {
        // Zero length.
        let mut reader = EgfxStreamReader::default();
        reader.push(&[0, 0, 0, 0]);
        assert!(reader.next_op().is_err());

        // Oversized length.
        let mut reader = EgfxStreamReader::default();
        reader.push(&0xFFFF_FFFFu32.to_be_bytes());
        assert!(reader.next_op().is_err());

        // Unknown opcode.
        let mut reader = EgfxStreamReader::default();
        reader.push(&[0, 0, 0, 1, 0xFF]);
        assert!(reader.next_op().is_err());

        // Invalid AVC444 version.
        let mut reader = EgfxStreamReader::default();
        let payload = [0x06, 0, 1, 3, 0, 0, 0, 0];
        reader.push(&(payload.len() as u32).to_be_bytes());
        reader.push(&payload);
        assert!(reader.next_op().is_err());

        // Truncated SolidFill.
        let mut reader = EgfxStreamReader::default();
        let payload = [0x07, 0, 1, 255];
        reader.push(&(payload.len() as u32).to_be_bytes());
        reader.push(&payload);
        assert!(reader.next_op().is_err());
    }
}
