# Deployment

How to build, run, secure, upgrade, and mix versions of `molcajete-gateway` and `molcajeted`. Every CLI flag, environment variable, and TOML setting is listed in [Configuration Reference](configuration.md); user and authentication setup is in [Authentication](authentication.md) and [Administration](administration.md); metrics and logging are in [Observability](observability.md).

## Topology and ports

```text
browser
  -> reverse proxy (HTTPS)               e.g. deploy/nas-nginx.conf
  -> molcajete-gateway:8080              web UI, /api, /websocket-tunnel, /healthz
  -> molcajeted:4822 or guacd:4822       Guacamole protocol (unauthenticated TCP)
  -> remote targets                      VNC, RDP, SSH (molcajeted); also Telnet/K8s (guacd)
```

| Container / binary | Image target | Ports | Notes |
| --- | --- | --- | --- |
| `molcajete-gateway` | `gateway` | `8080` HTTP/WS, `9100` telemetry | Serves built UI from `/usr/share/molcajete/web`, manages DB & recordings. |
| `molcajeted` | `daemon` | `4822` Guacamole TCP, `9100` telemetry (`9101` in Compose/K8s) | Includes `ffmpeg` (`libsvtav1`, `libx265`, `libx264`). |

> [!CAUTION]
> The Guacamole protocol on port `4822` has **no authentication**. Bind `molcajeted` to loopback (`127.0.0.1`) or keep it on a private pod/bridge network reachable only by the gateway. Keep telemetry ports (`9100`/`9101`) behind the cluster or loopback so reverse proxies never expose `/metrics` or `/debug/pprof/*`.

## Building the container images

```sh
docker build --target gateway -t molcajete-gateway:<tag> .
docker build --target daemon  -t molcajeted:<tag> .
```

Image build details (`Dockerfile`):
- Build toolchain defaults: `RUST_VERSION=1.94`, `DEBIAN_SUITE=trixie`, `BUN_VERSION=1.4.0`, `WASM_BINDGEN_VERSION=0.2.130`.
- Default Cargo profile: `CARGO_PROFILE=profiling` (release optimization with `debug = "line-tables-only"` for CPU flamegraph symbolization). Pass `--build-arg CARGO_PROFILE=release` for slightly smaller binaries without line tables.
- Both images run on `debian:trixie-slim` as uid `10001` (`molcajete`) under `tini` as PID 1, default `MOLCAJETE_LOG_FORMAT=json`, and stop cleanly on `SIGTERM`.
- Building `molcajeted` requires a C compiler (`ring`, `libzstd-sys`). Compiling with `--features openh264` bundles OpenH264 (requires a C++ compiler) for built-in H.264 video fallback and non-macOS server-side EGFX H.264 decoding; the stock Docker images omit `openh264` and rely on `ffmpeg` for video encoding and browser-side WebCodecs (`video/x-molcajete-egfx-h264-v1`) for EGFX H.264 passthrough.

## Running

### Docker Compose (single host)

`deploy/compose.yml` starts `gateway` and `molcajeted` with SQLite on a named volume (`gateway-data:/var/lib/molcajete`), JSON logs, telemetry, profiling, and browser client reports enabled:

```sh
cp deploy/gateway.toml deploy/gateway.local.toml   # set admin password and connections
docker compose -f deploy/compose.yml up -d --build
open http://127.0.0.1:8080
curl -s http://127.0.0.1:9100/metrics | head      # gateway metrics
curl -s http://127.0.0.1:9101/metrics | head      # molcajeted metrics
```

All ports bind to `127.0.0.1` only. Place a TLS reverse proxy in front before exposing to a network.

### Kubernetes

`deploy/k8s/` provides a Kustomize template running `gateway` and `molcajeted` as two containers in one pod (`127.0.0.1:4822`):

1. Create a configuration file from `deploy/gateway.toml` with `[guacd] host = "127.0.0.1"`.
2. Store it in a Secret named `molcajete-config` (key `gateway.toml`), for example via Sealed Secrets, and reference it in `deploy/k8s/kustomization.yaml`:
   ```sh
   kubectl create secret generic molcajete-config -n molcajete \
     --from-file=gateway.toml=./gateway.toml --dry-run=client -o yaml \
     | kubeseal -o yaml > sealed-secret.yaml
   ```
