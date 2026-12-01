#!/usr/bin/env python3
"""Loopback receiver for the integration end-to-end checks.

The Studio sends a signed webhook here. The test then reads the recorded request
back from `/last` and verifies the HMAC itself, so the endpoint never has to be
trusted as an oracle. It is a fixture, not a production webhook service.
"""

import argparse
import json
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

LOCK = threading.Lock()
LAST = {}


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):
        print(f"[mock-integration] {self.command} {self.path}")

    def send_json(self, payload, status=200):
        body = json.dumps(payload).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def read_body(self):
        length = int(self.headers.get("Content-Length") or 0)
        return self.rfile.read(length) if length else b""

    def do_GET(self):
        if self.path == "/health":
            return self.send_json({"ok": True})
        if self.path == "/last":
            with LOCK:
                return self.send_json(LAST or {"received": False})
        return self.send_json({"error": "not found"}, 404)

    def do_POST(self):
        body = self.read_body()
        if self.path != "/hook":
            return self.send_json({"error": "not found"}, 404)
        try:
            data = json.loads(body)
        except json.JSONDecodeError:
            return self.send_json({"error": "invalid json"}, 400)
        with LOCK:
            LAST.clear()
            LAST.update(
                {
                    "received": True,
                    "headers": {
                        "x-sarthi-event": self.headers.get("x-sarthi-event", ""),
                        "x-sarthi-delivery": self.headers.get("x-sarthi-delivery", ""),
                        "x-sarthi-timestamp": self.headers.get("x-sarthi-timestamp", ""),
                        "x-sarthi-signature": self.headers.get("x-sarthi-signature", ""),
                    },
                    "body": data,
                    "raw": body.decode("utf-8"),
                }
            )
        return self.send_json({"ok": True, "accepted": True})


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--port", type=int, required=True)
    args = parser.parse_args()
    server = ThreadingHTTPServer(("127.0.0.1", args.port), Handler)
    print(f"mock integration endpoint on http://127.0.0.1:{args.port}")
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()


if __name__ == "__main__":
    main()
