// Headless Chromium verification of MS-RDPEGFX H.264 / AVC444v2 passthrough:
// encodes raw YUV 4:2:0 planes losslessly with libx264, wraps them in
// molcajete_protocol::egfx_stream records, feeds them as a
// `video/x-molcajete-egfx-h264-v1` stream into `MolcajeteClient`, and asserts
// pixel-exact WebCodecs copyTo + WebGL2 shader reconstruction.
//
//   SKIP_UI=1 PROFILE=dev scripts/build-web.sh && (cd tests/browser && node egfx-h264.test.mjs)

import { execFileSync } from "node:child_process";
import { chromium } from "playwright-core";
import { readFile } from "node:fs/promises";
import { existsSync } from "node:fs";
import { fileURLToPath } from "node:url";
import path from "node:path";
import { splitH264 } from "./video-stream.mjs";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");

function clampByte(v) {
  return v < 0 ? 0 : v > 255 ? 255 : v;
}

// MS-RDPEGFX 3.3.8.3.1 forward RGB -> YUV (matches ironrdp-egfx/src/avc444.rs).
function rgbToYuv(r, g, b) {
  const y = clampByte((54 * r + 183 * g + 18 * b + 128) >> 8);
  const u = clampByte(((-29 * r - 99 * g + 128 * b + 128) >> 8) + 128);
  const v = clampByte(((128 * r - 116 * g - 12 * b + 128) >> 8) + 128);
  return [y, u, v];
}

function reverseFilter(avg, right, below, diag) {
  const rev = clampByte(4 * avg - right - below - diag);
  return Math.abs(rev - avg) < 30 ? avg : rev;
}

function yuvToRgb(y, u, v) {
  const luma = 256 * y;
  const du = u - 128;
  const dv = v - 128;
  return [
    clampByte((luma + 403 * dv) >> 8),
    clampByte((luma - 48 * du - 120 * dv) >> 8),
    clampByte((luma + 475 * du) >> 8),
  ];
}

// Matches Yuv444Frame::from_rgba + split(Avc444Layout::V2).
function buildAvc444v2Views(width, height, rgba) {
  const stride = Math.ceil(width / 16) * 16;
  const rows = Math.ceil(height / 16) * 16;
  const halfS = stride / 2;
  const halfR = rows / 2;
  const qS = stride / 4;

  const yPlane = new Uint8Array(stride * rows);
  const uPlane = new Uint8Array(stride * rows).fill(128);
  const vPlane = new Uint8Array(stride * rows).fill(128);

  for (let row = 0; row < height; row++) {
    for (let col = 0; col < width; col++) {
      const i = (row * width + col) * 4;
      const [y, u, v] = rgbToYuv(rgba[i], rgba[i + 1], rgba[i + 2]);
      yPlane[row * stride + col] = y;
      uPlane[row * stride + col] = u;
      vPlane[row * stride + col] = v;
    }
  }
  for (let row = 0; row < rows; row += 2) {
    for (let col = 0; col < stride; col += 2) {
      const at = row * stride + col;
      const below = at + stride;
      uPlane[at] = clampByte((uPlane[at] + uPlane[at + 1] + uPlane[below] + uPlane[below + 1] + 2) >> 2);
      vPlane[at] = clampByte((vPlane[at] + vPlane[at + 1] + vPlane[below] + vPlane[below + 1] + 2) >> 2);
    }
  }

  const mainU = new Uint8Array(halfS * halfR);
  const mainV = new Uint8Array(halfS * halfR);
  for (let r = 0; r < halfR; r++) {
    for (let c = 0; c < halfS; c++) {
      const at = 2 * r * stride + 2 * c;
      mainU[r * halfS + c] = uPlane[at];
      mainV[r * halfS + c] = vPlane[at];
    }
  }

  const auxY = new Uint8Array(stride * rows);
  const auxU = new Uint8Array(halfS * halfR);
  const auxV = new Uint8Array(halfS * halfR);
  for (let r = 0; r < rows; r++) {
    for (let c = 0; c < halfS; c++) {
      const at = r * stride + 2 * c + 1;
      auxY[r * stride + c] = uPlane[at];
      auxY[r * stride + halfS + c] = vPlane[at];
    }
  }
  for (let r = 0; r < halfR; r++) {
    for (let c = 0; c < qS; c++) {
      const at = (2 * r + 1) * stride + 4 * c;
      const out = r * halfS + c;
      auxU[out] = uPlane[at];
      auxU[out + qS] = vPlane[at];
      auxV[out] = uPlane[at + 2];
      auxV[out + qS] = vPlane[at + 2];
    }
  }

  // Exact reference output after MS-RDPEGFX reverse chroma filter + YUV->RGB.
  const expectedRgb = new Uint8Array(width * height * 3);
  for (let row = 0; row < height; row++) {
    for (let col = 0; col < width; col++) {
      const at = row * stride + col;
      let u = uPlane[at];
      let v = vPlane[at];
      if (row % 2 === 0 && col % 2 === 0) {
        const below = at + stride;
        u = reverseFilter(u, uPlane[at + 1], uPlane[below], uPlane[below + 1]);
        v = reverseFilter(v, vPlane[at + 1], vPlane[below], vPlane[below + 1]);
      }
      const [r, g, b] = yuvToRgb(yPlane[at], u, v);
      const o = (row * width + col) * 3;
      expectedRgb[o] = r;
      expectedRgb[o + 1] = g;
      expectedRgb[o + 2] = b;
    }
  }

  const mainRaw = Buffer.concat([Buffer.from(yPlane), Buffer.from(mainU), Buffer.from(mainV)]);
  const auxRaw = Buffer.concat([Buffer.from(auxY), Buffer.from(auxU), Buffer.from(auxV)]);
  return { stride, rows, mainRaw, auxRaw, expectedRgb };
}

