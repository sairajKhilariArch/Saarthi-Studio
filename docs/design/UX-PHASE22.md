# UX, accessibility and interaction engineering (Phase 22)

This document records the Phase 22 audit, the changes made to the existing
desktop interface, and what remains unverified. It is not an accessibility
certification.

## Audit scope

Reviewed:

- `app/static/index.html` (2,515 lines), `app.js` (15,164 lines) and
  `styles.css` (1,848 lines): the desktop UI, IDE shell, dialogs, settings,
  chat, panels, dashboards and onboarding surface.
- Android's native `MainActivity.java`: a single custom-view client with its own
  spacing, colour constants and content descriptions.
- `vscode-extension/media/ui/`: a forked copy of an older desktop UI with its own
  `index.html`, `app.js` and `styles.css`.

The desktop already had a strong foundation: semantic colour tokens, dark and
light themes, five accent choices, resizable/collapsible panels persisted through
the layout menu, a settings section navigator, dialog focus traps, polite live
regions, existing reduced-motion rules and real provider/agent status reporting.
Those working components were preserved rather than redesigned.

## Prioritised findings

### P1 — fixed in this phase

1. **Duplicate `settingsMessage` id.** Two settings sections owned the same id, so
   feedback for the Privacy section could be written into a hidden panel. The
   Privacy section now has its own notice, and `settingsNotice()` writes to the
   visible settings section.
2. **No command palette or central shortcut registry.** Shortcuts were scattered
   across several document listeners, with save handled separately. There was no
   discoverable command surface.
3. **No settings search.** Eleven settings sections plus three appended links made
   a preference hard to find.
4. **No first-run setup path.** A new user saw a welcome composer but no ordered
   explanation of project, provider, model and verification, and no way to return
   to it later.
5. **Missing `--shadow-sm`.** Hover states referenced an undefined token.
6. **No explicit skip link or static accessibility contract test.**

### P2 — fixed in this phase

1. The default accent swatch was labelled “Classic orange” with an orange colour,
   while selecting it applied the blue default. It now matches the actual token.
2. The theme button's accessible name did not say which theme it would switch to.
   It now announces “Switch to light/dark theme”; the button performs an action rather than representing an on/off state, so it has no misleading `aria-pressed`.
3. No localization layer existed; new UI strings were hardcoded beside behaviour.
4. Settings navigation appended by `ide.js` was not included in a settings search;
   the filter now covers every button in the nav.

### P3 — documented, not changed

1. The VS Code webview is a forked UI copy, not a shared renderer. It did not
   receive Phase 22 components and is not covered by the new frontend tests.
2. Android has no shared design-token source with desktop and no command palette
   or onboarding flow. Its content descriptions and native touch layout were
   inspected but not modified.
3. There is no axe-core or screen-reader automation in the repository. The checks
   below are static/markup, contrast and keyboard-oriented.
4. No visual-regression screenshot suite exists.

## Design system

The desktop remains on the existing Sarthi Studio identity: Hermes teal canvas,
ivory light theme, terracotta brand mark and one interaction accent. The SS logo
and product naming are unchanged.

Phase 22 added:

- Spacing tokens `--space-1` … `--space-7`.
- Type tokens `--font-xs` … `--font-xl`.
- Radius tokens `--radius-sm`, `--radius-md`, `--radius`, `--radius-pill`.
- Motion tokens `--motion-fast`, `--motion-base`, `--ease-standard`.
- The missing `--shadow-sm` elevation token in both themes.

New components use those tokens only: skip link, settings search, command palette,
command items, shortcut table and onboarding steps. Buttons, inputs, dialogs,
cards, tabs, tooltips/menus and notifications continue to use the existing
`.btn`, `.field`, `.modal`, `.card`, `.tabs`, `.menu` and `.notice` classes.

## Navigation and commands

The command palette is opened with the palette button in the tab bar or
`Ctrl/Cmd+K`. It searches a registry of 22 actions, groups them by area, remembers
the six most recent commands, supports arrow-key selection, Enter, Escape and a
visible no-results explanation.

Every command calls an existing function. It does not simulate success:

- New thread, focus composer and conversation search.
- Open a project folder.
- Go to Chat, Editor, Local AI, Performance, Agent runs and Skills.
- Toggle left, assistant and terminal panels.
- Open provider/appearance settings and focus settings search.
- Switch theme and choose the chat model.
- Save the active editor file, stop the current response when one is running.
- Open keyboard-shortcut help and the setup guide.

The existing sidebar, activity rail, project switcher, tabs and layout menu were
kept. No second navigation hierarchy was introduced.

## Workspace, chat and coding surfaces

Panel resizing, collapsing, saved layout preferences and the bottom panel were not
rebuilt. The new shortcuts expose the same panel functions. The editor remains the
existing workbench; no second editor was added. Chat message copy/regenerate/stop,
code highlighting, provider/model selection, context usage and agent approval
states were audited and left intact.

## Responsive verification

Live checks on the real headless app at 390×844, 1024×768 and 1440×900 found:

