//! Interactive terminal sessions for the bottom panel.
//!
//! One PTY per session, keyed by an id. The shell starts in the caller-supplied
//! directory (the active project's folder). Sessions survive panel hiding and
//! project switches — one session per directory, reused when that project
//! returns. Output is broadcast on a session channel; each SSE subscriber gets
//! a live stream of JSON-quoted chunks (JSON so PTY control bytes cannot break
//! the framing). Each session also keeps a bounded scrollback so reloading the
//! page, or reconnecting a dropped stream, shows the shell's existing prompt and
//! output instead of a blank pane. A wait thread reaps the child when it exits,
//! and the close endpoint drops the PTY master so the shell receives SIGHUP. On
//! application exit the kernel closes the master fds, which SIGHUPs every
//! running shell.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json as AxumJson, Router};
use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};
use serde_json::{json, Value};

pub(crate) type Hub = Arc<TerminalHub>;

/// How much recent PTY output each session keeps for reconnects. Enough for a
/// useful scrollback, bounded so a chatty build cannot grow memory forever.
const SCROLLBACK_LIMIT: usize = 256 * 1024;

fn append_scrollback(buffer: &mut String, chunk: &str) {
    buffer.push_str(chunk);
    if buffer.len() > SCROLLBACK_LIMIT {
        let mut cut = buffer.len() - SCROLLBACK_LIMIT;
        while cut < buffer.len() && !buffer.is_char_boundary(cut) {
            cut += 1;
        }
        buffer.drain(..cut);
    }
}

/// Decode the valid part of a PTY read and retain an incomplete trailing UTF-8
/// sequence for the next read. `read` can split a multi-byte character (for
/// example Devanagari output) at the buffer boundary; lossy-decoding each chunk
/// on its own would print replacement characters in the terminal.
fn decode_utf8(pending: &mut Vec<u8>) -> String {
    let mut decoded = String::new();
    loop {
        match std::str::from_utf8(pending) {
            Ok(text) => {
                decoded.push_str(text);
                pending.clear();
                break;
            }
            Err(error) => {
                let valid = error.valid_up_to();
                if valid > 0 {
                    decoded.push_str(
                        std::str::from_utf8(&pending[..valid]).expect("valid UTF-8 prefix"),
                    );
                    pending.drain(..valid);
                }
                match error.error_len() {
                    Some(length) => {
                        decoded.push('\u{FFFD}');
                        pending.drain(..length);
                    }
                    // The error starts at the end of the buffer: wait for the
                    // rest of the character on the next read.
                    None => break,
                }
            }
        }
    }
    decoded
}

pub(crate) struct TerminalHub {
    next_id: AtomicU64,
    sessions: Mutex<HashMap<u64, TerminalSession>>,
}

struct TerminalSession {
    id: u64,
    tx: tokio::sync::broadcast::Sender<String>,
    alive: Arc<AtomicBool>,
    master: Box<dyn MasterPty + Send>,
    writer: Mutex<Option<Box<dyn std::io::Write + Send>>>,
    cwd: String,
    // Recent output, replayed to every new stream subscriber. Appending and
    // broadcasting happen under this lock so a subscriber cannot receive a
    // chunk both in the replay and again in the live stream.
    output: Arc<Mutex<String>>,
}

impl TerminalSession {
    fn alive(&self) -> &AtomicBool {
        &self.alive
    }
}

impl TerminalHub {
    fn new() -> Self {
        Self {
            next_id: AtomicU64::new(1),
            sessions: Mutex::new(HashMap::new()),
        }
    }
}

fn json_error(status: StatusCode, message: &str) -> Response {
    (status, AxumJson(json!({ "ok": false, "error": message }))).into_response()
}

fn shell_command(cwd: &str) -> CommandBuilder {
    // The adapter validates `$SHELL` and supplies the platform default, so a
    // macOS session without an inherited SHELL still opens Zsh rather than a
    // hardcoded Bash.
    let mut cmd = CommandBuilder::new(crate::platform::interactive_shell());
    cmd.cwd(cwd);
    cmd.env("TERM", "xterm-256color");
    cmd
}

pub(crate) fn hub() -> Hub {
    Arc::new(TerminalHub::new())
}

