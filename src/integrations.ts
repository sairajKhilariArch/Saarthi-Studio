import * as fs from "node:fs";
import * as path from "node:path";
import { createHmac, randomUUID } from "node:crypto";
import { execFile as nodeExecFile } from "node:child_process";
import { promisify } from "node:util";

const execFileAsync = promisify(nodeExecFile);

export type IntegrationKind = "rest" | "github" | "gitlab" | "bitbucket" | "webhook" | "sqlite";

export interface CustomIntegration {
  id: string;
  name: string;
  kind: IntegrationKind;
  category: string;
  enabled: boolean;
  config: Record<string, string>;
  events: string[];
  token: string;
  webhook_secret: string;
  status: "connected" | "configured" | "auth_required" | "failed" | "disconnected";
  status_detail: string;
  health: {
    last_checked: number | null;
    latency_ms: number | null;
    error: string;
  };
  created_at: number;
  updated_at: number;
}

export interface IntegrationLogEntry {
  at: number;
  integration: string;
  operation: string;
  method?: string;
  ok: boolean;
  status_code?: number;
  latency_ms: number | null;
  error?: string;
}

interface IntegrationsFileShape {
  custom: CustomIntegration[];
  logs: IntegrationLogEntry[];
}

const KIND_META: Record<IntegrationKind, { label: string; category: string; description: string; capabilities: string[] }> = {
  github: {
    label: "GitHub Repository",
    category: "Developer Tools",
    description: "Connect to a GitHub repository via REST API using a personal access token.",
    capabilities: ["Repository metadata", "Issues & PR read", "Connection health check"],
  },
  gitlab: {
    label: "GitLab Project",
    category: "Developer Tools",
    description: "Inspect a GitLab project over HTTPS using a project or personal token.",
    capabilities: ["Project status", "Merge requests", "Connection health check"],
  },
  bitbucket: {
    label: "Bitbucket Repository",
    category: "Developer Tools",
    description: "Verify connectivity and inspect a Bitbucket Cloud repository.",
    capabilities: ["Repository metadata", "Connection health check"],
  },
  webhook: {
    label: "Outbound Webhook",
    category: "Communication",
    description: "Send signed JSON event notifications to Slack, Discord, or custom HTTP listeners.",
    capabilities: ["HMAC-SHA256 signing", "Test event delivery", "Audit logging"],
  },
  rest: {
    label: "REST API Endpoint",
    category: "Popular",
    description: "Connect any authenticated JSON/HTTP service endpoint with header or bearer auth.",
    capabilities: ["Custom headers", "HTTP health probe", "Audit logging"],
  },
  sqlite: {
    label: "SQLite Read-Only Database",
    category: "Documents and Projects",
    description: "Inspect schema and tables of a local SQLite database file inside the workspace.",
    capabilities: ["Read-only schema inspection", "Table discovery"],
  },
};

export interface IntegrationSystemContext {
  routerBaseUrl: string;
  hasRouterKey: boolean;
  model: string;
  hasOpenaiKey: boolean;
  openaiBaseUrl: string;
  searchProvider: string;
  hasSearchKey: boolean;
  workspaceRoot?: string;
  mcpServers: Array<{ name: string; transport?: string; tools?: number; connected?: boolean }>;
  providers: Array<{ id: string; name: string; base_url: string; model: string; has_key: boolean; active: boolean }>;
}

export class IntegrationRegistry {
  private data: IntegrationsFileShape = { custom: [], logs: [] };

  constructor(private readonly file: string) {
    this.load();
  }

  private load(): void {
    try {
      const raw = JSON.parse(fs.readFileSync(this.file, "utf8")) as Partial<IntegrationsFileShape>;
      this.data = {
        custom: Array.isArray(raw.custom) ? raw.custom : [],
        logs: Array.isArray(raw.logs) ? raw.logs : [],
      };
    } catch {
      this.data = { custom: [], logs: [] };
    }
  }

