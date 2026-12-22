## 4.22.0

JARVIS connection visibility. The Connections page now shows a live JARVIS connection indicator with the connection status, Host API status, authentication status, last successful connection, last heartbeat and failure reason, plus an expandable details section with client identity, Host API address, verification state and last successful communication. The existing Host API bearer middleware records verified request traffic as heartbeats and expires stale sessions after 15 seconds; live changes arrive over the existing local SSE stream without polling the Host API. Tokens and secrets are never included in the status.

## 4.21.19

CI green fixes. Rust formatting is restored, Clippy warnings are fixed (`module_inception`, `needless_return`, Windows-only dead code and `map_or`), and `terminal-screen.js` is added to the `.deb` assets so the package includes every runtime UI file. The Release Audit now exempts the historical v4.0.0 release's known missing assets (`SHA256SUMS.txt`, AppImage and SBOM) by exact name.

## 4.21.18

Features researched from Hermes Agent. Studio now auto-loads project instruction files from the open workspace root: `SOUL.md`, `.hermes.md`, `AGENTS.md`, `CLAUDE.md` and `.cursorrules`. They are read fresh for every chat turn and agent run, obey privacy exclusions, and have size caps. Chat also supports explicit `@folder/` references, which attach a safe, names-only folder tree without dumping file contents. The composer placeholder and workspace settings hint now mention these features.

## 4.21.17

Moved the agent modules into `app/src/agent/`: `agent.rs` and `multi_agent.rs` now live under one folder with `mod.rs`, and existing module paths continue to work through re-exports in `main.rs` and `agent/mod.rs`.

## 4.21.16

FreeLLMAPI desktop app detection. Studio now finds the installed FreeLLMAPI desktop app (Windows Store/MSIX and standard per-user data folders), reads its configured port (default 31415), and treats it as the local router when no Docker Compose project exists. Studio reports the desktop app as installed and healthy, never tries to start or stop it, and points the default router settings at its port with the desktop app's unified API key when the user has not configured a custom router or key. This also fixes the launch log saying FreeLLMAPI was not installed while the desktop app was running.

## 4.21.15

Terminal cursor, ANSI colors and appearance settings. The terminal screen now keeps per-cell SGR styles and renders all 16 ANSI colors, 256-color and truecolor values, bold, dim, italic, underline, inverse and strikethrough. A visible cursor is drawn in the terminal grid, with block, bar, underline and outline shapes plus blinking. Settings → Terminal adds color schemes (Sarthi Dark, Midnight, Solarized Dark, Dracula, Gruvbox Dark, Light or custom), font family/size, line height, cursor shape/blink, background, text, cursor color and all 16 ANSI palette colors. Preferences are saved in localStorage and applied immediately; terminal sizing follows the chosen font size and line height.

## 4.21.14

Fix the definition test source paths after the module move. `definition.test.js` now reads `src/workbench/index.rs` and `src/workbench/contract.rs` instead of the removed flat paths.

## 4.21.13

Reorganize the Rust source into a standard module folder layout. The flat `app/src/*.rs` files now live in `src/ai/`, `src/routing/`, `src/workbench/`, `src/server/` and `src/features/`, each with a `mod.rs`. `src/main.rs` declares the five top-level modules and re-exports the existing module names, so crate paths stay the same. Relative `super::` references in moved files and the source paths used by frontend tests and the security gate are updated.

## 4.21.12

Remove obsolete internal docs. Deleted the old devops, quality, engineering, multi-agent, self-improvement, collab and design folders, plus the archived phase and audit reports that nothing links to. Kept the two archive reports named by release scripts, and kept every doc linked from README, AGENTS.md, the app, website or release checks. Fixed the one remaining link in `docs/TESTING-STRATEGY.md` that pointed to the removed quality folder.

## 4.21.11

Back button on secondary pages. Pages opened from Settings (Local AI, Agents, Skills, Plugins, Team notifications, Usage, Manage projects) and other pages outside the main rail now show a Back button in the page header. It returns to the previous page, or to Settings when there is no history. Navigation history is kept in memory, so the settings section you came from is still open.

## 4.21.10

Terminal hang on Windows. The integrated terminal now answers the cursor-position query (`ESC[6n`) that PowerShell/PSReadLine sends at startup, replying with the current cursor position (`ESC[row;colR`) on the same session. Previously the shell waited forever for that reply and the pane stayed blank with no prompt. A query split across output chunks is still handled, and the screen emulator has a unit test for the reply.

## 4.21.9

No default project. Startup and project selection no longer create a folderless `Default` project; projects exist only when the person creates one. On upgrade, a legacy auto-created `Default` project (name `Default`, empty folder) is removed and its threads are kept as unassigned (`No project`) instead of being deleted by the cascade. With no active project, new and unassigned threads are stored with no project, listed under the default view, and the sidebar labels the switcher `No project`. Threads can still be moved into any project, and `project_id: ""` clears a thread's project. Tests cover fresh-install zero projects, unassigned threads, and the legacy migration.

## 4.21.8

The composer toolbar stays on one line. Context, Media, Transcribe, Meaning, Deep and Skill no longer wrap onto a second row. When the row runs out of room, the keyboard hint drops first and the remaining tools move into a hamburger menu that slides open smoothly with Escape and outside-click close. The layout re-measures on window or composer resize. No release or tag is published.

## 4.21.7

