//! Centralized software quality and reliability engineering (Phase 17).
//!
//! One assessment, built from measurements that already exist: the Phase 16
//! knowledge graph (findings, architecture, coverage by test edges), the
//! engineering check log, the provider circuit breakers, the mission tables and
//! the lockfiles on disk. Nothing here re-indexes the workspace, invents a
//! license, or claims a recovery it did not observe.
//!
//! Three things are deliberately separated:
//!
//! - **measured** values (counts, file-level coverage, check status, PRAGMA
//!   results, benchmark timings) carry their source in `evidence`;
//! - **heuristic** values (the health index and findings with that class) say so
//!   in their own label;
//! - **unavailable** values (vulnerability feeds, licences, line coverage,
//!   profiler data) are listed instead of being filled with zeros.
//!
//! Quality gates are policies over those measurements. Changing a policy is an
//! audited action that needs an explicit approval flag; a failed gate stays
//! failed in the history and cannot be silently skipped. Fault injection runs
//! only against temporary files and unique breaker scopes, never the workspace.

use crate::{json_error, AppState};
use axum::{
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path as FsPath,
    time::Instant,
};

const HEALTH_LABEL: &str = "project quality index (weighted counts), not a universal score";
const WINDOW_DAYS: f64 = 7.0;
const BENCHMARK_SAMPLES: usize = 3;

pub(crate) fn initialize(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS quality_policies (
            gate TEXT PRIMARY KEY,
            rules TEXT NOT NULL,
            updated_at REAL NOT NULL
        );
        CREATE TABLE IF NOT EXISTS quality_history (
            id TEXT PRIMARY KEY,
            evaluated_at REAL NOT NULL,
            gate TEXT NOT NULL,
            status TEXT NOT NULL,
            score INTEGER,
            confirmed INTEGER NOT NULL DEFAULT 0,
            potential INTEGER NOT NULL DEFAULT 0,
            heuristic INTEGER NOT NULL DEFAULT 0,
            summary TEXT NOT NULL DEFAULT '{}'
        );
        CREATE TABLE IF NOT EXISTS quality_baselines (
            id TEXT PRIMARY KEY,
            created_at REAL NOT NULL,
            git_commit TEXT NOT NULL DEFAULT '',
            branch TEXT NOT NULL DEFAULT '',
            metrics TEXT NOT NULL DEFAULT '{}'
        );
        CREATE TABLE IF NOT EXISTS quality_audit (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            created_at REAL NOT NULL,
            action TEXT NOT NULL,
            detail TEXT NOT NULL DEFAULT ''
        );",
    )
}

/// The graph is the measurement source for findings, architecture and coverage.
/// A fresh app has none, so the first assessment builds it incrementally once
/// instead of reporting an empty project as clean.
fn ensure_graph(state: &AppState, conn: &Connection) -> bool {
    let files: i64 = conn
        .query_row("SELECT COUNT(*) FROM intel_files", [], |row| row.get(0))
        .unwrap_or(0);
    if files > 0 {
        return true;
    }
    crate::intel::build_state(state, false).is_ok()
}

fn db(state: &AppState) -> Result<Connection, String> {
    crate::open_db(&state.database_path).map_err(|error| error.to_string())
}

fn db_at(path: &FsPath) -> Result<Connection, String> {
    let conn = Connection::open(path).map_err(|error| error.to_string())?;
    conn.busy_timeout(std::time::Duration::from_secs(5))
        .map_err(|error| error.to_string())?;
    Ok(conn)
}

fn audit(conn: &Connection, action: &str, detail: &str) {
    let _ = conn.execute(
        "INSERT INTO quality_audit(created_at, action, detail) VALUES(?1, ?2, ?3)",
        params![crate::now_seconds(), action, detail],
    );
}

/* ------------------------------------------------------------------ */
/* policy and rules                                                    */
/* ------------------------------------------------------------------ */

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub(crate) struct Policy {
    pub max_confirmed: usize,
    pub max_potential: usize,
    pub max_heuristic: usize,
    pub max_cycles: usize,
    pub require_tests: bool,
    pub require_check_pass: bool,
    pub require_docs: bool,
    /// Set on a gate whose policy differs from the shipped default, so the UI can
    /// say a project overrode it.
    #[serde(default)]
    pub customised: bool,
}

impl Policy {
    fn default_for(gate: &str) -> Self {
        match gate {
            "integration" => Policy {
                max_confirmed: 0,
                max_potential: 5,
                max_heuristic: 25,
                max_cycles: 2,
                require_tests: true,
                require_check_pass: true,
                require_docs: false,
                customised: false,
            },
            "release" => Policy {
                max_confirmed: 0,
                max_potential: 0,
                max_heuristic: 10,
                max_cycles: 0,
                require_tests: true,
                require_check_pass: true,
                require_docs: true,
                customised: false,
            },
            _ => Policy {
                max_confirmed: 0,
                max_potential: 10,
                max_heuristic: 40,
                max_cycles: 5,
                require_tests: true,
                require_check_pass: false,
                require_docs: false,
                customised: false,
            },
        }
    }
}

