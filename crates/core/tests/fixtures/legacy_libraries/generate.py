#!/usr/bin/env python3
"""生成 `legacy_libraries` 下的脱敏历史图库夹具（确定性、极小体积）。

夹具结构（每个子目录是一个夹具，测试复制到独立临时目录时把 `meta/` 映射为 `.fullfold/`）：
    <fixture>/
      meta/library.json      -> <library>/.fullfold/library.json
      meta/index.db          -> <library>/.fullfold/index.db
      meta/trash/<id>/...    -> <library>/.fullfold/trash/<id>/...
      <year>/<year-month>/<id>/item.json + files/... -> <library>/...

所有历史 schema 均逐段核对自仓库 git 历史里的 `crates/core/src/index.rs`
（v6=758694c4、v9=195ef086、v12=949cf7cf、v13=28fa4757、v14=3a32e228），
图片是用纯 Python 生成的 1×1 纯色 PNG，文本全为示例内容，100% 合成脱敏。
重新生成：`python crates/core/tests/fixtures/legacy_libraries/generate.py`
"""

from __future__ import annotations

import hashlib
import json
import math
import shutil
import sqlite3
import struct
import zlib
from datetime import datetime, timezone
from pathlib import Path
from urllib.parse import urlsplit, urlunsplit

ROOT = Path(__file__).resolve().parent


def png_1x1(rgb: tuple[int, int, int]) -> bytes:
    raw = b"\x00" + bytes([rgb[0], rgb[1], rgb[2], 255])

    def chunk(tag: bytes, data: bytes) -> bytes:
        crc = zlib.crc32(tag + data) & 0xFFFFFFFF
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", crc)

    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", 1, 1, 8, 6, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(raw))
        + chunk(b"IEND", b"")
    )


def ms(value: str) -> int:
    return int(datetime.strptime(value, "%Y-%m-%dT%H:%M:%SZ").replace(tzinfo=timezone.utc).timestamp() * 1000)


def norm_url(value: str | None) -> str:
    if not value:
        return ""
    parts = urlsplit(value)
    if not parts.scheme or not parts.netloc:
        return value.strip()
    return urlunsplit((parts.scheme.lower(), parts.netloc.lower(), parts.path.rstrip("/"), parts.query, ""))


# ---- 与 crates/core/src/color.rs 一致的 OKLab / OKLCH 分类（仅新色表夹具用） ----

def _srgb_to_linear(c: float) -> float:
    return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4


def _rgb_to_oklab(rgb: tuple[int, int, int]) -> tuple[float, float, float]:
    r, g, b = (_srgb_to_linear(v / 255.0) for v in rgb)
    l = 0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b
    m = 0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b
    s = 0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b
    l_, m_, s_ = l ** (1 / 3), m ** (1 / 3), s ** (1 / 3)
    return (
        0.2104542553 * l_ + 0.7936177850 * m_ - 0.0040720468 * s_,
        1.9779984951 * l_ - 2.4285922050 * m_ + 0.4505937099 * s_,
        0.0259040371 * l_ + 0.7827717662 * m_ - 0.8086757660 * s_,
    )


def classify_hex(hex_color: str) -> tuple[bool, int, int]:
    value = hex_color.strip().lstrip("#")
    r, g, b = int(value[0:2], 16), int(value[2:4], 16), int(value[4:6], 16)
    l, a, bb = _rgb_to_oklab((r, g, b))
    chroma = math.hypot(a, bb)
    hue = math.degrees(math.atan2(bb, a)) % 360.0
    neutral = chroma < 0.045 or ((l >= 0.95 or l <= 0.12) and chroma < 0.08)
    if neutral:
        return False, 0, round(l * 1000)
    if hue < 10.0 or hue >= 332.0:
        family = 8
    elif hue < 36.0:
        family = 1
    elif hue < 70.0:
        family = 9 if l <= 0.65 else 2
    elif hue < 120.0:
        family = 3
    elif hue < 180.0:
        family = 4
    elif hue < 240.0:
        family = 5
    elif hue < 280.0:
        family = 6
    else:
        family = 7
    return True, family, round(l * 1000)


# ---- 历史 schema（核对自 git 历史 index.rs） ----

