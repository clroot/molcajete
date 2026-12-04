//! RGBA → YUV 4:2:0 conversion.
//!
//! All backends use BT.709 coefficients with limited ("TV", 16..235) range
//! and signal exactly that in the bitstream (colour primaries, transfer and
//! matrix BT.709, `video_full_range_flag = 0`), so browsers convert back
//! with the matching matrix. Chroma is the average of each 2×2 block.

/// Memory layout of the chroma samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChromaLayout {
    /// I420 / `yuv420p`: a U plane followed by a V plane.
    Planar,
    /// NV12: one plane of interleaved U/V pairs.
    SemiPlanar,
}

/// An even-aligned rectangle within a video frame that changed since the
/// previous frame, in pixels relative to the video area's top-left corner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DirtyRect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl ChromaLayout {
    /// The matching ffmpeg `-pix_fmt` name.
    pub(crate) fn ffmpeg_name(self) -> &'static str {
        match self {
            Self::Planar => "yuv420p",
            Self::SemiPlanar => "nv12",
        }
    }
}

// Fixed-point (×2^16) BT.709 coefficients, limited range: luma scaled by
// 219/255, chroma by 224/255. Each chroma row sums to zero so that grey
// maps exactly to 128 (checked by `coefficients_match_bt709`).
const Y_R: i32 = 11_966;
const Y_G: i32 = 40_254;
const Y_B: i32 = 4_064;
const U_R: i32 = -6_596;
const U_G: i32 = -22_188;
const U_B: i32 = 28_784;
const V_R: i32 = 28_784;
const V_G: i32 = -26_145;
const V_B: i32 = -2_639;

const Y_OFFSET: i32 = (16 << 16) + (1 << 15);
/// Chroma is computed from the sum of four pixels: ×2^18 plus rounding.
const C_OFFSET: i32 = (128 << 18) + (1 << 17);

/// Size in bytes of a 4:2:0 frame (both layouts).
pub(crate) fn frame_len(width: usize, height: usize) -> usize {
    width * height + 2 * (width / 2) * (height / 2)
}

#[inline(always)]
fn luma(px: &[u8; 4]) -> u8 {
    let (r, g, b) = (px[0] as i32, px[1] as i32, px[2] as i32);
    ((Y_R * r + Y_G * g + Y_B * b + Y_OFFSET) >> 16) as u8
}

/// (Cb, Cr) of a 2×2 block from the sums of its four pixels' channels.
#[inline(always)]
fn chroma(r: i32, g: i32, b: i32) -> (u8, u8) {
    let u = (U_R * r + U_G * g + U_B * b + C_OFFSET) >> 18;
    let v = (V_R * r + V_G * g + V_B * b + C_OFFSET) >> 18;
    (u as u8, v as u8)
}

/// One plane of a destination picture: rows of `stride` bytes.
pub(crate) struct Plane<'a> {
    pub(crate) data: &'a mut [u8],
    pub(crate) stride: usize,
}

impl Plane<'_> {
    /// The first `len` bytes of row `y`.
    #[inline(always)]
    fn row(&mut self, y: usize, len: usize) -> &mut [u8] {
        &mut self.data[y * self.stride..][..len]
    }
}

/// Where a 4:2:0 picture goes.
pub(crate) enum Planes<'a> {
    /// Separate U and V planes (I420).
    Planar {
        y: Plane<'a>,
        u: Plane<'a>,
        v: Plane<'a>,
    },
    /// One plane of interleaved U/V pairs (NV12).
    SemiPlanar { y: Plane<'a>, uv: Plane<'a> },
}

/// The chroma row produced by one pair of pixel rows.
enum ChromaRow<'a> {
    Planar(&'a mut [u8], &'a mut [u8]),
    SemiPlanar(&'a mut [u8]),
}

/// Converts the pixels of a row pair from `from` (even) on, one 2×2 block
/// at a time.
fn row_pair_scalar(
    top: &[[u8; 4]],
    bottom: &[[u8; 4]],
    y_top: &mut [u8],
    y_bottom: &mut [u8],
    chroma_row: &mut ChromaRow<'_>,
    from: usize,
) {
    for x in (from..y_top.len()).step_by(2) {
        let (t0, t1, b0, b1) = (&top[x], &top[x + 1], &bottom[x], &bottom[x + 1]);
        y_top[x] = luma(t0);
        y_top[x + 1] = luma(t1);
        y_bottom[x] = luma(b0);
        y_bottom[x + 1] = luma(b1);
        let sum = |c: usize| t0[c] as i32 + t1[c] as i32 + b0[c] as i32 + b1[c] as i32;
        let (u, v) = chroma(sum(0), sum(1), sum(2));
        match chroma_row {
            ChromaRow::Planar(u_row, v_row) => {
                u_row[x / 2] = u;
                v_row[x / 2] = v;
            }
            ChromaRow::SemiPlanar(uv_row) => {
                uv_row[x] = u;
                uv_row[x + 1] = v;
            }
        }
    }
}

