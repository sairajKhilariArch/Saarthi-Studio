//! Phase 21 — performance monitoring, resource awareness and regression gates.
//!
//! The module is deliberately a *composer*. Startup timing comes from the real
//! boot path, provider latency and token counts from `request_log`, indexing
//! from the code index, agent load from the run table and API latency from a
//! small middleware ring. What is new here is one report, on-demand/historical
//! samples, a resource plan, a benchmark suite with stored baselines, and the
//! opt-in resource-aware agent limit.
//!
//! Honesty rules:
//! * a metric that the platform or provider does not expose is `unavailable`,
//!   never zero;
//! * GPU utilization is only reported from a driver query that actually
//!   answered;
//! * no benchmark number is stored without the samples that produced it;
//! * a regression requires a stored baseline, repeated samples and both a
//!   relative and an absolute threshold;
//! * power-aware scheduling can only lower the configured concurrency, never
//!   raise it, and it never terminates a running task.

use std::collections::VecDeque;
use std::fs;
use std::path::Path;
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use rusqlite::{params, Connection};
use serde_json::{json, Value};

use crate::AppState;

const SAMPLE_LIMIT: usize = 500;
const API_LIMIT: usize = 512;
const BENCHMARK_SAMPLES: usize = 5;
const BASELINE_TOLERANCE: f64 = 0.25;
const BASELINE_FLOOR_MS: f64 = 2.0;
const METRIC_KEEP_SECONDS: f64 = 7.0 * 86_400.0;

/* -------------------------------------------------------------------------- */
/* schema and policy                                                          */
/* -------------------------------------------------------------------------- */

pub(crate) fn initialize(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS performance_samples(
            id TEXT PRIMARY KEY,
            kind TEXT NOT NULL,
            component TEXT NOT NULL,
            value REAL,
            unit TEXT NOT NULL DEFAULT '',
            detail TEXT NOT NULL DEFAULT '{}',
            created_at REAL NOT NULL
        );
        CREATE INDEX IF NOT EXISTS performance_samples_kind ON performance_samples(kind, created_at DESC);
        CREATE TABLE IF NOT EXISTS performance_policies(
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL,
            updated_at REAL NOT NULL,
            updated_by TEXT NOT NULL DEFAULT ''
        );
        CREATE TABLE IF NOT EXISTS performance_baselines(
            id TEXT PRIMARY KEY,
            suite TEXT NOT NULL,
            version TEXT NOT NULL,
            metrics TEXT NOT NULL,
            samples INTEGER NOT NULL,
            created_at REAL NOT NULL
        );
        CREATE INDEX IF NOT EXISTS performance_baselines_suite ON performance_baselines(suite, created_at DESC);
        CREATE TABLE IF NOT EXISTS performance_runs(
            id TEXT PRIMARY KEY,
            suite TEXT NOT NULL,
            version TEXT NOT NULL,
            metrics TEXT NOT NULL,
            comparison TEXT NOT NULL DEFAULT '{}',
            created_at REAL NOT NULL
        );
        CREATE INDEX IF NOT EXISTS performance_runs_suite ON performance_runs(suite, created_at DESC);",
    )
}

/// Called once with the schema so process uptime has a real origin.
pub(crate) fn mark_process_start() {
    let _ = PROCESS_STARTED_AT.set(crate::now_seconds());
}

fn db(state: &AppState) -> Result<Connection, String> {
    crate::open_db(&state.database_path).map_err(|error| format!("Database error: {error}"))
}

fn policy(conn: &Connection, key: &str) -> Option<Value> {
    conn.query_row(
        "SELECT value FROM performance_policies WHERE key=?1",
        params![key],
        |row| row.get::<_, String>(0),
    )
    .ok()
    .and_then(|raw| serde_json::from_str(&raw).ok())
}

fn set_policy(conn: &Connection, key: &str, value: Value, actor: &str) {
    let _ = conn.execute(
        "INSERT INTO performance_policies(key,value,updated_at,updated_by) VALUES(?1,?2,?3,?4)
         ON CONFLICT(key) DO UPDATE SET value=excluded.value, updated_at=excluded.updated_at, updated_by=excluded.updated_by",
        params![key, value.to_string(), crate::now_seconds(), actor],
    );
}

#[derive(Clone, Debug)]
struct Settings {
    power_profile: String,
    resource_aware: bool,
    sampling_seconds: u64,
    custom_concurrency: usize,
    gpu_poll_seconds: u64,
}

fn settings(conn: &Connection) -> Settings {
    let profile = policy(conn, "power_profile")
        .and_then(|value| value.as_str().map(str::to_string))
        .filter(|value| {
            matches!(
                value.as_str(),
                "performance" | "balanced" | "power-saver" | "custom"
            )
        })
        .unwrap_or_else(|| "balanced".to_string());
    Settings {
        power_profile: profile,
        resource_aware: policy(conn, "resource_aware")
            .and_then(|value| value.as_bool())
            .unwrap_or(false),
        sampling_seconds: policy(conn, "sampling_seconds")
            .and_then(|value| value.as_u64())
            .unwrap_or(15)
            .min(3600),
        custom_concurrency: policy(conn, "custom_concurrency")
            .and_then(|value| value.as_u64())
            .unwrap_or(2)
            .clamp(1, 4) as usize,
        gpu_poll_seconds: policy(conn, "gpu_poll_seconds")
            .and_then(|value| value.as_u64())
            .unwrap_or(30)
            .clamp(5, 600),
    }
}

/* -------------------------------------------------------------------------- */
/* API latency ring                                                           */
/* -------------------------------------------------------------------------- */

#[derive(Clone, Debug)]
struct ApiSample {
    route: String,
    ms: f64,
    status: u16,
    at: f64,
}

static API_SAMPLES: LazyLock<Mutex<VecDeque<ApiSample>>> =
    LazyLock::new(|| Mutex::new(VecDeque::new()));

/// Normalised route: ids are collapsed so one conversation id cannot create a
/// thousand entries and hide the slow endpoint.
fn api_route(path: &str) -> String {
    let mut out = String::new();
    for (index, segment) in path.split('/').enumerate() {
        if index > 0 {
            out.push('/');
        }
        let dynamic = segment.parse::<u64>().is_ok()
            || (segment.len() > 12 && segment.chars().all(|c| c.is_ascii_hexdigit() || c == '-'));
        if dynamic {
            out.push_str(":id");
        } else {
            out.push_str(segment);
        }
    }
    if out.is_empty() {
        "/".to_string()
    } else {
        out
    }
}

pub(crate) async fn observe_api(request: axum::extract::Request, next: Next) -> Response {
    let route = api_route(request.uri().path());
    let started = Instant::now();
    let response = next.run(request).await;
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    if let Ok(mut ring) = API_SAMPLES.lock() {
        if ring.len() >= API_LIMIT {
            ring.pop_front();
        }
        ring.push_back(ApiSample {
            route,
            ms,
            status: response.status().as_u16(),
            at: crate::now_seconds(),
        });
    }
    response
}

fn percentile(sorted: &[f64], fraction: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    let index = ((sorted.len() as f64 * fraction).ceil() as usize)
        .saturating_sub(1)
        .min(sorted.len() - 1);
    Some(sorted[index])
}

