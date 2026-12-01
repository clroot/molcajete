//! The H.264 decoder of the RDP graphics pipeline ([MS-RDPEGFX] AVC420 and
//! AVC444), which IronRDP leaves to its user.
//!
//! - macOS: VideoToolbox (see `videotoolbox/decode.rs`);
//! - elsewhere: OpenH264 with the cargo feature `openh264`, through
//!   IronRDP's own wrapper limited to AVC420 (`supports_yuv420() == false`);
//! - otherwise none, and the pipeline is offered without H.264.

use ironrdp_egfx::decode::H264Decoder;

/// A decoder for one pipeline, with the name it is logged under.
pub struct PipelineDecoder {
    pub name: &'static str,
    pub decoder: Box<dyn H264Decoder>,
}

/// The decoder this build has, if any.
pub fn h264_decoder() -> Option<PipelineDecoder> {
    #[cfg(target_os = "macos")]
    {
        Some(PipelineDecoder {
            name: "VideoToolbox",
            decoder: Box::new(super::videotoolbox::VideoToolboxDecoder::new()),
        })
    }
    #[cfg(all(not(target_os = "macos"), feature = "openh264"))]
    {
        openh264()
    }
    #[cfg(all(not(target_os = "macos"), not(feature = "openh264")))]
    {
        None
    }
}

/// Limits IronRDP's OpenH264 wrapper to AVC420: OpenH264's internal picture
/// buffering and flushing violate [`H264Decoder::decode_yuv420`]'s no-delay
/// contract on Windows' single-stream AVC444v2, shifting chroma or dropping
/// updates, so AVC444 must not be advertised with OpenH264.
#[cfg(all(feature = "openh264", any(not(target_os = "macos"), test)))]
struct Avc420Only(ironrdp_egfx::decode::OpenH264Decoder);

#[cfg(all(feature = "openh264", any(not(target_os = "macos"), test)))]
impl H264Decoder for Avc420Only {
    fn decode(
        &mut self,
        data: &[u8],
    ) -> ironrdp_egfx::decode::DecoderResult<ironrdp_egfx::decode::DecodedFrame> {
        self.0.decode(data)
    }

    fn wait_until_ready(&mut self) -> bool {
        self.0.wait_until_ready()
    }

    fn reset(&mut self) {
        self.0.reset();
    }
}

#[cfg(all(feature = "openh264", any(not(target_os = "macos"), test)))]
fn openh264() -> Option<PipelineDecoder> {
    match ironrdp_egfx::decode::OpenH264Decoder::new() {
        Ok(decoder) => Some(PipelineDecoder {
            name: "OpenH264",
            decoder: Box::new(Avc420Only(decoder)),
        }),
        Err(err) => {
            tracing::warn!(error = %err, "OpenH264 decoder unavailable");
            None
        }
    }
}

#[cfg(all(test, feature = "openh264"))]
mod tests {
    use super::*;
    use crate::video::builtin::OpenH264Encoder;
    use crate::video::{EncoderConfig, VideoCodec, VideoEncoder};

    #[test]
    fn openh264_decodes_what_the_built_in_encoder_produces() {
        let (width, height) = (320u32, 240u32);
        let mut encoder = OpenH264Encoder::new(&EncoderConfig {
            codec: VideoCodec::H264,
            width,
            height,
            fps: 30,
            bitrate_kbps: 2000,
        })
        .expect("OpenH264 encoder");
        let mut decoder = openh264().expect("OpenH264 decoder");
        assert_eq!(decoder.name, "OpenH264");
        assert!(!decoder.decoder.supports_yuv420());
        for index in 0..3 {
            let rgba: Vec<u8> = (0..width * height)
                .flat_map(|i| {
                    let (x, y) = (i % width, i / width);
                    [((x + 8 * index) / 2) as u8, (y / 2) as u8, 90, 255]
                })
                .collect();
            let frame = encoder.encode(&rgba, false).expect("encode");
            let picture = decoder.decoder.decode(&frame.data).expect("decode");
            assert_eq!((picture.width(), picture.height()), (width, height));
            let total: u64 = picture
                .data()
                .chunks_exact(4)
                .zip(rgba.chunks_exact(4))
                .flat_map(|(a, b)| [0, 1, 2].map(|c| u64::from(a[c].abs_diff(b[c]))))
                .sum();
            let error = total as f64 / (usize::try_from(width * height).unwrap() * 3) as f64;
            // OpenH264Encoder writes limited-range YUV while AVC420 decodes as
            // full-range BT.709 ([MS-RDPEGFX] 3.3.8.3.1), shifting luma by ~6.
            assert!(error < 10.0, "frame {index}: RGB differs by {error:.2}");
        }
    }
}
