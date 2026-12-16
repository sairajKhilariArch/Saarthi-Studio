//! Local inference: detect, inspect and use an Ollama or Colibri runtime on
//! this machine.
//!
//! The adapter keeps local inference separate from the remote router: a chat
//! or agent run that selected a local model talks ONLY to the configured
//! local endpoint and never silently falls back to a remote provider — an
//! unreachable runtime is a visible error with setup guidance. Model data
//! always comes from the runtime itself (`/api/tags`/`/api/version` for Ollama,
//! `/v1/models` for Colibri and other OpenAI-compatible servers); nothing here
//! invents models. `pull` is an explicit user action for Ollama; Colibri owns
//! its model downloads and is told so instead of pretending it can pull.
//!
//! Hardware diagnostics are best-effort and platform-aware: anything that
//! cannot be determined is reported as missing/Unknown rather than guessed.

use axum::extract::{Query as AxumQuery, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::time::Duration;

use crate::capabilities;
use crate::AppState;

/// Longer than most local chats take to think; each request carries its own
/// timeout because the adapter uses its own client (the shared AppState
/// client is capped at 120s, too short for local generation).
const CHAT_TIMEOUT: Duration = Duration::from_secs(600);
const DETECT_TIMEOUT: Duration = Duration::from_secs(4);
/// Embedding one batch is fast next to generation, but a cold model still has to
/// load before it answers.
const EMBED_TIMEOUT: Duration = Duration::from_secs(120);
const PULL_TIMEOUT_ALL_TURNS: Duration = Duration::from_secs(1800);

fn client() -> &'static reqwest::Client {
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(1800))
            .build()
            .unwrap_or_default()
    })
}

fn base_url_of(state: &AppState) -> String {
    crate::load_config(state)
        .local_base_url
        .trim()
        .trim_end_matches('/')
        .to_string()
}

// ---------------------------------------------------------------------------
// Runtime detection and model discovery

/// GET /api/version → {"version":"0.3.14"} — the reachability probe.
pub(crate) async fn fetch_version(base_url: &str) -> Result<String, String> {
    let url = format!("{base_url}/api/version");
    let response = client()
        .get(&url)
        .timeout(DETECT_TIMEOUT)
        .send()
        .await
        .map_err(|e| format!("Cannot reach the local runtime at {base_url}: {e}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "The local runtime answered HTTP {}.",
            response.status().as_u16()
        ));
    }
    let body: Value = response
        .json()
        .await
        .map_err(|e| format!("The local runtime version response was unreadable: {e}"))?;
    Ok(body
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string())
}

/// GET /api/tags → {"models":[{name,size,digest,details:{...}}]}
async fn fetch_ollama_models(base_url: &str) -> Result<Vec<Value>, String> {
    let url = format!("{base_url}/api/tags");
    let response = client()
        .get(&url)
        .timeout(DETECT_TIMEOUT)
        .send()
        .await
        .map_err(|e| format!("Cannot list models from {base_url}: {e}"))?;
    let status = response.status();
    let body: Value = response
        .json()
        .await
        .map_err(|e| format!("Model listing (HTTP {status}) was unreadable: {e}"))?;
    if !status.is_success() {
        return Err(format!(
            "Model listing failed with HTTP {}.",
            status.as_u16()
        ));
    }
    Ok(body
        .get("models")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default())
}

/// Colibri (and other local OpenAI-compatible servers) expose `/v1/models`.
/// `/v1` is appended unless the configured endpoint already ends in it, so both
/// `http://127.0.0.1:8000` and `http://127.0.0.1:8000/v1` work.
fn openai_base(base_url: &str) -> String {
    let base = base_url.trim().trim_end_matches('/');
    if base.ends_with("/v1") {
        base.to_string()
    } else {
        format!("{base}/v1")
    }
}

async fn fetch_openai_models(base_url: &str) -> Result<Vec<Value>, String> {
    let url = format!("{}/models", openai_base(base_url));
    let response = client()
        .get(&url)
        .timeout(DETECT_TIMEOUT)
        .send()
        .await
        .map_err(|e| format!("Cannot list models from {url}: {e}"))?;
    let status = response.status();
    let body: Value = response.json().await.map_err(|e| {
        format!("OpenAI-compatible model listing (HTTP {status}) was unreadable: {e}")
    })?;
    if !status.is_success() {
        return Err(format!(
            "OpenAI-compatible model listing failed with HTTP {}.",
            status.as_u16()
        ));
    }
    let rows = body
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| "The runtime's /v1/models response had no data array.".to_string())?;
    Ok(rows
        .iter()
        .filter_map(|row| {
            let id = row.get("id").and_then(Value::as_str)?.trim();
            if id.is_empty() {
                return None;
            }
            Some(json!({
                "name": id,
                "id": id,
                "size": Value::Null,
                "digest": "",
                "details": {
                    "family": row.get("owned_by").and_then(Value::as_str).unwrap_or("unknown"),
                    "parameter_size": "unknown",
                    "quantization_level": "unknown",
                },
            }))
        })
        .collect())
}

/// What answered on the endpoint. Ollama and Colibri are both local, but they
/// speak different protocols; callers must not guess from the URL alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RuntimeFlavor {
    Ollama,
    OpenAiCompatible,
}

#[derive(Debug, Clone)]
pub(crate) struct RuntimeDetection {
    pub(crate) flavor: RuntimeFlavor,
    pub(crate) name: String,
    pub(crate) version: String,
    pub(crate) models: Vec<Value>,
}

/// Probe Ollama first, then the OpenAI-compatible surface. Nothing is invented:
/// a detected runtime is one whose own model list answered successfully.
pub(crate) async fn detect_runtime(base_url: &str) -> Result<RuntimeDetection, String> {
    let ollama_error = match fetch_version(base_url).await {
        Ok(version) => {
            return Ok(RuntimeDetection {
                flavor: RuntimeFlavor::Ollama,
                name: "Ollama".to_string(),
                version,
                models: fetch_ollama_models(base_url).await.unwrap_or_default(),
            });
        }
        Err(error) => error,
    };
    match fetch_openai_models(base_url).await {
        Ok(models) => {
            let colibri = models.iter().any(|model| {
                model
                    .get("name")
                    .and_then(Value::as_str)
                    .map(|name| name.to_ascii_lowercase().contains("colibri"))
                    .unwrap_or(false)
            });
            Ok(RuntimeDetection {
                flavor: RuntimeFlavor::OpenAiCompatible,
                name: if colibri {
                    "Colibri".to_string()
                } else {
                    "OpenAI-compatible local runtime".to_string()
                },
                version: "unknown".to_string(),
                models,
            })
        }
        Err(_) => Err(ollama_error),
    }
}

/// The runtime's installed models. Ollama's native listing is preferred; a
/// Colibri/OpenAI-compatible `/v1/models` list is the fallback.
pub(crate) async fn fetch_models(base_url: &str) -> Result<Vec<Value>, String> {
    match fetch_ollama_models(base_url).await {
        Ok(models) => Ok(models),
        Err(ollama_error) => match fetch_openai_models(base_url).await {
            Ok(models) => Ok(models),
            Err(_) => Err(ollama_error),
        },
    }
}

/// POST /api/show → the runtime's own description of one installed model,
/// including the `capabilities` list and the model's real context length.
pub(crate) async fn fetch_show(base_url: &str, model: &str) -> Result<Value, String> {
    let url = format!("{base_url}/api/show");
    let response = client()
        .post(&url)
        .timeout(DETECT_TIMEOUT)
        .json(&json!({ "name": model }))
        .send()
        .await
        .map_err(|e| format!("Cannot describe {model} on the local runtime: {e}"))?;
    let status = response.status();
    let body: Value = response
        .json()
        .await
        .map_err(|e| format!("The description of {model} (HTTP {status}) was unreadable: {e}"))?;
    if !status.is_success() {
        return Err(format!(
            "The runtime answered HTTP {} when asked about {model}.",
            status.as_u16()
        ));
    }
    Ok(body)
}