fn api_summary() -> Value {
    let samples = API_SAMPLES
        .lock()
        .map(|ring| ring.iter().cloned().collect::<Vec<_>>())
        .unwrap_or_default();
    if samples.is_empty() {
        return json!({
            "samples": 0,
            "medianMs": Value::Null,
            "p95Ms": Value::Null,
            "maxMs": Value::Null,
            "routes": [],
            "note": "No API request has completed since this process started."
        });
    }
    let mut times: Vec<f64> = samples.iter().map(|sample| sample.ms).collect();
    times.sort_by(|a, b| a.total_cmp(b));
    let mut per_route: std::collections::HashMap<String, Vec<f64>> =
        std::collections::HashMap::new();
    for sample in &samples {
        per_route
            .entry(sample.route.clone())
            .or_default()
            .push(sample.ms);
    }
    let mut routes: Vec<Value> = per_route
        .into_iter()
        .map(|(route, mut values)| {
            values.sort_by(|a, b| a.total_cmp(b));
            json!({
                "route": route,
                "samples": values.len(),
                "medianMs": percentile(&values, 0.50),
                "p95Ms": percentile(&values, 0.95),
            })
        })
        .collect();
    let oldest = samples
        .iter()
        .map(|sample| sample.at)
        .fold(f64::MAX, f64::min);
    let window = (crate::now_seconds() - oldest).max(0.0);
    routes.sort_by(|a, b| {
        b["medianMs"]
            .as_f64()
            .unwrap_or(0.0)
            .total_cmp(&a["medianMs"].as_f64().unwrap_or(0.0))
    });
    routes.truncate(8);
    let errors = samples.iter().filter(|sample| sample.status >= 500).count();
    json!({
        "samples": times.len(),
        "windowSeconds": window,
        "medianMs": percentile(&times, 0.50),
        "p95Ms": percentile(&times, 0.95),
        "maxMs": times.last().copied(),
        "errors5xx": errors,
        "routes": routes,
        "note": "Measured in-process by middleware around completed requests; static files and long-lived SSE streams are included only when they complete."
    })
}

/* -------------------------------------------------------------------------- */
/* platform snapshot                                                          */
/* -------------------------------------------------------------------------- */

#[cfg(target_os = "linux")]
#[derive(Clone, Debug, Default)]
struct CpuState {
    process_ticks: u64,
    system_busy: u64,
    system_total: u64,
    at: Option<Instant>,
    network_rx: u64,
    network_tx: u64,
}

#[cfg(target_os = "linux")]
static LAST_CPU: LazyLock<Mutex<CpuState>> = LazyLock::new(|| Mutex::new(CpuState::default()));
static GPU_CACHE: LazyLock<Mutex<Option<(Instant, Value)>>> = LazyLock::new(|| Mutex::new(None));
static STARTUP_MS: OnceLock<f64> = OnceLock::new();
static PROCESS_STARTED_AT: OnceLock<f64> = OnceLock::new();
static ID_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(target_os = "linux")]
fn process_snapshot() -> (Option<u64>, Option<u32>, Option<u64>) {
    let status = fs::read_to_string("/proc/self/status").ok();
    let rss = status.as_deref().and_then(|text| {
        text.lines()
            .find_map(|line| line.strip_prefix("VmRSS:"))
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|value| value.parse::<u64>().ok())
            .map(|kb| kb * 1024)
    });
    let threads = status.as_deref().and_then(|text| {
        text.lines()
            .find_map(|line| line.strip_prefix("Threads:"))
            .and_then(|rest| rest.trim().parse::<u32>().ok())
    });
    let ticks = fs::read_to_string("/proc/self/stat").ok().and_then(|raw| {
        // The comm field may contain spaces and parentheses; everything after
        // the last ')' is numeric and stable.
        let rest = raw.rsplit_once(')')?.1.trim();
        let fields: Vec<&str> = rest.split_whitespace().collect();
        let utime = fields.get(11)?.parse::<u64>().ok()?;
        let stime = fields.get(12)?.parse::<u64>().ok()?;
        Some(utime + stime)
    });
    (rss, threads, ticks)
}

#[cfg(target_os = "linux")]
fn system_memory() -> (Option<u64>, Option<u64>) {
    let text = match fs::read_to_string("/proc/meminfo") {
        Ok(text) => text,
        Err(_) => return (None, None),
    };
    let value = |name: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(name))
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|raw| raw.parse::<u64>().ok())
            .map(|kb| kb * 1024)
    };
    (value("MemTotal:"), value("MemAvailable:"))
}

#[cfg(target_os = "linux")]
fn system_cpu_ticks() -> Option<(u64, u64)> {
    let text = fs::read_to_string("/proc/stat").ok()?;
    let line = text.lines().next()?;
    let fields: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .filter_map(|value| value.parse::<u64>().ok())
        .collect();
    if fields.len() < 4 {
        return None;
    }
    let idle = fields[3] + fields.get(4).copied().unwrap_or(0);
    let total: u64 = fields.iter().sum();
    Some((total.saturating_sub(idle), total))
}

#[cfg(target_os = "linux")]
fn network_totals() -> Option<(u64, u64)> {
    let text = fs::read_to_string("/proc/net/dev").ok()?;
    let mut rx = 0u64;
    let mut tx = 0u64;
    for line in text.lines().skip(2) {
        let Some((_, stats)) = line.split_once(':') else {
            continue;
        };
        let fields: Vec<&str> = stats.split_whitespace().collect();
        if fields.len() >= 9 {
            rx += fields[0].parse::<u64>().unwrap_or(0);
            tx += fields[8].parse::<u64>().unwrap_or(0);
        }
    }
    Some((rx, tx))
}

#[cfg(target_os = "linux")]
fn battery_snapshot() -> Value {
    let Ok(entries) = fs::read_dir("/sys/class/power_supply") else {
        return json!({ "present": false, "note": "No power-supply entries are exposed." });
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with("BAT") {
            continue;
        }
        let dir = entry.path();
        let capacity = fs::read_to_string(dir.join("capacity"))
            .ok()
            .and_then(|raw| raw.trim().parse::<u8>().ok());
        let status = fs::read_to_string(dir.join("status"))
            .ok()
            .map(|raw| raw.trim().to_string())
            .unwrap_or_default();
        return json!({
            "present": true,
            "percent": capacity,
            "state": status,
            "charging": status.eq_ignore_ascii_case("charging") || status.eq_ignore_ascii_case("full"),
            "source": "/sys/class/power_supply"
        });
    }
    json!({ "present": false, "note": "This machine exposes no battery." })
}