Deep search connections. Deep search can now use Brave Search, Serper and a self-hosted SearXNG instance in addition to Exa and Tavily. The Deep search settings gain a SearXNG URL field (HTTPS anywhere, plain HTTP only on localhost) and a Test search connection button that saves the settings and runs one real query through `POST /api/search/test`, reporting the result count, latency or the provider's error. Unsupported or incomplete connections are refused with a message that names the missing setting. Parsers and the connection-test flow are covered by unit tests and a loopback SearXNG fixture. No release or tag is published.

## 4.21.6

Repository actions repair. The Source Control pane now has Rename, Delete and Compare for local branches: rename validates both names through `check-ref-format` and reports the new current branch; delete refuses `main`, `master` and the checked-out branch, uses `git branch -d` unless a forced delete is explicitly confirmed, and answers 409 for an unmerged branch; compare is a read-only view of how far two branches moved, the commits unique to each side and a bounded diffstat. Conflict entries in `git status --porcelain=v2` (`u` lines) now show the conflicted file path instead of a blob hash. Agent shell commands that run destructive Git operations (force-push, remote branch delete, hard reset, discarding checkout/restore, force branch delete, worktree force remove, stash drop/clear) are refused before they run, with `cd repo && git …` and `git -C repo …` forms recognized, and a non-zero command exit is now reported as a failure with both streams. The health route has a test that asserts the running build version and configured router. No release or tag is published.

## 4.21.0

Functional workspace. The unified shell now restores the activity, project,
conversation, open file tabs, selected artifact, panel visibility and
appearance through one DOM-free state manager instead of scattering that truth
across independent localStorage keys. File tabs reopen only in the folder they
belong to, and switching folders clears a selection that no longer exists.
Projects use one response contract for both `folder` and `folder_path`, so
creating or switching a project opens the real folder, and archiving or deleting
the active project follows the server's fallback instead of leaving the old
folder scoped to the new name. The Files pane can preview any text, image or
binary artifact over a new bounded, workspace-confined `/api/workspace/preview`
endpoint, and `/api/workspace/download` exports the original bytes with a
sanitized attachment name. The artifact gallery gains preview, copy, rename,
delete and open-in-editor actions after real endpoint calls. Chat replies can be
retried without duplicating the user turn: the server rewinds to the last user
row and removes later assistant rows transactionally before replaying it.
Terminal sessions are now first-class: the server lists live PTYs, the panel
shows switchable session tabs with per-session scrollback, New opens a second
shell in the same folder, and close, restart, exit and reconnect paths are
handled without replacing another session. Tests cover the state manager,
project/retry contracts, preview and download routes, and terminal sessions.
No release or tag is published.

## 4.20.0

Unified workspace. The IDE shell now exposes one compact six-destination
activity rail — Home, Chats, Projects, Artifacts, Integrations and Settings —
instead of eleven mixed activities and an eighteen-button footer wall. Files,
Search and Source control remain callable from the palette and the sidebar
tools, and every advanced workspace (Agents, Missions, Runs, Quality, DevOps,
Team, Security, Knowledge, Marketplace, Performance, Plugins, Local AI and
Skills) is reachable from Home. A new Home dashboard, project/thread hierarchy
with rename, move, archive, restore and delete, artifact gallery with source
tabs, search, type filters and grid/list views, and an integrations workspace
with real connection states and connector setup all read their own endpoints.
Conversation archive is persisted in a new nullable `archived_at` column;
`/api/conversations` filters archived rows by default and exposes project id
and archive timestamps, while the update route accepts a title, project,
archive flag and token budget transactionally. The right AI dock gains a
Workspace tab whose chat, project, thread and artifact totals and current
project/model/provider are refreshed from live data, and the chat shows its
thread, project and model in a consistent header. Settings are regrouped into
one destination with General, Appearance, Notifications, Account, Model
Providers, Integrations, Terminal, Developer API, Skills, Keyboard Shortcuts,
Usage and Billing, Project Settings, Apps and Downloads, Archived and advanced
sections. The artifact walk skips generated trees so `.git` objects do not
crowd out files a person can open. Tests cover the archive/rename/move routes,
the artifact walk and the unified frontend surfaces. No release or tag is
published.

## 4.19.0

Release-candidate quality gate. Fixes the broken Team navigation: the view key
is now `collab`, matching `collabView`/`collabBtn`, so selecting Team no longer
hides every pane and leaves a blank workspace; a frontend test now checks every
registered view against the document. Team writes, including the presence
heartbeat, no longer lose `Content-Type` when `api()` merges caller headers, so
the server stops rejecting them with HTTP 415. The initial page no longer fetches the
full marketplace catalogue or the hidden Usage table, and a chat turn no longer
refreshes Usage while another view is open, removing seven startup requests and
one request per message. One-shot streaming replies now emit a single `done`
frame, with the end-to-end suite asserting both one-shot and real SSE turns. The
versioning strategy and release certification documents are brought up to the
current release line. Tests: 893 Rust (892 pass, 1 ignored), 3 CLI, 172
frontend, 129 process and 47 VS Code tests pass. No release or tag is published.

## 4.18.0