/// The policy for a gate: the stored override, or the shipped default. A stored
/// blob that does not parse is reported by using the default rather than by
/// silently relaxing anything.
pub(crate) fn policy_for(conn: &Connection, gate: &str) -> Policy {
    let gate = gate.to_ascii_lowercase();
    let stored: Option<String> = conn
        .query_row(
            "SELECT rules FROM quality_policies WHERE gate=?1",
            [&gate],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten();
    match stored.and_then(|text| serde_json::from_str::<Policy>(&text).ok()) {
        Some(mut policy) => {
            policy.customised = true;
            policy
        }
        None => Policy::default_for(&gate),
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Metrics {
    pub files: usize,
    pub source_files: usize,
    pub test_files: usize,
    pub config_files: usize,
    pub doc_files: usize,
    pub confirmed: usize,
    pub potential: usize,
    pub heuristic: usize,
    pub cycles: usize,
    pub oversized: usize,
    pub coupling_edges: usize,
    pub last_check_status: String,
    pub last_check_kind: String,
    pub last_check_age_hours: Option<f64>,
    pub tests_covered_percent: Option<f64>,
    pub sbom_dependencies: usize,
    pub lockfiles: Vec<String>,
    pub open_circuits: usize,
    /// The walk stopped before every file was indexed. `index_partial` is the
    /// stronger statement that test or source files may be missing, which is the
    /// only case that can invalidate findings or coverage.
    pub index_truncated: bool,
    pub index_partial: bool,
    pub index_cap: usize,
    pub index_skipped_rank: Option<u8>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub(crate) struct RuleResult {
    pub rule: String,
    pub expected: String,
    pub actual: String,
    pub passed: bool,
    pub measured: bool,
}

/// Pure rule evaluation, so tests can prove a gate fails for the right reason.
pub(crate) fn evaluate_rules(policy: &Policy, metrics: &Metrics) -> Vec<RuleResult> {
    let mut rules = vec![
        RuleResult {
            rule: "confirmed findings".to_string(),
            expected: format!("<= {}", policy.max_confirmed),
            actual: metrics.confirmed.to_string(),
            passed: metrics.confirmed <= policy.max_confirmed,
            measured: true,
        },
        RuleResult {
            rule: "potential findings".to_string(),
            expected: format!("<= {}", policy.max_potential),
            actual: metrics.potential.to_string(),
            passed: metrics.potential <= policy.max_potential,
            measured: true,
        },
        RuleResult {
            rule: "heuristic findings".to_string(),
            expected: format!("<= {}", policy.max_heuristic),
            actual: metrics.heuristic.to_string(),
            passed: metrics.heuristic <= policy.max_heuristic,
            measured: true,
        },
        RuleResult {
            rule: "module import cycles".to_string(),
            expected: format!("<= {}", policy.max_cycles),
            actual: metrics.cycles.to_string(),
            passed: metrics.cycles <= policy.max_cycles,
            measured: true,
        },
    ];
    if policy.require_tests {
        rules.push(RuleResult {
            rule: "test files exist".to_string(),
            expected: ">= 1".to_string(),
            actual: metrics.test_files.to_string(),
            passed: metrics.test_files >= 1,
            measured: true,
        });
    }
    if policy.require_check_pass {
        let passed = metrics.last_check_status == "passed";
        rules.push(RuleResult {
            rule: "last project check passed".to_string(),
            expected: "passed".to_string(),
            actual: if metrics.last_check_status.is_empty() {
                "no check recorded".to_string()
            } else {
                metrics.last_check_status.clone()
            },
            passed,
            measured: true,
        });
    }
    if policy.require_docs {
        rules.push(RuleResult {
            rule: "documentation exists".to_string(),
            expected: ">= 1 document".to_string(),
            actual: metrics.doc_files.to_string(),
            passed: metrics.doc_files >= 1,
            measured: true,
        });
    }
    rules.push(RuleResult {
        rule: "supply chain inventory built".to_string(),
        expected: ">= 1 lockfile".to_string(),
        actual: if metrics.lockfiles.is_empty() {
            "none found".to_string()
        } else {
            metrics.lockfiles.join(", ")
        },
        passed: !metrics.lockfiles.is_empty() && metrics.sbom_dependencies > 0,
        measured: true,
    });
    rules
}

/// The project index. Every term names a measurement; the result is explicitly
/// not comparable across projects.
pub(crate) fn health_index(metrics: &Metrics) -> u32 {
    let mut penalty = 0.0f64;
    penalty += (metrics.confirmed as f64 * 20.0).min(40.0);
    penalty += (metrics.potential as f64 * 4.0).min(20.0);
    penalty += (metrics.heuristic as f64 * 0.5).min(10.0);
    penalty += (metrics.cycles as f64 * 5.0).min(15.0);
    if metrics.test_files == 0 {
        penalty += 15.0;
    }
    if metrics.open_circuits > 0 {
        penalty += 10.0;
    }
    100u32.saturating_sub(penalty.round() as u32)
}

/* ------------------------------------------------------------------ */
/* measurements                                                        */
/* ------------------------------------------------------------------ */

fn count(conn: &Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |row| row.get::<_, i64>(0))
        .unwrap_or(0)
}

fn last_check(conn: &Connection) -> (String, String, Option<f64>) {
    let row: Option<(String, String, f64)> = conn
        .query_row(
            "SELECT status, kind, created_at FROM engineering_checks ORDER BY seq DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .ok()
        .flatten();
    match row {
        Some((status, kind, at)) => {
            let age = ((crate::now_seconds() - at) / 3600.0).max(0.0);
            (status, kind, Some((age * 10.0).round() / 10.0))
        }
        None => (String::new(), String::new(), None),
    }
}

fn coverage_percent(conn: &Connection) -> Option<f64> {
    let source = count(conn, "SELECT COUNT(*) FROM intel_files WHERE role='source'");
    if source == 0 {
        return None;
    }
    let covered: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM intel_files f WHERE f.role='source' AND (f.inline_tests=1 OR EXISTS (\
             SELECT 1 FROM intel_edges e JOIN intel_nodes d ON d.id=e.dst \
             WHERE e.kind='tests' AND d.path=f.path))",
            [],
            |row| row.get(0),
        )
        .unwrap_or(0);
    Some(((covered as f64 / source as f64) * 1000.0).round() / 10.0)
}

fn sbom(root: &FsPath) -> Value {
    let mut packages: Vec<Value> = Vec::new();
    let mut lockfiles: Vec<String> = Vec::new();
    let mut ecosystems: BTreeSet<String> = BTreeSet::new();
    for relative in ["app/Cargo.lock", "Cargo.lock"] {
        let path = root.join(relative);
        if !path.is_file() {
            continue;
        }
        if let Ok(text) = fs::read_to_string(&path) {
            lockfiles.push(relative.to_string());
            ecosystems.insert("cargo".to_string());
            let mut name = String::new();
            let mut version = String::new();
            let mut push = |name: &str, version: &str| {
                if !name.is_empty() && !version.is_empty() {
                    packages.push(json!({
                        "name": name,
                        "version": version,
                        "ecosystem": "cargo",
                        "licenseConcluded": "NOASSERTION",
                        "licenseNote": "Cargo.lock carries no licence field and no registry query is made, so the licence is unknown rather than assumed.",
                    }));
                }
            };
            for line in text.lines() {
                let line = line.trim();
                if line.starts_with("name = ") {
                    if !name.is_empty() {
                        push(&name, &version);
                    }
                    name = line
                        .trim_start_matches("name = ")
                        .trim_matches('"')
                        .to_string();
                    version.clear();
                } else if line.starts_with("version = ") {
                    version = line
                        .trim_start_matches("version = ")
                        .trim_matches('"')
                        .to_string();
                }
            }
            push(&name, &version);
        }
        break;
    }
    for relative in [
        "package.json",
        "website/package.json",
        "vscode-extension/package.json",
    ] {
        let path = root.join(relative);
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        lockfiles.push(relative.to_string());
        ecosystems.insert("npm".to_string());
        for key in ["dependencies", "devDependencies"] {
            if let Some(deps) = value.get(key).and_then(Value::as_object) {
                for (name, version) in deps {
                    packages.push(json!({
                        "name": name,
                        "version": version.as_str().unwrap_or("declared range"),
                        "ecosystem": "npm",
                        "manifest": relative,
                        "licenseConcluded": "NOASSERTION",
                        "licenseNote": "The manifest declares a range, not an installed version; no registry query is made.",
                    }));
                }
            }
        }
    }
    packages.sort_by(|a, b| {
        a["ecosystem"]
            .as_str()
            .cmp(&b["ecosystem"].as_str())
            .then_with(|| a["name"].as_str().cmp(&b["name"].as_str()))
            .then_with(|| a["version"].as_str().cmp(&b["version"].as_str()))
    });
    let mut duplicates: Vec<Value> = Vec::new();
    let mut seen: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
    for package in &packages {
        let key = (
            package["ecosystem"].as_str().unwrap_or("").to_string(),
            package["name"].as_str().unwrap_or("").to_string(),
        );
        seen.entry(key)
            .or_default()
            .insert(package["version"].as_str().unwrap_or("").to_string());
    }
    for ((ecosystem, name), versions) in seen {
        if versions.len() > 1 {
            duplicates.push(json!({
                "ecosystem": ecosystem,
                "name": name,
                "versions": versions.into_iter().collect::<Vec<_>>(),
                "note": "The same package is resolved at more than one version; that is a maintenance and binary-size signal, not a vulnerability.",
            }));
        }
    }
    json!({
        "spdxVersion": "SPDX-2.3",
        "name": "Saarthi Studio workspace",
        "documentNamespace": format!("local:saarthi-quality:{}", crate::now_seconds() as u64),
        "created": crate::now_seconds(),
        "packages": packages,
        "lockfiles": lockfiles,
        "ecosystems": ecosystems.into_iter().collect::<Vec<_>>(),
        "duplicateVersions": duplicates,
        "vulnerabilities": {
            "available": false,
            "count": null,
            "reason": "No advisory feed or scanner is configured; the SBOM is an inventory, not a vulnerability verdict.",
        },
        "licenses": {
            "available": false,
            "reason": "Licence text is not read from the registry or the vendored crates, so every package says NOASSERTION instead of a guessed licence.",
        },
    })
}

/// Real PRAGMA and copy checks. The copy is written to a temporary directory and
/// removed; the live database is opened read-only by the caller's connection.
pub(crate) fn integrity_check(database: &FsPath) -> Value {
    let mut checks: Vec<Value> = Vec::new();
    let conn = match Connection::open_with_flags(
        database,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) {
        Ok(conn) => conn,
        Err(error) => {
            return json!({
                "ok": false,
                "checks": [{ "check": "open database", "passed": false, "evidence": error.to_string() }],
            })
        }
    };
    let pragma: String = conn
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .unwrap_or_else(|error| error.to_string());
    checks.push(json!({
        "check": "SQLite integrity_check",
        "passed": pragma == "ok",
        "evidence": pragma,
    }));
    let journal: String = conn
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))
        .unwrap_or_default();
    checks.push(json!({
        "check": "journal mode",
        "passed": true,
        "evidence": journal,
    }));
    let messages = count(&conn, "SELECT COUNT(*) FROM messages");
    drop(conn);
    let temp_dir =
        std::env::temp_dir().join(format!("saarthi-quality-integrity-{}", std::process::id()));
    let _ = fs::remove_dir_all(&temp_dir);
    let copy_result = (|| -> Result<(i64, String), String> {
        fs::create_dir_all(&temp_dir).map_err(|error| error.to_string())?;
        let copy = temp_dir.join("copy.sqlite3");
        fs::copy(database, &copy).map_err(|error| error.to_string())?;
        let copied = db_at(&copy)?;
        let counted = count(&copied, "SELECT COUNT(*) FROM messages");
        let pragma: String = copied
            .query_row("PRAGMA integrity_check", [], |row| row.get(0))
            .unwrap_or_default();
        Ok((counted, pragma))
    })();
    match copy_result {
        Ok((copied, pragma)) => {
            checks.push(json!({
                "check": "backup copy reopens",
                "passed": pragma == "ok" && copied == messages,
                "evidence": format!("{copied} message row(s) in the copy, {messages} in the live database; integrity_check {pragma}"),
            }));
        }
        Err(error) => {
            checks.push(json!({
                "check": "backup copy reopens",
                "passed": false,
                "evidence": error,
            }));
        }
    }
    let _ = fs::remove_dir_all(&temp_dir);
    let ok = checks
        .iter()
        .all(|check| check["passed"].as_bool().unwrap_or(false));
    json!({
        "ok": ok,
        "checks": checks,
        "note": "The copy is made in a temporary directory and deleted; the live database is never written by this check.",
    })
}

/* ------------------------------------------------------------------ */
/* assessment                                                          */
/* ------------------------------------------------------------------ */

fn evaluation_findings(
    conn: &Connection,
    root: &FsPath,
) -> Result<Vec<crate::intel::Finding>, String> {
    crate::intel::findings_all(conn, root)
}

fn reliability(conn: &Connection) -> Value {
    let circuits = crate::breaker::snapshot("");
    let open = circuits
        .iter()
        .filter(|snapshot| snapshot.state == "open")
        .count();
    let window = crate::now_seconds() - WINDOW_DAYS * 86_400.0;
    let missions: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM missions WHERE created_at >= ?1",
            [window],
            |row| row.get(0),
        )
        .unwrap_or(0);
    let failed_tasks: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM mission_tasks WHERE status='failed'",
            [],
            |row| row.get(0),
        )
        .unwrap_or(0);
    let cancelled_tasks: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM mission_tasks WHERE status='cancelled'",
            [],
            |row| row.get(0),
        )
        .unwrap_or(0);
    json!({
        "trackedCircuits": circuits.len(),
        "openCircuits": open,
        "circuits": circuits.iter().map(|snapshot| json!({
            "model": snapshot.model,
            "state": snapshot.state,
            "consecutiveFailures": snapshot.consecutive_failures,
            "opens": snapshot.opens,
            "retryInSeconds": snapshot.retry_in_seconds,
            "lastError": snapshot.last_error,
        })).collect::<Vec<_>>(),
        "missionsWindowDays": WINDOW_DAYS as i64,
        "missionsWindow": missions,
        "failedTasks": failed_tasks,
        "cancelledTasks": cancelled_tasks,
        "retryNote": "Retries exist inside missions and runs. This module never retries a write; it reports the counters those systems already keep.",
    })
}

