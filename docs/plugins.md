# External Protocol Plugins

molcajete supports out-of-process external protocol plugins (`apiVersion: 1`) so additional remote desktop or streaming protocols — including implementations with incompatible source licenses such as GPL-3.0 (for example `molcajete-sunshine`) — can integrate into a single `molcajete-gateway` and Web UI without linking or bundling their code into `molcajete`.

## Architecture and Isolation

```text
Browser (molcajete React UI)
  ├── /api/*                    ──▶ molcajete-gateway (auth, RBAC, DB secrets, audit, history)
  ├── <iframe src="/plugins/<id>/...">
  │     └── HTTP & WebSocket    ──▶ molcajete-gateway proxy (strips Cookie & Set-Cookie, blocks /internal)
  │                                   └──▶ External Plugin Process (manifest, sessions, actions, client)
  └── (optional direct media)   ◀─ UDP/WebRTC ─▶ External Plugin Process ──▶ Remote Host
```

- **Out-of-process boundary**: `molcajete-gateway` communicates with each plugin solely over HTTP and WebSocket. Plugins ship their own binaries, container images, and frontend client bundles.
- **Unified management**: Plugin protocols appear alongside VNC, RDP, SSH, Telnet, and Kubernetes in the connection tree and form, inherit folder/group RBAC, AES-256-GCM secret encryption, audit logging, active session monitoring, admin disconnect, connection history, and one-time ticket links (`#/ticket/<ticket>`).
- **Graceful degradation**: If a configured plugin is unreachable on startup, the gateway logs a warning, continues serving built-in protocols, and retries manifest discovery lazily (`5 s` cooldown while offline; `60 s` cache while online).

## Gateway Configuration

Configure plugins in `gateway.toml` (`[[plugins]]`) or via CLI/environment variables (`--plugin` / `MOLCAJETE_PLUGINS`).

```toml
[[plugins]]
id = "sunshine"
url = "http://molcajete-sunshine:4830"
shared_secret_file = "/etc/molcajete/sunshine.key"
timeout_secs = 10
```

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `id` | string | required | Unique plugin ID (`1–64` lowercase ASCII letters, digits, `-`, or `_`, starting with a letter or digit). |
| `url` | URL | required | Base `http://` or `https://` URL of the plugin server. |
| `shared_secret` | string | none | Bearer token sent as `Authorization: Bearer <secret>` on internal requests. Mutually exclusive with `shared_secret_file`. |
| `shared_secret_file` | path | none | File containing the trimmed shared secret. Mutually exclusive with `shared_secret`. |
| `timeout_secs` | u64 | `10` | Timeout in seconds for manifest, action, and session creation requests (`>= 1`). |

Environment / CLI override (`--plugin <ID=URL>` or `MOLCAJETE_PLUGINS=id1=url1,id2=url2`) updates an existing plugin URL with the same `id` or appends a new plugin entry.

## Plugin Manifest (`GET /manifest.json`)

The gateway fetches `GET <plugin.url>/manifest.json` (with `Authorization: Bearer <shared_secret>` when configured).

```json
{
  "apiVersion": 1,
  "id": "sunshine",
  "name": "Sunshine",
  "version": "0.2.0",
  "protocols": [
    {
      "id": "sunshine",
      "label": "Sunshine",
      "labels": { "en": "Sunshine", "ko": "Sunshine" },
      "fields": [
        { "name": "hostname", "label": "Hostname", "labels": { "ko": "호스트 이름" }, "kind": "text", "isRequired": true },
        { "name": "port", "label": "Port", "kind": "number", "placeholder": "47989" },
        { "name": "client-key", "label": "Client key", "kind": "password", "isSecret": true },
        { "name": "fps", "label": "FPS", "kind": "select", "section": "display", "defaultValue": "60",
          "options": [{ "value": "60", "label": "60 fps" }, { "value": "120", "label": "120 fps" }] }
      ],
      "secretParameters": ["client-key", "server-cert"],
      "capabilities": { "recording": false, "sharing": false, "tickets": true },
      "setupActions": [
        { "id": "pair", "label": "Pair with host", "labels": { "ko": "호스트와 페어링" } }
      ],
      "client": {
        "entryPath": "/client/index.html",
        "iframeAllow": ["fullscreen", "pointer-lock", "gamepad", "autoplay", "clipboard-read", "clipboard-write"]
      }
    }
  ]
}
```

### Validation & Secret Handling

- `apiVersion` must be `1` and `id` must match the configured plugin `id`.
- Protocol IDs (`protocol.id`) must be valid IDs and cannot collide with built-in protocols (`vnc`, `rdp`, `ssh`, `telnet`, `kubernetes`) or already-registered plugin protocols.
- Supported field `kind` values: `"text"`, `"password"`, `"number"`, `"multiline"`, `"switch"`, `"select"`.
- Supported field `section` values: omitted (Connection tab), `"security"`, `"display"`, `"visual-effects"`, `"input"`.
- Parameters listed in `secretParameters` or declared with `isSecret: true` / `kind: "password"` are encrypted at rest with AES-256-GCM in the gateway database, omitted from `GET /api/connections/{id}`, and redacted in `molcajete_audit_log`.
- `client.entryPath` must start with `/`, contain no `.` or `..` segments, and never start with `/internal`.
- `client.iframeAllow` is filtered to the allowlist: `fullscreen`, `pointer-lock`, `gamepad`, `autoplay`, `clipboard-read`, `clipboard-write`, `microphone`, `hid`, `usb`.

