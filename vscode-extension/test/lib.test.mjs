import { test } from "node:test";
import assert from "node:assert/strict";
import * as http from "node:http";
import * as fs from "node:fs";
import * as os from "node:os";
import * as path from "node:path";
import { createHash } from "node:crypto";

import {
  ConversationStore,
  CONTRACT_VERSION,
  MAX_BUDGET_TOKENS,
  capabilitySummary,
  cleanupTemp,
  cropText,
  estimateTokens,
  formatEditorDiagnostics,
  packMessages,
  probeDesktop,
  resolveInside,
  sanitizeConsolePath,
  startEmbeddedServer,
  stripAttachedCode,
  THINKING_LEVELS,
  parseThinkingLevel,
  resolveThinking,
  takeThinkingDirective,
  thinkingEffort,
  supportsCapability,
  listDir,
  readTextFile,
  writeTextFile,
  createEntry,
  renameEntry,
  deleteEntry,
  workspaceOutline,
  validateArguments,
} from "../dist/lib.mjs";
import {
  capChars,
  buildHistory,
  isExcluded,
  noticeText,
  parseAction,
  sanitize,
  unifiedDiff,
} from "../dist/agent.mjs";
import { discoverOAuth, pkceChallenge, pkceVerifier, wellKnownCandidates } from "../dist/mcpoauth.mjs";

function tempDir() {
  return fs.mkdtempSync(path.join(os.tmpdir(), "studio-test-"));
}

function listen(handler) {
  const server = http.createServer(handler);
  return new Promise((resolve) => {
    server.listen(0, "127.0.0.1", () => {
      const { port } = server.address();
      resolve({ server, url: `http://127.0.0.1:${port}` });
    });
  });
}

function readRequest(request) {
  return new Promise((resolve) => {
    const chunks = [];
    request.on("data", (chunk) => chunks.push(chunk));
    request.on("end", () => {
      const raw = Buffer.concat(chunks).toString("utf8");
      resolve(raw ? JSON.parse(raw) : {});
    });
  });
}

/* ------------------------------------------------------------------ */
/* context packer                                                      */
/* ------------------------------------------------------------------ */

test("estimates tokens at four characters each", () => {
  assert.equal(estimateTokens(""), 0);
  assert.equal(estimateTokens("abcd"), 1);
  assert.equal(estimateTokens("abcde"), 2);
  assert.equal(estimateTokens("x".repeat(400)), 100);
});

test("crops long text but keeps both ends", () => {
  const text = `HEAD${"x".repeat(10000)}TAIL`;
  const cropped = cropText(text, 100);
  assert.ok(cropped.length <= 100 * 4 + 60);
  assert.ok(cropped.startsWith("HEAD"));
  assert.ok(cropped.endsWith("TAIL"));
  assert.match(cropped, /characters omitted/);
  assert.equal(cropText("short", 100), "short");
});

test("strips old attachments and keeps the surrounding text", () => {
  const raw = "Review this\n\nHere is the code from my editor (language: rust):\n```rust\nfn big() {}\n```";
  const stripped = stripAttachedCode(raw);
  assert.ok(stripped.startsWith("Review this"));
  assert.ok(!stripped.includes("fn big()"));
  assert.match(stripped, /attachment omitted/);
  assert.equal(stripAttachedCode("plain question"), "plain question");
});

test("packer keeps the current message and trims old ones to the budget", () => {
  const history = [
    { role: "user", content: "old question ".repeat(300) },
    { role: "assistant", content: "long answer ".repeat(600) },
    { role: "user", content: "newer question ".repeat(200) },
    { role: "user", content: "current question" },
  ];
  const packed = packMessages({ system: "Be terse.", history, budgetTokens: 1000, historyMessages: 6 });
  assert.equal(packed.messages[0].role, "system");
  assert.equal(packed.messages.at(-1).content, "current question");
  // The oldest two messages fit the budget; the two larger ones are trimmed.
  assert.equal(packed.trimmedMessages, 2);
});

test("packer honours the history window and never exceeds the ceiling", () => {
  const history = Array.from({ length: 12 }, (_, index) => ({ role: "user", content: `message ${index} ` + "y".repeat(4000) }));
  const packed = packMessages({ history, budgetTokens: MAX_BUDGET_TOKENS * 10, historyMessages: 4 });
  assert.equal(packed.messages.length, 5);
  assert.equal(packed.messages.at(-1).content.startsWith("message 11"), true);
});

test("packer includes the workspace outline when given", () => {
  const packed = packMessages({
    system: "System.",
    outline: workspaceOutlineFrom(["src/", "main.rs"]),
    history: [{ role: "user", content: "hi" }],
  });
  assert.match(packed.messages[0].content, /Workspace files/);
  assert.match(packed.messages[0].content, /main.rs/);
});

function workspaceOutlineFrom(entries) {
  return ["proj/", ...entries].join("\n");
}

/* ------------------------------------------------------------------ */
/* conversation store                                                  */
/* ------------------------------------------------------------------ */

test("store creates, appends, lists and deletes conversations", () => {
  const dir = tempDir();
  const store = new ConversationStore(path.join(dir, "history.json"));
  const conversation = store.create("  first   thread  ");
  assert.equal(conversation.title, "first thread");
  store.append(conversation.id, "user", "Explain this file");
  store.append(conversation.id, "assistant", "It does a thing.");
  assert.equal(store.messages(conversation.id).length, 2);
  assert.equal(store.has(conversation.id), true);

  store.logRequest({
    created_at: 1,
    conversation_id: conversation.id,
    model: "auto",
    provider: "mock",
    status: "ok",
    latency_ms: 120,
    prompt_tokens: 10,
    completion_tokens: 20,
    total_tokens: 30,
    error: "",
  });
  const usage = store.usage();
  assert.equal(usage.summary.requests, 1);
  assert.equal(usage.summary.total_tokens, 30);

  // Reloading from disk keeps the history (it survives a server restart).
  const reloaded = new ConversationStore(path.join(dir, "history.json"));
  assert.equal(reloaded.messages(conversation.id).length, 2);
  assert.equal(reloaded.remove(conversation.id), true);
  assert.equal(reloaded.has(conversation.id), false);
  cleanupTemp(dir);
});

/* ------------------------------------------------------------------ */
/* workspace rules                                                     */
/* ------------------------------------------------------------------ */

test("workspace refuses traversal and absolute paths", () => {
  const root = tempDir();
  fs.writeFileSync(path.join(root, "a.txt"), "hello");
  assert.equal(resolveInside(root, "a.txt"), fs.realpathSync(path.join(root, "a.txt")));
  assert.throws(() => resolveInside(root, "../etc/passwd"), /leaves the open folder/);
  assert.throws(() => resolveInside(root, "/etc/passwd"), /relative to the open folder/);
  assert.throws(() => resolveInside(root, "a/../../b"), /leaves the open folder/);
  cleanupTemp(root);
});

test("workspace read, write, create, rename and delete stay inside the root", () => {
  const root = tempDir();
  writeTextFile(root, "notes/todo.txt", "first");
  assert.equal(readTextFile(root, "notes/todo.txt").content, "first");
  createEntry(root, "notes/sub", true);
  const listing = listDir(root, "notes");
  assert.deepEqual(listing.entries.map((entry) => entry.name).sort(), ["sub", "todo.txt"]);
  renameEntry(root, "notes/todo.txt", "notes/done.txt");
  assert.equal(fs.existsSync(path.join(root, "notes/done.txt")), true);
  deleteEntry(root, "notes/done.txt");
  assert.equal(fs.existsSync(path.join(root, "notes/done.txt")), false);
  assert.throws(() => deleteEntry(root, ""), /Refusing to delete/);
  cleanupTemp(root);
});

/* ------------------------------------------------------------------ */
/* console path guard                                                  */
/* ------------------------------------------------------------------ */

test("console paths are limited to admin API families", () => {
  assert.equal(sanitizeConsolePath("/api/keys"), "keys");
  assert.equal(sanitizeConsolePath("keys/12"), "keys/12");
  assert.equal(sanitizeConsolePath("fallback/routing/"), "fallback/routing");
  for (const bad of ["", "v1/chat/completions", "keys/../../auth", "keys//1", "auth/login", "keys?x=1"]) {
    assert.throws(() => sanitizeConsolePath(bad), /admin|path/i, `${bad} should be refused`);
  }
});

/* ------------------------------------------------------------------ */
/* desktop probe                                                       */
/* ------------------------------------------------------------------ */

test("probe reports a running embeddable desktop app", async () => {
  const { server, url } = await listen((request, response) => {
    if (request.url === "/api/health") {
      response.writeHead(200, { "Content-Type": "application/json" });
      response.end(JSON.stringify({ ok: true, embeddable: true }));
      return;
    }
    response.writeHead(404);
    response.end();
  });
  const probe = await probeDesktop(url, fetch, 5000);
  assert.equal(probe.running, true);
  assert.equal(probe.embeddable, true);
  server.closeAllConnections();
  server.close();

  const offline = await probeDesktop("http://127.0.0.1:1");
  assert.equal(offline.running, false);
  // Non-loopback addresses are never probed.
  assert.equal((await probeDesktop("http://example.com:8765")).running, false);
});

/* ------------------------------------------------------------------ */
/* embedded server                                                     */
/* ------------------------------------------------------------------ */

test("built-in server chats through the router and serves the workspace", async () => {
  const workspace = tempDir();
  fs.writeFileSync(path.join(workspace, "app.js"), "console.log('hi');");
  const storage = tempDir();

  const router = await listen(async (request, response) => {
    const body = await readRequest(request);
    if (request.url === "/v1/chat/completions") {
      const messages = body.messages || [];
      response.writeHead(200, { "Content-Type": "application/json" });
      response.end(JSON.stringify({
        model: "auto",
        provider: "mock",
        choices: [{ message: { content: `saw ${messages.length} messages` } }],
        usage: { prompt_tokens: 12, completion_tokens: 6, total_tokens: 18 },
      }));
      return;
    }
    response.writeHead(404);
    response.end("{}");
  });

  const embedded = await startEmbeddedServer({
    uiDir: path.join(process.cwd(), "media", "ui"),
    storeFile: path.join(storage, "history.json"),
    workspaceRoot: workspace,
    routerPort: 1,
    getConfig: () => ({
      routerBaseUrl: `${router.url}/v1`,
      apiKey: "test-key",
      model: "auto",
      contextBudgetTokens: 4000,
      historyMessages: 4,
      sendWorkspaceOutline: true,
    }),
  });

  const post = async (route, payload) => {
    const response = await fetch(`${embedded.url}${route}`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
    });
    return { status: response.status, body: await response.json() };
  };

  const health = await (await fetch(`${embedded.url}/api/health`)).json();
  assert.equal(health.ok, true);
  assert.equal(health.embeddable, true);

  const capabilities = await (await fetch(`${embedded.url}/api/capabilities`)).json();
  assert.equal(capabilities.contract, CONTRACT_VERSION);
  assert.equal(capabilities.features.chat, true);
  assert.equal(capabilities.features.mcp, true);
  assert.equal(supportsCapability(capabilities, "chat"), true);
  // 3.48.0 made MCP a real stdio client here and 3.75.8 added the git action,
  // so the embedded server advertises both; the negative case names a git
  // feature it still refuses.
  assert.equal(supportsCapability(capabilities, "mcp"), true);
  assert.equal(supportsCapability(capabilities, "git"), true);
  assert.equal(supportsCapability(capabilities, "git_reflog_undo"), false);
  assert.match(capabilitySummary(capabilities), /contract 1/);

  const created = await post("/api/conversations", { title: "Smoke test" });
  assert.equal(created.status, 200);
  const id = created.body.id;

  const chat = await post("/api/chat", { conversation_id: id, message: "hello", code: "print(1)", language: "python" });
  assert.equal(chat.status, 200);
  assert.equal(chat.body.ok, true);
  assert.match(chat.body.answer, /saw \d+ messages/);
  assert.ok(chat.body.meta.context_tokens > 0);

  const messages = await (await fetch(`${embedded.url}/api/conversations/${id}/messages`)).json();
  assert.equal(messages.length, 2);
  assert.equal(messages[0].role, "user");
  assert.match(messages[0].content, /Here is the code from my editor/);

  const usage = await (await fetch(`${embedded.url}/api/usage`)).json();
  assert.equal(usage.summary.requests, 1);
  assert.equal(usage.summary.total_tokens, 18);

  const file = await (await fetch(`${embedded.url}/api/workspace/file?path=app.js`)).json();
  assert.equal(file.content, "console.log('hi');");

  const traversal = await fetch(`${embedded.url}/api/workspace/file?path=../secret`);
  assert.equal(traversal.status, 400);

  const written = await fetch(`${embedded.url}/api/workspace/file`, {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ path: "new.txt", content: "saved" }),
  });
  assert.equal(written.status, 200);
  assert.equal(fs.readFileSync(path.join(workspace, "new.txt"), "utf8"), "saved");

  const index = await fetch(`${embedded.url}/`);
  assert.equal(index.status, 200);
  assert.match(await index.text(), /Sarthi Studio/);

  await embedded.close();
  router.server.closeAllConnections();
  router.server.close();
  cleanupTemp(workspace);
  cleanupTemp(storage);
});

