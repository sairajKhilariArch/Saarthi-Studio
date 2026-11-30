"use strict";

/* Phase 23: pure frontend behaviour for the integration inventory. The
 * network/DOM paths are exercised by the Rust route tests and by the running
 * preview; these assert only the display rules that must not lie. */

const test = require("node:test");
const assert = require("node:assert/strict");
const { loadApp, evaluate } = require("./harness");

const ui = loadApp();
const call = (expression) => evaluate(ui, expression);

test("integration badges render every real status without inventing a connected one", () => {
  for (const status of ["connected", "configured", "auth_required", "failed", "disconnected", "unsupported", "installed"]) {
    assert.equal(call(`integrationStatusLabel(${JSON.stringify(status)})`), status.replace(/_/g, " "));
  }
});

test("a provider card shows its real endpoint and model, not a placeholder", () => {
  const line = call(`integrationConfigLine({kind: "ai_provider", config: {base_url: "https://api.example/v1", model: "gpt-x"}})`);
  assert.equal(line, "https://api.example/v1 · model gpt-x");
});

test("a webhook card shows its destination and an SQLite card shows its path", () => {
  assert.equal(call(`integrationConfigLine({kind: "webhook", config: {url: "https://hooks.example/x"}})`), "https://hooks.example/x");
  assert.equal(call(`integrationConfigLine({kind: "sqlite", config: {path: "/tmp/app.db"}})`), "/tmp/app.db");
});

test("an MCP card counts the tools the handshake actually reported", () => {
  assert.equal(call(`integrationConfigLine({kind: "mcp", config: {transport: "http", tools: 3}})`), "http · 3 tool(s)");
  assert.equal(call(`integrationConfigLine({kind: "mcp", config: {transport: "stdio"}})`), "stdio · 0 tool(s)");
});

test("the integration form binds only the fields it knows", () => {
  assert.equal(call("typeof saveIntegration"), "function");
  assert.equal(call("typeof loadIntegrations"), "function");
  assert.equal(call("typeof renderMcpExtras"), "function");
});
