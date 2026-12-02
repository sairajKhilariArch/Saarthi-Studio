"use strict";

/* Phase 22 UX infrastructure.
 *
 * These tests keep the command registry, shortcut registry, localization
 * fallback and onboarding status model honest. They do not claim a visual or
 * screen-reader review; those remain separate manual checks.
 */

const test = require("node:test");
const assert = require("node:assert/strict");
const { loadApp, evaluate } = require("./harness");

const ui = loadApp();
const call = (expression) => evaluate(ui, expression);

test("shortcut registry has unique combinations and real labels", () => {
  assert.equal(call("shortcutConflict(SHORTCUTS)"), null);
  assert.equal(call("SHORTCUTS.length >= 10"), true);
  assert.equal(call("SHORTCUTS.every((item) => typeof item.run === 'function')"), true);
  assert.equal(call("shortcutLabel({ mod: true, key: 'k' })"), "Ctrl+k");
  assert.equal(call("shortcutConflict([{ id: 'a', mod: true, key: 'k' }, { id: 'b', mod: true, key: 'k' }]).second"), "b");
});

test("every command has a translation and a callable action", () => {
  assert.equal(call("COMMANDS.length"), 22);
  assert.equal(call("COMMANDS.every((item) => typeof item.run === 'function')"), true);
  assert.equal(call("COMMANDS.every((item) => t(item.titleKey) !== item.titleKey)"), true);
  assert.equal(call("COMMANDS.every((item) => t(item.section) !== item.section)"), true);
});

test("palette search matches real commands and handles no results", () => {
  assert.equal(call("matchingCommands('terminal').some((item) => item.id === 'panel.terminal')"), true);
  assert.equal(call("matchingCommands('theme').some((item) => item.id === 'theme.toggle')"), true);
  assert.equal(call("matchingCommands('zzzz-no-command').length"), 0);
});

test("settings search is case-insensitive and empty queries keep every section", () => {
  assert.equal(call("settingsSectionMatches('AI Providers and keys', 'provider')"), true);
  assert.equal(call("settingsSectionMatches('Privacy and about', 'THEME')"), false);
  assert.equal(call("settingsSectionMatches('Anything', '   ')"), true);
});

test("localization falls back instead of rendering blanks and formats locale values", () => {
  assert.equal(call("t('missing.translation.key')"), "missing.translation.key");
  assert.equal(call("t('command.newThread')"), "New thread");
  assert.equal(call("formatLocaleNumber(1234.5)"), "1,234.5");
  assert.equal(call("formatLocaleDate('not-a-date')"), "—");
});

test("onboarding reports only what the configuration and workspace actually say", () => {
  assert.equal(
    call("onboardingCheck({ base_url: 'http://127.0.0.1:11434/v1', model: 'auto' }, { runtime: { installed: false } }, { path: '/tmp/demo' }).project.text"),
    "demo"
  );
  assert.equal(
    call("onboardingCheck({ base_url: '', model: 'auto' }, { runtime: {} }, null).provider.text"),
    "not configured"
  );
  assert.equal(
    call("onboardingCheck({ base_url: 'x', model: 'auto' }, { runtime: {} }, null).model.text"),
    "using auto"
  );
});

test("palette renders grouped options and an explicit empty state", () => {
  assert.equal(call("renderCommandPalette('terminal'); $('commandPaletteList').children.length > 0"), true);
  assert.equal(call("$('commandPaletteEmpty').classList.contains('hidden')"), true);
  assert.equal(call("renderCommandPalette('zzzz-no-command'); $('commandPaletteEmpty').classList.contains('hidden')"), false);
});

test("shortcut help lists every registered shortcut", () => {
  assert.equal(call("openShortcutHelp(); $('shortcutRows').children.length"), call("SHORTCUTS.length"));
});