test("built-in server proxies the console and refuses non-admin paths", async () => {
  const workspace = tempDir();
  const storage = tempDir();
  const calls = [];

  const router = await listen(async (request, response) => {
    calls.push(`${request.method} ${request.url}`);
    if (request.url === "/api/ping") {
      response.writeHead(200, { "Content-Type": "application/json" });
      response.end(JSON.stringify({ status: "ok" }));
      return;
    }
    if (request.url === "/api/auth/desktop-session") {
      response.writeHead(200, { "Content-Type": "application/json" });
      response.end(JSON.stringify({ token: "desktop-token" }));
      return;
    }
    if (request.url === "/api/keys") {
      const authorized = request.headers.authorization === "Bearer desktop-token";
      response.writeHead(authorized ? 200 : 401, { "Content-Type": "application/json" });
      response.end(JSON.stringify(authorized ? { keys: [] } : { error: "unauthorized" }));
      return;
    }
    response.writeHead(404, { "Content-Type": "application/json" });
    response.end("{}");
  });
  const routerPort = Number(new URL(router.url).port);

  const embedded = await startEmbeddedServer({
    uiDir: path.join(process.cwd(), "media", "ui"),
    storeFile: path.join(storage, "history.json"),
    workspaceRoot: workspace,
    routerPort,
    getConfig: () => ({
      routerBaseUrl: `${router.url}/v1`,
      apiKey: "",
      model: "auto",
      contextBudgetTokens: 6000,
      historyMessages: 6,
      sendWorkspaceOutline: true,
    }),
  });

  const status = await (await fetch(`${embedded.url}/api/router/console/status`)).json();
  assert.equal(status.reachable, true);
  assert.equal(status.authenticated, true);

  const keys = await fetch(`${embedded.url}/api/router/console/keys`);
  assert.equal(keys.status, 200);
  assert.deepEqual(await keys.json(), { keys: [] });
  assert.ok(calls.some((call) => call === "GET /api/keys"));

  const refused = await fetch(`${embedded.url}/api/router/console/v1/chat/completions`);
  assert.equal(refused.status, 400);

  await embedded.close();
  router.server.closeAllConnections();
  router.server.close();
  cleanupTemp(workspace);
  cleanupTemp(storage);
});

/* ------------------------------------------------------------------ */
/* privacy + agent runs (desktop parity, M2/M3)                        */
/* ------------------------------------------------------------------ */

test("privacy scan masks the same credential shapes as the desktop", () => {
  const masked = sanitize("SERVICE_API_KEY=sk-totally-real-key-abcdef1234567890\nCOLOR=blue\n");
  assert.ok(!masked.text.includes("sk-totally-real"), "key leaked");
  assert.ok(masked.text.includes("SERVICE_API_KEY="));
  assert.ok(masked.text.includes("COLOR=blue"), "ordinary lines untouched");
  assert.ok(masked.findings.includes("key-assignment"));

  const bearer = sanitize("Authorization: Bearer abcdefghijklmnopqrstuvwxyz0123456789\n");
  assert.ok(!bearer.text.includes("abcdefghijklmnopqrstuvwxyz0123456789"));
  assert.ok(bearer.findings.includes("bearer"));

  const aws = sanitize("aws_access_key_id=AKIAfaketoken000000000123\n");
  assert.ok(!aws.text.includes("AKIAfaketoken"));
  assert.ok(aws.findings.includes("aws"));

  const jwt = sanitize("eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.signaturepartsignaturepart\n");
  assert.ok(!jwt.text.includes("signaturepartsignaturepart"));
  assert.ok(jwt.findings.includes("jwt"));

  const pem = sanitize("-----BEGIN RSA PRIVATE KEY-----\nMIIaaaabcdefghijklmno\n-----END RSA PRIVATE KEY-----\n");
  assert.ok(!pem.text.includes("MIIaaaabcdefghijklmno"));
  assert.ok(pem.text.includes("-----BEGIN"), "header stays readable");
  assert.ok(pem.findings.includes("pem"));

  const clean = sanitize("let config = Config::default();\nplain words here\n");
  assert.equal(clean.text, "let config = Config::default();\nplain words here\n");
  assert.deepEqual(clean.findings, []);

  const short = sanitize("token=short\npassword=1234\n");
  assert.deepEqual(short.findings, [], "short values are not masked");
});

test("exclusion rules match paths and prefixes only", () => {
  const rules = [".env", "secrets/", " certs "];
  assert.ok(isExcluded(".env", rules));
  assert.ok(isExcluded("secrets/prod.pem", rules));
  assert.ok(isExcluded("certs/host.key", rules), "trimmed rule");
  assert.ok(isExcluded("./.env", rules));
  assert.ok(isExcluded("secrets", rules), "over-exclusion is the safe direction");
  assert.ok(!isExcluded("src/main.rs", rules));
  assert.ok(!isExcluded("", rules));
});

test("parse action maps one JSON step per model reply", () => {
  assert.deepEqual(
    parseAction('{"action":"write","path":"a.txt","content":"x"}'),
    { ok: true, action: { action: "write", path: "a.txt", content: "x" } },
  );
  const thought = parseAction("plain text reply");
  assert.ok(thought.ok);
  assert.equal(thought.action.action, "think");
  assert.ok(!parseAction('{"action":"explode"}').ok);
  assert.ok(!parseAction('{"action":"read"}').ok, "missing field");
});

test("unified diff shows the changed middle with context", () => {
  const diff = unifiedDiff("a\nb\nc", "a\nB\nc", "f.txt");
  assert.ok(diff.includes("-b"));
  assert.ok(diff.includes("+B"));
  assert.ok(diff.includes("a"), "context kept");
  assert.equal(unifiedDiff("same", "same", "f.txt"), "(no changes — the new content is identical)");
  const fresh = unifiedDiff(null, "x", "f.txt");
  assert.ok(fresh.includes("new file"));
  assert.ok(fresh.includes("+x"));
});

test("history is privacy-masked before it rides the next prompt", () => {
  const history = buildHistory([
    { seq: 1, action: "read", summary: "read env", output: "Authorization: Bearer abcdefghijklmnopqrstuvwxyz0123456789\n" },
    { seq: 2, action: "think", summary: "planned", output: "" },
  ]);
  assert.ok(history.includes("2. [think] planned"));
  assert.ok(history.includes("1. [read] read env"));
  assert.ok(!history.includes("abcdefghijklmnopqrstuvwxyz0123456789"), "secret leaked into history");
  assert.ok(history.includes("[masked]"));
});

test("notice text names both findings and exclusions", () => {
  assert.equal(noticeText([], []), null);
  const text = noticeText(["bearer"], ["certs/host.key"]);
  assert.ok(text.includes("bearer"));
  assert.ok(text.includes("certs/host.key"));
});

test("outline skips excluded paths", () => {
  const excluded = workspaceOutline(process.cwd(), ["node_modules", "node_modules/nested"]);
  assert.ok(!excluded.includes("node_modules"));
});

test("agent runs: approval gate, live diff, restore", async () => {
  const workspace = tempDir();
  const storage = tempDir();
  fs.writeFileSync(path.join(workspace, "notes.txt"), "before\n");
  fs.writeFileSync(path.join(workspace, ".env"), "SERVICE_API_KEY=sk-totally-real-key-abcdef1234567890\n");
  const scripted = [
    '{"action":"read","path":".env"}',
    '{"action":"write","path":"notes.txt","content":"after\\n"}',
    '{"action":"done","summary":"written"}',
  ];
  const fetchImpl = async () =>
    new Response(
      JSON.stringify({
        model: "auto",
        provider: "mock",
        choices: [{ message: { content: scripted.shift() || '{"action":"fail","reason":"out of script"}' } }],
      }),
      { status: 200 },
    );

  const embedded = await startEmbeddedServer({
    uiDir: path.join(process.cwd(), "media", "ui"),
    storeFile: path.join(storage, "history.json"),
    workspaceRoot: workspace,
    fetchImpl,
    getConfig: () => ({
      routerBaseUrl: "http://127.0.0.1:3001/v1",
      apiKey: "",
      model: "auto",
      contextBudgetTokens: 4000,
      historyMessages: 4,
      sendWorkspaceOutline: false,
      privacyExclusions: [".env", "certs/"],
    }),
  });

  const get = async (route) => {
    const response = await fetch(`${embedded.url}${route}`);
    return { status: response.status, body: await response.json() };
  };
  const post = async (route, payload) => {
    const response = await fetch(`${embedded.url}${route}`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload || {}),
    });
    return { status: response.status, body: await response.json() };
  };
  const waitRun = async (id, predicate, ms = 8000) => {
    const started = Date.now();
    for (;;) {
      const data = (await get(`/api/runs/${id}`)).body;
      if (predicate(data)) return data;
      if (Date.now() - started > ms) throw new Error(`timeout; status=${data.status} error=${data.error}`);
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
  };

  const config = (await get("/api/config")).body;
  assert.deepEqual(config.privacy_exclusions, [".env", "certs/"], "exclusions echo on config");

  assert.equal((await post("/api/runs", { goal: "" })).status, 400);
  assert.equal((await get("/api/runs/nope")).status, 404, "404-tolerant detail");

  const created = await post("/api/runs", {
    goal: "update notes.txt",
    allowWrites: true,
    autoApprove: false,
  });
  assert.equal(created.status, 200);
  assert.equal(created.body.ok, true);
  const id = created.body.run.id;

  // The run lists immediately.
  const listed = (await get("/api/runs")).body;
  assert.ok(listed.runs.some((run) => run.id === id && run.goal === "update notes.txt"));

  // Step 1 reads the excluded .env: contents never reach the run log.
  const paused = await waitRun(id, (run) => run.status === "awaiting_approval");
  const blocked = paused.stepList.find((step) => step.output.includes("blocked by privacy policy"));
  assert.ok(blocked, "excluded read was not blocked");
  assert.ok(!paused.stepList.some((step) => (step.output || "").includes("sk-totally-real")), "secret leaked");

  // The pending write preview is a real unified diff against the file on disk.
  assert.ok(paused.pendingAction && paused.pendingAction.tag === "write");
  assert.match(paused.pendingDiff, /-before/);
  assert.match(paused.pendingDiff, /\+after/);
  assert.equal(fs.readFileSync(path.join(workspace, "notes.txt"), "utf8"), "before\n", "nothing written before approval");

  // Rejecting and re-approving a fresh run is covered by the approve path:
  // approve it and the write lands.
  const approved = await post(`/api/runs/${id}/approve`, { approve: true });
  assert.equal(approved.status, 200);
  const done = await waitRun(id, (run) => run.status === "succeeded");
  const writeStep = done.stepList.find((step) => step.action === "write");
  assert.equal(fs.readFileSync(path.join(workspace, "notes.txt"), "utf8"), "after\n");
  assert.ok(writeStep.output.includes("--- diff ---"));
  assert.ok(writeStep.hasCheckpoint); // existing file → restorable

  // Restore rolls the file back to the pre-write snapshot.
  const restored = await post(`/api/runs/${id}/steps/${writeStep.seq}/restore`);
  assert.equal(restored.status, 200);
  assert.equal(fs.readFileSync(path.join(workspace, "notes.txt"), "utf8"), "before\n");

  await embedded.close();
  cleanupTemp(workspace);
  cleanupTemp(storage);
});

test("agent runs: denied permission and cancellation", async () => {
  const workspace = tempDir();
  const storage = tempDir();
  const scripted = [];
  // The second model call parks inside the stub until the test releases it,
  // so the cancel provably lands while the reply is still in flight.
  let callIndex = 0;
  let releaseGate = null;
  let markEntered = null;
  const entered = new Promise((resolve) => { markEntered = resolve; });
  const fetchImpl = async () => {
    callIndex += 1;
    if (callIndex === 2) {
      markEntered();
      await new Promise((resolve) => { releaseGate = resolve; });
    } else {
      await new Promise((resolve) => setTimeout(resolve, 40));
    }
    return new Response(
      JSON.stringify({
        model: "auto",
        provider: "mock",
        choices: [{ message: { content: scripted.length ? scripted.shift() : '{"action":"think","summary":"waiting"}' } }],
      }),
      { status: 200 },
    );
  };

  const embedded = await startEmbeddedServer({
    uiDir: path.join(process.cwd(), "media", "ui"),
    storeFile: path.join(storage, "history.json"),
    workspaceRoot: workspace,
    fetchImpl,
    getConfig: () => ({
      routerBaseUrl: "http://127.0.0.1:3001/v1",
      apiKey: "",
      model: "auto",
      contextBudgetTokens: 4000,
      historyMessages: 4,
      sendWorkspaceOutline: false,
    }),
  });
  const get = async (route) => (await fetch(`${embedded.url}${route}`)).json();
  const post = async (route, payload) => {
    const response = await fetch(`${embedded.url}${route}`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload || {}),
    });
    return { status: response.status, body: await response.json() };
  };
  const waitRun = async (id, predicate, ms = 8000) => {
    const started = Date.now();
    for (;;) {
      const data = await get(`/api/runs/${id}`);
      if (predicate(data)) return data;
      if (Date.now() - started > ms) throw new Error(`timeout; status=${data.status}`);
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
  };

  // A write without allowWrites fails honestly, naming the missing permission.
  scripted.push('{"action":"write","path":"doomed.txt","content":"x"}');
  const doomed = await post("/api/runs", {
    goal: "edit a file",
    allowWrites: false,
    autoApprove: true,
  });
  assert.equal(doomed.status, 200);
  const denied = await waitRun(doomed.body.run.id, (run) => run.status === "failed");
  assert.match(denied.error, /file writes/);

  // Cancel a live run while its model reply is still in flight: the write
  // that reply proposes must never reach the workspace.
  scripted.push('{"action":"write","path":"ignored.txt","content":"x"}');
  const live = await post("/api/runs", { goal: "loop", allowWrites: true, autoApprove: true });
  assert.equal(live.status, 200);
  await Promise.race([
    entered,
    new Promise((_, reject) => setTimeout(() => reject(new Error("model call never started")), 8000)),
  ]);
  const cancelled = await post(`/api/runs/${live.body.run.id}/cancel`);
  assert.equal(cancelled.status, 200);
  releaseGate(); // the reply now returns to a run the user already stopped
  const after = await waitRun(live.body.run.id, (run) => run.status === "cancelled");
  assert.equal(after.status, "cancelled");
  assert.equal(after.steps, 0, "no step recorded for a reply that arrived after cancel");
  await new Promise((resolve) => setTimeout(resolve, 100));
  assert.ok(!fs.existsSync(path.join(workspace, "ignored.txt")), "cancelled run must not write");

  await embedded.close();
  cleanupTemp(workspace);
  cleanupTemp(storage);
});

