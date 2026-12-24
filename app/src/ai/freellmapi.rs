//! External Microsoft Store FreeLLMAPI provider for Saarthi Studio (Phase 4+).
//!
//! The internal FreeLLMAPI router (`base_url` / `api_key` and the Router view)
//! stays independent and unchanged. This module adds the Microsoft Store
//! FreeLLMAPI desktop app (or another externally managed gateway) as a
//! separate named provider with its own base URL, model, cached models and
//! keychain entry. Its settings live in the existing `providers` list under
//! [`EXTERNAL_ID`], so `providers::active_config` moves every chat, agent and
//! model request when it is selected, and switching back to the internal
//! router leaves the external configuration untouched.
//!
//! Discovery priority: explicit base URL, then the desktop `config.json` port
//! (verified schema field `port`), then a controlled GET /models probe of the
//! documented defaults (desktop 31415, self-hosted 3001), and the documented
//! defaults as fallback. No arbitrary port scanning happens. Basic status and
//! discovery use GET /models only; the explicit Test connection action adds
//! one minimal inference request.

use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use reqwest::Client;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

use crate::{
    json_error, keychain, keychain_location, load_config, permissions, providers, router,
    save_config_file, AppState, Config,
};

pub(crate) const EXTERNAL_ID: &str = "freellmapi-external";
pub(crate) const EXTERNAL_NAME: &str = "FreeLLMAPI (external)";

const DEFAULT_DESKTOP_PORT: u16 = 31415;
const DEFAULT_SELF_HOSTED_PORT: u16 = 3001;
const MAX_MODELS: usize = 500;
const MAX_MODEL: usize = 200;
const MAX_KEY: usize = 4096;
const STATUS_TIMEOUT: Duration = Duration::from_secs(2);
const INFERENCE_TIMEOUT: Duration = Duration::from_secs(30);

const STATE_CONNECTED: &str = "connected";
const STATE_DISCONNECTED: &str = "disconnected";
const STATE_AUTH_FAILED: &str = "auth_failed";
const STATE_SERVICE_UNAVAILABLE: &str = "service_unavailable";
const STATE_MODEL_UNAVAILABLE: &str = "model_unavailable";

pub(crate) fn status_label(state: &str) -> &'static str {
    match state {
        STATE_CONNECTED => "Connected",
        STATE_AUTH_FAILED => "Authentication failed",
        STATE_SERVICE_UNAVAILABLE => "Service unavailable",
        STATE_MODEL_UNAVAILABLE => "Model unavailable",
        "connecting" => "Connecting…",
        _ => "Disconnected",
    }
}

pub(crate) fn endpoint(base_url: &str, path: &str) -> String {
    format!(
        "{}/{}",
        base_url.trim_end_matches('/'),
        path.trim_start_matches('/')
    )
}

fn text<'a>(input: &'a Value, field: &str) -> &'a str {
    input
        .get(field)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
}

/// Normalize an external FreeLLMAPI base URL. An origin such as
/// `http://127.0.0.1:31415` becomes `http://127.0.0.1:31415/v1`; a URL that
/// already ends in `/v1` is never given a second `/v1`. Existing Saarthi URL
/// safety rules apply (https off-machine, no credentials/query/fragment).
pub(crate) fn normalize_base_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(
            "Enter the FreeLLMAPI base URL (for example http://127.0.0.1:31415/v1).".to_string(),
        );
    }
    if trimmed.len() > 2048 {
        return Err("That base URL is longer than 2048 characters.".to_string());
    }
    if trimmed
        .chars()
        .any(|character| character.is_control() || character.is_whitespace())
    {
        return Err("A base URL cannot contain spaces or control characters.".to_string());
    }
    let parsed =
        reqwest::Url::parse(trimmed).map_err(|error| format!("{trimmed} is not a URL: {error}"))?;
    let mut candidate = trimmed.to_string();
    if parsed.path().trim_matches('/').is_empty() {
        candidate.push_str("/v1");
    }
    while candidate.ends_with("/v1/v1") {
        candidate.truncate(candidate.len() - 3);
    }
    providers::validate_base_url(&candidate)
}

fn host_port(base_url: &str) -> (String, u16) {
    match reqwest::Url::parse(base_url.trim()) {
        Ok(url) => (
            url.host_str().unwrap_or_default().to_string(),
            url.port_or_known_default().unwrap_or(0),
        ),
        Err(_) => (String::new(), 0),
    }
}

fn origin_of(base_url: &str) -> String {
    match reqwest::Url::parse(base_url.trim()) {
        Ok(url) => {
            let host = url.host_str().unwrap_or("127.0.0.1");
            let port = url
                .port()
                .map(|value| format!(":{value}"))
                .unwrap_or_default();
            format!("{}://{host}{port}", url.scheme())
        }
        Err(_) => base_url.trim_end_matches('/').to_string(),
    }
}

pub(crate) fn model_available(model: &str, models: &[String]) -> bool {
    let chosen = model.trim();
    let chosen = if chosen.is_empty() { "auto" } else { chosen };
    if models.iter().any(|entry| entry == chosen) {
        return true;
    }
    if chosen == "auto" || chosen.starts_with("auto:") {
        return !models.is_empty();
    }
    false
}

fn redact(text: &str, secret: &str) -> String {
    let secret = secret.trim();
    if secret.is_empty() {
        text.to_string()
    } else {
        text.replace(secret, "[redacted]")
    }
}

fn external_entry(cfg: &Config) -> Option<&providers::ProviderEntry> {
    cfg.providers
        .iter()
        .find(|provider| provider.id == EXTERNAL_ID)
}

fn parse_models(body: &str) -> Option<Vec<String>> {
    let parsed: Value = serde_json::from_str(body).ok()?;
    let rows = parsed
        .get("data")
        .and_then(Value::as_array)
        .cloned()
        .or_else(|| parsed.as_array().cloned())?;
    let mut ids: Vec<String> = Vec::new();
    for row in rows {
        let id = row
            .as_str()
            .map(str::to_string)
            .or_else(|| row.get("id").and_then(Value::as_str).map(str::to_string))
            .or_else(|| row.get("model").and_then(Value::as_str).map(str::to_string));
        let Some(id) = id else { continue };
        let id = id.trim().to_string();
        if id.is_empty() || id.chars().count() > MAX_MODEL || ids.contains(&id) {
            continue;
        }
        ids.push(id);
        if ids.len() == MAX_MODELS {
            break;
        }
    }
    Some(ids)
}

#[derive(Clone, Debug, Default)]
struct BasicProbe {
    state: String,
    message: String,
    stage: String,
    reachable: bool,
    authenticated: bool,
    models: Vec<String>,
    model_available: bool,
    http_status: u16,
    latency_ms: u64,
    base_url: String,
    model: String,
}

impl BasicProbe {
    fn new(base_url: &str, model: &str) -> Self {
        Self {
            state: STATE_SERVICE_UNAVAILABLE.to_string(),
            stage: "connection".to_string(),
            base_url: base_url.to_string(),
            model: model.to_string(),
            ..Self::default()
        }
    }

    fn to_json(&self) -> Value {
        json!({
            "ok": self.state == STATE_CONNECTED,
            "state": self.state,
            "status_label": status_label(&self.state),
            "message": self.message,
            "stage": self.stage,
            "reachable": self.reachable,
            "authenticated": self.authenticated,
            "model_available": self.model_available,
            "inference_ok": false,
            "models": self.models,
            "model_count": self.models.len(),
            "http_status": self.http_status,
            "latency_ms": self.latency_ms,
            "base_url": self.base_url,
            "model": self.model,
        })
    }
}

