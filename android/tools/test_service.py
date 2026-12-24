#!/usr/bin/env python3
"""只读本地同步测试服务（Fullfold FFI spike）。

把仓库 `shared-mock/` 里的合成条目按真实 `fullfold-sync/1` 对象格式物化为内存对象存储：
`head.json` → `m/<commit>` → `t/<tree>` → `o/<sha256>`（item.json 与原始媒体）。
只提供 GET/HEAD，任何写入方法一律 405 并记日志；不读写用户图库、不连外网。

`--catalog-size N`（默认 2）：
  - N=2 保持既有 shared-mock 双条目样本行为不变；
  - N≠2 时生成确定性的合成大库（每条目 1 个 item.json + 1 个 128×128 小 PNG 缩略图，
    对象按协议置于 `<条目目录>/files/original.png`），用于 M2 万级库基线测量。
    缩略图为 1.8–3.5 KB 的确定性 PNG，由 256 张固定图池按条目序号轮换（内容寻址去重）。

路由：
  /sync/<rel>   正常响应
  /slow/<rel>   延迟 --slow-ms（默认 1200ms，用于取消测试）
  /stall/<rel>  延迟 --stall-ms（默认 2500ms，用于超时测试）
"""
from __future__ import annotations

import argparse
import hashlib
import json
import random
import struct
import sys
import threading
import time
import zlib
from datetime import datetime, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlsplit

REPO_ROOT = Path(__file__).resolve().parents[2]
DEVICE = "alice-device"
DEVICE_NAME = "Alice 的 AVD"
COMMIT_TIME_MS = 1_796_000_000_000
HEAD_UPDATED_MS = 1_796_000_000_500
PNG_POOL_SIZE = 256
SYNTHETIC_PREFIX = "cap_m2syn_"


def sha256_hex(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def canonical_json(value) -> bytes:
    # 对齐 Rust serde_json::to_vec：紧凑、UTF-8 原样输出、不加空格。
    return json.dumps(value, ensure_ascii=False, separators=(",", ":")).encode("utf-8")


def _png_chunk(tag: bytes, data: bytes) -> bytes:
    return (
        struct.pack(">I", len(data))
        + tag
        + data
        + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)
    )


def synthetic_thumb_png(seed: int) -> bytes:
    """确定性的 128×128 RGB PNG（渐变 + 少量随机噪点，约 1.8–3.5 KB）。"""
    width = height = 128
    rng = random.Random(seed)
    base = [rng.randrange(256) for _ in range(3)]
    delta = [rng.randrange(-12, 13) for _ in range(3)]
    specks = 150 + (seed * 37) % 301
    pixels = bytearray(width * height * 3)
    index = 0
    for y in range(height):
        for x in range(width):
            for channel in range(3):
                value = base[channel] + (x + y) * delta[channel] // 96
                pixels[index] = max(0, min(255, value))
                index += 1
    for _ in range(specks):
        px = rng.randrange(width)
        py = rng.randrange(height)
        offset = (py * width + px) * 3
        pixels[offset] = rng.randrange(256)
        pixels[offset + 1] = rng.randrange(256)
        pixels[offset + 2] = rng.randrange(256)
    raw = bytearray()
    stride = width * 3
    for y in range(height):
        raw.append(0)  # filter type 0 (None)
        raw.extend(pixels[y * stride : (y + 1) * stride])
    header = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    return (
        b"\x89PNG\r\n\x1a\n"
        + _png_chunk(b"IHDR", header)
        + _png_chunk(b"IDAT", zlib.compress(bytes(raw), 6))
        + _png_chunk(b"IEND", b"")
    )


