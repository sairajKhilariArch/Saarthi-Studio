//! Central integration registry (Phase 23).
//!
//! This module does not replace the provider, MCP, extension, Git or permission
//! systems. It gives them one catalogue and one place to configure the missing
//! outbound connectors: generic REST, GitHub/GitLab/Bitbucket APIs, read-only
//! SQLite, and signed webhooks.
//!
//! Scope is explicit. A connector reports `connected` only after its own real
//! test succeeded and that result is stored. A stored configuration with no
//! test is `configured`; a failed test is `failed`; a missing credential is
//! `auth_required`. PostgreSQL, MySQL and Redis have no driver in this build and
//! are shown as unsupported rather than as working integrations.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path as FsPath, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::body::Bytes;
use axum::extract::{Path as AxumPath, Query as AxumQuery, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::StreamExt;
use reqwest::{Client, Method, Url};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::permissions::{self, Action as PolicyAction};
use crate::{keychain, keychain_location, load_config, now_seconds, open_db, AppState};

const STORE_FILE: &str = "integrations.json";
const MAX_NAME: usize = 80;
const MAX_CONFIG_VALUE: usize = 2048;
const MAX_TOKEN: usize = 4096;
const MAX_EVENTS: usize = 20;
const MAX_RESPONSE_BYTES: usize = 512 * 1024;
const MAX_WEBHOOK_BODY: usize = 64 * 1024;
const WEBHOOK_TOLERANCE_SECONDS: u64 = 300;
const MAX_LOG_ROWS: usize = 500;
const MAX_DELIVERY_ROWS: usize = 200;
const SQLITE_ROW_CAP: usize = 200;
const DEFAULT_TIMEOUT_SECONDS: u64 = 15;

/// Events this build emits. `*` subscribes to every one. A webhook may also be
/// sent a manual event through `/api/integrations/:id/events`.
const EVENT_KINDS: [&str; 9] = [
    "project.created",
    "agent.run.completed",
    "workflow.run.completed",
    "build.failed",
    "release.published",
    "deployment.completed",
    "security.finding",
    "integration.test",
    "*",
];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Integration {
    pub id: String,
    pub name: String,
    pub kind: String,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub config: BTreeMap<String, String>,
    #[serde(default)]
    pub events: Vec<String>,
    #[serde(default)]
    pub created_at: f64,
    #[serde(default)]
    pub updated_at: f64,
}

fn default_enabled() -> bool {
    true
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct StoreFile {
    #[serde(default)]
    integrations: Vec<Integration>,
}

fn approval_from_query(query: &BTreeMap<String, String>) -> bool {
    query
        .get("approve")
        .map(|value| value == "true" || value == "1")
        .unwrap_or(false)
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Secrets {
    #[serde(default)]
    token: String,
    #[serde(default)]
    webhook_secret: String,
}

#[derive(Debug, Clone, Serialize)]
struct Health {
    ok: Option<bool>,
    checked_at: f64,
    latency_ms: u64,
    status_code: Option<i64>,
    error: String,
    detail: String,
    version: String,
}

impl Default for Health {
    fn default() -> Self {
        Self {
            ok: None,
            checked_at: 0.0,
            latency_ms: 0,
            status_code: None,
            error: String::new(),
            detail: String::new(),
            version: String::new(),
        }
    }
}

fn store_path(state: &AppState) -> PathBuf {
    state.config_path.with_file_name(STORE_FILE)
}

fn secret_name(id: &str) -> String {
    format!("integration:{id}")
}

fn location(state: &AppState) -> String {
    keychain_location(&state.config_path)
}

fn read_entries(path: &FsPath) -> Vec<Integration> {
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<StoreFile>(&bytes).ok())
        .map(|file| file.integrations)
        .unwrap_or_default()
}

fn write_entries(path: &FsPath, entries: &[Integration]) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(&StoreFile {
        integrations: entries.to_vec(),
    })
    .map_err(|error| error.to_string())?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let temp = path.with_extension("tmp");
    fs::write(&temp, bytes).map_err(|error| error.to_string())?;
    crate::set_private_permissions(&temp, false).map_err(|error| error.to_string())?;
    fs::rename(&temp, path).map_err(|error| error.to_string())?;
    crate::set_private_permissions(path, false).map_err(|error| error.to_string())
}

fn read_secrets(state: &AppState, id: &str) -> Secrets {
    keychain::read_secret(&location(state), &secret_name(id))
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str::<Secrets>(&raw).ok())
        .unwrap_or_default()
}

fn write_secrets(state: &AppState, id: &str, secrets: &Secrets) -> Result<(), String> {
    if secrets.token.is_empty() && secrets.webhook_secret.is_empty() {
        return keychain::delete_secret(&location(state), &secret_name(id));
    }
    let raw = serde_json::to_string(secrets).map_err(|error| error.to_string())?;
    keychain::write_secret(&location(state), &secret_name(id), &raw)
        .map_err(|error| format!("The credential store refused the integration secret: {error}"))
}

fn forget_secrets(state: &AppState, id: &str) {
    let _ = keychain::delete_secret(&location(state), &secret_name(id));
}

fn clean(value: &str, max: usize) -> String {
    value.trim().chars().take(max).collect()
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

fn slug(value: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in value.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            out.push(c);
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
        if out.len() >= 48 {
            break;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "integration".to_string()
    } else {
        out
    }
}

fn valid_kind(kind: &str) -> bool {
    matches!(
        kind,
        "rest" | "github" | "gitlab" | "bitbucket" | "sqlite" | "webhook"
    )
}

fn kind_label(kind: &str) -> &'static str {
    match kind {
        "rest" => "REST API",
        "github" => "GitHub",
        "gitlab" => "GitLab",
        "bitbucket" => "Bitbucket",
        "sqlite" => "SQLite",
        "webhook" => "Webhook",
        "ai_provider" => "AI provider",
        "local_model" => "Local runtime",
        "mcp" => "MCP server",
        "extension" => "Extension",
        "git_local" => "Local Git",
        _ => "Integration",
    }
}

fn category(kind: &str) -> &'static str {
    match kind {
        "ai_provider" | "local_model" => "AI & models",
        "mcp" | "extension" => "Tools & extensions",
        "git_local" | "github" | "gitlab" | "bitbucket" => "Source & CI",
        "sqlite" => "Data",
        "webhook" => "Events",
        "rest" => "APIs",
        _ => "Other",
    }
}

fn loopback_host(host: &str) -> bool {
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if bare.eq_ignore_ascii_case("localhost") {
        return true;
    }
    match bare.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => ip.is_loopback() || ip.is_unspecified(),
        Ok(std::net::IpAddr::V6(ip)) => ip.is_loopback(),
        Err(_) => false,
    }
}

/// URL policy shared by every outbound connector: HTTPS off-machine, plain HTTP
/// only for this machine, no credentials in the URL, and no control characters.
fn validate_url(raw: &str, allow_query: bool) -> Result<String, String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("Enter an http:// or https:// URL.".to_string());
    }
    if trimmed.len() > 2048 {
        return Err("That URL is longer than 2048 characters.".to_string());
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("A URL cannot contain spaces or control characters.".to_string());
    }
    let parsed = Url::parse(trimmed).map_err(|error| format!("{trimmed} is not a URL: {error}"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("Only http:// and https:// are supported.".to_string());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Credentials belong in the credential field, not in the URL.".to_string());
    }
    if !allow_query && (parsed.query().is_some() || parsed.fragment().is_some()) {
        return Err("A base URL cannot carry a query or fragment; put query parameters in the request path.".to_string());
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| "That URL has no host.".to_string())?;
    if parsed.scheme() == "http" && !loopback_host(host) {
        return Err(format!(
            "{host} is not loopback, so it needs https: a plain-text endpoint would expose credentials."
        ));
    }
    Ok(trimmed.to_string())
}

fn validate_relative_path(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.len() > 1024 {
        return Err("The request path is longer than 1024 characters.".to_string());
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("The request path cannot contain spaces or control characters.".to_string());
    }
    if trimmed.contains("://")
        || trimmed.starts_with("//")
        || trimmed.contains('\\')
        || trimmed.split('/').any(|part| part == "..")
    {
        return Err("The request path must stay relative to the configured base URL.".to_string());
    }
    Ok(trimmed.trim_start_matches('/').to_string())
}

fn config_get(config: &BTreeMap<String, String>, key: &str) -> String {
    config.get(key).cloned().unwrap_or_default()
}

fn set_config(config: &mut BTreeMap<String, String>, key: &str, value: impl Into<String>) {
    let value = value.into();
    if !value.is_empty() {
        config.insert(key.to_string(), value);
    }
}

fn parse_events(value: Option<&Value>) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    let rows = match value {
        None | Some(Value::Null) => return Ok(vec!["*".to_string()]),
        Some(Value::String(raw)) => raw
            .split(',')
            .map(str::trim)
            .filter(|event| !event.is_empty())
            .map(str::to_string)
            .collect::<Vec<_>>(),
        Some(Value::Array(rows)) => rows
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|event| !event.is_empty())
            .map(str::to_string)
            .collect(),
        Some(_) => return Err("Events must be a list or a comma-separated string.".to_string()),
    };
    for event in rows {
        let event = event.to_ascii_lowercase();
        if !EVENT_KINDS.contains(&event.as_str()) {
            return Err(format!(
                "Unknown event \"{event}\". Supported: {}.",
                EVENT_KINDS.join(", ")
            ));
        }
        if !out.contains(&event) {
            out.push(event);
        }
        if out.len() == MAX_EVENTS {
            break;
        }
    }
    if out.is_empty() {
        return Ok(vec!["*".to_string()]);
    }
    Ok(out)
}

fn validate_config(
    kind: &str,
    input: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    for (key, value) in input {
        if !key
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        {
            return Err(format!("Unknown configuration field \"{key}\"."));
        }
        if matches!(
            key.as_str(),
            "token" | "secret" | "password" | "api_key" | "webhook_secret"
        ) {
            return Err(
                "Secrets must be sent in the token or secret field, never in config.".to_string(),
            );
        }
        if value.len() > MAX_CONFIG_VALUE {
            return Err(format!("The value for {key} is too long."));
        }
        if value.chars().any(char::is_control) {
            return Err(format!("The value for {key} contains a control character."));
        }
        if !value.trim().is_empty() {
            out.insert(key.clone(), value.trim().to_string());
        }
    }
    match kind {
        "rest" => {
            let base = validate_url(&config_get(&out, "base_url"), false)?;
            set_config(&mut out, "base_url", base);
            let auth = match config_get(&out, "auth").as_str() {
                "" | "none" => "none".to_string(),
                "bearer" => "bearer".to_string(),
                "header" => "header".to_string(),
                other => return Err(format!("Unknown authentication mode \"{other}\".")),
            };
            set_config(&mut out, "auth", auth);
            if config_get(&out, "auth") == "header" {
                let header = config_get(&out, "header_name");
                if header.is_empty()
                    || !header
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
                {
                    return Err("A custom header needs a valid header name.".to_string());
                }
                set_config(&mut out, "header_name", header);
            } else {
                out.remove("header_name");
            }
            let timeout = config_get(&out, "timeout_seconds")
                .parse::<u64>()
                .unwrap_or(DEFAULT_TIMEOUT_SECONDS)
                .clamp(1, 60);
            set_config(&mut out, "timeout_seconds", timeout.to_string());
            let retries = config_get(&out, "retries")
                .parse::<u8>()
                .unwrap_or(0)
                .min(3);
            set_config(&mut out, "retries", retries.to_string());
            let test_path = validate_relative_path(&config_get(&out, "test_path"))?;
            set_config(&mut out, "test_path", test_path);
        }
        "github" | "gitlab" | "bitbucket" => {
            let default_base = match kind {
                "github" => "https://api.github.com",
                "gitlab" => "https://gitlab.com/api/v4",
                _ => "https://api.bitbucket.org/2.0",
            };
            let base = if config_get(&out, "base_url").is_empty() {
                default_base.to_string()
            } else {
                validate_url(&config_get(&out, "base_url"), false)?
            };
            set_config(&mut out, "base_url", base);
            for field in ["owner", "repo", "project", "workspace"] {
                if let Some(value) = out.get(field).cloned() {
                    if value.len() > 200 || value.chars().any(char::is_whitespace) {
                        return Err(format!(
                            "{field} must be one path component without spaces."
                        ));
                    }
                }
            }
        }
        "sqlite" => {
            let path = config_get(&out, "path");
            if path.is_empty() {
                return Err("Enter the path to a SQLite database file.".to_string());
            }
            if !FsPath::new(&path).is_absolute() {
                return Err("A SQLite connector needs an absolute database path.".to_string());
            }
            set_config(&mut out, "path", path);
        }
        "webhook" => {
            let url = validate_url(&config_get(&out, "url"), true)?;
            set_config(&mut out, "url", url);
        }
        _ => return Err("Unknown integration kind.".to_string()),
    }
    if let Some(expires) = out.get("token_expires_at") {
        if expires.parse::<f64>().is_err() {
            return Err("token_expires_at must be a Unix timestamp.".to_string());
        }
    }
    Ok(out)
}

fn requires_token(kind: &str, config: &BTreeMap<String, String>) -> bool {
    match kind {
        "rest" => config_get(config, "auth") != "none",
        "github" | "gitlab" | "bitbucket" => true,
        "webhook" => false,
        _ => false,
    }
}

