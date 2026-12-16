//! FreeLLMAPI router lifecycle: start it when needed, and stop it on exit
//! only when this app started it.
//!
//! The installer records where the compose project lives and which port the
//! router uses. This module reads those files, tracks ownership in a small
//! state file, and exposes `free-ai-studio router start|stop|status` plus the
//! `/api/router*` endpoints the UI uses.

use crate::home_dir;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path as FsPath, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

const OWNERSHIP_FILE: &str = ".config/free-ai-studio/router-owned.json";
const INSTALLER_DIR_FILE: &str = ".config/sarthi-studio/freellmapi-dir";
const INSTALLER_PORT_FILE: &str = ".config/sarthi-studio/freellmapi-port";
const COMPOSE_FILES: [&str; 4] = [
    "docker-compose.yml",
    "docker-compose.yaml",
    "compose.yml",
    "compose.yaml",
];
/// The image and container Studio creates when it installs FreeLLMAPI itself.
/// The shape mirrors the project's own compose file — loopback binding, the same
/// volume, the same runtime env — so both install routes are one deployment.
const FREELLMAPI_IMAGE: &str = "ghcr.io/tashfeenahmed/freellmapi:latest";
const FREELLMAPI_CONTAINER: &str = "freellmapi";
const FREELLMAPI_CONTAINER_PORT: u16 = 3001;

#[derive(Clone, Serialize, Deserialize, Default)]
struct Ownership {
    owned_by_app: bool,
}

fn ownership_path() -> PathBuf {
    home_dir().join(OWNERSHIP_FILE)
}

fn load_ownership() -> Ownership {
    fs::read(ownership_path())
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Ownership>(&bytes).ok())
        .unwrap_or_default()
}

fn save_ownership(ownership: &Ownership) {
    save_ownership_file(&ownership_path(), ownership);
}

fn save_ownership_file(path: &FsPath, ownership: &Ownership) {
    let Ok(bytes) = serde_json::to_vec(ownership) else {
        return;
    };
    let _ = write_private_json(path, &bytes);
}

/// Write small private state atomically: temp file, owner-only permissions, then
/// rename, so a crash cannot leave a half-written file behind.
pub(crate) fn write_private_json(path: &FsPath, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temp = path.with_extension("tmp");
    fs::write(&temp, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&temp, fs::Permissions::from_mode(0o600))?;
    }
    fs::rename(&temp, path)
}

fn has_compose_file(dir: &FsPath) -> bool {
    COMPOSE_FILES.iter().any(|name| dir.join(name).is_file())
}

/// Where the FreeLLMAPI compose project lives, if it is installed.
pub(crate) fn compose_dir() -> Option<PathBuf> {
    let configured = fs::read_to_string(home_dir().join(INSTALLER_DIR_FILE))
        .ok()
        .map(|value| PathBuf::from(value.trim()));
    configured
        .into_iter()
        .chain(std::iter::once(home_dir().join("freellmapi")))
        .find(|candidate| has_compose_file(candidate))
}

/// Default port of the installed FreeLLMAPI desktop app.
const FREELLMAPI_DESKTOP_PORT: u16 = 31415;

/// Directories where the FreeLLMAPI desktop app keeps its config and database.
/// The Windows Store build redirects its roaming data into the package cache.
fn desktop_app_dir() -> Option<PathBuf> {
    if let Some(override_dir) = std::env::var_os("FREE_AI_STUDIO_DESKTOP_APP_DIR") {
        let dir = PathBuf::from(override_dir);
        return (dir.join("config.json").is_file() || dir.join("freeapi.db").is_file())
            .then_some(dir);
    }
    let mut candidates = Vec::new();
    if let Some(appdata) = std::env::var_os("APPDATA") {
        candidates.push(PathBuf::from(appdata).join("FreeLLMAPI"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let packages = PathBuf::from(local).join("Packages");
        if let Ok(entries) = fs::read_dir(&packages) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if name.contains("freellmapi") {
                    candidates.push(
                        entry
                            .path()
                            .join("LocalCache")
                            .join("Roaming")
                            .join("FreeLLMAPI"),
                    );
                }
            }
        }
    }
    let home = home_dir();
    candidates.push(home.join(".config").join("FreeLLMAPI"));
    candidates.push(
        home.join("Library")
            .join("Application Support")
            .join("FreeLLMAPI"),
    );
    candidates
        .into_iter()
        .find(|dir| dir.join("config.json").is_file() || dir.join("freeapi.db").is_file())
}