/// The same conversion with NEON, 16 pixels of each row at a time, in the
/// same integer arithmetic (so with exactly the same results). Returns how
/// many pixels it converted; the rest is left to [`row_pair_scalar`].
///
/// Chroma is computed in wrapping `u32` arithmetic with the magnitudes of
/// the negative coefficients subtracted: the true sum is never negative
/// (the offset of 128 outweighs the largest negative part), so the result
/// and its logical shift are those of the `i32` computation.
#[cfg(target_arch = "aarch64")]
fn row_pair_neon(
    top: &[[u8; 4]],
    bottom: &[[u8; 4]],
    y_top: &mut [u8],
    y_bottom: &mut [u8],
    chroma_row: &mut ChromaRow<'_>,
) -> usize {
    use std::arch::aarch64::*;

    /// Luma of 16 pixels given as channel vectors.
    #[inline(always)]
    fn luma16(r: uint8x16_t, g: uint8x16_t, b: uint8x16_t) -> uint8x16_t {
        // SAFETY: NEON is always present on aarch64; no memory access.
        unsafe {
            let offset = vdupq_n_u32(Y_OFFSET as u32);
            let half = |r: uint16x8_t, g: uint16x8_t, b: uint16x8_t| {
                let lo = vmlal_n_u16(offset, vget_low_u16(r), Y_R as u16);
                let lo = vmlal_n_u16(lo, vget_low_u16(g), Y_G as u16);
                let lo = vmlal_n_u16(lo, vget_low_u16(b), Y_B as u16);
                let hi = vmlal_high_n_u16(offset, r, Y_R as u16);
                let hi = vmlal_high_n_u16(hi, g, Y_G as u16);
                let hi = vmlal_high_n_u16(hi, b, Y_B as u16);
                vmovn_u16(vcombine_u16(vshrn_n_u32::<16>(lo), vshrn_n_u32::<16>(hi)))
            };
            let low = half(
                vmovl_u8(vget_low_u8(r)),
                vmovl_u8(vget_low_u8(g)),
                vmovl_u8(vget_low_u8(b)),
            );
            let high = half(vmovl_high_u8(r), vmovl_high_u8(g), vmovl_high_u8(b));
            vcombine_u8(low, high)
        }
    }

    /// One chroma component of 8 blocks from their channel sums;
    /// `coefficients` are (R, G, B) as (magnitude, negative).
    #[inline(always)]
    fn chroma8(
        r: uint16x8_t,
        g: uint16x8_t,
        b: uint16x8_t,
        coefficients: [(u16, bool); 3],
    ) -> uint8x8_t {
        // SAFETY: as in `luma16`.
        unsafe {
            let offset = vdupq_n_u32(C_OFFSET as u32);
            let mut lo = offset;
            let mut hi = offset;
            for (channel, (k, negative)) in [r, g, b].into_iter().zip(coefficients) {
                if negative {
                    lo = vmlsl_n_u16(lo, vget_low_u16(channel), k);
                    hi = vmlsl_high_n_u16(hi, channel, k);
                } else {
                    lo = vmlal_n_u16(lo, vget_low_u16(channel), k);
                    hi = vmlal_high_n_u16(hi, channel, k);
                }
            }
            let lo = vmovn_u32(vshrq_n_u32::<18>(lo));
            let hi = vmovn_u32(vshrq_n_u32::<18>(hi));
            vmovn_u16(vcombine_u16(lo, hi))
        }
    }

    const fn coefficient(k: i32) -> (u16, bool) {
        (k.unsigned_abs() as u16, k < 0)
    }
    const U: [(u16, bool); 3] = [coefficient(U_R), coefficient(U_G), coefficient(U_B)];
    const V: [(u16, bool); 3] = [coefficient(V_R), coefficient(V_G), coefficient(V_B)];

    let n = y_top.len() / 16 * 16;
    assert!(top.len() >= n && bottom.len() >= n && y_bottom.len() >= n);
    match chroma_row {
        ChromaRow::Planar(u, v) => assert!(u.len() >= n / 2 && v.len() >= n / 2),
        ChromaRow::SemiPlanar(uv) => assert!(uv.len() >= n),
    }
    for x in (0..n).step_by(16) {
        // SAFETY: NEON is always present on aarch64, and every access is
        // within the lengths checked above.
        unsafe {
            let t = vld4q_u8(top.as_ptr().add(x).cast());
            let b = vld4q_u8(bottom.as_ptr().add(x).cast());
            vst1q_u8(y_top.as_mut_ptr().add(x), luma16(t.0, t.1, t.2));
            vst1q_u8(y_bottom.as_mut_ptr().add(x), luma16(b.0, b.1, b.2));
            // Sums of horizontal pairs, then of the two rows.
            let r = vpadalq_u8(vpaddlq_u8(t.0), b.0);
            let g = vpadalq_u8(vpaddlq_u8(t.1), b.1);
            let bl = vpadalq_u8(vpaddlq_u8(t.2), b.2);
            let u = chroma8(r, g, bl, U);
            let v = chroma8(r, g, bl, V);
            match chroma_row {
                ChromaRow::Planar(u_row, v_row) => {
                    vst1_u8(u_row.as_mut_ptr().add(x / 2), u);
                    vst1_u8(v_row.as_mut_ptr().add(x / 2), v);
                }
                ChromaRow::SemiPlanar(uv_row) => {
                    vst2_u8(uv_row.as_mut_ptr().add(x), uint8x8x2_t(u, v));
                }
            }
        }
    }
    n
}