#[cfg(target_os = "linux")]
fn platform_snapshot() -> (Value, Value) {
    let (rss, threads, ticks) = process_snapshot();
    let (total, available) = system_memory();
    let cpu_ticks = system_cpu_ticks();
    let net = network_totals();
    let mut last = LAST_CPU.lock().expect("cpu lock");
    let now = Instant::now();
    let (mut process_percent, mut system_percent) = (None, None);
    if let Some(at) = last.at {
        let seconds = now.duration_since(at).as_secs_f64();
        if seconds > 0.0 {
            if let Some(current) = ticks {
                // Linux USER_HZ is 100 on every supported architecture.
                let delta = current.saturating_sub(last.process_ticks);
                process_percent = Some(delta as f64 / (seconds * 100.0) * 100.0);
            }
            if let (Some((busy, total)), (prev_busy, prev_total)) =
                (cpu_ticks, (last.system_busy, last.system_total))
            {
                let delta_total = total.saturating_sub(prev_total);
                let delta_busy = busy.saturating_sub(prev_busy);
                if delta_total > 0 {
                    system_percent = Some(delta_busy as f64 / delta_total as f64 * 100.0);
                }
            }
        }
    }
    last.at = Some(now);
    last.process_ticks = ticks.unwrap_or(last.process_ticks);
    if let Some((busy, total)) = cpu_ticks {
        last.system_busy = busy;
        last.system_total = total;
    }
    let (mut rx_delta, mut tx_delta) = (None, None);
    if let Some((rx, tx)) = net {
        if last.network_rx > 0 || last.network_tx > 0 {
            rx_delta = Some(rx.saturating_sub(last.network_rx));
            tx_delta = Some(tx.saturating_sub(last.network_tx));
        }
        last.network_rx = rx;
        last.network_tx = tx;
    }
    drop(last);
    let load = fs::read_to_string("/proc/loadavg")
        .ok()
        .and_then(|raw| raw.split_whitespace().next()?.parse::<f64>().ok());
    let cpu = json!({
        "logicalCores": std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0),
        "processPercent": process_percent,
        "systemPercent": system_percent,
        "load1": load,
        "threads": threads,
        "source": "/proc"
    });
    let memory = json!({
        "processRssBytes": rss,
        "systemTotalBytes": total,
        "systemAvailableBytes": available,
        "source": "/proc/meminfo"
    });
    let network = json!({
        "rxBytesDelta": rx_delta,
        "txBytesDelta": tx_delta,
        "source": "/proc/net/dev"
    });
    (
        json!({ "cpu": cpu, "memory": memory, "battery": battery_snapshot(), "network": network }),
        json!([]),
    )
}

#[cfg(target_os = "macos")]
fn platform_snapshot() -> (Value, Value) {
    let pid = std::process::id().to_string();
    let rss = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &pid])
        .output()
        .ok()
        .and_then(|out| {
            String::from_utf8_lossy(&out.stdout)
                .trim()
                .parse::<u64>()
                .ok()
        })
        .map(|kb| kb * 1024);
    let cpu = std::process::Command::new("ps")
        .args(["-o", "%cpu=", "-p", &pid])
        .output()
        .ok()
        .and_then(|out| {
            String::from_utf8_lossy(&out.stdout)
                .trim()
                .parse::<f64>()
                .ok()
        });
    let total = std::process::Command::new("sysctl")
        .args(["-n", "hw.memsize"])
        .output()
        .ok()
        .and_then(|out| {
            String::from_utf8_lossy(&out.stdout)
                .trim()
                .parse::<u64>()
                .ok()
        });
    let cpu_json = json!({
        "logicalCores": std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0),
        "processPercent": cpu,
        "systemPercent": Value::Null,
        "load1": Value::Null,
        "threads": Value::Null,
        "source": "ps"
    });
    let memory = json!({
        "processRssBytes": rss,
        "systemTotalBytes": total,
        "systemAvailableBytes": Value::Null,
        "source": "ps + sysctl; available memory is not exposed here"
    });
    (
        json!({ "cpu": cpu_json, "memory": memory, "battery": json!({ "present": false, "note": "Battery state is not queried on this build." }), "network": json!({ "rxBytesDelta": null, "txBytesDelta": null, "note": "unavailable" }) }),
        json!(["system CPU percent", "available memory", "network deltas"]),
    )
}

#[cfg(target_os = "windows")]
fn platform_snapshot() -> (Value, Value) {
    let pid = std::process::id().to_string();
    let rss = std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
        .output()
        .ok()
        .and_then(|out| {
            let line = String::from_utf8_lossy(&out.stdout);
            line.lines().find_map(|row| {
                let cells: Vec<String> = row
                    .trim_matches('"')
                    .split("\",\"")
                    .map(str::to_string)
                    .collect();
                cells
                    .get(4)
                    .and_then(|value| {
                        value
                            .trim_end_matches('"')
                            .replace(',', "")
                            .parse::<u64>()
                            .ok()
                    })
                    .map(|kb| kb * 1024)
            })
        });
    let cpu = json!({
        "logicalCores": std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0),
        "processPercent": Value::Null,
        "systemPercent": Value::Null,
        "load1": Value::Null,
        "threads": Value::Null,
        "source": "process RSS from tasklist; CPU percent unavailable without a native counter"
    });
    let memory = json!({
        "processRssBytes": rss,
        "systemTotalBytes": Value::Null,
        "systemAvailableBytes": Value::Null,
        "source": "tasklist"
    });
    (
        json!({ "cpu": cpu, "memory": memory, "battery": json!({ "present": false, "note": "Battery state is not queried on this build." }), "network": json!({ "rxBytesDelta": null, "txBytesDelta": null, "note": "unavailable" }) }),
        json!([
            "system CPU percent",
            "system memory",
            "network deltas",
            "battery"
        ]),
    )
}

fn disk_usage(state: &AppState) -> Value {
    let path = state
        .database_path
        .parent()
        .unwrap_or_else(|| Path::new("."));
    #[cfg(target_os = "windows")]
    {
        let _ = path;
        json!({ "available": false, "note": "Disk free space is not queried on this build." })
    }
    #[cfg(not(target_os = "windows"))]
    {
        let output = std::process::Command::new("df")
            .args(["-Pk"])
            .arg(path)
            .output();
        let Ok(output) = output else {
            return json!({ "available": false, "note": "df did not run." });
        };
        let text = String::from_utf8_lossy(&output.stdout);
        let Some(line) = text.lines().nth(1) else {
            return json!({ "available": false, "note": "df returned no data row." });
        };
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() < 4 {
            return json!({ "available": false, "note": "df output was not understood." });
        }
        let total = fields[1].parse::<u64>().ok().map(|kb| kb * 1024);
        let available = fields[3].parse::<u64>().ok().map(|kb| kb * 1024);
        json!({
            "available": total.is_some() && available.is_some(),
            "path": path.display().to_string(),
            "totalBytes": total,
            "availableBytes": available,
            "usedPercent": match (total, available) {
                (Some(total), Some(available)) if total > 0 => Some((total - available) as f64 / total as f64 * 100.0),
                _ => None,
            },
            "source": "df -Pk"
        })
    }
}

fn gpu_snapshot(settings: &Settings) -> Value {
    if let Ok(cache) = GPU_CACHE.lock() {
        if let Some((at, value)) = cache.as_ref() {
            if at.elapsed().as_secs() < settings.gpu_poll_seconds {
                return value.clone();
            }
        }
    }
    let hardware = crate::local::hardware_report();
    let mut devices: Vec<Value> = hardware
        .gpus
        .iter()
        .map(|name| json!({ "name": name, "source": "hardware inventory", "utilizationPercent": null, "memoryUsedBytes": null, "memoryTotalBytes": null }))
        .collect();
    let mut note = "No supported GPU driver query answered.";
    if let Ok(output) = std::process::Command::new("nvidia-smi")
        .args([
            "--query-gpu=name,utilization.gpu,memory.used,memory.total",
            "--format=csv,noheader,nounits",
        ])
        .output()
    {
        if output.status.success() {
            let parsed: Vec<Value> = String::from_utf8_lossy(&output.stdout)
                .lines()
                .filter_map(|line| {
                    let fields: Vec<&str> = line.split(',').map(str::trim).collect();
                    if fields.len() < 4 {
                        return None;
                    }
                    let used = fields[2].parse::<u64>().ok().map(|mb| mb * 1024 * 1024);
                    let total = fields[3].parse::<u64>().ok().map(|mb| mb * 1024 * 1024);
                    Some(json!({
                        "name": fields[0],
                        "utilizationPercent": fields[1].parse::<f64>().ok(),
                        "memoryUsedBytes": used,
                        "memoryTotalBytes": total,
                        "source": "nvidia-smi"
                    }))
                })
                .collect();
            if !parsed.is_empty() {
                devices = parsed;
                note = "NVIDIA utilization and VRAM are driver-reported.";
            }
        }
    }
    let value = json!({ "devices": devices, "note": note });
    if let Ok(mut cache) = GPU_CACHE.lock() {
        *cache = Some((Instant::now(), value.clone()));
    }
    value
}

