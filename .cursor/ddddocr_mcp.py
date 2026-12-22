#!/usr/bin/env python3
"""stdio MCP adapter for 86maid/ddddocr.

Cursor talks newline-delimited JSON-RPC on stdio. ddddocr only exposes
POST /mcp, so this process starts the local server when needed and
forwards tool calls. Image arguments may be base64 or a local file path.
"""

from __future__ import annotations

import base64
import json
import platform
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
import zipfile
from pathlib import Path
from typing import Any

HOST = "127.0.0.1"
PORT = 8000
BASE = f"http://{HOST}:{PORT}"
MCP_URL = f"{BASE}/mcp"
STATUS_URL = f"{BASE}/status"
PROTOCOL_FALLBACK = "2024-11-05"
RELEASE_API = "https://api.github.com/repos/86maid/ddddocr/releases/latest"
USER_AGENT = "nnuLessonHelper-ddddocr-mcp"

ROOT = Path(__file__).resolve().parent.parent
CACHE_DIR = ROOT / "Res" / "ddddocr"
EXE_NAME = "ddddocr.exe" if platform.system().lower() == "windows" else "ddddocr"

IMAGE_KEYS = ("image", "target_image", "background_image")
PATH_KEYS = {
    "image": "image_path",
    "target_image": "target_image_path",
    "background_image": "background_image_path",
}

TOOLS: list[dict[str, Any]] = [
    {
        "name": "ocr",
        "description": (
            "Recognize captcha or single-line text. Pass image as base64, "
            "or image_path as a local file path."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "image": {
                    "type": "string",
                    "description": "Base64 image, data URL, or local file path.",
                },
                "image_path": {
                    "type": "string",
                    "description": "Local image file path.",
                },
                "png_fix": {
                    "type": "boolean",
                    "description": "Fix transparent black PNG images.",
                },
                "probability": {
                    "type": "boolean",
                    "description": "Return per-character probabilities.",
                },
                "charset_range": {
                    "type": "string",
                    "description": (
                        "Charset limit. 0-7 selects a built-in set; otherwise "
                        "a custom set such as 0123456789+-x/=."
                    ),
                },
                "color_filter": {
                    "description": (
                        "Color filter, e.g. 'green', ['red','blue'], or HSV ranges."
                    ),
                },
            },
        },
    },
    {
        "name": "det",
        "description": (
            "Detect text or object boxes for click captchas. Pass image as "
            "base64, or image_path as a local file path."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "image": {
                    "type": "string",
                    "description": "Base64 image, data URL, or local file path.",
                },
                "image_path": {
                    "type": "string",
                    "description": "Local image file path.",
                },
            },
        },
    },
    {
        "name": "slide_match",
        "description": (
            "Match a slider piece against a background with a slot. Use "
            "target_image / background_image as base64, or the *_path fields."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "target_image": {
                    "type": "string",
                    "description": "Slider image as base64, data URL, or path.",
                },
                "target_image_path": {
                    "type": "string",
                    "description": "Local slider image path.",
                },
                "background_image": {
                    "type": "string",
                    "description": "Background image as base64, data URL, or path.",
                },
                "background_image_path": {
                    "type": "string",
                    "description": "Local background image path.",
                },
                "simple_target": {
                    "type": "boolean",
                    "description": "True when the slider image has little extra background.",
                },
            },
        },
    },
    {
        "name": "slide_comparison",
        "description": (
            "Find the slider gap by comparing a slotted image with the full "
            "image. Use target_image / background_image as base64, or *_path."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "target_image": {
                    "type": "string",
                    "description": "First image as base64, data URL, or path.",
                },
                "target_image_path": {
                    "type": "string",
                    "description": "Local path of the first image.",
                },
                "background_image": {
                    "type": "string",
                    "description": "Second image as base64, data URL, or path.",
                },
                "background_image_path": {
                    "type": "string",
                    "description": "Local path of the second image.",
                },
            },
        },
    },
    {
        "name": "status",
        "description": "Check whether the local ddddocr service is running.",
        "inputSchema": {"type": "object", "properties": {}},
    },
]


def log(message: str) -> None:
    print(message, file=sys.stderr, flush=True)


def http_json(url: str, payload: dict[str, Any] | None = None, timeout: float = 30) -> Any:
    data = None if payload is None else json.dumps(payload).encode("utf-8")
    headers = {"User-Agent": USER_AGENT, "Accept": "application/json"}
    if data is not None:
        headers["Content-Type"] = "application/json"
    req = urllib.request.Request(url, data=data, headers=headers, method="GET" if data is None else "POST")
    with urllib.request.urlopen(req, timeout=timeout) as resp:
        raw = resp.read()
    if not raw:
        return None
    return json.loads(raw.decode("utf-8"))


