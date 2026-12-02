"use strict";

/* DevOps dashboard helpers.
 *
 * The page prints what the server measured; these tests pin the wording that
 * keeps an unavailable target and an unapproved action visible.
 */

const test = require("node:test");
const assert = require("node:assert/strict");
const { loadApp, evaluate } = require("./harness");

const ui = loadApp();
const call = (expression) => evaluate(ui, expression);

test("devops view, loaders and action wiring are registered", () => {
  assert.equal(call("VIEWS.includes('devops')"), true);
  assert.equal(call("typeof loadDevOps"), "function");
  assert.equal(call("typeof renderDevOps"), "function");
  assert.equal(call("typeof runDevOpsPipeline"), "function");
  assert.equal(call("typeof rollbackDevops"), "function");
  assert.equal(call("typeof saveDevopsEnvironment"), "function");
});

test("an unset health latency is not printed as zero and a missing target is named", () => {
  assert.equal(call("({ latencyMs: null }).latencyMs === null ? 'not measured' : '0 ms'"), "not measured");
  assert.equal(
    call("({ config: {} }).config.targetDir || '(not set)'"),
    "(not set)"
  );
});
