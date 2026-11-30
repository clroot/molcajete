// Losing the WebGL context, as a GPU reset does, and getting it back, in
// worker mode and in main-thread mode (GH-182).
//
// A stand-in gateway draws a frame: red on the default layer, with a
// yellow layer of its own on top. The context is then lost through
// WEBGL_lose_context: in main-thread mode by the page, on the display
// canvas's context, and in worker mode through the client, since the page
// cannot reach the worker's context. While it is lost the gateway draws
// green, and the client must still answer that frame's `sync`. Once the
// browser has restored the context, the client must ask for the whole
// screen (`refresh`, molcajete_protocol::refresh). The gateway answers as
// molcajeted does, with the pixels of both layers and no `size` or `move`,
// so the layers must have kept their sizes and places; then it draws blue.
//
//   SKIP_UI=1 scripts/build-web.sh && (cd tests/browser && npm ci && node context.test.mjs)
//
// Set CHROME=/path/to/chrome to choose the browser binary.
import { chromium } from "playwright-core";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { fileURLToPath } from "node:url";
import path from "node:path";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const web = path.join(root, "web/public");

const el = (v) => `${[...String(v)].length}.${v}`;
const ins = (opcode, ...args) => [opcode, ...args].map(el).join(",") + ";";
const fill = (layer, w, h, [r, g, b]) => ins("rect", layer, 0, 0, w, h) + ins("cfill", 14, layer, r, g, b, 255);

const RED = [255, 0, 0];
const GREEN = [0, 255, 0];
const BLUE = [0, 0, 255];
const YELLOW = [255, 255, 0];
const REFRESH = ins("refresh");

/** The first frame: the default layer, and layer 1 at (8, 8) over it. */
const FIRST =
  ins("size", 0, 64, 48) +
  fill(0, 64, 48, RED) +
  ins("size", 1, 16, 16) +
  ins("move", 1, 0, 8, 8, 0) +
  fill(1, 16, 16, YELLOW) +
  ins("sync", 1);

function wsFrame(opcode, payload) {
  if (payload.length < 126) return Buffer.concat([Buffer.from([0x80 | opcode, payload.length]), payload]);
  const header = Buffer.from([0x80 | opcode, 126, 0, 0]);
  header.writeUInt16BE(payload.length, 2);
  return Buffer.concat([header, payload]);
}

/** Calls `onText` for every (masked, unfragmented) text frame of a client. */
function readClientFrames(socket, onText) {
  let buffer = Buffer.alloc(0);
  socket.on("data", (chunk) => {
    buffer = Buffer.concat([buffer, chunk]);
    for (;;) {
      if (buffer.length < 6) return;
      let length = buffer[1] & 0x7f;
      let offset = 2;
      if (length === 126) {
        length = buffer.readUInt16BE(2);
        offset = 4;
      } else if (length === 127) {
        length = Number(buffer.readBigUInt64BE(2));
        offset = 10;
      }
      if (buffer.length < offset + 4 + length) return;
      const mask = buffer.subarray(offset, offset + 4);
      const payload = Buffer.from(buffer.subarray(offset + 4, offset + 4 + length));
      for (let i = 0; i < payload.length; i++) payload[i] ^= mask[i & 3];
      if ((buffer[0] & 0x0f) === 1) onText(payload.toString());
      buffer = buffer.subarray(offset + 4 + length);
    }
  });
}

/** The tunnel of the page being tested. */
let tunnel = null;

const server = createServer(async (request, response) => {
  const url = new URL(request.url, "http://localhost");
  if (url.pathname === "/") {
    const worker = url.searchParams.get("mode") === "worker";
    response.writeHead(200, { "content-type": "text/html" });
    response.end(`<!doctype html><div id="c" style="width:64px;height:48px;position:relative"></div>
<script type="module">
import { MolcajeteSession } from "./molcajete.js";
window.events = [];
window.session = await MolcajeteSession.create(document.getElementById("c"), { worker: ${worker} });
window.session.set_event_handler((type, detail) => {
  if (type === "context-lost") window.events.push(detail ? "lost" : "restored");
  if (type === "error") window.events.push("error " + detail.message);
});
window.session.set_scale_mode("native");
window.session.connect(window.session.tunnel_url("ws://" + location.host + "/websocket-tunnel", "test"));
window.ready = true;
</script>`);
    return;
  }
  try {
    const file = path.join(web, path.normalize(url.pathname));
    const body = await readFile(file);
    response.writeHead(200, { "content-type": file.endsWith(".wasm") ? "application/wasm" : "text/javascript" });
    response.end(body);
  } catch {
    response.writeHead(404).end();
  }
});

