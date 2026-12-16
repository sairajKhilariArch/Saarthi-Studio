# Website changelog

## 0.6.4

### Fixed

- Fixed the documentation page layout: the sidebar and article now sit side by
  side on desktop instead of stacking.

## 0.6.3

### Fixed

- Rebuilt the Docs hub with the editorial group-and-row layout so every group
  and document row has a clear grid, spacing, and hover state.
- Fixed missing spaces around inline links in the Docs hub footer note.

## 0.6.2

### Changed

- Moved the Latest build section, download buttons, and attached file list
  from the home page to the Downloads page. The home page now points to the
  Downloads tab for release files.

## 0.6.1

### Changed

- Moved the capability ledger from the home page to the separate `/features/`
  page. The Features navigation tab and footer link now open that page, which
  also lists the eight feature detail pages.

## 0.6.0

### Changed

- Rebuilt the home page with an editorial workbench layout: serif display
  headings, system body text, monospace labels, sharp rules, one orange accent,
  and no glass cards, purple gradients, fake metrics, testimonials, or repeated
  icon-card rows.
- Added Anime.js for the hero entrance, scroll reveals, capability ledger, and
  run-loop line. Added Three.js for a lightweight local run-loop scene behind
  the real shell screenshot. Both respect `prefers-reduced-motion` and keep
  content visible without JavaScript.
- Replaced the home platform cards with a manifest-driven platform table and a
  linked release file list. Fixed Linux download pages so missing formats such
  as AppImage are not shown as blank rows or dead install steps.
- Refreshed shared header, buttons, cards, page heroes, and footer styles for
  the new visual language.

## 0.5.2

### Fixed

- Start commands and data paths name the binaries and files that actually ship:
  `free-ai-studio --browser` instead of `SAARTHI-STUDIO --browser`, and
  `~/.config/free-ai-studio/config.json` plus
  `~/.local/share/free-ai-studio/history.sqlite3` instead of uppercase paths
  and `studio.db`. The old documentation told people to run a command that
  does not exist and look in files the app never writes.

## 0.5.1

### Fixed

- Download data is pinned to the real **v3.83.0** release and names the assets
  that release actually published: `free-ai-studio_3.83.0-1_amd64.deb`,
  `sarthi-studio_3.83.0_x86_64.AppImage`, `…linux-x86_64.tar.gz`,
  `free-ai-studio-android.apk`, `…android.aab`, `free-ai-studio-vscode.vsix`
  and `SHA256SUMS.txt`. The old snapshot linked uppercase `SAARTHI-STUDIO_*`
  names, so every binary download returned 404.
- v3.83.0 has no Windows or macOS builds. Those entries are empty and their
  pages explain that the platform is not attached to this release instead of
  linking a missing file; the banner count and release summary are computed
  rather than hardcoded.
- Install commands use the binary inside the packages
  (`/usr/bin/free-ai-studio` in the deb, `free-ai-studio` in the tarball)
  through a single `EXECUTABLE_NAME` constant. Docs pages (FAQ, installation,
  configuration, getting started, troubleshooting, privacy, developer guide)
  use it too, and the VS Code install line names the real VSIX file.
- `website/README.md` documents the hand-checked release snapshot rule.

Verified: `npm run check` 0 errors, `npm run build` 37 pages,
`npm run check:build` resolves every local reference, and every generated
`releases/download` URL answers 200.
