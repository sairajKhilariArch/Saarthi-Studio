//! Phase 18: DevOps, delivery and cloud engineering.
//!
//! This module is a *composition layer*, not a second orchestrator. It adds the
//! pieces the existing systems do not have — a pipeline definition with stages,
//! a run history with per-stage logs, artifact checksums, environments,
//! deployments, health history, incidents and audit — and it executes them with
//! the systems that already exist:
//!
//! * pipeline commands run through the `command` permission, the same gate the
//!   engineering checks and the terminal use;
//! * a `quality` stage reads the Phase 17 assessment instead of running a
//!   second scanner;
//! * an `agent` stage starts a real mission through `multi_agent`, so DevOps
//!   agents are the existing roles and the existing approval gates;
//! * deployments, release checks and rollbacks read git and the repository's own
//!   CI scripts; the GitHub Actions workflows in `.github/workflows` are listed
//!   and, when the `gh` CLI is installed, their recent runs are read — they are
//!   never duplicated.
//!
//! Rules this file keeps:
//! * every command, build, deploy, infrastructure plan and rollback needs
//!   `approve: true` in its request, and an explicit deny rule in the permission
//!   system still wins;
//! * secrets are references to the OS keychain, never values on disk or in logs;
//! * a cloud provider is only reported as available when a tool or credential is
//!   actually present; otherwise it is listed as `unavailable` with the reason;
//! * a deployment is only reported `healthy` after a real health request or a
//!   checksum verification succeeded;
//! * a failure is never retried by this module; retry starts a new run.

use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path as FsPath, PathBuf},
    process::Stdio,
    sync::{Mutex, OnceLock},
    time::Duration,
};

use crate::AppState;

const LOG_CAP: usize = 20_000;
const STAGE_TIMEOUT_SECONDS: u64 = 600;
const MAX_STAGES: usize = 40;
const ARTIFACT_MAX_BYTES: u64 = 200 * 1024 * 1024;
const ARTIFACT_MAX_FILES: usize = 2_000;
const HEALTH_TIMEOUT_SECONDS: u64 = 10;
const OUTPUT_CAP: usize = 8_000;
const STAGE_KINDS: [&str; 8] = [
    "command", "quality", "artifact", "deploy", "health", "agent", "release", "verify",
];

fn now() -> f64 {
    crate::now_seconds()
}

fn db(state: &AppState) -> Result<Connection, String> {
    crate::open_db(&state.database_path).map_err(|error| format!("Database error: {error}"))
}

pub(crate) fn initialize(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS devops_pipelines(
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            definition TEXT NOT NULL,
            created_at REAL NOT NULL,
            updated_at REAL NOT NULL
        );
        CREATE TABLE IF NOT EXISTS devops_runs(
            id TEXT PRIMARY KEY,
            pipeline TEXT NOT NULL,
            name TEXT NOT NULL DEFAULT '',
            definition TEXT NOT NULL DEFAULT '',
            environment TEXT NOT NULL DEFAULT '',
            trigger TEXT NOT NULL DEFAULT 'manual',
            status TEXT NOT NULL,
            git_commit TEXT NOT NULL DEFAULT '',
            branch TEXT NOT NULL DEFAULT '',
            approved INTEGER NOT NULL DEFAULT 0,
            retry_of TEXT NOT NULL DEFAULT '',
            summary TEXT NOT NULL DEFAULT '',
            started_at REAL NOT NULL,
            finished_at REAL
        );
        CREATE INDEX IF NOT EXISTS devops_runs_pipeline ON devops_runs(pipeline, started_at);
        CREATE TABLE IF NOT EXISTS devops_stages(
            run_id TEXT NOT NULL,
            stage TEXT NOT NULL,
            name TEXT NOT NULL,
            kind TEXT NOT NULL,
            command TEXT NOT NULL DEFAULT '',
            status TEXT NOT NULL,
            exit_code INTEGER,
            log TEXT NOT NULL DEFAULT '',
            attempt INTEGER NOT NULL DEFAULT 1,
            started_at REAL,
            finished_at REAL,
            PRIMARY KEY (run_id, stage)
        );
        CREATE TABLE IF NOT EXISTS devops_artifacts(
            id TEXT PRIMARY KEY,
            run_id TEXT NOT NULL,
            stage TEXT NOT NULL,
            name TEXT NOT NULL,
            kind TEXT NOT NULL,
            path TEXT NOT NULL,
            bytes INTEGER NOT NULL,
            files INTEGER NOT NULL DEFAULT 1,
            sha256 TEXT NOT NULL,
            created_at REAL NOT NULL
        );
        CREATE TABLE IF NOT EXISTS devops_environments(
            name TEXT PRIMARY KEY,
            kind TEXT NOT NULL,
            config TEXT NOT NULL,
            updated_at REAL NOT NULL
        );
        CREATE TABLE IF NOT EXISTS devops_deployments(
            id TEXT PRIMARY KEY,
            run_id TEXT NOT NULL DEFAULT '',
            environment TEXT NOT NULL,
            strategy TEXT NOT NULL,
            target TEXT NOT NULL DEFAULT '',
            status TEXT NOT NULL,
            previous TEXT NOT NULL DEFAULT '',
            detail TEXT NOT NULL DEFAULT '',
            approved INTEGER NOT NULL DEFAULT 0,
            kind TEXT NOT NULL DEFAULT 'deploy',
            started_at REAL NOT NULL,
            finished_at REAL
        );
        CREATE TABLE IF NOT EXISTS devops_health(
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            deployment TEXT NOT NULL DEFAULT '',
            environment TEXT NOT NULL DEFAULT '',
            target TEXT NOT NULL DEFAULT '',
            status TEXT NOT NULL,
            http_status INTEGER,
            latency_ms REAL,
            detail TEXT NOT NULL DEFAULT '',
            checked_at REAL NOT NULL
        );
        CREATE TABLE IF NOT EXISTS devops_incidents(
            id TEXT PRIMARY KEY,
            environment TEXT NOT NULL DEFAULT '',
            target TEXT NOT NULL DEFAULT '',
            severity TEXT NOT NULL,
            status TEXT NOT NULL,
            title TEXT NOT NULL,
            evidence TEXT NOT NULL DEFAULT '',
            analysis TEXT NOT NULL DEFAULT '',
            actions TEXT NOT NULL DEFAULT '',
            created_at REAL NOT NULL,
            resolved_at REAL
        );
        CREATE TABLE IF NOT EXISTS devops_schedules(
            pipeline TEXT PRIMARY KEY,
            every_minutes INTEGER NOT NULL,
            environment TEXT NOT NULL DEFAULT '',
            enabled INTEGER NOT NULL DEFAULT 0,
            approved INTEGER NOT NULL DEFAULT 0,
            next_at REAL NOT NULL,
            last_run REAL
        );
        CREATE TABLE IF NOT EXISTS devops_audit(
            seq INTEGER PRIMARY KEY AUTOINCREMENT,
            action TEXT NOT NULL,
            detail TEXT NOT NULL DEFAULT '',
            approved INTEGER NOT NULL DEFAULT 0,
            created_at REAL NOT NULL
        );",
    )
}

fn audit(conn: &Connection, action: &str, detail: &str, approved: bool) {
    let _ = conn.execute(
        "INSERT INTO devops_audit(action, detail, approved, created_at) VALUES(?1,?2,?3,?4)",
        params![action, detail, i64::from(approved), now()],
    );
}

fn bad(message: impl Into<String>) -> Response {
    crate::json_error(StatusCode::BAD_REQUEST, message.into())
}

// ---------------------------------------------------------------- pipeline

#[derive(Clone, Debug)]
struct Stage {
    id: String,
    name: String,
    kind: String,
    command: String,
    paths: Vec<String>,
    needs: Vec<String>,
    environment: String,
    when: String,
    timeout: u64,
    optional: bool,
    requires_file: String,
}

/// Parse and validate a pipeline definition. Everything is checked before a run
/// row exists: an unknown kind, a duplicate id, a missing dependency or a cycle
/// is refused with the stage named, and a deploy/artifact stage without its
/// required field is refused instead of failing halfway through a run.
fn parse_definition(value: &Value) -> Result<Vec<Stage>, String> {
    let stages = value
        .get("stages")
        .and_then(Value::as_array)
        .ok_or("A pipeline needs a \"stages\" array.")?;
    if stages.is_empty() {
        return Err("A pipeline needs at least one stage.".to_string());
    }
    if stages.len() > MAX_STAGES {
        return Err(format!(
            "A pipeline is limited to {MAX_STAGES} stages; this one has {}.",
            stages.len()
        ));
    }
    let mut out: Vec<Stage> = Vec::new();
    for (index, entry) in stages.iter().enumerate() {
        let id = entry
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string)
            .ok_or_else(|| format!("Stage {} has no id.", index + 1))?;
        if out.iter().any(|stage| stage.id == id) {
            return Err(format!("The stage id \"{id}\" is used twice."));
        }
        let kind = entry
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("command")
            .to_string();
        if !STAGE_KINDS.contains(&kind.as_str()) {
            return Err(format!(
                "Stage \"{id}\" has the unknown kind \"{kind}\". Use one of: {}.",
                STAGE_KINDS.join(", ")
            ));
        }
        let command = entry
            .get("command")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if kind == "command" && command.is_empty() {
            return Err(format!(
                "Stage \"{id}\" is a command stage without a command."
            ));
        }
        let paths: Vec<String> = entry
            .get("paths")
            .and_then(Value::as_array)
            .map(|rows| {
                rows.iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|path| !path.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        if kind == "artifact" && paths.is_empty() {
            return Err(format!(
                "Stage \"{id}\" is an artifact stage without any \"paths\" to copy."
            ));
        }
        let needs: Vec<String> = entry
            .get("needs")
            .and_then(Value::as_array)
            .map(|rows| {
                rows.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let when = entry
            .get("when")
            .and_then(Value::as_str)
            .unwrap_or("success")
            .to_string();
        if !matches!(when.as_str(), "success" | "failure" | "always") {
            return Err(format!(
                "Stage \"{id}\" has when=\"{when}\"; use success, failure or always."
            ));
        }
        out.push(Stage {
            name: entry
                .get("name")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| id.clone()),
            id,
            kind,
            command,
            paths,
            needs,
            environment: entry
                .get("environment")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            when,
            timeout: entry
                .get("timeout")
                .and_then(Value::as_u64)
                .unwrap_or(STAGE_TIMEOUT_SECONDS)
                .clamp(5, 3_600),
            optional: entry
                .get("optional")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            requires_file: entry
                .get("requiresFile")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
        });
    }
    for stage in &out {
        for need in &stage.needs {
            if need == &stage.id {
                return Err(format!("Stage \"{}\" depends on itself.", stage.id));
            }
            if !out.iter().any(|other| &other.id == need) {
                return Err(format!(
                    "Stage \"{}\" needs \"{need}\", which is not in this pipeline.",
                    stage.id
                ));
            }
        }
    }
    levels(&out)?;
    Ok(out)
}

/// Topological levels: every stage in a level can run in parallel because all
/// its dependencies are in earlier levels. The cycle check happens here, which
/// is why parsing a definition cannot produce an unrunnable pipeline.
fn levels(stages: &[Stage]) -> Result<Vec<Vec<String>>, String> {
    let mut remaining: Vec<&Stage> = stages.iter().collect();
    let mut done: HashSet<String> = HashSet::new();
    let mut out: Vec<Vec<String>> = Vec::new();
    while !remaining.is_empty() {
        let ready: Vec<&Stage> = remaining
            .iter()
            .copied()
            .filter(|stage| stage.needs.iter().all(|need| done.contains(need)))
            .collect();
        if ready.is_empty() {
            let stuck: Vec<&str> = remaining.iter().map(|stage| stage.id.as_str()).collect();
            return Err(format!(
                "The pipeline has a dependency cycle or an unreachable stage: {}.",
                stuck.join(", ")
            ));
        }
        out.push(ready.iter().map(|stage| stage.id.clone()).collect());
        for stage in &ready {
            done.insert(stage.id.clone());
        }
        remaining.retain(|stage| !done.contains(&stage.id));
    }
    Ok(out)
}

fn templates() -> Value {
    json!([
        {
            "id": "verify",
            "name": "Verify",
            "detail": "Format, compile, test and measure quality. Stages whose toolchain file is absent are skipped, not failed.",
            "definition": {
                "stages": [
                    { "id": "format", "kind": "command", "command": "cargo fmt --check", "requiresFile": "app/Cargo.toml" },
                    { "id": "compile", "kind": "command", "command": "cargo check --quiet", "needs": ["format"], "requiresFile": "app/Cargo.toml" },
                    { "id": "tests", "kind": "command", "command": "cargo test --quiet", "needs": ["format"], "requiresFile": "app/Cargo.toml" },
                    { "id": "quality", "kind": "quality", "needs": ["compile", "tests"] }
                ]
            }
        },
        {
            "id": "node-verify",
            "name": "Node verify",
            "detail": "Install from the lockfile and run the package's own test script.",
            "definition": {
                "stages": [
                    { "id": "install", "kind": "command", "command": "npm ci --ignore-scripts", "requiresFile": "package-lock.json", "timeout": 600 },
                    { "id": "tests", "kind": "command", "command": "npm test --silent", "needs": ["install"], "requiresFile": "package.json", "timeout": 600 },
                    { "id": "quality", "kind": "quality", "needs": ["tests"] }
                ]
            }
        },
        {
            "id": "release",
            "name": "Release",
            "detail": "Run the repository's own release gates, verify the version contract, attach the changelog and prepare (never publish) a release.",
            "definition": {
                "stages": [
                    { "id": "version", "kind": "command", "command": "bash scripts/ci/test-version.sh", "requiresFile": "scripts/ci/test-version.sh" },
                    { "id": "gates", "kind": "command", "command": "bash scripts/ci/test-release.sh", "needs": ["version"], "requiresFile": "scripts/ci/test-release.sh", "timeout": 900 },
                    { "id": "quality", "kind": "quality", "needs": ["version"] },
                    { "id": "changelog", "kind": "artifact", "name": "changelog", "paths": ["CHANGELOG.md"], "needs": ["gates"] },
                    { "id": "prepare", "kind": "release", "needs": ["changelog", "quality"] }
                ]
            }
        },
        {
            "id": "deploy-local",
            "name": "Deploy locally",
            "detail": "Verify, copy the build output as a checked artifact, deploy it to a local environment directory and verify the files afterwards.",
            "definition": {
                "stages": [
                    { "id": "verify", "kind": "health", "needs": [] },
                    { "id": "build", "kind": "command", "command": "cargo build --quiet", "needs": ["verify"], "requiresFile": "app/Cargo.toml", "timeout": 900 },
                    { "id": "artifact", "kind": "artifact", "name": "binary", "paths": ["app/target/debug"], "needs": ["build"] },
                    { "id": "deploy", "kind": "deploy", "needs": ["artifact"] }
                ]
            }
        }
    ])
}

fn definition_of(name: &str) -> Option<Value> {
    if name.is_empty() {
        return None;
    }
    let all = templates();
    all.as_array()?
        .iter()
        .find(|entry| entry["id"] == json!(name))
        .map(|entry| entry["definition"].clone())
}

// ---------------------------------------------------------------- run state

#[derive(Clone, Debug)]
struct StageOutcome {
    stage: String,
    status: String,
    exit_code: Option<i64>,
    log: String,
    summary: String,
}

type ActiveRuns = Mutex<HashMap<String, tokio::task::AbortHandle>>;

fn active_runs() -> &'static ActiveRuns {
    static ACTIVE: OnceLock<ActiveRuns> = OnceLock::new();
    ACTIVE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn shell_command(root: &FsPath, command: &str, timeout: u64) -> tokio::process::Command {
    let mut process = if cfg!(windows) {
        let mut process = tokio::process::Command::new("cmd");
        process.args(["/C", command]);
        process
    } else {
        let mut process = tokio::process::Command::new("sh");
        process.args(["-c", command]);
        process
    };
    process
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let _ = timeout;
    process
}

fn cap_log(text: &str) -> String {
    text.chars().take(LOG_CAP).collect()
}

fn sha256_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

fn sha256_file(path: &FsPath) -> Result<String, String> {
    let bytes = fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(sha256_bytes(&bytes))
}

/// Collect the files under one artifact path, bounded so a huge folder cannot
/// fill the data directory. A directory artifact's checksum covers every file's
/// relative path and digest, sorted, so it identifies the tree and not the
/// order the walk happened to use.
struct Collected {
    files: Vec<(String, PathBuf)>,
    bytes: u64,
}

fn collect_artifact(root: &FsPath, relative: &str) -> Result<Collected, String> {
    let base = root.join(relative);
    if !base.exists() {
        return Err(format!(
            "\"{relative}\" does not exist, so there is no artifact to copy."
        ));
    }
    let mut out = Collected {
        files: Vec::new(),
        bytes: 0,
    };
    if base.is_file() {
        let bytes = fs::metadata(&base)
            .map_err(|error| error.to_string())?
            .len();
        out.bytes = bytes;
        out.files.push((relative.to_string(), base));
        return Ok(out);
    }
    let mut stack = vec![(base.clone(), relative.to_string())];
    while let Some((dir, prefix)) = stack.pop() {
        let read = fs::read_dir(&dir).map_err(|error| format!("{}: {error}", dir.display()))?;
        let mut items: Vec<fs::DirEntry> = read.flatten().collect();
        items.sort_by_key(|item| item.file_name());
        for item in items {
            let name = item.file_name().to_string_lossy().to_string();
            let relative_path = format!("{prefix}/{name}");
            let file_type = item.file_type().map_err(|error| error.to_string())?;
            if file_type.is_symlink() {
                continue;
            }
            if file_type.is_dir() {
                stack.push((item.path(), relative_path));
                continue;
            }
            if !file_type.is_file() {
                continue;
            }
            if out.files.len() >= ARTIFACT_MAX_FILES {
                return Err(format!(
                    "The artifact has more than {ARTIFACT_MAX_FILES} files; narrow its path."
                ));
            }
            let bytes = item.metadata().map_err(|error| error.to_string())?.len();
            out.bytes += bytes;
            if out.bytes > ARTIFACT_MAX_BYTES {
                return Err("The artifact is larger than the 200 MiB limit.".to_string());
            }
            out.files.push((relative_path, item.path()));
        }
    }
    Ok(out)
}

fn tree_digest(files: &[(String, PathBuf)]) -> Result<String, String> {
    let mut rows: Vec<String> = Vec::new();
    for (relative, absolute) in files {
        rows.push(format!("{relative}:{}", sha256_file(absolute)?));
    }
    rows.sort();
    Ok(sha256_bytes(rows.join("\n").as_bytes()))
}

fn artifact_dir(state: &AppState, run: &str) -> PathBuf {
    state
        .database_path
        .parent()
        .map(|dir| dir.join("devops").join("artifacts").join(run))
        .unwrap_or_else(|| PathBuf::from("devops").join("artifacts").join(run))
}

fn sanitize(name: &str) -> String {
    name.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                ch
            } else {
                '-'
            }
        })
        .collect()
}