/// One embedding vector from a provider-shaped `embedding`/`embeddings` value.
fn vector_of(value: Option<&Value>) -> Option<Vec<f32>> {
    let list = value?.as_array()?;
    let vector: Vec<f32> = list
        .iter()
        .filter_map(Value::as_f64)
        .map(|value| value as f32)
        .collect();
    if vector.is_empty() {
        None
    } else {
        Some(vector)
    }
}

/// The runtime's own refusal, named for a user: a missing model is told the pull
/// command, anything else keeps the runtime's HTTP status and its sentence.
fn embed_error(model: &str, status: u16, body: &Value) -> String {
    let detail = body
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if detail.to_lowercase().contains("not found") {
        return format!("The local runtime does not have {model} — run `ollama pull {model}`.");
    }
    if detail.is_empty() {
        format!("The local runtime answered HTTP {status} when asked to embed with {model}.")
    } else {
        format!("The local runtime answered HTTP {status} for {model}: {detail}")
    }
}

fn missing_embedding(model: &str) -> String {
    format!(
        "The local runtime returned no embedding for {model} — is `{model}` an embedding \
         model? (`ollama pull {model}`)"
    )
}

/// Embed text through the runtime on this machine, so semantic indexing works
/// with no router and no API key.
///
/// Ollama's current shape is one `POST /api/embed` with every input and one
/// array back per input. An older build answers that path 404 and listens only
/// on `/api/embeddings`, one prompt per request; a 404 that does not name a
/// missing model falls back to it rather than failing a machine whose model
/// works. A missing model is not retried the other way, and a short or empty
/// answer is an error instead of a silently shorter list.
pub(crate) async fn embed_texts(
    base_url: &str,
    model: &str,
    texts: &[String],
) -> Result<Vec<Vec<f32>>, String> {
    if texts.is_empty() {
        return Ok(Vec::new());
    }
    let url = format!("{base_url}/api/embed");
    let response = client()
        .post(&url)
        .timeout(EMBED_TIMEOUT)
        .json(&json!({ "model": model, "input": texts }))
        .send()
        .await
        .map_err(|e| format!("Cannot reach the local runtime at {base_url}: {e}"))?;
    let status = response.status();
    let body: Value = response.json().await.unwrap_or(Value::Null);
    if status.as_u16() == 404 {
        let named = body
            .get("error")
            .and_then(Value::as_str)
            .map(|error| error.to_lowercase().contains("not found"))
            .unwrap_or(false);
        if !named {
            return embed_one_by_one(base_url, model, texts).await;
        }
    }
    if !status.is_success() {
        return Err(embed_error(model, status.as_u16(), &body));
    }
    let items = body
        .get("embeddings")
        .and_then(Value::as_array)
        .ok_or_else(|| missing_embedding(model))?;
    if items.len() != texts.len() {
        return Err(format!(
            "The local runtime returned {} embeddings for {} inputs.",
            items.len(),
            texts.len()
        ));
    }
    let mut vectors = Vec::with_capacity(items.len());
    for item in items {
        vectors.push(vector_of(Some(item)).ok_or_else(|| missing_embedding(model))?);
    }
    Ok(vectors)
}

/// The pre-`/api/embed` shape: `{model, prompt}` in, `{embedding}` out, one
/// input at a time. Sequential on purpose — an old runtime is a small machine
/// and the caller's batch is already capped.
async fn embed_one_by_one(
    base_url: &str,
    model: &str,
    texts: &[String],
) -> Result<Vec<Vec<f32>>, String> {
    let url = format!("{base_url}/api/embeddings");
    let mut vectors = Vec::with_capacity(texts.len());
    for text in texts {
        let response = client()
            .post(&url)
            .timeout(EMBED_TIMEOUT)
            .json(&json!({ "model": model, "prompt": text }))
            .send()
            .await
            .map_err(|e| format!("Cannot reach the local runtime at {base_url}: {e}"))?;
        let status = response.status();
        let body: Value = response.json().await.unwrap_or(Value::Null);
        if !status.is_success() {
            return Err(embed_error(model, status.as_u16(), &body));
        }
        vectors.push(vector_of(body.get("embedding")).ok_or_else(|| missing_embedding(model))?);
    }
    Ok(vectors)
}

/// One /api/tags entry, normalized for the UI. Pure so it is testable.
pub(crate) fn model_json(entry: &Value) -> Option<Value> {
    let name = entry.get("name").and_then(Value::as_str)?.to_string();
    Some(json!({
        "name": name,
        "size_bytes": entry.get("size").and_then(Value::as_u64),
        "digest": entry.get("digest").and_then(Value::as_str).unwrap_or(""),
        "family": entry.pointer("/details/family").and_then(Value::as_str).unwrap_or("unknown"),
        "parameter_size": entry.pointer("/details/parameter_size").and_then(Value::as_str).unwrap_or("unknown"),
        "quantization": entry.pointer("/details/quantization_level").and_then(Value::as_str).unwrap_or("unknown"),
    }))
}

pub(crate) struct LocalSelection {
    pub(crate) base_url: String,
    pub(crate) selected_model: String,
    pub(crate) chat: bool,
}

pub(crate) fn selection_of(state: &AppState) -> LocalSelection {
    let cfg = crate::load_config(state);
    LocalSelection {
        base_url: cfg.local_base_url,
        selected_model: cfg.local_model,
        chat: cfg.local_chat,
    }
}

fn is_model_installed(models: &[Value], name: &str) -> bool {
    models
        .iter()
        .any(|m| m.get("name").and_then(Value::as_str) == Some(name))
}

// ---------------------------------------------------------------------------
// Local chat: POST /api/chat with stream:false (one-shot turns)

/// Build the /api/chat request body. Kept pure for tests.
pub(crate) fn chat_request_body(model: &str, messages: &[Value], stream: bool) -> Value {
    // Sampling options matter at 1.5B scale: with Ollama's defaults the runner
    // quietly aborts degenerate loops ("token repeat limit reached"), which
    // kills a run for a bad taste in one token. A real context window and a
    // light repeat penalty keep the JSON protocol stable without changing
    // model behaviour noticeably.
    json!({
        "model": model,
        "messages": messages,
        "stream": stream,
        "options": {
            "num_ctx": 8192,
            "num_predict": 2048,
            "repeat_penalty": 1.1,
            "temperature": 0.4,
        },
    })
}

/// Text out of an OpenAI-shaped `error` field, which is either a string or an
/// object with a `message`.
fn error_text(body: &Value) -> String {
    match body.get("error") {
        Some(Value::String(text)) => text.clone(),
        Some(error) => error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        None => String::new(),
    }
}

fn model_is_missing(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    lower.contains("model")
        && (lower.contains("not found")
            || lower.contains("not installed")
            || lower.contains("pull"))
}

/// The OpenAI-compatible request body. Colibri documents `max_tokens` and the
/// standard sampling fields; no Ollama-only `options` object is sent.
fn openai_chat_body(model: &str, messages: &[Value], stream: bool) -> Value {
    json!({
        "model": model,
        "messages": messages,
        "stream": stream,
        "temperature": 0.4,
        "max_tokens": 2048,
    })
}