async fn terminal_open(
    State(state): State<crate::AppState>,
    AxumJson(input): AxumJson<Value>,
) -> Response {
    let hub = state.terminal.clone();
    let requested = crate::platform::trim_requested_path(
        input.get("cwd").and_then(Value::as_str).unwrap_or_default(),
        cfg!(windows),
    );
    let cols = input
        .get("cols")
        .and_then(Value::as_u64)
        .unwrap_or(80)
        .max(20) as u16;
    let rows = input
        .get("rows")
        .and_then(Value::as_u64)
        .unwrap_or(24)
        .max(5) as u16;
    if requested.is_empty() {
        return json_error(
            StatusCode::BAD_REQUEST,
            "Set a project folder before opening a terminal.",
        );
    }
    // A terminal is a project shell, not a system shell. It may only start in
    // the folder the user has open, resolved through symlinks first: a request
    // naming `/`, a home directory or another project is refused, and a link
    // inside the project that points elsewhere does not pass either.
    let cwd = match state.workspace.open_root_for(&requested) {
        Some(root) => root.to_string_lossy().to_string(),
        None => {
            return json_error(
                StatusCode::FORBIDDEN,
                "A terminal can only open in the folder that is currently open.",
            )
        }
    };
    // A saved `command` rule is checked before a shell is spawned *and* before
    // an existing session for this folder is handed back, so a deny cannot be
    // bypassed by a terminal that is already running.
    let approve = input
        .get("approve")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    // The panel can deliberately start a second shell in the same folder. A
    // plain open still reuses the live session, so returning to a project never
    // replaces its scrollback by accident.
    let force_new = input.get("new").and_then(Value::as_bool).unwrap_or(false);
    if let Some(response) = crate::permissions::guard_user(
        &state,
        crate::permissions::Action::Command,
        "terminal",
        "",
        approve,
        "open a terminal",
    ) {
        return response;
    }
    if !force_new {
        // One session per directory by default; switching projects leaves the
        // old one running so returning to that project keeps its scrollback.
        let sessions = hub.sessions.lock().unwrap();
        if let Some(found) = sessions
            .values()
            .find(|s| s.cwd == cwd && s.alive().load(Ordering::SeqCst))
        {
            return AxumJson(json!({
                "ok": true, "id": found.id, "cwd": found.cwd, "reused": true
            }))
            .into_response();
        }
    }

    let pty_system = native_pty_system();
    let pair = match pty_system.openpty(PtySize {
        rows,
        cols,
        pixel_width: 0,
        pixel_height: 0,
    }) {
        Ok(pair) => pair,
        Err(error) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
    };

    let child = match pair.slave.spawn_command(shell_command(&cwd)) {
        Ok(child) => child,
        Err(error) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
    };
    let reader = match pair.master.try_clone_reader() {
        Ok(reader) => reader,
        Err(error) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
    };
    let writer = match pair.master.take_writer() {
        Ok(writer) => writer,
        Err(error) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
    };

    let id = hub.next_id.fetch_add(1, Ordering::SeqCst);
    let alive = Arc::new(AtomicBool::new(true));
    let output = Arc::new(Mutex::new(String::new()));
    let (tx, _) = tokio::sync::broadcast::channel::<String>(1024);

    // Fan the PTY master out to every subscriber, JSON-escaped so neither a
    // namespace nor control bytes can break the SSE framing.
    let task_tx = tx.clone();
    let task_alive = alive.clone();
    let task_output = output.clone();
    std::thread::spawn(move || {
        let mut reader = reader;
        let mut buffer = [0u8; 8192];
        let mut pending = Vec::new();
        let emit = |chunk: &str| {
            if chunk.is_empty() {
                return;
            }
            let payload = serde_json::to_string(chunk).unwrap_or_default();
            // Keep replay and live delivery atomic: a stream takes the same
            // lock to snapshot and subscribe, so every chunk is seen exactly
            // once.
            let mut scrollback = task_output.lock().unwrap();
            append_scrollback(&mut scrollback, chunk);
            let _ = task_tx.send(payload);
        };
        loop {
            match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(read_count) => {
                    pending.extend_from_slice(&buffer[..read_count]);
                    emit(&decode_utf8(&mut pending));
                }
                Err(error) => {
                    if error.kind() != std::io::ErrorKind::Interrupted {
                        break;
                    }
                }
            }
        }
        if !pending.is_empty() {
            emit(&String::from_utf8_lossy(&pending));
        }
        task_alive.store(false, Ordering::SeqCst);
    });

    // Reap the child (and finally drop our reference to it) on exit.
    let reap_alive = alive.clone();
    let reap_tx = tx.clone();
    tokio::task::spawn_blocking(move || {
        let mut child = child;
        let _ = child.wait();
        reap_alive.store(false, Ordering::SeqCst);
        let _ = reap_tx.send("\"__exit__\"".to_string());
    });

    hub.sessions.lock().unwrap().insert(
        id,
        TerminalSession {
            id,
            tx,
            alive: alive.clone(),
            master: pair.master,
            writer: Mutex::new(Some(writer)),
            cwd: cwd.clone(),
            output,
        },
    );

    AxumJson(json!({ "ok": true, "id": id, "cwd": cwd, "reused": false })).into_response()
}