Production-hardening pass over reply persistence, startup diagnostics and crash
recovery. Every completed assistant turn — streamed or non-streamed, deep
search, local runtime or remote router — now commits its message, conversation
timestamp/model and usage row in one `IMMEDIATE` transaction; a failed write is
logged, reported as `saved:false` in the stream's final frame, and no longer
leaves a saved answer without usage (or the reverse). The process log opens
before setup runs, so a corrupt database or failed migration is recorded rather
than dying silently, and agent/workflow/mission recovery failures are logged
instead of discarded. Documentation now names the real config/data paths
(`~/.config/free-ai-studio/config.json`,
`~/.local/share/free-ai-studio/history.sqlite3`), the Android client's real
Java/HTTPS Host API transport, and the current schema columns. Tests: 893 Rust
(892 pass, 1 ignored), 3 CLI, 170 frontend, 129 process and 47 VS Code tests
pass. No release or tag is published.

## 4.17.0

Universal cross-platform finalization. Adds one tested platform adapter for
shell selection, command execution and path spelling; macOS interactive
terminals now prefer Zsh and validate `$SHELL`, Windows terminals fall back from
PowerShell to `%COMSPEC%`, and folder fields accept `~\` on Windows without
turning `C:\` into the ambiguous `C:`. Saved commands, DevOps stages, agent shell
steps and extension commands share the same `sh -c` / `cmd /C` rule. The
capability contract and diagnostics bundle now report the resolved terminal
shell, command shell and credential-store mode. A failed OS keychain write is
surfaced in Settings instead of claiming the OS store holds a key that was left
in the restricted config file. VS Code's selection command adds the active
file's language-server diagnostics to the prompt. Android preserves an unsent
composer draft across process death. Documentation now carries an honest
platform compatibility matrix. Tests: 892 Rust (891 pass, 1 ignored), 3 CLI,
47 VS Code, frontend and process suites; Windows, macOS and Android runtime
remain unverified from this Linux host. No release is published.

## 4.16.0

Central knowledge and learning layer over the existing memory, code-index,
embedding, project-intelligence and self-improvement systems. Adds knowledge
categories, source and verification fields, verified-only prompt context,
heading-aware documentation chunks with line attribution, hybrid semantic and
keyword retrieval with an offline fallback, duplicate and conflict detection,
secret refusal, retention, export/import, agent knowledge sharing, audit rows and
a Knowledge dashboard. Remote embeddings are opt-in; PDF/DOCX extraction is not
implemented. Tests: 887 Rust (886 pass, 1 ignored), 3 CLI, 170 frontend, 129
process checks. Retrieval evaluation on a 5-document labeled corpus measured
precision@3 1.00, recall@3 1.00, MRR 1.00, 0.348 ms mean retrieval, 1.870 ms
indexing and a 120-token assembled context.

## 4.15.0

Local-first ecosystem marketplace over the existing extension, skill, workflow,
theme and project mechanisms. Discovery, filters, search, recommendations,
install/uninstall/update/rollback with integrity and compatibility checks,
permission approval, nine real project templates, declarative themes, local
publisher submissions with hashed one-time tokens, administrator-token approval
and moderation, installation-verified reviews, reports and audit history. No
remote registry, cloud account or invented rating/download data. Tests: 876 Rust
(875 pass, 1 ignored), 3 CLI, 168 frontend, 45 VS Code, 118 process checks.

## 4.14.0

### Colibri local-runtime interoperability
- Detect Colibri through its OpenAI-compatible `/v1/models` surface when Ollama's `/api/version` does not answer, and name the runtime in Local AI instead of pretending it is Ollama.
- Route non-streaming and streaming local chat to `/v1/chat/completions` when `/api/chat` is absent, folding SSE deltas and usage into the same frames the existing chat recorder already understands. A genuine Ollama "model not found" keeps its pull guidance.
- Expose the detected runtime in status and capabilities, hide the pull form for runtimes that do not implement pulling, and return a clear refusal instead of `ollama pull` advice when Colibri owns model downloads.
- Add a Colibri backend preset (`http://127.0.0.1:8000/v1`) so the generic provider path is usable too. Model downloads and embeddings remain Colibri-managed/unsupported rather than emulated.
- Test detection, non-streaming fallback, streaming fallback and the preset against loopback fixtures; no real Colibri model was downloaded on this host.

## 4.13.0

### Advanced testing, validation and release certification
- Add a single local validation entry point, `scripts/ci/test-all.sh`, which orchestrates the existing Rust, frontend, VS Code, end-to-end, security, release-contract, packaging and performance suites and records each real exit status and duration in `target/validation/evidence.json`. No second test framework or duplicate fixture server was introduced.
- Extend the process-level end-to-end suite from 76 to 98 checks. The new block registers REST and webhook connectors, proves a saved `integration_call` ask rule refuses an unapproved GET and accepts the approved one, proves a non-GET call still requires its own approval, verifies a delivered webhook's HMAC-SHA256 signature over the wire bytes, publishes a real event to a subscribed webhook, rejects a bad incoming signature and a replayed delivery id, and exercises a read-only SQLite connector against a disposable database (schema, SELECT, DELETE refusal, `database_query` ask and approval).
- Add `scripts/ci/release-readiness.sh`, which evaluates Gates 1–7 from recorded evidence. It reports `UNVERIFIED` rather than passing when platform, signing or baseline-threshold evidence is absent, and exits non-zero while any mandatory gate is blocked. `scripts/ci/test-release-readiness.sh` proves complete evidence passes and failed, missing and partial evidence block the correct gate (5 checks).
- Add the readiness evaluator's fixtures and the 45-case VS Code extension suite to Desktop CI, so the VSIX contract no longer depends on a developer running its tests manually.
- Rewrite `docs/TESTING-STRATEGY.md` around the suites and commands that exist at this version, and add `docs/release/CERTIFICATION.md` with the actual local run evidence and every unresolved blocker.
- Local evidence: 862 Rust tests (861 passed, 1 ignored), 3 CLI tests, 167 frontend tests, 45 VS Code tests, 98 end-to-end checks, the security gate, the version matrix, the release contract, release metadata/checksum fixtures, artifact-gate fixtures, Linux metadata, installer dependency checks and `.deb` asset coverage all pass. Clippy `-D warnings` and `cargo fmt --check` pass.
- Not verified: Windows, macOS and Android runtime behavior on this Linux host; real third-party Git, database or webhook accounts; signed or notarized release artifacts; line/branch coverage (no llvm-cov/tarpaulin installed); automated browser layout and axe/WCAG scans (no browser driver installed); and a true full-disk ENOSPC injection. The readiness evaluator therefore reports the release as blocked rather than certifying it.

