"use strict";

/* Sarthi Studio — local-first coding agent UI. */

const $ = (id) => document.getElementById(id);

/* ------------------------------------------------------------------ */
/* theme: persisted with the profile config so it survives restarts    */
/* ------------------------------------------------------------------ */

function applyTheme(theme) {
  document.documentElement.dataset.theme = theme;
  localStorage.setItem("freeai-theme", theme);
  if (window.SaarthiWorkspace) window.SaarthiWorkspace.set({ theme });
  const toggle = $("themeToggle");
  if (toggle) {
    const next = theme === "light" ? "dark" : "light";
    toggle.title = `Switch to ${next} theme`;
    toggle.setAttribute("aria-label", `Switch to ${next} theme`);
    toggle.removeAttribute("aria-pressed");
  }
}

async function loadTheme() {
  const saved = window.SaarthiWorkspace ? window.SaarthiWorkspace.get().theme : null;
  const stored = saved || localStorage.getItem("freeai-theme");
  let theme = stored === "light" || stored === "dark" ? stored : null;
  if (!theme) {
    theme = window.matchMedia("(prefers-color-scheme: light)").matches ? "light" : "dark";
  }
  applyTheme(theme);
}

function setupThemeToggle() {
  $("themeToggle").addEventListener("click", () => {
    const next = document.documentElement.dataset.theme === "light" ? "dark" : "light";
    applyTheme(next);
  });
}

/* ---- settings: section navigation + appearance ------------------- */

function setSettingsSection(name) {
  // A section the connected server cannot serve is never shown, even if a
  // palette entry or a remembered section asks for it.
  const wanted = document.getElementById(`settings-${name}`);
  if (wanted && wanted.dataset.feature && !capabilitiesAllow(state.capabilities, wanted.dataset.feature)) {
    name = "connection";
  }
  let found = false;
  document.querySelectorAll(".settings-section").forEach((section) => {
    const active = section.id === `settings-${name}`;
    section.classList.toggle("hidden", !active);
    if (active) found = true;
  });
  if (!found) return;
  $("settingsNav").querySelectorAll("button").forEach((button) => {
    const active = button.dataset.settingsSection === name;
    button.classList.toggle("active", active);
    button.setAttribute("aria-selected", String(active));
  });
  // Rules change while the app runs (an agent refusal, a router install), so
  // the panel re-reads both endpoints on every visit instead of caching.
  if (name === "permissions") void loadPermissions();
  if (name === "integrations") void loadIntegrations();
  if (name === "mcp") void loadMcp();
  if (name === "diagnostics") void loadDiagnostics();
  if (name === "extensions") void loadExtensions();
  // Read on the visit, not at boot: the About card is the only place that shows
  // the build, and a settings panel that is never opened should cost nothing.
  if (name === "about") {
    void loadAppVersion();
    void loadStagedUpdate();
    void loadPreparedUpdate();
    // The uninstall card names every path before its button is offered, so the
    // preview is read on the visit rather than kept from a previous one.
    void loadUninstallPreview();
  }
  try { localStorage.setItem("freeai-settings-section", name); } catch { /* private mode */ }
}

/* ---- server capabilities ----------------------------------------- */

/* The contract version this UI understands. A server answering a different
   number is treated as unknown, not as a set of missing features. */
const CAPABILITY_CONTRACT = 1;

/* Should this control be offered? `false` is the only hiding signal: a missing
   table, a missing id, an older server and a future contract all keep the
   control, so an upgrade never silently removes the UI. */
function capabilitiesAllow(capabilities, feature) {
  if (!capabilities || capabilities.contract !== CAPABILITY_CONTRACT) return true;
  if (!capabilities.features || typeof capabilities.features !== "object") return true;
  return capabilities.features[feature] !== false;
}

function applyCapabilities() {
  // Capabilities are a hiding-only signal (see capabilitiesAllow): an allowed
  // feature must NOT be shown here. Pane visibility belongs to the sidebar
  // mode, and removing `hidden` from every allowed pane stacked the memory
  // and index panes on top of the active one whenever this answer arrived
  // after setSidebarMode.
  document.querySelectorAll("[data-feature]").forEach((element) => {
    if (!capabilitiesAllow(state.capabilities, element.dataset.feature)) {
      element.classList.add("hidden");
    }
  });
  const active = document.querySelector("button[data-settings-section].active");
  if (active && active.dataset.feature && !capabilitiesAllow(state.capabilities, active.dataset.feature)) {
    setSettingsSection("connection");
  }
  // The activity shell builds its buttons before this answer arrives; it uses
  // the same event to leave a pane that is now hidden.
  if (typeof window.dispatchEvent === "function") {
    window.dispatchEvent(new CustomEvent("sarthi:capabilities"));
  }
}

async function loadCapabilities() {
  try {
    const response = await fetch("/api/capabilities", { headers: { Accept: "application/json" } });
    if (!response.ok) return;
    const payload = await response.json();
    if (!payload || typeof payload !== "object") return;
    state.capabilities = payload;
    applyCapabilities();
  } catch {
    // No contract endpoint (an older server): every control stays as it was.
  }
}

const ACCENTS = [
  { id: "classic", label: "Default blue", color: "#6b7fff" },
  { id: "black", label: "Black", color: "#e6e6ee" },
  { id: "blue", label: "Blue", color: "#4f8cff" },
  { id: "green", label: "Green", color: "#34d399" },
  { id: "red", label: "Red", color: "#ff5d5d" },
  { id: "white", label: "White", color: "#f4f4f8" },
];

function applyAccent(name) {
  const swatch = ACCENTS.find((a) => a.id === name);
  if (window.SaarthiWorkspace) window.SaarthiWorkspace.set({ accent: name === "classic" || !swatch ? null : name });
  if (name === "classic" || !swatch) {
    delete document.documentElement.dataset.accent;
    try { localStorage.setItem("freeai-accent", ""); } catch { /* private mode */ }
    return;
  }
  document.documentElement.dataset.accent = name;
  try { localStorage.setItem("freeai-accent", name); } catch { /* private mode */ }
}

function renderAccentPicker() {
  const host = $("accentPicker");
  if (!host) return;
  host.replaceChildren();
  const current = (window.SaarthiWorkspace ? window.SaarthiWorkspace.get().accent : null) || localStorage.getItem("freeai-accent") || "classic";
  ACCENTS.forEach((accent) => {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "choice-btn accent-swatch";
    button.dataset.accent = accent.id;
    button.setAttribute("role", "option");
    button.title = accent.label;
    button.setAttribute("aria-selected", String(current === accent.id));
    const dot = document.createElement("span");
    dot.className = "accent-dot";
    dot.style.background = accent.color;
    const label = document.createElement("span");
    label.textContent = accent.label;
    button.append(dot, label);
    button.classList.toggle("active", current === accent.id);
    button.addEventListener("click", () => applyAccent(accent.id));
    host.appendChild(button);
  });
}

function setupSettingsNav() {
  $("settingsNav").addEventListener("click", (event) => {
    const button = event.target.closest("button[data-settings-section]");
    if (button) setSettingsSection(button.dataset.settingsSection);
  });
  $("permAdd").addEventListener("click", () => void addPermissionRule());
  $("permRefresh").addEventListener("click", () => void loadPermissions());
  if ($("extensionsRefresh")) $("extensionsRefresh").addEventListener("click", () => void loadExtensions());
  if ($("extensionInstall")) $("extensionInstall").addEventListener("click", () => void installExtension());
  // The MCP panel points at Permissions where a rule would go; the link moves
  // the panel instead of navigating away from the app.
  $("settings-mcp").addEventListener("click", (event) => {
    const link = event.target.closest("[data-goto-settings]");
    if (!link) return;
    event.preventDefault();
    setSettingsSection(link.dataset.gotoSettings);
  });
  if ($("integrationsRefresh")) $("integrationsRefresh").addEventListener("click", () => void loadIntegrations());
  if ($("integrationLogsRefresh")) $("integrationLogsRefresh").addEventListener("click", () => void loadIntegrationLogs());
  if ($("integrationSearch")) $("integrationSearch").addEventListener("input", renderIntegrations);
  if ($("integrationCategory")) $("integrationCategory").addEventListener("change", renderIntegrations);
  if ($("integrationKind")) $("integrationKind").addEventListener("change", integrationVisibility);
  if ($("integrationSave")) $("integrationSave").addEventListener("click", () => void saveIntegration());
  if ($("integrationCancel")) $("integrationCancel").addEventListener("click", resetIntegrationForm);
  if ($("integrationClearToken")) $("integrationClearToken").addEventListener("click", () => void forgetIntegrationCredential("token"));
  if ($("integrationClearSecret")) $("integrationClearSecret").addEventListener("click", () => void forgetIntegrationCredential("secret"));
  $("mcpSave").addEventListener("click", () => void saveMcpServer());
  $("mcpRefresh").addEventListener("click", () => void loadMcp());
  $("mcpCall").addEventListener("click", () => void callMcpTool());
  $("mcpHealth").addEventListener("click", () => void checkMcpHealth());
  $("diagRefresh").addEventListener("click", () => void loadDiagnostics());
  $("diagBundle").addEventListener("click", () => void downloadDiagnosticsBundle());
  $("diagLogRefresh").addEventListener("click", () => void loadProcessLog());
  $("readyRefresh").addEventListener("click", () => void loadReadiness());
  if ($("updateCheck")) $("updateCheck").addEventListener("click", () => void checkForUpdates());
  if ($("updateStage")) $("updateStage").addEventListener("click", () => void stageUpdate());
  if ($("updateDiscard")) $("updateDiscard").addEventListener("click", () => void discardUpdate());
  if ($("updatePrepare")) $("updatePrepare").addEventListener("click", () => void prepareUpdate());
  if ($("updateSwap")) $("updateSwap").addEventListener("click", () => void swapUpdate());
  if ($("updateRollback")) {
    $("updateRollback").addEventListener("click", () => void rollbackUpdate());
  }
  if ($("uninstallGo")) {
    $("uninstallGo").addEventListener("click", () => void uninstallStudio());
  }
  if ($("updatePreparedDiscard")) {
    $("updatePreparedDiscard").addEventListener("click", () => void discardPreparedUpdate());
  }
  $("diagArea").addEventListener("change", () => void loadDiagnostics());
  $("themeLightBtn").addEventListener("click", () => applyTheme("light"));
  $("themeDarkBtn").addEventListener("click", () => applyTheme("dark"));
  // The theme buttons reflect the live theme without a re-render: listening on
  // the theme manager's storage key would be enough, but a MutationObserver
  // on <html data-theme> is the one-liner that covers every writer.
  new MutationObserver(() => {
    const theme = document.documentElement.dataset.theme;
    $("themeLightBtn").classList.toggle("active", theme === "light");
    $("themeDarkBtn").classList.toggle("active", theme === "dark");
  }).observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
  // applyAccent mutates data-accent, which the accent buttons mirror below.
  new MutationObserver(() => renderAccentPicker()).observe(
    document.documentElement, { attributes: true, attributeFilter: ["data-accent"] }
  );
}

/* ------------------------------------------------------------------ */
/* projects: server-backed switching                                    */
/* ------------------------------------------------------------------ */

async function loadProjects() {
  const result = await api("/api/projects");
  if (!result.ok) {
    $("projectName").textContent = "Projects unavailable";
    return;
  }
  state.projects = Array.isArray(result.data.projects) ? result.data.projects : [];
  state.activeProjectId = result.data.active || null;
  if (state.activeProjectId) {
    const match = state.projects.find((project) => project.id === state.activeProjectId);
    state.activeProject = match || null;
  } else {
    state.activeProject = null;
  }
  if (window.SaarthiWorkspace) window.SaarthiWorkspace.set({ projectId: state.activeProjectId });
  renderProjectSwitcher();
}

function activeProjectName() {
  if (!state.activeProject) return "No project";
  return state.activeProject.name;
}

/* The project API has used both `folder` and `folder_path` over time; a
   project with no folder must stay switchable but must not pretend it opened
   one. Keep this normalization in one place. */
function projectFolder(project) {
  return (project && (project.folder_path || project.folder)) || "";
}

function renderProjectSwitcher() {
  $("projectName").textContent = activeProjectName();
  const list = $("projectList");
  list.replaceChildren();
  if (!state.projects.length) {
    const note = document.createElement("p");
    note.className = "empty-note";
    note.textContent = "No projects yet.";
    list.appendChild(note);
    return;
  }
  state.projects.forEach((project) => {
    const item = document.createElement("div");
    item.className = "project-menu-item" + (project.id === state.activeProjectId ? " active" : "");
    item.setAttribute("role", "option");
    item.setAttribute("aria-selected", String(project.id === state.activeProjectId));
    item.innerHTML = `<span class="project-menu-main"><strong></strong><small></small></span>` +
      `<span class="project-menu-actions-row"></span>`;
    item.querySelector("strong").textContent = project.name;
    const folder = projectFolder(project);
    item.querySelector("small").textContent = [
      folder || "no folder",
      project.model ? `model: ${project.model}` : "",
    ].filter(Boolean).join(" · ");
    item.title = folder || project.name;
    const actions = document.createElement("span");
    actions.className = "project-menu-actions-row";
    const rename = document.createElement("button");
    rename.className = "tree-tool";
    rename.textContent = "Rename";
    rename.addEventListener("click", (event) => {
      event.stopPropagation();
      renameProject(project);
    });
    const archive = document.createElement("button");
    archive.className = "tree-tool";
    archive.textContent = project.archived_at ? "Unarchive" : "Archive";
    archive.addEventListener("click", (event) => {
      event.stopPropagation();
      updateProject(project, { archived: !project.archived_at });
    });
    // Per-project model default: this projects's turns use it unless the
    // composer or an agent run names a model of its own.
    const model = document.createElement("button");
    model.className = "tree-tool";
    model.textContent = project.model ? `Model: ${project.model}` : "Set model";
    model.addEventListener("click", (event) => {
      event.stopPropagation();
      setProjectModel(project);
    });
    const remove = document.createElement("button");
    remove.className = "tree-tool danger";
    remove.textContent = "Delete";
    remove.addEventListener("click", (event) => {
      event.stopPropagation();
      deleteProject(project);
    });
    actions.append(rename, model, archive, remove);
    item.appendChild(actions);
    // The item itself switches the project — previously only the action
    // buttons worked, so the picker looked broken.
    item.addEventListener("click", () => {
      if (project.id === state.activeProjectId) {
        closeProjectMenu();
        return;
      }
      switchProject(project.id);
    });
    list.appendChild(item);
  });
}

function openProjectMenu() {
  $("projectMenu").classList.remove("hidden");
  $("projectSwitcher").setAttribute("aria-expanded", "true");
}

function closeProjectMenu() {
  $("projectMenu").classList.add("hidden");
  $("projectSwitcher").setAttribute("aria-expanded", "false");
}

async function switchProject(id) {
  closeProjectMenu();
  const result = await api(`/api/projects/${encodeURIComponent(id)}/activate`, { method: "POST", body: "{}" });
  if (!result.ok) {
    toast(result.data.error || "Could not switch projects.");
    return;
  }
  const full = state.projects.find((project) => project.id === result.data.id);
  await applyProjectSwitch(Object.assign({}, full || {}, result.data));
}

/* After the server activates a project, everything it scopes reloads: the
   conversation list comes from the NEW selection, so history really changes. */
async function applyProjectSwitch(project) {
  state.activeProject = project;
  state.activeProjectId = project ? project.id : null;
  if (window.SaarthiWorkspace) {
    window.SaarthiWorkspace.set({ projectId: state.activeProjectId, conversationId: null });
  }
  // Close local chat state the old project owns.
  state.currentId = null;
  state.currentTitle = "New thread";
  $("messages").replaceChildren();
  $("welcome").classList.remove("hidden");
  closeAllFileTabs(true);
  state.chatContext = null;
  renderProjectSwitcher();
  // The file tree and terminal follow the project's own folder, so operations
  // never touch one project's files while another's chat is open.
  const folder = projectFolder(project);
  if (project && folder && (!state.workspace || state.workspace.absolute_path !== folder)) {
    const opened = await api("/api/workspace/open", {
      method: "POST",
      body: JSON.stringify({ path: folder }),
    });
    if (opened.ok && opened.data.ok) {
      await loadWorkspace();
    } else {
      toast(opened.data.error || "Could not open that project's folder.");
    }
  } else if (project && !folder && state.workspace) {
    // A project with no folder owns no shell or file tree. Leaving the previous
    // project's folder open would make every later operation land there under
    // the new project's name.
    await api("/api/workspace/close", { method: "POST", body: "{}" });
    await loadWorkspace();
  }
  await loadConversations();
  const first = state.conversations.find((thread) => project && thread.project_id === project.id);
  if (first) await openConversation(first.id);
  activateTab(chatTabKey());
  toast(`Switched to ${activeProjectName()}.`);
}

async function createProject() {
  let folder = state.workspace ? state.workspace.absolute_path : "";
  const name = await askName({
    title: "New project",
    label: "Project name",
    placeholder: "portfolio-relaunch",
    submitLabel: "Create",
  });
  if (!name) return;
  // A project without a folder cannot browse, edit or run a terminal. If no
  // folder is open, use the same real system picker as the Files pane.
  if (!folder) {
    const picked = await api("/api/workspace/pick", { method: "POST", body: "{}" });
    if (!picked.ok) {
      toast(picked.data.error || "Could not open a folder for that project.");
      return;
    }
    if (!picked.data.picked || !picked.data.workspace) {
      toast("Open a folder before creating a project, or cancel and use an existing one.");
      return;
    }
    folder = picked.data.workspace.absolute_path || picked.data.workspace.path || "";
    await loadWorkspace();
  }
  const result = await api("/api/projects", {
    method: "POST",
    body: JSON.stringify({ name, folder }),
  });
  if (!result.ok) {
    toast(result.data.error || "Could not create that project.");
    return;
  }
  await loadProjects();
  // Creating a project does not activate it server-side. Activate it through
  // the same path as the project switcher so the folder, thread scope and
  // active-project pointer cannot disagree.
  await switchProject(result.data.id);
}

async function renameProject(project) {
  const name = await askName({
    title: "Rename project",
    label: "New name",
    value: project.name,
    submitLabel: "Rename",
  });
  if (!name || name === project.name) return;
  await updateProject(project, { name });
}

/* Empty input clears the default so the project inherits again. */
async function setProjectModel(project) {
  const model = await askName({
    title: "Project model",
    label: "Model id (leave blank to inherit the agent and global defaults)",
    value: project.model || "",
    placeholder: "auto",
    submitLabel: "Save",
  });
  if (model == null) return;
  await updateProject(project, { model: model.trim() });
}

/* A project's 24-hour token budget; blank or 0 clears the limit. The server
   clamps the value, so the field only has to be a number. */
async function setProjectTokenBudget(project) {
  const answer = await askName({
    title: "Project token budget",
    label: "Tokens per 24 hours (leave blank for no limit)",
    value: project.token_budget ? String(project.token_budget) : "",
    placeholder: "0",
    submitLabel: "Save",
  });
  if (answer == null) return;
  const budget = Math.max(0, Math.floor(Number(String(answer).replace(/[^0-9]/g, "")) || 0));
  await updateProject(project, { token_budget: budget });
}

/* One thread's own 24-hour token ceiling, above the project's. Blank or 0
   removes it; the server refuses a turn once the reported total reaches it. */
async function setThreadTokenBudget(conversation) {
  const answer = await askName({
    title: "Thread token budget",
    label: "Tokens per 24 hours for this thread (blank for no limit)",
    value: conversation.token_budget ? String(conversation.token_budget) : "",
    placeholder: "0",
    submitLabel: "Save",
  });
  if (answer == null) return;
  const budget = Math.max(0, Math.floor(Number(String(answer).replace(/[^0-9]/g, "")) || 0));
  const result = await api(`/api/conversations/${encodeURIComponent(conversation.id)}/update`, {
    method: "POST",
    body: JSON.stringify({ token_budget: budget }),
  });
  if (!result.ok) {
    toast(result.data.error || "Could not update that thread's budget.");
    return;
  }
  toast(budget ? `This thread may use ${budget} tokens per 24 hours.` : "Thread budget removed.");
  await loadConversations();
}

async function updateProject(project, patch) {
  const result = await api(`/api/projects/${encodeURIComponent(project.id)}/update`, {
    method: "POST",
    body: JSON.stringify(patch),
  });
  if (!result.ok) {
    toast(result.data.error || "Could not update that project.");
    return;
  }
  const wasActive = state.activeProjectId === project.id;
  await loadProjects();
  if (wasActive && patch.archived && state.activeProjectId !== project.id) {
    // Archiving the active project clears the server's pointer. Follow it to
    // whichever project the server chose instead of leaving a project the
    // server no longer scopes requests to highlighted in the UI.
    const next = state.projects.find((item) => item.id === state.activeProjectId) || null;
    await applyProjectSwitch(next);
    return;
  }
  if (wasActive) {
    state.activeProject = state.projects.find((item) => item.id === project.id) || null;
    renderProjectSwitcher();
  }
}

async function deleteProject(project) {
  const name = project.name || "this project";
  if (!confirm(`Delete the project "${name}"? Its threads are deleted with it. Files on disk are not touched.`)) return;
  const result = await api(`/api/projects/${encodeURIComponent(project.id)}/delete`, { method: "POST", body: "{}" });
  if (!result.ok) {
    toast(result.data.error || "Could not delete that project.");
    return;
  }
  if (state.activeProjectId === project.id) {
    // The delete route reports the server's fallback project by id, not a whole
    // object. Re-read the list so the switch uses its real name and folder.
    await loadProjects();
    const next = state.projects.find((item) => item.id === result.data.active) || null;
    await applyProjectSwitch(next);
  }
  await loadProjects();
  renderProjectSwitcher();
}

/* ------------------------------------------------------------------ */
/* skills: local SKILL.md folders                                        */
/* ------------------------------------------------------------------ */

async function loadSkills() {
  wireSkillInstall();
  wireSkillImport();
  const box = $("skillList");
  const result = await api("/api/skills");
  if (!result.ok) {
    box.replaceChildren();
    const note = document.createElement("p");
    note.className = "empty-note";
    note.textContent = result.data.error || "Skills folder not readable.";
    box.appendChild(note);
    return;
  }
  const payload = result.data.skills || result.data;
  state.skills = Array.isArray(payload) ? payload : [];
  fillRunSkillOptions();
  renderSkills();
  renderSkillsOverview();
  if ($("skillMenu") && !$("skillMenu").classList.contains("hidden")) renderSkillMenu();
  renderSkillChip();
}

/* ------------------------------------------------------------------ */
/* missions: coordinated multi-agent work                               */
/* ------------------------------------------------------------------ */

const MISSION_ACTIVE = ["planned", "running", "paused", "awaiting-approval"];

function missionStatusLabel(status) {
  switch (status) {
    case "planned":
      return "Queued";
    case "running":
      return "Running";
    case "paused":
      return "Paused";
    case "awaiting-approval":
      return "Waiting for approval";
    case "succeeded":
      return "Succeeded";
    case "failed":
      return "Failed";
    case "cancelled":
      return "Cancelled";
    case "done":
      return "Done";
    case "blocked":
      return "Blocked";
    default:
      return status ? String(status) : "Unknown";
  }
}

/** Settled over total, from the counts the server computed from its own rows. */
function missionProgress(mission) {
  const counts = (mission && mission.counts) || {};
  const total = Number(counts.total) || 0;
  const settled =
    (Number(counts.done) || 0) + (Number(counts.failed) || 0) + (Number(counts.blocked) || 0);
  return {
    settled,
    total,
    percent: total ? Math.round((settled / total) * 100) : 0,
  };
}

function missionIsActive(mission) {
  return !!mission && MISSION_ACTIVE.includes(mission.status);
}

function stopMissionPolling() {
  if (state.missionTimer) {
    clearTimeout(state.missionTimer);
    state.missionTimer = null;
  }
}

function scheduleMissionPoll() {
  stopMissionPolling();
  if (state.view !== "missions") return;
  if (!(state.missions || []).some(missionIsActive)) return;
  state.missionTimer = setTimeout(() => {
    void loadMissions();
  }, 2500);
}

async function loadMissions() {
  wireMissionForm();
  const rolesBox = $("missionRoles");
  const roles = await api("/api/mission-roles");
  if (rolesBox && roles.ok) {
    state.missionRoles = Array.isArray(roles.data.roles) ? roles.data.roles : [];
    renderMissionRoles();
  }
  const result = await api("/api/missions");
  const list = $("missionList");
  if (!list) return;
  if (!result.ok) {
    list.replaceChildren();
    const note = document.createElement("p");
    note.className = "empty-note";
    note.textContent = result.data.error || "Missions could not be read.";
    list.appendChild(note);
    return;
  }
  state.missions = Array.isArray(result.data.missions) ? result.data.missions : [];
  renderMissions();
  if (state.missionId) {
    const still = state.missions.some((mission) => mission.id === state.missionId);
    if (still) await openMission(state.missionId, { quiet: true });
    else state.missionId = null;
  }
  scheduleMissionPoll();
}

function renderMissionRoles() {
  const box = $("missionRoles");
  if (!box) return;
  box.replaceChildren();
  const roles = state.missionRoles || [];
  if (!roles.length) return;
  const intro = document.createElement("p");
  intro.className = "mission-roles-intro";
  intro.textContent =
    "Each agent runs on the model you pin here (blank uses the routed default). The role's tools come from its agent profile and are enforced server-side.";
  box.appendChild(intro);
  roles.forEach((agent) => {
    const row = document.createElement("div");
    row.className = "mission-role";
    const head = document.createElement("div");
    head.className = "mission-role-head";
    const name = document.createElement("strong");
    name.textContent = agent.name;
    const profile = document.createElement("span");
    profile.className = "mission-role-meta";
    profile.textContent = `${agent.profile} · ${(agent.tools || []).join(", ")}`;
    head.append(name, profile);
    const purpose = document.createElement("p");
    purpose.className = "mission-role-purpose";
    purpose.textContent = agent.purpose;
    const controls = document.createElement("div");
    controls.className = "mission-role-controls";
    const model = document.createElement("input");
    model.type = "text";
    model.className = "mission-model";
    model.value = agent.model || "";
    model.placeholder = "Routed default";
    model.setAttribute("aria-label", `${agent.name} model`);
    const enabled = document.createElement("label");
    enabled.className = "mission-role-enabled";
    const box2 = document.createElement("input");
    box2.type = "checkbox";
    box2.checked = agent.enabled !== false;
    enabled.append(box2, document.createTextNode("enabled"));
    const save = document.createElement("button");
    save.type = "button";
    save.className = "btn btn-quiet btn-small";
    save.textContent = "Save";
    save.addEventListener("click", async () => {
      save.disabled = true;
      const result = await api("/api/mission-roles", {
        method: "POST",
        body: JSON.stringify({
          role: agent.id,
          model: model.value.trim(),
          enabled: box2.checked,
        }),
      });
      save.textContent = result.ok ? "Saved" : "Failed";
      save.disabled = false;
      if (!result.ok) {
        const note = $("missionFormNote");
        if (note) note.textContent = result.data.error || "The role could not be saved.";
      }
    });
    controls.append(model, enabled, save);
    row.append(head, purpose, controls);
    box.appendChild(row);
  });
}

function missionBadge(status) {
  const badge = document.createElement("span");
  badge.className = `mission-badge mission-${status || "unknown"}`;
  badge.textContent = missionStatusLabel(status);
  return badge;
}

function missionAction(label, onClick, extra) {
  const button = document.createElement("button");
  button.type = "button";
  button.className = `btn btn-quiet btn-small${extra ? ` ${extra}` : ""}`;
  button.textContent = label;
  button.addEventListener("click", onClick);
  return button;
}

async function missionControl(id, action) {
  const result = await api(`/api/missions/${id}/${action}`, { method: "POST", body: "{}" });
  const note = $("missionFormNote");
  if (!result.ok && note) note.textContent = result.data.error || `${action} failed.`;
  await loadMissions();
}

function renderMissions() {
  const box = $("missionList");
  if (!box) return;
  box.replaceChildren();
  const missions = state.missions || [];
  if (!missions.length) {
    const note = document.createElement("p");
    note.className = "empty-note";
    note.textContent =
      "No missions yet. A mission plans the request, hands each task to its own agent and reports what actually ran.";
    box.appendChild(note);
    return;
  }
  missions.forEach((mission) => {
    const card = document.createElement("article");
    card.className = "mission-card";
    if (mission.id === state.missionId) card.classList.add("selected");
    const head = document.createElement("div");
    head.className = "mission-card-head";
    const goal = document.createElement("p");
    goal.className = "mission-goal";
    goal.textContent = mission.goal;
    head.append(goal, missionBadge(mission.status));
    const meta = document.createElement("div");
    meta.className = "mission-card-meta";
    const progress = missionProgress(mission);
    meta.textContent = `${mission.template} · ${progress.settled}/${progress.total} tasks settled · ${mission.counts.failed || 0} failed · parallel ${mission.parallel}`;
    const actions = document.createElement("div");
    actions.className = "form-actions";
    actions.append(
      missionAction("Open", () => void openMission(mission.id)),
      missionAction(mission.status === "paused" ? "Resume" : "Pause", () =>
        missionControl(mission.id, mission.status === "paused" ? "resume" : "pause"),
      ),
      missionAction("Cancel", () => missionControl(mission.id, "cancel")),
    );
    card.append(head, meta, actions);
    box.appendChild(card);
  });
}

async function openMission(id, options = {}) {
  state.missionId = id;
  const box = $("missionDetail");
  if (!box) return;
  const [detail, messages] = await Promise.all([
    api(`/api/missions/${id}`),
    api(`/api/missions/${id}/messages`),
  ]);
  if (!detail.ok) {
    box.classList.remove("hidden");
    box.textContent = detail.data.error || "The mission could not be read.";
    return;
  }
  const mission = detail.data.mission;
  box.classList.remove("hidden");
  box.replaceChildren();

  const head = document.createElement("div");
  head.className = "mission-detail-head";
  const title = document.createElement("h2");
  title.textContent = mission.goal;
  head.append(title, missionBadge(mission.status));
  const meta = document.createElement("p");
  meta.className = "mission-card-meta";
  const progress = missionProgress(mission);
  meta.textContent = `${progress.settled}/${progress.total} tasks settled · ${mission.counts.running || 0} running · ${mission.counts.failed || 0} failed · retries ${mission.maxRetries}`;
  const bar = document.createElement("div");
  bar.className = "mission-bar";
  const fill = document.createElement("span");
  fill.style.width = `${progress.percent}%`;
  bar.appendChild(fill);
  const controls = document.createElement("div");
  controls.className = "form-actions";
  controls.append(
    missionAction("Pause", () => missionControl(id, "pause")),
    missionAction("Resume", () => missionControl(id, "resume")),
    missionAction("Cancel", () => missionControl(id, "cancel")),
    missionAction("Advance now", () => missionControl(id, "advance")),
  );
  if (mission.status === "succeeded" || mission.status === "failed" || mission.status === "cancelled") {
    controls.appendChild(missionAction("Remove", () => missionControl(id, "remove")));
  }
  box.append(head, meta, bar, controls);

  if (mission.error) {
    const error = document.createElement("p");
    error.className = "mission-error";
    error.textContent = mission.error;
    box.appendChild(error);
  }

  const taskTitle = document.createElement("h3");
  taskTitle.className = "section-title";
  taskTitle.textContent = "Tasks";
  box.appendChild(taskTitle);

  (mission.tasks || []).forEach((task) => {
    const row = document.createElement("div");
    row.className = "mission-task";
    const line = document.createElement("div");
    line.className = "mission-task-head";
    const name = document.createElement("strong");
    name.textContent = `${task.roleName}: ${task.title}`;
    line.append(name, missionBadge(task.status));
    if (task.dependsOn && task.dependsOn.length) {
      const deps = document.createElement("span");
      deps.className = "mission-task-deps";
      deps.textContent = `after ${task.dependsOn.join(", ")}`;
      line.appendChild(deps);
    }
    row.appendChild(line);
    const facts = document.createElement("p");
    facts.className = "mission-task-facts";
    facts.textContent = [
      task.runId ? `run ${task.runId.slice(0, 8)}` : "no run yet",
      task.runStatus ? `run status ${task.runStatus}` : "",
      task.attempts ? `attempt ${task.attempts + 1}/${task.maxAttempts}` : "",
    ]
      .filter(Boolean)
      .join(" · ");
    row.appendChild(facts);
    if (task.summary) {
      const summary = document.createElement("p");
      summary.className = "mission-task-summary";
      summary.textContent = task.summary;
      row.appendChild(summary);
    }
    if (task.error) {
      const error = document.createElement("p");
      error.className = "mission-error";
      error.textContent = task.error;
      row.appendChild(error);
    }
    if ((task.needsApproval && !task.approved) || !["done", "failed", "blocked", "cancelled"].includes(task.status)) {
      const actions = document.createElement("div");
      actions.className = "form-actions";
      if (task.needsApproval && !task.approved) {
        actions.appendChild(
          missionAction("Approve task", async () => {
            const result = await api(`/api/missions/${id}/tasks/${task.id}/approve`, {
              method: "POST",
              body: "{}",
            });
            if (!result.ok) {
              const note = $("missionFormNote");
              if (note) note.textContent = result.data.error || "Approval failed.";
            }
            await loadMissions();
          }),
        );
      }
      if (!["done", "failed", "blocked", "cancelled"].includes(task.status)) {
        actions.appendChild(missionAction("Cancel task", () => missionControlTask(id, task.id)));
      }
      if (actions.childNodes.length) row.appendChild(actions);
    }
    box.appendChild(row);
  });

  const messageTitle = document.createElement("h3");
  messageTitle.className = "section-title";
  messageTitle.textContent = "Agent messages";
  box.appendChild(messageTitle);
  const list = document.createElement("div");
  list.className = "mission-messages";
  const entries = messages.ok && Array.isArray(messages.data.messages) ? messages.data.messages : [];
  if (!entries.length) {
    const note = document.createElement("p");
    note.className = "empty-note";
    note.textContent = "No messages recorded yet.";
    list.appendChild(note);
  }
  entries.forEach((entry) => {
    const item = document.createElement("div");
    item.className = `mission-message kind-${entry.kind}`;
    const from = document.createElement("span");
    from.className = "mission-message-from";
    from.textContent = `${entry.from || "system"} → ${entry.to || "team"}`;
    const kind = document.createElement("span");
    kind.className = "mission-message-kind";
    kind.textContent = entry.kind;
    const body = document.createElement("p");
    body.textContent = entry.body;
    item.append(from, kind, body);
    list.appendChild(item);
  });
  box.appendChild(list);

  const reportTitle = document.createElement("h3");
  reportTitle.className = "section-title";
  reportTitle.textContent = "Report";
  box.appendChild(reportTitle);
  const pre = document.createElement("pre");
  pre.className = "console-json mission-report";
  pre.textContent = mission.report
    ? JSON.stringify(mission.report, null, 2)
    : "The report appears when every task has settled.";
  box.appendChild(pre);
  if (!options.quiet) box.scrollIntoView({ block: "nearest" });
}

async function missionControlTask(id, taskId) {
  const result = await api(`/api/missions/${id}/tasks/${taskId}/cancel`, {
    method: "POST",
    body: "{}",
  });
  if (!result.ok) {
    const note = $("missionFormNote");
    if (note) note.textContent = result.data.error || "The task could not be cancelled.";
  }
  await loadMissions();
}

function wireMissionForm() {
  const form = $("missionForm");
  if (!form || form.dataset.wired === "1") return;
  form.dataset.wired = "1";
  const template = $("missionTemplate");
  const tasksField = $("missionTasksField");
  const syncTemplate = () => {
    if (!tasksField || !template) return;
    tasksField.classList.toggle("hidden", template.value !== "custom");
  };
  if (template) template.addEventListener("change", syncTemplate);
  syncTemplate();
  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    const note = $("missionFormNote");
    const button = $("missionStart");
    const goal = ($("missionGoal")?.value || "").trim();
    if (!goal) {
      if (note) note.textContent = "Describe what the team should accomplish.";
      return;
    }
    const body = {
      goal,
      template: template ? template.value : "feature",
      parallel: Number($("missionParallel")?.value) || 2,
      maxRetries: Number($("missionRetries")?.value) || 0,
      allowWrites: !!$("missionWrites")?.checked,
      allowCommands: !!$("missionCommands")?.checked,
      autoApprove: !!$("missionAutoApprove")?.checked,
    };
    if (body.template === "custom") {
      try {
        body.tasks = JSON.parse($("missionTasks")?.value || "[]");
      } catch {
        if (note) note.textContent = "The custom task list is not valid JSON.";
        return;
      }
    }
    if (button) button.disabled = true;
    if (note) note.textContent = "Starting…";
    const result = await api("/api/missions", { method: "POST", body: JSON.stringify(body) });
    if (button) button.disabled = false;
    if (!result.ok) {
      if (note) note.textContent = result.data.error || "The mission was refused.";
      return;
    }
    if (note) note.textContent = "";
    const goalBox = $("missionGoal");
    if (goalBox) goalBox.value = "";
    const id = result.data.mission && result.data.mission.id;
    await loadMissions();
    if (id) await openMission(id);
  });
}

/* plugins: one catalog over extensions and skills                       */
/* ------------------------------------------------------------------ */

function pluginError(plugin) {
  return String(plugin.error || plugin.blockedReason || "").trim();
}

function pluginPermissions(plugin) {
  const permissions = Array.isArray(plugin.permissions) ? plugin.permissions : [];
  return permissions.length ? permissions.join(", ") : "no permissions declared";
}

function pluginFacts(plugin) {
  const facts = [plugin.id];
  if (plugin.version) facts.push(`v${plugin.version}`);
  if (plugin.author) facts.push(plugin.author);
  const tools = Array.isArray(plugin.tools) ? plugin.tools.length : 0;
  const panels = Array.isArray(plugin.panels) ? plugin.panels.length : 0;
  if (tools) facts.push(`${tools} tool${tools === 1 ? "" : "s"}`);
  if (panels) facts.push(`${panels} panel${panels === 1 ? "" : "s"}`);
  if (plugin.kind === "skill" && plugin.source) facts.push(plugin.source);
  facts.push(pluginPermissions(plugin));
  return facts.join(" · ");
}

function pluginBadge(text, extra) {
  const badge = document.createElement("span");
  badge.className = "badge" + (extra ? ` ${extra}` : "");
  badge.textContent = text;
  return badge;
}

/* The plugin page is the one place that lists both kinds together, so the two
   loaders below are deliberately separate: the installed catalog comes from
   /api/plugins, and the marketplace from the registries a person added. */
async function loadPlugins() {
  wirePluginPage();
  const host = $("pluginsInstalled");
  if (!host) return;
  const result = await api("/api/plugins");
  if (!result.ok) {
    host.replaceChildren(pageNote(result.data.error || "Could not read the plugin catalog."));
    return;
  }
  state.plugins = Array.isArray(result.data.plugins) ? result.data.plugins : [];
  state.pluginCounts = result.data.counts || null;
  renderPlugins();
  await loadPluginMarketplace();
}

function renderPlugins() {
  const host = $("pluginsInstalled");
  if (!host) return;
  const summary = $("pluginsSummary");
  const counts = state.pluginCounts || {};
  const plugins = state.plugins || [];
  if (summary) {
    summary.replaceChildren();
    const row = document.createElement("div");
    row.className = "skill-row";
    const main = document.createElement("div");
    main.className = "skill-main";
    const strong = document.createElement("strong");
    strong.textContent = `${counts.total || 0} installed`;
    const line = document.createElement("p");
    const plural = (value, noun) => `${value} ${noun}${value === 1 ? "" : "s"}`;
    line.textContent = [
      `${counts.enabled || 0} enabled`,
      `${counts.disabled || 0} disabled`,
      plural(counts.extensions || 0, "extension"),
      plural(counts.skills || 0, "skill"),
    ].join(" · ");
    main.append(strong, line);
    row.appendChild(main);
    summary.appendChild(row);
  }
  host.replaceChildren();
  if (!plugins.length) {
    host.appendChild(pageNote("Nothing installed yet. Install an extension folder from Settings → Extensions, or add a SKILL.md folder on the Skills page."));
    return;
  }
  plugins.forEach((plugin) => host.appendChild(pluginRow(plugin)));
}

function pluginRow(plugin) {
  const broken = Boolean(pluginError(plugin));
  const row = document.createElement("div");
  row.className = "skill-row" + (plugin.enabled ? "" : " off") + (broken ? " broken" : "");
  const main = document.createElement("div");
  main.className = "skill-main";
  const name = document.createElement("strong");
  name.textContent = plugin.name || plugin.id;
  main.appendChild(name);
  const description = document.createElement("p");
  description.textContent = pluginError(plugin) || plugin.description || "No description.";
  main.appendChild(description);
  const facts = document.createElement("small");
  facts.className = "skill-meta";
  facts.textContent = pluginFacts(plugin);
  main.appendChild(facts);

  /* Settings are the plugin's own data, handed to its tools through the
     sandbox's `config` call. They are flat and bounded server-side, so the box
     shows exactly what the server will accept. */
  if (plugin.kind === "extension") {
    const details = document.createElement("details");
    details.className = "plugin-settings";
    const summary = document.createElement("summary");
    summary.textContent = "Settings";
    const area = document.createElement("textarea");
    area.rows = 4;
    area.spellcheck = false;
    area.setAttribute("aria-label", `Settings for ${plugin.name || plugin.id}`);
    const current = plugin.settings && typeof plugin.settings === "object" && !Array.isArray(plugin.settings) ? plugin.settings : {};
    area.value = JSON.stringify(current, null, 2);
    const save = document.createElement("button");
    save.type = "button";
    save.className = "btn btn-quiet btn-small";
    save.textContent = "Save settings";
    save.addEventListener("click", () => void savePluginSettings(plugin, area));
    details.append(summary, area, save);
    main.appendChild(details);
  }

  const side = document.createElement("div");
  side.className = "skill-side";
  side.appendChild(pluginBadge(plugin.kind === "extension" ? "Extension" : "Skill"));
  side.appendChild(
    pluginBadge(broken ? "Error" : plugin.enabled ? "Enabled" : "Disabled", broken ? "broken" : plugin.enabled ? "on" : ""),
  );

  const toggle = document.createElement("button");
  toggle.type = "button";
  toggle.className = "btn btn-quiet btn-small";
  toggle.textContent = plugin.enabled ? "Disable" : "Enable";
  toggle.addEventListener("click", async () => {
    toggle.disabled = true;
    await setPluginState(plugin, !plugin.enabled);
  });
  side.appendChild(toggle);

  const panels = Array.isArray(plugin.panels) ? plugin.panels : [];
  panels.forEach((panel) => {
    const open = document.createElement("button");
    open.type = "button";
    open.className = "btn btn-quiet btn-small";
    open.textContent = panel.title || panel.id;
    open.addEventListener("click", () => openExtensionPanel(plugin, panel));
    side.appendChild(open);
  });

  const remove = document.createElement("button");
  remove.type = "button";
  remove.className = "btn btn-quiet btn-small";
  remove.textContent = "Remove";
  remove.addEventListener("click", () => void removePlugin(plugin));
  side.appendChild(remove);

  row.append(main, side);
  return row;
}

async function setPluginState(plugin, enabled) {
  const result = await api(`/api/plugins/${plugin.kind}/${encodeURIComponent(plugin.id)}/state`, {
    method: "POST",
    body: JSON.stringify({ enabled }),
  });
  if (!result.ok) toast(result.data.error || "Could not change that plugin.");
  await loadPlugins();
  await loadSkills();
}

async function savePluginSettings(plugin, area) {
  let settings;
  try {
    settings = JSON.parse(area.value || "{}");
  } catch (error) {
    toast(`Settings must be valid JSON: ${error.message}`);
    return;
  }
  const result = await api(`/api/plugins/extension/${encodeURIComponent(plugin.id)}/settings`, {
    method: "POST",
    body: JSON.stringify({ settings }),
  });
  if (!result.ok) {
    toast(result.data.error || "Could not save those settings.");
    return;
  }
  toast("Settings saved. The plugin reads them on its next run.");
  await loadPlugins();
}

async function removePlugin(plugin) {
  const noun = plugin.kind === "skill" ? "skill" : "extension";
  if (!confirm(`Remove the ${noun} "${plugin.name || plugin.id}"? Its folder moves aside instead of being deleted.`)) return;
  const path =
    plugin.kind === "skill"
      ? `/api/skills/${encodeURIComponent(plugin.id)}/remove`
      : `/api/extensions/${encodeURIComponent(plugin.id)}/remove`;
  const result = await api(path, { method: "POST", body: "{}", confirmApproval: true });
  if (!result.ok) {
    toast(result.data.error || `Could not remove that ${noun}.`);
    return;
  }
  toast(`${noun === "skill" ? "Skill" : "Extension"} removed.`);
  await loadPlugins();
  await loadSkills();
}

/* ---------------------------------------------------------------- */
/* plugins: marketplace                                              */
/* ---------------------------------------------------------------- */

async function loadPluginMarketplace() {
  const host = $("pluginMarketplace");
  if (!host) return;
  const result = await api("/api/plugins/marketplace");
  if (!result.ok) {
    host.replaceChildren(pageNote(result.data.error || "Could not read the marketplace."));
    return;
  }
  state.marketplace = result.data;
  const registries = Array.isArray(result.data.registries) ? result.data.registries : [];
  const note = $("pluginsMarketplaceNote");
  if (note) {
    note.textContent = registries.length
      ? `${registries.length} ${registries.length === 1 ? "registry" : "registries"} configured. Every listing below comes from one of them; nothing is bundled.`
      : "No marketplace is bundled. Add the URL of a registry index to browse real plugins; until then this list stays empty rather than showing placeholders.";
  }
  renderPluginRegistries(result.data);
  renderMarketplaceEntries(result.data);
}

function renderPluginRegistries(data) {
  const host = $("pluginRegistries");
  if (!host) return;
  host.replaceChildren();
  const registries = Array.isArray(data.registries) ? data.registries : [];
  registries.forEach((registry) => {
    const row = document.createElement("div");
    row.className = "skill-row";
    const main = document.createElement("div");
    main.className = "skill-main";
    const strong = document.createElement("strong");
    strong.textContent = registry.name || registry.url;
    const url = document.createElement("p");
    url.textContent = registry.name ? registry.url : "Registry index";
    main.append(strong, url);
    row.appendChild(main);
    const side = document.createElement("div");
    side.className = "skill-side";
    const remove = document.createElement("button");
    remove.type = "button";
    remove.className = "btn btn-quiet btn-small";
    remove.textContent = "Remove";
    remove.addEventListener("click", () => void removePluginRegistry(registry.url));
    side.appendChild(remove);
    row.appendChild(side);
    host.appendChild(row);
  });
}

function renderMarketplaceEntries(data) {
  const host = $("pluginMarketplace");
  if (!host) return;
  const entries = Array.isArray(data.entries) ? data.entries : [];
  const query = String(state.pluginFilter || "").trim().toLowerCase();
  const filtered = entries.filter((entry) => {
    if (!query) return true;
    const haystack = [entry.id, entry.name, entry.author, entry.category, ...(Array.isArray(entry.tags) ? entry.tags : [])]
      .filter(Boolean)
      .join(" ")
      .toLowerCase();
    return haystack.includes(query);
  });
  host.replaceChildren();
  if (!entries.length) {
    host.appendChild(pageNote("No plugins are listed by the configured registries."));
  } else if (!filtered.length) {
    host.appendChild(pageNote(`No plugin matches "${state.pluginFilter}".`));
  }
  filtered.forEach((entry) => host.appendChild(marketplaceRow(entry)));

  const errors = $("pluginMarketplaceErrors");
  if (!errors) return;
  errors.replaceChildren();
  (Array.isArray(data.errors) ? data.errors : []).forEach((error) => {
    errors.appendChild(pageNote(`${error.registry || "Registry"}: ${error.error || "could not be read"}`));
  });
}

function marketplaceRow(entry) {
  const row = document.createElement("div");
  row.className = "skill-row";
  const main = document.createElement("div");
  main.className = "skill-main";
  const name = document.createElement("strong");
  name.textContent = entry.name || entry.id;
  main.appendChild(name);
  const description = document.createElement("p");
  description.textContent = entry.description || "No description in the registry.";
  main.appendChild(description);
  const facts = [entry.id];
  if (entry.version) facts.push(`v${entry.version}`);
  if (entry.author) facts.push(entry.author);
  if (entry.category) facts.push(entry.category);
  if (entry.requiresStudio) facts.push(`needs Studio ${entry.requiresStudio}+`);
  const permissions = Array.isArray(entry.permissions) && entry.permissions.length ? entry.permissions.join(", ") : "no permissions declared";
  facts.push(permissions);
  const meta = document.createElement("small");
  meta.className = "skill-meta";
  meta.textContent = facts.join(" · ");
  main.appendChild(meta);
  row.appendChild(main);

  const side = document.createElement("div");
  side.className = "skill-side";
  side.appendChild(pluginBadge(entry.kind === "skill" ? "Skill" : "Extension"));
  const install = document.createElement("button");
  install.type = "button";
  install.className = "btn btn-accent btn-small";
  install.textContent = "Install";
  install.addEventListener("click", () => void installMarketplacePlugin(entry, install));
  side.appendChild(install);
  row.appendChild(side);
  return row;
}

async function installMarketplacePlugin(entry, button) {
  button.disabled = true;
  button.textContent = "Installing…";
  const result = await api("/api/plugins/marketplace/install", {
    method: "POST",
    body: JSON.stringify({ id: entry.id }),
    confirmApproval: true,
  });
  button.disabled = false;
  button.textContent = "Install";
  if (!result.ok) {
    toast(result.data.error || "Could not install that plugin.");
    return;
  }
  toast(`${entry.name || entry.id} ${result.data.version || ""} installed (${pluginPermissions(result.data)}).`.replace(/\s+/g, " "));
  await loadPlugins();
}

async function addPluginRegistry() {
  const input = $("pluginRegistryUrl");
  const url = input ? input.value.trim() : "";
  if (!url) {
    toast("Paste a registry URL first.");
    return;
  }
  const result = await api("/api/plugins/marketplace/registries", {
    method: "POST",
    body: JSON.stringify({ url }),
  });
  if (!result.ok) {
    toast(result.data.error || "Could not add that registry.");
    return;
  }
  if (input) input.value = "";
  toast("Registry added.");
  await loadPluginMarketplace();
}

async function removePluginRegistry(url) {
  if (!confirm(`Remove the registry ${url}? Installed plugins stay installed.`)) return;
  const result = await api("/api/plugins/marketplace/registries/remove", {
    method: "POST",
    body: JSON.stringify({ url }),
  });
  if (!result.ok) {
    toast(result.data.error || "Could not remove that registry.");
    return;
  }
  toast("Registry removed.");
  await loadPluginMarketplace();
}

function wirePluginPage() {
  const refresh = $("pluginsRefresh");
  if (refresh && !refresh.dataset.wired) {
    refresh.dataset.wired = "1";
    refresh.addEventListener("click", () => void loadPlugins());
  }
  const add = $("pluginRegistryAdd");
  if (add && !add.dataset.wired) {
    add.dataset.wired = "1";
    add.addEventListener("click", () => void addPluginRegistry());
  }
  const search = $("pluginSearch");
  if (search && !search.dataset.wired) {
    search.dataset.wired = "1";
    search.addEventListener("input", () => {
      state.pluginFilter = search.value;
      if (state.marketplace) renderMarketplaceEntries(state.marketplace);
    });
  }
}

/* ------------------------------------------------------------------ */
/* memory: records the user asked the project to keep                   */
/* ------------------------------------------------------------------ */

async function loadMemory() {
  wireMemoryForm();
  const box = $("memoryList");
  const result = await api("/api/memory");
  if (!result.ok) {
    box.replaceChildren();
    const note = document.createElement("p");
    note.className = "empty-note";
    note.textContent = result.data.error || "Memory could not be read.";
    box.appendChild(note);
    return;
  }
  state.memory = Array.isArray(result.data.records) ? result.data.records : [];
  renderMemory();
}

function renderMemory() {
  const box = $("memoryList");
  box.replaceChildren();
  const records = state.memory || [];
  if (!records.length) {
    const note = document.createElement("p");
    note.className = "empty-note";
    note.textContent = "Nothing remembered yet. A record reaches a message only when they share words.";
    box.appendChild(note);
    return;
  }
  records.forEach((record) => {
    const card = document.createElement("div");
    card.className = "skill-card";
    card.innerHTML = '<span class="skill-card-text"><strong></strong><small></small></span>';
    card.querySelector("strong").textContent = record.title;
    const scope = record.global ? "every project" : "this project";
    card.querySelector("small").textContent = `${record.kind} · ${scope} · used ${record.uses || 0}×`;
    card.title = record.body || record.title;
    const forget = document.createElement("button");
    forget.type = "button";
    forget.className = "icon-btn tiny";
    forget.textContent = "×";
    forget.title = "Forget this record";
    forget.addEventListener("click", async (event) => {
      event.stopPropagation();
      const result = await api(`/api/memory/${encodeURIComponent(record.id)}/delete`, { method: "POST" });
      if (result.ok) loadMemory();
      else alert(result.data.error || "Could not forget that record.");
    });
    card.appendChild(forget);
    box.appendChild(card);
  });
}

function wireMemoryForm() {
  if (state.memoryWired) return;
  state.memoryWired = true;
  const save = async () => {
    const title = $("memoryTitle").value.trim();
    if (!title) {
      $("memoryTitle").focus();
      return;
    }
    const body = { kind: $("memoryKind").value, title, body: $("memoryBody").value };
    // An absent project means "the one I am working in"; empty means every one.
    if ($("memoryScope").value === "global") body.project = "";
    const result = await api("/api/memory", { method: "POST", body: JSON.stringify(body) });
    if (!result.ok) {
      alert(result.data.error || "Could not save that record.");
      return;
    }
    $("memoryTitle").value = "";
    $("memoryBody").value = "";
    loadMemory();
  };
  $("memorySave").addEventListener("click", save);
  $("memoryTitle").addEventListener("keydown", (event) => {
    if (event.key === "Enter") save();
  });
}

/* ------------------------------------------------------------------ */
/* code index                                                          */
/* ------------------------------------------------------------------ */

async function loadIndex() {
  const label = $("indexStatus");
  const result = await api("/api/index");
  if (!result.ok) {
    label.textContent = result.data.error || "The index could not be read.";
    return;
  }
  const files = Number(result.data.files || 0);
  const symbols = Number(result.data.symbols || 0);
  const languages = Array.isArray(result.data.languages) ? result.data.languages : [];
  label.textContent = `${files} file${files === 1 ? "" : "s"} · ${symbols} symbol${symbols === 1 ? "" : "s"}`;
  // The index says what it holds, and which languages it found it in, so an empty
  // index looks empty instead of broken.
  const cap = Number(result.data.max_files || 0);
  const truncated = result.data.truncated === true;
  label.title = [
    languages.length
      ? languages.map((entry) => `${entry.language}: ${entry.files}`).join(", ")
      : "Refresh to walk this folder.",
    cap ? `Limit ${cap} files${truncated ? " (reached)" : ""}.` : "",
  ]
    .filter(Boolean)
    .join(" · ");
  if ($("indexMaxFiles") && !state.indexCapLoaded) {
    $("indexMaxFiles").value = cap || 20000;
    state.indexCapLoaded = true;
  }
  wireIndex();
}

function renderIndexNote(text) {
  const box = $("indexResults");
  box.replaceChildren();
  const note = document.createElement("p");
  note.className = "empty-note";
  note.textContent = text;
  box.appendChild(note);
}

async function runIndexSearch(semantic) {
  const query = $("indexQuery").value.trim();
  if (!query) {
    $("indexQuery").focus();
    return;
  }
  const button = semantic ? $("indexMeaningBtn") : $("indexWordsBtn");
  button.disabled = true;
  const result = await api(`/api/index/${semantic ? "semantic" : "search"}?q=${encodeURIComponent(query)}`);
  button.disabled = false;
  if (!result.ok) {
    renderIndexNote(result.data.error || "The search failed.");
    return;
  }
  const hits = Array.isArray(result.data.hits) ? result.data.hits : [];
  if (!hits.length) {
    renderIndexNote(semantic
      ? "Nothing matched by meaning. A large index may still be embedding — search again in a moment."
      : "Nothing matched those words.");
    return;
  }
  const box = $("indexResults");
  box.replaceChildren();
  // A semantic pass that has not embedded everything says so, so a partial
  // ranking is never mistaken for a complete one.
  const header = document.createElement("p");
  header.className = "empty-note";
  header.textContent = semantic
    ? `${hits.length} by meaning${result.data.pending ? ` · ${result.data.embedded} embedded, ${result.data.pending} still to embed` : ""}`
    : `${hits.length} by words`;
  box.appendChild(header);
  hits.forEach((hit) => {
    const card = document.createElement("div");
    card.className = "skill-card";
    card.innerHTML = '<span class="skill-card-text"><strong></strong><small></small></span>';
    card.querySelector("strong").textContent = hit.name || hit.path;
    card.querySelector("small").textContent = `${hit.path}:${hit.line} · ${hit.kind} · ${hit.score}`;
    card.title = "Open this file";
    card.addEventListener("click", () => { openFile(hit.path); });
    box.appendChild(card);
  });
}

async function semanticSearch() {
  const query = $("prompt").value.trim();
  if (!query) { $("prompt").focus(); return; }
  const results = $("semanticResults");
  results.classList.remove("hidden");
  results.innerHTML = '<p class="empty-note">Searching the codebase by meaning…</p>';
  try {
    const result = await api(`/api/index/semantic?q=${encodeURIComponent(query)}`);
    if (!result.ok) {
      results.innerHTML = '<p class="empty-note muted">' + escapeHtml(result.data.error || "The search failed.") + "</p>";
      return;
    }
    const hits = Array.isArray(result.data.hits) ? result.data.hits : [];
    if (!hits.length) {
      results.innerHTML = '<p class="empty-note">Nothing matched that meaning. A large index may still be embedding — search again in a moment.</p>';
      return;
    }
    // A semantic pass that has not embedded everything says so, so a partial
    // ranking is never mistaken for a complete one.
    const pending = result.data.pending
      ? " · " + result.data.embedded + " embedded, " + result.data.pending + " still to embed"
      : "";
    results.innerHTML = '<p class="muted"><em>' + hits.length + "</em> match" + (hits.length > 1 ? "es" : "") + escapeHtml(pending) + "</p>";
    results.innerHTML += '<ul class="skill-list">';
    for (const hit of hits) {
      const label = (hit.path && hit.line) ? hit.path + ":" + hit.line : hit.path || "unnamed";
      results.innerHTML += '<li><a href="#" class="semantic-hit" data-path="' + escapeHtml(hit.path || "") + '" data-line="' + (hit.line || "0") + '">' + escapeHtml(label) + "</a></li>";
    }
    results.innerHTML += "</ul>";
    results.querySelectorAll("a.semantic-hit").forEach(link => {
      link.addEventListener("click", async (event) => {
        event.preventDefault();
        await openFile(link.dataset.path);
        const file = activeFile();
        // The file did not open (openFile has already said why): nothing to place.
        if (!file || file.path !== link.dataset.path) return;
        placeCaret(Number(link.dataset.line) || 1, 1);
      });
    });
  } catch (error) {
    results.innerHTML = '<p class="empty-note muted">Search error: ' + escapeHtml(error.message) + "</p>";
  }
}

async function refreshIndex() {
  const button = $("indexRefreshBtn");
  button.disabled = true;
  const result = await api("/api/index/refresh", { method: "POST" });
  button.disabled = false;
  if (!result.ok) {
    renderIndexNote(result.data.error || "The index could not be refreshed.");
    return;
  }
  await loadIndex();
  const skipped = (result.data.skipped_secret || 0) + (result.data.skipped_binary || 0)
    + (result.data.skipped_oversize || 0) + (result.data.skipped_excluded || 0);
  toast(`Index refreshed: ${result.data.added || 0} added, ${result.data.updated || 0} updated, ${result.data.removed || 0} removed${skipped ? `, ${skipped} skipped` : ""}.`);
}

async function saveEmbeddingModel() {
  const model = $("indexEmbeddingModel").value.trim();
  const result = await api("/api/config", { method: "POST", body: JSON.stringify({ embedding_model: model }) });
  if (!result.ok) {
    renderIndexNote(result.data.error || "The embedding model could not be saved.");
    return;
  }
  toast(model ? `Search by meaning uses ${model}.` : "Search by meaning is off: no embedding model set.");
}

async function saveIndexCap() {
  const wanted = Math.round(Number($("indexMaxFiles").value));
  const result = await api("/api/config", { method: "POST", body: JSON.stringify({ index_max_files: wanted }) });
  if (!result.ok) {
    renderIndexNote(result.data.error || "The index limit could not be saved.");
    return;
  }
  state.indexCapLoaded = false;
  toast(`The index may hold ${Number(result.data.index_max_files || wanted)} files. Refreshing.`);
  await refreshIndex();
  await loadIndex();
}

function wireIndex() {
  if (state.indexWired) return;
  state.indexWired = true;
  $("indexWordsBtn").addEventListener("click", () => runIndexSearch(false));
  $("indexMeaningBtn").addEventListener("click", () => runIndexSearch(true));
  $("indexRefreshBtn").addEventListener("click", refreshIndex);
  $("indexEmbeddingSave").addEventListener("click", saveEmbeddingModel);
  if ($("indexMaxFilesSave")) $("indexMaxFilesSave").addEventListener("click", saveIndexCap);
  $("indexQuery").addEventListener("keydown", (event) => {
    if (event.key === "Enter") runIndexSearch(false);
  });
}

function skillById(id) {
  return state.skills.find((skill) => skill.id === id) || null;
}

function skillCompatibilityNote(skill) {
  if (!skill || !skill.requires || skill.compatible !== false) return "";
  return `Needs Studio ${skill.requires} or newer`;
}

// The skills API names a load failure `error` and a description `description`.
// Older callers/tests used `last_error`/`summary`; accept both so a broken skill
// is never rendered as an ordinary one and every description is shown once.
function skillError(skill) {
  return (skill && (skill.error || skill.last_error)) || "";
}

function skillDescription(skill) {
  return (skill && (skill.description || skill.summary)) || "";
}

function renderSkills() {
  const box = $("skillList");
  if (state.openSkillId) {
    renderSkillDetail();
    return;
  }
  box.replaceChildren();
  $("skillBack").parentElement.parentElement.classList.add("hidden");
  box.classList.remove("hidden");
  if (!state.skills.length) {
    const note = document.createElement("p");
    note.className = "empty-note";
    note.textContent = "No skills found. Add SKILL.md folders in this project, or on the current computer, and they appear here.";
    box.appendChild(note);
    return;
  }
  state.skills.forEach((skill) => {
    const card = document.createElement("button");
    card.type = "button";
    card.className = "skill-card" + (skill.enabled && skill.compatible !== false ? "" : " off") + (skillError(skill) ? " broken" : "");
    card.innerHTML = '<svg class="icon" aria-hidden="true"><use href="#i-cube"/></svg>' +
      '<span class="skill-card-text"><strong></strong><small></small></span>';
    card.querySelector("strong").textContent = skill.name || skill.id;
    card.querySelector("small").textContent = skillCompatibilityNote(skill) || skillDescription(skill) || (skillError(skill) ? "Load error" : "SKILL.md");
    card.title = skill.path || skill.id;
    card.addEventListener("click", () => openSkillDetail(skill.id));
    box.appendChild(card);
  });
}

async function openSkillDetail(id) {
  state.openSkillId = id;
  state.skillDetail = null;
  renderSkillDetail();
  // The list shows a summary; the editor needs the file's real instructions.
  const result = await api(`/api/skills/${encodeURIComponent(id)}`);
  if (state.openSkillId !== id) return;
  if (result.ok && result.data.skill) {
    state.skillDetail = result.data.skill;
    renderSkillDetail();
  }
}

function skillUsageLine(skill) {
  if (!skill.uses) return "never used";
  const when = skill.last_used_at ? new Date(skill.last_used_at * 1000).toLocaleDateString() : "";
  return `used ${skill.uses} time${skill.uses === 1 ? "" : "s"}${when ? `, last ${when}` : ""}`;
}

function renderSkillDetail() {
  const box = $("skillList");
  const detail = $("skillDetail");
  const skill = skillById(state.openSkillId);
  if (!skill) {
    state.openSkillId = null;
    renderSkills();
    return;
  }
  box.classList.add("hidden");
  detail.classList.remove("hidden");
  $("skillDetailName").textContent = skill.name || skill.id;
  const body = $("skillDetailBody");
  body.replaceChildren();
  const error = skillError(skill);
  if (error) {
    const err = document.createElement("p");
    err.className = "state error";
    err.textContent = error;
    body.appendChild(err);
  }
  const meta = document.createElement("p");
  meta.className = "skill-meta";
  const facts = [skill.enabled ? "Enabled" : "Disabled", skill.source || "local"];
  if (skill.version) facts.push(`v${skill.version}`);
  facts.push(skillUsageLine(skill));
  if (skill.permissions && skill.permissions.length) facts.push(`declares ${skill.permissions.join(", ")}`);
  if (skill.modified) facts.push("edited since install");
  meta.textContent = facts.join(" · ");
  meta.title = skill.path || "";
  body.appendChild(meta);
  if (skill.description) {
    const desc = document.createElement("p");
    desc.textContent = skill.description;
    body.appendChild(desc);
  }
  if (skill.permissions && skill.permissions.length) {
    const declared = document.createElement("p");
    declared.className = "muted";
    declared.textContent = `Expects ${skill.permissions.join(", ")}. A skill is instructions, not code, so this declares what the run may need; the run's own permissions still decide what it can do.`;
    body.appendChild(declared);
  }
  if (!skill.writable || error) {
    const note = document.createElement("p");
    note.className = "muted";
    note.textContent = error
      ? "This skill could not be loaded, so there is nothing to edit."
      : "This skill is not in your user skills folder, so it is read-only here; edit its SKILL.md where it lives.";
    body.appendChild(note);
    return;
  }
  const label = document.createElement("label");
  label.className = "field";
  const caption = document.createElement("span");
  caption.textContent = "Instructions";
  const area = document.createElement("textarea");
  area.rows = 10;
  const loaded = state.skillDetail && state.skillDetail.id === skill.id;
  area.value = loaded ? state.skillDetail.body || "" : "";
  area.placeholder = loaded ? "" : "Loading instructions…";
  label.append(caption, area);
  body.appendChild(label);
  const actions = document.createElement("div");
  actions.className = "form-actions";
  const save = document.createElement("button");
  save.type = "button";
  save.className = "btn btn-accent btn-small";
  save.textContent = "Save instructions";
  save.addEventListener("click", () => saveSkillInstructions(skill.id, area.value));
  const remove = document.createElement("button");
  remove.type = "button";
  remove.className = "btn btn-quiet btn-small danger";
  remove.textContent = "Remove skill";
  remove.addEventListener("click", () => removeSkill(skill.id));
  actions.append(save);
  if (skill.origin) {
    // Only a skill imported from Git has a recorded origin to clone again.
    const refresh = document.createElement("button");
    refresh.type = "button";
    refresh.className = "btn btn-quiet btn-small";
    refresh.textContent = "Update from Git";
    refresh.title = `Clone ${skill.origin} again and replace this copy`;
    refresh.addEventListener("click", () => refreshSkill(skill.id, skill.origin));
    actions.append(refresh);
  }
  actions.append(remove);
  body.appendChild(actions);
  const note = document.createElement("p");
  note.className = "muted";
  note.textContent = "Usage is recorded whenever this skill rides along with a message.";
  body.appendChild(note);
}

async function refreshSkill(id, origin) {
  const answer = confirm(
    `Replace this skill's instructions with the current version of ${origin}?\n\nThe copy being replaced is kept under .removed in the skills folder.`,
  );
  if (!answer) return;
  const result = await api(`/api/skills/${encodeURIComponent(id)}/refresh`, {
    method: "POST",
    confirmApproval: true,
    body: "{}",
  });
  if (!result.ok) {
    toast(result.data.error || "Could not refresh that skill.");
    return;
  }
  toast(`Refreshed ${result.data.id} to v${result.data.version} (${result.data.files} file(s)).`);
  await loadSkills();
  await openSkillDetail(result.data.id);
}

async function installSkill() {
  const name = $("skillInstallName").value.trim();
  const instructions = $("skillInstallBody").value.trim();
  if (!name || !instructions) {
    toast("A skill needs a name and instructions.");
    return;
  }
  const result = await api("/api/skills/install", {
    method: "POST",
    confirmApproval: true,
    body: JSON.stringify({
      name,
      version: $("skillInstallVersion").value.trim(),
      description: $("skillInstallDescription").value.trim(),
      instructions,
    }),
  });
  if (!result.ok) {
    toast(result.data.error || "Could not install that skill.");
    return;
  }
  $("skillInstallName").value = "";
  $("skillInstallVersion").value = "";
  $("skillInstallDescription").value = "";
  $("skillInstallBody").value = "";
  toast(`Installed ${result.data.id} v${result.data.version}.`);
  await loadSkills();
  await openSkillDetail(result.data.id);
}

async function saveSkillInstructions(id, body) {
  if (!body.trim()) {
    toast("The instructions cannot be empty.");
    return;
  }
  const result = await api(`/api/skills/${encodeURIComponent(id)}/update`, {
    method: "POST",
    confirmApproval: true,
    body: JSON.stringify({ instructions: body }),
  });
  if (!result.ok) {
    toast(result.data.error || "Could not update that skill.");
    return;
  }
  toast(`Saved ${result.data.id} v${result.data.version}.`);
  await loadSkills();
  await openSkillDetail(result.data.id);
}

async function removeSkill(id) {
  if (!confirm(`Remove the skill "${id}"?\n\nIts folder is moved to .removed beside your other user skills, so it can be restored.`)) return;
  const result = await api(`/api/skills/${encodeURIComponent(id)}/remove`, {
    method: "POST",
    confirmApproval: true,
    body: JSON.stringify({}),
  });
  if (!result.ok) {
    toast(result.data.error || "Could not remove that skill.");
    return;
  }
  toast(`Removed ${id}; it moved to ${result.data.moved_to}.`);
  state.openSkillId = null;
  state.skillDetail = null;
  await loadSkills();
  renderSkills();
}

function wireSkillInstall() {
  const button = $("skillInstallBtn");
  if (!button || button.dataset.wired) return;
  button.dataset.wired = "1";
  button.addEventListener("click", installSkill);
}

function wireSkillImport() {
  const button = $("skillImportBtn");
  if (!button || button.dataset.wired) return;
  button.dataset.wired = "1";
  button.addEventListener("click", importSkill);
}

async function importSkill() {
  const source = $("skillImportSource").value.trim();
  if (!source) {
    toast("Give a Git URL or a folder holding a clone.");
    return;
  }
  const result = await api("/api/skills/import", {
    method: "POST",
    confirmApproval: true,
    body: JSON.stringify({ source, git_ref: $("skillImportRef").value.trim() }),
  });
  if (!result.ok) {
    toast(result.data.error || "Could not import that skill.");
    return;
  }
  $("skillImportSource").value = "";
  $("skillImportRef").value = "";
  toast(`Imported ${result.data.id} v${result.data.version} (${result.data.files} file(s)).`);
  await loadSkills();
  await openSkillDetail(result.data.id);
}

function renderSkillsOverview() {
  const host = $("skillsOverview");
  if (!host) return;
  host.replaceChildren();
  if (!state.skills.length) {
    const note = document.createElement("p");
    note.className = "state";
    note.textContent = "No skills on this computer yet. Create a folder with a SKILL.md file to add one.";
    host.appendChild(note);
  }
  state.skills.forEach((skill) => {
    const row = document.createElement("div");
    row.className = "skill-row" + (skill.enabled && skill.compatible !== false ? "" : " off") + (skillError(skill) ? " broken" : "");
    const main = document.createElement("div");
    main.className = "skill-main";
    const strong = document.createElement("strong");
    strong.textContent = skill.name || skill.id;
    main.appendChild(strong);
    const desc = document.createElement("p");
    desc.textContent = skillError(skill) || skillDescription(skill) || "No description in SKILL.md.";
    main.appendChild(desc);
    const path = document.createElement("small");
    path.className = "skill-path";
    path.textContent = skill.path || "";
    main.appendChild(path);
    const facts = [];
    if (skill.version) facts.push(`v${skill.version}`);
    if (skill.uses) facts.push(`${skill.uses} use${skill.uses === 1 ? "" : "s"}`);
    if (skill.modified) facts.push("edited since install");
    const blocked = skillCompatibilityNote(skill);
    if (blocked) facts.push(blocked);
    if (facts.length) {
      const meta = document.createElement("small");
      meta.className = "skill-meta";
      meta.textContent = facts.join(" · ");
      main.appendChild(meta);
    }
    row.appendChild(main);
    const side = document.createElement("div");
    side.className = "skill-side";
    if (!skillError(skill)) {
      const badge = document.createElement("span");
      badge.className = "badge" + (skill.enabled ? " on" : "");
      badge.textContent = skill.enabled ? "Enabled" : "Disabled";
      side.appendChild(badge);
    } else {
      const badge = document.createElement("span");
      badge.className = "badge broken";
      badge.textContent = "Failed to load";
      side.appendChild(badge);
    }
    if (!skillError(skill)) {
      const toggle = document.createElement("button");
      toggle.className = "btn btn-quiet btn-small";
      toggle.textContent = skill.enabled ? "Disable" : "Enable";
      toggle.addEventListener("click", async () => {
        toggle.disabled = true;
        const result = await api(`/api/skills/${encodeURIComponent(skill.id)}/state`, {
          method: "POST",
          body: JSON.stringify({ enabled: !skill.enabled }),
        });
        if (!result.ok) toast(result.data.error || "Could not change that skill.");
        await loadSkills();
      });
      side.appendChild(toggle);
    }
    row.appendChild(side);
    host.appendChild(row);
  });
}

const state = {
  conversations: [],
  currentId: null,
  currentTitle: "New thread",
  busy: false,
  sidebarMode: "threads",
  view: "chat",
  chatContext: null,
  mediaAttachments: [],
  /* Thread pane scope: "project" lists the active project's threads, "all"
     lists recent threads from every project, each labelled with its project. */
  threadScope: (() => { try { return localStorage.getItem("freeai-thread-scope") === "all" ? "all" : "project"; } catch { return "project"; } })(),
  /* Chrome that is not a resizable panel: the activity rail and the status
     bar. The centered thread is a placement of the assistant, not a fourth
     column, so it has its own switch too. */
  uiShow: { activity: true, status: true },
  chatCenter: false,
  /* Full-screen assistant: the dock covers the whole workbench until the user
     restores it. Independent of chatCenter so closing maximize returns to the
     placement the user had before. */
  chatMax: false,
  model: "auto",
  /* thinking: "" means "model default" (no reasoning parameter). The choice is
     per message and sticky for the session; the server resolves
     message > agent > project > global and reports which scope won. */
  thinking: (() => { try { return localStorage.getItem("freeai-thinking") || ""; } catch { return ""; } })(),
  thinkingLevels: null,
  platformModels: null,
  /* capabilities: `/api/capabilities`, or null when the server has no contract.
     Never a guess: only an explicit false hides a control. */
  capabilities: null,
  contextBudget: 6000,
  lastContextTokens: null,
  /* projects: real server-side scoping — the active project filters every
     conversation list, so switching changes which history the server serves. */
  projects: [],
  activeProject: null,
  activeProjectId: null,
  /* extensions: ids whose run request is in flight, so the row can show it and
     offer a cancel without polling the server. */
  extensionsRunning: new Set(),
  /* skills: local SKILL.md folders served by /api/skills. */
  skills: [],
  missions: [],
  missionRoles: [],
  missionId: null,
  missionTimer: null,
  engTimer: null,
  eng: null,
  engPipelines: [],
  engPipelineId: null,
  improve: null,
  quality: null,
  /* plugins: the unified catalog from /api/plugins, its counts, and the
     marketplace listing (registries, entries and per-registry errors). */
  plugins: [],
  pluginCounts: null,
  marketplace: null,
  pluginFilter: "",
  openSkillId: null,
  skillDetail: null,
  /* permissions: saved rules plus the audit trail from /api/permissions. */
  permissions: { actions: [], rules: [] },
  /* mcp: the registry, the tools of the last tested server, and the picked
     tool. Nothing is cached server-side, so the panel re-tests on demand. */
  mcp: { servers: [], tools: [], resources: [], prompts: [], target: null, health: {}, logs: {}, openLogs: new Set(), oauth: {} },
  /* activeSkillId: a skill the user picked in the composer. suggestedSkillId
     is a keyword match the composer offers when nothing was picked; either
     one rides with the next request as `skill`. */
  activeSkillId: null,
  suggestedSkillId: null,
  workspace: null,
  recentFolders: [],
  home: "~",
  usageQuery: { page: 1, sort: "created_at", dir: "desc", model: "", provider: "", from: "", to: "" },
  usageMeta: null,
  usageRows: [],
  tree: { dirs: new Map(), open: new Set(), selected: null, rootLoaded: false },
  files: new Map(), // path -> { path, name, content, original, language, size, scratch }
  openTabs: [], // "chat" | "file:<path>" | "scratch"
  activeKey: "chat",
};

const SCRATCH_KEY = "scratch";

/* ------------------------------------------------------------------ */
/* helpers                                                             */
/* ------------------------------------------------------------------ */

const ICONS = {
  spark: "i-spark",
  chat: "i-chat",
  folder: "i-folder",
  file: "i-file",
  chart: "i-chart",
  gear: "i-gear",
  plus: "i-plus",
  close: "i-close",
  chevron: "i-chevron",
  copy: "i-copy",
  user: "i-user",
};

function icon(name, extra = "") {
  return `<svg class="icon ${extra}" aria-hidden="true"><use href="#${ICONS[name] || name}"/></svg>`;
}

function escapeHtml(value) {
  return String(value ?? "").replace(/[&<>"']/g, (c) => ({
    "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;",
  }[c]));
}

function toast(message) {
  const box = $("toast");
  box.textContent = message;
  box.classList.remove("hidden");
  clearTimeout(toast.timer);
  toast.timer = setTimeout(() => box.classList.add("hidden"), 4000);
}

/* ---- updates: a check only, never an install --------------------- */

/* The server does the comparison; this only turns its answer into a sentence,
   so a failed check reads as a failure instead of a version. */
function updateStatusText(data) {
  if (!data || typeof data !== "object") return "The update check returned no answer.";
  if (data.error) return `Update check failed: ${data.error}`;
  const current = data.current || "unknown";
  if (!data.update_available) return `You are up to date (${current}).`;
  const latest = data.latest || "a newer release";
  const head = `Version ${latest} is available — this build is ${current}.`;
  if (!data.asset || !data.asset.name) {
    return `${head} No ${data.platform || "platform"} build is published for this machine; see the release page.`;
  }
  const size = typeof data.asset.size === "number" ? ` (${formatBytes(data.asset.size)})` : "";
  return `${head} Download ${data.asset.name}${size}.`;
}

/* A staged file is downloaded and verified but not installed; the sentence has to
   say both, or the panel reads like the upgrade already happened. */
function stagedStatusText(staged) {
  if (!staged || !staged.asset) return "";
  const size = typeof staged.bytes === "number" ? ` (${formatBytes(staged.bytes)})` : "";
  const hash = typeof staged.sha256 === "string" && staged.sha256 ? staged.sha256.slice(0, 12) : "";
  const verified = hash ? ` Its sha256 starts ${hash}…` : "";
  return `Staged ${staged.asset}${size} for ${staged.latest}.${verified} It is verified but not installed.`;
}

/* A prepared release is unpacked and verified but not installed: the running
   copy keeps going, so the sentence names the path to start instead. */
function preparedStatusText(prepared) {
  if (!prepared || !prepared.latest) return "";
  const where = typeof prepared.root === "string" && prepared.root ? prepared.root : "the data directory";
  const binary = typeof prepared.binary === "string" && prepared.binary ? prepared.binary : "its binary";
  return `Prepared ${prepared.latest} at ${where} (${binary}). Start that copy yourself; this running build is unchanged.`;
}

/* After a swap the installed file is the new build but the running process is still
   the old image, so the sentence has to say restart and where the old copy went. */
function appliedStatusText(applied) {
  if (!applied || !applied.latest) return "";
  const previous = applied.previous ? `the one it replaced was ${applied.previous}` : "the one it replaced";
  const backup = applied.backup ? `, kept at ${applied.backup}` : "";
  return ` ${applied.latest} now replaces this build; restart to run it. It replaced ${previous}${backup}.`;
}

/* A rollback puts the backup a swap kept back in place. Like the swap it only
   takes effect on the next start, so the sentence says restart and names where the
   newer build went. */
function rollbackStatusText(rollback) {
  if (!rollback || !rollback.restored) return "";
  const replaced = rollback.replaced ? ` over ${rollback.replaced}` : "";
  const kept = rollback.superseded ? ` The build it displaced is at ${rollback.superseded}.` : "";
  return ` ${rollback.restored} was restored${replaced}; restart to run it.${kept}`;
}

/* What an uninstall would remove, spelled out per tree: a panel that offers to
   delete data has to name the data. `removable: false` is the program folder
   declining (a source checkout, a package-managed install). */
function uninstallSummary(preview) {
  if (!preview || !preview.targets) return "";
  const parts = [];
  for (const key of ["install", "data", "config"]) {
    const part = preview.targets[key];
    if (!part) continue;
    const label = key === "install" ? "program folder" : key === "data" ? "data" : "settings";
    const what = part.exists ? `${part.files} files, ${part.bytes} bytes` : "nothing there";
    parts.push(`${label}: ${part.path} (${what})`);
  }
  const blocked =
    preview.targets.install && preview.targets.install.removable === false
      ? ` The program folder cannot be removed from here (${preview.targets.install.reason}), so this panel will not offer it.`
      : "";
  return `${parts.join("; ")}.${blocked}`;
}

/* What happened, per tree: removed, kept, scheduled for when the window closes,
   already absent, or failed with its reason. */
function uninstallReportText(report) {
  if (!report || !report.targets) return "Nothing to remove.";
  const lines = [];
  for (const key of ["install", "data", "config"]) {
    const part = report.targets[key];
    if (!part) continue;
    const label = key === "install" ? "Program folder" : key === "data" ? "Data" : "Settings";
    if (part.kept) lines.push(`${label} kept at ${part.path}.`);
    else if (part.removed) lines.push(`${label} removed.`);
    else if (part.pending)
      lines.push(
        part.scheduled
          ? `${label} is emptied; ${part.pending} will be deleted when this window closes.`
          : `${label} is emptied; ${part.pending} stays until you delete it after closing this window.`,
      );
    else if (part.existed === false) lines.push(`${label} was not there.`);
    else lines.push(`${label} could not be removed${part.error ? `: ${part.error}` : ""}.`);
  }
  return lines.join(" ");
}

function showUpdateActions(flags) {
  if (flags.stage !== undefined && $("updateStage")) {
    $("updateStage").classList.toggle("hidden", !flags.stage);
  }
  if (flags.discard !== undefined && $("updateDiscard")) {
    $("updateDiscard").classList.toggle("hidden", !flags.discard);
  }
  if (flags.prepare !== undefined && $("updatePrepare")) {
    $("updatePrepare").classList.toggle("hidden", !flags.prepare);
  }
  if (flags.preparedDiscard !== undefined && $("updatePreparedDiscard")) {
    $("updatePreparedDiscard").classList.toggle("hidden", !flags.preparedDiscard);
  }
  if (flags.swap !== undefined && $("updateSwap")) {
    $("updateSwap").classList.toggle("hidden", !flags.swap);
  }
  if (flags.rollback !== undefined && $("updateRollback")) {
    $("updateRollback").classList.toggle("hidden", !flags.rollback);
  }
}

async function loadStagedUpdate() {
  const host = $("updateStaged");
  if (!host) return;
  try {
    const { data } = await api("/api/update/staged");
    const staged = data && data.staged ? data.staged : null;
    host.textContent = stagedStatusText(staged);
    if (staged && data.size_matches === false) {
      host.textContent += " The file is not the size it was verified at; discard it and stage it again.";
    }
    showUpdateActions({
      discard: Boolean(staged && data.present),
      prepare: Boolean(staged && data.present),
    });
  } catch {
    host.textContent = "";
  }
}

async function stageUpdate() {
  const button = $("updateStage");
  const status = $("updateStatus");
  if (!status) return;
  if (button) button.disabled = true;
  status.textContent = "Downloading and verifying…";
  try {
    // The server answers 409 with needs_approval while no rule allows `update`;
    // confirmApproval asks once and retries with approve, and a deny rule still
    // wins because the server checks it first.
    const { ok, data } = await api("/api/update/stage", {
      method: "POST",
      body: "{}",
      confirmApproval: true,
    });
    if (!ok) {
      status.textContent = `Download refused: ${data.error || "no answer"}`;
      return;
    }
    status.textContent = "Downloaded and verified against its published checksum.";
    await loadStagedUpdate();
  } catch (error) {
    status.textContent = `Download failed: ${error && error.message ? error.message : "no answer"}`;
  } finally {
    if (button) button.disabled = false;
  }
}

async function loadPreparedUpdate() {
  const host = $("updatePrepared");
  if (!host) return;
  try {
    const { data } = await api("/api/update/prepared");
    const prepared = data && data.prepared ? data.prepared : null;
    host.textContent = preparedStatusText(prepared);
    if (prepared && data.binary_exists === false) {
      host.textContent += " The unpacked binary is gone; prepare the update again.";
    }
    const applied = data && data.applied;
    const rollback = data && data.rollback;
    // A rollback of the swap in the record replaces what that swap said: the
    // server clears the record on the next swap, so a mismatch means one of the
    // two files is stale and neither sentence is repeated.
    const undid =
      Boolean(rollback && rollback.restored) &&
      (!applied || !applied.latest || rollback.replaced === applied.latest);
    host.textContent += undid ? rollbackStatusText(rollback) : appliedStatusText(applied);
    showUpdateActions({
      preparedDiscard: Boolean(prepared && data.present),
      swap: Boolean(prepared && data.binary_exists),
      // The backup only exists until the next start clears it, so the action is
      // offered exactly while the record and an installed swap make it real.
      rollback: Boolean(!undid && applied && applied.latest),
    });
  } catch {
    host.textContent = "";
  }
}

async function prepareUpdate() {
  const status = $("updateStatus");
  const button = $("updatePrepare");
  if (button) button.disabled = true;
  if (status) status.textContent = "Verifying and unpacking…";
  try {
    const { ok, data } = await api("/api/update/prepare", {
      method: "POST",
      body: "{}",
      confirmApproval: true,
    });
    if (!ok) {
      if (status) status.textContent = `Could not prepare the update: ${data.error || "no answer"}`;
      return;
    }
    if (status) status.textContent = `Prepared ${data.prepared.latest}.`;
    await loadPreparedUpdate();
  } catch (error) {
    if (status) status.textContent = `Could not prepare the update: ${error.message}`;
  } finally {
    if (button) button.disabled = false;
  }
}

async function swapUpdate() {
  const status = $("updateStatus");
  const button = $("updateSwap");
  if (button) button.disabled = true;
  if (status) status.textContent = "Replacing this build's binary…";
  try {
    const { ok, data } = await api("/api/update/swap", {
      method: "POST",
      body: "{}",
      confirmApproval: true,
    });
    if (!ok) {
      if (status) status.textContent = `Not replaced: ${data.error || "no answer"}`;
      return;
    }
    if (status) {
      status.textContent = `This build's binary is now ${data.applied.latest}. Restart to run it.`;
    }
    await loadPreparedUpdate();
  } catch (error) {
    if (status) status.textContent = `Not replaced: ${error.message}`;
  } finally {
    if (button) button.disabled = false;
  }
}

async function rollbackUpdate() {
  const status = $("updateStatus");
  const button = $("updateRollback");
  if (button) button.disabled = true;
  if (status) status.textContent = "Putting the previous build back…";
  try {
    const { ok, data } = await api("/api/update/rollback", {
      method: "POST",
      body: "{}",
      confirmApproval: true,
    });
    if (!ok) {
      if (status) status.textContent = `Not restored: ${data.error || "no answer"}`;
      return;
    }
    if (status) status.textContent = rollbackStatusText(data.rollback).trim();
    await loadPreparedUpdate();
  } catch (error) {
    if (status) status.textContent = `Not restored: ${error.message}`;
  } finally {
    if (button) button.disabled = false;
  }
}

async function discardPreparedUpdate() {
  const status = $("updateStatus");
  try {
    const { ok, data } = await api("/api/update/prepared/discard", {
      method: "POST",
      body: "{}",
    });
    if (status) {
      status.textContent =
        ok && data.removed ? "The prepared update was removed." : "Nothing was prepared.";
    }
    await loadPreparedUpdate();
  } catch (error) {
    if (status) status.textContent = `Could not remove the prepared update: ${error.message}`;
  }
}

async function discardUpdate() {
  const status = $("updateStatus");
  try {
    const { ok, data } = await api("/api/update/staged/discard", {
      method: "POST",
      body: "{}",
    });
    if (status) {
      status.textContent =
        ok && data.removed ? "The staged update was discarded." : "Nothing was staged.";
    }
    await loadStagedUpdate();
  } catch (error) {
    if (status) status.textContent = `Could not discard the staged update: ${error.message}`;
  }
}

async function loadUninstallPreview() {
  const host = $("uninstallTargets");
  if (!host) return;
  const button = $("uninstallGo");
  try {
    const { ok, data } = await api("/api/uninstall/preview");
    if (!ok) {
      host.textContent = data.error || "Could not read what would be removed.";
      if (button) button.disabled = true;
      return;
    }
    host.textContent = uninstallSummary(data);
    state.uninstallConfirmation = data.confirmation || "";
    const install = data.targets && data.targets.install;
    if (button) button.disabled = Boolean(install && install.removable === false);
  } catch {
    host.textContent = "Could not read what would be removed.";
  }
}

async function uninstallStudio() {
  const status = $("uninstallStatus");
  const button = $("uninstallGo");
  const confirmation = (state && state.uninstallConfirmation) || "";
  if (!confirmation) {
    if (status) status.textContent = "Open this panel again so it can read the paths first.";
    return;
  }
  const keepData = Boolean($("uninstallKeepData") && $("uninstallKeepData").checked);
  const keepConfig = Boolean($("uninstallKeepConfig") && $("uninstallKeepConfig").checked);
  const data = keepData ? "Your chats, projects and extensions stay." : "Your chats, projects and extensions are deleted.";
  const settings = keepConfig ? "Your settings and keys stay." : "Your settings and keys are deleted.";
  if (!window.confirm(`Uninstall Sarthi Studio from this computer?\n\nData folder: ${confirmation}\n${data}\n${settings}\n\nThis cannot be undone.`)) {
    return;
  }
  if (button) button.disabled = true;
  if (status) status.textContent = "Removing…";
  try {
    const result = await api("/api/uninstall", {
      method: "POST",
      // The confirmation token is the data folder's own path: a saved allow rule
      // for `uninstall` is not enough to delete anything on its own.
      body: JSON.stringify({ confirm: confirmation, keepData, keepConfig }),
      confirmApproval: true,
    });
    if (!result.ok) {
      if (status) status.textContent = `Nothing was removed: ${result.data.error || "no answer"}`;
      return;
    }
    if (status) status.textContent = uninstallReportText(result.data.uninstall);
    await loadUninstallPreview();
  } catch (error) {
    if (status) status.textContent = `Uninstall failed: ${error.message}`;
  } finally {
    if (button) button.disabled = false;
  }
}

async function loadAppVersion() {
  const host = $("aboutVersion");
  if (!host) return;
  try {
    const { data } = await api("/api/health");
    if (data && data.version) host.textContent = data.version;
  } catch {
    // The card keeps "unknown"; inventing a version would be worse.
  }
}

async function checkForUpdates() {
  const button = $("updateCheck");
  const status = $("updateStatus");
  if (!button || !status) return;
  button.disabled = true;
  status.textContent = "Checking the public release page…";
  try {
    const { data } = await api("/api/update/check");
    status.textContent = updateStatusText(data);
    // Only a newer release with an asset for this machine can be downloaded.
    showUpdateActions({ stage: Boolean(data && data.update_available && data.asset) });
    await loadStagedUpdate();
    await loadPreparedUpdate();
  } catch (error) {
    status.textContent = `Update check failed: ${error && error.message ? error.message : "no answer"}`;
  } finally {
    button.disabled = false;
  }
}

async function api(path, options = {}) {
  const { confirmApproval, ...request } = options;
  const send = async (body) => {
    const response = await fetch(path, {
      ...request,
      headers: { "Content-Type": "application/json", ...(request.headers || {}) },
      ...(body === undefined ? {} : { body }),
    });
    const data = await response.json().catch(() => ({}));
    if (!response.ok && !data.error) data.error = `Request failed (HTTP ${response.status})`;
    return { ok: response.ok, status: response.status, data };
  };
  let result = await send(undefined);
  // A saved "ask" rule answers 409 instead of running. The second request is
  // the person's explicit yes — never a silent retry, and a deny rule still
  // wins because the server checks it before reading `approve`.
  if (confirmApproval && result.status === 409 && result.data.needs_approval) {
    if (!window.confirm(`${result.data.error}\n\nApprove this one time?`)) return result;
    let body = request.body;
    try {
      body = JSON.stringify({ ...JSON.parse(request.body || "{}"), approve: true });
    } catch {
      body = request.body;
    }
    result = await send(body);
  }
  return result;
}

function formatBytes(bytes) {
  if (!Number.isFinite(bytes) || bytes < 0) return "—";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

function basename(path) {
  const clean = String(path || "").replace(/\/+$/, "");
  return clean.split("/").pop() || clean;
}

function parentPath(path) {
  const clean = String(path || "").replace(/\/+$/, "");
  const index = clean.lastIndexOf("/");
  return index <= 0 ? "" : clean.slice(0, index);
}

/* The status bar's short connection label. The IDE shell builds that bar after
   the footer, so without this the dot could turn bad while the label still said
   "Router connected" — a status line contradicting itself. */
function connectionStatusLabel(text) {
  return String(text || "").replace(/…/g, "").trim() || "router";
}

function setConnection(kind, text) {
  const dot = $("connDot");
  const pillDot = $("connPill").querySelector(".conn-dot");
  dot.classList.toggle("ok", kind === "ok");
  dot.classList.toggle("bad", kind === "bad");
  pillDot.classList.toggle("ok", kind === "ok");
  pillDot.classList.toggle("bad", kind === "bad");
  $("connText").textContent = text;
  $("connPillText").textContent = text;
  if ($("connPill")) $("connPill").title = text;
  if ($("statusConn")) $("statusConn").textContent = connectionStatusLabel(text);
  if ($("statusConnDot")) {
    $("statusConnDot").className = "dot" + (kind === "ok" ? " ok" : kind === "bad" ? " bad" : "");
  }
}

function autoGrow(textarea) {
  if (!textarea) return;
  textarea.style.height = "auto";
  const max = 190;
  textarea.style.height = `${Math.min(textarea.scrollHeight, max)}px`;
  textarea.style.overflowY = textarea.scrollHeight > max ? "auto" : "hidden";
}

/* ------------------------------------------------------------------ */
/* markdown (escaped first, then a small safe subset)                  */
/* ------------------------------------------------------------------ */

function inlineMarkdown(text) {
  const codes = [];
  let html = escapeHtml(text);
  html = html.replace(/`([^`\n]+)`/g, (_, code) => {
    codes.push(code);
    return `\u0000${codes.length - 1}\u0000`;
  });
  html = html.replace(/\*\*([^*\n]+)\*\*/g, "<strong>$1</strong>");
  html = html.replace(/(^|[^\w*])\*([^*\n]+)\*(?![\w*])/g, "$1<em>$2</em>");
  html = html.replace(/~~([^~\n]+)~~/g, "<del>$1</del>");
  html = html.replace(
    /\[([^\]]+)\]\((https?:\/\/[^\s)]+)\)/g,
    '<a href="$2" target="_blank" rel="noopener noreferrer">$1</a>',
  );
  html = html.replace(/\n/g, "<br>");
  html = html.replace(/\u0000(\d+)\u0000/g, (_, index) => `<code>${codes[Number(index)]}</code>`);
  return html;
}

function codeBlockHtml(code, language) {
  const label = language || "code";
  // The same tested tokenizer the editor uses. It escapes before wrapping, and
  // returns escaped plain text for an unknown language or an oversized buffer.
  const painted = typeof highlightCode === "function" ? highlightCode(code, language) : escapeHtml(code);
  return `<div class="code-block"><div class="code-head"><span>${escapeHtml(label)}</span>` +
    `<button type="button" class="code-copy" data-copy-code aria-label="Copy ${escapeHtml(label)} code">Copy</button></div>` +
    `<pre><code class="hljs language-${escapeHtml(label)}">${painted}</code></pre></div>`;
}

function renderMarkdown(source) {
  const lines = String(source ?? "").replace(/\r\n?/g, "\n").split("\n");
  const out = [];
  let paragraph = [];
  let list = null;

  const flushParagraph = () => {
    if (paragraph.length) {
      out.push(`<p>${inlineMarkdown(paragraph.join("\n"))}</p>`);
      paragraph = [];
    }
  };
  const flushList = () => {
    if (list) {
      out.push(`<${list.tag}>${list.items.map((item) => `<li>${inlineMarkdown(item)}</li>`).join("")}</${list.tag}>`);
      list = null;
    }
  };
  const flushAll = () => { flushParagraph(); flushList(); };

  for (let i = 0; i < lines.length; i += 1) {
    const line = lines[i];

    const fence = line.match(/^\s*```\s*([\w.+#-]*)\s*$/);
    if (fence) {
      flushAll();
      const code = [];
      i += 1;
      while (i < lines.length && !/^\s*```\s*$/.test(lines[i])) {
        code.push(lines[i]);
        i += 1;
      }
      out.push(codeBlockHtml(code.join("\n"), fence[1]));
      continue;
    }

    if (!line.trim()) { flushAll(); continue; }

    const heading = line.match(/^(#{1,6})\s+(.*)$/);
    if (heading) {
      flushAll();
      const level = Math.min(heading[1].length + 1, 6);
      out.push(`<h${level}>${inlineMarkdown(heading[2])}</h${level}>`);
      continue;
    }

    if (/^\s*(---|\*\*\*|___)\s*$/.test(line)) { flushAll(); out.push("<hr>"); continue; }

    if (/^>\s?/.test(line)) {
      flushAll();
      const quoted = [];
      while (i < lines.length && /^>\s?/.test(lines[i])) {
        quoted.push(lines[i].replace(/^>\s?/, ""));
        i += 1;
      }
      i -= 1;
      out.push(`<blockquote>${inlineMarkdown(quoted.join("\n"))}</blockquote>`);
      continue;
    }

    const bullet = line.match(/^\s*[-*+]\s+(.*)$/);
    const numbered = line.match(/^\s*\d+[.)]\s+(.*)$/);
    if (bullet || numbered) {
      flushParagraph();
      const tag = bullet ? "ul" : "ol";
      if (!list || list.tag !== tag) { flushList(); list = { tag, items: [] }; }
      list.items.push((bullet || numbered)[1]);
      continue;
    }

    paragraph.push(line);
  }
  flushAll();
  return out.join("");
}

/* ------------------------------------------------------------------ */
/* tabs                                                                */
/* ------------------------------------------------------------------ */

function chatTabKey() { return "chat"; }

function fileKey(path) { return `file:${path}`; }

function keyPath(key) {
  return key.startsWith("file:") ? key.slice(5) : key === SCRATCH_KEY ? SCRATCH_KEY : null;
}

function activeFile() {
  const path = keyPath(state.activeKey);
  return path ? state.files.get(path) || null : null;
}

function syncWorkspaceTabs() {
  if (!window.SaarthiWorkspace) return;
  window.SaarthiWorkspace.set({
    openTabs: state.openTabs.slice(),
    activeTab: state.activeKey,
    workspacePath: state.workspace ? (state.workspace.absolute_path || state.workspace.path || null) : null,
  });
}

function syncWorkspacePath() {
  if (!window.SaarthiWorkspace) return;
  const manager = window.SaarthiWorkspace;
  const current = manager.get();
  const workspacePath = state.workspace ? (state.workspace.absolute_path || state.workspace.path || null) : null;
  const patch = { workspacePath };
  // A selection names a file in one folder and cannot survive opening a
  // different one; leaving it set would highlight nothing in the new gallery.
  if (current.workspacePath && current.workspacePath !== workspacePath) patch.selectedArtifact = null;
  manager.set(patch);
}

function renderTabs() {
  const box = $("tabs");
  box.replaceChildren();

  const chatTab = document.createElement("button");
  chatTab.className = "tab" + (state.activeKey === chatTabKey() ? " active" : "");
  chatTab.setAttribute("role", "tab");
  chatTab.innerHTML = `${icon("chat")}<span class="tab-label"></span>`;
  chatTab.querySelector(".tab-label").textContent = state.currentTitle || "New thread";
  chatTab.addEventListener("click", () => activateTab(chatTabKey()));
  box.appendChild(chatTab);

  state.openTabs.filter((key) => key !== chatTabKey()).forEach((key) => {
    const file = state.files.get(keyPath(key));
    if (!file) return;
    const tab = document.createElement("button");
    tab.className = "tab" + (state.activeKey === key ? " active" : "");
    tab.setAttribute("role", "tab");
    tab.innerHTML = `${icon(file.scratch ? "spark" : "file")}<span class="tab-label"></span>` +
      `<span class="tab-dirty hidden"></span><span class="tab-close">${icon("close")}</span>`;
    const label = file.scratch ? "Scratch pad" : basename(file.path);
    tab.querySelector(".tab-label").textContent = label;
    tab.title = file.scratch ? "Scratch pad" : file.path;
    if (file.content !== file.original) tab.querySelector(".tab-dirty").classList.remove("hidden");
    tab.addEventListener("click", (event) => {
      if (event.target.closest(".tab-close")) return;
      activateTab(key);
    });
    tab.querySelector(".tab-close").addEventListener("click", (event) => {
      event.stopPropagation();
      closeTab(key);
    });
    box.appendChild(tab);
  });
  syncWorkspaceTabs();
}

const VIEWS = [
  "home",
  "chat",
  "editor",
  "settings",
  "usage",
  "router",
  "local",
  "skills",
  "plugins",
  "workspaces",
  "agents",
  "integrations",
  "artifacts",
  "automation",
  "runs",
  "missions",
  "engineering",
  "improve",
  "quality",
  "devops",
  "collab",
  "security",
  "knowledge",
  "marketplace",
  "performance",
];

const ACTIVITY_FOR_VIEW = {
  home: "home",
  chat: "chats",
  workspaces: "projects",
  artifacts: "artifacts",
  integrations: "integrations",
  settings: "settings",
};

function setView(view) {
  state.view = view;
  if (window.SaarthiWorkspace && ACTIVITY_FOR_VIEW[view]) {
    window.SaarthiWorkspace.set({ activity: ACTIVITY_FOR_VIEW[view] });
  }
  // Live mission status is polled only while the page is open.
  if (view !== "missions") stopMissionPolling();
  if (view !== "collab") stopCollabLive();
  if (view !== "engineering") stopEngineeringPolling();
  VIEWS.forEach((name) => {
    const section = $(`${name}View`);
    if (section) section.classList.toggle("hidden", view !== name);
    const button = $(`${name}Btn`);
    if (button) button.classList.toggle("active", view === name);
  });
  document.body.classList.remove("nav-open");
  $("scrim").classList.add("hidden");
  if (view === "chat") setTimeout(() => $("prompt").focus(), 30);
  if (view === "usage") loadUsage();
  if (view === "router") {
    loadConsoleStatus();
    loadRouterList();
  }
  if (view === "local") void loadLocal();
  if (view === "skills") renderSkillsOverview();
  if (view === "plugins") void loadPlugins();
  if (view === "workspaces") renderWorkspaces();
  if (view === "agents") renderAgents();
  if (view === "integrations") loadIntegrations();
  if (view === "artifacts") renderArtifacts();
  if (view === "automation") loadWorkflows();
  if (view === "runs") void loadRuns();
  if (view === "missions") void loadMissions();
  if (view === "engineering") void loadEngineering();
  if (view === "improve") void loadImprove();
  if (view === "quality") void loadQuality();
  if (view === "devops") void loadDevOps();
  if (view === "collab") void loadCollab();
  if (view === "security") void loadSecurity();
  if (view === "knowledge") void loadKnowledge();
  if (view === "marketplace") void loadMarketplace();
  if (view === "performance") void loadPerformance();
}

function activateTab(key) {
  state.activeKey = key;
  renderTabs();
  if (key === chatTabKey()) {
    setView("chat");
    return;
  }
  renderEditor();
  setView("editor");
}

function closeTab(key) {
  const file = state.files.get(keyPath(key));
  if (file && file.content !== file.original) {
    if (!confirm(`Close "${file.scratch ? "Scratch pad" : basename(file.path)}" without saving?`)) return;
  }
  state.openTabs = state.openTabs.filter((item) => item !== key);
  state.files.delete(keyPath(key));
  // A closed tab is not a crash: its mirror has done its job.
  if (file) void discardDraft(file.path);
  if (state.activeKey === key) {
    const next = state.openTabs[state.openTabs.length - 1] || chatTabKey();
    activateTab(next);
  } else {
    renderTabs();
  }
}

/* ------------------------------------------------------------------ */
/* chat                                                                */
/* ------------------------------------------------------------------ */

function addMessage(role, content, options = {}) {
  const { meta = null, error = false, attachment = null, media = null, scroll = true, before = null } = options;
  $("welcome").classList.add("hidden");

  const row = document.createElement("div");
  row.className = `msg msg-${role}` + (error ? " error" : "");

  const head = document.createElement("div");
  head.className = "msg-head";
  head.innerHTML = `<span class="msg-avatar ${role === "assistant" ? "assistant" : ""}">` +
    `${role === "assistant" ? icon("tardigrade") : icon("user")}</span>` +
    `<span class="msg-author">${role === "assistant" ? "Sarthi Studio" : "You"}</span>` +
    `<span class="msg-meta"></span>`;
  if (meta) {
    const parts = [];
    if (meta.model) parts.push(meta.model);
    if (meta.provider) parts.push(meta.provider);
    if (Array.isArray(meta.fallbacks) && meta.fallbacks.length) {
      parts.push(`${meta.fallbacks.length} fallback${meta.fallbacks.length === 1 ? "" : "s"}`);
    }
    // A skill the user did not pick is shown, never silent: the reply says which
    // instructions were attached on its behalf.
    if (Array.isArray(meta.auto_skills) && meta.auto_skills.length) {
      parts.push(`skill ${meta.auto_skills.join(", ")}`);
    }
    if (Array.isArray(meta.memory_used) && meta.memory_used.length) {
      parts.push(`${meta.memory_used.length} memor${meta.memory_used.length === 1 ? "y" : "ies"}`);
    }
    if (Array.isArray(meta.retrieved) && meta.retrieved.length) {
      parts.push(`${meta.retrieved.length} code hit${meta.retrieved.length === 1 ? "" : "s"}`);
    }
    if (meta.latency_ms != null) parts.push(`${meta.latency_ms} ms`);
    if (meta.total_tokens != null) parts.push(`${meta.total_tokens} tokens`);
    pushContextMeta(parts, meta);
    head.querySelector(".msg-meta").textContent = parts.join(" · ");
    head.querySelector(".msg-meta").title = contextMetaTitle(meta);
  } else if (role === "assistant") {
    head.querySelector(".msg-meta").textContent = "";
  }
  row.appendChild(head);

  if (role === "assistant") {
    const body = document.createElement("div");
    body.className = "msg-body";
    body.innerHTML = renderMarkdown(content);
    row.appendChild(body);

    if (!error) appendMessageActions(row, [{ label: "Copy reply", run: () => copyText(content, "Reply copied.") }]);
  } else {
    const card = document.createElement("div");
    card.className = "msg-card";
    card.textContent = content;
    row.appendChild(card);
    if (media && media.length) row.appendChild(mediaStrip(media));
    if (attachment) {
      const note = document.createElement("div");
      note.className = "msg-attachment";
      note.innerHTML = `${icon("file")}<span></span>`;
      note.querySelector("span").textContent = attachment;
      note.title = attachment;
      row.appendChild(note);
    }
    appendMessageActions(row, [
      { label: "Copy", run: () => copyText(content, "Message copied.") },
      { label: "Resend", run: () => sendMessage(content) },
    ]);
  }

  if (before) $("messages").insertBefore(row, before);
  else $("messages").appendChild(row);
  // A bulk history render appends thousands of rows. Scrolling after each one
  // forces a layout per message (measured at 3.6 s for 2,000 messages); the
  // caller scrolls once when the batch is complete.
  if (scroll) scrollChat();
  // Callers (the live stream row above all) keep updating the row after it
  // is added; without this they silently get undefined.
  return row;
}

/* Context compression is reported, never hidden: condensed or dropped turns
   change what the model could see, so the reply row says so. */
function pushContextMeta(parts, meta) {
  if (meta.context_trimmed) parts.push(`${meta.context_trimmed} condensed`);
  if (meta.context_dropped) parts.push(`${meta.context_dropped} dropped`);
  if (meta.context_saved_tokens) parts.push(`~${formatCount(meta.context_saved_tokens)} saved`);
}

function contextMetaTitle(meta) {
  const bits = [];
  if (Array.isArray(meta.auto_skills) && meta.auto_skills.length) {
    bits.push(`matched skill${meta.auto_skills.length === 1 ? "" : "s"}: ${meta.auto_skills.join(", ")}`);
  }
  if (Array.isArray(meta.memory_used) && meta.memory_used.length) {
    bits.push(`memory given to the model: ${meta.memory_used.join("; ")}`);
  }
  if (Array.isArray(meta.retrieved) && meta.retrieved.length) {
    bits.push(`code the index matched: ${meta.retrieved.join("; ")}`);
  }
  if (meta.context_tokens != null) bits.push(`${formatCount(meta.context_tokens)} tokens sent`);
  if (meta.context_budget) bits.push(`budget ${formatCount(meta.context_budget)}`);
  if (meta.context_saved_tokens) bits.push(`${formatCount(meta.context_saved_tokens)} estimated tokens kept out`);
  if (meta.context_dropped) bits.push(`${meta.context_dropped} message(s) not sent at all`);
  return bits.join(" · ");
}

function appendMessageActions(row, actions) {
  // A single horizontal row of small buttons under the message. Previously
  // these sat in a separate strip; keeping them in one row means the actions
  // read left-to-right instead of stacking vertically.
  const tools = document.createElement("div");
  tools.className = "msg-actions";
  actions.forEach((action) => {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "msg-action";
    button.textContent = action.label;
    button.addEventListener("click", action.run);
    tools.appendChild(button);
  });
  row.appendChild(tools);
}

function scrollChat() {
  const box = $("chatScroll");
  box.scrollTop = box.scrollHeight;
}

function setBusy(value) {
  state.busy = value;
  $("sendBtn").disabled = value;
  $("attachContextBtn").disabled = value;
  $("mediaAttachBtn").disabled = value;
  $("messages").setAttribute("aria-busy", String(Boolean(value)));
  $("thinking").classList.toggle("hidden", !value);
  if (value) scrollChat();
}

async function copyText(text, message) {
  try {
    await navigator.clipboard.writeText(text);
    toast(message);
  } catch {
    const scratch = document.createElement("textarea");
    scratch.value = text;
    document.body.appendChild(scratch);
    scratch.select();
    document.execCommand("copy");
    scratch.remove();
    toast(message);
  }
}

async function loadConversations() {
  // The workspace sidebar is one project tree, so it always reads the same
  // complete list. The active project still scopes new threads and chat turns.
  const result = await api("/api/conversations?scope=all");
  if (!result.ok) {
    toast(result.data.error || "Could not load history.");
    return;
  }
  state.conversations = Array.isArray(result.data) ? result.data : [];
  renderThreadPaneHead();
  renderConversations();
}

/* The pane header names the thread's context so sidebar threads always read
   as "this project's threads" or "recent threads across projects". */
function renderThreadPaneHead() {
  const label = $("threadPaneLabel");
  if (!label) return;
  if (state.threadScope === "all") {
    label.textContent = "Recent — all projects";
  } else {
    const project = activeProjectName();
    label.textContent = `Recent in ${project}`;
  }
  $("threadScopeBtn").textContent = state.threadScope === "all" ? "This project" : "All projects";
  $("threadScopeBtn").title =
    state.threadScope === "all"
      ? "Back to showing this project's threads only"
      : "Show recent threads from every project";
}

/* "3m ago" style badge for thread rows. Unknown timestamps stay blank. */
function relativeTime(epoch, now = Date.now() / 1000) {
  const seconds = Number(epoch);
  if (!Number.isFinite(seconds) || seconds <= 0) return "";
  const delta = Math.max(0, now - seconds);
  if (delta < 60) return "just now";
  if (delta < 3600) return `${Math.floor(delta / 60)}m ago`;
  if (delta < 86400) return `${Math.floor(delta / 3600)}h ago`;
  if (delta < 7 * 86400) return `${Math.floor(delta / 86400)}d ago`;
  return new Date(seconds * 1000).toLocaleDateString(undefined, { month: "short", day: "numeric" });
}

/// A thread matches when its title or project contains the filter. Pure so the
/// rule can be tested without a DOM, and case-insensitive so typing "auth"
/// finds "Fix Auth flow".
function filterConversations(conversations, query) {
  const needle = String(query || "").trim().toLowerCase();
  if (!needle) return conversations;
  return conversations.filter((conversation) =>
    `${conversation.title || ""} ${conversation.project || ""}`.toLowerCase().includes(needle)
  );
}

function renderConversations() {
  const box = $("conversationList");
  box.replaceChildren();
  if (!state.conversations.length) {
    const note = document.createElement("p");
    note.className = "empty-note";
    note.textContent = "No threads yet. Ask something to start one.";
    box.appendChild(note);
    return;
  }
  const filterInput = $("threadFilter");
  const conversations = filterConversations(state.conversations, filterInput ? filterInput.value : "");
  if (!conversations.length) {
    const note = document.createElement("p");
    note.className = "empty-note";
    note.textContent = "No threads match that filter.";
    box.appendChild(note);
    return;
  }
  conversations.forEach((conversation) => {
    const item = document.createElement("div");
    const isOpen = conversation.id === state.currentId;
    item.className = "thread-item" + (isOpen ? " active" : "");
    item.innerHTML = `${icon("chat", "thread-icon")}<span class="thread-title"></span>` +
      (state.threadScope === "all"
        ? `<span class="thread-project" title="This thread belongs to this project"></span>`
        : "") +
      `<button class="thread-budget" title="Token budget for this thread" aria-label="Token budget for this thread">${icon("chart")}</button>` +
      `<button class="thread-delete" title="Delete thread" aria-label="Delete thread">${icon("close")}</button>` +
      `<span class="thread-time"></span>` +
      (isOpen ? `<span class="thread-open" title="This thread is open in the chat view">open</span>` : "");
    item.querySelector(".thread-title").textContent = conversation.title;
    const projectChip = item.querySelector(".thread-project");
    if (projectChip) projectChip.textContent = conversation.project || "";
    item.querySelector(".thread-time").textContent = relativeTime(conversation.updated_at);
    item.title = `${conversation.title} — ${relativeTime(conversation.updated_at)}`;
    item.addEventListener("click", (event) => {
      if (event.target.closest(".thread-delete, .thread-budget")) return;
      openConversation(conversation.id);
    });
    item.querySelector(".thread-budget").addEventListener("click", async (event) => {
      event.stopPropagation();
      await setThreadTokenBudget(conversation);
    });
    item.querySelector(".thread-delete").addEventListener("click", async (event) => {
      event.stopPropagation();
      if (!confirm(`Delete "${conversation.title}" and its local history?`)) return;
      await api(`/api/conversations/${encodeURIComponent(conversation.id)}/delete`, { method: "POST", body: "{}" });
      if (state.currentId === conversation.id) {
        state.currentId = null;
        state.currentTitle = "New thread";
        rememberThread(null);
        if (window.SaarthiWorkspace) window.SaarthiWorkspace.set({ conversationId: null });
        $("messages").replaceChildren();
        $("welcome").classList.remove("hidden");
        renderTabs();
      }
      await loadConversations();
      toast("Thread deleted.");
    });
    box.appendChild(item);
  });
}

/* Live thread mirroring: the server pushes a tiny refresh hint whenever a
   conversation changes (another tab sent a message, a stream finished, a
   thread was created or deleted). The affected tab refetches just that
   thread — no full reload, no invented content. */
let mirrorTimer = null;

function setupMirroring() {
  if (typeof EventSource === "undefined") return;
  let source;
  try {
    source = new EventSource("/api/events");
  } catch {
    return; // SSE unavailable in this embedding.
  }
  source.onopen = () => {
    if (typeof window.refreshJarvisConnection === "function") window.refreshJarvisConnection();
  };
  source.addEventListener("conversation-changed", (ev) => {
    let data = null;
    try {
      data = JSON.parse(ev.data);
    } catch {
      return;
    }
    if (data && data.type === "notice") {
      // A failure somewhere the person is not looking (a scheduled workflow,
      // another view). The existing toast is the notification channel.
      const line = [data.title, data.detail].filter(Boolean).join(": ");
      if (line) toast(line);
      return;
    }
    if (data && data.type === "agent-run-changed") {
      // `state.view` is the left rail (explorer/search/...), never "runs", so a
      // gate on it meant the panel only ever changed on a manual Refresh - and an
      // async pause (the run parks at its next step boundary) never showed up.
      void refreshRunsPanel(data.run_id);
      return;
    }
    if (data && (data.type === "local-pull" || data.type === "local-models-changed")) {
      handleLocalEvent(data);
      return;
    }
    if (data && data.type === "jarvis-connection") {
      if (typeof window.applyJarvisConnectionEvent === "function") window.applyJarvisConnectionEvent(data);
      return;
    }
    if (!data || !data.conversation_id) return;
    // This tab already shows the live streaming row for that thread.
    if (state.busy && streamTargetId === data.conversation_id) return;
    clearTimeout(mirrorTimer);
    mirrorTimer = setTimeout(() => {
      if (state.currentId === data.conversation_id) void openConversation(data.conversation_id);
      void loadConversations();
    }, 250);
  });
}

/* The thread a refresh should come back to. `state.currentId` only lives as long
   as the page, so the open thread's id is kept beside the other preferences. */
const THREAD_KEY = "freeai-current-thread";

function rememberedThreadId() {
  if (window.SaarthiWorkspace) {
    const saved = window.SaarthiWorkspace.get().conversationId;
    if (saved) return saved;
  }
  try {
    return localStorage.getItem(THREAD_KEY) || "";
  } catch {
    return "";
  }
}

function rememberThread(id) {
  if (window.SaarthiWorkspace) window.SaarthiWorkspace.set({ conversationId: id || null });
  try {
    if (id) localStorage.setItem(THREAD_KEY, String(id));
    else localStorage.removeItem(THREAD_KEY);
  } catch {
    /* private mode: the thread still opens, it just will not survive a reload */
  }
}

/* Which thread a fresh page reopens: the remembered one, but only while the
   server still lists it — a thread deleted elsewhere must not strand the view. */
function threadToRestore(conversations, storedId = rememberedThreadId()) {
  if (!storedId) return null;
  const list = Array.isArray(conversations) ? conversations : [];
  return list.some((entry) => entry.id === storedId) ? storedId : null;
}

/* The IDE shell puts the conversation inside the AI dock, whose column is sized
   by the right panel's width. Opening or creating a thread has to bring that
   surface back; the legacy shell has no dock, so this does nothing there. */
function revealChatDock() {
  if (!$("aiDock")) return;
  if (state.panelShow && state.panelShow.right === false) togglePanel("right");
}

/* A long thread is opened newest-first. Rendering every row at once blocks
   the main thread for hundreds of milliseconds per thousand messages, so the
   initial view is the latest page and older pages are added on request. All
   messages stay in memory; this is presentation paging, not data loss. */
const HISTORY_PAGE_SIZE = 200;

function renderMessageHistory(messages) {
  const first = Math.max(0, messages.length - HISTORY_PAGE_SIZE);
  messages.slice(first).forEach((message) => addMessage(
    message.role === "assistant" ? "assistant" : "user",
    message.content,
    {
      media: Array.isArray(message.attachments) && message.attachments.length ? message.attachments : null,
      scroll: false,
    },
  ));
  if (first > 0) addEarlierMessagesControl(messages, first);
}

function addEarlierMessagesControl(messages, remaining) {
  const button = document.createElement("button");
  button.type = "button";
  button.className = "btn load-earlier";
  const label = () => {
    const count = Math.min(remaining, HISTORY_PAGE_SIZE);
    button.textContent = `Load ${count} earlier message${count === 1 ? "" : "s"} (${remaining} hidden)`;
  };
  label();
  button.addEventListener("click", () => {
    const box = $("chatScroll");
    const height = box.scrollHeight;
    const top = box.scrollTop;
    const from = Math.max(0, remaining - HISTORY_PAGE_SIZE);
    messages.slice(from, remaining).forEach((message) => addMessage(
      message.role === "assistant" ? "assistant" : "user",
      message.content,
      {
        media: Array.isArray(message.attachments) && message.attachments.length ? message.attachments : null,
        scroll: false,
        before: button,
      },
    ));
    remaining = from;
    // Keep the reader on the same message rather than jumping to the bottom.
    box.scrollTop = top + (box.scrollHeight - height);
    if (remaining > 0) label();
    else button.remove();
  });
  $("messages").prepend(button);
}

async function openConversation(id) {
  const result = await api(`/api/conversations/${encodeURIComponent(id)}/messages`);
  if (!result.ok) {
    toast(result.data.error || "Could not load that thread.");
    return;
  }
  state.currentId = id;
  rememberThread(id);
  revealChatDock();
  const match = state.conversations.find((entry) => entry.id === id);
  state.currentTitle = match ? match.title : "Thread";
  // Restore this thread's own pick, not its last answer's model: an Auto thread
  // must stay Auto, and one thread's manual pick must not leak into another.
  // `model` is the model that answered; `model_selection` is what the user chose.
  state.chatModel = match ? (match.model_selection || null) : null;
  try { localStorage.setItem("freeai-chat-model", state.chatModel || ""); } catch { /* private mode */ }
  renderModelChipLabel();
  // A live streaming row for this thread keeps its place across re-renders:
  // switching away and back must not hide the in-flight reply.
  const liveRow = state.busy && streamRow && streamRow.isConnected && streamTargetId === id ? streamRow : null;
  $("messages").replaceChildren();
  const messages = Array.isArray(result.data) ? result.data : [];
  $("welcome").classList.toggle("hidden", messages.length > 0 || Boolean(liveRow));
  renderMessageHistory(messages);
  if (liveRow) $("messages").appendChild(liveRow);
  addRetryToLastAssistant();
  scrollChat();
  renderConversations();
  renderTabs();
  activateTab(chatTabKey());
}

async function newConversation() {
  const result = await api("/api/conversations", {
    method: "POST",
    body: JSON.stringify({ title: "New thread" }),
  });
  if (!result.ok) {
    toast(result.data.error || "Could not create a thread.");
    return;
  }
  state.currentId = result.data.id;
  state.currentTitle = result.data.title || "New thread";
  rememberThread(state.currentId);
  revealChatDock();
  $("messages").replaceChildren();
  $("welcome").classList.remove("hidden");
  await loadConversations();
  renderTabs();
  activateTab(chatTabKey());
  $("prompt").focus();
}

/* Streaming chat: one AbortController per request. Stop aborts the fetch —
   the server's ReplyRecorder saves the partial reply, so nothing is lost. */

/* Deep search toggle: researches the next message on the web with visible
   steps and cited sources. Sticky in localStorage, like a mode switch. */
function setDeepSearch(on) {
  state.deepSearch = Boolean(on);
  try { localStorage.setItem("deepSearch", String(state.deepSearch)); } catch { /* private mode */ }
  $("deepToggle").classList.toggle("active", state.deepSearch);
  $("deepToggle").setAttribute("aria-pressed", String(state.deepSearch));
}

try { setDeepSearch(localStorage.getItem("deepSearch") === "true"); } catch { /* private mode */ }

/* Composer toolbar: every tool stays on one line. When the row runs out of
   room, the last tools move into a hamburger menu that slides open. */
let composerToolsItems = [];
let composerToolsQueued = false;

function setComposerMoreOpen(open) {
  const menu = $("composerMoreMenu");
  const button = $("composerMoreBtn");
  if (!menu || !button) return;
  menu.classList.toggle("open", open);
  button.classList.toggle("active", open);
  button.setAttribute("aria-expanded", String(open));
  if (!open) {
    if (typeof closeSkillMenu === "function") closeSkillMenu();
    if (typeof toggleThinkingMenu === "function") toggleThinkingMenu(false);
  }
}

function layoutComposerTools() {
  const bar = document.querySelector(".composer-bar");
  const tools = $("composerTools");
  const menu = $("composerMoreMenu");
  const wrap = $("composerMoreWrap");
  if (!bar || !tools || !menu || !wrap) return;
  if (menu.classList.contains("open")) return;
  composerToolsItems.forEach((item) => tools.appendChild(item));
  bar.classList.remove("condensed");
  wrap.classList.add("hidden");
  if (tools.scrollWidth <= tools.clientWidth + 1) return;
  bar.classList.add("condensed");
  wrap.classList.remove("hidden");
  for (let index = composerToolsItems.length - 1; index >= 0; index -= 1) {
    if (tools.scrollWidth <= tools.clientWidth + 1) break;
    const item = composerToolsItems[index];
    if (item.style.display === "none" || !item.parentElement) continue;
    menu.insertBefore(item, menu.firstChild);
  }
}

function queueComposerToolsLayout() {
  if (composerToolsQueued) return;
  composerToolsQueued = true;
  window.requestAnimationFrame(() => {
    composerToolsQueued = false;
    layoutComposerTools();
  });
}

function initComposerOverflow() {
  const tools = $("composerTools");
  const menu = $("composerMoreMenu");
  const button = $("composerMoreBtn");
  const wrap = $("composerMoreWrap");
  if (!tools || !menu || !button || !wrap) return;
  composerToolsItems = Array.from(tools.children);
  button.addEventListener("click", (event) => {
    event.stopPropagation();
    setComposerMoreOpen(!menu.classList.contains("open"));
  });
  menu.addEventListener("click", (event) => event.stopPropagation());
  document.addEventListener("click", () => setComposerMoreOpen(false));
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && menu.classList.contains("open")) setComposerMoreOpen(false);
  });
  const relayout = () => {
    setComposerMoreOpen(false);
    queueComposerToolsLayout();
  };
  window.addEventListener("resize", relayout);
  if (window.ResizeObserver) {
    const observer = new ResizeObserver(relayout);
    observer.observe(document.querySelector(".composer-bar") || tools);
  }
  queueComposerToolsLayout();
  if (document.fonts && document.fonts.ready) {
    document.fonts.ready.then(() => layoutComposerTools());
  }
}

async function sendMessage(preset = null, options = {}) {
  if (state.busy) return;
  const retrying = Boolean(options.retry);
  const message = String(preset ?? $("prompt").value).trim();
  if (!message && !retrying) { $("prompt").focus(); return; }
  if (retrying && !state.currentId) { toast("Open a thread before retrying a reply."); return; }

  if (!retrying && !state.currentId) {
    const created = await api("/api/conversations", {
      method: "POST",
      body: JSON.stringify({ title: message.slice(0, 64) }),
    });
    if (!created.ok) {
      toast(created.data.error || "Could not create a thread.");
      return;
    }
    state.currentId = created.data.id;
    state.currentTitle = created.data.title || message.slice(0, 64);
    rememberThread(state.currentId);
  }

  const context = retrying ? null : state.chatContext;
  const skillId = retrying ? null : effectiveSkillId();
  // A suggestion is per-message: it is consumed by this send. An explicit
  // pick stays until the user clears it.
  state.suggestedSkillId = null;
  renderSkillChip();
  if (!retrying) {
    $("prompt").value = "";
    autoGrow($("prompt"));
    addMessage("user", message, {
      attachment: context ? (context.scratch ? "Scratch pad attached" : context.path) : null,
      media: state.mediaAttachments.slice(),
    });
  } else {
    // The server rewinds to the same user row. Remove the failed/old assistant
    // rows after it here too, so the transcript does not show a duplicate while
    // the replacement streams.
    dropAssistantRowsAfterLastUser();
  }
  const attachmentsToSend = retrying ? [] : state.mediaAttachments.map(({ kind, ref }) => ({ kind, ref }));
  if (!retrying) clearMediaAttachments();
  // Show the estimate again until the router reports the real count.
  state.lastContextTokens = null;
  updateContextMeter();
  setBusy(true);
  streamTargetId = state.currentId;
  const deepSteps = [];
  const deepSources = [];
  const reasoningSummary = [];
  const controller = new AbortController();
  state.abort = controller;
  addStreamRow();

  let answer = "";
  let failed = null;
  let aborted = false;
  try {
    const response = await fetch("/api/chat/stream", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        conversation_id: state.currentId,
        message: retrying ? "" : message,
        retry: retrying || undefined,
        code: context ? context.content : "",
        language: context ? context.language : "text",
        skill: skillId || undefined,
        deepsearch: retrying ? false : Boolean(state.deepSearch),
        model: state.chatModel || undefined,
        thinking: state.thinking || undefined,
        mode: state.chatMode === "plan" ? "plan" : undefined,
        attachments: attachmentsToSend.length ? attachmentsToSend : undefined,
      }),
      signal: controller.signal,
    });
    if (!response.ok) {
      const data = await response.json().catch(() => ({}));
      failed = data.error || `Request failed (HTTP ${response.status})`;
    } else {
      await consumeStream(response.body, (frame) => {
        if (frame.type === "status" || frame.type === "query" || frame.type === "source") {
          setStreamStatus("searching");
        }
        if (frame.type === "status") {
          deepSteps.push({ type: "status", text: frame.message || "" });
          renderDeepSteps(deepSteps, deepSources);
        } else if (frame.type === "query") {
          deepSteps.push({ type: "query", text: frame.text || "" });
          renderDeepSteps(deepSteps, deepSources);
        } else if (frame.type === "source") {
          deepSources.push({ title: frame.title || "Untitled", url: frame.url || "" });
          renderDeepSteps(deepSteps, deepSources);
        }
        if (frame.delta) {
          if (!answer) setStreamStatus("responding");
          answer += frame.delta;
          appendStreamText(answer);
        }
        if (frame.type === "reasoning" && frame.text) {
          reasoningSummary.push(frame.text);
          renderReasoning(reasoningSummary.join(""));
        }
        if (frame.error) failed = frame.error;
        if (frame.done && frame.meta) {
          if (frame.meta.context_tokens != null) state.lastContextTokens = Number(frame.meta.context_tokens);
          applyStreamMeta({ ...frame.meta, deepsearch: frame.meta.deepsearch || Boolean(state.deepSearch) });
          if (frame.saved === false) {
            failed = "The answer could not be saved to this conversation. Copy it before leaving this thread.";
          }
        }
      });
    }
  } catch (error) {
    if (error && error.name === "AbortError") aborted = true;
    else if (error) failed = error.message || "The request failed.";
  }
  finishStreamRow(answer, failed, deepSources, aborted);
  streamTargetId = null;
  state.abort = null;
  state.busy = false;
  $("sendBtn").disabled = false;
  $("attachContextBtn").disabled = false;
  $("thinking").classList.add("hidden");
  $("streamIndicator").classList.add("hidden");
  setConnection(failed ? "bad" : "ok", failed ? "Last request failed" : "Router connected");
  updateContextMeter();
  await loadConversations();
  // Usage is a hidden view until opened; reload it only when it is visible.
  if (state.view === "usage") await loadUsage();
  syncCurrentTitle();
}

/* Live deep-search checklist inside the streaming row: each emitted status,
   query and source line. Built with the DOM so the text is never injected. */
/* Media attached to a message: images render inline, audio and video use
   native controls. Refs are always server-generated names from /api/attachments. */
function mediaStrip(items) {
  const strip = document.createElement("div");
  strip.className = "media-strip";
  for (const item of items) {
    const url = `/attachments/${encodeURIComponent(item.ref || "")}`;
    if ((item.kind || "") === "image") {
      const img = document.createElement("img");
      img.className = "media-thumb";
      img.src = url;
      img.alt = "Attached image";
      img.loading = "lazy";
      strip.appendChild(img);
    } else if (item.kind === "audio") {
      const audio = document.createElement("audio");
      audio.controls = true;
      audio.src = url;
      strip.appendChild(audio);
    } else if (item.kind === "video") {
      const video = document.createElement("video");
      video.className = "media-thumb";
      video.controls = true;
      video.src = url;
      strip.appendChild(video);
    }
  }
  return strip;
}

/* Composer media picker: files are read as data URLs, uploaded once to
   /api/attachments, and listed as removable chips until the message is sent. */
async function uploadMediaFiles(fileList) {
  for (const file of Array.from(fileList)) {
    if (state.mediaAttachments.length >= 4) {
      toast("A message can carry at most 4 attachments.");
      break;
    }
    const reader = new FileReader();
    const dataUrl = await new Promise((resolve, reject) => {
      reader.onload = () => resolve(reader.result);
      reader.onerror = () => reject(new Error(`Could not read ${file.name}.`));
      reader.readAsDataURL(file);
    }).catch(() => null);
    if (!dataUrl) {
      toast(`Could not read ${file.name}.`);
      continue;
    }
    const mime = String(dataUrl).slice(5).split(";base64")[0] || "";
    const kind = mime.startsWith("image/") ? "image"
      : mime.startsWith("audio/") ? "audio"
      : mime.startsWith("video/") ? "video" : "";
    if (!kind) {
      toast(`${file.name}: only image, audio and video files can be attached.`);
      continue;
    }
    const result = await api("/api/attachments", {
      method: "POST",
      body: JSON.stringify({ kind, data_url: dataUrl }),
    });
    if (!result.ok || !result.data.attachment) {
      toast(result.data.error || `Could not upload ${file.name}.`);
      continue;
    }
    state.mediaAttachments.push(result.data.attachment);
  }
  renderMediaChips();
}

function renderMediaChips() {
  const wrap = $("mediaChips");
  wrap.replaceChildren();
  if (!state.mediaAttachments.length) {
    wrap.classList.add("hidden");
    return;
  }
  wrap.classList.remove("hidden");
  state.mediaAttachments.forEach((item, index) => {
    const chip = document.createElement("div");
    chip.className = "media-chip";
    if ((item.kind || "") === "image") {
      const img = document.createElement("img");
      img.src = `/attachments/${encodeURIComponent(item.ref)}`;
      img.alt = "attachment";
      img.loading = "lazy";
      chip.appendChild(img);
    } else {
      const label = document.createElement("span");
      label.className = "media-tag";
      label.textContent = item.kind;
      chip.appendChild(label);
    }
    const remove = document.createElement("button");
    remove.className = "chip-close";
    remove.title = "Remove attachment";
    remove.setAttribute("aria-label", "Remove attachment");
    remove.innerHTML = icon("close");
    remove.addEventListener("click", () => {
      state.mediaAttachments.splice(index, 1);
      renderMediaChips();
    });
    chip.appendChild(remove);
    wrap.appendChild(chip);
  });
}

function clearMediaAttachments() {
  state.mediaAttachments = [];
  renderMediaChips();
}

function renderDeepSteps(steps, sources) {
  if (!streamRow) return;
  let card = streamRow.querySelector(".deep-steps");
  const body = streamRow.querySelector(".msg-body");
  if (!card) {
    card = document.createElement("div");
    card.className = "deep-steps";
    if (body) streamRow.insertBefore(card, body);
    else streamRow.appendChild(card);
  }
  card.replaceChildren();
  const title = document.createElement("span");
  title.className = "deep-title";
  title.textContent = "Deep search";
  card.appendChild(title);
  const list = document.createElement("ul");
  for (const step of steps) {
    const item = document.createElement("li");
    item.className = step.type === "query" ? "deep-query" : "deep-status";
    item.textContent = step.type === "query" ? `searched: ${step.text}` : step.text;
    list.appendChild(item);
  }
  for (const [index, source] of sources.entries()) {
    const item = document.createElement("li");
    item.className = "deep-source-line";
    const link = document.createElement("a");
    link.href = source.url;
    link.target = "_blank";
    link.rel = "noopener noreferrer";
    link.textContent = `[${index + 1}] ${source.title}`;
    item.appendChild(link);
    list.appendChild(item);
  }
  card.appendChild(list);
  scrollChat();
}

/* Parse an SSE body into frames and run callback for each. Plainly reads
   "data: {...}\n\n" events — the only content type this server emits. */
async function consumeStream(body, onFrame) {
  if (!body) return;
  const reader = body.getReader();
  const decoder = new TextDecoder();
  let buffer = "";
  const emit = () => {
    let index;
    while ((index = buffer.indexOf("\n\n")) !== -1) {
      const event = buffer.slice(0, index);
      buffer = buffer.slice(index + 2);
      const payloadLine = event.split("\n").find((line) => line.startsWith("data:"));
      if (!payloadLine) continue;
      let frame;
      try { frame = JSON.parse(payloadLine.slice(5).trim()); } catch { continue; }
      onFrame(frame);
    }
  };
  for (;;) {
    const { value, done } = await reader.read();
    if (done) break;
    buffer += decoder.decode(value, { stream: true });
    emit();
  }
  buffer += decoder.decode();
  emit();
}

let streamRow = null;
// A stream can deliver thousands of tiny deltas. Re-parsing the whole answer
// into Markdown for each one is quadratic; paint at most once per frame and
// keep only the newest text.
let streamRenderHandle = null;
let streamRenderText = "";

function cancelStreamRender() {
  if (!streamRenderHandle) return;
  if (streamRenderHandle.raf) cancelAnimationFrame(streamRenderHandle.id);
  else clearTimeout(streamRenderHandle.id);
  streamRenderHandle = null;
}
let streamTargetId = null;

function addStreamRow() {
  streamRow = addMessage("assistant", "", { streaming: true });
  const head = streamRow ? streamRow.querySelector(".msg-meta") : null;
  if (head && !head.querySelector(".stream-status")) {
    const chip = document.createElement("span");
    chip.className = "stream-status";
    chip.textContent = "sending";
    head.appendChild(chip);
  }
}

/* Execution status: what the request is doing right now, next to the meta. */
function setStreamStatus(text) {
  const chip = streamRow ? streamRow.querySelector(".stream-status") : null;
  if (chip && text) chip.textContent = text;
}

function clearStreamStatus() {
  const chip = streamRow ? streamRow.querySelector(".stream-status") : null;
  if (chip) chip.remove();
}

/* Concise reasoning summaries the provider chose to publish — the API's own
   summary channel, never raw chain-of-thought. Open while it streams, then
   left collapsed by the user's own toggle so it never hides the reply. */
function renderReasoning(text) {
  if (!streamRow) return;
  let card = streamRow.querySelector(".reasoning-card");
  if (!card) {
    card = document.createElement("details");
    card.className = "reasoning-card";
    card.open = true;
    const summary = document.createElement("summary");
    summary.textContent = "Reasoning summary";
    const body = document.createElement("p");
    body.className = "reasoning-body";
    card.append(summary, body);
    const head = streamRow.querySelector(".msg-meta");
    if (head && head.parentNode === streamRow) streamRow.insertBefore(card, head.nextSibling);
    else streamRow.insertBefore(card, streamRow.firstChild);
  }
  const body = card.querySelector(".reasoning-body");
  if (body) body.textContent = text;
  scrollChat();
}

function appendStreamText(answer) {
  if (!streamRow) return;
  streamRenderText = answer;
  if (streamRenderHandle) return;
  const paint = () => {
    streamRenderHandle = null;
    if (!streamRow) return;
    const body = streamRow.querySelector(".msg-body");
    if (!body) return;
    body.innerHTML = renderMarkdown(streamRenderText) + '<span class="stream-caret" aria-hidden="true"></span>';
    scrollChat();
  };
  if (typeof requestAnimationFrame === "function") {
    streamRenderHandle = { raf: true, id: requestAnimationFrame(paint) };
  } else {
    streamRenderHandle = { raf: false, id: setTimeout(paint, 16) };
  }
}

function applyStreamMeta(meta) {
  if (!streamRow || !meta) return;
  const head = streamRow.querySelector(".msg-meta");
  if (!head) return;
  const parts = [];
  if (meta.deepsearch) parts.push("deep search");
  if (meta.model) parts.push(meta.model);
  if (meta.provider) parts.push(meta.provider);
  if (meta.latency_ms != null) parts.push(`${meta.latency_ms} ms`);
  if (meta.total_tokens != null) parts.push(`${meta.total_tokens} tokens`);
  pushContextMeta(parts, meta);
  head.title = contextMetaTitle(meta);
  const chip = head.querySelector(".stream-status");
  head.textContent = parts.join(" · ");
  if (chip) head.appendChild(chip);
}

function finishStreamRow(answer, failure, deepSources = [], aborted = false) {
  if (!streamRow) return;
  // The final render below is authoritative; a queued frame must not overwrite
  // it with an older partial answer.
  cancelStreamRender();
  clearStreamStatus();
  const row = streamRow;
  streamRow = null;
  const body = row.querySelector(".msg-body");
  const caret = row.querySelector(".stream-caret");
  if (caret) caret.remove();
  if (failure) {
    row.classList.add("error");
    if (body) body.innerHTML = renderMarkdown(answer ? `${answer}\n\n**${failure}**` : failure);
  } else if (!answer.trim()) {
    // Never drop the row silently: an empty reply is a state the user must
    // see, not something to pretend never happened.
    if (body) {
      if (aborted) {
        row.classList.add("stopped");
        body.textContent = "Stopped. The request was cancelled before any reply arrived.";
      } else {
        row.classList.add("error");
        body.textContent = "The model returned an empty response. Try again or pick a different model.";
      }
    }
  } else {
    if (body) body.innerHTML = renderMarkdown(answer);
    if (deepSources.length) {
      const list = document.createElement("div");
      list.className = "deep-sources";
      const label = document.createElement("span");
      label.textContent = "Sources";
      list.appendChild(label);
      const buttons = deepSources.map((source, i) => {
        const link = document.createElement("a");
        link.className = "deep-source";
        link.href = source.url;
        link.target = "_blank";
        link.rel = "noopener noreferrer";
        link.textContent = `[${i + 1}] ${source.title}`;
        link.title = source.url;
        return link;
      });
      list.append(...buttons);
      row.appendChild(list);
    }
    appendMessageActions(row, [{ label: "Copy reply", run: () => copyText(answer, "Reply copied.") }]);
  }
  addRetryToLastAssistant();
  scrollChat();
}

function addRetryButton(row) {
  if (!row || row.querySelector("[data-retry]")) return;
  let tools = row.querySelector(".msg-actions");
  if (!tools) {
    appendMessageActions(row, []);
    tools = row.querySelector(".msg-actions");
  }
  if (!tools) return;
  const button = document.createElement("button");
  button.type = "button";
  button.className = "msg-action";
  button.dataset.retry = "true";
  button.textContent = "Retry";
  button.title = "Regenerate this response without duplicating the message";
  button.addEventListener("click", () => void retryResponse());
  tools.appendChild(button);
}

function addRetryToLastAssistant() {
  const rows = [...$("messages").children].filter((node) => node.classList && node.classList.contains("msg"));
  const last = rows[rows.length - 1];
  if (last && last.classList.contains("msg-assistant")) addRetryButton(last);
}

function dropAssistantRowsAfterLastUser() {
  const rows = [...$("messages").children].filter((node) => node.classList && node.classList.contains("msg"));
  let lastUser = -1;
  rows.forEach((row, index) => { if (row.classList.contains("msg-user")) lastUser = index; });
  rows.slice(lastUser + 1).forEach((row) => {
    if (row.classList.contains("msg-assistant")) row.remove();
  });
}

async function retryResponse() {
  if (state.busy || !state.currentId) return;
  await sendMessage("", { retry: true });
}

function stopStream() {
  if (state.abort) state.abort.abort();
}

/* Re-sync when connectivity or focus changes: the open thread re-fetches from
   the server (replaceChildren, so reloading never duplicates messages).
   Skipped mid-stream — the in-flight request owns the view until it ends. */
async function resyncCurrentThread() {
  if (state.busy || !state.currentId) return;
  await openConversation(state.currentId);
  await loadConversations();
}

window.addEventListener("online", () => { void resyncCurrentThread(); });
document.addEventListener("visibilitychange", () => {
  if (document.visibilityState === "visible") void resyncCurrentThread();
});

function syncCurrentTitle() {
  const match = state.conversations.find((entry) => entry.id === state.currentId);
  if (match) state.currentTitle = match.title;
  renderTabs();
}

/* ---- panel layout helpers ---------------------------------------- */

/* Values are px numbers written straight into custom properties; the grid and
   media queries in styles.css translate them. Min/max clamp both directions
   so panels can never cover the composer or swallow the workspace. */
let PANEL_MIN = null;
let PANEL_MAX = null;
const PANEL_VAR = { left: "--sidebar-w", right: "--right-w", bottom: "--bottom-h" };
const PANEL_DEFAULT_W = { left: 286, right: 300, bottom: 240 };

function writePanelVars() {
  const root = document.documentElement.style;
  for (const [name, size] of Object.entries({ ...PANEL_DEFAULT_W, ...state.panelSize })) {
    root.setProperty(PANEL_VAR[name], `${size}px`);
  }
  PANEL_MIN = PANEL_MIN || { left: 212, right: 240, bottom: 120 };
  PANEL_MAX = PANEL_MAX || { left: 560, right: 640, bottom: 520 };
}

/* Which panels start open. The legacy shell's right panel is the router/usage
   rail, so a first run leaves it closed. The IDE shell docks the conversation in
   that column, so a first run there must open it — inheriting the legacy default
   is what put the chat in a zero-width column. `hasDock` says which shell asked. */
function defaultPanelShow(stored, hasDock) {
  const show = stored && typeof stored === "object" ? stored : {};
  return {
    left: show.left == null ? true : Boolean(show.left),
    right: show.right == null ? Boolean(hasDock) : Boolean(show.right),
    bottom: show.bottom == null ? false : Boolean(show.bottom),
  };
}

function loadUiShow() {
  try {
    const raw = JSON.parse(localStorage.getItem("freeai-ui-show") || "{}");
    return { activity: raw.activity !== false, status: raw.status !== false };
  } catch {
    return { activity: true, status: true };
  }
}

/* First run centers the conversation, because it is the main surface. A profile
   that explicitly closed the assistant keeps it closed; a saved placement is
   always honoured. */
function loadChatCenter(storedPanelShow) {
  try {
    const raw = localStorage.getItem("freeai-chat-center");
    if (raw != null) return raw !== "false";
  } catch { /* private mode */ }
  return !(storedPanelShow && storedPanelShow.right === false);
}

function loadChatMax() {
  try {
    return localStorage.getItem("freeai-chat-max") === "true";
  } catch {
    return false;
  }
}

function saveLayout() {
  if (window.SaarthiWorkspace) window.SaarthiWorkspace.set({ panels: state.panelShow });
  try {
    localStorage.setItem("freeai-panel-show", JSON.stringify(state.panelShow));
    localStorage.setItem("freeai-ui-show", JSON.stringify(state.uiShow));
    localStorage.setItem("freeai-chat-center", String(state.chatCenter));
    localStorage.setItem("freeai-chat-max", String(state.chatMax));
  } catch { /* private mode */ }
}

function syncLayoutControls() {
  const menu = $("layoutMenu");
  if (menu && typeof menu.querySelectorAll === "function") {
    for (const input of menu.querySelectorAll("[data-layout]")) {
      const key = input.dataset ? input.dataset.layout : "";
      if (!key) continue;
      input.checked = key === "center"
        ? state.chatCenter
        : key === "maximize"
          ? state.chatMax
        : key in state.panelShow
          ? state.panelShow[key]
          : Boolean(state.uiShow[key]);
    }
  }
  const button = $("layoutBtn");
  if (button && menu) {
    button.setAttribute("aria-expanded", String(!menu.classList.contains("hidden")));
  }
}

function applyPanels() {
  const dock = $("aiDock");
  // A centered thread has no meaning without the dock; the legacy shell keeps
  // its own centered chat view and never gets this class.
  if (dock && state.chatCenter && !state.panelShow.right) state.panelShow.right = true;
  if (dock && state.chatMax && !state.panelShow.right) state.panelShow.right = true;
  document.body.classList.toggle("no-left", !state.panelShow.left);
  document.body.classList.toggle("no-right", !state.panelShow.right);
  document.body.classList.toggle("no-bottom", !state.panelShow.bottom);
  document.body.classList.toggle("no-activity", !state.uiShow.activity);
  document.body.classList.toggle("no-status", !state.uiShow.status);
  document.body.classList.toggle("chat-center", Boolean(dock) && state.chatCenter);
  document.body.classList.toggle("chat-max", Boolean(dock) && state.chatMax && state.panelShow.right);
  for (const name of ["left", "right", "bottom"]) {
    const button = $(`${name}PanelToggle`);
    if (!button) continue;
    button.setAttribute("aria-pressed", String(state.panelShow[name]));
    button.classList.toggle("active", state.panelShow[name]);
  }
  if (dock) dock.classList.toggle("hidden", !state.panelShow.right);
  if ($("rightPanel")) $("rightPanel").classList.toggle("hidden", !state.panelShow.right);
  if ($("bottomPanel")) $("bottomPanel").classList.toggle("hidden", !state.panelShow.bottom);
  const centerButton = $("aiDockCenter");
  if (centerButton) {
    const centered = Boolean(dock) && state.chatCenter;
    centerButton.setAttribute("aria-pressed", String(centered));
    centerButton.title = centered ? "Dock the thread on the right" : "Center the thread";
    centerButton.setAttribute("aria-label", centerButton.title);
  }
  const maxButton = $("aiDockMax");
  if (maxButton) {
    const maximized = Boolean(dock) && state.chatMax;
    maxButton.setAttribute("aria-pressed", String(maximized));
    maxButton.title = maximized ? "Restore the assistant size" : "Full-screen assistant";
    maxButton.setAttribute("aria-label", maxButton.title);
  }
  syncLayoutControls();
}

function setPanel(name, on) {
  state.panelShow[name] = Boolean(on);
  // Closing the assistant while centered would leave the editor hidden and the
  // conversation gone; closing it returns to the editor instead.
  if (name === "right" && !state.panelShow.right) state.chatCenter = false;
  if (name === "right" && !state.panelShow.right) state.chatMax = false;
  saveLayout();
  applyPanels();
  if (name === "bottom" && state.panelShow.bottom) showTerminalPanel();
  if (name === "right" && state.panelShow.right) refreshRightPanel();
}

function togglePanel(name) {
  setPanel(name, !state.panelShow[name]);
}

function setChatCenter(on) {
  if (on) state.chatMax = false;
  state.chatCenter = Boolean(on);
  if (state.chatCenter) state.panelShow.right = true;
  saveLayout();
  applyPanels();
  if (state.chatCenter && $("prompt")) $("prompt").focus();
}

function setChatMax(on) {
  state.chatMax = Boolean(on);
  if (state.chatMax) state.panelShow.right = true;
  saveLayout();
  applyPanels();
  if (state.chatMax && $("prompt")) $("prompt").focus();
}

function toggleUi(name) {
  state.uiShow[name] = !state.uiShow[name];
  saveLayout();
  applyPanels();
}

function resetLayout() {
  state.panelSize = {};
  state.panelShow = { left: true, right: Boolean($("aiDock")), bottom: false };
  state.uiShow = { activity: true, status: true };
  state.chatCenter = true;
  state.chatMax = false;
  try {
    localStorage.removeItem("freeai-panel-size");
    localStorage.removeItem("freeai-sidebar-w");
  } catch { /* private mode */ }
  writePanelVars();
  saveLayout();
  applyPanels();
}

function startPanelDrag(event) {
  const side = event.currentTarget.dataset.drag;
  const start = side === "right" || side === "left" ? event.clientX : event.clientY;
  // Let the assistant grow well past its old 640 px cap. The fixed ceiling was
  // why a wide monitor could not give the thread more room by dragging.
  const max = side === "right"
    ? Math.max(PANEL_MAX.right, Math.min(1600, Math.round(window.innerWidth * 0.85)))
    : side === "left"
      ? Math.max(PANEL_MAX.left, Math.min(800, Math.round(window.innerWidth * 0.45)))
    : side === "bottom"
      ? Math.max(PANEL_MAX.bottom, Math.min(1200, Math.round(window.innerHeight * 0.8)))
      : PANEL_MAX[side];
  let currentPx = getComputedStyle(document.documentElement).getPropertyValue(PANEL_VAR[side]).trim();
  let value = Math.max(PANEL_MIN[side], Math.min(max, parseFloat(currentPx) || PANEL_DEFAULT_W[side]));
  event.currentTarget.setPointerCapture(event.pointerId);

  const onMove = (moveEvent) => {
    moveEvent.preventDefault();
    const delta = side === "right"
      ? start - moveEvent.clientX
      : side === "left"
        ? moveEvent.clientX - start
        : start - moveEvent.clientY;
    value = Math.max(PANEL_MIN[side], Math.min(max, Math.round(value + delta)));
    state.panelSize[side] = value;
    document.documentElement.style.setProperty(PANEL_VAR[side], `${value}px`);
    if (side === "bottom" && terminalFit) terminalFit();
  };
  const onUp = () => {
    document.documentElement.removeEventListener("pointermove", onMove);
    document.documentElement.removeEventListener("pointerup", onUp);
    document.documentElement.removeEventListener("pointercancel", onUp);
    try { localStorage.setItem("freeai-panel-size", JSON.stringify(state.panelSize)); } catch { /* private mode */ }
    if (side === "bottom" && terminalFit) terminalFit();
  };
  document.documentElement.addEventListener("pointermove", onMove);
  document.documentElement.addEventListener("pointerup", onUp);
  document.documentElement.addEventListener("pointercancel", onUp);
}

/* Right panel content: a glance at the router plus the last requests. Rendered
   from the same /api/usage data the Usage page already loads. */
let rightPanelTimer = null;

async function refreshRightPanel() {
  if (!state.panelShow.right) return;
  const result = await api("/api/usage");
  if (!result.ok) return;
  const summary = result.data.summary || {};
  const rows = Array.isArray(result.data.requests) ? result.data.requests : [];
  const lastOk = rows.find((row) => row.status === "ok");
  $("rightModel").textContent = lastOk?.model || state.model || "—";
  $("rightProvider").textContent = lastOk?.provider || "—";
  $("rightRequests").textContent = String(summary.requests ?? "—");
  $("rightTokens").textContent = formatCount(Number(summary.total_tokens) || 0);
  const latency = Math.round(Number(summary.avg_latency_ms) || 0);
  $("rightLatency").textContent = summary.requests ? `${latency} ms` : "—";
  const box = $("rightRecent");
  box.replaceChildren();
  if (!rows.length) {
    const note = document.createElement("span");
    note.className = "empty-note";
    note.textContent = "No requests yet today.";
    box.appendChild(note);
  } else {
    rows.slice(0, 8).forEach((row) => {
      const line = document.createElement("div");
      line.className = "panel-recent-item";
      const label = document.createElement("span");
      label.textContent = row.status === "ok"
        ? `${row.model || "model"} — ${formatCount(Number(row.total_tokens) || 0)} tok`
        : `failed — ${(row.error || "request failed").slice(0, 46)}`;
      const when = document.createElement("small");
      when.textContent = relativeTime(row.created_at);
      line.append(label, when);
      box.appendChild(line);
    });
  }
  }

function scheduleRightPanelTimer() {
  if (rightPanelTimer) clearInterval(rightPanelTimer);
  rightPanelTimer = setInterval(() => {
    if (state.panelShow.right && !document.hidden) void refreshRightPanel();
  }, 15000);
}

/* ------------------------------------------------------------------ */
/* workspace + explorer                                                */
/* ------------------------------------------------------------------ */

function setSidebarMode(mode) {
  state.sidebarMode = mode;
  if (window.SaarthiWorkspace) window.SaarthiWorkspace.set({ sidebar: mode });
  ["threads", "files", "index", "skills", "memory"].forEach((name) => {
    const button = $(`mode${name.charAt(0).toUpperCase()}${name.slice(1)}`);
    if (!button) return;
    const active = mode === name;
    button.classList.toggle("active", active);
    button.setAttribute("aria-selected", String(active));
  });
  $("threadsPane").classList.toggle("hidden", mode !== "threads");
  $("filesPane").classList.toggle("hidden", mode !== "files");
  if ($("skillsPane")) $("skillsPane").classList.toggle("hidden", mode !== "skills");
  if ($("indexPane")) $("indexPane").classList.toggle("hidden", mode !== "index");
  if ($("memoryPane")) $("memoryPane").classList.toggle("hidden", mode !== "memory");
}

async function loadWorkspace() {
  const result = await api("/api/workspace");
  if (!result.ok) return;
  state.workspace = result.data.workspace || null;
  state.recentFolders = Array.isArray(result.data.recent) ? result.data.recent : [];
  state.home = result.data.home || "~";
  syncWorkspacePath();
  renderWorkspaceHeader();
  if (state.workspace) {
    await loadDir("", { refresh: true });
    startTreeWatch();
    await checkTreeFingerprint();
  } else {
    state.tree = { dirs: new Map(), open: new Set(), selected: null, rootLoaded: false };
    renderTree();
  }
  terminalFollowWorkspace();
  void loadDrafts();
}

function renderWorkspaceHeader() {
  const open = Boolean(state.workspace);
  $("wsName").textContent = open ? state.workspace.name : "No folder open";
  $("wsPath").textContent = open ? state.workspace.path : "Open a folder to browse and edit files.";
  $("wsPath").title = open ? state.workspace.path : "";
  $("wsClose").classList.toggle("hidden", !open);
  $("treeTools").classList.toggle("hidden", !open);
  $("openFolderBtn").textContent = open ? "Change folder…" : "Open folder…";

  const recent = $("wsRecent");
  recent.replaceChildren();
  const folders = state.recentFolders.filter((path) => !open || path !== state.workspace.path);
  if (folders.length) {
    recent.classList.remove("hidden");
    folders.slice(0, 4).forEach((path) => {
      const chip = document.createElement("button");
      chip.type = "button";
      chip.textContent = path;
      chip.title = `Open ${path}`;
      chip.addEventListener("click", () => openWorkspacePath(path));
      recent.appendChild(chip);
    });
  } else {
    recent.classList.add("hidden");
  }
  updateTreeTools();
}

function updateTreeTools() {
  const selected = state.tree.selected;
  if ($("previewBtn")) $("previewBtn").disabled = !selected || selected.dir;
  $("renameBtn").disabled = !selected;
  $("deleteBtn").disabled = !selected;
  $("newFileBtn").disabled = !state.workspace;
  $("newFolderBtn").disabled = !state.workspace;
}

const TREE_WATCH_MS = 4000;
let treeWatchTimer = null;

/** A refresh is only worth it when there was a previous hash and it moved. */
function treeNeedsRefresh(previous, next) {
  return Boolean(previous) && Boolean(next) && previous !== next;
}

/** Re-read the open folders so a change on disk shows up without reopening. */
async function refreshTree() {
  const open = [...state.tree.open];
  await loadDir("", { open: false });
  for (const dir of open) {
    if (!dir) continue;
    try {
      await loadDir(dir, { open: false });
    } catch {
      state.tree.open.delete(dir);
    }
  }
  renderTree();
  updateTreeTools();
}

async function checkTreeFingerprint() {
  if (!state.workspace || document.hidden || state.tree.checking) return;
  state.tree.checking = true;
  try {
    const result = await api("/api/workspace/fingerprint");
    if (!result.ok) return;
    const next = result.data.fingerprint;
    const changed = treeNeedsRefresh(state.tree.fingerprint, next);
    state.tree.fingerprint = next;
    if (changed) await refreshTree();
  } finally {
    state.tree.checking = false;
  }
}

function startTreeWatch() {
  stopTreeWatch();
  treeWatchTimer = setInterval(checkTreeFingerprint, TREE_WATCH_MS);
}

function stopTreeWatch() {
  if (treeWatchTimer) {
    clearInterval(treeWatchTimer);
    treeWatchTimer = null;
  }
}

async function loadDir(path, options = {}) {
  if (!state.workspace) return null;
  const result = await api(`/api/workspace/entries?path=${encodeURIComponent(path)}`);
  if (!result.ok) {
    toast(result.data.error || "Could not read that folder.");
    return null;
  }
  state.tree.dirs.set(path, result.data.entries || []);
  if (path === "") state.tree.rootLoaded = true;
  if (options.open !== false) state.tree.open.add(path);
  if (options.refresh) renderTree();
  return result.data;
}

function renderTree() {
  const box = $("fileTree");
  box.replaceChildren();
  if (!state.workspace) {
    const note = document.createElement("p");
    note.className = "tree-empty";
    note.textContent = "Open a folder to browse its files. Nothing outside that folder is readable or writable.";
    box.appendChild(note);
    return;
  }
  if (!state.tree.rootLoaded) {
    const note = document.createElement("p");
    note.className = "tree-empty";
    note.textContent = "Reading folder…";
    box.appendChild(note);
    return;
  }

  const build = (dirPath, depth) => {
    const entries = state.tree.dirs.get(dirPath) || [];
    const fragment = document.createDocumentFragment();
    if (!entries.length && depth === 0) {
      const note = document.createElement("p");
      note.className = "tree-empty";
      note.textContent = "This folder is empty.";
      fragment.appendChild(note);
      return fragment;
    }
    entries.forEach((entry) => {
      const row = document.createElement("div");
      const isOpen = entry.dir && state.tree.open.has(entry.path);
      row.className = "tree-row" + (entry.dir ? " dir" : "") + (isOpen ? " open" : "") +
        (entry.hidden ? " hidden-file" : "") +
        (state.tree.selected && state.tree.selected.path === entry.path ? " selected" : "");
      row.style.paddingLeft = `${6 + depth * 12}px`;
      row.setAttribute("role", "treeitem");
      row.title = entry.path;
      row.innerHTML = (entry.dir ? icon("chevron", "tree-chevron") : `<span class="tree-chevron"></span>`) +
        icon(entry.dir ? "folder" : "file") + `<span class="tree-name"></span>`;
      row.querySelector(".tree-name").textContent = entry.name;

      row.addEventListener("click", (event) => {
        event.stopPropagation();
        state.tree.selected = entry;
        updateTreeTools();
        if (entry.dir) {
          if (state.tree.open.has(entry.path)) {
            state.tree.open.delete(entry.path);
            renderTree();
          } else {
            loadDir(entry.path).then(() => renderTree());
          }
        } else {
          renderTree();
          openFile(entry.path);
        }
      });
      fragment.appendChild(row);
      if (isOpen) fragment.appendChild(build(entry.path, depth + 1));
    });
    return fragment;
  };

  box.appendChild(build("", 0));
}

function resetTree() {
  state.tree = { dirs: new Map(), open: new Set(), selected: null, rootLoaded: false };
  stopTreeWatch();
  renderTree();
  updateTreeTools();
}

async function applyWorkspacePayload(payload) {
  if (!payload || !payload.workspace) return false;
  state.workspace = payload.workspace;
  state.recentFolders = Array.isArray(payload.recent) ? payload.recent : [];
  syncWorkspacePath();
  resetTree();
  renderWorkspaceHeader();
  await loadDir("", { refresh: true });
  startTreeWatch();
  await checkTreeFingerprint();
  setSidebarMode("files");
  hideModal($("folderModal"));
  toast(`Opened ${state.workspace.name}.`);
  void loadDrafts();
  return true;
}

async function openWorkspacePath(path) {
  // Ask before switching folders: the server opens the folder immediately, so
  // the unsaved-tab decision must happen before the request, not after it.
  if (!closeAllFileTabs()) return false;
  const result = await api("/api/workspace/open", {
    method: "POST",
    body: JSON.stringify({ path }),
  });
  if (!result.ok) {
    const message = result.data.error || "Could not open that folder.";
    if ($("folderModal").classList.contains("hidden")) toast(message);
    else showFolderMessage(message, false);
    return false;
  }
  return applyWorkspacePayload(result.data);
}

async function closeWorkspace() {
  if (!state.workspace) return;
  if (!confirm(`Close "${state.workspace.name}"? Unsaved tabs stay open with their content.`)) return;
  await api("/api/workspace/close", { method: "POST", body: "{}" });
  state.workspace = null;
  resetTree();
  renderWorkspaceHeader();
  void loadDrafts();
  toast("Folder closed.");
}

function showFolderMessage(message, ok = true) {
  const box = $("folderMessage");
  box.textContent = message;
  box.className = "notice " + (ok ? "success" : "error");
}

function openFolderDialog() {
  $("folderInput").value = state.workspace ? state.workspace.absolute_path : state.home;
  $("folderMessage").className = "notice hidden";
  const recent = $("folderRecent");
  recent.replaceChildren();
  state.recentFolders.slice(0, 5).forEach((path) => {
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = path;
    button.addEventListener("click", () => { $("folderInput").value = path; });
    recent.appendChild(button);
  });
  showModal($("folderModal"));
  setTimeout(() => $("folderInput").focus(), 30);
}

function refreshDir(path) {
  return loadDir(path, { refresh: true });
}

async function createItem(dir) {
  const name = await askName({
    title: dir.isDir ? "New folder" : "New file",
    label: "Name",
    placeholder: dir.isDir ? "components" : "main.rs",
    submitLabel: "Create",
  });
  if (!name) return;
  const path = dir.base ? `${dir.base}/${name}` : name;
  const result = await api("/api/workspace/create", {
    method: "POST",
    confirmApproval: true,
    body: JSON.stringify({ path, dir: dir.isDir }),
  });
  if (!result.ok) {
    toast(result.data.error || "Could not create that item.");
    return;
  }
  if (dir.base && !state.tree.open.has(dir.base)) await loadDir(dir.base, { open: true });
  if (dir.isDir) await loadDir(path, { open: true });
  await refreshDir(dir.base);
  toast(`${dir.isDir ? "Folder" : "File"} created.`);
  if (!dir.isDir) openFile(path);
}

async function renameSelected() {
  const selected = state.tree.selected;
  if (!selected) return;
  const name = await askName({
    title: "Rename",
    label: "New name",
    value: selected.name,
    submitLabel: "Rename",
  });
  if (!name || name === selected.name) return;
  const target = `${parentPath(selected.path)}${parentPath(selected.path) ? "/" : ""}${name}`;
  const result = await api("/api/workspace/rename", {
    method: "POST",
    confirmApproval: true,
    body: JSON.stringify({ from: selected.path, to: target }),
  });
  if (!result.ok) {
    toast(result.data.error || "Could not rename that item.");
    return;
  }
  remapOpenPaths(selected.path, target);
  const parent = parentPath(selected.path);
  for (const key of [...state.tree.dirs.keys()]) {
    if (key === selected.path || key.startsWith(`${selected.path}/`)) state.tree.dirs.delete(key);
  }
  state.tree.selected = null;
  if (parent) await loadDir(parent, { open: true });
  await refreshDir("");
  toast("Renamed.");
}

async function deleteSelected() {
  const selected = state.tree.selected;
  if (!selected) return;
  if (!confirm(`Delete "${selected.name}"? This removes it from disk.`)) return;
  const result = await api("/api/workspace/delete", {
    method: "POST",
    confirmApproval: true,
    body: JSON.stringify({ path: selected.path }),
  });
  if (!result.ok) {
    toast(result.data.error || "Could not delete that item.");
    return;
  }
  closeTabsUnder(selected.path);
  // Drafts under a deleted path have nothing left to recover into.
  void api(`/api/workspace/drafts?prefix=${encodeURIComponent(selected.path)}`, { method: "DELETE" })
    .then(() => scheduleDraftsRefresh());
  for (const key of [...state.tree.dirs.keys()]) {
    if (key === selected.path || key.startsWith(`${selected.path}/`)) state.tree.dirs.delete(key);
  }
  state.tree.open.delete(selected.path);
  state.tree.selected = null;
  await refreshDir(parentPath(selected.path));
  toast("Deleted.");
}

function remapOpenPaths(from, to) {
  const remapped = new Map();
  state.files.forEach((file, key) => {
    if (key === from) {
      file.path = to;
      file.name = basename(to);
      if (file.content !== file.original) void moveDraft(key, to).catch(() => {});
      remapped.set(to, file);
      state.openTabs = state.openTabs.map((item) => (item === fileKey(from) ? fileKey(to) : item));
      if (state.activeKey === fileKey(from)) state.activeKey = fileKey(to);
    } else if (key.startsWith(`${from}/`)) {
      const next = to + key.slice(from.length);
      file.path = next;
      file.name = basename(next);
      if (file.content !== file.original) void moveDraft(key, next).catch(() => {});
      remapped.set(next, file);
      state.openTabs = state.openTabs.map((item) => (item === fileKey(key) ? fileKey(next) : item));
      if (state.activeKey === fileKey(key)) state.activeKey = fileKey(next);
    } else {
      remapped.set(key, file);
    }
  });
  state.files = remapped;
  if (state.chatContext && !state.chatContext.scratch && state.chatContext.path === from) {
    state.chatContext.path = to;
    renderContextChip();
  }
  renderTabs();
  renderEditor();
}

function closeTabsUnder(path) {
  const affected = state.openTabs.filter((key) => {
    const file = state.files.get(keyPath(key));
    if (!file) return false;
    return file.path === path || file.path.startsWith(`${path}/`);
  });
  affected.forEach((key) => {
    const file = state.files.get(keyPath(key));
    if (file && file.content !== file.original) {
      if (!confirm(`"${file.name}" has unsaved changes. Discard them?`)) return;
    }
    state.openTabs = state.openTabs.filter((item) => item !== key);
    state.files.delete(keyPath(key));
    if (file) void discardDraft(file.path);
  });
  if (!state.openTabs.includes(state.activeKey) && state.activeKey !== chatTabKey()) {
    activateTab(chatTabKey());
  }
  renderTabs();
}

function closeAllFileTabs(silent = false) {
  const dirty = [...state.files.values()].filter((file) => file.content !== file.original);
  if (!silent && dirty.length && !confirm(`${dirty.length} tab(s) have unsaved changes. Close them anyway?`)) {
    return false;
  }
  // A silent close is a project switch, not a discard decision: keep the drafts
  // under the old project's folder, so returning to it offers the buffers back.
  // Only the explicit close-all, where the folder switch was confirmed, discards.
  if (!silent) {
    [...state.files.values()].forEach((file) => { void discardDraft(file.path); });
  }
  state.files.clear();
  state.openTabs = [chatTabKey()];
  state.activeKey = chatTabKey();
  state.chatContext = null;
  renderContextChip();
  renderTabs();
  setView("chat");
  return true;
}

/* ------------------------------------------------------------------ */
/* editor                                                              */
/* ------------------------------------------------------------------ */

async function openFile(path, options = {}) {
  if (!state.workspace) return;
  const existing = state.files.get(path);
  if (existing) {
    activateTab(fileKey(path));
    return;
  }
  const result = await api(`/api/workspace/file?path=${encodeURIComponent(path)}`);
  if (!result.ok) {
    if (!options.quiet) toast(result.data.error || "Could not open that file.");
    return;
  }
  const file = {
    path: result.data.path || path,
    name: basename(result.data.path || path),
    content: result.data.content,
    original: result.data.content,
    language: result.data.language || "text",
    size: result.data.size || result.data.content.length,
    scratch: false,
  };
  state.files.set(file.path, file);
  state.openTabs.push(fileKey(file.path));
  if (options.activate === false) renderTabs();
  else activateTab(fileKey(file.path));
  await restoreDraft(file);
  scheduleDraftsRefresh();
  if (options.focus !== false && options.activate !== false) $("codeArea").focus();
}

/* Reopen the file tabs the workspace had last time, but only when the same
   folder is open. A path is checked against the live workspace again, so a
   deleted or renamed file is skipped instead of being synthesized. */
async function restoreWorkspaceTabs(snapshot = null) {
  const saved = snapshot || (window.SaarthiWorkspace ? window.SaarthiWorkspace.get() : null);
  if (!saved || !saved.workspacePath || !state.workspace) return false;
  const current = state.workspace.absolute_path || state.workspace.path || "";
  if (saved.workspacePath !== current) return false;
  const tabs = Array.isArray(saved.openTabs) ? saved.openTabs : [];
  for (const key of tabs) {
    if (typeof key !== "string" || !key.startsWith("file:")) continue;
    const path = key.slice(5);
    if (!path || state.files.has(path)) continue;
    await openFile(path, { activate: false, focus: false, quiet: true });
  }
  const active = saved.activeTab && state.openTabs.includes(saved.activeTab) ? saved.activeTab : chatTabKey();
  activateTab(active);
  return true;
}

function openScratchPad() {
  if (!state.files.has(SCRATCH_KEY)) {
    state.files.set(SCRATCH_KEY, {
      path: SCRATCH_KEY,
      name: "Scratch pad",
      content: "",
      original: "",
      language: "text",
      size: 0,
      scratch: true,
    });
    state.openTabs.push(SCRATCH_KEY);
  }
  activateTab(SCRATCH_KEY);
  $("codeArea").focus();
}

let renderedPath = null;

function renderEditor() {
  const file = activeFile();
  if (!file) return;
  closeCompletions();
  $("editorPath").textContent = file.scratch ? "Scratch pad" : file.path;
  $("editorPath").title = file.scratch ? "Scratch pad (not saved to disk)" : file.path;
  $("editorLang").textContent = file.language;
  $("editorSize").textContent = formatBytes(new Blob([file.content]).size);
  if ($("codeArea").value !== file.content) $("codeArea").value = file.content;
  const dirty = file.content !== file.original;
  $("editorDirty").classList.toggle("hidden", !dirty);
  $("editorState").textContent = file.scratch
    ? (dirty ? "Scratch pad (not saved)" : "Scratch pad")
    : (dirty ? "Unsaved changes" : "Saved");
  $("editorState").classList.toggle("dirty", dirty);
  $("saveBtn").disabled = Boolean(file.scratch);
  $("revertBtn").disabled = !dirty;
  updateGutter();
  updateCursor();
  if (renderedPath !== file.path) {
    $("codeArea").scrollTop = 0;
    $("gutter").scrollTop = 0;
    renderedPath = file.path;
  }
}

/* ---- unsaved buffers, kept across a crash --------------------------------
   The editor mirrors a dirty buffer into the app's own database and removes the
   row once the file is saved, reverted or the tab is closed with the changes
   discarded. This path never writes the workspace: a draft is the app's copy of
   text that was never saved, offered back when the file is opened again. */
const DRAFT_DELAY = 1200;
let draftTimer = 0;

/* A draft is worth restoring only when it holds text the file on disk does not;
   one equal to the file is the leftover of a discard that did not finish. */
function draftRestore(draft, content) {
  if (!draft || typeof draft.content !== "string") return "";
  return draft.content === content ? "" : draft.content;
}

function scheduleDraft() {
  clearTimeout(draftTimer);
  const file = activeFile();
  if (!file || file.scratch) return;
  draftTimer = setTimeout(() => { void saveDraft(file); }, DRAFT_DELAY);
}

async function saveDraft(file) {
  if (!file || file.scratch || file.content === file.original) return;
  // The tab can close while the timer is pending; a closed buffer is not a draft.
  if (!state.files.has(file.path)) return;
  await api("/api/workspace/draft", {
    method: "PUT",
    body: JSON.stringify({ path: file.path, content: file.content }),
  });
}

async function restoreDraft(file) {
  if (!file || file.scratch) return;
  const result = await api(`/api/workspace/draft?path=${encodeURIComponent(file.path)}`);
  if (!result.ok) return;
  const text = draftRestore(result.data.draft, file.content);
  if (!text) return;
  file.content = text;
  renderEditor();
  toast(`Recovered unsaved changes to ${file.name}.`);
}

async function discardDraft(path) {
  if (!path || path === SCRATCH_KEY) return;
  await api(`/api/workspace/draft?path=${encodeURIComponent(path)}`, { method: "DELETE" });
  scheduleDraftsRefresh();
}

/* A rename moves the file on disk but not its draft row, and the debounce may
   not run again before a crash. Carry the draft across with the tab. */
async function moveDraft(from, to) {
  if (!from || !to || from === to) return;
  const result = await api(`/api/workspace/draft?path=${encodeURIComponent(from)}`);
  if (!result.ok || !result.data.draft) {
    await discardDraft(from);
    return;
  }
  await api("/api/workspace/draft", {
    method: "PUT",
    body: JSON.stringify({ path: to, content: result.data.draft.content }),
  });
  await discardDraft(from);
}

/* ---- recovered buffers ---------------------------------------------------
   The server keeps a draft for every buffer that was dirty when the window went
   away. The Files pane lists the ones whose file is not already open: opening a
   row restores the text through openFile, Discard all clears the folder's copy. */
let draftsTimer = 0;

/* A draft whose file is open is the buffer itself, not something to recover. */
function unopenedDrafts(drafts, open) {
  const openPaths = open instanceof Set ? open : new Set(open || []);
  return (Array.isArray(drafts) ? drafts : []).filter(
    (draft) => draft && typeof draft.path === "string" && !openPaths.has(draft.path),
  );
}

function draftSize(bytes) {
  if (!Number.isFinite(bytes) || bytes < 0) return "";
  if (bytes < 1024) return `${bytes} B`;
  return `${Math.round(bytes / 1024)} KB`;
}

function scheduleDraftsRefresh() {
  clearTimeout(draftsTimer);
  draftsTimer = setTimeout(() => { void loadDrafts(); }, 250);
}

async function loadDrafts() {
  const box = $("recovered");
  if (!box) return;
  if (!state.workspace) {
    box.classList.add("hidden");
    return;
  }
  const result = await api("/api/workspace/drafts");
  if (!result.ok) {
    box.classList.add("hidden");
    return;
  }
  const drafts = unopenedDrafts(result.data.drafts, new Set(state.files.keys()));
  box.classList.toggle("hidden", drafts.length === 0);
  $("recoveredTitle").textContent =
    drafts.length === 1 ? "1 recovered buffer" : `${drafts.length} recovered buffers`;
  const list = $("recoveredList");
  list.replaceChildren();
  for (const draft of drafts) {
    const row = document.createElement("button");
    row.type = "button";
    row.className = "recovered-row";
    row.title = `Open ${draft.path} and restore its unsaved text`;
    const name = document.createElement("span");
    name.className = "recovered-path";
    name.textContent = draft.path;
    const size = document.createElement("span");
    size.className = "recovered-size";
    size.textContent = draftSize(draft.bytes);
    row.append(name, size);
    row.addEventListener("click", async () => {
      await openFile(draft.path);
      scheduleDraftsRefresh();
    });
    list.append(row);
  }
}

async function discardAllDrafts() {
  const result = await api("/api/workspace/drafts", { method: "DELETE" });
  if (!result.ok) {
    toast(result.data.error || "Could not discard the recovered buffers.");
    return;
  }
  toast(
    result.data.removed
      ? `Discarded ${result.data.removed} recovered buffer(s).`
      : "No recovered buffers to discard.",
  );
  await loadDrafts();
}

function updateGutter() {
  const count = Math.max(1, $("codeArea").value.split("\n").length);
  const lines = [];
  for (let i = 1; i <= count; i += 1) lines.push(i);
  $("gutter").textContent = lines.join("\n");
  $("gutter").scrollTop = $("codeArea").scrollTop;
}

function updateCursor() {
  const area = $("codeArea");
  const upto = area.value.slice(0, area.selectionStart);
  const line = upto.split("\n").length;
  const column = upto.length - upto.lastIndexOf("\n");
  $("editorCursor").textContent = `Ln ${line}, Col ${column}`;
}

function onEditorInput() {
  const file = activeFile();
  if (!file) return;
  file.content = $("codeArea").value;
  const dirty = file.content !== file.original;
  $("editorDirty").classList.toggle("hidden", !dirty);
  $("editorState").textContent = file.scratch
    ? (dirty ? "Scratch pad (not saved)" : "Scratch pad")
    : (dirty ? "Unsaved changes" : "Saved");
  $("editorState").classList.toggle("dirty", dirty);
  $("revertBtn").disabled = !dirty;
  $("editorSize").textContent = formatBytes(new Blob([file.content]).size);
  updateGutter();
  updateCursor();
  syncTabDirty();
}

function syncTabDirty() {
  const dot = document.querySelector(".tab.active .tab-dirty");
  const file = activeFile();
  if (dot && file) dot.classList.toggle("hidden", file.content === file.original);
}

/* Format only returns text. The buffer is marked dirty and the normal save
   path decides whether it may be written. */
/* ---- symbol completion ----------------------------------------------------
   The index already knows every symbol in the folder; the editor asks it for the
   word being typed. The pure pieces are separate so the harness can exercise
   them without a DOM, and nothing here writes a file: accepting a suggestion is
   an ordinary edit that still needs the normal save. */
const COMPLETION_MIN_PREFIX = 2;
let completions = { open: false, items: [], active: 0, start: 0, note: "" };
let completionTimer = 0;
let completionMetrics = null;

/* The identifier immediately before the caret, or "" when there is too little
   of one to complete (a single letter matches most of the index). */
function completionPrefix(text, caret) {
  const start = Math.max(0, Math.min(caret, text.length));
  let index = start;
  while (index > 0 && /[A-Za-z0-9_$]/.test(text[index - 1])) index -= 1;
  const prefix = text.slice(index, start);
  return prefix.length >= COMPLETION_MIN_PREFIX ? prefix : "";
}

/* Replace the word before the caret with `name`; the rest of the buffer and the
   caret position come back as plain values. */
function completionEdit(text, caret, name) {
  const start = Math.max(0, Math.min(caret, text.length));
  const prefix = completionPrefix(text, start);
  const begin = start - prefix.length;
  return {
    value: `${text.slice(0, begin)}${name}${text.slice(start)}`,
    caret: begin + name.length,
  };
}

function closeCompletions() {
  if (!completions.open) return;
  completions = { open: false, items: [], active: 0, start: 0, note: "" };
  const box = $("completions");
  if (!box) return;
  box.classList.add("hidden");
  box.replaceChildren();
}

/* Width of one character in the editor's own font, measured once per font: the
   popup sits at the caret, and a textarea exposes no rectangle for it. */
function completionCharWidth(area) {
  const style = getComputedStyle(area);
  const key = `${style.fontSize}|${style.fontFamily}`;
  if (!completionMetrics || completionMetrics.key !== key) {
    const canvas = completionMetrics?.canvas || document.createElement("canvas");
    const context = canvas.getContext ? canvas.getContext("2d") : null;
    let width = 7;
    if (context) {
      context.font = `${style.fontSize} ${style.fontFamily}`;
      width = context.measureText("M").width || 7;
    }
    completionMetrics = { key, canvas, width };
  }
  return completionMetrics.width;
}

/* Both popups sit at the caret and share one placement: the list a caller hands
   over is positioned, the editor it belongs to is measured. */
function positionPopup(box) {
  const area = $("codeArea");
  const body = area && area.closest ? area.closest(".editor-body") : null;
  if (!box || !area || !body) return;
  const lineHeight = parseFloat(getComputedStyle(area).lineHeight) || 20;
  const before = area.value.slice(0, area.selectionStart);
  const line = before.split("\n").length - 1;
  const column = before.length - before.lastIndexOf("\n") - 1;
  // The workbench wraps the textarea in `.code-wrap` beside the gutter, so the
  // popup starts at the wrap's own left edge rather than the body's.
  const wrap = area.closest ? area.closest(".code-wrap") : null;
  const origin = wrap ? wrap.offsetLeft : 0;
  const top = 14 + (line + 1) * lineHeight - area.scrollTop;
  const left = origin + 14 + column * completionCharWidth(area) - area.scrollLeft;
  const widest = Math.max(6, body.clientWidth - 280);
  box.style.top = `${Math.min(Math.max(6, top), Math.max(6, body.clientHeight - 44))}px`;
  box.style.left = `${Math.min(Math.max(6, left), widest)}px`;
}

function positionCompletions() {
  positionPopup($("completions"));
}

function renderCompletions() {
  const box = $("completions");
  if (!box) return;
  box.replaceChildren();
  if (!completions.open) {
    box.classList.add("hidden");
    return;
  }
  if (!completions.items.length) {
    const note = document.createElement("p");
    note.className = "completion-note";
    note.textContent = completions.note || "Nothing in the index matches.";
    box.appendChild(note);
  } else {
    completions.items.forEach((item, index) => {
      const row = document.createElement("button");
      row.type = "button";
      row.className = `completion-item${index === completions.active ? " active" : ""}`;
      row.setAttribute("role", "option");
      row.setAttribute("aria-selected", index === completions.active ? "true" : "false");
      const name = document.createElement("span");
      name.className = "completion-name";
      name.textContent = item.name;
      const where = document.createElement("span");
      where.className = "completion-where";
      where.textContent = `${item.kind} · ${item.path}:${item.line}`;
      row.append(name, where);
      row.addEventListener("mousedown", (event) => {
        event.preventDefault();
        acceptCompletion(index);
      });
      box.appendChild(row);
    });
    const active = box.querySelector(".completion-item.active");
    if (active && active.scrollIntoView) active.scrollIntoView({ block: "nearest" });
  }
  box.classList.remove("hidden");
  positionCompletions();
}

async function requestCompletions() {
  const file = activeFile();
  const area = $("codeArea");
  if (!file || !area) {
    closeCompletions();
    return;
  }
  if (!capabilitiesAllow(state.capabilities, "editor_complete")) {
    toast("This server cannot complete symbols from the index.");
    return;
  }
  const prefix = completionPrefix(area.value, area.selectionStart);
  if (!prefix) {
    closeCompletions();
    toast("Type at least two characters of a name, then press Ctrl+Space.");
    return;
  }
  const caret = area.selectionStart;
  const params = new URLSearchParams({ prefix });
  if (!file.scratch) params.set("path", file.path);
  const result = await api(`/api/index/complete?${params.toString()}`);
  // The buffer moved while the request was out: a stale list must not land.
  if (area.selectionStart !== caret || completionPrefix(area.value, caret) !== prefix) return;
  if (!result.ok) {
    completions = {
      open: true,
      items: [],
      active: 0,
      start: caret - prefix.length,
      note: result.data.error || "Completion is unavailable.",
    };
    renderCompletions();
    return;
  }
  const items = Array.isArray(result.data.items) ? result.data.items : [];
  completions = {
    open: true,
    items,
    active: 0,
    start: caret - prefix.length,
    note: result.data.note || "",
  };
  if (!items.length && !completions.note) {
    closeCompletions();
    return;
  }
  renderCompletions();
}

function moveCompletion(step) {
  if (!completions.items.length) return;
  completions.active =
    (completions.active + step + completions.items.length) % completions.items.length;
  renderCompletions();
}

function acceptCompletion(index = completions.active) {
  const item = completions.items[index];
  const area = $("codeArea");
  const file = activeFile();
  if (!item || !area || !file) {
    closeCompletions();
    return;
  }
  const edit = completionEdit(area.value, area.selectionStart, item.name);
  area.value = edit.value;
  area.selectionStart = area.selectionEnd = edit.caret;
  closeCompletions();
  // A real input event, so every listener sees the edit — including the
  // workbench's highlight layer, which a plain function call would skip.
  area.dispatchEvent(new Event("input", { bubbles: true }));
  renderTabs();
  updateCursor();
}

/* ---- go to definition ----------------------------------------------------
   The index knows every declaration; F12 asks it for the name under the caret.
   Like completion this only reads: the jump moves the caret, never the buffer. */
let places = { open: false, items: [], active: 0, name: "", label: "" };

/* The identifier at the caret, or the one that ends just before it. */
function wordAt(text, caret) {
  const at = Math.max(0, Math.min(caret, text.length));
  const word = /[A-Za-z0-9_$]/;
  let start = at;
  while (start > 0 && word.test(text[start - 1])) start -= 1;
  let end = at;
  while (end < text.length && word.test(text[end])) end += 1;
  return text.slice(start, end);
}

/* Where the name sits on its declaration line, so the jump lands on the name
   rather than at column one. A signature written across lines falls back to the
   start of the line. */
function definitionCaret(text, line, name) {
  const lines = text.split("\n");
  const index = Math.max(0, Math.min(lines.length - 1, (line || 1) - 1));
  const row = lines[index] || "";
  const word = /[A-Za-z0-9_$]/;
  for (let at = row.indexOf(name); at >= 0; at = row.indexOf(name, at + 1)) {
    const before = at > 0 ? row[at - 1] : "";
    const after = row[at + name.length] || "";
    if (!word.test(before) && !word.test(after)) {
      return { line: index + 1, column: at + 1 };
    }
  }
  return { line: index + 1, column: 1 };
}

function closePlaces() {
  if (!places.open) return;
  places = { open: false, items: [], active: 0, name: "", label: "" };
  const box = $("definitions");
  if (!box) return;
  box.classList.add("hidden");
  box.replaceChildren();
}

/* One listbox body for both choosers: a row per place, a click that picks, and
   the active row scrolled into view. */
function fillChooser(box, items, active, onPick) {
  box.replaceChildren();
  items.forEach((item, index) => {
    const row = document.createElement("button");
    row.type = "button";
    row.className = `completion-item${index === active ? " active" : ""}`;
    row.setAttribute("role", "option");
    row.setAttribute("aria-selected", index === active ? "true" : "false");
    const name = document.createElement("span");
    name.className = "completion-name";
    // A reference carries its own row text (the line it mentions the name on);
    // a declaration is labelled by its kind.
    name.textContent = item.snippet || item.name;
    const where = document.createElement("span");
    where.className = "completion-where";
    where.textContent = item.kind
      ? `${item.kind} · ${item.path}:${item.line}`
      : `${item.path}:${item.line}`;
    row.append(name, where);
    row.addEventListener("mousedown", (event) => {
      event.preventDefault();
      onPick(index);
    });
    box.appendChild(row);
  });
  const current = box.querySelector(".completion-item.active");
  if (current && current.scrollIntoView) current.scrollIntoView({ block: "nearest" });
  box.classList.remove("hidden");
  positionPopup(box);
}

function renderPlaces() {
  const box = $("definitions");
  if (!box) return;
  if (!places.open) {
    box.replaceChildren();
    box.classList.add("hidden");
    return;
  }
  // The same list serves declarations and references; its name follows the ask.
  box.setAttribute("aria-label", places.label || "Definitions");
  fillChooser(box, places.items, places.active, acceptPlace);
}

function placeCaret(line, column) {
  const area = $("codeArea");
  if (!area) return;
  const lines = area.value.split("\n");
  const index = Math.max(0, Math.min(lines.length - 1, (line || 1) - 1));
  let offset = 0;
  for (let i = 0; i < index; i += 1) offset += lines[i].length + 1;
  const within = Math.max(0, Math.min(lines[index].length, (column || 1) - 1));
  area.focus();
  area.setSelectionRange(offset + within, offset + lines[index].length);
  const height = parseFloat(getComputedStyle(area).lineHeight) || 20;
  area.scrollTop = Math.max(0, (index - 4) * height);
  updateCursor();
}

/* The declaration is already known to exist; opening its file and placing the
   caret on the name is the whole jump. */
async function revealLocation(item) {
  closePlaces();
  await openFile(item.path);
  const area = $("codeArea");
  const file = activeFile();
  // The file did not open (openFile has already said why): nothing to place.
  if (!area || !file || file.path !== item.path) return;
  const at = definitionCaret(area.value, item.line, item.name);
  placeCaret(at.line, at.column);
}

function acceptPlace(index = places.active) {
  const item = places.items[index];
  if (!item) {
    closePlaces();
    return;
  }
  void revealLocation(item);
}

function movePlace(step) {
  if (!places.items.length) return;
  places.active =
    (places.active + step + places.items.length) % places.items.length;
  renderPlaces();
}

async function gotoDefinition() {
  const area = $("codeArea");
  const file = activeFile();
  if (!area || !file) {
    toast("Open a file first.");
    return;
  }
  if (!capabilitiesAllow(state.capabilities, "editor_definition")) {
    toast("This server cannot look up places.");
    return;
  }
  const name = wordAt(area.value, area.selectionStart);
  if (!name) {
    toast("Place the caret on a name first.");
    return;
  }
  closePlaces();
  const caret = area.selectionStart;
  const params = new URLSearchParams({ name });
  if (!file.scratch) params.set("path", file.path);
  const result = await api(`/api/index/definition?${params.toString()}`);
  // The buffer or the caret moved while the request was out: a jump from a
  // stale answer would put the caret where the reader did not ask for it.
  if (area.selectionStart !== caret || wordAt(area.value, caret) !== name) return;
  if (!result.ok) {
    toast(result.data.error || "Definition lookup failed.");
    return;
  }
  const items = Array.isArray(result.data.items) ? result.data.items : [];
  if (!items.length) {
    toast(result.data.note || `No definition of ${name} in the index.`);
    return;
  }
  // One declaration is unambiguous; several open a chooser at the caret.
  if (items.length === 1) {
    await revealLocation(items[0]);
    return;
  }
  places = { open: true, items, active: 0, name, label: "Definitions" };
  renderPlaces();
}

/* ---- symbols in the open file --------------------------------------------
   Ctrl+Shift+O: the index's outline of one file, in source order. It is the same
   chooser as definitions, so the keys and the jump behave identically. */
let fileSymbols = { open: false, items: [], active: 0, name: "" };

function closeSymbols() {
  if (!fileSymbols.open) return;
  fileSymbols = { open: false, items: [], active: 0, name: "" };
  const box = $("symbols");
  if (!box) return;
  box.classList.add("hidden");
  box.replaceChildren();
}

function renderSymbols() {
  const box = $("symbols");
  if (!box) return;
  if (!fileSymbols.open) {
    box.replaceChildren();
    box.classList.add("hidden");
    return;
  }
  fillChooser(box, fileSymbols.items, fileSymbols.active, acceptSymbol);
}

function moveSymbol(step) {
  if (!fileSymbols.items.length) return;
  fileSymbols.active =
    (fileSymbols.active + step + fileSymbols.items.length) % fileSymbols.items.length;
  renderSymbols();
}

/* The symbol is in the buffer already, so the jump is a caret move with no file
   to open. */
function revealSymbol(item) {
  closeSymbols();
  const area = $("codeArea");
  if (!area) return;
  const at = definitionCaret(area.value, item.line, item.name);
  placeCaret(at.line, at.column);
}

function acceptSymbol(index = fileSymbols.active) {
  const item = fileSymbols.items[index];
  if (!item) {
    closeSymbols();
    return;
  }
  revealSymbol(item);
}

async function gotoSymbol() {
  const area = $("codeArea");
  const file = activeFile();
  if (!area || !file) {
    toast("Open a file first.");
    return;
  }
  if (!capabilitiesAllow(state.capabilities, "editor_symbols")) {
    toast("This server cannot list a file's symbols.");
    return;
  }
  if (file.scratch) {
    toast("Scratch pads are not indexed.");
    return;
  }
  closePlaces();
  closeSymbols();
  const params = new URLSearchParams({ path: file.path });
  const result = await api(`/api/index/symbols?${params.toString()}`);
  // A different tab is active now: its outline is not this one.
  if (activeFile() !== file) return;
  if (!result.ok) {
    toast(result.data.error || "Could not list this file's symbols.");
    return;
  }
  const items = Array.isArray(result.data.items) ? result.data.items : [];
  if (!items.length) {
    toast(result.data.note || "No symbols in the index for this file.");
    return;
  }
  // One symbol is unambiguous; several open the chooser at the caret.
  if (items.length === 1) {
    revealSymbol(items[0]);
    return;
  }
  fileSymbols = { open: true, items, active: 0, name: file.name };
  renderSymbols();
}

/* ---- find references ------------------------------------------------------
   Shift+F12: every indexed file that mentions the name at the caret. This is a
   text search, so it also finds calls and comments the symbol table never saw,
   and it makes no claim about scope. */
async function findReferences() {
  const area = $("codeArea");
  const file = activeFile();
  if (!area || !file) {
    toast("Open a file first.");
    return;
  }
  if (!capabilitiesAllow(state.capabilities, "editor_references")) {
    toast("This server cannot search the index for references.");
    return;
  }
  const name = wordAt(area.value, area.selectionStart);
  if (!name) {
    toast("Place the caret on a name first.");
    return;
  }
  closeSymbols();
  closePlaces();
  const caret = area.selectionStart;
  const params = new URLSearchParams({ name });
  if (!file.scratch) params.set("path", file.path);
  const result = await api(`/api/index/references?${params.toString()}`);
  // The caret or the buffer moved while the request was out.
  if (area.selectionStart !== caret || wordAt(area.value, caret) !== name) return;
  if (!result.ok) {
    toast(result.data.error || "Reference search failed.");
    return;
  }
  const items = Array.isArray(result.data.items) ? result.data.items : [];
  if (!items.length) {
    toast(result.data.note || `Nothing in the index mentions ${name}.`);
    return;
  }
  if (items.length === 1) {
    await revealLocation(items[0]);
    return;
  }
  places = { open: true, items, active: 0, name, label: "References" };
  renderPlaces();
  if (result.data.note) toast(result.data.note);
}

async function formatActiveFile() {
  const file = activeFile();
  if (!file) { toast("Open a file first."); return; }
  if (file.scratch) { toast("Scratch pads have no formatter."); return; }
  const result = await api("/api/workspace/format", {
    method: "POST",
    body: JSON.stringify({ path: file.path, content: file.content }),
  });
  if (!result.ok) {
    toast(result.data.error || "Could not format this file.");
    return;
  }
  if (!result.data.changed) {
    toast(`${basename(file.path)} is already formatted.`);
    return;
  }
  file.content = result.data.content;
  renderEditor();
  syncTabDirty();
  toast(`Formatted with ${result.data.formatter}. Save to write it.`);
}

async function saveActiveFile() {
  const file = activeFile();
  if (!file || file.scratch) {
    if (file && file.scratch) toast("Scratch pads are not written to disk. Attach one to a chat instead.");
    return;
  }
  const result = await api("/api/workspace/file", {
    method: "PUT",
    confirmApproval: true,
    body: JSON.stringify({ path: file.path, content: file.content }),
  });
  if (!result.ok) {
    toast(result.data.error || "Could not save the file.");
    return;
  }
  file.original = file.content;
  file.size = result.data.size;
  file.language = result.data.language || file.language;
  void discardDraft(file.path);
  renderEditor();
  renderTabs();
  toast(`Saved ${basename(file.path)}.`);
  const parent = parentPath(file.path);
  if (state.tree.dirs.has(parent)) await refreshDir(parent);
}

function revertActiveFile() {
  const file = activeFile();
  if (!file) return;
  if (file.content === file.original) return;
  if (!confirm("Discard unsaved changes and restore the last saved version?")) return;
  file.content = file.original;
  if (file.scratch) file.content = "";
  void discardDraft(file.path);
  renderEditor();
  renderTabs();
  toast("Changes discarded.");
}

function attachActiveToChat() {
  const file = activeFile();
  if (!file) {
    toast("Open a file first.");
    return;
  }
  state.chatContext = {
    path: file.scratch ? "Scratch pad" : file.path,
    language: file.language,
    content: file.content.slice(0, 50000),
    scratch: Boolean(file.scratch),
  };
  renderContextChip();
  activateTab(chatTabKey());
  toast(`${file.scratch ? "Scratch pad" : basename(file.path)} attached as chat context.`);
}

function renderContextChip() {
  const chip = $("contextChip");
  if (!state.chatContext) {
    chip.classList.add("hidden");
    updateContextMeter();
    return;
  }
  chip.classList.remove("hidden");
  const label = state.chatContext.path;
  $("contextLabel").textContent = label.length > 48 ? `…${label.slice(-46)}` : label;
  $("contextLabel").title = label;
  updateContextMeter();
}

/* The skill attached to the next message: an explicit pick wins, otherwise
   the keyword suggestion. Shows as a chip so it can be cleared before send. */
function effectiveSkillId() {
  return state.activeSkillId || state.suggestedSkillId || "";
}

function renderSkillChip() {
  const chip = $("skillChip");
  if (!chip) return;
  const id = effectiveSkillId();
  if (!id) {
    chip.classList.add("hidden");
    return;
  }
  const skill = skillById(id);
  chip.classList.remove("hidden");
  $("skillChipLabel").textContent = state.activeSkillId
    ? `skill: ${skill ? skill.name : id}`
    : `suggested: ${skill ? skill.name : id}`;
}

function closeSkillMenu() {
  const menu = $("skillMenu");
  if (!menu) return;
  menu.classList.add("hidden");
  $("skillPickerBtn").setAttribute("aria-expanded", "false");
}

function renderSkillMenu() {
  const list = $("skillMenuList");
  if (!list) return;
  list.replaceChildren();
  const usable = state.skills.filter(
    (skill) => !skill.error && skill.enabled !== false && skill.compatible !== false
  );

  if (!usable.length) {
    const empty = document.createElement("p");
    empty.className = "skill-menu-empty";
    empty.textContent = state.skills.length
      ? "Every skill here needs a newer Saarthi-Studio build."
      : "No skills yet. Add a SKILL.md folder to this project, your config folder, or ~/.agents/skills.";
    list.appendChild(empty);
    return;
  }

  const head = document.createElement("p");
  head.className = "skill-menu-head";
  head.textContent = "Attach a skill to this message";
  list.appendChild(head);

  const rows = [{ id: "", name: "No skill", description: "" }, ...usable];
  rows.forEach((skill) => {
    const row = document.createElement("button");
    row.type = "button";
    row.className =
      "skill-menu-item" + (effectiveSkillId() === skill.id ? " active" : "");
    row.setAttribute("role", "option");
    row.setAttribute("aria-selected", String(effectiveSkillId() === skill.id));
    const text = document.createElement("span");
    const strong = document.createElement("strong");
    strong.textContent = skill.name || skill.id || "No skill";
    text.appendChild(strong);
    if (skill.description) {
      const small = document.createElement("small");
      small.textContent = skill.description;
      small.title = skill.description;
      text.appendChild(small);
    }
    row.appendChild(text);
    row.addEventListener("click", () => {
      state.activeSkillId = skill.id || null;
      state.suggestedSkillId = null;
      renderSkillChip();
      renderSkillMenu();
      closeSkillMenu();
      $("prompt").focus();
    });
    list.appendChild(row);
  });
}

function toggleSkillMenu() {
  const menu = $("skillMenu");
  if (!menu) return;
  if (menu.classList.contains("hidden")) {
    renderSkillMenu();
    menu.classList.remove("hidden");
    $("skillPickerBtn").setAttribute("aria-expanded", "true");
  } else {
    closeSkillMenu();
  }
}

/* Keyword auto-suggest: one pass over the enabled skills' names and
   descriptions, first match wins. Deliberately dumb — no scoring, no model. */
function suggestSkill(message) {
  if (state.activeSkillId) return;
  const text = message.toLowerCase();
  if (!text.trim()) {
    state.suggestedSkillId = null;
    renderSkillChip();
    return;
  }
  const match = state.skills.find((skill) => {
    if (skill.error || skill.enabled === false || !skill.description) return false;
    const haystack = `${skill.id} ${skill.name} ${skill.description}`.toLowerCase();
    return haystack.split(/[^\w+-]+/).some((word) => word.length >= 5 && text.includes(word));
  });
  const next = match ? match.id : null;
  if (next !== state.suggestedSkillId) {
    state.suggestedSkillId = next;
    renderSkillChip();
  }
}

function attachFromComposer() {
  const file = activeFile();
  if (file) {
    attachActiveToChat();
    return;
  }
  if (state.openTabs.length > 1) {
    toast("Activate a file tab to attach it.");
    return;
  }
  toast("Open a file or scratch pad to attach as context.");
}

/* ------------------------------------------------------------------ */
/* dialogs                                                             */
/* ------------------------------------------------------------------ */

function modalFocusables(element) {
  const nodes = Array.from(element.querySelectorAll(
    'a[href], button:not([disabled]), input:not([disabled]):not([type="hidden"]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])'
  ));
  return nodes.filter((node) => {
    const hidden = node.classList && node.classList.contains("hidden");
    return !node.disabled && !hidden && !(node.closest && node.closest(".hidden"));
  });
}

function trapModalFocus(element, event) {
  if (event.key !== "Tab") return;
  const items = modalFocusables(element);
  if (!items.length) return;
  const first = items[0];
  const last = items[items.length - 1];
  if (event.shiftKey && document.activeElement === first) {
    event.preventDefault();
    last.focus();
  } else if (!event.shiftKey && document.activeElement === last) {
    event.preventDefault();
    first.focus();
  }
}

function showModal(element) {
  // Remember the control that opened the dialog so keyboard users land back
  // where they were, not at the top of the page.
  element._returnFocus = document.activeElement;
  element.classList.remove("hidden");
  if (!element._focusTrap) {
    element._focusTrap = (event) => trapModalFocus(element, event);
    element.addEventListener("keydown", element._focusTrap);
  }
  const focusable = element.querySelector("input, button");
  if (focusable) setTimeout(() => focusable.focus(), 20);
}

function hideModal(element) {
  element.classList.add("hidden");
  const back = element._returnFocus;
  element._returnFocus = null;
  if (back && typeof back.focus === "function") {
    try { back.focus(); } catch { /* the opener went away */ }
  }
}

let nameResolver = null;

function askName(options) {
  const { title, label, value = "", placeholder = "", submitLabel = "OK", hint = "" } = options;
  $("promptTitle").textContent = title;
  $("promptLabel").textContent = label;
  $("promptInput").value = value;
  $("promptInput").placeholder = placeholder;
  $("promptSubmit").textContent = submitLabel;
  const hintBox = $("promptHint");
  hintBox.textContent = hint;
  hintBox.classList.toggle("hidden", !hint);
  $("promptMessage").className = "notice hidden";
  showModal($("promptModal"));
  setTimeout(() => {
    $("promptInput").focus();
    const dot = value.lastIndexOf(".");
    $("promptInput").setSelectionRange(0, dot > 0 ? dot : value.length);
  }, 30);
  return new Promise((resolve) => { nameResolver = resolve; });
}

function settleName(value) {
  const resolver = nameResolver;
  nameResolver = null;
  hideModal($("promptModal"));
  if (resolver) resolver(value);
}

/* ------------------------------------------------------------------ */
/* settings + usage                                                    */
/* ------------------------------------------------------------------ */

/* Backend presets: platforms Studio can point at. Self-hosted gateways first,
   then free/freemium hosted APIs, then paid ones for completeness — each card
   carries an honest free-tier note from that platform's own pricing docs. */
const BACKEND_PRESETS = [
  {
    id: "freellmapi",
    name: "FreeLLMAPI",
    baseUrl: "http://localhost:3001/v1",
    model: "auto",
    note: "Self-hosted FreeLLMAPI router — free to run; it aggregates provider keys you add in its dashboard.",
    keyUrl: "",
  },
  {
    id: "omniroute",
    name: "OmniRoute",
    baseUrl: "http://localhost:20128/v1",
    model: "auto",
    note: "Self-hosted OmniRoute gateway — free to run (npm i -g omniroute or Docker); you bring provider keys.",
    keyUrl: "https://github.com/cheaper-inference/OmniRoute",
  },
  {
    id: "colibri",
    name: "Colibri",
    baseUrl: "http://127.0.0.1:8000/v1",
    model: "glm-5.2-colibri",
    note: "Local Colibri engine — free and offline; `coli serve` exposes an OpenAI-compatible API on port 8000.",
    keyUrl: "https://github.com/JustVugg/colibri",
  },
  {
    id: "groq",
    name: "Groq",
    baseUrl: "https://api.groq.com/openai/v1",
    model: "llama-3.3-70b-versatile",
    note: "Free rate-limited tier — per-model RPM/day caps shown in your Groq console.",
    keyUrl: "https://console.groq.com/keys",
  },
  {
    id: "gemini",
    name: "Google Gemini",
    baseUrl: "https://generativelanguage.googleapis.com/v1beta/openai/",
    model: "gemini-2.5-flash",
    note: "Free tier on selected models (rate-capped; content may be used to improve Google products).",
    keyUrl: "https://aistudio.google.com/apikey",
  },
  {
    id: "openrouter",
    name: "OpenRouter",
    baseUrl: "https://openrouter.ai/api/v1",
    model: "auto",
    note: "50 free-model requests/day (1,000/day after $10 of credit).",
    keyUrl: "https://openrouter.ai/settings/keys",
    dashboardUrl: "https://openrouter.ai/settings/keys",
  },
  {
    id: "mistral",
    name: "Mistral",
    baseUrl: "https://api.mistral.ai/v1",
    model: "mistral-small-latest",
    note: "Studio free mode with API access, no card required; usage limits apply.",
    keyUrl: "https://console.mistral.ai/api-keys",
  },
  {
    id: "cloudflare",
    name: "Cloudflare Workers AI",
    baseUrl: "https://api.cloudflare.com/client/v4/accounts/{account_id}/ai/v1",
    model: "",
    note: "10,000 Neurons/day free — replace {account_id} in the URL with your Cloudflare account id.",
    keyUrl: "https://dash.cloudflare.com/profile/api-tokens",
  },
  {
    id: "huggingface",
    name: "Hugging Face",
    baseUrl: "https://router.huggingface.co/v1",
    model: "",
    note: "Works with an HF token — free accounts get no included inference credits (PRO gets $2/mo).",
    keyUrl: "https://huggingface.co/settings/tokens",
  },
  {
    id: "cerebras",
    name: "Cerebras",
    baseUrl: "https://api.cerebras.ai/v1",
    model: "llama-3.3-70b",
    note: "$5 trial credits after adding a payment method — they expire after 30 days.",
    keyUrl: "https://cloud.cerebras.ai/",
  },
  {
    id: "novita",
    name: "Novita AI",
    baseUrl: "https://api.novita.ai/openai/v1",
    model: "",
    note: "The $100 promo is sandbox-only — check your actual credit balance in the dashboard.",
    keyUrl: "https://novita.ai/",
  },
  {
    id: "together",
    name: "Together AI",
    baseUrl: "https://api.together.ai/v1",
    model: "",
    note: "No free tier (initial credit purchase starts at $15) — listed for completeness.",
    keyUrl: "https://api.together.ai/settings/api-keys",
  },
  {
    id: "deepinfra",
    name: "DeepInfra",
    baseUrl: "https://api.deepinfra.com/v1/openai",
    model: "",
    note: "OpenAI-compatible and cheap, but no verified free tier.",
    keyUrl: "https://deepinfra.com/",
  },
  {
    id: "custom",
    name: "Custom URL",
    baseUrl: "",
    model: "",
    note: "Type any OpenAI-compatible base URL below (HTTPS required off-machine).",
    keyUrl: "",
  },
];

/* Providers an installed extension contributes (`providers` in its manifest).
   Declarative only: the app still makes the request with the person's key. */
let EXTENSION_PRESETS = [];

function backendPresetList() {
  return BACKEND_PRESETS.concat(EXTENSION_PRESETS);
}

async function loadExtensionPresets() {
  try {
    const response = await fetch("/api/extensions/providers");
    const data = await response.json();
    EXTENSION_PRESETS = Array.isArray(data.presets)
      ? data.presets.map((preset) => ({
          id: `ext:${preset.extension}:${preset.id}`,
          name: preset.name,
          baseUrl: preset.baseUrl || "",
          model: preset.model || "",
          note:
            preset.note ||
            `Provided by the ${preset.extensionName || preset.extension} extension. Studio makes the request with your key.`,
          keyUrl: preset.keyUrl || "",
          extension: preset.extension,
        }))
      : [];
  } catch {
    // An unreachable listing leaves the built-in presets alone.
    EXTENSION_PRESETS = [];
  }
  renderBackendPresets();
}

function renderBackendPresets() {
  const host = $("backendPresets");
  if (!host) return;
  host.replaceChildren();
  const add = (preset) => {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "preset-chip";
    button.textContent = preset.name;
    button.dataset.preset = preset.id;
    if (preset.extension) button.title = `Provided by the ${preset.extension} extension`;
    button.setAttribute("role", "option");
    button.addEventListener("click", () => applyBackendPreset(preset.id));
    host.appendChild(button);
  };
  BACKEND_PRESETS.forEach(add);
  // Extension presets sit after the built-ins and only when a folder declared one.
  if (EXTENSION_PRESETS.length) {
    const label = document.createElement("span");
    label.className = "preset-chip preset-chip-label";
    label.textContent = "From extensions";
    host.appendChild(label);
    EXTENSION_PRESETS.forEach(add);
  }
  markActivePreset();
}

function presetForBaseUrl(url) {
  return (
    backendPresetList().find((preset) => preset.baseUrl && preset.baseUrl === url) || null
  );
}

function markActivePreset() {
  const host = $("backendPresets");
  if (!host) return;
  const active = presetForBaseUrl($("baseUrl").value.trim());
  host.querySelectorAll(".preset-chip").forEach((chip) => {
    const on = Boolean(active) && chip.dataset.preset === active.id;
    chip.classList.toggle("active", on);
    chip.setAttribute("aria-selected", String(on));
  });
  const note = $("presetNote");
  const link = $("presetKeyLink");
  if (active) {
    note.textContent = active.note;
    if (active.keyUrl) {
      link.href = active.keyUrl;
      link.classList.remove("hidden");
    } else {
      link.classList.add("hidden");
    }
  } else {
    note.textContent =
      "Custom URL — type any OpenAI-compatible base URL (HTTPS required off-machine).";
    link.classList.add("hidden");
  }
}

function applyBackendPreset(id) {
  const preset = backendPresetList().find((entry) => entry.id === id);
  if (!preset) return;
  $("baseUrl").value = preset.baseUrl;
  if (preset.model) {
    $("model").value = preset.model;
    $("model").placeholder = preset.model;
  } else if (id !== "custom") {
    $("model").value = "auto";
  }
  markActivePreset();
  if (preset.baseUrl) $("apiKey").focus();
  else $("baseUrl").focus();
  if (id === "omniroute") offerOmnirouteStart();
}

/* ---- providers: named endpoints, each with its own key and models ---- */

let PROVIDER_ROWS = [];
/* The row being edited, or "" while the form creates a new one. */
let PROVIDER_EDIT = "";

function providerButton(label, className, onClick, title) {
  const button = document.createElement("button");
  button.type = "button";
  button.className = className;
  button.textContent = label;
  if (title) button.title = title;
  button.addEventListener("click", onClick);
  return button;
}

function renderProviders() {
  const host = $("providerList");
  if (!host) return;
  host.replaceChildren();
  PROVIDER_ROWS.forEach((row) => {
    if (row.id === "freellmapi-external") return;
    const item = document.createElement("div");
    item.className = "provider-row" + (row.active ? " is-active" : "");
    item.setAttribute("role", "listitem");
    const main = document.createElement("div");
    main.className = "provider-main";
    const name = document.createElement("strong");
    name.textContent = row.name || row.id;
    main.appendChild(name);
    const facts = [row.base_url || "no endpoint", row.model || "no default model"];
    facts.push(row.legacy ? "built-in" : `${row.model_count || 0} cached model(s)`);
    facts.push(row.has_key ? "key saved" : "no key");
    const detail = document.createElement("small");
    detail.textContent = facts.join(" \u00b7 ");
    main.appendChild(detail);
    item.appendChild(main);
    const actions = document.createElement("div");
    actions.className = "provider-actions";
    if (row.active) {
      const badge = document.createElement("span");
      badge.className = "preset-chip active";
      badge.textContent = "Active";
      actions.appendChild(badge);
    } else {
      actions.appendChild(
        providerButton("Use", "btn btn-quiet btn-small", () => activateProvider(row.id)),
      );
    }
    actions.appendChild(
      providerButton("Test", "btn btn-quiet btn-small", () => testProvider(row.id)),
    );
    if (!row.legacy) {
      actions.appendChild(
        providerButton("Edit", "btn btn-quiet btn-small", () => editProvider(row.id)),
      );
      actions.appendChild(
        providerButton(
          "Delete",
          "btn btn-quiet btn-small danger",
          () => deleteProvider(row.id),
          "Remove this provider and its saved key",
        ),
      );
    }
    item.appendChild(actions);
    host.appendChild(item);
  });
}

async function loadProviders() {
  const result = await api("/api/providers");
  if (!result.ok) return;
  PROVIDER_ROWS = Array.isArray(result.data.providers) ? result.data.providers : [];
  renderProviders();
}

function resetProviderForm() {
  PROVIDER_EDIT = "";
  if ($("providerName")) $("providerName").value = "";
  if ($("providerBaseUrl")) $("providerBaseUrl").value = "";
  if ($("providerKey")) $("providerKey").value = "";
  if ($("providerModel")) $("providerModel").value = "";
  if ($("providerSave")) $("providerSave").textContent = "Add provider";
  if ($("providerCancel")) $("providerCancel").classList.add("hidden");
}

function editProvider(id) {
  const row = PROVIDER_ROWS.find((entry) => entry.id === id);
  if (!row) return;
  PROVIDER_EDIT = id;
  $("providerName").value = row.name || "";
  $("providerBaseUrl").value = row.base_url || "";
  $("providerKey").value = "";
  $("providerKey").placeholder = row.has_key
    ? "Saved key (leave blank to keep it)"
    : "Key for this provider";
  $("providerModel").value = row.model || "";
  $("providerSave").textContent = "Save provider";
  $("providerCancel").classList.remove("hidden");
  $("providerName").focus();
}

async function saveProvider() {
  const body = {
    name: $("providerName").value.trim(),
    base_url: $("providerBaseUrl").value.trim(),
    api_key: $("providerKey").value.trim(),
    model: $("providerModel").value.trim(),
  };
  const path = PROVIDER_EDIT ? `/api/providers/${encodeURIComponent(PROVIDER_EDIT)}` : "/api/providers";
  const result = await api(path, {
    method: "POST",
    body: JSON.stringify(body),
    confirmApproval: true,
  });
  if (!result.ok) {
    toast(result.data.error || "Could not save the provider.");
    return;
  }
  toast(PROVIDER_EDIT ? "Provider saved." : "Provider added.");
  resetProviderForm();
  await loadProviders();
}

async function activateProvider(id) {
  const result = await api(`/api/providers/${encodeURIComponent(id)}/activate`, {
    method: "POST",
    body: "{}",
    confirmApproval: true,
  });
  if (!result.ok) {
    toast(result.data.error || "Could not switch provider.");
    return;
  }
  toast("Provider switched. Chat, runs and the model list now use it.");
  // Model ids belong to the provider that published them. Keeping the previous
  // provider's manual pick would send that id to the new endpoint.
  state.chatModel = null;
  try { localStorage.setItem("freeai-chat-model", ""); } catch { /* private mode */ }
  await loadSettings();
}

async function testProvider(id) {
  const result = await api(`/api/providers/${encodeURIComponent(id)}/test`, {
    method: "POST",
    body: "{}",
    confirmApproval: true,
  });
  if (!result.ok) {
    toast(result.data.error || "The provider did not answer.");
    return;
  }
  toast(result.data.message || "Provider reachable.");
  await loadProviders();
  if (PROVIDER_ROWS.some((row) => row.id === id && row.active)) await loadModels();
}

async function deleteProvider(id) {
  const row = PROVIDER_ROWS.find((entry) => entry.id === id);
  if (!confirm(`Remove ${row ? row.name : "this provider"} and its saved key?`)) return;
  const result = await api(`/api/providers/${encodeURIComponent(id)}/delete`, {
    method: "POST",
    body: "{}",
    confirmApproval: true,
  });
  if (!result.ok) {
    toast(result.data.error || "Could not remove the provider.");
    return;
  }
  if (PROVIDER_EDIT === id) resetProviderForm();
  toast("Provider removed. The built-in Router stays available.");
  // Removing the active provider changes the endpoint and its default model.
  state.chatModel = null;
  try { localStorage.setItem("freeai-chat-model", ""); } catch { /* private mode */ }
  await loadSettings();
}

function wireProviders() {
  if ($("providerSave")) $("providerSave").addEventListener("click", saveProvider);
  if ($("providerCancel")) $("providerCancel").addEventListener("click", resetProviderForm);
}

/* ---- external FreeLLMAPI provider (separate from the internal router) ---- */

const EXTERNAL_FREE_STATUS_LABELS = {
  connected: "Connected",
  connecting: "Connecting…",
  disconnected: "Disconnected",
  auth_failed: "Authentication failed",
  service_unavailable: "Service unavailable",
  model_unavailable: "Model unavailable",
};

let EXTERNAL_FREE_DATA = null;

function externalFreeStatusLabel(state) {
  return EXTERNAL_FREE_STATUS_LABELS[String(state || "disconnected")] || "Disconnected";
}

function externalFreeNotice(text, isError) {
  const box = $("externalFreeMessage");
  if (!box) return;
  box.textContent = text || "";
  box.classList.toggle("hidden", !text);
  box.classList.toggle("danger", Boolean(isError));
}

function renderExternalFreeLlmApi(data) {
  if (!$("externalFreeStatus")) return;
  const info = data || {};
  EXTERNAL_FREE_DATA = info;
  const label = externalFreeStatusLabel(info.state);
  const status = $("externalFreeStatus");
  status.textContent = info.message ? `${label}. ${info.message}` : label;
  status.className = "notice" + (info.state === "connected" ? " ok" : info.state === "connecting" ? "" : " bad");
  if ($("externalFreeName")) $("externalFreeName").value = info.name || "FreeLLMAPI (external)";
  if ($("externalFreeEndpoint")) {
    $("externalFreeEndpoint").value =
      info.host && info.port ? `${info.host}:${info.port}` : info.base_url || "Not configured";
  }
  if ($("externalFreeBaseUrl") && document.activeElement !== $("externalFreeBaseUrl")) {
    $("externalFreeBaseUrl").value = info.base_url || "";
  }
  if ($("externalFreeBaseUrl") && !info.base_url && info.fallback_url) {
    $("externalFreeBaseUrl").placeholder = `Auto (${info.fallback_url})`;
  }
  if ($("externalFreeModel") && document.activeElement !== $("externalFreeModel")) {
    $("externalFreeModel").value = info.model || "auto";
  }
  const keyInput = $("externalFreeKey");
  if (keyInput) {
    keyInput.value = "";
    keyInput.placeholder = info.has_key
      ? "Saved key (leave blank to keep it)"
      : "Paste the external FreeLLMAPI unified API key";
  }
  if ($("externalFreeKeyStatus")) {
    $("externalFreeKeyStatus").textContent = info.has_key
      ? "API key configured in the OS credential store (never shown)."
      : "No API key saved.";
  }
  if ($("externalFreeActive")) {
    $("externalFreeActive").textContent = info.active
      ? "Selected provider: external FreeLLMAPI. The internal router stays configured independently."
      : info.provider_selection === "internal-router"
        ? "Selected provider: internal router. External FreeLLMAPI is not active."
        : "Selected provider: another named provider. External FreeLLMAPI is not active.";
  }
  if ($("externalFreeEnable")) {
    $("externalFreeEnable").textContent = info.enabled
      ? "Disable external provider"
      : "Enable external provider";
  }
  if ($("externalFreeActivate")) {
    $("externalFreeActivate").disabled = !(info.enabled && info.configured !== false && info.base_url);
  }
  if ($("externalFreeUseInternal")) {
    $("externalFreeUseInternal").disabled = info.provider_selection === "internal-router";
  }
  const list = $("externalFreeModelList");
  if (list) {
    list.replaceChildren();
    const models = Array.isArray(info.models) ? info.models.slice() : [];
    if (!models.includes("auto")) models.unshift("auto");
    models.forEach((model) => {
      const option = document.createElement("option");
      option.value = model;
      list.appendChild(option);
    });
  }
  if (!info.multiple && $("externalFreeCandidatesWrap")) {
    $("externalFreeCandidatesWrap").classList.add("hidden");
  }
}

function renderExternalFreeCandidates(candidates) {
  const wrap = $("externalFreeCandidatesWrap");
  const select = $("externalFreeCandidates");
  if (!wrap || !select) return;
  select.replaceChildren();
  (candidates || []).forEach((row) => {
    if (!row || !row.url) return;
    const option = document.createElement("option");
    option.value = row.url;
    option.textContent = `${row.url} · ${row.source || "service"} · ${row.status_label || externalFreeStatusLabel(row.state)}`;
    select.appendChild(option);
  });
  wrap.classList.remove("hidden");
}

async function loadExternalFreeLlmApi() {
  if (!$("externalFreeStatus")) return;
  const result = await api("/api/freellmapi/external");
  if (!result.ok) {
    if ($("externalFreeStatus")) {
      $("externalFreeStatus").textContent = result.data.error || "Could not read external FreeLLMAPI status.";
    }
    return;
  }
  renderExternalFreeLlmApi(result.data);
}

async function detectExternalFreeLlmApi() {
  const baseUrl = $("externalFreeBaseUrl") ? $("externalFreeBaseUrl").value.trim() : "";
  const model = $("externalFreeModel") ? $("externalFreeModel").value.trim() || "auto" : "auto";
  externalFreeNotice("Detecting FreeLLMAPI services with GET /models only…", false);
  const result = await api("/api/freellmapi/external/detect", {
    method: "POST",
    body: JSON.stringify({ base_url: baseUrl, model }),
  });
  if (!result.ok) {
    externalFreeNotice(result.data.error || "Could not detect FreeLLMAPI.", true);
    return null;
  }
  const data = result.data;
  if (data.multiple) {
    renderExternalFreeCandidates(data.candidates || []);
    if ($("externalFreeBaseUrl")) $("externalFreeBaseUrl").value = "";
    renderExternalFreeLlmApi({
      ...(EXTERNAL_FREE_DATA || {}),
      ...data,
      base_url: "",
      host: "",
      port: 0,
    });
    externalFreeNotice(data.message || "More than one FreeLLMAPI service responded. Choose one.", true);
    return data;
  }
  if (data.selected_url && $("externalFreeBaseUrl")) {
    $("externalFreeBaseUrl").value = data.selected_url;
  } else if ($("externalFreeBaseUrl") && !$("externalFreeBaseUrl").value.trim() && data.fallback_url) {
    $("externalFreeBaseUrl").placeholder = `Auto (${data.fallback_url})`;
  }
  const chosenUrl = data.selected_url || "";
  renderExternalFreeLlmApi({
    ...(EXTERNAL_FREE_DATA || {}),
    ...data,
    configured: Boolean(data.selected_url) || Boolean(EXTERNAL_FREE_DATA && EXTERNAL_FREE_DATA.configured),
    base_url: chosenUrl || "",
    host: chosenUrl ? "" : (EXTERNAL_FREE_DATA && EXTERNAL_FREE_DATA.host) || "",
    port: chosenUrl ? 0 : (EXTERNAL_FREE_DATA && EXTERNAL_FREE_DATA.port) || 0,
  });
  if (chosenUrl) {
    const parsed = chosenUrl.replace(/^https?:\/\//, "").split("/")[0];
    if ($("externalFreeEndpoint")) $("externalFreeEndpoint").value = parsed;
  }
  if (data.state === "connected") {
    externalFreeNotice("FreeLLMAPI service detected. Click Save external settings to persist it.", false);
    toast("FreeLLMAPI service detected.");
  } else {
    externalFreeNotice(data.message || "No FreeLLMAPI service responded.", true);
  }
  return data;
}

async function useExternalFreeCandidate() {
  const select = $("externalFreeCandidates");
  const url = select ? String(select.value || "").trim() : "";
  if (!url) {
    toast("Pick a detected service first.");
    return;
  }
  if ($("externalFreeBaseUrl")) $("externalFreeBaseUrl").value = url;
  if ($("externalFreeCandidatesWrap")) $("externalFreeCandidatesWrap").classList.add("hidden");
  const saved = await saveExternalFreeLlmApi({ quiet: true });
  if (saved) {
    await loadExternalFreeLlmApi();
  }
}

async function saveExternalFreeLlmApi(options = {}) {
  const body = {
    base_url: $("externalFreeBaseUrl") ? $("externalFreeBaseUrl").value.trim() : "",
    model: $("externalFreeModel") ? $("externalFreeModel").value.trim() || "auto" : "auto",
    api_key: $("externalFreeKey") ? $("externalFreeKey").value.trim() : "",
  };
  if (options.forget_key) {
    body.forget_key = true;
    body.api_key = "";
  }
  const result = await api("/api/freellmapi/external/save", {
    method: "POST",
    body: JSON.stringify(body),
    confirmApproval: true,
  });
  if (!result.ok) {
    externalFreeNotice(result.data.error || "Could not save external FreeLLMAPI settings.", true);
    toast(result.data.error || "Could not save external FreeLLMAPI settings.");
    return null;
  }
  if ($("externalFreeKey")) $("externalFreeKey").value = "";
  if (!options.quiet) toast("External FreeLLMAPI settings saved.");
  if (!options.skipRefresh) {
    renderExternalFreeLlmApi(result.data);
    await loadProviders();
    if (result.data.active) await loadModels();
  }
  return result.data;
}

async function removeExternalFreeLlmKey() {
  if (!confirm("Remove the saved external FreeLLMAPI API key? The base URL and internal router stay unchanged.")) return;
  const saved = await saveExternalFreeLlmApi({ forget_key: true, quiet: true });
  if (saved) {
    toast("Saved external FreeLLMAPI key removed.");
    await loadExternalFreeLlmApi();
  }
}

async function externalFreeModelsAction() {
  const result = await api("/api/freellmapi/external/models", {
    method: "POST",
    body: "{}",
    confirmApproval: true,
  });
  if (!result.ok) {
    externalFreeNotice(result.data.error || "Could not refresh FreeLLMAPI models.", true);
    toast(result.data.error || "Could not refresh FreeLLMAPI models.");
    return;
  }
  renderExternalFreeLlmApi(result.data);
  const label = externalFreeStatusLabel(result.data.state);
  externalFreeNotice(`${label}. ${result.data.message || ""}`.trim(), result.data.state !== "connected");
  toast(`${label}: ${result.data.message || "model refresh finished"}`);
  if (result.data.active) await loadModels();
}

async function testExternalFreeLlmApi() {
  externalFreeNotice("Testing external FreeLLMAPI… The final step sends one minimal inference request (max_tokens=1).", false);
  const saved = await saveExternalFreeLlmApi({ quiet: true, skipRefresh: true });
  if (!saved) return;
  const result = await api("/api/freellmapi/external/test", {
    method: "POST",
    body: "{}",
    confirmApproval: true,
  });
  if (!result.ok) {
    externalFreeNotice(result.data.error || "External FreeLLMAPI test failed.", true);
    toast(result.data.error || "External FreeLLMAPI test failed.");
    return;
  }
  renderExternalFreeLlmApi(result.data);
  const label = externalFreeStatusLabel(result.data.state);
  externalFreeNotice(`${label}. ${result.data.message || ""}`.trim(), result.data.state !== "connected");
  toast(`${label}: ${result.data.message || "connection test finished"}`);
  if (result.data.active) {
    state.chatModel = null;
    try { localStorage.setItem("freeai-chat-model", ""); } catch { /* private mode */ }
    await loadSettings();
  }
}

async function toggleExternalFreeEnabled() {
  const info = EXTERNAL_FREE_DATA || {};
  const enabled = !info.enabled;
  const result = await api("/api/freellmapi/external/enable", {
    method: "POST",
    body: JSON.stringify({ enabled }),
    confirmApproval: true,
  });
  if (!result.ok) {
    externalFreeNotice(result.data.error || "Could not change external FreeLLMAPI state.", true);
    toast(result.data.error || "Could not change external FreeLLMAPI state.");
    return;
  }
  renderExternalFreeLlmApi(result.data);
  externalFreeNotice(result.data.message || "", false);
  toast(result.data.message || (enabled ? "External FreeLLMAPI enabled." : "External FreeLLMAPI disabled."));
  await loadProviders();
  if (!enabled && info.active) await loadSettings();
}

async function selectExternalFreeProvider(active) {
  const result = await api("/api/freellmapi/external/select", {
    method: "POST",
    body: JSON.stringify({ active: Boolean(active) }),
    confirmApproval: true,
  });
  if (!result.ok) {
    externalFreeNotice(result.data.error || "Could not switch provider.", true);
    toast(result.data.error || "Could not switch provider.");
    return;
  }
  toast(result.data.message || (active ? "External FreeLLMAPI selected." : "Internal router selected."));
  state.chatModel = null;
  try { localStorage.setItem("freeai-chat-model", ""); } catch { /* private mode */ }
  await loadSettings();
  await loadExternalFreeLlmApi();
  await loadProviders();
}

function wireExternalFreeLlmApi() {
  const bind = (id, handler) => {
    const element = $(id);
    if (element) element.addEventListener("click", handler);
  };
  bind("externalFreeSave", () => void saveExternalFreeLlmApi());
  bind("externalFreeDetect", () => void detectExternalFreeLlmApi());
  bind("externalFreeRefresh", () => void externalFreeModelsAction());
  bind("externalFreeTest", () => void testExternalFreeLlmApi());
  bind("externalFreeEnable", () => void toggleExternalFreeEnabled());
  bind("externalFreeActivate", () => void selectExternalFreeProvider(true));
  bind("externalFreeUseInternal", () => void selectExternalFreeProvider(false));
  bind("externalFreeForgetKey", () => void removeExternalFreeLlmKey());
  bind("externalFreeUseCandidate", () => void useExternalFreeCandidate());
  if ($("externalFreeBaseUrl")) {
    $("externalFreeBaseUrl").addEventListener("keydown", (event) => {
      if (event.key === "Enter") {
        event.preventDefault();
        void saveExternalFreeLlmApi();
      }
    });
  }
}


/* Picking OmniRoute changes the router URL to localhost:20128, so if its
   gateway is not up, chats would all fail. Offer the one-click start. */
async function offerOmnirouteStart() {
  const status = await api("/api/omniroute");
  if (!status.ok || status.data.running) return;
  if (!confirm("OmniRoute is not running on port 20128. Start its gateway now? (Install once with `npm i -g omniroute`.)")) return;
  const started = await api("/api/omniroute/start", { method: "POST", body: "{}" });
  toast(started.ok ? started.data.message || "OmniRoute start requested." : started.data.error || "Could not start OmniRoute — see the Integrations view.");
}

/* ------------------------------------------------------------------ */
/* model + mode pickers (composer)                                      */
/* ------------------------------------------------------------------ */

const PROVIDER_NAMES = {
  local: "Local",
  openai: "OpenAI",
  anthropic: "Anthropic",
  claude: "Anthropic",
  gemini: "Google",
  google: "Google",
  "meta-llama": "Meta",
  llama: "Meta",
  mistralai: "Mistral",
  mistral: "Mistral",
  deepseek: "DeepSeek",
  qwen: "Qwen",
  groq: "Groq",
  openrouter: "OpenRouter",
  nvidia: "NVIDIA",
  nousresearch: "Nous",
  together: "Together",
  moonshotai: "Moonshot",
  "x-ai": "xAI",
  meta: "Meta",
  microsoft: "Microsoft",
  cohere: "Cohere",
  ai21: "AI21",
  perplexity: "Perplexity",
};

function providerOfModel(id) {
  if (!id || id === "auto") return "router";
  const head = id.split(/[/:@]/)[0].toLowerCase();
  return PROVIDER_NAMES[head] || (head ? head : "router");
}

function providerBadge(name) {
  const letter = (name || "?").charAt(0).toUpperCase();
  let hash = 0;
  for (const ch of name || "") hash = (hash * 31 + ch.charCodeAt(0)) >>> 0;
  const span = document.createElement("span");
  span.className = `pbadge pbadge-${hash % 6}`;
  span.textContent = letter;
  span.title = name || "provider";
  return span;
}

/* Per-model "today" usage, from a dedicated fetch of today's rows (the
   Usage view's own page slice is too small to count from). Refreshed each
   time the model drawer opens. */
async function refreshModelDailyUsage() {
  const dayStart = new Date();
  dayStart.setHours(0, 0, 0, 0);
  const params = new URLSearchParams({
    from: String(dayStart.getTime() / 1000),
    page_size: "200",
    sort: "created_at",
    dir: "desc",
  });
  const result = await api(`/api/usage?${params}`);
  if (!result.ok || !Array.isArray(result.data.requests)) return;
  const map = new Map();
  for (const row of result.data.requests) {
    const key = row.model || "";
    const entry = map.get(key) || { count: 0, tokens: 0 };
    entry.count += 1;
    entry.tokens += Number(row.total_tokens) || 0;
    map.set(key, entry);
  }
  state.modelDaily = map;
  if (!$("modelMenu").classList.contains("hidden")) renderModelMenu();
}

function modelDailyUsage(id) {
  if (state.modelDaily instanceof Map) {
    const entry = state.modelDaily.get(id);
    if (!entry) return null;
    return `${entry.count} req today · ${formatCount(entry.tokens)} tok`;
  }
  return null;
}

async function loadModels() {
  const result = await api("/api/models");
  state.models = result.ok && Array.isArray(result.data.models) ? result.data.models : null;
  state.modelsError = result.ok ? (result.data.error || "") : `Endpoint unavailable (HTTP ${result.status ?? "?"})`;
  renderModelChipLabel();
}

function renderModelChipLabel() {
  const chip = $("modelChip");
  if (!chip) return;
  chip.textContent = state.chatModel || state.model || "auto";
  chip.title = state.chatModel || state.model || "auto";
}

function toggleModelMenu(force) {
  const menu = $("modelMenu");
  const show = force != null ? force : menu.classList.contains("hidden");
  menu.classList.toggle("hidden", !show);
  $("modelChip").setAttribute("aria-expanded", String(show));
  if (show) {
    $("modelFilter").value = "";
    renderModelMenu();
    $("modelFilter").focus();
    void refreshModelDailyUsage();
    // Local models come from the runtime, fetched beside the router catalog.
    void refreshLocalMenuModels();
    // Platform models only appear when a platform key is saved; the endpoint
    // answers 400 otherwise and leaves the list as it was.
    void refreshPlatformMenuModels();
  }
}

async function refreshLocalMenuModels() {
  const result = await api("/api/local/models");
  state.localModels = result.data && result.data.ok !== undefined ? result.data : state.localModels;
  renderModelMenu();
}

function localMenuModels() {
  const payload = state.localModels;
  if (!payload || payload.ok === false) return [];
  return (payload.models || []).map((model) => model.name);
}

function renderModelMenu() {
  const list = $("modelMenuList");
  list.replaceChildren();
  const filter = $("modelFilter").value.trim().toLowerCase();

  // The config's own default model, by contract always first.
  const defaultId = state.model || "auto";
  const defaultRow = (state.models || []).find((model) => model.id === defaultId);
  list.appendChild(modelMenuItem({
    id: defaultId,
    label: `Default — ${defaultId}`,
    provider: defaultRow && (defaultRow.platform || defaultRow.owner),
    status: defaultRow && defaultRow.execution_status,
    chosen: !state.chatModel,
    onPick: () => { state.chatModel = null; },
  }));

  // Local models (from /api/local/models): only real ones the runtime lists,
  // always labelled as local so nobody mistakes them for router picks.
  const localNames = localMenuModels().filter((name) => name.toLowerCase().includes(filter));
  localNames.forEach((name) => {
    list.appendChild(modelMenuItem({
      id: `local:${name}`,
      label: `${name}`,
      chosen: state.chatModel === `local:${name}`,
      onPick: () => {
        state.chatModel = `local:${name}`;
        void loadLocalCapabilities(name);
      },
    }));
  });

  // Native OpenAI Platform models, labelled so a platform pick is never
  // mistaken for a router pick. Only real ids the platform lists.
  const platform = (state.platformModels || [])
    .filter((model) => String(model.label || model.id).toLowerCase().includes(filter));
  platform.slice(0, 200).forEach((model) => {
    list.appendChild(modelMenuItem({
      id: model.id,
      label: `${model.label || model.id} · OpenAI Platform`,
      context: model.context_window || 0,
      capabilities: model.capabilities,
      chosen: state.chatModel === model.id,
      onPick: () => { state.chatModel = model.id; },
    }));
  });

  const note = document.createElement("p");
  note.className = "model-note";
  if (state.models && state.models.length) {
    const matches = state.models.filter((m) => (m.id || "").toLowerCase().includes(filter));
    if (!matches.length) {
      note.textContent = `No model matches "${$("modelFilter").value.trim()}".`;
      list.appendChild(note);
      list.appendChild(capabilityNote());
      return;
    }
    matches.slice(0, 200).forEach((model) => {
      list.appendChild(modelMenuItem({
        id: model.id,
        context: model.context_window || 0,
        capabilities: model.capabilities,
        provider: model.platform || model.owner,
        status: model.execution_status,
        chosen: state.chatModel === model.id,
        onPick: () => { state.chatModel = model.id; },
      }));
    });
  } else {
    note.textContent = state.modelsError || "Load the catalog from the router to pick a model.";
    list.appendChild(note);
  }
  list.appendChild(capabilityNote());
}

/* Capabilities of the model that would answer the next message. The backend
   only reports what the provider published, so anything it did not publish is
   shown as unknown rather than assumed. */
function chosenCapabilities() {
  const pick = state.chatModel || "";
  if (pick.startsWith("local:")) {
    const name = pick.slice("local:".length);
    if (!state.localCapabilities || state.localCapabilities.name !== name) return { model: name, caps: null };
    return { model: name, caps: state.localCapabilities.capabilities || null };
  }
  const id = pick || state.model;
  const row = (state.models || []).find((model) => model.id === id);
  return { model: id, caps: (row && row.capabilities) || null };
}

function capabilitySummary(caps) {
  if (!caps) return "";
  const parts = [];
  if (caps.context_limit) parts.push(`${formatCount(caps.context_limit)} context`);
  if (caps.tools === true) parts.push("tools");
  if (caps.reasoning === true) parts.push("reasoning");
  if (caps.structured_output === true) parts.push("structured output");
  const extraInputs = (caps.input_modalities || []).filter((kind) => kind !== "text");
  if (extraInputs.length) parts.push(`input: ${extraInputs.join(" + ")}`);
  if (!parts.length) {
    return caps.source === "ollama"
      ? "The runtime published no capabilities for this model."
      : "This provider published no capability metadata for the model.";
  }
  return `Reported by ${caps.source}: ${parts.join(", ")}.`;
}

function capabilityNote() {
  const note = document.createElement("p");
  note.className = "model-note model-capabilities";
  const { model, caps } = chosenCapabilities();
  const summary = capabilitySummary(caps);
  note.textContent = summary
    ? summary
    : model
      ? `Capabilities for ${model} are unknown — the provider published none.`
      : "";
  return note;
}

async function loadLocalCapabilities(name) {
  const result = await api(`/api/local/model-capabilities?name=${encodeURIComponent(name)}`);
  state.localCapabilities = result.ok && result.data && result.data.capabilities
    ? { name, capabilities: result.data.capabilities }
    : { name, capabilities: null };
  if ((state.chatModel || "") === `local:${name}`) renderModelMenu();
}

/* ---- Thinking control -------------------------------------------- */

const THINKING_KEYS = ["off", "low", "medium", "high"];

function thinkingDescription(level) {
  const entry = (state.thinkingLevels || []).find((item) => item.id === level);
  return entry ? entry.description : "";
}

function setThinking(level) {
  state.thinking = THINKING_KEYS.includes(level) ? level : "";
  try { localStorage.setItem("freeai-thinking", state.thinking); } catch { /* private mode */ }
  renderThinkingChip();
}

function renderThinkingChip() {
  const button = $("thinkBtn");
  const label = $("thinkLabel");
  if (!button || !label) return;
  label.textContent = `Think: ${state.thinking || "model default"}`;
  button.classList.toggle("active", Boolean(state.thinking));
  button.setAttribute("aria-pressed", String(Boolean(state.thinking)));
  button.title = state.thinking
    ? thinkingDescription(state.thinking) || `Asks for ${state.thinking} reasoning.`
    : "No reasoning parameter is sent; the model's own default applies.";
}

async function loadThinkingLevels() {
  const result = await api("/api/thinking/levels");
  if (result.ok && Array.isArray(result.data.levels)) state.thinkingLevels = result.data.levels;
  renderThinkingChip();
  if ($("thinkingMenu") && !$("thinkingMenu").classList.contains("hidden")) renderThinkingMenu();
}

function thinkingMenuItems() {
  const levels = state.thinkingLevels && state.thinkingLevels.length
    ? state.thinkingLevels
    : THINKING_KEYS.map((id) => ({ id, description: "" }));
  return [
    { id: "", description: "Send no reasoning parameter; the model decides." },
    ...levels,
  ];
}

function renderThinkingMenu() {
  const list = $("thinkingMenuList");
  if (!list) return;
  list.replaceChildren();
  thinkingMenuItems().forEach((entry) => {
    const item = document.createElement("button");
    item.type = "button";
    item.className = "skill-menu-item" + (state.thinking === entry.id ? " active" : "");
    item.setAttribute("role", "option");
    item.setAttribute("aria-selected", String(state.thinking === entry.id));
    const main = document.createElement("span");
    main.textContent = entry.id || "Model default";
    item.appendChild(main);
    if (entry.description) {
      const note = document.createElement("small");
      note.textContent = entry.description;
      item.appendChild(note);
    }
    item.addEventListener("click", () => {
      setThinking(entry.id);
      toggleThinkingMenu(false);
    });
    list.appendChild(item);
  });
}

function toggleThinkingMenu(force) {
  const menu = $("thinkingMenu");
  if (!menu) return;
  const show = force != null ? force : menu.classList.contains("hidden");
  menu.classList.toggle("hidden", !show);
  $("thinkBtn").setAttribute("aria-expanded", String(show));
  if (show) renderThinkingMenu();
}

/* `@Thinking` / `@Thinking:high` typed at the start of the prompt is a command,
   and the server strips it before storing the message. `\@Thinking` is the
   literal form. The hint mirrors the server's rules exactly, so it never
   claims a command the backend will not run. */
function directiveLevel(text) {
  const trimmed = text.replace(/^\s+/, "");
  if (trimmed.startsWith("\\@")) return null;
  const match = trimmed.match(/^@thinking(?::([A-Za-z]+))?(?:\s+([A-Za-z]+))?/i);
  if (!match) return null;
  // An unknown level (`@Thinking:banana`) stays prose on the server too.
  if (match[1] && !THINKING_KEYS.includes(match[1].toLowerCase())) return null;
  const word = (match[2] || match[1] || "").toLowerCase();
  return THINKING_KEYS.includes(word) ? word : "";
}

function syncThinkingDirective() {
  const level = directiveLevel($("prompt").value);
  const hint = $("thinkHint");
  if (!hint) return;
  if (level === null) {
    hint.classList.add("hidden");
    return;
  }
  hint.classList.remove("hidden");
  hint.textContent = level
    ? `@Thinking ${level} — this message asks for ${level} reasoning.`
    : "@Thinking — this message asks for reasoning at the level set beside it.";
}

async function refreshPlatformMenuModels() {
  const result = await api("/api/openai/models");
  state.platformModels = result.ok && Array.isArray(result.data.models) ? result.data.models : null;
  renderModelMenu();
}

async function testOpenAIPlatform() {
  const saved = await saveSettings();
  if (!saved) return;
  const result = await api("/api/openai/test", { method: "POST", body: "{}" });
  if (result.ok && result.data.ok) {
    settingsNotice(result.data.message, true);
    return;
  }
  settingsNotice(result.data.error || "The platform key test failed.", false);
}

function modelMenuItem({ id, label, context, capabilities, chosen, provider, status, onPick }) {
  const item = document.createElement("button");
  item.type = "button";
  item.className = "skill-menu-item model-item" + (chosen ? " active" : "");
  item.setAttribute("role", "option");
  item.setAttribute("aria-selected", String(chosen));
  const providerName = provider || providerOfModel(id);
  // The router distinguishes callable models from ones it would reject before
  // dispatch. Never offer a pick that is known to fail its key lookup; the
  // backend repeats the check so an already-saved model gets the same reason.
  const unavailable = status === "needsKey" || status === "exhausted";
  if (unavailable) {
    item.disabled = true;
    item.classList.add("model-item-unavailable");
    item.title = status === "needsKey"
      ? `No usable provider key is configured for ${providerName}, or this model is disabled. Add or re-enable it in the Router dashboard, or choose Auto.`
      : `${providerName} has no usable key for ${id} right now — it may be invalid, disabled, or cooling down. Check the Router dashboard or choose Auto.`;
  }
  item.appendChild(providerBadge(providerName));
  const main = document.createElement("span");
  main.className = "model-item-main";
  main.textContent = label || id;
  item.appendChild(main);
  const side = document.createElement("small");
  const ctx = context ? formatCount(context) : "";
  const marks = capabilities
    ? [
        capabilities.tools === true ? "tools" : "",
        capabilities.reasoning === true ? "reasoning" : "",
        capabilities.structured_output === true ? "json" : "",
      ].filter(Boolean).join("/")
    : "";
  const availability = status === "needsKey"
    ? "needs a usable provider key"
    : status === "exhausted"
      ? "no usable key right now"
      : "";
  side.textContent = [availability, ctx, marks, modelDailyUsage(id)].filter(Boolean).join(" · ");
  if (side.textContent) item.appendChild(side);
  item.addEventListener("click", () => {
    onPick();
    try { localStorage.setItem("freeai-chat-model", state.chatModel || ""); } catch { /* private mode */ }
    toggleModelMenu(false);
    renderModelChipLabel();
  });
  return item;
}

function setChatMode(mode) {
  state.chatMode = mode;
  try { localStorage.setItem("freeai-chat-mode", mode); } catch { /* private mode */ }
  const build = mode !== "plan";
  $("modeBuild").classList.toggle("active", build);
  $("modeBuild").setAttribute("aria-pressed", String(build));
  $("modePlan").classList.toggle("active", !build);
  $("modePlan").setAttribute("aria-pressed", String(!build));
}

/* Extensions: the panel shows the manifest each folder declares and why one is
   unusable. A permissionless wasm extension can be run, and the run reports the
   exit code the sandboxed module returned. */
async function installExtension() {
  const input = $("extensionInstallPath");
  const path = input ? input.value.trim() : "";
  if (!path) {
    toast("Enter the folder to install.");
    return;
  }
  const result = await api("/api/extensions/install", {
    method: "POST",
    body: JSON.stringify({ path }),
  });
  if (!result.ok) {
    toast(result.data.error || "Could not install that extension.");
    return;
  }
  if (input) input.value = "";
  toast(`Installed ${result.data.id}.`);
  loadExtensions();
}

async function runExtension(extension) {
  if (state.extensionsRunning.has(extension.id)) return;
  state.extensionsRunning.add(extension.id);
  loadExtensions();
  try {
    const result = await api(`/api/extensions/${encodeURIComponent(extension.id)}/run`, {
      method: "POST",
      body: "{}",
    });
    if (!result.ok) {
      toast(result.data.error || "Could not run that extension.");
      return;
    }
    const run = result.data.run || {};
    toast(
      `${extension.id} exited with ${run.exitCode} after ${run.elapsedMs} ms ` +
      `(${Number(run.fuelUsed || 0).toLocaleString()} fuel, ${run.hostCalls || 0} host calls).`
    );
  } finally {
    state.extensionsRunning.delete(extension.id);
    loadExtensions();
  }
}

async function cancelExtension(extension) {
  const result = await api(`/api/extensions/${encodeURIComponent(extension.id)}/cancel`, {
    method: "POST",
    body: "{}",
  });
  if (!result.ok) {
    toast(result.data.error || "Could not cancel that run.");
    return;
  }
  toast(result.data.detail || (result.data.cancelled ? "Stop requested." : "No run in progress."));
}

/* A panel is extension markup shown in a sandboxed frame: no network, no
   same-origin access, no forms. The server clamps it further with a CSP. */
function openExtensionPanel(extension, panel) {
  const modal = $("extensionPanelModal");
  const frame = $("extensionPanelFrame");
  if (!modal || !frame) return;
  $("extensionPanelTitle").textContent = panel.title || extension.name || "Extension panel";
  $("extensionPanelNote").textContent = `${extension.name || extension.id} ${extension.version || ""} draws this panel in a sandbox with no network and no access to the app, your projects or your settings.`.trim();
  $("extensionPanelClose").onclick = closeExtensionPanel;
  frame.src = `/api/extensions/${encodeURIComponent(extension.id)}/panels/${encodeURIComponent(panel.id)}`;
  showModal(modal);
}

function closeExtensionPanel() {
  const frame = $("extensionPanelFrame");
  if (frame) frame.removeAttribute("src");
  hideModal($("extensionPanelModal"));
}

async function removeExtension(extension) {
  if (!confirm(`Remove the extension "${extension.id}"? Its folder moves to .removed.`)) return;
  const result = await api(`/api/extensions/${encodeURIComponent(extension.id)}/remove`, {
    method: "POST",
    body: "{}",
  });
  if (!result.ok) {
    toast(result.data.error || "Could not remove that extension.");
    return;
  }
  toast("Extension removed.");
  loadExtensions();
}

async function loadExtensions() {
  // A folder's provider presets ride on the same walk, so the settings row and
  // the list can never disagree about what is installed.
  void loadExtensionPresets();
  const host = $("extensionsList");
  if (!host) return;
  const result = await api("/api/extensions");
  if (!result.ok) {
    host.replaceChildren(pageNote(result.data.error || "Could not read the extensions folder."));
    return;
  }
  const directory = $("extensionsDirectory");
  if (directory) {
    directory.replaceChildren();
    directory.append("Read from ");
    const code = document.createElement("code");
    code.textContent = result.data.directory || "";
    directory.appendChild(code);
  }
  const extensions = Array.isArray(result.data.extensions) ? result.data.extensions : [];
  host.replaceChildren();
  if (!extensions.length) {
    host.appendChild(pageNote("No extensions installed. Add a folder with manifest.json to that directory, then Refresh."));
    return;
  }
  extensions.forEach((extension) => {
    const row = document.createElement("div");
    row.className = "project-menu-item";
    const main = document.createElement("span");
    main.className = "project-menu-main";
    const strong = document.createElement("strong");
    strong.textContent = extension.valid
      ? `${extension.name} ${extension.version}`
      : String(extension.id || "(unnamed folder)");
    main.appendChild(strong);
    const small = document.createElement("small");
    const permissions = Array.isArray(extension.permissions) ? extension.permissions : [];
    const tools = Array.isArray(extension.tools) ? extension.tools : [];
    const panels = Array.isArray(extension.panels) ? extension.panels : [];
    const toolSummary = tools.length
      ? `${tools.length} tool${tools.length === 1 ? "" : "s"}: ${tools.map((tool) => tool.name).join(", ")}`
      : "";
    const blocked = extension.runnable === false ? String(extension.blockedReason || "") : "";
    const panelSummary = panels.length
      ? `${panels.length} panel${panels.length === 1 ? "" : "s"}: ${panels.map((panel) => panel.title).join(", ")}`
      : "";
    small.textContent = extension.valid
      ? [
          extension.description || (permissions.length ? permissions.join(", ") : "no permissions requested"),
          toolSummary,
          panelSummary,
          blocked,
        ]
          .filter(Boolean)
          .join(" \u00b7 ")
      : extension.error;
    // Descriptions are what the model chooses by, so they belong in the row's
    // tooltip rather than in a list that has no caller.
    const toolDetail = tools.map((tool) => `${tool.name}: ${tool.description || ""}`).join("\n");
    const title = [permissions.join(", "), toolDetail].filter(Boolean).join("\n");
    if (title) small.title = title;
    main.appendChild(small);
    row.appendChild(main);
    // A folder can be a perfectly good extension and still be unusable here:
    // it names a newer Studio. That is a different thing from invalid, so it
    // gets its own badge and the requirement in the tooltip.
    const incompatible = extension.valid === true && extension.compatible === false;
    const badge = document.createElement("span");
    badge.className = `badge ${extension.valid ? (incompatible ? "compat" : "on") : "broken"}`;
    badge.textContent = extension.valid ? (incompatible ? "needs newer app" : "valid") : "invalid";
    if (incompatible) badge.title = String(extension.blockedReason || "");
    row.appendChild(badge);
    const actions = document.createElement("span");
    actions.className = "project-menu-actions-row";
    // A panel opens for any valid, compatible extension: it is markup, not a
    // script, so it does not need the runtime that Run requires.
    if (extension.valid === true && extension.compatible !== false) {
      panels.forEach((panel) => {
        const open = rowButton(panel.title || "Panel", () => openExtensionPanel(extension, panel));
        open.title = `Open the panel \"${panel.title || panel.id}\" in a sandboxed frame`;
        actions.appendChild(open);
      });
    }
    if (extension.runnable === true) {
      if (state.extensionsRunning.has(extension.id)) {
        // A run holds the request open, so the row shows the live state and
        // offers the only thing that can stop it.
        const running = rowButton("Running…", () => {}, "");
        running.disabled = true;
        actions.appendChild(running);
        actions.appendChild(rowButton("Cancel", () => cancelExtension(extension)));
      } else {
        actions.appendChild(rowButton("Run", () => runExtension(extension)));
      }
    }
    actions.appendChild(rowButton("Remove", () => removeExtension(extension), "danger"));
    row.appendChild(actions);
    host.appendChild(row);
  });
  loadExtensionRuns();
}

/* A run leaves a row even when it never started, so "it did nothing" and "it
   failed" look different after the toast is gone. */
async function loadExtensionRuns() {
  const host = $("extensionRuns");
  if (!host) return;
  const result = await api("/api/extension-runs");
  host.replaceChildren();
  if (!result.ok) {
    host.appendChild(pageNote(result.data.error || "Run history is unavailable."));
    return;
  }
  const runs = Array.isArray(result.data.runs) ? result.data.runs : [];
  if (!runs.length) {
    host.appendChild(pageNote("No runs yet."));
    return;
  }
  runs.forEach((run) => {
    const row = document.createElement("div");
    row.className = "project-menu-item";
    const main = document.createElement("span");
    main.className = "project-menu-main";
    const strong = document.createElement("strong");
    const exit = run.exit_code == null ? "did not run" : `exit ${run.exit_code}`;
    strong.textContent = `${run.extension} \u00b7 ${exit}`;
    main.appendChild(strong);
    const small = document.createElement("small");
    const when = run.started_at ? new Date(run.started_at * 1000).toLocaleString() : "";
    const parts = [when, `${run.duration_ms} ms`, `${run.fuel_used} fuel`, `${run.host_calls} host calls`]
      .filter(Boolean);
    if (run.error) parts.push(run.error);
    small.textContent = parts.join(" \u00b7 ");
    main.appendChild(small);
    row.appendChild(main);
    host.appendChild(row);
  });
}

function updateSearchProviderFields() {
  const row = $("searchBaseUrlRow");
  if (!row || !$("searchProvider")) return;
  row.classList.toggle("hidden", $("searchProvider").value !== "searxng");
}

async function loadSettings() {
  const result = await api("/api/config");
  if (!result.ok) return;
  $("baseUrl").value = result.data.base_url || "";
  $("model").value = result.data.model || "auto";
  state.model = result.data.model || "auto";
  state.contextBudget = Number(result.data.context_budget_tokens) || 6000;
  $("contextBudget").value = state.contextBudget;
  $("agentRunTokenBudget").value = Number(result.data.run_token_budget) || 0;
  renderModelChipLabel();
  loadModels();
  loadProviders();
  void loadExternalFreeLlmApi();
  $("historyMessages").value = Number(result.data.history_messages) || 6;
  $("sendOutline").checked = result.data.send_workspace_outline !== false;
  $("searchProvider").value = result.data.search_provider || "";
  if ($("searchBaseUrl")) $("searchBaseUrl").value = result.data.search_base_url || "";
  updateSearchProviderFields();
  $("privacyExclusions").value = (result.data.privacy_exclusions || []).join(", ");
  if ($("indexEmbeddingModel")) $("indexEmbeddingModel").value = result.data.embedding_model || "";
  const adaptive = result.data.adaptive_routing === true;
  $("adaptiveRouting").checked = adaptive;
  $("cheapModel").value = result.data.cheap_model || "";
  $("strongModel").value = result.data.strong_model || "";
  $("adaptiveTiersRow").classList.toggle("hidden", !adaptive);
  $("openaiBaseUrl").value = result.data.openai_base_url || "https://api.openai.com/v1";
  const keychain = result.data.keychain || "os";
  const keychainError = result.data.keychain_error || "";
  $("openaiKey").value = "";
  $("openaiKey").placeholder = result.data.has_openai_key
    ? "Saved key (leave blank to keep it)"
    : "Paste an OpenAI Platform key";
  $("openaiKeyStatus").textContent = result.data.has_openai_key
    ? `A platform key is saved ${keychainStoreName(keychain, keychainError)}. Leave the field blank to keep it.`
    : `No platform key saved. Needed for openai: models. A saved key goes ${keychainStoreName(keychain, keychainError)}.`;
  $("thinkingLevel").value = result.data.thinking_level || "";
  $("runThinkingLevel").value = result.data.run_thinking_level || "";
  $("agentModel").value = result.data.agent_model || "";
  $("fallbackModels").value = (result.data.fallback_models || []).join(", ");
  $("dailyBudget").value = result.data.daily_budget_usd ? String(result.data.daily_budget_usd) : "";
  $("maxConcurrentRuns").value = String(result.data.max_concurrent_runs || 2);
  $("commandPresets").value = formatCommandPresets(result.data.command_presets || []);
  $("languageServers").value = formatLanguageServers(result.data.language_servers || []);
  void loadThinkingLevels();
  $("searchApiKey").value = "";
  $("searchApiKey").placeholder = result.data.has_search_key ? "Saved key (leave blank to keep it)" : "Paste a search API key";
  $("searchKeyStatus").textContent = result.data.has_search_key
    ? `A search key is saved ${keychainStoreName(keychain, keychainError)}. Leave the field blank to keep it.`
    : `Needed for Deep search with Exa, Tavily, Brave or Serper. A saved key goes ${keychainStoreName(keychain, keychainError)}.`;
  if ($("searchTestStatus")) $("searchTestStatus").textContent = "";
  updateContextMeter();
  $("modelChip").textContent = state.model;
  $("apiKey").value = "";
  $("apiKey").placeholder = result.data.has_api_key ? "Saved key (leave blank to keep it)" : "Paste your router API key";
  $("keyStatus").textContent = result.data.has_api_key
    ? `A key is saved ${keychainStoreName(keychain, keychainError)}. Leave the field blank to keep it, or enter a new key to replace it.`
    : `No key saved yet. A saved key goes ${keychainStoreName(keychain, keychainError)}.`;
  renderBackendPresets();
  void loadPermissions();
}

// What the server says about where saved keys live, in words the settings
// panel can show. The mock store exists in dev and test runs; the OS store
// is the production case; `off` keeps secrets in the restricted config file.
function keychainStoreName(mode, error) {
  // A failed OS write leaves the value in the restricted config file. Say so
  // rather than showing the store the user expected but did not get.
  if (error) return "in the restricted local config file (OS credential store unavailable)";
  return { os: "in the OS credential store", mock: "in the dev mock keychain", off: "in the restricted local config file" }[mode] || "in the OS credential store";
}

// Remove one saved credential: the keychain entry and the config field both
// go. Blank inputs always mean "keep the saved key", so removal is its own
// deliberate action, gated on the same config.key rule as a key change.
async function forgetSavedKey(field, button, statusElement) {
  if (!confirm("Remove the saved key? Providers using it will stop working until you paste a new one.")) return;
  button.disabled = true;
  const result = await api("/api/config/forget", {
    method: "POST",
    body: JSON.stringify({ field }),
  });
  button.disabled = false;
  if (!result.ok) {
    // A 409 carries needs_approval the same way the save form does.
    if (result.status === 409) {
      const approved = await api("/api/config/forget", {
        method: "POST",
        body: JSON.stringify({ field, approve: true }),
      });
      if (approved.ok) {
        if (statusElement) statusElement.textContent = "Key removed.";
        toast("Saved key removed.");
        return;
      }
    }
    toast(result.data.error || "Could not remove the saved key.");
    return;
  }
  if (statusElement) statusElement.textContent = "Key removed.";
  toast("Saved key removed.");
}

/* ------------------------------------------------------------------ */
/* engineering: project intelligence, pipelines and delivery            */
/* ------------------------------------------------------------------ */

const ENGINEERING_ACTIVE = ["planned", "running", "paused", "awaiting-approval"];

function engineeringStatusLabel(status) {
  switch (status) {
    case "needs-input":
      return "Needs input";
    case "planned":
      return "Queued";
    case "running":
      return "Running";
    case "paused":
      return "Paused";
    case "awaiting-approval":
      return "Waiting for approval";
    case "succeeded":
      return "Succeeded";
    case "failed":
      return "Failed";
    case "cancelled":
      return "Cancelled";
    case "delivered":
      return "Delivered";
    case "unknown":
      return "Mission missing";
    default:
      return status ? String(status) : "Unknown";
  }
}

function autonomyLabel(level) {
  switch (Number(level)) {
    case 1:
      return "Assisted";
    case 2:
      return "Supervised";
    case 3:
      return "Autonomous";
    default:
      return "Unknown";
  }
}

function traceStatusLabel(status) {
  switch (status) {
    case "verified":
      return "Verified";
    case "no-artifact":
      return "Observed, no artifact";
    case "in-progress":
      return "In progress";
    case "not-verified":
      return "Not verified";
    default:
      return status ? String(status) : "Unknown";
  }
}

function engineeringIsActive(pipeline) {
  return !!pipeline && ENGINEERING_ACTIVE.includes(pipeline.status);
}

/** Settled over total, from the counts the mission reported. */
function engineeringProgress(pipeline) {
  const counts = (pipeline && pipeline.counts) || {};
  const total = Number(counts.total) || 0;
  const settled =
    (Number(counts.done) || 0) + (Number(counts.failed) || 0) + (Number(counts.blocked) || 0);
  return { settled, total, percent: total ? Math.round((settled / total) * 100) : 0 };
}

function stopEngineeringPolling() {
  if (state.engTimer) {
    clearTimeout(state.engTimer);
    state.engTimer = null;
  }
}

function scheduleEngineeringPoll() {
  stopEngineeringPolling();
  if (state.view !== "engineering") return;
  if (!(state.engPipelines || []).some(engineeringIsActive)) return;
  state.engTimer = setTimeout(() => {
    void loadEngineering();
  }, 3000);
}

function engLine(parent, text, className) {
  const line = document.createElement("p");
  line.className = className || "mission-card-meta";
  line.textContent = text;
  parent.appendChild(line);
  return line;
}

function ensureEngineeringState() {
  if (!state.eng) {
    state.eng = {
      settings: null,
      project: null,
      metrics: null,
      pipelines: [],
      pipeline: null,
      wired: false,
    };
  }
  return state.eng;
}

function wireEngineeringForm() {
  const eng = ensureEngineeringState();
  if (eng.wired) return;
  eng.wired = true;
  $("engForm").addEventListener("submit", (event) => {
    event.preventDefault();
    void startEngineeringPipeline();
  });
  $("engSaveAutonomy").addEventListener("click", () => void saveEngineeringAutonomy());
  $("engStop").addEventListener("click", () => void engineeringEmergencyStop());
  $("engChecksBtn").addEventListener("click", () => void runEngineeringChecks());
  $("engClarify").addEventListener("click", () => void answerEngineeringQuestion());
}

async function loadEngineering() {
  wireEngineeringForm();
  ensureEngineeringState();
  const settings = await api("/api/engineering/settings");
  if (settings.ok) renderEngineeringSettings(settings.data);
  const project = await api("/api/engineering/project");
  if (project.ok) renderEngineeringProject(project.data.project);
  else renderEngineeringProject(null, project.data.error);
  loadProjectIntelligence();
  const metrics = await api("/api/engineering/metrics");
  if (metrics.ok) renderEngineeringMetrics(metrics.data);
  const list = await api("/api/engineering/pipelines");
  const box = $("engList");
  if (!list.ok) {
    box.replaceChildren();
    engLine(box, list.data.error || "Pipelines could not be read.", "empty-note");
    return;
  }
  state.engPipelines = Array.isArray(list.data.pipelines) ? list.data.pipelines : [];
  renderEngineeringList();
  if (state.engPipelineId) {
    const still = state.engPipelines.some((pipeline) => pipeline.id === state.engPipelineId);
    if (still) await openEngineeringPipeline(state.engPipelineId, { quiet: true });
    else state.engPipelineId = null;
  }
  scheduleEngineeringPoll();
}

function renderEngineeringSettings(settings) {
  const select = $("engAutonomyLevel");
  const note = $("engAutonomyNote");
  if (!settings) return;
  state.eng.settings = settings;
  select.value = String(settings.autonomy);
  note.textContent = `Saved level: ${autonomyLabel(settings.autonomy)}. Level 1 waits on every stage, level 2 waits on stages that change files, level 3 runs the authorised plan. Preparing a branch or committing still asks at levels 1 and 2.`;
}

function renderEngineeringProject(project, errorMessage) {
  const box = $("engProject");
  box.replaceChildren();
  if (!project) {
    engLine(box, errorMessage || "Open a workspace folder to analyse it.", "empty-note");
    return;
  }
  state.eng.project = project;
  const summary = document.createElement("p");
  summary.className = "mission-goal";
  const languages = (project.languages || [])
    .slice(0, 4)
    .map((entry) => `${entry.name} (${entry.files})`);
  summary.textContent = `${project.files} files — ${project.sourceFiles} source, ${project.testFiles} test, ${project.docFiles} documentation. Languages: ${
    languages.length ? languages.join(", ") : "none detected"
  }. Frameworks: ${(project.frameworks || []).join(", ") || "none detected"}.`;
  box.appendChild(summary);
  engLine(
    box,
    `Branch ${project.branch || "(not a git repository)"}${
      project.commit ? ` at ${project.commit}` : ""
    }${project.dirty ? " — uncommitted changes present" : ""}. Manifests: ${
      (project.manifests || []).join(", ") || "none"
    }. Declared dependencies: ${project.dependencies}.`,
  );
  engLine(
    box,
    `${project.cached ? "Cached analysis" : "Fresh analysis"}${
      project.bounded ? " (scan hit its file limit)" : ""
    }. Entry points: ${(project.entryPoints || []).join(", ") || "none found"}.`,
    "mission-card-meta muted",
  );
}

async function loadProjectIntelligence() {
  const container = $("engIntelGraph");
  if (!container) return;
  container.replaceChildren();

  const rebuildBtn = $("engRebuildIntel");
  if (rebuildBtn && !rebuildBtn.dataset.bound) {
    rebuildBtn.dataset.bound = "true";
    rebuildBtn.onclick = async () => {
      rebuildBtn.disabled = true;
      rebuildBtn.textContent = "Rebuilding…";
      const res = await api("/api/intel/build", { method: "POST", body: JSON.stringify({ full: true }) });
      rebuildBtn.disabled = false;
      rebuildBtn.textContent = "Rebuild knowledge graph";
      if (res.ok) {
        toast(`Graph rebuilt: ${res.data.report.nodes} nodes, ${res.data.report.edges} edges.`);
        loadProjectIntelligence();
      } else {
        toast(res.data.error || "Failed to rebuild graph");
      }
    };
  }

  const dashRes = await api("/api/intel/dashboard");
  const archRes = await api("/api/intel/architecture");
  const findingsRes = await api("/api/intel/findings");

  if (!dashRes.ok && !archRes.ok) return;

  const row = document.createElement("div");
  row.style.display = "grid";
  row.style.gridTemplateColumns = "repeat(auto-fit, minmax(200px, 1fr))";
  row.style.gap = "0.75rem";
  row.style.marginBottom = "0.75rem";

  if (dashRes.ok && dashRes.data.dashboard) {
    const d = dashRes.data.dashboard;
    const graphBox = document.createElement("div");
    graphBox.className = "card";
    graphBox.style.padding = "0.5rem 0.75rem";
    graphBox.innerHTML = `<strong>Knowledge Graph</strong><br>
      <span class="muted">${d.graph.nodes} nodes, ${d.graph.edges} edges across ${d.graph.files} files</span><br>
      <small>${d.apis ? d.apis.length : 0} APIs, ${d.database_models ? d.database_models.length : 0} DB models</small>`;
    row.appendChild(graphBox);
  }

  if (archRes.ok && archRes.data.architecture) {
    const a = archRes.data.architecture;
    const archBox = document.createElement("div");
    archBox.className = "card";
    archBox.style.padding = "0.5rem 0.75rem";
    const cycles = (a.circular_dependencies || []).length;
    archBox.innerHTML = `<strong>Architecture</strong><br>
      <span class="muted">${a.total_modules} modules, ${cycles} circular deps</span><br>
      <small>Coupling links: ${(a.coupling || []).length}</small>`;
    row.appendChild(archBox);
  }

  if (findingsRes.ok && findingsRes.data.findings) {
    const f = findingsRes.data.findings;
    const classes = findingsRes.data.classes || {};
    const findingsBox = document.createElement("div");
    findingsBox.className = "card";
    findingsBox.style.padding = "0.5rem 0.75rem";
    findingsBox.innerHTML = `<strong>Static Findings</strong><br>
      <span class="muted">${f.length} total issues</span><br>
      <small>Confirmed: ${classes.confirmed || 0}, Potential: ${classes.potential || 0}, Heuristic: ${classes.heuristic || 0}</small>`;
    row.appendChild(findingsBox);
  }

  container.appendChild(row);
}

function renderEngineeringMetrics(metrics) {
  const box = $("engMetrics");
  const notes = $("engMetricsNotes");
  box.replaceChildren();
  notes.replaceChildren();
  if (!metrics) {
    engLine(box, "Metrics are unavailable.", "empty-note");
    return;
  }
  state.eng.metrics = metrics;
  const measured = metrics.measured || {};
  const coverage = metrics.coverage;
  const tiles = [];
  if (measured.runs) {
    const total = Number(measured.runs.total) || 0;
    const ok = Number(measured.runs.succeeded) || 0;
    tiles.push([
      "Run success",
      total ? `${Math.round((ok / total) * 100)}%` : "no runs",
      `${ok}/${total} in ${measured.windowDays} days`,
    ]);
    tiles.push([
      "Runs failed",
      String(measured.runs.failed || 0),
      "recorded as failed or interrupted",
    ]);
  }
  if (measured.tasks) {
    const total = Number(measured.tasks.total) || 0;
    const done = Number(measured.tasks.done) || 0;
    tiles.push([
      "Task completion",
      total ? `${Math.round((done / total) * 100)}%` : "no tasks",
      `${done}/${total}`,
    ]);
  }
  tiles.push(["Pipelines", String(measured.pipelines || 0), "started in the window"]);
  tiles.push(["Retries", String(measured.retries || 0), "repair attempts after failures"]);
  tiles.push(["Verifications", String(measured.verifications || 0), "agent verifier steps"]);
  tiles.push([
    "Test/check commands",
    String(measured.testCommands || 0),
    "command steps mentioning test, check or build",
  ]);
  tiles.push([
    "Coverage",
    coverage ? `${coverage.percent}%` : "unavailable",
    coverage ? coverage.source : "no lcov.info found",
  ]);
  tiles.forEach(([label, value, note]) => {
    const tile = document.createElement("div");
    tile.className = "eng-metric";
    const big = document.createElement("strong");
    big.textContent = value;
    const name = document.createElement("span");
    name.textContent = label;
    const detail = document.createElement("small");
    detail.textContent = note;
    tile.append(big, name, detail);
    box.appendChild(tile);
  });
  (metrics.notes || []).forEach((note) => {
    const item = document.createElement("li");
    item.textContent = note;
    notes.appendChild(item);
  });
  (metrics.unavailable || []).forEach((entry) => {
    const item = document.createElement("li");
    item.className = "muted";
    item.textContent = `Unavailable: ${entry}`;
    notes.appendChild(item);
  });
}

function renderEngineeringList() {
  const box = $("engList");
  box.replaceChildren();
  const pipelines = state.engPipelines || [];
  if (!pipelines.length) {
    engLine(
      box,
      "No pipelines yet. Describe a change above; the project is analysed before any agent writes a file.",
      "empty-note",
    );
    return;
  }
  pipelines.forEach((pipeline) => {
    const card = document.createElement("article");
    card.className = "mission-card";
    if (pipeline.id === state.engPipelineId) card.classList.add("selected");
    const head = document.createElement("div");
    head.className = "mission-card-head";
    const goal = document.createElement("p");
    goal.className = "mission-goal";
    goal.textContent = pipeline.goal;
    const badge = document.createElement("span");
    badge.className = `mission-badge mission-${pipeline.status}`;
    badge.textContent = engineeringStatusLabel(pipeline.status);
    head.append(goal, badge);
    card.appendChild(head);
    const progress = engineeringProgress(pipeline);
    const meta = document.createElement("p");
    meta.className = "mission-card-meta";
    meta.textContent = `${autonomyLabel(pipeline.autonomy)} · ${progress.settled}/${progress.total} stages settled · ${
      pipeline.branch || "no branch recorded"
    }`;
    card.appendChild(meta);
    const open = document.createElement("button");
    open.type = "button";
    open.className = "btn btn-quiet btn-small";
    open.textContent = "Open";
    open.addEventListener("click", () => void openEngineeringPipeline(pipeline.id));
    card.appendChild(open);
    box.appendChild(card);
  });
}

function engTaskRow(task) {
  const row = document.createElement("div");
  row.className = "eng-task";
  const head = document.createElement("div");
  head.className = "mission-card-head";
  const title = document.createElement("p");
  title.className = "mission-goal";
  title.textContent = `${task.title || task.id} — ${task.roleName || task.role}`;
  const badge = document.createElement("span");
  badge.className = `mission-badge mission-${task.status}`;
  badge.textContent = missionStatusLabel(task.status);
  head.append(title, badge);
  row.appendChild(head);
  if (task.needsApproval && !task.approved && task.status === "planned") {
    const note = document.createElement("p");
    note.className = "mission-card-meta";
    note.textContent =
      "This stage waits for your approval; approve it in Mission control or raise the autonomy level before starting.";
    row.appendChild(note);
  }
  if (task.summary) engLine(row, task.summary, "mission-card-meta");
  if (task.error) engLine(row, `Error: ${task.error}`, "mission-card-meta");
  return row;
}

async function openEngineeringPipeline(id, options) {
  state.engPipelineId = id;
  const result = await api(`/api/engineering/pipelines/${id}`);
  const box = $("engDetail");
  if (!result.ok) {
    box.classList.remove("hidden");
    box.replaceChildren();
    engLine(box, result.data.error || "This pipeline could not be read.", "empty-note");
    return;
  }
  const pipeline = result.data.pipeline;
  state.engPipeline = pipeline;
  box.classList.remove("hidden");
  box.replaceChildren();

  const head = document.createElement("div");
  head.className = "mission-card-head";
  const title = document.createElement("h2");
  title.className = "form-group-title";
  title.textContent = "Pipeline";
  const badge = document.createElement("span");
  badge.className = `mission-badge mission-${pipeline.status}`;
  badge.textContent = engineeringStatusLabel(pipeline.status);
  head.append(title, badge);
  box.appendChild(head);
  engLine(box, pipeline.goal, "mission-goal");
  engLine(
    box,
    `${autonomyLabel(pipeline.autonomy)} · baseline ${pipeline.baseline || "none"} · branch ${
      pipeline.branch || "none"
    }${pipeline.missionId ? ` · mission ${pipeline.missionId}` : ""}`,
  );

  if ((pipeline.questions || []).length && !pipeline.missionId) {
    const questions = document.createElement("div");
    questions.className = "eng-questions";
    engLine(questions, "The request cannot be planned until these are answered:", "mission-card-meta");
    const list = document.createElement("ul");
    list.className = "eng-notes";
    pipeline.questions.forEach((question) => {
      const item = document.createElement("li");
      item.textContent = question;
      list.appendChild(item);
    });
    questions.appendChild(list);
    box.appendChild(questions);
  }

  if ((pipeline.tasks || []).length) {
    const tasksTitle = document.createElement("h3");
    tasksTitle.className = "form-group-title";
    tasksTitle.textContent = "Stages";
    box.appendChild(tasksTitle);
    pipeline.tasks.forEach((task) => box.appendChild(engTaskRow(task)));
  }

  const traceTitle = document.createElement("h3");
  traceTitle.className = "form-group-title";
  traceTitle.textContent = "Acceptance criteria";
  box.appendChild(traceTitle);
  const trace = pipeline.trace || {};
  (trace.acceptance || []).forEach((entry) => {
    const row = document.createElement("div");
    row.className = "eng-trace-row";
    const criterion = document.createElement("p");
    criterion.className = "mission-goal";
    criterion.textContent = entry.criterion;
    const status = document.createElement("span");
    status.className = "mission-badge";
    status.textContent = traceStatusLabel(entry.status);
    row.append(criterion, status);
    if ((entry.sources || []).length) {
      engLine(row, `Evidence: ${entry.sources.join("; ")}`, "mission-card-meta");
    } else {
      engLine(row, "No evidence recorded yet.", "mission-card-meta");
    }
    box.appendChild(row);
  });

  const actions = document.createElement("div");
  actions.className = "form-actions";
  const branch = document.createElement("button");
  branch.type = "button";
  branch.className = "btn btn-quiet btn-small";
  branch.textContent = "Prepare branch";
  branch.addEventListener("click", () => void engineeringDelivery(id, "branch"));
  const deliver = document.createElement("button");
  deliver.type = "button";
  deliver.className = "btn btn-accent btn-small";
  deliver.textContent = "Commit the pipeline's files";
  deliver.disabled = pipeline.status !== "succeeded";
  deliver.addEventListener("click", () => void engineeringDelivery(id, "deliver"));
  const refresh = document.createElement("button");
  refresh.type = "button";
  refresh.className = "btn btn-quiet btn-small";
  refresh.textContent = "Refresh";
  refresh.addEventListener("click", () => void loadEngineering());
  actions.append(branch, deliver, refresh);
  box.appendChild(actions);
  if (pipeline.delivery) {
    engLine(
      box,
      `Delivered ${pipeline.delivery.commit || ""} on ${pipeline.delivery.branch || ""} with ${
        (pipeline.delivery.files || []).length
      } file(s).`,
      "mission-card-meta",
    );
  }
  if (pipeline.status === "succeeded" && !(pipeline.report || {}).filesWritten?.length) {
    engLine(
      box,
      "Delivery is unavailable because the pipeline wrote no files; the trace above says which criteria have evidence and which do not.",
      "mission-card-meta",
    );
  }
  if (!options || !options.quiet) scheduleEngineeringPoll();
}

async function startEngineeringPipeline() {
  const goal = $("engGoal").value.trim();
  const note = $("engNote");
  if (!goal) {
    note.textContent = "Describe the change first.";
    return;
  }
  const body = { goal };
  const autonomy = $("engPipelineAutonomy").value;
  if (autonomy) body.autonomy = Number(autonomy);
  $("engStart").disabled = true;
  const result = await api("/api/engineering/pipelines", {
    method: "POST",
    body: JSON.stringify(body),
  });
  $("engStart").disabled = false;
  if (!result.ok) {
    note.textContent = result.data.error || "The pipeline was refused.";
    return;
  }
  note.textContent = result.data.needsInput
    ? "The request needs one more detail before any agent starts."
    : "Pipeline started. Each stage is a real agent run; open Mission control for the step log.";
  $("engGoal").value = "";
  if (result.data.needsInput) {
    $("engQuestions").classList.remove("hidden");
    $("engQuestionList").replaceChildren();
    (result.data.pipeline.questions || []).forEach((question) => {
      const item = document.createElement("li");
      item.textContent = question;
      $("engQuestionList").appendChild(item);
    });
    state.engPipelineId = result.data.pipeline.id;
  } else {
    $("engQuestions").classList.add("hidden");
  }
  await loadEngineering();
  if (state.engPipelineId) await openEngineeringPipeline(state.engPipelineId, { quiet: true });
}

async function answerEngineeringQuestion() {
  const id = state.engPipelineId;
  const answer = $("engAnswer").value.trim();
  const note = $("engNote");
  if (!id) {
    note.textContent = "Start a pipeline first.";
    return;
  }
  if (answer.split(/\s+/).filter(Boolean).length < 3) {
    note.textContent = "Add the missing detail before the pipeline starts.";
    return;
  }
  const result = await api(`/api/engineering/pipelines/${id}/clarify`, {
    method: "POST",
    body: JSON.stringify({ answer }),
  });
  if (!result.ok) {
    note.textContent = result.data.error || "The answer was refused.";
    return;
  }
  if (result.data.needsInput) {
    note.textContent = "That was still not enough: the remaining questions are listed.";
    $("engQuestionList").replaceChildren();
    (result.data.questions || []).forEach((question) => {
      const item = document.createElement("li");
      item.textContent = question;
      $("engQuestionList").appendChild(item);
    });
    return;
  }
  $("engQuestions").classList.add("hidden");
  $("engAnswer").value = "";
  note.textContent = "Pipeline started from your answer.";
  await loadEngineering();
  await openEngineeringPipeline(id, { quiet: true });
}

async function saveEngineeringAutonomy() {
  const level = Number($("engAutonomyLevel").value);
  const result = await api("/api/engineering/settings", {
    method: "POST",
    body: JSON.stringify({ autonomy: level }),
  });
  if (!result.ok) {
    toast(result.data.error || "The autonomy level was refused.");
    return;
  }
  toast(`Autonomy: ${autonomyLabel(level)}.`);
  await loadEngineering();
}

async function engineeringEmergencyStop() {
  const result = await api("/api/engineering/stop", { method: "POST", body: "{}" });
  if (!result.ok) {
    toast(result.data.error || "The stop request failed.");
    return;
  }
  toast(
    `Stopped ${result.data.missionsCancelled || 0} mission(s) and ${result.data.runsStopped || 0} run(s).`,
  );
  await loadEngineering();
}

async function engineeringDelivery(id, kind) {
  const result = await api(`/api/engineering/pipelines/${id}/${kind}`, {
    method: "POST",
    body: JSON.stringify({ approve: true }),
  });
  if (!result.ok) {
    toast(result.data.error || "The git operation was refused.");
    return;
  }
  toast(
    kind === "branch" ? `Branch ${result.data.branch} created.` : "Committed the pipeline's files.",
  );
  await loadEngineering();
  await openEngineeringPipeline(id, { quiet: true });
}

async function runEngineeringChecks() {
  const box = $("engCheckResults");
  const result = await api("/api/engineering/checks", {
    method: "POST",
    body: JSON.stringify({ approve: true, pipeline: state.engPipelineId || "" }),
  });
  if (!result.ok) {
    toast(result.data.error || "The checks could not run.");
    return;
  }
  box.classList.remove("hidden");
  box.replaceChildren();
  const title = document.createElement("h2");
  title.className = "form-group-title";
  title.textContent = "Project checks";
  box.appendChild(title);
  const ran = result.data.ran || [];
  if (!ran.length) engLine(box, "No supported check command was found for this project.", "empty-note");
  ran.forEach((entry) => {
    const row = document.createElement("div");
    row.className = "eng-check";
    const head = document.createElement("div");
    head.className = "mission-card-head";
    const command = document.createElement("p");
    command.className = "mission-goal";
    command.textContent = entry.command;
    const badge = document.createElement("span");
    badge.className = "mission-badge";
    badge.textContent = entry.ok ? "passed" : entry.kind;
    head.append(command, badge);
    row.appendChild(head);
    engLine(row, `${entry.elapsedMs} ms`);
    if (!entry.ok) {
      engLine(row, entry.suggestion, "mission-card-meta");
      const output = document.createElement("pre");
      output.className = "eng-output";
      output.textContent = entry.summary || "";
      row.appendChild(output);
      const repair = document.createElement("button");
      repair.type = "button";
      repair.className = "btn btn-quiet btn-small";
      repair.textContent = "Start a repair pipeline for this";
      repair.addEventListener("click", () => void startEngineeringRepair(entry));
      row.appendChild(repair);
    }
    box.appendChild(row);
  });
  (result.data.skipped || []).forEach((entry) =>
    engLine(box, `Skipped: ${entry}`, "mission-card-meta muted"),
  );
}

async function startEngineeringRepair(entry) {
  const result = await api("/api/engineering/repair", {
    method: "POST",
    body: JSON.stringify({ problem: `${entry.command} failed: ${entry.summary || entry.kind}` }),
  });
  if (!result.ok) {
    toast(result.data.error || "The repair pipeline was refused.");
    return;
  }
  toast("Repair pipeline started: diagnose, fix, prove, review.");
  state.engPipelineId = result.data.pipeline.id;
  await loadEngineering();
  await openEngineeringPipeline(state.engPipelineId, { quiet: true });
}

/* ------------------------------------------------------------------ */
/* self-improvement: measured learning, proposals and experiments      */
/* ------------------------------------------------------------------ */

function improveRate(value) {
  if (value === null || value === undefined || Number.isNaN(Number(value))) return "not measured";
  return `${Number(value)}%`;
}

function improveRiskLabel(band) {
  switch (band) {
    case "high":
      return "High risk";
    case "medium":
      return "Medium risk";
    case "low":
      return "Low risk";
    default:
      return "Unknown";
  }
}

function improveVerdictLabel(verdict) {
  switch (verdict) {
    case "variant":
      return "Variant better on this sample";
    case "baseline":
      return "Baseline better on this sample";
    case "tie":
      return "No measurable difference";
    case "inconclusive":
      return "Inconclusive";
    case "neither":
      return "Both arms failed";
    default:
      return verdict ? String(verdict) : "Not completed";
  }
}

function improveConfidence(confidence) {
  if (confidence === null || confidence === undefined) return "confidence unknown";
  const value = Number(confidence);
  if (!Number.isFinite(value)) return "confidence unknown";
  return `${Math.round(value * 100)}% confidence`;
}

function improveWired() {
  if (!state.improve) {
    state.improve = { wired: false, settings: null, report: null, proposals: [], experiments: [] };
  }
  return state.improve;
}

function improveLine(parent, text, className) {
  return engLine(parent, text, className);
}

function improveTable(box, columns, rows) {
  box.replaceChildren();
  if (!rows.length) {
    improveLine(box, "No recorded rows yet.", "empty-note");
    return;
  }
  const table = document.createElement("table");
  table.className = "data-table";
  const head = document.createElement("thead");
  const headRow = document.createElement("tr");
  columns.forEach((column) => {
    const cell = document.createElement("th");
    cell.textContent = column;
    headRow.appendChild(cell);
  });
  head.appendChild(headRow);
  table.appendChild(head);
  const body = document.createElement("tbody");
  rows.forEach((row) => {
    const tr = document.createElement("tr");
    row.forEach((value) => {
      const cell = document.createElement("td");
      cell.textContent = String(value ?? "—");
      tr.appendChild(cell);
    });
    body.appendChild(tr);
  });
  table.appendChild(body);
  box.appendChild(table);
}

function wireImproveForm() {
  const improve = improveWired();
  if (improve.wired) return;
  improve.wired = true;
  $("improveSave").addEventListener("click", () => void saveImproveSettings());
  $("improveScan").addEventListener("click", () => void scanImprovements());
  $("improveStop").addEventListener("click", () => void improveEmergencyStop());
  $("improvePurge").addEventListener("click", () => void purgeKnowledge());
  $("improvePreferenceSave").addEventListener("click", () => void savePreference());
  $("improveSearchForm").addEventListener("submit", (event) => {
    event.preventDefault();
    void searchKnowledge();
  });
  $("improveExperimentForm").addEventListener("submit", (event) => {
    event.preventDefault();
    void startExperiment();
  });
  $("improveExperimentsRefresh").addEventListener("click", () => void loadImprove());
  $("improvePredictForm").addEventListener("submit", (event) => {
    event.preventDefault();
    void assessRisk();
  });
}

async function loadImprove() {
  wireImproveForm();
  improveWired();
  const settings = await api("/api/improve/settings");
  if (settings.ok) renderImproveSettings(settings.data.settings);
  const report = await api("/api/improve/report");
  if (report.ok) renderImproveReport(report.data);
  else {
    const box = $("improveQuality");
    box.replaceChildren();
    improveLine(box, report.data.error || "The report could not be read.", "empty-note");
  }
  const proposals = await api("/api/improve/proposals");
  if (proposals.ok) {
    state.improve.proposals = proposals.data.proposals || [];
    renderProposals();
  }
  const experiments = await api("/api/improve/experiments");
  if (experiments.ok) {
    state.improve.experiments = experiments.data.experiments || [];
    renderExperiments();
  }
}

function renderImproveSettings(settings) {
  if (!settings) return;
  state.improve.settings = settings;
  $("improveEnabled").checked = !!settings.enabled;
  $("improveAutonomy").value = String(settings.autonomy);
  $("improveRetention").value = String(settings.retentionDays);
  $("improveBudget").value = String(settings.budgetTokens);
  $("improveStoreGoals").checked = !!settings.storeGoals;
  $("improvePriority").value = settings.priority || "balanced";
}

function renderImproveReport(report) {
  state.improve.report = report;
  const quality = report.quality || {};
  const box = $("improveQuality");
  box.replaceChildren();
  const tiles = [
    ["Mission success", improveRate(quality.missionSuccessRate), `${quality.missionsSucceeded || 0}/${quality.missions || 0} in ${quality.windowDays} days`],
    ["Task success", improveRate(quality.taskSuccessRate), `${quality.tasksDone || 0}/${quality.tasks || 0}`],
    ["First attempt", improveRate(quality.firstAttemptRate), "done tasks that needed no retry"],
    ["Recovery after retry", improveRate(quality.recoveryRate), `${quality.retries || 0} retried task(s)`],
    ["Review rejections", improveRate(quality.reviewRejectionRate), "review stages that failed"],
    ["Tokens", String(quality.tokens || 0), "reported by runs in the window"],
    ["Lessons", String((report.experiences || {}).total || 0), `${(report.experiences || {}).validated || 0} validated, ${(report.experiences || {}).unvalidated || 0} unvalidated`],
    ["Proposals", String((report.proposals || {}).proposed || 0), `${(report.proposals || {}).inProgress || 0} in progress`],
  ];
  tiles.forEach(([label, value, note]) => {
    const tile = document.createElement("div");
    tile.className = "eng-metric";
    const big = document.createElement("strong");
    big.textContent = value;
    const name = document.createElement("span");
    name.textContent = label;
    const detail = document.createElement("small");
    detail.textContent = note;
    tile.append(big, name, detail);
    box.appendChild(tile);
  });
  const unavailable = $("improveUnavailable");
  unavailable.replaceChildren();
  (report.unavailable || []).forEach((entry) => {
    const item = document.createElement("li");
    item.className = "muted";
    item.textContent = `Unavailable: ${entry}`;
    unavailable.appendChild(item);
  });

  improveTable(
    $("improveAgents"),
    ["Role", "Tasks", "Success", "First attempt", "Retry rate", "Recovery", "Avg time", "Tokens"],
    (report.agents || []).map((agent) => [
      agent.role,
      agent.total,
      improveRate(agent.successRate),
      agent.done
        ? improveRate(Math.round(((agent.done - agent.retried) / agent.done) * 1000) / 10)
        : "not measured",
      improveRate(agent.retryRate),
      improveRate(agent.recoveryRate),
      agent.avgDurationSeconds === null ? "not measured" : `${agent.avgDurationSeconds}s`,
      agent.tokens,
    ]),
  );

  improveTable(
    $("improveModels"),
    ["Model", "Runs", "Success", "Avg tokens", "Avg time", "Est. cost/run"],
    (report.models || []).map((model) => [
      model.model,
      model.runs,
      improveRate(model.successRate),
      model.avgTokens ?? "not reported",
      model.avgDurationSeconds === null ? "not measured" : `${model.avgDurationSeconds}s`,
      model.estimatedCostPerRunUsd === null ? "price unavailable" : `$${model.estimatedCostPerRunUsd}`,
    ]),
  );

  improveTable(
    $("improveModelAdvice"),
    ["Model", "Runs", "Success", "Avg time", "Est. cost/run", "Why"],
    (report.modelAdvice || []).map((row) => [
      row.model,
      row.runs,
      improveRate(row.successRate),
      row.avgDurationSeconds === null ? "not measured" : `${row.avgDurationSeconds}s`,
      row.estimatedCostPerRunUsd === null ? "price unavailable" : `$${row.estimatedCostPerRunUsd}`,
      row.reason,
    ]),
  );

  const workflow = report.workflow || {};
  const workflowBox = $("improveWorkflow");
  workflowBox.replaceChildren();
  improveLine(
    workflowBox,
    `${workflow.missions || 0} mission(s), ${workflow.tasks || 0} task(s), ${workflow.avgTasksPerMission || 0} task(s) per mission on average. ${workflow.verifiedMissions || 0} mission(s) recorded a command or verifier check.`,
    "mission-goal",
  );
  improveLine(
    workflowBox,
    `Retried tasks: ${workflow.retriedTasks || 0}. Repeated file reads: ${workflow.repeatedReads || 0}. ` +
      ((workflow.duplicateCommands || []).length
        ? `Repeated commands: ${workflow.duplicateCommands
            .map((entry) => `${entry.command} ×${entry.count}`)
            .join(", ")}.`
        : "No command was run twice in the window."),
    "mission-card-meta",
  );
  const workflowNotes = $("improveWorkflowNotes");
  workflowNotes.replaceChildren();
  (workflow.recommendations || []).forEach((entry) => {
    const item = document.createElement("li");
    item.textContent = `${entry.finding} — ${entry.suggestion} (${entry.evidence})`;
    workflowNotes.appendChild(item);
  });

  const failures = $("improveFailures");
  failures.replaceChildren();
  if (!(report.failures || []).length) {
    improveLine(failures, "No failed task errors were recorded in the window.", "empty-note");
  }
  (report.failures || []).forEach((failure) => {
    improveLine(failures, `${failure.count}× ${failure.error}`, "mission-card-meta");
  });

  const maintenance = report.maintenance || {};
  const maintenanceBox = $("improveMaintenance");
  maintenanceBox.replaceChildren();
  improveLine(
    maintenanceBox,
    `Branch ${maintenance.branch || "(not a git repository)"}${
      maintenance.dirty ? " with uncommitted changes" : ""
    }. ${maintenance.sourceFiles || 0} source, ${maintenance.testFiles || 0} test, ${
      maintenance.docFiles || 0
    } documentation file(s). Declared dependencies: ${maintenance.declaredDependencies || 0}.`,
    "mission-goal",
  );
  improveLine(
    maintenanceBox,
    maintenance.lastCheck
      ? `Last check: ${maintenance.lastCheck.status} — ${
          maintenance.lastCheck.summary || maintenance.lastCheck.kind
        }.`
      : "No project check has been recorded yet.",
    "mission-card-meta",
  );
  improveLine(
    maintenanceBox,
    `${maintenance.openProposals || 0} open proposal(s), ${
      maintenance.expiredExperiences || 0
    } expired lesson(s) waiting for cleanup.`,
    "mission-card-meta",
  );
  const maintenanceNotes = $("improveMaintenanceNotes");
  maintenanceNotes.replaceChildren();
  (report.unavailable || [])
    .filter((entry) => /dependenc|vulnerab|dead-code|coverage/i.test(entry))
    .forEach((entry) => {
      const item = document.createElement("li");
      item.className = "muted";
      item.textContent = entry;
      maintenanceNotes.appendChild(item);
    });

  const events = $("improveEvents");
  events.replaceChildren();
  if (!(report.events || []).length) {
    improveLine(events, "No governance events recorded yet.", "empty-note");
  }
  (report.events || []).forEach((entry) => {
    improveLine(
      events,
      `${entry.kind} — ${entry.subject || "self-improvement"}: ${entry.detail || ""}`,
      "mission-card-meta",
    );
  });
}

function renderProposals() {
  const box = $("improveProposals");
  box.replaceChildren();
  const proposals = state.improve.proposals || [];
  if (!proposals.length) {
    improveLine(
      box,
      "No proposals yet. Scan the workspace: duplicate definitions, oversized files, documentation that names missing paths and a missing test suite are deterministic findings.",
      "empty-note",
    );
    return;
  }
  proposals.forEach((proposal) => {
    const card = document.createElement("article");
    card.className = "mission-card";
    const head = document.createElement("div");
    head.className = "mission-card-head";
    const title = document.createElement("p");
    title.className = "mission-goal";
    title.textContent = proposal.title;
    const badge = document.createElement("span");
    badge.className = "mission-badge";
    badge.textContent = `${proposal.status} · P${proposal.priority}`;
    head.append(title, badge);
    card.appendChild(head);
    improveLine(card, proposal.problem, "mission-card-meta");
    if ((proposal.evidence || []).length) {
      const list = document.createElement("ul");
      list.className = "eng-notes";
      proposal.evidence.slice(0, 6).forEach((entry) => {
        const item = document.createElement("li");
        item.textContent = entry;
        list.appendChild(item);
      });
      card.appendChild(list);
    }
    improveLine(card, `Benefit: ${proposal.benefit}`, "mission-card-meta");
    improveLine(card, `Risk: ${proposal.risk}`, "mission-card-meta");
    improveLine(card, `Testing: ${proposal.testing}`, "mission-card-meta");
    improveLine(card, `Rollback: ${proposal.rollback}`, "mission-card-meta");
    if ((proposal.files || []).length) {
      improveLine(card, `Files: ${proposal.files.join(", ")}`, "mission-card-meta muted");
    }
    const actions = document.createElement("div");
    actions.className = "form-actions";
    if (proposal.status === "proposed") {
      const approve = document.createElement("button");
      approve.type = "button";
      approve.className = "btn btn-accent btn-small";
      approve.textContent = "Approve and start pipeline";
      approve.addEventListener("click", () => void approveProposal(proposal));
      const reject = document.createElement("button");
      reject.type = "button";
      reject.className = "btn btn-quiet btn-small";
      reject.textContent = "Reject";
      reject.addEventListener("click", () => void rejectProposal(proposal));
      actions.append(approve, reject);
    }
    if (proposal.pipeline && proposal.status === "in-progress") {
      const status = document.createElement("span");
      status.className = "mission-card-meta";
      status.textContent = `Pipeline ${proposal.pipeline} — review its diff in Engineering.`;
      actions.appendChild(status);
      const rollback = document.createElement("button");
      rollback.type = "button";
      rollback.className = "btn btn-quiet btn-small danger";
      rollback.textContent = "Roll back delivered commit";
      rollback.addEventListener("click", () => void rollbackProposal(proposal));
      actions.appendChild(rollback);
    }
    if (proposal.rollbackCommit) {
      improveLine(card, `Rolled back by commit ${proposal.rollbackCommit}.`, "mission-card-meta");
    }
    card.appendChild(actions);
    box.appendChild(card);
  });
}

function renderExperiments() {
  const box = $("improveExperiments");
  box.replaceChildren();
  const experiments = state.improve.experiments || [];
  if (!experiments.length) {
    improveLine(box, "No experiments yet. Both arms are read-only missions over the same goal.", "empty-note");
    return;
  }
  experiments.forEach((experiment) => {
    const card = document.createElement("article");
    card.className = "mission-card";
    const head = document.createElement("div");
    head.className = "mission-card-head";
    const title = document.createElement("p");
    title.className = "mission-goal";
    title.textContent = experiment.name;
    const badge = document.createElement("span");
    badge.className = "mission-badge";
    badge.textContent = experiment.status;
    head.append(title, badge);
    card.appendChild(head);
    improveLine(card, experiment.goal, "mission-card-meta");
    if (experiment.verdict && experiment.verdict.verdict) {
      improveLine(
        card,
        `${improveVerdictLabel(experiment.verdict.verdict)} — ${experiment.verdict.reason || ""}`,
        "mission-goal",
      );
      const deltas = experiment.verdict.deltas || {};
      improveLine(
        card,
        `Tokens ${deltas.tokens >= 0 ? "+" : ""}${deltas.tokens ?? 0}, time ${
          deltas.elapsedSeconds >= 0 ? "+" : ""
        }${deltas.elapsedSeconds ?? 0}s, tasks ${deltas.tasks >= 0 ? "+" : ""}${deltas.tasks ?? 0}. ${
          experiment.verdict.caveat || ""
        }`,
        "mission-card-meta",
      );
    } else {
      improveLine(card, "Both arms run read-only; complete the experiment when both finish.", "mission-card-meta");
    }
    const actions = document.createElement("div");
    actions.className = "form-actions";
    if (experiment.status !== "completed") {
      const complete = document.createElement("button");
      complete.type = "button";
      complete.className = "btn btn-quiet btn-small";
      complete.textContent = "Complete and compare";
      complete.addEventListener("click", () => void completeExperiment(experiment));
      actions.appendChild(complete);
    }
    card.appendChild(actions);
    box.appendChild(card);
  });
}

async function saveImproveSettings() {
  const body = {
    enabled: $("improveEnabled").checked,
    autonomy: Number($("improveAutonomy").value),
    retentionDays: Number($("improveRetention").value),
    budgetTokens: Number($("improveBudget").value),
    storeGoals: $("improveStoreGoals").checked,
    priority: $("improvePriority").value,
  };
  const result = await api("/api/improve/settings", { method: "POST", body: JSON.stringify(body) });
  if (!result.ok) {
    toast(result.data.error || "The settings were refused.");
    return;
  }
  $("improveNote").textContent =
    "Saved. These controls cannot change permissions, credential storage or approval requirements.";
  toast("Self-improvement settings saved.");
  await loadImprove();
}

async function scanImprovements() {
  const result = await api("/api/improve/scan", { method: "POST", body: "{}" });
  if (!result.ok) {
    toast(result.data.error || "The scan was refused.");
    return;
  }
  toast(`${result.data.created} new proposal(s); ${result.data.alreadyOpen} already open.`);
  await loadImprove();
}

async function approveProposal(proposal) {
  const result = await api(`/api/improve/proposals/${proposal.id}/approve`, {
    method: "POST",
    body: "{}",
  });
  if (!result.ok) {
    toast(result.data.error || "The proposal was refused.");
    return;
  }
  toast(
    result.data.needsInput
      ? "The pipeline needs one more detail; open Engineering to answer it."
      : "Pipeline started on an isolated branch. Review its diff before delivering.",
  );
  await loadImprove();
}

async function rejectProposal(proposal) {
  const result = await api(`/api/improve/proposals/${proposal.id}/reject`, {
    method: "POST",
    body: JSON.stringify({ reason: "rejected from the dashboard" }),
  });
  if (!result.ok) {
    toast(result.data.error || "The proposal could not be rejected.");
    return;
  }
  toast("Proposal rejected; no code was touched.");
  await loadImprove();
}

async function rollbackProposal(proposal) {
  const result = await api(`/api/improve/proposals/${proposal.id}/rollback`, {
    method: "POST",
    body: JSON.stringify({ approve: true }),
  });
  if (!result.ok) {
    toast(result.data.error || "The rollback was refused.");
    return;
  }
  toast(`Reverted ${result.data.reverted} as ${result.data.revertCommit}.`);
  await loadImprove();
}

async function startExperiment() {
  const goal = $("improveExperimentGoal").value.trim();
  if (!goal) return;
  const result = await api("/api/improve/experiments", {
    method: "POST",
    body: JSON.stringify({ goal }),
  });
  if (!result.ok) {
    toast(result.data.error || "The experiment was refused.");
    return;
  }
  $("improveExperimentGoal").value = "";
  toast("Two read-only missions started; complete the experiment when both finish.");
  await loadImprove();
}

async function completeExperiment(experiment) {
  const result = await api(`/api/improve/experiments/${experiment.id}/complete`, {
    method: "POST",
    body: "{}",
  });
  if (!result.ok) {
    toast(result.data.error || "The experiment is not ready to compare.");
    return;
  }
  toast(improveVerdictLabel((result.data.experiment.verdict || {}).verdict));
  await loadImprove();
}

async function searchKnowledge() {
  const query = $("improveQuery").value.trim();
  const box = $("improveKnowledge");
  const result = await api(`/api/improve/experiences?q=${encodeURIComponent(query)}&limit=20`);
  box.replaceChildren();
  if (!result.ok) {
    improveLine(box, result.data.error || "The lessons could not be read.", "empty-note");
    return;
  }
  const lessons = result.data.experiences || [];
  if (!lessons.length) {
    improveLine(
      box,
      "No validated lesson matches this workspace. A lesson appears only after a mission finishes with evidence, or when you record a preference.",
      "empty-note",
    );
    return;
  }
  lessons.forEach((lesson) => {
    const card = document.createElement("article");
    card.className = "mission-card";
    const head = document.createElement("div");
    head.className = "mission-card-head";
    const title = document.createElement("p");
    title.className = "mission-goal";
    title.textContent = lesson.title;
    const badge = document.createElement("span");
    badge.className = "mission-badge";
    badge.textContent = `${lesson.kind} · ${improveConfidence(lesson.confidence)} · used ${lesson.uses}×`;
    head.append(title, badge);
    card.appendChild(head);
    improveLine(card, lesson.detail, "mission-card-meta");
    improveLine(card, lesson.evidence, "mission-card-meta muted");
    const forget = document.createElement("button");
    forget.type = "button";
    forget.className = "btn btn-quiet btn-small";
    forget.textContent = "Forget this";
    forget.addEventListener("click", () => void forgetLesson(lesson));
    card.appendChild(forget);
    box.appendChild(card);
  });
}

async function forgetLesson(lesson) {
  const result = await api(`/api/improve/experiences/${lesson.id}`, { method: "DELETE" });
  if (!result.ok) {
    toast(result.data.error || "The lesson could not be removed.");
    return;
  }
  toast("Lesson removed.");
  await searchKnowledge();
}

async function savePreference() {
  const text = $("improvePreference").value.trim();
  if (!text) return;
  const result = await api("/api/improve/experiences", {
    method: "POST",
    body: JSON.stringify({ text }),
  });
  if (!result.ok) {
    toast(result.data.error || "The preference was refused.");
    return;
  }
  $("improvePreference").value = "";
  toast("Preference recorded for this workspace.");
  await loadImprove();
}

async function purgeKnowledge() {
  const result = await api("/api/improve/purge", { method: "POST", body: "{}" });
  if (!result.ok) {
    toast(result.data.error || "Cleanup failed.");
    return;
  }
  toast(`${result.data.removed} expired lesson(s) removed.`);
  await loadImprove();
}

async function assessRisk() {
  const goal = $("improvePredictGoal").value.trim();
  if (!goal) return;
  const box = $("improvePredictResult");
  const result = await api("/api/improve/predict", {
    method: "POST",
    body: JSON.stringify({ goal }),
  });
  box.replaceChildren();
  if (!result.ok) {
    improveLine(box, result.data.error || "The assessment was refused.", "empty-note");
    return;
  }
  const risk = result.data.risk || {};
  improveLine(box, `${improveRiskLabel(risk.band)} — score ${risk.score}`, "mission-goal");
  improveLine(box, risk.label || "", "mission-card-meta");
  (risk.evidence || []).forEach((entry) => improveLine(box, `• ${entry}`, "mission-card-meta"));
  if (!(risk.evidence || []).length) {
    improveLine(box, "No recorded failure or gap supports a higher score.", "mission-card-meta");
  }
}

async function improveEmergencyStop() {
  const result = await api("/api/improve/stop", { method: "POST", body: "{}" });
  if (!result.ok) {
    toast(result.data.error || "The stop request failed.");
    return;
  }
  toast(
    `Stopped ${result.data.missionsCancelled || 0} mission(s) and ${result.data.runsStopped || 0} run(s).`,
  );
  await loadImprove();
}

/* ------------------------------------------------------------------ */
/* software quality: measured gates, evidence and isolated faults      */
/* ------------------------------------------------------------------ */

function qualityWired() {
  if (!state.quality) {
    state.quality = { wired: false, report: null };
  }
  return state.quality;
}

function qualityLine(parent, text, className) {
  return engLine(parent, text, className);
}

function qualityTable(box, columns, rows) {
  box.replaceChildren();
  if (!rows.length) {
    qualityLine(box, "Nothing recorded yet.", "empty-note");
    return;
  }
  const table = document.createElement("table");
  table.className = "data-table";
  const head = document.createElement("thead");
  const headRow = document.createElement("tr");
  columns.forEach((column) => {
    const cell = document.createElement("th");
    cell.textContent = column;
    headRow.appendChild(cell);
  });
  head.appendChild(headRow);
  table.appendChild(head);
  const body = document.createElement("tbody");
  rows.forEach((row) => {
    const tr = document.createElement("tr");
    row.forEach((value) => {
      const cell = document.createElement("td");
      cell.textContent = String(value ?? "—");
      tr.appendChild(cell);
    });
    body.appendChild(tr);
  });
  table.appendChild(body);
  box.appendChild(table);
}

function qualityTiles(box, tiles) {
  box.replaceChildren();
  tiles.forEach(([label, value, note]) => {
    const tile = document.createElement("div");
    tile.className = "eng-metric";
    const big = document.createElement("strong");
    big.textContent = value;
    const name = document.createElement("span");
    name.textContent = label;
    const detail = document.createElement("small");
    detail.textContent = note;
    tile.append(big, name, detail);
    box.appendChild(tile);
  });
}

function wireQualityForm() {
  const quality = qualityWired();
  if (quality.wired) return;
  quality.wired = true;
  $("qualityAssess").addEventListener("click", () => void loadQuality());
  $("qualityRefresh").addEventListener("click", () => void loadQuality());
  $("qualityBenchmarks").addEventListener("click", () => void runQualityBenchmarks());
  $("qualityBaseline").addEventListener("click", () => void recordQualityBaseline());
  $("qualityFaultRun").addEventListener("click", () => void runQualityFault());
  $("qualityIntegrityRun").addEventListener("click", () => void verifyQualityIntegrity());
  $("qualityPolicySave").addEventListener("click", () => void saveQualityPolicy());
}

async function loadQuality() {
  wireQualityForm();
  const gate = $("qualityGate").value;
  const assessment = await api(`/api/quality/assess?gate=${encodeURIComponent(gate)}`);
  if (!assessment.ok) {
    qualityTiles($("qualitySummary"), [["Assessment", "unavailable", assessment.data.error || "refused"]]);
    return;
  }
  renderQualityAssessment(assessment.data.assessment);
  const report = await api("/api/quality/report");
  if (report.ok) {
    renderQualityReport(report.data);
  }
}

function renderQualityAssessment(value) {
  if (!value) return;
  state.quality.report = value;
  qualityTiles($("qualitySummary"), [
    ["Gate", value.gate, value.status],
    ["Project index", value.health.score, value.health.label],
    ["Confirmed", value.metrics.findings.confirmed, "facts in the source"],
    ["Potential", value.metrics.findings.potential, "known risky shape"],
    ["Heuristic", value.metrics.findings.heuristic, "read before acting"],
    ["Tests", value.metrics.testFiles, "test files"],
    ["Last check", value.metrics.lastCheck.status || "none", value.metrics.lastCheck.kind || "no check recorded"],
    ["Dependencies", value.metrics.dependencies, "from lockfiles and manifests"],
  ]);
  qualityTable(
    $("qualityRules"),
    ["Rule", "Expected", "Measured", "Result"],
    (value.rules || []).map((rule) => [rule.rule, rule.expected, rule.actual, rule.passed ? "pass" : "FAIL"]),
  );
  $("qualityHealthNote").textContent = value.health.formula;
  qualityTiles($("qualityFindingCounts"), [
    ["Confirmed", value.metrics.findings.confirmed, "import cycles, unresolved relative imports"],
    ["Potential", value.metrics.findings.potential, "secrets are listed without their value"],
    ["Heuristic", value.metrics.findings.heuristic, "patterns worth reading"],
    ["File coverage", value.metrics.fileCoveragePercent === null ? "not measured" : `${value.metrics.fileCoveragePercent}%`, "test edges or inline tests, not line coverage"],
  ]);
  qualityTable(
    $("qualityFindings"),
    ["Class", "Kind", "Path", "Line", "Finding"],
    (value.findings || []).map((finding) => [finding.class, finding.kind, finding.path, finding.line, finding.title]),
  );

  const reliability = value.reliability || {};
  const reliabilityBox = $("qualityReliability");
  reliabilityBox.replaceChildren();
  qualityLine(reliabilityBox, `${reliability.missionsWindow || 0} mission(s) in the last ${reliability.missionsWindowDays || 7} days; ${reliability.failedTasks || 0} failed task(s), ${reliability.cancelledTasks || 0} cancelled.`, "mission-goal");
  qualityLine(reliabilityBox, `${reliability.openCircuits || 0} of ${reliability.trackedCircuits || 0} provider circuit(s) open.`, "mission-card-meta");
  (reliability.circuits || []).slice(0, 6).forEach((circuit) => {
    qualityLine(reliabilityBox, `${circuit.model}: ${circuit.state}, ${circuit.consecutiveFailures} consecutive failure(s), ${circuit.opens} open(s)`, "mission-card-meta");
  });

  const supply = value.supplyChain || {};
  const supplyBox = $("qualitySupply");
  supplyBox.replaceChildren();
  qualityLine(supplyBox, `${(supply.packages || []).length} package record(s) across ${(supply.ecosystems || []).join(", ") || "no ecosystem"}; lockfiles: ${(supply.lockfiles || []).join(", ") || "none"}.`, "mission-goal");
  qualityLine(supplyBox, `Licences: ${supply.licenses && supply.licenses.available ? "available" : "unavailable — NOASSERTION"}. Vulnerabilities: ${supply.vulnerabilities && supply.vulnerabilities.available ? supply.vulnerabilities.count : "unavailable"}.`, "mission-card-meta");
  qualityTable($("qualityDuplicateVersions"), ["Ecosystem", "Package", "Versions"], (supply.duplicateVersions || []).map((entry) => [entry.ecosystem, entry.name, (entry.versions || []).join(", ")]));
}

function renderQualityReport(report) {
  qualityTable(
    $("qualityTrend"),
    ["When", "Gate", "Status", "Index", "Confirmed", "Potential", "Heuristic"],
    (report.trend || []).map((row) => [
      new Date(row.evaluatedAt * 1000).toLocaleString(),
      row.gate,
      row.status,
      row.score === null ? "not scored" : row.score,
      row.confirmed,
      row.potential,
      row.heuristic,
    ]),
  );
  qualityTable(
    $("qualityPolicies"),
    ["Gate", "Confirmed", "Potential", "Heuristic", "Cycles", "Tests", "Check", "Docs", "Custom"],
    (report.gates || []).map((entry) => [
      entry.gate,
      entry.policy.max_confirmed,
      entry.policy.max_potential,
      entry.policy.max_heuristic,
      entry.policy.max_cycles,
      entry.policy.require_tests ? "yes" : "no",
      entry.policy.require_check_pass ? "yes" : "no",
      entry.policy.require_docs ? "yes" : "no",
      entry.policy.customised ? "project policy" : "default",
    ]),
  );
  qualityTable(
    $("qualityAudit"),
    ["When", "Action", "Detail"],
    (report.audit || []).map((entry) => [new Date(entry.at * 1000).toLocaleString(), entry.action, entry.detail]),
  );
  if (report.integrity) renderQualityIntegrity(report.integrity);
  void loadQualityBaselines();
}

async function loadQualityBaselines() {
  const result = await api("/api/quality/baselines");
  if (!result.ok) return;
  qualityTable(
    $("qualityBaselines"),
    ["Baseline", "When", "Commit", "Branch", "Compare"],
    (result.data.baselines || []).map((row) => [row.id, new Date(row.createdAt * 1000).toLocaleString(), row.commit, row.branch, "select to compare"]),
  );
  const select = document.createElement("select");
  select.id = "qualityBaselinePick";
  select.className = "eng-inline-field";
  (result.data.baselines || []).forEach((row) => {
    const option = document.createElement("option");
    option.value = row.id;
    option.textContent = row.id;
    select.appendChild(option);
  });
  if (select.options.length) {
    const compare = document.createElement("button");
    compare.type = "button";
    compare.className = "btn btn-quiet btn-small";
    compare.textContent = "Compare against selected baseline";
    compare.addEventListener("click", () => void compareQualityBaseline(select.value));
    $("qualityBaselines").appendChild(select);
    $("qualityBaselines").appendChild(compare);
  }
}

async function recordQualityBaseline() {
  const result = await api("/api/quality/baseline", { method: "POST", body: JSON.stringify({ label: "" }) });
  if (!result.ok) {
    toast(result.data.error || "The baseline was refused.");
    return;
  }
  toast(`Baseline ${result.data.baseline} recorded.`);
  await loadQualityBaselines();
}

async function compareQualityBaseline(baseline) {
  const result = await api(`/api/quality/compare?baseline=${encodeURIComponent(baseline)}`);
  const box = $("qualityComparison");
  box.replaceChildren();
  if (!result.ok) {
    qualityLine(box, result.data.error || "The comparison was refused.", "empty-note");
    return;
  }
  const comparison = result.data.comparison;
  qualityLine(box, `Verdict: ${comparison.verdict} against ${comparison.baseline} (${comparison.baselineCommit}).`, "mission-goal");
  (comparison.deltas || []).forEach((delta) => {
    qualityLine(box, `${delta.metric}: ${delta.baseline} → ${delta.current} (${delta.delta >= 0 ? "+" : ""}${delta.delta})`, "mission-card-meta");
  });
  (comparison.regressions || []).forEach((entry) => {
    qualityLine(box, `Regression: ${entry.description} [${entry.severity}] — ${entry.evidence}`, "mission-card-meta");
  });
}

async function runQualityBenchmarks() {
  const result = await api("/api/quality/benchmarks");
  if (!result.ok) {
    toast(result.data.error || "Benchmarks failed.");
    return;
  }
  qualityTable(
    $("qualityBenchResults"),
    ["Benchmark", "Iterations", "Median ms", "Ops/sec"],
    (result.data.benchmarks.benchmarks || []).map((row) => [row.name, row.iterations, row.medianMs, Math.round(row.opsPerSecond)]),
  );
  qualityLine($("qualityBenchResults"), result.data.benchmarks.environment, "muted");
}

async function runQualityFault() {
  const scenario = $("qualityFault").value;
  const result = await api("/api/quality/fault-test", { method: "POST", body: JSON.stringify({ scenario }) });
  const box = $("qualityFaultResult");
  box.replaceChildren();
  if (!result.ok) {
    qualityLine(box, result.data.error || "The scenario was refused.", "empty-note");
    return;
  }
  const outcome = result.data.result;
  qualityLine(box, `${outcome.scenario}: ${outcome.recovered ? "recovered" : "FAILED"} — ${outcome.isolatedBecause}`, "mission-goal");
  (outcome.assertions || []).forEach((assertion) => {
    qualityLine(box, `${assertion.passed ? "pass" : "FAIL"} — ${assertion.assertion}: ${assertion.evidence}`, "mission-card-meta");
  });
}

async function verifyQualityIntegrity() {
  const result = await api("/api/quality/integrity");
  if (!result.ok) {
    toast(result.data.error || "Integrity check failed.");
    return;
  }
  renderQualityIntegrity(result.data.integrity);
}

function renderQualityIntegrity(integrity) {
  const box = $("qualityIntegrity");
  box.replaceChildren();
  qualityLine(box, integrity.ok ? "Integrity checks passed." : "Integrity check failed.", "mission-goal");
  (integrity.checks || []).forEach((check) => {
    qualityLine(box, `${check.passed ? "pass" : "FAIL"} — ${check.check}: ${check.evidence}`, "mission-card-meta");
  });
}

async function saveQualityPolicy() {
  const gate = $("qualityGate").value;
  if (!$("qualityApprove").checked) {
    toast("Tick the approval box: gate policies are not changed silently.");
    return;
  }
  const body = {
    gate,
    approve: true,
    maxConfirmed: Number($("qualityMaxConfirmed").value),
    maxPotential: Number($("qualityMaxPotential").value),
    maxHeuristic: Number($("qualityMaxHeuristic").value),
    maxCycles: Number($("qualityMaxCycles").value),
    requireTests: $("qualityRequireTests").checked,
    requireCheckPass: $("qualityRequireCheck").checked,
  };
  const result = await api("/api/quality/policy", { method: "POST", body: JSON.stringify(body) });
  if (!result.ok) {
    toast(result.data.error || "The policy was refused.");
    return;
  }
  toast(result.data.looserThanDefault ? "Policy saved — this gate is looser than the shipped default." : "Policy saved for this gate.");
  await loadQuality();
}



/* ---- performance: measured resources, benchmarks and profiles ---- */
function perfNumber(value, digits = 1, suffix = "") {
  return Number.isFinite(value) ? `${value.toFixed(digits)}${suffix}` : "unavailable";
}

function perfBytes(value) {
  return Number.isFinite(value) ? formatBytes(value) : "unavailable";
}

function perfTable(target, headers, rows, empty) {
  const box = $(target);
  if (!box) return;
  box.replaceChildren();
  const table = document.createElement("table");
  const head = document.createElement("thead");
  const headRow = document.createElement("tr");
  headers.forEach((label) => {
    const th = document.createElement("th");
    th.textContent = label;
    headRow.appendChild(th);
  });
  head.appendChild(headRow);
  table.appendChild(head);
  const body = document.createElement("tbody");
  if (!rows.length) {
    const row = document.createElement("tr");
    const cell = document.createElement("td");
    cell.colSpan = headers.length;
    cell.className = "muted";
    cell.textContent = empty;
    row.appendChild(cell);
    body.appendChild(row);
  } else {
    rows.forEach((cells) => {
      const row = document.createElement("tr");
      cells.forEach((value) => {
        const td = document.createElement("td");
        td.textContent = value == null || value === "" ? "unavailable" : String(value);
        row.appendChild(td);
      });
      body.appendChild(row);
    });
  }
  table.appendChild(body);
  box.appendChild(table);
}

async function loadPerformance() {
  const result = await api("/api/performance");
  if (!result.ok) {
    $("perfPlan").textContent = result.data.error || "The performance report could not be read.";
    return;
  }
  state.performance = result.data.report;
  renderPerformance();
  const settings = await api("/api/performance/settings");
  if (settings.ok) {
    const value = settings.data.settings || {};
    $("perfProfile").value = value.powerProfile || "balanced";
    $("perfSampling").value = value.samplingSeconds || 30;
    $("perfCustom").value = value.customConcurrency || 2;
    $("perfResourceAware").checked = Boolean(value.resourceAware);
  }
}

function renderPerformance() {
  const report = state.performance;
  if (!report || report.unavailable) {
    $("perfPlan").textContent = (report && report.unavailable) || "No performance report yet.";
    return;
  }
  const cpu = report.cpu || {};
  const memory = report.memory || {};
  $("perfCpu").textContent = perfNumber(cpu.processPercent, 1, "%");
  $("perfRss").textContent = perfBytes(memory.processRssBytes);
  $("perfPressure").textContent = memory.pressure || "unavailable";
  $("perfStartup").textContent = perfNumber((report.startup || {}).lastMs, 0, " ms");
  const plan = report.resourcePlan || {};
  $("perfEffective").textContent = `${plan.effectiveConcurrency ?? "—"} / ${plan.configuredConcurrency ?? "—"}`;
  const unavailable = (report.unavailable || []).slice();
  const gpu = report.gpu || {};
  const disk = report.disk || {};
  const battery = report.battery || {};
  const rows = [
    ["System CPU", perfNumber(cpu.systemPercent, 1, "%"), cpu.source || "unavailable"],
    ["Load (1 min)", cpu.load1 ?? "unavailable", cpu.source || "unavailable"],
    ["Available memory", perfBytes(memory.systemAvailableBytes), memory.source || "unavailable"],
    ["Disk free", perfBytes(disk.availableBytes), disk.source || disk.note || "unavailable"],
    ["GPU", (gpu.devices || []).map((device) => `${device.name}: ${perfNumber(device.utilizationPercent, 0, "%")}`).join(" · ") || "none detected", gpu.note || "unavailable"],
    ["Battery", battery.present ? `${battery.percent ?? "?"}% ${battery.state || ""}` : "not present", battery.source || battery.note || "unavailable"],
    ["Network", report.network && report.network.rxBytesDelta != null ? `rx ${perfBytes(report.network.rxBytesDelta)} · tx ${perfBytes(report.network.txBytesDelta)}` : "unavailable", (report.network || {}).source || "unavailable"],
  ];
  perfTable("perfResources", ["Metric", "Value", "Source"], rows, "No resource readings.");
  $("perfPlan").textContent = `Plan: ${plan.powerProfile || "balanced"} · ${plan.recommendedConcurrency ?? "?"} recommended slot(s), ${plan.effectiveConcurrency ?? "?"} effective. ${(plan.reasons || []).join(" ")}`;
  $("perfUnavailable").textContent = unavailable.length ? `Unavailable on this platform: ${unavailable.join(", ")}.` : "All requested platform metrics were readable.";
  const apiData = report.api || {};
  const apiRows = (apiData.routes || []).map((route) => [route.route, route.samples, perfNumber(route.medianMs, 2, " ms"), perfNumber(route.p95Ms, 2, " ms")]);
  apiRows.unshift(["all requests", apiData.samples ?? 0, perfNumber(apiData.medianMs, 2, " ms"), perfNumber(apiData.p95Ms, 2, " ms")]);
  perfTable("perfApi", ["API route", "Requests", "Median", "p95"], apiRows, apiData.note || "No completed API request yet.");
  const db = report.database || {};
  perfTable("perfDatabase", ["Database", "Value", "Source"], [
    ["Size", perfBytes(db.sizeBytes), db.source || "database file"],
    ["Schema version", db.schemaVersion ?? "unavailable", "PRAGMA user_version"],
    ["Conversations", db.conversations ?? "unavailable", "SELECT COUNT(*)"],
    ["Messages", db.messages ?? "unavailable", "SELECT COUNT(*)"],
    ["Quick check", db.integrity || "unavailable", "PRAGMA quick_check"],
  ], "Database report unavailable.");
  const providers = report.providers || {};
  perfTable("perfProviders", ["Provider", "Samples", "Latency", "Failures"], (providers.rows || []).map((row) => [row.provider, row.samples, perfNumber(row.medianMs, 1, " ms"), row.failures]), providers.note || "No provider requests recorded.");
  const agents = report.agents || {};
  perfTable("perfAgents", ["Agent state", "Runs"], [
    ["Queued", agents.queued ?? "unavailable"], ["Running", agents.running ?? "unavailable"], ["Awaiting approval", agents.awaitingApproval ?? "unavailable"],
    ["Configured concurrency", agents.configuredConcurrency ?? "unavailable"], ["Effective concurrency", agents.effectiveConcurrency ?? "unavailable"],
  ], agents.note || "Agent report unavailable.");
  perfTable("perfBackground", ["Background work", "Live", "Cleanup"], (report.background || []).map((row) => [row.name, row.live, row.cleanup]), "No background report.");
}

async function runPerformanceBenchmark() {
  $("perfBenchNote").textContent = "Running repeated measurements in this process…";
  const result = await api("/api/performance/benchmark", { method: "POST", body: "{}" });
  if (!result.ok) {
    $("perfBenchNote").textContent = result.data.error || "The benchmark did not run.";
    return;
  }
  const suite = result.data.suite || {};
  const comparison = result.data.comparison || {};
  const rows = Object.entries(suite.metrics || {}).map(([name, metric]) => [name, metric.samples, perfNumber(metric.median, 3, ` ${metric.unit || ""}`), metric.p95 == null ? "unavailable" : perfNumber(metric.p95, 3, ` ${metric.unit || ""}`)]);
  perfTable("perfBench", ["Benchmark", "Samples", "Median", "p95"], rows, "No benchmark metrics.");
  $("perfBenchNote").textContent = comparison.status ? `Comparison: ${comparison.status}. ${comparison.note || ""}` : (comparison.regressions != null ? `${comparison.regressions} regression(s) against baseline ${comparison.baselineVersion || ""}.` : suite.note || "Benchmark recorded.");
  await loadPerformance();
}

async function recordPerformanceBaseline() {
  const result = await api("/api/performance/baseline", { method: "POST", body: "{}" });
  $("perfBenchNote").textContent = result.ok ? `Baseline recorded for ${result.data.suite?.version || "this build"}.` : (result.data.error || "The baseline was not recorded.");
}

async function checkPerformanceRegressions() {
  const result = await api("/api/performance/regressions");
  if (!result.ok) {
    $("perfBenchNote").textContent = result.data.error || "Regressions could not be read.";
    return;
  }
  const comparison = result.data.comparison || {};
  const rows = (comparison.rows || []).map((row) => [row.metric, row.status, perfNumber(row.baselineMedian, 3), perfNumber(row.currentMedian, 3), perfNumber(row.deltaPercent, 1, "%")]);
  perfTable("perfBench", ["Metric", "Status", "Baseline", "Current", "Delta"], rows, comparison.note || "No comparison available.");
  $("perfBenchNote").textContent = comparison.status ? `${comparison.status}. ${comparison.note || ""}` : `${comparison.regressions || 0} confirmed regression(s); tolerance ${(comparison.tolerance?.relative || 0) * 100}% and ${comparison.tolerance?.absoluteMs || 0} ms.`;
}

async function savePerformanceSettings() {
  const result = await api("/api/performance/settings", {
    method: "POST",
    body: JSON.stringify({
      powerProfile: $("perfProfile").value,
      resourceAware: $("perfResourceAware").checked,
      samplingSeconds: Number($("perfSampling").value) || 30,
      customConcurrency: Number($("perfCustom").value) || 2,
    }),
  });
  $("perfSettingsNote").textContent = result.ok ? `Saved: ${(result.data.changed || []).join(", ")}.` : (result.data.error || "Settings were not saved.");
  await loadPerformance();
}

/* ---- devops: pipelines, deployments, environments and operations ---- */

function devopsClear(id) {
  const node = $(id);
  if (node) node.replaceChildren();
}

function devopsLine(text, className) {
  const node = document.createElement("p");
  if (className) node.className = className;
  node.textContent = text;
  return node;
}

function devopsTable(target, headers, rows) {
  const box = $(target);
  if (!box) return;
  box.replaceChildren();
  if (!rows.length) {
    box.appendChild(devopsLine("Nothing recorded yet.", "muted"));
    return;
  }
  const table = document.createElement("table");
  const head = document.createElement("tr");
  headers.forEach((label) => {
    const cell = document.createElement("th");
    cell.textContent = label;
    head.appendChild(cell);
  });
  table.appendChild(head);
  rows.forEach((row) => {
    const tr = document.createElement("tr");
    row.forEach((value) => {
      const td = document.createElement("td");
      if (value instanceof Node) td.appendChild(value);
      else td.textContent = String(value ?? "");
      tr.appendChild(td);
    });
    table.appendChild(tr);
  });
  box.appendChild(table);
}

function devopsButton(label, action, className) {
  const button = document.createElement("button");
  button.type = "button";
  button.className = className || "tiny-toggle";
  button.textContent = label;
  button.addEventListener("click", action);
  return button;
}

async function loadDevOps() {
  const result = await api("/api/devops/report");
  if (!result.ok) {
    const note = $("devopsNote");
    if (note) note.textContent = result.data.error || "The DevOps report could not be read.";
    return;
  }
  state.devops = result.data;
  wireDevOps();
  renderDevOps();
}

function renderDevOps() {
  const report = state.devops;
  if (!report) return;
  const pipeline = $("devopsPipeline");
  if (pipeline) {
    const current = pipeline.value;
    pipeline.replaceChildren();
    (report.templates || []).forEach((template) => {
      const option = document.createElement("option");
      option.value = template.id;
      option.textContent = "Template: " + template.name;
      pipeline.appendChild(option);
    });
    (report.pipelines || []).forEach((saved) => {
      const option = document.createElement("option");
      option.value = saved.id;
      option.textContent = "Saved: " + saved.name;
      pipeline.appendChild(option);
    });
    if (current) pipeline.value = current;
  }
  const environment = $("devopsEnvironment");
  if (environment) {
    const current = environment.value;
    environment.replaceChildren();
    (report.environments || []).forEach((entry) => {
      const option = document.createElement("option");
      option.value = entry.name;
      option.textContent = entry.name + " (" + entry.kind + ")";
      environment.appendChild(option);
    });
    if (current) environment.value = current;
  }
  const note = $("devopsNote");
  if (note) {
    const quality = report.quality;
    note.textContent = [
      quality ? "Quality: " + quality.status + " (score " + quality.score + ")." : "Quality: not measured.",
      report.release && report.release.ready === true
        ? "Release inputs complete."
        : "Release is not ready; open the readiness card for the blockers.",
    ].join(" ");
  }

  devopsTable(
    "devopsRuns",
    ["Run", "Pipeline", "Environment", "Status", "Started", ""],
    (report.runs || []).map((run) => [
      run.name || run.id.slice(0, 12),
      run.pipeline,
      run.environment,
      run.status,
      run.startedAt ? new Date(run.startedAt * 1000).toLocaleString() : "",
      devopsButton("Inspect", () => inspectDevopsRun(run.id)),
    ])
  );

  devopsTable(
    "devopsDeployments",
    ["Deployment", "Environment", "Status", "Health detail", "Rollback"],
    (report.deployments || []).map((deployment) => [
      deployment.id.slice(0, 16),
      deployment.environment,
      deployment.status + " (" + deployment.kind + ")",
      deployment.detail,
      deployment.rollbackAvailable
        ? devopsButton("Roll back", () => rollbackDevops(deployment.id))
        : "no previous tree",
    ])
  );

  devopsTable(
    "devopsEnvironments",
    ["Environment", "Kind", "Target", "Health URL", "Validation"],
    (report.environments || []).map((entry) => {
      const config = entry.config || {};
      const errors = entry.errors || [];
      const warnings = entry.warnings || [];
      return [
        entry.name,
        entry.kind || "",
        config.targetDir || "(not set)",
        config.healthUrl || "(not set)",
        errors.length ? "error: " + errors.join(" ") : warnings.length ? warnings.join(" ") : "valid",
      ];
    })
  );

  devopsTable(
    "devopsHealth",
    ["Environment", "Status", "Latency", "Detail", "Checked"],
    (report.health || []).map((row) => [
      row.environment || "(none)",
      row.status,
      row.latencyMs === null || row.latencyMs === undefined ? "not measured" : Math.round(row.latencyMs) + " ms",
      row.detail,
      new Date(row.checkedAt * 1000).toLocaleString(),
    ])
  );

  devopsTable(
    "devopsIncidents",
    ["Severity", "Status", "Environment", "Title", "Analysis"],
    (report.incidents || []).map((incident) => [
      incident.severity,
      incident.status,
      incident.environment || "(none)",
      incident.title,
      incident.analysis,
    ])
  );

  const containers = report.containers || {};
  const containerRows = [];
  (containers.dockerfiles || []).forEach((file) => {
    containerRows.push([
      file.path,
      "Dockerfile",
      (file.findings || []).map((finding) => finding.rule).join(", ") || "no findings",
    ]);
  });
  (containers.compose || []).forEach((file) => {
    containerRows.push([
      file.path,
      "compose (" + file.services + " services)",
      (file.findings || []).map((finding) => finding.rule).join(", ") || "no findings",
    ]);
  });
  devopsTable("devopsContainers", ["File", "Kind", "Findings"], containerRows);
  const containerNote = devopsLine(
    (containers.engine ? "Engine: " + containers.engine + ". " : "No docker or podman installed; container lifecycle actions are unavailable. ") +
      (containers.vulnerabilities ? containers.vulnerabilities.detail : ""),
    "muted"
  );
  $("devopsContainers")?.appendChild(containerNote);

  const iac = report.iac || {};
  devopsTable(
    "devopsIac",
    ["File", "Kind", "Findings"],
    (iac.files || []).map((file) => [
      file.path,
      file.kind,
      (iac.findings || [])
        .filter((finding) => finding.path === file.path)
        .map((finding) => finding.rule)
        .join(", ") || "no findings",
    ])
  );
  $("devopsIac")?.appendChild(
    devopsLine(
      "Terraform " + ((iac.counts || {}).terraform || 0) +
        " · Kubernetes " + ((iac.counts || {}).kubernetes || 0) +
        " · Ansible " + ((iac.counts || {}).ansible || 0) +
        " · Compose " + ((iac.counts || {}).compose || 0) +
        ". " + (iac.analysis || ""),
      "muted"
    )
  );

  const ci = report.ci || {};
  devopsTable(
    "devopsCi",
    ["Workflow", "Jobs", "Recent runs"],
    (ci.workflows || []).map((workflow) => [
      workflow.file + (workflow.name ? " — " + workflow.name : ""),
      (workflow.jobs || []).join(", "),
      Array.isArray(ci.runs)
        ? ci.runs
            .filter((run) => run.workflowName === workflow.name)
            .map((run) => run.status + "/" + (run.conclusion || "pending"))
            .join(", ") || "none read"
        : "gh CLI unavailable",
    ])
  );

  const release = report.release || {};
  devopsTable(
    "devopsRelease",
    ["Version", "Tag", "Changelog", "Artifacts", "Ready"],
    [[
      release.version || "not found",
      (release.tag || "") + (release.tagExists ? " (exists)" : " (missing)"),
      release.changelog ? "present" : "missing for this version",
      (release.artifacts || []).length + " checksummed",
      release.ready === true ? "yes" : "no — " + (release.blockers || []).join(" "),
    ]]
  );

  devopsTable(
    "devopsAudit",
    ["Action", "Detail", "Approved", "When"],
    (report.audit || []).map((entry) => [
      entry.action,
      entry.detail,
      entry.approved ? "yes" : "no",
      new Date(entry.at * 1000).toLocaleString(),
    ])
  );

  const unavailable = $("devopsUnavailable");
  if (unavailable) {
    unavailable.textContent = "Not available here: " + (report.unavailable || []).join("; ") + ".";
  }
}

async function inspectDevopsRun(id) {
  const result = await api("/api/devops/runs/" + encodeURIComponent(id));
  if (!result.ok) {
    $("devopsNote").textContent = result.data.error || "That run could not be read.";
    return;
  }
  const box = $("devopsRunDetail");
  if (!box) return;
  box.replaceChildren();
  (result.data.run.stages || []).forEach((stage) => {
    const details = document.createElement("details");
    const summary = document.createElement("summary");
    summary.textContent =
      stage.id + " · " + stage.status + (stage.exitCode === null ? "" : " · exit " + stage.exitCode);
    details.appendChild(summary);
    const log = document.createElement("pre");
    log.textContent = stage.log || "No output was recorded.";
    details.appendChild(log);
    box.appendChild(details);
  });
}

async function runDevOpsPipeline() {
  const pipeline = $("devopsPipeline").value;
  if (!pipeline) return;
  if (!$("devopsApprove").checked) {
    $("devopsNote").textContent = "Running a pipeline executes commands: tick the approval box first.";
    return;
  }
  const result = await api("/api/devops/pipelines/" + encodeURIComponent(pipeline), {
    method: "POST",
    body: JSON.stringify({ environment: $("devopsEnvironment").value, approve: true }),
  });
  $("devopsNote").textContent = result.ok
    ? "Run started: " + result.data.run.id
    : result.data.error || "The pipeline could not start.";
  if (result.ok) await loadDevOps();
}

async function rollbackDevops(id) {
  const result = await api("/api/devops/deployments/" + encodeURIComponent(id) + "/rollback", {
    method: "POST",
    body: JSON.stringify({ approve: true }),
  });
  $("devopsNote").textContent = result.ok
    ? "Rolled back. " + result.data.warning
    : result.data.error || "The rollback was refused.";
  if (result.ok) await loadDevOps();
}

async function saveDevopsEnvironment() {
  const result = await api("/api/devops/environments", {
    method: "POST",
    body: JSON.stringify({
      name: $("devopsEnvName").value,
      kind: "local",
      config: {
        targetDir: $("devopsEnvTarget").value.trim(),
        healthUrl: $("devopsEnvHealth").value.trim(),
        variables: [],
      },
    }),
  });
  if (!result.ok) {
    $("devopsNote").textContent = result.data.error || "The environment could not be saved.";
    return;
  }
  $("devopsNote").textContent = result.data.ok === false
    ? "Not saved: " + (result.data.errors || []).join(" ")
    : "Environment saved." + ((result.data.warnings || []).length ? " " + result.data.warnings.join(" ") : "");
  await loadDevOps();
}

async function probeDevopsHealth() {
  const result = await api("/api/devops/health/check", {
    method: "POST",
    body: JSON.stringify({ environment: $("devopsEnvironment").value }),
  });
  $("devopsNote").textContent = result.ok
    ? "Health: " + result.data.status + " — " + result.data.detail
    : result.data.error || "No health URL is configured for that environment.";
  if (result.ok) await loadDevOps();
}

function wireDevOps() {
  if (state.devopsWired) return;
  state.devopsWired = true;
  $("devopsRun")?.addEventListener("click", () => void runDevOpsPipeline());
  $("devopsRefresh")?.addEventListener("click", () => void loadDevOps());
  $("devopsHealthCheck")?.addEventListener("click", () => void probeDevopsHealth());
  $("devopsEnvSave")?.addEventListener("click", () => void saveDevopsEnvironment());
}

/* ---- collaboration: members, tasks, reviews and shared knowledge ---- */

async function ensureCollabToken(force = false) {
  if (!force && state.collabToken) return state.collabToken;
  if (!force) {
    try {
      const stored = sessionStorage.getItem("sarthi-collab-token");
      if (stored) {
        state.collabToken = stored;
        return stored;
      }
    } catch {}
  }
  const result = await api("/api/collab/bootstrap", { method: "POST", body: "{}" });
  if (!result.ok || !result.data.token) {
    throw new Error(result.data.error || "The collaboration session could not be started.");
  }
  state.collabToken = result.data.token;
  try { sessionStorage.setItem("sarthi-collab-token", state.collabToken); } catch {}
  return state.collabToken;
}

async function collabApi(path, options = {}) {
  await ensureCollabToken();
  const send = () => api(path, {
    ...options,
    headers: { "x-saarthi-collab": state.collabToken, ...(options.headers || {}) },
  });
  let result = await send();
  if (result.status === 401) {
    state.collabToken = null;
    try { sessionStorage.removeItem("sarthi-collab-token"); } catch {}
    await ensureCollabToken(true);
    result = await send();
  }
  return result;
}

function collabNote(text) {
  const note = $("collabNote");
  if (note) note.textContent = text;
}

function collabCard(label, value, note) {
  const card = document.createElement("div");
  card.className = "stat-card";
  const name = document.createElement("span");
  name.textContent = label;
  const number = document.createElement("strong");
  number.textContent = String(value ?? "—");
  card.appendChild(name);
  card.appendChild(number);
  if (note) {
    const detail = document.createElement("span");
    detail.textContent = note;
    card.appendChild(detail);
  }
  return card;
}

function collabProjectId() {
  const select = $("collabProjectSelect");
  return select ? select.value : "";
}

function renderCollabOverview() {
  const report = state.collabReport || {};
  const stats = $("collabStats");
  if (stats) {
    stats.replaceChildren(
      collabCard("Members", report.members ?? 0, (report.presence || []).length + " online"),
      collabCard("Projects", (report.projects || []).length),
      collabCard("Open tasks", (report.tasks || {}).total ?? 0),
      collabCard("Pending reviews", report.pendingReviews ?? 0),
      collabCard("Agent tasks", report.agentAssignments ?? 0),
      collabCard("Unread", report.unreadNotifications ?? 0)
    );
  }
  const memberNames = new Map((state.collabMembers || []).map((member) => [member.id, member.displayName || member.handle]));
  devopsTable(
    "collabPresence",
    ["Person", "Active project", "Editing", "Last seen"],
    (report.presence || []).map((entry) => [
      memberNames.get(entry.memberId) || entry.memberId.slice(0, 12),
      (report.projects || []).find((project) => project.id === entry.projectId)?.name || "—",
      entry.editing || "—",
      entry.lastSeen ? new Date(entry.lastSeen * 1000).toLocaleTimeString() : "—",
    ])
  );
  const unavailable = $("collabUnavailable");
  if (unavailable) {
    unavailable.textContent = "Stated limits: " + (report.unavailable || []).join(" ");
  }
  renderCollabProjects();
}

function renderCollabProjects() {
  const report = state.collabReport || {};
  const select = $("collabProjectSelect");
  if (select) {
    const current = select.value || state.collabProject || "";
    select.replaceChildren();
    (report.projects || []).forEach((project) => {
      const option = document.createElement("option");
      option.value = project.id;
      option.textContent = project.name + " · " + (project.openTasks || 0) + " open";
      select.appendChild(option);
    });
    if (current && (report.projects || []).some((project) => project.id === current)) select.value = current;
    state.collabProject = select.value;
  }
  devopsTable(
    "collabProjects",
    ["Project", "Role", "Members", "Open tasks", "Reviews", "Revision"],
    (report.projects || []).map((project) => {
      const role = project.ownerMemberId === (report.member || {}).id ? "owner" : "member";
      return [
        project.name,
        role,
        project.members ?? "—",
        project.openTasks ?? 0,
        project.pendingReviews ?? 0,
        project.revision,
      ];
    })
  );
}

function collabRememberedOrgs() {
  try {
    return JSON.parse(sessionStorage.getItem("sarthi-collab-orgs") || "{}");
  } catch {
    return {};
  }
}

function collabRememberOrg(id, name, token) {
  if (!id || !token) return;
  try {
    const known = collabRememberedOrgs();
    known[id] = { name, token };
    sessionStorage.setItem("sarthi-collab-orgs", JSON.stringify(known));
  } catch {}
}

function renderCollabOrganizations() {
  const org = (state.collabMe || {}).organization || {};
  const me = (state.collabMe || {}).member || (state.collabReport || {}).member || {};
  const line = $("collabOrgLine");
  if (line) {
    line.textContent = org.name
      ? org.name + " · signed in as " + (me.displayName || me.handle || "member") + " (" + (me.role || "viewer") + ")"
      : "No organization session yet.";
  }
  if (org.id && state.collabToken) collabRememberOrg(org.id, org.name, state.collabToken);
  const select = $("collabOrgSelect");
  if (select) {
    const current = select.value || org.id || "";
    select.replaceChildren();
    Object.entries(collabRememberedOrgs()).forEach(([id, entry]) => {
      const option = document.createElement("option");
      option.value = id;
      option.textContent = entry.name + (id === org.id ? " (current)" : "");
      select.appendChild(option);
    });
    if (current) select.value = current;
  }
  devopsTable(
    "collabTeams",
    ["Team", "Description", "Members"],
    (state.collabTeams || []).map((team) => [team.name, team.description || "—", team.memberCount ?? 0])
  );
}

function switchCollabOrg(orgId) {
  const entry = collabRememberedOrgs()[orgId];
  if (!entry || !entry.token) {
    collabNote("That organization has no session in this tab.");
    return;
  }
  stopCollabLive();
  state.collabToken = entry.token;
  state.collabWired = true;
  void loadCollab();
}

async function createCollabOrg() {
  const name = $("collabOrgName").value.trim();
  if (!name) {
    collabNote("Name the organization first.");
    return;
  }
  const result = await collabApi("/api/collab/organizations", {
    method: "POST",
    body: JSON.stringify({ name }),
  });
  if (!result.ok || !result.data.token) {
    collabNote(result.data.error || "The organization was not created.");
    return;
  }
  collabRememberOrg(result.data.organization.id, result.data.organization.name, result.data.token);
  $("collabOrgName").value = "";
  stopCollabLive();
  state.collabToken = result.data.token;
  collabNote("Organization created; this tab switched to it.");
  await loadCollab();
}

async function createCollabTeam() {
  const name = $("collabTeamName").value.trim();
  if (!name) {
    collabNote("Name the team first.");
    return;
  }
  const result = await collabApi("/api/collab/teams", {
    method: "POST",
    body: JSON.stringify({ name, description: $("collabTeamDesc").value.trim() }),
  });
  collabNote(result.ok ? "Team created." : result.data.error || "The team was not created.");
  if (result.ok) {
    $("collabTeamName").value = "";
    $("collabTeamDesc").value = "";
    await loadCollab();
  }
}

function renderCollabMembers() {
  const report = state.collabReport || {};
  const me = report.member || {};
  const roles = ["owner", "administrator", "developer", "reviewer", "viewer"];
  devopsTable(
    "collabMembers",
    ["Person", "Handle", "Role", "Presence", ""],
    (state.collabMembers || []).map((member) => {
      const isMe = member.id === me.id;
      const isOwner = member.role === "owner";
      const role = document.createElement("select");
      roles.forEach((name) => {
        const option = document.createElement("option");
        option.value = name;
        option.textContent = name;
        if (name === member.role) option.selected = true;
        role.appendChild(option);
      });
      role.disabled = isMe || isOwner;
      role.addEventListener("change", () => void setCollabMemberRole(member.id, role.value));
      const remove = devopsButton("Remove", () => void removeCollabMember(member.id));
      remove.disabled = isMe || isOwner;
      return [
        (member.displayName || member.handle) + (isMe ? " (you)" : ""),
        member.handle,
        isOwner ? "owner" : role,
        (report.presence || []).some((entry) => entry.memberId === member.id) ? "online" : "offline",
        isOwner ? "" : remove,
      ];
    })
  );
}

async function setCollabMemberRole(memberId, role) {
  const result = await collabApi("/api/collab/members/" + encodeURIComponent(memberId) + "/role", {
    method: "POST",
    body: JSON.stringify({ role }),
  });
  collabNote(result.ok ? "Role updated." : result.data.error || "The role was not changed.");
  if (result.ok) await loadCollab();
}

async function removeCollabMember(memberId) {
  if (!window.confirm("Remove this member? Their sessions and project access are revoked.")) return;
  const result = await collabApi("/api/collab/members/" + encodeURIComponent(memberId) + "/remove", {
    method: "POST",
    body: "{}",
  });
  collabNote(result.ok ? "Member removed." : result.data.error || "The member was not removed.");
  if (result.ok) await loadCollab();
}

async function loadCollabProjectMembers() {
  const project = collabProjectId();
  const target = $("collabProjectMembers");
  const select = $("collabProjectMember");
  if (select) {
    const current = select.value;
    select.replaceChildren();
    (state.collabMembers || []).forEach((member) => {
      if (member.role === "owner") return;
      const option = document.createElement("option");
      option.value = member.id;
      option.textContent = member.displayName || member.handle;
      select.appendChild(option);
    });
    if (current) select.value = current;
  }
  if (!project || !target) {
    if (target) target.textContent = "Select a shared project.";
    return;
  }
  const result = await collabApi("/api/collab/projects/" + encodeURIComponent(project) + "/members");
  if (!result.ok) {
    target.textContent = result.data.error || "Project members could not be read.";
    return;
  }
  devopsTable(
    "collabProjectMembers",
    ["Person", "Project role", ""],
    (result.data.members || []).map((member) => [
      (member.displayName || member.handle) + (member.memberId === result.data.ownerMemberId ? " (owner)" : ""),
      member.role,
      member.memberId === result.data.ownerMemberId
        ? ""
        : devopsButton("Remove", () => void removeCollabProjectMember(member.memberId)),
    ])
  );
}

async function addCollabProjectMember() {
  const project = collabProjectId();
  const memberId = $("collabProjectMember").value;
  if (!project || !memberId) {
    collabNote("Choose a shared project and a member.");
    return;
  }
  const result = await collabApi("/api/collab/projects/" + encodeURIComponent(project) + "/members", {
    method: "POST",
    body: JSON.stringify({ memberId, role: $("collabProjectRole").value }),
  });
  collabNote(result.ok ? "Project access granted." : result.data.error || "Project access was not granted.");
  if (result.ok) await loadCollabProjectMembers();
}

async function removeCollabProjectMember(memberId) {
  if (!window.confirm("Remove this member from the project?")) return;
  const result = await collabApi("/api/collab/projects/" + encodeURIComponent(collabProjectId()) + "/members", {
    method: "POST",
    body: JSON.stringify({ memberId, remove: true }),
  });
  collabNote(result.ok ? "Project member removed." : result.data.error || "The member was not removed.");
  if (result.ok) await loadCollabProjectMembers();
}

async function transferCollabProject() {
  const memberId = $("collabProjectMember").value;
  if (!memberId || !window.confirm("Transfer project ownership to this member?")) return;
  const result = await collabApi("/api/collab/projects/" + encodeURIComponent(collabProjectId()) + "/transfer", {
    method: "POST",
    body: JSON.stringify({ memberId }),
  });
  collabNote(result.ok ? "Project ownership transferred." : result.data.error || "Ownership was not transferred.");
  if (result.ok) await loadCollab();
}

async function loadCollabTasks() {
  const project = collabProjectId();
  if (!project) {
    devopsTable("collabTasks", ["Tasks"], []);
    return;
  }
  const result = await collabApi("/api/collab/tasks?project=" + encodeURIComponent(project) + "&limit=100");
  if (!result.ok) {
    collabNote(result.data.error || "Tasks could not be read.");
    return;
  }
  const statuses = ["backlog", "planned", "in-progress", "in-review", "testing", "completed", "blocked"];
  devopsTable(
    "collabTasks",
    ["Task", "Status", "Priority", "Assignee", "Rev", "Actions"],
    (result.data.tasks || []).map((task) => {
      const status = document.createElement("select");
      statuses.forEach((name) => {
        const option = document.createElement("option");
        option.value = name;
        option.textContent = name;
        if (name === task.status) option.selected = true;
        status.appendChild(option);
      });
      status.addEventListener("change", () => void updateCollabTask(task, { status: status.value }));
      const comment = devopsButton("Comment", () => void commentCollabTask(task.id));
      const agent = devopsButton("Agent", () => void assignCollabAgent(task.id));
      return [
        task.title,
        status,
        task.priority,
        task.assigneeId ? task.assigneeKind + ": " + task.assigneeId : "unassigned",
        task.revision,
        [comment, agent],
      ];
    })
  );
}

async function addCollabTask() {
  const project = collabProjectId();
  if (!project) {
    collabNote("Share a project with the team first.");
    return;
  }
  const title = $("collabTaskTitle").value.trim();
  if (!title) {
    collabNote("Give the task a title.");
    return;
  }
  const agent = $("collabTaskAgent").value;
  const result = await collabApi("/api/collab/tasks", {
    method: "POST",
    body: JSON.stringify({
      project,
      title,
      priority: $("collabTaskPriority").value,
      assigneeKind: agent ? "agent" : "",
      assigneeId: agent,
      description: $("collabTaskDesc").value.trim(),
      acceptance: $("collabTaskAcceptance").value.trim(),
      deadline: $("collabTaskDeadline").value ? new Date($("collabTaskDeadline").value).getTime() / 1000 : null,
    }),
  });
  collabNote(result.ok ? "Task created." : result.data.error || "The task could not be created.");
  if (result.ok) {
    $("collabTaskTitle").value = "";
    await loadCollab();
  }
}

async function updateCollabTask(task, patch) {
  const result = await collabApi("/api/collab/tasks/" + encodeURIComponent(task.id) + "/update", {
    method: "POST",
    body: JSON.stringify({ ...patch, expectedRevision: task.revision }),
  });
  if (result.ok && result.data.conflict) {
    collabNote(result.data.error || "Someone else changed this task.");
    await loadCollabTasks();
    return;
  }
  collabNote(result.ok ? "Task updated." : result.data.error || "The task was not updated.");
  if (result.ok) await loadCollabTasks();
}

async function commentCollabTask(taskId) {
  const body = window.prompt("Comment (use @handle to mention someone):");
  if (!body) return;
  const result = await collabApi("/api/collab/tasks/" + encodeURIComponent(taskId) + "/comment", {
    method: "POST",
    body: JSON.stringify({ body }),
  });
  collabNote(result.ok ? "Comment recorded." : result.data.error || "The comment failed.");
}

async function assignCollabAgent(taskId) {
  const agent = $("collabTaskAgent").value || "coding";
  if (!window.confirm("Assign " + agent + " and start its mission? It runs commands under the existing permission rules.")) return;
  const result = await collabApi("/api/collab/tasks/" + encodeURIComponent(taskId) + "/agent", {
    method: "POST",
    body: JSON.stringify({ agent, start: true, approve: true }),
  });
  collabNote(result.ok ? "Assigned " + agent + " and started the approved mission." : result.data.error || "Agent assignment failed.");
  if (result.ok) await loadCollabTasks();
}

async function loadCollabReviews() {
  const project = collabProjectId();
  if (!project) {
    devopsTable("collabReviews", ["Reviews"], []);
    return;
  }
  const result = await collabApi("/api/collab/reviews?project=" + encodeURIComponent(project));
  if (!result.ok) {
    collabNote(result.data.error || "Reviews could not be read.");
    return;
  }
  devopsTable(
    "collabReviews",
    ["Review", "Branch", "Status", "Comments", "Reviewers", "Actions"],
    (result.data.reviews || []).map((review) => [
      review.title,
      review.branch,
      review.status,
      review.comments,
      review.reviewers,
      [
        devopsButton("Open", () => void openCollabReview(review.id)),
        devopsButton("Comment line", () => void commentCollabReview(review.id)),
        devopsButton("Approve", () => void decideCollabReview(review.id, "approved")),
        devopsButton("Request changes", () => void decideCollabReview(review.id, "changes-requested")),
      ],
    ])
  );
}

async function addCollabReview() {
  const project = collabProjectId();
  const title = $("collabReviewTitleInput").value.trim();
  const branch = $("collabReviewBranch").value.trim();
  const base = $("collabReviewBase").value.trim();
  const head = $("collabReviewHead").value.trim();
  if (!project || !title || !branch || !base || !head) {
    collabNote("A review needs a shared project, title, branch, base and head.");
    return;
  }
  const result = await collabApi("/api/collab/reviews", {
    method: "POST",
    body: JSON.stringify({
      project, title, branch, base, head,
      reviewers: $("collabReviewReviewer").value ? [$("collabReviewReviewer").value] : [],
    }),
  });
  collabNote(result.ok ? "Review opened with a real Git diff." : result.data.error || "The review was not created.");
  if (result.ok) await loadCollabReviews();
}

async function openCollabReview(reviewId) {
  const result = await collabApi("/api/collab/reviews/" + encodeURIComponent(reviewId));
  if (!result.ok) {
    collabNote(result.data.error || "The review could not be read.");
    return;
  }
  const box = $("collabReviewDetail");
  if (!box) return;
  const files = result.data.files || [];
  const comments = result.data.comments || [];
  const decisions = result.data.decisions || [];
  const text = [
    result.data.review.title + " · " + result.data.review.status + " · merged: no",
    "",
    "Files:",
    ...files.map((file) => `  ${file.path}  +${file.additions} -${file.deletions}`),
    "",
    "Line comments:",
    ...(comments.length ? comments.map((comment) => `  ${comment.path}:${comment.line} ${comment.handle}: ${comment.body}`) : ["  none"]),
    "",
    "Decisions:",
    ...(decisions.length ? decisions.map((decision) => `  ${decision.handle}: ${decision.decision}${decision.note ? " — " + decision.note : ""}`) : ["  none"]),
    "",
    files.length ? files[0].diff.slice(0, 4000) : "",
  ].join("\n");
  box.hidden = false;
  box.textContent = text;
}

async function commentCollabReview(reviewId) {
  const detail = await collabApi("/api/collab/reviews/" + encodeURIComponent(reviewId));
  const first = (detail.data.files || [])[0];
  if (!first) {
    collabNote("Open the review first; it has no changed file to comment on.");
    return;
  }
  const path = window.prompt("File path:", first.path);
  if (!path) return;
  const line = Number(window.prompt("Line number:", "1"));
  const body = window.prompt("Comment:");
  if (!body || !Number.isFinite(line) || line < 1) return;
  const result = await collabApi("/api/collab/reviews/" + encodeURIComponent(reviewId) + "/comment", {
    method: "POST",
    body: JSON.stringify({ path, line, body }),
  });
  collabNote(result.ok ? "Line comment recorded." : result.data.error || "The comment failed.");
  if (result.ok) await openCollabReview(reviewId);
}

async function decideCollabReview(reviewId, decision) {
  const note = window.prompt("Decision note (optional):") || "";
  const result = await collabApi("/api/collab/reviews/" + encodeURIComponent(reviewId) + "/decide", {
    method: "POST",
    body: JSON.stringify({ decision, note }),
  });
  collabNote(result.ok ? "Review " + result.data.status + ". No code was merged." : result.data.error || "The decision failed.");
  if (result.ok) await loadCollabReviews();
}

async function loadCollabNotifications() {
  const result = await collabApi("/api/collab/notifications?limit=50");
  if (!result.ok) return;
  state.collabUnread = result.data.unread || 0;
  devopsTable(
    "collabNotifications",
    ["Kind", "Notification", "Link", "Read", ""],
    (result.data.notifications || []).map((entry) => [
      entry.kind,
      entry.title,
      entry.link,
      entry.read ? "read" : "unread",
      entry.read ? "" : devopsButton("Read", () => void readCollabNotification(entry.id)),
    ])
  );
}

async function readCollabNotification(id) {
  await collabApi("/api/collab/notifications/read", {
    method: "POST",
    body: JSON.stringify({ ids: [id] }),
  });
  await loadCollabNotifications();
  if (state.collabReport) state.collabReport.unreadNotifications = state.collabUnread;
  renderCollabOverview();
}

async function readAllCollabNotifications() {
  await collabApi("/api/collab/notifications/read", { method: "POST", body: JSON.stringify({ all: true }) });
  await loadCollabNotifications();
  if (state.collabReport) state.collabReport.unreadNotifications = 0;
  renderCollabOverview();
}

async function inviteCollabMember() {
  const email = $("collabInviteEmail").value.trim();
  if (!email) {
    $("collabInviteResult").textContent = "Enter an email address.";
    return;
  }
  const result = await collabApi("/api/collab/invitations", {
    method: "POST",
    body: JSON.stringify({ email, role: $("collabInviteRole").value }),
  });
  if (!result.ok) {
    $("collabInviteResult").textContent = result.data.error || "The invitation failed.";
    return;
  }
  $("collabInviteResult").textContent =
    "One-time token for " + email + ": " + result.data.invitation.token +
    " — shown once; share it over a channel you trust.";
}

async function loadCollabKnowledge() {
  const project = collabProjectId();
  if (!project) {
    devopsTable("collabKnowledge", ["Notes"], []);
    return;
  }
  const query = $("collabKnowledgeSearch")?.value.trim() || "";
  const result = await collabApi(
    "/api/collab/knowledge?project=" + encodeURIComponent(project) + "&q=" + encodeURIComponent(query)
  );
  if (!result.ok) {
    collabNote(result.data.error || "Notes could not be read.");
    return;
  }
  devopsTable(
    "collabKnowledge",
    ["Title", "Category", "Revision", "Versions", ""],
    (result.data.notes || []).map((note) => [
      note.title,
      note.category,
      note.revision,
      note.versions,
      devopsButton("Open", () => void openCollabNote(note.id)),
    ])
  );
  state.collabRelated = result.data.relatedCode || [];
}

async function addCollabKnowledge() {
  const project = collabProjectId();
  const title = $("collabKnowledgeTitleInput").value.trim();
  const body = $("collabKnowledgeBody").value.trim();
  if (!project || !title || !body) {
    collabNote("A note needs a shared project, a title and a body.");
    return;
  }
  const result = await collabApi("/api/collab/knowledge", {
    method: "POST",
    body: JSON.stringify({ project, title, body, category: $("collabKnowledgeCategory").value }),
  });
  collabNote(result.ok ? "Note saved." : result.data.error || "The note was not saved.");
  if (result.ok) {
    $("collabKnowledgeTitleInput").value = "";
    $("collabKnowledgeBody").value = "";
    await loadCollabKnowledge();
  }
}

async function openCollabNote(noteId) {
  const result = await collabApi("/api/collab/knowledge/" + encodeURIComponent(noteId));
  if (!result.ok) return;
  const note = result.data.note;
  const box = $("collabKnowledgeDetail");
  if (!box) return;
  box.hidden = false;
  box.textContent = [
    note.title + " · " + note.category + " · revision " + note.revision,
    "",
    note.body,
    "",
    "Versions:",
    ...(result.data.versions || []).map((version) => "  r" + version.revision + " · " + new Date(version.createdAt * 1000).toLocaleString()),
  ].join("\n");
}

async function loadCollabThreads() {
  const project = collabProjectId();
  if (!project) {
    devopsTable("collabThreads", ["Discussions"], []);
    return;
  }
  const result = await collabApi("/api/collab/threads?project=" + encodeURIComponent(project));
  if (!result.ok) return;
  devopsTable(
    "collabThreads",
    ["Discussion", "Scope", "Messages", "Updated", ""],
    (result.data.threads || []).map((thread) => [
      thread.title,
      thread.scope,
      thread.messages,
      new Date(thread.updatedAt * 1000).toLocaleString(),
      devopsButton("Open", () => void openCollabThread(thread.id)),
    ])
  );
}

async function addCollabThread() {
  const project = collabProjectId();
  const title = $("collabThreadTitle").value.trim();
  if (!project || !title) {
    collabNote("A discussion needs a shared project and a title.");
    return;
  }
  const result = await collabApi("/api/collab/threads", {
    method: "POST",
    body: JSON.stringify({ project, title, scope: "project" }),
  });
  collabNote(result.ok ? "Discussion started." : result.data.error || "The discussion was not created.");
  if (result.ok) {
    $("collabThreadTitle").value = "";
    await loadCollabThreads();
  }
}

async function openCollabThread(threadId) {
  const result = await collabApi("/api/collab/threads/" + encodeURIComponent(threadId));
  if (!result.ok) return;
  state.collabThread = threadId;
  devopsTable(
    "collabThreadDetail",
    ["Author", "Message", "When"],
    (result.data.messages || []).map((message) => [
      message.displayName || message.handle || "system",
      message.body,
      new Date(message.createdAt * 1000).toLocaleString(),
    ])
  );
}

async function sendCollabMessage() {
  const thread = state.collabThread;
  const body = $("collabMessage").value.trim();
  if (!thread || !body) {
    collabNote("Open a discussion and write a message first.");
    return;
  }
  const result = await collabApi("/api/collab/threads/" + encodeURIComponent(thread) + "/messages", {
    method: "POST",
    body: JSON.stringify({ body }),
  });
  if (result.ok) {
    $("collabMessage").value = "";
    await openCollabThread(thread);
  } else {
    collabNote(result.data.error || "The message was not posted.");
  }
}

async function loadCollabGit() {
  const project = collabProjectId();
  const box = $("collabGit");
  if (!project || !box) {
    if (box) box.textContent = "Share a project and open its folder to read branches.";
    return;
  }
  const [branches, status, merges] = await Promise.all([
    collabApi("/api/collab/git/branches?project=" + encodeURIComponent(project)),
    collabApi("/api/collab/git/status?project=" + encodeURIComponent(project)),
    collabApi("/api/collab/git/merge-history?project=" + encodeURIComponent(project)),
  ]);
  const lines = [];
  if (branches.ok) {
    lines.push("Branches:");
    (branches.data.branches || []).forEach((branch) => {
      lines.push(`  ${branch.current ? "*" : " "} ${branch.name} · ${branch.commit} · ${branch.lastAuthor || "unknown"} · ${branch.ownerMemberId ? "claimed" : "unclaimed"}`);
    });
    lines.push(branches.data.note || "");
  } else {
    lines.push(branches.data.error || "Branches unavailable.");
  }
  if (status.ok) {
    lines.push("", "Uncommitted changes: " + (status.data.dirty ? "yes" : "no"));
    (status.data.pending || []).forEach((entry) => lines.push(`  ${entry.code} ${entry.path}`));
    if ((status.data.conflicts || []).length) lines.push("Conflicts: " + status.data.conflicts.join(", "));
    lines.push(status.data.note || "");
  }
  if (merges.ok) {
    lines.push("", "Recent merges:");
    (merges.data.merges || []).forEach((merge) => lines.push(`  ${merge.commit} ${merge.author}: ${merge.subject}`));
  }
  box.textContent = lines.join("\n");
}

async function loadCollabActivity() {
  const project = collabProjectId();
  const type = $("collabActivityType")?.value.trim() || "";
  const suffix = (project ? "&project=" + encodeURIComponent(project) : "") + (type ? "&type=" + encodeURIComponent(type) : "");
  const result = await collabApi("/api/collab/activity?limit=100" + suffix);
  if (!result.ok) {
    devopsTable("collabActivity", ["Activity"], []);
    return;
  }
  devopsTable(
    "collabActivity",
    ["Actor", "Event", "Detail", "When"],
    (result.data.activity || []).map((entry) => [
      entry.actor,
      entry.type,
      entry.detail,
      new Date(entry.createdAt * 1000).toLocaleString(),
    ])
  );
}

async function shareCollabProject() {
  const projectId = $("collabLocalProject").value;
  if (!projectId) {
    collabNote("Open or create a local project first.");
    return;
  }
  const result = await collabApi("/api/collab/projects", {
    method: "POST",
    body: JSON.stringify({ projectId, members: [] }),
  });
  collabNote(result.ok ? "Project shared. Add project members from the members card." : result.data.error || "The project was not shared.");
  if (result.ok) await loadCollab();
}

async function loadCollab() {
  try {
    await ensureCollabToken();
    const [report, members, roles, localProjects, teams, me, organizations] = await Promise.all([
      collabApi("/api/collab/report"),
      collabApi("/api/collab/members"),
      api("/api/mission-roles"),
      api("/api/projects"),
      collabApi("/api/collab/teams"),
      collabApi("/api/collab/me"),
      collabApi("/api/collab/organizations"),
    ]);
    if (!report.ok) {
      collabNote(report.data.error || "The collaboration report could not be read.");
      return;
    }
    state.collabReport = report.data;
    state.collabMembers = members.ok ? members.data.members || [] : [];
    state.collabTeams = teams.ok ? teams.data.teams || [] : [];
    state.collabLocalProjects = localProjects.ok ? localProjects.data.projects || [] : [];
    state.collabRoles = roles.ok ? roles.data.roles || [] : [];
    state.collabMe = me.ok ? me.data : null;
    state.collabOrganizations = organizations.ok ? organizations.data.organizations || [] : [];
    wireCollab();
    renderCollabOverview();
    renderCollabOrganizations();
    renderCollabMembers();
    const roleSelect = $("collabTaskAgent");
    if (roleSelect) {
      const current = roleSelect.value;
      roleSelect.replaceChildren();
      const none = document.createElement("option");
      none.value = "";
      none.textContent = "no agent";
      roleSelect.appendChild(none);
      (state.collabRoles || []).forEach((role) => {
        if (!role.enabled) return;
        const option = document.createElement("option");
        option.value = role.id;
        option.textContent = role.name + " (" + role.id + ")";
        roleSelect.appendChild(option);
      });
      if (current) roleSelect.value = current;
    }
    const reviewerSelect = $("collabReviewReviewer");
    if (reviewerSelect) {
      const current = reviewerSelect.value;
      reviewerSelect.replaceChildren();
      const any = document.createElement("option");
      any.value = "";
      any.textContent = "any project member";
      reviewerSelect.appendChild(any);
      (state.collabMembers || []).forEach((member) => {
        if (member.role === "owner") return;
        const option = document.createElement("option");
        option.value = member.id;
        option.textContent = member.displayName || member.handle;
        reviewerSelect.appendChild(option);
      });
      if (current) reviewerSelect.value = current;
    }
    const local = $("collabLocalProject");
    if (local) {
      const current = local.value;
      local.replaceChildren();
      (state.collabLocalProjects || []).forEach((project) => {
        const option = document.createElement("option");
        option.value = project.id;
        option.textContent = project.name;
        local.appendChild(option);
      });
      if (current) local.value = current;
    }
    await Promise.all([
      loadCollabProjectMembers(),
      loadCollabTasks(),
      loadCollabReviews(),
      loadCollabNotifications(),
      loadCollabKnowledge(),
      loadCollabThreads(),
      loadCollabGit(),
      loadCollabActivity(),
    ]);
    startCollabLive();
  } catch (error) {
    collabNote(error.message || "Collaboration is unavailable.");
  }
}

let collabRefreshTimer = null;
function refreshCollabSoon() {
  if (state.view !== "collab") return;
  clearTimeout(collabRefreshTimer);
  collabRefreshTimer = setTimeout(() => {
    if (state.view === "collab") void loadCollab();
  }, 1200);
}

function startCollabLive() {
  if (state.collabLive || !state.collabToken) return;
  try {
    const source = new EventSource("/api/collab/events?token=" + encodeURIComponent(state.collabToken));
    source.addEventListener("collab-changed", () => refreshCollabSoon());
    state.collabLive = source;
  } catch {}
  if (!state.collabHeartbeat) {
    state.collabHeartbeat = setInterval(() => {
      if (state.view !== "collab" || !state.collabToken) return;
      void collabApi("/api/collab/presence/heartbeat", {
        method: "POST",
        body: JSON.stringify({ project: collabProjectId() }),
      });
    }, 30000);
  }
}

function stopCollabLive() {
  if (state.collabLive) {
    state.collabLive.close();
    state.collabLive = null;
  }
  if (state.collabHeartbeat) {
    clearInterval(state.collabHeartbeat);
    state.collabHeartbeat = null;
  }
  clearTimeout(collabRefreshTimer);
}

function wireCollab() {
  if (state.collabWired) return;
  state.collabWired = true;
  $("collabRefresh")?.addEventListener("click", () => void loadCollab());
  $("collabProjectSelect")?.addEventListener("change", () => {
    state.collabProject = collabProjectId();
    void Promise.all([
      loadCollabProjectMembers(),
      loadCollabTasks(),
      loadCollabReviews(),
      loadCollabKnowledge(),
      loadCollabThreads(),
      loadCollabGit(),
      loadCollabActivity(),
    ]);
  });
  $("collabOrgSwitch")?.addEventListener("click", () => switchCollabOrg($("collabOrgSelect").value));
  $("collabOrgCreate")?.addEventListener("click", () => void createCollabOrg());
  $("collabTeamCreate")?.addEventListener("click", () => void createCollabTeam());
  $("collabTaskAdd")?.addEventListener("click", () => void addCollabTask());
  $("collabReviewAdd")?.addEventListener("click", () => void addCollabReview());
  $("collabInvite")?.addEventListener("click", () => void inviteCollabMember());
  $("collabKnowledgeAdd")?.addEventListener("click", () => void addCollabKnowledge());
  $("collabKnowledgeSearch")?.addEventListener("input", () => void loadCollabKnowledge());
  $("collabThreadAdd")?.addEventListener("click", () => void addCollabThread());
  $("collabMessageSend")?.addEventListener("click", () => void sendCollabMessage());
  $("collabReadAll")?.addEventListener("click", () => void readAllCollabNotifications());
  $("collabShare")?.addEventListener("click", () => void shareCollabProject());
  $("collabProjectMemberAdd")?.addEventListener("click", () => void addCollabProjectMember());
  $("collabProjectTransfer")?.addEventListener("click", () => void transferCollabProject());
  $("collabActivityFilter")?.addEventListener("click", () => void loadCollabActivity());
}

/* ---- permissions: saved rules and what they decided lately --------- */

function permissionScopeLabel(scope) {
  return { once: "Once", session: "This session", project: "Project", always: "Always" }[scope] || scope;
}

function renderPermissionActions() {
  const select = $("permAction");
  if (!select || !state.permissions.actions.length) return;
  if (select.options.length === state.permissions.actions.length) return;
  select.replaceChildren();
  state.permissions.actions.forEach((action) => {
    const option = document.createElement("option");
    option.value = action.id;
    option.textContent = action.id;
    option.title = `${action.description} Default: ${action.default}.`;
    select.appendChild(option);
  });
}

function renderPermissionRules() {
  const host = $("permRules");
  if (!host) return;
  host.replaceChildren();
  if (!state.permissions.rules.length) {
    const note = document.createElement("p");
    note.className = "empty-note";
    note.textContent = "No rules saved. Every action runs at its default: reads allowed, writes and commands ask first.";
    host.appendChild(note);
    return;
  }
  state.permissions.rules.forEach((rule) => {
    const row = document.createElement("div");
    row.className = "skill-row";
    const main = document.createElement("div");
    main.className = "skill-main";
    const strong = document.createElement("strong");
    strong.textContent = `${rule.action} · ${rule.target || "any target"}`;
    const detail = document.createElement("p");
    detail.textContent = `${permissionScopeLabel(rule.scope)} · ${rule.project ? `project ${rule.project}` : "every project"}`;
    main.append(strong, detail);
    const side = document.createElement("div");
    side.className = "skill-side";
    const badge = document.createElement("span");
    badge.className = `badge ${rule.decision}`;
    badge.textContent = rule.decision;
    const revoke = document.createElement("button");
    revoke.type = "button";
    revoke.className = "btn btn-quiet btn-small";
    revoke.textContent = "Revoke";
    revoke.addEventListener("click", async () => {
      revoke.disabled = true;
      const result = await api("/api/permissions/revoke", {
        method: "POST",
        body: JSON.stringify({ action: rule.action, target: rule.target, scope: rule.scope, project: rule.project }),
      });
      if (!result.ok) toast(result.data.error || "Could not revoke that rule.");
      else toast(`Revoked ${rule.action}${rule.target ? ` on ${rule.target}` : ""}.`);
      await loadPermissions();
    });
    side.append(badge, revoke);
    row.appendChild(main);
    row.appendChild(side);
    host.appendChild(row);
  });
}

async function loadPermissionAudit() {
  const host = $("permAudit");
  if (!host) return;
  const result = await api("/api/permissions/audit?limit=25");
  host.replaceChildren();
  if (!result.ok) {
    const note = document.createElement("p");
    note.className = "empty-note";
    note.textContent = result.data.error || "Could not read the audit trail.";
    host.appendChild(note);
    return;
  }
  const entries = result.data.entries || [];
  if (!entries.length) {
    const note = document.createElement("p");
    note.className = "empty-note";
    note.textContent = "Nothing decided yet.";
    host.appendChild(note);
    return;
  }
  entries.forEach((entry) => {
    const item = document.createElement("li");
    const time = document.createElement("time");
    time.textContent = new Date(entry.created_at * 1000).toLocaleString();
    const what = document.createElement("span");
    what.textContent = `${entry.action} ${entry.target || "any target"} — ${entry.decision}`;
    const detail = document.createElement("span");
    detail.className = "perm-audit-detail";
    detail.textContent = entry.detail;
    item.append(time, what, detail);
    host.appendChild(item);
  });
}

async function loadPermissions() {
  const result = await api("/api/permissions");
  if (!result.ok) {
    const host = $("permRules");
    host.replaceChildren();
    const note = document.createElement("p");
    note.className = "empty-note";
    note.textContent = result.data.error || "Could not read permission rules.";
    host.appendChild(note);
    return;
  }
  state.permissions = { actions: result.data.actions || [], rules: result.data.rules || [] };
  renderPermissionActions();
  renderPermissionRules();
  void loadPermissionAudit();
}

/* ---- Diagnostics: the app's own records, projected ---------------- */

/* Phase 17: one timeline over the tables the app already writes. The server
   does the projection and the redaction; this only formats what it returns, so
   the panel cannot show a fact the backend did not record. */
async function loadDiagnostics() {
  const host = $("diagEvents");
  if (!host) return;
  // The process log and the readiness answer are independent of the timeline
  // query, so they load too.
  void loadProcessLog();
  void loadReadiness();
  const limitInput = $("diagLimit");
  const limit = Math.max(10, Math.min(500, Number(limitInput && limitInput.value) || 100));
  if (limitInput) limitInput.value = String(limit);
  const area = $("diagArea") ? $("diagArea").value : "";
  const query = `?limit=${limit}${area ? `&area=${encodeURIComponent(area)}` : ""}`;
  const result = await api(`/api/diagnostics${query}`);
  host.replaceChildren();
  const summaryLine = $("diagSummary");
  if (!result.ok) {
    const message = result.data.error || "Could not read the diagnostics timeline.";
    if (summaryLine) summaryLine.textContent = "";
    host.appendChild(pageNote(message));
    return;
  }
  const summary = result.data.summary || {};
  if (summaryLine) summaryLine.textContent = diagnosticsSummaryLine(summary);
  const events = Array.isArray(result.data.events) ? result.data.events : [];
  if (!events.length) {
    host.appendChild(pageNote("Nothing recorded in this area yet. The timeline fills as you chat, run agents and touch privileged actions."));
    return;
  }
  events.forEach((entry) => {
    const item = document.createElement("li");
    const time = document.createElement("time");
    time.textContent = entry.at ? new Date(entry.at * 1000).toLocaleTimeString() : "";
    const what = document.createElement("span");
    what.className = `diag-row diag-${entry.level || "info"}`;
    what.textContent = `${entry.area} · ${entry.event}`;
    const detail = document.createElement("span");
    detail.className = "perm-audit-detail";
    const short = entry.correlation ? String(entry.correlation).slice(0, 8) : "";
    const call = entry.request_id ? `req ${String(entry.request_id).slice(0, 12)}` : "";
    detail.textContent = [short ? `#${short}` : "", call, entry.detail]
      .filter(Boolean)
      .join(" · ");
    item.append(time, what, detail);
    host.appendChild(item);
  });
}

/* Readiness is the server's own verdict over cheap local checks; the browser
   does not re-derive it, so the panel cannot claim a state the backend did not
   verify. */
async function loadReadiness() {
  const host = $("readyChecks");
  if (!host) return;
  const result = await api("/api/ready");
  host.replaceChildren();
  const verdict = $("readyVerdict");
  if (!result.ok) {
    if (verdict) verdict.textContent = "";
    host.appendChild(pageNote(result.data.error || "Could not read the readiness checks."));
    return;
  }
  if (verdict) {
    verdict.textContent = result.data.ready
      ? "Ready: every required check passed."
      : "Not ready: a required check failed.";
  }
  (Array.isArray(result.data.checks) ? result.data.checks : []).forEach((entry) => {
    const item = document.createElement("li");
    const what = document.createElement("span");
    what.className = `diag-row diag-${entry.ok ? "info" : entry.required ? "error" : "warn"}`;
    what.textContent = `${entry.name}${entry.required ? "" : " (optional)"}`;
    const detail = document.createElement("span");
    detail.className = "perm-audit-detail";
    detail.textContent = entry.detail || "";
    item.append(what, detail);
    host.appendChild(item);
  });
}

/* The process log is the one record written before a database row exists. The
   server has already redacted and clipped it; this only formats it. */
async function loadProcessLog() {
  const host = $("diagLog");
  if (!host) return;
  const result = await api("/api/diagnostics/log?limit=100");
  host.replaceChildren();
  if (!result.ok) {
    host.appendChild(pageNote(result.data.error || "Could not read the process log."));
    return;
  }
  const pathLine = $("diagLogPath");
  if (pathLine && result.data.path) pathLine.textContent = result.data.path;
  const records = Array.isArray(result.data.records) ? result.data.records : [];
  if (!records.length) {
    host.appendChild(pageNote("Nothing written yet. The log fills as Studio starts routers, refuses actions and finishes runs."));
    return;
  }
  records.forEach((entry) => {
    const item = document.createElement("li");
    const time = document.createElement("time");
    time.textContent = entry.at ? new Date(entry.at * 1000).toLocaleTimeString() : "";
    const what = document.createElement("span");
    what.className = `diag-row diag-${entry.level || "info"}`;
    what.textContent = `${entry.area} · ${entry.event}`;
    const detail = document.createElement("span");
    detail.className = "perm-audit-detail";
    const call = entry.request_id ? `req ${String(entry.request_id).slice(0, 12)}` : "";
    detail.textContent = [call, entry.detail].filter(Boolean).join(" · ");
    item.append(time, what, detail);
    host.appendChild(item);
  });
}

/* The bundle is generated server-side: the browser never assembles a payload
   that could then be blamed for what it contains. */
async function downloadDiagnosticsBundle() {
  const result = await api("/api/diagnostics/bundle");
  if (!result.ok) {
    toast(result.data.error || "Could not build a support bundle.");
    return;
  }
  const blob = new Blob([JSON.stringify(result.data, null, 2)], { type: "application/json" });
  const stamp = new Date().toISOString().replace(/[:.]/g, "-");
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = `sarthi-studio-support-${stamp}.json`;
  document.body.appendChild(link);
  link.click();
  link.remove();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
  toast("Support bundle saved. It holds no prompts, file bodies or key values.");
}

/* ---- MCP: servers, discovery and approved tool calls --------------- */

function mcpNotice(message, ok) {
  const box = $("mcpNotice");
  box.textContent = message;
  box.className = "notice " + (ok ? "success" : "error");
  box.classList.remove("hidden");
}

function mcpButton(label, onClick) {
  const button = document.createElement("button");
  button.type = "button";
  button.className = "btn btn-quiet btn-small";
  button.textContent = label;
  button.addEventListener("click", onClick);
  return button;
}

async function loadMcp() {
  const host = $("mcpServers");
  const [result, health] = await Promise.all([api("/api/mcp"), api("/api/mcp/health")]);
  host.replaceChildren();
  if (!result.ok) {
    const note = document.createElement("p");
    note.className = "empty-note";
    note.textContent = result.data.error || "Could not read the MCP registry.";
    host.appendChild(note);
    return;
  }
  state.mcp.servers = result.data.servers || [];
  if (health.ok) setMcpHealth(health.data.servers || []);
  renderMcpServers();
}

function setMcpHealth(rows) {
  state.mcp.health = {};
  rows.forEach((row) => {
    state.mcp.health[row.name] = row;
  });
}

function mcpHealthBadge(report) {
  const badge = document.createElement("span");
  const health = report ? report.health : "unknown";
  badge.className = "badge" + (health === "healthy" ? " on" : "");
  badge.textContent =
    health === "healthy" ? "Healthy" : health === "unhealthy" ? "Unhealthy" : "Not checked";
  return badge;
}

/* Health is this process's own observation, so it says what was seen and when,
   never a guess. A failed check keeps the reason the handshake failed. */
function mcpHealthLine(report) {
  const line = document.createElement("small");
  line.className = "skill-path";
  if (!report || report.health === "unknown") {
    line.textContent = "Never contacted in this session. Test it or press Check health.";
    return line;
  }
  if (report.health === "unhealthy") {
    line.textContent = `Last check failed: ${report.error || "no reason given"}`;
    return line;
  }
  const parts = [];
  if (report.version) parts.push(`server ${report.version}`);
  if (report.protocol) parts.push(`protocol ${report.protocol}`);
  parts.push(`${report.tools} tool${report.tools === 1 ? "" : "s"}`);
  if (report.latency_ms) parts.push(`${report.latency_ms} ms`);
  if (report.checked_at) parts.push(new Date(report.checked_at * 1000).toLocaleTimeString());
  line.textContent = parts.join(" · ");
  return line;
}

function mcpLogBlock(name) {
  const entries = state.mcp.logs[name] || [];
  const box = document.createElement("pre");
  box.className = "mcp-result mcp-log";
  box.textContent = entries.length
    ? entries
        .slice(-80)
        .map((entry) => {
          const at = new Date(entry.at * 1000).toLocaleTimeString();
          return `${at} ${entry.source === "server" ? "server" : "client"}: ${entry.text}`;
        })
        .join("\n")
    : "No output captured yet.";
  return box;
}

async function loadMcpLogs(name) {
  const result = await api(`/api/mcp/logs?name=${encodeURIComponent(name)}`);
  if (!result.ok) {
    mcpNotice(result.data.error || "Could not read those logs.", false);
    return;
  }
  state.mcp.logs[name] = result.data.entries || [];
}

async function toggleMcpLogs(name) {
  if (state.mcp.openLogs.has(name)) {
    state.mcp.openLogs.delete(name);
    renderMcpServers();
    return;
  }
  state.mcp.openLogs.add(name);
  await loadMcpLogs(name);
  renderMcpServers();
}

async function checkMcpHealth() {
  const result = await api("/api/mcp/health/check", {
    method: "POST",
    body: JSON.stringify({ approve: true }),
  });
  if (!result.ok) {
    mcpNotice(result.data.error || "The health check did not run.", false);
    return;
  }
  setMcpHealth(result.data.checked || []);
  const results = result.data.results || [];
  const failed = results.filter((entry) => !entry.ok);
  const skipped = result.data.skipped || [];
  for (const name of state.mcp.openLogs) await loadMcpLogs(name);
  renderMcpServers();
  const parts = [`${results.length - failed.length} healthy`];
  if (failed.length) parts.push(`${failed.length} failed`);
  if (skipped.length) parts.push(`${skipped.length} skipped by a saved rule`);
  mcpNotice(`Checked ${results.length} server${results.length === 1 ? "" : "s"}: ${parts.join(", ")}.`, !failed.length);
  if (failed.length) {
    mcpNotice(`Failed: ${failed.map((entry) => `${entry.name} — ${entry.error}`).join("; ")}`, false);
  }
}

async function renderMcpServers() {
  const host = $("mcpServers");
  host.replaceChildren();
  if (!state.mcp.servers.length) {
    const note = document.createElement("p");
    note.className = "empty-note";
    note.textContent = "No servers registered. Add one above with the command that starts it.";
    host.appendChild(note);
    return;
  }
  state.mcp.servers.forEach((server) => {
    const row = document.createElement("div");
    row.className = "skill-row" + (server.enabled ? "" : " off");
    const main = document.createElement("div");
    main.className = "skill-main";
    const strong = document.createElement("strong");
    strong.textContent = server.name;
    const line = document.createElement("p");
    line.textContent =
      server.transport && server.transport !== "stdio"
        ? `${server.transport} ${server.url}`
        : [server.command, ...(server.args || [])].join(" ");
    const meta = document.createElement("small");
    meta.className = "skill-path";
    const metaBits = [];
    if ((server.environment || []).length) {
      metaBits.push(`Environment: ${server.environment.join(", ")}`);
    }
    if ((server.headers || []).length) metaBits.push(`Headers: ${server.headers.join(", ")}`);
    meta.textContent = metaBits.length ? metaBits.join(" · ") : "No environment or headers set";
    main.append(strong, line, meta);
    const side = document.createElement("div");
    side.className = "skill-side";
    const report = state.mcp.health[server.name];
    const badge = document.createElement("span");
    badge.className = "badge" + (server.enabled ? " on" : "");
    badge.textContent = server.enabled ? "Enabled" : "Disabled";
    const actions = document.createElement("div");
    actions.className = "mcp-actions";
    actions.append(
      mcpButton("Edit", () => editMcpServer(server)),
      mcpButton("Test", () => void testMcpServer(server.name)),
      mcpButton("Disconnect", () => void disconnectMcpServer(server.name)),
      mcpButton("Logs", () => void toggleMcpLogs(server.name)),
      mcpButton("Remove", () => void removeMcpServer(server.name)),
    );
    if (server.transport && server.transport !== "stdio") {
      actions.append(oauthButton(server.name, state.mcp.oauth[server.name]));
    }
    main.append(mcpHealthLine(report));
    if (server.transport && server.transport !== "stdio") {
      main.append(mcpOAuthLine(server.name, state.mcp.oauth[server.name]));
    }
    side.append(badge, mcpHealthBadge(report), actions);
    row.append(main, side);
    host.appendChild(row);
    if (state.mcp.openLogs.has(server.name)) host.appendChild(mcpLogBlock(server.name));
  });
  // Fill the OAuth badge without blocking the panel on the round trips.
  for (const server of state.mcp.servers) {
    if (server.transport !== "stdio" && !state.mcp.oauth[server.name]) {
      const result = await api(`/api/mcp/${encodeURIComponent(server.name)}/oauth/status`);
      if (result.ok) {
        state.mcp.oauth[server.name] = result.data;
      }
    }
  }
  if (state.mcp.servers.some((server) => server.transport !== "stdio")) renderMcpServers();
}

/* OAuth status for one remote server, from whatever the panel last learned.
   Until the status round trip lands, unknown means "sign in" shows anyway. */
function oauthState(name) {
  return state.mcp.oauth[name];
}

function oauthButton(name, status) {
  const authorized = status && status.authorized;
  const manual = status && status.manual_header;
  const label = authorized ? "Sign out" : manual ? "Sign in (header set)" : "Sign in";
  const button = mcpButton(label, () =>
    void (authorized ? forgetMcpOAuth(name) : startMcpOAuth(name)),
  );
  if (authorized || manual) button.setAttribute("title", "OAuth stored in this machine's credential store");
  return button;
}

function mcpOAuthLine(name, status) {
  const line = document.createElement("small");
  line.className = "skill-path";
  if (!status) {
    line.textContent = "Checking sign-in status…";
  } else if (status.manual_header) {
    line.textContent = "Using a hand-written authorization header; OAuth sign-in is not used here.";
  } else if (status.authorized) {
    const when = status.expires_at ? `; expires ${new Date(status.expires_at * 1000).toLocaleString()}` : "; expiry unknown";
    line.textContent = `Signed in with OAuth${when}`;
  } else if (status.registered) {
    line.textContent = "Registered with the OAuth server but not signed in.";
  } else if (status.transport) {
    line.textContent = "Not signed in; token-based tools will need a sign-in first.";
  } else {
    line.textContent = "Not signed in.";
  }
  return line;
}

async function startMcpOAuth(name) {
  const result = await api(`/api/mcp/${encodeURIComponent(name)}/oauth/start`, {
    method: "POST",
    body: JSON.stringify({ approve: true }),
  });
  if (!result.ok) {
    mcpNotice(result.data.error || "The sign-in did not finish.", false);
    return;
  }
  mcpNotice(result.data.message || `Signed in to ${name}.`, true);
  state.mcp.oauth[name] = { ...(state.mcp.oauth[name] || {}), ...result.data, authorized: true };
  await loadMcp();
}

async function forgetMcpOAuth(name) {
  const result = await api(`/api/mcp/${encodeURIComponent(name)}/oauth/forget`, {
    method: "POST",
    body: JSON.stringify({ name }),
  });
  if (!result.ok) {
    mcpNotice(result.data.error || "Could not remove those credentials.", false);
    return;
  }
  mcpNotice(`Removed ${result.data.message || "the saved credentials"}.`, true);
  state.mcp.oauth[name] = null;
  await loadMcp();
}

function editMcpServer(server) {
  $("mcpName").value = server.name;
  $("mcpTransport").value = server.transport || "stdio";
  $("mcpCommand").value = server.command;
  $("mcpUrl").value = server.url || "";
  $("mcpArgs").value = (server.args || []).join(" ");
  $("mcpEnv").value = "";
  $("mcpEnv").placeholder = (server.environment || []).length
    ? `Saved: ${server.environment.join(", ")} (leave blank to keep)`
    : "TOKEN=… , LOG=debug";
  $("mcpHeaders").value = "";
  $("mcpHeaders").placeholder = (server.headers || []).length
    ? `Saved: ${server.headers.join(", ")} (leave blank to keep)`
    : "Authorization=Bearer …";
  $("mcpEnabled").checked = server.enabled;
  mcpNotice(
    `Editing ${server.name}. Its saved environment and headers are kept unless you type new ones.`,
    true,
  );
}

/* One parser for both write-only maps: env is KEY=value, headers are
   Name=value, and neither value is ever returned by the API. */
function mcpPairs(text) {
  const pairs = {};
  for (const part of text.split(",")) {
    const trimmed = part.trim();
    if (!trimmed) continue;
    const at = trimmed.indexOf("=");
    if (at <= 0) return null;
    pairs[trimmed.slice(0, at).trim()] = trimmed.slice(at + 1);
  }
  return pairs;
}

async function saveMcpServer() {
  const name = $("mcpName").value.trim();
  const transport = $("mcpTransport").value;
  const command = $("mcpCommand").value.trim();
  const url = $("mcpUrl").value.trim();
  if (!name) {
    mcpNotice("A server needs a name.", false);
    return;
  }
  if (transport === "stdio" && !command) {
    mcpNotice("A stdio server needs a command to run.", false);
    return;
  }
  if (transport !== "stdio" && !/^https?:\/\/\S+$/.test(url)) {
    mcpNotice("A remote server needs an http:// or https:// URL.", false);
    return;
  }
  const payload = {
    name,
    transport,
    command,
    url,
    args: $("mcpArgs").value.trim() ? $("mcpArgs").value.trim().split(/\s+/) : [],
    enabled: $("mcpEnabled").checked,
  };
  const envText = $("mcpEnv").value.trim();
  if (envText) {
    const env = mcpPairs(envText);
    if (!env) {
      mcpNotice("Environment entries must look like KEY=value.", false);
      return;
    }
    payload.env = env;
  }
  const headerText = $("mcpHeaders").value.trim();
  if (headerText) {
    const headers = mcpPairs(headerText);
    if (!headers) {
      mcpNotice("Header entries must look like Name=value.", false);
      return;
    }
    payload.headers = headers;
  }
  const result = await api("/api/mcp/servers", { method: "POST", body: JSON.stringify(payload) });
  if (!result.ok) {
    mcpNotice(result.data.error || "Could not save that server.", false);
    return;
  }
  $("mcpEnv").value = "";
  mcpNotice(`Saved ${name}. Press Test to discover its tools.`, true);
  await loadMcp();
}

async function removeMcpServer(name) {
  const result = await api("/api/mcp/servers/remove", { method: "POST", body: JSON.stringify({ name }) });
  if (!result.ok) {
    mcpNotice(result.data.error || "Could not remove that server.", false);
    return;
  }
  if (state.mcp.target && state.mcp.target.server === name) {
    state.mcp.target = null;
    state.mcp.tools = [];
    renderMcpTools();
  }
  mcpNotice(`Removed ${name}.`, true);
  await loadMcp();
}

async function disconnectMcpServer(name) {
  const result = await api(`/api/mcp/${encodeURIComponent(name)}/disconnect`, {
    method: "POST",
    body: "{}",
  });
  if (!result.ok) {
    mcpNotice(result.data.error || "Could not disconnect that server.", false);
    return;
  }
  mcpNotice(
    result.data.disconnected
      ? `Disconnected ${name}. Its settings are kept; Test reconnects.`
      : `${name} had no warm session.`,
    true,
  );
  await loadMcp();
}

async function testMcpServer(name) {
  // The Test button is the approval: a deliberate click that starts a process
  // the user registered themselves.
  const result = await api("/api/mcp/test", {
    method: "POST",
    body: JSON.stringify({ name, approve: true }),
  });
  if (!result.ok) {
    mcpNotice(result.data.error || "The server did not answer.", false);
    return;
  }
  state.mcp.tools = result.data.tools || [];
  state.mcp.resources = result.data.resources || [];
  state.mcp.prompts = result.data.prompts || [];
  state.mcp.target = { server: name, tool: null };
  renderMcpTools();
  const count = state.mcp.tools.length;
  const resourceCount = state.mcp.resources.length;
  const promptCount = state.mcp.prompts.length;
  mcpNotice(`${name} answered with ${count} tool${count === 1 ? "" : "s"}, ${resourceCount} resource${resourceCount === 1 ? "" : "s"} and ${promptCount} prompt${promptCount === 1 ? "" : "s"}.`, true);
  await loadMcp();
}

/* Pre-fill only what the schema says is required, with the right shape for
   each declared type, so the field starts as a valid guess, not a blank. */
function mcpArgumentTemplate(schema) {
  const properties = (schema && schema.properties) || {};
  const required = new Set((schema && schema.required) || []);
  const template = {};
  Object.keys(properties).forEach((key) => {
    if (!required.has(key)) return;
    const type = properties[key].type;
    if (type === "number" || type === "integer") template[key] = 0;
    else if (type === "boolean") template[key] = false;
    else if (type === "array") template[key] = [];
    else if (type === "object") template[key] = {};
    else template[key] = "";
  });
  return template;
}

function renderMcpExtras() {
  const host = $("mcpExtras");
  if (!host) return;
  host.replaceChildren();
  if (!state.mcp.resources.length && !state.mcp.prompts.length) return;
  const add = (title, rows, describe) => {
    if (!rows.length) return;
    const heading = document.createElement("h3");
    heading.textContent = title;
    host.appendChild(heading);
    rows.forEach((item) => {
      const row = document.createElement("div");
      row.className = "mcp-tool";
      const head = document.createElement("strong");
      head.textContent = item.name || item.uri || "unnamed";
      const body = document.createElement("p");
      body.textContent = item.description || "No description.";
      const meta = document.createElement("small");
      meta.textContent = describe(item);
      row.append(head, body, meta);
      host.appendChild(row);
    });
  };
  add("Resources (metadata only)", state.mcp.resources, (item) => [item.uri, item.mime_type].filter(Boolean).join(" · "));
  add("Prompts (metadata only)", state.mcp.prompts, (item) => (item.arguments && item.arguments.length ? `Arguments: ${item.arguments.join(", ")}` : "No arguments"));
}

function renderMcpTools() {
  const host = $("mcpTools");
  host.replaceChildren();
  if (!state.mcp.tools.length) {
    const note = document.createElement("p");
    note.className = "empty-note";
    note.textContent = state.mcp.target
      ? "That server listed no tools."
      : "Test a server to see the tools it offers.";
    host.appendChild(note);
    renderMcpExtras();
    return;
  }
  state.mcp.tools.forEach((tool) => {
    const row = document.createElement("div");
    const picked = Boolean(state.mcp.target && state.mcp.target.tool === tool.name);
    row.className = "mcp-tool" + (picked ? " picked" : "");
    const head = document.createElement("strong");
    head.textContent = tool.name;
    const body = document.createElement("p");
    body.textContent = tool.description || "No description.";
    const required = (tool.input_schema && tool.input_schema.required) || [];
    const meta = document.createElement("small");
    meta.textContent = required.length
      ? `Required: ${required.join(", ")}`
      : "No required arguments";
    row.append(head, body, meta);
    row.addEventListener("click", () => {
      state.mcp.target = {
        server: state.mcp.target ? state.mcp.target.server : null,
        tool: tool.name,
      };
      $("mcpArgsJson").value = JSON.stringify(mcpArgumentTemplate(tool.input_schema), null, 2);
      $("mcpResult").classList.add("hidden");
      const button = $("mcpCall");
      button.textContent = "Call tool";
      delete button.dataset.approve;
      renderMcpTools();
    });
    host.appendChild(row);
  });
  renderMcpExtras();
}

async function callMcpTool() {
  const target = state.mcp.target || {};
  const button = $("mcpCall");
  const approve = button.dataset.approve === "1";
  if (!target.server || !target.tool) {
    mcpNotice("Test a server and pick a tool first.", false);
    return;
  }
  let args;
  const raw = $("mcpArgsJson").value.trim();
  try {
    args = raw ? JSON.parse(raw) : {};
  } catch {
    mcpNotice("Arguments must be valid JSON.", false);
    return;
  }
  const result = await api("/api/mcp/call", {
    method: "POST",
    body: JSON.stringify({ server: target.server, tool: target.tool, arguments: args, approve }),
  });
  // The store answered "ask": the next click is the approval, not a silent retry.
  if (result.status === 409 && result.data.needs_approval) {
    mcpNotice(`${target.server}.${target.tool} needs approval before it runs.`, false);
    button.textContent = "Approve and call";
    button.dataset.approve = "1";
    return;
  }
  button.textContent = "Call tool";
  delete button.dataset.approve;
  if (!result.ok) {
    mcpNotice(result.data.error || "The tool call failed.", false);
    return;
  }
  const box = $("mcpResult");
  box.textContent = result.data.text || "(the result carried no text)";
  box.classList.remove("hidden");
  mcpNotice(`${target.server}.${target.tool} returned.`, true);
}

async function addPermissionRule() {
  const action = $("permAction").value;
  const decision = $("permDecision").value;
  const scope = $("permScope").value;
  const target = $("permTarget").value.trim();
  if (!action) {
    toast("Pick an action first.");
    return;
  }
  if (scope === "project" && !state.activeProjectId) {
    toast("Open a project before saving a project-scoped rule.");
    return;
  }
  const result = await api("/api/permissions/grant", {
    method: "POST",
    body: JSON.stringify({
      action,
      target,
      decision,
      scope,
      project: scope === "project" ? state.activeProjectId : "",
    }),
  });
  if (!result.ok) {
    toast(result.data.error || "Could not save that rule.");
    return;
  }
  $("permTarget").value = "";
  toast(`Saved: ${decision} ${action}${target ? ` on ${target}` : ""}.`);
  await loadPermissions();
}

function settingsNotice(message, ok) {
  // Each settings section owns its notice. Showing the message in the section
  // the user is actually looking at avoids writing into a hidden panel.
  const active = document.querySelector(".settings-section:not(.hidden)");
  const local = active && active.querySelector(".notice");
  const box = local || $("settingsMessage");
  if (!box) return;
  box.textContent = message;
  box.className = "notice " + (ok ? "success" : "error");
}

/* ---- commands saved for the Run panel ---------------------------- */

// One line per saved command: `name :: command`. The separator is `::` because a
// shell command uses `=`, `|` and `;` freely while a name never needs it. This
// only decides what the form sends: the server re-validates every entry, and a
// line without either half is dropped rather than guessed at.
function parseCommandPresets(text) {
  const presets = [];
  String(text || "").split("\n").forEach((line) => {
    const at = line.indexOf("::");
    if (at < 0) return;
    const label = line.slice(0, at).trim();
    const command = line.slice(at + 2).trim();
    if (!label || !command) return;
    presets.push({ label, command });
  });
  return presets;
}

function formatCommandPresets(list) {
  return (list || [])
    .map((preset) => `${preset.label || ""} :: ${preset.command || ""}`)
    .join("\n");
}

/* One language server per line, `language :: command`, mirroring the saved
   commands field so the server never has to guess what the user meant. */
function parseLanguageServers(text) {
  const servers = [];
  String(text || "")
    .split("\n")
    .forEach((line) => {
      const at = line.indexOf("::");
      if (at < 0) return;
      const language = line.slice(0, at).trim().toLowerCase();
      const command = line.slice(at + 2).trim();
      if (!language || !command) return;
      servers.push({ language, command });
    });
  return servers;
}

function formatLanguageServers(list) {
  return (list || [])
    .map((entry) => `${entry.language || ""} :: ${entry.command || ""}`)
    .join("\n");
}

async function saveSettings(event) {
  if (event) event.preventDefault();
  const payload = {
    base_url: $("baseUrl").value.trim(),
    model: $("model").value.trim() || "auto",
    context_budget_tokens: Number($("contextBudget").value) || state.contextBudget || 6000,
    run_token_budget: Number($("agentRunTokenBudget").value) || 0,
    history_messages: Number($("historyMessages").value) || 6,
    send_workspace_outline: $("sendOutline").checked,
    search_provider: $("searchProvider").value,
    search_base_url: $("searchBaseUrl") ? $("searchBaseUrl").value.trim() : "",
    privacy_exclusions: $("privacyExclusions").value.split(",").map((s) => s.trim()).filter(Boolean),
    adaptive_routing: $("adaptiveRouting").checked,
    cheap_model: $("cheapModel").value.trim(),
    strong_model: $("strongModel").value.trim(),
    openai_base_url: $("openaiBaseUrl").value.trim() || "https://api.openai.com/v1",
    thinking_level: $("thinkingLevel").value,
    run_thinking_level: $("runThinkingLevel").value,
    agent_model: $("agentModel").value.trim(),
    fallback_models: $("fallbackModels").value.split(",").map((s) => s.trim()).filter(Boolean),
    daily_budget_usd: Number($("dailyBudget").value) || 0,
    max_concurrent_runs: Number($("maxConcurrentRuns").value) || 2,
    command_presets: parseCommandPresets($("commandPresets").value),
    language_servers: parseLanguageServers($("languageServers").value),
  };
  $("adaptiveTiersRow").classList.toggle("hidden", !$("adaptiveRouting").checked);
  const key = $("apiKey").value.trim();
  if (key) payload.api_key = key;
  const openaiKey = $("openaiKey").value.trim();
  if (openaiKey) payload.openai_api_key = openaiKey;
  const searchKey = $("searchApiKey").value.trim();
  if (searchKey) payload.search_api_key = searchKey;
  const result = await api("/api/config", {
    method: "POST",
    confirmApproval: true,
    body: JSON.stringify(payload),
  });
  if (!result.ok) {
    settingsNotice(result.data.error || "Could not save settings.", false);
    return false;
  }
  state.model = result.data.model || payload.model;
  state.contextBudget = Number(result.data.context_budget_tokens) || payload.context_budget_tokens;
  $("modelChip").textContent = state.model;
  updateContextMeter();
  $("apiKey").value = "";
  $("apiKey").placeholder = "Saved key (leave blank to keep it)";
  if ($("openaiKey").value.trim()) {
    $("openaiKey").value = "";
    $("openaiKey").placeholder = "Saved key (leave blank to keep it)";
    $("openaiKeyStatus").textContent = "A platform key is saved locally. Leave the field blank to keep it.";
  }
  if ($("searchApiKey").value.trim()) {
    $("searchApiKey").value = "";
    $("searchApiKey").placeholder = "Saved key (leave blank to keep it)";
    $("searchKeyStatus").textContent = "A search key is saved. Leave the field blank to keep it.";
  }
  settingsNotice("Settings saved locally.", true);
  setConnection("ok", "Settings saved");
  void loadModels();
  return true;
}

async function testSearchConnection() {
  const saved = await saveSettings();
  if (!saved) return;
  const status = $("searchTestStatus");
  if (status) status.textContent = "Testing the search connection…";
  const result = await api("/api/search/test", { method: "POST", body: "{}" });
  if (result.ok && result.data.ok) {
    const message = result.data.message || "Search connection succeeded.";
    if (status) status.textContent = message;
    settingsNotice(message, true);
    toast(message);
  } else {
    const message = result.data.error || "Search connection failed.";
    if (status) status.textContent = message;
    settingsNotice(message, false);
  }
}

async function testConnection() {
  const saved = await saveSettings();
  if (!saved) return;
  const result = await api("/api/test", { method: "POST", body: "{}" });
  if (result.ok && result.data.ok) {
    settingsNotice(result.data.message, true);
    setConnection("ok", "Router connected");
    toast("Router connection successful.");
  } else {
    settingsNotice(result.data.error || "Connection test failed.", false);
    setConnection("bad", "Connection failed");
  }
}

/* Report the router's real state at launch. GET /api/router answers from the
   server's own probe, so a slow or missing upstream never blocks first paint. */
async function probeRouter() {
  const result = await api("/api/router");
  if (!result.ok) {
    setConnection("bad", "Router unreachable");
    return;
  }
  const status = result.data || {};
  if (status.reachable) {
    setConnection("ok", "Router connected");
  } else {
    setConnection("bad", "Router not running");
  }
}

/* Dashboard URL comes from the active preset: hosted providers have a known
   dashboard; self-hosted gateways (FreeLLMAPI, OmniRoute) host theirs at the
   gateway root (base URL without /v1). */
function providerDashboardUrl() {
  const baseUrl = $("baseUrl") ? $("baseUrl").value.trim() : "";
  const preset = presetForBaseUrl(baseUrl);
  if (preset && preset.dashboardUrl) return preset.dashboardUrl;
  if (preset || /:\d+\/v1\/?$/.test(baseUrl)) return baseUrl.replace(/\/v1\/?$/, "");
  if (/localhost|127\.0\.0\.1/.test(baseUrl)) return baseUrl.replace(/\/v1\/?$/, "");
  return null;
}

async function openProviderDashboard() {
  const url = providerDashboardUrl();
  if (!url) {
    toast("Pick a backend with a dashboard first (Settings → Connection).");
    return;
  }
  // window.open works in the browser UI; the desktop window can block popups,
  // so fall back to asking the server to open it.
  const opened = window.open(url, "_blank", "noopener,noreferrer");
  if (!opened) {
    const result = await api("/api/open", { method: "POST", body: JSON.stringify({ url }) });
    if (!result.ok) toast(result.data.error || "Could not open the dashboard.");
  }
}

/* ------------------------------------------------------------------ */
/* extension pages: workspaces, agents, integrations, artifacts, automation */
/* ------------------------------------------------------------------ */

function pageNote(message) {
  const note = document.createElement("p");
  note.className = "state";
  note.textContent = message;
  return note;
}

function rowButton(label, handler, dangerClass = "") {
  const button = document.createElement("button");
  button.type = "button";
  button.className = `tree-tool ${dangerClass}`.trim();
  button.textContent = label;
  button.addEventListener("click", handler);
  return button;
}

/* Workspaces: the same server-backed project list the switcher uses, with
   the open-folder controls from the Files pane collected in one place. */
async function renderWorkspaces() {
  const host = $("workspaceProjects");
  if (!host) return;
  host.replaceChildren();
  const result = await api("/api/projects");
  if (!result.ok) {
    host.appendChild(pageNote(result.data.error || "Projects unavailable."));
    return;
  }
  const projects = Array.isArray(result.data.projects) ? result.data.projects : [];
  if (!projects.length) {
    host.appendChild(pageNote("No projects yet. Create one and its contents are scoped server-side."));
  }
  projects.forEach((project) => {
    const row = document.createElement("div");
    row.className = "project-menu-item" + (project.id === state.activeProjectId ? " active" : "");
    const main = document.createElement("span");
    main.className = "project-menu-main";
    const strong = document.createElement("strong");
    strong.textContent = project.name + (project.archived ? " (archived)" : "");
    main.appendChild(strong);
    const small = document.createElement("small");
    small.textContent = (project.folder || "no folder") +
      (project.token_budget > 0 ? ` · ${formatCount(project.token_budget)} tokens/day` : "");
    main.appendChild(small);
    row.appendChild(main);
    const actions = document.createElement("span");
    actions.className = "project-menu-actions-row";
    if (!project.archived) actions.appendChild(rowButton("Switch", () => switchProject(project.id)));
    actions.appendChild(rowButton("Rename", () => renameProject(project)));
    actions.appendChild(rowButton("Budget", () => setProjectTokenBudget(project)));
    actions.appendChild(rowButton(project.archived ? "Unarchive" : "Archive", () => updateProject(project, { archived: !project.archived })));
    actions.appendChild(rowButton("Delete", () => deleteProject(project), "danger"));
    row.appendChild(actions);
    host.appendChild(row);
  });

  const openHost = $("workspaceOpen");
  if (!openHost) return;
  openHost.replaceChildren();
  const openFolderRow = document.createElement("div");
  openFolderRow.className = "project-menu-item";
  const openMain = document.createElement("span");
  openMain.className = "project-menu-main";
  const openStrong = document.createElement("strong");
  openStrong.textContent = state.workspace ? state.workspace.name : "No folder open";
  openMain.appendChild(openStrong);
  const openSmall = document.createElement("small");
  openSmall.textContent = state.workspace ? state.workspace.path : "Browse recent folders to reopen one.";
  openMain.appendChild(openSmall);
  openFolderRow.appendChild(openMain);
  const openActions = document.createElement("span");
  openActions.className = "project-menu-actions-row";
  openActions.appendChild(rowButton("Open folder…", openFolderDialog));
  if (state.workspace) openActions.appendChild(rowButton("Close", closeWorkspace, "danger"));
  openFolderRow.appendChild(openActions);
  openHost.appendChild(openFolderRow);
  state.recentFolders.slice(0, 5).forEach((path) => {
    openHost.appendChild(recentFolderRow(path));
  });
}

/* A recent path comes from the filesystem, so it is assigned as text instead of
   interpolated into markup: a folder name is not an HTML fragment. */
function recentFolderRow(path) {
  const row = document.createElement("div");
  row.className = "project-menu-item";
  const main = document.createElement("span");
  main.className = "project-menu-main";
  const small = document.createElement("small");
  small.title = path;
  small.textContent = path;
  main.appendChild(small);
  row.appendChild(main);
  row.appendChild(rowButton("Open", () => openWorkspacePath(path)));
  return row;
}

/* Agents: the enabled skills as runnable agents. Attaching flips the same
   `activeSkillId` state the composer chip reads, so chat and this page agree. */
function renderAgents() {
  const host = $("agentsList");
  if (!host) return;
  host.replaceChildren();
  const usable = state.skills.filter((skill) => !skillError(skill) && skill.enabled !== false && skill.compatible !== false);

  // Controls: search box + per-page count, above the list, survive page and
  // query changes for this session via state.agentsQuery.
  if (state.agentsQuery == null) {
    let perPage = 10;
    try { perPage = Number(localStorage.getItem("freeai-agents-per-page")) || 10; } catch { /* private mode */ }
    state.agentsQuery = { query: "", page: 1, perPage: Math.min(Math.max(perPage, 1), 50) };
  }
  if (!host.querySelector(".agents-controls")) {
    const controls = document.createElement("div");
    controls.className = "agents-controls";
    const search = document.createElement("input");
    search.type = "search";
    search.className = "agents-search";
    search.placeholder = "Search agents by name or description…";
    search.value = state.agentsQuery.query;
    search.setAttribute("aria-label", "Search agents");
    search.addEventListener("input", () => {
      state.agentsQuery.query = search.value.trim().toLowerCase();
      state.agentsQuery.page = 1;
      renderAgents();
      // Keep typing focus sticky despite the re-render.
      const next = host.querySelector(".agents-search");
      if (next) { next.focus(); next.setSelectionRange(next.value.length, next.value.length); }
    });
    const per = document.createElement("label");
    per.className = "agents-per-page";
    per.textContent = "Per page";
    const select = document.createElement("select");
    for (const count of [10, 25, 50]) {
      const option = document.createElement("option");
      option.value = String(count);
      option.textContent = count;
      select.appendChild(option);
    }
    select.value = String(state.agentsQuery.perPage);
    select.addEventListener("change", () => {
      state.agentsQuery.perPage = Number(select.value) || 10;
      state.agentsQuery.page = 1;
      try { localStorage.setItem("freeai-agents-per-page", String(select.value)); } catch { /* private mode */ }
      renderAgents();
    });
    per.appendChild(select);
    controls.appendChild(search);
    controls.appendChild(per);
    host.appendChild(controls);
  }

  const filtered = usable.filter((skill) => {
    if (!state.agentsQuery.query) return true;
    const haystack = `${skill.id} ${skill.name || ""} ${skillDescription(skill)}`.toLowerCase();
    return haystack.includes(state.agentsQuery.query);
  });
  const pages = Math.ceil(filtered.length / state.agentsQuery.perPage) || 1;
  const page = Math.min(state.agentsQuery.page, pages);
  state.agentsQuery.page = page;
  const slice = filtered.slice((page - 1) * state.agentsQuery.perPage, page * state.agentsQuery.perPage);
  const count = document.createElement("p");
  count.className = "muted agents-count";
  count.textContent = `${filtered.length} agent${filtered.length === 1 ? "" : "s"}`;
  host.appendChild(count);

  if (!filtered.length) {
    host.appendChild(pageNote(state.agentsQuery.query
      ? `No agent matches "${state.agentsQuery.query}".`
      : "No enabled skills. Add a SKILL.md folder to this project, your config folder, or ~/.agents/skills, then enable it on the Skills page."));
    const pager = renderAgentsPager(pages, page, host);
    host.appendChild(pager);
    return;
  }
  const list = document.createElement("div");
  list.className = "skill-list";
  host.appendChild(list);
  slice.forEach((skill) => {
    const row = document.createElement("div");
    row.className = "skill-row" + (effectiveSkillId() === skill.id ? " active" : "");
    const main = document.createElement("div");
    main.className = "skill-main";
    const strong = document.createElement("strong");
    strong.textContent = (skill.name || skill.id) + (effectiveSkillId() === skill.id ? " — attached" : "");
    main.appendChild(strong);
    const desc = document.createElement("p");
    desc.textContent = skillDescription(skill) || "No description in SKILL.md.";
    main.appendChild(desc);
    const path = document.createElement("small");
    path.className = "skill-path";
    path.textContent = skill.path || "";
    main.appendChild(path);
    row.appendChild(main);
    const actions = document.createElement("span");
    actions.className = "project-menu-actions-row";
    actions.appendChild(rowButton("Inspect", () => openSkillDetail(skill.id)));
    actions.appendChild(rowButton(
      effectiveSkillId() === skill.id ? "Detach" : "Attach",
      () => {
        state.activeSkillId = effectiveSkillId() === skill.id ? null : skill.id;
        state.suggestedSkillId = null;
        renderSkillChip();
        renderAgents();
        toast(state.activeSkillId ? `${skill.name || skill.id} attached to your next message.` : "Skill detached.");
        setView("chat");
        // On narrow screens navigation closes the dock overlay; attaching an
        // agent is an explicit request for the chat, so bring it back.
        if (typeof setPanel === "function") setPanel("right", true);
      },
    ));
    row.appendChild(actions);
    list.appendChild(row);
  });
  host.appendChild(renderAgentsPager(pages, page, host));
}

function renderAgentsPager(pages, page, host) {
  const pager = document.createElement("div");
  pager.className = "usage-pager";
  const goto = (target) => { state.agentsQuery.page = target; renderAgents(); host.scrollIntoView({ block: "start" }); };
  const prev = document.createElement("button");
  prev.className = "pager-btn";
  prev.textContent = "‹ Prev";
  prev.disabled = page <= 1;
  prev.addEventListener("click", () => goto(page - 1));
  pager.appendChild(prev);
  const windowed = new Set([1, pages, page - 1, page, page + 1].filter((n) => n >= 1 && n <= pages));
  let last = 0;
  for (let number = 1; number <= pages; number++) {
    if (!windowed.has(number)) continue;
    if (last && number - last > 1) {
      const gap = document.createElement("span");
      gap.className = "pager-gap";
      gap.textContent = "…";
      pager.appendChild(gap);
    }
    const button = document.createElement("button");
    button.className = "pager-btn" + (number === page ? " active" : "");
    button.textContent = number;
    button.addEventListener("click", () => goto(number));
    pager.appendChild(button);
    last = number;
  }
  const next = document.createElement("button");
  next.className = "pager-btn";
  next.textContent = "Next ›";
  next.disabled = page >= pages;
  next.addEventListener("click", () => goto(page + 1));
  pager.appendChild(next);
  return pager;
}

/* Integrations: live status of everything Studio talks to, one tester per card. */
/* Each card: title, status note, then one or more actions (Test, Start, Stop). */
function integrationCard(title, status, note, actions = []) {
  const card = document.createElement("div");
  card.className = "project-menu-item";
  const main = document.createElement("span");
  main.className = "project-menu-main";
  const strong = document.createElement("strong");
  strong.textContent = title;
  main.appendChild(strong);
  const small = document.createElement("small");
  small.className = status === "ok" ? "ok" : "err";
  small.textContent = note;
  main.appendChild(small);
  card.appendChild(main);
  const row = document.createElement("span");
  row.className = "project-menu-actions-row";
  actions.forEach(([label, handler]) => row.appendChild(rowButton(label, handler)));
  card.appendChild(row);
  return card;
}

function activeBackendName() {
  const preset = presetForBaseUrl($("baseUrl").value.trim());
  return preset ? preset.name : "Custom backend";
}

async function loadIntegrations() {
  const host = $("integrationInventoryList");
  if (!host) return;
  host.replaceChildren();

  const router = await api("/api/router");
  const reachable = router.ok && router.data.reachable;
  const routerActions = [["Test", () => loadIntegrations()]];
  if (!reachable && router.ok && router.data.compose_dir) {
    routerActions.push(["Start", async () => {
      const started = await api("/api/router/start", { method: "POST", body: "{}" });
      toast(started.ok ? "Starting FreeLLMAPI…" : started.data.error || "Could not start.");
      setTimeout(loadIntegrations, 2500);
    }]);
  }
  host.appendChild(integrationCard(
    `${activeBackendName()} (active backend)`,
    reachable ? "ok" : "err",
    reachable ? router.data.message || "reachable" : (router.ok ? router.data.message || "not running" : "status call failed"),
    routerActions,
  ));

  const omni = await api("/api/omniroute");
  const omniUp = omni.ok && omni.data.reachable;
  const omniActions = [];
  if (omni.ok && !omniUp) {
    omniActions.push(["Start", async () => {
      const started = await api("/api/omniroute/start", { method: "POST", body: "{}" });
      toast(started.ok ? "Starting OmniRoute…" : started.data.error || "Could not start OmniRoute.");
      setTimeout(loadIntegrations, 2500);
    }]);
  }
  if (omni.ok && omni.data.owned_by_app) {
    omniActions.push(["Stop", async () => {
      const stopped = await api("/api/omniroute/stop", { method: "POST", body: "{}" });
      toast(stopped.ok ? "Stopping OmniRoute…" : stopped.data.error || "Could not stop OmniRoute.");
      setTimeout(loadIntegrations, 2500);
    }]);
  }
  omniActions.push(["Test", () => loadIntegrations()]);
  host.appendChild(integrationCard(
    "OmniRoute",
    omniUp ? "ok" : "err",
    omni.ok ? omni.data.message || (omniUp ? "reachable" : "not running") : "status call failed",
    omniActions,
  ));

  host.appendChild(integrationCard(
    "Workspace filesystem",
    state.workspace ? "ok" : "err",
    state.workspace ? `open: ${state.workspace.path}` : "no folder open",
    [["Test", () => toast(state.workspace ? `Workspace open at ${state.workspace.path}.` : "Open a folder from the Files page first.")]],
  ));
  const test = await api("/api/test", { method: "POST", body: "{}" });
  host.appendChild(integrationCard(
    "Chat completion round-trip",
    test.ok && test.data.ok ? "ok" : "err",
    test.ok && test.data.ok ? test.data.message || "round-trip succeeded" : test.data.error || "test failed",
    [["Test", testConnection]],
  ));
}

/* Artifacts: flat file list of the open folder, grouped by extension. */
async function renderArtifacts() {
  const host = $("artifactsList");
  if (!host) return;
  host.replaceChildren();
  if (!state.workspace) {
    host.appendChild(pageNote("Open a folder on the Files page to list its files here."));
    return;
  }
  const result = await api("/api/workspace/files");
  if (!result.ok) {
    host.appendChild(pageNote(result.data.error || "File listing failed."));
    return;
  }
  const groups = new Map();
  (result.data.files || []).forEach((file) => {
    const key = file.ext || "(no extension)";
    if (!groups.has(key)) groups.set(key, []);
    groups.get(key).push(file);
  });
  if (!groups.size) {
    host.appendChild(pageNote("No readable files in the open folder."));
    return;
  }
  [...groups.entries()].sort((a, b) => a[0].localeCompare(b[0])).forEach(([ext, files]) => {
    const row = document.createElement("div");
    row.className = "project-menu-item";
    const main = document.createElement("span");
    main.className = "project-menu-main";
    const strong = document.createElement("strong");
    strong.textContent = ext;
    main.appendChild(strong);
    const small = document.createElement("small");
    small.textContent = `${files.length} file${files.length === 1 ? "" : "s"}`;
    main.appendChild(small);
    row.appendChild(main);
    files.forEach((file) => {
      const openButton = document.createElement("button");
      openButton.type = "button";
      openButton.className = "tree-tool";
      openButton.textContent = file.path;
      openButton.title = `${file.path} (${file.size} bytes)`;
      openButton.addEventListener("click", () => openFile(file.path, { switchTo: true }));
      row.appendChild(openButton);
    });
    host.appendChild(row);
  });
  if (result.data.truncated) {
    const note = pageNote("Listing was cut at the entry limit — use the Files tree for the full picture.");
    host.appendChild(note);
  }
}

/* Automation: CRUD on saved workflows plus a one-button run that loads the
   prompt and optional skill into a fresh chat round. */
function renderWorkflows(workflows) {
  const host = $("automationList");
  if (!host) return;
  host.replaceChildren();
  if (!workflows.length) {
    host.appendChild(pageNote("No workflows saved yet. Save your first recipe with the button below."));
    return;
  }
  workflows.forEach((workflow) => {
    const row = document.createElement("div");
    row.className = "project-menu-item";
    const main = document.createElement("span");
    main.className = "project-menu-main";
    const strong = document.createElement("strong");
    strong.textContent = workflow.name;
    main.appendChild(strong);
    const nodes = Array.isArray(workflow.nodes) ? workflow.nodes : [];
    const schedule = workflow.everyMinutes > 0
      ? ` · every ${workflow.everyMinutes} min${workflow.nextRunAt ? ` (next ${new Date(workflow.nextRunAt * 1000).toLocaleTimeString()})` : ""}`
      : "";
    const small = document.createElement("small");
    small.textContent = (nodes.length
      ? `${nodes.length} nodes${workflow.prompt ? ` · ${workflow.prompt}` : ""}`
      : workflow.prompt) + schedule;
    small.title = workflow.prompt || "";
    main.appendChild(small);
    row.appendChild(main);
    const actions = document.createElement("span");
    actions.className = "project-menu-actions-row";
    if (nodes.length) actions.appendChild(rowButton("Start", () => startWorkflow(workflow)));
    actions.appendChild(rowButton(nodes.length ? "Load prompt" : "Run", () => runWorkflow(workflow)));
    if (workflow.skill) actions.appendChild(rowButton("Detach skill", () => editWorkflow(workflow, { skill: "" })));
    actions.appendChild(rowButton("Edit", () => editWorkflow(workflow)));
    actions.appendChild(rowButton("Export", () => exportWorkflow(workflow)));
    actions.appendChild(rowButton("Delete", () => deleteWorkflow(workflow), "danger"));
    row.appendChild(actions);
    host.appendChild(row);
  });
}

async function loadWorkflows() {
  const host = $("automationList");
  if (!host) return;
  const result = await api("/api/workflows");
  if (!result.ok) {
    host.replaceChildren();
    host.appendChild(pageNote(result.data.error || "Could not load workflows."));
    return;
  }
  renderWorkflows(Array.isArray(result.data.workflows) ? result.data.workflows : []);
  loadWorkflowRuns();
}

async function startWorkflow(workflow) {
  const result = await api(`/api/workflows/${encodeURIComponent(workflow.id)}/run`, { method: "POST", body: "{}" });
  if (!result.ok) {
    toast(result.data.error || "Could not start that workflow.");
    return;
  }
  const run = result.data.run || {};
  toast(`Workflow started${run.id ? ` as run ${String(run.id).slice(0, 8)}` : ""}.`);
  loadWorkflowRuns();
}

async function exportWorkflow(workflow) {
  const result = await api(`/api/workflows/${encodeURIComponent(workflow.id)}/export`);
  if (!result.ok) {
    toast(result.data.error || "Could not export that workflow.");
    return;
  }
  const bundle = new Blob([JSON.stringify(result.data, null, 2)], { type: "application/json" });
  const url = URL.createObjectURL(bundle);
  const link = document.createElement("a");
  link.href = url;
  link.download = `${String(workflow.name || "workflow")
    .replace(/[^a-z0-9]+/gi, "-")
    .replace(/^-+|-+$/g, "")
    .toLowerCase() || "workflow"}.json`;
  document.body.appendChild(link);
  link.click();
  link.remove();
  URL.revokeObjectURL(url);
}

function importWorkflowFile(file) {
  if (!file) return;
  const reader = new FileReader();
  reader.onload = async () => {
    let document;
    try {
      document = JSON.parse(String(reader.result));
    } catch (_error) {
      toast("That file is not valid JSON.");
      return;
    }
    const result = await api("/api/workflows/import", { method: "POST", body: JSON.stringify(document) });
    if (!result.ok) {
      toast(result.data.error || "Could not import that workflow.");
      return;
    }
    toast(`Imported "${result.data.workflow.name || "workflow"}".`);
    loadWorkflows();
  };
  reader.readAsText(file);
}

function renderWorkflowRuns(runs) {
  const host = $("automationRuns");
  if (!host) return;
  host.replaceChildren();
  if (!runs.length) {
    host.appendChild(pageNote("No workflow runs yet."));
    return;
  }
  runs.forEach((run) => {
    const row = document.createElement("div");
    row.className = "project-menu-item";
    const main = document.createElement("span");
    main.className = "project-menu-main";
    const strong = document.createElement("strong");
    strong.textContent = `${run.name || "workflow"} · ${run.status}`;
    main.appendChild(strong);
    const small = document.createElement("small");
    small.textContent = `${run.succeededSteps || 0}/${run.steps || 0} steps${run.error ? ` · ${run.error}` : ""}`;
    if (run.error) small.title = run.error;
    main.appendChild(small);
    row.appendChild(main);
    const actions = document.createElement("span");
    actions.className = "project-menu-actions-row";
    if (run.status === "waiting") {
      actions.appendChild(rowButton("Approve", () => decideWorkflowRun(run, true)));
      actions.appendChild(rowButton("Reject", () => decideWorkflowRun(run, false), "danger"));
    }
    if (run.status === "interrupted") {
      actions.appendChild(rowButton("Resume", () => resumeWorkflowRun(run)));
    }
    if (run.status === "running" || run.status === "waiting") {
      actions.appendChild(rowButton("Cancel", () => cancelWorkflowRun(run), "danger"));
    }
    row.appendChild(actions);
    host.appendChild(row);
  });
}

async function loadWorkflowRuns() {
  const host = $("automationRuns");
  if (!host) return;
  const result = await api("/api/workflow-runs?limit=10");
  if (!result.ok) {
    host.replaceChildren();
    host.appendChild(pageNote(result.data.error || "Could not load workflow runs."));
    return;
  }
  renderWorkflowRuns(Array.isArray(result.data.runs) ? result.data.runs : []);
}

async function decideWorkflowRun(run, approve) {
  const result = await api(`/api/workflow-runs/${encodeURIComponent(run.id)}/approve`, {
    method: "POST",
    body: JSON.stringify({ approve }),
  });
  if (!result.ok) {
    toast(result.data.error || "Could not answer that step.");
    return;
  }
  toast(approve ? "Step approved." : "Step rejected.");
  loadWorkflowRuns();
}

async function resumeWorkflowRun(run) {
  const result = await api(`/api/workflow-runs/${encodeURIComponent(run.id)}/resume`, { method: "POST", body: "{}" });
  if (!result.ok) {
    toast(result.data.error || "Could not resume that run.");
    return;
  }
  toast("Run resumed.");
  loadWorkflowRuns();
}

async function cancelWorkflowRun(run) {
  if (!confirm(`Cancel the workflow run "${run.name || "workflow"}"?`)) return;
  const result = await api(`/api/workflow-runs/${encodeURIComponent(run.id)}/cancel`, { method: "POST", body: "{}" });
  if (!result.ok) {
    toast(result.data.error || "Could not cancel that run.");
    return;
  }
  toast("Workflow cancelled.");
  loadWorkflowRuns();
}

function fillSkillOptions(selectedId) {
  const select = $("workflowSkill");
  if (!select) return;
  select.replaceChildren();
  const blank = document.createElement("option");
  blank.value = "";
  blank.textContent = "No skill";
  select.appendChild(blank);
  state.skills.filter((skill) => !skill.error && skill.enabled !== false && skill.compatible !== false).forEach((skill) => {
    const option = document.createElement("option");
    option.value = skill.id;
    option.textContent = skill.name || skill.id;
    if (skill.id === selectedId) option.selected = true;
    select.appendChild(option);
  });
}

function fillRunSkillOptions() {
  const select = $("runSkill");
  if (!select) return;
  const selected = select.value;
  select.replaceChildren();
  const blank = document.createElement("option");
  blank.value = "";
  blank.textContent = "No skill";
  select.appendChild(blank);
  state.skills.filter((skill) => !skill.error && skill.enabled !== false && skill.compatible !== false).forEach((skill) => {
    const option = document.createElement("option");
    option.value = skill.id;
    option.textContent = skill.name || skill.id;
    if (skill.id === selected) option.selected = true;
    select.appendChild(option);
  });
}

function editWorkflow(workflow, override = {}) {
  $("workflowName").value = workflow.name || "";
  $("workflowPrompt").value = workflow.prompt || "";
  const nodes = Array.isArray(workflow.nodes) ? workflow.nodes : [];
  workflowGraph = nodes;
  selectedWorkflowNode = "";
  if ($("workflowNodes")) $("workflowNodes").value = nodes.length ? JSON.stringify(nodes, null, 2) : "";
  if ($("workflowScheduleMinutes")) $("workflowScheduleMinutes").value = String(workflow.everyMinutes || 0);
  fillSkillOptions(override.skill != null ? override.skill : workflow.skill || "");
  $("workflowForm").dataset.editing = workflow.id || "";
  $("workflowForm").classList.remove("hidden");
  renderWorkflowCanvas();
  $("workflowName").focus();
}

async function deleteWorkflow(workflow) {
  if (!confirm(`Delete the workflow "${workflow.name}"?`)) return;
  const result = await api(`/api/workflows/${encodeURIComponent(workflow.id)}/delete`, { method: "POST", body: "{}" });
  if (!result.ok) {
    toast(result.data.error || "Could not delete that workflow.");
    return;
  }
  toast("Workflow deleted.");
  loadWorkflows();
}

async function runWorkflow(workflow) {
  state.activeSkillId = workflow.skill || null;
  state.suggestedSkillId = null;
  renderSkillChip();
  $("prompt").value = workflow.prompt;
  autoGrow($("prompt"));
  setView("chat");
  $("prompt").focus();
  toast(`${workflow.name} loaded — send when ready.`);
}

/* Workflow canvas: the stored graph as a diagram. It edits the same JSON the
   textarea holds, so the server stays the only validator, and a workflow saved
   before graphs existed simply renders an empty canvas. */
let workflowGraph = [];
// The positions the current canvas rendered, so a drag can move one card and redraw
// the edges that touch it without rebuilding the layer under the pointer.
let graphPositions = new Map();
let selectedWorkflowNode = "";
const GRAPH_NODE_WIDTH = 190;
const GRAPH_NODE_HEIGHT = 84;
const GRAPH_COLUMN = 240;
const GRAPH_ROW = 108;

function readWorkflowGraph() {
  const raw = $("workflowNodes") ? $("workflowNodes").value.trim() : "";
  if (!raw) return [];
  try {
    const parsed = JSON.parse(raw);
    if (!Array.isArray(parsed)) return null;
    return parsed.filter((node) => node && typeof node === "object" && !Array.isArray(node));
  } catch (_error) {
    return null;
  }
}

function graphDependencyIds(node) {
  const deps = Array.isArray(node.dependsOn) ? node.dependsOn : [];
  return deps
    .map((dep) => (typeof dep === "string" ? dep : String((dep && dep.id) || "")))
    .filter(Boolean);
}

function graphEdgeWhen(node, dependencyId) {
  const deps = Array.isArray(node.dependsOn) ? node.dependsOn : [];
  const edge = deps.find((dep) => (typeof dep === "string" ? dep : String((dep && dep.id) || "")) === dependencyId);
  return edge && typeof edge === "object" && edge.when === "failed" ? "failed" : "succeeded";
}

function graphDepth(id, byId, memo, trail) {
  if (memo.has(id)) return memo.get(id);
  if (trail.has(id)) return 0;
  trail.add(id);
  const node = byId.get(id);
  const deps = node ? graphDependencyIds(node).filter((dep) => byId.has(dep)) : [];
  const depth = deps.length ? 1 + Math.max(...deps.map((dep) => graphDepth(dep, byId, memo, trail))) : 0;
  trail.delete(id);
  memo.set(id, depth);
  return depth;
}

function graphLayout(nodes) {
  const byId = new Map(nodes.map((node) => [String(node.id || ""), node]));
  const memo = new Map();
  const columns = new Map();
  nodes.forEach((node) => {
    const id = String(node.id || "");
    if (!id) return;
    const depth = graphDepth(id, byId, memo, new Set());
    const column = columns.get(depth) || [];
    column.push(id);
    columns.set(depth, column);
  });
  const positions = new Map();
  columns.forEach((ids, depth) => {
    ids.forEach((id, index) => {
      positions.set(id, { x: 24 + depth * GRAPH_COLUMN, y: 24 + index * GRAPH_ROW });
    });
  });
  // A card the user dragged keeps where they put it; the dependency columns are
  // only the starting layout for a node that was never moved.
  nodes.forEach((node) => {
    const id = String(node.id || "");
    const stored = graphStoredPosition(node);
    if (id && stored) positions.set(id, stored);
  });
  return positions;
}

// A dragged node's own coordinates, or null when the canvas should place it.
function graphStoredPosition(node) {
  if (!node || node.x == null || node.y == null) return null;
  const x = Number(node.x);
  const y = Number(node.y);
  if (!Number.isFinite(x) || !Number.isFinite(y)) return null;
  return { x: Math.max(0, Math.round(x)), y: Math.max(0, Math.round(y)) };
}

// Where a drag ends: inside the canvas, in whole pixels.
function graphDragPosition(origin, dx, dy, bounds) {
  const maxX = Math.max(0, Number(bounds && bounds.width) || 0);
  const maxY = Math.max(0, Number(bounds && bounds.height) || 0);
  return {
    x: Math.round(Math.min(maxX, Math.max(0, origin.x + dx))),
    y: Math.round(Math.min(maxY, Math.max(0, origin.y + dy))),
  };
}

function graphTextInput(value, onCommit) {
  const input = document.createElement("input");
  input.type = "text";
  input.value = value;
  input.addEventListener("change", () => onCommit(input.value));
  return input;
}

function graphNumberInput(value, low, high, onCommit) {
  const input = document.createElement("input");
  input.type = "number";
  input.min = String(low);
  input.max = String(high);
  input.value = String(value);
  input.addEventListener("change", () => {
    onCommit(Math.min(high, Math.max(low, Number(input.value) || 0)));
  });
  return input;
}

function graphTextArea(value, onCommit) {
  const area = document.createElement("textarea");
  area.rows = 3;
  area.value = value;
  area.addEventListener("change", () => onCommit(area.value));
  return area;
}

function graphCheckbox(labelText, checked, onChange) {
  const wrap = document.createElement("span");
  wrap.className = "graph-check";
  const box = document.createElement("input");
  box.type = "checkbox";
  box.checked = checked;
  box.addEventListener("change", () => onChange(box.checked));
  const label = document.createElement("span");
  label.textContent = labelText;
  wrap.append(box, label);
  return wrap;
}

function graphSelect(options, value, onChange) {
  const select = document.createElement("select");
  options.forEach((option) => {
    const item = document.createElement("option");
    item.value = option.value;
    item.textContent = option.label;
    if (option.value === value) item.selected = true;
    select.appendChild(item);
  });
  select.addEventListener("change", () => onChange(select.value));
  return select;
}

function graphField(labelText, control) {
  const field = document.createElement("label");
  field.className = "field";
  const label = document.createElement("span");
  label.textContent = labelText;
  field.append(label, control);
  return field;
}

function syncWorkflowGraph() {
  if ($("workflowNodes")) {
    $("workflowNodes").value = workflowGraph.length ? JSON.stringify(workflowGraph, null, 2) : "";
  }
  renderWorkflowCanvas();
}

function updateWorkflowNode(nodeId, patch) {
  workflowGraph = workflowGraph.map((node) =>
    String(node.id || "") === String(nodeId) ? { ...node, ...patch } : node
  );
  syncWorkflowGraph();
}

function setWorkflowDependency(nodeId, dependencyId, on, when = "succeeded") {
  const node = workflowGraph.find((entry) => String(entry.id || "") === String(nodeId));
  if (!node) return;
  const deps = Array.isArray(node.dependsOn) ? node.dependsOn.slice() : [];
  const index = deps.findIndex(
    (dep) => (typeof dep === "string" ? dep : String((dep && dep.id) || "")) === dependencyId
  );
  if (on) {
    if (index >= 0) deps[index] = { id: dependencyId, when };
    else deps.push({ id: dependencyId, when });
  } else if (index >= 0) {
    deps.splice(index, 1);
  }
  updateWorkflowNode(nodeId, { dependsOn: deps });
}

function renameWorkflowNode(oldId, requested) {
  const next = requested.trim();
  if (!next || next === oldId) {
    renderWorkflowCanvas();
    return;
  }
  if (workflowGraph.some((node) => String(node.id || "") === next)) {
    toast(`Node id "${next}" is already used.`);
    renderWorkflowCanvas();
    return;
  }
  workflowGraph = workflowGraph
    .map((node) => (String(node.id || "") === oldId ? { ...node, id: next } : node))
    .map((node) => {
      if (!Array.isArray(node.dependsOn)) return node;
      return {
        ...node,
        dependsOn: node.dependsOn.map((dep) => {
          const depId = typeof dep === "string" ? dep : String((dep && dep.id) || "");
          if (depId !== oldId) return dep;
          return typeof dep === "string" ? next : { ...dep, id: next };
        }),
      };
    });
  selectedWorkflowNode = next;
  syncWorkflowGraph();
}

function addWorkflowNode(kind) {
  const ids = new Set(workflowGraph.map((node) => String(node.id || "")));
  let counter = workflowGraph.length + 1;
  let id = `${kind}-${counter}`;
  while (ids.has(id)) id = `${kind}-${++counter}`;
  const node = { id, kind, title: "" };
  if (kind === "agent") {
    Object.assign(node, { prompt: "", profile: "", retries: 1, autoApprove: false, allowWrites: true });
  } else if (kind === "condition") {
    node.expect = "succeeded";
  } else if (kind === "task") {
    node.note = "";
  }
  workflowGraph = workflowGraph.concat([node]);
  selectedWorkflowNode = id;
  syncWorkflowGraph();
}

function deleteWorkflowNode() {
  if (!selectedWorkflowNode) {
    toast("Select a node first.");
    return;
  }
  const removed = selectedWorkflowNode;
  workflowGraph = workflowGraph
    .filter((node) => String(node.id || "") !== removed)
    .map((node) => {
      if (!Array.isArray(node.dependsOn)) return node;
      return {
        ...node,
        dependsOn: node.dependsOn.filter(
          (dep) => (typeof dep === "string" ? dep : String((dep && dep.id) || "")) !== removed
        ),
      };
    });
  selectedWorkflowNode = "";
  syncWorkflowGraph();
}

function graphNodeCard(node, position) {
  const card = document.createElement("button");
  card.type = "button";
  card.className = `graph-node graph-node-${String(node.kind || "task")}`;
  const id = String(node.id || "");
  if (id === selectedWorkflowNode) card.classList.add("selected");
  card.style.left = `${position.x}px`;
  card.style.top = `${position.y}px`;
  card.style.width = `${GRAPH_NODE_WIDTH}px`;
  card.style.minHeight = `${GRAPH_NODE_HEIGHT}px`;
  const kind = document.createElement("span");
  kind.className = "graph-node-kind";
  kind.textContent = String(node.kind || "task");
  const title = document.createElement("strong");
  // A workflow node's human name is `title` (the parser and rename path both use
  // it); the id is the fallback for a node that was never given one.
  title.textContent = node.title || id || "(unnamed)";
  const code = document.createElement("code");
  code.textContent = id;
  card.append(kind, title, code);
  // Dragging is a pointer gesture on the card itself: the node moves with the
  // pointer, the edges that touch it follow, and the position is written into the
  // graph on release so saving the workflow returns the card to the same place.
  card.addEventListener("pointerdown", (event) => {
    if (event.button !== 0) return;
    const startX = event.clientX;
    const startY = event.clientY;
    const origin = { x: position.x, y: position.y };
    const canvas = $("workflowCanvas");
    const bounds = {
      width: Math.max((canvas ? canvas.clientWidth : 640) - GRAPH_NODE_WIDTH - 24, 0),
      // Height grows to fit whatever the user drags to, so the limit is generous
      // rather than the canvas's current height.
      height: 4000,
    };
    let moved = false;
    // Capture keeps the moves coming while the pointer is outside the card, but it
    // throws when the browser no longer has that pointer active (a tap that ended
    // before this handler ran, or a synthetic event). That must not abort the drag.
    try {
      card.setPointerCapture?.(event.pointerId);
    } catch (_error) {
      // No capture: the drag still follows moves that land on the card itself.
    }
    const onMove = (moveEvent) => {
      const dx = moveEvent.clientX - startX;
      const dy = moveEvent.clientY - startY;
      if (!moved && Math.abs(dx) + Math.abs(dy) < 3) return;
      moved = true;
      card.classList.add("dragging");
      const next = graphDragPosition(origin, dx, dy, bounds);
      position.x = next.x;
      position.y = next.y;
      card.style.left = `${next.x}px`;
      card.style.top = `${next.y}px`;
      graphPositions.set(id, next);
      drawWorkflowEdges($("workflowEdges"), graphPositions);
    };
    const finish = () => {
      card.removeEventListener("pointermove", onMove);
      card.removeEventListener("pointerup", finish);
      card.removeEventListener("pointercancel", finish);
      card.classList.remove("dragging");
      // A press without movement is a click: it selects, and moves nothing.
      if (moved) updateWorkflowNode(id, { x: position.x, y: position.y });
    };
    card.addEventListener("pointermove", onMove);
    card.addEventListener("pointerup", finish);
    card.addEventListener("pointercancel", finish);
  });
  card.addEventListener("click", () => {
    selectedWorkflowNode = id;
    renderWorkflowCanvas();
  });
  return card;
}

function graphArrowDefs() {
  const svgNS = "http://www.w3.org/2000/svg";
  const defs = document.createElementNS(svgNS, "defs");
  const marker = document.createElementNS(svgNS, "marker");
  marker.setAttribute("id", "graphArrow");
  marker.setAttribute("viewBox", "0 0 10 10");
  marker.setAttribute("refX", "9");
  marker.setAttribute("refY", "5");
  marker.setAttribute("markerWidth", "7");
  marker.setAttribute("markerHeight", "7");
  marker.setAttribute("orient", "auto-start-reverse");
  const tip = document.createElementNS(svgNS, "path");
  tip.setAttribute("d", "M 0 0 L 10 5 L 0 10 z");
  tip.setAttribute("fill", "context-stroke");
  marker.appendChild(tip);
  defs.appendChild(marker);
  return defs;
}

function graphEdgePath(from, to, when) {
  const svgNS = "http://www.w3.org/2000/svg";
  const x1 = from.x + GRAPH_NODE_WIDTH;
  const y1 = from.y + GRAPH_NODE_HEIGHT / 2;
  const x2 = to.x;
  const y2 = to.y + GRAPH_NODE_HEIGHT / 2;
  const bend = Math.max(36, Math.abs(x2 - x1) / 2);
  const path = document.createElementNS(svgNS, "path");
  path.setAttribute("d", `M ${x1} ${y1} C ${x1 + bend} ${y1}, ${x2 - bend} ${y2}, ${x2} ${y2}`);
  path.setAttribute("class", when === "failed" ? "graph-edge graph-edge-failed" : "graph-edge");
  path.setAttribute("marker-end", "url(#graphArrow)");
  const title = document.createElementNS(svgNS, "title");
  title.textContent = when === "failed" ? "runs when the source failed" : "runs after the source succeeded";
  path.appendChild(title);
  return path;
}

function graphDependencies(node) {
  const wrap = document.createElement("div");
  wrap.className = "graph-deps";
  const heading = document.createElement("p");
  heading.className = "graph-deps-title";
  heading.textContent = "Runs after";
  wrap.appendChild(heading);
  const others = workflowGraph.filter((entry) => String(entry.id || "") !== String(node.id || ""));
  if (!others.length) {
    wrap.appendChild(pageNote("No other nodes yet."));
    return wrap;
  }
  others.forEach((other) => {
    const otherId = String(other.id || "");
    const known = graphDependencyIds(node).includes(otherId);
    const row = document.createElement("label");
    row.className = "graph-dep";
    const box = document.createElement("input");
    box.type = "checkbox";
    box.checked = known;
    box.addEventListener("change", () => setWorkflowDependency(node.id, otherId, box.checked));
    const code = document.createElement("code");
    code.textContent = otherId;
    row.append(box, code);
    if (known) {
      const select = document.createElement("select");
      [
        ["succeeded", "succeeds"],
        ["failed", "fails"],
      ].forEach(([value, label]) => {
        const option = document.createElement("option");
        option.value = value;
        option.textContent = label;
        if (value === graphEdgeWhen(node, otherId)) option.selected = true;
        select.appendChild(option);
      });
      select.addEventListener("change", () => setWorkflowDependency(node.id, otherId, true, select.value));
      row.appendChild(select);
    }
    wrap.appendChild(row);
  });
  return wrap;
}

function drawWorkflowEdges(svg, positions) {
  if (!svg) return;
  svg.replaceChildren();
  svg.appendChild(graphArrowDefs());
  workflowGraph.forEach((node) => {
    const target = positions.get(String(node.id || ""));
    if (!target) return;
    graphDependencyIds(node).forEach((dependency) => {
      const source = positions.get(dependency);
      if (source) svg.appendChild(graphEdgePath(source, target, graphEdgeWhen(node, dependency)));
    });
  });
}

function renderWorkflowNodeEditor() {
  const host = $("workflowNodeEditor");
  if (!host) return;
  host.replaceChildren();
  const node = workflowGraph.find((entry) => String(entry.id || "") === selectedWorkflowNode);
  if (!node) {
    host.appendChild(pageNote("Select a node to edit it."));
    return;
  }
  const id = String(node.id || "");
  const fields = document.createElement("div");
  fields.className = "graph-inspector-fields";
  fields.appendChild(graphField("Id", graphTextInput(id, (value) => renameWorkflowNode(id, value))));
  fields.appendChild(graphField("Title", graphTextInput(String(node.title || ""), (value) => updateWorkflowNode(id, { title: value }))));
  fields.appendChild(
    graphField(
      "Kind",
      graphSelect(
        ["agent", "approval", "condition", "task"].map((value) => ({ value, label: value })),
        String(node.kind || "task"),
        (value) => updateWorkflowNode(id, { kind: value })
      )
    )
  );
  if (node.kind === "agent") {
    fields.appendChild(graphField("Prompt", graphTextArea(String(node.prompt || ""), (value) => updateWorkflowNode(id, { prompt: value }))));
    fields.appendChild(graphField("Profile", graphTextInput(String(node.profile || ""), (value) => updateWorkflowNode(id, { profile: value }))));
    fields.appendChild(graphField("Model", graphTextInput(String(node.model || ""), (value) => updateWorkflowNode(id, { model: value }))));
    fields.appendChild(graphField("Retries", graphNumberInput(Number(node.retries || 0), 0, 3, (value) => updateWorkflowNode(id, { retries: value }))));
    fields.appendChild(
      graphField(
        "Writes",
        graphCheckbox("Auto-approve writes", Boolean(node.autoApprove), (checked) => updateWorkflowNode(id, { autoApprove: checked }))
      )
    );
  }
  if (node.kind === "condition") {
    fields.appendChild(
      graphField(
        "Expect",
        graphSelect(
          [
            { value: "succeeded", label: "succeeded" },
            { value: "failed", label: "failed" },
          ],
          String(node.expect || "succeeded"),
          (value) => updateWorkflowNode(id, { expect: value })
        )
      )
    );
  }
  if (node.kind === "task") {
    fields.appendChild(graphField("Note", graphTextArea(String(node.note || ""), (value) => updateWorkflowNode(id, { note: value }))));
  }
  host.appendChild(fields);
  host.appendChild(graphDependencies(node));
}

function renderWorkflowCanvas() {
  const canvas = $("workflowCanvas");
  const layer = $("workflowNodesLayer");
  const svg = $("workflowEdges");
  if (!canvas || !layer || !svg) return;
  layer.replaceChildren();
  svg.replaceChildren();
  const positions = graphLayout(workflowGraph);
  graphPositions = positions;
  let height = 0;
  let width = Math.max(canvas.clientWidth || 640, 640);
  workflowGraph.forEach((node) => {
    const position = positions.get(String(node.id || ""));
    if (!position) return;
    height = Math.max(height, position.y + GRAPH_NODE_HEIGHT + 20);
    width = Math.max(width, position.x + GRAPH_NODE_WIDTH + 24);
    layer.appendChild(graphNodeCard(node, position));
  });
  if (!workflowGraph.length) {
    layer.appendChild(pageNote("No nodes yet. Add one above, or write the graph JSON below."));
  }
  const canvasHeight = Math.max(150, height);
  canvas.style.height = `${canvasHeight}px`;
  svg.setAttribute("width", String(width));
  svg.setAttribute("height", String(canvasHeight));
  drawWorkflowEdges(svg, positions);
  renderWorkflowNodeEditor();
}

window.addEventListener("resize", () => {
  const canvas = $("workflowCanvas");
  if (canvas && canvas.offsetParent) renderWorkflowCanvas();
});

async function loadUsage() {
  const query = state.usageQuery;
  const params = new URLSearchParams();
  params.set("page", query.page);
  params.set("page_size", "10");
  params.set("sort", query.sort);
  params.set("dir", query.dir);
  for (const key of ["model", "provider"]) if (query[key]) params.set(key, query[key]);
  // Date inputs are day-granular: from includes its whole day, to ends at 23:59:59.
  if (query.from) params.set("from", Date.parse(`${query.from}T00:00:00`) / 1000);
  if (query.to) params.set("to", (Date.parse(`${query.to}T23:59:59`) / 1000) || "");
  const result = await api(`/api/usage?${params}`);
  if (!result.ok) {
    const body = $("usageRows");
    if (body) body.innerHTML = '<tr><td colspan="8" class="muted">Could not load usage records.</td></tr>';
    return;
  }
  const summary = result.data.summary || {};
  $("statRequests").textContent = summary.requests || 0;
  $("statSuccess").textContent = summary.successful || 0;
  $("statErrors").textContent = summary.failed || 0;
  $("statTokens").textContent = Number(summary.total_tokens || 0).toLocaleString();
  $("statLatency").textContent = summary.avg_latency_ms
    ? `${Math.round(summary.avg_latency_ms)} ms`
    : "—";
  // Spend is a floor, not a total: requests whose provider published no price
  // are counted next to it rather than silently costing zero.
  const cost = result.data.cost || {};
  $("statSpend").textContent = cost.usd_24h == null ? "—" : `$${Number(cost.usd_24h).toFixed(4)}`;
  const budget = Number(cost.budget_usd) || 0;
  const spendParts = [budget > 0 ? `of $${budget.toFixed(2)} budget` : "no budget set"];
  if (cost.unpriced_24h) spendParts.push(`${cost.unpriced_24h} unpriced`);
  const spendNote = $("statSpendNote");
  if (spendNote) {
    spendNote.textContent = spendParts.join(" · ");
    spendNote.title = cost.basis || "";
  }
  state.usageMeta = result.data;
  const requests = Array.isArray(result.data.requests) ? result.data.requests : [];
  state.usageRows = requests;
  renderUsageTable();
  renderUsagePager(result.data);
  renderUsageSeries(Array.isArray(result.data.series) ? result.data.series : []);
  renderUsageByModel(Array.isArray(result.data.by_model) ? result.data.by_model : []);
  renderUsageByProject(Array.isArray(result.data.by_project) ? result.data.by_project : []);
  renderUsageByAgent(Array.isArray(result.data.by_agent) ? result.data.by_agent : []);
  renderUsageHead();
  loadProviderHealth();
}

function renderUsageTable() {
  const body = $("usageRows");
  if (!body) return;
  body.replaceChildren();
  const requests = state.usageRows;
  if (!requests.length) {
    body.innerHTML = '<tr><td colspan="8" class="muted">No requests match. Send a message to start recording usage, or clear the filters.</td></tr>';
    return;
  }
  requests.forEach((request) => {
    const row = document.createElement("tr");
    const provider = request.provider || "unknown";
    const model = request.model || "";
    const tokens = request.total_tokens == null ? "not reported" : Number(request.total_tokens).toLocaleString();
    const cost = request.cost_usd == null ? "unpriced" : `$${Number(request.cost_usd).toFixed(4)}`;
    const detail = request.status === "ok"
      ? (request.fallback_attempts ? `Fallback attempts: ${request.fallback_attempts}` : "Completed")
      : (request.error || "Request failed");
    const cells = [
      new Date(request.created_at * 1000).toLocaleString(),
      request.status,
      provider,
      model,
      request.latency_ms == null ? "—" : `${request.latency_ms} ms`,
      tokens,
      cost,
      detail,
    ];
    cells.forEach((value, index) => {
      const cell = document.createElement("td");
      cell.textContent = value || "—";
      if (index === 1) cell.className = request.status === "ok" ? "status-ok" : "status-error";
      if (index === 7) cell.className = "detail-cell";
      row.appendChild(cell);
    });
    body.appendChild(row);
  });
}

function renderUsageHead() {
  const head = $("usageHead");
  if (!head) return;
  const query = state.usageQuery;
  head.querySelectorAll("th[data-sort]").forEach((th) => {
    const key = th.dataset.sort;
    const active = query.sort === key;
    th.classList.toggle("sorted", active);
    th.setAttribute("aria-sort", active ? (query.dir === "asc" ? "ascending" : "descending") : "none");
    th.textContent = th.textContent.replace(/ [▲▼]$/, "");
    if (active) th.textContent += query.dir === "asc" ? " ▲" : " ▼";
    th.title = "Sort by " + th.textContent.replace(/ [▲▼]$/, "");
  });
}

/* Numbered pager: 1 … around current … last, prev/next always present. */
function renderUsagePager(meta) {
  const host = $("usagePager");
  if (!host) return;
  host.replaceChildren();
  const pages = meta.pages || 1;
  const page = Math.min(meta.page || 1, pages);
  const goto = (target) => {
    state.usageQuery.page = Math.min(Math.max(target, 1), pages);
    loadUsage();
  };
  const prev = document.createElement("button");
  prev.className = "pager-btn";
  prev.textContent = "‹ Prev";
  prev.disabled = page <= 1;
  prev.addEventListener("click", () => goto(page - 1));
  host.appendChild(prev);
  const windowed = new Set([1, pages, page - 1, page, page + 1].filter((n) => n >= 1 && n <= pages));
  let last = 0;
  for (let number = 1; number <= pages; number++) {
    if (!windowed.has(number)) continue;
    if (last && number - last > 1) {
      const gap = document.createElement("span");
      gap.className = "pager-gap";
      gap.textContent = "…";
      host.appendChild(gap);
    }
    const button = document.createElement("button");
    button.className = "pager-btn" + (number === page ? " active" : "");
    button.textContent = number;
    button.addEventListener("click", () => goto(number));
    host.appendChild(button);
    last = number;
  }
  const next = document.createElement("button");
  next.className = "pager-btn";
  next.textContent = "Next ›";
  next.disabled = page >= pages;
  next.addEventListener("click", () => goto(page + 1));
  host.appendChild(next);
  const note = document.createElement("span");
  note.className = "pager-note muted";
  note.textContent = `${(meta.total || 0).toLocaleString()} requests total · page ${page} of ${pages}`;
  host.appendChild(note);
}

/* Div-bar charts — no canvas, no drawing library, holds on reduced widths. */
function renderUsageSeries(series) {
  const host = $("usageSeries");
  if (!host) return;
  host.replaceChildren();
  if (!series.length) {
    host.appendChild(pageNote("No dated activity for this filter."));
    return;
  }
  const peak = Math.max(...series.map((day) => day.requests || 1));
  series.forEach((day) => {
    const slot = document.createElement("div");
    slot.className = "usage-day";
    const failed = Math.max(0, (day.requests || 0) - (day.ok || 0));
    const okBar = document.createElement("div");
    okBar.className = "usage-bar ok";
    okBar.style.height = `${Math.round(((day.ok || 0) / peak) * 100)}%`;
    const failBar = document.createElement("div");
    failBar.className = "usage-bar failed";
    failBar.style.height = `${Math.round((failed / peak) * 100)}%`;
    const label = document.createElement("small");
    label.textContent = new Date(day.day * 1000).toLocaleDateString(undefined, { month: "short", day: "numeric" });
    slot.title = new Date(day.day * 1000).toLocaleDateString(undefined, { month: "long", day: "numeric" })
      + ` — ${day.ok || 0} ok, ${failed} failed, ${Number(day.tokens || 0).toLocaleString()} tokens, avg ${Math.round(day.avg_latency_ms || 0)} ms`;
    slot.appendChild(okBar);
    slot.appendChild(failBar);
    slot.appendChild(label);
    host.appendChild(slot);
  });
}

/* One project line's numbers, kept pure so the wording is testable without a
   layout. Spend is a labelled floor: unpriced successes are counted beside it. */
function usageProjectNote(row) {
  const spend = Number(row.usd || 0) > 0 ? ` · $${Number(row.usd).toFixed(4)}` : "";
  const unpriced = Number(row.unpriced || 0) > 0 ? ` · ${row.unpriced} unpriced` : "";
  return `${row.requests} req · ${Number(row.tokens || 0).toLocaleString()} tok${spend}${unpriced}`;
}

function renderUsageByProject(rows) {
  const host = $("usageByProject");
  if (!host) return;
  host.replaceChildren();
  if (!rows.length) {
    host.appendChild(pageNote("No requests recorded in the last 24 hours."));
    return;
  }
  const peak = Math.max(...rows.map((row) => row.requests || 1));
  rows.slice(0, 12).forEach((row) => {
    const line = document.createElement("div");
    line.className = "usage-model-line";
    const label = document.createElement("span");
    label.className = "usage-model-name";
    label.textContent = row.project;
    const bar = document.createElement("span");
    bar.className = "usage-model-bar";
    bar.style.width = `${Math.round(((row.requests || 0) / peak) * 100)}%`;
    const note = document.createElement("small");
    note.className = "muted";
    note.textContent = usageProjectNote(row);
    line.title = `${row.project} — ${row.requests} requests in the last 24 hours`;
    line.appendChild(label);
    line.appendChild(bar);
    line.appendChild(note);
    host.appendChild(line);
  });
}

/* An agent run's own reported total: runs and tokens, no invented per-run
   average and no spend (a run can span several priced calls). */
function usageAgentNote(row) {
  const runs = Number(row.runs || 0);
  return `${runs} run${runs === 1 ? "" : "s"} · ${Number(row.tokens || 0).toLocaleString()} tok`;
}

function renderUsageByAgent(rows) {
  const host = $("usageByAgent");
  if (!host) return;
  host.replaceChildren();
  if (!rows.length) {
    host.appendChild(pageNote("No agent runs in the last 24 hours."));
    return;
  }
  const peak = Math.max(...rows.map((row) => row.tokens || 1));
  rows.slice(0, 12).forEach((row) => {
    const line = document.createElement("div");
    line.className = "usage-model-line";
    const label = document.createElement("span");
    label.className = "usage-model-name";
    label.textContent = row.agent;
    const bar = document.createElement("span");
    bar.className = "usage-model-bar";
    bar.style.width = `${Math.round(((row.tokens || 0) / peak) * 100)}%`;
    const note = document.createElement("small");
    note.className = "muted";
    note.textContent = usageAgentNote(row);
    line.title = `${row.agent} — ${row.runs} runs, ${Number(row.tokens || 0).toLocaleString()} tokens in the last 24 hours`;
    line.appendChild(label);
    line.appendChild(bar);
    line.appendChild(note);
    host.appendChild(line);
  });
}

function renderUsageByModel(rows) {
  const host = $("usageByModel");
  if (!host) return;
  host.replaceChildren();
  if (!rows.length) {
    host.appendChild(pageNote("No requests recorded for this filter."));
    return;
  }
  const peak = Math.max(...rows.map((row) => row.requests || 1));
  rows.slice(0, 12).forEach((row) => {
    const line = document.createElement("div");
    line.className = "usage-model-line";
    const label = document.createElement("span");
    label.className = "usage-model-name";
    label.textContent = row.model;
    const bar = document.createElement("span");
    bar.className = "usage-model-bar";
    bar.style.width = `${Math.round(((row.requests || 0) / peak) * 100)}%`;
    const note = document.createElement("small");
    note.className = "muted";
    note.textContent = `${row.requests} req · ${Number(row.tokens || 0).toLocaleString()} tok · ${Math.round(row.avg_latency_ms || 0)} ms`; 
    line.title = `${row.provider} — ${row.ok || 0} ok of ${row.requests}`;
    line.appendChild(label);
    line.appendChild(bar);
    line.appendChild(note);
    host.appendChild(line);
  });
}

/* A rate-limit count exists only when the provider's own stored error said so;
   nothing is inferred from a slow or failed request. */
function providerRateLimitNote(row) {
  const count = Number(row && row.rate_limited) || 0;
  return count > 0 ? `${count} rate-limited` : "";
}

/* Breaker state plus what the log actually saw, on the same row: "open" with no
   history and "healthy but failing one time in three" are different problems. */
async function loadProviderHealth() {
  const host = $("usageHealth");
  if (!host) return;
  const result = await api("/api/health/providers");
  host.replaceChildren();
  if (!result.ok) {
    host.appendChild(pageNote("Provider health is unavailable."));
    return;
  }
  const rows = Array.isArray(result.data.models) ? result.data.models : [];
  host.title = result.data.rule || "";
  if (!rows.length) {
    host.appendChild(pageNote("No requests in the last 24 hours."));
    return;
  }
  rows.slice(0, 12).forEach((row) => {
    const circuit = row.breaker || {};
    const state = circuit.state || "no failures";
    const failed = Math.max(0, (row.requests || 0) - (row.ok || 0));
    const rate = row.requests ? Math.round((failed / row.requests) * 100) : 0;
    const line = document.createElement("div");
    line.className = "usage-model-line";
    const label = document.createElement("span");
    label.className = "usage-model-name";
    label.textContent = row.model;
    const bar = document.createElement("span");
    bar.className = "usage-model-bar" + (state === "open" ? " over" : "");
    bar.style.width = `${row.requests ? Math.max(4, rate) : 0}%`;
    const note = document.createElement("small");
    note.className = "muted";
    const facts = [state];
    if (circuit.retry_in_seconds > 0) facts.push(`retry in ${Math.ceil(circuit.retry_in_seconds)}s`);
    facts.push(`${row.ok || 0}/${row.requests || 0} ok`);
    const limited = providerRateLimitNote(row);
    if (limited) facts.push(limited);
    if (row.requests) facts.push(`${Math.round(row.avg_latency_ms || 0)} ms`);
    note.textContent = facts.join(" · ");
    line.title = circuit.breaker_error || row.last_error || "";
    line.appendChild(label);
    line.appendChild(bar);
    line.appendChild(note);
    host.appendChild(line);
  });
}

/* The 24-hour line above the diagnostics timeline. Kept pure so the wording
   and the singular/plural counts are testable without a rendered panel. */
function diagnosticsSummaryLine(summary) {
  const provider = (summary && summary.provider) || {};
  const decisions = (summary && summary.permission_decisions) || {};
  const agent = (summary && summary.agent) || {};
  const workflow = (summary && summary.workflow) || {};
  return [
    `${provider.errors || 0} of ${provider.requests || 0} provider requests failed in 24 h`,
    `${decisions.deny || 0} denied · ${decisions.ask || 0} asked`,
    `${agent.live || 0} live run${agent.live === 1 ? "" : "s"}`,
    `${workflow.failed_24h || 0} workflow failure${workflow.failed_24h === 1 ? "" : "s"}`,
  ].join(" · ");
}

function usageFiltersFromInputs() {
  const query = state.usageQuery;
  query.model = $("usageModelFilter").value.trim();
  query.provider = $("usageProviderFilter").value.trim();
  query.from = $("usageFrom").value || "";
  query.to = $("usageTo").value || "";
}

/* ------------------------------------------------------------------ */
/* context meter                                                      */
/* ------------------------------------------------------------------ */

function estimateTokensFromCharacters(characters) {
  return Math.ceil(Math.max(0, characters) / 4);
}

function updateContextMeter() {
  const meter = $("contextMeter");
  if (!meter) return;
  const budget = Number(state.contextBudget) || 6000;
  const typed = $("prompt") ? $("prompt").value.length : 0;
  const attached = state.chatContext ? state.chatContext.content.length : 0;
  const estimate = estimateTokensFromCharacters(typed + attached);
  const last = state.lastContextTokens;
  const used = last || estimate;
  const percent = budget > 0 ? Math.round((used / budget) * 100) : 0;
  meter.textContent = `~${formatCount(used)} / ${formatCount(budget)} · ${percent}%`;
  meter.title = (last
    ? "Tokens the router reported for the last request"
    : "Estimated tokens for the next request")
    + ` — ${percent}% of the ${formatCount(budget)}-token context budget`;
  meter.classList.toggle("over", used > budget);
}

function formatCount(value) {
  const number = Number(value);
  if (!Number.isFinite(number)) return "0";
  if (number >= 1000000) return `${(number / 1000000).toFixed(1)}M`;
  if (number >= 1000) return `${Math.round(number / 100) / 10}k`;
  return String(Math.round(number));
}

/* ------------------------------------------------------------------ */
/* router console                                                      */
/* ------------------------------------------------------------------ */

const consoleState = {
  tab: "keys",
  status: { reachable: false, authenticated: false },
  keys: [],
  models: [],
  routing: {},
};

function consoleArray(data, keys) {
  if (Array.isArray(data)) return data;
  if (!data || typeof data !== "object") return [];
  for (const key of keys) {
    if (Array.isArray(data[key])) return data[key];
  }
  return [];
}

function consoleText(value) {
  return value == null ? "" : String(value);
}

function consoleNumber(value, fallback = 0) {
  const number = Number(value);
  return Number.isFinite(number) ? number : fallback;
}

function entryId(entry) {
  return entry && (entry.id ?? entry._id ?? entry.keyId ?? entry.key_id);
}

async function consoleApi(path, options = {}) {
  const result = await api(`/api/router/console/${path}`, {
    headers: { "Content-Type": "application/json" },
    ...options,
  });
  if (result.status === 401) renderConsoleAuth(false, result.data.error || "Sign in to the router dashboard.");
  return result;
}

function renderConsoleAuth(authenticated, message) {
  $("consoleLogin").classList.toggle("hidden", authenticated);
  $("consoleDot").classList.toggle("ok", authenticated);
  $("consoleDot").classList.toggle("bad", !authenticated && consoleState.status.reachable);
  $("consoleState").textContent = authenticated
    ? "Console connected"
    : consoleState.status.reachable
      ? "Router needs a dashboard sign-in"
      : "Router is not running";
  $("consoleMessage").textContent = message || "";
}

/* Phase 2 router manager: every registered router with the state the server
   measured. /api/routers reuses the same probes as /api/router,
   /api/omniroute and /api/local/status, so this list cannot disagree with the
   console status card above it. */
const ROUTER_ACTIONS = {
  freellmapi: { start: "/api/router/start", stop: "/api/router/stop" },
  omniroute: { start: "/api/omniroute/start", stop: "/api/omniroute/stop" },
};

function routerStateLabel(entry) {
  if (entry.healthy) return "Healthy";
  if (entry.remote) return "Remote, not answering";
  if (entry.running) return "Up, not answering";
  if (entry.installed) return "Stopped";
  return "Not installed";
}

function routerRow(entry) {
  const row = document.createElement("div");
  row.className = "console-row" + (entry.installed ? "" : " off");

  const main = document.createElement("div");
  main.className = "console-row-main";

  const name = document.createElement("strong");
  name.textContent = entry.name;
  main.appendChild(name);

  const state = document.createElement("span");
  state.className = entry.healthy ? "console-tag" : "muted";
  state.textContent = routerStateLabel(entry);
  main.appendChild(state);

  if (entry.endpoint) {
    const endpoint = document.createElement("code");
    endpoint.textContent = entry.endpoint;
    main.appendChild(endpoint);
  }
  if (entry.version) {
    const version = document.createElement("code");
    version.textContent = `v${entry.version}`;
    main.appendChild(version);
  }

  const detail = document.createElement("small");
  detail.textContent = entry.owned_by_app
    ? "Started by Studio, so Studio may stop it."
    : entry.message || "";
  main.appendChild(detail);

  // Result of the connection tester, replaced on every run: the server's real
  // request, reported with the status and latency it measured.
  const testLine = document.createElement("small");
  testLine.className = "muted";
  main.appendChild(testLine);

  // Remote endpoint: a router on another machine is usable from here, but
  // Studio only talks to it. The URL is validated and stored server-side; while
  // it is set, the local install and lifecycle controls are not offered.
  if (entry.remote_here) {
    const remoteBox = document.createElement("div");
    remoteBox.className = "console-remote";
    const remoteNote = document.createElement("small");
    remoteNote.textContent = entry.remote
      ? "Remote endpoint. Studio talks to this address and never starts or stops it."
      : "Use a router on another machine: https, or http on loopback.";
    const remoteInput = document.createElement("input");
    remoteInput.type = "text";
    remoteInput.value = entry.remote_url || "";
    remoteInput.placeholder = "https://router.example.com";
    remoteInput.setAttribute("aria-label", `${entry.name} remote endpoint`);
    const saveRemote = async (url) => {
      const result = await api(`/api/routers/${entry.id}/remote`, {
        method: "POST",
        body: JSON.stringify({ url }),
      });
      if (!result.ok) {
        toast(result.data.error || "Could not save that endpoint.");
        return;
      }
      toast(result.data.remote_url
        ? `${entry.name} now uses ${result.data.remote_url}.`
        : `${entry.name} is back on a local install.`);
      await loadRouterList();
    };
    const remoteActions = document.createElement("div");
    remoteActions.className = "console-row-actions";
    remoteActions.appendChild(
      rowButton(entry.remote ? "Change" : "Use remote", () => saveRemote(remoteInput.value)),
    );
    if (entry.remote) {
      remoteActions.appendChild(rowButton("Use local", () => saveRemote("")));
    }
    remoteBox.append(remoteNote, remoteInput, remoteActions);
    main.appendChild(remoteBox);
  }
  row.appendChild(main);

  const actions = document.createElement("div");
  actions.className = "console-row-actions";
  actions.appendChild(rowButton("Test", async () => {
    testLine.className = "muted";
    testLine.textContent = "Testing…";
    const result = await api(`/api/routers/${entry.id}/test`, {
      method: "POST",
      body: "{}",
    });
    if (!result.ok) {
      testLine.textContent = result.data.error || "Could not run the test.";
      return;
    }
    testLine.className = result.data.ok ? "console-tag" : "muted";
    testLine.textContent = result.data.message || "";
  }));

  // Recent container output. The server refuses for a runtime it does not manage
  // (the local runtime belongs to the user's service manager), so the box shows
  // that reason instead of an empty pane.
  const logBox = document.createElement("pre");
  logBox.className = "console-logs hidden";
  const logsButton = rowButton("Logs", async () => {
    if (!logBox.classList.contains("hidden")) {
      logBox.classList.add("hidden");
      return;
    }
    logBox.classList.remove("hidden");
    logBox.textContent = "Reading the router's output…";
    const result = await api(`/api/routers/${entry.id}/logs?tail=200`);
    if (!result.ok) {
      logBox.textContent = result.data.error || "Could not read the router's output.";
      return;
    }
    const lines = result.data.lines || [];
    logBox.textContent = lines.length
      ? lines.join("\n")
      : "The router has not written any output yet.";
  });
  // A remote router has no local container, so there is no output to read.
  if (!entry.remote) actions.appendChild(logsButton);

  // Configuration editor. The server decides whether this router has a file to
  // edit or why it does not (a container-only gateway, or the local runtime
  // Studio configures elsewhere), so the button never offers an editor that
  // cannot work.
  const configBox = document.createElement("div");
  configBox.className = "console-logs hidden";
  const configButton = rowButton("Configuration", async () => {
    if (!configBox.classList.contains("hidden")) {
      configBox.classList.add("hidden");
      return;
    }
    await mountRouterConfig(entry, configBox);
  });
  // The configuration editor reads files beside a local install.
  if (!entry.remote) actions.appendChild(configButton);
  row.appendChild(configBox);

  // Install: the server builds a plan with no side effects, the panel prints its
  // exact commands and prerequisites, and only that plan's digest can be
  // approved. A blocked plan explains itself and offers nothing to click.
  if (entry.installable_here && !entry.installed && !entry.remote) {
    const installBtn = rowButton("Install", async () => {
      const previous = actions.querySelector(".approve-install");
      if (previous) previous.remove();
      logBox.classList.remove("hidden");
      logBox.textContent = "Building the install plan…";
      const result = await api(`/api/routers/${entry.id}/install-plan`);
      if (!result.ok) {
        logBox.textContent = result.data.error || "Could not build an install plan.";
        return;
      }
      const plan = result.data;
      const lines = [
        `${entry.name} · ${plan.method} · ${plan.supported ? "installable here" : "no in-app install"}`,
        `source: ${plan.source}`,
        `verification: ${plan.verification}`,
      ];
      if (plan.writes && plan.writes.length) lines.push(`writes: ${plan.writes.join(", ")}`);
      (plan.prerequisites || []).forEach((item) => {
        lines.push(`${item.satisfied ? "ok      " : "missing "} ${item.what} — ${item.detail}`);
      });
      // A download is not a command, so it is printed as what it is: the URL,
      // the published hash it must match, and how the archive is unpacked.
      (plan.downloads || []).forEach((item, index) => {
        lines.push(`fetch ${index + 1}: ${item.url}`);
        lines.push(`        sha256 ${item.sha256} · ${item.archive}`);
      });
      (plan.steps || []).forEach((step, index) => {
        lines.push(`step ${index + 1}: ${step.program} ${step.args.join(" ")}`);
      });
      if (plan.blocked) lines.push(`blocked: ${plan.blocked}`);
      logBox.textContent = lines.join("\n");
      if (plan.blocked || !plan.supported) return;
      const confirm = rowButton("Approve and install", async () => {
        confirm.disabled = true;
        const done = await api(`/api/routers/${entry.id}/install`, {
          method: "POST",
          body: JSON.stringify({ approve: true, digest: plan.digest }),
        });
        toast(done.ok
          ? done.data.record.message
          : done.data.error || "That install failed.");
        await loadRouterList();
      });
      confirm.classList.add("approve-install");
      actions.insertBefore(confirm, installBtn);
    });
    actions.appendChild(installBtn);
  }

  // Update and Uninstall act on an install that already exists. Both ask the
  // server first: the update plan's digest is what the approval names, and the
  // uninstall is approved explicitly rather than implied by a click.
  if (entry.installable_here && entry.installed && !entry.remote) {
    actions.appendChild(rowButton("Update", async () => {
      const status = await api(`/api/routers/${entry.id}/update`);
      if (!status.ok) {
        toast(status.data.error || "Could not check for an update.");
        return;
      }
      if (!status.data.update_available) {
        toast(status.data.message || "Already current.");
        return;
      }
      const plan = status.data.plan || {};
      const proceed = confirm(
        `Update ${entry.name} to ${status.data.latest}?\n\n` +
          `${plan.source || ""}\n\nThe running container is replaced; its data volume is kept.`,
      );
      if (!proceed) return;
      const done = await api(`/api/routers/${entry.id}/update`, {
        method: "POST",
        body: JSON.stringify({ approve: true, digest: plan.digest }),
      });
      toast(done.ok
        ? done.data.record.message
        : done.data.error || "That update failed.");
      await loadRouterList();
    }));
    actions.appendChild(rowButton("Uninstall", async () => {
      if (!confirm(`Remove the ${entry.name} install? Its saved data is kept.`)) return;
      const done = await api(`/api/routers/${entry.id}/uninstall`, {
        method: "POST",
        body: JSON.stringify({ approve: true, purge: false }),
      });
      toast(done.ok ? done.data.message : done.data.error || "That uninstall failed.");
      await loadRouterList();
    }));
  }

  // Only routers with a lifecycle in this build get lifecycle buttons, and only
  // where the registry says a local install is possible; an external runtime is
  // never started or stopped from here.
  const endpoints = ROUTER_ACTIONS[entry.id];
  if (endpoints && entry.installable_here && !entry.remote) {
    const stopping = entry.healthy || entry.owned_by_app;
    actions.appendChild(rowButton(stopping ? "Stop" : "Start", async () => {
      const result = await api(stopping ? endpoints.stop : endpoints.start, {
        method: "POST",
        body: "{}",
      });
      if (!result.ok) toast(result.data.error || "That router action failed.");
      await loadRouterList();
    }));
    // Launch preference, stored server-side and honoured by the startup sweep,
    // which still never adopts a router it did not start.
    const toggle = document.createElement("label");
    toggle.className = "console-toggle";
    const box = document.createElement("input");
    box.type = "checkbox";
    box.checked = Boolean(entry.auto_start);
    box.addEventListener("change", async () => {
      const result = await api(`/api/routers/${entry.id}/auto-start`, {
        method: "POST",
        body: JSON.stringify({ enabled: box.checked }),
      });
      if (!result.ok) {
        box.checked = !box.checked;
        toast(result.data.error || "Could not save that preference.");
      }
    });
    const toggleText = document.createElement("span");
    toggleText.textContent = "Start with Studio";
    toggle.append(box, toggleText);
    actions.appendChild(toggle);

    // Restarting a stopped router would only start it, so the button appears
    // when there is something running to restart.
    if (stopping) {
      actions.appendChild(rowButton("Restart", async () => {
        const result = await api(`/api/routers/${entry.id}/restart`, {
          method: "POST",
          body: "{}",
        });
        toast(result.ok
          ? result.data.message || "Restarted."
          : result.data.error || "That router action failed.");
        await loadRouterList();
      }));
    }
  }
  row.appendChild(actions);
  row.appendChild(logBox);
  return row;
}

async function loadRouterList() {
  const list = $("routerList");
  if (!list) return;
  const result = await api("/api/routers");
  if (!result.ok) {
    list.replaceChildren(pageNote(result.data.error || "Could not read the router list."));
    return;
  }
  const entries = (result.data && result.data.routers) || [];
  if (!entries.length) {
    list.replaceChildren(pageNote("No routers are registered in this build."));
    return;
  }
  list.replaceChildren(...entries.map(routerRow));
  const note = $("routerListNote");
  if (note) {
    const platform = result.data.platform || {};
    const env = result.data.environment || {};
    const parts = [`Probed on ${platform.os || "?"}/${platform.arch || "?"}`];
    if (env.os_version) parts.push(env.os_version);
    parts.push(env.docker ? `docker ${env.docker.version || "present"}` : "docker not found on PATH");
    if (env.compose) parts.push(`compose ${env.compose.version || "present"}`);
    if (env.package_managers && env.package_managers.length) {
      parts.push(`package managers: ${env.package_managers.map((item) => item.name).join(", ")}`);
    } else {
      parts.push("no package manager found on PATH");
    }
    note.textContent = parts.join(" · ");
  }
}

// The router configuration editor (Phase 2 close-out). Files come from the
// server's whitelist inside the compose project the install recorded; saves go
// through the same permission store an editor save uses, so a saved fs_write
// deny can freeze the router's compose file.
async function mountRouterConfig(entry, host) {
  host.classList.remove("hidden");
  host.replaceChildren();
  const status = document.createElement("small");
  status.className = "muted";
  const info = await api(`/api/routers/${entry.id}/config`);
  if (!info.ok || info.data.ok === false) {
    status.textContent = info.data.error || "Could not read the router's configuration.";
    host.appendChild(status);
    return;
  }
  const files = info.data.files || [];
  const heading = document.createElement("small");
  heading.className = "muted";
  heading.textContent = files.length
    ? info.data.directory
    : `No configuration file exists yet in ${info.data.directory}.`;
  host.appendChild(heading);
  if (!files.length) return;

  const controls = document.createElement("div");
  controls.className = "form-actions";
  const select = document.createElement("select");
  select.className = "run-crew-input";
  files.forEach((file) => {
    const option = document.createElement("option");
    option.value = file.name;
    option.textContent = `${file.name} (${formatBytes(file.bytes)})`;
    select.appendChild(option);
  });
  const save = document.createElement("button");
  save.type = "button";
  save.className = "btn btn-accent btn-small";
  save.textContent = "Save file";
  controls.append(select, save);

  const area = document.createElement("textarea");
  area.className = "code-area router-config-area";
  area.spellcheck = false;
  area.wrap = "off";
  area.rows = 14;

  const loadFile = async () => {
    area.value = "Loading…";
    const result = await api(`/api/routers/${entry.id}/config/file?name=${encodeURIComponent(select.value)}`);
    if (!result.ok) {
      area.value = "";
      status.textContent = result.data.error || "Could not read that file.";
      return;
    }
    area.value = result.data.content;
    status.textContent = `${result.data.name} · ${formatBytes(result.data.bytes)} loaded`;
  };
  select.addEventListener("change", loadFile);
  save.addEventListener("click", async () => {
    save.disabled = true;
    const result = await api(`/api/routers/${entry.id}/config/file`, {
      method: "POST",
      confirmApproval: true,
      body: JSON.stringify({ name: select.value, content: area.value }),
    });
    save.disabled = false;
    if (!result.ok) {
      status.textContent = result.data.error || "Could not save the file.";
      return;
    }
    status.textContent = `Saved ${result.data.name} · ${formatBytes(result.data.bytes)}`;
    toast("Router configuration saved.");
  });

  host.append(controls, area, status);
  await loadFile();
}

async function loadConsoleStatus() {
  const result = await api("/api/router/console/status");
  if (!result.ok) {
    consoleState.status = { reachable: false, authenticated: false };
    renderConsoleAuth(false, result.data.error || "Could not read the router status.");
    return;
  }
  consoleState.status = result.data;
  renderConsoleAuth(Boolean(result.data.authenticated), result.data.message);
  if (result.data.authenticated) await loadConsolePane(consoleState.tab);
}

async function loadConsolePane(tab) {
  consoleState.tab = tab;
  document.querySelectorAll("[data-console]").forEach((button) => {
    const active = button.dataset.console === tab;
    button.classList.toggle("active", active);
    button.setAttribute("aria-selected", String(active));
  });
  ["keys", "models", "routing", "analytics", "logs", "budget"].forEach((name) => {
    $(`consolePane${name.charAt(0).toUpperCase()}${name.slice(1)}`).classList.toggle("hidden", name !== tab);
  });
  if (!consoleState.status.authenticated) return;
  if (tab === "keys") await loadConsoleKeys();
  if (tab === "models") await loadConsoleModels();
  if (tab === "routing") await loadConsoleRouting();
  if (tab === "analytics") await loadConsoleAnalytics();
  if (tab === "logs") await loadConsoleLogs();
  if (tab === "budget") await loadConsoleBudget();
}

function consoleKeyMessage(message, ok) {
  const box = $("keyMessage");
  box.textContent = message;
  box.className = "notice " + (ok ? "success" : "error");
}

async function loadConsoleKeys() {
  const list = $("keyList");
  const result = await consoleApi("keys");
  if (!result.ok) {
    list.innerHTML = `<p class="muted">${escapeHtml(result.data.error || "Could not load provider keys.")}</p>`;
    return;
  }
  const keys = consoleArray(result.data, ["keys", "items", "data", "providers"]);
  consoleState.keys = keys;
  if (!keys.length) {
    list.innerHTML = '<p class="muted">No provider keys yet. Add one above to give the router free-tier capacity.</p>';
    return;
  }
  list.replaceChildren();
  keys.forEach((entry) => {
    const id = entryId(entry);
    const enabled = entry.enabled !== false && entry.disabled !== true;
    const card = document.createElement("div");
    card.className = "console-row" + (enabled ? "" : " off");
    const platform = consoleText(entry.platform || entry.provider || entry.name || "provider");
    const label = consoleText(entry.label || "");
    const masked = consoleText(entry.keyPreview || entry.maskedKey || entry.masked || (entry.key ? "••••" : ""));
    const capParts = [];
    if (entry.requestCap != null) capParts.push(`${formatCount(entry.requestCap)} req/mo`);
    if (entry.tokenCap != null) capParts.push(`${formatCount(entry.tokenCap)} tokens/mo`);
    if (entry.requests != null) capParts.push(`${formatCount(entry.requests)} used`);
    card.innerHTML =
      '<div class="console-row-main">' +
      `<strong>${escapeHtml(platform)}</strong>` +
      `${label ? `<span class="console-tag">${escapeHtml(label)}</span>` : ""}` +
      `${masked ? `<code>${escapeHtml(masked)}</code>` : ""}` +
      `<small>${escapeHtml(capParts.join(" · ") || (enabled ? "enabled" : "disabled"))}</small>` +
      "</div><div class=\"console-row-actions\"></div>";
    const actions = card.querySelector(".console-row-actions");
    if (id != null) {
      const toggle = document.createElement("button");
      toggle.className = "btn btn-quiet btn-small";
      toggle.textContent = enabled ? "Disable" : "Enable";
      toggle.addEventListener("click", async () => {
        toggle.disabled = true;
        const updated = await consoleApi(`keys/${encodeURIComponent(id)}`, {
          method: "PATCH",
          body: JSON.stringify({ enabled: !enabled }),
        });
        if (!updated.ok) consoleKeyMessage(updated.data.error || "Could not update that key.", false);
        await loadConsoleKeys();
      });
      actions.appendChild(toggle);

      const remove = document.createElement("button");
      remove.className = "btn btn-quiet btn-small danger";
      remove.textContent = "Delete";
      remove.addEventListener("click", async () => {
        if (!confirm(`Delete the ${platform} key? Providers using it will stop working.`)) return;
        remove.disabled = true;
        const deleted = await consoleApi(`keys/${encodeURIComponent(id)}`, { method: "DELETE" });
        if (!deleted.ok) consoleKeyMessage(deleted.data.error || "Could not delete that key.", false);
        await loadConsoleKeys();
      });
      actions.appendChild(remove);
    }
    list.appendChild(card);
  });
}

async function loadConsoleModels() {
  const result = await consoleApi("models");
  const list = $("modelList");
  if (!result.ok) {
    list.innerHTML = `<p class="muted">${escapeHtml(result.data.error || "Could not load models.")}</p>`;
    return;
  }
  consoleState.models = consoleArray(result.data, ["models", "items", "data"]);
  renderConsoleModels();
}

function renderConsoleModels() {
  const list = $("modelList");
  const filter = ($("modelSearch").value || "").trim().toLowerCase();
  const models = consoleState.models.filter((entry) => {
    const name = consoleText(entry.id || entry.model || entry.name).toLowerCase();
    const provider = consoleText(entry.platform || entry.provider || entry.owned_by).toLowerCase();
    return !filter || name.includes(filter) || provider.includes(filter);
  });
  if (!models.length) {
    list.innerHTML = '<p class="muted">No models to show. Add a provider key first, then reload.</p>';
    return;
  }
  list.replaceChildren();
  models.slice(0, 400).forEach((entry) => {
    const name = consoleText(entry.id || entry.model || entry.name || "model");
    const provider = consoleText(entry.platform || entry.provider || entry.owned_by || "");
    const status = consoleText(entry.execution_status || entry.status || (entry.available === false ? "needsKey" : "ready"));
    const row = document.createElement("div");
    row.className = "console-row";
    row.innerHTML =
      '<div class="console-row-main">' +
      `<strong>${escapeHtml(name)}</strong>` +
      `<small>${escapeHtml(provider)}${status ? ` · ${escapeHtml(status)}` : ""}</small>` +
      "</div><div class=\"console-row-actions\"></div>";
    const use = document.createElement("button");
    use.className = "btn btn-quiet btn-small";
    use.textContent = state.model === name ? "Current" : "Use";
    use.disabled = state.model === name;
    use.addEventListener("click", async () => {
      const result = await api("/api/config", {
        method: "POST",
        confirmApproval: true,
        body: JSON.stringify({ model: name }),
      });
      if (!result.ok) {
        toast(result.data.error || "Could not set that model.");
        return;
      }
      state.model = name;
      $("model").value = name;
      $("modelChip").textContent = name;
      toast(`${name} is now the default model.`);
      renderConsoleModels();
    });
    row.querySelector(".console-row-actions").appendChild(use);
    list.appendChild(row);
  });
}

async function loadConsoleRouting() {
  const result = await consoleApi("fallback/routing");
  const raw = $("routingRaw");
  if (!result.ok) {
    raw.textContent = result.data.error || "Could not read routing settings.";
    return;
  }
  consoleState.routing = result.data && typeof result.data === "object" ? result.data : {};
  const routing = consoleState.routing;
  const strategy = consoleText(routing.strategy || routing.routingStrategy || "");
  if (strategy) {
    const option = [...$("routingStrategy").options].find((item) => item.value === strategy);
    if (option) $("routingStrategy").value = strategy;
    else {
      const custom = document.createElement("option");
      custom.value = strategy;
      custom.textContent = strategy;
      $("routingStrategy").appendChild(custom);
      $("routingStrategy").value = strategy;
    }
  }
  const chain = consoleArray(routing, ["chain", "models", "order", "fallbackChain", "queue"]);
  $("routingChain").value = chain
    .map((entry) => (typeof entry === "string" ? entry : consoleText(entry.model || entry.id || entry.name)))
    .filter(Boolean)
    .join(" → ");
  raw.textContent = JSON.stringify(routing, null, 2);
}

async function saveConsoleRouting() {
  const strategy = $("routingStrategy").value;
  const merged = Object.assign({}, consoleState.routing, { strategy });
  const result = await consoleApi("fallback/routing", { method: "PUT", body: JSON.stringify(merged) });
  const box = $("routingMessage");
  if (!result.ok) {
    box.textContent = result.data.error || "Could not save the routing strategy.";
    box.className = "notice error";
    return;
  }
  box.textContent = `Routing strategy saved as ${strategy}.`;
  box.className = "notice success";
  await loadConsoleRouting();
}

async function loadConsoleAnalytics() {
  const range = $("analyticsRange").value;
  const summary = await consoleApi(`analytics/summary?range=${encodeURIComponent(range)}`);
  if (summary.ok) {
    const data = summary.data || {};
    const requests = consoleNumber(data.totalRequests ?? data.requests);
    const rate = data.successRate;
    $("raRequests").textContent = formatCount(requests);
    $("raSuccess").textContent =
      rate == null ? "—" : `${(consoleNumber(rate) <= 1 ? consoleNumber(rate) * 100 : consoleNumber(rate)).toFixed(1)}%`;
    $("raInput").textContent = formatCount(data.totalInputTokens ?? data.inputTokens);
    $("raOutput").textContent = formatCount(data.totalOutputTokens ?? data.outputTokens);
    $("raP95").textContent = data.p95LatencyMs == null ? "—" : `${Math.round(consoleNumber(data.p95LatencyMs))} ms`;
  }

  const byModel = await consoleApi(`analytics/by-model?range=${encodeURIComponent(range)}`);
  const body = $("analyticsModels");
  const rows = byModel.ok ? consoleArray(byModel.data, ["models", "rows", "byModel", "data"]) : [];
  if (!rows.length) {
    body.innerHTML = '<tr><td colspan="4" class="muted">No requests in this range.</td></tr>';
    return;
  }
  body.replaceChildren();
  rows.slice(0, 100).forEach((entry) => {
    const row = document.createElement("tr");
    [
      consoleText(entry.model || entry.name || entry.id),
      formatCount(entry.requests ?? entry.count),
      formatCount(entry.failures ?? entry.errors),
      entry.avgLatencyMs == null ? "—" : `${Math.round(consoleNumber(entry.avgLatencyMs))} ms`,
    ].forEach((value) => {
      const cell = document.createElement("td");
      cell.textContent = value || "—";
      row.appendChild(cell);
    });
    body.appendChild(row);
  });
}

async function loadConsoleLogs() {
  const level = $("logLevel").value;
  const query = `logs?limit=150${level ? `&levels=${encodeURIComponent(level)}` : ""}`;
  const result = await consoleApi(query);
  const list = $("logList");
  if (!result.ok) {
    list.innerHTML = `<p class="muted">${escapeHtml(result.data.error || "Could not load logs.")}</p>`;
    return;
  }
  const entries = consoleArray(result.data, ["entries", "logs", "data"]);
  if (!entries.length) {
    list.innerHTML = '<p class="muted">No log entries yet.</p>';
    return;
  }
  list.replaceChildren();
  entries.forEach((entry) => {
    const row = document.createElement("div");
    row.className = "log-row";
    const levelName = consoleText(entry.level || "info").toLowerCase();
    const when = entry.ts ? new Date(entry.ts).toLocaleTimeString() : "";
    row.innerHTML =
      `<span class="log-level ${escapeHtml(levelName)}">${escapeHtml(levelName)}</span>` +
      `<span class="log-time">${escapeHtml(when)}</span>` +
      `<span class="log-text">${escapeHtml(consoleText(entry.message || entry.msg || ""))}</span>`;
    list.appendChild(row);
  });
}

async function loadConsoleBudget() {
  const result = await consoleApi("free-tier");
  const rows = $("budgetRows");
  if (!result.ok) {
    rows.innerHTML = `<tr><td colspan="5" class="muted">${escapeHtml(result.data.error || "Could not read the free-tier budget.")}</td></tr>`;
    return;
  }
  const summary = result.data.summary || {};
  $("fbPools").textContent = formatCount(summary.poolCount);
  $("fbTokens").textContent = formatCount(summary.documentedMonthlyTokens);
  $("fbCredits").textContent = formatCount(summary.creditsBasedPools);
  const pools = consoleArray(result.data, ["pools", "data"]);
  if (!pools.length) {
    rows.innerHTML = '<tr><td colspan="5" class="muted">No provider pools reported.</td></tr>';
    return;
  }
  rows.replaceChildren();
  pools.slice(0, 100).forEach((pool) => {
    const row = document.createElement("tr");
    const quota = pool.quota || {};
    [
      consoleText(pool.platform || pool.poolKey),
      formatCount(pool.modelCount),
      formatCount(pool.keyCount),
      consoleText(pool.bestLabel) || formatCount(pool.documentedBudget),
      quota.remaining == null ? "—" : formatCount(quota.remaining),
    ].forEach((value) => {
      const cell = document.createElement("td");
      cell.textContent = value || "—";
      row.appendChild(cell);
    });
    rows.appendChild(row);
  });
}

/* ------------------------------------------------------------------ */
/* events + init                                                       */
/* ------------------------------------------------------------------ */

function bindEvents() {
  $("modeThreads").addEventListener("click", () => setSidebarMode("threads"));
  $("modeFiles").addEventListener("click", () => setSidebarMode("files"));
  $("modeSkills").addEventListener("click", () => { setSidebarMode("skills"); loadSkills(); });
  if ($("modeMemory")) $("modeMemory").addEventListener("click", () => { setSidebarMode("memory"); loadMemory(); });
  if ($("modeIndex")) $("modeIndex").addEventListener("click", () => { setSidebarMode("index"); loadIndex(); });
  $("newChat").addEventListener("click", newConversation);
  $("newChatTop").addEventListener("click", newConversation);
  // Thread pane scope: flip between this-project threads and all-project recents.
  $("threadScopeBtn").addEventListener("click", async () => {
    state.threadScope = state.threadScope === "all" ? "project" : "all";
    try { localStorage.setItem("freeai-thread-scope", state.threadScope); } catch { /* private mode */ }
    await loadConversations();
  });
  if ($("threadFilter")) {
    $("threadFilter").addEventListener("input", renderConversations);
    // Escape clears the filter without leaving the keyboard behind.
    $("threadFilter").addEventListener("keydown", (event) => {
      if (event.key !== "Escape") return;
      $("threadFilter").value = "";
      renderConversations();
    });
  }
  $("projectSwitcher").addEventListener("click", (event) => {
    event.stopPropagation();
    if ($("projectMenu").classList.contains("hidden")) openProjectMenu();
    else closeProjectMenu();
  });
  $("projectNew").addEventListener("click", () => {
    closeProjectMenu();
    createProject();
  });
  $("skillsOpenFolder").addEventListener("click", () => setView("skills"));
  $("skillBack").addEventListener("click", () => {
    state.openSkillId = null;
    renderSkills();
  });
  document.addEventListener("click", (event) => {
    // Close the project menu on any outside click (the switcher stops its own).
    if (!$("projectMenu").classList.contains("hidden") && !$("projectMenu").contains(event.target)) {
      closeProjectMenu();
    }
  });
  $("usageBtn").addEventListener("click", () => setView("usage"));
  $("settingsBtn").addEventListener("click", () => setView("settings"));
  $("refreshUsage").addEventListener("click", loadUsage);
  $("usageApply").addEventListener("click", () => { usageFiltersFromInputs(); state.usageQuery.page = 1; loadUsage(); });
  for (const input of ["usageModelFilter", "usageProviderFilter", "usageFrom", "usageTo"]) {
    $(input).addEventListener("keydown", (event) => {
      if (event.key === "Enter") { usageFiltersFromInputs(); state.usageQuery.page = 1; loadUsage(); }
    });
  }
  $("usageReset").addEventListener("click", () => {
    $("usageModelFilter").value = "";
    $("usageProviderFilter").value = "";
    $("usageFrom").value = "";
    $("usageTo").value = "";
    state.usageQuery = { page: 1, sort: "created_at", dir: "desc", model: "", provider: "", from: "", to: "" };
    loadUsage();
  });
  document.querySelectorAll("#usageHead th[data-sort]").forEach((th) => {
    th.addEventListener("click", () => {
      const key = th.dataset.sort;
      const query = state.usageQuery;
      if (query.sort === key) query.dir = query.dir === "asc" ? "desc" : "asc";
      else { query.sort = key; query.dir = key === "created_at" ? "desc" : "asc"; }
      query.page = 1;
      loadUsage();
    });
  });

  $("sidebarToggle").addEventListener("click", () => {
    const open = document.body.classList.toggle("nav-open");
    $("scrim").classList.toggle("hidden", !open);
  });

  /* ---- panels: left / right / bottom ------------------------------ */
  /* Sizes and visibility live in localStorage with the same pattern as the
     theme, and drive :root custom properties — no re-render involved. */
  state.panelSize = JSON.parse(localStorage.getItem("freeai-panel-size") || "{}") || {};
  const storedPanelShow = (window.SaarthiWorkspace
    ? window.SaarthiWorkspace.get().panels
    : null) || JSON.parse(localStorage.getItem("freeai-panel-show") || "{}") || {};
  // No dock exists yet (ide.js builds it), so this is the legacy default; the IDE
  // shell recomputes it with hasDock once the dock is in place.
  state.panelShow = defaultPanelShow(storedPanelShow, Boolean(document.getElementById("aiDock")));
  state.uiShow = loadUiShow();
  state.chatCenter = loadChatCenter(storedPanelShow);
  state.chatMax = loadChatMax();
  PANEL_MIN = { left: 212, right: 240, bottom: 120 };
  PANEL_MAX = { left: 560, right: 640, bottom: 520 };
  writePanelVars();
  applyPanels();
  $("leftPanelToggle").addEventListener("click", () => togglePanel("left"));
  $("rightPanelToggle").addEventListener("click", () => togglePanel("right"));
  $("bottomPanelToggle").addEventListener("click", () => togglePanel("bottom"));

  /* Layout menu: every chrome region, including the two that have no panel
     toggle, and the assistant placement. Checkbox changes flow through the
     same state as the icon buttons, so the two controls cannot disagree. */
  const layoutBtn = $("layoutBtn");
  const layoutMenu = $("layoutMenu");
  if (layoutBtn && layoutMenu) {
    layoutBtn.addEventListener("click", (event) => {
      event.stopPropagation();
      layoutMenu.classList.toggle("hidden");
      syncLayoutControls();
    });
    layoutMenu.addEventListener("click", (event) => event.stopPropagation());
    layoutMenu.addEventListener("change", (event) => {
      const input = event.target;
      const key = input && input.dataset ? input.dataset.layout : "";
      if (!key) return;
      if (key === "center") setChatCenter(Boolean(input.checked));
      else if (key === "maximize") setChatMax(Boolean(input.checked));
      else if (key in state.uiShow) { state.uiShow[key] = Boolean(input.checked); saveLayout(); applyPanels(); }
      else if (key in state.panelShow) setPanel(key, Boolean(input.checked));
    });
    if ($("layoutReset")) {
      $("layoutReset").addEventListener("click", () => {
        resetLayout();
        layoutMenu.classList.add("hidden");
      });
    }
    document.addEventListener("click", () => layoutMenu.classList.add("hidden"));
    document.addEventListener("keydown", (event) => {
      if (event.key === "Escape") layoutMenu.classList.add("hidden");
    });
  }
  document.querySelectorAll(".panel-handle").forEach((handle) => {
    handle.addEventListener("pointerdown", startPanelDrag);
  });
  scheduleRightPanelTimer();
  $("scrim").addEventListener("click", () => {
    document.body.classList.remove("nav-open");
    $("scrim").classList.add("hidden");
  });

  $("sendBtn").addEventListener("click", () => sendMessage());
  $("stopStream").addEventListener("click", stopStream);
  $("prompt").addEventListener("keydown", (event) => {
    if (event.key === "Enter" && !event.shiftKey) {
      event.preventDefault();
      sendMessage();
    }
  });
  $("prompt").addEventListener("input", () => {
    autoGrow($("prompt"));
    updateContextMeter();
    suggestSkill($("prompt").value);
  });
  $("mediaAttachBtn").addEventListener("click", () => $("mediaFileInput").click());
  $("mediaFileInput").addEventListener("change", async (event) => {
    const files = event.target.files;
    if (files && files.length) await uploadMediaFiles(files);
    event.target.value = "";
  });
  $("transcribeBtn").addEventListener("click", () => $("transcribeAudio").click());
  $("transcribeAudio").addEventListener("change", async (event) => {
    const file = event.target.files && event.target.files[0];
    if (!file) return;
    const reader = new FileReader();
    reader.onload = async () => {
      const base64 = String(reader.result).split(",")[1];
      const model = $("transcribeModel").value || state.chatModel || "auto";
      const payload = { model, audio: base64 };
      try {
        const result = await api("/api/transcribe", { method: "POST", body: JSON.stringify(payload) });
        if (result.ok) {
          const answer = (result.data && result.data.text) || "";
          if (answer) {
            sendMessage({ content: answer, role: "user" });
          }
        } else {
          toast(result.data && result.data.error ? result.data.error : "Transcription failed.");
        }
      } catch (error) {
        toast("Transcription error: " + (error && error.message ? error.message : "unknown"));
      }
    };
    reader.readAsDataURL(file);
    event.target.value = "";
  });
  $("semanticBtn").addEventListener("click", () => semanticSearch());
  $("attachContextBtn").addEventListener("click", attachFromComposer);
  $("deepToggle").addEventListener("click", () => setDeepSearch(!state.deepSearch));
  initComposerOverflow();
  $("skillPickerBtn").addEventListener("click", (event) => {
    event.stopPropagation();
    toggleSkillMenu();
  });
  $("skillMenu").addEventListener("click", (event) => event.stopPropagation());
  // Model picker: same pattern as the skill menu.
  $("modelChip").addEventListener("click", (event) => {
    event.stopPropagation();
    toggleModelMenu();
  });
  $("modelMenu").addEventListener("click", (event) => event.stopPropagation());
  // Thinking control: same menu pattern as the model picker.
  $("thinkBtn").addEventListener("click", (event) => {
    event.stopPropagation();
    toggleThinkingMenu();
  });
  $("thinkingMenu").addEventListener("click", (event) => event.stopPropagation());
  document.addEventListener("click", () => toggleThinkingMenu(false));
  $("prompt").addEventListener("input", syncThinkingDirective);
  $("testOpenAI").addEventListener("click", () => { void testOpenAIPlatform(); });
  renderThinkingChip();
  $("modelFilter").addEventListener("input", () => renderModelMenu());
  document.addEventListener("click", () => toggleModelMenu(false));
  // Mode picker (Build/Plan); persists the choice like the model chip.
  const restore = (key, fallback) => {
    try { return localStorage.getItem(key); } catch { return fallback; }
  };
  const savedModel = restore("freeai-chat-model", "") || "";
  const savedMode = restore("freeai-chat-mode", "");
  if (savedModel) state.chatModel = savedModel;
  setChatMode(savedMode === "plan" ? "plan" : "build");
  renderModelChipLabel();
  $("skillChipClear").addEventListener("click", () => {
    state.activeSkillId = null;
    state.suggestedSkillId = null;
    renderSkillChip();
    if ($("skillMenu") && !$("skillMenu").classList.contains("hidden")) renderSkillMenu();
  });
  document.addEventListener("click", closeSkillMenu);
  $("contextClear").addEventListener("click", () => {
    state.chatContext = null;
    renderContextChip();
    updateContextMeter();
  });
  document.querySelectorAll("[data-prompt]").forEach((button) => {
    button.addEventListener("click", () => {
      $("prompt").value = button.dataset.prompt;
      autoGrow($("prompt"));
      $("prompt").focus();
    });
  });

  $("openFolderBtn").addEventListener("click", openFolderDialog);
  $("scratchBtn").addEventListener("click", openScratchPad);
  $("recoveredDiscard").addEventListener("click", () => { void discardAllDrafts(); });
  $("wsClose").addEventListener("click", closeWorkspace);
  $("folderCancel").addEventListener("click", () => hideModal($("folderModal")));
  $("folderCancelIcon").addEventListener("click", () => hideModal($("folderModal")));
  $("folderHome").addEventListener("click", () => { $("folderInput").value = state.home; });
  $("folderBrowse").addEventListener("click", async () => {
    if (!closeAllFileTabs()) return;
    showFolderMessage("Opening the system folder dialog…", true);
    const result = await api("/api/workspace/pick", { method: "POST", body: "{}" });
    if (!result.ok) {
      showFolderMessage(result.data.error || "Could not open the folder dialog.", false);
      return;
    }
    if (result.data.picked) {
      await applyWorkspacePayload(result.data);
      return;
    }
    $("folderMessage").className = "notice hidden";
    if (result.data.message) showFolderMessage(result.data.message, false);
  });
  $("folderOpen").addEventListener("click", () => {
    const path = $("folderInput").value.trim();
    if (!path) {
      showFolderMessage("Enter the absolute path of a folder.", false);
      return;
    }
    openWorkspacePath(path);
  });
  $("folderInput").addEventListener("keydown", (event) => {
    if (event.key === "Enter") {
      event.preventDefault();
      $("folderOpen").click();
    }
  });

  $("newFileBtn").addEventListener("click", () => {
    const selected = state.tree.selected;
    const base = selected ? (selected.dir ? selected.path : parentPath(selected.path)) : "";
    createItem({ isDir: false, base });
  });
  $("newFolderBtn").addEventListener("click", () => {
    const selected = state.tree.selected;
    const base = selected ? (selected.dir ? selected.path : parentPath(selected.path)) : "";
    createItem({ isDir: true, base });
  });
  $("renameBtn").addEventListener("click", renameSelected);
  $("deleteBtn").addEventListener("click", deleteSelected);
  if ($("previewBtn")) {
    $("previewBtn").addEventListener("click", () => {
      const selected = state.tree.selected;
      if (selected && !selected.dir && typeof window.previewArtifact === "function") {
        void window.previewArtifact(selected.path);
      }
    });
  }

  $("saveBtn").addEventListener("click", saveActiveFile);
  $("formatBtn").addEventListener("click", formatActiveFile);
  $("revertBtn").addEventListener("click", revertActiveFile);
  $("attachFileBtn").addEventListener("click", attachActiveToChat);
  $("copyPathBtn").addEventListener("click", () => {
    const file = activeFile();
    if (file) copyText(file.scratch ? "Scratch pad" : file.path, "Path copied.");
  });
  $("codeArea").addEventListener("input", () => {
    onEditorInput();
    // A chooser belongs to the name it was opened on; typing dismisses it.
    if (places.open) closePlaces();
    if (fileSymbols.open) closeSymbols();
    scheduleDraft();
    // An open list follows the word being typed; a closed one stays shut until
    // Ctrl+Space asks again.
    if (!completions.open) return;
    clearTimeout(completionTimer);
    completionTimer = setTimeout(() => { void requestCompletions(); }, 120);
  });
  $("codeArea").addEventListener("keydown", (event) => {
    if (fileSymbols.open) {
      if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        event.preventDefault();
        moveSymbol(event.key === "ArrowDown" ? 1 : -1);
        return;
      }
      if (event.key === "Enter") {
        event.preventDefault();
        acceptSymbol();
        return;
      }
      if (event.key === "Escape") {
        event.preventDefault();
        closeSymbols();
        return;
      }
    }
    if (places.open) {
      if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        event.preventDefault();
        movePlace(event.key === "ArrowDown" ? 1 : -1);
        return;
      }
      if (event.key === "Enter") {
        event.preventDefault();
        acceptPlace();
        return;
      }
      if (event.key === "Escape") {
        event.preventDefault();
        closePlaces();
        return;
      }
    }
    if (event.code === "KeyO" && event.shiftKey && (event.ctrlKey || event.metaKey)) {
      event.preventDefault();
      void gotoSymbol();
      return;
    }
    if (event.key === "F12" && event.shiftKey) {
      event.preventDefault();
      void findReferences();
      return;
    }
    if (event.key === "F12") {
      event.preventDefault();
      void gotoDefinition();
      return;
    }
    if (completions.open) {
      if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        event.preventDefault();
        moveCompletion(event.key === "ArrowDown" ? 1 : -1);
        return;
      }
      if (event.key === "Enter" || event.key === "Tab") {
        event.preventDefault();
        acceptCompletion();
        return;
      }
      if (event.key === "Escape") {
        event.preventDefault();
        closeCompletions();
        return;
      }
    }
    if (event.code === "Space" && (event.ctrlKey || event.metaKey)) {
      event.preventDefault();
      void requestCompletions();
      return;
    }
    if (event.key === "Tab") {
      event.preventDefault();
      const area = $("codeArea");
      const start = area.selectionStart;
      const end = area.selectionEnd;
      if (event.shiftKey) {
        const before = area.value.slice(0, start);
        const remove = before.endsWith("  ") ? 2 : before.endsWith(" ") ? 1 : 0;
        if (remove) area.value = area.value.slice(0, start - remove) + area.value.slice(start);
        area.selectionStart = area.selectionEnd = start - remove;
      } else {
        area.value = `${area.value.slice(0, start)}  ${area.value.slice(end)}`;
        area.selectionStart = area.selectionEnd = start + 2;
      }
      onEditorInput();
      return;
    }
    if (event.key === "s" && (event.ctrlKey || event.metaKey)) {
      event.preventDefault();
      // The document-level shortcut also listens for Ctrl+S; stop the bubbling
      // duplicate so a save is never issued twice.
      event.stopPropagation();
      saveActiveFile();
    }
  });
  ["click", "keyup"].forEach((type) => $("codeArea").addEventListener(type, updateCursor));
  $("codeArea").addEventListener("scroll", () => { $("gutter").scrollTop = $("codeArea").scrollTop; });

  $("messages").addEventListener("click", (event) => {
    const button = event.target.closest("[data-copy-code]");
    if (!button) return;
    const block = button.closest(".code-block");
    const code = block ? block.querySelector("pre code") : null;
    if (code) copyText(code.textContent, "Code copied.");
  });

  $("promptCancel").addEventListener("click", () => settleName(null));
  $("promptCancelIcon").addEventListener("click", () => settleName(null));
  $("promptSubmit").addEventListener("click", () => settleName($("promptInput").value.trim() || null));
  $("promptInput").addEventListener("keydown", (event) => {
    if (event.key === "Enter") {
      event.preventDefault();
      settleName($("promptInput").value.trim() || null);
    }
  });

  $("workflowNew").addEventListener("click", () => {
    $("workflowForm").dataset.editing = "";
    $("workflowName").value = "";
    $("workflowPrompt").value = "";
    if ($("workflowNodes")) $("workflowNodes").value = "";
    if ($("workflowScheduleMinutes")) $("workflowScheduleMinutes").value = "0";
    fillSkillOptions("");
    workflowGraph = [];
    selectedWorkflowNode = "";
    $("workflowForm").classList.remove("hidden");
    renderWorkflowCanvas();
    $("workflowName").focus();
  });
  $("workflowCancel").addEventListener("click", () => $("workflowForm").classList.add("hidden"));
  if ($("workflowRunsRefresh")) $("workflowRunsRefresh").addEventListener("click", loadWorkflowRuns);
  if ($("workflowImport")) {
    $("workflowImport").addEventListener("click", () => {
      if ($("workflowImportFile")) $("workflowImportFile").click();
    });
  }
  if ($("workflowImportFile")) {
    $("workflowImportFile").addEventListener("change", () => {
      importWorkflowFile($("workflowImportFile").files[0]);
      $("workflowImportFile").value = "";
    });
  }
  document.querySelectorAll("[data-add-node]").forEach((button) => {
    button.addEventListener("click", () => addWorkflowNode(button.dataset.addNode));
  });
  if ($("workflowNodeDelete")) $("workflowNodeDelete").addEventListener("click", deleteWorkflowNode);
  if ($("workflowNodes")) {
    $("workflowNodes").addEventListener("change", () => {
      const parsed = readWorkflowGraph();
      if (parsed === null) {
        toast("Graph JSON must be an array of nodes.");
        return;
      }
      workflowGraph = parsed;
      if (!workflowGraph.some((node) => String(node.id || "") === selectedWorkflowNode)) {
        selectedWorkflowNode = "";
      }
      renderWorkflowCanvas();
    });
  }
  $("workflowForm").addEventListener("submit", async (event) => {
    event.preventDefault();
    let nodes = [];
    const rawNodes = $("workflowNodes") ? $("workflowNodes").value.trim() : "";
    if (rawNodes) {
      try {
        nodes = JSON.parse(rawNodes);
      } catch (_error) {
        toast("Nodes must be valid JSON.");
        return;
      }
      if (!Array.isArray(nodes)) {
        toast("Nodes must be a JSON array.");
        return;
      }
    }
    const payload = {
      id: $("workflowForm").dataset.editing || "",
      name: $("workflowName").value.trim(),
      prompt: $("workflowPrompt").value.trim(),
      skill: $("workflowSkill") ? $("workflowSkill").value : "",
      nodes,
      everyMinutes: $("workflowScheduleMinutes")
        ? Number($("workflowScheduleMinutes").value || 0)
        : 0,
    };
    const result = await api("/api/workflows", { method: "POST", body: JSON.stringify(payload) });
    if (!result.ok) {
      toast(result.data.error || "Could not save that workflow.");
      return;
    }
    $("workflowForm").classList.add("hidden");
    toast("Workflow saved.");
    loadWorkflows();
  });

  $("baseUrl").addEventListener("input", markActivePreset);
  $("settingsForm").addEventListener("submit", saveSettings);
  $("forgetApiKey").addEventListener("click", () => forgetSavedKey("api_key", $("forgetApiKey"), $("keyStatus")));
  $("forgetOpenaiKey").addEventListener("click", () => forgetSavedKey("openai_api_key", $("forgetOpenaiKey"), $("openaiKeyStatus")));
  $("forgetSearchKey").addEventListener("click", () => forgetSavedKey("search_api_key", $("forgetSearchKey"), $("searchKeyStatus")));
  if ($("searchProvider")) $("searchProvider").addEventListener("change", updateSearchProviderFields);
  if ($("testSearchConnection")) $("testSearchConnection").addEventListener("click", () => void testSearchConnection());
  $("testConnection").addEventListener("click", testConnection);
  wireProviders();
  wireExternalFreeLlmApi();
  $("openProviderDashboardSettings").addEventListener("click", openProviderDashboard);
  $("adaptiveRouting").addEventListener("change", () => {
    $("adaptiveTiersRow").classList.toggle("hidden", !$("adaptiveRouting").checked);
  });

  $("routerBtn").addEventListener("click", () => setView("router"));
  [["workspacesBtn", "workspaces"], ["agentsBtn", "agents"], ["integrationsBtn", "integrations"], ["artifactsBtn", "artifacts"], ["automationBtn", "automation"], ["localBtn", "local"], ["runsBtn", "runs"], ["engineeringBtn", "engineering"], ["improveBtn", "improve"], ["qualityBtn", "quality"], ["devopsBtn", "devops"], ["collabBtn", "collab"], ["securityBtn", "security"], ["knowledgeBtn", "knowledge"], ["marketplaceBtn", "marketplace"], ["performanceBtn", "performance"]].forEach(([id, view]) => {

    $(id).addEventListener("click", () => setView(view));
  });
  $("perfRefresh").addEventListener("click", () => void loadPerformance());
  $("perfSample").addEventListener("click", async () => { await api("/api/performance/sample", { method: "POST", body: "{}" }); await loadPerformance(); });
  $("perfBenchmark").addEventListener("click", () => void runPerformanceBenchmark());
  $("perfBaseline").addEventListener("click", () => void recordPerformanceBaseline());
  $("perfRegressions").addEventListener("click", () => void checkPerformanceRegressions());
  $("perfMaintenance").addEventListener("click", async () => { const r = await api("/api/performance/maintenance", { method: "POST", body: "{}" }); $("perfBenchNote").textContent = r.ok ? `Telemetry pruned: ${r.data.deleted ?? 0} row(s).` : (r.data.error || "Maintenance failed."); });
  $("perfSettingsSave").addEventListener("click", () => void savePerformanceSettings());
  $("consoleRefresh").addEventListener("click", loadConsoleStatus);
  $("routerListRefresh").addEventListener("click", loadRouterList);
  $("consoleDashboard").addEventListener("click", openProviderDashboard);
  $("consoleStart").addEventListener("click", async () => {
    $("consoleState").textContent = "Starting the router…";
    const result = await api("/api/router/start", { method: "POST", body: "{}" });
    if (!result.ok) $("consoleMessage").textContent = result.data.error || "Could not start the router.";
    await loadConsoleStatus();
  });
  $("consoleStop").addEventListener("click", async () => {
    $("consoleState").textContent = "Stopping the router…";
    const result = await api("/api/router/stop", { method: "POST", body: "{}" });
    if (!result.ok) $("consoleMessage").textContent = result.data.error || "Could not stop the router.";
    await loadConsoleStatus();
  });
  $("consoleLogin").addEventListener("submit", async (event) => {
    event.preventDefault();
    const email = $("consoleEmail").value.trim();
    const password = $("consolePassword").value;
    if (!email || !password) return;
    const result = await api("/api/router/console/login", {
      method: "POST",
      body: JSON.stringify({ email, password }),
    });
    if (!result.ok) {
      renderConsoleAuth(false, result.data.error || "Sign-in failed.");
      return;
    }
    $("consolePassword").value = "";
    await loadConsoleStatus();
  });
  document.querySelectorAll("[data-console]").forEach((button) => {
    button.addEventListener("click", () => loadConsolePane(button.dataset.console));
  });
  $("keyForm").addEventListener("submit", async (event) => {
    event.preventDefault();
    const platform = $("keyPlatform").value.trim();
    if (!platform) return;
    const payload = { platform };
    const key = $("keyValue").value.trim();
    const label = $("keyLabel").value.trim();
    if (key) payload.key = key;
    if (label) payload.label = label;
    const result = await consoleApi("keys", { method: "POST", body: JSON.stringify(payload) });
    if (!result.ok) {
      consoleKeyMessage(result.data.error || "Could not add that key.", false);
      return;
    }
    $("keyValue").value = "";
    $("keyLabel").value = "";
    consoleKeyMessage(`${platform} key added.`, true);
    await loadConsoleKeys();
  });
  $("modelSearch").addEventListener("input", renderConsoleModels);
  $("modelReload").addEventListener("click", loadConsoleModels);
  $("routingReload").addEventListener("click", loadConsoleRouting);
  $("routingSave").addEventListener("click", saveConsoleRouting);
  $("analyticsReload").addEventListener("click", loadConsoleAnalytics);
  $("analyticsRange").addEventListener("change", loadConsoleAnalytics);
  $("logsReload").addEventListener("click", loadConsoleLogs);
  $("logLevel").addEventListener("change", loadConsoleLogs);
  $("logsClear").addEventListener("click", async () => {
    if (!confirm("Clear the router log buffer?")) return;
    const result = await consoleApi("logs/clear", { method: "POST", body: "{}" });
    if (!result.ok) toast(result.data.error || "Could not clear the logs.");
    await loadConsoleLogs();
  });
  $("budgetReload").addEventListener("click", loadConsoleBudget);

  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape") {
      if (!$("promptModal").classList.contains("hidden")) settleName(null);
      if (!$("folderModal").classList.contains("hidden")) hideModal($("folderModal"));
      document.body.classList.remove("nav-open");
      $("scrim").classList.add("hidden");
    }
  });

  // The VS Code extension frames this UI and forwards editor selections into
  // it. Only accept that message inside a frame, and only from the extension's
  // own wrapper document.
  window.addEventListener("message", (event) => {
    const data = event.data;
    if (!data || data.type !== "freeai:prefill" || data.source !== "free-ai-studio-extension") return;
    if (window.parent === window) return;
    if (data.prompt) {
      $("prompt").value = String(data.prompt);
      autoGrow($("prompt"));
    }
    if (data.code) {
      state.chatContext = {
        path: `selection (${data.language || "text"})`,
        scratch: true,
        content: String(data.code),
        language: String(data.language || "text"),
      };
      renderContextChip();
    }
    updateContextMeter();
    $("prompt").focus();
  });

  window.addEventListener("beforeunload", (event) => {
    const dirty = [...state.files.values()].filter((file) => file.content !== file.original);
    if (dirty.length) {
      event.preventDefault();
      event.returnValue = "";
    }
  });
}

/* ------------------------------------------------------------------ */
/* local AI: real runtime state from /api/local — nothing fabricated   */
/* ------------------------------------------------------------------ */

state.localStatus = null;
state.localModels = null;
state.localHardware = null;
state.localPulling = null;

async function loadLocal() {
  const [status, models] = await Promise.all([api("/api/local/status"), api("/api/local/models")]);
  state.localStatus = status.ok ? status.data : null;
  if (status.ok) {
    const runtime = status.data.runtime || {};
    state.localPulling = status.data.pulling || null;
    renderLocalStatus();
    if (!runtime.installed) {
      // No runtime: the model list would only echo the failure.
      state.localModels = { ok: false, models: [], error: status.data.runtime && status.data.runtime.error || "" };
    }
  }
  if (models.ok !== undefined) state.localModels = models.data;
  renderLocalModels();
  void refreshLocalHardware();
  const cfg = await api("/api/config");
  if (cfg.ok) {
    $("localBaseUrl").value = cfg.data.local_base_url || "http://127.0.0.1:11434";
    $("localSelectedInput").value = cfg.data.local_model || "";
    setLocalChatToggle(Boolean(cfg.data.local_chat), cfg.data.local_model);
  }
}

function setLocalChatToggle(on, selectedModel) {
  const button = $("localChatToggle");
  if (!button) return;
  button.setAttribute("aria-pressed", String(on));
  button.textContent = `Use for chat & runs: ${on ? "on" : "off"}`;
  button.classList.toggle("btn-accent", on);
  button.classList.toggle("btn-quiet", !on);
  button.disabled = on && !(selectedModel || "").trim();
  button.title = on && !(selectedModel || "").trim()
    ? "Select a local model first"
    : "When on, chat and agent runs go only to this computer's local runtime — never to a remote provider.";
}

function renderLocalStatus() {
  const status = state.localStatus;
  const dot = $("localStatusDot");
  const title = $("localStatusTitle");
  const detail = $("localStatusDetail");
  const hint = $("localStatusHint");
  const setupCard = $("localSetupCard");
  if (!status) {
    dot.className = "status-dot status-off";
    title.textContent = "Local runtime status unknown";
    detail.textContent = "Could not reach the server endpoint. Refresh to retry.";
    hint.classList.add("hidden");
    setupCard.classList.remove("hidden");
    return;
  }
  const runtime = status.runtime || {};
  const pulling = status.pulling;
  const runtimeName = runtime.name || "Local runtime";
  const pullForm = $("localPullForm");
  if (pullForm) pullForm.classList.toggle("hidden", runtime.installed && runtime.pull_supported === false);
  if (pulling) {
    dot.className = "status-dot status-busy";
    title.textContent = `${runtimeName} — pulling ${pulling}`;
    detail.textContent = "Downloading in the background; this panel refreshes as progress lands.";
  } else if (runtime.installed) {
    const selectedOk = status.selected_model_is_installed;
    dot.className = "status-dot status-ok";
    title.textContent = `${runtimeName} ${runtime.version && runtime.version !== "unknown" ? runtime.version : ""} — detected and reachable`.trim();
    detail.textContent = status.model_count === 1
      ? "1 installed model on this computer."
      : `${status.model_count} installed models on this computer.`;
    if (status.selected_model && selectedOk === false) {
      dot.className = "status-dot status-warn";
      detail.textContent = `The saved model "${status.selected_model}" is not installed on this endpoint. Pull it below or pick another.`;
    }
    setupCard.classList.add("hidden");
  } else {
    dot.className = "status-dot status-off";
    title.textContent = "Local runtime not detected";
    detail.textContent = runtime.error || "Nothing answered on the local endpoint.";
    hint.textContent = runtime.setup_hint || "";
    hint.classList.toggle("hidden", !runtime.setup_hint);
    setupCard.classList.remove("hidden");
  }
}

function fmtBytes(value) {
  if (value == null || Number.isNaN(Number(value))) return null;
  const units = ["B", "KB", "MB", "GB", "TB"];
  let size = Number(value);
  let unit = 0;
  while (size >= 1000 && unit < units.length - 1) { size /= 1024; unit += 1; }
  return `${size >= 10 || unit === 0 ? Math.round(size) : size.toFixed(1)} ${units[unit]}`;
}

function renderLocalModels() {
  const list = $("localModelsList");
  const dataset = $("localModelTags");
  list.replaceChildren();
  dataset.replaceChildren();
  const payload = state.localModels;
  if (!payload || payload.ok === false) {
    const empty = document.createElement("p");
    empty.className = "run-empty";
    empty.textContent = payload && payload.error
      ? `Model list unavailable: ${payload.error}`
      : "Start the runtime to see the models installed on this computer.";
    list.appendChild(empty);
    return;
  }
  const models = payload.models || [];
  models.forEach((model) => {
    const option = document.createElement("option");
    option.value = model.name;
    dataset.appendChild(option);
  });
  if (!models.length) {
    const empty = document.createElement("p");
    empty.className = "run-empty";
    empty.textContent = "No models are installed yet. Pull one below — quantized small coding models are the easiest start.";
    list.appendChild(empty);
    return;
  }
  state.localModels = null;
  models.forEach((model) => list.appendChild(localModelCard(model)));
}

function localModelCard(model) {
  const selected = state.localStatus && state.localStatus.selected_model === model.name;
  const card = document.createElement("article");
  card.className = "card local-model-card" + (selected ? " selected" : "");
  const head = document.createElement("div");
  head.className = "local-model-head";
  const name = document.createElement("strong");
  name.textContent = model.name;
  head.appendChild(name);
  if (selected) {
    const pill = document.createElement("span");
    pill.className = "status-pill run-status run-ok";
    pill.textContent = "selected";
    head.appendChild(pill);
  }
  card.appendChild(head);
  const meta = document.createElement("p");
  meta.className = "muted local-model-meta";
  const size = fmtBytes(model.size_bytes) || "size unknown";
  meta.textContent = `${model.family || "unknown"} · ${model.parameter_size || "unknown"} · ${model.quantization || "unknown"} · ${size}`;
  card.appendChild(meta);
  const actions = document.createElement("div");
  actions.className = "local-model-actions";
  const useBtn = document.createElement("button");
  useBtn.type = "button";
  useBtn.className = "btn " + (selected ? "btn-quiet" : "btn-accent") + " btn-small";
  useBtn.textContent = selected ? "Selected" : "Use this model";
  useBtn.disabled = Boolean(selected);
  useBtn.addEventListener("click", async () => {
    const result = await api("/api/local/select", {
      method: "POST",
      body: JSON.stringify({ model: model.name }),
    });
    if (!result.ok) { toast(result.data.error || "Could not select the model."); return; }
    toast(`Selected local model: ${model.name}.`);
    void loadLocal();
  });
  actions.appendChild(useBtn);
  card.appendChild(actions);
  return card;
}

async function refreshLocalHardware() {
  const result = await api("/api/local/hardware");
  if (!result.ok) return;
  state.localHardware = result.data;
  renderLocalHardware();
}

function renderLocalHardware() {
  const hw = state.localHardware;
  const box = $("localHardware");
  if (!box || !hw) return;
  const row = (label, value) => `<div><dt>${label}</dt><dd>${value}</dd></div>`;
  const cores = hw.logical_cores == null ? "Unknown" : `${hw.logical_cores} logical cores`;
  const ram = hw.ram_total_bytes == null ? "Unknown" : fmtBytes(hw.ram_total_bytes);
  const gpu = hw.gpu_list == null ? "Unknown" : hw.gpu_list.join(", ");
  const disk = hw.disk_free_bytes == null ? "Unknown" : `${fmtBytes(hw.disk_free_bytes) || "?"} of ${fmtBytes(hw.disk_total_bytes) || "?"} free`;
  box.innerHTML = [
    row("CPU", `${escLocal(hw.cpu_model || "Unknown")} — ${cores}`),
    row("System RAM", ram),
    row("GPU", gpu),
    row("Disk (workspace drive)", hw.disk_path ? `${disk} at ${escLocal(hw.disk_path)}` : disk),
  ].join("");
  $("localRecommendation").textContent = hw.recommendation || "";
}

function escLocal(text) {
  return String(text).replace(/[&<>"]/g, (ch) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[ch]));
}

function setupLocalControls() {
  $("localRefreshBtn").addEventListener("click", () => void loadLocal());
  $("localRefreshModelsBtn").addEventListener("click", () => void loadLocal());
  $("localHardwareBtn").addEventListener("click", () => void refreshLocalHardware());
  $("localEndpointForm").addEventListener("submit", async (event) => {
    event.preventDefault();
    const payload = {
      base_url: $("localBaseUrl").value.trim(),
      model: $("localSelectedInput").value.trim(),
    };
    const result = await api("/api/local/select", { method: "POST", body: JSON.stringify(payload) });
    if (!result.ok) { toast(result.data.error || "Could not save the local selection."); return; }
    toast("Local runtime settings saved.");
    void loadLocal();
  });
  $("localChatToggle").addEventListener("click", async () => {
    const currentlyOn = $("localChatToggle").getAttribute("aria-pressed") === "true";
    const result = await api("/api/local/select", {
      method: "POST",
      body: JSON.stringify({ chat: !currentlyOn }),
    });
    if (!result.ok) { toast(result.data.error || "Could not change the local mode."); return; }
    toast(!currentlyOn
      ? "Local AI mode is on — chat and agent runs now use only the local runtime."
      : "Local AI mode is off — the router answers again.");
    void loadLocal();
  });
  $("localPullForm").addEventListener("submit", async (event) => {
    event.preventDefault();
    const tag = $("localPullModel").value.trim();
    if (!tag) return;
    const result = await api("/api/local/pull", { method: "POST", body: JSON.stringify({ model: tag }) });
    if (!result.ok) { toast(result.data.error || "Could not start the pull."); return; }
    $("localPullStatus").textContent = `Pulling ${tag}…`;
    state.localPulling = tag;
    void loadLocal();
  });
}

function handleLocalEvent(data) {
  if (data.type === "local-pull") {
    const status = $("localPullStatus");
    if (status) {
      if (data.phase === "progress") status.textContent = `Pulling ${data.model}… ${data.detail}`;
      else if (data.phase === "success") { status.textContent = `"${data.model}" downloaded successfully.`; state.localPulling = null; if (state.view === "local") void loadLocal(); }
      else if (data.phase === "failed") { status.textContent = `Pull of ${data.model} failed: ${data.detail}`; state.localPulling = null; if (state.view === "local") void loadLocal(); }
      else if (data.phase === "finish") { if (state.localPulling === data.model) { state.localPulling = null; if (state.view === "local") void loadLocal(); } }
    }
    return;
  }
  if (data.type === "local-models-changed" && state.view === "local") void loadLocal();
}

/* ------------------------------------------------------------------ */
/* agent runs: autonomous goal execution with approvals                */
/* ------------------------------------------------------------------ */

state.agentRuns = [];
state.openRun = null;
state.runDetail = null;

const RUN_STATUS_CLASS = {
  queued: "run-queue",
  running: "run-running",
  awaiting_approval: "run-await",
  paused: "run-pause",
  succeeded: "run-ok",
  failed: "run-fail",
  cancelled: "run-done",
  interrupted: "run-done",
};

function runAgo(seconds) {
  const delta = Math.max(0, Date.now() / 1000 - seconds);
  if (delta < 60) return "just now";
  if (delta < 3600) return `${Math.floor(delta / 60)} min ago`;
  if (delta < 86400) return `${Math.floor(delta / 3600)} h ago`;
  return `${Math.floor(delta / 86400)} d ago`;
}

async function loadRuns() {
  // The board and the cards come from the same query on the server, so a run can
  // never be counted in one and missing from the other.
  const [result, overview] = await Promise.all([api("/api/runs"), api("/api/runs/overview")]);
  if (!result.ok) {
    toast(result.data.error || "Could not load agent runs.");
    return;
  }
  state.agentRuns = result.data.runs || [];
  state.runOverview = overview.ok ? overview.data : null;
  renderRuns();
}

/* An agent event means the panel's numbers changed. The board, the cards and the
   open run's step log all come from the server, so they are re-read instead of
   patched locally: a run that parked, paused or failed must never keep reading as
   still working. */
async function refreshRunsPanel(runId) {
  if (!$("runsList")) return;
  await loadRuns();
  if (state.openRun && (!runId || runId === state.openRun)) await loadRunDetail();
}

function formatDuration(seconds) {
  const total = Math.max(0, Math.round(seconds || 0));
  if (total < 60) return `${total}s`;
  if (total < 3600) return `${Math.floor(total / 60)}m ${total % 60}s`;
  return `${Math.floor(total / 3600)}h ${Math.floor((total % 3600) / 60)}m`;
}

/* Cross-run dashboard: what is live now, what is stuck on a human, and what the
   recent runs have cost in steps and tokens. */
function renderRunBoard() {
  const board = document.createElement("div");
  board.className = "stats-grid run-board";
  const overview = state.runOverview;
  if (!overview) return board;
  const counts = overview.counts || {};
  const totals = overview.totals || {};
  const facts = [
    ["Live runs", totals.live || 0, "working, waiting for approval, or paused"],
    ["Queued", counts.queued || 0, "waiting for a free slot or for a dependency to succeed"],
    ["Awaiting approval", counts.awaiting_approval || 0, "each blocks until answered"],
    ["Paused", counts.paused || 0, "parked between steps; resume when ready"],
    ["Failed", counts.failed || 0, "recent runs that ended badly"],
    ["Tokens", Number(totals.tokens || 0).toLocaleString(), "reported by the run models"],
    ["Steps", Number(totals.steps || 0).toLocaleString(), "across the runs listed"],
  ];
  facts.forEach(([label, value, hint]) => {
    const card = document.createElement("div");
    card.className = "stat-card";
    const name = document.createElement("span");
    name.textContent = label;
    const strong = document.createElement("strong");
    strong.textContent = value;
    card.append(name, strong);
    card.title = hint;
    board.appendChild(card);
  });
  return board;
}

/* One live run's second line: what it is doing, how many distinct files it has
   written, and the model. Counts only, so the wording stays testable. */
function liveRunNote(run) {
  const tool = run && run.currentTool ? `now ${run.currentTool}` : "between steps";
  const count = run && Array.isArray(run.files) ? run.files.length : 0;
  const files = count ? ` · ${count} file${count === 1 ? "" : "s"}` : "";
  return `${tool}${files} · ${(run && run.model) || "auto"}`;
}

function renderLiveRuns(runs) {
  if (!Array.isArray(runs) || !runs.length) return null;
  const box = document.createElement("section");
  box.className = "card";
  const head = document.createElement("div");
  head.className = "table-head";
  const title = document.createElement("h3");
  title.textContent = "Live now";
  const hint = document.createElement("small");
  hint.className = "muted";
  hint.textContent = "current step · written files";
  head.append(title, hint);
  box.appendChild(head);
  runs.slice(0, 12).forEach((run) => {
    const row = document.createElement("div");
    row.className = "skill-row";
    const main = document.createElement("div");
    main.className = "skill-main";
    const strong = document.createElement("strong");
    strong.textContent = run.goal || run.id;
    const step = document.createElement("p");
    step.textContent = run.currentSummary || "No step recorded yet.";
    const meta = document.createElement("small");
    meta.className = "skill-path";
    meta.textContent = liveRunNote(run);
    main.append(strong, step, meta);
    row.appendChild(main);
    if (Array.isArray(run.files) && run.files.length) {
      row.title = `Files: ${run.files.join(", ")}`;
    }
    box.appendChild(row);
  });
  return box;
}

function renderRuns() {
  const box = $("runsList");
  if (!box) return;
  box.innerHTML = "";
  if (state.runOverview) {
    box.appendChild(renderRunBoard());
    const live = renderLiveRuns(state.runOverview.liveRuns);
    if (live) box.appendChild(live);
  }
  if (!state.agentRuns.length) {
    const empty = document.createElement("p");
    empty.className = "run-empty";
    empty.textContent = state.workspace
      ? "No runs yet. Give the agent a goal above — it plans, edits and verifies inside the open workspace."
      : "No runs yet. Open a workspace folder first (Spaces → open a folder) — agent runs work inside it.";
    box.appendChild(empty);
    return;
  }
  state.agentRuns.forEach((run) => box.appendChild(renderRunCard(run)));
}

function renderRunCard(run) {
  const card = document.createElement("article");
  card.className = "card run-card";
  const head = document.createElement("button");
  head.type = "button";
  head.className = "run-head";
  const title = document.createElement("div");
  title.className = "run-title";
  const pill = document.createElement("span");
  pill.className = `status-pill run-status ${(RUN_STATUS_CLASS[run.status] || "")}`;
  pill.textContent = run.status.replace("_", " ");
  title.appendChild(pill);
  const goal = document.createElement("span");
  goal.className = "run-goal";
  goal.textContent = run.goal;
  title.appendChild(goal);
  head.appendChild(title);
  const meta = document.createElement("span");
  meta.className = "run-meta";
  // Adaptive runs record which model answered; base-model runs stay unlabelled.
  const modelTag = run.model ? ` · ${run.model}` : "";
  const modeTag = run.mode === "crew" && Array.isArray(run.crew) && run.crew.length
    ? ` · crew: ${run.crew.join(" → ")}`
    : run.mode ? ` · ${run.mode}` : "";
  const profileTag = run.profile && run.profile !== "coding" ? ` · ${run.profile}` : "";
  // A run that named its own reasoning level says so; blank means the agent
  // level from Settings applied, which needs no label of its own.
  const thinkingTag = run.thinking ? ` · think: ${run.thinking}` : "";
  // The discovered tool count comes from the run's own catalogue snapshot, so
  // a run that found nothing says so instead of implying it had tools.
  const mcpTag = run.allowMcp ? ` · mcp: ${run.mcpTools || 0} tool${run.mcpTools === 1 ? "" : "s"}` : "";
  const tokenTag = run.tokens ? ` · ${Number(run.tokens).toLocaleString()} tokens` : "";
  const durationTag = run.elapsedSeconds ? ` · ${formatDuration(run.elapsedSeconds)}` : "";
  // A queued run has done no work yet, so it says where it is in line instead of
  // implying progress; a run that waited shows the work time, not the wait.
  const queueTag = run.status === "queued" && run.queuePosition ? ` · queue #${run.queuePosition}` : "";
  const depTag = Array.isArray(run.dependsOn) && run.dependsOn.length ? ` · waits on ${run.dependsOn.length} run${run.dependsOn.length === 1 ? "" : "s"}` : "";
  // A retry links back to the run it was started from, so the card says where
  // the goal and settings came from instead of looking like a duplicate.
  const retryTag = run.retryOf ? ` · retry of ${String(run.retryOf).slice(0, 8)}` : "";
  // What the run was handed before its first step: labels only, because the
  // block itself belongs in the detail view, not on fifty cards.
  const ctx = run.context || {};
  const ctxMemory = Array.isArray(ctx.memory) ? ctx.memory : [];
  const ctxCode = Array.isArray(ctx.code) ? ctx.code : [];
  const ctxParts = [];
  if (ctxMemory.length) ctxParts.push(`${ctxMemory.length} memory`);
  if (ctxCode.length) ctxParts.push(`${ctxCode.length} code`);
  const contextTag = ctxParts.length ? ` · given ${ctxParts.join(" + ")}` : "";
  meta.textContent = `${run.steps} step${run.steps === 1 ? "" : "s"}${durationTag} · ${runAgo(run.updatedAt)}${queueTag}${depTag}${retryTag}${profileTag}${thinkingTag}${modeTag}${modelTag}${tokenTag}${mcpTag}${contextTag}`;
  if (ctxParts.length) {
    meta.title = `Given at start:\n${[...ctxMemory, ...ctxCode].join("\n")}`;
  }
  head.appendChild(meta);
  head.addEventListener('click', () => toggleRun(run.id));
  card.appendChild(head);

  if (run.id === state.openRun && state.runDetail) card.appendChild(buildRunDetail(state.runDetail));
  else if (run.id === state.openRun) void loadRunDetail();

  if (run.status === "awaiting_approval" && run.pendingAction) card.appendChild(buildApprovalRow(run));
  return card;
}

async function toggleRun(id) {
  state.openRun = state.openRun === id ? null : id;
  state.runDetail = null;
  if (state.openRun) await loadRunDetail();
  else renderRuns();
}

async function loadRunDetail() {
  const id = state.openRun;
  if (!id) return;
  const result = await api(`/api/runs/${encodeURIComponent(id)}`);
  if (!result.ok) {
    toast(result.data.error || "Could not load the run.");
    state.openRun = null;
    renderRuns();
    return;
  }
  state.runDetail = result.data;
  renderRuns();
}

function buildApprovalRow(run) {
  const row = document.createElement("div");
  row.className = "run-approval";
  const label = document.createElement("span");
  label.className = "run-approval-label";
  const pending = run.pendingAction || {};  label.textContent = `Waiting for approval — ${pending.summary || pending.tag || "next action"}`;
  row.appendChild(label);
  const accept = document.createElement("button");
  accept.type = "button";
  accept.className = "btn btn-accent btn-small";
  accept.textContent = "Approve & continue";
  accept.addEventListener('click', () => answerApproval(run.id, true));
  const reject = document.createElement("button");
  reject.type = "button";
  reject.className = "btn btn-quiet btn-small";
  reject.textContent = "Reject & stop";
  reject.addEventListener('click', () => answerApproval(run.id, false));
  row.appendChild(accept);
  row.appendChild(reject);
  return row;
}

function buildRunDetail(detail) {
  const box = document.createElement("div");
  box.className = "run-detail";

  const controls = document.createElement("div");
  controls.className = "run-controls";
  if (detail.status === "queued") {
    // A queued run's place is real server state, so moving it is an API call
    // that rewrites the admission order; the pane only offers "up" where a
    // place above it exists.
    const moveUp = document.createElement("button");
    moveUp.type = "button";
    moveUp.className = "btn btn-quiet btn-small";
    moveUp.textContent = "Move up";
    moveUp.title = "Start before the run ahead of this one when a slot frees";
    moveUp.disabled = !detail.queuePosition || detail.queuePosition <= 1;
    moveUp.addEventListener('click', () => moveQueuedRun(detail.id, "up"));
    controls.appendChild(moveUp);
    const moveDown = document.createElement("button");
    moveDown.type = "button";
    moveDown.className = "btn btn-quiet btn-small";
    moveDown.textContent = "Move down";
    moveDown.title = "Let the run behind this one start first";
    moveDown.addEventListener('click', () => moveQueuedRun(detail.id, "down"));
    controls.appendChild(moveDown);
    const waiting = document.createElement("span");
    waiting.className = "run-queue-note";
    waiting.textContent = detail.queuePosition
      ? `Waiting in the queue (position ${detail.queuePosition}) — it starts when a slot frees and every dependency has succeeded.`
      : "Waiting for a free run slot — it starts on its own, no need to do anything.";
    controls.appendChild(waiting);
  }
  if (detail.status === "running") {
    const pause = document.createElement("button");
    pause.type = "button";
    pause.className = "btn btn-quiet btn-small";
    pause.textContent = "Pause";
    pause.title = "Park the run at the next step boundary; the step already running finishes first";
    pause.addEventListener('click', () => pauseAgentRun(detail.id));
    controls.appendChild(pause);
  }
  if (detail.status === "paused") {
    const resume = document.createElement("button");
    resume.type = "button";
    resume.className = "btn btn-accent btn-small";
    resume.textContent = "Resume";
    resume.title = "Continue from the recorded step log";
    resume.addEventListener('click', () => resumeAgentRun(detail.id));
    controls.appendChild(resume);
  }
  if (detail.status === "running" || detail.status === "awaiting_approval" || detail.status === "paused" || detail.status === "queued") {
    const stop = document.createElement("button");
    stop.type = "button";
    stop.className = "btn btn-quiet btn-small";
    stop.textContent = "Cancel run";
    stop.addEventListener('click', () => cancelAgentRun(detail.id));
    controls.appendChild(stop);
  }
  if (["failed", "interrupted", "cancelled", "succeeded"].includes(detail.status)) {
    // Two different things, named as such: resume continues this step log,
    // retry starts a clean run of the same goal and settings.
    const again = document.createElement("button");
    again.type = "button";
    again.className = "btn btn-quiet btn-small";
    again.textContent = "Resume where it stopped";
    again.title = "Continue from this run's recorded step log";
    again.addEventListener('click', () => resumeAgentRun(detail.id));
    controls.appendChild(again);
    const retry = document.createElement("button");
    retry.type = "button";
    retry.className = "btn btn-accent btn-small";
    retry.textContent = "Retry from scratch";
    retry.title = detail.retryOf
      ? `Start another clean run — this one was itself a retry of ${detail.retryOf}`
      : "Start a new run with the same goal and settings; its step log starts empty";
    retry.addEventListener('click', () => retryAgentRun(detail.id));
    controls.appendChild(retry);
    if ((detail.stepList || []).some((step) => step.hasCheckpoint)) {
      const undo = document.createElement("button");
      undo.type = "button";
      undo.className = "btn btn-quiet btn-small run-restore";
      undo.textContent = "Restore all files";
      undo.title = "Put every file this run changed back to the content it had before the run first wrote it";
      undo.addEventListener('click', () => restoreRun(detail.id));
      controls.appendChild(undo);
    }
    // The whole-tree snapshot is the only thing that can undo a command step,
    // so it is offered even when the run logged no per-file checkpoints.
    const snapshot = document.createElement("button");
    snapshot.type = "button";
    snapshot.className = "btn btn-quiet btn-small run-restore";
    snapshot.textContent = "Restore snapshot";
    snapshot.title = "Put every tracked file back to the whole-tree snapshot taken before this run started; untracked files are left alone";
    snapshot.addEventListener('click', () => restoreSnapshot(detail.id));
    controls.appendChild(snapshot);
    if (detail.worktree) {
      const apply = document.createElement("button");
      apply.type = "button";
      apply.className = "btn btn-accent btn-small";
      apply.textContent = "Apply to workspace";
      apply.title = `Commit this run's checkout (${detail.worktree}), fast-forward the workspace onto its branch, and remove the checkout`;
      apply.addEventListener('click', () => applyRun(detail.id));
      controls.appendChild(apply);
      const discard = document.createElement("button");
      discard.type = "button";
      discard.className = "btn btn-quiet btn-small";
      discard.textContent = "Discard checkout";
      discard.title = `Throw this run's checkout away without applying it: remove ${detail.worktree} and delete its branch, uncommitted work included`;
      discard.addEventListener('click', () => discardRun(detail.id));
      controls.appendChild(discard);
    }
  }
  const refresh = document.createElement("button");
  refresh.type = "button";
  refresh.className = "btn btn-quiet btn-small";
  refresh.textContent = "Refresh";
  refresh.addEventListener('click', () => loadRunDetail());
  controls.appendChild(refresh);
  box.appendChild(controls);

  const given = [...(detail.context?.memory || []), ...(detail.context?.code || [])];
  if (given.length) {
    const line = document.createElement("p");
    line.className = "run-context";
    line.textContent = `Given at start: ${given.join(", ")}`;
    box.appendChild(line);
  }

  if (detail.error) {
    const err = document.createElement("p");
    err.className = "run-error";
    err.textContent = detail.error;
    box.appendChild(err);
  }

  const steps = detail.stepList || [];
  if (detail.status === "awaiting_approval" && detail.pendingDiff) {
    const preview = document.createElement("div");
    preview.className = "run-diff-wrap";
    const head = document.createElement("span");
    head.className = "run-diff-label";
    head.textContent = "Proposed change — preview before approving:";
    preview.appendChild(head);
    preview.appendChild(diffBlock(detail.pendingDiff));
    box.appendChild(preview);
  }

  if (!steps.length && !detail.error) {
    const none = document.createElement("p");
    none.className = "run-empty";
    none.textContent = "No steps logged yet.";
    box.appendChild(none);
    return box;
  }
  const list = document.createElement("div");
  list.className = "run-steps";
  steps.forEach((step) => {
    const row = document.createElement("div");    const live = step.status === "running";
    row.className = `run-step${step.action.endsWith("-error") || step.action === "unparsed" ? " run-step-bad" : ""}${live ? " run-step-live" : ""}`;
    if (live) row.setAttribute("aria-live", "polite");
    const seq = document.createElement("span");
    seq.className = "run-seq";
    seq.textContent = step.seq;
    row.appendChild(seq);
    const body = document.createElement("div");
    body.className = "run-step-body";
    const actionLine = document.createElement("div");
    actionLine.className = "run-step-action";
    actionLine.innerHTML = `<span class="run-step-tag">${escapeHtml(step.action)}</span>${live ? '<span class="run-step-pulse" aria-hidden="true"></span> ' : " "}`;
    const actionText = document.createElement("span");
    actionText.textContent = step.summary || "";
    actionLine.appendChild(actionText);
    body.appendChild(actionLine);
    if (step.output) {
      const output = document.createElement("pre");
      output.className = "run-step-output";
      output.textContent = step.output;
      body.appendChild(output);
    }
    if (step.hasCheckpoint) {
      const restore = document.createElement("button");
      restore.type = "button";
      restore.className = "btn btn-quiet btn-small run-restore";
      restore.textContent = "Restore file to before this step";
      restore.addEventListener('click', () => restoreRunStep(detail.id, step.seq));
      body.appendChild(restore);
    }
    row.appendChild(body);
    list.appendChild(row);
  });
  box.appendChild(list);
  return box;
}

async function restoreRun(runId) {
  if (!confirm("Restore every file this run changed to its content before the run first wrote it?\n\nThis overwrites the files' current contents; edits made after the run are lost.")) return;
  const result = await api(`/api/runs/${encodeURIComponent(runId)}/restore`, {
    method: "POST",
    body: JSON.stringify({}),
    confirmApproval: true,
  });
  if (!result.ok) {
    toast(result.data.error || "Could not restore the run's files.");
    return;
  }
  let data = result.data;
  const changed = (data.skipped || []).filter((entry) => entry.changed);
  if (changed.length) {
    const names = changed.map((entry) => entry.path).join("\n");
    if (!confirm(`${changed.length} file${changed.length === 1 ? " was" : "s were"} edited after the run:\n\n${names}\n\nRestore ${changed.length === 1 ? "it" : "them"} anyway? The later edits will be lost.`)) {
      toast(`Left ${changed.length} changed file${changed.length === 1 ? "" : "s"} alone.`);
      await loadRunDetail();
      return;
    }
    const forced = await api(`/api/runs/${encodeURIComponent(runId)}/restore`, {
      method: "POST",
      body: JSON.stringify({ force: true }),
      confirmApproval: true,
    });
    if (!forced.ok) {
      toast(forced.data.error || "Could not force the restore.");
      return;
    }
    data = forced.data;
  }
  const skipped = (data.skipped || []).length;
  toast(`Restored ${data.count} file${data.count === 1 ? "" : "s"}${skipped ? `; ${skipped} skipped` : ""}.`);
  await loadRunDetail();
}

async function restoreRunStep(runId, seq) {
  if (!confirm(`Restore the file to its contents before step ${seq}? Only that one file is reverted; any later edits to it are lost.`)) return;
  const result = await api(`/api/runs/${encodeURIComponent(runId)}/steps/${seq}/restore`, { method: "POST" });
  if (!result.ok) {
    toast(result.data.error || "Could not restore the file.");
    return;
  }
  toast(result.data.path ? `Restored ${result.data.path} to its pre-write content.` : "File restored.");
  await loadRunDetail();
}

async function restoreSnapshot(runId) {
  if (!confirm("Put every tracked file back to the snapshot this run took before it started?\n\nAnything changed since then — your own edits included — is discarded for those files. Files that were never committed are left alone.")) return;
  const result = await api(`/api/runs/${encodeURIComponent(runId)}/checkpoint/restore`, {
    method: "POST",
    body: JSON.stringify({}),
    confirmApproval: true,
  });
  if (!result.ok) {
    toast(result.data.error || "Could not restore the checkpoint.");
    return;
  }
  const data = result.data || {};
  const skipped = (data.skipped || []).length;
  toast(`Restored ${data.count} file${data.count === 1 ? "" : "s"} from the run's snapshot${skipped ? `, ${skipped} skipped` : ""}.`);
  await loadRunDetail();
}

async function discardRun(runId) {
  const warning = "Throw this run's checkout away without applying it?\n\n"
    + "The worktree and its run branch are deleted, including any uncommitted work in it."
    + " The workspace itself is not changed. This cannot be undone.";
  if (!confirm(warning)) return;
  const result = await api(`/api/runs/${encodeURIComponent(runId)}/discard`, {
    method: "POST",
    body: JSON.stringify({ approve: true }),
    confirmApproval: true,
  });
  if (!result.ok) {
    toast(result.data.error || "Could not discard the run's checkout.");
    return;
  }
  const data = result.data || {};
  toast(`Discarded ${data.branch}${data.removed ? " and removed the checkout" : ""}.`);
  await loadRunDetail();
}

async function applyRun(runId) {
  const warning = "Commit this run's own checkout, fast-forward the workspace onto its branch, and remove the checkout?"
    + " Uncommitted changes or newer commits in the workspace block the merge; nothing is forced.";
  if (!confirm(warning)) return;
  const result = await api(`/api/runs/${encodeURIComponent(runId)}/apply`, {
    method: "POST",
    body: JSON.stringify({ approve: true }),
    confirmApproval: true,
  });
  if (!result.ok) {
    toast(result.data.error || "Could not apply the run's checkout.");
    return;
  }
  const data = result.data || {};
  const count = (data.applied || []).length;
  toast(`Applied ${count} file${count === 1 ? "" : "s"} from ${data.branch}${data.removed ? " and removed the checkout" : ""}.`);
  await loadRunDetail();
}

function diffBlock(text) {
  const pre = document.createElement("pre");
  pre.className = "run-diff";
  String(text).split("\n").forEach((line) => {
    const span = document.createElement("span");
    const isMeta = line.startsWith("@@") || line.startsWith("---") || line.startsWith("+++");
    span.className = isMeta ? "diff-meta" : line.startsWith("+") ? "diff-add" : line.startsWith("-") ? "diff-del" : "diff-ctx";
    span.textContent = `${line}\n`;
    pre.appendChild(span);
  });
  return pre;
}

async function submitRun(event) {
  event.preventDefault();
  const goal = $("runGoal").value.trim();
  if (!goal) return;
  const crewRoster = document.getElementById("runCrew");
  const stageBudget = document.getElementById("runStageMaxSteps");
  const stagePolicy = document.getElementById("runStagePolicy");
  const crewChips = document.getElementById("crewTemplates");
  const crewOnly = $("runMode").value !== "crew";
  for (const el of [crewRoster, stageBudget, stagePolicy, crewChips]) { if (el) el.classList.toggle("hidden", crewOnly); }
  const payload = {
    goal,
    skill: $("runSkill") ? $("runSkill").value : "",
    profile: $("runProfile").value,
    mode: $("runMode").value,
    allowWrites: $("runAllowWrites").checked,
    allowCommands: $("runAllowCommands").checked,
    allowMcp: $("runAllowMcp").checked,
    autoApprove: $("runAutoApprove").checked,
  };
  // A run-level token ceiling; blank keeps the configured default, and 0 is an
  // explicit "no limit" for this run.
  if ($("runTokenBudget").value !== "") payload.tokenBudget = Math.max(0, Number($("runTokenBudget").value) || 0);
  // A run-level Thinking choice; blank keeps the agent level from Settings.
  if ($("runThinking").value) payload.thinking = $("runThinking").value;
  const priority = Number($("runPriority").value);
  if (priority) payload.priority = priority;
  // Dependencies are ids the server validates; blank means "start as soon as a
  // slot frees" rather than a dependency on nothing.
  const dependsOn = ($("runDependsOn").value || "").split(",").map((id) => id.trim()).filter(Boolean);
  if (dependsOn.length) payload.dependsOn = dependsOn;
  if ($("runMode").value === "crew") {
    const roles = ($("runCrew").value || "").split(",").map((r) => r.trim()).filter(Boolean);
    if (roles.length) payload.crew = roles;
    const budget = Number($("runStageMaxSteps").value) || 0;
    if (budget) payload.stageMaxSteps = budget;
    if ($("runStagePolicy").value) payload.stagePolicy = $("runStagePolicy").value;
  }
  const result = await api("/api/runs", {
    method: "POST",
    body: JSON.stringify(payload),
  });
  if (!result.ok) {
    toast(result.data.error || "Could not start the run.");
    return;
  }
  $("runGoal").value = "";
  if ($("runSkill")) $("runSkill").value = "";
  const queued = result.data.run && result.data.run.status === "queued";
  toast(queued
    ? `Run queued${result.data.run.queuePosition ? ` (position ${result.data.run.queuePosition})` : ""} — it starts when a slot frees.`
    : "Agent run started.");
  state.openRun = result.data.run && result.data.run.id;
  state.runDetail = null;
  await loadRuns();
  if (state.openRun) await loadRunDetail();
}

async function loadCrewTemplates() {
  const host = document.getElementById("crewTemplates");
  if (!host) return;
  const result = await api("/api/crew-templates");
  const templates = result.ok && Array.isArray(result.data.templates) ? result.data.templates : [];
  host.textContent = "";
  for (const template of templates) {
    const chip = document.createElement("button");
    chip.type = "button";
    chip.className = "btn btn-quiet btn-small run-crew-chip";
    chip.textContent = `${template.name} · ${(template.crew || []).join(" → ")}`;
    chip.title = "Fill the crew roster with this template";
    chip.addEventListener("click", () => {
      $("runCrew").value = (template.crew || []).join(", ");
    });
    host.appendChild(chip);
  }
  const save = document.createElement("button");
  save.type = "button";
  save.className = "btn btn-quiet btn-small run-crew-chip";
  save.textContent = "Save current roles";
  save.title = "Save the roster in the field above as a reusable template";
  save.addEventListener("click", saveCrewTemplate);
  host.appendChild(save);
}

async function saveCrewTemplate() {
  const roles = ($("runCrew").value || "").split(",").map((r) => r.trim()).filter(Boolean);
  if (!roles.length) {
    toast("Type crew roles above first, then save them as a template.");
    return;
  }
  const name = (window.prompt("Name for this crew template:") || "").trim();
  if (!name) return;
  const result = await api("/api/crew-templates", {
    method: "POST",
    body: JSON.stringify({ name, crew: roles }),
  });
  if (!result.ok) {
    toast(result.data.error || "Could not save the template.");
    return;
  }
  toast("Crew template saved.");
  await loadCrewTemplates();
}

async function moveQueuedRun(runId, move) {
  const result = await api(`/api/runs/${encodeURIComponent(runId)}/queue`, {
    method: "POST",
    body: JSON.stringify({ move }),
  });
  if (!result.ok) {
    toast(result.data.error || "Could not move that run in the queue.");
    return;
  }
  await refreshRunsPanel(runId);
}

async function resumeAgentRun(runId) {
  const result = await api(`/api/runs/${encodeURIComponent(runId)}/resume`, {
    method: "POST",
    body: JSON.stringify({}),
  });
  if (!result.ok) {
    toast(result.data.error || "Could not resume the run.");
  } else {
    toast("Run resumed — finished stages stay finished.");
  }
  await loadRuns();
  if (runId === state.openRun) await loadRunDetail();
}

async function retryAgentRun(runId) {
  const result = await api(`/api/runs/${encodeURIComponent(runId)}/retry`, {
    method: "POST",
    body: JSON.stringify({}),
  });
  if (!result.ok) {
    toast(result.data.error || "Could not retry the run.");
    return;
  }
  const created = result.data.run || {};
  toast(created.status === "queued"
    ? `Retry queued${created.queuePosition ? ` (position ${created.queuePosition})` : ""} — the new run has an empty step log.`
    : "Retry started — the new run has an empty step log.");
  state.openRun = created.id || null;
  state.runDetail = null;
  await loadRuns();
  if (state.openRun) await loadRunDetail();
}

async function answerApproval(runId, approve) {
  const result = await api(`/api/runs/${encodeURIComponent(runId)}/approve`, {
    method: "POST",
    body: JSON.stringify({ approve }),
  });
  if (!result.ok) {
    toast(result.data.error || "Could not answer the approval.");
  }
  if (approve && result.ok) toast("Approved — the agent continues.");
  await loadRuns();
  if (runId === state.openRun) await loadRunDetail();
}

async function emergencyStopAll() {
  if (!confirm("Stop every live agent run and close every terminal session right now?")) return;
  const result = await api("/api/emergency-stop", {
    method: "POST",
    body: JSON.stringify({}),
  });
  if (!result.ok) {
    toast(result.data.error || "Could not run the emergency stop.");
    return;
  }
  // The count the server reports is what actually stopped — an empty response
  // means nothing was live, and that is worth saying too.
  const runs = (result.data.runs || []).length;
  const terminals = (result.data.terminals || []).length;
  toast(runs || terminals
    ? `Stopped ${runs} run${runs === 1 ? "" : "s"} and closed ${terminals} terminal${terminals === 1 ? "" : "s"}.`
    : "Nothing was live — every run and terminal is already stopped.");
  state.openRun = null;
  state.runDetail = null;
  // Every session was closed server-side; drop every client attachment so the
  // panel's New terminal action starts a fresh shell instead of talking to a
  // dead id.
  termState.sessions.forEach((session) => {
    session.closing = true;
    session.inputQueue = "";
    if (session.inputTimer) clearTimeout(session.inputTimer);
    session.inputTimer = null;
    if (session.source) session.source.close();
  });
  termState.sessions.clear();
  termState.id = null;
  termState.cwd = "";
  if (typeof renderActiveTerminal === "function") renderActiveTerminal();
  await loadRuns();
}

async function pauseAgentRun(runId) {
  const result = await api(`/api/runs/${encodeURIComponent(runId)}/pause`, {
    method: "POST",
    body: JSON.stringify({}),
  });
  if (!result.ok) {
    toast(result.data.error || "Could not pause the run.");
  } else if (result.data.status === "paused") {
    toast("Run paused — resume continues from the step log.");
  } else if (result.data.pauseRequested) {
    toast("Pause requested — the run stops after the step it is executing.");
  } else {
    // The run finished or was cancelled while the request was in flight; say
    // what the record actually holds instead of promising a pause.
    toast(`The run is ${String(result.data.status || "no longer running").replace("_", " ")}.`);
  }
  await loadRuns();
  if (runId === state.openRun) await loadRunDetail();
}

async function cancelAgentRun(runId) {
  const result = await api(`/api/runs/${encodeURIComponent(runId)}/cancel`, {
    method: "POST",
    body: JSON.stringify({}),
  });
  if (!result.ok) {
    toast(result.data.error || "Could not cancel the run.");
  } else {
    toast("Run cancelled.");
  }
  await loadRuns();
  if (runId === state.openRun) await loadRunDetail();
}


/* ------------------------------------------------------------------ */
/* security and compliance                                              */
/* ------------------------------------------------------------------ */

function securityTime(value) {
  const seconds = Number(value);
  if (!Number.isFinite(seconds) || seconds <= 0) return "—";
  return new Date(seconds * 1000).toLocaleString();
}

function securityNote(text) {
  const note = $("securityNote");
  if (note) note.textContent = text || "";
}

function securityLine(target, text, className) {
  const box = $(target);
  if (!box) return;
  const line = document.createElement("p");
  line.className = className || "muted";
  line.textContent = text;
  box.replaceChildren(line);
}

function securityTable(target, headers, rows, empty) {
  const box = $(target);
  if (!box) return;
  box.replaceChildren();
  if (!rows.length) {
    const line = document.createElement("p");
    line.className = "muted";
    line.textContent = empty || "Nothing recorded yet.";
    box.appendChild(line);
    return;
  }
  const table = document.createElement("table");
  table.className = "data-table";
  const head = document.createElement("thead");
  const headRow = document.createElement("tr");
  headers.forEach((label) => {
    const cell = document.createElement("th");
    cell.textContent = label;
    headRow.appendChild(cell);
  });
  head.appendChild(headRow);
  table.appendChild(head);
  const body = document.createElement("tbody");
  rows.forEach((row) => {
    const tr = document.createElement("tr");
    row.forEach((value) => {
      const cell = document.createElement("td");
      if (value instanceof Node) cell.appendChild(value);
      else cell.textContent = String(value ?? "—");
      tr.appendChild(cell);
    });
    body.appendChild(tr);
  });
  table.appendChild(body);
  box.appendChild(table);
}

function securityButton(label, action, title) {
  const button = document.createElement("button");
  button.type = "button";
  button.className = "btn btn-quiet btn-small";
  button.textContent = label;
  if (title) button.title = title;
  button.addEventListener("click", action);
  return button;
}

function securityStats(target, items) {
  const box = $(target);
  if (!box) return;
  box.replaceChildren();
  items.forEach(([label, value, note]) => {
    box.appendChild(collabCard(label, value, note));
  });
}

/** Findings are rendered with their classification spelled out. There is no
 * numeric score and no "secure" badge: an unassessed install says so. */
function renderSecurityReport() {
  const report = state.securityReport || {};
  const scan = report.scan || {};
  const identity = report.identity || {};
  const authorization = report.authorization || {};
  const agents = report.agents || {};
  const plugins = report.plugins || {};
  const backups = report.backups || {};
  const counts = scan.counts || {};
  securityStats("securityStats", [
    ["Posture", report.posture || "unassessed", report.posture === "unassessed" ? "Run a scan to collect evidence" : "classification of checks that ran"],
    ["Confirmed findings", counts.confirmed ?? 0, "facts in the scanned source"],
    ["Potential findings", counts.potential ?? 0, "known risky shapes"],
    ["Active sessions", identity.sessionsActive ?? 0, "unexpired bearer sessions"],
    ["Failed auth 24h", identity.failedAuthLast24h ?? 0, "recorded auth failures"],
    ["Security events 24h", report.securityEventsLast24h ?? 0, "all recorded categories"],
    ["Permission denials", authorization.permissionDenials ?? 0, "refusals in the audit log"],
    ["Verified backups", backups.verified ?? 0, "hash checked and restore tested"],
  ]);
  const posture = $("securityPosture");
  if (posture) {
    const labels = {
      unassessed: "No workspace scan has run. Nothing here is evidence of safety yet.",
      "action-needed": "At least one confirmed or high-severity finding needs attention before this can be called a baseline.",
      review: "A scan ran but some checks were unavailable, so the result is partial and needs review.",
      "baseline-only": "The checks that ran found no confirmed or high-severity issue. This is a baseline of those checks, not a certification.",
    };
    posture.textContent = `${labels[report.posture] || "Unrecognised posture."} ${report.scoreNote || ""}`;
  }
  securityStats("securityFindingCounts", [
    ["Confirmed", counts.confirmed ?? 0, "verified fact"],
    ["Potential", counts.potential ?? 0, "risky shape"],
    ["Warning", counts.warning ?? 0, "heuristic"],
    ["Info", counts.info ?? 0, "context"],
    ["Unverified", counts.unverified ?? 0, "check did not run"],
  ]);
  const findings = Array.isArray(report.findings) ? report.findings : [];
  securityTable(
    "securityFindings",
    ["Classification", "Severity", "Category", "Finding", "Detail"],
    findings.map((finding) => [
      finding.classification,
      finding.severity,
      finding.category,
      finding.title,
      finding.detail,
    ]),
    "No scan results yet. Run a scan; the findings list is never filled with examples.",
  );
  const unavailable = Array.isArray(scan.unavailable) ? scan.unavailable : [];
  securityLine("securityUnavailable", unavailable.length
    ? "Unavailable checks: " + unavailable.join(" · ")
    : (scan.status === "never" ? "No scan has run." : "Every configured check ran in the latest scan."));

  // Policy controls reflect the policy the server just reported.
  const suspended = $("securityAgentSuspended");
  if (suspended) suspended.checked = Boolean(agents.suspended);
  const caps = agents.capabilities || {};
  [["securityCapReads", "reads"], ["securityCapWrites", "writes"], ["securityCapTerminal", "terminal"], ["securityCapTools", "tools"]].forEach(([id, key]) => {
    const input = $(id);
    if (input) input.checked = caps[key] !== false;
  });

  const inventory = Array.isArray(plugins.inventory) ? plugins.inventory : [];
  const disabled = new Set(Array.isArray(plugins.disabled) ? plugins.disabled : []);
  securityTable(
    "securityPlugins",
    ["Plugin", "Version", "State", "Declared permissions", "Policy"],
    inventory.map((plugin) => {
      const blocked = disabled.has(plugin.id);
      const toggle = securityButton(blocked ? "Enable" : "Disable", async () => {
        const result = await collabApi("/api/security/plugins/" + encodeURIComponent(plugin.id) + "/policy", {
          method: "POST",
          body: JSON.stringify({ disabled: !blocked }),
        });
        securityNote(result.ok ? `${plugin.id}: ${result.data.disabled ? "disabled" : "enabled"} by policy.` : result.data.error);
        await loadSecurity();
      });
      return [
        plugin.id,
        plugin.version || "—",
        !plugin.valid ? "invalid manifest" : (blocked ? "disabled by policy" : "runnable"),
        Array.isArray(plugin.permissions) ? plugin.permissions.join(", ") : "—",
        toggle,
      ];
    }),
    "No plugins are installed in the extensions folder.",
  );
}

function renderSecuritySessions(rows) {
  securityTable(
    "securitySessions",
    ["Session", "Current", "Created", "Last used", "Expires", "State"],
    rows.map((row) => [
      row.id,
      row.current ? "yes" : "no",
      securityTime(row.createdAt),
      securityTime(row.lastUsed),
      securityTime(row.expiresAt),
      row.active ? "active" : "expired",
    ]),
    "No collaboration session was returned.",
  );
}

function renderSecurityAccess(entries) {
  securityTable(
    "securityAccessHistory",
    ["When", "Member", "Event", "Detail"],
    entries.map((row) => [securityTime(row.createdAt), row.handle, row.event, row.detail]),
    "No access history recorded yet.",
  );
}

function renderSecurityIncidents(rows) {
  securityTable(
    "securityIncidents",
    ["Opened", "Severity", "Status", "Title", "Action"],
    rows.map((row) => {
      const action = $("securityIncidentAction");
      const run = securityButton("Apply", async () => {
        const chosen = action ? action.value : "close";
        const label = action && action.selectedOptions && action.selectedOptions[0]
          ? action.selectedOptions[0].textContent
          : chosen;
        if (!window.confirm(`Run “${label}” for incident “${row.title}”? This is recorded and may terminate sessions or agent runs.`)) return;
        const result = await collabApi("/api/security/incidents/" + encodeURIComponent(row.id) + "/action", {
          method: "POST",
          body: JSON.stringify({ action: chosen, confirm: true }),
        });
        securityNote(result.ok ? result.data.detail : result.data.error);
        await loadSecurity();
      });
      return [securityTime(row.createdAt), row.severity, row.status, row.title, run];
    }),
    "No incidents recorded for this organization.",
  );
}

function renderSecurityCompliance(readiness) {
  const controls = Array.isArray(readiness.controls) ? readiness.controls : [];
  securityTable(
    "securityCompliance",
    ["Framework", "Control", "Status", "Evidence"],
    controls.map((row) => [row.framework, row.control, row.status, row.evidence ? row.evidence.note : ""]),
    "No readiness rows are available.",
  );
}

function renderSecurityBackups(rows) {
  securityTable(
    "securityBackups",
    ["Created", "Integrity", "Size", "Restored tables", "Verified", "Actions"],
    rows.map((row) => {
      const verify = securityButton("Verify hash", async () => {
        const result = await collabApi("/api/security/backup/" + encodeURIComponent(row.id) + "/verify", { method: "POST", body: "{}" });
        securityNote(result.ok ? "Backup hash and integrity verified." : result.data.error);
        await loadSecurity();
      });
      const restore = securityButton("Restore test", async () => {
        const result = await collabApi("/api/security/backup/" + encodeURIComponent(row.id) + "/restore-test", { method: "POST", body: "{}" });
        securityNote(result.ok ? `Restore tested in isolation: ${result.data.restoreTest && result.data.restoreTest.tables} table(s) readable.` : result.data.error);
        await loadSecurity();
      });
      const actions = document.createElement("div");
      actions.className = "row-actions";
      actions.appendChild(verify);
      actions.appendChild(restore);
      return [securityTime(row.createdAt), row.integrity, `${Math.round((row.sizeBytes || 0) / 1024)} KiB`, row.restoredTables || 0, securityTime(row.verifiedAt), actions];
    }),
    "No backups recorded. A backup file alone is not a tested recovery.",
  );
}

function renderSecurityPrivacy(privacy) {
  const inventory = Array.isArray(privacy.inventory) ? privacy.inventory : [];
  securityTable(
    "securityPrivacy",
    ["Data", "Table", "Classification", "Rows"],
    inventory.map((row) => [row.label, row.table, row.classification, row.rows]),
    "No data inventory was returned.",
  );
  const note = $("securityPrivacyNote");
  if (note) {
    const outbound = privacy.outbound || {};
    note.textContent = [
      outbound.masking || "",
      outbound.exclusions || "",
      outbound.externalTransmission || "",
      privacy.note || "",
    ].filter(Boolean).join(" ");
  }
}

function renderSecurityEvents(rows) {
  securityTable(
    "securityEvents",
    ["When", "Category", "Severity", "Action", "Outcome", "Detail"],
    rows.map((row) => [securityTime(row.createdAt), row.category, row.severity, row.action, row.outcome, row.detail]),
    "No security events recorded yet.",
  );
}

async function loadSecurity() {
  const report = await collabApi("/api/security/report");
  if (!report.ok) {
    securityNote(report.data.error || "The security report could not be read. Security routes require an owner or administrator session.");
    return;
  }
  state.securityReport = report.data.report;
  renderSecurityReport();
  const [incidents, backups, compliance, privacy, events, sessions, access] = await Promise.all([
    collabApi("/api/security/incidents"),
    collabApi("/api/security/backups"),
    collabApi("/api/security/compliance"),
    collabApi("/api/security/privacy"),
    collabApi("/api/security/events"),
    collabApi("/api/collab/sessions"),
    collabApi("/api/collab/access-history"),
  ]);
  if (incidents.ok) renderSecurityIncidents(incidents.data.incidents || []);
  if (backups.ok) renderSecurityBackups(backups.data.backups || []);
  if (compliance.ok) renderSecurityCompliance(compliance.data.readiness || {});
  if (privacy.ok) renderSecurityPrivacy(privacy.data);
  if (events.ok) renderSecurityEvents(events.data.events || []);
  if (sessions.ok) renderSecuritySessions(sessions.data.sessions || []);
  if (access.ok) renderSecurityAccess(access.data.entries || []);
  const failures = [incidents, backups, compliance, privacy, events, sessions, access].filter((result) => !result.ok);
  if (failures.length) {
    securityNote(`${failures.length} security panel(s) could not be read: ${failures.map((result) => result.data.error || "request failed").join(" · ")}`);
  }
}

async function runSecurityScan() {
  securityNote("Scanning the workspace…");
  const result = await collabApi("/api/security/scan", { method: "POST", body: "{}" });
  if (!result.ok) {
    securityNote(result.data.error || "The scan did not run.");
    return;
  }
  const scan = result.data.scan || {};
  const counts = scan.counts || {};
  securityNote(`Scan ${scan.status}: ${counts.confirmed || 0} confirmed, ${counts.potential || 0} potential, ${(scan.unavailable || []).length} unavailable check(s).`);
  await loadSecurity();
}

async function inspectUntrustedContent() {
  const input = $("securityInspectContent");
  const content = input ? input.value : "";
  if (!content.trim()) {
    securityNote("Paste the untrusted content to inspect.");
    return;
  }
  const result = await collabApi("/api/security/inspect", { method: "POST", body: JSON.stringify({ content }) });
  const box = $("securityInspectResult");
  if (!result.ok) {
    securityNote(result.data.error || "The content could not be inspected.");
    return;
  }
  if (!box) return;
  box.replaceChildren();
  const line = document.createElement("p");
  line.className = "muted";
  line.textContent = result.data.markers.length
    ? `Potential markers: ${result.data.markers.join(", ")}. ${result.data.note}`
    : `No heuristic marker found. ${result.data.note}`;
  box.appendChild(line);
}

async function saveSecurityPolicy() {
  const capabilities = {};
  [["securityCapReads", "reads"], ["securityCapWrites", "writes"], ["securityCapTerminal", "terminal"], ["securityCapTools", "tools"]].forEach(([id, key]) => {
    const input = $(id);
    capabilities[key] = input ? input.checked : true;
  });
  const suspended = $("securityAgentSuspended");
  const result = await collabApi("/api/security/policy", {
    method: "POST",
    body: JSON.stringify({ agentSuspended: suspended ? suspended.checked : false, agentCapabilities: capabilities }),
  });
  const note = $("securityPolicyNote");
  if (note) note.textContent = result.ok ? "Policy saved. The agent loop reads it before every tool step." : (result.data.error || "The policy was not saved.");
  if (result.ok) await loadSecurity();
}

async function createSecurityIncident() {
  const title = $("securityIncidentTitleInput");
  const severity = $("securityIncidentSeverity");
  if (!title || !title.value.trim()) {
    securityNote("Give the incident a title.");
    return;
  }
  const result = await collabApi("/api/security/incidents", {
    method: "POST",
    body: JSON.stringify({ title: title.value.trim(), severity: severity ? severity.value : "medium" }),
  });
  if (result.ok) {
    title.value = "";
    securityNote("Incident opened.");
    await loadSecurity();
  } else {
    securityNote(result.data.error || "The incident could not be opened.");
  }
}

async function createSecurityBackup() {
  securityNote("Creating and hashing a SQLite backup…");
  const result = await collabApi("/api/security/backup", { method: "POST", body: "{}" });
  if (!result.ok) {
    securityNote(result.data.error || "The backup failed.");
    return;
  }
  securityNote(`Backup created (${result.data.backup.integrity}). Verify and restore-test it before treating it as recovery.`);
  await loadSecurity();
}

function renderSecurityGate(gate) {
  const checks = Array.isArray(gate.checks) ? gate.checks : [];
  securityTable(
    "securityGateResult",
    ["Check", "Status", "Detail"],
    checks.map((check) => [check.name, check.status, check.detail]),
    "No gate result.",
  );
  securityNote(
    gate.status === "pass"
      ? `Gate passed for ${gate.stage}. This is a measured gate, not a release approval by itself.`
      : `Gate blocked for ${gate.stage}: ${(gate.blockers || []).join(" ")}`,
  );
}

async function runSecurityGate() {
  const select = $("securityGateStage");
  const stage = select ? select.value : "development";
  const result = await collabApi("/api/security/gate", { method: "POST", body: JSON.stringify({ stage }) });
  if (!result.ok) {
    securityNote(result.data.error || "The gate could not be evaluated.");
    return;
  }
  renderSecurityGate(result.data.gate || {});
}

function setupSecurityControls() {
  const bind = (id, action) => {
    const element = $(id);
    if (element) element.addEventListener("click", action);
  };
  bind("securityRefresh", () => void loadSecurity());
  bind("securityScan", () => void runSecurityScan());
  bind("securityInspect", () => void inspectUntrustedContent());
  bind("securityPolicySave", () => void saveSecurityPolicy());
  bind("securityIncidentCreate", () => void createSecurityIncident());
  bind("securityBackup", () => void createSecurityBackup());
  bind("securityGateRun", () => void runSecurityGate());
  bind("securityRevokeOthers", async () => {
    if (!window.confirm("Revoke every other collaboration session for this member?")) return;
    const result = await collabApi("/api/collab/sessions/revoke", { method: "POST", body: JSON.stringify({ all: true }) });
    securityNote(result.ok ? "Other sessions revoked; this session stays active." : (result.data.error || "Sessions could not be revoked."));
    await loadSecurity();
  });
}



/* ------------------------------------------------------------------ */
/* Phase 22: localization, shortcut registry, palette and onboarding   */
/* ------------------------------------------------------------------ */

/* Localization is deliberately a small, dependency-free layer. English is the
   complete fallback; a new locale adds a table and every new component reads a
   key instead of copying a sentence into its event handler. `t()` interpolates
   named values and falls back to English, then to the key itself, so a missing
   translation is visible rather than blank. */
const TRANSLATIONS = {
  en: {
    "palette.title": "Command palette",
    "palette.placeholder": "Search commands and actions…",
    "palette.help": "Type to filter. Use ↑ and ↓ to choose, Enter to run, Escape to close.",
    "palette.empty": "No command matches. Try “terminal”, “settings”, “model” or “theme”.",
    "palette.shortcuts": "Keyboard shortcuts",
    "palette.setup": "Setup guide",
    "command.newThread": "New thread",
    "command.focusComposer": "Focus the chat composer",
    "command.searchThreads": "Search conversations",
    "command.openProject": "Open a project folder",
    "command.toggleLeft": "Toggle left panel",
    "command.toggleAssistant": "Toggle assistant panel",
    "command.toggleTerminal": "Toggle terminal panel",
    "command.goChat": "Go to Chat",
    "command.goEditor": "Go to Editor",
    "command.goLocal": "Go to Local AI",
    "command.goPerformance": "Go to Performance",
    "command.goRuns": "Go to Agent runs",
    "command.goSkills": "Go to Skills",
    "command.settingsConnection": "Open provider settings",
    "command.settingsAppearance": "Open appearance settings",
    "command.searchSettings": "Search settings",
    "command.toggleTheme": "Switch light or dark theme",
    "command.chooseModel": "Choose the chat model",
    "command.saveFile": "Save the active file",
    "command.stopChat": "Stop the current response",
    "command.shortcuts": "Show keyboard shortcuts",
    "command.onboarding": "Open the setup guide",
    "command.sectionThreads": "Threads",
    "command.sectionProject": "Project",
    "command.sectionLayout": "Layout",
    "command.sectionNavigate": "Navigate",
    "command.sectionSettings": "Settings",
    "command.sectionTools": "Tools",
    "onboarding.checking": "checking…",
    "onboarding.open": "Open",
    "onboarding.notOpen": "not open",
    "onboarding.configured": "configured",
    "onboarding.notConfigured": "not configured",
    "onboarding.installed": "installed",
    "onboarding.notInstalled": "not installed",
    "onboarding.notTested": "not tested",
    "onboarding.testing": "testing…",
    "onboarding.connected": "connected",
    "onboarding.failed": "failed",
    "onboarding.modelSet": "selected",
    "onboarding.modelMissing": "using auto",
  },
};

let APP_LOCALE = (() => {
  try {
    const stored = localStorage.getItem("freeai-locale");
    if (stored && TRANSLATIONS[stored]) return stored;
  } catch { /* private mode */ }
  return "en";
})();

function currentLocale() {
  return TRANSLATIONS[APP_LOCALE] ? APP_LOCALE : "en";
}

function setLocale(locale) {
  APP_LOCALE = TRANSLATIONS[locale] ? locale : "en";
  try { localStorage.setItem("freeai-locale", APP_LOCALE); } catch { /* private mode */ }
  document.documentElement.lang = APP_LOCALE;
}

function t(key, values = {}) {
  const table = TRANSLATIONS[currentLocale()] || {};
  const fallback = TRANSLATIONS.en || {};
  const template = table[key] ?? fallback[key] ?? key;
  return String(template).replace(/\{([a-zA-Z0-9_]+)\}/g, (match, name) =>
    Object.prototype.hasOwnProperty.call(values, name) ? String(values[name]) : match
  );
}

function formatLocaleNumber(value, options = {}) {
  const number = Number(value);
  if (!Number.isFinite(number)) return "—";
  try { return new Intl.NumberFormat(currentLocale(), options).format(number); }
  catch { return String(number); }
}

function formatLocaleDate(value, options = { dateStyle: "medium" }) {
  const date = value instanceof Date ? value : new Date(value);
  if (Number.isNaN(date.getTime())) return "—";
  try { return new Intl.DateTimeFormat(currentLocale(), options).format(date); }
  catch { return date.toISOString(); }
}

/* One registry owns global shortcuts. The platform's primary modifier is shown
   as Ctrl or ⌘, and registration refuses a duplicate combination instead of
   silently letting one action shadow another. */
const PREFERS_MAC = /Mac|iPhone|iPad|iPod/.test(
  (typeof navigator !== "undefined" && (navigator.platform || navigator.userAgent)) || ""
);

function primaryModifier() {
  return PREFERS_MAC ? "⌘" : "Ctrl";
}

function shortcutSignature(shortcut) {
  return [
    shortcut.mod ? "mod" : "",
    shortcut.shift ? "shift" : "",
    shortcut.alt ? "alt" : "",
    String(shortcut.key).toLowerCase(),
  ].filter(Boolean).join("+");
}

function shortcutLabel(shortcut) {
  const parts = [];
  if (shortcut.mod) parts.push(primaryModifier());
  if (shortcut.shift) parts.push("Shift");
  if (shortcut.alt) parts.push("Alt");
  parts.push(shortcut.key === " " ? "Space" : shortcut.key);
  return parts.join("+");
}

function shortcutConflict(shortcuts) {
  const seen = new Map();
  for (const shortcut of shortcuts) {
    const signature = shortcutSignature(shortcut);
    if (seen.has(signature)) return { signature, first: seen.get(signature), second: shortcut.id };
    seen.set(signature, shortcut.id);
  }
  return null;
}

const SHORTCUTS = [
  { id: "palette", key: "k", mod: true, allowInInput: true, label: "Command palette", run: () => openCommandPalette() },
  { id: "shortcuts", key: "/", mod: true, allowInInput: true, label: "Keyboard shortcuts", run: () => openShortcutHelp() },
  { id: "new-thread", key: "n", mod: true, shift: true, allowInInput: true, label: "New thread", run: () => newConversation() },
  { id: "save-file", key: "s", mod: true, allowInInput: true, label: "Save active file", run: () => { if (state.view === "editor") void saveActiveFile(); } },
  { id: "settings", key: ",", mod: true, allowInInput: true, label: "Open settings", run: () => openSettingsSection("connection") },
  { id: "terminal", key: "`", mod: true, label: "Toggle terminal", run: () => togglePanel("bottom") },
  { id: "left-panel", key: "b", mod: true, shift: true, label: "Toggle left panel", run: () => togglePanel("left") },
  { id: "assistant-panel", key: "a", mod: true, shift: true, label: "Toggle assistant panel", run: () => togglePanel("right") },
  { id: "chat", key: "1", mod: true, label: "Go to Chat", run: () => setView("chat") },
  { id: "editor", key: "2", mod: true, label: "Go to Editor", run: () => setView("editor") },
  { id: "model", key: "m", mod: true, shift: true, label: "Choose model", run: () => chooseChatModel() },
];

const SHORTCUT_CONFLICT = shortcutConflict(SHORTCUTS);
if (SHORTCUT_CONFLICT) console.warn("Shortcut conflict", SHORTCUT_CONFLICT);

const COMMANDS = [
  { id: "thread.new", titleKey: "command.newThread", section: "command.sectionThreads", keywords: "new chat thread conversation", run: () => newConversation() },
  { id: "chat.focus", titleKey: "command.focusComposer", section: "command.sectionThreads", keywords: "chat prompt input", run: () => { setView("chat"); $("prompt").focus(); } },
  { id: "thread.search", titleKey: "command.searchThreads", section: "command.sectionThreads", keywords: "find conversation thread filter", run: () => focusConversationSearch() },
  { id: "project.open", titleKey: "command.openProject", section: "command.sectionProject", keywords: "folder workspace browse", run: () => openFolderDialog() },
  { id: "view.local", titleKey: "command.goLocal", section: "command.sectionNavigate", keywords: "models runtime ollama local", run: () => setView("local") },
  { id: "view.performance", titleKey: "command.goPerformance", section: "command.sectionNavigate", keywords: "cpu memory benchmark metrics", run: () => setView("performance") },
  { id: "view.runs", titleKey: "command.goRuns", section: "command.sectionNavigate", keywords: "agent execution history", run: () => setView("runs") },
  { id: "view.skills", titleKey: "command.goSkills", section: "command.sectionNavigate", keywords: "skill plugin", run: () => setView("skills") },
  { id: "panel.left", titleKey: "command.toggleLeft", section: "command.sectionLayout", keywords: "sidebar files", run: () => togglePanel("left") },
  { id: "panel.assistant", titleKey: "command.toggleAssistant", section: "command.sectionLayout", keywords: "right dock chat", run: () => togglePanel("right") },
  { id: "panel.terminal", titleKey: "command.toggleTerminal", section: "command.sectionLayout", keywords: "shell console bottom", run: () => togglePanel("bottom") },
  { id: "view.chat", titleKey: "command.goChat", section: "command.sectionNavigate", keywords: "conversation assistant", run: () => setView("chat") },
  { id: "view.editor", titleKey: "command.goEditor", section: "command.sectionNavigate", keywords: "code file workspace", run: () => setView("editor") },
  { id: "settings.connection", titleKey: "command.settingsConnection", section: "command.sectionSettings", keywords: "provider endpoint api key router model", run: () => openSettingsSection("connection") },
  { id: "settings.appearance", titleKey: "command.settingsAppearance", section: "command.sectionSettings", keywords: "theme accent colour color", run: () => openSettingsSection("appearance") },
  { id: "settings.search", titleKey: "command.searchSettings", section: "command.sectionSettings", keywords: "preferences find", run: () => focusSettingsSearch() },
  { id: "theme.toggle", titleKey: "command.toggleTheme", section: "command.sectionSettings", keywords: "dark light appearance", run: () => applyTheme(document.documentElement.dataset.theme === "light" ? "dark" : "light") },
  { id: "model.choose", titleKey: "command.chooseModel", section: "command.sectionTools", keywords: "provider routing model", run: () => chooseChatModel() },
  { id: "file.save", titleKey: "command.saveFile", section: "command.sectionTools", keywords: "write persist", when: () => state.view === "editor", run: () => saveActiveFile() },
  { id: "chat.stop", titleKey: "command.stopChat", section: "command.sectionTools", keywords: "cancel abort stream", when: () => Boolean(state.busy), run: () => stopStream() },
  { id: "help.shortcuts", titleKey: "command.shortcuts", section: "command.sectionTools", keywords: "keys keyboard help", run: () => openShortcutHelp() },
  { id: "help.setup", titleKey: "command.onboarding", section: "command.sectionTools", keywords: "welcome first run onboarding setup", run: () => openOnboarding() },
];

let paletteMatches = [];
let paletteActive = 0;

function normalizeSearch(value) {
  return String(value || "").trim().toLowerCase();
}

function commandAvailable(command) {
  if (!command.when) return true;
  try { return Boolean(command.when()); } catch { return false; }
}

function commandSearchText(command) {
  return normalizeSearch([t(command.titleKey), t(command.section), command.keywords, command.id].join(" "));
}

function matchingCommands(query) {
  const needle = normalizeSearch(query);
  const recent = readRecentCommands();
  const available = COMMANDS.filter(commandAvailable);
  const matches = needle
    ? available.filter((command) => commandSearchText(command).includes(needle))
    : available.slice().sort((a, b) => {
        const ai = recent.indexOf(a.id);
        const bi = recent.indexOf(b.id);
        if (ai >= 0 && bi >= 0) return ai - bi;
        if (ai >= 0) return -1;
        if (bi >= 0) return 1;
        return 0;
      });
  return matches;
}

function readRecentCommands() {
  try {
    const parsed = JSON.parse(localStorage.getItem("freeai-recent-commands") || "[]");
    return Array.isArray(parsed) ? parsed.filter((id) => typeof id === "string") : [];
  } catch { return []; }
}

function rememberCommand(id) {
  const next = [id, ...readRecentCommands().filter((value) => value !== id)].slice(0, 6);
  try { localStorage.setItem("freeai-recent-commands", JSON.stringify(next)); } catch { /* private mode */ }
}

function setPaletteActive(index) {
  if (!paletteMatches.length) return;
  paletteActive = ((index % paletteMatches.length) + paletteMatches.length) % paletteMatches.length;
  const list = $("commandPaletteList");
  Array.from(list.children || []).forEach((child) => {
    if (!child.dataset || !child.dataset.command) return;
    const selected = child.dataset.command === paletteMatches[paletteActive].id;
    child.setAttribute("aria-selected", String(selected));
    child.classList.toggle("active", selected);
    if (selected && child.scrollIntoView) child.scrollIntoView({ block: "nearest" });
  });
  $("commandPaletteInput").setAttribute("aria-activedescendant", paletteMatches[paletteActive].id);
}

function renderCommandPalette(query) {
  const list = $("commandPaletteList");
  if (!list) return;
  paletteMatches = matchingCommands(query);
  paletteActive = 0;
  list.replaceChildren();
  const recent = readRecentCommands();
  let lastSection = "";
  paletteMatches.forEach((command, index) => {
    const sectionKey = command.section;
    const section = `${t(sectionKey)}${!normalizeSearch(query) && recent.includes(command.id) ? " · recent" : ""}`;
    if (section !== lastSection) {
      const heading = document.createElement("p");
      heading.className = "command-group";
      heading.textContent = section;
      list.appendChild(heading);
      lastSection = section;
    }
    const button = document.createElement("button");
    button.type = "button";
    button.className = "command-item";
    button.id = command.id;
    button.dataset.command = command.id;
    button.setAttribute("role", "option");
    button.setAttribute("aria-selected", String(index === 0));
    const title = document.createElement("span");
    title.className = "command-title";
    title.textContent = t(command.titleKey);
    button.appendChild(title);
    const shortcut = SHORTCUTS.find((item) => item.id === command.id);
    if (shortcut) {
      const key = document.createElement("span");
      key.className = "command-key";
      key.textContent = shortcutLabel(shortcut);
      button.appendChild(key);
    }
    button.addEventListener("click", () => executeCommand(command.id));
    button.addEventListener("mouseenter", () => setPaletteActive(index));
    list.appendChild(button);
  });
  const empty = $("commandPaletteEmpty");
  if (empty) empty.classList.toggle("hidden", paletteMatches.length > 0);
  if (paletteMatches.length) setPaletteActive(0);
  else $("commandPaletteInput").removeAttribute("aria-activedescendant");
}

function modalIsOpen(id) {
  const modal = $(id);
  return Boolean(modal && !modal.classList.contains("hidden"));
}

function anyBlockingModalOpen() {
  return ["folderModal", "promptModal", "onboardingModal", "shortcutModal", "commandPaletteModal"]
    .some(modalIsOpen);
}

function openCommandPalette() {
  const modal = $("commandPaletteModal");
  if (!modal) return;
  if (anyBlockingModalOpen()) return;
  const input = $("commandPaletteInput");
  input.value = "";
  showModal(modal);
  renderCommandPalette("");
  setTimeout(() => input.focus(), 20);
}

function closeCommandPalette() {
  const modal = $("commandPaletteModal");
  if (modal) hideModal(modal);
}

function executeCommand(id) {
  const command = COMMANDS.find((item) => item.id === id);
  if (!command) return;
  closeCommandPalette();
  rememberCommand(id);
  try {
    const result = command.run();
    if (result && typeof result.catch === "function") result.catch((error) => toast(error && error.message ? error.message : "The command failed."));
  } catch (error) {
    toast(error && error.message ? error.message : "The command failed.");
  }
}

function focusConversationSearch() {
  setView("chat");
  setSidebarMode("threads");
  const field = $("threadFilter");
  field.focus();
  if (field.select) field.select();
}

function openSettingsSection(name) {
  setView("settings");
  setSettingsSection(name);
  const search = $("settingsSearch");
  if (search) {
    search.value = "";
    filterSettingsNav("");
  }
  const nav = document.querySelector(`button[data-settings-section="${name}"]`);
  if (nav && nav.focus) nav.focus();
}

function focusSettingsSearch() {
  setView("settings");
  const search = $("settingsSearch");
  if (search) {
    search.focus();
    if (search.select) search.select();
  }
}

function chooseChatModel() {
  setView("chat");
  toggleModelMenu(true);
}

function settingsSectionMatches(text, query) {
  const needle = normalizeSearch(query);
  return !needle || normalizeSearch(text).includes(needle);
}

function filterSettingsNav(query) {
  // The IDE shell renames some sections and appends links to Local AI, Agents
  // and Skills. Search every button in the nav, not only the original sections,
  // or the appended links would stay visible under an unrelated query.
  const buttons = Array.from(document.querySelectorAll("#settingsNav button"));
  let visible = 0;
  buttons.forEach((button) => {
    const key = button.dataset.settingsSection || "";
    const section = key ? document.getElementById(`settings-${key}`) : null;
    const haystack = `${button.textContent} ${section ? section.textContent : ""}`;
    const match = settingsSectionMatches(haystack, query);
    button.classList.toggle("hidden", !match);
    if (match) visible += 1;
  });
  const empty = $("settingsSearchEmpty");
  if (empty) empty.classList.toggle("hidden", visible > 0 || !normalizeSearch(query));
  return visible;
}

function shortcutRows() {
  return SHORTCUTS.map((shortcut) => ({ label: shortcut.label, keys: shortcutLabel(shortcut) }));
}

function openShortcutHelp() {
  const modal = $("shortcutModal");
  if (!modal) return;
  const body = $("shortcutRows");
  body.replaceChildren();
  shortcutRows().forEach((row) => {
    const tr = document.createElement("tr");
    const action = document.createElement("td");
    action.textContent = row.label;
    const keys = document.createElement("td");
    keys.textContent = row.keys;
    tr.append(action, keys);
    body.appendChild(tr);
  });
  showModal(modal);
}

function closeShortcutHelp() {
  const modal = $("shortcutModal");
  if (modal) hideModal(modal);
}

function onboardStatus(text, tone = "") {
  return { text, tone };
}

function onboardingCheck(config, localStatus, workspace) {
  const path = workspace && (workspace.path || workspace.absolute_path);
  const endpoint = config && typeof config.base_url === "string" ? config.base_url.trim() : "";
  const model = config && typeof config.model === "string" ? config.model.trim() : "";
  const runtime = localStatus && localStatus.runtime ? localStatus.runtime : {};
  return {
    project: path ? onboardStatus(path.split(/[\\/]/).filter(Boolean).pop() || path) : onboardStatus(t("onboarding.notOpen"), "muted"),
    provider: endpoint ? onboardStatus(t("onboarding.configured")) : onboardStatus(t("onboarding.notConfigured"), "muted"),
    local: runtime.installed ? onboardStatus(t("onboarding.installed")) : onboardStatus(t("onboarding.notInstalled"), "muted"),
    model: model && model !== "auto" ? onboardStatus(model) : onboardStatus(t("onboarding.modelMissing"), "muted"),
  };
}

async function refreshOnboarding() {
  const project = $("onboardProjectStatus");
  const provider = $("onboardProviderStatus");
  const model = $("onboardModelStatus");
  if (project) project.textContent = t("onboarding.checking");
  if (provider) provider.textContent = t("onboarding.checking");
  if (model) model.textContent = t("onboarding.checking");
  const [config, local] = await Promise.all([
    api("/api/config"),
    api("/api/local/status"),
  ]);
  const status = onboardingCheck(
    config.ok ? config.data : null,
    local.ok ? local.data : null,
    state.workspace
  );
  if (project) project.textContent = status.project.text;
  if (provider) {
    provider.textContent = status.provider.text;
    provider.title = status.local.text ? `Local runtime: ${status.local.text}` : "";
  }
  if (model) model.textContent = status.model.text;
}

function openOnboarding() {
  const modal = $("onboardingModal");
  if (!modal) return;
  showModal(modal);
  setTimeout(() => {
    const firstAction = $("onboardOpenProject");
    if (firstAction) firstAction.focus();
  }, 20);
  void refreshOnboarding();
}

function finishOnboarding() {
  try { localStorage.setItem("freeai-onboarding-done", "1"); } catch { /* private mode */ }
  const modal = $("onboardingModal");
  if (modal) hideModal(modal);
}

function maybeShowOnboarding() {
  // A framed VS Code webview is a secondary surface; do not cover its editor
  // with a setup dialog the user did not open here.
  if (window.parent && window.parent !== window) return;
  try {
    if (localStorage.getItem("freeai-onboarding-done") === "1") return;
  } catch { return; }
  setTimeout(() => openOnboarding(), 800);
}

function onboardingMessage(text, ok) {
  const box = $("onboardMessage");
  if (!box) return;
  box.textContent = text;
  box.classList.remove("hidden");
  box.classList.toggle("notice-bad", !ok);
  box.classList.toggle("notice-ok", Boolean(ok));
}

async function testOnboardingConnection() {
  const status = $("onboardVerifyStatus");
  if (status) status.textContent = t("onboarding.testing");
  const result = await api("/api/test", { method: "POST", body: "{}" });
  const ok = result.ok && result.data && result.data.ok;
  if (status) status.textContent = ok ? t("onboarding.connected") : t("onboarding.failed");
  onboardingMessage(
    ok ? (result.data.message || "The configured endpoint answered.") : (result.data.error || "The connection test failed."),
    Boolean(ok)
  );
}

function setupUxShell() {
  setLocale(APP_LOCALE);
  const paletteBtn = $("paletteBtn");
  if (paletteBtn) paletteBtn.addEventListener("click", openCommandPalette);
  const input = $("commandPaletteInput");
  if (input) {
    input.addEventListener("input", () => renderCommandPalette(input.value));
    input.addEventListener("keydown", (event) => {
      if (event.key === "ArrowDown") {
        event.preventDefault();
        setPaletteActive(paletteActive + 1);
      } else if (event.key === "ArrowUp") {
        event.preventDefault();
        setPaletteActive(paletteActive - 1);
      } else if (event.key === "Enter") {
        event.preventDefault();
        if (paletteMatches[paletteActive]) executeCommand(paletteMatches[paletteActive].id);
      } else if (event.key === "Escape") {
        event.preventDefault();
        closeCommandPalette();
      }
    });
  }
  const bind = (id, handler) => {
    const element = $(id);
    if (element) element.addEventListener("click", handler);
  };
  bind("commandPaletteClose", closeCommandPalette);
  bind("commandPaletteShortcuts", () => { closeCommandPalette(); openShortcutHelp(); });
  bind("commandPaletteSetup", () => { closeCommandPalette(); openOnboarding(); });
  bind("shortcutClose", closeShortcutHelp);
  bind("shortcutDone", closeShortcutHelp);
  bind("onboardingClose", () => hideModal($("onboardingModal")));
  bind("onboardingSkip", finishOnboarding);
  bind("onboardingDone", finishOnboarding);
  bind("onboardOpenProject", () => { hideModal($("onboardingModal")); openFolderDialog(); });
  bind("onboardProvider", () => { hideModal($("onboardingModal")); openSettingsSection("connection"); });
  bind("onboardLocal", () => { hideModal($("onboardingModal")); setView("local"); });
  bind("onboardModel", () => { hideModal($("onboardingModal")); chooseChatModel(); });
  bind("onboardTest", () => void testOnboardingConnection());
  bind("onboardStart", () => { finishOnboarding(); setView("chat"); $("prompt").focus(); });

  const settingsSearch = $("settingsSearch");
  if (settingsSearch) settingsSearch.addEventListener("input", () => filterSettingsNav(settingsSearch.value));

  const skip = $("skipToWorkspace");
  if (skip) skip.addEventListener("click", () => setTimeout(() => $("chatView").focus(), 0));

  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape") {
      const ours = [
        ["commandPaletteModal", closeCommandPalette],
        ["shortcutModal", closeShortcutHelp],
        ["onboardingModal", () => hideModal($("onboardingModal"))],
      ];
      for (const [id, close] of ours) {
        const modal = $(id);
        if (modal && !modal.classList.contains("hidden")) {
          event.preventDefault();
          close();
          return;
        }
      }
    }
    if (anyBlockingModalOpen()) return;
    const target = event.target;
    const tag = target && target.tagName ? String(target.tagName).toLowerCase() : "";
    const editing = target && (target.isContentEditable || tag === "input" || tag === "textarea" || tag === "select");
    for (const shortcut of SHORTCUTS) {
      if (editing && !shortcut.allowInInput) continue;
      const primary = Boolean(event.ctrlKey || event.metaKey);
      if (shortcut.mod !== primary) continue;
      if (Boolean(shortcut.shift) !== Boolean(event.shiftKey)) continue;
      if (Boolean(shortcut.alt) !== Boolean(event.altKey)) continue;
      if (String(event.key).toLowerCase() !== String(shortcut.key).toLowerCase()) continue;
      if (shortcut.id === "save-file" && state.view !== "editor") continue;
      event.preventDefault();
      try {
        const result = shortcut.run();
        if (result && typeof result.catch === "function") result.catch(() => {});
      } catch { /* a shortcut must never break typing */ }
      return;
    }
  });
}


/* ------------------------------------------------------------------ */
/* integrations: one real inventory + optional outbound connectors      */
/* ------------------------------------------------------------------ */

let INTEGRATION_ROWS = [];
let INTEGRATION_CATALOG = [];
let INTEGRATION_EDIT = "";

function setIntegrationValue(id, value) {
  const field = $(id);
  if (field) field.value = value == null ? "" : String(value);
}

function integrationVisibility() {
  const kind = $("integrationKind") ? $("integrationKind").value : "rest";
  document.querySelectorAll("[data-integration-for]").forEach((element) => {
    const kinds = String(element.dataset.integrationFor || "").split(/\s+/);
    element.classList.toggle("hidden", !kinds.includes(kind));
  });
}

function integrationNotice(message, kind = "success") {
  const notice = $("integrationNotice");
  if (!notice) return;
  notice.textContent = message || "";
  notice.className = `notice ${kind}`;
  notice.classList.toggle("hidden", !message);
}

function integrationFormNotice(message, kind = "success") {
  const notice = $("integrationFormNotice");
  if (!notice) return;
  notice.textContent = message || "";
  notice.className = `notice ${kind}`;
  notice.classList.toggle("hidden", !message);
}

function integrationTime(value) {
  if (!value) return "never";
  const date = new Date(Number(value) * 1000);
  return Number.isNaN(date.getTime()) ? "unknown" : date.toLocaleString();
}

function integrationStatusLabel(status) {
  return String(status || "unknown").replace(/_/g, " ");
}

function jarvisConnectionLabel(status) {
  const labels = {
    connected: "Connected",
    disconnected: "Disconnected",
    connecting: "Connecting",
    auth_failed: "Authentication failed",
    host_api_unavailable: "Host API unavailable",
  };
  return labels[String(status || "")] || "Disconnected";
}

function jarvisConnectionTone(status) {
  if (status === "connected") return "ok";
  if (status === "connecting") return "warn";
  if (status === "auth_failed" || status === "host_api_unavailable") return "bad";
  return "";
}

function formatJarvisTime(ms) {
  if (!ms) return "never";
  const date = new Date(Number(ms));
  return Number.isNaN(date.getTime()) ? "unknown" : date.toLocaleString();
}

function integrationConfigLine(row) {
  const config = row.config || {};
  if (row.kind === "ai_provider") return [config.base_url, config.model ? `model ${config.model}` : ""].filter(Boolean).join(" · ");
  if (row.kind === "local_model") return [config.base_url, config.selected_model ? `model ${config.selected_model}` : "auto"].filter(Boolean).join(" · ");
  if (row.kind === "mcp") return [config.transport, `${Number(config.tools) || 0} tool(s)`].filter(Boolean).join(" · ");
  if (row.kind === "extension") return [config.version, config.runtime || "declarative"].filter(Boolean).join(" · ");
  if (row.kind === "git_local") return config.path || "";
  if (row.kind === "sqlite") return config.path || "";
  if (row.kind === "webhook") return config.url || "";
  return config.base_url || config.url || config.project || "";
}

function integrationCard(row) {
  const item = document.createElement("div");
  item.className = "integration-row";
  item.setAttribute("role", "listitem");
  item.dataset.integration = row.id;
  const main = document.createElement("div");
  main.className = "integration-main";
  const title = document.createElement("strong");
  title.textContent = row.name || row.id;
  const badge = document.createElement("span");
  badge.className = `integration-badge ${row.status || "configured"}`;
  badge.textContent = integrationStatusLabel(row.status);
  title.appendChild(badge);
  main.appendChild(title);
  const meta = document.createElement("small");
  meta.textContent = [row.kind_label || row.kind, row.category, row.source === "custom" ? "custom connector" : "existing system"].filter(Boolean).join(" · ");
  main.appendChild(meta);
  const line = integrationConfigLine(row);
  if (line) {
    const detail = document.createElement("small");
    detail.textContent = line;
    main.appendChild(detail);
  }
  if (row.status_detail) {
    const status = document.createElement("small");
    status.textContent = row.status_detail;
    main.appendChild(status);
  }
  const health = row.health || {};
  if (health.last_checked) {
    const checked = document.createElement("small");
    checked.textContent = `Last check ${integrationTime(health.last_checked)} · ${health.latency_ms == null ? "—" : `${health.latency_ms} ms`}${health.error ? ` · ${health.error}` : ""}`;
    main.appendChild(checked);
  }
  const capabilities = Array.isArray(row.capabilities) ? row.capabilities : [];
  if (capabilities.length) {
    const caps = document.createElement("div");
    caps.className = "integration-caps";
    capabilities.slice(0, 8).forEach((capability) => {
      const chip = document.createElement("span");
      chip.className = "integration-cap";
      chip.textContent = capability;
      caps.appendChild(chip);
    });
    if (capabilities.length > 8) {
      const more = document.createElement("span");
      more.className = "integration-cap";
      more.textContent = `+${capabilities.length - 8}`;
      caps.appendChild(more);
    }
    main.appendChild(caps);
  }
  item.appendChild(main);

  const actions = document.createElement("div");
  actions.className = "integration-actions";
  const add = (label, className, handler, title) => {
    actions.appendChild(providerButton(label, className, handler, title));
  };
  if (row.editable && row.enabled) {
    add("Test", "btn btn-quiet btn-small", () => void testIntegration(row.id), "Run a real connection test");
  }
  if (row.kind === "webhook" && row.editable) {
    add("Send test", "btn btn-quiet btn-small", () => void webhookTest(row.id), "Deliver a signed test event");
  }
  if (row.kind === "sqlite" && row.editable) {
    add("Schema", "btn btn-quiet btn-small", () => void sqliteSchema(row.id), "Inspect the read-only schema");
  }
  if (row.editable) {
    add(row.enabled ? "Disable" : "Enable", "btn btn-quiet btn-small", () => void toggleIntegration(row), "Enable or disable this connector");
    add("Edit", "btn btn-quiet btn-small", () => editIntegration(row));
    add("Remove", "btn btn-quiet btn-small danger", () => void removeIntegration(row));
  }
  if (row.kind === "mcp") add("Open MCP", "btn btn-quiet btn-small", () => openSettingsSection("mcp"));
  if (row.kind === "extension") add("Open extensions", "btn btn-quiet btn-small", () => openSettingsSection("extensions"));
  if (row.kind === "ai_provider" || row.kind === "local_model") {
    add("Provider settings", "btn btn-quiet btn-small", () => openSettingsSection("connection"));
  }
  add("Activity", "btn btn-quiet btn-small", () => void loadIntegrationLogs(row.id));
  item.appendChild(actions);
  return item;
}

function renderIntegrationCatalog() {
  const host = $("integrationCatalog");
  if (!host) return;
  host.replaceChildren();
  if (!INTEGRATION_CATALOG.length) {
    const empty = document.createElement("p");
    empty.className = "empty-note";
    empty.textContent = "The server returned no connector catalog.";
    host.appendChild(empty);
    return;
  }
  INTEGRATION_CATALOG.forEach((entry) => {
    const item = document.createElement("div");
    item.className = "integration-row";
    item.setAttribute("role", "listitem");
    const main = document.createElement("div");
    main.className = "integration-main";
    const title = document.createElement("strong");
    title.textContent = entry.name || entry.kind;
    const badge = document.createElement("span");
    badge.className = `integration-badge ${entry.supported ? "configured" : "unsupported"}`;
    badge.textContent = entry.supported ? "available" : "unsupported";
    title.appendChild(badge);
    main.appendChild(title);
    const meta = document.createElement("small");
    meta.textContent = [entry.kind, entry.category].filter(Boolean).join(" · ");
    main.appendChild(meta);
    const detail = document.createElement("small");
    detail.textContent = entry.supported ? entry.description || "" : entry.reason || "No implementation in this build.";
    main.appendChild(detail);
    item.appendChild(main);
    if (entry.supported) {
      const actions = document.createElement("div");
      actions.className = "integration-actions";
      actions.appendChild(providerButton("Configure", "btn btn-quiet btn-small", () => startCatalogIntegration(entry)));
      item.appendChild(actions);
    }
    host.appendChild(item);
  });
}

function startCatalogIntegration(entry) {
  resetIntegrationForm();
  setIntegrationValue("integrationKind", entry.kind);
  setIntegrationValue("integrationName", entry.name || "");
  integrationVisibility();
  $("integrationName").focus();
  integrationFormNotice("Fill in the endpoint and credential, then add the connector.");
}

function renderIntegrations() {
  const host = $("integrationInventoryList");
  if (!host) return;
  const query = normalizeSearch($("integrationSearch") ? $("integrationSearch").value : "");
  const category = $("integrationCategory") ? $("integrationCategory").value : "";
  const rows = INTEGRATION_ROWS.filter((row) => {
    if (category && row.category !== category) return false;
    if (!query) return true;
    const haystack = [row.name, row.id, row.kind, row.kind_label, row.category, row.status, row.status_detail, ...(row.capabilities || [])].join(" ");
    return normalizeSearch(haystack).includes(query);
  });
  host.replaceChildren();
  if (!rows.length) {
    const empty = document.createElement("p");
    empty.className = "empty-note";
    empty.textContent = INTEGRATION_ROWS.length ? "No integration matches that search." : "No integrations are available from this server yet.";
    host.appendChild(empty);
  } else {
    rows.forEach((row) => host.appendChild(integrationCard(row)));
  }
}

function renderIntegrationSummary(summary) {
  const host = $("integrationSummary");
  if (!host) return;
  host.replaceChildren();
  const entries = [
    ["Total", summary.total],
    ["Connected", summary.connected],
    ["Configured", summary.configured],
    ["Needs auth", summary.auth_required],
    ["Failed", summary.failed],
  ];
  entries.forEach(([label, value]) => {
    const card = document.createElement("div");
    card.className = "stat-card";
    const name = document.createElement("span");
    name.textContent = label;
    const count = document.createElement("strong");
    count.textContent = String(value == null ? 0 : value);
    card.append(name, count);
    host.appendChild(card);
  });
}

async function loadIntegrations() {
  const result = await api("/api/integrations");
  if (!result.ok) {
    integrationNotice(result.data.error || "The integration inventory could not be read.", "error");
    return;
  }
  INTEGRATION_ROWS = Array.isArray(result.data.integrations) ? result.data.integrations : [];
  INTEGRATION_CATALOG = Array.isArray(result.data.catalog) ? result.data.catalog : [];
  renderIntegrationSummary(result.data.summary || {});
  renderIntegrations();
  renderIntegrationCatalog();
}

async function testIntegration(id) {
  const result = await api(`/api/integrations/${encodeURIComponent(id)}/test`, {
    method: "POST",
    body: JSON.stringify({}),
    confirmApproval: true,
  });
  if (result.ok) {
    integrationNotice(result.data.detail || "The real connection test succeeded.");
  } else {
    integrationNotice(result.data.error || "The real connection test failed.", "error");
  }
  await loadIntegrations();
  await loadIntegrationLogs(id);
}

async function webhookTest(id) {
  const result = await api(`/api/integrations/${encodeURIComponent(id)}/webhook/test`, {
    method: "POST",
    body: JSON.stringify({}),
    confirmApproval: true,
  });
  integrationNotice(result.ok ? result.data.detail || "The signed webhook test was delivered." : result.data.error || "The webhook test failed.", result.ok ? "success" : "error");
  await loadIntegrations();
  await loadIntegrationLogs(id);
}

async function sqliteSchema(id) {
  let result = await api(`/api/integrations/${encodeURIComponent(id)}/sqlite/schema`);
  if (result.status === 409 && result.data.needs_approval) {
    if (!window.confirm(`${result.data.error}\n\nApprove this one time?`)) return;
    result = await api(`/api/integrations/${encodeURIComponent(id)}/sqlite/schema?approve=true`);
  }
  if (!result.ok) {
    integrationNotice(result.data.error || "The schema could not be read.", "error");
    return;
  }
  const tables = result.data.schema && Array.isArray(result.data.schema.tables) ? result.data.schema.tables : [];
  const names = tables.map((table) => `${table.name} (${(table.columns || []).length} columns)`).join(", ");
  integrationNotice(names ? `Read-only schema: ${names}` : "The database has no user tables or views.");
  await loadIntegrationLogs(id);
}

async function toggleIntegration(row) {
  const result = await api(`/api/integrations/${encodeURIComponent(row.id)}/enable`, {
    method: "POST",
    body: JSON.stringify({ enabled: !row.enabled }),
    confirmApproval: true,
  });
  if (!result.ok) integrationNotice(result.data.error || "The integration could not be changed.", "error");
  await loadIntegrations();
}

async function removeIntegration(row) {
  if (!window.confirm(`Remove ${row.name}? Its saved credential is deleted. Logs remain for audit.`)) return;
  const result = await api(`/api/integrations/${encodeURIComponent(row.id)}/remove`, {
    method: "POST",
    body: JSON.stringify({}),
    confirmApproval: true,
  });
  if (!result.ok) {
    integrationNotice(result.data.error || "The integration could not be removed.", "error");
    return;
  }
  if (INTEGRATION_EDIT === row.id) resetIntegrationForm();
  integrationNotice(`${row.name} was removed.`);
  await loadIntegrations();
}

function resetIntegrationForm() {
  INTEGRATION_EDIT = "";
  ["integrationName", "integrationBaseUrl", "integrationTestPath", "integrationOwner", "integrationRepo", "integrationProject", "integrationGitlabRepo", "integrationDbPath", "integrationHeader", "integrationToken", "integrationWebhookUrl", "integrationSecret"].forEach((id) => setIntegrationValue(id, ""));
  setIntegrationValue("integrationKind", "rest");
  setIntegrationValue("integrationAuth", "none");
  setIntegrationValue("integrationTimeout", "15");
  setIntegrationValue("integrationRetries", "0");
  setIntegrationValue("integrationEvents", "*");
  if ($("integrationSave")) $("integrationSave").textContent = "Add integration";
  if ($("integrationCancel")) $("integrationCancel").classList.add("hidden");
  if ($("integrationClearToken")) $("integrationClearToken").classList.add("hidden");
  if ($("integrationClearSecret")) $("integrationClearSecret").classList.add("hidden");
  integrationFormNotice("");
  integrationVisibility();
}

function editIntegration(row) {
  INTEGRATION_EDIT = row.id;
  const config = row.config || {};
  setIntegrationValue("integrationName", row.name);
  setIntegrationValue("integrationKind", row.kind);
  setIntegrationValue("integrationBaseUrl", config.base_url || "");
  setIntegrationValue("integrationTestPath", config.test_path || "");
  setIntegrationValue("integrationOwner", config.owner || config.workspace || "");
  setIntegrationValue("integrationRepo", config.repo || "");
  setIntegrationValue("integrationProject", config.project || "");
  setIntegrationValue("integrationGitlabRepo", config.repo || "");
  setIntegrationValue("integrationDbPath", config.path || "");
  setIntegrationValue("integrationAuth", config.auth || "none");
  setIntegrationValue("integrationHeader", config.header_name || "");
  setIntegrationValue("integrationTimeout", config.timeout_seconds || "15");
  setIntegrationValue("integrationRetries", config.retries || "0");
  setIntegrationValue("integrationWebhookUrl", config.url || "");
  setIntegrationValue("integrationEvents", Array.isArray(row.events) && row.events.length ? row.events.join(",") : "*");
  setIntegrationValue("integrationToken", "");
  setIntegrationValue("integrationSecret", "");
  if ($("integrationSave")) $("integrationSave").textContent = "Save changes";
  if ($("integrationCancel")) $("integrationCancel").classList.remove("hidden");
  if ($("integrationClearToken")) $("integrationClearToken").classList.toggle("hidden", !(row.auth && row.auth.configured) || row.kind === "webhook");
  if ($("integrationClearSecret")) $("integrationClearSecret").classList.toggle("hidden", row.kind !== "webhook" || !(row.auth && row.auth.configured));
  integrationFormNotice("");
  integrationVisibility();
  $("integrationName").focus();
}

function integrationFormConfig(kind) {
  const config = {};
  const put = (key, id) => {
    const value = $(id) ? $(id).value.trim() : "";
    if (value) config[key] = value;
  };
  if (kind === "rest") {
    put("base_url", "integrationBaseUrl");
    put("test_path", "integrationTestPath");
    put("auth", "integrationAuth");
    put("header_name", "integrationHeader");
    put("timeout_seconds", "integrationTimeout");
    put("retries", "integrationRetries");
  } else if (kind === "github" || kind === "bitbucket") {
    put("base_url", "integrationBaseUrl");
    put("owner", "integrationOwner");
    put("repo", "integrationRepo");
    put("timeout_seconds", "integrationTimeout");
  } else if (kind === "gitlab") {
    put("base_url", "integrationBaseUrl");
    put("project", "integrationProject");
    put("timeout_seconds", "integrationTimeout");
  } else if (kind === "sqlite") {
    put("path", "integrationDbPath");
  } else if (kind === "webhook") {
    put("url", "integrationWebhookUrl");
    put("timeout_seconds", "integrationTimeout");
  }
  return config;
}

async function saveIntegration(extra = {}) {
  const name = $("integrationName").value.trim();
  const kind = $("integrationKind").value;
  if (!name) {
    integrationFormNotice("Name the integration first.", "error");
    $("integrationName").focus();
    return;
  }
  const payload = {
    name,
    kind,
    config: integrationFormConfig(kind),
    events: $("integrationEvents") ? $("integrationEvents").value.trim() || "*" : "*",
    ...extra,
  };
  if (INTEGRATION_EDIT) payload.id = INTEGRATION_EDIT;
  const token = $("integrationToken") ? $("integrationToken").value.trim() : "";
  if (token) payload.token = token;
  const secret = $("integrationSecret") ? $("integrationSecret").value.trim() : "";
  if (secret) payload.webhook_secret = secret;
  const result = await api("/api/integrations", {
    method: "POST",
    body: JSON.stringify(payload),
    confirmApproval: true,
  });
  if (!result.ok) {
    integrationFormNotice(result.data.error || "The integration could not be saved.", "error");
    return;
  }
  const saved = result.data.integration || {};
  const message = INTEGRATION_EDIT ? `${saved.name || name} was updated.` : `${saved.name || name} was added.`;
  resetIntegrationForm();
  integrationNotice(message);
  await loadIntegrations();
  await loadIntegrationLogs(saved.id || "");
}

async function forgetIntegrationCredential(kind) {
  if (!INTEGRATION_EDIT) return;
  const path = kind === "token" ? "token/forget" : "secret/forget";
  const result = await api(`/api/integrations/${encodeURIComponent(INTEGRATION_EDIT)}/${path}`, {
    method: "POST",
    body: JSON.stringify({}),
    confirmApproval: true,
  });
  if (!result.ok) {
    integrationFormNotice(result.data.error || "The credential could not be removed.", "error");
    return;
  }
  integrationFormNotice(kind === "token" ? "The saved token was removed." : "The signing secret was removed.");
  await loadIntegrations();
}

async function loadIntegrationLogs(id = "") {
  const query = id ? `?integration=${encodeURIComponent(id)}&limit=100` : "?limit=100";
  const result = await api(`/api/integrations/logs${query}`);
  const host = $("integrationLogs");
  if (!host) return;
  host.replaceChildren();
  const rows = result.ok && Array.isArray(result.data.entries) ? result.data.entries : [];
  if (!rows.length) {
    const empty = document.createElement("p");
    empty.className = "empty-note";
    empty.textContent = "No integration activity has been recorded yet.";
    host.appendChild(empty);
    return;
  }
  rows.forEach((row) => {
    const line = document.createElement("div");
    line.className = "integration-log";
    const state = row.ok ? "ok" : "failed";
    line.textContent = `${integrationTime(row.at)} · ${row.integration} · ${row.operation}${row.method ? ` ${row.method}` : ""} · ${state}${row.status_code ? ` HTTP ${row.status_code}` : ""} · ${row.latency_ms == null ? "—" : `${row.latency_ms} ms`}${row.error ? ` · ${row.error}` : ""}`;
    host.appendChild(line);
  });
}


(async function init() {
  loadTheme();
  setupThemeToggle();
  applyAccent((window.SaarthiWorkspace ? window.SaarthiWorkspace.get().accent : null)
    || localStorage.getItem("freeai-accent") || "classic");
  setupSettingsNav();
  renderAccentPicker();
  setSettingsSection(localStorage.getItem("freeai-settings-section") || "connection");
  void loadCapabilities();
  bindEvents();
  setupUxShell();
  setupLocalControls();
  $("runsForm").addEventListener("submit", submitRun);
  $("emergencyStopBtn").addEventListener("click", emergencyStopAll);
  setSidebarMode("threads");
  setView("chat");
  autoGrow($("prompt"));
  renderTabs();
  renderContextChip();
  renderSkillChip();
  renderBackendPresets();
  void loadExtensionPresets();
  state.lastContextTokens = null;
  setTimeout(updateContextMeter, 50);
  await Promise.all([loadSettings(), loadProjects(), loadConversations(), loadWorkspace()]);
  await Promise.all([loadSkills(), loadCrewTemplates()]);
  probeRouter();
  setupMirroring();
  // Reopen the thread the user was reading; a first visit (or a thread deleted
  // since) falls back to the newest, which is what this always did.
  const restore = threadToRestore(state.conversations);
  if (restore) {
    await openConversation(restore);
  } else if (state.conversations.length) {
    await openConversation(state.conversations[0].id);
  }
  if (state.workspace) setSidebarMode("files");
  applyTerminalPreferences();
  setupTerminal();
  setupSecurityControls();
  if (state.panelShow.bottom) showTerminalPanel();
  maybeShowOnboarding();
  // The unified shell waits for this before restoring the last activity and
  // file tabs; opening a thread during init must finish first so the restored
  // activity is the final placement, not a transient one.
  if (typeof window.dispatchEvent === "function") {
    window.dispatchEvent(new CustomEvent("saarthi:app-ready"));
  }
})();

/* ------------------------------------------------------------------ */
/* bottom panel: terminal                                               */
/* ------------------------------------------------------------------ */

/* A plain-text view of the PTY (nothing vendored): the shell echoes
   everything, so we capture keystrokes server-side and draw what comes back,
   with ANSI control sequences stripped. */
const termState = {
  open: false,
  id: null,
  cwd: "",
  busy: false,
  sessions: new Map(),
  discovered: false,
};

/* Terminal appearance: cursor, fonts and the full ANSI palette. Stored in
   localStorage like the editor preferences, applied as CSS custom properties
   on the document so the next paint and the next shell session both use it. */
const TERMINAL_PRESET_ORDER = [
  "sarthi-dark", "midnight", "solarized-dark", "dracula", "gruvbox-dark", "light",
];
const TERMINAL_PRESETS = {
  "sarthi-dark": {
    label: "Sarthi Dark", background: "#061111", foreground: "#d7e4e1", cursor: "#5eead4",
    colors: [
      "#0b1a19", "#ff6b6b", "#4ade80", "#fbbf24", "#60a5fa", "#c084fc", "#22d3ee", "#e2e8f0",
      "#64748b", "#ff8a8a", "#86efac", "#fde68a", "#93c5fd", "#d8b4fe", "#67e8f9", "#ffffff",
    ],
  },
  midnight: {
    label: "Midnight", background: "#0b1020", foreground: "#d9e2ff", cursor: "#7dd3fc",
    colors: [
      "#111827", "#f87171", "#34d399", "#fbbf24", "#60a5fa", "#a78bfa", "#2dd4bf", "#e5e7eb",
      "#4b5563", "#fca5a5", "#6ee7b7", "#fde68a", "#93c5fd", "#c4b5fd", "#5eead4", "#ffffff",
    ],
  },
  "solarized-dark": {
    label: "Solarized Dark", background: "#002b36", foreground: "#839496", cursor: "#93a1a1",
    colors: [
      "#073642", "#dc322f", "#859900", "#b58900", "#268bd2", "#d33682", "#2aa198", "#eee8d5",
      "#002b36", "#cb4b16", "#586e75", "#657b83", "#839496", "#6c71c4", "#93a1a1", "#fdf6e3",
    ],
  },
  dracula: {
    label: "Dracula", background: "#282a36", foreground: "#f8f8f2", cursor: "#ff79c6",
    colors: [
      "#21222c", "#ff5555", "#50fa7b", "#f1fa8c", "#bd93f9", "#ff79c6", "#8be9fd", "#f8f8f2",
      "#6272a4", "#ff6e6e", "#69ff94", "#ffffa5", "#d6acff", "#ff92df", "#a4ffff", "#ffffff",
    ],
  },
  "gruvbox-dark": {
    label: "Gruvbox Dark", background: "#282828", foreground: "#ebdbb2", cursor: "#fe8019",
    colors: [
      "#282828", "#cc241d", "#98971a", "#d79921", "#458588", "#b16286", "#689d6a", "#a89984",
      "#928374", "#fb4934", "#b8bb26", "#fabd2f", "#83a598", "#d3869b", "#8ec07c", "#ebdbb2",
    ],
  },
  light: {
    label: "Light", background: "#fffdf8", foreground: "#24312e", cursor: "#0f766e",
    colors: [
      "#f4efe6", "#c53030", "#2f855a", "#b7791f", "#2b6cb0", "#805ad5", "#0d9488", "#2d3748",
      "#718096", "#e53e3e", "#38a169", "#d69e2e", "#3182ce", "#9f7aea", "#14b8a6", "#1a202c",
    ],
  },
};
const TERMINAL_DEFAULT_FONT = "JetBrains Mono, Cascadia Mono, Consolas, monospace";
function terminalColorValue(value, fallback) {
  return typeof value === "string" && /^#[0-9a-fA-F]{6}$/.test(value) ? value.toLowerCase() : fallback;
}
function terminalClampNumber(value, min, max, fallback) {
  const number = Number(value);
  return Number.isFinite(number) ? Math.min(max, Math.max(min, number)) : fallback;
}
function normalizeTerminalPrefs(input) {
  const raw = input && typeof input === "object" ? input : {};
  const base = TERMINAL_PRESETS["sarthi-dark"];
  const theme = typeof raw.theme === "string" && (raw.theme === "custom" || TERMINAL_PRESETS[raw.theme]) ? raw.theme : "sarthi-dark";
  const preset = TERMINAL_PRESETS[theme] || base;
  const customColors = Array.isArray(raw.colors) ? raw.colors : [];
  const colors = preset.colors.map((fallback, index) => terminalColorValue(customColors[index], fallback));
  return {
    theme,
    fontFamily: typeof raw.fontFamily === "string" && raw.fontFamily.trim() ? raw.fontFamily.trim() : TERMINAL_DEFAULT_FONT,
    fontSize: terminalClampNumber(raw.fontSize, 8, 32, 12.5),
    lineHeight: terminalClampNumber(raw.lineHeight, 1, 2.2, 1.35),
    cursorStyle: ["block", "bar", "underline", "outline"].includes(raw.cursorStyle) ? raw.cursorStyle : "block",
    cursorBlink: raw.cursorBlink !== false,
    background: terminalColorValue(raw.background, preset.background),
    foreground: terminalColorValue(raw.foreground, preset.foreground),
    cursor: terminalColorValue(raw.cursor, preset.cursor),
    colors,
  };
}
function loadTerminalPreferences() {
  try {
    const raw = JSON.parse(localStorage.getItem("freeai-terminal-prefs") || "null");
    return normalizeTerminalPrefs(raw);
  } catch {
    return normalizeTerminalPrefs({ theme: "sarthi-dark" });
  }
}
const terminalAppearance = { prefs: loadTerminalPreferences() };
function applyTerminalPreferences() {
  const prefs = terminalAppearance.prefs;
  if (typeof document !== "undefined" && document.documentElement) {
    const root = document.documentElement.style;
    root.setProperty("--terminal-bg", prefs.background);
    root.setProperty("--terminal-fg", prefs.foreground);
    root.setProperty("--terminal-cursor", prefs.cursor);
    root.setProperty("--terminal-font-family", prefs.fontFamily);
    root.setProperty("--terminal-font-size", `${prefs.fontSize}px`);
    root.setProperty("--terminal-line-height", String(prefs.lineHeight));
    prefs.colors.forEach((color, index) => root.setProperty(`--term-color-${index}`, color));
  }
  const host = typeof document !== "undefined" ? document.getElementById("terminalHost") : null;
  if (host) {
    host.dataset.cursorStyle = prefs.cursorStyle;
    host.classList.toggle("cursor-blink", Boolean(prefs.cursorBlink));
  }
  if (termState.id && typeof renderActiveTerminal === "function") {
    const active = activeTerminalSession();
    if (active) renderActiveTerminal();
  }
  return prefs;
}
function saveTerminalPreferences(next) {
  terminalAppearance.prefs = normalizeTerminalPrefs({ ...terminalAppearance.prefs, ...(next || {}) });
  try {
    localStorage.setItem("freeai-terminal-prefs", JSON.stringify(terminalAppearance.prefs));
  } catch { /* private mode */ }
  return applyTerminalPreferences();
}
function resetTerminalPreferences() {
  terminalAppearance.prefs = normalizeTerminalPrefs({ theme: "sarthi-dark" });
  try {
    localStorage.removeItem("freeai-terminal-prefs");
  } catch { /* private mode */ }
  return applyTerminalPreferences();
}
window.TerminalAppearance = {
  presets: TERMINAL_PRESETS,
  order: TERMINAL_PRESET_ORDER,
  get prefs() { return terminalAppearance.prefs; },
  save: saveTerminalPreferences,
  reset: resetTerminalPreferences,
  apply: applyTerminalPreferences,
};

function terminalLabel(cwd) {
  const parts = String(cwd || "").split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] || "terminal";
}

function terminalSession(id) {
  return termState.sessions.get(Number(id)) || null;
}

function activeTerminalSession() {
  return termState.id ? terminalSession(termState.id) : null;
}

function terminalStatus(session, text) {
  if (!session || session.alive === false) return;
  terminalApply(session, text);
  terminalRender(session);
}

function terminalScreenLib() {
  return window.SaarthiTerminal || null;
}

function terminalHtml(session) {
  const lib = terminalScreenLib();
  if (!session.term) terminalResetScreen(session);
  if (lib && typeof lib.html === "function") return lib.html(session.term, { showCursor: true });
  return "";
}

function terminalResetScreen(session, cols, rows) {
  const lib = terminalScreenLib();
  if (!lib) return;
  const fallback = terminalSize();
  const width = cols || (session.term && session.term.cols) || fallback.cols;
  const height = rows || (session.term && session.term.rows) || fallback.rows;
  session.term = session.term
    ? lib.reset(session.term, width, height)
    : lib.create(width, height);
  session.buffer = "";
}

/* Input has to preserve the order the person typed it. Each keystroke used to
   be its own fire-and-forget POST, so two requests in flight could reach the
   PTY in either order ("echo" arrived as "eohc"). A session now owns a small
   queue: keys typed together are batched, and the next request is only sent
   after the previous one completed. */
function terminalSend(data, target = null) {
  const session = target || activeTerminalSession();
  if (!session || session.alive === false || session.closing) return;
  const text = String(data == null ? "" : data);
  if (!text) return;
  session.inputQueue = (session.inputQueue || "") + text;
  if (session.inputTimer || session.inputFlushing) return;
  // A short timer collapses a fast burst into one request without making a
  // single key feel delayed.
  session.inputTimer = setTimeout(() => {
    session.inputTimer = null;
    void flushTerminalInput(session);
  }, 8);
}

async function flushTerminalInput(session) {
  if (!session || session.inputFlushing || session.closing) return;
  session.inputFlushing = true;
  try {
    while (session.inputQueue && !session.closing) {
      const data = session.inputQueue;
      session.inputQueue = "";
      const result = await api(`/api/terminal/${session.id}/input`, {
        method: "POST",
        body: JSON.stringify({ data }),
      });
      if (!result.ok) {
        const message = result.data.error || `HTTP ${result.status}`;
        if (session.alive !== false) {
          terminalStatus(session, `\n[terminal input failed: ${message}]\n`);
        }
        if (result.status === 404) {
          session.alive = false;
          session.disconnected = true;
        }
        session.inputQueue = "";
        renderTerminalSessions();
        return;
      }
    }
  } catch (error) {
    if (session.alive !== false) {
      terminalStatus(session, `\n[terminal input failed: ${error && error.message ? error.message : "request failed"}]\n`);
    }
    session.inputQueue = "";
    renderTerminalSessions();
  } finally {
    session.inputFlushing = false;
    // A key can arrive between the loop's last check and this block.
    if (session.inputQueue && !session.closing && session.alive !== false) {
      session.inputTimer = setTimeout(() => {
        session.inputTimer = null;
        void flushTerminalInput(session);
      }, 0);
    }
  }
}

async function settleTerminalInput(session) {
  // Closing must not race a command that is already on its way: finish what
  // was queued, then remove the PTY. Bounded so a lost request cannot make the
  // close button hang forever.
  for (let attempt = 0; attempt < 80; attempt += 1) {
    if (!session.inputTimer && !session.inputFlushing && !session.inputQueue) return;
    await new Promise((resolve) => setTimeout(resolve, 5));
  }
}

/* Feed the real PTY bytes through the ANSI screen. The shell stays the
   source of truth; this only interprets cursor addressing, erases, scrolling
   and alternate screens so curses output paints instead of accumulating. */
function terminalApply(session, text) {
  const lib = terminalScreenLib();
  if (!lib) return;
  if (!session.term) terminalResetScreen(session);
  lib.feed(session.term, text);
  session.buffer = lib.text(session.term);
  // Answer terminal queries (cursor position on Windows PowerShell) so the
  // shell can finish drawing its prompt instead of waiting forever.
  if (typeof lib.drainReplies === "function") {
    lib.drainReplies(session.term).forEach((reply) => terminalSend(reply, session));
  }
}

function terminalResizeScreen(session, cols, rows) {
  const lib = terminalScreenLib();
  if (!lib || !session) return;
  if (!session.term) terminalResetScreen(session, cols, rows);
  else lib.resize(session.term, cols, rows);
  session.buffer = lib.text(session.term);
}

function terminalRender(session) {
  if (termState.id !== session.id || session.renderPending) return;
  session.renderPending = true;
  // Coalesce output bursts into one paint per task rather than one DOM replace
  // per PTY read. A timer is used instead of requestAnimationFrame because a
  // backgrounded Studio tab throttles frames and would leave stale output.
  setTimeout(() => {
    session.renderPending = false;
    if (termState.id !== session.id) return;
    const pre = $("terminalHost") ? $("terminalHost").querySelector("pre.terminal") : null;
    if (!pre) return;
    pre.innerHTML = terminalHtml(session) || "\n";
    pre.scrollTop = pre.scrollHeight;
  });
}

function renderTerminalSessions() {
  const bar = $("terminalSessions");
  if (!bar) return;
  bar.replaceChildren();
  const sessions = [...termState.sessions.values()].sort((a, b) => a.id - b.id);
  sessions.forEach((session) => {
    const tab = document.createElement("div");
    tab.className = "terminal-session" + (session.id === termState.id ? " active" : "") + (session.alive === false ? " ended" : "");
    tab.dataset.terminalId = String(session.id);
    const label = document.createElement("button");
    label.type = "button";
    label.className = "terminal-session-label";
    label.textContent = terminalLabel(session.cwd);
    label.title = session.cwd;
    label.setAttribute("aria-pressed", String(session.id === termState.id));
    label.addEventListener("click", () => void switchTerminalSession(session.id));
    const close = document.createElement("button");
    close.type = "button";
    close.className = "terminal-session-close";
    close.setAttribute("aria-label", `Close ${terminalLabel(session.cwd)} terminal`);
    close.title = "Close this terminal";
    close.textContent = "×";
    close.addEventListener("click", (event) => {
      event.stopPropagation();
      void closeTerminalSession(session.id);
    });
    tab.append(label, close);
    bar.appendChild(tab);
  });
  bar.classList.toggle("hidden", sessions.length === 0);
}

function renderActiveTerminal() {
  const host = $("terminalHost");
  if (!host) return;
  const session = activeTerminalSession();
  renderTerminalSessions();
  host.replaceChildren();
  if (!session) {
    const empty = document.createElement("p");
    empty.className = "pane-empty terminal-empty";
    empty.textContent = state.workspace
      ? "No terminal is open in this folder. Open one to start a shell here."
      : "Open a project folder to start a terminal in it. The shell always starts inside that folder.";
    host.appendChild(empty);
    return;
  }
  if (session.opening && !session.buffer) {
    const opening = document.createElement("p");
    opening.className = "terminal-opening";
    opening.setAttribute("role", "status");
    opening.textContent = "Starting shell…";
    host.appendChild(opening);
    return;
  }
  const pre = document.createElement("pre");
  pre.className = "terminal";
  pre.tabIndex = 0;
  pre.setAttribute("aria-label", `Terminal output for ${terminalLabel(session.cwd)}`);
  pre.innerHTML = terminalHtml(session) || "\n";
  session.renderPending = false;
  host.appendChild(pre);
  pre.scrollTop = pre.scrollHeight;
  pre.focus();
}

async function switchTerminalSession(id) {
  const session = terminalSession(id);
  if (!session) return;
  termState.id = session.id;
  termState.cwd = session.cwd;
  if ($("terminalFolder")) { $("terminalFolder").textContent = session.cwd; $("terminalFolder").title = session.cwd; }
  renderActiveTerminal();
  if (!session.source && session.alive !== false) connectTerminalStream(session);
  terminalFit();
}

async function discoverTerminalSessions() {
  if (termState.discovered) return;
  const result = await api("/api/terminal");
  if (!result.ok) return;
  termState.discovered = true;
  (result.data.sessions || []).forEach((row) => {
    if (!row || !row.alive || termState.sessions.has(Number(row.id))) return;
    termState.sessions.set(Number(row.id), {
      id: Number(row.id),
      cwd: String(row.cwd || ""),
      buffer: "",
      alive: true,
      source: null,
      inputQueue: "",
      inputTimer: null,
      inputFlushing: false,
      closing: false,
      openedAt: Date.now(),
    });
  });
  renderTerminalSessions();
}

function showTerminalPanel() {
  if (!state.workspace) return;
  const cwd = state.workspace.absolute_path || state.workspace.path || "";
  if (!cwd) return;
  void (async () => {
    await discoverTerminalSessions();
    await openTerminalSession(cwd);
  })();
}

// Called whenever the open workspace changes (or loads): attach the panel to
// the new folder when the bottom panel is visible.
function terminalFollowWorkspace() {
  if (state.panelShow?.bottom) showTerminalPanel();
}

async function openTerminalSession(cwd, options = {}) {
  if (termState.busy || !cwd) return;
  // Returning to a folder keeps its live shell and scrollback. Only the New
  // terminal action asks the server for a second shell in the same folder.
  if (!options.newSession) {
    const existing = [...termState.sessions.values()].find((session) => session.cwd === cwd && session.alive !== false);
    if (existing) {
      await switchTerminalSession(existing.id);
      return;
    }
  }
  termState.busy = true;
  try {
    const result = await api("/api/terminal/open", {
      method: "POST",
      confirmApproval: true,
      body: JSON.stringify({ cwd, ...terminalSize(), new: Boolean(options.newSession) }),
    });
    if (!result.ok || !result.data.ok) {
      toast(result.data.error || "Could not open a terminal.");
      return;
    }
    const id = Number(result.data.id);
    let session = termState.sessions.get(id);
    if (!session) {
      session = {
        id,
        cwd: result.data.cwd,
        buffer: "",
        alive: true,
        source: null,
        inputQueue: "",
        inputTimer: null,
        inputFlushing: false,
        closing: false,
        openedAt: Date.now(),
      };
      termState.sessions.set(id, session);
    } else {
      session.cwd = result.data.cwd;
      session.alive = true;
    }
    session.opening = !session.buffer;
    termState.id = id;
    termState.cwd = result.data.cwd;
    $("terminalFolder").textContent = result.data.cwd;
    $("terminalFolder").title = result.data.cwd;
    renderActiveTerminal();
    if (!session.source) connectTerminalStream(session);
  } finally {
    termState.busy = false;
    // `terminalFit` refuses to run while a session is opening, so fit after the
    // busy flag is cleared; otherwise a new shell keeps the default 80x24.
    terminalFit();
  }
}

function connectTerminalStream(session) {
  if (!session || session.source) return;
  const source = new EventSource(`/api/terminal/${session.id}/stream`);
  session.source = source;
  source.onopen = () => {
    session.disconnected = false;
    renderTerminalSessions();
  };
  // The server sends the session's bounded scrollback once, before live
  // frames. Replace (not append) so reconnecting a dropped stream does not
  // duplicate output already held locally.
  source.addEventListener("replay", (event) => {
    try {
      terminalResetScreen(session);
      terminalApply(session, JSON.parse(event.data));
      session.opening = false;
      session.replayed = true;
      if (termState.id === session.id) renderActiveTerminal();
      else renderTerminalSessions();
    } catch { /* ignore malformed frames */ }
  });
  source.onmessage = (event) => {
    try {
      const chunk = JSON.parse(event.data);
      if (chunk === "__exit__") {
        terminalStatus(session, "\n[process exited — Restart opens a new shell]\n");
        session.alive = false;
        session.inputQueue = "";
        if (session.inputTimer) clearTimeout(session.inputTimer);
        session.inputTimer = null;
        renderTerminalSessions();
        return;
      }
      session.opening = false;
      terminalStatus(session, chunk);
    } catch { /* ignore malformed frames */ }
  };
  source.addEventListener("done", () => {
    source.close();
    session.source = null;
    if (session.alive !== false) {
      session.disconnected = true;
      terminalStatus(session, "\n[terminal session ended]\n");
    }
    renderTerminalSessions();
  });
  source.onerror = () => {
    // EventSource reconnects silently, but a reconnected stream should be an
    // explicit action so the scrollback replay and the gap are both visible. A
    // deliberate close has already cleared `source`, so it cannot append this
    // note after the session ended.
    if (session.source !== source) return;
    source.close();
    session.source = null;
    if (!session.disconnected) {
      terminalStatus(session, "\n[terminal connection lost — select the tab to reconnect]\n");
    }
    session.disconnected = true;
    renderTerminalSessions();
    // A backend restart answers the old stream with 404, so the tab would keep
    // pointing at a session the new server has never heard of. Check the real
    // session list (retrying while the server is still down) and mark the tab
    // ended instead of pretending it can reconnect. The delayed check catches
    // a restart whose new process is already serving by the time the old
    // EventSource drops.
    void reconcileTerminalSession(session);
    setTimeout(() => void reconcileTerminalSession(session), 1500);
  };
}

async function reconcileTerminalSession(session, attempts = 0) {
  if (session.reconciling || !termState.sessions.has(session.id) || session.alive === false) return;
  session.reconciling = true;
  try {
    const result = await api("/api/terminal");
    if (!result.ok) {
      if (attempts < 8) {
        setTimeout(() => void reconcileTerminalSession(session, attempts + 1), 1000);
      }
      return;
    }
    const row = (result.data.sessions || []).find((entry) => Number(entry.id) === session.id);
    if (!row) {
      terminalStatus(session, "\n[terminal session no longer exists — Restart opens a new shell]\n");
      session.alive = false;
      session.inputQueue = "";
      if (session.inputTimer) clearTimeout(session.inputTimer);
      session.inputTimer = null;
      renderTerminalSessions();
      return;
    }
    if (!row.alive) {
      terminalStatus(session, "\n[process exited — Restart opens a new shell]\n");
      session.alive = false;
      session.inputQueue = "";
      if (session.inputTimer) clearTimeout(session.inputTimer);
      session.inputTimer = null;
      renderTerminalSessions();
    }
  } catch {
    // The server is still down (fetch rejects). Retry long enough for a normal
    // backend restart, then leave the tab disconnected.
    if (attempts < 8) {
      setTimeout(() => void reconcileTerminalSession(session, attempts + 1), 1000);
    }
  } finally {
    session.reconciling = false;
  }
}

async function closeTerminalSession(id, options = {}) {
  const session = terminalSession(id);
  if (!session) return;
  session.closing = true;
  await settleTerminalInput(session);
  await api(`/api/terminal/${session.id}/close`, { method: "POST", body: JSON.stringify({}) });
  if (session.source) session.source.close();
  termState.sessions.delete(session.id);
  if (termState.id === session.id) {
    const next = [...termState.sessions.values()].sort((a, b) => a.id - b.id).pop();
    termState.id = next ? next.id : null;
    termState.cwd = next ? next.cwd : "";
    if (next && $("terminalFolder")) { $("terminalFolder").textContent = next.cwd; $("terminalFolder").title = next.cwd; }
    renderActiveTerminal();
    if (next && !next.source) connectTerminalStream(next);
  } else {
    renderTerminalSessions();
  }
  if (!options.quiet) toast("Terminal closed.");
}

async function restartTerminal() {
  if (termState.busy) return;
  const active = activeTerminalSession();
  // The API only starts shells in the currently open project. Restarting a
  // session that belongs to a project the person has left therefore starts a
  // fresh shell here rather than pretending it can reopen the old folder.
  const cwd = state.workspace ? (state.workspace.absolute_path || state.workspace.path) : "";
  if (!cwd) return;
  if (active) await closeTerminalSession(active.id, { quiet: true });
  await openTerminalSession(cwd, { newSession: true });
}

function terminalSize() {
  const host = $("terminalHost");
  const box = host.getBoundingClientRect();
  const prefs = window.TerminalAppearance ? window.TerminalAppearance.prefs : null;
  const fontSize = prefs ? Number(prefs.fontSize) || 12.5 : 12.5;
  const lineHeight = prefs ? Number(prefs.lineHeight) || 1.35 : 1.35;
  const charWidth = fontSize * 0.61;
  const rowHeight = fontSize * lineHeight;
  return {
    cols: Math.max(20, Math.floor(Math.max(0, box.width - 16) / charWidth)),
    rows: Math.max(5, Math.floor(box.height / rowHeight)),
  };
}

function terminalFit() {
  if (!termState.id || termState.busy) return;
  const session = activeTerminalSession();
  if (!session || session.alive === false) return;
  const { cols, rows } = terminalSize();
  // Keep the local grid in step before the PTY gets SIGWINCH; the program
  // redraws against the new size when the server has applied it.
  terminalResizeScreen(session, cols, rows);
  terminalRender(session);
  void api(`/api/terminal/${termState.id}/resize`, {
    method: "POST",
    body: JSON.stringify({ cols, rows }),
  });
}

const TERM_KEYS = {
  Enter: "\r",
  Backspace: "\x7f",
  Tab: "\t",
  Escape: "\x1b",
  ArrowUp: "\x1b[A",
  ArrowDown: "\x1b[B",
  ArrowRight: "\x1b[C",
  ArrowLeft: "\x1b[D",
  Home: "\x1b[H",
  End: "\x1b[F",
  Delete: "\x1b[3~",
  Insert: "\x1b[2~",
  PageUp: "\x1b[5~",
  PageDown: "\x1b[6~",
};

/* Control bytes a terminal shell expects. Ctrl+R is especially important: if
   it falls through, the browser reloads the whole studio instead of starting
   reverse history search. */
const TERM_CTRL = {
  a: "\x01", b: "\x02", c: "\x03", d: "\x04", e: "\x05", f: "\x06",
  k: "\x0b", l: "\x0c", n: "\x0e", p: "\x10", r: "\x12", u: "\x15",
  w: "\x17", z: "\x1a",
};

function setupTerminal() {
  if (termState.open) return;
  termState.open = true;
  const host = $("terminalHost");
  const head = $("bottomPanel") ? $("bottomPanel").querySelector(".panel-head") : null;
  if (head && !$("terminalSessions")) {
    const bar = document.createElement("div");
    bar.id = "terminalSessions";
    bar.className = "terminal-sessions hidden";
    bar.setAttribute("role", "toolbar");
    bar.setAttribute("aria-label", "Terminal sessions");
    const add = document.createElement("button");
    add.type = "button";
    add.id = "terminalNew";
    add.className = "terminal-new";
    add.title = "New terminal in this project folder";
    add.setAttribute("aria-label", "New terminal in this project folder");
    add.textContent = "+";
    add.addEventListener("click", () => {
      if (termState.busy) return;
      if (!state.workspace) {
        toast("Open a project folder before starting a terminal.");
        return;
      }
      void openTerminalSession(state.workspace.absolute_path || state.workspace.path || "", { newSession: true });
    });
    head.insertBefore(bar, $("terminalFolder"));
    head.insertBefore(add, $("terminalRestart"));
  }
  host.addEventListener("click", () => host.querySelector("pre")?.focus());
  host.addEventListener("keydown", (event) => {
    if (event.ctrlKey && !event.metaKey && !event.altKey) {
      const control = TERM_CTRL[event.key.toLowerCase()];
      if (control) {
        event.preventDefault();
        terminalSend(control);
      }
      return; // other browser shortcuts pass through
    }
    if (event.metaKey || event.altKey) return;
    if (event.key === "Tab" && event.shiftKey) {
      event.preventDefault();
      terminalSend("\x1b[Z");
      return;
    }
    const mapped = TERM_KEYS[event.key];
    if (mapped) {
      event.preventDefault();
      terminalSend(mapped);
    } else if (event.key.length === 1) {
      event.preventDefault();
      terminalSend(event.key);
    }
  });
  host.addEventListener("paste", (event) => {
    event.preventDefault();
    terminalSend(event.clipboardData ? event.clipboardData.getData("text") : "");
  });
  $("terminalRestart").addEventListener("click", () => void restartTerminal());
  let fitTimer = null;
  const scheduleFit = () => {
    if (fitTimer) clearTimeout(fitTimer);
    fitTimer = setTimeout(() => terminalFit(), 150);
  };
  // Keep the observer referenced: an unreferenced observer can be collected
  // while the panel is open, leaving live sizes stale after a drag.
  if (window.ResizeObserver) {
    termState.resizeObserver = new ResizeObserver(scheduleFit);
    termState.resizeObserver.observe(host);
  }
  // A window resize is the reliable path when the bottom panel goes from
  // `display: none` back to visible at a responsive breakpoint; ResizeObserver
  // alone did not deliver that transition in the webview.
  window.addEventListener("resize", scheduleFit);
  renderActiveTerminal();
}

/* ------------------------------------------------------------------ */
/* Phase 26: central knowledge and memory                              */
/* ------------------------------------------------------------------ */

const knowledgeState = {
  items: [],
  docs: [],
  settings: null,
  editing: "",
  wired: false,
};

function knowledgeCard(item, onDelete, onVerify, onEdit) {
  const card = document.createElement("div");
  card.className = "skill-card";
  const text = document.createElement("span");
  text.className = "skill-card-text";
  const title = document.createElement("strong");
  title.textContent = item.title;
  const meta = document.createElement("small");
  meta.textContent = `${item.category} · ${item.kind} · ${item.verification} · ${item.global ? "every project" : "this project"} · ${item.source || "user"}`;
  text.append(title, meta);
  if (item.body) {
    const body = document.createElement("small");
    body.className = "muted";
    body.textContent = item.body.length > 240 ? `${item.body.slice(0, 240)}…` : item.body;
    text.appendChild(body);
  }
  card.appendChild(text);
  const actions = document.createElement("div");
  actions.className = "form-actions";
  if (item.verification !== "verified") {
    const verify = document.createElement("button");
    verify.type = "button";
    verify.className = "btn btn-quiet btn-small";
    verify.textContent = "Verify";
    verify.addEventListener("click", () => onVerify(item));
    actions.appendChild(verify);
  }
  const edit = document.createElement("button");
  edit.type = "button";
  edit.className = "btn btn-quiet btn-small";
  edit.textContent = "Edit";
  edit.addEventListener("click", () => onEdit(item));
  actions.appendChild(edit);
  const remove = document.createElement("button");
  remove.type = "button";
  remove.className = "btn btn-quiet btn-small";
  remove.textContent = "Delete";
  remove.addEventListener("click", () => onDelete(item));
  actions.appendChild(remove);
  card.appendChild(actions);
  return card;
}

async function loadKnowledge() {
  wireKnowledge();
  const query = $("knowledgeQuery") ? $("knowledgeQuery").value.trim() : "";
  const category = $("knowledgeCategory") ? $("knowledgeCategory").value : "";
  const verification = $("knowledgeVerification") ? $("knowledgeVerification").value : "";
  const params = new URLSearchParams({ limit: "200" });
  if (query) params.set("q", query);
  if (category) params.set("category", category);
  if (verification) params.set("verification", verification);
  const [dashboard, listed] = await Promise.all([
    api("/api/knowledge"),
    api(`/api/knowledge/items?${params.toString()}`),
  ]);
  const note = $("knowledgeNote");
  if (!dashboard.ok) {
    if (note) note.textContent = dashboard.data.error || "Knowledge could not be read.";
  } else {
    const data = dashboard.data;
    $("knowledgeStatItems").textContent = data.items ?? "—";
    $("knowledgeStatDocs").textContent = `${data.documents ?? 0} · ${data.chunks ?? 0}`;
    $("knowledgeStatVerified").textContent = data.verification ? data.verification.verified : "—";
    $("knowledgeStatConflicts").textContent = data.conflicts ?? "—";
    $("knowledgeStorage").textContent =
      `Database ${formatKB(data.database_bytes)} · ${data.validated_experiences || 0} validated engineering lessons · ${data.local_only ? "local embedding model" : (data.embedding_model ? `embedding model: ${data.embedding_model}` : "no embedding model configured")}. ${data.storage || ""}`;
    knowledgeState.settings = data.settings || null;
    if (knowledgeState.settings) {
      $("knowledgeRetention").value = knowledgeState.settings.retention_days;
      $("knowledgeBudget").value = knowledgeState.settings.context_budget_tokens;
      $("knowledgeRemoteEmbeddings").checked = Boolean(knowledgeState.settings.allow_remote_embeddings);
    }
  }
  knowledgeState.items = listed.ok && Array.isArray(listed.data.items) ? listed.data.items : [];
  const box = $("knowledgeList");
  box.replaceChildren();
  if (!knowledgeState.items.length) {
    const empty = document.createElement("p");
    empty.className = "empty-note";
    empty.textContent = listed.ok
      ? "No stored knowledge matches. Add a project decision, convention or verified fix."
      : (listed.data.error || "Knowledge could not be read.");
    box.appendChild(empty);
  } else {
    knowledgeState.items.forEach((item) => {
      box.appendChild(knowledgeCard(
        item,
        async (record) => {
          if (!window.confirm(`Delete “${record.title}”? This also removes its links.`)) return;
          const result = await api(`/api/knowledge/items/${encodeURIComponent(record.id)}/delete`, { method: "POST" });
          if (!result.ok) alert(result.data.error || "Could not delete that knowledge item.");
          else loadKnowledge();
        },
        async (record) => {
          const result = await api(`/api/knowledge/items/${encodeURIComponent(record.id)}/verify`, {
            method: "POST",
            body: JSON.stringify({ status: "verified" }),
          });
          if (!result.ok) alert(result.data.error || "Could not verify that item.");
          else loadKnowledge();
        },
        (record) => {
          knowledgeState.editing = record.id;
          $("knowledgeAddCategory").value = record.category;
          $("knowledgeAddKind").value = record.kind;
          $("knowledgeAddTitleInput").value = record.title;
          $("knowledgeAddBody").value = record.body || "";
          $("knowledgeAddReusable").checked = Boolean(record.reusable);
          $("knowledgeAddSave").textContent = "Save changes";
          $("knowledgeAddNote").textContent = "Editing an existing item keeps its identifier and usage history.";
          $("knowledgeAddTitleInput").focus();
        },
      ));
    });
  }
  $("knowledgeCount").textContent = `${knowledgeState.items.length} shown`;

  knowledgeState.docs = [];
  const searchNote = $("knowledgeNote");
  if (query) {
    const found = await api(`/api/knowledge/search?q=${encodeURIComponent(query)}`);
    if (found.ok) {
      knowledgeState.docs = Array.isArray(found.data.documents) ? found.data.documents : [];
      const mode = found.data.mode === "hybrid" ? "hybrid keyword + semantic" : "keyword";
      const warning = found.data.semantic_error ? ` ${found.data.semantic_error}` : "";
      if (searchNote) searchNote.textContent = `Document retrieval: ${mode}.${warning}`;
    } else if (searchNote) {
      searchNote.textContent = found.data.error || "Document retrieval failed.";
    }
  }
  const docs = $("knowledgeDocs");
  docs.replaceChildren();
  if (!knowledgeState.docs.length) {
    const empty = document.createElement("p");
    empty.className = "empty-note";
    empty.textContent = query
      ? "No indexed document chunk matches this query. Re-index documentation or try other words."
      : "Search to read relevant indexed documentation with file and line attribution.";
    docs.appendChild(empty);
  } else {
    knowledgeState.docs.forEach((hit) => {
      const card = document.createElement("div");
      card.className = "skill-card";
      const text = document.createElement("span");
      text.className = "skill-card-text";
      const title = document.createElement("strong");
      title.textContent = hit.heading ? `${hit.path} — ${hit.heading}` : hit.path;
      const meta = document.createElement("small");
      meta.textContent = `lines ${hit.start_line}–${hit.end_line} · score ${hit.score}`;
      const excerpt = document.createElement("small");
      excerpt.className = "muted";
      excerpt.textContent = hit.excerpt || "";
      text.append(title, meta, excerpt);
      card.appendChild(text);
      docs.appendChild(card);
    });
  }

  const conflicts = await api("/api/knowledge/conflicts");
  const conflictBox = $("knowledgeConflicts");
  conflictBox.replaceChildren();
  const rows = conflicts.ok && Array.isArray(conflicts.data.conflicts) ? conflicts.data.conflicts : [];
  if (!rows.length) {
    const empty = document.createElement("p");
    empty.className = "empty-note";
    empty.textContent = "No unresolved conflicts were recorded.";
    conflictBox.appendChild(empty);
  } else {
    rows.forEach((row) => {
      const card = document.createElement("div");
      card.className = "skill-card";
      const text = document.createElement("span");
      text.className = "skill-card-text";
      const title = document.createElement("strong");
      title.textContent = `${row.left.title || row.left.id} ↔ ${row.right.title || row.right.id}`;
      const meta = document.createElement("small");
      meta.textContent = "Possible conflict · both sources retained for review";
      text.append(title, meta);
      card.appendChild(text);
      conflictBox.appendChild(card);
    });
  }
}

function resetKnowledgeForm() {
  knowledgeState.editing = "";
  $("knowledgeAddTitleInput").value = "";
  $("knowledgeAddBody").value = "";
  $("knowledgeAddReusable").checked = false;
  $("knowledgeAddSave").textContent = "Store as verified";
  $("knowledgeAddNote").textContent = "A secret-shaped value is refused. Duplicates are reported rather than silently copied.";
}

function wireKnowledge() {
  if (knowledgeState.wired) return;
  knowledgeState.wired = true;
  $("knowledgeSearchBtn").addEventListener("click", () => loadKnowledge());
  $("knowledgeQuery").addEventListener("keydown", (event) => {
    if (event.key === "Enter") loadKnowledge();
  });
  $("knowledgeReindexBtn").addEventListener("click", async () => {
    const note = $("knowledgeNote");
    note.textContent = "Indexing the open folder's documentation…";
    const result = await api("/api/knowledge/reindex", { method: "POST" });
    if (!result.ok) {
      note.textContent = result.data.error || "Document indexing failed.";
      return;
    }
    const docs = result.data.documents || {};
    note.textContent = `Indexed ${docs.documents || 0} documents into ${docs.chunks || 0} chunks (${docs.added || 0} added, ${docs.updated || 0} updated, ${docs.unchanged || 0} unchanged).`;
    loadKnowledge();
  });
  $("knowledgeExportBtn").addEventListener("click", async () => {
    const result = await api("/api/knowledge/export");
    if (!result.ok) {
      alert(result.data.error || "Export failed.");
      return;
    }
    const blob = new Blob([JSON.stringify(result.data, null, 2)], { type: "application/json" });
    const url = URL.createObjectURL(blob);
    const link = document.createElement("a");
    link.href = url;
    link.download = "sarthi-knowledge.json";
    link.click();
    URL.revokeObjectURL(url);
  });
  $("knowledgeImportBtn").addEventListener("click", () => $("knowledgeImportFile").click());
  $("knowledgeImportFile").addEventListener("change", async () => {
    const file = $("knowledgeImportFile").files && $("knowledgeImportFile").files[0];
    if (!file) return;
    let payload = null;
    try {
      payload = JSON.parse(await file.text());
    } catch (error) {
      alert("That file is not valid JSON.");
      return;
    }
    const result = await api("/api/knowledge/import", { method: "POST", body: JSON.stringify(payload) });
    if (!result.ok) alert(result.data.error || "Import failed.");
    else {
      $("knowledgeNote").textContent = `Imported ${result.data.imported || 0}, skipped ${result.data.skipped || 0} duplicates${result.data.errors && result.data.errors.length ? `, ${result.data.errors.length} refused` : ""}.`;
      loadKnowledge();
    }
    $("knowledgeImportFile").value = "";
  });
  $("knowledgeAddSave").addEventListener("click", async () => {
    const title = $("knowledgeAddTitleInput").value.trim();
    if (!title) {
      $("knowledgeAddTitleInput").focus();
      return;
    }
    const body = {
      kind: $("knowledgeAddKind").value,
      category: $("knowledgeAddCategory").value,
      title,
      body: $("knowledgeAddBody").value,
      verification: "verified",
      reusable: $("knowledgeAddReusable").checked,
      allow_duplicate: false,
    };
    if (knowledgeState.editing) body.id = knowledgeState.editing;
    const result = await api("/api/knowledge/items", { method: "POST", body: JSON.stringify(body) });
    const note = $("knowledgeAddNote");
    if (!result.ok) {
      note.textContent = result.data.duplicate_of
        ? `${result.data.error} Existing item: ${result.data.duplicate_of}. Open it from the list to edit it.`
        : (result.data.error || "Could not store that knowledge.");
      return;
    }
    const warnings = Array.isArray(result.data.warnings) ? result.data.warnings : [];
    note.textContent = warnings.length ? warnings.join(" · ") : "Stored as verified project knowledge.";
    resetKnowledgeForm();
    loadKnowledge();
  });
  $("knowledgeExtractBtn").addEventListener("click", async () => {
    const runId = $("knowledgeExtractRun").value.trim();
    if (!runId) {
      $("knowledgeExtractRun").focus();
      return;
    }
    const result = await api("/api/knowledge/extract", {
      method: "POST",
      body: JSON.stringify({ run_id: runId, verify: false }),
    });
    const note = $("knowledgeAddNote");
    if (!result.ok) {
      note.textContent = result.data.error || "That run could not be extracted.";
      return;
    }
    note.textContent = "Extracted as an unverified candidate. Review it and press Verify before it can reach a prompt.";
    $("knowledgeExtractRun").value = "";
    loadKnowledge();
  });
  $("knowledgeSettingsSave").addEventListener("click", async () => {
    const result = await api("/api/knowledge/settings", {
      method: "POST",
      body: JSON.stringify({
        retention_days: Number($("knowledgeRetention").value),
        context_budget_tokens: Number($("knowledgeBudget").value),
        allow_remote_embeddings: $("knowledgeRemoteEmbeddings").checked,
      }),
    });
    if (!result.ok) alert(result.data.error || "Could not save knowledge settings.");
    else {
      $("knowledgeNote").textContent = "Knowledge settings saved.";
      loadKnowledge();
    }
  });
  $("knowledgePruneBtn").addEventListener("click", async () => {
    const result = await api("/api/knowledge/prune", { method: "POST" });
    if (!result.ok) alert(result.data.error || "Retention could not run.");
    else {
      $("knowledgeNote").textContent = `Removed ${result.data.removed || 0} expired unverified candidates.`;
      loadKnowledge();
    }
  });
  $("knowledgeClearBtn").addEventListener("click", async () => {
    if (!window.confirm("Clear this project's knowledge items, document chunks and links? Global user knowledge is left alone.")) return;
    const result = await api("/api/knowledge/project/clear", { method: "POST" });
    if (!result.ok) alert(result.data.error || "Could not clear project knowledge.");
    else {
      $("knowledgeNote").textContent = `Cleared ${result.data.items_removed || 0} project items and their derived records.`;
      loadKnowledge();
    }
  });
}

function formatKB(bytes) {
  const value = Number(bytes) || 0;
  if (value >= 1024 * 1024) return `${(value / (1024 * 1024)).toFixed(1)} MB`;
  if (value >= 1024) return `${Math.round(value / 1024)} KB`;
  return `${value} B`;
}

/* ------------------------------------------------------------------ */
/* Phase 25: local-first marketplace                                   */
/* ------------------------------------------------------------------ */

const MARKET_THEME_TOKENS = [
  "--bg", "--bg-soft", "--panel", "--surface", "--surface-2", "--surface-3",
  "--line", "--line-soft", "--line-strong", "--text", "--text-strong", "--dim",
  "--mute", "--faint", "--accent", "--accent-hover", "--accent-soft",
  "--accent-border", "--accent-ring", "--accent-shadow", "--accent-ink",
  "--brand-grad", "--ok", "--ok-soft", "--ok-border", "--ok-ink", "--danger",
  "--danger-soft", "--danger-border", "--danger-ink", "--warn", "--info",
  "--code-bg", "--code-ink",
];

const marketState = {
  items: [],
  detail: null,
  query: "",
  kind: "",
  sort: "recent",
  compatible: false,
  publisherToken: localStorage.getItem("sarthi-publisher-token") || "",
  adminToken: typeof sessionStorage === "undefined" ? "" : (sessionStorage.getItem("sarthi-marketplace-admin") || ""),
};

function marketText(value) {
  return document.createTextNode(value == null ? "" : String(value));
}

function marketEl(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.appendChild(marketText(text));
  return node;
}

function marketKindLabel(kind) {
  return ({ extension: "Extension", skill: "Skill", theme: "Theme", template: "Template", workflow: "Workflow", agent: "Agent", mcp: "MCP", tool: "Tool" })[kind] || kind;
}

function marketRating(item) {
  const rating = item.rating || {};
  return rating.count ? `${Number(rating.average).toFixed(2)} (${rating.count})` : "No ratings";
}

function marketIsCompatible(item) {
  return item.compatibility && item.compatibility.compatible === true;
}

function marketNote(message, tone) {
  const host = $("marketNote");
  if (!host) return;
  host.textContent = message || "";
  host.className = tone === "error" ? "market-error" : "muted";
}

function applyCommunityTheme(theme) {
  const root = document.documentElement;
  MARKET_THEME_TOKENS.forEach((token) => root.style.removeProperty(token));
  delete root.dataset.communityTheme;
  if (!theme || !theme.tokens) return;
  Object.entries(theme.tokens).forEach(([token, value]) => {
    if (MARKET_THEME_TOKENS.includes(token) && typeof value === "string") {
      root.style.setProperty(token, value);
    }
  });
  root.dataset.communityTheme = theme.id || "community";
}

async function loadCommunityTheme() {
  const result = await api("/api/marketplace/themes/active");
  if (result.ok) applyCommunityTheme(result.data.theme);
}

function marketCard(item) {
  const row = marketEl("div", "project-menu-item market-card");
  const main = marketEl("span", "project-menu-main");
  const title = marketEl("strong", "", `${item.name} ${item.version || ""}`.trim());
  main.appendChild(title);
  main.appendChild(marketEl("small", "", [item.summary, marketKindLabel(item.kind), marketRating(item), `${item.installs || 0} install(s)`].filter(Boolean).join(" · ")));
  if (item.permissions && item.permissions.length) {
    main.appendChild(marketEl("small", "market-permissions", `Can request: ${item.permissions.join(", ")}`));
  }
  if (item.reason) main.appendChild(marketEl("small", "market-reason", item.reason));
  row.appendChild(main);

  const badges = marketEl("span", "project-menu-actions-row");
  const kind = marketEl("span", `badge ${marketIsCompatible(item) ? "on" : "compat"}`, marketKindLabel(item.kind));
  kind.title = marketIsCompatible(item) ? "Compatible with this build and platform" : (item.compatibility && item.compatibility.reasons || []).join(" ");
  badges.appendChild(kind);
  if (item.builtin) badges.appendChild(marketEl("span", "badge", "built-in"));
  if (item.installed) badges.appendChild(marketEl("span", "badge", `installed ${item.installedVersion || ""}`));
  if (item.updateAvailable) badges.appendChild(marketEl("span", "badge compat", "update"));
  row.appendChild(badges);

  const actions = marketEl("span", "project-menu-actions-row");
  actions.appendChild(rowButton("Details", () => void openMarketDetail(item.id)));
  if (!item.installed && marketIsCompatible(item)) {
    actions.appendChild(rowButton(item.kind === "template" ? "Generate" : "Install", () => void installMarketResource(item)));
  } else if (item.installed) {
    actions.appendChild(rowButton("Manage", () => void openMarketDetail(item.id)));
  }
  row.appendChild(actions);
  return row;
}

function renderMarketCards(host, items, empty) {
  if (!host) return;
  host.replaceChildren();
  if (!items.length) {
    host.appendChild(pageNote(empty));
    return;
  }
  items.forEach((item) => host.appendChild(marketCard(item)));
}

async function loadMarketplace() {
  const query = new URLSearchParams({
    q: marketState.query,
    kind: marketState.kind,
    sort: marketState.sort,
    compatible: marketState.compatible ? "true" : "false",
    perPage: "48",
  });
  const [home, list, installed, recommendations, history] = await Promise.all([
    api("/api/marketplace"),
    api(`/api/marketplace/resources?${query}`),
    api("/api/marketplace/installed"),
    api("/api/marketplace/recommendations"),
    api("/api/marketplace/history"),
  ]);
  if (!home.ok) {
    marketNote(home.data.error || "Could not read the local marketplace.", "error");
    return;
  }
  $("marketStatPublished").textContent = String(home.data.stats?.published ?? 0);
  $("marketStatInstalled").textContent = String(home.data.stats?.installed ?? 0);
  $("marketStatUpdates").textContent = String(home.data.stats?.updates ?? 0);
  $("marketStatRegistry").textContent = home.data.offline ? "Local" : "Remote";
  const featured = (home.data.featured || []).length ? home.data.featured : (home.data.recent || []);
  const recommended = recommendations.ok ? (recommendations.data.items || []) : [];
  const combined = [...featured, ...recommended].filter((item, index, all) => all.findIndex((other) => other.id === item.id) === index).slice(0, 8);
  renderMarketCards($("marketFeatured"), combined, "No published resources yet.");
  if (!list.ok) {
    marketNote(list.data.error || "Search failed.", "error");
    return;
  }
  marketState.items = list.data.items || [];
  $("marketCount").textContent = `${list.data.total || 0} result(s)`;
  renderMarketCards($("marketList"), marketState.items, "No resource matches these filters.");
  renderMarketInstalled(installed.ok ? installed.data.items || [] : []);
  renderMarketHistory(history.ok ? history.data.items || [] : []);
  marketNote(home.data.offline ? "Local registry. Search works offline; no account or cloud connection is required." : "Registry loaded.");
  if (marketState.publisherToken) void loadMarketSubmissions();
}

function renderMarketInstalled(items) {
  const host = $("marketInstalledList");
  if (!host) return;
  host.replaceChildren();
  if (!items.length) {
    host.appendChild(pageNote("Nothing installed from the marketplace yet."));
    return;
  }
  items.forEach((item) => {
    const row = marketEl("div", "project-menu-item");
    const main = marketEl("span", "project-menu-main");
    main.appendChild(marketEl("strong", "", `${item.name || item.id} ${item.installedVersion || ""}`.trim()));
    main.appendChild(marketEl("small", "", [marketKindLabel(item.kind), item.installPath || "", item.status === "missing-registry-entry" ? "registry entry missing" : ""].filter(Boolean).join(" · ")));
    row.appendChild(main);
    const actions = marketEl("span", "project-menu-actions-row");
    if (item.kind === "theme") actions.appendChild(rowButton("Activate", () => void activateMarketTheme(item.id)));
    if (item.id) actions.appendChild(rowButton("Details", () => void openMarketDetail(item.id)));
    row.appendChild(actions);
    host.appendChild(row);
  });
}

function renderMarketHistory(items) {
  const host = $("marketHistory");
  if (!host) return;
  host.replaceChildren();
  if (!items.length) {
    host.appendChild(pageNote("No installation history yet."));
    return;
  }
  items.slice(0, 50).forEach((entry) => {
    const row = marketEl("div", "project-menu-item");
    const main = marketEl("span", "project-menu-main");
    main.appendChild(marketEl("strong", "", `${entry.action} ${entry.resourceId || ""} ${entry.version || ""}`.trim()));
    main.appendChild(marketEl("small", "", `${entry.outcome}${entry.detail ? ` · ${entry.detail}` : ""}`));
    row.appendChild(main);
    host.appendChild(row);
  });
}

async function installMarketResource(item) {
  const body = {};
  if (item.kind === "template") {
    const name = window.prompt("Folder name for the generated project", item.installId || "my-project");
    if (!name || !name.trim()) return;
    body.projectName = name.trim();
  }
  marketNote(`Installing ${item.name} from the local registry…`);
  let result = await api(`/api/marketplace/resources/${encodeURIComponent(item.id)}/install`, { method: "POST", body: JSON.stringify(body) });
  if (result.status === 409 && result.data.requiresApproval) {
    const permissions = (result.data.permissions || []).join(", ") || "none listed";
    if (!window.confirm(`${item.name} requests these permissions:\n\n${permissions}\n\nInstall only if you understand what they allow.`)) return;
    result = await api(`/api/marketplace/resources/${encodeURIComponent(item.id)}/install`, { method: "POST", body: JSON.stringify({ ...body, approve: true }) });
  }
  if (!result.ok) {
    marketNote(result.data.error || "Install failed.", "error");
    await loadMarketplace();
    return;
  }
  marketNote(`${item.name} installed.`);
  if (item.kind === "theme" && window.confirm("Activate this theme now?")) {
    await activateMarketTheme(item.id, false);
  }
  await loadMarketplace();
  if (marketState.detail && marketState.detail.id === item.id) void openMarketDetail(item.id);
}

async function activateMarketTheme(id, announce = true) {
  const result = await api(`/api/marketplace/themes/${encodeURIComponent(id)}/activate`, { method: "POST", body: "{}" });
  if (!result.ok) {
    marketNote(result.data.error || "Could not activate the theme.", "error");
    return;
  }
  applyCommunityTheme(result.data.theme);
  if (announce) marketNote(`Theme ${result.data.theme?.name || id} activated.`);
}

async function resetMarketTheme() {
  const result = await api("/api/marketplace/themes/reset", { method: "POST", body: "{}" });
  if (!result.ok) {
    marketNote(result.data.error || "Could not reset the theme.", "error");
    return;
  }
  applyCommunityTheme(null);
  marketNote("Community theme removed. Studio's saved theme is unchanged.");
}

function marketDetailButton(label, handler) {
  const button = marketEl("button", "btn btn-quiet btn-small", label);
  button.type = "button";
  button.addEventListener("click", handler);
  return button;
}

async function openMarketDetail(id) {
  const result = await api(`/api/marketplace/resources/${encodeURIComponent(id)}`);
  if (!result.ok) {
    marketNote(result.data.error || "Could not read that resource.", "error");
    return;
  }
  const item = result.data.resource;
  marketState.detail = item;
  const body = $("marketDetailBody");
  body.replaceChildren();
  $("marketDetailTitle").textContent = `${item.name} ${item.version || ""}`.trim();

  const facts = marketEl("p");
  facts.className = "muted";
  facts.textContent = [
    `${marketKindLabel(item.kind)} · ${item.publisher}${item.publisherVerified ? " (verified locally)" : ""}`,
    item.category,
    `${item.installs || 0} install(s)`,
    marketRating(item),
    `security: ${item.securityStatus || "unreviewed"}`,
  ].filter(Boolean).join(" · ");
  body.appendChild(facts);
  if (item.summary) body.appendChild(marketEl("p", "", item.summary));
  if (item.description) body.appendChild(marketEl("p", "", item.description));
  if (item.documentation) {
    body.appendChild(marketEl("h3", "section-title", "Documentation"));
    body.appendChild(marketEl("p", "", item.documentation));
  }
  body.appendChild(marketEl("h3", "section-title", "Compatibility"));
  const compatibility = item.compatibility || {};
  body.appendChild(marketEl("p", marketIsCompatible(item) ? "" : "market-error", marketIsCompatible(item) ? `Compatible with Studio ${compatibility.studioVersion || ""} on ${compatibility.platform || "this platform"}.` : (compatibility.reasons || []).join(" ")));
  body.appendChild(marketEl("h3", "section-title", "Permissions"));
  body.appendChild(marketEl("p", "", item.permissions && item.permissions.length ? item.permissions.join(", ") : "No permissions declared."));
  if (item.dependencies && item.dependencies.length) {
    body.appendChild(marketEl("h3", "section-title", "Dependencies"));
    body.appendChild(marketEl("p", "", item.dependencies.join(", ")));
  }
  if (item.license) body.appendChild(marketEl("p", "muted", `License: ${item.license}`));

  const actions = marketEl("div", "form-actions");
  if (item.installed) {
    actions.appendChild(marketDetailButton("Uninstall", async () => {
      if (!window.confirm(`Remove ${item.name}? Generated project files are never deleted automatically.`)) return;
      const result = await api(`/api/marketplace/resources/${encodeURIComponent(item.id)}/uninstall`, { method: "POST", body: "{}" });
      if (!result.ok) return marketNote(result.data.error || "Uninstall failed.", "error");
      marketNote(`${item.name} removed.`);
      await loadMarketplace();
      $("marketDetailModal").classList.add("hidden");
    }));
    if (item.kind === "theme") actions.appendChild(marketDetailButton("Activate theme", () => void activateMarketTheme(item.id)));
  } else if (marketIsCompatible(item)) {
    actions.appendChild(marketDetailButton(item.kind === "template" ? "Generate project" : "Install", () => void installMarketResource(item)));
  } else {
    actions.appendChild(marketEl("span", "market-error", "This resource cannot be installed on this build."));
  }
  if (marketState.adminToken) {
    actions.appendChild(marketDetailButton(item.status === "suspended" ? "Resume" : "Suspend", async () => {
      const suspended = item.status !== "suspended";
      const reason = suspended ? window.prompt("Reason for suspension", "Local administrator action") : "";
      if (suspended && reason === null) return;
      const result = await api(`/api/marketplace/admin/resources/${encodeURIComponent(item.id)}/suspend`, { method: "POST", headers: { "x-saarthi-marketplace-admin": marketState.adminToken }, body: JSON.stringify({ suspended, reason: reason || "" }) });
      if (!result.ok) return marketNote(result.data.error || "Moderation failed.", "error");
      marketNote(suspended ? "Resource suspended." : "Resource resumed.");
      await loadMarketplace();
      void openMarketDetail(item.id);
    }));
  }
  body.appendChild(actions);

  const versions = await api(`/api/marketplace/resources/${encodeURIComponent(item.id)}/versions`);
  if (versions.ok && versions.data.items?.length) {
    body.appendChild(marketEl("h3", "section-title", "Versions"));
    const select = marketEl("select");
    versions.data.items.forEach((version) => {
      const option = marketEl("option", "", `${version.version} ${version.status === "published" ? "" : `(${version.status})`} ${version.notes || ""}`.trim());
      option.value = version.version;
      select.appendChild(option);
    });
    const row = marketEl("div", "form-row");
    row.appendChild(select);
    const controls = marketEl("div", "form-actions");
    if (item.installed) {
      controls.appendChild(marketDetailButton("Update to selected", () => void moveMarketVersion(item, select.value, false)));
      controls.appendChild(marketDetailButton("Rollback to selected", () => void moveMarketVersion(item, select.value, true)));
    }
    row.appendChild(controls);
    body.appendChild(row);
  }

  if (item.installed) {
    body.appendChild(marketEl("h3", "section-title", "Review this resource"));
    if (item.myReview) {
      body.appendChild(marketEl("p", "muted", "You already reviewed this resource. Saving again edits that review."));
    }
    const rating = marketEl("select");
    [5, 4, 3, 2, 1].forEach((value) => {
      const option = marketEl("option", "", `${value} star${value === 1 ? "" : "s"}`);
      option.value = String(value);
      if (item.myReview && Number(item.myReview.rating) === value) option.selected = true;
      rating.appendChild(option);
    });
    const title = marketEl("input");
    title.type = "text";
    title.placeholder = "Short title (optional)";
    title.value = item.myReview?.title || "";
    const text = marketEl("textarea");
    text.rows = 3;
    text.placeholder = "What worked, what did not, and what you verified.";
    text.value = item.myReview?.body || "";
    const reviewRow = marketEl("div", "form-row");
    reviewRow.append(rating, title);
    body.append(reviewRow, text);
    const reviewActions = marketEl("div", "form-actions");
    reviewActions.appendChild(marketDetailButton("Save review", async () => {
      const result = await api(`/api/marketplace/resources/${encodeURIComponent(item.id)}/reviews`, { method: "POST", body: JSON.stringify({ rating: Number(rating.value), title: title.value, body: text.value }) });
      if (!result.ok) return marketNote(result.data.error || "Review was not saved.", "error");
      marketNote("Review saved locally.");
      void openMarketDetail(item.id);
    }));
    reviewActions.appendChild(marketDetailButton("Report resource", async () => {
      const reason = window.prompt("Reason (for example: malicious, broken, misleading)", "broken");
      if (!reason) return;
      const details = window.prompt("Details for the administrator", "") || "";
      const result = await api(`/api/marketplace/resources/${encodeURIComponent(item.id)}/reports`, { method: "POST", body: JSON.stringify({ reason, details }) });
      if (!result.ok) return marketNote(result.data.error || "Report failed.", "error");
      marketNote("Report recorded for local administrator review.");
    }));
    body.appendChild(reviewActions);
  }

  if (item.reviews && item.reviews.length) {
    body.appendChild(marketEl("h3", "section-title", "Reviews"));
    item.reviews.forEach((review) => {
      const row = marketEl("div", "project-menu-item");
      const main = marketEl("span", "project-menu-main");
      main.appendChild(marketEl("strong", "", `${review.rating}/5 ${review.title || ""}`.trim()));
      main.appendChild(marketEl("small", "", `${review.verified ? "verified installation" : "unverified"} · ${review.body}`));
      if (review.publisherResponse) main.appendChild(marketEl("small", "muted", `Publisher: ${review.publisherResponse}`));
      row.appendChild(main);
      body.appendChild(row);
    });
  }
  $("marketDetailModal").classList.remove("hidden");
}

async function moveMarketVersion(item, version, rollback) {
  if (!version || !window.confirm(`${rollback ? "Roll back" : "Update"} ${item.name} to ${version}? The previous installed files are backed up first.`)) return;
  const path = rollback ? "rollback" : "update";
  let result = await api(`/api/marketplace/resources/${encodeURIComponent(item.id)}/${path}`, { method: "POST", body: JSON.stringify({ version }) });
  if (result.status === 409 && result.data.requiresApproval) {
    if (!window.confirm(`Permissions requested: ${(result.data.permissions || []).join(", ")}`)) return;
    result = await api(`/api/marketplace/resources/${encodeURIComponent(item.id)}/${path}`, { method: "POST", body: JSON.stringify({ version, approve: true }) });
  }
  if (!result.ok) {
    marketNote(result.data.error || "Version change failed.", "error");
    await loadMarketplace();
    return;
  }
  marketNote(`${item.name} is now ${version}.`);
  await loadMarketplace();
  void openMarketDetail(item.id);
}

function marketPublisherNote(text, tone) {
  const host = $("marketPublisherState");
  if (!host) return;
  host.textContent = text;
  host.className = tone === "error" ? "market-error" : "muted";
}

async function registerMarketPublisher() {
  const result = await api("/api/marketplace/publisher/register", { method: "POST", body: JSON.stringify({
    name: $("marketPubName").value,
    displayName: $("marketPubDisplay").value,
    bio: $("marketPubBio").value,
    website: $("marketPubWebsite").value,
  }) });
  if (!result.ok) return marketPublisherNote(result.data.error || "Registration failed.", "error");
  marketState.publisherToken = result.data.token || "";
  localStorage.setItem("sarthi-publisher-token", marketState.publisherToken);
  marketPublisherNote(`Publisher ${result.data.publisher.name} registered. This token is shown once and kept in this browser: ${result.data.token}`);
  await loadMarketSubmissions();
}

async function loadMarketSubmissions() {
  const host = $("marketSubmissions");
  if (!host || !marketState.publisherToken) return;
  const result = await api("/api/marketplace/publisher/submissions", { headers: { "x-saarthi-publisher-token": marketState.publisherToken } });
  host.replaceChildren();
  if (!result.ok) {
    host.appendChild(pageNote(result.data.error || "Could not read submissions."));
    return;
  }
  if (!result.data.items?.length) {
    host.appendChild(pageNote("No submissions yet."));
    return;
  }
  result.data.items.forEach((submission) => {
    const row = marketEl("div", "project-menu-item");
    const main = marketEl("span", "project-menu-main");
    const title = `${submission.name || submission.resourceId} ${submission.version}`;
    main.appendChild(marketEl("strong", "", title));
    main.appendChild(marketEl("small", "", `${submission.status}${submission.reviewNote ? ` · ${submission.reviewNote}` : ""}`));
    const warnings = submission.validation?.warnings || [];
    if (warnings.length) main.appendChild(marketEl("small", "muted", warnings.join(" ")));
    row.appendChild(main);
    const actions = marketEl("span", "project-menu-actions-row");
    actions.appendChild(marketEl("span", `badge ${submission.status === "approved" ? "on" : "compat"}`, submission.status));
    if (submission.status === "draft" || submission.status === "rejected") {
      actions.appendChild(rowButton("Submit for review", async () => {
        const response = await api(`/api/marketplace/submissions/${encodeURIComponent(submission.id)}/submit`, { method: "POST", headers: { "x-saarthi-publisher-token": marketState.publisherToken }, body: "{}" });
        marketSubmitNote(response.ok ? "Submitted for local administrator review." : (response.data.error || "Could not submit."), !response.ok);
        await loadMarketSubmissions();
        await loadMarketplace();
      }));
    }
    row.appendChild(actions);
    host.appendChild(row);
  });
}

function marketSubmitNote(text, isError) {
  const host = $("marketSubmitNote");
  if (!host) return;
  host.textContent = text || "";
  host.className = isError ? "market-error" : "muted";
}

async function submitMarketResource() {
  if (!marketState.publisherToken) return marketSubmitNote("Register a publisher first; submission requires its token.", true);
  let manifest = {};
  const raw = $("marketSubmitManifest").value.trim();
  if (raw) {
    try {
      manifest = JSON.parse(raw);
    } catch (error) {
      return marketSubmitNote(`Manifest is not valid JSON: ${error.message}`, true);
    }
  }
  const split = (value) => value.split(",").map((item) => item.trim()).filter(Boolean);
  const body = {
    id: $("marketSubmitId").value.trim(),
    kind: $("marketSubmitKind").value,
    name: $("marketSubmitName").value.trim(),
    summary: $("marketSubmitSummary").value.trim(),
    description: $("marketSubmitDescription").value.trim(),
    documentation: $("marketSubmitDocumentation").value.trim(),
    version: $("marketSubmitVersion").value.trim(),
    category: $("marketSubmitCategory").value.trim(),
    license: $("marketSubmitLicense").value.trim(),
    tags: split($("marketSubmitTags").value),
    permissions: split($("marketSubmitPermissions").value),
    minStudio: $("marketSubmitMin").value.trim(),
    platforms: split($("marketSubmitPlatforms").value),
    repository: $("marketSubmitRepository").value.trim(),
    source: $("marketSubmitSource").value.trim(),
    manifest,
    releaseNotes: $("marketSubmitNotes").value.trim(),
  };
  const result = await api("/api/marketplace/submissions", { method: "POST", headers: { "x-saarthi-publisher-token": marketState.publisherToken }, body: JSON.stringify(body) });
  if (!result.ok) {
    const errors = result.data.errors ? ` ${result.data.errors.join(" ")}` : "";
    return marketSubmitNote(`${result.data.error || "Submission failed."}${errors}`, true);
  }
  marketSubmitNote(`Draft ${result.data.submission.version} saved. Use Submit for review when it is ready. Warnings: ${(result.data.submission.validation.warnings || []).join(" ") || "none"}.`);
  await loadMarketSubmissions();
}

function marketAdminHeaders() {
  return { "x-saarthi-marketplace-admin": marketState.adminToken };
}

async function loadMarketAdmin() {
  if (!marketState.adminToken) {
    $("marketAdminNote").textContent = "Enter the administrator token configured on the server.";
    return;
  }
  const [queue, reports, audit] = await Promise.all([
    api("/api/marketplace/publisher/submissions", { headers: marketAdminHeaders() }),
    api("/api/marketplace/admin/reports", { headers: marketAdminHeaders() }),
    api("/api/marketplace/admin/audit", { headers: marketAdminHeaders() }),
  ]);
  if (!queue.ok) {
    $("marketAdminNote").textContent = queue.data.error || "Administrator request refused.";
    $("marketAdminNote").className = "market-error";
    return;
  }
  $("marketAdminNote").textContent = "Administrator token accepted for this tab.";
  $("marketAdminNote").className = "muted";
  renderMarketAdminQueue(queue.data.items || []);
  renderMarketAdminReports(reports.ok ? reports.data.items || [] : []);
  renderMarketAdminAudit(audit.ok ? audit.data.items || [] : []);
}

function renderMarketAdminQueue(items) {
  const host = $("marketAdminSubmissions");
  host.replaceChildren();
  if (!items.length) return host.appendChild(pageNote("No submissions."));
  items.forEach((submission) => {
    const row = marketEl("div", "project-menu-item");
    const main = marketEl("span", "project-menu-main");
    main.appendChild(marketEl("strong", "", `${submission.name || submission.resourceId} ${submission.version}`));
    main.appendChild(marketEl("small", "", `${submission.publisher} · ${submission.status}${submission.reviewNote ? ` · ${submission.reviewNote}` : ""}`));
    row.appendChild(main);
    const actions = marketEl("span", "project-menu-actions-row");
    if (submission.status === "pending_review") {
      actions.appendChild(rowButton("Approve", async () => {
        const note = window.prompt("Approval note (optional)", "") || "";
        const result = await api(`/api/marketplace/submissions/${encodeURIComponent(submission.id)}/approve`, { method: "POST", headers: marketAdminHeaders(), body: JSON.stringify({ note }) });
        $("marketAdminNote").textContent = result.ok ? "Approved and published." : (result.data.error || "Approval failed.");
        $("marketAdminNote").className = result.ok ? "muted" : "market-error";
        await loadMarketAdmin();
        await loadMarketplace();
      }));
      actions.appendChild(rowButton("Reject", async () => {
        const note = window.prompt("Reason for rejection (required)", "");
        if (!note) return;
        const result = await api(`/api/marketplace/submissions/${encodeURIComponent(submission.id)}/reject`, { method: "POST", headers: marketAdminHeaders(), body: JSON.stringify({ note }) });
        $("marketAdminNote").textContent = result.ok ? "Rejected with a note." : (result.data.error || "Rejection failed.");
        $("marketAdminNote").className = result.ok ? "muted" : "market-error";
        await loadMarketAdmin();
      }));
    }
    row.appendChild(actions);
    host.appendChild(row);
  });
}

function renderMarketAdminReports(items) {
  const host = $("marketAdminReports");
  host.replaceChildren();
  if (!items.length) return host.appendChild(pageNote("No reports."));
  items.forEach((report) => {
    const row = marketEl("div", "project-menu-item");
    const main = marketEl("span", "project-menu-main");
    main.appendChild(marketEl("strong", "", `${report.reason} · ${report.resourceName || report.resourceId}`));
    main.appendChild(marketEl("small", "", `${report.status} · ${report.details || "no details"}`));
    row.appendChild(main);
    const actions = marketEl("span", "project-menu-actions-row");
    if (report.status === "open") actions.appendChild(rowButton("Resolve", async () => {
      const result = await api(`/api/marketplace/admin/reports/${encodeURIComponent(report.id)}/resolve`, { method: "POST", headers: marketAdminHeaders(), body: "{}" });
      $("marketAdminNote").textContent = result.ok ? "Report resolved." : (result.data.error || "Could not resolve.");
      await loadMarketAdmin();
    }));
    row.appendChild(actions);
    host.appendChild(row);
  });
}

function renderMarketAdminAudit(items) {
  const host = $("marketAdminAudit");
  host.replaceChildren();
  if (!items.length) return host.appendChild(pageNote("No audit entries."));
  items.slice(0, 60).forEach((entry) => {
    const row = marketEl("div", "project-menu-item");
    const main = marketEl("span", "project-menu-main");
    main.appendChild(marketEl("strong", "", `${entry.action} · ${entry.actor}`));
    main.appendChild(marketEl("small", "", `${entry.resourceId || ""} ${entry.detail || ""}`.trim()));
    row.appendChild(main);
    host.appendChild(row);
  });
}

function setupMarketplace() {
  if (!$("marketplaceView")) return;
  $("marketRefresh").addEventListener("click", () => {
    marketState.query = $("marketSearch").value.trim();
    marketState.kind = $("marketKind").value;
    marketState.sort = $("marketSort").value;
    marketState.compatible = $("marketCompatible").checked;
    void loadMarketplace();
  });
  $("marketClear").addEventListener("click", () => {
    $("marketSearch").value = "";
    $("marketKind").value = "";
    $("marketSort").value = "recent";
    $("marketCompatible").checked = false;
    marketState.query = "";
    marketState.kind = "";
    marketState.sort = "recent";
    marketState.compatible = false;
    void loadMarketplace();
  });
  $("marketSearch").addEventListener("keydown", (event) => {
    if (event.key === "Enter") $("marketRefresh").click();
  });
  $("marketInstalledRefresh").addEventListener("click", () => void loadMarketplace());
  $("marketDetailClose").addEventListener("click", () => $("marketDetailModal").classList.add("hidden"));
  $("marketPubRegister").addEventListener("click", () => void registerMarketPublisher());
  $("marketSubmit").addEventListener("click", () => void submitMarketResource());
  $("marketAdminToken").value = marketState.adminToken;
  $("marketAdminToken").addEventListener("change", () => {
    marketState.adminToken = $("marketAdminToken").value.trim();
    if (typeof sessionStorage !== "undefined") sessionStorage.setItem("sarthi-marketplace-admin", marketState.adminToken);
  });
  $("marketAdminLoad").addEventListener("click", () => void loadMarketAdmin());
  $("marketAdminClear").addEventListener("click", () => {
    marketState.adminToken = "";
    $("marketAdminToken").value = "";
    if (typeof sessionStorage !== "undefined") sessionStorage.removeItem("sarthi-marketplace-admin");
    $("marketAdminNote").textContent = "Administrator token forgotten.";
  });
  $("marketThemeReset")?.addEventListener("click", () => void resetMarketTheme());
  marketPublisherNote(marketState.publisherToken ? "A publisher token is saved in this browser. Submissions are authorized by that token." : "No publisher token yet. Register a profile to publish.");
  // The catalogue loads when the Marketplace view opens (setView), not on
  // every startup for people who never leave chat.
  void loadCommunityTheme();
}

setupMarketplace();