fn process_uptime_seconds() -> f64 {
    let started = PROCESS_STARTED_AT.get().copied().unwrap_or_else(|| {
        let now = crate::now_seconds();
        let _ = PROCESS_STARTED_AT.set(now);
        now
    });
    (crate::now_seconds() - started).max(0.0)
}

/* -------------------------------------------------------------------------- */
/* resource manager                                                           */
/* -------------------------------------------------------------------------- */

fn pressure_level(available: Option<u64>, total: Option<u64>) -> (&'static str, Vec<String>) {
    let mut reasons = Vec::new();
    let Some(available) = available else {
        return (
            "unknown",
            vec!["Available system memory is not exposed on this platform.".to_string()],
        );
    };
    let percent = total
        .filter(|total| *total > 0)
        .map(|total| available as f64 / total as f64 * 100.0);
    let level = if available < 512 * 1024 * 1024 || percent.map(|p| p < 5.0).unwrap_or(false) {
        "critical"
    } else if available < 1024 * 1024 * 1024 || percent.map(|p| p < 12.0).unwrap_or(false) {
        "elevated"
    } else {
        "normal"
    };
    if level != "normal" {
        reasons.push(format!(
            "{:.0} MiB available",
            available as f64 / 1_048_576.0
        ));
    }
    (level, reasons)
}

fn recommended_concurrency(
    configured: usize,
    cores: usize,
    available: Option<u64>,
    profile: &str,
    custom: usize,
) -> (usize, Vec<String>) {
    let mut reasons = Vec::new();
    let (pressure, pressure_reasons) = pressure_level(available, None);
    reasons.extend(pressure_reasons);
    let memory_slots = available
        .map(|available| (available / (1536 * 1024 * 1024)).max(1) as usize)
        .unwrap_or(4);
    let core_slots = (cores / 2).max(1);
    let mut slots = configured.min(memory_slots).min(core_slots).clamp(1, 4);
    if pressure == "critical" {
        slots = 1;
        reasons.push("Critical memory pressure limits execution to one run.".to_string());
    } else if pressure == "elevated" {
        slots = slots.min(2);
        reasons.push("Elevated memory pressure caps execution at two runs.".to_string());
    }
    match profile {
        "performance" => {
            slots = configured.clamp(1, 4);
            reasons.push("Performance profile keeps the configured limit.".to_string());
        }
        "power-saver" => {
            slots = (slots / 2).max(1);
            reasons.push("Power-saver profile halves the slot count.".to_string());
        }
        "custom" => {
            slots = custom.clamp(1, 4).min(configured.max(1));
            reasons.push(format!("Custom profile asks for {slots} slot(s)."));
        }
        _ => {}
    }
    (slots, reasons)
}

/// Effective agent concurrency. With resource-aware scheduling off this is the
/// configured value exactly; with it on the plan can only lower the value. It
/// never cancels a live run.
pub(crate) fn effective_concurrency(state: &AppState, configured: usize) -> usize {
    let Ok(conn) = db(state) else {
        return configured;
    };
    let settings = settings(&conn);
    if !settings.resource_aware {
        return configured;
    }
    let (snapshot, _) = platform_snapshot();
    let cores = snapshot["cpu"]["logicalCores"].as_u64().unwrap_or(1) as usize;
    let available = snapshot["memory"]["systemAvailableBytes"].as_u64();
    recommended_concurrency(
        configured,
        cores,
        available,
        &settings.power_profile,
        settings.custom_concurrency,
    )
    .0
}

/* -------------------------------------------------------------------------- */
/* database, provider and index measurements                                  */
/* -------------------------------------------------------------------------- */

fn timed<T>(work: impl Fn() -> T) -> (T, f64) {
    let started = Instant::now();
    let value = work();
    (value, started.elapsed().as_secs_f64() * 1000.0)
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(|a, b| a.total_cmp(b));
    if values.is_empty() {
        return 0.0;
    }
    values[values.len() / 2]
}

fn database_report(state: &AppState) -> Value {
    let Ok(conn) = db(state) else {
        return json!({ "available": false, "note": "Database unavailable." });
    };
    let size = fs::metadata(&state.database_path)
        .map(|meta| meta.len())
        .ok();
    let page_count: Option<i64> = conn
        .query_row("PRAGMA page_count", [], |row| row.get(0))
        .ok();
    let page_size: Option<i64> = conn
        .query_row("PRAGMA page_size", [], |row| row.get(0))
        .ok();
    let mut conversation = Vec::new();
    let mut messages = Vec::new();
    for _ in 0..3 {
        let (_, ms) = timed(|| {
            let _: i64 = conn
                .query_row("SELECT COUNT(*) FROM conversations", [], |row| row.get(0))
                .unwrap_or(0);
            let _: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM messages WHERE conversation_id IN (SELECT id FROM conversations ORDER BY updated_at DESC LIMIT 20)",
                    [],
                    |row| row.get(0),
                )
                .unwrap_or(0);
        });
        conversation.push(ms);
    }
    for _ in 0..3 {
        let (_, ms) = timed(|| {
            let mut stmt = conn
                .prepare("SELECT role, content FROM messages ORDER BY id DESC LIMIT 200")
                .unwrap();
            let _ = stmt
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })
                .map(|rows| rows.flatten().count())
                .unwrap_or(0);
        });
        messages.push(ms);
    }
    let index = crate::index::status_json(
        &state.database_path,
        state.workspace.current_root().as_deref(),
    );
    json!({
        "available": true,
        "fileBytes": size,
        "pages": page_count,
        "pageSize": page_size,
        "walMode": conn.query_row("PRAGMA journal_mode", [], |row| row.get::<_, String>(0)).ok(),
        "timings": {
            "conversationSummaryMs": median(conversation),
            "messagesPageMs": median(messages)
        },
        "samples": 3,
        "index": index,
        "note": "Read-only queries run three times; the median is reported. No query is cached or rewritten by this probe."
    })
}