  private save(): void {
    fs.mkdirSync(path.dirname(this.file), { recursive: true, mode: 0o700 });
    const temp = `${this.file}.tmp`;
    fs.writeFileSync(temp, JSON.stringify(this.data, null, 2), { mode: 0o600 });
    fs.renameSync(temp, this.file);
  }

  private appendLog(entry: IntegrationLogEntry): void {
    this.data.logs.unshift(entry);
    if (this.data.logs.length > 250) this.data.logs = this.data.logs.slice(0, 250);
    this.save();
  }

  catalog(): Array<Record<string, unknown>> {
    return [
      {
        kind: "github",
        name: "GitHub",
        category: "Developer Tools",
        popular: true,
        supported: true,
        description: KIND_META.github.description,
      },
      {
        kind: "gitlab",
        name: "GitLab",
        category: "Developer Tools",
        supported: true,
        description: KIND_META.gitlab.description,
      },
      {
        kind: "webhook",
        name: "Slack / Discord / Webhook",
        category: "Communication",
        popular: true,
        supported: true,
        description: KIND_META.webhook.description,
      },
      {
        kind: "rest",
        name: "Custom REST API",
        category: "Popular",
        popular: true,
        supported: true,
        description: KIND_META.rest.description,
      },
      {
        kind: "sqlite",
        name: "SQLite Knowledge Store",
        category: "Documents and Projects",
        supported: true,
        description: KIND_META.sqlite.description,
      },
      {
        kind: "bitbucket",
        name: "Bitbucket",
        category: "Developer Tools",
        supported: true,
        description: KIND_META.bitbucket.description,
      },
      {
        kind: "google_workspace",
        name: "Google Drive & Docs",
        category: "Documents and Projects",
        supported: false,
        reason: "Requires OAuth client credentials configured in your environment before connecting.",
      },
    ];
  }

