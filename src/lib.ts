// Pure logic for the Sarthi Studio VS Code extension: token-budgeted context
// packing, a small conversation store, a workspace API, and the built-in HTTP
// server used when the desktop app is not running. Nothing here imports
// `vscode`, so `node --test` can exercise all of it.

import * as fs from "node:fs";
import * as http from "node:http";
import * as path from "node:path";
import { spawn } from "node:child_process";
import { randomUUID } from "node:crypto";

import {
  AgentRuntime,
  AWAITING_APPROVAL,
  DEFAULT_MAX_STEPS,
  RunStore,
  bindTools,
  isExcluded,
  parseAction,
  sanitize,
  unifiedDiff,
} from "./agent";
import type { AgentStep } from "./agent";
import { McpError, McpService } from "./mcp";
import { McpOAuth } from "./mcpoauth";
import { execFile as nodeExecFile } from "node:child_process";
import { promisify } from "node:util";
import { PERMIT_ACTIONS, PermissionStore } from "./permissions";
import type { PermitAction } from "./permissions";
import type { GitContext, GitExecution } from "./git";
import { status, commit, log as gitLog, branches, reflog, undo, merge, mergeAbort, rebase, push, fetch as gitFetch, pull, remotes } from "./git";
import { ProviderStore } from "./providers";
import { IntegrationRegistry } from "./integrations";
import { TerminalManager } from "./terminal";
// Re-exported so `node --test` can exercise the permission action set.
export { ENFORCED_ACTIONS, PermissionStore, PERMIT_ACTIONS } from "./permissions";
// Re-exported so `node --test` can exercise the MCP argument check directly.
export { validateArguments } from "./mcpschema";

/* ------------------------------------------------------------------ */
/* types + constants                                                   */
/* ------------------------------------------------------------------ */

export interface StudioConfig {
  routerBaseUrl: string;
  apiKey: string;
  model: string;
  contextBudgetTokens: number;
  historyMessages: number;
  sendWorkspaceOutline: boolean;
  /** Global reasoning level for chat turns (desktop `thinking_level`). */
  thinkingLevel?: string;
  /** Workspace path prefixes never sent to any provider (desktop parity). */
  privacyExclusions?: string[];
  runTokenBudget?: number;
  maxConcurrentRuns?: number;
  adaptiveRouting?: boolean;
  cheapModel?: string;
  strongModel?: string;
  openaiBaseUrl?: string;
  openaiApiKey?: string;
  searchProvider?: string;
  searchApiKey?: string;
  runThinkingLevel?: string;
  agentModel?: string;
  fallbackModels?: string[];
  dailyBudgetUsd?: number;
  commandPresets?: unknown[];
  languageServers?: unknown[];
  notifications?: {
    desktop_alerts?: boolean;
    sound_on_complete?: boolean;
    stream_errors?: boolean;
    workflow_notices?: boolean;
  };
  account?: {
    display_name?: string;
    handle?: string;
    email?: string;
    role?: string;
  };
  terminalShell?: string;
  terminalCwd?: string;
}

export const CHARS_PER_TOKEN = 4;
export const DEFAULT_BUDGET_TOKENS = 6000;
export const MIN_BUDGET_TOKENS = 1000;
export const MAX_BUDGET_TOKENS = 32000;
export const DEFAULT_HISTORY_MESSAGES = 6;
export const MIN_HISTORY_MESSAGES = 2;
export const MAX_HISTORY_MESSAGES = 24;
const CURRENT_MESSAGE_CAP_TOKENS = 3000;
const HISTORY_MESSAGE_CAP_TOKENS = 1200;
const MAX_FILE_BYTES = 1024 * 1024;
const MAX_ENTRIES = 400;

/* Attachment rules mirror app/src/media.rs so the shared UI behaves the same
   when the desktop app is closed and VS Code serves the interface itself. */
export const MAX_ATTACHMENTS_PER_MESSAGE = 4;
export const ATTACHMENT_KINDS: Record<string, { mimes: string[]; bytes: number }> = {
  image: { mimes: ["image/png", "image/jpeg", "image/webp", "image/gif"], bytes: 6 * 1024 * 1024 },
  audio: { mimes: ["audio/wav", "audio/mpeg", "audio/ogg", "audio/mp4"], bytes: 12 * 1024 * 1024 },
  video: { mimes: ["video/mp4", "video/webm"], bytes: 40 * 1024 * 1024 },
};
const ATTACHMENT_EXTENSIONS: Record<string, string> = {
  "image/png": "png", "image/jpeg": "jpg", "image/webp": "webp", "image/gif": "gif",
  "audio/wav": "wav", "audio/mpeg": "mp3", "audio/ogg": "ogg", "audio/mp4": "m4a",
  "video/mp4": "mp4", "video/webm": "webm",
};
const ATTACHMENT_MIME_FOR_EXT: Record<string, string> = Object.fromEntries(
  Object.entries(ATTACHMENT_EXTENSIONS).map(([mime, ext]) => [ext, mime]),
);

/** Server-generated names only, checked before any filesystem touch. */
export function isValidAttachmentName(name: string): boolean {
  if (!/^att-[0-9a-fA-F-]{36}\.[a-z0-9]{3,4}$/.test(name)) return false;
  const ext = name.split(".")[1];
  return ext in ATTACHMENT_MIME_FOR_EXT;
}

export const SYSTEM_PROMPT =
  "You are a concise, helpful AI coding assistant. Be accurate and safe; never claim to run code unless you did.";

export function normalizeBaseUrl(value: string): string {
  const trimmed = String(value || "").trim().replace(/\/+$/, "");
  if (!trimmed) return "http://127.0.0.1:3001/v1";
  return trimmed.endsWith("/v1") ? trimmed : `${trimmed}/v1`;
}

/* ------------------------------------------------------------------ */
/* thinking control (desktop thinking.rs parity)                       */
/* ------------------------------------------------------------------ */

/** The four levels the composer offers. "Model default" is the absence of a
    level, not a fifth value: nothing is sent and the provider decides. */
export type ThinkingLevel = "off" | "low" | "medium" | "high";

export const THINKING_LEVELS: ThinkingLevel[] = ["off", "low", "medium", "high"];

/** Case- and space-insensitive parse of a stored or submitted level; `null`
    for anything else, including "default". */
export function parseThinkingLevel(value: unknown): ThinkingLevel | null {
  const word = String(value ?? "").trim().toLowerCase();
  if (word === "none") return "off";
  if (word === "minimal") return "low";
  if (word === "med") return "medium";
  return (THINKING_LEVELS as string[]).includes(word) ? (word as ThinkingLevel) : null;
}

/** The `reasoning_effort` value a level sends. "off" has none on purpose:
    several models answer HTTP 400 to `effort: "none"`. */
export function thinkingEffort(level: ThinkingLevel | null): string | null {
  return level === "low" || level === "medium" || level === "high" ? level : null;
}

/** What a level asks for, for a UI that must not promise more than it does. */
export function thinkingNote(level: ThinkingLevel | null): string {
  switch (level) {
    case "low":
      return "Asks for a short reasoning pass — fastest, cheapest.";
    case "medium":
      return "Asks for a balanced reasoning pass.";
    case "high":
      return "Asks for a deeper reasoning pass — slowest, most tokens.";
    default:
      return "No reasoning parameter is sent; the model's own default applies.";
  }
}

/** One parsed composer directive. */
export interface ThinkingDirective {
  /** The level the message itself asked for (`@Thinking` with no level leaves
      this `null`: the command is on, the level is unchanged). */
  level: ThinkingLevel | null;
  /** True only when the token was consumed as a command. */
  command: boolean;
  /** The message to send: the command removed, or the escaped token restored. */
  text: string;
}

const THINKING_TOKEN = "@thinking";

/** Recognise `@Thinking`, `@Thinking:high` or `@Thinking high` at the start of
    a message. Anything that would leave an empty prompt, carry an unknown
    level, or appear mid-sentence is left exactly as typed — a message is never
    silently truncated. */
export function takeThinkingDirective(message: string): ThinkingDirective {
  const literal = (text: string): ThinkingDirective => ({ level: null, command: false, text });
  const trimmed = message.replace(/^\s+/, "");

  // Escaped: the backslash is consumed and the token ships as text.
  if (trimmed.startsWith("\\") && trimmed.slice(1).toLowerCase().startsWith(THINKING_TOKEN)) {
    return literal(trimmed.slice(1));
  }
  if (!trimmed.toLowerCase().startsWith(THINKING_TOKEN)) return literal(message);

  const after = trimmed.slice(THINKING_TOKEN.length);
  let level: ThinkingLevel | null = null;
  let rest: string;
  if (after.startsWith(":")) {
    const body = after.slice(1);
    const end = body.search(/\s/);
    const word = end === -1 ? body : body.slice(0, end);
    const parsed = parseThinkingLevel(word);
    // `@Thinking:banana` is not a command — keep the text intact.
    if (!parsed) return literal(message);
    level = parsed;
    rest = end === -1 ? "" : body.slice(end);
  } else if (!after) {
    rest = after;
  } else if (/^\s/.test(after)) {
    const trimmedRest = after.replace(/^\s+/, "");
    const end = trimmedRest.search(/\s/);
    const word = end === -1 ? trimmedRest : trimmedRest.slice(0, end);
    const parsed = parseThinkingLevel(word);
    // A bare token followed by prose: the command is on, the prose is the
    // prompt. A word that is not a level is prose too.
    if (parsed) level = parsed;
    rest = parsed ? trimmedRest.slice(end === -1 ? trimmedRest.length : end) : after;
  } else {
    // `@ThinkingXYZ` is not our token.
    return literal(message);
  }

  const text = rest.trim();
  // Nothing to send: treat the whole input as prose rather than swallowing
  // what the user typed.
  if (!text) return literal(message);
  return { level, command: true, text };
}

export interface ResolvedThinking {
  level: ThinkingLevel;
  scope: "message" | "global";
}

/** First configured scope wins, as the desktop orders it: the composer's
    choice for this message, then the message's own directive, then the global
    setting. `null` means no scope set a level, so the provider default
    applies. */
export function resolveThinking(
  submitted: unknown,
  directive: ThinkingDirective,
  global: unknown,
): ResolvedThinking | null {
  const message = parseThinkingLevel(submitted) || directive.level;
  if (message) return { level: message, scope: "message" };
  const fallback = parseThinkingLevel(global);
  return fallback ? { level: fallback, scope: "global" } : null;
}

/* ------------------------------------------------------------------ */
/* token budget                                                        */
/* ------------------------------------------------------------------ */

export function estimateTokens(text: string): number {
  return Math.ceil(String(text || "").length / CHARS_PER_TOKEN);
}

/** Keep both ends of a long text inside `maxTokens`. */
export function cropText(text: string, maxTokens: number): string {
  const maxChars = Math.max(0, maxTokens) * CHARS_PER_TOKEN;
  const value = String(text ?? "");
  if (value.length <= maxChars) return value;
  const head = Math.floor((maxChars * 2) / 3);
  const tail = Math.max(0, maxChars - head - 48);
  const omitted = value.length - head - tail;
  return `${value.slice(0, head)}\n… [${omitted} characters omitted] …\n${tail > 0 ? value.slice(value.length - tail) : ""}`;
}

/** Replace an old attached code block with a marker so it is not re-sent. */
export function stripAttachedCode(content: string): string {
  const marker = "Here is the code from my editor";
  const index = String(content || "").indexOf(marker);
  if (index < 0) return String(content || "");
  const head = String(content).slice(0, index).trimEnd();
  if (!head) return "[the attachment from this message was omitted to save context]";
  return `${head}\n[attachment omitted from context; ask to re-attach it]`;
}

export interface ChatMessage {
  role: string;
  content: string;
}

export interface PackedRequest {
  messages: ChatMessage[];
  estimatedTokens: number;
  trimmedMessages: number;
}

/** Fold resolved attachments into the newest user message of the packed
  context, mirroring media::apply_media in app/src/media.rs. Older history
  stays text-only: replaying every image into every request would burn
  context, and most routers re-reject stale media anyway. */
export function applyMedia(messages: ChatMessage[], attachments: { kind: string; mime: string; bytes: Buffer }[]): void {
  if (!attachments.length) return;
  let index = -1;
  for (let i = messages.length - 1; i >= 0; i -= 1) {
    if (messages[i].role === "user") { index = i; break; }
  }
  if (index < 0) return;
  const text = messages[index].content;
  const parts: unknown[] = [{ type: "text", text }];
  for (const item of attachments) {
    const dataUrl = `data:${item.mime};base64,${item.bytes.toString("base64")}`;
    if (item.kind === "image") parts.push({ type: "image_url", image_url: { url: dataUrl } });
    else if (item.kind === "audio") parts.push({
      type: "input_audio",
      input_audio: { data: item.bytes.toString("base64"), format: item.mime.replace("audio/", "") },
    });
    else if (item.kind === "video") parts.push({ type: "video_url", video_url: { url: dataUrl } });
  }
  messages[index].content = parts as unknown as string;
}

/**
 * Assemble the messages sent to the router under `budgetTokens`.
 * `history` must end with the message being sent right now.
 */
export function packMessages(options: {
  system?: string;
  outline?: string | null;
  history: ChatMessage[];
  budgetTokens?: number;
  historyMessages?: number;
}): PackedRequest {
  const budget = Math.min(
    MAX_BUDGET_TOKENS,
    Math.max(MIN_BUDGET_TOKENS, Number(options.budgetTokens) || DEFAULT_BUDGET_TOKENS),
  );
  const keep = Math.min(
    MAX_HISTORY_MESSAGES,
    Math.max(MIN_HISTORY_MESSAGES, Number(options.historyMessages) || DEFAULT_HISTORY_MESSAGES),
  );
  const base = options.system || SYSTEM_PROMPT;
  const systemText = options.outline
    ? `${base}\n\nWorkspace files (names only, ask before assuming contents):\n${options.outline}`
    : base;

  const messages: ChatMessage[] = [{ role: "system", content: systemText }];
  let used = estimateTokens(systemText);
  let trimmed = 0;

  const history = Array.isArray(options.history) ? options.history : [];
  const window = Math.min(history.length, Math.max(1, keep));
  const start = history.length - window;
  for (let index = start; index < history.length; index += 1) {
    const entry = history[index];
    const isCurrent = index === history.length - 1;
    const role = entry?.role === "assistant" ? "assistant" : "user";
    const raw = String(entry?.content ?? "");
    if (raw === "" && !isCurrent) continue;
    const content = isCurrent
      ? cropText(raw, CURRENT_MESSAGE_CAP_TOKENS)
      : cropText(stripAttachedCode(raw), HISTORY_MESSAGE_CAP_TOKENS);
    const cost = estimateTokens(content);
    if (!isCurrent && used + cost > budget) {
      trimmed += 1;
      continue;
    }
    used += cost;
    messages.push({ role, content });
  }

  return { messages, estimatedTokens: used, trimmedMessages: trimmed };
}

/** Compact names-only outline of the workspace for the system prompt. */
export function outlineFromEntries(rootName: string, entries: string[]): string {
  const lines = [`${rootName}/`];
  for (const entry of entries.slice(0, 200)) lines.push(entry);
  if (entries.length > 200) lines.push(`… and ${entries.length - 200} more entries`);
  return lines.join("\n");
}

/* ------------------------------------------------------------------ */
/* conversation store                                                  */
/* ------------------------------------------------------------------ */

export interface EditorDiagnostic {
  line: number;
  column: number;
  severity: "error" | "warning" | "information" | "hint";
  message: string;
  source?: string;
}

/**
 * Compact the editor's own diagnostics into prompt context. VS Code already
 * runs the language servers, so the extension does not need a second engine;
 * it only has to hand the observations to the shared chat backend.
 */
export function formatEditorDiagnostics(
  diagnostics: readonly EditorDiagnostic[],
  limit = 20,
): string {
  if (diagnostics.length === 0) return "";
  const shown = diagnostics.slice(0, Math.max(0, limit));
  const lines = shown.map((diagnostic) => {
    const source = diagnostic.source ? ` (${diagnostic.source})` : "";
    const message = diagnostic.message.replace(/\s+/g, " ").trim().slice(0, 300);
    return `- ${diagnostic.severity}${source} at ${diagnostic.line}:${diagnostic.column}: ${message}`;
  });
  const hidden = diagnostics.length - shown.length;
  return [
    "Editor diagnostics for the active file (from VS Code's language servers):",
    ...lines,
    ...(hidden > 0 ? [`- ${hidden} more diagnostic(s) not included.`] : []),
  ].join("\n");
}

export interface Conversation {
  id: string;
  title: string;
  created_at: number;
  updated_at: number;
  /** Owning project (desktop parity); absent on threads stored before projects existed. */
  project_id?: string;
  archived?: boolean;
  token_budget?: number;
}

