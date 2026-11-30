//! MCP: a registry of local Model Context Protocol servers, a stdio JSON-RPC
//! session, tool discovery with schema validation, and every call bound to the
//! permission store.
//!
//! Scope is stated plainly rather than implied: a server is either a local
//! child process spoken to over stdio, or a remote endpoint reached over
//! streamable HTTP or the older HTTP+SSE transport. A session is reused while
//! it stays warm (five idle minutes), evicted when the server is edited or a
//! request fails, and swept by a supervisor that pings idle sessions so a
//! wedged one is noticed on a timer instead of by the next user call. There is
//! no sandbox beyond what the transport itself gives; that gap is recorded in
//! `docs/FEATURE-STATUS.md`, not faked here.

use std::collections::HashMap;
use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::path::{Path as FsPath, PathBuf};
use std::process::Stdio;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::future::join_all;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

use crate::permissions::{self, Action as PolicyAction, Decision as PolicyDecision};
use crate::AppState;

/// Revision advertised in the handshake. Servers speaking an older revision
/// still answer; the value is a negotiation starting point, not a promise
/// about what comes back.
const PROTOCOL_VERSION: &str = "2024-11-05";

/// No single operation may hold a child process open longer than this.
const OPERATION_TIMEOUT: Duration = Duration::from_secs(20);

/// Tool output becomes model input later; one call must not flood it.
const RESULT_CAP: usize = 20_000;

/// Descriptions are prompt text, so they are capped at the same order as a
/// skill summary.
const DESCRIPTION_CAP: usize = 2_000;

/// A tool description in an agent prompt is a hint, not documentation.
const PROMPT_DESCRIPTION_CAP: usize = 200;

/// The largest single JSON-RPC message this client will hold. A malicious or
/// broken server that never sends a newline (stdio) or streams an endless body
/// (HTTP/SSE) must be cut off instead of growing the process without bound.
const MAX_MESSAGE_BYTES: usize = 8 * 1024 * 1024;

// ---------------------------------------------------------------------------
// Registry: the servers the user has written down

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Server {
    pub name: String,
    /// How this server is reached: `stdio` (a local child process), `http`
    /// (streamable HTTP) or `sse` (the older HTTP+SSE transport). A registry
    /// written before this field existed reads as the stdio server it was.
    #[serde(default = "default_transport")]
    pub transport: String,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// Environment for the child process. Values never leave the machine and
    /// never appear in an API response — only the names do.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Where an `http`/`sse` server lives. Empty for a stdio server.
    #[serde(default)]
    pub url: String,
    /// Extra request headers for a remote server. Values are secrets in exactly
    /// the way env values are, so the API returns names only.
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
}

fn default_transport() -> String {
    "stdio".to_string()
}

fn default_enabled() -> bool {
    true
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct RegistryFile {
    #[serde(default)]
    servers: Vec<Server>,
}

fn registry_path(state: &AppState) -> PathBuf {
    state.config_path.with_file_name("mcp.json")
}

/// Header values are bearer tokens as often as not. Keep them in the same OS
/// credential store as provider keys; the registry file keeps only the names.
fn header_secret_name(server_name: &str) -> String {
    format!("mcp_headers/{server_name}")
}

fn header_location(path: &FsPath) -> String {
    crate::keychain_location(path)
}

/// Put any stored header value back into the in-memory server. A missing entry
/// leaves the file's value alone, which is the legacy fallback when the store
/// is disabled or unavailable.
fn hydrate_header_secrets(path: &FsPath, servers: &mut [Server]) {
    let location = header_location(path);
    for server in servers {
        if server.headers.is_empty() {
            continue;
        }
        let Ok(Some(json)) =
            crate::keychain::read_secret(&location, &header_secret_name(&server.name))
        else {
            continue;
        };
        let Ok(stored) = serde_json::from_str::<BTreeMap<String, String>>(&json) else {
            continue;
        };
        for (key, value) in stored {
            // Only keys the current file still declares: a header removed in
            // the panel must not be resurrected from an old vault entry.
            if server.headers.contains_key(&key) {
                server.headers.insert(key, value);
            }
        }
    }
}

/// Move plaintext header values out of the registry before it is written. If
/// the store refuses the write, the value stays in the permission-restricted
/// file instead of being lost, matching the config-key fallback.
fn stash_header_secrets(path: &FsPath, servers: &mut [Server]) {
    let location = header_location(path);
    for server in servers {
        let account = header_secret_name(&server.name);
        if server.headers.is_empty() {
            let _ = crate::keychain::delete_secret(&location, &account);
            continue;
        }
        if server.headers.values().all(String::is_empty) {
            continue;
        }
        let Ok(json) = serde_json::to_string(&server.headers) else {
            continue;
        };
        if crate::keychain::write_secret(&location, &account, &json).is_ok() {
            for value in server.headers.values_mut() {
                value.clear();
            }
        }
    }
}

fn forget_header_secret(path: &FsPath, server_name: &str) {
    let _ =
        crate::keychain::delete_secret(&header_location(path), &header_secret_name(server_name));
}

/// Servers from disk. A file that cannot be parsed reads as an empty registry:
/// no tools is the safe failure, and the panel can rewrite it.
pub(crate) fn read_servers(path: &FsPath) -> Vec<Server> {
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<RegistryFile>(&bytes).ok())
        .map(|file| {
            let mut servers = file.servers;
            hydrate_header_secrets(path, &mut servers);
            servers
        })
        .unwrap_or_default()
}

fn write_servers(path: &FsPath, servers: &[Server]) -> Result<(), String> {
    let mut stored = servers.to_vec();
    stash_header_secrets(path, &mut stored);
    let bytes =
        serde_json::to_vec_pretty(&RegistryFile { servers: stored }).map_err(|e| e.to_string())?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let temp = path.with_extension("tmp");
    fs::write(&temp, bytes).map_err(|e| e.to_string())?;
    crate::set_private_permissions(&temp, false).map_err(|e| e.to_string())?;
    fs::rename(&temp, path).map_err(|e| e.to_string())?;
    crate::set_private_permissions(path, false).map_err(|e| e.to_string())
}

/// Move header values from an `mcp.json` written by an older build into the
/// credential store. Best effort: a store failure leaves the file untouched,
/// so this can never make a working server unreadable at boot.
pub(crate) fn migrate_header_secrets(state: &AppState) {
    let path = registry_path(state);
    // Inspect the file itself, not the hydrated view: after the first
    // migration every value is blank on disk, and re-writing it on every boot
    // would be needless churn.
    let Ok(raw) = fs::read_to_string(&path) else {
        return;
    };
    let Ok(file) = serde_json::from_str::<RegistryFile>(&raw) else {
        return;
    };
    if file
        .servers
        .iter()
        .any(|server| server.headers.values().any(|value| !value.is_empty()))
    {
        let servers = read_servers(&path);
        let _ = write_servers(&path, &servers);
    }
}

/// A server name becomes half of every permission target, so it stays boring:
/// it must survive a round trip through a shell-free field and a rule prefix.
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
}

/// `server.tool` — the target a permission rule is written against, so one
/// rule can deny a specific tool while another server's tools still work.
pub(crate) fn tool_target(server: &str, tool: &str) -> String {
    format!("{server}.{tool}")
}

fn valid_transport(transport: &str) -> bool {
    matches!(transport, "stdio" | "http" | "sse")
}

/// A URL that names this machine. Plain HTTP is allowed only here; a remote
/// server must be HTTPS so a configured bearer header or OAuth token never
/// crosses a network in the clear.
fn is_loopback_host(host: &str) -> bool {
    let host = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    if host == "localhost" {
        return true;
    }
    // Parse the address instead of prefix-matching: `127.evil.com` and
    // `127.0.0.1.evil.com` are DNS names, not loopback addresses, and a
    // prefix test would hand them the cleartext exception.
    match host.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => ip.is_loopback() || ip.is_unspecified(),
        Ok(std::net::IpAddr::V6(ip)) => ip.is_loopback(),
        Err(_) => false,
    }
}

/// The reason a remote URL is unusable, or `None` when it is safe. The parser
/// is the same URL implementation the HTTP client uses, so a value accepted
/// here cannot be reinterpreted into a different scheme or host later.
fn remote_url_error(url: &str) -> Option<&'static str> {
    if url.is_empty() || url.len() > 2048 {
        return Some("A remote server needs a valid http:// or https:// URL.");
    }
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Some("A remote server needs a valid http:// or https:// URL.");
    }
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return Some("A remote server needs a valid http:// or https:// URL.");
    };
    let Some(host) = parsed.host_str() else {
        return Some("A remote server needs a valid http:// or https:// URL.");
    };
    match parsed.scheme() {
        "https" => None,
        "http" if is_loopback_host(host) => None,
        "http" => {
            Some("Use https:// for a remote MCP server; plain http:// is only for this machine.")
        }
        _ => Some("A remote server needs a valid http:// or https:// URL."),
    }
}

#[cfg(test)]
fn valid_url(url: &str) -> bool {
    remote_url_error(url).is_none()
}

/// Called wherever a remote connection is opened, so an old `mcp.json` written
/// before this policy cannot keep using plain HTTP. Saving uses the same rule
/// and returns the same sentence to the panel.
pub(crate) fn require_remote_url(url: &str) -> Result<(), String> {
    match remote_url_error(url) {
        Some(error) => Err(error.to_string()),
        None => Ok(()),
    }
}

/// A redirect is another connection, so it gets the same policy as the first
/// URL. Without this, a remote HTTPS endpoint could redirect the client to a
/// cleartext host after the initial check and leak a configured header.
pub(crate) fn safe_redirect_policy() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 5 {
            return attempt.error("too many redirects");
        }
        match remote_url_error(attempt.url().as_str()) {
            None => attempt.follow(),
            Some(error) => attempt.error(format!("Refusing redirect: {error}")),
        }
    })
}

/// Enabled servers only: a disabled server never runs for a route or a run.
pub(crate) fn enabled_servers(state: &AppState) -> Vec<Server> {
    read_servers(&registry_path(state))
        .into_iter()
        .filter(|server| server.enabled)
        .collect()
}

/// The public view of a server: environment variable names, never values.
fn server_json(server: &Server) -> Value {
    json!({
        "name": server.name,
        "transport": server.transport,
        "command": server.command,
        "args": server.args,
        "url": server.url,
        "environment": server.env.keys().cloned().collect::<Vec<_>>(),
        "headers": server.headers.keys().cloned().collect::<Vec<_>>(),
        "enabled": server.enabled,
    })
}

// ---------------------------------------------------------------------------
// Health and logs: what this process observed, never what is stored on disk

/// Runtime state lives in memory only. A persisted "healthy" would be a lie the
/// moment the machine rebooted, so the registry file stays the only durable
/// thing here; the panel says `unknown` until a server has actually answered.
static MONITOR: OnceLock<Mutex<BTreeMap<String, ServerState>>> = OnceLock::new();

/// Newest lines kept per server. A server that logs in a loop must not grow
/// this process's memory without bound.
const LOG_LINES: usize = 200;
const LOG_LINE_CAP: usize = 400;

/// A fresh session, once, when the first handshake fails.
const RECONNECT_DELAY: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, Serialize)]
struct LogEntry {
    /// Unix seconds; the panel renders it in local time.
    at: u64,
    /// `server` is the child's own stderr, `client` is what this app did.
    source: &'static str,
    text: String,
}

#[derive(Debug, Default)]
struct ServerState {
    /// `None` means never contacted, which is not the same as unhealthy.
    healthy: Option<bool>,
    error: String,
    version: String,
    protocol: String,
    tools: usize,
    latency_ms: u64,
    checked_at: u64,
    logs: VecDeque<LogEntry>,
}

fn monitor() -> &'static Mutex<BTreeMap<String, ServerState>> {
    MONITOR.get_or_init(|| Mutex::new(BTreeMap::new()))
}

fn with_state<T>(name: &str, change: impl FnOnce(&mut ServerState) -> T) -> T {
    let mut all = monitor()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    change(all.entry(name.to_string()).or_default())
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or(0)
}

fn record_log(name: &str, source: &'static str, text: impl Into<String>) {
    let text = cap(&text.into(), LOG_LINE_CAP);
    with_state(name, |state| {
        state.logs.push_back(LogEntry {
            at: now_secs(),
            source,
            text,
        });
        while state.logs.len() > LOG_LINES {
            state.logs.pop_front();
        }
    });
}

fn record_handshake(name: &str, protocol: &str, version: &str, tools: usize) {
    with_state(name, |state| {
        state.protocol = protocol.to_string();
        state.version = version.to_string();
        state.tools = tools;
    });
}

fn record_health(name: &str, healthy: bool, error: String, latency_ms: u64) {
    with_state(name, |state| {
        state.healthy = Some(healthy);
        state.error = error;
        state.latency_ms = latency_ms;
        state.checked_at = now_secs();
    });
}

/// The health row the panel reads. A server that was never contacted reports
/// `unknown` — not `healthy`, and not `unhealthy`.
fn report_json(server: &Server, state: &ServerState) -> Value {
    json!({
        "name": server.name,
        "enabled": server.enabled,
        "health": match state.healthy {
            None => "unknown",
            Some(true) => "healthy",
            Some(false) => "unhealthy",
        },
        "error": state.error,
        "version": state.version,
        "protocol": state.protocol,
        "tools": state.tools,
        "latency_ms": state.latency_ms,
        "checked_at": state.checked_at,
        "log_lines": state.logs.len(),
    })
}

/// Every registered server's health row. Public within the crate because the
/// diagnostics timeline projects the same rows the panel shows, rather than
/// deriving a second opinion.
pub(crate) fn health_rows(state: &AppState) -> Vec<Value> {
    let servers = read_servers(&registry_path(state));
    let all = monitor()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let blank = ServerState::default();
    servers
        .iter()
        .map(|server| report_json(server, all.get(&server.name).unwrap_or(&blank)))
        .collect()
}

// ---------------------------------------------------------------------------
// Session: one child per operation, newline-delimited JSON-RPC 2.0

struct Session {
    child: Child,
    stdin: ChildStdin,
    lines: JsonLines<ChildStdout>,
    next_id: u64,
}

/// Newline-delimited JSON with a per-message ceiling. `BufReader::lines` grows
/// one line without limit while it waits for a newline, so a server can exhaust
/// memory by never finishing a message. This reads incrementally and refuses a
/// frame past [`MAX_MESSAGE_BYTES`].
struct JsonLines<R> {
    reader: BufReader<R>,
    pending: Vec<u8>,
}

