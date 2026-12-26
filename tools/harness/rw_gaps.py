#!/usr/bin/env python3
"""三项补齐能力的无焦点真窗验收（独立阅读窗 / 外部仓库四预设 / AI 对话阅读器）。

只使用隔离临时库与仓库外证据目录：
  - `--self-test`：纯 Python 自测（夹具生成、markdown 渲染、SQLite 译文注入、
    状态断言与命令文件编码），不启动 GUI、不联网；
  - `--generate-fixtures <仓库外目录>`：生成合成 chat 夹具库 + 外部预设目录夹具；
  - `--plan`：打印真机剧本结构、能力与启动边界（不启动 GUI）；
  - `--run`：在 macOS 无焦点（`GPUI_KIT_DRIVER=stdin`，Metal 离屏截图）下启动
    `--features devtools,gpui-driver` 的 `fullfold`，通过驱动真实点击/键盘/滚动、
    设置 `FULLFOLD_DEVTOOLS_STATE/CMD` 并核验状态文件，证据写入 `--out`。
    隔离启动写隔离 settings.json 的 `last` 指向隔离测试库、不设 `FULLFOLD_DEMO_LIB`：
    产品以正常库（非 fake/demo）模式打开，外部仓库四预设才会走真实扫描路径。

Windows/Linux 没有后台免焦点与离屏截图能力，默认拒绝 `--run`；请在隔离 VM /
Sandbox 显式 `--allow-focus-steal` 运行，或只跑 `--self-test/--plan`。

真实站（9 个 AI 对话站点活页）与 Windows verbatim 前缀（反斜杠双问号）不在本脚本能力内：本脚本只用
合成夹具，真站仍需人工/后续真机验证。
"""

from __future__ import annotations

import argparse
import hashlib
import importlib.util
import json
import os
import re
import shutil
import sqlite3
import struct
import subprocess
import sys
import tempfile
import time
import traceback
import unittest
import zlib
from dataclasses import dataclass, field
from pathlib import Path

HARNESS_DIR = Path(__file__).resolve().parent
ROOT = HARNESS_DIR.parents[1]
RUN_PY = HARNESS_DIR / "run.py"

_spec = importlib.util.spec_from_file_location("fullfold_harness_run_for_rw", RUN_PY)
assert _spec is not None and _spec.loader is not None
harness = importlib.util.module_from_spec(_spec)
sys.modules[_spec.name] = harness
_spec.loader.exec_module(harness)

THINKING_SUMMARY = "思考过程 · 点击展开"
ASK_MARKER = "> [!FFASK]\n> "
DEFAULT_OUT_REL = Path("fullfold-ab-20261225") / "rw-gaps"

CHAT_SITES = [
    ("chatgpt", "ChatGPT", "gpt-5", "rust"),
    ("claude", "Claude", "claude-opus-4-5", "python"),
    ("gemini", "Gemini", "gemini-3-pro", "typescript"),
    ("deepseek", "DeepSeek", "deepseek-v4.1", "go"),
    ("doubao", "豆包", "doubao-2.0", "sql"),
    ("kimi", "Kimi", "kimi-k2", "bash"),
    ("grok", "Grok", "grok-4", "javascript"),
    ("perplexity", "Perplexity", "sonar-pro", "cpp"),
    ("qwen", "通义千问", "qwen3-max", "java"),
]

HIGHLIGHT_QUOTE = "合成划词高亮目标：独立窗批注会同步回主窗。"
NOTE_QUOTE = "合成批注目标句：回车保存批注并同步另一窗。"
MAIN_QUOTE = "主窗划词目标句：反向同步到独立阅读窗。"
CITATION_BODY = "合成引用文本：Fullfold 离线夹具，仅用于无焦点验收。"


# ---------------------------------------------------------------------------
# 合成夹具
# ---------------------------------------------------------------------------


def _png(width: int, height: int, rgb: tuple[int, int, int]) -> bytes:
    r, g, b = rgb
    raw = b"".join(b"\x00" + bytes([r, g, b]) * width for _ in range(height))

    def chunk(tag: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", ihdr)
        + chunk(b"IDAT", zlib.compress(raw))
        + chunk(b"IEND", b"")
    )


def render_quote(text: str) -> str:
    out = []
    for line in text.split("\n"):
        stripped = line.lstrip()
        if stripped.startswith(">"):
            stripped = stripped[1:].lstrip()
        else:
            stripped = line
        out.append(("> " + stripped).rstrip())
    return "\n".join(out)


def render_block(block: dict) -> str:
    kind = block.get("kind", "")
    text = block.get("text", "")
    if kind == "paragraph":
        return text.strip()
    if kind == "code":
        lang = block.get("lang") or ""
        return f"```{lang}\n{text.rstrip(chr(10))}\n```"
    if kind == "formula":
        return f"$$\n{text.strip()}\n$$"
    if kind == "table":
        return text.strip()
    if kind == "quote":
        return render_quote(text.strip())
    if kind == "source":
        url = (block.get("url") or "").strip()
        if url:
            title = (block.get("title") or "").strip() or text.strip() or url
            return f"- [{title}]({url})"
        return f"- {text.strip()}"
    if kind == "thinking":
        return f"<details>\n<summary>{THINKING_SUMMARY}</summary>\n\n{text.strip()}\n\n</details>"
    if kind == "image":
        target = (block.get("local_path") or "").strip() or (block.get("url") or "").strip()
        if not target:
            return ""
        image = f"![{block.get('alt') or ''}]({target})"
        prompt = (block.get("prompt") or "").strip()
        if prompt:
            return image + "\n\n" + render_quote(f"生成 Prompt：{prompt}")
        return image
    return ""


def render_round(round_: dict, index: int) -> str:
    parts = [f"## 第 {index + 1} 轮"]
    question = (round_.get("question") or "").strip()
    if question:
        parts.extend(["**我的提问**", question])
    blocks = []
    for block in round_.get("answer", []):
        rendered = render_block(block)
        if rendered.strip():
            blocks.append(rendered)
    if blocks:
        if question:
            parts.append("**AI 回答**")
        parts.append("\n\n".join(blocks))
    return "\n\n".join(parts)


def render_markdown(archive: dict) -> str:
    title = (archive.get("title") or "").strip() or "AI 对话"
    parts = [f"# {title}"]
    if archive.get("scope") == "clip":
        clip = (archive.get("clip") or "").strip()
        if not clip and archive.get("rounds"):
            answers = archive["rounds"][0].get("answer", [])
            clip = (answers[0].get("text") or "") if answers else ""
        if clip.strip():
            parts.append(render_quote(clip.strip()))
        return "\n\n".join(parts)
    for index, round_ in enumerate(archive.get("rounds", [])):
        parts.append(render_round(round_, index))
    return "\n\n".join(parts)


def chat_archive(site: str, label: str, model: str, lang: str, index: int) -> dict:
    second_lang = "python" if lang != "python" else "bash"
    quote_prefix = f"{HIGHLIGHT_QUOTE} {NOTE_QUOTE} {MAIN_QUOTE} " if site == "chatgpt" else ""
    round1_question = f"请解释 {label} 的要点：质能关系 $E=mc^2$ 与离线优先。"
    round2_question = f"继续追问 {label}：如何只读挂载外部目录？"
    image_path = f"files/inline/chat-{site}.png"
    return {
        "platform": site,
        "platform_label": label,
        "model": model,
        "title": f"{label} 对话：离线阅读与公式表格验收",
        "source_url": f"https://example.com/chat/{site}/{index + 1}",
        "scope": "whole",
        "captured_at": "2026-12-25T08:00:00.000Z",
        "updated_at": "2026-12-25T08:05:00.000Z",
        "rounds": [
            {
                "index": 0,
                "question": round1_question,
                "answer": [
                    {"kind": "thinking", "text": f"先分析 {label} 的问题，再给出结构化回答。", "collapsed": True},
                    {
                        "kind": "paragraph",
                        "text": f"{quote_prefix}这是 {label} 的正文说明，含行内公式 $a^2+b^2=c^2$。",
                    },
                    {"kind": "code", "lang": lang, "text": f"// {label} 示例\nanswer()"},
                    {"kind": "formula", "text": r"\int_0^1 x^2\,dx = \frac{1}{3}"},
                    {
                        "kind": "table",
                        "text": f"| 列 | 值 |\n| --- | --- |\n| 站点 | {label} |\n| 模式 | 离线只读 |",
                    },
                    {"kind": "quote", "text": f"合成引用：{label} 的摘要。"},
                    {
                        "kind": "source",
                        "title": f"{label} 官方文档",
                        "url": f"https://example.com/{site}/docs",
                        "text": f"{label} 文档",
                    },
                    {
                        "kind": "image",
                        "alt": f"{label} 示意图",
                        "prompt": f"{label} 生成提示词：离线图库",
                        "local_path": image_path,
                    },
                ],
            },
            {
                "index": 1,
                "question": round2_question,
                "answer": [
                    {"kind": "thinking", "text": f"继续分析 {label} 的第二轮问题。", "collapsed": True},
                    {"kind": "paragraph", "text": "只读挂载不会改动原文件，也不会写入缓存到源目录。"},
                    {"kind": "code", "lang": second_lang, "text": "# second round\nprint('read only')"},
                ],
            },
        ],
    }


def _chat_expected(site: str, label: str, model: str, lang: str, index: int) -> dict:
    second_lang = "python" if lang != "python" else "bash"
    return {
        "platform": site,
        "platform_label": label,
        "model": model,
        "rounds": 2,
        "code_langs": [lang, second_lang],
        "formula_blocks": 1,
        "inline_formula": True,
        "table_blocks": 1,
        "quote_blocks": 1,
        "source_url": f"https://example.com/{site}/docs",
        "alt": f"{label} 示意图",
        "prompt": f"{label} 生成提示词：离线图库",
        "local_path": f"files/inline/chat-{site}.png",
        "source_url_item": f"https://example.com/chat/{site}/{index + 1}",
        "citation": site == "chatgpt",
    }


def chat_item_id(index: int) -> str:
    return f"cap_rwchat{index + 1:02d}"


ARTICLE1_ID = "cap_rwart01"
ARTICLE2_ID = "cap_rwart02"
IMAGE1_ID = "cap_rwimg01"
IMAGE2_ID = "cap_rwimg02"
CHAT_IDS = [chat_item_id(i) for i in range(len(CHAT_SITES))]


def _write_item(library: Path, item_id: str, added_at: str, item: dict, files: dict[str, bytes]) -> None:
    yyyy, yyyy_mm = added_at[:4], added_at[:7]
    root = library / yyyy / yyyy_mm / item_id
    root.mkdir(parents=True, exist_ok=True)
    for rel, data in files.items():
        target = root / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(data)
    (root / "item.json").write_text(
        json.dumps(item, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )


def _article_meta(
    item_id: str,
    title: str,
    added_at: str,
    kind: str,
    source_url: str,
    content: bytes | None = None,
    ext: str = "md",
    width: int = 0,
    height: int = 0,
    original_filename: str = "content.md",
    channel: str = "clips",
) -> dict:
    digest = hashlib.sha256(content or b"").hexdigest()
    return {
        "schema_version": 1,
        "id": item_id,
        "title": title,
        "note": "合成隔离夹具，用于 rw-gaps 无焦点真窗验收。",
        "tags": ["rw-gaps", channel],
        "folders": [],
        "favorite": False,
        "kind": kind,
        "status": "filed",
        "added_at": added_at,
        "original_filename": original_filename,
        "ext": ext,
        "bytes": len(content or b""),
        "width": width,
        "height": height,
        "sha256": digest,
        "palette": ["#3B82F6", "#F59E0B"],
        "palette_version": 2,
        "source_path": None,
        "source_url": source_url,
        "author": "合成作者",
        "published_at": "2026-12-24",
        "excerpt": "合成验收夹具条目。",
        "reading_min": 1,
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
        "rating": 0,
        "sources": [],
        "template": None,
        "is_live_photo": False,
        "live_photo_video": None,
    }


def generate_rw_library(dest: Path) -> dict:
    """生成 9 站 chat 夹具 + 非 chat 回归 + 两张图片（全合成，无真实站点数据）。"""
    dest = Path(dest)
    if dest.exists():
        shutil.rmtree(dest)
    meta = dest / ".fullfold"
    meta.mkdir(parents=True)
    (meta / "library.json").write_text(
        json.dumps(
            {
                "schema_version": 1,
                "revision": 0,
                "id": "lib_rw_gaps_fixture",
                "name": "RW Gaps 合成夹具库",
                "folders": [],
                "clip_tags": ["rw-gaps", "clips"],
                "gallery_tags": ["rw-gaps", "gallery"],
            },
            ensure_ascii=False,
            indent=2,
        )
        + "\n",
        encoding="utf-8",
    )
    items: dict[str, dict] = {}
    for index, (site, label, model, lang) in enumerate(CHAT_SITES):
        item_id = chat_item_id(index)
        archive = chat_archive(site, label, model, lang, index)
        markdown = render_markdown(archive)
        if site == "chatgpt":
            marker = f"# {archive['title']}\n\n"
            assert markdown.startswith(marker)
            markdown = marker + f"> **引用本文**\n> {CITATION_BODY}\n\n" + markdown[len(marker):]
        content = markdown.encode("utf-8")
        image_rel = f"files/inline/chat-{site}.png"
        image_bytes = _png(64, 40, (40 + index * 20, 90 + index * 10, 180 - index * 12))
        added = f"2026-12-25T10:{index:02d}:00.000Z"
        item = _article_meta(
            item_id,
            archive["title"],
            added,
            "article",
            archive["source_url"],
            content=content,
        )
        item["chat"] = archive
        item["inline_images"] = [{"path": image_rel, "width": 64, "height": 40}]
        _write_item(dest, item_id, added, item, {"files/content.md": content, image_rel: image_bytes})
        items[item_id] = {"title": archive["title"], "kind": "article", "chat": True, **archive}

    # 非 chat 文章：普通回归 + 安全态目标
    art1 = "# 非对话回归：普通文章\n\n这是普通剪藏文章，不是 AI 对话。\n\n- 条目一\n- 条目二\n"
    art1_bytes = art1.encode("utf-8")
    added = "2026-12-25T09:10:00.000Z"
    item = _article_meta(ARTICLE1_ID, "非对话回归：普通文章", added, "article", "https://example.com/article/1", content=art1_bytes)
    _write_item(dest, ARTICLE1_ID, added, item, {"files/content.md": art1_bytes})
    items[ARTICLE1_ID] = {"title": item["title"], "kind": "article", "chat": False}

    art2 = "# 安全态目标：回收站与彻底删除\n\n用于验证独立窗在条目被移入回收站和彻底删除后的温和安全态。\n"
    art2_bytes = art2.encode("utf-8")
    added = "2026-12-25T09:20:00.000Z"
    item = _article_meta(ARTICLE2_ID, "安全态目标：回收站与彻底删除", added, "article", "https://example.com/article/2", content=art2_bytes)
    _write_item(dest, ARTICLE2_ID, added, item, {"files/content.md": art2_bytes})
    items[ARTICLE2_ID] = {"title": item["title"], "kind": "article", "chat": False}

    for offset, item_id in enumerate((IMAGE1_ID, IMAGE2_ID)):
        added = f"2026-12-25T09:3{offset}:00.000Z"
        img = _png(96, 64, (60 + offset * 80, 140, 200 - offset * 60))
        item = _article_meta(
            item_id,
            f"合成图库图片 {'AB'[offset]}",
            added,
            "image",
            f"https://example.com/image/{offset + 1}",
            content=img,
            ext="png",
            width=96,
            height=64,
            original_filename="rw-image.png",
            channel="gallery",
        )
        _write_item(dest, item_id, added, item, {"files/original.png": img})
        items[item_id] = {"title": item["title"], "kind": "image", "chat": False}
    return {
        "library": str(dest),
        "chat_ids": CHAT_IDS,
        "article_ids": [ARTICLE1_ID, ARTICLE2_ID],
        "image_ids": [IMAGE1_ID, IMAGE2_ID],
        "items": items,
    }


def _file_tree(root: Path, files: dict[str, bytes]) -> None:
    for rel, data in files.items():
        path = root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)


def _try_symlink(link: Path, target: Path, *, dir: bool = True) -> bool:
    try:
        link.parent.mkdir(parents=True, exist_ok=True)
        if os.name == "nt":
            os.symlink(target, link, target_is_directory=dir)
        else:
            os.symlink(target, link, target_is_directory=dir)
        return True
    except OSError:
        return False