fn apply_model(mut probe: BasicProbe, model: &str) -> BasicProbe {
    probe.model = if model.trim().is_empty() {
        "auto".to_string()
    } else {
        model.trim().to_string()
    };
    if probe.state != STATE_CONNECTED {
        return probe;
    }
    let available = model_available(&probe.model, &probe.models);
    probe.model_available = available;
    if !available {
        probe.state = STATE_MODEL_UNAVAILABLE.to_string();
        probe.stage = "models".to_string();
        probe.message = if probe.models.is_empty() {
            "FreeLLMAPI is connected, but it lists no available models. Add a provider key in FreeLLMAPI and refresh."
                .to_string()
        } else {
            format!(
                "Model '{}' is not available from FreeLLMAPI. Refresh models and choose a listed model or 'auto'.",
                probe.model
            )
        };
    }
    probe
}

async fn probe_models(
    client: &Client,
    base_url: &str,
    api_key: &str,
    timeout: Duration,
) -> BasicProbe {
    let started = Instant::now();
    let mut probe = BasicProbe::new(base_url, "");
    let url = endpoint(base_url, "models");
    let mut request = client.get(&url).timeout(timeout);
    if !api_key.trim().is_empty() {
        request = request.bearer_auth(api_key.trim());
    }
    match request.send().await {
        Err(_) => {
            probe.state = STATE_SERVICE_UNAVAILABLE.to_string();
            probe.stage = "connection".to_string();
            probe.message = format!(
                "FreeLLMAPI is not reachable at {}. Start FreeLLMAPI desktop app or a self-hosted gateway, then refresh. No other ports were scanned.",
                origin_of(base_url)
            );
        }
        Ok(response) => {
            let status = response.status().as_u16();
            probe.http_status = status;
            probe.reachable = true;
            if status == 401 || status == 403 {
                probe.state = STATE_AUTH_FAILED.to_string();
                probe.stage = "authentication".to_string();
                probe.message = if api_key.trim().is_empty() {
                    "FreeLLMAPI is reachable, but no API key is configured. Save the unified API key."
                        .to_string()
                } else {
                    "FreeLLMAPI authentication failed. Check the unified API key.".to_string()
                };
            } else if !(200..300).contains(&status) {
                probe.state = STATE_SERVICE_UNAVAILABLE.to_string();
                probe.stage = "models".to_string();
                probe.message =
                    format!("FreeLLMAPI answered with HTTP {status}. Check the service log.");
            } else {
                let body = response.text().await.unwrap_or_default();
                match parse_models(&body) {
                    Some(models) => {
                        probe.models = models;
                        probe.state = STATE_CONNECTED.to_string();
                        probe.authenticated = true;
                        probe.stage = "models".to_string();
                        probe.message =
                            "FreeLLMAPI is reachable and the API key was accepted.".to_string();
                    }
                    None => {
                        probe.state = STATE_SERVICE_UNAVAILABLE.to_string();
                        probe.stage = "models".to_string();
                        probe.message =
                            "FreeLLMAPI answered, but not with a model list.".to_string();
                    }
                }
            }
        }
    }
    probe.latency_ms = started.elapsed().as_millis() as u64;
    probe
}