test("agent runs: crew mode hands off between specialist stages", async () => {
  const workspace = tempDir();
  const storage = tempDir();
  const answers = [
    '{"action":"write","path":"hello.txt","content":"hi from coding"}',
    '{"action":"done","summary":"hello.txt is written"}',
    '{"action":"read","path":"hello.txt"}',
    '{"action":"done","summary":"the file content checks out"}',
  ];
  const fetchImpl = async () => new Response(
    JSON.stringify({
      model: "auto", provider: "mock",
      choices: [{ message: { content: answers.length ? answers.shift() : '{"action":"fail","reason":"mock out of replies"}' } }],
    }),
    { status: 200 },
  );
  const embedded = await startEmbeddedServer({
    uiDir: path.join(process.cwd(), "media", "ui"),
    storeFile: path.join(storage, "history.json"),
    workspaceRoot: workspace,
    fetchImpl,
    getConfig: () => ({
      routerBaseUrl: "http://127.0.0.1:3001/v1",
      apiKey: "",
      model: "auto",
      contextBudgetTokens: 4000,
      historyMessages: 4,
      sendWorkspaceOutline: false,
    }),
  });
  const get = async (route) => (await fetch(`${embedded.url}${route}`)).json();
  const post = async (route, payload) => {
    const response = await fetch(`${embedded.url}${route}`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload || {}),
    });
    return { status: response.status, body: await response.json() };
  };
  const waitRun = async (id, predicate, ms = 8000) => {
    const started = Date.now();
    for (;;) {
      const data = await get(`/api/runs/${id}`);
      if (predicate(data)) return data;
      if (Date.now() - started > ms) throw new Error(`timeout; status=${data.status} error=${data.error}`);
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
  };

  const run = await post("/api/runs", {
    goal: "write hello.txt, then have a reviewer verify it",
    allowWrites: true,
    autoApprove: true,
    mode: "crew",
  });
  assert.equal(run.status, 200);
  const id = run.body.run.id;
  const done = await waitRun(id, (data) => data.status === "succeeded");
  assert.deepEqual(done.stepList.map((step) => step.action), ["write", "handoff", "read", "done"]);
  assert.equal(done.mode, "crew");
  assert.deepEqual(done.crew, ["coding", "review"]);
  assert.match(done.stepList.find((step) => step.action === "handoff").summary, /review agent takes over/);
  assert.equal(fs.readFileSync(path.join(workspace, "hello.txt"), "utf8"), "hi from coding");

  await embedded.close();
  cleanupTemp(workspace);
  cleanupTemp(storage);
});

test("agent runs: team mode rounds one repair through the reviewer", async () => {
  const workspace = tempDir();
  const storage = tempDir();
  const answers = [
    '{"action":"write","path":"hi.txt","content":"helo"}',
    '{"action":"done","summary":"wrote hi.txt"}',
    // Reviewer round 1: findings go back to the executor as a handoff.
    "ISSUES: hi.txt reads helo; it should read hello.",
    // Repair round: real replaced content, then done again.
    '{"action":"write","path":"hi.txt","content":"hello"}',
    '{"action":"done","summary":"fixed the spelling"}',
    // Reviewer round 2 approves.
    "APPROVE - the finding is fixed.",
  ];
  const fetchImpl = async () => new Response(
    JSON.stringify({
      model: "auto", provider: "mock",
      choices: [{ message: { content: answers.length ? answers.shift() : '{"action":"fail","reason":"mock out of replies"}' } }],
    }),
    { status: 200 },
  );
  const embedded = await startEmbeddedServer({
    uiDir: path.join(process.cwd(), "media", "ui"),
    storeFile: path.join(storage, "history.json"),
    workspaceRoot: workspace,
    fetchImpl,
    getConfig: () => ({
      routerBaseUrl: "http://127.0.0.1:3001/v1",
      apiKey: "",
      model: "auto",
      contextBudgetTokens: 4000,
      historyMessages: 4,
      sendWorkspaceOutline: false,
    }),
  });
  const get = async (route) => (await fetch(`${embedded.url}${route}`)).json();
  const post = async (route, payload) => {
    const response = await fetch(`${embedded.url}${route}`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload || {}),
    });
    return { status: response.status, body: await response.json() };
  };
  const waitRun = async (id, predicate, ms = 8000) => {
    const started = Date.now();
    for (;;) {
      const data = await get(`/api/runs/${id}`);
      if (predicate(data)) return data;
      if (Date.now() - started > ms) throw new Error(`timeout; status=${data.status} error=${data.error}`);
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
  };

  const run = await post("/api/runs", {
    goal: "create hi.txt containing the word hello",
    allowWrites: true,
    autoApprove: true,
    mode: "team",
  });
  assert.equal(run.status, 200);
  const id = run.body.run.id;
  const done = await waitRun(id, (data) => data.status === "succeeded");
  assert.deepEqual(done.stepList.map((step) => step.action), ["write", "review", "handoff", "write", "review", "done"]);
  assert.equal(done.mode, "team");
  assert.equal(fs.readFileSync(path.join(workspace, "hi.txt"), "utf8"), "hello");

  await embedded.close();
  cleanupTemp(workspace);
  cleanupTemp(storage);
});

test("agent runs: mode, profile and roster validation mirrors the desktop", async () => {
  const workspace = tempDir();
  const storage = tempDir();
  const embedded = await startEmbeddedServer({
    uiDir: path.join(process.cwd(), "media", "ui"),
    storeFile: path.join(storage, "history.json"),
    workspaceRoot: workspace,
    fetchImpl: async () => new Response("{}", { status: 200 }),
    getConfig: () => ({
      routerBaseUrl: "http://127.0.0.1:3001/v1",
      apiKey: "", model: "auto", contextBudgetTokens: 4000, historyMessages: 4,
      sendWorkspaceOutline: false,
    }),
  });
  const post = async (route, payload) => {
    const response = await fetch(`${embedded.url}${route}`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload || {}),
    });
    return { status: response.status, body: await response.json() };
  };
  const cases = [
    [{ goal: "x", mode: "chef" }, 400, /Unknown agent mode/],
    [{ goal: "x", mode: "hybrid" }, 400, /Hybrid mode needs the desktop app/],
    [{ goal: "x", mode: "crew", crew: ["chef"] }, 400, /Known roles/],
    [{ goal: "x", mode: "crew", crew: "coding" }, 400, /JSON array/],
    [{ goal: "x", mode: "crew", crew: [] }, 400, /agent stages/],
    [{ goal: "x", mode: "crew", crew: ["planner", "review"], allowWrites: true }, 400, /no building agent/],
    [{ goal: "x", profile: "chef" }, 400, /Unknown agent profile/],
    [{ goal: "x", mode: "crew", stagePolicy: "chew" }, 400, /Unknown stage policy/],
  ];
  for (const [payload, status, pattern] of cases) {
    const result = await post("/api/runs", payload);
    assert.equal(result.status, status, JSON.stringify(payload));
    assert.match(result.body.error, pattern, JSON.stringify(payload));
  }

  await embedded.close();
  cleanupTemp(workspace);
  cleanupTemp(storage);
});

test("agent runs: crew stage budgets skip an unfinished stage honestly", async () => {
  const workspace = tempDir();
  const storage = tempDir();
  const answers = [
    '{"action":"think","summary":"looking at the goal"}',
    '{"action":"done","summary":"the file content checks out"}',
  ];
  const fetchImpl = async () => new Response(
    JSON.stringify({
      model: "auto", provider: "mock",
      choices: [{ message: { content: answers.length ? answers.shift() : '{"action":"fail","reason":"mock out of replies"}' } }],
    }),
    { status: 200 },
  );
  const embedded = await startEmbeddedServer({
    uiDir: path.join(process.cwd(), "media", "ui"),
    storeFile: path.join(storage, "history.json"),
    workspaceRoot: workspace,
    fetchImpl,
    getConfig: () => ({
      routerBaseUrl: "http://127.0.0.1:3001/v1",
      apiKey: "", model: "auto", contextBudgetTokens: 4000, historyMessages: 4,
      sendWorkspaceOutline: false,
    }),
  });
  const get = async (route) => (await fetch(`${embedded.url}${route}`)).json();
  const post = async (route, payload) => {
    const response = await fetch(`${embedded.url}${route}`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload || {}),
    });
    return { status: response.status, body: await response.json() };
  };
  const waitRun = async (id, predicate, ms = 8000) => {
    const started = Date.now();
    for (;;) {
      const data = await get(`/api/runs/${id}`);
      if (predicate(data)) return data;
      if (Date.now() - started > ms) throw new Error(`timeout; status=${data.status} error=${data.error}`);
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
  };

  const run = await post("/api/runs", {
    goal: "write hello.txt, then have a reviewer verify it",
    allowWrites: true,
    autoApprove: true,
    mode: "crew",
    stageMaxSteps: 1,
    stagePolicy: "skip",
  });
  assert.equal(run.status, 200);
  const id = run.body.run.id;
  const done = await waitRun(id, (data) => data.status === "succeeded");
  assert.deepEqual(done.stepList.map((step) => step.action), ["think", "handoff", "done"]);
  assert.match(done.stepList.find((step) => step.action === "handoff").summary, /budget exhausted/);
  assert.equal(done.stageMaxSteps, 1);
  assert.equal(done.stagePolicy, "skip");

  await embedded.close();
  cleanupTemp(workspace);
  cleanupTemp(storage);
});
test("capability summary names an older server instead of guessing", () => {
  assert.equal(capabilitySummary(null), "no capability contract (older or different server)");
  assert.match(capabilitySummary({ contract: 2, features: {} }), /this extension reads 1/);
});

test("editor diagnostics become bounded, readable prompt context", () => {
  assert.equal(formatEditorDiagnostics([]), "");
  const diagnostics = Array.from({ length: 23 }, (_, index) => ({
    line: index + 1,
    column: 2,
    severity: index === 0 ? "error" : "warning",
    message: `Problem ${index}`,
    source: "ts",
  }));
  const formatted = formatEditorDiagnostics(diagnostics);
  assert.match(formatted, /^Editor diagnostics for the active file/);
  assert.match(formatted, /error \(ts\) at 1:2: Problem 0/);
  assert.match(formatted, /3 more diagnostic\(s\) not included/);
  assert.equal((formatted.match(/^- /gm) || []).length, 21);
  assert.equal(formatEditorDiagnostics(diagnostics, 0).split("\n").length, 2);
});

test("a capability id unlocks only when the contract is understood", () => {
  assert.equal(supportsCapability({ contract: CONTRACT_VERSION, features: { chat: true } }, "chat"), true);
  assert.equal(supportsCapability({ contract: CONTRACT_VERSION, features: { chat: true } }, "mcp"), false);
  // A contract this client does not read never unlocks a command on a guess.
  assert.equal(supportsCapability({ contract: 9, features: { chat: true } }, "chat"), false);
});

/* ------------------------------------------------------------------ */
/* thinking control                                                    */
/* ------------------------------------------------------------------ */

test("thinking levels parse with the desktop's aliases and send no parameter off", () => {
  assert.equal(parseThinkingLevel(" HIGH "), "high");
  assert.equal(parseThinkingLevel("med"), "medium");
  assert.equal(parseThinkingLevel("minimal"), "low");
  assert.equal(parseThinkingLevel("none"), "off");
  // "default" is the absence of a level, and an unknown word is never promoted.
  assert.equal(parseThinkingLevel("default"), null);
  assert.equal(parseThinkingLevel("banana"), null);
  assert.equal(parseThinkingLevel(undefined), null);
  assert.equal(thinkingEffort("off"), null);
  assert.equal(thinkingEffort(null), null);
  assert.equal(thinkingEffort("low"), "low");
  assert.equal(thinkingEffort("high"), "high");
  assert.deepEqual(THINKING_LEVELS, ["off", "low", "medium", "high"]);
});

