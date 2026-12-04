//! External out-of-process protocol plugins.
//!
//! Plugins run as separate HTTP/WebSocket processes (for example, GPL-licensed
//! clients such as Sunshine/Moonlight) and integrate into a single
//! `molcajete-gateway` and Web UI without linking or bundling their code into
//! `molcajete`.
//!
//! Each configured plugin serves:
//! - `GET /manifest.json` — supported protocols, localized fields, secrets, and
//!   setup actions;
//! - `POST /internal/sessions` / `DELETE /internal/sessions/{id}` — session
//!   lifecycle with decrypted connection parameters;
//! - `POST /internal/actions/{action_id}` — connection setup actions (such as
//!   PIN pairing);
//! - Web client assets and WebSocket endpoints proxied under
//!   `/plugins/{plugin_id}/*` with gateway cookies stripped and `/internal/*`
//!   blocked.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Json;
use axum::body::{Body, Bytes};
use axum::extract::ws::{Message as AxumWsMessage, WebSocket, WebSocketUpgrade};
use axum::extract::{FromRequestParts as _, Path, RawQuery, Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use futures_util::{SinkExt as _, StreamExt as _};
use metrics::{counter, gauge, histogram};
use molcajete_protocol::Status;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::watch;
use tokio_tungstenite::tungstenite::Message as TungWsMessage;
use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
use tracing::{debug, info, warn};
use uuid::Uuid;

use crate::AppState;
use crate::api::{self, ApiError};
use crate::auth::{self, ClientAddress, CurrentUser, Peer};
use crate::config::{self, PluginConfig};
use crate::db::{ConnectionRecord, DbError, User};
use crate::guacd::ClientInfo;
use crate::recording;
use crate::sessions::{self, SessionStart};
use crate::tickets;

/// Supported manifest schema version.
pub const API_VERSION: u32 = 1;

/// Scoped cookie granting access to `/plugins/<id>/*` for active sessions
/// (notably one-time ticket sessions without a gateway login).
pub const PLUGIN_ACCESS_COOKIE: &str = "molcajete_plugin_access";

/// Header accepted on session heartbeat/delete and plugin proxy requests as an
/// alternative to the gateway session or plugin access cookie.
pub const PLUGIN_SESSION_HEADER: &str = "x-molcajete-plugin-session";

const HEARTBEAT_INTERVAL_MS: u64 = 15_000;
const HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(45);
const MANIFEST_TTL: Duration = Duration::from_secs(60);
const OFFLINE_RETRY_COOLDOWN: Duration = Duration::from_secs(5);
const MAX_PROXY_REQUEST_BYTES: usize = 16 * 1024 * 1024;
const INTERNAL_DELETE_TIMEOUT: Duration = Duration::from_secs(5);

const ALLOWED_IFRAME_PERMISSIONS: &[&str] = &[
    "fullscreen",
    "pointer-lock",
    "gamepad",
    "autoplay",
    "clipboard-read",
    "clipboard-write",
    "microphone",
    "hid",
    "usb",
];

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginManifest {
    pub api_version: u32,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub protocols: Vec<PluginProtocol>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginProtocol {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    #[serde(default)]
    pub fields: Vec<PluginField>,
    #[serde(default)]
    pub secret_parameters: Vec<String>,
    #[serde(default)]
    pub capabilities: PluginCapabilities,
    #[serde(default)]
    pub setup_actions: Vec<PluginSetupAction>,
    pub client: PluginClientConfig,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginCapabilities {
    #[serde(default)]
    pub recording: bool,
    #[serde(default)]
    pub sharing: bool,
    #[serde(default = "default_true")]
    pub tickets: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginClientConfig {
    pub entry_path: String,
    #[serde(default)]
    pub iframe_allow: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginSetupAction {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub descriptions: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginField {
    pub name: String,
    pub label: String,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    pub kind: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub descriptions: BTreeMap<String, String>,
    #[serde(default)]
    pub placeholder: Option<String>,
    #[serde(default)]
    pub is_required: bool,
    #[serde(default)]
    pub is_secret: bool,
    #[serde(default)]
    pub options: Vec<PluginFieldOption>,
    #[serde(default)]
    pub on_value: Option<String>,
    #[serde(default)]
    pub default_value: Option<String>,
    #[serde(default)]
    pub section: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginFieldOption {
    pub value: String,
    pub label: String,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
}

/// What `GET /api/protocols` returns for each plugin-provided protocol.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiPluginProtocol {
    pub plugin_id: String,
    pub plugin_name: String,
    pub status: &'static str,
    #[serde(flatten)]
    pub protocol: PluginProtocol,
}

#[derive(Debug, Clone)]
enum ManifestState {
    Unloaded,
    Online {
        manifest: PluginManifest,
        fetched_at: Instant,
    },
    Offline {
        last_attempt: Instant,
    },
}

#[derive(Clone)]
struct RegisteredPlugin {
    id: String,
    base_url: String,
    shared_secret: Option<String>,
    timeout: Duration,
    state: Arc<Mutex<ManifestState>>,
}

impl RegisteredPlugin {
    fn online_manifest(&self) -> Option<PluginManifest> {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        match &*state {
            ManifestState::Online { manifest, .. } => Some(manifest.clone()),
            _ => None,
        }
    }

    fn needs_refresh(&self) -> bool {
        let now = Instant::now();
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        match &*state {
            ManifestState::Unloaded => true,
            ManifestState::Online { fetched_at, .. } => {
                now.duration_since(*fetched_at) >= MANIFEST_TTL
            }
            ManifestState::Offline { last_attempt, .. } => {
                now.duration_since(*last_attempt) >= OFFLINE_RETRY_COOLDOWN
            }
        }
    }
}

#[derive(Clone)]
struct ActiveSessionHandle {
    plugin_id: String,
    protocol: String,
    user_id: String,
    access_token: String,
    heartbeat_tx: watch::Sender<u64>,
    close_tx: watch::Sender<bool>,
}

/// Manages configured external protocol plugins, their manifests, and active
/// plugin sessions.
pub struct PluginRegistry {
    plugins: Vec<RegisteredPlugin>,
    by_id: HashMap<String, usize>,
    api_http: reqwest::Client,
    proxy_http: reqwest::Client,
    sessions: Mutex<HashMap<Uuid, ActiveSessionHandle>>,
    refresh_lock: tokio::sync::Mutex<()>,
}

impl Default for PluginRegistry {
    fn default() -> Self {
        Self::new(&[]).expect("empty plugin config always loads")
    }
}

impl PluginRegistry {
    fn new(configs: &[PluginConfig]) -> anyhow::Result<Self> {
        let _ = rustls::crypto::ring::default_provider().install_default();

        let api_http = reqwest::Client::builder()
            .build()
            .map_err(|err| anyhow::anyhow!("creating plugin API HTTP client: {err}"))?;
        let proxy_http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|err| anyhow::anyhow!("creating plugin proxy HTTP client: {err}"))?;

        let mut plugins = Vec::with_capacity(configs.len());
        let mut by_id = HashMap::with_capacity(configs.len());
        for cfg in configs {
            cfg.validate()?;
            let shared_secret = cfg.resolve_secret()?;
            let idx = plugins.len();
            by_id.insert(cfg.id.clone(), idx);
            plugins.push(RegisteredPlugin {
                id: cfg.id.clone(),
                base_url: cfg.normalized_url(),
                shared_secret,
                timeout: Duration::from_secs(cfg.timeout_secs),
                state: Arc::new(Mutex::new(ManifestState::Unloaded)),
            });
            gauge!("molcajete_gateway_plugin_ws_active", "plugin" => cfg.id.clone()).increment(0.0);
        }

        Ok(Self {
            plugins,
            by_id,
            api_http,
            proxy_http,
            sessions: Mutex::new(HashMap::new()),
            refresh_lock: tokio::sync::Mutex::new(()),
        })
    }

    /// Builds a registry from configuration without contacting plugins yet.
    pub fn load(configs: &[PluginConfig]) -> anyhow::Result<Arc<Self>> {
        Ok(Arc::new(Self::new(configs)?))
    }

    pub fn is_empty(&self) -> bool {
        self.plugins.is_empty()
    }

    fn plugin(&self, id: &str) -> Option<&RegisteredPlugin> {
        self.by_id.get(id).map(|idx| &self.plugins[*idx])
    }

    /// Fetches manifests for every configured plugin on startup. Failures leave
    /// a plugin marked offline without failing gateway startup.
    pub async fn refresh_all(&self) {
        if self.plugins.is_empty() {
            return;
        }
        let _guard = self.refresh_lock.lock().await;
        for plugin in &self.plugins {
            self.fetch_manifest(plugin).await;
        }
    }

    /// Refreshes any plugin whose manifest is unloaded, stale, or past the
    /// offline retry cooldown.
    pub async fn ensure_all_fresh(&self) {
        if self.plugins.is_empty() {
            return;
        }
        if !self.plugins.iter().any(RegisteredPlugin::needs_refresh) {
            return;
        }
        let _guard = self.refresh_lock.lock().await;
        for plugin in &self.plugins {
            if plugin.needs_refresh() {
                self.fetch_manifest(plugin).await;
            }
        }
    }

    async fn ensure_plugin_fresh(&self, plugin_id: &str) {
        let Some(plugin) = self.plugin(plugin_id) else {
            return;
        };
        if !plugin.needs_refresh() {
            return;
        }
        let _guard = self.refresh_lock.lock().await;
        if plugin.needs_refresh() {
            self.fetch_manifest(plugin).await;
        }
    }

    async fn fetch_manifest(&self, plugin: &RegisteredPlugin) {
        let url = format!("{}/manifest.json", plugin.base_url);
        let mut req = self.api_http.get(&url).timeout(plugin.timeout);
        if let Some(secret) = &plugin.shared_secret {
            req = req.bearer_auth(secret);
        }
        let result = async {
            let response = req.send().await?;
            let response = response.error_for_status()?;
            let manifest: PluginManifest = response.json().await?;
            validate_manifest(&plugin.id, manifest)
        }
        .await;

        let now = Instant::now();
        match result {
            Ok(manifest) => {
                let count = manifest.protocols.len();
                let name = manifest.name.clone();
                for proto in &manifest.protocols {
                    gauge!(
                        "molcajete_gateway_plugin_sessions_active",
                        "plugin" => plugin.id.clone(),
                        "protocol" => proto.id.clone(),
                    )
                    .increment(0.0);
                }
                *plugin.state.lock().unwrap_or_else(|e| e.into_inner()) = ManifestState::Online {
                    manifest,
                    fetched_at: now,
                };
                info!(plugin = %plugin.id, name = %name, protocols = count, "plugin manifest loaded");
            }
            Err(err) => {
                let message = format!("{err:#}");
                warn!(plugin = %plugin.id, url = %url, error = %message, "plugin manifest unavailable");
                *plugin.state.lock().unwrap_or_else(|e| e.into_inner()) =
                    ManifestState::Offline { last_attempt: now };
            }
        }
    }

    /// Lists all active plugin protocols, deduplicating protocol IDs across
    /// plugins (first configured plugin wins).
    pub fn list_protocols(&self) -> Vec<ApiPluginProtocol> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for plugin in &self.plugins {
            let Some(manifest) = plugin.online_manifest() else {
                continue;
            };
            for protocol in manifest.protocols {
                if !seen.insert(protocol.id.clone()) {
                    continue;
                }
                out.push(ApiPluginProtocol {
                    plugin_id: plugin.id.clone(),
                    plugin_name: manifest.name.clone(),
                    status: "online",
                    protocol,
                });
            }
        }
        out
    }

    /// Resolves `protocol` to its owning plugin and manifest definition.
    fn resolve_protocol(&self, protocol: &str) -> Option<(RegisteredPlugin, PluginProtocol)> {
        let mut seen = HashSet::new();
        for plugin in &self.plugins {
            let Some(manifest) = plugin.online_manifest() else {
                continue;
            };
            for candidate in manifest.protocols {
                if !seen.insert(candidate.id.clone()) {
                    continue;
                }
                if candidate.id == protocol {
                    return Some((plugin.clone(), candidate));
                }
            }
        }
        None
    }

    pub fn protocol_capabilities(&self, protocol: &str) -> Option<PluginCapabilities> {
        self.resolve_protocol(protocol)
            .map(|(_, proto)| proto.capabilities)
    }

    pub fn has_protocol(&self, protocol: &str) -> bool {
        self.resolve_protocol(protocol).is_some()
    }

    pub fn plugin_id_for_protocol(&self, protocol: &str) -> Option<String> {
        self.resolve_protocol(protocol).map(|(plugin, _)| plugin.id)
    }

    /// All parameter names that must be encrypted at rest and redacted in the
    /// audit log for `protocol`.
    pub fn secret_parameters_for(&self, protocol: &str) -> BTreeSet<String> {
        let Some((_, proto)) = self.resolve_protocol(protocol) else {
            return BTreeSet::new();
        };
        let mut secrets: BTreeSet<String> = proto.secret_parameters.into_iter().collect();
        for field in proto.fields {
            if field.is_secret || field.kind == "password" {
                secrets.insert(field.name);
            }
        }
        secrets
    }

    fn has_active_token(&self, plugin_id: &str, token: &str) -> bool {
        let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        sessions
            .values()
            .any(|s| s.plugin_id == plugin_id && constant_time_eq(&s.access_token, token))
    }

    fn internal_post(&self, plugin: &RegisteredPlugin, path: &str) -> reqwest::RequestBuilder {
        let url = format!("{}{path}", plugin.base_url);
        let mut req = self.api_http.post(url).timeout(plugin.timeout);
        if let Some(secret) = &plugin.shared_secret {
            req = req.bearer_auth(secret);
        }
        req
    }

    fn internal_delete(&self, plugin: &RegisteredPlugin, path: &str) -> reqwest::RequestBuilder {
        let url = format!("{}{path}", plugin.base_url);
        let mut req = self.api_http.delete(url).timeout(INTERNAL_DELETE_TIMEOUT);
        if let Some(secret) = &plugin.shared_secret {
            req = req.bearer_auth(secret);
        }
        req
    }
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.bytes()
        .zip(b.bytes())
        .fold(0u8, |acc, (x, y)| acc | (x ^ y))
        == 0
}

fn validate_manifest(
    expected_id: &str,
    mut manifest: PluginManifest,
) -> anyhow::Result<PluginManifest> {
    if manifest.api_version != API_VERSION {
        anyhow::bail!(
            "unsupported plugin manifest apiVersion {} (expected {API_VERSION})",
            manifest.api_version
        );
    }
    if manifest.id != expected_id {
        anyhow::bail!(
            "manifest id {:?} does not match configured plugin id {:?}",
            manifest.id,
            expected_id
        );
    }
    let mut valid_protocols = Vec::with_capacity(manifest.protocols.len());
    for mut protocol in manifest.protocols {
        protocol.id = protocol.id.trim().to_ascii_lowercase();
        if !config::is_valid_plugin_id(&protocol.id) {
            warn!(plugin = %expected_id, protocol = %protocol.id, "ignoring plugin protocol with invalid id");
            continue;
        }
        if api::PROTOCOLS.contains(&protocol.id.as_str()) {
            warn!(plugin = %expected_id, protocol = %protocol.id, "ignoring plugin protocol colliding with built-in protocol");
            continue;
        }
        if !is_safe_plugin_path(&protocol.client.entry_path) {
            warn!(plugin = %expected_id, protocol = %protocol.id, entry = %protocol.client.entry_path, "ignoring plugin protocol with unsafe client.entryPath");
            continue;
        }
        protocol.client.iframe_allow.retain(|perm| {
            ALLOWED_IFRAME_PERMISSIONS.contains(&perm.trim().to_ascii_lowercase().as_str())
        });
        protocol.client.iframe_allow = protocol
            .client
            .iframe_allow
            .into_iter()
            .map(|p| p.trim().to_ascii_lowercase())
            .collect();
        protocol.fields.retain(|f| {
            matches!(
                f.kind.as_str(),
                "text" | "password" | "number" | "multiline" | "switch" | "select"
            )
        });
        protocol
            .setup_actions
            .retain(|a| config::is_valid_plugin_id(&a.id));
        valid_protocols.push(protocol);
    }
    manifest.protocols = valid_protocols;
    Ok(manifest)
}

/// Validates that a plugin-relative path stays inside `/plugins/{id}` and
/// never touches `/internal` or uses traversal / protocol-relative URLs.
fn is_safe_plugin_path(raw: &str) -> bool {
    if !raw.starts_with('/') || raw.starts_with("//") {
        return false;
    }
    let path_only = raw.split(['?', '#']).next().unwrap_or("");
    if path_only.contains('\\') || path_only.contains('\0') {
        return false;
    }
    let mut segments = path_only.split('/').filter(|s| !s.is_empty());
    let Some(first) = segments.next() else {
        return true;
    };
    if first.eq_ignore_ascii_case("internal") {
        return false;
    }
    for seg in std::iter::once(first).chain(segments) {
        if seg == "." || seg == ".." {
            return false;
        }
    }
    true
}

// ---------------------------------------------------------------------------
// API handlers

/// `GET /api/protocols` — returns all online plugin-provided protocols.
pub async fn list_protocols(
    State(state): State<Arc<AppState>>,
    CurrentUser(_): CurrentUser,
) -> Json<Vec<ApiPluginProtocol>> {
    state.plugins.ensure_all_fresh().await;
    Json(state.plugins.list_protocols())
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct InternalSessionRequest<'a> {
    session_id: String,
    user: InternalUser<'a>,
    connection: InternalConnection<'a>,
    restrictions: InternalRestrictions,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct InternalUser<'a> {
    id: &'a str,
    username: &'a str,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct InternalConnection<'a> {
    id: &'a str,
    name: &'a str,
    protocol: &'a str,
    parameters: &'a BTreeMap<String, String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct InternalRestrictions {
    read_only: bool,
    disable_copy: bool,
    disable_paste: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct InternalSessionResponse {
    token: String,
    #[serde(default)]
    client_path: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginSessionCreated {
    session_id: String,
    plugin_id: String,
    iframe_url: String,
    iframe_allow: Vec<String>,
    session_token: String,
    heartbeat_interval_ms: u64,
}

/// `POST /api/connections/{id}/plugin-session`
pub async fn create_session(
    State(state): State<Arc<AppState>>,
    CurrentUser(user): CurrentUser,
    address: ClientAddress,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let connection = state.db.connection_for_user(&id, &user).await?;
    start_plugin_session(&state, &user, &connection, None, &address.0, &headers).await
}

/// `POST /api/tickets/{ticket}/plugin-session`
pub async fn create_ticket_session(
    State(state): State<Arc<AppState>>,
    address: ClientAddress,
    headers: HeaderMap,
    Path(ticket): Path<String>,
) -> Result<Response, ApiError> {
    let redeemed = tickets::redeem(&state, &ticket, &address.0).await?;
    start_plugin_session(
        &state,
        &redeemed.user,
        &redeemed.connection,
        Some(redeemed.parameters),
        &address.0,
        &headers,
    )
    .await
}

async fn start_plugin_session(
    state: &Arc<AppState>,
    user: &User,
    connection: &ConnectionRecord,
    overrides: Option<BTreeMap<String, String>>,
    peer_address: &str,
    headers: &HeaderMap,
) -> Result<Response, ApiError> {
    let is_ticket = overrides.is_some();
    state.plugins.ensure_all_fresh().await;
    let Some((plugin, proto)) = state.plugins.resolve_protocol(&connection.protocol) else {
        if api::PROTOCOLS.contains(&connection.protocol.as_str()) {
            return Err(ApiError::bad_request(
                "This connection does not use an external plugin.",
            ));
        }
        return Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "The plugin providing this protocol is currently unavailable.",
        ));
    };
    if is_ticket && !proto.capabilities.tickets {
        return Err(ApiError::bad_request(
            "One-time session links are not supported by this plugin.",
        ));
    }
    if !proto.capabilities.recording
        && recording::wanted(&state.runtime().config.recordings, connection)
    {
        return Err(ApiError::bad_request(
            "Recorded connections cannot use this plugin.",
        ));
    }

    let mut parameters = connection.parameters.clone();
    parameters.extend(state.db.connection_secrets(&connection.id).await?);
    if let Some(overrides) = overrides {
        parameters.extend(overrides);
    }

    let flag = |name: &str| parameters.get(name).is_some_and(|v| v == "true");
    let restrictions = InternalRestrictions {
        read_only: flag("read-only"),
        disable_copy: flag("disable-copy"),
        disable_paste: flag("disable-paste"),
    };

    let session_id = Uuid::now_v7();
    let payload = InternalSessionRequest {
        session_id: session_id.to_string(),
        user: InternalUser {
            id: &user.id,
            username: &user.username,
        },
        connection: InternalConnection {
            id: &connection.id,
            name: &connection.name,
            protocol: &connection.protocol,
            parameters: &parameters,
        },
        restrictions,
    };

    let create_started = Instant::now();
    let upstream = state
        .plugins
        .internal_post(&plugin, "/internal/sessions")
        .json(&payload)
        .send()
        .await
        .map_err(|err| {
            histogram!(
                "molcajete_gateway_plugin_session_create_seconds",
                "plugin" => plugin.id.clone(),
                "protocol" => connection.protocol.clone(),
                "outcome" => "error",
            )
            .record(create_started.elapsed().as_secs_f64());
            warn!(plugin = %plugin.id, error = %err, "failed to create plugin session");
            ApiError::new(
                StatusCode::BAD_GATEWAY,
                "Could not reach the protocol plugin.",
            )
        })?;
    if !upstream.status().is_success() {
        histogram!(
            "molcajete_gateway_plugin_session_create_seconds",
            "plugin" => plugin.id.clone(),
            "protocol" => connection.protocol.clone(),
            "outcome" => "error",
        )
        .record(create_started.elapsed().as_secs_f64());
        let status = upstream.status();
        let text = upstream.text().await.unwrap_or_default();
        warn!(plugin = %plugin.id, status = %status, body = %text, "plugin rejected session creation");
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            "The protocol plugin could not start the session.",
        ));
    }
    let created: InternalSessionResponse = upstream.json().await.map_err(|err| {
        histogram!(
            "molcajete_gateway_plugin_session_create_seconds",
            "plugin" => plugin.id.clone(),
            "protocol" => connection.protocol.clone(),
            "outcome" => "error",
        )
        .record(create_started.elapsed().as_secs_f64());
        warn!(plugin = %plugin.id, error = %err, "invalid plugin session response");
        ApiError::new(
            StatusCode::BAD_GATEWAY,
            "The protocol plugin returned an invalid session response.",
        )
    })?;
    histogram!(
        "molcajete_gateway_plugin_session_create_seconds",
        "plugin" => plugin.id.clone(),
        "protocol" => connection.protocol.clone(),
        "outcome" => "ok",
    )
    .record(create_started.elapsed().as_secs_f64());

    let client_path = match created.client_path {
        Some(path) => {
            if !is_safe_plugin_path(&path) {
                return Err(ApiError::new(
                    StatusCode::BAD_GATEWAY,
                    "The protocol plugin returned an unsafe client path.",
                ));
            }
            path
        }
        None => {
            let encoded_token: String =
                form_urlencoded::byte_serialize(created.token.as_bytes()).collect();
            let separator = if proto.client.entry_path.contains('?') {
                '&'
            } else {
                '?'
            };
            format!(
                "{}{separator}session={encoded_token}",
                proto.client.entry_path
            )
        }
    };
    let iframe_url = format!("/plugins/{}{client_path}", plugin.id);

    let registration = state.sessions.register(
        session_id,
        SessionStart {
            user_id: user.id.clone(),
            username: user.username.clone(),
            connection_id: connection.id.clone(),
            connection_name: connection.name.clone(),
            protocol: connection.protocol.clone(),
            peer: Some(peer_address.to_owned()),
            guacd: (plugin.id.clone(), 0),
            guacd_id: format!("plugin:{}:{session_id}", plugin.id),
            recording_id: None,
            page_id: None,
            joined: None,
            client: ClientInfo::default(),
        },
    );

    let access_token = auth::new_token();
    let (heartbeat_tx, mut heartbeat_rx) = watch::channel(0u64);
    let (close_tx, mut close_rx) = watch::channel(false);

    {
        let mut active = state
            .plugins
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        active.insert(
            session_id,
            ActiveSessionHandle {
                plugin_id: plugin.id.clone(),
                protocol: connection.protocol.clone(),
                user_id: user.id.clone(),
                access_token: access_token.clone(),
                heartbeat_tx,
                close_tx,
            },
        );
    }

    let active_labels = [
        ("plugin", plugin.id.clone()),
        ("protocol", connection.protocol.clone()),
    ];
    gauge!("molcajete_gateway_plugin_sessions_active", &active_labels).increment(1.0);
    let session_started = Instant::now();
    let protocol_bg = connection.protocol.clone();

    let state_bg = state.clone();
    let plugin_bg = plugin.clone();
    tokio::spawn(async move {
        let deadline = tokio::time::sleep(HEARTBEAT_TIMEOUT);
        tokio::pin!(deadline);

        let (status, outcome) = loop {
            tokio::select! {
                ending = registration.ended() => {
                    break (ending.reason.status(), "terminated");
                }
                changed = close_rx.changed() => {
                    if changed.is_err() || *close_rx.borrow() {
                        break (Status::SUCCESS, "closed");
                    }
                }
                changed = heartbeat_rx.changed() => {
                    if changed.is_err() {
                        break (Status::SUCCESS, "closed");
                    }
                    deadline.as_mut().reset(tokio::time::Instant::now() + HEARTBEAT_TIMEOUT);
                }
                () = &mut deadline => {
                    debug!(session = %session_id, plugin = %plugin_bg.id, "plugin session heartbeat timed out");
                    break (Status::SUCCESS, "heartbeat_timeout");
                }
            }
        };

        let labels = [
            ("plugin", plugin_bg.id.clone()),
            ("protocol", protocol_bg.clone()),
        ];
        gauge!("molcajete_gateway_plugin_sessions_active", &labels).decrement(1.0);
        counter!(
            "molcajete_gateway_plugin_sessions_total",
            "plugin" => plugin_bg.id.clone(),
            "protocol" => protocol_bg,
            "outcome" => outcome,
        )
        .increment(1);
        histogram!("molcajete_gateway_plugin_session_duration_seconds", &labels)
            .record(session_started.elapsed().as_secs_f64());

        {
            let mut active = state_bg
                .plugins
                .sessions
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            active.remove(&session_id);
        }

        let _ = state_bg
            .plugins
            .internal_delete(&plugin_bg, &format!("/internal/sessions/{session_id}"))
            .send()
            .await;

        sessions::history::record(&state_bg.db, &registration, status).await;
        drop(registration);
    });

    let cookie = plugin_access_cookie(&plugin.id, &access_token, auth::is_https(headers));
    let body = Json(PluginSessionCreated {
        session_id: session_id.to_string(),
        plugin_id: plugin.id,
        iframe_url,
        iframe_allow: proto.client.iframe_allow,
        session_token: access_token,
        heartbeat_interval_ms: HEARTBEAT_INTERVAL_MS,
    });
    let mut response = body.into_response();
    response.headers_mut().append(header::SET_COOKIE, cookie);
    Ok(response)
}

fn plugin_access_cookie(plugin_id: &str, token: &str, secure: bool) -> HeaderValue {
    let secure = if secure { "; Secure" } else { "" };
    HeaderValue::from_str(&format!(
        "{PLUGIN_ACCESS_COOKIE}={token}; Path=/plugins/{plugin_id}; HttpOnly; SameSite=Lax{secure}"
    ))
    .expect("plugin access cookie is ASCII")
}

async fn authorize_plugin_session(
    state: &AppState,
    headers: &HeaderMap,
    peer: Option<SocketAddr>,
    session_id: Uuid,
) -> Result<(), ApiError> {
    let handle = {
        let active = state
            .plugins
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        active.get(&session_id).cloned()
    }
    .ok_or_else(ApiError::not_found)?;

    if let Some(token) = headers
        .get(PLUGIN_SESSION_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        && constant_time_eq(&handle.access_token, token)
    {
        return Ok(());
    }

    let user = auth::user_from_headers(state, headers, peer).await?;
    if user.id == handle.user_id || user.effective_role == crate::db::Role::Admin {
        return Ok(());
    }
    Err(ApiError::not_found())
}

/// Optional client-reported telemetry sent with a plugin session heartbeat.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeartbeatMetrics {
    #[serde(default)]
    pub rtt_ms: Option<f64>,
    #[serde(default)]
    pub bytes_to_browser: Option<u64>,
    #[serde(default)]
    pub bytes_to_guacd: Option<u64>,
    #[serde(default)]
    pub bytes_to_host: Option<u64>,
}

/// `POST /api/plugin-sessions/{id}/heartbeat`
pub async fn heartbeat_session(
    State(state): State<Arc<AppState>>,
    Peer(peer): Peer,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    body: Bytes,
) -> Result<StatusCode, ApiError> {
    let metrics: Option<HeartbeatMetrics> = if body.is_empty() {
        None
    } else {
        Some(
            serde_json::from_slice(&body)
                .map_err(|_| ApiError::bad_request("Invalid heartbeat payload."))?,
        )
    };
    authorize_plugin_session(&state, &headers, peer, id).await?;
    let (plugin_id, protocol) = {
        let active = state
            .plugins
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let Some(handle) = active.get(&id) else {
            return Err(ApiError::not_found());
        };
        handle.heartbeat_tx.send_modify(|n| *n = n.wrapping_add(1));
        (handle.plugin_id.clone(), handle.protocol.clone())
    };
    if let Some(metrics) = metrics {
        if let Some(rtt_ms) = metrics.rtt_ms {
            if rtt_ms.is_finite() && rtt_ms >= 0.0 {
                histogram!(
                    "molcajete_gateway_plugin_rtt_seconds",
                    "plugin" => plugin_id,
                    "protocol" => protocol,
                )
                .record(rtt_ms / 1000.0);
            }
            state.sessions.set_rtt(id, rtt_ms);
        }
        state.sessions.set_traffic(
            id,
            metrics.bytes_to_browser,
            metrics.bytes_to_host.or(metrics.bytes_to_guacd),
        );
    }
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /api/plugin-sessions/{id}`
pub async fn end_session(
    State(state): State<Arc<AppState>>,
    Peer(peer): Peer,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    authorize_plugin_session(&state, &headers, peer, id).await?;
    let handle = {
        let active = state
            .plugins
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        active.get(&id).cloned()
    }
    .ok_or_else(ApiError::not_found)?;
    let _ = handle.close_tx.send(true);
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Setup actions

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunActionRequest {
    #[serde(default)]
    pub connection_id: Option<String>,
    pub protocol: String,
    #[serde(default)]
    pub parameters: BTreeMap<String, String>,
    #[serde(default)]
    pub input: Option<Value>,
    #[serde(default)]
    pub continuation: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct InternalActionRequest<'a> {
    protocol: &'a str,
    parameters: &'a BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    input: &'a Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    continuation: &'a Option<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginActionResult {
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub poll_interval_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set_parameters: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field_options: Option<BTreeMap<String, Vec<PluginFieldOption>>>,
}

/// `POST /api/plugins/{plugin_id}/actions/{action_id}`
pub async fn run_action(
    State(state): State<Arc<AppState>>,
    CurrentUser(user): CurrentUser,
    Path((plugin_id, action_id)): Path<(String, String)>,
    Json(body): Json<RunActionRequest>,
) -> Result<Json<PluginActionResult>, ApiError> {
    if !user.effective_role.can_manage_connections() {
        return Err(ApiError::forbidden(crate::db::Role::ConnectionManager));
    }
    state.plugins.ensure_plugin_fresh(&plugin_id).await;
    let Some(plugin) = state.plugins.plugin(&plugin_id).cloned() else {
        return Err(ApiError::not_found());
    };
    let manifest = plugin.online_manifest().ok_or_else(|| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "The protocol plugin is currently offline.",
        )
    })?;
    let protocol_id = body.protocol.trim().to_ascii_lowercase();
    let Some(proto) = manifest.protocols.iter().find(|p| p.id == protocol_id) else {
        return Err(ApiError::bad_request(format!(
            "Plugin {plugin_id:?} does not provide protocol {:?}.",
            body.protocol
        )));
    };
    if !proto.setup_actions.iter().any(|a| a.id == action_id) {
        return Err(ApiError::not_found());
    }

    let mut parameters = BTreeMap::new();
    if let Some(conn_id) = body.connection_id.as_deref().filter(|s| !s.is_empty()) {
        match state.db.connection_secrets(conn_id).await {
            Ok(secrets) => parameters.extend(secrets),
            Err(DbError::NotFound) => {}
            Err(err) => return Err(err.into()),
        }
    }
    parameters.extend(body.parameters);

    let forward = InternalActionRequest {
        protocol: &protocol_id,
        parameters: &parameters,
        input: &body.input,
        continuation: &body.continuation,
    };

    let upstream = state
        .plugins
        .internal_post(&plugin, &format!("/internal/actions/{action_id}"))
        .json(&forward)
        .send()
        .await
        .map_err(|err| {
            warn!(plugin = %plugin_id, action = %action_id, error = %err, "plugin action failed");
            ApiError::new(
                StatusCode::BAD_GATEWAY,
                "Could not reach the protocol plugin.",
            )
        })?;
    if !upstream.status().is_success() {
        let status = upstream.status();
        let text = upstream.text().await.unwrap_or_default();
        warn!(plugin = %plugin_id, action = %action_id, status = %status, body = %text, "plugin action returned error");
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            "The protocol plugin rejected the action.",
        ));
    }
    let result: PluginActionResult = upstream.json().await.map_err(|err| {
        warn!(plugin = %plugin_id, action = %action_id, error = %err, "invalid plugin action JSON");
        ApiError::new(
            StatusCode::BAD_GATEWAY,
            "The protocol plugin returned an invalid action response.",
        )
    })?;
    Ok(Json(result))
}

// ---------------------------------------------------------------------------
// Isolated HTTP + WebSocket reverse proxy (`/plugins/{plugin_id}/*`)

pub async fn proxy_root(
    State(state): State<Arc<AppState>>,
    Peer(peer): Peer,
    Path(plugin_id): Path<String>,
    RawQuery(query): RawQuery,
    request: Request,
) -> Response {
    proxy_inner(state, peer, plugin_id, String::new(), query, request).await
}

pub async fn proxy(
    State(state): State<Arc<AppState>>,
    Peer(peer): Peer,
    Path((plugin_id, rest)): Path<(String, String)>,
    RawQuery(query): RawQuery,
    request: Request,
) -> Response {
    proxy_inner(state, peer, plugin_id, rest, query, request).await
}

async fn proxy_inner(
    state: Arc<AppState>,
    peer: Option<SocketAddr>,
    plugin_id: String,
    rest: String,
    query: Option<String>,
    request: Request,
) -> Response {
    let upstream_path = if rest.is_empty() {
        "/".to_owned()
    } else {
        format!("/{}", rest.trim_start_matches('/'))
    };
    if !is_safe_plugin_path(&upstream_path) {
        return ApiError::new(StatusCode::FORBIDDEN, "Forbidden plugin path.").into_response();
    }

    let Some(plugin) = state.plugins.plugin(&plugin_id).cloned() else {
        return ApiError::not_found().into_response();
    };

    let (mut parts, body) = request.into_parts();
    let is_ws = parts
        .headers
        .get(header::UPGRADE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("websocket"));
    let is_mutating = matches!(
        parts.method,
        Method::POST | Method::PUT | Method::PATCH | Method::DELETE
    );
    if (is_mutating || is_ws) && !auth::same_origin(&parts.headers) {
        return ApiError::new(
            StatusCode::FORBIDDEN,
            "Cross-origin plugin request refused.",
        )
        .into_response();
    }

    if !authorize_proxy(&state, &plugin_id, &parts.headers, peer).await {
        return ApiError::unauthorized().into_response();
    }

    let target_http = match &query {
        Some(q) if !q.is_empty() => format!("{}{upstream_path}?{q}", plugin.base_url),
        _ => format!("{}{upstream_path}", plugin.base_url),
    };

    if is_ws {
        match WebSocketUpgrade::from_request_parts(&mut parts, &state).await {
            Ok(ws) => return proxy_websocket(ws, &parts.headers, &target_http, plugin_id).await,
            Err(rejection) => return rejection.into_response(),
        }
    }

    proxy_http(state, Request::from_parts(parts, body), &target_http).await
}

async fn authorize_proxy(
    state: &AppState,
    plugin_id: &str,
    headers: &HeaderMap,
    peer: Option<SocketAddr>,
) -> bool {
    if auth::user_from_headers(state, headers, peer).await.is_ok() {
        return true;
    }
    if let Some(token) = auth::cookie(headers, PLUGIN_ACCESS_COOKIE)
        && state.plugins.has_active_token(plugin_id, token)
    {
        return true;
    }
    if let Some(token) = headers
        .get(PLUGIN_SESSION_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        && state.plugins.has_active_token(plugin_id, token)
    {
        return true;
    }
    false
}

fn is_hop_by_hop(name: &HeaderName) -> bool {
    matches!(
        name.as_str(),
        "connection"
            | "keep-alive"
            | "proxy-authenticate"
            | "proxy-authorization"
            | "te"
            | "trailers"
            | "transfer-encoding"
            | "upgrade"
    )
}

fn should_strip_request_header(name: &HeaderName) -> bool {
    is_hop_by_hop(name)
        || matches!(
            name.as_str(),
            "cookie" | "authorization" | "host" | "content-length" | PLUGIN_SESSION_HEADER
        )
}

fn should_strip_response_header(name: &HeaderName) -> bool {
    is_hop_by_hop(name) || matches!(name.as_str(), "set-cookie" | "content-length")
}

async fn proxy_http(state: Arc<AppState>, request: Request, target_url: &str) -> Response {
    let (parts, body) = request.into_parts();
    let method = match reqwest::Method::from_bytes(parts.method.as_str().as_bytes()) {
        Ok(m) => m,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    let bytes = match axum::body::to_bytes(body, MAX_PROXY_REQUEST_BYTES).await {
        Ok(b) => b,
        Err(_) => return StatusCode::PAYLOAD_TOO_LARGE.into_response(),
    };

    let mut out_headers = reqwest::header::HeaderMap::new();
    for (name, value) in &parts.headers {
        if should_strip_request_header(name) {
            continue;
        }
        if let (Ok(n), Ok(v)) = (
            reqwest::header::HeaderName::from_bytes(name.as_str().as_bytes()),
            reqwest::header::HeaderValue::from_bytes(value.as_bytes()),
        ) {
            out_headers.append(n, v);
        }
    }

    let upstream = match state
        .plugins
        .proxy_http
        .request(method, target_url)
        .headers(out_headers)
        .body(bytes)
        .send()
        .await
    {
        Ok(resp) => resp,
        Err(err) => {
            warn!(url = %target_url, error = %err, "plugin HTTP proxy error");
            return ApiError::new(
                StatusCode::BAD_GATEWAY,
                "Could not reach the protocol plugin.",
            )
            .into_response();
        }
    };

    let status = StatusCode::from_u16(upstream.status().as_u16())
        .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let mut builder = Response::builder().status(status);
    if let Some(resp_headers) = builder.headers_mut() {
        for (name, value) in upstream.headers() {
            if let Ok(axum_name) = HeaderName::from_bytes(name.as_str().as_bytes())
                && !should_strip_response_header(&axum_name)
                && let Ok(axum_value) = HeaderValue::from_bytes(value.as_bytes())
            {
                resp_headers.append(axum_name, axum_value);
            }
        }
    }
    let stream = upstream.bytes_stream();
    builder
        .body(Body::from_stream(stream))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

async fn proxy_websocket(
    ws: WebSocketUpgrade,
    browser_headers: &HeaderMap,
    http_target: &str,
    plugin_id: String,
) -> Response {
    let ws_target = if let Some(rest) = http_target.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = http_target.strip_prefix("http://") {
        format!("ws://{rest}")
    } else {
        counter!("molcajete_gateway_plugin_ws_failures_total", "plugin" => plugin_id).increment(1);
        return StatusCode::BAD_GATEWAY.into_response();
    };

    let mut upstream_req = match ws_target.as_str().into_client_request() {
        Ok(req) => req,
        Err(err) => {
            counter!("molcajete_gateway_plugin_ws_failures_total", "plugin" => plugin_id)
                .increment(1);
            warn!(url = %ws_target, error = %err, "invalid upstream WebSocket URL");
            return StatusCode::BAD_GATEWAY.into_response();
        }
    };

    let offered_protocols: Vec<String> = browser_headers
        .get_all(header::SEC_WEBSOCKET_PROTOCOL)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(ToOwned::to_owned)
        .collect();
    if !offered_protocols.is_empty()
        && let Ok(val) = offered_protocols.join(", ").parse()
    {
        upstream_req
            .headers_mut()
            .insert("sec-websocket-protocol", val);
    }

    let (upstream_ws, upstream_resp) = match tokio_tungstenite::connect_async(upstream_req).await {
        Ok(ok) => ok,
        Err(err) => {
            counter!("molcajete_gateway_plugin_ws_failures_total", "plugin" => plugin_id)
                .increment(1);
            warn!(url = %ws_target, error = %err, "plugin WebSocket upstream connect failed");
            return ApiError::new(
                StatusCode::BAD_GATEWAY,
                "Could not open WebSocket to the protocol plugin.",
            )
            .into_response();
        }
    };

    let selected_protocol = upstream_resp
        .headers()
        .get("sec-websocket-protocol")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(ToOwned::to_owned);

    let ws = match selected_protocol {
        Some(proto) => ws.protocols([proto]),
        None => ws,
    };

    ws.on_upgrade(move |browser_ws| relay_websocket(browser_ws, upstream_ws, plugin_id))
}

struct PluginWsGuard {
    plugin_id: String,
}

impl PluginWsGuard {
    fn new(plugin_id: String) -> Self {
        gauge!("molcajete_gateway_plugin_ws_active", "plugin" => plugin_id.clone()).increment(1.0);
        Self { plugin_id }
    }
}

impl Drop for PluginWsGuard {
    fn drop(&mut self) {
        gauge!("molcajete_gateway_plugin_ws_active", "plugin" => self.plugin_id.clone())
            .decrement(1.0);
    }
}

async fn relay_websocket(
    browser_ws: WebSocket,
    upstream_ws: tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
    plugin_id: String,
) {
    let _ws_guard = PluginWsGuard::new(plugin_id.clone());
    let to_plugin_bytes = counter!(
        "molcajete_gateway_plugin_ws_relayed_bytes_total",
        "plugin" => plugin_id.clone(),
        "direction" => "to_plugin",
    );
    let to_browser_bytes = counter!(
        "molcajete_gateway_plugin_ws_relayed_bytes_total",
        "plugin" => plugin_id,
        "direction" => "to_browser",
    );

    let (mut b_tx, mut b_rx) = browser_ws.split();
    let (mut u_tx, mut u_rx) = upstream_ws.split();

    let browser_to_upstream = async {
        while let Some(msg) = b_rx.next().await {
            let Ok(msg) = msg else { break };
            let out = match msg {
                AxumWsMessage::Text(text) => {
                    to_plugin_bytes.increment(text.len() as u64);
                    TungWsMessage::Text(text.to_string().into())
                }
                AxumWsMessage::Binary(bytes) => {
                    to_plugin_bytes.increment(bytes.len() as u64);
                    TungWsMessage::Binary(bytes)
                }
                AxumWsMessage::Ping(bytes) => TungWsMessage::Ping(bytes),
                AxumWsMessage::Pong(bytes) => TungWsMessage::Pong(bytes),
                AxumWsMessage::Close(frame) => {
                    let close = frame.map(|f| {
                        tokio_tungstenite::tungstenite::protocol::CloseFrame {
                            code: tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode::from(f.code),
                            reason: f.reason.to_string().into(),
                        }
                    });
                    let _ = u_tx.send(TungWsMessage::Close(close)).await;
                    break;
                }
            };
            if u_tx.send(out).await.is_err() {
                break;
            }
        }
    };

    let upstream_to_browser = async {
        while let Some(msg) = u_rx.next().await {
            let Ok(msg) = msg else { break };
            let out = match msg {
                TungWsMessage::Text(text) => {
                    to_browser_bytes.increment(text.len() as u64);
                    AxumWsMessage::Text(text.to_string().into())
                }
                TungWsMessage::Binary(bytes) => {
                    to_browser_bytes.increment(bytes.len() as u64);
                    AxumWsMessage::Binary(bytes)
                }
                TungWsMessage::Ping(bytes) => AxumWsMessage::Ping(bytes),
                TungWsMessage::Pong(bytes) => AxumWsMessage::Pong(bytes),
                TungWsMessage::Close(frame) => {
                    let close = frame.map(|f| axum::extract::ws::CloseFrame {
                        code: f.code.into(),
                        reason: f.reason.to_string().into(),
                    });
                    let _ = b_tx.send(AxumWsMessage::Close(close)).await;
                    break;
                }
                TungWsMessage::Frame(_) => continue,
            };
            if b_tx.send(out).await.is_err() {
                break;
            }
        }
    };

    tokio::select! {
        () = browser_to_upstream => {}
        () = upstream_to_browser => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_safe_plugin_paths() {
        assert!(is_safe_plugin_path("/"));
        assert!(is_safe_plugin_path("/client/index.html?session=abc"));
        assert!(is_safe_plugin_path("/ws"));
        assert!(!is_safe_plugin_path("client/index.html"));
        assert!(!is_safe_plugin_path("//evil.example/x"));
        assert!(!is_safe_plugin_path("/internal/sessions"));
        assert!(!is_safe_plugin_path("/Internal/sessions"));
        assert!(!is_safe_plugin_path("/client/../internal/sessions"));
        assert!(!is_safe_plugin_path("/client/./secret"));
    }
}