## 4.12.0

### Universal integration and interoperability engineering
- Add a central **integration inventory** (`app/src/integrations.rs`) that composes the existing provider list, local Ollama-compatible runtime, MCP health rows, extension summaries and open Git worktree instead of building another provider/MCP/plugin manager. A Settings → Integrations page supports search, category filters, real status badges, capabilities, health, activity and per-row actions.
- Add optional **connectors**: custom REST (bearer/custom header), GitHub, GitLab and Bitbucket read APIs (repositories, branches, commits, pull/merge requests, issues, pipelines/Actions), read-only SQLite schema/query, and signed outgoing/incoming webhooks. Non-GET REST calls require explicit approval; Git connectors are read-only.
- Add **status truthfulness**: `connected` is only shown after a stored successful connection test. Missing/expired credentials report `auth_required`; disabled connectors report `disconnected`; untested ones report `configured`; PostgreSQL, MySQL, Redis and a live VS Code bridge are marked unsupported with a reason, never connected.
- Add **credential and permission controls**: tokens and webhook secrets live in the OS keychain as `integration:<id>` and are never returned in API responses or logs. New `integration_call` and `database_query` actions default to ask. Webhook verification uses HMAC-SHA256 over timestamp, delivery id and body with a ±300-second window and replay rejection.
- Add **event and delivery tracking**: `project.created` and `agent.run.completed` publish to subscribed webhooks through a bounded asynchronous retry queue with delivery rows, status codes, attempts and errors; incoming events are recorded after signature and duplicate checks.
- Extend **MCP discovery**: when a server declares `resources` or `prompts`, Studio lists their metadata in the MCP panel without executing prompts or reading resource bodies; no request is sent to a server that did not declare the capability.
- Add `docs/INTEGRATIONS.md` (audit inventory, lifecycle, API, MCP, auth, permissions, webhooks, SDK, testing, limitations), `docs/integrations/example-rest-connector.json`, 11 backend integration tests, one mock MCP resource/prompt test and 5 frontend tests.
- Not covered: real third-party GitHub/GitLab/Bitbucket, webhook-receiver or PostgreSQL verification; WebSocket/GraphQL/OAuth-refresh connectors; PostgreSQL/MySQL/Redis drivers; per-query SQLite wall-clock timeout; a live VS Code bridge; and macOS/Windows runtime credential-store checks.

# Changelog

## 4.11.0

### Advanced UX, accessibility and interaction engineering
- Add a **command palette** (`Ctrl/Cmd+K`) with 22 real actions across threads, projects, panels, views, settings, models and tools, grouped results, recent-command memory, arrow-key selection and an explicit no-results state. Every command calls an existing app function.
- Add a **central shortcut registry** with platform-aware Ctrl/⌘ labels, duplicate-combination detection, shortcut help, and panel shortcuts that do not steal keystrokes from inputs. Existing save handling moved into the registry so it runs once.
- Add **searchable settings**: the filter covers every settings section plus the Local AI, Agents and Skills links appended by the IDE shell, with a useful empty result.
- Add an **optional first-run setup guide** for project, provider, local runtime, model and connection verification. It reads `/api/config`, `/api/local/status` and the open workspace, skips or reopens through the palette, and reports the real `/api/test` result instead of a fake completion. An unreachable endpoint was verified to show its actual error.
- Add a **localization foundation** with one translation table, key lookup with English fallback, named interpolation, `Intl` number/date formatting and persisted locale, used by the new palette, command and onboarding strings.
- Improve **accessibility**: skip link, labelled modal dialogs, combobox/listbox semantics and active-descendant for the palette, accurate theme control name/pressed state, focus moved to the onboarding action, Escape handling and reduced-motion preservation. The frontend suite now checks unique ids, landmarks, design tokens and WCAG AA contrast for all six accents in both themes.
- Expand the **design system** with spacing, type, radius, motion and the missing `--shadow-sm` token. New components use those tokens; the default accent swatch now matches the accent actually applied.
- Fix a real duplicate `settingsMessage` id that could send Privacy feedback into a hidden panel; each settings section now reports in the visible one.
- Add `docs/design/UX-PHASE22.md` and 11 new frontend tests (162 total). Live checks at 390, 1024 and 1440 px found no horizontal overflow; no screenshot or screen-reader certification is claimed.
- Not covered: VS Code and Android UI parity, screen-reader/axe-core testing, visual-regression snapshots, full legacy-string translation, and customisable shortcut mappings.

## 4.10.0