def items_columns(version: int) -> list[str]:
    cols = [
        "rowid INTEGER PRIMARY KEY",
        "id TEXT NOT NULL UNIQUE",
        "title TEXT NOT NULL",
        "note TEXT NOT NULL DEFAULT ''",
        "ext TEXT NOT NULL",
        "width INTEGER NOT NULL",
        "height INTEGER NOT NULL",
        "bytes INTEGER NOT NULL",
        "added_at INTEGER NOT NULL",
        "favorite INTEGER NOT NULL DEFAULT 0",
        "status TEXT NOT NULL DEFAULT 'filed'",
        "kind TEXT NOT NULL DEFAULT 'image'",
        "deleted_at INTEGER",
        "sha256 TEXT NOT NULL",
        "original_filename TEXT NOT NULL",
        "source_path TEXT",
        "source_url TEXT",
        "source_url_norm TEXT NOT NULL DEFAULT ''",
        "author TEXT",
    ]
    if version >= 12:
        cols.append("published_at TEXT")
    cols += [
        "excerpt TEXT",
        "reading_min INTEGER NOT NULL DEFAULT 0",
        "duration_ms INTEGER NOT NULL DEFAULT 0",
    ]
    if version >= 9:
        cols.append("expected_bytes INTEGER NOT NULL DEFAULT 0")
    cols += [
        "read INTEGER NOT NULL DEFAULT 0",
        "highlight_count INTEGER NOT NULL DEFAULT 0",
        "has_cover INTEGER NOT NULL DEFAULT 0",
    ]
    if version >= 8:
        cols += ["platform TEXT", "video_file TEXT"]
    cols += ["site_icon TEXT"]
    if version >= 8:
        cols.append("quiet_path TEXT NOT NULL DEFAULT ''")
    cols.append("palette TEXT NOT NULL DEFAULT ''")
    if version >= 14:
        cols.append("palette_version INTEGER NOT NULL DEFAULT 0")
    cols += ["search TEXT NOT NULL DEFAULT ''", "article_text TEXT NOT NULL DEFAULT ''"]
    if version >= 12:
        cols.append("rating INTEGER NOT NULL DEFAULT 0")
    if version >= 13:
        cols += ["is_live_photo INTEGER NOT NULL DEFAULT 0", "live_photo_video TEXT"]
    return cols


def schema_sql(version: int) -> str:
    stmts = [
        "CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
        f"CREATE TABLE items ({', '.join(items_columns(version))});",
        "CREATE INDEX idx_items_added ON items(added_at);",
        "CREATE INDEX idx_items_sha ON items(sha256);",
        "CREATE INDEX idx_items_deleted ON items(deleted_at);",
        "CREATE INDEX idx_items_title ON items(title COLLATE NOCASE);",
        "CREATE INDEX idx_items_bytes ON items(bytes);",
    ]
    if version >= 12:
        stmts.append(
            "CREATE INDEX idx_items_source_path ON items(source_path)"
            " WHERE deleted_at IS NULL AND source_path IS NOT NULL;"
        )
    stmts += [
        "CREATE TABLE item_tags (item_id TEXT NOT NULL, tag TEXT NOT NULL, PRIMARY KEY (item_id, tag));",
        "CREATE INDEX idx_tags_tag ON item_tags(tag);",
        "CREATE TABLE item_folders (item_id TEXT NOT NULL, folder_id TEXT NOT NULL, PRIMARY KEY (item_id, folder_id));",
        "CREATE INDEX idx_item_folders_folder ON item_folders(folder_id);",
    ]
    if version >= 14:
        stmts += [
            "CREATE TABLE item_colors (item_id TEXT NOT NULL, r INTEGER NOT NULL, g INTEGER NOT NULL,"
            " b INTEGER NOT NULL, kind INTEGER NOT NULL DEFAULT 1, family INTEGER NOT NULL DEFAULT 0,"
            " l INTEGER NOT NULL DEFAULT 0);",
            "CREATE INDEX idx_colors_item ON item_colors(item_id);",
            "CREATE INDEX idx_colors_match ON item_colors(kind, family, l);",
        ]
    else:
        stmts += [
            "CREATE TABLE item_colors (item_id TEXT NOT NULL, r INTEGER NOT NULL, g INTEGER NOT NULL, b INTEGER NOT NULL);",
            "CREATE INDEX idx_colors_item ON item_colors(item_id, r, g, b);",
        ]
    stmts.append(
        "CREATE VIRTUAL TABLE items_fts USING fts5(id UNINDEXED, search, tokenize='trigram');"
    )
    if version >= 8:
        stmts += [
            "CREATE VIRTUAL TABLE items_fts_body USING fts5(id UNINDEXED, body, tokenize='trigram');",
            "CREATE TABLE body_rows (item_id TEXT PRIMARY KEY, fts_rowid INTEGER NOT NULL);",
        ]
    if version >= 12:
        stmts += [
            "CREATE TABLE item_sources (gallery_item_id TEXT NOT NULL, library_id TEXT NOT NULL,"
            " article_id TEXT NOT NULL, dest TEXT NOT NULL,"
            " PRIMARY KEY (gallery_item_id, library_id, article_id, dest));",
            "CREATE INDEX idx_item_sources_article ON item_sources(library_id, article_id, dest);",
            "CREATE TABLE clip_image_rows (article_id TEXT NOT NULL, dest TEXT NOT NULL,"
            " slot_index INTEGER NOT NULL, slot_total INTEGER NOT NULL,"
            " width INTEGER NOT NULL DEFAULT 0, height INTEGER NOT NULL DEFAULT 0,"
            " PRIMARY KEY (article_id, dest));",
            "CREATE INDEX idx_clip_image_rows_article ON clip_image_rows(article_id);",
            "CREATE TABLE clip_article_cache (article_id TEXT PRIMARY KEY, unreadable INTEGER NOT NULL DEFAULT 0);",
        ]
    stmts += [
        "CREATE INDEX idx_items_status ON items(status);",
        "CREATE INDEX idx_items_kind ON items(kind);",
        "CREATE INDEX idx_items_read ON items(read);",
        "CREATE INDEX idx_items_hl ON items(highlight_count);",
        "CREATE INDEX idx_items_source_norm ON items(source_url_norm);",
        "CREATE INDEX idx_items_article_key ON items(kind, source_url_norm, sha256);",
    ]
    return "\n".join(stmts)


