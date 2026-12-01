# Release certification — Sarthi Studio 4.13.0

**Status: BLOCKED — not certified for public release.**
This report records what was executed on the development machine. It is not a
third-party certification and it does not approve a release.

## Identity and environment

| Field | Value |
|---|---|
| Application version | 4.13.0 |
| Source revision | Phase 24 commit on top of `1d2b1a1` |
| Report date | 2026-12-01 (UTC) |
| Operating system | Linux 7.3.5-arch1-1, x86_64 |
| Rust | `rustc 1.102.0-nightly (59cbdee2e 2026-11-17)` |
| Node | 26.13.1 (the frontend suite requires Node 18+) |
| Python | 3.14 (fixtures and report generation) |
| Execution entry point | `bash scripts/ci/test-all.sh` |
| Evidence | `target/validation/evidence.json` (19 passed, 1 skipped, 0 failed) |
| Readiness report | `target/validation/release-readiness.json` (`BLOCKED`) |

The local evidence was produced before the final documentation edits and before the
Phase 24 commit was created. The exact commit is recorded in the repository
history; this document does not invent a hash for work that was uncommitted when
the commands ran.

## Repository validation inventory

Classifications use the vocabulary requested for Phase 24. "Verified" means an
executed test or run observed the behavior on this host, not that a UI screen
exists.

| Subsystem | Classification | Evidence / limitation |
|---|---|---|
| AI chat and conversations | Implemented and verified | Rust route/persistence tests and 98-check process run: create, chat, stream, stop, stored reply, delete, restart and reopen |
| AI providers and model routing | Implemented and verified against mocks | Provider, fallback, breaker, context, usage and router tests; the process run uses a deterministic OpenAI-compatible mock. Real external providers were not contacted |
| Local LLM / Ollama-compatible runtime | Implemented but not verified end to end | Local runtime code and tests exist; no Ollama or other local runtime was installed or queried in this run |
| Colibri integration | **Missing** | No Colibri code, configuration or documentation exists in the repository. This is an unresolved scope gap |
| Agent engine and autonomous coding | Implemented and verified | Unit tests for approval, denial, cancellation, budgets, conflicts, retries, recovery and worktrees; process run parks, approves, writes, verifies, restarts and re-reads the run |
| Multi-agent / missions | Implemented and verified at orchestration level | Parallel/sequential execution, dependency blocking, cancellation, stage budgets, crew handoffs and repair tests pass. No multi-hour mission endurance run |
| Skills and plugins | Implemented and verified at host level | Extension manifest, wasm fuel/memory, permission, path-escape, data-folder, tool-schema and audit tests pass. Plugin UI panels were not browser-tested |
| MCP integrations | Implemented and verified against local fixtures | Real stdio, streamable-HTTP and legacy-SSE fixtures, OAuth/PKCE, tool schema, resources/prompts discovery and permission denial pass. No third-party MCP server was contacted |
| Project intelligence and memory | Implemented and verified | Memory round trip and recall; index/search tests; frontend quality and project views |
| Code editor and terminal | Implemented and verified at process level | File create/save/read/rename/delete, traversal refusal and a real PTY command in the process run. Browser layout, caret alignment and screen-reader use were not automated |
| Git integration | Implemented and verified against local repositories | Real temporary repositories: staging, hunks, commit, branch, merge, rebase, conflict, reflog/undo, worktree and remote tests. Remote credentials were not used |
| Team collaboration | Implemented and verified at backend level | Organization, invitation, roles, project isolation, task revisions, review diff, notifications and audit tests pass. No second machine/user session was exercised |
| Security and permissions | Implemented and verified; warnings accepted | Repository gate and negative backend cases pass; `cargo audit` reports 0 vulnerabilities and 5 unmaintained/unsound warnings reviewed in `docs/security/README.md`; no independent penetration test |
| Performance monitoring | Implemented; contract verified, thresholds unverified | Report/benchmark/settings/regression contracts pass on the real binary. No machine-independent baseline threshold was supplied |
| DevOps and deployment | Implemented and verified locally | Pipeline DAG, stages, artifacts, environments, rollback, health and release-preparation tests pass. Cloud/remote deployment is explicitly unsupported |
| Release and installer tooling | Partially verified | Version matrix, 14-asset contract, SBOM/manifest/checksums, release gate fixtures, Linux metadata, `.deb` asset list and macOS bundle packager pass. Windows MSI was skipped (no WiX/msiexec); no real install/upgrade/uninstall was run |
| Integration connectors (REST, webhook, SQLite, Git platforms) | Implemented and verified against loopback | 22 new process checks cover registration, status, approval, real HTTP, HMAC signing, event delivery, replay rejection and read-only SQLite. Real GitHub/GitLab/Bitbucket accounts remain unverified |
| Mobile/VS Code clients | Implemented; build and unit evidence only | VS Code suite passes 45 tests; Android JVM/instrumentation suites are in CI. No APK, emulator or VS Code extension was installed on this host |