fn copy_tree(files: &[(String, PathBuf)], destination: &FsPath) -> Result<(), String> {
    for (relative, absolute) in files {
        let target = destination.join(relative);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        fs::copy(absolute, &target).map_err(|error| format!("{}: {error}", target.display()))?;
    }
    Ok(())
}

async fn run_command_stage(
    root: &FsPath,
    command: &str,
    timeout: u64,
) -> (Option<i64>, String, String) {
    let mut process = shell_command(root, command, timeout);
    let started = std::time::Instant::now();
    let outcome = tokio::time::timeout(
        Duration::from_secs(timeout.clamp(5, 3_600)),
        process.output(),
    )
    .await;
    match outcome {
        Ok(Ok(output)) => {
            let stdout = String::from_utf8_lossy(&output.stdout).to_string();
            let stderr = String::from_utf8_lossy(&output.stderr).to_string();
            let log = cap_log(&format!("{stdout}\n{stderr}"));
            let code = output.status.code().map(i64::from);
            let summary = format!(
                "`{command}` exited {} after {} ms.",
                code.map(|value| value.to_string())
                    .unwrap_or_else(|| "without a code".to_string()),
                started.elapsed().as_millis()
            );
            (code, log, summary)
        }
        Ok(Err(error)) => (
            None,
            String::new(),
            format!("`{command}` could not start: {error}. Install the tool or run it yourself."),
        ),
        Err(_) => (
            None,
            String::new(),
            format!("`{command}` timed out after {timeout}s."),
        ),
    }
}

/// Execute one stage and return its outcome. Filesystem effects (artifacts,
/// deployments) happen here; database writes happen in `execute` so two parallel
/// stages never contend for the same SQLite writer.
async fn run_stage(state: &AppState, stage: &Stage, run: &str, root: &FsPath) -> StageOutcome {
    let summary: String;
    let mut log = String::new();
    let mut exit_code: Option<i64> = None;
    let mut failed = false;

    if !stage.requires_file.is_empty() && !root.join(&stage.requires_file).exists() {
        return StageOutcome {
            stage: stage.id.clone(),
            status: "skipped".to_string(),
            exit_code: None,
            log: format!(
                "Skipped: {} is absent, so this stage does not apply to the project.",
                stage.requires_file
            ),
            summary: format!("skipped (no {})", stage.requires_file),
        };
    }

    match stage.kind.as_str() {
        "command" | "verify" => {
            let (code, output, note) = run_command_stage(root, &stage.command, stage.timeout).await;
            exit_code = code;
            log = output;
            summary = note;
            failed = code != Some(0);
        }
        "quality" => match crate::quality::status_of(state) {
            Some((status, score, confirmed)) => {
                summary = format!(
                    "Quality gate {status} with a weighted health index of {score} and {confirmed} confirmed findings."
                );
                failed = status != "healthy" && status != "degraded";
            }
            None => {
                failed = true;
                summary = "The quality assessment could not run; no status is reported instead."
                    .to_string();
            }
        },
        "artifact" => match collect_artifact(root, &stage.paths[0]) {
            Ok(collected) => {
                let name = if stage.name.is_empty() {
                    stage.id.clone()
                } else {
                    stage.name.clone()
                };
                let destination = artifact_dir(state, run).join(sanitize(&name));
                let _ = fs::remove_dir_all(&destination);
                let single = collected.files.len() == 1 && stage.paths.len() == 1;
                let single_target = collected.files.first().map(|(relative, _)| {
                    destination.join(
                        FsPath::new(relative)
                            .file_name()
                            .map(|value| value.to_string_lossy().to_string())
                            .unwrap_or_else(|| sanitize(&name)),
                    )
                });
                let copied = if single {
                    let (_, absolute) = &collected.files[0];
                    let target = single_target.clone().unwrap_or_else(|| destination.clone());
                    if let Some(parent) = target.parent() {
                        fs::create_dir_all(parent).ok();
                    }
                    fs::copy(absolute, &target)
                        .map(|_| ())
                        .map_err(|error| error.to_string())
                } else {
                    match fs::create_dir_all(&destination) {
                        Ok(()) => copy_tree(&collected.files, &destination),
                        Err(error) => Err(error.to_string()),
                    }
                };
                match copied {
                    Ok(()) => {
                        let digest = if collected.files.len() == 1 {
                            sha256_file(&collected.files[0].1)
                        } else {
                            tree_digest(&collected.files)
                        };
                        match digest {
                            Ok(digest) => {
                                let conn = match db(state) {
                                    Ok(conn) => conn,
                                    Err(error) => {
                                        return StageOutcome {
                                            stage: stage.id.clone(),
                                            status: "failed".to_string(),
                                            exit_code: None,
                                            log: String::new(),
                                            summary: error,
                                        }
                                    }
                                };
                                let id = format!("artifact-{}", uuid::Uuid::new_v4().simple());
                                let kind = if single { "file" } else { "directory" };
                                let stored_path = if single {
                                    single_target.clone().unwrap_or_else(|| destination.clone())
                                } else {
                                    destination.clone()
                                };
                                let _ = conn.execute(
                                    "INSERT INTO devops_artifacts(id, run_id, stage, name, kind, path, bytes, files, sha256, created_at) \
                                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
                                    params![
                                        id,
                                        run,
                                        stage.id,
                                        name,
                                        kind,
                                        stored_path.to_string_lossy(),
                                        collected.bytes as i64,
                                        collected.files.len() as i64,
                                        digest,
                                        now()
                                    ],
                                );
                                summary = format!(
                                    "Copied {} file(s), {} bytes, sha256 {digest}.",
                                    collected.files.len(),
                                    collected.bytes
                                );
                                log = summary.clone();
                            }
                            Err(error) => {
                                failed = true;
                                summary = error;
                            }
                        }
                    }
                    Err(error) => {
                        failed = true;
                        summary = format!("The artifact could not be copied: {error}");
                    }
                }
            }
            Err(error) => {
                failed = true;
                summary = error;
            }
        },
        "deploy" => {
            let environment = if stage.environment.is_empty() {
                run_environment(state, run).unwrap_or_default()
            } else {
                stage.environment.clone()
            };
            match deploy_run(state, run, &environment, true, "pipeline").await {
                Ok(value) => {
                    summary = value["summary"].as_str().unwrap_or("Deployed.").to_string();
                    log = value.to_string();
                    failed = value["status"] != json!("succeeded");
                }
                Err(error) => {
                    failed = true;
                    summary = error;
                }
            }
        }
        "health" => {
            let target = env_config(state, &run_environment(state, run).unwrap_or_default())
                .ok()
                .and_then(|config| {
                    config
                        .get("healthUrl")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                });
            match target {
                Some(url) => match http_health(state, &url).await {
                    Ok((status, latency, detail)) => {
                        summary = format!("Health check {status} in {latency:.0} ms: {detail}");
                        log = summary.clone();
                        failed = status != "healthy";
                    }
                    Err(error) => {
                        failed = true;
                        summary = error;
                    }
                },
                None => {
                    summary =
                        "No health URL is configured for this environment; nothing was probed."
                            .to_string();
                }
            }
        }
        "release" => match release_prepare(state) {
            Ok(value) => {
                summary = value["summary"]
                    .as_str()
                    .unwrap_or("Release prepared.")
                    .to_string();
                log = value.to_string();
                failed = value["ready"] != json!(true);
            }
            Err(error) => {
                failed = true;
                summary = error;
            }
        },
        "agent" => {
            let goal = if stage.command.is_empty() {
                format!("{}: inspect the deployment state and report.", stage.name)
            } else {
                stage.command.clone()
            };
            let input = json!({
                "goal": goal,
                "template": "custom",
                "tasks": [{ "id": stage.id, "role": "monitoring", "title": stage.name }],
                "parallel": 1,
                "maxRetries": 0,
                "allowWrites": false,
                "allowCommands": false,
                "autoApprove": false,
            });
            match crate::multi_agent::create_mission_with(state, input).await {
                Ok(mission) => {
                    summary = format!(
                        "Started mission {mission} for {}. Its tasks and approvals live in the mission log.",
                        stage.name
                    );
                    log = summary.clone();
                }
                Err((_, error)) => {
                    failed = true;
                    summary = error;
                }
            }
        }
        other => {
            failed = true;
            summary = format!("Unknown stage kind \"{other}\".");
        }
    }

    StageOutcome {
        stage: stage.id.clone(),
        status: if failed { "failed" } else { "passed" }.to_string(),
        exit_code,
        log,
        summary,
    }
}