function encodeLosslessI420Frames(width, height, rawFrames) {
  const input = Buffer.concat(rawFrames);
  const args = [
    "-hide_banner",
    "-loglevel",
    "error",
    "-f",
    "rawvideo",
    "-pixel_format",
    "yuv420p",
    "-video_size",
    `${width}x${height}`,
    "-framerate",
    "30",
    "-color_range",
    "pc",
    "-colorspace",
    "bt709",
    "-color_primaries",
    "bt709",
    "-color_trc",
    "bt709",
    "-i",
    "-",
    "-c:v",
    "libx264",
    "-qp",
    "0",
    "-bf",
    "0",
    "-g",
    "1",
    "-x264-params",
    "aud=1",
    "-color_range",
    "pc",
    "-colorspace",
    "bt709",
    "-color_primaries",
    "bt709",
    "-color_trc",
    "bt709",
    "-f",
    "h264",
    "-",
  ];
  const bs = execFileSync("ffmpeg", args, { input, maxBuffer: 1 << 26 });
  return splitH264(bs);
}

// Encoders matching crates/protocol/src/egfx_stream.rs.
function wrapRecord(parts) {
  const body = Buffer.concat(parts);
  const hdr = Buffer.alloc(4);
  hdr.writeUInt32BE(body.length, 0);
  return Buffer.concat([hdr, body]);
}

const u8 = (v) => Buffer.from([v]);
const u16 = (v) => {
  const b = Buffer.alloc(2);
  b.writeUInt16BE(v, 0);
  return b;
};
const rectBuf = ({ left, top, right, bottom }) => Buffer.concat([u16(left), u16(top), u16(right), u16(bottom)]);
const rectsBuf = (rects) => Buffer.concat([u16(rects.length), ...rects.map(rectBuf)]);
const pointsBuf = (pts) => Buffer.concat([u16(pts.length), ...pts.flatMap(([x, y]) => [u16(x), u16(y)])]);

const opResetGraphics = (w, h) => wrapRecord([u8(0x01), u16(w), u16(h)]);
const opCreateSurface = (id, w, h) => wrapRecord([u8(0x02), u16(id), u16(w), u16(h)]);
const opMapSurface = (id, ox, oy, tw = 0, th = 0) =>
  wrapRecord([u8(0x04), u16(id), u16(ox), u16(oy), u16(tw), u16(th)]);