def generate_external_fixtures(root: Path) -> dict:
    """生成四预设目录、坏目录与越界链接夹具；返回各目录与期望值。"""
    root = Path(root)
    if root.exists():
        shutil.rmtree(root)
    img = lambda seed: _png(32, 32, (40 + seed * 23 % 180, 90 + seed * 31 % 120, 200 - seed * 17 % 140))
    info: dict = {"root": str(root), "symlinks": False}

    outside = root / "outside"
    _file_tree(outside, {"escape-dir/leak.png": img(9), "other.png": img(10)})

    logseq = root / "logseq-vault"
    _file_tree(
        logseq,
        {
            "pages/note.md": b"# logseq page\n",
            "journals/2026_12_25.md": b"# journal\n",
            "logseq/config.edn": b"{}\n",
            "decoy-root.png": img(1),
            "assets/bird.png": img(2),
            "assets/nested/leaf.png": img(3),
            "assets/notes.txt": b"not an image\n",
        },
    )
    link_ok = _try_symlink(logseq / "assets" / "escape-link", outside / "escape-dir", dir=True)
    info["symlinks"] = bool(link_ok)

    siyuan = root / "siyuan-workspace"
    _file_tree(
        siyuan,
        {
            "data/assets/sy-a.png": img(4),
            "data/assets/sub/sy-b.png": img(5),
            "data/assets/readme.txt": b"not an image\n",
            "data/storage/leaked.png": img(6),
            "data/tmp/tmp.png": img(7),
        },
    )

    screenshots = root / "screenshots"
    _file_tree(screenshots, {"shot-a.png": img(11), "shot-b.png": img(12), "note.txt": b"note\n"})

    tg_saved = root / "tg-saved"
    _file_tree(tg_saved, {"tg-a.png": img(13), "tg-b.png": img(14)})

    tg_client = root / "tg-client"
    _file_tree(tg_client, {"tdata/tdata-image.png": img(15), "cache.png": img(16)})

    empty = root / "empty-dir"
    empty.mkdir(parents=True)

    logseq_no_assets = root / "logseq-no-assets"
    _file_tree(logseq_no_assets, {"pages/a.md": b"# no assets\n", "journals/b.md": b"# b\n"})

    logseq_bad = root / "logseq-escape-vault"
    _file_tree(logseq_bad, {"pages/a.md": b"# escape vault\n"})
    link_escape = _try_symlink(logseq_bad / "assets", outside / "escape-dir", dir=True)
    info["symlinks"] = info["symlinks"] or bool(link_escape)

    siyuan_bad = root / "siyuan-bad"
    _file_tree(siyuan_bad, {"data/conf/conf.json": b"{}\n", "data/storage/x.png": img(17)})

    legacy = root / "legacy-folder"
    _file_tree(legacy, {"legacy.png": img(18), "readme.txt": b"legacy\n"})

    alias_link = root / "logseq-assets-alias"
    if info["symlinks"]:
        _try_symlink(alias_link, logseq / "assets", dir=True)

    info.update(
        {
            "outside": str(outside),
            "logseq_vault": str(logseq),
            "logseq_assets": str(logseq / "assets"),
            "siyuan_workspace": str(siyuan),
            "siyuan_data": str(siyuan / "data"),
            "siyuan_assets": str(siyuan / "data" / "assets"),
            "siyuan_storage": str(siyuan / "data" / "storage"),
            "screenshots": str(screenshots),
            "tg_saved": str(tg_saved),
            "tg_client": str(tg_client),
            "empty_dir": str(empty),
            "logseq_no_assets": str(logseq_no_assets),
            "logseq_escape_vault": str(logseq_bad),
            "siyuan_bad": str(siyuan_bad),
            "legacy_folder": str(legacy),
            "alias_link": str(alias_link),
            "expected": {
                "logseq": 2,
                "siyuan": 2,
                "screenshots": 2,
                "telegram": 2,
                "legacy": 1,
                "logseq_skipped_links": 1 if link_ok else 0,
            },
        }
    )
    return info


def tree_digest(root: Path) -> list[dict]:
    """只读源目录指纹：类型、模式、大小、mtime、文件 sha256（不改任何文件）。"""
    root = Path(root)
    entries: list[dict] = []

    def walk(path: Path) -> None:
        for entry in sorted(os.scandir(path), key=lambda e: e.name):
            rel = str(Path(entry.path).relative_to(root)).replace(os.sep, "/")
            st = entry.stat(follow_symlinks=False)
            if entry.is_symlink():
                try:
                    target = os.readlink(entry.path)
                except OSError:
                    target = ""
                entries.append({"rel": rel, "kind": "symlink", "target": target})
            elif entry.is_dir(follow_symlinks=False):
                entries.append({"rel": rel, "kind": "dir", "mode": st.st_mode & 0o7777})
                walk(Path(entry.path))
            else:
                rows = Path(entry.path).read_bytes()
                entries.append(
                    {
                        "rel": rel,
                        "kind": "file",
                        "mode": st.st_mode & 0o7777,
                        "size": st.st_size,
                        "mtime_ns": st.st_mtime_ns,
                        "sha256": hashlib.sha256(rows).hexdigest(),
                    }
                )

    walk(root)
    return entries


# ---------------------------------------------------------------------------
# 译文缓存注入（合成 SQLite 行，不联网）
# ---------------------------------------------------------------------------


def inject_translation_rows(db_path: Path, tr_state: dict, prefix: str = "[合译] ") -> int:
    """按阅读器状态里的缓存键向隔离库 .fullfold/index.db 写入合成译文行。"""
    clip_id = tr_state.get("clip_id")
    content_hash = tr_state.get("content_hash")
    target_lang = tr_state.get("target_lang")
    engine_key = tr_state.get("engine_key")
    blocks = tr_state.get("blocks") or []
    if not clip_id or not content_hash or not target_lang or engine_key is None:
        raise RuntimeError(f"翻译状态缺少缓存键：{tr_state!r}")
    rows = []
    for block in blocks:
        text = (block.get("text") or "").strip()
        if not block.get("translatable") or not text:
            continue
        rows.append(
            (
                clip_id,
                content_hash,
                target_lang,
                engine_key,
                "block",
                block["id"],
                block.get("source_hash") or hashlib.sha256(block["text"].encode("utf-8")).hexdigest(),
                block["text"],
                prefix + block["text"].replace("\n", " ")[:120],
                int(time.time() * 1000),
            )
        )
    if not rows:
        raise RuntimeError("阅读器没有可翻译的文本块，无法注入译文缓存")
    conn = sqlite3.connect(str(db_path), timeout=5.0)
    try:
        conn.execute("PRAGMA busy_timeout=5000")
        exists = conn.execute(
            "SELECT name FROM sqlite_master WHERE type='table' AND name='translations'"
        ).fetchone()
        if not exists:
            raise RuntimeError(f"索引库缺少 translations 表：{db_path}")
        conn.executemany(
            """INSERT INTO translations
               (clip_id, content_hash, target_lang, engine_key, item_kind, item_id,
                source_hash, source_text, translated_text, updated_at)
               VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
               ON CONFLICT(clip_id, content_hash, target_lang, engine_key, item_kind, item_id)
               DO UPDATE SET source_hash=excluded.source_hash,
                             source_text=excluded.source_text,
                             translated_text=excluded.translated_text,
                             updated_at=excluded.updated_at""",
            rows,
        )
        conn.commit()
    finally:
        conn.close()
    return len(rows)


def count_translation_rows(db_path: Path, tr_state: dict) -> int:
    conn = sqlite3.connect(str(db_path), timeout=5.0)
    try:
        row = conn.execute(
            "SELECT COUNT(*) FROM translations WHERE clip_id=? AND content_hash=? AND target_lang=? AND engine_key=?",
            (
                tr_state.get("clip_id"),
                tr_state.get("content_hash"),
                tr_state.get("target_lang"),
                tr_state.get("engine_key"),
            ),
        ).fetchone()
        return int(row[0]) if row else 0
    finally:
        conn.close()


# ---------------------------------------------------------------------------
# 状态/命令工具（纯函数部分供 self-test 覆盖）
# ---------------------------------------------------------------------------


def popout_state_path(base: Path, clip_id: str) -> Path:
    stem = base.stem or "state"
    safe = "".join(ch if ch.isascii() and (ch.isalnum() or ch in "-_") else "_" for ch in clip_id)
    return base.with_name(f"{stem}.popout-{safe}.json")


def command_file_text(seq: int, key: str, value: str) -> str:
    return f"seq={seq};{key}={value}"


def rect_center(rect: object) -> tuple[float, float] | None:
    if not isinstance(rect, list) or len(rect) != 4:
        return None
    try:
        x, y, w, h = (float(v) for v in rect)
    except (TypeError, ValueError):
        return None
    if w <= 0 or h <= 0:
        return None
    return (x + w / 2.0, y + h / 2.0)


def driver_token(value: str) -> str:
    return harness.encode_driver_token(value)


def saved_size_matches(state: dict, expected: tuple[float, float], tol: float = 2.0) -> bool:
    """独立窗状态里的 `saved_size` 是否已落盘到目标尺寸（容差像素）。

    产品按两帧语义写盘：`last_size` 连续两帧一致后才写 `saved_size`，因此等待
    恢复/缩放必须直接看 `saved_size`，不能拿 `last_size` 或「saved_size 是列表」代替。
    """
    self_state = (state.get("reader_popout") or {}).get("self") or {}
    saved = self_state.get("saved_size")
    if not isinstance(saved, list) or len(saved) != 2:
        return False
    try:
        return all(abs(float(v) - float(e)) <= tol for v, e in zip(saved, expected))
    except (TypeError, ValueError):
        return False


def expected_chat_check(actual: dict, expected: dict) -> list[str]:
    """返回不满足项的简短描述；空列表表示结构完整。"""
    problems: list[str] = []
    for key in ("platform", "platform_label", "model"):
        if actual.get(key) != expected[key]:
            problems.append(f"{key}={actual.get(key)!r} != {expected[key]!r}")
    if (actual.get("source_url") or "") != expected["source_url_item"]:
        problems.append("source_url 不一致")
    blocks = actual.get("blocks") or {}
    for key in ("rounds", "formula_blocks", "table_blocks", "quote_blocks"):
        if blocks.get(key) != expected[key]:
            problems.append(f"blocks.{key}={blocks.get(key)!r} != {expected[key]!r}")
    if blocks.get("inline_formula") is not True:
        problems.append("blocks.inline_formula 非 true")
    langs = blocks.get("code_langs") or []
    if sorted(langs) != sorted(expected["code_langs"]):
        problems.append(f"code_langs={langs!r} != {expected['code_langs']!r}")
    sources = blocks.get("source_links") or []
    if not any((s.get("url") or "") == expected["source_url"] for s in sources):
        problems.append("blocks.source_links 缺来源链接")
    images = blocks.get("images") or []
    if not any(
        (img.get("alt") or "") == expected["alt"]
        and (img.get("prompt") or "") == expected["prompt"]
        and (img.get("local_path") or "") == expected["local_path"]
        for img in images
    ):
        problems.append("blocks.images 缺 alt/prompt/local_path")
    ask = actual.get("ask_surface") or {}
    if not ask.get("enabled") or (ask.get("markers") or 0) < expected["rounds"]:
        problems.append(f"ask_surface={ask!r}")
    if (ask.get("plan_rewrites") or 0) <= 0:
        problems.append("ask_surface.plan_rewrites=0")
    thinking = actual.get("thinking") or {}
    if (thinking.get("rendered") or 0) < 1 or thinking.get("all_folded") is not True:
        problems.append(f"thinking={thinking!r}")
    if actual.get("thinking_summary") != THINKING_SUMMARY:
        problems.append("thinking_summary 不一致")
    details = actual.get("details") or []
    if not any(d.get("folded") is True for d in details):
        problems.append("details 未记录默认折叠块")
    return problems


# ---------------------------------------------------------------------------
# 报告与真机会话
# ---------------------------------------------------------------------------


class CheckAbort(Exception):
    pass


@dataclass
class Report:
    out_dir: Path
    checks: list[dict] = field(default_factory=list)
    meta: dict = field(default_factory=dict)
    screenshots: list[dict] = field(default_factory=list)
    artifacts: list[str] = field(default_factory=list)

    def add(self, cid: str, desc: str, status: str, detail: str = "") -> None:
        row = {"id": cid, "desc": desc, "status": status, "detail": detail}
        self.checks.append(row)
        mark = {"pass": "PASS", "fail": "FAIL", "skip": "SKIP"}[status]
        suffix = f" — {detail}" if detail else ""
        print(f"[{mark}] {cid}: {desc}{suffix}", flush=True)

    def check(self, cond: bool, cid: str, desc: str, detail: str = "") -> bool:
        self.add(cid, desc, "pass" if cond else "fail", "" if cond else detail)
        return bool(cond)

    def must(self, cond: bool, cid: str, desc: str, detail: str = "") -> None:
        if not self.check(cond, cid, desc, detail):
            raise CheckAbort(cid)

    def skip(self, cid: str, desc: str, reason: str) -> None:
        self.add(cid, desc, "skip", reason)

    def phase(self, name: str, fn) -> None:
        print(f"\n=== phase {name} ===", flush=True)
        try:
            fn()
        except CheckAbort:
            pass
        except Exception as exc:  # noqa: BLE001 - 需要把阶段异常写入报告
            tb = traceback.format_exc(limit=4)
            self.add(f"{name}.error", f"阶段 {name} 异常", "fail", f"{exc}\n{tb}")

    def summary(self) -> dict:
        counts = {"pass": 0, "fail": 0, "skip": 0}
        for row in self.checks:
            counts[row["status"]] = counts.get(row["status"], 0) + 1
        return {"counts": counts, "total": len(self.checks)}


