//! JPEG decoding in wasm, for seeking through recordings and for browsers
//! without WebCodecs `ImageDecoder`.
//!
//! When `ImageDecoder` is available, live sessions decode JPEG in the browser
//! off the drawing thread. When seeking (where nothing is shown) or when
//! `ImageDecoder` is absent (where `Blob` + `createImageBitmap` + 2D staging
//! is far slower), JPEG images are decoded here and uploaded straight from
//! wasm memory, as for PNG and zstd images.

use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;

/// Decodes a JPEG into RGBA (top row first, opaque alpha `255`) in `out`,
/// which is reused, and returns its dimensions.
pub fn decode_rgba(data: &[u8], out: &mut Vec<u8>) -> Result<(u32, u32), String> {
    let options = DecoderOptions::new_fast().jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(data), options);
    decoder.decode_headers().map_err(|e| e.to_string())?;
    let (w, h) = decoder.dimensions().ok_or("missing JPEG dimensions")?;
    if w == 0 || h == 0 {
        return Err("JPEG image has zero size".into());
    }
    let width = u32::try_from(w).map_err(|_| "JPEG image too large")?;
    let height = u32::try_from(h).map_err(|_| "JPEG image too large")?;
    let pixels = w.checked_mul(h).ok_or("JPEG image too large")?;
    let rgba_len = pixels.checked_mul(4).ok_or("JPEG image too large")?;

    if decoder.input_colorspace() == Some(ColorSpace::RGB) {
        // Rare Adobe RGB JPEGs cannot convert straight to RGBA in zune-jpeg.
        decoder.set_options(decoder.options().jpeg_set_out_colorspace(ColorSpace::RGB));
        let rgb_len = pixels.checked_mul(3).ok_or("JPEG image too large")?;
        if decoder.output_buffer_size() != Some(rgb_len) {
            return Err("JPEG data does not match its size".into());
        }
        out.resize(rgba_len, 0);
        decoder
            .decode_into(&mut out[..rgb_len])
            .map_err(|e| e.to_string())?;
        for i in (0..pixels).rev() {
            out[i * 4 + 3] = 255;
            out[i * 4 + 2] = out[i * 3 + 2];
            out[i * 4 + 1] = out[i * 3 + 1];
            out[i * 4] = out[i * 3];
        }
        return Ok((width, height));
    }

    if decoder.output_buffer_size() != Some(rgba_len) {
        return Err("JPEG data does not match its size".into());
    }
    out.resize(rgba_len, 0);
    decoder.decode_into(out).map_err(|e| e.to_string())?;
    Ok((width, height))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(
        w: u16,
        h: u16,
        color: jpeg_encoder::ColorType,
        data: &[u8],
        progressive: bool,
    ) -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = jpeg_encoder::Encoder::new(&mut out, 95);
        encoder.set_progressive(progressive);
        encoder.encode(data, w, h, color).unwrap();
        out
    }

    #[test]
    fn decodes_baseline_rgb_jpeg() {
        let mut out = Vec::new();
        let input = [40u8, 160, 220].repeat(8 * 8);
        let jpg = encode(8, 8, jpeg_encoder::ColorType::Rgb, &input, false);
        assert_eq!(decode_rgba(&jpg, &mut out), Ok((8, 8)));
        assert_eq!(out.len(), 8 * 8 * 4);
        for px in out.as_chunks::<4>().0 {
            assert!((px[0] as i16 - 40).abs() <= 4, "r={}", px[0]);
            assert!((px[1] as i16 - 160).abs() <= 4, "g={}", px[1]);
            assert!((px[2] as i16 - 220).abs() <= 4, "b={}", px[2]);
            assert_eq!(px[3], 255);
        }
    }

    #[test]
    fn decodes_grayscale_jpeg() {
        let mut out = Vec::new();
        let input = [120u8; 8 * 8];
        let jpg = encode(8, 8, jpeg_encoder::ColorType::Luma, &input, false);
        assert_eq!(decode_rgba(&jpg, &mut out), Ok((8, 8)));
        assert_eq!(out.len(), 8 * 8 * 4);
        for px in out.as_chunks::<4>().0 {
            assert!((px[0] as i16 - 120).abs() <= 4, "g={}", px[0]);
            assert_eq!(px[0], px[1]);
            assert_eq!(px[1], px[2]);
            assert_eq!(px[3], 255);
        }
    }

    #[test]
    fn decodes_progressive_jpeg() {
        let mut out = Vec::new();
        let input = [200u8, 80, 30].repeat(16 * 16);
        let jpg = encode(16, 16, jpeg_encoder::ColorType::Rgb, &input, true);
        assert_eq!(decode_rgba(&jpg, &mut out), Ok((16, 16)));
        assert_eq!(out.len(), 16 * 16 * 4);
        for px in out.as_chunks::<4>().0 {
            assert!((px[0] as i16 - 200).abs() <= 4, "r={}", px[0]);
            assert!((px[1] as i16 - 80).abs() <= 4, "g={}", px[1]);
            assert!((px[2] as i16 - 30).abs() <= 4, "b={}", px[2]);
            assert_eq!(px[3], 255);
        }
    }

    #[test]
    fn reuses_larger_dirty_buffer() {
        let mut out = vec![0xAAu8; 4096];
        let input = [10u8, 200, 90].repeat(4 * 4);
        let jpg = encode(4, 4, jpeg_encoder::ColorType::Rgb, &input, false);
        assert_eq!(decode_rgba(&jpg, &mut out), Ok((4, 4)));
        assert_eq!(out.len(), 4 * 4 * 4);
        for px in out.as_chunks::<4>().0 {
            assert_eq!(px[3], 255);
            assert!((px[1] as i16 - 200).abs() <= 4, "g={}", px[1]);
        }
    }

    #[test]
    fn rejects_invalid_or_truncated_jpegs() {
        let mut out = Vec::new();
        assert!(decode_rgba(&[], &mut out).is_err());
        assert!(decode_rgba(b"not a jpeg", &mut out).is_err());
        let input = [40u8, 160, 220].repeat(8 * 8);
        let jpg = encode(8, 8, jpeg_encoder::ColorType::Rgb, &input, false);
        // Cut anywhere, it fails or (missing only trailing EOI) has every pixel.
        for len in 0..jpg.len() {
            if let Ok(size) = decode_rgba(&jpg[..len], &mut out) {
                assert_eq!((size, out.len()), ((8, 8), 8 * 8 * 4), "{len}");
            }
        }
        assert!(decode_rgba(&jpg[..jpg.len() / 2], &mut out).is_err());
    }
}