No subsystem was observed to be **Broken** in the executed suites. "Missing"
(Colibri) and "partially verified" items are release blockers or explicitly
unverified, not silent passes.

## Tests added and modified

- `scripts/ci/test-all.sh` — one orchestrator for the existing suites, with JSON
  evidence and honest skip recording.
- `scripts/ci/release-readiness.sh` — Gates 1–7 evaluator, with `PASS`, `FAILED`
  and `UNVERIFIED` states and a non-zero exit while blocked.
- `scripts/ci/test-release-readiness.sh` — 5 fixtures proving complete evidence
  passes and failed/missing/partial evidence blocks the correct gate.
- `scripts/mock-integration-endpoint.py` — loopback receiver for signed webhook
  and REST checks; records raw wire bytes so the test verifies the HMAC itself.
- `scripts/ci/test-e2e.sh` — 22 new checks (76 → 98) for REST, webhook, event,
  replay, secret-masking and read-only SQLite behavior. It also sets the mock
  keychain and restores the fixture API key before each launch so restart tests
  remain valid under the process-local mock store.
- `.github/workflows/desktop-ci.yml` — runs the readiness fixtures and the 45-case
  VS Code suite on every push.
- `docs/TESTING-STRATEGY.md` replaced the stale 3.56-era inventory.
- `docs/security/README.md` records the five cargo-audit warnings and their
  disposition; the CI comment now points at that review instead of a missing file.
- `docs/release/CERTIFICATION.md` (this report).

No production behavior was changed to make a check pass.

## Execution results

The final `test-all.sh` run completed **19 passed, 1 skipped, 0 failed**. The skip
is Windows MSI packaging: the machine has no WiX CLI or msiexec. It is not a build
proof and Gate 6 names it as missing evidence.

| Suite | Result |
|---|---|
| `cargo fmt --check` | Pass |
| `cargo clippy --locked --all-targets -- -D warnings` | Pass |
| Rust tests | 862 tests: 861 passed, 1 ignored; 3 CLI tests passed |
| Frontend Node tests | 167 passed |
| VS Code extension | 45 passed |
| Process end-to-end | 98 passed, 0 failed |
| Security repository gate | Pass |
| RustSec audit | 0 vulnerabilities; 5 warnings accepted |
| Version matrix | Consistent: desktop 4.13.0, Android 1.52.0/62, VSIX 2.6.1, website 0.5.2 |
| Release contract | Pass for 4.13.0: 14 assets |
| Release metadata/checksums | 8 checks passed |
| Release/audit/contract fixtures | 27 checks passed |
| Artifact-gate fixtures | 12 checks passed |
| Linux AppStream/desktop metadata | 9 checks passed |
| Installer dependency preflight | Pass |
| `.deb` runtime assets | 19 files present |
| macOS bundle packager | 13 checks passed |
| Windows MSI packager | **Skipped**: WiX CLI/msiexec unavailable |
| Performance contract | Pass (report, benchmark, regression rules, settings, maintenance) |
| Readiness evaluator fixtures | 5 passed |

## Coverage measurement

No line or branch coverage percentage is reported. `cargo-llvm-cov`, `llvm-cov`,
`cargo-tarpaulin` and equivalent instrumentation are not installed, and the suite
was not run under an instrumented build. What is measured is test inventory and
executed path evidence: 862 Rust tests, 3 CLI tests, 167 frontend tests, 45 VS Code
tests and 98 process checks. File-level test mapping in the quality module is not
line coverage and is not substituted for it.

## AI, agent and integration results

- Chat and streaming are verified through a deterministic mock provider, including
  cancellation and partial-reply persistence.
- Provider failure, timeout/refusal paths, breaker behavior, fallback and usage
  accounting are covered by the Rust suite. No real provider credential was
  available, so external API authentication is unverified.
- An autonomous run was observed through approval, file write, verification and
  restart persistence; a denied write left no file. A killed process recovered
  the run as `interrupted`, not permanently running.
- The new integration path was exercised against loopback: REST test and call,
  saved `integration_call` approval, signed webhook delivery verified from raw
  bytes, event fan-out, incoming replay rejection and read-only SQLite with a
  `database_query` approval. No secret appeared in the inventory response.
- Team collaboration is covered by backend tests but not by two live clients.

## Security results

- Repository security gate passes: no tracked credential-shaped files, no real
  private-key bodies, no provider key patterns, required docs present, RustSec
  wiring intact.