fn run_environment(state: &AppState, run: &str) -> Option<String> {
    db(state)
        .ok()?
        .query_row(
            "SELECT environment FROM devops_runs WHERE id=?1",
            [run],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .ok()
        .flatten()
}

/// Run a prepared pipeline. Dependency levels run in parallel; a stage whose
/// dependencies failed is skipped unless it asks for `when: failure` or
/// `always`. The run row is the single source of truth for progress.
pub(crate) async fn execute(state: AppState, run: String) {
    let (definition, root) = match db(&state) {
        Ok(conn) => {
            let definition: Option<String> = conn
                .query_row(
                    "SELECT definition FROM devops_runs WHERE id=?1",
                    [&run],
                    |row| row.get(0),
                )
                .optional()
                .ok()
                .flatten();
            (definition.unwrap_or_default(), state.workspace.root().ok())
        }
        Err(_) => return,
    };
    let Some(root) = root else {
        finish_run(
            &state,
            &run,
            "failed",
            "The workspace was closed during the run.",
        );
        return;
    };
    let Ok(stages) =
        parse_definition(&serde_json::from_str::<Value>(&definition).unwrap_or_default())
    else {
        finish_run(
            &state,
            &run,
            "failed",
            "The stored pipeline definition is invalid.",
        );
        return;
    };
    let Ok(plan) = levels(&stages) else {
        finish_run(
            &state,
            &run,
            "failed",
            "The stored pipeline has a dependency cycle.",
        );
        return;
    };
    let by_id: HashMap<&str, &Stage> = stages
        .iter()
        .map(|stage| (stage.id.as_str(), stage))
        .collect();
    let mut passed: HashSet<String> = HashSet::new();
    let mut failed: HashSet<String> = HashSet::new();
    let mut skipped: HashSet<String> = HashSet::new();
    let mut cancelled = false;

    for level in plan {
        if run_cancelled(&state, &run) {
            cancelled = true;
            break;
        }
        let mut handles = Vec::new();
        for stage_id in &level {
            let Some(stage) = by_id.get(stage_id.as_str()).copied() else {
                continue;
            };
            let deps_failed = stage.needs.iter().any(|need| failed.contains(need));
            let deps_skipped = stage.needs.iter().any(|need| skipped.contains(need));
            let should_skip = match stage.when.as_str() {
                "always" => false,
                "failure" => !deps_failed,
                _ => deps_failed || deps_skipped,
            };
            mark_stage(
                &state,
                &run,
                stage,
                if should_skip { "skipped" } else { "running" },
            );
            if should_skip {
                skipped.insert(stage.id.clone());
                continue;
            }
            let state_for_stage = state.clone();
            let run_for_stage = run.clone();
            let stage_for_task = stage.clone();
            let root_for_task = root.clone();
            handles.push(tokio::spawn(async move {
                run_stage(
                    &state_for_stage,
                    &stage_for_task,
                    &run_for_stage,
                    &root_for_task,
                )
                .await
            }));
        }
        for handle in handles {
            let outcome = match handle.await {
                Ok(outcome) => outcome,
                Err(error) => StageOutcome {
                    stage: "unknown".to_string(),
                    status: "failed".to_string(),
                    exit_code: None,
                    log: String::new(),
                    summary: format!("The stage task failed: {error}"),
                },
            };
            if outcome.stage == "unknown" {
                continue;
            }
            let optional = by_id
                .get(outcome.stage.as_str())
                .map(|stage| stage.optional)
                .unwrap_or(false);
            let status = if outcome.status == "failed" && optional {
                "failed (optional)"
            } else {
                outcome.status.as_str()
            };
            write_stage_result(&state, &run, &outcome, status);
            if outcome.status == "failed" && !optional {
                failed.insert(outcome.stage.clone());
            } else {
                passed.insert(outcome.stage.clone());
            }
        }
        if run_cancelled(&state, &run) {
            cancelled = true;
            break;
        }
    }

    let summary = if cancelled {
        "Run cancelled.".to_string()
    } else if !failed.is_empty() {
        format!(
            "{} stage(s) failed: {}.",
            failed.len(),
            failed.iter().cloned().collect::<Vec<_>>().join(", ")
        )
    } else {
        format!(
            "{} stage(s) passed{}.",
            passed.len(),
            if skipped.is_empty() {
                String::new()
            } else {
                format!(", {} skipped", skipped.len())
            }
        )
    };
    let status = if cancelled {
        "cancelled"
    } else if failed.is_empty() {
        "succeeded"
    } else {
        "failed"
    };
    finish_run(&state, &run, status, &summary);
    if failed.is_empty() && !cancelled {
        if let Ok(conn) = db(&state) {
            audit(&conn, "run-finished", &format!("{run}: {summary}"), true);
        }
    }
}

fn run_cancelled(state: &AppState, run: &str) -> bool {
    db(state)
        .ok()
        .and_then(|conn| {
            conn.query_row("SELECT status FROM devops_runs WHERE id=?1", [run], |row| {
                row.get::<_, String>(0)
            })
            .optional()
            .ok()
            .flatten()
        })
        .as_deref()
        == Some("cancelled")
}

fn mark_stage(state: &AppState, run: &str, stage: &Stage, status: &str) {
    if let Ok(conn) = db(state) {
        let _ = conn.execute(
            "UPDATE devops_stages SET status=?3, started_at=?4 WHERE run_id=?1 AND stage=?2",
            params![run, stage.id, status, now()],
        );
    }
}

fn write_stage_result(state: &AppState, run: &str, outcome: &StageOutcome, status: &str) {
    if let Ok(conn) = db(state) {
        let log = if outcome.log.is_empty() {
            outcome.summary.clone()
        } else {
            outcome.log.clone()
        };
        let _ = conn.execute(
            "UPDATE devops_stages SET status=?3, exit_code=?4, log=?5, finished_at=?6 WHERE run_id=?1 AND stage=?2",
            params![run, outcome.stage, status, outcome.exit_code, log, now()],
        );
        let _ = conn.execute(
            "UPDATE devops_stages SET name=name WHERE run_id=?1 AND stage=?2",
            params![run, outcome.stage],
        );
    }
}

fn finish_run(state: &AppState, run: &str, status: &str, summary: &str) {
    if let Ok(conn) = db(state) {
        let _ = conn.execute(
            "UPDATE devops_runs SET status=?2, summary=?3, finished_at=?4 WHERE id=?1",
            params![run, status, summary, now()],
        );
        // A run that ends without finishing its stages leaves nothing running.
        let _ = conn.execute(
            "UPDATE devops_stages SET status='cancelled', finished_at=?2 WHERE run_id=?1 AND status IN ('queued','running')",
            params![run, now()],
        );
    }
    if let Ok(mut active) = active_runs().lock() {
        active.remove(run);
    }
}

fn start_run_row(
    state: &AppState,
    pipeline: &str,
    definition: &Value,
    environment: &str,
    trigger: &str,
    approved: bool,
    retry_of: &str,
) -> Result<(String, String), String> {
    let stages = parse_definition(definition)?;
    let conn = db(state)?;
    let id = format!("run-{}", uuid::Uuid::new_v4().simple());
    let root = state.workspace.root().map_err(|_| {
        "Open a workspace folder first; a pipeline runs against its files.".to_string()
    })?;
    let (branch, commit, _) = crate::git::head_info(&root);
    let name = definition
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or(pipeline)
        .to_string();
    conn.execute(
        "INSERT INTO devops_runs(id, pipeline, name, definition, environment, trigger, status, git_commit, branch, approved, retry_of, summary, started_at) \
         VALUES(?1,?2,?3,?4,?5,?6,'running',?7,?8,?9,?10,'',?11)",
        params![
            id,
            pipeline,
            name,
            definition.to_string(),
            environment,
            trigger,
            commit,
            branch,
            i64::from(approved),
            retry_of,
            now()
        ],
    )
    .map_err(|error| error.to_string())?;
    for stage in &stages {
        conn.execute(
            "INSERT INTO devops_stages(run_id, stage, name, kind, command, status) VALUES(?1,?2,?3,?4,?5,'queued')",
            params![id, stage.id, stage.name, stage.kind, stage.command],
        )
        .map_err(|error| error.to_string())?;
    }
    audit(
        &conn,
        "run-started",
        &format!("{pipeline} in {environment} ({trigger})"),
        approved,
    );
    Ok((id, name))
}

fn spawn_run(state: &AppState, run: &str) -> Result<(), String> {
    let state_for_task = state.clone();
    let run_for_task = run.to_string();
    let handle = tokio::spawn(async move {
        execute(state_for_task, run_for_task).await;
    });
    if let Ok(mut active) = active_runs().lock() {
        active.insert(run.to_string(), handle.abort_handle());
    }
    Ok(())
}

// ---------------------------------------------------------------- environments

fn default_environments() -> Value {
    json!([
        {
            "name": "development",
            "kind": "local",
            "config": { "targetDir": "", "healthUrl": "", "variables": [] },
            "detail": "A local directory deployment. Set targetDir to use it."
        },
        {
            "name": "staging",
            "kind": "local",
            "config": { "targetDir": "", "healthUrl": "", "variables": [] },
            "detail": "Optional second local directory."
        },
        {
            "name": "production",
            "kind": "local",
            "config": { "targetDir": "", "healthUrl": "", "variables": [] },
            "detail": "Production is never deployed without an explicit approval; cloud and remote targets are not configured."
        }
    ])
}

fn env_config(state: &AppState, name: &str) -> Result<Value, String> {
    if name.trim().is_empty() {
        return Err("Name an environment.".to_string());
    }
    let conn = db(state)?;
    let stored: Option<String> = conn
        .query_row(
            "SELECT config FROM devops_environments WHERE name=?1",
            [name],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten();
    match stored {
        Some(text) => serde_json::from_str(&text).map_err(|error| error.to_string()),
        None => default_environments()
            .as_array()
            .and_then(|rows| rows.iter().find(|row| row["name"] == json!(name)))
            .map(|row| {
                let mut config = row["config"].clone();
                config["kind"] = row["kind"].clone();
                config
            })
            .ok_or_else(|| format!("No such environment \"{name}\".")),
    }
}

/// Validate an environment before it can be used. Secret values are refused
/// outright: a variable carries a `secretRef` naming a keychain entry, and the
/// value is read only at use time. A target must be an absolute path inside the
/// workspace or the Studio data directory, so a typo cannot write to `/usr`.
fn validate_environment(state: &AppState, name: &str, value: &Value) -> (Vec<String>, Vec<String>) {
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    if !matches!(name, "development" | "staging" | "production") {
        warnings.push(format!(
            "\"{name}\" is a custom environment; the built-in names are development, staging and production."
        ));
    }
    let kind = value.get("kind").and_then(Value::as_str).unwrap_or("local");
    if !matches!(kind, "local" | "container") {
        errors.push(format!(
            "\"{kind}\" is not a deployable kind here. This build supports local and container targets; remote and cloud targets are not configured."
        ));
    }
    // A saved environment is the config object itself; a request may wrap it
    // in `config`. Both shapes are accepted so validation cannot silently see
    // an empty object and pass.
    let config = value
        .get("config")
        .cloned()
        .filter(|config| config.is_object())
        .unwrap_or_else(|| value.clone());
    let target = config
        .get("targetDir")
        .and_then(Value::as_str)
        .unwrap_or("");
    let root = state.workspace.root().ok();
    let data = state.database_path.parent().map(|dir| dir.to_path_buf());
    if kind == "local" && target.is_empty() {
        warnings.push(
            "No targetDir is set, so a local deploy will refuse rather than invent a destination."
                .to_string(),
        );
    }
    if !target.is_empty() {
        let path = FsPath::new(target);
        if !path.is_absolute() {
            errors.push("targetDir must be an absolute path.".to_string());
        } else {
            let allowed = root
                .as_deref()
                .map(|root| path.starts_with(root))
                .unwrap_or(false)
                || data
                    .as_deref()
                    .map(|data| path.starts_with(data))
                    .unwrap_or(false);
            if !allowed {
                errors.push(
                    "targetDir must be inside the open workspace or the Studio data directory."
                        .to_string(),
                );
            }
        }
    }
    if let Some(url) = config.get("healthUrl").and_then(Value::as_str) {
        if !url.is_empty() && !(url.starts_with("http://") || url.starts_with("https://")) {
            errors.push("healthUrl must be an http(s) URL.".to_string());
        }
        if url.starts_with("http://") && !url.contains("127.0.0.1") && !url.contains("localhost") {
            warnings.push(
                "healthUrl is plain http to a non-local host; the probe is unauthenticated."
                    .to_string(),
            );
        }
    }
    if let Some(variables) = config.get("variables").and_then(Value::as_array) {
        for variable in variables {
            let Some(variable_name) = variable.get("name").and_then(Value::as_str) else {
                errors.push("Every variable needs a name.".to_string());
                continue;
            };
            let secret_ref = variable
                .get("secretRef")
                .and_then(Value::as_str)
                .unwrap_or("");
            let literal = variable.get("value").and_then(Value::as_str).unwrap_or("");
            let looks_secret = ["KEY", "TOKEN", "SECRET", "PASSWORD", "CREDENTIAL"]
                .iter()
                .any(|needle| variable_name.to_ascii_uppercase().contains(needle));
            if !literal.is_empty() {
                if looks_secret {
                    errors.push(format!(
                        "{variable_name} looks like a credential; store it in the keychain and use secretRef instead of a literal value."
                    ));
                } else {
                    warnings.push(format!(
                        "{variable_name} is a plain value in the environment record; no secret was written."
                    ));
                }
            }
            if !secret_ref.is_empty()
                && variable
                    .get("value")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .is_empty()
            {
                warnings.push(format!(
                    "{variable_name} reads keychain entry \"{secret_ref}\" at use time; the value is never stored here."
                ));
            }
        }
    }
    (errors, warnings)
}

fn resolve_secret(state: &AppState, reference: &str) -> Result<Option<String>, String> {
    let location = crate::keychain_location(&state.config_path);
    crate::keychain::read_secret(&location, reference)
}

// ---------------------------------------------------------------- deployment

fn environment_config_value(state: &AppState, name: &str) -> Result<Value, String> {
    env_config(state, name)
}

/// Deploy the artifacts of a finished run to a local directory. The swap is
/// prepared beside the target, the current tree is moved aside as the rollback
/// point, and only then does the new tree take its place. A target must carry
/// Studio's marker (or be absent), so this can never replace an arbitrary folder.
pub(crate) async fn deploy_run(
    state: &AppState,
    run: &str,
    environment: &str,
    approved: bool,
    kind: &str,
) -> Result<Value, String> {
    if !approved {
        return Err(
            "A deployment changes files: approve it explicitly. Production targets need the same approval."
                .to_string(),
        );
    }
    let config = environment_config_value(state, environment)?;
    let target = config
        .get("targetDir")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if target.is_empty() {
        return Err(format!(
            "Environment \"{environment}\" has no targetDir, so there is nothing to deploy to."
        ));
    }
    let validation = validate_environment(state, environment, &config);
    if !validation.0.is_empty() {
        return Err(format!(
            "The environment is not valid: {}",
            validation.0.join(" ")
        ));
    }
    if let Some(variables) = config.get("variables").and_then(Value::as_array) {
        for variable in variables {
            if let Some(reference) = variable
                .get("secretRef")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
            {
                match resolve_secret(state, reference) {
                    Ok(Some(_)) => {}
                    Ok(None) => {
                        return Err(format!(
                            "Environment {environment:?} references the keychain entry {reference:?}, which does not exist. Save the secret first; no value is ever printed here."
                        ));
                    }
                    Err(error) => return Err(error),
                }
            }
        }
    }
    let conn = db(state)?;
    let artifacts: Vec<(String, String)> = {
        let mut stmt = conn
            .prepare("SELECT path, name FROM devops_artifacts WHERE run_id=?1 ORDER BY created_at")
            .map_err(|error| error.to_string())?;
        let rows = stmt
            .query_map([run], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|error| error.to_string())?;
        rows.flatten().collect()
    };
    if artifacts.is_empty() {
        return Err(
            "This run produced no artifacts. Add an artifact stage before the deploy stage."
                .to_string(),
        );
    }
    let target_path = PathBuf::from(&target);
    let marker = target_path.join(".saarthi-deploy");
    if target_path.exists() && !marker.exists() {
        return Err(format!(
            "{} exists and was not created by Studio (no .saarthi-deploy marker), so it is not replaced.",
            target_path.display()
        ));
    }
    let deployment_id = format!("deploy-{}", uuid::Uuid::new_v4().simple());
    let parent = target_path
        .parent()
        .ok_or("The target needs a parent directory.")?;
    let staging = parent.join(format!(".saarthi-next-{deployment_id}"));
    let previous = parent.join(format!(".saarthi-previous-{deployment_id}"));
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging).map_err(|error| error.to_string())?;
    for (path, name) in &artifacts {
        let source = PathBuf::from(path);
        if !source.exists() {
            return Err(format!("Artifact \"{name}\" is missing at {path}."));
        }
        let destination = staging.join(sanitize(name));
        if source.is_file() {
            fs::copy(&source, &destination).map_err(|error| error.to_string())?;
        } else {
            for entry in walk_files(&source, ARTIFACT_MAX_FILES)? {
                let relative = entry
                    .strip_prefix(&source)
                    .map_err(|error| error.to_string())?;
                let out = destination.join(relative);
                if let Some(parent) = out.parent() {
                    fs::create_dir_all(parent).ok();
                }
                fs::copy(&entry, &out).map_err(|error| error.to_string())?;
            }
        }
    }
    fs::write(
        staging.join(".saarthi-deploy"),
        format!("{deployment_id}\n"),
    )
    .ok();
    let had_previous = target_path.exists();
    if had_previous {
        fs::rename(&target_path, &previous).map_err(|error| error.to_string())?;
    }
    if let Err(error) = fs::rename(&staging, &target_path) {
        if had_previous {
            let _ = fs::rename(&previous, &target_path);
        }
        return Err(format!("The swap failed and was reverted: {error}"));
    }
    let digest = tree_digest(
        &walk_files(&target_path, ARTIFACT_MAX_FILES)?
            .into_iter()
            .map(|path| {
                let relative = path
                    .strip_prefix(&target_path)
                    .map(|value| value.to_string_lossy().to_string())
                    .unwrap_or_default();
                (relative, path)
            })
            .collect::<Vec<_>>(),
    )
    .unwrap_or_default();
    let health_url = config
        .get("healthUrl")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let (health_status, health_detail) = if health_url.is_empty() {
        (
            "unverified".to_string(),
            "No healthUrl is configured; the deployed tree was checksummed but not probed."
                .to_string(),
        )
    } else {
        match http_health(state, &health_url).await {
            Ok((status, latency, detail)) => (
                status,
                format!("{detail} ({latency:.0} ms) sha256 {digest}"),
            ),
            Err(error) => ("unhealthy".to_string(), error),
        }
    };
    let status = if health_status == "healthy" || health_status == "unverified" {
        "succeeded"
    } else {
        "failed"
    };
    conn.execute(
        "INSERT INTO devops_deployments(id, run_id, environment, strategy, target, status, previous, detail, approved, kind, started_at, finished_at) \
         VALUES(?1,?2,?3,'recreate',?4,?5,?6,?7,1,?8,?9,?10)",
        params![
            deployment_id,
            run,
            environment,
            target,
            status,
            previous.to_string_lossy(),
            format!("{health_status}: {health_detail}"),
            kind,
            now(),
            now()
        ],
    )
    .map_err(|error| error.to_string())?;
    conn.execute(
        "INSERT INTO devops_health(deployment, environment, target, status, http_status, latency_ms, detail, checked_at) \
         VALUES(?1,?2,?3,?4,NULL,NULL,?5,?6)",
        params![deployment_id, environment, target, health_status, health_detail, now()],
    )
    .ok();
    audit(
        &conn,
        "deploy",
        &format!("{environment} <- run {run} ({kind})"),
        approved,
    );
    if status != "succeeded" {
        let _ = raise_incident(
            state,
            environment,
            &target,
            &health_detail,
            "Deployment health check failed",
        );
    }
    Ok(json!({
        "id": deployment_id,
        "run": run,
        "environment": environment,
        "target": target,
        "status": status,
        "strategy": "recreate",
        "health": health_status,
        "detail": health_detail,
        "checksum": digest,
        "previous": if had_previous { previous.to_string_lossy().to_string() } else { String::new() },
        "rollbackAvailable": had_previous,
        "summary": format!("Deployed run {run} to {environment} ({status}, {health_status}); previous tree kept for rollback when there was one."),
    }))
}

fn walk_files(root: &FsPath, limit: usize) -> Result<Vec<PathBuf>, String> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let read = match fs::read_dir(&dir) {
            Ok(read) => read,
            Err(_) => continue,
        };
        let mut items: Vec<fs::DirEntry> = read.flatten().collect();
        items.sort_by_key(|item| item.file_name());
        for item in items {
            let file_type = match item.file_type() {
                Ok(kind) => kind,
                Err(_) => continue,
            };
            if file_type.is_symlink() {
                continue;
            }
            if file_type.is_dir() {
                stack.push(item.path());
            } else if file_type.is_file() {
                if out.len() >= limit {
                    return Err(format!("More than {limit} files; the tree is too large."));
                }
                out.push(item.path());
            }
        }
    }
    Ok(out)
}

async fn http_health(state: &AppState, url: &str) -> Result<(String, f64, String), String> {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err("A health URL must start with http:// or https://.".to_string());
    }
    let started = std::time::Instant::now();
    let response = state
        .client
        .get(url)
        .timeout(Duration::from_secs(HEALTH_TIMEOUT_SECONDS))
        .send()
        .await;
    let latency = started.elapsed().as_millis() as f64;
    match response {
        Ok(response) => {
            let code = response.status().as_u16();
            let status = if response.status().is_success() {
                "healthy"
            } else {
                "unhealthy"
            };
            Ok((
                status.to_string(),
                latency,
                format!("HTTP {code} from {url}"),
            ))
        }
        Err(error) => Ok((
            "unreachable".to_string(),
            latency,
            format!("{url} could not be reached: {error}"),
        )),
    }
}

// ---------------------------------------------------------------- incidents

fn classify_incident(text: &str) -> (&'static str, Vec<String>) {
    let lower = text.to_ascii_lowercase();
    let severity = if lower.contains("panic")
        || lower.contains("crash")
        || lower.contains("out of memory")
        || lower.contains("data loss")
        || lower.contains("corrupt")
    {
        "critical"
    } else if lower.contains("unreachable")
        || lower.contains("timeout")
        || lower.contains("timed out")
        || lower.contains("refused")
        || lower.contains("5")
        || lower.contains("failed")
    {
        "high"
    } else if lower.contains("warn") || lower.contains("slow") || lower.contains("latency") {
        "medium"
    } else {
        "low"
    };
    let mut causes = Vec::new();
    if lower.contains("unreachable") || lower.contains("refused") {
        causes.push(
            "The service did not accept a connection: it may not be running, or may listen on another address.".to_string(),
        );
    }
    if lower.contains("timeout") || lower.contains("timed out") {
        causes.push(
            "The request exceeded its budget: check the process's CPU, its dependency latency and the timeout setting.".to_string(),
        );
    }
    if lower.contains("panic") || lower.contains("crash") {
        causes.push(
            "The process crashed: read its stderr in the deployment or container log before restarting it."
                .to_string(),
        );
    }
    if lower.contains("checksum") || lower.contains("artifact") {
        causes.push(
            "An artifact or its copy did not match its digest: re-run the build and verify the artifact again."
                .to_string(),
        );
    }
    if causes.is_empty() {
        causes.push(
            "No known failure signature matched. The recorded evidence is the log excerpt and the health readings; an agent must read them before concluding a cause."
                .to_string(),
        );
    }
    (severity, causes)
}