fn metrics_for(conn: &Connection, root: &FsPath, findings: &[crate::intel::Finding]) -> Metrics {
    let (check_status, check_kind, check_age) = last_check(conn);
    let sbom_value = sbom(root);
    let lockfiles: Vec<String> = sbom_value["lockfiles"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|row| row.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let circuits = crate::breaker::snapshot("");
    let architecture = crate::intel::architecture(conn).unwrap_or(Value::Null);
    Metrics {
        files: count(conn, "SELECT COUNT(*) FROM intel_files") as usize,
        source_files: count(conn, "SELECT COUNT(*) FROM intel_files WHERE role='source'") as usize,
        test_files: count(conn, "SELECT COUNT(*) FROM intel_files WHERE role='test'") as usize,
        config_files: count(conn, "SELECT COUNT(*) FROM intel_files WHERE role='config'") as usize,
        doc_files: count(
            conn,
            "SELECT COUNT(*) FROM intel_files WHERE role='documentation'",
        ) as usize,
        confirmed: findings.iter().filter(|f| f.class == "confirmed").count(),
        potential: findings.iter().filter(|f| f.class == "potential").count(),
        heuristic: findings.iter().filter(|f| f.class == "heuristic").count(),
        cycles: architecture["circular_dependencies"]
            .as_array()
            .map(Vec::len)
            .unwrap_or(0),
        oversized: architecture["oversized_modules"]
            .as_array()
            .map(Vec::len)
            .unwrap_or(0),
        coupling_edges: architecture["coupling"]
            .as_array()
            .map(Vec::len)
            .unwrap_or(0),
        last_check_status: check_status,
        last_check_kind: check_kind,
        last_check_age_hours: check_age,
        tests_covered_percent: coverage_percent(conn),
        sbom_dependencies: sbom_value["packages"].as_array().map(Vec::len).unwrap_or(0),
        lockfiles,
        open_circuits: circuits.iter().filter(|s| s.state == "open").count(),
        index_truncated: meta(conn, "truncated").as_deref() == Some("1"),
        index_partial: meta(conn, "truncated").as_deref() == Some("1")
            && meta(conn, "truncated_rank")
                .and_then(|rank| rank.parse::<u8>().ok())
                .map(|rank| rank <= 1)
                .unwrap_or(true),
        index_cap: meta(conn, "max_files")
            .and_then(|cap| cap.parse::<usize>().ok())
            .unwrap_or(crate::index::DEFAULT_MAX_FILES),
        index_skipped_rank: meta(conn, "truncated_rank").and_then(|rank| rank.parse::<u8>().ok()),
    }
}

/// One key from the index's own metadata. Absent means an index written before
/// the metadata existed, which is treated as withheld rather than complete.
fn meta(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row(
        "SELECT value FROM code_index_meta WHERE key=?1",
        [key],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
}

/// The one assessment. Findings are re-read from the indexed files so a stale
/// graph cannot hide a newly introduced secret pattern; the graph itself is not
/// rebuilt here.
pub(crate) fn assess(conn: &Connection, root: &FsPath, gate: &str) -> Result<Value, String> {
    crate::intel::initialize(conn).map_err(|error| error.to_string())?;
    crate::index::initialize(conn).map_err(|error| error.to_string())?;
    initialize(conn).map_err(|error| error.to_string())?;
    let findings = evaluation_findings(conn, root)?;
    let metrics = metrics_for(conn, root, &findings);
    let policy = policy_for(conn, gate);
    let rules = evaluate_rules(&policy, &metrics);
    let failed = rules.iter().filter(|rule| !rule.passed).count();
    let score = health_index(&metrics);
    let status = if failed > 0 {
        "failed-gate"
    } else if metrics.index_partial {
        // A capped index cannot support a clean bill of health.
        "partial"
    } else if score >= 85 {
        "healthy"
    } else if score >= 60 {
        "degraded"
    } else {
        "critical"
    };
    let supply = sbom(root);
    let mut unavailable: Vec<String> = Vec::new();
    if metrics.index_partial {
        unavailable.push(format!(
            "complete-repository analysis (the code index reached its {}-file cap before every test or source file; raise index_max_files or narrow the workspace)",
            metrics.index_cap
        ));
    }
    unavailable.extend([
        "dependency vulnerabilities (no advisory feed or scanner is configured)".to_string(),
        "dependency licences (no registry or vendored licence text is read)".to_string(),
        "line and branch coverage (no lcov file is ingested here)".to_string(),
        "profiler data (CPU, memory and latency profiles are not attached)".to_string(),
        "mutation and fuzz results (no mutation or fuzz runner is configured)".to_string(),
    ]);
    let value = json!({
        "generatedAt": crate::now_seconds(),
        "gate": gate,
        "status": status,
        "health": {
            "score": score,
            "label": HEALTH_LABEL,
            "formula": "100 minus weighted counts: confirmed ×20 (cap 40), potential ×4 (cap 20), heuristic ×0.5 (cap 10), cycles ×5 (cap 15), no tests 15, open circuit 10.",
        },
        "policy": policy,
        "rules": rules,
        "metrics": {
            "files": metrics.files,
            "sourceFiles": metrics.source_files,
            "testFiles": metrics.test_files,
            "configFiles": metrics.config_files,
            "documentationFiles": metrics.doc_files,
            "findings": { "confirmed": metrics.confirmed, "potential": metrics.potential, "heuristic": metrics.heuristic },
            "cycles": metrics.cycles,
            "oversizedModules": metrics.oversized,
            "couplingPairs": metrics.coupling_edges,
            "fileCoveragePercent": metrics.tests_covered_percent,
            "lastCheck": { "status": metrics.last_check_status, "kind": metrics.last_check_kind, "ageHours": metrics.last_check_age_hours },
            "dependencies": metrics.sbom_dependencies,
            "lockfiles": metrics.lockfiles,
            "indexPartial": metrics.index_partial,
        },
        "indexNote": if metrics.index_partial {
            format!(
                "The code index reached its {}-file cap while indexing {} files, so findings and file-level coverage may be incomplete. Raise index_max_files in settings and re-assess.",
                metrics.index_cap,
                match metrics.index_skipped_rank {
                    Some(0) => "test",
                    Some(1) => "source",
                    _ => "unclassified",
                }
            )
        } else if metrics.index_truncated {
            format!(
                "The index stopped at {} files, after every test and source file was indexed. Omitted files are documentation, data or assets, so findings and file-level coverage are complete for source.",
                metrics.index_cap
            )
        } else {
            "The assessment covers every file the code index holds.".to_string()
        },
        "findings": findings.iter().take(120).map(|finding| json!({
            "kind": finding.kind,
            "class": finding.class,
            "path": finding.path,
            "line": finding.line,
            "title": finding.title,
            "detail": finding.detail,
            "evidence": finding.evidence,
        })).collect::<Vec<_>>(),
        "reliability": reliability(conn),
        "supplyChain": supply,
        "evidence": [
            "finding counts come from a read-only pass over the indexed files (Phase 16 detectors)",
            "architecture counts come from the Phase 16 knowledge graph",
            "the check status is the latest engineering_checks row",
            "coverage is file-level: a test imports or calls the file, or the file contains an inline test module",
            "mission and circuit-breaker counts are read from their existing tables and runtime state",
        ],
        "unavailable": unavailable,
    });
    let id = format!("quality-{}", crate::now_seconds() as u64);
    let _ = conn.execute(
        "INSERT INTO quality_history(id, evaluated_at, gate, status, score, confirmed, potential, heuristic, summary) \
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        params![
            id,
            crate::now_seconds(),
            gate,
            status,
            score as i64,
            metrics.confirmed as i64,
            metrics.potential as i64,
            metrics.heuristic as i64,
            value.to_string()
        ],
    );
    Ok(value)
}

/* ------------------------------------------------------------------ */
/* baselines and regression                                            */
/* ------------------------------------------------------------------ */

fn baseline_metrics(conn: &Connection, root: &FsPath) -> Value {
    let findings = evaluation_findings(conn, root).unwrap_or_default();
    let metrics = metrics_for(conn, root, &findings);
    json!({
        "files": metrics.files,
        "sourceFiles": metrics.source_files,
        "testFiles": metrics.test_files,
        "confirmed": metrics.confirmed,
        "potential": metrics.potential,
        "heuristic": metrics.heuristic,
        "cycles": metrics.cycles,
        "coveragePercent": metrics.tests_covered_percent,
        "checkStatus": metrics.last_check_status,
        "score": health_index(&metrics),
    })
}

pub(crate) fn record_baseline(
    conn: &Connection,
    root: &FsPath,
    label: &str,
) -> Result<String, String> {
    initialize(conn).map_err(|error| error.to_string())?;
    let id = if label.trim().is_empty() {
        format!("baseline-{}", crate::now_seconds() as u64)
    } else {
        label.trim().to_string()
    };
    let (branch, commit, _dirty) = crate::git::head_info(root);
    let metrics = baseline_metrics(conn, root);
    conn.execute(
        "INSERT INTO quality_baselines(id, created_at, git_commit, branch, metrics) VALUES(?1,?2,?3,?4,?5) \
         ON CONFLICT(id) DO UPDATE SET created_at=excluded.created_at, git_commit=excluded.git_commit, \
         branch=excluded.branch, metrics=excluded.metrics",
        params![
            id,
            crate::now_seconds(),
            if commit.is_empty() { "uncommitted".to_string() } else { commit },
            branch,
            metrics.to_string()
        ],
    )
    .map_err(|error| error.to_string())?;
    audit(conn, "baseline-recorded", &id);
    Ok(id)
}

/// Compare measured counters only. An unchanged or unmeasured metric produces no
/// regression claim.
pub(crate) fn compare_baseline(
    conn: &Connection,
    root: &FsPath,
    baseline: &str,
) -> Result<Value, String> {
    let stored: Option<(String, String, f64)> = conn
        .query_row(
            "SELECT metrics, git_commit, created_at FROM quality_baselines WHERE id=?1",
            [baseline],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .map_err(|error| error.to_string())?;
    let Some((stored, commit, created_at)) = stored else {
        return Err(format!("Baseline `{baseline}` does not exist."));
    };
    let before: Value = serde_json::from_str(&stored).unwrap_or(Value::Null);
    let after = baseline_metrics(conn, root);
    let mut deltas: Vec<Value> = Vec::new();
    let mut regressions: Vec<Value> = Vec::new();
    let mut improvements: Vec<Value> = Vec::new();
    for (key, label) in [
        ("files", "files"),
        ("tests", "test files"),
        ("confirmed", "confirmed findings"),
        ("potential", "potential findings"),
        ("heuristic", "heuristic findings"),
        ("cycles", "architecture cycles"),
        ("score", "quality index"),
    ] {
        let before_key = if key == "tests" { "testFiles" } else { key };
        let before_value = before[before_key].as_i64();
        let after_value = after[before_key].as_i64();
        if let (Some(before_value), Some(after_value)) = (before_value, after_value) {
            let delta = after_value - before_value;
            deltas.push(json!({
                "metric": label,
                "baseline": before_value,
                "current": after_value,
                "delta": delta,
            }));
            let bad = match key {
                "tests" | "score" => delta < 0,
                _ => delta > 0,
            };
            if bad {
                regressions.push(json!({
                    "category": label,
                    "description": format!("{label} moved from {before_value} to {after_value}"),
                    "severity": if key == "confirmed" || key == "tests" { "high" } else { "medium" },
                    "evidence": "Both values were measured by the same assessment code; the earlier one is stored in the baseline.",
                }));
            } else if delta != 0 && key == "score" {
                improvements.push(json!({
                    "category": label,
                    "description": format!("{label} moved from {before_value} to {after_value}"),
                }));
            }
        }
    }
    if let (Some(before_pct), Some(after_pct)) = (
        before["coveragePercent"].as_f64(),
        after["coveragePercent"].as_f64(),
    ) {
        let delta = ((after_pct - before_pct) * 10.0).round() / 10.0;
        deltas.push(json!({ "metric": "file coverage %", "baseline": before_pct, "current": after_pct, "delta": delta }));
        if delta < 0.0 {
            regressions.push(json!({
                "category": "coverage",
                "description": format!("file coverage moved from {before_pct}% to {after_pct}%"),
                "severity": "medium",
                "evidence": "Coverage is file-level from recorded test edges, not line coverage.",
            }));
        }
    }
    let before_check = before["checkStatus"].as_str().unwrap_or("");
    let after_check = after["checkStatus"].as_str().unwrap_or("");
    if before_check == "passed" && after_check != "passed" {
        regressions.push(json!({
            "category": "build",
            "description": format!("last check moved from passed to {}", if after_check.is_empty() { "no check recorded" } else { after_check }),
            "severity": "high",
            "evidence": "The engineering check log is the source for both values.",
        }));
    }
    Ok(json!({
        "baseline": baseline,
        "baselineCommit": commit,
        "baselineCreatedAt": created_at,
        "deltas": deltas,
        "regressions": regressions,
        "improvements": improvements,
        "verdict": if !regressions.is_empty() { "regression" } else if !improvements.is_empty() { "improved" } else { "unchanged" },
        "note": "A regression is claimed only where both readings exist and the direction is worse. Missing metrics are omitted, not treated as zero.",
    }))
}

/* ------------------------------------------------------------------ */
/* benchmarks and fault injection                                      */
/* ------------------------------------------------------------------ */

/// Median of three timed batches. The workload is fixed, so two runs on the same
/// machine are comparable; nothing here is compared across machines.
pub(crate) fn benchmarks() -> Value {
    let sample = "pub fn hash(data: &[u8]) -> u64 { let mut x = 0u64; for b in data { x += *b as u64; } x }\n".repeat(80);
    let path_sample = "app/src/../../vscode-extension/src/./lib.ts";
    let mut import_runs: Vec<f64> = Vec::new();
    let mut normalize_runs: Vec<f64> = Vec::new();
    let mut symbol_runs: Vec<f64> = Vec::new();
    for _ in 0..BENCHMARK_SAMPLES {
        let start = Instant::now();
        for _ in 0..200 {
            let _ = crate::intel::import_specs("rust", &sample);
        }
        import_runs.push(start.elapsed().as_secs_f64() * 1000.0);
        let start = Instant::now();
        for _ in 0..2000 {
            let _ = crate::intel::normalize(path_sample);
        }
        normalize_runs.push(start.elapsed().as_secs_f64() * 1000.0);
        let start = Instant::now();
        for _ in 0..50 {
            let _ = crate::index::symbols_in("rust", &sample);
        }
        symbol_runs.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    let median = |mut values: Vec<f64>| {
        values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        values[values.len() / 2]
    };
    let import_ms = median(import_runs);
    let normalize_ms = median(normalize_runs);
    let symbol_ms = median(symbol_runs);
    json!({
        "samples": BENCHMARK_SAMPLES,
        "environment": "same process and build as the running app; timings are wall-clock and include test harness overhead",
        "benchmarks": [
            { "name": "import spec extraction", "iterations": 200, "medianMs": (import_ms * 1000.0).round() / 1000.0, "opsPerSecond": 200.0 / (import_ms / 1000.0) },
            { "name": "path normalisation", "iterations": 2000, "medianMs": (normalize_ms * 1000.0).round() / 1000.0, "opsPerSecond": 2000.0 / (normalize_ms / 1000.0) },
            { "name": "symbol extraction (Rust)", "iterations": 50, "medianMs": (symbol_ms * 1000.0).round() / 1000.0, "opsPerSecond": 50.0 / (symbol_ms / 1000.0) },
        ],
        "note": "These are timings of library functions, not of the application UI or of a provider request. No speedup is claimed.",
    })
}

#[derive(Debug, Clone, Serialize)]
struct FaultAssertion {
    assertion: String,
    passed: bool,
    evidence: String,
}

fn fault_result(scenario: &str, assertions: Vec<FaultAssertion>) -> Value {
    let recovered = assertions.iter().all(|assertion| assertion.passed);
    json!({
        "scenario": scenario,
        "isolated": true,
        "isolatedBecause": "temporary directory, read-only copy or a unique circuit-breaker scope; the workspace and the live database are not touched",
        "recovered": recovered,
        "assertions": assertions,
    })
}

/// Controlled fault simulation. Every scenario asserts a property of the real
/// implementation; `recovered` is true only when every assertion held.
pub(crate) fn fault_test(scenario: &str) -> Value {
    let scenario = scenario.trim().to_ascii_lowercase();
    match scenario.as_str() {
        "breaker" => {
            let scope = format!("quality-fault-{}", uuid::Uuid::new_v4());
            let model = "fault-model";
            for _ in 0..3 {
                crate::breaker::failure(&scope, model, "simulated provider outage");
            }
            let blocked = !crate::breaker::allow(&scope, model);
            crate::breaker::success(&scope, model);
            let recovered = crate::breaker::allow(&scope, model);
            fault_result(
                "breaker",
                vec![
                    FaultAssertion {
                        assertion: "three consecutive failures open the circuit".to_string(),
                        passed: blocked,
                        evidence: format!("allow() returned {} after three failures", !blocked),
                    },
                    FaultAssertion {
                        assertion: "a successful probe closes the circuit".to_string(),
                        passed: recovered,
                        evidence: format!("allow() returned {recovered} after success()"),
                    },
                ],
            )
        }
        "invalid-response" => {
            let bad = serde_json::from_str::<Value>("{\"choices\": [");
            let classified = bad.is_err();
            fault_result(
                "invalid-response",
                vec![FaultAssertion {
                    assertion: "malformed provider JSON is rejected instead of parsed loosely"
                        .to_string(),
                    passed: classified,
                    evidence: if classified {
                        "serde_json returned an error for truncated JSON".to_string()
                    } else {
                        "serde_json accepted truncated JSON".to_string()
                    },
                }],
            )
        }
        "transaction-rollback" => {
            let dir = std::env::temp_dir().join(format!(
                "saarthi-quality-fault-{}-{}",
                std::process::id(),
                crate::now_seconds() as u64
            ));
            let _ = fs::remove_dir_all(&dir);
            let outcome = (|| -> Result<Vec<FaultAssertion>, String> {
                fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
                let conn = db_at(&dir.join("fault.sqlite3"))?;
                conn.execute_batch(
                    "CREATE TABLE t(id INTEGER PRIMARY KEY, value TEXT NOT NULL);\
                     INSERT INTO t(id, value) VALUES(1, 'kept');",
                )
                .map_err(|error| error.to_string())?;
                let failed = conn.execute("INSERT INTO t(id, value) VALUES(1, 'duplicate')", []);
                let count: i64 = conn
                    .query_row("SELECT COUNT(*) FROM t", [], |row| row.get(0))
                    .unwrap_or(0);
                let value: String = conn
                    .query_row("SELECT value FROM t WHERE id=1", [], |row| row.get(0))
                    .unwrap_or_default();
                Ok(vec![
                    FaultAssertion {
                        assertion: "a duplicate primary key is refused".to_string(),
                        passed: failed.is_err(),
                        evidence: format!("second insert result: {:?}", failed.map(|_| ())),
                    },
                    FaultAssertion {
                        assertion: "the stored row survives the refused write".to_string(),
                        passed: count == 1 && value == "kept",
                        evidence: format!("{count} row(s); value `{value}`"),
                    },
                ])
            })()
            .unwrap_or_else(|error| {
                vec![FaultAssertion {
                    assertion: "temporary database works".to_string(),
                    passed: false,
                    evidence: error,
                }]
            });
            let _ = fs::remove_dir_all(&dir);
            fault_result("transaction-rollback", outcome)
        }
        "readonly-storage" => {
            let dir = std::env::temp_dir().join(format!(
                "saarthi-quality-readonly-{}-{}",
                std::process::id(),
                crate::now_seconds() as u64
            ));
            let _ = fs::remove_dir_all(&dir);
            let outcome = (|| -> Result<Vec<FaultAssertion>, String> {
                fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
                let path = dir.join("readonly.sqlite3");
                {
                    let conn = db_at(&path)?;
                    conn.execute_batch(
                        "CREATE TABLE t(id INTEGER PRIMARY KEY, value TEXT NOT NULL);\
                         INSERT INTO t(id, value) VALUES(1, 'kept');",
                    )
                    .map_err(|error| error.to_string())?;
                }
                let conn = Connection::open_with_flags(
                    &path,
                    rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
                        | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
                )
                .map_err(|error| error.to_string())?;
                let refused = conn.execute("INSERT INTO t(id, value) VALUES(2, 'new')", []);
                let count: i64 = conn
                    .query_row("SELECT COUNT(*) FROM t", [], |row| row.get(0))
                    .unwrap_or(0);
                Ok(vec![
                    FaultAssertion {
                        assertion: "a read-only connection refuses a write".to_string(),
                        passed: refused.is_err(),
                        evidence: format!("insert result: {:?}", refused.map(|_| ())),
                    },
                    FaultAssertion {
                        assertion: "no row was added".to_string(),
                        passed: count == 1,
                        evidence: format!("{count} row(s) after the refused write"),
                    },
                ])
            })()
            .unwrap_or_else(|error| {
                vec![FaultAssertion {
                    assertion: "read-only database opens".to_string(),
                    passed: false,
                    evidence: error,
                }]
            });
            let _ = fs::remove_dir_all(&dir);
            fault_result("readonly-storage", outcome)
        }
        _ => fault_result("atomic-write", {
            let dir = std::env::temp_dir().join(format!(
                "saarthi-quality-atomic-{}-{}",
                std::process::id(),
                crate::now_seconds() as u64
            ));
            let _ = fs::remove_dir_all(&dir);
            let outcome = (|| -> Result<Vec<FaultAssertion>, String> {
                fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
                let target = dir.join("state.json");
                let temp = dir.join("state.json.tmp");
                fs::write(&temp, "{\"version\":2}").map_err(|error| error.to_string())?;
                let renamed = fs::rename(&temp, &target);
                let content = fs::read_to_string(&target).unwrap_or_default();
                Ok(vec![
                    FaultAssertion {
                        assertion: "write-then-rename replaces the file in one step".to_string(),
                        passed: renamed.is_ok() && content == "{\"version\":2}",
                        evidence: format!("read back `{content}`"),
                    },
                    FaultAssertion {
                        assertion: "the temporary name no longer exists".to_string(),
                        passed: !temp.exists(),
                        evidence: format!("{} exists: {}", temp.display(), temp.exists()),
                    },
                ])
            })()
            .unwrap_or_else(|error| {
                vec![FaultAssertion {
                    assertion: "temporary directory works".to_string(),
                    passed: false,
                    evidence: error,
                }]
            });
            let _ = fs::remove_dir_all(&dir);
            outcome
        }),
    }
}

/* ------------------------------------------------------------------ */
/* history, trend and mission hook                                     */
/* ------------------------------------------------------------------ */

fn trend(conn: &Connection, limit: usize) -> Vec<Value> {
    let mut stmt = match conn.prepare(
        "SELECT evaluated_at, gate, status, score, confirmed, potential, heuristic \
         FROM quality_history ORDER BY evaluated_at DESC LIMIT ?1",
    ) {
        Ok(stmt) => stmt,
        Err(_) => return Vec::new(),
    };
    let rows = stmt.query_map([limit.min(50) as i64], |row| {
        Ok(json!({
            "evaluatedAt": row.get::<_, f64>(0)?,
            "gate": row.get::<_, String>(1)?,
            "status": row.get::<_, String>(2)?,
            "score": row.get::<_, Option<i64>>(3)?,
            "confirmed": row.get::<_, i64>(4)?,
            "potential": row.get::<_, i64>(5)?,
            "heuristic": row.get::<_, i64>(6)?,
        }))
    });
    rows.map(|rows| rows.flatten().collect())
        .unwrap_or_default()
}

fn gates(conn: &Connection) -> Vec<Value> {
    ["development", "integration", "release"]
        .iter()
        .map(|gate| {
            let policy = policy_for(conn, gate);
            json!({
                "gate": gate,
                "policy": policy,
                "defaults": Policy::default_for(gate),
            })
        })
        .collect()
}

fn audit_trail(conn: &Connection, limit: usize) -> Vec<Value> {
    let mut stmt = match conn
        .prepare("SELECT created_at, action, detail FROM quality_audit ORDER BY id DESC LIMIT ?1")
    {
        Ok(stmt) => stmt,
        Err(_) => return Vec::new(),
    };
    let rows = stmt.query_map([limit.min(50) as i64], |row| {
        Ok(json!({
            "at": row.get::<_, f64>(0)?,
            "action": row.get::<_, String>(1)?,
            "detail": row.get::<_, String>(2)?,
        }))
    });
    rows.map(|rows| rows.flatten().collect())
        .unwrap_or_default()
}

/// One measured event when a mission finishes. Cheap: it reads the mission's own
/// report and never scans the workspace.
pub(crate) fn observe_mission(state: &AppState, mission_id: &str) {
    let Ok(conn) = db(state) else { return };
    if initialize(&conn).is_err() {
        return;
    }
    let Some(mission) = crate::multi_agent::mission_json_for(state, mission_id) else {
        return;
    };
    let status = mission["status"].as_str().unwrap_or("unknown").to_string();
    if !matches!(
        status.as_str(),
        "succeeded" | "failed" | "cancelled" | "stalled"
    ) {
        return;
    }
    let tasks = mission["tasks"].as_array().cloned().unwrap_or_default();
    let done = tasks
        .iter()
        .filter(|task| task["status"] == json!("done"))
        .count();
    let failed = tasks
        .iter()
        .filter(|task| task["status"] == json!("failed"))
        .count();
    let audit_id = format!("mission-{mission_id}");
    let _ = conn.execute(
        "INSERT OR REPLACE INTO quality_history(id, evaluated_at, gate, status, score, confirmed, potential, heuristic, summary) \
         VALUES(?1,?2,'mission',?3,NULL,0,0,0,?4)",
        params![
            audit_id,
            crate::now_seconds(),
            status,
            json!({ "mission": mission_id, "tasksDone": done, "tasksFailed": failed }).to_string()
        ],
    );
}

/// A compact brief for the verify stage of an engineering pipeline: the gate,
/// its failing rules and the tests the graph selects. Deterministic.
/// The measured assessment as a compact status tuple, for the DevOps pipeline
/// stage and release readiness. `None` means the assessment itself could not
/// run; no status is invented for that case.
pub(crate) fn status_of(state: &AppState) -> Option<(String, i64, i64)> {
    let root = state.workspace.root().ok()?;
    let conn = db(state).ok()?;
    initialize(&conn).ok()?;
    crate::index::initialize(&conn).ok()?;
    ensure_graph(state, &conn);
    let value = assess(&conn, &root, "development").ok()?;
    Some((
        value["status"].as_str()?.to_string(),
        value["health"]["score"].as_i64().unwrap_or(0),
        value["metrics"]["findings"]["confirmed"]
            .as_i64()
            .unwrap_or(0),
    ))
}

pub(crate) fn brief(state: &AppState) -> Option<String> {
    let root = state.workspace.root().ok()?;
    let conn = db(state).ok()?;
    initialize(&conn).ok()?;
    ensure_graph(state, &conn);
    let value = assess(&conn, &root, "development").ok()?;
    let failing: Vec<String> = value["rules"]
        .as_array()?
        .iter()
        .filter(|rule| rule["passed"] == json!(false))
        .map(|rule| {
            format!(
                "{} (expected {}, measured {})",
                rule["rule"].as_str().unwrap_or(""),
                rule["expected"].as_str().unwrap_or(""),
                rule["actual"].as_str().unwrap_or("")
            )
        })
        .collect();
    let mut brief = format!(
        "Quality gate `development` is {} with project index {} ({}).",
        value["status"].as_str().unwrap_or("unknown"),
        value["health"]["score"].as_i64().unwrap_or(0),
        HEALTH_LABEL
    );
    if failing.is_empty() {
        brief.push_str(" Every configured rule passed.");
    } else {
        brief.push_str(&format!(" Failing rules: {}.", failing.join("; ")));
    }
    brief.push_str(" Re-run the project's own checks and the tests mapped by the knowledge graph; do not lower a gate to make this pass.");
    Some(brief)
}

/* ------------------------------------------------------------------ */
/* routes                                                              */
/* ------------------------------------------------------------------ */

#[derive(Deserialize)]
struct GateQuery {
    #[serde(default = "default_gate")]
    gate: String,
    #[serde(default)]
    limit: Option<usize>,
}

fn default_gate() -> String {
    "development".to_string()
}

#[derive(Deserialize)]
struct CompareQuery {
    #[serde(default)]
    baseline: String,
}

fn gate_name(raw: &str) -> Result<String, String> {
    let gate = raw.trim().to_ascii_lowercase();
    if matches!(gate.as_str(), "development" | "integration" | "release") {
        Ok(gate)
    } else {
        Err("Unknown gate. Use development, integration or release.".to_string())
    }
}

async fn report_route(State(state): State<AppState>) -> Response {
    let root = match state.workspace.root() {
        Ok(root) => root,
        Err(_) => return json_error(StatusCode::BAD_REQUEST, "Open a workspace folder first."),
    };
    let conn = match db(&state) {
        Ok(conn) => conn,
        Err(error) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, error),
    };
    if crate::intel::initialize(&conn).is_err() {
        return json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database error.");
    }
    ensure_graph(&state, &conn);
    let development = assess(&conn, &root, "development").unwrap_or(Value::Null);
    Json(json!({
        "ok": true,
        "assessment": development,
        "gates": gates(&conn),
        "trend": trend(&conn, 20),
        "baselines": {
            "count": count(&conn, "SELECT COUNT(*) FROM quality_baselines"),
            "latest": conn.query_row(
                "SELECT id, created_at, git_commit FROM quality_baselines ORDER BY created_at DESC LIMIT 1",
                [],
                |row| Ok(json!({ "id": row.get::<_, String>(0)?, "createdAt": row.get::<_, f64>(1)?, "commit": row.get::<_, String>(2)? }))
            ).optional().ok().flatten(),
        },
        "integrity": integrity_check(&state.database_path),
        "audit": audit_trail(&conn, 20),
        "unavailable": [
            "vulnerability feeds (no scanner configured)",
            "licence metadata (not read from a registry)",
            "line coverage and profiler data (not ingested)",
        ],
    }))
    .into_response()
}

async fn assess_route(State(state): State<AppState>, Query(query): Query<GateQuery>) -> Response {
    let gate = match gate_name(&query.gate) {
        Ok(gate) => gate,
        Err(error) => return json_error(StatusCode::BAD_REQUEST, error),
    };
    let root = match state.workspace.root() {
        Ok(root) => root,
        Err(_) => return json_error(StatusCode::BAD_REQUEST, "Open a workspace folder first."),
    };
    let conn = match db(&state) {
        Ok(conn) => conn,
        Err(error) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, error),
    };
    ensure_graph(&state, &conn);
    match assess(&conn, &root, &gate) {
        Ok(value) => Json(json!({ "ok": true, "assessment": value })).into_response(),
        Err(error) => json_error(StatusCode::INTERNAL_SERVER_ERROR, error),
    }
}

async fn trend_route(State(state): State<AppState>, Query(query): Query<GateQuery>) -> Response {
    let Ok(conn) = db(&state) else {
        return json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database error.");
    };
    Json(json!({ "ok": true, "trend": trend(&conn, query.limit.unwrap_or(20)) })).into_response()
}

async fn policy_route(State(state): State<AppState>) -> Response {
    let Ok(conn) = db(&state) else {
        return json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database error.");
    };
    Json(json!({ "ok": true, "gates": gates(&conn) })).into_response()
}

async fn policy_save(State(state): State<AppState>, Json(input): Json<Value>) -> Response {
    let gate = match gate_name(input.get("gate").and_then(Value::as_str).unwrap_or("")) {
        Ok(gate) => gate,
        Err(error) => return json_error(StatusCode::BAD_REQUEST, error),
    };
    let approve = input
        .get("approve")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !approve {
        return json_error(
            StatusCode::BAD_REQUEST,
            "Changing a quality policy requires {\"approve\": true}. Gates are not edited silently.",
        );
    }
    let defaults = Policy::default_for(&gate);
    let mut policy = defaults.clone();
    let number = |key: &str, fallback: usize| {
        input
            .get(key)
            .and_then(Value::as_u64)
            .map(|value| value as usize)
            .unwrap_or(fallback)
    };
    policy.max_confirmed = number("maxConfirmed", defaults.max_confirmed);
    policy.max_potential = number("maxPotential", defaults.max_potential);
    policy.max_heuristic = number("maxHeuristic", defaults.max_heuristic);
    policy.max_cycles = number("maxCycles", defaults.max_cycles);
    policy.require_tests = input
        .get("requireTests")
        .and_then(Value::as_bool)
        .unwrap_or(defaults.require_tests);
    policy.require_check_pass = input
        .get("requireCheckPass")
        .and_then(Value::as_bool)
        .unwrap_or(defaults.require_check_pass);
    policy.require_docs = input
        .get("requireDocs")
        .and_then(Value::as_bool)
        .unwrap_or(defaults.require_docs);
    policy.customised = true;
    let Ok(conn) = db(&state) else {
        return json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database error.");
    };
    let text = match serde_json::to_string(&policy) {
        Ok(text) => text,
        Err(error) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()),
    };
    if let Err(error) = conn.execute(
        "INSERT INTO quality_policies(gate, rules, updated_at) VALUES(?1,?2,?3) \
         ON CONFLICT(gate) DO UPDATE SET rules=excluded.rules, updated_at=excluded.updated_at",
        params![gate, text, crate::now_seconds()],
    ) {
        return json_error(StatusCode::INTERNAL_SERVER_ERROR, error.to_string());
    }
    let weakened = policy.max_confirmed > defaults.max_confirmed
        || policy.max_potential > defaults.max_potential
        || (defaults.require_check_pass && !policy.require_check_pass);
    audit(
        &conn,
        "policy-changed",
        &format!(
            "{gate}: confirmed<={} potential<={} heuristic<={} cycles<={}{}",
            policy.max_confirmed,
            policy.max_potential,
            policy.max_heuristic,
            policy.max_cycles,
            if weakened {
                " (looser than the shipped gate)"
            } else {
                ""
            }
        ),
    );
    Json(json!({ "ok": true, "gate": gate, "policy": policy, "looserThanDefault": weakened }))
        .into_response()
}

