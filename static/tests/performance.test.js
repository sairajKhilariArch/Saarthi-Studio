"use strict";

/* Performance dashboard helpers.
 *
 * A missing platform measurement must render as unavailable, never as zero or
 * an estimate. These tests pin that wording and the page registration.
 */

const test = require("node:test");
const assert = require("node:assert/strict");
const { loadApp, evaluate } = require("./harness");

const ui = loadApp();
const call = (expression) => evaluate(ui, expression);

test("performance view, renderer and controls are registered", () => {
  assert.equal(call("VIEWS.includes('performance')"), true);
  assert.equal(call("typeof loadPerformance"), "function");
  assert.equal(call("typeof renderPerformance"), "function");
  assert.equal(call("typeof runPerformanceBenchmark"), "function");
  assert.equal(call("typeof savePerformanceSettings"), "function");
});

test("an unavailable measurement is not printed as zero", () => {
  assert.equal(call("perfNumber(null, 1, '%')"), "unavailable");
  assert.equal(call("perfBytes(undefined)"), "unavailable");
  assert.equal(call("perfNumber(0, 0, ' ms')"), "0 ms");
  assert.equal(call("perfBytes(1048576)"), "1.0 MB");
});
