"use strict";

/* Typography, control sizing, wrapping and responsive layout contracts for
 * the desktop UI. The harness has no layout engine, so these checks guard the
 * shipped stylesheets and scripts directly: every text role reads a token no
 * smaller than 11px, controls keep real click targets, containers wrap or
 * ellipsize with a title instead of clipping, and the breakpoints stay in
 * place. Visual checks remain a separate manual step. */

const { test } = require("node:test");
const assert = require("node:assert");
const fs = require("node:fs");
const path = require("node:path");

const read = (name) => fs.readFileSync(path.join(__dirname, "..", name), "utf8");
const readDoc = (name) => fs.readFileSync(path.join(__dirname, "..", "..", "..", "docs", name), "utf8");
const base = read("styles.css");
const ide = read("ide.css");
const unified = read("unified.css");
const app = read("app.js");
const ideJs = read("ide.js");
const unifiedJs = read("unified.js");
const allCss = { "styles.css": base, "ide.css": ide, "unified.css": unified };

function rootBlock(css) {
  const start = css.indexOf(":root {");
  assert.ok(start >= 0, "styles.css defines :root tokens");
  let depth = 1;
  let i = start + ":root {".length;
  while (i < css.length && depth > 0) {
    if (css[i] === "{") depth += 1;
    else if (css[i] === "}") depth -= 1;
    i += 1;
  }
  return css.slice(start, i);
}

function ruleBody(css, selector) {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const match = css.match(new RegExp(`(?:^|\\n)\\s*${escaped}\\s*(?:,[^{]*)?\\{([^{}]*)\\}`));
  return match ? match[1] : "";
}

test("the typography scale is tokenised with a readable floor of 11px", () => {
  const root = rootBlock(base);
  for (const [name, min] of [["--font-xs", 11], ["--font-sm", 12], ["--font-base", 13], ["--font-prose", 13.5], ["--font-md", 15], ["--font-heading", 17], ["--font-lg", 19], ["--font-title", 24], ["--font-terminal", 11]]) {
    const match = root.match(new RegExp(`${name}:\\s*([\\d.]+)px`));
    assert.ok(match, `${name} is defined in px`);
    assert.ok(Number(match[1]) >= min, `${name} stays at or above ${min}px`);
  }
  assert.match(root, /--font-display:\s*clamp\(/);
  for (const role of ["--type-meta", "--type-label", "--type-control", "--type-body", "--type-prose", "--type-subheading", "--type-section", "--type-heading", "--type-page-title", "--type-code", "--type-terminal"]) {
    assert.match(root, new RegExp(`${role}:\\s*var\\(--font-`), `${role} aliases the font scale`);
  }
  assert.match(root, /--leading-tight:\s*1\.2/);
  assert.match(root, /--leading-relaxed:\s*1\.65/);
  assert.match(root, /--weight-semibold:\s*600/);
});

test("no stylesheet declares a raw pixel font size or a hidden zero-size label", () => {
  for (const [name, css] of Object.entries(allCss)) {
    const declarations = [...css.matchAll(/font-size:\s*([^;{}]+);/g)].map((m) => m[1].trim());
    assert.ok(declarations.length > 0, `${name} has font-size rules`);
    const raw = declarations.filter((value) => !value.startsWith("var(--"));
    assert.deepEqual(raw, [], `${name} uses typography tokens only`);
    assert.ok(!declarations.some((value) => /^0(px)?$/.test(value)), `${name} never hides text with font-size: 0`);
  }
  assert.ok(!/style="[^"]*font-size/i.test(read("index.html")), "index.html carries no inline font sizes");
});

test("the base layout never suppresses horizontal overflow globally and keeps border-box sizing", () => {
  assert.ok(!/html\s*,\s*body\s*\{[^}]*overflow-x:\s*(?:clip|hidden)/.test(base), "html/body do not clip horizontal overflow");
  assert.ok(!/body\s*\{[^}]*overflow-x:\s*(?:clip|hidden)/.test(base), "body does not clip horizontal overflow");
  assert.match(base, /\*\s*,\s*\*::before,\s*\*::after\s*\{[^}]*box-sizing:\s*border-box/);
  const headings = base.match(/h1,\s*h2,\s*h3,\s*h4(?:,\s*p)?[^{]*\{([^}]*)\}/);
  assert.ok(headings && /overflow-wrap:\s*(?:anywhere|break-word)/.test(headings[1]), "headings wrap long words");
  assert.match(ruleBody(base, ".page-head p"), /overflow-wrap:\s*anywhere/);
  assert.match(ruleBody(base, ".wrap-anywhere"), /overflow-wrap:\s*anywhere/);
});