fn raise_incident(
    state: &AppState,
    environment: &str,
    target: &str,
    evidence: &str,
    title: &str,
) -> Result<String, String> {
    let conn = db(state)?;
    let existing: Option<String> = conn
        .query_row(
            "SELECT id FROM devops_incidents WHERE status='open' AND environment=?1 AND target=?2 LIMIT 1",
            params![environment, target],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten();
    if let Some(id) = existing {
        conn.execute(
            "UPDATE devops_incidents SET evidence=?2 WHERE id=?1",
            params![id, evidence],
        )
        .ok();
        return Ok(id);
    }
    let (severity, causes) = classify_incident(&format!("{title} {evidence}"));
    let id = format!("incident-{}", uuid::Uuid::new_v4().simple());
    let actions = json!([
        "Read the recorded log excerpt before acting.",
        "Check the deployment's health history for the first failing probe.",
        "A rollback is offered only when a previous tree was kept, and never claims to revert database migrations."
    ]);
    conn.execute(
        "INSERT INTO devops_incidents(id, environment, target, severity, status, title, evidence, analysis, actions, created_at) \
         VALUES(?1,?2,?3,?4,'open',?5,?6,?7,?8,?9)",
        params![
            id,
            environment,
            target,
            severity,
            title,
            evidence,
            causes.join(" "),
            actions.to_string(),
            now()
        ],
    )
    .map_err(|error| error.to_string())?;
    audit(
        &conn,
        "incident-opened",
        &format!("{severity} {environment} {target}"),
        false,
    );
    Ok(id)
}

// ---------------------------------------------------------------- release

fn read_version(root: &FsPath) -> Option<String> {
    for candidate in ["app/Cargo.toml", "Cargo.toml", "package.json"] {
        let path = root.join(candidate);
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        for line in text.lines() {
            let line = line.trim();
            if let Some(rest) = line.strip_prefix("version") {
                let rest = rest.trim_start().trim_start_matches('=').trim_start();
                if let Some(rest) = rest.strip_prefix('"') {
                    if let Some(end) = rest.find('"') {
                        let version = rest[..end].trim();
                        if !version.is_empty() {
                            return Some(version.to_string());
                        }
                    }
                }
            }
        }
    }
    None
}

fn git_tag_exists(root: &FsPath, tag: &str) -> bool {
    std::process::Command::new("git")
        .args(["tag", "--list", tag])
        .current_dir(root)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .map(|output| {
            String::from_utf8_lossy(&output.stdout).trim() == tag && output.status.success()
        })
        .unwrap_or(false)
}

/// Prepare, never publish. The plan names every check it could run and every
/// one it could not, and a release is only `ready` when the version, the
/// changelog entry and at least one checksummed artifact all exist.
pub(crate) fn release_prepare(state: &AppState) -> Result<Value, String> {
    let root = state
        .workspace
        .root()
        .map_err(|_| "Open a workspace folder first.".to_string())?;
    let conn = db(state)?;
    let version = read_version(&root);
    let changelog = fs::read_to_string(root.join("CHANGELOG.md")).ok();
    let has_changelog = match (&version, &changelog) {
        (Some(version), Some(text)) => text.lines().any(|line| {
            let line = line.trim();
            line.starts_with(&format!("## {version}"))
                || line.starts_with(&format!("## [{version}]"))
        }),
        _ => false,
    };
    let (branch, commit, dirty) = crate::git::head_info(&root);
    let tag = version
        .as_deref()
        .map(|version| format!("v{version}"))
        .unwrap_or_default();
    let tagged = !tag.is_empty() && git_tag_exists(&root, &tag);
    let artifacts: Vec<Value> = {
        let mut stmt = conn
            .prepare(
                "SELECT a.name, a.sha256, a.bytes, a.path FROM devops_artifacts a \
                 JOIN devops_runs r ON r.id = a.run_id \
                 WHERE r.status='succeeded' ORDER BY a.created_at DESC LIMIT 20",
            )
            .map_err(|error| error.to_string())?;
        let rows = stmt
            .query_map([], |row| {
                Ok(json!({
                    "name": row.get::<_, String>(0)?,
                    "sha256": row.get::<_, String>(1)?,
                    "bytes": row.get::<_, i64>(2)?,
                    "path": row.get::<_, String>(3)?,
                }))
            })
            .map_err(|error| error.to_string())?;
        rows.flatten().collect()
    };
    let quality = crate::quality::status_of(state);
    let mut blockers: Vec<String> = Vec::new();
    if version.is_none() {
        blockers.push(
            "No version was found in app/Cargo.toml, Cargo.toml or package.json.".to_string(),
        );
    }
    if !has_changelog {
        blockers.push(format!(
            "CHANGELOG.md has no \"## {}\" entry, so the release notes are not written yet.",
            version.clone().unwrap_or_else(|| "<version>".to_string())
        ));
    }
    if artifacts.is_empty() {
        blockers.push(
            "No checksummed artifact exists from a successful run; run the release pipeline first."
                .to_string(),
        );
    }
    if let Some((status, _, _)) = &quality {
        if status == "failed-gate" || status == "critical" {
            blockers.push(format!(
                "The quality gate is {status}; a release is not prepared over a failing gate."
            ));
        }
    }
    let mut warnings: Vec<String> = Vec::new();
    if dirty {
        warnings.push(
            "The working tree has uncommitted changes; a tag would not describe the bytes on disk."
                .to_string(),
        );
    }
    if !tagged && !tag.is_empty() {
        warnings.push(format!(
            "Tag {tag} does not exist yet. Tagging is a git change and is not done by this report."
        ));
    }
    if quality.is_none() {
        warnings
            .push("The quality assessment was unavailable; no gate result is claimed.".to_string());
    }
    let ready = blockers.is_empty();
    let value = json!({
        "version": version,
        "tag": tag,
        "tagExists": tagged,
        "changelog": has_changelog,
        "branch": branch,
        "commit": commit,
        "dirty": dirty,
        "artifacts": artifacts,
        "quality": quality.map(|(status, score, confirmed)| json!({
            "status": status, "score": score, "confirmed": confirmed
        })),
        "ready": ready,
        "blockers": blockers,
        "warnings": warnings,
        "steps": [
            "Run the release pipeline so the gates and artifact checksums exist.",
            "Confirm the changelog entry names this version.",
            "Review the signing policy; this report never signs or publishes.",
            "Create the tag and GitHub release through the existing release workflow, which does that from one tagged run."
        ],
        "summary": if ready {
            "Release inputs are complete; publishing remains a human decision."
        } else {
            "Release is not ready; see blockers."
        },
    });
    audit(
        &conn,
        "release-prepared",
        &format!("version {:?} ready={ready}", value["version"]),
        false,
    );
    Ok(value)
}

// ---------------------------------------------------------------- containers

fn tools() -> Value {
    json!({
        "docker": tool_version("docker"),
        "podman": tool_version("podman"),
        "trivy": tool_version("trivy"),
        "kubectl": tool_version("kubectl"),
        "terraform": tool_version("terraform"),
        "tofu": tool_version("tofu"),
        "ansiblePlaybook": tool_version("ansible-playbook"),
        "gh": tool_version("gh"),
    })
}

fn tool_version(program: &str) -> Value {
    let output = std::process::Command::new(program)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output();
    match output {
        Ok(output) if output.status.success() => {
            let text = String::from_utf8_lossy(&output.stdout);
            let first = text.lines().next().unwrap_or("").trim();
            json!({ "available": true, "version": first.chars().take(120).collect::<String>() })
        }
        _ => json!({ "available": false }),
    }
}

fn read_small(path: &FsPath) -> Option<String> {
    let bytes = fs::metadata(path).ok()?.len();
    if bytes > 256 * 1024 {
        return None;
    }
    fs::read_to_string(path).ok()
}

fn dockerfile_findings(path: &FsPath, root: &FsPath) -> Value {
    let Some(text) = read_small(path) else {
        return json!({ "path": path.display().to_string(), "error": "unreadable or larger than 256 KiB" });
    };
    let mut findings: Vec<Value> = Vec::new();
    let mut base = String::new();
    let mut user = String::new();
    let mut healthcheck = false;
    for (index, line) in text.lines().enumerate() {
        let trimmed = line.trim();
        let upper = trimmed.to_ascii_uppercase();
        if upper.starts_with("FROM ") {
            let rest = trimmed[5..].trim();
            base = rest.to_string();
            let tag = rest.split_whitespace().next().unwrap_or("");
            if tag.ends_with(":latest") || (!tag.contains(':') && !tag.contains('@')) {
                findings.push(json!({
                    "severity": "medium", "rule": "base-image-tag", "line": index + 1,
                    "detail": "The base image is unpinned (no tag, or :latest); a rebuild can change without a code change."
                }));
            }
        }
        if let Some(rest) = upper.strip_prefix("USER ") {
            user = rest.trim().to_string();
        }
        if upper.starts_with("HEALTHCHECK ") {
            healthcheck = true;
        }
        if trimmed.starts_with("COPY . .") || trimmed.starts_with("COPY . ./") {
            findings.push(json!({
                "severity": "low", "rule": "broad-copy", "line": index + 1,
                "detail": "COPY . . can copy secrets and build output into the image; copy the paths the image needs."
            }));
        }
        if upper.starts_with("ADD HTTP") {
            findings.push(json!({
                "severity": "medium", "rule": "remote-add", "line": index + 1,
                "detail": "ADD with a URL fetches unverified content at build time; download it explicitly and checksum it instead."
            }));
        }
        for needle in ["PASSWORD=", "TOKEN=", "SECRET=", "API_KEY="] {
            if upper.contains(&format!("ENV {needle}")) || upper.contains(&format!("ARG {needle}"))
            {
                findings.push(json!({
                    "severity": "high", "rule": "secret-in-image", "line": index + 1,
                    "detail": "A credential-shaped build argument or environment name appears; its value is not printed here. Secrets in image layers are recoverable."
                }));
            }
        }
    }
    if user.is_empty() || user == "ROOT" || user == "0" {
        findings.push(json!({
            "severity": "high", "rule": "runs-as-root",
            "detail": "No non-root USER is set, so the container runs as root by default."
        }));
    }
    if !healthcheck {
        findings.push(json!({
            "severity": "low", "rule": "no-healthcheck",
            "detail": "No HEALTHCHECK instruction; a container platform cannot tell a hung process from a healthy one."
        }));
    }
    json!({
        "path": path.strip_prefix(root).unwrap_or(path).to_string_lossy(),
        "baseImage": base,
        "user": user,
        "healthcheck": healthcheck,
        "findings": findings,
    })
}

fn container_report(state: &AppState) -> Value {
    let mut dockerfiles: Vec<Value> = Vec::new();
    let mut compose: Vec<Value> = Vec::new();
    let mut root = None;
    if let Ok(workspace) = state.workspace.root() {
        root = Some(workspace.clone());
        for name in [
            "Dockerfile",
            "Dockerfile.dev",
            "Dockerfile.prod",
            "container/Dockerfile",
            "docker/Dockerfile",
        ] {
            let path = workspace.join(name);
            if path.is_file() {
                dockerfiles.push(dockerfile_findings(&path, &workspace));
            }
        }
        for name in [
            "docker-compose.yml",
            "docker-compose.yaml",
            "compose.yml",
            "compose.yaml",
        ] {
            let path = workspace.join(name);
            let Some(text) = read_small(&path) else {
                continue;
            };
            let mut services = 0;
            let mut in_services = false;
            let mut findings: Vec<Value> = Vec::new();
            for (index, line) in text.lines().enumerate() {
                let trimmed = line.trim_end();
                if trimmed.trim() == "services:" {
                    in_services = true;
                    continue;
                }
                if in_services && !line.starts_with(' ') && !trimmed.trim().is_empty() {
                    in_services = false;
                }
                if in_services
                    && line.starts_with("  ")
                    && !line.starts_with("    ")
                    && trimmed.trim_end().ends_with(':')
                {
                    services += 1;
                }
                let lower = trimmed.to_ascii_lowercase();
                if lower.contains("privileged: true") {
                    findings.push(json!({
                        "severity": "high", "rule": "privileged-service", "line": index + 1,
                        "detail": "A privileged service can reach the host's devices and kernel; remove it unless it is required."
                    }));
                }
                if lower.contains(":latest") {
                    findings.push(json!({
                        "severity": "medium", "rule": "unpinned-image", "line": index + 1,
                        "detail": "An image uses :latest, so the deployed bytes are not reproducible."
                    }));
                }
                if lower.contains("0.0.0.0:") {
                    findings.push(json!({
                        "severity": "medium", "rule": "public-bind", "line": index + 1,
                        "detail": "A port is published on every interface; bind 127.0.0.1 unless remote access is intended."
                    }));
                }
            }
            compose.push(json!({
                "path": path.strip_prefix(&workspace).unwrap_or(&path).to_string_lossy(),
                "services": services,
                "findings": findings,
            }));
        }
    }
    let tool_state = tools();
    let docker = tool_state["docker"]["available"] == json!(true);
    let podman = tool_state["podman"]["available"] == json!(true);
    json!({
        "root": root.map(|path| path.to_string_lossy().to_string()).unwrap_or_default(),
        "tools": tool_state,
        "engine": if docker { "docker" } else if podman { "podman" } else { "" },
        "dockerfiles": dockerfiles,
        "compose": compose,
        "vulnerabilities": {
            "available": tool_state["trivy"]["available"] == json!(true),
            "detail": if tool_state["trivy"]["available"] == json!(true) {
                "Trivy is installed; run a scan with an image name to classify findings."
            } else {
                "No image scanner (trivy) is installed, so no vulnerability count is reported."
            }
        },
        "lifecycle": "Building, inspecting and reading logs need docker or podman and an explicit approval; nothing here starts a container on its own.",
    })
}

async fn engine_output(engine: &str, args: &[&str], timeout: u64) -> Result<Value, String> {
    let mut command = tokio::process::Command::new(engine);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let outcome = tokio::time::timeout(Duration::from_secs(timeout), command.output()).await;
    match outcome {
        Ok(Ok(output)) => {
            let stdout = String::from_utf8_lossy(&output.stdout).to_string();
            let stderr = String::from_utf8_lossy(&output.stderr).to_string();
            Ok(json!({
                "ok": output.status.success(),
                "exitCode": output.status.code(),
                "stdout": stdout.chars().take(OUTPUT_CAP).collect::<String>(),
                "stderr": stderr.chars().take(OUTPUT_CAP).collect::<String>(),
            }))
        }
        Ok(Err(error)) => Err(format!("{engine} could not start: {error}")),
        Err(_) => Err(format!("{engine} did not finish within {timeout}s.")),
    }
}

fn container_name(value: &str) -> Result<String, String> {
    let name = value.trim();
    if name.is_empty()
        || name.starts_with('-')
        || !name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.'))
    {
        return Err(
            "Give a container name using letters, digits, dot, dash or underscore.".to_string(),
        );
    }
    Ok(name.to_string())
}

fn engine_name(report: &Value) -> Option<String> {
    let engine = report["engine"].as_str().unwrap_or("");
    (!engine.is_empty()).then(|| engine.to_string())
}

async fn container_build(state: &AppState, input: &Value) -> Result<Value, String> {
    let approved = input
        .get("approve")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !approved {
        return Err("Building an image executes a build: approve it explicitly.".to_string());
    }
    if let Some(response) = crate::permissions::guard_user(
        state,
        crate::permissions::Action::Command,
        "devops container build",
        "",
        true,
        "build a container image",
    ) {
        let _ = response;
        return Err("A permission rule refuses container builds.".to_string());
    }
    let report = container_report(state);
    let engine = engine_name(&report).ok_or(
        "Neither docker nor podman is installed, so no image can be built here.".to_string(),
    )?;
    let tag = input
        .get("tag")
        .and_then(Value::as_str)
        .filter(|tag| !tag.trim().is_empty())
        .map(|tag| tag.trim().to_string())
        .unwrap_or_else(|| "saarthi-local:latest".to_string());
    if !tag
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, ':' | '.' | '/' | '_' | '-'))
    {
        return Err("Use a plain image tag (letters, digits, : . / _ -).".to_string());
    }
    let root = state
        .workspace
        .root()
        .map_err(|_| "Open a workspace folder first.".to_string())?;
    let dockerfile = input
        .get("dockerfile")
        .and_then(Value::as_str)
        .unwrap_or("Dockerfile");
    let path = root.join(dockerfile);
    if !path.is_file() {
        return Err(format!("{dockerfile} does not exist."));
    }
    let result = engine_output(&engine, &["build", "-t", &tag, "-f", dockerfile, "."], 900).await?;
    if let Ok(conn) = db(state) {
        audit(
            &conn,
            "container-build",
            &format!("{engine} {tag}"),
            approved,
        );
    }
    Ok(json!({ "engine": engine, "tag": tag, "result": result }))
}

async fn container_query(state: &AppState, input: &Value, what: &str) -> Result<Value, String> {
    let report = container_report(state);
    let engine = engine_name(&report).ok_or(
        "Neither docker nor podman is installed, so container state cannot be read.".to_string(),
    )?;
    let name = container_name(input.get("container").and_then(Value::as_str).unwrap_or(""))?;
    let args: Vec<&str> = match what {
        "logs" => vec!["logs", "--tail", "200", &name],
        "stats" => vec!["stats", "--no-stream", "--format", "{{json .}}", &name],
        _ => vec!["inspect", "--format", "{{json .State}}", &name],
    };
    let result = engine_output(&engine, &args, 60).await?;
    Ok(json!({ "engine": engine, "container": name, "query": what, "result": result }))
}

async fn container_scan(state: &AppState, input: &Value) -> Result<Value, String> {
    let approved = input
        .get("approve")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !approved {
        return Err("Scanning an image pulls and reads it: approve it explicitly.".to_string());
    }
    let report = container_report(state);
    if report["tools"]["trivy"]["available"] != json!(true) {
        return Ok(json!({
            "available": false,
            "detail": "Trivy is not installed, so no vulnerability scan is run and no count is reported."
        }));
    }
    let image = input
        .get("image")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if image.is_empty()
        || !image
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, ':' | '.' | '/' | '_' | '-'))
    {
        return Err("Name an image to scan.".to_string());
    }
    let output = engine_output(
        "trivy",
        &[
            "image",
            "--quiet",
            "--severity",
            "HIGH,CRITICAL",
            "--format",
            "json",
            image,
        ],
        600,
    )
    .await?;
    let text = output["stdout"].as_str().unwrap_or("");
    let parsed: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    let mut critical = 0usize;
    let mut high = 0usize;
    if let Some(results) = parsed.get("Results").and_then(Value::as_array) {
        for result in results {
            for vulnerability in result
                .get("Vulnerabilities")
                .and_then(Value::as_array)
                .unwrap_or(&Vec::new())
            {
                match vulnerability.get("Severity").and_then(Value::as_str) {
                    Some("CRITICAL") => critical += 1,
                    Some("HIGH") => high += 1,
                    _ => {}
                }
            }
        }
    }
    Ok(json!({
        "available": true,
        "image": image,
        "critical": critical,
        "high": high,
        "rawAvailable": !text.is_empty(),
        "detail": format!("Trivy reported {critical} critical and {high} high severity findings."),
    }))
}