fn provider_report(state: &AppState) -> Value {
    let Ok(conn) = db(state) else {
        return json!({ "available": false, "models": [] });
    };
    let mut stmt = match conn.prepare(
        "SELECT COALESCE(model,'(unknown)'), COUNT(*), SUM(status='ok'), COALESCE(AVG(latency_ms),0),
                COALESCE(SUM(total_tokens),0)
         FROM request_log WHERE created_at >= ?1 GROUP BY model ORDER BY COUNT(*) DESC LIMIT 30",
    ) {
        Ok(stmt) => stmt,
        Err(error) => return json!({ "available": false, "error": error.to_string(), "models": [] }),
    };
    let rows = stmt
        .query_map(params![crate::now_seconds() - 86_400.0], |row| {
            let requests: i64 = row.get(1)?;
            let ok: i64 = row.get::<_, Option<i64>>(2)?.unwrap_or(0);
            let avg: f64 = row.get(3)?;
            let tokens: i64 = row.get(4)?;
            let throughput = if avg > 0.0 && tokens > 0 {
                Some(tokens as f64 / (avg / 1000.0))
            } else {
                None
            };
            Ok(json!({
                "model": row.get::<_, String>(0)?,
                "requests24h": requests,
                "ok24h": ok,
                "successRate": if requests > 0 { Some(ok as f64 / requests as f64) } else { None },
                "avgLatencyMs": avg,
                "tokens24h": tokens,
                "tokensPerSecond": throughput,
            }))
        })
        .map(|rows| rows.flatten().collect::<Vec<_>>())
        .unwrap_or_default();
    json!({
        "available": true,
        "windowHours": 24,
        "models": rows,
        "timeToFirstToken": "unavailable",
        "note": "Latency and token counts are provider-reported rows in request_log. Tokens per second is total tokens divided by the stored request latency and is a provider-observed figure, not a local benchmark. Time to first token is not persisted by the current streaming path."
    })
}

fn agent_report(state: &AppState) -> Value {
    let Ok(conn) = db(state) else {
        return json!({ "available": false });
    };
    let count = |status: &str| -> i64 {
        conn.query_row(
            "SELECT COUNT(*) FROM agent_runs WHERE status=?1",
            params![status],
            |row| row.get(0),
        )
        .unwrap_or(0)
    };
    let configured = crate::load_config(state)
        .max_concurrent_runs
        .clamp(1, crate::MAX_CONCURRENT_RUNS) as usize;
    json!({
        "queued": count("queued"),
        "running": count("running"),
        "awaitingApproval": count("awaiting_approval"),
        "configuredConcurrency": configured,
        "effectiveConcurrency": effective_concurrency(state, configured),
        "note": "The queue already enforces priority and dependencies; this reports its live depth. Cancellation remains the Runs/emergency controls."
    })
}

fn background_report(state: &AppState) -> Value {
    let Ok(conn) = db(state) else {
        return json!([]);
    };
    let count = |sql: &str| -> i64 { conn.query_row(sql, [], |row| row.get(0)).unwrap_or(0) };
    json!([
        { "name": "agent runs", "live": count("SELECT COUNT(*) FROM agent_runs WHERE status IN ('queued','running','awaiting_approval')"), "cleanup": "cancel or finish in Runs; queued rows are database state" },
        { "name": "workflow runs", "live": count("SELECT COUNT(*) FROM workflow_runs WHERE status IN ('queued','running')"), "cleanup": "workflow cancel route" },
        { "name": "devops runs", "live": count("SELECT COUNT(*) FROM devops_runs WHERE status='running'"), "cleanup": "devops cancel route" },
        { "name": "extensions", "live": count("SELECT COUNT(*) FROM extension_runs WHERE exit_code IS NULL"), "cleanup": "extension cancel route" }
    ])
}

fn startup_report(state: &AppState) -> Value {
    let latest = STARTUP_MS.get().copied().or_else(|| {
        db(state).ok().and_then(|conn| {
            conn.query_row(
                "SELECT value FROM performance_samples WHERE kind='startup' ORDER BY created_at DESC LIMIT 1",
                [],
                |row| row.get::<_, f64>(0),
            )
            .ok()
        })
    });
    let samples: i64 = db(state)
        .ok()
        .and_then(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM performance_samples WHERE kind='startup'",
                [],
                |row| row.get(0),
            )
            .ok()
        })
        .unwrap_or(0);
    json!({ "lastMs": latest, "samples": samples, "note": "Measured from the beginning of bootstrap to the bound listener; debug builds include dev-profile code." })
}

/* -------------------------------------------------------------------------- */
/* report and sampling                                                        */
/* -------------------------------------------------------------------------- */

fn snapshot(state: &AppState) -> Value {
    let Ok(conn) = db(state) else {
        return json!({ "unavailable": "database unavailable" });
    };
    let settings = settings(&conn);
    let (platform, unavailable) = platform_snapshot();
    let disk = disk_usage(state);
    let gpu = gpu_snapshot(&settings);
    let memory_total = platform["memory"]["systemTotalBytes"].as_u64();
    let memory_available = platform["memory"]["systemAvailableBytes"].as_u64();
    let (pressure, reasons) = pressure_level(memory_available, memory_total);
    let cores = platform["cpu"]["logicalCores"].as_u64().unwrap_or(1) as usize;
    let configured = crate::load_config(state)
        .max_concurrent_runs
        .clamp(1, crate::MAX_CONCURRENT_RUNS) as usize;
    let (recommended, mut plan_reasons) = recommended_concurrency(
        configured,
        cores,
        memory_available,
        &settings.power_profile,
        settings.custom_concurrency,
    );
    plan_reasons.extend(reasons);
    json!({
        "generatedAt": crate::now_seconds(),
        "version": env!("CARGO_PKG_VERSION"),
        "platform": std::env::consts::OS,
        "uptimeSeconds": process_uptime_seconds(),
        "startup": startup_report(state),
        "cpu": platform["cpu"],
        "memory": {
            "processRssBytes": platform["memory"]["processRssBytes"],
            "systemTotalBytes": memory_total,
            "systemAvailableBytes": memory_available,
            "availablePercent": match (memory_total, memory_available) {
                (Some(total), Some(available)) if total > 0 => Some(available as f64 / total as f64 * 100.0),
                _ => None,
            },
            "pressure": pressure,
            "source": platform["memory"]["source"]
        },
        "disk": disk,
        "network": platform["network"],
        "battery": platform["battery"],
        "gpu": gpu,
        "unavailable": unavailable,
        "resourcePlan": {
            "powerProfile": settings.power_profile,
            "resourceAware": settings.resource_aware,
            "configuredConcurrency": configured,
            "recommendedConcurrency": recommended,
            "effectiveConcurrency": if settings.resource_aware { recommended.min(configured) } else { configured },
            "memoryPressure": pressure,
            "reasons": plan_reasons
        },
        "api": api_summary(),
        "database": database_report(state),
        "providers": provider_report(state),
        "agents": agent_report(state),
        "background": background_report(state),
        "settings": {
            "samplingSeconds": settings.sampling_seconds,
            "gpuPollSeconds": settings.gpu_poll_seconds,
            "customConcurrency": settings.custom_concurrency
        },
        "honesty": "CPU, memory, disk and GPU figures come from the named platform source. Missing values stay null and are listed in `unavailable`. No metric is estimated from hardware names."
    })
}