### Advanced performance engineering and runtime optimization
- Add a **central performance module** (`app/src/performance.rs`) that composes the existing router, agent queue, index, hardware inventory and request log instead of duplicating them. It reports process/system CPU, memory and pressure, disk, network, battery, GPU/VRAM, startup time, API medians/p95, database size and integrity, provider latency, agent queue depth and live background work.
- Add **platform-aware measurements with explicit nulls**: Linux reads `/proc` and `/sys/class/power_supply`; macOS uses `ps` and `sysctl`; Windows reads process RSS from `tasklist`. Missing values are listed as unavailable and are never estimated. GPU utilization and VRAM come only from `nvidia-smi`; AMD and Intel devices are inventoried without fabricated metrics.
- Add a **resource-aware agent scheduler** that is opt-in and can only lower the configured concurrency. Balanced, performance, power-saving and custom profiles use real core and available-memory figures; critical pressure can reduce future dispatches to one. Running tasks are never cancelled by the plan.
- Add **bounded API latency middleware** (512 samples, ids collapsed to `:id`) and a **seven-day performance telemetry store** with automatic pruning. Maintenance deletes only performance samples; conversations, projects, agent runs and files are untouched.
- Add **repeatable benchmarks and regression detection**: five samples per metric, medians, recorded baselines, and a regression only with a baseline, at least three current samples, a 25% relative and 2 ms absolute increase. A single noisy run cannot produce a regression.
- Optimize **large-index search**: SQLite now prefilters symbols by name or path before Rust scoring, preserving the existing exact/prefix/substring/path rules. On this repository the `fn main` search fell from **24.52 ms median / 25.34 ms p95** to **8.45 / 10.60 ms** with the same 20-request method; full index refresh stayed at ~1.53 s and idle RSS at ~109 MB.
- Add the **Performance dashboard** with measured resource tables, API/database/provider/agent/background summaries, benchmark controls and power-profile settings. Null values render as `unavailable`, not zero.
- Add `docs/performance/README.md` (audit method, baselines, architecture, profiles, regression rules, limitations), 6 backend tests, 2 frontend tests and `scripts/ci/performance-gate.sh`, which exercises the real binary's report, benchmark, baseline, thresholds, settings and maintenance contracts in CI.
- Not measured here: GPU utilization on this machine (no supported driver query), macOS/Windows runtime behavior on this host, multi-hour session growth, and profiler hotspots beyond the measured index search. The SQL prefilter remains a substring scan, not an inverted index.

## 4.9.0

### Enterprise security, governance and compliance engineering
- Add a **central security module** with a persisted security event log, incident timeline, agent and plugin emergency policy, release gates, bounded workspace scans, verified backups, a data inventory and evidence-based compliance readiness. Every reading comes from this install; no numeric security score is invented.
- Add **session and access visibility**: active/expired collaboration sessions with timestamps, logout, revoke-other-sessions, hashed-token storage, and a per-member or organization access history including failed authentication and expiry.
- Enforce a **zero-trust policy in the agent loop**: `agent_suspended` and per-capability switches (`reads`, `writes`, `terminal`, `tools`) are checked before every tool step and again when a paused action is re-authorized. The guard can only refuse; it can never grant a capability the run did not start with.
- Add **prompt-injection defenses**: untrusted tool output carrying instruction-override, extraction, role-confusion, exfiltration or destructive-command markers is wrapped with an explicit data-only notice and recorded as `suspected` before the next model step. The content is not silently trusted, and the limitation is documented.
- Add **plugin policy enforcement** before module load, a shared plugin inventory for the security view, and disable/enable controls that also feed incident response. Manifest permissions and wasmi fuel/memory limits still apply; the documentation says interpreter isolation, not an OS container.
- Add **incident response**: severity, owner, status, affected resources, timeline, post-incident notes and confirmed emergency actions to revoke organization sessions, stop live agent runs, suspend/resume agents, disable a plugin, pause deployments (intent only) or close. No emergency action deletes user data.
- Add **verified backup and recovery testing**: SQLite `VACUUM INTO` plus config, SHA-256 hashes, `0600` on Unix, integrity check, hash re-verification and an isolated restore test that opens a copy and counts readable tables. Encryption at rest is reported unavailable, not assumed.
- Add **CI/CD security gates**: `POST /api/security/gate` evaluates development, integration and production thresholds over scan findings, scan age, completeness and verified backups; a missing scan blocks. A repository gate checks tracked credential files, real PEM bodies, provider key shapes, security documentation and RustSec wiring in CI.
- Add the **Security dashboard** with posture, classification counts, findings, unavailable checks, agent policy, plugins, sessions/access history, incidents and emergency actions, release gate, compliance readiness, backups, privacy inventory and events. `docs/security/README.md` documents trust boundaries, controls, API and residual risk.
- Password authentication, MFA, account recovery, filesystem encryption at rest, automatic retention deletion, full data export and OS/container sandboxing are reported as unavailable or not implemented rather than simulated.

## 4.8.0

