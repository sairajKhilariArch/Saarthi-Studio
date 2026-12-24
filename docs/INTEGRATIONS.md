# Integrations and interoperability

Phase 23 adds one integration inventory over the systems Sarthi Studio already
uses, plus a small set of outbound connectors that did not exist before. It does
not replace the provider router, MCP client, extension host, permission store,
keychain, Git module or local-runtime client. This document records what was
audited, what is real, and what remains unsupported.

## 1. What already existed

| Integration | Type | Status before Phase 23 | Authentication | Protocol / API | Operations | Permissions | Limitations |
|---|---|---|---|---|---|---|---|
| Named AI providers | AI provider | Working | API key in OS credential store (`provider:<id>`) | OpenAI-compatible HTTPS (`/chat/completions`, `/models`) | Chat, streaming, model list, activation, test | Provider save/test follows settings; agent runs use `fs_read`/`command`/`network`/`git` where relevant | A provider must expose an OpenAI-compatible API; provider-specific non-compatible APIs are not adapted |
| FreeLLMAPI and OmniRoute routers | Local/self-hosted provider router | Working | Router's own configuration | HTTP through the selected router | Start/stop/status, install, health, environment, registry | `router_install`, `settings` for lifecycle | Docker or the external installer is required; the app only owns a router it started |
| Local runtime (Ollama or Colibri) | Local model | Working (fixture-verified; real Colibri model unverified) | Usually none on loopback; optional endpoint auth where configured | Ollama HTTP API (`/api/version`, `/api/tags`, `/api/chat`) and OpenAI-compatible `/v1/models`, `/v1/chat/completions` | Status, model list, pull guidance for Ollama, chat, streaming, stop | Local requests stay local; agent tool use still follows permissions | Only a loopback/reachable local endpoint; Colibri model downloads and embeddings are managed by Colibri and are not exposed by Studio; capabilities are reported only when the runtime lists them |
| MCP servers | Tool server | Working | None, static headers, or OAuth where supported | stdio, streamable HTTP, SSE | Add/remove/enable, test, tool discovery/call, health, logs, pooled sessions, OAuth | `mcp_tool` with namespaced `server.tool` targets; remote URLs require HTTPS off loopback | Tools were supported; resources and prompts were not listed before Phase 23 |
| Extensions | Sandboxed plugin | Working | Extension manifest + host permissions | Declarative manifest, optional Wasm runtime | Catalog, install/remove/enable, panels, provider presets, tools | `workspace.read/write`, `data.read/write`, `network.fetch`, `terminal.run`, `mcp.call`, `extension_tool` | Only `runtime: "wasm"` executes; non-Wasm manifests are installable but inert |
| Skills | Prompt/workflow extension | Working | None | Local skill packages | Install, import, refresh, enable/disable, update, remove, usage | Skill enable/update/remove are app settings actions | Skills extend prompts/instructions, not network protocols |
| Local Git | Source control | Working | Local Git/SSH/credential helper | Real `git` child processes | Diff, stage, unstage, discard, commit, branch, merge, rebase, checkout, remotes, fetch/pull/push, log/show, worktrees | `git` with deny/ask/allow; read routes are ungated | Local workspace only; no hosted-platform API |
| Terminal | Development environment | Working | OS user session | PTY over WebSocket/SSE | Open, input, resize, close, stream | `command` for agent-initiated commands; the user's own terminal is not an agent action | The browser terminal is the user's shell, not a sandbox |
| Filesystem and projects | Workspace | Working | OS file permissions | Local filesystem + SQLite metadata | Read/write, search, index, project switching, file watching | `fs_read`, `fs_write` | Workspace-rooted; path traversal is refused |
| VS Code extension | IDE client | Partial | None / host app session | TypeScript extension + local Node subset server | Open Studio, project/file context, task delegation routes implemented by the extension | Inherits the app's own checks | Not a full IDE bridge: no diagnostics, code navigation, completion or bidirectional agent state; no live detection without the extension running |
| Android client | Remote client | Working | Reach the desktop host over the LAN or an SSH tunnel | HTTPS Host API with a bearer host token | Chat, projects, runs, terminal subsets | Host API bearer wall, body caps and sanitized errors | Host API must be enabled and paired; no desktop integrations UI parity |
| Diagnostics/usage/security | Observability | Working | N/A | Internal SQLite + HTTP | Health, logs, usage, audits, security status | Settings/permissions | Not a third-party monitoring exporter |