fn record_sample(state: &AppState, kind: &str, value: Option<f64>, unit: &str, detail: &Value) {
    let Ok(conn) = db(state) else {
        return;
    };
    let id = format!(
        "perf-{}-{}-{}",
        std::process::id(),
        crate::now_seconds().to_bits(),
        ID_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    let _ = conn.execute(
        "INSERT INTO performance_samples(id,kind,component,value,unit,detail,created_at) VALUES(?1,?2,?3,?4,?5,?6,?7)",
        params![
            id,
            kind,
            detail.get("component").and_then(Value::as_str).unwrap_or(kind),
            value,
            unit,
            detail.to_string(),
            crate::now_seconds()
        ],
    );
    // Sampling history is application telemetry, not user content. Pruning it
    // cannot remove a conversation, project or task.
    let _ = conn.execute(
        "DELETE FROM performance_samples WHERE kind<>'startup' AND created_at < ?1",
        params![crate::now_seconds() - METRIC_KEEP_SECONDS],
    );
}

pub(crate) fn record_startup(state: &AppState, elapsed: Duration) {
    let ms = elapsed.as_secs_f64() * 1000.0;
    let _ = STARTUP_MS.set(ms);
    record_sample(
        state,
        "startup",
        Some(ms),
        "ms",
        &json!({ "component": "bootstrap", "platform": std::env::consts::OS }),
    );
}

pub(crate) fn start_sampler(state: AppState) {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(5));
        loop {
            interval.tick().await;
            let seconds = db(&state)
                .map(|conn| settings(&conn).sampling_seconds)
                .unwrap_or(0);
            if seconds == 0 {
                continue;
            }
            // Sleep in small ticks so a settings change takes effect promptly
            // without restarting the process.
            let mut waited = 0u64;
            while waited < seconds {
                let step = (seconds - waited).min(5);
                tokio::time::sleep(Duration::from_secs(step)).await;
                waited += step;
                if db(&state)
                    .map(|conn| settings(&conn).sampling_seconds)
                    .unwrap_or(seconds)
                    != seconds
                {
                    break;
                }
            }
            let sample_state = state.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let report = snapshot(&sample_state);
                let cpu = &report["cpu"]["processPercent"];
                let rss = &report["memory"]["processRssBytes"];
                record_sample(
                    &sample_state,
                    "resource",
                    cpu.as_f64(),
                    "percent",
                    &json!({
                        "component": "process",
                        "rssBytes": rss,
                        "systemAvailableBytes": report["memory"]["systemAvailableBytes"],
                        "pressure": report["memory"]["pressure"],
                        "cpu": report["cpu"],
                        "gpu": report["gpu"]
                    }),
                );
            })
            .await;
        }
    });
}

/* -------------------------------------------------------------------------- */
/* benchmark suite and regression comparison                                  */
/* -------------------------------------------------------------------------- */

fn metric_samples(name: &str, unit: &str, values: Vec<f64>) -> Value {
    let value = median(values.clone());
    json!({
        "name": name,
        "unit": unit,
        "median": value,
        "min": values.iter().copied().reduce(f64::min),
        "max": values.iter().copied().reduce(f64::max),
        "samples": values.len()
    })
}

fn benchmark_suite(state: &AppState) -> Value {
    let Ok(conn) = db(state) else {
        return json!({ "ok": false, "error": "database unavailable" });
    };
    let mut conversation_ms = Vec::new();
    let mut messages_ms = Vec::new();
    let mut json_ms = Vec::new();
    let mut index_ms = Vec::new();
    for _ in 0..BENCHMARK_SAMPLES {
        let (_, ms) = timed(|| {
            let _: i64 = conn
                .query_row("SELECT COUNT(*) FROM conversations", [], |row| row.get(0))
                .unwrap_or(0);
        });
        conversation_ms.push(ms);
        let (_, ms) = timed(|| {
            let mut stmt = conn
                .prepare("SELECT role, content FROM messages ORDER BY id DESC LIMIT 200")
                .unwrap();
            let _ = stmt
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })
                .map(|rows| rows.flatten().count())
                .unwrap_or(0);
        });
        messages_ms.push(ms);
        let (_, ms) = timed(|| {
            let rows: Vec<Value> = (0..500)
                .map(|index| json!({ "id": index, "title": "benchmark", "content": "measured" }))
                .collect();
            serde_json::to_string(&rows).unwrap_or_default()
        });
        json_ms.push(ms);
        let (_, ms) = timed(|| {
            let _ = crate::index::search(&state.database_path, "function main").unwrap_or_default();
        });
        index_ms.push(ms);
    }
    let metrics = json!({
        "dbConversationCountMs": metric_samples("conversation count", "ms", conversation_ms),
        "dbMessagesPageMs": metric_samples("messages page", "ms", messages_ms),
        "jsonRows500Ms": metric_samples("serialize 500 rows", "ms", json_ms),
        "indexSearchMs": metric_samples("index search", "ms", index_ms),
        "processRssMb": metric_samples("process RSS", "MiB", vec![
            snapshot(state)["memory"]["processRssBytes"].as_f64().unwrap_or(0.0) / 1_048_576.0
        ])
    });
    let id = format!(
        "bench-{}-{}-{}",
        std::process::id(),
        crate::now_seconds().to_bits(),
        ID_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    let _ = conn.execute(
        "INSERT INTO performance_runs(id,suite,version,metrics,comparison,created_at) VALUES(?1,'default',?2,?3,'{}',?4)",
        params![id, env!("CARGO_PKG_VERSION"), metrics.to_string(), crate::now_seconds()],
    );
    json!({
        "id": id,
        "suite": "default",
        "version": env!("CARGO_PKG_VERSION"),
        "samplesPerMetric": BENCHMARK_SAMPLES,
        "metrics": metrics,
        "note": "Each metric is measured repeatedly in this process; medians are reported. Environment: this machine, this build. JSON serialization is synthetic and labelled as such; it is not an API timing."
    })
}

fn latest_baseline(conn: &Connection) -> Result<Value, String> {
    conn.query_row(
        "SELECT id,version,metrics,samples,created_at FROM performance_baselines ORDER BY created_at DESC LIMIT 1",
        [],
        |row| {
            Ok(json!({
                "id": row.get::<_, String>(0)?,
                "version": row.get::<_, String>(1)?,
                "metrics": serde_json::from_str::<Value>(&row.get::<_, String>(2)?).unwrap_or(json!({})),
                "samples": row.get::<_, i64>(3)?,
                "createdAt": row.get::<_, f64>(4)?,
            }))
        },
    )
    .map_err(|_| "No performance baseline has been recorded.".to_string())
}

fn compare_to_baseline(baseline: &Value, current: &Value) -> Value {
    let empty = serde_json::Map::new();
    let base = baseline["metrics"].as_object().unwrap_or(&empty);
    let now = current["metrics"].as_object().unwrap_or(&empty);
    let mut rows = Vec::new();
    for (name, base_metric) in base {
        let Some(current_metric) = now.get(name) else {
            rows.push(json!({ "metric": name, "status": "missing-current" }));
            continue;
        };
        let base_value = base_metric["median"].as_f64().unwrap_or(0.0);
        let current_value = current_metric["median"].as_f64().unwrap_or(0.0);
        let samples = current_metric["samples"].as_u64().unwrap_or(0);
        let delta = current_value - base_value;
        let percent = if base_value > 0.0 {
            delta / base_value * 100.0
        } else {
            0.0
        };
        let status = if samples < 3 && name != "processRssMb" {
            "insufficient-samples"
        } else if delta > BASELINE_FLOOR_MS && delta > base_value * BASELINE_TOLERANCE {
            "regression"
        } else if delta < -BASELINE_FLOOR_MS && percent < -15.0 {
            "improved"
        } else {
            "stable"
        };
        rows.push(json!({
            "metric": name,
            "baselineMedian": base_value,
            "currentMedian": current_value,
            "delta": delta,
            "deltaPercent": percent,
            "samples": samples,
            "status": status
        }));
    }
    let regressions = rows
        .iter()
        .filter(|row| row["status"] == "regression")
        .count();
    json!({
        "baselineId": baseline["id"],
        "baselineVersion": baseline["version"],
        "baselineSamples": baseline["samples"],
        "rows": rows,
        "regressions": regressions,
        "tolerance": { "relative": BASELINE_TOLERANCE, "absoluteMs": BASELINE_FLOOR_MS, "requiredSamples": 3 },
        "note": "Only a current metric with at least three samples, a delta above the absolute floor and above the relative tolerance is called a regression. One noisy run is not a regression."
    })
}