/// The port the desktop app listens on, from its own config file.
fn read_desktop_port(dir: &FsPath) -> u16 {
    fs::read(dir.join("config.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|config| config.get("port").and_then(Value::as_u64))
        .filter(|port| *port > 0 && *port <= u16::MAX as u64)
        .map(|port| port as u16)
        .unwrap_or(FREELLMAPI_DESKTOP_PORT)
}

pub(crate) fn desktop_app_port() -> Option<u16> {
    desktop_app_dir().map(|dir| read_desktop_port(&dir))
}

/// Whether the FreeLLMAPI desktop app is installed for this user.
pub(crate) fn freellmapi_desktop_installed() -> bool {
    desktop_app_dir().is_some()
}

/// The desktop app's own database stores the unified API key clients send.
fn read_unified_api_key(db_path: &FsPath) -> Option<String> {
    if !db_path.is_file() {
        return None;
    }
    let conn =
        rusqlite::Connection::open_with_flags(db_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .ok()?;
    let _ = conn.busy_timeout(Duration::from_millis(500));
    let value: String = conn
        .query_row(
            "SELECT value FROM settings WHERE key = 'unified_api_key'",
            [],
            |row| row.get(0),
        )
        .ok()?;
    let key = value.trim();
    (!key.is_empty()).then(|| key.to_string())
}

/// The key the installed desktop app expects on its OpenAI-compatible API.
pub(crate) fn desktop_api_key() -> Option<String> {
    let dir = desktop_app_dir()?;
    read_unified_api_key(&dir.join("freeapi.db"))
}

/// The desktop app is not a Docker deployment: when no compose project exists
/// and the desktop app is installed, the desktop port is the local router.
fn desktop_mode() -> bool {
    compose_dir().is_none() && freellmapi_desktop_installed()
}

/// Router port: an explicit override or installer record first, then the
/// desktop app when no compose project exists, else 3001.
pub(crate) fn router_port() -> u16 {
    if let Some(port) = std::env::var("FREE_AI_STUDIO_ROUTER_PORT")
        .ok()
        .and_then(|value| value.parse().ok())
    {
        return port;
    }
    if let Some(port) = fs::read_to_string(home_dir().join(INSTALLER_PORT_FILE))
        .ok()
        .and_then(|value| value.trim().parse().ok())
    {
        return port;
    }
    if compose_dir().is_none() {
        if let Some(port) = desktop_app_port() {
            return port;
        }
    }
    3001
}

pub(crate) fn freellmapi_image() -> &'static str {
    FREELLMAPI_IMAGE
}

/// Forget that this app started or owns a router, which uninstall must do: the
/// object it referred to is gone, so shutdown has nothing to stop.
pub(crate) fn forget_ownership(id: &str) {
    match id {
        "freellmapi" => save_ownership(&Ownership {
            owned_by_app: false,
        }),
        "omniroute" => save_omniroute_ownership(false),
        _ => {}
    }
}

/// The container and named volume a gateway's install creates, so update and
/// uninstall address the same objects the install argv named.
pub(crate) fn gateway_container(id: &str) -> Option<(&'static str, &'static str)> {
    match id {
        "omniroute" => Some((OMNIROUTE_CONTAINER, "omniroute-data")),
        "freellmapi" => Some((FREELLMAPI_CONTAINER, "freellmapi-data")),
        _ => None,
    }
}

/// The exact `docker run` argv for a pinned FreeLLMAPI image. The install plan
/// shows these arguments and the installer executes this same list, so an
/// approval names what actually runs.
pub(crate) fn freellmapi_run_args(port: u16, image_ref: &str) -> Vec<String> {
    vec![
        "run".to_string(),
        "-d".to_string(),
        "--name".to_string(),
        FREELLMAPI_CONTAINER.to_string(),
        "--restart".to_string(),
        "unless-stopped".to_string(),
        // Loopback only: FreeLLMAPI is single-user and its own docs say not to
        // expose it. The host port Studio talks to maps onto the port it serves.
        "-p".to_string(),
        format!("127.0.0.1:{port}:{FREELLMAPI_CONTAINER_PORT}"),
        "-v".to_string(),
        "freellmapi-data:/app/server/data".to_string(),
        "-e".to_string(),
        "NODE_ENV=production".to_string(),
        "-e".to_string(),
        format!("PORT={FREELLMAPI_CONTAINER_PORT}"),
        "-e".to_string(),
        "FREELLMAPI_INSTALL_METHOD=docker".to_string(),
        image_ref.to_string(),
    ]
}

/// Whether a FreeLLMAPI container exists at all, running or stopped, so a
/// stopped container reads as "stopped" instead of "not installed".
pub(crate) fn freellmapi_container_exists() -> bool {
    run_cmd(
        "docker",
        &["ps", "-a", "-q", "--filter", "name=^freellmapi$"],
    )
    .map(|ids| !ids.is_empty())
    .unwrap_or(false)
}

fn freellmapi_container_running() -> bool {
    run_cmd("docker", &["ps", "-q", "--filter", "name=^freellmapi$"])
        .map(|ids| !ids.is_empty())
        .unwrap_or(false)
}

/// Bring up whichever deployment exists: the user's compose project when there
/// is one, else the container Studio installed itself.
async fn bring_up() -> Result<(), String> {
    match compose_dir() {
        Some(dir) => tokio::task::spawn_blocking(move || start_compose(&dir))
            .await
            .map_err(|error| format!("Router task failed: {error}"))?
            .map(|_| ()),
        None if freellmapi_container_exists() => tokio::task::spawn_blocking(|| {
            run_cmd("docker", &["start", FREELLMAPI_CONTAINER])
        })
        .await
        .map_err(|error| format!("Router task failed: {error}"))?
        .map(|_| ()),
        None => Err(
            "No FreeLLMAPI compose project or container was found. Install it from the Router panel in Studio, or follow the project's own instructions."
                .to_string(),
        ),
    }
}

async fn bring_down() -> Result<(), String> {
    match compose_dir() {
        Some(dir) => tokio::task::spawn_blocking(move || stop_compose(&dir))
            .await
            .map_err(|error| format!("Router task failed: {error}"))?
            .map(|_| ()),
        None if freellmapi_container_exists() => {
            tokio::task::spawn_blocking(|| run_cmd("docker", &["stop", FREELLMAPI_CONTAINER]))
                .await
                .map_err(|error| format!("Router task failed: {error}"))?
                .map(|_| ())
        }
        None => {
            Err("No FreeLLMAPI compose project or container was found on this machine.".to_string())
        }
    }
}

fn run_compose(dir: &FsPath, args: &[&str]) -> Result<String, String> {
    let output = Command::new("docker")
        .arg("compose")
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|error| format!("Could not run docker compose: {error}"))?;
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    } else if stderr.to_lowercase().contains("permission denied") {
        Err("Docker refused the request (permission denied). Add your user to the docker group: sudo usermod -aG docker $USER, then log out and back in.".into())
    } else {
        Err(if stderr.is_empty() {
            format!("docker compose {} failed", args.join(" "))
        } else {
            stderr
        })
    }
}