- `cargo audit` found no vulnerabilities in 523 locked crates.
- Five warnings have no fixed upgrade: chrono (unmaintained), paste
  (unmaintained), proc-macro-error (unmaintained), rustls-pemfile (unmaintained)
  and glib 0.18.5 (unsound iterator helpers in the GTK stack). They are reviewed
  in `docs/security/README.md`; formal owner sign-off is **not recorded**. The
  glib fix requires moving the GTK/Tauri line to 0.20.
- Negative authorization cases pass, including unapproved integration GET/POST,
  unapproved database query, SQLite write refusal, bad webhook signature and
  replay. This is not an independent penetration test.

## Performance comparison

The Phase 21 baseline in `docs/performance/README.md` is not re-certified here.
The performance gate was run on this binary and passed its contract checks:
measured report fields, benchmark medians, regression tolerance rules, settings
and maintenance. The gate deliberately does not assert a machine-independent
threshold, and no before/after timing comparison was made in this phase. No
speedup is claimed.

## Platform verification

| Target | Build | Runtime |
|---|---|---|
| Linux x86_64 | Debug binary built and used; release package not built here | **Verified**: 98-check process run on this host |
| Windows x86_64 | CI workflow exists; no Windows build observed in this run | **Unverified** |
| macOS universal | Packager regression passes on Linux; no macOS binary built/run here | **Unverified** |
| Android | CI workflow exists; no Gradle/emulator run here | **Unverified** |
| VS Code extension | `npm test` passed (build + 45 tests) | **Not installed in a VS Code window** |

A generated package or a platform CI job is not runtime verification. The
readiness gate therefore marks Gate 4 `UNVERIFIED`.

## Installation, upgrade and recovery

- Fresh installation, upgrade, uninstall and reinstall were **not** executed on a
  real desktop. `smoke-package.sh` and the packaging fixtures prove the packagers'
  contracts, not an installed system.
- macOS bundle layout and refusals pass. Windows MSI is unverified because WiX is
  absent. Linux `.deb` packaging includes every runtime UI file, but `dpkg -i` was
  not run in this phase.
- Recovery was exercised: provider outage, killed mid-run restart, corrupt
  database refusal and restore, and an unwritable data directory. A true ENOSPC
  full-disk injection was not performed.

## CI/CD results

The CI definitions were audited and the new evaluator/VS Code steps were added.
`desktop-ci.yml` now runs the readiness fixtures and the VSIX suite; the existing
format, clippy, Rust, frontend, security, RustSec, release/version, packaging and
process checks remain. Android CI retains its hard validation gate. The release
workflow still requires all 14 contract assets and refuses an unsigned bundle.
No workflow was weakened, and no release was published.

## Release gate status

| Gate | Status | Reason |
|---|---|---|
| Gate 1 — Functional correctness | **PASS** | Rust, frontend, VS Code and 98 process checks pass |
| Gate 2 — Security | **PASS** | Repository gate, clippy and RustSec pass with 0 vulnerabilities; five warnings documented, owner sign-off pending |
| Gate 3 — Performance | **UNVERIFIED** | Contract passes, but no baseline-threshold evidence was supplied |
| Gate 4 — Compatibility | **UNVERIFIED** | Linux runtime verified; Windows/macOS/Android runtime and release builds absent |
| Gate 5 — Data integrity | **PASS** | Migration, corruption/restore, transaction and backup tests pass; no production data touched |
| Gate 6 — Distribution | **UNVERIFIED** | Version/artifacts/checksums fixtures pass; no signed release bundle and no Windows MSI |
| Gate 7 — Documentation | **PASS** | Release notes, known issues, installation and versioning docs exist and are current |

Overall: **BLOCKED**. The evaluator exits non-zero for this evidence.

## Unresolved release blockers

1. Colibri integration is missing from the repository.
2. Windows, macOS and Android runtime behavior is unverified on this host; their
   release artifacts were not generated or installed here.
3. No signed/notarized release bundle exists, so Gate 6 cannot be completed.
4. No performance baseline-threshold comparison was supplied; Gate 3 remains
   unverified even though the contract passes.
5. The five RustSec warnings have engineering triage but no recorded formal owner
   acceptance.
6. The Windows MSI packager could not run (no WiX/msiexec).
7. Automated browser layout, screen-reader and axe/WCAG validation was not run;
   no browser driver is installed.
8. Line/branch coverage is unavailable, so no coverage percentage is claimed.
9. Real third-party Git, database, webhook and AI-provider services were not
   contacted; only loopback/mock peers were verified.
10. A true full-disk ENOSPC failure and a multi-hour endurance/leak run were not
    executed.

## Recommendation

Do not publish 4.13.0 as a certified release. The local functional, security and
data-integrity gates pass and the new validation architecture works, but the
platform, signing, performance-baseline and missing-Colibri blockers are real.
Complete the platform CI matrix, sign the artifacts, supply a baseline comparison,
run a browser accessibility pass, and resolve or explicitly descope Colibri before
requesting release approval.