def metadata_search(item: dict) -> str:
    parts = [
        item["title"].lower(),
        item.get("note", "").lower(),
        *[t.strip().lower() for t in item.get("tags", [])],
        item["original_filename"].lower(),
    ]
    if item.get("source_url"):
        parts.append(item["source_url"].lower())
    if item.get("author"):
        parts.append(item["author"].lower())
    if item.get("excerpt"):
        parts.append(item["excerpt"].lower())
    for hl in item.get("highlights", []):
        if hl.get("quote", "").strip():
            parts.append(hl["quote"].strip().lower())
        if hl.get("note", "").strip():
            parts.append(hl["note"].strip().lower())
    for note in item.get("image_notes", []):
        if note.get("text", "").strip():
            parts.append(note["text"].strip().lower())
    return " ".join(parts)


def write_json(path: Path, value: dict) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, ensure_ascii=False, indent=2) + "\n", encoding="utf-8", newline="\n")


def write_item(root: Path, added_at: str, item: dict, files: dict[str, bytes]) -> Path:
    dt = datetime.strptime(added_at, "%Y-%m-%dT%H:%M:%SZ")
    directory = root / dt.strftime("%Y") / dt.strftime("%Y-%m") / item["id"]
    (directory / "files").mkdir(parents=True, exist_ok=True)
    write_json(directory / "item.json", item)
    for name, data in files.items():
        path = directory / "files" / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
    return directory


def write_trashed_item(root: Path, item: dict, files: dict[str, bytes]) -> None:
    directory = root / "meta" / "trash" / item["id"]
    (directory / "files").mkdir(parents=True, exist_ok=True)
    write_json(directory / "item.json", item)
    for name, data in files.items():
        (directory / "files" / name).write_bytes(data)