// ---------------------------------------------------------------- infrastructure as code

const IAC_SKIP: [&str; 10] = [
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    ".next",
    ".venv",
    "venv",
    "__pycache__",
    ".terraform",
];

fn iac_files(root: &FsPath, limit: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if out.len() >= limit {
            break;
        }
        let Ok(read) = fs::read_dir(&dir) else {
            continue;
        };
        let mut items: Vec<fs::DirEntry> = read.flatten().collect();
        items.sort_by_key(|item| item.file_name());
        for item in items {
            let name = item.file_name().to_string_lossy().to_string();
            let Ok(file_type) = item.file_type() else {
                continue;
            };
            if file_type.is_symlink() {
                continue;
            }
            if file_type.is_dir() {
                if IAC_SKIP.contains(&name.as_str()) {
                    continue;
                }
                stack.push(item.path());
                continue;
            }
            out.push(item.path());
            if out.len() >= limit {
                break;
            }
        }
    }
    out
}

fn line_of(path: &FsPath, needle: &str) -> Option<usize> {
    let text = read_small(path)?;
    text.lines()
        .position(|line| line.contains(needle))
        .map(|index| index + 1)
}

fn iac_report(state: &AppState) -> Value {
    let Ok(root) = state.workspace.root() else {
        return json!({
            "root": "",
            "files": [],
            "findings": [],
            "unavailable": ["Open a workspace folder first."]
        });
    };
    let files = iac_files(&root, 4_000);
    let mut inventory: Vec<Value> = Vec::new();
    let mut findings: Vec<Value> = Vec::new();
    let mut terraform = 0usize;
    let mut kubernetes = 0usize;
    let mut ansible = 0usize;
    let mut compose = 0usize;
    for path in files {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let relative = path
            .strip_prefix(&root)
            .unwrap_or(&path)
            .to_string_lossy()
            .to_string();
        let Some(text) = read_small(&path) else {
            continue;
        };
        if name.ends_with(".tf") || name.ends_with(".tfvars") {
            terraform += 1;
            let resources = text.matches("resource \"").count();
            inventory
                .push(json!({ "path": relative, "kind": "terraform", "resources": resources }));
            if name.ends_with(".tf") && !text.contains("required_version") {
                findings.push(json!({
                    "severity": "low", "rule": "terraform-version-unpinned", "path": relative,
                    "detail": "No required_version is declared, so a different Terraform release can be used."
                }));
            }
            if text.contains("0.0.0.0/0") {
                findings.push(json!({
                    "severity": "high", "rule": "open-cidr", "path": relative,
                    "line": line_of(&path, "0.0.0.0/0"),
                    "detail": "A rule allows 0.0.0.0/0. Restrict the CIDR unless the resource is intentionally public."
                }));
            }
            for (index, line) in text.lines().enumerate() {
                let lower = line.to_ascii_lowercase();
                let key = ["password", "secret", "token", "api_key"]
                    .iter()
                    .any(|needle| lower.contains(needle));
                if key
                    && line.contains('=')
                    && line.contains('"')
                    && !line.contains("var.")
                    && !line.contains("data.")
                {
                    findings.push(json!({
                        "severity": "high", "rule": "literal-credential", "path": relative,
                        "line": index + 1,
                        "detail": "A credential-shaped attribute is assigned a literal string; the value is masked here. Use a variable or a secret store."
                    }));
                    break;
                }
            }
            continue;
        }
        if name == "docker-compose.yml"
            || name == "docker-compose.yaml"
            || name == "compose.yml"
            || name == "compose.yaml"
        {
            compose += 1;
            inventory.push(json!({ "path": relative, "kind": "compose" }));
            continue;
        }
        if name.ends_with(".yml") || name.ends_with(".yaml") {
            if text.contains("apiVersion:") && text.contains("kind:") {
                kubernetes += 1;
                inventory.push(json!({ "path": relative, "kind": "kubernetes" }));
                for (needle, severity, rule, detail) in [
                    (
                        "privileged: true",
                        "high",
                        "privileged-pod",
                        "A pod runs privileged; it can reach the host kernel and devices.",
                    ),
                    (
                        "hostPath:",
                        "high",
                        "host-path",
                        "A hostPath mount exposes the node's filesystem to the pod.",
                    ),
                    (
                        "runAsNonRoot",
                        "low",
                        "runs-as-root",
                        "No runAsNonRoot is set, so the container may run as root.",
                    ),
                ] {
                    if rule == "runs-as-root" {
                        if !text.contains(needle) {
                            findings.push(json!({
                                "severity": severity, "rule": rule, "path": relative,
                                "detail": detail
                            }));
                        }
                    } else if text.contains(needle) {
                        findings.push(json!({
                            "severity": severity, "rule": rule, "path": relative,
                            "line": line_of(&path, needle), "detail": detail
                        }));
                    }
                }
                for (index, line) in text.lines().enumerate() {
                    if line.contains("image:") && line.contains(":latest") {
                        findings.push(json!({
                            "severity": "medium", "rule": "unpinned-image", "path": relative,
                            "line": index + 1,
                            "detail": "A workload image uses :latest; the deployed bytes are not reproducible."
                        }));
                    }
                }
            } else if text.contains("- hosts:") || text.contains("hosts: all") {
                ansible += 1;
                inventory.push(json!({ "path": relative, "kind": "ansible" }));
                if text.contains("become: true") && !text.contains("become_user") {
                    findings.push(json!({
                        "severity": "medium", "rule": "privilege-escalation", "path": relative,
                        "detail": "The play runs with become: true; confirm it needs root on every task."
                    }));
                }
            }
        }
    }
    let tool_state = tools();
    json!({
        "root": root.to_string_lossy(),
        "counts": {
            "terraform": terraform,
            "kubernetes": kubernetes,
            "ansible": ansible,
            "compose": compose,
        },
        "files": inventory,
        "findings": findings,
        "tools": tool_state,
        "analysis": "Line-based inspection of the files above. It is not a Terraform or YAML parser, and it never plans or applies a change by itself.",
        "unavailable": if tool_state["terraform"]["available"] == json!(true) {
            Vec::<String>::new()
        } else {
            vec![
                "terraform validate and plan (terraform is not installed, so no plan can be produced)".to_string()
            ]
        },
    })
}

async fn iac_plan(state: &AppState, input: &Value) -> Result<Value, String> {
    let approved = input
        .get("approve")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !approved {
        return Err(
            "Validating or planning infrastructure reads configuration and may run a tool: approve it explicitly. Nothing here applies a change."
                .to_string(),
        );
    }
    let root = state
        .workspace
        .root()
        .map_err(|_| "Open a workspace folder first.".to_string())?;
    let engine = input
        .get("engine")
        .and_then(Value::as_str)
        .unwrap_or("terraform");
    let target = input.get("file").and_then(Value::as_str).unwrap_or("");
    let tool_state = tools();
    let result = match engine {
        "terraform" | "tofu" => {
            let binary = if tool_state["terraform"]["available"] == json!(true) {
                "terraform"
            } else if tool_state["tofu"]["available"] == json!(true) {
                "tofu"
            } else {
                return Ok(json!({
                    "available": false,
                    "applied": false,
                    "detail": "Neither terraform nor tofu is installed, so no validation or plan is produced."
                }));
            };
            let plan = engine_output(binary, &["plan", "-no-color", "-input=false"], 300).await?;
            json!({
                "available": true,
                "engine": binary,
                "command": "plan -no-color -input=false",
                "result": plan,
                "applied": false,
                "detail": "A plan was produced and not applied. Applying needs a separate, approved decision outside Studio's automatic path."
            })
        }
        "ansible" => {
            if tool_state["ansiblePlaybook"]["available"] != json!(true) {
                return Ok(
                    json!({ "available": false, "applied": false, "detail": "ansible-playbook is not installed." }),
                );
            }
            let file = safe_relative(target)?;
            if !root.join(&file).is_file() {
                return Err(format!("{file} does not exist."));
            }
            let result = engine_output("ansible-playbook", &["--syntax-check", &file], 120).await?;
            json!({ "available": true, "engine": "ansible-playbook", "result": result, "applied": false })
        }
        "compose" => {
            let engine = engine_name(&container_report(state)).unwrap_or_default();
            if engine.is_empty() {
                return Ok(
                    json!({ "available": false, "applied": false, "detail": "Neither docker nor podman is installed." }),
                );
            }
            let file = if target.is_empty() {
                "docker-compose.yml".to_string()
            } else {
                safe_relative(target)?
            };
            if !root.join(&file).is_file() {
                return Err(format!("{file} does not exist."));
            }
            let result =
                engine_output(&engine, &["compose", "-f", &file, "config", "-q"], 60).await?;
            json!({ "available": true, "engine": engine, "result": result, "applied": false })
        }
        "kubernetes" => {
            if tool_state["kubectl"]["available"] != json!(true) {
                return Ok(
                    json!({ "available": false, "applied": false, "detail": "kubectl is not installed, so a client-side dry run is unavailable." }),
                );
            }
            let file = safe_relative(target)?;
            if !root.join(&file).is_file() {
                return Err(format!("{file} does not exist."));
            }
            let result =
                engine_output("kubectl", &["apply", "--dry-run=client", "-f", &file], 60).await?;
            json!({ "available": true, "engine": "kubectl", "result": result, "applied": false, "detail": "A client-side dry run; no cluster was contacted." })
        }
        other => return Err(format!("Unknown infrastructure engine \"{other}\".")),
    };
    if let Ok(conn) = db(state) {
        audit(&conn, "iac-plan", &format!("{engine} {target}"), approved);
    }
    Ok(result)
}

fn safe_relative(value: &str) -> Result<String, String> {
    let path = FsPath::new(value.trim());
    if value.trim().is_empty()
        || path.is_absolute()
        || path
            .components()
            .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        return Err("Use a path inside the workspace.".to_string());
    }
    Ok(path.to_string_lossy().to_string())
}

// ---------------------------------------------------------------- CI and report

fn ci_report(state: &AppState) -> Value {
    let Ok(root) = state.workspace.root() else {
        return json!({ "workflows": [], "runs": Value::Null, "unavailable": ["Open a workspace folder first."] });
    };
    let mut workflows: Vec<Value> = Vec::new();
    let dir = root.join(".github").join("workflows");
    if let Ok(read) = fs::read_dir(&dir) {
        let mut items: Vec<fs::DirEntry> = read.flatten().collect();
        items.sort_by_key(|item| item.file_name());
        for item in items {
            let name = item.file_name().to_string_lossy().to_string();
            if !(name.ends_with(".yml") || name.ends_with(".yaml")) {
                continue;
            }
            let Some(text) = read_small(&item.path()) else {
                continue;
            };
            let title = text
                .lines()
                .find_map(|line| line.trim().strip_prefix("name:").map(str::trim))
                .unwrap_or("")
                .to_string();
            let mut jobs: Vec<String> = Vec::new();
            let mut in_jobs = false;
            for line in text.lines() {
                if line.trim() == "jobs:" {
                    in_jobs = true;
                    continue;
                }
                if in_jobs {
                    if !line.starts_with(' ') && !line.trim().is_empty() {
                        break;
                    }
                    if line.starts_with("  ")
                        && !line.starts_with("    ")
                        && line.trim_end().ends_with(':')
                    {
                        jobs.push(line.trim().trim_end_matches(':').to_string());
                    }
                }
            }
            workflows.push(json!({ "file": name, "name": title, "jobs": jobs }));
        }
    }
    let gh = tool_version("gh");
    let runs = if gh["available"] == json!(true) {
        std::process::Command::new("gh")
            .args([
                "run",
                "list",
                "--limit",
                "5",
                "--json",
                "status,conclusion,workflowName,headBranch,createdAt",
            ])
            .current_dir(&root)
            .stdin(Stdio::null())
            .output()
            .ok()
            .filter(|output| output.status.success())
            .and_then(|output| serde_json::from_slice::<Value>(&output.stdout).ok())
    } else {
        None
    };
    let unavailable = if runs.is_some() {
        Vec::<String>::new()
    } else {
        vec![
            "Recent GitHub Actions runs (the gh CLI is not installed or not signed in; the workflow files are listed instead)".to_string(),
        ]
    };
    json!({
        "workflows": workflows,
        "runs": runs.unwrap_or(Value::Null),
        "unavailable": unavailable,
        "note": "The repository's workflows are read and its runs are queried through the gh CLI when present. This module never rewrites .github/workflows.",
    })
}

fn pipeline_list(conn: &Connection) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    if let Ok(mut stmt) = conn.prepare(
        "SELECT id, name, definition, created_at, updated_at FROM devops_pipelines ORDER BY updated_at DESC",
    ) {
        if let Ok(rows) = stmt.query_map([], |row| {
            let definition: String = row.get(2)?;
            Ok(json!({
                "id": row.get::<_, String>(0)?,
                "name": row.get::<_, String>(1)?,
                "definition": serde_json::from_str::<Value>(&definition).unwrap_or(Value::Null),
                "createdAt": row.get::<_, f64>(3)?,
                "updatedAt": row.get::<_, f64>(4)?,
            }))
        }) {
            out = rows.flatten().collect();
        }
    }
    out
}

fn run_json(conn: &Connection, id: &str) -> Option<Value> {
    let mut run: Option<Value> = None;
    if let Ok(mut stmt) = conn.prepare(
        "SELECT id, pipeline, name, definition, environment, trigger, status, git_commit, branch, approved, retry_of, summary, started_at, finished_at \
         FROM devops_runs WHERE id=?1",
    ) {
        run = stmt
            .query_row([id], |row| {
                let definition: String = row.get(3)?;
                Ok(json!({
                    "id": row.get::<_, String>(0)?,
                    "pipeline": row.get::<_, String>(1)?,
                    "name": row.get::<_, String>(2)?,
                    "definition": serde_json::from_str::<Value>(&definition).unwrap_or(Value::Null),
                    "environment": row.get::<_, String>(4)?,
                    "trigger": row.get::<_, String>(5)?,
                    "status": row.get::<_, String>(6)?,
                    "commit": row.get::<_, String>(7)?,
                    "branch": row.get::<_, String>(8)?,
                    "approved": row.get::<_, i64>(9)? != 0,
                    "retryOf": row.get::<_, String>(10)?,
                    "summary": row.get::<_, String>(11)?,
                    "startedAt": row.get::<_, f64>(12)?,
                    "finishedAt": row.get::<_, Option<f64>>(13)?,
                }))
            })
            .optional()
            .ok()
            .flatten();
    }
    let mut payload = run.take()?;
    let stages: Vec<Value> = conn
        .prepare("SELECT stage, name, kind, command, status, exit_code, log, attempt, started_at, finished_at FROM devops_stages WHERE run_id=?1 ORDER BY started_at IS NULL, started_at, stage")
        .ok()
        .and_then(|mut stmt| {
            stmt.query_map([id], |row| {
                Ok(json!({
                    "id": row.get::<_, String>(0)?,
                    "name": row.get::<_, String>(1)?,
                    "kind": row.get::<_, String>(2)?,
                    "command": row.get::<_, String>(3)?,
                    "status": row.get::<_, String>(4)?,
                    "exitCode": row.get::<_, Option<i64>>(5)?,
                    "log": row.get::<_, String>(6)?,
                    "attempt": row.get::<_, i64>(7)?,
                    "startedAt": row.get::<_, Option<f64>>(8)?,
                    "finishedAt": row.get::<_, Option<f64>>(9)?,
                }))
            })
            .ok()
            .map(|rows| rows.flatten().collect())
        })
        .unwrap_or_default();
    let artifacts: Vec<Value> = conn
        .prepare("SELECT id, stage, name, kind, path, bytes, files, sha256, created_at FROM devops_artifacts WHERE run_id=?1 ORDER BY created_at")
        .ok()
        .and_then(|mut stmt| {
            stmt.query_map([id], |row| {
                Ok(json!({
                    "id": row.get::<_, String>(0)?,
                    "stage": row.get::<_, String>(1)?,
                    "name": row.get::<_, String>(2)?,
                    "kind": row.get::<_, String>(3)?,
                    "path": row.get::<_, String>(4)?,
                    "bytes": row.get::<_, i64>(5)?,
                    "files": row.get::<_, i64>(6)?,
                    "sha256": row.get::<_, String>(7)?,
                    "createdAt": row.get::<_, f64>(8)?,
                }))
            })
            .ok()
            .map(|rows| rows.flatten().collect())
        })
        .unwrap_or_default();
    payload["stages"] = json!(stages);
    payload["artifacts"] = json!(artifacts);
    Some(payload)
}

fn deployments_list(conn: &Connection) -> Vec<Value> {
    conn.prepare(
        "SELECT id, run_id, environment, strategy, target, status, previous, detail, kind, started_at, finished_at \
         FROM devops_deployments ORDER BY started_at DESC LIMIT 30",
    )
    .ok()
    .and_then(|mut stmt| {
        stmt.query_map([], |row| {
            Ok(json!({
                "id": row.get::<_, String>(0)?,
                "run": row.get::<_, String>(1)?,
                "environment": row.get::<_, String>(2)?,
                "strategy": row.get::<_, String>(3)?,
                "target": row.get::<_, String>(4)?,
                "status": row.get::<_, String>(5)?,
                "previous": row.get::<_, String>(6)?,
                "detail": row.get::<_, String>(7)?,
                "kind": row.get::<_, String>(8)?,
                "startedAt": row.get::<_, f64>(9)?,
                "finishedAt": row.get::<_, Option<f64>>(10)?,
                "rollbackAvailable": !row.get::<_, String>(6)?.is_empty(),
            }))
        })
        .ok()
        .map(|rows| rows.flatten().collect())
    })
    .unwrap_or_default()
}

