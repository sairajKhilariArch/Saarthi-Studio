"use strict";

/* Sarthi Studio — centralized workspace state.
 *
 * The runtime state objects in app.js/ide.js remain the live view models. This
 * manager is the single persistence and restoration boundary for the fields
 * that make up a workspace: activity, project, conversation, open tabs, the
 * selected artifact, panel visibility and appearance.
 *
 * It deliberately owns no DOM and has no event listeners, so it cannot compete
 * with the application's existing handlers. Callers write through `set` after
 * they change their view model; the manager persists only real changes and
 * emits one event for listeners that need to observe them.
 */
(() => {
  const KEY = "saarthi-workspace-v1";
  const VERSION = 1;

  const DEFAULTS = Object.freeze({
    version: VERSION,
    activity: "home",
    projectId: null,
    conversationId: null,
    workspacePath: null,
    openTabs: ["chat"],
    activeTab: "chat",
    selectedArtifact: null,
    panels: { left: true, right: true, bottom: false },
    theme: null,
    accent: null,
    sidebar: "threads",
  });

  function clone(value) {
    return JSON.parse(JSON.stringify(value));
  }

  function readJson(key) {
    try {
      const raw = localStorage.getItem(key);
      return raw ? JSON.parse(raw) : null;
    } catch {
      return null;
    }
  }

  function readString(key) {
    try {
      return localStorage.getItem(key);
    } catch {
      return null;
    }
  }

  function legacyPanels() {
    const stored = readJson("freeai-panel-show");
    return stored && typeof stored === "object" ? stored : {};
  }

  function normalizeTab(key) {
    const text = String(key || "");
    return text.startsWith("file:") || text === "chat" ? text : "";
  }

  function normalize(input) {
    const next = Object.assign({}, DEFAULTS, input && typeof input === "object" ? input : {});
    next.version = VERSION;
    next.activity = [
      "home", "chats", "projects", "artifacts", "integrations", "settings",
      "explorer", "search", "scm", "run", "agents", "missions", "skills",
      "plugins", "local", "usage",
    ].includes(next.activity)
      ? next.activity
      : DEFAULTS.activity;
    next.openTabs = Array.isArray(next.openTabs)
      ? [...new Set(next.openTabs.map(normalizeTab).filter(Boolean))]
      : ["chat"];
    if (!next.openTabs.includes("chat")) next.openTabs.unshift("chat");
    next.activeTab = normalizeTab(next.activeTab) || "chat";
    if (!next.openTabs.includes(next.activeTab)) next.activeTab = "chat";
    next.selectedArtifact = next.selectedArtifact ? String(next.selectedArtifact) : null;
    next.projectId = next.projectId ? String(next.projectId) : null;
    next.conversationId = next.conversationId ? String(next.conversationId) : null;
    next.workspacePath = next.workspacePath ? String(next.workspacePath) : null;
    next.sidebar = typeof next.sidebar === "string" && next.sidebar ? next.sidebar : "threads";
    next.theme = next.theme === "light" || next.theme === "dark" ? next.theme : null;
    next.accent = next.accent ? String(next.accent) : null;
    next.panels = Object.assign({}, DEFAULTS.panels, next.panels && typeof next.panels === "object" ? next.panels : {});
    next.panels = {
      left: Boolean(next.panels.left),
      right: Boolean(next.panels.right),
      bottom: Boolean(next.panels.bottom),
    };
    return next;
  }

  function initial() {
    const stored = readJson(KEY);
    if (stored && typeof stored === "object") return normalize(stored);
    // First run under this manager: adopt the preferences older versions saved,
    // so opening the unified shell does not visibly reset the user's layout.
    const panels = legacyPanels();
    return normalize({
      panels: {
        left: panels.left !== false,
        right: panels.right !== false,
        bottom: panels.bottom === true,
      },
      theme: readString("freeai-theme"),
      accent: readString("freeai-accent") || null,
      conversationId: readString("freeai-current-thread") || null,
    });
  }

  let current = initial();
  let writeScheduled = false;
  const listeners = new Set();

  function persistNow() {
    writeScheduled = false;
    try {
      localStorage.setItem(KEY, JSON.stringify(current));
    } catch {
      /* private mode: state still works for this page */
    }
    // Keep the legacy keys readable for code paths that predate this manager.
    try {
      if (current.theme) localStorage.setItem("freeai-theme", current.theme);
      if (current.accent) localStorage.setItem("freeai-accent", current.accent);
      else localStorage.removeItem("freeai-accent");
      localStorage.setItem("freeai-panel-show", JSON.stringify(current.panels));
      if (current.conversationId) localStorage.setItem("freeai-current-thread", current.conversationId);
      else localStorage.removeItem("freeai-current-thread");
    } catch {
      /* private mode */
    }
  }

  function schedulePersist() {
    if (writeScheduled) return;
    writeScheduled = true;
    if (typeof queueMicrotask === "function") queueMicrotask(persistNow);
    else setTimeout(persistNow, 0);
  }

  function same(a, b) {
    return JSON.stringify(a) === JSON.stringify(b);
  }

  function set(patch, options = {}) {
    if (!patch || typeof patch !== "object") return get();
    const next = normalize(Object.assign({}, current, patch));
    if (same(next, current)) return get();
    current = next;
    if (options.persist !== false) schedulePersist();
    const event = { state: get(), changed: Object.keys(patch) };
    listeners.forEach((listener) => {
      try {
        listener(event);
      } catch (error) {
        // A failing observer must not make a navigation write fail.
        console.error("Workspace state listener failed", error);
      }
    });
    if (typeof window !== "undefined" && typeof window.dispatchEvent === "function") {
      window.dispatchEvent(new CustomEvent("saarthi:workspace-state", { detail: event }));
    }
    return get();
  }

  function get() {
    return clone(current);
  }

  function subscribe(listener) {
    if (typeof listener !== "function") return () => {};
    listeners.add(listener);
    return () => listeners.delete(listener);
  }

  function reset() {
    current = normalize(DEFAULTS);
    schedulePersist();
    return get();
  }

  // `initial` is the snapshot from before app.js starts its own initialization.
  // The shell uses it to restore activity and file tabs after the app's chat
  // load, which legitimately writes its transient defaults in the meantime.
  window.SaarthiWorkspace = { get, set, subscribe, reset, key: KEY, initial: get(), defaults: clone(DEFAULTS) };
})();
