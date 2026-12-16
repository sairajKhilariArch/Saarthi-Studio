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
const readRust = (name) => fs.readFileSync(path.join(__dirname, "..", "..", "src", name), "utf8");
const ide = read("ide.js");
const unified = read("unified.js");
const html = read("index.html");
const css = read("unified.css");
const app = read("app.js");
const stateSource = read("workspace-state.js");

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

test("secondary pages opened from settings have a back button", () => {
  assert.match(unified, /const BACK_VIEWS = \[/);
  for (const view of ["skills", "plugins", "agents", "local", "usage", "collab", "workspaces"]) {
    assert.ok(unified.includes(`"${view}"`), `back view ${view} is listed`);
  }
  assert.match(unified, /button\.className = "btn btn-quiet btn-small page-back"/);
  assert.match(unified, /Back to Settings/);
  assert.match(unified, /function goBack\(\)/);
  assert.match(unified, /viewHistory\.push\(previous\)/);
  assert.match(css, /\.page-head \.page-back/);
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

test("the model picker refuses catalog entries the router cannot dispatch", () => {
  assert.match(app, /status === "needsKey"/);
  assert.match(app, /status === "exhausted"/);
  assert.match(app, /item\.disabled = true/);
  assert.match(app, /No usable provider key is configured for/);
  assert.match(app, /provider: model\.platform \|\| model\.owner/);
});

test("a thread restores its own model pick instead of the last answer's model", () => {
  assert.match(app, /state\.chatModel = match \? \(match\.model_selection \|\| null\) : null;/);
  assert.match(app, /freeai-chat-model/);
  assert.doesNotMatch(
    app,
    /state\.model = match\.model;\n\s*\$\("modelChip"\)\.textContent = state\.model;/,
    "the answered model is not reused as the next manual pick",
  );
});

test("the activity rail and panels keep keyboard and collapse semantics", () => {
  assert.match(ide, /button\.setAttribute\("aria-pressed", "false"\)/);
  assert.match(ide, /button\.title = activity\.label/);
  assert.match(ide, /id="aiDockClose"/);
  assert.match(ide, /dock-resizer/);
  assert.match(css, /\.chat-thread-head/);
  assert.match(css, /@media \(max-width: 980px\)/);
});

test("one workspace state manager persists every navigable field", () => {
  const vm = require("node:vm");
  const values = new Map();
  const sandbox = {
    console,
    queueMicrotask,
    setTimeout,
    CustomEvent: class CustomEvent { constructor(type, init) { this.type = type; this.detail = init && init.detail; } },
    localStorage: {
      getItem: (key) => (values.has(key) ? values.get(key) : null),
      setItem: (key, value) => values.set(key, String(value)),
      removeItem: (key) => values.delete(key),
    },
    window: { dispatchEvent() {} },
  };
  vm.runInNewContext(stateSource, sandbox);
  const manager = sandbox.window.SaarthiWorkspace;
  assert.ok(manager, "the manager is exposed as SaarthiWorkspace");
  assert.equal(manager.initial.activity, "home");
  const changes = [];
  const unsubscribe = manager.subscribe((event) => changes.push(event.changed));
  manager.set({
    activity: "explorer",
    projectId: "project-1",
    conversationId: "thread-1",
    workspacePath: "/tmp/work",
    openTabs: ["chat", "file:notes.md", "file:notes.md"],
    activeTab: "file:notes.md",
    selectedArtifact: "notes.md",
    panels: { left: true, right: false, bottom: true },
    theme: "light",
    accent: "ocean",
    sidebar: "files",
  });
  const saved = manager.get();
  assert.equal(saved.activity, "explorer");
  assert.equal(saved.workspacePath, "/tmp/work");
  assert.deepEqual(saved.openTabs, ["chat", "file:notes.md"], "tabs are deduplicated");
  assert.equal(saved.activeTab, "file:notes.md");
  assert.equal(saved.selectedArtifact, "notes.md");
  assert.deepEqual(saved.panels, { left: true, right: false, bottom: true });
  assert.equal(saved.theme, "light");
  assert.equal(saved.accent, "ocean");
  assert.equal(changes.length, 1);
  unsubscribe();
  manager.set({ activity: "home" });
  assert.equal(changes.length, 1, "unsubscribe removes the listener");
  manager.set({ openTabs: ["file:gone.md", "bogus"], activeTab: "file:gone.md" });
  assert.equal(manager.get().activity, "home");
  assert.deepEqual(manager.get().openTabs, ["chat", "file:gone.md"], "the chat tab cannot be closed");
  assert.equal(manager.get().activeTab, "file:gone.md");
  manager.set({ activity: "not-a-destination" });
  assert.equal(manager.get().activity, "home", "unknown destinations fall back to Home");
});

test("the shell restores activity and file tabs only in their workspace", () => {
  assert.ok(html.indexOf("/static/workspace-state.js") < html.indexOf("/static/app.js"),
    "the state manager loads before the app that writes through it");
  assert.match(app, /function syncWorkspacePath\(\)/);
  assert.match(app, /function restoreWorkspaceTabs\(snapshot = null\)/);
  assert.match(app, /async function restoreWorkspaceTabs/);
  assert.match(app, /if \(saved\.workspacePath !== current\) return false;/);
  assert.match(app, /openFile\(path, \{ activate: false, focus: false, quiet: true \}\)/);
  assert.match(app, /saarthi:app-ready/);
  assert.match(unified, /restoreWorkspaceTabs\(saved\)/);
  assert.match(unified, /window\.openActivity\(activity\)/);
  assert.match(ide, /window\.SaarthiWorkspace\.set\(\{ activity: id \}\)/);
  assert.match(app, /selectedArtifact = null/);
});

test("file previews, exports and artifact mutations use real workspace routes", () => {
  const workspace = readRust("workbench/workspace.rs");
  assert.match(workspace, /const MAX_PREVIEW_BYTES/);
  assert.match(workspace, /fn preview_file/);
  assert.match(workspace, /async fn preview_artifact/);
  assert.match(workspace, /async fn download_file/);
  assert.match(workspace, /\.route\("\/api\/workspace\/preview", get\(preview_artifact\)\)/);
  assert.match(workspace, /\.route\("\/api\/workspace\/download", get\(download_file\)\)/);
  assert.match(workspace, /resolve_inside\(root, relative\)/);
  assert.match(workspace, /previews_text_and_images_without_leaving_the_workspace/);
  assert.match(unified, /\/api\/workspace\/preview\?path=/);
  assert.match(unified, /\/api\/workspace\/download\?path=/);
  assert.match(unified, /artifactModalNode/);
  assert.match(unified, /data-artifact-rename/);
  assert.match(unified, /data-artifact-delete/);
  assert.match(unified, /event\.key !== "Tab"/);
  assert.match(html, /id="previewBtn"/);
  assert.match(app, /window\.previewArtifact\(selected\.path\)/);
  assert.match(css, /\.artifact-modal-card/);
  assert.match(css, /\.artifact-image/);
});

test("terminal settings expose cursor, fonts and the full ANSI palette", () => {
  assert.match(unified, /id="terminalAppearance"/);
  assert.match(unified, /terminalCursorStyle/);
  assert.match(unified, /terminalCursorBlink/);
  assert.match(unified, /terminalAnsiColors/);
  assert.match(unified, /terminalResetAppearance/);
  assert.match(app, /window\.TerminalAppearance =/);
  assert.match(app, /TERMINAL_PRESETS/);
  const screen = read("terminal-screen.js");
  assert.match(screen, /case "m": applySgr\(term, clean\); break;/);
  assert.match(screen, /terminal-cursor/);
  assert.match(css, /\.terminal-color-grid/);
});

test("terminal sessions are listed, switchable and never replace old scrollback", () => {
  const terminal = readRust("workbench/terminal.rs");
  assert.match(terminal, /\.route\("\/api\/terminal", get\(terminal_list\)\)/);
  assert.match(terminal, /let force_new = input\.get\("new"\)/);
  assert.match(terminal, /let mut rows: Vec<Value> = sessions/);
  assert.match(app, /sessions: new Map\(\)/);
  assert.match(app, /function renderTerminalSessions\(\)/);
  assert.match(app, /async function switchTerminalSession\(id\)/);
  assert.match(app, /async function closeTerminalSession\(id, options = \{\}\)/);
  assert.match(app, /newSession: true/);
  assert.match(app, /terminal connection lost/);
  assert.doesNotMatch(app, /termState\.source/, "the terminal uses per-session streams");
  // Input is ordered per session; independent fire-and-forget POSTs let fast
  // typing reach the PTY out of order (echo -> eohc).
  assert.match(app, /function flushTerminalInput\(session\)/);
  assert.match(app, /session\.inputQueue/);
  assert.doesNotMatch(app, /void api\(`\/api\/terminal\/\$\{termState\.id\}\/input`/);
  assert.match(app, /const TERM_CTRL = \{/);
  // New streams start with bounded scrollback so reloading is not a blank PTY.
  assert.match(terminal, /const SCROLLBACK_LIMIT: usize/);
  assert.match(terminal, /SseEvent::default\(\)\.event\("replay"\)/);
  assert.match(app, /addEventListener\("replay"/);
  assert.match(app, /function reconcileTerminalSession\(session, attempts = 0\)/);
  // The renderer interprets the PTY's ANSI screen instead of stripping it.
  assert.match(html, /\/static\/terminal-screen\.js/);
  assert.match(app, /SaarthiTerminal/);
  assert.match(app, /function terminalResizeScreen\(session, cols, rows\)/);
  assert.match(app, /Starting shell/);
  assert.match(css, /\.terminal-sessions/);
  assert.match(css, /\.terminal-session\.active/);
  assert.match(css, /\.terminal-new/);
});

test("projects and retries keep one contract on both sides of the API", () => {
  const main = readRust("main.rs");
  assert.match(main, /"folder_path"/);
  assert.match(main, /\.get\("folder"\)\s*\.or_else/);
  assert.match(main, /retry/);
  assert.match(main, /prepare_chat\(&state, &mut input\)/);
  assert.match(app, /function projectFolder\(project\)/);
  assert.match(app, /JSON\.stringify\(\{ name, folder \}\)/);
  assert.match(app, /options\.retry/);
  assert.match(app, /function retryResponse\(/);
  assert.match(app, /function dropAssistantRowsAfterLastUser\(/);
  assert.match(app, /button\.textContent = "Retry"/);
});
