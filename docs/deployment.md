# Deployment

How to build, run, configure and upgrade molcajete. Managing users, groups, connections, single sign-on and recordings from the web UI is in [administration.md](administration.md); logs, metrics and profiles are in [observability.md](observability.md).

## Components

```text
browser
  -> reverse proxy (HTTPS)               deploy/nas-nginx.conf, optional
  -> gateway:8080                        web UI, /api, /websocket-tunnel, sign-in
  -> molcajeted:4822 or guacd:4822       Guacamole protocol
  -> remote desktops                     VNC, RDP, SSH (molcajeted); any guacd protocol (guacd)
```

- **molcajete-gateway** serves the web UI and the wasm client, keeps users, groups, connections, folders and recordings in a database, signs people in (passwords or OpenID Connect), and relays each session between a WebSocket and a Guacamole daemon. It writes session recordings itself.
- **molcajeted** is the Rust Guacamole daemon. It speaks VNC, RDP and SSH. The gateway can also use a stock `guacd` (Apache Guacamole 1.x) for any connection, for example for telnet or Kubernetes, and each connection can name its own daemon.

| Container | Image target | Ports |
| --- | --- | --- |
| gateway | `gateway` | `8080` HTTP, `9100` telemetry |
| molcajeted | `daemon` (includes ffmpeg) | `4822` Guacamole protocol, `9100` telemetry (`9101` in the Kubernetes example, where both containers share a pod) |

The Guacamole protocol has no authentication: keep port 4822 on loopback or on a private network that only the gateway reaches. The telemetry ports are separate from the service ports, so the reverse proxy never exposes them; only an in-cluster collector needs them.

## Building the images

```bash
docker build --target gateway -t molcajete-gateway:<tag> .
docker build --target daemon  -t molcajeted:<tag> .
```

- The default Cargo profile is `profiling`: the release build plus `debug = "line-tables-only"`, so CPU profiles resolve inlined functions to source lines. `--build-arg CARGO_PROFILE=release` builds slightly smaller images.
- The gateway image builds the wasm client and the React UI with `scripts/build-web.sh` and serves them from `/usr/share/molcajete/web`.
- The daemon image installs Debian's ffmpeg, which molcajeted runs as a child process for the libsvtav1, libx265 and libx264 encoders.
- Both images run as uid 10001 with `tini` as PID 1, set `MOLCAJETE_LOG_FORMAT=json`, and stop cleanly on SIGTERM.
- Building molcajeted needs a C compiler (for `ring` and the bundled libzstd). `--features openh264` adds a built-in H.264 encoder and needs a C++ compiler. Outside macOS the same feature is what decodes the H.264 of the RDP graphics pipeline; without it RDP servers are offered the pipeline without H.264. The images are built without it.

To run the images on a cluster, push them to a registry its nodes pull from:

```bash
docker tag molcajete-gateway:<tag> registry.example.com/molcajete-gateway:<tag>
docker push registry.example.com/molcajete-gateway:<tag>
docker tag molcajeted:<tag> registry.example.com/molcajeted:<tag>
docker push registry.example.com/molcajeted:<tag>
```

## Running

### Docker Compose (single host)

`deploy/compose.yml` runs the gateway and molcajeted as two services, with SQLite on a named volume and telemetry, profiling and browser reports turned on.

```bash
cp deploy/gateway.toml deploy/gateway.local.toml   # set the admin password and connections
docker compose -f deploy/compose.yml up -d --build
open http://127.0.0.1:8080
curl -s http://127.0.0.1:9100/metrics | head      # gateway
curl -s http://127.0.0.1:9101/metrics | head      # molcajeted
```

