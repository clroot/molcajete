//! GLSL ES 3.00 shader sources.
//!
//! All shaders share one vertex layout: position (layer/canvas pixels),
//! texture coordinates and a premultiplied RGBA color.

/// Shared vertex shader. `u_proj` maps pixel coordinates to clip space.
pub const VERTEX: &str = r#"#version 300 es
layout(location = 0) in vec2 a_pos;
layout(location = 1) in vec2 a_uv;
layout(location = 2) in vec4 a_color;
uniform mat3 u_proj;
out vec2 v_uv;
out vec4 v_color;
void main() {
    vec3 p = u_proj * vec3(a_pos, 1.0);
    gl_Position = vec4(p.xy, 0.0, 1.0);
    v_uv = a_uv;
    v_color = a_color;
}
"#;

/// Textured (or, with a 1x1 white texture, solid) quads. Used for fast-path
/// fills, image draws, copies and the final composite.
pub const BASIC_FRAGMENT: &str = r#"#version 300 es
precision highp float;
in vec2 v_uv;
in vec4 v_color;
uniform sampler2D u_tex;
out vec4 o_color;
void main() {
    o_color = texture(u_tex, v_uv) * v_color;
}
"#;

/// General drawing through a coverage mask, used for arbitrary paths, clip
/// masks and the "unbounded" composite modes.
///
/// `u_pass == 0` paints inside the shape; `u_pass == 1` clears everything
/// outside the shape (but inside the clip), which is how the HTML canvas
/// implements `copy`, `source-in`, `source-out`, `destination-in` and
/// `destination-atop`.
pub const MASKED_FRAGMENT: &str = r#"#version 300 es
precision highp float;
precision highp int;
uniform int u_pass;
uniform int u_paint;          // 0 = solid, 1 = texture, 2 = repeating pattern
uniform vec4 u_color;         // premultiplied; alpha also scales textures
uniform sampler2D u_tex;
uniform mat3 u_map;           // target pixel -> source pixel
uniform vec2 u_tex_size;      // allocated size of u_tex
uniform vec4 u_src_rect;      // valid source region (x0, y0, x1, y1) or pattern size in zw
uniform bool u_use_mask;
uniform sampler2D u_mask;
uniform bool u_use_clip;
uniform sampler2D u_clip;
out vec4 o_color;

void main() {
    ivec2 p = ivec2(gl_FragCoord.xy);
    if (u_use_clip && texelFetch(u_clip, p, 0).r < 0.5) discard;
    float inside = u_use_mask ? texelFetch(u_mask, p, 0).r : 1.0;
    if (u_pass == 1) {
        if (inside >= 0.5) discard;
        o_color = vec4(0.0);
        return;
    }
    if (inside < 0.5) discard;
    if (u_paint == 0) {
        o_color = u_color;
        return;
    }
    vec2 sp = (u_map * vec3(gl_FragCoord.xy, 1.0)).xy;
    if (u_paint == 2) {
        sp = mod(sp, u_src_rect.zw);
    } else if (sp.x < u_src_rect.x || sp.y < u_src_rect.y || sp.x >= u_src_rect.z || sp.y >= u_src_rect.w) {
        o_color = vec4(0.0);
        return;
    }
    o_color = texture(u_tex, sp / u_tex_size) * u_color.a;
}
"#;

/// Raster operations of the `transfer` instruction, evaluated on
/// un-premultiplied 8-bit channels exactly like the reference client's
/// `getImageData()` implementation.
pub const TRANSFER_FRAGMENT: &str = r#"#version 300 es
precision highp float;
precision highp int;
uniform sampler2D u_src;
uniform sampler2D u_dst;
uniform ivec2 u_src_origin;   // source rect origin in u_src
uniform ivec2 u_dst_origin;   // destination copy origin in u_dst
uniform ivec2 u_target_origin;
uniform int u_function;
out vec4 o_color;

uvec3 unpremultiply(vec4 c) {
    if (c.a <= 0.0) return uvec3(0u);
    return uvec3(clamp(round(c.rgb / c.a * 255.0), 0.0, 255.0));
}

void main() {
    ivec2 rel = ivec2(gl_FragCoord.xy) - u_target_origin;
    vec4 s = texelFetch(u_src, u_src_origin + rel, 0);
    vec4 d = texelFetch(u_dst, u_dst_origin + rel, 0);
    uvec3 su = unpremultiply(s);
    uvec3 du = unpremultiply(d);
    uvec3 r = uvec3(0u);
    if ((u_function & 8) != 0) r |= ~su & ~du;
    if ((u_function & 4) != 0) r |= ~su & du;
    if ((u_function & 2) != 0) r |= su & ~du;
    if ((u_function & 1) != 0) r |= su & du;
    r &= uvec3(255u);
    float a = (u_function == 3 || u_function == 12) ? s.a : d.a;
    o_color = vec4(vec3(r) / 255.0 * a, a);
}
"#;

/// Full-range BT.709 YUV 4:2:0 to opaque RGBA conversion matching
/// [MS-RDPEGFX] 3.3.8.3.1 for AVC420 frames.
pub const EGFX_AVC420_FRAGMENT: &str = r#"#version 300 es
precision highp float;
precision highp int;
uniform sampler2D u_y;
uniform sampler2D u_u;
uniform sampler2D u_v;
uniform int u_nv12;
out vec4 o_color;