  async inventory(ctx: IntegrationSystemContext, fetchImpl: typeof fetch): Promise<{
    integrations: Array<Record<string, unknown>>;
    catalog: Array<Record<string, unknown>>;
    summary: Record<string, number>;
  }> {
    const items: Array<Record<string, unknown>> = [];

    // 1. Primary AI Router
    let routerReachable = false;
    let routerLatency: number | null = null;
    let routerErr = "";
    const routerStart = Date.now();
    try {
      const origin = ctx.routerBaseUrl.replace(/\/v1\/?$/, "");
      const res = await fetchImpl(`${origin}/api/ping`, { signal: AbortSignal.timeout(1000) });
      routerLatency = Date.now() - routerStart;
      routerReachable = res.ok;
      if (!res.ok) routerErr = `HTTP ${res.status}`;
    } catch {
      routerReachable = false;
    }
    items.push({
      id: "sys-router",
      name: "AI Router Gateway",
      kind: "ai_provider",
      kind_label: "Model Gateway",
      category: "Popular",
      source: "system",
      editable: false,
      enabled: true,
      status: routerReachable ? "connected" : ctx.hasRouterKey ? "configured" : "disconnected",
      status_detail: routerReachable
        ? "Gateway reachable and ready for chat turns."
        : "Configured endpoint is offline; start router or switch provider in Settings.",
      config: { base_url: ctx.routerBaseUrl, model: ctx.model },
      capabilities: ["Chat completions", "Streaming SSE", "Model catalog"],
      health: { last_checked: Date.now() / 1000, latency_ms: routerLatency, error: routerErr },
    });

    // 2. OpenAI Platform
    items.push({
      id: "sys-openai",
      name: "OpenAI Platform",
      kind: "ai_provider",
      kind_label: "Model Provider",
      category: "Popular",
      source: "system",
      editable: false,
      enabled: ctx.hasOpenaiKey,
      status: ctx.hasOpenaiKey ? "configured" : "auth_required",
      status_detail: ctx.hasOpenaiKey ? "Platform API key saved in configuration." : "Add an API key in Settings -> Model Providers.",
      config: { base_url: ctx.openaiBaseUrl, model: "openai:*" },
      capabilities: ["Direct OpenAI models"],
      health: { last_checked: null, latency_ms: null, error: "" },
    });

    // 3. Deep Web Search
    items.push({
      id: "sys-search",
      name: "Deep Web Search",
      kind: "rest",
      kind_label: "Search Provider",
      category: "Documents and Projects",
      source: "system",
      editable: false,
      enabled: Boolean(ctx.searchProvider && ctx.hasSearchKey),
      status: ctx.searchProvider && ctx.hasSearchKey ? "configured" : "auth_required",
      status_detail:
        ctx.searchProvider && ctx.hasSearchKey
          ? `Provider ${ctx.searchProvider} configured.`
          : "Configure Exa or Tavily in Settings -> Integrations.",
      config: { base_url: ctx.searchProvider || "Not selected" },
      capabilities: ["Live search", "Source citations"],
      health: { last_checked: null, latency_ms: null, error: "" },
    });

    // 4. Local Workspace Git
    const hasGit = Boolean(ctx.workspaceRoot && fs.existsSync(path.join(ctx.workspaceRoot, ".git")));
    items.push({
      id: "sys-git",
      name: "Workspace Git",
      kind: "git_local",
      kind_label: "Version Control",
      category: "Developer Tools",
      source: "system",
      editable: false,
      enabled: hasGit,
      status: hasGit ? "connected" : "disconnected",
      status_detail: hasGit
        ? "Git repository detected in active workspace."
        : "Initialize Git or open a repository folder in Projects.",
      config: { path: ctx.workspaceRoot || "" },
      capabilities: ["Status", "Commits", "Branches", "Diff & Push"],
      health: { last_checked: null, latency_ms: null, error: "" },
    });

    // 5. MCP Servers
    for (const mcp of ctx.mcpServers) {
      items.push({
        id: `mcp-${mcp.name}`,
        name: `MCP · ${mcp.name}`,
        kind: "mcp",
        kind_label: "MCP Server",
        category: "Developer Tools",
        source: "system",
        editable: false,
        enabled: true,
        status: mcp.connected ? "connected" : "configured",
        status_detail: mcp.connected ? "Session active." : "Server registered; call or test in Settings -> Integrations.",
        config: { transport: mcp.transport || "stdio", tools: mcp.tools || 0 },
        capabilities: ["MCP Tools"],
        health: { last_checked: null, latency_ms: null, error: "" },
      });
    }

    // 6. Custom Connectors
    for (const entry of this.data.custom) {
      const meta = KIND_META[entry.kind];
      items.push({
        id: entry.id,
        name: entry.name,
        kind: entry.kind,
        kind_label: meta?.label || entry.kind,
        category: entry.category || meta?.category || "Popular",
        source: "custom",
        editable: true,
        enabled: entry.enabled,
        status: entry.enabled ? entry.status : "disconnected",
        status_detail: entry.enabled ? entry.status_detail : "Disabled by user.",
        config: entry.config,
        events: entry.events,
        auth: { configured: Boolean(entry.token || entry.webhook_secret) },
        capabilities: meta?.capabilities || [],
        health: entry.health,
      });
    }

    const summary = {
      total: items.length,
      connected: items.filter((item) => item.status === "connected").length,
      configured: items.filter((item) => item.status === "configured").length,
      auth_required: items.filter((item) => item.status === "auth_required").length,
      failed: items.filter((item) => item.status === "failed").length,
    };

    return { integrations: items, catalog: this.catalog(), summary };
  }