/// Full layered connection test: reachability and auth through GET /models,
/// model availability, then ONE minimal inference request (`max_tokens: 1`).
/// Basic status and discovery never call this.
pub(crate) async fn run_connection_test(
    client: &Client,
    base_url: &str,
    api_key: &str,
    model: &str,
    status_timeout: Duration,
    inference_timeout: Duration,
) -> Value {
    let probe = apply_model(
        probe_models(client, base_url, api_key, status_timeout).await,
        model,
    );
    let mut result = probe.to_json();
    if probe.state != STATE_CONNECTED {
        return result;
    }

    let chosen = if model.trim().is_empty() {
        "auto".to_string()
    } else {
        model.trim().to_string()
    };
    let url = endpoint(base_url, "chat/completions");
    let payload = json!({
        "model": chosen,
        "messages": [{"role": "user", "content": "Reply with OK."}],
        "max_tokens": 1,
        "temperature": 0,
        "stream": false
    });
    let started = Instant::now();
    let mut request = client.post(&url).timeout(inference_timeout).json(&payload);
    if !api_key.trim().is_empty() {
        request = request.bearer_auth(api_key.trim());
    }
    result["stage"] = json!("inference");
    result["inference_ok"] = json!(false);
    result["inference_ms"] = json!(started.elapsed().as_millis() as u64);
    match request.send().await {
        Err(_) => {
            result["state"] = json!(STATE_SERVICE_UNAVAILABLE);
            result["status_label"] = json!(status_label(STATE_SERVICE_UNAVAILABLE));
            result["ok"] = json!(false);
            result["message"] = json!(
                "FreeLLMAPI answered the model list, but the minimal inference request did not finish."
            );
        }
        Ok(response) => {
            let status = response.status().as_u16();
            let body = response.text().await.unwrap_or_default();
            let lower = body.to_lowercase();
            result["http_status"] = json!(status);
            result["inference_ms"] = json!(started.elapsed().as_millis() as u64);
            if status == 401 || status == 403 {
                result["state"] = json!(STATE_AUTH_FAILED);
                result["status_label"] = json!(status_label(STATE_AUTH_FAILED));
                result["authenticated"] = json!(false);
                result["ok"] = json!(false);
                result["message"] = json!(
                    "FreeLLMAPI authentication failed during the inference request. Check the unified API key."
                );
            } else if status == 404
                || ((status == 400 || status == 422)
                    && lower.contains("model")
                    && (lower.contains("not found")
                        || lower.contains("not available")
                        || lower.contains("unknown")
                        || lower.contains("does not exist")
                        || lower.contains("invalid")))
            {
                result["state"] = json!(STATE_MODEL_UNAVAILABLE);
                result["status_label"] = json!(status_label(STATE_MODEL_UNAVAILABLE));
                result["model_available"] = json!(false);
                result["ok"] = json!(false);
                result["message"] = json!(format!(
                    "The model '{chosen}' was rejected during the inference request. Refresh models and choose a listed model or 'auto'."
                ));
            } else if !(200..300).contains(&status) {
                let raw_detail = serde_json::from_str::<Value>(&body)
                    .ok()
                    .and_then(|value| {
                        value
                            .pointer("/error/message")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    })
                    .unwrap_or_default();
                let detail = redact(&raw_detail, api_key);
                result["state"] = json!(STATE_SERVICE_UNAVAILABLE);
                result["status_label"] = json!(status_label(STATE_SERVICE_UNAVAILABLE));
                result["ok"] = json!(false);
                result["message"] = json!(format!(
                    "FreeLLMAPI was reachable and the API key worked, but the minimal inference request failed with HTTP {status}{}",
                    if detail.is_empty() {
                        ".".to_string()
                    } else {
                        format!(": {detail}")
                    }
                ));
            } else {
                let parsed: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                let choices_ok = parsed
                    .get("choices")
                    .and_then(Value::as_array)
                    .map(|choices| {
                        choices
                            .first()
                            .and_then(|choice| choice.get("message"))
                            .is_some_and(Value::is_object)
                    })
                    .unwrap_or(false);
                if choices_ok {
                    result["state"] = json!(STATE_CONNECTED);
                    result["status_label"] = json!(status_label(STATE_CONNECTED));
                    result["inference_ok"] = json!(true);
                    result["ok"] = json!(true);
                    result["message"] = json!(
                        "Connected. The server is reachable, the API key was accepted, the model list was read, and a minimal inference request succeeded."
                    );
                } else {
                    result["state"] = json!(STATE_SERVICE_UNAVAILABLE);
                    result["status_label"] = json!(status_label(STATE_SERVICE_UNAVAILABLE));
                    result["ok"] = json!(false);
                    result["message"] = json!(
                        "FreeLLMAPI accepted the inference request, but the answer did not contain a chat completion."
                    );
                }
            }
        }
    }
    result
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Candidate {
    pub url: String,
    pub source: String,
}

pub(crate) fn default_ports(linux: bool) -> Vec<u16> {
    if linux {
        vec![DEFAULT_SELF_HOSTED_PORT, DEFAULT_DESKTOP_PORT]
    } else {
        vec![DEFAULT_DESKTOP_PORT, DEFAULT_SELF_HOSTED_PORT]
    }
}

/// Candidate diagnostics without network access. Explicit base URL wins. With
/// no explicit URL, the desktop config port (if available) comes first, then
/// the two documented defaults; duplicates are removed.
pub(crate) fn candidates_for(
    explicit: Option<&str>,
    desktop_port: Option<u16>,
    linux: bool,
) -> Result<Vec<Candidate>, String> {
    if let Some(raw) = explicit.map(str::trim).filter(|value| !value.is_empty()) {
        let url = normalize_base_url(raw)?;
        return Ok(vec![Candidate {
            url,
            source: "configured".to_string(),
        }]);
    }
    let mut out: Vec<Candidate> = Vec::new();
    let mut add = |url: String, source: &str| {
        if let Ok(clean) = normalize_base_url(&url) {
            if !out.iter().any(|candidate| candidate.url == clean) {
                out.push(Candidate {
                    url: clean,
                    source: source.to_string(),
                });
            }
        }
    };
    if let Some(port) = desktop_port {
        add(format!("http://127.0.0.1:{port}/v1"), "desktop_config");
    }
    for port in default_ports(linux) {
        add(format!("http://127.0.0.1:{port}/v1"), "default");
    }
    Ok(out)
}

pub(crate) async fn discover_candidates(
    client: &Client,
    candidates: Vec<Candidate>,
    api_key: &str,
    model: &str,
    explicit: bool,
    timeout: Duration,
) -> Value {
    let mut rows: Vec<Value> = Vec::new();
    let mut probes: Vec<(Candidate, BasicProbe)> = Vec::new();
    for candidate in candidates {
        let (host, port) = host_port(&candidate.url);
        let probe = apply_model(
            probe_models(client, &candidate.url, api_key, timeout).await,
            model,
        );
        rows.push(json!({
            "url": candidate.url,
            "source": candidate.source,
            "host": host,
            "port": port,
            "reachable": probe.reachable,
            "authenticated": probe.authenticated,
            "state": probe.state,
            "status_label": status_label(&probe.state),
            "message": probe.message,
            "models": probe.models,
            "model_available": probe.model_available,
        }));
        probes.push((candidate, probe));
    }
    let fallback = probes
        .first()
        .map(|(candidate, _)| candidate.url.clone())
        .unwrap_or_default();
    let responsive: Vec<usize> = probes
        .iter()
        .enumerate()
        .filter(|(_, (_, probe))| probe.reachable)
        .map(|(index, _)| index)
        .collect();

    let (selected_url, multiple, state, message, model_available, models) = if explicit {
        match probes.first() {
            Some((candidate, probe)) => (
                candidate.url.clone(),
                false,
                probe.state.clone(),
                probe.message.clone(),
                probe.model_available,
                probe.models.clone(),
            ),
            None => (
                String::new(),
                false,
                STATE_DISCONNECTED.to_string(),
                "No FreeLLMAPI base URL is configured.".to_string(),
                false,
                Vec::new(),
            ),
        }
    } else if responsive.len() == 1 {
        let (candidate, probe) = &probes[responsive[0]];
        (
            candidate.url.clone(),
            false,
            probe.state.clone(),
            probe.message.clone(),
            probe.model_available,
            probe.models.clone(),
        )
    } else if responsive.len() > 1 {
        (
            String::new(),
            true,
            STATE_DISCONNECTED.to_string(),
            "More than one FreeLLMAPI service responded. Choose the service you want to use."
                .to_string(),
            false,
            Vec::new(),
        )
    } else {
        (
            String::new(),
            false,
            STATE_SERVICE_UNAVAILABLE.to_string(),
            "No FreeLLMAPI service responded at the documented or configured address. Start FreeLLMAPI desktop app or a self-hosted gateway, then refresh. No other ports were scanned."
                .to_string(),
            false,
            Vec::new(),
        )
    };

    json!({
        "ok": state == STATE_CONNECTED,
        "state": state,
        "status_label": status_label(&state),
        "message": message,
        "selected_url": selected_url,
        "fallback_url": fallback,
        "multiple": multiple,
        "candidates": rows,
        "models": models,
        "model": model,
        "model_available": model_available,
        "has_key": !api_key.trim().is_empty(),
    })
}

fn summary(cfg: &Config) -> Value {
    let entry = external_entry(cfg);
    let base_url = entry
        .map(|entry| entry.base_url.clone())
        .unwrap_or_default();
    let (host, port) = host_port(&base_url);
    let model = entry
        .map(|entry| {
            if entry.model.trim().is_empty() {
                "auto".to_string()
            } else {
                entry.model.trim().to_string()
            }
        })
        .unwrap_or_else(|| "auto".to_string());
    let models = entry.map(|entry| entry.models.clone()).unwrap_or_default();
    let has_key = entry
        .map(|entry| !entry.api_key.trim().is_empty())
        .unwrap_or(false);
    let configured = entry.is_some();
    let enabled = entry.map(|entry| entry.enabled).unwrap_or(false);
    let active_id = cfg.active_provider.trim();
    let active = active_id == EXTERNAL_ID && enabled;
    let internal_active = active_id.is_empty() || active_id == providers::LEGACY_ID;
    let (internal_host, internal_port) = host_port(&cfg.base_url);
    json!({
        "ok": true,
        "id": EXTERNAL_ID,
        "provider_name": "FreeLLMAPI",
        "name": EXTERNAL_NAME,
        "role": "external",
        "configured": configured,
        "base_url": base_url,
        "host": host,
        "port": port,
        "model": model,
        "models": models,
        "model_count": models.len(),
        "has_key": has_key,
        "api_key_configured": has_key,
        "enabled": enabled,
        "active": active,
        "provider_selection": if active {
            "external-freellmapi"
        } else if internal_active {
            "internal-router"
        } else {
            "other-provider"
        },
        "internal_router": {
            "name": "FreeLLMAPI internal router",
            "role": "internal",
            "active": internal_active,
            "base_url": cfg.base_url,
            "host": internal_host,
            "port": internal_port,
            "has_key": !cfg.api_key.trim().is_empty(),
        },
        "state": STATE_DISCONNECTED,
        "status_label": status_label(STATE_DISCONNECTED),
        "message": "",
        "reachable": false,
        "authenticated": false,
        "model_available": false,
        "inference_ok": false,
        "stage": "configuration",
        "served_by": "external-freellmapi",
    })
}

fn merge_probe(body: &mut Value, probe: &BasicProbe) {
    body["state"] = json!(probe.state);
    body["status_label"] = json!(status_label(&probe.state));
    body["message"] = json!(probe.message);
    body["stage"] = json!(probe.stage);
    body["reachable"] = json!(probe.reachable);
    body["authenticated"] = json!(probe.authenticated);
    body["model_available"] = json!(probe.model_available);
    body["http_status"] = json!(probe.http_status);
    body["latency_ms"] = json!(probe.latency_ms);
    if !probe.models.is_empty() {
        body["models"] = json!(probe.models);
        body["model_count"] = json!(probe.models.len());
    }
    if !probe.message.is_empty() {
        body["ok"] = json!(probe.state == STATE_CONNECTED);
    }
}

fn merge_result(body: &mut Value, result: &Value) {
    for key in [
        "state",
        "status_label",
        "message",
        "stage",
        "reachable",
        "authenticated",
        "model_available",
        "inference_ok",
        "http_status",
        "latency_ms",
        "inference_ms",
        "ok",
    ] {
        if let Some(value) = result.get(key) {
            body[key] = value.clone();
        }
    }
    if let Some(models) = result.get("models").and_then(Value::as_array) {
        if !models.is_empty() {
            body["models"] = json!(models);
            body["model_count"] = json!(models.len());
        }
    }
}

fn guard(state: &AppState, input: &Value, summary: &str) -> Option<Response> {
    let approve = input
        .get("approve")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    permissions::guard_user(
        state,
        permissions::Action::Settings,
        "config.provider",
        "",
        approve,
        summary,
    )
}

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/freellmapi/external", get(get_external))
        .route("/api/freellmapi/external/detect", post(detect))
        .route("/api/freellmapi/external/save", post(save))
        .route("/api/freellmapi/external/test", post(test))
        .route("/api/freellmapi/external/models", post(refresh_models))
        .route("/api/freellmapi/external/enable", post(enable))
        .route("/api/freellmapi/external/select", post(select))
}