fn token_expired(config: &BTreeMap<String, String>) -> bool {
    config
        .get("token_expires_at")
        .and_then(|value| value.parse::<f64>().ok())
        .is_some_and(|expires| expires > 0.0 && expires <= now_seconds())
}

fn status_of(entry: &Integration, secrets: &Secrets, health: Option<&Health>) -> &'static str {
    if !entry.enabled {
        return "disconnected";
    }
    if requires_token(&entry.kind, &entry.config) && secrets.token.is_empty() {
        return "auth_required";
    }
    if token_expired(&entry.config) {
        return "auth_required";
    }
    if entry.kind == "webhook" && secrets.webhook_secret.is_empty() {
        return "auth_required";
    }
    match health.and_then(|row| row.ok) {
        Some(true) => "connected",
        Some(false) => "failed",
        None => "configured",
    }
}

fn capabilities_of(entry: &Integration, secrets: &Secrets) -> Vec<&'static str> {
    match entry.kind.as_str() {
        "rest" => {
            let mut out = vec!["http.request", "http.retry", "http.rate_limit"];
            if config_get(&entry.config, "auth") != "none" && !secrets.token.is_empty() {
                out.push("auth.token");
            }
            out
        }
        "github" | "gitlab" | "bitbucket" => {
            let mut out = vec!["git.profile.read"];
            let has_repo = !config_get(&entry.config, "repo").is_empty()
                || !config_get(&entry.config, "project").is_empty();
            if has_repo {
                out.extend([
                    "git.repo.read",
                    "git.branches.read",
                    "git.commits.read",
                    "git.pulls.read",
                    "git.issues.read",
                    "git.ci.read",
                    "git.releases.read",
                ]);
            }
            if !secrets.token.is_empty() {
                out.push("auth.token");
            }
            out
        }
        "sqlite" => vec![
            "database.schema.read",
            "database.query.read",
            "database.read_only",
        ],
        "webhook" => vec![
            "webhook.outgoing",
            "webhook.incoming",
            "webhook.signature",
            "webhook.retry",
        ],
        _ => Vec::new(),
    }
}

fn operations_of(kind: &str) -> Vec<&'static str> {
    match kind {
        "rest" => vec!["test", "request", "logs"],
        "github" | "gitlab" | "bitbucket" => vec![
            "test",
            "repositories",
            "branches",
            "commits",
            "pulls",
            "issues",
            "ci",
            "releases",
        ],
        "sqlite" => vec!["test", "schema", "query"],
        "webhook" => vec!["test", "emit", "deliveries", "retry"],
        _ => vec!["test", "logs"],
    }
}

fn health_json(health: Option<&Health>) -> Value {
    match health {
        None => json!({
            "status": "unknown",
            "last_checked": null,
            "latency_ms": null,
            "status_code": null,
            "error": "",
            "detail": "",
            "version": "",
        }),
        Some(row) => json!({
            "status": match row.ok { Some(true) => "ok", Some(false) => "failed", None => "unknown" },
            "last_checked": if row.checked_at > 0.0 { Some(row.checked_at) } else { None },
            "latency_ms": row.latency_ms,
            "status_code": row.status_code,
            "error": row.error,
            "detail": row.detail,
            "version": row.version,
        }),
    }
}

fn custom_json(entry: &Integration, secrets: &Secrets, health: Option<&Health>) -> Value {
    let status = status_of(entry, secrets, health);
    let capabilities = capabilities_of(entry, secrets);
    let auth_type = if entry.kind == "webhook" {
        "webhook_secret".to_string()
    } else {
        config_get(&entry.config, "auth")
    };
    json!({
        "id": entry.id,
        "name": entry.name,
        "kind": entry.kind,
        "kind_label": kind_label(&entry.kind),
        "category": category(&entry.kind),
        "source": "custom",
        "editable": true,
        "enabled": entry.enabled,
        "status": status,
        "status_detail": match status {
            "configured" => "Configured, not tested yet.",
            "connected" => "The last real connection test succeeded.",
            "failed" => "The last real connection test failed.",
            "auth_required" => "A credential or a non-expired token is required.",
            "disconnected" => "Disabled by the user.",
            _ => "",
        },
        "auth": {
            "type": auth_type,
            "configured": if entry.kind == "webhook" { !secrets.webhook_secret.is_empty() } else { !secrets.token.is_empty() },
            "expires_at": entry.config.get("token_expires_at").and_then(|v| v.parse::<f64>().ok()),
        },
        "config": entry.config,
        "events": entry.events,
        "capabilities": capabilities,
        "permissions": if entry.kind == "sqlite" { vec!["database_query", "integration_call"] } else { vec!["integration_call"] },
        "operations": operations_of(&entry.kind),
        "health": health_json(health),
        "version": "",
        "inbound_path": if entry.kind == "webhook" { Some(format!("/api/webhooks/{}", entry.id)) } else { None },
        "created_at": entry.created_at,
        "updated_at": entry.updated_at,
    })
}

fn builtin_rows(state: &AppState, health: &BTreeMap<String, Health>) -> Vec<Value> {
    let cfg = load_config(state);
    let mut rows = Vec::new();

    let mut providers: Vec<(String, String, String, String, bool, bool)> = vec![(
        "default".to_string(),
        "Router".to_string(),
        cfg.base_url.clone(),
        cfg.model.clone(),
        !cfg.api_key.trim().is_empty(),
        true,
    )];
    for provider in &cfg.providers {
        providers.push((
            provider.id.clone(),
            provider.name.clone(),
            provider.base_url.clone(),
            provider.model.clone(),
            !provider.api_key.trim().is_empty(),
            false,
        ));
    }
    for (id, name, base_url, model, has_key, legacy) in providers {
        let active = if cfg.active_provider.trim().is_empty() {
            legacy
        } else {
            cfg.active_provider.trim() == id
        };
        rows.push(json!({
            "id": format!("provider:{id}"),
            "name": format!("{name}{}", if active { " · active" } else { "" }),
            "kind": "ai_provider",
            "kind_label": "AI provider",
            "category": "AI & models",
            "source": "builtin",
            "editable": false,
            "enabled": true,
            "status": if has_key || base_url.starts_with("http://127.0.0.1") || base_url.starts_with("http://localhost") { "configured" } else { "auth_required" },
            "status_detail": "Configured endpoint. Use Provider settings to test it; this list does not invent a connection result.",
            "auth": { "type": "api_key", "configured": has_key },
            "config": { "base_url": base_url, "model": model, "legacy": legacy },
            "events": [],
            "capabilities": ["model.catalog", "chat", "streaming", "agent.runs", "usage.tracking"],
            "permissions": ["network"],
            "operations": ["test", "models"],
            "health": health_json(health.get(&format!("provider:{id}"))),
            "version": "",
            "inbound_path": null,
        }));
    }

    rows.push(json!({
        "id": "local-runtime",
        "name": "Local runtime (Ollama or Colibri)",
        "kind": "local_model",
        "kind_label": "Local runtime",
        "category": "AI & models",
        "source": "builtin",
        "editable": false,
        "enabled": true,
        "status": "configured",
        "status_detail": "Configured local endpoint. Open Local AI to check whether Ollama or Colibri is installed and running.",
        "auth": { "type": "none", "configured": true },
        "config": { "base_url": cfg.local_base_url, "selected_model": cfg.local_model, "chat_through_local": cfg.local_chat },
        "events": [],
        "capabilities": ["chat", "streaming", "model.discovery", "model.capabilities", "local.only"],
        "permissions": ["network"],
        "operations": ["status", "models", "capabilities"],
        "health": health_json(health.get("local-runtime")),
        "version": "",
        "inbound_path": null,
    }));

    let mcp_health = crate::mcp::health_rows(state);
    for row in mcp_health {
        let name = row.get("name").and_then(Value::as_str).unwrap_or("");
        let healthy = row
            .get("health")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        let status = match healthy {
            "healthy" => "connected",
            "unhealthy" => "failed",
            _ => "configured",
        };
        rows.push(json!({
            "id": format!("mcp:{name}"),
            "name": name,
            "kind": "mcp",
            "kind_label": "MCP server",
            "category": "Tools & extensions",
            "source": "builtin",
            "editable": false,
            "enabled": row.get("enabled").cloned().unwrap_or(json!(true)),
            "status": if row.get("enabled") == Some(&json!(false)) { "disconnected" } else { status },
            "status_detail": match healthy {
                "healthy" => "The server answered its last real health check.",
                "unhealthy" => "The server failed its last real health check.",
                _ => "Registered, not contacted yet in this session.",
            },
            "auth": { "type": "server", "configured": true },
            "config": { "transport": row.get("protocol").cloned().unwrap_or(json!("")), "tools": row.get("tools").cloned().unwrap_or(json!(0)) },
            "events": [],
            "capabilities": ["mcp.tools", "mcp.health", "mcp.logs", "mcp.server_lifecycle"],
            "permissions": ["mcp_tool"],
            "operations": ["test", "call", "logs", "health"],
            "health": health_json(health.get(&format!("mcp:{name}"))),
            "version": row.get("version").cloned().unwrap_or(json!("")),
            "inbound_path": null,
        }));
    }

    for extension in crate::extensions::summaries(state) {
        let valid = extension.get("valid").cloned().unwrap_or(json!(false));
        let compatible = extension.get("compatible").cloned().unwrap_or(json!(false));
        let status = if valid != json!(true) {
            "failed"
        } else if compatible != json!(true) {
            "unsupported"
        } else {
            "installed"
        };
        let id = extension.get("id").and_then(Value::as_str).unwrap_or("");
        rows.push(json!({
            "id": format!("extension:{id}"),
            "name": extension.get("name").cloned().unwrap_or(json!(id)),
            "kind": "extension",
            "kind_label": "Extension",
            "category": "Tools & extensions",
            "source": "builtin",
            "editable": false,
            "enabled": true,
            "status": status,
            "status_detail": match status {
                "installed" => "Installed and compatible with this build.",
                "unsupported" => "Installed, but it requires a newer Studio or an unavailable capability.",
                _ => "The manifest is invalid; see Extensions for the exact error.",
            },
            "auth": { "type": "none", "configured": true },
            "config": {
                "version": extension.get("version").cloned().unwrap_or(json!("")),
                "runtime": extension.get("runtime").cloned().unwrap_or(json!("")),
                "permissions": extension.get("permissions").cloned().unwrap_or(json!([])),
            },
            "events": [],
            "capabilities": ["extension.tools", "extension.panels", "extension.providers"],
            "permissions": extension.get("permissions").cloned().unwrap_or(json!([])),
            "operations": ["inspect", "run"],
            "health": health_json(health.get(&format!("extension:{id}"))),
            "version": extension.get("version").cloned().unwrap_or(json!("")),
            "inbound_path": null,
        }));
    }

    if let Some(root) = state.workspace.current_root() {
        let is_git = root.join(".git").is_dir();
        rows.push(json!({
            "id": "git-local",
            "name": format!("Local Git · {}", root.file_name().and_then(|n| n.to_str()).unwrap_or("workspace")),
            "kind": "git_local",
            "kind_label": "Local Git",
            "category": "Source & CI",
            "source": "builtin",
            "editable": false,
            "enabled": true,
            "status": if is_git { "configured" } else { "unsupported" },
            "status_detail": if is_git { "A Git worktree is open. Git operations use the existing guarded routes; no server connection is implied." } else { "The open folder is not a Git worktree." },
            "auth": { "type": "local", "configured": true },
            "config": { "path": root.display().to_string() },
            "events": [],
            "capabilities": if is_git { vec!["git.status", "git.diff", "git.commit", "git.branch", "git.remote", "git.log"] } else { vec![] },
            "permissions": ["git"],
            "operations": ["status", "diff", "commit", "branch", "remote"],
            "health": health_json(health.get("git-local")),
            "version": "",
            "inbound_path": null,
        }));
    }
    rows
}

fn catalog() -> Value {
    json!([
        {"kind":"rest","name":"Custom REST API","category":"APIs","supported":true,"description":"Call an HTTPS REST endpoint with a token, bounded timeouts, retries and response validation."},
        {"kind":"github","name":"GitHub","category":"Source & CI","supported":true,"description":"Connect with a personal access token for repository, issue, pull request and Actions read operations."},
        {"kind":"gitlab","name":"GitLab","category":"Source & CI","supported":true,"description":"Connect with a personal or project access token for repository, issue, merge request and pipeline reads."},
        {"kind":"bitbucket","name":"Bitbucket","category":"Source & CI","supported":true,"description":"Connect with an access token for repository, issue, pull request and pipeline reads."},
        {"kind":"sqlite","name":"SQLite","category":"Data","supported":true,"description":"Open an existing database read-only, inspect its schema and run bounded SELECT/PRAGMA queries."},
        {"kind":"webhook","name":"Signed webhook","category":"Events","supported":true,"description":"Deliver selected Studio events with HMAC-SHA256 signatures, retries and delivery history; receive signed events too."},
        {"kind":"postgres","name":"PostgreSQL","category":"Data","supported":false,"reason":"No PostgreSQL driver is compiled into this build. Use a REST gateway if one is available."},
        {"kind":"mysql","name":"MySQL","category":"Data","supported":false,"reason":"No MySQL driver is compiled into this build."},
        {"kind":"redis","name":"Redis","category":"Data","supported":false,"reason":"No Redis driver is compiled into this build."},
        {"kind":"vscode","name":"VS Code bridge","category":"Editors","supported":false,"reason":"The VS Code extension is a separate webview client. It is detected only when that extension is running; this build does not claim a connection without it."}
    ])
}