const opAvc420 = (id, key, rects, data) =>
  wrapRecord([u8(0x05), u16(id), u8(key ? 1 : 0), rectsBuf(rects), data]);
const opAvc444 = (id, version, view, key, rects, data) =>
  wrapRecord([u8(0x06), u16(id), u8(version), u8(view), u8(key ? 1 : 0), rectsBuf(rects), data]);
const opSolidFill = (id, rgba, rects) => wrapRecord([u8(0x07), u16(id), Buffer.from(rgba), rectsBuf(rects)]);
const opSurfaceToSurface = (src, dst, srcRect, pts) =>
  wrapRecord([u8(0x08), u16(src), u16(dst), rectBuf(srcRect), pointsBuf(pts)]);
const opSurfaceToCache = (id, slot, srcRect) => wrapRecord([u8(0x09), u16(id), u16(slot), rectBuf(srcRect)]);
const opCacheToSurface = (slot, id, pts) => wrapRecord([u8(0x0a), u16(slot), u16(id), pointsBuf(pts)]);
const opCommit = () => wrapRecord([u8(0x0d)]);

const W = 96;
const H = 64;

// Pattern 1: 1-pixel vertical saturated color stripes across [0..32, 0..32] (and blue background elsewhere).
const palette = [
  [240, 20, 20], // red
  [20, 220, 220], // cyan
  [230, 230, 20], // yellow
  [20, 20, 240], // blue
];
const rgba1 = new Uint8Array(W * H * 4);
for (let y = 0; y < H; y++) {
  for (let x = 0; x < W; x++) {
    const c = x < 32 && y < 32 ? palette[x % 4] : [30, 40, 200];
    const i = (y * W + x) * 4;
    rgba1[i] = c[0];
    rgba1[i + 1] = c[1];
    rgba1[i + 2] = c[2];
    rgba1[i + 3] = 255;
  }
}

// Pattern 2: bright emerald patch on [32..64, 0..32] while keeping stripes on [0..32, 0..32].
const rgba2 = new Uint8Array(rgba1);
for (let y = 0; y < 32; y++) {
  for (let x = 32; x < 64; x++) {
    const c = x % 2 === 0 ? [20, 220, 40] : [220, 40, 220];
    const i = (y * W + x) * 4;
    rgba2[i] = c[0];
    rgba2[i + 1] = c[1];
    rgba2[i + 2] = c[2];
    rgba2[i + 3] = 255;
  }
}

// Pattern 3: uniform orange [240, 140, 20] for AVC420 partial rect [16..48, 32..64].
const rgba3 = new Uint8Array(W * H * 4);
for (let i = 0; i < W * H * 4; i += 4) {
  rgba3[i] = 240;
  rgba3[i + 1] = 140;
  rgba3[i + 2] = 20;
  rgba3[i + 3] = 255;
}

const v1 = buildAvc444v2Views(W, H, rgba1);
const v2 = buildAvc444v2Views(W, H, rgba2);
const v3 = buildAvc444v2Views(W, H, rgba3);

const mainAUs = encodeLosslessI420Frames(v1.stride, v1.rows, [v1.mainRaw, v2.mainRaw, v3.mainRaw]);
const auxAUs = encodeLosslessI420Frames(v1.stride, v1.rows, [v1.auxRaw, v2.auxRaw]);

const cache = path.join(process.env.HOME ?? "", ".cache/ms-playwright/chromium-1228/chrome-linux64/chrome");
const browser = await chromium.launch({
  executablePath: process.env.CHROME ?? (existsSync(cache) ? cache : undefined),
  args: ["--use-angle=swiftshader", "--enable-unsafe-swiftshader", "--ignore-gpu-blocklist"],
});
const page = await browser.newPage({ viewport: { width: 400, height: 300 } });
page.on("pageerror", (e) => console.error("[pageerror]", e.message));
page.on("console", (msg) => {
  if (msg.type() === "warning" || msg.type() === "error") console.error(`[console.${msg.type()}]`, msg.text());
});
await page.route("http://localhost:9/**", async (route) => {
  const p = new URL(route.request().url()).pathname;
  if (p === "/") {
    return route.fulfill({
      contentType: "text/html",
      body: `<!doctype html><div id="c" style="width:200px;height:200px;position:relative"></div>
<script type="module">
import init, { MolcajeteClient } from "./pkg/molcajete_client.js";
await init();
window.client = new MolcajeteClient(document.getElementById("c"));
window.ready = true;
</script>`,
    });
  }
  const file = path.join(root, "web/public", p);
  return route.fulfill({ contentType: file.endsWith(".wasm") ? "application/wasm" : "text/javascript", body: await readFile(file) });
});
await page.goto("http://localhost:9/");
await page.waitForFunction(() => window.ready === true);