export interface AttachmentRef {
  /** image | audio | video. */
  kind: string;
  /** Server-generated name: att-<uuid>.<ext>, served at /attachments/<ref>. */
  ref: string;
}

export interface StoredMessage {
  conversation_id: string;
  role: string;
  content: string;
  created_at: number;
  attachments?: AttachmentRef[];
}

export interface RequestLogEntry {
  created_at: number;
  conversation_id: string;
  model: string;
  provider: string;
  status: "ok" | "error";
  latency_ms: number;
  prompt_tokens: number | null;
  completion_tokens: number | null;
  total_tokens: number | null;
  error: string;
}

interface StoreShape {
  conversations: Conversation[];
  messages: StoredMessage[];
  requests: RequestLogEntry[];
}

/** JSON-backed history store. Small, portable, and easy to back up. */
export class ConversationStore {
  private data: StoreShape = { conversations: [], messages: [], requests: [] };

  constructor(private readonly file: string) {
    this.load();
  }

  private load(): void {
    try {
      const raw = fs.readFileSync(this.file, "utf8");
      const parsed = JSON.parse(raw) as Partial<StoreShape>;
      this.data = {
        conversations: Array.isArray(parsed.conversations) ? parsed.conversations : [],
        messages: Array.isArray(parsed.messages) ? parsed.messages : [],
        requests: Array.isArray(parsed.requests) ? parsed.requests : [],
      };
    } catch {
      this.data = { conversations: [], messages: [], requests: [] };
    }
  }

  private save(): void {
    const dir = path.dirname(this.file);
    fs.mkdirSync(dir, { recursive: true, mode: 0o700 });
    const temp = `${this.file}.tmp`;
    fs.writeFileSync(temp, JSON.stringify(this.data), { mode: 0o600 });
    fs.renameSync(temp, this.file);
  }

  list(projectId?: string | null, opts?: { includeArchived?: boolean; archivedOnly?: boolean }): Conversation[] {
    const includeArchived = Boolean(opts?.includeArchived);
    const archivedOnly = Boolean(opts?.archivedOnly);
    return [...this.data.conversations]
      .filter((entry) => !projectId || entry.project_id === projectId)
      .filter((entry) => {
        if (archivedOnly) return entry.archived === true;
        if (includeArchived) return true;
        return entry.archived !== true;
      })
      .sort((a, b) => b.updated_at - a.updated_at);
  }

  create(title: string, projectId?: string | null): Conversation {
    const now = Date.now() / 1000;
    const conversation: Conversation = {
      id: randomUUID(),
      title: cleanTitle(title) || "New thread",
      created_at: now,
      updated_at: now,
      archived: false,
      ...(projectId ? { project_id: projectId } : {}),
    };
    this.data.conversations.push(conversation);
    this.save();
    return conversation;
  }

  has(id: string): boolean {
    return this.data.conversations.some((entry) => entry.id === id);
  }

  messages(id: string): StoredMessage[] {
    return this.data.messages
      .filter((entry) => entry.conversation_id === id)
      .sort((a, b) => a.created_at - b.created_at);
  }

  append(id: string, role: "user" | "assistant", content: string, attachments?: AttachmentRef[]): void {
    const now = Date.now() / 1000;
    const message: StoredMessage = { conversation_id: id, role, content, created_at: now };
    if (attachments && attachments.length) message.attachments = attachments.map((entry) => ({ kind: entry.kind, ref: entry.ref }));
    this.data.messages.push(message);
    const conversation = this.data.conversations.find((entry) => entry.id === id);
    if (!conversation) return;
    conversation.updated_at = now;
    const count = this.data.messages.filter((entry) => entry.conversation_id === id && entry.role === "user").length;
    if (count === 1) conversation.title = cleanTitle(content) || conversation.title;
    this.save();
  }

  remove(id: string): boolean {
    const before = this.data.conversations.length;
    this.data.conversations = this.data.conversations.filter((entry) => entry.id !== id);
    this.data.messages = this.data.messages.filter((entry) => entry.conversation_id !== id);
    if (this.data.conversations.length === before) return false;
    this.save();
    return true;
  }

  rename(id: string, title: string): Conversation | null {
    return this.update(id, { title });
  }

  update(
    id: string,
    patch: { title?: string; project_id?: string | null; archived?: boolean; token_budget?: number | null },
  ): Conversation | null {
    const conversation = this.data.conversations.find((entry) => entry.id === id);
    if (!conversation) return null;
    if (typeof patch.title === "string") {
      const cleaned = cleanTitle(patch.title);
      if (cleaned) conversation.title = cleaned;
    }
    if (patch.project_id !== undefined) {
      if (patch.project_id === null || patch.project_id === "") {
        delete conversation.project_id;
      } else {
        conversation.project_id = String(patch.project_id);
      }
    }
    if (typeof patch.archived === "boolean") {
      conversation.archived = patch.archived;
    }
    if (patch.token_budget !== undefined) {
      const budget = Number(patch.token_budget);
      if (Number.isFinite(budget) && budget > 0) conversation.token_budget = Math.round(budget);
      else delete conversation.token_budget;
    }
    conversation.updated_at = Date.now() / 1000;
    this.save();
    return conversation;
  }

  /** Attachment files live beside the store so backups carry both. */
  attachmentDir(): string {
    return path.join(path.dirname(this.file), "attachments");
  }

  saveAttachment(kind: string, ext: string, bytes: Buffer): AttachmentRef {
    fs.mkdirSync(this.attachmentDir(), { recursive: true, mode: 0o700 });
    const ref = `att-${randomUUID()}.${ext}`;
    fs.writeFileSync(path.join(this.attachmentDir(), ref), bytes, { mode: 0o600 });
    return { kind, ref };
  }

  readAttachment(ref: string): Buffer | null {
    if (!isValidAttachmentName(ref)) return null;
    try {
      return fs.readFileSync(path.join(this.attachmentDir(), ref));
    } catch {
      return null;
    }
  }

  /** Delete every thread owned by a project (mirrors the desktop's cascade). */
  removeProject(projectId: string): number {
    const before = this.data.conversations.length;
    const doomed = new Set(
      this.data.conversations.filter((entry) => entry.project_id === projectId).map((entry) => entry.id),
    );
    this.data.conversations = this.data.conversations.filter((entry) => entry.project_id !== projectId);
    this.data.messages = this.data.messages.filter((entry) => !doomed.has(entry.conversation_id));
    const removed = before - this.data.conversations.length;
    if (removed) this.save();
    return removed;
  }

  logRequest(entry: RequestLogEntry): void {
    this.data.requests.push(entry);
    if (this.data.requests.length > 500) this.data.requests = this.data.requests.slice(-500);
    this.save();
  }

  /** Paginated, sorted, filtered view of the request log (desktop parity). */
  usage(params: URLSearchParams = new URLSearchParams()): {
    summary: Record<string, number>;
    total: number;
    page: number;
    page_size: number;
    pages: number;
    requests: RequestLogEntry[];
    series: Array<Record<string, number>>;
    by_model: Array<Record<string, unknown>>;
  } {
    const pageSize = Math.min(200, Math.max(5, Number(params.get("page_size")) || 10));
    const sort = params.get("sort") || "created_at";
    const dir = params.get("dir") === "asc" ? 1 : -1;
    const modelFilter = (params.get("model") || "").toLowerCase();
    const providerFilter = (params.get("provider") || "").toLowerCase();
    const from = Number(params.get("from")) || 0;
    const to = Number(params.get("to")) || 0;

    let rows = [...this.data.requests].reverse();
    if (modelFilter) rows = rows.filter((row) => (row.model || "").toLowerCase().includes(modelFilter));
    if (providerFilter) rows = rows.filter((row) => (row.provider || "").toLowerCase().includes(providerFilter));
    if (from) rows = rows.filter((row) => row.created_at >= from);
    if (to) rows = rows.filter((row) => row.created_at <= to);

    const value = (row: RequestLogEntry): string | number => {
      switch (sort) {
        case "latency": return row.latency_ms || -1;
        case "tokens": return row.total_tokens ?? -1;
        case "status": return row.status;
        case "detail": return row.error || "";
        case "model": return row.model || "";
        case "provider": return row.provider || "";
        default: return row.created_at;
      }
    };
    rows.sort((a, b) => {
      const left = value(a);
      const right = value(b);
      if (left === right) return 0;
      return (left > right ? 1 : -1) * dir;
    });

    const total = rows.length;
    const pages = Math.max(1, Math.ceil(total / pageSize));
    const page = Math.min(Math.max(1, Number(params.get("page")) || 1), pages);

    const okCount = rows.filter((row) => row.status === "ok").length;
    const tokens = rows.reduce((sum, row) => sum + (row.total_tokens || 0), 0);
    const latencies = rows.filter((row) => row.latency_ms > 0).map((row) => row.latency_ms);
    const summary = {
      requests: total,
      successful: okCount,
      failed: total - okCount,
      total_tokens: tokens,
      avg_latency_ms: latencies.length
        ? Math.round(latencies.reduce((sum, value_) => sum + value_, 0) / latencies.length)
        : 0,
    };

    // Daily buckets (UTC day, oldest first) for the requests-per-day chart.
    const buckets = new Map<number, { requests: number; ok: number; tokens: number; latencySum: number; latencyCount: number }>();
    for (const row of rows) {
      const day = Math.floor(row.created_at / 86400) * 86400;
      const bucket = buckets.get(day) || { requests: 0, ok: 0, tokens: 0, latencySum: 0, latencyCount: 0 };
      bucket.requests += 1;
      if (row.status === "ok") bucket.ok += 1;
      bucket.tokens += row.total_tokens || 0;
      if (row.latency_ms > 0) { bucket.latencySum += row.latency_ms; bucket.latencyCount += 1; }
      buckets.set(day, bucket);
    }
    const series = [...buckets.entries()]
      .sort((a, b) => a[0] - b[0])
      .map(([day, bucket]) => ({
        day,
        requests: bucket.requests,
        ok: bucket.ok,
        tokens: bucket.tokens,
        avg_latency_ms: bucket.latencyCount ? Math.round(bucket.latencySum / bucket.latencyCount) : 0,
      }));

    const groups = new Map<string, { provider: string; requests: number; ok: number; tokens: number; latencySum: number; latencyCount: number }>();
    for (const row of rows) {
      const key = row.model || "(unknown)";
      const group = groups.get(key) || { provider: row.provider || "(unknown)", requests: 0, ok: 0, tokens: 0, latencySum: 0, latencyCount: 0 };
      group.requests += 1;
      if (row.status === "ok") group.ok += 1;
      group.tokens += row.total_tokens || 0;
      if (row.latency_ms > 0) { group.latencySum += row.latency_ms; group.latencyCount += 1; }
      groups.set(key, group);
    }
    const by_model = [...groups.entries()]
      .map(([model, group]) => ({
        model,
        provider: group.provider,
        requests: group.requests,
        ok: group.ok,
        tokens: group.tokens,
        avg_latency_ms: group.latencyCount ? Math.round(group.latencySum / group.latencyCount) : 0,
      }))
      .sort((a, b) => b.requests - a.requests)
      .slice(0, 20);

    return {
      summary,
      total,
      page,
      page_size: pageSize,
      pages,
      requests: rows.slice((page - 1) * pageSize, page * pageSize),
      series,
      by_model,
    };
  }
}

export function cleanTitle(value: string): string {
  return String(value || "").replace(/\s+/g, " ").trim().slice(0, 80);
}

/* ------------------------------------------------------------------ */
/* small JSON file stores (projects, workflows, skill state)          */
/* ------------------------------------------------------------------ */

class JsonFileStore<T> {
  private value: T;
  constructor(private readonly file: string, fallback: T) {
    this.value = fallback;
    try {
      this.value = JSON.parse(fs.readFileSync(file, "utf8")) as T;
    } catch {
      this.value = fallback;
    }
  }
  read(): T {
    return this.value;
  }
  write(next: T): void {
    this.value = next;
    try {
      fs.mkdirSync(path.dirname(this.file), { recursive: true, mode: 0o700 });
      const temp = `${this.file}.tmp`;
      fs.writeFileSync(temp, JSON.stringify(next, null, 2), { mode: 0o600 });
      fs.renameSync(temp, this.file);
    } catch {
      // A failed write only means the next start starts fresh again.
    }
  }
}

/* ------------------------------------------------------------------ */
/* skills discovery (desktop skills.rs parity, smaller parser)         */
/* ------------------------------------------------------------------ */

export interface DiscoveredSkill {
  id: string;
  name: string;
  description: string;
  body: string;
  path: string;
  source: string;
  error: string | null;
}

function homeDir(): string {
  return process.env.HOME || process.env.USERPROFILE || "";
}