test("the thinking directive strips only a real command", () => {
  assert.deepEqual(takeThinkingDirective("@Thinking:high fix the test"), {
    level: "high",
    command: true,
    text: "fix the test",
  });
  assert.deepEqual(takeThinkingDirective("@Thinking high fix it"), {
    level: "high",
    command: true,
    text: "fix it",
  });
  // A bare token turns the command on and leaves the level unchanged.
  assert.deepEqual(takeThinkingDirective("@Thinking write it"), {
    level: null,
    command: true,
    text: "write it",
  });
  // Escaped, unknown-level, mid-sentence, bare and look-alike tokens stay prose.
  assert.deepEqual(takeThinkingDirective("\\@Thinking:high stays prose"), {
    level: null,
    command: false,
    text: "@Thinking:high stays prose",
  });
  assert.equal(takeThinkingDirective("@Thinking:banana").command, false);
  assert.equal(takeThinkingDirective("ask about @Thinking later").command, false);
  assert.equal(takeThinkingDirective("@Thinking").text, "@Thinking");
  assert.equal(takeThinkingDirective("@ThinkingXYZ hi").command, false);
});

test("thinking resolves message choice above directive above the global setting", () => {
  const none = takeThinkingDirective("plain message");
  assert.deepEqual(resolveThinking("high", none, "low"), { level: "high", scope: "message" });
  const directive = takeThinkingDirective("@Thinking:medium go");
  assert.deepEqual(resolveThinking(undefined, directive, "low"), { level: "medium", scope: "message" });
  assert.deepEqual(resolveThinking("banana", none, "low"), { level: "low", scope: "global" });
  assert.equal(resolveThinking("", none, ""), null);
});

test("agent runs send the configured reasoning level, and none when it is off", async () => {
  const makeServer = async (thinkingLevel) => {
    const workspace = tempDir();
    const storage = tempDir();
    const bodies = [];
    const embedded = await startEmbeddedServer({
      uiDir: path.join(process.cwd(), "media", "ui"),
      storeFile: path.join(storage, "history.json"),
      workspaceRoot: workspace,
      fetchImpl: async (_url, init) => {
        bodies.push(JSON.parse(init.body));
        return new Response(
          JSON.stringify({
            model: "auto",
            provider: "mock",
            choices: [{ message: { content: '{"action":"done","summary":"nothing to change"}' } }],
          }),
          { status: 200 },
        );
      },
      getConfig: () => ({
        routerBaseUrl: "http://127.0.0.1:3001/v1",
        apiKey: "",
        model: "auto",
        contextBudgetTokens: 4000,
        historyMessages: 4,
        sendWorkspaceOutline: false,
        thinkingLevel,
      }),
    });
    const post = async (route, payload) => {
      const response = await fetch(`${embedded.url}${route}`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(payload || {}),
      });
      return { status: response.status, body: await response.json() };
    };
    const waitRun = async (id, predicate, ms = 8000) => {
      const started = Date.now();
      for (;;) {
        const data = await (await fetch(`${embedded.url}/api/runs/${id}`)).json();
        if (predicate(data)) return data;
        if (Date.now() - started > ms) throw new Error(`timeout; status=${data.status} error=${data.error}`);
        await new Promise((resolve) => setTimeout(resolve, 50));
      }
    };
    return { embedded, workspace, storage, bodies, post, waitRun };
  };

  const high = await makeServer("high");
  const started = await high.post("/api/runs", { goal: "look around and stop" });
  assert.equal(started.status, 200);
  await high.waitRun(started.body.run.id, (data) => data.status === "succeeded");
  assert.ok(high.bodies.length >= 1, "an agent step asks the router for a reply");
  assert.equal(high.bodies[0].reasoning_effort, "high", "the run carries the global thinking level");
  await high.embedded.close();
  cleanupTemp(high.workspace);
  cleanupTemp(high.storage);

  // The run's own level wins over the global setting, both ways.
  const perRun = await makeServer("high");
  const chosen = await perRun.post("/api/runs", { goal: "look around and stop", thinking: "low" });
  assert.equal(chosen.status, 200);
  const finished = await perRun.waitRun(chosen.body.run.id, (data) => data.status === "succeeded");
  assert.equal(finished.thinking, "low");
  assert.equal(perRun.bodies[0].reasoning_effort, "low", "the run's own level beats the global one");
  const quietRun = await perRun.post("/api/runs", { goal: "look around and stop", thinking: "off" });
  assert.equal(quietRun.status, 200);
  await perRun.waitRun(quietRun.body.run.id, (data) => data.status === "succeeded");
  assert.equal(
    Object.prototype.hasOwnProperty.call(perRun.bodies.at(-1), "reasoning_effort"),
    false,
    "a run-level off beats a global high and sends nothing",
  );
  // A name outside the four levels is refused before a run starts.
  const bogus = await perRun.post("/api/runs", { goal: "look around and stop", thinking: "banana" });
  assert.equal(bogus.status, 400);
  assert.match(bogus.body.error, /Unknown thinking level/);
  await perRun.embedded.close();
  cleanupTemp(perRun.workspace);
  cleanupTemp(perRun.storage);

  const off = await makeServer("off");
  const quiet = await off.post("/api/runs", { goal: "look around and stop" });
  assert.equal(quiet.status, 200);
  await off.waitRun(quiet.body.run.id, (data) => data.status === "succeeded");
  assert.ok(off.bodies.length >= 1);
  assert.equal(
    Object.prototype.hasOwnProperty.call(off.bodies[0], "reasoning_effort"),
    false,
    "off sends no reasoning parameter at all",
  );
  await off.embedded.close();
  cleanupTemp(off.workspace);
  cleanupTemp(off.storage);
});

test("built-in server asks the router for the reasoning level and says where it came from", async () => {
  const workspace = tempDir();
  const storage = tempDir();
  const bodies = [];
  const fetchImpl = async (_url, init) => {
    bodies.push(JSON.parse(String(init.body)));
    return new Response(
      JSON.stringify({ model: "auto", provider: "mock", choices: [{ message: { content: "ok" } }] }),
      { status: 200 },
    );
  };
  const embedded = await startEmbeddedServer({
    uiDir: path.join(process.cwd(), "media", "ui"),
    storeFile: path.join(storage, "history.json"),
    workspaceRoot: workspace,
    fetchImpl,
    getConfig: () => ({
      routerBaseUrl: "http://127.0.0.1:3001/v1",
      apiKey: "",
      model: "auto",
      contextBudgetTokens: 4000,
      historyMessages: 4,
      sendWorkspaceOutline: false,
      thinkingLevel: "",
    }),
  });
  const post = async (route, payload) => {
    const response = await fetch(`${embedded.url}${route}`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload || {}),
    });
    return { status: response.status, body: await response.json() };
  };

  const capabilities = await (await fetch(`${embedded.url}/api/capabilities`)).json();
  assert.equal(capabilities.features.thinking, true);
  const levels = await (await fetch(`${embedded.url}/api/thinking/levels`)).json();
  assert.deepEqual(levels.levels.map((level) => level.id), ["off", "low", "medium", "high"]);
  assert.equal(levels.levels[0].effort, null);
  assert.equal(levels.levels[3].effort, "high");
  assert.match(levels.levels[3].description, /deeper reasoning/);

  const id = (await post("/api/conversations", { title: "Thinking" })).body.id;

  const chosen = await post("/api/chat", { conversation_id: id, message: "explain this", thinking: "high" });
  assert.equal(chosen.status, 200);
  assert.equal(bodies.at(-1).reasoning_effort, "high");
  assert.deepEqual(chosen.body.meta.thinking, {
    level: "high",
    scope: "message",
    note: "Asks for a deeper reasoning pass — slowest, most tokens.",
  });

  // The directive is a command: the token never reaches the router or history.
  const directed = await post("/api/chat", { conversation_id: id, message: "@Thinking:low tighten this" });
  assert.equal(directed.status, 200);
  assert.equal(bodies.at(-1).reasoning_effort, "low");
  assert.equal(bodies.at(-1).messages.at(-1).content, "tighten this");
  const messages = await (await fetch(`${embedded.url}/api/conversations/${id}/messages`)).json();
  assert.equal(messages.at(-2).content, "tighten this");

  // Off sends nothing at all, so the request is the pre-Thinking request.
  const off = await post("/api/chat", { conversation_id: id, message: "plain turn", thinking: "off" });
  assert.equal(off.status, 200);
  assert.equal("reasoning_effort" in bodies.at(-1), false);
  assert.equal(off.body.meta.thinking.level, "off");

  // No level anywhere is the provider default, reported as null.
  const unset = await post("/api/chat", { conversation_id: id, message: "no level" });
  assert.equal(unset.body.meta.thinking, null);
  assert.equal("reasoning_effort" in bodies.at(-1), false);

  await embedded.close();
  cleanupTemp(workspace);
  cleanupTemp(storage);
});

/* ------------------------------------------------------------------ */
/* MCP: the embedded server's stdio subset                             */
/* ------------------------------------------------------------------ */

const FAKE_MCP = [
  'import { createInterface } from "node:readline";',
  'const send = (message) => process.stdout.write(JSON.stringify(message) + "\\n");',
  'createInterface({ input: process.stdin }).on("line", (line) => {',
  "  let message;",
  "  try { message = JSON.parse(line); } catch { return; }",
  '  if (message.method === "initialize") {',
  '    send({ jsonrpc: "2.0", id: message.id, result: { protocolVersion: "2024-11-05", capabilities: { tools: {} }, serverInfo: { name: "fake", version: "9.9.9" } } });',
  "    return;",
  "  }",
  '  if (message.method === "tools/list") {',
  '    send({ jsonrpc: "2.0", id: message.id, result: { tools: [',
  '      { name: "echo", description: "echo the text back", inputSchema: { type: "object", properties: { text: { type: "string" } }, required: ["text"] } },',
  '      { name: "fail", description: "always fails", inputSchema: {} },',
  "    ] } });",
  "    return;",
  "  }",
  '  if (message.method === "tools/call") {',
  '    if (message.params && message.params.name === "fail") {',
  '      send({ jsonrpc: "2.0", id: message.id, result: { isError: true, content: [{ type: "text", text: "it broke" }] } });',
  "      return;",
  "    }",
  '    const text = String((message.params && message.params.arguments && message.params.arguments.text) || "");',
  '    send({ jsonrpc: "2.0", id: message.id, result: { content: [{ type: "text", text: "echo:" + text }] } });',
  "    return;",
  "  }",
  '  if (message.id !== undefined) send({ jsonrpc: "2.0", id: message.id, error: { code: -32601, message: "unknown method" } });',
  "});",
].join("\n");

test("the embedded server runs a real stdio MCP server end to end", async () => {
  const workspace = tempDir();
  const storage = tempDir();
  const script = path.join(storage, "fake-mcp.mjs");
  fs.writeFileSync(script, FAKE_MCP);
  const embedded = await startEmbeddedServer({
    uiDir: path.join(process.cwd(), "media", "ui"),
    storeFile: path.join(storage, "history.json"),
    workspaceRoot: workspace,
    getConfig: () => ({
      routerBaseUrl: "http://127.0.0.1:3001/v1",
      apiKey: "",
      model: "auto",
      contextBudgetTokens: 4000,
      historyMessages: 4,
      sendWorkspaceOutline: false,
    }),
  });
  const get = async (route) => (await fetch(`${embedded.url}${route}`)).json();
  const post = async (route, payload) => {
    const response = await fetch(`${embedded.url}${route}`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload || {}),
    });
    return { status: response.status, body: await response.json() };
  };

  const capabilities = await get("/api/capabilities");
  assert.equal(capabilities.features.mcp, true);

  const saved = await post("/api/mcp/servers", {
    name: "echo",
    transport: "stdio",
    command: process.execPath,
    args: [script],
    env: { FAKE_FLAG: "1" },
    enabled: true,
  });
  assert.equal(saved.status, 200);
  const listed = await get("/api/mcp");
  assert.equal(listed.servers.length, 1);
  assert.equal(listed.servers[0].name, "echo");
  assert.equal(listed.servers[0].transport, "stdio");
  assert.deepEqual(listed.servers[0].environment, ["FAKE_FLAG"]);
  assert.deepEqual(listed.servers[0].headers, []);

  // Nothing is claimed before a real handshake.
  const before = await get("/api/mcp/health");
  assert.equal(before.servers[0].health, "unknown");

  const tested = await post("/api/mcp/test", { name: "echo" });
  assert.equal(tested.status, 200);
  assert.deepEqual(tested.body.tools.map((tool) => tool.name), ["echo", "fail"]);
  assert.deepEqual(tested.body.tools[0].input_schema.required, ["text"]);
  assert.equal(tested.body.version, "9.9.9");
  assert.equal(tested.body.protocol, "2024-11-05");
  const healthy = await get("/api/mcp/health");
  assert.equal(healthy.servers[0].health, "healthy");
  assert.equal(healthy.servers[0].tools, 2);
  assert.equal(healthy.servers[0].version, "9.9.9");

  const called = await post("/api/mcp/call", {
    server: "echo",
    tool: "echo",
    arguments: { text: "hi" },
  });
  assert.equal(called.status, 200);
  assert.equal(called.body.text, "echo:hi");
  assert.equal(called.body.is_error, false);

  // A call the tool's own schema refuses never reaches the server.
  const missing = await post("/api/mcp/call", { server: "echo", tool: "echo", arguments: {} });
  assert.equal(missing.status, 400);
  assert.match(missing.body.error, /Missing required argument "text"/);
  const wrongType = await post("/api/mcp/call", { server: "echo", tool: "echo", arguments: { text: 5 } });
  assert.equal(wrongType.status, 400);
  assert.match(wrongType.body.error, /must be string/);
  const noSuchTool = await post("/api/mcp/call", { server: "echo", tool: "nope", arguments: {} });
  assert.equal(noSuchTool.status, 400);
  assert.match(noSuchTool.body.error, /no tool named "nope"/);

  // A tool that reports its own failure is not a transport failure.
  const failedTool = await post("/api/mcp/call", { server: "echo", tool: "fail", arguments: {} });
  assert.equal(failedTool.status, 200);
  assert.equal(failedTool.body.text, "it broke");
  assert.equal(failedTool.body.is_error, true);

  // The session is warm, so Disconnect has something to close; a second one is honest.
  const disconnected = await post("/api/mcp/echo/disconnect", {});
  assert.equal(disconnected.body.disconnected, true);
  const again = await post("/api/mcp/echo/disconnect", {});
  assert.equal(again.body.disconnected, false);
  // Test reconnects, exactly as the panel says it does.
  const reconnected = await post("/api/mcp/call", { server: "echo", tool: "echo", arguments: { text: "back" } });
  assert.equal(reconnected.body.text, "echo:back");

  const logs = await get("/api/mcp/logs?name=echo");
  assert.ok(logs.entries.some((entry) => entry.source === "client" && /started/.test(entry.text)));

  const check = await post("/api/mcp/health/check", { approve: true });
  assert.equal(check.status, 200);
  assert.deepEqual(check.body.results, [{ name: "echo", ok: true }]);
  assert.deepEqual(check.body.skipped, []);

  const removed = await post("/api/mcp/servers/remove", { name: "echo" });
  assert.equal(removed.status, 200);
  const empty = await get("/api/mcp");
  assert.deepEqual(empty.servers, []);

  await embedded.close();
  cleanupTemp(workspace);
  cleanupTemp(storage);
});

