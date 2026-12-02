"use strict";

/* Knowledge dashboard contract.
 *
 * The panel is a reader of the local knowledge tables. These checks pin its
 * registration and the storage formatter, which is the only number it formats
 * itself; the counts are copied from the API response.
 */

const test = require("node:test");
const assert = require("node:assert/strict");
const { loadApp, evaluate } = require("./harness");

const ui = loadApp();
const call = (expression) => evaluate(ui, expression);

test("knowledge view, loader and controls are registered", () => {
  assert.equal(call("VIEWS.includes('knowledge')"), true);
  assert.equal(call("typeof loadKnowledge"), "function");
  assert.equal(call("typeof wireKnowledge"), "function");
  assert.equal(call("typeof knowledgeCard"), "function");
});

test("knowledge storage is formatted from measured bytes only", () => {
  assert.equal(call("formatKB(0)"), "0 B");
  assert.equal(call("formatKB(512)"), "512 B");
  assert.equal(call("formatKB(2048)"), "2 KB");
  assert.equal(call("formatKB(1572864)"), "1.5 MB");
  assert.equal(call("formatKB(null)"), "0 B");
});