## Gateway ↔ Plugin Internal API

All internal endpoints are called directly by `molcajete-gateway` (never exposed via `/plugins/{id}/*`) with `Authorization: Bearer <shared_secret>` when configured.

### 1. Create Session (`POST /internal/sessions`)

Request body:

```json
{
  "sessionId": "0194...",
  "user": { "id": "...", "username": "alice" },
  "connection": {
    "id": "gaming-pc",
    "name": "Gaming PC",
    "protocol": "sunshine",
    "parameters": { "hostname": "192.168.1.50", "client-key": "<decrypted>" }
  },
  "restrictions": {
    "readOnly": false,
    "disableCopy": false,
    "disablePaste": false
  }
}
```

Response (`200 OK`):

```json
{
  "token": "opaque-short-lived-session-token",
  "clientPath": "/client/index.html?session=opaque-short-lived-session-token"
}
```

`clientPath` is optional; if omitted, the gateway opens `<entryPath>?session=<token>`. `clientPath` must pass the same path-safety checks as `entryPath`.

### 2. End Session (`DELETE /internal/sessions/{sessionId}`)

Called best-effort (`5 s` timeout) when:
- the browser closes the session (`DELETE /api/plugin-sessions/{id}`),
- the browser stops sending heartbeats (`45 s` timeout; gateway expects `POST /api/plugin-sessions/{id}/heartbeat` every `15 s`), or
- an administrator terminates the session (`DELETE /api/sessions/{id}`) or revokes user access.

Heartbeats accept an optional JSON body (`{ "rttMs": 12.5, "bytesToBrowser": 4096, "bytesToHost": 512 }`) to update the active session's live latency and cumulative traffic counters shown to administrators.

### 3. Setup Action (`POST /internal/actions/{actionId}`)

Triggered by connection managers or administrators from the connection form (`POST /api/plugins/{pluginId}/actions/{actionId}`). If `connectionId` was provided, the gateway injects decrypted stored secrets for that connection before forwarding.

Request body:

```json
{
  "protocol": "sunshine",
  "parameters": { "hostname": "192.168.1.50" },
  "input": null,
  "continuation": null
}
```

Response (`200 OK`):

```json
{
  "status": "pending",
  "message": "Enter this PIN in the Sunshine web UI.",
  "code": "4821",
  "continuation": "opaque-state",
  "pollIntervalMs": 1500
}
```

`status` values:
- `"pending"`: UI shows a modal dialog with `message` and `code` (if present) and polls again with `continuation` every `pollIntervalMs` ms.
- `"completed"`: UI merges optional `setParameters` into form fields (which are encrypted on save if marked secret) and optional `fieldOptions` into select fields.
- `"failed"`: UI displays `message` as an error banner.

## Reverse Proxy Security (`/plugins/{plugin_id}/*`)

`molcajete-gateway` proxies HTTP and WebSocket traffic for the plugin's browser client under `/plugins/{plugin_id}/*`:

- **Path isolation**: Requests containing `.` or `..` segments or targeting `/plugins/{plugin_id}/internal*` are rejected with `403 Forbidden`.
- **Authentication**: Requires a valid gateway session (`molcajete_session` / `header_auth`), an active scoped `molcajete_plugin_access` cookie, or `X-Molcajete-Plugin-Session` header.
- **Credential isolation**: Gateway `Cookie`, `Authorization`, `Host`, and `X-Molcajete-Plugin-Session` headers are stripped before reaching the plugin; `Set-Cookie` headers from the plugin are stripped before reaching the browser; redirects are not followed automatically.
- **WebSockets**: `Sec-WebSocket-Protocol` negotiation is forwarded cleanly, and text/binary/ping/pong/close frames are relayed bidirectionally.

## Browser `iframe` ↔ Host `postMessage` Bridge

The Web UI hosts `<iframe src="/plugins/{id}/...">` on the gateway's own origin (`event.origin === window.location.origin`).

### Inbound (iframe → host)

| `type` | Additional fields | Meaning |
| --- | --- | --- |
| `molcajete:plugin:ready` | | Client loaded and ready to receive host context (`molcajete:host:init`). |
| `molcajete:plugin:status` | `kind`: `"connecting" \| "connected" \| "disconnected" \| "failed"`, optional `title`, `detail` | Controls the host `StatusOverlay`. |
| `molcajete:plugin:stats` | optional `rttMs`, `bytesToBrowser`, `bytesToHost` | Updates live session RTT and cumulative byte counters sent on subsequent heartbeats. |
| `molcajete:plugin:open-menu` | | Opens the molcajete session menu drawer (useful when the iframe captures keyboard shortcuts). |
| `molcajete:plugin:leave` | | Requests clean session disconnect and return to the connections list. |

Simple clients that do not emit `molcajete:plugin:ready` or `molcajete:plugin:status` are automatically revealed `2 s` after the iframe `load` event fires.

### Outbound (host → iframe)

| `type` | Additional fields | Meaning |
| --- | --- | --- |
| `molcajete:host:init` | `theme`, `locale` (`"en"` \| `"ko"`), `connectionName` | Sent in response to `molcajete:plugin:ready`. |
| `molcajete:host:disconnect` | | Sent immediately before tearing down the session. |