fn openai_content_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(parts)) => parts
            .iter()
            .filter_map(|part| {
                part.get("text")
                    .and_then(Value::as_str)
                    .or_else(|| part.as_str())
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// One non-streaming Colibri/OpenAI-compatible chat turn. A missing model keeps
/// the runtime's own sentence rather than claiming Ollama's pull command.
async fn openai_chat_once(
    base_url: &str,
    model: &str,
    messages: &[Value],
) -> Result<(String, i64), String> {
    let url = format!("{}/chat/completions", openai_base(base_url));
    let response = client()
        .post(&url)
        .timeout(CHAT_TIMEOUT)
        .json(&openai_chat_body(model, messages, false))
        .send()
        .await
        .map_err(|e| format!("The local runtime is unreachable at {url}: {e}"))?;
    let status = response.status();
    let body: Value = response
        .json()
        .await
        .map_err(|e| format!("Local chat HTTP {status} with an unreadable body: {e}"))?;
    let detail = error_text(&body);
    if !status.is_success() || !detail.is_empty() {
        return Err(format!(
            "Local chat failed (HTTP {}): {}",
            status.as_u16(),
            if detail.is_empty() {
                "the runtime returned no message".to_string()
            } else {
                detail
            }
        ));
    }
    let answer = openai_content_text(body.pointer("/choices/0/message/content"));
    if answer.trim().is_empty() {
        return Err(format!(
            "The local model \"{model}\" returned an empty reply."
        ));
    }
    Ok((
        answer,
        body.pointer("/usage/completion_tokens")
            .and_then(Value::as_i64)
            .unwrap_or(-1),
    ))
}

/// One non-streaming local chat turn (agent runs; streaming chat folds the
/// same endpoint's NDJSON frames separately in main.rs).
pub(crate) async fn chat_once(
    base_url: &str,
    model: &str,
    messages: &[Value],
) -> Result<(String, i64), String> {
    if model.trim().is_empty() {
        return Err("No local model is selected. Pick one on the Local AI page.".to_string());
    }
    let response = client()
        .post(format!("{base_url}/api/chat"))
        .timeout(CHAT_TIMEOUT)
        .json(&chat_request_body(model, messages, false))
        .send()
        .await
        .map_err(|e| {
            format!(
                "The local runtime is unreachable: {e}. Start Ollama (`ollama serve`) or Colibri (`coli serve`) on the configured local endpoint, then retry."
            )
        })?;
    let status = response.status();
    let body: Value = match response.json().await {
        Ok(body) => body,
        Err(error) => {
            if matches!(status.as_u16(), 404 | 405) {
                return openai_chat_once(base_url, model, messages).await;
            }
            return Err(format!(
                "Local chat HTTP {status} with an unreadable body: {error}"
            ));
        }
    };
    let detail = error_text(&body);
    // Ollama answers /api/chat; Colibri answers only the OpenAI-compatible
    // surface, so a route-level 404 falls through to it. A real "model not
    // found" keeps Ollama's actionable pull guidance instead.
    if matches!(status.as_u16(), 404 | 405) && !model_is_missing(&detail) {
        return openai_chat_once(base_url, model, messages).await;
    }
    if !detail.is_empty() {
        return Err(format!(
            "Local chat failed (HTTP {}): {detail} — if the model is missing, try `ollama pull {model}`.",
            status.as_u16()
        ));
    }
    if !status.is_success() {
        return Err(format!(
            "Local chat failed with HTTP {} — make sure model \"{model}\" exists.",
            status.as_u16()
        ));
    }
    let answer = body
        .pointer("/message/content")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if answer.trim().is_empty() {
        return Err(format!(
            "The local model \"{model}\" returned an empty reply."
        ));
    }
    Ok((
        answer,
        body.get("eval_count").and_then(Value::as_i64).unwrap_or(-1),
    ))
}

/// Fold one `/api/chat` NDJSON line into the upstream SSE payload shape the
/// shared stream parser (`parse_stream_payload`) already understands, so the
/// local runtime can feed the browser stream with zero special cases. Pure.
pub(crate) fn ndjson_to_upstream_payload(line: &str) -> Option<String> {
    let value = serde_json::from_str::<Value>(line.trim()).ok()?;
    if let Some(error) = value.get("error").and_then(Value::as_str) {
        return Some(format!(
            "data: {}\n\n",
            json!({ "error": { "message": format!("Local runtime error: {error}") } })
        ));
    }
    let content = value
        .pointer("/message/content")
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty());
    if let Some(text) = content {
        return Some(format!(
            "data: {}\n\n",
            json!({ "choices": [{ "delta": { "content": text } }] })
        ));
    }
    if value.get("done").and_then(Value::as_bool) == Some(true) {
        // Final stats frame: surface token usage when the runtime reports it.
        let tokens = value.get("eval_count").and_then(Value::as_i64);
        return tokens.map(|tokens| {
            format!(
                "data: {}\n\n",
                json!({ "usage": { "completion_tokens": tokens, "total_tokens": tokens } })
            )
        });
    }
    None
}

/// Fold one OpenAI-compatible SSE line (`data: {...}`) into the upstream frame
/// shape the shared stream parser understands. Pure.
pub(crate) fn openai_sse_to_upstream_payload(line: &str) -> Option<String> {
    let data = line.trim().strip_prefix("data:")?.trim();
    if data == "[DONE]" {
        return None;
    }
    let value = serde_json::from_str::<Value>(data).ok()?;
    let error = error_text(&value);
    if !error.is_empty() {
        return Some(format!(
            "data: {}\n\n",
            json!({ "error": { "message": format!("Local runtime error: {error}") } })
        ));
    }
    let mut frame = serde_json::Map::new();
    let text = openai_content_text(value.pointer("/choices/0/delta/content"));
    if !text.is_empty() {
        frame.insert(
            "choices".to_string(),
            json!([{ "delta": { "content": text } }]),
        );
    }
    if let Some(usage) = value.get("usage") {
        frame.insert("usage".to_string(), usage.clone());
    }
    if frame.is_empty() {
        return None;
    }
    Some(format!("data: {}\n\n", Value::Object(frame)))
}

/// Stream a Colibri/OpenAI-compatible chat completion, translating its SSE
/// frames to the same upstream payloads Ollama's NDJSON is folded into.
async fn openai_chat_stream_bytes(
    base_url: &str,
    model: &str,
    messages: &[Value],
) -> Result<futures_util::stream::BoxStream<'static, Result<bytes::Bytes, reqwest::Error>>, String>
{
    let url = format!("{}/chat/completions", openai_base(base_url));
    let response = client()
        .post(&url)
        .timeout(CHAT_TIMEOUT)
        .json(&openai_chat_body(model, messages, true))
        .send()
        .await
        .map_err(|e| format!("The local runtime is unreachable at {url}: {e}"))?;
    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        let parsed = serde_json::from_str::<Value>(&body).unwrap_or(Value::Null);
        let detail = {
            let detail = error_text(&parsed);
            if detail.is_empty() {
                body.chars().take(300).collect::<String>()
            } else {
                detail
            }
        };
        return Err(format!(
            "Local chat failed (HTTP {}): {detail}",
            status.as_u16()
        ));
    }
    type ByteStream =
        futures_util::stream::BoxStream<'static, Result<bytes::Bytes, reqwest::Error>>;
    let upstream: ByteStream = response.bytes_stream().boxed();
    Ok(futures_util::stream::unfold(
        (upstream, String::new()),
        |(mut upstream, mut carry)| async move {
            loop {
                if let Some(index) = carry.find('\n') {
                    let line: String = carry.drain(..=index).collect();
                    if let Some(payload) = openai_sse_to_upstream_payload(&line) {
                        return Some((Ok(bytes::Bytes::from(payload)), (upstream, carry)));
                    }
                    continue;
                }
                match upstream.next().await {
                    Some(Ok(chunk)) => carry.push_str(&String::from_utf8_lossy(&chunk)),
                    Some(Err(error)) => {
                        let payload = format!(
                            "data: {}\n\n",
                            json!({ "error": { "message": format!("The local runtime stream failed: {error}") } })
                        );
                        return Some((Ok(bytes::Bytes::from(payload)), (upstream, carry)));
                    }
                    None => return None,
                }
            }
        },
    )
    .boxed())
}