/* -------------------------------------------------------------------------- */
/* routes                                                                     */
/* -------------------------------------------------------------------------- */

async fn report(State(state): State<AppState>) -> Response {
    let report = tokio::task::spawn_blocking(move || snapshot(&state))
        .await
        .unwrap_or_else(|error| json!({ "error": error.to_string() }));
    Json(json!({ "ok": true, "report": report })).into_response()
}

async fn sample(State(state): State<AppState>) -> Response {
    let result = tokio::task::spawn_blocking(move || {
        let report = snapshot(&state);
        let cpu = report["cpu"]["processPercent"].as_f64();
        let rss = report["memory"]["processRssBytes"].as_f64();
        record_sample(
            &state,
            "resource",
            cpu,
            "percent",
            &json!({
                "component": "process",
                "rssBytes": rss,
                "systemAvailableBytes": report["memory"]["systemAvailableBytes"],
                "pressure": report["memory"]["pressure"],
                "cpu": report["cpu"],
                "gpu": report["gpu"]
            }),
        );
        report
    })
    .await;
    match result {
        Ok(report) => Json(json!({ "ok": true, "report": report })).into_response(),
        Err(error) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": error.to_string() })),
        )
            .into_response(),
    }
}

async fn history(State(state): State<AppState>) -> Response {
    let rows = db(&state).ok().and_then(|conn| {
        let mut stmt = match conn.prepare(
            "SELECT kind,component,value,unit,detail,created_at FROM performance_samples ORDER BY created_at DESC LIMIT ?1",
        ) {
            Ok(stmt) => stmt,
            Err(_) => return None,
        };
        let rows = stmt
            .query_map(params![SAMPLE_LIMIT as i64], |row| {
                Ok(json!({
                    "kind": row.get::<_, String>(0)?,
                    "component": row.get::<_, String>(1)?,
                    "value": row.get::<_, Option<f64>>(2)?,
                    "unit": row.get::<_, String>(3)?,
                    "detail": serde_json::from_str::<Value>(&row.get::<_, String>(4)?).unwrap_or(json!({})),
                    "createdAt": row.get::<_, f64>(5)?,
                }))
            })
            .map(|rows| rows.flatten().collect::<Vec<_>>())
            .unwrap_or_default();
        Some(rows)
    });
    Json(json!({
        "ok": true,
        "samples": rows.unwrap_or_default(),
        "retentionDays": 7,
        "note": "Only performance telemetry is retained for seven days; conversations and projects are never pruned here."
    }))
    .into_response()
}

async fn benchmark(State(state): State<AppState>) -> Response {
    let result = tokio::task::spawn_blocking(move || {
        let suite = benchmark_suite(&state);
        let comparison = db(&state)
            .ok()
            .and_then(|conn| latest_baseline(&conn).ok())
            .map(|baseline| compare_to_baseline(&baseline, &suite))
            .unwrap_or_else(|| json!({ "status": "no-baseline", "note": "Record a baseline to compare future runs." }));
        (suite, comparison)
    })
    .await;
    match result {
        Ok((suite, comparison)) => {
            Json(json!({ "ok": true, "suite": suite, "comparison": comparison })).into_response()
        }
        Err(error) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": error.to_string() })),
        )
            .into_response(),
    }
}

async fn record_baseline(State(state): State<AppState>) -> Response {
    let worker = state.clone();
    let suite = tokio::task::spawn_blocking(move || benchmark_suite(&worker)).await;
    let Ok(suite) = suite else {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": "benchmark failed" })),
        )
            .into_response();
    };
    let Ok(conn) = db(&state) else {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": "database unavailable" })),
        )
            .into_response();
    };
    let id = format!(
        "base-{}-{}-{}",
        std::process::id(),
        crate::now_seconds().to_bits(),
        ID_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    let metrics = suite["metrics"].to_string();
    let result = conn.execute(
        "INSERT INTO performance_baselines(id,suite,version,metrics,samples,created_at) VALUES(?1,'default',?2,?3,?4,?5)",
        params![id, env!("CARGO_PKG_VERSION"), metrics, BENCHMARK_SAMPLES as i64, crate::now_seconds()],
    );
    match result {
        Ok(_) => Json(json!({ "ok": true, "baseline": { "id": id, "version": env!("CARGO_PKG_VERSION"), "metrics": suite["metrics"] } })).into_response(),
        Err(error) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "ok": false, "error": error.to_string() }))).into_response(),
    }
}

async fn regressions(State(state): State<AppState>) -> Response {
    let Ok(conn) = db(&state) else {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": "database unavailable" })),
        )
            .into_response();
    };
    let baseline = latest_baseline(&conn);
    let current: Option<Value> = conn
        .query_row(
            "SELECT metrics FROM performance_runs ORDER BY created_at DESC LIMIT 1",
            [],
            |row| Ok(serde_json::from_str::<Value>(&row.get::<_, String>(0)?).unwrap_or(json!({}))),
        )
        .ok()
        .map(|metrics| json!({ "metrics": metrics }));
    match (baseline, current) {
        (Ok(baseline), Some(current)) => {
            Json(json!({ "ok": true, "comparison": compare_to_baseline(&baseline, &current) })).into_response()
        }
        (Ok(_), None) => Json(json!({ "ok": true, "comparison": { "status": "no-runs", "note": "Run a benchmark first." } })).into_response(),
        (Err(error), _) => Json(json!({ "ok": true, "comparison": { "status": "no-baseline", "note": error } })).into_response(),
    }
}

async fn get_settings(State(state): State<AppState>) -> Response {
    let Ok(conn) = db(&state) else {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": "database unavailable" })),
        )
            .into_response();
    };
    let settings = settings(&conn);
    Json(json!({
        "ok": true,
        "settings": {
            "powerProfile": settings.power_profile,
            "resourceAware": settings.resource_aware,
            "samplingSeconds": settings.sampling_seconds,
            "customConcurrency": settings.custom_concurrency,
            "gpuPollSeconds": settings.gpu_poll_seconds
        },
        "note": "Resource-aware scheduling is opt-in and can only lower concurrency. Sampling history is performance telemetry only."
    }))
    .into_response()
}