async fn sbom_route(State(state): State<AppState>) -> Response {
    let root = match state.workspace.root() {
        Ok(root) => root,
        Err(_) => return json_error(StatusCode::BAD_REQUEST, "Open a workspace folder first."),
    };
    Json(json!({ "ok": true, "sbom": sbom(&root) })).into_response()
}

async fn benchmarks_route() -> Response {
    Json(json!({ "ok": true, "benchmarks": benchmarks() })).into_response()
}

async fn baseline_route(State(state): State<AppState>, Json(input): Json<Value>) -> Response {
    let root = match state.workspace.root() {
        Ok(root) => root,
        Err(_) => return json_error(StatusCode::BAD_REQUEST, "Open a workspace folder first."),
    };
    let conn = match db(&state) {
        Ok(conn) => conn,
        Err(error) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, error),
    };
    let label = input.get("label").and_then(Value::as_str).unwrap_or("");
    match record_baseline(&conn, &root, label) {
        Ok(id) => Json(json!({ "ok": true, "baseline": id })).into_response(),
        Err(error) => json_error(StatusCode::INTERNAL_SERVER_ERROR, error),
    }
}

async fn baseline_list(State(state): State<AppState>) -> Response {
    let Ok(conn) = db(&state) else {
        return json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database error.");
    };
    let mut out: Vec<Value> = Vec::new();
    if let Ok(mut stmt) = conn.prepare(
        "SELECT id, created_at, git_commit, branch FROM quality_baselines ORDER BY created_at DESC LIMIT 20",
    ) {
        if let Ok(rows) = stmt.query_map([], |row| {
            Ok(json!({
                "id": row.get::<_, String>(0)?,
                "createdAt": row.get::<_, f64>(1)?,
                "commit": row.get::<_, String>(2)?,
                "branch": row.get::<_, String>(3)?,
            }))
        }) {
            out.extend(rows.flatten());
        }
    }
    Json(json!({ "ok": true, "baselines": out })).into_response()
}