def synthesize_item(index: int, media_sha: str, media_bytes: int) -> dict:
    """第 index（1 起）条合成条目的 item.json（紧凑 JSON 约 500–900 B）。"""
    item_id = f"{SYNTHETIC_PREFIX}{index:06d}"
    day = 1 + index % 28
    hour = index % 24
    minute = index % 60
    title_zh = f"合成样本 #{index:05d} · 晨雾渐变"
    title_en = f"Synthetic Sample #{index:05d} · Forest Dusk"
    tags_pool = ["示例", "渐变", "合成", "catalog", "m2", "thumb", "sample"]
    tags = [tags_pool[index % len(tags_pool)], tags_pool[(index * 3 + 1) % len(tags_pool)]]
    if index % 3 == 0:
        tags.append(tags_pool[(index * 5 + 2) % len(tags_pool)])
    return {
        "schema_version": 1,
        "id": item_id,
        "title": title_zh if index % 2 else title_en,
        "tags": tags,
        "folders": [f"fld_m2syn_{index % 16:02d}"],
        "favorite": index % 7 == 0,
        "kind": "image",
        "status": "filed" if index % 4 else "inbox",
        "added_at": f"2026-12-{day:02d}T{hour:02d}:{minute:02d}:00.000Z",
        "original_filename": f"sample-{index:06d}.png",
        "ext": "png",
        "bytes": media_bytes,
        "width": 128,
        "height": 128,
        "sha256": media_sha,
        "source_url": f"https://example.com/mock/catalog/{index}",
        "rating": index % 6,
        "note": f"合成目录样本 #{index}（M2 大库基线，非真实数据）",
        "excerpt": (
            "M2 合成目录基线条目，用于测量首屏与全库读取成本。" * (1 + (index // 2) % 3)
            if index % 2 == 0
            else None
        ),
    }


def build_store(shared_mock: Path, catalog_size: int = 2) -> tuple[dict[str, bytes], dict, bool, dict[str, str]]:
    entries: list[dict] = []
    blobs: dict[str, bytes] = {}
    roles: dict[str, str] = {}
    synthetic = catalog_size != 2

    def add_blob(data: bytes, role: str | None = None) -> dict:
        digest = sha256_hex(data)
        key = f"o/{digest}"
        blobs[key] = data
        if role is not None and key not in roles:
            roles[key] = role
        return {"sha": digest, "size": len(data)}

    items: list[dict] = []
    item_sizes: list[int] = []
    thumb_sizes: list[int] = []
    pool_sizes: list[int] = []

    if not synthetic:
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
    else:
        # 确定性合成大库：先建缩略图池（内容寻址去重），再逐条目生成 item.json。
        pool_count = min(catalog_size, PNG_POOL_SIZE)
        pool = [synthetic_thumb_png(seed) for seed in range(pool_count)]
        pool_sizes = [len(png) for png in pool]
        for png in pool:
            add_blob(png, "thumb")

    # 树内附加一份库元数据对象，贴近真实目录结构（客户端目前只校验不解析它）。
    library_bytes = (shared_mock / ".fullfold" / "library.json").read_bytes()
    lib = add_blob(library_bytes, "library")
    entries.append(
        {
            "path": "meta/library.json",
            "sha": lib["sha"],
            "size": lib["size"],
            "chunked": False,
        }
    )

    if not synthetic:
        for item_dir, item_bytes, media, ext in selected:
            rel_dir = item_dir.relative_to(shared_mock).as_posix()
            item_obj = add_blob(item_bytes, "item")
            media_obj = add_blob(media, "media")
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
    else:
        for index in range(1, catalog_size + 1):
            item_id = f"{SYNTHETIC_PREFIX}{index:06d}"
            rel_dir = f"2026/2026-12/{item_id}"
            png = pool[(index - 1) % len(pool)]
            png_sha = sha256_hex(png)
            item_bytes = canonical_json(synthesize_item(index, png_sha, len(png)))
            item_obj = add_blob(item_bytes, "item")
            item_sizes.append(len(item_bytes))
            thumb_sizes.append(len(png))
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
                    "path": f"{rel_dir}/files/original.png",
                    "sha": png_sha,
                    "size": len(png),
                    "chunked": False,
                }
            )
            if index <= 8:
                item = json.loads(item_bytes)
                items.append(
                    {
                        "id": item["id"],
                        "title": item["title"],
                        "ext": "png",
                        "item_path": f"{rel_dir}/item.json",
                        "media_path": f"{rel_dir}/files/original.png",
                        "media_sha256": png_sha,
                        "media_bytes": len(png),
                    }
                )

    entries.sort(key=lambda entry: entry["path"].encode("utf-8"))
    tree = {"v": 1, "entries": entries} if not synthetic else {"v": 1, "entries": entries}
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
        "message": "spike fixture: 合成样本只读链路"
        if not synthetic
        else f"m2 fixture: 合成大库 {catalog_size} 条只读样本",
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

    def stats_block(sizes: list[int], object_count: int, object_bytes: int) -> dict:
        block = {"objects": object_count, "bytes": object_bytes}
        if sizes:
            block.update(
                {
                    "min_bytes": min(sizes),
                    "max_bytes": max(sizes),
                    "avg_bytes": round(sum(sizes) / len(sizes), 1),
                }
            )
        return block

    object_stats = {
        "head": {"objects": 1, "bytes": len(head_bytes)},
        "commit": {"objects": 1, "bytes": len(commit_bytes)},
        "tree": {"objects": 1, "bytes": len(tree_bytes)},
    }
    if not synthetic:
        media_bytes_all = [entry["size"] for entry in entries if "/files/original." in entry["path"]]
        item_bytes_all = [entry["size"] for entry in entries if entry["path"].endswith("/item.json")]
        object_stats["item"] = stats_block(
            item_bytes_all,
            len(item_bytes_all),
            sum(item_bytes_all),
        )
        object_stats["media"] = stats_block(
            media_bytes_all,
            len(media_bytes_all),
            sum(media_bytes_all),
        )
    else:
        thumb_entries = [entry["size"] for entry in entries if entry["path"].endswith("/files/original.png")]
        object_stats["item"] = stats_block(item_sizes, len(item_sizes), sum(item_sizes))
        object_stats["thumb"] = {
            **stats_block(thumb_entries, len(pool), sum(pool_sizes)),
            "unique_blobs": len(pool),
            "tree_entries": len(thumb_entries),
            "unique_min_bytes": min(pool_sizes),
            "unique_max_bytes": max(pool_sizes),
            "unique_avg_bytes": round(sum(pool_sizes) / len(pool_sizes), 1),
        }
    object_stats["library"] = {"objects": 1, "bytes": len(library_bytes)}
    object_stats["total_objects"] = len(store)
    object_stats["total_bytes"] = sum(len(data) for data in store.values())

    recorded_objects = {
        "head.json": {"sha256": sha256_hex(head_bytes), "bytes": len(head_bytes)},
        f"m/{commit_sha}": {"sha256": sha256_hex(commit_bytes), "bytes": len(commit_bytes)},
        f"t/{tree_sha}": {"sha256": sha256_hex(tree_bytes), "bytes": len(tree_bytes)},
    }
    if not synthetic or len(blobs) <= 64:
        blob_items = sorted(blobs.items())
    else:
        # 大库只保留前 2 个 item.json 与 2 个缩略图对象作样本，完整统计见 object_stats。
        blob_items = []
        for suffix in ("/item.json", "/files/original.png"):
            picked = 0
            for entry in entries:
                if entry["path"].endswith(suffix) and f"o/{entry['sha']}" not in recorded_objects:
                    key = f"o/{entry['sha']}"
                    blob_items.append((key, blobs[key]))
                    picked += 1
                    if picked == 2:
                        break
    for key, data in blob_items:
        recorded_objects[key] = {"sha256": sha256_hex(data), "bytes": len(data)}

    summary = {
        "head": head,
        "commit": commit,
        "tree": tree if len(entries) <= 32 else {"v": tree["v"], "entries_count": len(entries)},
        "head_json": head_bytes.decode("utf-8"),
        "commit_sha": commit_sha,
        "tree_sha": tree_sha,
        "tree_entries": len(entries),
        "tree_bytes": len(tree_bytes),
        "catalog_size": catalog_size,
        "synthetic": synthetic,
        "items": items,
        "items_count": catalog_size if synthetic else len(items),
        "object_stats": object_stats,
        "objects": recorded_objects,
    }
    if synthetic:
        summary["png_pool_size"] = len(pool)
    roles["head.json"] = "head"
    roles[f"m/{commit_sha}"] = "commit"
    roles[f"t/{tree_sha}"] = "tree"
    return store, summary, synthetic, roles