test("shared controls have consistent, accessible target sizes", () => {
  const root = rootBlock(base);
  assert.match(root, /--control-h:\s*34px/);
  assert.match(root, /--control-h-sm:\s*28px/);
  assert.match(root, /--control-h-xs:\s*24px/);
  assert.match(root, /--icon-btn:\s*30px/);
  const btn = ruleBody(base, ".btn");
  assert.match(btn, /min-height:\s*var\(--control-h\)/);
  assert.match(btn, /max-width:\s*100%/);
  assert.match(btn, /white-space:\s*normal/);
  assert.match(btn, /overflow-wrap:\s*anywhere/);
  assert.match(ruleBody(base, ".icon-btn"), /width:\s*var\(--icon-btn\)/);
  assert.match(ruleBody(base, ".icon-btn"), /height:\s*var\(--icon-btn\)/);
  assert.match(ruleBody(base, ".tiny-toggle"), /min-height:\s*var\(--control-h-xs\)/);
  assert.match(ruleBody(base, ".tree-tool"), /min-height:\s*var\(--control-h-xs\)/);
  assert.match(ruleBody(base, ".tree-tools"), /flex-wrap:\s*wrap/);
  const send = ruleBody(base, ".send-btn span");
  assert.match(send, /position:\s*absolute/);
  assert.match(send, /clip:\s*rect\(0,\s*0,\s*0,\s*0\)/);
});

test("composer, menus and forms wrap or condense instead of clipping", () => {
  assert.match(ruleBody(base, ".composer-bar"), /flex-wrap:\s*wrap/);
  assert.match(ruleBody(base, ".composer-left, .composer-right"), /flex-wrap:\s*wrap/);
  assert.match(ruleBody(base, ".composer-tools"), /flex-wrap:\s*nowrap/);
  assert.match(base, /\.composer-tools > \* \{[^}]*flex:\s*none/);
  assert.match(app, /function layoutComposerTools\(\)/);
  assert.match(app, /composerToolsItems\.forEach\(\(item\) => tools\.appendChild\(item\)\)/);
  assert.match(app, /menu\.insertBefore\(item, menu\.firstChild\)/);
  assert.match(ide, /\.ai-dock \.composer-left\s*\{[^}]*flex:\s*1 1 100%/);
  assert.match(ide, /\.ai-dock \.composer-right\s*\{[^}]*flex:\s*1 1 100%/);
  assert.ok(!/\.composer-tools\s*\{[^}]*overflow:\s*hidden/.test(base), "composer tools are never clipped");
  const modelWrap = ruleBody(base, ".model-picker-wrap");
  assert.match(modelWrap, /position:\s*relative/);
  const modelMenu = ruleBody(base, ".model-menu");
  assert.match(modelMenu, /right:\s*0/);
  assert.match(modelMenu, /max-width:\s*min\([^)]*100vw/);
  assert.match(ruleBody(base, ".usage-filter input"), /min-height:\s*var\(--control-h\)/);
  assert.match(ruleBody(base, ".usage-filter input"), /background:\s*var\(--bg-soft\)/);
  assert.match(ruleBody(base, ".modal-quick"), /flex-wrap:\s*wrap/);
  assert.match(ruleBody(base, ".modal-foot"), /flex-wrap:\s*wrap/);
  assert.match(ruleBody(base, ".field input, .field textarea, .field select"), /min-width:\s*0/);
  assert.match(ruleBody(base, ".field textarea"), /min-height:\s*84px/);
});

