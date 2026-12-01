//! GPU surfaces, bitmap cache, and WebGL2 YUV/AVC444 shaders for MS-RDPEGFX
//! passthrough rendering.

use std::collections::HashMap;

use molcajete_protocol::egfx_stream::{Avc444Version, Avc444View, Rect16};
use web_sys::{WebGl2RenderingContext as GL, WebGlProgram, WebGlTexture, WebGlUniformLocation};

use super::{ColorTarget, Renderer, RendererError, Surface, projection};
use crate::egfx::{YuvFormat, YuvPlanes};
use crate::geom::Rect;

/// Matches IronRDP's compositor memory ceiling (256 MiB across surfaces + cache).
const MAX_EGFX_BYTES: usize = 256 * 1024 * 1024;
const MACROBLOCK: u32 = 16;

pub(super) struct EgfxPrograms {
    pub avc420: WebGlProgram,
    pub avc420_proj: Option<WebGlUniformLocation>,
    pub avc420_y: Option<WebGlUniformLocation>,
    pub avc420_u: Option<WebGlUniformLocation>,
    pub avc420_v: Option<WebGlUniformLocation>,
    pub avc420_nv12: Option<WebGlUniformLocation>,

    pub avc444_main: WebGlProgram,
    pub main_proj: Option<WebGlUniformLocation>,
    pub main_y: Option<WebGlUniformLocation>,
    pub main_u: Option<WebGlUniformLocation>,
    pub main_v: Option<WebGlUniformLocation>,
    pub main_nv12: Option<WebGlUniformLocation>,

    pub avc444_aux: WebGlProgram,
    pub aux_proj: Option<WebGlUniformLocation>,
    pub aux_y: Option<WebGlUniformLocation>,
    pub aux_u: Option<WebGlUniformLocation>,
    pub aux_v: Option<WebGlUniformLocation>,
    pub aux_nv12: Option<WebGlUniformLocation>,
    pub aux_version: Option<WebGlUniformLocation>,
    pub aux_half_w: Option<WebGlUniformLocation>,
    pub aux_quarter_w: Option<WebGlUniformLocation>,

    pub to_rgba: WebGlProgram,
    pub rgba_proj: Option<WebGlUniformLocation>,
    pub rgba_yuv: Option<WebGlUniformLocation>,
}

impl EgfxPrograms {
    pub(super) fn create(
        gl: &GL,
        link: impl Fn(&GL, &str) -> Result<WebGlProgram, RendererError>,
    ) -> Result<Self, RendererError> {
        let loc = |p: &WebGlProgram, n: &str| gl.get_uniform_location(p, n);
        let avc420 = link(gl, super::shaders::EGFX_AVC420_FRAGMENT)?;
        let avc444_main = link(gl, super::shaders::EGFX_AVC444_MAIN_FRAGMENT)?;
        let avc444_aux = link(gl, super::shaders::EGFX_AVC444_AUX_FRAGMENT)?;
        let to_rgba = link(gl, super::shaders::EGFX_AVC444_TO_RGBA_FRAGMENT)?;
        Ok(Self {
            avc420_proj: loc(&avc420, "u_proj"),
            avc420_y: loc(&avc420, "u_y"),
            avc420_u: loc(&avc420, "u_u"),
            avc420_v: loc(&avc420, "u_v"),
            avc420_nv12: loc(&avc420, "u_nv12"),
            main_proj: loc(&avc444_main, "u_proj"),
            main_y: loc(&avc444_main, "u_y"),
            main_u: loc(&avc444_main, "u_u"),
            main_v: loc(&avc444_main, "u_v"),
            main_nv12: loc(&avc444_main, "u_nv12"),
            aux_proj: loc(&avc444_aux, "u_proj"),
            aux_y: loc(&avc444_aux, "u_y"),
            aux_u: loc(&avc444_aux, "u_u"),
            aux_v: loc(&avc444_aux, "u_v"),
            aux_nv12: loc(&avc444_aux, "u_nv12"),
            aux_version: loc(&avc444_aux, "u_version"),
            aux_half_w: loc(&avc444_aux, "u_half_w"),
            aux_quarter_w: loc(&avc444_aux, "u_quarter_w"),
            rgba_proj: loc(&to_rgba, "u_proj"),
            rgba_yuv: loc(&to_rgba, "u_yuv"),
            avc420,
            avc444_main,
            avc444_aux,
            to_rgba,
        })
    }
}

struct Mapping {
    origin_x: u16,
    origin_y: u16,
    target_width: u16,
    target_height: u16,
}

struct PlaneTex {
    gl: GL,
    tex: WebGlTexture,
    w: u32,
    h: u32,
    internal_format: u32,
}

impl Drop for PlaneTex {
    fn drop(&mut self) {
        self.gl.delete_texture(Some(&self.tex));
    }
}

struct EgfxSurface {
    width: u16,
    height: u16,
    rgba: ColorTarget,
    rgba_bytes: usize,
    yuv444: Option<ColorTarget>,
    yuv_bytes: usize,
    mapping: Option<Mapping>,
    rgba_dirty: Vec<Rect>,
    yuv_dirty: Vec<Rect16>,
}

struct CachedTile {
    target: ColorTarget,
    bytes: usize,
}

#[derive(Default)]
pub(super) struct EgfxState {
    surfaces: HashMap<u16, EgfxSurface>,
    cache: HashMap<u16, CachedTile>,
    y_plane: Option<PlaneTex>,
    u_plane: Option<PlaneTex>,
    v_plane: Option<PlaneTex>,
    allocated_bytes: usize,
    output_width: u16,
    output_height: u16,
}