impl<R: AsyncRead + Unpin> JsonLines<R> {
    fn new(reader: R) -> Self {
        Self {
            reader: BufReader::new(reader),
            pending: Vec::new(),
        }
    }

    async fn next_line(&mut self) -> Result<Option<String>, String> {
        self.next_line_with_limit(MAX_MESSAGE_BYTES).await
    }

    async fn next_line_with_limit(&mut self, limit: usize) -> Result<Option<String>, String> {
        loop {
            let available = self
                .reader
                .fill_buf()
                .await
                .map_err(|e| format!("Reading from the MCP server failed: {e}"))?;
            if available.is_empty() {
                if self.pending.is_empty() {
                    return Ok(None);
                }
                let line = String::from_utf8_lossy(&self.pending).to_string();
                self.pending.clear();
                return Ok(Some(line));
            }
            let newline = available.iter().position(|byte| *byte == b'\n');
            let take = newline.unwrap_or(available.len());
            if self.pending.len() + take > limit {
                return Err(format!(
                    "The MCP server sent a message larger than {limit} bytes."
                ));
            }
            self.pending.extend_from_slice(&available[..take]);
            self.reader.consume(take + usize::from(newline.is_some()));
            if newline.is_some() {
                let line = String::from_utf8_lossy(&self.pending).to_string();
                self.pending.clear();
                return Ok(Some(line));
            }
        }
    }
}

/// Read an HTTP answer with the same ceiling. `Response::text` buffers the
/// whole body first, which is exactly what a hostile server wants.
async fn bounded_body(response: reqwest::Response) -> Result<String, String> {
    use futures_util::StreamExt;
    if let Some(length) = response.content_length() {
        if length > MAX_MESSAGE_BYTES as u64 {
            return Err(format!(
                "The MCP server's answer is larger than {MAX_MESSAGE_BYTES} bytes."
            ));
        }
    }
    let mut body = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| format!("Reading the MCP server's answer failed: {e}"))?;
        if body.len() + chunk.len() > MAX_MESSAGE_BYTES {
            return Err(format!(
                "The MCP server's answer is larger than {MAX_MESSAGE_BYTES} bytes."
            ));
        }
        body.extend_from_slice(&chunk);
    }
    String::from_utf8(body).map_err(|_| "The MCP server's answer was not UTF-8.".to_string())
}

/// One JSON-RPC message per line. MCP's stdio transport is exactly this.
fn encode(message: &Value) -> String {
    let mut line = message.to_string();
    line.push('\n');
    line
}

/// The answer to *our* id, if this line is one. Anything else — a
/// notification, another request, a log line a server wrote to stdout — is not
/// ours and reads as `None`, so the session keeps waiting instead of failing.
fn match_reply(value: Value, id: u64) -> Option<Result<Value, String>> {
    if value.get("id").and_then(Value::as_u64) != Some(id) {
        return None;
    }
    if let Some(error) = value.get("error") {
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("MCP server returned an error");
        return Some(Err(message.to_string()));
    }
    Some(Ok(value.get("result").cloned().unwrap_or(Value::Null)))
}

fn reply_for(line: &str, id: u64) -> Option<Result<Value, String>> {
    let value: Value = serde_json::from_str(line.trim()).ok()?;
    match_reply(value, id)
}

impl Session {
    fn start(server: &Server) -> Result<Session, String> {
        let mut command = Command::new(&server.command);
        command
            .args(&server.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        for (key, value) in &server.env {
            command.env(key, value);
        }
        let mut child = command.spawn().map_err(|e| {
            format!(
                "Could not start MCP server \"{}\" ({}): {e}",
                server.name, server.command
            )
        })?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "MCP server has no stdin.".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "MCP server has no stdout.".to_string())?;
        // Stderr is captured, not discarded: a server that refuses to start
        // usually says why there, and "it did not answer" is not a diagnosis.
        // The reader ends with the child, and its buffer is bounded.
        if let Some(stderr) = child.stderr.take() {
            let name = server.name.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    record_log(&name, "server", line);
                }
            });
        }
        Ok(Session {
            child,
            stdin,
            lines: JsonLines::new(stdout),
            next_id: 1,
        })
    }

    async fn send(&mut self, method: &str, params: Value, id: Option<u64>) -> Result<(), String> {
        let mut message = json!({ "jsonrpc": "2.0", "method": method, "params": params });
        if let Some(id) = id {
            message["id"] = json!(id);
        }
        let line = encode(&message);
        self.stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|e| format!("Writing to the MCP server failed: {e}"))?;
        self.stdin
            .flush()
            .await
            .map_err(|e| format!("Writing to the MCP server failed: {e}"))
    }

    async fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(method, params, Some(id)).await?;
        let answer = async {
            loop {
                let line = self.lines.next_line().await?.ok_or_else(|| {
                    "The MCP server closed its output before answering.".to_string()
                })?;
                if let Some(answer) = reply_for(&line, id) {
                    return answer;
                }
            }
        };
        match tokio::time::timeout(OPERATION_TIMEOUT, answer).await {
            Err(_) => Err(format!(
                "The MCP server did not answer {method} within {}s.",
                OPERATION_TIMEOUT.as_secs()
            )),
            Ok(answer) => answer,
        }
    }

    async fn notify(&mut self, method: &str, params: Value) -> Result<(), String> {
        self.send(method, params, None).await
    }

    /// A liveness probe: any mapped answer proves the child is speaking.
    /// A JSON-RPC error to `ping` still counts — the question was heard.
    async fn poll(&mut self, within: Duration) -> PingOutcome {
        let id = self.next_id;
        self.next_id += 1;
        if let Err(error) = self.send("ping", json!({}), Some(id)).await {
            return PingOutcome::Failed(error);
        }
        let reply = async {
            loop {
                match self.lines.next_line().await? {
                    None => {
                        return Err("The MCP server closed its output before answering.".to_string())
                    }
                    Some(line) => {
                        if reply_for(&line, id).is_some() {
                            return Ok(());
                        }
                    }
                }
            }
        };
        match tokio::time::timeout(within, reply).await {
            Err(_) => PingOutcome::TimedOut,
            Ok(Err(error)) => PingOutcome::Failed(error),
            Ok(Ok(())) => PingOutcome::Answered,
        }
    }

    async fn close(mut self) {
        let _ = self.child.kill().await;
        let _ = self.child.wait().await;
    }
}

/// One MCP conversation, however it is carried. The transport changes how a
/// message travels; the handshake, the catalogue and every call are the same.
enum Connection {
    /// Boxed because a live child process plus its two pipes is far larger than
    /// the remote sessions, and every `Connection` would otherwise carry that
    /// size even when it is a URL.
    Stdio(Box<Session>),
    Http(HttpSession),
    Sse(SseSession),
}

impl Connection {
    /// Open the transport the registry names. A remote server is a URL and a
    /// few headers; a stdio server is a child process.
    async fn open(server: &Server) -> Result<Connection, String> {
        if server.transport != "stdio" {
            require_remote_url(&server.url).map_err(|error| format!("{}: {error}", server.name))?;
        }
        match server.transport.as_str() {
            "http" => Ok(Connection::Http(HttpSession::start(server)?)),
            "sse" => Ok(Connection::Sse(SseSession::start(server).await?)),
            _ => Ok(Connection::Stdio(Box::new(Session::start(server)?))),
        }
    }

    async fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        match self {
            Connection::Stdio(session) => session.request(method, params).await,
            Connection::Http(session) => session.request(method, params).await,
            Connection::Sse(session) => session.request(method, params).await,
        }
    }

    async fn notify(&mut self, method: &str, params: Value) -> Result<(), String> {
        match self {
            Connection::Stdio(session) => session.notify(method, params).await,
            Connection::Http(session) => session.notify(method, params).await,
            Connection::Sse(session) => session.notify(method, params).await,
        }
    }

    async fn close(self) {
        match self {
            Connection::Stdio(session) => (*session).close().await,
            Connection::Http(_) => {}
            Connection::Sse(session) => session.close().await,
        }
    }

    /// A liveness probe the whole transport can answer: any mapped answer
    /// counts, because `ping`'s JSON-RPC body is not the supervisor's concern.
    async fn poll(&mut self, within: Duration) -> PingOutcome {
        match self {
            Connection::Stdio(session) => session.poll(within).await,
            Connection::Http(session) => session.poll(within).await,
            Connection::Sse(session) => session.poll(within).await,
        }
    }
}

/// What a supervisor probe decided about a pooled session. `Answered` covers
/// both a `ping` result and a JSON-RPC error to it — the server is speaking;
/// only silence (`TimedOut`) or a transport failure (`Failed`) is a wedge.
enum PingOutcome {
    Answered,
    TimedOut,
    Failed(String),
}

// ---------------------------------------------------------------------------
// Supervisor: idle sessions are probed before a user call pays for a wedged one
//
// A pooled session may stop working while nobody is calling: a stdio child can
// hang between writes, a remote endpoint can stop answering while keeping the
// TCP stream. Without sweeping, the next user call pays the full operation
// timeout before the fresh-handshake fallback. The supervisor probes each idle
// session on a timer, evicts the wedged ones, and does so only for sessions
// that are in the map — a session in use is checked out and never probed.

/// Streamable HTTP: one POST per message, and the answer comes back either as
/// JSON or as an SSE stream on that same response. The handshake may hand back
/// an `Mcp-Session-Id` that later requests must carry.
struct HttpSession {
    client: reqwest::Client,
    url: String,
    headers: BTreeMap<String, String>,
    session_id: Option<String>,
    next_id: u64,
}

impl HttpSession {
    fn start(server: &Server) -> Result<HttpSession, String> {
        let client = reqwest::Client::builder()
            .timeout(OPERATION_TIMEOUT)
            .redirect(safe_redirect_policy())
            .build()
            .map_err(|e| format!("Could not build an HTTP client: {e}"))?;
        Ok(HttpSession {
            client,
            url: server.url.clone(),
            headers: server.headers.clone(),
            session_id: None,
            next_id: 1,
        })
    }

    async fn post(&mut self, message: &Value) -> Result<reqwest::Response, String> {
        let mut request = self
            .client
            .post(&self.url)
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream");
        for (key, value) in &self.headers {
            request = request.header(key, value);
        }
        if let Some(id) = &self.session_id {
            request = request.header("mcp-session-id", id);
        }
        let response = request
            .body(message.to_string())
            .send()
            .await
            .map_err(|e| format!("Talking to the MCP server failed: {e}"))?;
        if let Some(id) = response
            .headers()
            .get("mcp-session-id")
            .and_then(|value| value.to_str().ok())
        {
            self.session_id = Some(id.to_string());
        }
        Ok(response)
    }

    async fn notify(&mut self, method: &str, params: Value) -> Result<(), String> {
        let message = json!({ "jsonrpc": "2.0", "method": method, "params": params });
        let response = self.post(&message).await?;
        if response.status().is_success() {
            Ok(())
        } else {
            Err(format!(
                "The MCP server answered {method} with HTTP {}.",
                response.status()
            ))
        }
    }

    /// A liveness probe. A 2xx answer to `ping`, whatever its JSON-RPC body,
    /// proves the endpoint is talking; anything else is a dead transport.
    async fn poll(&mut self, within: Duration) -> PingOutcome {
        let message = json!({ "jsonrpc": "2.0", "id": 0, "method": "ping", "params": {} });
        let probe = self.post(&message);
        match tokio::time::timeout(within, probe).await {
            Err(_) => PingOutcome::TimedOut,
            Ok(Err(error)) => PingOutcome::Failed(error),
            Ok(Ok(response)) => {
                if response.status().is_success() {
                    PingOutcome::Answered
                } else {
                    PingOutcome::Failed(format!(
                        "The MCP server answered ping with HTTP {}.",
                        response.status()
                    ))
                }
            }
        }
    }

    async fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let message = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        let response = self.post(&message).await?;
        if !response.status().is_success() {
            return Err(format!(
                "The MCP server answered {method} with HTTP {}.",
                response.status()
            ));
        }
        let is_sse = response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.contains("text/event-stream"));
        let body = bounded_body(response).await?;
        let answers = if is_sse {
            sse_messages(&body)
        } else {
            serde_json::from_str::<Value>(&body)
                .ok()
                .into_iter()
                .collect::<Vec<_>>()
        };
        for value in answers {
            if let Some(answer) = match_reply(value, id) {
                return answer;
            }
        }
        Err(format!(
            "The MCP server answered {method} without a JSON-RPC result."
        ))
    }
}

/// The older HTTP+SSE transport: one GET stream carries every server message,
/// and requests are POSTed to the `endpoint` the server announces on it.
struct SseSession {
    client: reqwest::Client,
    endpoint: String,
    headers: BTreeMap<String, String>,
    incoming: tokio::sync::mpsc::UnboundedReceiver<Value>,
    reader: tokio::task::JoinHandle<()>,
    next_id: u64,
}