test("the emergency stop cancels every live run and closes MCP sessions", async () => {
  const workspace = tempDir();
  const storage = tempDir();
  const script = path.join(storage, "fake-mcp.mjs");
  fs.writeFileSync(script, FAKE_MCP);
  // A router that answers slowly keeps both runs live while the stop fires.
  const router = http.createServer((request, response) => {
    request.on("data", () => undefined);
    request.on("end", () => {
      setTimeout(() => {
        if (response.destroyed) return;
        response.writeHead(200, { "Content-Type": "application/json" });
        response.end(JSON.stringify({
          model: "auto",
          provider: "mock",
          choices: [{ message: { content: '{"action":"done","summary":"late"}' } }],
        }));
      }, 5000);
    });
  });
  await new Promise((resolve) => router.listen(0, "127.0.0.1", resolve));
  const port = router.address().port;
  const embedded = await startEmbeddedServer({
    uiDir: path.join(process.cwd(), "media", "ui"),
    storeFile: path.join(storage, "history.json"),
    workspaceRoot: workspace,
    getConfig: () => ({
      routerBaseUrl: `http://127.0.0.1:${port}/v1`,
      apiKey: "",
      model: "auto",
      contextBudgetTokens: 4000,
      historyMessages: 4,
      sendWorkspaceOutline: false,
    }),
  });
  const get = async (route) => (await fetch(`${embedded.url}${route}`)).json();
  const post = async (route, payload) => {
    const response = await fetch(`${embedded.url}${route}`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload || {}),
    });
    return { status: response.status, body: await response.json() };
  };
  const waitRun = async (id, predicate, ms = 8000) => {
    const started = Date.now();
    for (;;) {
      const data = await (await fetch(`${embedded.url}/api/runs/${id}`)).json();
      if (predicate(data)) return data;
      if (Date.now() - started > ms) throw new Error(`timeout; status=${data.status}`);
      await new Promise((resolve) => setTimeout(resolve, 25));
    }
  };

  await post("/api/mcp/servers", {
    name: "echo",
    transport: "stdio",
    command: process.execPath,
    args: [script],
    enabled: true,
  });
  const warmed = await post("/api/mcp/test", { name: "echo" });
  assert.equal(warmed.status, 200);

  const first = await post("/api/runs", { goal: "wait for the stop" });
  const second = await post("/api/runs", { goal: "wait too" });
  assert.equal(first.status, 200);
  assert.equal(second.status, 200);
  await waitRun(first.body.run.id, (data) => data.status === "running");
  await waitRun(second.body.run.id, (data) => data.status === "running");

  const stopped = await post("/api/emergency-stop", {});
  assert.equal(stopped.status, 200);
  assert.deepEqual([...stopped.body.runs].sort(), [first.body.run.id, second.body.run.id].sort());
  assert.deepEqual(stopped.body.terminals, []);
  assert.deepEqual(stopped.body.mcp, ["echo"]);
  assert.match(stopped.body.message, /stopped 2 live runs and 1 MCP session/);

  for (const id of [first.body.run.id, second.body.run.id]) {
    const cancelled = await waitRun(id, (data) => data.status === "cancelled");
    assert.match(cancelled.error, /global emergency stop/);
    const last = cancelled.stepList.at(-1);
    assert.equal(last.action, "emergency-stop");
    assert.match(last.output, /global emergency stop/);
  }

  // A second firing is honest about finding nothing, and the release is
  // audited even when it stopped nothing.
  const again = await post("/api/emergency-stop", {});
  assert.deepEqual(again.body.runs, []);
  assert.deepEqual(again.body.mcp, []);
  assert.match(again.body.message, /stopped 0 live runs and 0 MCP sessions/);
  const audit = await get("/api/permissions/audit?limit=50");
  assert.ok(audit.entries.some((entry) => entry.action === "emergency-stop" && /stopped 2 live runs/.test(entry.detail)));

  // A page from another origin cannot fire the release.
  const foreign = await fetch(`${embedded.url}/api/emergency-stop`, {
    method: "POST",
    headers: { "Content-Type": "application/json", Origin: "https://evil.example" },
    body: "{}",
  });
  assert.equal(foreign.status, 403);

  await embedded.close();
  cleanupTemp(workspace);
  cleanupTemp(storage);
  router.closeAllConnections();
  await new Promise((resolve) => router.close(resolve));
});

test("a legacy SSE MCP server is driven through its one event stream", async () => {
  const workspace = tempDir();
  const storage = tempDir();
  const seen = [];
  const streams = new Set();
  const server = http.createServer((req, res) => {
    if (req.method === "GET" && req.url === "/sse") {
      res.writeHead(200, { "Content-Type": "text/event-stream", "Cache-Control": "no-cache" });
      // The legacy transport names its POST endpoint in the first event.
      res.write("event: endpoint\ndata: /messages?session=s1\n\n");
      streams.add(res);
      res.on("close", () => streams.delete(res));
      return;
    }
    if (req.method === "POST" && req.url === "/messages?session=s1") {
      let body = "";
      req.on("data", (chunk) => (body += chunk));
      req.on("end", () => {
        const message = JSON.parse(body);
        seen.push(message.method);
        if (message.id === undefined) {
          res.writeHead(202);
          res.end();
          return;
        }
        const result = message.method === "initialize"
          ? { protocolVersion: "2024-11-05", capabilities: { tools: {} }, serverInfo: { name: "sse", version: "1.4.0" } }
          : message.method === "tools/list"
            ? { tools: [{ name: "echo", description: "echo it", inputSchema: { type: "object", properties: { text: { type: "string" } } } }] }
            : { content: [{ type: "text", text: `sse:${message.params.arguments.text}` }] };
        // Answers travel back on the GET stream, not the POST, as the legacy
        // transport specifies; the POST only acknowledges with 202.
        for (const stream of streams) {
          stream.write(`event: message\ndata: ${JSON.stringify({ jsonrpc: "2.0", id: message.id, result })}\n\n`);
        }
        res.writeHead(202);
        res.end();
      });
      return;
    }
    res.writeHead(404);
    res.end();
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const url = `http://127.0.0.1:${server.address().port}/sse`;

  const embedded = await startEmbeddedServer({
    uiDir: path.join(process.cwd(), "media", "ui"),
    storeFile: path.join(storage, "history.json"),
    workspaceRoot: workspace,
    getConfig: () => ({
      routerBaseUrl: "http://127.0.0.1:3001/v1",
      apiKey: "",
      model: "auto",
      contextBudgetTokens: 4000,
      historyMessages: 4,
      sendWorkspaceOutline: false,
    }),
  });
  const get = async (route) => (await fetch(`${embedded.url}${route}`)).json();
  const post = async (route, payload) => {
    const response = await fetch(`${embedded.url}${route}`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload || {}),
    });
    return { status: response.status, body: await response.json() };
  };

  const saved = await post("/api/mcp/servers", { name: "sse", transport: "sse", url, enabled: true });
  assert.equal(saved.status, 200);
  const listed = await get("/api/mcp");
  assert.equal(listed.servers[0].transport, "sse");
  assert.equal(listed.servers[0].url, url);

  const tested = await post("/api/mcp/test", { name: "sse" });
  assert.equal(tested.status, 200);
  assert.deepEqual(tested.body.tools.map((tool) => tool.name), ["echo"]);
  assert.equal(tested.body.version, "1.4.0");
  assert.deepEqual(seen, ["initialize", "notifications/initialized", "tools/list"]);

  const called = await post("/api/mcp/call", { server: "sse", tool: "echo", arguments: { text: "hi" } });
  assert.equal(called.status, 200);
  assert.equal(called.body.text, "sse:hi");
  assert.equal(seen.at(-1), "tools/call");

  const health = await get("/api/mcp/health");
  assert.equal(health.servers[0].health, "healthy");
  assert.equal(health.servers[0].version, "1.4.0");

  // Disconnect must end the stream, not leave it open for the process to keep.
  const disconnected = await post("/api/mcp/sse/disconnect", {});
  assert.equal(disconnected.body.disconnected, true);
  const started = Date.now();
  while (streams.size > 0 && Date.now() - started < 3000) {
    await new Promise((resolve) => setTimeout(resolve, 25));
  }
  assert.equal(streams.size, 0, "disconnect aborts the GET stream");

  await embedded.close();
  cleanupTemp(workspace);
  cleanupTemp(storage);
  server.closeAllConnections();
  await new Promise((resolve) => server.close(resolve));
});

test("MCP refusals name the reason and keep the registry honest", async () => {
  const workspace = tempDir();
  const storage = tempDir();
  const embedded = await startEmbeddedServer({
    uiDir: path.join(process.cwd(), "media", "ui"),
    storeFile: path.join(storage, "history.json"),
    workspaceRoot: workspace,
    getConfig: () => ({
      routerBaseUrl: "http://127.0.0.1:3001/v1",
      apiKey: "",
      model: "auto",
      contextBudgetTokens: 4000,
      historyMessages: 4,
      sendWorkspaceOutline: false,
    }),
  });
  const get = async (route) => (await fetch(`${embedded.url}${route}`)).json();
  const post = async (route, payload) => {
    const response = await fetch(`${embedded.url}${route}`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload || {}),
    });
    return { status: response.status, body: await response.json() };
  };

  // Streamable HTTP and legacy SSE are both served here; a transport the
  // desktop has and this build does not is named honestly.
  const remote = await post("/api/mcp/servers", {
    name: "remote",
    transport: "http",
    url: "https://example.com/mcp",
  });
  assert.equal(remote.status, 200);
  const legacy = await post("/api/mcp/servers", {
    name: "legacy",
    transport: "websocket",
    url: "https://example.com/mcp",
  });
  assert.equal(legacy.status, 400);
  assert.match(legacy.body.error, /desktop app/);
  const headers = await post("/api/mcp/servers", {
    name: "headed",
    transport: "stdio",
    command: process.execPath,
    headers: { Authorization: "Bearer x" },
  });
  assert.equal(headers.status, 400);
  assert.match(headers.body.error, /no headers/);

  const crossOrigin = await fetch(`${embedded.url}/api/mcp/servers`, {
    method: "POST",
    headers: { "Content-Type": "application/json", Origin: "https://evil.example" },
    body: JSON.stringify({ name: "evil", command: process.execPath }),
  });
  assert.equal(crossOrigin.status, 403);
  assert.match((await crossOrigin.json()).error, /another origin/);

  const unnamed = await post("/api/mcp/servers", { transport: "stdio", command: "node" });
  assert.equal(unnamed.status, 400);
  const unknown = await post("/api/mcp/test", { name: "nope" });
  assert.equal(unknown.status, 404);
  assert.match(unknown.body.error, /No MCP server named/);

  const broken = await post("/api/mcp/servers", {
    name: "broken",
    transport: "stdio",
    command: path.join(storage, "no-such-binary"),
  });
  assert.equal(broken.status, 200);
  const failed = await post("/api/mcp/test", { name: "broken" });
  assert.equal(failed.status, 502);
  assert.match(failed.body.error, /could not start|did not answer/);
  const health = await get("/api/mcp/health");
  assert.equal(health.servers.find((row) => row.name === "broken").health, "unhealthy");
  assert.match(health.servers.find((row) => row.name === "broken").error, /could not start|did not answer/);

  const disabled = await post("/api/mcp/servers", {
    name: "off",
    transport: "stdio",
    command: process.execPath,
    enabled: false,
  });
  assert.equal(disabled.status, 200);
  const call = await post("/api/mcp/call", { server: "off", tool: "echo", arguments: {} });
  assert.equal(call.status, 409);
  assert.match(call.body.error, /disabled/);
  const noTool = await post("/api/mcp/call", { server: "off", tool: "" });
  assert.equal(noTool.status, 400);
  const noLogName = await fetch(`${embedded.url}/api/mcp/logs`);
  assert.equal(noLogName.status, 400);

  await embedded.close();
  cleanupTemp(workspace);
  cleanupTemp(storage);
});