void main() {
    ivec2 p = ivec2(gl_FragCoord.xy);
    int y = int(round(texelFetch(u_y, p, 0).r * 255.0));
    int u;
    int v;
    if (u_nv12 != 0) {
        vec2 uv = texelFetch(u_u, p >> 1, 0).rg * 255.0;
        u = int(round(uv.x));
        v = int(round(uv.y));
    } else {
        u = int(round(texelFetch(u_u, p >> 1, 0).r * 255.0));
        v = int(round(texelFetch(u_v, p >> 1, 0).r * 255.0));
    }
    int luma = 256 * y;
    int du = u - 128;
    int dv = v - 128;
    int r = clamp((luma + 403 * dv) >> 8, 0, 255);
    int g = clamp((luma - 48 * du - 120 * dv) >> 8, 0, 255);
    int b = clamp((luma + 475 * du) >> 8, 0, 255);
    o_color = vec4(float(r), float(g), float(b), 255.0) / 255.0;
}
"#;

/// Writes luma and subsampled chroma from an AVC444 main view into the
/// persistent YUV444 surface texture (`R=Y, G=U, B=V`). Callers mask color
/// channels between luma-only and chroma-block passes.
pub const EGFX_AVC444_MAIN_FRAGMENT: &str = r#"#version 300 es
precision highp float;
precision highp int;
uniform sampler2D u_y;
uniform sampler2D u_u;
uniform sampler2D u_v;
uniform int u_nv12;
out vec4 o_color;

void main() {
    ivec2 p = ivec2(gl_FragCoord.xy);
    float y = texelFetch(u_y, p, 0).r;
    vec2 uv;
    if (u_nv12 != 0) {
        uv = texelFetch(u_u, p >> 1, 0).rg;
    } else {
        uv = vec2(texelFetch(u_u, p >> 1, 0).r, texelFetch(u_v, p >> 1, 0).r);
    }
    o_color = vec4(y, uv.x, uv.y, 1.0);
}
"#;

/// Unpacks AVC444 (`u_version == 1`) or AVC444v2 (`u_version == 2`) auxiliary
/// chroma samples into `(G=U, B=V)` while discarding `(even, even)` pixels so
/// the main view's 2x2 averages stay intact for the reverse chroma filter.
pub const EGFX_AVC444_AUX_FRAGMENT: &str = r#"#version 300 es
precision highp float;
precision highp int;
uniform sampler2D u_y;
uniform sampler2D u_u;
uniform sampler2D u_v;
uniform int u_nv12;
uniform int u_version;
uniform int u_half_w;
uniform int u_quarter_w;
out vec4 o_color;

vec2 aux_uv(ivec2 coord) {
    if (u_nv12 != 0) {
        return texelFetch(u_u, coord, 0).rg;
    }
    return vec2(texelFetch(u_u, coord, 0).r, texelFetch(u_v, coord, 0).r);
}

void main() {
    ivec2 p = ivec2(gl_FragCoord.xy);
    int odd_x = p.x & 1;
    int odd_y = p.y & 1;
    if (odd_x == 0 && odd_y == 0) {
        discard;
    }
    float u;
    float v;
    if (u_version == 2) {
        if (odd_x != 0) {
            int cx = p.x >> 1;
            u = texelFetch(u_y, ivec2(cx, p.y), 0).r;
            v = texelFetch(u_y, ivec2(u_half_w + cx, p.y), 0).r;
        } else {
            int cy = p.y >> 1;
            int qx = p.x >> 2;
            vec2 a = aux_uv(ivec2(qx, cy));
            vec2 b = aux_uv(ivec2(u_quarter_w + qx, cy));
            if ((p.x & 2) == 0) {
                u = a.x;
                v = b.x;
            } else {
                u = a.y;
                v = b.y;
            }
        }
    } else {
        if (odd_y != 0) {
            int u_row = (p.y & ~15) + ((p.y & 15) >> 1);
            u = texelFetch(u_y, ivec2(p.x, u_row), 0).r;
            v = texelFetch(u_y, ivec2(p.x, u_row + 8), 0).r;
        } else {
            vec2 uv = aux_uv(p >> 1);
            u = uv.x;
            v = uv.y;
        }
    }
    o_color = vec4(0.0, u, v, 1.0);
}
"#;

/// Applies the MS-RDPEGFX 3.3.8.3.2 reverse chroma filter on `(even, even)`
/// samples and converts YUV444 to opaque RGBA (3.3.8.3.1).
pub const EGFX_AVC444_TO_RGBA_FRAGMENT: &str = r#"#version 300 es
precision highp float;
precision highp int;
uniform sampler2D u_yuv;
out vec4 o_color;

int reverse_filter(int avg, int right, int below, int diag) {
    int rev = clamp(4 * avg - right - below - diag, 0, 255);
    return abs(rev - avg) < 30 ? avg : rev;
}

void main() {
    ivec2 p = ivec2(gl_FragCoord.xy);
    ivec3 c00 = ivec3(round(texelFetch(u_yuv, p, 0).rgb * 255.0));
    int u = c00.g;
    int v = c00.b;
    if ((p.x & 1) == 0 && (p.y & 1) == 0) {
        ivec2 c10 = ivec2(round(texelFetch(u_yuv, p + ivec2(1, 0), 0).gb * 255.0));
        ivec2 c01 = ivec2(round(texelFetch(u_yuv, p + ivec2(0, 1), 0).gb * 255.0));
        ivec2 c11 = ivec2(round(texelFetch(u_yuv, p + ivec2(1, 1), 0).gb * 255.0));
        u = reverse_filter(u, c10.x, c01.x, c11.x);
        v = reverse_filter(v, c10.y, c01.y, c11.y);
    }
    int luma = 256 * c00.r;
    int du = u - 128;
    int dv = v - 128;
    int r = clamp((luma + 403 * dv) >> 8, 0, 255);
    int g = clamp((luma - 48 * du - 120 * dv) >> 8, 0, 255);
    int b = clamp((luma + 475 * du) >> 8, 0, 255);
    o_color = vec4(float(r), float(g), float(b), 255.0) / 255.0;
}
"#;