def build_index(
    fixture: Path,
    version: int,
    rows: list[dict],
    *,
    meta: dict[str, str] | None = None,
    body_done: bool | None = None,
) -> None:
    db = fixture / "meta" / "index.db"
    if db.exists():
        db.unlink()
    db.parent.mkdir(parents=True, exist_ok=True)
    conn = sqlite3.connect(db)
    conn.execute("PRAGMA page_size=512")
    conn.executescript(schema_sql(version))
    conn.execute("INSERT INTO meta(key, value) VALUES('schema_version', ?)", (str(version),))
    conn.execute("INSERT INTO meta(key, value) VALUES('dirty', '0')")
    if meta:
        for key, value in meta.items():
            conn.execute("INSERT OR REPLACE INTO meta(key, value) VALUES(?, ?)", (key, value))
    columns = [r[1] for r in conn.execute("PRAGMA table_info(items)").fetchall()]
    color_columns = [r[1] for r in conn.execute("PRAGMA table_info(item_colors)").fetchall()]
    has_body = bool(conn.execute(
        "SELECT 1 FROM sqlite_master WHERE type='table' AND name='items_fts_body'"
    ).fetchone())
    max_rowid = 0
    for row in rows:
        item = row["item"]
        article_text = row.get("article_text", "")
        trashed = row.get("trashed", False)
        deleted_at = item.get("deleted_at")
        values = {
            "id": item["id"],
            "title": item["title"],
            "note": item.get("note", ""),
            "ext": item["ext"],
            "width": item.get("width", 0),
            "height": item.get("height", 0),
            "bytes": item["bytes"],
            "added_at": ms(item["added_at"]),
            "favorite": int(item.get("favorite", False)),
            "status": item.get("status", "filed"),
            "kind": item.get("kind", "image"),
            "deleted_at": ms(deleted_at) if deleted_at else (ms("2024-02-12T00:00:00Z") if trashed else None),
            "sha256": item["sha256"],
            "original_filename": item["original_filename"],
            "source_path": item.get("source_path"),
            "source_url": item.get("source_url"),
            "source_url_norm": norm_url(item.get("source_url")),
            "author": item.get("author"),
            "published_at": item.get("published_at"),
            "excerpt": item.get("excerpt"),
            "reading_min": item.get("reading_min", 0),
            "duration_ms": item.get("duration_ms", 0),
            "expected_bytes": item.get("expected_bytes", 0),
            "read": int(item.get("read", False)),
            "highlight_count": len(item.get("highlights", [])),
            "has_cover": int(bool(item.get("cover"))),
            "platform": item.get("platform"),
            "video_file": item.get("video_file"),
            "site_icon": item.get("site_icon"),
            "quiet_path": "",
            "palette": " ".join(item.get("palette", [])),
            "palette_version": item.get("palette_version", 0),
            "search": metadata_search(item) + (f" {article_text}" if article_text else ""),
            "article_text": article_text,
            "rating": item.get("rating", 0),
            "is_live_photo": int(bool(item.get("is_live_photo"))),
            "live_photo_video": item.get("live_photo_video"),
        }
        keys = [k for k in values if k in columns]
        placeholders = ",".join("?" for _ in keys)
        conn.execute(
            f"INSERT INTO items({','.join(keys)}) VALUES({placeholders})",
            [values[k] for k in keys],
        )
        max_rowid = conn.execute("SELECT last_insert_rowid()").fetchone()[0]
        for tag in sorted({t.strip().lower() for t in item.get("tags", []) if t.strip()}):
            conn.execute("INSERT OR IGNORE INTO item_tags(item_id, tag) VALUES(?, ?)", (item["id"], tag))
        for folder in item.get("folders", []):
            conn.execute("INSERT OR IGNORE INTO item_folders(item_id, folder_id) VALUES(?, ?)", (item["id"], folder))
        for hex_color in item.get("palette", []):
            raw = hex_color.lstrip("#")
            r, g, b = int(raw[0:2], 16), int(raw[2:4], 16), int(raw[4:6], 16)
            if "kind" in color_columns:
                chromatic, family, l_milli = classify_hex(hex_color)
                conn.execute(
                    "INSERT INTO item_colors(item_id, r, g, b, kind, family, l) VALUES(?,?,?,?,?,?,?)",
                    (item["id"], r, g, b, 1 if chromatic else 0, family, l_milli),
                )
            else:
                conn.execute(
                    "INSERT INTO item_colors(item_id, r, g, b) VALUES(?,?,?,?)",
                    (item["id"], r, g, b),
                )
        conn.execute("INSERT INTO items_fts(id, search) VALUES(?, ?)", (item["id"], values["search"]))
        if has_body and article_text.strip():
            conn.execute("INSERT INTO items_fts_body(id, body) VALUES(?, ?)", (item["id"], article_text))
            fts_rowid = conn.execute("SELECT last_insert_rowid()").fetchone()[0]
            conn.execute("INSERT INTO body_rows(item_id, fts_rowid) VALUES(?, ?)", (item["id"], fts_rowid))
    if body_done is not None:
        conn.execute("INSERT OR REPLACE INTO meta(key, value) VALUES('body_backfill_done', ?)", ("1" if body_done else "0",))
        conn.execute("INSERT OR REPLACE INTO meta(key, value) VALUES('body_backfill_cursor', ?)", (str(max_rowid),))
    conn.commit()
    conn.execute("PRAGMA journal_mode=DELETE")
    conn.execute("VACUUM")
    conn.close()


def reset(name: str) -> Path:
    fixture = ROOT / name
    if fixture.exists():
        shutil.rmtree(fixture)
    fixture.mkdir(parents=True)
    return fixture