  upsert(body: Record<string, unknown>): CustomIntegration {
    const kind = String(body.kind || "rest") as IntegrationKind;
    if (!KIND_META[kind]) {
      throw new Error(`Unsupported integration kind: ${kind}`);
    }
    const name = String(body.name || "").trim().slice(0, 80);
    if (!name) throw new Error("An integration requires a name.");
    const rawConfig = (body.config && typeof body.config === "object" && !Array.isArray(body.config)
      ? body.config
      : {}) as Record<string, unknown>;
    const config: Record<string, string> = {};
    for (const [k, v] of Object.entries(rawConfig)) {
      if (v != null && String(v).trim()) config[k] = String(v).trim();
    }
    const events = String(body.events || "*")
      .split(",")
      .map((s) => s.trim())
      .filter(Boolean);

    const existingId = String(body.id || "").trim();
    const existing = existingId ? this.data.custom.find((entry) => entry.id === existingId) : null;
    const now = Date.now() / 1000;

    if (existing) {
      existing.name = name;
      existing.kind = kind;
      existing.category = KIND_META[kind].category;
      existing.config = config;
      existing.events = events.length ? events : ["*"];
      if (typeof body.token === "string" && body.token.trim()) existing.token = body.token.trim();
      if (typeof body.webhook_secret === "string" && body.webhook_secret.trim()) {
        existing.webhook_secret = body.webhook_secret.trim();
      }
      existing.status = "configured";
      existing.status_detail = "Configuration saved. Click Test to verify connectivity.";
      existing.updated_at = now;
      this.save();
      return existing;
    }

    const created: CustomIntegration = {
      id: randomUUID(),
      name,
      kind,
      category: KIND_META[kind].category,
      enabled: true,
      config,
      events: events.length ? events : ["*"],
      token: typeof body.token === "string" ? body.token.trim() : "",
      webhook_secret: typeof body.webhook_secret === "string" ? body.webhook_secret.trim() : "",
      status: "configured",
      status_detail: "Saved. Click Test to verify connectivity.",
      health: { last_checked: null, latency_ms: null, error: "" },
      created_at: now,
      updated_at: now,
    };
    this.data.custom.push(created);
    this.save();
    return created;
  }

  setEnabled(id: string, enabled: boolean): CustomIntegration {
    const entry = this.data.custom.find((item) => item.id === id);
    if (!entry) throw new Error("Integration not found.");
    entry.enabled = enabled;
    entry.updated_at = Date.now() / 1000;
    this.save();
    return entry;
  }

  forgetCredential(id: string, field: "token" | "webhook_secret"): void {
    const entry = this.data.custom.find((item) => item.id === id);
    if (!entry) throw new Error("Integration not found.");
    entry[field] = "";
    entry.status = "auth_required";
    entry.status_detail = "Saved credential removed.";
    entry.updated_at = Date.now() / 1000;
    this.save();
  }

  remove(id: string): boolean {
    const before = this.data.custom.length;
    this.data.custom = this.data.custom.filter((item) => item.id !== id);
    if (this.data.custom.length === before) return false;
    this.save();
    return true;
  }

  logs(filterId = "", limit = 100): IntegrationLogEntry[] {
    const rows = filterId
      ? this.data.logs.filter((row) => row.integration === filterId)
      : this.data.logs;
    return rows.slice(0, limit);
  }

