# Sarthi One — unified design system

One look across desktop (web UI + IDE shell), the VS Code extension, the
Android client and the website. Every surface reads the same semantic
tokens; only the values differ per theme.

## Sources (the four-way blend)

| Reference | What it contributes |
|---|---|
| **Hermes** (Nous desktop, LENS_0 "Hermes Teal") | Deep teal-black canvas (`#041c1c` family), warm cream midground (`#ffe6cb`), emerald for success/output (`#34d399`), comfortable 1.5–1.55 line height, JetBrains Mono for code, restrained thin-border chrome |
| **Claude** (claude.ai) | Warm ivory light theme (`#f6f2ea` paper, `#fffdf8` cards), terracotta brand warmth (`#d97757`), serif display face for brand and welcome moments, soft 12–14px radii and gentle shadows |
| **DeepSeek** (chat.deepseek.com) | The primary interactive blue (`#4d6bfe`, lifted to `#6b7fff` on dark, deepened to `#3d56d9` on ivory for contrast), crisp minimal controls, clear focus rings |
| **Freebuff** (CodebuffAI) | Thread-first sidebar, agent/workspace status pills, calm composer card, quiet density — the agent-workbench posture |

The blend rule: **Hermes owns the dark canvas, Claude owns the light
canvas and the brand warmth, DeepSeek owns interaction, Freebuff owns the
workbench posture.** One accent for actions (blue), one for brand (terracotta
in the mark), status colors never borrowed from either.

## Tokens

Semantic names are unchanged from the previous system (`--bg`, `--panel`,
`--surface*`, `--line*`, `--text*`, `--accent*`, `--ok*`, `--danger*`, …)
so every component keeps working; the values are re-aimed. New:

- `--display` — serif stack (Georgia / Tiempos fallbacks) for the brand and
  welcome heading only; body stays Inter/system sans.
- `--radius` — 12px (was 10): Claude softness, Hermes restraint.

Dark (default): teal-charcoal surfaces `#061111 → #152827`, cream-white
text `#efede4`, blue accent `#6b7fff`, emerald ok `#34d399`.
Light: ivory surfaces `#f4f0e8 → #fffdf8`, warm charcoal text `#211d18`,
blue accent `#3d56d9`, terracotta brand `#c25e3e`.

The five user-selectable accents (settings → appearance) are preserved.

## The mark

The tardigrade is retired. The new mark is a **guide star over a horizon
arc** — *sarthi* means charioteer/guide: the star is the guidance, the arc
is the road. Two filled paths, no strokes, so it renders identically as an
inline `currentColor` symbol, a standalone SVG, an Android vector drawable
and a rasterized PNG/ICO.

- App icon / favicon: teal rounded square, cream star, terracotta arc.
- Inline UI symbol (`#i-tardigrade`, id kept for compatibility):
  `currentColor`, adapts to both themes.
- Website / standalone mark: terracotta monochrome (reads on ivory and on
  teal).
- Android adaptive icon: teal background layer, cream star + terracotta
  arc foreground.

## Platform mapping

| Platform | Where the tokens live |
|---|---|
| Desktop web UI + IDE shell | `app/static/styles.css` (`:root` + light block); `ide.css` inherits everything |
| VS Code extension | `media/ui` is a build-time copy of `app/static` (`build.mjs`) — same tokens, zero drift |
| Android | `MainActivity` color constants + `res/values/styles.xml` + adaptive-icon layers mirror the dark palette |
| Website | `website/src/styles/global.css` mirrors the same semantic values |

## Typography, controls and layout

Typography is centralised in `app/static/styles.css` (`:root`) and every
stylesheet consumes the role tokens. No component declares a raw pixel font
size, and no text is hidden with `font-size: 0`.

| Role token | Size token | Value | Used for |
|---|---|---|---|
| `--type-meta` | `--font-xs` | 11px | Eyebrows, badges, status pills, table captions, metadata |
| `--type-label` | `--font-sm` | 12px | Form labels, filter labels, compact controls, datetimes |
| `--type-code` / `--type-terminal` | `--font-sm` / `--font-terminal` | 12px / 12.5px | Code, tables, terminal text |
| `--type-body` / `--type-control` | `--font-base` | 13px | Body copy, buttons, navigation, inputs |
| `--type-prose` | `--font-prose` | 13.5px | Conversation prose and long-form reading |
| `--type-subheading` | `--font-md` | 15px | Card and group titles |
| `--type-section` | `--font-heading` | 17px | Section and dialog headings |
| `--type-heading` | `--font-lg` | 19px | Feature headings and large values |
| `--type-page-title` | `--font-title` | 24px | Page headings (`h1`) |
| `--font-xl` | — | 27px | Compact display headings |
| `--font-display` | `clamp()` | 30–46px | Brand and welcome display only (`--display` serif) |

