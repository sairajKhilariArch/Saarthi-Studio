# Performance engineering and runtime optimization

This document describes the Phase 21 performance layer. Everything it reports is
either measured from the running process, read from a named operating-system
source, or explicitly `null` with a reason. No number is inferred from a hardware
name, and no benchmark result is written by hand.

## Audit and baseline method

Measurements were taken on the development machine (Linux, Rust `dev` profile,
mold unavailable so `RUSTFLAGS=""`), against the repository itself as the
workspace, with a scratch `FREE_AI_STUDIO_HOME`, router startup disabled, and a
config pointing at a deliberately unreachable local endpoint. Each timing used the
same script before and after the change; timings are wall-clock from the client.

| Measurement | 4.9.0 baseline | After Phase 21 | Conditions |
| --- | ---: | ---: | --- |
| Cold startup to `/api/health` | 119 ms (first run) / 297 ms (repeat) | 121 ms / 297 ms (two runs) | Binding and health poll included; debug build. The spread shows why one startup sample is not a benchmark. |
| Warm restart | 931 ms | 934 ms | Harness restarts immediately; port/bind timing dominates. Not used as an improvement claim. |
| Idle RSS | 109,432 KiB | 109,356–110,340 KiB (two runs) | 1 s after start, 33 threads. |
| Idle CPU | 0% | 0% | 2 s integer `/proc` tick sample. |
| `/api/config` median / p95 | 1.30 / 1.36 ms | 1.46 / 2.42 ms | 30 sequential requests; sub-millisecond scheduling noise, no claim. |
| Full index refresh | 1,526 ms | 1,526–1,542 ms | 6,235 files, 10,293 symbols, not truncated. |
| Index search `fn main` median / p95 | 24.52 / 25.34 ms | **8.45 / 10.60 ms** (repeat 9.71 / 10.68) | 20 requests after a full index. The SQL prefilter is the only variable changed. |
| Warm-process RSS after indexing | 128,968 KiB | 130,500 KiB | Measurement noise; no claim. |

The index-search improvement is measured, not estimated: the same query and
repository were used, and the before figure came from the same script on 4.9.0.
The earlier 4.9.0 search loaded and lowercased every symbol in Rust. It now asks
SQLite for only symbols whose name or path contains a query word, then scores the
smaller result set with the original scoring rules (exact name 10, prefix 6,
substring 4, path 2). Path-only file hits keep their existing behavior.

Startup and idle figures are reported with their conditions rather than as a
regression or improvement, because the spread between runs is larger than the
difference. No optimization is claimed where the measurement does not support one.

## Architecture

`app/src/performance.rs` composes existing systems instead of duplicating them:

- **Platform snapshot.** Linux reads `/proc/self/stat`, `/proc/self/status`,
  `/proc/meminfo`, `/proc/stat`, `/proc/loadavg`, `/proc/net/dev` and
  `/sys/class/power_supply`. macOS reads process RSS and CPU from `ps` and total
  memory from `sysctl`, and marks unread values unavailable. Windows reads process
  RSS from `tasklist`; CPU percent, system memory and network deltas are marked
  unavailable because this build has no native counter.
- **GPU.** Device names come from the existing hardware inventory. Utilization and
  VRAM come only from `nvidia-smi`; AMD and Intel devices remain inventoried with
  null utilization. There is no NVIDIA assumption and no synthetic GPU metric.
- **API latency.** Middleware times every completed request in an in-process,
  bounded 512-sample ring. Dynamic numeric and long hexadecimal path segments are
  collapsed to `:id` so one conversation id cannot hide a slow route. Static files
  and long-lived SSE streams count only when they complete.
- **Database.** Reports file size, `PRAGMA user_version`, `quick_check`, and counts
  from conversations/messages. No query is rewritten for a metric.
- **Providers and agents.** Reads the existing `request_log` latency data, provider
  breaker state, agent queue depth, configured concurrency, and effective
  concurrency. It does not create a second router or queue.
- **Background work.** Counts live agent, workflow, DevOps and extension rows and
  names the existing cancellation route for each. It never cancels anything.
- **Startup.** One measurement is recorded from the start of `bootstrap()` to the
  bound listener. The report falls back to the most recent stored sample.

