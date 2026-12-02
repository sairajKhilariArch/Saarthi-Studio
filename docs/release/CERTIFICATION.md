# Release certification — Sarthi Studio 4.15.0

**Status: BLOCKED — not certified for public release.**
This report records what was executed on the development machine. It is not a
third-party certification and it does not approve a release.

## Phase 26 addendum (4.16.0, no release)

Phase 26 knowledge work was validated locally but **no release was created** and
this certification was not renewed. Evidence at 4.16.0: 887 Rust tests (886
passed, 1 ignored), 3 CLI, 170 frontend, 129 process checks; `cargo clippy
--all-targets -D warnings` and `cargo fmt --check` pass. The knowledge evaluation
on a five-document labeled corpus measured precision@3 1.00, recall@3 1.00, MRR
1.00, 0.348 ms mean retrieval, 1.870 ms indexing and a 120-token assembled
context. PDF/DOCX ingestion, semantic retrieval quality,
cross-user sharing and Windows/macOS/Android runtime remain unverified or
unimplemented; see `docs/KNOWLEDGE-SYSTEM.md`. The release gates below still
describe 4.15.0 and remain blocked for the same platform and signing reasons.

## Phase 27 addendum (4.17.0, no release)

Phase 27 was implemented and validated locally; **no release was published** and
this certification was not renewed. Evidence at 4.17.0 on the same Linux
x86_64 host: 892 Rust tests (891 passed, 1 ignored), 3 CLI tests, 170 frontend
tests, 47 VS Code extension tests and 129 process checks pass; `cargo fmt
--check` and `cargo clippy --all-targets --no-default-features -- -D warnings`
pass. The performance gate, security gate, Linux metadata, `.deb` asset,
macOS bundle-packager, installer-dependency, version-matrix and release-contract
checks pass. Three cold headless debug starts (scratch home, router disabled)
reached `/api/health` in 61.0, 59.4 and 60.4 ms (median 60.4 ms) with about
36 MiB RSS; this is a debug-build desktop measurement, not an Android or
release-build benchmark.