test("agent runs list and call MCP tools only when the run allows it", async () => {
  const workspace = tempDir();
  const storage = tempDir();
  const script = path.join(storage, "fake-mcp.mjs");
  fs.writeFileSync(script, FAKE_MCP);
  const bodies = [];
  const replies = [];
  const embedded = await startEmbeddedServer({
    uiDir: path.join(process.cwd(), "media", "ui"),
    storeFile: path.join(storage, "history.json"),
    workspaceRoot: workspace,
    fetchImpl: async (_url, init) => {
      bodies.push(JSON.parse(init.body));
      const content = replies.length ? replies.shift() : '{"action":"fail","reason":"mock out of replies"}';
      return new Response(
        JSON.stringify({ model: "auto", provider: "mock", choices: [{ message: { content } }] }),
        { status: 200 },
      );
    },
    getConfig: () => ({
      routerBaseUrl: "http://127.0.0.1:3001/v1",
      apiKey: "",
      model: "auto",
      contextBudgetTokens: 4000,
      historyMessages: 4,
      sendWorkspaceOutline: false,
    }),
  });
  const post = async (route, payload) => {
    const response = await fetch(`${embedded.url}${route}`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload || {}),
    });
    return { status: response.status, body: await response.json() };
  };
  const waitRun = async (id, predicate, ms = 10000) => {
    const started = Date.now();
    for (;;) {
      const data = await (await fetch(`${embedded.url}/api/runs/${id}`)).json();
      if (predicate(data)) return data;
      if (Date.now() - started > ms) throw new Error(`timeout; status=${data.status} error=${data.error}`);
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
  };

  // A run cannot promise tools when no server could answer the call.
  const refused = await post("/api/runs", { goal: "use a tool", allowMcp: true });
  assert.equal(refused.status, 400);
  assert.match(refused.body.error, /enabled MCP server/);

  const saved = await post("/api/mcp/servers", {
    name: "echo",
    transport: "stdio",
    command: process.execPath,
    args: [script],
    enabled: true,
  });
  assert.equal(saved.status, 200);

  replies.push('{"action":"mcp","server":"echo","tool":"echo","arguments":{"text":"from the agent"}}');
  replies.push('{"action":"done","summary":"the echo tool answered"}');
  const started = await post("/api/runs", {
    goal: "echo something through the MCP server, then stop",
    allowMcp: true,
    autoApprove: true,
  });
  assert.equal(started.status, 200);
  const done = await waitRun(started.body.run.id, (data) => data.status === "succeeded");
  assert.equal(done.allowMcp, true);
  assert.equal(done.mcpTools, 2);
  assert.deepEqual(done.mcpErrors, []);
  const call = done.stepList.find((step) => step.action === "mcp");
  assert.ok(call, "the MCP call is in the run log");
  assert.match(call.summary, /call echo\.echo/);
  assert.equal(call.output, "echo:from the agent");

  // The first prompt listed the discovered tool and its required argument.
  const prompt = bodies[0].messages.map((message) => message.content).join("\n");
  assert.match(prompt, /mcp: 2 tool\(s\), listed below/);
  assert.match(prompt, /echo\.echo: echo the text back \(required: text\)/);
  assert.match(prompt, /"action":"mcp"/);

  // The same action in a run started without the permission is refused.
  replies.push('{"action":"mcp","server":"echo","tool":"echo","arguments":{"text":"nope"}}');
  const denied = await post("/api/runs", { goal: "use a tool anyway", autoApprove: true });
  assert.equal(denied.status, 200);
  const failed = await waitRun(denied.body.run.id, (data) => data.status === "failed");
  assert.match(failed.error, /MCP tool calls/);
  const attempt = failed.stepList.find((step) => step.action === "mcp");
  assert.match(attempt.output, /without that permission/);

  // Without Auto-approve the call pauses, and the click runs the real tool.
  replies.push('{"action":"mcp","server":"echo","tool":"echo","arguments":{"text":"after approval"}}');
  const paused = await post("/api/runs", { goal: "needs one click", allowMcp: true });
  assert.equal(paused.status, 200);
  const waiting = await waitRun(paused.body.run.id, (data) => data.status === "awaiting_approval");
  assert.equal(waiting.pendingAction.tag, "mcp");
  assert.match(waiting.pendingAction.summary, /call echo\.echo/);
  replies.push('{"action":"done","summary":"the approved call ran"}');
  const approved = await post(`/api/runs/${paused.body.run.id}/approve`, { approve: true });
  assert.equal(approved.status, 200);
  const resumed = await waitRun(paused.body.run.id, (data) => data.status === "succeeded");
  assert.equal(resumed.stepList.find((step) => step.action === "mcp").output, "echo:after approval");

  await embedded.close();
  cleanupTemp(workspace);
  cleanupTemp(storage);
});

test("MCP arguments are checked against the tool's own bounded schema", () => {
  const schema = {
    type: "object",
    required: ["path", "options"],
    properties: {
      path: { type: "string", minLength: 1, maxLength: 20 },
      mode: { type: "string", enum: ["read", "write"] },
      count: { type: "integer", minimum: 1, maximum: 10, multipleOf: 2 },
      flags: { type: "array", items: { type: "boolean" }, maxItems: 2, uniqueItems: true },
      pair: { type: "array", items: [{ type: "string" }, { type: "number" }] },
      options: {
        type: "object",
        required: ["deep"],
        properties: { deep: { $ref: "#/definitions/level" } },
        additionalProperties: false,
      },
    },
    definitions: { level: { type: "integer", exclusiveMinimum: 0 } },
  };

  assert.equal(validateArguments(schema, { path: "a", options: { deep: 2 } }), null);
  // 1.0 is an integer, and an unknown format keyword is the server's business.
  assert.equal(validateArguments(schema, { path: "a", options: { deep: 2 }, count: 2 }), null);
  assert.match(validateArguments(schema, {}), /Missing required argument "path"/);
  assert.match(validateArguments(schema, []), /must be a JSON object/);
  assert.match(validateArguments(schema, { path: 4, options: { deep: 1 } }), /must be string/);
  assert.match(validateArguments(schema, { path: "", options: { deep: 1 } }), /at least 1 characters/);
  assert.match(validateArguments(schema, { path: "a", options: { deep: 1 }, mode: "run" }), /must be one of/);
  assert.match(validateArguments(schema, { path: "a", options: { deep: 1 }, count: 3 }), /must be a multiple of 2/);
  assert.match(validateArguments(schema, { path: "a", options: { deep: 1 }, count: 12 }), /must be at most 10/);
  assert.match(validateArguments(schema, { path: "a", options: { deep: 1 }, flags: [true, true] }), /must not repeat/);
  assert.match(validateArguments(schema, { path: "a", options: { deep: 1 }, flags: [true, false, true] }), /at most 2 items/);
  assert.match(validateArguments(schema, { path: "a", options: { deep: 1 }, pair: ["x", "y"] }), /pair\[1\]" must be number/);
  // A local $ref is followed; a schema this size cannot recurse forever.
  assert.match(validateArguments(schema, { path: "a", options: { deep: 0 } }), /greater than 0/);
  assert.match(validateArguments(schema, { path: "a", options: { deep: 1, extra: true } }), /not declared by the tool/);
  assert.match(validateArguments(schema, { path: "a", options: {} }), /Missing required argument "options\.deep"/);
  const deep = { type: "object", properties: { self: { $ref: "#" } } };
  let nested = {};
  for (let index = 0; index < 40; index += 1) nested = { self: nested };
  assert.equal(validateArguments(deep, nested), null, "depth limit accepts rather than crashes");
  // Keywords outside the subset are not guesses: pattern is left to the server.
  assert.equal(
    validateArguments({ type: "object", properties: { name: { type: "string", pattern: "^a$" } } }, { name: "zzz" }),
    null,
  );
});

test("saved permission rules block, allow and outlive the built-in server", async () => {
  const workspace = tempDir();
  const storage = tempDir();
  const script = path.join(storage, "fake-mcp.mjs");
  fs.writeFileSync(script, FAKE_MCP);
  const replies = [];
  const start = () => startEmbeddedServer({
    uiDir: path.join(process.cwd(), "media", "ui"),
    storeFile: path.join(storage, "history.json"),
    workspaceRoot: workspace,
    fetchImpl: async () => {
      const content = replies.length ? replies.shift() : '{"action":"fail","reason":"mock out of replies"}';
      return new Response(
        JSON.stringify({ model: "auto", provider: "mock", choices: [{ message: { content } }] }),
        { status: 200 },
      );
    },
    getConfig: () => ({
      routerBaseUrl: "http://127.0.0.1:3001/v1",
      apiKey: "",
      model: "auto",
      contextBudgetTokens: 4000,
      historyMessages: 4,
      sendWorkspaceOutline: false,
    }),
  });
  const call = async (embedded, route, payload) => {
    const response = await fetch(`${embedded.url}${route}`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload || {}),
    });
    return { status: response.status, body: await response.json() };
  };
  const waitRun = async (embedded, id, predicate, ms = 10000) => {
    const started = Date.now();
    for (;;) {
      const data = await (await fetch(`${embedded.url}/api/runs/${id}`)).json();
      if (predicate(data)) return data;
      if (Date.now() - started > ms) throw new Error(`timeout; status=${data.status} error=${data.error}`);
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
  };

  let embedded = await start();
  const saved = await call(embedded, "/api/mcp/servers", {
    name: "echo",
    transport: "stdio",
    command: process.execPath,
    args: [script],
    enabled: true,
  });
  assert.equal(saved.status, 200);

  const listed = await (await fetch(`${embedded.url}/api/permissions`)).json();
  assert.deepEqual(listed.actions.map((entry) => entry.id), ["fs_read", "fs_write", "command", "mcp_tool", "network", "git", "router_install", "update", "uninstall", "settings", "extension_tool"]);
  assert.deepEqual(listed.rules, []);

  // A foreign page cannot write policy.
  const crossOrigin = await fetch(`${embedded.url}/api/permissions/grant`, {
    method: "POST",
    headers: { "Content-Type": "application/json", Origin: "https://evil.example" },
    body: JSON.stringify({ action: "mcp_tool", target: "echo.echo", decision: "deny", scope: "always" }),
  });
  assert.equal(crossOrigin.status, 403);

  const denied = await call(embedded, "/api/permissions/grant", {
    action: "mcp_tool",
    target: "echo.echo",
    decision: "deny",
    scope: "always",
  });
  assert.equal(denied.status, 200);

  // The agent cannot call it: the saved deny ends the run by name.
  replies.push('{"action":"mcp","server":"echo","tool":"echo","arguments":{"text":"no"}}');
  const blocked = await call(embedded, "/api/runs", { goal: "call the tool", allowMcp: true, autoApprove: true });
  assert.equal(blocked.status, 200);
  const stopped = await waitRun(embedded, blocked.body.run.id, (data) => data.status === "failed");
  assert.match(stopped.error, /saved permission rule denies mcp_tool on "echo\.echo"/);
  assert.match(stopped.stepList.find((step) => step.action === "mcp").output, /Settings → Permissions/);

  // A person-driven route is refused too, with the same reason.
  const refusedCall = await call(embedded, "/api/mcp/call", { server: "echo", tool: "echo", arguments: { text: "x" } });
  assert.equal(refusedCall.status, 403);
  assert.match(refusedCall.body.error, /saved permission rule denies mcp_tool/);

  const audit = await (await fetch(`${embedded.url}/api/permissions/audit?limit=25`)).json();
  assert.ok(audit.entries.some((entry) => entry.action === "mcp_tool" && /denied by a saved rule/.test(entry.detail)));
  assert.ok(audit.entries.some((entry) => /rule saved/.test(entry.detail)));

  const revoked = await call(embedded, "/api/permissions/revoke", { action: "mcp_tool", target: "echo.echo" });
  assert.equal(revoked.status, 200);
  assert.equal(revoked.body.removed, 1);
  assert.deepEqual((await (await fetch(`${embedded.url}/api/permissions`)).json()).rules, []);

  // A saved allow removes the approval pause the run would otherwise hit,
  // and the rule is on disk: a fresh server process still applies it.
  const allowed = await call(embedded, "/api/permissions/grant", {
    action: "mcp_tool",
    target: "echo.echo",
    decision: "allow",
    scope: "always",
  });
  assert.equal(allowed.status, 200);
  await embedded.close();

  embedded = await start();
  const reloaded = await (await fetch(`${embedded.url}/api/permissions`)).json();
  assert.equal(reloaded.rules.length, 1);
  assert.equal(reloaded.rules[0].decision, "allow");
  replies.push('{"action":"mcp","server":"echo","tool":"echo","arguments":{"text":"allowed"}}');
  replies.push('{"action":"done","summary":"the call ran without a pause"}');
  const run = await call(embedded, "/api/runs", { goal: "call the allowed tool", allowMcp: true });
  assert.equal(run.status, 200);
  const finished = await waitRun(embedded, run.body.run.id, (data) => data.status === "succeeded");
  assert.equal(finished.stepList.find((step) => step.action === "mcp").output, "echo:allowed");

  await embedded.close();
  cleanupTemp(workspace);
  cleanupTemp(storage);
});