/// POST /api/chat with stream:true, returning the body as a byte stream of
/// upstream-shaped SSE events. On failure the stream instead carries one
/// synthetic error event and ends; the shared recorder still saves partial
/// text and the shared `finish()` frame closes the client stream.
pub(crate) async fn chat_stream_bytes(
    base_url: &str,
    model: &str,
    messages: &[Value],
) -> Result<futures_util::stream::BoxStream<'static, Result<bytes::Bytes, reqwest::Error>>, String>
{
    if model.trim().is_empty() {
        return Err("No local model is selected. Pick one on the Local AI page.".to_string());
    }
    let response = client()
        .post(format!("{base_url}/api/chat"))
        .timeout(CHAT_TIMEOUT)
        .json(&chat_request_body(model, messages, true))
        .send()
        .await
        .map_err(|e| {
            format!(
                "The local runtime is unreachable: {e}. Start Ollama (`ollama serve`) or Colibri (`coli serve`) on the configured local endpoint, then retry."
            )
        })?;
    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        let parsed = serde_json::from_str::<Value>(&body).unwrap_or(Value::Null);
        let detail = {
            let detail = error_text(&parsed);
            if detail.is_empty() {
                body.chars().take(300).collect::<String>()
            } else {
                detail
            }
        };
        if matches!(status.as_u16(), 404 | 405) && !model_is_missing(&detail) {
            return openai_chat_stream_bytes(base_url, model, messages).await;
        }
        return Err(format!(
            "Local chat failed (HTTP {}): {detail} — if the model is missing, try `ollama pull {model}`.",
            status.as_u16()
        ));
    }
    type ByteStream =
        futures_util::stream::BoxStream<'static, Result<bytes::Bytes, reqwest::Error>>;
    let upstream: ByteStream = response.bytes_stream().boxed();
    Ok(futures_util::stream::unfold(
        (upstream, String::new()),
        |(mut upstream, mut carry)| async move {
            loop {
                if let Some(index) = carry.find('\n') {
                    let line: String = carry.drain(..=index).collect();
                    if let Some(payload) = ndjson_to_upstream_payload(&line) {
                        return Some((Ok(bytes::Bytes::from(payload)), (upstream, carry)));
                    }
                    continue;
                }
                match upstream.next().await {
                    Some(Ok(chunk)) => carry.push_str(&String::from_utf8_lossy(&chunk)),
                    Some(Err(error)) => {
                        let payload = format!(
                            "data: {}\n\n",
                            json!({ "error": { "message": format!("The local runtime stream failed: {error}") } })
                        );
                        return Some((
                            Ok(bytes::Bytes::from(payload)),
                            (upstream, carry),
                        ));
                    }
                    None => return None, // ended: sse_response's finish() sends the done frame
                }
            }
        },
    )
    .boxed())
}

// ---------------------------------------------------------------------------
// Model pull (explicit user action, progress on the event bus)

/// Status/total/completed of one /api/pull NDJSON line. Pure.
pub(crate) fn pull_progress(line: &str) -> Option<(String, u64, u64)> {
    let value = serde_json::from_str::<Value>(line.trim()).ok()?;
    let status = value.get("status").and_then(Value::as_str)?.to_string();
    Some((
        status,
        value.get("total").and_then(Value::as_u64).unwrap_or(0),
        value.get("completed").and_then(Value::as_u64).unwrap_or(0),
    ))
}

// Only one pull at a time, and only for one runtime — simples in-flight guard.
struct PullState {
    model: Option<String>,
}

fn pull_state() -> &'static std::sync::Mutex<PullState> {
    static PULL_STATE: std::sync::OnceLock<std::sync::Mutex<PullState>> =
        std::sync::OnceLock::new();
    PULL_STATE.get_or_init(|| std::sync::Mutex::new(PullState { model: None }))
}

fn try_begin_pull(model: &str) -> bool {
    let Ok(mut state) = pull_state().lock() else {
        return false;
    };
    match state.model.as_deref() {
        Some(running) if !running.is_empty() => false,
        _ => {
            state.model = Some(model.to_string());
            true
        }
    }
}

fn end_pull() {
    if let Ok(mut state) = pull_state().lock() {
        state.model = None;
    }
}

fn pull_in_flight() -> Option<String> {
    pull_state().lock().ok().and_then(|s| s.model.clone())
}

fn publish_pull(state: &AppState, model: &str, phase: &str, detail: &str) {
    state.events.publish(json!({
        "type": "local-pull",
        "model": model,
        "phase": phase,
        "detail": detail,
        "at": crate::now_seconds(),
    }));
}

fn cap_line(text: &str, cap: usize) -> String {
    text.chars().take(cap).collect()
}

async fn run_pull(state: AppState, model: String) {
    let base_url = base_url_of(&state);
    let response = client()
        .post(format!("{base_url}/api/pull"))
        .timeout(PULL_TIMEOUT_ALL_TURNS)
        .json(&json!({ "name": model, "stream": true }))
        .send()
        .await;
    let response = match response {
        Ok(response) => response,
        Err(error) => {
            publish_pull(
                &state,
                &model,
                "failed",
                &format!("connection error: {error}"),
            );
            end_pull();
            return;
        }
    };
    if !response.status().is_success() {
        let code = response.status().as_u16();
        let detail = response.text().await.unwrap_or_default();
        publish_pull(
            &state,
            &model,
            "failed",
            &cap_line(&format!("HTTP {code}: {detail}"), 300),
        );
        end_pull();
        return;
    }
    use futures_util::StreamExt;
    let mut stream = response.bytes_stream();
    let mut carry = String::new();
    let mut last_pct: i64 = -1;
    loop {
        let chunk = match stream.next().await {
            Some(Ok(chunk)) => chunk,
            Some(Err(error)) => {
                publish_pull(&state, &model, "failed", &format!("stream error: {error}"));
                break;
            }
            None => break,
        };
        carry.push_str(&String::from_utf8_lossy(&chunk));
        while let Some(index) = carry.find('\n') {
            let line: String = carry.drain(..=index).collect();
            if let Some((status, total, completed)) = pull_progress(line.trim()) {
                if total > 0 {
                    let pct = (completed * 100 / total.max(1)) as i64;
                    if pct != last_pct {
                        last_pct = pct;
                        publish_pull(&state, &model, "progress", &format!("{pct}%"));
                    }
                } else if status == "success" {
                    publish_pull(&state, &model, "success", "");
                }
            }
        }
    }
    publish_pull(&state, &model, "finish", "");
    end_pull();
}

// ---------------------------------------------------------------------------
// Hardware diagnostics

#[derive(Debug, Default)]
pub(crate) struct DiskReport {
    pub(crate) total_bytes: Option<u64>,
    pub(crate) free_bytes: Option<u64>,
}

#[derive(Debug)]
pub(crate) struct HardwareReport {
    pub(crate) logical_cores: usize,
    pub(crate) cpu_model: String,
    pub(crate) ram_total_bytes: Option<u64>,
    pub(crate) gpus: Vec<String>,
}