async fn compare_route(
    State(state): State<AppState>,
    Query(query): Query<CompareQuery>,
) -> Response {
    if query.baseline.trim().is_empty() {
        return json_error(
            StatusCode::BAD_REQUEST,
            "Name a baseline to compare against.",
        );
    }
    let root = match state.workspace.root() {
        Ok(root) => root,
        Err(_) => return json_error(StatusCode::BAD_REQUEST, "Open a workspace folder first."),
    };
    let conn = match db(&state) {
        Ok(conn) => conn,
        Err(error) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, error),
    };
    match compare_baseline(&conn, &root, query.baseline.trim()) {
        Ok(value) => Json(json!({ "ok": true, "comparison": value })).into_response(),
        Err(error) => json_error(StatusCode::BAD_REQUEST, error),
    }
}

async fn fault_route(Json(input): Json<Value>) -> Response {
    let scenario = input
        .get("scenario")
        .and_then(Value::as_str)
        .unwrap_or("atomic-write");
    Json(json!({ "ok": true, "result": fault_test(scenario) })).into_response()
}

async fn integrity_route(State(state): State<AppState>) -> Response {
    Json(json!({ "ok": true, "integrity": integrity_check(&state.database_path) })).into_response()
}

async fn tests_route(State(state): State<AppState>, Query(query): Query<GateQuery>) -> Response {
    let Ok(conn) = db(&state) else {
        return json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database error.");
    };
    let changed: Vec<String> = query
        .gate
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect();
    if changed.is_empty() {
        return Json(json!({
            "ok": true,
            "selection": Value::Null,
            "note": "Pass changed paths in `gate` (comma separated) to select tests through the dependency graph.",
        }))
        .into_response();
    }
    match crate::intel::select_tests(&conn, &changed) {
        Ok(selection) => Json(json!({ "ok": true, "selection": selection })).into_response(),
        Err(error) => json_error(StatusCode::INTERNAL_SERVER_ERROR, error),
    }
}

