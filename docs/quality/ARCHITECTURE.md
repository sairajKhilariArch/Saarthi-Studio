# Software quality — architecture

Phase 17 adds one module, `app/src/quality.rs`, and one view. It is an
**assessment layer over measurements that already exist**, never a second
indexer, test runner or security scanner.

## What it reuses

| Need | Existing system | How quality uses it |
| --- | --- | --- |
| Findings | `intel.rs` detectors (Phase 16) | Confirmed/potential/heuristic findings, including masked secret patterns |
| Architecture | `intel.rs` graph | Module count, import cycles, coupling pairs, oversized modules |
| Test mapping | `intel.rs` test edges and inline-test flags | File-level coverage and selected tests |
| Build status | `engineering_checks` table | The latest recorded check kind, status and age |
| Reliability | `breaker.rs`, `missions`, `mission_tasks` | Open circuits, mission and task failure counts |
| Git identity | `git.rs` | Baseline branch and commit |
| Learning | Phase 15 | Quality proposals stay proposals; this module never edits a gate silently |

## Assessment flow

1. `assess(gate)` reads findings from the indexed files (Phase 16 returns the
   full list), the architecture summary, the latest check, coverage, lockfiles,
   breaker state and mission counters.
2. `metrics_for` turns them into counters; `evaluate_rules` compares them with
   the gate's policy; `health_index` computes the project index.
3. The assessment is written to `quality_history`. A failed gate is stored as
   `failed-gate` and is not retried or suppressed.
4. The dashboard reads `/api/quality/report`, which composes one development
   assessment, all gate policies, the trend, baselines, an integrity check and
   the audit trail.

## Deliberate non-features

- No universal quality percentage: the index is a weighted count of this
  project's own signals, labelled as such.
- No licence or vulnerability claim: both are reported unavailable until a feed
  or scanner is configured.
- No automatic code edits: an improvement is an engineering proposal from
  Phase 15, not a quality-module write.
- No destructive chaos: fault scenarios use temporary files, a read-only copy or
  a unique breaker scope.