### Enterprise collaboration and team engineering
- Add **organizations, teams and members** with owner, administrator, developer, reviewer and viewer roles. Every route resolves the caller from a hashed session token and enforces the role on the backend; project membership is checked separately.
- Add **single-use, expiring invitations**: tokens are shown once, stored as hashes and accepted into a member session. Bootstrap is limited to Studio's loopback origin; removed members and revoked invitations lose access.
- Add **shared projects** over the existing project rows, with project members, owner, revisioned settings and ownership transfer. Stale revisions are refused instead of overwriting another member's change.
- Add **team tasks**: descriptions, acceptance criteria, priorities, deadlines, files, dependencies, seven statuses, comments, mentions and append-only history. Revisions detect concurrent updates.
- Add **agent participation without a bypass**: an authorized member assigns an existing multi-agent role, the mission still needs approval and the command permission, and AI changes are labelled human, AI-generated or AI-suggested with a separate human approval. A member cannot approve their own AI suggestion.
- Add **code review from real Git diffs**: branch/base/head validation, changed files, capped diffs, reviewers, line comments and recorded decisions. No route merges, rebases, force-pushes or discards uncommitted work.
- Add **project discussions, notifications and activity**: project threads and messages, task/review comments, `@handle` mentions, deduplicated notifications with preferences and read state, and a paginated, filterable append-only audit trail with project-scoped visibility.
- Add **shared knowledge** with six categories, search, version history, and indexed-code references scoped to the project.
- Add **Git collaboration reporting**: branches with commit, author and claimed ownership, uncommitted changes and conflicts, merge history and contributor counts, all read-only.
- Add **real-time infrastructure**: an in-process broadcast hub and SSE `collab-changed` events drive dashboard refresh; presence uses heartbeats with a 90-second TTL. No fake timer refresh is used.
- Add the **Collaboration dashboard** with real counts, presence, shared projects, tasks, reviews, members, invitations, knowledge, discussions, notifications, Git state and audit — plus `docs/collab/README.md`, 18 backend tests and 2 frontend tests.
- Co-edited text (CRDT/OT), a hosted multi-user account server and multi-process event delivery are reported as unavailable rather than simulated.

## 4.7.0

### Intelligent DevOps, deployment and cloud engineering
- Add **pipeline definitions, runs and stages**: validated JSON DAGs with dependency levels, parallel stages, `needs`, `when`, optional stages, per-stage timeouts, file requirements and four templates (verify, node-verify, release, deploy-local). Every command runs through the existing command permission and only with `approve: true`; the `quality` stage reads the Phase 17 assessment instead of rescanning.
- Add **run control and history**: cancellation aborts the task and marks unfinished stages, retry starts a new run that names the run it retried, and every stage stores its exit code and a capped log.
- Add **artifacts with integrity**: single files and directories are copied into Studio's data directory with SHA-256 digests (a sorted per-file tree digest for directories), and verification recomputes them from the stored bytes.
- Add **environments** for local and container targets with validation: absolute targets inside the workspace or the data directory, http(s) health URLs, credential-shaped literals refused, and secrets referenced from the OS keychain and resolved only at deploy time.
- Add **recreate deployment and rollback** for directory targets: a `.saarthi-deploy` marker protects unrelated folders, the previous tree is kept, the swap is atomic, a failed swap restores, checksums are recorded, and a health URL decides healthy/unhealthy while no URL is reported `unverified` rather than healthy. Rollback states that migrations and external state are not reverted.
- Add **health probes, incident classification and audit**: HTTP-only probes with latency, deterministic severity classification, merged open incidents and resolution with a note; saves, runs, cancellations, deployments, rollbacks, schedules and release preparations are audited with their approval flags.
- Add **container and infrastructure reporting**: Dockerfile/compose findings and approved build/logs/stats/inspect/trivy actions (only when the tools exist), plus line-based Terraform, Kubernetes, Ansible and Compose inspection with validation-only plans. Analysis says it is line-based rather than a parser.
- Add **release preparation and CI inventory**: version, changelog entry, tag existence, checksummed artifacts, quality status and named blockers, with no tagging or publishing; `.github/workflows` is listed and recent runs are read with `gh` only.
- Add the **DevOps dashboard** with pipelines, runs and stage logs, deployments and rollback, environments, health and incidents, containers, infrastructure, CI, release readiness and audit, plus `docs/devops/` (architecture, pipelines, builds, containers, cloud, IaC, environments, deployments, releases, monitoring, rollback, security, developer guide), 14 backend tests and 2 frontend tests.
- Cloud and remote deployment, rolling/blue-green/canary strategies and drift detection are reported as unavailable with reasons; no cloud integration is simulated.

## 4.6.1

### Code index completeness
- Index test files first, then source, then other text, and only then assets, so a file cap can no longer hide the files a quality assessment reads. Every walk records its cap, whether it was reached, and the kind of file it stopped on.
- Make the cap configurable with `index_max_files` (default 20,000), saved from the index pane or settings; the index status reports the limit and whether it was reached.
- Report `partial` in a quality assessment only when test or source files may be missing, and name the cap when assets or documentation were left out.

## 4.6.0