class Session:
    def __init__(self, dp, proc_env: dict, work: Path, out: Path, state_path: Path, cmd_path: Path, report: Report):
        self.dp = dp
        self.env = proc_env
        self.work = work
        self.out = out
        self.state_path = state_path
        self.cmd_path = cmd_path
        self.report = report
        self.seq = 0
        self.target_id = 0
        self.main_id = 0
        self.main_clip_id = ""
        self._last_state: dict = {}
        self._last_states: dict[Path, dict] = {}

    # -- low level driver -------------------------------------------------
    def send(self, command: str, timeout: float = 20.0, allow_fail: bool = False) -> dict:
        reply, logs, error = self.dp.send(command, timeout)
        if error is not None:
            raise RuntimeError(f"driver 无应答：{command} -> {error}; logs={logs[-3:]}")
        if reply is None:
            raise RuntimeError(f"driver 应答为空：{command}")
        if reply.get("ok") is not True and not allow_fail:
            raise RuntimeError(f"driver 失败：{command} -> {json.dumps(reply, ensure_ascii=False)}")
        return reply

    def target(self, window_id: int) -> None:
        if self.target_id != window_id:
            self.send(f"target {window_id}")
            self.target_id = window_id

    def windows(self) -> list[dict]:
        reply = self.send("windows")
        return list(reply.get("windows") or [])

    def shot(self, name: str, window_id: int | None = None) -> Path | None:
        if window_id is not None:
            self.target(window_id)
        shots_dir = self.out / "shots"
        shots_dir.mkdir(parents=True, exist_ok=True)
        name = name if name.endswith(".png") else name + ".png"
        path = shots_dir / name
        try:
            self.send(harness.screenshot_command(self.out / "shots", name), timeout=30.0)
        except Exception as exc:  # noqa: BLE001
            self.report.screenshots.append({"name": name, "ok": False, "error": str(exc)})
            self.report.add(f"shot.{Path(name).stem}", f"截图 {name}", "fail", str(exc))
            return None
        ok = path.is_file() and path.stat().st_size > 0
        self.report.screenshots.append({"name": name, "ok": ok, "bytes": path.stat().st_size if path.exists() else 0})
        self.report.add(f"shot.{Path(name).stem}", f"截图 {name}", "pass" if ok else "fail", "" if ok else "文件缺失")
        return path if ok else None

    def click_rect(self, rect: object, window_id: int, label: str = "") -> None:
        center = rect_center(rect)
        if center is None:
            raise RuntimeError(f"矩形无效（{label}）：{rect!r}")
        self.target(window_id)
        x, y = center
        self.send(f"click {x:.2f} {y:.2f}")

    def click_named(self, state: dict, key: str, window_id: int) -> None:
        named = state.get("named_rects") or {}
        self.click_rect(named.get(key), window_id, key)

    def type_text(self, text: str) -> None:
        self.send("type " + text.replace("\n", " "))

    def key(self, key: str) -> None:
        self.send(f"key {key}")

    def wait(self, ms: int) -> None:
        time.sleep(ms / 1000.0)

    # -- state ------------------------------------------------------------
    @staticmethod
    def _read_json(path: Path) -> dict | None:
        try:
            return json.loads(path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError):
            return None

    def state(self, path: Path | None = None) -> dict:
        path = path or self.state_path
        data = self._read_json(path)
        if data is not None:
            self._last_states[path] = data
        return self._last_states.get(path, {})

    def pump_frame(self, count: int = 1) -> None:
        """无焦点会话推进渲染帧：首帧偶发不推进、两帧尺寸落盘都需要主动泵帧。"""
        command = "frame" if count <= 1 else f"frame {count}"
        try:
            self.send(command, timeout=8.0, allow_fail=True)
        except Exception:  # noqa: BLE001 - 帧泵只作推进，失败不掩盖主等待错误
            pass

    def wait_state(
        self,
        pred,
        desc: str = "",
        timeout: float = 15.0,
        path: Path | None = None,
        pump: bool = False,
    ) -> dict:
        path = path or self.state_path
        deadline = time.monotonic() + timeout
        last: dict = {}
        while time.monotonic() < deadline:
            data = self._read_json(path)
            if data is not None:
                last = data
                self._last_states[path] = data
                if pred(data):
                    return data
            if self.dp.proc.poll() is not None:
                raise RuntimeError(
                    f"等待状态时进程已退出（exit={self.dp.proc.returncode}）：{desc}; "
                    f"last={json.dumps(last, ensure_ascii=False)[:600]}"
                )
            if pump:
                self.pump_frame()
            time.sleep(0.08)
        raise RuntimeError(
            f"等待状态超时（{timeout:.0f}s）：{desc}; path={path}; "
            f"last={json.dumps(last, ensure_ascii=False)[:900]}"
        )

    def popout_path(self, clip_id: str) -> Path:
        return popout_state_path(self.state_path, clip_id)

    def wait_popout(
        self,
        clip_id: str,
        pred,
        desc: str = "",
        timeout: float = 15.0,
        pump: bool = False,
    ) -> dict:
        return self.wait_state(
            pred,
            desc or f"popout {clip_id}",
            timeout,
            self.popout_path(clip_id),
            pump=pump,
        )

    def cmd(self, key: str, value: str, wait=None, desc: str = "", timeout: float = 15.0, allow_error: bool = False) -> dict:
        self.seq += 1
        seq = self.seq
        self.cmd_path.parent.mkdir(parents=True, exist_ok=True)
        tmp = self.cmd_path.with_suffix(".tmp")
        tmp.write_text(command_file_text(seq, key, value), encoding="utf-8")
        os.replace(tmp, self.cmd_path)
        ack = self.wait_state(
            lambda s: isinstance(s.get("dev_seq"), int) and s["dev_seq"] >= seq,
            desc=desc or f"命令 {key}={value[:60]}",
            timeout=timeout,
        )
        err = ack.get("dev_action_error")
        if err and not allow_error:
            raise RuntimeError(f"命令失败：{key}={value[:120]} -> dev_action_error={err}")
        if wait is not None:
            ack = self.wait_state(wait, desc=desc or f"命令结果 {key}={value[:60]}", timeout=timeout)
        return ack

    def save_state_snapshot(self, name: str, state: dict) -> str:
        snap_dir = self.out / "states"
        snap_dir.mkdir(parents=True, exist_ok=True)
        path = snap_dir / f"{name}.json"
        path.write_text(json.dumps(state, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        rel = str(path.relative_to(self.out))
        if rel not in self.report.artifacts:
            self.report.artifacts.append(rel)
        return rel


# ---------------------------------------------------------------------------
# 真机验收流程
# ---------------------------------------------------------------------------


def _details_entry(state: dict, key: str | None = None, folded: bool | None = None) -> dict | None:
    chat = state.get("reader_chat") or {}
    for entry in chat.get("details") or []:
        if key is not None and entry.get("key") != key:
            continue
        if folded is not None and entry.get("folded") is not folded:
            continue
        if rect_center(entry.get("rect")) is None:
            continue
        return entry
    return None


def _repo_by_id(state: dict, repo_id: str) -> dict | None:
    for repo in (state.get("quiet_gallery") or {}).get("repos") or []:
        if repo.get("id") == repo_id:
            return repo
    return None


def _repo_by_name(state: dict, name: str) -> dict | None:
    for repo in (state.get("quiet_gallery") or {}).get("repos") or []:
        if repo.get("name") == name:
            return repo
    return None


def app_version() -> str:
    """读取工作区版本号，写入隔离 settings 的 `last_seen_version` 避免升级亮点卡遮挡首帧。"""
    try:
        text = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    except OSError:
        return ""
    match = re.search(r'(?m)^version\s*=\s*"([^"]+)"', text)
    return match.group(1) if match else ""


def isolated_settings_paths(work: Path) -> list[Path]:
    """隔离 HOME/APPDATA 下各平台、开发/正式两种身份的 settings.json 路径。"""
    home, appdata = work / "home", work / "appdata"
    paths: list[Path] = []
    for app_dir in ("fullfold-dev", "fullfold"):
        paths.append(appdata / app_dir / "settings.json")
        paths.append(home / "Library" / "Application Support" / app_dir / "settings.json")
        paths.append(home / ".config" / app_dir / "settings.json")
    return paths


def write_isolated_settings(work: Path, library: Path) -> list[Path]:
    """让应用以正常（非 demo/is_fake）库模式打开隔离测试库。

    产品把 `FULLFOLD_DEMO_LIB` 视为演示态并跳过外部仓库真扫描；验收外部四预设必须走
    正常库启动路径：仅靠隔离 settings.json 的 `last` 指向隔离库，不设置 demo/fake 环境变量。
    """
    payload = {
        "last": str(library),
        "recent": [str(library)],
        "space": "clips",
        "last_seen_version": app_version(),
    }
    text = json.dumps(payload, ensure_ascii=False, indent=2) + "\n"
    paths = isolated_settings_paths(work)
    for path in paths:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
    return paths


def run_live(args: argparse.Namespace) -> int:
    caps = harness.platform_capabilities()
    guard = harness.launch_guard(sys.platform, args.allow_focus_steal)
    if guard:
        print(f"错误：{guard}", file=sys.stderr)
        return 2
    binary = harness.find_binary(Path(args.binary).resolve() if args.binary else None)
    out_dir = Path(args.out).resolve() if args.out else (Path(tempfile.gettempdir()) / DEFAULT_OUT_REL)
    out_dir.mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix="fullfold-rw-gaps-work-"))
    report = Report(out_dir)
    report.meta = {
        "platform": sys.platform,
        "capabilities": caps,
        "binary": str(binary),
        "work_dir": str(work),
        "started_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "note": "全部数据为合成夹具；隔离 HOME/APPDATA/LOCALAPPDATA/TMP，settings 指向隔离库（非 demo 模式，外部仓库真扫描），不联网。",
    }
    library = work / "library"
    fixture = generate_rw_library(library)
    ext_root = work / "external"
    ext = generate_external_fixtures(ext_root)
    digest_before = tree_digest(ext_root)
    state_path = work / "state.json"
    cmd_path = work / "cmd.txt"
    devtools_spec = f"space=clips;open={CHAT_IDS[0]};state={state_path};state_delay_ms=600"
    env = harness.isolated_env(
        work, library, devtools=devtools_spec, driver_size="1080x800", demo_library=False
    )
    settings_paths = write_isolated_settings(work, library)
    env["FULLFOLD_DEVTOOLS_STATE"] = str(state_path)
    env["FULLFOLD_DEVTOOLS_CMD"] = str(cmd_path)
    harness.assert_isolated_env(env, work, require_demo_library=False)
    report.meta["isolated_settings"] = [str(p) for p in settings_paths]
    report.meta["library_mode"] = "real"

    dp = None
    session: Session | None = None
    exit_code = 0
    try:
        dp = harness.DriverProcess([str(binary)], env, cwd=work)
        session = Session(dp, env, work, out_dir, state_path, cmd_path, report)
        main_state = session.wait_state(
            lambda s: str(s.get("phase")) in ("settled", "live") and s.get("opened") == CHAT_IDS[0],
            "主窗首帧 + 合成 chat 首篇就绪",
            timeout=25.0,
            pump=True,
        )
        main_windows = session.windows()
        if not main_windows:
            raise RuntimeError("driver windows 为空，主窗未创建")
        session.main_id = int(main_windows[0]["id"])
        session.target_id = session.main_id
        session.target(session.main_id)
        session.main_clip_id = CHAT_IDS[0]
        report.meta["main_window_id"] = session.main_id

        def phase_startup() -> None:
            state = session.wait_state(
                lambda s: str(s.get("phase")) == "settled" and s.get("opened") == CHAT_IDS[0],
                "settled 主状态",
            )
            report.must(state.get("space") == "clips", "startup.space", "启动进入剪藏空间", str(state.get("space")))
            report.must(state.get("opened") == CHAT_IDS[0], "startup.opened", "打开合成 chat 首篇", str(state.get("opened")))
            report.must(state.get("total") == 11, "startup.count", "剪藏空间加载 11 条（9 chat + 2 普通文章）", str(state.get("total")))
            report.must(state.get("window", {}).get("kind") == "main", "startup.window_kind", "主状态 current.kind=main", str(state.get("window")))
            report.must(bool(state.get("reader_popout", {}).get("window_id") or state.get("window", {}).get("window_id")), "startup.window_id", "状态报告真实窗口 id", "")
            pop = state.get("reader_popout") or {}
            report.must(pop.get("count") == 0, "startup.popout_zero", "初始无独立窗", str(pop.get("count")))
            chat = state.get("reader_chat") or {}
            report.must(chat.get("present") is True and chat.get("platform") == "chatgpt", "startup.chat", "首篇识别为 ChatGPT 对话", str(chat.get("platform")))
            session.save_state_snapshot("startup", state)

        report.phase("startup", phase_startup)

        def phase_chat_sites() -> None:
            for i, (site, label, model, lang) in enumerate(CHAT_SITES):
                item_id = chat_item_id(i)
                expected = _chat_expected(site, label, model, lang, i)
                if item_id != CHAT_IDS[0]:
                    session.cmd("open", item_id, wait=lambda s, i=item_id: s.get("opened") == i, desc=f"打开 chat {site}")
                state = session.wait_state(
                    lambda s, site=site: (s.get("reader_chat") or {}).get("present") is True
                    and (s.get("reader_chat") or {}).get("platform") == site,
                    f"chat 状态 {site}",
                )
                actual = state.get("reader_chat") or {}
                problems = expected_chat_check(actual, expected)
                report.must(not problems, f"chat.{site}.structure", f"{label} 9 站结构探针完整", "; ".join(problems))
                report.must(actual.get("ask_surface", {}).get("enabled") is True, f"chat.{site}.ask", f"{label} 提问块面启用", "")
                if i == 0:
                    session.shot("chat-light", session.main_id)
                    session.cmd("theme", "dark", wait=lambda s: s.get("theme") == "dark")
                    dark = session.wait_state(lambda s: s.get("theme") == "dark", "dark 主题")
                    session.shot("chat-dark", session.main_id)
                    session.cmd("theme", "light", wait=lambda s: s.get("theme") == "light")
                    session.wait_state(lambda s: s.get("theme") == "light", "light 主题")
                    session.save_state_snapshot("chat-first", dark)
            # 非 chat 回归
            session.cmd("open", ARTICLE1_ID, wait=lambda s: s.get("opened") == ARTICLE1_ID)
            state = session.wait_state(
                lambda s: s.get("opened") == ARTICLE1_ID and (s.get("reader_chat") or {}).get("non_chat") is True,
                "非 chat 回归识别",
            )
            chat = state.get("reader_chat") or {}
            report.must(chat.get("present") is False and chat.get("non_chat") is True, "chat.non_chat", "普通文章不识别为对话", str(chat))
            session.shot("non-chat-article", session.main_id)
            session.cmd("open", CHAT_IDS[0], wait=lambda s: s.get("opened") == CHAT_IDS[0])
            session.wait_state(
                lambda s: s.get("opened") == CHAT_IDS[0] and (s.get("reader_chat") or {}).get("platform") == "chatgpt",
                "回到 chat 首篇",
            )

        report.phase("chat-sites", phase_chat_sites)

        def phase_details_copy() -> None:
            state = session.wait_state(
                lambda s: s.get("opened") == CHAT_IDS[0] and _details_entry(s) is not None,
                "首个可点击的思考折叠块矩形",
            )
            entry = _details_entry(state, folded=True)
            report.must(entry is not None, "chat.details.default_folded", "思考折叠块默认折叠且带真实矩形", json.dumps((state.get("reader_chat") or {}).get("details"), ensure_ascii=False))
            assert entry is not None
            key = entry["key"]
            rect = entry["rect"]
            session.click_rect(rect, session.main_id, "details header")
            session.wait_state(
                lambda s: _details_entry(s, key=key, folded=False) is not None,
                "点击思考摘要展开",
            )
            report.add("chat.details.click", "点击思考摘要展开", "pass")
            session.key("space")
            session.wait_state(
                lambda s: _details_entry(s, key=key, folded=True) is not None,
                "Space 折叠思考块",
            )
            report.add("chat.details.space", "Space 折叠思考块", "pass")
            session.key("enter")
            session.wait_state(
                lambda s: _details_entry(s, key=key, folded=False) is not None,
                "Enter 展开思考块",
            )
            report.add("chat.details.enter", "Enter 展开思考块", "pass")
            entry2 = _details_entry(session.state(), key=key)
            assert entry2 is not None
            session.click_rect(entry2["rect"], session.main_id, "details header")
            session.wait_state(
                lambda s: _details_entry(s, key=key, folded=True) is not None,
                "再次点击折叠回默认态",
            )
            report.add("chat.details.click_fold", "再次点击折叠回默认态", "pass")
            session.shot("chat-expanded", session.main_id)

            # 文末「复制引用」真实点击（主状态记录剪贴板回读结果）
            state = session.wait_state(
                lambda s: (s.get("named_rects") or {}).get("reader-cite-copy") is not None,
                "引用复制按钮真实矩形",
            )
            session.click_named(state, "reader-cite-copy", session.main_id)
            copied = session.wait_state(
                lambda s: (s.get("reader_citation_copy") or {}).get("attempted") is True,
                "点击复制引用后探针记录",
            )
            probe = copied.get("reader_citation_copy") or {}
            report.must(probe.get("attempted") is True and (probe.get("body_chars") or 0) > 0, "chat.citation.click", "真实点击复制引用按钮触发", str(probe))
            report.must(probe.get("feedback") in ("copied", "failed"), "chat.citation.feedback", "复制引用反馈已记录", str(probe))
            report.add(
                "chat.citation.clipboard",
                "剪贴板回读成功（无焦点会话下）" if probe.get("succeeded") else "剪贴板回读失败（已记录）",
                "pass" if probe.get("succeeded") else "skip",
                "" if probe.get("succeeded") else str(probe),
            )

            # 阅读器更多菜单：复制给 Agent / 导出入口（真实点击）
            session.cmd("popup", "reader_more", wait=lambda s: (s.get("named_rects") or {}).get("pop:reader:popout") is not None)
            state = session.state()
            report.must((state.get("named_rects") or {}).get("pop:reader:export") is not None, "chat.more.export_rect", "更多菜单导出入口可见", "")
            report.must((state.get("named_rects") or {}).get("pop:reader:copy-ai") is not None, "chat.more.copy_ai_rect", "更多菜单复制给 Agent 入口可见", "")
            session.shot("reader-more-menu", session.main_id)
            session.click_named(state, "pop:reader:copy-ai", session.main_id)
            toast_state = session.wait_state(
                lambda s: "已复制" in ((s.get("notices_detail") or {}).get("toast") or ""),
                "复制给 Agent 的顶部 Toast",
            )
            report.must("已复制" in ((toast_state.get("notices_detail") or {}).get("toast") or ""), "chat.copy_ai", "复制给 Agent 产生已复制提示", str((toast_state.get("notices_detail") or {}).get("toast")))
            session.cmd("popup", "reader_more", wait=lambda s: (s.get("named_rects") or {}).get("pop:reader:export") is not None)
            state = session.state()
            session.click_named(state, "pop:reader:export", session.main_id)
            exported = session.wait_state(lambda s: s.get("export_open") is True, "导出弹窗打开")
            report.must(exported.get("export_open") is True, "chat.export.open", "更多菜单导出入口打开导出弹窗", "")
            session.shot("export-dialog", session.main_id)
            session.key("escape")
            closed = session.wait_state(lambda s: s.get("export_open") is False, "Esc 关闭导出弹窗")
            report.must(closed.get("export_open") is False, "chat.export.close", "Esc 关闭导出弹窗", "")

        report.phase("details-copy", phase_details_copy)

        # ---- 打开独立阅读窗（真实阅读器更多菜单行） ----
        def open_chat_popout_via_menu() -> int:
            pop_path = session.popout_path(CHAT_IDS[0])
            if pop_path.exists():
                pop_path.unlink()
            session.target(session.main_id)
            session.cmd("popup", "reader_more", wait=lambda s: (s.get("named_rects") or {}).get("pop:reader:popout") is not None)
            state = session.state()
            session.click_named(state, "pop:reader:popout", session.main_id)
            main = session.wait_state(
                lambda s: (s.get("reader_popout") or {}).get("count") == 1
                and any((w.get("window_id") or 0) > 0 for w in (s.get("reader_popout") or {}).get("windows") or []),
                "主状态出现独立阅读窗",
                timeout=20.0,
            )
            entry = (main.get("reader_popout") or {}).get("windows", [{}])[0]
            pop_id = int(entry.get("window_id") or 0)
            if pop_id <= 0:
                raise RuntimeError(f"独立窗窗口 id 无效：{entry!r}")
            pop = session.wait_popout(
                CHAT_IDS[0],
                lambda p: p.get("reader_popout", {}).get("self", {}).get("clip_id") == CHAT_IDS[0]
                and p.get("reader_popout", {}).get("self", {}).get("clip_ready") is True
                and rect_center((p.get("named_rects") or {}).get("popout:pin")) is not None,
                "独立窗状态文件首帧",
                timeout=20.0,
            )
            report.must(pop.get("reader_popout", {}).get("count") == 1, "popout.open.count", "独立窗状态 count=1", "")
            report.must(pop.get("reader_popout", {}).get("current", {}).get("kind") == "popout", "popout.open.current_kind", "独立窗 current.kind=popout", "")
            report.must(pop.get("window", {}).get("window_id") == pop_id, "popout.open.window_id", "独立窗状态报告真实窗口 id", f"{pop.get('window')} vs {pop_id}")
            report.must(pop.get("reader_popout", {}).get("self", {}).get("title") == fixture["items"][CHAT_IDS[0]]["title"], "popout.open.title", "独立窗标题来自真实条目", str(pop.get("reader_popout", {}).get("self", {}).get("title")))
            report.must((pop.get("reader_chat") or {}).get("platform") == "chatgpt", "popout.open.chat", "独立窗复用对话探针", str((pop.get("reader_chat") or {}).get("platform")))
            self_rects = pop.get("named_rects") or {}
            for key in ("popout:pin", "popout:more", "popout:close"):
                report.must(rect_center(self_rects.get(key)) is not None, f"popout.open.rect.{key}", f"独立窗顶栏 {key} 有真实矩形", str(self_rects.get(key)))
            report.must(pop.get("reader_popout", {}).get("self", {}).get("pinned") is False, "popout.open.unpinned", "新开独立窗未置顶", "")
            report.must(pop.get("reader_popout", {}).get("self", {}).get("has_url") is not False, "popout.open.url", "独立窗保留来源链接", "")
            session.save_state_snapshot("popout-open-main", main)
            session.save_state_snapshot("popout-open-self", pop)
            session.shot("popout-open", pop_id)
            session.main_id = int((main.get("window") or {}).get("window_id") or session.main_id)
            return pop_id

        pop_chat_id = 0
        try:
            pop_chat_id = open_chat_popout_via_menu()
            report.add("popout.open.menu_click", "真实更多菜单点击打开独立阅读窗", "pass")
        except Exception as exc:  # noqa: BLE001
            report.add("popout.open.menu_click", "真实更多菜单点击打开独立阅读窗", "fail", str(exc))

        # 若上面失败但进程仍活着，后续阶段会继续尝试独立窗；避免 None。
        if pop_chat_id == 0:
            try:
                main = session.wait_state(lambda s: (s.get("reader_popout") or {}).get("count") == 1, "回退探测独立窗", timeout=3.0)
                pop_chat_id = int((main.get("reader_popout") or {}).get("windows", [{}])[0].get("window_id") or 0)
            except Exception:  # noqa: BLE001
                pop_chat_id = 0

        def phase_multiwindow() -> None:
            report.must(pop_chat_id > 0, "multi.precondition", "独立窗已存在", "真实菜单打开失败")
            pop_chat = session.wait_popout(CHAT_IDS[0], lambda p: p.get("window", {}).get("window_id") == pop_chat_id, "chat 独立窗状态")
            # 第二窗：走真实拖出松手状态机（driver 1.0.0 拒绝视口外坐标）
            focus_before = (session.state().get("reader_popout") or {}).get("focus_requests") or 0
            session.cmd("popout", f"drag_open:{ARTICLE1_ID}", wait=lambda s: (s.get("reader_popout") or {}).get("count") == 2)
            main2 = session.wait_state(lambda s: (s.get("reader_popout") or {}).get("count") == 2, "双独立窗")
            windows = (main2.get("reader_popout") or {}).get("windows") or []
            keys = sorted(w.get("key") for w in windows)
            ids = sorted(w.get("clip_id") for w in windows)
            report.must(ids == sorted([CHAT_IDS[0], ARTICLE1_ID]), "multi.two_ids", "双独立窗分别对应两篇条目", str(ids))
            report.must(len({w.get("window_id") for w in windows}) == 2, "multi.two_windows", "双独立窗窗口 id 互异", str([w.get("window_id") for w in windows]))
            art_entry = next((w for w in windows if w.get("clip_id") == ARTICLE1_ID), None)
            report.must(art_entry is not None, "multi.artifact_entry", "第二窗在主状态登记", str(windows))
            assert art_entry is not None
            art_window_id = int(art_entry["window_id"])
            pop_art = session.wait_popout(
                ARTICLE1_ID,
                lambda p: p.get("reader_popout", {}).get("self", {}).get("clip_id") == ARTICLE1_ID
                and p.get("reader_popout", {}).get("self", {}).get("clip_ready") is True,
                "第二独立窗状态",
                timeout=20.0,
            )
            report.must(pop_art.get("window", {}).get("window_id") == art_window_id, "multi.second_window_id", "第二窗独立状态窗口 id 对应", "")
            report.must((pop_art.get("reader_chat") or {}).get("non_chat") is True, "multi.second_non_chat", "第二窗非对话文章探针", "")
            pop_art = session.wait_popout(
                ARTICLE1_ID,
                lambda p: rect_center((p.get("named_rects") or {}).get("popout:close")) is not None,
                "第二窗关闭按钮矩形",
            )
            session.save_state_snapshot("popout-two-windows", main2)
            session.shot("popout-second", art_window_id)

            # 去重唤前：同篇再开不新增窗口，focus_requests 增一并记录 key
            session.cmd("popout", f"open:{CHAT_IDS[0]}", wait=lambda s: ((s.get("reader_popout") or {}).get("focus_requests") or 0) > focus_before)
            dedup = session.wait_state(
                lambda s: ((s.get("reader_popout") or {}).get("focus_requests") or 0) > focus_before,
                "同篇去重唤前计数",
            )
            pop = dedup.get("reader_popout") or {}
            report.must(pop.get("count") == 2, "multi.dedup.count", "同篇再开不新增窗口", str(pop.get("count")))
            report.must(pop.get("last_focus_key") == f"clip:{CHAT_IDS[0]}", "multi.dedup.key", "唤前 key 指向当前条目的独立窗", str(pop.get("last_focus_key")))

            # 通过第二窗自己的关闭按钮真实点击
            pop_art_now = session.state(session.popout_path(ARTICLE1_ID))
            session.click_named(pop_art_now, "popout:close", art_window_id)
            main1 = session.wait_state(lambda s: (s.get("reader_popout") or {}).get("count") == 1, "关闭第二窗后剩 1 窗")
            report.must((main1.get("reader_popout") or {}).get("count") == 1, "multi.close_second", "真实关闭按钮关闭第二窗", "")
            driver_win_ids = {int(w["id"]) for w in session.windows()}
            report.must(art_window_id not in driver_win_ids and pop_chat_id in driver_win_ids, "multi.close_second.driver", "驱动窗口列表第二窗已消失、首窗仍在", str(sorted(driver_win_ids)))

            # 窗口尺寸与置顶/菜单/主题（在 chat 独立窗上）
            pop = session.wait_popout(
                CHAT_IDS[0],
                lambda p: rect_center((p.get("named_rects") or {}).get("popout:pin")) is not None,
                "独立窗顶栏矩形刷新",
            )
            session.click_named(pop, "popout:pin", pop_chat_id)
            session.wait_state(
                lambda s: s.get("reader_popout", {}).get("self", {}).get("pinned") is True,
                "独立窗置顶",
                path=session.popout_path(CHAT_IDS[0]),
            )
            pinned_main = session.wait_state(
                lambda s: any(w.get("clip_id") == CHAT_IDS[0] and w.get("pinned") is True for w in (s.get("reader_popout") or {}).get("windows") or []),
                "主状态同步置顶",
            )
            report.must(pinned_main.get("reader_popout", {}).get("windows") is not None, "popout.pin", "真实点击置顶后主/独立窗状态均为 pinned", "")
            session.shot("popout-pinned", pop_chat_id)

            pop = session.state(session.popout_path(CHAT_IDS[0]))
            session.click_named(pop, "popout:more", pop_chat_id)
            menu_state = session.wait_popout(CHAT_IDS[0], lambda p: p.get("reader_popout", {}).get("self", {}).get("menu_open") is True, "独立窗菜单打开")
            named = menu_state.get("named_rects") or {}
            report.must(rect_center(named.get("pop:popout:locate")) is not None, "popout.menu.locate", "菜单「在主窗口中定位」有真实矩形", str(named.get("pop:popout:locate")))
            report.must(rect_center(named.get("pop:popout:origin")) is not None, "popout.menu.origin", "菜单「在浏览器打开原网页」有真实矩形", str(named.get("pop:popout:origin")))
            session.shot("popout-menu", pop_chat_id)
            session.target(pop_chat_id)
            session.key("escape")
            session.wait_popout(CHAT_IDS[0], lambda p: p.get("reader_popout", {}).get("self", {}).get("menu_open") is False, "Esc 关闭独立窗菜单")
            report.add("popout.menu.escape", "Esc 只关闭独立窗菜单", "pass")

            # 再次打开菜单并点击「在主窗口中定位」
            pop = session.state(session.popout_path(CHAT_IDS[0]))
            session.click_named(pop, "popout:more", pop_chat_id)
            menu_state = session.wait_popout(CHAT_IDS[0], lambda p: p.get("reader_popout", {}).get("self", {}).get("menu_open") is True, "再次打开独立窗菜单")
            session.click_named(menu_state, "pop:popout:locate", pop_chat_id)
            located = session.wait_state(lambda s: s.get("opened") == CHAT_IDS[0], "在主窗口定位条目")
            report.must(located.get("opened") == CHAT_IDS[0], "popout.menu.locate", "点击在主窗口定位后主窗打开同一条目", str(located.get("opened")))
            session.wait_popout(CHAT_IDS[0], lambda p: p.get("reader_popout", {}).get("self", {}).get("menu_open") is False, "定位后独立窗菜单关闭")

            # 主题：主窗切深色后观察已开独立窗是否实时跟随（若未跟随仅记录，不误判产品行为）
            session.target(session.main_id)
            session.cmd("theme", "dark", wait=lambda s: s.get("theme") == "dark")
            session.wait_state(lambda s: s.get("theme") == "dark", "主窗切深色")
            session.wait(700)
            deadline_live = time.monotonic() + 2.0
            live = {}
            live_theme = None
            while time.monotonic() < deadline_live:
                live = session.state(session.popout_path(CHAT_IDS[0]))
                live_theme = ((live.get("reader_popout") or {}).get("self") or {}).get("theme") or live.get("theme")
                if live_theme == "dark":
                    break
                time.sleep(0.15)
            report.must(live_theme == "dark", "popout.theme.live_follow", "已开独立窗实时跟随主窗主题", f"已开独立窗保持 {live_theme!r}")
            session.shot("popout-before-theme-change", pop_chat_id)
            session.target(session.main_id)
            session.cmd("theme", "light", wait=lambda s: s.get("theme") == "light")
            session.wait_state(lambda s: s.get("theme") == "light", "主窗恢复浅色")

            # 尺寸：先放大/改 640×540，再窄窗 430×520
            session.target(pop_chat_id)
            session.send("resize 640 540")
            # 产品两帧语义：last_size 连续两帧一致才写 saved_size；这里直接等 saved_size
            # 落到 640×540，并主动泵帧推进无焦点会话的两帧落盘，不误判产品行为。
            sized = session.wait_popout(
                CHAT_IDS[0],
                lambda p: saved_size_matches(p, (640.0, 540.0)),
                "独立窗 640×540 尺寸记忆",
                pump=True,
            )
            saved = sized["reader_popout"]["self"]["saved_size"]
            report.must(abs(saved[0] - 640) <= 2 and abs(saved[1] - 540) <= 2, "popout.resize.640", "真实 resize 后独立窗记录尺寸 640×540", str(saved))
            session.shot("popout-640x540", pop_chat_id)
            session.target(pop_chat_id)
            session.send("resize 430 520")
            narrow = session.wait_popout(
                CHAT_IDS[0],
                lambda p: (p.get("reader_popout", {}).get("self", {}).get("saved_size") or [0, 0])[0] <= 430,
                "独立窗窄窗 430×520",
                pump=True,
            )
            narrow_saved = narrow["reader_popout"]["self"]["saved_size"]
            report.must(430 <= narrow_saved[0] <= 432 and 518 <= narrow_saved[1] <= 522, "popout.resize.430", "独立窗窄窗尺寸记忆 430×520", str(narrow_saved))
            report.must(bool(narrow.get("reader_chat", {}).get("present")), "popout.resize.narrow_render", "窄窗下正文仍渲染", "")
            session.shot("popout-narrow", pop_chat_id)
            session.target(pop_chat_id)
            session.send("resize 760 720")
            session.wait_popout(
                CHAT_IDS[0],
                lambda p: saved_size_matches(p, (760.0, 720.0)),
                "独立窗恢复到 760×720",
                pump=True,
            )
            # 切回主窗环境

        report.phase("multiwindow", phase_multiwindow)

        def phase_sync() -> None:
            report.must(pop_chat_id > 0, "sync.precondition", "独立窗存在", "")
            # 1) 独立窗划词高亮 → 主窗同步
            pop = session.wait_popout(CHAT_IDS[0], lambda p: (p.get("reader_annotation") or {}).get("count", 0) == 0, "独立窗初始无标注")
            session.cmd("popout", f"select:{HIGHLIGHT_QUOTE}", wait=lambda s: True)
            sel = session.wait_popout(
                CHAT_IDS[0],
                lambda p: ((p.get("reader_annotation") or {}).get("pending_sel") or {}).get("quote") == HIGHLIGHT_QUOTE
                and (p.get("reader_annotation") or {}).get("toolbar_visible") is True
                and rect_center((p.get("named_rects") or {}).get("anno:color:blue")) is not None,
                "独立窗划词选区与工具条矩形",
            )
            report.must(sel.get("reader_annotation", {}).get("toolbar_visible") is True, "sync.popout.selection", "独立窗划词工具条可见", "")
            report.must(rect_center((sel.get("named_rects") or {}).get("anno:color:blue")) is not None, "sync.popout.toolbar_rects", "划词工具条颜色点有真实矩形", str((sel.get("named_rects") or {}).get("anno:color:blue")))
            session.click_named(sel, "anno:color:blue", pop_chat_id)
            pop_hl = session.wait_popout(
                CHAT_IDS[0],
                lambda p: any(h.get("quote") == HIGHLIGHT_QUOTE and h.get("color") == "blue" for h in (p.get("reader_annotation") or {}).get("highlights") or []),
                "独立窗高亮落库",
            )
            session.wait_state(
                lambda s: any(h.get("quote") == HIGHLIGHT_QUOTE and h.get("color") == "blue" for h in (s.get("reader_annotation") or {}).get("highlights") or []),
                "主窗收到独立窗高亮同步",
            )
            report.must(True, "sync.popout_to_main.highlight", "独立窗真实点击高亮并同步回主窗", "")
            hl_item = next(h for h in pop_hl["reader_annotation"]["highlights"] if h.get("quote") == HIGHLIGHT_QUOTE)
            session.shot("popout-highlight", pop_chat_id)

            # 2) 独立窗划词写批注（点击批注按钮 → 输入 → 回车保存）→ 主窗同步
            session.cmd("popout", f"select:{NOTE_QUOTE}", wait=lambda s: True)
            sel2 = session.wait_popout(
                CHAT_IDS[0],
                lambda p: ((p.get("reader_annotation") or {}).get("pending_sel") or {}).get("quote") == NOTE_QUOTE
                and rect_center((p.get("named_rects") or {}).get("anno:note")) is not None,
                "独立窗第二个选区与批注按钮",
            )
            session.click_named(sel2, "anno:note", pop_chat_id)
            editing = session.wait_popout(
                CHAT_IDS[0],
                lambda p: bool((p.get("reader_annotation") or {}).get("note_editing")),
                "批注输入框进入编辑态",
            )
            note_text = "合成批注：独立窗输入同步回主窗"
            session.target(pop_chat_id)
            session.type_text(note_text)
            session.key("enter")
            pop_note = session.wait_popout(
                CHAT_IDS[0],
                lambda p: any(h.get("quote") == NOTE_QUOTE and note_text in (h.get("note") or "") for h in (p.get("reader_annotation") or {}).get("highlights") or [])
                and not (p.get("reader_annotation") or {}).get("note_editing"),
                "独立窗批注保存",
            )
            main_note = session.wait_state(
                lambda s: any(h.get("quote") == NOTE_QUOTE and note_text in (h.get("note") or "") for h in (s.get("reader_annotation") or {}).get("highlights") or []),
                "主窗收到独立窗批注同步",
            )
            report.must(True, "sync.popout_to_main.note", "独立窗真实输入并回车保存批注，同步回主窗", "")
            session.shot("popout-note", pop_chat_id)

            # 3) 主窗划词高亮 → 独立窗同步
            session.target(session.main_id)
            session.cmd("select", MAIN_QUOTE, wait=lambda s: ((s.get("reader_annotation") or {}).get("pending_sel") or {}).get("quote") == MAIN_QUOTE)
            session.wait_state(
                lambda s: ((s.get("reader_annotation") or {}).get("pending_sel") or {}).get("quote") == MAIN_QUOTE
                and (s.get("reader_annotation") or {}).get("toolbar_visible") is True
                and rect_center((s.get("named_rects") or {}).get("anno:color:pink")) is not None,
                "主窗划词工具条矩形",
            )
            main_sel = session.state()
            session.click_named(main_sel, "anno:color:pink", session.main_id)
            session.wait_state(
                lambda s: any(h.get("quote") == MAIN_QUOTE and h.get("color") == "pink" for h in (s.get("reader_annotation") or {}).get("highlights") or []),
                "主窗高亮落库",
            )
            session.wait_popout(
                CHAT_IDS[0],
                lambda p: any(h.get("quote") == MAIN_QUOTE and h.get("color") == "pink" for h in (p.get("reader_annotation") or {}).get("highlights") or []),
                "独立窗收到主窗高亮同步",
            )
            report.must(True, "sync.main_to_popout.highlight", "主窗真实点击高亮并同步到独立窗", "")
            session.save_state_snapshot("sync-main", session.state())
            session.save_state_snapshot("sync-popout", session.state(session.popout_path(CHAT_IDS[0])))

            # 4) 翻译缓存注入 + 主窗 reload → 独立窗缓存同步 → 真实菜单/模式点击
            main_tr = (session.state().get("reader_translation") or {})
            pop_tr = (session.state(session.popout_path(CHAT_IDS[0])).get("reader_translation") or {})
            report.must(main_tr.get("clip_id") == CHAT_IDS[0] and pop_tr.get("clip_id") == CHAT_IDS[0], "translate.key.clip", "两窗翻译状态均指向当前对话", f"{main_tr.get('clip_id')} / {pop_tr.get('clip_id')}")
            report.must(bool(main_tr.get("content_hash")) and bool(main_tr.get("target_lang")) and main_tr.get("engine_key") is not None, "translate.key.fields", "翻译状态暴露缓存键", json.dumps({k: main_tr.get(k) for k in ('content_hash', 'target_lang', 'engine_key')}, ensure_ascii=False))
            session.wait_popout(CHAT_IDS[0], lambda p: (p.get("reader_translation") or {}).get("status", {}).get("kind") not in ("loading_cache", "translating"), "独立窗翻译初始加载完成")
            session.wait_state(lambda s: (s.get("reader_translation") or {}).get("status", {}).get("kind") not in ("loading_cache", "translating"), "主窗翻译初始加载完成")
            db_path = library / ".fullfold" / "index.db"
            report.must(db_path.is_file(), "translate.cache.db", "隔离库 SQLite 索引存在", str(db_path))
            injected = inject_translation_rows(db_path, main_tr)
            report.must(injected > 0 and count_translation_rows(db_path, main_tr) == injected, "translate.cache.inject", "合成译文行写入 translations 表", f"rows={injected}")
            session.target(session.main_id)
            session.cmd("translation", "reload", wait=lambda s: (s.get("reader_translation") or {}).get("translations_count", 0) >= injected)
            main_loaded = session.wait_state(
                lambda s: (s.get("reader_translation") or {}).get("has_translations") is True
                and (s.get("reader_translation") or {}).get("translations_count", 0) >= injected,
                "主窗本地译文缓存命中",
            )
            report.must((main_loaded.get("reader_translation") or {}).get("has_translations") is True, "translate.reload.main", "主窗 reload 命中本地译文缓存", str((main_loaded.get("reader_translation") or {}).get("translations_count")))
            pop_loaded = session.wait_popout(
                CHAT_IDS[0],
                lambda p: (p.get("reader_translation") or {}).get("translations_count", 0) >= injected
                and (p.get("reader_translation") or {}).get("has_translations") is True,
                "独立窗收到翻译缓存同步",
                timeout=20.0,
            )
            report.must((pop_loaded.get("reader_translation") or {}).get("translations_count", 0) >= injected, "translate.sync.popout", "主窗 reload 后独立窗自动同步译文", str((pop_loaded.get("reader_translation") or {}).get("translations_count")))

            # 主窗真实点击 rp:translate 打开菜单 → 点击「双语」模式
            main_now = session.wait_state(
                lambda s: rect_center((((s.get("rects") or {}).get("reader_tools") or {}).get("rp:translate"))) is not None,
                "主窗翻译入口矩形",
            )
            tool_rect = ((main_now.get("rects") or {}).get("reader_tools") or {}).get("rp:translate")
            report.must(rect_center(tool_rect) is not None, "translate.entry.main_rect", "主窗翻译入口有真实矩形", str(tool_rect))
            session.click_rect(tool_rect, session.main_id, "rp:translate main")
            menu = session.wait_state(
                lambda s: (s.get("reader_translation") or {}).get("menu_open") is True
                and rect_center((s.get("named_rects") or {}).get("rp:tr:mode:bi")) is not None,
                "主窗翻译菜单打开",
            )
            report.must((menu.get("reader_translation") or {}).get("menu_open") is True, "translate.menu.main", "真实点击翻译入口展开菜单", "")
            named = menu.get("named_rects") or {}
            for key in ("rp:tr:mode:orig", "rp:tr:mode:bi", "rp:tr:mode:only", "rp:tr:eng:free"):
                report.must(rect_center(named.get(key)) is not None, f"translate.menu.rect.{key}", f"翻译菜单 {key} 有真实矩形", str(named.get(key)))
            session.shot("translate-menu-main", session.main_id)
            session.click_named(menu, "rp:tr:mode:bi", session.main_id)
            bilingual = session.wait_state(
                lambda s: (s.get("reader_translation") or {}).get("mode") == "bilingual"
                and (s.get("reader_translation") or {}).get("menu_open") is False,
                "主窗切双语",
            )
            report.must((bilingual.get("reader_translation") or {}).get("mode") == "bilingual", "translate.mode.bilingual", "真实点击双语模式并关闭菜单", str((bilingual.get("reader_translation") or {}).get("mode")))
            session.shot("translate-bilingual-main", session.main_id)

            # 独立窗真实点击翻译入口 / 模式
            pop_now = session.wait_popout(
                CHAT_IDS[0],
                lambda p: rect_center((((p.get("rects") or {}).get("reader_tools") or {}).get("rp:translate"))) is not None,
                "独立窗翻译入口矩形",
            )
            pop_tool = ((pop_now.get("rects") or {}).get("reader_tools") or {}).get("rp:translate")
            report.must(rect_center(pop_tool) is not None, "translate.entry.popout_rect", "独立窗翻译入口有真实矩形", str(pop_tool))
            session.click_rect(pop_tool, pop_chat_id, "rp:translate popout")
            pop_menu = session.wait_popout(
                CHAT_IDS[0],
                lambda p: (p.get("reader_translation") or {}).get("menu_open") is True
                and rect_center((p.get("named_rects") or {}).get("rp:tr:mode:bi")) is not None,
                "独立窗翻译菜单打开",
            )
            report.must((pop_menu.get("reader_translation") or {}).get("menu_open") is True, "translate.menu.popout", "独立窗真实点击翻译入口展开菜单", "")
            session.shot("translate-menu-popout", pop_chat_id)
            session.click_named(pop_menu, "rp:tr:mode:bi", pop_chat_id)
            pop_bilingual = session.wait_popout(
                CHAT_IDS[0],
                lambda p: (p.get("reader_translation") or {}).get("mode") == "bilingual"
                and (p.get("reader_translation") or {}).get("menu_open") is False,
                "独立窗切双语",
            )
            report.must((pop_bilingual.get("reader_translation") or {}).get("mode") == "bilingual", "translate.mode.popout", "独立窗真实点击双语模式并关闭菜单", "")
            session.save_state_snapshot("translate-popout", pop_bilingual)

        report.phase("sync", phase_sync)

        def phase_safe_state() -> None:
            # art2 独立窗安全态：trash → restore → trash → purge → close
            session.cmd("popout", f"open:{ARTICLE2_ID}", wait=lambda s: (s.get("reader_popout") or {}).get("count") == 2)
            main = session.wait_state(lambda s: (s.get("reader_popout") or {}).get("count") == 2, "安全态独立窗打开")
            art2_entry = next(w for w in main["reader_popout"]["windows"] if w.get("clip_id") == ARTICLE2_ID)
            art2_window = int(art2_entry["window_id"])
            session.wait_popout(ARTICLE2_ID, lambda p: p.get("reader_popout", {}).get("self", {}).get("clip_ready") is True, "安全态独立窗状态")

            session.cmd("popout", f"trash:{ARTICLE2_ID}")
            trashed = session.wait_popout(
                ARTICLE2_ID,
                lambda p: p.get("reader_popout", {}).get("self", {}).get("safe_state") == "trashed"
                and rect_center((p.get("named_rects") or {}).get("popout:safe:restore")) is not None
                and rect_center((p.get("named_rects") or {}).get("popout:safe:close")) is not None,
                "独立窗进入 trashed 安全态",
                timeout=20.0,
            )
            report.must(trashed["reader_popout"]["self"].get("safe_state") == "trashed", "safe.trash.state", "条目移入回收站后独立窗进入 trashed 安全态", "")
            report.must(trashed["reader_popout"]["self"].get("safe_actions", {}).get("restore") is True, "safe.trash.restore_action", "trashed 态提供恢复按钮", str(trashed["reader_popout"]["self"].get("safe_actions")))
            report.must(rect_center((trashed.get("named_rects") or {}).get("popout:safe:restore")) is not None, "safe.trash.restore_rect", "安全态恢复按钮有真实矩形", str((trashed.get("named_rects") or {}).get("popout:safe:restore")))
            report.must(rect_center((trashed.get("named_rects") or {}).get("popout:safe:close")) is not None, "safe.trash.close_rect", "安全态关闭按钮有真实矩形", "")
            session.save_state_snapshot("safe-trashed", trashed)
            session.shot("popout-trashed", art2_window)

            session.click_named(trashed, "popout:safe:restore", art2_window)
            restored = session.wait_popout(
                ARTICLE2_ID,
                lambda p: p.get("reader_popout", {}).get("self", {}).get("safe_state") == "alive"
                and p.get("reader_popout", {}).get("self", {}).get("clip_ready") is True,
                "点击恢复后安全态回到 alive",
                timeout=20.0,
            )
            report.must(restored["reader_popout"]["self"].get("safe_state") == "alive", "safe.restore.state", "真实点击恢复到图库后独立窗回到 alive", "")
            session.shot("popout-restored", art2_window)
            session.wait_state(lambda s: s.get("total") == 11, "恢复后主列表回到 11 条")

            session.cmd("popout", f"trash:{ARTICLE2_ID}")
            session.wait_popout(ARTICLE2_ID, lambda p: p.get("reader_popout", {}).get("self", {}).get("safe_state") == "trashed", "再次移入回收站")
            session.wait_state(lambda s: s.get("total") == 10, "再次移入回收站后主列表剩 10 条")
            session.cmd("popout", f"purge:{ARTICLE2_ID}", wait=lambda s: True)
            session.cmd("dialog", "confirm", wait=lambda s: True)
            purged = session.wait_popout(
                ARTICLE2_ID,
                lambda p: p.get("reader_popout", {}).get("self", {}).get("safe_state") == "purged"
                and rect_center((p.get("named_rects") or {}).get("popout:safe:close")) is not None,
                "彻底删除后独立窗进入 purged 安全态",
                timeout=20.0,
            )
            report.must(purged["reader_popout"]["self"].get("safe_state") == "purged", "safe.purge.state", "彻底删除后独立窗进入 purged 安全态", "")
            report.must(purged["reader_popout"]["self"].get("safe_actions", {}).get("restore") is False, "safe.purge.no_restore", "purged 态不提供恢复按钮", str(purged["reader_popout"]["self"].get("safe_actions")))
            report.must(rect_center((purged.get("named_rects") or {}).get("popout:safe:close")) is not None, "safe.purge.close_rect", "purged 态关闭按钮有真实矩形", "")
            session.save_state_snapshot("safe-purged", purged)
            session.shot("popout-purged", art2_window)

            session.click_named(purged, "popout:safe:close", art2_window)
            after = session.wait_state(lambda s: (s.get("reader_popout") or {}).get("count") == 1, "关闭 purged 独立窗")
            report.must((after.get("reader_popout") or {}).get("count") == 1, "safe.close", "真实点击关闭 purged 独立窗后仅剩 chat 窗", "")
            report.must(after.get("opened") == CHAT_IDS[0] or (after.get("reader_chat") or {}).get("present") is True, "safe.main_regression", "主窗仍停留在可读条目且状态正常", str(after.get("opened")))

        report.phase("safe-state", phase_safe_state)

        def phase_drag_compare_and_main() -> None:
            # 窗内真实拖拽（driver drag）：不应开新独立窗、不改 focus_requests
            before = session.state()
            count_before = (before.get("reader_popout") or {}).get("count")
            focus_before = (before.get("reader_popout") or {}).get("focus_requests") or 0
            card = ((before.get("rects") or {}).get("clip_card_first") or before.get("named_rects", {}).get("clip_card_first"))
            if rect_center(card) is not None:
                x, y = rect_center(card)
                session.target(session.main_id)
                session.send(f"drag {x:.2f} {y:.2f} to {min(x + 60.0, x + 60.0):.2f} {max(y + 24.0, 24.0):.2f} steps=6 duration=240")
                session.wait(400)
                after = session.state()
                report.must((after.get("reader_popout") or {}).get("count") == count_before, "drag.inside.no_window", "窗内真实拖拽不误开独立窗", f"{count_before} -> {(after.get('reader_popout') or {}).get('count')}")
                report.must(((after.get("reader_popout") or {}).get("focus_requests") or 0) == focus_before, "drag.inside.no_focus", "窗内拖拽不改唤前计数", "")
            else:
                report.skip("drag.inside.no_window", "窗内真实拖拽不误开独立窗", "当前布局未暴露 clip_card_first 矩形")

            # 图片对照窗拖出：devtools 真实松手状态机（driver 拒绝视口外坐标）
            session.cmd("space", "gallery", wait=lambda s: s.get("space") == "gallery")
            session.wait_state(lambda s: s.get("space") == "gallery" and s.get("total") == 2, "切图库空间并加载 2 张图片")
            session.cmd("popout", f"drag_image:{IMAGE1_ID}", wait=lambda s: bool(s.get("compare_windows")), desc="图片对照窗拖出")
            compare_state = session.wait_state(lambda s: bool(s.get("compare_windows")), "compare_windows 非空")
            report.must(bool(compare_state.get("compare_windows")), "drag.image.compare_window", "图片拖出状态机打开独立对照窗", str(compare_state.get("compare_windows")))
            report.must((compare_state.get("reader_popout") or {}).get("count") == count_before, "drag.image.no_reader_window", "图片拖出不误开阅读窗", str((compare_state.get("reader_popout") or {}).get("count")))
            session.save_state_snapshot("drag-image-compare", compare_state)
            session.cmd("compare", "close", wait=lambda s: not s.get("compare_windows"))
            session.wait_state(lambda s: not s.get("compare_windows"), "关闭对照窗")

            # 主窗回归：切回剪藏，聊天仍能展开/标注；关闭 chat 独立窗后主窗可继续打开
            session.cmd("space", "clips", wait=lambda s: s.get("space") == "clips")
            session.wait_state(lambda s: s.get("space") == "clips" and s.get("total") == 10, "切回剪藏空间并加载剩余 10 条（安全态目标已彻底删除）")
            session.cmd("open", CHAT_IDS[0], wait=lambda s: s.get("opened") == CHAT_IDS[0])
            session.cmd("select", MAIN_QUOTE, wait=lambda s: ((s.get("reader_annotation") or {}).get("pending_sel") or {}).get("quote") == MAIN_QUOTE)
            session.cmd("selection_clear", "1", wait=lambda s: not (s.get("reader_annotation") or {}).get("pending_sel"))
            report.add("main.regression.interact", "关闭独立窗流程后主窗仍可划词/清选区", "pass")
            session.target(session.main_id)
            session.cmd("popout", "close_all", wait=lambda s: (s.get("reader_popout") or {}).get("count") == 0)
            closed = session.wait_state(lambda s: (s.get("reader_popout") or {}).get("count") == 0, "关闭全部独立窗")
            report.must((closed.get("reader_popout") or {}).get("count") == 0, "main.close_all", "关闭全部独立窗后 count=0", "")
            report.must(closed.get("window", {}).get("kind") == "main", "main.window_after_close", "主窗 current.kind 仍为 main", str(closed.get("window")))
            session.save_state_snapshot("main-after-popouts", closed)
            session.shot("main-after-popouts", session.main_id)

        report.phase("drag-compare-main", phase_drag_compare_and_main)

        def phase_theme_reopen() -> None:
            # 主窗主题持久化后新开独立窗应加载为深色；再关窗恢复浅色。
            session.target(session.main_id)
            session.cmd("theme", "dark", wait=lambda s: s.get("theme") == "dark")
            session.wait_state(lambda s: s.get("theme") == "dark", "主窗深色（新开独立窗用）")
            session.cmd("popup", "reader_more", wait=lambda s: rect_center((s.get("named_rects") or {}).get("pop:reader:popout")) is not None)
            menu_state = session.state()
            session.click_named(menu_state, "pop:reader:popout", session.main_id)
            main_dark = session.wait_state(
                lambda s: (s.get("reader_popout") or {}).get("count") == 1,
                "深色下新开 chat 独立窗",
                timeout=20.0,
            )
            entry = next(w for w in main_dark["reader_popout"]["windows"] if w.get("clip_id") == CHAT_IDS[0])
            dark_window = int(entry["window_id"])
            pop_dark = session.wait_popout(
                CHAT_IDS[0],
                lambda p: p.get("window", {}).get("window_id") == dark_window
                and (((p.get("reader_popout") or {}).get("self") or {}).get("theme") or p.get("theme")) == "dark"
                and p.get("reader_popout", {}).get("self", {}).get("clip_ready") is True
                and rect_center((p.get("named_rects") or {}).get("popout:close")) is not None,
                "新开独立窗加载深色主题",
                timeout=20.0,
            )
            report.must((((pop_dark.get("reader_popout") or {}).get("self") or {}).get("theme") or pop_dark.get("theme")) == "dark", "popout.theme.dark_reopen", "主窗保存深色后新开独立窗为深色主题", str(pop_dark.get("theme")))
            report.must(any(h.get("quote") == HIGHLIGHT_QUOTE for h in (pop_dark.get("reader_annotation") or {}).get("highlights") or []), "popout.theme.dark_reopen.data", "重开独立窗仍带此前同步的高亮", "")
            session.save_state_snapshot("popout-dark-reopen", pop_dark)
            session.shot("popout-dark-reopen", dark_window)
            session.click_named(pop_dark, "popout:close", dark_window)
            session.wait_state(lambda s: (s.get("reader_popout") or {}).get("count") == 0, "关闭深色独立窗")
            session.target(session.main_id)
            session.cmd("theme", "light", wait=lambda s: s.get("theme") == "light")
            session.wait_state(lambda s: s.get("theme") == "light", "主窗恢复浅色")
            session.shot("main-light-final", session.main_id)
            report.add("popout.theme.light_restored", "独立窗关闭后主窗恢复浅色", "pass")

        report.phase("theme-reopen", phase_theme_reopen)

        def phase_external() -> None:
            session.target(session.main_id)
            session.cmd("space", "gallery", wait=lambda s: s.get("space") == "gallery")
            session.wait_state(lambda s: s.get("space") == "gallery" and s.get("total") == 2, "外部仓库验收进入图库空间")

            # 1) 真实 + 菜单打开挂载弹窗 → 420px / 护栏 / 只读声明 / 浅深 / 窄窗
            session.wait_state(lambda s: rect_center((s.get("rects") or {}).get("sidebar_external_add")) is not None, "侧栏外部仓库 + 按钮矩形")
            session.cmd("ext_menu", "open", wait=lambda s: rect_center((s.get("named_rects") or {}).get("ext_add:folder")) is not None)
            menu_state = session.state()
            report.must(rect_center((menu_state.get("named_rects") or {}).get("ext_add:folder")) is not None, "ext.menu.folder_row", "外部仓库 + 菜单「本机文件夹」行有真实矩形", "")
            session.shot("ext-add-menu", session.main_id)
            session.click_named(menu_state, "ext_add:folder", session.main_id)
            dialog = session.wait_state(
                lambda s: (s.get("external_mount") or {}).get("open") is True
                and rect_center(((s.get("external_mount") or {}).get("rects") or {}).get("mount:dialog")) is not None,
                "点击菜单行打开 420px 挂载弹窗",
            )
            mount = dialog.get("external_mount") or {}
            report.must(mount.get("preset") == "folder" and mount.get("preset_kind") == "folder", "ext.dialog.open", "菜单入口打开任意文件夹预设弹窗", str(mount.get("preset")))
            report.must(len(mount.get("preset_choices") or []) == 5, "ext.dialog.preset_choices", "弹窗暴露 5 个来源预设选项", str(mount.get("preset_choices")))
            guards = mount.get("guards") or {}
            report.must(guards.get("skip_cloud") == {"on": False, "locked": True} and guards.get("keep_offline") == {"on": True, "locked": True}, "ext.dialog.guards", "两条护栏真实状态且锁定", json.dumps(guards, ensure_ascii=False))
            report.must(bool(mount.get("readonly_notice")) and "只读" in mount.get("readonly_notice", ""), "ext.dialog.readonly", "只读声明存在", str(mount.get("readonly_notice")))
            rects = mount.get("rects") or {}
            for key in ("mount:dialog", "mount:dir", "mount:choose", "mount:preset", "mount:name", "mount:cancel", "mount:submit", "mount:close", "mount:skip-cloud", "mount:keep-offline"):
                report.must(rect_center(rects.get(key)) is not None, f"ext.dialog.rect.{key}", f"弹窗控件 {key} 有真实矩形", str(rects.get(key)))
            dialog_rect = rects.get("mount:dialog") or []
            report.must(len(dialog_rect) == 4 and 419.0 <= float(dialog_rect[2]) <= 421.0, "ext.dialog.width420", "挂载弹窗宽度为 420px", str(dialog_rect))
            report.must(dialog_rect[0] >= 0 and dialog_rect[1] >= 0 and dialog_rect[0] + dialog_rect[2] <= 1082 and dialog_rect[1] + dialog_rect[3] <= 802, "ext.dialog.onscreen", "挂载弹窗完整位于窗口内", str(dialog_rect))
            # Esc 只退顶层且还焦：根焦点（刚由菜单行打开）/ 预设下拉 / 名称输入框三条路径。
            session.key("escape")
            esc_root = session.wait_state(
                lambda s: (s.get("external_mount") or {}).get("open") is False,
                "根焦点 Esc 关闭挂载弹窗",
                timeout=4.0,
            )
            report.must((esc_root.get("external_mount") or {}).get("open") is False, "ext.escape.root_focus", "根焦点按 Esc 关闭挂载弹窗", "")
            # 重新经真实菜单打开，验证预设下拉展开时 Esc 只收起下拉
            session.cmd("ext_menu", "open", wait=lambda s: rect_center((s.get("named_rects") or {}).get("ext_add:folder")) is not None)
            session.click_named(session.state(), "ext_add:folder", session.main_id)
            dialog = session.wait_state(
                lambda s: (s.get("external_mount") or {}).get("open") is True
                and rect_center(((s.get("external_mount") or {}).get("rects") or {}).get("mount:dialog")) is not None,
                "重新打开挂载弹窗",
            )
            session.click_named(dialog, "mount:preset", session.main_id)
            session.wait_state(lambda s: (s.get("external_mount") or {}).get("preset_menu_open") is True, "预设下拉展开（Esc 顶层检查）")
            session.key("escape")
            esc_menu = session.wait_state(
                lambda s: (s.get("external_mount") or {}).get("preset_menu_open") is False,
                "Esc 收起预设下拉",
                timeout=4.0,
            )
            menu_after_esc = esc_menu.get("external_mount") or {}
            report.must(menu_after_esc.get("open") is True and menu_after_esc.get("preset_menu_open") is False, "ext.escape.preset_menu_top_layer", "来源预设下拉展开时 Esc 只收起下拉、不关闭弹窗", f"open={menu_after_esc.get('open')} menu={menu_after_esc.get('preset_menu_open')}")
            session.click_named(esc_menu, "mount:name", session.main_id)
            focused_name = session.wait_state(lambda s: (s.get("external_mount") or {}).get("name_focused") is True, "名称输入框聚焦")
            session.key("escape")
            esc_input = session.wait_state(
                lambda s: (s.get("external_mount") or {}).get("open") is False,
                "输入框聚焦 Esc 关闭挂载弹窗",
                timeout=4.0,
            )
            report.must((esc_input.get("external_mount") or {}).get("open") is False, "ext.escape.input_focus", "名称输入框聚焦时 Esc 关闭挂载弹窗", "")
            # 关闭后键盘焦点必须归还根层：真实按应用内搜索快捷键应打开面板，再 Esc 关闭。
            session.target(session.main_id)
            session.key("secondary-k")
            restored = session.wait_state(lambda s: s.get("panel_open") is True, "挂载弹窗关闭后还焦根层", timeout=4.0)
            report.must(restored.get("panel_open") is True, "ext.dialog.focus_restore", "关闭挂载弹窗后焦点归还根层（secondary-k 打开应用内搜索）", "")
            session.key("escape")
            session.wait_state(lambda s: s.get("panel_open") is False, "收起还焦验证搜索面板", timeout=4.0)
            # 重新打开弹窗，继续后面的浅深/窄窗/下拉/四预设剧本。
            session.cmd("ext_menu", "open", wait=lambda s: rect_center((s.get("named_rects") or {}).get("ext_add:folder")) is not None)
            session.click_named(session.state(), "ext_add:folder", session.main_id)
            dialog = session.wait_state(
                lambda s: (s.get("external_mount") or {}).get("open") is True
                and rect_center(((s.get("external_mount") or {}).get("rects") or {}).get("mount:dialog")) is not None,
                "挂载弹窗继续浅深与四预设验收",
            )
            session.shot("mount-dialog-light", session.main_id)
            session.target(session.main_id)
            session.cmd("theme", "dark", wait=lambda s: s.get("theme") == "dark")
            dark = session.wait_state(lambda s: s.get("theme") == "dark", "挂载弹窗深色主题")
            report.must((dark.get("external_mount") or {}).get("open") is True, "ext.dialog.dark_open", "深色下弹窗保持打开", "")
            session.shot("mount-dialog-dark", session.main_id)
            session.cmd("theme", "light", wait=lambda s: s.get("theme") == "light")
            session.wait_state(lambda s: s.get("theme") == "light", "挂载弹窗浅色主题")
            # 窄窗（主窗最小 1040×660，验证 420px 不溢出）
            session.target(session.main_id)
            session.send("resize 1040 660")
            narrow = session.wait_state(
                lambda s: 1038.0 <= float((s.get("viewport") or {}).get("w") or 0.0) <= 1042.0
                and 410.0 <= float((((s.get("external_mount") or {}).get("rects") or {}).get("mount:dialog") or [0, 0, 0, 0])[2]) <= 421.0,
                "窄窗 1040×660 弹窗",
            )
            narrow_rect = (((narrow.get("external_mount") or {}).get("rects") or {}).get("mount:dialog") or [0, 0, 0, 0])
            report.must(410 <= float(narrow_rect[2]) <= 421 and float(narrow_rect[0]) >= 0 and float(narrow_rect[0]) + float(narrow_rect[2]) <= 1042, "ext.dialog.narrow", "1040×660 窄窗下 420px 弹窗仍完整", str(narrow_rect))
            session.shot("mount-dialog-narrow", session.main_id)
            session.send("resize 1080 800")
            session.wait_state(lambda s: float((s.get("viewport") or {}).get("w") or 0.0) >= 1078.0 and (s.get("external_mount") or {}).get("open") is True, "恢复窗口尺寸")

            # 真实下拉：click mount:preset -> 5 行选项矩形 -> 切 Logseq
            dialog = session.state()
            session.click_named(dialog, "mount:preset", session.main_id)
            opened_menu = session.wait_state(
                lambda s: (s.get("external_mount") or {}).get("preset_menu_open") is True
                and rect_center((((s.get("external_mount") or {}).get("rects") or {}).get("mount:preset:logseq"))) is not None,
                "来源预设下拉展开",
            )
            open_rects = (opened_menu.get("external_mount") or {}).get("rects") or {}
            for option in ("folder", "logseq", "siyuan", "screenshots", "telegram"):
                report.must(rect_center(open_rects.get(f"mount:preset:{option}")) is not None, f"ext.preset.menu.{option}", f"预设下拉 {option} 有真实矩形", str(open_rects.get(f"mount:preset:{option}")))
            session.shot("mount-preset-menu", session.main_id)
            session.click_named(opened_menu, "mount:preset:logseq", session.main_id)
            logseq_dialog = session.wait_state(
                lambda s: (s.get("external_mount") or {}).get("preset") == "logseq"
                and (s.get("external_mount") or {}).get("preset_menu_open") is False,
                "真实点击切换到 Logseq 预设",
            )
            report.must(logseq_dialog["external_mount"].get("preset") == "logseq", "ext.preset.switch", "真实下拉点击切换 Logseq 预设并收起", "")

            # 注入路径 + 真实点击「选择」按钮（走真实校验/解析）
            logseq_assets = os.path.realpath(ext["logseq_assets"])
            session.cmd("mount", f"inject:{ext['logseq_vault']}", wait=lambda s: (s.get("external_mount") or {}).get("pending_pick") == ext["logseq_vault"])
            session.click_named(session.state(), "mount:choose", session.main_id)
            resolved = session.wait_state(
                lambda s: (s.get("external_mount") or {}).get("resolved") is True
                and (s.get("external_mount") or {}).get("scan_root") == logseq_assets,
                "Logseq 目录真实校验解析到 assets",
            )
            mount = resolved["external_mount"]
            report.must(mount.get("scan_root") == logseq_assets and mount.get("preset_kind") == "logseq", "ext.logseq.resolve", "Logseq 根解析扫描根为 assets/", str(mount.get("scan_root")))
            report.must(mount.get("can_submit") is True and bool(mount.get("default_name")), "ext.logseq.submit_ready", "解析成功后允许提交并给出默认名", str(mount.get("default_name")))
            report.must(rect_center((mount.get("rects") or {}).get("mount:error")) is None, "ext.logseq.no_error", "成功解析无错误块", "")
            session.shot("mount-logseq-ready", session.main_id)
            logseq_name = mount["default_name"]
            session.click_named(resolved, "mount:submit", session.main_id)
            submitted = session.wait_state(
                lambda s: (s.get("external_mount") or {}).get("open") is False
                and any(r.get("kind") == "logseq" and r.get("path") == logseq_assets for r in (s.get("quiet_gallery") or {}).get("repos") or []),
                "提交 Logseq 挂载",
                timeout=20.0,
            )
            logseq_repo = next(r for r in submitted["quiet_gallery"]["repos"] if r.get("kind") == "logseq" and r.get("path") == logseq_assets)
            logseq_id = logseq_repo["id"]
            ready = session.wait_state(
                lambda s: (s.get("quiet_gallery") or {}).get("loaded_repo") == logseq_id
                and (s.get("quiet_gallery") or {}).get("phase") == "ready"
                and (s.get("quiet_gallery") or {}).get("total") == ext["expected"]["logseq"],
                "Logseq 扫描完成",
                timeout=25.0,
            )
            qg = ready["quiet_gallery"]
            report.must(qg.get("total") == ext["expected"]["logseq"], "ext.logseq.scan", "只扫 assets/ 且得到 2 张图片", str(qg.get("total")))
            report.must(qg.get("scan_skipped_links") == ext["expected"]["logseq_skipped_links"], "ext.logseq.link_guard", "越界符号链接被跳过并计数", f"{qg.get('scan_skipped_links')} vs {ext['expected']['logseq_skipped_links']}")
            flat = qg.get("flat") or []
            report.must(all("leak" not in p and "escape" not in p for p in flat), "ext.logseq.no_escape", "扫描结果不含越界目录文件", str(flat))
            report.must(any("pages" not in p and "decoy" not in p for p in flat), "ext.logseq.assets_only", "未扫 pages/根目录诱饵图", str(flat))
            session.save_state_snapshot("external-logseq-ready", ready)
            session.shot("external-logseq-gallery", session.main_id)

            # 2) 错误态：Logseq 无 assets / 非库 / assets 越界链接 / SiYuan 内部目录+缺 assets / Telegram 客户端 / 空目录
            def mount_error_case(cid: str, preset: str, path: str, error_name: str, expected_msg_part: str, screenshot: str = "") -> None:
                session.cmd("mount", f"open:{preset}", wait=lambda s: (s.get("external_mount") or {}).get("open") is True and (s.get("external_mount") or {}).get("preset") == preset)
                session.cmd("mount", f"pick:{path}", wait=lambda s: (s.get("external_mount") or {}).get("error") == error_name)
                state = session.wait_state(
                    lambda s: (s.get("external_mount") or {}).get("error") == error_name
                    and (s.get("external_mount") or {}).get("resolved") is False
                    and (s.get("external_mount") or {}).get("can_submit") is False
                    and rect_center((((s.get("external_mount") or {}).get("rects") or {}).get("mount:error"))) is not None,
                    f"挂载错误态 {error_name}",
                )
                mount = state["external_mount"]
                report.must(mount.get("error") == error_name, cid, f"{preset} 错误态 {error_name}", str(mount.get("error")))
                report.must(expected_msg_part in (mount.get("error_message") or ""), f"{cid}.message", f"{error_name} 给出人话错误提示", str(mount.get("error_message")))
                report.must(mount.get("can_submit") is False and (mount.get("resolved") is not True), f"{cid}.blocked", f"{error_name} 阻止提交", str(mount.get("can_submit")))
                report.must(rect_center((mount.get("rects") or {}).get("mount:error")) is not None, f"{cid}.error_rect", f"{error_name} 错误块有真实矩形", str((mount.get("rects") or {}).get("mount:error")))
                if screenshot:
                    session.shot(screenshot, session.main_id)
                session.cmd("mount", "cancel", wait=lambda s: (s.get("external_mount") or {}).get("open") is False)
                after = session.wait_state(lambda s: (s.get("external_mount") or {}).get("open") is False, "取消关闭挂载弹窗")
                report.must(all(r.get("path") not in (os.path.realpath(path), path) for r in (after.get("quiet_gallery") or {}).get("repos") or []), f"{cid}.no_repo", "错误路径未产生挂载", "")

            mount_error_case("ext.err.logseq_bad", "logseq", ext["legacy_folder"], "LogseqNotVault", "不像 Logseq", "mount-error-logseq")
            mount_error_case("ext.err.logseq_missing", "logseq", ext["logseq_no_assets"], "LogseqAssetsMissing", "assets")
            if ext.get("symlinks"):
                mount_error_case("ext.err.logseq_symlink", "logseq", ext["logseq_escape_vault"], "SymlinkEscape", "链接")
            else:
                report.skip("ext.err.logseq_symlink", "Logseq assets 越界链接拒绝", "当前平台未能创建符号链接")
            mount_error_case("ext.err.siyuan_internal", "siyuan", ext["siyuan_storage"], "SiYuanInternalDir", "内部数据")
            mount_error_case("ext.err.siyuan_missing", "siyuan", ext["siyuan_bad"], "SiYuanAssetsMissing", "data/assets")
            mount_error_case("ext.err.telegram_client", "telegram", ext["tg_client"], "TelegramClientData", "Telegram 客户端数据")

            # 3) SiYuan / Screenshots / Telegram / 旧 Folder 正常挂载
            def mount_happy(cid: str, preset: str, path: str, expected_root: str, expected_kind: str, expected_count: int, custom_name: str = "", screenshot: str = "") -> dict:
                if custom_name:
                    session.cmd("mount", f"open:{preset}", wait=lambda s: (s.get("external_mount") or {}).get("open") is True and (s.get("external_mount") or {}).get("preset") == preset)
                    session.cmd("mount", f"pick:{path}", wait=lambda s: (s.get("external_mount") or {}).get("resolved") is True)
                    session.cmd("mount", f"name:{custom_name}", wait=lambda s: True)
                    state = session.state()
                    name = custom_name
                else:
                    session.cmd("mount", f"open:{preset}", wait=lambda s: (s.get("external_mount") or {}).get("open") is True and (s.get("external_mount") or {}).get("preset") == preset)
                    session.cmd("mount", f"pick:{path}", wait=lambda s: (s.get("external_mount") or {}).get("resolved") is True and (s.get("external_mount") or {}).get("scan_root") == expected_root)
                    state = session.wait_state(lambda s: (s.get("external_mount") or {}).get("scan_root") == expected_root, f"解析 {expected_kind}")
                    name = state["external_mount"]["default_name"]
                mount = state["external_mount"]
                report.must(mount.get("scan_root") == expected_root and mount.get("preset_kind") == expected_kind, cid, f"{expected_kind} 预设解析扫描根", str(mount.get("scan_root")))
                report.must(mount.get("can_submit") is True, f"{cid}.ready", f"{expected_kind} 可提交", "")
                if screenshot:
                    session.shot(screenshot, session.main_id)
                session.cmd("mount", "submit", wait=lambda s: (s.get("external_mount") or {}).get("open") is False and any(r.get("kind") == expected_kind and r.get("path") == expected_root for r in (s.get("quiet_gallery") or {}).get("repos") or []), desc=f"提交 {expected_kind}")
                submitted = session.wait_state(
                    lambda s: (s.get("external_mount") or {}).get("open") is False
                    and any(r.get("kind") == expected_kind and r.get("path") == expected_root for r in (s.get("quiet_gallery") or {}).get("repos") or []),
                    f"{expected_kind} 仓库登记",
                    timeout=20.0,
                )
                repo = next(r for r in submitted["quiet_gallery"]["repos"] if r.get("kind") == expected_kind and r.get("path") == expected_root)
                rid = repo["id"]
                ready = session.wait_state(
                    lambda s: (s.get("quiet_gallery") or {}).get("loaded_repo") == rid
                    and (s.get("quiet_gallery") or {}).get("phase") == "ready"
                    and (s.get("quiet_gallery") or {}).get("total") == expected_count,
                    f"{expected_kind} 扫描完成",
                    timeout=25.0,
                )
                report.must(ready["quiet_gallery"].get("total") == expected_count, f"{cid}.scan", f"{expected_kind} 扫描得到 {expected_count} 张图", str(ready["quiet_gallery"].get("total")))
                report.must(repo.get("name") == name, f"{cid}.name", f"{expected_kind} 仓库名按输入/默认名登记", f"{repo.get('name')!r} vs {name!r}")
                if expected_kind == "siyuan":
                    report.must(all("storage" not in p and "tmp" not in p and "leaked" not in p for p in ready["quiet_gallery"].get("flat") or []), f"{cid}.assets_only", "SiYuan 只扫 data/assets，不扫 storage/tmp", str(ready["quiet_gallery"].get("flat")))
                if screenshot:
                    session.shot(screenshot, session.main_id)
                return {"repo": repo, "name": name, "id": rid, "state": ready}

            siyuan = mount_happy("ext.siyuan.mount", "siyuan", ext["siyuan_workspace"], os.path.realpath(ext["siyuan_assets"]), "siyuan", 2, "思源验收", "mount-siyuan-ready")
            shots = mount_happy("ext.screenshots.mount", "screenshots", ext["screenshots"], os.path.realpath(ext["screenshots"]), "screenshots", 2)
            tg = mount_happy("ext.telegram.mount", "telegram", ext["tg_saved"], os.path.realpath(ext["tg_saved"]), "telegram", 2)
            # 空目录：任意文件夹允许解析提交，扫描 0 张并显示空态；随后移除
            session.cmd("mount", "open:folder", wait=lambda s: (s.get("external_mount") or {}).get("open") is True)
            session.cmd("mount", f"pick:{ext['empty_dir']}", wait=lambda s: (s.get("external_mount") or {}).get("resolved") is True)
            empty_resolved = session.wait_state(lambda s: (s.get("external_mount") or {}).get("resolved") is True, "空目录解析")
            report.must(empty_resolved["external_mount"].get("can_submit") is True, "ext.empty.resolved", "空目录在任意文件夹预设下可解析（不崩溃）", "")
            empty_name = empty_resolved["external_mount"]["default_name"]
            session.cmd("mount", "submit", wait=lambda s: any(r.get("name") == empty_name and r.get("path") == os.path.realpath(ext["empty_dir"]) for r in (s.get("quiet_gallery") or {}).get("repos") or []))
            empty_submitted = session.wait_state(lambda s: any(r.get("path") == os.path.realpath(ext["empty_dir"]) for r in (s.get("quiet_gallery") or {}).get("repos") or []), "空目录仓库出现")
            empty_repo = next(r for r in empty_submitted["quiet_gallery"]["repos"] if r.get("path") == os.path.realpath(ext["empty_dir"]))
            session.wait_state(
                lambda s: (s.get("quiet_gallery") or {}).get("loaded_repo") == empty_repo["id"]
                and (s.get("quiet_gallery") or {}).get("total") == 0,
                "空目录扫描 0 张",
                timeout=20.0,
            )
            report.add("ext.empty.scan", "空目录挂载扫描 0 张且不崩溃", "pass")
            session.shot("external-empty", session.main_id)
            session.cmd("ext_repo", f"remove:{empty_repo['id']}", wait=lambda s: all(r.get("id") != empty_repo["id"] for r in (s.get("quiet_gallery") or {}).get("repos") or []))
            report.add("ext.empty.remove", "空目录仓库可断开移除", "pass")
            legacy = mount_happy("ext.folder.legacy", "folder", ext["legacy_folder"], os.path.realpath(ext["legacy_folder"]), "folder", 1, "旧仓库回归", "mount-folder-legacy")

            # 4) 重复归一（路径别名/相对 . / .. / 大小写；Windows \\?\ 与 junction 在 macOS 记局限）
            repos_before = len(session.state()["quiet_gallery"]["repos"])
            alias_path = ext["alias_link"] if ext.get("symlinks") else None
            variants: list[tuple[str, str]] = [
                ("dot", ext["logseq_assets"] + "/."),
                ("parent", ext["logseq_assets"] + "/../assets"),
            ]
            if alias_path:
                variants.insert(0, ("symlink_alias", alias_path))
            parent_dir = Path(ext["logseq_assets"]).parent
            alt_case = parent_dir / "ASSETS"
            if alt_case.exists() and str(alt_case) != ext["logseq_assets"]:
                variants.append(("case", str(alt_case)))
            for label, variant in variants:
                session.cmd("mount", "open:folder", wait=lambda s: (s.get("external_mount") or {}).get("open") is True)
                session.cmd("mount", f"pick:{variant}", wait=lambda s: (s.get("external_mount") or {}).get("resolved") is True)
                resolved = session.wait_state(
                    lambda s: (s.get("external_mount") or {}).get("resolved") is True
                    and (s.get("external_mount") or {}).get("scan_root") == logseq_assets,
                    f"重复变体解析 {label}",
                )
                report.must(resolved["external_mount"].get("scan_root") == logseq_assets, f"ext.dup.{label}.resolve", f"重复变体 {label} 规范到同一物理目录", str(resolved["external_mount"].get("scan_root")))
                session.cmd("mount", "submit", wait=lambda s: (s.get("external_mount") or {}).get("open") is False, desc=f"提交重复变体 {label}")
                duplicate = session.wait_state(
                    lambda s: (s.get("external_mount") or {}).get("open") is False,
                    f"重复变体 {label} 回归弹窗关闭",
                )
                toast = ((duplicate.get("notices_detail") or {}).get("toast") or "")
                count_now = len((duplicate.get("quiet_gallery") or {}).get("repos") or [])
                report.must(count_now == repos_before, f"ext.dup.{label}.no_new_repo", f"重复变体 {label} 不新增仓库", f"{repos_before} -> {count_now}")
                report.must("已作为" in toast or "已在侧栏" in toast or "已挂载" in toast or "未重复" in toast, f"ext.dup.{label}.notice", f"重复变体 {label} 给出重复提示", toast)
                if label == "symlink_alias":
                    session.shot("mount-duplicate-notice", session.main_id)

            # 5) 离线/权限丢失保留列表 + 重试恢复（Logseq 仓库）
            logseq_repo_now = _repo_by_id(session.state(), logseq_id)
            report.must(logseq_repo_now is not None, "ext.offline.precondition", "Logseq 仓库仍在", "")
            # 先选中 Logseq 仓库并确认视图（避免当前是旧仓库视图），再等待其 ready。
            session.cmd("ext_repo", f"select:{logseq_id}", wait=lambda s: (s.get("quiet_gallery") or {}).get("loaded_repo") == logseq_id and (s.get("quiet_gallery") or {}).get("phase") == "ready")
            logseq_ready = session.wait_state(
                lambda s: (s.get("quiet_gallery") or {}).get("loaded_repo") == logseq_id and (s.get("quiet_gallery") or {}).get("phase") == "ready",
                "Logseq 仓库恢复到当前视图",
            )
            total_before = (session.state().get("quiet_gallery") or {}).get("total")
            perm_dir = Path(ext["logseq_assets"])
            orig_mode = perm_dir.stat().st_mode & 0o7777
            can_perm = hasattr(os, "geteuid") and os.geteuid() != 0
            if can_perm:
                try:
                    os.chmod(perm_dir, 0o000)
                    session.cmd("ext_repo", f"retry:{logseq_id}", wait=lambda s: (s.get("quiet_gallery") or {}).get("offline_notice") is not None, desc="权限丢失触发离线保留列表")
                    offline = session.wait_state(
                        lambda s: (s.get("quiet_gallery") or {}).get("offline_notice") is not None
                        and rect_center((s.get("named_rects") or {}).get("qg:offline-retry")) is not None,
                        "离线保留提示与重新连接按钮",
                        timeout=20.0,
                    )
                    qg = offline["quiet_gallery"]
                    report.must(qg.get("phase") == "ready" and qg.get("total") == total_before, "ext.offline.preserve", "权限丢失时保留上次列表与总数", f"phase={qg.get('phase')} total={qg.get('total')} before={total_before}")
                    offline_repo = _repo_by_id(offline, logseq_id) or {}
                    report.must(offline_repo.get("available") is False, "ext.offline.unavailable", "权限丢失后仓库标记 unavailable", str(offline_repo.get("available")))
                    report.must(rect_center((offline.get("named_rects") or {}).get("qg:offline-retry")) is not None, "ext.offline.retry_rect", "离线横幅重新连接按钮有真实矩形", str((offline.get("named_rects") or {}).get("qg:offline-retry")))
                    session.shot("external-offline", session.main_id)
                    os.chmod(perm_dir, orig_mode | 0o700)
                    session.click_named(offline, "qg:offline-retry", session.main_id)
                    recovered = session.wait_state(
                        lambda s: (s.get("quiet_gallery") or {}).get("offline_notice") is None
                        and (s.get("quiet_gallery") or {}).get("phase") == "ready"
                        and (s.get("quiet_gallery") or {}).get("total") == total_before,
                        "点击重新连接恢复",
                        timeout=20.0,
                    )
                    rrepo = _repo_by_id(recovered, logseq_id) or {}
                    report.must(rrepo.get("available") is True, "ext.offline.recover", "恢复权限并点击重新连接后仓库可用", str(rrepo.get("available")))
                    session.shot("external-recovered", session.main_id)
                finally:
                    try:
                        os.chmod(perm_dir, orig_mode)
                    except OSError:
                        pass
            else:
                report.skip("ext.offline.preserve", "权限丢失保留列表/重试恢复", "当前以 root 运行，chmod 无法模拟不可读")
                report.skip("ext.offline.recover", "恢复权限后重连", "当前以 root 运行")

            # 6) 断开 / 重新挂载（重连）动作
            session.cmd("ext_repo", f"remove:{logseq_id}", wait=lambda s: all(r.get("id") != logseq_id for r in (s.get("quiet_gallery") or {}).get("repos") or []))
            removed = session.wait_state(lambda s: all(r.get("id") != logseq_id for r in (s.get("quiet_gallery") or {}).get("repos") or []), "断开 Logseq 仓库")
            report.must(all(r.get("id") != logseq_id for r in removed["quiet_gallery"]["repos"]), "ext.disconnect", "断开动作移除仓库登记", "")
            session.cmd("mount", "open:logseq", wait=lambda s: (s.get("external_mount") or {}).get("open") is True and (s.get("external_mount") or {}).get("preset") == "logseq")
            session.cmd("mount", f"pick:{ext['logseq_assets']}", wait=lambda s: (s.get("external_mount") or {}).get("resolved") is True and (s.get("external_mount") or {}).get("scan_root") == logseq_assets)
            session.cmd("mount", "submit", wait=lambda s: any(r.get("kind") == "logseq" and r.get("path") == logseq_assets for r in (s.get("quiet_gallery") or {}).get("repos") or []))
            reconnected = session.wait_state(
                lambda s: any(r.get("kind") == "logseq" and r.get("path") == logseq_assets for r in (s.get("quiet_gallery") or {}).get("repos") or [])
                and (s.get("quiet_gallery") or {}).get("phase") == "ready",
                "重新挂载成功",
                timeout=20.0,
            )
            report.must(any(r.get("kind") == "logseq" for r in reconnected["quiet_gallery"]["repos"]), "ext.reconnect", "断开后重新挂载成功", "")
            # 清理：关闭仓库（断开当前）
            new_logseq = next(r for r in reconnected["quiet_gallery"]["repos"] if r.get("kind") == "logseq")
            session.cmd("ext_repo", f"remove:{new_logseq['id']}", wait=lambda s: all(r.get("id") != new_logseq["id"] for r in (s.get("quiet_gallery") or {}).get("repos") or []))
            session.wait_state(lambda s: all(r.get("id") != new_logseq["id"] for r in (s.get("quiet_gallery") or {}).get("repos") or []), "清理重新挂载仓库")
            session.save_state_snapshot("external-final", session.state())

            # 7) 只读无副作用：源目录逐文件 sha256/mtime/mode 不变、无新文件
            digest_after = tree_digest(ext_root)
            report.must(digest_after == digest_before, "ext.readonly.digest", "全部外部夹具目录内容/权限/mtime 未被修改", f"entries={len(digest_after)} vs {len(digest_before)}")

        report.phase("external-mount", phase_external)

        def phase_shutdown() -> None:
            # 关闭可能残留的独立窗，确保优雅退出
            session.target(session.main_id)
            try:
                session.cmd("popout", "close_all", timeout=5.0)
            except Exception:  # noqa: BLE001
                pass
            session.save_state_snapshot("final-main", session.state())
            session.target(session.main_id)
            session.send("quit", timeout=15.0, allow_fail=True)
            deadline = time.monotonic() + 8.0
            while time.monotonic() < deadline and dp.proc.poll() is None:
                time.sleep(0.1)
            killed = dp.stop()
            exit_code_proc = dp.proc.poll()
            report.must(not killed and exit_code_proc == 0, "app.graceful_exit", "应用优雅退出（未被强杀、退出码 0）", f"killed={killed} exit={exit_code_proc}")

        report.phase("shutdown", phase_shutdown)
    except Exception as exc:  # noqa: BLE001
        report.add("session.fatal", "会话致命错误", "fail", f"{exc}\n{traceback.format_exc(limit=6)}")
    finally:
        if dp is not None:
            try:
                if dp.proc.poll() is None:
                    dp.stop()
                report.meta["exit_code"] = dp.proc.poll()
                report.meta["stderr_tail"] = dp.stderr_lines[-40:]
            except Exception:  # noqa: BLE001
                pass
        report.meta["finished_at"] = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
        report.meta["fixture_summary"] = {
            "chats": len(CHAT_IDS),
            "articles": 2,
            "images": 2,
            "external_symlinks": bool(ext.get("symlinks")),
            "readonly_digest_entries": len(digest_before),
        }
        summary = report.summary()
        payload = {
            "meta": report.meta,
            "summary": summary,
            "checks": report.checks,
            "screenshots": report.screenshots,
            "artifacts": report.artifacts,
        }
        (out_dir / "report.json").write_text(json.dumps(payload, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        lines = [
            "# RW Gaps 无焦点真窗验收报告",
            "",
            f"- 平台：`{sys.platform}`；开始：{report.meta.get('started_at')}；结束：{report.meta.get('finished_at')}",
            f"- 二进制：`{report.meta.get('binary')}`",
            f"- 汇总：pass={summary['counts'].get('pass', 0)} fail={summary['counts'].get('fail', 0)} skip={summary['counts'].get('skip', 0)} total={summary['total']}",
            "- 数据：全部合成夹具；隔离 HOME/APPDATA/LOCALAPPDATA/TEMP；settings 指向隔离库（非 demo 真扫描路径）；未联网。",
            "",
            "| 状态 | 检查项 | 说明 | 详情 |",
            "| --- | --- | --- | --- |",
        ]
        for row in report.checks:
            detail = (row.get("detail") or "").replace("|", "\\|").replace("\n", " ").replace("\r", " ")
            if len(detail) > 240:
                detail = detail[:240] + "…"
            lines.append(f"| {row['status']} | `{row['id']}` | {row['desc']} | {detail} |")
        (out_dir / "report.md").write_text("\n".join(lines) + "\n", encoding="utf-8")
        failed = summary["counts"].get("fail", 0)
        if not failed:
            try:
                shutil.rmtree(work, ignore_errors=True)
            except OSError:
                pass
        else:
            print(f"工作目录保留用于排查：{work}", flush=True)
        print(f"\nreport: {out_dir / 'report.json'}", flush=True)
        exit_code = 1 if failed else 0
    return exit_code


# ---------------------------------------------------------------------------
# 自测 / 计划 / 夹具生成 CLI
# ---------------------------------------------------------------------------


def fixture_self_test() -> None:
    with tempfile.TemporaryDirectory(prefix="rw-gaps-selftest-") as tmp:
        root = Path(tmp)
        lib = root / "library"
        info = generate_rw_library(lib)
        assert len(info["chat_ids"]) == 9
        chat1 = json.loads((lib / "2026" / "2026-12" / CHAT_IDS[0] / "item.json").read_text(encoding="utf-8"))
        md = (lib / "2026" / "2026-12" / CHAT_IDS[0] / "files" / "content.md").read_text(encoding="utf-8")
        plain = render_markdown(chat1["chat"])
        marker = f"# {chat1['chat']['title']}\n\n"
        assert plain.startswith(marker)
        assert md == marker + f"> **引用本文**\n> {CITATION_BODY}\n\n" + plain[len(marker):]
        assert CITATION_BODY in md
        assert HIGHLIGHT_QUOTE in md and NOTE_QUOTE in md and MAIN_QUOTE in md
        assert "## 第 1 轮" in md and "<summary>思考过程 · 点击展开</summary>" in md
        assert "```rust" in md and "$$\n\\int_0^1" in md and "| 列 | 值 |" in md
        assert "![ChatGPT 示意图](files/inline/chat-chatgpt.png)" in md
        assert "生成 Prompt：ChatGPT 生成提示词：离线图库" in md
        assert (lib / "2026" / "2026-12" / CHAT_IDS[0] / "files" / "inline" / "chat-chatgpt.png").read_bytes().startswith(b"\x89PNG")
        # 非 chat 与图片
        art = json.loads((lib / "2026" / "2026-12" / ARTICLE1_ID / "item.json").read_text(encoding="utf-8"))
        assert "chat" not in art and art["kind"] == "article"
        img = json.loads((lib / "2026" / "2026-12" / IMAGE1_ID / "item.json").read_text(encoding="utf-8"))
        assert img["kind"] == "image" and (lib / "2026" / "2026-12" / IMAGE1_ID / "files" / "original.png").is_file()

        ext = generate_external_fixtures(root / "external")
        exp = ext["expected"]
        assert Path(ext["logseq_assets"], "bird.png").is_file()
        assert Path(ext["siyuan_assets"], "sy-a.png").is_file()
        assert Path(ext["screenshots"], "shot-a.png").is_file()
        assert Path(ext["tg_saved"], "tg-a.png").is_file()
        assert Path(ext["siyuan_storage"], "leaked.png").is_file()
        assert Path(ext["empty_dir"]).is_dir()
        assert exp["logseq"] == 2 and exp["siyuan"] == 2 and exp["screenshots"] == 2 and exp["telegram"] == 2 and exp["legacy"] == 1
        digest1 = tree_digest(root / "external")
        time.sleep(0.05)
        digest2 = tree_digest(root / "external")
        assert digest1 == digest2 and digest1

        # 渲染规则与细节断言
        assert render_quote("a\n> b") == "> a\n> b"
        archive = chat_archive("deepseek", "DeepSeek", "deepseek-v4.1", "go", 3)
        archive["rounds"][0]["answer"].append({"kind": "image", "alt": "x", "local_path": "files/x.png"})
        rendered = render_markdown(archive)
        assert rendered.startswith("# DeepSeek 对话：")
        assert rendered.count("<details>") == 2
        assert "**我的提问**" in rendered and "**AI 回答**" in rendered
        assert render_block({"kind": "source", "text": "doc"}) == "- doc"

        # chat 结构断言辅助（正反例）
        expected = _chat_expected("deepseek", "DeepSeek", "deepseek-v4.1", "go", 3)
        actual = {
            "platform": "deepseek",
            "platform_label": "DeepSeek",
            "model": "deepseek-v4.1",
            "source_url": expected["source_url_item"],
            "blocks": {
                "rounds": 2,
                "formula_blocks": 1,
                "table_blocks": 1,
                "quote_blocks": 1,
                "inline_formula": True,
                "code_langs": ["go", "python"],
                "source_links": [{"url": expected["source_url"]}],
                "images": [{"alt": expected["alt"], "prompt": expected["prompt"], "local_path": expected["local_path"]}],
            },
            "ask_surface": {"enabled": True, "markers": 2, "plan_rewrites": 2},
            "thinking": {"rendered": 2, "all_folded": True},
            "thinking_summary": THINKING_SUMMARY,
            "details": [{"folded": True}],
        }
        assert expected_chat_check(actual, expected) == []
        actual["blocks"]["code_langs"] = ["go"]
        assert expected_chat_check(actual, expected)

        # 状态路径 / 命令编码 / 矩形工具
        base = Path("/tmp/state.json")
        assert popout_state_path(base, "cap_rwchat01").name == "state.popout-cap_rwchat01.json"
        assert popout_state_path(base, "cap/../x").name == "state.popout-cap____x.json"
        assert command_file_text(7, "popout", "open:cap_1") == "seq=7;popout=open:cap_1"
        assert rect_center([10, 20, 30, 40]) == (25.0, 40.0)
        assert rect_center(None) is None and rect_center([0, 0, 0, 10]) is None
        assert driver_token("a b") == '"a b"'

        # 尺寸落盘判定：只认 saved_size 接近目标（不拿 last_size 或列表类型代替）
        assert saved_size_matches({"reader_popout": {"self": {"saved_size": [640, 540]}}}, (640, 540))
        assert saved_size_matches({"reader_popout": {"self": {"saved_size": [641.5, 538.2]}}}, (640, 540))
        assert not saved_size_matches({"reader_popout": {"self": {"saved_size": [430, 520]}}}, (640, 540))
        assert not saved_size_matches({"reader_popout": {"self": {"last_size": [640, 540]}}}, (640, 540))
        assert not saved_size_matches({}, (640, 540))

        # 无焦点泵帧：等待状态时主动发 frame；驱动无窗口/报错不应抛出。
        class _FakeProc:
            def poll(self):
                return None

        class _FakeDp:
            def __init__(self):
                self.proc = _FakeProc()
                self.sent: list[str] = []

            def send(self, command, timeout):
                self.sent.append(command)
                return {"ok": True}, [], None

        fake_dp = _FakeDp()
        fake_session = Session(fake_dp, {}, root, root, root / "never-state.json", root / "cmd.txt", Report(root))
        fake_session.pump_frame()
        assert fake_dp.sent == ["frame"]
        fake_session.pump_frame(2)
        assert fake_dp.sent[-1] == "frame 2"
        try:
            fake_session.wait_state(lambda s: False, "pump 等待超时", timeout=0.2, pump=True)
        except RuntimeError:
            pass
        else:
            raise AssertionError("无状态时 wait_state 应超时")
        assert fake_dp.sent.count("frame") >= 2 or "frame 2" in fake_dp.sent

        # 隔离 settings：非 demo 库模式启动（关闭 is_fake 才能真实执行外部仓库扫描）
        settings_targets = write_isolated_settings(root / "settings-work", lib)
        for target in settings_targets:
            saved = json.loads(target.read_text(encoding="utf-8"))
            assert saved["last"] == str(lib) and saved["recent"] == [str(lib)]
            assert saved["last_seen_version"] == app_version()
        env = harness.isolated_env(root / "env-work", lib, demo_library=False)
        assert "FULLFOLD_DEMO_LIB" not in env
        harness.assert_isolated_env(env, root / "env-work", require_demo_library=False)
        demo_env = harness.isolated_env(root / "demo-work", lib)
        assert demo_env.get("FULLFOLD_DEMO_LIB") == str(lib)
        try:
            harness.assert_isolated_env(env, root / "env-work")
        except harness.HarnessError:
            pass
        else:
            raise AssertionError("缺少 FULLFOLD_DEMO_LIB 时默认隔离断言应失败")

        # 译文注入：用最小同构表验证写入/读取
        db = root / "index.db"
        conn = sqlite3.connect(str(db))
        conn.execute(
            """CREATE TABLE translations (
                clip_id TEXT NOT NULL, content_hash TEXT NOT NULL, target_lang TEXT NOT NULL,
                engine_key TEXT NOT NULL, item_kind TEXT NOT NULL, item_id TEXT NOT NULL,
                source_hash TEXT NOT NULL, source_text TEXT NOT NULL, translated_text TEXT NOT NULL,
                updated_at INTEGER NOT NULL,
                PRIMARY KEY (clip_id, content_hash, target_lang, engine_key, item_kind, item_id))"""
        )
        conn.commit()
        conn.close()
        tr = {
            "clip_id": "cap_rwchat01",
            "content_hash": "0" * 64,
            "target_lang": "zh-CN",
            "engine_key": "free",
            "blocks": [
                {"id": "b1", "translatable": True, "text": "Hello", "source_hash": hashlib.sha256(b"Hello").hexdigest()},
                {"id": "b2", "translatable": False, "text": "code", "source_hash": hashlib.sha256(b"code").hexdigest()},
                {"id": "b3", "translatable": True, "text": "World", "source_hash": hashlib.sha256(b"World").hexdigest()},
            ],
        }
        assert inject_translation_rows(db, tr) == 2
        assert count_translation_rows(db, tr) == 2
        # 幂等重注入（UPSERT）
        assert inject_translation_rows(db, tr, "[重译] ") == 2
        assert count_translation_rows(db, tr) == 2
        conn = sqlite3.connect(str(db))
        row = conn.execute("SELECT translated_text FROM translations WHERE item_id='b1'").fetchone()
        conn.close()
        assert row and row[0].startswith("[重译] Hello")


def plan_text() -> str:
    caps = harness.platform_capabilities()
    lines = [
        "RW Gaps 无焦点真窗验收：剧本结构（动态状态驱动，--run 在 macOS 真机运行）",
        "",
        f"平台能力：{json.dumps(caps, ensure_ascii=False)}",
        f"启动守卫：{harness.launch_guard(sys.platform, False) or '允许（macOS 无焦点）'}",
        "",
        "启动：FULLFOLD_DEVTOOLS=space=clips;open=cap_rwchat01;state=<隔离>/state.json;state_delay_ms=600",
        "环境：APPDATA/LOCALAPPDATA/HOME/USERPROFILE/TEMP/TMP/FULLFOLD_LOG_DIR 指向隔离目录；",
        "      隔离 settings.json 的 last 指向隔离库（非 FULLFOLD_DEMO_LIB，不触发 is_fake 跳过扫描）；",
        "      GPUI_KIT_DRIVER=stdin；FULLFOLD_DEVTOOLS_CMD=<隔离>/cmd.txt；不联网。",
        "",
        "阶段：",
        "1. startup：主窗 settled、剪藏空间、合成夹具 11 条、首篇 ChatGPT 对话识别。",
        "2. chat-sites：9 站 chat 夹具逐篇打开 → 平台/模型/轮次/提问块面/思考折叠/代码语言/公式/表格/来源/图片 alt/prompt；浅深截图；非 chat 回归。",
        "3. details-copy：真实点击思考摘要（点击 / Space / Enter 展开折叠）；真实点击复制引用并记录剪贴板回读；更多菜单复制给 Agent Toast 与导出弹窗入口。",
        "4. popout 打开：真实更多菜单点击「在独立窗口中打开」，校验独立窗状态文件/窗口 id/标题/顶栏矩形。",
        "5. multiwindow：拖出松手状态机打开第二窗（driver 1.0.0 拒绝视口外坐标）、同篇去重唤前、真实关闭第二窗、置顶/菜单/Esc/定位、深浅主题、640×540 与 430×520 窄窗尺寸记忆。",
        "6. sync：独立窗划词真实点击高亮/写批注 → 主窗；主窗划词高亮 → 独立窗；SQLite 注入译文 + translation=reload → 独立窗缓存同步 → 两窗真实点击翻译入口与双语模式。",
        "7. safe-state：独立窗 trash → 真实点击恢复 → trash → purge 确认 → purged 安全态 → 真实点击关闭；主窗回归。",
        "8. drag-compare-main：窗内真实 driver 拖拽不误开；图片对照窗拖出状态机 → compare_windows 出现；关闭全部独立窗后主窗仍可划词。",
        "9. external-mount：真实 + 菜单打开 420px 挂载弹窗；护栏/只读声明/浅深/窄窗；真实下拉 5 预设；注入路径 + 真实点击选择；四预设挂载 + 旧 Folder 回归；空目录；错误态（LogseqNotVault/LogseqAssetsMissing/SymlinkEscape/SiYuanInternalDir/SiYuanAssetsMissing/TelegramClientData）；重复变体（符号链接别名/./..//大小写）；权限丢失离线保留列表 + 真实点击重新连接；断开/重连；源目录逐文件 sha256/mtime/mode 只读指纹不变。",
        "10. shutdown：关闭残留独立窗，driver quit 优雅退出（未强杀、exit=0）。",
        "",
        "局限：",
        "- 不访问真实站点/真实图库/真实设置；9 站仅验证合成结构，真实站点仍为未验。",
        "- gpui-kit driver 1.0.0 拒绝视口外目标坐标，拖出开窗由 devtools 命令把越界松手帧交给真实拖出状态机；另含窗内真实 driver 拖拽反向检查。",
        "- macOS 不适用 Windows `\\\\?\\` 前缀与 NTFS junction；脚本以符号链接别名/规范化路径验证去重与越界拒绝，Windows 路径语义由核心单测覆盖。",
    ]
    return "\n".join(lines) + "\n"


def main(argv: list[str] | None = None) -> int:
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            try:
                stream.reconfigure(encoding="utf-8", errors="replace")
            except Exception:
                pass
    parser = argparse.ArgumentParser(description="RW Gaps 无焦点真窗验收（独立阅读窗 / 外部仓库四预设 / AI 对话）")
    parser.add_argument("--self-test", action="store_true", help="运行纯 Python 自测（不启动 GUI）")
    parser.add_argument("--generate-fixtures", metavar="DIR", help="在仓库外目录生成合成夹具（DIR/library, DIR/external）")
    parser.add_argument("--plan", action="store_true", help="打印真机剧本结构与限制（不启动 GUI）")
    parser.add_argument("--run", action="store_true", help="启动真窗无焦点验收（macOS；证据写入 --out）")
    parser.add_argument("--binary", help="带 devtools,gpui-driver 的 fullfold 可执行文件")
    parser.add_argument("--out", help="证据输出目录（仓库外；默认系统临时目录/fullfold-ab-20261225/rw-gaps）")
    parser.add_argument("--allow-focus-steal", action="store_true", help="允许在没有免焦点能力的平台启动窗口（仅隔离 VM/Sandbox）")
    args = parser.parse_args(argv)
    if args.self_test:
        suite = unittest.TestLoader().loadTestsFromTestCase(_RwSelfTest)
        result = unittest.TextTestRunner(verbosity=2).run(suite)
        return 0 if result.wasSuccessful() else 1
    if args.generate_fixtures:
        dest = Path(args.generate_fixtures).resolve()
        try:
            dest.relative_to(ROOT.resolve())
            print("错误：夹具目录不能位于仓库内", file=sys.stderr)
            return 2
        except ValueError:
            pass
        dest.mkdir(parents=True, exist_ok=True)
        lib_info = generate_rw_library(dest / "library")
        ext_info = generate_external_fixtures(dest / "external")
        print(json.dumps({"library": lib_info, "external": ext_info}, ensure_ascii=False, indent=2))
        return 0
    if args.plan:
        sys.stdout.write(plan_text())
        return 0
    if args.run:
        try:
            return run_live(args)
        except harness.HarnessError as exc:
            print(f"错误：{exc}", file=sys.stderr)
            return 2
    parser.print_help(sys.stderr)
    return 2


class _RwSelfTest(unittest.TestCase):
    def test_fixtures_and_rules(self) -> None:
        fixture_self_test()


if __name__ == "__main__":
    raise SystemExit(main())