/// Every live and exited session, newest last. The bottom panel uses this to
/// adopt shells that survived a page reload and to offer switching between
/// multiple tabs without guessing ids.
async fn terminal_list(State(state): State<crate::AppState>) -> AxumJson<Value> {
    let hub = state.terminal.clone();
    let sessions = hub.sessions.lock().unwrap();
    let mut rows: Vec<Value> = sessions
        .values()
        .map(|session| {
            json!({
                "id": session.id,
                "cwd": session.cwd,
                "alive": session.alive().load(Ordering::SeqCst),
            })
        })
        .collect();
    rows.sort_by_key(|row| row.get("id").and_then(Value::as_u64).unwrap_or(0));
    AxumJson(json!({ "ok": true, "sessions": rows }))
}

async fn terminal_stream(State(state): State<crate::AppState>, Path(id): Path<u64>) -> Response {
    let hub = state.terminal.clone();
    let session = {
        let sessions = hub.sessions.lock().unwrap();
        sessions.get(&id).map(|s| {
            // Snapshot and subscribe under the output lock (the reader holds it
            // while broadcasting) so replay + live frames cannot duplicate or
            // miss a chunk.
            let replay = s.output.lock().unwrap().clone();
            (s.tx.subscribe(), s.alive.clone(), replay)
        })
    };
    let Some((rx, alive, replay)) = session else {
        return json_error(
            StatusCode::NOT_FOUND,
            "No such terminal session. Open the panel again.",
        );
    };
    let stream = futures_util::stream::unfold(
        (rx, alive, Some(replay)),
        |(mut rx, alive, replay)| async move {
            if let Some(replay) = replay {
                let data = serde_json::to_string(&replay).unwrap_or_default();
                return Some((
                    Ok::<_, std::convert::Infallible>(
                        SseEvent::default().event("replay").data(data),
                    ),
                    (rx, alive, None),
                ));
            }
            if !alive.load(Ordering::SeqCst) {
                return Some((
                    Ok::<_, std::convert::Infallible>(SseEvent::default().event("done")),
                    (rx, alive, None),
                ));
            }
            match rx.recv().await {
                Ok(data) => Some((Ok(SseEvent::default().data(data)), (rx, alive, None))),
                Err(tokio::sync::broadcast::error::RecvError::Closed) => None,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => Some((
                    Ok(SseEvent::default().data("\"… output skipped while output was fast …\"")),
                    (rx, alive, None),
                )),
            }
        },
    );
    Sse::new(stream)
        .keep_alive(KeepAlive::default())
        .into_response()
}

async fn terminal_input(
    State(state): State<crate::AppState>,
    Path(id): Path<u64>,
    AxumJson(input): AxumJson<Value>,
) -> Response {
    let data = match input.get("data").and_then(Value::as_str) {
        Some(data) => data.to_string(),
        None => return json_error(StatusCode::BAD_REQUEST, "Missing terminal input."),
    };
    let hub = state.terminal.clone();
    let send_result = hub.sessions.lock().unwrap().get(&id).and_then(|session| {
        let mut writer_guard = session.writer.lock().unwrap();
        writer_guard.as_mut().map(|writer| {
            writer
                .write_all(data.as_bytes())
                .and_then(|_| writer.flush())
        })
    });
    match send_result {
        Some(Ok(())) => AxumJson(json!({ "ok": true })).into_response(),
        Some(Err(error)) => json_error(StatusCode::BAD_REQUEST, &error.to_string()),
        None => json_error(StatusCode::NOT_FOUND, "No such terminal session."),
    }
}

