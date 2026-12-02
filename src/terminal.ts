import * as http from "node:http";
import * as fs from "node:fs";
import * as path from "node:path";
import { spawn } from "node:child_process";
import type { ChildProcessWithoutNullStreams } from "node:child_process";
import { randomUUID } from "node:crypto";

interface TerminalSession {
  id: string;
  cwd: string;
  proc: ChildProcessWithoutNullStreams;
  clients: Set<http.ServerResponse>;
  buffer: string[];
  lineBuffer: string;
  exited: boolean;
}

export class TerminalManager {
  private sessions = new Map<string, TerminalSession>();

  open(cwd: string, shellOverride?: string): { id: string; cwd: string; reused: boolean } {
    const resolved = path.resolve(cwd);
    if (!fs.existsSync(resolved) || !fs.statSync(resolved).isDirectory()) {
      throw new Error("Terminal working folder does not exist.");
    }
    for (const existing of this.sessions.values()) {
      if (existing.cwd === resolved && !existing.exited) {
        return { id: existing.id, cwd: existing.cwd, reused: true };
      }
    }
    const id = randomUUID();
    const shell = shellOverride && fs.existsSync(shellOverride)
      ? shellOverride
      : process.env.SHELL && fs.existsSync(process.env.SHELL)
        ? process.env.SHELL
        : "/bin/sh";

    const proc = spawn(shell, [], {
      cwd: resolved,
      env: { ...process.env, TERM: "dumb" },
    });

    const session: TerminalSession = {
      id,
      cwd: resolved,
      proc,
      clients: new Set(),
      buffer: [`[shell: ${path.basename(shell)} @ ${resolved}]\n$ `],
      lineBuffer: "",
      exited: false,
    };

    const push = (chunk: string) => {
      if (!chunk) return;
      session.buffer.push(chunk);
      if (session.buffer.length > 600) session.buffer = session.buffer.slice(-450);
      const frame = `data: ${JSON.stringify(chunk)}\n\n`;
      for (const client of session.clients) {
        try {
          client.write(frame);
        } catch {
          session.clients.delete(client);
        }
      }
    };

    (session as TerminalSession & { push?: (c: string) => void }).push = push;

    proc.stdout.on("data", (buf) => {
      const text = buf.toString("utf8");
      push(text.endsWith("\n") ? `${text}$ ` : text);
    });
    proc.stderr.on("data", (buf) => push(buf.toString("utf8")));
    proc.on("close", () => {
      session.exited = true;
      push("\n__exit__");
      for (const client of session.clients) {
        try {
          client.write("event: done\ndata: {}\n\n");
          client.end();
        } catch {
          // ignore
        }
      }
      session.clients.clear();
    });

    this.sessions.set(id, session);
    return { id, cwd: resolved, reused: false };
  }

  stream(id: string, req: http.IncomingMessage, res: http.ServerResponse): boolean {
    const session = this.sessions.get(id);
    if (!session) return false;
    res.writeHead(200, {
      "Content-Type": "text/event-stream; charset=utf-8",
      "Cache-Control": "no-store",
      "X-Content-Type-Options": "nosniff",
    });
    for (const chunk of session.buffer) {
      res.write(`data: ${JSON.stringify(chunk)}\n\n`);
    }
    if (session.exited) {
      res.write("event: done\ndata: {}\n\n");
      res.end();
      return true;
    }
    session.clients.add(res);
    req.on("close", () => session.clients.delete(res));
    return true;
  }

  write(id: string, data: string): boolean {
    const session = this.sessions.get(id) as (TerminalSession & { push?: (c: string) => void }) | undefined;
    if (!session || session.exited) return false;
    const push = session.push || (() => undefined);

    if (data === "\x03") {
      session.lineBuffer = "";
      push("^C\n$ ");
      try {
        session.proc.kill("SIGINT");
      } catch {
        // ignore
      }
      return true;
    }
    if (data === "\x04") {
      session.proc.stdin.end();
      return true;
    }
    if (data === "\x15") {
      session.lineBuffer = "";
      push("\n$ ");
      return true;
    }
    for (const ch of data) {
      if (ch === "\x7f" || ch === "\b") {
        if (session.lineBuffer.length > 0) {
          session.lineBuffer = session.lineBuffer.slice(0, -1);
          push("\b");
        }
        continue;
      }
      if (ch === "\r" || ch === "\n") {
        const cmd = session.lineBuffer;
        session.lineBuffer = "";
        push("\n");
        session.proc.stdin.write(`${cmd}\n`);
        if (!cmd.trim()) push("$ ");
        continue;
      }
      if (ch.charCodeAt(0) >= 32) {
        session.lineBuffer += ch;
        push(ch);
      }
    }
    return true;
  }

  close(id: string): boolean {
    const session = this.sessions.get(id);
    if (!session) return false;
    this.sessions.delete(id);
    try {
      session.proc.kill("SIGTERM");
    } catch {
      // ignore
    }
    for (const client of session.clients) {
      try {
        client.end();
      } catch {
        // ignore
      }
    }
    session.clients.clear();
    return true;
  }

  closeAll(): void {
    for (const id of [...this.sessions.keys()]) {
      this.close(id);
    }
  }
}
