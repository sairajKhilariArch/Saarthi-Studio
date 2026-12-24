# Sarthi Studio — desktop, Windows, macOS, Android and VS Code

<img src="app/static/brand/logo.svg" width="88" height="88" alt="Sarthi Studio logo">

A Rust-powered local AI coding/chat workspace that works with FreeLLMAPI. The backend, local HTTP server, router client, settings persistence, usage tracking, folder workspace API, and SQLite history are implemented in Rust (`axum`, `reqwest`, `rusqlite`). The interface uses HTML, CSS, and JavaScript, served locally by the Rust app and shown in the application window: a compact agent-style shell with threads, a file explorer, tabbed editing, and a router-backed chat.

## Install a release (downloaded artifacts)

A `v*` tag or a manual workflow dispatch builds and verifies every artifact. A tag alone does **not** publish: a public GitHub release is created only by a dispatch with `publish=true` and an existing tag, and the publish gate still refuses unsigned bundles. The release names are:

| Platform | Artifact | Install & run |
| --- | --- | --- |
| Linux (deb) | `free-ai-studio_<version>-1_amd64.deb` | `sudo dpkg -i free-ai-studio_*_amd64.deb`, then launch **Sarthi Studio** from the menu or run `free-ai-studio` |
| Linux (AppImage) | `sarthi-studio_<version>_x86_64.AppImage` | `chmod +x`, double-click or run it directly — nothing else needed |
| Linux (portable) | `sarthi-studio_<version>_linux-x86_64.tar.gz` | Extract and run `./free-ai-studio` (use `./install-and-run.sh` for the full source-build install instead) |
| Windows (zip) | `sarthi-studio_<version>_windows-x86_64.zip` | Extract and run `free-ai-studio.exe` (WebView2 ships with Windows 10/11) |
| Windows (MSI) | `sarthi-studio_<version>_windows-x86_64.msi` | Run the installer; it is currently **unsigned** |
| macOS (universal) | `sarthi-studio_<version>_macos-universal.app.zip` or `..._macos-universal.tar.gz` | Unzip and open the app. **Unsigned and not notarized**: right-click → Open on first launch. |
| Android | `free-ai-studio-android.apk` (AAB: `free-ai-studio-android.aab`) | **Unsigned diagnostic build**: sign it with the release keystore before installing or distributing |
| VS Code | `free-ai-studio-vscode.vsix` | In VS Code: Extensions view → `…` → **Install from VSIX…** — or run `code --install-extension free-ai-studio-vscode.vsix` |

Every release ships one global `SHA256SUMS.txt`, a CycloneDX `sbom.cdx.json`, `release-manifest.json` (version, source commit, workflow run and every artifact hash) and `RELEASE_NOTES.md`. Verify before installing:

```sh
sha256sum -c SHA256SUMS.txt
```

All creatives talk to your router on `127.0.0.1` only — nothing is uploaded anywhere except the request you send.

## One-command install (from source)

1. Extract `SAARTHI-STUDIO-rust-ubuntu.zip`.
2. Open a terminal inside the extracted `SAARTHI-STUDIO-rust-ubuntu` folder.
3. Run:

   ```bash
   ./install-and-run.sh
   ```

The installer checks every prerequisite before it builds and names the missing ones instead of failing with a bare compiler error. It installs the missing apt packages (including `mold`, `pkg-config`, and the GTK/WebKit/AppIndicator development packages), installs the stable Rust toolchain if needed, builds the Rust app in release mode, starts FreeLLMAPI via Docker Compose, and creates an Applications-menu shortcut named **Free AI Suite (Rust)**. The first Rust build downloads crates from the Cargo registry, so internet is required during installation.

To inspect the dependencies without changing the machine, run `./install.sh --check`. It prints every missing command and native library with the apt package that provides it, then exits non-zero. `./install.sh --deps-only` installs those dependencies and exits before building. The normal install path runs the same check, installs what is missing, and re-checks the result before continuing.

The installer reuses `~/freellmapi` if it exists. It preserves FreeLLMAPI's existing `.env`, database, provider configuration, and the AI Studio's existing local settings/history outside the application folder. It does not remove or reset provider settings.

After that, launch **Free AI Suite (Rust)** from the Ubuntu Applications menu, or run `~/.local/bin/sarthi-studio`.

## First-time setup