impl EgfxState {
    pub(super) fn clear_gpu(&mut self) {
        self.surfaces.clear();
        self.cache.clear();
        self.y_plane = None;
        self.u_plane = None;
        self.v_plane = None;
        self.allocated_bytes = 0;
    }

    fn charge(&mut self, bytes: usize) -> bool {
        match self.allocated_bytes.checked_add(bytes) {
            Some(total) if total <= MAX_EGFX_BYTES => {
                self.allocated_bytes = total;
                true
            }
            _ => false,
        }
    }

    fn release(&mut self, bytes: usize) {
        self.allocated_bytes = self.allocated_bytes.saturating_sub(bytes);
    }
}

fn clip_rect(r: Rect16, w: u16, h: u16) -> Option<Rect> {
    let left = r.left.min(w);
    let top = r.top.min(h);
    let right = r.right.min(w);
    let bottom = r.bottom.min(h);
    (left < right && top < bottom).then(|| Rect {
        x: i32::from(left),
        y: i32::from(top),
        w: i32::from(right - left),
        h: i32::from(bottom - top),
    })
}

fn chroma_block_rect(r: Rect16, w: u16, h: u16) -> Option<Rect> {
    let left = r.left & !1;
    let top = r.top & !1;
    let right = r.right.min(w).next_multiple_of(2);
    let bottom = r.bottom.min(h).next_multiple_of(2);
    (left < right && top < bottom).then(|| Rect {
        x: i32::from(left),
        y: i32::from(top),
        w: i32::from(right - left),
        h: i32::from(bottom - top),
    })
}

fn union_rect(acc: Option<Rect>, r: Rect) -> Option<Rect> {
    Some(match acc {
        None => r,
        Some(a) => {
            let x = a.x.min(r.x);
            let y = a.y.min(r.y);
            let right = a.right().max(r.right());
            let bottom = a.bottom().max(r.bottom());
            Rect::new(x, y, right - x, bottom - y)
        }
    })
}

fn dedupe_push(list: &mut Vec<Rect>, rect: Rect) {
    if !rect.is_empty() && !list.contains(&rect) {
        list.push(rect);
    }
}

