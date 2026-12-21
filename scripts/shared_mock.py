#!/usr/bin/env python3
"""Fullfold 仓库内置中英文轻样本库的校验、重建与隔离物化（100% 合成脱敏）。

样本库位于仓库根 `shared-mock/`，本身就是合法的 Fullfold 图库根目录：
  shared-mock/
    README.md
    .fullfold/library.json        # 手写元数据（随仓库跟踪，唯一被放行的 .fullfold 文件）
    2026/2026-12/<cap_...>/...    # 合成的图片 / 文章 / 视频条目与占位图

用法：
  python3 scripts/shared_mock.py --check                # 校验结构/字段/哈希/体积/中英文覆盖
  python3 scripts/shared_mock.py --materialize <空目录>  # 复制一份隔离副本给测试/巡检/试玩
  python3 scripts/shared_mock.py --regenerate           # 重新生成（需要 Pillow）

`--check` 与 `--materialize` 仅用标准库；`--regenerate` 需要 Pillow（与 build_showcase.py 相同）。
退出码：0 通过，1 校验失败，2 环境/用法错误。
"""

from __future__ import annotations

import argparse
import hashlib
import io
import json
import re
import shutil
import struct
import sys
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LIB = ROOT / "shared-mock"
META_REL = ".fullfold/library.json"
MAX_TOTAL_BYTES = 300 * 1024
MAX_FILES = 32
CJK_RE = re.compile(r"[一-鿿]")
EN_RE = re.compile(r"[A-Za-z]{4,}")
ITEM_PATH_RE = re.compile(r"^\d{4}/\d{4}-\d{2}/cap_[a-z0-9]{26}$")

ID_BASE = "01j9samp1e"
LIB_ID = "lib_" + ID_BASE + "0000000000000001"
FOLDER_IDS = {
    "gallery_zh": "fld_" + ID_BASE + "0000000000000101",
    "gallery_en": "fld_" + ID_BASE + "0000000000000102",
    "clips_zh": "fld_" + ID_BASE + "0000000000000103",
    "clips_en": "fld_" + ID_BASE + "0000000000000104",
}
ITEM_IDS = {
    "image_zh": "cap_" + ID_BASE + "0000000000000201",
    "image_en": "cap_" + ID_BASE + "0000000000000202",
    "article_zh": "cap_" + ID_BASE + "0000000000000203",
    "article_en": "cap_" + ID_BASE + "0000000000000204",
    "video_en": "cap_" + ID_BASE + "0000000000000205",
}

def ms(iso: str) -> int:
    return int(datetime.fromisoformat(iso.replace("Z", "+00:00")).timestamp() * 1000)

def item_dir(added_at: str, item_id: str) -> str:
    dt = datetime.fromisoformat(added_at.replace("Z", "+00:00"))
    return f"{dt.year:04d}/{dt.year:04d}-{dt.month:02d}/{item_id}"

def png_dimensions(data: bytes) -> tuple[int, int] | None:
    if len(data) < 24 or data[:8] != b"\x89PNG\r\n\x1a\n" or data[12:16] != b"IHDR":
        return None
    width, height = struct.unpack(">II", data[16:24])
    return width, height

def jpeg_dimensions(data: bytes) -> tuple[int, int] | None:
    if len(data) < 4 or data[:2] != b"\xff\xd8":
        return None
    pos = 2
    while pos + 4 <= len(data):
        if data[pos] != 0xFF:
            pos += 1
            continue
        marker = data[pos + 1]
        pos += 2
        if marker in (0xD8, 0xD9) or 0xD0 <= marker <= 0xD7:
            continue
        if pos + 2 > len(data):
            return None
        length = struct.unpack(">H", data[pos : pos + 2])[0]
        if length < 2 or pos + length > len(data):
            return None
        if marker in (0xC0, 0xC1, 0xC2, 0xC3):
            if length < 7:
                return None
            height, width = struct.unpack(">HH", data[pos + 3 : pos + 7])
            return width, height
        pos += length
    return None

def image_dimensions(data: bytes) -> tuple[int, int] | None:
    return png_dimensions(data) or jpeg_dimensions(data)

# ---------------------------------------------------------------- 生成

