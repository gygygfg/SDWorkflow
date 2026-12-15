#!/usr/bin/env python3
"""SDWorkflow 客户端日志收集服务。

客户端 `sdwd logs upload` / 配置页「上传日志」把 `logs/sdwd.log` 和诊断快照
POST 到这里；只监听 127.0.0.1:8111，由跳板机 nginx 的
`/logs/upload` 反代进来。

存储（本机日志）：
  /srv/sdw-logs/uploads/<UTC>-<host>-<id>.json   每次上传的完整内容
  /srv/sdw-logs/uploads.log                      JSONL 索引（一行一次）

环境变量：
  SDW_LOG_TOKEN_FILE  默认 /etc/sdw-log/token
  SDW_LOG_STORE       默认 /srv/sdw-logs
  SDW_LOG_LISTEN      默认 127.0.0.1:8111
"""

from __future__ import annotations

import glob
import hmac
import json
import os
import re
import secrets
import sys
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

TOKEN_FILE = os.environ.get("SDW_LOG_TOKEN_FILE", "/etc/sdw-log/token")
STORE = os.environ.get("SDW_LOG_STORE", "/srv/sdw-logs")
LISTEN = os.environ.get("SDW_LOG_LISTEN", "127.0.0.1:8111")
MAX_BODY = 8 * 1024 * 1024
MAX_LOG = 4 * 1024 * 1024


def read_token() -> str:
    try:
        with open(TOKEN_FILE, "r", encoding="utf-8") as f:
            return f.read().strip()
    except OSError:
        return ""


def sanitize(value: str, limit: int) -> str:
    value = (value or "").strip()
    value = re.sub(r"[^0-9A-Za-z._-]+", "-", value).strip("-")
    return value[:limit] or "unknown"


class Handler(BaseHTTPRequestHandler):
    server_version = "sdw-log-collector/1"
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt: str, *args) -> None:  # noqa: A003
        sys.stderr.write("[%s] %s\n" % (self.log_date_time_string(), fmt % args))

    def reply(self, status: int, payload: dict) -> None:
        body = json.dumps(payload, ensure_ascii=False).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self) -> None:  # noqa: N802
        if self.path == "/health":
            self.reply(200, {"ok": True})
        else:
            self.reply(404, {"ok": False, "error": "not_found"})

    def do_POST(self) -> None:  # noqa: N802
        if self.path != "/upload":
            self.reply(404, {"ok": False, "error": "not_found"})
            return

        token = read_token()
        if not token:
            self.reply(503, {"ok": False, "error": "collector_not_configured"})
            return
        auth = self.headers.get("Authorization", "")
        if not hmac.compare_digest(auth, f"Bearer {token}"):
            self.reply(401, {"ok": False, "error": "unauthorized"})
            return

        try:
            length = int(self.headers.get("Content-Length", "0"))
        except ValueError:
            length = 0
        if length <= 0 or length > MAX_BODY:
            self.reply(413, {"ok": False, "error": "payload_too_large"})
            return
        raw = self.rfile.read(length)
        if len(raw) != length:
            self.reply(400, {"ok": False, "error": "short_body"})
            return

        try:
            data = json.loads(raw)
        except json.JSONDecodeError:
            self.reply(400, {"ok": False, "error": "invalid_json"})
            return
        if not isinstance(data, dict):
            self.reply(400, {"ok": False, "error": "invalid_json"})
            return
        log = data.get("log")
        if not isinstance(log, str) or not log:
            self.reply(400, {"ok": False, "error": "missing_log"})
            return
        if len(log.encode("utf-8", "replace")) > MAX_LOG:
            self.reply(413, {"ok": False, "error": "log_too_large"})
            return

        host = sanitize(str(data.get("host") or ""), 64)
        version = str(data.get("version") or "")[:120]
        note = str(data.get("note") or "")[:2000]
        platform = sanitize(str(data.get("platform") or ""), 32)
        stamp = time.strftime("%Y%m%dT%H%M%SZ", time.gmtime())
        upload_id = f"{stamp}-{host}-{secrets.token_hex(4)}"
        folder = os.path.join(STORE, "uploads")
        os.makedirs(folder, exist_ok=True)
        path = os.path.join(folder, f"{upload_id}.json")
        record = dict(data)
        record["received_at"] = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
        record["upload_id"] = upload_id
        record["remote_addr"] = self.client_address[0]
        with open(path, "w", encoding="utf-8") as f:
            json.dump(record, f, ensure_ascii=False, indent=2)
            f.write("\n")

        index = {
            "id": upload_id,
            "received_at": record["received_at"],
            "host": host,
            "platform": platform,
            "version": version,
            "note": note,
            "log_bytes": len(log.encode("utf-8", "replace")),
            "file": path,
            "remote_addr": record["remote_addr"],
        }
        with open(os.path.join(STORE, "uploads.log"), "a", encoding="utf-8") as f:
            f.write(json.dumps(index, ensure_ascii=False) + "\n")

        # 只保留最近 500 份，防止公开入口被写爆磁盘。
        try:
            old = sorted(glob.glob(os.path.join(folder, "*.json")))[:-500]
            for path_old in old:
                os.remove(path_old)
        except OSError:
            pass

        self.reply(200, {"ok": True, "id": upload_id, "file": path})


def main() -> int:
    host, _, port = LISTEN.rpartition(":")
    os.makedirs(os.path.join(STORE, "uploads"), exist_ok=True)
    server = ThreadingHTTPServer((host or "127.0.0.1", int(port)), Handler)
    sys.stderr.write(f"sdw-log-collector listening on {LISTEN}, store={STORE}\n")
    server.serve_forever()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