def png_item(
    *,
    item_id: str,
    title: str,
    added_at: str,
    rgb: tuple[int, int, int],
    palette: list[str],
    schema_version: int | None,
    kind: str = "image",
    status: str | None = None,
    note: str = "",
    tags: list[str] | None = None,
    folders: list[str] | None = None,
    favorite: bool = False,
    source_path: str | None = None,
    source_url: str | None = None,
    author: str | None = None,
    excerpt: str | None = None,
    reading_min: int = 0,
    original_filename: str = "sample.png",
    extra: dict | None = None,
) -> tuple[dict, dict[str, bytes]]:
    data = png_1x1(rgb)
    item: dict = {
        "id": item_id,
        "title": title,
        "note": note,
        "tags": tags or [],
        "folders": folders or [],
        "favorite": favorite,
        "added_at": added_at,
        "original_filename": original_filename,
        "ext": "png",
        "bytes": len(data),
        "width": 1,
        "height": 1,
        "sha256": hashlib.sha256(data).hexdigest(),
        "palette": palette,
    }
    if schema_version is not None:
        item["schema_version"] = schema_version
    if kind != "image":
        item["kind"] = kind
    if status is not None:
        item["status"] = status
    for key, value in {
        "source_path": source_path,
        "source_url": source_url,
        "author": author,
        "excerpt": excerpt,
        "reading_min": reading_min,
    }.items():
        if value not in (None, 0, ""):
            item[key] = value
    if extra:
        item.update(extra)
    return item, {"original.png": data}


def article_item(
    *,
    item_id: str,
    title: str,
    added_at: str,
    markdown: str,
    status: str,
    tags: list[str],
    folders: list[str],
    author: str,
    source_url: str,
    excerpt: str,
    reading_min: int,
    highlights: list[dict] | None = None,
    published_at: str | None = None,
) -> tuple[dict, dict[str, bytes], str]:
    markdown_bytes = markdown.encode("utf-8")
    plain = "\n".join(line.strip() for line in markdown.splitlines() if line.strip())
    plain = plain.replace("# ", "").strip()
    item: dict = {
        "schema_version": 1,
        "id": item_id,
        "title": title,
        "note": "",
        "tags": tags,
        "folders": folders,
        "favorite": False,
        "kind": "article",
        "status": status,
        "added_at": added_at,
        "original_filename": "content.md",
        "ext": "md",
        "bytes": len(markdown_bytes),
        "width": 0,
        "height": 0,
        "sha256": hashlib.sha256(markdown_bytes).hexdigest(),
        "palette": [],
        "source_url": source_url,
        "author": author,
        "excerpt": excerpt,
        "reading_min": reading_min,
    }
    if published_at:
        item["published_at"] = published_at
    if highlights:
        item["highlights"] = highlights
    return item, {"content.md": markdown_bytes}, plain


# ---- 代际夹具 ----

def generation_a_v6() -> None:
    fixture = reset("generation_a_v6")
    write_json(fixture / "meta" / "library.json", {
        "id": "lib_legacy_a_v6",
        "name": "Legacy Generation A (v6)",
        "folders": [{"id": "fld_a_v6", "name": "旧图归档"}],
    })
    image, files = png_item(
        item_id="cap_a_v6_image_0001",
        title="早期版本红图",
        added_at="2024-02-10T08:00:00Z",
        rgb=(217, 72, 59),
        palette=["#D9483B"],
        schema_version=None,
        status=None,
        note="旧版备注：缺 status 和现代字段",
        tags=["Legacy", "Red"],
        folders=["fld_a_v6"],
        favorite=True,
        original_filename="legacy-red.png",
    )
    write_item(fixture, image["added_at"], image, files)
    trash, trash_files = png_item(
        item_id="cap_a_v6_trash_0001",
        title="早期版本回收站图",
        added_at="2024-02-11T08:00:00Z",
        rgb=(128, 128, 128),
        palette=["#808080"],
        schema_version=None,
        status=None,
        note="只应出现在回收站",
        tags=["trashedlegacy"],
        original_filename="legacy-gray.png",
        extra={"deleted_at": "2024-02-12T00:00:00Z"},
    )
    write_trashed_item(fixture, trash, trash_files)
    build_index(fixture, 6, [
        {"item": image},
        {"item": trash, "trashed": True},
    ])


def generation_b_v9() -> None:
    fixture = reset("generation_b_v9")
    write_json(fixture / "meta" / "library.json", {
        "schema_version": 1,
        "id": "lib_legacy_b_v9",
        "name": "Legacy Generation B (v9)",
        "folders": [{"id": "fld_b_v9", "name": "旧剪藏资料", "parent": None, "scope": "clips", "color": None}],
        "clip_tags": ["收藏期刊"],
        "gallery_tags": [],
    })
    image, files = png_item(
        item_id="cap_b_v9_image_0001",
        title="旧版绿图",
        added_at="2025-04-02T09:00:00Z",
        rgb=(38, 166, 108),
        palette=["#26A66C"],
        schema_version=1,
        status="filed",
        note="v9 图片条目",
        tags=["legacy", "green"],
        folders=[],
        original_filename="legacy-green.png",
    )
    write_item(fixture, image["added_at"], image, files)
    markdown = "# 旧版剪藏：港口记录\n\n港口潮汐观测日志记录灯塔与泊位安排。\n"
    article, article_files, plain = article_item(
        item_id="cap_b_v9_article_0001",
        title="旧版剪藏：港口记录",
        added_at="2025-04-03T09:00:00Z",
        markdown=markdown,
        status="inbox",
        tags=["legacy", "harbor"],
        folders=["fld_b_v9"],
        author="示例作者",
        source_url="https://example.com/legacy/harbor",
        excerpt="港口潮汐观测摘要",
        reading_min=2,
    )
    write_item(fixture, article["added_at"], article, article_files)
    build_index(fixture, 9, [
        {"item": image, "article_text": ""},
        {"item": article, "article_text": plain},
    ])


