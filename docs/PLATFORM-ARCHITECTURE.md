# Sarthi Studio platform architecture

This document describes the application that exists at 4.18.0. It is not a
roadmap: features are listed only after their route, adapter or client path is
present. Runtime evidence and its limits are recorded in
[`release/CERTIFICATION.md`](release/CERTIFICATION.md) and the platform matrix
below.

## Product roles

- **Desktop (Linux, Windows, macOS) is the primary product and host.** It owns
  the local Rust service, provider/router credentials, the authoritative
  conversation and project stores, the terminal, the code index, LSP, agents and
  the local UI.
- **Android is a companion client.** It talks either directly to a configured
  OpenAI-compatible router or to the authenticated desktop Host API. It does not
  run the desktop service, terminal, unrestricted filesystem or extension
  sandbox.
- **The VS Code extension is an editor surface, not a second AI engine.** It
  embeds a running desktop app when one answers on loopback, and otherwise
  starts its own local Node server over the shared Studio API. Provider calls,
  history packing, agent runs, MCP and permissions come from that server.

## Shared core and adapters

The shared core lives in `app/src/` and is reused by the desktop UI, the VS Code
embedded server and (over HTTP) Android:

| Shared capability | Implementation |
|---|---|
| Chat, streaming, cancellation | `main.rs`, `events.rs`, `providers.rs` |
| AI router and local models | `router*.rs`, `local.rs`, `openai.rs`, `model_scope.rs` |
| Conversations, memory, knowledge, RAG | `memory.rs`, `knowledge.rs`, `index.rs`, `embeddings.rs`, `context.rs` |
| Agent engine, queue, workflows | `agent.rs`, `multi_agent.rs`, `workflow.rs`, `engineering.rs` |
| Plugins, skills, marketplace | `extensions.rs`, `extension_run.rs`, `skills.rs`, `marketplace.rs` |
| MCP | `mcp.rs`, `mcp_oauth.rs` |
| Configuration, permissions, security | `main.rs`, `permissions.rs`, `security.rs`, `host_security.rs` |
| Logging, diagnostics, performance | `oplog.rs`, `diagnostics.rs`, `performance.rs`, `health.rs` |

Platform-specific behavior is isolated behind adapters:

