"use strict";

/* The layout contract keeps every workspace region reachable across desktop and
 * narrow viewports: the 6-destination activity bar never hides under drawers,
 * the right-hand info panel overlays below 1100px unless dismissed via
 * `body.no-right`, and focus/fullscreen modes keep navigation predictable. */

const { test } = require("node:test");
const assert = require("node:assert");
const fs = require("node:fs");
const path = require("node:path");

const css = fs.readFileSync(path.join(__dirname, "..", "ide.css"), "utf8");
const baseCss = fs.readFileSync(path.join(__dirname, "..", "styles.css"), "utf8");

/** The body of one @media block, found by brace depth so nested rules and
 * comments inside it cannot truncate the read. */
function mediaBlock(query) {
  const start = css.indexOf(query);
  assert.ok(start >= 0, `the stylesheet is missing ${query}`);
  const open = css.indexOf("{", start);
  let depth = 1;
  let i = open + 1;
  while (i < css.length && depth > 0) {
    if (css[i] === "{") depth += 1;
    else if (css[i] === "}") depth -= 1;
    i += 1;
  }
  return css.slice(open + 1, i - 1);
}

test("a narrow window keeps the right info panel reachable as an overlay", () => {
  const block = mediaBlock("@media (max-width: 1100px)").replace(/\/\*[\s\S]*?\*\//g, "");
  const rules = [...block.matchAll(/([^{}]+)\{([^{}]*)\}/g)].map(([, selector, body]) => [
    selector.trim(),
    body,
  ]);
  const rightRules = rules.filter(([selector]) => /\.right-panel\b/.test(selector));
  assert.ok(rightRules.length > 0, "the narrow layout defines rules for .right-panel");

  const hides = rightRules.filter(([, body]) => /display:\s*none/.test(body));
  assert.ok(hides.length > 0, "the narrow layout keeps a toggle rule to dismiss .right-panel");
  for (const [selector] of hides) {
    assert.match(
      selector,
      /body\.(no-right|chat-center)/,
      `the right panel is hidden without panel toggle or center focus: ${selector}`
    );
  }

  const shows = rightRules.some(
    ([selector, body]) =>
      !/body\.no-right/.test(selector) && /display:\s*flex/.test(body) && /position:\s*fixed/.test(body)
  );
  assert.ok(shows, "the narrow layout shows .right-panel as a fixed overlay when open");
});

test("the layout menu exposes every chrome region", () => {
  const html = fs.readFileSync(path.join(__dirname, "..", "index.html"), "utf8");
  assert.match(html, /id="layoutBtn"/, "there is a layout control");
  for (const key of ["activity", "left", "right", "bottom", "status", "center", "maximize"]) {
    assert.match(html, new RegExp(`data-layout="${key}"`), `the menu can toggle ${key}`);
  }
  assert.match(html, /id="layoutReset"/, "the layout can be reset");
});

test("focused layout centers chat without hiding primary navigation", () => {
  assert.match(css, /body\.no-activity\s*\{\s*--activity-w:\s*0px;?\s*\}/);
  assert.match(css, /body\.no-status\s*\{\s*--status-h:\s*0px;?\s*\}/);
  assert.match(css, /body\.chat-center \.sidebar,\s*body\.chat-center \.right-panel\s*\{\s*display:\s*none;?\s*\}/);
  assert.match(css, /body\.chat-center \.activity-bar\s*\{\s*display:\s*flex;?\s*\}/);
  assert.match(css, /body\.chat-center\.no-activity \.activity-bar\s*\{\s*display:\s*none;?\s*\}/);
  assert.match(css, /body\.chat-center \.app\s*\{\s*grid-template-columns:\s*var\(--activity-w\)\s+minmax\(0,\s*1fr\);?\s*\}/);
  assert.match(css, /body\.chat-center \.app > \.main\s*\{\s*grid-column:\s*2;?\s*\}/);
  assert.match(css, /body\.chat-center \.chat-column\s*\{[^}]*max-width:\s*820px/);

  const block = mediaBlock("@media (max-width: 1100px)");
  assert.match(
    block,
    /body\.chat-center \.app > \.main\s*\{\s*grid-column:\s*2;?\s*\}/,
    "the narrow layout keeps the focused chat in column 2",
  );
});

test("a narrow window gives pages the width the drawer used to reserve", () => {
  const block = mediaBlock("@media (max-width: 980px)");
  assert.match(block, /\.app\s*\{[^}]*grid-template-columns:\s*var\(--activity-w\)\s+minmax\(0,\s*1fr\)/);
  assert.match(block, /grid-template-rows:\s*minmax\(0,\s*1fr\)\s+0\s+var\(--status-h\)/);
  assert.match(block, /\.app > \.main\s*\{\s*grid-column:\s*2;?\s*\}/);
  assert.match(block, /\.app > \.sidebar\s*\{[^}]*left:\s*var\(--activity-w\)/);

  const start = baseCss.indexOf("@media (max-width: 980px)");
  assert.ok(start >= 0);
  const narrow = baseCss.slice(start, start + 1400);
  assert.match(narrow, /\.app > \.sidebar\s*\{[^}]*position:\s*fixed/);
  assert.match(narrow, /body:not\(\.nav-open\) \.app > \.sidebar\s*\{\s*pointer-events:\s*none/);
});

test("unified activity bar exposes 6 destinations and cleans overlays on navigate", () => {
  const ide = fs.readFileSync(path.join(__dirname, "..", "ide.js"), "utf8");
  for (const id of ["home", "chats", "projects", "artifacts", "integrations", "settings"]) {
    assert.match(ide, new RegExp(`id:\\s*"${id}"`), `ACTIVITIES includes ${id}`);
  }
  assert.match(ide, /typeof setChatCenter === "function" && state\.chatCenter/);
  assert.match(ide, /matchMedia\("\(max-width: 1100px\)"\)/);
  assert.match(ide, /setPanel\("right", false\)/);
});

test("full-screen workspace mode expands main column and handles Escape", () => {
  const ide = fs.readFileSync(path.join(__dirname, "..", "ide.js"), "utf8");
  const html = fs.readFileSync(path.join(__dirname, "..", "index.html"), "utf8");
  assert.match(ide, /setChatMax\(!state\.chatMax\)/);
  assert.match(ide, /if \(state\.chatMax\)\s*\{[^}]*setChatMax\(false\)/);
  assert.match(html, /data-layout="maximize"/);

  assert.match(css, /body\.chat-max \.app\s*\{\s*grid-template-columns:\s*minmax\(0,\s*1fr\);?\s*\}/);
  assert.match(css, /body\.chat-max \.app > \.main\s*\{\s*grid-column:\s*1 \/ -1;?\s*\}/);
  assert.match(css, /body\.chat-max \.chat-column\s*\{[^}]*max-width:\s*none/);
});

test("the sidebar, right panel and bottom panel share one resize path", () => {
  const app = fs.readFileSync(path.join(__dirname, "..", "app.js"), "utf8");
  const ide = fs.readFileSync(path.join(__dirname, "..", "ide.js"), "utf8");
  const html = fs.readFileSync(path.join(__dirname, "..", "index.html"), "utf8");
  assert.match(app, /side === "right" \|\| side === "left" \? event\.clientX/);
  assert.match(app, /side === "left"\s*\?\s*moveEvent\.clientX - start/);
  assert.match(ide, /handle\.dataset\.drag = "left"/);
  assert.match(ide, /handle\.addEventListener\("pointerdown", startPanelDrag\)/);
  assert.match(html, /data-drag="right"/);
  assert.match(html, /data-drag="bottom"/);
});