def generation_c_v12() -> None:
    fixture = reset("generation_c_v12")
    write_json(fixture / "meta" / "library.json", {
        "schema_version": 1,
        "id": "lib_legacy_c_v12",
        "name": "Legacy Generation C (v12)",
        "folders": [
            {"id": "fld_c_v12", "name": "旧剪藏项目", "parent": None, "scope": "clips"},
            {"id": "fld_c_v12_child", "name": "维护子目录", "parent": "fld_c_v12", "scope": "clips"},
        ],
        "clip_tags": ["期刊剪藏"],
        "gallery_tags": ["手动图库标签"],
    })
    markdown = (
        "# 旧版标注文章：船舶维护\n\n"
        "维护记录摘要之外，正文写明锚链磨损检查与季度核对润滑油流程。\n"
    )
    article, article_files, plain = article_item(
        item_id="cap_c_v12_article_0001",
        title="旧版标注文章：船舶维护",
        added_at="2025-05-01T10:00:00Z",
        markdown=markdown,
        status="filed",
        tags=["legacy", "harbor"],
        folders=["fld_c_v12_child"],
        author="示例作者",
        source_url="https://example.com/notes/vessel",
        excerpt="维护记录摘要",
        reading_min=3,
        highlights=[
            {
                "id": "hl_c_v12_001",
                "start": 0,
                "end": 6,
                "quote": "船舶维护",
                "color": "yellow",
                "note": "季度核对润滑油",
                "created_at": 1730000000000,
            },
            {
                "id": "hl_c_v12_002",
                "start": 8,
                "end": 12,
                "quote": "锚链磨损",
                "color": "blue",
                "note": "港务记录要点",
                "created_at": 1730000001000,
            },
        ],
        published_at="2025-04-30T12:00:00Z",
    )
    write_item(fixture, article["added_at"], article, article_files)
    image, files = png_item(
        item_id="cap_c_v12_image_0001",
        title="旧版旧色板图",
        added_at="2025-05-02T10:00:00Z",
        rgb=(38, 166, 108),
        palette=["#D9483B"],  # v12 旧算法遗留的错误主色，升级后由后台重算
        schema_version=1,
        status="filed",
        note="旧版主色版本为 0",
        tags=["legacy", "green"],
        folders=[],
        original_filename="legacy-palette.png",
        extra={
            "image_notes": [
                {
                    "id": "mn_c_v12_001",
                    "x": 0.25,
                    "y": 0.75,
                    "text": "旧版自由标注：甲板细节",
                    "created_at": 1730000002000,
                }
            ]
        },
    )
    write_item(fixture, image["added_at"], image, files)
    build_index(fixture, 12, [
        {"item": article, "article_text": plain},
        {"item": image, "article_text": ""},
    ])


def generation_d_v13() -> None:
    fixture = reset("generation_d_v13")
    write_json(fixture / "meta" / "library.json", {
        "schema_version": 1,
        "id": "lib_legacy_d_v13",
        "name": "Legacy Generation D (v13)",
        "folders": [{"id": "fld_d_v13_gallery", "name": "旧实况", "parent": None, "scope": "gallery"}],
        "clip_tags": [],
        "gallery_tags": [],
    })
    live, live_files = png_item(
        item_id="cap_d_v13_live_0001",
        title="旧版实况照片",
        added_at="2025-06-01T11:00:00Z",
        rgb=(37, 99, 235),
        palette=["#2563EB"],
        schema_version=1,
        status="filed",
        note="伴生视频配对",
        tags=["legacy", "live"],
        folders=["fld_d_v13_gallery"],
        original_filename="legacy-live.png",
        extra={"is_live_photo": True, "live_photo_video": "files/live.mov"},
    )
    live_files["live.mov"] = b"FAKE-MOV-LEGACY"
    write_item(fixture, live["added_at"], live, live_files)
    poster = png_1x1((220, 160, 40))
    video = {
        "schema_version": 2,
        "id": "cap_d_v13_video_0001",
        "title": "旧版视频剪藏",
        "note": "旧单槽视频条目",
        "tags": ["legacy", "video"],
        "folders": [],
        "favorite": False,
        "kind": "video",
        "status": "filed",
        "added_at": "2025-06-02T11:00:00Z",
        "original_filename": "legacy.mp4",
        "ext": "mp4",
        "bytes": 4,
        "width": 64,
        "height": 36,
        "sha256": hashlib.sha256(b"\x01\x02\x03\x04").hexdigest(),
        "palette": [],
        "source_url": "https://example.com/video/legacy",
        "platform": "x",
        "duration_ms": 4200,
        "expected_bytes": 1048576,
        "cover": "files/poster.png",
    }
    write_item(fixture, video["added_at"], video, {
        "poster.png": poster,
        "original.mp4": b"\x01\x02\x03\x04",
    })
    build_index(fixture, 13, [
        {"item": live, "article_text": ""},
        {"item": video, "article_text": ""},
    ])