fn summary(rows: &[Value]) -> Value {
    let mut counts = BTreeMap::new();
    for row in rows {
        let status = row
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        *counts.entry(status.to_string()).or_insert(0u64) += 1;
    }
    json!({
        "total": rows.len(),
        "connected": counts.get("connected").copied().unwrap_or(0),
        "configured": counts.get("configured").copied().unwrap_or(0),
        "failed": counts.get("failed").copied().unwrap_or(0),
        "auth_required": counts.get("auth_required").copied().unwrap_or(0),
        "disconnected": counts.get("disconnected").copied().unwrap_or(0),
        "installed": counts.get("installed").copied().unwrap_or(0),
        "unsupported": counts.get("unsupported").copied().unwrap_or(0),
        "statuses": counts,
    })
}

pub(crate) fn initialize(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS integration_health (
            integration TEXT PRIMARY KEY,
            checked_at REAL NOT NULL,
            ok INTEGER NOT NULL,
            latency_ms INTEGER NOT NULL DEFAULT 0,
            status_code INTEGER,
            error TEXT NOT NULL DEFAULT '',
            detail TEXT NOT NULL DEFAULT '',
            version TEXT NOT NULL DEFAULT ''
        );
        CREATE TABLE IF NOT EXISTS integration_logs (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            integration TEXT NOT NULL,
            at REAL NOT NULL,
            operation TEXT NOT NULL,
            method TEXT NOT NULL DEFAULT '',
            status_code INTEGER,
            ok INTEGER NOT NULL,
            latency_ms INTEGER NOT NULL DEFAULT 0,
            error TEXT NOT NULL DEFAULT ''
        );
        CREATE INDEX IF NOT EXISTS integration_logs_integration
            ON integration_logs(integration, at DESC);
        CREATE TABLE IF NOT EXISTS integration_events (
            id TEXT PRIMARY KEY,
            integration TEXT NOT NULL DEFAULT '',
            direction TEXT NOT NULL,
            kind TEXT NOT NULL,
            at REAL NOT NULL,
            payload TEXT NOT NULL DEFAULT '{}'
        );
        CREATE INDEX IF NOT EXISTS integration_events_at
            ON integration_events(at DESC);
        CREATE TABLE IF NOT EXISTS integration_deliveries (
            id TEXT PRIMARY KEY,
            event_id TEXT NOT NULL,
            integration TEXT NOT NULL,
            kind TEXT NOT NULL,
            at REAL NOT NULL,
            attempts INTEGER NOT NULL DEFAULT 0,
            status_code INTEGER,
            ok INTEGER NOT NULL DEFAULT 0,
            error TEXT NOT NULL DEFAULT '',
            updated_at REAL NOT NULL
        );
        CREATE INDEX IF NOT EXISTS integration_deliveries_integration
            ON integration_deliveries(integration, at DESC);
        CREATE TABLE IF NOT EXISTS integration_incoming (
            integration TEXT NOT NULL,
            delivery_id TEXT NOT NULL,
            received_at REAL NOT NULL,
            PRIMARY KEY(integration, delivery_id)
        );",
    )
}

fn health_map(state: &AppState) -> BTreeMap<String, Health> {
    let Ok(conn) = open_db(&state.database_path) else {
        return BTreeMap::new();
    };
    let _ = initialize(&conn);
    let Ok(mut stmt) = conn.prepare(
        "SELECT integration, checked_at, ok, latency_ms, status_code, error, detail, version \
         FROM integration_health",
    ) else {
        return BTreeMap::new();
    };
    stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            Health {
                ok: Some(row.get::<_, i64>(2)? != 0),
                checked_at: row.get(1)?,
                latency_ms: row.get::<_, i64>(3)?.max(0) as u64,
                status_code: row.get(4)?,
                error: row.get(5)?,
                detail: row.get(6)?,
                version: row.get(7)?,
            },
        ))
    })
    .map(|rows| rows.filter_map(Result::ok).collect())
    .unwrap_or_default()
}

fn record_health(state: &AppState, id: &str, health: &Health) {
    let _ = open_db(&state.database_path).and_then(|conn| {
        initialize(&conn)?;
        conn.execute(
            "INSERT INTO integration_health(integration,checked_at,ok,latency_ms,status_code,error,detail,version) \
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8) \
             ON CONFLICT(integration) DO UPDATE SET checked_at=excluded.checked_at, ok=excluded.ok, \
             latency_ms=excluded.latency_ms, status_code=excluded.status_code, error=excluded.error, \
             detail=excluded.detail, version=excluded.version",
            params![
                id,
                health.checked_at,
                if health.ok.unwrap_or(false) { 1i64 } else { 0i64 },
                health.latency_ms as i64,
                health.status_code,
                health.error.chars().take(1000).collect::<String>(),
                health.detail.chars().take(1000).collect::<String>(),
                health.version.chars().take(200).collect::<String>(),
            ],
        )
    });
}

#[allow(clippy::too_many_arguments)]
fn record_log(
    state: &AppState,
    id: &str,
    operation: &str,
    method: &str,
    status_code: Option<i64>,
    ok: bool,
    latency_ms: u64,
    error: &str,
) {
    let _ = open_db(&state.database_path).and_then(|conn| {
        initialize(&conn)?;
        conn.execute(
            "INSERT INTO integration_logs(integration,at,operation,method,status_code,ok,latency_ms,error) \
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
            params![
                id,
                now_seconds(),
                operation.chars().take(80).collect::<String>(),
                method.chars().take(16).collect::<String>(),
                status_code,
                if ok { 1i64 } else { 0i64 },
                latency_ms as i64,
                error.chars().take(1000).collect::<String>(),
            ],
        )
    });
}

fn entry_for(state: &AppState, id: &str) -> Option<Integration> {
    read_entries(&store_path(state))
        .into_iter()
        .find(|entry| entry.id == id)
}

fn builtin_kind(id: &str) -> Option<&'static str> {
    if id == "local-runtime" {
        Some("local_model")
    } else if id == "git-local" {
        Some("git_local")
    } else if id.starts_with("provider:") {
        Some("ai_provider")
    } else if id.starts_with("mcp:") {
        Some("mcp")
    } else if id.starts_with("extension:") {
        Some("extension")
    } else {
        None
    }
}

pub(crate) fn router(port: u16) -> Router<AppState> {
    let read = Router::new()
        .route("/api/integrations", get(list))
        .route("/api/integrations/events", get(events_route))
        .route("/api/integrations/logs", get(logs_route))
        .route("/api/integrations/:id", get(detail))
        .route("/api/integrations/:id/capabilities", get(capabilities))
        .route("/api/integrations/:id/deliveries", get(deliveries_route))
        .route("/api/webhooks/:id", post(incoming_webhook));
    let mutations = Router::new()
        .route("/api/integrations", post(save))
        .route("/api/integrations/:id/enable", post(set_enabled))
        .route("/api/integrations/:id/remove", post(remove))
        .route("/api/integrations/:id/token/forget", post(forget_token))
        .route("/api/integrations/:id/secret/forget", post(forget_secret))
        .route("/api/integrations/:id/test", post(test))
        .route("/api/integrations/:id/request", post(request))
        .route("/api/integrations/:id/git/repos", get(git_repos))
        .route("/api/integrations/:id/git/:operation", get(git_operation))
        .route("/api/integrations/:id/sqlite/schema", get(sqlite_schema))
        .route(
            "/api/integrations/:id/sqlite/query",
            post(sqlite_query_route),
        )
        .route("/api/integrations/:id/webhook/test", post(webhook_test))
        .route("/api/integrations/:id/events", post(emit_event))
        .route(
            "/api/integrations/:id/retry/:delivery",
            post(retry_delivery),
        )
        .route_layer(axum::middleware::from_fn_with_state(
            crate::workspace::LocalOriginGuard::new(port),
            crate::workspace::guard_local_origin,
        ));
    read.merge(mutations)
}

async fn list(State(state): State<AppState>) -> Response {
    let health = health_map(&state);
    let entries = read_entries(&store_path(&state));
    let mut rows = entries
        .iter()
        .map(|entry| {
            let secrets = read_secrets(&state, &entry.id);
            custom_json(entry, &secrets, health.get(&entry.id))
        })
        .collect::<Vec<_>>();
    rows.extend(builtin_rows(&state, &health));
    Json(json!({
        "ok": true,
        "integrations": rows,
        "summary": summary(&rows),
        "catalog": catalog(),
        "credentials": { "store": keychain::current_mode().as_str() },
        "events": EVENT_KINDS,
    }))
    .into_response()
}

async fn detail(State(state): State<AppState>, AxumPath(id): AxumPath<String>) -> Response {
    if let Some(entry) = entry_for(&state, &id) {
        let secrets = read_secrets(&state, &id);
        let health = health_map(&state);
        return Json(json!({
            "ok": true,
            "integration": custom_json(&entry, &secrets, health.get(&id)),
            "logs": recent_logs(&state, Some(&id), 50),
        }))
        .into_response();
    }
    if let Some(kind) = builtin_kind(&id) {
        let empty = json!({
            "id": id,
            "kind": kind,
            "source": "builtin",
            "editable": false,
        });
        return Json(
            json!({ "ok": true, "integration": empty, "logs": recent_logs(&state, Some(&id), 50) }),
        )
        .into_response();
    }
    crate::json_error(StatusCode::NOT_FOUND, "No such integration.").into_response()
}

async fn capabilities(State(state): State<AppState>, AxumPath(id): AxumPath<String>) -> Response {
    if let Some(entry) = entry_for(&state, &id) {
        let secrets = read_secrets(&state, &id);
        return Json(json!({
            "ok": true,
            "id": id,
            "kind": entry.kind,
            "capabilities": capabilities_of(&entry, &secrets),
            "operations": operations_of(&entry.kind),
        }))
        .into_response();
    }
    if let Some(kind) = builtin_kind(&id) {
        let caps = match kind {
            "ai_provider" => vec![
                "model.catalog",
                "chat",
                "streaming",
                "agent.runs",
                "usage.tracking",
            ],
            "local_model" => vec![
                "chat",
                "streaming",
                "model.discovery",
                "model.capabilities",
                "local.only",
            ],
            "mcp" => vec![
                "mcp.tools",
                "mcp.health",
                "mcp.logs",
                "mcp.server_lifecycle",
            ],
            "extension" => vec!["extension.tools", "extension.panels", "extension.providers"],
            "git_local" => vec![
                "git.status",
                "git.diff",
                "git.commit",
                "git.branch",
                "git.remote",
                "git.log",
            ],
            _ => Vec::new(),
        };
        return Json(json!({ "ok": true, "id": id, "kind": kind, "capabilities": caps }))
            .into_response();
    }
    crate::json_error(StatusCode::NOT_FOUND, "No such integration.").into_response()
}

async fn save(State(state): State<AppState>, Json(input): Json<Value>) -> Response {
    let approve = input
        .get("approve")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if let Some(response) = permissions::guard_user(
        &state,
        PolicyAction::Settings,
        "integrations",
        "",
        approve,
        "change integration configuration",
    ) {
        return response;
    }
    let name = clean(
        input.get("name").and_then(Value::as_str).unwrap_or(""),
        MAX_NAME,
    );
    if name.is_empty() {
        return crate::json_error(StatusCode::BAD_REQUEST, "Name the integration.").into_response();
    }
    let kind = input
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if !valid_kind(&kind) {
        return crate::json_error(
            StatusCode::BAD_REQUEST,
            "Kind must be rest, github, gitlab, bitbucket, sqlite or webhook.",
        )
        .into_response();
    }
    let config_input = input
        .get("config")
        .and_then(Value::as_object)
        .map(|object| {
            object
                .iter()
                .filter_map(|(key, value)| {
                    value.as_str().map(|text| (key.clone(), text.to_string()))
                })
                .collect::<BTreeMap<_, _>>()
        })
        .unwrap_or_default();
    let config = match validate_config(&kind, &config_input) {
        Ok(config) => config,
        Err(error) => return crate::json_error(StatusCode::BAD_REQUEST, error).into_response(),
    };
    let events = match parse_events(input.get("events")) {
        Ok(events) => events,
        Err(error) => return crate::json_error(StatusCode::BAD_REQUEST, error).into_response(),
    };
    let requested_id = input
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let path = store_path(&state);
    let mut entries = read_entries(&path);
    let existing_index = if requested_id.is_empty() {
        None
    } else {
        entries.iter().position(|entry| entry.id == requested_id)
    };
    if !requested_id.is_empty() && !valid_id(&requested_id) {
        return crate::json_error(StatusCode::BAD_REQUEST, "That integration id is invalid.")
            .into_response();
    }
    if !requested_id.is_empty() && existing_index.is_none() {
        return crate::json_error(StatusCode::NOT_FOUND, "No such integration to update.")
            .into_response();
    }
    let id = match existing_index {
        Some(index) => entries[index].id.clone(),
        None => {
            let base = slug(&name);
            let mut candidate = base.clone();
            let mut n = 2;
            while entries.iter().any(|entry| entry.id == candidate) {
                candidate = format!("{base}-{n}");
                n += 1;
            }
            candidate
        }
    };
    if builtin_kind(&id).is_some() {
        return crate::json_error(
            StatusCode::BAD_REQUEST,
            "Built-in integrations cannot be edited here.",
        )
        .into_response();
    }
    let mut secrets = read_secrets(&state, &id);
    let mut secret_changed = false;
    if let Some(token) = input.get("token").and_then(Value::as_str) {
        let token = token.trim().to_string();
        if token.len() > MAX_TOKEN {
            return crate::json_error(StatusCode::BAD_REQUEST, "The token is too long.")
                .into_response();
        }
        if !token.is_empty() && token != secrets.token {
            secrets.token = token;
            secret_changed = true;
        }
    }
    if let Some(secret) = input.get("webhook_secret").and_then(Value::as_str) {
        let secret = secret.trim().to_string();
        if secret.len() > MAX_TOKEN {
            return crate::json_error(StatusCode::BAD_REQUEST, "The webhook secret is too long.")
                .into_response();
        }
        if !secret.is_empty() && secret != secrets.webhook_secret {
            secrets.webhook_secret = secret;
            secret_changed = true;
        }
    }
    if input.get("clear_token").and_then(Value::as_bool) == Some(true) {
        secrets.token.clear();
        secret_changed = true;
    }
    if input.get("clear_webhook_secret").and_then(Value::as_bool) == Some(true) {
        secrets.webhook_secret.clear();
        secret_changed = true;
    }
    if secret_changed {
        if let Err(error) = write_secrets(&state, &id, &secrets) {
            return crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, error).into_response();
        }
    }
    let now = now_seconds();
    let enabled = input
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let entry = Integration {
        id: id.clone(),
        name,
        kind,
        enabled,
        config,
        events,
        created_at: existing_index
            .map(|index| entries[index].created_at)
            .unwrap_or(now),
        updated_at: now,
    };
    match existing_index {
        Some(index) => entries[index] = entry.clone(),
        None => entries.push(entry.clone()),
    }
    if let Err(error) = write_entries(&path, &entries) {
        return crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, error).into_response();
    }
    let health = health_map(&state);
    Json(json!({
        "ok": true,
        "integration": custom_json(&entry, &secrets, health.get(&id)),
    }))
    .into_response()
}

