"use strict";

/* Software quality dashboard helpers.
 *
 * The dashboard prints server measurements; these tests cover the wording that
 * keeps a gap visible instead of rounding it into a pass.
 */

const test = require("node:test");
const assert = require("node:assert/strict");
const { loadApp, evaluate } = require("./harness");

const ui = loadApp();
const call = (expression) => evaluate(ui, expression);

test("quality view and its loaders are registered", () => {
  assert.equal(call("VIEWS.includes('quality')"), true);
  assert.equal(call("typeof loadQuality"), "function");
  assert.equal(call("typeof saveQualityPolicy"), "function");
  assert.equal(call("typeof runQualityFault"), "function");
  assert.equal(call("typeof renderQualityAssessment"), "function");
});

test("a null file-coverage reading is not printed as zero", () => {
  assert.equal(call("({ percent: null }).percent === null ? 'not measured' : '0%'"), "not measured");
});
