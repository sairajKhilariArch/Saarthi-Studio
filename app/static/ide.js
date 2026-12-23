"use strict";
/* Sarthi Studio — IDE workbench shell.
 *
 * Runs after app.js and wraps it, never replaces it: the views, tabs, editor,
 * chat, terminal, settings and every backend call stay exactly as they were.
 * What this file adds is the IDE chrome (activity bar, search and source
 * control sidebars, docked AI panel, tabbed bottom panel, status bar,
 * command palette, in-file find, syntax highlighting) plus the glue that keeps
 * it bound to the real application state. */

(() => {
  const $ = (id) => document.getElementById(id);
  const LEGACY_PANES = ["threads", "files", "skills"];

  const IDE = {
    activity: "explorer",
    pane: "threads",
    bottomTab: "terminal",
    problems: [],
    output: [],
    vcs: null,
    diffKey: null,
    scmHistory: false,
    runner: { presets: [], running: false },
    watch: { status: null, timer: null, lastRunAt: null, wasWatching: false },
    searchSeq: 0,
    paletteIndex: 0,
    paletteItems: [],
    prefs: loadPrefs(),
  };

  function loadPrefs() {
    const fallback = { fontSize: 12.5, tabSize: 2, wrap: false };
    try {
      const raw = JSON.parse(localStorage.getItem("freeai-editor-prefs") || "null");
      return raw && typeof raw === "object" ? Object.assign({}, fallback, raw) : fallback;
    } catch {
      return fallback;
    }
  }

  function savePrefs() {
    try { localStorage.setItem("freeai-editor-prefs", JSON.stringify(IDE.prefs)); } catch { /* private mode */ }
    applyPrefs();
  }

  function applyPrefs() {
    const root = document.documentElement.style;
    root.setProperty("--code-font-size", `${IDE.prefs.fontSize}px`);
    root.setProperty("--code-tab-size", String(IDE.prefs.tabSize));
    const wrap = IDE.prefs.wrap ? "pre-wrap" : "pre";
    const area = $("codeArea");
    if (area) area.style.whiteSpace = wrap;
    const layer = $("codeLayer");
    if (layer) layer.style.whiteSpace = wrap;
  }

  function el(tag, className, html) {
    const node = document.createElement(tag);
    if (className) node.className = className;
    if (html != null) node.innerHTML = html;
    return node;
  }

  function svg(name, cls) {
    return `<svg class="icon${cls ? " " + cls : ""}" aria-hidden="true"><use href="#i-${name}"/></svg>`;
  }

  function escapeHtml(value) {
    return String(value == null ? "" : value)
      .replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");
  }

  /* The sprite has no git glyph; add one so the activity bar stays consistent. */
  function injectBranchSymbol() {
    if ($("i-branch")) return;
    const sprite = document.querySelector(".icon-sprite");
    if (!sprite) return;
    const symbol = document.createElementNS("http://www.w3.org/2000/svg", "symbol");
    symbol.setAttribute("id", "i-branch");
    symbol.setAttribute("viewBox", "0 0 24 24");
    symbol.innerHTML = '<circle cx="7" cy="5" r="2.2"/><circle cx="7" cy="19" r="2.2"/><circle cx="17" cy="8" r="2.2"/><path d="M7 7.2v9.6M9.2 5h3.6a4.2 4.2 0 0 1 4.2 4.2v0"/>';
    sprite.appendChild(symbol);
  }

  const ACTIVITIES = [
    { id: "home", icon: "tardigrade", label: "Home", view: "home" },
    { id: "chats", icon: "chat", label: "Chats", pane: "threads", chat: true },
    { id: "projects", icon: "layers", label: "Projects", view: "workspaces" },
    { id: "artifacts", icon: "file", label: "Artifacts", view: "artifacts" },
    { id: "integrations", icon: "cube", label: "Integrations", view: "integrations" },
    { id: "settings", icon: "gear", label: "Settings", view: "settings" },
    // Legacy surfaces stay callable from the command palette and contextual
    // buttons, but they are not primary destinations and get no rail button.
    { id: "explorer", icon: "folder", label: "Files", pane: "files" },
    { id: "search", icon: "search", label: "Search", pane: "search" },
    { id: "scm", icon: "branch", label: "Source control", pane: "scm", feature: "git" },
    { id: "run", icon: "play", label: "Runs", view: "runs" },
    { id: "agents", icon: "user", label: "Agents", view: "agents" },
    { id: "missions", icon: "spark", label: "Mission control", view: "missions" },
    { id: "skills", icon: "spark", label: "Skills", view: "skills" },
    { id: "plugins", icon: "cube", label: "Plugins", view: "plugins" },
    { id: "local", icon: "cpu", label: "Local AI", view: "local" },
    { id: "usage", icon: "chart", label: "Usage", view: "usage" },
  ];

  const LEGACY_ACTIVITIES = new Set([
    "explorer", "search", "scm", "run", "agents", "missions", "skills", "plugins", "local", "usage",
  ]);

  function buildActivityBar() {
    const bar = el("nav", "activity-bar");
    bar.id = "activityBar";
    bar.setAttribute("aria-label", "Primary navigation");
    const app = $("app");
    app.insertBefore(bar, app.firstElementChild);

    ACTIVITIES.forEach((activity) => {
      if (LEGACY_ACTIVITIES.has(activity.id)) return;
      const button = el("button", "activity-btn", svg(activity.icon));
      button.type = "button";
      button.dataset.activity = activity.id;
      // The capability layer hides this button when the connected server has
      // no git routes (the VS Code extension's built-in server).
      if (activity.feature) button.dataset.feature = activity.feature;
      button.title = activity.label;
      button.setAttribute("aria-label", activity.label);
      button.setAttribute("aria-pressed", "false");
      button.addEventListener("click", () => openActivity(activity.id));
      bar.appendChild(button);
    });
  }

  function openActivity(id) {
    IDE.activity = id;
    document.querySelectorAll(".activity-btn").forEach((button) => {
      const active = button.dataset.activity === id;
      button.classList.toggle("active", active);
      button.setAttribute("aria-pressed", String(active));
    });
    const activity = ACTIVITIES.find((item) => item.id === id);
    if (!activity) return;
    // The centered layout hides the workbench so the chat can sit in the
    // middle of the window. Any activity click asks for a workbench surface,
    // so leave the focused layout first instead of silently doing nothing.
    if ((activity.pane || activity.view) && typeof setChatCenter === "function") {
      setChatCenter(false);
    }
    // Below 1100 px the dock is a fixed overlay, not a column. Leaving it open
    // would cover the page the activity just asked for, so navigation takes
    // the whole narrow screen and the AI panel can be reopened on demand.
    if ((activity.pane || activity.view) && typeof setChatCenter === "function"
      && !activity.chat
      && window.matchMedia("(max-width: 1100px)").matches
      && state.panelShow && state.panelShow.right
      && typeof setPanel === "function") {
      setPanel("right", false);
    }
    if (activity.pane) {
      // Explorer, Search and Source control are workbench surfaces. When a
      // full-page view (Settings, Runs, Agents…) owns the main column, clicking
      // one of them returns to the workbench instead of leaving that page on
      // screen with no visible way back. An open editor is left alone.
      const pageOpen = ["home", "settings", "usage", "router", "local", "skills", "plugins", "workspaces", "agents",
        "integrations", "artifacts", "automation", "runs"]
        .some((name) => $(`${name}View`) && !$(`${name}View`).classList.contains("hidden"));
      const editorOpen = $("editorView") && !$("editorView").classList.contains("hidden");
      if (pageOpen && !editorOpen && typeof window.setView === "function") {
        window.setView("chat");
      }
      showSidebar(activity.pane);
      if (document.body.classList.contains("no-left")) setPanel("left", true);
      // At narrow widths the sidebar is a fixed overlay driven by nav-open,
      // not by the no-left panel flag. Opening a pane from the rail must also
      // reveal that overlay, or the click appears to do nothing.
      if (window.matchMedia("(max-width: 980px)").matches) {
        document.body.classList.add("nav-open");
        if ($("scrim")) $("scrim").classList.remove("hidden");
      }
      if (activity.pane === "search") $("searchInput").focus();
      if (activity.pane === "scm") refreshScm();
    }
    if (activity.view) setView(activity.view);
    if (activity.chat) {
      // A chat destination keeps the thread list and the assistant beside the
      // editor instead of replacing the workbench with another page.
      if (typeof setSidebarMode === "function") setSidebarMode("threads");
      setView("chat");
      if (state.panelShow && !state.panelShow.left) setPanel("left", true);
      if (state.panelShow && !state.panelShow.right) setPanel("right", true);
      if ($("prompt")) setTimeout(() => $("prompt").focus(), 20);
    }
    // `setView` records only the page-level destination. Writing the full
    // activity last keeps Files/Search/Source control restorable too, instead
    // of collapsing them into the chat activity on the next reload.
    if (window.SaarthiWorkspace) window.SaarthiWorkspace.set({ activity: id });
  }

  function showSidebar(pane) {
    IDE.pane = pane;
    LEGACY_PANES.forEach((name) => {
      const section = $(`${name}Pane`);
      if (section) section.classList.toggle("hidden", pane !== name);
    });
    if ($("searchPane")) $("searchPane").classList.toggle("hidden", pane !== "search");
    if ($("scmPane")) $("scmPane").classList.toggle("hidden", pane !== "scm");
    ["threads", "files", "skills"].forEach((name) => {
      const button = $(`mode${name.charAt(0).toUpperCase()}${name.slice(1)}`);
      if (!button) return;
      button.classList.toggle("active", pane === name);
      button.setAttribute("aria-selected", String(pane === name));
    });
  }

  function buildSidebarPanes() {
    const sidebar = $("sidebar");
    const foot = sidebar.querySelector(".sidebar-foot");

    const search = el("section", "pane hidden pane-search");
    search.id = "searchPane";
    search.innerHTML = [
      '<div class="search-row"><input id="searchInput" type="search" placeholder="Search the open folder" aria-label="Search the open folder" autocomplete="off"></div>',
      '<p class="search-meta" id="searchMeta">Type at least two characters. Build output and binary files are skipped.</p>',
      '<div class="search-results" id="searchResults"><p class="empty-note">Matches appear here.</p></div>',
    ].join("");
    sidebar.insertBefore(search, foot);

    const scm = el("section", "pane hidden scm-pane");
    scm.id = "scmPane";
    scm.innerHTML = [
      '<div class="pane-head"><p class="pane-label">Source control</p>',
      '<button id="scmRefresh" class="tiny-toggle" type="button">Refresh</button></div>',
      `<div class="scm-branch hidden" id="scmBranchBar">${svg("branch")}<span id="scmBranchName">—</span><small id="scmBranchMeta"></small></div>`,
      '<div class="scm-sync hidden" id="scmSync">' +
      '<button id="scmFetch" class="tiny-toggle" type="button" title="Fetch from the default remote">Fetch</button>' +
      '<button id="scmPull" class="tiny-toggle" type="button" title="Pull the current branch (fast-forward only)">Pull</button>' +
      '<button id="scmPush" class="tiny-toggle" type="button" title="Push the current branch">Push</button>' +
      '<span class="scm-sync-state" id="scmSyncState"></span></div>' +
      '<div id="scmBody" class="scm-list"><p class="empty-note">Open a folder to check its Git state.</p></div>',
      '<div class="scm-commit hidden" id="scmCommitBox">',
      '<textarea id="scmMessage" rows="2" placeholder="Commit message (Ctrl+Enter)" aria-label="Commit message"></textarea>',
      '<div class="scm-commit-row"><button id="scmCommit" class="tiny-toggle primary" type="button">Commit</button>',
      '<button id="scmBranchBtn" class="tiny-toggle" type="button">Branch…</button>',
      '<button id="scmHistoryBtn" class="tiny-toggle" type="button">History</button>',
      '<button id="scmUndoBtn" class="tiny-toggle" type="button" title="Restore the branch to an earlier reflog entry">Undo…</button>',
      '<button id="scmSanityBtn" class="tiny-toggle" type="button">Check</button>',
      '<button id="scmMergeBtn" class="tiny-toggle" type="button">Merge…</button>',
      '<button id="scmRebaseBtn" class="tiny-toggle" type="button">Rebase…</button>',
      '<button id="scmRemotesBtn" class="tiny-toggle" type="button">Remotes…</button>',
      '<button id="scmWorktreesBtn" class="tiny-toggle" type="button">Worktrees…</button></div>',
      '<div class="scm-branch-form hidden" id="scmBranchForm">',
      '<input id="scmBranchInput" type="text" placeholder="branch name" aria-label="Branch name" autocomplete="off">',
      '<button id="scmBranchCreate" class="tiny-toggle" type="button">Create</button>',
      '<button id="scmBranchSwitch" class="tiny-toggle" type="button">Switch</button>',
      '<button id="scmBranchRename" class="tiny-toggle" type="button">Rename…</button>',
      '<button id="scmBranchDelete" class="tiny-toggle" type="button">Delete…</button>',
      '<button id="scmBranchCompare" class="tiny-toggle" type="button">Compare…</button></div>',
      '<div class="scm-branch-form hidden" id="scmMergeForm">',
      '<input id="scmMergeInput" type="text" placeholder="branch to merge in" aria-label="Branch to merge" autocomplete="off">',
      '<button id="scmMergeGo" class="tiny-toggle primary" type="button">Merge</button>',
      '<button id="scmMergeAbort" class="tiny-toggle" type="button">Abort merge</button></div>',
      '<div class="scm-branch-form hidden" id="scmRebaseForm">',
      '<input id="scmRebaseInput" type="text" placeholder="branch to rebase onto" aria-label="Branch to rebase onto" autocomplete="off">',
      '<button id="scmRebaseGo" class="tiny-toggle primary" type="button">Rebase</button>',
      '<button id="scmRebaseContinue" class="tiny-toggle" type="button">Continue</button>',
      '<button id="scmRebaseSkip" class="tiny-toggle" type="button">Skip commit</button>',
      '<button id="scmRebaseAbort" class="tiny-toggle" type="button">Abort rebase</button></div>',
      '<div class="scm-branch-form hidden" id="scmRemoteForm">',
      '<input id="scmRemoteName" type="text" placeholder="remote name" aria-label="Remote name" autocomplete="off">',
      '<input id="scmRemoteUrl" type="text" placeholder="remote URL" aria-label="Remote URL" autocomplete="off">',
      '<button id="scmRemoteAdd" class="tiny-toggle primary" type="button">Add</button></div>',
      '<div class="scm-remote-list hidden" id="scmRemoteList"></div>',
      '<div class="scm-branch-form hidden" id="scmWorktreeForm">',
      '<input id="scmWorktreeBranch" type="text" placeholder="new branch for the worktree" aria-label="Worktree branch" autocomplete="off">',
      '<button id="scmWorktreeAdd" class="tiny-toggle primary" type="button">Create</button></div>',
      '<div class="scm-remote-list hidden" id="scmWorktreeList"></div>',
      '<div class="scm-select-bar hidden" id="scmSelectionBar">',
      '<span class="scm-select-summary" id="scmSelectionSummary" aria-live="polite">Nothing selected</span>',
      '<button id="scmApplyAll" class="tiny-toggle primary" type="button">Move selected</button>',
      '<button id="scmClearAll" class="tiny-toggle" type="button">Clear all</button></div>',
      '<p class="scm-hint" id="scmHint"></p>',
      "</div>",
    ].join("");
    sidebar.insertBefore(scm, foot);

    const resizer = el("div", "sidebar-resizer");
    resizer.title = "Drag to resize the sidebar";
    sidebar.appendChild(resizer);
  }

  /* ---------- docked AI panel ---------- */
  function buildDock() {
    const dock = el("aside", "ai-dock");
    dock.id = "aiDock";
    dock.setAttribute("aria-label", "AI assistant");
    dock.innerHTML = [
      '<div class="dock-resizer" data-drag="right" role="separator" aria-orientation="vertical" aria-label="Resize assistant panel"></div>',
      '<header class="ai-dock-head">',
      `<span class="ai-dock-title">${svg("spark")}AI</span>`,
      '<span class="status-pill" id="aiDockModel">auto</span>',
      '<div class="ai-dock-tabs" role="tablist" aria-label="AI panel tabs">',
      '<button type="button" class="ai-dock-tab active" data-dock="chat" role="tab" aria-selected="true">Assistant</button>',
      '<button type="button" class="ai-dock-tab" data-dock="workspace" role="tab" aria-selected="false">Workspace</button>',
      '<button type="button" class="ai-dock-tab" data-dock="router" role="tab" aria-selected="false">Router</button>',
      "</div>",
      '<div class="ai-dock-actions">',
      `<button type="button" class="icon-btn" id="aiDockMax" title="Full-screen assistant" aria-label="Full-screen assistant" aria-pressed="false">${svg("maximize")}</button>`,
      `<button type="button" class="icon-btn" id="aiDockCenter" title="Center the thread" aria-label="Center the thread" aria-pressed="false">${svg("panel-right")}</button>`,
      `<button type="button" class="icon-btn" id="aiDockClose" title="Hide the AI panel" aria-label="Hide the AI panel">${svg("close")}</button>`,
      "</div></header>",
      '<div class="ai-dock-body"><div class="ai-chat-host" id="aiChatHost"></div>',
      '<div class="ai-workspace-host hidden" id="aiWorkspaceHost"></div>',
      '<div class="ai-router-host hidden" id="aiRouterHost"></div></div>',
    ].join("");
    $("app").insertBefore(dock, $("bottomPanel"));
    // Move the existing chat view and router panel in; their ids do not change.
    $("aiChatHost").appendChild($("chatView"));
    $("aiRouterHost").appendChild($("rightPanel"));

    dock.querySelectorAll(".ai-dock-tab").forEach((tab) => {
      tab.addEventListener("click", () => selectDockTab(tab.dataset.dock));
    });
    $("aiDockCenter").addEventListener("click", () => setChatCenter(!state.chatCenter));
    $("aiDockMax").addEventListener("click", () => setChatMax(!state.chatMax));
    $("aiDockClose").addEventListener("click", () => togglePanel("right"));
    const dockResizer = dock.querySelector(".dock-resizer");
    if (dockResizer) dockResizer.addEventListener("pointerdown", startPanelDrag);
  }

  function selectDockTab(name) {
    document.querySelectorAll(".ai-dock-tab").forEach((tab) => {
      const active = tab.dataset.dock === name;
      tab.classList.toggle("active", active);
      tab.setAttribute("aria-selected", String(active));
    });
    $("aiChatHost").classList.toggle("hidden", name !== "chat");
    if ($("aiWorkspaceHost")) $("aiWorkspaceHost").classList.toggle("hidden", name !== "workspace");
    $("aiRouterHost").classList.toggle("hidden", name !== "router");
    if (name === "router") refreshRightPanel();
    if (name === "workspace" && typeof window.refreshWorkspaceStats === "function") {
      window.refreshWorkspaceStats();
    }
  }

  /* ---------- bottom panel ---------- */
  const BOTTOM_TABS = [
    ["terminal", "Terminal", null],
    ["problems", "Problems", "problemCount"],
    ["debug", "Debug", null],
    ["runs", "AI runs", "runsCount"],
    ["tasks", "Tasks", null],
    ["output", "Output", null],
  ];

  function buildBottom() {
    const panel = $("bottomPanel");
    const head = panel.querySelector(".panel-head");
    const title = head.querySelector(".panel-title");
    if (title) title.remove();

    const tabs = el("div", "bottom-tabs");
    tabs.id = "bottomTabs";
    tabs.setAttribute("role", "tablist");
    tabs.setAttribute("aria-label", "Panel views");
    BOTTOM_TABS.forEach(([id, label, countId]) => {
      const button = el("button", "bottom-tab",
        `<span>${label}</span>${countId ? `<span class="count" id="${countId}">0</span>` : ""}`);
      button.type = "button";
      button.dataset.bottom = id;
      button.setAttribute("role", "tab");
      button.addEventListener("click", () => selectBottomTab(id));
      tabs.appendChild(button);
    });
    head.insertBefore(tabs, head.firstChild);

    const body = el("div", "bottom-body");
    body.id = "bottomBody";
    const terminalPane = el("div", "bottom-pane");
    terminalPane.id = "terminalPane";
    terminalPane.appendChild($("terminalHost"));
    body.appendChild(terminalPane);
    const problemsPane = makePane("problemsPane", "problemsBody",
      '<span id="runnerStatus">No build run yet</span>' +
      '<span id="runnerTests" class="muted"></span>' +
      '<select id="runPresetSelect" aria-label="Command to run"></select>' +
      '<button type="button" class="btn btn-quiet btn-small" id="runPreset">Run</button>' +
      '<button type="button" class="btn btn-quiet btn-small" id="watchPreset" data-feature="watch" title="Rerun the chosen command when files change">Watch</button>' +
      '<button type="button" class="btn btn-quiet btn-small" id="runBuild">Build</button>' +
      '<button type="button" class="btn btn-quiet btn-small" id="runTest">Test</button>' +
      '<button type="button" class="btn btn-quiet btn-small" id="runDiagnostics" data-feature="language_diagnostics" title="Ask the language server installed for this file">Diagnostics</button>' +
      '<button type="button" class="btn btn-quiet btn-small" id="problemsClear">Clear</button>',
      "No problems. Failed saves and requests, and build or test diagnostics, land here.");
    problemsPane.insertAdjacentHTML("beforeend", '<pre id="runnerOutput" class="runner-output hidden" aria-label="Build output"></pre>');
    // Capabilities normally arrive after this pane is built; when they were
    // already read (a cached answer), hide the watch control here as well.
    if ($("watchPreset") && !capabilitiesAllow(state.capabilities, "watch")) {
      $("watchPreset").classList.add("hidden");
    }
    if ($("runDiagnostics") && !capabilitiesAllow(state.capabilities, "language_diagnostics")) {
      $("runDiagnostics").classList.add("hidden");
    }
    body.appendChild(problemsPane);
    body.appendChild(buildDebugPane());
    body.appendChild(makePane("runsPane", "runsBody",
      '<span>Agent runs on this machine</span><button type="button" class="btn btn-quiet btn-small" id="runsRefresh">Refresh</button>',
      "Loading runs…"));
    body.appendChild(makePane("tasksPane", "tasksBody",
      '<span>Saved prompt workflows</span><button type="button" class="btn btn-quiet btn-small" id="tasksRefresh">Refresh</button>',
      "Loading workflows…"));
    body.appendChild(makePane("outputPane", "outputBody",
      '<span>Requests this UI sent to the local server</span><button type="button" class="btn btn-quiet btn-small" id="outputClear">Clear</button>',
      "No requests logged yet."));
    panel.appendChild(body);

    $("runDiagnostics").addEventListener("click", () => void checkLanguageDiagnostics());
    $("problemsClear").addEventListener("click", () => { IDE.problems = []; renderProblems(); updateProblemCounts(); });
    $("runPreset").addEventListener("click", () => void runChosen());
    $("watchPreset").addEventListener("click", () => void toggleWatch());
    $("runBuild").addEventListener("click", () => void runBuild("build"));
    $("runTest").addEventListener("click", () => void runBuild("test"));
    $("outputClear").addEventListener("click", () => { IDE.output = []; renderOutput(); });
    $("runsRefresh").addEventListener("click", () => void loadRunsPane());
    $("tasksRefresh").addEventListener("click", () => void loadTasksPane());
    selectBottomTab("terminal");
  }

  function makePane(paneId, bodyId, tools, empty) {
    const pane = el("div", "bottom-pane hidden");
    pane.id = paneId;
    pane.innerHTML = `<div class="pane-tools">${tools}</div>` +
      `<div class="pane-scroll" id="${bodyId}"><p class="pane-empty">${empty}</p></div>`;
    return pane;
  }

  function selectBottomTab(id) {
    IDE.bottomTab = id;
    document.querySelectorAll(".bottom-tab").forEach((button) => {
      const active = button.dataset.bottom === id;
      button.classList.toggle("active", active);
      button.setAttribute("aria-selected", String(active));
    });
    [["terminal", "terminalPane"], ["problems", "problemsPane"], ["debug", "debugPane"],
      ["runs", "runsPane"], ["tasks", "tasksPane"], ["output", "outputPane"]].forEach(([name, paneId]) => {
      const pane = $(paneId);
      if (pane) pane.classList.toggle("hidden", name !== id);
    });
    if (state.panelShow && !state.panelShow.bottom) togglePanel("bottom");
    if (id === "terminal") showTerminalPanel();
    if (id === "problems") { renderProblems(); void loadRunnerPresets(); void loadWatchStatus(); }
    if (id === "debug") { void openDebugPane(); } else { stopDebugPolling(); }
    if (id === "runs") void loadRunsPane();
    if (id === "tasks") void loadTasksPane();
    if (id === "output") renderOutput();
  }

  /* ---------- debugger (Phase 9's Debug Adapter Protocol half) ----------
     The server owns the adapter process and speaks the protocol; this pane only
     starts and stops it, moves the target, and shows what it reported. A stop
     is polled, not pushed: `/api/debug/state` is cheap and holds no lock while
     the adapter is idle, and the alternative (a second event stream) would be a
     duplicate transport. Nothing here guesses — a stack that failed to load says
     so instead of showing empty frames as "no variables". */
  const debug = {
    state: null,
    adapters: null,
    frames: [],
    frame: null,
    scopes: [],
    variables: new Map(),
    expanded: new Set(),
    evals: [],
    timer: null,
    stopKey: null,
  };

  function buildDebugPane() {
    const pane = el("div", "bottom-pane hidden");
    pane.id = "debugPane";
    pane.innerHTML =
      '<div class="pane-tools debug-tools">' +
      '<button type="button" class="btn btn-small" id="debugStart" title="Launch the open program under its debugger">Start</button>' +
      '<button type="button" class="btn btn-quiet btn-small" id="debugStop">Stop</button>' +
      '<span class="debug-sep"></span>' +
      '<button type="button" class="btn btn-quiet btn-small" id="debugContinue" title="Continue until the next breakpoint">Continue</button>' +
      '<button type="button" class="btn btn-quiet btn-small" id="debugPause">Pause</button>' +
      '<button type="button" class="btn btn-quiet btn-small" id="debugNext" title="Step over">Over</button>' +
      '<button type="button" class="btn btn-quiet btn-small" id="debugStepIn" title="Step into">In</button>' +
      '<button type="button" class="btn btn-quiet btn-small" id="debugStepOut" title="Step out">Out</button>' +
      '<span class="debug-sep"></span>' +
      '<input id="debugLine" class="debug-line" type="number" min="1" inputmode="numeric" placeholder="Line" aria-label="Breakpoint line">' +
      '<input id="debugCondition" class="debug-condition" placeholder="condition (optional)" aria-label="Breakpoint condition">' +
      '<button type="button" class="btn btn-quiet btn-small" id="debugAddBreakpoint">Breakpoint</button>' +
      '<button type="button" class="btn btn-quiet btn-small" id="debugRemoveBreakpoint">Clear line</button>' +
      '<label class="debug-check"><input type="checkbox" id="debugStopEntry" checked> stop at entry</label>' +
      '<input id="debugProgram" class="debug-program" placeholder="program (default: open file)" aria-label="Program to debug">' +
      '<span class="debug-sep"></span>' +
      '<input id="debugArgs" class="debug-line" placeholder="arguments passed to the program" aria-label="Program arguments">' +
      '<input id="debugCwd" class="debug-line" placeholder="working directory (default: open folder)" aria-label="Working directory">' +
      '<input id="debugAttachPort" class="debug-line" type="number" min="1" max="65535" inputmode="numeric" placeholder="Port" aria-label="Port of a running debug server">' +
      '<button type="button" class="btn btn-quiet btn-small" id="debugAttach" title="Attach to a debug server the program already runs">Attach</button>' +
      '</div>' +
      '<div class="pane-scroll debug-body" id="debugBody">' +
      '<p class="debug-status" id="debugStatusLine">No session. Open a Python, Go, Rust, C or C++ file and press Start, or name the port a running debug server listens on and press Attach.</p>' +
      '<div class="debug-hint hidden" id="debugHint"></div>' +
      '<section class="debug-section"><h4>Breakpoints</h4><div id="debugBreakpoints"></div></section>' +
      '<section class="debug-section"><h4>Call stack</h4><div id="debugFrames"></div></section>' +
      '<section class="debug-section"><h4>Variables</h4><div id="debugVariables"></div></section>' +
      '<section class="debug-section"><h4>Console</h4><pre id="debugConsole" class="debug-console" aria-label="Debug console"></pre>' +
      '<div class="debug-eval"><input id="debugEval" placeholder="Evaluate an expression" aria-label="Expression to evaluate">' +
      '<button type="button" class="btn btn-quiet btn-small" id="debugEvalRun">Evaluate</button></div></section>' +
      '</div>';
    pane.querySelector("#debugStart").addEventListener("click", () => void startDebugging());
    pane.querySelector("#debugStop").addEventListener("click", () => void stopDebugging());
    pane.querySelector("#debugContinue").addEventListener("click", () => void debugStep("continue"));
    pane.querySelector("#debugPause").addEventListener("click", () => void debugStep("pause"));
    pane.querySelector("#debugNext").addEventListener("click", () => void debugStep("next"));
    pane.querySelector("#debugStepIn").addEventListener("click", () => void debugStep("step-in"));
    pane.querySelector("#debugStepOut").addEventListener("click", () => void debugStep("step-out"));
    pane.querySelector("#debugAddBreakpoint").addEventListener("click", () => void toggleBreakpoint(false));
    pane.querySelector("#debugRemoveBreakpoint").addEventListener("click", () => void toggleBreakpoint(true));
    pane.querySelector("#debugAttach").addEventListener("click", () => void attachDebugger());
    pane.querySelector("#debugEvalRun").addEventListener("click", () => void evaluateDebugExpression());
    pane.querySelector("#debugEval").addEventListener("keydown", (event) => {
      if (event.key === "Enter") { event.preventDefault(); void evaluateDebugExpression(); }
    });
    pane.querySelector("#debugLine").addEventListener("keydown", (event) => {
      if (event.key === "Enter") { event.preventDefault(); void toggleBreakpoint(false); }
    });
    return pane;
  }

  async function openDebugPane() {
    startDebugPolling();
    if (!debug.adapters) {
      const result = await api("/api/debug/adapters");
      if (result.ok) debug.adapters = result.data.adapters || [];
    }
    renderDebug();
    await refreshDebug();
  }

  function startDebugPolling() {
    if (debug.timer) return;
    debug.timer = setInterval(() => {
      if (IDE.bottomTab === "debug") void refreshDebug();
    }, 1000);
  }

  function stopDebugPolling() {
    if (!debug.timer) return;
    clearInterval(debug.timer);
    debug.timer = null;
  }

  async function refreshDebug() {
    const result = await api("/api/debug/state");
    if (!result.ok) {
      const line = $("debugStatusLine");
      if (line) line.textContent = result.data.error || "Could not read the debugger's state.";
      return;
    }
    const state = result.data;
    debug.state = state;
    const stopped = state.stopped;
    const key = stopped ? `${stopped.reason}:${stopped.threadId || ""}` : null;
    if (!stopped) {
      debug.frames = [];
      debug.frame = null;
      debug.scopes = [];
      debug.variables.clear();
      debug.expanded.clear();
      debug.stopKey = null;
    } else if (key !== debug.stopKey) {
      debug.stopKey = key;
      void loadDebugStack();
    }
    renderDebug();
  }

  async function loadDebugStack() {
    const stopped = debug.state && debug.state.stopped;
    const thread = stopped && stopped.threadId ? `?thread=${encodeURIComponent(stopped.threadId)}` : "";
    const result = await api(`/api/debug/stack${thread}`);
    if (!result.ok) { debug.langError = result.data.error || "Could not read the call stack."; renderDebug(); return; }
    debug.langError = null;
    debug.frames = result.data.frames || [];
    debug.frame = null;
    debug.scopes = [];
    debug.variables.clear();
    debug.expanded.clear();
    renderDebug();
    const top = debug.frames[0];
    if (top && top.id != null) void loadDebugScopes(top.id);
  }

  async function loadDebugScopes(frameId) {
    const result = await api(`/api/debug/scopes?frame=${encodeURIComponent(frameId)}`);
    if (!result.ok) { toast(result.data.error || "Could not read this frame's scopes."); return; }
    debug.frame = frameId;
    debug.scopes = result.data.scopes || [];
    debug.variables.clear();
    debug.expanded.clear();
    renderDebug();
    const first = debug.scopes[0];
    if (first && first.reference) void loadDebugVariables(first.reference);
  }

  async function loadDebugVariables(reference) {
    const result = await api(`/api/debug/variables?reference=${encodeURIComponent(reference)}`);
    if (!result.ok) { toast(result.data.error || "Could not expand those variables."); return; }
    debug.variables.set(reference, result.data.variables || []);
    renderDebug();
  }

  function debugStopped() {
    return Boolean(debug.state && debug.state.running && debug.state.stopped);
  }

  async function startDebugging() {
    const file = activeFile();
    const override = ($("debugProgram") && $("debugProgram").value.trim()) || "";
    const source = file ? file.path : "";
    const program = override || source;
    if (!program) { toast("Open the program's source file first."); return; }
    const argsInput = $("#debugArgs");
    const args = argsInput.value
      .split(/\s+/)
      .filter(Boolean)
      .map((arg) => arg.replace(/^"(.*)"$/, "$1"));
    const result = await api("/api/debug/start", {
      method: "POST",
      body: JSON.stringify({
        path: source || program,
        program,
        args,
        cwd: $("#debugCwd").value.trim(),
        stopOnEntry: $("#debugStopEntry").checked,
      }),
      confirmApproval: true,
    });
    if (!result.ok) {
      const message = result.data.error || "Could not start the debugger.";
      toast(message);
      recordProblem("debug", message);
      renderDebug();
      return;
    }
    debug.stopKey = null;
    await refreshDebug();
  }

  /* Attach instead of launch: the program already runs a debug server
     (`debugpy --listen 5678`, `dlv dap --listen :2345`, `lldb-dap`), and the
     open file picks the adapter. Only a loopback address is accepted. */
  async function attachDebugger() {
    const port = Number($("debugAttachPort") ? $("debugAttachPort").value : 0);
    if (!Number.isInteger(port) || port < 1 || port > 65535) {
      toast("Type the port the program's debug server listens on.");
      return;
    }
    const file = activeFile();
    if (!file) {
      toast("Open a file of the program's language so the adapter can be picked.");
      return;
    }
    const result = await api("/api/debug/start", {
      method: "POST",
      body: JSON.stringify({
        request: "attach",
        port,
        host: "127.0.0.1",
        path: file.path,
      }),
      confirmApproval: true,
    });
    if (!result.ok) {
      const message = result.data.error || "Could not attach the debugger.";
      toast(message);
      recordProblem("debug", message);
      renderDebug();
      return;
    }
    debug.stopKey = null;
    await refreshDebug();
  }

  async function stopDebugging() {
    const result = await api("/api/debug/stop", { method: "POST", body: "{}" });
    if (!result.ok) { toast(result.data.error || "Could not stop the debugger."); return; }
    debug.stopKey = null;
    debug.frames = [];
    debug.frame = null;
    debug.scopes = [];
    debug.variables.clear();
    debug.expanded.clear();
    debug.evals = [];
    toast(result.data.stopped ? "Debug session stopped." : "No debug session was running.");
    await refreshDebug();
  }

  async function debugStep(command) {
    const stopped = debug.state && debug.state.stopped;
    const body = stopped && stopped.threadId ? { threadId: stopped.threadId } : {};
    const result = await api(`/api/debug/${command}`, { method: "POST", body: JSON.stringify(body) });
    if (!result.ok) { toast(result.data.error || "The debugger refused that command."); return; }
    await refreshDebug();
  }

  async function toggleBreakpoint(remove) {
    const file = activeFile();
    if (!file) { toast("Open a file first."); return; }
    const input = $("debugLine");
    const conditionInput = $("debugCondition");
    const line = Number(input.value);
    if (!Number.isInteger(line) || line < 1) { toast("Enter a line number."); input.focus(); return; }
    const condition = conditionInput ? conditionInput.value.trim() : "";
    const existing = ((debug.state && debug.state.breakpoints) || {})[file.path] || [];
    const lines = remove
      ? existing.filter((breakpoint) => breakpoint.line !== line)
      : existing.some((breakpoint) => breakpoint.line === line)
        ? existing.map((breakpoint) => breakpoint.line === line ? { line, condition } : breakpoint)
        : existing.concat([{ line, condition }]);
    const result = await api("/api/debug/breakpoints", {
      method: "POST",
      body: JSON.stringify({ path: file.path, lines }),
    });
    if (!result.ok) { toast(result.data.error || "Could not set the breakpoint."); return; }
    input.value = "";
    if (conditionInput) conditionInput.value = "";
    if (!result.data.applied) toast(`Breakpoint at ${file.path}:${line} is saved and applies when a session starts.`);
    await refreshDebug();
  }

  async function evaluateDebugExpression() {
    const input = $("debugEval");
    const expression = input.value.trim();
    if (!expression) return;
    if (!debugStopped()) { toast("Pause the program before evaluating an expression."); return; }
    const body = { expression };
    if (debug.frame != null) body.frameId = debug.frame;
    const result = await api("/api/debug/evaluate", { method: "POST", body: JSON.stringify(body) });
    if (!result.ok) { toast(result.data.error || "Could not evaluate that expression."); return; }
    debug.evals.push(`> ${expression}\n${result.data.result || "(no value)"}`);
    if (debug.evals.length > 40) debug.evals.shift();
    input.value = "";
    renderDebug();
  }

  function debugVarRows(reference, depth) {
    const variables = debug.variables.get(reference);
    if (!variables) return "";
    const rows = variables.map((variable, index) => {
      const expandable = Boolean(variable.reference) && depth < 3;
      const open = expandable && debug.expanded.has(`${reference}:${index}`);
      const toggle = expandable
        ? `<button type="button" class="debug-twisty" data-reference="${variable.reference}" data-key="${reference}:${index}" aria-expanded="${open}">${open ? "▾" : "▸"}</button>`
        : '<span class="debug-twisty empty"></span>';
      const children = open ? debugVarRows(variable.reference, depth + 1) : "";
      return `<div class="debug-var-row"><div class="debug-var">${toggle}<span class="debug-var-name">${escapeHtml(variable.name)}</span>` +
        `<span class="debug-var-value">${escapeHtml(variable.value)}</span>` +
        (variable.type ? `<span class="muted">${escapeHtml(variable.type)}</span>` : "") +
        `</div>${children ? `<div class="debug-children">${children}</div>` : ""}</div>`;
    });
    const more = variables.length >= 100 ? '<p class="pane-empty">Only the first 100 variables are shown.</p>' : "";
    return rows.join("") + more;
  }

  function renderDebug() {
    const status = $("debugStatusLine");
    if (!status) return;
    const state = debug.state;
    const running = Boolean(state && state.running);
    const stopped = state && state.stopped;
    if (!state) status.textContent = "Checking the debugger…";
    else if (!running) status.textContent = "No session. Open a program's source file and press Start.";
    else if (stopped) {
      status.textContent = `Paused (${stopped.reason || "stopped"})` +
        (stopped.description ? ` — ${stopped.description}` : "") +
        (state.adapter ? ` · ${state.adapter}` : "");
    } else if (state.terminated) status.textContent = `The target has exited${state.exited != null ? ` (${state.exited})` : ""}.`;
    else status.textContent = `Running${state.adapter ? ` · ${state.adapter}` : ""}${state.program ? ` · ${state.program}` : ""}`;

    const hint = $("debugHint");
    if (hint) {
      const missing = (debug.adapters || []).filter((adapter) => !adapter.installed);
      const installed = (debug.adapters || []).filter((adapter) => adapter.installed);
      if (debug.adapters && !installed.length) {
        hint.classList.remove("hidden");
        hint.innerHTML = "No debug adapter is installed. " +
          missing.map((adapter) => `<span class="debug-hint-row">${escapeHtml(adapter.id)}: ${escapeHtml(adapter.install)}</span>`).join("");
      } else {
        hint.classList.add("hidden");
      }
    }

    const breakpoints = (state && state.breakpoints) || {};
    const list = $("debugBreakpoints");
    if (list) {
      const rows = Object.keys(breakpoints).sort().flatMap((path) => {
        const items = Array.isArray(breakpoints[path]) ? breakpoints[path] : [];
        return items.map((breakpoint) =>
          `<button type="button" class="debug-breakpoint" data-path="${escapeHtml(path)}" data-line="${breakpoint.line}">` +
          `<span class="debug-dot"></span>${escapeHtml(path)}:${breakpoint.line}` +
          (breakpoint.condition ? `<span class="muted"> if ${escapeHtml(breakpoint.condition)}</span>` : "") +
          "</button>");
      });
      list.innerHTML = rows.length ? rows.join("") : '<p class="pane-empty">No breakpoints. Choose a line and press Breakpoint.</p>';
      list.querySelectorAll(".debug-breakpoint").forEach((row) => {
        row.addEventListener("click", () => {
          const path = row.dataset.path, line = Number(row.dataset.line);
          void (async () => {
            await openFile(path);
            if (line) focusLine(line, 1);
          })();
        });
      });
    }

    const frames = $("debugFrames");
    if (frames) {
      if (debug.langError) frames.innerHTML = `<p class="pane-error">${escapeHtml(debug.langError)}</p>`;
      else if (!debug.frames.length) frames.innerHTML = '<p class="pane-empty">No frames. Pause the target to read its call stack.</p>';
      else {
        frames.innerHTML = debug.frames.map((frame) =>
          `<button type="button" class="debug-frame${frame.id === debug.frame ? " active" : ""}" data-frame="${frame.id}">` +
          `<span class="debug-frame-name">${escapeHtml(frame.name || "frame")}</span>` +
          `<span class="muted">${escapeHtml((frame.path || "").split(/[\\/]/).pop() || "")}${frame.line ? `:${frame.line}` : ""}</span>` +
          "</button>").join("");
        frames.querySelectorAll(".debug-frame").forEach((row) => {
          row.addEventListener("click", () => void loadDebugScopes(Number(row.dataset.frame)));
        });
      }
    }

    const variables = $("debugVariables");
    if (variables) {
      if (!debug.scopes.length) variables.innerHTML = '<p class="pane-empty">No scopes. Pause the target to read its variables.</p>';
      else {
        variables.innerHTML = debug.scopes.map((scope) =>
          `<div class="debug-scope">${escapeHtml(scope.name)}${scope.expensive ? ' <span class="muted">(lazy)</span>' : ""}</div>` +
          (debug.variables.has(scope.reference)
            ? debugVarRows(scope.reference, 0)
            : `<button type="button" class="debug-scope-load" data-reference="${scope.reference}">${scope.expensive ? "Read this scope" : "Read"}</button>`)).join("");
        variables.querySelectorAll(".debug-scope-load").forEach((button) => {
          button.addEventListener("click", () => void loadDebugVariables(Number(button.dataset.reference)));
        });
        variables.querySelectorAll(".debug-twisty[data-reference]").forEach((button) => {
          button.addEventListener("click", () => {
            const key = button.dataset.key;
            const reference = Number(button.dataset.reference);
            if (debug.expanded.has(key)) { debug.expanded.delete(key); renderDebug(); return; }
            debug.expanded.add(key);
            if (!debug.variables.has(reference)) void loadDebugVariables(reference);
            else renderDebug();
          });
        });
      }
    }

    const consoleBox = $("debugConsole");
    if (consoleBox) {
      const atBottom = consoleBox.scrollTop + consoleBox.clientHeight >= consoleBox.scrollHeight - 4;
      const lines = ((state && state.console) || []).concat(debug.evals.flatMap((entry) => [entry, ""]));
      consoleBox.textContent = lines.length ? lines.join("\n") : "Nothing yet. The target's output appears here.";
      if (atBottom) consoleBox.scrollTop = consoleBox.scrollHeight;
    }
  }

  /* ---------- status bar ---------- */
  function buildStatusBar() {
    const bar = el("footer", "status-bar");
    bar.id = "statusBar";
    bar.innerHTML = [
      `<button type="button" class="status-item clickable" id="statusProjectBtn" title="Projects">${svg("layers")}<span id="statusProject">No project</span></button>`,
      `<button type="button" class="status-item clickable hidden" id="statusBranchBtn" title="Source control">${svg("branch")}<span id="statusBranch"></span></button>`,
      `<button type="button" class="status-item clickable" id="statusProblemsBtn" title="Problems">${svg("close")}<span id="statusProblems">0</span></button>`,
      `<span class="status-item" id="statusRunItem">${svg("play")}<span id="statusRun">idle</span></span>`,
      '<span class="status-spacer"></span>',
      `<span class="status-item" title="Router connection"><span class="dot" id="statusConnDot"></span><span id="statusConn">checking</span></span>`,
      `<span class="status-item" title="Model">${svg("cpu")}<span id="statusModel">auto</span></span>`,
      '<span class="status-item" id="statusPos">Ln 1, Col 1</span>',
      '<span class="status-item" id="statusIndent">Spaces: 2</span>',
      '<span class="status-item" id="statusLang">text</span>',
      '<span class="status-item" title="Encoding">UTF-8</span>',
    ].join("");
    $("app").appendChild(bar);

    $("statusProjectBtn").addEventListener("click", () => openActivity("projects"));
    $("statusBranchBtn").addEventListener("click", () => openActivity("scm"));
    $("statusProblemsBtn").addEventListener("click", () => selectBottomTab("problems"));
  }

  /* ---------- breadcrumbs, find bar, palette ---------- */
  function buildBreadcrumbs() {
    const main = document.querySelector(".main");
    const tabbar = main.querySelector(".tabbar");
    const crumbs = el("div", "breadcrumbs hidden");
    crumbs.id = "breadcrumbs";
    crumbs.setAttribute("aria-label", "File path");
    main.insertBefore(crumbs, tabbar.nextSibling);
  }

  function buildFindBar() {
    const view = $("editorView");
    const toolbar = view.querySelector(".editor-toolbar");
    const bar = el("div", "find-bar hidden");
    bar.id = "findBar";
    bar.innerHTML = '<input id="findInput" type="search" placeholder="Find in file" aria-label="Find in file" autocomplete="off">' +
      '<span class="find-count" id="findCount">0 of 0</span>' +
      `<button type="button" class="icon-btn" id="findPrev" title="Previous match (Shift+F3)" aria-label="Previous match">${svg("chevron")}</button>` +
      `<button type="button" class="icon-btn" id="findNext" title="Next match (F3)" aria-label="Next match">${svg("arrow")}</button>` +
      `<button type="button" class="icon-btn" id="findClose" title="Close (Esc)" aria-label="Close find">${svg("close")}</button>` +
      '<span class="find-sep" aria-hidden="true"></span>' +
      '<input id="replaceInput" type="search" placeholder="Replace with" aria-label="Replace with" autocomplete="off">' +
      '<button type="button" class="btn btn-quiet btn-find" id="replaceOne" title="Replace this match (Enter)">Replace</button>' +
      '<button type="button" class="btn btn-quiet btn-find" id="replaceAll" title="Replace every match (Shift+Enter)">All</button>';
    view.insertBefore(bar, toolbar.nextSibling);
    $("findPrev").addEventListener("click", () => jumpMatch(-1));
    $("findNext").addEventListener("click", () => jumpMatch(1));
    $("findClose").addEventListener("click", closeFind);
    $("findInput").addEventListener("input", () => runFind(true));
    $("findInput").addEventListener("keydown", (event) => {
      if (event.key === "Enter") { event.preventDefault(); jumpMatch(event.shiftKey ? -1 : 1); }
      if (event.key === "Escape") { event.preventDefault(); closeFind(); }
    });
    $("replaceOne").addEventListener("click", () => replaceCurrent());
    $("replaceAll").addEventListener("click", () => replaceAllMatches());
    $("replaceInput").addEventListener("keydown", (event) => {
      if (event.key === "Enter") {
        event.preventDefault();
        if (event.shiftKey) replaceAllMatches();
        else replaceCurrent();
      }
      if (event.key === "Escape") { event.preventDefault(); closeFind(); }
    });
  }

  function buildPalette() {
    const palette = el("div", "palette hidden");
    palette.id = "palette";
    palette.innerHTML = '<div class="palette-card" role="dialog" aria-modal="true" aria-label="Command palette">' +
      '<input id="paletteInput" type="text" placeholder="Type a command…" aria-label="Type a command" autocomplete="off">' +
      '<div class="palette-list" id="paletteList"></div></div>';
    document.body.appendChild(palette);
    palette.addEventListener("click", (event) => { if (event.target === palette) closePalette(); });
    $("paletteInput").addEventListener("input", () => renderPalette());
    $("paletteInput").addEventListener("keydown", (event) => {
      if (event.key === "ArrowDown") { event.preventDefault(); movePalette(1); }
      else if (event.key === "ArrowUp") { event.preventDefault(); movePalette(-1); }
      else if (event.key === "Enter") { event.preventDefault(); runPaletteCommand(); }
      else if (event.key === "Escape") { event.preventDefault(); closePalette(); }
    });
  }
  async function runSearch(query) {
    const results = $("searchResults"), meta = $("searchMeta");
    if (!state.workspace) { meta.textContent = "Open a folder first — search only reads inside it."; results.innerHTML = ""; return; }
    if (query.length < 2) { meta.textContent = "Type at least two characters."; results.innerHTML = ""; return; }
    const seq = ++IDE.searchSeq;
    meta.textContent = "Searching…";
    const result = await api(`/api/workspace/search?q=${encodeURIComponent(query)}`);
    if (seq !== IDE.searchSeq) return;
    if (!result.ok) { meta.textContent = result.data.error || "Search failed."; results.innerHTML = ""; return; }
    const matches = result.data.matches || [];
    const files = new Set(matches.map((m) => m.path)).size;
    meta.textContent = `${matches.length} match${matches.length === 1 ? "" : "es"} in ${files} file${files === 1 ? "" : "s"} · ${result.data.scanned} scanned${result.data.truncated ? " (truncated)" : ""}`;
    results.innerHTML = "";
    if (!matches.length) { results.innerHTML = '<p class="empty-note">No matches.</p>'; return; }
    const groups = new Map();
    matches.forEach((m) => { if (!groups.has(m.path)) groups.set(m.path, []); groups.get(m.path).push(m); });
    groups.forEach((hits, path) => {
      const group = el("div", "search-file");
      const head = el("button", "search-file-head", `${svg("file")}<span>${escapeHtml(basename(path))}</span><span class="hits">${hits.length}</span>`);
      head.type = "button"; head.title = path;
      head.addEventListener("click", () => void revealHit(hits[0]));
      group.appendChild(head);
      hits.slice(0, 20).forEach((hit) => {
        const row = el("button", "search-hit", `<span class="ln">${hit.line}</span><span class="snippet">${escapeHtml(hit.text)}</span>`);
        row.type = "button";
        row.title = `${path}:${hit.line} — ${hit.text}`;
        row.addEventListener("click", () => void revealHit(hit));
        group.appendChild(row);
      });
      results.appendChild(group);
    });
  }

  async function revealHit(hit) {
    await openFile(hit.path);
    focusLine(hit.line, hit.column);
  }

  async function refreshScm() {
    const box = $("scmBody");
    if (!box) return;
    ensureScmSelectionLoaded();
    const commitBox = $("scmCommitBox");
    const branchBar = $("scmBranchBar");
    const syncBar = $("scmSync");
    IDE.diffKey = null;
    IDE.scmHistory = false;
    if (!state.workspace) {
      box.innerHTML = '<p class="empty-note">Open a folder to check its Git state.</p>';
      setBranchStatus(null);
      if (commitBox) commitBox.classList.add("hidden");
      if (branchBar) branchBar.classList.add("hidden");
      if (syncBar) syncBar.classList.add("hidden");
      return;
    }
    box.innerHTML = '<p class="empty-note">Reading git status…</p>';
    const result = await api("/api/workspace/vcs");
    if (!result.ok) {
      box.innerHTML = `<p class="empty-note">${escapeHtml(result.data.error || "Could not read git status.")}</p>`;
      return;
    }
    IDE.vcs = result.data;
    if (!result.data.available) {
      box.innerHTML = `<p class="empty-note">${escapeHtml(result.data.message || "This folder is not a Git repository.")}</p>`;
      setBranchStatus(null);
      if (commitBox) commitBox.classList.add("hidden");
      if (branchBar) branchBar.classList.add("hidden");
      if (syncBar) syncBar.classList.add("hidden");
      return;
    }
    if (commitBox) commitBox.classList.remove("hidden");
    if (branchBar) branchBar.classList.remove("hidden");
    if (syncBar) syncBar.classList.remove("hidden");
    if ($("scmBranchName")) { $("scmBranchName").textContent = result.data.branch || "detached"; $("scmBranchName").title = result.data.branch || "detached"; }
    if ($("scmBranchMeta")) {
      const ahead = Number(result.data.ahead || 0);
      const behind = Number(result.data.behind || 0);
      $("scmBranchMeta").textContent = `${ahead ? `↑${ahead}` : ""}${behind ? ` ↓${behind}` : ""}`.trim();
    }
    setBranchStatus(result.data.branch);
    const changes = result.data.changes || [];
    if (!changes.length) {
      // Nothing is left to move, so any remembered selection is stale.
      IDE.scmSelection = new Map();
      scmSaveSelection();
      refreshScmSelectionBar();
      box.innerHTML = '<p class="empty-note">Working tree clean.</p>';
      setScmHint(IDE.scmSanityText || "");
      autoCheckRepoSanity();
      return;
    }
    box.innerHTML = "";
    const conflicted = changes.filter((c) => c.conflicted);
    const staged = changes.filter((c) => c.staged && !c.conflicted);
    const untracked = changes.filter((c) => !c.staged && !c.conflicted && c.untracked);
    const unstaged = changes.filter((c) => !c.staged && !c.conflicted && !c.untracked);
    appendScmGroup(box, "Merge conflicts", conflicted, "conflict");
    appendScmGroup(box, "Staged", staged, "staged");
    appendScmGroup(box, "Changes", unstaged, "work");
    appendScmGroup(box, "Untracked", untracked, "work");
    setScmHint(staged.length ? `${staged.length} staged · commit when ready` : IDE.scmSanityText || "");
    refreshScmSelectionBar();
    autoCheckRepoSanity();
  }

  function setScmHint(text) {
    if ($("scmHint")) $("scmHint").textContent = text;
  }

  function setScmRemoteState(text) {
    if ($("scmSyncState")) $("scmSyncState").textContent = text;
  }

  /* Fetch, pull and push are the only SCM operations that leave this machine.
     Pull is fast-forward only on the server side, so the confirm says what it
     will not do: merge, rebase, or overwrite local commits. */
  async function gitRemote(kind) {
    const labels = { fetch: "Fetch", pull: "Pull", push: "Push" };
    const label = labels[kind] || kind;
    if (!IDE.vcs || !IDE.vcs.available) { toast("Open a Git repository first."); return; }
    if (kind === "pull" && !window.confirm("Pull the current branch?\n\nOnly a fast-forward is applied; local commits are never merged or overwritten.")) return;
    const buttons = ["scmFetch", "scmPull", "scmPush"].map((id) => $(id)).filter(Boolean);
    buttons.forEach((button) => { button.disabled = true; });
    setScmRemoteState(`${label}…`);
    try {
      const result = await api(`/api/workspace/git/${kind}`, {
        method: "POST",
        body: JSON.stringify({}),
        confirmApproval: true,
      });
      if (!result.ok) {
        const message = result.data.error || `${label} failed.`;
        setScmRemoteState(message);
        toast(message);
        return;
      }
      const data = result.data;
      const where = data.upstream || data.remote || "";
      const message = kind === "fetch" ? `Fetched ${data.remote}`
        : kind === "pull" ? `Pulled ${data.branch}${where ? ` from ${where}` : ""}`
        : `Pushed ${data.branch}${where ? ` to ${where}` : ""}`;
      toast(message);
      const summary = (data.summary || []).filter((line) => !line.startsWith("From "));
      setScmRemoteState(summary.length ? summary[summary.length - 1] : message);
      await refreshScm();
      if (kind === "pull") setScmRemoteState(`${message} — reload an open file to see the changes`);
    } finally {
      buttons.forEach((button) => { button.disabled = false; });
    }
  }

  function scmAction(glyph, title, run) {
    const button = el("button", "scm-act", escapeHtml(glyph));
    button.type = "button";
    button.title = title;
    button.setAttribute("aria-label", title);
    button.addEventListener("click", (event) => { event.stopPropagation(); void run(); });
    return button;
  }

  function appendScmGroup(box, label, changes, group) {
    if (!changes.length) return;
    box.appendChild(el("div", "scm-group-label", `${label} <span class="count">${changes.length}</span>`));
    changes.forEach((change) => {
      const code = change.code === "?" ? "U" : change.code.replace(/\./g, "") || "M";
      const cls = change.conflicted ? " conflict"
        : code === "D" ? " del"
        : (code === "?" || code === "A" || change.untracked) ? " add" : "";
      const row = el("div", "scm-item");
      const open = el("button", "scm-open", `<span class="code${cls}">${escapeHtml(code)}</span><span class="path">${escapeHtml(change.path)}</span>`);
      open.type = "button";
      open.title = `${change.path} — show its diff`;
      open.addEventListener("click", () => { void toggleScmDiff(change, row); });
      row.appendChild(open);
      const actions = el("div", "scm-actions");
      if (change.staged) {
        actions.appendChild(scmAction("−", `Unstage ${change.path}`, () => scmMutate("/api/workspace/git/unstage", { paths: [change.path] }, `Unstaged ${change.path}`)));
      } else {
        actions.appendChild(scmAction("+", `Stage ${change.path}`, () => scmMutate("/api/workspace/git/stage", { paths: [change.path] }, `Staged ${change.path}`)));
      }
      actions.appendChild(scmAction("↺", `Discard changes to ${change.path}`, async () => {
        if (!window.confirm(`Discard the changes to ${change.path}?\n\nThis cannot be undone.`)) return;
        await scmMutate("/api/workspace/git/discard", { paths: [change.path] }, `Discarded ${change.path}`);
      }));
      row.appendChild(actions);
      box.appendChild(row);
    });
  }

  /* Remotes are repository configuration, not history: adding or removing one
     never touches a file or a commit, so the confirm only says what goes away. */
  async function showRemotes() {
    const form = $("scmRemoteForm");
    const list = $("scmRemoteList");
    if (!form || !list) return;
    form.classList.toggle("hidden");
    list.classList.toggle("hidden");
    if (form.classList.contains("hidden")) { setRemoteEditing(""); return; }
    $("scmRemoteName").focus();
    await loadRemotes();
  }

  /* A worktree is a second checkout of the same repository on its own branch, in
     its own folder, so two pieces of work can proceed without touching the same
     files. A new one lands next to the repository, never inside it. */
  function setWorktreesOpen(open) {
    $("scmWorktreeForm").classList.toggle("hidden", !open);
    $("scmWorktreeList").classList.toggle("hidden", !open);
    if (open) void loadWorktrees();
  }

  async function loadWorktrees() {
    const list = $("scmWorktreeList");
    if (!list) return;
    if (!state.workspace) {
      list.innerHTML = '<p class="empty-note">Open a folder first.</p>';
      return;
    }
    list.innerHTML = '<p class="empty-note">Reading worktrees…</p>';
    const result = await api("/api/workspace/git/worktrees");
    if (!result.ok) {
      list.innerHTML = `<p class="empty-note">${escapeHtml(result.data.error || "Could not read the worktrees.")}</p>`;
      return;
    }
    const worktrees = Array.isArray(result.data.worktrees) ? result.data.worktrees : [];
    if (!worktrees.length) {
      list.innerHTML = '<p class="empty-note">No worktrees. Name a branch above to create one.</p>';
      return;
    }
    list.innerHTML = "";
    worktrees.forEach((tree, index) => {
      const row = el("div", "scm-remote-row");
      row.appendChild(el("span", "scm-remote-name", tree.branch || (tree.bare ? "(bare)" : "(detached)")));
      const path = el("span", "scm-remote-url", tree.path || "");
      path.title = tree.path || "";
      path.title = tree.path || "";
      row.appendChild(path);
      if (index > 0 && tree.path) {
        const remove = el("button", "tiny-toggle", "Remove");
        remove.type = "button";
        remove.title = `Remove the worktree at ${tree.path}`;
        remove.addEventListener("click", () => void removeWorktree(tree.path));
        row.appendChild(remove);
      }
      list.appendChild(row);
    });
  }

  async function createWorktree() {
    const input = $("scmWorktreeBranch");
    const branch = (input.value || "").trim();
    if (!branch) { toast("Name the branch first."); input.focus(); return; }
    const result = await api("/api/workspace/git/worktrees/add", {
      method: "POST",
      body: JSON.stringify({ branch, approve: true }),
      confirmApproval: true,
    });
    if (!result.ok) { toast(result.data.error || "Could not create the worktree."); return; }
    input.value = "";
    toast(`Worktree on ${branch} at ${result.data.path}`);
    await loadWorktrees();
  }

  async function removeWorktree(path) {
    const result = await api("/api/workspace/git/worktrees/remove", {
      method: "POST",
      body: JSON.stringify({ path, approve: true }),
      confirmApproval: true,
    });
    if (!result.ok) { toast(result.data.error || "Could not remove the worktree."); return; }
    toast(`Removed ${path}`);
    await loadWorktrees();
  }

  async function loadRemotes() {
    const list = $("scmRemoteList");
    if (!list) return;
    if (!state.workspace) {
      list.innerHTML = '<p class="empty-note">Open a folder first.</p>';
      return;
    }
    list.innerHTML = '<p class="empty-note">Reading remotes…</p>';
    const result = await api("/api/workspace/git/remotes");
    if (!result.ok) {
      list.innerHTML = `<p class="empty-note">${escapeHtml(result.data.error || "Could not read the remotes.")}</p>`;
      return;
    }
    const remotes = Array.isArray(result.data.remotes) ? result.data.remotes : [];
    if (!remotes.length) {
      list.innerHTML = '<p class="empty-note">No remotes yet. Add one above.</p>';
      return;
    }
    list.innerHTML = "";
    remotes.forEach((remote) => {
      const row = el("div", "scm-remote-row");
      row.appendChild(el("span", "scm-remote-name", remote.name || ""));
      const url = el("span", "scm-remote-url", remote.url || "");
      url.title = remote.url || "";
      if (remote.pushUrl && remote.pushUrl !== remote.url) {
        url.title = `Fetches from ${remote.url}\nPushes to ${remote.pushUrl}`;
      }
      row.appendChild(url);
      const edit = el("button", "tiny-toggle", "Edit");
      edit.type = "button";
      edit.title = `Change the URL of ${remote.name}`;
      edit.addEventListener("click", () => {
        $("scmRemoteName").value = remote.name || "";
        $("scmRemoteUrl").value = remote.url || "";
        setRemoteEditing(remote.name || "");
        $("scmRemoteUrl").focus();
      });
      row.appendChild(edit);
      const remove = el("button", "tiny-toggle", "Remove");
      remove.type = "button";
      remove.title = `Remove the remote ${remote.name}`;
      remove.addEventListener("click", () => void removeRemote(remote.name));
      row.appendChild(remove);
      list.appendChild(row);
    });
  }

  /* Editing fills the same two fields, so one button covers both: while a row's
     name still matches the edited remote the form saves its URL instead. */
  function setRemoteEditing(name) {
    IDE.remoteEditing = name || "";
    const button = $("scmRemoteAdd");
    if (!button) return;
    button.textContent = IDE.remoteEditing ? "Save URL" : "Add";
    button.title = IDE.remoteEditing ? `Save the new URL for ${IDE.remoteEditing}` : "Add this remote";
  }

  async function addRemote() {
    const name = ($("scmRemoteName").value || "").trim();
    const url = ($("scmRemoteUrl").value || "").trim();
    if (!name) { toast("Name the remote first."); return; }
    if (!url) { toast("Paste the remote URL."); return; }
    const editing = Boolean(IDE.remoteEditing) && IDE.remoteEditing === name;
    const result = await api(
      editing ? "/api/workspace/git/remotes/set-url" : "/api/workspace/git/remotes/add",
      {
        method: "POST",
        body: JSON.stringify({ name, url, approve: true }),
        confirmApproval: true,
      },
    );
    if (!result.ok) {
      toast(result.data.error || (editing ? "Could not change the remote URL." : "Could not add the remote."));
      return;
    }
    $("scmRemoteName").value = "";
    $("scmRemoteUrl").value = "";
    setRemoteEditing("");
    toast(editing ? `Changed ${name} to ${url}` : `Added ${name}`);
    await loadRemotes();
    await refreshScm();
  }

  async function removeRemote(name) {
    if (!name) return;
    if (!window.confirm(`Remove the remote "${name}"?\n\nNo file or commit is touched; only the saved URL goes away.`)) return;
    const result = await api("/api/workspace/git/remotes/remove", {
      method: "POST",
      body: JSON.stringify({ name, approve: true }),
      confirmApproval: true,
    });
    if (!result.ok) {
      toast(result.data.error || "Could not remove the remote.");
      return;
    }
    if (IDE.remoteEditing === name) {
      $("scmRemoteName").value = "";
      $("scmRemoteUrl").value = "";
      setRemoteEditing("");
    }
    toast(`Removed ${name}`);
    await loadRemotes();
    await refreshScm();
  }

  async function scmMutate(path, body, successMessage) {
    const result = await api(path, { method: "POST", body: JSON.stringify(body), confirmApproval: true });
    if (!result.ok) {
      toast(result.data.error || "Git operation failed.");
      return;
    }
    toast(successMessage);
    await refreshScm();
  }

  async function mergeScm() {
    const input = $("scmMergeInput");
    const branch = input ? input.value.trim() : "";
    if (!branch) { toast("Name the branch to merge in."); return; }
    if (!window.confirm(`Merge "${branch}" into the current branch?\n\nThe working tree must be clean. A conflict is left in place for you to resolve, and Abort merge puts it back.`)) return;
    const result = await api("/api/workspace/git/merge", {
      method: "POST",
      body: JSON.stringify({ branch, approve: true }),
      confirmApproval: true,
    });
    await refreshScm();
    if (input) input.value = "";
    if (!result.ok) {
      const conflicted = Array.isArray(result.data && result.data.conflicted) ? result.data.conflicted : [];
      toast(conflicted.length
        ? `Merge stopped: ${conflicted.length} conflicted file(s) — ${conflicted.slice(0, 3).join(", ")}${conflicted.length > 3 ? "…" : ""}`
        : (result.data.error || "Merge failed."));
      return;
    }
    const data = result.data || {};
    $("scmMergeForm").classList.add("hidden");
    toast(`Merged ${data.branch} into ${data.current}${data.fastForward ? " (fast-forward)" : ""}`);
  }

  async function abortMergeScm() {
    if (!window.confirm("Abort the merge in progress and put the branch back as it was?")) return;
    const result = await api("/api/workspace/git/merge/abort", {
      method: "POST",
      body: JSON.stringify({ approve: true }),
      confirmApproval: true,
    });
    await refreshScm();
    toast(result.ok ? "Merge aborted." : (result.data.error || "Could not abort the merge."));
  }

  async function rebaseScm() {
    const input = $("scmRebaseInput");
    const branch = input ? input.value.trim() : "";
    if (!branch) { toast("Name the branch to rebase onto."); return; }
    if (!window.confirm(`Replay this branch's commits on top of "${branch}"?\n\nThis rewrites local history. The working tree must be clean, a conflict is left in place for you to resolve, and Abort rebase puts the branch back.`)) return;
    const result = await api("/api/workspace/git/rebase", {
      method: "POST",
      body: JSON.stringify({ branch, approve: true }),
      confirmApproval: true,
    });
    await refreshScm();
    if (input) input.value = "";
    if (!result.ok) {
      const conflicted = Array.isArray(result.data && result.data.conflicted) ? result.data.conflicted : [];
      toast(conflicted.length
        ? `Rebase stopped: ${conflicted.length} conflicted file(s) — ${conflicted.slice(0, 3).join(", ")}${conflicted.length > 3 ? "…" : ""}`
        : (result.data.error || "Rebase failed."));
      return;
    }
    const data = result.data || {};
    $("scmRebaseForm").classList.add("hidden");
    toast(`Rebased ${data.current} onto ${data.branch}`);
  }

  async function abortRebaseScm() {
    if (!window.confirm("Abort the rebase in progress and put the branch back where it started?")) return;
    const result = await api("/api/workspace/git/rebase/abort", {
      method: "POST",
      body: JSON.stringify({ approve: true }),
      confirmApproval: true,
    });
    await refreshScm();
    toast(result.ok ? "Rebase aborted." : (result.data.error || "Could not abort the rebase."));
  }

  async function continueRebaseScm() {
    if (!window.confirm("Continue the rebase with the conflicts you resolved and staged?")) return;
    const result = await api("/api/workspace/git/rebase/continue", {
      method: "POST",
      body: JSON.stringify({ approve: true }),
      confirmApproval: true,
    });
    await refreshScm();
    if (!result.ok) {
      toast(result.data.error || "Could not continue the rebase.");
      return;
    }
    const data = result.data || {};
    $("scmRebaseForm").classList.add("hidden");
    toast(`Rebase finished on ${data.branch}`);
  }

  async function skipRebaseScm() {
    if (!window.confirm("Skip the commit being replayed and continue with the next one?\n\nThat commit's changes are dropped from this branch. Resolve and Continue instead if you want to keep them.")) return;
    const result = await api("/api/workspace/git/rebase/skip", {
      method: "POST",
      body: JSON.stringify({ approve: true }),
      confirmApproval: true,
    });
    await refreshScm();
    if (!result.ok) {
      const conflicted = Array.isArray(result.data && result.data.conflicted) ? result.data.conflicted : [];
      toast(conflicted.length
        ? `Rebase stopped again: ${conflicted.length} conflicted file(s) — ${conflicted.slice(0, 3).join(", ")}${conflicted.length > 3 ? "…" : ""}`
        : (result.data.error || "Could not skip the commit."));
      return;
    }
    const data = result.data || {};
    $("scmRebaseForm").classList.add("hidden");
    toast(data.dropped ? `Skipped ${data.dropped}` : "Commit skipped; the rebase finished.");
  }

  /// A changed line inside a hunk is clickable: selecting it builds the index
  /// list the server turns into a patch of just those lines.
  function scmHunkLineHtml(line, changeIndex) {
    const cls = line.startsWith("+") ? "add" : line.startsWith("-") ? "del" : "";
    if (!cls) return scmDiffLineHtml(line);
    return `<span class="${cls} pickable" data-change="${changeIndex}" title="Click, or focus and press Space, to select this line">${escapeHtml(line)}</span>`;
  }

  function toggleScmLine(span) {
    const selected = span.classList.toggle("selected");
    span.setAttribute("aria-pressed", String(selected));
  }

  function setScmHunkSelection(picks, selected) {
    picks.forEach((span) => {
      span.classList.toggle("selected", selected);
      span.setAttribute("aria-pressed", String(selected));
    });
  }

  /* A staging selection spans the hunks of any number of files. It lives in a
     map keyed by direction and path rather than in the DOM, so switching diffs and
     re-rendering keep it, and each entry knows which way it will move. */
  function scmKey(path, staged) {
    return `${staged ? "staged:" : "work:"}${path}`;
  }

  function scmEntryIfAny(path, staged) {
    return IDE.scmSelection ? IDE.scmSelection.get(scmKey(path, staged)) || null : null;
  }

  function scmEntry(path, staged) {
    const key = scmKey(path, staged);
    let entry = IDE.scmSelection.get(key);
    if (!entry) { entry = { path, staged, hunks: new Map() }; IDE.scmSelection.set(key, entry); }
    return entry;
  }

  function scmSelected(path, staged, hunk) {
    const entry = scmEntryIfAny(path, staged);
    return (entry && entry.hunks.get(hunk)) || new Set();
  }

  function scmRemember(path, staged, hunk, lines) {
    if (!IDE.scmSelection) IDE.scmSelection = new Map();
    const key = scmKey(path, staged);
    if (!lines.size && !IDE.scmSelection.has(key)) return;
    const entry = scmEntry(path, staged);
    if (lines.size) entry.hunks.set(hunk, lines); else entry.hunks.delete(hunk);
    if (!entry.hunks.size) IDE.scmSelection.delete(key);
    scmSaveSelection();
  }

  function scmFileCount(path, staged) {
    const entry = scmEntryIfAny(path, staged);
    if (!entry) return 0;
    let total = 0;
    entry.hunks.forEach((lines) => { total += lines.size; });
    return total;
  }

  function scmTotals() {
    const totals = { lines: 0, files: 0 };
    if (!IDE.scmSelection) return totals;
    IDE.scmSelection.forEach((entry) => {
      let count = 0;
      entry.hunks.forEach((lines) => { count += lines.size; });
      if (!count) return;
      totals.lines += count;
      totals.files += 1;
    });
    return totals;
  }

  /* The selection survives a reload: it is per workspace, so two folders open in
     turn do not inherit each other's picks. Storage failures (private mode) are
     silent, because losing the picks is survivable and blocking the UI is not. */
  function scmStorageKey() {
    const workspace = state.workspace && (state.workspace.path || state.workspace.root || state.workspace.name);
    return workspace ? `freeai-scm-selection:${workspace}` : "";
  }

  function scmSaveSelection() {
    const key = scmStorageKey();
    if (!key) return;
    const entries = [];
    if (IDE.scmSelection) {
      IDE.scmSelection.forEach((entry) => {
        if (!entry.hunks.size) return;
        entries.push({
          path: entry.path,
          staged: Boolean(entry.staged),
          hunks: Array.from(entry.hunks.entries()).map(([hunk, lines]) => [hunk, Array.from(lines)]),
        });
      });
    }
    try {
      if (!entries.length) localStorage.removeItem(key);
      else localStorage.setItem(key, JSON.stringify(entries));
    } catch { /* private mode */ }
  }

  function scmLoadSelection() {
    const key = scmStorageKey();
    IDE.scmSelection = new Map();
    if (!key) return;
    let stored = null;
    try { stored = localStorage.getItem(key); } catch { stored = null; }
    if (!stored) return;
    let entries = [];
    try { entries = JSON.parse(stored); } catch { entries = []; }
    (Array.isArray(entries) ? entries : []).forEach((entry) => {
      if (!entry || typeof entry.path !== "string" || !Array.isArray(entry.hunks)) return;
      const staged = Boolean(entry.staged);
      const hunks = new Map();
      entry.hunks.forEach((pair) => {
        if (!Array.isArray(pair) || pair.length !== 2) return;
        const hunk = Number(pair[0]);
        const lines = Array.isArray(pair[1])
          ? pair[1].map(Number).filter((line) => Number.isInteger(line) && line >= 0)
          : [];
        if (Number.isInteger(hunk) && hunk >= 0 && lines.length) hunks.set(hunk, new Set(lines));
      });
      if (hunks.size) IDE.scmSelection.set(scmKey(entry.path, staged), { path: entry.path, staged, hunks });
    });
  }

  function ensureScmSelectionLoaded() {
    const key = scmStorageKey();
    if (IDE.scmLoadedKey === key) return;
    IDE.scmLoadedKey = key;
    scmLoadSelection();
  }

  function refreshScmSelectionBar() {
    const bar = $("scmSelectionBar");
    const summary = $("scmSelectionSummary");
    if (!bar || !summary) return;
    const totals = scmTotals();
    summary.textContent = totals.lines
      ? `${totals.lines} line${totals.lines === 1 ? "" : "s"} selected in ${totals.files} file${totals.files === 1 ? "" : "s"}`
      : "Nothing selected";
    bar.classList.toggle("hidden", !totals.lines);
  }

  /* Apply stored selections hunk by hunk, later hunks first within a file:
     staging hunk N takes it out of the diff, which leaves the indexes of earlier
     hunks alone, so the list built before the first request stays valid. Each
     entry carries its own direction, so a mixed batch is still correct. */
  async function scmApplyEntries(entries) {
    let moved = 0;
    let failure = "";
    const directions = { staged: 0, work: 0 };
    for (const entry of entries) {
      if (!entry.hunks.size) continue;
      directions[entry.staged ? "staged" : "work"] += 1;
      const hunks = Array.from(entry.hunks.keys()).sort((a, b) => b - a);
      const endpoint = entry.staged ? "/api/workspace/git/unstage-hunk" : "/api/workspace/git/stage-hunk";
      for (const hunk of hunks) {
        const lines = Array.from(entry.hunks.get(hunk) || []).sort((a, b) => a - b);
        if (!lines.length) continue;
        const result = await api(endpoint, {
          method: "POST",
          body: JSON.stringify({ path: entry.path, hunk, lines, approve: true }),
          confirmApproval: true,
        });
        if (!result.ok) {
          failure = `${entry.path} hunk ${hunk + 1}: ${result.data.error || "could not move those lines"}`;
          break;
        }
        moved += result.data.lines || lines.length;
      }
      IDE.scmSelection.delete(scmKey(entry.path, entry.staged));
      scmSaveSelection();
      if (failure) break;
    }
    refreshScmSelectionBar();
    if (failure) {
      toast(failure);
    } else {
      const verb = directions.staged && directions.work ? "moved" : directions.staged ? "unstaged" : "staged";
      const where = entries.length > 1 ? `${entries.length} files` : entries[0].path;
      toast(moved
        ? `${moved} line${moved === 1 ? "" : "s"} ${verb} in ${where}`
        : "Nothing moved.");
    }
    await refreshScm();
  }

  async function scmApplyFileSelection(change) {
    const entry = scmEntryIfAny(change.path, change.staged);
    if (!entry || !entry.hunks.size) { toast("Select changed lines first."); return; }
    await scmApplyEntries([entry]);
  }

  async function scmApplyEverything() {
    if (!IDE.scmSelection || !IDE.scmSelection.size) { toast("Select changed lines first."); return; }
    await scmApplyEntries(Array.from(IDE.scmSelection.values()));
  }

  function scmClearEverything() {
    IDE.scmSelection = new Map();
    scmSaveSelection();
    document.querySelectorAll(".scm-hunk-body span.pickable.selected").forEach((span) => {
      span.classList.remove("selected");
      span.setAttribute("aria-pressed", "false");
    });
    document.querySelectorAll(".scm-hunk-count").forEach((node) => {
      node.textContent = `0 of ${node.dataset.total || 0} selected`;
    });
    document.querySelectorAll(".scm-select-summary").forEach((node) => { node.textContent = "Nothing selected"; });
    refreshScmSelectionBar();
  }

  async function scmHunkLines(change, index, lines) {
    const endpoint = change.staged ? "/api/workspace/git/unstage-hunk" : "/api/workspace/git/stage-hunk";
    const result = await api(endpoint, {
      method: "POST",
      body: JSON.stringify({ path: change.path, hunk: index, lines }),
      confirmApproval: true,
    });
    if (!result.ok) {
      toast(result.data.error || "Could not move those lines.");
      return;
    }
    // The stored change indexes of the hunk just moved are stale.
    scmRemember(change.path, change.staged, index, new Set());
    const moved = result.data.lines || lines.length;
    toast(`${moved} line${moved === 1 ? "" : "s"} ${change.staged ? "unstaged" : "staged"} in ${change.path}`);
    await refreshScm();
  }

  function scmDiffLineHtml(line) {
    const cls = line.startsWith("@@") ? "hunk"
      : line.startsWith("+++") || line.startsWith("---") || line.startsWith("diff ") || line.startsWith("index ") || line.startsWith("new file") ? "meta"
      : line.startsWith("+") ? "add"
      : line.startsWith("-") ? "del" : "";
    return `<span class="${cls}">${escapeHtml(line)}</span>`;
  }

  function splitScmDiff(text) {
    const preamble = [];
    const hunks = [];
    let current = null;
    text.split("\n").forEach((line) => {
      if (line.startsWith("@@ ")) {
        if (current) hunks.push(current);
        current = [line];
      } else if (current) {
        current.push(line);
      } else {
        preamble.push(line);
      }
    });
    if (current) hunks.push(current);
    return { preamble, hunks };
  }

  function renderScmDiff(box, text, change, truncated) {
    const { preamble, hunks } = splitScmDiff(text);
    if (!hunks.length) {
      const body = el("pre", "scm-diff-body");
      body.innerHTML = text.split("\n").slice(0, 400).map(scmDiffLineHtml).join("\n") +
        (truncated ? '\n<span class="meta">… diff truncated …</span>' : "");
      box.appendChild(body);
      return;
    }
    if (preamble.length) {
      const head = el("pre", "scm-diff-body");
      head.innerHTML = preamble.filter((line) => line !== "").map(scmDiffLineHtml).join("\n");
      box.appendChild(head);
    }
    const refreshers = [];
    const selectBar = el("div", "scm-select-bar");
    const summary = el("span", "scm-select-summary", "Nothing selected");
    summary.setAttribute("aria-live", "polite");
    const applyAll = el("button", "tiny-toggle primary", change.staged ? "Unstage all selected" : "Stage all selected");
    applyAll.type = "button";
    applyAll.title = `Move every selected line of ${change.path}, hunk by hunk`;
    const clearAll = el("button", "tiny-toggle", "Clear selection");
    clearAll.type = "button";
    const refreshBar = () => {
      const total = scmFileCount(change.path, change.staged);
      summary.textContent = total ? `${total} line${total === 1 ? "" : "s"} selected` : "Nothing selected";
      applyAll.disabled = !total;
      clearAll.disabled = !total;
      refreshScmSelectionBar();
    };
    applyAll.addEventListener("click", () => void scmApplyFileSelection(change));
    clearAll.addEventListener("click", () => {
      if (IDE.scmSelection) IDE.scmSelection.delete(scmKey(change.path, change.staged));
      scmSaveSelection();
      box.querySelectorAll(".scm-hunk-body span.pickable.selected").forEach((span) => {
        span.classList.remove("selected");
        span.setAttribute("aria-pressed", "false");
      });
      refreshers.forEach((refresh) => refresh());
      refreshBar();
    });
    selectBar.append(summary, applyAll, clearAll);
    box.appendChild(selectBar);
    hunks.forEach((lines, index) => {
      const hunk = el("div", "scm-hunk");
      const head = el("div", "scm-hunk-head");
      head.appendChild(el("span", "hunk-index", `Hunk ${index + 1}`));
      const action = el("button", "tiny-toggle", change.staged ? "Unstage hunk" : "Stage hunk");
      action.type = "button";
      action.title = `${change.staged ? "Unstage" : "Stage"} only this hunk of ${change.path}`;
      action.addEventListener("click", () => { void scmHunk(change, index); });
      head.appendChild(action);
      hunk.appendChild(head);
      const body = el("pre", "scm-hunk-body");
      let changeIndex = 0;
      body.innerHTML = lines.map((line) => {
        if (line.startsWith("+") || line.startsWith("-")) {
          const html = scmHunkLineHtml(line, changeIndex);
          changeIndex += 1;
          return html;
        }
        return scmDiffLineHtml(line);
      }).join("\n");
      // Changed lines are focus targets: the hunk is one tab stop, arrows move
      // between the lines, and Space or Enter toggles the one under the caret.
      const picks = Array.from(body.querySelectorAll("span.pickable"));
      picks.forEach((span, index) => {
        span.tabIndex = index === 0 ? 0 : -1;
        span.setAttribute("role", "button");
        span.setAttribute("aria-pressed", "false");
      });
      // A polite live region: the count is the only thing that says how much of
      // the hunk is picked, and the outline alone cannot be heard.
      const count = el("span", "scm-hunk-count", `0 of ${picks.length} selected`);
      count.dataset.total = String(picks.length);
      count.setAttribute("aria-live", "polite");
      const refreshCount = () => {
        const picked = picks.filter((span) => span.classList.contains("selected")).length;
        count.textContent = `${picked} of ${picks.length} selected`;
      };
      // Re-apply what this file already had selected, so leaving a diff and
      // coming back does not lose the work.
      const stored = scmSelected(change.path, change.staged, index);
      picks.forEach((span) => {
        if (stored.has(Number(span.dataset.change))) {
          span.classList.add("selected");
          span.setAttribute("aria-pressed", "true");
        }
      });
      const syncSelection = () => {
        scmRemember(change.path, change.staged, index, new Set(
          picks.filter((span) => span.classList.contains("selected")).map((span) => Number(span.dataset.change)),
        ));
        refreshCount();
        refreshBar();
        refreshScmSelectionBar();
      };
      refreshers.push(refreshCount);
      refreshCount();
      const focusPick = (index) => {
        if (!picks.length) return;
        const at = Math.max(0, Math.min(picks.length - 1, index));
        picks.forEach((span, i) => { span.tabIndex = i === at ? 0 : -1; });
        picks[at].focus();
      };
      body.addEventListener("click", (event) => {
        const line = event.target.closest("span.pickable");
        if (!line) return;
        toggleScmLine(line);
        syncSelection();
        focusPick(picks.indexOf(line));
      });
      body.addEventListener("keydown", (event) => {
        const line = event.target.closest("span.pickable");
        if (!line) return;
        if (event.key === " " || event.key === "Enter") {
          event.preventDefault();
          toggleScmLine(line);
          syncSelection();
          return;
        }
        // A selects every changed line of this hunk, Escape clears it, so a
        // whole hunk moves without clicking each line.
        if (event.key === "a" || event.key === "A" || event.key === "Escape") {
          event.preventDefault();
          setScmHunkSelection(picks, event.key !== "Escape");
          syncSelection();
          return;
        }
        if (event.key === "ArrowDown" || event.key === "ArrowUp") {
          event.preventDefault();
          focusPick(picks.indexOf(line) + (event.key === "ArrowDown" ? 1 : -1));
          return;
        }
        if (event.key === "Home" || event.key === "End") {
          event.preventDefault();
          focusPick(event.key === "Home" ? 0 : picks.length - 1);
        }
      });
      hunk.appendChild(body);
      const picked = el("button", "tiny-toggle", change.staged ? "Unstage selected" : "Stage selected");
      picked.type = "button";
      picked.title = `Move only the lines you selected out of this hunk of ${change.path}`;
      picked.addEventListener("click", () => {
        const selected = Array.from(body.querySelectorAll("span.pickable.selected"))
          .map((span) => Number(span.dataset.change));
        if (!selected.length) { toast("Click the changed lines you want to move first."); return; }
        void scmHunkLines(change, index, selected);
      });
      head.appendChild(picked);
      const all = el("button", "tiny-toggle", "All");
      all.type = "button";
      all.title = "Select every changed line in this hunk (or press A)";
      all.addEventListener("click", () => { setScmHunkSelection(picks, true); syncSelection(); });
      head.appendChild(all);
      const none = el("button", "tiny-toggle", "Clear");
      none.type = "button";
      none.title = "Clear this hunk's selection (or press Escape)";
      none.addEventListener("click", () => { setScmHunkSelection(picks, false); syncSelection(); });
      head.appendChild(none);
      head.appendChild(count);
      box.appendChild(hunk);
    });
    refreshBar();
    if (truncated) box.insertAdjacentHTML("beforeend", '<p class="scm-hint">… diff truncated; only the hunks above are shown …</p>');
  }

  async function toggleScmDiff(change, row) {
    const key = `${change.staged ? "staged:" : "work:"}${change.path}`;
    const open = document.querySelector(".scm-diff");
    if (IDE.diffKey === key) { IDE.diffKey = null; if (open) open.remove(); return; }
    if (open) open.remove();
    IDE.diffKey = key;
    const query = `/api/workspace/git/diff?path=${encodeURIComponent(change.path)}${change.staged ? "&staged=1" : ""}`;
    const result = await api(query);
    if (!result.ok) {
      IDE.diffKey = null;
      toast(result.data.error || "Could not read the diff.");
      return;
    }
    const box = el("div", "scm-diff");
    const text = String(result.data.diff || "");
    if (!text.trim()) {
      box.innerHTML = `<span class="meta">No textual changes to show for ${escapeHtml(change.path)}.</span>`;
    } else {
      renderScmDiff(box, text, change, Boolean(result.data.truncated));
    }
    row.insertAdjacentElement("afterend", box);
  }

  async function scmHunk(change, index) {
    const path = change.staged ? "/api/workspace/git/unstage-hunk" : "/api/workspace/git/stage-hunk";
    const result = await api(path, {
      method: "POST",
      body: JSON.stringify({ path: change.path, hunk: index }),
      confirmApproval: true,
    });
    if (!result.ok) {
      toast(result.data.error || "Could not move that hunk.");
      return;
    }
    // The stored line indexes for this file are stale once a whole hunk moved.
    if (IDE.scmSelection) IDE.scmSelection.delete(scmKey(change.path, change.staged));
    toast(`${change.staged ? "Unstaged" : "Staged"} hunk ${index + 1} of ${change.path}`);
    await refreshScm();
  }

  /* The working tree can be damaged in ways git status still calls clean: a
     merge that wrote markers, or a conversion that only half ran. This asks the
     server to look, and names what it found instead of saying "failed". */
  async function checkRepoSanity(announce = true) {
    const result = await api("/api/workspace/git/sanity");
    if (!result.ok) {
      toast(result.data.error || "Could not check the repository.");
      return;
    }
    const markers = Array.isArray(result.data.markers) ? result.data.markers : [];
    const mixed = Array.isArray(result.data.mixed) ? result.data.mixed : [];
    // A conflicted file reports one line per marker; count files, not markers.
    const markerFiles = Array.from(new Set(markers.map((entry) => String(entry).split(":")[0])));
    const total = markerFiles.length + mixed.length;
    if (!total) {
      IDE.scmSanityText = "";
      setScmHint("No conflict markers or mixed line endings in tracked files.");
      if (announce) toast("Repository looks clean.");
      return;
    }
    const shown = markers.slice(0, 3).concat(mixed.slice(0, 3).map((path) => `${path} (mixed endings)`));
    const extra = total > shown.length ? ` and ${total - shown.length} more` : "";
    // Kept as pane state so a later refresh cannot wipe the finding.
    IDE.scmSanityText = `Needs attention: ${shown.join("; ")}${extra}.`;
    setScmHint(IDE.scmSanityText);
    if (announce) toast(`${total} file${total === 1 ? "" : "s"} need attention.`);
  }

  /* The first render of a workspace checks it quietly: damage is worth reporting
     the moment the folder opens, but not worth a toast every time the pane
     refreshes. */
  function autoCheckRepoSanity() {
    const key = scmStorageKey();
    if (!key || IDE.scmSanityKey === key) return;
    IDE.scmSanityKey = key;
    IDE.scmSanityText = "";
    void checkRepoSanity(false);
  }

  async function commitScm() {
    const message = $("scmMessage").value.trim();
    if (!message) { setScmHint("Write a commit message first."); $("scmMessage").focus(); return; }
    const button = $("scmCommit");
    button.disabled = true;
    try {
      const result = await api("/api/workspace/git/commit", {
        method: "POST",
        body: JSON.stringify({ message }),
        confirmApproval: true,
      });
      if (!result.ok) {
        setScmHint(result.data.error || "Commit failed.");
        toast(result.data.error || "Commit failed.");
        return;
      }
      $("scmMessage").value = "";
      toast(`Committed ${result.data.commit || ""}`.trim());
      await refreshScm();
      setScmHint(`Committed ${result.data.commit || ""}`.trim());
    } finally {
      button.disabled = false;
    }
  }

  async function toggleScmHistory() {
    const box = $("scmBody");
    if (!box) return;
    if (IDE.scmHistory) { await refreshScm(); return; }
    const result = await api("/api/workspace/git/log?limit=20");
    if (!result.ok) { toast(result.data.error || "Could not read the history."); return; }
    const commits = result.data.commits || [];
    IDE.scmHistory = true;
    IDE.diffKey = null;
    box.innerHTML = "";
    if (!commits.length) {
      box.innerHTML = '<p class="empty-note">No commits yet.</p>';
      return;
    }
    box.appendChild(el("div", "scm-group-label", `Recent commits <span class="count">${commits.length}</span>`));
    box.appendChild(el("p", "scm-hint", "Select a commit to read its diff."));
    commits.forEach((commit) => {
      const row = el("div", "scm-commit-line");
      row.innerHTML = `<span class="short">${escapeHtml(commit.short || "")}</span>` +
        `<span class="subject">${escapeHtml(commit.subject || "")}</span>` +
        `<span class="author">${escapeHtml(commit.author || "")}</span>`;
      row.title = `${commit.hash || ""}\n${commit.author || ""} · ${commit.date || ""}\nOpen this commit's diff`;
      row.tabIndex = 0;
      row.setAttribute("role", "button");
      row.addEventListener("click", () => { void showScmCommit(commit); });
      row.addEventListener("keydown", (event) => {
        if (event.key === "Enter" || event.key === " ") { event.preventDefault(); void showScmCommit(commit); }
      });
      box.appendChild(row);
    });
  }

  // The reflog is the way back from a commit, merge, rebase or reset the person
  // did not mean to keep. Rows come from the server, which resolves the posted
  // selector against the same list it just served — a hash typed by hand is not
  // a revision expression this pane can send.
  async function toggleScmReflog() {
    const box = $("scmBody");
    if (!box) return;
    const result = await api("/api/workspace/git/reflog?limit=20");
    if (!result.ok) { toast(result.data.error || "Could not read the reflog."); return; }
    const entries = result.data.entries || [];
    const inProgress = String(result.data.inProgress || "");
    const branch = (IDE.vcs && IDE.vcs.branch) || "this branch";
    IDE.scmHistory = true;
    IDE.diffKey = null;
    box.innerHTML = "";
    box.appendChild(el("div", "scm-group-label", `Undo history <span class="count">${entries.length}</span>`));
    box.appendChild(el("p", "scm-hint", inProgress
      ? `A ${inProgress} is in progress. Finish or abort it before restoring an earlier commit.`
      : "Restoring moves the branch and resets the working tree to that commit, so commit or stash tracked changes first."));
    if (!entries.length) {
      box.appendChild(el("p", "empty-note", "No reflog entries yet."));
    }
    entries.forEach((entry, index) => {
      const row = el("div", "scm-commit-line");
      row.innerHTML = `<span class="short">${escapeHtml(entry.selector || "")}</span>` +
        `<span class="subject">${escapeHtml(entry.action || "")}</span>` +
        `<span class="author">${escapeHtml(entry.date || "")}</span>`;
      row.title = `${entry.hash || ""}\n${entry.action || ""}\nRestore ${branch} to this commit`;
      if (index === 0 || inProgress) {
        row.classList.add("muted");
        if (index === 0) row.title = "This is where the branch already is.";
        box.appendChild(row);
        return;
      }
      const restore = el("button", "tiny-toggle", "Restore");
      restore.type = "button";
      restore.addEventListener("click", () => void restoreReflogEntry(entry, branch));
      row.appendChild(restore);
      box.appendChild(row);
    });
    const back = el("button", "tiny-toggle", "Back to changes");
    back.type = "button";
    back.addEventListener("click", () => void refreshScm());
    box.appendChild(back);
  }

  async function restoreReflogEntry(entry, branch) {
    const selector = entry.selector || "";
    const short = String(entry.hash || "").slice(0, 7);
    const action = entry.action || "that operation";
    if (!window.confirm(`Restore ${branch} to ${selector} (${short})?\n\nThis moves the branch and resets the working tree to "${action}". Uncommitted tracked changes would be discarded, so commit or stash them first.`)) return;
    const result = await api("/api/workspace/git/undo", {
      method: "POST",
      body: JSON.stringify({ selector }),
      confirmApproval: true,
    });
    if (!result.ok) {
      toast(result.data.error || "Could not restore that commit.");
      return;
    }
    const undone = result.data.undone || {};
    toast(`Restored ${branch} to ${undone.short || short} (${undone.selector || selector})`);
    await refreshScm();
    setScmHint(`Undid ${undone.selector || selector}: ${undone.subject || "earlier commit"}`);
  }

  async function showScmCommit(commit) {
    const result = await api(`/api/workspace/git/show?hash=${encodeURIComponent(commit.hash || "")}`);
    if (!result.ok) { toast(result.data.error || "Could not read that commit."); return; }
    const data = result.data;
    const box = $("scmBody");
    if (!box) return;
    IDE.scmHistory = true;
    IDE.diffKey = null;
    box.innerHTML = "";
    box.appendChild(el("div", "scm-group-label", `Commit ${escapeHtml(data.short || "")}`));
    box.appendChild(el("div", "scm-commit-meta", `${data.subject || ""}\n${data.author || ""} · ${data.date || ""}`));
    const diff = el("pre", "scm-diff");
    const text = String(data.diff || "");
    if (!text.trim()) {
      diff.innerHTML = '<span class="meta">This commit has no textual diff against its parent.</span>';
    } else {
      diff.innerHTML = text.split("\n").map(scmDiffLineHtml).join("\n") +
        (data.truncated ? '\n<span class="meta">… diff truncated …</span>' : "");
    }
    box.appendChild(diff);
    const back = el("button", "tiny-toggle", "Back to history");
    back.type = "button";
    back.addEventListener("click", () => void toggleScmHistory());
    box.appendChild(back);
  }

  async function branchScm(mode) {
    const name = $("scmBranchInput").value.trim();
    if (!name) { toast("Name the branch first."); $("scmBranchInput").focus(); return; }
    const path = mode === "create" ? "/api/workspace/git/branch" : "/api/workspace/git/checkout";
    const result = await api(path, { method: "POST", body: JSON.stringify({ name }), confirmApproval: true });
    if (!result.ok) { toast(result.data.error || "Branch operation failed."); return; }
    $("scmBranchInput").value = "";
    $("scmBranchForm").classList.add("hidden");
    toast(`${mode === "create" ? "Created" : "Switched to"} ${name}`);
    await refreshScm();
  }

  // Rename, delete and compare are separate actions on purpose. Deleting is
  // never inferred from a failed switch, and a forced delete only happens after
  // the server reports that the branch has unmerged work and the person confirms.
  async function renameBranchScm() {
    const active = (IDE.vcs && IDE.vcs.branch) || "";
    if (!active || active === "detached") { toast("Switch to a local branch before renaming it."); return; }
    const next = window.prompt(`Rename ${active} to:`, active);
    if (next == null) return;
    const name = next.trim();
    if (!name || name === active) return;
    const result = await api("/api/workspace/git/branch/rename", {
      method: "POST",
      body: JSON.stringify({ from: active, to: name }),
      confirmApproval: true,
    });
    if (!result.ok) { toast(result.data.error || "Could not rename the branch."); return; }
    toast(`Renamed ${active} to ${name}`);
    await refreshScm();
  }

  async function deleteBranchScm() {
    const typed = $("scmBranchInput").value.trim();
    const name = typed || (IDE.vcs && IDE.vcs.branch) || "";
    if (!name) { toast("Name the branch to delete."); $("scmBranchInput").focus(); return; }
    if (!window.confirm(`Delete the local branch ${name}?`)) return;
    let result = await api("/api/workspace/git/branch/delete", {
      method: "POST",
      body: JSON.stringify({ name }),
      confirmApproval: true,
    });
    if (!result.ok && /not merged/i.test(result.data.error || "")) {
      if (!window.confirm(`${result.data.error}\n\nDelete it anyway? This discards the only reference to those commits.`)) return;
      result = await api("/api/workspace/git/branch/delete", {
        method: "POST",
        body: JSON.stringify({ name, force: true }),
        confirmApproval: true,
      });
    }
    if (!result.ok) { toast(result.data.error || "Could not delete the branch."); return; }
    $("scmBranchInput").value = "";
    toast(`Deleted ${name}`);
    await refreshScm();
  }

  async function compareBranchScm() {
    const active = (IDE.vcs && IDE.vcs.branch) || "";
    if (!active || active === "detached") { toast("Compare branches from a checked-out local branch."); return; }
    const answer = window.prompt(`Compare ${active} with:`, $("scmBranchInput").value.trim() || "main");
    if (answer == null) return;
    const other = answer.trim();
    if (!other) return;
    const result = await api(`/api/workspace/git/compare?a=${encodeURIComponent(active)}&b=${encodeURIComponent(other)}`);
    if (!result.ok) { toast(result.data.error || "Could not compare the branches."); return; }
    const data = result.data;
    const box = $("scmBody");
    if (!box) return;
    IDE.scmHistory = true;
    IDE.diffKey = null;
    box.innerHTML = "";
    box.appendChild(el("div", "scm-group-label", `${escapeHtml(data.a)} vs ${escapeHtml(data.b)}`));
    box.appendChild(el("p", "scm-hint", `${escapeHtml(data.a)} is ${data.ahead} commit(s) ahead and ${data.behind} behind ${escapeHtml(data.b)}.`));
    for (const [label, commits] of [[`Only in ${data.a}`, data.commitsA || []], [`Only in ${data.b}`, data.commitsB || []]]) {
      box.appendChild(el("div", "scm-group-label", `${escapeHtml(label)} <span class="count">${commits.length}</span>`));
      if (!commits.length) box.appendChild(el("p", "empty-note", "No commits on this side."));
      commits.forEach((commit) => {
        const row = el("div", "scm-commit-line");
        row.innerHTML = `<span class="short">${escapeHtml(commit.short || "")}</span>` +
          `<span class="subject">${escapeHtml(commit.subject || "")}</span>` +
          `<span class="author">${escapeHtml(commit.author || "")}</span>`;
        row.title = `${commit.short || ""} ${commit.subject || ""} — ${commit.author || ""}`;
        box.appendChild(row);
      });
    }
    box.appendChild(el("div", "scm-group-label", "Changed files"));
    box.appendChild(el("pre", "scm-diff", escapeHtml(data.diffstat || "No file changes between these branches.")));
    const back = el("button", "tiny-toggle", "Back to changes");
    back.type = "button";
    back.addEventListener("click", () => void refreshScm());
    box.appendChild(back);
    setScmHint(`${data.ahead} ahead · ${data.behind} behind ${data.b}`);
  }

  function setBranchStatus(branch) {
    const wrap = $("statusBranchBtn"), label = $("statusBranch");
    if (!wrap || !label) return;
    wrap.classList.toggle("hidden", !branch);
    if (branch) { label.textContent = branch; wrap.title = `Source control — branch ${branch}`; }
  }
  function recordProblem(where, message) {
    IDE.problems.unshift({ where: where || "", message: message || "Request failed.", at: Date.now() });
    if (IDE.problems.length > 100) IDE.problems.length = 100;
    updateProblemCounts();
    if (IDE.bottomTab === "problems") renderProblems();
  }

  function renderProblems() {
    const box = $("problemsBody");
    if (!box) return;
    if (!IDE.problems.length) {
      box.innerHTML = '<p class="pane-empty">No problems. Failed saves and requests, and build or test diagnostics, land here.</p>';
      return;
    }
    box.innerHTML = "";
    IDE.problems.forEach((problem) => {
      const severity = problem.severity || "";
      const where = problem.where || "app";
      const at = problem.line ? `:${problem.line}${problem.column ? `:${problem.column}` : ""}` : "";
      const glyph = severity === "warning" ? "!" : severity ? "×" : "!";
      const row = el("button", "problem-row",
        `<span class="sev ${escapeHtml(severity)}">${glyph}</span>` +
        `<span class="where">${escapeHtml(where)}${escapeHtml(at)}</span>` +
        `<span class="what">${escapeHtml(problem.message)}</span>`);
      row.type = "button";
      row.title = `${where}${at}${problem.message ? ` — ${problem.message}` : ""}`;
      if (problem.where) {
        row.addEventListener("click", () => {
          void (async () => {
            await openFile(problem.where);
            if (problem.line) focusLine(problem.line, problem.column || 1);
          })();
        });
      }
      box.appendChild(row);
    });
  }

  /* Phase 9's language-server half: ask the server installed for the open file
     for diagnostics and put them in the same Problems list the runner feeds.
     A reply that published nothing says so, so an empty list is never shown as
     "no problems". */
  async function checkLanguageDiagnostics() {
    const file = activeFile();
    if (!file) { toast("Open a file first."); return; }
    if (file.scratch) { toast("A scratch pad has no path for a language server."); return; }
    const button = $("runDiagnostics");
    if (button) button.disabled = true;
    setRunnerStatus(`Asking the language server about ${file.name}…`);
    try {
      const result = await api("/api/workspace/language-diagnostics", {
        method: "POST",
        body: JSON.stringify({ path: file.path, content: file.content }),
      });
      if (!result.ok) {
        recordProblem(file.path, result.data.error || "The language server did not answer.");
        setRunnerStatus("The language server did not answer.");
        return;
      }
      if (!result.data.server || result.data.installed === false) {
        setRunnerStatus(result.data.note || "No language server is installed for this file.");
        return;
      }
      IDE.problems = IDE.problems.filter((problem) => problem.source !== "language-server");
      const rows = (result.data.diagnostics || []).map((entry) => ({
        where: entry.path || file.path,
        line: entry.line,
        column: entry.column,
        severity: entry.severity,
        message: entry.source ? `${entry.message} (${entry.source})` : entry.message,
        source: "language-server",
        at: Date.now(),
      }));
      IDE.problems = [...rows, ...IDE.problems].slice(0, 100);
      updateProblemCounts();
      renderProblems();
      setRunnerStatus(
        result.data.published === false
          ? (result.data.note || "The language server published nothing.")
          : `${rows.length} language-server problem${rows.length === 1 ? "" : "s"} in ${file.name}`,
      );
      selectBottomTab("problems");
    } finally {
      if (button) button.disabled = false;
    }
  }

  function setRunnerStatus(text) {
    if ($("runnerStatus")) $("runnerStatus").textContent = text;
  }

  function updateRunnerButtons() {
    [["runBuild", "build"], ["runTest", "test"]].forEach(([id, kind]) => {
      const button = $(id);
      if (!button) return;
      const preset = IDE.runner.presets.find((entry) => entry.kind === kind);
      button.disabled = IDE.runner.running || !preset;
      button.title = preset ? `Run ${preset.command}` : `No ${kind} command detected in this folder`;
    });
    // The picker covers everything: the detected presets and the saved commands.
    const has = IDE.runner.presets.length > 0;
    if ($("runPresetSelect")) {
      $("runPresetSelect").disabled = IDE.runner.running || !has;
      $("runPresetSelect").classList.toggle("hidden", !has);
    }
    if ($("runPreset")) {
      $("runPreset").disabled = IDE.runner.running || !has;
      $("runPreset").classList.toggle("hidden", !has);
    }
    updateWatchButton();
  }

  // Options come from the server, so a saved command is shown as its own text
  // (never as HTML) and keeps its selection across a reload.
  function renderRunPresets() {
    const select = $("runPresetSelect");
    if (!select) return;
    const previous = select.value;
    select.replaceChildren();
    IDE.runner.presets.forEach((preset) => {
      const option = document.createElement("option");
      option.value = preset.id;
      option.textContent = `${preset.label} — ${preset.command}`;
      select.appendChild(option);
    });
    if (IDE.runner.presets.some((preset) => preset.id === previous)) select.value = previous;
  }

  async function loadRunnerPresets() {
    if (!state.workspace) {
      IDE.runner = { presets: [], running: false };
      renderRunPresets();
      updateRunnerButtons();
      return;
    }
    const result = await api("/api/workspace/runner");
    if (!result.ok) {
      setRunnerStatus(result.data.error || "Could not detect build commands.");
      return;
    }
    IDE.runner = { presets: result.data.presets || [], running: Boolean(result.data.running) };
    renderRunPresets();
    updateRunnerButtons();
    const shown = $("runnerStatus") ? $("runnerStatus").textContent : "";
    const untouched = !shown || shown === "No build run yet" || shown.startsWith("No build or test command");
    if (!IDE.runner.presets.length) {
      setRunnerStatus("No build or test command detected. Add Cargo.toml or a package.json script, or save a command in Settings.");
    } else if (!IDE.runner.running && untouched) {
      setRunnerStatus(IDE.runner.presets.map((preset) => preset.label).join(" · "));
    }
  }

  function showRunnerOutput(data) {
    const pre = $("runnerOutput");
    if (!pre) return;
    const text = String(data.output || "");
    pre.classList.remove("hidden");
    pre.textContent = text
      ? (data.outputTruncated ? "… output truncated; the tail is shown …\n" + text : text)
      : "(the command produced no output)";
    pre.scrollTop = 0;
  }

  async function runChosen() {
    const select = $("runPresetSelect");
    if (!select || !select.value) { toast("No command to run in this folder."); return; }
    await runPreset(select.value);
  }

  async function runBuild(kind) {
    const preset = IDE.runner.presets.find((entry) => entry.kind === kind);
    if (!preset) { toast(`No ${kind} command detected in this folder.`); return; }
    await runPreset(preset.id);
  }

  // One path for every preset, detected or saved: the server decides what the id
  // means and gates it on the `command` permission with the whole line as target.
  async function runPreset(id) {
    const preset = IDE.runner.presets.find((entry) => entry.id === id);
    if (!preset) { toast("That command is no longer in this folder's list."); return; }
    if (IDE.runner.running) { toast("A command is already running."); return; }
    IDE.runner.running = true;
    updateRunnerButtons();
    setRunnerStatus(`${preset.command} …`);
    const started = performance.now();
    try {
      const result = await api("/api/workspace/run", {
        method: "POST",
        body: JSON.stringify({ id: preset.id }),
        confirmApproval: true,
      });
      if (!result.ok) {
        setRunnerStatus(result.data.error || `${preset.command} could not start.`);
        toast(result.data.error || "Could not run that command.");
        return;
      }
      applyRunResult(result.data, started);
    } finally {
      IDE.runner.running = false;
      updateRunnerButtons();
    }
  }

  // One renderer for a manual run and a watched one: the server answer is the
  // same object, so problems, output and test counts are handled once. A watch
  // run is quiet because its status line belongs to the watcher, not to one run.
  function applyRunResult(data, started, quiet = false) {
    const problems = data.problems || [];
    IDE.problems = problems.map((problem) => ({
      where: problem.path,
      line: problem.line,
      column: problem.column,
      severity: problem.severity,
      message: problem.message,
      at: Date.now(),
    }));
    renderProblems();
    updateProblemCounts();
    showRunnerOutput(data);
    if (!quiet) {
      const seconds = ((data.durationMs || Math.round(performance.now() - started)) / 1000).toFixed(1);
      const count = `${problems.length} problem${problems.length === 1 ? "" : "s"}`;
      setRunnerStatus(`${data.command} · exit ${data.exitCode}${data.timedOut ? " (timed out)" : ""} · ${count} · ${seconds}s`);
    }
    // Test counts come from the runner's own parse of the tool's summary. No
    // summary line means nothing is shown, never zeroes.
    const tests = data.tests || null;
    const testsBox = $("runnerTests");
    if (testsBox) {
      if (tests && (tests.total || tests.failed)) {
        const facts = [`${tests.passed} passed`, `${tests.failed} failed`];
        if (tests.ignored) facts.push(`${tests.ignored} ignored`);
        testsBox.textContent = ` · ${facts.join(" · ")}`;
        testsBox.title = tests.failures && tests.failures.length
          ? `Failed: ${tests.failures.join(", ")}`
          : `${tests.framework || "test"} summary`;
      } else {
        testsBox.textContent = "";
        testsBox.title = "";
      }
    }
    if (!quiet) toast(data.success ? `${data.command} passed` : `${data.command} failed`);
  }

  /* Watch mode: the server owns the loop; this side only starts, stops and
     polls. A watch survives a page reload, so opening the pane asks the server
     for the current state before showing "Watch" again. */

  function stopWatchPolling() {
    if (IDE.watch.timer) {
      clearInterval(IDE.watch.timer);
      IDE.watch.timer = null;
    }
  }

  function startWatchPolling() {
    if (IDE.watch.timer) return;
    IDE.watch.timer = setInterval(() => { void loadWatchStatus(); }, 1200);
  }

  function renderWatchStatus() {
    const status = IDE.watch.status;
    if (!status || !status.watching) return;
    const runs = status.runs || 0;
    const last = status.lastRun;
    let line = "waiting for changes";
    if (last) {
      if (last.stopped) {
        line = "last run stopped";
      } else {
        const seconds = ((last.durationMs || 0) / 1000).toFixed(1);
        const count = last.problemCount || 0;
        line = `last ${last.success ? "passed" : `failed (exit ${last.exitCode})`} in ${seconds}s · ${count} problem${count === 1 ? "" : "s"}`;
      }
    }
    const size = status.truncated ? " · tree too large to see every change" : "";
    const error = status.error ? ` · ${status.error}` : "";
    setRunnerStatus(`Watching ${status.command} · ${runs} run${runs === 1 ? "" : "s"} · ${line}${size}${error}`);
  }

  function updateWatchButton() {
    const button = $("watchPreset");
    if (!button) return;
    const status = IDE.watch.status;
    const watching = Boolean(status && status.watching);
    const stopping = Boolean(status && status.stopping);
    button.textContent = watching ? (stopping ? "Stopping…" : "Stop watching") : "Watch";
    button.disabled = stopping || (!watching && (IDE.runner.running || !IDE.runner.presets.length));
    button.title = watching
      ? "Stop rerunning this command when files change"
      : "Rerun the chosen command when files change";
  }

  function applyWatchStatus(status) {
    const wasWatching = IDE.watch.wasWatching;
    IDE.watch.status = status;
    IDE.watch.wasWatching = Boolean(status.watching);
    if (status.watching) startWatchPolling();
    else stopWatchPolling();
    if (status.watching) {
      // A watch holds the runner's only slot, so manual Run/Build/Test stay
      // disabled for its lifetime.
      IDE.runner.running = true;
    } else if (wasWatching) {
      IDE.runner.running = false;
      setRunnerStatus("Watcher stopped. The problems above are from its last run.");
      void loadRunnerPresets();
    }
    updateRunnerButtons();
    updateWatchButton();
    if (status.watching) renderWatchStatus();
    const last = status.lastRun;
    if (last && last.finishedAt && last.finishedAt !== IDE.watch.lastRunAt) {
      IDE.watch.lastRunAt = last.finishedAt;
      applyRunResult(last, performance.now(), true);
      renderWatchStatus();
    }
  }

  async function loadWatchStatus() {
    if (!state.workspace) {
      stopWatchPolling();
      IDE.watch.status = null;
      IDE.watch.wasWatching = false;
      updateWatchButton();
      return;
    }
    const result = await api("/api/workspace/watch");
    if (!result.ok) return;
    applyWatchStatus(result.data);
  }

  async function toggleWatch() {
    const status = IDE.watch.status;
    if (status && status.watching) {
      const result = await api("/api/workspace/watch/stop", {
        method: "POST",
        body: JSON.stringify({}),
      });
      if (!result.ok) { toast(result.data.error || "Could not stop watching."); return; }
      IDE.watch.status = { ...status, stopping: true };
      updateWatchButton();
      setRunnerStatus(result.data.message || "Stopping the watcher…");
      return;
    }
    const select = $("runPresetSelect");
    if (!select || !select.value) { toast("No command to watch in this folder."); return; }
    const preset = IDE.runner.presets.find((entry) => entry.id === select.value);
    if (!preset) { toast("That command is no longer in this folder's list."); return; }
    const result = await api("/api/workspace/watch/start", {
      method: "POST",
      body: JSON.stringify({ id: preset.id }),
      confirmApproval: true,
    });
    if (!result.ok) { toast(result.data.error || "Could not start watching."); return; }
    IDE.watch.wasWatching = false;
    applyWatchStatus(result.data);
    toast(`Watching ${preset.command}. It reruns when files change.`);
  }

  function updateProblemCounts() {
    const count = IDE.problems.length;
    if ($("problemCount")) {
      $("problemCount").textContent = String(count);
      $("problemCount").classList.toggle("bad", count > 0);
    }
    if ($("statusProblems")) $("statusProblems").textContent = String(count);
  }

  function recordOutput(text, ok = true) {
    IDE.output.unshift({ stamp: new Date().toLocaleTimeString(), text, ok });
    if (IDE.output.length > 200) IDE.output.length = 200;
    if (IDE.bottomTab === "output") renderOutput();
  }

  function renderOutput() {
    const box = $("outputBody");
    if (!box) return;
    if (!IDE.output.length) { box.innerHTML = '<p class="pane-empty">No requests logged yet.</p>'; return; }
    box.innerHTML = "";
    IDE.output.forEach((line) => {
      box.appendChild(el("div", "output-line",
        `<span class="${line.ok ? "ok" : "bad"}">${escapeHtml(line.stamp)}</span> ${escapeHtml(line.text)}`));
    });
  }

  async function loadRunsPane() {
    const box = $("runsBody");
    if (!box) return;
    const result = await api("/api/runs");
    if (!result.ok) {
      box.innerHTML = `<p class="pane-empty">${escapeHtml(result.data.error || "Could not load runs.")}</p>`;
      return;
    }
    const runs = result.data.runs || [];
    if ($("runsCount")) $("runsCount").textContent = String(runs.length);
    if (!runs.length) {
      box.innerHTML = '<p class="pane-empty">No agent runs yet. Open Run in the activity bar to give the agent a goal for this folder.</p>';
      return;
    }
    box.innerHTML = "";
    runs.slice(0, 40).forEach((run) => {
      const state_ = String(run.status || "").replace(/_/g, " ");
      const row = el("button", "run-line",
        `<span class="state ${escapeHtml(run.status || "")}">${escapeHtml(state_)}</span>` +
        `<span class="goal">${escapeHtml(run.goal || "")}</span>`);
      row.type = "button";
      row.title = `Open the Runs view — ${run.goal || ""}`;
      row.addEventListener("click", () => setView("runs"));
      box.appendChild(row);
    });
  }

  async function loadTasksPane() {
    const box = $("tasksBody");
    if (!box) return;
    const result = await api("/api/workflows");
    if (!result.ok) {
      box.innerHTML = `<p class="pane-empty">${escapeHtml(result.data.error || "Could not load workflows.")}</p>`;
      return;
    }
    const workflows = result.data.workflows || [];
    if (!workflows.length) {
      box.innerHTML = '<p class="pane-empty">No saved workflows yet. Create one in Automation (the Auto button in the sidebar).</p>';
      return;
    }
    box.innerHTML = "";
    workflows.forEach((workflow) => {
      const row = el("button", "task-line",
        `<span class="state">task</span><span class="goal">${escapeHtml(workflow.name || workflow.id || "workflow")}</span>`);
      row.type = "button";
      row.title = `Open Automation — ${workflow.name || workflow.id || "workflow"}`;
      row.addEventListener("click", () => setView("automation"));
      box.appendChild(row);
    });
  }

  function updateStatus() {
    if ($("statusProject")) {
      const projectLabel =
        (state.activeProject && state.activeProject.name) || (state.workspace && state.workspace.name) || "No project";
      $("statusProject").textContent = projectLabel;
      if ($("statusProjectBtn")) $("statusProjectBtn").title = `${projectLabel} — projects`;
    }
    const model = state.model || "auto";
    if ($("statusModel")) {
      $("statusModel").textContent = model;
      if ($("statusModel").parentElement) $("statusModel").parentElement.title = `Model: ${model}`;
    }
    if ($("aiDockModel")) $("aiDockModel").textContent = model;
    const connText = ($("connText") && $("connText").textContent) || "";
    if ($("statusConn")) $("statusConn").textContent = connectionStatusLabel(connText);
    if ($("statusConnDot")) {
      const ok = /ready|connected|online/i.test(connText);
      const bad = /fail|error|offline|unreachable/i.test(connText);
      $("statusConnDot").className = "dot" + (ok ? " ok" : bad ? " bad" : "");
    }
    const runs = Array.isArray(state.agentRuns) ? state.agentRuns : [];
    const active = runs.filter((run) => run.status === "running" || run.status === "awaiting_approval");
    if ($("statusRun")) $("statusRun").textContent = active.length ? `${active.length} running` : "idle";
    if ($("runsCount") && runs.length) $("runsCount").textContent = String(runs.length);
  }

  function setupSearchInput() {
    const input = $("searchInput");
    let timer = null;
    input.addEventListener("input", () => {
      clearTimeout(timer);
      timer = setTimeout(() => void runSearch(input.value.trim()), 250);
    });
    input.addEventListener("keydown", (event) => {
      if (event.key === "Enter") { clearTimeout(timer); void runSearch(input.value.trim()); }
      if (event.key === "Escape") { input.value = ""; $("searchResults").replaceChildren(); }
    });
    $("scmRefresh").addEventListener("click", () => void refreshScm());
    $("scmFetch").addEventListener("click", () => void gitRemote("fetch"));
    $("scmPull").addEventListener("click", () => void gitRemote("pull"));
    $("scmPush").addEventListener("click", () => void gitRemote("push"));
    $("scmCommit").addEventListener("click", () => void commitScm());
    $("scmMessage").addEventListener("keydown", (event) => {
      if (event.key === "Enter" && (event.ctrlKey || event.metaKey)) { event.preventDefault(); void commitScm(); }
    });
    $("scmBranchBtn").addEventListener("click", () => {
      const form = $("scmBranchForm");
      form.classList.toggle("hidden");
      if (!form.classList.contains("hidden")) $("scmBranchInput").focus();
    });
    $("scmHistoryBtn").addEventListener("click", () => void toggleScmHistory());
    $("scmUndoBtn").addEventListener("click", () => void toggleScmReflog());
    $("scmSanityBtn").addEventListener("click", () => void checkRepoSanity());
    $("scmBranchCreate").addEventListener("click", () => void branchScm("create"));
    $("scmBranchSwitch").addEventListener("click", () => void branchScm("switch"));
    $("scmBranchRename").addEventListener("click", () => void renameBranchScm());
    $("scmBranchDelete").addEventListener("click", () => void deleteBranchScm());
    $("scmBranchCompare").addEventListener("click", () => void compareBranchScm());
    $("scmMergeBtn").addEventListener("click", () => {
      const form = $("scmMergeForm");
      form.classList.toggle("hidden");
      if (!form.classList.contains("hidden")) $("scmMergeInput").focus();
    });
    $("scmMergeGo").addEventListener("click", () => void mergeScm());
    $("scmMergeAbort").addEventListener("click", () => void abortMergeScm());
    $("scmMergeInput").addEventListener("keydown", (event) => {
      if (event.key === "Enter") { event.preventDefault(); void mergeScm(); }
    });
    $("scmRebaseBtn").addEventListener("click", () => {
      const form = $("scmRebaseForm");
      form.classList.toggle("hidden");
      if (!form.classList.contains("hidden")) $("scmRebaseInput").focus();
    });
    $("scmRebaseGo").addEventListener("click", () => void rebaseScm());
    $("scmRebaseAbort").addEventListener("click", () => void abortRebaseScm());
    $("scmRebaseContinue").addEventListener("click", () => void continueRebaseScm());
    $("scmRebaseSkip").addEventListener("click", () => void skipRebaseScm());
    $("scmRemotesBtn").addEventListener("click", () => void showRemotes());
    $("scmApplyAll").addEventListener("click", () => void scmApplyEverything());
    $("scmClearAll").addEventListener("click", () => scmClearEverything());
    $("scmRemoteAdd").addEventListener("click", () => void addRemote());
    $("scmRemoteUrl").addEventListener("keydown", (event) => {
      if (event.key === "Enter") { event.preventDefault(); void addRemote(); }
    });
    $("scmRebaseInput").addEventListener("keydown", (event) => {
      if (event.key === "Enter") { event.preventDefault(); void rebaseScm(); }
    });
    $("scmBranchInput").addEventListener("keydown", (event) => {
      if (event.key === "Enter") { event.preventDefault(); void branchScm("switch"); }
    });
  }
  const FIND = { matches: [], index: 0 };

  /* Highlighting lives in `highlight.js`: one tested tokenizer for every
     language, escaped before it is wrapped, with the 200k cap inside it. The
     workbench keeps its own layer, metrics, wrapping and scrolling, and hands
     over only the text. */
  function highlightHtml(code, language) {
    if (!code) return "";
    if (typeof highlightCode === "function") return highlightCode(code, language);
    // The module is loaded before this script; this is only for a stale cache.
    return escapeHtml(code);
  }

  function syncLayerScroll() {
    const area = $("codeArea"), layer = $("codeLayer");
    if (!area || !layer) return;
    layer.scrollTop = area.scrollTop;
    layer.scrollLeft = area.scrollLeft;
  }

  function paintCode() {
    const area = $("codeArea"), layer = $("codeLayer");
    if (!area || !layer) return;
    const file = activeFile();
    const html = highlightHtml(area.value, file && file.language);
    layer.innerHTML = html;
    syncLayerScroll();
    updateFindCount();
  }

  function setupCodeLayer() {
    const area = $("codeArea");
    if (!area || $("codeLayer")) return;
    const wrap = el("div", "code-wrap");
    wrap.id = "codeWrap";
    const layer = el("pre", "code-layer");
    layer.id = "codeLayer";
    layer.setAttribute("aria-hidden", "true");
    area.parentNode.insertBefore(wrap, area);
    wrap.appendChild(layer);
    wrap.appendChild(area);
    area.addEventListener("scroll", syncLayerScroll);
    area.addEventListener("input", paintCode);
    area.addEventListener("keyup", updateStatusPosition);
    area.addEventListener("click", updateStatusPosition);
    window.addEventListener("resize", syncLayerScroll);
    applyPrefs();
  }
  function indentationLabel(text) {
    const lines = String(text || "").split("\n").slice(0, 300);
    let spaces = 0;
    for (const line of lines) {
      const found = /^(\t| +)\S/.exec(line);
      if (!found) continue;
      if (found[1] === "\t") return "Tabs";
      if (!spaces) spaces = found[1].length;
    }
    return `Spaces: ${spaces || IDE.prefs.tabSize}`;
  }

  function updateStatusPosition() {
    const area = $("codeArea");
    if (!area || !$("statusPos")) return;
    const upto = area.value.slice(0, area.selectionStart);
    const line = upto.split("\n").length;
    const column = upto.length - upto.lastIndexOf("\n");
    $("statusPos").textContent = `Ln ${line}, Col ${column}`;
  }

  function renderBreadcrumbs() {
    const box = $("breadcrumbs");
    if (!box) return;
    const file = activeFile();
    if (!file || file.scratch) { box.classList.add("hidden"); box.replaceChildren(); return; }
    box.classList.remove("hidden");
    box.replaceChildren();
    const parts = String(file.path).split("/").filter(Boolean);
    parts.forEach((part, index) => {
      if (index) box.appendChild(el("span", "crumb-sep", "/"));
      const last = index === parts.length - 1;
      const crumb = el("button", `crumb${last ? " current" : ""}`, escapeHtml(part));
      crumb.type = "button";
      crumb.title = parts.slice(0, index + 1).join("/");
      if (!last) crumb.addEventListener("click", () => openActivity("explorer"));
      box.appendChild(crumb);
    });
  }

  function focusLine(line, column) {
    const area = $("codeArea");
    if (!area) return;
    const lines = area.value.split("\n");
    const index = Math.max(0, Math.min(lines.length - 1, (line || 1) - 1));
    let offset = 0;
    for (let i = 0; i < index; i += 1) offset += lines[i].length + 1;
    const within = Math.max(0, Math.min(lines[index].length, (column || 1) - 1));
    area.focus();
    area.setSelectionRange(offset + within, offset + lines[index].length);
    area.scrollTop = Math.max(0, (index - 4) * 20);
    syncLayerScroll();
    updateStatusPosition();
  }

  function openFind(replace = false) {
    $("findBar").classList.remove("hidden");
    const input = $("findInput");
    const area = $("codeArea");
    if (area && area.selectionEnd > area.selectionStart) {
      const selected = area.value.slice(area.selectionStart, area.selectionEnd);
      if (selected && !/\n/.test(selected)) input.value = selected;
    }
    if (replace) {
      $("replaceInput").focus();
    } else {
      input.focus();
      input.select();
    }
    runFind(true);
  }

  function closeFind() {
    $("findBar").classList.add("hidden");
    if ($("codeArea")) $("codeArea").focus();
  }

  function findMatches() {
    const area = $("codeArea");
    const needle = ($("findInput").value || "").toLowerCase();
    const out = [];
    if (!area || !needle) return out;
    const hay = area.value.toLowerCase();
    let index = hay.indexOf(needle);
    while (index !== -1 && out.length < 800) {
      out.push(index);
      index = hay.indexOf(needle, index + Math.max(1, needle.length));
    }
    return out;
  }

  function updateFindCount() {
    if (!$("findCount")) return;
    const total = FIND.matches.length;
    $("findCount").textContent = total ? `${Math.min(FIND.index + 1, total)} of ${total}` : "0 of 0";
  }

  function runFind(reset) {
    FIND.matches = findMatches();
    if (reset) {
      const area = $("codeArea");
      const position = area ? area.selectionStart : 0;
      const next = FIND.matches.findIndex((index) => index >= position);
      FIND.index = next === -1 ? 0 : next;
    }
    updateFindCount();
  }

  function jumpMatch(direction) {
    if ($("findBar").classList.contains("hidden")) { openFind(); return; }
    FIND.matches = findMatches();
    if (!FIND.matches.length) { updateFindCount(); return; }
    FIND.index = ((FIND.index + direction) % FIND.matches.length + FIND.matches.length) % FIND.matches.length;
    const area = $("codeArea");
    const start = FIND.matches[FIND.index];
    area.focus();
    area.setSelectionRange(start, start + $("findInput").value.length);
    updateFindCount();
  }

  /* Replace writes the whole buffer through the same input event the
     completion popup uses, so app.js re-reads it, marks the tab unsaved and the
     highlight layer repaints. A programmatic value write has no native undo
     step; the completion popup and Format already behave this way. */
  function applyEditorText(text, caret) {
    const area = $("codeArea");
    const file = activeFile();
    if (!area || !file) return false;
    area.value = text;
    area.selectionStart = area.selectionEnd = Math.max(0, Math.min(text.length, caret));
    area.dispatchEvent(new Event("input", { bubbles: true }));
    renderTabs();
    updateCursor();
    return true;
  }

  /* The match under the caret if the selection is on one, else the one the
     find bar is standing on. Case-insensitive, exactly like findMatches. */
  function replaceCurrent() {
    const bar = $("findBar");
    if (!bar || bar.classList.contains("hidden")) { openFind(true); return; }
    const area = $("codeArea");
    const needle = $("findInput").value;
    if (!area || !needle) return;
    const matches = findMatches();
    if (!matches.length) { updateFindCount(); return; }
    let at = matches.indexOf(area.selectionStart);
    if (at === -1) at = Math.min(FIND.index, matches.length - 1);
    const start = matches[at];
    const replacement = $("replaceInput").value;
    const next = area.value.slice(0, start) + replacement + area.value.slice(start + needle.length);
    FIND.index = at;
    if (!applyEditorText(next, start + replacement.length)) return;
    runFind(true);
    jumpMatch(0);
  }

  function replaceAllMatches() {
    const area = $("codeArea");
    const needle = $("findInput").value;
    if (!area || !needle) return;
    const result = replaceLiteral(area.value, needle, $("replaceInput").value, null);
    if (!result.count) { updateFindCount(); toast("Nothing to replace."); return; }
    if (!applyEditorText(result.text, result.end)) return;
    runFind(true);
    updateFindCount();
    toast(`Replaced ${result.count} ${result.count === 1 ? "match" : "matches"}.`);
  }

  function showMenu(x, y, items) {
    closeMenu();
    const menu = el("div", "context-menu");
    menu.id = "contextMenu";
    menu.setAttribute("role", "menu");
    items.forEach((item) => {
      if (item.separator) { menu.appendChild(el("div", "menu-sep")); return; }
      if (item.label && !item.run) { menu.appendChild(el("div", "menu-label", escapeHtml(item.label))); return; }
      const button = el("button", item.danger ? "danger" : "", escapeHtml(item.title));
      button.type = "button";
      button.setAttribute("role", "menuitem");
      button.addEventListener("click", () => { closeMenu(); item.run(); });
      menu.appendChild(button);
    });
    document.body.appendChild(menu);
    const rect = menu.getBoundingClientRect();
    menu.style.left = `${Math.max(4, Math.min(x, window.innerWidth - rect.width - 8))}px`;
    menu.style.top = `${Math.max(4, Math.min(y, window.innerHeight - rect.height - 8))}px`;
  }

  function closeMenu() {
    const menu = $("contextMenu");
    if (menu) menu.remove();
  }

  document.addEventListener("click", (event) => {
    if (!event.target.closest("#contextMenu")) closeMenu();
  });

  function tabKeys() {
    const nodes = Array.from($("tabs").querySelectorAll(".tab")).filter((tab) => !tab.classList.contains("chat-tab"));
    const keys = state.openTabs.filter((key) => key !== "chat");
    return nodes.map((node, index) => ({ node, key: keys[index] })).filter((entry) => entry.key);
  }

  function tabMenu(event, entry) {
    event.preventDefault();
    const path = keyPath(entry.key);
    const file = path ? state.files.get(path) : null;
    showMenu(event.clientX, event.clientY, [
      { title: "Close", run: () => closeTab(entry.key) },
      { title: "Close others", run: () => tabKeys().forEach((other) => { if (other.key !== entry.key) closeTab(other.key); }) },
      { title: "Close all", run: () => closeAllFileTabs(true) },
      { separator: true },
      { title: "Save", run: () => { activateTab(entry.key); void saveActiveFile(); } },
      { title: "Attach to chat", run: () => { activateTab(entry.key); attachActiveToChat(); } },
      { title: "Copy path", run: () => { if (path) copyText(path, "Path copied."); } },
      { separator: true },
      { title: "Reveal in Explorer", run: () => openActivity("explorer") },
    ]);
    return file;
  }

  function setupTabMenus() {
    $("tabs").addEventListener("contextmenu", (event) => {
      const node = event.target.closest(".tab");
      if (!node || node.classList.contains("chat-tab")) return;
      const entry = tabKeys().find((item) => item.node === node);
      if (entry) tabMenu(event, entry);
    });
    $("tabs").addEventListener("auxclick", (event) => {
      if (event.button !== 1) return;
      const node = event.target.closest(".tab");
      if (!node || node.classList.contains("chat-tab")) return;
      const entry = tabKeys().find((item) => item.node === node);
      if (entry) { event.preventDefault(); closeTab(entry.key); }
    });
  }
  function regroupSettings() {
    const nav = $("settingsNav");
    if (!nav) return;
    const labels = {
      connection: "AI providers & router", appearance: "Editor & appearance",
      context: "Workspace & context", search: "Deep search",
      privacy: "Privacy & security", about: "About",
    };
    nav.querySelectorAll("button[data-settings-section]").forEach((button) => {
      const label = labels[button.dataset.settingsSection];
      if (label) button.textContent = label;
    });
    [["Local AI", "local"], ["Agents", "agents"], ["Skills", "skills"], ["Plugins", "plugins"]].forEach(([label, view]) => {
      const button = el("button", "", label);
      button.type = "button";
      button.dataset.goto = view;
      button.title = `Open the ${label} page`;
      button.addEventListener("click", () => setView(view));
      nav.appendChild(button);
    });
    const section = $("settings-appearance");
    if (!section || $("editorPrefs")) return;
    const block = el("div", "field");
    block.id = "editorPrefs";
    block.innerHTML = '<span>Editor</span><div class="pref-row">' +
      '<label class="field"><span>Font size</span><input id="prefFontSize" type="number" min="10" max="22" step="0.5"></label>' +
      '<label class="field"><span>Tab size</span><input id="prefTabSize" type="number" min="1" max="8" step="1"></label>' +
      '</div><label class="field checkbox-field"><input id="prefWrap" type="checkbox"><span>Wrap long lines</span></label>';
    section.appendChild(block);
    $("prefFontSize").value = String(IDE.prefs.fontSize);
    $("prefTabSize").value = String(IDE.prefs.tabSize);
    $("prefWrap").checked = Boolean(IDE.prefs.wrap);
    $("prefFontSize").addEventListener("change", (event) => {
      IDE.prefs.fontSize = Math.max(10, Math.min(22, Number(event.target.value) || 12.5));
      savePrefs();
    });
    $("prefTabSize").addEventListener("change", (event) => {
      IDE.prefs.tabSize = Math.max(1, Math.min(8, Number(event.target.value) || 2));
      savePrefs();
    });
    $("prefWrap").addEventListener("change", (event) => {
      IDE.prefs.wrap = event.target.checked;
      savePrefs();
    });
  }

  function patchGlobals() {
    window.openActivity = openActivity;
    window.selectBottomTab = selectBottomTab;
    const baseSetView = window.setView;
    window.setView = function (view) {
      baseSetView(view);
      if ($("chatView") && $("aiDock") && !$("aiDock").classList.contains("hidden")) {
        $("chatView").classList.remove("hidden");
      }
      const editorVisible = !$("editorView").classList.contains("hidden");
      const pageVisible = ["home", "settings", "usage", "router", "local", "skills", "plugins", "workspaces", "agents",
        "integrations", "artifacts", "automation", "runs"]
        .some((name) => $(`${name}View`) && !$(`${name}View`).classList.contains("hidden"));
      if ($("workbenchEmpty")) $("workbenchEmpty").classList.toggle("hidden", editorVisible || pageVisible);
      updateStatus();
    };

    const baseSetSidebarMode = window.setSidebarMode;
    window.setSidebarMode = function (mode) {
      baseSetSidebarMode(mode);
      if ($("searchPane")) $("searchPane").classList.add("hidden");
      if ($("scmPane")) $("scmPane").classList.add("hidden");
      IDE.pane = mode;
    };

    const baseRenderTabs = window.renderTabs;
    window.renderTabs = function () {
      baseRenderTabs();
      const first = $("tabs") && $("tabs").firstElementChild;
      if (first) first.classList.add("chat-tab");
    };

    const baseRenderEditor = window.renderEditor;
    window.renderEditor = function () {
      baseRenderEditor();
      renderBreadcrumbs();
      paintCode();
      const file = activeFile();
      if ($("statusLang")) $("statusLang").textContent = file ? file.language : "text";
      if ($("statusIndent")) $("statusIndent").textContent = indentationLabel(file && file.content);
      updateStatusPosition();
      if ($("findBar") && !$("findBar").classList.contains("hidden")) runFind(false);
    };

    const baseUpdateCursor = window.updateCursor;
    window.updateCursor = function () {
      baseUpdateCursor();
      updateStatusPosition();
    };

    const baseApplyPanels = window.applyPanels;
    window.applyPanels = function () {
      baseApplyPanels();
      const shown = state.panelShow ? state.panelShow.right : true;
      if ($("aiDock")) $("aiDock").classList.toggle("hidden", !shown);
      if (shown && $("chatView")) $("chatView").classList.remove("hidden");
    };

    const baseApi = window.api;
    window.api = async function (path, options) {
      const result = await baseApi(path, options);
      const method = (options && options.method) || "GET";
      if (!result.ok) {
        const message = (result.data && (result.data.error || result.data.message)) || `${method} ${path} failed`;
        let where = "";
        try { where = JSON.parse((options && options.body) || "{}").path || ""; } catch { where = ""; }
        recordProblem(where, String(message));
        recordOutput(`${method} ${path} → failed (${message})`, false);
      } else if (method !== "GET") {
        recordOutput(`${method} ${path} → ok`);
      }
      return result;
    };
  }

  const COMMANDS = [
    { label: "File: Save", hint: "Ctrl+S", run: () => { void saveActiveFile(); } },
    { label: "File: Format buffer", run: () => { void formatActiveFile(); } },
    { label: "Editor: Complete symbol", hint: "Ctrl+Space", run: () => { void requestCompletions(); } },
    { label: "Editor: Go to definition", hint: "F12", run: () => { void gotoDefinition(); } },
    { label: "Editor: Go to symbol in file", hint: "Ctrl+Shift+O", run: () => { void gotoSymbol(); } },
    { label: "Editor: Find references", hint: "Shift+F12", run: () => { void findReferences(); } },
    { label: "File: Find in file", hint: "Ctrl+F", run: () => openFind() },
    { label: "File: Open folder…", run: () => openFolderDialog() },
    { label: "File: New file in Explorer", run: () => { openActivity("explorer"); if ($("newFileBtn")) $("newFileBtn").click(); } },
    { label: "Search: Find in files", hint: "Ctrl+Shift+F", run: () => openActivity("search") },
    { label: "View: Explorer", run: () => openActivity("explorer") },
    { label: "View: Source control", run: () => openActivity("scm") },
    { label: "View: Agent runs", run: () => openActivity("run") },
    { label: "View: Problems", run: () => selectBottomTab("problems") },
    { label: "View: Tasks", run: () => selectBottomTab("tasks") },
    { label: "View: Terminal", hint: "Ctrl+J", run: () => selectBottomTab("terminal") },
    { label: "View: Toggle AI panel", run: () => togglePanel("right") },
    { label: "View: Full-screen assistant", run: () => setChatMax(!state.chatMax) },
    { label: "View: Toggle sidebar", hint: "Ctrl+B", run: () => togglePanel("left") },
    { label: "AI: New thread", run: () => { if ($("newChat")) $("newChat").click(); } },
    { label: "Preferences: Open settings", run: () => openActivity("settings") },
    { label: "Preferences: Local AI", run: () => openActivity("local") },
    { label: "Preferences: Toggle theme", run: () => applyTheme(document.documentElement.dataset.theme === "light" ? "dark" : "light") },
  ];

  function openPalette() {
    $("palette").classList.remove("hidden");
    $("paletteInput").value = "";
    IDE.paletteIndex = 0;
    renderPalette();
    $("paletteInput").focus();
  }

  function closePalette() { $("palette").classList.add("hidden"); }

  function renderPalette() {
    const list = $("paletteList");
    const query = ($("paletteInput").value || "").toLowerCase().trim();
    IDE.paletteItems = COMMANDS.filter((cmd) => !query || cmd.label.toLowerCase().includes(query));
    if (!IDE.paletteItems.length) { list.innerHTML = '<p class="palette-empty">No matching command.</p>'; return; }
    if (IDE.paletteIndex >= IDE.paletteItems.length) IDE.paletteIndex = 0;
    list.innerHTML = "";
    IDE.paletteItems.forEach((cmd, index) => {
      const button = el("button", `palette-item${index === IDE.paletteIndex ? " active" : ""}`,
        `<span>${escapeHtml(cmd.label)}</span>${cmd.hint ? `<span class="hint">${escapeHtml(cmd.hint)}</span>` : ""}`);
      button.type = "button";
      button.addEventListener("click", () => { closePalette(); cmd.run(); });
      list.appendChild(button);
    });
  }

  function movePalette(delta) {
    if (!IDE.paletteItems.length) return;
    IDE.paletteIndex = (IDE.paletteIndex + delta + IDE.paletteItems.length) % IDE.paletteItems.length;
    renderPalette();
    const active = $("paletteList").querySelector(".palette-item.active");
    if (active) active.scrollIntoView({ block: "nearest" });
  }

  function runPaletteCommand() {
    const command = IDE.paletteItems[IDE.paletteIndex];
    if (!command) return;
    closePalette();
    command.run();
  }

  function setupKeyboard() {
    document.addEventListener("keydown", (event) => {
      const mod = event.ctrlKey || event.metaKey;
      const key = event.key.toLowerCase();
      if (mod && event.shiftKey && key === "p") { event.preventDefault(); openPalette(); return; }
      if (mod && event.shiftKey && key === "f") { event.preventDefault(); openActivity("search"); return; }
      if (mod && key === "f" && activeFile()) { event.preventDefault(); openFind(); return; }
      if (mod && key === "h" && activeFile()) { event.preventDefault(); openFind(true); return; }
      if (mod && key === "s") { event.preventDefault(); void saveActiveFile(); return; }
      if (mod && key === "b") { event.preventDefault(); togglePanel("left"); return; }
      if (mod && key === "j") { event.preventDefault(); togglePanel("bottom"); return; }
      if (mod && key === "w" && state.activeKey && state.activeKey !== "chat") { event.preventDefault(); closeTab(state.activeKey); return; }
      if (event.key === "F3") { event.preventDefault(); jumpMatch(event.shiftKey ? -1 : 1); return; }
      if (event.key === "Escape") {
        if ($("palette") && !$("palette").classList.contains("hidden")) { closePalette(); return; }
        if ($("findBar") && !$("findBar").classList.contains("hidden")) { closeFind(); return; }
        if (state.chatMax) { event.preventDefault(); setChatMax(false); return; }
      }
    });
  }

  function setupResizer() {
    const handle = document.querySelector(".sidebar-resizer");
    if (!handle) return;
    // Use the same panel-drag path as the dock and bottom handles so every
    // panel shares one clamp, one save key and one reset behaviour.
    try {
      const stored = localStorage.getItem("freeai-sidebar-w");
      const width = parseInt(stored, 10);
      if (width > 0 && !state.panelSize.left) {
        state.panelSize.left = width;
        document.documentElement.style.setProperty("--sidebar-w", `${state.panelSize.left}px`);
      }
    } catch { /* private mode */ }
    handle.dataset.drag = "left";
    handle.addEventListener("pointerdown", startPanelDrag);
  }

  let lastWorkspace = null;

  function tick() {
    updateStatus();
    const workspace = state.workspace && (state.workspace.path || state.workspace.root || state.workspace.name);
    if (workspace && workspace !== lastWorkspace) {
      lastWorkspace = workspace;
      void refreshScm();
    }
  }

  function boot() {
    injectBranchSymbol();
    buildActivityBar();
    // Capabilities arrive after this shell is built, so a pane that becomes
    // unavailable leaves the activity it was showing instead of staying open
    // with no button to come back to.
    window.addEventListener("sarthi:capabilities", () => {
      const active = document.querySelector(`.activity-btn[data-activity="${IDE.activity}"]`);
      if (active && active.classList.contains("hidden")) openActivity("explorer");
    });
    buildSidebarPanes();
    buildDock();
    buildBottom();
    buildStatusBar();
    buildBreadcrumbs();
    buildFindBar();
    buildPalette();
    setupCodeLayer();
    setupSearchInput();
    setupTabMenus();
    setupKeyboard();
    setupResizer();
    regroupSettings();
    patchGlobals();

    // The Assistant is this shell's main surface, so a first run opens the dock.
    // An explicit choice (closed included) is honoured — only the default changes.
    state.panelShow = defaultPanelShow((() => {
      try {
        return JSON.parse(localStorage.getItem("freeai-panel-show") || "{}") || {};
      } catch {
        return {};
      }
    })(), true);
    try {
      localStorage.setItem("freeai-panel-show", JSON.stringify(state.panelShow));
    } catch {
      /* private mode: the dock is shown for this session */
    }
    // The dock is built after app.js first applied the panels, so apply them again
    // now that it exists: a closed dock must be hidden, not laid out at 0 px.
    applyPanels();

    const workbench = el("div", "workbench-empty hidden");
    workbench.id = "workbenchEmpty";
    workbench.innerHTML = "<h2>No file open</h2><p>Open a folder, pick a file in the Explorer, or ask the assistant on the right. Everything runs on this machine.</p>";
    const actions = el("div", "empty-actions");
    [["Open folder…", () => openFolderDialog()], ["New thread", () => $("newChat").click()], ["Search files", () => openActivity("search")]].forEach(([label, run]) => {
      const button = el("button", "btn btn-quiet btn-small", label);
      button.type = "button";
      button.addEventListener("click", run);
      actions.appendChild(button);
    });
    workbench.appendChild(actions);
    document.querySelector(".main").appendChild(workbench);
    // app.js applied its first view before this element existed, and the
    // Explorer activity does not call setView. Show the home surface now when
    // no editor or page owns the main column, instead of leaving it blank.
    const editorVisible = !$("editorView").classList.contains("hidden");
    const pageVisible = ["home", "settings", "usage", "router", "local", "skills", "plugins", "workspaces", "agents",
      "integrations", "artifacts", "automation", "runs"]
      .some((name) => $(`${name}View`) && !$(`${name}View`).classList.contains("hidden"));
    workbench.classList.toggle("hidden", editorVisible || pageVisible);

    openActivity("chats");
    // An AI-first workbench starts with the assistant docked open unless the
    // user explicitly closed it in a previous session.
    if (state.panelShow && !state.panelShow.right) {
      let saved = null;
      try { saved = localStorage.getItem("freeai-panel-show"); } catch { saved = null; }
      if (!saved) togglePanel("right");
    }
    applyPrefs();
    updateStatus();
    updateProblemCounts();
    setInterval(tick, 5000);
    setTimeout(() => { if (state.workspace) void refreshScm(); }, 1500);
  }

  boot();
})();