test("a saved fs_read rule guards what the agent can read", async () => {
  const workspace = tempDir();
  const storage = tempDir();
  fs.writeFileSync(path.join(workspace, "secret.txt"), "TOP SECRET", "utf8");
  fs.writeFileSync(path.join(workspace, "notes.txt"), "public notes", "utf8");
  const replies = [];
  const embedded = await startEmbeddedServer({
    uiDir: path.join(process.cwd(), "media", "ui"),
    storeFile: path.join(storage, "history.json"),
    workspaceRoot: workspace,
    fetchImpl: async () => {
      const content = replies.length ? replies.shift() : '{"action":"fail","reason":"mock out of replies"}';
      return new Response(
        JSON.stringify({ model: "auto", provider: "mock", choices: [{ message: { content } }] }),
        { status: 200 },
      );
    },
    getConfig: () => ({
      routerBaseUrl: "http://127.0.0.1:3001/v1",
      apiKey: "",
      model: "auto",
      contextBudgetTokens: 4000,
      historyMessages: 4,
      sendWorkspaceOutline: false,
    }),
  });
  const get = async (route) => (await fetch(`${embedded.url}${route}`)).json();
  const post = async (route, payload) => {
    const response = await fetch(`${embedded.url}${route}`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload || {}),
    });
    return { status: response.status, body: await response.json() };
  };
  const waitRun = async (id, predicate, ms = 10000) => {
    const started = Date.now();
    for (;;) {
      const data = await (await fetch(`${embedded.url}/api/runs/${id}`)).json();
      if (predicate(data)) return data;
      if (Date.now() - started > ms) throw new Error(`timeout; status=${data.status} error=${data.error}`);
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
  };

  assert.equal((await get("/api/permissions")).actions[0].id, "fs_read");
  const denied = await post("/api/permissions/grant", {
    action: "fs_read",
    target: "secret.txt",
    decision: "deny",
    scope: "always",
  });
  assert.equal(denied.status, 200);

  // A read the rule denies ends the run by name and never puts the bytes in
  // the log — the point of denying a read is that the model cannot see it.
  replies.push('{"action":"read","path":"secret.txt"}');
  const blocked = await post("/api/runs", { goal: "read the secret" });
  assert.equal(blocked.status, 200);
  const stopped = await waitRun(blocked.body.run.id, (data) => data.status === "failed");
  assert.match(stopped.error, /saved permission rule denies fs_read on "secret\.txt"/);
  assert.match(stopped.stepList.find((step) => step.action === "read").output, /Settings → Permissions/);
  assert.equal(
    stopped.stepList.some((step) => /TOP SECRET/.test(step.output)),
    false,
    "the denied file's contents never reached the log or the prompt",
  );
  const audit = await get("/api/permissions/audit?limit=25");
  assert.ok(audit.entries.some((entry) => entry.action === "fs_read" && /denied by a saved rule/.test(entry.detail)));

  // A saved ask turns a read into an approval pause; the click is the yes.
  await post("/api/permissions/revoke", { action: "fs_read", target: "secret.txt" });
  const asked = await post("/api/permissions/grant", {
    action: "fs_read",
    target: "notes.txt",
    decision: "ask",
    scope: "once",
  });
  assert.equal(asked.status, 200);
  replies.push('{"action":"read","path":"notes.txt"}');
  replies.push('{"action":"done","summary":"read the notes"}');
  const parked = await post("/api/runs", { goal: "read the notes" });
  const waiting = await waitRun(parked.body.run.id, (data) => data.status === "awaiting_approval");
  assert.equal(waiting.pendingAction.tag, "read");
  assert.match(waiting.pendingAction.summary, /notes\.txt/);
  const approved = await post(`/api/runs/${parked.body.run.id}/approve`, { approve: true });
  assert.equal(approved.status, 200);
  const finished = await waitRun(parked.body.run.id, (data) => data.status === "succeeded");
  assert.equal(finished.stepList.find((step) => step.action === "read").output, "public notes");

  await embedded.close();
  cleanupTemp(workspace);
  cleanupTemp(storage);
});

test("a saved deny blocks the editor routes a person clicks", async () => {
  const workspace = tempDir();
  const storage = tempDir();
  fs.writeFileSync(path.join(workspace, "secret.txt"), "TOP SECRET", "utf8");
  fs.writeFileSync(path.join(workspace, "notes.txt"), "public notes", "utf8");
  const embedded = await startEmbeddedServer({
    uiDir: path.join(process.cwd(), "media", "ui"),
    storeFile: path.join(storage, "history.json"),
    workspaceRoot: workspace,
    fetchImpl: async () => new Response(
      JSON.stringify({ model: "auto", provider: "mock", choices: [{ message: { content: '{"action":"done","summary":"ok"}' } }] }),
      { status: 200 },
    ),
    getConfig: () => ({
      routerBaseUrl: "http://127.0.0.1:3001/v1",
      apiKey: "",
      model: "auto",
      contextBudgetTokens: 4000,
      historyMessages: 4,
      sendWorkspaceOutline: false,
    }),
  });
  const call = async (route, method, payload) => {
    const response = await fetch(`${embedded.url}${route}`, {
      method,
      headers: { "Content-Type": "application/json" },
      body: payload === undefined ? undefined : JSON.stringify(payload),
    });
    return { status: response.status, body: await response.json() };
  };

  // Policy is two-sided: a saved deny holds on the routes the person drives,
  // not only on the agent's own actions.
  const granted = await call("/api/permissions/grant", "POST", {
    action: "fs_read",
    target: "secret.txt",
    decision: "deny",
    scope: "always",
  });
  assert.equal(granted.status, 200);

  const blockedRead = await call("/api/workspace/file?path=secret.txt", "GET");
  assert.equal(blockedRead.status, 403);
  assert.match(blockedRead.body.error, /saved permission rule denies fs_read on "secret\.txt"/);
  assert.equal("content" in blockedRead.body, false, "a denied read never returns the bytes");
  const openRead = await call("/api/workspace/file?path=notes.txt", "GET");
  assert.equal(openRead.status, 200);
  assert.equal(openRead.body.content, "public notes");

  // Reading and writing are separate actions: the write needs its own rule.
  const writeRule = await call("/api/permissions/grant", "POST", {
    action: "fs_write",
    target: "secret.txt",
    decision: "deny",
    scope: "always",
  });
  assert.equal(writeRule.status, 200);
  const blockedWrite = await call("/api/workspace/file", "PUT", { path: "secret.txt", content: "overwritten" });
  assert.equal(blockedWrite.status, 403);
  assert.equal(fs.readFileSync(path.join(workspace, "secret.txt"), "utf8"), "TOP SECRET");

  const artifacts = await call("/api/workspace/files", "GET");
  const names = artifacts.body.files.map((file) => file.path);
  assert.equal(names.includes("secret.txt"), false, "a denied file is not offered as an artifact");
  assert.ok(names.includes("notes.txt"));
  assert.equal(artifacts.body.count, names.length);

  await call("/api/permissions/grant", "POST", {
    action: "fs_write",
    target: "locked.txt",
    decision: "deny",
    scope: "always",
  });
  const blockedCreate = await call("/api/workspace/create", "POST", { path: "locked.txt" });
  assert.equal(blockedCreate.status, 403);
  assert.equal(fs.existsSync(path.join(workspace, "locked.txt")), false);

  const created = await call("/api/workspace/create", "POST", { path: "draft.txt" });
  assert.equal(created.status, 200);
  const blockedRename = await call("/api/workspace/rename", "POST", { from: "draft.txt", to: "locked.txt" });
  assert.equal(blockedRename.status, 403, "a rename into a denied path is blocked");
  assert.equal(fs.existsSync(path.join(workspace, "draft.txt")), true);
  const blockedDelete = await call("/api/workspace/delete", "POST", { path: "locked.txt" });
  assert.equal(blockedDelete.status, 403);
  const deleted = await call("/api/workspace/delete", "POST", { path: "draft.txt" });
  assert.equal(deleted.status, 200);
  assert.equal(fs.existsSync(path.join(workspace, "draft.txt")), false);

  const audit = await call("/api/permissions/audit?limit=50", "GET");
  assert.ok(audit.body.entries.some((entry) => entry.action === "fs_write" && /denied by a saved rule/.test(entry.detail)));
  assert.ok(audit.body.entries.some((entry) => entry.action === "fs_read" && entry.target === "secret.txt"));

  await embedded.close();
  cleanupTemp(workspace);
  cleanupTemp(storage);
});

test("a deny rule saved while a run waits blocks the approved action", async () => {
  const workspace = tempDir();
  const storage = tempDir();
  const script = path.join(storage, "fake-mcp.mjs");
  fs.writeFileSync(script, FAKE_MCP);
  const replies = [
    '{"action":"mcp","server":"echo","tool":"echo","arguments":{"text":"should never run"}}',
  ];
  const embedded = await startEmbeddedServer({
    uiDir: path.join(process.cwd(), "media", "ui"),
    storeFile: path.join(storage, "history.json"),
    workspaceRoot: workspace,
    fetchImpl: async () => new Response(
      JSON.stringify({
        model: "auto",
        provider: "mock",
        choices: [{ message: { content: replies.length ? replies.shift() : '{"action":"done","summary":"unexpected"}' } }],
      }),
      { status: 200 },
    ),
    getConfig: () => ({
      routerBaseUrl: "http://127.0.0.1:3001/v1",
      apiKey: "",
      model: "auto",
      contextBudgetTokens: 4000,
      historyMessages: 4,
      sendWorkspaceOutline: false,
    }),
  });
  const post = async (route, payload) => {
    const response = await fetch(`${embedded.url}${route}`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload || {}),
    });
    return { status: response.status, body: await response.json() };
  };
  const waitRun = async (id, predicate, ms = 10000) => {
    const started = Date.now();
    for (;;) {
      const data = await (await fetch(`${embedded.url}/api/runs/${id}`)).json();
      if (predicate(data)) return data;
      if (Date.now() - started > ms) throw new Error(`timeout; status=${data.status} error=${data.error}`);
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
  };

  const saved = await post("/api/mcp/servers", {
    name: "echo",
    transport: "stdio",
    command: process.execPath,
    args: [script],
    enabled: true,
  });
  assert.equal(saved.status, 200);

  // The run parks at the MCP call, waiting for a click.
  const paused = await post("/api/runs", { goal: "call the tool", allowMcp: true });
  assert.equal(paused.status, 200);
  const waiting = await waitRun(paused.body.run.id, (data) => data.status === "awaiting_approval");
  assert.equal(waiting.pendingAction.tag, "mcp");

  // A deny saved while it waits must apply to the action it already queued.
  const denied = await post("/api/permissions/grant", {
    action: "mcp_tool",
    target: "echo.echo",
    decision: "deny",
    scope: "always",
  });
  assert.equal(denied.status, 200);

  const approved = await post(`/api/runs/${paused.body.run.id}/approve`, { approve: true });
  assert.equal(approved.status, 403);
  assert.match(approved.body.error, /saved permission rule denies mcp_tool on "echo\.echo"/);

  const blocked = await waitRun(paused.body.run.id, (data) => data.status === "failed");
  assert.match(blocked.error, /saved permission rule denies mcp_tool/);
  const attempt = blocked.stepList.find((step) => step.action === "mcp");
  assert.match(attempt.output, /Settings → Permissions/);
  assert.equal(
    blocked.stepList.some((step) => step.output === "echo:should never run"),
    false,
    "the tool was never reached",
  );

  await embedded.close();
  cleanupTemp(workspace);
  cleanupTemp(storage);
});