def categorize(rel: str, roles: dict[str, str]) -> str:
    if rel == "head.json":
        return "head"
    if rel.startswith("m/"):
        return "commit"
    if rel.startswith("t/"):
        return "tree"
    if rel.endswith("/item.json"):
        return "item"
    if "/thumb" in rel or rel.endswith("thumb.png"):
        return "thumb"
    return roles.get(rel, "other")


class Stats:
    def __init__(self) -> None:
        self.lock = threading.Lock()
        self.requests = 0
        self.bytes = 0
        self.connections = 0
        self.by_mode: dict[str, int] = {}
        self.by_category: dict[str, dict[str, int]] = {}

    def record_connection(self) -> None:
        with self.lock:
            self.connections += 1

    def record(self, mode: str, category: str, size: int) -> None:
        with self.lock:
            self.requests += 1
            self.bytes += size
            self.by_mode[mode] = self.by_mode.get(mode, 0) + 1
            slot = self.by_category.setdefault(category, {"requests": 0, "bytes": 0})
            slot["requests"] += 1
            slot["bytes"] += size


class ServerState:
    def __init__(
        self,
        store: dict[str, bytes],
        slow_ms: int,
        stall_ms: int,
        log_path: Path | None,
        roles: dict[str, str] | None = None,
        keep_alive: bool = False,
    ) -> None:
        self.store = store
        self.slow_ms = slow_ms
        self.stall_ms = stall_ms
        self.log_path = log_path
        self.roles = roles or {}
        self.keep_alive = keep_alive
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
            if not getattr(self, "_conn_counted", False):
                self._conn_counted = True
                state.stats.record_connection()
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
                if state.keep_alive:
                    self.send_header("Connection", "keep-alive")
                else:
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
            category = categorize(rel, state.roles)
            state.stats.record(mode, category, len(body) if status == 200 else 0)
            stamp = datetime.now(timezone.utc).isoformat(timespec="milliseconds")
            self._write_log(
                f"{stamp} {method} /{mode}/{rel} -> {status} bytes={len(body)} "
                f"duration_ms={elapsed_ms:.0f} cat={category} remote={self.client_address[0]} "
                f"peer_port={self.client_address[1]}"
            )

    return Handler