| Adapter | Location | Behavior |
|---|---|---|
| Shell and path rules | `app/src/platform.rs` | `$SHELL` validation, macOS Zsh default, Windows PowerShell/`%COMSPEC%` fallback, `sh -c` / `cmd /C`, `~` and `~\` expansion, safe trailing-separator trimming |
| Interactive terminal | `app/src/terminal.rs` | Real PTY per project; ConPTY on Windows, Unix PTY elsewhere; shell only starts inside the open workspace |
| Command execution | `runner.rs`, `devops.rs`, `agent.rs`, `extension_run.rs` | All user command lines go through the same platform shell selection; arguments are never concatenated into a shell line |
| Filesystem and dialogs | `workspace.rs` | Canonical project roots, symlink-escape refusal, Zenity/KDialog on Linux, PowerShell folder dialog on Windows, AppleScript on macOS |
| Secure storage | `app/src/keychain.rs` | OS credential store with explicit `mock`/`off` development modes; no silent claim when an OS write fails |
| Browser and URLs | `browser.rs` | `xdg-open`, `open`, `rundll32` with no intermediate shell |
| Update, install, uninstall | `update.rs`, `installer.rs`, `uninstall.rs` | Manifest/checksum-verified assets; Windows running-binary swap and delayed cleanup |
| Local language servers | `lsp.rs` | Direct spawn, with the Windows `.cmd`/`.bat` shim routed through `cmd /C` |
| Android lifecycle and storage | `android/.../MainActivity.java` | Activity lifecycle, draft persistence, SQLite history, Android Keystore AES/GCM settings |
| VS Code host | `vscode-extension/src/extension.ts` | Backend selection, webview, secret storage, editor selection/file/diagnostic context |

### Shell rules

- Unix one-shot commands use `sh -c`; Windows uses `cmd /C`.
- The interactive PTY uses an executable, not a command line. On Unix the
  adapter accepts `$SHELL` only when it resolves to an executable, then prefers
  `/bin/zsh` on macOS and `/bin/bash`, `/bin/zsh`, `/bin/sh` on Linux. On Windows
  it prefers PowerShell when present, then `%COMSPEC%`, then `cmd.exe`.
- The resolved shells are reported by `GET /api/capabilities`
  (`platform_detail`) and in the diagnostics bundle, so an unusual login shell
  is visible in a bug report.
- Android has no desktop PTY. Its only execution path is an explicitly
  configured Direct Router or Host API request.

### Filesystem rules

- A project is opened by an absolute path, canonicalized once; all later
  relative paths are resolved inside that root.
- `..`, absolute components, Windows drive prefixes and symlinks that escape the
  workspace are refused.
- Unicode names and spaces are passed as OS strings/paths, never split on
  whitespace.
- A trailing separator is removed for comparison, except when it is part of a
  root (`/`, `C:\`, a UNC share).
- Android uses the Storage Access Framework. It can attach files the user
  explicitly picks; it does not receive a general filesystem or terminal.

### Secure storage

| Platform | Facility | Notes |
|---|---|---|
| Linux | Secret Service through `keyring` | Requires a running Secret Service provider (GNOME Keyring, KWallet with the compatible service). Headless sessions may not have one. |
| Windows | Credential Manager | `windows-native` keyring backend |
| macOS | Keychain | `apple-native` keyring backend |
| Android | Android Keystore-backed AES/GCM | Settings blob in private SharedPreferences; key never leaves the Keystore |
| VS Code | `ExtensionContext.secrets` | Router/API keys for the embedded server |

`FREE_AI_STUDIO_KEYCHAIN=mock` is for hermetic tests and development;
`FREE_AI_STUDIO_KEYCHAIN=off` keeps secrets in the permission-restricted
`config.json` and says so in Settings. If an OS-store write fails, the value is
retained in that restricted file and Settings reports that the OS store was
unavailable instead of claiming the key is there. This is an explicit degraded
mode, not a secure fallback.

## Compatibility matrix

Classification is about this repository at 4.18.0, not about a future release.
"Verified here" means an executed test or run on the Linux development host.

| Area | Linux | Windows | macOS | Android | VS Code |
|---|---|---|---|---|---|
| Build | Verified (`cargo build --no-default-features` and CI gui build) | Implemented; Windows CI builds/tests | Implemented; macOS CI builds/tests | Implemented; Android CI assembles debug/release | Verified (`npm test` builds the extension) |
| Chat / streaming | Verified by Rust and end-to-end tests | Same shared core; runtime unverified here | Same shared core; runtime unverified here | Direct and Host streaming implemented; CI emulator tests, no device here | Embedded server verified by Node tests; webview UI unverified |
| Local models / Colibri | Verified by loopback fixtures | Shared core; runtime unverified here | Shared core; runtime unverified here | Only through an explicitly reachable endpoint; no localhost shortcut | Shared server; runtime unverified |
| Terminal | Verified by PTY tests | PowerShell/`cmd` selection compiled by Windows CI; runtime unverified here | Zsh-first selection compiled by macOS CI; runtime unverified here | Unsupported by design | Not exposed; editor terminal is VS Code's own |
| Filesystem | Verified workspace tests | Windows path/Unicode branches compiled by CI; runtime unverified here | Shared code plus AppleScript picker; runtime unverified here | Storage Access Framework attachments only | Workspace API verified by Node tests |
| Secure storage | Keyring tests use mock; live Secret Service not exercised here | Credential Manager code built by CI; runtime unverified | Keychain code built by CI; runtime unverified | Keystore implementation; emulator/device not run here | VS Code secret storage; host runtime unverified |
| Installer / update | Packaging fixtures and update/install tests verified | MSI packager test in Windows CI; signing unverified | Bundle packager test verified; signing/notarization unverified | Unsigned APK/AAB assembled in CI; signing deferred | VSIX packaged in CI; Marketplace publish not performed |
| Desktop UI | Local UI/frontend tests; full window interaction not automated | Shared UI; runtime unverified | Shared UI; runtime unverified | Programmatic compact UI; emulator tests, no device here | Webview shell; not visually verified here |

### Honest status

- **Linux:** production-ready for the verified core and desktop workflows on
  this host. Live Secret Service, a real GPU and every distribution's desktop
  integration are environment-dependent and not all verified.
- **Windows:** implemented and build/test verified by the Windows CI job;
  runtime behavior on Windows is unverified from this host.
- **macOS:** implemented and build/test verified by the macOS CI job; runtime,
  Keychain and notarization are unverified from this host. Universal packaging
  is configured; Intel-only hardware claims are not made.
- **Android:** implemented companion client with unit, lint, assembly and
  emulator instrumentation gates; no physical-device run or signing was
  performed here.
- **VS Code:** implemented extension with a 47-test Node suite and a repeated
  VSIX smoke/package path; the extension-host webview was not visually verified
  here.

## AI and local-model connectivity

- Remote providers and OpenAI-compatible routers use the configured base URL;
  no platform-specific endpoint is hardcoded.
- Local runtimes (Ollama, Colibri and other OpenAI-compatible servers) are
  configured by URL. Colibri remains supported through `/v1/models` and
  `/v1/chat/completions`, including streaming and the `http://127.0.0.1:8000/v1`
  preset.