### Software quality and reliability engineering
- Add a **central quality assessment** that composes the Phase 16 findings and graph, the engineering check log, provider circuit breakers, mission counters and lockfiles into one stored assessment per gate. Rates with no denominator are `null`; missing sources are listed under `unavailable`.
- Add **three configurable gates** (development, integration, release) with measured rules: confirmed, potential and heuristic findings, module cycles, test presence, a passing check, documentation, and a supply-chain inventory. A release gate cannot pass with no recorded check, and policy changes need `approve: true`, are labelled `looserThanDefault` when relaxed, and are written to an audit trail.
- Add **regression baselines** that store measured counters with the git branch and commit, and compare only metrics present on both sides; a lower test count, more confirmed findings, more cycles, lower file coverage or a check that stopped passing is reported with both readings.
- Add **SPDX-shaped SBOM generation** from `Cargo.lock` and `package.json`, with duplicate-version detection. Licences are `NOASSERTION` and vulnerabilities `unavailable` instead of guessed.
- Add **isolated fault scenarios** (breaker trip and recovery, refused-write row survival, read-only storage, malformed provider JSON, atomic write-then-rename); `recovered` is true only when every assertion observed it.
- Add **read-only database integrity checks**: `PRAGMA integrity_check`, journal mode, and a temporary copy that must reopen with the same message count.
- Add **reproducible micro-benchmarks** of import extraction, path normalisation and Rust symbol extraction, reporting the median of three samples with no cross-machine claim.
- Add **file-level coverage and test selection** through the Phase 16 graph; when no test edge exists the strategy is `full-suite`, not an empty selection.
- Add **multi-agent integration**: a measured quality brief is appended to the verify stage of every engineering pipeline, and a quality event is recorded when a mission settles.
- Add the **Quality dashboard** with the assessment, rules, findings, history, reliability, supply chain, benchmarks, baselines, fault scenarios, integrity and gate policies, plus `docs/quality/` (architecture, static analysis, testing, regression, performance, security, reliability, fault injection, data integrity, supply chain, gates, dashboard, developer guide), 8 backend tests and 2 frontend tests.

## 4.5.0

### Advanced project intelligence & predictive engineering
- Add **persistent codebase knowledge graph** (`intel_files`, `intel_nodes`, `intel_edges`): indexes files, functions, classes, interfaces, dependencies, APIs, and database models with incremental updates based on content digest and analyzer version without redundant full-repository rescans.
- Add **multi-language deterministic parsing**: extracts import declarations, symbols, trait/interface implementations, API routes, and database models across Rust, JavaScript, TypeScript, Python, Go, Java, Kotlin, C#, C, and C++.
- Add **change impact analysis**: walks the dependency graph up to 4 levels of depth from changed files to discover directly and indirectly affected source files, test suites, and APIs.
- Add **predictive risk scoring**: computes an evidence-grounded heuristic risk score (0–100) and risk level (`low`, `medium`, `high`, `critical`) accounting for files changed, dependency reach, configuration changes, API and database modifications, cross-module span, and missing test coverage.
- Add **test intelligence**: maps tests to source files via dependency reachability and inline test blocks (`#[cfg(test)]`), selects relevant tests automatically, detects missing test coverage, and recommends full-suite runs when coverage is incomplete.
- Add **predictive defect and static finding analysis**: classifies findings into confirmed (unresolved relative imports), potential (redacted secret patterns, unbounded SQL queries), and heuristic warnings (unsafe blocks, dynamic code evaluation, shell strings, unbatched loop awaits).
- Add **architectural intelligence**: evaluates module coupling, cohesion, oversized modules, and detects circular import dependencies between modules.
- Add **multi-agent project intelligence**: injects authoritative codebase module structure and topology into Multi-Agent Mission task goals.
- Add **Project Intelligence Dashboard**: integrates into the Engineering panel with knowledge graph metrics, architectural coupling/cycles summary, static findings breakdown, and one-click graph rebuilding.
- Add `docs/engineering/PROJECT-INTELLIGENCE.md` and comprehensive unit test coverage with 20/20 passing tests.

## 4.4.0

### Self-improving development environment
- Add **measured self-evaluation**: one report aggregates missions, tasks, retries, first-attempt success, recovery, review rejections, tokens, tool errors, per-role and per-model performance, workflow density and maintenance state from rows the app already wrote. A rate without a denominator is `null` and printed as `not measured`, never zero.
- Add **verified engineering experience**: a lesson is stored only when a mission is terminal, succeeded and left an artifact (a file write, a command or a verifier check); failures are stored as normalised failure keys, user preferences are the only records trusted without a mission, unvalidated rows are hidden by default, confidence grows with use and stops below certainty, and deduplication plus workspace scoping keep retrieval honest.
- Add **privacy and retention controls**: goal sentences are stored only when the user opts in (otherwise a digest key), every row is scoped to one workspace, retention sets an expiry and purge removes exactly the expired rows.
- Add **deterministic improvement proposals**: a scan detects duplicate top-level definitions, files over 1200 lines, documentation naming missing paths and a missing test suite, and writes proposals with problem, evidence, benefit, risk, files, testing and rollback. Approving starts a Phase 14 engineering pipeline on an isolated branch; rollback creates a guarded revert commit.
- Add **controlled experiments**: two read-only missions (analyse → check → review versus check → review) over the same goal, compared success-first with tokens, elapsed time and task counts, labelled `sampleSize: 1`, and marked `inconclusive` when verification was dropped.
- Add **model advice**: measured runs, success, average tokens, duration and estimated cost per model, ranked under a user-chosen priority (balanced, reliability, speed, cost) with a stated reason. Advice never pins a model or spends tokens; unpriced models are labelled instead of guessed.
- Add **risk assessment** with an explicit heuristic label and evidence lines, a **maintenance** section, and a **governance trail** of settings changes, scans, approvals, rejections, rollbacks, experiments and deletions.
- Add the **Improve dashboard** with quality tiles, agent and model tables, model advice, workflow recommendations, proposals, experiments, knowledge search and preferences, risk, maintenance and event log, plus an emergency stop.
- Add `docs/self-improvement/` (architecture, experiences, agents, workflows, models, proposals, experiments, governance, prediction, metrics, developer guide), 16 backend tests and 4 frontend tests.

## 4.3.0