3. Update image repositories/tags in `deploy/k8s/deployment.yaml` and customize `deploy/k8s/ingress.yaml` (defaults to `ingressClassName: tailscale`).
4. **Configure persistent storage and secrets (required)**:
   > [!WARNING]
   > `deploy/k8s/deployment.yaml` sets `readOnlyRootFilesystem: true` on `gateway` and mounts only `/etc/molcajete` (read-only) and `/tmp` (`emptyDir`). Without either mounting a writable PersistentVolume at `/var/lib/molcajete` (`MOLCAJETE_DATA_DIR`) **or** configuring an external PostgreSQL/MySQL `[database]` and explicit `[secrets]` / `MOLCAJETE_SECRET_KEY`, the gateway cannot create `molcajete.db`, `secret.key`, or recordings and will fail or lose state.
   - If using external PostgreSQL/MySQL, pass `MOLCAJETE_DATABASE_URL` and `MOLCAJETE_SECRET_KEY` via Secrets, and mount a PersistentVolume for `[recordings] directory` if recordings are enabled.
   - If running multiple gateway replicas, use PostgreSQL or MySQL, set `[auth.throttle] store = "database"`, share `[recordings] directory` via `ReadWriteMany` storage, and configure sticky sessions for live session sharing/ending (active sessions and share links live in each replica's memory).

Template behavior notes:
- `strategy: Recreate` ensures old and new gateway versions never share the database simultaneously during upgrades.
- `/tmp` uses a disk-backed `emptyDir` (`256Mi`) for `ffmpeg` scratch files and `pprof` samples.
- `gateway` probes `GET /healthz` on port `8080`; `molcajeted` binds `127.0.0.1` and probes `GET /healthz` on telemetry port `9101`.
- Gateway memory limit (`512Mi`) accounts for ~150 MiB needed when symbolizing CPU profiles; `molcajeted` CPU limit (`4`) bounds image/video encoding.
- With `[oidc]` or `[header_auth.jwt]`, pods require outbound HTTPS access to the provider's discovery/JWKS endpoints.

### `molcajeted` natively on macOS (VideoToolbox)

Linux containers on macOS cannot access Apple's media engine. Running `molcajeted` natively on macOS enables hardware **VideoToolbox** encoding (H.265 and H.264) and server-side VideoToolbox H.264 decoding for EGFX while keeping the gateway in a container or cluster:

```text
gateway (pod) -> host.orb.internal:4822 -> molcajeted (launchd agent, 127.0.0.1:4822 on Mac)
```

1. Build and install the binary and Homebrew `ffmpeg` (for software AV1 / fallback):
   ```sh
   cargo build --profile profiling -p molcajete-daemon
   install -m 755 target/profiling/molcajeted ~/.local/bin/molcajeted
   brew install ffmpeg
   ```
2. Copy `deploy/macos/io.molcajete.molcajeted.plist` to `~/Library/LaunchAgents/`, replace `/Users/USER`, and bootstrap it:
   ```sh
   mkdir -p ~/Library/Logs/molcajete
   launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/io.molcajete.molcajeted.plist
   grep '"video encoders"' ~/Library/Logs/molcajete/molcajeted.log | tail -1
   ```
   After upgrading the binary: `launchctl kickstart -k gui/$(id -u)/io.molcajete.molcajeted`.
3. Point the gateway at `host.orb.internal:4822` (and remove `molcajeted` from the pod if desired).

macOS notes:
- The plist sets `MOLCAJETED_VIDEO=h265,h264,av1` so VideoToolbox hardware H.265/H.264 is chosen ahead of software AV1, and sets `MOLCAJETED_FFMPEG=/opt/homebrew/bin/ffmpeg` because `launchd` omits Homebrew from `PATH`.
- `molcajeted` binds to `127.0.0.1` (OrbStack forwards `host.orb.internal` to Mac loopback, including telemetry port `9101`).
- Remote targets are resolved from the Mac (use LAN/Tailnet addresses rather than cluster DNS; `host.orb.internal:5900` reaches macOS Screen Sharing).
- `launchd` does not rotate `StandardOutPath`; truncate or configure `/etc/newsyslog.d/` periodically.

### Natively on Windows (NVENC, QSV, AMF)

Running `molcajeted` natively on Windows gives `ffmpeg` access to GPU hardware encoders (NVENC, QSV, AMF) unavailable inside WSL or containers.

1. Build with the MSVC toolchain on Windows or cross-compile from Linux with `x86_64-pc-windows-gnu`:
   ```sh
   cargo build --release -p molcajete-gateway -p molcajete-daemon
   # or from Linux:
   rustup target add x86_64-pc-windows-gnu
   cargo build --release --target x86_64-pc-windows-gnu -p molcajete-gateway -p molcajete-daemon
   ```
   Build the web UI via `scripts/build-web.sh` (in WSL or Git Bash) and set `MOLCAJETE_STATIC_DIR` to `web/dist`.
2. Put a hardware-enabled `ffmpeg` in `PATH` or set `MOLCAJETED_FFMPEG`.
3. Run under a service wrapper (WinSW, NSSM) or Task Scheduler; both binaries exit cleanly on `Ctrl+C`.

Windows differences:
- **Drive folders** (`drive-path`) must reside on a local drive letter (`C:\ProgramData\molcajete\drives\<connection>`); UNC network shares (`\\server\share`) are rejected, symlinks/junctions are blocked, and `create-drive-path` inherits parent ACLs (restrict the parent directory ACL to the service user).
- **`secret.key`** (`<data_dir>\secret.key`) is created without restricted ACLs; lock it down after first start (`icacls secret.key /inheritance:r /grant:r "%USERNAME%:F"`).
- **`--profiling` is unavailable** (`SIGPROF` is Unix-only; passing `--profiling` fails startup). Metrics and logs work normally.
- **Smart App Control / WDAC** may block unsigned executables.

### `molcajeted` shared drive storage

For RDP connections with `enable-drive`, place `drive-path` on a persistent directory per connection (e.g. `/var/lib/molcajete/drives/<connection>`). Mount it as a volume in container deployments (and use `ReadWriteMany` across multiple `molcajeted` replicas). Files remain until deleted manually or by users.

## Reverse proxy

`deploy/nas-nginx.conf` and `deploy/nas-nginx.upstream.inc` show an edge nginx reverse proxy in front of a Tailscale ingress. Any reverse proxy in front of `molcajete-gateway` must satisfy:

- **WebSocket upgrades**: pass `Upgrade` and `Connection` headers on `/websocket-tunnel`, disable buffering (`proxy_buffering off`), and use a long idle timeout (e.g. `3600s`).
- **Subprotocol header**: pass `Sec-WebSocket-Protocol` in both directions (`molcajete-binary-v1, guacamole`). Dropping it on the request forces text mode; dropping it on the response breaks the browser WebSocket handshake.
- **Disable WebSocket compression**: do not negotiate `permessage-deflate` on `/websocket-tunnel` (payloads are already compressed).
- **Host, Origin, and Authorization**: forward `Host` (or `X-Forwarded-Host`) and `Authorization` unchanged. The gateway rejects state-changing cookie requests and cookie-authenticated tunnels whose `Origin` does not match the host.
- **HTTPS**: pass `X-Forwarded-Proto: https` so session cookies receive the `Secure` attribute.
- **Client IP forwarding**: list the TCP peer proxy (or ingress pod CIDR) in `[server] trusted_proxies`. Set `X-Real-IP` and overwrite (do not append) `X-Forwarded-For` at the edge proxy to `$remote_addr`. Without `trusted_proxies`, all users share one per-address sign-in throttle bucket.

## Secrets and key rotation

Connection credentials (passwords, private keys, passphrases, tokens) and user TOTP secrets are encrypted in the database with AES-256-GCM (`enc:v1:<key-id>:...`):

- **Key format**: 32 random bytes encoded in base64 (`openssl rand -base64 32`).
- **Precedence**: `MOLCAJETE_SECRET_KEY` → `[secrets] key_file` → `[secrets] key` → auto-generated `<data_dir>/secret.key` (`0600` on Unix).
- **Backup rule**: back up the key alongside the database, stored separately. If the database already contains `enc:v1:` secrets and the configured key is missing or mismatched, the gateway refuses to start with the required `key=<id>`.

### Rotating the secret key

1. Generate a new key and configure it as the primary key while keeping the old key in `previous_key_files` / `previous_keys`:
   ```toml
   [secrets]
   key_file = "/run/secrets/molcajete-secret-key-2"
   previous_key_files = ["/run/secrets/molcajete-secret-key"]
   ```
2. Restart all gateway replicas so new writes use the new key while old values still decrypt.
3. Re-encrypt all existing connection credentials and TOTP secrets in one transaction:
   ```sh
   molcajete-gateway --config gateway.toml rotate-key
   ```
4. Remove `previous_key_files` / `previous_keys`, restart, and back up the new key. (Note: rotating the key invalidates stateless resume keys for currently held `molcajeted` sessions until they expire.)

## Upgrading and migrations

The gateway ships `web/dist` and applies pending SQL migrations automatically at startup (for SQLite, PostgreSQL, and MySQL/MariaDB) and before running subcommands. **There are no down migrations—always back up the database (and secret key) before upgrading.**

| Migration | Changes |
| --- | --- |
| `20261125000000_init` | `molcajete_user`, `molcajete_connection`, `molcajete_connection_parameter`, `molcajete_connection_permission`, `molcajete_session`. |
| `20261126000000_groups_roles_folders` | Replaces `molcajete_user.is_admin` with `role`; adds `molcajete_group`, `molcajete_group_member`, `molcajete_connection_group` (folders), `parent_id` on connections, and group/folder permission tables. **Older binaries cannot run after this migration.** |
| `20261126000100_recordings` | `molcajete_connection_attribute` and `molcajete_recording`. |
| `20261126000200_oidc` | `molcajete_user_identity`, `molcajete_oidc_login`, `molcajete_session.id_token`. |
| `20261127000000_audit_log` | `molcajete_audit_log`. |
| `20261127000200_connection_history` | `molcajete_connection_history`. |
| `20261127000300_api_tokens` | `molcajete_api_token` and `molcajete_session_ticket`. |
| `20261127000400_connection_handshake_timeout` | Adds `molcajete_connection.guacd_handshake_timeout`. |
| `20261128000000_on_demand_recordings` | Adds `session_id` and `started_by` to `molcajete_recording`. |
| `20261202000000_totp` | Adds TOTP columns on `molcajete_user`, `mfa_required` on `molcajete_group`, `molcajete_recovery_code`, and `molcajete_mfa_login`. |
| `20261203000000_webauthn` | Adds `molcajete_webauthn_credential` and `molcajete_webauthn_ceremony`. |
| `20261203000100_signin_throttle` | Adds `molcajete_signin_failure`, `molcajete_signin_known`, and `molcajete_signin_lockout`. |

Upgrade notes:
- **Plaintext credential sealing**: on every startup, `seal_plaintext_secrets` encrypts any plaintext connection credentials in one transaction. Rolling back to a gateway before credential encryption requires restoring the pre-upgrade database backup.
- **Strict config parsing**: older gateway versions reject newer config sections (`[oidc]`, `[ldap]`, `[header_auth]`, `[recordings]`, `[audit]`, `[secrets]`, `[history]`, `[api_tokens]`, `[sharing]`, `[auth.throttle]`, `[auth.mfa]`, `[auth.webauthn]`). Roll back `gateway.toml` together with the binary if downgrading.

## Mixed versions and stock Guacamole

`molcajete-client`, `molcajete-gateway`, and `molcajeted` negotiate every extension per session and fall back cleanly when paired with older versions or stock Apache Guacamole (`guacd` / `guacamole-common-js`):

| Feature | Requirements | Fallback with older or stock peers |
| --- | --- | --- |
| **Binary tunnel** (`molcajete-binary-v1`) | Client + gateway (WS subprotocol); gateway + `molcajeted` (`molcajete-binary` arg) | Client+gateway new with `guacd`: gateway transcodes base64 → binary (`framing="transcoded"`). Older gateway or stock client: `text` protocol. |
| **zstd images** (`image/x-molcajete-zstd-v1`) | Client + `molcajeted` (any gateway relays) | Falls back to PNG (`?png` or `--image-zstd false` disables). |
| **Video mode** (`video/av1`, `h265`, `h264`) | Client + `molcajeted` (any gateway relays) | Falls back to PNG/JPEG images (`--video none` disables). |
| **EGFX H.264 passthrough** (`video/x-molcajete-egfx-h264-v1`) | Client (`VideoDecoder` + `VideoFrame.copyTo`) + `molcajeted` (gateway strips when recording) | Falls back to server-side EGFX decode + images/video mode (or bitmap updates). |
| **Apply-time pacing** (`apply-us`) | Client + `molcajeted` (any gateway relays) | Stock/older clients omit reply; `molcajeted` paces by smoothed `sync` RTT. |
| **Session resume** (`molcajete-resume`) | Browser (`localStorage`/Web Locks) + gateway (`[secrets]`) + `molcajeted` | Stock `guacd`, one-time tickets, and IronRDP end sessions on disconnect. |
| **RDP resize/DPI & display control** | Client + gateway (`param.dpi`, `param.resize-method`) + `molcajeted` | Stock `guacd`: changes take effect on next connect; menu controls remain enabled. |
| **Desktop & terminal key bars** | Web UI + `molcajete-client` (`shift`/`meta` held modifiers); gateway (`desktop-key-bar` attribute) | Older gateway rejects saving `desktop-key-bar`; per-session toggle still works. |
| **SSH jump hosts** | `molcajeted` (`jump-hosts` / `jump-host-*` params) | Stock `guacd` ignores parameters and connects directly (usually failing). |
| **File transfer extensions** (`get-error`, `size=`, `max-file-size`) | `molcajeted` + `molcajete-client` | Stock `guacd`: transfers work without sizes, allowed-direction flags, `get-error`, or `max-file-size`. |
| **Session sharing & shadowing** | Gateway + web UI + join-capable daemon (`select,$id`) | Works with both `molcajeted` and stock `guacd 1.6` (gateway disconnects viewers when owner leaves `guacd`). |
| **IronRDP web client** | Web UI + gateway + `molcajeted` (`select,rdp-relay`) | Fails with `RDP relay handshake failed` against stock `guacd` or older `molcajeted`. |
