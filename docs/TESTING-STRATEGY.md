# Testing and validation strategy

This document describes the executable test architecture at 4.16.0. It replaces
the older 3.56-era inventory; the product's quality assessment layer is separate
and is documented in [`docs/quality/`](quality/), because that module reports
measurements and does not run tests.

## One command, existing suites

`scripts/ci/test-all.sh` is the local entry point. It orchestrates the suites the
repository already owns, runs them in a fixed order, and records each real exit
status and duration in `target/validation/evidence.json`. It is an orchestrator,
not another test framework.

```bash
bash scripts/ci/test-all.sh                 # full local validation
bash scripts/ci/test-all.sh --quick         # skip e2e, packaging and performance
bash scripts/ci/test-all.sh --evidence /tmp/evidence.json
bash scripts/ci/test-all.sh --list
```

Every stage prints its own output. A stage that fails is recorded as `failed` and
the run continues so one log names every problem; the script exits non-zero if any
stage failed. A platform-dependent check that cannot run is recorded as `skipped`
with the reason, never as a pass.

## Suites at this version

| Suite | Command | Current measured size | What it proves |
|---|---|---:|---|
| Rust unit and integration | `cargo test --manifest-path app/Cargo.toml --locked` | 887 tests: 886 passed, 1 ignored; plus 3 CLI tests | Business logic, persistence, providers, agents, permissions, security, integrations, Git, workspace, workflows, MCP, extensions, marketplace, knowledge migration/retrieval/retention/extraction and implementation/update paths |
| Frontend helpers | `bash scripts/ci/test-frontend.sh` | 170 passed | Pure UI logic in the real `app.js` through a browser-free `node:vm` harness, including layout rules, syntax highlighting, accessibility tokens, knowledge dashboard registration and rendered-markup helpers |
| VS Code extension | `npm --prefix vscode-extension test` | 45 passed | Extension activation, embedded server, agent runs, permissions, MCP transports and OAuth, privacy, updates |
| Process end-to-end | `bash scripts/ci/test-e2e.sh` | 129 passed on this Linux host | Real headless binary, scratch home, SQLite, mock provider, chat and streaming, workspace/editor/terminal, agent approvals, workflows, restart persistence, integrations, marketplace lifecycle, knowledge store/search/duplicate/secret/export/import/reuse/settings/restart, failure injection and recovery |
| Release/version contracts | `test-version.sh`, `verify-release-contract.sh`, `test-release-metadata.sh`, `test-release.sh`, `test-artifacts.sh` | 23 version checks, 8 metadata checks, 27 release-gate checks, 12 artifact-gate checks, plus the contract join | Version parsing, artifact names, the 14-asset contract, release gate, SBOM/manifest/checksums, published-asset audit |
| Packaging | `test-bundle.sh`, `test-installer.sh`, `test-linux-metadata.sh`, `test-deb-assets.sh`, `test-install-deps.sh` | Passes; Windows MSI cases skip without WiX/msiexec | macOS bundle layout, MSI payload when the toolchain exists, AppStream/desktop consistency, packaged UI completeness, source-installer preflight |
| Security repository gate | `bash scripts/ci/security-gate.sh` | Pass | No tracked credential-shaped files, no private key bodies, no provider key patterns, required policy docs, RustSec wiring |
| Performance contract | `bash scripts/ci/performance-gate.sh` | Pass | Real binary report, benchmark samples, regression rules, settings and maintenance; it does not assert machine-independent timing thresholds |
| Release-readiness evaluator | `bash scripts/ci/release-readiness.sh` | 5 fixture checks | Gates 1–7 consume evidence, block failed/missing stages, require per-platform runtime evidence and never turn an unverified gate into a pass |

Current totals are **887 Rust tests (886 pass, 1 ignored), 3 CLI tests, 170
frontend tests, 45 VS Code tests and 129 process checks**. These are counts from
this run, not coverage percentages.

The marketplace block inside `test-e2e.sh` is deliberate: the registry is real
SQLite, and only a running process proves that seeded discovery, the loopback
guard, installers, theme activation, publisher tokens, administrator approval,
update/rollback backups and suspension all agree. It also generates a Rust
project and checks the generated `Cargo.toml`/`src/lib.rs` exist; the generated
project itself was compiled separately with `cargo check` during implementation.

### Knowledge test coverage

- `app/src/knowledge.rs` unit tests cover idempotent migration of existing memory
  rows, category validation, project/global isolation, exact-duplicate refusal,
  near-decision conflict warnings, secret refusal, verified-only context
  assembly with a token cap, heading-aware chunk bounds, incremental document
  re-indexing and cross-project search isolation, export/import and retention.
- The labeled retrieval evaluation indexes five real files and reports recall@3,
  MRR, mean retrieval latency and indexing latency; it asserts a floor and prints
  the measured values (`docs/KNOWLEDGE-SYSTEM.md`).
- Process checks cover the dashboard, verified write, duplicate 409 with the
  existing id, secret 400, word retrieval, keyword fallback, versioned export,
  duplicate-skipping import, settings and persistence after a restart.