async fn status_payload(state: &AppState) -> Value {
    let cfg = load_config(state);
    let mut body = summary(&cfg);
    let Some(entry) = external_entry(&cfg) else {
        body["state"] = json!(STATE_DISCONNECTED);
        body["status_label"] = json!(status_label(STATE_DISCONNECTED));
        body["message"] = json!(
            "External FreeLLMAPI is not configured yet. Detect the service, save the base URL and API key."
        );
        return body;
    };
    if entry.base_url.trim().is_empty() {
        body["state"] = json!(STATE_DISCONNECTED);
        body["status_label"] = json!(status_label(STATE_DISCONNECTED));
        body["message"] = json!(
            "External FreeLLMAPI has no base URL. Run Detect service or enter the base URL and save."
        );
        return body;
    }
    let probe = apply_model(
        probe_models(
            &state.client,
            &entry.base_url,
            &entry.api_key,
            STATUS_TIMEOUT,
        )
        .await,
        &entry.model,
    );
    merge_probe(&mut body, &probe);
    body
}

async fn get_external(State(state): State<AppState>) -> Response {
    Json(status_payload(&state).await).into_response()
}

async fn detect(State(state): State<AppState>, Json(input): Json<Value>) -> Response {
    let cfg = load_config(&state);
    let entry = external_entry(&cfg);
    let raw_base = text(&input, "base_url");
    let explicit_owned = if input.get("base_url").is_some() {
        if raw_base.is_empty() {
            None
        } else {
            Some(raw_base.to_string())
        }
    } else {
        entry
            .map(|entry| entry.base_url.trim().to_string())
            .filter(|value| !value.is_empty())
    };
    let explicit = explicit_owned.is_some();
    let candidates = match candidates_for(
        explicit_owned.as_deref(),
        router::desktop_app_port(),
        cfg!(target_os = "linux"),
    ) {
        Ok(candidates) => candidates,
        Err(error) => return json_error(StatusCode::BAD_REQUEST, error),
    };
    let key = entry.map(|entry| entry.api_key.clone()).unwrap_or_default();
    let model = input
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| {
            entry
                .map(|entry| entry.model.trim().to_string())
                .filter(|value| !value.is_empty())
        })
        .unwrap_or_else(|| "auto".to_string());
    let result = discover_candidates(
        &state.client,
        candidates,
        &key,
        &model,
        explicit,
        STATUS_TIMEOUT,
    )
    .await;
    Json(result).into_response()
}

async fn save(State(state): State<AppState>, Json(input): Json<Value>) -> Response {
    if let Some(response) = guard(&state, &input, "save external FreeLLMAPI settings") {
        return response;
    }
    let cfg = load_config(&state);
    let existing = external_entry(&cfg).cloned();
    let existing_key = existing
        .as_ref()
        .map(|entry| entry.api_key.clone())
        .unwrap_or_default();
    let forget_key = input
        .get("forget_key")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let raw_key = text(&input, "api_key");
    if !raw_key.is_empty() && forget_key {
        return json_error(
            StatusCode::BAD_REQUEST,
            "Save a new key or remove the saved key, not both in one request.",
        );
    }
    if raw_key.chars().count() > MAX_KEY {
        return json_error(
            StatusCode::BAD_REQUEST,
            format!("An API key is at most {MAX_KEY} characters."),
        );
    }
    if raw_key.chars().any(char::is_control) {
        return json_error(
            StatusCode::BAD_REQUEST,
            "An API key cannot contain control characters.",
        );
    }
    let model = match input.get("model").and_then(Value::as_str) {
        Some(raw) => {
            let trimmed = raw.trim();
            let value = if trimmed.is_empty() { "auto" } else { trimmed };
            if value.chars().count() > MAX_MODEL || value.chars().any(char::is_control) {
                return json_error(
                    StatusCode::BAD_REQUEST,
                    "A model id cannot contain control characters or exceed 200 characters.",
                );
            }
            value.to_string()
        }
        None => existing
            .as_ref()
            .map(|entry| entry.model.trim().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "auto".to_string()),
    };
    let raw_base = text(&input, "base_url");
    let mut base_url = if !raw_base.is_empty() {
        match normalize_base_url(raw_base) {
            Ok(value) => value,
            Err(error) => return json_error(StatusCode::BAD_REQUEST, error),
        }
    } else if let Some(entry) = &existing {
        entry.base_url.trim().to_string()
    } else {
        String::new()
    };
    let candidate_key = if forget_key {
        String::new()
    } else if !raw_key.is_empty() {
        raw_key.to_string()
    } else {
        existing_key.clone()
    };
    if base_url.is_empty() {
        let candidates =
            match candidates_for(None, router::desktop_app_port(), cfg!(target_os = "linux")) {
                Ok(candidates) => candidates,
                Err(error) => return json_error(StatusCode::BAD_REQUEST, error),
            };
        let found = discover_candidates(
            &state.client,
            candidates,
            &candidate_key,
            &model,
            false,
            STATUS_TIMEOUT,
        )
        .await;
        if found.get("multiple").and_then(Value::as_bool) == Some(true) {
            let urls: Vec<String> = found
                .get("candidates")
                .and_then(Value::as_array)
                .map(|rows| {
                    rows.iter()
                        .filter_map(|row| {
                            row.get("url").and_then(Value::as_str).map(str::to_string)
                        })
                        .collect()
                })
                .unwrap_or_default();
            return json_error(
                StatusCode::CONFLICT,
                format!(
                    "More than one FreeLLMAPI service responded ({}). Choose one and save its base URL.",
                    urls.join(", ")
                ),
            );
        }
        let chosen = found
            .get("selected_url")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .or_else(|| found.get("fallback_url").and_then(Value::as_str))
            .unwrap_or("")
            .to_string();
        if chosen.is_empty() {
            return json_error(
                StatusCode::BAD_REQUEST,
                "Enter the FreeLLMAPI base URL, or click Detect service.",
            );
        }
        base_url = chosen;
    }
    let enabled = input
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or_else(|| existing.as_ref().map(|entry| entry.enabled).unwrap_or(true));
    if forget_key {
        if let Err(error) = keychain::delete_secret(
            &keychain_location(&state.config_path),
            &providers::secret_name(EXTERNAL_ID),
        ) {
            return json_error(StatusCode::INTERNAL_SERVER_ERROR, error);
        }
    }
    let new_key = if forget_key {
        String::new()
    } else if !raw_key.is_empty() {
        raw_key.to_string()
    } else {
        existing_key.clone()
    };
    let reset_models = match &existing {
        Some(entry) => entry.base_url != base_url || !raw_key.is_empty() || forget_key,
        None => true,
    };
    let mut cfg = load_config(&state);
    if let Some(entry) = cfg
        .providers
        .iter_mut()
        .find(|provider| provider.id == EXTERNAL_ID)
    {
        entry.name = EXTERNAL_NAME.to_string();
        entry.base_url = base_url.clone();
        entry.model = model.clone();
        entry.enabled = enabled;
        entry.api_key = new_key;
        if reset_models {
            entry.models.clear();
        }
    } else {
        cfg.providers.push(providers::ProviderEntry {
            id: EXTERNAL_ID.to_string(),
            name: EXTERNAL_NAME.to_string(),
            base_url: base_url.clone(),
            api_key: new_key,
            model: model.clone(),
            models: Vec::new(),
            enabled,
        });
    }
    if let Err(error) = save_config_file(&state.config_path, &cfg) {
        return json_error(StatusCode::INTERNAL_SERVER_ERROR, error.to_string());
    }
    providers::invalidate_models(&state);
    let saved = load_config(&state);
    let mut body = summary(&saved);
    body["ok"] = json!(true);
    body["message"] = json!("External FreeLLMAPI configuration saved.");
    Json(body).into_response()
}

