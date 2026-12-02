"use strict";

/* Collaboration dashboard helpers.
 *
 * The page reads every number from the backend report; these tests pin the
 * registration of the view and the two client-side decisions that keep a
 * selected project and an explicitly unavailable limit visible.
 */

const test = require("node:test");
const assert = require("node:assert/strict");
const { loadApp, evaluate } = require("./harness");

const ui = loadApp();
const call = (expression) => evaluate(ui, expression);

test("collaboration view, loaders and live wiring are registered", () => {
  // The view key has to match the DOM ids `collabView`/`collabBtn`; the old
  // `collaboration` key hid every pane when Team was selected.
  assert.equal(call("VIEWS.includes('collab')"), true);
  assert.equal(call("VIEWS.includes('collaboration')"), false);
  assert.equal(call("typeof loadCollab"), "function");
  assert.equal(call("typeof renderCollabOverview"), "function");
  assert.equal(call("typeof startCollabLive"), "function");
  assert.equal(call("typeof stopCollabLive"), "function");
  assert.equal(call("typeof createCollabOrg"), "function");
  assert.equal(call("typeof loadCollabProjectMembers"), "function");
  assert.equal(call("typeof commentCollabReview"), "function");
});

test("a dashboard card keeps its label, measured value and note", () => {
  const card = call('(() => { const c = collabCard("Members", 3, "2 online"); return [c.className, c.children[0].textContent, c.children[1].textContent, c.children[2].textContent].join("|"); })()');
  assert.equal(card, "stat-card|Members|3|2 online");
  assert.equal(call("(() => { document.getElementById('collabProjectSelect').value = 'p1'; return collabProjectId(); })()"), "p1");
});