- Not covered: semantic precision/recall on a labeled embedding dataset, PDF or
  DOCX ingestion, large-project retrieval latency, concurrent re-indexing,
  Windows/macOS/Android runtime, and browser rendering of the Knowledge view.

### Marketplace test coverage

- `app/src/marketplace.rs` unit tests: schema/seed counts with zero fabricated
  installs or reviews, version parsing, platform compatibility, executable CSS
  rejection, all nine built-in templates generating real files, traversal
  rejection, permission-gated approval, digest change detection and safe ids.
- Process checks: offline catalog size, search+filters, theme install/activate,
  real template files, overwrite refusal, uninstalled-review refusal, one review
  row per profile, publisher registration, draft validation, review request,
  publisher-cannot-approve, administrator approval, local theme install,
  update/rollback file restoration, suspension hiding, missing publisher token,
  traversal rejection and wrong administrator token.
- Not covered: browser interaction/layout, Windows/macOS/Android execution, a
  second machine, remote registry sync, package signatures, and agent/MCP/tool
  installers (not implemented in this build).

The integration block inside `test-e2e.sh` is deliberate: Phase 23's backend unit
tests already cover URL validation and HMAC vectors, but only a running process can
prove that the routes, permission guard, keychain mock, HTTP delivery, event
subscription and replay table agree with each other. It uses a loopback receiver
(`scripts/mock-integration-endpoint.py`), never a real third-party service.

## Isolation and test data

- The process suite always sets `FREE_AI_STUDIO_HOME` to a fresh temporary
  directory and `FREE_AI_STUDIO_KEYCHAIN=mock`. It never reads or writes the
  developer's config, database or OS keychain.
- Its mock credential store is process-local; the harness restores the fixture
  API key before each launch so a restart still has the provider configuration.
- SQLite integration checks create a disposable database inside the scratch home;
  the installed database is never opened read-write by a fixture.
- Packaging fixtures build under `mktemp -d`; checksum-tamper tests operate on
  copies.
- Network-dependent checks use loopback servers only. Real third-party accounts
  are not required and are not claimed.

## Release readiness gates

`scripts/ci/release-readiness.sh` evaluates the seven gates from the evidence
file. It can also be pointed at separately collected CI evidence:

```bash
bash scripts/ci/release-readiness.sh \
  --evidence target/validation/evidence.json \
  --platform-evidence platform-evidence.json \
  --report target/validation/release-readiness.json
```

Platform evidence must name a real build and runtime result for Linux, Windows,
macOS and Android. A source build on Linux is not evidence for the other three.
The evaluator distinguishes:

- `PASS`: every required stage passed and the gate's evidence exists.
- `FAILED`: a required stage ran and failed.
- `UNVERIFIED`: evidence is missing, skipped or explicitly not supplied.

`UNVERIFIED` blocks a release. There is no flag that converts it to a pass.

At this version the local result is intentionally **BLOCKED**: Gates 1, 2, 3, 5
and 7 pass; Gate 3 uses a measured same-host baseline, not a cross-version
speedup. Gate 4 has no Windows/macOS/Android runtime evidence; Gate 6 has no
signed release bundle and no Windows MSI. The current evidence is summarised in
[`docs/release/CERTIFICATION.md`](release/CERTIFICATION.md).

## CI coverage

`desktop-ci.yml` runs formatting, clippy with `-D warnings`, the Rust suite,
frontend tests, VS Code tests, the security gate, RustSec, release/version and
packaging fixtures, the release-readiness fixtures and the real process suite on
Linux; it also builds and tests on Windows and macOS. `android-ci.yml` runs JVM
tests, lint, debug/release assembly, APK/AAB smoke checks and emulator
instrumentation. `desktop-release.yml` builds the contract assets and refuses to
publish an incomplete or unsigned bundle. `release-audit.yml` rechecks published
assets daily.

## What is not verified here

These are gaps, not passing checks:

1. Windows, macOS and Android runtime behavior. CI compiles/tests on those
   runners, but this Linux host cannot observe their desktop windows, credential
   stores, installers or device interactions.
2. Real GitHub, GitLab, Bitbucket, webhook-receiver or database accounts. The
   integration checks use loopback and mock peers.
3. Signed/notarized artifacts and the actual publication decision. There are no
   signing credentials in this environment.
4. Line and branch coverage. No `cargo-llvm-cov`, `llvm-cov`, tarpaulin or
   equivalent is installed, so no percentage is reported. File-level test mapping
   is available separately in the quality module and is not line coverage.
5. Automated browser layout, screen-reader and axe/WCAG scans. No browser driver
   is installed here. The frontend suite asserts pure layout rules, landmark
   structure and contrast tokens, which is not a substitute for a browser scan.
6. A true full-disk ENOSPC injection. The suite exercises an unwritable data
   directory instead, which reaches a related write-failure path but is not the
   same proof.
7. Multi-hour endurance/leak runs and load/stress tests beyond the bounded
   benchmark and concurrency cases in the Rust suite.

## Failure policy

A fixed defect gets a regression test that fails against the old behavior. Tests
are not skipped or weakened to make a gate green. A check that cannot execute is
reported as skipped or unverified with its reason, and the release decision
remains blocked until real evidence exists.