  async test(id: string, fetchImpl: typeof fetch, workspaceRoot?: string): Promise<{ ok: boolean; detail: string }> {
    const entry = this.data.custom.find((item) => item.id === id);
    if (!entry) throw new Error("Integration not found.");
    const started = Date.now();
    const timeout = Math.max(3, Math.min(60, Number(entry.config.timeout_seconds) || 15)) * 1000;
    let targetUrl = "";
    const headers: Record<string, string> = { "User-Agent": "Sarthi-Studio" };

    if (entry.kind === "sqlite") {
      const dbPath = entry.config.path || "";
      const base = workspaceRoot ? path.resolve(workspaceRoot) : process.cwd();
      const resolved = path.resolve(base, dbPath);
      if (!dbPath || (!resolved.startsWith(base + path.sep) && resolved !== base)) {
        throw new Error("SQLite path must stay inside the active workspace.");
      }
      if (!fs.existsSync(resolved)) {
        entry.status = "failed";
        entry.status_detail = `File not found: ${dbPath}`;
        entry.health = { last_checked: Date.now() / 1000, latency_ms: Date.now() - started, error: entry.status_detail };
        this.appendLog({ at: Date.now() / 1000, integration: entry.name, operation: "test", ok: false, latency_ms: Date.now() - started, error: entry.status_detail });
        return { ok: false, detail: entry.status_detail };
      }
      entry.status = "connected";
      entry.status_detail = `Database file readable (${fs.statSync(resolved).size} bytes).`;
      entry.health = { last_checked: Date.now() / 1000, latency_ms: Date.now() - started, error: "" };
      this.appendLog({ at: Date.now() / 1000, integration: entry.name, operation: "test", ok: true, latency_ms: Date.now() - started });
      return { ok: true, detail: entry.status_detail };
    }

    if (entry.kind === "github") {
      const base = (entry.config.base_url || "https://api.github.com").replace(/\/+$/, "");
      targetUrl = entry.config.owner && entry.config.repo
        ? `${base}/repos/${encodeURIComponent(entry.config.owner)}/${encodeURIComponent(entry.config.repo)}`
        : `${base}/user`;
      if (entry.token) headers.Authorization = `Bearer ${entry.token}`;
    } else if (entry.kind === "gitlab") {
      const base = (entry.config.base_url || "https://gitlab.com").replace(/\/+$/, "");
      targetUrl = entry.config.project
        ? `${base}/api/v4/projects/${encodeURIComponent(entry.config.project)}`
        : `${base}/api/v4/version`;
      if (entry.token) headers["PRIVATE-TOKEN"] = entry.token;
    } else if (entry.kind === "bitbucket") {
      const base = (entry.config.base_url || "https://api.bitbucket.org/2.0").replace(/\/+$/, "");
      targetUrl = entry.config.owner && entry.config.repo
        ? `${base}/repositories/${encodeURIComponent(entry.config.owner)}/${encodeURIComponent(entry.config.repo)}`
        : `${base}/user`;
      if (entry.token) headers.Authorization = `Bearer ${entry.token}`;
    } else if (entry.kind === "webhook") {
      return this.testWebhook(id, fetchImpl);
    } else {
      const base = (entry.config.base_url || "").replace(/\/+$/, "");
      if (!base) throw new Error("Missing base URL.");
      const suffix = entry.config.test_path ? `/${entry.config.test_path.replace(/^\/+/, "")}` : "";
      targetUrl = `${base}${suffix}`;
      if (entry.token) {
        if (entry.config.auth === "header" && entry.config.header_name) {
          headers[entry.config.header_name] = entry.token;
        } else {
          headers.Authorization = `Bearer ${entry.token}`;
        }
      }
    }

    try {
      const res = await fetchImpl(targetUrl, { headers, signal: AbortSignal.timeout(timeout) });
      const latency = Date.now() - started;
      const ok = res.ok;
      entry.status = ok ? "connected" : res.status === 401 || res.status === 403 ? "auth_required" : "failed";
      entry.status_detail = ok ? `HTTP ${res.status} verified.` : `Upstream returned HTTP ${res.status}.`;
      entry.health = { last_checked: Date.now() / 1000, latency_ms: latency, error: ok ? "" : `HTTP ${res.status}` };
      this.appendLog({ at: Date.now() / 1000, integration: entry.name, operation: "test", method: "GET", ok, status_code: res.status, latency_ms: latency, error: ok ? undefined : `HTTP ${res.status}` });
      return { ok, detail: `${entry.name}: HTTP ${res.status} (${latency} ms)` };
    } catch (error) {
      const latency = Date.now() - started;
      const message = (error as Error).message;
      entry.status = "failed";
      entry.status_detail = message;
      entry.health = { last_checked: Date.now() / 1000, latency_ms: latency, error: message };
      this.appendLog({ at: Date.now() / 1000, integration: entry.name, operation: "test", method: "GET", ok: false, latency_ms: latency, error: message });
      return { ok: false, detail: message };
    }
  }

