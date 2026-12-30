#!/usr/bin/env python3
import hashlib
import json
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parent
TOKEN_FILE = ROOT / "token"
HELPER = ROOT / "Helper.exe"
DAEMON = ROOT / "Daemon.exe"
HOST = "0.0.0.0"
PORT = 17892
HEADER = "X-Token"


def read_token():
    return TOKEN_FILE.read_text(encoding="utf-8").strip()


def file_sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        while True:
            chunk = handle.read(1024 * 1024)
            if not chunk:
                break
            digest.update(chunk)
    return digest.hexdigest()


class Handler(BaseHTTPRequestHandler):
    def log_message(self, format, *args):
        return

    def authorized(self) -> bool:
        try:
            expect = read_token()
        except OSError:
            return False
        got = self.headers.get(HEADER, "")
        return bool(expect) and got == expect

    def send_json(self, code: int, payload: dict):
        body = json.dumps(payload, ensure_ascii=False).encode("utf-8")
        self.send_response(code)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def send_file(self, path: Path):
        data = path.read_bytes()
        self.send_response(200)
        self.send_header("Content-Type", "application/octet-stream")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        if not self.authorized():
            self.send_json(401, {"ok": False, "error": "unauthorized"})
            return
        if self.path == "/ping":
            self.send_json(200, {"ok": True})
            return
        if self.path == "/hashes":
            if not HELPER.is_file() or not DAEMON.is_file():
                self.send_json(503, {"ok": False, "error": "files missing"})
                return
            self.send_json(
                200,
                {
                    "ok": True,
                    "helper": file_sha256(HELPER),
                    "daemon": file_sha256(DAEMON),
                },
            )
            return
        if self.path == "/Helper.exe":
            if not HELPER.is_file():
                self.send_json(404, {"ok": False, "error": "Helper.exe missing"})
                return
            self.send_file(HELPER)
            return
        if self.path == "/Daemon.exe":
            if not DAEMON.is_file():
                self.send_json(404, {"ok": False, "error": "Daemon.exe missing"})
                return
            self.send_file(DAEMON)
            return
        self.send_json(404, {"ok": False, "error": "not found"})


def main():
    server = ThreadingHTTPServer((HOST, PORT), Handler)
    server.serve_forever()


if __name__ == "__main__":
    main()