pub(crate) fn compose_running(dir: &FsPath) -> bool {
    run_compose(dir, &["ps", "-q"])
        .map(|output| !output.trim().is_empty())
        .unwrap_or(false)
}

pub(crate) fn start_compose(dir: &FsPath) -> Result<String, String> {
    run_compose(dir, &["up", "-d"])
}

pub(crate) fn stop_compose(dir: &FsPath) -> Result<String, String> {
    run_compose(dir, &["down"])
}

/// Run a log-reading command and keep both streams: a container's stderr is part
/// of its log, so dropping it would hide exactly the failures people open logs
/// to find.
fn logs_output(program: &str, args: &[&str], dir: Option<&FsPath>) -> Result<String, String> {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(dir) = dir {
        command.current_dir(dir);
    }
    let output = command
        .output()
        .map_err(|error| format!("Could not run {program}: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("{program} {} failed", args.join(" "))
        } else {
            stderr
        });
    }
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    Ok(text)
}

/// Recent compose output for the router, without following it: `--tail` reads
/// what the containers already wrote, so this cannot hang on a live gateway.
pub(crate) fn compose_logs(dir: &FsPath, tail: usize) -> Result<String, String> {
    logs_output(
        "docker",
        &["compose", "logs", "--no-color", "--tail", &tail.to_string()],
        Some(dir),
    )
}

