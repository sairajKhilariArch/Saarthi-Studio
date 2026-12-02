"use strict";

/* Security dashboard contract.
 *
 * The view is only a reader of backend evidence: these tests pin its
 * registration and the absence of an invented score, and they exercise the
 * table/time helpers the panel uses to display findings.
 */

const test = require("node:test");
const assert = require("node:assert/strict");
const { loadApp, evaluate } = require("./harness");

const ui = loadApp();
const call = (expression) => evaluate(ui, expression);

test("security view, loaders and controls are registered", () => {
  assert.equal(call("VIEWS.includes('security')"), true);
  assert.equal(call("typeof loadSecurity"), "function");
  assert.equal(call("typeof renderSecurityReport"), "function");
  assert.equal(call("typeof runSecurityScan"), "function");
  assert.equal(call("typeof setupSecurityControls"), "function");
  assert.equal(call("typeof inspectUntrustedContent"), "function");
});

test("security timestamps never invent a date for a missing value", () => {
  assert.equal(call("securityTime(null)"), "—");
  assert.equal(call("securityTime(0)"), "—");
  assert.equal(call("securityTime('nope')"), "—");
});

test("the report renderer has no numeric score of its own", () => {
  const source = call("renderSecurityReport.toString()");
  assert.ok(source.includes("posture"));
  assert.ok(source.includes("not a certification"));
  assert.ok(!source.includes("securityScore"));
  assert.ok(!source.includes("Math.round(100"));
});