/// Converts a pair of pixel rows using AVX2, 16 pixels of each row at a time,
/// in the exact same integer arithmetic as [`row_pair_scalar`]. Returns how
/// many pixels it converted; the rest is left to [`row_pair_scalar`].
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn row_pair_avx2(
    top: &[[u8; 4]],
    bottom: &[[u8; 4]],
    y_top: &mut [u8],
    y_bottom: &mut [u8],
    chroma_row: &mut ChromaRow<'_>,
) -> usize {
    use std::arch::x86_64::*;

    let n = y_top.len() / 16 * 16;
    assert!(top.len() >= n && bottom.len() >= n && y_bottom.len() >= n);
    match chroma_row {
        ChromaRow::Planar(u, v) => assert!(u.len() >= n / 2 && v.len() >= n / 2),
        ChromaRow::SemiPlanar(uv) => assert!(uv.len() >= n),
    }
    if n == 0 {
        return 0;
    }

    #[inline]
    #[target_feature(enable = "avx2")]
    unsafe fn unpack_rgb(px: __m256i, mask: __m256i) -> (__m256i, __m256i, __m256i) {
        let r = _mm256_and_si256(px, mask);
        let g = _mm256_and_si256(_mm256_srli_epi32::<8>(px), mask);
        let b = _mm256_and_si256(_mm256_srli_epi32::<16>(px), mask);
        (r, g, b)
    }

    #[inline]
    #[target_feature(enable = "avx2")]
    unsafe fn luma8(
        r: __m256i,
        g: __m256i,
        b: __m256i,
        yr: __m256i,
        yg: __m256i,
        yb: __m256i,
        y_off: __m256i,
    ) -> __m256i {
        let sum = _mm256_add_epi32(
            _mm256_add_epi32(_mm256_mullo_epi32(r, yr), _mm256_mullo_epi32(g, yg)),
            _mm256_add_epi32(_mm256_mullo_epi32(b, yb), y_off),
        );
        _mm256_srli_epi32::<16>(sum)
    }

    #[inline]
    #[target_feature(enable = "avx2")]
    unsafe fn pack16_u8(lo: __m256i, hi: __m256i) -> __m128i {
        let p16 = _mm256_packus_epi32(lo, hi);
        let ordered = _mm256_permute4x64_epi64::<0b11_01_10_00>(p16);
        _mm_packus_epi16(
            _mm256_castsi256_si128(ordered),
            _mm256_extracti128_si256::<1>(ordered),
        )
    }

    // SAFETY: AVX2 availability was checked by the caller, and every access
    // is within the lengths asserted above.
    unsafe {
        let mask_ff = _mm256_set1_epi32(0xff);
        let yr = _mm256_set1_epi32(Y_R);
        let yg = _mm256_set1_epi32(Y_G);
        let yb = _mm256_set1_epi32(Y_B);
        let y_off = _mm256_set1_epi32(Y_OFFSET);
        let ur = _mm256_set1_epi32(U_R);
        let ug = _mm256_set1_epi32(U_G);
        let ub = _mm256_set1_epi32(U_B);
        let vr = _mm256_set1_epi32(V_R);
        let vg = _mm256_set1_epi32(V_G);
        let vb = _mm256_set1_epi32(V_B);
        let c_off = _mm256_set1_epi32(C_OFFSET);

        for x in (0..n).step_by(16) {
            let t0 = _mm256_loadu_si256(top.as_ptr().add(x).cast());
            let t1 = _mm256_loadu_si256(top.as_ptr().add(x + 8).cast());
            let b0 = _mm256_loadu_si256(bottom.as_ptr().add(x).cast());
            let b1 = _mm256_loadu_si256(bottom.as_ptr().add(x + 8).cast());

            let (rt0, gt0, bt0) = unpack_rgb(t0, mask_ff);
            let (rt1, gt1, bt1) = unpack_rgb(t1, mask_ff);
            let (rb0, gb0, bb0) = unpack_rgb(b0, mask_ff);
            let (rb1, gb1, bb1) = unpack_rgb(b1, mask_ff);

            let yt_lo = luma8(rt0, gt0, bt0, yr, yg, yb, y_off);
            let yt_hi = luma8(rt1, gt1, bt1, yr, yg, yb, y_off);
            let yb_lo = luma8(rb0, gb0, bb0, yr, yg, yb, y_off);
            let yb_hi = luma8(rb1, gb1, bb1, yr, yg, yb, y_off);

            _mm_storeu_si128(y_top.as_mut_ptr().add(x).cast(), pack16_u8(yt_lo, yt_hi));
            _mm_storeu_si128(y_bottom.as_mut_ptr().add(x).cast(), pack16_u8(yb_lo, yb_hi));

            // Sum 2x2 blocks: vertical pairs, then horizontal pairs across halves.
            let r_sum = _mm256_hadd_epi32(_mm256_add_epi32(rt0, rb0), _mm256_add_epi32(rt1, rb1));
            let g_sum = _mm256_hadd_epi32(_mm256_add_epi32(gt0, gb0), _mm256_add_epi32(gt1, gb1));
            let b_sum = _mm256_hadd_epi32(_mm256_add_epi32(bt0, bb0), _mm256_add_epi32(bt1, bb1));

            let u = _mm256_srli_epi32::<18>(_mm256_add_epi32(
                _mm256_add_epi32(_mm256_mullo_epi32(r_sum, ur), _mm256_mullo_epi32(g_sum, ug)),
                _mm256_add_epi32(_mm256_mullo_epi32(b_sum, ub), c_off),
            ));
            let v = _mm256_srli_epi32::<18>(_mm256_add_epi32(
                _mm256_add_epi32(_mm256_mullo_epi32(r_sum, vr), _mm256_mullo_epi32(g_sum, vg)),
                _mm256_add_epi32(_mm256_mullo_epi32(b_sum, vb), c_off),
            ));

            // Restore [blk0..blk7] from hadd order [blk0, blk1, blk4, blk5 | blk2, blk3, blk6, blk7].
            let u = _mm256_permute4x64_epi64::<0b11_01_10_00>(u);
            let v = _mm256_permute4x64_epi64::<0b11_01_10_00>(v);
            let u16 = _mm_packus_epi32(_mm256_castsi256_si128(u), _mm256_extracti128_si256::<1>(u));
            let v16 = _mm_packus_epi32(_mm256_castsi256_si128(v), _mm256_extracti128_si256::<1>(v));
            let uv8 = _mm_packus_epi16(u16, v16);

            match chroma_row {
                ChromaRow::Planar(u_row, v_row) => {
                    _mm_storel_epi64(u_row.as_mut_ptr().add(x / 2).cast(), uv8);
                    _mm_storel_epi64(
                        v_row.as_mut_ptr().add(x / 2).cast(),
                        _mm_srli_si128::<8>(uv8),
                    );
                }
                ChromaRow::SemiPlanar(uv_row) => {
                    let interleaved = _mm_unpacklo_epi8(uv8, _mm_srli_si128::<8>(uv8));
                    _mm_storeu_si128(uv_row.as_mut_ptr().add(x).cast(), interleaved);
                }
            }
        }
    }
    n
}