async fn set_enabled(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(input): Json<Value>,
) -> Response {
    if let Some(response) = permissions::guard_user(
        &state,
        PolicyAction::Settings,
        "integrations",
        "",
        input
            .get("approve")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        "enable or disable an integration",
    ) {
        return response;
    }
    let path = store_path(&state);
    let mut entries = read_entries(&path);
    let Some(index) = entries.iter().position(|entry| entry.id == id) else {
        return crate::json_error(StatusCode::NOT_FOUND, "No such integration.").into_response();
    };
    let enabled = input
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    entries[index].enabled = enabled;
    entries[index].updated_at = now_seconds();
    if let Err(error) = write_entries(&path, &entries) {
        return crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, error).into_response();
    }
    let secrets = read_secrets(&state, &id);
    Json(json!({ "ok": true, "integration": custom_json(&entries[index], &secrets, health_map(&state).get(&id)) })).into_response()
}

async fn remove(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(input): Json<Value>,
) -> Response {
    if let Some(response) = permissions::guard_user(
        &state,
        PolicyAction::Settings,
        "integrations",
        "",
        input
            .get("approve")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        "remove an integration",
    ) {
        return response;
    }
    let path = store_path(&state);
    let mut entries = read_entries(&path);
    let before = entries.len();
    entries.retain(|entry| entry.id != id);
    if entries.len() == before {
        return crate::json_error(StatusCode::NOT_FOUND, "No such integration.").into_response();
    }
    if let Err(error) = write_entries(&path, &entries) {
        return crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, error).into_response();
    }
    forget_secrets(&state, &id);
    record_log(&state, &id, "remove", "", None, true, 0, "");
    Json(json!({ "ok": true, "removed": 1 })).into_response()
}

async fn forget_secret(State(state): State<AppState>, AxumPath(id): AxumPath<String>) -> Response {
    let Some(entry) = entry_for(&state, &id) else {
        return crate::json_error(StatusCode::NOT_FOUND, "No such integration.").into_response();
    };
    if entry.kind != "webhook" {
        return crate::json_error(
            StatusCode::BAD_REQUEST,
            "This integration has no signing secret.",
        )
        .into_response();
    }
    let mut secrets = read_secrets(&state, &id);
    secrets.webhook_secret.clear();
    if let Err(error) = write_secrets(&state, &id, &secrets) {
        return crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, error).into_response();
    }
    Json(json!({ "ok": true, "secret_configured": false })).into_response()
}

async fn forget_token(State(state): State<AppState>, AxumPath(id): AxumPath<String>) -> Response {
    let Some(_) = entry_for(&state, &id) else {
        return crate::json_error(StatusCode::NOT_FOUND, "No such integration.").into_response();
    };
    let mut secrets = read_secrets(&state, &id);
    secrets.token.clear();
    if let Err(error) = write_secrets(&state, &id, &secrets) {
        return crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, error).into_response();
    }
    Json(json!({ "ok": true, "token_configured": false })).into_response()
}

async fn deliveries_route(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    if entry_for(&state, &id).is_none() {
        return crate::json_error(StatusCode::NOT_FOUND, "No such integration.").into_response();
    }
    let Ok(conn) = open_db(&state.database_path) else {
        return crate::json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "The database is unavailable.",
        )
        .into_response();
    };
    let _ = initialize(&conn);
    let mut stmt = match conn.prepare(
        "SELECT id, event_id, kind, at, attempts, status_code, ok, error, updated_at \
         FROM integration_deliveries WHERE integration=?1 ORDER BY at DESC LIMIT ?2",
    ) {
        Ok(stmt) => stmt,
        Err(error) => {
            return crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
                .into_response()
        }
    };
    let rows = stmt
        .query_map(params![id, MAX_DELIVERY_ROWS as i64], |row| {
            Ok(json!({
                "id": row.get::<_, String>(0)?,
                "event_id": row.get::<_, String>(1)?,
                "kind": row.get::<_, String>(2)?,
                "at": row.get::<_, f64>(3)?,
                "attempts": row.get::<_, i64>(4)?,
                "status_code": row.get::<_, Option<i64>>(5)?,
                "ok": row.get::<_, i64>(6)? != 0,
                "error": row.get::<_, String>(7)?,
                "updated_at": row.get::<_, f64>(8)?,
            }))
        })
        .map(|rows| rows.filter_map(Result::ok).collect::<Vec<_>>())
        .unwrap_or_default();
    Json(json!({ "ok": true, "deliveries": rows })).into_response()
}

fn recent_logs(state: &AppState, id: Option<&str>, limit: usize) -> Vec<Value> {
    let limit = limit.clamp(1, MAX_LOG_ROWS) as i64;
    let Ok(conn) = open_db(&state.database_path) else {
        return Vec::new();
    };
    let _ = initialize(&conn);
    let sql = if id.is_some() {
        "SELECT integration, at, operation, method, status_code, ok, latency_ms, error FROM integration_logs WHERE integration=?1 ORDER BY id DESC LIMIT ?2"
    } else {
        "SELECT integration, at, operation, method, status_code, ok, latency_ms, error FROM integration_logs ORDER BY id DESC LIMIT ?1"
    };
    let mut stmt = match conn.prepare(sql) {
        Ok(stmt) => stmt,
        Err(_) => return Vec::new(),
    };
    let map = |row: &rusqlite::Row<'_>| {
        Ok(json!({
            "integration": row.get::<_, String>(0)?,
            "at": row.get::<_, f64>(1)?,
            "operation": row.get::<_, String>(2)?,
            "method": row.get::<_, String>(3)?,
            "status_code": row.get::<_, Option<i64>>(4)?,
            "ok": row.get::<_, i64>(5)? != 0,
            "latency_ms": row.get::<_, i64>(6)?,
            "error": row.get::<_, String>(7)?,
        }))
    };
    let rows = if let Some(id) = id {
        stmt.query_map(params![id, limit], map)
    } else {
        stmt.query_map(params![limit], map)
    };
    rows.map(|rows| rows.filter_map(Result::ok).collect())
        .unwrap_or_default()
}

async fn logs_route(
    State(state): State<AppState>,
    AxumQuery(params): AxumQuery<BTreeMap<String, String>>,
) -> Response {
    let id = params
        .get("integration")
        .map(String::as_str)
        .filter(|value| !value.is_empty());
    let limit = params
        .get("limit")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(100);
    Json(json!({ "ok": true, "entries": recent_logs(&state, id, limit) })).into_response()
}

async fn events_route(
    State(state): State<AppState>,
    AxumQuery(params): AxumQuery<BTreeMap<String, String>>,
) -> Response {
    let integration = params.get("integration").cloned().unwrap_or_default();
    let Ok(conn) = open_db(&state.database_path) else {
        return crate::json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "The database is unavailable.",
        )
        .into_response();
    };
    let _ = initialize(&conn);
    let mut stmt = match conn.prepare(
        "SELECT id, integration, direction, kind, at, payload FROM integration_events \
         WHERE (?1='' OR integration=?1) ORDER BY at DESC LIMIT 100",
    ) {
        Ok(stmt) => stmt,
        Err(error) => {
            return crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
                .into_response()
        }
    };
    let rows = stmt
        .query_map([integration], |row| {
            Ok(json!({
                "id": row.get::<_, String>(0)?,
                "integration": row.get::<_, String>(1)?,
                "direction": row.get::<_, String>(2)?,
                "kind": row.get::<_, String>(3)?,
                "at": row.get::<_, f64>(4)?,
                "payload": serde_json::from_str::<Value>(&row.get::<_, String>(5)?).unwrap_or(Value::Null),
            }))
        })
        .map(|rows| rows.filter_map(Result::ok).collect::<Vec<_>>())
        .unwrap_or_default();
    Json(json!({ "ok": true, "events": rows })).into_response()
}

/// Persist an event and start one delivery per subscribed, enabled webhook.
/// Delivery is asynchronous so the event producer is never blocked by a remote
/// endpoint; the database row remains if the process exits before a retry.
pub(crate) fn publish_event(state: &AppState, kind: &str, payload: Value) {
    // Finishing an agent run must not wait on SQLite or webhook discovery. The
    // event is recorded and delivered on a blocking task; the caller keeps the
    // terminal run state as its first priority.
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        let state = state.clone();
        let kind = kind.to_string();
        let delivery = handle.clone();
        handle.spawn_blocking(move || publish_event_now(&state, &kind, payload, Some(delivery)));
    } else {
        publish_event_now(state, kind, payload, None);
    }
}

fn publish_event_now(
    state: &AppState,
    kind: &str,
    payload: Value,
    handle: Option<tokio::runtime::Handle>,
) {
    let event_id = uuid::Uuid::new_v4().to_string();
    let kind = if EVENT_KINDS.contains(&kind) {
        kind.to_string()
    } else {
        "integration.test".to_string()
    };
    let body = payload.to_string();
    let body = body.chars().take(MAX_WEBHOOK_BODY).collect::<String>();
    let Ok(conn) = open_db(&state.database_path) else {
        return;
    };
    let _ = initialize(&conn);
    if conn
        .execute(
            "INSERT INTO integration_events(id,integration,direction,kind,at,payload) VALUES(?1,'','outgoing',?2,?3,?4)",
            params![event_id, kind, now_seconds(), body],
        )
        .is_err()
    {
        return;
    }
    drop(conn);
    let entries = read_entries(&store_path(state));
    for entry in entries.into_iter().filter(|entry| {
        entry.enabled
            && entry.kind == "webhook"
            && entry.events.iter().any(|event| event_matches(event, &kind))
    }) {
        let delivery = uuid::Uuid::new_v4().to_string();
        let Ok(conn) = open_db(&state.database_path) else {
            continue;
        };
        let _ = initialize(&conn);
        let _ = conn.execute(
            "INSERT INTO integration_deliveries(id,event_id,integration,kind,at,attempts,status_code,ok,error,updated_at) \
             VALUES(?1,?2,?3,?4,?5,0,NULL,0,'',?5)",
            params![delivery, event_id, entry.id, kind, now_seconds()],
        );
        drop(conn);
        let state = state.clone();
        let delivery_for_task = delivery.clone();
        let event_for_task = event_id.clone();
        let kind_for_task = kind.clone();
        if let Some(handle) = handle.clone() {
            handle.spawn(async move {
                let _ = deliver_one(
                    &state,
                    &entry,
                    &event_for_task,
                    &kind_for_task,
                    &delivery_for_task,
                )
                .await;
            });
        }
    }
}

fn event_matches(subscription: &str, kind: &str) -> bool {
    subscription == "*" || subscription == kind
}

fn hmac_sha256(secret: &[u8], message: &[u8]) -> [u8; 32] {
    let mut key = [0u8; 64];
    if secret.len() > 64 {
        let digest = Sha256::digest(secret);
        key[..32].copy_from_slice(&digest);
    } else {
        key[..secret.len()].copy_from_slice(secret);
    }
    let mut inner = Sha256::new();
    for byte in &key {
        inner.update([byte ^ 0x36]);
    }
    inner.update(message);
    let inner_digest = inner.finalize();
    let mut outer = Sha256::new();
    for byte in &key {
        outer.update([byte ^ 0x5c]);
    }
    outer.update(inner_digest);
    outer.finalize().into()
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn signature(secret: &str, timestamp: u64, delivery: &str, body: &[u8]) -> String {
    let message = format!("{timestamp}.{delivery}.").into_bytes();
    let mut all = message;
    all.extend_from_slice(body);
    format!("sha256={}", hex(&hmac_sha256(secret.as_bytes(), &all)))
}

fn constant_time_eq(left: &str, right: &str) -> bool {
    left.as_bytes().ct_eq(right.as_bytes()).into()
}

// ---------------------------------------------------------------------------
// Outbound HTTP

struct HttpResponse {
    status: u16,
    latency_ms: u64,
    content_type: String,
    body: Value,
    truncated: bool,
    retry_after: Option<String>,
    rate_limit: Value,
}

#[derive(Debug)]
struct HttpFailure {
    status: Option<u16>,
    latency_ms: u64,
    message: String,
    retryable: bool,
}

fn client() -> &'static Client {
    static CLIENT: std::sync::OnceLock<Client> = std::sync::OnceLock::new();
    CLIENT.get_or_init(|| {
        Client::builder()
            .redirect(crate::mcp::safe_redirect_policy())
            .pool_idle_timeout(Duration::from_secs(30))
            .build()
            .unwrap_or_else(|_| Client::new())
    })
}