pub(crate) fn hardware_report() -> HardwareReport {
    HardwareReport {
        logical_cores: std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(0),
        cpu_model: cpu_platform_model().unwrap_or_else(|| "Unknown".to_string()),
        ram_total_bytes: ram_platform_total(),
        gpus: gpu_platform_list(),
    }
}

#[cfg(target_os = "linux")]
fn cpu_platform_model() -> Option<String> {
    let info = std::fs::read_to_string("/proc/cpuinfo").ok()?;
    info.lines()
        .find_map(|line| line.strip_prefix("model name"))
        .map(|rest| rest.trim_start().trim_start_matches(':').trim().to_string())
        .filter(|value| !value.is_empty())
}

#[cfg(target_os = "linux")]
fn ram_platform_total() -> Option<u64> {
    let info = std::fs::read_to_string("/proc/meminfo").ok()?;
    info.lines()
        .find_map(|line| line.strip_prefix("MemTotal:"))
        .and_then(|rest| {
            rest.trim()
                .trim_end_matches("kB")
                .trim()
                .parse::<u64>()
                .ok()
        })
        .map(|kb| kb * 1024)
}

#[cfg(target_os = "linux")]
fn gpu_platform_list() -> Vec<String> {
    if let Ok(output) = std::process::Command::new("nvidia-smi")
        .args(["--query-gpu=name", "--format=csv,noheader"])
        .output()
    {
        if output.status.success() {
            let gpus = String::from_utf8_lossy(&output.stdout)
                .lines()
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_string)
                .collect::<Vec<_>>();
            if !gpus.is_empty() {
                return gpus;
            }
        }
    }
    if let Ok(output) = std::process::Command::new("lspci").output() {
        if output.status.success() {
            return String::from_utf8_lossy(&output.stdout)
                .lines()
                .filter(|line| {
                    line.contains("VGA compatible controller")
                        || line.contains("Display controller")
                })
                .map(|line| line.trim().to_string())
                .collect();
        }
    }
    Vec::new()
}

#[cfg(not(target_os = "linux"))]
fn cpu_platform_model() -> Option<String> {
    None // Unknown: no std-only probe on this platform yet
}

#[cfg(not(target_os = "linux"))]
fn ram_platform_total() -> Option<u64> {
    None
}

#[cfg(not(target_os = "linux"))]
fn gpu_platform_list() -> Vec<String> {
    Vec::new()
}

fn disk_free_for_path(path: &std::path::Path) -> DiskReport {
    #[cfg(target_os = "linux")]
    {
        // `df` keeps this dependency-free and honest on Linux.
        if let Ok(output) = std::process::Command::new("df")
            .args(["-P", "-B", "1"])
            .arg(path)
            .output()
        {
            if output.status.success() {
                let text = String::from_utf8_lossy(&output.stdout);
                let fields = text
                    .lines()
                    .last()
                    .unwrap_or("")
                    .split_whitespace()
                    .map(str::to_string)
                    .collect::<Vec<_>>();
                if fields.len() >= 4 {
                    let report = DiskReport {
                        total_bytes: fields[1].parse().ok(),
                        free_bytes: fields[3].parse().ok(),
                    };
                    if report.total_bytes.is_some() || report.free_bytes.is_some() {
                        return report;
                    }
                }
            }
        }
        DiskReport::default()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = path;
        DiskReport::default()
    }
}

/// Conservative sizing guidance without promising a tokens-per-second rate.
pub(crate) fn recommendation(report: &HardwareReport) -> &'static str {
    if report.logical_cores == 0 {
        return "Hardware detection was not conclusive; try refreshing this panel.";
    }
    match report.ram_total_bytes {
        Some(ram) if ram >= 16 * 1_024 * 1_024 * 1_024 => {
            "Quantized 7–8B models are within reach for coding tasks; generation stays CPU-paced."
        }
        Some(ram) if ram >= 8 * 1_024 * 1_024 * 1_024 => {
            "Aim for quantized 3–4B models (e.g. qwen2.5-coder:3b) for the most responsive runs."
        }
        Some(_) => "Memory is tight; prefer 1–2B quantized models and expect slow generation.",
        None => "RAM was not detectable; prefer smaller quantized models.",
    }
}

// ---------------------------------------------------------------------------
// Settings guard: local runs must stay on localhost endpoints.

pub(crate) fn validate_base_url(url: &str) -> Result<(), String> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return Err("The endpoint URL is empty.".to_string());
    }
    let parsed = reqwest::Url::parse(trimmed).map_err(|e| format!("Invalid URL: {e}"))?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return Err("Use an http(s) endpoint URL.".to_string());
    }
    let host = parsed.host_str().unwrap_or("");
    let local =
        host == "localhost" || host == "127.0.0.1" || host == "::1" || host.ends_with(".localhost");
    if !local {
        return Err("The local runtime endpoint must be a localhost address.".to_string());
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// HTTP surface. Reads stay unguarded (they only reflect runtime state);
// mutators keep the loopback-origin guard like agent/media/terminal routes.

pub(crate) fn read_routes() -> Router<AppState> {
    Router::new()
        .route("/api/local/status", get(local_status))
        .route("/api/local/models", get(local_models))
        .route("/api/local/hardware", get(local_hardware))
        .route(
            "/api/local/model-capabilities",
            get(local_model_capabilities),
        )
}

/// GET /api/local/model-capabilities?name=… — what the runtime says about one
/// installed model. A model the runtime does not list is refused, so the answer
/// can never describe something that is not there.
async fn local_model_capabilities(
    State(state): State<AppState>,
    AxumQuery(params): AxumQuery<std::collections::HashMap<String, String>>,
) -> Response {
    let name = params.get("name").map(|value| value.trim()).unwrap_or("");
    if name.is_empty() {
        return crate::json_error(
            StatusCode::BAD_REQUEST,
            "Name a model, e.g. ?name=qwen2.5-coder:1.5b.",
        );
    }
    let base_url = base_url_of(&state);
    let runtime = match detect_runtime(&base_url).await {
        Ok(runtime) => runtime,
        Err(e) => return crate::json_error(StatusCode::BAD_GATEWAY, e),
    };
    if !is_model_installed(&runtime.models, name) {
        return crate::json_error(
            StatusCode::NOT_FOUND,
            format!("{name} is not installed on the local runtime."),
        );
    }
    let caps = match fetch_show(&base_url, name).await {
        Ok(show) => capabilities::from_show(&show),
        Err(error) if runtime.flavor == RuntimeFlavor::OpenAiCompatible => {
            // Colibri publishes only ids in /v1/models; do not invent context,
            // tools or vision. The catalog row keeps everything unknown.
            let row = runtime
                .models
                .iter()
                .find(|model| model.get("name").and_then(Value::as_str) == Some(name))
                .cloned()
                .unwrap_or_else(|| json!({ "id": name }));
            let _ = error;
            capabilities::from_catalog_row(&row)
        }
        Err(e) => return crate::json_error(StatusCode::BAD_GATEWAY, e),
    };
    Json(json!({
        "ok": true,
        "model": name,
        "runtime": runtime.name,
        "capabilities": caps,
    }))
    .into_response()
}

pub(crate) fn mutate_routes(port: u16) -> Router<AppState> {
    use crate::workspace::{guard_local_origin, LocalOriginGuard};
    use axum::middleware;
    Router::new()
        .route("/api/local/select", post(local_select))
        .route("/api/local/pull", post(local_pull))
        .route_layer(middleware::from_fn_with_state(
            LocalOriginGuard::new(port),
            guard_local_origin,
        ))
}

fn setup_hint(base_url: &str) -> &'static str {
    let base = base_url.trim().trim_end_matches('/');
    if base == "http://127.0.0.1:11434" {
        return "Install Ollama from ollama.com/download and run `ollama serve` (it answers on 127.0.0.1:11434).";
    }
    if base.starts_with("http://127.0.0.1:8000") || base.starts_with("http://localhost:8000") {
        return "Start Colibri with `coli serve` (its OpenAI-compatible API answers on 127.0.0.1:8000), or start Ollama on 127.0.0.1:11434.";
    }
    "The runtime did not answer on this endpoint — start Ollama (`ollama serve`) or Colibri (`coli serve`), or fix the endpoint URL below."
}