The new platform adapter is covered by five unit tests (shell choice, command
interpreter, `~`/`~\` expansion and root-safe path trimming). VS Code gained a
bounded diagnostics-context test. Android draft persistence was added but could
not be compiled or run on this host: no JDK, Gradle, Android SDK or device is
installed. Windows and macOS runtime behavior, live OS credential stores,
Android instrumentation, signing/notarization and physical-device behavior
remain unverified; see `docs/PLATFORM-ARCHITECTURE.md`.

## Phase 28 addendum (4.18.0, no release)

Phase 28 hardened reply persistence, boot diagnostics and crash recovery on the
same Linux x86_64 host; **no release was published** and this certification was
not renewed. Evidence at 4.18.0: 893 Rust tests (892 passed, 1 ignored), 3 CLI
tests, 170 frontend tests, 129 process checks and 47 VS Code extension tests
pass; `cargo fmt --check` and `cargo clippy --all-targets --no-default-features
-- -D warnings` pass. The new test commits two assistant turns in one disposable
database and checks that a blank per-turn model never clears the thread model.
Windows/macOS builds, Android instrumentation, live OS credential stores and
signing/notarization remain unverified or blocked on unavailable hosts and
credentials. The release gates below still describe 4.15.0 and remain blocked.

## Phase 29 addendum (4.19.0, no release)

Phase 29 ran the full local gate and fixed the release-candidate blockers found
by browser and network inspection; **no release or tag was published** and this
certification was not renewed. Evidence at 4.19.0 on the Linux x86_64 host:
893 Rust tests (892 passed, 1 ignored), 3 CLI, 172 frontend, 129 process and 47
VS Code tests pass. The `test-all.sh` gate passed 19 stages with Windows
packaging skipped because WiX/msiexec are absent, and the readiness evaluator
still reports Gate 4 (compatibility) and Gate 6 (signed distribution) as
BLOCKED. `cargo audit` reports no vulnerabilities; it reports five warnings
(four unmaintained transitive crates and one `glib 0.18.5` unsoundness reachable
only through the GTK/Tauri desktop-window graph, with no compatible upgrade in
the pinned Tauri line). The Linux release build (`cargo build --release
--locked`) started in headless mode and served `/api/health` (200, version
4.19.0) and the UI (200); its scratch data directory received a config file
and SQLite database. Windows/macOS builds and runtime, Android builds, live
Colibri/remote providers, live third-party MCP servers, OS credential-store
round trips and signing/notarization remain unverified. The release gates below
still describe 4.15.0 and remain blocked.

## Identity and environment

| Field | Value |
|---|---|
| Application version | 4.15.0 |
| Source revision | Phase 25 marketplace and tests on top of `798c93d` |
| Report date | 2026-12-01 (UTC) |
| Operating system | Linux 7.3.5-arch1-1, x86_64 |
| Rust | `rustc 1.102.0-nightly (59cbdee2e 2026-11-17)` |
| Node | 26.13.1 (the frontend suite requires Node 18+) |
| Python | 3.14 (fixtures and report generation) |
| Execution entry point | `bash scripts/ci/test-all.sh` |
| Evidence | `target/validation/evidence.json` (19 passed, 1 skipped, 0 failed) |
| Readiness report | `target/validation/release-readiness.json` (`BLOCKED`) |

The evidence was produced before the final documentation edits and commit. The
exact commit is recorded in repository history; this document does not invent a
hash for work that was uncommitted when the commands ran.

## Repository validation inventory

Classifications use the vocabulary requested for Phase 24. "Verified" means an
executed test or run observed the behavior on this host, not that a UI screen
exists.

| Subsystem | Classification | Evidence / limitation |
|---|---|---|
| AI chat and conversations | Implemented and verified | Rust route/persistence tests and 118-check process run: create, chat, stream, stop, stored reply, delete, restart and reopen |
| AI providers and model routing | Implemented and verified against mocks | Provider, fallback, breaker, context, usage and router tests; the process run uses a deterministic OpenAI-compatible mock. Real external providers were not contacted |
| Local runtime — Ollama | Implemented and verified against a loopback fixture | Native `/api/version`, `/api/tags`, `/api/show`, `/api/chat` and embedding paths are covered by unit fixtures. No real Ollama installation was queried in this run |
| Local runtime — Colibri | Implemented and verified against a loopback fixture | `/v1/models` detection, `/v1/chat/completions` blocking chat, SSE streaming and usage frames are covered by 5 new Rust tests. A real Colibri model (hundreds of GB) was not downloaded on this host, so real-runtime behavior remains unverified |
| Agent engine and autonomous coding | Implemented and verified | Unit tests for approval, denial, cancellation, budgets, conflicts, retries, recovery and worktrees; process run parks, approves, writes, verifies, restarts and re-reads the run |
| Multi-agent / missions | Implemented and verified at orchestration level | Parallel/sequential execution, dependency blocking, cancellation, stage budgets, crew handoffs and repair tests pass. No multi-hour mission endurance run |
| Skills and plugins | Implemented and verified at host level | Extension manifest, wasm fuel/memory, permission, path-escape, data-folder, tool-schema and audit tests pass. Plugin UI panels were not browser-tested |
| MCP integrations | Implemented and verified against local fixtures | Real stdio, streamable-HTTP and legacy-SSE fixtures, OAuth/PKCE, tool schema, resources/prompts discovery and permission denial pass. No third-party MCP server was contacted |
| Project intelligence and memory | Implemented and verified | Memory round trip and recall; index/search tests; frontend quality and project views |
| Code editor and terminal | Implemented and verified at process level | File create/save/read/rename/delete, traversal refusal and a real PTY command in the process run. Browser layout, caret alignment and screen-reader use were not automated |
| Git integration | Implemented and verified against local repositories | Real temporary repositories: staging, hunks, commit, branch, merge, rebase, conflict, reflog/undo, worktree and remote tests. Remote credentials were not used |
| Team collaboration | Implemented and verified at backend level | Organization, invitation, roles, project isolation, task revisions, review diff, notifications and audit tests pass. No second machine/user session was exercised |
| Security and permissions | Implemented and verified; warnings reviewed | Repository gate and negative backend cases pass; `cargo audit` reports 0 vulnerabilities and 5 unmaintained/unsound warnings reviewed in `docs/security/README.md`; no independent penetration test and no formal owner acceptance of the warnings |
| Performance monitoring | Implemented and verified with a recorded baseline | Report/benchmark/settings/regression contracts pass on the real binary, which now records a baseline, runs the suite again and refuses a measured regression. This is a same-host, same-run baseline, not a 4.13-versus-4.14 speedup |
| DevOps and deployment | Implemented and verified locally | Pipeline DAG, stages, artifacts, environments, rollback, health and release-preparation tests pass. Cloud/remote deployment is explicitly unsupported |
| Release and installer tooling | Partially verified | Version matrix, 14-asset contract, SBOM/manifest/checksums, release gate fixtures, Linux metadata, `.deb` asset list and macOS bundle packager pass. Windows MSI was skipped (no WiX/msiexec); no real install/upgrade/uninstall was run |
| Integration connectors (REST, webhook, SQLite, Git platforms) | Implemented and verified against loopback | 22 process checks cover registration, status, approval, real HTTP, HMAC signing, event delivery, replay rejection and read-only SQLite. Real GitHub/GitLab/Bitbucket accounts remain unverified |
| Marketplace and ecosystem | Implemented and verified as a local registry | 9 Rust tests and 20 process checks cover seeded discovery, search/filter, installs for extension/skill/theme/template/workflow, generated Rust files that separately pass `cargo check`, update/rollback restoration, integrity digests, compatibility, permission approval, installation-gated reviews, publisher token ownership, administrator-token approval/suspension, report resolution and traversal rejection. Agents/MCP/tools are catalog-only; no remote registry, signature or cross-platform runtime was verified |
| Mobile/VS Code clients | Implemented; build and unit evidence only | VS Code suite passes 45 tests; Android JVM/instrumentation suites are in CI. No APK, emulator or VS Code extension was installed on this host. Neither client renders the Phase 25 marketplace UI |

No subsystem was observed to be **Broken** or **Missing** in the executed suites.
Items marked unverified are release blockers only where named in Gate 4, Gate 6 or
the security review.

## Tests added and modified

- `app/src/marketplace.rs` — 9 tests for schema/seed integrity, version and
  platform compatibility, theme-token safety, real template generation,
  traversal rejection, permission approval, package digests and safe ids.
- `scripts/ci/test-e2e.sh` — 20 marketplace checks against the real headless
  binary and scratch home, including publisher and administrator authorization.
- `app/src/local.rs` — 5 new tests for Colibri detection, non-streaming fallback,
  streaming SSE fallback, frame translation and endpoint normalization.
- `app/static/tests/app.test.js` — 1 new test for the Colibri provider preset.
- `scripts/ci/performance-gate.sh` — records a baseline, runs the benchmark again,
  requires a non-empty comparison with zero regressions and writes
  `target/validation/performance-baseline.json`.
- `scripts/ci/release-readiness.sh` — Gate 3 now consumes the measured performance
  stage instead of refusing every result for lack of a baseline.
- `scripts/ci/test-all.sh` — one orchestrator for the existing suites, with JSON
  evidence and honest skip recording.
- `scripts/ci/release-readiness.sh` — Gates 1–7 evaluator, with `PASS`, `FAILED`
  and `UNVERIFIED` states and a non-zero exit while blocked.
- `scripts/ci/test-release-readiness.sh` — 5 fixtures proving complete evidence
  passes and failed/missing/partial evidence blocks the correct gate.
- `scripts/mock-integration-endpoint.py` — loopback receiver for signed webhook
  and REST checks; records raw wire bytes so the test verifies the HMAC itself.
- `scripts/ci/test-e2e.sh` — 22 checks added (76 → 98) for REST, webhook, event,
  replay, secret-masking and read-only SQLite behavior.
- `.github/workflows/desktop-ci.yml` — runs the readiness fixtures and the 45-case
  VS Code suite on every push.
- `docs/TESTING-STRATEGY.md`, `docs/INTEGRATIONS.md`, `docs/FEATURE-STATUS.md` and
  this report were updated for the current architecture and limits.

The Phase 23/24 harness changes did not alter product behavior to make a check
pass. The Colibri support is a deliberate 4.14.0 product change with its own
tests.

## Execution results

The final `test-all.sh` run completed **19 passed, 1 skipped, 0 failed**. The skip
is Windows MSI packaging: the machine has no WiX CLI or msiexec. It is not a build
proof and Gate 6 names it as missing evidence.

| Suite | Result |
|---|---|
| `cargo fmt --check` | Pass |
| `cargo clippy --locked --all-targets -- -D warnings` | Pass |
| Rust tests | 876 tests: 875 passed, 1 ignored; 3 CLI tests passed |
| Frontend Node tests | 168 passed |
| VS Code extension | 45 passed |
| Process end-to-end | 118 passed, 0 failed |
| Security repository gate | Pass |
| RustSec audit | 0 vulnerabilities; 5 warnings reviewed |
| Version matrix | Desktop version is 4.15.0; Android, VSIX and website retain their independent lines |
| Release contract | Not re-run against a published 4.15.0 release; no release was created |
| Release metadata/checksums | 8 checks passed |
| Release/audit/contract fixtures | 27 checks passed |
| Artifact-gate fixtures | 12 checks passed |
| Linux AppStream/desktop metadata | 9 checks passed |
| Installer dependency preflight | Pass |
| `.deb` runtime assets | 19 files present |
| macOS bundle packager | 13 checks passed |
| Windows MSI packager | **Skipped**: WiX CLI/msiexec unavailable |
| Performance contract and baseline | Pass; recorded baseline, second suite, 0 regressions |
| Readiness evaluator fixtures | 5 passed |

## Coverage measurement

No line or branch coverage percentage is reported. `cargo-llvm-cov`, `llvm-cov`,
`cargo-tarpaulin` and equivalent instrumentation are not installed, and the suite
was not run under an instrumented build. What is measured is test inventory and
executed path evidence: 876 Rust tests, 3 CLI tests, 168 frontend tests, 45 VS Code
tests and 118 process checks. File-level test mapping in the quality module is not
line coverage and is not substituted for it.

## AI, agent and integration results

- Chat and streaming are verified through a deterministic mock provider, including
  cancellation and partial-reply persistence.
- Provider failure, timeout/refusal paths, breaker behavior, fallback and usage
  accounting are covered by the Rust suite. No real provider credential was
  available, so external API authentication is unverified.
- Colibri is reached through its documented OpenAI-compatible API: model listing,
  blocking chat, SSE streaming and usage frames. The runtime is named in status
  only when its own model list answers. Pull is refused with a Colibri-specific
  message; embeddings are not emulated.
- An autonomous run was observed through approval, file write, verification and
  restart persistence; a denied write left no file. A killed process recovered
  the run as `interrupted`, not permanently running.
- The integration path was exercised against loopback: REST test and call, saved
  `integration_call` approval, signed webhook delivery verified from raw bytes,
  event fan-out, incoming replay rejection and read-only SQLite with a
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

The performance gate now records the current benchmark suite as a baseline, runs
the same suite again and asks the app's own comparison endpoint for a result. The
recorded evidence requires a baseline id, at least three comparison rows, the
documented 25% / 2 ms / 3-sample tolerance and **zero regressions**. It passed on
this host; the comparison is stored at
`target/validation/performance-baseline.json`.

This proves the regression mechanism and a stable same-host run. It is not a
4.13-versus-4.14 timing comparison, a cross-machine baseline or a speedup claim.
The historical index-search measurement remains in `docs/performance/README.md`
under its original conditions.

## Platform verification

| Target | Build | Runtime |
|---|---|---|
| Linux x86_64 | Debug binary built and used; release package not built here | **Verified**: 118-check process run on this host |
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

The CI definitions were audited and the evaluator/VS Code steps were added.
`desktop-ci.yml` now runs the readiness fixtures and the VSIX suite; the existing
format, clippy, Rust, frontend, security, RustSec, release/version, packaging and
process checks remain. Android CI retains its hard validation gate. The release
workflow still requires all 14 contract assets and refuses an unsigned bundle.
No workflow was weakened, and no release was published.

## Release gate status

| Gate | Status | Reason |
|---|---|---|
| Gate 1 — Functional correctness | **PASS** | Rust, frontend, VS Code and 118 process checks pass |
| Gate 2 — Security | **PASS** | Repository gate, clippy and RustSec pass with 0 vulnerabilities; five warnings documented, owner sign-off pending |
| Gate 3 — Performance | **PASS** | Recorded baseline, second benchmark, non-empty comparison and 0 regressions; same-host evidence only |
| Gate 4 — Compatibility | **UNVERIFIED** | Linux runtime verified; Windows/macOS/Android runtime and release builds absent |
| Gate 5 — Data integrity | **PASS** | Migration, corruption/restore, transaction and backup tests pass; no production data touched |
| Gate 6 — Distribution | **UNVERIFIED** | Version/artifacts/checksums fixtures pass; no signed release bundle and no Windows MSI |
| Gate 7 — Documentation | **PASS** | Release notes, known issues, installation and versioning docs exist and are current |

Overall: **BLOCKED**. The evaluator exits non-zero for this evidence.

## Unresolved release blockers

1. Windows, macOS and Android runtime behavior is unverified on this host; their
   release artifacts were not generated or installed here.
2. No signed/notarized release bundle exists, so Gate 6 cannot be completed.
3. The five RustSec warnings have engineering triage but no recorded formal owner
   acceptance.
4. The Windows MSI packager could not run (no WiX/msiexec).
5. Automated browser layout, screen-reader and axe/WCAG validation was not run.
6. Line/branch coverage is unavailable, so no coverage percentage is claimed.
7. Real third-party Git, database, webhook and AI-provider services were not
   contacted; only loopback/mock peers were verified.
8. A real Colibri model was not downloaded; the Colibri integration is verified
   only against a loopback fixture.
9. A true full-disk ENOSPC failure and a multi-hour endurance/leak run were not
   executed.

## Recommendation

Do not publish 4.15.0 as a certified release. The functional, security,
data-integrity and measured performance gates pass, and Colibri is now implemented
rather than missing. The platform-runtime, signing, MSI and formal warning-acceptance
blockers are real. Complete the platform CI matrix, sign the artifacts, obtain owner
acceptance of the warnings, and run a real Colibri model plus a browser
accessibility pass before requesting release approval.