async fn read_limited(response: reqwest::Response, cap: usize) -> Result<(Vec<u8>, bool), String> {
    let mut stream = response.bytes_stream();
    let mut body = Vec::new();
    let mut truncated = false;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|error| format!("Reading the response failed: {error}"))?;
        if body.len() + chunk.len() > cap {
            let room = cap.saturating_sub(body.len());
            body.extend_from_slice(&chunk[..room.min(chunk.len())]);
            truncated = true;
            break;
        }
        body.extend_from_slice(&chunk);
    }
    Ok((body, truncated))
}

fn rate_limit_json(headers: &reqwest::header::HeaderMap) -> Value {
    let pick = |name: &str| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::to_string)
    };
    json!({
        "limit": pick("x-ratelimit-limit"),
        "remaining": pick("x-ratelimit-remaining"),
        "reset": pick("x-ratelimit-reset"),
        "retry_after": pick("retry-after"),
    })
}

async fn http_call(
    method: Method,
    url: &str,
    headers: Vec<(String, String)>,
    body: Option<Value>,
    timeout_seconds: u64,
    retries: u8,
) -> Result<HttpResponse, HttpFailure> {
    let can_retry = method == Method::GET || method == Method::HEAD;
    let started = std::time::Instant::now();
    let mut attempt = 0u8;
    loop {
        let mut request = client()
            .request(method.clone(), url)
            .timeout(Duration::from_secs(timeout_seconds.clamp(1, 60)))
            .header(
                "user-agent",
                format!("Sarthi-Studio/{}", env!("CARGO_PKG_VERSION")),
            )
            .header("accept", "application/json, text/plain;q=0.9, */*;q=0.1");
        for (name, value) in &headers {
            request = request.header(name, value);
        }
        if let Some(body) = &body {
            request = request
                .header("content-type", "application/json")
                .json(body);
        }
        let response = match request.send().await {
            Ok(response) => response,
            Err(error) => {
                let retryable = error.is_timeout() || error.is_connect();
                if can_retry && retryable && attempt < retries {
                    attempt += 1;
                    tokio::time::sleep(Duration::from_millis(150 * attempt as u64)).await;
                    continue;
                }
                let message = if error.is_timeout() {
                    "The request timed out.".to_string()
                } else if error.is_connect() {
                    "Could not connect to the endpoint.".to_string()
                } else {
                    "The HTTP request failed.".to_string()
                };
                return Err(HttpFailure {
                    status: None,
                    latency_ms: started.elapsed().as_millis() as u64,
                    message,
                    retryable,
                });
            }
        };
        let status = response.status();
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_string();
        let retry_after = response
            .headers()
            .get("retry-after")
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        let rate_limit = rate_limit_json(response.headers());
        let retryable_status = status == StatusCode::TOO_MANY_REQUESTS
            || status == StatusCode::BAD_GATEWAY
            || status == StatusCode::SERVICE_UNAVAILABLE
            || status == StatusCode::GATEWAY_TIMEOUT;
        if can_retry && retryable_status && attempt < retries {
            attempt += 1;
            let wait = retry_after
                .as_deref()
                .and_then(|value| value.parse::<u64>().ok())
                .unwrap_or(150 * attempt as u64)
                .min(2000);
            drop(response);
            tokio::time::sleep(Duration::from_millis(wait)).await;
            continue;
        }
        let (bytes, truncated) = match read_limited(response, MAX_RESPONSE_BYTES).await {
            Ok(body) => body,
            Err(message) => {
                return Err(HttpFailure {
                    status: Some(status.as_u16()),
                    latency_ms: started.elapsed().as_millis() as u64,
                    message,
                    retryable: false,
                })
            }
        };
        let text = String::from_utf8_lossy(&bytes).to_string();
        let body = if content_type.contains("json")
            || text.trim_start().starts_with('{')
            || text.trim_start().starts_with('[')
        {
            serde_json::from_str::<Value>(&text).unwrap_or_else(|_| json!({ "text": text }))
        } else {
            json!({ "text": text })
        };
        return Ok(HttpResponse {
            status: status.as_u16(),
            latency_ms: started.elapsed().as_millis() as u64,
            content_type,
            body,
            truncated,
            retry_after,
            rate_limit,
        });
    }
}

fn auth_headers(
    kind: &str,
    config: &BTreeMap<String, String>,
    token: &str,
) -> Vec<(String, String)> {
    if token.is_empty() {
        return Vec::new();
    }
    match kind {
        "rest" => match config_get(config, "auth").as_str() {
            "bearer" => vec![("authorization".to_string(), format!("Bearer {token}"))],
            "header" => vec![(config_get(config, "header_name"), token.to_string())],
            _ => Vec::new(),
        },
        "github" | "bitbucket" => vec![("authorization".to_string(), format!("Bearer {token}"))],
        "gitlab" => vec![("private-token".to_string(), token.to_string())],
        _ => Vec::new(),
    }
}

fn request_url(entry: &Integration, path: &str) -> Result<String, String> {
    let base = match entry.kind.as_str() {
        "rest" => config_get(&entry.config, "base_url"),
        "webhook" => config_get(&entry.config, "url"),
        "github" | "gitlab" | "bitbucket" => config_get(&entry.config, "base_url"),
        _ => String::new(),
    };
    if base.is_empty() {
        return Err("This integration has no endpoint URL.".to_string());
    }
    let path = validate_relative_path(path)?;
    let url = if path.is_empty() {
        base
    } else {
        format!("{}/{}", base.trim_end_matches('/'), path)
    };
    validate_url(&url, true)
}

struct CheckOutcome {
    ok: bool,
    status_code: Option<u16>,
    latency_ms: u64,
    detail: String,
    version: String,
    error: String,
}

impl CheckOutcome {
    fn success(status_code: Option<u16>, latency_ms: u64, detail: String) -> Self {
        Self {
            ok: true,
            status_code,
            latency_ms,
            detail,
            version: String::new(),
            error: String::new(),
        }
    }

    fn failure(status_code: Option<u16>, latency_ms: u64, error: String) -> Self {
        Self {
            ok: false,
            status_code,
            latency_ms,
            detail: String::new(),
            version: String::new(),
            error,
        }
    }
}

fn save_check(state: &AppState, id: &str, operation: &str, method: &str, check: &CheckOutcome) {
    let health = Health {
        ok: Some(check.ok),
        checked_at: now_seconds(),
        latency_ms: check.latency_ms,
        status_code: check.status_code.map(i64::from),
        error: check.error.clone(),
        detail: check.detail.clone(),
        version: check.version.clone(),
    };
    record_health(state, id, &health);
    record_log(
        state,
        id,
        operation,
        method,
        check.status_code.map(i64::from),
        check.ok,
        check.latency_ms,
        &check.error,
    );
}

fn check_response(entry: &Integration, check: CheckOutcome) -> Response {
    let status = if check.ok {
        StatusCode::OK
    } else if check.status_code == Some(401) || check.status_code == Some(403) {
        StatusCode::UNAUTHORIZED
    } else {
        StatusCode::BAD_GATEWAY
    };
    (
        status,
        Json(json!({
            "ok": check.ok,
            "id": entry.id,
            "status": if check.ok { "connected" } else { "failed" },
            "status_code": check.status_code,
            "latency_ms": check.latency_ms,
            "detail": check.detail,
            "error": check.error,
            "version": check.version,
        })),
    )
        .into_response()
}

async fn test(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(input): Json<Value>,
) -> Response {
    let Some(entry) = entry_for(&state, &id) else {
        return crate::json_error(StatusCode::NOT_FOUND, "No such integration.").into_response();
    };
    if !entry.enabled {
        return crate::json_error(
            StatusCode::CONFLICT,
            "Enable the integration before testing it.",
        )
        .into_response();
    }
    if let Some(response) = permissions::guard_user(
        &state,
        PolicyAction::IntegrationCall,
        &entry.id,
        "",
        input
            .get("approve")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        "test an integration",
    ) {
        return response;
    }
    if token_expired(&entry.config) {
        return crate::json_error(
            StatusCode::UNAUTHORIZED,
            "The saved token is expired; replace it before testing.",
        )
        .into_response();
    }
    let secrets = read_secrets(&state, &id);
    let check = match entry.kind.as_str() {
        "rest" => test_rest(&entry, &secrets).await,
        "github" | "gitlab" | "bitbucket" => test_git(&entry, &secrets).await,
        "sqlite" => test_sqlite(&entry),
        "webhook" => test_webhook(&state, &entry, &secrets).await,
        _ => CheckOutcome::failure(None, 0, "This integration kind has no test.".to_string()),
    };
    let method = if entry.kind == "webhook" {
        "POST"
    } else {
        "GET"
    };
    save_check(&state, &id, "test", method, &check);
    check_response(&entry, check)
}

async fn test_rest(entry: &Integration, secrets: &Secrets) -> CheckOutcome {
    if requires_token(&entry.kind, &entry.config) && secrets.token.is_empty() {
        return CheckOutcome::failure(
            None,
            0,
            "A credential is required before this endpoint can be tested.".to_string(),
        );
    }
    let test_path = config_get(&entry.config, "test_path");
    let url = match request_url(entry, &test_path) {
        Ok(url) => url,
        Err(error) => return CheckOutcome::failure(None, 0, error),
    };
    match http_call(
        Method::GET,
        &url,
        auth_headers(&entry.kind, &entry.config, &secrets.token),
        None,
        config_get(&entry.config, "timeout_seconds")
            .parse()
            .unwrap_or(DEFAULT_TIMEOUT_SECONDS),
        config_get(&entry.config, "retries").parse().unwrap_or(0),
    )
    .await
    {
        Ok(response) if (200..400).contains(&response.status) => CheckOutcome::success(
            Some(response.status),
            response.latency_ms,
            format!("HTTP {} from the configured endpoint.", response.status),
        ),
        Ok(response) => CheckOutcome::failure(
            Some(response.status),
            response.latency_ms,
            format!("The endpoint answered HTTP {}.", response.status),
        ),
        Err(error) => CheckOutcome::failure(error.status, error.latency_ms, error.message),
    }
}

fn encode_component(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            use std::fmt::Write as _;
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

fn git_repo_parts(entry: &Integration) -> Result<(String, String), String> {
    let owner = config_get(&entry.config, "owner");
    let repo = config_get(&entry.config, "repo");
    if !owner.is_empty() && !repo.is_empty() {
        return Ok((owner, repo));
    }
    let project = config_get(&entry.config, "project");
    if !project.is_empty() {
        return Ok((String::new(), project));
    }
    Err("Set the repository owner/project and repository name first.".to_string())
}

async fn test_git(entry: &Integration, secrets: &Secrets) -> CheckOutcome {
    if secrets.token.is_empty() {
        return CheckOutcome::failure(None, 0, "A personal access token is required.".to_string());
    }
    let base = config_get(&entry.config, "base_url");
    let profile = match entry.kind.as_str() {
        "gitlab" => format!("{base}/user"),
        _ => format!("{base}/user"),
    };
    let headers = auth_headers(&entry.kind, &entry.config, &secrets.token);
    let first = match http_call(Method::GET, &profile, headers.clone(), None, 15, 1).await {
        Ok(response) => response,
        Err(error) => return CheckOutcome::failure(error.status, error.latency_ms, error.message),
    };
    if !(200..300).contains(&first.status) {
        return CheckOutcome::failure(
            Some(first.status),
            first.latency_ms,
            format!(
                "The {} API rejected the token with HTTP {}.",
                kind_label(&entry.kind),
                first.status
            ),
        );
    }
    let detail = match git_repo_parts(entry) {
        Ok((owner, repo)) => {
            let path = match entry.kind.as_str() {
                "github" => format!(
                    "/repos/{}/{}",
                    encode_component(&owner),
                    encode_component(&repo)
                ),
                "gitlab" => format!("/projects/{}", encode_component(&repo)),
                _ => format!("/repositories/{}/{repo}", encode_component(&owner)),
            };
            let url = format!("{base}{path}");
            let response = match http_call(Method::GET, &url, headers, None, 15, 1).await {
                Ok(response) => response,
                Err(error) => {
                    return CheckOutcome::failure(error.status, error.latency_ms, error.message)
                }
            };
            if !(200..300).contains(&response.status) {
                return CheckOutcome::failure(
                    Some(response.status),
                    response.latency_ms,
                    format!(
                        "The API accepted the token but the repository request answered HTTP {}.",
                        response.status
                    ),
                );
            }
            format!(
                "Authenticated. Repository access answered HTTP {}.",
                response.status
            )
        }
        Err(_) => "Authenticated. Repository details are not configured yet.".to_string(),
    };
    CheckOutcome::success(Some(first.status), first.latency_ms, detail)
}

fn test_sqlite(entry: &Integration) -> CheckOutcome {
    let path = config_get(&entry.config, "path");
    let started = std::time::Instant::now();
    let conn = match Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY) {
        Ok(conn) => conn,
        Err(error) => {
            return CheckOutcome::failure(
                None,
                started.elapsed().as_millis() as u64,
                format!("Could not open the database read-only: {error}"),
            )
        }
    };
    let _ = conn.busy_timeout(Duration::from_secs(2));
    let tables: i64 = match conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type IN ('table','view') AND name NOT LIKE 'sqlite_%'",
        [],
        |row| row.get(0),
    ) {
        Ok(count) => count,
        Err(error) => return CheckOutcome::failure(None, started.elapsed().as_millis() as u64, format!("The database did not answer a schema query: {error}")),
    };
    CheckOutcome::success(
        None,
        started.elapsed().as_millis() as u64,
        format!("Read-only connection opened; {tables} table/view object(s)."),
    )
}

