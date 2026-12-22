"use strict";

/* JARVIS connection indicator: display rules plus wiring checks. The Rust
 * host API tests cover real authenticated requests and state transitions; this
 * asserts that the shipped UI maps every server status to the requested label
 * and that the protected token never enters the indicator. */

const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { loadApp, evaluate } = require("./harness");

const read = (name) => fs.readFileSync(path.join(__dirname, "..", name), "utf8");
const app = read("app.js");
const unified = read("unified.js");
const css = read("unified.css");

const ui = loadApp();
const call = (expression) => evaluate(ui, expression);

test("JARVIS connection statuses map to the requested labels", () => {
  const expected = {
    connected: "Connected",
    disconnected: "Disconnected",
    connecting: "Connecting",
    auth_failed: "Authentication failed",
    host_api_unavailable: "Host API unavailable",
  };
  for (const [status, label] of Object.entries(expected)) {
    assert.equal(call(`jarvisConnectionLabel(${JSON.stringify(status)})`), label);
  }
  assert.equal(call('jarvisConnectionLabel("unexpected")'), "Disconnected");
});

test("JARVIS connection tones never mark failures as healthy", () => {
  assert.equal(call('jarvisConnectionTone("connected")'), "ok");
  assert.equal(call('jarvisConnectionTone("connecting")'), "warn");
  assert.equal(call('jarvisConnectionTone("disconnected")'), "");
  assert.equal(call('jarvisConnectionTone("auth_failed")'), "bad");
  assert.equal(call('jarvisConnectionTone("host_api_unavailable")'), "bad");
});

test("JARVIS timestamps show never for missing values and unknown for bad input", () => {
  assert.equal(call("formatJarvisTime(null)"), "never");
  assert.equal(call("formatJarvisTime(0)"), "never");
  assert.equal(call("formatJarvisTime('not-a-date')"), "unknown");
  assert.ok(call("formatJarvisTime(1700000000000)").length > 0);
});

test("the Connections page contains the indicator and expandable details", () => {
  assert.match(unified, /\/api\/jarvis-connection/);
  assert.match(unified, /id="jarvisConnectionCard"/);
  assert.match(unified, /id="jarvisConnectionSummary"/);
  assert.match(unified, /id="jarvisConnectionDetails"/);
  for (const field of [
    "JARVIS connection",
    "Host API",
    "Authentication",
    "Last successful connection",
    "Last heartbeat received",
    "JARVIS client identity",
    "Host API address",
    "Authentication verification",
    "Last successful communication",
    "Error information",
  ]) {
    assert.ok(unified.includes(field), `indicator shows ${field}`);
  }
  assert.match(css, /\.jarvis-connection-card/);
  assert.match(css, /\.jarvis-connection-details/);
});

test("live status events refresh the indicator without polling Host API", () => {
  assert.match(app, /data\.type === "jarvis-connection"/);
  assert.match(app, /applyJarvisConnectionEvent/);
  assert.match(unified, /window\.applyJarvisConnectionEvent = function/);
  assert.doesNotMatch(unified, /setInterval\([^)]*jarvis/i);
  assert.doesNotMatch(unified, /authorization|host_token|hostToken/i);
});