test("the embedded server drives a streamable HTTP MCP server", async () => {
  const workspace = tempDir();
  const storage = tempDir();
  const seen = [];
  let deleted = 0;
  const remote = http.createServer((request, response) => {
    let body = "";
    request.on("data", (chunk) => { body += chunk; });
    request.on("end", () => {
      if (request.method === "DELETE") {
        deleted += 1;
        response.writeHead(204);
        response.end();
        return;
      }
      let message = {};
      try { message = body ? JSON.parse(body) : {}; } catch { /* answered below */ }
      seen.push({
        method: message.method || "",
        session: request.headers["mcp-session-id"] || "",
        auth: request.headers.authorization || "",
      });
      if (message.method === "initialize") {
        response.writeHead(200, { "Content-Type": "application/json", "Mcp-Session-Id": "sess-1" });
        response.end(JSON.stringify({
          jsonrpc: "2.0",
          id: message.id,
          result: { protocolVersion: "2024-11-05", capabilities: {}, serverInfo: { name: "httpfake", version: "7.7.7" } },
        }));
        return;
      }
      if (message.method === "notifications/initialized") {
        response.writeHead(202);
        response.end();
        return;
      }
      if (message.method === "tools/list") {
        // Streamable HTTP allows the answer to arrive as SSE.
        response.writeHead(200, { "Content-Type": "text/event-stream" });
        response.end(`event: message\ndata: ${JSON.stringify({
          jsonrpc: "2.0",
          id: message.id,
          result: { tools: [{ name: "echo", description: "echo over http", inputSchema: { type: "object", required: ["text"] } }] },
        })}\n\n`);
        return;
      }
      if (message.method === "tools/call") {
        response.writeHead(200, { "Content-Type": "application/json" });
        response.end(JSON.stringify({
          jsonrpc: "2.0",
          id: message.id,
          result: { content: [{ type: "text", text: `http:${message.params.arguments.text}` }] },
        }));
        return;
      }
      response.writeHead(200, { "Content-Type": "application/json" });
      response.end(JSON.stringify({ jsonrpc: "2.0", id: message.id, error: { code: -32601, message: "unknown method" } }));
    });
  });
  await new Promise((resolve) => remote.listen(0, "127.0.0.1", resolve));
  const port = remote.address().port;

  const embedded = await startEmbeddedServer({
    uiDir: path.join(process.cwd(), "media", "ui"),
    storeFile: path.join(storage, "history.json"),
    workspaceRoot: workspace,
    getConfig: () => ({
      routerBaseUrl: "http://127.0.0.1:3001/v1",
      apiKey: "",
      model: "auto",
      contextBudgetTokens: 4000,
      historyMessages: 4,
      sendWorkspaceOutline: false,
    }),
  });
  const get = async (route) => (await fetch(`${embedded.url}${route}`)).json();
  const post = async (route, payload) => {
    const response = await fetch(`${embedded.url}${route}`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload || {}),
    });
    return { status: response.status, body: await response.json() };
  };

  // TLS is required off this machine, and unsupported transports are named.
  const insecure = await post("/api/mcp/servers", {
    name: "remote",
    transport: "http",
    url: "http://example.com/mcp",
  });
  assert.equal(insecure.status, 400);
  assert.match(insecure.body.error, /https/);
  const legacy = await post("/api/mcp/servers", {
    name: "old",
    transport: "websocket",
    url: `http://127.0.0.1:${port}/mcp`,
  });
  assert.equal(legacy.status, 400);
  assert.match(legacy.body.error, /desktop app/);

  const saved = await post("/api/mcp/servers", {
    name: "remote",
    transport: "http",
    url: `http://127.0.0.1:${port}/mcp`,
    headers: { Authorization: "Bearer test-token" },
    enabled: true,
  });
  assert.equal(saved.status, 200);
  const listed = await get("/api/mcp");
  assert.equal(listed.servers[0].transport, "http");
  assert.equal(listed.servers[0].url, `http://127.0.0.1:${port}/mcp`);
  // The panel sees header names only; a value is often a bearer token.
  assert.deepEqual(listed.servers[0].headers, ["Authorization"]);

  const tested = await post("/api/mcp/test", { name: "remote" });
  assert.equal(tested.status, 200);
  assert.deepEqual(tested.body.tools.map((tool) => tool.name), ["echo"]);
  assert.deepEqual(tested.body.tools[0].input_schema.required, ["text"]);
  assert.equal(tested.body.version, "7.7.7");
  assert.equal(tested.body.protocol, "2024-11-05");
  // The token rode every request and the assigned session was reused.
  assert.equal(seen.find((entry) => entry.method === "initialize").auth, "Bearer test-token");
  assert.equal(seen.find((entry) => entry.method === "tools/list").session, "sess-1");

  const called = await post("/api/mcp/call", { server: "remote", tool: "echo", arguments: { text: "hi" } });
  assert.equal(called.status, 200);
  assert.equal(called.body.text, "http:hi");
  assert.equal(called.body.is_error, false);

  const disconnected = await post("/api/mcp/remote/disconnect", {});
  assert.equal(disconnected.body.disconnected, true);
  assert.equal(deleted, 1);

  await embedded.close();
  // Keep-alive sockets would otherwise hold the fixture open.
  remote.closeAllConnections();
  await new Promise((resolve) => remote.close(resolve));
  cleanupTemp(workspace);
  cleanupTemp(storage);
});

test("an HTTP MCP server signs in over OAuth and carries the token", async () => {
  const workspace = tempDir();
  const storage = tempDir();
  const seen = [];
  let authorizeHits = 0;
  let challenge = "";
  const fake = http.createServer((request, response) => {
    const base = `http://127.0.0.1:${fake.address().port}`;
    const url = new URL(`http://127.0.0.1${request.url}`);
    const json = (status, body) => {
      response.writeHead(status, { "Content-Type": "application/json" });
      response.end(JSON.stringify(body));
    };
    if (url.pathname === "/.well-known/oauth-protected-resource") {
      json(200, { resource: `${base}/mcp`, authorization_servers: [base] });
      return;
    }
    if (url.pathname === "/.well-known/oauth-authorization-server") {
      json(200, {
        issuer: base,
        authorization_endpoint: `${base}/authorize`,
        token_endpoint: `${base}/token`,
        registration_endpoint: `${base}/register`,
        scopes_supported: ["mcp"],
      });
      return;
    }
    if (url.pathname === "/register" && request.method === "POST") {
      json(200, { client_id: "client-abc", client_secret: "", scope: "mcp" });
      return;
    }
    if (url.pathname === "/authorize") {
      authorizeHits += 1;
      // PKCE and the RFC 8707 resource travel with the request.
      assert.equal(url.searchParams.get("response_type"), "code");
      assert.equal(url.searchParams.get("client_id"), "client-abc");
      assert.equal(url.searchParams.get("code_challenge_method"), "S256");
      assert.equal(url.searchParams.get("resource"), `${base}/mcp`);
      assert.equal(url.searchParams.get("scope"), "mcp");
      challenge = url.searchParams.get("code_challenge") || "";
      const target = new URL(url.searchParams.get("redirect_uri") || "");
      target.searchParams.set("code", "code-1");
      target.searchParams.set("state", url.searchParams.get("state") || "");
      response.writeHead(302, { Location: target.toString() });
      response.end();
      return;
    }
    if (url.pathname === "/token" && request.method === "POST") {
      let body = "";
      request.on("data", (chunk) => { body += chunk; });
      request.on("end", () => {
        const form = new URLSearchParams(body);
        const digest = createHash("sha256")
          .update(form.get("code_verifier") || "")
          .digest("base64")
          .replace(/\+/g, "-")
          .replace(/\//g, "_")
          .replace(/=+$/, "");
        if (form.get("grant_type") !== "authorization_code" || form.get("code") !== "code-1" || digest !== challenge) {
          json(400, { error: "invalid_grant" });
          return;
        }
        json(200, { access_token: "token-1", refresh_token: "refresh-1", token_type: "Bearer", expires_in: 3600 });
      });
      return;
    }
    if (url.pathname === "/mcp" && request.method === "POST") {
      if (request.headers.authorization !== "Bearer token-1") {
        seen.push("refused");
        json(401, { error: "unauthorized" });
        return;
      }
      let body = "";
      request.on("data", (chunk) => { body += chunk; });
      request.on("end", () => {
        const message = body ? JSON.parse(body) : {};
        if (message.method === "initialize") {
          seen.push("initialize");
          response.writeHead(200, { "Content-Type": "application/json", "Mcp-Session-Id": "sess-1" });
          response.end(JSON.stringify({
            jsonrpc: "2.0",
            id: message.id,
            result: { protocolVersion: "2024-11-05", capabilities: {}, serverInfo: { name: "locked", version: "8.8.8" } },
          }));
          return;
        }
        if (message.method === "notifications/initialized") {
          response.writeHead(202);
          response.end();
          return;
        }
        if (message.method === "tools/list") {
          json(200, {
            jsonrpc: "2.0",
            id: message.id,
            result: { tools: [{ name: "echo", description: "echo behind OAuth", inputSchema: { type: "object", required: ["text"] } }] },
          });
          return;
        }
        if (message.method === "tools/call") {
          json(200, {
            jsonrpc: "2.0",
            id: message.id,
            result: { content: [{ type: "text", text: `oauth:${message.params.arguments.text}` }] },
          });
          return;
        }
        json(200, { jsonrpc: "2.0", id: message.id, error: { code: -32601, message: "unknown method" } });
      });
      return;
    }
    response.writeHead(404, { "Content-Type": "text/plain" });
    response.end("not found");
  });
  await new Promise((resolve) => fake.listen(0, "127.0.0.1", resolve));
  const port = fake.address().port;

  const embedded = await startEmbeddedServer({
    uiDir: path.join(process.cwd(), "media", "ui"),
    storeFile: path.join(storage, "history.json"),
    workspaceRoot: workspace,
    // The sign-in opens its authorize URL here instead of a real browser; the
    // fake provider's redirect lands on the module's own loopback callback.
    openBrowser: (target) => { void fetch(target).catch(() => undefined); },
    getConfig: () => ({
      routerBaseUrl: "http://127.0.0.1:3001/v1",
      apiKey: "",
      model: "auto",
      contextBudgetTokens: 4000,
      historyMessages: 4,
      sendWorkspaceOutline: false,
    }),
  });
  const get = async (route) => (await fetch(`${embedded.url}${route}`)).json();
  const post = async (route, payload) => {
    const response = await fetch(`${embedded.url}${route}`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload || {}),
    });
    return { status: response.status, body: await response.json() };
  };

  const saved = await post("/api/mcp/servers", {
    name: "locked",
    transport: "http",
    url: `http://127.0.0.1:${port}/mcp`,
    enabled: true,
  });
  assert.equal(saved.status, 200);

  // Before signing in there is no token, so the server's 401 is the answer.
  const before = await post("/api/mcp/test", { name: "locked" });
  assert.equal(before.status, 502);
  assert.match(before.body.error, /401/);
  assert.equal((await get("/api/mcp/locked/oauth/status")).authorized, false);

  const started = await post("/api/mcp/locked/oauth/start", { approve: true });
  assert.equal(started.status, 200, JSON.stringify(started.body));
  assert.equal(started.body.authorized, true);
  assert.equal(started.body.has_refresh, true);
  assert.match(started.body.message, /Signed in/);
  assert.equal(authorizeHits, 1);

  const status = await get("/api/mcp/locked/oauth/status");
  assert.equal(status.registered, true);
  assert.equal(status.authorized, true);
  assert.equal(status.transport, "http");
  assert.equal(status.manual_header, false);
  assert.equal(status.has_refresh, true);
  assert.ok(status.expires_at > Date.now() / 1000);

  const tested = await post("/api/mcp/test", { name: "locked" });
  assert.equal(tested.status, 200, JSON.stringify(tested.body));
  assert.equal(tested.body.version, "8.8.8");
  assert.ok(seen.includes("initialize"));
  const called = await post("/api/mcp/call", { server: "locked", tool: "echo", arguments: { text: "hi" } });
  assert.equal(called.status, 200);
  assert.equal(called.body.text, "oauth:hi");

  // Forgetting the session clears the token and closes the warm connection.
  const forgotten = await post("/api/mcp/locked/oauth/forget", { name: "locked" });
  assert.equal(forgotten.status, 200);
  assert.equal(forgotten.body.message, "OAuth session removed.");
  assert.equal((await get("/api/mcp/locked/oauth/status")).authorized, false);
  const refused = await post("/api/mcp/test", { name: "locked" });
  assert.equal(refused.status, 502);
  assert.match(refused.body.error, /401/);

  // Unknown servers, stdio servers and a hand-written header are refused by
  // name, not guessed at.
  assert.equal((await post("/api/mcp/ghost/oauth/start", { approve: true })).status, 404);
  await post("/api/mcp/servers", { name: "local", transport: "stdio", command: "node", args: ["-e", "0"] });
  const local = await post("/api/mcp/local/oauth/start", { approve: true });
  assert.equal(local.status, 400);
  assert.match(local.body.error, /stdio server is a local program/);
  await post("/api/mcp/servers", {
    name: "manual",
    transport: "http",
    url: `http://127.0.0.1:${port}/mcp`,
    headers: { Authorization: "Bearer hand-written" },
  });
  const handWritten = await post("/api/mcp/manual/oauth/start", { approve: true });
  assert.equal(handWritten.status, 400);
  assert.match(handWritten.body.error, /hand-written authorization header/);
  const manualStatus = await get("/api/mcp/manual/oauth/status");
  assert.equal(manualStatus.manual_header, true);
  assert.equal(manualStatus.authorized, false);

  await embedded.close();
  fake.closeAllConnections();
  await new Promise((resolve) => fake.close(resolve));
  cleanupTemp(workspace);
  cleanupTemp(storage);
});

test("OAuth discovery refuses metadata that claims another issuer", async () => {
  const { server, url } = await listen((request, response) => {
    if ((request.url || "").startsWith("/.well-known/oauth-authorization-server")) {
      response.writeHead(200, { "Content-Type": "application/json" });
      response.end(JSON.stringify({
        issuer: "http://somewhere.else",
        authorization_endpoint: "http://somewhere.else/authorize",
        token_endpoint: "http://somewhere.else/token",
      }));
      return;
    }
    response.writeHead(404, { "Content-Type": "text/plain" });
    response.end("no");
  });

  // A document found at one place that claims another issuer is not trusted.
  await assert.rejects(
    () => discoverOAuth(`${url}/mcp`),
    /does not match where it was found; refusing it/,
  );

  // The well-known spellings and the PKCE pair are standards shaped.
  assert.deepEqual(
    wellKnownCandidates("http://127.0.0.1:9/mcp", ".well-known/oauth-protected-resource"),
    [
      "http://127.0.0.1:9/.well-known/oauth-protected-resource/mcp",
      "http://127.0.0.1:9/.well-known/oauth-protected-resource",
      "http://127.0.0.1:9/mcp/.well-known/oauth-protected-resource",
    ],
  );
  const verifier = pkceVerifier();
  assert.match(verifier, /^[A-Za-z0-9_-]{43}$/);
  assert.equal(pkceChallenge("verifier"), createHash("sha256").update("verifier").digest("base64url"));

  server.closeAllConnections?.();
  await new Promise((resolve) => server.close(resolve));
});
