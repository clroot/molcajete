//! PNG decoding in wasm, for seeking through recordings and for browsers
//! without WebCodecs `ImageDecoder`.
//!
//! When `ImageDecoder` is available, live sessions decode PNG in the browser
//! off the drawing thread. When seeking (where nothing is shown) or when
//! `ImageDecoder` is absent (where `Blob` + `createImageBitmap` + 2D staging
//! is far slower), PNG images are decoded here and uploaded straight from
//! wasm memory, as for zstd images.

/// Decoded non-RGBA scratch buffers larger than this (4 megapixels of RGB)
/// are released after decoding so one large image does not pin memory.
const KEPT_SCRATCH_BYTES: usize = 12 << 20;

thread_local! {
    /// Decoded rows of an image that is not RGBA, reused between images.
    static SCRATCH: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Decodes a PNG into premultiplied RGBA (top row first) in `out`, which is
/// reused, and returns its size and whether every pixel is opaque.
pub fn decode_premultiplied(data: &[u8], out: &mut Vec<u8>) -> Result<(u32, u32, bool), String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(data));
    // Palettes and low bit depths become 8 bits per channel, 16 bits
    // become 8; tRNS becomes an alpha channel.
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let size = reader.output_buffer_size().ok_or("PNG image too large")?;
    let (width, height, color) = {
        let info = reader.info();
        let (color, _) = reader.output_color_type();
        (info.width, info.height, color)
    };
    let pixels = (width as usize)
        .checked_mul(height as usize)
        .ok_or("PNG image too large")?;
    let rgba_len = pixels.checked_mul(4).ok_or("PNG image too large")?;
    out.resize(rgba_len, 0);
    if color == png::ColorType::Rgba {
        if size != rgba_len {
            return Err("PNG data does not match its size".into());
        }
        reader.next_frame(out).map_err(|e| e.to_string())?;
        return Ok((width, height, premultiply(out)));
    }
    SCRATCH.with_borrow_mut(|raw| {
        raw.resize(size, 0);
        let result = (|| {
            let info = reader.next_frame(raw).map_err(|e| e.to_string())?;
            let raw = &raw[..info.buffer_size()];
            let rgba = out.as_chunks_mut::<4>().0;
            let fits = |bytes: usize| raw.len() == pixels * bytes;
            match color {
                png::ColorType::Rgb if fits(3) => {
                    for (o, i) in rgba.iter_mut().zip(raw.as_chunks::<3>().0) {
                        *o = [i[0], i[1], i[2], 255];
                    }
                    Ok((width, height, true))
                }
                png::ColorType::Grayscale if fits(1) => {
                    for (o, &g) in rgba.iter_mut().zip(raw) {
                        *o = [g, g, g, 255];
                    }
                    Ok((width, height, true))
                }
                png::ColorType::GrayscaleAlpha if fits(2) => {
                    for (o, i) in rgba.iter_mut().zip(raw.as_chunks::<2>().0) {
                        *o = [i[0], i[0], i[0], i[1]];
                    }
                    Ok((width, height, premultiply(out)))
                }
                _ => Err("PNG data does not match its size".into()),
            }
        })();
        if raw.capacity() > KEPT_SCRATCH_BYTES {
            *raw = Vec::new();
        }
        result
    })
}

/// Premultiplies RGBA in place; returns whether every pixel was opaque.
fn premultiply(rgba: &mut [u8]) -> bool {
    let mut opaque = true;
    for p in rgba.as_chunks_mut::<4>().0 {
        let a = p[3];
        if a != 255 {
            opaque = false;
            for c in &mut p[..3] {
                *c = ((*c as u32 * a as u32 + 127) / 255) as u8;
            }
        }
    }
    opaque
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(
        color: png::ColorType,
        depth: png::BitDepth,
        w: u32,
        h: u32,
        data: &[u8],
        palette: Option<(&[u8], &[u8])>,
    ) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, w, h);
            encoder.set_color(color);
            encoder.set_depth(depth);
            if let Some((palette, trns)) = palette {
                encoder.set_palette(palette.to_vec());
                encoder.set_trns(trns.to_vec());
            }
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(data).unwrap();
        }
        out
    }

    #[test]
    fn decodes_every_color_type_premultiplied() {
        let mut out = Vec::new();
        let rgba = encode(
            png::ColorType::Rgba,
            png::BitDepth::Eight,
            2,
            1,
            &[200, 100, 50, 255, 200, 100, 50, 128],
            None,
        );
        assert_eq!(decode_premultiplied(&rgba, &mut out), Ok((2, 1, false)));
        assert_eq!(out, [200, 100, 50, 255, 100, 50, 25, 128]);

        let rgb = encode(
            png::ColorType::Rgb,
            png::BitDepth::Eight,
            1,
            1,
            &[1, 2, 3],
            None,
        );
        assert_eq!(decode_premultiplied(&rgb, &mut out), Ok((1, 1, true)));
        assert_eq!(out, [1, 2, 3, 255]);

        let gray = encode(
            png::ColorType::GrayscaleAlpha,
            png::BitDepth::Eight,
            1,
            1,
            &[100, 0],
            None,
        );
        decode_premultiplied(&gray, &mut out).unwrap();
        assert_eq!(out, [0, 0, 0, 0]);

        // A 1-bit palette with a transparent entry, as libguac writes them.
        let indexed = encode(
            png::ColorType::Indexed,
            png::BitDepth::One,
            3,
            1,
            &[0b0100_0000],
            Some((&[10, 20, 30, 40, 50, 60], &[0])),
        );
        assert_eq!(decode_premultiplied(&indexed, &mut out), Ok((3, 1, false)));
        assert_eq!(out, [0, 0, 0, 0, 40, 50, 60, 255, 0, 0, 0, 0]);

        let wide = encode(
            png::ColorType::Grayscale,
            png::BitDepth::Sixteen,
            1,
            1,
            &[0xAB, 0xCD],
            None,
        );
        decode_premultiplied(&wide, &mut out).unwrap();
        assert_eq!(out, [0xAB, 0xAB, 0xAB, 255]);
    }

    #[test]
    fn refuses_damaged_images() {
        let rgb = encode(
            png::ColorType::Rgb,
            png::BitDepth::Eight,
            4,
            4,
            &[7; 48],
            None,
        );
        let mut out = Vec::new();
        // Cut anywhere, it fails or (missing only the end chunk) has every pixel.
        for len in 0..rgb.len() {
            if let Ok(size) = decode_premultiplied(&rgb[..len], &mut out) {
                assert_eq!((size, out.len()), ((4, 4, true), 64), "{len}");
            }
        }
        assert!(decode_premultiplied(&rgb[..rgb.len() / 2], &mut out).is_err());
        assert!(decode_premultiplied(b"not a png", &mut out).is_err());
    }

    #[test]
    fn reused_dirty_output_buffer_is_overwritten_cleanly() {
        let rgb = encode(
            png::ColorType::Rgb,
            png::BitDepth::Eight,
            2,
            1,
            &[10, 20, 30, 40, 50, 60],
            None,
        );
        let gray = encode(
            png::ColorType::Grayscale,
            png::BitDepth::Eight,
            1,
            1,
            &[77],
            None,
        );
        let mut out = vec![0x11; 32];
        assert_eq!(decode_premultiplied(&rgb, &mut out), Ok((2, 1, true)));
        assert_eq!(out, [10, 20, 30, 255, 40, 50, 60, 255]);

        out = vec![0x22; 16];
        assert_eq!(decode_premultiplied(&gray, &mut out), Ok((1, 1, true)));
        assert_eq!(out, [77, 77, 77, 255]);
    }
}