Duplication found during the audit: the VS Code extension has a small Node server
that reimplements a subset of routes, and provider presets can come from either
the provider settings or an extension manifest. Neither was duplicated by Phase
23. The new registry reads the existing provider list, local runtime state, MCP
health rows, extension summaries and Git state instead of creating a second copy.

## 2. What Phase 23 added

| Integration | Type | Status | Authentication | Protocol / API | Operations | Permissions | Limitations |
|---|---|---|---|---|---|---|---|
| Custom REST API | API | Implemented, testable | None, bearer token or custom header in OS keychain | HTTPS; plain HTTP only on loopback | GET/POST/PUT/PATCH/DELETE, test, response validation, timeout, idempotent retry, rate-limit handling, latency/logs | `integration_call` (default ask) | No WebSocket, GraphQL or OAuth refresh in this connector; no streaming response UI |
| GitHub | Git platform | Implemented reads, testable | Personal access token in keychain | REST v3 | Test, repositories, branches, commits, pull requests, issues, Actions runs | `integration_call` | Read-only. No creating/merging PRs, comments or reviews. Issues include pull requests as GitHub's API does |
| GitLab | Git platform | Implemented reads, testable | Personal/project access token in keychain | REST v4 | Test, project, branches, commits, merge requests, issues, pipelines | `integration_call` | Read-only. `project` is the raw path (`group/project`); it is URL-encoded for the API request |
| Bitbucket | Git platform | Implemented reads, testable | Access token in keychain | REST 2.0 | Test, repositories, branches, commits, pull requests, issues, pipelines | `integration_call` | Read-only. Owner is the workspace |
| SQLite | Database | Implemented, testable | OS file permissions | Local SQLite, read-only flags | Test, schema inspection, bounded `SELECT`/`WITH`/`PRAGMA`/`EXPLAIN` | `database_query` (default ask) | Read-only, one statement, 200-row cap; no writes, pooling or server-side query timeout |
| Signed webhook | Event integration | Implemented, testable | HMAC-SHA256 secret in keychain | HTTPS POST (plain HTTP only on loopback) | Outgoing subscriptions, incoming verification, retries, delivery history, replay rejection | `integration_call` | Retry worker is process-local and runs while Studio is open; delivery is at-least-once, not exactly-once |
| PostgreSQL | Database | Catalog only | — | — | — | — | **Unsupported**: no driver is compiled in. Do not present it as installed or connected |
| MySQL | Database | Catalog only | — | — | — | — | **Unsupported**: no driver |
| Redis | Cache/database | Catalog only | — | — | — | — | **Unsupported**: no driver |
| VS Code bridge | IDE | Catalog only | — | — | — | — | **Unsupported as a live connection**: the extension is a separate client; no bridge claims a connection unless that extension actually runs |

The catalog marks each unsupported entry with `supported: false` and a reason. It
is listed separately from installed/configured rows, so it cannot be mistaken
for a working integration.

## 3. Lifecycle and status truthfulness

Every custom connector follows the same lifecycle:

1. **Discovery** — the catalog and the four inventory sources.
2. **Configuration** — `POST /api/integrations` with a kind and non-secret config.
3. **Authentication** — a token/secret sent once and written to the OS keychain.
4. **Connection testing** — `POST /api/integrations/:id/test` makes a real request.
5. **Registration** — the connector is saved in `integrations.json` with a stable id.
6. **Capability discovery** — the row lists capabilities implied by kind and auth.
7. **Execution** — REST/request, Git reads, SQLite schema/query, webhook test.
8. **Monitoring** — `integration_health`, `integration_logs`, `integration_deliveries`, `integration_events`.
9. **Disconnection** — enable/disable; credentials can be removed.
10. **Removal** — the entry is removed and its keychain item is deleted; logs remain for audit.

Status is derived, never stored as decoration:

| Status | Meaning |
|---|---|
| `disconnected` | The connector exists but is disabled. |
| `auth_required` | It needs auth and the saved token is missing, empty or past `token_expires_at`. |
| `configured` | Saved and usable, but no successful test has been recorded. |
| `connected` | The latest stored health check succeeded. |
| `failed` | The latest stored health check failed. |
| `installed` | A built-in system exists but the inventory does not perform a connection test for it. |
| `unsupported` | The capability is not available in this build. |

