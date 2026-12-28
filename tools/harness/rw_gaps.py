#!/usr/bin/env python3
"""三项补齐能力的无焦点真窗验收（独立阅读窗 / 外部仓库固定入口 / AI 对话阅读器）。

只使用隔离临时库与仓库外证据目录：
  - `--self-test`：纯 Python 自测（夹具生成、markdown 渲染、SQLite 译文注入、
    状态断言与命令文件编码），不启动 GUI、不联网；
  - `--generate-fixtures <仓库外目录>`：生成合成 chat 夹具库 + 外部预设目录夹具；
  - `--plan`：打印真机剧本结构、能力与启动边界（不启动 GUI）；
  - `--run`：在 macOS 无焦点（`GPUI_KIT_DRIVER=stdin`，Metal 离屏截图）下启动
    `--features devtools,gpui-driver` 的 `fullfold`，通过驱动真实点击/键盘/滚动、
    设置 `FULLFOLD_DEVTOOLS_STATE/CMD` 并核验状态文件，证据写入 `--out`。
    隔离启动写隔离 settings.json 的 `last` 指向隔离测试库、不设 `FULLFOLD_DEMO_LIB`：
    产品以正常库（非 fake/demo）模式打开，外部仓库固定入口才会走真实扫描路径。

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
    """生成固定入口目录、旧配置目录、坏目录与越界链接夹具；返回各目录与期望值。"""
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


def generate_vault_discovery_fixtures(root: Path) -> dict:
    """生成隔离的外部仓库发现夹具：mock quiet CLI、Quiet/Obsidian 库与 Logseq/SiYuan 候选源。

    自动发现与手动选择各用一份库/库根，避免“已挂载”角标或去重干扰；包含过期路径与
    无效源供拒绝覆盖。全部位于调用方传入的临时工作目录，不触碰真实 HOME/Quiet/
    Obsidian/Logseq/SiYuan 配置与库。
    """
    root = Path(root)
    if root.exists():
        shutil.rmtree(root)
    img = lambda seed: _png(32, 32, (45 + seed * 17 % 180, 90 + seed * 23 % 130, 190 - seed * 13 % 130))

    quiet_auto = root / "quiet-discovery-lib"
    _file_tree(
        quiet_auto,
        {
            "note.md": b"![a](.assets/quiet-a.png)\n\n![b](.assets/quiet-b.png)\n",
            ".assets/quiet-a.png": img(21),
            ".assets/quiet-b.png": img(22),
        },
    )
    quiet_manual = root / "quiet-manual-lib"
    _file_tree(
        quiet_manual,
        {
            "note.md": b"![m](.assets/manual.png)\n",
            ".assets/manual.png": img(23),
        },
    )
    vault_auto = root / "ObsidianDiscoveryVault"
    _file_tree(
        vault_auto,
        {
            ".obsidian/app.json": b'{"attachmentFolderPath":"assets"}\n',
            "assets/obs-a.png": img(24),
            "assets/obs-b.png": img(25),
            "decoy.png": img(26),
        },
    )
    vault_manual = root / "ObsidianManualVault"
    _file_tree(
        vault_manual,
        {
            ".obsidian/app.json": b'{"attachmentFolderPath":"assets"}\n',
            "assets/manual.png": img(27),
            "decoy.png": img(28),
        },
    )

    # Logseq 本地图：有效根含 logseq/config.edn、pages、journals、assets 图片。
    logseq_auto = root / "LogseqDiscoveryGraph"
    _file_tree(
        logseq_auto,
        {
            "logseq/config.edn": b"{}\n",
            "pages/home.md": b"- synthetic logseq page\n",
            "journals/2026_12_28.md": b"- synthetic logseq journal\n",
            "assets/logseq-a.png": img(31),
            "assets/nested/logseq-b.png": img(32),
            "pages/decoy.png": img(33),
        },
    )
    logseq_manual = root / "LogseqManualGraph"
    _file_tree(
        logseq_manual,
        {
            "logseq/config.edn": b"{}\n",
            "pages/home.md": b"- synthetic manual logseq page\n",
            "journals/2026_12_28.md": b"- synthetic manual logseq journal\n",
            "assets/manual.png": img(34),
        },
    )
    logseq_invalid_no_config = root / "LogseqInvalidNoConfig"
    _file_tree(
        logseq_invalid_no_config,
        {
            "pages/a.md": b"- no config\n",
            "journals/b.md": b"- b\n",
            "assets/x.png": img(35),
        },
    )
    logseq_invalid_no_assets = root / "LogseqInvalidNoAssets"
    _file_tree(
        logseq_invalid_no_assets,
        {
            "logseq/config.edn": b"{}\n",
            "pages/a.md": b"- no assets\n",
            "journals/b.md": b"- b\n",
        },
    )
    logseq_invalid_db_version = root / "LogseqInvalidDbVersion"
    _file_tree(
        logseq_invalid_db_version,
        {
            "logseq/config.edn": b"{}\n",
            "pages/a.md": b"- db version\n",
            "journals/2026_12_28.md": b"- journal\n",
            "assets/x.png": img(36),
            "db.sqlite": b"SQLite format 3\x00synthetic\n",
        },
    )
    logseq_stale = root / "LogseqStaleMissing"
    logseq_alias_entry = f"{os.path.realpath(logseq_auto)}/."

    # SiYuan 工作区：现代结构 kernelVersion 位于 system 段；旧版正例不含 kernelVersion
    # 但具备多个可信配置段/字段（对照 core external_registry 单测）；稀疏反例两者皆无。
    siyuan_auto = root / "SiYuanDiscoveryWorkspace"
    _file_tree(
        siyuan_auto,
        {
            "conf/conf.json": b'{"appearance":{},"editor":{},"system":{"kernelVersion":"3.1.0"},"lang":"zh_CN"}\n',
            "data/assets/sy-a.png": img(41),
            "data/assets/sub/sy-b.png": img(42),
            "data/storage/leaked.png": img(43),
            "data/tmp/tmp.png": img(44),
        },
    )
    siyuan_legacy = root / "SiYuanLegacyWorkspace"
    _file_tree(
        siyuan_legacy,
        {
            "conf/conf.json": b'{"appearance":{},"editor":{},"fileTree":{},"lang":"zh_CN"}\n',
            "data/assets/legacy-a.png": img(50),
            "data/assets/sub/legacy-b.png": img(51),
            "data/storage/legacy-leaked.png": img(52),
        },
    )
    siyuan_manual = root / "SiYuanManualWorkspace"
    _file_tree(
        siyuan_manual,
        {
            "conf/conf.json": b'{"kernelVersion":"3.1.0","version":"3.1.0"}\n',
            "data/assets/manual.png": img(45),
            "data/storage/leaked.png": img(46),
        },
    )
    siyuan_invalid_no_conf = root / "SiYuanInvalidNoConf"
    _file_tree(siyuan_invalid_no_conf, {"data/assets/x.png": img(47)})
    siyuan_invalid_no_assets = root / "SiYuanInvalidNoAssets"
    _file_tree(
        siyuan_invalid_no_assets,
        {
            "conf/conf.json": b'{"kernelVersion":"3.1.0"}\n',
            "data/storage/x.png": img(48),
        },
    )
    siyuan_invalid_no_kernel = root / "SiYuanInvalidNoKernel"
    _file_tree(
        siyuan_invalid_no_kernel,
        {
            "conf/conf.json": b'{"version":"3.1.0"}\n',
            "data/assets/x.png": img(49),
        },
    )
    siyuan_stale = root / "SiYuanStaleMissing"
    siyuan_alias_entry = f"{os.path.realpath(siyuan_auto)}/."

    mock_dir = root / "mock-quiet"
    mock_dir.mkdir(parents=True)
    cli = mock_dir / "quiet"
    cli.write_text(
        "#!/bin/sh\n"
        "dir=$(CDPATH= cd -- \"$(dirname -- \"$0\")\" && pwd)\n"
        "if [ \"$1\" = \"folders\" ] && [ \"$2\" = \"--json\" ]; then\n"
        "  if [ -f \"$dir/folders.json\" ]; then cat \"$dir/folders.json\"; else printf '{\"folders\":[]}\\n'; fi\n"
        "  exit 0\n"
        "fi\n"
        "printf 'rw_gaps mock quiet: unexpected args: %s\\n' \"$*\" >&2\n"
        "exit 2\n",
        encoding="utf-8",
    )
    cli.chmod(0o755)
    folders_json = mock_dir / "folders.json"
    folders_json.write_text('{"folders":[]}\n', encoding="utf-8")
    return {
        "root": str(root.resolve()),
        "quiet_cli": str(cli.resolve()),
        "quiet_folders_json": str(folders_json.resolve()),
        "quiet_auto": os.path.realpath(quiet_auto),
        "quiet_manual": os.path.realpath(quiet_manual),
        "quiet_auto_name": "Quiet 隔离发现库",
        "quiet_manual_name": "Quiet 隔离手选库",
        "obsidian_auto": os.path.realpath(vault_auto),
        "obsidian_manual": os.path.realpath(vault_manual),
        "obsidian_auto_name": vault_auto.name,
        "obsidian_manual_name": vault_manual.name,
        "logseq_auto": os.path.realpath(logseq_auto),
        "logseq_auto_name": logseq_auto.name,
        "logseq_manual": os.path.realpath(logseq_manual),
        "logseq_manual_name": logseq_manual.name,
        "logseq_alias_entry": logseq_alias_entry,
        "logseq_stale": str(logseq_stale),
        "logseq_invalid_no_config": os.path.realpath(logseq_invalid_no_config),
        "logseq_invalid_no_assets": os.path.realpath(logseq_invalid_no_assets),
        "logseq_invalid_db_version": os.path.realpath(logseq_invalid_db_version),
        "siyuan_auto": os.path.realpath(siyuan_auto),
        "siyuan_auto_name": siyuan_auto.name,
        "siyuan_legacy": os.path.realpath(siyuan_legacy),
        "siyuan_legacy_name": siyuan_legacy.name,
        "siyuan_manual": os.path.realpath(siyuan_manual),
        "siyuan_manual_name": siyuan_manual.name,
        "siyuan_alias_entry": siyuan_alias_entry,
        "siyuan_stale": str(siyuan_stale),
        "siyuan_invalid_no_conf": os.path.realpath(siyuan_invalid_no_conf),
        "siyuan_invalid_no_assets": os.path.realpath(siyuan_invalid_no_assets),
        "siyuan_invalid_no_kernel": os.path.realpath(siyuan_invalid_no_kernel),
        "expected": {
            "quiet_auto": 2,
            "quiet_manual": 1,
            "obsidian_auto": 2,
            "obsidian_manual": 1,
            "logseq_auto": 2,
            "logseq_manual": 1,
            "siyuan_auto": 2,
            "siyuan_legacy": 2,
            "siyuan_manual": 1,
        },
    }


def set_mock_quiet_libraries(fixtures: dict, libraries: list[dict]) -> Path:
    """更新隔离 mock quiet CLI 的 `folders --json` 输出（空列表=未发现）。"""
    path = Path(fixtures["quiet_folders_json"])
    path.write_text(
        json.dumps({"folders": libraries}, ensure_ascii=False, indent=2) + "\n",
        encoding="utf-8",
    )
    return path


def assert_quiet_mock_isolated(env: dict[str, str], work: Path) -> str:
    """确认 FULLFOLD_QUIET_CLI 指向工作目录内的隔离 mock 可执行文件。"""
    raw = env.get("FULLFOLD_QUIET_CLI") or ""
    if not raw or raw == "off":
        raise RuntimeError(f"隔离 mock Quiet CLI 未配置：{raw!r}")
    cli = Path(raw).resolve()
    work_resolved = work.resolve()
    if not cli.is_file() or work_resolved not in cli.parents:
        raise RuntimeError(f"隔离 mock Quiet CLI 不在工作目录内或不可执行：{raw}")
    return str(cli)


def isolated_home_dir(env: dict[str, str], work: Path) -> Path:
    """隔离 HOME 必须位于临时工作目录内，防止读写宿主真实配置。"""
    home_raw = env.get("HOME") or ""
    home = Path(home_raw).resolve()
    work_resolved = work.resolve()
    if home != work_resolved and work_resolved not in home.parents:
        raise RuntimeError(f"隔离 HOME 不在工作目录内：{home_raw!r}")
    return home


def encode_logseq_graph_filename(path: str | Path) -> str:
    """Logseq 本地图 `.transit` 文件名：`logseq_local_<编码路径>.transit`。

    编码规则：`:` → `+3A+`，`/` → `++`；文件名仅承载路径，`.transit` 内容不解析。
    """
    encoded = str(path).replace(":", "+3A+").replace("/", "++")
    return f"logseq_local_{encoded}.transit"


def isolated_logseq_graphs_dir(env: dict[str, str], work: Path) -> Path:
    """隔离 HOME 下的 `~/.logseq/graphs` 目录（仅在写出时创建）。"""
    return isolated_home_dir(env, work) / ".logseq" / "graphs"


def write_isolated_logseq_graphs(env: dict[str, str], work: Path, graphs: list[str | Path]) -> list[Path]:
    """在隔离 HOME 的 `~/.logseq/graphs` 写出合成 `.transit` 索引（空列表=清空未发现）。"""
    directory = isolated_logseq_graphs_dir(env, work)
    work_resolved = work.resolve()
    if work_resolved not in directory.resolve().parents and directory.resolve() != work_resolved:
        raise RuntimeError(f"隔离 Logseq 图目录逃出工作目录：{directory}")
    directory.mkdir(parents=True, exist_ok=True)
    for old in directory.glob("logseq_local_*.transit"):
        old.unlink()
    written: list[Path] = []
    payload = b"rw_gaps synthetic logseq graph index; filename only, content is not parsed\n"
    for graph in graphs:
        target = directory / encode_logseq_graph_filename(graph)
        target.write_bytes(payload)
        written.append(target)
    return written


def isolated_siyuan_workspace_json_path(env: dict[str, str], work: Path) -> Path:
    """隔离 HOME 下的 SiYuan `~/.config/siyuan/workspace.json` 路径。"""
    path = isolated_home_dir(env, work) / ".config" / "siyuan" / "workspace.json"
    work_resolved = work.resolve()
    if work_resolved not in path.resolve().parents and path.resolve() != work_resolved:
        raise RuntimeError(f"隔离 SiYuan 配置路径逃出工作目录：{path}")
    return path


def write_isolated_siyuan_workspaces(env: dict[str, str], work: Path, workspaces: list[str | Path]) -> Path:
    """把字符串数组写入隔离 HOME 的 SiYuan workspace.json（保留重复/失效项供产品筛选）。"""
    path = isolated_siyuan_workspace_json_path(env, work)
    path.parent.mkdir(parents=True, exist_ok=True)
    payload = [str(item) for item in workspaces]
    path.write_text(json.dumps(payload, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    return path


def isolated_obsidian_config_path(env: dict[str, str], work: Path) -> Path:
    """隔离环境下的 Obsidian 全局配置路径；HOME/XDG 必须落在工作目录内。"""
    home = isolated_home_dir(env, work)
    work_resolved = work.resolve()
    if sys.platform == "darwin":
        path = home / "Library" / "Application Support" / "obsidian" / "obsidian.json"
    else:
        xdg = env.get("XDG_CONFIG_HOME")
        base = Path(xdg).resolve() if xdg else home / ".config"
        path = base / "obsidian" / "obsidian.json"
    resolved = path.resolve()
    if resolved != work_resolved and work_resolved not in resolved.parents:
        raise RuntimeError(f"隔离 Obsidian 配置路径逃出工作目录：{path}")
    return path


def write_isolated_obsidian_config(env: dict[str, str], work: Path, vault_roots: list[Path]) -> Path:
    """只写隔离 HOME 下的 obsidian.json；空列表表示未发现（移除隔离配置）。"""
    path = isolated_obsidian_config_path(env, work)
    if not vault_roots:
        if path.exists():
            path.unlink()
        return path
    path.parent.mkdir(parents=True, exist_ok=True)
    payload = {
        "vaults": {
            f"mock{ix}": {"path": str(root)} for ix, root in enumerate(vault_roots)
        }
    }
    path.write_text(json.dumps(payload, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    return path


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


def popout_tool_rect(state: dict, key: str) -> object:
    """独立窗单排顶栏工具的真实矩形：置顶走命名探针，共享工具走 reader_tools。"""
    rect = (state.get("named_rects") or {}).get(key)
    if rect_center(rect) is not None:
        return rect
    return ((state.get("rects") or {}).get("reader_tools") or {}).get(key)


def driver_token(value: str) -> str:
    return harness.encode_driver_token(value)


# 外部仓库「+」一级菜单顺序契约；iCloud 照片仅在支持的平台出现（与产品清单一致）。
EXTERNAL_ADD_MENU_ROWS: tuple[tuple[str, str, bool], ...] = (
    ("quiet", "ext_add:quiet", False),
    ("obsidian", "ext_add:obsidian", False),
    ("logseq", "ext_add:logseq", False),
    ("siyuan", "ext_add:siyuan", False),
    ("apple", "ext_add:apple-photos", True),
    ("eagle", "ext_add:eagle", False),
    ("folder", "ext_add:folder", False),
)
# 已从新菜单移除、仅保留旧配置兼容的入口。
EXTERNAL_ADD_MENU_REMOVED_KEYS: tuple[str, ...] = ("ext_add:screenshots", "ext_add:telegram")

# 一级菜单中直接打开固定类型挂载弹窗的入口：preset -> 菜单矩形 key。
MOUNT_PRESET_MENU_KEY: dict[str, str] = {
    "logseq": "ext_add:logseq",
    "siyuan": "ext_add:siyuan",
    "folder": "ext_add:folder",
}

# 精简后的挂载弹窗必须保留的控件与已删除控件（来源预设下拉、两个锁定开关）。
MOUNT_DIALOG_REQUIRED_RECTS: tuple[str, ...] = (
    "mount:dialog",
    "mount:dir",
    "mount:choose",
    "mount:name",
    "mount:cancel",
    "mount:submit",
    "mount:close",
)
MOUNT_DIALOG_REMOVED_RECTS: tuple[str, ...] = (
    "mount:preset",
    "mount:skip-cloud",
    "mount:keep-offline",
)


def external_add_menu_keys(apple_supported: bool) -> list[str]:
    """按平台能力展开外部仓库一级菜单的期望顺序（macOS 含 iCloud 照片）。"""
    return [key for _, key, apple_only in EXTERNAL_ADD_MENU_ROWS if apple_supported or not apple_only]


# 统一外部仓库表单（Quiet / Obsidian）探针契约：共享壳当前使用 per-target 前缀
# （`qrp:` / `obp:`，与 #2 connect_dialog.rs 现有命名一致）；同时兼容统一 `vault:` 命名。
VAULT_PICKER_STATE_KEYS: tuple[str, ...] = (
    "external_vault_picker",
    "vault_picker",
    "external_picker",
)
VAULT_RECT_KEYS: dict[str, tuple[str, ...]] = {
    "dialog": ("vault:dialog", "external_vault:dialog"),
    "logo": ("vault:logo", "external_vault:logo"),
    "first": ("vault:first", "vault:item:0"),
    "manual": ("vault:manual", "external_vault:manual"),
    "confirm": ("vault:confirm", "external_vault:confirm"),
    "cancel": ("vault:cancel", "external_vault:cancel"),
    "close": ("vault:close", "external_vault:close"),
    "input": ("vault:input", "vault:name", "external_vault:input"),
}
VAULT_SUFFIX_BY_KEY: dict[str, tuple[str, ...]] = {
    "dialog": ("dialog",),
    "logo": ("logo",),
    "first": ("first", "item:0"),
    "manual": ("manual",),
    "confirm": ("connect", "confirm"),
    "cancel": ("cancel",),
    "close": ("close",),
    "input": ("input", "name"),
}


def vault_item_path(item: dict) -> str:
    """自动发现条目路径：Quiet 库为 path，Obsidian 库为 root（统一优先 path）。"""
    if not isinstance(item, dict):
        return ""
    return str(item.get("path") or item.get("root") or "")


def _normalize_vault_picker(raw: dict, kind: str) -> dict:
    if raw.get("open") is False:
        return {}
    out = dict(raw)
    out["open"] = True
    out["kind"] = kind
    if "items" not in out:
        for field in ("libraries", "vaults"):
            if isinstance(raw.get(field), list):
                out["items"] = raw[field]
                break
        else:
            out["items"] = []
    return out


def vault_picker_state(state: dict, kind: str | None = None) -> dict:
    """读取统一外部仓库表单状态；未打开或 kind 不符时返回空 dict。

    优先读取统一探针；若 #2 沿用旧探针形状，则按 `quiet_repo_picker` / `obsidian_picker`
    归一化（仅补齐 open/kind/items；其余字段仍要求产品探针真实提供）。
    """
    for key in VAULT_PICKER_STATE_KEYS:
        raw = state.get(key)
        if isinstance(raw, dict):
            if raw.get("open") is not True:
                return {}
            if kind is not None and raw.get("kind") != kind:
                return {}
            return raw
    qg = state.get("quiet_gallery") or {}
    if kind == "quiet":
        raw = state.get("quiet_repo_picker")
        if isinstance(raw, dict) and qg.get("picker_open") is True:
            return _normalize_vault_picker(raw, "quiet")
    if kind == "obsidian":
        raw = state.get("obsidian_picker")
        if raw is None:
            raw = qg.get("obsidian_picker")
        if isinstance(raw, dict) and qg.get("obsidian_picker_open") is True:
            return _normalize_vault_picker(raw, "obsidian")
    return {}


def vault_picker_open(state: dict, kind: str | None = None) -> bool:
    return bool(vault_picker_state(state, kind))


def vault_picker_rect(state: dict, key: str, kind: str | None = None) -> object:
    """外部仓库表单命名矩形；优先按 Quiet/Obsidian 的现有前缀，兼容统一前缀与旧槽位。"""
    named = state.get("named_rects") or {}
    aliases: list[str] = []
    if kind in ("quiet", "obsidian"):
        prefix = "qrp" if kind == "quiet" else "obp"
        for suffix in VAULT_SUFFIX_BY_KEY.get(key, (key,)):
            aliases.append(f"{prefix}:{suffix}")
    aliases.extend(VAULT_RECT_KEYS.get(key, (key,)))
    for alias in dict.fromkeys(aliases):
        rect = named.get(alias)
        if rect_center(rect) is not None:
            return rect
    rects = state.get("rects") or {}
    if key == "first":
        legacy = "quiet_repo_picker_first" if kind == "quiet" else "obsidian_picker_first"
        candidates = [legacy]
        if kind is None:
            candidates = ["quiet_repo_picker_first", "obsidian_picker_first"]
        for name in candidates:
            rect = rects.get(name)
            if rect_center(rect) is not None:
                return rect
    if key == "dialog":
        legacy = "quiet_repo_picker" if kind == "quiet" else "obsidian_picker"
        candidates = [legacy]
        if kind is None:
            candidates = ["quiet_repo_picker", "obsidian_picker"]
        for name in candidates:
            rect = rects.get(name)
            if rect_center(rect) is not None:
                return rect
    if key == "input" and kind == "quiet":
        rect = rects.get("quiet_repo_picker_input")
        if rect_center(rect) is not None:
            return rect
    return None


def rect_centered_problem(rect: object, viewport_w: float, viewport_h: float, tol: float = 2.0) -> str:
    """返回居中偏差说明；空串表示矩形中心与视口中心对齐（容差像素）。"""
    center = rect_center(rect)
    if center is None:
        return f"矩形无效：{rect!r}"
    cx, cy = center
    tx, ty = viewport_w / 2.0, viewport_h / 2.0
    if abs(cx - tx) > tol or abs(cy - ty) > tol:
        return f"未居中：center=({cx:.1f},{cy:.1f}) 期望≈({tx:.1f},{ty:.1f}) rect={rect!r}"
    return ""


def same_shell_rect(left: object, right: object, tol: float = 1.5, width_tol: float = 1.0) -> bool:
    """两个共享接入壳矩形是否同一居中位置与宽度（容差像素）。"""
    left_center = rect_center(left)
    right_center = rect_center(right)
    if left_center is None or right_center is None:
        return False
    if not (isinstance(left, list) and len(left) == 4 and isinstance(right, list) and len(right) == 4):
        return False
    try:
        return (
            all(abs(a - b) <= tol for a, b in zip(left_center, right_center))
            and abs(float(left[2]) - float(right[2])) <= width_tol
        )
    except (TypeError, ValueError):
        return False


def rect_inside_viewport(rect: object, viewport_w: float, viewport_h: float, tol: float = 2.0) -> bool:
    """矩形是否完整落在视口内（2px 容差吸收无边框窗口的 1~2px 取整差）。"""
    if not isinstance(rect, list) or len(rect) != 4:
        return False
    try:
        x, y, w, h = (float(v) for v in rect)
    except (TypeError, ValueError):
        return False
    return (
        w > 0
        and h > 0
        and x >= -tol
        and y >= -tol
        and x + w <= viewport_w + tol
        and y + h <= viewport_h + tol
    )


def menu_layout_problem(rects: dict, keys: list[str], viewport_w: float, viewport_h: float) -> str:
    """一级菜单行：全部有真实矩形、按契约顺序自上而下且不越界；空串表示通过。"""
    prev_top: float | None = None
    for key in keys:
        rect = rects.get(key)
        if not isinstance(rect, list) or rect_center(rect) is None:
            return f"{key} 无可点击矩形：{rect!r}"
        _, y, _, _ = (float(v) for v in rect)
        if not rect_inside_viewport(rect, viewport_w, viewport_h):
            return f"{key} 越界：{rect!r} viewport={viewport_w}x{viewport_h}"
        if prev_top is not None and y <= prev_top:
            return f"{key} 顺序异常：y={y} 未大于上一行 {prev_top}"
        prev_top = y
    return ""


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

    def pump_frame(self, count: int = 1, window_id: int | None = None) -> None:
        """无焦点会话推进渲染帧：首帧偶发不推进、两帧尺寸落盘都需要主动泵帧。

        指定 window_id 时先确认该窗仍存活再切到它泵帧，避免对已关闭窗口发 frame/target
        触发驱动错误（驱动任何错误回复都会把 quit 退出码置为 1）。
        """
        if window_id is not None:
            try:
                alive = {int(w["id"]) for w in self.windows()}
            except Exception:  # noqa: BLE001
                alive = set()
            if window_id not in alive:
                return
            if self.target_id != window_id:
                try:
                    reply = self.send(f"target {window_id}", timeout=8.0, allow_fail=True)
                except Exception:  # noqa: BLE001
                    return
                if not reply.get("ok"):
                    return
                self.target_id = window_id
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
        pump_window=None,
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
                wid = pump_window(last) if pump_window is not None else None
                self.pump_frame(window_id=wid)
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
        pump: bool = True,
    ) -> dict:
        def popout_window_id(state: dict) -> int | None:
            if not isinstance(state, dict):
                return None
            wid = (state.get("window") or {}).get("window_id")
            if not wid:
                self_state = (state.get("reader_popout") or {}).get("self") or {}
                wid = self_state.get("window_id") or (self_state.get("probe") or {}).get("window_id")
            try:
                return int(wid) if wid else None
            except (TypeError, ValueError):
                return None

        return self.wait_state(
            pred,
            desc or f"popout {clip_id}",
            timeout,
            self.popout_path(clip_id),
            pump=pump,
            pump_window=popout_window_id,
        )

    def cmd(self, key: str, value: str, wait=None, desc: str = "", timeout: float = 15.0, allow_error: bool = False, pump: bool = False) -> dict:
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
            pump=pump,
        )
        err = ack.get("dev_action_error")
        if err and not allow_error:
            raise RuntimeError(f"命令失败：{key}={value[:120]} -> dev_action_error={err}")
        if wait is not None:
            ack = self.wait_state(wait, desc=desc or f"命令结果 {key}={value[:60]}", timeout=timeout, pump=pump)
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


def write_isolated_settings(work: Path, library: Path, quiet_repos: list[dict] | None = None) -> list[Path]:
    """让应用以正常（非 demo/is_fake）库模式打开隔离测试库。

    产品把 `FULLFOLD_DEMO_LIB` 视为演示态并跳过外部仓库真扫描；验收外部仓库固定入口
    必须走正常库启动路径：仅靠隔离 settings.json 的 `last` 指向隔离库，不设置 demo/fake
    环境变量。`quiet_repos` 用于预置旧版已挂载仓库配置（例如截图目录/Telegram 兼容）。
    """
    payload = {
        "last": str(library),
        "recent": [str(library)],
        "space": "clips",
        "last_seen_version": app_version(),
    }
    if quiet_repos:
        payload["quiet_repos"] = quiet_repos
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
        "note": "全部数据为合成夹具；隔离 HOME/APPDATA/LOCALAPPDATA/TMP，settings 指向隔离库（非 demo 模式，外部仓库真扫描）；external-vaults 使用工作目录内 mock quiet CLI 与隔离 HOME 的 obsidian.json、.logseq/graphs、.config/siyuan/workspace.json；不联网。",
    }
    library = work / "library"
    fixture = generate_rw_library(library)
    ext_root = work / "external"
    ext = generate_external_fixtures(ext_root)
    vault_fixtures = generate_vault_discovery_fixtures(work / "vault-discovery")
    digest_before = tree_digest(ext_root)
    state_path = work / "state.json"
    cmd_path = work / "cmd.txt"
    devtools_spec = f"space=clips;open={CHAT_IDS[0]};state={state_path};state_delay_ms=600"
    env = harness.isolated_env(
        work, library, devtools=devtools_spec, driver_size="1080x800", demo_library=False
    )
    legacy_repos = [
        {"name": "截图目录", "path": os.path.realpath(ext["screenshots"]), "kind": "screenshots"},
        {"name": "Telegram 已另存", "path": os.path.realpath(ext["tg_saved"]), "kind": "telegram"},
    ]
    settings_paths = write_isolated_settings(work, library, quiet_repos=legacy_repos)
    report.meta["legacy_repos"] = legacy_repos
    env["FULLFOLD_DEVTOOLS_STATE"] = str(state_path)
    env["FULLFOLD_DEVTOOLS_CMD"] = str(cmd_path)
    harness.assert_isolated_env(env, work, require_demo_library=False)
    # 外部仓库发现验收：默认 Quiet CLI=off/无 obsidian.json 即“未发现”；
    # 这里改指向工作目录内的 mock quiet 脚本，并用隔离 HOME 下的 obsidian.json 切换模拟仓库。
    env["FULLFOLD_QUIET_CLI"] = vault_fixtures["quiet_cli"]
    assert_quiet_mock_isolated(env, work)
    obsidian_config = write_isolated_obsidian_config(env, work, [])
    report.meta["vault_discovery"] = {
        "mock_quiet_cli": vault_fixtures["quiet_cli"],
        "isolated_obsidian_config": str(obsidian_config),
        "isolated_logseq_graphs_dir": str(isolated_logseq_graphs_dir(env, work)),
        "isolated_siyuan_workspace_json": str(isolated_siyuan_workspace_json_path(env, work)),
        "quiet_auto": vault_fixtures["quiet_auto"],
        "quiet_manual": vault_fixtures["quiet_manual"],
        "obsidian_auto": vault_fixtures["obsidian_auto"],
        "obsidian_manual": vault_fixtures["obsidian_manual"],
        "logseq_auto": vault_fixtures["logseq_auto"],
        "logseq_manual": vault_fixtures["logseq_manual"],
        "siyuan_auto": vault_fixtures["siyuan_auto"],
        "siyuan_legacy": vault_fixtures["siyuan_legacy"],
        "siyuan_manual": vault_fixtures["siyuan_manual"],
    }
    report.meta["isolated_settings"] = [str(p) for p in settings_paths]
    report.meta["only_phases"] = (getattr(args, "only", "") or "").strip() or "all"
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
        only_phases = {p.strip() for p in (getattr(args, "only", "") or "").split(",") if p.strip()}

        def run_phase(name: str, fn) -> None:
            if not only_phases or name in only_phases:
                report.phase(name, fn)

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

        run_phase("startup", phase_startup)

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

        run_phase("chat-sites", phase_chat_sites)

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
            session.cmd("popup", "reader_more", wait=lambda s: (s.get("named_rects") or {}).get("pop:reader:popout") is not None, pump=True)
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

        run_phase("details-copy", phase_details_copy)

        # ---- 打开独立阅读窗（真实阅读器更多菜单行） ----
        def open_chat_popout_via_menu() -> int:
            pop_path = session.popout_path(CHAT_IDS[0])
            if pop_path.exists():
                pop_path.unlink()
            session.target(session.main_id)
            session.cmd("popup", "reader_more", wait=lambda s: (s.get("named_rects") or {}).get("pop:reader:popout") is not None, pump=True)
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
            report.must(rect_center(self_rects.get("popout:pin")) is not None, "popout.open.rect.pin", "独立窗共享顶栏置顶按钮有真实矩形", str(self_rects.get("popout:pin")))
            single_row = [self_rects.get("popout:pin")]
            for key in ("rp:archive", "rp:more", "rp:inspector"):
                rect = popout_tool_rect(pop, key)
                single_row.append(rect)
                report.must(rect_center(rect) is not None, f"popout.open.rect.{key}", f"独立窗共享顶栏 {key} 有真实矩形", str(rect))
            if sys.platform == "darwin":
                report.must(self_rects.get("popout:close") is None, "popout.open.mac_no_close_x", "Mac 独立窗不渲染冗余关闭 X（走系统红绿灯）", str(self_rects.get("popout:close")))
                report.must(self_rects.get("popout:more") is None, "popout.open.old_more_removed", "旧自绘 popout:more 已移除，统一走共享 rp:more", str(self_rects.get("popout:more")))
            ys = [r[1] for r in single_row if isinstance(r, list) and len(r) == 4]
            report.must(len(ys) == 4 and max(ys) - min(ys) <= 1.5, "popout.open.single_row", "独立窗置顶/归档/更多/信息栏同处一条 52px 顶栏", str(ys))
            report.must(
                all(isinstance(r, list) and len(r) == 4 and 0 <= r[1] and r[1] + r[3] <= 53.0 for r in single_row),
                "popout.open.toolbar_band",
                "独立窗工具全部落在 52px 单排顶栏带内，无第二排",
                str(single_row),
            )
            if sys.platform == "darwin":
                report.must(
                    all(isinstance(r, list) and len(r) == 4 and r[0] >= 91.5 for r in single_row),
                    "popout.open.mac_traffic_safe",
                    "Mac 独立窗按钮均在红绿灯安全区右侧",
                    str([r[0] for r in single_row if isinstance(r, list) and len(r) == 4]),
                )
            report.must(pop.get("reader_popout", {}).get("self", {}).get("pinned") is False, "popout.open.unpinned", "新开独立窗未置顶", "")
            report.must(pop.get("reader_popout", {}).get("self", {}).get("has_url") is not False, "popout.open.url", "独立窗保留来源链接", "")
            session.save_state_snapshot("popout-open-main", main)
            session.save_state_snapshot("popout-open-self", pop)
            session.shot("popout-open", pop_id)
            session.main_id = int((main.get("window") or {}).get("window_id") or session.main_id)
            return pop_id

        pop_chat_id = 0
        if not only_phases or only_phases & {"multiwindow", "sync", "safe-state", "drag-compare-main", "theme-reopen"}:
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
                lambda p: rect_center(popout_tool_rect(p, "rp:more")) is not None,
                "第二窗共享工具栏矩形",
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

            # 通过第二窗自己的窗口关闭快捷键（Mac ⌘W / 非 Mac 无冗余 X）真实关闭
            pop_art_now = session.state(session.popout_path(ARTICLE1_ID))
            report.must(rect_center(popout_tool_rect(pop_art_now, "rp:more")) is not None, "multi.close_second.toolbar", "第二窗共享工具栏有真实矩形", "")
            session.target(art_window_id)
            session.key("secondary-w")
            main1 = session.wait_state(lambda s: (s.get("reader_popout") or {}).get("count") == 1, "关闭第二窗后剩 1 窗")
            report.must((main1.get("reader_popout") or {}).get("count") == 1, "multi.close_second", "真实窗口关闭快捷键关闭第二窗", "")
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
            more_rect = popout_tool_rect(pop, "rp:more")
            report.must(rect_center(more_rect) is not None, "popout.menu.more_rect", "独立窗共享 rp:more 按钮有真实矩形", str(more_rect))
            session.click_rect(more_rect, pop_chat_id, "rp:more")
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
            more_rect = popout_tool_rect(pop, "rp:more")
            session.click_rect(more_rect, pop_chat_id, "rp:more")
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

            # 尺寸与工具收纳：760×820 宽窗（图文正文）→ 420×520 窄窗
            session.target(pop_chat_id)
            session.send("resize 760 820")
            sized = session.wait_popout(
                CHAT_IDS[0],
                lambda p: saved_size_matches(p, (760.0, 820.0)),
                "独立窗 760×820 尺寸记忆",
                pump=True,
            )
            saved = sized["reader_popout"]["self"]["saved_size"]
            report.must(abs(saved[0] - 760) <= 2 and abs(saved[1] - 820) <= 2, "popout.resize.760x820", "真实 resize 后独立窗记录尺寸 760×820", str(saved))
            wide_tools = (sized.get("rects") or {}).get("reader_tools") or {}
            for key in ("rp:find", "rp:typo", "rp:annotations", "rp:translate", "rp:archive", "rp:more", "rp:inspector"):
                report.must(rect_center(wide_tools.get(key)) is not None, f"popout.wide.tool.{key}", f"760px 独立窗直接保留阅读工具 {key}", str(wide_tools.get(key)))
            session.shot("popout-760x820", pop_chat_id)
            # 同一图文样本滚到正文配图处，留存「有图有文字」实拍证据后滚回顶部。
            session.target(pop_chat_id)
            session.send("scroll 380 500 0 -900 pixel")
            session.wait(400)
            session.pump_frame(2)
            session.shot("popout-760x820-image-text", pop_chat_id)
            session.send("scroll 380 500 0 900 pixel")
            session.wait(300)
            session.pump_frame(1)

            session.target(pop_chat_id)
            session.send("resize 420 520")
            session.wait_popout(
                CHAT_IDS[0],
                lambda p: (p.get("reader_popout", {}).get("self", {}).get("saved_size") or [0, 0])[0] <= 420,
                "独立窗窄窗 420×520",
                pump=True,
            )
            # 等已收起工具的 tile_rects 过期，确保断言的是真实绘制结果。
            session.wait(180)
            narrow = session.wait_popout(
                CHAT_IDS[0],
                lambda p: saved_size_matches(p, (420.0, 520.0)),
                "独立窗窄窗尺寸稳定 420×520",
                pump=True,
            )
            narrow_saved = narrow["reader_popout"]["self"]["saved_size"]
            report.must(418 <= narrow_saved[0] <= 422 and 518 <= narrow_saved[1] <= 522, "popout.resize.420x520", "独立窗窄窗尺寸记忆 420×520", str(narrow_saved))
            report.must(bool(narrow.get("reader_chat", {}).get("present")), "popout.resize.narrow_render", "窄窗下图文正文仍渲染", "")
            narrow_tools = (narrow.get("rects") or {}).get("reader_tools") or {}
            for key in ("rp:archive", "rp:more", "rp:inspector"):
                report.must(rect_center(narrow_tools.get(key)) is not None, f"popout.narrow.tool.{key}", f"窄窗保留直接入口 {key}", str(narrow_tools.get(key)))
            report.must(rect_center(popout_tool_rect(narrow, "popout:pin")) is not None, "popout.narrow.tool.pin", "窄窗保留置顶直接入口", "")
            for key in ("rp:find", "rp:typo", "rp:translate", "rp:annotations"):
                report.must(rect_center(narrow_tools.get(key)) is None, f"popout.narrow.hidden.{key}", f"窄窗工具栏真正收起次要工具 {key}", str(narrow_tools.get(key)))
            session.shot("popout-420x520", pop_chat_id)

            # 窄窗共享更多：按文章能力保留收起的阅读入口，点击排版后弹层不被随即关闭。
            more_narrow = popout_tool_rect(narrow, "rp:more")
            session.click_rect(more_narrow, pop_chat_id, "rp:more narrow")
            menu_narrow = session.wait_popout(
                CHAT_IDS[0],
                lambda p: p.get("reader_popout", {}).get("self", {}).get("menu_open") is True,
                "窄窗独立窗菜单打开",
                pump=True,
            )
            named_narrow = menu_narrow.get("named_rects") or {}
            for key in ("pop:reader:typo", "pop:reader:translate", "pop:reader:annotations", "pop:popout:locate", "pop:popout:origin"):
                report.must(rect_center(named_narrow.get(key)) is not None, f"popout.narrow.menu.{key}", f"窄窗更多菜单保留 {key}", str(named_narrow.get(key)))
            report.must(named_narrow.get("pop:reader:popout") is None, "popout.narrow.menu.no_repopout", "独立窗菜单不再出现再开独立窗", str(named_narrow.get("pop:reader:popout")))
            session.shot("popout-420x520-menu", pop_chat_id)
            session.click_rect(named_narrow.get("pop:reader:typo"), pop_chat_id, "pop:reader:typo narrow")
            session.wait_popout(
                CHAT_IDS[0],
                lambda p: p.get("reader_typography_open") is True
                and p.get("reader_popout", {}).get("self", {}).get("menu_open") is False,
                "窄窗点击排版后弹层保持打开",
                pump=True,
            )
            session.wait_popout(CHAT_IDS[0], lambda p: p.get("reader_typography_open") is True, "排版弹层未被随即关闭", pump=True)
            session.shot("popout-420x520-typo", pop_chat_id)
            report.add("popout.narrow.typo_stays_open", "窄窗更多菜单点排版后弹层保持打开", "pass")
            session.target(pop_chat_id)
            session.key("escape")
            session.wait_popout(CHAT_IDS[0], lambda p: p.get("reader_typography_open") is False, "Esc 只关闭排版弹层", pump=True)
            report.add("popout.narrow.typo_escape", "Esc 只关闭独立窗排版弹层", "pass")

            session.target(pop_chat_id)
            session.send("resize 760 720")
            session.wait_popout(
                CHAT_IDS[0],
                lambda p: saved_size_matches(p, (760.0, 720.0)),
                "独立窗恢复到 760×720",
                pump=True,
            )
            # 切回主窗环境

        run_phase("multiwindow", phase_multiwindow)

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

        run_phase("sync", phase_sync)

        def phase_safe_state() -> None:
            def rendered_safe(state: dict, name: str) -> bool:
                self_state = (state.get("reader_popout") or {}).get("self") or {}
                probe = self_state.get("probe") or {}
                return self_state.get("safe_state") == name and probe.get("safe_state") == name

            def centered_close_ready(state: dict) -> bool:
                rect = (state.get("named_rects") or {}).get("popout:safe:close")
                center = rect_center(rect)
                self_state = (state.get("reader_popout") or {}).get("self") or {}
                vp = (self_state.get("probe") or {}).get("viewport") or {}
                try:
                    vw = float(vp.get("w") or 0.0)
                except (TypeError, ValueError):
                    return False
                return center is not None and vw > 0.0 and abs(center[0] - vw / 2.0) <= 4.0

            # art2 独立窗安全态：trash → restore → trash → purge → close
            session.cmd("popout", f"open:{ARTICLE2_ID}", wait=lambda s: (s.get("reader_popout") or {}).get("count") == 2)
            main = session.wait_state(lambda s: (s.get("reader_popout") or {}).get("count") == 2, "安全态独立窗打开")
            art2_entry = next(w for w in main["reader_popout"]["windows"] if w.get("clip_id") == ARTICLE2_ID)
            art2_window = int(art2_entry["window_id"])
            session.wait_popout(ARTICLE2_ID, lambda p: p.get("reader_popout", {}).get("self", {}).get("clip_ready") is True, "安全态独立窗状态")

            session.cmd("popout", f"trash:{ARTICLE2_ID}")
            trashed = session.wait_popout(
                ARTICLE2_ID,
                lambda p: rendered_safe(p, "trashed")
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
                lambda p: rendered_safe(p, "alive")
                and p.get("reader_popout", {}).get("self", {}).get("clip_ready") is True,
                "点击恢复后安全态回到 alive",
                timeout=20.0,
            )
            report.must(restored["reader_popout"]["self"].get("safe_state") == "alive", "safe.restore.state", "真实点击恢复到图库后独立窗回到 alive", "")
            session.shot("popout-restored", art2_window)
            session.wait_state(lambda s: s.get("total") == 11, "恢复后主列表回到 11 条")

            session.cmd("popout", f"trash:{ARTICLE2_ID}")
            session.wait_popout(ARTICLE2_ID, lambda p: rendered_safe(p, "trashed"), "再次移入回收站")
            session.wait_state(lambda s: s.get("total") == 10, "再次移入回收站后主列表剩 10 条")
            session.cmd("popout", f"purge:{ARTICLE2_ID}", wait=lambda s: True)
            session.cmd("dialog", "confirm", wait=lambda s: True)
            purged = session.wait_popout(
                ARTICLE2_ID,
                lambda p: rendered_safe(p, "purged")
                and rect_center((p.get("named_rects") or {}).get("popout:safe:close")) is not None
                and centered_close_ready(p),
                "彻底删除后独立窗进入 purged 安全态",
                timeout=20.0,
            )
            report.must(purged["reader_popout"]["self"].get("safe_state") == "purged", "safe.purge.state", "彻底删除后独立窗进入 purged 安全态", "")
            report.must(purged["reader_popout"]["self"].get("safe_actions", {}).get("restore") is False, "safe.purge.no_restore", "purged 态不提供恢复按钮", str(purged["reader_popout"]["self"].get("safe_actions")))
            report.must(rect_center((purged.get("named_rects") or {}).get("popout:safe:close")) is not None, "safe.purge.close_rect", "purged 态关闭按钮有真实矩形", "")
            session.save_state_snapshot("safe-purged", purged)
            session.shot("popout-purged", art2_window)

            session.click_named(purged, "popout:safe:close", art2_window)
            session.target(session.main_id)
            after = session.wait_state(lambda s: (s.get("reader_popout") or {}).get("count") == 1, "关闭 purged 独立窗", pump=True)
            report.must((after.get("reader_popout") or {}).get("count") == 1, "safe.close", "真实点击关闭 purged 独立窗后仅剩 chat 窗", "")
            report.must(after.get("opened") == CHAT_IDS[0] or (after.get("reader_chat") or {}).get("present") is True, "safe.main_regression", "主窗仍停留在可读条目且状态正常", str(after.get("opened")))

        run_phase("safe-state", phase_safe_state)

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

        run_phase("drag-compare-main", phase_drag_compare_and_main)

        def phase_theme_reopen() -> None:
            # 主窗主题持久化后新开独立窗应加载为深色；再关窗恢复浅色。
            session.target(session.main_id)
            session.cmd("theme", "dark", wait=lambda s: s.get("theme") == "dark")
            session.wait_state(lambda s: s.get("theme") == "dark", "主窗深色（新开独立窗用）")
            session.cmd("popup", "reader_more", wait=lambda s: rect_center((s.get("named_rects") or {}).get("pop:reader:popout")) is not None, pump=True)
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
                and rect_center(popout_tool_rect(p, "rp:more")) is not None,
                "新开独立窗加载深色主题",
                timeout=20.0,
            )
            report.must((((pop_dark.get("reader_popout") or {}).get("self") or {}).get("theme") or pop_dark.get("theme")) == "dark", "popout.theme.dark_reopen", "主窗保存深色后新开独立窗为深色主题", str(pop_dark.get("theme")))
            report.must(any(h.get("quote") == HIGHLIGHT_QUOTE for h in (pop_dark.get("reader_annotation") or {}).get("highlights") or []), "popout.theme.dark_reopen.data", "重开独立窗仍带此前同步的高亮", "")
            session.save_state_snapshot("popout-dark-reopen", pop_dark)
            session.shot("popout-dark-reopen", dark_window)
            session.target(dark_window)
            session.key("secondary-w")
            session.wait_state(lambda s: (s.get("reader_popout") or {}).get("count") == 0, "关闭深色独立窗")
            session.target(session.main_id)
            session.cmd("theme", "light", wait=lambda s: s.get("theme") == "light")
            session.wait_state(lambda s: s.get("theme") == "light", "主窗恢复浅色")
            session.shot("main-light-final", session.main_id)
            report.add("popout.theme.light_restored", "独立窗关闭后主窗恢复浅色", "pass")

        run_phase("theme-reopen", phase_theme_reopen)

        def phase_external() -> None:
            def wait_ext(pred, desc: str = "", timeout: float = 15.0) -> dict:
                return session.wait_state(pred, desc, timeout=timeout, pump=True)

            def cmd_ext(key: str, value: str, wait=None, desc: str = "", timeout: float = 15.0, allow_error: bool = False) -> dict:
                return session.cmd(key, value, wait=wait, desc=desc, timeout=timeout, allow_error=allow_error, pump=True)

            session.target(session.main_id)
            cmd_ext("space", "gallery", wait=lambda s: s.get("space") == "gallery")
            wait_ext(lambda s: s.get("space") == "gallery" and s.get("total") == 2, "外部仓库验收进入图库空间")

            apple_supported = sys.platform == "darwin"
            menu_keys = external_add_menu_keys(apple_supported)
            mount_entries = ("logseq", "siyuan", "folder")

            def viewport_size(state: dict) -> tuple[float, float]:
                vp = state.get("viewport") or {}
                return float(vp.get("w") or 1080.0), float(vp.get("h") or 800.0)

            def external_menu_open(desc: str = "外部仓库 + 菜单打开") -> dict:
                ready = wait_ext(
                    lambda s: s.get("popup") != "external-add",
                    "外部仓库一级菜单处于收起态",
                    timeout=4.0,
                )
                sidebar = (ready.get("rects") or {}).get("sidebar_external_add")
                if rect_center(sidebar) is None:
                    ready = wait_ext(
                        lambda s: rect_center((s.get("rects") or {}).get("sidebar_external_add")) is not None,
                        "侧栏外部仓库 + 按钮矩形",
                    )
                    sidebar = (ready.get("rects") or {}).get("sidebar_external_add")
                session.click_rect(sidebar, session.main_id, "sidebar_external_add")
                return wait_ext(
                    lambda s: s.get("popup") == "external-add"
                    and all(rect_center((s.get("named_rects") or {}).get(key)) is not None for key in menu_keys),
                    desc,
                )

            def mount_via_menu(preset: str, desc: str = "") -> dict:
                menu = external_menu_open(desc or f"打开外部仓库 + 菜单进入 {preset}")
                session.click_named(menu, MOUNT_PRESET_MENU_KEY[preset], session.main_id)
                return wait_ext(
                    lambda s: mount_dialog_ready(s, preset),
                    desc or f"一级菜单真实点击进入 {preset} 固定类型弹窗",
                )

            def mount_rect(state: dict, key: str) -> list | None:
                rects = (state.get("external_mount") or {}).get("rects") or {}
                rect = rects.get(key)
                if isinstance(rect, list) and rect_center(rect) is not None:
                    return rect
                named = (state.get("named_rects") or {}).get(key)
                return named if isinstance(named, list) else None

            def mount_dialog_ready(s: dict, preset: str) -> bool:
                mount = s.get("external_mount") or {}
                return (
                    s.get("popup") != "external-add"
                    and mount.get("open") is True
                    and mount.get("preset") == preset
                    and mount.get("preset_kind") == preset
                    and rect_center((mount.get("rects") or {}).get("mount:dialog")) is not None
                )

            def assert_dialog_surface(state: dict, preset: str, tag: str) -> list:
                mount = state.get("external_mount") or {}
                report.must(mount.get("open") is True, f"ext.{tag}.open", "挂载弹窗已打开", "")
                report.must(
                    mount.get("preset") == preset and mount.get("preset_kind") == preset,
                    f"ext.{tag}.fixed_type",
                    f"一级菜单入口固定为 {preset} 类型",
                    f"preset={mount.get('preset')} kind={mount.get('preset_kind')}",
                )
                notice = str(mount.get("readonly_notice") or "")
                report.must(bool(notice) and "只读" in notice, f"ext.{tag}.readonly", "只读声明存在", notice)
                title = str(mount.get("title") or "")
                hint = str(mount.get("hint") or "")
                report.must(bool(title.strip()), f"ext.{tag}.title", "弹窗按固定类型显示标题", title)
                report.must(bool(hint.strip()), f"ext.{tag}.hint", "弹窗保留来源必要提示", hint)
                for key in MOUNT_DIALOG_REQUIRED_RECTS:
                    rect = mount_rect(state, key)
                    report.must(rect_center(rect) is not None, f"ext.{tag}.rect.{key}", f"弹窗控件 {key} 有真实矩形", str(rect))
                named = state.get("named_rects") or {}
                rects = mount.get("rects") or {}
                for key in MOUNT_DIALOG_REMOVED_RECTS:
                    report.must(
                        rect_center(rects.get(key)) is None and rect_center(named.get(key)) is None,
                        f"ext.{tag}.removed.{key}",
                        f"已删除控件 {key} 不再渲染",
                        f"rects={rects.get(key)} named={named.get(key)}",
                    )
                dialog_rect = mount_rect(state, "mount:dialog") or []
                vw, vh = viewport_size(state)
                report.must(
                    len(dialog_rect) == 4 and 419.0 <= float(dialog_rect[2]) <= 421.0,
                    f"ext.{tag}.width420",
                    "挂载弹窗宽度为 420px",
                    str(dialog_rect),
                )
                report.must(
                    rect_inside_viewport(dialog_rect, vw, vh),
                    f"ext.{tag}.onscreen",
                    "挂载弹窗完整位于窗口内",
                    f"{dialog_rect} viewport={vw}x{vh}",
                )
                return dialog_rect

            # 1) 真实点击侧栏外部仓库 + 打开一级菜单：条目齐全、顺序、视口内、截图
            menu_state = external_menu_open("真实点击侧栏外部仓库 + 打开一级菜单")
            menu_rects = menu_state.get("named_rects") or {}
            for key in menu_keys:
                report.must(rect_center(menu_rects.get(key)) is not None, f"ext.menu.row.{key}", f"一级菜单条目 {key} 有真实矩形", str(menu_rects.get(key)))
            removed_rows = [key for key in EXTERNAL_ADD_MENU_REMOVED_KEYS if rect_center(menu_rects.get(key)) is not None]
            report.must(not removed_rows, "ext.menu.removed", "一级菜单不再出现已移除的截图目录/Telegram 入口", str(removed_rows))
            vw, vh = viewport_size(menu_state)
            problem = menu_layout_problem(menu_rects, menu_keys, vw, vh)
            report.must(problem == "", "ext.menu.layout", "一级菜单条目按契约顺序自上而下且不越界", problem)
            session.shot("ext-add-menu", session.main_id)

            # 2) 真实点击每个挂载入口进入对应固定类型弹窗；精简后的弹窗只留必要控件
            for ix, preset in enumerate(mount_entries):
                opened_menu = menu_state if ix == 0 else external_menu_open(f"打开外部仓库 + 菜单进入 {preset}")
                session.click_named(opened_menu, MOUNT_PRESET_MENU_KEY[preset], session.main_id)
                state = wait_ext(
                    lambda s, p=preset: mount_dialog_ready(s, p),
                    f"一级菜单点击进入 {preset} 固定类型弹窗",
                )
                report.must((state.get("popup") or "") != "external-add", f"ext.entry.{preset}.menu_closed", f"点击 {preset} 菜单行后一级菜单收起", str(state.get("popup")))
                assert_dialog_surface(state, preset, f"entry.{preset}")
                session.shot(f"mount-fixed-{preset}", session.main_id)
                session.key("escape")
                closed = wait_ext(
                    lambda s: (s.get("external_mount") or {}).get("open") is False,
                    f"{preset} 弹窗根焦点 Esc 关闭",
                    timeout=4.0,
                )
                if preset == "logseq":
                    report.must((closed.get("external_mount") or {}).get("open") is False, "ext.escape.root_focus", "根焦点按 Esc 关闭挂载弹窗", "")

            # 3) 名称输入框聚焦 Esc 关闭 + 关闭后焦点归还根层（secondary-k 打开应用内搜索）
            input_state = mount_via_menu("logseq", "从一级菜单重新打开 Logseq 弹窗验证输入框 Esc")
            name_box = (input_state.get("named_rects") or {}).get("mount:name")
            report.must(isinstance(name_box, list) and len(name_box) == 4, "ext.name.box", "名称输入框有真实矩形", str(name_box))
            # 探针挂在整行容器上；真实点击占位文字所在的输入区左侧（容器中心空白处不保证命中输入控件）。
            session.click_rect(
                [float(name_box[0]) + 32.0, float(name_box[1]), 4.0, float(name_box[3])],
                session.main_id,
                "mount:name input",
            )
            wait_ext(lambda s: (s.get("external_mount") or {}).get("name_focused") is True, "名称输入框聚焦")
            session.key("escape")
            esc_input = wait_ext(
                lambda s: (s.get("external_mount") or {}).get("open") is False,
                "输入框聚焦 Esc 关闭挂载弹窗",
                timeout=4.0,
            )
            report.must((esc_input.get("external_mount") or {}).get("open") is False, "ext.escape.input_focus", "名称输入框聚焦时 Esc 关闭挂载弹窗", "")
            session.target(session.main_id)
            session.key("secondary-k")
            restored = wait_ext(lambda s: s.get("panel_open") is True, "挂载弹窗关闭后还焦根层", timeout=4.0)
            report.must(restored.get("panel_open") is True, "ext.dialog.focus_restore", "关闭挂载弹窗后焦点归还根层（secondary-k 打开应用内搜索）", "")
            session.key("escape")
            wait_ext(lambda s: s.get("panel_open") is False, "收起还焦验证搜索面板", timeout=4.0)

            # 4) 浅/深主题与 1040×660 窄窗：弹窗和一级菜单都完整不越界
            dialog = mount_via_menu("logseq", "从一级菜单打开 Logseq 弹窗继续浅深与窄窗验收")
            assert_dialog_surface(dialog, "logseq", "dialog.light")
            session.shot("mount-dialog-light", session.main_id)
            session.target(session.main_id)
            cmd_ext("theme", "dark", wait=lambda s: s.get("theme") == "dark")
            dark = wait_ext(lambda s: s.get("theme") == "dark", "挂载弹窗深色主题")
            report.must((dark.get("external_mount") or {}).get("open") is True, "ext.dialog.dark_open", "深色下弹窗保持打开", "")
            session.shot("mount-dialog-dark", session.main_id)
            cmd_ext("theme", "light", wait=lambda s: s.get("theme") == "light")
            wait_ext(lambda s: s.get("theme") == "light", "挂载弹窗浅色主题")
            session.target(session.main_id)
            session.send("resize 1040 660")
            narrow = wait_ext(
                lambda s: 1038.0 <= float((s.get("viewport") or {}).get("w") or 0.0) <= 1042.0
                and 500.0 <= float((s.get("viewport") or {}).get("h") or 0.0) <= 700.0
                and mount_dialog_ready(s, "logseq"),
                "窄窗 1040×660 弹窗",
            )
            narrow_rect = mount_rect(narrow, "mount:dialog") or []
            nvw, nvh = viewport_size(narrow)
            report.must(
                len(narrow_rect) == 4
                and 410.0 <= float(narrow_rect[2]) <= 421.0
                and rect_inside_viewport(narrow_rect, nvw, nvh),
                "ext.dialog.narrow",
                "1040×660 窄窗下 420px 弹窗仍完整不越界",
                f"{narrow_rect} viewport={nvw}x{nvh}",
            )
            session.shot("mount-dialog-narrow", session.main_id)
            session.key("escape")
            wait_ext(lambda s: (s.get("external_mount") or {}).get("open") is False, "窄窗 Esc 关闭弹窗", timeout=4.0)
            narrow_menu = external_menu_open("窄窗真实点击 + 打开外部仓库一级菜单")
            nmw, nmh = viewport_size(narrow_menu)
            nmenu_problem = menu_layout_problem(narrow_menu.get("named_rects") or {}, menu_keys, nmw, nmh)
            report.must(nmenu_problem == "", "ext.menu.narrow", "1040×660 窄窗一级菜单条目齐全、顺序正确且不越界", nmenu_problem)
            session.shot("external-add-menu-narrow", session.main_id)
            session.click_named(narrow_menu, MOUNT_PRESET_MENU_KEY["logseq"], session.main_id)
            wait_ext(lambda s: mount_dialog_ready(s, "logseq"), "窄窗一级菜单点击重开 Logseq 弹窗")
            session.send("resize 1080 800")
            dialog = wait_ext(
                lambda s: float((s.get("viewport") or {}).get("w") or 0.0) >= 1078.0 and mount_dialog_ready(s, "logseq"),
                "恢复窗口尺寸",
            )
            restored_rect = mount_rect(dialog, "mount:dialog") or []
            rvw, rvh = viewport_size(dialog)
            report.must(
                rect_inside_viewport(restored_rect, rvw, rvh),
                "ext.dialog.restored_onscreen",
                "恢复窗口尺寸后弹窗仍在窗口内",
                f"{restored_rect} viewport={rvw}x{rvh}",
            )

            # 注入路径 + 真实点击「选择」按钮（走真实校验/解析）
            logseq_assets = os.path.realpath(ext["logseq_assets"])
            cmd_ext("mount", f"inject:{ext['logseq_vault']}", wait=lambda s: (s.get("external_mount") or {}).get("pending_pick") == ext["logseq_vault"])
            session.click_named(session.state(), "mount:choose", session.main_id)
            resolved = wait_ext(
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
            submitted = wait_ext(
                lambda s: (s.get("external_mount") or {}).get("open") is False
                and any(r.get("kind") == "logseq" and r.get("path") == logseq_assets for r in (s.get("quiet_gallery") or {}).get("repos") or []),
                "提交 Logseq 挂载",
                timeout=20.0,
            )
            logseq_repo = next(r for r in submitted["quiet_gallery"]["repos"] if r.get("kind") == "logseq" and r.get("path") == logseq_assets)
            logseq_id = logseq_repo["id"]
            ready = wait_ext(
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

            # 2) 错误态：Logseq 无 assets / 非库 / assets 越界链接 / SiYuan 内部目录+缺 assets
            def mount_error_case(cid: str, preset: str, path: str, error_name: str, expected_msg_part: str, screenshot: str = "") -> None:
                mount_via_menu(preset, f"一级菜单进入 {preset} 错误态弹窗")
                cmd_ext("mount", f"pick:{path}", wait=lambda s: (s.get("external_mount") or {}).get("error") == error_name)
                state = wait_ext(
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
                cmd_ext("mount", "cancel", wait=lambda s: (s.get("external_mount") or {}).get("open") is False)
                after = wait_ext(lambda s: (s.get("external_mount") or {}).get("open") is False, "取消关闭挂载弹窗")
                report.must(all(r.get("path") not in (os.path.realpath(path), path) for r in (after.get("quiet_gallery") or {}).get("repos") or []), f"{cid}.no_repo", "错误路径未产生挂载", "")

            mount_error_case("ext.err.logseq_bad", "logseq", ext["legacy_folder"], "LogseqNotVault", "不像 Logseq", "mount-error-logseq")
            mount_error_case("ext.err.logseq_missing", "logseq", ext["logseq_no_assets"], "LogseqAssetsMissing", "assets")
            if ext.get("symlinks"):
                mount_error_case("ext.err.logseq_symlink", "logseq", ext["logseq_escape_vault"], "SymlinkEscape", "链接")
            else:
                report.skip("ext.err.logseq_symlink", "Logseq assets 越界链接拒绝", "当前平台未能创建符号链接")
            mount_error_case("ext.err.siyuan_internal", "siyuan", ext["siyuan_storage"], "SiYuanInternalDir", "内部数据")
            mount_error_case("ext.err.siyuan_missing", "siyuan", ext["siyuan_bad"], "SiYuanAssetsMissing", "data/assets")

            # 3) SiYuan / 本机文件夹固定入口正常挂载
            def mount_happy(cid: str, preset: str, path: str, expected_root: str, expected_kind: str, expected_count: int, custom_name: str = "", screenshot: str = "") -> dict:
                mount_via_menu(preset, f"一级菜单进入 {preset} 正常挂载弹窗")
                if custom_name:
                    cmd_ext("mount", f"pick:{path}", wait=lambda s: (s.get("external_mount") or {}).get("resolved") is True)
                    cmd_ext("mount", f"name:{custom_name}", wait=lambda s: True)
                    state = session.state()
                    name = custom_name
                else:
                    cmd_ext("mount", f"pick:{path}", wait=lambda s: (s.get("external_mount") or {}).get("resolved") is True and (s.get("external_mount") or {}).get("scan_root") == expected_root)
                    state = wait_ext(lambda s: (s.get("external_mount") or {}).get("scan_root") == expected_root, f"解析 {expected_kind}")
                    name = state["external_mount"]["default_name"]
                mount = state["external_mount"]
                report.must(mount.get("scan_root") == expected_root and mount.get("preset_kind") == expected_kind, cid, f"{expected_kind} 固定入口解析扫描根", str(mount.get("scan_root")))
                report.must(mount.get("can_submit") is True, f"{cid}.ready", f"{expected_kind} 可提交", "")
                if screenshot:
                    session.shot(screenshot, session.main_id)
                cmd_ext("mount", "submit", wait=lambda s: (s.get("external_mount") or {}).get("open") is False and any(r.get("kind") == expected_kind and r.get("path") == expected_root for r in (s.get("quiet_gallery") or {}).get("repos") or []), desc=f"提交 {expected_kind}")
                submitted = wait_ext(
                    lambda s: (s.get("external_mount") or {}).get("open") is False
                    and any(r.get("kind") == expected_kind and r.get("path") == expected_root for r in (s.get("quiet_gallery") or {}).get("repos") or []),
                    f"{expected_kind} 仓库登记",
                    timeout=20.0,
                )
                repo = next(r for r in submitted["quiet_gallery"]["repos"] if r.get("kind") == expected_kind and r.get("path") == expected_root)
                rid = repo["id"]
                ready = wait_ext(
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
            # 空目录：挂载本机文件夹入口允许解析提交，扫描 0 张并显示空态；随后移除
            mount_via_menu("folder", "一级菜单进入挂载本机文件夹（空目录）")
            cmd_ext("mount", f"pick:{ext['empty_dir']}", wait=lambda s: (s.get("external_mount") or {}).get("resolved") is True)
            empty_resolved = wait_ext(lambda s: (s.get("external_mount") or {}).get("resolved") is True, "空目录解析")
            report.must(empty_resolved["external_mount"].get("can_submit") is True, "ext.empty.resolved", "空目录在本机文件夹入口下可解析（不崩溃）", "")
            empty_name = empty_resolved["external_mount"]["default_name"]
            cmd_ext("mount", "submit", wait=lambda s: any(r.get("name") == empty_name and r.get("path") == os.path.realpath(ext["empty_dir"]) for r in (s.get("quiet_gallery") or {}).get("repos") or []))
            empty_submitted = wait_ext(lambda s: any(r.get("path") == os.path.realpath(ext["empty_dir"]) for r in (s.get("quiet_gallery") or {}).get("repos") or []), "空目录仓库出现")
            empty_repo = next(r for r in empty_submitted["quiet_gallery"]["repos"] if r.get("path") == os.path.realpath(ext["empty_dir"]))
            wait_ext(
                lambda s: (s.get("quiet_gallery") or {}).get("loaded_repo") == empty_repo["id"]
                and (s.get("quiet_gallery") or {}).get("total") == 0,
                "空目录扫描 0 张",
                timeout=20.0,
            )
            report.add("ext.empty.scan", "空目录挂载扫描 0 张且不崩溃", "pass")
            session.shot("external-empty", session.main_id)
            cmd_ext("ext_repo", f"remove:{empty_repo['id']}", wait=lambda s: all(r.get("id") != empty_repo["id"] for r in (s.get("quiet_gallery") or {}).get("repos") or []))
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
                mount_via_menu("folder", f"一级菜单进入挂载本机文件夹（重复变体 {label}）")
                cmd_ext("mount", f"pick:{variant}", wait=lambda s: (s.get("external_mount") or {}).get("resolved") is True)
                resolved = wait_ext(
                    lambda s: (s.get("external_mount") or {}).get("resolved") is True
                    and (s.get("external_mount") or {}).get("scan_root") == logseq_assets,
                    f"重复变体解析 {label}",
                )
                report.must(resolved["external_mount"].get("scan_root") == logseq_assets, f"ext.dup.{label}.resolve", f"重复变体 {label} 规范到同一物理目录", str(resolved["external_mount"].get("scan_root")))
                cmd_ext("mount", "submit", wait=lambda s: (s.get("external_mount") or {}).get("open") is False, desc=f"提交重复变体 {label}")
                duplicate = wait_ext(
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
            cmd_ext("ext_repo", f"select:{logseq_id}", wait=lambda s: (s.get("quiet_gallery") or {}).get("loaded_repo") == logseq_id and (s.get("quiet_gallery") or {}).get("phase") == "ready")
            logseq_ready = wait_ext(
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
                    cmd_ext("ext_repo", f"retry:{logseq_id}", wait=lambda s: (s.get("quiet_gallery") or {}).get("offline_notice") is not None, desc="权限丢失触发离线保留列表")
                    offline = wait_ext(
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
                    recovered = wait_ext(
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
            cmd_ext("ext_repo", f"remove:{logseq_id}", wait=lambda s: all(r.get("id") != logseq_id for r in (s.get("quiet_gallery") or {}).get("repos") or []))
            removed = wait_ext(lambda s: all(r.get("id") != logseq_id for r in (s.get("quiet_gallery") or {}).get("repos") or []), "断开 Logseq 仓库")
            report.must(all(r.get("id") != logseq_id for r in removed["quiet_gallery"]["repos"]), "ext.disconnect", "断开动作移除仓库登记", "")
            mount_via_menu("logseq", "一级菜单进入 Logseq 弹窗重新挂载")
            cmd_ext("mount", f"pick:{ext['logseq_assets']}", wait=lambda s: (s.get("external_mount") or {}).get("resolved") is True and (s.get("external_mount") or {}).get("scan_root") == logseq_assets)
            cmd_ext("mount", "submit", wait=lambda s: any(r.get("kind") == "logseq" and r.get("path") == logseq_assets for r in (s.get("quiet_gallery") or {}).get("repos") or []))
            reconnected = wait_ext(
                lambda s: any(r.get("kind") == "logseq" and r.get("path") == logseq_assets for r in (s.get("quiet_gallery") or {}).get("repos") or [])
                and (s.get("quiet_gallery") or {}).get("phase") == "ready",
                "重新挂载成功",
                timeout=20.0,
            )
            report.must(any(r.get("kind") == "logseq" for r in reconnected["quiet_gallery"]["repos"]), "ext.reconnect", "断开后重新挂载成功", "")
            # 清理：关闭仓库（断开当前）
            new_logseq = next(r for r in reconnected["quiet_gallery"]["repos"] if r.get("kind") == "logseq")
            cmd_ext("ext_repo", f"remove:{new_logseq['id']}", wait=lambda s: all(r.get("id") != new_logseq["id"] for r in (s.get("quiet_gallery") or {}).get("repos") or []))
            wait_ext(lambda s: all(r.get("id") != new_logseq["id"] for r in (s.get("quiet_gallery") or {}).get("repos") or []), "清理重新挂载仓库")
            session.save_state_snapshot("external-final", session.state())

            # 6.5) 旧配置兼容：预置 settings 中的截图目录/Telegram 旧挂载仍载入且可只读浏览
            legacy_expected = {
                "screenshots": (os.path.realpath(ext["screenshots"]), ext["expected"]["screenshots"]),
                "telegram": (os.path.realpath(ext["tg_saved"]), ext["expected"]["telegram"]),
            }
            for kind, (expected_root, expected_count) in legacy_expected.items():
                legacy_state = wait_ext(
                    lambda s, k=kind, root=expected_root: any(
                        r.get("kind") == k and r.get("path") == root
                        for r in (s.get("quiet_gallery") or {}).get("repos") or []
                    ),
                    f"旧配置 {kind} 仓库仍在侧栏",
                )
                legacy_repo = next(
                    r for r in legacy_state["quiet_gallery"]["repos"]
                    if r.get("kind") == kind and r.get("path") == expected_root
                )
                legacy_ready = cmd_ext(
                    "ext_repo",
                    f"select:{legacy_repo['id']}",
                    wait=lambda s, rid=legacy_repo["id"], n=expected_count: (s.get("quiet_gallery") or {}).get("loaded_repo") == rid
                    and (s.get("quiet_gallery") or {}).get("phase") == "ready"
                    and (s.get("quiet_gallery") or {}).get("total") == n,
                    desc=f"旧配置 {kind} 仓库只读扫描",
                )
                report.must(
                    (legacy_ready.get("quiet_gallery") or {}).get("total") == expected_count,
                    f"ext.legacy.{kind}.scan",
                    f"旧配置 {kind} 挂载可只读浏览 {expected_count} 张图",
                    str((legacy_ready.get("quiet_gallery") or {}).get("total")),
                )
            session.shot("external-legacy-repos", session.main_id)

            # 7) 只读无副作用：源目录逐文件 sha256/mtime/mode 不变、无新文件
            digest_after = tree_digest(ext_root)
            report.must(digest_after == digest_before, "ext.readonly.digest", "全部外部夹具目录内容/权限/mtime 未被修改", f"entries={len(digest_after)} vs {len(digest_before)}")

        run_phase("external-mount", phase_external)

        def phase_external_vaults() -> None:
            """Quiet / Obsidian / Logseq 文件版 / 思源接入弹窗的定向验证。

            发现全部走隔离环境：mock quiet CLI 的 folders.json、隔离 HOME 下的
            obsidian.json、`.logseq/graphs/*.transit` 文件名与 `.config/siyuan/workspace.json`；
            手选通过 `mount=inject:<path>` 替代原生选择框后再真实点击手动选择/接入按钮，
            不接触真实配置与目录，也不调系统授权或原生文件选择框。
            """
            def wait_ext(pred, desc: str = "", timeout: float = 15.0) -> dict:
                return session.wait_state(pred, desc, timeout=timeout, pump=True)

            def cmd_ext(key: str, value: str, wait=None, desc: str = "", timeout: float = 15.0, allow_error: bool = False) -> dict:
                return session.cmd(key, value, wait=wait, desc=desc, timeout=timeout, allow_error=allow_error, pump=True)

            def viewport_size(state: dict) -> tuple[float, float]:
                vp = state.get("viewport") or {}
                return float(vp.get("w") or 1080.0), float(vp.get("h") or 800.0)

            def repo_for(state: dict, kind: str, path: str) -> dict | None:
                target = os.path.realpath(path)
                for repo in (state.get("quiet_gallery") or {}).get("repos") or []:
                    if repo.get("kind") == kind and os.path.realpath(str(repo.get("path") or "")) == target:
                        return repo
                return None

            def open_menu(desc: str) -> dict:
                ready = wait_ext(lambda s: s.get("popup") != "external-add", "外部仓库一级菜单收起态", timeout=4.0)
                sidebar = (ready.get("rects") or {}).get("sidebar_external_add")
                if rect_center(sidebar) is None:
                    ready = wait_ext(lambda s: rect_center((s.get("rects") or {}).get("sidebar_external_add")) is not None, "侧栏外部仓库 + 按钮矩形")
                    sidebar = (ready.get("rects") or {}).get("sidebar_external_add")
                session.click_rect(sidebar, session.main_id, "sidebar_external_add")
                return wait_ext(
                    lambda s: s.get("popup") == "external-add"
                    and all(
                        rect_center((s.get("named_rects") or {}).get(k)) is not None
                        for k in ("ext_add:quiet", "ext_add:obsidian", "ext_add:logseq", "ext_add:siyuan")
                    ),
                    desc,
                )

            def open_vault(kind: str, desc: str = "") -> dict:
                key = "ext_add:quiet" if kind == "quiet" else "ext_add:obsidian"
                menu = open_menu(desc or f"外部仓库 + 菜单打开 {kind} 旧入口")
                session.click_named(menu, key, session.main_id)
                return wait_ext(
                    lambda s: s.get("popup") != "external-add"
                    and vault_picker_open(s, kind)
                    and vault_picker_state(s, kind).get("loading") is False,
                    desc or f"{kind} 表单完成自动发现",
                )

            def wait_closed(kind: str, desc: str, timeout: float = 8.0) -> dict:
                return wait_ext(lambda s: not vault_picker_open(s, kind), desc, timeout=timeout)

            def focus_return_check(kind: str, tag: str) -> None:
                session.key("secondary-k")
                restored = wait_ext(lambda s: s.get("panel_open") is True, f"{tag} 关闭后还焦根层", timeout=4.0)
                report.must(restored.get("panel_open") is True, f"ext_vault.{kind}.{tag}.focus_restore", f"{kind} 关闭后焦点归还根层（secondary-k 打开搜索）", "")
                session.key("escape")
                wait_ext(lambda s: s.get("panel_open") is False, f"{tag} 收起还焦验证搜索面板", timeout=4.0)

            def assert_scan_ready(repo_id: str, expected_count: int, tag: str) -> dict:
                return wait_ext(
                    lambda s: (s.get("quiet_gallery") or {}).get("loaded_repo") == repo_id
                    and (s.get("quiet_gallery") or {}).get("phase") == "ready"
                    and (s.get("quiet_gallery") or {}).get("total") == expected_count,
                    f"{tag} 仓库扫描完成",
                    timeout=25.0,
                )

            def remove_repo(repo_id: str, tag: str) -> None:
                cmd_ext(
                    "ext_repo",
                    f"remove:{repo_id}",
                    wait=lambda s: all(r.get("id") != repo_id for r in (s.get("quiet_gallery") or {}).get("repos") or []),
                    desc=f"{tag} 清理仓库",
                )

            def same_path(left: object, right: object) -> bool:
                left_text = str(left or "").strip()
                right_text = str(right or "").strip()
                return (
                    bool(left_text)
                    and bool(right_text)
                    and os.path.realpath(left_text) == os.path.realpath(right_text)
                )

            def mount_state(state: dict) -> dict:
                raw = state.get("external_mount")
                return raw if isinstance(raw, dict) and raw.get("open") is True else {}

            def mount_rect(state: dict, key: str) -> object:
                mount = mount_state(state)
                rect = (mount.get("rects") or {}).get(key)
                if rect_center(rect) is not None:
                    return rect
                named = (state.get("named_rects") or {}).get(key)
                return named if isinstance(named, list) else None

            def mount_error_rect(state: dict) -> object:
                return mount_rect(state, "mount:error")

            def open_mount(kind: str, desc: str = "") -> dict:
                label = "Logseq" if kind == "logseq" else "思源"
                menu = open_menu(desc or f"外部仓库 + 菜单打开 {label} 入口")
                session.click_named(menu, f"ext_add:{kind}", session.main_id)
                return wait_ext(
                    lambda s: s.get("popup") != "external-add"
                    and mount_state(s).get("preset") == kind
                    and mount_state(s).get("preset_kind") == kind
                    and mount_state(s).get("loading") is False
                    and rect_center(mount_rect(s, "mount:dialog")) is not None
                    and rect_center(mount_rect(s, "mount:manual")) is not None,
                    desc or f"{label} 自动发现弹窗完成加载",
                )

            def wait_mount_closed(desc: str, timeout: float = 8.0) -> dict:
                return wait_ext(lambda s: not mount_state(s), desc, timeout=timeout)

            def inject_mount_pick(path: str, desc: str) -> dict:
                cmd_ext("mount", f"inject:{path}", wait=lambda s: mount_state(s).get("pending_pick") == path, desc=desc)
                return wait_ext(lambda s: mount_state(s).get("pending_pick") == path, desc)

            def choose_mount_manual(tag: str, path: str, desc: str) -> dict:
                state = inject_mount_pick(path, desc)
                rect = mount_rect(state, "mount:manual")
                report.must(
                    rect_center(rect) is not None,
                    f"ext_vault.mount.{tag}.manual_click_rect",
                    "手动选择入口有真实可点击矩形",
                    str(rect),
                )
                session.click_named(state, "mount:manual", session.main_id)
                return wait_ext(lambda s: mount_state(s).get("pending_pick") is None, desc, timeout=8.0)

            mount_chrome_items = (
                ("logo", "mount:logo", "品牌 Logo"),
                ("manual", "mount:manual", "手动选择入口"),
                ("confirm", "mount:submit", "接入按钮"),
                ("cancel", "mount:cancel", "取消按钮"),
                ("dir", "mount:dir", "目录行"),
                ("choose", "mount:choose", "选择按钮"),
                ("name", "mount:name", "名称输入框"),
                ("close", "mount:close", "关闭按钮"),
            )

            def assert_mount_chrome(state: dict, kind: str, tag: str) -> dict:
                mount = mount_state(state)
                report.must(mount.get("open") is True, f"ext_vault.mount.{tag}.open", f"{kind} 接入弹窗保持打开", str(mount.get("open")))
                report.must(
                    mount.get("preset") == kind and mount.get("preset_kind") == kind,
                    f"ext_vault.mount.{tag}.fixed_type",
                    f"{kind} 一级菜单入口固定为 {kind} 类型",
                    f"preset={mount.get('preset')} kind={mount.get('preset_kind')}",
                )
                report.must(
                    mount.get("discovery_supported") is True,
                    f"ext_vault.mount.{tag}.discovery_supported",
                    f"{kind} 弹窗启用本机登记自动发现",
                    str(mount.get("discovery_supported")),
                )
                notice = str(mount.get("readonly_notice") or "")
                report.must(bool(notice) and "只读" in notice, f"ext_vault.mount.{tag}.readonly", f"{kind} 弹窗保留只读声明", notice)
                title = str(mount.get("title") or "")
                hint = str(mount.get("hint") or "")
                report.must(bool(title.strip()), f"ext_vault.mount.{tag}.title", f"{kind} 弹窗标题非空", title)
                report.must(bool(hint.strip()), f"ext_vault.mount.{tag}.hint", f"{kind} 弹窗说明非空", hint)
                for short, key, label in mount_chrome_items:
                    rect = mount_rect(state, key)
                    report.must(
                        rect_center(rect) is not None,
                        f"ext_vault.mount.{tag}.{short}_rect",
                        f"{kind} 弹窗{label}有真实矩形",
                        str(rect),
                    )
                return mount

            def assert_assets_only(state: dict, kind: str, expected_names: set[str], tag: str) -> None:
                flat = (state.get("quiet_gallery") or {}).get("flat") or []
                actual_names = {str(path).replace("\\", "/").rsplit("/", 1)[-1] for path in flat}
                report.must(
                    len(flat) == len(expected_names) and actual_names == expected_names,
                    f"ext_vault.mount.{tag}.scan_files",
                    f"{kind} 只扫描附件目录预期图片",
                    f"flat={flat}",
                )
                forbidden = ("decoy", "pages", "journals") if kind == "logseq" else ("storage", "tmp", "leaked")
                leaked = [path for path in flat if any(part in str(path) for part in forbidden)]
                report.must(
                    not leaked,
                    f"ext_vault.mount.{tag}.assets_only",
                    f"{kind} 未扫描内部目录/诱饵图",
                    str(flat),
                )

            expected_asset_names = {
                "logseq": {"logseq-a.png", "logseq-b.png"},
                "siyuan": {"sy-a.png", "sy-b.png"},
            }
            manual_asset_names = {"logseq": {"manual.png"}, "siyuan": {"manual.png"}}

            def assert_manual_rejected(kind: str, case: str, path: str, expected_error: str, msg_parts: tuple[str, ...]) -> None:
                current = session.state()
                before_repos = [
                    (repo.get("id"), repo.get("path"))
                    for repo in (current.get("quiet_gallery") or {}).get("repos") or []
                ]
                tag = f"{kind}.{case}"
                choose_mount_manual(tag, path, f"{kind} 注入并点击手动选择拒绝 {case}")
                rejected = wait_ext(
                    lambda s: mount_state(s).get("open") is True
                    and mount_state(s).get("error") == expected_error
                    and mount_state(s).get("resolved") is False
                    and mount_state(s).get("can_submit") is False
                    and rect_center(mount_error_rect(s)) is not None,
                    f"{kind} 拒绝无效路径 {case}",
                )
                mount = mount_state(rejected)
                report.must(
                    mount.get("error") == expected_error,
                    f"ext_vault.mount.{tag}.error",
                    f"{kind} {case} 返回 {expected_error}",
                    str(mount.get("error")),
                )
                message = str(mount.get("error_message") or "")
                report.must(
                    all(part in message for part in msg_parts),
                    f"ext_vault.mount.{tag}.message",
                    f"{kind} {case} 给出可读错误提示",
                    message,
                )
                report.must(
                    mount.get("resolved") is False
                    and mount.get("can_submit") is False
                    and mount.get("scan_root") is None,
                    f"ext_vault.mount.{tag}.blocked",
                    f"{kind} {case} 阻止提交",
                    f"resolved={mount.get('resolved')} can_submit={mount.get('can_submit')}",
                )
                report.must(
                    rect_center(mount_error_rect(rejected)) is not None,
                    f"ext_vault.mount.{tag}.error_rect",
                    f"{kind} {case} 错误块有真实矩形",
                    str(mount_error_rect(rejected)),
                )
                report.must(
                    same_path(mount.get("selected"), path) and mount.get("pending_pick") is None,
                    f"ext_vault.mount.{tag}.selection",
                    f"{kind} {case} 记录被拒路径且注入已消费",
                    f"selected={mount.get('selected')} pending={mount.get('pending_pick')}",
                )
                after_repos = [
                    (repo.get("id"), repo.get("path"))
                    for repo in (rejected.get("quiet_gallery") or {}).get("repos") or []
                ]
                report.must(
                    after_repos == before_repos,
                    f"ext_vault.mount.{tag}.no_repo",
                    f"{kind} {case} 不产生挂载",
                    f"{after_repos} vs {before_repos}",
                )

            sheets_by_kind: dict[str, list[tuple[str, list]]] = {
                kind: [] for kind in ("quiet", "obsidian", "logseq", "siyuan")
            }

            def centered_shell_rect_ok(state: dict, kind: str, tag: str, raw_rect: object) -> list:
                rect = [float(v) for v in raw_rect] if isinstance(raw_rect, list) and len(raw_rect) == 4 else []
                report.must(rect_center(rect) is not None, f"ext_vault.{tag}.shell_rect", f"{kind} 表单壳有真实矩形", str(rect))
                vw, vh = viewport_size(state)
                problem = rect_centered_problem(rect, vw, vh)
                report.must(problem == "", f"ext_vault.{tag}.shell_centered", f"{kind} 表单使用同一居中壳", problem or str(rect))
                report.must(
                    bool(rect) and 419.0 <= rect[2] <= 421.0,
                    f"ext_vault.{tag}.shell_width420",
                    f"{kind} 表单与本地挂载共用 420px 居中壳宽",
                    str(rect),
                )
                report.must(rect_inside_viewport(rect, vw, vh), f"ext_vault.{tag}.shell_onscreen", f"{kind} 表单壳完整位于窗口内", f"{rect} viewport={vw}x{vh}")
                if rect_center(rect) is not None:
                    sheets_by_kind[kind].append((tag, rect))
                return rect

            def shell_rect_ok(state: dict, kind: str, tag: str) -> list:
                return centered_shell_rect_ok(state, kind, tag, vault_picker_rect(state, "dialog", kind))

            def mount_shell_rect_ok(state: dict, kind: str, tag: str) -> list:
                return centered_shell_rect_ok(state, kind, tag, mount_rect(state, "mount:dialog"))

            def assert_chrome(state: dict, kind: str, tag: str) -> None:
                for key, label in (("logo", "品牌 Logo"), ("manual", "手动选择入口"), ("confirm", "确认按钮")):
                    rect = vault_picker_rect(state, key, kind)
                    report.must(rect_center(rect) is not None, f"ext_vault.{tag}.{key}_rect", f"{kind} 表单{label}有真实矩形", str(rect))

            session.target(session.main_id)
            cmd_ext("space", "gallery", wait=lambda s: s.get("space") == "gallery" and s.get("total") == 2)
            wait_ext(lambda s: s.get("space") == "gallery" and s.get("total") == 2, "外部仓库发现验收进入图库空间")
            readonly_keys = (
                "quiet_auto",
                "quiet_manual",
                "obsidian_auto",
                "obsidian_manual",
                "logseq_auto",
                "logseq_manual",
                "logseq_invalid_no_config",
                "logseq_invalid_no_assets",
                "logseq_invalid_db_version",
                "siyuan_auto",
                "siyuan_legacy",
                "siyuan_manual",
                "siyuan_invalid_no_conf",
                "siyuan_invalid_no_assets",
                "siyuan_invalid_no_kernel",
            )
            readonly_roots = [Path(vault_fixtures[key]) for key in readonly_keys]
            vault_digest_before = {str(path): tree_digest(path) for path in readonly_roots}
            set_mock_quiet_libraries(vault_fixtures, [])
            write_isolated_obsidian_config(env, work, [])
            write_isolated_logseq_graphs(env, work, [])
            write_isolated_siyuan_workspaces(env, work, [])

            # 1) 空态 + 手选可达（Quiet / Obsidian 各自独立夹具；全程不触发原生选择框）
            for kind in ("quiet", "obsidian"):
                state = open_vault(kind, f"真实点击 + 菜单 {kind} 旧入口进入空态表单")
                probe = vault_picker_state(state, kind)
                report.must(
                    probe.get("loading") is False and not probe.get("error") and not (probe.get("items") or []),
                    f"ext_vault.{kind}.empty",
                    f"{kind} 预览隔离环境未发现时展示空态",
                    f"probe={probe}",
                )
                manual_rect_empty = vault_picker_rect(state, "manual", kind)
                report.must(
                    rect_center(manual_rect_empty) is not None,
                    f"ext_vault.{kind}.empty.manual_rect",
                    f"{kind} 空态仍渲染手动选择入口矩形",
                    str(manual_rect_empty),
                )
                report.must(probe.get("can_confirm") is False, f"ext_vault.{kind}.empty.confirm_disabled", f"{kind} 空态未选目录时确认按钮不可提交", str(probe.get("can_confirm")))
                first_rect = vault_picker_rect(state, "first", kind)
                report.must(rect_center(first_rect) is None, f"ext_vault.{kind}.empty.no_item_rect", f"{kind} 空态不渲染发现行", str(first_rect))
                shell_rect_ok(state, kind, f"{kind}.empty")
                assert_chrome(state, kind, f"{kind}.empty")
                session.shot(f"vault-{kind}-empty", session.main_id)
                input_rect = vault_picker_rect(state, "input", kind)

                session.key("escape")
                closed = wait_closed(kind, f"{kind} 空态根焦点 Esc 关闭表单")
                report.must(not vault_picker_open(closed, kind), f"ext_vault.{kind}.esc_root", f"{kind} 根焦点 Esc 关闭表单", "")
                focus_return_check(kind, "empty")

                if rect_center(input_rect) is not None:
                    state = open_vault(kind, f"重新打开 {kind} 空态验证输入焦点 Esc")
                    input_rect2 = vault_picker_rect(state, "input", kind)
                    report.must(rect_center(input_rect2) is not None, f"ext_vault.{kind}.input_rect", f"{kind} 表单输入框有真实矩形", str(input_rect2))
                    if isinstance(input_rect2, list) and len(input_rect2) == 4:
                        x, y, w, h = (float(v) for v in input_rect2)
                        # 命名矩形可能挂在整行容器上：与挂载弹窗一致，点输入区左侧真正的输入控件。
                        session.click_rect([x + min(32.0, w / 2.0), y, 4.0, h], session.main_id, "vault:input")
                        focused = wait_ext(lambda s: vault_picker_state(s, kind).get("input_focused") is True, f"{kind} 输入框聚焦")
                        report.must(vault_picker_state(focused, kind).get("input_focused") is True, f"ext_vault.{kind}.input_focus", f"{kind} 输入框可真实聚焦", "")
                        session.key("escape")
                        esc_input = wait_closed(kind, f"{kind} 输入框聚焦 Esc 关闭表单")
                        report.must(not vault_picker_open(esc_input, kind), f"ext_vault.{kind}.esc_input", f"{kind} 输入框聚焦时 Esc 关闭表单", "")

                # 空态下手选：经现有注入命令替代原生选择框（真实手选按钮仍会拉起系统 rfd，不点击）→ 真实点击确认
                state = open_vault(kind, f"重新打开 {kind} 空态走手动选择")
                shell_before_raw = vault_picker_rect(state, "dialog", kind)
                shell_before = (
                    [float(v) for v in shell_before_raw]
                    if isinstance(shell_before_raw, list) and len(shell_before_raw) == 4
                    else []
                )
                manual_path = vault_fixtures[f"{kind}_manual"]
                picker_cmd = "quiet_picker" if kind == "quiet" else "obsidian_picker"
                report.must(
                    rect_center(vault_picker_rect(state, "manual", kind)) is not None,
                    f"ext_vault.{kind}.manual.rect",
                    f"{kind} 表单手动选择入口有真实矩形",
                    str(vault_picker_rect(state, "manual", kind)),
                )
                cmd_ext(
                    picker_cmd,
                    f"manual:{manual_path}",
                    wait=lambda s: vault_picker_open(s, kind)
                    and str(vault_picker_state(s, kind).get("selected") or "") != ""
                    and os.path.realpath(str(vault_picker_state(s, kind).get("selected"))) == os.path.realpath(manual_path)
                    and vault_picker_state(s, kind).get("can_confirm") is True,
                    desc=f"注入 {kind} 手选路径（替代原生选择框）",
                )
                manual_state = wait_ext(
                    lambda s: vault_picker_open(s, kind)
                    and str(vault_picker_state(s, kind).get("selected") or "") != ""
                    and os.path.realpath(str(vault_picker_state(s, kind).get("selected"))) == os.path.realpath(manual_path)
                    and vault_picker_state(s, kind).get("can_confirm") is True,
                    f"{kind} 手选路径落定且确认可用",
                )
                report.must(vault_picker_state(manual_state, kind).get("can_confirm") is True, f"ext_vault.{kind}.manual.can_confirm", f"{kind} 手选路径后可确认", str(vault_picker_state(manual_state, kind)))
                shell_after = shell_rect_ok(manual_state, kind, f"{kind}.manual")
                before_center = rect_center(shell_before)
                after_center = rect_center(shell_after)
                if before_center is not None and after_center is not None:
                    same_shell = (
                        all(abs(a - b) <= 1.5 for a, b in zip(before_center, after_center))
                        and abs(float(shell_before[2]) - float(shell_after[2])) <= 1.0
                    )
                    report.must(same_shell, f"ext_vault.{kind}.manual.same_shell", f"{kind} 旧入口空态与手选表单共用同一居中壳（位置/宽度不跳变）", f"{shell_before} -> {shell_after}")
                confirm_rect = vault_picker_rect(manual_state, "confirm", kind)
                report.must(rect_center(confirm_rect) is not None, f"ext_vault.{kind}.manual.confirm_clickable", f"{kind} 手选解析后确认按钮可点击", str(confirm_rect))
                session.click_rect(confirm_rect, session.main_id, "vault:confirm")
                expected_count = int(vault_fixtures["expected"][f"{kind}_manual"])
                registered = wait_ext(
                    lambda s: not vault_picker_open(s, kind) and repo_for(s, kind, manual_path) is not None,
                    f"{kind} 点击确认接入手选目录",
                    timeout=20.0,
                )
                repo = repo_for(registered, kind, manual_path)
                report.must(repo is not None, f"ext_vault.{kind}.manual.imported", f"{kind} 手选确认后登记只读仓库", str(repo))
                if repo is not None:
                    ready = assert_scan_ready(repo["id"], expected_count, f"ext_vault.{kind}.manual")
                    report.must((ready.get("quiet_gallery") or {}).get("total") == expected_count, f"ext_vault.{kind}.manual.scan", f"{kind} 手选库只读扫描 {expected_count} 张图", str((ready.get("quiet_gallery") or {}).get("total")))
                    remove_repo(repo["id"], f"ext_vault.{kind}.manual")

            # 1b) Logseq 文件版 / 思源：空态、Esc/还焦、空态手选兜底、失效/无效路径拒绝
            for kind in ("logseq", "siyuan"):
                label = "Logseq" if kind == "logseq" else "思源"
                state = open_mount(kind, f"真实点击 + 菜单 {label} 入口进入空态弹窗")
                mount = assert_mount_chrome(state, kind, f"{kind}.empty")
                report.must(
                    mount.get("loading") is False
                    and mount.get("discovery_error") is None
                    and not (mount.get("candidates") or []),
                    f"ext_vault.mount.{kind}.empty",
                    f"{label} 隔离登记为空时展示发现空态",
                    f"loading={mount.get('loading')} discovery_error={mount.get('discovery_error')} candidates={mount.get('candidates')}",
                )
                report.must(
                    mount.get("selected") is None
                    and mount.get("resolved") is False
                    and mount.get("can_submit") is False
                    and mount.get("error") is None
                    and mount.get("error_message") is None,
                    f"ext_vault.mount.{kind}.empty.unselected",
                    f"{label} 空态未选中任何目录且不可提交",
                    f"selected={mount.get('selected')} resolved={mount.get('resolved')} can_submit={mount.get('can_submit')}",
                )
                report.must(
                    rect_center(mount_rect(state, "mount:candidate:0")) is None,
                    f"ext_vault.mount.{kind}.empty.no_candidate_rect",
                    f"{label} 空态不渲染候选行",
                    str(mount_rect(state, "mount:candidate:0")),
                )
                report.must(
                    rect_center(mount_error_rect(state)) is None,
                    f"ext_vault.mount.{kind}.empty.no_error",
                    f"{label} 空态不显示错误块",
                    str(mount_error_rect(state)),
                )
                mount_shell_rect_ok(state, kind, f"{kind}.empty")
                session.shot(f"vault-{kind}-empty", session.main_id)

                session.key("escape")
                closed = wait_mount_closed(f"{label} 空态根焦点 Esc 关闭接入弹窗")
                report.must(
                    not mount_state(closed),
                    f"ext_vault.mount.{kind}.empty.esc_root",
                    f"{label} 根焦点 Esc 关闭接入弹窗",
                    "",
                )
                focus_return_check(kind, "empty")

                state = open_mount(kind, f"重新打开 {label} 空态验证名称输入框 Esc")
                name_box = mount_rect(state, "mount:name")
                report.must(
                    isinstance(name_box, list) and len(name_box) == 4,
                    f"ext_vault.mount.{kind}.name_box",
                    f"{label} 名称输入框有真实矩形",
                    str(name_box),
                )
                if isinstance(name_box, list) and len(name_box) == 4:
                    # 探针挂在整行容器上；与挂载弹窗一致，点输入区左侧真实输入控件。
                    session.click_rect(
                        [float(name_box[0]) + 32.0, float(name_box[1]), 4.0, float(name_box[3])],
                        session.main_id,
                        "mount:name input",
                    )
                    focused = wait_ext(
                        lambda s: mount_state(s).get("name_focused") is True,
                        f"{label} 名称输入框聚焦",
                    )
                    report.must(
                        mount_state(focused).get("name_focused") is True,
                        f"ext_vault.mount.{kind}.name_focus",
                        f"{label} 名称输入框可真实聚焦",
                        "",
                    )
                    session.key("escape")
                    esc_input = wait_mount_closed(f"{label} 名称输入框聚焦 Esc 关闭接入弹窗")
                    report.must(
                        not mount_state(esc_input),
                        f"ext_vault.mount.{kind}.input_focus_esc",
                        f"{label} 名称输入框聚焦时 Esc 关闭弹窗",
                        "",
                    )

                # 空态手动兜底：注入目录替代原生选择框 → 真实点击手选入口 → 真实点击接入
                state = open_mount(kind, f"重新打开 {label} 空态走手动选择兜底")
                empty_probe = assert_mount_chrome(state, kind, f"{kind}.manual_open")
                report.must(
                    not (empty_probe.get("candidates") or []),
                    f"ext_vault.mount.{kind}.manual.empty",
                    f"{label} 手选前仍为空态",
                    str(empty_probe.get("candidates")),
                )
                manual_root = vault_fixtures[f"{kind}_manual"]
                manual_assets = (
                    os.path.join(manual_root, "assets")
                    if kind == "logseq"
                    else os.path.join(manual_root, "data", "assets")
                )
                choose_mount_manual(f"{kind}.manual", manual_root, f"{label} 注入手选路径并真实点击手动选择入口")
                resolved = wait_ext(
                    lambda s: mount_state(s).get("open") is True
                    and mount_state(s).get("resolved") is True
                    and same_path(mount_state(s).get("selected_root"), manual_root)
                    and same_path(mount_state(s).get("scan_root"), manual_assets),
                    f"{label} 手动选择解析图谱/工作区根",
                )
                hand = mount_state(resolved)
                report.must(
                    same_path(hand.get("selected"), manual_root),
                    f"ext_vault.mount.{kind}.manual.selected",
                    f"{label} 手选路径已记录",
                    str(hand.get("selected")),
                )
                report.must(
                    same_path(hand.get("selected_root"), manual_root),
                    f"ext_vault.mount.{kind}.manual.selected_root",
                    f"{label} 选中根为手选目录",
                    str(hand.get("selected_root")),
                )
                report.must(
                    same_path(hand.get("scan_root"), manual_assets),
                    f"ext_vault.mount.{kind}.manual.scan_root",
                    f"{label} 手选解析到附件目录",
                    str(hand.get("scan_root")),
                )
                report.must(
                    hand.get("manual_selected") is True,
                    f"ext_vault.mount.{kind}.manual.flag",
                    f"{label} 手选目录标记为手动选择",
                    str(hand.get("manual_selected")),
                )
                report.must(
                    hand.get("resolved") is True and hand.get("can_submit") is True,
                    f"ext_vault.mount.{kind}.manual.can_submit",
                    f"{label} 手选解析后允许接入",
                    f"resolved={hand.get('resolved')} can_submit={hand.get('can_submit')}",
                )
                report.must(
                    bool(hand.get("default_name")),
                    f"ext_vault.mount.{kind}.manual.default_name",
                    f"{label} 手选解析后给出默认名",
                    str(hand.get("default_name")),
                )
                report.must(
                    hand.get("error") is None
                    and hand.get("error_message") is None
                    and rect_center(mount_error_rect(resolved)) is None,
                    f"ext_vault.mount.{kind}.manual.no_error",
                    f"{label} 手选成功无错误块",
                    f"error={hand.get('error')} msg={hand.get('error_message')}",
                )
                mount_shell_rect_ok(resolved, kind, f"{kind}.manual")
                assert_mount_chrome(resolved, kind, f"{kind}.manual")
                session.shot(f"vault-{kind}-manual", session.main_id)
                session.click_named(resolved, "mount:submit", session.main_id)
                expected_count = int(vault_fixtures["expected"][f"{kind}_manual"])
                registered = wait_ext(
                    lambda s: not mount_state(s) and repo_for(s, kind, manual_assets) is not None,
                    f"{label} 点击接入提交手选目录",
                    timeout=20.0,
                )
                repo = repo_for(registered, kind, manual_assets)
                report.must(
                    repo is not None,
                    f"ext_vault.mount.{kind}.manual.imported",
                    f"{label} 手选接入后登记只读仓库",
                    str(repo),
                )
                if repo is not None:
                    report.must(
                        repo.get("kind") == kind and same_path(repo.get("path"), manual_assets),
                        f"ext_vault.mount.{kind}.manual.repo_path",
                        f"{label} 手选仓库类型与扫描根正确",
                        str(repo),
                    )
                    ready = assert_scan_ready(repo["id"], expected_count, f"ext_vault.mount.{kind}.manual")
                    report.must(
                        (ready.get("quiet_gallery") or {}).get("total") == expected_count,
                        f"ext_vault.mount.{kind}.manual.scan",
                        f"{label} 手选库只读扫描 {expected_count} 张图",
                        str((ready.get("quiet_gallery") or {}).get("total")),
                    )
                    assert_assets_only(ready, kind, manual_asset_names[kind], f"{kind}.manual")
                    remove_repo(repo["id"], f"ext_vault.mount.{kind}.manual")

                state = open_mount(kind, f"重新打开 {label} 弹窗验证失效路径与无效源拒绝")
                if kind == "logseq":
                    assert_manual_rejected("logseq", "stale", vault_fixtures["logseq_stale"], "Missing", ("不存在",))
                    assert_manual_rejected(
                        "logseq",
                        "db_version",
                        vault_fixtures["logseq_invalid_db_version"],
                        "LogseqDatabaseVersion",
                        ("数据库版", "文件版"),
                    )
                    assert_manual_rejected(
                        "logseq",
                        "no_assets",
                        vault_fixtures["logseq_invalid_no_assets"],
                        "LogseqAssetsMissing",
                        ("assets",),
                    )
                else:
                    assert_manual_rejected("siyuan", "stale", vault_fixtures["siyuan_stale"], "Missing", ("不存在",))
                    assert_manual_rejected(
                        "siyuan",
                        "no_assets",
                        vault_fixtures["siyuan_invalid_no_assets"],
                        "SiYuanAssetsMissing",
                        ("data/assets",),
                    )
                session.key("escape")
                closed = wait_mount_closed(f"{label} 错误态后根焦点 Esc 关闭接入弹窗")
                report.must(
                    not mount_state(closed),
                    f"ext_vault.mount.{kind}.invalid.esc_close",
                    f"{label} 错误态后根焦点 Esc 关闭弹窗",
                    "",
                )

            # 2) 配置模拟仓库后的自动发现：Quiet mock CLI + 隔离 Obsidian 配置
            set_mock_quiet_libraries(
                vault_fixtures,
                [{
                    "name": vault_fixtures["quiet_auto_name"],
                    "path": vault_fixtures["quiet_auto"],
                    "default": True,
                    "available": True,
                }],
            )
            write_isolated_obsidian_config(env, work, [Path(vault_fixtures["obsidian_auto"])])
            for kind in ("quiet", "obsidian"):
                expected_path = vault_fixtures[f"{kind}_auto"]
                expected_name = vault_fixtures[f"{kind}_auto_name"]
                expected_count = int(vault_fixtures["expected"][f"{kind}_auto"])
                state = open_vault(kind, f"真实点击 + 菜单 {kind} 旧入口打开配置模拟仓库后的自动发现")
                probe = vault_picker_state(state, kind)
                items = probe.get("items") or []
                match = [
                    item for item in items
                    if isinstance(item, dict)
                    and str(item.get("name") or "") == expected_name
                    and os.path.realpath(vault_item_path(item)) == os.path.realpath(expected_path)
                ]
                report.must(len(match) == 1, f"ext_vault.{kind}.auto.discovered", f"{kind} 自动发现模拟仓库（名称/路径一致）", f"items={items}")
                report.must(probe.get("loading") is False and not probe.get("error"), f"ext_vault.{kind}.auto.loaded", f"{kind} 自动发现结束且无错误", f"loading={probe.get('loading')} error={probe.get('error')}")
                first_rect = vault_picker_rect(state, "first", kind)
                report.must(rect_center(first_rect) is not None, f"ext_vault.{kind}.auto.first_rect", f"{kind} 自动发现行有可点击矩形", str(first_rect))
                shell_rect_ok(state, kind, f"{kind}.auto")
                assert_chrome(state, kind, f"{kind}.auto")
                session.shot(f"vault-{kind}-discovered", session.main_id)
                session.click_rect(first_rect, session.main_id, "vault:first")
                after = wait_ext(
                    lambda s: repo_for(s, kind, expected_path) is not None
                    or (vault_picker_open(s, kind) and vault_picker_state(s, kind).get("can_confirm") is True),
                    f"{kind} 点击自动发现行后选中或直接接入",
                )
                if repo_for(after, kind, expected_path) is None:
                    confirm_rect = vault_picker_rect(after, "confirm", kind)
                    report.must(rect_center(confirm_rect) is not None, f"ext_vault.{kind}.auto.confirm_rect", f"{kind} 选中自动发现行后确认按钮可点击", str(confirm_rect))
                    session.click_rect(confirm_rect, session.main_id, "vault:confirm")
                registered = wait_ext(
                    lambda s: not vault_picker_open(s, kind) and repo_for(s, kind, expected_path) is not None,
                    f"{kind} 自动发现仓库接入完成",
                    timeout=20.0,
                )
                repo = repo_for(registered, kind, expected_path)
                report.must(repo is not None, f"ext_vault.{kind}.auto.imported", f"{kind} 自动发现仓库登记到侧栏", str(repo))
                if repo is not None:
                    ready = assert_scan_ready(repo["id"], expected_count, f"ext_vault.{kind}.auto")
                    report.must((ready.get("quiet_gallery") or {}).get("total") == expected_count, f"ext_vault.{kind}.auto.scan", f"{kind} 自动发现库只读扫描 {expected_count} 张图", str((ready.get("quiet_gallery") or {}).get("total")))
                    remove_repo(repo["id"], f"ext_vault.{kind}.auto")

            # 2b) Logseq 文件版 / 思源自动发现：有效/过期/重复/无效源过滤、真实点击候选 + 接入确认
            logseq_registry_files = write_isolated_logseq_graphs(
                env,
                work,
                [
                    vault_fixtures["logseq_auto"],
                    vault_fixtures["logseq_alias_entry"],
                    vault_fixtures["logseq_stale"],
                    vault_fixtures["logseq_invalid_no_config"],
                    vault_fixtures["logseq_invalid_no_assets"],
                    vault_fixtures["logseq_invalid_db_version"],
                ],
            )
            report.must(
                len(logseq_registry_files) == 6,
                "ext_vault.mount.logseq.registry_fixture",
                "隔离 Logseq 登记包含有效/别名/过期/无效条目",
                str([Path(path).name for path in logseq_registry_files]),
            )
            siyuan_entries = [
                vault_fixtures["siyuan_auto"],
                vault_fixtures["siyuan_auto"],
                vault_fixtures["siyuan_alias_entry"],
                vault_fixtures["siyuan_legacy"],
                vault_fixtures["siyuan_stale"],
                vault_fixtures["siyuan_invalid_no_conf"],
                vault_fixtures["siyuan_invalid_no_assets"],
                vault_fixtures["siyuan_invalid_no_kernel"],
            ]
            siyuan_registry = write_isolated_siyuan_workspaces(env, work, siyuan_entries)
            report.must(
                siyuan_registry == isolated_siyuan_workspace_json_path(env, work)
                and json.loads(siyuan_registry.read_text(encoding="utf-8")) == siyuan_entries,
                "ext_vault.mount.siyuan.registry_fixture",
                "隔离思源登记包含有效/重复/别名/旧版/过期/无效条目",
                str(siyuan_entries),
            )

            def candidate_matches(state: dict, name: str, root: str) -> list[int]:
                candidates = mount_state(state).get("candidates") or []
                return [
                    ix for ix, item in enumerate(candidates)
                    if isinstance(item, dict)
                    and str(item.get("name") or "") == name
                    and same_path(item.get("root"), root)
                ]

            def confirm_discovered_candidate(
                kind: str,
                label: str,
                state: dict,
                expected_name: str,
                expected_root: str,
                expected_assets: str,
                expected_count: int,
                expected_names: set[str],
                tag: str,
                shot_prefix: str,
            ) -> None:
                matches = candidate_matches(state, expected_name, expected_root)
                report.must(
                    len(matches) == 1,
                    f"ext_vault.mount.{tag}.index",
                    f"{label} 候选在发现列表中唯一可定位",
                    f"matches={matches} candidates={mount_state(state).get('candidates')}",
                )
                if len(matches) != 1:
                    return
                ix = matches[0]
                candidate_rect = mount_rect(state, f"mount:candidate:{ix}")
                report.must(
                    rect_center(candidate_rect) is not None,
                    f"ext_vault.mount.{tag}.candidate_rect",
                    f"{label} 候选行有真实可点击矩形",
                    str(candidate_rect),
                )
                if rect_center(candidate_rect) is None:
                    return

                session.click_named(state, f"mount:candidate:{ix}", session.main_id)
                selected = wait_ext(
                    lambda s: mount_state(s).get("open") is True
                    and mount_state(s).get("resolved") is True
                    and same_path(mount_state(s).get("selected_root"), expected_root),
                    f"{label} 真实点击候选行完成选中",
                )
                chosen = mount_state(selected)
                report.must(
                    chosen.get("open") is True,
                    f"ext_vault.mount.{tag}.click_keeps_open",
                    f"{label} 点选候选后弹窗保持打开等待确认",
                    str(chosen.get("open")),
                )
                report.must(
                    same_path(chosen.get("selected"), expected_root),
                    f"ext_vault.mount.{tag}.selected",
                    f"{label} 选中原始候选根",
                    str(chosen.get("selected")),
                )
                report.must(
                    same_path(chosen.get("selected_root"), expected_root),
                    f"ext_vault.mount.{tag}.selected_root",
                    f"{label} 解析选中根为候选根",
                    str(chosen.get("selected_root")),
                )
                report.must(
                    same_path(chosen.get("scan_root"), expected_assets),
                    f"ext_vault.mount.{tag}.scan_root",
                    f"{label} 解析扫描根为附件目录",
                    str(chosen.get("scan_root")),
                )
                report.must(
                    chosen.get("resolved") is True
                    and chosen.get("can_submit") is True
                    and chosen.get("manual_selected") is False,
                    f"ext_vault.mount.{tag}.selection_flags",
                    f"{label} 点选候选后可接入且标记为自动候选",
                    f"resolved={chosen.get('resolved')} can_submit={chosen.get('can_submit')} manual={chosen.get('manual_selected')}",
                )
                chosen_list = chosen.get("candidates") or []
                chosen_item = next(
                    (
                        item for item in chosen_list
                        if isinstance(item, dict) and same_path(item.get("root"), expected_root)
                    ),
                    {},
                )
                others_selected = [
                    item.get("name")
                    for item in chosen_list
                    if isinstance(item, dict)
                    and not same_path(item.get("root"), expected_root)
                    and item.get("selected") is True
                ]
                report.must(
                    chosen_item.get("selected") is True
                    and chosen_item.get("imported") is False
                    and not others_selected,
                    f"ext_vault.mount.{tag}.candidate_selected",
                    f"{label} 候选行进入选中态且尚未挂载",
                    str(chosen_list),
                )
                report.must(
                    bool(chosen.get("default_name")),
                    f"ext_vault.mount.{tag}.default_name",
                    f"{label} 点选候选后填入默认名",
                    str(chosen.get("default_name")),
                )
                report.must(
                    chosen.get("error") is None
                    and chosen.get("error_message") is None
                    and rect_center(mount_error_rect(selected)) is None,
                    f"ext_vault.mount.{tag}.no_error",
                    f"{label} 候选选中无错误块",
                    f"error={chosen.get('error')} msg={chosen.get('error_message')}",
                )
                report.must(
                    repo_for(selected, kind, expected_assets) is None,
                    f"ext_vault.mount.{tag}.pending_confirm",
                    f"{label} 点选候选不直接挂载，需真实点击接入确认",
                    "",
                )
                session.shot(f"{shot_prefix}-selected", session.main_id)

                session.click_named(selected, "mount:submit", session.main_id)
                registered = wait_ext(
                    lambda s: not mount_state(s) and repo_for(s, kind, expected_assets) is not None,
                    f"{label} 自动发现候选真实点击接入登记仓库",
                    timeout=20.0,
                )
                repo = repo_for(registered, kind, expected_assets)
                report.must(
                    repo is not None,
                    f"ext_vault.mount.{tag}.imported",
                    f"{label} 自动发现候选登记到侧栏",
                    str(repo),
                )
                if repo is not None:
                    report.must(
                        repo.get("kind") == kind and same_path(repo.get("path"), expected_assets),
                        f"ext_vault.mount.{tag}.repo_path",
                        f"{label} 自动发现仓库类型与扫描根正确",
                        str(repo),
                    )
                    report.must(
                        repo.get("name") == chosen.get("default_name"),
                        f"ext_vault.mount.{tag}.repo_name",
                        f"{label} 自动发现仓库使用候选默认名",
                        f"{repo.get('name')!r} vs {chosen.get('default_name')!r}",
                    )
                    ready = assert_scan_ready(repo["id"], expected_count, f"ext_vault.mount.{tag}")
                    report.must(
                        (ready.get("quiet_gallery") or {}).get("total") == expected_count,
                        f"ext_vault.mount.{tag}.scan",
                        f"{label} 自动发现库只读扫描 {expected_count} 张图",
                        str((ready.get("quiet_gallery") or {}).get("total")),
                    )
                    assert_assets_only(ready, kind, expected_names, tag)
                    remove_repo(repo["id"], f"ext_vault.mount.{tag}")

            # Logseq 文件版：单候选（被过滤的无效源不出现在列表）
            kind = "logseq"
            label = "Logseq"
            expected_root = vault_fixtures["logseq_auto"]
            expected_name = vault_fixtures["logseq_auto_name"]
            expected_assets = os.path.join(expected_root, "assets")
            expected_count = int(vault_fixtures["expected"]["logseq_auto"])
            state = open_mount(kind, "真实点击 + 菜单 Logseq 入口打开自动发现弹窗")
            state = wait_ext(
                lambda s: mount_state(s).get("loading") is False
                and mount_state(s).get("discovery_error") is None
                and len(mount_state(s).get("candidates") or []) == 1
                and rect_center(mount_rect(s, "mount:candidate:0")) is not None,
                "Logseq 有效候选真实渲染",
            )
            mount = assert_mount_chrome(state, kind, "logseq.auto")
            report.must(
                mount.get("loading") is False and mount.get("discovery_error") is None,
                "ext_vault.mount.logseq.auto.loaded",
                "Logseq 自动发现完成且无错误",
                f"loading={mount.get('loading')} discovery_error={mount.get('discovery_error')}",
            )
            candidates = mount.get("candidates") or []
            report.must(
                len(candidates) == 1,
                "ext_vault.mount.logseq.auto.dedup",
                "Logseq 有效候选去重且过滤过期/无效源后仅剩 1 个",
                str(candidates),
            )
            candidate = candidates[0] if candidates else {}
            report.must(
                str(candidate.get("name") or "") == expected_name
                and same_path(candidate.get("root"), expected_root)
                and same_path(candidate.get("scan_root"), expected_assets),
                "ext_vault.mount.logseq.auto.candidate",
                "Logseq 候选名称/根/附件扫描根与隔离夹具一致",
                str(candidate),
            )
            report.must(
                candidate.get("needs_confirmation") is False,
                "ext_vault.mount.logseq.auto.evidence",
                "Logseq 文件版候选无需待确认标记",
                str(candidate.get("needs_confirmation")),
            )
            report.must(
                candidate.get("selected") is False and candidate.get("imported") is False,
                "ext_vault.mount.logseq.auto.initial_candidate",
                "Logseq 候选初始未选中且未挂载",
                str(candidate),
            )
            report.must(
                mount.get("selected") is None
                and mount.get("resolved") is False
                and mount.get("can_submit") is False
                and mount.get("manual_selected") is False
                and mount.get("error") is None,
                "ext_vault.mount.logseq.auto.unselected",
                "Logseq 自动列出候选后仍等待用户点选确认",
                f"selected={mount.get('selected')} resolved={mount.get('resolved')} can_submit={mount.get('can_submit')}",
            )
            manual_rect = mount_rect(state, "mount:manual")
            report.must(
                rect_center(manual_rect) is not None,
                "ext_vault.mount.logseq.auto.manual_rect",
                "Logseq 有候选时仍保留手选兜底入口",
                str(manual_rect),
            )
            mount_shell_rect_ok(state, kind, "logseq.auto")
            session.shot("vault-logseq-discovered", session.main_id)
            confirm_discovered_candidate(
                kind,
                label,
                state,
                expected_name,
                expected_root,
                expected_assets,
                expected_count,
                expected_asset_names["logseq"],
                "logseq.auto",
                "vault-logseq",
            )

            # 思源：现代正例（嵌套 kernelVersion）、旧版正例（无 kernelVersion 但有可信字段）、
            # 稀疏反例（无 kernelVersion 且无其他证据，标记待确认而非静默丢弃）
            siyuan_auto_root = vault_fixtures["siyuan_auto"]
            siyuan_legacy_root = vault_fixtures["siyuan_legacy"]
            siyuan_pending_root = vault_fixtures["siyuan_invalid_no_kernel"]
            siyuan_auto_assets = os.path.join(siyuan_auto_root, "data", "assets")
            siyuan_legacy_assets = os.path.join(siyuan_legacy_root, "data", "assets")
            siyuan_pending_assets = os.path.join(siyuan_pending_root, "data", "assets")
            siyuan_expected = (
                ("auto", vault_fixtures["siyuan_auto_name"], siyuan_auto_root, siyuan_auto_assets, False),
                ("legacy", vault_fixtures["siyuan_legacy_name"], siyuan_legacy_root, siyuan_legacy_assets, False),
                ("pending", Path(siyuan_pending_root).name, siyuan_pending_root, siyuan_pending_assets, True),
            )
            state = open_mount("siyuan", "真实点击 + 菜单 思源 入口打开自动发现弹窗")
            state = wait_ext(
                lambda s: mount_state(s).get("loading") is False
                and mount_state(s).get("discovery_error") is None
                and len(mount_state(s).get("candidates") or []) == 3
                and all(rect_center(mount_rect(s, f"mount:candidate:{ix}")) is not None for ix in range(3)),
                "思源自动发现候选真实渲染",
            )
            mount = assert_mount_chrome(state, "siyuan", "siyuan.auto")
            report.must(
                mount.get("loading") is False and mount.get("discovery_error") is None,
                "ext_vault.mount.siyuan.auto.loaded",
                "思源自动发现完成且无错误",
                f"loading={mount.get('loading')} discovery_error={mount.get('discovery_error')}",
            )
            candidates = mount.get("candidates") or []
            report.must(
                len(candidates) == 3,
                "ext_vault.mount.siyuan.auto.dedup",
                "思源候选去重且过滤过期/无效源后保留现代/旧版/待确认 3 个",
                str(candidates),
            )
            for slot, expected_cand_name, expected_cand_root, expected_cand_assets, expected_confirm in siyuan_expected:
                matches = [
                    ix for ix, item in enumerate(candidates)
                    if isinstance(item, dict)
                    and str(item.get("name") or "") == expected_cand_name
                    and same_path(item.get("root"), expected_cand_root)
                ]
                report.must(
                    len(matches) == 1,
                    f"ext_vault.mount.siyuan.auto.{slot}_located",
                    f"思源 {slot} 候选在发现列表中唯一存在",
                    f"matches={matches} candidates={candidates}",
                )
                if len(matches) != 1:
                    continue
                item = candidates[matches[0]]
                report.must(
                    str(item.get("name") or "") == expected_cand_name
                    and same_path(item.get("root"), expected_cand_root)
                    and same_path(item.get("scan_root"), expected_cand_assets),
                    "ext_vault.mount.siyuan.auto.candidate" if slot == "auto" else f"ext_vault.mount.siyuan.auto.{slot}_candidate",
                    f"思源 {slot} 候选名称/根/附件扫描根与隔离夹具一致",
                    str(item),
                )
                report.must(
                    item.get("selected") is False
                    and item.get("imported") is False
                    and item.get("needs_confirmation") is expected_confirm,
                    "ext_vault.mount.siyuan.auto.evidence" if slot == "auto" else f"ext_vault.mount.siyuan.auto.{slot}_evidence",
                    f"思源 {slot} 候选初始未选中且确认等级符合配置证据",
                    f"item={item} expected_needs_confirmation={expected_confirm}",
                )
                item_rect = mount_rect(state, f"mount:candidate:{matches[0]}")
                report.must(
                    rect_center(item_rect) is not None,
                    f"ext_vault.mount.siyuan.auto.{slot}_rect",
                    f"思源 {slot} 候选行有真实可点击矩形",
                    str(item_rect),
                )
            report.must(
                mount.get("selected") is None
                and mount.get("resolved") is False
                and mount.get("can_submit") is False
                and mount.get("manual_selected") is False
                and mount.get("error") is None,
                "ext_vault.mount.siyuan.auto.unselected",
                "思源自动列出候选后仍等待用户点选确认",
                f"selected={mount.get('selected')} resolved={mount.get('resolved')} can_submit={mount.get('can_submit')}",
            )
            manual_rect = mount_rect(state, "mount:manual")
            report.must(
                rect_center(manual_rect) is not None,
                "ext_vault.mount.siyuan.auto.manual_rect",
                "思源有候选时仍保留手选兜底入口",
                str(manual_rect),
            )
            mount_shell_rect_ok(state, "siyuan", "siyuan.auto")
            session.shot("vault-siyuan-discovered", session.main_id)
            confirm_discovered_candidate(
                "siyuan",
                "思源现代版",
                state,
                vault_fixtures["siyuan_auto_name"],
                siyuan_auto_root,
                siyuan_auto_assets,
                int(vault_fixtures["expected"]["siyuan_auto"]),
                expected_asset_names["siyuan"],
                "siyuan.auto",
                "vault-siyuan-auto",
            )

            legacy_state = open_mount("siyuan", "真实点击 + 菜单 思源 入口打开旧版正例")
            legacy_state = wait_ext(
                lambda s: mount_state(s).get("loading") is False
                and mount_state(s).get("discovery_error") is None
                and len(mount_state(s).get("candidates") or []) == 3
                and all(rect_center(mount_rect(s, f"mount:candidate:{ix}")) is not None for ix in range(3)),
                "思源旧版正例候选真实渲染",
            )
            legacy_mount = assert_mount_chrome(legacy_state, "siyuan", "siyuan.legacy")
            report.must(
                legacy_mount.get("loading") is False and legacy_mount.get("discovery_error") is None,
                "ext_vault.mount.siyuan.legacy.loaded",
                "思源旧版正例发现完成且无错误",
                f"loading={legacy_mount.get('loading')} discovery_error={legacy_mount.get('discovery_error')}",
            )
            legacy_candidates = legacy_mount.get("candidates") or []
            report.must(
                len(legacy_candidates) == 3,
                "ext_vault.mount.siyuan.legacy.candidates",
                "思源旧版正例弹窗仍列出同一组 3 个候选（含待确认反例）",
                str(legacy_candidates),
            )
            legacy_item = next(
                (
                    item for item in legacy_candidates
                    if isinstance(item, dict) and same_path(item.get("root"), siyuan_legacy_root)
                ),
                {},
            )
            report.must(
                str(legacy_item.get("name") or "") == vault_fixtures["siyuan_legacy_name"]
                and legacy_item.get("needs_confirmation") is False
                and legacy_item.get("selected") is False
                and legacy_item.get("imported") is False,
                "ext_vault.mount.siyuan.legacy.candidate",
                "旧版思源候选无需待确认且初始未选中",
                str(legacy_item),
            )
            mount_shell_rect_ok(legacy_state, "siyuan", "siyuan.legacy")
            session.shot("vault-siyuan-legacy-discovered", session.main_id)
            confirm_discovered_candidate(
                "siyuan",
                "思源旧版",
                legacy_state,
                vault_fixtures["siyuan_legacy_name"],
                siyuan_legacy_root,
                siyuan_legacy_assets,
                int(vault_fixtures["expected"]["siyuan_legacy"]),
                {"legacy-a.png", "legacy-b.png"},
                "siyuan.legacy",
                "vault-siyuan-legacy",
            )

            # 2c) 思源登记格式损坏：给出发现错误提示并保留手选兜底，不产生挂载
            corrupted = isolated_siyuan_workspace_json_path(env, work)
            corrupted.write_text("{not valid json", encoding="utf-8")
            state = open_mount("siyuan", "思源登记格式损坏时打开弹窗")
            state = wait_ext(
                lambda s: mount_state(s).get("loading") is False
                and mount_state(s).get("discovery_error") == "本机登记信息格式无法识别，请手动选择文件夹"
                and rect_center(mount_error_rect(s)) is not None
                and rect_center(mount_rect(s, "mount:manual")) is not None,
                "思源登记格式损坏错误块与手选入口真实渲染",
            )
            corrupted_probe = assert_mount_chrome(state, "siyuan", "siyuan.discovery_error")
            report.must(
                corrupted_probe.get("loading") is False
                and corrupted_probe.get("candidates") == []
                and corrupted_probe.get("discovery_error") == "本机登记信息格式无法识别，请手动选择文件夹",
                "ext_vault.mount.siyuan.discovery_error",
                "思源登记格式损坏时给出可读错误并清空候选",
                f"loading={corrupted_probe.get('loading')} discovery_error={corrupted_probe.get('discovery_error')} candidates={corrupted_probe.get('candidates')}",
            )
            corruption_error_rect = mount_error_rect(state)
            corruption_manual_rect = mount_rect(state, "mount:manual")
            report.must(
                corrupted_probe.get("error") is None
                and corrupted_probe.get("resolved") is False
                and corrupted_probe.get("can_submit") is False
                and rect_center(corruption_error_rect) is not None
                and rect_center(corruption_manual_rect) is not None,
                "ext_vault.mount.siyuan.discovery_error.fallback",
                "思源发现失败时阻止提交且保留手选入口与错误块",
                f"error={corrupted_probe.get('error')} manual={corruption_manual_rect} err_rect={corruption_error_rect}",
            )
            session.shot("vault-siyuan-discovery-error", session.main_id)
            session.key("escape")
            closed = wait_mount_closed("思源发现错误态 Esc 关闭弹窗")
            report.must(
                not mount_state(closed),
                "ext_vault.mount.siyuan.discovery_error.esc",
                "思源发现错误态 Esc 关闭弹窗",
                "",
            )
            write_isolated_logseq_graphs(env, work, [])
            write_isolated_siyuan_workspaces(env, work, [])

            # 只读无副作用：所有发现/手动/自动挂载夹具目录内容、权限、mtime 不变
            vault_digest_after = {str(path): tree_digest(path) for path in readonly_roots}
            report.must(
                vault_digest_after == vault_digest_before,
                "ext_vault.readonly.digest",
                "Quiet/Obsidian/Logseq/思源只读夹具目录内容/权限/mtime 未被修改",
                f"roots={len(readonly_roots)}",
            )

            # 3) 同一居中壳：空态/手选/自动发现，以及四类入口之间
            for kind in ("quiet", "obsidian", "logseq", "siyuan"):
                entries = sheets_by_kind[kind]
                if len(entries) < 2:
                    report.must(False, f"ext_vault.{kind}.shell_samples", f"{kind} 居中壳样本不足", str(entries))
                    continue
                base_tag, base_rect = entries[0]
                for tag, rect in entries[1:]:
                    report.must(
                        same_shell_rect(base_rect, rect),
                        f"ext_vault.{kind}.shell_consistent.{tag}",
                        f"{kind} 空态/手选/自动发现共用同一居中壳",
                        f"{base_tag}:{base_rect} vs {tag}:{rect}",
                    )
            q_shells = sheets_by_kind["quiet"]
            o_shells = sheets_by_kind["obsidian"]
            if q_shells and o_shells:
                q_rect = q_shells[0][1]
                o_rect = o_shells[0][1]
                report.must(
                    same_shell_rect(q_rect, o_rect),
                    "ext_vault.cross_kind.same_shell",
                    "Quiet 与 Obsidian 旧入口打开同一居中壳",
                    f"quiet={q_rect} obsidian={o_rect}",
                )
            if q_shells:
                q_rect = q_shells[0][1]
                for kind in ("logseq", "siyuan"):
                    entries = sheets_by_kind[kind]
                    if not entries:
                        report.must(False, f"ext_vault.mount.{kind}.shell_baseline", f"{kind} 缺少可比较的共享壳样本", str(entries))
                        continue
                    for tag, rect in entries:
                        report.must(
                            same_shell_rect(q_rect, rect),
                            f"ext_vault.mount.{kind}.same_shell.{tag}",
                            f"{kind} 接入弹窗与 Quiet 表单共用同一 420px 居中壳",
                            f"quiet={q_rect} {kind}.{tag}={rect}",
                        )

        run_phase("external-vaults", phase_external_vaults)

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

        # 外部仓库发现夹具：mock quiet CLI、Quiet/Obsidian 库、隔离配置读写与越界拒绝
        vault_work = root / "vault-env"
        vf = generate_vault_discovery_fixtures(vault_work / "vault-discovery")
        assert Path(vf["quiet_auto"], ".assets", "quiet-a.png").read_bytes().startswith(b"\x89PNG")
        assert Path(vf["quiet_manual"], ".assets", "manual.png").is_file()
        assert Path(vf["obsidian_auto"], ".obsidian", "app.json").is_file()
        assert Path(vf["obsidian_auto"], "assets", "obs-a.png").is_file()
        assert Path(vf["obsidian_manual"], "assets", "manual.png").is_file()
        assert Path(vf["logseq_auto"], "logseq", "config.edn").is_file()
        assert Path(vf["logseq_auto"], "pages").is_dir() and Path(vf["logseq_auto"], "journals").is_dir()
        assert Path(vf["logseq_auto"], "assets", "logseq-a.png").read_bytes().startswith(b"\x89PNG")
        assert Path(vf["logseq_manual"], "assets", "manual.png").is_file()
        assert not Path(vf["logseq_stale"]).exists()
        assert not Path(vf["logseq_invalid_no_config"], "logseq", "config.edn").exists()
        assert not Path(vf["logseq_invalid_no_assets"], "assets").exists()
        assert Path(vf["logseq_invalid_db_version"], "db.sqlite").is_file()
        siyuan_auto_conf = json.loads(Path(vf["siyuan_auto"], "conf", "conf.json").read_text(encoding="utf-8"))
        assert siyuan_auto_conf["system"]["kernelVersion"] == "3.1.0"
        assert Path(vf["siyuan_auto"], "data", "assets", "sy-a.png").is_file()
        siyuan_legacy_conf = json.loads(Path(vf["siyuan_legacy"], "conf", "conf.json").read_text(encoding="utf-8"))
        assert "kernelVersion" not in siyuan_legacy_conf
        assert set(siyuan_legacy_conf) == {"appearance", "editor", "fileTree", "lang"}
        assert Path(vf["siyuan_legacy"], "data", "assets", "legacy-a.png").read_bytes().startswith(b"\x89PNG")
        assert Path(vf["siyuan_manual"], "data", "assets", "manual.png").is_file()
        assert not Path(vf["siyuan_stale"]).exists()
        assert not Path(vf["siyuan_invalid_no_conf"], "conf", "conf.json").exists()
        assert not Path(vf["siyuan_invalid_no_assets"], "data", "assets").exists()
        siyuan_sparse_conf = json.loads(Path(vf["siyuan_invalid_no_kernel"], "conf", "conf.json").read_text(encoding="utf-8"))
        assert "kernelVersion" not in siyuan_sparse_conf and set(siyuan_sparse_conf) == {"version"}
        assert vf["expected"] == {
            "quiet_auto": 2,
            "quiet_manual": 1,
            "obsidian_auto": 2,
            "obsidian_manual": 1,
            "logseq_auto": 2,
            "logseq_manual": 1,
            "siyuan_auto": 2,
            "siyuan_legacy": 2,
            "siyuan_manual": 1,
        }
        assert encode_logseq_graph_filename("/tmp/Graph") == "logseq_local_++tmp++Graph.transit"
        assert encode_logseq_graph_filename("a:b/c") == "logseq_local_a+3A+b++c.transit"
        assert vf["logseq_alias_entry"].endswith("/.")
        assert os.path.realpath(vf["logseq_alias_entry"]) == os.path.realpath(vf["logseq_auto"])
        assert vf["siyuan_alias_entry"].endswith("/.")
        assert os.path.realpath(vf["siyuan_alias_entry"]) == os.path.realpath(vf["siyuan_auto"])
        assert encode_logseq_graph_filename(vf["logseq_alias_entry"]) != encode_logseq_graph_filename(vf["logseq_auto"])
        cli = Path(vf["quiet_cli"])
        assert os.access(cli, os.X_OK)
        empty_out = subprocess.run([str(cli), "folders", "--json"], capture_output=True, text=True, check=True)
        assert json.loads(empty_out.stdout)["folders"] == []
        set_mock_quiet_libraries(
            vf,
            [{"name": vf["quiet_auto_name"], "path": vf["quiet_auto"], "default": True, "available": True}],
        )
        listed = subprocess.run([str(cli), "folders", "--json"], capture_output=True, text=True, check=True)
        folders = json.loads(listed.stdout)["folders"]
        assert len(folders) == 1 and folders[0]["name"] == vf["quiet_auto_name"]
        bad_cli = subprocess.run([str(cli), "ls"], capture_output=True, text=True)
        assert bad_cli.returncode != 0
        vault_env = harness.isolated_env(vault_work, lib, demo_library=False)
        vault_env["FULLFOLD_QUIET_CLI"] = vf["quiet_cli"]
        assert assert_quiet_mock_isolated(vault_env, vault_work) == vf["quiet_cli"]
        outside_cli = vault_work / "outside-quiet"
        outside_cli.write_text("#!/bin/sh\n", encoding="utf-8")
        outside_cli.chmod(0o755)
        try:
            assert_quiet_mock_isolated({"FULLFOLD_QUIET_CLI": str(outside_cli)}, vault_work / "nested")
        except RuntimeError:
            pass
        else:
            raise AssertionError("隔离外 mock Quiet CLI 应被拒绝")
        cfg_path = write_isolated_obsidian_config(vault_env, vault_work, [Path(vf["obsidian_auto"])])
        assert vault_work.resolve().joinpath("home") in cfg_path.resolve().parents
        cfg = json.loads(cfg_path.read_text(encoding="utf-8"))
        assert list(cfg["vaults"].values())[0]["path"] == vf["obsidian_auto"]
        write_isolated_obsidian_config(vault_env, vault_work, [])
        assert not cfg_path.exists()
        try:
            isolated_obsidian_config_path({"HOME": str(root)}, vault_work)
        except RuntimeError:
            pass
        else:
            raise AssertionError("隔离外 HOME 的 Obsidian 配置路径应被拒绝")

        # 隔离 HOME 下的 Logseq 图索引与思源 workspace.json（有效/过期/重复/无效源）
        logseq_files = write_isolated_logseq_graphs(
            vault_env,
            vault_work,
            [vf["logseq_auto"], vf["logseq_alias_entry"], vf["logseq_stale"]],
        )
        assert len(logseq_files) == 3
        logseq_dir = vault_work.resolve() / "home" / ".logseq" / "graphs"
        assert all(path.parent == logseq_dir and path.is_file() for path in logseq_files)
        assert (logseq_dir / encode_logseq_graph_filename(vf["logseq_auto"])).read_bytes().startswith(b"rw_gaps synthetic")
        assert len({path.name for path in logseq_files}) == 3
        assert encode_logseq_graph_filename(vf["logseq_alias_entry"]) in {path.name for path in logseq_files}
        assert len(list(logseq_dir.glob("logseq_local_*.transit"))) == 3
        assert write_isolated_logseq_graphs(vault_env, vault_work, []) == []
        assert list(logseq_dir.glob("logseq_local_*.transit")) == []
        siyuan_cfg = write_isolated_siyuan_workspaces(
            vault_env,
            vault_work,
            [vf["siyuan_auto"], vf["siyuan_auto"], vf["siyuan_alias_entry"], vf["siyuan_stale"]],
        )
        assert siyuan_cfg == vault_work.resolve() / "home" / ".config" / "siyuan" / "workspace.json"
        assert json.loads(siyuan_cfg.read_text(encoding="utf-8")) == [
            vf["siyuan_auto"],
            vf["siyuan_auto"],
            vf["siyuan_alias_entry"],
            vf["siyuan_stale"],
        ]
        write_isolated_siyuan_workspaces(vault_env, vault_work, [])
        assert json.loads(siyuan_cfg.read_text(encoding="utf-8")) == []
        try:
            write_isolated_logseq_graphs({"HOME": str(root)}, vault_work, [])
        except RuntimeError:
            pass
        else:
            raise AssertionError("隔离外 HOME 的 Logseq 图目录写入应被拒绝")
        try:
            write_isolated_siyuan_workspaces({"HOME": str(root)}, vault_work, [])
        except RuntimeError:
            pass
        else:
            raise AssertionError("隔离外 HOME 的 SiYuan 配置写入应被拒绝")

        # 统一外部仓库表单探针读取与居中判定
        sample = {
            "external_vault_picker": {
                "open": True,
                "kind": "quiet",
                "loading": False,
                "items": [{"name": "库", "path": "/tmp/x", "available": True, "imported": False}],
                "manual_available": True,
                "can_confirm": False,
            },
            "named_rects": {
                "vault:dialog": [280.0, 200.0, 520.0, 400.0],
                "vault:logo": [300.0, 220.0, 24.0, 24.0],
                "vault:manual": [600.0, 500.0, 80.0, 28.0],
                "vault:confirm": [690.0, 500.0, 80.0, 28.0],
            },
        }
        assert vault_picker_open(sample, "quiet") and not vault_picker_open(sample, "obsidian")
        assert vault_picker_state(sample, "quiet")["items"][0]["name"] == "库"
        assert vault_picker_state({**sample, "external_vault_picker": {"open": False}}, "quiet") == {}
        assert vault_picker_rect(sample, "dialog") == [280.0, 200.0, 520.0, 400.0]
        assert vault_picker_rect(sample, "confirm") == [690.0, 500.0, 80.0, 28.0]
        assert vault_picker_rect(sample, "input") is None
        assert vault_item_path({"root": "/tmp/vault"}) == "/tmp/vault"
        assert vault_item_path({"path": "/tmp/quiet"}) == "/tmp/quiet"
        # 兼容 #2 当前 quiet_repo_picker / obsidian_picker 探针形状
        legacy_state = {
            "quiet_gallery": {"picker_open": True, "obsidian_picker_open": False},
            "quiet_repo_picker": {"loading": False, "error": None, "selected": None, "can_confirm": False, "libraries": []},
            "obsidian_picker": {
                "loading": False,
                "selected": None,
                "can_confirm": False,
                "vaults": [{"name": "V", "root": "/tmp/V", "scan_root": "/tmp/V/assets"}],
            },
        }
        q_legacy = vault_picker_state(legacy_state, "quiet")
        assert q_legacy["open"] is True and q_legacy["kind"] == "quiet" and q_legacy["items"] == []
        legacy_state["quiet_gallery"].update({"picker_open": False, "obsidian_picker_open": True})
        o_legacy = vault_picker_state(legacy_state, "obsidian")
        assert o_legacy["open"] is True and o_legacy["kind"] == "obsidian"
        assert vault_item_path(o_legacy["items"][0]) == "/tmp/V"
        assert vault_picker_rect(
            {
                "named_rects": {"qrp:dialog": [330.0, 250.0, 420.0, 300.0]},
            },
            "dialog",
            "quiet",
        ) == [330.0, 250.0, 420.0, 300.0]
        assert rect_centered_problem([280.0, 200.0, 520.0, 400.0], 1080.0, 800.0) == ""
        assert "未居中" in rect_centered_problem([280.0, 16.0, 520.0, 400.0], 1080.0, 800.0)
        assert "无效" in rect_centered_problem(None, 1080.0, 800.0)
        assert same_shell_rect([330.0, 250.0, 420.0, 300.0], [330.5, 249.6, 420.4, 301.0])
        assert not same_shell_rect([330.0, 250.0, 420.0, 300.0], [330.0, 252.0, 420.0, 300.0])
        assert not same_shell_rect([330.0, 250.0, 420.0, 300.0], [330.0, 250.0, 520.0, 300.0])
        assert not same_shell_rect(None, [330.0, 250.0, 420.0, 300.0])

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

        # 外部仓库一级菜单契约：按能力插入 iCloud 照片，顺序与侧栏入口一致
        mac_menu = external_add_menu_keys(True)
        other_menu = external_add_menu_keys(False)
        assert mac_menu == [
            "ext_add:quiet",
            "ext_add:obsidian",
            "ext_add:logseq",
            "ext_add:siyuan",
            "ext_add:apple-photos",
            "ext_add:eagle",
            "ext_add:folder",
        ]
        assert other_menu == [key for key in mac_menu if key != "ext_add:apple-photos"]
        assert not set(EXTERNAL_ADD_MENU_REMOVED_KEYS) & set(mac_menu)
        assert list(MOUNT_PRESET_MENU_KEY.values()) == [
            "ext_add:logseq",
            "ext_add:siyuan",
            "ext_add:folder",
        ]
        assert not set(MOUNT_DIALOG_REQUIRED_RECTS) & set(MOUNT_DIALOG_REMOVED_RECTS)
        assert {"mount:preset", "mount:skip-cloud", "mount:keep-offline"} <= set(MOUNT_DIALOG_REMOVED_RECTS)

        # 视口边界：弹窗/菜单在常规与 1040×660 窄窗都不越界，越右/越底/负坐标可识别
        assert rect_inside_viewport([100, 100, 420, 300], 1080, 800)
        assert not rect_inside_viewport([700, 100, 420, 300], 1080, 800)
        assert not rect_inside_viewport([100, 520, 420, 300], 1080, 800)
        assert not rect_inside_viewport([-20, 20, 420, 300], 1080, 800)
        assert rect_inside_viewport([300, 200, 420, 300], 1040, 660)
        assert not rect_inside_viewport([300, 400, 420, 300], 1040, 660)

        # 菜单行顺序/越界判定（正反例）
        good_rows = {key: [100.0, 60.0 + i * 36.0, 204.0, 32.0] for i, key in enumerate(mac_menu)}
        assert menu_layout_problem(good_rows, mac_menu, 1080, 800) == ""
        bad_order = dict(good_rows)
        bad_order[mac_menu[3]] = [100.0, 60.0 + 36.0, 204.0, 32.0]
        assert "顺序异常" in menu_layout_problem(bad_order, mac_menu, 1080, 800)
        bad_bounds = dict(good_rows)
        bad_bounds[mac_menu[-1]] = [900.0, 60.0 + 8 * 36.0, 204.0, 32.0]
        assert "越界" in menu_layout_problem(bad_bounds, mac_menu, 1080, 800)
        missing_row = dict(good_rows)
        missing_row.pop(mac_menu[0])
        assert "无可点击矩形" in menu_layout_problem(missing_row, mac_menu, 1080, 800)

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
        legacy_targets = write_isolated_settings(
            root / "settings-legacy",
            lib,
            quiet_repos=[{"name": "截图目录", "path": "/tmp/legacy-shots", "kind": "screenshots"}],
        )
        legacy_saved = json.loads(legacy_targets[0].read_text(encoding="utf-8"))
        assert legacy_saved["quiet_repos"] == [
            {"name": "截图目录", "path": "/tmp/legacy-shots", "kind": "screenshots"}
        ]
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
        "      external-vaults 阶段 FULLFOLD_QUIET_CLI 指向工作目录内 mock 脚本，obsidian.json、.logseq/graphs 与 .config/siyuan/workspace.json 只写隔离 HOME；",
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
        "9. external-mount：真实点击侧栏外部仓库 + 打开一级菜单，核对条目（Quiet/Obsidian/Logseq/思源/iCloud 照片按能力/Eagle/分隔线/挂载本机文件夹…）齐全、顺序、矩形与 1040×660 窄窗不越界，确认已移除的截图目录/Telegram 入口不再出现；真实点击 Logseq/思源/挂载本机文件夹入口进入固定类型 420px 弹窗（无来源预设下拉与两个锁定开关）；只读声明/浅深/窄窗；根焦点与名称输入框 Esc/还焦；经 `mount=inject:<path>` 替代系统 rfd 后真实点击「选择」走完全相同校验/扫描根/默认名/提交路径；Logseq/思源/挂载本机文件夹 挂载；空目录；错误态（LogseqNotVault/LogseqAssetsMissing/SymlinkEscape/SiYuanInternalDir/SiYuanAssetsMissing）；重复变体（符号链接别名/./..//大小写）；权限丢失离线保留列表 + 真实点击重新连接；断开/重连；预置旧 settings 的截图目录/Telegram 旧挂载仍载入并可只读浏览；源目录逐文件 sha256/mtime/mode 只读指纹不变。",
        "10. external-vaults：隔离 mock quiet CLI 输出、隔离 HOME 下 obsidian.json、.logseq/graphs/*.transit 文件名与 .config/siyuan/workspace.json 验证四类入口进入统一外部仓库表单：未发现空态、配置模拟源后自动发现（有效/过期/重复/无效源过滤与去重；思源覆盖现代正例、无 kernelVersion 的可信旧版正例与无其他证据的待确认反例）、真实点击候选后确认接入、经 `quiet_picker=manual:<path>`/`obsidian_picker=manual:<path>` 或 `mount=inject:<path>`+真实点击手动选择入口替代原生选择框兜底；校验 Logseq 文件版/思源拒绝失效路径、缺附件与数据库版图谱；校验同一 420px 居中壳、Logo/手动选择/接入按钮真实矩形、根焦点与输入框焦点 Esc、关闭还焦、只读声明、附件目录只读扫描与源目录指纹不变；验收结束清理临时仓库；不接触真实配置。",
        "11. shutdown：关闭残留独立窗，driver quit 优雅退出（未强杀、exit=0）。",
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
    parser = argparse.ArgumentParser(description="RW Gaps 无焦点真窗验收（独立阅读窗 / 外部仓库固定入口 / AI 对话）")
    parser.add_argument("--self-test", action="store_true", help="运行纯 Python 自测（不启动 GUI）")
    parser.add_argument("--generate-fixtures", metavar="DIR", help="在仓库外目录生成合成夹具（DIR/library, DIR/external）")
    parser.add_argument("--plan", action="store_true", help="打印真机剧本结构与限制（不启动 GUI）")
    parser.add_argument("--run", action="store_true", help="启动真窗无焦点验收（macOS；证据写入 --out）")
    parser.add_argument("--binary", help="带 devtools,gpui-driver 的 fullfold 可执行文件")
    parser.add_argument("--out", help="证据输出目录（仓库外；默认系统临时目录/fullfold-ab-20261225/rw-gaps）")
    parser.add_argument("--only", metavar="PHASES", help="仅运行指定阶段（逗号分隔，如 external-mount；shutdown 始终执行）")
    parser.add_argument("--allow-focus-steal", action="store_true", help="允许在没有免焦点能力的平台启动窗口（仅隔离 VM/Sandbox）")
    args = parser.parse_args(argv)
    if args.only:
        requested = {p.strip() for p in args.only.split(",") if p.strip()}
        known = {
            "startup", "chat-sites", "details-copy", "multiwindow", "sync",
            "safe-state", "drag-compare-main", "theme-reopen", "external-mount",
            "external-vaults",
        }
        unknown = requested - known
        if unknown:
            parser.error(f"未知阶段：{', '.join(sorted(unknown))}")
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