/// Recent output of the OmniRoute container. `docker logs` refuses when there is
/// no such container, which is the honest answer for a router that was never
/// installed here.
pub(crate) fn omniroute_logs(tail: usize) -> Result<String, String> {
    logs_output(
        "docker",
        &["logs", "--tail", &tail.to_string(), OMNIROUTE_CONTAINER],
        None,
    )
}

/// Is the router answering on its port right now?
pub(crate) async fn reachable(port: u16) -> bool {
    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()
    {
        Ok(client) => client,
        Err(_) => return false,
    };
    client
        .get(format!("http://127.0.0.1:{port}/api/ping"))
        .send()
        .await
        .map(|response| response.status().is_success())
        .unwrap_or(false)
}

pub(crate) struct Status {
    pub port: u16,
    pub reachable: bool,
    pub compose_dir: Option<PathBuf>,
    pub running: bool,
    pub owned_by_app: bool,
    pub message: String,
}

impl Status {
    pub fn to_json(&self) -> Value {
        json!({
            "port": self.port,
            "reachable": self.reachable,
            "compose_dir": self.compose_dir.as_ref().map(|dir| dir.display().to_string()),
            "running": self.running,
            "owned_by_app": self.owned_by_app,
            "message": self.message,
        })
    }
}

pub(crate) async fn status() -> Status {
    let port = router_port();
    let reachable_now = reachable(port).await;
    let dir = compose_dir();
    let desktop = desktop_mode();
    // A container Studio installed has no compose project, so the container is
    // what "up" means there. The desktop app owns its own lifecycle; it is up
    // only when its API answers.
    let running = if desktop {
        reachable_now
    } else {
        dir.as_ref()
            .map(|dir| compose_running(dir))
            .unwrap_or_else(freellmapi_container_running)
    };
    let owned = load_ownership().owned_by_app;
    let message = if reachable_now {
        if desktop {
            "FreeLLMAPI desktop app is responding.".to_string()
        } else {
            "Router is responding.".to_string()
        }
    } else if desktop {
        "FreeLLMAPI desktop app is installed but not answering. Open FreeLLMAPI from the Start menu, then try again. Studio does not start or stop the desktop app.".to_string()
    } else if running {
        "Router containers are up but the API is not answering yet.".to_string()
    } else if let Some(dir) = &dir {
        format!(
            "Router is stopped. Start it with `free-ai-studio router start` or from {}.",
            dir.display()
        )
    } else if freellmapi_container_exists() {
        "Router is stopped. Start it from the Router panel in Studio.".to_string()
    } else {
        "No FreeLLMAPI compose project or container was found on this machine.".to_string()
    };
    Status {
        port,
        reachable: reachable_now,
        compose_dir: dir,
        running,
        owned_by_app: owned,
        message,
    }
}

/// Start the router if it is not already answering. Records ownership so the
/// app only stops what it started itself.
pub(crate) async fn ensure_started() -> Status {
    let port = router_port();
    if reachable(port).await {
        // Already running: never adopt a router the user started.
        if load_ownership().owned_by_app {
            save_ownership(&Ownership {
                owned_by_app: false,
            });
        }
        return status().await;
    }
    // The desktop app is opened by the user; Studio does not start it.
    if desktop_mode() {
        return status().await;
    }
    // Nothing installed means nothing to start, and no noise in the boot log.
    if compose_dir().is_none() && !freellmapi_container_exists() {
        return status().await;
    }
    match bring_up().await {
        Ok(_) => save_ownership(&Ownership { owned_by_app: true }),
        Err(error) => println!("Could not start the router automatically: {error}"),
    }
    status().await
}