def service_ready() -> bool:
    try:
        body = http_json(STATUS_URL, timeout=1.5)
    except (urllib.error.URLError, TimeoutError, json.JSONDecodeError, OSError):
        return False
    return isinstance(body, dict) and body.get("code") == 200


def find_exe() -> Path | None:
    direct = CACHE_DIR / EXE_NAME
    if direct.is_file():
        return direct
    if CACHE_DIR.is_dir():
        for path in CACHE_DIR.rglob(EXE_NAME):
            if path.is_file():
                return path
    return None


def asset_name() -> str:
    system = platform.system().lower()
    machine = platform.machine().lower()
    if system == "windows":
        if machine in ("amd64", "x86_64"):
            return "x86_64-pc-windows-msvc-inline.zip"
        if machine in ("x86", "i386"):
            return "i686-pc-windows-msvc-inline.zip"
    if system == "linux":
        if machine in ("aarch64", "arm64"):
            return "aarch64-unknown-linux-gnu-inline.zip"
        if machine in ("amd64", "x86_64"):
            return "x86_64-unknown-linux-musl-inline.zip"
    if system == "darwin":
        if machine in ("aarch64", "arm64"):
            return "aarch64-apple-darwin-inline.zip"
        if machine in ("amd64", "x86_64"):
            return "macos-x86_64-inline.zip"
    raise RuntimeError(f"unsupported platform: {system} {machine}")


def download_exe() -> Path:
    CACHE_DIR.mkdir(parents=True, exist_ok=True)
    req = urllib.request.Request(RELEASE_API, headers={"User-Agent": USER_AGENT, "Accept": "application/json"})
    with urllib.request.urlopen(req, timeout=60) as resp:
        release = json.loads(resp.read().decode("utf-8"))
    wanted = asset_name()
    url = None
    version = release.get("tag_name", "")
    for asset in release.get("assets", []):
        if asset.get("name") == wanted:
            url = asset.get("browser_download_url")
            break
    if not url:
        raise RuntimeError(f"release asset not found: {wanted}")
    log(f"downloading ddddocr {version} {wanted}")
    zip_path = CACHE_DIR / wanted
    urllib.request.urlretrieve(url, zip_path)
    extract_dir = Path(tempfile.mkdtemp(prefix="ddddocr-", dir=CACHE_DIR))
    try:
        with zipfile.ZipFile(zip_path, "r") as zf:
            zf.extractall(extract_dir)
        found = None
        for path in extract_dir.rglob(EXE_NAME):
            found = path
            break
        if found is None:
            raise RuntimeError("ddddocr executable missing from archive")
        dest = CACHE_DIR / EXE_NAME
        shutil.copy2(found, dest)
        if platform.system().lower() != "windows":
            dest.chmod(dest.stat().st_mode | 0o111)
        (CACHE_DIR / ".version").write_text(version, encoding="utf-8")
        return dest
    finally:
        shutil.rmtree(extract_dir, ignore_errors=True)
        zip_path.unlink(missing_ok=True)


def start_service(exe: Path) -> None:
    args = [
        str(exe),
        "--address",
        f"{HOST}:{PORT}",
        "--ocr",
        "--det",
        "--slide",
        "--mcp",
    ]
    kwargs: dict[str, Any] = {
        "cwd": str(exe.parent),
        "stdout": subprocess.DEVNULL,
        "stderr": subprocess.DEVNULL,
        "stdin": subprocess.DEVNULL,
    }
    if platform.system().lower() == "windows":
        kwargs["creationflags"] = (
            subprocess.CREATE_NEW_PROCESS_GROUP
            | subprocess.DETACHED_PROCESS
            | subprocess.CREATE_NO_WINDOW
        )
    else:
        kwargs["start_new_session"] = True
    subprocess.Popen(args, **kwargs)


def ensure_service() -> None:
    if service_ready():
        return
    exe = find_exe()
    if exe is None:
        exe = download_exe()
    log(f"starting ddddocr: {exe}")
    start_service(exe)
    deadline = time.time() + 40
    while time.time() < deadline:
        if service_ready():
            return
        time.sleep(0.4)
    raise RuntimeError("ddddocr service did not start on 127.0.0.1:8000")


def encode_image(value: str) -> str:
    text = value.strip()
    if text.startswith("data:") and "," in text:
        return text.split(",", 1)[1]
    path = Path(text)
    if not path.is_file():
        rooted = ROOT / text
        if rooted.is_file():
            path = rooted
    if path.is_file():
        return base64.b64encode(path.read_bytes()).decode("ascii")
    return text


