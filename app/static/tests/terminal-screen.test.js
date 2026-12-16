"use strict";

const { test } = require("node:test");
const assert = require("node:assert");
const Terminal = require("../terminal-screen.js");

test("a cursor position query is answered with the current row and column", () => {
  const term = Terminal.create(20, 4);
  Terminal.feed(term, "hi\x1b[6n");
  assert.deepEqual(Terminal.drainReplies(term), ["\x1b[1;3R"]);
  assert.deepEqual(Terminal.drainReplies(term), []);
  Terminal.feed(term, "\x1b[2;5H\x1b[6");
  Terminal.feed(term, "n");
  assert.deepEqual(Terminal.drainReplies(term), ["\x1b[2;5R"]);
});

test("plain output, carriage return and backspace update the same line", () => {
  const term = Terminal.create(20, 4);
  Terminal.feed(term, "one\r\ntwo\rthree\bX");
  assert.equal(Terminal.text(term), "one\nthreX");
});

test("cursor addressing overwrites instead of appending frames", () => {
  const term = Terminal.create(20, 4);
  Terminal.feed(term, "old one\r\nold two");
  Terminal.feed(term, "\x1b[1;1Hnew");
  assert.equal(Terminal.text(term), "new one\nold two");
});

test("erase display and line clear the requested region", () => {
  const term = Terminal.create(12, 3);
  Terminal.feed(term, "first\r\nsecond");
  Terminal.feed(term, "\x1b[2J\x1b[Hfresh\r\nnext\x1b[2K");
  assert.equal(Terminal.text(term), "fresh");
});

test("scrolling moves old lines into bounded history", () => {
  const term = Terminal.create(8, 2);
  Terminal.feed(term, "a\r\nb\r\nc");
  assert.equal(Terminal.text(term), "a\nb\nc");
  assert.deepEqual(term.history, ["a"]);
});

test("alternate screen keeps the shell screen and restores it", () => {
  const term = Terminal.create(12, 3);
  Terminal.feed(term, "main");
  Terminal.feed(term, "\x1b[?1049h\x1b[2;2Halt");
  assert.equal(Terminal.text(term), "\n alt");
  Terminal.feed(term, "\x1b[?1049l");
  assert.equal(Terminal.text(term), "main");
});

test("DEC line drawing from top is rendered as box characters", () => {
  const term = Terminal.create(12, 2);
  Terminal.feed(term, "\x1b(0lqk\x1b(B");
  assert.equal(Terminal.text(term), "┌─┐");
});

test("tabs advance to the next eight-column stop", () => {
  const term = Terminal.create(20, 2);
  Terminal.feed(term, "a\tb");
  assert.equal(Terminal.text(term), "a       b");
});

test("an escape sequence split across chunks is not printed as text", () => {
  const term = Terminal.create(12, 2);
  Terminal.feed(term, "ab\x1b[3");
  assert.equal(Terminal.text(term), "ab");
  Terminal.feed(term, "1mC");
  assert.equal(Terminal.text(term), "abC");
});

test("resize keeps the cursor inside the new grid", () => {
  const term = Terminal.create(30, 6);
  Terminal.feed(term, "0123456789\r\nsecond\r\nthird");
  Terminal.resize(term, 8, 2);
  assert.equal(term.cols, 8);
  assert.equal(term.rows, 2);
  assert.ok(term.row < 2);
  assert.ok(term.col < 8);
  assert.ok(term.grid.every((line) => line.length <= 8));
});

test("a full-width line wraps to column zero on the next row", () => {
  const term = Terminal.create(4, 3);
  Terminal.feed(term, "abcdeF");
  assert.equal(Terminal.text(term), "abcd\neF");
  assert.deepEqual(Terminal.cursor(term), { row: 1, col: 2, visible: true });
});

test("shrinking height keeps the prompt and moves lost rows into history", () => {
  const term = Terminal.create(10, 5);
  Terminal.feed(term, "one\r\ntwo\r\nthree\r\nfour\r\nfive");
  Terminal.resize(term, 10, 3);
  assert.equal(Terminal.text(term), "one\ntwo\nthree\nfour\nfive");
  assert.equal(term.row, 2);
  assert.deepEqual(term.history, ["one", "two"]);
});

test("shrinking height keeps a prompt near the top visible", () => {
  const term = Terminal.create(10, 5);
  Terminal.feed(term, "prompt\r\nsecond");
  Terminal.resize(term, 10, 3);
  assert.equal(term.row, 1);
  assert.equal(Terminal.text(term), "prompt\nsecond");
  assert.deepEqual(term.history, []);
});

test("cursor save, restore and erase-to-end behave like a terminal", () => {
  const term = Terminal.create(20, 3);
  Terminal.feed(term, "abc\x1b[2;3Hxyz\x1b7\x1b[H123\x1b8Q");
  assert.equal(Terminal.text(term), "123\n  xyzQ");
  Terminal.feed(term, "\x1b[2;4H\x1b[K");
  assert.equal(Terminal.text(term), "123\n  x");
});

test("ANSI colors and attributes render and reset", () => {
  const term = Terminal.create(24, 3);
  Terminal.feed(term, "\x1b[31mred\x1b[0m plain\x1b[1;44mbold\x1b[0m");
  const html = Terminal.html(term, { showCursor: false });
  assert.match(html, /color:var\(--term-color-1\)/);
  assert.match(html, /background-color:var\(--term-color-4\)/);
  assert.match(html, /font-weight:700/);
  assert.match(html, /<\/span> plain</);
});

test("256-color, truecolor, escaping and the cursor are rendered", () => {
  const term = Terminal.create(24, 2);
  Terminal.feed(term, "\x1b[38;5;196mX\x1b[38;2;1;2;3mY<&");
  const html = Terminal.html(term);
  assert.match(html, /rgb\(255,0,0\)/);
  assert.match(html, /rgb\(1,2,3\)/);
  assert.match(html, /&lt;&amp;/);
  assert.match(html, /class="terminal-cursor"/);
});