/** YAML-ish frontmatter: `key: value` lines, folded and literal scalars kept readable. */
function parseFrontmatter(raw: string): { meta: Record<string, string>; body: string } {
  const meta: Record<string, string> = {};
  let body = raw;
  if (raw.startsWith("---")) {
    const end = raw.indexOf("\n---", 3);
    if (end > 0) {
      const block = raw.slice(3, end).replace(/^\r?\n/, "");
      body = raw.slice(raw.indexOf("\n", end + 4) + 1);
      let key = "";
      for (const line of block.split("\n")) {
        const match = line.match(/^([A-Za-z0-9_-]+):\s*(.*)$/);
        if (match) {
          key = match[1];
          meta[key] = match[2].replace(/^['\"]|['\"]$/g, "").trim();
        } else if (key && /^\s+/.test(line)) {
          meta[key] = `${meta[key]} ${line.trim()}`.trim();
        }
      }
    }
  }
  return { meta, body };
}

function skillIdFor(dirName: string): string {
  return dirName.toLowerCase().replace(/[^a-z0-9._-]+/g, "-").replace(/^-+|-+$/g, "");
}

export function discoverSkills(roots: Array<{ source: string; dir: string }>): DiscoveredSkill[] {
  const seen = new Set<string>();
  const skills: DiscoveredSkill[] = [];
  for (const root of roots) {
    let entries: fs.Dirent[];
    try {
      entries = fs.readdirSync(root.dir, { withFileTypes: true });
    } catch {
      continue;
    }
    for (const entry of entries) {
      if (!entry.isDirectory()) continue;
      const skillFile = path.join(root.dir, entry.name, "SKILL.md");
      if (!fs.existsSync(skillFile)) continue;
      const id = skillIdFor(entry.name);
      if (!id || seen.has(id)) continue;
      seen.add(id);
      try {
        const raw = fs.readFileSync(skillFile, "utf8");
        const { meta, body } = parseFrontmatter(raw);
        skills.push({
          id,
          name: meta.name || entry.name,
          description: meta.description || "",
          body,
          path: skillFile,
          source: root.source,
          error: null,
        });
      } catch (error) {
        skills.push({
          id,
          name: entry.name,
          description: "",
          body: "",
          path: skillFile,
          source: root.source,
          error: (error as Error).message,
        });
      }
    }
  }
  return skills;
}

export type ArtifactCategory =
  | "document"
  | "code"
  | "spreadsheet"
  | "presentation"
  | "website"
  | "design"
  | "other";

export function artifactCategoryFor(ext: string): ArtifactCategory {
  const clean = ext.toLowerCase();
  if (["md", "txt", "doc", "docx", "pdf", "rtf", "odt", "org"].includes(clean)) return "document";
  if ([
    "ts", "tsx", "js", "jsx", "mjs", "cjs", "rs", "py", "go", "java", "kt",
    "c", "h", "cpp", "hpp", "cs", "rb", "php", "swift", "sh", "bash", "zsh",
    "json", "yaml", "yml", "toml", "sql", "xml", "ini", "gradle",
  ].includes(clean)) return "code";
  if (["csv", "tsv", "xlsx", "xls", "ods", "numbers"].includes(clean)) return "spreadsheet";
  if (["ppt", "pptx", "key", "odp"].includes(clean)) return "presentation";
  if (["html", "htm", "css", "scss", "sass", "astro"].includes(clean)) return "website";
  if (["svg", "png", "jpg", "jpeg", "webp", "gif", "fig", "sketch", "xd"].includes(clean)) return "design";
  return "other";
}

/** Bound walk of every file under `root` for the Artifacts view. */
export function listArtifacts(root: string): {
  files: Array<{ name: string; path: string; size: number; ext: string; modified: number; category: ArtifactCategory }>;
  truncated: boolean;
  count: number;
} {
  const files: Array<{ name: string; path: string; size: number; ext: string; modified: number; category: ArtifactCategory }> = [];
  let truncated = false;
  const skip = new Set(["node_modules", ".git", "target", "dist", "build", ".next"]);
  const walk = (dir: string, depth: number) => {
    if (files.length >= 2000 || depth > 8) { truncated = true; return; }
    let entries: fs.Dirent[];
    try {
      entries = fs.readdirSync(dir, { withFileTypes: true });
    } catch {
      return;
    }
    for (const entry of entries) {
      if (files.length >= 2000) { truncated = true; return; }
      if (skip.has(entry.name)) continue;
      const full = path.join(dir, entry.name);
      if (entry.isDirectory()) {
        walk(full, depth + 1);
        continue;
      }
      if (!entry.isFile()) continue;
      try {
        const stat = fs.statSync(full);
        const name = entry.name;
        const dot = name.lastIndexOf(".");
        const ext = dot > 0 ? name.slice(dot + 1).toLowerCase() : "";
        files.push({
          name,
          path: path.relative(root, full).split(path.sep).join("/"),
          size: stat.size,
          ext,
          modified: stat.mtimeMs / 1000,
          category: artifactCategoryFor(ext),
        });
      } catch {
        // Unreadable file: skip it rather than failing the whole listing.
      }
    }
  };
  walk(root, 0);
  files.sort((a, b) => b.modified - a.modified || a.name.toLowerCase().localeCompare(b.name.toLowerCase()));
  return { files, truncated, count: files.length };
}

/** Open a URL in the platform default browser (desktop browser.rs parity). */
export function openInSystemBrowser(url: string): void {
  const [command, args] =
    process.platform === "darwin"
      ? ["open", [url]]
      : process.platform === "win32"
        ? ["cmd", ["/c", "start", "", url]]
        : ["xdg-open", [url]];
  try {
    spawn(command, args, { stdio: "ignore", detached: true }).unref();
  } catch {
    // The caller reports the failure to the UI.
    throw new WorkspaceError(500, "Could not launch the default browser.");
  }
}

/* ------------------------------------------------------------------ */
/* router call                                                         */
/* ------------------------------------------------------------------ */

export interface RouterReply {
  answer: string;
  meta: Record<string, unknown>;
}

export async function callRouter(
  config: StudioConfig,
  messages: ChatMessage[],
  fetchImpl: typeof fetch,
  modelOverride?: string,
  thinking?: ThinkingLevel | null,
): Promise<RouterReply> {
  const base = normalizeBaseUrl(config.routerBaseUrl);
  const model = modelOverride || config.model || "auto";
  const started = Date.now();
  const headers: Record<string, string> = { "Content-Type": "application/json" };
  if (config.apiKey) headers.Authorization = `Bearer ${config.apiKey}`;
  const payload: Record<string, unknown> = { model, messages, stream: false };
  // Desktop parity: an "off" or unset level sends no parameter at all, so the
  // request is byte-for-byte the one it was before Thinking existed.
  const effort = thinkingEffort(thinking ?? null);
  if (effort) payload.reasoning_effort = effort;
  let response: Response;
  try {
    response = await fetchImpl(`${base}/chat/completions`, {
      method: "POST",
      headers,
      body: JSON.stringify(payload),
      signal: AbortSignal.timeout(120_000),
    });
  } catch (error) {
    throw new Error(`Could not reach the router at ${base}: ${(error as Error).message}`);
  }
  const latency = Date.now() - started;
  const body = (await response.json().catch(() => ({}))) as Record<string, unknown>;
  if (!response.ok) {
    const message =
      (body.error as { message?: string } | undefined)?.message ||
      (typeof body.error === "string" ? body.error : "") ||
      `Router returned HTTP ${response.status}`;
    const error = new Error(message) as Error & { latency?: number };
    error.latency = latency;
    throw error;
  }
  const choices = (body.choices as Array<{ message?: { content?: string } }>) || [];
  const answer = choices[0]?.message?.content || "";
  const usage = (body.usage as Record<string, number>) || {};
  return {
    answer,
    meta: {
      model: (body.model as string) || model,
      provider: (body.provider as string) || "router",
      latency_ms: latency,
      prompt_tokens: usage.prompt_tokens ?? null,
      completion_tokens: usage.completion_tokens ?? null,
      total_tokens: usage.total_tokens ?? null,
      fallback_attempts: (body.fallback_attempts as string) || "",
    },
  };
}

/* ------------------------------------------------------------------ */
/* capability contract                                                 */
/* ------------------------------------------------------------------ */

export const CONTRACT_VERSION = 1;

export interface CapabilityContract {
  contract: number;
  product: string;
  version: string | null;
  platform: string;
  features: Record<string, boolean>;
  limits: Record<string, number>;
}

/**
 * What the built-in server implements. Ids the desktop implements but this
 * server does not are listed as false, so a client can say "not available
 * here" instead of guessing; an absent id means the same thing. The built-in
 * server has no release identity of its own, and the extension package version
 * is the only one that exists, so `version` is null rather than a stale copy of
 * the desktop's.
 */
export function embeddedCapabilities(): CapabilityContract {
  return {
    contract: CONTRACT_VERSION,
    product: "Sarthi Studio",
    version: null,
    platform: "embedded",
    features: {
      chat: true,
      chat_streaming: true,
      conversations: true,
      agents: true,
      agent_runs: true,
      skills: true,
      projects: true,
      workflows: true,
      models: true,
      terminal: true,
      workspace_files: true,
      usage: true,
      attachments: true,
      router_status: true,
      router_console: true,
      events: true,
      agent_queue: false,
      router_management: false,
      git: true,
      git_worktrees: false,
      git_reflog_undo: false,
      editor_format: false,
      editor_complete: false,
      editor_definition: false,
      editor_symbols: false,
      editor_references: false,
      language_diagnostics: false,
      saved_commands: false,
      watch: false,
      mcp: true,
      memory: false,
      code_index: false,
      extensions: false,
      network: true,
      router_install: false,
      update: false,
      uninstall: false,
      settings: true,
      extension_tool: true,
      permissions: true,
      thinking: true,
      openai_platform: false,
      deep_search: false,
      usage_cost: false,
      diagnostics: false,
    },
    limits: {},
  };
}

/** True only when a server answered with this contract version and the id. */
export function supportsCapability(payload: unknown, id: string): boolean {
  if (!payload || typeof payload !== "object") return false;
  const value = payload as Partial<CapabilityContract>;
  if (value.contract !== CONTRACT_VERSION) return false;
  return Boolean(value.features && value.features[id] === true);
}

/** One line for a status report; an older server is named, not guessed at. */
export function capabilitySummary(payload: unknown): string {
  if (!payload || typeof payload !== "object") {
    return "no capability contract (older or different server)";
  }
  const value = payload as Partial<CapabilityContract>;
  if (typeof value.contract !== "number") {
    return "no capability contract (older or different server)";
  }
  if (value.contract !== CONTRACT_VERSION) {
    return `capability contract ${value.contract}; this extension reads ${CONTRACT_VERSION}`;
  }
  const features = value.features || {};
  const total = Object.keys(features).length;
  const supported = Object.values(features).filter((flag) => flag === true).length;
  const version = typeof value.version === "string" && value.version ? `v${value.version} · ` : "";
  return `${version}contract ${value.contract} · ${supported}/${total} features`;
}

/* ------------------------------------------------------------------ */
/* desktop detection                                                   */
/* ------------------------------------------------------------------ */

export interface DesktopProbe {
  running: boolean;
  embeddable: boolean;
  health: Record<string, unknown> | null;
}

/** Is a Sarthi Studio desktop app answering on this loopback address? */
export async function probeDesktop(
  desktopUrl: string,
  fetchImpl: typeof fetch = fetch,
  timeoutMs = 900,
): Promise<DesktopProbe> {
  const base = String(desktopUrl || "").replace(/\/+$/, "");
  if (!isLoopbackUrl(base)) return { running: false, embeddable: false, health: null };
  try {
    const response = await fetchImpl(`${base}/api/health`, { signal: AbortSignal.timeout(timeoutMs) });
    if (!response.ok) return { running: false, embeddable: false, health: null };
    const health = (await response.json().catch(() => ({}))) as Record<string, unknown>;
    return { running: true, embeddable: health.embeddable === true, health };
  } catch {
    return { running: false, embeddable: false, health: null };
  }
}

export function isLoopbackUrl(value: string): boolean {
  try {
    const url = new URL(value);
    return ["127.0.0.1", "localhost", "[::1]", "::1"].includes(url.hostname);
  } catch {
    return false;
  }
}

/* ------------------------------------------------------------------ */
/* workspace helpers                                                   */
/* ------------------------------------------------------------------ */

export class WorkspaceError extends Error {
  constructor(public readonly status: number, message: string) {
    super(message);
  }
}

/** Resolve a UI path inside the workspace root, refusing escapes. */
export function resolveInside(root: string, relative: string): string {
  const base = fs.realpathSync(root);
  const candidate = String(relative || "").replace(/\\/g, "/").trim();
  if (!candidate) return base;
  if (candidate.startsWith("/") || /^[a-zA-Z]:/.test(candidate)) {
    throw new WorkspaceError(400, "Use a path relative to the open folder.");
  }
  const segments = candidate.split("/").filter((segment) => segment && segment !== ".");
  if (segments.some((segment) => segment === "..")) {
    throw new WorkspaceError(400, "That path leaves the open folder.");
  }
  const joined = path.join(base, segments.join(path.sep));
  let resolved: string;
  try {
    resolved = fs.realpathSync(joined);
  } catch {
    // Creating a new entry (possibly in folders that do not exist yet):
    // validate the nearest existing ancestor instead.
    let ancestor = path.dirname(joined);
    while (ancestor !== base && !fs.existsSync(ancestor)) {
      const parent = path.dirname(ancestor);
      if (parent === ancestor) break;
      ancestor = parent;
    }
    let realAncestor: string;
    try {
      realAncestor = fs.realpathSync(ancestor);
    } catch {
      throw new WorkspaceError(404, "That folder does not exist.");
    }
    if (realAncestor !== base && !realAncestor.startsWith(base + path.sep)) {
      throw new WorkspaceError(400, "That path leaves the open folder.");
    }
    return joined;
  }
  if (resolved !== base && !resolved.startsWith(base + path.sep)) {
    throw new WorkspaceError(400, "That path leaves the open folder.");
  }
  return resolved;
}

export interface DirEntry {
  name: string;
  path: string;
  dir: boolean;
  symlink: boolean;
  hidden: boolean;
  size: number;
}

export function listDir(root: string, relative: string): { path: string; entries: DirEntry[]; truncated: boolean } {
  const dir = resolveInside(root, relative);
  const stat = fs.statSync(dir);
  if (!stat.isDirectory()) throw new WorkspaceError(400, "That path is not a folder.");
  const base = relativeLabel(root, dir);
  const entries: DirEntry[] = [];
  let truncated = false;
  for (const item of fs.readdirSync(dir, { withFileTypes: true })) {
    if (entries.length >= MAX_ENTRIES) {
      truncated = true;
      break;
    }
    let isDir = item.isDirectory();
    let size = 0;
    try {
      const info = fs.statSync(path.join(dir, item.name));
      isDir = info.isDirectory();
      size = isDir ? 0 : info.size;
    } catch {
      // Broken symlink: show it as a file with unknown size.
    }
    entries.push({
      name: item.name,
      path: base ? `${base}/${item.name}` : item.name,
      dir: isDir,
      symlink: item.isSymbolicLink(),
      hidden: item.name.startsWith("."),
      size,
    });
  }
  entries.sort((a, b) => Number(b.dir) - Number(a.dir) || a.name.toLowerCase().localeCompare(b.name.toLowerCase()));
  return { path: base, entries, truncated };
}

export function readTextFile(root: string, relative: string) {
  const file = resolveInside(root, relative);
  const stat = fs.statSync(file);
  if (stat.isDirectory()) throw new WorkspaceError(400, "That path is a folder, not a file.");
  if (stat.size > MAX_FILE_BYTES) {
    throw new WorkspaceError(413, `This file is ${Math.round(stat.size / 1024)} KB. The editor opens files up to 1024 KB.`);
  }
  const bytes = fs.readFileSync(file);
  if (bytes.includes(0)) throw new WorkspaceError(415, "This looks like a binary file, so it cannot be opened in the text editor.");
  const content = bytes.toString("utf8");
  return {
    path: relativeLabel(root, file),
    content,
    language: languageFor(file),
    size: stat.size,
    modified: stat.mtimeMs / 1000,
  };
}

export function writeTextFile(root: string, relative: string, content: string) {
  const file = resolveInside(root, relative);
  if (fs.existsSync(file) && fs.statSync(file).isDirectory()) {
    throw new WorkspaceError(400, "That path is a folder, not a file.");
  }
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, content, "utf8");
  return readTextFile(root, relative);
}

export function createEntry(root: string, relative: string, dir: boolean) {
  const target = resolveInside(root, relative);
  if (fs.existsSync(target)) throw new WorkspaceError(409, "Something with that name already exists.");
  if (dir) fs.mkdirSync(target, { recursive: true });
  else {
    fs.mkdirSync(path.dirname(target), { recursive: true });
    fs.writeFileSync(target, "");
  }
  return { ok: true, path: relativeLabel(root, target), dir };
}

export function renameEntry(root: string, from: string, to: string) {
  const source = resolveInside(root, from);
  const target = resolveInside(root, to);
  if (fs.existsSync(target)) throw new WorkspaceError(409, "Something with that name already exists.");
  fs.renameSync(source, target);
  return { ok: true, from: relativeLabel(root, source), to: relativeLabel(root, target) };
}

export function deleteEntry(root: string, relative: string) {
  const target = resolveInside(root, relative);
  if (target === fs.realpathSync(root)) throw new WorkspaceError(400, "Refusing to delete the open folder itself.");
  fs.rmSync(target, { recursive: true, force: false });
  return { ok: true, path: relative };
}

export function relativeLabel(root: string, absolute: string): string {
  const relative = path.relative(fs.realpathSync(root), absolute);
  return relative.split(path.sep).join("/");
}

const LANGUAGES: Record<string, string> = {
  ".ts": "typescript", ".tsx": "typescript", ".js": "javascript", ".jsx": "javascript",
  ".mjs": "javascript", ".cjs": "javascript", ".rs": "rust", ".py": "python",
  ".go": "go", ".java": "java", ".kt": "kotlin", ".c": "c", ".h": "c",
  ".cpp": "cpp", ".hpp": "cpp", ".cs": "csharp", ".rb": "ruby", ".php": "php",
  ".swift": "swift", ".sh": "bash", ".bash": "bash", ".zsh": "bash",
  ".json": "json", ".yaml": "yaml", ".yml": "yaml", ".toml": "toml",
  ".md": "markdown", ".html": "html", ".css": "css", ".scss": "scss",
  ".sql": "sql", ".xml": "xml", ".ini": "ini", ".gradle": "groovy",
};

export function languageFor(file: string): string {
  return LANGUAGES[path.extname(file).toLowerCase()] || "text";
}

/** Remove a temporary directory created by tests or the server. */
export function cleanupTemp(dir: string): void {
  fs.rmSync(dir, { recursive: true, force: true });
}

/* ------------------------------------------------------------------ */
/* embedded server                                                     */
/* ------------------------------------------------------------------ */

export interface EmbeddedServerOptions {
  uiDir: string;
  storeFile: string;
  workspaceRoot?: string;
  host?: string;
  port?: number;
  getConfig: () => StudioConfig;
  updateConfig?: (patch: Record<string, unknown>) => StudioConfig;
  forgetConfigKey?: (field: string) => StudioConfig;
  fetchImpl?: typeof fetch;
  /** Router admin port used by the console proxy (FreeLLMAPI: 3001). */
  routerPort?: number;
  log?: (message: string) => void;
  /** Where an OAuth sign-in opens its authorize URL; the platform browser by
      default. `node --test` passes its own opener, so no browser is spawned. */
  openBrowser?: (url: string) => void;
}

export interface EmbeddedServer {
  server: http.Server;
  port: number;
  url: string;
  close: () => Promise<void>;
}

const ADMIN_PREFIXES = [
  "analytics", "backups", "cache", "client-profiles", "compression", "conversations",
  "decisions", "embeddings", "fallback", "free-tier", "health", "keys", "logs",
  "media", "models", "premium", "profiles", "search", "settings", "update",
].join(",").split(",");

const CONTENT_TYPES: Record<string, string> = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".ico": "image/x-icon",
  ".json": "application/json",
};