def generation_d_v14() -> None:
    fixture = reset("generation_d_v14")
    write_json(fixture / "meta" / "library.json", {
        "schema_version": 1,
        "id": "lib_legacy_d_v14",
        "name": "Legacy Generation D (v14)",
        "folders": [
            {"id": "fld_d_v14_gallery", "name": "现代图库", "parent": None, "scope": "gallery"},
            {"id": "fld_d_v14_clips", "name": "现代剪藏", "parent": None, "scope": "clips"},
        ],
        "clip_tags": ["现代剪藏标签"],
        "gallery_tags": ["现代图库标签"],
    })
    live, live_files = png_item(
        item_id="cap_d_v14_live_0001",
        title="现代实况照片",
        added_at="2025-07-01T12:00:00Z",
        rgb=(37, 99, 235),
        palette=["#2563EB"],
        schema_version=1,
        status="filed",
        note="当前 schema 实况照片",
        tags=["modern", "live"],
        folders=["fld_d_v14_gallery"],
        original_filename="modern-live.png",
        extra={
            "palette_version": 2,
            "is_live_photo": True,
            "live_photo_video": "files/live.mov",
            "image_notes": [
                {
                    "id": "mn_d_v14_001",
                    "x": 0.4,
                    "y": 0.6,
                    "text": "现代自由标注：镜头边缘",
                    "created_at": 1750000001000,
                }
            ],
        },
    )
    live_files["live.mov"] = b"FAKE-MOV-MODERN"
    write_item(fixture, live["added_at"], live, live_files)
    markdown = "# 现代标注文章\n\n当前格式正文用于快速搜索与幂等验证。\n"
    article, article_files, plain = article_item(
        item_id="cap_d_v14_article_0001",
        title="现代标注文章",
        added_at="2025-07-02T12:00:00Z",
        markdown=markdown,
        status="filed",
        tags=["modern", "article"],
        folders=["fld_d_v14_clips"],
        author="示例作者",
        source_url="https://example.com/notes/current",
        excerpt="当前格式摘要",
        reading_min=2,
        highlights=[
            {
                "id": "hl_d_v14_001",
                "start": 0,
                "end": 4,
                "quote": "现代标注",
                "color": "green",
                "note": "当前格式批注",
                "created_at": 1750000000000,
            }
        ],
    )
    write_item(fixture, article["added_at"], article, article_files)
    build_index(
        fixture,
        14,
        [
            {"item": live, "article_text": ""},
            {"item": article, "article_text": plain},
        ],
        body_done=True,
    )


# ---- 异常边界夹具 ----

def anomaly_meta_missing_version() -> None:
    fixture = reset("anomaly_meta_missing_version")
    write_json(fixture / "meta" / "library.json", {
        "schema_version": 1,
        "id": "lib_anomaly_meta_missing",
        "name": "Anomaly Meta Missing Version",
        "folders": [],
        "clip_tags": [],
        "gallery_tags": [],
    })
    image, files = png_item(
        item_id="cap_anomaly_meta_0001",
        title="缺少版本号的旧索引图",
        added_at="2025-08-01T08:00:00Z",
        rgb=(38, 166, 108),
        palette=["#26A66C"],
        schema_version=1,
        status="filed",
        tags=["anomaly"],
        original_filename="meta-missing.png",
    )
    write_item(fixture, image["added_at"], image, files)
    build_index(fixture, 12, [{"item": image, "article_text": ""}])
    conn = sqlite3.connect(fixture / "meta" / "index.db")
    conn.execute("DELETE FROM meta WHERE key='schema_version'")
    conn.commit()
    conn.close()


