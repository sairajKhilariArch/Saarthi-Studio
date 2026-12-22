//! Live visibility for the JARVIS ↔ Sarthi Studio connection.
//!
//! The host API already authenticates every request with its bearer token.
//! This module does not add a second transport or polling loop: it observes the
//! existing authenticated requests, treats them as heartbeats, and exposes a
//! loopback-only snapshot for the Studio UI. A session is connected only after
//! an authenticated request received a successful HTTP response, and it expires
//! when no authenticated request or in-flight request has been seen for the
//! heartbeat window.

use crate::events::Hub;
use axum::{extract::Extension, http::HeaderMap, routing::get, Json, Router};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// JARVIS polls the Host API every 2 seconds by default (up to 10 seconds when
/// configured). A 15-second window tolerates one slow poll and detects a closed
/// or unresponsive process quickly.
pub(crate) const DEFAULT_HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone)]
pub(crate) struct HostMonitor {
    inner: Arc<Mutex<State>>,
    hub: Hub,
    heartbeat_timeout: Duration,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ClientDescriptor {
    key: String,
    identity: String,
    user_agent: String,
    recognized: bool,
}

impl ClientDescriptor {
    pub(crate) fn from_headers(headers: &HeaderMap) -> Self {
        let user_agent = sanitized_header(headers, "user-agent").unwrap_or_default();
        let declared = sanitized_header(headers, "x-saarthi-client").unwrap_or_default();
        let session = sanitized_header(headers, "x-saarthi-session").unwrap_or_default();
        let ua_lower = user_agent.to_ascii_lowercase();
        let declared_lower = declared.to_ascii_lowercase();
        // Current JARVIS uses Python requests without extra headers. A future
        // client can declare itself explicitly with X-Saarthi-Client: JARVIS,
        // and may add X-Saarthi-Session to separate concurrent launches.
        let recognized = declared_lower == "jarvis"
            || ua_lower == "python-requests"
            || ua_lower.starts_with("python-requests/");
        let identity = if recognized {
            "JARVIS".to_string()
        } else if !declared.is_empty() {
            declared.clone()
        } else if !user_agent.is_empty() {
            user_agent.clone()
        } else {
            "Unknown client".to_string()
        };
        let key = if !session.is_empty() {
            format!(
                "session:{}:{}",
                identity.to_ascii_lowercase(),
                session.to_ascii_lowercase()
            )
        } else if !declared.is_empty() {
            format!("client:{}:{}", declared_lower, ua_lower)
        } else if !ua_lower.is_empty() {
            format!("ua:{ua_lower}")
        } else {
            "unknown".to_string()
        };
        Self {
            key,
            identity,
            user_agent,
            recognized,
        }
    }
}

fn sanitized_header(headers: &HeaderMap, name: &str) -> Option<String> {
    let value = headers.get(name)?.to_str().ok()?;
    let cleaned: String = value
        .chars()
        .filter(|character| !character.is_control())
        .take(160)
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

struct State {
    host_api: HostApiStatus,
    host_api_address: Option<String>,
    sessions: HashMap<String, Session>,
    last_auth_failure: Option<AuthFailure>,
    last_response_error: Option<String>,
    last_seen: Option<LastSeen>,
    last_connection_at: Option<SystemTime>,
    last_heartbeat_at: Option<SystemTime>,
    last_successful_communication_at: Option<SystemTime>,
}

#[derive(Clone, Debug)]
enum HostApiStatus {
    Disabled,
    Starting,
    Running,
    Unavailable { reason: String },
}

#[derive(Clone, Debug)]
struct Session {
    client: ClientDescriptor,
    connected_at: Option<SystemTime>,
    last_heartbeat_at: SystemTime,
    last_activity_at: SystemTime,
    last_success_at: Option<SystemTime>,
    in_flight: u32,
}

#[derive(Clone, Debug)]
struct AuthFailure {
    client: ClientDescriptor,
    reason: String,
    at: SystemTime,
}

#[derive(Clone, Debug)]
struct LastSeen {
    client: ClientDescriptor,
    at: SystemTime,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum JarvisStatus {
    Connected,
    Disconnected,
    Connecting,
    AuthFailed,
    HostApiUnavailable,
}

impl JarvisStatus {
    fn code(self) -> &'static str {
        match self {
            Self::Connected => "connected",
            Self::Disconnected => "disconnected",
            Self::Connecting => "connecting",
            Self::AuthFailed => "auth_failed",
            Self::HostApiUnavailable => "host_api_unavailable",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Connected => "Connected",
            Self::Disconnected => "Disconnected",
            Self::Connecting => "Connecting",
            Self::AuthFailed => "Authentication failed",
            Self::HostApiUnavailable => "Host API unavailable",
        }
    }
}

impl HostMonitor {
    pub(crate) fn new(hub: Hub) -> Self {
        Self::with_timeout(hub, DEFAULT_HEARTBEAT_TIMEOUT)
    }

    fn with_timeout(hub: Hub, heartbeat_timeout: Duration) -> Self {
        Self {
            inner: Arc::new(Mutex::new(State {
                host_api: HostApiStatus::Disabled,
                host_api_address: None,
                sessions: HashMap::new(),
                last_auth_failure: None,
                last_response_error: None,
                last_seen: None,
                last_connection_at: None,
                last_heartbeat_at: None,
                last_successful_communication_at: None,
            })),
            hub,
            heartbeat_timeout,
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(crate) fn set_host_api_disabled(&self) {
        self.update_host_api(|state| {
            state.host_api = HostApiStatus::Disabled;
            state.host_api_address = None;
            clear_connection_attempts(state);
        });
    }

    pub(crate) fn set_host_api_starting(&self, address: String) {
        self.update_host_api(|state| {
            state.host_api = HostApiStatus::Starting;
            state.host_api_address = Some(address);
            clear_connection_attempts(state);
        });
    }

    pub(crate) fn set_host_api_running(&self, address: String) {
        self.update_host_api(|state| {
            state.host_api = HostApiStatus::Running;
            state.host_api_address = Some(address);
            clear_connection_attempts(state);
        });
    }

    pub(crate) fn set_host_api_unavailable(&self, reason: impl Into<String>) {
        let reason = reason.into();
        self.update_host_api(|state| {
            state.host_api = HostApiStatus::Unavailable { reason };
            clear_connection_attempts(state);
        });
    }

    fn update_host_api(&self, update: impl FnOnce(&mut State)) {
        let now = SystemTime::now();
        let snapshot = {
            let mut state = self.lock();
            update(&mut state);
            snapshot_locked(&mut state, now, self.heartbeat_timeout)
        };
        self.hub.publish(snapshot);
    }

    pub(crate) fn record_authenticated_request(&self, client: &ClientDescriptor) {
        self.record_authenticated_request_at(client, SystemTime::now());
    }

    fn record_authenticated_request_at(&self, client: &ClientDescriptor, now: SystemTime) {
        let snapshot = {
            let mut state = self.lock();
            cleanup_expired(&mut state, now, self.heartbeat_timeout);
            let was_connected = has_connected_session(&state, now, self.heartbeat_timeout);
            state.last_auth_failure = None;
            state.last_heartbeat_at = Some(now);
            state.last_seen = Some(LastSeen {
                client: client.clone(),
                at: now,
            });
            if let Some(session) = state.sessions.get_mut(&client.key) {
                session.client = client.clone();
                session.last_heartbeat_at = now;
                session.last_activity_at = now;
                session.in_flight = session.in_flight.saturating_add(1);
            } else {
                state.sessions.insert(
                    client.key.clone(),
                    Session {
                        client: client.clone(),
                        connected_at: None,
                        last_heartbeat_at: now,
                        last_activity_at: now,
                        last_success_at: None,
                        in_flight: 1,
                    },
                );
            }
            // While already connected, the response event carries the updated
            // heartbeat timestamp; only publish the transition to Connecting.
            if was_connected {
                None
            } else {
                Some(snapshot_locked(&mut state, now, self.heartbeat_timeout))
            }
        };
        if let Some(snapshot) = snapshot {
            self.hub.publish(snapshot);
        }
    }

    pub(crate) fn record_auth_failure(&self, client: &ClientDescriptor) {
        self.record_auth_failure_at(client, SystemTime::now());
    }

    fn record_auth_failure_at(&self, client: &ClientDescriptor, now: SystemTime) {
        let reason =
            "Authentication failed: the bearer token was rejected by the Host API.".to_string();
        let snapshot = {
            let mut state = self.lock();
            cleanup_expired(&mut state, now, self.heartbeat_timeout);
            state.last_auth_failure = Some(AuthFailure {
                client: client.clone(),
                reason,
                at: now,
            });
            state.last_seen = Some(LastSeen {
                client: client.clone(),
                at: now,
            });
            snapshot_locked(&mut state, now, self.heartbeat_timeout)
        };
        self.hub.publish(snapshot);
    }

    pub(crate) fn record_response(&self, client: &ClientDescriptor, status_code: u16) {
        self.record_response_at(client, status_code, SystemTime::now());
    }

    fn record_response_at(&self, client: &ClientDescriptor, status_code: u16, now: SystemTime) {
        let snapshot = {
            let mut state = self.lock();
            cleanup_expired(&mut state, now, self.heartbeat_timeout);
            let success = (200..300).contains(&status_code);
            let mut established = false;
            let mut session_found = false;
            if let Some(session) = state.sessions.get_mut(&client.key) {
                session_found = true;
                session.in_flight = session.in_flight.saturating_sub(1);
                session.last_activity_at = now;
                if success {
                    session.last_success_at = Some(now);
                    if session.connected_at.is_none() {
                        session.connected_at = Some(now);
                        established = true;
                    }
                }
            }
            if session_found {
                if success {
                    if established {
                        state.last_connection_at = Some(now);
                    }
                    state.last_successful_communication_at = Some(now);
                    state.last_response_error = None;
                } else {
                    state.last_response_error = Some(format!(
                        "Host API returned HTTP {status_code} for an authenticated request."
                    ));
                }
            }
            snapshot_locked(&mut state, now, self.heartbeat_timeout)
        };
        self.hub.publish(snapshot);
    }

    pub(crate) fn expire_stale(&self) {
        self.expire_stale_at(SystemTime::now());
    }

    pub(crate) fn expire_stale_at(&self, now: SystemTime) {
        let snapshot = {
            let mut state = self.lock();
            let before = derive_status(&state, now, self.heartbeat_timeout).0;
            let removed = cleanup_expired(&mut state, now, self.heartbeat_timeout);
            let after = derive_status(&state, now, self.heartbeat_timeout).0;
            if removed > 0 || before != after {
                Some(snapshot_locked(&mut state, now, self.heartbeat_timeout))
            } else {
                None
            }
        };
        if let Some(snapshot) = snapshot {
            self.hub.publish(snapshot);
        }
    }

    pub(crate) fn snapshot(&self) -> Value {
        let now = SystemTime::now();
        let mut state = self.lock();
        snapshot_locked(&mut state, now, self.heartbeat_timeout)
    }

    pub(crate) async fn expiry_loop(self) {
        let mut interval = tokio::time::interval(Duration::from_secs(1));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        interval.tick().await;
        loop {
            interval.tick().await;
            self.expire_stale();
        }
    }
}

fn clear_connection_attempts(state: &mut State) {
    state.sessions.clear();
    state.last_auth_failure = None;
    state.last_response_error = None;
}

fn is_within(now: SystemTime, then: SystemTime, window: Duration) -> bool {
    match now.duration_since(then) {
        Ok(age) => age <= window,
        // A backwards wall-clock step still shows the last known recent state;
        // the session expires after a real timeout once the clock catches up.
        Err(_) => true,
    }
}

fn session_is_active(session: &Session, now: SystemTime, timeout: Duration) -> bool {
    session.in_flight > 0 || is_within(now, session.last_activity_at, timeout)
}

fn session_is_connected(session: &Session, now: SystemTime, timeout: Duration) -> bool {
    session_is_active(session, now, timeout)
        && session.connected_at.is_some()
        && session.last_success_at.is_some()
}

fn has_connected_session(state: &State, now: SystemTime, timeout: Duration) -> bool {
    state
        .sessions
        .values()
        .any(|session| session_is_connected(session, now, timeout))
}

fn cleanup_expired(state: &mut State, now: SystemTime, timeout: Duration) -> usize {
    let before = state.sessions.len();
    state.sessions.retain(|_, session| {
        session.in_flight > 0 || is_within(now, session.last_activity_at, timeout)
    });
    before.saturating_sub(state.sessions.len())
}

fn derive_status(
    state: &State,
    now: SystemTime,
    timeout: Duration,
) -> (JarvisStatus, Option<String>) {
    match &state.host_api {
        HostApiStatus::Disabled | HostApiStatus::Unavailable { .. } => {
            (JarvisStatus::HostApiUnavailable, None)
        }
        HostApiStatus::Starting => (JarvisStatus::Connecting, None),
        HostApiStatus::Running => {
            let mut connected: Option<(&String, SystemTime)> = None;
            let mut connecting = false;
            for (key, session) in &state.sessions {
                if !session_is_active(session, now, timeout) {
                    continue;
                }
                if session_is_connected(session, now, timeout) {
                    let stamp = session.last_activity_at;
                    if connected
                        .as_ref()
                        .map(|(_, previous)| stamp > *previous)
                        .unwrap_or(true)
                    {
                        connected = Some((key, stamp));
                    }
                } else if session.connected_at.is_none() && session.in_flight > 0 {
                    connecting = true;
                }
            }
            if let Some((key, _)) = connected {
                return (JarvisStatus::Connected, Some(key.clone()));
            }
            if connecting {
                return (JarvisStatus::Connecting, None);
            }
            if let Some(failure) = &state.last_auth_failure {
                if is_within(now, failure.at, timeout) {
                    return (JarvisStatus::AuthFailed, None);
                }
            }
            (JarvisStatus::Disconnected, None)
        }
    }
}

fn snapshot_locked(state: &mut State, now: SystemTime, timeout: Duration) -> Value {
    cleanup_expired(state, now, timeout);
    let (status, primary_key) = derive_status(state, now, timeout);
    let active_session = primary_key.as_ref().and_then(|key| state.sessions.get(key));
    let connecting_session = if status == JarvisStatus::Connecting && active_session.is_none() {
        state
            .sessions
            .values()
            .filter(|session| {
                session.connected_at.is_none()
                    && session.in_flight > 0
                    && session_is_active(session, now, timeout)
            })
            .max_by_key(|session| session.last_activity_at)
    } else {
        None
    };
    let recent_failure = state
        .last_auth_failure
        .as_ref()
        .filter(|failure| is_within(now, failure.at, timeout));
    let display_client = if let Some(session) = active_session.or(connecting_session) {
        Some((&session.client, session.last_activity_at))
    } else if let Some(failure) = recent_failure {
        Some((&failure.client, failure.at))
    } else {
        state.last_seen.as_ref().map(|seen| (&seen.client, seen.at))
    };

    let (host_status, host_label, host_reason) = match &state.host_api {
        HostApiStatus::Disabled => (
            "disabled",
            "Disabled",
            Some("Host API is disabled in Saarthi Studio.".to_string()),
        ),
        HostApiStatus::Starting => (
            "starting",
            "Starting",
            Some("Host API is starting.".to_string()),
        ),
        HostApiStatus::Running => ("running", "Running", None),
        HostApiStatus::Unavailable { reason } => {
            ("unavailable", "Unavailable", Some(reason.clone()))
        }
    };
    let host_address = match &state.host_api {
        HostApiStatus::Disabled => None,
        _ => state.host_api_address.clone(),
    };

    let host_running = matches!(state.host_api, HostApiStatus::Running);
    let host_starting = matches!(state.host_api, HostApiStatus::Starting);
    let has_history = state.last_heartbeat_at.is_some()
        || state.last_successful_communication_at.is_some()
        || state.last_connection_at.is_some();

    let failure_reason = match status {
        JarvisStatus::Connected => None,
        JarvisStatus::AuthFailed => Some(
            recent_failure
                .map(|failure| failure.reason.clone())
                .unwrap_or_else(|| {
                    "Authentication failed: the bearer token was rejected by the Host API."
                        .to_string()
                }),
        ),
        JarvisStatus::HostApiUnavailable => host_reason.clone(),
        JarvisStatus::Connecting => {
            if host_starting {
                Some("Host API is starting.".to_string())
            } else {
                Some(
                    "Bearer token verified; waiting for a successful response from the Host API."
                        .to_string(),
                )
            }
        }
        JarvisStatus::Disconnected => {
            if let Some(failure) = &state.last_auth_failure {
                Some(format!(
                    "The last authentication attempt failed: {}",
                    failure.reason
                ))
            } else if let Some(error) = &state.last_response_error {
                Some(error.clone())
            } else if host_running && has_history {
                Some(format!(
                    "No authenticated heartbeat was received for more than {} seconds. JARVIS may have closed or become unresponsive.",
                    timeout.as_secs()
                ))
            } else if host_running {
                Some("Waiting for JARVIS to connect and authenticate.".to_string())
            } else {
                host_reason.clone()
            }
        }
    };

    let (auth_state, auth_label, auth_detail) = match status {
        JarvisStatus::HostApiUnavailable => (
            "unavailable",
            "Unavailable",
            host_reason
                .clone()
                .or_else(|| Some("Host API is not running.".to_string())),
        ),
        JarvisStatus::Connected => (
            "authenticated",
            "Authenticated",
            Some("The latest heartbeat carried a verified bearer token.".to_string()),
        ),
        JarvisStatus::Connecting if host_starting => (
            "not_verified",
            "Not verified",
            Some("Host API is starting.".to_string()),
        ),
        JarvisStatus::Connecting => (
            "authenticated",
            "Authenticated",
            Some(
                "Bearer token verified; waiting for a successful authenticated response."
                    .to_string(),
            ),
        ),
        JarvisStatus::AuthFailed => (
            "failed",
            "Failed",
            Some("The Host API rejected the bearer token.".to_string()),
        ),
        JarvisStatus::Disconnected => {
            if state.last_auth_failure.is_some() {
                (
                    "failed",
                    "Failed",
                    Some(
                        "The last authentication attempt was rejected by the Host API.".to_string(),
                    ),
                )
            } else if has_history {
                (
                    "not_verified",
                    "Not verified",
                    Some("The last authenticated heartbeat has expired.".to_string()),
                )
            } else {
                (
                    "not_verified",
                    "Not verified",
                    Some("No authenticated JARVIS request has been received.".to_string()),
                )
            }
        }
    };

    let client_json = display_client.map(|(client, seen_at)| {
        json!({
            "identity": client.identity,
            "user_agent": if client.user_agent.is_empty() {
                Value::Null
            } else {
                json!(client.user_agent)
            },
            "recognized": client.recognized,
            "last_seen_at": unix_ms(seen_at),
        })
    });

    json!({
        "type": "jarvis-connection",
        "generated_at": unix_ms(now),
        "status": status.code(),
        "label": status.label(),
        "failure_reason": failure_reason.clone(),
        "error": failure_reason,
        "host_api": {
            "status": host_status,
            "label": host_label,
            "address": host_address,
            "reason": host_reason,
        },
        "authentication": {
            "state": auth_state,
            "label": auth_label,
            "detail": auth_detail,
        },
        "client": client_json,
        "last_successful_connection_at": state.last_connection_at.map(unix_ms),
        "last_heartbeat_at": state.last_heartbeat_at.map(unix_ms),
        "last_successful_communication_at": state.last_successful_communication_at.map(unix_ms),
    })
}

fn unix_ms(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

/// Local UI route. The top-level local origin guard and security headers still
/// wrap this router when it is merged into the Studio application router.
pub(crate) fn local_route(monitor: HostMonitor) -> Router<crate::AppState> {
    Router::new()
        .route("/api/jarvis-connection", get(jarvis_connection))
        .layer(Extension(monitor))
}

async fn jarvis_connection(Extension(monitor): Extension<HostMonitor>) -> Json<Value> {
    Json(monitor.snapshot())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn client(user_agent: &str, session: Option<&str>) -> ClientDescriptor {
        let mut headers = HeaderMap::new();
        if !user_agent.is_empty() {
            headers.insert("user-agent", HeaderValue::from_str(user_agent).unwrap());
        }
        if let Some(session) = session {
            headers.insert("x-saarthi-session", HeaderValue::from_str(session).unwrap());
        }
        ClientDescriptor::from_headers(&headers)
    }

    fn monitor_running() -> HostMonitor {
        let monitor = HostMonitor::with_timeout(Hub::new(), Duration::from_secs(15));
        monitor.set_host_api_running("https://127.0.0.1:8766/api/host/v1".to_string());
        monitor
    }

    fn at(base: SystemTime, seconds: u64) -> SystemTime {
        base + Duration::from_secs(seconds)
    }

    #[test]
    fn fresh_running_host_api_is_disconnected_until_authenticated_communication() {
        let monitor = monitor_running();
        let snapshot = monitor.snapshot();
        assert_eq!(snapshot["status"], "disconnected");
        assert_eq!(snapshot["label"], "Disconnected");
        assert_eq!(snapshot["host_api"]["status"], "running");
        assert_eq!(
            snapshot["host_api"]["address"],
            "https://127.0.0.1:8766/api/host/v1"
        );
        assert_eq!(snapshot["authentication"]["state"], "not_verified");
        assert!(snapshot["client"].is_null());
        assert!(snapshot["last_successful_connection_at"].is_null());
        assert!(snapshot["last_heartbeat_at"].is_null());
        assert!(snapshot["last_successful_communication_at"].is_null());
    }

    #[test]
    fn host_api_starting_is_connecting_not_unavailable() {
        let monitor = HostMonitor::with_timeout(Hub::new(), Duration::from_secs(15));
        monitor.set_host_api_starting("https://127.0.0.1:8766/api/host/v1".to_string());
        let snapshot = monitor.snapshot();
        assert_eq!(snapshot["status"], "connecting");
        assert_eq!(snapshot["label"], "Connecting");
        assert_eq!(snapshot["host_api"]["status"], "starting");
        assert_eq!(snapshot["authentication"]["state"], "not_verified");
    }

    #[test]
    fn connection_is_connecting_until_authenticated_response_succeeds() {
        let monitor = monitor_running();
        let jarvis = client("python-requests/2.32.3", None);
        let base = SystemTime::now();
        monitor.record_authenticated_request_at(&jarvis, base);
        let pending = monitor.snapshot_locked_at(base);
        assert_eq!(pending["status"], "connecting");
        assert_eq!(pending["label"], "Connecting");
        assert_eq!(pending["authentication"]["state"], "authenticated");
        assert_eq!(pending["client"]["identity"], "JARVIS");
        assert_eq!(pending["client"]["user_agent"], "python-requests/2.32.3");

        monitor.record_response_at(&jarvis, 200, at(base, 1));
        let connected = monitor.snapshot_locked_at(at(base, 1));
        assert_eq!(connected["status"], "connected");
        assert_eq!(connected["label"], "Connected");
        assert_eq!(connected["failure_reason"], Value::Null);
        assert!(connected["last_successful_connection_at"]
            .as_u64()
            .is_some());
        assert!(connected["last_heartbeat_at"].as_u64().is_some());
        assert!(connected["last_successful_communication_at"]
            .as_u64()
            .is_some());
    }

    #[test]
    fn stale_heartbeat_disconnects_and_reconnect_updates_connection_time() {
        let monitor = monitor_running();
        let jarvis = client("python-requests/2.32.3", None);
        let base = SystemTime::now();
        monitor.record_authenticated_request_at(&jarvis, base);
        monitor.record_response_at(&jarvis, 200, base);
        let first_connection = monitor.snapshot_locked_at(base)["last_successful_connection_at"]
            .as_u64()
            .expect("connection timestamp");

        monitor.expire_stale_at(at(base, 16));
        let disconnected = monitor.snapshot_locked_at(at(base, 16));
        assert_eq!(disconnected["status"], "disconnected");
        assert_eq!(disconnected["label"], "Disconnected");
        assert_eq!(disconnected["host_api"]["status"], "running");
        assert!(disconnected["failure_reason"]
            .as_str()
            .unwrap()
            .contains("15 seconds"));
        assert_eq!(
            disconnected["last_successful_connection_at"].as_u64(),
            Some(first_connection)
        );
        assert_eq!(disconnected["authentication"]["state"], "not_verified");

        monitor.record_authenticated_request_at(&jarvis, at(base, 20));
        assert_eq!(
            monitor.snapshot_locked_at(at(base, 20))["status"],
            "connecting"
        );
        monitor.record_response_at(&jarvis, 200, at(base, 21));
        let reconnected = monitor.snapshot_locked_at(at(base, 21));
        assert_eq!(reconnected["status"], "connected");
        assert!(
            reconnected["last_successful_connection_at"]
                .as_u64()
                .unwrap()
                > first_connection
        );
    }

    #[test]
    fn authentication_failure_reports_generic_reason_without_any_secret() {
        let monitor = monitor_running();
        let jarvis = client("python-requests/2.32.3", None);
        let base = SystemTime::now();
        monitor.record_auth_failure_at(&jarvis, base);
        let failed = monitor.snapshot_locked_at(base);
        assert_eq!(failed["status"], "auth_failed");
        assert_eq!(failed["label"], "Authentication failed");
        assert_eq!(failed["authentication"]["state"], "failed");
        assert_eq!(
            failed["failure_reason"],
            "Authentication failed: the bearer token was rejected by the Host API."
        );
        assert_eq!(failed["client"]["identity"], "JARVIS");
        let text = failed.to_string();
        assert!(!text.contains("sarthi_host_v1_"));
        assert!(!text.contains("wrong-token"));

        // Once retries stop, the stale failure no longer reports JARVIS as
        // currently failing authentication, while the auth detail stays honest.
        monitor.expire_stale_at(at(base, 16));
        let stale = monitor.snapshot_locked_at(at(base, 16));
        assert_eq!(stale["status"], "disconnected");
        assert_eq!(stale["authentication"]["state"], "failed");
    }

    #[test]
    fn host_api_stopping_overrides_active_connection() {
        let monitor = monitor_running();
        let jarvis = client("python-requests/2.32.3", None);
        let base = SystemTime::now();
        monitor.record_authenticated_request_at(&jarvis, base);
        monitor.record_response_at(&jarvis, 200, base);
        assert_eq!(monitor.snapshot_locked_at(base)["status"], "connected");

        monitor.set_host_api_unavailable("Host API listener stopped.");
        let stopped = monitor.snapshot_locked_at(base);
        assert_eq!(stopped["status"], "host_api_unavailable");
        assert_eq!(stopped["label"], "Host API unavailable");
        assert_eq!(stopped["host_api"]["status"], "unavailable");
        assert_eq!(stopped["host_api"]["reason"], "Host API listener stopped.");
        assert_eq!(stopped["authentication"]["state"], "unavailable");
        assert_eq!(
            stopped["host_api"]["address"],
            "https://127.0.0.1:8766/api/host/v1"
        );
    }

    #[test]
    fn multiple_launches_and_failed_attempts_do_not_corrupt_connection_state() {
        let monitor = monitor_running();
        let launch_a = client("python-requests/2.32.3", Some("launch-a"));
        let launch_b = client("python-requests/2.32.3", Some("launch-b"));
        let other_client = client("curl/8.0", Some("intruder"));
        let base = SystemTime::now();
        monitor.record_authenticated_request_at(&launch_a, base);
        monitor.record_response_at(&launch_a, 200, base);
        monitor.record_authenticated_request_at(&launch_b, at(base, 5));
        monitor.record_response_at(&launch_b, 200, at(base, 5));
        // A failed attempt from another client must not break active sessions.
        monitor.record_auth_failure_at(&other_client, at(base, 6));
        let connected = monitor.snapshot_locked_at(at(base, 6));
        assert_eq!(connected["status"], "connected");
        assert_eq!(connected["authentication"]["state"], "authenticated");
        assert_eq!(connected["client"]["identity"], "JARVIS");

        // Launch A expires, launch B is still within the heartbeat window.
        monitor.expire_stale_at(at(base, 18));
        assert_eq!(
            monitor.snapshot_locked_at(at(base, 18))["status"],
            "connected"
        );
        // Both launches stop; no heartbeat remains.
        monitor.expire_stale_at(at(base, 22));
        let disconnected = monitor.snapshot_locked_at(at(base, 22));
        assert_eq!(disconnected["status"], "disconnected");
        assert!(disconnected["failure_reason"]
            .as_str()
            .unwrap()
            .contains("last authentication attempt failed"));
    }

    #[test]
    fn repeated_authenticated_requests_refresh_one_logical_connection() {
        let monitor = monitor_running();
        let jarvis = client("python-requests/2.32.3", None);
        let base = SystemTime::now();
        monitor.record_authenticated_request_at(&jarvis, base);
        monitor.record_response_at(&jarvis, 200, base);
        let first = monitor.snapshot_locked_at(base);
        let first_connection = first["last_successful_connection_at"].as_u64();
        monitor.record_authenticated_request_at(&jarvis, at(base, 2));
        monitor.record_response_at(&jarvis, 200, at(base, 2));
        let second = monitor.snapshot_locked_at(at(base, 2));
        assert_eq!(second["status"], "connected");
        assert_eq!(
            second["last_successful_connection_at"].as_u64(),
            first_connection
        );
        assert!(second["last_heartbeat_at"].as_u64() > first["last_heartbeat_at"].as_u64());
        assert!(
            second["last_successful_communication_at"].as_u64()
                > first["last_successful_communication_at"].as_u64()
        );
    }

    impl HostMonitor {
        fn snapshot_locked_at(&self, now: SystemTime) -> Value {
            let mut state = self.lock();
            snapshot_locked(&mut state, now, self.heartbeat_timeout)
        }
    }
}