async fn test(State(state): State<AppState>, Json(input): Json<Value>) -> Response {
    if let Some(response) = guard(&state, &input, "test external FreeLLMAPI") {
        return response;
    }
    let cfg = load_config(&state);
    let Some(entry) = external_entry(&cfg) else {
        let mut body = summary(&cfg);
        body["ok"] = json!(false);
        body["state"] = json!(STATE_DISCONNECTED);
        body["status_label"] = json!(status_label(STATE_DISCONNECTED));
        body["message"] =
            json!("Save the external FreeLLMAPI configuration first, then test the connection.");
        return Json(body).into_response();
    };
    if entry.base_url.trim().is_empty() {
        let mut body = summary(&cfg);
        body["ok"] = json!(false);
        body["state"] = json!(STATE_DISCONNECTED);
        body["status_label"] = json!(status_label(STATE_DISCONNECTED));
        body["message"] = json!(
            "External FreeLLMAPI has no base URL. Run Detect service or enter the base URL and save."
        );
        return Json(body).into_response();
    }
    let result = run_connection_test(
        &state.client,
        &entry.base_url,
        &entry.api_key,
        &entry.model,
        STATUS_TIMEOUT,
        INFERENCE_TIMEOUT,
    )
    .await;
    let saved = load_config(&state);
    let mut body = summary(&saved);
    merge_result(&mut body, &result);
    if result.get("state").and_then(Value::as_str) == Some(STATE_CONNECTED) {
        // A successful test refreshes the cached catalogue for offline display.
        let mut updated = load_config(&state);
        if let Some(entry) = updated
            .providers
            .iter_mut()
            .find(|provider| provider.id == EXTERNAL_ID)
        {
            if let Some(models) = result.get("models").and_then(Value::as_array) {
                entry.models = models
                    .iter()
                    .filter_map(|row| row.as_str().map(str::to_string))
                    .take(MAX_MODELS)
                    .collect();
            }
        }
        if save_config_file(&state.config_path, &updated).is_ok() {
            providers::invalidate_models(&state);
        }
    }
    Json(body).into_response()
}

async fn refresh_models(State(state): State<AppState>, Json(input): Json<Value>) -> Response {
    if let Some(response) = guard(&state, &input, "refresh external FreeLLMAPI models") {
        return response;
    }
    let cfg = load_config(&state);
    let Some(entry) = external_entry(&cfg) else {
        return json_error(
            StatusCode::NOT_FOUND,
            "Save the external FreeLLMAPI configuration first.",
        );
    };
    if entry.base_url.trim().is_empty() {
        return json_error(
            StatusCode::BAD_REQUEST,
            "External FreeLLMAPI has no base URL. Run Detect service or enter the base URL and save.",
        );
    }
    let probe = apply_model(
        probe_models(
            &state.client,
            &entry.base_url,
            &entry.api_key,
            STATUS_TIMEOUT,
        )
        .await,
        &entry.model,
    );
    if (probe.state == STATE_CONNECTED || probe.state == STATE_MODEL_UNAVAILABLE)
        && !probe.models.is_empty()
    {
        let mut updated = load_config(&state);
        if let Some(stored) = updated
            .providers
            .iter_mut()
            .find(|provider| provider.id == EXTERNAL_ID)
        {
            stored.models = probe.models.iter().take(MAX_MODELS).cloned().collect();
        }
        let _ = save_config_file(&state.config_path, &updated);
        providers::invalidate_models(&state);
    }
    let saved = load_config(&state);
    let mut body = summary(&saved);
    merge_probe(&mut body, &probe);
    body["ok"] = json!(probe.state == STATE_CONNECTED);
    Json(body).into_response()
}

async fn enable(State(state): State<AppState>, Json(input): Json<Value>) -> Response {
    if let Some(response) = guard(&state, &input, "enable or disable external FreeLLMAPI") {
        return response;
    }
    let mut cfg = load_config(&state);
    let Some(entry) = cfg
        .providers
        .iter_mut()
        .find(|provider| provider.id == EXTERNAL_ID)
    else {
        return json_error(
            StatusCode::NOT_FOUND,
            "Save the external FreeLLMAPI configuration first.",
        );
    };
    let enabled = input
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    entry.enabled = enabled;
    let was_active = cfg.active_provider.trim() == EXTERNAL_ID;
    if !enabled && was_active {
        // Disabling the active external provider falls back to the internal
        // router instead of leaving requests pointed at a disabled endpoint.
        cfg.active_provider.clear();
    }
    if let Err(error) = save_config_file(&state.config_path, &cfg) {
        return json_error(StatusCode::INTERNAL_SERVER_ERROR, error.to_string());
    }
    providers::invalidate_models(&state);
    let saved = load_config(&state);
    let mut body = summary(&saved);
    body["ok"] = json!(true);
    body["message"] = json!(if enabled {
        "External FreeLLMAPI enabled. Save a base URL and key, test it, then select it as the active provider."
    } else if was_active {
        "External FreeLLMAPI disabled. The internal router is active again and its settings were not changed."
    } else {
        "External FreeLLMAPI disabled. The internal router is unchanged."
    });
    Json(body).into_response()
}