For built-in rows whose connection lives in another module (provider, local
runtime, MCP, extension, Git), the inventory reports `installed` or `configured`
rather than inventing `connected`; use that module's own Test/health control.

## 4. HTTP API added

All routes are registered on the app's local server. State-changing routes (and
the Git read helper routes) pass through the existing local-origin guard; the
incoming webhook route is intentionally unguarded and authenticates with HMAC.

| Route | Purpose |
|---|---|
| `GET /api/integrations` | Inventory, catalog, summary and health. |
| `POST /api/integrations` | Add or update a custom connector. A non-empty token/secret is written once. |
| `POST /api/integrations/:id/enable` | `{enabled: bool}`. |
| `POST /api/integrations/:id/remove` | Remove the entry and its credential. |
| `POST /api/integrations/:id/token/forget` | Delete the saved token. |
| `POST /api/integrations/:id/secret/forget` | Delete the webhook signing secret. |
| `POST /api/integrations/:id/test` | Real connection test. |
| `GET /api/integrations/:id` | One inventory row without secrets. |
| `GET /api/integrations/:id/capabilities` | Declared operations for that row. |
| `POST /api/integrations/:id/request` | REST execution. `{method, path, body?, approve?}`; non-GET requires approval. |
| `GET /api/integrations/:id/git/repos` | Repository discovery where the platform supports it. |
| `GET /api/integrations/:id/git/:operation` | `branches`, `commits`, `pull-requests`, `issues`, `ci` reads. |
| `GET /api/integrations/:id/sqlite/schema` | Read-only schema. |
| `POST /api/integrations/:id/sqlite/query` | `{query, approve?}`; read-only validator. |
| `POST /api/integrations/:id/webhook/test` | Signed test delivery. |
| `GET /api/integrations/:id/deliveries` | Delivery history for one connector. |
| `GET /api/integrations/logs` | Recent logs; optional `integration`, `limit`. |
| `GET /api/integrations/events` | Recorded event history. |
| `POST /api/integrations/events` | Publish a supported event. |
| `POST /api/integrations/:id/events` | Publish an event scoped to one integration. |
| `POST /api/integrations/:id/retry/:delivery` | Retry one delivery. |
| `POST /api/webhooks/:id` | Incoming signed webhook. Not local-origin guarded; HMAC is the authentication. |

Request rules: URL must be HTTPS, or HTTP only for `127.0.0.1`/`localhost`;
credentials in URLs and query strings are refused; paths cannot be absolute,
`//` or contain `..`; redirects are not followed; bodies are capped; a response
is capped and parsed only when it is JSON; rate-limit and 5xx answers are retried
only for idempotent GET (except webhook delivery, which retries by design). The
Git read helpers and the SQLite schema route accept `?approve=true` for a saved
`ask` rule; JSON routes accept `approve: true`.

## 5. MCP

The existing transports, OAuth, permission gating, tool-schema validation,
health, logs and pooled sessions are unchanged. Phase 23 adds optional discovery:
after `initialize`, if the server declares `resources` or `prompts`, Studio calls
`resources/list` and `prompts/list` and displays metadata in the MCP panel. It
does not execute prompts or read resource contents, and it never sends a
`resources/list` to a server that did not declare the capability. Tool outputs
remain untrusted input for the model; a tool call still requires an `mcp_tool`
allow rule and is still namespaced by server.

Real test: a mock streamable-HTTP server declared all three capabilities and the
test handshake discovered one tool (empty list), one resource and one prompt,
with descriptions capped and no execution. See `mcp::tests::declared_resources_and_prompts_are_discovered_without_running_them`.

## 6. AI provider interoperability

The existing provider list, active provider, model list, fallback chain, streaming,
tool calling and capability normalization are preserved. The integration inventory
reports named providers and the local runtime read-only; it does not replace their
settings. Custom endpoints are configured through the existing provider screen
(`/api/providers`) or an extension's declarative `providers` preset. No source edit
is needed. A provider that only speaks a non-OpenAI-compatible API is not claimed
as supported.