test("the desktop document has unique ids and the required accessible landmarks", () => {
  const fs = require("node:fs");
  const path = require("node:path");
  const html = fs.readFileSync(path.join(__dirname, "..", "index.html"), "utf8");
  const ids = Array.from(html.matchAll(/\sid="([^"]+)"/g), (match) => match[1]);
  const duplicates = ids.filter((id, index) => ids.indexOf(id) !== index);
  assert.deepEqual(duplicates, []);
  for (const id of ["skipToWorkspace", "paletteBtn", "commandPaletteModal", "commandPaletteInput", "settingsSearch", "onboardingModal", "shortcutModal"]) {
    assert.equal(ids.includes(id), true, `${id} is missing`);
  }
  assert.match(html, /<div id="commandPaletteModal"[^>]*role="dialog"[^>]*aria-modal="true"/);
  assert.match(html, /<div id="onboardingModal"[^>]*role="dialog"[^>]*aria-modal="true"/);
  assert.match(html, /<button id="paletteBtn"[^>]*aria-label="Open command palette"/);
});

test("the design system defines the tokens used by the new components", () => {
  const fs = require("node:fs");
  const path = require("node:path");
  const css = fs.readFileSync(path.join(__dirname, "..", "styles.css"), "utf8");
  for (const token of ["--shadow-sm", "--space-2", "--radius-md", "--font-base", "--motion-fast"]) {
    assert.match(css, new RegExp(`${token}:`), `${token} is not defined`);
  }
  assert.match(css, /@media \(prefers-reduced-motion: reduce\)/);
  assert.match(css, /\.skip-link/);
  assert.match(css, /\.sr-only/);
});

test("every documented accent keeps readable contrast in both themes", () => {
  const fs = require("node:fs");
  const path = require("node:path");
  const css = fs.readFileSync(path.join(__dirname, "..", "styles.css"), "utf8");
  const declarations = (block) => {
    const values = {};
    for (const match of block.matchAll(/--([a-z0-9-]+)\s*:\s*(#[0-9a-fA-F]{6})/g)) values[match[1]] = match[2];
    return values;
  };
  const blockFor = (selector) => {
    const start = css.indexOf(selector);
    assert.notEqual(start, -1, `${selector} is missing`);
    return css.slice(start, css.indexOf("}", start));
  };
  const luminance = (hex) => {
    const channels = [1, 3, 5].map((index) => parseInt(hex.slice(index, index + 2), 16) / 255)
      .map((value) => (value <= 0.03928 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4));
    return channels[0] * 0.2126 + channels[1] * 0.7152 + channels[2] * 0.0722;
  };
  const contrast = (a, b) => {
    const first = luminance(a);
    const second = luminance(b);
    return (Math.max(first, second) + 0.05) / (Math.min(first, second) + 0.05);
  };
  const dark = declarations(blockFor(":root {"));
  const light = { ...dark, ...declarations(blockFor(':root[data-theme="light"]')) };
  const accentMap = (selector) => Object.fromEntries(
    Array.from(css.matchAll(new RegExp(`${selector}\\[data-accent="([^"]+)"\\]\\s*\\{([^}]*)\\}`, "g")),
      (match) => [match[1], declarations(match[2])])
  );
  const accentsByTheme = {
    dark: accentMap(":root"),
    light: accentMap(':root\\[data-theme="light"\\]'),
  };
  for (const [theme, base] of Object.entries({ dark, light })) {
    const accents = accentsByTheme[theme];
    assert.ok(contrast(base.text, base.bg) >= 4.5, `${theme} body text contrast`);
    assert.ok(contrast(base.dim, base.bg) >= 4.5, `${theme} secondary text contrast`);
    assert.ok(contrast(base.mute, base.bg) >= 4.5, `${theme} muted text contrast`);
    for (const [name, values] of Object.entries(accents)) {
      const accent = values.accent || base.accent;
      const ink = values["accent-ink"] || base["accent-ink"];
      assert.ok(contrast(accent, base.bg) >= 4.5, `${theme}/${name} accent on canvas`);
      assert.ok(contrast(ink, accent) >= 4.5, `${theme}/${name} accent label`);
    }
  }
});