test("cards, stats, right-panel rows and integration cards can shrink and wrap", () => {
  const card = ruleBody(base, ".card");
  assert.match(card, /min-width:\s*0/);
  assert.match(card, /overflow-wrap:\s*break-word/);
  assert.match(ruleBody(base, ".panel-head"), /flex-wrap:\s*wrap/);
  assert.match(base, /\.stats-grid \{[^}]*repeat\(auto-fit,\s*minmax\(min\(100%,\s*104px\),\s*1fr\)\)/);
  assert.match(unified, /\.home-stats \{[^}]*repeat\(auto-fit,\s*minmax\(min\(100%,\s*128px\),\s*1fr\)\)/);
  assert.match(unified, /\.right-context-row strong \{[^}]*overflow-wrap:\s*anywhere[^}]*white-space:\s*normal/);
  assert.match(unified, /\.integration-card-head \{[^}]*flex-wrap:\s*wrap/);
  assert.match(unified, /\.integration-grid \{[^}]*minmax\(min\(100%,\s*260px\),\s*1fr\)/);
  assert.match(unified, /#artifactsList \{[^}]*minmax\(min\(100%,\s*220px\),\s*1fr\)/);
  assert.match(unified, /\.jarvis-connection-grid,\s*\.jarvis-connection-details-body \{[^}]*minmax\(min\(100%,\s*190px\),\s*1fr\)/);
  assert.match(unified, /#settingsView \.page \{[^}]*minmax\(160px,\s*210px\)\s+minmax\(0,\s*1fr\)/);
});

test("responsive breakpoints keep the narrow layouts reachable", () => {
  assert.match(base, /@media \(max-width: 980px\)/);
  assert.match(base, /@media \(max-width: 760px\)/);
  assert.match(base, /@media \(max-width: 620px\)/);
  assert.match(ide, /@media \(max-width: 1100px\)/);
  assert.match(ide, /@media \(max-width: 980px\)/);
  assert.match(ide, /@media \(max-width: 480px\)/);
  assert.match(ide, /#statusIndent, #statusLang \{ display: none; \}/);
  assert.match(unified, /@media \(max-width: 1180px\)/);
  assert.match(unified, /@media \(max-width: 520px\)/);
  assert.match(ide, /\.crumb\.current \{[^}]*text-overflow:\s*ellipsis/);
  assert.match(ide, /\.status-item \{[^}]*min-width:\s*0[^}]*text-overflow:\s*ellipsis/);
  assert.ok(base.indexOf("@media (max-width: 980px)") < base.indexOf("@media (max-width: 760px)"));
});

test("truncated labels carry full-value titles", () => {
  assert.match(app, /\$\("wsPath"\)\.title =/);
  assert.match(app, /note\.title = attachment/);
  assert.match(app, /\$\("connPill"\)\.title =/);
  assert.match(app, /terminalFolder.*title =|title = terminalFolder|const terminalFolder =[\s\S]{0,400}\.title =/);
  assert.match(unifiedJs, /\$\("chatThreadTitle"\)\.title = title/);
  assert.match(unifiedJs, /\$\("chatProjectLabel"\)\.title = label/);
  assert.match(unifiedJs, /\$\("chatThreadModel"\)\.title = model/);
  assert.match(unifiedJs, /row\.title = `\$\{conversation\.title\} —/);
  assert.match(ideJs, /row\.title = `\$\{path\}:\$\{hit\.line\} —/);
  assert.match(ideJs, /row\.title = `\$\{commit\.hash \|\| ""\}\\n/);
  assert.match(ideJs, /statusProjectBtn"\)\) \$\("statusProjectBtn"\)\.title = `\$\{projectLabel\} — projects`/);
  assert.match(ideJs, /wrap\.title = `Source control — branch \$\{branch\}`/);
});

test("the design system documents roles, controls, wrapping and breakpoints", () => {
  const doc = readDoc("DESIGN-SYSTEM.md");
  assert.match(doc, /## Typography, controls and layout/);
  for (const token of ["--font-xs", "--font-prose", "--font-title", "--control-h", "--control-h-xs", "--icon-btn"]) {
    assert.ok(doc.includes(token), `docs cover ${token}`);
  }
  assert.match(doc, /11px/);
  assert.match(doc, /1280×720|1280x720/);
  assert.match(doc, /980px/);
  assert.match(doc, /1100px/);
  assert.match(doc, /ellipsis/i);
});