async function runFrame(streamBytesB64, syncTs, openStream = false) {
  return page.evaluate(
    async ({ b64, syncTs, openStream }) => {
      const enc = (v) => `${[...String(v)].length}.${v}`;
      const ins = (op, ...a) => [op, ...a].map(enc).join(",") + ";";
      const c = window.client;
      let wire = "";
      if (openStream) {
        wire += ins("video", 9, 0, "video/x-molcajete-egfx-h264-v1");
      }
      // Split into odd-sized blobs to test cross-blob reassembly too.
      for (let i = 0; i < b64.length; i += 256) {
        wire += ins("blob", 9, b64.slice(i, i + 256));
      }
      wire += ins("sync", syncTs);
      c.debug_feed(wire);
      for (let i = 0; i < 400 && c.debug_queued() > 0; i++) {
        await new Promise((r) => setTimeout(r, 10));
      }
      const queued = c.debug_queued();
      const px = (x, y) => Array.from(c.debug_canvas_pixel(x, y));
      return {
        queued,
        p0: px(0, 0),
        p1: px(1, 0),
        p2: px(2, 0),
        p3: px(3, 0),
        p4: px(0, 1),
        p5: px(1, 1),
        midBlue: px(80, 10),
        patchEven: px(40, 10),
        patchOdd: px(41, 10),
        avc420In: px(24, 48),
        avc420Out: px(4, 48),
        cachedSpot: px(64, 32),
        copiedSpot: px(8, 36),
      };
    },
    { b64: streamBytesB64, syncTs, openStream },
  );
}

let failures = 0;
function checkRgb(label, actual, expected, tol = 2) {
  const diff = Math.max(
    Math.abs(actual[0] - expected[0]),
    Math.abs(actual[1] - expected[1]),
    Math.abs(actual[2] - expected[2]),
  );
  const ok = diff <= tol && actual[3] === 255;
  console.log(`${ok ? "ok  " : "FAIL"} ${label}: got [${actual}] expected [${expected},255] diff=${diff}`);
  if (!ok) failures++;
}

const exp1 = (x, y) => {
  const i = (y * W + x) * 3;
  return [v1.expectedRgb[i], v1.expectedRgb[i + 1], v1.expectedRgb[i + 2]];
};
const exp2 = (x, y) => {
  const i = (y * W + x) * 3;
  return [v2.expectedRgb[i], v2.expectedRgb[i + 1], v2.expectedRgb[i + 2]];
};

// Frame 1: CreateSurface + MapSurface + AVC444v2 Main+Aux on [0..32,0..32] + full bg.
const f1 = Buffer.concat([
  opResetGraphics(W, H),
  opCreateSurface(1, W, H),
  opMapSurface(1, 0, 0),
  opAvc444(1, 2, 0, true, [{ left: 0, top: 0, right: W, bottom: H }], mainAUs[0]),
  opAvc444(1, 2, 1, true, [{ left: 0, top: 0, right: W, bottom: H }], auxAUs[0]),
  opCommit(),
]);
const r1 = await runFrame(f1.toString("base64"), 1, true);
if (r1.queued !== 0) {
  console.error("FAIL frame 1 still queued:", r1.queued);
  failures++;
}
checkRgb("AVC444v2 (0,0) red stripe", r1.p0, exp1(0, 0));
checkRgb("AVC444v2 (1,0) cyan stripe", r1.p1, exp1(1, 0));
checkRgb("AVC444v2 (2,0) yellow stripe", r1.p2, exp1(2, 0));
checkRgb("AVC444v2 (3,0) blue stripe", r1.p3, exp1(3, 0));
checkRgb("AVC444v2 (0,1) odd row red", r1.p4, exp1(0, 1));
checkRgb("AVC444v2 (1,1) odd row cyan", r1.p5, exp1(1, 1));
checkRgb("AVC444v2 background (80,10)", r1.midBlue, exp1(80, 10));

