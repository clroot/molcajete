# Documentation

molcajete is a Rust implementation of Apache Guacamole with a WebGL2/WebCodecs browser client compiled to WebAssembly. The documentation is split by audience and topic.

## Reading guide

| Audience | Start with | Then read |
| --- | --- | --- |
| **First-time users & evaluators** | [Getting Started](getting-started.md) | [README](../README.md) |
| **Administrators** | [Administration](administration.md) | [Authentication](authentication.md), [Configuration Reference](configuration.md) |
| **Operators & SREs** | [Deployment](deployment.md) | [Configuration Reference](configuration.md), [Observability](observability.md) |
| **Integrators** | [API & Embedding](api-and-embedding.md) | [Authentication](authentication.md), [Protocol Extensions](protocol.md) |
| **Contributors** | [Development](development.md) | [Architecture](architecture.md), [Protocol Extensions](protocol.md) |

## Documents

- **[Getting Started](getting-started.md)**: local setup from source, Docker test targets (`guacd`, VNC, SSH, RDP, jump hosts, Keycloak, OpenLDAP, Samba AD), and an end-user guide to sessions (menu, shortcuts, touch key bars, Korean IME, file transfer, resuming after reload, and diagnostic URL flags).
- **[Authentication](authentication.md)**: local users and Argon2id passwords, failed sign-in throttling (`memory` and `database` stores), TOTP two-step sign-in and recovery codes, WebAuthn passkeys and security keys, OpenID Connect SSO, LDAP and Active Directory sign-in, authenticating reverse proxies (`[header_auth]` and signed JWTs), and CLI access recovery.
- **[Administration](administration.md)**: roles, user groups, folders and grants, connections (VNC, RDP, SSH, Telnet, Kubernetes), stored credentials, SSH jump hosts, file transfer (SFTP and RDP shared drive), IronRDP's web client, automatic and on-demand session recordings, active sessions, connection history, session sharing and shadowing, and the audit log.
- **[Configuration Reference](configuration.md)**: every CLI flag, subcommand, environment variable, TOML key and validation rule for `molcajete-gateway` and `molcajeted`, connection attributes, daemon protocol parameters, secret parameter matching, and browser session query flags.
- **[API & Embedding](api-and-embedding.md)**: API tokens, one-time session links (`#/ticket/<ticket>`), embedding in an `<iframe>` or via `MolcajeteSession` and `RecordingPlayer`, the complete gateway JSON API reference, and the `/websocket-tunnel` contract.
- **[Deployment](deployment.md)**: building container images, Docker Compose, Kubernetes, running `molcajeted` natively on macOS (VideoToolbox) and Windows (NVENC/QSV/AMF), reverse proxy requirements, secret key management and rotation, database migrations and upgrades, and mixed-version compatibility with stock Guacamole.
- **[Observability](observability.md)**: structured JSON logs, Prometheus metrics for `molcajeted`, `molcajete-gateway`, and browser client reports, continuous CPU profiling (`pprof`/Pyroscope), PromQL/LogQL bottleneck queries, Grafana Alloy scraping, and the Grafana dashboard.
- **[Protocol Extensions](protocol.md)**: how molcajete extends the Apache Guacamole protocol (binary record framing, video framing, `zimage` zstd images, MS-RDPEGFX H.264 passthrough, `apply-us` pacing, `refresh`, session resume, `rdp-relay`, and extended instructions) with fallback to stock peers.
- **[External Protocol Plugins](plugins.md)**: out-of-process protocol plugin specification (`apiVersion: 1`), configuration (`[[plugins]]`), manifest schema, internal session/action APIs, isolated reverse proxy, and iframe `postMessage` bridge.
- **[Architecture](architecture.md)**: component-by-component internals of `molcajete-client`, `molcajete-gateway`, and `molcajeted`, benchmarks against stock Guacamole, open issues, and the roadmap.
- **[Development](development.md)**: toolchain prerequisites, building the WebAssembly client and React UI, running checks, Rust unit/integration tests, headless Chromium browser tests, benchmarks, and libFuzzer targets.