def anomaly_meta_corrupt() -> None:
    fixture = reset("anomaly_meta_corrupt")
    write_json(fixture / "meta" / "library.json", {
        "schema_version": 1,
        "id": "lib_anomaly_meta_corrupt",
        "name": "Anomaly Meta Corrupt",
        "folders": [],
        "clip_tags": [],
        "gallery_tags": [],
    })
    image, files = png_item(
        item_id="cap_anomaly_corrupt_0001",
        title="meta 表损坏样本",
        added_at="2025-08-02T08:00:00Z",
        rgb=(217, 72, 59),
        palette=["#D9483B"],
        schema_version=1,
        status="filed",
        tags=["anomaly"],
        original_filename="meta-corrupt.png",
    )
    write_item(fixture, image["added_at"], image, files)
    db = fixture / "meta" / "index.db"
    db.parent.mkdir(parents=True, exist_ok=True)
    conn = sqlite3.connect(db)
    conn.execute("PRAGMA page_size=512")
    conn.execute("CREATE TABLE meta (key TEXT PRIMARY KEY)")  # 缺 value 列
    conn.execute("CREATE TABLE items (id TEXT PRIMARY KEY)")
    conn.commit()
    conn.execute("VACUUM")
    conn.close()


def anomaly_index_zero() -> None:
    fixture = reset("anomaly_index_zero")
    write_json(fixture / "meta" / "library.json", {
        "schema_version": 1,
        "id": "lib_anomaly_index_zero",
        "name": "Anomaly Index Zero Bytes",
        "folders": [],
        "clip_tags": [],
        "gallery_tags": [],
    })
    image, files = png_item(
        item_id="cap_anomaly_zero_0001",
        title="零字节索引恢复图",
        added_at="2025-08-03T08:00:00Z",
        rgb=(37, 99, 235),
        palette=["#2563EB"],
        schema_version=1,
        status="filed",
        tags=["anomaly"],
        original_filename="index-zero.png",
    )
    write_item(fixture, image["added_at"], image, files)
    db = fixture / "meta" / "index.db"
    db.parent.mkdir(parents=True, exist_ok=True)
    db.write_bytes(b"")


def anomaly_index_garbage() -> None:
    fixture = reset("anomaly_index_garbage")
    write_json(fixture / "meta" / "library.json", {
        "schema_version": 1,
        "id": "lib_anomaly_index_garbage",
        "name": "Anomaly Index Garbage",
        "folders": [],
        "clip_tags": [],
        "gallery_tags": [],
    })
    image, files = png_item(
        item_id="cap_anomaly_garbage_0001",
        title="损坏索引保护图",
        added_at="2025-08-04T08:00:00Z",
        rgb=(38, 166, 108),
        palette=["#26A66C"],
        schema_version=1,
        status="filed",
        tags=["anomaly"],
        original_filename="index-garbage.png",
    )
    write_item(fixture, image["added_at"], image, files)
    db = fixture / "meta" / "index.db"
    db.parent.mkdir(parents=True, exist_ok=True)
    db.write_bytes(b"not a sqlite database: legacy corrupt index sample\x00\n" * 4)


def anomaly_future_library_schema() -> None:
    fixture = reset("anomaly_future_library_schema")
    write_json(fixture / "meta" / "library.json", {
        "schema_version": 99,
        "id": "lib_anomaly_future_library",
        "name": "Future Library Schema",
        "folders": [],
        "clip_tags": [],
        "gallery_tags": [],
    })
    image, files = png_item(
        item_id="cap_anomaly_futurelib_0001",
        title="未来资料库版本保护图",
        added_at="2025-08-05T08:00:00Z",
        rgb=(37, 99, 235),
        palette=["#2563EB"],
        schema_version=1,
        status="filed",
        tags=["anomaly"],
        original_filename="future-lib.png",
    )
    write_item(fixture, image["added_at"], image, files)


def anomaly_future_item_schema() -> None:
    fixture = reset("anomaly_future_item_schema")
    write_json(fixture / "meta" / "library.json", {
        "schema_version": 1,
        "id": "lib_anomaly_future_item",
        "name": "Future Item Schema",
        "folders": [],
        "clip_tags": [],
        "gallery_tags": [],
    })
    image, files = png_item(
        item_id="cap_anomaly_futureitem_0001",
        title="未来条目版本保护图",
        added_at="2025-08-06T08:00:00Z",
        rgb=(38, 166, 108),
        palette=["#26A66C"],
        schema_version=99,
        status="filed",
        tags=["anomaly"],
        original_filename="future-item.png",
    )
    write_item(fixture, image["added_at"], image, files)


def main() -> None:
    generation_a_v6()
    generation_b_v9()
    generation_c_v12()
    generation_d_v13()
    generation_d_v14()
    anomaly_meta_missing_version()
    anomaly_meta_corrupt()
    anomaly_index_zero()
    anomaly_index_garbage()
    anomaly_future_library_schema()
    anomaly_future_item_schema()


if __name__ == "__main__":
    main()