server.on("upgrade", (request, socket) => {
  const accept = createHash("sha1")
    .update(request.headers["sec-websocket-key"] + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11")
    .digest("base64");
  socket.write(
    "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n" +
      `Sec-WebSocket-Accept: ${accept}\r\nSec-WebSocket-Protocol: guacamole\r\n\r\n`,
  );
  socket.on("error", () => {});
  tunnel = { received: "", send: (text) => socket.write(wsFrame(1, Buffer.from(text))) };
  readClientFrames(socket, (text) => (tunnel.received += text));
  tunnel.send(ins("", "00000000-0000-0000-0000-000000000000") + FIRST);
});

await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
const origin = `http://localhost:${server.address().port}`;

const browser = await chromium.launch({
  executablePath: process.env.CHROME,
  args: ["--use-angle=swiftshader", "--enable-unsafe-swiftshader", "--ignore-gpu-blocklist"],
});

for (const mode of ["worker", "main"]) {
  tunnel = null;
  const page = await browser.newPage({ viewport: { width: 200, height: 200 } });
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  await page.goto(`${origin}/?mode=${mode}`);
  await page.waitForFunction(() => window.ready === true);

  const events = () => page.evaluate(() => window.events);
  const pixel = (x, y) =>
    page.evaluate(
      async ([x, y]) => Array.from((await window.session.request("debug_canvas_pixel", x, y)) ?? []).slice(0, 3),
      [x, y],
    );
  const until = async (what, check) => {
    for (let i = 0; i < 200; i++) {
      if (await check()) return;
      await page.waitForTimeout(25);
    }
    assert.fail(`${mode}: ${what} (events ${await events()}, from the client ${tunnel?.received})`);
  };
  const shows = async (x, y, color) => (await pixel(x, y)).join() === color.join();
  /** Loses the context, or with `restore` has the browser give it back. */
  const context = (restore) =>
    mode === "main"
      ? page.evaluate((restore) => {
          // A lost context offers no extensions: the one that lost it restores it.
          if (restore) {
            window.loseContext.restoreContext();
          } else {
            const gl = document.querySelector("canvas.guac-display").getContext("webgl2");
            window.loseContext = gl.getExtension("WEBGL_lose_context");
            window.loseContext.loseContext();
          }
          return true;
        }, restore)
      : page.evaluate((restore) => window.session.request(restore ? "debug_restore_context" : "debug_lose_context"), restore);

  await until("the first frame", async () => (await shows(40, 40, RED)) && (await shows(10, 10, YELLOW)));

  // Lost: frames are still applied and answered.
  assert.equal(await context(false), true, `${mode}: WEBGL_lose_context`);
  await until("the loss reported", async () => (await events()).includes("lost"));
  tunnel.send(fill(0, 64, 48, GREEN) + ins("sync", 2));
  await until("the frame drawn while lost answered", async () => tunnel.received.includes(ins("sync", 2)));

  // Restored: the client asks for the whole screen.
  assert.equal(await context(true), true, `${mode}: restoreContext`);
  await until("the restore reported", async () => (await events()).includes("restored"));
  await until("the whole screen asked for", async () => tunnel.received.includes(REFRESH));
  assert.equal(tunnel.received.split(REFRESH).length - 1, 1, `${mode}: one refresh`);

  // The whole screen, as molcajeted sends it: pixels only.
  tunnel.send(fill(0, 64, 48, GREEN) + fill(1, 16, 16, YELLOW) + ins("sync", 3));
  await until("the screen again", async () => (await shows(40, 40, GREEN)) && (await shows(10, 10, YELLOW)));
  assert.ok(await shows(4, 4, GREEN), `${mode}: layer 1 kept its place`);
  assert.ok(await shows(30, 30, GREEN), `${mode}: layer 1 kept its size`);

  // And it goes on.
  tunnel.send(fill(0, 64, 48, BLUE) + ins("sync", 4));
  await until("the next frame", async () => shows(40, 40, BLUE));
  await until("the frames answered", async () => tunnel.received.includes(ins("sync", 4)));

  assert.deepEqual(await events(), ["lost", "restored"], `${mode}: events`);
  assert.deepEqual(errors, [], `${mode}: no errors`);
  await page.close();
  console.log(`ok - context loss (${mode})`);
}

await browser.close();
server.close();