def _gradient_rgb(width: int, height: int, start: tuple[int, int, int], end: tuple[int, int, int]) -> bytes:
    pixels = bytearray()
    for y in range(height):
        ty = y / max(1, height - 1)
        for x in range(width):
            tx = x / max(1, width - 1)
            t = min(1.0, max(0.0, tx * 0.65 + ty * 0.35))
            pixels.extend(
                int(round(start[channel] + (end[channel] - start[channel]) * t))
                for channel in range(3)
            )
    return bytes(pixels)

def _encode_image(width: int, height: int, start, end, fmt: str) -> bytes:
    try:
        from PIL import Image  # type: ignore[import-not-found]
    except ImportError as exc:  # pragma: no cover - 环境相关
        raise RuntimeError("重新生成共享样本库需要 Pillow（pip install pillow）") from exc
    image = Image.frombytes("RGB", (width, height), _gradient_rgb(width, height, start, end))
    buffer = io.BytesIO()
    if fmt == "png":
        image.save(buffer, format="PNG", optimize=True)
    else:
        image.save(buffer, format="JPEG", quality=82, optimize=True)
    return buffer.getvalue()

def _sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()

def _base_item(item_id: str, added_at: str, **fields) -> dict:
    item = {
        "schema_version": 1,
        "id": item_id,
        "title": "",
        "note": "",
        "tags": [],
        "folders": [],
        "favorite": False,
        "kind": "image",
        "status": "filed",
        "added_at": added_at,
        "original_filename": "",
        "ext": "",
        "bytes": 0,
        "width": 0,
        "height": 0,
        "sha256": "",
        "palette": [],
        "palette_version": 2,
        "source_path": None,
        "source_url": None,
        "author": None,
        "published_at": None,
        "excerpt": None,
        "reading_min": 0,
        "duration_ms": 0,
        "cover": None,
        "inline_images": [],
        "image_widths": {},
        "site_icon": None,
        "author_avatar": None,
        "render": None,
        "read": False,
        "read_progress": 0.0,
        "highlights": [],
        "failed_images": [],
        "failed_images_dismissed": False,
        "deleted_at": None,
        "exif": None,
        "quiet_doc": None,
        "rating": 0,
        "sources": [],
        "template": None,
        "is_live_photo": False,
        "live_photo_video": None,
    }
    item.update(fields)
    return item

def _write_json(path: Path, value: dict) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, ensure_ascii=False, indent=2) + "\n", encoding="utf-8", newline="\n")

def _write(path: Path, data: bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)