/// Bring the router down if this app started it. Called on every clean exit.
pub(crate) async fn shutdown_cleanup() {
    if !load_ownership().owned_by_app {
        return;
    }
    match bring_down().await {
        Ok(_) => println!("Stopped the FreeLLMAPI router this app started."),
        Err(error) => println!("Could not stop the router this app started: {error}"),
    }
    save_ownership(&Ownership {
        owned_by_app: false,
    });
}

/// Explicit start/stop for the CLI and the UI buttons.
pub(crate) async fn manual_start() -> Result<Status, String> {
    if reachable(router_port()).await {
        // The router is already answering, so this app is not what brings it
        // up: never adopt it, otherwise closing the app would stop a router the
        // user started themselves.
        return Ok(status().await);
    }
    if desktop_mode() {
        return Err(
            "FreeLLMAPI is the installed desktop app. Open FreeLLMAPI from the Start menu; Studio does not start or stop it."
                .to_string(),
        );
    }
    bring_up().await?;
    save_ownership(&Ownership { owned_by_app: true });
    Ok(status().await)
}

pub(crate) async fn manual_stop() -> Result<Status, String> {
    if desktop_mode() {
        return Err(
            "FreeLLMAPI is the desktop app, not a router Studio started, so Studio left it running. Close FreeLLMAPI yourself."
                .to_string(),
        );
    }
    bring_down().await?;
    save_ownership(&Ownership {
        owned_by_app: false,
    });
    Ok(status().await)
}

/// `free-ai-studio router <start|stop|status>`
pub(crate) fn run_cli(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let action = args.first().map(String::as_str).unwrap_or("status");
    let runtime = tokio::runtime::Runtime::new()?;
    match action {
        "start" => runtime.block_on(async {
            match manual_start().await {
                Ok(status) => {
                    println!("{}", status.to_json());
                    Ok(())
                }
                Err(error) => Err(error.into()),
            }
        }),
        "stop" => runtime.block_on(async {
            match manual_stop().await {
                Ok(status) => {
                    println!("{}", status.to_json());
                    Ok(())
                }
                Err(error) => Err(error.into()),
            }
        }),
        _ => runtime.block_on(async {
            println!("{}", status().await.to_json());
            Ok(())
        }),
    }
}

/* ---------------------------------------------------------------- */
/* OmniRoute: the second self-hosted gateway Studio can drive.       */
/* Runs as a Docker container (diegosouzapw/omniroute) on 20128; the */
/* same ownership rule as FreeLLMAPI applies: never stop what we did  */
/* not start.                                                        */
/* ---------------------------------------------------------------- */

const OMNIROUTE_PORT: u16 = 20128;
const OMNIROUTE_OWNERSHIP_FILE: &str = ".config/free-ai-studio/omniroute-owned.json";
const OMNIROUTE_CONTAINER: &str = "omniroute";
const OMNIROUTE_IMAGE: &str = "diegosouzapw/omniroute:latest";

/// The image an install fetches, named once so the plan and the run cannot drift.
pub(crate) fn omniroute_image() -> &'static str {
    OMNIROUTE_IMAGE
}

/// The exact `docker run` argv for a pinned OmniRoute image. The install plan
/// shows these arguments and the installer executes this same list, so an
/// approval names what actually runs.
pub(crate) fn omniroute_run_args(port: u16, image_ref: &str) -> Vec<String> {
    vec![
        "run".to_string(),
        "-d".to_string(),
        "--name".to_string(),
        OMNIROUTE_CONTAINER.to_string(),
        "--restart".to_string(),
        "unless-stopped".to_string(),
        // Loopback only, like the other gateway: this app talks to the router
        // over 127.0.0.1, and a bare `-p` would publish it on every interface.
        "-p".to_string(),
        format!("127.0.0.1:{port}:{port}"),
        "-v".to_string(),
        "omniroute-data:/app/data".to_string(),
        image_ref.to_string(),
    ]
}

