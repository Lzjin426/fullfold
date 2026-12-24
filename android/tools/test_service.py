#!/usr/bin/env python3
"""只读本地同步测试服务（Fullfold FFI spike）。

把仓库 `shared-mock/` 里的合成条目按真实 `fullfold-sync/1` 对象格式物化为内存对象存储：
`head.json` → `m/<commit>` → `t/<tree>` → `o/<sha256>`（item.json 与原始媒体）。
只提供 GET/HEAD，任何写入方法一律 405 并记日志；不读写用户图库、不连外网。

路由：
  /sync/<rel>   正常响应
  /slow/<rel>   延迟 --slow-ms（默认 1200ms，用于取消测试）
  /stall/<rel>  延迟 --stall-ms（默认 2500ms，用于超时测试）
"""
from __future__ import annotations

import argparse
import hashlib
import json
import sys
import threading
import time
from datetime import datetime, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlsplit

REPO_ROOT = Path(__file__).resolve().parents[2]
DEVICE = "alice-device"
DEVICE_NAME = "Alice 的 AVD"
COMMIT_TIME_MS = 1_796_000_000_000
HEAD_UPDATED_MS = 1_796_000_000_500


def sha256_hex(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def canonical_json(value) -> bytes:
    # 对齐 Rust serde_json::to_vec：紧凑、UTF-8 原样输出、不加空格。
    return json.dumps(value, ensure_ascii=False, separators=(",", ":")).encode("utf-8")


def build_store(shared_mock: Path) -> tuple[dict[str, bytes], dict]:
    entries: list[dict] = []
    blobs: dict[str, bytes] = {}

    def add_blob(data: bytes) -> dict:
        digest = sha256_hex(data)
        blobs[f"o/{digest}"] = data
        return {"sha": digest, "size": len(data)}

    item_dirs = sorted(
        path.parent
        for path in shared_mock.glob("*/*/cap_*/item.json")
        if (path.parent / "files").is_dir()
    )
    selected = []
    for item_dir in item_dirs:
        item_bytes = (item_dir / "item.json").read_bytes()
        item = json.loads(item_bytes)
        ext = str(item.get("ext") or "").lower()
        original = item_dir / "files" / f"original.{ext}"
        if item.get("kind") != "image" or not original.is_file():
            continue
        media = original.read_bytes()
        if item.get("sha256") != sha256_hex(media) or item.get("bytes") != len(media):
            raise SystemExit(
                f"{item_dir} 的 item.json sha256/bytes 与原始文件不一致，拒绝服务"
            )
        selected.append((item_dir, item_bytes, media, ext))
        if len(selected) == 2:
            break
    if len(selected) != 2:
        raise SystemExit("shared-mock 中找不到 2 个带原始媒体的合成图片条目")

    # 树内附加一份库元数据对象，贴近真实目录结构（客户端目前只校验不解析它）。
    library_bytes = (shared_mock / ".fullfold" / "library.json").read_bytes()
    lib = add_blob(library_bytes)
    entries.append(
        {
            "path": "meta/library.json",
            "sha": lib["sha"],
            "size": lib["size"],
            "chunked": False,
        }
    )

    items = []
    for item_dir, item_bytes, media, ext in selected:
        rel_dir = item_dir.relative_to(shared_mock).as_posix()
        item_obj = add_blob(item_bytes)
        media_obj = add_blob(media)
        entries.append(
            {
                "path": f"{rel_dir}/item.json",
                "sha": item_obj["sha"],
                "size": item_obj["size"],
                "chunked": False,
            }
        )
        entries.append(
            {
                "path": f"{rel_dir}/files/original.{ext}",
                "sha": media_obj["sha"],
                "size": media_obj["size"],
                "chunked": False,
            }
        )
        item = json.loads(item_bytes)
        items.append(
            {
                "id": item["id"],
                "title": item["title"],
                "ext": ext,
                "item_path": f"{rel_dir}/item.json",
                "media_path": f"{rel_dir}/files/original.{ext}",
                "media_sha256": media_obj["sha"],
                "media_bytes": media_obj["size"],
            }
        )

    entries.sort(key=lambda entry: entry["path"].encode("utf-8"))
    tree = {"v": 1, "entries": entries}
    tree_bytes = canonical_json(tree)
    tree_sha = sha256_hex(tree_bytes)
    commit = {
        "v": 1,
        "seq": 1,
        "tree": tree_sha,
        "parents": [],
        "device": DEVICE,
        "device_name": DEVICE_NAME,
        "time_ms": COMMIT_TIME_MS,
        "message": "spike fixture: 合成样本只读链路",
        "enc": "none",
        "app": "fullfold/0.1.10",
        "format": 1,
    }
    commit_bytes = canonical_json(commit)
    commit_sha = sha256_hex(commit_bytes)
    head = {
        "v": 1,
        "seq": 1,
        "commit": commit_sha,
        "head_id": "01hzheadidspike",
        "updated_ms": HEAD_UPDATED_MS,
        "device": DEVICE,
    }
    head_bytes = canonical_json(head)

    store = dict(blobs)
    store["head.json"] = head_bytes
    store[f"m/{commit_sha}"] = commit_bytes
    store[f"t/{tree_sha}"] = tree_bytes
    summary = {
        "head": head,
        "commit": commit,
        "tree": tree,
        "head_json": head_bytes.decode("utf-8"),
        "commit_sha": commit_sha,
        "tree_sha": tree_sha,
        "tree_entries": len(entries),
        "items": items,
        "objects": {
            "head.json": {"sha256": sha256_hex(head_bytes), "bytes": len(head_bytes)},
            f"m/{commit_sha}": {"sha256": sha256_hex(commit_bytes), "bytes": len(commit_bytes)},
            f"t/{tree_sha}": {"sha256": sha256_hex(tree_bytes), "bytes": len(tree_bytes)},
            **{
                key: {"sha256": sha256_hex(data), "bytes": len(data)}
                for key, data in sorted(blobs.items())
            },
        },
    }
    return store, summary


class Stats:
    def __init__(self) -> None:
        self.lock = threading.Lock()
        self.requests = 0
        self.bytes = 0
        self.by_mode: dict[str, int] = {}

    def record(self, mode: str, size: int) -> None:
        with self.lock:
            self.requests += 1
            self.bytes += size
            self.by_mode[mode] = self.by_mode.get(mode, 0) + 1


class ServerState:
    def __init__(self, store: dict[str, bytes], slow_ms: int, stall_ms: int, log_path: Path | None) -> None:
        self.store = store
        self.slow_ms = slow_ms
        self.stall_ms = stall_ms
        self.log_path = log_path
        self.stats = Stats()
        self.log_lock = threading.Lock()


def make_handler(state: ServerState):
    modes = {"sync": 0, "slow": state.slow_ms, "stall": state.stall_ms}

    class Handler(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, *_args) -> None:  # 关闭默认 stderr 访问日志
            pass

        def _write_log(self, line: str) -> None:
            with state.log_lock:
                print(line, flush=True)
                if state.log_path is not None:
                    with state.log_path.open("a", encoding="utf-8") as handle:
                        handle.write(line + "\n")

        def _deny(self, method: str) -> None:
            stamp = datetime.now(timezone.utc).isoformat(timespec="milliseconds")
            self._write_log(f"{stamp} {method} {self.path} -> 405 read-only")
            body = b"read-only test service\n"
            self.send_response(405)
            self.send_header("Allow", "GET, HEAD")
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Connection", "close")
            self.end_headers()
            if method != "HEAD":
                self.wfile.write(body)

        def do_POST(self) -> None:  # noqa: N802
            self._deny("POST")

        def do_PUT(self) -> None:  # noqa: N802
            self._deny("PUT")

        def do_DELETE(self) -> None:  # noqa: N802
            self._deny("DELETE")

        def do_PATCH(self) -> None:  # noqa: N802
            self._deny("PATCH")

        def do_HEAD(self) -> None:  # noqa: N802
            self._handle("HEAD")

        def do_GET(self) -> None:  # noqa: N802
            self._handle("GET")

        def _handle(self, method: str) -> None:
            started = time.monotonic()
            path = urlsplit(self.path).path.lstrip("/")
            parts = path.split("/", 1)
            mode = parts[0] if parts else ""
            rel = parts[1] if len(parts) > 1 else ""
            delay_ms = modes.get(mode)
            if delay_ms is None or not rel or ".." in rel:
                self._respond(method, 404, b"", mode, rel, started)
                return
            body = state.store.get(rel)
            if body is None:
                self._respond(method, 404, b"", mode, rel, started)
                return
            if delay_ms > 0:
                time.sleep(delay_ms / 1000.0)
            self._respond(method, 200, body, mode, rel, started)

        def _respond(self, method: str, status: int, body: bytes, mode: str, rel: str, started: float) -> None:
            elapsed_ms = (time.monotonic() - started) * 1000.0
            try:
                self.send_response(status)
                self.send_header("Content-Type", "application/octet-stream")
                self.send_header("Content-Length", str(len(body)))
                self.send_header("Cache-Control", "no-store")
                self.send_header("Connection", "close")
                self.end_headers()
                if method != "HEAD" and body:
                    self.wfile.write(body)
                    self.wfile.flush()
            except (BrokenPipeError, ConnectionResetError):
                # 客户端超时/取消后先断开连接，属于预期路径。
                elapsed_ms = (time.monotonic() - started) * 1000.0
                stamp = datetime.now(timezone.utc).isoformat(timespec="milliseconds")
                self._write_log(
                    f"{stamp} {method} /{mode}/{rel} -> {status} bytes={len(body)} "
                    f"duration_ms={elapsed_ms:.0f} client_aborted=true"
                )
                return
            state.stats.record(mode, len(body) if status == 200 else 0)
            stamp = datetime.now(timezone.utc).isoformat(timespec="milliseconds")
            self._write_log(
                f"{stamp} {method} /{mode}/{rel} -> {status} bytes={len(body)} "
                f"duration_ms={elapsed_ms:.0f} remote={self.client_address[0]}"
            )

    return Handler


def main() -> int:
    parser = argparse.ArgumentParser(description="Fullfold FFI spike 只读本地同步测试服务")
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=8787)
    parser.add_argument("--root", default=str(REPO_ROOT / "shared-mock"), help="合成图库根目录")
    parser.add_argument("--slow-ms", type=int, default=1200)
    parser.add_argument("--stall-ms", type=int, default=2500)
    parser.add_argument("--log", default=None, help="请求日志文件（每行一条）")
    parser.add_argument("--summary", default=None, help="写出对象清单/哈希 JSON")
    parser.add_argument("--dump-dir", default=None, help="把服务对象落盘到目录供核对")
    args = parser.parse_args()

    store, summary = build_store(Path(args.root))
    if args.summary:
        Path(args.summary).write_text(json.dumps(summary, ensure_ascii=False, indent=2), encoding="utf-8")
    if args.dump_dir:
        dump = Path(args.dump_dir)
        dump.mkdir(parents=True, exist_ok=True)
        (dump / "head.json").write_bytes(store["head.json"])
        for key, data in store.items():
            if key == "head.json":
                continue
            target = dump / key
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(data)
    log_path = Path(args.log) if args.log else None
    if log_path is not None:
        log_path.parent.mkdir(parents=True, exist_ok=True)
    state = ServerState(store, args.slow_ms, args.stall_ms, log_path)
    server = ThreadingHTTPServer((args.host, args.port), make_handler(state))
    server.daemon_threads = True
    print(
        f"serving {len(store)} objects from {args.root} on http://{args.host}:{args.port} "
        f"(modes: sync / slow={args.slow_ms}ms / stall={args.stall_ms}ms; read-only GET/HEAD)",
        flush=True,
    )
    print(f"head={summary['head_json']}", flush=True)
    print(f"commit={summary['commit_sha']} tree={summary['tree_sha']}", flush=True)
    for item in summary["items"]:
        print(
            f"item {item['id']}: {item['title']} | {item['media_path']} "
            f"sha={item['media_sha256'][:16]}… bytes={item['media_bytes']}",
            flush=True,
        )
    try:
        server.serve_forever(poll_interval=0.2)
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()
        print(
            f"stopped: requests={state.stats.requests} bytes={state.stats.bytes} by_mode={state.stats.by_mode}",
            flush=True,
        )
    return 0


if __name__ == "__main__":
    sys.exit(main())