/** Normalise a console path and refuse anything outside the admin API. */
export function sanitizeConsolePath(raw: string): string {
  let value = String(raw || "").trim().replace(/^\/+/, "");
  if (value.startsWith("api/")) value = value.slice(4);
  value = value.replace(/\/+$/, "");
  if (!value) throw new WorkspaceError(400, "Missing router API path.");
  if (value.length > 300) throw new WorkspaceError(400, "Router API path is too long.");
  const segments = value.split("/");
  for (const segment of segments) {
    if (!segment) throw new WorkspaceError(400, "Router API path has an empty segment.");
    if (segment === "." || segment === "..") throw new WorkspaceError(400, "Router API path must stay inside the admin API.");
    if (!/^[A-Za-z0-9._:~-]+$/.test(segment)) throw new WorkspaceError(400, "Router API path contains unsupported characters.");
  }
  if (!ADMIN_PREFIXES.includes(segments[0])) {
    throw new WorkspaceError(400, `\`${segments[0]}\` is not an admin API family this app manages.`);
  }
  return segments.join("/");
}

export async function startEmbeddedServer(options: EmbeddedServerOptions): Promise<EmbeddedServer> {
  const fetchImpl = options.fetchImpl || fetch;
  const store = new ConversationStore(options.storeFile);
  const log = options.log || (() => undefined);
  const sessionFile = path.join(path.dirname(options.storeFile), "router-session.json");
  let consoleToken: string | null = readSessionToken(sessionFile);

  /* Project / skill / workflow state mirrors the desktop's SQLite tables in
     small JSON files beside the conversation store: same routes, same shapes,
     no schema migration. Conversations carry an optional project_id so the
     active project filters threads exactly like the desktop does. */
  interface ProjectRecord {
    id: string;
    name: string;
    folder: string;
    folder_path?: string;
    created_at: number;
    updated_at: number;
    archived: boolean;
  }
  const projectsStore = new JsonFileStore<{ projects: ProjectRecord[]; active: string }>(
    path.join(path.dirname(options.storeFile), "projects.json"),
    { projects: [], active: "" },
  );
  const skillsState = new JsonFileStore<{ disabled: string[] }>(
    path.join(path.dirname(options.storeFile), "skills-state.json"),
    { disabled: [] },
  );
  const workflowsStore = new JsonFileStore<{ workflows: Array<{ id: string; name: string; prompt: string; skill: string }> }>(
    path.join(path.dirname(options.storeFile), "workflows.json"),
    { workflows: [] },
  );
  const activeProject = (): string | null => projectsStore.read().active || null;
  // Its own registry beside the conversation store: the VS Code settings are
  // read-only to this server, so the panel's Save writes here instead.
  // OAuth sign-ins for http/sse MCP servers live beside the registry, in a
  // 0600 file: the access and refresh tokens never reach the settings file.
  const oauth = new McpOAuth(path.join(path.dirname(options.storeFile), "mcp-oauth.json"));
  const mcp = new McpService(path.join(path.dirname(options.storeFile), "mcp.json"), oauth);
  // The three actions this server can enforce (agent writes, agent commands,
  // MCP tool calls); the desktop owns the full policy engine.
  const permissions = new PermissionStore(path.join(path.dirname(options.storeFile), "permissions.json"));
  const providerStore = new ProviderStore(path.join(path.dirname(options.storeFile), "providers.json"));
  const integrationRegistry = new IntegrationRegistry(path.join(path.dirname(options.storeFile), "integrations.json"));
  const terminalManager = new TerminalManager();

  function skillRoots(): Array<{ source: string; dir: string }> {
    const roots = [{ source: "built-in", dir: path.join(options.uiDir, "skills") }];
    if (options.workspaceRoot) roots.push({ source: "project", dir: path.join(options.workspaceRoot, "skills") });
    const home = homeDir();
    if (home) {
      roots.push({ source: "user", dir: path.join(home, ".config", "free-ai-studio", "skills") });
      roots.push({ source: "agents", dir: path.join(home, ".agents", "skills") });
    }
    return roots;
  }

  const routerPort = () => options.routerPort || 3001;
  const routerOrigin = () => `http://127.0.0.1:${routerPort()}`;

  async function desktopSession(): Promise<string> {
    const response = await fetchImpl(`${routerOrigin()}/api/auth/desktop-session`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: "{}",
      signal: AbortSignal.timeout(5000),
    });
    const body = (await response.json().catch(() => ({}))) as Record<string, unknown>;
    const token = extractToken(body);
    if (!token) throw new WorkspaceError(401, "This router needs a dashboard sign-in.");
    consoleToken = token;
    writeSessionToken(sessionFile, token);
    return token;
  }

  async function consoleFetch(method: string, adminPath: string, payload: unknown): Promise<{ status: number; contentType: string; body: string }> {
    const token = consoleToken || (await desktopSession());
    const send = async (auth: string) => {
      const headers: Record<string, string> = { Authorization: `Bearer ${auth}`, "x-dashboard-token": auth };
      const init: RequestInit = { method, headers, signal: AbortSignal.timeout(20_000) };
      if (payload !== undefined && payload !== null && method !== "GET") {
        headers["Content-Type"] = "application/json";
        init.body = JSON.stringify(payload);
      }
      return fetchImpl(`${routerOrigin()}/api/${adminPath}`, init);
    };
    let response = await send(token);
    if (response.status === 401) {
      consoleToken = null;
      try {
        fs.rmSync(sessionFile, { force: true });
      } catch {
        // ignore
      }
      response = await send(await desktopSession());
    }
    const contentType = response.headers.get("content-type") || "application/json";
    return { status: response.status, contentType, body: await response.text() };
  }

  function sendJson(response: http.ServerResponse, status: number, payload: unknown, extra: Record<string, string> = {}) {
    const body = JSON.stringify(payload);
    response.writeHead(status, {
      "Content-Type": "application/json",
      "Cache-Control": "no-store",
      "X-Content-Type-Options": "nosniff",
      ...extra,
    });
    response.end(body);
  }

  function serveStatic(response: http.ServerResponse, urlPath: string) {
    const decoded = decodeURIComponent(urlPath.split("?")[0]);
    const relative = decoded === "/" ? "index.html" : decoded.replace(/^\/static\//, "").replace(/^\/+/, "");
    const target = path.join(options.uiDir, relative);
    const root = path.resolve(options.uiDir);
    const resolved = path.resolve(target);
    if (!resolved.startsWith(root + path.sep) && resolved !== root) {
      sendJson(response, 403, { ok: false, error: "Not found." });
      return;
    }
    let bytes: Buffer;
    try {
      bytes = fs.readFileSync(resolved);
    } catch {
      sendJson(response, 404, { ok: false, error: "Not found." });
      return;
    }
    response.writeHead(200, {
      "Content-Type": CONTENT_TYPES[path.extname(resolved).toLowerCase()] || "application/octet-stream",
      "Cache-Control": "no-store",
      "X-Content-Type-Options": "nosniff",
      "Content-Security-Policy":
        "default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; script-src 'self'; connect-src 'self'",
    });
    response.end(bytes);
  }

  async function readBody(request: http.IncomingMessage): Promise<Record<string, unknown>> {
    const chunks: Buffer[] = [];
    let size = 0;
    for await (const chunk of request) {
      size += chunk.length;
      if (size > 5 * 1024 * 1024) throw new WorkspaceError(413, "Request body is too large.");
      chunks.push(chunk as Buffer);
    }
    if (!chunks.length) return {};
    try {
      return JSON.parse(Buffer.concat(chunks).toString("utf8")) as Record<string, unknown>;
    } catch {
      throw new WorkspaceError(400, "Expected a JSON body.");
    }
  }

  /* SSE mirroring parity: same frame shape as app/src/events.rs, so the
     shared browser code mirrors the open thread on both the desktop server
     and this embedded one without dirty forks. */
  interface ResolvedAttachment {
    kind: string;
    mime: string;
    bytes: Buffer;
  }

  const resolveAttachment = (entry: { kind: string; ref: string }): ResolvedAttachment | null => {
    const bytes = entry.ref ? store.readAttachment(entry.ref) : null;
    if (!bytes) return null;
    const mime = ATTACHMENT_MIME_FOR_EXT[entry.ref.split(".")[1]] || "application/octet-stream";
    return { kind: entry.kind, mime, bytes };
  };

  const eventClients = new Set<http.ServerResponse>();
  const notifyListeners = (payload: Record<string, unknown>) => {
    const body = `event: conversation-changed\ndata: ${JSON.stringify(payload)}\n\n`;
    for (const client of eventClients) {
      try { client.write(body); } catch { eventClients.delete(client); }
    }
  };
  const notifyConversation = (conversationId: string, reason: string) => {
    notifyListeners({
      type: "conversation-changed",
      conversation_id: conversationId,
      reason,
      at: Date.now() / 1000,
    });
  };

  /* Agent runs (desktop /api/runs parity): same bounded loop, permissions,
     statuses and JSON shapes, persisted beside the conversation store. The
     Runs page is the shared browser UI, so once the routes speak the same
     contract the panel works here unchanged. */
  const runsStore = new RunStore(path.join(path.dirname(options.storeFile), "runs.json"));
  runsStore.markInterrupted();
  bindTools({ resolveInside });
  const notifyRun = (runId: string | null) => {
    notifyListeners({
      type: "agent-run-changed",
      run_id: runId,
      at: Date.now() / 1000,
    });
  };
  const agentRuntime = new AgentRuntime(runsStore, {
    root: () => {
      if (!options.workspaceRoot) {
        const error = new Error("Open a folder in VS Code to browse files.") as Error & { status?: number };
        error.status = 400;
        throw error;
      }
      return options.workspaceRoot;
    },
    mcp: {
      catalog: () => mcp.catalog(),
      call: (server, tool, args) => mcp.call(server, tool, args),
    },
    permission: (action, target, project) => {
      const effective = permissions.check(
        action as PermitAction,
        target,
        project,
        true,
      );
      return effective ? { decision: effective.decision, scope: effective.scope } : null;
    },
    callRouter: (messages, runLevel) => {
      const config = options.getConfig();
      // A run's own level wins over the global setting (message > agent >
      // global, as the desktop orders it); "off"/unset sends no parameter.
      const thinking = resolveThinking(
        runLevel ?? undefined,
        { level: null, command: false, text: "" },
        config.thinkingLevel,
      );
      return callRouter(config, messages, fetchImpl, undefined, thinking ? thinking.level : null).then(
        (reply) => reply.answer,
      );
    },
    exclusions: () => options.getConfig().privacyExclusions || [],
    notify: notifyRun,
  });
  /** Step rows in the exact JSON shape /api/runs/:id returns on the desktop. */
  const runDetailSteps = (steps: AgentStep[]): Array<Record<string, unknown>> =>
    steps.map((step) => ({
      seq: step.seq,
      action: step.action,
      summary: step.summary,
      output: step.output,
      at: step.at,
      hasCheckpoint: Boolean(step.checkpoint),
    }));

  const sendRunDetail = (response: http.ServerResponse, id: string) => {
    const run = runsStore.load(id);
    if (!run) { sendJson(response, 404, { ok: false, error: "No such run." }); return; }
    const payload = agentRuntime.summary(run) as Record<string, unknown>;
    payload.stepList = runDetailSteps(runsStore.steps(id));
    // A pending write is previewed as a diff against the file on disk.
    if (run.status === AWAITING_APPROVAL && run.pendingAction) {
      const parsed = parseAction(run.pendingAction);
      if (parsed.ok && parsed.action.action === "write" && options.workspaceRoot) {
        try {
          const file = readTextFile(options.workspaceRoot, String(parsed.action.path || ""));
          payload.pendingDiff = unifiedDiff(file.content, String(parsed.action.content || ""), String(parsed.action.path || ""));
        } catch {
          payload.pendingDiff = unifiedDiff(null, String(parsed.action.content || ""), String(parsed.action.path || ""));
        }
      }
    }
    sendJson(response, 200, payload);
  };

  /* One chat turn: persist the user message, run the selected skill/mode
     through the packed context, call the router (honouring a per-message
     model override), persist the reply, log usage. Throws with `status` and
     `meta` so both chat routes can render their own response shape. */
  async function runChatTurn(body: Record<string, unknown>): Promise<{ answer: string; meta: Record<string, unknown> }> {
    const conversationId = String(body.conversation_id || "");
    // `@Thinking` at the start of the message is a command (desktop parity):
    // the token is removed before the message is stored or sent, and
    // `\@Thinking` ships the text as typed.
    const directive = takeThinkingDirective(String(body.message || ""));
    const message = directive.text.trim();
    const code = String(body.code || "").slice(0, 50_000);
    const language = String(body.language || "text").slice(0, 40);
    const fail = (status: number, reason: string): never => {
      const error = new Error(reason) as Error & { status?: number };
      error.status = status;
      throw error;
    };
    if (!conversationId || !message) fail(400, "Choose a conversation and enter a message.");
    if (!store.has(conversationId)) fail(404, "Conversation not found.");

    // Outbound privacy policy (desktop parity): an editor attachment that
    // looks like it carries credentials is refused outright — masking shapes
    // could still leak enough to matter in prose. The reply names the fix.
    if (code.trim()) {
      const kinds = sanitize(code).findings;
      if (kinds.length) {
        fail(
          422,
          `Your editor attachment was not sent: it looks like it contains credentials (${kinds.join(", ")}).\nRemove the secrets (or send only the parts you need) and retry.`,
        );
      }
    }

    let prompt = code.trim()
      ? `${message}\n\nHere is the code from my editor (language: ${language}):\n\`\`\`${language}\n${code}\n\`\`\``
      : message;

    // The picked skill rides with this message only (desktop prepare_chat parity).
    const skillId = String(body.skill || "").trim();
    if (skillId) {
      const skill = discoverSkills(skillRoots()).find((entry) => entry.id === skillId);
      if (skill && !skill.error && skill.body.trim()) {
        prompt = `Follow the skill "${skill.name}" for this message:\n\n${skill.body}\n\n---\n\n${prompt}`;
      }
    }
    // Plan mode: reply with a plan, change nothing.
    if (String(body.mode || "") === "plan") {
      prompt = `Plan mode: do not make changes this reply. Answer with a short,\nordered implementation plan (files, steps, risks) the user can approve\nbefore anything is built.\n\n---\n\n${prompt}`;
    }

    // Media listed with this message: validated against the on-disk store so
    // a missing file fails the request instead of degrading silently.
    let attachmentRefs: AttachmentRef[] = [];
    const listed = body.attachments;
    if (Array.isArray(listed)) {
      if (listed.length > MAX_ATTACHMENTS_PER_MESSAGE) {
        fail(400, `A message can carry at most ${MAX_ATTACHMENTS_PER_MESSAGE} attachments.`);
      }
      for (const entry of listed as Record<string, unknown>[]) {
        const kind = String(entry.kind || "");
        const ref = String(entry.ref || "");
        if (!ATTACHMENT_KINDS[kind] || !isValidAttachmentName(ref)) fail(400, "Attachment reference is invalid.");
        if (!store.readAttachment(ref)) fail(400, "Attachment file is missing.");
        attachmentRefs.push({ kind, ref });
      }
    }

    store.append(conversationId, "user", prompt, attachmentRefs.length ? attachmentRefs : undefined);
    notifyConversation(conversationId, "user");
    const config = options.getConfig();
    // Precedence where this server has the scopes: the composer's choice for
    // this message, then the message's directive, then the global setting.
    const thinking = resolveThinking(body.thinking, directive, config.thinkingLevel);
    const history = store
      .messages(conversationId)
      .slice(-Math.max(config.historyMessages, 2))
      .map(({ role, content }) => ({ role, content }));
    if (attachmentRefs.length) {
      applyMedia(history, attachmentRefs
        .map((entry) => resolveAttachment({ kind: entry.kind, ref: entry.ref }))
        .filter((entry): entry is ResolvedAttachment => entry !== null));
    }
    const outline = options.workspaceRoot && config.sendWorkspaceOutline
      ? workspaceOutline(options.workspaceRoot, config.privacyExclusions || [])
      : null;
    const packed = packMessages({
      system: SYSTEM_PROMPT,
      outline,
      history,
      budgetTokens: config.contextBudgetTokens,
      historyMessages: config.historyMessages,
    });
    const modelOverride = String(body.model || "").trim();
    try {
      const reply = await callRouter(
        config,
        packed.messages,
        fetchImpl,
        modelOverride || undefined,
        thinking ? thinking.level : null,
      );
      store.append(conversationId, "assistant", reply.answer);
      notifyConversation(conversationId, "assistant");
      store.logRequest({
        created_at: Date.now() / 1000,
        conversation_id: conversationId,
        model: String(reply.meta.model || modelOverride || config.model),
        provider: String(reply.meta.provider || "router"),
        status: "ok",
        latency_ms: Number(reply.meta.latency_ms || 0),
        prompt_tokens: (reply.meta.prompt_tokens as number) ?? null,
        completion_tokens: (reply.meta.completion_tokens as number) ?? null,
        total_tokens: (reply.meta.total_tokens as number) ?? null,
        error: "",
      });
      return {
        answer: reply.answer,
        meta: {
          ...reply.meta,
          context_tokens: packed.estimatedTokens,
          context_trimmed: packed.trimmedMessages,
          thinking: thinking
            ? { level: thinking.level, scope: thinking.scope, note: thinkingNote(thinking.level) }
            : null,
        },
      };
    } catch (error) {
      const failure = error as Error & { latency?: number };
      store.logRequest({
        created_at: Date.now() / 1000,
        conversation_id: conversationId,
        model: modelOverride || config.model,
        provider: "router / unknown",
        status: "error",
        latency_ms: failure.latency || 0,
        prompt_tokens: null,
        completion_tokens: null,
        total_tokens: null,
        error: failure.message.slice(0, 500),
      });
      const wrapped = new Error(failure.message) as Error & { status?: number; meta?: Record<string, unknown> };
      wrapped.status = 502;
      wrapped.meta = { latency_ms: failure.latency || 0 };
      throw wrapped;
    }
  }

  const handler = async (request: http.IncomingMessage, response: http.ServerResponse) => {
    const url = new URL(request.url || "/", "http://127.0.0.1");
    const method = (request.method || "GET").toUpperCase();
    const routePath = url.pathname;

    /** A page on another origin must not register or start a process here. */
    const sameOrigin = (): boolean => {
      const origin = String(request.headers.origin || "").trim();
      if (!origin) return true;
      try {
        const parsed = new URL(origin);
        return parsed.host.toLowerCase() === String(request.headers.host || "").toLowerCase();
      } catch {
        return false;
      }
    };
    const mcpWritable = (): boolean => {
      if (sameOrigin()) return true;
      sendJson(response, 403, {
        ok: false,
        error: "A page from another origin cannot change MCP servers.",
      });
      return false;
    };
    const permissionsWritable = (): boolean => {
      if (sameOrigin()) return true;
      sendJson(response, 403, {
        ok: false,
        error: "A page from another origin cannot change permission rules.",
      });
      return false;
    };
    /** A saved deny blocks a route a person clicks too; the `ask` scope does
       not, because the click on that route is the approval. */
    const policyDenial = (action: PermitAction, target: string, audit = true): string | null =>
      permissions.deniedForUser(action, target, activeProject() || "", audit);
    const mcpFailed = (error: unknown): void => {
      const status = error instanceof McpError ? error.status : 502;
      sendJson(response, status, { ok: false, error: (error as Error).message });
    };
    /** Node child-process runner used by the permission-gated git context. */
    const execFileAsync = promisify(nodeExecFile);
    /** Permission-gated git operations (desktop parity). */
    const gitRunner = (args: readonly string[], gitOptions?: { cwd?: string; timeoutMs?: number }) => {
      const root = gitOptions?.cwd ?? requireRoot(options);
      return execFileAsync("git", args, { cwd: root, timeoutMs: gitOptions?.timeoutMs, maxBuffer: 5 * 1024 * 1024 } as any) as any as Promise<GitExecution>;
    };
    const getGitCtx = (): GitContext => ({
      root: requireRoot(options),
      git: gitRunner,
      policyDenial,
    });
    const configPayload = (config: StudioConfig) => ({
      base_url: config.routerBaseUrl,
      model: config.model,
      has_api_key: Boolean(config.apiKey),
      context_budget_tokens: config.contextBudgetTokens,
      history_messages: config.historyMessages,
      send_workspace_outline: config.sendWorkspaceOutline,
      privacy_exclusions: config.privacyExclusions || [],
      thinking_level: parseThinkingLevel(config.thinkingLevel) || "",
      run_thinking_level: config.runThinkingLevel || "",
      agent_model: config.agentModel || "",
      fallback_models: config.fallbackModels || [],
      daily_budget_usd: config.dailyBudgetUsd || 0,
      max_concurrent_runs: config.maxConcurrentRuns || 2,
      run_token_budget: config.runTokenBudget || 0,
      adaptive_routing: Boolean(config.adaptiveRouting),
      cheap_model: config.cheapModel || "",
      strong_model: config.strongModel || "",
      openai_base_url: config.openaiBaseUrl || "https://api.openai.com/v1",
      has_openai_key: Boolean(config.openaiApiKey),
      search_provider: config.searchProvider || "",
      has_search_key: Boolean(config.searchApiKey),
      command_presets: config.commandPresets || [],
      language_servers: config.languageServers || [],
      notifications: config.notifications || {
        desktop_alerts: false,
        sound_on_complete: false,
        stream_errors: true,
        workflow_notices: true,
      },
      account: config.account || {
        display_name: "Workspace User",
        handle: "",
        email: "",
        role: "Developer",
      },
      terminal_shell: config.terminalShell || "",
      terminal_cwd: config.terminalCwd || "",
      keychain: "off",
      embedded: true,
    });
    try {
      if (method === "GET" && (routePath === "/" || routePath.startsWith("/static/"))) {
        serveStatic(response, routePath);
        return;
      }

      if (routePath === "/api/health" && method === "GET") {
        sendJson(response, 200, {
          ok: true,
          mode: "web",
          embeddable: true,
          workspace: options.workspaceRoot || null,
          version: "4.19.0",
        });
        return;
      }

      if (routePath === "/api/ready" && method === "GET") {
        sendJson(response, 200, { ok: true, ready: true });
        return;
      }

      if (routePath === "/api/capabilities" && method === "GET") {
        sendJson(response, 200, embeddedCapabilities());
        return;
      }

      if (routePath === "/api/config") {
        if (method === "GET") {
          if (policyDenial("settings", "")) {
            sendJson(response, 403, { ok: false, error: policyDenial("settings", "") });
            return;
          }
          sendJson(response, 200, configPayload(options.getConfig()));
          return;
        }
        if (method === "POST") {
          if (policyDenial("settings", "")) {
            sendJson(response, 403, { ok: false, error: policyDenial("settings", "") });
            return;
          }
          if (!options.updateConfig) {
            sendJson(response, 400, { ok: false, error: "Settings updates are not enabled on this server." });
            return;
          }
          const body = await readBody(request);
          const updated = options.updateConfig(body);
          sendJson(response, 200, { ok: true, ...configPayload(updated) });
          return;
        }
      }

      if (routePath === "/api/config/forget" && method === "POST") {
        if (!options.forgetConfigKey) {
          sendJson(response, 400, { ok: false, error: "Key removal is not enabled on this server." });
          return;
        }
        const body = await readBody(request);
        const updated = options.forgetConfigKey(String(body.field || ""));
        sendJson(response, 200, { ok: true, ...configPayload(updated) });
        return;
      }

      if (routePath === "/api/extensions/providers" && method === "GET") {
        sendJson(response, 200, { ok: true, presets: [] });
        return;
      }

      if (routePath === "/api/providers" && method === "GET") {
        sendJson(response, 200, { ok: true, ...providerStore.list() });
        return;
      }
      if (routePath === "/api/providers" && method === "POST") {
        const body = await readBody(request);
        try {
          const provider = providerStore.create({
            name: typeof body.name === "string" ? body.name : "",
            base_url: typeof body.base_url === "string" ? body.base_url : "",
            api_key: typeof body.api_key === "string" ? body.api_key : "",
            model: typeof body.model === "string" ? body.model : "",
          });
          sendJson(response, 200, { ok: true, provider });
        } catch (error) {
          sendJson(response, 400, { ok: false, error: (error as Error).message });
        }
        return;
      }
      const providerActionMatch = routePath.match(/^\/api\/providers\/([^/]+)\/(activate|test|delete)$/);
      if (providerActionMatch && method === "POST") {
        const id = decodeURIComponent(providerActionMatch[1]);
        const action = providerActionMatch[2];
        if (action === "activate") {
          const activated = providerStore.activate(id);
          if (!activated) {
            sendJson(response, 404, { ok: false, error: "Provider not found." });
            return;
          }
          if (options.updateConfig) {
            options.updateConfig({
              base_url: activated.base_url,
              model: activated.model || "auto",
              ...(activated.api_key ? { api_key: activated.api_key } : {}),
            });
          }
          sendJson(response, 200, { ok: true, id, active: id });
          return;
        }
        if (action === "test") {
          try {
            const result = await providerStore.test(id, fetchImpl);
            sendJson(response, result.ok ? 200 : 502, result);
          } catch (error) {
            sendJson(response, 404, { ok: false, error: (error as Error).message });
          }
          return;
        }
        if (action === "delete") {
          const removed = providerStore.remove(id);
          sendJson(response, removed ? 200 : 404, removed ? { ok: true } : { ok: false, error: "Provider not found." });
          return;
        }
      }
      const providerUpdateMatch = routePath.match(/^\/api\/providers\/([^/]+)$/);
      if (providerUpdateMatch && method === "POST") {
        const id = decodeURIComponent(providerUpdateMatch[1]);
        const body = await readBody(request);
        const updated = providerStore.update(id, {
          name: typeof body.name === "string" ? body.name : undefined,
          base_url: typeof body.base_url === "string" ? body.base_url : undefined,
          api_key: typeof body.api_key === "string" ? body.api_key : undefined,
          model: typeof body.model === "string" ? body.model : undefined,
        });
        sendJson(response, updated ? 200 : 404, updated ? { ok: true, provider: updated } : { ok: false, error: "Provider not found." });
        return;
      }

      /* integrations ------------------------------------------------ */
      if (routePath === "/api/integrations" && method === "GET") {
        const cfg = options.getConfig();
        const data = await integrationRegistry.inventory(
          {
            routerBaseUrl: cfg.routerBaseUrl,
            hasRouterKey: Boolean(cfg.apiKey),
            model: cfg.model,
            hasOpenaiKey: Boolean(cfg.openaiApiKey),
            openaiBaseUrl: cfg.openaiBaseUrl || "https://api.openai.com/v1",
            searchProvider: cfg.searchProvider || "",
            hasSearchKey: Boolean(cfg.searchApiKey),
            workspaceRoot: options.workspaceRoot,
            mcpServers: mcp.list().map((s) => ({
              name: String(s.name || ""),
              transport: String(s.transport || "stdio"),
              tools: Number(s.tools) || 0,
              connected: Boolean(s.connected),
            })),
            providers: providerStore.list().providers,
          },
          fetchImpl,
        );
        sendJson(response, 200, { ok: true, ...data });
        return;
      }
      if (routePath === "/api/integrations" && method === "POST") {
        try {
          const integration = integrationRegistry.upsert(await readBody(request));
          sendJson(response, 200, { ok: true, integration: { ...integration, token: undefined, webhook_secret: undefined, auth: { configured: Boolean(integration.token || integration.webhook_secret) } } });
        } catch (error) {
          sendJson(response, 400, { ok: false, error: (error as Error).message });
        }
        return;
      }
      if (routePath === "/api/integrations/logs" && method === "GET") {
        const filterId = url.searchParams.get("integration") || "";
        const limit = Math.max(1, Math.min(200, Number(url.searchParams.get("limit")) || 100));
        sendJson(response, 200, { ok: true, entries: integrationRegistry.logs(filterId, limit) });
        return;
      }
      const intCredMatch = routePath.match(/^\/api\/integrations\/([^/]+)\/(token|secret)\/forget$/);
      if (intCredMatch && method === "POST") {
        try {
          integrationRegistry.forgetCredential(
            decodeURIComponent(intCredMatch[1]),
            intCredMatch[2] === "token" ? "token" : "webhook_secret",
          );
          sendJson(response, 200, { ok: true });
        } catch (error) {
          sendJson(response, 404, { ok: false, error: (error as Error).message });
        }
        return;
      }
      const intWebhookMatch = routePath.match(/^\/api\/integrations\/([^/]+)\/webhook\/test$/);
      if (intWebhookMatch && method === "POST") {
        try {
          const result = await integrationRegistry.testWebhook(decodeURIComponent(intWebhookMatch[1]), fetchImpl);
          sendJson(response, result.ok ? 200 : 502, { ok: result.ok, detail: result.detail, error: result.ok ? undefined : result.detail });
        } catch (error) {
          sendJson(response, 400, { ok: false, error: (error as Error).message });
        }
        return;
      }
      const intSqliteMatch = routePath.match(/^\/api\/integrations\/([^/]+)\/sqlite\/schema$/);
      if (intSqliteMatch && method === "GET") {
        try {
          const schema = await integrationRegistry.sqliteSchema(decodeURIComponent(intSqliteMatch[1]), options.workspaceRoot);
          sendJson(response, 200, { ok: true, schema });
        } catch (error) {
          sendJson(response, 400, { ok: false, error: (error as Error).message });
        }
        return;
      }
      const intActionMatch = routePath.match(/^\/api\/integrations\/([^/]+)\/(test|enable|remove)$/);
      if (intActionMatch && method === "POST") {
        const id = decodeURIComponent(intActionMatch[1]);
        const action = intActionMatch[2];
        if (action === "test") {
          try {
            const result = await integrationRegistry.test(id, fetchImpl, options.workspaceRoot);
            sendJson(response, result.ok ? 200 : 502, { ok: result.ok, detail: result.detail, error: result.ok ? undefined : result.detail });
          } catch (error) {
            sendJson(response, 400, { ok: false, error: (error as Error).message });
          }
          return;
        }
        if (action === "enable") {
          const body = await readBody(request);
          try {
            const entry = integrationRegistry.setEnabled(id, body.enabled !== false);
            sendJson(response, 200, { ok: true, enabled: entry.enabled });
          } catch (error) {
            sendJson(response, 404, { ok: false, error: (error as Error).message });
          }
          return;
        }
        if (action === "remove") {
          const removed = integrationRegistry.remove(id);
          sendJson(response, removed ? 200 : 404, removed ? { ok: true } : { ok: false, error: "Integration not found." });
          return;
        }
      }

      /* stats ------------------------------------------------------- */
      if (routePath === "/api/stats" && method === "GET") {
        const allConversations = store.list(null, { includeArchived: true });
        const activeConversations = allConversations.filter((c) => c.archived !== true);
        const archivedConversations = allConversations.filter((c) => c.archived === true);
        const allProjects = projectsStore.read().projects;
        const activeProjects = allProjects.filter((p) => !p.archived);
        const archivedProjects = allProjects.filter((p) => p.archived);
        const totalThreads = activeConversations.filter((c) => Boolean(c.project_id)).length;
        const totalIndependentChats = activeConversations.filter((c) => !c.project_id).length;
        const artifactCount = options.workspaceRoot && fs.existsSync(options.workspaceRoot)
          ? listArtifacts(options.workspaceRoot).count
          : 0;
        sendJson(response, 200, {
          ok: true,
          total_chats: activeConversations.length,
          total_projects: activeProjects.length,
          total_threads: totalThreads,
          total_independent_chats: totalIndependentChats,
          total_artifacts: artifactCount,
          archived_chats: archivedConversations.length,
          archived_projects: archivedProjects.length,
        });
        return;
      }

      if (routePath === "/api/marketplace/themes/active" && method === "GET") {
        sendJson(response, 200, { ok: true, theme: null });
        return;
      }

      if (routePath === "/api/conversations" && method === "GET") {
        const scope = url.searchParams.get("scope");
        const includeArchived = url.searchParams.get("include_archived") === "1";
        const archivedOnly = url.searchParams.get("archived") === "1";
        sendJson(
          response,
          200,
          store.list(scope === "all" ? null : activeProject(), { includeArchived, archivedOnly }),
        );
        return;
      }
      if (routePath === "/api/conversations" && method === "POST") {
        const body = await readBody(request);
        const requestedProject = body.project_id === undefined
          ? activeProject()
          : body.project_id === null || body.project_id === ""
            ? null
            : String(body.project_id);
        sendJson(response, 200, store.create(String(body.title || "New thread"), requestedProject));
        return;
      }
      const convUpdateMatch = routePath.match(/^\/api\/conversations\/([^/]+)\/update$/);
      if (convUpdateMatch && method === "POST") {
        const body = await readBody(request);
        const updated = store.update(decodeURIComponent(convUpdateMatch[1]), {
          title: typeof body.title === "string" ? body.title : undefined,
          project_id: body.project_id === undefined ? undefined : (body.project_id === null ? null : String(body.project_id)),
          archived: typeof body.archived === "boolean" ? body.archived : undefined,
          token_budget: body.token_budget === undefined ? undefined : (body.token_budget === null ? null : Number(body.token_budget)),
        });
        sendJson(response, updated ? 200 : 404, updated ? { ok: true, conversation: updated } : { ok: false, error: "Conversation not found." });
        return;
      }

      if (routePath === "/api/events" && method === "GET") {
        response.writeHead(200, {
          "Content-Type": "text/event-stream; charset=utf-8",
          "Cache-Control": "no-store",
          "X-Content-Type-Options": "nosniff",
        });
        // 15 s heartbeat keeps proxies from closing idle connections.
        const heartbeat = setInterval(() => { try { response.write(": keepalive\n\n"); } catch { /* closed */ } }, 15000);
        eventClients.add(response);
        request.on("close", () => {
          clearInterval(heartbeat);
          eventClients.delete(response);
        });
        return;
      }

      if (routePath === "/api/attachments" && method === "POST") {
        const body = await readBody(request);
        const kind = String(body.kind || "");
        const dataUrl = String(body.data_url || "");
        const rules = ATTACHMENT_KINDS[kind];
        if (!rules) { sendJson(response, 400, { ok: false, error: "Attachment kind must be image, audio or video." }); return; }
        const sep = dataUrl.indexOf(";base64,");
        const mime = sep > 0 ? dataUrl.slice(5, sep) : "";
        const payload = sep > 0 ? dataUrl.slice(sep + 8) : "";
        if (!rules.mimes.includes(mime)) {
          sendJson(response, 400, { ok: false, error: `${kind} attachments must use one of: ${rules.mimes.join(", ")}.` });
          return;
        }
        if (!payload || payload.length % 4 === 1 || !/^[A-Za-z0-9+/=]+$/.test(payload)) {
          sendJson(response, 400, { ok: false, error: "The attachment payload is not valid base64." });
          return;
        }
        const bytes = Buffer.from(payload, "base64");
        if (!bytes.length) { sendJson(response, 400, { ok: false, error: "The attachment payload is empty." }); return; }
        if (bytes.length > rules.bytes) {
          sendJson(response, 400, { ok: false, error: `${kind} attachments are limited to ${Math.floor(rules.bytes / (1024 * 1024))} MiB.` });
          return;
        }
        const ext = ATTACHMENT_EXTENSIONS[mime];
        const attachment = store.saveAttachment(kind, ext, bytes);
        sendJson(response, 200, {
          attachment: { ...attachment, size: bytes.length, mime },
        });
        return;
      }

      const attachmentMatch = routePath.match(/^\/attachments\/([^/]+)$/);
      if (attachmentMatch && method === "GET") {
        const ref = decodeURIComponent(attachmentMatch[1]);
        const bytes = store.readAttachment(ref);
        if (!bytes) { sendJson(response, 404, { ok: false, error: "Attachment not found." }); return; }
        const mime = ATTACHMENT_MIME_FOR_EXT[ref.split(".")[1]] || "application/octet-stream";
        response.writeHead(200, {
          "Content-Type": mime,
          "Cache-Control": "private, max-age=3600",
          "X-Content-Type-Options": "nosniff",
        });
        response.end(bytes);
        return;
      }

      const messageMatch = routePath.match(/^\/api\/conversations\/([^/]+)\/messages$/);
      if (messageMatch && method === "GET") {
        const id = decodeURIComponent(messageMatch[1]);
        if (!store.has(id)) {
          sendJson(response, 404, { ok: false, error: "Conversation not found." });
          return;
        }
        sendJson(response, 200, store.messages(id).map(({ role, content, attachments }) => ({
          role, content,
          attachments: attachments && attachments.length ? attachments : undefined,
        })));
        return;
      }

      const deleteMatch = routePath.match(/^\/api\/conversations\/([^/]+)\/delete$/);
      if (deleteMatch && method === "POST") {
        const removed = store.remove(decodeURIComponent(deleteMatch[1]));
        sendJson(response, removed ? 200 : 404, removed ? { ok: true } : { ok: false, error: "Conversation not found." });
        return;
      }

      if (routePath === "/api/usage" && method === "GET") {
        sendJson(response, 200, store.usage(url.searchParams));
        return;
      }

      /* agent runs --------------------------------------------- */
      if (routePath === "/api/runs" && method === "GET") {
        sendJson(response, 200, { runs: runsStore.list().map((run) => agentRuntime.summary(run)) });
        return;
      }
      if (routePath === "/api/runs" && method === "POST") {
        const body = await readBody(request);
        // Desktop parity: a run may only promise MCP tools when there is an
        // enabled server to answer, otherwise the checkbox is an empty promise.
        if (body.allowMcp && !mcp.list().some((server) => server.enabled)) {
          sendJson(response, 400, {
            ok: false,
            error: "Register an enabled MCP server before starting a run that may call one.",
          });
          return;
        }
        const result = agentRuntime.create({
          goal: body.goal,
          allowWrites: body.allowWrites,
          allowCommands: body.allowCommands,
          autoApprove: body.autoApprove,
          maxSteps: Number(body.maxSteps) || DEFAULT_MAX_STEPS,
          projectId: activeProject() || "",
          profile: body.profile,
          mode: body.mode,
          crew: body.crew,
          stagePolicy: body.stagePolicy,
          stageMaxSteps: body.stageMaxSteps,
          allowMcp: body.allowMcp,
          thinking: body.thinking,
        });
        if (!result.ok) {
          sendJson(response, result.status || 400, { ok: false, error: result.error });
          return;
        }
        sendJson(response, 200, { ok: true, run: { id: result.id, status: "running" } });
        return;
      }
      const runSegments = routePath.startsWith("/api/runs/")
        ? routePath.slice("/api/runs/".length).split("/").filter(Boolean)
        : null;
      if (!runSegments) {
        if (routePath === "/api/crew-templates" && method === "GET") {
          sendJson(response, 200, { ok: true, templates: agentRuntime.listCrewTemplates() });
          return;
        }
        if (routePath === "/api/crew-templates" && method === "POST") {
          const body = await readBody(request);
          const roster = (body.crew ?? body.roles ?? []) as string[];
          const result = agentRuntime.saveCrewTemplate(roster);
          if (!result.ok) {
            sendJson(response, 400, { ok: false, error: result.error });
            return;
          }
          sendJson(response, 200, { ok: true, name: result.name });
          return;
        }
        const templateSegments = routePath.match(/^\/api\/crew-templates\/([^/]+)$/);
        if (templateSegments && method === "DELETE") {
          const result = agentRuntime.deleteCrewTemplate(templateSegments[1]);
          sendJson(
            response,
            result.ok ? 200 : 404,
            result.ok ? { ok: true } : { ok: false, error: result.error },
          );
          return;
        }
      }
      if (runSegments && runSegments.length === 1 && method === "GET") {
        sendRunDetail(response, decodeURIComponent(runSegments[0]));
        return;
      }
      if (runSegments && runSegments.length === 2 && method === "POST") {
        const id = decodeURIComponent(runSegments[0]);
        const body = await readBody(request);
        if (runSegments[1] === "approve") {
          if (typeof body.approve !== "boolean") {
            sendJson(response, 400, { ok: false, error: "Provide approve: true or false." });
            return;
          }
          const result = await agentRuntime.approve(id, body.approve);
          sendJson(
            response,
            // A refusal keeps the status the runtime chose: a saved deny is a
            // 403 even when the run it was saved against has finished.
            result.ok ? 200 : (result.code ?? 409),
            result.ok ? { ok: true, status: result.status } : { ok: false, error: result.error },
          );
          return;
        }
        if (runSegments[1] === "resume") {
          const result = await agentRuntime.resumeRun(id);
          sendJson(
            response,
            result.ok ? 200 : 409,
            result.ok ? { ok: true, status: result.status } : { ok: false, error: result.error },
          );
          return;
        }
        if (runSegments[1] === "cancel") {
          const result = agentRuntime.cancel(id);
          sendJson(response, result.ok ? 200 : 400, result.ok ? { ok: true, status: result.status } : { ok: false, error: result.error });
          return;
        }
      }
      if (
        runSegments && runSegments.length === 4 && method === "POST" &&
        runSegments[1] === "steps" && runSegments[3] === "restore"
      ) {
        const result = agentRuntime.restoreStep(decodeURIComponent(runSegments[0]), Number(runSegments[2]));
        sendJson(response, result.ok ? 200 : 400, result.ok ? { ok: true } : { ok: false, error: result.error });
        return;
      }

      /* skills ---------------------------------------------------- */
      if (routePath === "/api/skills" && method === "GET") {
        const disabled = new Set(skillsState.read().disabled);
        const skills = discoverSkills(skillRoots()).map(({ id, name, description, path: skillPath, source, error }) => ({
          id,
          name,
          description,
          path: skillPath,
          source,
          error,
          enabled: !disabled.has(id),
        }));
        sendJson(response, 200, { ok: true, skills });
        return;
      }

      const skillStateMatch = routePath.match(/^\/api\/skills\/([^/]+)\/state$/);
      if (skillStateMatch && method === "POST") {
        const body = await readBody(request);
        const id = decodeURIComponent(skillStateMatch[1]);
        const enabled = body.enabled !== false;
        const state = skillsState.read();
        const disabled = new Set(state.disabled);
        if (enabled) disabled.delete(id);
        else disabled.add(id);
        skillsState.write({ disabled: [...disabled] });
        sendJson(response, 200, { ok: true, id, enabled });
        return;
      }

      const skillMatch = routePath.match(/^\/api\/skills\/([^/]+)$/);
      if (skillMatch && method === "GET") {
        const id = decodeURIComponent(skillMatch[1]);
        const skill = discoverSkills(skillRoots()).find((entry) => entry.id === id);
        if (!skill) {
          sendJson(response, 404, { ok: false, error: "No such skill." });
          return;
        }
        const enabled = !skillsState.read().disabled.includes(id);
        if (skill.error) {
          sendJson(response, 422, { ok: false, error: skill.error });
          return;
        }
        sendJson(response, 200, {
          ok: true,
          skill: { id, name: skill.name, description: skill.description, body: skill.body, path: skill.path, source: skill.source, enabled },
        });
        return;
      }

      /* projects (desktop parity; JSON file instead of SQLite) ------- */
      if (routePath === "/api/projects" && method === "GET") {
        sendJson(response, 200, { ok: true, active: activeProject(), projects: projectsStore.read().projects });
        return;
      }
      if (routePath === "/api/projects" && method === "POST") {
        const body = await readBody(request);
        const name = cleanTitle(String(body.name || ""));
        if (!name) {
          sendJson(response, 400, { ok: false, error: "A project needs a name." });
          return;
        }
        const folder = String(body.folder ?? body.folder_path ?? "").slice(0, 4000);
        const now = Date.now() / 1000;
        const project: ProjectRecord = {
          id: randomUUID(), name, folder, folder_path: folder,
          created_at: now, updated_at: now, archived: false,
        };
        const data = projectsStore.read();
        data.projects.push(project);
        if (!data.active) data.active = project.id;
        projectsStore.write(data);
        sendJson(response, 201, { ok: true, id: project.id, name, project });
        return;
      }

      const projectActivate = routePath.match(/^\/api\/projects\/([^/]+)\/activate$/);
      if (projectActivate && method === "POST") {
        const id = decodeURIComponent(projectActivate[1]);
        const data = projectsStore.read();
        const project = data.projects.find((entry) => entry.id === id);
        if (!project) {
          sendJson(response, 404, { ok: false, error: "No such project." });
          return;
        }
        data.active = id;
        projectsStore.write(data);
        // The folder still belongs to VS Code's own open folder.
        const workspace = project.folder && options.workspaceRoot && path.resolve(project.folder) === path.resolve(options.workspaceRoot)
          ? { open: true, name: path.basename(options.workspaceRoot), path: options.workspaceRoot }
          : { open: false };
        sendJson(response, 200, { ok: true, id, name: project.name, workspace });
        return;
      }

      const projectUpdate = routePath.match(/^\/api\/projects\/([^/]+)\/update$/);
      if (projectUpdate && method === "POST") {
        const id = decodeURIComponent(projectUpdate[1]);
        const body = await readBody(request);
        const data = projectsStore.read();
        const project = data.projects.find((entry) => entry.id === id);
        if (!project) {
          sendJson(response, 404, { ok: false, error: "No such project." });
          return;
        }
        if (typeof body.name === "string" && cleanTitle(body.name)) project.name = cleanTitle(body.name);
        if (typeof body.folder === "string") { project.folder = body.folder.slice(0, 4000); project.folder_path = project.folder; }
        if (typeof body.folder_path === "string") { project.folder = body.folder_path.slice(0, 4000); project.folder_path = project.folder; }
        if (typeof body.archived === "boolean") {
          project.archived = body.archived;
          // Never leave the UI pointed at an archived project.
          if (body.archived && data.active === id) data.active = "";
        }
        project.updated_at = Date.now() / 1000;
        projectsStore.write(data);
        sendJson(response, 200, { ok: true, id });
        return;
      }

      const projectDelete = routePath.match(/^\/api\/projects\/([^/]+)\/delete$/);
      if (projectDelete && method === "POST") {
        const id = decodeURIComponent(projectDelete[1]);
        const data = projectsStore.read();
        const before = data.projects.length;
        data.projects = data.projects.filter((entry) => entry.id !== id);
        if (data.projects.length === before) {
          sendJson(response, 404, { ok: false, error: "No such project." });
          return;
        }
        if (data.active === id) data.active = "";
        projectsStore.write(data);
        // Threads cascade with their project, like the desktop's foreign key.
        store.removeProject(id);
        sendJson(response, 200, { ok: true, active: activeProject() });
        return;
      }

      /* workflows --------------------------------------------------- */
      if (routePath === "/api/workflows" && method === "GET") {
        sendJson(response, 200, { ok: true, workflows: workflowsStore.read().workflows });
        return;
      }
      if (routePath === "/api/workflows" && method === "POST") {
        const body = await readBody(request);
        const name = cleanTitle(String(body.name || ""));
        const prompt = String(body.prompt || "").slice(0, 4000);
        const skill = String(body.skill || "").slice(0, 160);
        if (!name || !prompt) {
          sendJson(response, 400, { ok: false, error: "A workflow needs a name and a prompt." });
          return;
        }
        const data = workflowsStore.read();
        const requestedId = String(body.id || "");
        const known = requestedId && data.workflows.some((entry) => entry.id === requestedId);
        const id = known ? requestedId : randomUUID();
        data.workflows = data.workflows.filter((entry) => entry.id !== id);
        data.workflows.push({ id, name, prompt, skill });
        data.workflows.sort((a, b) => a.name.toLowerCase().localeCompare(b.name.toLowerCase()));
        workflowsStore.write(data);
        sendJson(response, 200, { ok: true, id });
        return;
      }
      const workflowDelete = routePath.match(/^\/api\/workflows\/([^/]+)\/delete$/);
      if (workflowDelete && method === "POST") {
        const id = decodeURIComponent(workflowDelete[1]);
        const data = workflowsStore.read();
        const before = data.workflows.length;
        data.workflows = data.workflows.filter((entry) => entry.id !== id);
        if (data.workflows.length === before) {
          sendJson(response, 404, { ok: false, error: "No such workflow." });
          return;
        }
        workflowsStore.write(data);
        sendJson(response, 200, { ok: true });
        return;
      }

      /* thinking levels: id, the effort each sends and what it does ------ */
      if (routePath === "/api/thinking/levels" && method === "GET") {
        sendJson(response, 200, {
          ok: true,
          levels: THINKING_LEVELS.map((id) => ({
            id,
            effort: thinkingEffort(id),
            description: thinkingNote(id),
          })),
        });
        return;
      }

      /* MCP: the desktop's stdio subset ------------------------------- */
      /* permissions -------------------------------------------------- */
      if (routePath === "/api/permissions" && method === "GET") {
        sendJson(response, 200, { ok: true, actions: PERMIT_ACTIONS, rules: permissions.rules() });
        return;
      }
      if (routePath === "/api/permissions/audit" && method === "GET") {
        const limit = Math.max(1, Math.min(200, Number(url.searchParams.get("limit")) || 50));
        sendJson(response, 200, { ok: true, entries: permissions.audit(limit) });
        return;
      }
      if (routePath === "/api/permissions/grant" && method === "POST") {
        if (!permissionsWritable()) return;
        const body = await readBody(request);
        try {
          const rule = permissions.grant(body, activeProject() || "");
          sendJson(response, 200, { ok: true, rule });
        } catch (error) {
          sendJson(response, 400, { ok: false, error: (error as Error).message });
        }
        return;
      }
      /* The safety release: cancel every live run and close every warm MCP
         session. Deliberately not policy-gated — a deny rule must never hold
         the release shut — but every firing is audited, as on the desktop. */
      if (routePath === "/api/emergency-stop" && method === "POST") {
        if (!permissionsWritable()) return;
        const runs = agentRuntime.cancelAll();
        const servers = await mcp.disconnectAll();
        const detail = `stopped ${runs.length} live run${runs.length === 1 ? "" : "s"} and ${servers.length} MCP session${servers.length === 1 ? "" : "s"}`;
        permissions.record("emergency-stop", "", "allow", "session", activeProject() || "", detail);
        sendJson(response, 200, { ok: true, runs, terminals: [], mcp: servers, message: detail });
        return;
      }
      if (routePath === "/api/permissions/revoke" && method === "POST") {
        if (!permissionsWritable()) return;
        const body = await readBody(request);
        try {
          const removed = permissions.revoke(body, activeProject() || "");
          sendJson(response, 200, { ok: true, removed });
        } catch (error) {
          sendJson(response, 400, { ok: false, error: (error as Error).message });
        }
        return;
      }

      if (routePath === "/api/mcp" && method === "GET") {
        sendJson(response, 200, { ok: true, servers: mcp.list() });
        return;
      }
      if (routePath === "/api/mcp/health" && method === "GET") {
        sendJson(response, 200, { ok: true, servers: mcp.healthRows() });
        return;
      }
      if (routePath === "/api/mcp/logs" && method === "GET") {
        const name = String(url.searchParams.get("name") || "");
        if (!name) {
          sendJson(response, 400, { ok: false, error: "Name a server to read its log." });
          return;
        }
        sendJson(response, 200, { ok: true, name, entries: mcp.entries(name) });
        return;
      }
      if (routePath === "/api/mcp/servers" && method === "POST") {
        if (!mcpWritable()) return;
        try {
          mcp.save(await readBody(request));
          sendJson(response, 200, { ok: true });
        } catch (error) {
          mcpFailed(error);
        }
        return;
      }
      if (routePath === "/api/mcp/servers/remove" && method === "POST") {
        if (!mcpWritable()) return;
        const body = await readBody(request);
        try {
          const name = String(body.name || "");
          await mcp.remove(name);
          // Removing a server also forgets its sign-in: re-adding the same
          // name must not silently reuse a token the user meant to drop.
          oauth.forget(name);
          sendJson(response, 200, { ok: true });
        } catch (error) {
          mcpFailed(error);
        }
        return;
      }
      /* OAuth sign-in for a remote MCP server ------------------------ */
      /* The shared panel's contract, as the desktop serves it:
         GET  /api/mcp/:name/oauth/status, POST .../oauth/start,
         POST .../oauth/forget. The callback lands on the flow's own loopback
         listener, so no route here holds a code or a token. */
      const oauthRoute = /^\/api\/mcp\/([^/]+)\/oauth\/(status|start|forget)$/.exec(routePath);
      if (oauthRoute) {
        const name = decodeURIComponent(oauthRoute[1] || "");
        const what = oauthRoute[2] || "";
        const row = mcp.list().find((entry) => entry.name === name);
        if (!row) {
          sendJson(response, 404, { ok: false, error: `Unknown MCP server: ${name}` });
          return;
        }
        const transport = String(row.transport || "");
        const manual = (Array.isArray(row.headers) ? (row.headers as string[]) : [])
          .some((key) => key.toLowerCase() === "authorization");
        if (what === "status" && method === "GET") {
          // Booleans and an expiry only: a token value never reaches the panel.
          sendJson(response, 200, {
            ok: true,
            transport,
            url: String(row.url || ""),
            manual_header: manual,
            ...oauth.status(name),
          });
          return;
        }
        if (what === "start" && method === "POST") {
          if (!mcpWritable()) return;
          // Drain the panel's {approve} body so the socket stays usable.
          await readBody(request);
          if (transport === "stdio") {
            sendJson(response, 400, {
              ok: false,
              error: "A stdio server is a local program and needs no OAuth sign-in.",
            });
            return;
          }
          if (manual) {
            sendJson(response, 400, {
              ok: false,
              error: "This server carries a hand-written authorization header; remove it before signing in.",
            });
            return;
          }
          try {
            const status = await oauth.authorize({
              name,
              url: String(row.url || ""),
              openBrowser: options.openBrowser || ((target: string) => openInSystemBrowser(target)),
            });
            // The warm session was opened without a token; the next call must
            // reconnect so it carries the new one.
            await mcp.disconnect(name).catch(() => undefined);
            sendJson(response, 200, {
              ok: true,
              name,
              authorized: status.authorized,
              expires_at: status.expires_at,
              has_refresh: status.has_refresh,
              message: "Signed in. The connection carries your OAuth token now.",
            });
          } catch (error) {
            sendJson(response, 502, { ok: false, error: (error as Error).message });
          }
          return;
        }
        if (what === "forget" && method === "POST") {
          if (!mcpWritable()) return;
          await readBody(request);
          oauth.forget(name);
          await mcp.disconnect(name).catch(() => undefined);
          sendJson(response, 200, { ok: true, name, message: "OAuth session removed." });
          return;
        }
        sendJson(response, 405, { ok: false, error: `${method} is not how you ${what} an MCP sign-in.` });
        return;
      }

      if (routePath === "/api/mcp/test" && method === "POST") {
        if (!mcpWritable()) return;
        const body = await readBody(request);
        const name = String(body.name || "");
        try {
          const result = await mcp.test(name);
          sendJson(response, 200, { ok: true, server: name, ...result });
        } catch (error) {
          mcpFailed(error);
        }
        return;
      }
      if (routePath === "/api/mcp/call" && method === "POST") {
        if (!mcpWritable()) return;
        const body = await readBody(request);
        const args =
          body.arguments && typeof body.arguments === "object" && !Array.isArray(body.arguments)
            ? (body.arguments as Record<string, unknown>)
            : {};
        const denial = permissions.deniedForUser(
          "mcp_tool",
          `${String(body.server || "")}.${String(body.tool || "")}`,
          activeProject() || "",
        );
        if (denial) {
          sendJson(response, 403, { ok: false, error: denial });
          return;
        }
        try {
          const result = await mcp.call(String(body.server || ""), String(body.tool || ""), args);
          sendJson(response, 200, { ok: true, text: result.text, is_error: result.is_error });
        } catch (error) {
          mcpFailed(error);
        }
        return;
      }
      if (routePath === "/api/mcp/health/check" && method === "POST") {
        if (!mcpWritable()) return;
        const body = await readBody(request);
        try {
          const result = await mcp.check(String(body.name || ""));
          sendJson(response, 200, { ok: true, ...result });
        } catch (error) {
          mcpFailed(error);
        }
        return;
      }
      if (method === "POST" && /^\/api\/mcp\/[^/]+\/disconnect$/.test(routePath)) {
        if (!mcpWritable()) return;
        const name = decodeURIComponent(routePath.split("/")[3] || "");
        try {
          sendJson(response, 200, { ok: true, disconnected: await mcp.disconnect(name) });
        } catch (error) {
          mcpFailed(error);
        }
        return;
      }

      /* model catalog ------------------------------------------------ */
      if (routePath === "/api/models" && method === "GET") {
        const config = options.getConfig();
        const base = normalizeBaseUrl(config.routerBaseUrl);
        const netDenial = policyDenial("network", base);
        if (netDenial) {
          sendJson(response, 403, { ok: false, error: netDenial });
          return;
        }
        try {
          const headers: Record<string, string> = {};
          if (config.apiKey) headers.Authorization = `Bearer ${config.apiKey}`;
          const listResponse = await fetchImpl(`${base}/models`, {
            headers,
            signal: AbortSignal.timeout(10_000),
          });
          const text = await listResponse.text();
          if (!listResponse.ok) {
            sendJson(response, 200, {
              ok: false,
              error: `Router returned HTTP ${listResponse.status} for /models. Saving an API key may unlock the catalog.`,
              models: [],
            });
            return;
          }
          const parsed = JSON.parse(text) as { data?: unknown[] } | unknown[];
          const rows = (Array.isArray(parsed) ? parsed : parsed.data) || [];
          const models = rows
            .filter((row): row is Record<string, unknown> => Boolean(row && typeof row === "object"))
            .map((row) => ({
              id: String(row.id || ""),
              owner: String(row.owned_by || ""),
              context_window:
                Number(
                  row.context_length ??
                    row.context_window ??
                    row.max_input_tokens ??
                    (row.top_provider as { context_length?: number } | undefined)?.context_length ??
                    0,
                ) || 0,
            }))
            .filter((row) => row.id);
          sendJson(response, 200, { ok: true, error: null, models });
        } catch (error) {
          sendJson(response, 200, { ok: false, error: `Router not reachable: ${(error as Error).message}`, models: [] });
        }
        return;
      }

      /* router / gateway lifecycle ---------------------------------- */
      if (routePath === "/api/router" && method === "GET") {
        let reachable = false;
        const netDenial = policyDenial("network", routerOrigin() + "/api/ping");
        if (netDenial) {
          sendJson(response, 403, { ok: false, error: netDenial });
          return;
        }
        try {
          const ping = await fetchImpl(`${routerOrigin()}/api/ping`, { signal: AbortSignal.timeout(1500) });
          reachable = ping.ok;
        } catch {
          reachable = false;
        }
        sendJson(response, 200, { reachable, running: reachable, port: routerPort(), managed_by: "desktop" });
        return;
      }
      if (
        (routePath === "/api/router/start" || routePath === "/api/router/stop" ||
          routePath === "/api/omniroute" || routePath === "/api/omniroute/start" || routePath === "/api/omniroute/stop") &&
        method === "POST"
      ) {
        // Honest refusal: process supervision lives in the desktop binary.
        sendJson(response, 400, {
          ok: false,
          error: "Start or stop the gateway from the Sarthi Studio desktop app, or run it yourself in a terminal — the VS Code built-in server does not manage background processes.",
        });
        return;
      }

      /* open a URL in the platform browser --------------------------- */
      if (routePath === "/api/open" && method === "POST") {
        const body = await readBody(request);
        const target = String(body.url || "");
        if (!target.startsWith("http://127.0.0.1:") && !target.startsWith("http://localhost:") && !target.startsWith("https://")) {
          sendJson(response, 400, { ok: false, error: "Only http(s) URLs can be opened." });
          return;
        }
        openInSystemBrowser(target);
        sendJson(response, 200, { ok: true });
        return;
      }

      /* artifacts: every readable file in the open folder -------------- */
      if (routePath === "/api/workspace/files" && method === "GET") {
        const listing = listArtifacts(requireRoot(options));
        const files = listing.files.filter((file) =>
          !policyDenial("fs_read", file.path, false),
        );
        sendJson(response, 200, { ...listing, files, shared: [], count: files.length, shared_count: 0 });
        return;
      }

      if (routePath === "/api/workspace/download" && method === "GET") {
        const root = requireRoot(options);
        const wanted = url.searchParams.get("path") || "";
        const denial = policyDenial("fs_read", wanted);
        if (denial) {
          sendJson(response, 403, { ok: false, error: denial });
          return;
        }
        const resolved = resolveInside(root, wanted);
        if (!fs.existsSync(resolved) || fs.statSync(resolved).isDirectory()) {
          sendJson(response, 404, { ok: false, error: "File not found." });
          return;
        }
        const bytes = fs.readFileSync(resolved);
        const filename = path.basename(resolved).replace(/["\r\n]/g, "_");
        response.writeHead(200, {
          "Content-Type": "application/octet-stream",
          "Content-Disposition": `attachment; filename="${filename}"`,
          "X-Content-Type-Options": "nosniff",
        });
        response.end(bytes);
        return;
      }

      /* terminal: workspace-scoped interactive shell ------------------ */
      if (routePath === "/api/terminal/open" && method === "POST") {
        const body = await readBody(request);
        const baseRoot = requireRoot(options);
        const cfg = options.getConfig();
        const requested = String(body.cwd || cfg.terminalCwd || baseRoot).trim() || baseRoot;
        const resolvedBase = path.resolve(baseRoot);
        const target = path.resolve(resolvedBase, requested);
        if (target !== resolvedBase && !target.startsWith(resolvedBase + path.sep)) {
          sendJson(response, 403, { ok: false, error: "Terminal folder must remain inside the workspace." });
          return;
        }
        try {
          const opened = terminalManager.open(target, cfg.terminalShell || undefined);
          sendJson(response, 200, { ok: true, ...opened });
        } catch (error) {
          sendJson(response, 400, { ok: false, error: (error as Error).message });
        }
        return;
      }
      const termStreamMatch = routePath.match(/^\/api\/terminal\/([^/]+)\/stream$/);
      if (termStreamMatch && method === "GET") {
        const ok = terminalManager.stream(decodeURIComponent(termStreamMatch[1]), request, response);
        if (!ok) sendJson(response, 404, { ok: false, error: "Terminal session not found." });
        return;
      }
      const termInputMatch = routePath.match(/^\/api\/terminal\/([^/]+)\/input$/);
      if (termInputMatch && method === "POST") {
        const body = await readBody(request);
        const ok = terminalManager.write(decodeURIComponent(termInputMatch[1]), String(body.data || ""));
        sendJson(response, ok ? 200 : 404, ok ? { ok: true } : { ok: false, error: "Terminal session not found." });
        return;
      }
      const termResizeMatch = routePath.match(/^\/api\/terminal\/([^/]+)\/resize$/);
      if (termResizeMatch && method === "POST") {
        await readBody(request);
        sendJson(response, 200, { ok: true });
        return;
      }
      const termCloseMatch = routePath.match(/^\/api\/terminal\/([^/]+)\/close$/);
      if (termCloseMatch && method === "POST") {
        terminalManager.close(decodeURIComponent(termCloseMatch[1]));
        sendJson(response, 200, { ok: true });
        return;
      }

      if (routePath === "/api/test" && method === "POST") {
        const config = options.getConfig();
        try {
          const reply = await callRouter(
            config,
            [
              { role: "system", content: "Reply with the single word OK." },
              { role: "user", content: "ping" },
            ],
            fetchImpl,
          );
          sendJson(response, 200, { ok: true, message: `Router answered with ${reply.meta.model}.` });
        } catch (error) {
          sendJson(response, 502, { ok: false, error: (error as Error).message });
        }
        return;
      }

      /* chat: one shared turn runner; /api/chat answers JSON, /api/chat/stream
         (the UI's default) answers SSE frames with the same result. */
      if (routePath === "/api/chat" && method === "POST") {
        const body = await readBody(request);
        try {
          const result = await runChatTurn(body);
          sendJson(response, 200, { ok: true, answer: result.answer, meta: result.meta });
        } catch (error) {
          const failure = error as Error & { status?: number; meta?: Record<string, unknown> };
          sendJson(response, failure.status || 502, {
            ok: false,
            error: failure.message,
            meta: failure.meta || {},
          });
        }
        return;
      }

      if (routePath === "/api/chat/stream" && method === "POST") {
        const body = await readBody(request);
        response.writeHead(200, {
          "Content-Type": "text/event-stream; charset=utf-8",
          "Cache-Control": "no-store",
          "X-Content-Type-Options": "nosniff",
        });
        const frame = (payload: Record<string, unknown>) => {
          response.write(`data: ${JSON.stringify(payload)}\n\n`);
        };
        try {
          const result = await runChatTurn(body);
          if (result.answer) frame({ delta: result.answer });
          frame({ done: true, meta: result.meta });
        } catch (error) {
          const failure = error as Error & { meta?: Record<string, unknown> };
          frame({ error: failure.message, meta: failure.meta || {} });
          frame({ done: true });
        }
        response.end();
        return;
      }

      /* console bridge ------------------------------------------------ */
      if (routePath === "/api/router/console/status" && method === "GET") {
        try {
          const ping = await fetchImpl(`${routerOrigin()}/api/ping`, { signal: AbortSignal.timeout(1500) });
          if (!ping.ok) throw new Error("router offline");
          try {
            await consoleFetch("GET", "keys", undefined);
            sendJson(response, 200, { ok: true, reachable: true, authenticated: true, mode: "ready", message: "Router console is connected." });
          } catch {
            sendJson(response, 200, { ok: true, reachable: true, authenticated: false, mode: "login", message: "Sign in with the router dashboard account." });
          }
        } catch {
          sendJson(response, 200, { ok: true, reachable: false, authenticated: false, mode: "offline", message: "The router is not running." });
        }
        return;
      }

      if (routePath === "/api/router/console/login" && method === "POST") {
        const body = await readBody(request);
        const loginResponse = await fetchImpl(`${routerOrigin()}/api/auth/login`, {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ email: body.email, password: body.password }),
          signal: AbortSignal.timeout(8000),
        });
        const payload = (await loginResponse.json().catch(() => ({}))) as Record<string, unknown>;
        const token = extractToken(payload);
        if (!token) {
          sendJson(response, 401, { ok: false, error: "The router rejected those credentials." });
          return;
        }
        consoleToken = token;
        writeSessionToken(sessionFile, token);
        sendJson(response, 200, { ok: true });
        return;
      }

      if (routePath.startsWith("/api/router/console/")) {
        const adminPath = sanitizeConsolePath(routePath.slice("/api/router/console/".length));
        let payload: unknown;
        if (method !== "GET" && method !== "HEAD") payload = await readBody(request);
        try {
          const result = await consoleFetch(method, adminPath, payload);
          response.writeHead(result.status, { "Content-Type": result.contentType, "Cache-Control": "no-store" });
          response.end(result.body);
        } catch (error) {
          sendJson(response, 401, { ok: false, error: (error as Error).message });
        }
        return;
      }

      /* workspace ----------------------------------------------------- */
      if (routePath === "/api/workspace" && method === "GET") {
        const root = options.workspaceRoot || null;
        sendJson(response, 200, {
          workspace: root ? { path: root, absolute_path: root, name: path.basename(root) } : null,
          recent: root ? [root] : [],
          home: root || ".",
        });
        return;
      }

      if (routePath === "/api/workspace/open" && method === "POST") {
        const body = await readBody(request);
        const requested = String(body.path || "").trim();
        if (!options.workspaceRoot) {
          sendJson(response, 400, { ok: false, error: "No workspace directory is configured." });
          return;
        }
        const resolvedBase = path.resolve(options.workspaceRoot);
        const target = requested ? path.resolve(resolvedBase, requested) : resolvedBase;
        if (target !== resolvedBase && !target.startsWith(resolvedBase + path.sep)) {
          sendJson(response, 400, { ok: false, error: "This server restricts file browsing to the workspace folder." });
          return;
        }
        if (!fs.existsSync(target) || !fs.statSync(target).isDirectory()) {
          sendJson(response, 404, { ok: false, error: "Folder not found inside workspace." });
          return;
        }
        sendJson(response, 200, {
          ok: true,
          workspace: { path: target, absolute_path: target, name: path.basename(target) },
          recent: [target],
        });
        return;
      }

      if (routePath === "/api/workspace/pick" && method === "POST") {
        sendJson(response, 400, { ok: false, picked: false, error: "Native folder picker is unavailable in browser mode; use the workspace folder." });
        return;
      }

      if (routePath === "/api/workspace/close" && method === "POST") {
        sendJson(response, 200, { ok: true });
        return;
      }

      if (routePath === "/api/workspace/fingerprint" && method === "GET") {
        const root = options.workspaceRoot;
        let fingerprint = "none";
        if (root && fs.existsSync(root)) {
          try {
            const entries = fs.readdirSync(root, { withFileTypes: true });
            fingerprint = `${entries.length}:${entries.map((e) => e.name).sort().join(",")}`;
          } catch {
            fingerprint = "0";
          }
        }
        sendJson(response, 200, { ok: true, fingerprint });
        return;
      }

      if (routePath === "/api/workspace/drafts") {
        if (method === "GET") {
          sendJson(response, 200, { ok: true, drafts: [] });
          return;
        }
        if (method === "DELETE") {
          sendJson(response, 200, { ok: true });
          return;
        }
      }

      if (routePath === "/api/workspace/draft") {
        if (method === "GET") {
          sendJson(response, 404, { ok: false, error: "No draft saved." });
          return;
        }
        if (method === "PUT" || method === "POST" || method === "DELETE") {
          sendJson(response, 200, { ok: true });
          return;
        }
      }

      if (routePath === "/api/workspace/vcs" && method === "GET") {
        const root = options.workspaceRoot;
        if (!root || !fs.existsSync(path.join(root, ".git"))) {
          sendJson(response, 200, { ok: true, available: false, message: "This folder is not a Git repository." });
          return;
        }
        const result = await status(getGitCtx());
        if (!result.ok) {
          sendJson(response, 200, { ok: true, available: false, message: result.error });
          return;
        }
        sendJson(response, 200, { ok: true, available: true, branch: "", ahead: 0, behind: 0, changes: result.status || [] });
        return;
      }

      if (routePath === "/api/workspace/runner" && method === "GET") {
        sendJson(response, 200, { ok: true, presets: [], running: false });
        return;
      }

      if (routePath === "/api/workspace/watch" && method === "GET") {
        sendJson(response, 200, { ok: true, watching: false });
        return;
      }

      if (routePath === "/api/workspace/entries" && method === "GET") {
        const root = requireRoot(options);
        const folder = url.searchParams.get("path") || "";
        const denial = policyDenial("fs_read", folder);
        if (denial) {
          sendJson(response, 403, { ok: false, error: denial });
          return;
        }
        sendJson(response, 200, listDir(root, folder));
        return;
      }

      if (routePath === "/api/workspace/file") {
        const root = requireRoot(options);
        if (method === "GET") {
          const wanted = url.searchParams.get("path") || "";
          const denial = policyDenial("fs_read", wanted);
          if (denial) {
            sendJson(response, 403, { ok: false, error: denial });
            return;
          }
          sendJson(response, 200, readTextFile(root, wanted));
          return;
        }
        if (method === "PUT" || method === "POST") {
          const body = await readBody(request);
          const wanted = String(body.path || "");
          const denial = policyDenial("fs_write", wanted);
          if (denial) {
            sendJson(response, 403, { ok: false, error: denial });
            return;
          }
          const saved = writeTextFile(root, wanted, String(body.content ?? ""));
          notifyListeners({ type: "artifacts-changed", path: wanted, at: Date.now() / 1000 });
          sendJson(response, 200, saved);
          return;
        }
      }

      if (routePath === "/api/workspace/create" && method === "POST") {
        const root = requireRoot(options);
        const body = await readBody(request);
        const wanted = String(body.path || "");
        const denial = policyDenial("fs_write", wanted);
        if (denial) {
          sendJson(response, 403, { ok: false, error: denial });
          return;
        }
        const created = createEntry(root, wanted, body.dir === true);
        notifyListeners({ type: "artifacts-changed", path: wanted, at: Date.now() / 1000 });
        sendJson(response, 200, created);
        return;
      }

      if (routePath === "/api/workspace/rename" && method === "POST") {
        const root = requireRoot(options);
        const body = await readBody(request);
        const from = String(body.from || "");
        const to = String(body.to || "");
        // A rename touches two paths: a deny on either end blocks it.
        const denial = policyDenial("fs_write", from) || policyDenial("fs_write", to);
        if (denial) {
          sendJson(response, 403, { ok: false, error: denial });
          return;
        }
        sendJson(response, 200, renameEntry(root, from, to));
        return;
      }

      /* ---- git actions (desktop parity, permission-gated) ------------ */

      if (routePath === "/api/workspace/git/status" && method === "GET") {
        const result = await status(getGitCtx());
        if (!result.ok) {
          const status = result.error.startsWith("saved permission rule denies git")
            ? 403
            : 500;
          sendJson(response, status, { ok: false, error: result.error });
          return;
        }
        sendJson(response, 200, { ok: true, status: result.status });
        return;
      }

      if (routePath === "/api/workspace/git/log" && method === "GET") {
        const limit = Math.max(1, Math.min(200, Number(url.searchParams.get("n")) || 20));
        const result = await gitLog(getGitCtx(), limit);
        if (!result.ok) {
          const status = result.error.startsWith("saved permission rule denies git")
            ? 403
            : 500;
          sendJson(response, status, { ok: false, error: result.error });
          return;
        }
        sendJson(response, 200, { ok: true, lines: result.lines });
        return;
      }

      if (routePath === "/api/workspace/git/commit" && method === "POST") {
        const body = await readBody(request);
        const message = String(body.message || "");
        if (!message) {
          sendJson(response, 400, { ok: false, error: "Commit message required." });
          return;
        }
        const result = await commit(getGitCtx(), message);
        if (!result.ok) {
          const status = result.error.startsWith("saved permission rule denies git")
            ? 403
            : 500;
          sendJson(response, status, { ok: false, error: result.error });
          return;
        }
        sendJson(response, 200, { ok: true });
        return;
      }

      if (routePath === "/api/workspace/git/branches" && method === "GET") {
        const result = await branches(getGitCtx());
        if (!result.ok) {
          const status = result.error.startsWith("saved permission rule denies git")
            ? 403
            : 500;
          sendJson(response, status, { ok: false, error: result.error });
          return;
        }
        sendJson(response, 200, { ok: true, branches: result.branches });
        return;
      }

      /* git actions (desktop parity, permission-gated) — continuation ------ */

      if (routePath === "/api/workspace/git/reflog" && method === "GET") {
        const limit = Math.max(1, Math.min(200, Number(url.searchParams.get("n")) || 20));
        const result = await reflog(getGitCtx(), limit);
        if (!result.ok) {
          const status = result.error.startsWith("saved permission rule denies git")
            ? 403
            : 500;
          sendJson(response, status, { ok: false, error: result.error });
          return;
        }
        sendJson(response, 200, { ok: true, entries: result.entries });
        return;
      }

      if (routePath === "/api/workspace/git/undo" && method === "POST") {
        const body = await readBody(request);
        const selector = String(body.selector || "");
        if (!selector) {
          sendJson(response, 400, { ok: false, error: "Selector required (e.g. HEAD~2)." });
          return;
        }
        const result = await undo(getGitCtx(), selector);
        if (!result.ok) {
          const status = result.error.startsWith("saved permission rule denies git")
            ? 403
            : 500;
          sendJson(response, status, { ok: false, error: result.error });
          return;
        }
        sendJson(response, 200, { ok: true });
        return;
      }

      if (routePath === "/api/workspace/git/merge" && method === "POST") {
        const body = await readBody(request);
        const branch = String(body.branch || "");
        if (!branch) {
          sendJson(response, 400, { ok: false, error: "Branch required." });
          return;
        }
        const result = await merge(getGitCtx(), branch);
        if (!result.ok) {
          const status = result.error.startsWith("saved permission rule denies git")
            ? 403
            : 500;
          sendJson(response, status, { ok: false, error: result.error });
          return;
        }
        sendJson(response, 200, { ok: true });
        return;
      }

      if (routePath === "/api/workspace/git/merge/abort" && method === "POST") {
        const result = await mergeAbort(getGitCtx());
        if (!result.ok) {
          const status = result.error.startsWith("saved permission rule denies git")
            ? 403
            : 500;
          sendJson(response, status, { ok: false, error: result.error });
          return;
        }
        sendJson(response, 200, { ok: true });
        return;
      }

      if (routePath === "/api/workspace/git/rebase" && method === "POST") {
        const body = await readBody(request);
        const action = String(body.action || "continue");
        if (!["continue", "skip", "abort"].includes(action)) {
          sendJson(response, 400, { ok: false, error: "Action must be continue, skip or abort." });
          return;
        }
        const result = await rebase(getGitCtx(), action);
        if (!result.ok) {
          const status = result.error.startsWith("saved permission rule denies git")
            ? 403
            : 500;
          sendJson(response, status, { ok: false, error: result.error });
          return;
        }
        sendJson(response, 200, { ok: true });
        return;
      }

      if (routePath === "/api/workspace/git/push" && method === "POST") {
        const body = await readBody(request);
        const remote = String(body.remote || "origin");
        const ref = String(body.ref || "HEAD");
        const result = await push(getGitCtx(), remote, ref);
        if (!result.ok) {
          const status = result.error.startsWith("saved permission rule denies git")
            ? 403
            : 500;
          sendJson(response, status, { ok: false, error: result.error });
          return;
        }
        sendJson(response, 200, { ok: true });
        return;
      }

      if (routePath === "/api/workspace/git/fetch" && method === "GET") {
        const remote = url.searchParams.get("remote") || "origin";
        const result = await gitFetch(getGitCtx(), remote);
        if (!result.ok) {
          const status = result.error.startsWith("saved permission rule denies git")
            ? 403
            : 500;
          sendJson(response, status, { ok: false, error: result.error });
          return;
        }
        sendJson(response, 200, { ok: true });
        return;
      }

      if (routePath === "/api/workspace/git/pull" && method === "GET") {
        const remote = url.searchParams.get("remote") || "origin";
        const ref = url.searchParams.get("ref") || "HEAD";
        const result = await pull(getGitCtx(), remote, ref);
        if (!result.ok) {
          const status = result.error.startsWith("saved permission rule denies git")
            ? 403
            : 500;
          sendJson(response, status, { ok: false, error: result.error });
          return;
        }
        sendJson(response, 200, { ok: true });
        return;
      }

      if (routePath === "/api/workspace/git/remotes" && method === "GET") {
        const result = await remotes(getGitCtx());
        if (!result.ok) {
          const status = result.error.startsWith("saved permission rule denies git")
            ? 403
            : 500;
          sendJson(response, status, { ok: false, error: result.error });
          return;
        }
        sendJson(response, 200, { ok: true, remotes: result.remotes });
        return;
      }

      if (routePath === "/api/workspace/delete" && method === "POST") {
        const root = requireRoot(options);
        const body = await readBody(request);
        const wanted = String(body.path || "");
        const denial = policyDenial("fs_write", wanted);
        if (denial) {
          sendJson(response, 403, { ok: false, error: denial });
          return;
        }
        const deleted = deleteEntry(root, wanted);
        notifyListeners({ type: "artifacts-changed", path: wanted, at: Date.now() / 1000 });
        sendJson(response, 200, deleted);
        return;
      }

      sendJson(response, 404, { ok: false, error: `No route for ${method} ${routePath}` });
    } catch (error) {
      if (error instanceof WorkspaceError) {
        sendJson(response, error.status, { ok: false, error: error.message });
      } else {
        log(`request failed: ${(error as Error).message}`);
        sendJson(response, 500, { ok: false, error: (error as Error).message });
      }
    }
  };

  const server = http.createServer((request, response) => {
    void handler(request, response);
  });

  const listenHost = options.host || "0.0.0.0";
  const listenPort = options.port ?? 3000;

  await new Promise<void>((resolve, reject) => {
    server.once("error", reject);
    server.listen(listenPort, listenHost, () => resolve());
  });
  const address = server.address();
  const port = typeof address === "object" && address ? address.port : listenPort;
  return {
    server,
    port,
    url: `http://${listenHost === "0.0.0.0" ? "127.0.0.1" : listenHost}:${port}`,
    close: async () => {
      // Every warm MCP child and terminal belongs to this server; none outlives it.
      terminalManager.closeAll();
      await mcp.shutdown();
      await new Promise<void>((resolve) => {
        // Keep-alive sockets would otherwise hold the port until they time out.
        server.closeAllConnections?.();
        server.close(() => resolve());
      });
    },
  };
}