fn omniroute_ownership_path() -> PathBuf {
    home_dir().join(OMNIROUTE_OWNERSHIP_FILE)
}

fn load_omniroute_ownership() -> Ownership {
    fs::read(omniroute_ownership_path())
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Ownership>(&bytes).ok())
        .unwrap_or_default()
}

fn save_omniroute_ownership(owned_by_app: bool) {
    save_ownership_file(&omniroute_ownership_path(), &Ownership { owned_by_app });
}

/// Studio's own port override, else the OmniRoute default.
pub(crate) fn omniroute_port() -> u16 {
    std::env::var("FREE_AI_STUDIO_OMNIROUTE_PORT")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(OMNIROUTE_PORT)
}

/// Any HTTP response counts as reachable: /v1/models may answer 401 without
/// a key, and that still proves the gateway is listening.
pub(crate) async fn omniroute_reachable(port: u16) -> bool {
    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()
    {
        Ok(client) => client,
        Err(_) => return false,
    };
    client
        .get(format!("http://127.0.0.1:{port}/v1/models"))
        .send()
        .await
        .is_ok()
}

pub(crate) fn run_cmd(program: &str, args: &[&str]) -> Result<String, String> {
    let output = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|error| format!("Could not run {program}: {error}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if output.status.success() {
        Ok(stdout)
    } else if stderr.is_empty() {
        Err(format!("{program} {} failed", args.join(" ")))
    } else {
        Err(stderr)
    }
}

fn omniroute_container_running() -> bool {
    run_cmd("docker", &["ps", "-q", "--filter", "name=^omniroute$"])
        .map(|ids| !ids.is_empty())
        .unwrap_or(false)
}

/// Whether a container called OmniRoute exists at all, running or stopped. The
/// routers list reports `installed` from this, so a stopped gateway reads as
/// "stopped" instead of "not installed", and auto-start has something to start.
pub(crate) fn omniroute_container_exists() -> bool {
    run_cmd(
        "docker",
        &["ps", "-a", "-q", "--filter", "name=^omniroute$"],
    )
    .map(|ids| !ids.is_empty())
    .unwrap_or(false)
}

pub(crate) struct OmniStatus {
    pub port: u16,
    pub reachable: bool,
    pub running: bool,
    pub owned_by_app: bool,
    pub message: String,
}

impl OmniStatus {
    pub fn to_json(&self) -> Value {
        json!({
            "port": self.port,
            "reachable": self.reachable,
            "running": self.running,
            "owned_by_app": self.owned_by_app,
            "message": self.message,
        })
    }
}

pub(crate) async fn omniroute_status() -> OmniStatus {
    let port = omniroute_port();
    let reachable_now = omniroute_reachable(port).await;
    let running = omniroute_container_running();
    let owned = load_omniroute_ownership().owned_by_app;
    let message = if reachable_now {
        "OmniRoute is responding.".to_string()
    } else if running {
        "OmniRoute container is up but the API is not answering yet.".to_string()
    } else {
        "OmniRoute is stopped. Start it below, or run `omniroute` after `npm i -g omniroute`."
            .to_string()
    };
    OmniStatus {
        port,
        reachable: reachable_now,
        running,
        owned_by_app: owned,
        message,
    }
}