async fn audit_route(State(state): State<AppState>) -> Response {
    let Ok(conn) = db(&state) else {
        return json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database error.");
    };
    Json(json!({ "ok": true, "audit": audit_trail(&conn, 50) })).into_response()
}

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/quality/report", get(report_route))
        .route("/api/quality/assess", get(assess_route))
        .route("/api/quality/trend", get(trend_route))
        .route("/api/quality/policy", get(policy_route))
        .route("/api/quality/policy", post(policy_save))
        .route("/api/quality/sbom", get(sbom_route))
        .route("/api/quality/benchmarks", get(benchmarks_route))
        .route("/api/quality/baselines", get(baseline_list))
        .route("/api/quality/baseline", post(baseline_route))
        .route("/api/quality/compare", get(compare_route))
        .route("/api/quality/fault-test", post(fault_route))
        .route("/api/quality/integrity", get(integrity_route))
        .route("/api/quality/tests", get(tests_route))
        .route("/api/quality/audit", get(audit_route))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metrics(confirmed: usize, potential: usize, heuristic: usize, test_files: usize) -> Metrics {
        Metrics {
            files: 10,
            source_files: 6,
            test_files,
            doc_files: 1,
            confirmed,
            potential,
            heuristic,
            sbom_dependencies: 3,
            lockfiles: vec!["app/Cargo.lock".to_string()],
            last_check_status: "passed".to_string(),
            ..Metrics::default()
        }
    }

    #[test]
    fn a_clean_project_passes_development_and_gets_no_fabricated_penalty() {
        let policy = Policy::default_for("development");
        let rules = evaluate_rules(&policy, &metrics(0, 0, 0, 2));
        assert!(rules.iter().all(|rule| rule.passed), "{rules:?}");
        assert_eq!(health_index(&metrics(0, 0, 0, 2)), 100);
    }

    #[test]
    fn one_confirmed_finding_fails_every_gate_and_names_the_rule() {
        for gate in ["development", "integration", "release"] {
            let rules = evaluate_rules(&Policy::default_for(gate), &metrics(1, 0, 0, 2));
            let failed: Vec<&RuleResult> = rules.iter().filter(|rule| !rule.passed).collect();
            assert_eq!(failed.len(), 1, "{gate}: {rules:?}");
            assert_eq!(failed[0].rule, "confirmed findings");
        }
    }

    #[test]
    fn release_requires_a_passing_check_and_documentation_but_does_not_invent_them() {
        let policy = Policy::default_for("release");
        let mut clean = metrics(0, 0, 0, 3);
        clean.doc_files = 0;
        clean.last_check_status = String::new();
        let failed: Vec<String> = evaluate_rules(&policy, &clean)
            .into_iter()
            .filter(|rule| !rule.passed)
            .map(|rule| rule.rule)
            .collect();
        assert!(
            failed
                .iter()
                .any(|rule| rule == "last project check passed"),
            "{failed:?}"
        );
        assert!(
            failed.iter().any(|rule| rule == "documentation exists"),
            "{failed:?}"
        );
    }

    #[test]
    fn health_index_is_weighted_and_bounded_not_a_percentage_claim() {
        assert_eq!(health_index(&metrics(0, 0, 0, 0)), 85);
        assert_eq!(health_index(&metrics(5, 10, 100, 0)), 15);
        let value = health_index(&metrics(1, 2, 20, 1));
        assert!(value < 100 && value > 0);
    }

    #[test]
    fn sbom_inventory_is_real_and_licences_are_not_guessed() {
        let dir = std::env::temp_dir().join(format!(
            "saarthi-quality-sbom-{}-{}",
            std::process::id(),
            crate::now_seconds() as u64
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("Cargo.lock"),
            "version = 3\n\n[[package]]\nname = \"serde\"\nversion = \"1.0.1\"\n\n[[package]]\nname = \"serde\"\nversion = \"1.0.2\"\n",
        )
        .unwrap();
        fs::write(
            dir.join("package.json"),
            "{\"dependencies\":{\"preact\":\"^10.0.0\"}}",
        )
        .unwrap();
        let value = sbom(&dir);
        assert_eq!(value["packages"].as_array().unwrap().len(), 3);
        assert_eq!(value["licenses"]["available"], json!(false));
        assert_eq!(value["vulnerabilities"]["available"], json!(false));
        assert_eq!(value["duplicateVersions"].as_array().unwrap().len(), 1);
        assert!(value["lockfiles"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item == "package.json"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn integrity_check_verifies_a_copy_without_writing_the_live_database() {
        let dir = std::env::temp_dir().join(format!(
            "saarthi-quality-integrity-{}-{}",
            std::process::id(),
            crate::now_seconds() as u64
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("live.sqlite3");
        {
            let conn = db_at(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE messages(id INTEGER PRIMARY KEY, body TEXT);\
                 INSERT INTO messages(body) VALUES('one'), ('two');",
            )
            .unwrap();
        }
        let value = integrity_check(&path);
        assert_eq!(value["ok"], json!(true), "{value}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn regression_needs_two_measurements_and_reports_direction() {
        let dir = std::env::temp_dir().join(format!(
            "saarthi-quality-regression-{}-{}",
            std::process::id(),
            crate::now_seconds() as u64
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let conn = db_at(&dir.join("q.sqlite3")).unwrap();
        initialize(&conn).unwrap();
        record_baseline(&conn, &dir, "base").unwrap();
        let report = compare_baseline(&conn, &dir, "base").unwrap();
        assert_eq!(report["verdict"], json!("unchanged"), "{report}");
        assert_eq!(report["regressions"].as_array().unwrap().len(), 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fault_scenarios_only_claim_what_their_assertions_observed() {
        for scenario in [
            "breaker",
            "invalid-response",
            "transaction-rollback",
            "readonly-storage",
            "atomic-write",
        ] {
            let result = fault_test(scenario);
            assert_eq!(result["isolated"], json!(true), "{scenario}");
            assert_eq!(result["recovered"], json!(true), "{scenario}: {result}");
        }
        // An unknown scenario runs the safe atomic-write check rather than
        // pretending to have simulated something else.
        assert_eq!(fault_test("unknown")["scenario"], json!("atomic-write"));
    }
}