fn incidents_list(conn: &Connection) -> Vec<Value> {
    conn.prepare(
        "SELECT id, environment, target, severity, status, title, evidence, analysis, actions, created_at, resolved_at \
         FROM devops_incidents ORDER BY created_at DESC LIMIT 30",
    )
    .ok()
    .and_then(|mut stmt| {
        stmt.query_map([], |row| {
            let actions: String = row.get(8)?;
            Ok(json!({
                "id": row.get::<_, String>(0)?,
                "environment": row.get::<_, String>(1)?,
                "target": row.get::<_, String>(2)?,
                "severity": row.get::<_, String>(3)?,
                "status": row.get::<_, String>(4)?,
                "title": row.get::<_, String>(5)?,
                "evidence": row.get::<_, String>(6)?,
                "analysis": row.get::<_, String>(7)?,
                "actions": serde_json::from_str::<Value>(&actions).unwrap_or(Value::Null),
                "createdAt": row.get::<_, f64>(9)?,
                "resolvedAt": row.get::<_, Option<f64>>(10)?,
            }))
        })
        .ok()
        .map(|rows| rows.flatten().collect())
    })
    .unwrap_or_default()
}

fn report(state: &AppState) -> Value {
    let Ok(conn) = db(state) else {
        return json!({ "ok": false, "error": "Database error." });
    };
    let mut runs: Vec<Value> = Vec::new();
    if let Ok(mut stmt) = conn.prepare(
        "SELECT id, pipeline, name, environment, trigger, status, git_commit, summary, started_at, finished_at \
         FROM devops_runs ORDER BY started_at DESC LIMIT 15",
    ) {
        if let Ok(rows) = stmt.query_map([], |row| {
            Ok(json!({
                "id": row.get::<_, String>(0)?,
                "pipeline": row.get::<_, String>(1)?,
                "name": row.get::<_, String>(2)?,
                "environment": row.get::<_, String>(3)?,
                "trigger": row.get::<_, String>(4)?,
                "status": row.get::<_, String>(5)?,
                "commit": row.get::<_, String>(6)?,
                "summary": row.get::<_, String>(7)?,
                "startedAt": row.get::<_, f64>(8)?,
                "finishedAt": row.get::<_, Option<f64>>(9)?,
            }))
        }) {
            runs = rows.flatten().collect();
        }
    }
    let health: Vec<Value> = conn
        .prepare("SELECT environment, target, status, http_status, latency_ms, detail, checked_at FROM devops_health ORDER BY checked_at DESC LIMIT 20")
        .ok()
        .and_then(|mut stmt| {
            stmt.query_map([], |row| {
                Ok(json!({
                    "environment": row.get::<_, String>(0)?,
                    "target": row.get::<_, String>(1)?,
                    "status": row.get::<_, String>(2)?,
                    "httpStatus": row.get::<_, Option<i64>>(3)?,
                    "latencyMs": row.get::<_, Option<f64>>(4)?,
                    "detail": row.get::<_, String>(5)?,
                    "checkedAt": row.get::<_, f64>(6)?,
                }))
            })
            .ok()
            .map(|rows| rows.flatten().collect())
        })
        .unwrap_or_default();
    let environments: Vec<Value> = default_environments()
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|mut entry| {
            let name = entry["name"].as_str().unwrap_or("").to_string();
            if let Ok(stored) = env_config(state, &name) {
                entry["config"] = stored.clone();
                entry["kind"] = stored
                    .get("kind")
                    .cloned()
                    .unwrap_or_else(|| entry["kind"].clone());
                let (errors, warnings) = validate_environment(state, &name, &stored);
                entry["errors"] = json!(errors);
                entry["warnings"] = json!(warnings);
            }
            entry
        })
        .collect();
    let quality = crate::quality::status_of(state)
        .map(|(status, score, confirmed)| json!({ "status": status, "score": score, "confirmed": confirmed }));
    let release = release_prepare(state).ok();
    let audit_rows: Vec<Value> = conn
        .prepare("SELECT action, detail, approved, created_at FROM devops_audit ORDER BY seq DESC LIMIT 20")
        .ok()
        .and_then(|mut stmt| {
            stmt.query_map([], |row| {
                Ok(json!({
                    "action": row.get::<_, String>(0)?,
                    "detail": row.get::<_, String>(1)?,
                    "approved": row.get::<_, i64>(2)? != 0,
                    "at": row.get::<_, f64>(3)?,
                }))
            })
            .ok()
            .map(|rows| rows.flatten().collect())
        })
        .unwrap_or_default();
    json!({
        "ok": true,
        "templates": templates(),
        "pipelines": pipeline_list(&conn),
        "runs": runs,
        "deployments": deployments_list(&conn),
        "environments": environments,
        "health": health,
        "incidents": incidents_list(&conn),
        "containers": container_report(state),
        "iac": iac_report(state),
        "ci": ci_report(state),
        "quality": quality,
        "release": release,
        "audit": audit_rows,
        "tools": tools(),
        "unavailable": [
            "cloud provider deployment (no AWS, Azure, GCP or Cloudflare credential or CLI is configured; nothing is faked)",
            "remote server deployment (no host and key are configured)",
            "blue-green and canary strategies (the local target replaces a directory and a single container is recreated; only recreate is advertised)",
            "configuration drift detection (it needs provider state, which is not configured)",
            "line-level performance and error-rate monitoring (only HTTP health probes are recorded)",
            "automatic rollback (rollback is offered with approval, never run unattended)"
        ],
    })
}

async fn tick(state: &AppState) {
    let Ok(conn) = db(state) else { return };
    let due: Vec<(String, String)> = conn
        .prepare("SELECT pipeline, environment FROM devops_schedules WHERE enabled=1 AND approved=1 AND next_at<=?1")
        .ok()
        .and_then(|mut stmt| {
            stmt.query_map([now()], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .ok()
            .map(|rows| rows.flatten().collect())
        })
        .unwrap_or_default();
    for (pipeline, environment) in due {
        let definition = conn
            .query_row(
                "SELECT definition FROM devops_pipelines WHERE id=?1",
                [&pipeline],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .ok()
            .flatten()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .or_else(|| definition_of(&pipeline));
        let Some(definition) = definition else {
            continue;
        };
        let every: i64 = conn
            .query_row(
                "SELECT every_minutes FROM devops_schedules WHERE pipeline=?1",
                [&pipeline],
                |row| row.get(0),
            )
            .unwrap_or(30);
        let _ = conn.execute(
            "UPDATE devops_schedules SET next_at=?2, last_run=?3 WHERE pipeline=?1",
            params![pipeline, now() + (every.max(5) as f64) * 60.0, now()],
        );
        if state.workspace.root().is_err() {
            continue;
        }
        if let Ok((run, _)) = start_run_row(
            state,
            &pipeline,
            &definition,
            &environment,
            "schedule",
            true,
            "",
        ) {
            let _ = spawn_run(state, &run);
            audit(&conn, "schedule-run", &format!("{pipeline} -> {run}"), true);
        }
    }
}

/// Start the periodic scheduler once. The loop only ever runs schedules a
/// person approved; a due pipeline whose workspace is closed is skipped.
pub(crate) fn start_scheduler(state: AppState) {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(60));
        loop {
            interval.tick().await;
            tick(&state).await;
        }
    });
}

// ---------------------------------------------------------------- routes

#[derive(serde::Deserialize)]
struct CompareQuery {
    #[serde(default)]
    left: String,
    #[serde(default)]
    right: String,
}

fn guard_command(state: &AppState, detail: &str) -> Result<(), String> {
    if let Some(response) = crate::permissions::guard_user(
        state,
        crate::permissions::Action::Command,
        "devops pipeline",
        "",
        true,
        detail,
    ) {
        let _ = response;
        return Err("A permission rule refuses pipeline commands.".to_string());
    }
    Ok(())
}

fn require_approval(input: &Value, what: &str) -> Result<(), String> {
    if input
        .get("approve")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        Ok(())
    } else {
        Err(format!(
            "{what} changes state: send {{\"approve\": true}}. Nothing here runs unapproved."
        ))
    }
}

async fn list_pipelines_route(State(state): State<AppState>) -> Response {
    let Ok(conn) = db(&state) else {
        return crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database error.");
    };
    Json(json!({
        "pipelines": pipeline_list(&conn),
        "templates": templates(),
    }))
    .into_response()
}

async fn save_pipeline(State(state): State<AppState>, Json(input): Json<Value>) -> Response {
    let name = input
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if name.is_empty() {
        return bad("Name the pipeline.");
    }
    let definition = match input.get("definition") {
        Some(definition) => definition.clone(),
        None => {
            let template = input.get("template").and_then(Value::as_str).unwrap_or("");
            match definition_of(template) {
                Some(definition) => definition,
                None => return bad("Send a definition or the id of one of the templates."),
            }
        }
    };
    if let Err(error) = parse_definition(&definition) {
        return bad(error);
    }
    let id = input
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.trim().is_empty())
        .map(|id| sanitize(id.trim()))
        .unwrap_or_else(|| format!("pipeline-{}", uuid::Uuid::new_v4().simple()));
    let Ok(conn) = db(&state) else {
        return crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database error.");
    };
    let mut stored = definition.clone();
    stored["name"] = json!(name);
    let result = conn.execute(
        "INSERT INTO devops_pipelines(id, name, definition, created_at, updated_at) VALUES(?1,?2,?3,?4,?5) \
         ON CONFLICT(id) DO UPDATE SET name=excluded.name, definition=excluded.definition, updated_at=excluded.updated_at",
        params![id, name, stored.to_string(), now(), now()],
    );
    match result {
        Ok(_) => {
            audit(&conn, "pipeline-saved", &format!("{id} ({name})"), false);
            Json(json!({ "ok": true, "id": id, "pipeline": { "id": id, "name": name, "definition": stored } }))
                .into_response()
        }
        Err(error) => crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()),
    }
}

async fn delete_pipeline(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let Ok(conn) = db(&state) else {
        return crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database error.");
    };
    match conn.execute("DELETE FROM devops_pipelines WHERE id=?1", [&id]) {
        Ok(0) => crate::json_error(StatusCode::NOT_FOUND, "No such pipeline."),
        Ok(_) => {
            audit(&conn, "pipeline-deleted", &id, false);
            Json(json!({ "ok": true, "id": id })).into_response()
        }
        Err(error) => crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()),
    }
}

async fn run_pipeline(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(input): Json<Value>,
) -> Response {
    if let Err(error) = require_approval(&input, "Running a pipeline") {
        return crate::json_error(StatusCode::CONFLICT, error);
    }
    if let Err(error) = guard_command(&state, "run a pipeline") {
        return crate::json_error(StatusCode::CONFLICT, error);
    }
    let Ok(conn) = db(&state) else {
        return crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database error.");
    };
    let definition = conn
        .query_row(
            "SELECT definition FROM devops_pipelines WHERE id=?1",
            [&id],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .ok()
        .flatten()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .or_else(|| definition_of(&id));
    let Some(definition) = definition else {
        return crate::json_error(StatusCode::NOT_FOUND, "No such pipeline or template.");
    };
    if let Err(error) = parse_definition(&definition) {
        return bad(error);
    }
    let environment = input
        .get("environment")
        .and_then(Value::as_str)
        .unwrap_or("development")
        .to_string();
    match start_run_row(&state, &id, &definition, &environment, "manual", true, "") {
        Ok((run, _)) => {
            if let Err(error) = spawn_run(&state, &run) {
                return crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, error);
            }
            let payload = run_json(&conn, &run).unwrap_or(Value::Null);
            Json(json!({ "ok": true, "run": payload })).into_response()
        }
        Err(error) => crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, error),
    }
}

async fn list_runs(State(state): State<AppState>) -> Response {
    let Ok(conn) = db(&state) else {
        return crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database error.");
    };
    let runs: Vec<Value> = conn
        .prepare("SELECT id FROM devops_runs ORDER BY started_at DESC LIMIT 30")
        .ok()
        .and_then(|mut stmt| {
            stmt.query_map([], |row| row.get::<_, String>(0))
                .ok()
                .map(|rows| rows.flatten().collect::<Vec<String>>())
        })
        .unwrap_or_default()
        .into_iter()
        .filter_map(|id| run_json(&conn, &id))
        .collect();
    Json(json!({ "runs": runs })).into_response()
}

async fn get_run(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let Ok(conn) = db(&state) else {
        return crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database error.");
    };
    match run_json(&conn, &id) {
        Some(run) => Json(json!({ "run": run })).into_response(),
        None => crate::json_error(StatusCode::NOT_FOUND, "No such run."),
    }
}

async fn cancel_run(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let Ok(conn) = db(&state) else {
        return crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database error.");
    };
    let status: Option<String> = conn
        .query_row("SELECT status FROM devops_runs WHERE id=?1", [&id], |row| {
            row.get(0)
        })
        .optional()
        .ok()
        .flatten();
    match status.as_deref() {
        None => return crate::json_error(StatusCode::NOT_FOUND, "No such run."),
        Some("succeeded") | Some("failed") | Some("cancelled") => {
            return bad("That run already finished; there is nothing to cancel.")
        }
        Some(_) => {}
    }
    conn.execute(
        "UPDATE devops_runs SET status='cancelled', summary='Cancelled by request.', finished_at=?2 WHERE id=?1",
        params![id, now()],
    )
    .ok();
    conn.execute(
        "UPDATE devops_stages SET status='cancelled', finished_at=?2 WHERE run_id=?1 AND status IN ('queued','running')",
        params![id, now()],
    )
    .ok();
    if let Ok(mut active) = active_runs().lock() {
        if let Some(handle) = active.remove(&id) {
            handle.abort();
        }
    }
    audit(&conn, "run-cancelled", &id, false);
    Json(json!({ "ok": true, "run": run_json(&conn, &id).unwrap_or(Value::Null) })).into_response()
}

async fn retry_run(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let Ok(conn) = db(&state) else {
        return crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database error.");
    };
    let row: Option<(String, String, String)> = conn
        .query_row(
            "SELECT pipeline, definition, environment FROM devops_runs WHERE id=?1",
            [&id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        )
        .optional()
        .ok()
        .flatten();
    let Some((pipeline, definition, environment)) = row else {
        return crate::json_error(StatusCode::NOT_FOUND, "No such run.");
    };
    if let Err(error) = guard_command(&state, "retry a pipeline") {
        return crate::json_error(StatusCode::CONFLICT, error);
    }
    let definition: Value = serde_json::from_str(&definition).unwrap_or(Value::Null);
    match start_run_row(
        &state,
        &pipeline,
        &definition,
        &environment,
        "retry",
        true,
        &id,
    ) {
        Ok((run, _)) => {
            if let Err(error) = spawn_run(&state, &run) {
                return crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, error);
            }
            Json(json!({ "ok": true, "run": run_json(&conn, &run).unwrap_or(Value::Null) }))
                .into_response()
        }
        Err(error) => crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, error),
    }
}

fn verify_artifact(conn: &Connection, id: &str) -> Result<Value, String> {
    let row: Option<(String, String, String, String)> = conn
        .query_row(
            "SELECT path, sha256, kind, name FROM devops_artifacts WHERE id=?1",
            [id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            },
        )
        .optional()
        .map_err(|error| error.to_string())?;
    let Some((path, expected, kind, name)) = row else {
        return Err("No such artifact.".to_string());
    };
    let path = PathBuf::from(&path);
    if !path.exists() {
        return Ok(json!({
            "id": id, "name": name, "verified": false,
            "expected": expected,
            "detail": "The stored artifact is missing from disk."
        }));
    }
    let computed = if kind == "file" {
        sha256_file(&path)?
    } else {
        let files: Vec<(String, PathBuf)> = walk_files(&path, ARTIFACT_MAX_FILES)?
            .into_iter()
            .map(|file| {
                let relative = file
                    .strip_prefix(&path)
                    .map(|value| value.to_string_lossy().to_string())
                    .unwrap_or_default();
                (relative, file)
            })
            .collect();
        tree_digest(&files)?
    };
    Ok(json!({
        "id": id,
        "name": name,
        "verified": computed == expected,
        "expected": expected,
        "computed": computed,
        "detail": if computed == expected {
            "The bytes on disk still match the recorded digest."
        } else {
            "The bytes on disk no longer match the recorded digest; the artifact changed after it was recorded."
        },
    }))
}

async fn verify_artifact_route(
    State(state): State<AppState>,
    Json(input): Json<Value>,
) -> Response {
    let id = input.get("id").and_then(Value::as_str).unwrap_or("");
    if id.is_empty() {
        return bad("Send the artifact id to verify.");
    }
    let Ok(conn) = db(&state) else {
        return crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database error.");
    };
    match verify_artifact(&conn, id) {
        Ok(value) => Json(value).into_response(),
        Err(error) => bad(error),
    }
}

async fn list_environments(State(state): State<AppState>) -> Response {
    Json(report(&state)["environments"].clone()).into_response()
}