/// Start OmniRoute from a container that already exists. Studio deliberately does
/// not create containers here: that is an install, and installing is a reviewed
/// act in the Router panel where the pinned command is shown before it runs.
pub(crate) async fn omniroute_start() -> Result<OmniStatus, String> {
    if omniroute_reachable(omniroute_port()).await {
        // Already answering: never adopt a gateway the user started.
        if load_omniroute_ownership().owned_by_app {
            save_omniroute_ownership(false);
        }
        return Ok(omniroute_status().await);
    }
    if run_cmd("docker", &["--version"]).is_err() {
        return Err(
            "Docker was not found. Either install Docker, or install OmniRoute yourself with `npm i -g omniroute` and run `omniroute`."
                .into(),
        );
    }
    if !omniroute_container_exists() {
        return Err(
            "OmniRoute is not installed yet. Use Install in the Router panel: it shows the exact pinned command before anything runs."
                .into(),
        );
    }
    if omniroute_container_running() {
        return Ok(omniroute_status().await);
    }
    let started = run_cmd("docker", &["start", OMNIROUTE_CONTAINER]);
    match started {
        Ok(_) => {
            save_omniroute_ownership(true);
            Ok(omniroute_status().await)
        }
        Err(error) => Err(format!("Could not start OmniRoute: {error}")),
    }
}

/// Stop OmniRoute only when Studio started it; a hand-started gateway stays.
pub(crate) async fn omniroute_stop() -> Result<OmniStatus, String> {
    if !load_omniroute_ownership().owned_by_app {
        return Err(
            "OmniRoute was not started by Studio, so it was left running. Stop it yourself with `docker stop omniroute`."
                .into(),
        );
    }
    let stopped = run_cmd("docker", &["stop", OMNIROUTE_CONTAINER]);
    save_omniroute_ownership(false);
    match stopped {
        Ok(_) => Ok(omniroute_status().await),
        Err(error) => Err(format!("Could not stop OmniRoute: {error}")),
    }
}

/// Stop OmniRoute on clean exit when this run started it.
pub(crate) async fn omniroute_shutdown_cleanup() {
    if !load_omniroute_ownership().owned_by_app {
        return;
    }
    match tokio::task::spawn_blocking(|| run_cmd("docker", &["stop", OMNIROUTE_CONTAINER]))
        .await
        .unwrap_or_else(|error| Err(format!("OmniRoute task failed: {error}")))
    {
        Ok(_) => println!("Stopped the OmniRoute gateway this app started."),
        Err(error) => println!("Could not stop the OmniRoute gateway this app started: {error}"),
    }
    save_omniroute_ownership(false);
}

/// `free-ai-studio omniroute <start|stop|status>`
pub(crate) fn run_omniroute_cli(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let action = args.first().map(String::as_str).unwrap_or("status");
    let runtime = tokio::runtime::Runtime::new()?;
    match action {
        "start" => runtime.block_on(async {
            match omniroute_start().await {
                Ok(status) => {
                    println!("{}", status.to_json());
                    Ok(())
                }
                Err(error) => Err(error.into()),
            }
        }),
        "stop" => runtime.block_on(async {
            match omniroute_stop().await {
                Ok(status) => {
                    println!("{}", status.to_json());
                    Ok(())
                }
                Err(error) => Err(error.into()),
            }
        }),
        _ => runtime.block_on(async {
            println!("{}", omniroute_status().await.to_json());
            Ok(())
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "sarthi-router-{tag}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn desktop_port_comes_from_its_config_and_falls_back() {
        let dir = temp_dir("port");
        fs::write(dir.join("config.json"), br#"{"port":31415}"#).unwrap();
        assert_eq!(read_desktop_port(&dir), 31415);
        fs::write(dir.join("config.json"), br#"{"port":41234}"#).unwrap();
        assert_eq!(read_desktop_port(&dir), 41234);
        fs::write(dir.join("config.json"), b"{broken").unwrap();
        assert_eq!(read_desktop_port(&dir), FREELLMAPI_DESKTOP_PORT);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn desktop_key_is_read_from_the_app_database() {
        let dir = temp_dir("db");
        let db = dir.join("freeapi.db");
        {
            let conn = rusqlite::Connection::open(&db).unwrap();
            conn.execute_batch(
                "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);\n                 INSERT INTO settings (key, value) VALUES ('unified_api_key', 'desktop-test-key');",
            )
            .unwrap();
        }
        assert_eq!(
            read_unified_api_key(&db).as_deref(),
            Some("desktop-test-key")
        );
        assert!(read_unified_api_key(&dir.join("missing.db")).is_none());
        let _ = fs::remove_dir_all(&dir);
    }
}