def regenerate(root: Path = LIB) -> None:
    if root.exists():
        for child in list(root.iterdir()):
            if child.name == "README.md":
                continue
            if child.is_dir():
                shutil.rmtree(child)
            else:
                child.unlink()
    root.mkdir(parents=True, exist_ok=True)

    library = {
        "schema_version": 1,
        "revision": 0,
        "id": LIB_ID,
        "name": "Fullfold Shared Mock 示例库",
        "folders": [
            {"id": FOLDER_IDS["gallery_zh"], "name": "自然与色彩", "parent": None, "scope": "gallery", "color": "#2F7CF6"},
            {"id": FOLDER_IDS["gallery_en"], "name": "English Samples", "parent": None, "scope": "gallery", "color": "#34A853"},
            {"id": FOLDER_IDS["clips_zh"], "name": "中文剪藏", "parent": None, "scope": "clips", "color": "#F2994A"},
            {"id": FOLDER_IDS["clips_en"], "name": "English Clips", "parent": None, "scope": "clips", "color": "#9B51E0"},
        ],
        "clip_tags": sorted(["示例", "文章", "中文", "sample", "article", "english", "video"]),
        "gallery_tags": sorted(["示例", "渐变", "中文", "sample", "gradient", "english"]),
    }
    _write_json(root / META_REL, library)

    # 1) 中文图库图片（PNG 渐变）
    added = "2026-12-01T09:00:00.000Z"
    png_zh = _encode_image(64, 64, (47, 111, 195), (242, 166, 90), "png")
    item = _base_item(
        ITEM_IDS["image_zh"],
        added,
        title="晨雾渐变 · 中文示例图片",
        note="合成渐变占位图，用于图库浏览、评分与标注演示。",
        tags=["示例", "渐变", "中文"],
        folders=[FOLDER_IDS["gallery_zh"]],
        favorite=True,
        kind="image",
        status="filed",
        original_filename="sample-zh-gradient.png",
        ext="png",
        bytes=len(png_zh),
        width=64,
        height=64,
        sha256=_sha256(png_zh),
        palette=["#2F6FC3", "#F2A65A", "#E8EEF7"],
        source_url="https://example.com/mock/zh-gradient",
        read=True,
        rating=4,
        image_notes=[
            {
                "id": "mn_" + ID_BASE + "0000000000000301",
                "x": 0.5,
                "y": 0.4,
                "text": "合成标注：渐变中心",
                "created_at": ms("2026-12-01T09:05:00Z"),
            }
        ],
    )
    base = root / item_dir(added, ITEM_IDS["image_zh"])
    _write(base / "files/original.png", png_zh)
    _write_json(base / "item.json", item)

    # 2) 英文图库图片（JPEG 渐变）
    added = "2026-12-02T10:30:00.000Z"
    jpg_en = _encode_image(64, 48, (52, 168, 83), (180, 220, 240), "jpg")
    item = _base_item(
        ITEM_IDS["image_en"],
        added,
        title="Morning Mist Gradient · English Sample Image",
        note="Synthetic gradient placeholder for gallery browsing, rating and filter tests.",
        tags=["sample", "gradient", "english"],
        folders=[FOLDER_IDS["gallery_en"]],
        favorite=False,
        kind="image",
        status="filed",
        original_filename="sample-en-gradient.jpg",
        ext="jpg",
        bytes=len(jpg_en),
        width=64,
        height=48,
        sha256=_sha256(jpg_en),
        palette=["#34A853", "#B4DCF0", "#F5F8FA"],
        source_url="https://example.com/mock/en-gradient",
        read=True,
        rating=5,
        image_notes=[
            {
                "id": "mn_" + ID_BASE + "0000000000000302",
                "x": 0.25,
                "y": 0.75,
                "text": "Synthetic note: lower-left sample point",
                "created_at": ms("2026-12-02T10:40:00Z"),
            }
        ],
    )
    base = root / item_dir(added, ITEM_IDS["image_en"])
    _write(base / "files/original.jpg", jpg_en)
    _write_json(base / "item.json", item)

    # 3) 中文文章（含内联 PNG、离线快照、高亮批注）
    added = "2026-12-03T11:15:00.000Z"
    inline_png = _encode_image(48, 32, (155, 81, 224), (255, 168, 76), "png")
    inline_name = f"files/inline/{_sha256(inline_png)[:8]}.png"
    md_zh = (
        "# 本地优先的轻样本库：中文示例文章\n\n"
        "> 本文件为 Fullfold 仓库内置合成样例，内容与图片均为程序生成的占位数据。\n\n"
        "这是一篇极短的中文合成文章，用于验证图库打开、索引重建与阅读器渲染。\n\n"
        f"![合成配图]({inline_name})\n\n"
        "文章支持标签、文件夹、划词高亮与离线快照，所有路径均相对条目目录。\n"
    )
    md_zh_bytes = md_zh.encode("utf-8")
    quote = "这是一篇极短的中文合成文章"
    quote_bytes = quote.encode("utf-8")
    start = md_zh_bytes.index(quote_bytes)
    end = start + len(quote_bytes)
    snapshot_zh = (
        "<!DOCTYPE html><html lang=\"zh-CN\"><head><meta charset=\"utf-8\">"
        "<title>本地优先的轻样本库：中文示例文章</title>"
        "<style>body{font-family:system-ui,sans-serif;margin:24px;line-height:1.7;color:#1f2328}"
        "article{max-width:640px;margin:0 auto}img{max-width:100%;border-radius:8px}</style></head>"
        "<body><article><h1>本地优先的轻样本库：中文示例文章</h1>"
        "<blockquote>本文件为 Fullfold 仓库内置合成样例，内容与图片均为程序生成的占位数据。</blockquote>"
        "<p>这是一篇极短的中文合成文章，用于验证图库打开、索引重建与阅读器渲染。</p>"
        f"<figure><img src=\"{inline_name}\" alt=\"合成配图\"></figure>"
        "<p>文章支持标签、文件夹、划词高亮与离线快照，所有路径均相对条目目录。</p>"
        "</article></body></html>\n"
    )
    item = _base_item(
        ITEM_IDS["article_zh"],
        added,
        title="本地优先的轻样本库：中文示例文章",
        note="中文示例文章，用于阅读器、快照与搜索演示。",
        tags=["示例", "文章", "中文"],
        folders=[FOLDER_IDS["clips_zh"]],
        kind="article",
        status="filed",
        original_filename="content.md",
        ext="md",
        bytes=len(md_zh_bytes),
        width=0,
        height=0,
        sha256=_sha256(md_zh_bytes),
        palette=["#9B51E0", "#FFA84C"],
        source_url="https://example.com/mock/zh-article",
        author="示例作者",
        published_at="2026-12-02",
        excerpt="一篇极短的中文合成文章，附本地内联占位图。",
        reading_min=1,
        inline_images=[{"path": inline_name, "width": 48, "height": 32}],
        highlights=[
            {
                "id": "hl_" + ID_BASE + "0000000000000401",
                "start": start,
                "end": end,
                "quote": quote,
                "color": "yellow",
                "note": "合成批注：验证划词高亮。",
                "created_at": ms("2026-12-03T11:20:00Z"),
            }
        ],
    )
    base = root / item_dir(added, ITEM_IDS["article_zh"])
    _write(base / "files/content.md", md_zh_bytes)
    _write(base / "files/snapshot.html", snapshot_zh.encode("utf-8"))
    _write(base / inline_name, inline_png)
    _write_json(base / "item.json", item)

    # 4) 英文文章（含 files/cover.jpg 封面、离线快照）
    added = "2026-12-04T08:45:00.000Z"
    cover_jpg = _encode_image(64, 48, (244, 96, 70), (255, 220, 120), "jpg")
    md_en = (
        "# Local-First Reading Fixture: English Sample Article\n\n"
        "> Built-in synthetic sample for Fullfold. All text and images are generated placeholders.\n\n"
        "This short English article exercises the reader, offline snapshot and search index rebuild.\n\n"
        "![Generated cover](files/cover.jpg)\n\n"
        "Every path stays inside the item directory, and the snapshot keeps inline styles without scripts.\n"
    )
    md_en_bytes = md_en.encode("utf-8")
    snapshot_en = (
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\">"
        "<title>Local-First Reading Fixture: English Sample Article</title>"
        "<style>body{font-family:system-ui,sans-serif;margin:24px;line-height:1.7;color:#1f2328}"
        "article{max-width:640px;margin:0 auto}img{max-width:100%;border-radius:8px}</style></head>"
        "<body><article><h1>Local-First Reading Fixture: English Sample Article</h1>"
        "<blockquote>Built-in synthetic sample for Fullfold. All text and images are generated placeholders.</blockquote>"
        "<p>This short English article exercises the reader, offline snapshot and search index rebuild.</p>"
        "<figure><img src=\"files/cover.jpg\" alt=\"Generated cover\"></figure>"
        "<p>Every path stays inside the item directory, and the snapshot keeps inline styles without scripts.</p>"
        "</article></body></html>\n"
    )
    item = _base_item(
        ITEM_IDS["article_en"],
        added,
        title="Local-First Reading Fixture: English Sample Article",
        note="English sample article for reader, snapshot and search demos.",
        tags=["sample", "article", "english"],
        folders=[FOLDER_IDS["clips_en"]],
        kind="article",
        status="filed",
        original_filename="content.md",
        ext="md",
        bytes=len(md_en_bytes),
        width=64,
        height=48,
        sha256=_sha256(md_en_bytes),
        palette=["#F46046", "#FFDC78"],
        source_url="https://example.com/mock/en-article",
        author="Sample Author",
        published_at="2026-12-03",
        excerpt="A short synthetic English article with a generated local cover image.",
        reading_min=1,
        cover="files/cover.jpg",
        inline_images=[{"path": "files/cover.jpg", "width": 64, "height": 48}],
    )
    base = root / item_dir(added, ITEM_IDS["article_en"])
    _write(base / "files/content.md", md_en_bytes)
    _write(base / "files/snapshot.html", snapshot_en.encode("utf-8"))
    _write(base / "files/cover.jpg", cover_jpg)
    _write_json(base / "item.json", item)

    # 5) 英文视频元数据条目（schema_version = 2，仅秒存元数据 + 本地封面，不含 mp4）
    added = "2026-12-05T14:00:00.000Z"
    poster_jpg = _encode_image(64, 36, (24, 40, 70), (90, 170, 220), "jpg")
    item = _base_item(
        ITEM_IDS["video_en"],
        added,
        schema_version=2,
        title="Sample Video Clip · English Metadata Entry",
        note="Metadata-only synthetic video item; no media file is downloaded.",
        tags=["sample", "video", "english"],
        folders=[FOLDER_IDS["clips_en"]],
        kind="video",
        status="inbox",
        original_filename="video.mp4",
        ext="mp4",
        bytes=0,
        width=64,
        height=36,
        sha256="",
        palette=["#182846", "#5AAADC"],
        source_url="https://example.com/mock/en-video",
        duration_ms=12000,
        platform="generic",
        expected_bytes=1500000,
        videos=[
            {
                "id": "v0",
                "page_url": "https://example.com/mock/en-video",
                "platform": "generic",
                "poster": "files/poster.jpg",
                "duration_ms": 12000,
                "width": 64,
                "height": 36,
                "bytes": 0,
                "is_gif": False,
            }
        ],
        cover="files/poster.jpg",
        video_notes=[
            {
                "id": "mn_" + ID_BASE + "0000000000000303",
                "video_id": "v0",
                "at_ms": 1500,
                "text": "Sample timeline note at 1.5 s",
                "created_at": ms("2026-12-05T14:05:00Z"),
            }
        ],
    )
    base = root / item_dir(added, ITEM_IDS["video_en"])
    _write(base / "files/poster.jpg", poster_jpg)
    _write_json(base / "item.json", item)