/// Local mode turns every chat/stream turn into a local-only request.
pub(crate) fn effective_base_url(configured: &str) -> String {
    let trimmed = configured.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        "http://127.0.0.1:11434".to_string()
    } else {
        trimmed.to_string()
    }
}

async fn local_status(State(state): State<AppState>) -> Response {
    let selection = selection_of(&state);
    let base_url = if selection.base_url.trim().is_empty() {
        "http://127.0.0.1:11434".to_string()
    } else {
        selection.base_url.trim().trim_end_matches('/').to_string()
    };
    let (installed, name, version, models, runtime_error) = match detect_runtime(&base_url).await {
        Ok(runtime) => (
            true,
            runtime.name,
            runtime.version,
            runtime.models,
            String::new(),
        ),
        Err(error) => (
            false,
            "Local runtime".to_string(),
            String::new(),
            Vec::new(),
            error,
        ),
    };
    let selected = selection.selected_model.as_str();
    let setup_url = if name == "Colibri" || base_url.contains(":8000") {
        "https://github.com/JustVugg/colibri"
    } else {
        "https://ollama.com/download"
    };
    Json(json!({
        "runtime": {
            "name": name,
            "installed": installed,
            "version": version,
            "base_url": base_url,
            "error": runtime_error,
            "setup_url": setup_url,
            "setup_hint": if installed { "" } else { setup_hint(&base_url) },
            "pull_supported": name == "Ollama",
        },
        "model_count": models.len(),
        "selected_model": selection.selected_model,
        // A configured selection is only "usable" if the runtime lists it —
        // never trust a stored name alone.
        "selected_model_is_installed": if selected.is_empty() { None } else { Some(is_model_installed(&models, selected)) },
        "chat_through_local": selection.chat,
        "pulling": pull_in_flight(),
    }))
    .into_response()
}

async fn local_models(State(state): State<AppState>) -> Response {
    let selection = selection_of(&state);
    let base_url = if selection.base_url.trim().is_empty() {
        "http://127.0.0.1:11434".to_string()
    } else {
        selection.base_url.trim().trim_end_matches('/').to_string()
    };
    match fetch_models(&base_url).await {
        Ok(entries) => {
            let models = entries.iter().filter_map(model_json).collect::<Vec<_>>();
            Json(json!({
                "ok": true,
                "models": models,
                "selected_model": selection.selected_model,
                "chat_through_local": selection.chat,
                "pulling": pull_in_flight(),
            }))
            .into_response()
        }
        Err(error) => Json(json!({
            "ok": false,
            "models": [],
            "error": error,
            "pulling": pull_in_flight(),
        }))
        .into_response(),
    }
}

async fn local_select(State(state): State<AppState>, Json(input): Json<Value>) -> Response {
    let mut cfg = crate::load_config(&state);
    if let Some(base_url) = input.get("base_url").and_then(Value::as_str) {
        let base_url = base_url.trim();
        if !base_url.is_empty() {
            if let Err(error) = validate_base_url(base_url) {
                return (StatusCode::BAD_REQUEST, Json(json!({ "error": error }))).into_response();
            }
            cfg.local_base_url = base_url.trim_end_matches('/').to_string();
        }
    }
    if let Some(model) = input.get("model").and_then(Value::as_str) {
        let model = model.trim();
        if model.chars().count() > 120 {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "The model name is too long." })),
            )
                .into_response();
        }
        cfg.local_model = model.to_string();
    }
    if let Some(chat) = input.get("chat").and_then(Value::as_bool) {
        if chat && cfg.local_model.trim().is_empty() {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "Select a local model first." })),
            )
                .into_response();
        }
        cfg.local_chat = chat;
    }
    if let Err(error) = crate::save_config_file(&state.config_path, &cfg) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("Could not save settings: {error}") })),
        )
            .into_response();
    }
    let cfg = crate::load_config(&state);
    Json(json!({
        "ok": true,
        "base_url": cfg.local_base_url,
        "selected_model": cfg.local_model,
        "chat_through_local": cfg.local_chat,
    }))
    .into_response()
}

async fn local_pull(State(state): State<AppState>, Json(input): Json<Value>) -> Response {
    let model = input
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    if model.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Which model should be pulled? Use its full tag, e.g. \"qwen2.5-coder:3b\"." })),
        )
            .into_response();
    }
    if model.chars().count() > 120 {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "The model name is too long." })),
        )
            .into_response();
    }
    if let Some(running) = pull_in_flight() {
        return (
            StatusCode::CONFLICT,
            Json(json!({ "error": format!("A pull of \"{running}\" is already in progress.") })),
        )
            .into_response();
    }
    let base_url = base_url_of(&state);
    let base_url = if base_url.is_empty() {
        "http://127.0.0.1:11434".to_string()
    } else {
        base_url
    };
    match detect_runtime(&base_url).await {
        Err(_) => {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({ "error": "The local runtime is not reachable, so nothing can be pulled. Start Ollama or Colibri first." })),
            )
                .into_response();
        }
        Ok(runtime) if runtime.flavor != RuntimeFlavor::Ollama => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "error": format!(
                        "{} does not expose a model-pull API. Download its model with its own setup and select the model id here.",
                        runtime.name
                    )
                })),
            )
                .into_response();
        }
        Ok(_) => {}
    }
    if let Ok(models) = fetch_models(&base_url).await {
        if is_model_installed(&models, &model) {
            return (
                StatusCode::CONFLICT,
                Json(json!({ "error": format!("\"{model}\" is already installed.") })),
            )
                .into_response();
        }
    }
    if !try_begin_pull(&model) {
        return (
            StatusCode::CONFLICT,
            Json(json!({ "error": "Another pull just started; try again in a moment." })),
        )
            .into_response();
    }
    tokio::spawn(run_pull(state.clone(), model.clone()));
    state
        .events
        .publish(json!({ "type": "local-models-changed", "at": crate::now_seconds() }));
    Json(json!({ "ok": true, "model": model })).into_response()
}

async fn local_hardware(State(state): State<AppState>) -> Response {
    let report = hardware_report();
    let root = state.workspace.current_root();
    let (disk, disk_path) = match &root {
        Some(root) => (disk_free_for_path(root), root.display().to_string()),
        None => (disk_free_for_path(&std::env::temp_dir()), String::new()),
    };
    Json(json!({
        "logical_cores": if report.logical_cores > 0 { Some(report.logical_cores) } else { None },
        "cpu_model": report.cpu_model,
        "ram_total_bytes": report.ram_total_bytes,
        "gpu_list": if report.gpus.is_empty() { None } else { Some(report.gpus.clone()) },
        "disk_path": disk_path,
        "disk_total_bytes": disk.total_bytes,
        "disk_free_bytes": disk.free_bytes,
        "recommendation": recommendation(&report),
    }))
    .into_response()
}

