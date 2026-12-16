(function (root, factory) {
  const api = factory();
  if (typeof module === "object" && module.exports) module.exports = api;
  else root.SaarthiTerminal = api;
})(typeof globalThis !== "undefined" ? globalThis : this, function () {
  "use strict";

  /* A bounded ANSI screen for the real PTY stream. The shell is still the
     user's shell: this only interprets what the PTY already sent, so curses
     programs (top, less, editors) paint into a character grid instead of
     having their cursor moves stripped and their frames appended forever. */
  const MAX_HISTORY = 2000;
  const MAX_COLS = 500;
  const MAX_ROWS = 200;

  const clamp = (value, min, max) => Math.min(max, Math.max(min, value));
  const blank = (cols) => " ".repeat(cols);
  const blankGrid = (cols, rows) => Array.from({ length: rows }, () => blank(cols));

  /* DEC special graphics, used by top and other ncurses programs for boxes. */
  const DEC_GRAPHICS = {
    "`": "◆", a: "▒", f: "°", g: "±", j: "┘", k: "┐", l: "┌", m: "└",
    n: "┼", o: "⎺", p: "⎻", q: "─", r: "⎼", s: "⎽", t: "├", u: "┤",
    v: "┴", w: "┬", x: "│", y: "≤", z: "≥", "{": "π", "|": "≠",
    "}": "£", "~": "·",
  };

  function fresh(cols, rows) {
    cols = clamp(Math.round(Number(cols) || 80), 1, MAX_COLS);
    rows = clamp(Math.round(Number(rows) || 24), 1, MAX_ROWS);
    return {
      cols,
      rows,
      grid: blankGrid(cols, rows),
      row: 0,
      col: 0,
      scrollTop: 0,
      scrollBottom: rows - 1,
      pendingWrap: false,
      history: [],
      alt: false,
      saved: null,
      cursorVisible: true,
      insert: false,
      g0: "B",
      g1: "B",
      useG1: false,
      savedCursor: { row: 0, col: 0 },
      pending: "",
      // Answers the emulator owes the shell (for example a cursor-position
      // report); drained and written back to the PTY by the caller.
      replies: [],
    };
  }

  function create(cols, rows) {
    return fresh(cols, rows);
  }

  function reset(term, cols, rows) {
    const next = fresh(cols == null ? term.cols : cols, rows == null ? term.rows : rows);
    Object.assign(term, next);
    return term;
  }

  /* Local resize mirrors the PTY resize the server receives. Lines are clipped
     or padded, and a curses program redraws after its SIGWINCH. Height shrink
     anchors the bottom (the prompt stays visible) and moves lost lines into
     history, the same way a desktop terminal does. */
  function resize(term, cols, rows) {
    cols = clamp(Math.round(Number(cols) || term.cols), 1, MAX_COLS);
    rows = clamp(Math.round(Number(rows) || term.rows), 1, MAX_ROWS);
    const fit = (line) => (line.length >= cols ? line.slice(0, cols) : line.padEnd(cols));
    const oldRows = term.grid.length;
    if (rows < oldRows) {
      // Keep the cursor row visible. Drop only the top rows needed to bring a
      // cursor below the new bottom back on screen; otherwise trim blank rows
      // from the bottom so a prompt near the top does not disappear.
      const drop = Math.max(0, term.row - rows + 1);
      if (drop > 0) {
        const removed = term.grid.splice(0, drop);
        if (!term.alt) {
          removed.forEach((line) => term.history.push(line.replace(/\s+$/, "")));
          if (term.history.length > MAX_HISTORY) term.history.splice(0, term.history.length - MAX_HISTORY);
        }
        term.row = clamp(term.row - drop, 0, rows - 1);
      }
      term.grid = term.grid.slice(0, rows);
    }
    term.grid = term.grid.map(fit);
    while (term.grid.length < rows) term.grid.push(blank(cols));
    if (term.saved) {
      const savedRows = term.saved.grid.length;
      term.saved.grid = (savedRows > rows ? term.saved.grid.slice(savedRows - rows) : term.saved.grid).map(fit);
      while (term.saved.grid.length < rows) term.saved.grid.push(blank(cols));
    }
    term.cols = cols;
    term.rows = rows;
    term.row = clamp(term.row, 0, rows - 1);
    term.col = clamp(term.col, 0, cols - 1);
    term.scrollTop = 0;
    term.scrollBottom = rows - 1;
    term.pendingWrap = false;
    return term;
  }

  function lineAt(term, row) {
    if (!term.grid[row]) term.grid[row] = blank(term.cols);
    return term.grid[row];
  }

  function lineFeed(term) {
    term.pendingWrap = false;
    if (term.row === term.scrollBottom) scrollUp(term, 1);
    else if (term.row < term.rows - 1) term.row += 1;
  }

  function scrollUp(term, count) {
    for (let index = 0; index < count; index += 1) {
      const removed = term.grid.splice(term.scrollTop, 1)[0] || blank(term.cols);
      term.grid.splice(term.scrollBottom, 0, blank(term.cols));
      if (!term.alt && term.scrollTop === 0) {
        term.history.push(removed.replace(/\s+$/, ""));
        if (term.history.length > MAX_HISTORY) term.history.splice(0, term.history.length - MAX_HISTORY);
      }
    }
  }

  function scrollDown(term, count) {
    for (let index = 0; index < count; index += 1) {
      term.grid.splice(term.scrollBottom, 1);
      term.grid.splice(term.scrollTop, 0, blank(term.cols));
    }
  }

  function eraseLine(term, mode) {
    const line = lineAt(term, term.row);
    if (mode === 1) term.grid[term.row] = (blank(term.col + 1) + line.slice(term.col + 1)).slice(0, term.cols);
    else if (mode === 2) term.grid[term.row] = blank(term.cols);
    else term.grid[term.row] = line.slice(0, term.col) + blank(term.cols - term.col);
  }

  function eraseDisplay(term, mode) {
    if (mode === 3) term.history = [];
    if (mode === 0) {
      eraseLine(term, 0);
      for (let row = term.row + 1; row < term.rows; row += 1) term.grid[row] = blank(term.cols);
    } else if (mode === 1) {
      eraseLine(term, 1);
      for (let row = 0; row < term.row; row += 1) term.grid[row] = blank(term.cols);
    } else {
      for (let row = 0; row < term.rows; row += 1) term.grid[row] = blank(term.cols);
    }
  }

  function insertLines(term, count) {
    if (term.row < term.scrollTop || term.row > term.scrollBottom) return;
    for (let index = 0; index < count; index += 1) {
      term.grid.splice(term.row, 0, blank(term.cols));
      term.grid.splice(term.scrollBottom + 1, 1);
    }
  }

  function deleteLines(term, count) {
    if (term.row < term.scrollTop || term.row > term.scrollBottom) return;
    for (let index = 0; index < count; index += 1) {
      term.grid.splice(term.row, 1);
      term.grid.splice(term.scrollBottom, 0, blank(term.cols));
    }
  }

  function saveCursor(term) {
    term.savedCursor = { row: term.row, col: term.col };
  }

  function restoreCursor(term) {
    term.row = clamp(term.savedCursor.row, 0, term.rows - 1);
    term.col = clamp(term.savedCursor.col, 0, term.cols - 1);
    term.pendingWrap = false;
  }

  function enterAlt(term) {
    if (term.alt) return;
    term.saved = {
      grid: term.grid.slice(),
      row: term.row,
      col: term.col,
      scrollTop: term.scrollTop,
      scrollBottom: term.scrollBottom,
    };
    term.alt = true;
    term.grid = blankGrid(term.cols, term.rows);
    term.row = 0;
    term.col = 0;
    term.scrollTop = 0;
    term.scrollBottom = term.rows - 1;
    term.pendingWrap = false;
  }

  function leaveAlt(term) {
    if (!term.alt) return;
    const saved = term.saved;
    term.alt = false;
    term.saved = null;
    if (saved) {
      term.grid = saved.grid;
      term.row = clamp(saved.row, 0, term.rows - 1);
      term.col = clamp(saved.col, 0, term.cols - 1);
      term.scrollTop = saved.scrollTop;
      term.scrollBottom = saved.scrollBottom;
    }
    resize(term, term.cols, term.rows);
  }

  function setMode(term, values, enabled, privateMode) {
    if (!privateMode) {
      if (values.includes(4)) term.insert = enabled;
      return;
    }
    for (const value of values) {
      if (value === 25) term.cursorVisible = enabled;
      if (value === 47 || value === 1047 || value === 1049) {
        if (enabled) enterAlt(term);
        else leaveAlt(term);
      }
    }
  }

  function applyCsi(term, params, final) {
    const privateMode = /^[?<>]/.test(params);
    const clean = params.replace(/^[?<>]/, "");
    const values = (clean.match(/\d+/g) || []).map((value) => Number(value));
    const count = (index) => values[index] || 1;
    const mode = values[0] || 0;
    switch (final) {
      case "A": term.row = clamp(term.row - count(0), 0, term.rows - 1); term.pendingWrap = false; break;
      case "B": term.row = clamp(term.row + count(0), 0, term.rows - 1); term.pendingWrap = false; break;
      case "C": term.col = clamp(term.col + count(0), 0, term.cols - 1); term.pendingWrap = false; break;
      case "D": term.col = clamp(term.col - count(0), 0, term.cols - 1); term.pendingWrap = false; break;
      case "E": term.row = clamp(term.row + count(0), 0, term.rows - 1); term.col = 0; term.pendingWrap = false; break;
      case "F": term.row = clamp(term.row - count(0), 0, term.rows - 1); term.col = 0; term.pendingWrap = false; break;
      case "G": term.col = clamp(count(0) - 1, 0, term.cols - 1); term.pendingWrap = false; break;
      case "H": case "f":
        term.row = clamp(count(0) - 1, 0, term.rows - 1);
        term.col = clamp(count(1) - 1, 0, term.cols - 1);
        term.pendingWrap = false;
        break;
      case "d": term.row = clamp(count(0) - 1, 0, term.rows - 1); term.pendingWrap = false; break;
      case "J": eraseDisplay(term, mode); break;
      case "K": eraseLine(term, mode); break;
      case "L": insertLines(term, count(0)); break;
      case "M": deleteLines(term, count(0)); break;
      case "P": {
        const line = lineAt(term, term.row);
        term.grid[term.row] = line.slice(0, term.col) + line.slice(term.col + count(0)).padEnd(term.cols - term.col);
        break;
      }
      case "@": {
        const line = lineAt(term, term.row);
        term.grid[term.row] = (line.slice(0, term.col) + blank(count(0)) + line.slice(term.col)).slice(0, term.cols).padEnd(term.cols);
        break;
      }
      case "X": {
        const line = lineAt(term, term.row);
        term.grid[term.row] = line.slice(0, term.col) + blank(count(0)) + line.slice(term.col + count(0));
        break;
      }
      case "S": scrollUp(term, count(0)); break;
      case "T": scrollDown(term, count(0)); break;
      case "r":
        term.scrollTop = clamp(count(0) - 1, 0, term.rows - 1);
        term.scrollBottom = clamp((values[1] || term.rows) - 1, term.scrollTop, term.rows - 1);
        term.row = 0;
        term.col = 0;
        term.pendingWrap = false;
        break;
      case "s": saveCursor(term); break;
      case "u": restoreCursor(term); break;
      case "h": setMode(term, values, true, privateMode); break;
      case "l": setMode(term, values, false, privateMode); break;
      case "n":
        // Device Status Report: ESC[6n asks where the cursor is. Windows
        // PowerShell/PSReadLine waits for this answer before it draws the
        // prompt, so an unanswered query leaves the terminal blank.
        if (!privateMode && mode === 6) {
          term.replies.push(`\x1b[${term.row + 1};${term.col + 1}R`);
        }
        break;
      case "m": break; // colour and attributes are display-only here
      default: break;
    }
  }

  function writeChar(term, character) {
    if (term.pendingWrap) {
      term.pendingWrap = false;
      term.col = 0;
      lineFeed(term);
    }
    const charset = term.useG1 ? term.g1 : term.g0;
    const glyph = charset === "0" && DEC_GRAPHICS[character] ? DEC_GRAPHICS[character] : character;
    const line = lineAt(term, term.row);
    let next;
    if (term.insert) next = line.slice(0, term.col) + glyph + line.slice(term.col, term.cols - 1);
    else next = line.slice(0, term.col) + glyph + line.slice(term.col + 1);
    term.grid[term.row] = next.padEnd(term.cols).slice(0, term.cols);
    if (term.col >= term.cols - 1) {
      term.col = term.cols - 1;
      term.pendingWrap = true;
    } else {
      term.col += 1;
    }
  }

  function writeText(term, text) {
    for (const character of String(text)) {
      switch (character) {
        case "\r": term.col = 0; term.pendingWrap = false; break;
        case "\n": case "\v": case "\f": lineFeed(term); break;
        case "\b":
          term.pendingWrap = false;
          if (term.col > 0) term.col -= 1;
          break;
        case "\t": {
          const stop = Math.min(term.cols - 1, (Math.floor(term.col / 8) + 1) * 8);
          const line = lineAt(term, term.row);
          term.grid[term.row] = (line.slice(0, term.col) + blank(stop - term.col) + line.slice(stop))
            .slice(0, term.cols).padEnd(term.cols);
          term.col = stop;
          break;
        }
        case "\u0007": break;
        case "\u000e": term.useG1 = true; break;
        case "\u000f": term.useG1 = false; break;
        default:
          if (character >= " " && character !== "\x7f") writeChar(term, character);
      }
    }
  }

  function consumeEscape(term, text, start) {
    if (start + 1 >= text.length) return 0;
    const kind = text[start + 1];
    if (kind === "[") {
      let end = start + 2;
      while (end < text.length) {
        const code = text.charCodeAt(end);
        if (code >= 0x40 && code <= 0x7e) break;
        end += 1;
      }
      if (end >= text.length) return 0;
      applyCsi(term, text.slice(start + 2, end), text[end]);
      return end - start + 1;
    }
    if (kind === "]" || kind === "P" || kind === "^" || kind === "_") {
      for (let end = start + 2; end < text.length; end += 1) {
        if (text[end] === "\u0007") return end - start + 1;
        if (text[end] === "\x1b" && text[end + 1] === "\\") return end - start + 2;
      }
      return 0;
    }
    if (kind === "(" || kind === ")" || kind === "*" || kind === "+") {
      if (start + 2 >= text.length) return 0;
      const charset = text[start + 2];
      if (kind === "(") term.g0 = charset;
      else if (kind === ")") term.g1 = charset;
      return 3;
    }
    switch (kind) {
      case "7": saveCursor(term); return 2;
      case "8": restoreCursor(term); return 2;
      case "D": lineFeed(term); return 2;
      case "E": term.col = 0; lineFeed(term); return 2;
      case "M":
        if (term.row === term.scrollTop) scrollDown(term, 1);
        else if (term.row > 0) term.row -= 1;
        return 2;
      case "c": reset(term, term.cols, term.rows); return 2;
      case "H": term.col = 0; term.pendingWrap = false; return 2;
      default: return 2;
    }
  }

  function feed(term, chunk) {
    if (!term) return;
    term.pending += String(chunk == null ? "" : chunk);
    const text = term.pending;
    let index = 0;
    while (index < text.length) {
      const escape = text.indexOf("\x1b", index);
      if (escape < 0) {
        writeText(term, text.slice(index));
        index = text.length;
        break;
      }
      if (escape > index) writeText(term, text.slice(index, escape));
      const consumed = consumeEscape(term, text, escape);
      if (!consumed) {
        index = escape;
        break;
      }
      index = escape + consumed;
    }
    term.pending = text.slice(index);
  }

  function text(term) {
    if (!term) return "";
    const lines = term.grid.map((line) => line.replace(/\s+$/, ""));
    while (lines.length && !lines[lines.length - 1]) lines.pop();
    const rows = term.alt ? lines : [...term.history, ...lines];
    return rows.length ? rows.join("\n") : "";
  }

  function cursor(term) {
    if (!term) return { row: 0, col: 0, visible: false };
    return { row: term.row, col: term.col, visible: term.cursorVisible && !term.alt };
  }

  function drainReplies(term) {
    if (!term || !Array.isArray(term.replies) || !term.replies.length) return [];
    return term.replies.splice(0, term.replies.length);
  }

  return { create, reset, resize, feed, text, cursor, drainReplies };
});