impl SseSession {
    async fn start(server: &Server) -> Result<SseSession, String> {
        use futures_util::StreamExt;

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(300))
            .redirect(safe_redirect_policy())
            .build()
            .map_err(|e| format!("Could not build an HTTP client: {e}"))?;
        let mut request = client
            .get(&server.url)
            .header("accept", "text/event-stream");
        for (key, value) in &server.headers {
            request = request.header(key, value);
        }
        let response = request
            .send()
            .await
            .map_err(|e| format!("Connecting to the MCP server failed: {e}"))?;
        if !response.status().is_success() {
            return Err(format!(
                "The MCP server's event stream answered HTTP {}.",
                response.status()
            ));
        }
        let base = server.url.clone();
        let (endpoint_tx, endpoint_rx) = tokio::sync::oneshot::channel::<String>();
        let (incoming_tx, incoming) = tokio::sync::mpsc::unbounded_channel::<Value>();
        // The stream stays open for the life of the session; the task ends when
        // the server closes it, and `close` aborts it if the server never does.
        let reader = tokio::spawn(async move {
            let mut endpoint_tx = Some(endpoint_tx);
            let mut buffer = String::new();
            let mut event = String::new();
            let mut data: Vec<String> = Vec::new();
            let mut data_bytes = 0usize;
            let mut stream = response.bytes_stream();
            'stream: while let Some(chunk) = stream.next().await {
                let Ok(bytes) = chunk else { break };
                buffer.push_str(&String::from_utf8_lossy(&bytes));
                if buffer.len() > MAX_MESSAGE_BYTES {
                    break;
                }
                while let Some(index) = buffer.find('\n') {
                    let mut line = buffer[..index].to_string();
                    buffer.drain(..=index);
                    if line.ends_with('\r') {
                        line.pop();
                    }
                    if line.is_empty() {
                        if event == "endpoint" && !data.is_empty() {
                            if let Some(tx) = endpoint_tx.take() {
                                let _ = tx.send(resolve_endpoint(&base, &data.join("\n")));
                            }
                        } else if !data.is_empty() {
                            if let Ok(value) = serde_json::from_str::<Value>(&data.join("\n")) {
                                if incoming_tx.send(value).is_err() {
                                    return;
                                }
                            }
                        }
                        event.clear();
                        data.clear();
                        data_bytes = 0;
                        continue;
                    }
                    if let Some(value) = line.strip_prefix("event:") {
                        event = value.trim().to_string();
                    } else if let Some(value) = line.strip_prefix("data:") {
                        data_bytes += value.len();
                        if data_bytes > MAX_MESSAGE_BYTES {
                            break 'stream;
                        }
                        data.push(value.trim_start().to_string());
                    }
                }
            }
        });
        let endpoint = tokio::time::timeout(Duration::from_secs(10), endpoint_rx)
            .await
            .map_err(|_| "The MCP server never announced its message endpoint.".to_string())?
            .map_err(|_| {
                "The MCP server closed its event stream before announcing an endpoint.".to_string()
            })?;
        if let Err(error) = require_remote_url(&endpoint) {
            return Err(format!(
                "The MCP server announced an unsafe message endpoint: {error}"
            ));
        }
        Ok(SseSession {
            client,
            endpoint,
            headers: server.headers.clone(),
            incoming,
            reader,
            next_id: 1,
        })
    }

    async fn send(&self, message: &Value) -> Result<reqwest::Response, String> {
        let mut request = self
            .client
            .post(&self.endpoint)
            .header("content-type", "application/json");
        for (key, value) in &self.headers {
            request = request.header(key, value);
        }
        request
            .body(message.to_string())
            .send()
            .await
            .map_err(|e| format!("Talking to the MCP server failed: {e}"))
    }

    async fn notify(&mut self, method: &str, params: Value) -> Result<(), String> {
        let message = json!({ "jsonrpc": "2.0", "method": method, "params": params });
        let response = self.send(&message).await?;
        if response.status().is_success() {
            Ok(())
        } else {
            Err(format!(
                "The MCP server answered {method} with HTTP {}.",
                response.status()
            ))
        }
    }

    /// A liveness probe for a legacy HTTP+SSE session: the answer arrives on
    /// the open event stream, so `ping` is proven only by a mapped reply.
    async fn poll(&mut self, within: Duration) -> PingOutcome {
        let id = self.next_id;
        self.next_id += 1;
        let message = json!({ "jsonrpc": "2.0", "id": id, "method": "ping", "params": {} });
        if let Err(error) = self.send(&message).await {
            return PingOutcome::Failed(error);
        }
        let reply = async {
            loop {
                let value = self
                    .incoming
                    .recv()
                    .await
                    .ok_or_else(|| "The MCP server closed its event stream.".to_string())?;
                if match_reply(value, id).is_some() {
                    return Ok(());
                }
            }
        };
        match tokio::time::timeout(within, reply).await {
            Err(_) => PingOutcome::TimedOut,
            Ok(Err(error)) => PingOutcome::Failed(error),
            Ok(Ok(())) => PingOutcome::Answered,
        }
    }

    async fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let message = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        let response = self.send(&message).await?;
        if !response.status().is_success() {
            return Err(format!(
                "The MCP server answered {method} with HTTP {}.",
                response.status()
            ));
        }
        let answer = async {
            loop {
                let value = self
                    .incoming
                    .recv()
                    .await
                    .ok_or_else(|| "The MCP server closed its event stream.".to_string())?;
                if let Some(answer) = match_reply(value, id) {
                    return answer;
                }
            }
        };
        match tokio::time::timeout(OPERATION_TIMEOUT, answer).await {
            Err(_) => Err(format!(
                "The MCP server did not answer {method} within {}s.",
                OPERATION_TIMEOUT.as_secs()
            )),
            Ok(answer) => answer,
        }
    }

    async fn close(self) {
        self.reader.abort();
    }
}

/// A dropped SSE session must not leave its reader running: the pool replaces
/// entries when a server is edited or goes idle, and those paths drop instead
/// of awaiting `close`.
impl Drop for SseSession {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

/// Every JSON payload in an SSE body. `data:` lines within one event are joined
/// with a newline, which is what the transport specifies.
fn sse_messages(body: &str) -> Vec<Value> {
    let mut messages = Vec::new();
    let mut data: Vec<&str> = Vec::new();
    for line in body.lines() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() {
            flush_sse_data(&mut data, &mut messages);
            continue;
        }
        if let Some(value) = line.strip_prefix("data:") {
            data.push(value.trim_start());
        }
    }
    flush_sse_data(&mut data, &mut messages);
    messages
}

fn flush_sse_data(data: &mut Vec<&str>, messages: &mut Vec<Value>) {
    if data.is_empty() {
        return;
    }
    if let Ok(value) = serde_json::from_str::<Value>(&data.join("\n")) {
        messages.push(value);
    }
    data.clear();
}

/// The endpoint event carries either an absolute URL or a path relative to the
/// stream. Both are legal, so both are handled.
fn resolve_endpoint(base: &str, endpoint: &str) -> String {
    if endpoint.starts_with("http://") || endpoint.starts_with("https://") {
        return endpoint.to_string();
    }
    let (scheme, rest) = base.split_once("://").unwrap_or(("http", base));
    let host = rest.split('/').next().unwrap_or(rest);
    if endpoint.starts_with('/') {
        format!("{scheme}://{host}{endpoint}")
    } else {
        format!("{scheme}://{host}/{endpoint}")
    }
}

// ---------------------------------------------------------------------------
// Pool: one live session per server, reused until it goes stale
//
// Without this, every call paid a process start and a handshake. A warm session
// is checked out, asked for its tool list (so validation still reflects the
// server), and handed back by `close`. The pool lives in memory and is bounded
// by an idle window; editing a server evicts its session immediately.

const POOL_IDLE: Duration = Duration::from_secs(300);

/// How often the supervisor looks at idle sessions, and how long a probe waits
/// before it declares silence. The sweep window is then deliberately shorter
/// than the operation ceiling that a user call would pay.
const SUPERVISOR_INTERVAL: Duration = Duration::from_secs(60);
const SUPERVISOR_PING: Duration = Duration::from_secs(5);

struct PooledSession {
    fingerprint: String,
    protocol: String,
    version: String,
    last_used: Instant,
    connection: Connection,
}

fn pool() -> &'static Mutex<BTreeMap<String, PooledSession>> {
    static POOL: OnceLock<Mutex<BTreeMap<String, PooledSession>>> = OnceLock::new();
    POOL.get_or_init(|| Mutex::new(BTreeMap::new()))
}

/// Everything that decides what a live connection is talking to. Env and header
/// values are included because a token change is a different identity; the
/// string never leaves this process and is never logged.
fn fingerprint(server: &Server) -> String {
    format!(
        "{}|{}|{:?}|{}|{:?}|{:?}",
        server.transport, server.command, server.args, server.url, server.env, server.headers
    )
}

fn still_warm(idle: Duration) -> bool {
    idle < POOL_IDLE
}

fn take_pooled(name: &str, fingerprint: &str) -> Option<PooledSession> {
    let mut all = pool()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = all.get(name)?;
    // A stale entry is removed (dropping the child) rather than returned: the
    // caller will open a session that matches the settings it just read.
    if entry.fingerprint != fingerprint || !still_warm(entry.last_used.elapsed()) {
        all.remove(name);
        return None;
    }
    all.remove(name)
}

fn put_pooled(
    name: String,
    fingerprint: String,
    protocol: String,
    version: String,
    connection: Connection,
) {
    let mut all = pool()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    all.insert(
        name,
        PooledSession {
            fingerprint,
            protocol,
            version,
            last_used: Instant::now(),
            connection,
        },
    );
}

/// A probe whose session answered is handed back with its original `last_used`:
/// the supervisor works for a user's patience, not for keeping sessions warm,
/// and a re-stamp would keep sessions alive forever.
fn restore_pooled(name: String, entry: PooledSession) {
    let mut all = pool()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    // A call that connected while the probe ran already put a fresher session
    // back; keep that one and drop the probed entry.
    all.entry(name).or_insert_with(|| entry);
}

/// Start the supervisor once. Safe to call from every boot path.
pub(crate) fn start_supervisor() {
    static STARTED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    if STARTED.set(()).is_err() {
        return;
    }
    tokio::spawn(supervisor_loop());
}

async fn supervisor_loop() {
    loop {
        supervisor_sweep(SUPERVISOR_PING).await;
        tokio::time::sleep(SUPERVISOR_INTERVAL).await;
    }
}

/// One sweep over the idle sessions. Every entry is checked out by draining
/// (a session in use is never in the map, so the sweep cannot race a call),
/// probed, and either restored or evicted. `within` is the silence budget.
async fn supervisor_sweep(within: Duration) {
    let idle: Vec<(String, PooledSession)> = {
        let mut all = pool()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        std::mem::take(&mut *all).into_iter().collect()
    };
    for (name, mut entry) in idle {
        match entry.connection.poll(within).await {
            PingOutcome::Answered => restore_pooled(name, entry),
            PingOutcome::TimedOut => {
                entry.connection.close().await;
                record_log(
                    &name,
                    "client",
                    format!(
                        "Supervisor: the idle session stopped answering ping within {}s; it was closed and the next call reconnects.",
                        within.as_secs()
                    ),
                );
            }
            PingOutcome::Failed(reason) => {
                entry.connection.close().await;
                record_log(
                    &name,
                    "client",
                    format!(
                        "Supervisor: the idle session is gone ({reason}); it was closed and the next call reconnects."
                    ),
                );
            }
        }
    }
}

/// A save or a removal changes the entry, so the connection it described is
/// closed instead of being handed to a call that believes the old settings.
/// Returns whether there was a warm session to drop, which is what an explicit
/// disconnect reports instead of claiming it closed something that was never
/// open.
pub(crate) fn forget_pooled(name: &str) -> bool {
    let mut all = pool()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    all.remove(name).is_some()
}

/// One conversation that can outlive its caller: `close` returns a healthy
/// session to the pool, and drops it when an operation failed. A dropped stdio
/// session kills its child (kill_on_drop); a dropped SSE session aborts its
/// reader.
struct LiveSession {
    server: String,
    fingerprint: String,
    protocol: String,
    version: String,
    connection: Option<Connection>,
    reusable: bool,
}

impl LiveSession {
    fn new(server: &Server, connection: Connection, protocol: &str, version: &str) -> LiveSession {
        LiveSession {
            server: server.name.clone(),
            fingerprint: fingerprint(server),
            protocol: protocol.to_string(),
            version: version.to_string(),
            connection: Some(connection),
            reusable: true,
        }
    }

    async fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let Some(connection) = self.connection.as_mut() else {
            return Err("The MCP session is already closed.".to_string());
        };
        let answer = connection.request(method, params).await;
        if answer.is_err() {
            // A failed request is not worth reusing. A JSON-RPC error the server
            // sent would be safe to reuse, but discarding both costs only one
            // reconnect and can never hand back a half-broken stream.
            self.reusable = false;
        }
        answer
    }

    async fn close(mut self) {
        let Some(connection) = self.connection.take() else {
            return;
        };
        if self.reusable {
            put_pooled(
                self.server,
                self.fingerprint,
                self.protocol,
                self.version,
                connection,
            );
        } else {
            connection.close().await;
        }
    }
}

/// What a successful handshake taught us about the server.
struct Handshake {
    session: LiveSession,
    tools: Vec<Value>,
    resources: Vec<Value>,
    prompts: Vec<Value>,
    protocol: String,
    version: String,
}