- On Android, `127.0.0.1` is the phone. A desktop-local model is reachable only
  through an explicitly configured Host API or another reachable address; the
  client never silently redirects a local request to a remote provider.
- Request cancellation, timeouts and error recovery are shared; stream parsing
  is tested against loopback fixtures, not a live third-party model.

## Configuration and user data

- Desktop config/data live under `$FREE_AI_STUDIO_HOME` or the platform data
  directory: config at `~/.config/free-ai-studio/config.json` and data at
  `~/.local/share/free-ai-studio/history.sqlite3` on Linux, with the equivalent
  per-user config/data directories on Windows and macOS.
- Import/export and backup use the existing JSON/SQLite formats; credentials are
  not included in exports.
- Android stores history in SQLite and encrypted settings in private storage.
  Its backup/export path is explicit and user-triggered.
- There is no automatic cloud synchronization. Cross-device settings sync
  remains a manual export/import workflow; credentials must be entered on the
  target device.

## Build and test commands

```bash
# Desktop, headless feature set used on this host
cd app
RUSTFLAGS="" cargo build --locked --no-default-features
RUSTFLAGS="" cargo test --locked --no-default-features
cargo clippy --locked --all-targets --no-default-features -- -D warnings
cargo fmt --check

# Frontend, VS Code and process checks
bash scripts/ci/test-frontend.sh
(cd vscode-extension && npm ci && npm test)
bash scripts/ci/test-e2e.sh
bash scripts/ci/test-all.sh --quick

# Android (needs JDK 17, Gradle 8.9, Android SDK 35)
cd android
gradle testDebugUnitTest lintDebug assembleDebug assembleDebugAndroidTest assembleRelease bundleRelease
```

The release workflows add the MSI packager on Windows, the universal macOS
bundle, Linux AppImage/.deb packaging and the VSIX smoke test. Signing
credentials are not committed and were not available for this phase.

## Remaining platform boundaries

- No physical Windows, macOS or Android device was available to this Linux
  host; the CI configurations are evidence of build/test coverage, not runtime
  verification.
- Real Secret Service, Keychain and Credential Manager round-trips were not
  exercised with a live user vault.
- Signed/notarized Windows and macOS artifacts, a signed APK/AAB and Marketplace
  publication remain deferred.
- Android does not expose terminal, unrestricted project filesystem, desktop
  extensions or background agent execution. These are desktop/VS Code features,
  not missing mobile ports.
- GPU acceleration is optional and not assumed; CPU-only operation remains the
  baseline.