When the app opens, choose **Provider setup** to open FreeLLMAPI. Configure the upstream provider credentials and any fallback chain there. Then create/copy the FreeLLMAPI unified API key and save it in **Router settings** in the app. You only need to do this once unless you change keys.

Never share the unified API key, provider keys, or `.env` file in chat or public logs.

## Open it as a website (hosted mode)

The app is a local web service — the window and the website are the same UI. After launch, open the site directly at:

```text
http://127.0.0.1:8765
```

Everything works in the browser: chat with Deep search, files, skills, settings. Run it without a window when you want it as a hosted service:

```bash
FREE_AI_STUDIO_NO_GUI=1 ./target/release/free-ai-studio     # serve the website only
FREE_AI_STUDIO_PORT=9000 ./target/release/free-ai-studio   # choose your port
```

Use it from a phone or another computer on your network — the site binds to `127.0.0.1` only, so reach it through an SSH tunnel rather than exposing a port:

```bash
ssh -L 8765:127.0.0.1:8765 user@machine      # then open http://127.0.0.1:8765 there
```

The **Android companion app** connects to this machine through the desktop Host API instead of the browser: enable it with `FREE_AI_STUDIO_HOST_API_ENABLED=true`, `FREE_AI_STUDIO_HOST_API_BIND=<LAN IP>`, a TLS cert/key (`FREE_AI_STUDIO_HOST_API_TLS_CERT` / `..._KEY`), then create a pairing token with `free-ai-studio host-token create`. See `PLATFORM-ARCHITECTURE.md` for the security model.

## Features

