"use strict";

/* External FreeLLMAPI provider UI: browser-free checks of the labels, the
 * status rendering, and the separation from the internal router. Network and
 * permission paths are covered by the Rust handler tests in ai::freellmapi. */

const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { loadApp, evaluate } = require("./harness");

const ui = loadApp();
const call = (expression) => evaluate(ui, expression);
const html = fs.readFileSync(path.join(__dirname, "..", "index.html"), "utf8");
const script = fs.readFileSync(path.join(__dirname, "..", "app.js"), "utf8");

test("external FreeLLMAPI statuses use the required labels", () => {
  const states = {
    connected: "Connected",
    connecting: "Connecting…",
    disconnected: "Disconnected",
    auth_failed: "Authentication failed",
    service_unavailable: "Service unavailable",
    model_unavailable: "Model unavailable",
  };
  for (const [state, label] of Object.entries(states)) {
    assert.equal(call(`externalFreeStatusLabel(${JSON.stringify(state)})`), label);
  }
  assert.equal(call('externalFreeStatusLabel("unknown")'), "Disconnected");
});

test("the external provider card is separate from the internal router note", () => {
  assert.match(html, /id="internalRouterNote"/);
  assert.match(html, /Internal FreeLLMAPI router:/);
  assert.match(html, /id="externalFreeLlmApiCard"/);
  assert.match(html, /External FreeLLMAPI \(Microsoft Store desktop\)/);
  assert.match(html, /not<\/strong> the internal router/);
  assert.match(html, /Host API on port 8766/);
  for (const id of [
    "externalFreeName",
    "externalFreeStatus",
    "externalFreeEndpoint",
    "externalFreeBaseUrl",
    "externalFreeModel",
    "externalFreeKey",
    "externalFreeKeyStatus",
    "externalFreeTest",
    "externalFreeRefresh",
    "externalFreeEnable",
    "externalFreeActivate",
    "externalFreeUseInternal",
    "externalFreeDetect",
    "externalFreeCandidates",
  ]) {
    assert.match(html, new RegExp(`id="${id}"`), `missing ${id}`);
  }
});

test("the API key field is a password field with no value and no key in page source", () => {
  const input = html.match(/<input[^>]*id="externalFreeKey"[^>]*>/);
  assert.ok(input, "external key input exists");
  assert.match(input[0], /type="password"/);
  assert.doesNotMatch(input[0], /\svalue=/);
  assert.match(input[0], /autocomplete="new-password"/);
  assert.doesNotMatch(script, /UNIFIED_API_KEY\s*=/);
});

test("external actions call the dedicated backend routes with permission retry", () => {
  for (const endpoint of ["/api/freellmapi/external", "/api/freellmapi/external/detect",
    "/api/freellmapi/external/save", "/api/freellmapi/external/test",
    "/api/freellmapi/external/models", "/api/freellmapi/external/enable",
    "/api/freellmapi/external/select"]) {
    assert.ok(script.includes(endpoint), `missing ${endpoint}`);
  }
  assert.match(script, /confirmApproval:\s*true/);
  assert.match(script, /max_tokens=1/);
});

test("renderExternalFreeLlmApi shows status, host/port and key state without the key", () => {
  const result = call(`(() => {
    renderExternalFreeLlmApi({
      name: "FreeLLMAPI (external)",
      state: "auth_failed",
      message: "HTTP 401: invalid API key",
      configured: true,
      enabled: true,
      active: false,
      provider_selection: "internal-router",
      has_key: true,
      base_url: "http://127.0.0.1:31415/v1",
      host: "127.0.0.1",
      port: 31415,
      model: "auto",
      models: ["auto", "gpt-x"],
    });
    return {
      status: document.getElementById("externalFreeStatus").textContent,
      endpoint: document.getElementById("externalFreeEndpoint").value,
      keyStatus: document.getElementById("externalFreeKeyStatus").textContent,
      keyValue: document.getElementById("externalFreeKey").value,
      keyPlaceholder: document.getElementById("externalFreeKey").placeholder,
      active: document.getElementById("externalFreeActive").textContent,
      baseUrl: document.getElementById("externalFreeBaseUrl").value,
      model: document.getElementById("externalFreeModel").value,
    };
  })()`);
  assert.match(result.status, /Authentication failed/);
  assert.match(result.status, /invalid API key/);
  assert.equal(result.endpoint, "127.0.0.1:31415");
  assert.match(result.keyStatus, /API key configured in the OS credential store/);
  assert.doesNotMatch(result.keyStatus, /save-secret-key/);
  assert.equal(result.keyValue, "");
  assert.doesNotMatch(result.keyPlaceholder, /save-secret-key/);
  assert.match(result.active, /Selected provider: internal router/);
  assert.equal(result.baseUrl, "http://127.0.0.1:31415/v1");
  assert.equal(result.model, "auto");
});

test("the generic provider list stays separate from the external card", () => {
  assert.match(script, /if \(row\.id === "freellmapi-external"\) return;/);
  assert.equal(call("typeof wireExternalFreeLlmApi"), "function");
  assert.equal(call("typeof loadExternalFreeLlmApi"), "function");
});