/// Converts a pair of pixel rows.
fn row_pair(
    top: &[[u8; 4]],
    bottom: &[[u8; 4]],
    y_top: &mut [u8],
    y_bottom: &mut [u8],
    mut chroma_row: ChromaRow<'_>,
    use_avx2: bool,
) {
    #[cfg(target_arch = "aarch64")]
    let done = {
        let _ = use_avx2;
        row_pair_neon(top, bottom, y_top, y_bottom, &mut chroma_row)
    };
    #[cfg(target_arch = "x86_64")]
    let done = if use_avx2 {
        // SAFETY: `use_avx2` is only true when `is_x86_feature_detected!("avx2")` succeeded.
        unsafe { row_pair_avx2(top, bottom, y_top, y_bottom, &mut chroma_row) }
    } else {
        0
    };
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    let done = {
        let _ = use_avx2;
        0
    };
    row_pair_scalar(top, bottom, y_top, y_bottom, &mut chroma_row, done);
}

/// Converts an RGBA picture of `width` × `height` pixels (rows of
/// `rgba_stride` bytes, top row first, alpha ignored) into `planes`, whose
/// rows must be long enough. `width` and `height` must be even.
pub(crate) fn convert(
    rgba: &[u8],
    rgba_stride: usize,
    width: usize,
    height: usize,
    planes: Planes<'_>,
) {
    assert!(
        width.is_multiple_of(2) && height.is_multiple_of(2),
        "4:2:0 needs even dimensions"
    );
    assert!(rgba_stride >= width * 4, "RGBA stride");
    if width == 0 || height == 0 {
        return;
    }
    assert!(
        rgba.len() >= (height - 1) * rgba_stride + width * 4,
        "RGBA frame size"
    );
    #[cfg(target_arch = "x86_64")]
    let use_avx2 = std::arch::is_x86_feature_detected!("avx2");
    #[cfg(not(target_arch = "x86_64"))]
    let use_avx2 = false;
    enum Chroma<'a> {
        Planar(Plane<'a>, Plane<'a>),
        SemiPlanar(Plane<'a>),
    }
    let (y, mut chroma) = match planes {
        Planes::Planar { y, u, v } => (y, Chroma::Planar(u, v)),
        Planes::SemiPlanar { y, uv } => (y, Chroma::SemiPlanar(uv)),
    };
    for row in 0..height / 2 {
        let top = rgba[2 * row * rgba_stride..][..width * 4]
            .as_chunks::<4>()
            .0;
        let bottom = rgba[(2 * row + 1) * rgba_stride..][..width * 4]
            .as_chunks::<4>()
            .0;
        // Both luma rows at once: split the plane at the bottom one.
        let (upper, lower) = y.data.split_at_mut((2 * row + 1) * y.stride);
        let y_top = &mut upper[2 * row * y.stride..][..width];
        let y_bottom = &mut lower[..width];
        let chroma_row = match &mut chroma {
            Chroma::Planar(u, v) => ChromaRow::Planar(u.row(row, width / 2), v.row(row, width / 2)),
            Chroma::SemiPlanar(uv) => ChromaRow::SemiPlanar(uv.row(row, width)),
        };
        row_pair(top, bottom, y_top, y_bottom, chroma_row, use_avx2);
    }
}

/// Converts an even-aligned sub-rectangle (`x`, `y`, `w`, `h`) of an RGBA
/// picture (`rgba_stride` bytes per row) into the matching region of `planes`.
pub(crate) fn convert_rect(
    rgba: &[u8],
    rgba_stride: usize,
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    planes: Planes<'_>,
) {
    assert!(
        x.is_multiple_of(2) && y.is_multiple_of(2) && w.is_multiple_of(2) && h.is_multiple_of(2),
        "4:2:0 sub-rect must be even-aligned"
    );
    if w == 0 || h == 0 {
        return;
    }
    let rgba_off = y * rgba_stride + x * 4;
    fn slice_plane<'a>(
        p: Plane<'a>,
        row_off: usize,
        col_off: usize,
        rows: usize,
        cols: usize,
    ) -> Plane<'a> {
        let start = row_off * p.stride + col_off;
        let len = (rows - 1) * p.stride + cols;
        Plane {
            data: &mut p.data[start..][..len],
            stride: p.stride,
        }
    }
    let sub_planes = match planes {
        Planes::Planar { y: yp, u, v } => Planes::Planar {
            y: slice_plane(yp, y, x, h, w),
            u: slice_plane(u, y / 2, x / 2, h / 2, w / 2),
            v: slice_plane(v, y / 2, x / 2, h / 2, w / 2),
        },
        Planes::SemiPlanar { y: yp, uv } => Planes::SemiPlanar {
            y: slice_plane(yp, y, x, h, w),
            uv: slice_plane(uv, y / 2, x, h / 2, w),
        },
    };
    convert(&rgba[rgba_off..], rgba_stride, w, h, sub_planes);
}