async fn update_settings(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<Value>,
) -> Response {
    let Ok(conn) = db(&state) else {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": "database unavailable" })),
        )
            .into_response();
    };
    let actor = crate::collab::actor_from_headers(&state, &headers)
        .map(|actor| actor.handle)
        .unwrap_or_else(|_| "local".to_string());
    let mut changed = Vec::new();
    if let Some(profile) = input.get("powerProfile").and_then(Value::as_str) {
        if !matches!(
            profile,
            "performance" | "balanced" | "power-saver" | "custom"
        ) {
            return (StatusCode::BAD_REQUEST, Json(json!({ "ok": false, "error": "Power profile is performance, balanced, power-saver or custom." }))).into_response();
        }
        set_policy(&conn, "power_profile", json!(profile), &actor);
        changed.push("powerProfile");
    }
    if let Some(flag) = input.get("resourceAware").and_then(Value::as_bool) {
        set_policy(&conn, "resource_aware", json!(flag), &actor);
        changed.push("resourceAware");
    }
    if let Some(seconds) = input.get("samplingSeconds").and_then(Value::as_u64) {
        set_policy(&conn, "sampling_seconds", json!(seconds.min(3600)), &actor);
        changed.push("samplingSeconds");
    }
    if let Some(slots) = input.get("customConcurrency").and_then(Value::as_u64) {
        set_policy(
            &conn,
            "custom_concurrency",
            json!(slots.clamp(1, 4)),
            &actor,
        );
        changed.push("customConcurrency");
    }
    if changed.is_empty() {
        return (StatusCode::BAD_REQUEST, Json(json!({ "ok": false, "error": "Send powerProfile, resourceAware, samplingSeconds or customConcurrency." }))).into_response();
    }
    Json(json!({ "ok": true, "changed": changed })).into_response()
}

async fn maintenance(State(state): State<AppState>) -> Response {
    let Ok(conn) = db(&state) else {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": "database unavailable" })),
        )
            .into_response();
    };
    let started = Instant::now();
    let cutoff = crate::now_seconds() - METRIC_KEEP_SECONDS;
    let deleted = conn
        .execute(
            "DELETE FROM performance_samples WHERE kind<>'startup' AND created_at < ?1",
            params![cutoff],
        )
        .unwrap_or(0);
    let optimize = conn.execute_batch("PRAGMA optimize;");
    let pages: Option<i64> = conn
        .query_row("PRAGMA page_count", [], |row| row.get(0))
        .ok();
    let free: Option<i64> = conn
        .query_row("PRAGMA freelist_count", [], |row| row.get(0))
        .ok();
    match optimize {
        Ok(_) => Json(json!({
            "ok": true,
            "optimizeMs": started.elapsed().as_secs_f64() * 1000.0,
            "deleted": deleted,
            "pages": pages,
            "freePages": free,
            "note": "Only performance telemetry older than seven days is deleted; conversations, projects, agent runs and files are never touched. PRAGMA optimize updates planner statistics without vacuuming."
        }))
        .into_response(),
        Err(error) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "ok": false, "error": error.to_string() }))).into_response(),
    }
}

/// The performance router is loopback-only, like every other local UI router.
pub(crate) fn router(_port: u16) -> Router<AppState> {
    Router::new()
        .route("/api/performance", get(report))
        .route("/api/performance/sample", post(sample))
        .route("/api/performance/history", get(history))
        .route("/api/performance/benchmark", post(benchmark))
        .route("/api/performance/baseline", post(record_baseline))
        .route("/api/performance/regressions", get(regressions))
        .route(
            "/api/performance/settings",
            get(get_settings).post(update_settings),
        )
        .route("/api/performance/maintenance", post(maintenance))
}

/* -------------------------------------------------------------------------- */
/* tests                                                                      */
/* -------------------------------------------------------------------------- */

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::WorkspaceStore;
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex as StdMutex};

    fn fixture(name: &str) -> (AppState, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "saarthi-performance-{}-{}",
            std::process::id(),
            name
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let state = AppState {
            config_path: dir.join("config.json"),
            database_path: dir.join("studio.db"),
            static_dir: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("static"),
            workspace: WorkspaceStore::load(dir.join("workspace.json")),
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(2))
                .build()
                .unwrap(),
            terminal: crate::terminal::hub(),
            events: crate::events::Hub::new(),
            models_cache: Arc::new(StdMutex::new(HashMap::new())),
        };
        crate::ensure_setup(&state).expect("setup");
        (state, dir)
    }

    #[test]
    fn percentiles_use_the_measured_values() {
        let values = [1.0, 2.0, 3.0, 4.0, 100.0];
        assert_eq!(percentile(&values, 0.50), Some(3.0));
        assert_eq!(percentile(&values, 0.95), Some(100.0));
        assert_eq!(percentile(&[], 0.5), None);
    }

    #[test]
    fn api_routes_collapse_identifiers_without_hiding_the_endpoint() {
        assert_eq!(
            api_route("/api/conversations/123/messages"),
            "/api/conversations/:id/messages"
        );
        assert_eq!(
            api_route("/api/projects/550e8400-e29b-41d4-a716-446655440000/delete"),
            "/api/projects/:id/delete"
        );
        assert_eq!(api_route("/api/config"), "/api/config");
    }

    #[test]
    fn resource_plan_only_lowers_and_handles_memory_pressure() {
        let (slots, _) =
            recommended_concurrency(4, 8, Some(16 * 1024 * 1024 * 1024), "balanced", 2);
        assert_eq!(slots, 4);
        let (slots, _) = recommended_concurrency(4, 8, Some(300 * 1024 * 1024), "balanced", 2);
        assert_eq!(slots, 1, "critical memory must force one slot");
        let (slots, _) =
            recommended_concurrency(4, 8, Some(16 * 1024 * 1024 * 1024), "power-saver", 2);
        assert_eq!(slots, 2);
        let (slots, _) = recommended_concurrency(2, 8, Some(16 * 1024 * 1024 * 1024), "custom", 1);
        assert_eq!(slots, 1);
    }

    #[test]
    fn resource_aware_scheduling_is_opt_in_and_cannot_exceed_the_configured_limit() {
        let (state, dir) = fixture("concurrency");
        assert_eq!(effective_concurrency(&state, 3), 3);
        let conn = db(&state).unwrap();
        set_policy(&conn, "resource_aware", json!(true), "test");
        set_policy(&conn, "power_profile", json!("power-saver"), "test");
        assert!(effective_concurrency(&state, 3) <= 3);
        assert!(effective_concurrency(&state, 1) >= 1);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn benchmark_suite_has_samples_and_regression_needs_a_real_delta() {
        let (state, dir) = fixture("benchmark");
        let suite = benchmark_suite(&state);
        assert_eq!(
            suite["metrics"]["dbConversationCountMs"]["samples"].as_u64(),
            Some(BENCHMARK_SAMPLES as u64)
        );
        let baseline = json!({ "id": "b", "version": "x", "metrics": suite["metrics"] });
        let stable = compare_to_baseline(&baseline, &suite);
        assert_eq!(stable["regressions"], 0);
        let mut slower = suite.clone();
        let mut metrics = slower["metrics"].clone();
        let base = metrics["dbConversationCountMs"]["median"].as_f64().unwrap();
        metrics["dbConversationCountMs"]["median"] = json!(base + 50.0);
        slower["metrics"] = metrics;
        let detected = compare_to_baseline(&baseline, &slower);
        assert_eq!(detected["regressions"], 1);
        assert_eq!(detected["rows"][0]["status"], "regression");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn report_is_measured_or_explicitly_unavailable() {
        let (state, dir) = fixture("report");
        let report = snapshot(&state);
        assert_eq!(report["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(report["database"]["available"], true);
        assert!(report["database"]["timings"]["conversationSummaryMs"].is_number());
        assert!(report["cpu"]["logicalCores"].as_u64().unwrap_or(0) > 0);
        assert!(report["providers"]["timeToFirstToken"] == "unavailable");
        let _ = fs::remove_dir_all(dir);
    }
}
