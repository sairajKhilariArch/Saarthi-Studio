import * as fs from "node:fs";
import * as path from "node:path";
import { startEmbeddedServer, normalizeBaseUrl } from "./src/lib";
import type { StudioConfig } from "./src/lib";

const rootDir = process.cwd();
const dataDir = path.join(rootDir, ".data");
const configFile = path.join(dataDir, "config.json");
const storeFile = path.join(dataDir, "store.json");
const workspaceRoot = process.env.WORKSPACE_ROOT
  ? path.resolve(process.env.WORKSPACE_ROOT)
  : path.join(rootDir, "workspace");
const uiDir = path.join(rootDir, "static");

fs.mkdirSync(dataDir, { recursive: true });
fs.mkdirSync(workspaceRoot, { recursive: true });

function defaultConfig(): StudioConfig {
  return {
    routerBaseUrl: normalizeBaseUrl(process.env.ROUTER_BASE_URL || "http://127.0.0.1:3001/v1"),
    apiKey: process.env.ROUTER_API_KEY || "",
    model: process.env.ROUTER_MODEL || "auto",
    contextBudgetTokens: 6000,
    historyMessages: 6,
    sendWorkspaceOutline: true,
    thinkingLevel: "",
    privacyExclusions: [],
    runTokenBudget: 0,
    maxConcurrentRuns: 2,
    adaptiveRouting: false,
    cheapModel: "",
    strongModel: "",
    openaiBaseUrl: "https://api.openai.com/v1",
    openaiApiKey: process.env.OPENAI_API_KEY || "",
    searchProvider: "",
    searchApiKey: process.env.SEARCH_API_KEY || "",
    runThinkingLevel: "",
    agentModel: "",
    fallbackModels: [],
    dailyBudgetUsd: 0,
    commandPresets: [],
    languageServers: [],
    notifications: {
      desktop_alerts: false,
      sound_on_complete: false,
      stream_errors: true,
      workflow_notices: true,
    },
    account: {
      display_name: "Workspace User",
      handle: "",
      email: "",
      role: "Developer",
    },
    terminalShell: "",
    terminalCwd: "",
  };
}

function loadConfig(): StudioConfig {
  const base = defaultConfig();
  try {
    const raw = JSON.parse(fs.readFileSync(configFile, "utf8")) as Partial<StudioConfig>;
    return { ...base, ...raw };
  } catch {
    return base;
  }
}

let currentConfig: StudioConfig = loadConfig();

function saveConfig(next: StudioConfig): StudioConfig {
  currentConfig = next;
  try {
    fs.mkdirSync(path.dirname(configFile), { recursive: true });
    const temp = `${configFile}.tmp`;
    fs.writeFileSync(temp, JSON.stringify(next, null, 2), { mode: 0o600 });
    fs.renameSync(temp, configFile);
  } catch (err) {
    console.warn("Could not persist config:", (err as Error).message);
  }
  return currentConfig;
}

function clamp(value: unknown, min: number, max: number, fallback: number): number {
  const n = Number(value);
  if (!Number.isFinite(n)) return fallback;
  return Math.min(max, Math.max(min, Math.round(n)));
}