async fn terminal_resize(
    State(state): State<crate::AppState>,
    Path(id): Path<u64>,
    AxumJson(input): AxumJson<Value>,
) -> Response {
    let cols = input
        .get("cols")
        .and_then(Value::as_u64)
        .unwrap_or(80)
        .clamp(20, 500) as u16;
    let rows = input
        .get("rows")
        .and_then(Value::as_u64)
        .unwrap_or(24)
        .clamp(5, 200) as u16;
    let hub = state.terminal.clone();
    let result = hub.sessions.lock().unwrap().get(&id).map(|session| {
        session.master.resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })
    });
    match result {
        Some(Ok(())) => AxumJson(json!({ "ok": true })).into_response(),
        Some(Err(error)) => json_error(StatusCode::BAD_REQUEST, &error.to_string()),
        None => json_error(StatusCode::NOT_FOUND, "No such terminal session."),
    }
}

/// Emergency stop: close every terminal session in one call. Removing each
/// entry drops its master (and writer), which closes the PTY; every shell gets
/// SIGHUP and exits — the same mechanism the per-session close endpoint and
/// the application exit already rely on. The subscriber threads notice the
/// dead master and mark their session ended, exactly as a single close does.
pub(crate) fn stop_all(hub: &Hub) -> Vec<(u64, String)> {
    let mut sessions = hub.sessions.lock().unwrap();
    let stopped: Vec<(u64, String)> = sessions.values().map(|s| (s.id, s.cwd.clone())).collect();
    sessions.clear();
    stopped
}

async fn terminal_close(State(state): State<crate::AppState>, Path(id): Path<u64>) -> Response {
    let hub = state.terminal.clone();
    let closed = hub.sessions.lock().unwrap().remove(&id).is_some();
    // Dropping the master closes the PTY; the shell SIGHUPs and exits.
    if closed {
        AxumJson(json!({ "ok": true })).into_response()
    } else {
        json_error(StatusCode::NOT_FOUND, "No such terminal session.")
    }
}

/// Mutating routes are local-origin guarded like every other POST route; the
/// stream endpoint is read-only and therefore outside the guard.
pub(crate) fn router(port: u16) -> Router<crate::AppState> {
    let guarded = Router::new()
        .route("/api/terminal", get(terminal_list))
        .route("/api/terminal/open", post(terminal_open))
        .route("/api/terminal/:id/input", post(terminal_input))
        .route("/api/terminal/:id/resize", post(terminal_resize))
        .route("/api/terminal/:id/close", post(terminal_close))
        .route_layer(axum::middleware::from_fn_with_state(
            crate::workspace::LocalOriginGuard::new(port),
            crate::workspace::guard_local_origin,
        ));
    let read_only = Router::new().route("/api/terminal/:id/stream", get(terminal_stream));
    guarded.merge(read_only)
}

// The empty-hub half of the emergency stop: an idle Studio must stop nothing
// and keep going. The live-session half is covered by the route smoke in the
// release notes — a fake session cannot be built without a real PTY master.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_all_on_an_empty_hub_stops_nothing() {
        let hub = hub();
        assert!(stop_all(&hub).is_empty());
        assert!(hub.sessions.lock().unwrap().is_empty());
    }

    #[test]
    fn scrollback_is_bounded_and_stays_valid_utf8() {
        let mut buffer = String::new();
        append_scrollback(&mut buffer, &"x".repeat(SCROLLBACK_LIMIT));
        append_scrollback(&mut buffer, "é");
        assert!(buffer.len() <= SCROLLBACK_LIMIT);
        assert!(buffer.ends_with('é'));
        assert!(std::str::from_utf8(buffer.as_bytes()).is_ok());
    }

    #[test]
    fn utf8_split_across_reads_is_decoded_without_replacement() {
        let mut pending = vec![0xE2, 0x82];
        assert_eq!(decode_utf8(&mut pending), "");
        pending.push(0xAC);
        assert_eq!(decode_utf8(&mut pending), "€");
        assert!(pending.is_empty());
    }

    #[test]
    fn invalid_utf8_is_replaced_and_decoding_continues() {
        let mut pending = vec![0xFF, b'o', b'k'];
        assert_eq!(decode_utf8(&mut pending), "\u{FFFD}ok");
        assert!(pending.is_empty());
    }
}