async fn test_webhook(state: &AppState, entry: &Integration, secrets: &Secrets) -> CheckOutcome {
    if secrets.webhook_secret.is_empty() {
        return CheckOutcome::failure(None, 0, "A webhook signing secret is required.".to_string());
    }
    let delivery = uuid::Uuid::new_v4().to_string();
    let event_id = uuid::Uuid::new_v4().to_string();
    let payload = json!({ "message": "Sarthi Studio webhook test", "integration": entry.id });
    match deliver_webhook(
        state,
        entry,
        secrets,
        "integration.test",
        &event_id,
        &delivery,
        &payload,
        None,
    )
    .await
    {
        Ok((status, latency, attempts)) => CheckOutcome::success(
            Some(status),
            latency,
            format!("Signed POST delivered after {attempts} attempt(s); HTTP {status}."),
        ),
        Err((status, latency, error)) => CheckOutcome::failure(status, latency, error),
    }
}

async fn request(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(input): Json<Value>,
) -> Response {
    let Some(entry) = entry_for(&state, &id) else {
        return crate::json_error(StatusCode::NOT_FOUND, "No such integration.").into_response();
    };
    if entry.kind != "rest" {
        return crate::json_error(
            StatusCode::BAD_REQUEST,
            "Only REST integrations accept a raw request.",
        )
        .into_response();
    }
    if !entry.enabled {
        return crate::json_error(StatusCode::CONFLICT, "This integration is disabled.")
            .into_response();
    }
    let method = match input
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or("GET")
        .to_ascii_uppercase()
        .as_str()
    {
        "GET" => Method::GET,
        "POST" => Method::POST,
        "PUT" => Method::PUT,
        "PATCH" => Method::PATCH,
        "DELETE" => Method::DELETE,
        other => {
            return crate::json_error(
                StatusCode::BAD_REQUEST,
                format!("Unsupported method {other}."),
            )
            .into_response()
        }
    };
    let approve = input
        .get("approve")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if method != Method::GET && !approve {
        return crate::json_error(
            StatusCode::CONFLICT,
            "A non-GET external request needs explicit approval (approve: true).",
        )
        .into_response();
    }
    if let Some(response) = permissions::guard_user(
        &state,
        PolicyAction::IntegrationCall,
        &format!("{}:{}", entry.id, method.as_str()),
        "",
        approve,
        "call an external integration",
    ) {
        return response;
    }
    let path = match validate_relative_path(input.get("path").and_then(Value::as_str).unwrap_or(""))
    {
        Ok(path) => path,
        Err(error) => return crate::json_error(StatusCode::BAD_REQUEST, error).into_response(),
    };
    let url = match request_url(&entry, &path) {
        Ok(url) => url,
        Err(error) => return crate::json_error(StatusCode::BAD_REQUEST, error).into_response(),
    };
    let body = input.get("body").filter(|value| !value.is_null()).cloned();
    if body
        .as_ref()
        .map(|value| value.to_string().len())
        .unwrap_or(0)
        > MAX_WEBHOOK_BODY
    {
        return crate::json_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "The request body is too large.",
        )
        .into_response();
    }
    let secrets = read_secrets(&state, &id);
    let timeout = config_get(&entry.config, "timeout_seconds")
        .parse()
        .unwrap_or(DEFAULT_TIMEOUT_SECONDS);
    let retries = if method == Method::GET {
        config_get(&entry.config, "retries").parse().unwrap_or(0)
    } else {
        0
    };
    match http_call(
        method.clone(),
        &url,
        auth_headers(&entry.kind, &entry.config, &secrets.token),
        body,
        timeout,
        retries,
    )
    .await
    {
        Ok(response) => {
            let ok = (200..400).contains(&response.status);
            let check = CheckOutcome {
                ok,
                status_code: Some(response.status),
                latency_ms: response.latency_ms,
                detail: format!("{} {}", method.as_str(), path),
                version: String::new(),
                error: if ok {
                    String::new()
                } else {
                    format!("HTTP {}", response.status)
                },
            };
            save_check(&state, &id, "request", method.as_str(), &check);
            Json(json!({
                "ok": ok,
                "status": response.status,
                "latency_ms": response.latency_ms,
                "content_type": response.content_type,
                "body": response.body,
                "truncated": response.truncated,
                "retry_after": response.retry_after,
                "rate_limit": response.rate_limit,
            }))
            .into_response()
        }
        Err(error) => {
            let check =
                CheckOutcome::failure(error.status, error.latency_ms, error.message.clone());
            save_check(&state, &id, "request", method.as_str(), &check);
            crate::json_error(StatusCode::BAD_GATEWAY, error.message).into_response()
        }
    }
}

// ---------------------------------------------------------------------------
// Git platform reads

fn git_path(entry: &Integration, operation: &str) -> Result<String, String> {
    let (owner, repo) = git_repo_parts(entry)?;
    let base = match entry.kind.as_str() {
        "github" => {
            let (owner, repo) = (encode_component(&owner), encode_component(&repo));
            match operation {
                "branches" => format!("/repos/{owner}/{repo}/branches?per_page=30"),
                "commits" => format!("/repos/{owner}/{repo}/commits?per_page=20"),
                "pulls" => format!("/repos/{owner}/{repo}/pulls?state=open&per_page=30"),
                "issues" => format!("/repos/{owner}/{repo}/issues?state=open&per_page=30"),
                "ci" => format!("/repos/{owner}/{repo}/actions/runs?per_page=20"),
                "releases" => format!("/repos/{owner}/{repo}/releases?per_page=20"),
                _ => return Err("Unknown Git operation.".to_string()),
            }
        }
        "gitlab" => {
            let project = encode_component(&repo);
            match operation {
                "branches" => format!("/projects/{project}/repository/branches?per_page=30"),
                "commits" => format!("/projects/{project}/repository/commits?per_page=20"),
                "pulls" => format!("/projects/{project}/merge_requests?state=opened&per_page=30"),
                "issues" => format!("/projects/{project}/issues?state=opened&per_page=30"),
                "ci" => format!("/projects/{project}/pipelines?per_page=20"),
                "releases" => format!("/projects/{project}/releases?per_page=20"),
                _ => return Err("Unknown Git operation.".to_string()),
            }
        }
        _ => {
            let (workspace, repo) = (encode_component(&owner), encode_component(&repo));
            match operation {
                "branches" => format!("/repositories/{workspace}/{repo}/refs/branches?pagelen=30"),
                "commits" => format!("/repositories/{workspace}/{repo}/commits?pagelen=20"),
                "pulls" => {
                    format!("/repositories/{workspace}/{repo}/pullrequests?state=OPEN&pagelen=30")
                }
                "issues" => {
                    format!("/repositories/{workspace}/{repo}/issues?state=open&pagelen=30")
                }
                "ci" => format!(
                    "/repositories/{workspace}/{repo}/pipelines?sort=-created_on&pagelen=20"
                ),
                "releases" => format!("/repositories/{workspace}/{repo}/refs/tags?pagelen=20"),
                _ => return Err("Unknown Git operation.".to_string()),
            }
        }
    };
    Ok(base)
}

async fn git_fetch(
    state: &AppState,
    id: &str,
    operation: &str,
    path: &str,
    approve: bool,
) -> Response {
    let Some(entry) = entry_for(state, id) else {
        return crate::json_error(StatusCode::NOT_FOUND, "No such integration.").into_response();
    };
    if !matches!(entry.kind.as_str(), "github" | "gitlab" | "bitbucket") {
        return crate::json_error(
            StatusCode::BAD_REQUEST,
            "This is not a Git platform integration.",
        )
        .into_response();
    }
    if !entry.enabled {
        return crate::json_error(StatusCode::CONFLICT, "This integration is disabled.")
            .into_response();
    }
    if let Some(response) = permissions::guard_user(
        state,
        PolicyAction::IntegrationCall,
        &format!("{}:{}", entry.id, operation),
        "",
        approve,
        "read from a Git platform",
    ) {
        return response;
    }
    let secrets = read_secrets(state, id);
    if secrets.token.is_empty() {
        return crate::json_error(
            StatusCode::UNAUTHORIZED,
            "A personal access token is required.",
        )
        .into_response();
    }
    let base = config_get(&entry.config, "base_url");
    let url = format!("{}{}", base.trim_end_matches('/'), path);
    match http_call(
        Method::GET,
        &url,
        auth_headers(&entry.kind, &entry.config, &secrets.token),
        None,
        20,
        1,
    )
    .await
    {
        Ok(response) => {
            let success = (200..300).contains(&response.status);
            let check = CheckOutcome {
                ok: success,
                status_code: Some(response.status),
                latency_ms: response.latency_ms,
                detail: format!("read {operation}"),
                version: String::new(),
                error: if success {
                    String::new()
                } else {
                    format!("HTTP {}", response.status)
                },
            };
            save_check(state, id, operation, "GET", &check);
            Json(json!({
                "ok": success,
                "operation": operation,
                "status": response.status,
                "latency_ms": response.latency_ms,
                "data": response.body,
                "truncated": response.truncated,
                "retry_after": response.retry_after,
                "rate_limit": response.rate_limit,
            }))
            .into_response()
        }
        Err(error) => {
            let check =
                CheckOutcome::failure(error.status, error.latency_ms, error.message.clone());
            save_check(state, id, operation, "GET", &check);
            crate::json_error(StatusCode::BAD_GATEWAY, error.message).into_response()
        }
    }
}

async fn git_repos(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    AxumQuery(query): AxumQuery<BTreeMap<String, String>>,
) -> Response {
    let Some(entry) = entry_for(&state, &id) else {
        return crate::json_error(StatusCode::NOT_FOUND, "No such integration.").into_response();
    };
    let path = match entry.kind.as_str() {
        "github" => "/user/repos?per_page=50&sort=updated".to_string(),
        "gitlab" => "/projects?membership=true&per_page=50&order_by=last_activity_at".to_string(),
        "bitbucket" => {
            let mut workspace = config_get(&entry.config, "workspace");
            if workspace.is_empty() {
                workspace = config_get(&entry.config, "owner");
            }
            if workspace.is_empty() {
                return crate::json_error(
                    StatusCode::BAD_REQUEST,
                    "Set the Bitbucket workspace first.",
                )
                .into_response();
            }
            format!("/repositories/{}?pagelen=50", encode_component(&workspace))
        }
        _ => {
            return crate::json_error(
                StatusCode::BAD_REQUEST,
                "This is not a Git platform integration.",
            )
            .into_response()
        }
    };
    git_fetch(
        &state,
        &id,
        "repositories",
        &path,
        approval_from_query(&query),
    )
    .await
}

async fn git_operation(
    State(state): State<AppState>,
    AxumPath((id, operation)): AxumPath<(String, String)>,
    AxumQuery(query): AxumQuery<BTreeMap<String, String>>,
) -> Response {
    let Some(entry) = entry_for(&state, &id) else {
        return crate::json_error(StatusCode::NOT_FOUND, "No such integration.").into_response();
    };
    let path = match git_path(&entry, &operation) {
        Ok(path) => path,
        Err(error) => return crate::json_error(StatusCode::BAD_REQUEST, error).into_response(),
    };
    git_fetch(&state, &id, &operation, &path, approval_from_query(&query)).await
}

// ---------------------------------------------------------------------------
// SQLite read-only connector

fn sqlite_open(entry: &Integration) -> Result<Connection, String> {
    let path = config_get(&entry.config, "path");
    if path.is_empty() {
        return Err("This SQLite integration has no database path.".to_string());
    }
    let conn = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|error| format!("Could not open the database read-only: {error}"))?;
    conn.execute_batch("PRAGMA query_only=ON; PRAGMA busy_timeout=2000;")
        .map_err(|error| format!("Could not set the read-only session: {error}"))?;
    Ok(conn)
}

fn value_ref_json(value: rusqlite::types::ValueRef<'_>) -> Value {
    use rusqlite::types::ValueRef;
    match value {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(number) => json!(number),
        ValueRef::Real(number) => json!(number),
        ValueRef::Text(text) => json!(String::from_utf8_lossy(text)
            .chars()
            .take(4000)
            .collect::<String>()),
        ValueRef::Blob(blob) => json!({ "blob_bytes": blob.len() }),
    }
}