/// Converts an even-aligned sub-rectangle (`x`, `y`, `w`, `h`) of an RGBA
/// frame (`width` × `height`) in place inside an existing YUV420 buffer `out`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn rgba_to_yuv420_rect(
    rgba: &[u8],
    width: usize,
    height: usize,
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    layout: ChromaLayout,
    out: &mut [u8],
) {
    assert_eq!(rgba.len(), width * height * 4, "RGBA frame size");
    assert_eq!(out.len(), frame_len(width, height), "YUV buffer size");
    assert!(x + w <= width && y + h <= height, "sub-rect out of bounds");
    if w == 0 || h == 0 {
        return;
    }
    let luma_len = width * height;
    let (y_plane, chroma) = out.split_at_mut(luma_len);
    let y_plane = Plane {
        data: y_plane,
        stride: width,
    };
    let planes = match layout {
        ChromaLayout::Planar => {
            let (u, v) = chroma.split_at_mut(luma_len / 4);
            Planes::Planar {
                y: y_plane,
                u: Plane {
                    data: u,
                    stride: width / 2,
                },
                v: Plane {
                    data: v,
                    stride: width / 2,
                },
            }
        }
        ChromaLayout::SemiPlanar => Planes::SemiPlanar {
            y: y_plane,
            uv: Plane {
                data: chroma,
                stride: width,
            },
        },
    };
    convert_rect(rgba, width * 4, x, y, w, h, planes);
}

/// Returns whether `dirty` is a valid non-empty set of even-aligned rectangles
/// inside `width` × `height` covering strictly less than `max_num / max_den`
/// of the frame.
pub(crate) fn can_update_incremental(
    width: usize,
    height: usize,
    dirty: Option<&[DirtyRect]>,
    max_num: usize,
    max_den: usize,
) -> Option<&[DirtyRect]> {
    let rects = dirty.filter(|r| !r.is_empty())?;
    let mut dirty_pixels = 0usize;
    for r in rects {
        let (rx, ry, rw, rh) = (r.x as usize, r.y as usize, r.w as usize, r.h as usize);
        if !rx.is_multiple_of(2)
            || !ry.is_multiple_of(2)
            || !rw.is_multiple_of(2)
            || !rh.is_multiple_of(2)
            || rx.checked_add(rw).is_none_or(|end| end > width)
            || ry.checked_add(rh).is_none_or(|end| end > height)
        {
            return None;
        }
        dirty_pixels = dirty_pixels.saturating_add(rw.saturating_mul(rh));
    }
    let total = width.saturating_mul(height);
    (dirty_pixels.saturating_mul(max_den) < total.saturating_mul(max_num)).then_some(rects)
}

/// Updates `yuv` from `rgba`, converting only `dirty` rectangles when `valid`
/// is true and `dirty` covers strictly less than `max_num / max_den` of the
/// frame; otherwise converts the whole frame and sets `valid = true`. Returns
/// whether incremental conversion was used.
#[allow(clippy::too_many_arguments)]
pub(crate) fn update_yuv420(
    rgba: &[u8],
    width: usize,
    height: usize,
    layout: ChromaLayout,
    yuv: &mut Vec<u8>,
    valid: &mut bool,
    dirty: Option<&[DirtyRect]>,
    max_num: usize,
    max_den: usize,
) -> bool {
    if *valid
        && yuv.len() == frame_len(width, height)
        && let Some(rects) = can_update_incremental(width, height, dirty, max_num, max_den)
    {
        for r in rects {
            rgba_to_yuv420_rect(
                rgba,
                width,
                height,
                r.x as usize,
                r.y as usize,
                r.w as usize,
                r.h as usize,
                layout,
                yuv,
            );
        }
        return true;
    }
    rgba_to_yuv420(rgba, width, height, layout, yuv);
    *valid = true;
    false
}

/// Converts an RGBA frame (top row first, alpha ignored) into `out`, which
/// is resized to [`frame_len`]. `width` and `height` must be even.
pub(crate) fn rgba_to_yuv420(
    rgba: &[u8],
    width: usize,
    height: usize,
    layout: ChromaLayout,
    out: &mut Vec<u8>,
) {
    #[cfg(test)]
    if reference::LEGACY.get() {
        return reference::rgba_to_yuv420(rgba, width, height, layout, out);
    }
    assert_eq!(rgba.len(), width * height * 4, "RGBA frame size");
    let luma_len = width * height;
    out.resize(frame_len(width, height), 0);
    let (y, chroma) = out.split_at_mut(luma_len);
    let y = Plane {
        data: y,
        stride: width,
    };
    let planes = match layout {
        ChromaLayout::Planar => {
            let (u, v) = chroma.split_at_mut(luma_len / 4);
            Planes::Planar {
                y,
                u: Plane {
                    data: u,
                    stride: width / 2,
                },
                v: Plane {
                    data: v,
                    stride: width / 2,
                },
            }
        }
        ChromaLayout::SemiPlanar => Planes::SemiPlanar {
            y,
            uv: Plane {
                data: chroma,
                stride: width,
            },
        },
    };
    convert(rgba, width * 4, width, height, planes);
}

/// The conversion as it was before GH-37, block by block: the reference
/// for the equivalence tests and the "before" of the benchmarks.
#[cfg(test)]
pub(crate) mod reference {
    use super::*;

