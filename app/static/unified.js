"use strict";

/* Sarthi Studio — unified workspace layer.
 *
 * This runs after app.js and ide.js and deliberately reuses their state and
 * endpoints. It replaces chrome, not capability: every action below calls the
 * same backend route the older surface called. The activity bar has six
 * destinations; files, search, source control, agents and every advanced
 * workspace stay reachable from Home, the palette, and contextual buttons.
 */
(() => {
  const $ = (id) => document.getElementById(id);
  const icon = (name, cls = "") =>
    `<svg class="icon${cls ? ` ${cls}` : ""}" aria-hidden="true"><use href="#i-${name}"/></svg>`;
  const esc = (value) =>
    String(value == null ? "" : value)
      .replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");

  const PREFS_KEY = "freeai-unified-prefs";
  const prefs = loadPrefs();
  let menuNode = null;
  let homeBusy = false;

  function loadPrefs() {
    const fallback = { artifactsView: "grid", artifactsTab: "mine", projectOpen: {} };
    try {
      const raw = JSON.parse(localStorage.getItem(PREFS_KEY) || "null");
      return raw && typeof raw === "object" ? Object.assign({}, fallback, raw) : fallback;
    } catch {
      return fallback;
    }
  }

  function savePrefs() {
    try { localStorage.setItem(PREFS_KEY, JSON.stringify(prefs)); } catch { /* private mode */ }
  }

  function api(path, options) {
    return window.api(path, options);
  }

  function note(text) {
    const p = document.createElement("p");
    p.className = "empty-note";
    p.textContent = text;
    return p;
  }

  function formatSize(bytes) {
    const value = Number(bytes) || 0;
    if (value < 1024) return `${value} B`;
    if (value < 1024 * 1024) return `${Math.round(value / 1024)} KB`;
    return `${(value / (1024 * 1024)).toFixed(1)} MB`;
  }

  function activeProject() {
    return state.activeProject || state.projects.find((project) => project.id === state.activeProjectId) || null;
  }

  function closeMenu() {
    if (menuNode) menuNode.remove();
    menuNode = null;
  }

  function showMenu(items, x, y) {
    closeMenu();
    const menu = document.createElement("div");
    menu.className = "unified-menu";
    menu.setAttribute("role", "menu");
    items.forEach((item) => {
      if (item.separator) {
        const line = document.createElement("div");
        line.className = "unified-menu-sep";
        menu.appendChild(line);
        return;
      }
      if (item.labelText) {
        const label = document.createElement("div");
        label.className = "unified-menu-label";
        label.textContent = item.labelText;
        menu.appendChild(label);
        return;
      }
      const button = document.createElement("button");
      button.type = "button";
      button.setAttribute("role", "menuitem");
      button.textContent = item.label;
      if (item.danger) button.className = "danger";
      button.addEventListener("click", () => {
        closeMenu();
        item.run();
      });
      menu.appendChild(button);
    });
    document.body.appendChild(menu);
    const rect = menu.getBoundingClientRect();
    menu.style.left = `${Math.max(6, Math.min(x, window.innerWidth - rect.width - 10))}px`;
    menu.style.top = `${Math.max(6, Math.min(y, window.innerHeight - rect.height - 10))}px`;
    menuNode = menu;
  }

  document.addEventListener("click", (event) => {
    if (menuNode && !event.target.closest(".unified-menu")) closeMenu();
  });
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape") closeMenu();
  });

  /* ------------------------------------------------------------------ */
  /* activity rail: six destinations, no duplicate settings buttons       */
  /* ------------------------------------------------------------------ */

  function activeRail(id) {
    document.querySelectorAll("#activityBar .activity-btn").forEach((button) => {
      const on = button.dataset.activity === id;
      button.classList.toggle("active", on);
      button.setAttribute("aria-pressed", String(on));
    });
  }

  function railIdForView(view) {
    return { home: "home", chat: "chats", workspaces: "projects", artifacts: "artifacts", integrations: "integrations", settings: "settings" }[view] || null;
  }

  function go(view) {
    window.setView(view);
    const rail = railIdForView(view);
    if (rail) activeRail(rail);
  }

  /* ------------------------------------------------------------------ */
  /* sidebar: thread hierarchy and contextual tools                       */
  /* ------------------------------------------------------------------ */

  function buildSidebarTools() {
    const pane = $("threadsPane");
    if (!pane || $("sidebarTools")) return;
    const tools = document.createElement("div");
    tools.id = "sidebarTools";
    tools.className = "sidebar-tools";
    tools.innerHTML =
      `<button type="button" class="icon-btn" data-tool="new-project" title="New project" aria-label="New project">${icon("folder")}</button>` +
      `<button type="button" class="icon-btn" data-tool="files" title="Browse project files" aria-label="Browse project files">${icon("file")}</button>` +
      `<button type="button" class="icon-btn" data-tool="search" title="Search files" aria-label="Search files">${icon("search")}</button>` +
      `<button type="button" class="icon-btn" data-tool="more" title="More sidebar tools" aria-label="More sidebar tools">${icon("menu")}</button>`;
    pane.insertBefore(tools, pane.children[1] || null);
    tools.addEventListener("click", (event) => {
      const button = event.target.closest("[data-tool]");
      if (!button) return;
      if (button.dataset.tool === "new-project") return void createProject();
      if (button.dataset.tool === "files") return window.openActivity("explorer");
      if (button.dataset.tool === "search") return window.openActivity("search");
      if (button.dataset.tool === "more") {
        const rect = button.getBoundingClientRect();
        const mode = (name) => () => {
          window.setSidebarMode(name);
          if (state.panelShow && !state.panelShow.left) window.setPanel("left", true);
        };
        showMenu([
          { label: "Index", run: mode("index") },
          { label: "Memory", run: mode("memory") },
          { label: "Skills pane", run: mode("skills") },
          { separator: true },
          { label: "Source control", run: () => window.openActivity("scm") },
        ], rect.left, rect.bottom + 4);
      }
    });
  }

  function projectIsOpen(project) {
    if (Object.prototype.hasOwnProperty.call(prefs.projectOpen, project.id)) {
      return Boolean(prefs.projectOpen[project.id]);
    }
    return project.id === state.activeProjectId;
  }

  function setProjectOpen(id, open) {
    prefs.projectOpen[id] = Boolean(open);
    savePrefs();
    drawThreadTree();
  }

  function projectForConversation(conversation) {
    return state.projects.find((project) => project.id === conversation.project_id) || null;
  }

  function threadRow(conversation) {
    const item = document.createElement("div");
    const isOpen = conversation.id === state.currentId;
    item.className = "thread-item" + (isOpen ? " active" : "");
    item.dataset.threadId = conversation.id;
    item.innerHTML =
      `${icon("chat", "thread-icon")}<span class="thread-title"></span>` +
      `<span class="thread-time"></span>` +
      `<button type="button" class="thread-menu" aria-label="Thread actions" title="Thread actions">${icon("menu")}</button>` +
      (isOpen ? `<span class="thread-open">open</span>` : "");
    item.querySelector(".thread-title").textContent = conversation.title;
    item.querySelector(".thread-time").textContent = window.relativeTime(conversation.updated_at);
    item.title = `${conversation.title} — ${window.relativeTime(conversation.updated_at)}`;
    item.addEventListener("click", (event) => {
      if (event.target.closest(".thread-menu")) return;
      window.openConversation(conversation.id);
    });
    item.querySelector(".thread-menu").addEventListener("click", (event) => {
      event.stopPropagation();
      const rect = event.currentTarget.getBoundingClientRect();
      threadMenu(conversation, rect.right, rect.bottom + 4);
    });
    item.addEventListener("contextmenu", (event) => {
      event.preventDefault();
      threadMenu(conversation, event.clientX, event.clientY);
    });
    return item;
  }

  async function patchThread(conversation, patch, success) {
    const result = await api(`/api/conversations/${encodeURIComponent(conversation.id)}/update`, {
      method: "POST",
      body: JSON.stringify(patch),
    });
    if (!result.ok) {
      window.toast(result.data.error || "Could not update that thread.");
      return false;
    }
    if (success) window.toast(success);
    await window.loadConversations();
    void refreshRightStats();
    return true;
  }

  function threadMenu(conversation, x, y) {
    const project = projectForConversation(conversation);
    const items = [
      {
        label: "Rename…",
        run: async () => {
          const title = await window.askName({
            title: "Rename thread",
            label: "Thread name",
            value: conversation.title,
            submitLabel: "Rename",
          });
          if (title && title !== conversation.title) await patchThread(conversation, { title }, "Thread renamed.");
        },
      },
      { label: "Token budget…", run: () => void window.setThreadTokenBudget(conversation) },
    ];
    const moveTargets = state.projects
      .filter((candidate) => candidate.id !== (project ? project.id : ""))
      .slice(0, 12);
    if (moveTargets.length) {
      items.push({ separator: true }, { labelText: "Move to project" });
      moveTargets.forEach((candidate) => {
        items.push({
          label: candidate.name,
          run: () => void patchThread(conversation, { project_id: candidate.id }, `Moved to ${candidate.name}.`),
        });
      });
    }
    items.push(
      { separator: true },
      {
        label: "Archive",
        run: async () => {
          const ok = await patchThread(conversation, { archived: true }, "Thread archived.");
          if (ok && state.currentId === conversation.id) {
            state.currentId = null;
            state.currentTitle = "New thread";
            window.rememberThread(null);
            $("messages").replaceChildren();
            $("welcome").classList.remove("hidden");
            window.renderTabs();
          }
        },
      },
      {
        label: "Delete…",
        danger: true,
        run: async () => {
          if (!confirm(`Delete "${conversation.title}" and its local history?`)) return;
          const result = await api(`/api/conversations/${encodeURIComponent(conversation.id)}/delete`, { method: "POST", body: "{}" });
          if (!result.ok) {
            window.toast(result.data.error || "Could not delete that thread.");
            return;
          }
          if (state.currentId === conversation.id) {
            state.currentId = null;
            state.currentTitle = "New thread";
            window.rememberThread(null);
            $("messages").replaceChildren();
            $("welcome").classList.remove("hidden");
            window.renderTabs();
          }
          await window.loadConversations();
          void refreshRightStats();
          window.toast("Thread deleted.");
        },
      },
    );
    showMenu(items, x, y);
  }

  function projectMenu(project, x, y) {
    showMenu([
      { label: "Open project", run: () => void window.switchProject(project.id) },
      { label: "Rename…", run: () => void window.renameProject(project) },
      { label: "Project model…", run: () => void window.setProjectModel(project) },
      {
        label: project.archived_at ? "Unarchive" : "Archive",
        run: () => void window.updateProject(project, { archived: !project.archived_at }),
      },
      { separator: true },
      { label: "Delete…", danger: true, run: () => void window.deleteProject(project) },
    ], x, y);
  }

  function projectNode(project, threads) {
    const node = document.createElement("section");
    node.className = "project-node" + (project.id === state.activeProjectId ? " active" : "");
    node.dataset.projectId = project.id;
    const open = projectIsOpen(project);
    const head = document.createElement("div");
    head.className = "project-node-head";
    head.innerHTML =
      `<button type="button" class="project-node-toggle" aria-expanded="${open}" title="${open ? "Collapse" : "Expand"} ${esc(project.name)}">` +
      `${icon("chevron", "project-chevron")}${icon("folder", "project-folder")}<span class="project-node-name"></span>` +
      `<span class="project-node-count">${threads.length}</span></button>` +
      `<button type="button" class="project-node-menu" aria-label="Project actions" title="Project actions">${icon("menu")}</button>`;
    head.querySelector(".project-node-name").textContent = project.name;
    head.querySelector(".project-node-toggle").addEventListener("click", () => setProjectOpen(project.id, !open));
    head.querySelector(".project-node-menu").addEventListener("click", (event) => {
      event.stopPropagation();
      const rect = event.currentTarget.getBoundingClientRect();
      projectMenu(project, rect.right, rect.bottom + 4);
    });
    head.addEventListener("contextmenu", (event) => {
      event.preventDefault();
      projectMenu(project, event.clientX, event.clientY);
    });
    node.appendChild(head);
    if (open) {
      const body = document.createElement("div");
      body.className = "project-node-threads";
      if (!threads.length) body.appendChild(note("No threads yet."));
      threads.forEach((conversation) => body.appendChild(threadRow(conversation)));
      node.appendChild(body);
    }
    return node;
  }

  function drawThreadTree() {
    const box = $("conversationList");
    if (!box) return;
    box.replaceChildren();
    const filterInput = $("threadFilter");
    const conversations = window.filterConversations(state.conversations, filterInput ? filterInput.value : "");
    if (!state.conversations.length) {
      box.appendChild(note("No threads yet. Start a chat, or open a project to begin."));
      return;
    }
    const known = new Set(state.projects.map((project) => project.id));
    const unknown = new Map();
    conversations.forEach((conversation) => {
      const id = conversation.project_id || "";
      if (id && known.has(id)) return;
      const key = id || "__none";
      if (!unknown.has(key)) {
        unknown.set(key, { name: conversation.project || "Independent chats", threads: [] });
      }
      unknown.get(key).threads.push(conversation);
    });
    let shown = 0;
    const independent = unknown.get("__none");
    if (independent) {
      const node = document.createElement("section");
      node.className = "project-node independent";
      const head = document.createElement("div");
      head.className = "project-node-head";
      head.innerHTML = `<div class="project-node-toggle static" title="Independent chats">${icon("chat", "project-folder")}<span class="project-node-name">Independent chats</span><span class="project-node-count">${independent.threads.length}</span></div>`;
      node.appendChild(head);
      const body = document.createElement("div");
      body.className = "project-node-threads";
      independent.threads.forEach((conversation) => body.appendChild(threadRow(conversation)));
      node.appendChild(body);
      box.appendChild(node);
      shown += independent.threads.length;
    }
    state.projects.forEach((project) => {
      const threads = conversations.filter((conversation) => conversation.project_id === project.id);
      if (filterInput && filterInput.value.trim() && !threads.length) return;
      box.appendChild(projectNode(project, threads));
      shown += threads.length;
    });
    unknown.forEach((group, key) => {
      if (key === "__none") return;
      const node = document.createElement("section");
      node.className = "project-node independent";
      const head = document.createElement("div");
      head.className = "project-node-head";
      head.innerHTML = `<div class="project-node-toggle static" title="${esc(group.name)}">${icon("folder", "project-folder")}<span class="project-node-name">${esc(group.name)}</span><span class="project-node-count">${group.threads.length}</span></div>`;
      node.appendChild(head);
      const body = document.createElement("div");
      body.className = "project-node-threads";
      group.threads.forEach((conversation) => body.appendChild(threadRow(conversation)));
      node.appendChild(body);
      box.appendChild(node);
      shown += group.threads.length;
    });
    if (!shown) box.appendChild(note("No thread matches that filter."));
  }

  // app.js resolves this global binding from loadConversations/setSidebarMode.
  window.renderConversations = drawThreadTree;
  window.renderThreadPaneHead = function () {
    const label = $("threadPaneLabel");
    if (label) label.textContent = "Workspace";
    const scope = $("threadScopeBtn");
    if (scope) {
      scope.hidden = true;
      scope.setAttribute("aria-hidden", "true");
    }
  };

  /* ------------------------------------------------------------------ */
  /* home                                                               */
  /* ------------------------------------------------------------------ */

  const TOOLS = [
    ["Agents", "agents", "user", "Saved agent profiles and runs"],
    ["Automation", "automation", "undo", "Workflows and schedules"],
    ["Runs", "runs", "play", "Agent run history"],
    ["Missions", "missions", "spark", "Coordinated multi-agent work"],
    ["Quality", "quality", "layers", "Checks, gates and regressions"],
    ["DevOps", "devops", "cube", "Pipelines, environments and health"],
    ["Team", "collab", "user", "Members, discussions and notifications"],
    ["Security", "security", "shield", "Scans, incidents and audit"],
    ["Knowledge", "knowledge", "spark", "Memory, lessons and documents"],
    ["Marketplace", "marketplace", "cube", "Local ecosystem registry"],
    ["Performance", "performance", "chart", "Measured resources and speed"],
    ["Plugins", "plugins", "cube", "Extensions, skills and registries"],
    ["Local AI", "local", "cpu", "Models on this computer"],
    ["Skills", "skills", "spark", "SKILL.md instruction packs"],
  ];

  function statCard(label, value, detail) {
    return `<div class="home-stat"><span>${esc(label)}</span><strong>${esc(value)}</strong>${detail ? `<small>${esc(detail)}</small>` : ""}</div>`;
  }

  async function renderHome() {
    if (homeBusy) return;
    homeBusy = true;
    try {
      const [conversations, projects, files, usage] = await Promise.all([
        api("/api/conversations?scope=all&include_archived=1"),
        api("/api/projects"),
        state.workspace ? api("/api/workspace/files") : Promise.resolve({ ok: true, data: { files: [] } }),
        api("/api/usage"),
      ]);
      const all = conversations.ok && Array.isArray(conversations.data) ? conversations.data : [];
      const active = all.filter((thread) => !thread.archived_at);
      const projectRows = projects.ok && Array.isArray(projects.data.projects) ? projects.data.projects : state.projects;
      const fileRows = files.ok && Array.isArray(files.data.files) ? files.data.files : [];
      const project = activeProject();
      const hour = new Date().getHours();
      const greeting = hour < 12 ? "Good morning" : hour < 18 ? "Good afternoon" : "Good evening";
      if ($("homeGreeting")) $("homeGreeting").textContent = `${greeting}${project ? `, ${project.name}` : ""}.`;
      if ($("homeSubtitle")) {
        $("homeSubtitle").textContent = active.length
          ? `${active.length} active ${active.length === 1 ? "thread" : "threads"} across ${projectRows.length} ${projectRows.length === 1 ? "project" : "projects"}.`
          : "Start a chat, open a project, or connect a model provider.";
      }
      if ($("homeStats")) {
        $("homeStats").innerHTML = [
          statCard("Chats", String(all.length), "all conversations"),
          statCard("Projects", String(projectRows.length), state.workspace ? "folder open" : "no folder open"),
          statCard("Threads", String(active.length), `${all.length - active.length} archived`),
          statCard("Artifacts", String(fileRows.length), state.workspace ? "workspace files" : "open a folder"),
        ].join("");
      }
      const recent = $("homeRecent");
      if (recent) {
        recent.replaceChildren();
        if (!active.length) recent.appendChild(note("No conversations yet. Your first chat will appear here."));
        active.slice(0, 6).forEach((conversation) => {
          const row = document.createElement("button");
          row.type = "button";
          row.className = "home-recent-row";
          row.innerHTML = `<span class="home-recent-icon">${icon("chat")}</span><span class="home-recent-main"><strong>${esc(conversation.title)}</strong><small>${esc(conversation.project || "No project")} · ${esc(window.relativeTime(conversation.updated_at))}</small></span>${icon("chevron", "home-recent-go")}`;
          row.title = `${conversation.title} — ${conversation.project || "No project"} · ${window.relativeTime(conversation.updated_at)}`;
          row.addEventListener("click", () => void window.openConversation(conversation.id));
          recent.appendChild(row);
        });
      }
      const projectHost = $("homeProjects");
      if (projectHost) {
        projectHost.replaceChildren();
        if (!projectRows.length) projectHost.appendChild(note("No projects yet. Create one to group threads around a folder."));
        projectRows.slice(0, 6).forEach((entry) => {
          const count = all.filter((thread) => thread.project_id === entry.id && !thread.archived_at).length;
          const row = document.createElement("button");
          row.type = "button";
          row.className = "home-project-row";
          row.innerHTML = `<span class="home-project-icon">${icon("folder")}</span><span class="home-recent-main"><strong>${esc(entry.name)}</strong><small>${count} ${count === 1 ? "thread" : "threads"} · ${esc(entry.folder_path || "no folder")}</small></span>${icon("chevron", "home-recent-go")}`;
          row.title = `${entry.name} — ${count} ${count === 1 ? "thread" : "threads"} · ${entry.folder_path || "no folder"}`;
          row.addEventListener("click", () => void window.switchProject(entry.id));
          projectHost.appendChild(row);
        });
      }
      const tools = $("homeTools");
      if (tools) {
        tools.replaceChildren();
        TOOLS.forEach(([label, view, glyph, description]) => {
          const button = document.createElement("button");
          button.type = "button";
          button.className = "home-tool";
          button.innerHTML = `<span class="home-tool-icon">${icon(glyph)}</span><span><strong>${esc(label)}</strong><small>${esc(description)}</small></span>`;
          button.addEventListener("click", () => go(view));
          tools.appendChild(button);
        });
      }
      // Usage is already rendered by the right panel; this keeps the home
      // subtitle honest about provider state without inventing a connection.
      if (!usage.ok && $("homeSubtitle")) {
        $("homeSubtitle").textContent += " Provider usage is currently unavailable.";
      }
    } finally {
      homeBusy = false;
    }
  }

  function wireHome() {
    const bind = (id, handler) => {
      const button = $(id);
      if (button) button.addEventListener("click", handler);
    };
    bind("homeNewChat", () => {
      window.setView("chat");
      const button = $("newChat");
      if (button) button.click();
    });
    bind("homeNewProject", () => void window.createProject());
    bind("homeOpenFolder", () => window.openFolderDialog());
    bind("homeAllChats", () => window.openActivity("chats"));
    bind("homeAllProjects", () => go("workspaces"));
  }

  function renderChatHead() {
    if ($("chatThreadTitle")) {
      const title = state.currentTitle || "New thread";
      $("chatThreadTitle").textContent = title;
      $("chatThreadTitle").title = title;
    }
    if ($("chatProjectLabel")) {
      const project = activeProject();
      const label = project ? project.name : "Chat";
      $("chatProjectLabel").textContent = label;
      $("chatProjectLabel").title = label;
    }
    if ($("chatThreadModel")) {
      const model = state.model || ($("modelChip") ? $("modelChip").textContent : "auto");
      $("chatThreadModel").textContent = model;
      $("chatThreadModel").title = model;
    }
  }

  /* ------------------------------------------------------------------ */
  /* right information panel                                            */
  /* ------------------------------------------------------------------ */

  function buildRightStats() {
    const body = $("aiWorkspaceHost") || $("rightBody");
    if (!body || $("rightWorkspace")) return;
    const title = document.querySelector("#rightPanel .panel-title");
    if (title) title.textContent = "Workspace";
    const panel = document.createElement("section");
    panel.id = "rightWorkspace";
    panel.className = "right-workspace";
    panel.innerHTML =
      `<div class="right-stats" id="rightStats">` +
      `<div class="right-stat"><span>Chats</span><strong id="rightChatCount">—</strong></div>` +
      `<div class="right-stat"><span>Projects</span><strong id="rightProjectCount">—</strong></div>` +
      `<div class="right-stat"><span>Threads</span><strong id="rightThreadCount">—</strong></div>` +
      `<div class="right-stat"><span>Artifacts</span><strong id="rightArtifactCount">—</strong></div>` +
      `</div><div class="right-context" id="rightContext"></div>`;
    body.prepend(panel);
  }

  async function refreshRightStats() {
    if (!state.panelShow || !state.panelShow.right) return;
    const [conversations, projects, files, usage] = await Promise.all([
      api("/api/conversations?scope=all&include_archived=1"),
      api("/api/projects"),
      state.workspace ? api("/api/workspace/files") : Promise.resolve({ ok: true, data: { files: [] } }),
      api("/api/usage"),
    ]);
    const all = conversations.ok && Array.isArray(conversations.data) ? conversations.data : [];
    const active = all.filter((thread) => !thread.archived_at);
    const projectRows = projects.ok && Array.isArray(projects.data.projects) ? projects.data.projects : state.projects;
    const fileRows = files.ok && Array.isArray(files.data.files) ? files.data.files : [];
    if ($("rightChatCount")) $("rightChatCount").textContent = String(all.length);
    if ($("rightProjectCount")) $("rightProjectCount").textContent = String(projectRows.length);
    if ($("rightThreadCount")) $("rightThreadCount").textContent = String(active.length);
    if ($("rightArtifactCount")) $("rightArtifactCount").textContent = String(fileRows.length);
    const context = $("rightContext");
    if (context) {
      const project = activeProject();
      const requests = usage.ok && Array.isArray(usage.data.requests) ? usage.data.requests : [];
      const lastOk = requests.find((row) => row.status === "ok");
      const model = lastOk && lastOk.model ? lastOk.model : state.model || "—";
      const provider = lastOk && lastOk.provider ? lastOk.provider : "—";
      const workspaceTitle = state.workspace ? state.workspace.path : "";
      context.innerHTML =
        `<div class="right-context-row"><span>Project</span><strong title="${esc(project ? project.name : "No active project")}">${esc(project ? project.name : "No active project")}</strong></div>` +
        `<div class="right-context-row"><span>Model</span><strong title="${esc(model)}">${esc(model)}</strong></div>` +
        `<div class="right-context-row"><span>Provider</span><strong title="${esc(provider)}">${esc(provider)}</strong></div>` +
        `<div class="right-context-row"><span>Workspace</span><strong title="${esc(workspaceTitle)}">${esc(state.workspace ? state.workspace.name : "No folder open")}</strong></div>`;
    }
  }
  window.refreshWorkspaceStats = refreshRightStats;

  /* ------------------------------------------------------------------ */
  /* artifacts gallery                                                   */
  /* ------------------------------------------------------------------ */

  const KIND_LABELS = {
    document: "Document",
    code: "Code",
    spreadsheet: "Spreadsheet",
    presentation: "Presentation",
    website: "Website",
    design: "Design",
    other: "File",
  };

  function artifactKind(file) {
    const ext = String(file.ext || (file.path || "").split(".").pop() || "").toLowerCase();
    if (["md", "txt", "pdf", "doc", "docx", "rtf"].includes(ext)) return "document";
    if (["csv", "tsv", "xls", "xlsx", "ods"].includes(ext)) return "spreadsheet";
    if (["ppt", "pptx", "key", "odp"].includes(ext)) return "presentation";
    if (["html", "htm", "astro", "css"].includes(ext)) return "website";
    if (["svg", "fig", "sketch", "png", "jpg", "jpeg", "webp", "gif"].includes(ext)) return "design";
    if (["rs", "js", "mjs", "ts", "tsx", "jsx", "py", "go", "java", "c", "cc", "cpp", "h", "sql", "json", "toml", "yaml", "yml", "sh"].includes(ext)) return "code";
    return "other";
  }

  function buildArtifactsToolbar() {
    const view = $("artifactsView");
    const list = $("artifactsList");
    if (!view || !list || $("artifactToolbar")) return;
    const toolbar = document.createElement("div");
    toolbar.id = "artifactToolbar";
    toolbar.className = "page-toolbar";
    toolbar.innerHTML =
      `<div class="segmented-tabs" role="tablist" aria-label="Artifact source">` +
      `<button type="button" class="segment-tab active" data-artifact-tab="mine" role="tab" aria-selected="true">Your artifacts</button>` +
      `<button type="button" class="segment-tab" data-artifact-tab="shared" role="tab" aria-selected="false">Shared with you</button></div>` +
      `<label class="toolbar-search">${icon("search")}<input id="artifactSearch" type="search" placeholder="Search artifacts…" aria-label="Search artifacts" autocomplete="off"></label>` +
      `<select id="artifactKind" class="toolbar-select" aria-label="Filter by type"><option value="">All types</option></select>` +
      `<div class="toolbar-actions"><button type="button" class="icon-btn" id="artifactGrid" title="Grid view" aria-label="Grid view">${icon("layers")}</button>` +
      `<button type="button" class="icon-btn" id="artifactList" title="List view" aria-label="List view">${icon("menu")}</button></div>` +
      `<span id="artifactCount" class="muted"></span>`;
    list.parentNode.insertBefore(toolbar, list);
    toolbar.querySelectorAll("[data-artifact-tab]").forEach((button) => {
      button.addEventListener("click", () => {
        prefs.artifactsTab = button.dataset.artifactTab;
        savePrefs();
        toolbar.querySelectorAll("[data-artifact-tab]").forEach((tab) => {
          const on = tab === button;
          tab.classList.toggle("active", on);
          tab.setAttribute("aria-selected", String(on));
        });
        void renderArtifactsGallery();
      });
    });
    $("artifactSearch").addEventListener("input", () => void renderArtifactsGallery());
    $("artifactKind").addEventListener("change", () => void renderArtifactsGallery());
    $("artifactGrid").addEventListener("click", () => setArtifactView("grid"));
    $("artifactList").addEventListener("click", () => setArtifactView("list"));
    setArtifactView(prefs.artifactsView || "grid");
  }

  function setArtifactView(mode) {
    prefs.artifactsView = mode === "list" ? "list" : "grid";
    savePrefs();
    const host = $("artifactsList");
    if (host) host.classList.toggle("artifacts-list", prefs.artifactsView === "list");
    if ($("artifactGrid")) $("artifactGrid").classList.toggle("active", prefs.artifactsView === "grid");
    if ($("artifactList")) $("artifactList").classList.toggle("active", prefs.artifactsView === "list");
  }

  async function renderArtifactsGallery() {
    // setView and the refresh button can both ask for a render; only the newest
    // request is allowed to write cards, or the gallery doubles every file.
    const seq = (renderArtifactsGallery.seq || 0) + 1;
    renderArtifactsGallery.seq = seq;
    const host = $("artifactsList");
    if (!host) return;
    host.replaceChildren();
    if (prefs.artifactsTab === "shared") {
      host.appendChild(note("Nothing has been shared with you. Artifacts are files in this workspace and stay on this computer."));
      if ($("artifactCount")) $("artifactCount").textContent = "0";
      return;
    }
    if (!state.workspace) {
      host.appendChild(note("Open a folder to see its artifacts. Nothing outside that folder is listed."));
      if ($("artifactCount")) $("artifactCount").textContent = "0";
      return;
    }
    const result = await api("/api/workspace/files");
    if (seq !== renderArtifactsGallery.seq) return;
    if (!result.ok) {
      host.appendChild(note(result.data.error || "The artifact list could not be read."));
      return;
    }
    const all = Array.isArray(result.data.files) ? result.data.files : [];
    const kinds = [...new Set(all.map(artifactKind))].sort();
    const select = $("artifactKind");
    if (select) {
      const previous = select.value;
      select.replaceChildren();
      const allOption = document.createElement("option");
      allOption.value = "";
      allOption.textContent = "All types";
      select.appendChild(allOption);
      kinds.forEach((kindName) => {
        const option = document.createElement("option");
        option.value = kindName;
        option.textContent = KIND_LABELS[kindName] || kindName;
        select.appendChild(option);
      });
      select.value = kinds.includes(previous) ? previous : "";
    }
    const query = ($("artifactSearch") ? $("artifactSearch").value : "").trim().toLowerCase();
    const kind = select ? select.value : "";
    const files = all
      .filter((file) => !kind || artifactKind(file) === kind)
      .filter((file) => !query || `${file.path} ${file.ext || ""}`.toLowerCase().includes(query))
      .sort((a, b) => String(a.path).localeCompare(String(b.path)));
    if ($("artifactCount")) {
      $("artifactCount").textContent = `${files.length} of ${all.length}${result.data.truncated ? " · first page" : ""}`;
    }
    if (!files.length) {
      host.appendChild(note(all.length ? "No artifact matches those filters." : "No readable files in the open folder."));
      return;
    }
    const selected = window.SaarthiWorkspace ? window.SaarthiWorkspace.get().selectedArtifact : null;
    files.forEach((file) => {
      const kindName = artifactKind(file);
      const card = document.createElement("article");
      card.className = "artifact-card" + (selected === file.path ? " selected" : "");
      card.tabIndex = 0;
      card.setAttribute("role", "button");
      card.setAttribute("aria-label", `Preview ${file.name || file.path}`);
      card.innerHTML =
        `<div class="artifact-preview">${icon(kindName === "code" ? "file" : kindName === "design" ? "spark" : kindName === "website" ? "layers" : "file")}<span>${esc(String(file.ext || KIND_LABELS[kindName] || "file").toUpperCase())}</span></div>` +
        `<div class="artifact-copy"><strong title="${esc(file.path)}">${esc(file.name || String(file.path).split("/").pop())}</strong><small>${esc(KIND_LABELS[kindName] || "File")} · ${esc(formatSize(file.size))}</small><span title="${esc(file.path)}">${esc(file.path)}</span></div>` +
        `<div class="artifact-actions"><button type="button" class="btn btn-quiet btn-small" data-artifact-open>${icon("file")}Open</button><button type="button" class="btn btn-quiet btn-small" data-artifact-preview>Preview</button></div>`;
      const preview = () => void openArtifactPreview(file);
      card.addEventListener("click", (event) => {
        if (!event.target.closest("button")) preview();
      });
      card.addEventListener("keydown", (event) => {
        if (event.key === "Enter" || event.key === " ") {
          event.preventDefault();
          preview();
        }
      });
      card.querySelector("[data-artifact-open]").addEventListener("click", (event) => {
        event.stopPropagation();
        void window.openFile(file.path, { switchTo: true });
      });
      card.querySelector("[data-artifact-preview]").addEventListener("click", (event) => {
        event.stopPropagation();
        preview();
      });
      host.appendChild(card);
    });
  }
  window.renderArtifacts = renderArtifactsGallery;

  /* ------------------------------------------------------------------ */
  /* artifact preview, export and file operations                        */
  /* ------------------------------------------------------------------ */

  let artifactDialog = null;
  let artifactFocusReturn = null;

  function artifactExtension(path) {
    return String(path || "").split(".").pop().toLowerCase();
  }

  function artifactModalNode() {
    if (artifactDialog) return artifactDialog;
    const modal = document.createElement("div");
    modal.id = "artifactModal";
    modal.className = "modal hidden";
    modal.setAttribute("role", "dialog");
    modal.setAttribute("aria-modal", "true");
    modal.setAttribute("aria-labelledby", "artifactModalTitle");
    modal.innerHTML =
      `<div class="modal-card artifact-modal-card">` +
      `<header class="modal-head"><div class="artifact-modal-heading"><h2 id="artifactModalTitle">Artifact</h2><small id="artifactModalPath"></small></div>` +
      `<button type="button" class="icon-btn" data-artifact-close aria-label="Close artifact preview">${icon("close")}</button></header>` +
      `<div id="artifactModalBody" class="artifact-modal-body"></div>` +
      `<div id="artifactModalNotice" class="notice hidden" role="status"></div>` +
      `<footer class="modal-foot artifact-modal-actions">` +
      `<a class="btn btn-quiet btn-small" id="artifactDownload" download>${icon("arrow")}Download</a>` +
      `<button type="button" class="btn btn-quiet btn-small" data-artifact-copy>Copy</button>` +
      `<button type="button" class="btn btn-quiet btn-small" data-artifact-edit>Open in editor</button>` +
      `<span class="artifact-modal-spacer"></span>` +
      `<button type="button" class="btn btn-quiet btn-small" data-artifact-rename>Rename</button>` +
      `<button type="button" class="btn btn-quiet btn-small danger" data-artifact-delete>Delete</button>` +
      `<button type="button" class="btn btn-accent btn-small" data-artifact-close>Close</button>` +
      `</footer></div>`;
    document.body.appendChild(modal);
    modal.addEventListener("click", (event) => {
      if (event.target === modal) closeArtifactPreview();
    });
    modal.addEventListener("keydown", (event) => {
      if (event.key !== "Tab") return;
      const focusable = [...modal.querySelectorAll("a[href], button:not([disabled]), [tabindex]:not([tabindex='-1'])")]
        .filter((node) => node.offsetParent !== null);
      if (!focusable.length) return;
      const first = focusable[0];
      const last = focusable[focusable.length - 1];
      if (event.shiftKey && document.activeElement === first) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && document.activeElement === last) {
        event.preventDefault();
        first.focus();
      }
    });
    modal.querySelectorAll("[data-artifact-close]").forEach((button) => {
      button.addEventListener("click", closeArtifactPreview);
    });
    artifactDialog = modal;
    return modal;
  }

  function closeArtifactPreview() {
    if (!artifactDialog) return;
    artifactDialog.classList.add("hidden");
    const focus = artifactFocusReturn;
    artifactFocusReturn = null;
    if (focus && document.contains(focus)) focus.focus();
  }

  function artifactNotice(text, tone = "error") {
    if (!artifactDialog) return;
    const box = $("artifactModalNotice");
    if (!box) return;
    box.textContent = text || "";
    box.className = `notice ${text ? tone : "hidden"}`;
  }

  function renderArtifactPreview(preview, file) {
    const modal = artifactModalNode();
    const body = $("artifactModalBody");
    const name = file && file.name ? file.name : String(preview.path || "").split("/").pop();
    $("artifactModalTitle").textContent = name || "Artifact";
    $("artifactModalPath").textContent = preview.path || "";
    $("artifactModalPath").title = preview.path || "";
    artifactNotice("");
    body.replaceChildren();
    const ext = artifactExtension(preview.path);
    const isMarkdown = ext === "md" || ext === "markdown";
    if (preview.kind === "image" && preview.data_url) {
      const img = document.createElement("img");
      img.className = "artifact-image";
      img.src = preview.data_url;
      img.alt = name || "Artifact preview";
      body.appendChild(img);
    } else if (preview.kind === "text") {
      if (isMarkdown && typeof window.renderMarkdown === "function") {
        const article = document.createElement("article");
        article.className = "artifact-markdown";
        article.innerHTML = window.renderMarkdown(preview.content || "");
        body.appendChild(article);
      } else {
        const pre = document.createElement("pre");
        pre.className = "artifact-code";
        const code = document.createElement("code");
        code.className = `hljs language-${preview.language || "text"}`;
        if (typeof window.highlightCode === "function") {
          code.innerHTML = window.highlightCode(preview.content || "", preview.language || "text");
        } else {
          code.textContent = preview.content || "";
        }
        pre.appendChild(code);
        body.appendChild(pre);
      }
    } else {
      const empty = document.createElement("div");
      empty.className = "artifact-binary";
      empty.innerHTML = `${icon("file")}<strong>${esc(name || "Binary file")}</strong>` +
        `<p>${esc(preview.mime || "application/octet-stream")} · ${esc(formatSize(preview.size))}. This type has no inline preview; download or open it with a matching application.</p>`;
      body.appendChild(empty);
    }
    $("artifactDownload").href = `/api/workspace/download?path=${encodeURIComponent(preview.path)}`;
    $("artifactDownload").setAttribute("download", name || "artifact");
    const copy = modal.querySelector("[data-artifact-copy]");
    copy.classList.toggle("hidden", preview.kind !== "text");
    copy.onclick = () => {
      if (preview.kind === "text") window.copyText(preview.content || "", "Artifact copied.");
    };
    const edit = modal.querySelector("[data-artifact-edit]");
    edit.classList.toggle("hidden", preview.kind !== "text");
    edit.onclick = () => {
      closeArtifactPreview();
      void window.openFile(preview.path, { switchTo: true });
    };
    modal.querySelector("[data-artifact-rename]").onclick = () => void renameArtifact(preview.path);
    modal.querySelector("[data-artifact-delete]").onclick = () => void deleteArtifact(preview.path);
    modal.classList.remove("hidden");
    modal.querySelector("[data-artifact-close]").focus();
  }

  async function openArtifactPreview(file) {
    const path = typeof file === "string" ? file : file && file.path;
    if (!path) return;
    artifactFocusReturn = document.activeElement;
    if (window.SaarthiWorkspace) window.SaarthiWorkspace.set({ selectedArtifact: path });
    const result = await api(`/api/workspace/preview?path=${encodeURIComponent(path)}`);
    if (!result.ok) {
      window.toast(result.data.error || "That artifact could not be previewed.");
      return;
    }
    renderArtifactPreview(result.data, typeof file === "object" ? file : { path });
    if (state.view === "artifacts") void renderArtifactsGallery();
  }
  window.previewArtifact = openArtifactPreview;

  async function renameArtifact(path) {
    const current = String(path || "").split("/").pop();
    const name = await window.askName({
      title: "Rename artifact",
      label: "New file name",
      value: current,
      submitLabel: "Rename",
    });
    if (!name || name === current) return;
    const parent = String(path).includes("/") ? String(path).slice(0, String(path).lastIndexOf("/")) : "";
    const target = parent ? `${parent}/${name}` : name;
    const result = await api("/api/workspace/rename", {
      method: "POST",
      confirmApproval: true,
      body: JSON.stringify({ from: path, to: target }),
    });
    if (!result.ok) return void artifactNotice(result.data.error || "Could not rename that artifact.");
    if (window.SaarthiWorkspace) window.SaarthiWorkspace.set({ selectedArtifact: target });
    if (typeof window.remapOpenPaths === "function") window.remapOpenPaths(path, target);
    closeArtifactPreview();
    window.toast("Artifact renamed.");
    if (state.view === "artifacts") await renderArtifactsGallery();
    void refreshRightStats();
    if (typeof window.refreshTree === "function") await window.refreshTree();
  }

  async function deleteArtifact(path) {
    const name = String(path || "").split("/").pop();
    if (!confirm(`Delete "${name}" from disk? This cannot be undone.`)) return;
    const result = await api("/api/workspace/delete", {
      method: "POST",
      confirmApproval: true,
      body: JSON.stringify({ path }),
    });
    if (!result.ok) return void artifactNotice(result.data.error || "Could not delete that artifact.");
    if (window.SaarthiWorkspace) window.SaarthiWorkspace.set({ selectedArtifact: null });
    if (typeof window.closeTabsUnder === "function") window.closeTabsUnder(path);
    closeArtifactPreview();
    window.toast("Artifact deleted.");
    if (state.view === "artifacts") await renderArtifactsGallery();
    void refreshRightStats();
    if (typeof window.refreshTree === "function") await window.refreshTree();
  }

  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && artifactDialog && !artifactDialog.classList.contains("hidden")) {
      closeArtifactPreview();
    }
  });

  /* ------------------------------------------------------------------ */
  /* integrations workspace                                             */
  /* ------------------------------------------------------------------ */

  function integrationStatus(row) {
    const status = row.status || (row.enabled ? "configured" : "disconnected");
    const label = status === "connected" ? "Connected" : status === "auth_required" ? "Needs auth" : status === "failed" ? "Failed" : status === "configured" ? "Configured" : row.enabled ? "Enabled" : "Disabled";
    const tone = status === "connected" ? "ok" : status === "failed" ? "bad" : status === "auth_required" ? "warn" : "";
    return { status, label, tone };
  }

  let integrationData = null;
  let integrationFilter = { query: "", category: "" };
  let jarvisConnectionData = null;

  function buildIntegrationsWorkspace() {
    const view = $("integrationsView");
    if (!view || $("integrationWorkspace")) return;
    const page = view.querySelector(".page");
    if (!page) return;
    page.innerHTML =
      `<header class="page-head"><p class="eyebrow">Real connections, real states</p><h1>Integrations</h1>` +
      `<p>Connect the tools this Studio can actually reach. A connection is marked connected only after a real test succeeds; unsupported connector types are named instead of simulated.</p></header>` +
      `<div class="page-toolbar"><label class="toolbar-search">${icon("search")}<input id="integrationWorkspaceSearch" type="search" placeholder="Search integrations…" aria-label="Search integrations" autocomplete="off"></label>` +
      `<select id="integrationWorkspaceCategory" class="toolbar-select" aria-label="Filter integrations by category"><option value="">All categories</option></select>` +
      `<button type="button" class="btn btn-quiet btn-small" id="integrationWorkspaceRefresh">${icon("undo")}Refresh</button>` +
      `<span id="integrationWorkspaceCount" class="muted"></span></div>` +
      `<div id="integrationWorkspaceSummary" class="stats-grid"></div>` +
      `<section class="card form-card jarvis-connection-card" id="jarvisConnectionCard" aria-labelledby="jarvisConnectionTitle">` +
      `<div class="jarvis-connection-head"><div><h2 class="form-group-title" id="jarvisConnectionTitle">JARVIS connection</h2>` +
      `<p class="field-note">Live status from the Host API authentication path. Connected means an authenticated JARVIS request has been received and answered successfully.</p></div>` +
      `<button type="button" class="btn btn-quiet btn-small" id="jarvisConnectionRefresh">${icon("undo")}Refresh</button></div>` +
      `<div id="jarvisConnectionSummary" class="jarvis-connection-summary"></div>` +
      `<details class="jarvis-connection-details" id="jarvisConnectionDetails"><summary>Connection details</summary><div id="jarvisConnectionDetailsBody" class="jarvis-connection-details-body"></div></details>` +
      `</section>` +
      `<section class="card form-card" aria-labelledby="connectedTitle"><h2 class="form-group-title" id="connectedTitle">Connected</h2><div id="connectedIntegrations" class="integration-grid"></div></section>` +
      `<section class="card form-card" aria-labelledby="catalogTitle"><h2 class="form-group-title" id="catalogTitle">Available integrations</h2><div id="integrationWorkspaceList" class="integration-grid"></div></section>` +
      `<section class="card form-card" aria-labelledby="connectTitle"><h2 class="form-group-title" id="connectTitle">Connect an integration</h2><p class="field-note">These connector types are implemented in this build. Configuring one opens the real credential form; it is listed as connected only after its test succeeds.</p><div id="connectCatalog" class="integration-grid"></div></section>` +
      `<section class="card form-card" aria-labelledby="unavailableTitle"><h2 class="form-group-title" id="unavailableTitle">Not available in this build</h2><div id="unavailableIntegrations" class="list-block"></div></section>`;
    $("integrationWorkspaceSearch").addEventListener("input", (event) => {
      integrationFilter.query = event.target.value;
      renderIntegrationsWorkspace();
    });
    $("integrationWorkspaceCategory").addEventListener("change", (event) => {
      integrationFilter.category = event.target.value;
      renderIntegrationsWorkspace();
    });
    $("integrationWorkspaceRefresh").addEventListener("click", () => void loadIntegrationsWorkspace());
    const jarvisRefresh = $("jarvisConnectionRefresh");
    if (jarvisRefresh) jarvisRefresh.addEventListener("click", () => void loadJarvisConnection());
  }

  async function loadJarvisConnection() {
    if (!document.getElementById("jarvisConnectionSummary")) return;
    const result = await api("/api/jarvis-connection");
    if (!result.ok) {
      const summary = $("jarvisConnectionSummary");
      if (summary) summary.innerHTML = `<p class="jarvis-connection-failure">JARVIS connection status could not be read: ${esc(result.data && result.data.error ? result.data.error : "local server did not answer")}</p>`;
      return;
    }
    jarvisConnectionData = result.data;
    renderJarvisConnection();
  }

  function renderJarvisConnection() {
    const data = jarvisConnectionData;
    if (!data) return;
    const status = data.status || "disconnected";
    const label = typeof window.jarvisConnectionLabel === "function" ? window.jarvisConnectionLabel(status) : (data.label || status);
    const tone = typeof window.jarvisConnectionTone === "function" ? window.jarvisConnectionTone(status) : "";
    const fmt = (ms) => (typeof window.formatJarvisTime === "function" ? window.formatJarvisTime(ms) : (ms ? new Date(Number(ms)).toLocaleString() : "never"));
    const host = data.host_api || {};
    const auth = data.authentication || {};
    const client = data.client;
    const failure = data.failure_reason || data.error || "";
    const summary = $("jarvisConnectionSummary");
    if (summary) {
      summary.innerHTML =
        `<div class="jarvis-connection-status"><span class="integration-status ${tone}"><span class="dot ${tone}"></span>${esc(label)}</span>` +
        `<p class="jarvis-connection-failure${failure ? "" : " hidden"}">${esc(failure)}</p></div>` +
        `<dl class="jarvis-connection-grid">` +
        `<div><dt>JARVIS connection</dt><dd>${esc(label)}</dd></div>` +
        `<div><dt>Host API</dt><dd>${esc(host.label || host.status || "unknown")}</dd></div>` +
        `<div><dt>Authentication</dt><dd>${esc(auth.label || auth.state || "unknown")}</dd></div>` +
        `<div><dt>Last successful connection</dt><dd>${esc(fmt(data.last_successful_connection_at))}</dd></div>` +
        `<div><dt>Last heartbeat received</dt><dd>${esc(fmt(data.last_heartbeat_at))}</dd></div>` +
        `</dl>`;
    }
    const details = $("jarvisConnectionDetailsBody");
    if (details) {
      const clientLine = client
        ? [client.identity || "Unknown client", client.user_agent ? `(${client.user_agent})` : ""].filter(Boolean).join(" ")
        : "Not seen yet";
      const rows = [
        ["Connection state", label],
        ["JARVIS client identity", clientLine],
        ["Host API address", host.address || "Not configured"],
        ["Host API state", host.label || host.status || "unknown"],
        ["Authentication verification", `${auth.label || auth.state || "unknown"}${auth.detail ? ` — ${auth.detail}` : ""}`],
        ["Last successful communication", fmt(data.last_successful_communication_at)],
        ["Last heartbeat", fmt(data.last_heartbeat_at)],
        ["Error information", failure || "None"],
      ];
      details.innerHTML = rows.map(([name, value]) => `<div><dt>${esc(name)}</dt><dd>${esc(value)}</dd></div>`).join("");
    }
  }

  window.applyJarvisConnectionEvent = function (data) {
    if (!data || data.type !== "jarvis-connection") return;
    jarvisConnectionData = data;
    if (document.getElementById("jarvisConnectionSummary")) renderJarvisConnection();
  };
  window.refreshJarvisConnection = loadJarvisConnection;

  function integrationCardNode(row) {
    const { label, tone } = integrationStatus(row);
    const card = document.createElement("article");
    card.className = "integration-card";
    const integrationName = row.name || row.id || "";
    const integrationKind = [row.kind_label || row.kind, row.category].filter(Boolean).join(" · ");
    card.innerHTML =
      `<div class="integration-card-head"><span class="integration-icon">${icon(row.kind === "webhook" ? "undo" : row.kind === "sqlite" ? "file" : row.kind === "mcp" ? "cube" : "layers")}</span>` +
      `<div><strong title="${esc(integrationName)}">${esc(integrationName)}</strong><small title="${esc(integrationKind)}">${esc(integrationKind)}</small></div>` +
      `<span class="integration-status ${tone}" title="${esc(label)}"><span class="dot ${tone}"></span>${esc(label)}</span></div>` +
      `<p>${esc(row.status_detail || row.description || "No detail reported.")}</p>` +
      `<div class="integration-caps">${(row.capabilities || []).slice(0, 4).map((cap) => `<span>${esc(cap)}</span>`).join("")}</div>` +
      `<div class="integration-card-actions"></div>`;
    const actions = card.querySelector(".integration-card-actions");
    const add = (text, handler, cls = "btn btn-quiet btn-small") => {
      const button = document.createElement("button");
      button.type = "button";
      button.className = cls;
      button.textContent = text;
      button.addEventListener("click", handler);
      actions.appendChild(button);
    };
    if (row.editable && row.enabled) add("Test", () => void window.testIntegration(row.id).finally(() => loadIntegrationsWorkspace()));
    if (row.editable) {
      add(row.enabled ? "Disable" : "Enable", () => void window.toggleIntegration(row).finally(() => loadIntegrationsWorkspace()));
      add("Configure", () => {
        window.editIntegration(row);
        window.openSettingsSection("integrations");
      });
    }
    if (row.kind === "mcp") add("Open MCP", () => window.openSettingsSection("mcp"));
    if (row.kind === "extension") add("Extensions", () => window.openSettingsSection("extensions"));
    return card;
  }

  async function loadIntegrationsWorkspace() {
    void loadJarvisConnection();
    const result = await api("/api/integrations");
    if (!result.ok) {
      const host = $("integrationWorkspaceList");
      if (host) host.replaceChildren(note(result.data.error || "Integrations could not be read."));
      return;
    }
    integrationData = result.data;
    const rows = Array.isArray(result.data.integrations) ? result.data.integrations : [];
    const catalogRows = Array.isArray(result.data.catalog) ? result.data.catalog : [];
    const categories = [...new Set([
      ...rows.map((row) => row.category),
      ...catalogRows.map((entry) => entry.category),
    ].filter(Boolean))].sort();
    const select = $("integrationWorkspaceCategory");
    if (select && select.options.length === 1) {
      categories.forEach((category) => {
        const option = document.createElement("option");
        option.value = category;
        option.textContent = category;
        select.appendChild(option);
      });
    }
    const summary = result.data.summary || {};
    const stats = $("integrationWorkspaceSummary");
    if (stats) {
      stats.innerHTML = [
        ["Total", summary.total],
        ["Connected", summary.connected],
        ["Configured", summary.configured],
        ["Needs auth", summary.auth_required],
        ["Failed", summary.failed],
      ].map(([label, value]) => `<div class="stat-card"><span>${esc(label)}</span><strong>${esc(value == null ? 0 : value)}</strong></div>`).join("");
    }
    renderIntegrationsWorkspace();
  }

  function renderIntegrationsWorkspace() {
    if (!integrationData) return;
    const rows = Array.isArray(integrationData.integrations) ? integrationData.integrations : [];
    const query = integrationFilter.query.trim().toLowerCase();
    const category = integrationFilter.category;
    const visible = rows.filter((row) => {
      if (category && row.category !== category) return false;
      if (!query) return true;
      return [row.name, row.id, row.kind, row.kind_label, row.category, row.status_detail, ...(row.capabilities || [])]
        .join(" ").toLowerCase().includes(query);
    });
    const connected = visible.filter((row) => (row.status || "") === "connected");
    const available = visible.filter((row) => (row.status || "") !== "connected");
    const connectedHost = $("connectedIntegrations");
    if (connectedHost) {
      connectedHost.replaceChildren();
      if (!connected.length) connectedHost.appendChild(note("No integration has passed a real connection test yet."));
      connected.forEach((row) => connectedHost.appendChild(integrationCardNode(row)));
    }
    const list = $("integrationWorkspaceList");
    if (list) {
      list.replaceChildren();
      if (!available.length) list.appendChild(note(rows.length ? "No integration matches those filters." : "This server exposes no integrations."));
      const grouped = new Map();
      available.forEach((row) => {
        const key = row.category || "Other";
        if (!grouped.has(key)) grouped.set(key, []);
        grouped.get(key).push(row);
      });
      grouped.forEach((group, categoryName) => {
        const label = document.createElement("p");
        label.className = "integration-group-label";
        label.textContent = categoryName;
        list.appendChild(label);
        group.forEach((row) => list.appendChild(integrationCardNode(row)));
      });
    }
    const connectHost = $("connectCatalog");
    if (connectHost) {
      connectHost.replaceChildren();
      const catalog = Array.isArray(integrationData.catalog)
        ? integrationData.catalog.filter((entry) => entry.supported)
        : [];
      const matching = catalog.filter((entry) => {
        if (category && entry.category !== category) return false;
        if (!query) return true;
        return `${entry.name} ${entry.kind} ${entry.category} ${entry.description}`.toLowerCase().includes(query);
      });
      if (!matching.length) connectHost.appendChild(note(catalog.length ? "No connector type matches those filters." : "This build exposes no configurable connector types."));
      const grouped = new Map();
      matching.forEach((entry) => {
        const key = entry.category || "Other";
        if (!grouped.has(key)) grouped.set(key, []);
        grouped.get(key).push(entry);
      });
      grouped.forEach((group, categoryName) => {
        const label = document.createElement("p");
        label.className = "integration-group-label";
        label.textContent = categoryName;
        connectHost.appendChild(label);
        group.forEach((entry) => {
        const card = document.createElement("article");
        card.className = "integration-card";
        card.innerHTML =
          `<div class="integration-card-head"><span class="integration-icon">${icon("cube")}</span><div><strong title="${esc(entry.name)}">${esc(entry.name)}</strong><small title="${esc(entry.category || entry.kind)}">${esc(entry.category || entry.kind)}</small></div></div>` +
          `<p>${esc(entry.description || "No description reported.")}</p>` +
          `<div class="integration-card-actions"><button type="button" class="btn btn-quiet btn-small">Connect</button></div>`;
        card.querySelector("button").addEventListener("click", () => {
          window.startCatalogIntegration(entry);
          window.openSettingsSection("integrations");
        });
        connectHost.appendChild(card);
        });
      });
    }
    const unavailable = $("unavailableIntegrations");
    if (unavailable) {
      unavailable.replaceChildren();
      const catalog = Array.isArray(integrationData.catalog) ? integrationData.catalog.filter((entry) => !entry.supported) : [];
      if (!catalog.length) unavailable.appendChild(note("Every connector type in this build has an implementation."));
      catalog.forEach((entry) => {
        const row = document.createElement("div");
        row.className = "unavailable-row";
        row.innerHTML = `<strong>${esc(entry.name || entry.kind)}</strong><span>${esc(entry.reason || "No implementation in this build.")}</span>`;
        unavailable.appendChild(row);
      });
    }
    if ($("integrationWorkspaceCount")) $("integrationWorkspaceCount").textContent = `${visible.length} shown`;
  }
  window.renderIntegrations = renderIntegrationsWorkspace;

  /* ------------------------------------------------------------------ */
  /* settings: one destination, grouped categories                       */
  /* ------------------------------------------------------------------ */

  const SETTINGS_GROUPS = [
    ["Workspace", [
      ["general", "General", "context"],
      ["appearance", "Appearance", "appearance"],
      ["notifications", "Notifications", "notifications"],
      ["account", "Account", "privacy"],
    ]],
    ["AI", [
      ["connection", "Model Providers", "connection"],
      ["integrations", "Integrations", "integrations"],
      ["openai", "Developer API", "openai"],
      ["terminal", "Terminal", "terminal"],
    ]],
    ["Work", [
      ["skills", "Skills", "skills", true],
      ["shortcuts", "Keyboard Shortcuts", "shortcuts"],
      ["usage", "Usage and Billing", "usage"],
      ["projects", "Project Settings", "projects"],
      ["about", "Apps and Downloads", "about"],
      ["archived", "Archived", "archived"],
    ]],
    ["Advanced", [
      ["permissions", "Permissions", "permissions"],
      ["mcp", "MCP", "mcp"],
      ["diagnostics", "Diagnostics", "diagnostics"],
      ["extensions", "Extensions", "extensions"],
      ["search", "Deep Search", "search"],
    ]],
  ];

  function ensureSettingsSection(id, title, body) {
    let section = document.getElementById(`settings-${id}`);
    if (section) return section;
    const form = $("settingsForm");
    if (!form) return null;
    section = document.createElement("section");
    section.id = `settings-${id}`;
    section.className = "settings-section card form-card-inner hidden";
    section.innerHTML = `<h2 class="form-group-title">${esc(title)}</h2>${body}`;
    form.appendChild(section);
    return section;
  }

  function buildSettings() {
    const nav = $("settingsNav");
    const form = $("settingsForm");
    if (!nav || !form) return;
    const rename = (id, title) => {
      const heading = document.querySelector(`#settings-${id} h2`);
      if (heading) heading.textContent = title;
    };
    rename("context", "General");
    rename("privacy", "Account and privacy");
    rename("connection", "Model Providers");
    rename("openai", "Developer API");
    rename("about", "Apps and downloads");
    rename("search", "Deep Search");
    rename("appearance", "Appearance");
    rename("integrations", "Integrations");

    ensureSettingsSection("notifications", "Notifications", `
      <p>Notifications are delivered in-app and recorded by the Team workspace. This build does not register a system notification service, so nothing is silently sent to your desktop.</p>
      <div class="settings-action-row"><button type="button" class="btn btn-quiet" id="settingsOpenNotifications">Open Team notifications</button></div>
      <p class="muted">Mentions, review requests and shared-project activity appear in Team → Notifications.</p>`);
    ensureSettingsSection("terminal", "Terminal", `
      <p class="muted">The terminal starts in the open project folder. The shell is resolved by the platform adapter reported by the server.</p>
      <div id="settingsTerminalInfo" class="settings-kv"></div>
      <div id="terminalAppearance" class="terminal-appearance">
        <h3 class="form-group-title">Appearance</h3>
        <div class="terminal-pref-grid">
          <label class="field"><span>Color scheme</span><select id="terminalScheme"></select></label>
          <label class="field"><span>Font family</span><select id="terminalFont"></select></label>
          <label class="field"><span>Font size (px)</span><input id="terminalFontSize" type="number" min="8" max="32" step="0.5"></label>
          <label class="field"><span>Line height</span><input id="terminalLineHeight" type="number" min="1" max="2.2" step="0.05"></label>
          <label class="field"><span>Cursor shape</span><select id="terminalCursorStyle">
            <option value="block">Block</option><option value="bar">Bar</option><option value="underline">Underline</option><option value="outline">Outline</option>
          </select></label>
          <label class="field checkbox-field"><input id="terminalCursorBlink" type="checkbox"><span>Blinking cursor</span></label>
        </div>
        <h3 class="form-group-title">Colors</h3>
        <div class="terminal-color-grid">
          <label class="terminal-color-field"><span>Background</span><input id="terminalBg" type="color" aria-label="Terminal background color"></label>
          <label class="terminal-color-field"><span>Text</span><input id="terminalFg" type="color" aria-label="Terminal text color"></label>
          <label class="terminal-color-field"><span>Cursor</span><input id="terminalCursorColor" type="color" aria-label="Terminal cursor color"></label>
        </div>
        <h3 class="form-group-title">ANSI palette</h3>
        <div id="terminalAnsiColors" class="terminal-color-grid"></div>
        <div class="settings-action-row">
          <button type="button" class="btn btn-quiet" id="terminalResetAppearance">Reset terminal appearance</button>
          <button type="button" class="btn btn-quiet" id="settingsOpenTerminal">Open terminal</button>
        </div>
      </div>`);
    ensureSettingsSection("shortcuts", "Keyboard shortcuts", `
      <p class="muted">These shortcuts use the platform primary modifier and do not override typing in an input.</p>
      <div class="table-wrap"><table class="shortcut-table"><thead><tr><th scope="col">Action</th><th scope="col">Shortcut</th></tr></thead><tbody id="settingsShortcutRows"></tbody></table></div>
      <div class="settings-action-row"><button type="button" class="btn btn-quiet" id="settingsOpenShortcuts">Open shortcut help</button></div>`);
    ensureSettingsSection("usage", "Usage and billing", `
      <p class="muted">Totals come from this Studio's own request log. A daily budget is enforced only when configured under Developer API.</p>
      <div id="settingsUsageSummary" class="stats-grid"></div>
      <div class="settings-action-row"><button type="button" class="btn btn-quiet" id="settingsOpenUsage">Open full usage</button><button type="button" class="btn btn-quiet" id="settingsOpenBudget">Set daily budget</button></div>`);
    ensureSettingsSection("projects", "Project settings", `
      <p class="muted">The active project supplies the folder, model and token budget for new threads.</p>
      <div id="settingsProjectSummary" class="settings-kv"></div>
      <div class="settings-action-row"><button type="button" class="btn btn-quiet" id="settingsOpenProjects">Manage projects</button></div>`);
    ensureSettingsSection("archived", "Archived", `
      <p class="muted">Archived threads keep their messages and can be restored at any time.</p>
      <div id="settingsArchivedList" class="list-block"><p class="empty-note">Loading archived threads…</p></div>`);

    nav.replaceChildren();
    SETTINGS_GROUPS.forEach(([group, items]) => {
      const heading = document.createElement("p");
      heading.className = "settings-nav-group";
      heading.textContent = group;
      nav.appendChild(heading);
      items.forEach(([id, label, section, goto]) => {
        const button = document.createElement("button");
        button.type = "button";
        button.textContent = label;
        if (goto) {
          button.dataset.goto = id;
        } else {
          button.dataset.settingsSection = section || id;
        }
        button.setAttribute("aria-selected", "false");
        button.addEventListener("click", () => {
          if (goto) {
            window.setView(id);
          } else {
            window.setSettingsSection(section || id);
          }
        });
        nav.appendChild(button);
      });
    });
    // The existing form's first section remains the starting point, but the
    // grouped navigation marks General instead of the old Connection pill.
    nav.querySelectorAll("button").forEach((button) => {
      const on = button.dataset.settingsSection === "context";
      button.classList.toggle("active", on);
      button.setAttribute("aria-selected", String(on));
    });

    wireSettingsExtras();
    fillShortcuts();
  }

  function fillShortcuts() {
    const body = $("settingsShortcutRows");
    if (!body) return;
    body.replaceChildren();
    let rows = [];
    try { rows = window.shortcutRows ? window.shortcutRows() : []; } catch { rows = []; }
    if (!rows.length) {
      body.innerHTML = `<tr><td colspan="2" class="muted">Shortcut help is available from the command palette.</td></tr>`;
      return;
    }
    rows.forEach((row) => {
      const tr = document.createElement("tr");
      const action = document.createElement("td");
      action.textContent = row.label;
      const keys = document.createElement("td");
      keys.textContent = row.keys;
      tr.append(action, keys);
      body.appendChild(tr);
    });
  }

  const TERMINAL_FONTS = [
    "JetBrains Mono, Cascadia Mono, Consolas, monospace",
    "Cascadia Mono, Consolas, monospace",
    "Cascadia Code, Consolas, monospace",
    "Fira Code, Cascadia Code, monospace",
    "Consolas, Courier New, monospace",
    "Menlo, Monaco, Courier New, monospace",
    "Courier New, monospace",
    "monospace",
  ];
  const TERMINAL_ANSI_LABELS = [
    "Black", "Red", "Green", "Yellow", "Blue", "Magenta", "Cyan", "White",
    "Bright black", "Bright red", "Bright green", "Bright yellow", "Bright blue",
    "Bright magenta", "Bright cyan", "Bright white",
  ];

  function terminalAppearanceApi() {
    return window.TerminalAppearance || null;
  }

  function terminalHexValue(value) {
    return typeof value === "string" && /^#[0-9a-fA-F]{6}$/.test(value) ? value.toLowerCase() : "#000000";
  }

  function fillTerminalSelect(select, options, value) {
    if (!select) return;
    if (!select.dataset.ready) {
      select.innerHTML = options
        .map(([optionValue, label]) => `<option value="${esc(optionValue)}">${esc(label)}</option>`)
        .join("");
      select.dataset.ready = "1";
    }
    if (Array.from(select.options).some((option) => option.value === value)) select.value = value;
  }

  function renderTerminalAppearanceControls() {
    const api = terminalAppearanceApi();
    if (!api || !$("terminalAppearance")) return;
    const prefs = api.prefs;
    const schemeOptions = api.order
      .filter((key) => api.presets[key])
      .map((key) => [key, api.presets[key].label || key])
      .concat([["custom", "Custom"]]);
    fillTerminalSelect($("terminalScheme"), schemeOptions, prefs.theme);
    const fontOptions = TERMINAL_FONTS.map((font) => [font, font.split(",")[0].trim()]);
    if (!fontOptions.some(([font]) => font === prefs.fontFamily)) {
      fontOptions.unshift([prefs.fontFamily, `${prefs.fontFamily.split(",")[0].trim()} (current)`]);
    }
    fillTerminalSelect($("terminalFont"), fontOptions, prefs.fontFamily);
    fillTerminalSelect(
      $("terminalCursorStyle"),
      [["block", "Block"], ["bar", "Bar"], ["underline", "Underline"], ["outline", "Outline"]],
      prefs.cursorStyle,
    );
    const fontSize = $("terminalFontSize");
    if (fontSize) fontSize.value = String(prefs.fontSize);
    const lineHeight = $("terminalLineHeight");
    if (lineHeight) lineHeight.value = String(prefs.lineHeight);
    const blink = $("terminalCursorBlink");
    if (blink) blink.checked = Boolean(prefs.cursorBlink);
    const bg = $("terminalBg");
    if (bg) bg.value = terminalHexValue(prefs.background);
    const fg = $("terminalFg");
    if (fg) fg.value = terminalHexValue(prefs.foreground);
    const cursor = $("terminalCursorColor");
    if (cursor) cursor.value = terminalHexValue(prefs.cursor);
    const palette = $("terminalAnsiColors");
    if (palette) {
      if (!palette.dataset.ready) {
        palette.innerHTML = TERMINAL_ANSI_LABELS.map((label, index) =>
          `<label class="terminal-color-field"><span>${esc(label)}</span><input type="color" data-ansi="${index}" aria-label="ANSI ${esc(label)}"></label>`,
        ).join("");
        palette.dataset.ready = "1";
      }
      palette.querySelectorAll("input[data-ansi]").forEach((input) => {
        input.value = terminalHexValue(prefs.colors[Number(input.dataset.ansi)]);
      });
    }
  }

  function wireTerminalAppearanceSettings() {
    const box = $("terminalAppearance");
    const api = terminalAppearanceApi();
    if (!box || !api || box.dataset.wired) return;
    box.dataset.wired = "1";
    box.addEventListener("change", (event) => {
      const target = event.target;
      if (!target || !target.id && !(target.dataset && target.dataset.ansi != null)) return;
      const prefs = api.prefs;
      const next = { ...prefs, colors: prefs.colors.slice() };
      const id = target.id || "";
      if (id === "terminalScheme") {
        const preset = api.presets[target.value];
        if (preset) {
          next.theme = target.value;
          next.background = preset.background;
          next.foreground = preset.foreground;
          next.cursor = preset.cursor;
          next.colors = preset.colors.slice();
        } else {
          next.theme = "custom";
        }
      } else if (id === "terminalFont") next.fontFamily = target.value;
      else if (id === "terminalFontSize") next.fontSize = Number(target.value);
      else if (id === "terminalLineHeight") next.lineHeight = Number(target.value);
      else if (id === "terminalCursorStyle") next.cursorStyle = target.value;
      else if (id === "terminalCursorBlink") next.cursorBlink = Boolean(target.checked);
      else if (id === "terminalBg") { next.background = target.value; next.theme = "custom"; }
      else if (id === "terminalFg") { next.foreground = target.value; next.theme = "custom"; }
      else if (id === "terminalCursorColor") { next.cursor = target.value; next.theme = "custom"; }
      else if (target.dataset && target.dataset.ansi != null) {
        next.colors[Number(target.dataset.ansi)] = target.value;
        next.theme = "custom";
      } else return;
      api.save(next);
      renderTerminalAppearanceControls();
    });
    const reset = $("terminalResetAppearance");
    if (reset) {
      reset.addEventListener("click", () => {
        api.reset();
        renderTerminalAppearanceControls();
      });
    }
  }

  function wireSettingsExtras() {
    const bind = (id, handler) => {
      const button = $(id);
      if (button) button.addEventListener("click", handler);
    };
    bind("settingsOpenNotifications", () => go("collab"));
    bind("settingsOpenTerminal", () => {
      window.setView("chat");
      window.setPanel("bottom", true);
      if (window.selectBottomTab) window.selectBottomTab("terminal");
    });
    bind("settingsOpenShortcuts", () => window.openShortcutHelp());
    bind("settingsOpenUsage", () => go("usage"));
    bind("settingsOpenBudget", () => window.openSettingsSection("openai"));
    bind("settingsOpenProjects", () => go("workspaces"));
    renderTerminalAppearanceControls();
    wireTerminalAppearanceSettings();
    if ($("settingsArchivedList")) void renderArchivedSettings();
  }

  async function renderArchivedSettings() {
    const host = $("settingsArchivedList");
    if (!host) return;
    const result = await api("/api/conversations?scope=all&archived_only=1");
    if (!result.ok) {
      host.replaceChildren(note(result.data.error || "Archived threads could not be read."));
      return;
    }
    const rows = Array.isArray(result.data) ? result.data : [];
    host.replaceChildren();
    if (!rows.length) {
      host.appendChild(note("No archived threads. Archived conversations stay here until you restore or delete them."));
      return;
    }
    rows.forEach((conversation) => {
      const row = document.createElement("div");
      row.className = "archived-row";
      row.innerHTML = `<div><strong>${esc(conversation.title)}</strong><small>${esc(conversation.project || "No project")} · archived ${esc(window.relativeTime(conversation.archived_at))}</small></div><div class="archived-actions"></div>`;
      const actions = row.querySelector(".archived-actions");
      const restore = document.createElement("button");
      restore.type = "button";
      restore.className = "btn btn-quiet btn-small";
      restore.textContent = "Restore";
      restore.addEventListener("click", async () => {
        const patched = await api(`/api/conversations/${encodeURIComponent(conversation.id)}/update`, { method: "POST", body: JSON.stringify({ archived: false }) });
        if (!patched.ok) return void window.toast(patched.data.error || "Could not restore that thread.");
        await window.loadConversations();
        await renderArchivedSettings();
        void refreshRightStats();
        window.toast("Thread restored.");
      });
      const remove = document.createElement("button");
      remove.type = "button";
      remove.className = "btn btn-quiet btn-small danger";
      remove.textContent = "Delete";
      remove.addEventListener("click", async () => {
        if (!confirm(`Delete "${conversation.title}" permanently?`)) return;
        await api(`/api/conversations/${encodeURIComponent(conversation.id)}/delete`, { method: "POST", body: "{}" });
        await renderArchivedSettings();
        void refreshRightStats();
      });
      actions.append(restore, remove);
      host.appendChild(row);
    });
  }

  async function renderSettingsUsage() {
    const host = $("settingsUsageSummary");
    if (!host) return;
    const result = await api("/api/usage");
    if (!result.ok) {
      host.innerHTML = `<p class="empty-note">Usage is unavailable.</p>`;
      return;
    }
    const summary = result.data.summary || {};
    host.innerHTML = [
      ["Requests", summary.requests ?? 0],
      ["Tokens", summary.total_tokens ?? 0],
      ["Average latency", summary.requests ? `${Math.round(Number(summary.avg_latency_ms) || 0)} ms` : "—"],
      ["Estimated spend", summary.total_cost == null ? "No published price" : `$${Number(summary.total_cost).toFixed(4)}`],
    ].map(([label, value]) => `<div class="stat-card"><span>${esc(label)}</span><strong>${esc(value)}</strong></div>`).join("");
  }

  function renderSettingsProject() {
    const host = $("settingsProjectSummary");
    if (!host) return;
    const project = activeProject();
    host.innerHTML = project
      ? `<div><span>Project</span><strong>${esc(project.name)}</strong></div><div><span>Folder</span><strong>${esc(project.folder_path || "No folder")}</strong></div><div><span>Model</span><strong>${esc(project.model || "Inherited")}</strong></div><div><span>Token budget</span><strong>${esc(project.token_budget || "No limit")}</strong></div>`
      : `<p class="empty-note">No project is active. Create or open one from Projects.</p>`;
  }

  async function renderSettingsTerminal() {
    const host = $("settingsTerminalInfo");
    if (!host) return;
    let capabilities = state.capabilities;
    if (!capabilities) {
      const result = await api("/api/capabilities");
      if (result.ok) capabilities = result.data;
    }
    const shells = capabilities && capabilities.shells ? capabilities.shells : null;
    host.innerHTML =
      `<div><span>Shell</span><strong>${esc(shells && shells.default ? shells.default : "Platform default")}</strong></div>` +
      `<div><span>Workspace</span><strong>${esc(state.workspace ? state.workspace.path : "No folder open")}</strong></div>`;
    renderTerminalAppearanceControls();
  }

  const baseSetSettingsSection = window.setSettingsSection;
  window.setSettingsSection = function (name) {
    baseSetSettingsSection(name);
    if (name === "usage") void renderSettingsUsage();
    if (name === "projects") renderSettingsProject();
    if (name === "terminal") void renderSettingsTerminal();
    if (name === "archived") void renderArchivedSettings();
    if (name === "shortcuts") fillShortcuts();
  };

  /* ------------------------------------------------------------------ */
  /* view hook                                                          */
  /* ------------------------------------------------------------------ */

  // Secondary pages are not on the activity rail (or open from Settings via
  // "Manage projects"). Give each one a Back button so entering it from
  // Settings never strands the person with no way out.
  const BACK_VIEWS = [
    "skills", "plugins", "agents", "local", "usage", "collab", "workspaces",
    "automation", "runs", "missions", "engineering", "improve", "security",
    "quality", "devops", "router", "knowledge", "marketplace", "performance",
  ];
  const viewHistory = [];
  let backNavigating = false;

  function updateBackButton(view) {
    if (!BACK_VIEWS.includes(view)) return;
    const section = $(`${view}View`);
    const head = section ? section.querySelector(".page-head") : null;
    if (!head) return;
    let button = head.querySelector(".page-back");
    if (!button) {
      button = document.createElement("button");
      button.type = "button";
      button.className = "btn btn-quiet btn-small page-back";
      button.addEventListener("click", goBack);
      head.insertBefore(button, head.firstChild);
    }
    const target = viewHistory[viewHistory.length - 1];
    const label = target === "settings" ? "Back to Settings" : "Back";
    button.textContent = `\u2190 ${label}`;
    button.setAttribute("aria-label", `${target === "settings" ? "Back to Settings" : "Go back to the previous page"}`);
    button.title = label;
  }

  function goBack() {
    const target = viewHistory.pop() || "settings";
    backNavigating = true;
    try {
      window.setView(target);
    } finally {
      backNavigating = false;
    }
  }

  const baseSetView = window.setView;
  window.setView = function (view) {
    const previous = state.view;
    if (!backNavigating && view && previous && view !== previous) {
      viewHistory.push(previous);
      if (viewHistory.length > 20) viewHistory.shift();
    }
    baseSetView(view);
    updateBackButton(view);
    if (view === "home") {
      const workbench = $("workbenchEmpty");
      if (workbench) workbench.classList.add("hidden");
      void renderHome();
    }
    if (view === "artifacts") void renderArtifactsGallery();
    if (view === "integrations") void loadIntegrationsWorkspace();
    if (view === "settings") {
      const current = document.querySelector("#settingsNav button.active");
      if (current && current.dataset.settingsSection) window.setSettingsSection(current.dataset.settingsSection);
    }
    if (view === "chat") renderChatHead();
    const rail = railIdForView(view);
    if (rail) activeRail(rail);
    void refreshRightStats();
  };

  /* ------------------------------------------------------------------ */
  /* boot                                                               */
  /* ------------------------------------------------------------------ */

  function boot() {
    buildSidebarTools();
    buildRightStats();
    buildArtifactsToolbar();
    buildIntegrationsWorkspace();
    buildSettings();
    wireHome();
    renderChatHead();
    const baseRenderTabs = window.renderTabs;
    if (typeof baseRenderTabs === "function") {
      window.renderTabs = function () {
        const result = baseRenderTabs.apply(this, arguments);
        renderChatHead();
        return result;
      };
    }
    const baseOpenConversation = window.openConversation;
    if (typeof baseOpenConversation === "function") {
      window.openConversation = async function () {
        const result = await baseOpenConversation.apply(this, arguments);
        renderChatHead();
        return result;
      };
    }
    if ($("modelChip") && window.MutationObserver) {
      new MutationObserver(renderChatHead).observe($("modelChip"), { childList: true, characterData: true, subtree: true });
    }
    // Every API mutation that can change the tree or gallery updates the visible
    // surface; the server remains the source of truth and nothing is optimistic.
    const baseApi = window.api;
    window.api = async function (path, options) {
      const result = await baseApi(path, options);
      const method = (options && options.method) || "GET";
      if (result.ok && method !== "GET") {
        if (/\/api\/(conversations|projects)\b/.test(path)) {
          void refreshRightStats();
          if (state.view === "home") void renderHome();
        }
        if (/\/api\/workspace\/(create|save|delete|rename)/.test(path)) {
          void refreshRightStats();
          if (state.view === "artifacts") void renderArtifactsGallery();
        }
      }
      return result;
    };
    // Initial paint is Home. Once app.js has restored its thread and workspace,
    // the persisted activity is restored on top so a project page or Settings
    // survives a restart without the chat load clobbering it afterwards.
    go("home");
    window.addEventListener("saarthi:app-ready", async () => {
      const manager = window.SaarthiWorkspace;
      const saved = manager ? (manager.initial || manager.get()) : null;
      if (!saved) return;
      if (typeof window.restoreWorkspaceTabs === "function") {
        await window.restoreWorkspaceTabs(saved);
      }
      const activity = saved.activity || "home";
      if (activity === "home") go("home");
      else window.openActivity(activity);
      if (saved.sidebar) window.setSidebarMode(saved.sidebar);
      void refreshRightStats();
    });
    setTimeout(() => {
      if (state.view === "home") void renderHome();
      void refreshRightStats();
    }, 1200);
    let workspacePolls = 0;
    const workspacePoll = setInterval(() => {
      workspacePolls += 1;
      if (state.workspace) {
        clearInterval(workspacePoll);
        if (state.view === "home") void renderHome();
        void refreshRightStats();
      } else if (workspacePolls >= 20) {
        clearInterval(workspacePoll);
      }
    }, 500);
    // loadWorkspace completes after the first Home render on a cold start; when
    // it does, the folder and artifact counts must stop saying "no folder".
    const baseLoadWorkspace = window.loadWorkspace;
    if (typeof baseLoadWorkspace === "function") {
      window.loadWorkspace = async function () {
        const result = await baseLoadWorkspace.apply(this, arguments);
        if (state.view === "home") void renderHome();
        void refreshRightStats();
        return result;
      };
    }
    setInterval(() => {
      if (state.panelShow && state.panelShow.right) void refreshRightStats();
      if (state.view === "home") void renderHome();
    }, 15000);
    // Counts and the tree are refreshed by the same server events that already
    // refresh threads; this listener only closes an open context menu.
    window.addEventListener("resize", closeMenu);
    window.addEventListener("scroll", closeMenu, true);
  }

  boot();
})();