The sampler runs only while the process lives, uses the existing Tokio runtime and
the app database, writes one bounded row per interval, and deletes performance
telemetry older than seven days. It never deletes conversations, messages,
projects, agent runs or files.

## Resource manager and power profiles

The resource plan uses logical cores, available system memory, a pressure level
and the selected profile. Pressure is `normal`, `elevated`, `critical` or `unknown`
when the platform exposes no available-memory value.

- Balanced: configured concurrency, capped by memory and half the logical cores.
- Performance: the configured limit, never above the existing maximum.
- Power-saving: half the eligible slots, minimum one.
- Custom: 1–4 slots, never above the user's configured agent limit.

Resource-aware scheduling is opt-in. When enabled, `effective_concurrency()` can
only lower the configured value; it never increases it and never terminates a
running task. Memory pressure can reduce future dispatches to one. Battery state
is read-only and informs the dashboard; there is no hidden power-mode switch.

## Benchmarks and regression detection

`POST /api/performance/benchmark` runs five repeated measurements of conversation
count, a 500-row message page, JSON serialization of 500 rows, an index search and
process RSS, storing medians and a bounded sample count. JSON serialization is
synthetic and labelled as such, not reported as API latency.

A comparison row is a **regression** only when all of these hold:

1. a baseline was explicitly recorded;
2. the current metric has at least three samples (RSS is exempt because one
   process-level value is meaningful);
3. the increase is greater than 2 ms absolute; and
4. the increase is greater than 25% relative.

Otherwise the row is `stable`, `improved`, `insufficient-samples` or
`missing-current`. A single noisy run cannot produce a regression. This is
deliberately conservative: it can miss small real regressions, which is preferable
to blocking CI on measurement noise.

## API

| Method | Route | Purpose |
| --- | --- | --- |
| GET | `/api/performance` | Current measured report, resource plan, API/DB/provider/agent/background summaries. |
| POST | `/api/performance/sample` | Record one resource sample and return the report. |
| GET | `/api/performance/history` | Last 500 telemetry samples, newest first. |
| POST | `/api/performance/benchmark` | Run and store the repeated benchmark; compare to latest baseline. |
| POST | `/api/performance/baseline` | Record the current benchmark as the baseline. |
| GET | `/api/performance/regressions` | Compare latest run to latest baseline. |
| GET/POST | `/api/performance/settings` | Read or change profile, resource-aware flag, sampling and custom slots. |
| POST | `/api/performance/maintenance` | Prune performance telemetry older than seven days. |

Routes sit behind the existing local-origin guard and are merged with the app's
state and middleware. Mutation routes use the same actor resolution as the rest of
the app.

## Dashboard

The Performance page shows process and system CPU, memory, pressure, startup,
effective slots, disk, GPU/VRAM, battery, network, API medians/p95, database size
and integrity, provider latency, agent queue and background work. Null values are
printed as `unavailable` with the source named; a missing driver is never shown as
0%. Buttons record a sample, run/record/compare benchmarks and prune telemetry.
The profile form saves only the documented settings.

## Verification and limits

- Backend: 6 performance tests cover percentiles, route normalization, measured vs
  unavailable reports, opt-in concurrency that cannot exceed the limit, and
  regression thresholds. Existing tests are unchanged.
- Frontend: 2 tests pin view registration and unavailable rendering.
- CI: `scripts/ci/performance-gate.sh` exercises the real binary, checks the report
  contract, records and compares a benchmark, saves a profile, and prunes telemetry.
- Not measured here: GPU utilization on this machine has no supported driver query;
  macOS and Windows runtime behavior was not executed on this host; multi-hour
  session memory growth was not profiled; a profiler (perf/flamegraph) was not run,
  so no CPU hotspot claim is made beyond the measured index search.
- The index prefilter is still a SQLite scan for substrings; it reduces rows crossing
  into Rust but is not an inverted index. A future FTS5 index would need its own
  correctness and migration work.
- Warm startup timing in the harness is dominated by immediate restart/bind effects
  and is not a product metric. Cold startup needs repeated samples on a quiet machine
  before any version-to-version claim.