- **Projects**: multiple projects with real server-side scoping — every thread list is filtered by the active project; create, rename, archive or delete from the sidebar switcher, and opening a project reopens its folder. No project is created for you: a fresh install starts with none, and threads without a project appear as independent chats (older builds' automatic Default project is removed and its threads are kept).
- **Skills**: local `SKILL.md` packs discovered from the opened project, the user config dir, `~/.agents/skills` and a bundled set; enable/disable, inspect content, and enabled skills are injected into the chat system prompt
- **Plugins**: one catalog over extensions and skills. An extension is a folder with `manifest.json` that can add sandboxed wasm tools, read-only HTML panels and provider presets; a skill is a `SKILL.md` instruction pack. Enable, disable, configure and remove both in one place, browse a marketplace of registries you add (no bundled catalog, every download SHA-256 checked), and validate a manifest before shipping it. A disabled plugin stops running, not just showing. See [docs/plugins/](docs/plugins/ARCHITECTURE.md) and the working [example plugin](examples/plugins/hello-studio/).
- **Skill picker in the composer**: attach a skill to one message with a chip, or let keyword auto-suggest propose one from your draft; the request carries the chosen skill to the router
- **Media attachments in chat**: attach images, audio or video to a message in the composer; files are stored with the message (SQLite, per-message attachment store), rendered inline in the thread, and folded back into the provider request only for the newest user message so history never re-sends stale media. Image/audio go to models that accept them; video is delivered as a data URL the way OpenAI-compatible servers accept it, and a provider without that form answers with a clear upstream error. Embeddings and transcription are separate router features and are not exposed in the composer yet.
- **Agent pages**: Workspaces (projects + open folder), Agents (skills as runnable agents), Integrations (live router/workspace/round-trip status with testers), Artifacts (flat, extension-grouped file list of the open folder) and Automation (saved prompt recipes that load into a fresh chat round)
- **Mission control**: one request becomes a plan, and each task goes to its own agent — planner, architect, coding, debugging, testing, review, documentation or research. Independent read-only work runs in parallel, two writers never share a file, failed runs retry as fresh runs and blocked dependents are reported as blocked. Every task is a real agent run with its own model, and the report quotes the steps, files and commands those runs actually produced
- **DevOps and delivery**: pipeline definitions run real project commands through the command permission behind an explicit approval, with dependency levels, cancellation, retry-as-new-run, artifacts checksummed and re-verified, environments that refuse literal credentials and resolve keychain references only at deploy time, recreate deployments that only replace a marked directory and keep the previous tree for rollback, HTTP health probes with deterministic incident classification, Dockerfile/compose and Terraform/Kubernetes/Ansible inspection, `.github/workflows` read without being rewritten, and release readiness that names every missing input — cloud, remote and canary deployment are reported unavailable rather than simulated
- **Software quality**: one assessment built from the knowledge graph, the engineering check log, provider breakers, mission history and lockfiles — confirmed, potential and heuristic findings, file-level coverage, three configurable gates that cannot pass on a missing check, regression baselines compared only where both readings exist, an SPDX inventory that says NOASSERTION instead of guessing licences, isolated fault scenarios and read-only database integrity checks
- **Self-improvement**: Studio measures what its own missions actually did — success, first-attempt rate, recovery, review rejections, tokens, tool errors, per-role and per-model performance — and learns only from finished missions that left evidence. A scan turns duplicate definitions, oversized files, documentation drift and missing tests into reviewable proposals, an approved proposal is implemented on an isolated branch by the engineering pipeline, and a guarded revert undoes it. Experiments compare two read-only workflows, model advice ranks measured runs under your chosen priority, and nothing here can change permissions, credentials or approval rules
- **Engineering**: describe a change and Studio analyses the project first, then runs a pipeline of real agent stages — analyse, plan, implement, verify, document, review. Autonomy levels decide which stages wait for you, acceptance criteria are traced to evidence instead of promises, checks classify failures, and delivery creates a branch and commits only the files the pipeline wrote
- **Streaming chat**: replies stream in live with a caret and a working **Stop** button (the partial answer is saved); light and dark themes with a switcher that persists
- **Backend presets**: thirteen OpenAI-compatible platforms (FreeLLMAPI, OmniRoute, Colibri, Groq, Gemini, OpenRouter, Mistral, Cloudflare Workers AI, Hugging Face, Cerebras, Novita, Together, DeepInfra) pickable in Settings; OmniRoute additionally has start/stop lifecycle control in Integrations
- **Local AI**: run chat and agent turns against Ollama (`127.0.0.1:11434`) or Colibri (`127.0.0.1:8000`) with no cloud and no fallback to a remote provider; the runtime is detected from its own model list, and Colibri's OpenAI-compatible chat/streaming API is used when its native `/api/chat` route is absent
- **Universal integration inventory**: one Settings page lists the providers, local runtime, MCP servers, extensions and local Git that already exist, alongside optional REST, GitHub, GitLab, Bitbucket, read-only SQLite and signed-webhook connectors. A `Connected` badge appears only after a stored successful test; `Configured`, `Auth required`, `Failed`, `Disconnected` and `Unsupported` are separate. Credentials stay in the OS keychain, new `integration_call`/`database_query` permissions default to ask, and the page links to each existing system instead of duplicating it. See `docs/INTEGRATIONS.md`
- **Deep search**: a composer toggle that researches the question with planned web queries (Exa, Tavily, Brave Search, Serper or a self-hosted SearXNG URL, with a Test search connection button in Settings) or a provider's built-in web tools (Gemini grounding, OpenAI web_search), streams each step, and replies with cited sources
- Rust HTTP backend and OpenAI-compatible router client
- Persistent conversations and message history (SQLite)
- Workspace explorer: open any local folder, browse the tree, and edit files in tabs
  - Atomic saves (temp file + rename), `Ctrl+S`, `Tab` indentation, line numbers
  - Create, rename, and delete files/folders, with unsaved-change protection
  - Scratch pad for pasting one-off code, and “Attach to chat” for file context
- Markdown replies with code blocks and copy buttons; threads with automatic titles
- Usage/error log with latency and token counts when the provider reports them
- Router connection test and saved settings
- **Token-budgeted context** sized like a coding agent: a hard per-request ceiling (6k tokens by default), a names-only project outline, old attachments replaced by one-line markers, and head/tail cropping so a long thread never resends itself. The composer shows a live `~used / budget` meter
- **Router console**: the FreeLLMAPI dashboard's providers, model catalog, routing strategy, analytics, logs and free-tier budget, served from inside the app over loopback
- **Docker lifecycle**: Studio starts the router only when it is stopped, and stops it on exit only if Studio started it
- **Native window**: the UI opens in an application window (Tauri 2 + the system webview), not a browser tab; `--browser` keeps the browser flow if you prefer it
- Binds to `127.0.0.1` only; keys are stored server-side in the OS credential store, with a permission-restricted `0600` config file as fallback
- One-click launcher for the Rust app and FreeLLMAPI Docker service

The editor edits text; it does not execute code. A separate Terminal panel runs a real PTY on the desktop host. Workspace access is confined to the folder you explicitly open: paths are canonicalised, `..`/absolute escapes and symlinks leaving that folder are rejected, binary and files over 1 MB are refused, and workspace routes reject non-loopback hosts/foreign origins. Automatic fallback is controlled by FreeLLMAPI and depends on available provider quota. Free tiers are not unlimited.

## Runs as an application window, not a browser tab

The desktop binary links Tauri 2 and loads the same local UI in the system webview (WebKitGTK on Linux, WebView2 on Windows). That keeps the download small — no bundled Chromium — and closing the window shuts down the local server, then stops the router if this run started it.

```bash
free-ai-studio              # application window
free-ai-studio --browser    # open in your default browser instead
free-ai-studio --no-gui     # headless server (used by tests and the extension)
```

Windows users run `free-ai-studio.exe` from the release zip; WebView2 ships with Windows 10/11.

## Router console and Docker lifecycle

Studio reads where FreeLLMAPI is installed from `~/.config/sarthi-studio/freellmapi-dir`, starts it with `docker compose up -d` when it is not answering, and records ownership in `~/.config/free-ai-studio/router-owned.json`. On exit it runs `docker compose down` **only** when it started the router itself, so a router you launched by hand keeps running.

```bash
free-ai-studio router status|start|stop
```

The console signs in with FreeLLMAPI's loopback desktop session (`POST /api/auth/desktop-session`); a server install can sign in once with its dashboard email/password and the session token is cached in a `0600` file. Everything the console does goes through Studio's local bridge — provider keys are typed into the router, never stored by Studio.

## VS Code extension

`vscode-extension/` packages the same interface as a `.vsix`. It probes `http://127.0.0.1:8765/api/health`; if the desktop app answers it embeds it, and if it does not the extension starts its **own** built-in server (same context budget, same conversation store, same router console bridge) inside VS Code. Editor commands attach the active file or the current selection, and the built-in server's folder API is limited to the workspace VS Code has open.

The built-in server now implements the desktop API surface the UI uses — streaming chat (`/api/chat/stream`), skills, projects, workflows, the model catalog, usage pagination/sorting/charts, opening URLs, live conversation-change events (`/api/events`), and the media attachment store with attachment serving. Known limitations of the built-in server (it is a plain Node process inside the extension host):

- **No terminal panel.** There is no PTY in the extension host; `/api/terminal/*` answers `501` with that message. Use VS Code's own terminal or the desktop app.
- **No process supervision.** Starting/stopping the FreeLLMAPI or OmniRoute gateways lives in the desktop binary; the built-in server answers with an instruction to start them yourself.
- **Folder scope.** Projects and the file/artifact APIs are limited to the folder VS Code has open; opening another folder means File → Open Folder.

## Addresses and local data

- AI Studio: `http://127.0.0.1:8765`
- FreeLLMAPI dashboard: `http://127.0.0.1:3001` by default
- Settings: `~/.config/free-ai-studio/config.json`
- Last opened folder: `~/.config/free-ai-studio/workspace.json`
- Chat history: `~/.local/share/free-ai-studio/history.sqlite3`
- App log (structured log beside the database): `~/.local/share/free-ai-studio/studio.log`; the source installer also redirects stdout to `~/.local/state/sarthi-studio/studio.log`

## Troubleshooting

```bash
cd ~/freellmapi && sudo docker compose ps
cd ~/freellmapi && sudo docker compose logs --tail=100 freellmapi
cat ~/.local/share/free-ai-studio/studio.log
```

If the Rust build fails, run `cargo build --release` inside `~/.local/share/sarthi-studio/app` and review the first compiler error. Rust dependencies are version-pinned in `Cargo.toml`; Cargo may create `Cargo.lock` during the first build.

FreeLLMAPI is a separate project: https://github.com/tashfeenahmed/freellmapi — its dashboard (`http://127.0.0.1:3001` by default) is where provider keys and fallback chains are configured. Saarthi's internal router (default port 3001, Studio UI 8765, JARVIS Host API 8766) is separate from the external Microsoft Store FreeLLMAPI desktop app (default `http://127.0.0.1:31415/v1`); configure the external app in **Settings → Connection → External FreeLLMAPI**. Its key stays in the OS credential store and selecting it does not change the internal router or Host API. See `docs/FREELLMAPI-EXTERNAL.md`.

## Other GitHub projects this app uses

- **[FreeLLMAPI](https://github.com/tashfeenahmed/freellmapi)** — the OpenAI-compatible router this studio is built around. Sarthi Studio starts it via Docker Compose when it is not answering, proxies every chat request to it, and embeds its provider dashboard in the Router console.
- **Backend presets** also reach other OpenAI-compatible endpoints directly (Hugging Face, OpenRouter, Groq, Gemini, OpenAI, Mistral, Cloudflare, Together, Novita, Cerebras, OmniRoute) — all configured from Settings → Provider setup, keys stay in the local OS credential store (or the `0600` config fallback).

## Contacts

- Source & issues: https://github.com/sairajKhilariArch/Saarthi-Studio/issues
- FreeLLMAPI (upstream router): https://github.com/tashfeenahmed/freellmapi
- A standalone marketing/help site (simple landing page: what the app is, how to use it, installation steps, contacts) lives under `website/` on `main` and deploys to GitHub Pages.

## Monorepo layout and application roles

The Rust desktop app remains the **primary product and intended host**. Its existing Rust service and web UI remain at `app/`; the desktop README, build scripts, and data locations remain the root-level source of truth.

- **Desktop + Windows host:** `app/` — Rust service, application window and web UI. Do not move or replace these files as part of Android work.
- **VS Code extension:** `vscode-extension/` — TypeScript extension, built-in server, and tests.
- **Android companion:** `android/` — independent Gradle project, Android source/tests, Android-specific changelog, and Android CI. It shares the desktop UI's dark, accent-led visual language.
- **Build toolchain:** `.cargo/config.toml` + `rust-toolchain.toml` pin nightly (the config uses `-Z threads`) and link with mold for fast development builds, so `mold` must be installed (`apt install mold`) or the link step fails with `cannot find 'ld'`. The cranelift backend is deliberately disabled — it aborts on the Tauri/GTK window code. Android requires JDK 17 — newer JDKs can break Gradle 8.9's embedded Kotlin.
- **Platform architecture:** see [`PLATFORM-ARCHITECTURE.md`](docs/PLATFORM-ARCHITECTURE.md) for the desktop-host/Android-client plan and the security requirements for remote access.
- **Android build:** `cd android && gradle testDebugUnitTest lintDebug assembleDebug assembleDebugAndroidTest assembleRelease bundleRelease` (requires JDK 17, Gradle 8.9, and Android SDK Platform 35).

**Platform parity (current state):** the Android client supports both Direct Router and Desktop Host mode (authenticated HTTPS, bearer host token — see `docs/android/`). Both paths stream responses. The Host API advertises `streaming: true` and `attachments: false`; text/image attachments remain available in Direct Router mode and stay on the phone. Desktop-only terminal, unrestricted filesystem and extension execution are not exposed to Android. The authoritative matrix is in [`docs/PLATFORM-ARCHITECTURE.md`](docs/PLATFORM-ARCHITECTURE.md).

## Production readiness

### Android (companion client)
- `release` build type uses R8 minification and resource shrinking; `targetSdk` 35. Version `1.52.0` (version code `62`). Release APK/AAB are unsigned and signed with the project's release keystore at distribution time.
- The "Android CI" workflow gates every `android/**` change on unit tests, lint, debug + release assembly, and emulator instrumentation, and uploads the **unsigned** release APK/AAB as `sarthi-studio-android-release-unsigned`. Sign artifacts with your own keystore at distribution time.
- Plaintext router endpoints are restricted to loopback/private LAN ranges via `network_security_config.xml`; public hosts must use HTTPS.
- Local helper: `android/BUILD-APK-UBUNTU.sh` runs unit tests, lint, debug and release assembly.

### Desktop (Rust host)
- **Current desktop version: 4.22.0** (no release or tag published). Android, VS Code and the website retain independent version numbers.
- The "Desktop CI" workflow builds, tests, and clippy-gates every `app/**` change against the committed `Cargo.lock`.
- Pushing a `v*` tag runs "Desktop Release" and attaches all 11 assets: Linux x86_64 tarball, `.deb` (cargo-deb) and AppImage; Windows x86_64 zip and MSI; a macOS universal `.app.zip` and tarball (unsigned, built on `macos-15-intel`); the unsigned Android APK/AAB (`free-ai-studio-android.apk`/`.aab`); the VS Code extension (`free-ai-studio-vscode.vsix`); and `SHA256SUMS.txt`.
- Release profile: LTO, single codegen unit, symbol stripping. The binary resolves its static UI directory at runtime (`FREE_AI_STUDIO_STATIC_DIR` override → installed `../share/sarthi-studio/static` → macOS `../Resources/static` → adjacent `static/` → source tree for `cargo run`), so one binary works from every packaged layout.