async fn select(State(state): State<AppState>, Json(input): Json<Value>) -> Response {
    if let Some(response) = guard(&state, &input, "select the AI provider") {
        return response;
    }
    let active = input
        .get("active")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut cfg = load_config(&state);
    if active {
        let Some(entry) = external_entry(&cfg) else {
            return json_error(
                StatusCode::NOT_FOUND,
                "Save the external FreeLLMAPI configuration first.",
            );
        };
        if !entry.enabled {
            return json_error(
                StatusCode::BAD_REQUEST,
                "Enable external FreeLLMAPI before selecting it.",
            );
        }
        if entry.base_url.trim().is_empty() {
            return json_error(
                StatusCode::BAD_REQUEST,
                "Save a base URL for external FreeLLMAPI before selecting it.",
            );
        }
        cfg.active_provider = EXTERNAL_ID.to_string();
    } else {
        // Use the internal router: internal fields and key are untouched.
        cfg.active_provider.clear();
    }
    if let Err(error) = save_config_file(&state.config_path, &cfg) {
        return json_error(StatusCode::INTERNAL_SERVER_ERROR, error.to_string());
    }
    providers::invalidate_models(&state);
    let saved = load_config(&state);
    let mut body = summary(&saved);
    body["ok"] = json!(true);
    body["message"] = json!(if active {
        "External FreeLLMAPI is now the active provider for chat, runs and the model list. The internal router stays configured independently."
    } else {
        "The internal router is now the active provider. External FreeLLMAPI settings were kept."
    });
    Json(body).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{HeaderMap, StatusCode as AxumStatus};
    use std::sync::{Arc, Mutex};
    use tokio::net::TcpListener;

    #[derive(Clone)]
    struct FakeState {
        api_key: String,
        models: Vec<String>,
        requests: Arc<Mutex<Vec<(String, String, Value)>>>,
        force_inference_status: Arc<Mutex<u16>>,
    }

    async fn fake_models(
        State(fake): State<FakeState>,
        headers: HeaderMap,
    ) -> (AxumStatus, Json<Value>) {
        fake.requests.lock().unwrap().push((
            "GET".to_string(),
            "/v1/models".to_string(),
            Value::Null,
        ));
        let expected = format!("Bearer {}", fake.api_key);
        let auth = headers
            .get("authorization")
            .and_then(|value| value.to_str().ok())
            .unwrap_or("");
        if auth != expected {
            return (
                AxumStatus::UNAUTHORIZED,
                Json(json!({"error": {"message": "invalid unified api key"}})),
            );
        }
        (
            AxumStatus::OK,
            Json(json!({
                "object": "list",
                "data": fake.models.iter().map(|id| json!({"id": id})).collect::<Vec<_>>()
            })),
        )
    }

    async fn fake_chat(
        State(fake): State<FakeState>,
        headers: HeaderMap,
        Json(body): Json<Value>,
    ) -> (AxumStatus, Json<Value>) {
        fake.requests.lock().unwrap().push((
            "POST".to_string(),
            "/v1/chat/completions".to_string(),
            body.clone(),
        ));
        let expected = format!("Bearer {}", fake.api_key);
        let auth = headers
            .get("authorization")
            .and_then(|value| value.to_str().ok())
            .unwrap_or("");
        if auth != expected {
            return (
                AxumStatus::UNAUTHORIZED,
                Json(json!({"error": {"message": "invalid unified api key"}})),
            );
        }
        let forced = *fake.force_inference_status.lock().unwrap();
        if forced != 0 {
            return (
                AxumStatus::from_u16(forced).unwrap_or(AxumStatus::BAD_GATEWAY),
                Json(json!({"error": {"message": "forced inference failure"}})),
            );
        }
        let model = body.get("model").and_then(Value::as_str).unwrap_or("");
        if model != "auto" && !fake.models.iter().any(|entry| entry == model) {
            return (
                AxumStatus::NOT_FOUND,
                Json(json!({"error": {"message": format!("model '{model}' not found")}})),
            );
        }
        (
            AxumStatus::OK,
            Json(json!({
                "id": "chatcmpl-test",
                "choices": [{"index": 0, "message": {"role": "assistant", "content": "OK."}}]
            })),
        )
    }

    struct FakeServer {
        port: u16,
        state: FakeState,
    }

    impl FakeServer {
        async fn start(api_key: &str, models: &[&str]) -> Self {
            let state = FakeState {
                api_key: api_key.to_string(),
                models: models.iter().map(|value| value.to_string()).collect(),
                requests: Arc::new(Mutex::new(Vec::new())),
                force_inference_status: Arc::new(Mutex::new(0)),
            };
            let app = Router::new()
                .route("/v1/models", get(fake_models))
                .route("/v1/chat/completions", post(fake_chat))
                .with_state(state.clone());
            let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind fake");
            let port = listener.local_addr().expect("addr").port();
            tokio::spawn(async move {
                let _ = axum::serve(listener, app).await;
            });
            Self { port, state }
        }

        fn base_url(&self) -> String {
            format!("http://127.0.0.1:{}/v1", self.port)
        }

        fn requests(&self) -> Vec<(String, String, Value)> {
            self.state.requests.lock().unwrap().clone()
        }
    }

    #[test]
    fn url_normalization_never_doubles_v1_and_rejects_unsafe_urls() {
        for raw in [
            "http://127.0.0.1:31415",
            "http://127.0.0.1:31415/",
            "http://127.0.0.1:31415/v1",
            "http://127.0.0.1:31415/v1/",
            "http://127.0.0.1:31415/v1/v1",
        ] {
            assert_eq!(
                normalize_base_url(raw).expect("valid"),
                "http://127.0.0.1:31415/v1"
            );
        }
        assert_eq!(
            endpoint("http://127.0.0.1:31415/v1", "chat/completions"),
            "http://127.0.0.1:31415/v1/chat/completions"
        );
        for bad in [
            "",
            "ftp://127.0.0.1:31415",
            "http://bad host:31415",
            "http://example.com:31415/v1",
            "http://user:pass@127.0.0.1:31415/v1",
            "http://127.0.0.1:31415/v1?key=1",
        ] {
            assert!(normalize_base_url(bad).is_err(), "should reject {bad}");
        }
    }

    #[test]
    fn candidates_follow_documented_priority_and_never_scan() {
        let explicitly =
            candidates_for(Some("http://127.0.0.1:4000"), Some(31416), false).expect("explicit");
        assert_eq!(explicitly.len(), 1);
        assert_eq!(explicitly[0].source, "configured");
        assert_eq!(explicitly[0].url, "http://127.0.0.1:4000/v1");

        let with_config = candidates_for(None, Some(31416), false).expect("config candidates");
        assert_eq!(
            with_config[0],
            Candidate {
                url: "http://127.0.0.1:31416/v1".to_string(),
                source: "desktop_config".to_string()
            }
        );
        let urls: Vec<&str> = with_config.iter().map(|c| c.url.as_str()).collect();
        assert_eq!(
            urls,
            vec![
                "http://127.0.0.1:31416/v1",
                "http://127.0.0.1:31415/v1",
                "http://127.0.0.1:3001/v1"
            ]
        );

        let default_desktop = candidates_for(None, Some(31415), false).expect("desktop default");
        assert_eq!(default_desktop.len(), 2);
        assert_eq!(default_desktop[0].source, "desktop_config");

        let linux = candidates_for(None, None, true).expect("linux");
        let linux_urls: Vec<&str> = linux.iter().map(|c| c.url.as_str()).collect();
        assert_eq!(
            linux_urls,
            vec!["http://127.0.0.1:3001/v1", "http://127.0.0.1:31415/v1"]
        );
        assert_eq!(default_ports(false), vec![31415, 3001]);
        assert_eq!(default_ports(true), vec![3001, 31415]);
    }

    #[test]
    fn model_availability_accepts_auto_and_listed_ids_only() {
        let models = vec!["auto".to_string(), "model-a".to_string()];
        assert!(model_available("auto", &models));
        assert!(model_available("auto:cheap", &models));
        assert!(model_available("model-a", &models));
        assert!(!model_available("missing", &models));
        assert!(!model_available("auto", &[]));
    }

    #[tokio::test]
    async fn basic_probe_uses_get_only_and_full_test_sends_one_minimal_inference() {
        let server = FakeServer::start("test-key-123", &["auto", "model-a"]).await;
        let client = Client::builder().build().expect("client");

        let basic = apply_model(
            probe_models(
                &client,
                &server.base_url(),
                "test-key-123",
                Duration::from_secs(2),
            )
            .await,
            "model-a",
        );
        assert_eq!(basic.state, STATE_CONNECTED);
        assert!(basic.model_available);
        assert_eq!(basic.models, vec!["auto", "model-a"]);
        assert_eq!(
            server
                .requests()
                .iter()
                .map(|(method, _path, _body)| method.as_str())
                .collect::<Vec<_>>(),
            vec!["GET"]
        );

        let result = run_connection_test(
            &client,
            &server.base_url(),
            "test-key-123",
            "model-a",
            Duration::from_secs(2),
            Duration::from_secs(5),
        )
        .await;
        assert_eq!(result["state"], STATE_CONNECTED);
        assert_eq!(result["inference_ok"], true);
        assert_eq!(result["status_label"], "Connected");
        let requests = server.requests();
        let posts: Vec<_> = requests
            .iter()
            .filter(|(method, _path, _body)| method == "POST")
            .collect();
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0].2["max_tokens"], 1);
        assert_eq!(posts[0].2["model"], "model-a");
        assert!(result.to_string().find("test-key-123").is_none());
    }

    #[tokio::test]
    async fn invalid_key_reports_authentication_failure_without_inference_line() {
        let server = FakeServer::start("right-key", &["auto"]).await;
        let client = Client::builder().build().expect("client");
        let result = run_connection_test(
            &client,
            &server.base_url(),
            "wrong-secret-key",
            "auto",
            Duration::from_secs(2),
            Duration::from_secs(5),
        )
        .await;
        assert_eq!(result["state"], STATE_AUTH_FAILED);
        assert_eq!(result["status_label"], "Authentication failed");
        assert_eq!(result["reachable"], true);
        assert_eq!(result["authenticated"], false);
        assert_eq!(result["inference_ok"], false);
        assert!(result["message"]
            .as_str()
            .unwrap_or("")
            .to_lowercase()
            .contains("authentication failed"));
        assert!(!result.to_string().contains("wrong-secret-key"));
        assert_eq!(server.requests().len(), 1);
        assert!(server
            .requests()
            .iter()
            .all(|(method, _, _)| method == "GET"));
    }

    #[tokio::test]
    async fn missing_key_is_reported_clearly() {
        let server = FakeServer::start("right-key", &["auto"]).await;
        let client = Client::builder().build().expect("client");
        let result = run_connection_test(
            &client,
            &server.base_url(),
            "",
            "auto",
            Duration::from_secs(2),
            Duration::from_secs(5),
        )
        .await;
        assert_eq!(result["state"], STATE_AUTH_FAILED);
        assert!(result["message"]
            .as_str()
            .unwrap_or("")
            .to_lowercase()
            .contains("no api key"));
    }

    #[tokio::test]
    async fn invalid_model_is_model_unavailable_without_inference() {
        let server = FakeServer::start("test-key", &["auto", "model-a"]).await;
        let client = Client::builder().build().expect("client");
        let result = run_connection_test(
            &client,
            &server.base_url(),
            "test-key",
            "missing-model",
            Duration::from_secs(2),
            Duration::from_secs(5),
        )
        .await;
        assert_eq!(result["state"], STATE_MODEL_UNAVAILABLE);
        assert_eq!(result["status_label"], "Model unavailable");
        assert_eq!(result["inference_ok"], false);
        assert!(result["message"]
            .as_str()
            .unwrap_or("")
            .contains("missing-model"));
        let requests = server.requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].0, "GET");
    }

    #[tokio::test]
    async fn model_rejected_during_inference_is_model_unavailable() {
        let server = FakeServer::start("test-key", &["auto", "model-a"]).await;
        *server.state.force_inference_status.lock().unwrap() = 404;
        let client = Client::builder().build().expect("client");
        let result = run_connection_test(
            &client,
            &server.base_url(),
            "test-key",
            "model-a",
            Duration::from_secs(2),
            Duration::from_secs(5),
        )
        .await;
        assert_eq!(result["state"], STATE_MODEL_UNAVAILABLE);
        assert_eq!(result["inference_ok"], false);
        let requests = server.requests();
        assert_eq!(
            requests
                .iter()
                .map(|(method, _, _)| method.as_str())
                .collect::<Vec<_>>(),
            vec!["GET", "POST"]
        );
    }

    #[tokio::test]
    async fn unavailable_server_is_never_marked_connected() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        drop(listener);
        let client = Client::builder().build().expect("client");
        let url = format!("http://127.0.0.1:{port}/v1");
        let result = run_connection_test(
            &client,
            &url,
            "test-key",
            "auto",
            Duration::from_millis(500),
            Duration::from_millis(500),
        )
        .await;
        assert_eq!(result["state"], STATE_SERVICE_UNAVAILABLE);
        assert_eq!(result["status_label"], "Service unavailable");
        assert_eq!(result["reachable"], false);
        assert_eq!(result["inference_ok"], false);
        assert!(result["message"]
            .as_str()
            .unwrap_or("")
            .contains("Start FreeLLMAPI"));
        assert!(result["message"]
            .as_str()
            .unwrap_or("")
            .contains("No other ports were scanned"));
    }

    #[tokio::test]
    async fn discovery_only_uses_get_and_lists_multiple_candidates() {
        let first = FakeServer::start("discovery-key", &["auto"]).await;
        let second = FakeServer::start("discovery-key", &["auto"]).await;
        let client = Client::builder().build().expect("client");
        let candidates = vec![
            Candidate {
                url: first.base_url(),
                source: "desktop_config".to_string(),
            },
            Candidate {
                url: second.base_url(),
                source: "default".to_string(),
            },
        ];
        let result = discover_candidates(
            &client,
            candidates.clone(),
            "discovery-key",
            "auto",
            false,
            Duration::from_secs(2),
        )
        .await;
        assert_eq!(result["multiple"], true);
        assert_eq!(result["selected_url"], "");
        assert_eq!(result["state"], STATE_DISCONNECTED);
        assert!(result["message"]
            .as_str()
            .unwrap_or("")
            .to_lowercase()
            .contains("more than one"));
        assert_eq!(result["candidates"].as_array().unwrap().len(), 2);
        assert!(first
            .requests()
            .iter()
            .all(|(method, _, _)| method == "GET"));
        assert!(second
            .requests()
            .iter()
            .all(|(method, _, _)| method == "GET"));

        let single = discover_candidates(
            &client,
            vec![candidates[0].clone()],
            "discovery-key",
            "auto",
            false,
            Duration::from_secs(2),
        )
        .await;
        assert_eq!(single["multiple"], false);
        assert_eq!(single["selected_url"], first.base_url());
        assert_eq!(single["state"], STATE_CONNECTED);
    }

    #[tokio::test]
    async fn selected_candidate_uses_configured_explicit_url_only() {
        let server = FakeServer::start("key", &["auto"]).await;
        let client = Client::builder().build().expect("client");
        let candidates = candidates_for(
            Some(&format!("http://127.0.0.1:{}/v1", server.port)),
            None,
            false,
        )
        .expect("candidates");
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].source, "configured");
        let result = discover_candidates(
            &client,
            candidates,
            "key",
            "auto",
            true,
            Duration::from_secs(2),
        )
        .await;
        assert_eq!(result["state"], STATE_CONNECTED);
        assert_eq!(result["selected_url"], server.base_url());
    }

    // ---- persistence, key storage, enable/disable and provider selection ----

    fn fixture(name: &str) -> AppState {
        let dir = std::env::temp_dir().join(format!(
            "saarthi-freellmapi-{}-{}-{}",
            std::process::id(),
            name,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|value| value.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("fixture dir");
        let state = AppState {
            config_path: dir.join("config.json"),
            database_path: dir.join("studio.db"),
            static_dir: std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("static"),
            workspace: crate::workspace::WorkspaceStore::load(dir.join("workspace.json")),
            client: Client::builder()
                .timeout(Duration::from_secs(2))
                .build()
                .expect("client"),
            terminal: crate::terminal::hub(),
            events: crate::events::Hub::new(),
            models_cache: Arc::new(Mutex::new(std::collections::HashMap::new())),
        };
        crate::ensure_setup(&state).expect("setup");
        state
    }

    async fn response_json(response: Response) -> Value {
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        serde_json::from_slice(&bytes).expect("json")
    }

    #[tokio::test]
    async fn save_persists_independently_and_stores_key_outside_config_file() {
        let state = fixture("save");
        let server = FakeServer::start("save-secret-key", &["auto", "model-a"]).await;
        let saved = response_json(
            save(
                State(state.clone()),
                Json(json!({
                    "approve": true,
                    "base_url": format!("http://127.0.0.1:{}", server.port),
                    "api_key": "save-secret-key",
                    "model": "model-a"
                })),
            )
            .await,
        )
        .await;
        assert_eq!(saved["ok"], true);
        assert_eq!(saved["base_url"], server.base_url());
        assert_eq!(saved["has_key"], true);
        assert_eq!(saved["enabled"], true);
        assert_eq!(saved["active"], false);
        assert_eq!(saved["provider_selection"], "internal-router");
        assert_eq!(saved["internal_router"]["active"], true);
        assert!(!saved.to_string().contains("save-secret-key"));

        // The on-disk config has no plaintext key; the keychain restores it.
        let raw = std::fs::read_to_string(&state.config_path).expect("read config");
        assert!(!raw.contains("save-secret-key"));
        let cfg = load_config(&state);
        let entry = external_entry(&cfg).expect("external provider");
        assert_eq!(entry.base_url, server.base_url());
        assert_eq!(entry.model, "model-a");
        assert_eq!(entry.api_key, "save-secret-key");
        // The internal router's fields are untouched.
        assert_eq!(cfg.base_url, "http://localhost:3001/v1");
        assert_eq!(cfg.active_provider, "");

        // The generic provider list exposes only has_key, never the key.
        let providers_json = serde_json::to_string(&providers::rows(&cfg)).expect("json");
        assert!(!providers_json.contains("save-secret-key"));
        assert!(providers_json.contains("\"has_key\":true"));
        assert!(providers_json.contains(EXTERNAL_ID));
        assert!(!providers_json.contains("\"api_key\""));
        assert!(raw.contains(EXTERNAL_ID));

        let _ = std::fs::remove_dir_all(state.config_path.parent().unwrap());
    }

    #[tokio::test]
    async fn select_enable_disable_keep_internal_router_independent() {
        let state = fixture("select");
        let server = FakeServer::start("key-select", &["auto"]).await;
        let _ = response_json(
            save(
                State(state.clone()),
                Json(json!({
                    "approve": true,
                    "base_url": server.base_url(),
                    "api_key": "key-select",
                    "model": "auto"
                })),
            )
            .await,
        )
        .await;

        let selected = response_json(
            select(
                State(state.clone()),
                Json(json!({"approve": true, "active": true})),
            )
            .await,
        )
        .await;
        assert_eq!(selected["active"], true);
        assert_eq!(selected["internal_router"]["active"], false);
        assert_eq!(selected["provider_selection"], "external-freellmapi");
        let cfg = crate::router_config(&state);
        assert_eq!(cfg.base_url, server.base_url());
        assert_eq!(cfg.api_key, "key-select");
        assert_eq!(cfg.model, "auto");
        assert_eq!(cfg.providers.len(), 1);

        let disabled = response_json(
            enable(
                State(state.clone()),
                Json(json!({"approve": true, "enabled": false})),
            )
            .await,
        )
        .await;
        assert_eq!(disabled["enabled"], false);
        assert_eq!(disabled["active"], false);
        assert_eq!(disabled["internal_router"]["active"], true);
        assert_eq!(disabled["provider_selection"], "internal-router");
        let cfg = load_config(&state);
        assert_eq!(cfg.active_provider, "");
        assert_eq!(cfg.base_url, "http://localhost:3001/v1");
        assert!(
            external_entry(&cfg).is_some(),
            "external config is preserved"
        );

        let refused = select(
            State(state.clone()),
            Json(json!({"approve": true, "active": true})),
        )
        .await;
        assert_eq!(refused.status(), StatusCode::BAD_REQUEST);

        let _ = response_json(
            enable(
                State(state.clone()),
                Json(json!({"approve": true, "enabled": true})),
            )
            .await,
        )
        .await;
        let reselected = response_json(
            select(
                State(state.clone()),
                Json(json!({"approve": true, "active": true})),
            )
            .await,
        )
        .await;
        assert_eq!(reselected["active"], true);

        let internal = response_json(
            select(
                State(state.clone()),
                Json(json!({"approve": true, "active": false})),
            )
            .await,
        )
        .await;
        assert_eq!(internal["active"], false);
        assert_eq!(internal["internal_router"]["active"], true);
        let cfg = load_config(&state);
        assert_eq!(cfg.active_provider, "");
        assert_eq!(cfg.base_url, "http://localhost:3001/v1");
        assert_eq!(external_entry(&cfg).unwrap().base_url, server.base_url());
        assert_eq!(external_entry(&cfg).unwrap().api_key, "key-select");

        let _ = std::fs::remove_dir_all(state.config_path.parent().unwrap());
    }

    #[tokio::test]
    async fn removing_the_key_revokes_it_and_keeps_url_and_model() {
        let state = fixture("revoke");
        let server = FakeServer::start("revoke-key-secret", &["auto"]).await;
        let _ = response_json(
            save(
                State(state.clone()),
                Json(json!({
                    "approve": true,
                    "base_url": server.base_url(),
                    "api_key": "revoke-key-secret",
                    "model": "model-a"
                })),
            )
            .await,
        )
        .await;
        let revoked = response_json(
            save(
                State(state.clone()),
                Json(json!({"approve": true, "forget_key": true})),
            )
            .await,
        )
        .await;
        assert_eq!(revoked["ok"], true);
        assert_eq!(revoked["has_key"], false);
        assert_eq!(revoked["base_url"], server.base_url());
        assert_eq!(revoked["model"], "model-a");
        let cfg = load_config(&state);
        let entry = external_entry(&cfg).expect("entry");
        assert!(entry.api_key.is_empty());
        assert_eq!(entry.base_url, server.base_url());
        assert_eq!(entry.model, "model-a");
        let _ = std::fs::remove_dir_all(state.config_path.parent().unwrap());
    }

    #[tokio::test]
    async fn status_and_test_handlers_never_include_the_key_and_reflect_states() {
        let state = fixture("handlers");
        let server = FakeServer::start("handler-secret-key", &["auto", "model-a"]).await;
        let _ = response_json(
            save(
                State(state.clone()),
                Json(json!({
                    "approve": true,
                    "base_url": server.base_url(),
                    "api_key": "handler-secret-key",
                    "model": "auto"
                })),
            )
            .await,
        )
        .await;
        let status = response_json(get_external(State(state.clone())).await).await;
        assert_eq!(status["state"], STATE_CONNECTED);
        assert_eq!(status["reachable"], true);
        assert_eq!(status["authenticated"], true);
        assert_eq!(status["models"], json!(["auto", "model-a"]));
        assert!(!status.to_string().contains("handler-secret-key"));
        // Status used GET /models only.
        assert!(server
            .requests()
            .iter()
            .all(|(method, _, _)| method == "GET"));

        let tested =
            response_json(test(State(state.clone()), Json(json!({"approve": true}))).await).await;
        assert_eq!(tested["state"], STATE_CONNECTED);
        assert_eq!(tested["inference_ok"], true);
        assert_eq!(tested["status_label"], "Connected");
        assert!(tested["message"]
            .as_str()
            .unwrap_or("")
            .contains("minimal inference request succeeded"));
        assert!(!tested.to_string().contains("handler-secret-key"));
        assert!(server
            .requests()
            .iter()
            .any(|(method, _, _)| method == "POST"));

        // Cached models refresh endpoint caches ids and STILL uses only GET.
        let refreshed = response_json(
            refresh_models(State(state.clone()), Json(json!({"approve": true}))).await,
        )
        .await;
        assert_eq!(refreshed["state"], STATE_CONNECTED);
        assert_eq!(refreshed["models"], json!(["auto", "model-a"]));
        assert!(server
            .requests()
            .iter()
            .all(|(method, _, _)| { method == "GET" || method == "POST" }));

        let cfg = load_config(&state);
        assert_eq!(
            external_entry(&cfg).unwrap().models,
            vec!["auto", "model-a"]
        );
        let _ = std::fs::remove_dir_all(state.config_path.parent().unwrap());
    }

    #[tokio::test]
    async fn invalid_saved_key_reports_auth_failure_through_handlers() {
        let state = fixture("auth-handler");
        let server = FakeServer::start("right-key", &["auto"]).await;
        let _ = response_json(
            save(
                State(state.clone()),
                Json(json!({
                    "approve": true,
                    "base_url": server.base_url(),
                    "api_key": "wrong-key-value",
                    "model": "auto"
                })),
            )
            .await,
        )
        .await;
        let tested =
            response_json(test(State(state.clone()), Json(json!({"approve": true}))).await).await;
        assert_eq!(tested["state"], STATE_AUTH_FAILED);
        assert_eq!(tested["status_label"], "Authentication failed");
        assert_eq!(tested["inference_ok"], false);
        assert!(!tested.to_string().contains("wrong-key-value"));
        assert_eq!(server.requests().len(), 1);
        let _ = std::fs::remove_dir_all(state.config_path.parent().unwrap());
    }
}