async fn connect_once(server: &Server) -> Result<Handshake, String> {
    let mut session = Connection::open(server).await?;
    let init = session
        .request(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": {
                    "name": "sarthi-studio",
                    "version": env!("CARGO_PKG_VERSION"),
                },
            }),
        )
        .await?;
    session
        .notify("notifications/initialized", json!({}))
        .await?;
    let listed = session.request("tools/list", json!({})).await?;
    let tools = listed
        .get("tools")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    // Resources and prompts are optional capabilities. Ask only when the
    // server declared them in `initialize`; a server that does not support
    // them must not receive a request it is entitled to reject.
    let resources = if init.pointer("/capabilities/resources").is_some() {
        session
            .request("resources/list", json!({}))
            .await
            .ok()
            .and_then(|listed| listed.get("resources").and_then(Value::as_array).cloned())
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let prompts = if init.pointer("/capabilities/prompts").is_some() {
        session
            .request("prompts/list", json!({}))
            .await
            .ok()
            .and_then(|listed| listed.get("prompts").and_then(Value::as_array).cloned())
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    // The server names its own revision and version; the panel shows both so an
    // upgrade is visible without reading the command line.
    let protocol = init
        .get("protocolVersion")
        .and_then(Value::as_str)
        .unwrap_or(PROTOCOL_VERSION)
        .to_string();
    let version = init
        .get("serverInfo")
        .and_then(|info| info.get("version"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let session = LiveSession::new(server, session, &protocol, &version);
    Ok(Handshake {
        session,
        tools,
        resources,
        prompts,
        protocol,
        version,
    })
}

/// Handshake, then discover tools — a *fresh* session, deliberately: Test, the
/// health probe and a run's discovery all exist to ask what the server offers
/// now. A tool call goes through `connect_pooled` instead, which reuses a warm
/// session. A failed handshake is retried once on a brand-new session — a
/// server can exit while it is still coming up (a lock file, a socket it has
/// not bound yet), and nothing has been called at that point, so the retry
/// cannot duplicate an effect. A `tools/call` is never retried, which is what
/// keeps a side effect from running twice.
async fn connect(server: &Server) -> Result<Handshake, String> {
    let started = Instant::now();
    let handshake = match connect_once(server).await {
        Ok(handshake) => handshake,
        Err(error) => {
            record_log(
                &server.name,
                "client",
                format!("handshake failed: {error} — retrying once"),
            );
            tokio::time::sleep(RECONNECT_DELAY).await;
            match connect_once(server).await {
                Ok(handshake) => handshake,
                Err(second) => {
                    let message = format!("{error} (one retry also failed: {second})");
                    record_log(
                        &server.name,
                        "client",
                        format!("handshake failed again: {second}"),
                    );
                    record_health(
                        &server.name,
                        false,
                        message.clone(),
                        started.elapsed().as_millis() as u64,
                    );
                    return Err(message);
                }
            }
        }
    };
    let elapsed = started.elapsed().as_millis() as u64;
    record_handshake(
        &server.name,
        &handshake.protocol,
        &handshake.version,
        handshake.tools.len(),
    );
    record_health(&server.name, true, String::new(), elapsed);
    record_log(
        &server.name,
        "client",
        format!(
            "connected: {} tools, protocol {}, {} ms",
            handshake.tools.len(),
            handshake.protocol,
            elapsed
        ),
    );
    Ok(handshake)
}

/// The pooled path used by a real tool call: reuse the server's warm session
/// when there is one, and re-read its tool list on that same connection so the
/// argument check still describes the server as it is now. A warm session that
/// stopped answering is closed and replaced by a full handshake. Discovery,
/// Test and the health probe deliberately use `connect` — they exist to ask the
/// server what it offers right now.
async fn connect_pooled(server: &Server) -> Result<Handshake, String> {
    let fingerprint = fingerprint(server);
    let Some(entry) = take_pooled(&server.name, &fingerprint) else {
        return connect(server).await;
    };
    let mut connection = entry.connection;
    let started = Instant::now();
    match connection.request("tools/list", json!({})).await {
        Ok(listed) => {
            let tools = listed
                .get("tools")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let elapsed = started.elapsed().as_millis() as u64;
            record_handshake(&server.name, &entry.protocol, &entry.version, tools.len());
            record_health(&server.name, true, String::new(), elapsed);
            record_log(
                &server.name,
                "client",
                format!(
                    "reused a pooled session: {} tools, protocol {}, {} ms",
                    tools.len(),
                    entry.protocol,
                    elapsed
                ),
            );
            Ok(Handshake {
                session: LiveSession::new(server, connection, &entry.protocol, &entry.version),
                tools,
                resources: Vec::new(),
                prompts: Vec::new(),
                protocol: entry.protocol,
                version: entry.version,
            })
        }
        Err(error) => {
            connection.close().await;
            record_log(
                &server.name,
                "client",
                format!("the pooled session stopped answering ({error}) — opening a new one"),
            );
            connect(server).await
        }
    }
}

/// Discovery output shaped for the panel: names, capped descriptions and the
/// real input schema, which is what makes validation possible later.
fn tools_json(tools: &[Value]) -> Value {
    let rows = tools
        .iter()
        .filter_map(|tool| {
            let name = tool.get("name").and_then(Value::as_str)?;
            Some(json!({
                "name": name,
                "description": cap(
                    tool.get("description").and_then(Value::as_str).unwrap_or(""),
                    DESCRIPTION_CAP,
                ),
                "input_schema": tool.get("inputSchema").cloned().unwrap_or_else(|| json!({})),
            }))
        })
        .collect::<Vec<_>>();
    json!(rows)
}

/// Resources and prompts are metadata only here: listing never executes them.
fn resources_json(resources: &[Value]) -> Value {
    let rows = resources
        .iter()
        .filter_map(|resource| {
            let uri = resource.get("uri").and_then(Value::as_str)?;
            Some(json!({
                "uri": uri,
                "name": resource.get("name").and_then(Value::as_str).unwrap_or(uri),
                "description": cap(
                    resource.get("description").and_then(Value::as_str).unwrap_or(""),
                    DESCRIPTION_CAP,
                ),
                "mime_type": resource.get("mimeType").and_then(Value::as_str).unwrap_or(""),
            }))
        })
        .collect::<Vec<_>>();
    json!(rows)
}

fn prompts_json(prompts: &[Value]) -> Value {
    let rows = prompts
        .iter()
        .filter_map(|prompt| {
            let name = prompt.get("name").and_then(Value::as_str)?;
            let arguments = prompt
                .get("arguments")
                .and_then(Value::as_array)
                .map(|arguments| {
                    arguments
                        .iter()
                        .filter_map(|argument| argument.get("name").and_then(Value::as_str))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            Some(json!({
                "name": name,
                "description": cap(
                    prompt.get("description").and_then(Value::as_str).unwrap_or(""),
                    DESCRIPTION_CAP,
                ),
                "arguments": arguments,
            }))
        })
        .collect::<Vec<_>>();
    json!(rows)
}

/// Tool output becomes model input later; one call must not flood it.
const TOOLS_PER_SERVER: usize = 20;

fn cap(value: &str, limit: usize) -> String {
    if value.chars().count() <= limit {
        return value.to_string();
    }
    value.chars().take(limit).collect()
}

// ---------------------------------------------------------------------------
// Schema validation: refuse a call the server itself would reject

/// A recursive schema (a tree, a linked list) must not cost unbounded work.
const SCHEMA_DEPTH_LIMIT: usize = 16;

fn matches_type(expected: &str, value: &Value) -> bool {
    match expected {
        "string" => value.is_string(),
        "number" => value.is_number(),
        // JSON Schema counts 1.0 as an integer; a model that sends a float for
        // an integer field meant the whole number.
        "integer" => {
            value.as_i64().is_some()
                || value.as_u64().is_some()
                || value.as_f64().is_some_and(|number| number.fract() == 0.0)
        }
        "boolean" => value.is_boolean(),
        "object" => value.is_object(),
        "array" => value.is_array(),
        "null" => value.is_null(),
        // A schema type this client does not model is not a reason to refuse:
        // the server is still the authority on its own tool.
        _ => true,
    }
}

fn argument_label(path: &str) -> String {
    if path.is_empty() {
        "The arguments".to_string()
    } else {
        format!("Argument \"{path}\"")
    }
}

fn child_path(path: &str, name: &str) -> String {
    if path.is_empty() {
        name.to_string()
    } else {
        format!("{path}.{name}")
    }
}

fn index_path(path: &str, index: usize) -> String {
    format!("{path}[{index}]")
}

/// Only document-local references are followed. A remote `$ref` is the
/// server's to resolve, so it accepts the value here.
fn resolve_ref<'a>(root: &'a Value, reference: &str) -> Option<&'a Value> {
    let pointer = reference.strip_prefix('#')?;
    if !pointer.starts_with('/') {
        return None;
    }
    root.pointer(pointer)
}

/// Validate one value against one schema node. The keyword subset is: `type`,
/// `enum`, `const`, `required`, `properties`, `additionalProperties`, `items`,
/// `minItems`/`maxItems`, `uniqueItems`, `minLength`/`maxLength`, `minimum`/
/// `maximum`/`exclusiveMinimum`/`exclusiveMaximum`, `multipleOf`,
/// `minProperties`/`maxProperties`, `allOf`/`anyOf`/`oneOf`/`not` and local
/// `$ref`s. Everything else — `pattern`, `format`, `propertyNames`, remote
/// references — is left to the server, because it is the authority on its own
/// tool: refusing a call a server would have accepted is worse than letting the
/// server reject one with its own message.
fn validate_value(
    root: &Value,
    schema: &Value,
    value: &Value,
    path: &str,
    depth: usize,
) -> Result<(), String> {
    if depth > SCHEMA_DEPTH_LIMIT {
        return Ok(());
    }
    // A boolean schema carries its whole meaning.
    if let Value::Bool(allowed) = schema {
        if *allowed {
            return Ok(());
        }
        let verb = if path.is_empty() { "are" } else { "is" };
        return Err(format!(
            "{} {verb} not accepted by this tool.",
            argument_label(path)
        ));
    }
    let Some(object) = schema.as_object() else {
        // A schema this client cannot model must not refuse a valid call.
        return Ok(());
    };
    if let Some(reference) = object.get("$ref").and_then(Value::as_str) {
        // Sibling keywords next to `$ref` are ignored, as draft-4 reads it.
        if let Some(target) = resolve_ref(root, reference) {
            return validate_value(root, target, value, path, depth + 1);
        }
    }

    if let Some(declared) = object.get("type") {
        let expected = match declared {
            Value::String(name) => vec![name.as_str()],
            Value::Array(names) => names.iter().filter_map(Value::as_str).collect(),
            _ => Vec::new(),
        };
        if !expected.is_empty() && !expected.iter().any(|name| matches_type(name, value)) {
            return Err(format!(
                "{} must be {}.",
                argument_label(path),
                expected.join(" or ")
            ));
        }
    }

    if let Some(options) = object.get("enum").and_then(Value::as_array) {
        if !options.iter().any(|option| option == value) {
            let listed = options
                .iter()
                .take(6)
                .map(Value::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            return Err(format!("{} must be one of {listed}.", argument_label(path)));
        }
    }
    if let Some(constant) = object.get("const") {
        if constant != value {
            return Err(format!("{} must be {constant}.", argument_label(path)));
        }
    }

    if let Some(branches) = object.get("allOf").and_then(Value::as_array) {
        for branch in branches {
            validate_value(root, branch, value, path, depth + 1)?;
        }
    }
    if let Some(branches) = object.get("anyOf").and_then(Value::as_array) {
        if !branches.is_empty()
            && !branches
                .iter()
                .any(|branch| validate_value(root, branch, value, path, depth + 1).is_ok())
        {
            return Err(format!(
                "{} must match one of {} declared forms.",
                argument_label(path),
                branches.len()
            ));
        }
    }
    if let Some(branches) = object.get("oneOf").and_then(Value::as_array) {
        let matched = branches
            .iter()
            .filter(|branch| validate_value(root, branch, value, path, depth + 1).is_ok())
            .count();
        if !branches.is_empty() && matched != 1 {
            return Err(format!(
                "{} must match exactly one of {} declared forms ({matched} matched).",
                argument_label(path),
                branches.len()
            ));
        }
    }
    if let Some(excluded) = object.get("not") {
        if validate_value(root, excluded, value, path, depth + 1).is_ok() {
            return Err(format!(
                "{} uses a form this tool excludes.",
                argument_label(path)
            ));
        }
    }

    if let Some(text) = value.as_str() {
        let length = text.chars().count() as u64;
        if let Some(min) = object.get("minLength").and_then(Value::as_u64) {
            if length < min {
                return Err(format!(
                    "{} must be at least {min} characters.",
                    argument_label(path)
                ));
            }
        }
        if let Some(max) = object.get("maxLength").and_then(Value::as_u64) {
            if length > max {
                return Err(format!(
                    "{} must be at most {max} characters.",
                    argument_label(path)
                ));
            }
        }
    }

    if let Some(number) = value.as_f64() {
        if let Some(min) = object.get("minimum").and_then(Value::as_f64) {
            if number < min {
                return Err(format!("{} must be at least {min}.", argument_label(path)));
            }
        }
        if let Some(max) = object.get("maximum").and_then(Value::as_f64) {
            if number > max {
                return Err(format!("{} must be at most {max}.", argument_label(path)));
            }
        }
        if let Some(min) = object.get("exclusiveMinimum").and_then(Value::as_f64) {
            if number <= min {
                return Err(format!(
                    "{} must be greater than {min}.",
                    argument_label(path)
                ));
            }
        }
        if let Some(max) = object.get("exclusiveMaximum").and_then(Value::as_f64) {
            if number >= max {
                return Err(format!("{} must be less than {max}.", argument_label(path)));
            }
        }
        if let Some(step) = object.get("multipleOf").and_then(Value::as_f64) {
            if step > 0.0 {
                let quotient = number / step;
                if (quotient - quotient.round()).abs() > 1e-9 {
                    return Err(format!(
                        "{} must be a multiple of {step}.",
                        argument_label(path)
                    ));
                }
            }
        }
    }

    if let Some(items) = value.as_array() {
        if let Some(min) = object.get("minItems").and_then(Value::as_u64) {
            if (items.len() as u64) < min {
                return Err(format!(
                    "{} must have at least {min} items.",
                    argument_label(path)
                ));
            }
        }
        if let Some(max) = object.get("maxItems").and_then(Value::as_u64) {
            if (items.len() as u64) > max {
                return Err(format!(
                    "{} must have at most {max} items.",
                    argument_label(path)
                ));
            }
        }
        if object
            .get("uniqueItems")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            for (index, entry) in items.iter().enumerate() {
                if items[..index].contains(entry) {
                    return Err(format!(
                        "{} must not repeat the same item.",
                        argument_label(path)
                    ));
                }
            }
        }
        match object.get("items") {
            // Draft-4 tuple form: one schema per position.
            Some(Value::Array(per_position)) => {
                for (index, entry) in items.iter().enumerate() {
                    if let Some(branch) = per_position.get(index) {
                        validate_value(root, branch, entry, &index_path(path, index), depth + 1)?;
                    }
                }
            }
            Some(branch) => {
                for (index, entry) in items.iter().enumerate() {
                    validate_value(root, branch, entry, &index_path(path, index), depth + 1)?;
                }
            }
            None => {}
        }
    }

    if let Some(members) = value.as_object() {
        let declared = object.get("properties").and_then(Value::as_object);
        if let Some(required) = object.get("required").and_then(Value::as_array) {
            for name in required.iter().filter_map(Value::as_str) {
                if !members.contains_key(name) {
                    return Err(format!(
                        "Missing required argument \"{}\".",
                        child_path(path, name)
                    ));
                }
            }
        }
        if let Some(declared) = declared {
            for (name, member) in members {
                if let Some(property) = declared.get(name) {
                    validate_value(root, property, member, &child_path(path, name), depth + 1)?;
                }
            }
        }
        if let Some(min) = object.get("minProperties").and_then(Value::as_u64) {
            if (members.len() as u64) < min {
                return Err(format!(
                    "{} must name at least {min} fields.",
                    argument_label(path)
                ));
            }
        }
        if let Some(max) = object.get("maxProperties").and_then(Value::as_u64) {
            if (members.len() as u64) > max {
                return Err(format!(
                    "{} must name at most {max} fields.",
                    argument_label(path)
                ));
            }
        }
        // Without a pattern matcher, `additionalProperties: false` alongside
        // `patternProperties` cannot tell a pattern-allowed name from an extra
        // one, so it is left to the server rather than guessing.
        if object.get("patternProperties").is_none() {
            match object.get("additionalProperties") {
                Some(Value::Bool(false)) => {
                    for name in members.keys() {
                        let known = declared.is_some_and(|declared| declared.contains_key(name));
                        if !known {
                            return Err(format!(
                                "Argument \"{}\" is not declared by the tool.",
                                child_path(path, name)
                            ));
                        }
                    }
                }
                Some(extra @ Value::Object(_)) => {
                    for (name, member) in members {
                        let known = declared.is_some_and(|declared| declared.contains_key(name));
                        if !known {
                            validate_value(
                                root,
                                extra,
                                member,
                                &child_path(path, name),
                                depth + 1,
                            )?;
                        }
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
}

/// Check the arguments against the tool's own `inputSchema`. The object shape is
/// required because MCP tools take an argument object; everything below that is
/// `validate_value`'s keyword subset.
/// Shared with extension tools, which enforce their declared `inputSchema` the
/// same way an MCP server's call is checked.
pub(crate) fn validate_arguments(schema: &Value, arguments: &Value) -> Result<(), String> {
    if !arguments.is_object() {
        return Err("Tool arguments must be a JSON object.".to_string());
    }
    validate_value(schema, schema, arguments, "", 0)
}

/// Flatten a `tools/call` result into the text a caller can read, keeping the
/// structured content alongside it for anything richer than text.
fn tool_text(result: &Value) -> String {
    let parts = result
        .get("content")
        .and_then(Value::as_array)
        .map(|content| {
            content
                .iter()
                .filter_map(|part| {
                    if part.get("type").and_then(Value::as_str) == Some("text") {
                        part.get("text").and_then(Value::as_str).map(str::to_string)
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if parts.is_empty() {
        result.to_string()
    } else {
        parts.join("\n")
    }
}

// ---------------------------------------------------------------------------
// One call path for the HTTP route and the agent loop

/// Why a tool call did not happen. The route maps these onto HTTP statuses; an
/// agent step turns them into text the model can read and repair.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CallFailure {
    NotFound(String),
    Disabled(String),
    BadRequest(String),
    Server(String),
}

impl CallFailure {
    pub(crate) fn message(&self) -> &str {
        match self {
            Self::NotFound(message)
            | Self::Disabled(message)
            | Self::BadRequest(message)
            | Self::Server(message) => message,
        }
    }

    fn status(&self) -> StatusCode {
        match self {
            Self::NotFound(_) => StatusCode::NOT_FOUND,
            Self::Disabled(_) => StatusCode::CONFLICT,
            Self::BadRequest(_) => StatusCode::BAD_REQUEST,
            Self::Server(_) => StatusCode::BAD_GATEWAY,
        }
    }
}

/// Call one tool on one registry server: find the server, open a session,
/// check the arguments against the tool's own schema, call it, and record the
/// outcome. Callers ask the permission store first — this function decides
/// whether a call *worked*, never whether it *may happen*, so both the route
/// and an agent step run through exactly the same execution path.
pub(crate) async fn invoke(
    state: &AppState,
    server_name: &str,
    tool: &str,
    arguments: &Value,
) -> Result<Value, CallFailure> {
    if tool.trim().is_empty() {
        return Err(CallFailure::BadRequest("Name a tool to call.".to_string()));
    }
    let servers = read_servers(&registry_path(state));
    let Some(server) = servers.into_iter().find(|entry| entry.name == server_name) else {
        return Err(CallFailure::NotFound(format!(
            "No MCP server named \"{server_name}\"."
        )));
    };
    if !server.enabled {
        return Err(CallFailure::Disabled(format!(
            "MCP server \"{}\" is disabled.",
            server.name
        )));
    }
    // OAuth: a saved token (refreshed first when past its expiry) rides on the
    // connection unless the user has written their own authorization header.
    // A stdio server needs none, which attachable_header refuses directly.
    let mut server = server;
    if let Some(value) = crate::mcp_oauth::attachable_header(state, &server).await {
        server.headers.insert("authorization".to_string(), value);
    }
    let target = tool_target(&server.name, tool);
    let handshake = connect_pooled(&server).await.map_err(CallFailure::Server)?;
    record_log(&server.name, "client", format!("tools/call {target}"));
    let mut session = handshake.session;
    let tools = handshake.tools;
    let Some(discovered) = tools
        .iter()
        .find(|entry| entry.get("name").and_then(Value::as_str) == Some(tool))
    else {
        session.close().await;
        let known = tools
            .iter()
            .filter_map(|entry| entry.get("name").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join(", ");
        return Err(CallFailure::NotFound(format!(
            "{} exposes no tool named \"{tool}\". It lists: {}.",
            server.name,
            if known.is_empty() {
                "nothing"
            } else {
                known.as_str()
            }
        )));
    };
    let schema = discovered
        .get("inputSchema")
        .cloned()
        .unwrap_or_else(|| json!({}));
    // An input schema that is neither an object nor a boolean cannot be read, and
    // guessing at a call is worse than naming the problem.
    if !schema.is_object() && !schema.is_boolean() {
        session.close().await;
        return Err(CallFailure::BadRequest(format!(
            "{} declares an input schema for \"{tool}\" this client cannot read.",
            server.name
        )));
    }
    if let Err(error) = validate_arguments(&schema, arguments) {
        session.close().await;
        return Err(CallFailure::BadRequest(error));
    }
    let outcome = session
        .request(
            "tools/call",
            json!({ "name": tool, "arguments": arguments }),
        )
        .await;
    session.close().await;
    match outcome {
        Ok(result) => {
            permissions::record(
                state,
                PolicyAction::McpTool,
                &target,
                PolicyDecision::Allow,
                permissions::Scope::Always,
                "",
                "MCP tool called",
            );
            let text = tool_text(&result);
            Ok(json!({
                "ok": true,
                "server": server.name,
                "tool": tool,
                "is_error": result.get("isError").and_then(Value::as_bool).unwrap_or(false),
                "text": cap(&text, RESULT_CAP),
                "content": result.get("content").cloned().unwrap_or(Value::Null),
            }))
        }
        Err(error) => {
            permissions::record(
                state,
                PolicyAction::McpTool,
                &target,
                PolicyDecision::Allow,
                permissions::Scope::Always,
                "",
                "MCP tool call failed",
            );
            Err(CallFailure::Server(error))
        }
    }
}

/// The catalogue an agent prompt can carry: enabled servers only, one entry
/// per tool with just what a model needs to choose it. Discovery starts each
/// server once, so an agent run takes this snapshot at run start instead of on
/// every step. A server that cannot be reached is reported, never silently
/// dropped — the model should know a tool it heard about is unavailable.
pub(crate) async fn discover_for_prompt(state: &AppState) -> (Vec<Value>, Vec<String>) {
    let mut tools = Vec::new();
    let mut errors = Vec::new();
    for server in enabled_servers(state) {
        let mut server = server;
        if let Some(value) = crate::mcp_oauth::attachable_header(state, &server).await {
            server.headers.insert("authorization".to_string(), value);
        }
        match connect(&server).await {
            Ok(handshake) => {
                handshake.session.close().await;
                for tool in handshake.tools.iter().take(TOOLS_PER_SERVER) {
                    let Some(name) = tool.get("name").and_then(Value::as_str) else {
                        continue;
                    };
                    let required = tool
                        .get("inputSchema")
                        .and_then(|schema| schema.get("required"))
                        .and_then(Value::as_array)
                        .map(|list| {
                            list.iter()
                                .filter_map(Value::as_str)
                                .map(str::to_string)
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default();
                    tools.push(json!({
                        "server": server.name,
                        "name": name,
                        "description": cap(
                            tool.get("description").and_then(Value::as_str).unwrap_or(""),
                            PROMPT_DESCRIPTION_CAP,
                        ),
                        "required": required,
                    }));
                }
            }
            Err(error) => errors.push(format!("{}: {}", server.name, cap(&error, 200))),
        }
    }
    (tools, errors)
}

// ---------------------------------------------------------------------------
// Routes

pub(crate) fn router(port: u16) -> Router<AppState> {
    let read_only = Router::new()
        .route("/api/mcp", get(list_servers))
        .route("/api/mcp/health", get(health_report))
        .route("/api/mcp/logs", get(server_logs))
        // The browser arrives here from the authorization server's redirect,
        // so it must not be origin-guarded and it must answer HTML.
        .route("/api/mcp/oauth/callback", get(oauth_callback))
        .route("/api/mcp/:name/oauth/status", get(oauth_status));
    let mutations = Router::new()
        .route("/api/mcp/servers", post(save_server))
        .route("/api/mcp/servers/remove", post(remove_server))
        .route("/api/mcp/:name/disconnect", post(disconnect_server))
        .route("/api/mcp/test", post(test_server))
        .route("/api/mcp/call", post(call_tool))
        .route("/api/mcp/health/check", post(check_health))
        .route("/api/mcp/:name/oauth/start", post(oauth_start))
        .route("/api/mcp/:name/oauth/forget", post(oauth_forget))
        .route_layer(axum::middleware::from_fn_with_state(
            crate::workspace::LocalOriginGuard::new(port),
            crate::workspace::guard_local_origin,
        ));
    read_only
        .merge(mutations)
        // The redirect URI names this app's port, so the flow handlers carry it.
        .layer(axum::Extension(port))
}

// ---------------------------------------------------------------------------
// OAuth for remote servers
//
// The sign-in spans two endpoints: /start opens the browser and waits, and
// /oauth/callback (read-only, browser-driven) hands the waiting side its code.
// Tokens never appear here — only booleans and the expiry — because the OS
// credential store keeps the values.

async fn oauth_status(State(state): State<AppState>, Path(name): Path<String>) -> Response {
    let server = read_servers(&registry_path(&state))
        .into_iter()
        .find(|entry| entry.name == name);
    let Some(server) = server else {
        return crate::json_error(StatusCode::NOT_FOUND, format!("Unknown MCP server: {name}"))
            .into_response();
    };
    let remote = !server.url.trim().is_empty();
    let session = crate::mcp_oauth::credentials(&state, &name);
    let (registered, authorized, expires_at, has_refresh) = match &session {
        Some(creds) => (
            creds.registered(),
            creds.authorized(),
            creds.expires_at,
            !creds.refresh_token.trim().is_empty(),
        ),
        None => (false, false, 0.0, false),
    };
    Json(json!({
        "ok": true,
        "name": name,
        "transport": server.transport,
        "url": if remote { server.url.clone() } else { String::new() },
        // A hand-written authorization header overrides anything OAuth does.
        "manual_header": server.headers.contains_key("authorization"),
        "registered": registered,
        "authorized": authorized,
        "expires_at": expires_at,
        "has_refresh": has_refresh,
    }))
    .into_response()
}

async fn oauth_start(
    State(state): State<AppState>,
    axum::Extension(port): axum::Extension<u16>,
    Path(name): Path<String>,
    Json(input): Json<Value>,
) -> Response {
    let server = read_servers(&registry_path(&state))
        .into_iter()
        .find(|entry| entry.name == name);
    let Some(server) = server else {
        return crate::json_error(StatusCode::NOT_FOUND, format!("Unknown MCP server: {name}"))
            .into_response();
    };
    if server.url.trim().is_empty() {
        return crate::json_error(
            StatusCode::BAD_REQUEST,
            "A stdio server is a local program and needs no OAuth sign-in.",
        )
        .into_response();
    }
    if let Err(error) = require_remote_url(&server.url) {
        return crate::json_error(StatusCode::BAD_REQUEST, error).into_response();
    }
    if server.headers.contains_key("authorization") {
        return crate::json_error(
            StatusCode::BAD_REQUEST,
            "This server carries a hand-written authorization header; remove it before signing in.",
        )
        .into_response();
    }
    let approve = input
        .get("approve")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if let Some(response) = crate::permissions::guard_user(
        &state,
        PolicyAction::Network,
        &server.url,
        "",
        approve,
        "sign in to the MCP server",
    ) {
        return response.into_response();
    }
    let flow = match crate::mcp_oauth::prepare(&state, &name, server.url.trim(), port).await {
        Ok(flow) => flow,
        Err(error) => return crate::json_error(StatusCode::BAD_GATEWAY, error).into_response(),
    };
    crate::browser::open_url(&flow.url);
    match crate::mcp_oauth::wait_for_browser(&state, flow.receiver, port).await {
        Ok(renewed) => Json(json!({
            "ok": true,
            "name": name,
            "authorized": renewed.authorized(),
            "expires_at": renewed.expires_at,
            "has_refresh": !renewed.refresh_token.trim().is_empty(),
            "message": "Signed in. The connection carries your OAuth token now.",
        }))
        .into_response(),
        Err(error) => crate::json_error(StatusCode::BAD_GATEWAY, error).into_response(),
    }
}

/// Browser landing page for an OAuth redirect. It only redeems the query
/// against the armed flow — it holds no authority of its own.
async fn oauth_callback(Query(params): Query<HashMap<String, String>>) -> Response {
    let page = crate::mcp_oauth::browser_callback(
        params.get("code").map(String::as_str).unwrap_or(""),
        params.get("state").map(String::as_str).unwrap_or(""),
        params.get("error").map(String::as_str).unwrap_or(""),
    );
    let (status, body) = match page {
        Ok(html) => (StatusCode::OK, html.to_string()),
        Err(message) => (StatusCode::NOT_FOUND, format!("<div>{}</div>", message)),
    };
    Response::builder()
        .status(status)
        .header("content-type", "text/html; charset=utf-8")
        .body(axum::body::Body::from(body))
        .unwrap_or_else(|error| {
            axum::http::Response::builder()
                .status(StatusCode::INTERNAL_SERVER_ERROR)
                .body(axum::body::Body::from(format!(
                    "callback page failed: {error}"
                )))
                .unwrap()
        })
        .into_response()
}

async fn oauth_forget(State(state): State<AppState>, Path(name): Path<String>) -> Response {
    let exists = read_servers(&registry_path(&state))
        .into_iter()
        .any(|entry| entry.name == name);
    if !exists {
        return crate::json_error(StatusCode::NOT_FOUND, format!("Unknown MCP server: {name}"))
            .into_response();
    }
    crate::mcp_oauth::forget(&state, &name);
    crate::permissions::record(
        &state,
        PolicyAction::Network,
        &format!("mcp:{name}"),
        PolicyDecision::Deny,
        crate::permissions::Scope::Session,
        "",
        "OAuth session for the MCP server removed",
    );
    Json(json!({ "ok": true, "name": name, "message": "OAuth session removed." })).into_response()
}

async fn list_servers(State(state): State<AppState>) -> Response {
    let servers = read_servers(&registry_path(&state));
    Json(json!({
        "ok": true,
        "servers": servers.iter().map(server_json).collect::<Vec<_>>(),
        "path": registry_path(&state).to_string_lossy(),
    }))
    .into_response()
}

fn clean_args(input: Option<&Value>) -> Result<Vec<String>, String> {
    match input {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(values)) => values
            .iter()
            .map(|value| {
                value
                    .as_str()
                    .map(str::to_string)
                    .ok_or_else(|| "Every argument must be a string.".to_string())
            })
            .collect(),
        Some(_) => Err("Arguments must be a list of strings.".to_string()),
    }
}

/// Environment handling for a save. An absent (or null) `env` keeps whatever
/// the server already had: the API never returns values, so a client that only
/// edits the command must not silently wipe the saved secrets.
fn merge_env(
    input: Option<&Value>,
    existing: Option<&Server>,
) -> Result<BTreeMap<String, String>, String> {
    match input {
        None | Some(Value::Null) => Ok(existing.map(|entry| entry.env.clone()).unwrap_or_default()),
        Some(Value::Object(values)) => {
            let mut env = BTreeMap::new();
            for (key, value) in values {
                let Some(value) = value.as_str() else {
                    return Err(format!("Environment value for {key} must be a string."));
                };
                if !key
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
                {
                    return Err(format!(
                        "Environment name {key} must be letters, digits, underscore or dot."
                    ));
                }
                env.insert(key.clone(), value.to_string());
            }
            Ok(env)
        }
        Some(_) => Err("Environment must be an object of KEY: value pairs.".to_string()),
    }
}

/// Header values are secrets in exactly the way env values are: an absent
/// `headers` keeps what was saved, so editing a URL cannot silently wipe an
/// authorization token.
fn merge_headers(
    input: Option<&Value>,
    existing: Option<&Server>,
) -> Result<BTreeMap<String, String>, String> {
    match input {
        None | Some(Value::Null) => Ok(existing
            .map(|entry| entry.headers.clone())
            .unwrap_or_default()),
        Some(Value::Object(values)) => {
            let mut headers = BTreeMap::new();
            for (key, value) in values {
                let Some(value) = value.as_str() else {
                    return Err(format!("Header value for {key} must be a string."));
                };
                if key.is_empty()
                    || !key
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
                {
                    return Err(format!(
                        "Header name {key} must be letters, digits, dash, underscore or dot."
                    ));
                }
                if value.contains('\r') || value.contains('\n') {
                    return Err(format!("Header value for {key} must be one line."));
                }
                headers.insert(key.clone(), value.to_string());
            }
            Ok(headers)
        }
        Some(_) => Err("Headers must be an object of NAME: value pairs.".to_string()),
    }
}

async fn save_server(State(state): State<AppState>, Json(input): Json<Value>) -> Response {
    let name = input
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if !valid_name(&name) {
        return crate::json_error(
            StatusCode::BAD_REQUEST,
            "A server name is 1–64 characters: letters, digits, dot, dash or underscore.",
        )
        .into_response();
    }
    let transport = input
        .get("transport")
        .and_then(Value::as_str)
        .unwrap_or("stdio")
        .trim()
        .to_string();
    if !valid_transport(&transport) {
        return crate::json_error(
            StatusCode::BAD_REQUEST,
            "Transport must be stdio, http or sse.",
        )
        .into_response();
    }
    let command = input
        .get("command")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if transport == "stdio" && command.is_empty() {
        return crate::json_error(
            StatusCode::BAD_REQUEST,
            "A stdio server needs a command to run.",
        )
        .into_response();
    }
    let url = input
        .get("url")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if transport != "stdio" {
        if let Some(error) = remote_url_error(&url) {
            return crate::json_error(StatusCode::BAD_REQUEST, error).into_response();
        }
    }
    let args = match clean_args(input.get("args")) {
        Ok(args) => args,
        Err(error) => return crate::json_error(StatusCode::BAD_REQUEST, error).into_response(),
    };
    let path = registry_path(&state);
    let mut servers = read_servers(&path);
    let existing = servers.iter().find(|entry| entry.name == name).cloned();
    let env = match merge_env(input.get("env"), existing.as_ref()) {
        Ok(env) => env,
        Err(error) => return crate::json_error(StatusCode::BAD_REQUEST, error).into_response(),
    };
    let headers = match merge_headers(input.get("headers"), existing.as_ref()) {
        Ok(headers) => headers,
        Err(error) => return crate::json_error(StatusCode::BAD_REQUEST, error).into_response(),
    };
    let enabled = input
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let stdio = transport == "stdio";
    let server = Server {
        name: name.clone(),
        transport,
        command: if stdio { command } else { String::new() },
        args,
        env,
        url: if stdio { String::new() } else { url },
        headers,
        enabled,
    };
    match servers.iter_mut().find(|entry| entry.name == name) {
        Some(existing) => *existing = server.clone(),
        None => servers.push(server.clone()),
    }
    if let Err(error) = write_servers(&path, &servers) {
        return crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, error).into_response();
    }
    // The saved command or URL is what a live session was opened with; drop it
    // so the next call starts from the entry that was just written.
    forget_pooled(&name);
    Json(json!({ "ok": true, "server": server_json(&server) })).into_response()
}

/// `POST /api/mcp/:name/disconnect` — close the warm session for one server
/// without forgetting its settings. Dropping a stdio session kills the child
/// (kill_on_drop) and an SSE reader is aborted; a remote HTTP session just stops
/// being reused. A server that was never contacted is not an error: the answer
/// says `disconnected: false` rather than pretending it closed something.
async fn disconnect_server(State(state): State<AppState>, Path(name): Path<String>) -> Response {
    let known = read_servers(&registry_path(&state))
        .iter()
        .any(|server| server.name == name);
    if !known {
        return crate::json_error(StatusCode::NOT_FOUND, "No such MCP server.");
    }
    let disconnected = forget_pooled(&name);
    Json(json!({ "ok": true, "name": name, "disconnected": disconnected })).into_response()
}

async fn remove_server(State(state): State<AppState>, Json(input): Json<Value>) -> Response {
    let name = input.get("name").and_then(Value::as_str).unwrap_or("");
    let path = registry_path(&state);
    let mut servers = read_servers(&path);
    let before = servers.len();
    let removed_names = servers
        .iter()
        .filter(|server| server.name == name)
        .map(|server| server.name.clone())
        .collect::<Vec<_>>();
    servers.retain(|server| server.name != name);
    let removed = before - servers.len();
    if let Err(error) = write_servers(&path, &servers) {
        return crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, error).into_response();
    }
    for removed_name in removed_names {
        forget_header_secret(&path, &removed_name);
    }
    forget_pooled(name);
    Json(json!({ "ok": true, "removed": removed })).into_response()
}

/// Every route that can start a child process or reach a remote server asks
/// the policy first. Testing a server *is* using it, so it answers to
/// `mcp_tool` on the server name — one rule can keep a server from ever being
/// contacted.
fn gate(state: &AppState, target: &str, approve: bool, detail: &str) -> Option<Response> {
    let verdict = permissions::check(state, PolicyAction::McpTool, target, "");
    match verdict.decision {
        PolicyDecision::Deny => {
            permissions::record(
                state,
                PolicyAction::McpTool,
                target,
                PolicyDecision::Deny,
                verdict.scope,
                "",
                detail,
            );
            Some(
                crate::json_error(
                    StatusCode::FORBIDDEN,
                    format!(
                        "A saved permission rule denies {target}. Change it in Settings → Permissions."
                    ),
                )
                .into_response(),
            )
        }
        PolicyDecision::Ask if !approve => {
            permissions::record(
                state,
                PolicyAction::McpTool,
                target,
                PolicyDecision::Ask,
                verdict.scope,
                "",
                detail,
            );
            Some(
                (
                    StatusCode::CONFLICT,
                    Json(json!({
                        "error": format!("{target} asks for approval before it runs."),
                        "needs_approval": true,
                    })),
                )
                    .into_response(),
            )
        }
        _ => None,
    }
}

async fn test_server(State(state): State<AppState>, Json(input): Json<Value>) -> Response {
    let name = input.get("name").and_then(Value::as_str).unwrap_or("");
    let approve = input
        .get("approve")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let servers = read_servers(&registry_path(&state));
    let Some(server) = servers.iter().find(|server| server.name == name).cloned() else {
        return crate::json_error(
            StatusCode::NOT_FOUND,
            format!("No MCP server named \"{name}\"."),
        )
        .into_response();
    };
    if let Some(response) = gate(&state, &server.name, approve, "MCP server test") {
        return response;
    }
    let handshake = match connect(&server).await {
        Ok(handshake) => handshake,
        Err(error) => {
            return crate::json_error(StatusCode::BAD_GATEWAY, error).into_response();
        }
    };
    let tools = tools_json(&handshake.tools);
    let resources = resources_json(&handshake.resources);
    let prompts = prompts_json(&handshake.prompts);
    handshake.session.close().await;
    Json(json!({
        "ok": true,
        "server": server.name,
        "tools": tools,
        "resources": resources,
        "prompts": prompts,
        "protocol": handshake.protocol,
        "version": handshake.version,
    }))
    .into_response()
}

async fn call_tool(State(state): State<AppState>, Json(input): Json<Value>) -> Response {
    let name = input.get("server").and_then(Value::as_str).unwrap_or("");
    let tool = input.get("tool").and_then(Value::as_str).unwrap_or("");
    let arguments = input.get("arguments").cloned().unwrap_or_else(|| json!({}));
    let approve = input
        .get("approve")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if tool.trim().is_empty() {
        return crate::json_error(StatusCode::BAD_REQUEST, "Name a tool to call.").into_response();
    }
    let servers = read_servers(&registry_path(&state));
    let Some(server) = servers.iter().find(|server| server.name == name).cloned() else {
        return crate::json_error(
            StatusCode::NOT_FOUND,
            format!("No MCP server named \"{name}\"."),
        )
        .into_response();
    };
    if !server.enabled {
        return crate::json_error(
            StatusCode::CONFLICT,
            format!("MCP server \"{}\" is disabled.", server.name),
        )
        .into_response();
    }
    let target = tool_target(&server.name, tool);
    if let Some(response) = gate(&state, &target, approve, "MCP tool call") {
        return response;
    }
    match invoke(&state, &server.name, tool, &arguments).await {
        Ok(payload) => Json(payload).into_response(),
        Err(failure) => {
            crate::json_error(failure.status(), failure.message().to_string()).into_response()
        }
    }
}

/// The state as observed so far. Read-only: it never starts a process, so the
/// panel can poll it freely.
async fn health_report(State(state): State<AppState>) -> Response {
    Json(json!({ "ok": true, "servers": health_rows(&state) })).into_response()
}

/// Captured output for one server. A removed server keeps its last words until
/// the process exits — that is the log a user reads after something went wrong.
async fn server_logs(Query(params): Query<BTreeMap<String, String>>) -> Response {
    let name = params.get("name").cloned().unwrap_or_default();
    if name.is_empty() {
        return crate::json_error(StatusCode::BAD_REQUEST, "Name a server to read its log.")
            .into_response();
    }
    let all = monitor()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let entries = all
        .get(&name)
        .map(|state| state.logs.iter().cloned().collect::<Vec<_>>())
        .unwrap_or_default();
    Json(json!({ "ok": true, "name": name, "entries": entries })).into_response()
}

async fn probe(server: &Server) -> Value {
    match connect(server).await {
        Ok(handshake) => {
            handshake.session.close().await;
            json!({ "name": server.name, "ok": true })
        }
        Err(error) => json!({ "name": server.name, "ok": false, "error": error }),
    }
}

/// A real handshake per server, on request. The click that sends this is the
/// approval, exactly like Test: checking a server *is* starting it, so the
/// policy store is asked first and a saved `deny` skips that server instead of
/// failing the whole sweep.
async fn check_health(State(state): State<AppState>, Json(input): Json<Value>) -> Response {
    let approve = input
        .get("approve")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let wanted = input.get("name").and_then(Value::as_str).unwrap_or("");
    let servers = if wanted.is_empty() {
        enabled_servers(&state)
    } else {
        read_servers(&registry_path(&state))
            .into_iter()
            .filter(|server| server.name == wanted && server.enabled)
            .collect()
    };
    if servers.is_empty() {
        return Json(json!({
            "ok": true,
            "checked": health_rows(&state),
            "results": [],
            "skipped": [],
            "message": if wanted.is_empty() {
                "No enabled MCP servers to check."
            } else {
                "No enabled MCP server by that name."
            },
        }))
        .into_response();
    }
    let mut skipped = Vec::new();
    let mut allowed = Vec::new();
    for server in servers {
        if let Some(response) = gate(&state, &server.name, approve, "MCP health check") {
            if response.status() == StatusCode::FORBIDDEN {
                skipped.push(json!({
                    "name": server.name,
                    "reason": "a saved permission rule denies it",
                }));
                continue;
            }
            return response;
        }
        allowed.push(server);
    }
    let results = join_all(allowed.iter().map(probe)).await;
    Json(json!({
        "ok": true,
        "checked": health_rows(&state),
        "results": results,
        "skipped": skipped,
    }))
    .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server(name: &str) -> Server {
        Server {
            name: name.to_string(),
            transport: "stdio".to_string(),
            command: "true".to_string(),
            args: Vec::new(),
            env: BTreeMap::new(),
            url: String::new(),
            headers: BTreeMap::new(),
            enabled: true,
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sarthi-mcp-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("scratch dir");
        dir.join("mcp.json")
    }

    #[test]
    fn header_values_live_in_the_keychain_not_the_registry() {
        let path = scratch("header-secrets");
        let mut entry = server("headers");
        entry.headers.insert(
            "authorization".to_string(),
            "Bearer super-secret-token".to_string(),
        );
        write_servers(&path, &[entry.clone()]).expect("write registry");

        let raw = fs::read_to_string(&path).expect("read registry");
        assert!(
            !raw.contains("super-secret-token"),
            "the token left the file"
        );
        assert!(
            raw.contains("authorization"),
            "the name stays for the panel"
        );

        let loaded = read_servers(&path);
        assert_eq!(
            loaded[0].headers.get("authorization").map(String::as_str),
            Some("Bearer super-secret-token")
        );

        forget_header_secret(&path, "headers");
        let _ = fs::remove_dir_all(path.parent().expect("scratch parent"));
    }

    #[tokio::test]
    async fn an_overlong_mcp_frame_is_refused_before_it_fills_memory() {
        let input = [b'x'; 64];
        let mut reader = JsonLines::new(&input[..]);
        let error = reader
            .next_line_with_limit(32)
            .await
            .expect_err("a frame past the limit must be refused");
        assert!(error.contains("larger than"), "{error}");
    }

    #[tokio::test]
    async fn mcp_frames_split_across_reads_are_joined() {
        let input = b"{\"id\":1}\n{\"id\":2}\n";
        let mut reader = JsonLines::new(&input[..]);
        assert_eq!(
            reader.next_line().await.unwrap().as_deref(),
            Some("{\"id\":1}")
        );
        assert_eq!(
            reader.next_line().await.unwrap().as_deref(),
            Some("{\"id\":2}")
        );
        assert!(reader.next_line().await.unwrap().is_none());
    }

    #[test]
    fn a_message_is_exactly_one_line() {
        let line = encode(&json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/list" }));
        assert!(line.ends_with('\n'));
        assert_eq!(line.matches('\n').count(), 1);
        let parsed: Value = serde_json::from_str(line.trim()).expect("round trip");
        assert_eq!(parsed["id"], json!(7));
    }

    #[test]
    fn replies_are_matched_by_id_and_other_traffic_is_ignored() {
        let result = json!({ "jsonrpc": "2.0", "id": 4, "result": {"tools": []} });
        assert!(reply_for(&result.to_string(), 5).is_none());
        let notification = json!({ "jsonrpc": "2.0", "method": "notifications/progress" });
        assert!(reply_for(&notification.to_string(), 4).is_none());
        // A server that logs to stdout: not JSON, so not an answer.
        assert!(reply_for("starting up...", 4).is_none());
        match reply_for(&result.to_string(), 4) {
            Some(Ok(value)) => assert_eq!(value["tools"], json!([])),
            other => panic!("expected our result, got {other:?}"),
        }
    }

    #[test]
    fn a_jsonrpc_error_becomes_a_readable_message() {
        let failure = json!({
            "jsonrpc": "2.0", "id": 2, "error": {"code": -32601, "message": "no such tool"}
        });
        match reply_for(&failure.to_string(), 2) {
            Some(Err(message)) => assert!(message.contains("no such tool")),
            other => panic!("expected an error, got {other:?}"),
        }
    }

    #[test]
    fn tool_targets_are_namespaced_by_server() {
        assert_eq!(tool_target("files", "read_file"), "files.read_file");
        assert_eq!(tool_target("a", "b.c"), "a.b.c");
    }

    #[test]
    fn server_names_reject_anything_a_rule_cannot_address() {
        assert!(valid_name("files"));
        assert!(valid_name("my-server_2.local"));
        assert!(!valid_name(""));
        assert!(!valid_name("has space"));
        assert!(!valid_name("slash/name"));
        assert!(!valid_name(&"x".repeat(65)));
    }

    #[test]
    fn registry_round_trips_through_disk() {
        let path = scratch("roundtrip");
        let mut entry = server("files");
        entry.args = vec!["--root".to_string(), ".".to_string()];
        entry.env.insert("TOKEN".to_string(), "secret".to_string());
        entry.enabled = false;
        write_servers(&path, &[entry.clone()]).expect("write");
        assert_eq!(read_servers(&path), vec![entry]);
        let _ = fs::remove_dir_all(path.parent().expect("parent"));
    }

    #[test]
    fn a_broken_registry_reads_as_empty() {
        let path = scratch("broken");
        fs::write(&path, b"{ not json").expect("write");
        assert!(read_servers(&path).is_empty());
        let _ = fs::remove_dir_all(path.parent().expect("parent"));
    }

    #[test]
    fn env_values_never_reach_an_api_response() {
        let mut entry = server("files");
        entry
            .env
            .insert("API_TOKEN".to_string(), "super-secret".to_string());
        let rendered = server_json(&entry).to_string();
        assert!(rendered.contains("API_TOKEN"));
        assert!(!rendered.contains("super-secret"));
    }

    #[test]
    fn saving_without_env_keeps_the_saved_values() {
        let mut existing = server("files");
        existing
            .env
            .insert("TOKEN".to_string(), "secret".to_string());
        assert_eq!(merge_env(None, Some(&existing)), Ok(existing.env.clone()));
        assert_eq!(
            merge_env(Some(&Value::Null), Some(&existing)),
            Ok(existing.env.clone())
        );
        let replaced =
            merge_env(Some(&json!({ "LOG": "debug" })), Some(&existing)).expect("object");
        assert_eq!(replaced.len(), 1);
        assert!(replaced.contains_key("LOG"));
        assert!(merge_env(Some(&json!(["nope"])), None).is_err());
    }

    #[test]
    fn missing_required_arguments_are_named() {
        let schema = json!({
            "type": "object",
            "required": ["path"],
            "properties": { "path": { "type": "string" } }
        });
        assert_eq!(
            validate_arguments(&schema, &json!({})),
            Err("Missing required argument \"path\".".to_string())
        );
        assert_eq!(
            validate_arguments(&schema, &json!({ "path": 3 })),
            Err("Argument \"path\" must be string.".to_string())
        );
        assert!(validate_arguments(&schema, &json!({ "path": "src/main.rs" })).is_ok());
        // Extra arguments are the server's business, not this client's.
        assert!(validate_arguments(&schema, &json!({ "path": "a", "extra": true })).is_ok());
    }

    #[test]
    fn a_tool_without_required_fields_accepts_an_empty_object() {
        let schema = json!({ "type": "object", "properties": {} });
        assert!(validate_arguments(&schema, &json!({})).is_ok());
        assert!(validate_arguments(&schema, &json!([])).is_err());
    }

    #[test]
    fn declared_property_types_and_bounds_are_checked_even_when_optional() {
        let schema = json!({
            "type": "object",
            "properties": {
                "limit": { "type": "integer", "minimum": 1, "maximum": 100 },
                "path": { "type": "string", "minLength": 1, "maxLength": 4 }
            }
        });
        assert_eq!(
            validate_arguments(&schema, &json!({ "limit": "5" })),
            Err("Argument \"limit\" must be integer.".to_string())
        );
        assert_eq!(
            validate_arguments(&schema, &json!({ "limit": 0 })),
            Err("Argument \"limit\" must be at least 1.".to_string())
        );
        assert_eq!(
            validate_arguments(&schema, &json!({ "limit": 101 })),
            Err("Argument \"limit\" must be at most 100.".to_string())
        );
        assert_eq!(
            validate_arguments(&schema, &json!({ "path": "" })),
            Err("Argument \"path\" must be at least 1 characters.".to_string())
        );
        assert_eq!(
            validate_arguments(&schema, &json!({ "path": "abcde" })),
            Err("Argument \"path\" must be at most 4 characters.".to_string())
        );
        // JSON Schema counts a whole-valued float as an integer.
        assert!(validate_arguments(&schema, &json!({ "limit": 2.0 })).is_ok());
        assert!(validate_arguments(&schema, &json!({ "limit": 2, "path": "src" })).is_ok());
    }

    #[test]
    fn nested_objects_and_arrays_are_validated() {
        let schema = json!({
            "type": "object",
            "required": ["options"],
            "properties": {
                "options": {
                    "type": "object",
                    "required": ["timeout"],
                    "properties": { "timeout": { "type": "integer" } },
                    "additionalProperties": false
                },
                "tags": { "type": "array", "items": { "type": "string" }, "maxItems": 2 },
                "codes": { "type": "array", "items": { "type": "string" }, "uniqueItems": true }
            }
        });
        assert_eq!(
            validate_arguments(&schema, &json!({ "options": {} })),
            Err("Missing required argument \"options.timeout\".".to_string())
        );
        assert_eq!(
            validate_arguments(
                &schema,
                &json!({ "options": { "timeout": 1, "extra": true } })
            ),
            Err("Argument \"options.extra\" is not declared by the tool.".to_string())
        );
        assert_eq!(
            validate_arguments(
                &schema,
                &json!({ "options": { "timeout": 1 }, "tags": ["a", 2] })
            ),
            Err("Argument \"tags[1]\" must be string.".to_string())
        );
        assert_eq!(
            validate_arguments(
                &schema,
                &json!({ "options": { "timeout": 1 }, "tags": ["a", "b", "c"] })
            ),
            Err("Argument \"tags\" must have at most 2 items.".to_string())
        );
        assert_eq!(
            validate_arguments(
                &schema,
                &json!({ "options": { "timeout": 1 }, "codes": ["a", "a"] })
            ),
            Err("Argument \"codes\" must not repeat the same item.".to_string())
        );
        assert!(validate_arguments(
            &schema,
            &json!({ "options": { "timeout": 1 }, "tags": ["a"], "codes": ["a", "b"] })
        )
        .is_ok());
    }

    #[test]
    fn choices_and_combinators_are_explained() {
        let schema = json!({
            "type": "object",
            "properties": {
                "mode": { "enum": ["fast", "safe"] },
                "exact": { "const": 7 },
                "either": { "anyOf": [ { "type": "string" }, { "type": "integer" } ] },
                "one": { "oneOf": [ { "type": "number" }, { "type": "integer" } ] },
                "forbidden": { "not": { "type": "null" } }
            }
        });
        assert_eq!(
            validate_arguments(&schema, &json!({ "mode": "turbo" })),
            Err("Argument \"mode\" must be one of \"fast\", \"safe\".".to_string())
        );
        assert_eq!(
            validate_arguments(&schema, &json!({ "exact": 8 })),
            Err("Argument \"exact\" must be 7.".to_string())
        );
        assert_eq!(
            validate_arguments(&schema, &json!({ "either": true })),
            Err("Argument \"either\" must match one of 2 declared forms.".to_string())
        );
        // An integer is also a number, so it matches both branches of `oneOf`.
        assert_eq!(
            validate_arguments(&schema, &json!({ "one": 1 })),
            Err(
                "Argument \"one\" must match exactly one of 2 declared forms (2 matched)."
                    .to_string()
            )
        );
        assert_eq!(
            validate_arguments(&schema, &json!({ "forbidden": null })),
            Err("Argument \"forbidden\" uses a form this tool excludes.".to_string())
        );
        assert!(validate_arguments(
            &schema,
            &json!({ "mode": "safe", "exact": 7, "either": 1, "one": 1.5, "forbidden": "x" })
        )
        .is_ok());
    }

    #[test]
    fn local_refs_resolve_and_a_cycle_stops_at_the_depth_limit() {
        let schema = json!({
            "type": "object",
            "properties": { "options": { "$ref": "#/$defs/options" } },
            "$defs": {
                "options": {
                    "type": "object",
                    "required": ["name"],
                    "properties": { "name": { "type": "string" } }
                }
            }
        });
        assert_eq!(
            validate_arguments(&schema, &json!({ "options": {} })),
            Err("Missing required argument \"options.name\".".to_string())
        );
        assert!(validate_arguments(&schema, &json!({ "options": { "name": "x" } })).is_ok());

        // A self-referential schema must terminate rather than recurse forever.
        let recursive = json!({
            "type": "object",
            "properties": { "child": { "$ref": "#/$defs/node" } },
            "$defs": { "node": {
                "type": "object",
                "properties": { "child": { "$ref": "#/$defs/node" } }
            } }
        });
        let mut value = json!({});
        for _ in 0..40 {
            value = json!({ "child": value });
        }
        assert!(validate_arguments(&recursive, &value).is_ok());

        // A remote reference is the server's to resolve.
        let remote = json!({
            "type": "object",
            "properties": { "x": { "$ref": "https://example.com/schema.json" } }
        });
        assert!(validate_arguments(&remote, &json!({ "x": 1 })).is_ok());
    }

    #[test]
    fn a_boolean_schema_means_everything_or_nothing() {
        assert!(validate_arguments(&json!(true), &json!({ "anything": 1 })).is_ok());
        assert_eq!(
            validate_arguments(&json!(false), &json!({})),
            Err("The arguments are not accepted by this tool.".to_string())
        );
        // A schema this client cannot model accepts the value for the server.
        assert!(validate_arguments(&json!("nope"), &json!({})).is_ok());
    }

    #[test]
    fn tool_text_joins_text_parts_and_falls_back_to_the_raw_result() {
        let with_text = json!({
            "content": [
                { "type": "text", "text": "first" },
                { "type": "image", "data": "..." },
                { "type": "text", "text": "second" }
            ]
        });
        assert_eq!(tool_text(&with_text), "first\nsecond");
        let bare = json!({ "content": [] });
        assert!(tool_text(&bare).contains("content"));
    }

    #[test]
    fn discovery_keeps_schemas_and_caps_descriptions() {
        let tools = vec![json!({
            "name": "read_file",
            "description": "x".repeat(5_000),
            "inputSchema": { "type": "object", "required": ["path"] }
        })];
        let rendered = tools_json(&tools);
        assert_eq!(rendered[0]["name"], json!("read_file"));
        assert_eq!(
            rendered[0]["description"].as_str().unwrap().chars().count(),
            DESCRIPTION_CAP
        );
        assert_eq!(rendered[0]["input_schema"]["required"], json!(["path"]));
    }

    #[test]
    fn health_is_unknown_until_something_answers() {
        let rendered = report_json(&server("never-contacted"), &ServerState::default());
        assert_eq!(rendered["health"], json!("unknown"));
        assert_eq!(rendered["tools"], json!(0));
        assert_eq!(rendered["checked_at"], json!(0));
    }

    #[test]
    fn a_failed_check_keeps_the_reason_it_failed() {
        let name = "health-failed";
        record_health(name, false, "server closed its output".to_string(), 12);
        let all = monitor().lock().expect("monitor");
        let rendered = report_json(&server(name), all.get(name).expect("state"));
        assert_eq!(rendered["health"], json!("unhealthy"));
        assert_eq!(rendered["error"], json!("server closed its output"));
        assert_eq!(rendered["latency_ms"], json!(12));
    }

    #[test]
    fn a_handshake_records_the_version_it_was_given() {
        let name = "versioned";
        record_handshake(name, "2024-11-05", "0.4.1", 3);
        let all = monitor().lock().expect("monitor");
        let rendered = report_json(&server(name), all.get(name).expect("state"));
        assert_eq!(rendered["protocol"], json!("2024-11-05"));
        assert_eq!(rendered["version"], json!("0.4.1"));
        assert_eq!(rendered["tools"], json!(3));
    }

    #[test]
    fn logs_keep_only_the_newest_lines() {
        let name = "log-ring";
        for index in 0..(LOG_LINES + 25) {
            record_log(name, "server", format!("line {index}"));
        }
        let all = monitor().lock().expect("monitor");
        let state = all.get(name).expect("state");
        assert_eq!(state.logs.len(), LOG_LINES);
        assert_eq!(state.logs.front().expect("first").text, "line 25");
        assert_eq!(
            state.logs.back().expect("last").text,
            format!("line {}", LOG_LINES + 24)
        );
    }

    #[test]
    fn an_old_registry_entry_reads_as_a_stdio_server() {
        let parsed: Server = serde_json::from_str(
            r#"{"name":"files","command":"mcp-files","args":[],"enabled":true}"#,
        )
        .expect("old entry");
        assert_eq!(parsed.transport, "stdio");
        assert!(parsed.url.is_empty());
        assert!(parsed.headers.is_empty());
    }

    #[test]
    fn transport_names_are_a_closed_set() {
        assert!(valid_transport("stdio"));
        assert!(valid_transport("http"));
        assert!(valid_transport("sse"));
        assert!(!valid_transport("websocket"));
        assert!(!valid_transport(""));
    }

    #[test]
    fn remote_urls_are_http_and_free_of_whitespace() {
        assert!(valid_url("http://127.0.0.1:8821/mcp"));
        assert!(valid_url("https://example.com/mcp"));
        assert!(!valid_url("ftp://example.com/mcp"));
        assert!(!valid_url("example.com/mcp"));
        assert!(!valid_url("https://"));
        assert!(!valid_url("https://example.com/a b"));
        assert!(!valid_url(&format!(
            "https://example.com/{}",
            "x".repeat(2048)
        )));
    }

    #[test]
    fn plain_http_is_only_for_this_machine() {
        for local in [
            "http://localhost:8821/mcp",
            "http://127.0.0.1:8821/mcp",
            "http://127.5.6.7/mcp",
            "http://[::1]:8821/mcp",
            "http://0.0.0.0:8821/mcp",
        ] {
            assert!(valid_url(local), "{local} is local");
        }
        for remote in [
            "http://example.com/mcp",
            "http://192.168.1.20:8821/mcp",
            "http://mcp.internal/mcp",
            "http://127.evil.com/mcp",
            "http://127.0.0.1.evil.com/mcp",
        ] {
            assert!(!valid_url(remote), "{remote} must not be cleartext");
            assert_eq!(
                remote_url_error(remote),
                Some(
                    "Use https:// for a remote MCP server; plain http:// is only for this machine."
                )
            );
        }
        assert!(valid_url("https://192.168.1.20:8821/mcp"), "TLS is fine");
    }

    #[tokio::test]
    async fn opening_an_insecure_remote_server_is_refused_before_connect() {
        let server = Server {
            name: "remote".to_string(),
            transport: "http".to_string(),
            command: String::new(),
            args: Vec::new(),
            env: BTreeMap::new(),
            url: "http://example.com/mcp".to_string(),
            headers: BTreeMap::new(),
            enabled: true,
        };
        let error = match Connection::open(&server).await {
            Ok(_) => panic!("a cleartext remote server must not open"),
            Err(error) => error,
        };
        assert!(error.contains("https://"), "{error}");
    }

    #[tokio::test]
    async fn a_redirect_to_cleartext_off_loopback_is_refused() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind redirect fixture");
        let address = listener.local_addr().expect("fixture address");
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept fixture request");
            let mut request = [0_u8; 1024];
            let _ = socket.read(&mut request).await;
            let _ = socket
                .write_all(
                    b"HTTP/1.1 302 Found\r\nLocation: http://example.com/mcp\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await;
        });

        let client = reqwest::Client::builder()
            .redirect(safe_redirect_policy())
            .build()
            .expect("client");
        let error = client
            .get(format!("http://{address}/mcp"))
            .send()
            .await
            .expect_err("a redirect to a remote cleartext host must be refused");
        let mut detail = error.to_string();
        let mut source = std::error::Error::source(&error);
        while let Some(inner) = source {
            detail.push_str(": ");
            detail.push_str(&inner.to_string());
            source = std::error::Error::source(inner);
        }
        assert!(detail.contains("https://"), "{detail}");
        server.await.expect("fixture task");
    }

    #[test]
    fn sse_bodies_yield_their_json_payloads() {
        let body = "event: endpoint\ndata: /messages?sessionId=1\n\n\
                    event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}\n\n\
                    : keep-alive\n\n\
                    data: not json\n\n";
        let messages = sse_messages(body);
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0]["id"], json!(1));
    }

    #[test]
    fn sse_data_lines_in_one_event_are_joined() {
        let body = "data: {\"jsonrpc\":\"2.0\",\ndata: \"id\":7,\"result\":[]}\n\n";
        let messages = sse_messages(body);
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0]["id"], json!(7));
    }

    #[test]
    fn an_endpoint_is_resolved_against_the_stream_it_came_from() {
        assert_eq!(
            resolve_endpoint("http://127.0.0.1:8822/sse", "/messages?sessionId=9"),
            "http://127.0.0.1:8822/messages?sessionId=9"
        );
        assert_eq!(
            resolve_endpoint("https://example.com/mcp", "messages"),
            "https://example.com/messages"
        );
        assert_eq!(
            resolve_endpoint("https://example.com/mcp", "https://other.test/x"),
            "https://other.test/x"
        );
    }

    #[test]
    fn header_values_never_reach_an_api_response() {
        let mut entry = server("remote");
        entry.transport = "http".to_string();
        entry.url = "https://example.com/mcp".to_string();
        entry
            .headers
            .insert("Authorization".to_string(), "Bearer secret".to_string());
        let rendered = server_json(&entry).to_string();
        assert!(rendered.contains("Authorization"));
        assert!(!rendered.contains("Bearer secret"));
        assert!(rendered.contains("https://example.com/mcp"));
    }

    #[test]
    fn saving_without_headers_keeps_the_saved_values() {
        let mut existing = server("remote");
        existing
            .headers
            .insert("Authorization".to_string(), "Bearer secret".to_string());
        assert_eq!(
            merge_headers(None, Some(&existing)),
            Ok(existing.headers.clone())
        );
        let replaced =
            merge_headers(Some(&json!({ "X-Trace": "1" })), Some(&existing)).expect("object");
        assert_eq!(replaced.len(), 1);
        assert!(merge_headers(Some(&json!({ "Bad Name": "x" })), None).is_err());
        assert!(merge_headers(Some(&json!(["nope"])), None).is_err());
    }

    #[test]
    fn a_fingerprint_follows_the_settings_it_describes() {
        let base = server("fingerprint");
        let first = fingerprint(&base);
        assert_eq!(first, fingerprint(&base));
        let mut edited = base.clone();
        edited.transport = "http".to_string();
        edited.url = "https://example.com/mcp".to_string();
        assert_ne!(first, fingerprint(&edited));
        let mut new_token = base.clone();
        new_token
            .headers
            .insert("Authorization".to_string(), "Bearer other".to_string());
        assert_ne!(first, fingerprint(&new_token));
    }

    #[test]
    fn a_pooled_session_is_warm_only_inside_its_idle_window() {
        assert!(still_warm(Duration::ZERO));
        assert!(still_warm(POOL_IDLE - Duration::from_secs(1)));
        assert!(!still_warm(POOL_IDLE));
        assert!(!still_warm(POOL_IDLE + Duration::from_secs(60)));
    }

    #[test]
    fn forgetting_an_unpooled_server_is_a_no_op() {
        assert!(!forget_pooled("never-pooled"));
        assert!(!forget_pooled("never-pooled"));
    }

    #[test]
    fn a_long_log_line_is_capped_and_attributed() {
        let name = "log-cap";
        record_log(name, "server", "x".repeat(LOG_LINE_CAP * 3));
        let all = monitor().lock().expect("monitor");
        let line = all.get(name).expect("state").logs.front().expect("line");
        assert_eq!(line.text.chars().count(), LOG_LINE_CAP);
        assert_eq!(line.source, "server");
    }

    // -----------------------------------------------------------------------
    // Supervisor
    // -----------------------------------------------------------------------

    #[derive(Clone, Copy)]
    enum Probe {
        Answers,
        Silent,
        Broken,
    }

    /// A real streamable-HTTP MCP endpoint: handshake, an empty catalogue and a
    /// `ping` whose behaviour the caller chooses. The supervisor is exercised
    /// over a transport it will actually probe, not a stand-in for one.
    async fn mock_mcp(name: &str, probe: Probe) -> Server {
        let app = Router::new().route(
            "/",
            post(move |Json(body): Json<Value>| async move {
                let method = body.get("method").and_then(Value::as_str).unwrap_or("");
                let id = body.get("id").cloned().unwrap_or(Value::Null);
                match method {
                    "ping" => match probe {
                        Probe::Answers => Json(json!({ "jsonrpc": "2.0", "id": id, "result": {} }))
                            .into_response(),
                        Probe::Silent => {
                            tokio::time::sleep(Duration::from_secs(10)).await;
                            Json(json!({ "jsonrpc": "2.0", "id": id, "result": {} }))
                                .into_response()
                        }
                        Probe::Broken => {
                            (StatusCode::INTERNAL_SERVER_ERROR, "this endpoint is down")
                                .into_response()
                        }
                    },
                    "initialize" => Json(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "protocolVersion": "2024-11-05",
                            "serverInfo": { "version": "9.9.9" }
                        }
                    }))
                    .into_response(),
                    "tools/list" => Json(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": { "tools": [] }
                    }))
                    .into_response(),
                    _ => StatusCode::ACCEPTED.into_response(),
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let mut entry = server(name);
        entry.transport = "http".to_string();
        entry.command = String::new();
        entry.url = format!("http://{addr}");
        entry
    }

    /// The pooled entry a finished call leaves behind, with an explicit stamp
    /// so the sweep sees a given amount of idle time without waiting for it.
    fn parked(entry: &Server, handshake: Handshake, last_used: Instant) -> PooledSession {
        PooledSession {
            fingerprint: fingerprint(entry),
            protocol: handshake.protocol,
            version: handshake.version,
            last_used,
            connection: handshake.session.connection.expect("live connection"),
        }
    }

    fn park(entry: &Server, handshake: Handshake, last_used: Instant) {
        pool()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(entry.name.clone(), parked(entry, handshake, last_used));
    }

    fn pooled_stamp(name: &str) -> Option<Instant> {
        pool()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(name)
            .map(|entry| entry.last_used)
    }

    fn last_log(name: &str) -> String {
        let all = monitor().lock().expect("monitor");
        all.get(name)
            .and_then(|state| state.logs.back())
            .map(|line| line.text.clone())
            .unwrap_or_default()
    }

    #[tokio::test]
    async fn the_supervisor_keeps_answering_sessions_and_evicts_wedged_ones() {
        // A 200 ms silence budget: the code path is the boot path, only the
        // clock is shortened so the test does not wait minutes.
        let within = Duration::from_millis(200);

        // 1. An idle session that still answers is handed back untouched,
        //    including its original stamp — a probe must not keep it alive.
        let alive = mock_mcp("supervisor-alive", Probe::Answers).await;
        let handshake = connect_once(&alive).await.expect("handshake");
        assert_eq!(handshake.version, "9.9.9");
        let stamped = Instant::now() - Duration::from_secs(120);
        park(&alive, handshake, stamped);
        supervisor_sweep(within).await;
        assert_eq!(pooled_stamp(&alive.name), Some(stamped), "kept its stamp");

        // 2. A session that stops answering while idle is closed on the timer,
        //    so the next call connects instead of paying the timeout to find out.
        let wedged = mock_mcp("supervisor-wedged", Probe::Silent).await;
        park(
            &wedged,
            connect_once(&wedged).await.expect("handshake"),
            Instant::now() - Duration::from_secs(60),
        );
        supervisor_sweep(within).await;
        assert_eq!(
            pooled_stamp(&wedged.name),
            None,
            "timed-out session evicted"
        );
        let logged = last_log(&wedged.name);
        assert!(logged.contains("stopped answering ping"), "{logged}");

        // 3. A transport answering with an error is gone, and the log says why
        //    rather than pretending the session was merely idle.
        let broken = mock_mcp("supervisor-broken", Probe::Broken).await;
        park(
            &broken,
            connect_once(&broken).await.expect("handshake"),
            Instant::now() - Duration::from_secs(60),
        );
        supervisor_sweep(within).await;
        assert_eq!(pooled_stamp(&broken.name), None, "broken session evicted");
        let logged = last_log(&broken.name);
        assert!(logged.contains("is gone"), "{logged}");
        assert!(logged.contains("500"), "{logged}");

        // A sweep with nothing parked is a no-op, not a panic.
        supervisor_sweep(within).await;
    }

    #[tokio::test]
    async fn a_probe_does_not_replace_a_session_that_reconnected_meanwhile() {
        let entry = mock_mcp("supervisor-race", Probe::Answers).await;
        let probed = parked(
            &entry,
            connect_once(&entry).await.expect("handshake"),
            Instant::now() - Duration::from_secs(120),
        );
        // A call reconnected while the probe was in flight and put a fresher
        // session back; the probe's older copy must lose.
        let fresh = Instant::now();
        park(
            &entry,
            connect_once(&entry).await.expect("handshake"),
            fresh,
        );
        restore_pooled(entry.name.clone(), probed);
        assert_eq!(pooled_stamp(&entry.name), Some(fresh));
        forget_pooled(&entry.name);
    }
    #[tokio::test]
    async fn declared_resources_and_prompts_are_discovered_without_running_them() {
        let app = Router::new().route(
            "/",
            post(|Json(body): Json<Value>| async move {
                let method = body.get("method").and_then(Value::as_str).unwrap_or("");
                let id = body.get("id").cloned().unwrap_or(Value::Null);
                match method {
                    "initialize" => Json(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "protocolVersion": "2024-11-05",
                            "capabilities": { "tools": {}, "resources": {}, "prompts": {} },
                            "serverInfo": { "version": "1.2.3" }
                        }
                    }))
                    .into_response(),
                    "tools/list" => Json(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": { "tools": [] }
                    }))
                    .into_response(),
                    "resources/list" => Json(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "resources": [{
                                "uri": "file:///notes.txt",
                                "name": "notes",
                                "description": "A note",
                                "mimeType": "text/plain"
                            }]
                        }
                    }))
                    .into_response(),
                    "prompts/list" => Json(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "prompts": [{
                                "name": "review",
                                "description": "Review a change",
                                "arguments": [{ "name": "path" }]
                            }]
                        }
                    }))
                    .into_response(),
                    _ => StatusCode::ACCEPTED.into_response(),
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let mut entry = server("resource-discovery");
        entry.transport = "http".to_string();
        entry.command = String::new();
        entry.url = format!("http://{addr}");
        let handshake = connect(&entry).await.expect("handshake");
        assert_eq!(handshake.protocol, "2024-11-05");
        assert_eq!(handshake.resources.len(), 1);
        assert_eq!(handshake.prompts.len(), 1);
        let resources = resources_json(&handshake.resources);
        assert_eq!(resources[0]["uri"], json!("file:///notes.txt"));
        let prompts = prompts_json(&handshake.prompts);
        assert_eq!(prompts[0]["arguments"], json!(["path"]));
        handshake.session.close().await;
    }
}