impl Renderer {
    fn ensure_plane_tex<'a>(
        gl: &GL,
        slot: &'a mut Option<PlaneTex>,
        w: u32,
        h: u32,
        internal_format: u32,
        max_tex: u32,
    ) -> Result<&'a WebGlTexture, RendererError> {
        let rw = w.max(1).min(max_tex);
        let rh = h.max(1).min(max_tex);
        let fits = slot
            .as_ref()
            .is_some_and(|p| p.w >= rw && p.h >= rh && p.internal_format == internal_format);
        if !fits {
            let (cw, ch) = slot
                .as_ref()
                .filter(|p| p.internal_format == internal_format)
                .map(|p| (p.w, p.h))
                .unwrap_or((0, 0));
            let nw = rw.max(cw).min(max_tex);
            let nh = rh.max(ch).min(max_tex);
            let tex = gl
                .create_texture()
                .ok_or_else(|| RendererError("createTexture failed".into()))?;
            gl.bind_texture(GL::TEXTURE_2D, Some(&tex));
            gl.tex_storage_2d(GL::TEXTURE_2D, 1, internal_format, nw as i32, nh as i32);
            gl.tex_parameteri(GL::TEXTURE_2D, GL::TEXTURE_MIN_FILTER, GL::NEAREST as i32);
            gl.tex_parameteri(GL::TEXTURE_2D, GL::TEXTURE_MAG_FILTER, GL::NEAREST as i32);
            gl.tex_parameteri(GL::TEXTURE_2D, GL::TEXTURE_WRAP_S, GL::CLAMP_TO_EDGE as i32);
            gl.tex_parameteri(GL::TEXTURE_2D, GL::TEXTURE_WRAP_T, GL::CLAMP_TO_EDGE as i32);
            *slot = Some(PlaneTex {
                gl: gl.clone(),
                tex,
                w: nw,
                h: nh,
                internal_format,
            });
        }
        Ok(&slot.as_ref().expect("plane tex").tex)
    }

    #[allow(clippy::too_many_arguments)]
    fn upload_plane(
        gl: &GL,
        tex: &WebGlTexture,
        src_x: u32,
        src_y: u32,
        dst_x: u32,
        dst_y: u32,
        w: u32,
        h: u32,
        format: u32,
        bpp: usize,
        stride_bytes: usize,
        plane_offset: usize,
        planes: &YuvPlanes,
    ) -> Result<(), RendererError> {
        if w == 0 || h == 0 || stride_bytes < (src_x as usize + w as usize) * bpp {
            return Err(RendererError("invalid YUV plane dimensions".into()));
        }
        let start = plane_offset + src_y as usize * stride_bytes + src_x as usize * bpp;
        let needed = (h as usize - 1) * stride_bytes + w as usize * bpp;
        let Some(view) = planes.slice(start, needed) else {
            return Err(RendererError(format!(
                "truncated YUV plane buffer: src=({src_x},{src_y}) size={w}x{h} stride={stride_bytes} bpp={bpp} start={start} needed={needed} have={}",
                planes.byte_len()
            )));
        };
        gl.bind_texture(GL::TEXTURE_2D, Some(tex));
        gl.pixel_storei(GL::UNPACK_PREMULTIPLY_ALPHA_WEBGL, 0);
        gl.pixel_storei(GL::UNPACK_ALIGNMENT, 1);
        if stride_bytes.is_multiple_of(bpp) {
            gl.pixel_storei(GL::UNPACK_ROW_LENGTH, (stride_bytes / bpp) as i32);
            let res = gl
                .tex_sub_image_2d_with_i32_and_i32_and_u32_and_type_and_opt_array_buffer_view(
                    GL::TEXTURE_2D,
                    0,
                    dst_x as i32,
                    dst_y as i32,
                    w as i32,
                    h as i32,
                    format,
                    GL::UNSIGNED_BYTE,
                    Some(view.as_ref()),
                );
            gl.pixel_storei(GL::UNPACK_ROW_LENGTH, 0);
            gl.pixel_storei(GL::UNPACK_ALIGNMENT, 4);
            gl.pixel_storei(GL::UNPACK_PREMULTIPLY_ALPHA_WEBGL, 1);
            res?;
        } else {
            let row_bytes = w as usize * bpp;
            for row in 0..h as usize {
                let row_start = start + row * stride_bytes;
                let Some(row_view) = planes.slice(row_start, row_bytes) else {
                    gl.pixel_storei(GL::UNPACK_ALIGNMENT, 4);
                    gl.pixel_storei(GL::UNPACK_PREMULTIPLY_ALPHA_WEBGL, 1);
                    return Err(RendererError("truncated YUV plane row".into()));
                };
                if let Err(err) = gl
                    .tex_sub_image_2d_with_i32_and_i32_and_u32_and_type_and_opt_array_buffer_view(
                        GL::TEXTURE_2D,
                        0,
                        dst_x as i32,
                        dst_y as i32 + row as i32,
                        w as i32,
                        1,
                        format,
                        GL::UNSIGNED_BYTE,
                        Some(row_view.as_ref()),
                    )
                {
                    gl.pixel_storei(GL::UNPACK_ALIGNMENT, 4);
                    gl.pixel_storei(GL::UNPACK_PREMULTIPLY_ALPHA_WEBGL, 1);
                    return Err(err.into());
                }
            }
            gl.pixel_storei(GL::UNPACK_ALIGNMENT, 4);
            gl.pixel_storei(GL::UNPACK_PREMULTIPLY_ALPHA_WEBGL, 1);
        }
        Ok(())
    }

    /// Uploads `planes` into reusable staging textures (`R8` + `RG8`/`R8`) and
    /// returns `(nv12_flag, y_tex, u_tex, v_tex)`. When `region` is given, only
    /// the even-aligned dirty bounding box is uploaded while preserving full-frame
    /// texel coordinates.
    fn upload_yuv_planes(
        &mut self,
        planes: &YuvPlanes,
        region: Option<Rect>,
    ) -> Result<(bool, WebGlTexture, WebGlTexture, WebGlTexture), RendererError> {
        let gl = self.gl.clone();
        let max_tex = self.max_texture_size;
        let w = planes.display_width.min(max_tex);
        let h = planes.display_height.min(max_tex);
        let cw = w.div_ceil(2);
        let ch = h.div_ceil(2);

        let (ux0, uy0, uw, uh) = match region {
            Some(r) => {
                let x0 = (r.x.max(0) as u32) & !1;
                let y0 = (r.y.max(0) as u32) & !1;
                let x1 = (r.right().max(0) as u32).next_multiple_of(2).min(w);
                let y1 = (r.bottom().max(0) as u32).next_multiple_of(2).min(h);
                if x0 >= x1 || y0 >= y1 {
                    (0, 0, w, h)
                } else {
                    (x0, y0, x1 - x0, y1 - y0)
                }
            }
            None => (0, 0, w, h),
        };
        let cx0 = ux0 / 2;
        let cy0 = uy0 / 2;
        let cuw = uw.div_ceil(2).min(cw.saturating_sub(cx0));
        let cuh = uh.div_ceil(2).min(ch.saturating_sub(cy0));

        let y_tex =
            Self::ensure_plane_tex(&gl, &mut self.egfx.y_plane, w, h, GL::R8, max_tex)?.clone();
        Self::upload_plane(
            &gl,
            &y_tex,
            ux0,
            uy0,
            ux0,
            uy0,
            uw,
            uh,
            GL::RED,
            1,
            planes.y_stride,
            planes.y_offset,
            planes,
        )?;

        let nv12 = planes.format == YuvFormat::Nv12;
        let u_fmt = if nv12 { GL::RG8 } else { GL::R8 };
        let u_tex =
            Self::ensure_plane_tex(&gl, &mut self.egfx.u_plane, cw, ch, u_fmt, max_tex)?.clone();
        Self::upload_plane(
            &gl,
            &u_tex,
            cx0,
            cy0,
            cx0,
            cy0,
            cuw,
            cuh,
            if nv12 { GL::RG } else { GL::RED },
            if nv12 { 2 } else { 1 },
            planes.u_stride,
            planes.u_offset,
            planes,
        )?;

        let v_tex = if nv12 {
            self.res.white.clone()
        } else {
            let v_tex =
                Self::ensure_plane_tex(&gl, &mut self.egfx.v_plane, cw, ch, GL::R8, max_tex)?
                    .clone();
            Self::upload_plane(
                &gl,
                &v_tex,
                cx0,
                cy0,
                cx0,
                cy0,
                cuw,
                cuh,
                GL::RED,
                1,
                planes.v_stride,
                planes.v_offset,
                planes,
            )?;
            v_tex
        };
        Ok((nv12, y_tex, u_tex, v_tex))
    }

    fn bind_yuv_samplers(
        &self,
        nv12: bool,
        y_tex: &WebGlTexture,
        u_tex: &WebGlTexture,
        v_tex: &WebGlTexture,
        locs: (
            Option<&WebGlUniformLocation>,
            Option<&WebGlUniformLocation>,
            Option<&WebGlUniformLocation>,
            Option<&WebGlUniformLocation>,
        ),
    ) {
        let gl = &self.gl;
        for unit in 0..3 {
            gl.bind_sampler(unit, Some(&self.res.nearest));
        }
        gl.active_texture(GL::TEXTURE0);
        gl.bind_texture(GL::TEXTURE_2D, Some(y_tex));
        gl.uniform1i(locs.0, 0);
        gl.active_texture(GL::TEXTURE1);
        gl.bind_texture(GL::TEXTURE_2D, Some(u_tex));
        gl.uniform1i(locs.1, 1);
        gl.active_texture(GL::TEXTURE2);
        gl.bind_texture(GL::TEXTURE_2D, Some(v_tex));
        gl.uniform1i(locs.2, 2);
        gl.uniform1i(locs.3, i32::from(nv12));
        gl.active_texture(GL::TEXTURE0);
    }

    /// Converts pending AVC444 `yuv_dirty` rects on `surface_id` into its
    /// `rgba` target (one pass per unique dirty rect).
    fn materialize_egfx_yuv(&mut self, surface_id: u16) {
        let Some(surf) = self.egfx.surfaces.get_mut(&surface_id) else {
            return;
        };
        if surf.yuv_dirty.is_empty() {
            return;
        }
        let dirty_raw = std::mem::take(&mut surf.yuv_dirty);
        let Some(yuv) = surf.yuv444.as_ref() else {
            return;
        };
        let (sw, sh) = (surf.width, surf.height);
        let (yuv_tex, rgba_fbo, rw, rh) = (
            yuv.tex.clone(),
            surf.rgba.fbo.clone(),
            surf.rgba.w,
            surf.rgba.h,
        );
        let mut rects = Vec::with_capacity(dirty_raw.len());
        for raw in dirty_raw {
            if let Some(r) = clip_rect(raw, sw, sh) {
                dedupe_push(&mut rects, r);
            }
        }
        if rects.is_empty() {
            return;
        }
        let gl = self.gl.clone();
        self.bind_target(Some(&rgba_fbo), rw, rh);
        gl.disable(GL::BLEND);
        gl.color_mask(true, true, true, true);
        gl.bind_sampler(0, Some(&self.res.nearest));
        gl.use_program(Some(&self.res.programs.egfx.to_rgba));
        gl.uniform_matrix3fv_with_f32_array(
            self.res.programs.egfx.rgba_proj.as_ref(),
            false,
            &projection(rw, rh, false),
        );
        gl.active_texture(GL::TEXTURE0);
        gl.bind_texture(GL::TEXTURE_2D, Some(&yuv_tex));
        gl.uniform1i(self.res.programs.egfx.rgba_yuv.as_ref(), 0);
        for &r in &rects {
            self.scissor(Some(r));
            self.push_rect(r, [0.0; 4], [1.0; 4]);
            self.flush_triangles();
            if let Some(s) = self.egfx.surfaces.get_mut(&surface_id) {
                dedupe_push(&mut s.rgba_dirty, r);
            }
        }
        self.scissor(None);
    }

    pub fn egfx_reset(&mut self) {
        self.egfx.clear_gpu();
    }

    pub fn egfx_reset_graphics(&mut self, width: u16, height: u16) {
        self.egfx.output_width = width;
        self.egfx.output_height = height;
        let dropped: usize = self
            .egfx
            .surfaces
            .drain()
            .map(|(_, s)| s.rgba_bytes + s.yuv_bytes)
            .sum();
        self.egfx.release(dropped);
    }

    pub fn egfx_create_surface(&mut self, surface_id: u16, width: u16, height: u16) {
        if self.lost || width == 0 || height == 0 {
            return;
        }
        if u32::from(width).next_multiple_of(MACROBLOCK) > self.max_texture_size
            || u32::from(height).next_multiple_of(MACROBLOCK) > self.max_texture_size
        {
            return;
        }
        if let Some(old) = self.egfx.surfaces.remove(&surface_id) {
            self.egfx.release(old.rgba_bytes + old.yuv_bytes);
        }
        let rgba_bytes = usize::from(width) * usize::from(height) * 4;
        if !self.egfx.charge(rgba_bytes) {
            return;
        }
        let Some((tex, fbo)) =
            self.new_color_texture(u32::from(width), u32::from(height), GL::RGBA8)
        else {
            self.egfx.release(rgba_bytes);
            return;
        };
        self.egfx.surfaces.insert(
            surface_id,
            EgfxSurface {
                width,
                height,
                rgba: ColorTarget {
                    gl: self.gl.clone(),
                    tex,
                    fbo,
                    w: u32::from(width),
                    h: u32::from(height),
                },
                rgba_bytes,
                yuv444: None,
                yuv_bytes: 0,
                mapping: None,
                rgba_dirty: Vec::new(),
                yuv_dirty: Vec::new(),
            },
        );
    }

    pub fn egfx_delete_surface(&mut self, surface_id: u16) {
        if let Some(old) = self.egfx.surfaces.remove(&surface_id) {
            self.egfx.release(old.rgba_bytes + old.yuv_bytes);
        }
    }

    pub fn egfx_map_surface(
        &mut self,
        surface_id: u16,
        origin_x: u16,
        origin_y: u16,
        target_width: u16,
        target_height: u16,
    ) {
        let Some(surf) = self.egfx.surfaces.get_mut(&surface_id) else {
            return;
        };
        surf.mapping = Some(Mapping {
            origin_x,
            origin_y,
            target_width,
            target_height,
        });
        let full = Rect::new(0, 0, i32::from(surf.width), i32::from(surf.height));
        dedupe_push(&mut surf.rgba_dirty, full);
    }

    pub fn egfx_avc420(&mut self, surface_id: u16, rects: &[Rect16], planes: &YuvPlanes) {
        if self.lost {
            return;
        }
        let Some((sw, sh, rgba_fbo, rw, rh)) = self
            .egfx
            .surfaces
            .get(&surface_id)
            .map(|s| (s.width, s.height, s.rgba.fbo.clone(), s.rgba.w, s.rgba.h))
        else {
            return;
        };
        let draw_rects: Vec<Rect> = if rects.is_empty() {
            vec![Rect::new(0, 0, i32::from(sw), i32::from(sh))]
        } else {
            rects.iter().filter_map(|&r| clip_rect(r, sw, sh)).collect()
        };
        if draw_rects.is_empty() {
            return;
        }
        let region = draw_rects.iter().copied().fold(None, union_rect);
        let (nv12, y_tex, u_tex, v_tex) = match self.upload_yuv_planes(planes, region) {
            Ok(res) => res,
            Err(err) => {
                web_sys::console::warn_1(&format!("egfx avc420 upload failed: {}", err.0).into());
                return;
            }
        };
        let gl = self.gl.clone();
        self.bind_target(Some(&rgba_fbo), rw, rh);
        gl.disable(GL::BLEND);
        gl.color_mask(true, true, true, true);
        gl.use_program(Some(&self.res.programs.egfx.avc420));
        gl.uniform_matrix3fv_with_f32_array(
            self.res.programs.egfx.avc420_proj.as_ref(),
            false,
            &projection(rw, rh, false),
        );
        self.bind_yuv_samplers(
            nv12,
            &y_tex,
            &u_tex,
            &v_tex,
            (
                self.res.programs.egfx.avc420_y.as_ref(),
                self.res.programs.egfx.avc420_u.as_ref(),
                self.res.programs.egfx.avc420_v.as_ref(),
                self.res.programs.egfx.avc420_nv12.as_ref(),
            ),
        );
        for &r in &draw_rects {
            self.scissor(Some(r));
            self.push_rect(r, [0.0; 4], [1.0; 4]);
            self.flush_triangles();
            if let Some(s) = self.egfx.surfaces.get_mut(&surface_id) {
                dedupe_push(&mut s.rgba_dirty, r);
            }
        }
        self.scissor(None);
    }

    pub fn egfx_avc444(
        &mut self,
        surface_id: u16,
        version: Avc444Version,
        view: Avc444View,
        rects: &[Rect16],
        planes: &YuvPlanes,
    ) {
        if self.lost || rects.is_empty() {
            return;
        }
        // Lazily allocate the padded YUV444 surface texture on first AVC444 use.
        let (sw, sh, need_alloc) = match self.egfx.surfaces.get(&surface_id) {
            Some(s) => (s.width, s.height, s.yuv444.is_none()),
            None => return,
        };
        let upload_region = match view {
            Avc444View::Main => {
                let mut bounds = None;
                for &raw in rects {
                    if let Some(r) = clip_rect(raw, sw, sh) {
                        bounds = union_rect(bounds, r);
                    }
                    if let Some(cr) = chroma_block_rect(raw, sw, sh) {
                        bounds = union_rect(bounds, cr);
                    }
                }
                if bounds.is_none() {
                    return;
                }
                bounds
            }
            Avc444View::Aux => {
                if !rects
                    .iter()
                    .any(|&raw| chroma_block_rect(raw, sw, sh).is_some())
                {
                    return;
                }
                None
            }
        };
        if need_alloc {
            let pw = u32::from(sw).next_multiple_of(MACROBLOCK);
            let ph = u32::from(sh).next_multiple_of(MACROBLOCK);
            let bytes = pw as usize * ph as usize * 4;
            if !self.egfx.charge(bytes) {
                return;
            }
            let Some((tex, fbo)) = self.new_color_texture(pw, ph, GL::RGBA8) else {
                self.egfx.release(bytes);
                return;
            };
            let gl = &self.gl;
            gl.bind_framebuffer(GL::FRAMEBUFFER, Some(&fbo));
            gl.disable(GL::SCISSOR_TEST);
            gl.color_mask(true, true, true, true);
            gl.clear_color(0.0, 128.0 / 255.0, 128.0 / 255.0, 1.0);
            gl.clear(GL::COLOR_BUFFER_BIT);
            if let Some(s) = self.egfx.surfaces.get_mut(&surface_id) {
                s.yuv444 = Some(ColorTarget {
                    gl: self.gl.clone(),
                    tex,
                    fbo,
                    w: pw,
                    h: ph,
                });
                s.yuv_bytes = bytes;
            }
        }
        let Some((yuv_fbo, yw, yh)) = self
            .egfx
            .surfaces
            .get(&surface_id)
            .and_then(|s| s.yuv444.as_ref())
            .map(|y| (y.fbo.clone(), y.w, y.h))
        else {
            return;
        };
        let (nv12, y_tex, u_tex, v_tex) = match self.upload_yuv_planes(planes, upload_region) {
            Ok(res) => res,
            Err(err) => {
                web_sys::console::warn_1(&format!("egfx avc444 upload failed: {}", err.0).into());
                return;
            }
        };

        let gl = self.gl.clone();
        self.bind_target(Some(&yuv_fbo), yw, yh);
        gl.disable(GL::BLEND);
        match view {
            Avc444View::Main => {
                gl.use_program(Some(&self.res.programs.egfx.avc444_main));
                gl.uniform_matrix3fv_with_f32_array(
                    self.res.programs.egfx.main_proj.as_ref(),
                    false,
                    &projection(yw, yh, false),
                );
                self.bind_yuv_samplers(
                    nv12,
                    &y_tex,
                    &u_tex,
                    &v_tex,
                    (
                        self.res.programs.egfx.main_y.as_ref(),
                        self.res.programs.egfx.main_u.as_ref(),
                        self.res.programs.egfx.main_v.as_ref(),
                        self.res.programs.egfx.main_nv12.as_ref(),
                    ),
                );
                // Pass 1a: Luma inside each clipped rect.
                gl.color_mask(true, false, false, false);
                for &raw in rects {
                    if let Some(r) = clip_rect(raw, sw, sh) {
                        self.scissor(Some(r));
                        self.push_rect(r, [0.0; 4], [1.0; 4]);
                        self.flush_triangles();
                    }
                }
                // Pass 1b: Subsampled chroma over full 2x2 chroma blocks.
                gl.color_mask(false, true, true, false);
                for &raw in rects {
                    if let Some(cr) = chroma_block_rect(raw, sw, sh) {
                        self.scissor(Some(cr));
                        self.push_rect(cr, [0.0; 4], [1.0; 4]);
                        self.flush_triangles();
                    }
                }
            }
            Avc444View::Aux => {
                let half_w = planes.display_width.max(1).next_multiple_of(MACROBLOCK) / 2;
                let quarter_w = half_w / 2;
                gl.use_program(Some(&self.res.programs.egfx.avc444_aux));
                gl.uniform_matrix3fv_with_f32_array(
                    self.res.programs.egfx.aux_proj.as_ref(),
                    false,
                    &projection(yw, yh, false),
                );
                self.bind_yuv_samplers(
                    nv12,
                    &y_tex,
                    &u_tex,
                    &v_tex,
                    (
                        self.res.programs.egfx.aux_y.as_ref(),
                        self.res.programs.egfx.aux_u.as_ref(),
                        self.res.programs.egfx.aux_v.as_ref(),
                        self.res.programs.egfx.aux_nv12.as_ref(),
                    ),
                );
                gl.uniform1i(self.res.programs.egfx.aux_version.as_ref(), version as i32);
                gl.uniform1i(self.res.programs.egfx.aux_half_w.as_ref(), half_w as i32);
                gl.uniform1i(
                    self.res.programs.egfx.aux_quarter_w.as_ref(),
                    quarter_w as i32,
                );
                gl.color_mask(false, true, true, false);
                for &raw in rects {
                    if let Some(cr) = chroma_block_rect(raw, sw, sh) {
                        self.scissor(Some(cr));
                        self.push_rect(cr, [0.0; 4], [1.0; 4]);
                        self.flush_triangles();
                    }
                }
            }
        }
        gl.color_mask(true, true, true, true);
        self.scissor(None);
        if let Some(s) = self.egfx.surfaces.get_mut(&surface_id) {
            for &raw in rects {
                if !s.yuv_dirty.contains(&raw) {
                    s.yuv_dirty.push(raw);
                }
            }
        }
    }

    pub fn egfx_solid_fill(&mut self, surface_id: u16, rgba: [u8; 4], rects: &[Rect16]) {
        if self.lost || rects.is_empty() {
            return;
        }
        let Some((sw, sh, fbo, rw, rh)) = self
            .egfx
            .surfaces
            .get(&surface_id)
            .map(|s| (s.width, s.height, s.rgba.fbo.clone(), s.rgba.w, s.rgba.h))
        else {
            return;
        };
        let gl = self.gl.clone();
        self.bind_target(Some(&fbo), rw, rh);
        gl.disable(GL::BLEND);
        gl.color_mask(true, true, true, true);
        gl.clear_color(
            rgba[0] as f32 / 255.0,
            rgba[1] as f32 / 255.0,
            rgba[2] as f32 / 255.0,
            rgba[3] as f32 / 255.0,
        );
        for &raw in rects {
            if let Some(r) = clip_rect(raw, sw, sh) {
                self.scissor(Some(r));
                gl.clear(GL::COLOR_BUFFER_BIT);
                if let Some(s) = self.egfx.surfaces.get_mut(&surface_id) {
                    dedupe_push(&mut s.rgba_dirty, r);
                }
            }
        }
        self.scissor(None);
    }

    pub fn egfx_surface_to_surface(
        &mut self,
        src_id: u16,
        dst_id: u16,
        src_rect: Rect16,
        dst_points: &[(u16, u16)],
    ) {
        if self.lost || dst_points.is_empty() {
            return;
        }
        self.materialize_egfx_yuv(src_id);
        if src_id == dst_id {
            self.materialize_egfx_yuv(dst_id);
        }
        let Some((sw, sh, src_fbo, src_tex, src_w, src_h)) =
            self.egfx.surfaces.get(&src_id).map(|s| {
                (
                    s.width,
                    s.height,
                    s.rgba.fbo.clone(),
                    s.rgba.tex.clone(),
                    s.rgba.w,
                    s.rgba.h,
                )
            })
        else {
            return;
        };
        let Some(src_r) = clip_rect(src_rect, sw, sh) else {
            return;
        };
        let Some((dw, dh, dst_fbo, dst_w, dst_h)) = self
            .egfx
            .surfaces
            .get(&dst_id)
            .map(|s| (s.width, s.height, s.rgba.fbo.clone(), s.rgba.w, s.rgba.h))
        else {
            return;
        };

        let (copy_tex, copy_x, copy_y, copy_w, copy_h) = if src_id == dst_id {
            let Some((tex, _, w, h)) = self.copy_to_scratch(0, &src_fbo, src_r) else {
                return;
            };
            (tex, 0, 0, w, h)
        } else {
            (src_tex, src_r.x, src_r.y, src_w, src_h)
        };

        let gl = self.gl.clone();
        self.bind_target(Some(&dst_fbo), dst_w, dst_h);
        gl.disable(GL::BLEND);
        gl.color_mask(true, true, true, true);
        gl.bind_sampler(0, Some(&self.res.nearest));
        self.use_basic(&copy_tex, dst_w, dst_h, false);
        let bounds = Rect::new(0, 0, i32::from(dw), i32::from(dh));
        for &(dx, dy) in dst_points {
            let dst_r =
                Rect::new(i32::from(dx), i32::from(dy), src_r.w, src_r.h).intersect(&bounds);
            if dst_r.is_empty() {
                continue;
            }
            let sx = copy_x + (dst_r.x - i32::from(dx));
            let sy = copy_y + (dst_r.y - i32::from(dy));
            let u0 = sx as f32 / copy_w as f32;
            let v0 = sy as f32 / copy_h as f32;
            let u1 = (sx + dst_r.w) as f32 / copy_w as f32;
            let v1 = (sy + dst_r.h) as f32 / copy_h as f32;
            self.scissor(Some(dst_r));
            self.push_rect(dst_r, [u0, v0, u1, v1], [1.0; 4]);
            self.flush_triangles();
            if let Some(s) = self.egfx.surfaces.get_mut(&dst_id) {
                dedupe_push(&mut s.rgba_dirty, dst_r);
            }
        }
        self.scissor(None);
    }

    pub fn egfx_surface_to_cache(&mut self, surface_id: u16, cache_slot: u16, src_rect: Rect16) {
        if self.lost {
            return;
        }
        self.materialize_egfx_yuv(surface_id);
        let Some((sw, sh, src_fbo)) = self
            .egfx
            .surfaces
            .get(&surface_id)
            .map(|s| (s.width, s.height, s.rgba.fbo.clone()))
        else {
            return;
        };
        let Some(r) = clip_rect(src_rect, sw, sh) else {
            return;
        };
        if let Some(old) = self.egfx.cache.remove(&cache_slot) {
            self.egfx.release(old.bytes);
        }
        let bytes = r.w as usize * r.h as usize * 4;
        if !self.egfx.charge(bytes) {
            return;
        }
        let Some((tex, fbo)) = self.new_color_texture(r.w as u32, r.h as u32, GL::RGBA8) else {
            self.egfx.release(bytes);
            return;
        };
        let gl = &self.gl;
        gl.disable(GL::SCISSOR_TEST);
        gl.bind_framebuffer(GL::READ_FRAMEBUFFER, Some(&src_fbo));
        gl.bind_framebuffer(GL::DRAW_FRAMEBUFFER, Some(&fbo));
        gl.blit_framebuffer(
            r.x,
            r.y,
            r.right(),
            r.bottom(),
            0,
            0,
            r.w,
            r.h,
            GL::COLOR_BUFFER_BIT,
            GL::NEAREST,
        );
        gl.bind_framebuffer(GL::FRAMEBUFFER, None);
        self.egfx.cache.insert(
            cache_slot,
            CachedTile {
                target: ColorTarget {
                    gl: self.gl.clone(),
                    tex,
                    fbo,
                    w: r.w as u32,
                    h: r.h as u32,
                },
                bytes,
            },
        );
    }

    pub fn egfx_cache_to_surface(
        &mut self,
        cache_slot: u16,
        surface_id: u16,
        dst_points: &[(u16, u16)],
    ) {
        if self.lost || dst_points.is_empty() {
            return;
        }
        let Some((tile_fbo, tw, th)) = self
            .egfx
            .cache
            .get(&cache_slot)
            .map(|c| (c.target.fbo.clone(), c.target.w as i32, c.target.h as i32))
        else {
            return;
        };
        let Some((dw, dh, dst_fbo)) = self
            .egfx
            .surfaces
            .get(&surface_id)
            .map(|s| (s.width, s.height, s.rgba.fbo.clone()))
        else {
            return;
        };
        let bounds = Rect::new(0, 0, i32::from(dw), i32::from(dh));
        let gl = &self.gl;
        gl.disable(GL::SCISSOR_TEST);
        gl.bind_framebuffer(GL::READ_FRAMEBUFFER, Some(&tile_fbo));
        gl.bind_framebuffer(GL::DRAW_FRAMEBUFFER, Some(&dst_fbo));
        for &(dx, dy) in dst_points {
            let dst_r = Rect::new(i32::from(dx), i32::from(dy), tw, th).intersect(&bounds);
            if dst_r.is_empty() {
                continue;
            }
            let sx = dst_r.x - i32::from(dx);
            let sy = dst_r.y - i32::from(dy);
            gl.blit_framebuffer(
                sx,
                sy,
                sx + dst_r.w,
                sy + dst_r.h,
                dst_r.x,
                dst_r.y,
                dst_r.right(),
                dst_r.bottom(),
                GL::COLOR_BUFFER_BIT,
                GL::NEAREST,
            );
            if let Some(s) = self.egfx.surfaces.get_mut(&surface_id) {
                dedupe_push(&mut s.rgba_dirty, dst_r);
            }
        }
        gl.bind_framebuffer(GL::FRAMEBUFFER, None);
    }

    pub fn egfx_evict_cache(&mut self, cache_slot: u16) {
        if let Some(old) = self.egfx.cache.remove(&cache_slot) {
            self.egfx.release(old.bytes);
        }
    }

    pub fn egfx_bitmap_rgba(&mut self, surface_id: u16, rect: Rect16, rgba: &[u8]) {
        if self.lost {
            return;
        }
        let Some((sw, sh, tex)) = self
            .egfx
            .surfaces
            .get(&surface_id)
            .map(|s| (s.width, s.height, s.rgba.tex.clone()))
        else {
            return;
        };
        let Some(r) = clip_rect(rect, sw, sh) else {
            return;
        };
        let orig_w = i32::from(rect.right.saturating_sub(rect.left));
        let expected = orig_w as usize * rect.bottom.saturating_sub(rect.top) as usize * 4;
        if rgba.len() < expected || expected == 0 {
            return;
        }
        let gl = &self.gl;
        gl.bind_texture(GL::TEXTURE_2D, Some(&tex));
        gl.pixel_storei(GL::UNPACK_PREMULTIPLY_ALPHA_WEBGL, 0);
        if r.w != orig_w {
            gl.pixel_storei(GL::UNPACK_ROW_LENGTH, orig_w);
        }
        let res = gl.tex_sub_image_2d_with_i32_and_i32_and_u32_and_type_and_opt_u8_array(
            GL::TEXTURE_2D,
            0,
            r.x,
            r.y,
            r.w,
            r.h,
            GL::RGBA,
            GL::UNSIGNED_BYTE,
            Some(rgba),
        );
        if r.w != orig_w {
            gl.pixel_storei(GL::UNPACK_ROW_LENGTH, 0);
        }
        gl.pixel_storei(GL::UNPACK_PREMULTIPLY_ALPHA_WEBGL, 1);
        if let Err(err) = res {
            web_sys::console::warn_2(&"egfx bitmap upload failed:".into(), &err);
            return;
        }
        if let Some(s) = self.egfx.surfaces.get_mut(&surface_id) {
            dedupe_push(&mut s.rgba_dirty, r);
        }
    }

    /// Flushes all pending AVC444 conversions and blits mapped surfaces onto
    /// `layer0`.
    pub fn egfx_commit(&mut self, layer0: &Surface) {
        if self.lost {
            return;
        }
        let ids: Vec<u16> = self
            .egfx
            .surfaces
            .iter()
            .filter_map(|(&id, s)| s.mapping.is_some().then_some(id))
            .collect();
        for id in &ids {
            self.materialize_egfx_yuv(*id);
        }
        for id in ids {
            let Some((ox, oy, tw, th, sw, sh, src_tex, src_fbo, dirty)) =
                self.egfx.surfaces.get_mut(&id).and_then(|s| {
                    let m = s.mapping.as_ref()?;
                    let dirty = std::mem::take(&mut s.rgba_dirty);
                    Some((
                        m.origin_x,
                        m.origin_y,
                        m.target_width,
                        m.target_height,
                        s.width,
                        s.height,
                        s.rgba.tex.clone(),
                        s.rgba.fbo.clone(),
                        dirty,
                    ))
                })
            else {
                continue;
            };
            if dirty.is_empty() {
                continue;
            }
            let unscaled = (tw == 0 && th == 0) || (tw == sw && th == sh);
            if unscaled {
                let gl = &self.gl;
                gl.disable(GL::SCISSOR_TEST);
                gl.bind_framebuffer(GL::READ_FRAMEBUFFER, Some(&src_fbo));
                gl.bind_framebuffer(GL::DRAW_FRAMEBUFFER, Some(&layer0.fbo));
                for r in dirty {
                    let dst = Rect::new(i32::from(ox) + r.x, i32::from(oy) + r.y, r.w, r.h)
                        .intersect(&layer0.bounds());
                    if dst.is_empty() {
                        continue;
                    }
                    let sx = dst.x - i32::from(ox);
                    let sy = dst.y - i32::from(oy);
                    gl.blit_framebuffer(
                        sx,
                        sy,
                        sx + dst.w,
                        sy + dst.h,
                        dst.x,
                        dst.y,
                        dst.right(),
                        dst.bottom(),
                        GL::COLOR_BUFFER_BIT,
                        GL::NEAREST,
                    );
                }
                gl.bind_framebuffer(GL::FRAMEBUFFER, None);
            } else {
                let gl = self.gl.clone();
                self.bind_target(Some(&layer0.fbo), layer0.alloc_w, layer0.alloc_h);
                gl.disable(GL::BLEND);
                gl.color_mask(true, true, true, true);
                gl.bind_sampler(0, Some(&self.res.linear));
                self.use_basic(&src_tex, layer0.alloc_w, layer0.alloc_h, false);
                let dst = Rect::new(i32::from(ox), i32::from(oy), i32::from(tw), i32::from(th));
                self.scissor(Some(dst.intersect(&layer0.bounds())));
                self.push_rect(dst, [0.0, 0.0, 1.0, 1.0], [1.0; 4]);
                self.flush_triangles();
                gl.bind_sampler(0, Some(&self.res.nearest));
                self.scissor(None);
            }
        }
    }
}