### Autonomous engineering
- Add **project intelligence**: a bounded workspace scan reports languages, source/test/documentation counts, manifests, frameworks, declared dependencies and entry points, cached against the git fingerprint and refreshed when HEAD or the file counts move.
- Add **requirement intake**: a request that names nothing is planned by asking at most two questions instead of guessing; every pipeline records deterministic acceptance criteria and the risks the project profile implies. A `needs-input` pipeline calls no model.
- Add **engineering pipelines** on top of missions: analyse → plan → implement → verify → document → review, with the analysis facts in every plan and a trace that labels each acceptance criterion `verified`, `no-artifact`, `in-progress` or `not-verified` from the mission's own evidence.
- Add **autonomy levels** 1–3 mapped to mission task approvals: assisted gates every stage, supervised gates stages that change files, autonomous runs the authorised plan. Branch creation and commits are `Action::Git` decisions that still require approval at levels 1 and 2.
- Add **checks and repair**: `cargo check` behind the command permission with classified failures and suggestions, and a bounded four-stage repair mission (diagnose, fix, verify, review) that never self-loops.
- Add **delivery**: a delivery branch named from the goal and a commit that stages only the files the pipeline itself wrote, through the same guarded git helpers the Source control pane uses.
- Add **measured metrics**: run, mission, task, retry, verification and command counts over 30 days, plus lcov coverage when a file exists; unavailable values are labelled instead of estimated.
- Add the **Engineering dashboard** with the project profile, metrics, autonomy control, pipeline launcher, question intake, stage list, acceptance trace, checks, delivery and an emergency stop that cancels live missions and runs.
- Add `docs/engineering/` (architecture, pipelines, autonomy, safety, debugging, testing, git, metrics, developer guide) and unit plus scripted-provider integration tests for intake, approval gating, a full six-stage run, delivery refusal and the emergency stop.

## 4.2.0

### Multi-agent missions
- Add **Mission control**: one request becomes a plan of tasks, and every task is delegated to the specialised agent whose role fits it — planner, architect, coding, debugging, testing, code review, documentation and research. A task is a real agent run created through the same entry point as a run you start yourself, so the workspace, budget, queue, approval gate and per-profile tool rules all apply unchanged.
- Add the mission supervisor: dependency graph, parallel execution under a writer-conflict rule (two tasks that may write the same file never run together), retries that create a fresh run with the failure in its goal, dependents blocked instead of silently skipped, approval checkpoints, pause/resume/cancel with cancellation propagated through `stop_run`, restart recovery, and a frozen report whose task, file and command lists are quoted from the runs' own step logs.
- Add a typed agent message log (assignment, completion, error, request, status, report) with the orchestrator as the only writer outside user actions, so coordination is traceable and cannot loop.
- Add per-role model assignment at `GET/POST /api/mission-roles`; the pinned model is sent as the run's task-scoped model, and a retry after a failure falls back to the routed default.
- Agent runs now honour the run's own model for its steps (adaptive routing still wins for steps it classified), so one agent in a team can run on a different model from another.
- Add the Mission control dashboard: role cards with model pins, a create form for the feature/debug/audit workflows and custom task lists, mission cards with real progress, task timeline with dependencies and run ids, the message log, the report, and pause/resume/cancel/approve controls.
- Add `docs/multi-agent/` (architecture, orchestrator, agent SDK, lifecycle, protocol, context, tool permissions, workflows, troubleshooting) and unit plus orchestration tests against a scripted provider, including parallel start order, blocked dependents, approval hold, cancellation and a pinned model reaching the wire.
## 4.1.0

### Plugins
- Add a **Plugins** page: one catalog over extensions (wasm tools, HTML panels,
  provider presets) and skills, with enable/disable, per-extension settings,
  declared permissions, panels and removal in one place.
- Enforce enablement instead of hiding it: a disabled extension is not advertised
  to the model, refuses direct runs, tool calls and panel requests, and stops
  contributing provider presets.
- Add per-plugin settings, validated as a flat bounded object and delivered to
  the sandbox through the new `env.config` host call.
- Add a marketplace over registry indexes a person adds. There is no bundled
  catalog: a registry must be HTTPS (or loopback), every download is checked
  against its declared SHA-256, archives are extracted with traversal and size
  limits, and the manifest id must match the chosen listing.
- Add `POST /api/plugins/validate`, which runs the installer's own manifest
  parser against a folder or an inline manifest.
- Add `GET /api/skills/:id/export`, so a skill can be copied or committed as the
  exact `SKILL.md` it is.
- Add a working example plugin (`examples/plugins/hello-studio`) with two
  sandboxed tools, a JSON formatter panel and an Ollama preset, plus a test that
  installs it and runs both tools.

### Documentation
- Add `docs/plugins/`: architecture, manifest specification, permissions and
  security, marketplace, SDK reference, developer guide and the example
  walkthrough.

## 4.0.0

### Reliability
- Reject malformed JSON from successful router responses instead of converting it into a fake assistant answer.
- Reject successful JSON responses that do not contain supported chat message content.
- Return a clear gateway error for malformed one-shot streaming responses.
- Add regression tests for invalid JSON, missing content, plain text and structured text parts.

### Release
- Start the Sarthi Studio desktop 4.x major release line.
- Keep Android, VS Code and website versioning independent.
- Move historical 3.x release notes to [the archived changelog](docs/release-history/CHANGELOG-3.x.md).

## Previous releases

Historical 3.x release notes are preserved in [CHANGELOG-3.x.md](docs/release-history/CHANGELOG-3.x.md).