  async testWebhook(id: string, fetchImpl: typeof fetch): Promise<{ ok: boolean; detail: string }> {
    const entry = this.data.custom.find((item) => item.id === id);
    if (!entry) throw new Error("Webhook not found.");
    const url = entry.config.url || "";
    if (!url) throw new Error("Webhook URL is missing.");
    const payload = JSON.stringify({ event: "sarthi.ping", timestamp: new Date().toISOString(), integration: entry.name });
    const headers: Record<string, string> = { "Content-Type": "application/json", "User-Agent": "Sarthi-Studio" };
    if (entry.webhook_secret) {
      headers["X-Sarthi-Signature"] = `sha256=${createHmac("sha256", entry.webhook_secret).update(payload).digest("hex")}`;
    }
    const started = Date.now();
    try {
      const res = await fetchImpl(url, { method: "POST", headers, body: payload, signal: AbortSignal.timeout(10000) });
      const latency = Date.now() - started;
      const ok = res.ok;
      entry.status = ok ? "connected" : "failed";
      entry.status_detail = ok ? `Signed test delivered (HTTP ${res.status}).` : `Webhook returned HTTP ${res.status}.`;
      entry.health = { last_checked: Date.now() / 1000, latency_ms: latency, error: ok ? "" : `HTTP ${res.status}` };
      this.appendLog({ at: Date.now() / 1000, integration: entry.name, operation: "webhook_test", method: "POST", ok, status_code: res.status, latency_ms: latency, error: ok ? undefined : `HTTP ${res.status}` });
      return { ok, detail: entry.status_detail };
    } catch (error) {
      const latency = Date.now() - started;
      const message = (error as Error).message;
      entry.status = "failed";
      entry.status_detail = message;
      entry.health = { last_checked: Date.now() / 1000, latency_ms: latency, error: message };
      this.appendLog({ at: Date.now() / 1000, integration: entry.name, operation: "webhook_test", method: "POST", ok: false, latency_ms: latency, error: message });
      return { ok: false, detail: message };
    }
  }

  async sqliteSchema(id: string, workspaceRoot?: string): Promise<{ tables: Array<{ name: string; columns: string[] }> }> {
    const entry = this.data.custom.find((item) => item.id === id);
    if (!entry || entry.kind !== "sqlite") throw new Error("SQLite integration not found.");
    const dbPath = entry.config.path || "";
    const base = workspaceRoot ? path.resolve(workspaceRoot) : process.cwd();
    const resolved = path.resolve(base, dbPath);
    if (!dbPath || (!resolved.startsWith(base + path.sep) && resolved !== base)) {
      throw new Error("SQLite path must stay inside the active workspace.");
    }
    if (!fs.existsSync(resolved)) throw new Error("Database file does not exist.");
    try {
      const { stdout } = await execFileAsync("sqlite3", ["-readonly", resolved, "SELECT name FROM sqlite_master WHERE type IN ('table','view') AND name NOT LIKE 'sqlite_%';"]);
      const tableNames = stdout.split(/\r?\n/).map((s) => s.trim()).filter(Boolean);
      const tables: Array<{ name: string; columns: string[] }> = [];
      for (const name of tableNames.slice(0, 40)) {
        const safeName = name.replace(/"/g, '""');
        const colRes = await execFileAsync("sqlite3", ["-readonly", resolved, `PRAGMA table_info("${safeName}");`]);
        const columns = colRes.stdout.split(/\r?\n/).map((line) => line.split("|")[1] || "").filter(Boolean);
        tables.push({ name, columns });
      }
      this.appendLog({ at: Date.now() / 1000, integration: entry.name, operation: "schema", ok: true, latency_ms: 0 });
      return { tables };
    } catch (error) {
      throw new Error(`Could not inspect SQLite schema: ${(error as Error).message}`);
    }
  }
}