async fn save_environment(State(state): State<AppState>, Json(input): Json<Value>) -> Response {
    let name = input
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if name.is_empty() {
        return bad("Name the environment.");
    }
    let mut config = input.get("config").cloned().unwrap_or_else(|| json!({}));
    if let Some(kind) = input.get("kind").and_then(Value::as_str) {
        config["kind"] = json!(kind);
    }
    let (errors, warnings) = validate_environment(&state, &name, &config);
    if !errors.is_empty() {
        return Json(json!({ "ok": false, "errors": errors, "warnings": warnings }))
            .into_response();
    }
    let Ok(conn) = db(&state) else {
        return crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database error.");
    };
    let kind = config
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("local");
    match conn.execute(
        "INSERT INTO devops_environments(name, kind, config, updated_at) VALUES(?1,?2,?3,?4) \
         ON CONFLICT(name) DO UPDATE SET kind=excluded.kind, config=excluded.config, updated_at=excluded.updated_at",
        params![name, kind, config.to_string(), now()],
    ) {
        Ok(_) => {
            audit(&conn, "environment-saved", &name, false);
            Json(json!({ "ok": true, "name": name, "config": config, "warnings": warnings }))
                .into_response()
        }
        Err(error) => crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()),
    }
}

async fn validate_environment_route(
    State(state): State<AppState>,
    Json(input): Json<Value>,
) -> Response {
    let name = input
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("development");
    let config = input
        .get("config")
        .cloned()
        .unwrap_or_else(|| env_config(&state, name).unwrap_or(Value::Null));
    let (errors, warnings) = validate_environment(&state, name, &config);
    Json(
        json!({ "name": name, "valid": errors.is_empty(), "errors": errors, "warnings": warnings }),
    )
    .into_response()
}