    thread_local! {
        /// Prepare frames on this thread as before GH-37 (this conversion,
        /// and the copies that went with it), for the benchmarks.
        pub(crate) static LEGACY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    #[inline(always)]
    fn luma(px: &[u8]) -> u8 {
        let (r, g, b) = (px[0] as i32, px[1] as i32, px[2] as i32);
        ((Y_R * r + Y_G * g + Y_B * b + Y_OFFSET) >> 16) as u8
    }

    /// Converts one 2×2 block: writes its four luma samples, returns (Cb, Cr).
    #[inline(always)]
    fn block(top: &[u8], bottom: &[u8], y_top: &mut [u8], y_bottom: &mut [u8]) -> (u8, u8) {
        y_top[0] = luma(&top[0..4]);
        y_top[1] = luma(&top[4..8]);
        y_bottom[0] = luma(&bottom[0..4]);
        y_bottom[1] = luma(&bottom[4..8]);
        let r = top[0] as i32 + top[4] as i32 + bottom[0] as i32 + bottom[4] as i32;
        let g = top[1] as i32 + top[5] as i32 + bottom[1] as i32 + bottom[5] as i32;
        let b = top[2] as i32 + top[6] as i32 + bottom[2] as i32 + bottom[6] as i32;
        let u = (U_R * r + U_G * g + U_B * b + C_OFFSET) >> 18;
        let v = (V_R * r + V_G * g + V_B * b + C_OFFSET) >> 18;
        (u as u8, v as u8)
    }

    pub(crate) fn rgba_to_yuv420(
        rgba: &[u8],
        width: usize,
        height: usize,
        layout: ChromaLayout,
        out: &mut Vec<u8>,
    ) {
        assert!(
            width.is_multiple_of(2) && height.is_multiple_of(2),
            "4:2:0 needs even dimensions"
        );
        assert_eq!(rgba.len(), width * height * 4, "RGBA frame size");
        let luma_len = width * height;
        out.resize(frame_len(width, height), 0);
        if luma_len == 0 {
            return;
        }
        let (y_plane, chroma) = out.split_at_mut(luma_len);
        let row_pairs = rgba
            .chunks_exact(width * 8)
            .zip(y_plane.chunks_exact_mut(width * 2));
        match layout {
            ChromaLayout::Planar => {
                let (u_plane, v_plane) = chroma.split_at_mut(luma_len / 4);
                let chroma_rows = u_plane
                    .chunks_exact_mut(width / 2)
                    .zip(v_plane.chunks_exact_mut(width / 2));
                for ((src, dst), (u_row, v_row)) in row_pairs.zip(chroma_rows) {
                    let (top, bottom) = src.split_at(width * 4);
                    let (y_top, y_bottom) = dst.split_at_mut(width);
                    let blocks = top
                        .chunks_exact(8)
                        .zip(bottom.chunks_exact(8))
                        .zip(y_top.chunks_exact_mut(2).zip(y_bottom.chunks_exact_mut(2)));
                    for (((t, b), (yt, yb)), (u, v)) in
                        blocks.zip(u_row.iter_mut().zip(v_row.iter_mut()))
                    {
                        (*u, *v) = block(t, b, yt, yb);
                    }
                }
            }
            ChromaLayout::SemiPlanar => {
                for ((src, dst), uv_row) in row_pairs.zip(chroma.chunks_exact_mut(width)) {
                    let (top, bottom) = src.split_at(width * 4);
                    let (y_top, y_bottom) = dst.split_at_mut(width);
                    let blocks = top
                        .chunks_exact(8)
                        .zip(bottom.chunks_exact(8))
                        .zip(y_top.chunks_exact_mut(2).zip(y_bottom.chunks_exact_mut(2)));
                    for (((t, b), (yt, yb)), uv) in blocks.zip(uv_row.chunks_exact_mut(2)) {
                        (uv[0], uv[1]) = block(t, b, yt, yb);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(width: usize, height: usize, rgb: [u8; 3]) -> Vec<u8> {
        [rgb[0], rgb[1], rgb[2], 255].repeat(width * height)
    }

    /// Reference conversion in floating point.
    fn reference(rgb: [u8; 3]) -> (f64, f64, f64) {
        let [r, g, b] = rgb.map(|c| c as f64 / 255.0);
        let (kr, kb) = (0.2126, 0.0722);
        let y = kr * r + (1.0 - kr - kb) * g + kb * b;
        let cb = (b - y) / (2.0 * (1.0 - kb));
        let cr = (r - y) / (2.0 * (1.0 - kr));
        (16.0 + 219.0 * y, 128.0 + 224.0 * cb, 128.0 + 224.0 * cr)
    }

    /// `cargo test --release -p molcajete-daemon yuv -- --ignored --nocapture`
    #[test]
    #[ignore = "benchmark"]
    fn conversion_speed() {
        for (w, h) in [(1280, 720), (1920, 1080), (1344, 2176)] {
            let rgba: Vec<u8> = (0..w * h * 4).map(|i| (i * 7 % 255) as u8).collect();
            let mut out = Vec::new();
            for layout in [ChromaLayout::Planar, ChromaLayout::SemiPlanar] {
                let per_frame = |convert: fn(&[u8], usize, usize, ChromaLayout, &mut Vec<u8>),
                                 out: &mut Vec<u8>| {
                    let start = std::time::Instant::now();
                    for _ in 0..50 {
                        convert(std::hint::black_box(&rgba), w, h, layout, out);
                    }
                    start.elapsed() / 50
                };
                let before = per_frame(reference::rgba_to_yuv420, &mut out);
                let after = per_frame(rgba_to_yuv420, &mut out);
                eprintln!(
                    "{layout:?} {w}x{h}: before GH-37 {:.3} ms, now {:.3} ms per frame",
                    before.as_secs_f64() * 1000.0,
                    after.as_secs_f64() * 1000.0
                );
            }
        }
        // Incremental 4 x 64x64 dirty tiles inside a 1920x1080 buffer.
        let (w, h) = (1920, 1080);
        let rgba: Vec<u8> = (0..w * h * 4).map(|i| (i * 7 % 255) as u8).collect();
        for layout in [ChromaLayout::Planar, ChromaLayout::SemiPlanar] {
            let mut out = Vec::new();
            rgba_to_yuv420(&rgba, w, h, layout, &mut out);
            let start = std::time::Instant::now();
            for _ in 0..200 {
                for (rx, ry) in [(64, 64), (320, 128), (640, 512), (1280, 768)] {
                    rgba_to_yuv420_rect(
                        std::hint::black_box(&rgba),
                        w,
                        h,
                        rx,
                        ry,
                        64,
                        64,
                        layout,
                        &mut out,
                    );
                }
            }
            let elapsed = start.elapsed() / 200;
            eprintln!(
                "{layout:?} 1920x1080 4x64x64 dirty tiles: {:.3} ms per frame",
                elapsed.as_secs_f64() * 1000.0
            );
        }
    }

    /// Noise and smooth gradients (all channel values, including extremes).
    fn test_picture(w: usize, h: usize, seed: u32) -> Vec<u8> {
        let mut state = seed.wrapping_mul(2_654_435_761) | 1;
        (0..w * h)
            .flat_map(|i| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                let (x, y) = (i % w, i / w);
                if (x / 7 + y / 5) % 3 == 0 {
                    state.to_le_bytes()
                } else {
                    [(x * 255 / w) as u8, (y * 255 / h) as u8, (x ^ y) as u8, 255]
                }
            })
            .collect()
    }

    #[test]
    fn matches_the_previous_conversion_exactly() {
        // Widths around the chunk size and its multiples, odd chunk counts.
        for (w, h) in [
            (2, 2),
            (6, 4),
            (62, 2),
            (64, 6),
            (66, 4),
            (130, 10),
            (202, 130),
        ] {
            for seed in 0..3 {
                let rgba = test_picture(w, h, seed);
                for layout in [ChromaLayout::Planar, ChromaLayout::SemiPlanar] {
                    let (mut old, mut new) = (Vec::new(), Vec::new());
                    reference::rgba_to_yuv420(&rgba, w, h, layout, &mut old);
                    rgba_to_yuv420(&rgba, w, h, layout, &mut new);
                    assert_eq!(old, new, "{w}x{h} {layout:?} seed {seed}");
                }
            }
        }
        // Every value of every channel, against flat colours.
        for value in 0..=255u8 {
            for channel in 0..3 {
                let mut px = [0, 0, 0, 255];
                px[channel] = value;
                let rgba = px.repeat(4 * 2);
                let (mut old, mut new) = (Vec::new(), Vec::new());
                reference::rgba_to_yuv420(&rgba, 4, 2, ChromaLayout::SemiPlanar, &mut old);
                rgba_to_yuv420(&rgba, 4, 2, ChromaLayout::SemiPlanar, &mut new);
                assert_eq!(old, new, "channel {channel} = {value}");
            }
        }
    }

    /// The portable path (all of a row where there is no SIMD path, the
    /// last pixels of a row where there is) on whole rows.
    #[test]
    fn scalar_path_matches_the_previous_conversion() {
        let (w, h) = (66, 6);
        let rgba = test_picture(w, h, 3);
        let mut expected = Vec::new();
        reference::rgba_to_yuv420(&rgba, w, h, ChromaLayout::Planar, &mut expected);
        let mut out = vec![0; frame_len(w, h)];
        let (y, chroma) = out.split_at_mut(w * h);
        let (u, v) = chroma.split_at_mut(w * h / 4);
        let pixels = rgba.as_chunks::<4>().0;
        for row in 0..h / 2 {
            let (upper, lower) = y.split_at_mut((2 * row + 1) * w);
            row_pair_scalar(
                &pixels[2 * row * w..][..w],
                &pixels[(2 * row + 1) * w..][..w],
                &mut upper[2 * row * w..],
                &mut lower[..w],
                &mut ChromaRow::Planar(
                    &mut u[row * w / 2..][..w / 2],
                    &mut v[row * w / 2..][..w / 2],
                ),
                0,
            );
        }
        assert_eq!(out, expected);
    }

    #[test]
    fn converts_from_and_into_strided_buffers() {
        let (w, h) = (70, 6);
        let rgba = test_picture(w, h, 7);
        let mut expected = Vec::new();
        rgba_to_yuv420(&rgba, w, h, ChromaLayout::SemiPlanar, &mut expected);

        // The picture inside a wider buffer, into planes with padding.
        let (src_stride, y_stride, uv_stride) = (w * 4 + 36, w + 10, w + 6);
        let mut src = vec![0xaa; src_stride * h];
        for (row, line) in rgba.chunks_exact(w * 4).enumerate() {
            src[row * src_stride..][..w * 4].copy_from_slice(line);
        }
        let mut y = vec![0x55; y_stride * h];
        let mut uv = vec![0x55; uv_stride * h / 2];
        convert(
            &src,
            src_stride,
            w,
            h,
            Planes::SemiPlanar {
                y: Plane {
                    data: &mut y,
                    stride: y_stride,
                },
                uv: Plane {
                    data: &mut uv,
                    stride: uv_stride,
                },
            },
        );
        for row in 0..h {
            assert_eq!(y[row * y_stride..][..w], expected[row * w..][..w]);
            assert!(
                y[row * y_stride + w..][..y_stride - w]
                    .iter()
                    .all(|&b| b == 0x55)
            );
        }
        for row in 0..h / 2 {
            assert_eq!(uv[row * uv_stride..][..w], expected[w * h + row * w..][..w]);
        }
    }

    #[test]
    fn coefficients_match_bt709() {
        let scale = 65536.0;
        let ys = 219.0 / 255.0;
        let cs = 224.0 / 255.0;
        let close = |fixed: i32, exact: f64| (fixed as f64 - exact * scale).abs() <= 1.0;
        assert!(close(Y_R, 0.2126 * ys));
        assert!(close(Y_G, 0.7152 * ys));
        assert!(close(Y_B, 0.0722 * ys));
        assert!(close(U_R, -0.2126 / 1.8556 * cs));
        assert!(close(U_G, -0.7152 / 1.8556 * cs));
        assert!(close(U_B, 0.5 * cs));
        assert!(close(V_R, 0.5 * cs));
        assert!(close(V_G, -0.7152 / 1.5748 * cs));
        assert!(close(V_B, -0.0722 / 1.5748 * cs));
        assert_eq!(U_R + U_G + U_B, 0);
        assert_eq!(V_R + V_G + V_B, 0);
    }

    #[test]
    fn solid_colours_convert_within_rounding() {
        let colours = [
            [0, 0, 0],
            [255, 255, 255],
            [128, 128, 128],
            [255, 0, 0],
            [0, 255, 0],
            [0, 0, 255],
            [12, 200, 77],
        ];
        for rgb in colours {
            let mut out = Vec::new();
            rgba_to_yuv420(&solid(4, 2, rgb), 4, 2, ChromaLayout::Planar, &mut out);
            assert_eq!(out.len(), 8 + 2 + 2);
            let (y, u, v) = reference(rgb);
            for &sample in &out[..8] {
                assert!(
                    (sample as f64 - y).abs() <= 0.51,
                    "{rgb:?}: Y {sample} vs {y}"
                );
            }
            assert!(
                (out[8] as f64 - u).abs() <= 0.51,
                "{rgb:?}: U {} vs {u}",
                out[8]
            );
            assert!(
                (out[10] as f64 - v).abs() <= 0.51,
                "{rgb:?}: V {} vs {v}",
                out[10]
            );
        }
    }

    #[test]
    fn limited_range_extremes() {
        let mut out = Vec::new();
        rgba_to_yuv420(
            &solid(2, 2, [0, 0, 0]),
            2,
            2,
            ChromaLayout::Planar,
            &mut out,
        );
        assert_eq!(out, [16, 16, 16, 16, 128, 128]);
        rgba_to_yuv420(
            &solid(2, 2, [255, 255, 255]),
            2,
            2,
            ChromaLayout::Planar,
            &mut out,
        );
        assert_eq!(out, [235, 235, 235, 235, 128, 128]);
    }

    #[test]
    fn chroma_is_the_block_average_and_layouts_agree() {
        let (w, h) = (6, 4);
        let rgba: Vec<u8> = (0..w * h * 4).map(|i| (i * 37 % 251) as u8).collect();
        let mut planar = Vec::new();
        let mut nv12 = Vec::new();
        rgba_to_yuv420(&rgba, w, h, ChromaLayout::Planar, &mut planar);
        rgba_to_yuv420(&rgba, w, h, ChromaLayout::SemiPlanar, &mut nv12);
        assert_eq!(planar.len(), frame_len(w, h));
        assert_eq!(planar[..w * h], nv12[..w * h]);
        let chroma = (w / 2) * (h / 2);
        for i in 0..chroma {
            assert_eq!(planar[w * h + i], nv12[w * h + 2 * i], "U {i}");
            assert_eq!(planar[w * h + chroma + i], nv12[w * h + 2 * i + 1], "V {i}");
        }
        // Block (1, 1) covers pixels (2..4, 2..4).
        let px = |x: usize, y: usize| {
            let o = (y * w + x) * 4;
            [rgba[o], rgba[o + 1], rgba[o + 2]].map(|c| c as f64)
        };
        let mut sum = [0.0; 3];
        for (x, y) in [(2, 2), (3, 2), (2, 3), (3, 3)] {
            for (s, c) in sum.iter_mut().zip(px(x, y)) {
                *s += c / 4.0;
            }
        }
        let avg = sum.map(|c| c.round() as u8);
        let (_, u, v) = reference(avg);
        let index = w / 2 + 1;
        assert!((planar[w * h + index] as f64 - u).abs() <= 1.0);
        assert!((planar[w * h + chroma + index] as f64 - v).abs() <= 1.0);
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn avx2_matches_reference() {
        if !std::arch::is_x86_feature_detected!("avx2") {
            return;
        }
        for (w, h) in [(16, 2), (32, 4), (48, 6), (64, 4), (130, 6)] {
            let rgba = test_picture(w, h, 9);
            for layout in [ChromaLayout::Planar, ChromaLayout::SemiPlanar] {
                let mut expected = Vec::new();
                reference::rgba_to_yuv420(&rgba, w, h, layout, &mut expected);
                let mut actual = Vec::new();
                rgba_to_yuv420(&rgba, w, h, layout, &mut actual);
                assert_eq!(actual, expected, "avx2 {w}x{h} {layout:?}");
            }
        }
    }

    #[test]
    fn convert_rect_matches_full_conversion() {
        let (w, h) = (198, 134);
        let mut rgba = test_picture(w, h, 11);
        let mut mutated = test_picture(w, h, 99);
        let rects = [
            (0, 0, 18, 12),
            (64, 32, 64, 64),
            (160, 100, 38, 34), // touches right & bottom edges, non-16 width
        ];
        for layout in [ChromaLayout::Planar, ChromaLayout::SemiPlanar] {
            let mut yuv = Vec::new();
            rgba_to_yuv420(&rgba, w, h, layout, &mut yuv);
            let mut updated_rgba = rgba.clone();
            for &(rx, ry, rw, rh) in &rects {
                for row in ry..ry + rh {
                    let off = (row * w + rx) * 4;
                    let len = rw * 4;
                    updated_rgba[off..][..len].copy_from_slice(&mutated[off..][..len]);
                }
            }
            for &(rx, ry, rw, rh) in &rects {
                rgba_to_yuv420_rect(&updated_rgba, w, h, rx, ry, rw, rh, layout, &mut yuv);
            }
            let mut expected = Vec::new();
            rgba_to_yuv420(&updated_rgba, w, h, layout, &mut expected);
            assert_eq!(yuv, expected, "convert_rect {layout:?}");
            // Keep `rgba` and `mutated` untouched for next layout.
            let _ = (&mut rgba, &mut mutated);
        }
    }
}
