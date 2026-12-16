# Sarthi Studio

Rust + SQLite + static frontend desktop AI studio (Linux/Windows/macOS), with an
Android client, a VS Code extension, and a headless server mode. This file is the
agent-facing map of the repo; see `README.md` and `docs/PLATFORM-ARCHITECTURE.md` for
the human-facing docs.

## Agent skills

### Issue tracker

Issues live as local markdown under `.scratch/<feature-slug>/`. See `docs/agents/issue-tracker.md`.

### Triage labels

The five default triage-role labels are used as-is. See `docs/agents/triage-labels.md`.

### Domain docs

Domain concepts and architecture decisions live in `docs/ARCHITECTURE.md`, `docs/adr/` and `docs/agents/domain.md`.

## Layout

- `app/` — the Rust server + desktop binary (`src/main.rs` routes, grouped
  modules under `src/agent/`, `src/ai/`, `src/routing/`, `src/workbench/`,
  `src/server/` and `src/features/`; `src/routing/router.rs` provider lifecycle,
  `src/workbench/workspace.rs` files/projects, `static/` the entire UI:
  `index.html`, `app.js`, `styles.css`).
- `vscode-extension/` — TypeScript extension; standalone Node server lives in
  `src/lib.ts` and only implements a subset of the app's routes.
- `android/` — Java/Gradle companion app that talks to the desktop's
  authenticated HTTPS Host API (bearer host token; SSH is only an optional way
  to reach the host, not the transport the app uses).
- `website/` — official static site (Astro), isolated from the app and deployed
  to GitHub Pages. See `website/README.md` and `website/PLAN.md`.
- `.github/workflows/` — checks: `desktop-ci.yml`, `rust-host-api-ci.yml`,
  `android-ci.yml`. Release: `desktop-release.yml` builds every published
  artifact from one tagged run (Linux deb/AppImage/tarball, Windows zip/MSI,
  macOS tarball/`.app`, the VSIX and the APK/AAB, plus `SHA256SUMS.txt`),
  `release-audit.yml` rechecks published releases daily, and
  `website-deploy.yml` publishes `website/`.

## Conventions

- Config in `~/.config/free-ai-studio/config.json`; data in
  `~/.local/share/free-ai-studio/history.sqlite3` (SQLite). `FREE_AI_STUDIO_HOME`
  overrides both. Never move these paths.
- User-facing brand string is **Sarthi Studio**; internal identifiers
  (`free-ai-studio` crate/binary/config paths) must stay.
- Frontend has no build step or package manager: hand-written ES modules served
  from `app/static/`. Style through CSS custom-property tokens in `styles.css`.
- Commit subjects put the version number first, then a short description:
  `1.26.10: fix the release gate`. Bump the version in every commit.
- Website-only work uses its own version line: `website 0.1.0: ...` and bumps
  `website/package.json`; the desktop version is only bumped for app changes.
- Commit messages carry no AI attribution: no `Co-Authored-By`, no
  "Generated with" trailer, no bot co-author line.