All ports are published on 127.0.0.1 only. Put a reverse proxy with TLS in front before exposing the gateway (see [Reverse proxy](#reverse-proxy)).

### Kubernetes

`deploy/k8s/` is a kustomize template to copy into a GitOps repository. Both containers run in one pod: the gateway reaches molcajeted on `127.0.0.1:4822`, and only the gateway's HTTP port leaves the pod through the Service.

1. Write the configuration from `deploy/gateway.toml`, with `[guacd] host = "127.0.0.1"`.
2. The configuration holds passwords, so store it as a Secret named `molcajete-config` with the key `gateway.toml`, for example as a SealedSecret:

   ```bash
   kubectl create secret generic molcajete-config -n molcajete \
     --from-file=gateway.toml=./gateway.toml --dry-run=client -o yaml \
     | kubeseal -o yaml > sealed-secret.yaml
   ```

3. Uncomment `sealed-secret.yaml` in `kustomization.yaml` and set the image names and tags in `deployment.yaml`.
4. Choose where state lives. Either set `MOLCAJETE_DATABASE_URL` to PostgreSQL or MySQL (keep the URL in a Secret), or mount a PersistentVolume at `/var/lib/molcajete` for the SQLite file. Session recordings also need a PersistentVolume (`[recordings] directory`, by default `/var/lib/molcajete/recordings`). The template mounts neither, so without one everything created in the web UI, and every recording, is lost when the pod restarts.
5. Give the gateway its [secret key](#secrets) for stored connection credentials: `[secrets] key = "…"` (from `openssl rand -base64 32`) in the same Secret as the configuration, or `MOLCAJETE_SECRET_KEY` from a Secret of its own. Keep a copy outside the cluster with the database backups. Without a key the gateway generates `/var/lib/molcajete/secret.key`, which only survives with a PersistentVolume there.
6. Pick an Ingress. `ingress.yaml` is a Tailscale ingress (`ingressClassName: tailscale`) that the reverse proxy example connects to; replace it with your own if needed. With Argo CD, add an Application and allow the `molcajete` namespace in its AppProject.

Notes on the template:

- The Deployment uses the `Recreate` strategy, so an old and a new gateway never share the database during an upgrade (see [Upgrading](#upgrading)).
- Root filesystems are read-only; a disk-backed `emptyDir` at `/tmp` holds ffmpeg's temporary files and the CPU profiler's samples.
- molcajeted listens on `127.0.0.1` (`MOLCAJETED_BIND_HOST`), so its probe uses the telemetry listener's `/healthz`; the gateway is probed on `/healthz` of its HTTP port.
- The memory limit of the gateway (512Mi) leaves room for the about 150 MiB that symbolizing a CPU profile takes; without profiling the gateway needs a few MiB. molcajeted's CPU limit (4 cores) bounds image and software video encoding; raise it if profiles show throttling.
- With `[oidc]`, the gateway calls the identity provider's discovery, token, keys and userinfo endpoints: the pod needs outbound HTTPS to the provider.
- If the remote desktops are on the LAN, check first that pods can reach LAN addresses.

### molcajeted natively on macOS (VideoToolbox)

Containers on a Mac (OrbStack, Docker Desktop) run in a Linux VM without access to the Mac's media engine, so molcajeted in a container encodes video in software. Run natively on macOS, molcajeted encodes H.265 and H.264 with VideoToolbox. There is no AV1 hardware encoder; AV1 still uses SVT-AV1 when Homebrew's ffmpeg has it. The gateway can stay in the cluster:

```text
gateway (pod) -> host.orb.internal:4822 -> molcajeted (launchd agent, 127.0.0.1:4822 on the Mac)
```

1. Build and install the binary:

   ```bash
   cargo build --profile profiling -p molcajete-daemon
   install -m 755 target/profiling/molcajeted ~/.local/bin/molcajeted
   brew install ffmpeg   # software AV1 and fallback encoders
   ```

2. Copy `deploy/macos/io.molcajete.molcajeted.plist` to `~/Library/LaunchAgents/`, replace `/Users/USER`, and start it:

   ```bash
   mkdir -p ~/Library/Logs/molcajete
   launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/io.molcajete.molcajeted.plist
   grep '"video encoders"' ~/Library/Logs/molcajete/molcajeted.log | tail -1
   # H.265: VideoToolbox (hardware), then ffmpeg libx265; H.264: VideoToolbox (hardware), ...
   ```

   After replacing the binary: `launchctl kickstart -k gui/$(id -u)/io.molcajete.molcajeted`.

3. Point the gateway at the Mac (`[guacd] host = "host.orb.internal"`) and remove the molcajeted container from the pod.

- The plist sets `MOLCAJETED_VIDEO=h265,h264,av1`. With the default order (`av1,h265,h264`), areas small enough for software AV1 would be encoded on the CPU instead of by VideoToolbox. It also sets `MOLCAJETED_FFMPEG=/opt/homebrew/bin/ffmpeg`, because launchd's `PATH` does not include Homebrew.
- molcajeted listens on loopback only. OrbStack forwards `host.orb.internal` to the Mac's loopback, so pods still reach it, and so does an in-cluster collector for the telemetry port (`host.orb.internal:9101`).
- A launchd agent runs only while the user is logged in. So does OrbStack, so the cluster and the daemon start and stop together.
- Remote desktop addresses are resolved on the Mac, not in the pod: cluster DNS names do not work, while LAN and Tailnet addresses do. On OrbStack, `host.orb.internal` is the Mac itself, and its port 5900 is macOS Screen Sharing.
- launchd does not rotate `StandardOutPath`. The log grows by a few lines per session; truncate it now and then or add an entry in `/etc/newsyslog.d/`.

### Natively on Windows (NVENC, QSV, AMF)

molcajeted in WSL or in a container on Windows encodes video in software: the GPU is not available to ffmpeg there. Run natively, it uses ffmpeg's hardware encoders (NVENC, QSV, AMF) when a trial encode works. The gateway builds for Windows too, so both can run on the same machine.

1. Build the binaries, with the Rust MSVC toolchain on Windows, or from Linux with mingw-w64 (`x86_64-pc-windows-gnu` target). Neither needs NASM or CMake:

   ```bash
   cargo build --release -p molcajete-gateway -p molcajete-daemon
   # from Linux: rustup target add x86_64-pc-windows-gnu
   #             cargo build --release --target x86_64-pc-windows-gnu -p molcajete-gateway -p molcajete-daemon
   ```

   Build the web UI with `scripts/build-web.sh` (in WSL or Git Bash) and point the gateway's `MOLCAJETE_STATIC_DIR` at `web/dist`.

2. Install an ffmpeg build that has the hardware encoders, and put it in `PATH` or set `MOLCAJETED_FFMPEG`. `grep '"video encoders"'` in molcajeted's log shows which ones it found.

3. Run both as services. There is no built-in Windows service support: use a service wrapper (WinSW, NSSM) or a Task Scheduler task that starts at boot. Both stop cleanly on Ctrl+C, which service wrappers such as WinSW send before killing the process.

What differs from Linux:

- **Drive folders** must be on a drive letter (`C:\ProgramData\molcajete\drives\<connection>`); network shares (`\\server\share`) are refused. molcajeted serves the folder without following symbolic links or junctions out of it, and the browser's side refuses names Windows would read as something else than a file in the folder (`C:`, `a:stream`, `CON`, `nul.txt`, a trailing dot or space). A folder made by `create-drive-path` takes the permissions of its parent instead of being restricted to molcajeted's user: give the parent an ACL that only that user can read.
- **The secret key file** (`<data_dir>\secret.key`) is created without restricted permissions, and no warning is logged when others can read it. Restrict it after the first start, for example with `icacls secret.key /inheritance:r /grant:r "%USERNAME%:F"`.
- **`--profiling` is not available**: CPU profiles rely on `SIGPROF`. Metrics and logs work as on Linux.
- **Smart App Control and WDAC** may block unsigned binaries. Sign them, or allow them through the organisation's policy.

### From source

For development, `cargo run -p molcajete-gateway -- --config gateway.toml` and `cargo run -p molcajete-daemon -- -l 4823` run both processes from the checkout; the README's quick start builds the web client first. `docker/compose.yml` starts test targets (stock guacd, VNC, SSH, xrdp) that `gateway.example.toml` points at, and `docker/keycloak/` a Keycloak test realm with a matching `gateway.keycloak.toml`, and `docker/ldap/` an OpenLDAP and a Samba Active Directory with `gateway.openldap.toml` and `gateway.ad.toml`.

## Reverse proxy

`deploy/nas-nginx.conf` and `deploy/nas-nginx.upstream.inc` are an nginx example in front of a Tailnet-only ingress. Copy both into nginx's `conf.d/` and fill in the domain, the upstream address and the TLS server name. What any proxy must do:

- **WebSocket.** `/websocket-tunnel` needs the `Upgrade` and `Connection` headers passed through, buffering off, and a long idle timeout (the example allows one hour; the client pings every few seconds, so this only ends dead tunnels).
- **Subprotocol.** The client offers two WebSocket subprotocols (`Sec-WebSocket-Protocol: molcajete-binary-v1, guacamole`) and the gateway answers with one. Pass that header in both directions, as nginx does by default. A proxy that drops it from the request leaves the tunnel on the text protocol; one that drops it from the response makes the browser refuse the connection. With `molcajete-binary-v1` most messages are binary WebSocket frames.
- **No compression on the tunnel.** Do not let a proxy negotiate `permessage-deflate` on `/websocket-tunnel`: the payload is already compressed images and video.
- **Host and Origin.** Pass `Host` (or `X-Forwarded-Host`) through unchanged. The gateway refuses state-changing API requests and tunnels whose `Origin` does not match it, except those authenticated by an API token or a one-time session link. Pass the `Authorization` header through for API tokens.
- **HTTPS.** Send `X-Forwarded-Proto: https`; the gateway then marks its session cookie `Secure`. Cookies are `HttpOnly` and `SameSite=Strict`.
- **Client addresses.** List the proxy that connects to the gateway in [`[server] trusted_proxies`](#server). The gateway takes the client's address from `X-Real-IP`, otherwise from `X-Forwarded-For`, **only when the TCP peer is one of those proxies**; from anyone else the headers are ignored, since a client could put any address there. The address goes into logs and the audit log (`203.0.113.9 (via 10.0.0.2)`) and is what [failed sign-ins are counted by](administration.md#repeated-failed-sign-ins) and what [API tokens' address lists](administration.md#api-tokens) are checked against. **Without `trusted_proxies`, every client behind the proxy has the proxy's address**: they share one limit of failed sign-ins, so a few typos in one place can make the gateway refuse everyone for a few minutes, and logs show only the proxy.
  - Set both headers at the edge proxy to `$remote_addr`, overwriting rather than appending, so clients cannot spoof them. Proxies in between (such as the Tailscale ingress) replace `X-Forwarded-For` but pass `X-Real-IP` through, and `X-Real-IP` wins.
  - `trusted_proxies` names the hop the gateway sees, not the edge: in Kubernetes that is the ingress controller's (or the Tailscale ingress proxy's) pod address, so list the cluster's pod range (`kubectl get pods -A -o wide` shows the addresses). From `X-Forwarded-For` the gateway takes the rightmost address that is not a trusted proxy, so list any proxies in between as well.
  - Anyone who can reach the gateway from a trusted range can claim any address; keep those ranges to the proxies and the cluster.
  - If nginx runs in Docker with published ports, `$remote_addr` may be the Docker bridge for every client; use host networking to see real addresses.
- **Single sign-on.** The `redirect_url` and `post_logout_redirect_url` in `[oidc]` are the browser-visible URLs behind the proxy.

Once the gateway is public, the remote desktops depend on its sign-in. Use long passwords, restrict client addresses at the proxy, or sign in through your identity provider and turn the password form off ([`[oidc]`](#oidc)). The example also rate-limits requests and connections per client address.

## Configuration reference

The gateway reads one TOML file (`--config`, default `gateway.toml`). Unknown sections and keys are errors, so a typo stops the gateway at startup instead of being ignored. `gateway.example.toml` (development, with the `docker/compose.yml` targets) and `deploy/gateway.toml` (containers) are commented starting points.

```toml
[server]
listen = "127.0.0.1:8080"

[guacd]
host = "molcajeted"
port = 4822

[database]
url = "postgres://molcajete:secret@db/molcajete"

[recordings]
max_age_days = 90

[audit]
retention_days = 365

[history]
retention_days = 365

[[users]]
username = "admin"
password = "change-me"

[[connections]]
id = "desktop"
name = "Desktop (VNC)"
protocol = "vnc"
[connections.parameters]
hostname = "192.168.0.10"
port = "5900"
password = "change-me"
```

### Gateway command line and environment

| Flag | Environment variable | Default | |
| --- | --- | --- | --- |
| `-c`, `--config PATH` | `MOLCAJETE_CONFIG` | `gateway.toml` | The configuration file. |
| `--listen ADDR` | `MOLCAJETE_LISTEN` | | Overrides `server.listen`. |
| `--static-dir DIR` | `MOLCAJETE_STATIC_DIR` | | Overrides `server.static_dir`. |
| `--data-dir DIR` | `MOLCAJETE_DATA_DIR` | | Overrides `server.data_dir`. |
| `--database-url URL` | `MOLCAJETE_DATABASE_URL` | | Overrides `database.url`; an empty value is ignored. |
| `--client-reports` | `MOLCAJETE_CLIENT_REPORTS` | off | Accept browser performance reports ([observability.md](observability.md#browser-reports)). |
| `--log-format text\|json` | `MOLCAJETE_LOG_FORMAT` | `text` | See [observability.md](observability.md#options). |
| `--telemetry-listen ADDR` | `MOLCAJETE_TELEMETRY_LISTEN` | off | `/metrics`, `/healthz` and profiles on a separate port. |
| `--profiling` | `MOLCAJETE_PROFILING` | off | CPU profiles on the telemetry listener. |
| | `MOLCAJETE_OIDC_CLIENT_SECRET` | | The `[oidc]` client secret; wins over the file. |
| | `MOLCAJETE_SECRET_KEY` | | The [secret key](#secrets) for stored connection credentials; wins over `[secrets]`. |
| | `RUST_LOG` | `info,tower_http=warn,pprof=warn` | Log filter. |

The gateway image sets `MOLCAJETE_CONFIG=/etc/molcajete/gateway.toml`, `MOLCAJETE_LISTEN=0.0.0.0:8080`, `MOLCAJETE_STATIC_DIR=/usr/share/molcajete/web` and `MOLCAJETE_DATA_DIR=/var/lib/molcajete`, so the file need not repeat them.

Four subcommands work on the database directly, without a running gateway. They open it from the same configuration (and apply pending migrations), so run them with the same `--database-url` or `--data-dir` as the server, for example with `kubectl exec` in the gateway container.

- `set-password <username>` recovers access. It reads the password (at least 8 characters) from stdin, and makes the account an enabled administrator, creating it if needed:

  ```bash
  echo 'new-password' | molcajete-gateway --config gateway.toml set-password admin
  ```

- `reset-mfa <username>` turns a user's [two-step sign-in](administration.md#two-step-sign-in) off, for a user who lost their authenticator app and recovery codes.
- `clear-throttle --username <name> | --address <ip> | --all` lifts a lockout from failed sign-ins, with `[auth.throttle] store = "database"` ([administration.md](administration.md#repeated-failed-sign-ins)).
- `rotate-key` re-encrypts every stored connection credential, and every user's two-step sign-in secret, with the current secret key ([Rotating the key](#rotating-the-key)).

### `[server]`

| Key | Default | |
| --- | --- | --- |
| `listen` | `127.0.0.1:8080` | Address of the HTTP listener (web UI, `/api`, `/websocket-tunnel`, `/healthz`). |
| `static_dir` | `web/dist` | The built web client. A warning is logged when it has no `index.html`. |
| `data_dir` | `.` | Holds the default SQLite database (`molcajete.db`) and the default recordings directory. Created if missing. |
| `binary_tunnel` | `true` | Offer the `molcajete-binary-v1` WebSocket subprotocol, which carries image, video and audio data as raw bytes. `false` keeps every tunnel on the Guacamole text protocol. |
| `trusted_proxies` | `[]` | Reverse proxies whose `X-Real-IP` and `X-Forwarded-For` name the client: addresses or CIDR ranges, such as `["10.42.0.0/16", "127.0.0.1"]`. Requests from other peers are attributed to the peer. See [Reverse proxy](#reverse-proxy). |
| `public_url` | none | The browser-visible base URL of the gateway (`https://molcajete.example.com`), for the [one-time session links](administration.md#one-time-session-links) it hands out. Without it, links use the request's `X-Forwarded-Proto`, `X-Forwarded-Host` and `Host`, which is wrong when the application asking for links reaches the gateway at an internal address. |

### `[guacd]`

The daemon the gateway connects to, molcajeted or stock guacd. A connection can override it (see [`[[connections]]`](#connections)).

| Key | Default | |
| --- | --- | --- |
| `host` | `127.0.0.1` | Host name or address. |
| `port` | `4822` | |
| `handshake_timeout` | `15` | Seconds to wait for the handshake, which includes the daemon connecting to the remote desktop. A connection can set its own. |

### `[database]`

| Key | Default | |
| --- | --- | --- |
| `url` | none | `postgres://` (or `postgresql://`), `mysql://` (or `mariadb://`) or `sqlite://`. Without one, SQLite at `<data_dir>/molcajete.db`. |
| `max_connections` | `10` | Size of the connection pool. |

The schema is created and migrated when the gateway starts ([Upgrading](#upgrading)). Access checks use a recursive query (`WITH RECURSIVE`), which needs PostgreSQL, SQLite 3.8.3+, MySQL 8.0+ or MariaDB 10.2+. Keep the URL, which holds a password, in `MOLCAJETE_DATABASE_URL` from a Secret rather than in the file if the file is shared.

### `[auth]`

| Key | Default | |
| --- | --- | --- |
| `session_ttl_hours` | `12` | Lifetime of a sign-in session (the `molcajete_session` cookie), at least 1. |

`[auth.throttle]` limits failed password sign-ins; how it behaves is in [administration.md](administration.md#repeated-failed-sign-ins). A limit of `0` turns it off.

| Key | Default | |
| --- | --- | --- |
| `address_failures` | `10` | Failed sign-ins from one client address (any username; an IPv6 address counts as its /64) within `address_window_secs`. The next attempt from there gets `429`. |
| `address_window_secs` | `300` | |
| `username_failures` | `20` | Failed sign-ins for one username, from any address, within `username_window_secs`. The next attempt for that username gets `429`, except from addresses the user signed in from recently. |
| `username_window_secs` | `900` | |
| `known_address_days` | `30` | How long an address the user signed in from stays exempt from the username limit. |
| `max_concurrent_verifications` | `0` | Password checks (Argon2) running at once; `0` is the number of CPUs. |
| `verification_wait_secs` | `10` | How long a sign-in waits for a free check before it gets `503`. |
| `store` | `memory` | Where failures, lockouts and the addresses users signed in from are kept. `memory`: in each gateway replica, forgotten on restart. `database`: in the database, shared by every replica and kept over restarts; use it with more than one replica. |

With `store = "memory"` each gateway replica counts on its own and a restart forgets the counters; with `store = "database"` they count together, at the cost of a few small queries per sign-in, and old rows are deleted as their windows pass. Client addresses are only right behind a proxy listed in [`[server] trusted_proxies`](#server).

```toml
[server]
trusted_proxies = ["10.42.0.0/16"]

[auth.throttle]
address_failures = 10
username_failures = 20
```

`[auth.mfa]` is [two-step sign-in](administration.md#two-step-sign-in) with an authenticator app. Users can turn it on for themselves without this section.

| Key | Default | |
| --- | --- | --- |
| `required` | `false` | Every user must use it for password sign-ins; one who has not set it up does so at their next sign-in. Groups can require it of their members instead. Single sign-on is not affected. |
| `issuer` | `molcajete` | The name authenticator apps show for the account, next to the username. |

```toml
[auth.mfa]
required = true
issuer = "Example remote desktops"
```

`[auth.webauthn]` says where [passkeys and security keys](administration.md#passkeys-and-security-keys) work.

| Key | Default | |
| --- | --- | --- |
| `origins` | `[server] public_url` | Browser-visible addresses (`https://host[:port]`) where passkeys can be added and used; each passkey works only at the host it was added at. `https` is required except for `localhost`. An empty list turns passkeys off; without `public_url` and without this key they are off too. |

```toml
[auth.webauthn]
origins = ["https://molcajete.example.com"]
```

### `[secrets]`

The key that [stored connection credentials](administration.md#stored-credentials) (passwords, private keys, passphrases) are encrypted with in the database. A key is 32 random bytes written as base64; make one with `openssl rand -base64 32`.

| Key | Default | |
| --- | --- | --- |
| `key_file` | none | File holding the key. A warning is logged when other users can read it. |
| `key` | none | The key itself; set `key` or `key_file`, not both. |
| `previous_key_files`, `previous_keys` | `[]` | Retired keys that still decrypt values encrypted before a [rotation](#rotating-the-key). |

```toml
[secrets]
key_file = "/run/secrets/molcajete-secret-key"
```

The gateway takes the key from `MOLCAJETE_SECRET_KEY` first, then `key_file`, then `key`. **Without any, it uses `<data_dir>/secret.key`**, and on the first start generates that file (mode 0600; on Windows, see [Natively on Windows](#natively-on-windows-nvenc-qsv-amf)) and logs `generated a new secret key …; back it up together with the database`. That suits the single-host setup, where the key sits next to the SQLite file; with PostgreSQL or MySQL, or in Kubernetes, configure the key explicitly.

**Back the key up along with the database, but store it separately** (a password manager or secrets store): a database restored without its key has lost its stored credentials, and a key kept in the same backup as the database protects nothing. Losing the key loses the stored credentials, not the connections: they have to be typed again.

Starting without the right key fails with a message that names the key the stored values need, rather than sending wrong credentials to remote servers:

- `the database holds encrypted connection credentials but no secret key is configured and <data_dir>/secret.key does not exist`: the database was restored or moved without its key. Restore the key file, or configure the key.
- `a stored credential is encrypted with key <id>, which is not configured`: a different key is configured. The id is derived from the key and shown at every start (`secret key for stored credentials loaded key=<id>`).

#### Rotating the key

1. Make a new key and configure it as the key, and the old one as a previous key:

   ```toml
   [secrets]
   key_file = "/run/secrets/molcajete-secret-key-2"
   previous_key_files = ["/run/secrets/molcajete-secret-key"]
   ```

2. Restart the gateway (every replica). It now encrypts new values with the new key and still reads old ones.
3. Run `molcajete-gateway rotate-key` with that configuration. It re-encrypts every stored credential with the new key, in one transaction, and prints how many it changed.
4. Remove the previous key from the configuration and restart. Back up the new key with the database.

With the generated `<data_dir>/secret.key`, rename it (to `secret.key.old`, say), write the new key to `secret.key` and list the old file in `previous_key_files`.

### `[oidc]`

Sign-in through an OpenID Connect provider (authorization code flow with PKCE). Without this section only passwords are used. How sign-in, account linking and role and group sync behave, and notes for Keycloak, Authentik and Entra ID, are in [administration.md](administration.md).

```toml
[oidc]
issuer = "https://sso.example.com/realms/example"
client_id = "molcajete"
client_secret_file = "/run/secrets/oidc-client-secret"
redirect_url = "https://molcajete.example.com/api/auth/oidc/callback"
display_name = "Example SSO"
admin_groups = ["molcajete-admins"]
post_logout_redirect_url = "https://molcajete.example.com/"
```

| Key | Default | |
| --- | --- | --- |
| `issuer` | required | Discovery reads `<issuer>/.well-known/openid-configuration`. Must match the ID token's `iss` exactly, trailing slash included. |
| `client_id` | required | |
| `client_secret` | none | For confidential clients. |
| `client_secret_file` | none | Reads the secret from a file (trimmed). Set this or `client_secret`, not both. `MOLCAJETE_OIDC_CLIENT_SECRET` wins over both. Without any secret the gateway is a public client (PKCE only). |
| `redirect_url` | required | The browser-visible URL of `/api/auth/oidc/callback`; register it with the provider. A warning is logged when it does not end with that path. |
| `scopes` | `["profile", "email"]` | Requested besides `openid`. Add the scope that releases groups if the provider needs one. |
| `username_claim` | `preferred_username` | Claim holding the molcajete username; a dotted path reads a nested claim. Must not be empty. |
| `groups_claim` | `groups` | Claim holding a list of group names; dotted paths work (`realm_access.roles`). |
| `display_name` | `single sign-on` | The button reads *Sign in with &lt;display_name&gt;*. |
| `admin_groups` | `[]` | Members of any of these provider groups get the `admin` role. |
| `connection_manager_groups` | `[]` | Members of any of these, and of none of `admin_groups`, get the `connection_manager` role. |
| `sync_role` | `true` | With either list, set the user's own role from them on every sign-in, down to `user` for someone who left them. `false` only ever raises it. |
| `sync_groups` | `false` | Make the user a member of exactly the molcajete user groups named in `groups_claim` on every sign-in; other memberships are removed. |
| `create_groups` | `false` | With `sync_groups`, create a group (role `user`, no grants) for a provider group that has none; otherwise such names are skipped. |
| `group_prefix` | none | With `sync_groups`, sync only provider groups whose names start with this. Names are kept as they are. |
| `auto_create_users` | `true` | Create users on their first sign-in. `false` admits only users an administrator created beforehand, matched by username. |
| `password_login` | `true` | `false` hides the password form and refuses `POST /api/auth/login`. To get back in when the provider is unavailable, set it to `true`, restart, and use `set-password`. |
| `post_logout_redirect_url` | none | Where the provider sends the browser after signing out there; register it with the provider. |

Discovery happens at the first sign-in, not at startup, so a provider that is down does not stop the gateway. Sign-ins in progress are kept in the database, so several gateway replicas that share a database can share them. Cookies set during single sign-on are `Secure` when `redirect_url` is HTTPS.

### `[ldap]`

Password sign-in against an LDAP directory (Active Directory, OpenLDAP, …): users without a password here are checked against it. Which users are checked where, how a sign-in works and notes for Active Directory are in [administration.md](administration.md#directory-sign-in-ldap).

```toml
[ldap]
urls = ["ldaps://dc1.example.com"]
ca_file = "/etc/molcajete/directory-ca.pem"
bind_dn = "molcajete@example.com"
bind_password_file = "/run/secrets/ldap-bind-password"
user_base_dn = "OU=Staff,DC=example,DC=com"
user_filter = "(&(objectClass=user)(sAMAccountName={username}))"
username_attribute = "sAMAccountName"
id_attribute = "objectGUID"
group_base_dn = "OU=Groups,DC=example,DC=com"
group_filter = "(&(objectClass=group)(member:1.2.840.113556.1.4.1941:={dn}))"
admin_groups = ["molcajete-admins"]
```

| Key | Default | |
| --- | --- | --- |
| `urls` | required | `ldaps://` or `ldap://` URLs, tried in order when one cannot be reached. |
| `start_tls` | `false` | Upgrade `ldap://` connections with StartTLS. |
| `ca_file` | none | PEM file of CA certificates trusted besides the system's, for a directory with a private CA. The certificate must also be valid for the URL's host name. |
| `allow_insecure` | `false` | Allow `ldap://` without StartTLS. Passwords then cross the network in clear; the gateway refuses to start without it and warns with it. |
| `timeout_secs` | `10` | For connecting and for each request, 1–300. |
| `bind_dn` | none | The search account, which only needs to read users and groups. Without it, set `user_dn_template`. |
| `bind_password` | none | Its password. |
| `bind_password_file` | none | Reads it from a file (trailing newlines removed). Set this or `bind_password`, not both. `MOLCAJETE_LDAP_BIND_PASSWORD` wins over both. |
| `user_base_dn` | none | Where users are searched for, with the search account. |
| `user_filter` | `(uid={username})` | Must contain `{username}`, the name typed, escaped. |
| `user_dn_template` | none | Without a search account: the user's DN, with `{username}` (escaped), such as `uid={username},ou=people,dc=example,dc=org`. Groups are then read as the user. |
| `username_attribute` | `uid` | Gives the molcajete username (`sAMAccountName` on Active Directory). |
| `id_attribute` | `entryUUID` | An id that does not change when the entry is renamed or moved (`objectGUID` on Active Directory). |
| `group_base_dn` | none | Where groups are searched for; without it, users have no groups. |
| `group_filter` | `(member={dn})` | `{dn}` is the user's DN and `{username}` their username, both escaped. |
| `group_name_attribute` | `cn` | The group names that `admin_groups`, `sync_groups` and the others see. |
| `auto_create_users`, `admin_groups`, `connection_manager_groups`, `sync_role`, `sync_groups`, `create_groups`, `group_prefix` | as in [`[oidc]`](#oidc) | Applied to the directory's groups at every sign-in. |

The gateway does not connect at startup, so a directory that is down does not stop it; each sign-in opens its own connection.

### `[header_auth]`

Users named by an authenticating reverse proxy, in a plain header believed only from `trusted_proxies`, or in a JWT the proxy signs (`[header_auth.jwt]`). How it behaves and how to keep the header from being forged are in [administration.md](administration.md#sign-in-through-an-authenticating-proxy).

```toml
[header_auth]
trusted_proxies = ["10.42.0.15"]
user_header = "Remote-User"
groups_header = "Remote-Groups"
logout_url = "https://auth.example.com/logout"
admin_groups = ["molcajete-admins"]
```

| Key | Default | |
| --- | --- | --- |
| `trusted_proxies` | required without `jwt` | Addresses or CIDR ranges; the TCP peer of a request must be one of them for its header to count. With `[header_auth.jwt]` it may be empty (any peer with a valid token). Not the same list as `[server] trusted_proxies`. |
| `user_header` | `Remote-User` | Holds the username (`Remote-User` for Authelia, `X-Forwarded-User` or `X-Forwarded-Preferred-Username` for oauth2-proxy, …). |
| `groups_header` | none | Holds the user's groups (`Remote-Groups` for Authelia, `X-Forwarded-Groups` for oauth2-proxy). |
| `groups_separator` | `,` | Between the groups in `groups_header`. |
| `logout_url` | none | Where *Sign out* sends the browser: the proxy's sign-out (`/oauth2/sign_out`, Authelia's `/logout`, …). A warning is logged at start without it. |
| `sync_interval_secs` | `300` | How often a user's groups and role are applied again; a changed groups header applies at once. |
| `auto_create_users`, `admin_groups`, `connection_manager_groups`, `sync_role`, `sync_groups`, `create_groups`, `group_prefix` | as in [`[oidc]`](#oidc) | Applied to the groups of `groups_header` or `groups_claim`. |

`[header_auth.jwt]` takes the user from a signed JWT instead of `user_header` and `groups_header`:

| Key | Default | |
| --- | --- | --- |
| `header` | `Cf-Access-Jwt-Assertion` | Holds the token (`X-Pomerium-Jwt-Assertion` for Pomerium). |
| `jwks_url` | required | The proxy's signing keys, a JWK set (`https://<team>.cloudflareaccess.com/cdn-cgi/access/certs`). |
| `issuer` | required | The token's `iss` (`https://<team>.cloudflareaccess.com`). |
| `audience` | required | A value the token's `aud` must contain (the Access application's AUD tag). |
| `username_claim` | `email` | Claim holding the molcajete username; a dotted path reads a nested claim. |
| `groups_claim` | none | Claim holding the groups: a list, or one string split by `groups_separator` (`custom.groups` for Cloudflare Access). |

### `[recordings]`

Where and how long the sessions of connections with *Record sessions* on are kept. Turning recording on for a connection, and playing recordings back, is in [administration.md](administration.md).

```toml
[recordings]
directory = "/var/lib/molcajete/recordings"
max_age_days = 90
max_total_size = "200 GiB"
```

| Key | Default | |
| --- | --- | --- |
| `enabled` | `true` | `false` records nothing, whatever the connections say. The web UI warns about it in the connection form. |
| `directory` | `<data_dir>/recordings` | Where files are written, as `YYYYMMDD-HHMMSS_<connection>_<id>.guac` (UTC start time). |
| `max_age_days` | `0` | Delete recordings that ended more than this many days ago. `0` keeps them. |
| `max_total_size` | `0` | When all recordings together exceed this, delete the oldest. Bytes, or a string with a unit: `B`, `KB`/`KiB`, `MB`/`MiB`, `GB`/`GiB`, `TB`/`TiB` (`"500 MB"`, `"1.5 TiB"`). `0` sets no limit. |

- **Retention** runs at startup and every ten minutes. Sessions still being recorded are never deleted. With neither limit set, nothing is deleted.
- **Storage.** In Kubernetes, put the directory on a PersistentVolume; without one, recordings are lost when the pod restarts while the database still lists them. Several gateway replicas that share a database must share the directory too (ReadWriteMany). At startup a gateway completes the index entries of recordings that were still open, which assumes no other replica is recording at that moment.
- **Failures.** A session whose recording file cannot be created is refused (Guacamole status 512) rather than run unrecorded, and counted in `molcajete_gateway_recording_failures_total`. A write error during a session is logged and the rest of that session is not recorded.
- **Format.** Files are in Guacamole's recording format, whichever daemon served the session. `guacenc` (from guacamole-server built with `--enable-guacenc`; it is not in the `guacamole/guacd` image) and the stock player play them, unless the connection keeps molcajete's image and video formats.
- **guacd's own recording.** Connections with guacd's `recording-path` parameters keep working: those parameters go to stock guacd unchanged and guacd writes its own files on its host. molcajeted does not implement them.

### `[audit]`

How long the [audit log](administration.md#audit-log) of sign-ins and administrative changes is kept.

| Key | Default | |
| --- | --- | --- |
| `retention_days` | `365` | Delete entries older than this many days, at startup and every hour. `0` keeps them forever. |

The audit log is in the database, so it is backed up with it. Each entry is also a log line with the target `audit` ([observability.md](observability.md#sign-ins-and-changes)), for keeping a copy elsewhere or for longer.

### `[history]`

How long the [connection history](administration.md#connection-history) of closed sessions is kept.

| Key | Default | |
| --- | --- | --- |
| `retention_days` | `365` | Delete sessions that ended more than this many days ago, at startup and every hour. `0` keeps them forever. |

The history grows by one row per session, so a busy gateway may want a shorter period than the audit log's.

### `[api_tokens]`

[API tokens](administration.md#api-tokens) and the [one-time session links](administration.md#one-time-session-links) they make.

| Key | Default | |
| --- | --- | --- |
| `max_lifetime_days` | `365` | The longest a new token may be valid, in days. Every token has an expiry; tokens already created keep theirs when this is lowered. |
| `ticket_ttl_seconds` | `60` | How long a one-time session link can be opened. |

### `[sharing]`

[Share links and watching sessions](administration.md#sharing-a-session).

| Key | Default | |
| --- | --- | --- |
| `links` | `true` | Users may share their open sessions through links. `false` hides *Sharing* in the session menu and refuses existing links. |
| `shadowing` | `true` | Administrators may watch any open session (*Watch* in *Active sessions*). |
| `max_link_minutes` | `1440` | The longest a share link may last, in minutes; the menu offers the choices up to it. |

Links and joined sessions are kept in the gateway's memory, like the open sessions, so with several replicas a link works only on the replica serving its session.

### `[[users]]`

Administrators created at startup when no user with that username exists yet. Existing users and their passwords are left alone, so changing a password here later has no effect; use the web UI or `set-password`.

| Key | |
| --- | --- |
| `username` | required |
| `password` | required |

With no user in the database at all, the gateway creates `admin` with a random password and logs it (`created the first administrator; sign in and change this password`).

### `[[connections]]`

Connections imported at startup when no connection with that id exists yet; afterwards, edit them in the web UI. Ids must be unique in the file.

| Key | |
| --- | --- |
| `id` | required. Used in URLs, metrics labels and recording file names. |
| `name` | Shown in the connection list; defaults to `id`. |
| `protocol` | required. The daemon's protocol: `vnc`, `rdp`, `ssh` (molcajeted and guacd), `telnet`, `kubernetes` (guacd). |
| `guacd` | This connection's daemon, `{ host = "…", port = … }` (a missing host is `127.0.0.1`, a missing port `4822`); otherwise `[guacd]`. `handshake_timeout = <seconds>` (1–3600) in the same table replaces `[guacd] handshake_timeout` for this connection, for example for a remote desktop that is slow to answer; on its own it keeps `[guacd]` as the daemon. |
| `parameters` | Protocol parameters sent to the daemon in `connect`, as strings (Guacamole's parameter names: `hostname`, `port`, `password`, `security`, `resize-method`, …). Credentials are encrypted when imported, but stay readable in this file: remove them once imported, or leave them out. |
| `attributes` | molcajete's own settings, never sent to the daemon. Flags are on when the value is `"true"`: `record-sessions`, `record-keys`, `record-exclude-mouse`, `record-molcajete-formats`. |

```toml
[[connections]]
id = "windows"
name = "Windows (RDP)"
protocol = "rdp"
guacd = { host = "127.0.0.1", port = 4823 }
attributes = { record-sessions = "true" }
[connections.parameters]
hostname = "192.168.0.20"
port = "3389"
username = "user"
password = "change-me"
security = "any"
ignore-cert = "true"
resize-method = "display-update"
```

### Client settings

The web client asks `GET /api/settings` which optional features are on: `clientReports` (`--client-reports`) and `recordings` (`[recordings] enabled`). A few URL parameters on a session page change what one browser does, which helps when comparing behaviour or isolating a problem:

| Parameter | Effect |
| --- | --- |
| `?main` | Run the client on the page's main thread instead of a worker. |
| `?text` | Keep the tunnel on the Guacamole text protocol (base64). |
| `?png` | Receive lossless updates as PNG instead of zstd images. |

### molcajeted

| Flag | Environment variable | Default | |
| --- | --- | --- | --- |
| `-b`, `--bind-host ADDR` | `MOLCAJETED_BIND_HOST` | `127.0.0.1` | Listen address. The daemon image sets `0.0.0.0`. |
| `-l`, `--bind-port PORT` | `MOLCAJETED_BIND_PORT` | `4822` | |
| `--video LIST` | `MOLCAJETED_VIDEO` | `av1,h265,h264` | Codecs for busy screen areas, most preferred first among those the client can decode (`hevc` and `avc` are accepted too). `none` always sends images. |
| `--ffmpeg PATH` | `MOLCAJETED_FFMPEG` | `ffmpeg` from `PATH` | ffmpeg for the video encoders (hardware encoders when a trial encode works, otherwise libsvtav1, libx265, libx264). On macOS, H.265 and H.264 use VideoToolbox directly. |
| `--image-zstd true\|false` | `MOLCAJETED_IMAGE_ZSTD` | `true` | Send lossless updates as zstd images to clients that announce the type; `false` keeps every client on PNG. |
| `--encode-threads N` | `MOLCAJETED_ENCODE_THREADS` | `0` | Threads that encode the images of a frame side by side, shared by all sessions. `0` uses half the available cores, at most 8; `1` encodes on each session's own thread. |
| `--resume-timeout SECONDS` | `MOLCAJETED_RESUME_TIMEOUT` | `120` | How long an RDP or VNC session is kept after its tunnel dropped, for the same browser to resume it ([administration](administration.md#sessions-that-outlive-their-tunnel)). `0` ends sessions with their tunnel. A connection's `resume-timeout` parameter overrides it. |
| `--resume-timeout-ssh SECONDS` | `MOLCAJETED_RESUME_TIMEOUT_SSH` | `300` | The same for SSH sessions. |
| `--resume-max-detached N` | `MOLCAJETED_RESUME_MAX_DETACHED` | `16` | Sessions kept without a client at once; a session whose tunnel drops while this many are kept ends at once. A held session keeps its remote connection and most of the memory it had while attached, without the copy of the client's screen. On Linux a held RDP session measured 100–130 MB at 1920×1080 and 260–330 MB at 3840×2160: the framebuffer, the graphics pipeline's surface and codec state (an H.264 decoder for AVC444), and what malloc kept of the session's frames. A held VNC session measured 40 MB at 1920×1080 and 100–120 MB at 3840×2160, of which about 37 MB are live (its framebuffer); the rest is what malloc keeps. Size it to the memory left beside the sessions in use. A held RDP or VNC session costs no CPU: the server is asked to stop sending its screen. |
| `--log-format`, `--telemetry-listen`, `--profiling` | `MOLCAJETE_LOG_FORMAT`, `MOLCAJETE_TELEMETRY_LISTEN`, `MOLCAJETE_PROFILING` | | As for the gateway; see [observability.md](observability.md#options). |
| | `RUST_LOG` | `info,pprof=warn` | Log filter. |

Held sessions live in molcajeted's memory: restarting molcajeted ends them, while restarting or redeploying the gateway does not, since the resume key is derived from `[secrets]` and needs no state in the gateway (any replica with the same key resumes). Rotating the secret key makes held sessions unreachable; they end after their grace period.

At startup molcajeted logs the encoders it found (`video encoders`). After three encoder failures in a session it stops using video for that session.

**Drive folders (RDP).** A connection's shared drive (`drive-path`, see [administration](administration.md#file-transfer)) is a folder on the host molcajeted runs on, read and written as molcajeted's user. Keep the drives under one directory of their own, for example `/var/lib/molcajete/drives/<connection>`, with `create-drive-path` creating each connection's folder (the parent must exist). In a container, mount that directory as a volume, or the files are lost with the container; with several molcajeted replicas a session may land on any of them, so they need a shared volume (ReadWriteMany) or the drive's contents differ between sessions. Nothing is deleted automatically: clean up or set quotas on the directory. molcajeted serves the folder to the remote server without following symbolic links out of it and refuses symbolic links on the browser's side (on Windows, junctions as well; see [Natively on Windows](#natively-on-windows-nvenc-qsv-amf)). SFTP needs nothing on the molcajeted host; files go through it without being stored.

## Upgrading

The web client ships inside the gateway image, so deploying the gateway also upgrades the client. Browser tabs opened before keep running the old client until they are reloaded. The gateway and molcajeted can be upgraded in either order ([Mixed versions](#mixed-versions)).

### Database migrations

The gateway applies pending migrations when it starts (and when `set-password` runs), for SQLite, PostgreSQL and MySQL alike. There are no down migrations: **back up the database before upgrading if you may need to roll back**, and roll back by restoring that backup together with the older image.

| Migration | Changes |
| --- | --- |
| `20261125000000_init` | Users, sessions, connections, parameters and per-user grants. |
| `20261126000000_groups_roles_folders` | `molcajete_user.is_admin` becomes `molcajete_user.role` (administrators get `admin`, everyone else `user`) and **the `is_admin` column is dropped**. Adds groups, members, folders (`molcajete_connection_group`, `molcajete_connection.parent_id`) and grants of folders to users and of connections and folders to groups. Existing grants are kept; existing connections sit at the top level. |
| `20261126000100_recordings` | `molcajete_connection_attribute` (molcajete's own connection settings) and `molcajete_recording` (the recordings index). |
| `20261126000200_oidc` | `molcajete_user_identity` (provider `iss` and `sub` per user), `molcajete_oidc_login` (sign-ins in progress) and `molcajete_session.id_token`. |
| `20261127000000_audit_log` | `molcajete_audit_log` (the audit log). It starts empty: changes made before the upgrade are only in old process logs. |
| `20261127000200_connection_history` | `molcajete_connection_history` (closed sessions). It starts empty: sessions before the upgrade are only in old process logs (`tunnel closed`). |
| `20261127000300_api_tokens` | `molcajete_api_token` (API tokens, stored as SHA-256) and `molcajete_session_ticket` (unused one-time session links). Both start empty; nothing existing changes. |

- A gateway that predates `20261126000000_groups_roles_folders` cannot start on a migrated database, because the column it reads is gone. Do not run old and new gateways against one database: stop the old one first (the Kubernetes template's `Recreate` strategy does this).
- The JSON API keeps `isAdmin` on users, derived from the role, and accepts it in user requests, so scripts that used it keep working.
- `[[users]]` from the configuration file and `set-password` still create administrators.

### Encrypted credentials

Gateways from this change on keep [connection credentials](administration.md#stored-credentials) encrypted. The schema does not change; the data does:

- **Before upgrading, configure the [secret key](#secrets)** wherever `<data_dir>` is not on persistent storage (PostgreSQL or MySQL without a data volume, Kubernetes): otherwise the gateway generates a key that is lost with the pod, or fails to start when `<data_dir>` is read-only. Back the key up.
- **On every start the gateway encrypts credentials still stored in plain text**, in one transaction, and logs `encrypted stored connection credentials that were in plain text count=<n>`. The first start after the upgrade encrypts all existing ones; later starts find none, unless a newer gateway adds a parameter name to the list of credentials.
- **Rolling back needs the database backup taken before the upgrade.** An older gateway would send the encrypted values to remote servers as passwords. Restoring the backup also undoes connection changes made since.
- The connection API no longer returns credentials ([JSON API](administration.md#json-api)). Scripts that read a connection and write it back keep its credentials, since a credential left out of a `PUT` is kept.

### Configuration files

The configuration is strict in both directions: a newer gateway rejects keys it does not know, and an older one rejects sections it does not know (`[oidc]`, `[recordings]`, `[audit]`, `[secrets]`, `[history]`, `[api_tokens]`, `[sharing]`). When rolling back, roll back the configuration file too. No released key has been renamed or removed so far, and new sections and keys are optional with defaults that keep the previous behaviour, with one exception: since `[server] trusted_proxies` was added, `X-Real-IP` and `X-Forwarded-For` are read only from the proxies it lists. A gateway behind a proxy needs it set, or every client has the proxy's address in logs, in the audit log and for [failed sign-in limits](administration.md#repeated-failed-sign-ins).

## Mixed versions

Old and new versions of the web client, the gateway and molcajeted work together: each extension is announced or negotiated per session and falls back to stock Guacamole behaviour, and the gateway relays instructions and arguments it does not know. Stock guacd and stock Guacamole clients see no difference.

| Feature | Needs | With an older or stock component | Check, or turn off |
| --- | --- | --- | --- |
| Binary tunnel: image, video and audio data as raw bytes, about 25% fewer bytes | Negotiated per leg: client and gateway (WebSocket subprotocol), gateway and molcajeted (handshake) | Gateway and client new, daemon older or stock guacd: binary to the browser, the gateway decodes the daemon's base64 (`framing="transcoded"`). Gateway older, or molcajeted alone upgraded: text, as before. All three new: `framing="binary"`. | `framing` in the gateway's `tunnel established`; `binary=true` in molcajeted's `connection established`. `[server] binary_tunnel = false` for every tunnel, `?text` for one session. With `transcoded`, `molcajete_gateway_relayed_bytes_total{direction="to_browser"}` counts what the gateway read, and the browser receives about a quarter less. |
| zstd images: a lossless image type the client decodes in wasm, instead of PNG | Web client and molcajeted; the client announces `image/x-molcajete-zstd-v1` in the handshake. Any gateway relays it, over either tunnel. | Daemon older or stock guacd: PNG (it ignores the unknown mimetype). Client older, stock guacamole-common-js or the stock web application: PNG (it does not announce the type). Photographs, images with transparency and the cursor are PNG in every case. | `image` in molcajeted's `connection established`; `molcajeted_image_*{format="zstd"}`. `--image-zstd false` for a daemon, `?png` for one session. |
| Remote display size and scale (RDP): resize the desktop with the window, choose the DPI | Web client, gateway (passes the browser's `param.dpi` and `param.resize-method`) and molcajeted (applies them during the session) | Stock guacd: choices apply at the next connection, and the menu rows stay enabled for servers without Display Control. Gateway older: it ignores `param.*`, so a remembered choice applies only once changed in a session. Client older with new molcajeted: the desktop resizes only with `resize-method=display-update`. Existing RDP connections without `resize-method` do not follow the window until it is turned on in the connection form or the session menu. | molcajeted logs `Display Control availability`, `client changed the resize method` and `client changed the DPI`; the gateway logs the browser's overrides in `opening tunnel`. |
| Terminals on touch devices: key bar, scrolling and selecting by touch, text size during the session | Web client for the key bar and the gestures; molcajeted (SSH) or guacd for a text size that changes during the session; gateway for the remembered size (`param.font-size`) | molcajeted older: the key bar and the gestures work, a new text size applies at the next connection, and a terminal that only got shorter may show its old size, scaled, until the next output. Gateway older: it ignores `param.font-size`, so the size is sent again only when changed in a session. Stock guacd: its terminals take `font-size` as `argv` too. | `param.font-size` in the tunnel URL. *Show terminal keys* in the session menu hides the bar in one browser. |
| Desktop key bar and held Cmd/Shift modifiers | Web client (`molcajete-client` for `shift` and `meta` in `hold_modifier`, web UI for `SessionKeyBar` and the menu toggle); gateway for saving `desktop-key-bar` as the connection default | Gateway older: it refuses the `desktop-key-bar` attribute when a connection is saved, while the session menu's *Show key bar* toggle still opens the bar per session. Client wasm older than web UI: `Cmd` and `Shift` buttons in the desktop key bar have no effect until the rebuilt wasm bundle is served. | `desktopKeyBar` in `/api/connections` and `/api/tickets/{ticket}`; *Show key bar* in the session menu. |
| Full-screen video: stream the whole screen as one video, switched in the session menu | Web client and molcajeted (the `video-mode` instruction and `argv`); any gateway relays them | Stock guacd, or an older molcajeted: no switch in the menu. Client older: the instruction is ignored, busy areas only. | `client changed the video mode` and `video mode started` with `mode=full-screen` in molcajeted's log; `mode` on `molcajeted_video_streams_total`. |
| Frame pacing by apply time: the frame interval follows how long the client takes to apply a frame, not the whole round trip | Web client and molcajeted (an extra `sync` argument each way); any gateway relays it | Daemon older or stock guacd: neither side asks, and pacing is as before. Client older or stock: it ignores the extra argument and molcajeted paces by the smoothed round trip. | `molcajeted_client_apply_seconds` stays empty for clients that do not report. `molcajeted_unacked_frames` stays within the window (3 frames for RDP and VNC, 2 for SSH). |
| Pointer size on dense screens: the remote pointer at one image pixel per pixel of the display | Web client (the resolution of the CSS cursor) and molcajeted (its own pointers, enlarged for the client's DPI: a terminal's I-beam, arrow and hand, the default arrow of RDP) | Client older: the pointer is as many times too large as the screen has device pixels per CSS pixel, as before; with new molcajeted its own pointers are larger again. Daemon older or stock guacd with a new client: pointers sent by the remote desktop have the right size, and the daemon's own are smaller than drawn on a dense screen (half at two device pixels per CSS pixel). | The canvas's `cursor` style is `image-set(… 2x)` on such a screen. |
| Terminal copy, paste and links | Shortcuts and toasts in the web client; links and clearing the selection on click in molcajeted (SSH) | Stock guacd (SSH, telnet, Kubernetes): shortcuts and toasts but no links, and after a click clears the selection the copy shortcut still copies the previous one. Client older with new molcajeted: links are underlined but cannot be opened. | |
| Session recordings | Gateway only (it records and indexes; the player ships with it) | Any daemon, stock guacd included. Recorded sessions offer the daemon only stock formats, so molcajeted sends PNG and JPEG instead of zstd images and video, unless the connection has `record-molcajete-formats`; those recordings play only in molcajete's player. | `record` in the gateway's `opening tunnel`; `recording the session` and `recording complete` in its log. `[recordings] enabled = false` for every connection. |
| Sharing a session and watching it (share links, shadowing) | Gateway (links, joining with `select,<connection id>`) and web UI (the menu, `#/join/`, *Watch*); the daemon must support joining | Stock guacd: works; it enforces `read-only` itself, but keeps joined users after the owner leaves, so the gateway disconnects them. molcajeted before joining was added refuses with `RESOURCE_NOT_FOUND` (*This session is not available*). Web UI older: no Sharing section or Watch button, though the API works. Gateway older: no links; the `join`/`shadow` tunnel parameters are ignored. | `joined a session` in the gateway's log and `user joined` in molcajeted's; `molcajeted_joined_users_active`. `[sharing] links = false`, `shadowing = false`. |
| SSH jump hosts: reach the server through bastions | molcajeted only (the `jump-hosts` and `jump-host-*` parameters); the form section is in the web UI, and any gateway passes the parameters and the `required` prompts through | Stock guacd and older molcajeted do not ask for these parameters, so they are never sent; the daemon connects to the server directly, which usually fails because only the bastion can reach it. Web UI older: the parameters can still be set under *Advanced*. | `connected through jump hosts` in molcajeted's log; remove `jump-hosts` from the connection to connect directly. |
| IronRDP's web client for RDP sessions | All three: the web UI (the client and the form), the gateway (one-time credentials, the `ironrdp` tunnel) and molcajeted (`select,rdp-relay`) | Stock guacd or an older molcajeted: the session fails with *The gateway refused the session* and the gateway logs `RDP relay handshake failed`; switch the connection back to molcajete's client. Gateway older: it refuses the attributes `ironrdp-default` and `ironrdp-switch` when a connection is saved, and the UI opens every session with molcajete's client. Web UI older: sessions open with molcajete's client. | `client="ironrdp"` in the gateway's `opening tunnel`, `framing="rdp"` in `tunnel established`; `RDP relay negotiated` in molcajeted's log. |
| File transfer: SFTP (SSH) and a shared drive (RDP) | molcajeted for the transfers; the web client for the file panel and drag and drop; any gateway relays them, and a new one leaves them out of recordings | Stock guacd serves the same parameters, but does not say whether a direction is blocked or why a request failed (molcajete's `filesystem` flags and `get-error`), so the panel offers both directions and a refused download stays unanswered; it shows no sizes; `max-file-size` is ignored. Older molcajeted refuses file streams. Client older: no file panel. Gateway older: its recordings include the files downloaded during a session. | `file transfer available`, `upload finished` and `download started` in molcajeted's log. |

- molcajeted serves the stock Guacamole web application and guacamole-common-js as well; those clients use none of the extensions above.
- molcajeted implements VNC, RDP and SSH. Connections with other protocols, or with parameters only guacd implements (such as `recording-path`), need stock guacd.