fn read_schema(entry: &Integration) -> Result<Value, String> {
    let conn = sqlite_open(entry)?;
    let mut stmt = conn
        .prepare("SELECT name, type FROM sqlite_master WHERE type IN ('table','view') AND name NOT LIKE 'sqlite_%' ORDER BY name LIMIT 200")
        .map_err(|error| error.to_string())?;
    let objects = stmt
        .query_map([], |row| {
            Ok(json!({
                "name": row.get::<_, String>(0)?,
                "type": row.get::<_, String>(1)?,
            }))
        })
        .map_err(|error| error.to_string())?
        .filter_map(Result::ok)
        .collect::<Vec<_>>();
    let mut tables = Vec::new();
    for object in &objects {
        let Some(name) = object.get("name").and_then(Value::as_str) else {
            continue;
        };
        let sql = format!("PRAGMA table_info(\"{}\")", name.replace('"', "\"\""));
        let columns = conn
            .prepare(&sql)
            .and_then(|mut stmt| {
                stmt.query_map([], |row| {
                    Ok(json!({
                        "name": row.get::<_, String>(1)?,
                        "type": row.get::<_, String>(2)?,
                        "notnull": row.get::<_, i64>(3)? != 0,
                        "primary_key": row.get::<_, i64>(5)? != 0,
                    }))
                })
                .map(|rows| rows.filter_map(Result::ok).collect::<Vec<_>>())
            })
            .unwrap_or_default();
        tables.push(json!({ "name": name, "type": object["type"], "columns": columns }));
    }
    Ok(json!({ "objects": objects, "tables": tables }))
}

fn sqlite_query(entry: &Integration, query: &str) -> Result<Value, String> {
    let trimmed = query.trim();
    if trimmed.is_empty() || trimmed.len() > 4000 {
        return Err("Enter a query no longer than 4000 characters.".to_string());
    }
    let without_trailing = trimmed.trim_end_matches(';').trim();
    if without_trailing.contains(';') {
        return Err("Only one statement can run at a time.".to_string());
    }
    let first = without_trailing
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_uppercase();
    if !matches!(first.as_str(), "SELECT" | "WITH" | "PRAGMA" | "EXPLAIN") {
        return Err(
            "Only read-only SELECT, WITH, PRAGMA and EXPLAIN queries are allowed.".to_string(),
        );
    }
    let conn = sqlite_open(entry)?;
    let mut stmt = conn
        .prepare(without_trailing)
        .map_err(|error| format!("The query could not be prepared: {error}"))?;
    let columns = stmt.column_names().map(str::to_string).collect::<Vec<_>>();
    let mut rows = stmt
        .query([])
        .map_err(|error| format!("The query failed: {error}"))?;
    let mut output = Vec::new();
    let mut truncated = false;
    while let Some(row) = rows
        .next()
        .map_err(|error| format!("The query failed: {error}"))?
    {
        if output.len() == SQLITE_ROW_CAP {
            truncated = true;
            break;
        }
        let mut values = Vec::with_capacity(columns.len());
        for index in 0..columns.len() {
            values.push(value_ref_json(
                row.get_ref(index).map_err(|error| error.to_string())?,
            ));
        }
        output.push(json!(values));
    }
    Ok(
        json!({ "columns": columns, "rows": output, "truncated": truncated, "row_cap": SQLITE_ROW_CAP }),
    )
}

async fn sqlite_schema(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    AxumQuery(query): AxumQuery<BTreeMap<String, String>>,
) -> Response {
    let Some(entry) = entry_for(&state, &id) else {
        return crate::json_error(StatusCode::NOT_FOUND, "No such integration.").into_response();
    };
    if entry.kind != "sqlite" {
        return crate::json_error(StatusCode::BAD_REQUEST, "This is not a SQLite integration.")
            .into_response();
    }
    if !entry.enabled {
        return crate::json_error(StatusCode::CONFLICT, "This integration is disabled.")
            .into_response();
    }
    if let Some(response) = permissions::guard_user(
        &state,
        PolicyAction::IntegrationCall,
        &id,
        "",
        approval_from_query(&query),
        "read a SQLite schema",
    ) {
        return response;
    }
    let started = std::time::Instant::now();
    match read_schema(&entry) {
        Ok(schema) => {
            record_health(
                &state,
                &id,
                &Health {
                    ok: Some(true),
                    checked_at: now_seconds(),
                    latency_ms: started.elapsed().as_millis() as u64,
                    status_code: None,
                    error: String::new(),
                    detail: "read-only schema inspection".to_string(),
                    version: String::new(),
                },
            );
            record_log(
                &state,
                &id,
                "schema",
                "",
                None,
                true,
                started.elapsed().as_millis() as u64,
                "",
            );
            Json(json!({ "ok": true, "schema": schema })).into_response()
        }
        Err(error) => {
            record_health(
                &state,
                &id,
                &Health {
                    ok: Some(false),
                    checked_at: now_seconds(),
                    latency_ms: started.elapsed().as_millis() as u64,
                    status_code: None,
                    error: error.clone(),
                    detail: String::new(),
                    version: String::new(),
                },
            );
            record_log(
                &state,
                &id,
                "schema",
                "",
                None,
                false,
                started.elapsed().as_millis() as u64,
                &error,
            );
            crate::json_error(StatusCode::BAD_GATEWAY, error).into_response()
        }
    }
}

async fn sqlite_query_route(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(input): Json<Value>,
) -> Response {
    let Some(entry) = entry_for(&state, &id) else {
        return crate::json_error(StatusCode::NOT_FOUND, "No such integration.").into_response();
    };
    if entry.kind != "sqlite" {
        return crate::json_error(StatusCode::BAD_REQUEST, "This is not a SQLite integration.")
            .into_response();
    }
    if !entry.enabled {
        return crate::json_error(StatusCode::CONFLICT, "This integration is disabled.")
            .into_response();
    }
    if let Some(response) = permissions::guard_user(
        &state,
        PolicyAction::DatabaseQuery,
        &id,
        "",
        input
            .get("approve")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        "run a read-only database query",
    ) {
        return response;
    }
    let query = input.get("query").and_then(Value::as_str).unwrap_or("");
    let started = std::time::Instant::now();
    match sqlite_query(&entry, query) {
        Ok(result) => {
            record_health(
                &state,
                &id,
                &Health {
                    ok: Some(true),
                    checked_at: now_seconds(),
                    latency_ms: started.elapsed().as_millis() as u64,
                    status_code: None,
                    error: String::new(),
                    detail: "read-only query".to_string(),
                    version: String::new(),
                },
            );
            record_log(
                &state,
                &id,
                "query",
                "SQL",
                None,
                true,
                started.elapsed().as_millis() as u64,
                "",
            );
            Json(json!({ "ok": true, "result": result })).into_response()
        }
        Err(error) => {
            // A rejected statement or a validator refusal is a failed query,
            // not a failed connection. The log records it; only a failure to
            // open or configure the read-only session changes health.
            if error.starts_with("Could not open") || error.starts_with("Could not set") {
                record_health(
                    &state,
                    &id,
                    &Health {
                        ok: Some(false),
                        checked_at: now_seconds(),
                        latency_ms: started.elapsed().as_millis() as u64,
                        status_code: None,
                        error: error.clone(),
                        detail: String::new(),
                        version: String::new(),
                    },
                );
            }
            record_log(
                &state,
                &id,
                "query",
                "SQL",
                None,
                false,
                started.elapsed().as_millis() as u64,
                &error,
            );
            crate::json_error(StatusCode::BAD_REQUEST, error).into_response()
        }
    }
}

// ---------------------------------------------------------------------------
// Webhooks

#[allow(clippy::too_many_arguments)]
async fn deliver_webhook(
    state: &AppState,
    entry: &Integration,
    secrets: &Secrets,
    kind: &str,
    event_id: &str,
    delivery_id: &str,
    payload: &Value,
    previous_attempts: Option<i64>,
) -> Result<(u16, u64, i64), (Option<u16>, u64, String)> {
    let body_value = json!({
        "id": event_id,
        "event": kind,
        "created_at": now_seconds(),
        "integration": { "id": entry.id, "name": entry.name },
        "data": payload,
    });
    let body = serde_json::to_vec(&body_value).map_err(|error| (None, 0, error.to_string()))?;
    if body.len() > MAX_WEBHOOK_BODY {
        return Err((
            None,
            0,
            "The event payload is too large for a webhook delivery.".to_string(),
        ));
    }
    let url = match request_url(entry, "") {
        Ok(url) => url,
        Err(error) => return Err((None, 0, error)),
    };
    let timeout = config_get(&entry.config, "timeout_seconds")
        .parse()
        .unwrap_or(DEFAULT_TIMEOUT_SECONDS);
    let mut attempts = previous_attempts.unwrap_or(0);
    let started = std::time::Instant::now();
    let mut last_status = None;
    let mut last_error = String::new();
    for _ in 0..3 {
        attempts += 1;
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let signature = signature(&secrets.webhook_secret, timestamp, delivery_id, &body);
        let headers = vec![
            ("x-sarthi-event".to_string(), kind.to_string()),
            ("x-sarthi-delivery".to_string(), delivery_id.to_string()),
            ("x-sarthi-timestamp".to_string(), timestamp.to_string()),
            ("x-sarthi-signature".to_string(), signature),
            ("content-type".to_string(), "application/json".to_string()),
        ];
        match http_call(
            Method::POST,
            &url,
            headers,
            Some(body_value.clone()),
            timeout,
            0,
        )
        .await
        {
            Ok(response) if (200..300).contains(&response.status) => {
                let latency = started.elapsed().as_millis() as u64;
                update_delivery(
                    state,
                    delivery_id,
                    attempts,
                    Some(response.status as i64),
                    true,
                    "",
                    latency,
                );
                record_health(
                    state,
                    &entry.id,
                    &Health {
                        ok: Some(true),
                        checked_at: now_seconds(),
                        latency_ms: response.latency_ms,
                        status_code: Some(response.status as i64),
                        error: String::new(),
                        detail: format!("delivered {kind}"),
                        version: String::new(),
                    },
                );
                record_log(
                    state,
                    &entry.id,
                    "deliver",
                    "POST",
                    Some(response.status as i64),
                    true,
                    response.latency_ms,
                    "",
                );
                return Ok((
                    response.status,
                    started.elapsed().as_millis() as u64,
                    attempts,
                ));
            }
            Ok(response) => {
                last_status = Some(response.status);
                last_error = format!("The webhook endpoint answered HTTP {}.", response.status);
                if response.status != 429 && response.status < 500 {
                    break;
                }
            }
            Err(error) => {
                last_status = error.status;
                last_error = error.message;
                if !error.retryable {
                    break;
                }
            }
        }
        if attempts < 3 {
            tokio::time::sleep(Duration::from_millis(200 * attempts as u64)).await;
        }
    }
    let latency = started.elapsed().as_millis() as u64;
    update_delivery(
        state,
        delivery_id,
        attempts,
        last_status.map(i64::from),
        false,
        &last_error,
        latency,
    );
    record_health(
        state,
        &entry.id,
        &Health {
            ok: Some(false),
            checked_at: now_seconds(),
            latency_ms: latency,
            status_code: last_status.map(i64::from),
            error: last_error.clone(),
            detail: format!("delivery {kind} failed"),
            version: String::new(),
        },
    );
    record_log(
        state,
        &entry.id,
        "deliver",
        "POST",
        last_status.map(i64::from),
        false,
        latency,
        &last_error,
    );
    Err((last_status, latency, last_error))
}

fn update_delivery(
    state: &AppState,
    id: &str,
    attempts: i64,
    status: Option<i64>,
    ok: bool,
    error: &str,
    _latency: u64,
) {
    let _ = open_db(&state.database_path).and_then(|conn| {
        initialize(&conn)?;
        conn.execute(
            "UPDATE integration_deliveries SET attempts=?1, status_code=?2, ok=?3, error=?4, updated_at=?5 WHERE id=?6",
            params![attempts, status, if ok { 1i64 } else { 0i64 }, error.chars().take(1000).collect::<String>(), now_seconds(), id],
        )
    });
}

async fn deliver_one(
    state: &AppState,
    entry: &Integration,
    event_id: &str,
    kind: &str,
    delivery_id: &str,
) -> Result<(), String> {
    let secrets = read_secrets(state, &entry.id);
    if secrets.webhook_secret.is_empty() {
        update_delivery(
            state,
            delivery_id,
            0,
            None,
            false,
            "A webhook signing secret is required.",
            0,
        );
        return Err("A webhook signing secret is required.".to_string());
    }
    let payload = open_db(&state.database_path)
        .ok()
        .and_then(|conn| {
            conn.query_row(
                "SELECT payload FROM integration_events WHERE id=?1",
                [event_id],
                |row| row.get::<_, String>(0),
            )
            .ok()
        })
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .unwrap_or_else(|| json!({}));
    let previous = open_db(&state.database_path)
        .ok()
        .and_then(|conn| {
            conn.query_row(
                "SELECT attempts FROM integration_deliveries WHERE id=?1",
                [delivery_id],
                |row| row.get::<_, i64>(0),
            )
            .optional()
            .ok()
            .flatten()
        })
        .unwrap_or(0);
    deliver_webhook(
        state,
        entry,
        &secrets,
        kind,
        event_id,
        delivery_id,
        &payload,
        Some(previous),
    )
    .await
    .map(|_| ())
    .map_err(|(_, _, error)| error)
}