Line heights are role tokens (`--leading-tight` 1.2, `--leading-snug` 1.35,
`--leading-normal` 1.5, `--leading-relaxed` 1.65) and font weights use
`--weight-regular` through `--weight-bold`. The readable floor is **11px**;
anything below that fails review.

### Controls

| Token | Value | Applies to |
|---|---|---|
| `--control-h` | 34px | Standard buttons, text inputs, selects, filter inputs |
| `--control-h-sm` | 28px | Small buttons and secondary actions |
| `--control-h-xs` | 24px | Dense tools: tree tools, tiny toggles, layout items, tab close |
| `--icon-btn` | 30px | Square icon buttons in the tab bar, modal heads and panels |
| `--control-pad-x` / `--control-pad-x-sm` | 13px / 10px | Horizontal button padding |

Buttons use `.btn` with `min-height: var(--control-h)`, `max-width: 100%`,
`white-space: normal` and `overflow-wrap: anywhere`, so a long label wraps
instead of pushing its row off-screen. Icon-only buttons keep an accessible
name (`.send-btn span` is screen-reader-only, never a 0px font).

### Wrapping and containers

1. Never clip a whole document: no `overflow-x: hidden/clip` on `html` or
   `body`. Use `box-sizing: border-box` everywhere, including pseudo-elements.
2. Panel headers, toolbars, composer rows, modal footers and form actions wrap
   with `flex-wrap: wrap` and `min-width: 0` on flex/grid children.
3. Prose, card text, titles and metadata wrap with `overflow-wrap: anywhere`
   or `break-word`; only intentional single-line items (tabs, file-tree
   names, thread titles, breadcrumbs, status items, commit subjects) truncate,
   and each carries a `title` attribute with the full value.
4. The composer tool row stays on one line; `layoutComposerTools()` moves the
   last tools into the More menu when the dock runs out of width instead of
   letting them wrap into a tall stack or clip. Model and More menus align
   right and clamp to the viewport (`min(320px, calc(100vw - 24px))`).
5. Grids use `repeat(auto-fit, minmax(min(100%, Npx), 1fr))`: stat cards
   (`104px`), home totals (`128px`), artifacts (`220px`), integrations
   (`260px`), JARVIS tiles (`190px`). Settings is
   `minmax(160px, 210px) minmax(0, 1fr)`.
6. Tables and code scroll inside their own wrapper (`.table-wrap`,
   `.table-scroll`, `.code-block`) with a thin scrollbar; the terminal and
   editor keep their own scroll areas.

### Breakpoints

| Width | Behaviour |
|---|---|
| `≤1180px` | Usage charts stay two columns; settings navigation tightens |
| `≤1100px` | The assistant dock becomes a fixed overlay; navigation re-claims the screen (`ide.css`) |
| `≤980px` | Sidebar becomes a drawer driven by `nav-open`; right/bottom panels hide in page views; status bar hides indent and language, items ellipsize; composer hint hides |
| `≤760px` | Usage charts stack to one column; editor status wraps |
| `≤700px` | Palette/dock header spacing tightens |
| `≤620px` | Panel toggles hide, tab-bar spacing tightens, model chip narrows to 88px, page padding drops to 16px |
| `≤520px` | Integrations and terminal preference rows stack |
| `≤480px` | The assistant overlay leaves the 48px activity rail uncovered |

Target desktops are 1280×720, 1366×768, 1600×900 and 1920×1080, plus
maximized/restored and narrow widths down to 640px. Themes keep the same
hierarchy: dark is the default, `[data-theme="light"]` re-values only the
semantic colour tokens.

## Rules

1. No component carries a literal color — tokens only (existing rule).
2. Status colors (ok/warn/danger/info) are never re-aimed by accents.
3. The serif display face is for brand/welcome moments only, never body.
4. Both themes must pass contrast for text on every surface they name.
5. Typography and control sizes read tokens (`--type-*`, `--control-*`); no
   component adds a raw pixel font size or shrinks text to fit.
6. Overflow is fixed at the container (wrap, shrink, or a titled ellipsis),
   never masked with global `overflow: hidden`.