def main() -> int:
    parser = argparse.ArgumentParser(description="Fullfold FFI spike 只读本地同步测试服务")
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=8787)
    parser.add_argument("--root", default=str(REPO_ROOT / "shared-mock"), help="合成图库根目录")
    parser.add_argument(
        "--catalog-size",
        type=int,
        default=2,
        help="目录条目数；2=既有 shared-mock 双条目样本，其余值=确定性合成大库",
    )
    parser.add_argument("--slow-ms", type=int, default=1200)
    parser.add_argument("--stall-ms", type=int, default=2500)
    parser.add_argument("--log", default=None, help="请求日志文件（每行一条）")
    parser.add_argument("--summary", default=None, help="写出对象清单/哈希 JSON")
    parser.add_argument("--dump-dir", default=None, help="把服务对象落盘到目录供核对")
    parser.add_argument(
        "--keep-alive",
        action="store_true",
        help="响应 Connection: keep-alive 以测量连接复用（默认关闭，沿用短连接行为）",
    )
    args = parser.parse_args()
    if args.catalog_size < 1:
        parser.error("--catalog-size 必须 ≥ 1")

    started = time.monotonic()
    store, summary, synthetic, roles = build_store(Path(args.root), args.catalog_size)
    build_ms = (time.monotonic() - started) * 1000.0
    summary["build_ms"] = round(build_ms, 1)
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
    state = ServerState(
        store, args.slow_ms, args.stall_ms, log_path, roles=roles, keep_alive=args.keep_alive
    )
    server = ThreadingHTTPServer((args.host, args.port), make_handler(state))
    server.daemon_threads = True
    print(
        f"serving {len(store)} objects from {args.root} (catalog_size={args.catalog_size}, "
        f"build={build_ms:.0f}ms, keep_alive={args.keep_alive}) on http://{args.host}:{args.port} "
        f"(modes: sync / slow={args.slow_ms}ms / stall={args.stall_ms}ms; read-only GET/HEAD)",
        flush=True,
    )
    print(f"head={summary['head_json']}", flush=True)
    print(
        f"commit={summary['commit_sha']} tree={summary['tree_sha']} tree_bytes={summary['tree_bytes']} "
        f"tree_entries={summary['tree_entries']}",
        flush=True,
    )
    print(f"object_stats={json.dumps(summary['object_stats'], ensure_ascii=False)}", flush=True)
    shown = summary["items"] if args.catalog_size <= 10 else summary["items"][:2]
    for item in shown:
        print(
            f"item {item['id']}: {item['title']} | {item['media_path']} "
            f"sha={item['media_sha256'][:16]}… bytes={item['media_bytes']}",
            flush=True,
        )
    if args.catalog_size > 10:
        print(f"… {summary['items_count']} items total ({len(summary['items'])} shown as sample)", flush=True)
    try:
        server.serve_forever(poll_interval=0.2)
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()
        print(
            f"stopped: requests={state.stats.requests} bytes={state.stats.bytes} "
            f"connections={state.stats.connections} "
            f"by_mode={state.stats.by_mode} by_category={json.dumps(state.stats.by_category, ensure_ascii=False)}",
            flush=True,
        )
    return 0


if __name__ == "__main__":
    sys.exit(main())