def normalize_arguments(arguments: dict[str, Any] | None) -> dict[str, Any]:
    args = dict(arguments or {})
    for image_key, path_key in PATH_KEYS.items():
        path_value = args.pop(path_key, None)
        current = args.get(image_key)
        if (not current) and path_value:
            current = path_value
        if isinstance(current, str) and current:
            args[image_key] = encode_image(current)
    return args


def tool_result_text(payload: Any) -> dict[str, Any]:
    return {
        "content": [{"type": "text", "text": json.dumps(payload, ensure_ascii=False)}],
        "isError": False,
    }


def tool_error(message: str) -> dict[str, Any]:
    return {
        "content": [{"type": "text", "text": message}],
        "isError": True,
    }


def call_ddddocr(name: str, arguments: dict[str, Any]) -> dict[str, Any]:
    ensure_service()
    if name == "status":
        return tool_result_text(http_json(STATUS_URL, timeout=5))
    body = {
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {"name": name, "arguments": arguments},
    }
    reply = http_json(MCP_URL, body, timeout=60)
    if not isinstance(reply, dict):
        return tool_error("empty ddddocr MCP response")
    if "error" in reply:
        err = reply["error"]
        message = err.get("message", str(err)) if isinstance(err, dict) else str(err)
        return tool_error(message)
    result = reply.get("result")
    if isinstance(result, dict) and "content" in result:
        return result
    return tool_result_text(result)


def rpc_result(req_id: Any, result: Any) -> dict[str, Any]:
    return {"jsonrpc": "2.0", "id": req_id, "result": result}


def rpc_error(req_id: Any, code: int, message: str) -> dict[str, Any]:
    return {"jsonrpc": "2.0", "id": req_id, "error": {"code": code, "message": message}}


def handle(message: dict[str, Any]) -> dict[str, Any] | None:
    method = message.get("method")
    req_id = message.get("id")
    is_notification = "id" not in message
    params = message.get("params") or {}

    if method == "initialize":
        version = PROTOCOL_FALLBACK
        if isinstance(params, dict) and params.get("protocolVersion"):
            version = str(params["protocolVersion"])
        try:
            ensure_service()
        except Exception as exc:  # noqa: BLE001
            log(f"ddddocr start failed: {exc}")
        return rpc_result(
            req_id,
            {
                "protocolVersion": version,
                "capabilities": {"tools": {"listChanged": False}},
                "serverInfo": {"name": "ddddocr", "version": "1.0.0"},
            },
        )

    if method in ("notifications/initialized", "notifications/cancelled"):
        return None

    if method == "ping":
        return None if is_notification else rpc_result(req_id, {})

    if method == "tools/list":
        return rpc_result(req_id, {"tools": TOOLS})

    if method == "tools/call":
        name = params.get("name") if isinstance(params, dict) else None
        arguments = params.get("arguments") if isinstance(params, dict) else {}
        if name not in {tool["name"] for tool in TOOLS}:
            return rpc_result(req_id, tool_error(f"unknown tool: {name}"))
        try:
            normalized = {} if name == "status" else normalize_arguments(arguments if isinstance(arguments, dict) else {})
            return rpc_result(req_id, call_ddddocr(str(name), normalized))
        except Exception as exc:  # noqa: BLE001
            return rpc_result(req_id, tool_error(str(exc)))

    if is_notification:
        return None
    return rpc_error(req_id, -32601, f"method not found: {method}")


def read_message(stdin) -> dict[str, Any] | None:
    while True:
        line = stdin.readline()
        if line == "":
            return None
        text = line.strip()
        if not text:
            continue
        if text.lower().startswith("content-length:"):
            length = int(text.split(":", 1)[1].strip())
            while True:
                header = stdin.readline()
                if header in ("", "\n", "\r\n"):
                    break
            body = stdin.read(length)
            return json.loads(body)
        return json.loads(text)


def write_message(message: dict[str, Any]) -> None:
    sys.stdout.write(json.dumps(message, ensure_ascii=False) + "\n")
    sys.stdout.flush()


def main() -> int:
    if hasattr(sys.stdin, "reconfigure"):
        sys.stdin.reconfigure(encoding="utf-8")
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8", newline="\n")
    if hasattr(sys.stderr, "reconfigure"):
        sys.stderr.reconfigure(encoding="utf-8")
    while True:
        try:
            message = read_message(sys.stdin)
        except json.JSONDecodeError as exc:
            write_message(rpc_error(None, -32700, f"parse error: {exc}"))
            continue
        if message is None:
            return 0
        if not isinstance(message, dict):
            write_message(rpc_error(None, -32600, "invalid request"))
            continue
        reply = handle(message)
        if reply is not None:
            write_message(reply)


if __name__ == "__main__":
    raise SystemExit(main())