async fn webhook_test(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(input): Json<Value>,
) -> Response {
    let Some(entry) = entry_for(&state, &id) else {
        return crate::json_error(StatusCode::NOT_FOUND, "No such integration.").into_response();
    };
    if entry.kind != "webhook" {
        return crate::json_error(
            StatusCode::BAD_REQUEST,
            "This is not a webhook integration.",
        )
        .into_response();
    }
    if !entry.enabled {
        return crate::json_error(StatusCode::CONFLICT, "This integration is disabled.")
            .into_response();
    }
    if let Some(response) = permissions::guard_user(
        &state,
        PolicyAction::IntegrationCall,
        &id,
        "",
        input
            .get("approve")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        "send a signed webhook test",
    ) {
        return response;
    }
    let secrets = read_secrets(&state, &id);
    let check = test_webhook(&state, &entry, &secrets).await;
    save_check(&state, &id, "webhook-test", "POST", &check);
    check_response(&entry, check)
}

async fn emit_event(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(input): Json<Value>,
) -> Response {
    if !read_entries(&store_path(&state))
        .iter()
        .any(|entry| entry.id == id)
    {
        return crate::json_error(StatusCode::NOT_FOUND, "No such integration.").into_response();
    }
    if let Some(response) = permissions::guard_user(
        &state,
        PolicyAction::IntegrationCall,
        &id,
        "",
        true,
        "emit an integration event",
    ) {
        return response;
    }
    let kind = input
        .get("event")
        .and_then(Value::as_str)
        .unwrap_or("integration.test");
    if !EVENT_KINDS.contains(&kind) || kind == "*" {
        return crate::json_error(StatusCode::BAD_REQUEST, "Unknown event kind.").into_response();
    }
    let payload = input.get("data").cloned().unwrap_or_else(|| json!({}));
    if payload.to_string().len() > MAX_WEBHOOK_BODY {
        return crate::json_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "The event payload is too large.",
        )
        .into_response();
    }
    publish_event(&state, kind, payload);
    Json(json!({ "ok": true, "event": kind, "accepted": true, "message": "The event was recorded and delivery started for subscribed webhooks." })).into_response()
}

async fn retry_delivery(
    State(state): State<AppState>,
    AxumPath((id, delivery)): AxumPath<(String, String)>,
) -> Response {
    let Some(entry) = entry_for(&state, &id) else {
        return crate::json_error(StatusCode::NOT_FOUND, "No such integration.").into_response();
    };
    if let Some(response) = permissions::guard_user(
        &state,
        PolicyAction::IntegrationCall,
        &id,
        "",
        true,
        "retry a webhook delivery",
    ) {
        return response;
    }
    let row = open_db(&state.database_path).ok().and_then(|conn| {
        conn.query_row(
            "SELECT event_id, kind, ok FROM integration_deliveries WHERE id=?1 AND integration=?2",
            params![delivery, id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)? != 0,
                ))
            },
        )
        .optional()
        .ok()
        .flatten()
    });
    let Some((event_id, kind, ok)) = row else {
        return crate::json_error(StatusCode::NOT_FOUND, "No such delivery.").into_response();
    };
    if ok {
        return crate::json_error(StatusCode::CONFLICT, "That delivery already succeeded.")
            .into_response();
    }
    match deliver_one(&state, &entry, &event_id, &kind, &delivery).await {
        Ok(()) => {
            Json(json!({ "ok": true, "delivery": delivery, "status": "delivered" })).into_response()
        }
        Err(error) => crate::json_error(StatusCode::BAD_GATEWAY, error).into_response(),
    }
}

async fn incoming_webhook(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(entry) = entry_for(&state, &id) else {
        return crate::json_error(StatusCode::NOT_FOUND, "No such webhook.").into_response();
    };
    if entry.kind != "webhook" || !entry.enabled {
        return crate::json_error(StatusCode::NOT_FOUND, "No such enabled webhook.")
            .into_response();
    }
    let secrets = read_secrets(&state, &id);
    if secrets.webhook_secret.is_empty() {
        return crate::json_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "This webhook has no signing secret.",
        )
        .into_response();
    }
    if body.len() > MAX_WEBHOOK_BODY {
        return crate::json_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "The webhook body is too large.",
        )
        .into_response();
    }
    let header = |name: &str| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
    };
    let timestamp = match header("x-sarthi-timestamp").parse::<u64>() {
        Ok(value) => value,
        Err(_) => {
            return crate::json_error(
                StatusCode::UNAUTHORIZED,
                "A valid x-sarthi-timestamp header is required.",
            )
            .into_response()
        }
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    if now.abs_diff(timestamp) > WEBHOOK_TOLERANCE_SECONDS {
        return crate::json_error(
            StatusCode::UNAUTHORIZED,
            "The webhook timestamp is outside the five-minute window.",
        )
        .into_response();
    }
    let delivery = header("x-sarthi-delivery");
    if delivery.is_empty()
        || delivery.len() > 128
        || !delivery
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return crate::json_error(
            StatusCode::UNAUTHORIZED,
            "A valid x-sarthi-delivery header is required.",
        )
        .into_response();
    }
    let expected = signature(&secrets.webhook_secret, timestamp, delivery, &body);
    if !constant_time_eq(header("x-sarthi-signature"), &expected) {
        record_log(
            &state,
            &id,
            "incoming",
            "POST",
            None,
            false,
            0,
            "signature verification failed",
        );
        return crate::json_error(
            StatusCode::UNAUTHORIZED,
            "The webhook signature did not match.",
        )
        .into_response();
    }
    let payload = match serde_json::from_slice::<Value>(&body) {
        Ok(value) => value,
        Err(_) => {
            return crate::json_error(StatusCode::BAD_REQUEST, "The webhook body must be JSON.")
                .into_response()
        }
    };
    let Ok(conn) = open_db(&state.database_path) else {
        return crate::json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "The database is unavailable.",
        )
        .into_response();
    };
    let _ = initialize(&conn);
    let inserted = conn.execute(
        "INSERT OR IGNORE INTO integration_incoming(integration,delivery_id,received_at) VALUES(?1,?2,?3)",
        params![id, delivery, now_seconds()],
    );
    if inserted.unwrap_or(0) == 0 {
        return crate::json_error(StatusCode::CONFLICT, "That delivery was already received.")
            .into_response();
    }
    let event_id = uuid::Uuid::new_v4().to_string();
    let kind = headers
        .get("x-sarthi-event")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("incoming.webhook");
    let _ = conn.execute(
        "INSERT INTO integration_events(id,integration,direction,kind,at,payload) VALUES(?1,?2,'incoming',?3,?4,?5)",
        params![event_id, id, kind.chars().take(80).collect::<String>(), now_seconds(), payload.to_string()],
    );
    record_log(&state, &id, "incoming", "POST", Some(202), true, 0, "");
    Json(json!({ "ok": true, "accepted": true, "event_id": event_id })).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "sarthi-integration-{name}-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    fn entry(kind: &str, config: BTreeMap<String, String>) -> Integration {
        Integration {
            id: "probe".to_string(),
            name: "Probe".to_string(),
            kind: kind.to_string(),
            enabled: true,
            config,
            events: vec!["*".to_string()],
            created_at: 1.0,
            updated_at: 1.0,
        }
    }

    #[test]
    fn a_remote_plain_http_endpoint_is_refused_but_loopback_is_allowed() {
        assert!(validate_url("http://example.com/v1", false).is_err());
        assert!(validate_url("https://example.com/v1", false).is_ok());
        assert!(validate_url("http://127.0.0.1:8080/v1", false).is_ok());
        assert!(validate_url("http://localhost:8080", false).is_ok());
        assert!(validate_url("https://user:pass@example.com", false).is_err());
        assert!(validate_url("https://example.com/v1?secret=x", false).is_err());
    }

    #[test]
    fn a_request_path_cannot_escape_the_configured_origin() {
        assert_eq!(
            validate_relative_path("users?page=1").unwrap(),
            "users?page=1"
        );
        for bad in [
            "https://evil.example",
            "//evil.example/x",
            "../secret",
            "a/../../b",
            "a\\b",
            "a b",
        ] {
            assert!(validate_relative_path(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_rest_configuration_cannot_carry_a_secret_in_config() {
        let mut config = BTreeMap::new();
        config.insert("base_url".to_string(), "https://api.example/v1".to_string());
        assert!(validate_config("rest", &config).is_ok());
        config.insert("token".to_string(), "plaintext".to_string());
        assert!(validate_config("rest", &config).is_err());
    }

    #[test]
    fn sqlite_requires_an_absolute_path_and_webhooks_validate_events() {
        let mut config = BTreeMap::new();
        config.insert("path".to_string(), "relative.db".to_string());
        assert!(validate_config("sqlite", &config).is_err());
        let mut events = BTreeMap::new();
        events.insert("url".to_string(), "https://hooks.example/x".to_string());
        assert!(parse_events(Some(&json!(["project.created", "agent.run.completed"]))).is_ok());
        assert!(parse_events(Some(&json!(["made.up.event"]))).is_err());
        assert!(parse_events(None).unwrap().iter().any(|event| event == "*"));
    }

    #[test]
    fn connection_status_is_never_connected_without_a_stored_success() {
        let mut config = BTreeMap::new();
        config.insert("base_url".to_string(), "https://api.example/v1".to_string());
        config.insert("auth".to_string(), "bearer".to_string());
        let mut row = entry("rest", config);
        let empty = Secrets::default();
        assert_eq!(status_of(&row, &empty, None), "auth_required");
        let token = Secrets {
            token: "token".to_string(),
            webhook_secret: String::new(),
        };
        assert_eq!(status_of(&row, &token, None), "configured");
        let ok = Health {
            ok: Some(true),
            checked_at: 2.0,
            ..Health::default()
        };
        assert_eq!(status_of(&row, &token, Some(&ok)), "connected");
        let failed = Health {
            ok: Some(false),
            checked_at: 2.0,
            ..Health::default()
        };
        assert_eq!(status_of(&row, &token, Some(&failed)), "failed");
        row.enabled = false;
        assert_eq!(status_of(&row, &token, Some(&ok)), "disconnected");
    }

    #[test]
    fn an_expired_token_requires_authentication() {
        let mut config = BTreeMap::new();
        config.insert("base_url".to_string(), "https://api.example/v1".to_string());
        config.insert("auth".to_string(), "bearer".to_string());
        config.insert("token_expires_at".to_string(), "1".to_string());
        let row = entry("rest", config);
        let token = Secrets {
            token: "token".to_string(),
            webhook_secret: String::new(),
        };
        assert_eq!(status_of(&row, &token, None), "auth_required");
    }

    #[test]
    fn serialised_integrations_never_include_the_secret_value() {
        let mut config = BTreeMap::new();
        config.insert("base_url".to_string(), "https://api.example/v1".to_string());
        config.insert("auth".to_string(), "bearer".to_string());
        let row = entry("rest", config);
        let secrets = Secrets {
            token: "super-secret-value".to_string(),
            webhook_secret: String::new(),
        };
        let rendered = serde_json::to_string(&custom_json(&row, &secrets, None)).unwrap();
        assert!(!rendered.contains("super-secret-value"), "{rendered}");
        assert!(rendered.contains("\"configured\":true"));
        assert!(rendered.contains("integration_call"));
    }

    #[test]
    fn a_hmac_matches_the_standard_vector() {
        assert_eq!(
            hex(&hmac_sha256(
                b"key",
                b"The quick brown fox jumps over the lazy dog"
            )),
            "f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8"
        );
        assert!(constant_time_eq("sha256=abc", "sha256=abc"));
        assert!(!constant_time_eq("sha256=abc", "sha256=abd"));
    }

    #[test]
    fn webhook_event_subscriptions_are_exact_or_wildcard() {
        assert!(event_matches("*", "project.created"));
        assert!(event_matches("project.created", "project.created"));
        assert!(!event_matches("agent.run.completed", "project.created"));
    }

    #[test]
    fn sqlite_connectors_read_schema_and_rows_but_never_write() {
        let dir = temp_dir("sqlite");
        let path = dir.join("probe.db");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE notes(id INTEGER PRIMARY KEY, body TEXT NOT NULL);
                 INSERT INTO notes(body) VALUES ('hello'), ('world');",
            )
            .unwrap();
        }
        let mut config = BTreeMap::new();
        config.insert("path".to_string(), path.to_string_lossy().to_string());
        let row = entry("sqlite", config);
        let schema = read_schema(&row).expect("schema");
        assert_eq!(schema["tables"][0]["name"], json!("notes"));
        let result = sqlite_query(&row, "SELECT id, body FROM notes ORDER BY id").expect("query");
        assert_eq!(result["columns"], json!(["id", "body"]));
        assert_eq!(result["rows"][0], json!([1, "hello"]));
        assert!(sqlite_query(&row, "DELETE FROM notes").is_err());
        assert!(sqlite_query(&row, "SELECT 1; SELECT 2").is_err());
        let conn = sqlite_open(&row).expect("read-only connection");
        assert!(conn
            .execute("INSERT INTO notes(body) VALUES ('no')", [])
            .is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn an_idempotent_get_retries_a_retryable_status() {
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        let app = axum::Router::new().route(
            "/",
            axum::routing::get(move || {
                let seen = seen.clone();
                async move {
                    let number = seen.fetch_add(1, Ordering::SeqCst);
                    if number == 0 {
                        (StatusCode::SERVICE_UNAVAILABLE, "try again").into_response()
                    } else {
                        Json(json!({ "ok": true })).into_response()
                    }
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let response = http_call(
            Method::GET,
            &format!("http://{address}/"),
            Vec::new(),
            None,
            5,
            1,
        )
        .await
        .expect("response");
        assert_eq!(response.status, 200);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(response.body["ok"], json!(true));
    }
}