# ---------------------------------------------------------------- 校验

def collect_validation_errors(root: Path = LIB) -> tuple[list[str], dict]:
    errors: list[str] = []
    stats: dict = {"total_bytes": 0, "files": 0, "items": 0, "zh_items": 0, "en_items": 0}

    def fail(message: str) -> None:
        errors.append(message)

    if not root.is_dir():
        return [f"shared-mock 目录不存在：{root}"], stats
    if not (root / "README.md").is_file():
        fail("缺少 shared-mock/README.md")

    all_files = [path for path in root.rglob("*") if path.is_file()]
    stats["files"] = len(all_files)
    stats["total_bytes"] = sum(path.stat().st_size for path in all_files)
    if stats["total_bytes"] > MAX_TOTAL_BYTES:
        fail(f"shared-mock 总大小 {stats['total_bytes']} 字节超过上限 {MAX_TOTAL_BYTES} 字节")
    if stats["files"] > MAX_FILES:
        fail(f"shared-mock 文件数 {stats['files']} 超过上限 {MAX_FILES}")

    meta_dir = root / ".fullfold"
    if not meta_dir.is_dir():
        fail("缺少 .fullfold/ 元数据目录")
    else:
        extra_meta = [
            path.relative_to(root).as_posix()
            for path in meta_dir.rglob("*")
            if path.is_file() and path.relative_to(root).as_posix() != META_REL
        ]
        if extra_meta:
            fail("发现不应入库的派生/锁文件：" + ", ".join(sorted(extra_meta)))

    library: dict = {}
    library_path = root / META_REL
    if not library_path.is_file():
        fail(f"缺少 {META_REL}")
    else:
        try:
            library = json.loads(library_path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError) as exc:
            fail(f"{META_REL} 解析失败：{exc}")
    folder_scope: dict[str, str] = {}
    if isinstance(library, dict):
        if library.get("schema_version") != 1:
            fail(f"library.json schema_version 应为 1，实际 {library.get('schema_version')!r}")
        revision = library.get("revision", 0)
        if not isinstance(revision, int) or revision < 0:
            fail(f"library.json revision 非法：{revision!r}")
        if not isinstance(library.get("name"), str) or not library["name"].strip():
            fail("library.json 缺少 name")
        folders = library.get("folders")
        if not isinstance(folders, list):
            fail("library.json folders 必须是数组")
            folders = []
        names = set()
        for folder in folders:
            if not isinstance(folder, dict):
                fail("library.json folders 含非对象项")
                continue
            fid = folder.get("id")
            fname = folder.get("name")
            scope = folder.get("scope", "gallery")
            if not isinstance(fid, str) or not fid:
                fail("文件夹缺少 id")
                continue
            if fid in folder_scope:
                fail(f"文件夹 id 重复：{fid}")
            if not isinstance(fname, str) or not fname.strip():
                fail(f"文件夹 {fid} 缺少 name")
            if scope not in ("gallery", "clips"):
                fail(f"文件夹 {fid} scope 非法：{scope!r}")
            color = folder.get("color")
            if color is not None and not re.fullmatch(r"#[0-9A-Fa-f]{6}", str(color)):
                fail(f"文件夹 {fid} color 非法：{color!r}")
            folder_scope[fid] = scope
            names.add(fname)
        if not any(scope == "gallery" for scope in folder_scope.values()) or not any(
            scope == "clips" for scope in folder_scope.values()
        ):
            fail("library.json 需同时覆盖 gallery 与 clips 文件夹")
        for key in ("clip_tags", "gallery_tags"):
            tags = library.get(key)
            if not isinstance(tags, list) or not all(isinstance(tag, str) and tag for tag in tags):
                fail(f"library.json {key} 必须是非空字符串数组")
        if not isinstance(library.get("extra"), dict) and "extra" in library:
            fail("library.json extra 必须是对象（未知字段由 flatten 保留，不应手写）")
    else:
        fail("library.json 顶层必须是对象")

    item_dirs: list[Path] = []
    for year_dir in sorted(root.glob("20??")):
        if not year_dir.is_dir():
            continue
        for month_dir in sorted(year_dir.glob("20??-??")):
            for item_path in sorted(month_dir.iterdir()):
                if item_path.is_dir() and item_path.name.startswith("cap_"):
                    item_dirs.append(item_path)
    if len(item_dirs) != len(ITEM_IDS):
        fail(f"样本条目数应为 {len(ITEM_IDS)}，实际 {len(item_dirs)}")

    all_item_ids: set[str] = set()
    scopes_seen = {"gallery": 0, "clips": 0}
    for item_path in item_dirs:
        rel_dir = item_path.relative_to(root).as_posix()
        if not ITEM_PATH_RE.match(rel_dir):
            fail(f"条目目录命名不符合 YYYY/YYYY-MM/cap_<26位>：{rel_dir}")
        item_file = item_path / "item.json"
        if not item_file.is_file():
            fail(f"{rel_dir}: 缺少 item.json")
            continue
        try:
            item = json.loads(item_file.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError) as exc:
            fail(f"{rel_dir}/item.json 解析失败：{exc}")
            continue
        if not isinstance(item, dict):
            fail(f"{rel_dir}/item.json 顶层必须是对象")
            continue
        stats["items"] += 1
        for key in ("id", "title", "added_at", "original_filename", "ext", "sha256"):
            if key not in item:
                fail(f"{rel_dir}/item.json 缺少必填字段 {key}")
        for key in ("bytes", "width", "height"):
            if not isinstance(item.get(key), int) or item.get(key, -1) < 0:
                fail(f"{rel_dir}/item.json {key} 必须是非负整数")
        item_id = item.get("id")
        if not isinstance(item_id, str) or item_id != item_path.name:
            fail(f"{rel_dir}: 目录名与 item.id 不一致（{item_id!r}）")
        if isinstance(item_id, str):
            if item_id in all_item_ids:
                fail(f"条目 id 重复：{item_id}")
            all_item_ids.add(item_id)
        schema_version = item.get("schema_version", 1)
        kind = item.get("kind", "image")
        if kind == "video" and schema_version != 2:
            fail(f"{rel_dir}: 视频条目 schema_version 应为 2")
        if kind in ("image", "article") and schema_version != 1:
            fail(f"{rel_dir}: {kind} 条目 schema_version 应为 1")
        try:
            expected_dir = item_dir(str(item.get("added_at")), str(item_id))
            if expected_dir != rel_dir:
                fail(f"{rel_dir}: added_at 与目录不一致（应为 {expected_dir}）")
        except Exception as exc:  # noqa: BLE001 - 校验场景统一报错
            fail(f"{rel_dir}: added_at 无法解析：{exc}")

        tags = item.get("tags", [])
        if not isinstance(tags, list) or not all(isinstance(tag, str) and tag == tag.lower() for tag in tags):
            fail(f"{rel_dir}: tags 必须是小写字符串数组")
        folders = item.get("folders", [])
        item_scopes = set()
        if not isinstance(folders, list):
            fail(f"{rel_dir}: folders 必须是数组")
            folders = []
        for fid in folders:
            if fid not in folder_scope:
                fail(f"{rel_dir}: 引用了不存在的文件夹 {fid!r}")
            else:
                item_scopes.add(folder_scope[fid])
        if kind == "image":
            item_scopes.add("gallery")
        else:
            item_scopes.add("clips")
        for scope in item_scopes:
            scopes_seen[scope] = scopes_seen.get(scope, 0) + 1
            tag_key = "gallery_tags" if scope == "gallery" else "clip_tags"
            known = set(library.get(tag_key, [])) if isinstance(library, dict) else set()
            for tag in tags:
                if tag not in known:
                    fail(f"{rel_dir}: 标签 {tag!r} 未登记在 library.json {tag_key}")

        title = str(item.get("title", ""))
        note = str(item.get("note", ""))
        if CJK_RE.search(title + note + str(item.get("author", "") or "")):
            stats["zh_items"] += 1
        if EN_RE.search(title + note + str(item.get("author", "") or "")):
            stats["en_items"] += 1

        def check_file(rel: str, *, expect_sha: str | None = None, expect_bytes: int | None = None) -> bytes | None:
            path = item_path / rel
            if not path.is_file():
                fail(f"{rel_dir}: 缺少引用文件 {rel}")
                return None
            data = path.read_bytes()
            if expect_sha is not None and _sha256(data) != expect_sha:
                fail(f"{rel_dir}: {rel} 的 SHA256 与 item.json 不一致")
            if expect_bytes is not None and len(data) != expect_bytes:
                fail(f"{rel_dir}: {rel} 的字节数 {len(data)} 与 item.json {expect_bytes} 不一致")
            return data

        def check_image(rel: str, width: int, height: int) -> None:
            data = check_file(rel)
            if data is None:
                return
            dims = image_dimensions(data)
            if dims is None:
                fail(f"{rel_dir}: {rel} 不是合法 PNG/JPEG")
            elif dims != (width, height):
                fail(f"{rel_dir}: {rel} 尺寸 {dims} 与记录 {(width, height)} 不一致")

        ext = str(item.get("ext", "")).lower()
        if kind == "image":
            if ext not in ("png", "jpg", "jpeg", "gif", "webp"):
                fail(f"{rel_dir}: 图片扩展名非法：{ext!r}")
            rel = f"files/original.{item.get('ext')}"
            data = check_file(rel, expect_sha=item.get("sha256"), expect_bytes=item.get("bytes"))
            if data is not None:
                dims = image_dimensions(data)
                if dims is None:
                    fail(f"{rel_dir}: {rel} 不是合法 PNG/JPEG")
                elif dims != (item.get("width"), item.get("height")):
                    fail(f"{rel_dir}: {rel} 尺寸 {dims} 与 item.json 不一致")
            for note in item.get("image_notes", []) or []:
                x, y = note.get("x", -1), note.get("y", -1)
                if not (0.01 <= float(x) <= 0.99 and 0.01 <= float(y) <= 0.99):
                    fail(f"{rel_dir}: image_notes 坐标越界：{x}, {y}")
        elif kind == "article":
            md = check_file("files/content.md", expect_sha=item.get("sha256"), expect_bytes=item.get("bytes"))
            html = check_file("files/snapshot.html")
            if html is not None:
                text = html.decode("utf-8", "replace")
                if "<style>" not in text:
                    fail(f"{rel_dir}: snapshot.html 缺少内联样式")
                if "<script" in text.lower():
                    fail(f"{rel_dir}: snapshot.html 不得包含脚本")
            inline_paths = []
            for entry in item.get("inline_images", []) or []:
                rel = entry.get("path", "")
                inline_paths.append(rel)
                check_image(rel, int(entry.get("width", 0)), int(entry.get("height", 0)))
            cover = item.get("cover")
            if cover:
                if cover not in inline_paths:
                    fail(f"{rel_dir}: cover {cover} 未登记在 inline_images")
                check_image(cover, int(item.get("width", 0)), int(item.get("height", 0)))
            if md is not None:
                text = md.decode("utf-8")
                for rel in inline_paths:
                    if rel not in text:
                        fail(f"{rel_dir}: 正文未引用配图 {rel}")
                for highlight in item.get("highlights", []) or []:
                    start, end = int(highlight.get("start", -1)), int(highlight.get("end", -1))
                    quote = str(highlight.get("quote", "")).encode("utf-8")
                    if start < 0 or end > len(md) or md[start:end] != quote:
                        fail(f"{rel_dir}: highlight 偏移与 quote 不一致（{highlight.get('id')}）")
        elif kind == "video":
            videos = item.get("videos", [])
            if not isinstance(videos, list) or not videos:
                fail(f"{rel_dir}: 视频条目缺少 videos[]")
                videos = []
            duration = int(item.get("duration_ms", 0))
            if duration <= 0:
                fail(f"{rel_dir}: 视频条目 duration_ms 必须大于 0")
            for video in videos:
                poster = video.get("poster")
                if poster:
                    check_image(poster, int(video.get("width", 0)), int(video.get("height", 0)))
                if video.get("file"):
                    fail(f"{rel_dir}: 合成样本不应携带本地 mp4 文件")
            for note in item.get("video_notes", []) or []:
                if int(note.get("at_ms", -1)) > duration:
                    fail(f"{rel_dir}: video_notes 时间点超过时长")
            if item.get("cover"):
                check_image(item["cover"], int(item.get("width", 0)), int(item.get("height", 0)))
        else:
            fail(f"{rel_dir}: 未知 kind {kind!r}")

    if scopes_seen.get("gallery", 0) == 0 or scopes_seen.get("clips", 0) == 0:
        fail("样本库需同时包含 gallery 与 clips 空间条目")
    if stats["zh_items"] == 0 or stats["en_items"] == 0:
        fail("样本库需同时包含中文与英文内容")
    return errors, stats