// Frame 2: AVC444v2 LUMA-only update on [32..64, 0..32], followed by Frame 3: CHROMA-only refine.
const patchRect = [{ left: 32, top: 0, right: 64, bottom: 32 }];
const f2 = Buffer.concat([opAvc444(1, 2, 0, true, patchRect, mainAUs[1]), opCommit()]);
await runFrame(f2.toString("base64"), 2, false);
const f3 = Buffer.concat([opAvc444(1, 2, 1, true, patchRect, auxAUs[1]), opCommit()]);
const r3 = await runFrame(f3.toString("base64"), 3, false);
checkRgb("AVC444v2 inc even (40,10)", r3.patchEven, exp2(40, 10));
checkRgb("AVC444v2 inc odd (41,10)", r3.patchOdd, exp2(41, 10));
checkRgb("AVC444v2 prior stripe preserved (1,0)", r3.p1, exp2(1, 0));

// Frame 4: SolidFill + partial AVC420 rect [16..48, 32..64] + SurfaceToCache + CacheToSurface + overlapping SurfaceToSurface.
const solid = [10, 20, 30, 255];
const orangeRgb = yuvToRgb(...rgbToYuv(240, 140, 20));
const f4 = Buffer.concat([
  opSolidFill(1, solid, [{ left: 0, top: 32, right: 96, bottom: 64 }]),
  opAvc420(1, true, [{ left: 16, top: 32, right: 48, bottom: 64 }], mainAUs[2]),
  opSurfaceToCache(1, 5, { left: 16, top: 32, right: 32, bottom: 48 }),
  opCacheToSurface(5, 1, [[64, 32]]),
  // Self-overlapping copy on surface 1: copy [0..16, 32..48] (solid) -> [8, 36]
  opSurfaceToSurface(1, 1, { left: 0, top: 32, right: 16, bottom: 48 }, [[8, 36]]),
  opCommit(),
]);
const r4 = await runFrame(f4.toString("base64"), 4, false);
checkRgb("AVC420 inside rect (24,48)", r4.avc420In, orangeRgb, 3);
checkRgb("SolidFill outside AVC420 (4,48)", r4.avc420Out, [10, 20, 30]);
checkRgb("SurfaceToCache/CacheToSurface (64,32)", r4.cachedSpot, orangeRgb, 3);
checkRgb("Self-overlapping SurfaceToSurface (8,36)", r4.copiedSpot, [10, 20, 30]);

// Frame 5: Close EGFX passthrough stream and draw onto layer 0 via regular Guacamole ops.
const r5 = await page.evaluate(async () => {
  const enc = (v) => `${[...String(v)].length}.${v}`;
  const ins = (op, ...a) => [op, ...a].map(enc).join(",") + ";";
  const c = window.client;
  const wire =
    ins("end", 9) +
    ins("rect", 0, 0, 0, 32, 32) +
    ins("cfill", 14, 0, 15, 200, 120, 255) +
    ins("sync", 5);
  c.debug_feed(wire);
  for (let i = 0; i < 400 && c.debug_queued() > 0; i++) {
    await new Promise((r) => setTimeout(r, 10));
  }
  const px = (x, y) => Array.from(c.debug_canvas_pixel(x, y));
  return {
    queued: c.debug_queued(),
    filled: px(10, 10),
    untouchedAvc: px(24, 48),
  };
});
if (r5.queued !== 0) {
  console.error("FAIL frame 5 still queued:", r5.queued);
  failures++;
}
checkRgb("Fallback layer 0 cfill after end (10,10)", r5.filled, [15, 200, 120]);
checkRgb("Untouched passthrough pixel preserved (24,48)", r5.untouchedAvc, orangeRgb, 3);

await browser.close();
process.exit(failures ? 1 : 0);