An external Microsoft Store FreeLLMAPI desktop gateway is also available as a
separate named provider (`freellmapi-external`), managed from its own card in
Settings -> Connection. It is distinct from Studio's internal FreeLLMAPI router:
the card has its own base URL, model, enable/disable toggle and active-provider
switch, stores its unified API key in the OS credential store, uses GET /models
for detection and quota-free status checks, and runs a layered connection test
(including one minimal inference request when the user explicitly tests). The
internal router keeps its own lifecycle and settings, and the JARVIS Host API on
port 8766 is not changed. See `docs/FREELLMAPI-EXTERNAL.md`.

## 7. Authentication, permissions and secrets

- Credentials live in the OS credential store under `integration:<id>`, as a JSON
  value `{token, webhook_secret}`. `integrations.json` contains only non-secret
  config and an id.
- Read APIs return `auth: {configured, header_name, expires_at}` — never the value.
  Logs contain method, status, latency and error text, never request headers or
  bodies.
- `token_expires_at` (Unix seconds) makes an expired token report `auth_required`;
  testing an expired token returns 401. OAuth refresh is not implemented for
  custom connectors.
- New permission actions: `integration_call` and `database_query`. They default
  to `ask` for agent and extension paths. A route a person clicks is consent
  under the existing permission model, so no rule means it runs; a saved `ask`
  rule returns 409 until the request carries `approve: true` (GET helper routes
  accept `?approve=true`). They are separate from `network` so a rule can allow
  general fetching but deny a named integration, or the reverse. A saved deny
  still wins. Every executed call is audited by the existing permission recorder.
- Incoming webhooks use HMAC-SHA256 over
  `"{timestamp}.{delivery_id}.{body}"`, header `sha256=<hex>`, a ±300-second
  window and a `(integration, delivery_id)` uniqueness check. A repeated id is
  rejected even with a valid signature.

## 8. Developer SDK and examples

There is no separately published SDK package. The stable developer surface is:

1. The HTTP contract above (JSON in/out).
2. The extension manifest contract already documented in `app/src/extensions.rs`
   and the Extensions settings section (id, version, `api_version`,
   `requires_studio`, runtime, tools, panels, providers, permissions).
3. A connector payload example: `docs/integrations/example-rest-connector.json`.

A connector payload uses this shape:

```json
{
  "name": "Inventory API",
  "kind": "rest",
  "config": {
    "base_url": "https://api.example.com/v1",
    "test_path": "health",
    "auth": "bearer",
    "timeout_seconds": "15",
    "retries": "0"
  },
  "token": "written once to the OS keychain, never returned",
  "events": ["project.created"]
}
```

Supported `kind` values for custom connectors are `rest`, `github`, `gitlab`,
`bitbucket`, `sqlite` and `webhook`. The server validates config per kind and
rejects unknown keys. To build a richer integration, implement an extension with
a Wasm runtime; do not add a second extension loader.

## 9. Testing and known limitations

Automated coverage added:

- 11 backend tests in `integrations.rs`: URL/path validation, config-secret
  rejection, expiry, status truthfulness, secret redaction, HMAC vector, event
  matching, SQLite read-only/schema/query limits, and a real mocked HTTP retry.
- 1 MCP discovery test with a mock server declaring tools/resources/prompts.
- 5 frontend tests for status labels and inventory display rules.
- Existing MCP tests (43, including the new discovery case), permission, Git,
  provider, local-runtime and security suites continue to run.

Not verified / not implemented:

- No live third-party GitHub, GitLab, Bitbucket, webhook receiver or PostgreSQL
  service was contacted; those connectors are covered by request construction and
  mocks, not a real account.
- No WebSocket, GraphQL, SSE client connector, OAuth refresh, connection pooling
  across requests (a new client per call), or streaming response body in the UI.
- SQLite has a bounded row count but no per-query wall-clock timeout; a runaway
  query can still occupy the request until SQLite returns.
- PostgreSQL, MySQL, Redis and a live VS Code bridge are catalog-only.
- The webhook retry queue is in-memory and requires the app process to stay open;
  a restart does not resume pending deliveries. Incoming events are stored but do
  not trigger arbitrary user code.
- macOS/Windows were not run on this host; path handling is platform-aware and
  the Rust code is compiled for them in CI, but credential-store and endpoint
  behavior were not exercised there in this phase.
- The integration UI was not screenshot-verified or clicked through in this
  phase; the frontend tests assert display rules and the route tests assert the
  server contract.