// ---------------------------------------------------------------------------
// Tests

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_json_keeps_name_and_details() {
        let entry = json!({
            "name": "qwen2.5-coder:3b",
            "size": 1_900_000_000u64,
            "digest": "abc",
            "details": {
                "family": "Qwen2",
                "parameter_size": "3.1B",
                "quantization_level": "Q4_K_M"
            }
        });
        let output = model_json(&entry).expect("parsed");
        assert_eq!(output["name"], "qwen2.5-coder:3b");
        assert_eq!(output["size_bytes"], 1_900_000_000u64);
        assert_eq!(output["parameter_size"], "3.1B");
        assert_eq!(output["quantization"], "Q4_K_M");
        assert_eq!(output["family"], "Qwen2");
        assert!(model_json(&json!({ "no_name": true })).is_none());
    }

    #[test]
    fn chat_request_body_is_stream_switchable() {
        let body = chat_request_body(
            "llama3.2",
            &[json!({"role": "user", "content": "hi"})],
            false,
        );
        assert_eq!(body["model"], "llama3.2");
        assert_eq!(body["stream"], false);
        assert_eq!(chat_request_body("m", &[], true)["stream"], true);
    }

    #[test]
    fn ndjson_folds_into_upstream_frames() {
        assert_eq!(
            ndjson_to_upstream_payload(
                r#"{"model":"m","message":{"role":"assistant","content":"Hel"},"done":false}"#
            ),
            Some(format!(
                "data: {}\n\n",
                json!({ "choices": [{ "delta": { "content": "Hel" } }] })
            ))
        );
        // Final stats frame: usage only, nothing else.
        assert_eq!(
            ndjson_to_upstream_payload(r#"{"message":{"content":""},"done":true,"eval_count":42}"#),
            Some(format!(
                "data: {}\n\n",
                json!({ "usage": { "completion_tokens": 42, "total_tokens": 42 } })
            ))
        );
        assert_eq!(ndjson_to_upstream_payload("not json"), None);
        assert_eq!(
            ndjson_to_upstream_payload(r#"{"error":"model not found"}"#),
            Some(format!(
                "data: {}\n\n",
                json!({ "error": { "message": "Local runtime error: model not found" } })
            ))
        );
    }

    #[test]
    fn effective_base_url_defaults_when_blank() {
        assert_eq!(effective_base_url(""), "http://127.0.0.1:11434");
        assert_eq!(
            effective_base_url(" http://127.0.0.1:11500/ "),
            "http://127.0.0.1:11500"
        );
    }

    #[test]
    fn pull_progress_reads_deltas() {
        assert_eq!(
            pull_progress(r#"{"status":"pulling x","total":100,"completed":10}"#),
            Some(("pulling x".to_string(), 100, 10))
        );
        assert_eq!(
            pull_progress(r#"{"status":"verifying sha256 digest"}"#),
            Some(("verifying sha256 digest".to_string(), 0, 0))
        );
        assert_eq!(
            pull_progress(r#"{"status":"success"}"#),
            Some(("success".to_string(), 0, 0))
        );
        assert_eq!(pull_progress("{}"), None);
        assert_eq!(pull_progress("garbage"), None);
    }

    #[test]
    fn localhost_endpoints_only() {
        assert!(validate_base_url("http://127.0.0.1:11434").is_ok());
        assert!(validate_base_url("http://localhost:11434").is_ok());
        assert!(validate_base_url("http://api.localhost:11434").is_ok());
        assert_eq!(
            validate_base_url("https://api.example.com").err().unwrap(),
            "The local runtime endpoint must be a localhost address."
        );
        assert!(validate_base_url("not a url").is_err());
        assert!(validate_base_url("").is_err());
        assert!(validate_base_url("ftp://localhost").is_err());
    }

    #[test]
    fn recommendation_matches_ram_classes() {
        let report = |ram: Option<u64>| HardwareReport {
            logical_cores: 4,
            cpu_model: "test".to_string(),
            ram_total_bytes: ram,
            gpus: Vec::new(),
        };
        assert!(recommendation(&report(Some(16 * 1_024 * 1_024 * 1_024))).contains("7\u{2013}8B"));
        assert!(recommendation(&report(Some(8 * 1_024 * 1_024 * 1_024))).contains("3\u{2013}4B"));
        assert!(recommendation(&report(Some(4 * 1_024 * 1_024 * 1_024))).contains("tight"));
        assert!(recommendation(&report(None)).contains("not detectable"));
    }

    #[tokio::test]
    async fn unreachable_runtime_reports_a_clear_error() {
        let error = fetch_version("http://127.0.0.1:19999").await.unwrap_err();
        assert!(
            error.contains("Cannot reach the local runtime"),
            "got: {error}"
        );
    }

    #[tokio::test]
    async fn model_listing_from_a_mock_ollama_is_normalized() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = axum::Router::new()
            .route(
                "/api/tags",
                axum::routing::get(|| async {
                    axum::Json(json!({
                        "models": [
                            { "name": "llama3.2:latest", "size": 2u64.pow(30), "digest": "d1",
                              "details": { "family": "Llama", "parameter_size": "3.2B",
                                           "quantization_level": "Q4_K_M" } }
                        ]
                    }))
                }),
            )
            .route(
                "/api/version",
                axum::routing::get(|| async { axum::Json(json!({ "version": "0.3.14-test" })) }),
            );
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let version = fetch_version(&format!("http://{address}")).await.unwrap();
        assert_eq!(version, "0.3.14-test");
        let models = fetch_models(&format!("http://{address}")).await.unwrap();
        let one = model_json(&models[0]).unwrap();
        assert_eq!(one["name"], "llama3.2:latest");
        assert_eq!(one["parameter_size"], "3.2B");
        assert_eq!(one["quantization"], "Q4_K_M");
        assert_eq!(one["size_bytes"], 1_073_741_824u64);
    }

    #[tokio::test]
    async fn local_chat_roundtrip_against_a_mock_runtime() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = axum::Router::new().route(
            "/api/chat",
            axum::routing::post(|body: axum::Json<Value>| async move {
                assert_eq!(body["model"], "llama3.2");
                assert_eq!(body["stream"], false);
                axum::Json(json!({
                    "model": body["model"],
                    "message": { "role": "assistant", "content": "Hello from local Ollama" },
                    "done": true,
                    "eval_count": 42,
                }))
            }),
        );
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let (answer, tokens) = chat_once(
            &format!("http://{address}"),
            "llama3.2",
            &[json!({"role": "user", "content": "hi"})],
        )
        .await
        .unwrap();
        assert_eq!(answer, "Hello from local Ollama");
        assert_eq!(tokens, 42);
    }

    #[tokio::test]
    async fn missing_model_reports_pull_guidance() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = axum::Router::new().route(
            "/api/chat",
            axum::routing::post(|| async {
                (
                    axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                    axum::Json(json!({ "error": "model \"nope\" not found" })),
                )
            }),
        );
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let error = chat_once(&format!("http://{address}"), "nope", &[])
            .await
            .unwrap_err();
        assert!(error.contains("ollama pull nope"), "got: {error}");
    }

    #[tokio::test]
    async fn unreachable_chat_reports_setup_guidance() {
        let error = chat_once("http://127.0.0.1:19999", "llama3.2", &[])
            .await
            .unwrap_err();
        assert!(error.contains("unreachable"), "got: {error}");
        assert!(!error.to_lowercase().contains("remote"));
    }

    #[test]
    fn setup_hint_mentions_the_install_path() {
        assert!(setup_hint("http://127.0.0.1:11434").contains("ollama.com/download"));
    }

    #[tokio::test]
    async fn embedding_uses_the_batch_endpoint_and_keeps_input_order() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = axum::Router::new().route(
            "/api/embed",
            axum::routing::post(|body: axum::Json<Value>| async move {
                assert_eq!(body["model"], "nomic-embed-text");
                let inputs = body["input"].as_array().cloned().unwrap_or_default();
                assert_eq!(inputs.len(), 2, "both inputs go in one request");
                axum::Json(json!({ "embeddings": [[1.0, 0.0], [0.0, 1.0]] }))
            }),
        );
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let vectors = embed_texts(
            &format!("http://{address}"),
            "nomic-embed-text",
            &["fn login".to_string(), "fn logout".to_string()],
        )
        .await
        .expect("embeddings");
        assert_eq!(vectors, vec![vec![1.0, 0.0], vec![0.0, 1.0]]);
    }

    #[tokio::test]
    async fn an_older_runtime_is_embedded_one_prompt_at_a_time() {
        // Only the pre-`/api/embed` path exists. The 404 for the newer route has
        // an empty body, so it must be read as an old runtime and not as a
        // missing model.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = axum::Router::new().route(
            "/api/embeddings",
            axum::routing::post(|body: axum::Json<Value>| async move {
                assert_eq!(body["model"], "nomic-embed-text");
                let prompt = body["prompt"].as_str().unwrap_or("");
                if prompt.contains("login") {
                    axum::Json(json!({ "embedding": [0.5, 0.5] }))
                } else {
                    axum::Json(json!({ "embedding": [1.0, 0.0] }))
                }
            }),
        );
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let vectors = embed_texts(
            &format!("http://{address}"),
            "nomic-embed-text",
            &["fn login".to_string(), "fn logout".to_string()],
        )
        .await
        .expect("legacy embeddings");
        assert_eq!(vectors, vec![vec![0.5, 0.5], vec![1.0, 0.0]]);
    }

    #[tokio::test]
    async fn a_missing_embedding_model_names_the_pull_command() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = axum::Router::new().route(
            "/api/embed",
            axum::routing::post(|| async {
                (
                    axum::http::StatusCode::NOT_FOUND,
                    axum::Json(
                        json!({ "error": "model \"nope\" not found, try pulling it first" }),
                    ),
                )
            }),
        );
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let error = embed_texts(&format!("http://{address}"), "nope", &["x".to_string()])
            .await
            .unwrap_err();
        assert!(error.contains("ollama pull nope"), "got: {error}");
    }

    #[tokio::test]
    async fn a_short_embedding_answer_is_never_accepted() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = axum::Router::new().route(
            "/api/embed",
            axum::routing::post(|| async { axum::Json(json!({ "embeddings": [[1.0, 0.0]] })) }),
        );
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let error = embed_texts(
            &format!("http://{address}"),
            "nomic-embed-text",
            &["a".to_string(), "b".to_string()],
        )
        .await
        .unwrap_err();
        assert!(error.contains("1 embeddings for 2 inputs"), "got: {error}");
    }

    #[tokio::test]
    async fn an_unreachable_embed_endpoint_is_named() {
        let error = embed_texts(
            "http://127.0.0.1:19999",
            "nomic-embed-text",
            &["x".to_string()],
        )
        .await
        .unwrap_err();
        assert!(
            error.contains("Cannot reach the local runtime"),
            "got: {error}"
        );
        assert!(embed_texts("http://127.0.0.1:19999", "m", &[])
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn colibri_is_detected_through_its_openai_compatible_model_list() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = axum::Router::new().route(
            "/v1/models",
            axum::routing::get(|| async {
                axum::Json(json!({
                    "object": "list",
                    "data": [
                        { "id": "glm-5.2-colibri", "object": "model", "owned_by": "colibri" }
                    ]
                }))
            }),
        );
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let runtime = detect_runtime(&format!("http://{address}")).await.unwrap();
        assert_eq!(runtime.flavor, RuntimeFlavor::OpenAiCompatible);
        assert_eq!(runtime.name, "Colibri");
        assert_eq!(runtime.version, "unknown");
        assert_eq!(runtime.models[0]["name"], "glm-5.2-colibri");
        assert_eq!(runtime.models[0]["details"]["family"], "colibri");
    }

    #[tokio::test]
    async fn colibri_chat_falls_back_to_the_openai_surface() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = axum::Router::new()
            .route(
                "/api/chat",
                axum::routing::post(|| async { (axum::http::StatusCode::NOT_FOUND, "Not Found") }),
            )
            .route(
                "/v1/chat/completions",
                axum::routing::post(|body: axum::Json<Value>| async move {
                    assert_eq!(body["model"], "glm-5.2-colibri");
                    assert_eq!(body["stream"], false);
                    axum::Json(json!({
                        "choices": [{
                            "message": { "role": "assistant", "content": "Hello from Colibri" },
                            "finish_reason": "stop"
                        }],
                        "usage": { "completion_tokens": 7, "total_tokens": 9 }
                    }))
                }),
            );
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let (answer, tokens) = chat_once(
            &format!("http://{address}"),
            "glm-5.2-colibri",
            &[json!({ "role": "user", "content": "hi" })],
        )
        .await
        .unwrap();
        assert_eq!(answer, "Hello from Colibri");
        assert_eq!(tokens, 7);
    }

    #[test]
    fn openai_sse_frames_are_folded_without_losing_usage() {
        let content =
            openai_sse_to_upstream_payload(r#"data: {"choices":[{"delta":{"content":"Hello"}}]}"#)
                .unwrap();
        assert!(content.contains("Hello"));
        assert!(content.contains("choices"));

        let usage = openai_sse_to_upstream_payload(
            r#"data: {"choices":[{"delta":{}}],"usage":{"completion_tokens":3}}"#,
        )
        .unwrap();
        assert!(usage.contains("completion_tokens"));
        assert_eq!(openai_sse_to_upstream_payload("data: [DONE]"), None);
        assert_eq!(openai_sse_to_upstream_payload("not sse"), None);
    }

    #[tokio::test]
    async fn colibri_streaming_falls_back_to_openai_sse() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = axum::Router::new()
            .route(
                "/api/chat",
                axum::routing::post(|| async {
                    (axum::http::StatusCode::NOT_FOUND, "Not Found")
                }),
            )
            .route(
                "/v1/chat/completions",
                axum::routing::post(|| async {
                    axum::response::Response::builder()
                        .header("content-type", "text/event-stream")
                        .body(axum::body::Body::from(
                            "data: {\"choices\":[{\"delta\":{\"content\":\"Hello\"}}]}\n\n\
                             data: {\"choices\":[{\"delta\":{}}],\"usage\":{\"completion_tokens\":3}}\n\n\
                             data: [DONE]\n\n",
                        ))
                        .unwrap()
                }),
            );
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let mut stream = chat_stream_bytes(
            &format!("http://{address}"),
            "glm-5.2-colibri",
            &[json!({ "role": "user", "content": "hi" })],
        )
        .await
        .unwrap();
        let mut text = String::new();
        while let Some(chunk) = stream.next().await {
            text.push_str(&String::from_utf8_lossy(&chunk.unwrap()));
        }
        assert!(text.contains("Hello"), "got: {text}");
        assert!(text.contains("completion_tokens"), "got: {text}");
    }

    #[test]
    fn openai_base_accepts_endpoints_with_or_without_v1() {
        assert_eq!(
            openai_base("http://127.0.0.1:8000"),
            "http://127.0.0.1:8000/v1"
        );
        assert_eq!(
            openai_base("http://127.0.0.1:8000/v1"),
            "http://127.0.0.1:8000/v1"
        );
    }
}