- `document.documentElement.scrollWidth === innerWidth` at all three sizes.
- The command dialog fit inside 390 px with 12 px right margin and no overflow.
- The existing narrow-screen drawer/dock rules remained active.

No screenshot comparison was made. Android and VS Code layouts were not run.

## Accessibility

Implemented or verified:

- A “Skip to workspace” link appears on keyboard focus and moves focus to the chat
  workspace.
- Global `:focus-visible` ring remains, and new controls inherit it.
- Command palette uses `role=dialog`, `aria-modal`, a labelled heading,
  `role=combobox` with `aria-controls`, `aria-autocomplete`, an active-descendant,
  and `role=option` results.
- Onboarding and shortcut dialogs are labelled modal dialogs; the onboarding focus
  moves to its first action, and Escape closes each new dialog.
- Shortcut keys are exposed through `aria-keyshortcuts` and documented in a table.
- Theme control announces its destination instead of exposing a misleading toggle state.
- Status feedback uses the existing polite `role=status` toast and notice.
- `prefers-reduced-motion` rules remain, and Phase 22 adds no decorative animation.
- The frontend test suite now rejects duplicate ids and checks required landmarks.

Contrast was measured from the computed tokens for every accent in both themes;
all tested normal-text pairs were at least 4.5:1. The lowest measured pair was the
light-theme green accent on canvas at **4.71:1**. Body text is 14.74:1 in light and
16.34:1 in dark against the canvas.

Not verified: screen-reader traversal on NVDA/JAWS/VoiceOver/TalkBack, keyboard-only
testing on Windows/macOS, zoom/reflow beyond the three viewport sizes above, or a
full WCAG 2.2 AA audit. The implementation should be described as improved and
tested where stated, not certified.

## Keyboard shortcuts

| Action | Shortcut |
| --- | --- |
| Command palette | Ctrl/⌘+K |
| Keyboard shortcuts | Ctrl/⌘+/ |
| New thread | Ctrl/⌘+Shift+N |
| Save active file | Ctrl/⌘+S (editor only) |
| Settings | Ctrl/⌘+, |
| Toggle terminal | Ctrl/⌘+` |
| Toggle left panel | Ctrl/⌘+Shift+B |
| Toggle assistant panel | Ctrl/⌘+Shift+A |
| Go to Chat | Ctrl/⌘+1 |
| Go to Editor | Ctrl/⌘+2 |
| Choose model | Ctrl/⌘+Shift+M |

The registry normalises Ctrl and ⌘ per platform, rejects duplicate combinations
with a reported conflict, and ignores panel shortcuts while an input is focused.
Save is consumed only in the editor, so it does not block the browser elsewhere.

## Onboarding

The setup guide is optional, shown once after first paint, skippable, closable and
reopenable from the command palette. It reports:

- Project: the actual open workspace basename or “not open”.
- Provider: “configured” only when `/api/config` has a base URL.
- Local runtime: installed or not installed from `/api/local/status`.
- Model: the configured model, or “using auto”.
- Verification: “not tested” until the user presses “Test connection”, then the
  real `/api/test` result and exact error/message.

On an unreachable test endpoint, the dialog displayed
`error sending request for url (http://127.0.0.1:9/v1/models)` and “failed”.
It never marks setup complete on its own and never asks for a cloud account.

## Localization infrastructure

`TRANSLATIONS` in `app/static/app.js` is the single resource table for new UI text.
`t(key, values)` resolves the active locale, falls back to English, then to the key
so a missing string is visible. `formatLocaleNumber()` and `formatLocaleDate()` use
`Intl` with the active locale. The locale is stored under `freeai-locale`, defaults
to English and sets the document `lang`.

New palette, command, section and onboarding-status strings use keys. The existing
legacy interface has not been fully migrated, and only English is complete; this
is infrastructure, not a claim that the whole product is translated.

## Testing performed

- **162 frontend tests pass**: 151 existing + 11 Phase 22 checks for registry
  uniqueness, command/translation coverage, palette filtering, settings search,
  locale fallback, onboarding status truth, grouped rendering, shortcut help,
  unique ids/landmarks, design tokens and all accent contrast pairs.
- Live headless app at `127.0.0.1:18999`: no JavaScript exceptions; palette search
  returned one real “Toggle terminal panel” command; settings search for “theme”
  left only “Editor & appearance”; theme switch changed computed canvas tokens and
  labels. The only console error was the deliberately unreachable `/api/test`
  returning 502, which the onboarding UI displayed as a real failure.
- 50 real palette renders measured **0.1 ms median / 0.3 ms p95** in Chromium.
- Rust/CLI/frontend/e2e/security gates were rerun after the UI change.

## Known limitations and remaining work

- VS Code and Android did not receive these components; the VS Code UI remains a
  duplicate copy.
- No screen-reader, axe-core, zoom or platform-build accessibility run.
- No visual-regression snapshots.
- Existing legacy strings remain English-only.
- User-customisable shortcuts are not implemented; the registry detects conflicts
  but the key map is fixed.
- The command palette is keyboard/click driven; there is no fuzzy ranking beyond
  substring matching and recency.
- Onboarding status is a point-in-time read, not a live connection monitor.