async fn compare_environments(
    State(state): State<AppState>,
    Query(query): Query<CompareQuery>,
) -> Response {
    if query.left.is_empty() || query.right.is_empty() {
        return bad("Name both environments: ?left=development&right=staging.");
    }
    let left = match env_config(&state, &query.left) {
        Ok(config) => config,
        Err(error) => return bad(error),
    };
    let right = match env_config(&state, &query.right) {
        Ok(config) => config,
        Err(error) => return bad(error),
    };
    let mut differences: Vec<Value> = Vec::new();
    for key in ["targetDir", "healthUrl", "kind"] {
        let left_value = left.get(key).cloned().unwrap_or(Value::Null);
        let right_value = right.get(key).cloned().unwrap_or(Value::Null);
        if left_value != right_value {
            differences.push(json!({
                "key": key, "left": left_value, "right": right_value
            }));
        }
    }
    let names = |config: &Value| -> Vec<String> {
        config
            .get("variables")
            .and_then(Value::as_array)
            .map(|rows| {
                rows.iter()
                    .filter_map(|row| row.get("name").and_then(Value::as_str))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    };
    let left_names = names(&left);
    let right_names = names(&right);
    for name in &left_names {
        if !right_names.contains(name) {
            differences.push(
                json!({ "key": format!("variable {name}"), "left": "present", "right": "absent" }),
            );
        }
    }
    for name in &right_names {
        if !left_names.contains(name) {
            differences.push(
                json!({ "key": format!("variable {name}"), "left": "absent", "right": "present" }),
            );
        }
    }
    let (left_errors, _) = validate_environment(&state, &query.left, &left);
    let (right_errors, _) = validate_environment(&state, &query.right, &right);
    Json(json!({
        "left": query.left,
        "right": query.right,
        "differences": differences,
        "valid": { "left": left_errors.is_empty(), "right": right_errors.is_empty() },
        "note": "Only configuration is compared. Keychain values are referenced by name and never read into this report.",
    }))
    .into_response()
}

async fn deploy_route(State(state): State<AppState>, Json(input): Json<Value>) -> Response {
    if let Err(error) = require_approval(&input, "A deployment") {
        return crate::json_error(StatusCode::CONFLICT, error);
    }
    let run = input.get("run").and_then(Value::as_str).unwrap_or("");
    let environment = input
        .get("environment")
        .and_then(Value::as_str)
        .unwrap_or("development");
    if run.is_empty() {
        return bad("Send the run whose artifacts should be deployed.");
    }
    match deploy_run(&state, run, environment, true, "manual").await {
        Ok(value) => Json(json!({ "ok": true, "deployment": value })).into_response(),
        Err(error) => crate::json_error(StatusCode::BAD_REQUEST, error),
    }
}

async fn deployments_route(State(state): State<AppState>) -> Response {
    let Ok(conn) = db(&state) else {
        return crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database error.");
    };
    Json(json!({
        "deployments": deployments_list(&conn),
        "strategies": {
            "supported": ["recreate"],
            "unavailable": [
                "rolling (the local target is one directory)",
                "blue-green (it needs a second live target and a router)",
                "canary (it needs traffic splitting)"
            ]
        }
    }))
    .into_response()
}

fn rollback_deployment(state: &AppState, id: &str, approved: bool) -> Result<Value, String> {
    if !approved {
        return Err("A rollback moves directories: approve it explicitly.".to_string());
    }
    let conn = db(state)?;
    let row: Option<(String, String, String, String)> = conn
        .query_row(
            "SELECT target, previous, environment, status FROM devops_deployments WHERE id=?1",
            [id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            },
        )
        .optional()
        .ok()
        .flatten();
    let Some((target, previous, environment, status)) = row else {
        return Err("No such deployment.".to_string());
    };
    if status != "succeeded" && status != "failed" {
        return Err("Only a finished deployment has a rollback point.".to_string());
    }
    if previous.is_empty() || !PathBuf::from(&previous).exists() {
        return Err(
            "This deployment kept no previous tree, so there is nothing to restore.".to_string(),
        );
    }
    let target_path = PathBuf::from(&target);
    let previous_path = PathBuf::from(&previous);
    let failed_path = target_path
        .parent()
        .map(|parent| parent.join(format!(".saarthi-rolled-{id}")))
        .unwrap_or_else(|| previous_path.with_extension("rolled"));
    let _ = fs::remove_dir_all(&failed_path);
    if target_path.exists() {
        fs::rename(&target_path, &failed_path)
            .map_err(|error| format!("The current tree could not be moved aside: {error}"))?;
    }
    if let Err(error) = fs::rename(&previous_path, &target_path) {
        let _ = fs::rename(&failed_path, &target_path);
        return Err(format!("The previous tree could not be restored: {error}"));
    }
    let files: Vec<(String, PathBuf)> = walk_files(&target_path, ARTIFACT_MAX_FILES)
        .unwrap_or_default()
        .into_iter()
        .map(|file| {
            let relative = file
                .strip_prefix(&target_path)
                .map(|value| value.to_string_lossy().to_string())
                .unwrap_or_default();
            (relative, file)
        })
        .collect();
    let digest = tree_digest(&files).unwrap_or_default();
    let new_id = format!("deploy-{}", uuid::Uuid::new_v4().simple());
    let detail = "Rolled back files only. Database migrations, external services and data written after the deployment are not reverted.";
    conn.execute(
        "INSERT INTO devops_deployments(id, run_id, environment, strategy, target, status, previous, detail, approved, kind, started_at, finished_at) \
         VALUES(?1,'',?2,'recreate',?3,'succeeded',?4,?5,1,'rollback',?6,?6)",
        params![new_id, environment, target, failed_path.to_string_lossy(), detail, now()],
    )
    .ok();
    audit(&conn, "rollback", &format!("{environment} <- {id}"), true);
    Ok(json!({
        "ok": true,
        "deployment": new_id,
        "environment": environment,
        "target": target,
        "checksum": digest,
        "warning": detail,
    }))
}

async fn rollback_route(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(input): Json<Value>,
) -> Response {
    let approved = input
        .get("approve")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    match rollback_deployment(&state, &id, approved) {
        Ok(value) => Json(value).into_response(),
        Err(error) => {
            let status = if approved {
                StatusCode::BAD_REQUEST
            } else {
                StatusCode::CONFLICT
            };
            crate::json_error(status, error)
        }
    }
}

async fn health_route(State(state): State<AppState>) -> Response {
    let Ok(conn) = db(&state) else {
        return crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database error.");
    };
    let rows: Vec<Value> = conn
        .prepare("SELECT deployment, environment, target, status, http_status, latency_ms, detail, checked_at FROM devops_health ORDER BY checked_at DESC LIMIT 50")
        .ok()
        .and_then(|mut stmt| {
            stmt.query_map([], |row| {
                Ok(json!({
                    "deployment": row.get::<_, String>(0)?,
                    "environment": row.get::<_, String>(1)?,
                    "target": row.get::<_, String>(2)?,
                    "status": row.get::<_, String>(3)?,
                    "httpStatus": row.get::<_, Option<i64>>(4)?,
                    "latencyMs": row.get::<_, Option<f64>>(5)?,
                    "detail": row.get::<_, String>(6)?,
                    "checkedAt": row.get::<_, f64>(7)?,
                }))
            })
            .ok()
            .map(|rows| rows.flatten().collect())
        })
        .unwrap_or_default();
    Json(json!({ "health": rows })).into_response()
}

async fn health_check(State(state): State<AppState>, Json(input): Json<Value>) -> Response {
    let Ok(conn) = db(&state) else {
        return crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database error.");
    };
    let deployment = input
        .get("deployment")
        .and_then(Value::as_str)
        .unwrap_or("");
    let mut environment = input
        .get("environment")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let mut target = String::new();
    if !deployment.is_empty() {
        if let Ok(Some((env, dir))) = conn
            .query_row(
                "SELECT environment, target FROM devops_deployments WHERE id=?1",
                [deployment],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()
        {
            environment = env;
            target = dir;
        }
    }
    let url = input
        .get("url")
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|url| !url.is_empty())
        .or_else(|| {
            env_config(&state, &environment)
                .ok()
                .and_then(|config| {
                    config
                        .get("healthUrl")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .filter(|url| !url.is_empty())
        });
    let Some(url) = url else {
        return bad("No health URL is configured for that environment and none was sent.");
    };
    match http_health(&state, &url).await {
        Ok((status, latency, detail)) => {
            conn.execute(
                "INSERT INTO devops_health(deployment, environment, target, status, latency_ms, detail, checked_at) \
                 VALUES(?1,?2,?3,?4,?5,?6,?7)",
                params![deployment, environment, target, status, latency, detail, now()],
            )
            .ok();
            let mut incident = Value::Null;
            if status != "healthy" {
                if let Ok(id) = raise_incident(
                    &state,
                    &environment,
                    if target.is_empty() { &url } else { &target },
                    &detail,
                    "Health probe failed",
                ) {
                    incident = json!(id);
                }
            }
            Json(json!({
                "ok": true,
                "status": status,
                "latencyMs": latency,
                "detail": detail,
                "incident": incident,
            }))
            .into_response()
        }
        Err(error) => bad(error),
    }
}

async fn incidents_route(State(state): State<AppState>) -> Response {
    let Ok(conn) = db(&state) else {
        return crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database error.");
    };
    Json(json!({ "incidents": incidents_list(&conn) })).into_response()
}

async fn incident_create(State(state): State<AppState>, Json(input): Json<Value>) -> Response {
    let evidence = input
        .get("evidence")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if evidence.is_empty() {
        return bad("Send the evidence (a log excerpt or a health detail) the incident is about.");
    }
    let environment = input
        .get("environment")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let target = input
        .get("target")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let title = input
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("Operational failure")
        .to_string();
    let severity = input
        .get("severity")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| {
            classify_incident(&format!("{title} {evidence}"))
                .0
                .to_string()
        });
    let (_, causes) = classify_incident(&format!("{title} {evidence}"));
    let Ok(conn) = db(&state) else {
        return crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database error.");
    };
    let id = format!("incident-{}", uuid::Uuid::new_v4().simple());
    match conn.execute(
        "INSERT INTO devops_incidents(id, environment, target, severity, status, title, evidence, analysis, actions, created_at) \
         VALUES(?1,?2,?3,?4,'open',?5,?6,?7,?8,?9)",
        params![
            id,
            environment,
            target,
            severity,
            title,
            evidence,
            causes.join(" "),
            json!([
                "Read the evidence before acting.",
                "Check related deployments and health probes for the same target.",
                "A restart or rollback is a separate, approved action."
            ])
            .to_string(),
            now()
        ],
    ) {
        Ok(_) => {
            audit(&conn, "incident-recorded", &format!("{severity} {title}"), false);
            Json(json!({ "ok": true, "id": id, "severity": severity, "analysis": causes }))
                .into_response()
        }
        Err(error) => crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()),
    }
}

async fn incident_resolve(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(input): Json<Value>,
) -> Response {
    let resolution = input
        .get("resolution")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if resolution.is_empty() {
        return bad("Say how the incident was resolved; an empty resolution teaches nothing.");
    }
    let Ok(conn) = db(&state) else {
        return crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database error.");
    };
    match conn.execute(
        "UPDATE devops_incidents SET status='resolved', resolved_at=?2, actions=?3 WHERE id=?1 AND status='open'",
        params![id, now(), json!({ "resolution": resolution }).to_string()],
    ) {
        Ok(0) => bad("No open incident with that id."),
        Ok(_) => {
            audit(&conn, "incident-resolved", &id, false);
            Json(json!({ "ok": true, "id": id })).into_response()
        }
        Err(error) => crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()),
    }
}

async fn containers_route(State(state): State<AppState>) -> Response {
    Json(container_report(&state)).into_response()
}

async fn containers_build(State(state): State<AppState>, Json(input): Json<Value>) -> Response {
    match container_build(&state, &input).await {
        Ok(value) => Json(value).into_response(),
        Err(error) => crate::json_error(StatusCode::BAD_REQUEST, error),
    }
}

async fn containers_query(State(state): State<AppState>, Json(input): Json<Value>) -> Response {
    let what = input
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or("inspect");
    match container_query(&state, &input, what).await {
        Ok(value) => Json(value).into_response(),
        Err(error) => crate::json_error(StatusCode::BAD_REQUEST, error),
    }
}

async fn containers_scan(State(state): State<AppState>, Json(input): Json<Value>) -> Response {
    match container_scan(&state, &input).await {
        Ok(value) => Json(value).into_response(),
        Err(error) => crate::json_error(StatusCode::BAD_REQUEST, error),
    }
}

async fn iac_route(State(state): State<AppState>) -> Response {
    Json(iac_report(&state)).into_response()
}

async fn iac_plan_route(State(state): State<AppState>, Json(input): Json<Value>) -> Response {
    match iac_plan(&state, &input).await {
        Ok(value) => Json(value).into_response(),
        Err(error) => crate::json_error(StatusCode::BAD_REQUEST, error),
    }
}

async fn release_route(State(state): State<AppState>) -> Response {
    match release_prepare(&state) {
        Ok(value) => Json(value).into_response(),
        Err(error) => crate::json_error(StatusCode::BAD_REQUEST, error),
    }
}

async fn ci_route(State(state): State<AppState>) -> Response {
    Json(ci_report(&state)).into_response()
}

async fn report_route(State(state): State<AppState>) -> Response {
    Json(report(&state)).into_response()
}

async fn audit_route(State(state): State<AppState>) -> Response {
    let Ok(conn) = db(&state) else {
        return crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database error.");
    };
    let rows: Vec<Value> = conn
        .prepare("SELECT action, detail, approved, created_at FROM devops_audit ORDER BY seq DESC LIMIT 100")
        .ok()
        .and_then(|mut stmt| {
            stmt.query_map([], |row| {
                Ok(json!({
                    "action": row.get::<_, String>(0)?,
                    "detail": row.get::<_, String>(1)?,
                    "approved": row.get::<_, i64>(2)? != 0,
                    "at": row.get::<_, f64>(3)?,
                }))
            })
            .ok()
            .map(|rows| rows.flatten().collect())
        })
        .unwrap_or_default();
    Json(json!({ "audit": rows })).into_response()
}

async fn schedules_route(State(state): State<AppState>) -> Response {
    let Ok(conn) = db(&state) else {
        return crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database error.");
    };
    let rows: Vec<Value> = conn
        .prepare("SELECT pipeline, every_minutes, environment, enabled, approved, next_at, last_run FROM devops_schedules ORDER BY pipeline")
        .ok()
        .and_then(|mut stmt| {
            stmt.query_map([], |row| {
                Ok(json!({
                    "pipeline": row.get::<_, String>(0)?,
                    "everyMinutes": row.get::<_, i64>(1)?,
                    "environment": row.get::<_, String>(2)?,
                    "enabled": row.get::<_, i64>(3)? != 0,
                    "approved": row.get::<_, i64>(4)? != 0,
                    "nextAt": row.get::<_, f64>(5)?,
                    "lastRun": row.get::<_, Option<f64>>(6)?,
                }))
            })
            .ok()
            .map(|rows| rows.flatten().collect())
        })
        .unwrap_or_default();
    Json(json!({
        "schedules": rows,
        "note": "A schedule runs at most once a minute, only while the app is open, and only when it was saved with approve: true.",
    }))
    .into_response()
}

async fn save_schedule(State(state): State<AppState>, Json(input): Json<Value>) -> Response {
    let pipeline = input
        .get("pipeline")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if pipeline.is_empty() {
        return bad("Name the pipeline to schedule.");
    }
    let every = input
        .get("everyMinutes")
        .and_then(Value::as_i64)
        .unwrap_or(60)
        .clamp(5, 10_080);
    let enabled = input
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if enabled {
        if let Err(error) = require_approval(&input, "Enabling a schedule") {
            return crate::json_error(StatusCode::CONFLICT, error);
        }
    }
    let environment = input
        .get("environment")
        .and_then(Value::as_str)
        .unwrap_or("development")
        .to_string();
    let Ok(conn) = db(&state) else {
        return crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database error.");
    };
    match conn.execute(
        "INSERT INTO devops_schedules(pipeline, every_minutes, environment, enabled, approved, next_at) \
         VALUES(?1,?2,?3,?4,?5,?6) \
         ON CONFLICT(pipeline) DO UPDATE SET every_minutes=excluded.every_minutes, environment=excluded.environment, \
         enabled=excluded.enabled, approved=excluded.approved, next_at=excluded.next_at",
        params![
            pipeline,
            every,
            environment,
            i64::from(enabled),
            i64::from(enabled),
            now() + (every as f64) * 60.0
        ],
    ) {
        Ok(_) => {
            audit(&conn, "schedule-saved", &format!("{pipeline} every {every}m"), enabled);
            Json(json!({ "ok": true, "pipeline": pipeline, "everyMinutes": every, "enabled": enabled }))
                .into_response()
        }
        Err(error) => crate::json_error(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()),
    }
}

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/devops/report", get(report_route))
        .route("/api/devops/pipelines", get(list_pipelines_route))
        .route("/api/devops/pipelines", post(save_pipeline))
        .route("/api/devops/pipelines/:id", post(run_pipeline))
        .route("/api/devops/pipelines/:id/delete", post(delete_pipeline))
        .route("/api/devops/runs", get(list_runs))
        .route("/api/devops/runs/:id", get(get_run))
        .route("/api/devops/runs/:id/cancel", post(cancel_run))
        .route("/api/devops/runs/:id/retry", post(retry_run))
        .route("/api/devops/artifacts/verify", post(verify_artifact_route))
        .route("/api/devops/environments", get(list_environments))
        .route("/api/devops/environments", post(save_environment))
        .route(
            "/api/devops/environments/validate",
            post(validate_environment_route),
        )
        .route(
            "/api/devops/environments/compare",
            get(compare_environments),
        )
        .route("/api/devops/deploy", post(deploy_route))
        .route("/api/devops/deployments", get(deployments_route))
        .route("/api/devops/deployments/:id/rollback", post(rollback_route))
        .route("/api/devops/health", get(health_route))
        .route("/api/devops/health/check", post(health_check))
        .route("/api/devops/incidents", get(incidents_route))
        .route("/api/devops/incidents", post(incident_create))
        .route("/api/devops/incidents/:id/resolve", post(incident_resolve))
        .route("/api/devops/containers", get(containers_route))
        .route("/api/devops/containers/build", post(containers_build))
        .route("/api/devops/containers/query", post(containers_query))
        .route("/api/devops/containers/scan", post(containers_scan))
        .route("/api/devops/iac", get(iac_route))
        .route("/api/devops/iac/plan", post(iac_plan_route))
        .route("/api/devops/release", get(release_route))
        .route("/api/devops/ci", get(ci_route))
        .route("/api/devops/audit", get(audit_route))
        .route("/api/devops/schedules", get(schedules_route))
        .route("/api/devops/schedules", post(save_schedule))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("saarthi-devops-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn fixture(name: &str) -> AppState {
        let dir = scratch(name);
        let state = AppState {
            config_path: dir.join("config.json"),
            database_path: dir.join("studio.db"),
            static_dir: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("static"),
            workspace: crate::workspace::WorkspaceStore::load(dir.join("workspace.json")),
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(2))
                .build()
                .unwrap(),
            terminal: crate::terminal::hub(),
            events: crate::events::Hub::new(),
            models_cache: Arc::new(Mutex::new(HashMap::new())),
        };
        crate::ensure_setup(&state).expect("setup");
        state
    }

    fn workspace(name: &str) -> (AppState, PathBuf) {
        let state = fixture(name);
        let root = state.database_path.parent().unwrap().join("workspace");
        fs::create_dir_all(&root).unwrap();
        state.workspace.open(root.to_str().unwrap()).unwrap();
        (state, root)
    }

    fn write(root: &FsPath, relative: &str, text: &str) {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, text).unwrap();
    }

    fn definition(stages: Value) -> Value {
        json!({ "name": "test", "stages": stages })
    }

    async fn run_definition(state: &AppState, definition: Value, environment: &str) -> Value {
        let (run, _) = start_run_row(state, "test", &definition, environment, "test", true, "")
            .expect("run row");
        execute(state.clone(), run.clone()).await;
        let conn = db(state).unwrap();
        run_json(&conn, &run).expect("run json")
    }

    fn save_environment(state: &AppState, name: &str, config: Value) {
        let conn = db(state).unwrap();
        conn.execute(
            "INSERT INTO devops_environments(name, kind, config, updated_at) VALUES(?1,'local',?2,?3)",
            params![name, config.to_string(), now()],
        )
        .unwrap();
    }

    #[test]
    fn a_definition_is_checked_before_a_run_exists() {
        let cycle = definition(json!([
            { "id": "a", "command": "true", "needs": ["b"] },
            { "id": "b", "command": "true", "needs": ["a"] }
        ]));
        assert!(parse_definition(&cycle).unwrap_err().contains("cycle"));
        let unknown = definition(json!([{ "id": "a", "kind": "deploy-now" }]));
        assert!(parse_definition(&unknown)
            .unwrap_err()
            .contains("unknown kind"));
        let missing = definition(json!([{ "id": "a", "command": "true", "needs": ["b"] }]));
        assert!(parse_definition(&missing)
            .unwrap_err()
            .contains("not in this pipeline"));
        let empty_artifact = definition(json!([{ "id": "a", "kind": "artifact" }]));
        assert!(parse_definition(&empty_artifact)
            .unwrap_err()
            .contains("paths"));
        assert!(parse_definition(&definition_of("verify").unwrap()).is_ok());
        for template in templates().as_array().cloned().unwrap_or_default() {
            assert!(
                parse_definition(&template["definition"]).is_ok(),
                "template {} must parse",
                template["id"]
            );
        }
    }

    #[tokio::test]
    async fn a_pipeline_runs_in_dependency_order_and_records_each_stage() {
        let (state, root) = workspace("pipeline-pass");
        let run = run_definition(
            &state,
            definition(json!([
                { "id": "one", "command": "true" },
                { "id": "two", "command": "true", "needs": ["one"] }
            ])),
            "development",
        )
        .await;
        assert_eq!(run["status"], json!("succeeded"), "{run}");
        let stages = run["stages"].as_array().unwrap();
        assert_eq!(stages.len(), 2);
        assert!(stages
            .iter()
            .all(|stage| stage["status"] == json!("passed")));
        assert!(stages.iter().all(|stage| stage["startedAt"].is_number()));
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn a_failed_stage_skips_the_stage_that_depends_on_it() {
        let (state, root) = workspace("pipeline-skip");
        let run = run_definition(
            &state,
            definition(json!([
                { "id": "bad", "command": "exit 7" },
                { "id": "after", "command": "true", "needs": ["bad"] }
            ])),
            "development",
        )
        .await;
        assert_eq!(run["status"], json!("failed"), "{run}");
        let stages = run["stages"].as_array().unwrap();
        let bad = stages
            .iter()
            .find(|stage| stage["id"] == json!("bad"))
            .unwrap();
        let after = stages
            .iter()
            .find(|stage| stage["id"] == json!("after"))
            .unwrap();
        assert_eq!(bad["status"], json!("failed"));
        assert_eq!(bad["exitCode"], json!(7));
        assert_eq!(after["status"], json!("skipped"));
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn an_optional_stage_failure_does_not_fail_the_run() {
        let (state, root) = workspace("pipeline-optional");
        let run = run_definition(
            &state,
            definition(json!([
                { "id": "extra", "command": "exit 3", "optional": true },
                { "id": "after", "command": "true", "needs": ["extra"] }
            ])),
            "development",
        )
        .await;
        assert_eq!(run["status"], json!("succeeded"), "{run}");
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn an_artifact_is_copied_and_its_digest_verifies_until_it_changes() {
        let (state, root) = workspace("artifact");
        write(&root, "dist/app.txt", "release-one");
        let run = run_definition(
            &state,
            definition(json!([
                { "id": "copy", "kind": "artifact", "name": "app", "paths": ["dist/app.txt"] }
            ])),
            "development",
        )
        .await;
        assert_eq!(run["status"], json!("succeeded"), "{run}");
        let artifact = &run["artifacts"][0];
        assert_eq!(artifact["kind"], json!("file"));
        assert_eq!(artifact["bytes"], json!(11));
        let conn = db(&state).unwrap();
        let id = artifact["id"].as_str().unwrap();
        let first = verify_artifact(&conn, id).unwrap();
        assert_eq!(first["verified"], json!(true), "{first}");
        fs::write(artifact["path"].as_str().unwrap(), "tampered!!").unwrap();
        let second = verify_artifact(&conn, id).unwrap();
        assert_eq!(second["verified"], json!(false), "{second}");
        assert_ne!(second["computed"], second["expected"]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_environment_refuses_literal_credentials_and_targets_outside_studio() {
        let (state, root) = workspace("env-validation");
        let bad = json!({
            "kind": "local",
            "targetDir": "/etc",
            "variables": [{ "name": "API_TOKEN", "value": "plain-text" }]
        });
        let (errors, _) = validate_environment(&state, "production", &bad);
        assert!(errors
            .iter()
            .any(|error| error.contains("inside the open workspace")));
        assert!(errors.iter().any(|error| error.contains("keychain")));
        let good = json!({
            "kind": "local",
            "targetDir": root.join("deploy").to_string_lossy(),
            "variables": [{ "name": "API_TOKEN", "secretRef": "api_token" }]
        });
        let (errors, warnings) = validate_environment(&state, "development", &good);
        assert!(errors.is_empty(), "{errors:?}");
        assert!(warnings.iter().any(|warning| warning.contains("keychain")));
        let remote = json!({ "kind": "aws" });
        let (errors, _) = validate_environment(&state, "production", &remote);
        assert!(errors.iter().any(|error| error.contains("not configured")));
        let _ = fs::remove_dir_all(&root);
    }

    async fn artifact_run(state: &AppState, root: &FsPath, content: &str) -> String {
        write(root, "dist/app.txt", content);
        let run = run_definition(
            state,
            definition(json!([
                { "id": "copy", "kind": "artifact", "name": "app", "paths": ["dist/app.txt"] }
            ])),
            "development",
        )
        .await;
        assert_eq!(run["status"], json!("succeeded"), "{run}");
        run["id"].as_str().unwrap().to_string()
    }

    #[tokio::test]
    async fn a_local_deploy_keeps_a_previous_tree_for_rollback() {
        let (state, root) = workspace("deploy-rollback");
        let target = root.join("live");
        save_environment(
            &state,
            "development",
            json!({
                "kind": "local",
                "targetDir": target.to_string_lossy(),
                "healthUrl": "",
                "variables": []
            }),
        );
        let first = artifact_run(&state, &root, "version-one").await;
        let deployment = deploy_run(&state, &first, "development", true, "test")
            .await
            .expect("first deploy");
        assert_eq!(deployment["status"], json!("succeeded"), "{deployment}");
        assert_eq!(
            fs::read_to_string(target.join("app")).unwrap_or_default(),
            "version-one"
        );
        assert_eq!(deployment["rollbackAvailable"], json!(false));

        let second = artifact_run(&state, &root, "version-two").await;
        let deployment = deploy_run(&state, &second, "development", true, "test")
            .await
            .expect("second deploy");
        assert_eq!(deployment["rollbackAvailable"], json!(true), "{deployment}");
        let path = target.join("app");
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "version-two",
            "the second deploy replaced the tree"
        );

        let rollback = rollback_deployment(&state, deployment["id"].as_str().unwrap(), true)
            .expect("rollback");
        assert_eq!(rollback["ok"], json!(true), "{rollback}");
        assert_eq!(fs::read_to_string(&path).unwrap(), "version-one");
        assert!(rollback["warning"]
            .as_str()
            .unwrap()
            .contains("Database migrations"));
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn a_deployment_without_approval_or_a_marker_is_refused() {
        let (state, root) = workspace("deploy-guard");
        let target = root.join("live");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("keep.txt"), "not studio's").unwrap();
        save_environment(
            &state,
            "development",
            json!({
                "kind": "local",
                "targetDir": target.to_string_lossy(),
                "healthUrl": "",
                "variables": []
            }),
        );
        let run = artifact_run(&state, &root, "v1").await;
        assert!(deploy_run(&state, &run, "development", false, "test")
            .await
            .is_err());
        let refused = deploy_run(&state, &run, "development", true, "test")
            .await
            .unwrap_err();
        assert!(refused.contains(".saarthi-deploy"), "{refused}");
        assert_eq!(
            fs::read_to_string(target.join("keep.txt")).unwrap(),
            "not studio's"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn incident_classification_matches_known_signatures_and_admits_ignorance() {
        assert_eq!(classify_incident("the process panicked").0, "critical");
        assert_eq!(
            classify_incident("connection refused by 127.0.0.1").0,
            "high"
        );
        assert_eq!(
            classify_incident("slow response, latency 900ms").0,
            "medium"
        );
        assert_eq!(classify_incident("everything is normal").0, "low");
        let (_, causes) = classify_incident("the request timed out");
        assert!(causes[0].contains("CPU"));
        let (_, causes) = classify_incident("something odd");
        assert!(causes[0].contains("No known failure signature"));
    }

    #[test]
    fn a_dockerfile_is_read_for_unpinned_bases_root_users_and_baked_secrets() {
        let (state, root) = workspace("container");
        write(
            &root,
            "Dockerfile",
            "FROM node:latest\nCOPY . .\nENV API_KEY=supersecret\nCMD [\"node\", \"server.js\"]\n",
        );
        let report = container_report(&state);
        let file = &report["dockerfiles"][0];
        assert_eq!(file["baseImage"], json!("node:latest"));
        let rules: Vec<&str> = file["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|finding| finding["rule"].as_str())
            .collect();
        assert!(rules.contains(&"base-image-tag"));
        assert!(rules.contains(&"broad-copy"));
        assert!(rules.contains(&"secret-in-image"));
        assert!(rules.contains(&"runs-as-root"));
        assert!(!report.to_string().contains("supersecret"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn infrastructure_files_are_inspected_without_parsing_them_as_yaml() {
        let (state, root) = workspace("iac");
        write(
            &root,
            "infra/main.tf",
            "resource \"aws_security_group\" \"open\" {\n  cidr_blocks = [\"0.0.0.0/0\"]\n  password = \"hunter2\"\n}\n",
        );
        write(
            &root,
            "k8s/deploy.yaml",
            "apiVersion: apps/v1\nkind: Deployment\nspec:\n  template:\n    spec:\n      containers:\n        - image: nginx:latest\n          securityContext:\n            privileged: true\n",
        );
        write(
            &root,
            "ansible/site.yml",
            "- hosts: all\n  become: true\n  tasks: []\n",
        );
        let report = iac_report(&state);
        let rules: Vec<&str> = report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|finding| finding["rule"].as_str())
            .collect();
        assert!(rules.contains(&"open-cidr"));
        assert!(rules.contains(&"literal-credential"));
        assert!(rules.contains(&"privileged-pod"));
        assert!(rules.contains(&"unpinned-image"));
        assert!(rules.contains(&"privilege-escalation"));
        assert_eq!(report["counts"]["terraform"], json!(1));
        assert_eq!(report["counts"]["kubernetes"], json!(1));
        assert_eq!(report["counts"]["ansible"], json!(1));
        assert!(!report.to_string().contains("hunter2"));
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn release_preparation_names_each_missing_input_instead_of_passing() {
        let (state, root) = workspace("release");
        write(
            &root,
            "app/Cargo.toml",
            "[package]\nname = \"demo\"\nversion = \"1.2.3\"\n",
        );
        write(&root, "CHANGELOG.md", "## 1.0.0\n");
        let value = release_prepare(&state).expect("prepare");
        assert_eq!(value["version"], json!("1.2.3"));
        assert_eq!(value["ready"], json!(false));
        let blockers = value["blockers"].as_array().unwrap();
        assert!(blockers
            .iter()
            .any(|blocker| blocker.as_str().unwrap().contains("## 1.2.3")));
        assert!(blockers
            .iter()
            .any(|blocker| blocker.as_str().unwrap().contains("artifact")));
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn a_cancelled_run_stops_before_its_next_stage() {
        let (state, root) = workspace("cancel");
        let value = definition(json!([
            { "id": "slow", "command": "sleep 2" },
            { "id": "never", "command": "true", "needs": ["slow"] }
        ]));
        let (run, _) =
            start_run_row(&state, "test", &value, "development", "test", true, "").unwrap();
        let conn = db(&state).unwrap();
        conn.execute(
            "UPDATE devops_runs SET status='cancelled' WHERE id=?1",
            [&run],
        )
        .unwrap();
        execute(state.clone(), run.clone()).await;
        let payload = run_json(&conn, &run).unwrap();
        assert_eq!(payload["status"], json!("cancelled"));
        assert!(payload["stages"]
            .as_array()
            .unwrap()
            .iter()
            .all(|stage| stage["status"] != json!("passed")));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_pipeline_command_cannot_escape_its_shell_string_into_arguments() {
        // The command is executed by `sh -c` only after an approval; this test
        // pins the quote boundary so a stage name can never become an argument.
        let directory = scratch("shell");
        let stage = Stage {
            id: "echo".to_string(),
            name: "echo".to_string(),
            kind: "command".to_string(),
            command: "printf '%s' \"one two\"".to_string(),
            paths: Vec::new(),
            needs: Vec::new(),
            environment: String::new(),
            when: "success".to_string(),
            timeout: 30,
            optional: false,
            requires_file: String::new(),
        };
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let (code, log, _) = runtime.block_on(run_stage_command(&directory, &stage));
        assert_eq!(code, Some(0));
        assert!(log.contains("one two"));
        let _ = fs::remove_dir_all(&directory);
    }

    async fn run_stage_command(root: &FsPath, stage: &Stage) -> (Option<i64>, String, String) {
        run_command_stage(root, &stage.command, stage.timeout).await
    }
}
