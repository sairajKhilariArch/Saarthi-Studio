"use strict";

/* The unified workspace is one activity architecture and one settings
 * destination. These checks read the shipped files: they fail when a surface
 * is renamed out of the document, when a second rail button is added, or when a
 * page starts reporting numbers no request supplied. Behaviour inside the page
 * is covered by the browser/API tests. */

const { test } = require("node:test");
const assert = require("node:assert");
const fs = require("node:fs");
const path = require("node:path");

const read = (name) => fs.readFileSync(path.join(__dirname, "..", name), "utf8");
const ide = read("ide.js");
const unified = read("unified.js");
const html = read("index.html");
const css = read("unified.css");

test("the rail has exactly the six primary destinations and keeps legacy surfaces callable", () => {
  const block = ide.slice(ide.indexOf("const ACTIVITIES = ["), ide.indexOf("const LEGACY_ACTIVITIES"));
  const primary = [...block.matchAll(/\{ id: "([^"]+)"/g)].map((match) => match[1]);
  assert.deepEqual(primary.slice(0, 6), [
    "home", "chats", "projects", "artifacts", "integrations", "settings",
  ]);
  assert.match(ide, /const LEGACY_ACTIVITIES = new Set\(\[/);
  for (const id of ["explorer", "search", "scm", "agents", "missions", "skills", "plugins"]) {
    assert.match(ide, new RegExp(`"${id}"`), `${id} stays reachable from the palette`);
  }
  assert.match(ide, /if \(LEGACY_ACTIVITIES\.has\(activity\.id\)\) return;/);
  assert.match(html, /\/static\/unified\.css/);
  assert.match(html, /\/static\/unified\.js/);
});

test("the old footer action wall is hidden rather than left as duplicate navigation", () => {
  assert.match(css, /\.sidebar-foot \.foot-actions\s*\{\s*display:\s*none;?\s*\}/);
  assert.match(css, /\.sidebar > \.segmented\s*\{\s*display:\s*none !important;?\s*\}/);
});

test("the sidebar renders a project tree with contextual actions", () => {
  assert.match(unified, /window\.renderConversations = drawThreadTree;/);
  assert.match(unified, /project-node-threads/);
  assert.match(unified, /threadMenu\(conversation/);
  assert.match(unified, /Move to project/);
  assert.match(unified, /archived: true/);
  assert.match(unified, /archived: false/);
  assert.match(unified, /\/api\/conversations\/\$\{encodeURIComponent\(conversation\.id\)\}\/update/);
  assert.match(html, /id="threadFilter"/);
  assert.match(html, /id="newChat"/);
  assert.match(unified, /New project/);
});

test("one settings destination owns every requested category", () => {
  for (const section of [
    "context", "appearance", "notifications", "privacy", "connection", "integrations",
    "openai", "terminal", "skills", "shortcuts", "usage", "projects", "about", "archived",
  ]) {
    assert.ok(unified.includes(`"${section}"`), `settings category ${section} is wired`);
  }
  for (const id of ["notifications", "terminal", "shortcuts", "usage", "projects", "archived"]) {
    assert.match(unified, new RegExp(`ensureSettingsSection\\("${id}"`), `${id} section exists`);
  }
  assert.match(unified, /nav\.replaceChildren\(\)/);
  assert.match(unified, /settings-nav-group/);
  assert.match(unified, /window\.setSettingsSection = function/);
});

test("home, the gallery and integrations read real endpoints and honest empty states", () => {
  assert.match(html, /id="homeView"/);
  assert.match(html, /id="homeStats"/);
  assert.match(html, /id="homeRecent"/);
  assert.match(html, /id="homeProjects"/);
  assert.match(unified, /api\("\/api\/conversations\?scope=all&include_archived=1"\)/);
  assert.match(unified, /api\("\/api\/projects"\)/);
  assert.match(unified, /api\("\/api\/workspace\/files"\)/);
  assert.match(unified, /api\("\/api\/integrations"\)/);
  assert.match(unified, /Nothing has been shared with you/);
  assert.match(unified, /No integration has passed a real connection test yet/);
  assert.match(unified, /Not available in this build/);
  assert.match(unified, /window\.startCatalogIntegration\(entry\)/);
});

test("the right information panel totals are filled only from fetched data", () => {
  for (const id of ["rightChatCount", "rightProjectCount", "rightThreadCount", "rightArtifactCount"]) {
    assert.match(unified, new RegExp(`id="${id}"`), `${id} exists`);
    assert.match(unified, new RegExp(`\\$\\("${id}"\\)`), `${id} is updated from state`);
  }
  assert.match(unified, /window\.refreshWorkspaceStats = refreshRightStats;/);
  assert.match(ide, /data-dock="workspace"/);
  assert.match(ide, /id="aiWorkspaceHost"/);
  assert.doesNotMatch(unified, /Total Chats[^\n]*\b\d+\b/, "no hardcoded total is printed");
});

test("the chat header shows the real thread, project and model", () => {
  assert.match(html, /id="chatThreadTitle"/);
  assert.match(html, /id="chatProjectLabel"/);
  assert.match(html, /id="chatThreadModel"/);
  assert.match(unified, /state\.currentTitle \|\| "New thread"/);
  assert.match(unified, /MutationObserver\(renderChatHead\)/);
});

test("the activity rail and panels keep keyboard and collapse semantics", () => {
  assert.match(ide, /button\.setAttribute\("aria-pressed", "false"\)/);
  assert.match(ide, /button\.title = activity\.label/);
  assert.match(ide, /id="aiDockClose"/);
  assert.match(ide, /dock-resizer/);
  assert.match(css, /\.chat-thread-head/);
  assert.match(css, /@media \(max-width: 980px\)/);
});
