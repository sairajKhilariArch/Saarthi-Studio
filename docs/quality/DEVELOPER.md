# Quality — developer guide

## Files

| File | Purpose |
| --- | --- |
| `app/src/quality.rs` | Policies, rules, assessment, SBOM, baselines, benchmarks, fault scenarios, integrity, routes and tests |
| `app/src/intel.rs` | Phase 16 detectors, graph, architecture, test selection and `findings_all` |
| `app/src/engineering.rs` | Check log; the verify stage receives the quality brief |
| `app/src/multi_agent.rs` | Records a measured quality event when a mission settles |
| `app/static/index.html`, `app.js` | Quality view and loaders |
| `app/static/tests/quality.test.js` | Registration and wording tests |

## Adding a rule

1. Add the field to `Metrics` and fill it in `metrics_for` from a real source.
2. Add the rule to `evaluate_rules`; keep the `actual` string factual.
3. Set the defaults for all three gates in `Policy::default_for`.
4. Add a test proving the pass and fail cases, and update
   [GATES.md](GATES.md).

## Adding a finding class

Do not add a class without a detector that can justify it. `confirmed` means the
source states it; `potential` means a pattern a person must confirm; `heuristic`
means a reading suggestion. A secret value never enters the row.

## Checks

```bash
cargo fmt --manifest-path app/Cargo.toml
RUSTFLAGS="" cargo clippy --manifest-path app/Cargo.toml --locked --all-targets -- -D warnings
RUSTFLAGS="" cargo test --manifest-path app/Cargo.toml --locked quality
bash scripts/ci/test-frontend.sh
```

`RUSTFLAGS=""` is required on this machine because mold is not installed.