def materialize(dest: Path, root: Path = LIB) -> None:
    errors, stats = collect_validation_errors(root)
    if errors:
        raise RuntimeError("样本库校验未通过：" + errors[0])
    if dest.exists():
        if not dest.is_dir() or any(dest.iterdir()):
            raise RuntimeError(f"目标目录已存在且非空，拒绝覆盖：{dest}")
    dest.mkdir(parents=True, exist_ok=True)
    shutil.copytree(root / ".fullfold", dest / ".fullfold")
    for year_dir in sorted(root.glob("20??")):
        if year_dir.is_dir():
            shutil.copytree(year_dir, dest / year_dir.name)
    print(f"已物化隔离样本库：{dest}（{stats['items']} 条，{stats['total_bytes']} 字节源数据）")

# ---------------------------------------------------------------- 入口

def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Fullfold 仓库内置轻样本库")
    parser.add_argument("--check", action="store_true", help="校验 shared-mock 样本库")
    parser.add_argument("--regenerate", action="store_true", help="重新生成 shared-mock（需要 Pillow）")
    parser.add_argument("--materialize", metavar="DIR", help="复制到空目录用于隔离测试（不覆盖非空目录）")
    args = parser.parse_args(argv)

    chosen = sum(bool(item) for item in (args.check, args.regenerate, args.materialize))
    if chosen != 1:
        parser.print_help()
        return 2

    if args.regenerate:
        try:
            regenerate(LIB)
        except RuntimeError as exc:
            print(f"✗ {exc}", file=sys.stderr)
            return 2
        print(f"已重新生成 shared-mock 轻样本库：{LIB}")

    if args.materialize:
        try:
            materialize(Path(args.materialize).resolve(), LIB)
        except RuntimeError as exc:
            print(f"✗ {exc}", file=sys.stderr)
            return 1

    errors, stats = collect_validation_errors(LIB)
    if errors:
        for item in errors[:40]:
            print(f"✗ {item}", file=sys.stderr)
        print(f"\nshared-mock 校验未通过：{len(errors)} 项问题。", file=sys.stderr)
        return 1
    print(
        f"shared-mock 校验通过：{stats['items']} 条（中文覆盖 {stats['zh_items']} / 英文覆盖 {stats['en_items']}），"
        f"{stats['files']} 个文件，合计 {stats['total_bytes']} 字节（上限 {MAX_TOTAL_BYTES}）。"
    )
    return 0

if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