function requireRoot(options: EmbeddedServerOptions | undefined): string {
  if (!options?.workspaceRoot) {
    throw new WorkspaceError(400, "Open a folder in VS Code to browse files.");
  }
  return options.workspaceRoot;
}

export function workspaceOutline(root: string, privacyExclusions: string[] = []): string {
  const names: string[] = [];
  const walk = (dir: string, depth: number) => {
    if (depth > 3 || names.length > 300) return;
    let items: fs.Dirent[];
    try {
      items = fs.readdirSync(dir, { withFileTypes: true });
    } catch {
      return;
    }
    for (const item of items) {
      if (names.length > 300) return;
      if (item.name === "node_modules" || item.name === ".git" || item.name === "target") continue;
      const relative = path.relative(root, path.join(dir, item.name)).split(path.sep).join("/");
      // Privacy exclusions: matching paths never appear in an outbound outline.
      if (privacyExclusions.length && isExcluded(relative, privacyExclusions)) {
        continue;
      }
      names.push(item.isDirectory() ? `${relative}/` : relative);
      if (item.isDirectory()) walk(path.join(dir, item.name), depth + 1);
    }
  };
  walk(root, 0);
  return outlineFromEntries(path.basename(root), names);
}

function extractToken(value: unknown): string | null {
  const keys = ["token", "sessionToken", "session_token", "session", "accessToken", "access_token"];
  const walk = (node: unknown, depth: number): string | null => {
    if (depth > 3 || !node || typeof node !== "object") return null;
    if (Array.isArray(node)) {
      for (const item of node) {
        const found = walk(item, depth + 1);
        if (found) return found;
      }
      return null;
    }
    const record = node as Record<string, unknown>;
    for (const key of keys) {
      const candidate = record[key];
      if (typeof candidate === "string" && candidate.trim()) return candidate.trim();
    }
    for (const item of Object.values(record)) {
      const found = walk(item, depth + 1);
      if (found) return found;
    }
    return null;
  };
  return walk(value, 0);
}

function readSessionToken(file: string): string | null {
  try {
    const raw = JSON.parse(fs.readFileSync(file, "utf8")) as { token?: string };
    return raw.token || null;
  } catch {
    return null;
  }
}

function writeSessionToken(file: string, token: string): void {
  try {
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.writeFileSync(file, JSON.stringify({ token, saved_at: Date.now() / 1000 }), { mode: 0o600 });
  } catch {
    // A failed write only means the next start needs a new session.
  }
}