function updateConfig(patch: Record<string, unknown>): StudioConfig {
  const next: StudioConfig = { ...currentConfig };
  if (typeof patch.base_url === "string") next.routerBaseUrl = normalizeBaseUrl(patch.base_url);
  if (typeof patch.model === "string") next.model = patch.model.trim() || "auto";
  if (typeof patch.api_key === "string" && patch.api_key.trim()) next.apiKey = patch.api_key.trim();
  if (patch.context_budget_tokens !== undefined) {
    next.contextBudgetTokens = clamp(patch.context_budget_tokens, 1000, 32000, next.contextBudgetTokens);
  }
  if (patch.history_messages !== undefined) {
    next.historyMessages = clamp(patch.history_messages, 2, 24, next.historyMessages);
  }
  if (typeof patch.send_workspace_outline === "boolean") {
    next.sendWorkspaceOutline = patch.send_workspace_outline;
  }
  if (Array.isArray(patch.privacy_exclusions)) {
    next.privacyExclusions = patch.privacy_exclusions.map((v) => String(v).trim()).filter(Boolean);
  }
  if (typeof patch.thinking_level === "string") next.thinkingLevel = patch.thinking_level.trim();
  if (typeof patch.run_thinking_level === "string") next.runThinkingLevel = patch.run_thinking_level.trim();
  if (typeof patch.agent_model === "string") next.agentModel = patch.agent_model.trim();
  if (Array.isArray(patch.fallback_models)) {
    next.fallbackModels = patch.fallback_models.map((v) => String(v).trim()).filter(Boolean);
  }
  if (patch.daily_budget_usd !== undefined) next.dailyBudgetUsd = Math.max(0, Number(patch.daily_budget_usd) || 0);
  if (patch.max_concurrent_runs !== undefined) {
    next.maxConcurrentRuns = clamp(patch.max_concurrent_runs, 1, 4, next.maxConcurrentRuns || 2);
  }
  if (patch.run_token_budget !== undefined) {
    next.runTokenBudget = Math.max(0, Number(patch.run_token_budget) || 0);
  }
  if (typeof patch.adaptive_routing === "boolean") next.adaptiveRouting = patch.adaptive_routing;
  if (typeof patch.cheap_model === "string") next.cheapModel = patch.cheap_model.trim();
  if (typeof patch.strong_model === "string") next.strongModel = patch.strong_model.trim();
  if (typeof patch.openai_base_url === "string") next.openaiBaseUrl = patch.openai_base_url.trim() || "https://api.openai.com/v1";
  if (typeof patch.openai_api_key === "string" && patch.openai_api_key.trim()) {
    next.openaiApiKey = patch.openai_api_key.trim();
  }
  if (typeof patch.search_provider === "string") next.searchProvider = patch.search_provider.trim();
  if (typeof patch.search_api_key === "string" && patch.search_api_key.trim()) {
    next.searchApiKey = patch.search_api_key.trim();
  }
  if (Array.isArray(patch.command_presets)) next.commandPresets = patch.command_presets;
  if (Array.isArray(patch.language_servers)) next.languageServers = patch.language_servers;
  if (patch.notifications && typeof patch.notifications === "object" && !Array.isArray(patch.notifications)) {
    const n = patch.notifications as Record<string, unknown>;
    next.notifications = {
      desktop_alerts: Boolean(n.desktop_alerts),
      sound_on_complete: Boolean(n.sound_on_complete),
      stream_errors: n.stream_errors !== false,
      workflow_notices: n.workflow_notices !== false,
    };
  }
  if (patch.account && typeof patch.account === "object" && !Array.isArray(patch.account)) {
    const a = patch.account as Record<string, unknown>;
    next.account = {
      display_name: String(a.display_name || "Workspace User").trim().slice(0, 80),
      handle: String(a.handle || "").trim().slice(0, 60),
      email: String(a.email || "").trim().slice(0, 120),
      role: String(a.role || "Developer").trim().slice(0, 60),
    };
  }
  if (typeof patch.terminal_shell === "string") next.terminalShell = patch.terminal_shell.trim();
  if (typeof patch.terminal_cwd === "string") next.terminalCwd = patch.terminal_cwd.trim();
  return saveConfig(next);
}

function forgetConfigKey(field: string): StudioConfig {
  const next: StudioConfig = { ...currentConfig };
  if (field === "api_key") next.apiKey = "";
  else if (field === "openai_api_key") next.openaiApiKey = "";
  else if (field === "search_api_key") next.searchApiKey = "";
  return saveConfig(next);
}

const port = Number(process.env.PORT) || 3000;
const host = process.env.HOST || "0.0.0.0";

const instance = await startEmbeddedServer({
  uiDir,
  storeFile,
  workspaceRoot,
  host,
  port,
  routerPort: Number(process.env.ROUTER_PORT) || 3001,
  getConfig: () => currentConfig,
  updateConfig,
  forgetConfigKey,
  log: (msg) => console.log(`[sarthi-studio] ${msg}`),
});

console.log(`Sarthi Studio server listening on http://${host}:${instance.port}`);

const shutdown = async () => {
  await instance.close();
  process.exit(0);
};

process.on("SIGINT", () => void shutdown());
process.on("SIGTERM", () => void shutdown());
