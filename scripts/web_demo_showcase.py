#!/usr/bin/env python3
"""把本机 Fullfold 精选演示素材库转成网页试玩按需加载的静态资源。

素材库默认在 Windows 系统盘的临时目录下（`<SystemDrive>:\\temp\\fullfold-showcase-kit`，
可用 `FULLFOLD_SHOWCASE_KIT` 覆盖）。脚本输出到网页演示包：

    <out>/demo-assets/showcase/manifest.json   运行期清单（条目/文件夹/正文/批注）
    <out>/demo-assets/showcase/images/*.webp   63 张精选图（长边 1600，预算 280 KB）
    <out>/demo-assets/showcase/images/thumbs/  列表缩略图（长边 720，预算 120 KB，适配 2x Retina）
    <out>/demo-assets/showcase/clips/<id>/     剪藏封面、内联配图与本地化离线快照

没有外置素材库时不报错、不写任何文件：网页试玩回退到内置 24 图样本，
CI 与普通开发机的 wasm 门禁完全不受影响。
"""

from __future__ import annotations

import io
import json
import os
import re
import shutil
import sys
from datetime import datetime
from pathlib import Path

PREFIX = "demo-assets/showcase"
EN_TRANSLATIONS = Path(__file__).resolve().parent / "web_demo_i18n_en.json"
DEFAULT_WIN_KIT = Path(os.environ.get("SystemDrive", "C:") + "\\temp") / "fullfold-showcase-kit"
COLOR_CENTERS = [
    ("#EF4444", "红"),
    ("#F97316", "橙"),
    ("#EAB308", "黄"),
    ("#10B981", "绿"),
    ("#06B6D4", "青"),
    ("#3B82F6", "蓝"),
    ("#8B5CF6", "紫"),
    ("#EC4899", "粉"),
    ("#92400E", "棕"),
    ("#F5F5F5", "白"),
    ("#737373", "灰"),
    ("#171717", "黑"),
]
COLOR_DISTANCE_SQ = 88 * 88
GALLERY_MAX_EDGE = 1600
GALLERY_MAX_BYTES = 280 * 1024
# 列表缩略图长边 720 覆盖 Retina 2x 屏的卡片显示尺寸（CSS 360px），不再拉伸发糊。
# 点开快看/大图预览仍读取 GALLERY_MAX_EDGE 的原图，清晰度不受影响。
THUMB_MAX_EDGE = 720
THUMB_MAX_BYTES = 120 * 1024
CLIP_MAX_EDGE = 1600
CLIP_MAX_BYTES = 240 * 1024
INLINE_MAX_EDGE = 1440
INLINE_MAX_BYTES = 200 * 1024
MIN_EDGE = 1200
# 质量阶梯：先在该质量档内满足体积预算；缩略图独立一档，保留 2x 卡片锐度。
ENCODE_QUALITIES = (90, 86, 82, 78)
THUMB_QUALITIES = (88, 84, 80, 76)

MD_IMAGE = re.compile(r"(!\[[^\]]*\]\(\s*<?)([^)\s>]+)([^)]*\))")
HTML_IMAGE = re.compile(r"(<img\b[^>]*?\bsrc=[\"'])([^\"']+)([\"'])")
REMOTE_PREFIXES = ("http://", "https://", "data:", "//", "mailto:")


def is_kit(path: Path) -> bool:
    return (path / "library" / ".fullfold" / "library.json").is_file()


def resolve_kit() -> Path | None:
    env = os.environ.get("FULLFOLD_SHOWCASE_KIT")
    if env:
        path = Path(env).expanduser()
        return path if is_kit(path) else None
    if os.name == "nt" and is_kit(DEFAULT_WIN_KIT):
        return DEFAULT_WIN_KIT
    return None


def clean_stale(out: Path) -> None:
    root = out / "demo-assets" / "showcase"
    for name in ("manifest.json", "images", "clips"):
        target = root / name
        if target.is_dir():
            shutil.rmtree(target)
        elif target.exists():
            target.unlink()


def load_json(path: Path) -> dict:
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except (OSError, UnicodeDecodeError, json.JSONDecodeError) as exc:
        raise SystemExit(f"无法读取 JSON {path}: {exc}") from exc


def load_en_translations() -> dict:
    """读取随仓库维护的英文演示内容映射（文件夹 / 标签 / 条目标题与正文）。"""
    if not EN_TRANSLATIONS.is_file():
        raise SystemExit(f"缺少英文演示映射：{EN_TRANSLATIONS}")
    data = load_json(EN_TRANSLATIONS)
    return {
        "folders": data.get("folders") or {},
        "tags": data.get("tags") or {},
        "items": data.get("items") or {},
    }


def epoch_ms(value: str | None) -> int:
    if not value:
        return 0
    text = str(value).strip().replace("Z", "+00:00")
    try:
        return int(datetime.fromisoformat(text).timestamp() * 1000)
    except ValueError:
        return 0


def parse_hex(value: str) -> tuple[int, int, int] | None:
    text = value.strip().lstrip("#")
    if len(text) != 6:
        return None
    try:
        return int(text[0:2], 16), int(text[2:4], 16), int(text[4:6], 16)
    except ValueError:
        return None


def color_near(left: str, right: str) -> bool:
    a, b = parse_hex(left), parse_hex(right)
    if a is None or b is None:
        return False
    distance = sum((x - y) ** 2 for x, y in zip(a, b))
    return distance <= COLOR_DISTANCE_SQ


def encode_webp(
    src: Path,
    dest: Path,
    max_edge: int,
    max_bytes: int,
    qualities: tuple[int, ...] = ENCODE_QUALITIES,
) -> tuple[int, int, int]:
    """转成高质量轻量 WebP：先限长边并逐级降质量，仍超标再缩尺寸。

    细节极密的照片在 1600px 下可能超过预算，此时按比例缩小，但最低只降到
    MIN_EDGE（1200），绝不再为了死卡小体积把照片砍到发糊。
    """
    from PIL import Image

    try:
        with Image.open(src) as opened:
            source = opened.convert("RGB")
    except (OSError, ValueError) as exc:
        raise SystemExit(f"无法读取图片 {src}: {exc}") from exc
    edge = max_edge
    data = b""
    scaled = source
    while True:
        if max(source.size) > edge:
            scale = edge / max(source.size)
            scaled = source.resize(
                (max(1, round(source.width * scale)), max(1, round(source.height * scale))),
                Image.Resampling.LANCZOS,
            )
        else:
            scaled = source
        for quality in qualities:
            buffer = io.BytesIO()
            scaled.save(buffer, format="WEBP", quality=quality, method=6)
            data = buffer.getvalue()
            if len(data) <= max_bytes:
                dest.parent.mkdir(parents=True, exist_ok=True)
                dest.write_bytes(data)
                return scaled.width, scaled.height, len(data)
        if edge <= MIN_EDGE:
            break
        edge = max(MIN_EDGE, int(edge * 0.85))
    dest.parent.mkdir(parents=True, exist_ok=True)
    dest.write_bytes(data)
    return scaled.width, scaled.height, len(data)


def convert_reference(
    reference: str,
    base_dir: Path,
    item_id: str,
    item_dir: Path,
    out: Path,
    cache: dict[str, tuple[str, int, int]],
    max_edge: int,
    max_bytes: int,
    relative_result: bool,
) -> str:
    """把本地图片引用转成 WebP，返回清单伪路径或快照内的相对路径。"""
    clean = reference.split("#", 1)[0].split("?", 1)[0]
    if not clean or clean.startswith(REMOTE_PREFIXES):
        return reference
    source = (base_dir / clean).resolve()
    try:
        rel = source.relative_to(item_dir)
    except ValueError:
        return reference
    if not source.is_file():
        raise SystemExit(f"引用的图片不存在：{source}")
    key = str(source)
    if key not in cache:
        if rel.parts and rel.parts[0] == "files":
            rest = Path(*rel.parts[1:])
        else:
            rest = Path("assets") / rel
        clip_rel = Path("clips") / item_id / rest.with_suffix(".webp")
        dest = out / PREFIX / clip_rel
        width, height, _ = encode_webp(source, dest, max_edge, max_bytes)
        cache[key] = (f"{PREFIX}/{clip_rel.as_posix()}", width, height)
    pseudo, width, height = cache[key]
    if relative_result:
        return Path(pseudo).relative_to(PREFIX + "/clips/" + item_id).as_posix()
    return pseudo


def rewrite_markdown(
    markdown: str,
    item_id: str,
    item_dir: Path,
    out: Path,
    cache: dict[str, tuple[str, int, int]],
) -> tuple[str, list[dict]]:
    inline: dict[str, dict] = {}

    def replace(pattern: re.Pattern[str], text: str) -> str:
        def handle(match: re.Match[str]) -> str:
            pseudo = convert_reference(
                match.group(2),
                item_dir,
                item_id,
                item_dir,
                out,
                cache,
                INLINE_MAX_EDGE,
                INLINE_MAX_BYTES,
                relative_result=False,
            )
            if pseudo.startswith(PREFIX + "/"):
                cached = cache.get(str((item_dir / match.group(2)).resolve()))
                if cached is not None:
                    _, width, height = cached
                    inline[pseudo] = {"path": pseudo, "width": width, "height": height}
            return match.group(1) + pseudo + match.group(3)

        return pattern.sub(handle, text)

    markdown = replace(MD_IMAGE, markdown)
    markdown = replace(HTML_IMAGE, markdown)
    return markdown, list(inline.values())


def relocate_highlights(markdown: str, highlights: list[dict]) -> list[dict]:
    relocated = []
    for highlight in highlights:
        if not isinstance(highlight, dict):
            continue
        next_highlight = dict(highlight)
        quote = str(highlight.get("quote") or "")
        if quote:
            positions = [m.start() for m in re.finditer(re.escape(quote), markdown)]
            if not positions:
                raise SystemExit(f"批注引文在正文中找不到：{quote[:40]}")
            original = int(highlight.get("start") or 0)
            chosen = min(
                positions,
                key=lambda pos: abs(len(markdown[:pos].encode("utf-8")) - original),
            )
            start = len(markdown[:chosen].encode("utf-8"))
            next_highlight["start"] = start
            next_highlight["end"] = start + len(quote.encode("utf-8"))
        relocated.append(next_highlight)
    return relocated


def localize_snapshot(
    item_dir: Path,
    item_id: str,
    out: Path,
    cache: dict[str, tuple[str, int, int]],
) -> str | None:
    source = item_dir / "files" / "snapshot.html"
    if not source.is_file():
        return None
    html = source.read_text(encoding="utf-8")

    def handle(match: re.Match[str]) -> str:
        converted = convert_reference(
            match.group(2),
            item_dir / "files",
            item_id,
            item_dir,
            out,
            cache,
            INLINE_MAX_EDGE,
            INLINE_MAX_BYTES,
            relative_result=True,
        )
        return match.group(1) + converted + match.group(3)

    html = HTML_IMAGE.sub(handle, html)
    # 快照通常没有 favicon；补一个 data URI，避免浏览器另起 /favicon.ico 404。
    if 'rel="icon"' not in html and "</head>" in html:
        html = html.replace(
            "</head>", '  <link rel="icon" href="data:," />\n</head>', 1
        )
    dest = out / PREFIX / "clips" / item_id / "snapshot.html"
    dest.parent.mkdir(parents=True, exist_ok=True)
    dest.write_text(html, encoding="utf-8")
    return f"{PREFIX}/clips/{item_id}/snapshot.html"


def build(out: Path, kit: Path) -> None:
    clean_stale(out)
    library_root = kit / "library"
    library = load_json(library_root / ".fullfold" / "library.json")
    library_folders = library.get("folders") or []
    folder_meta = {
        folder["id"]: folder
        for folder in library_folders
        if isinstance(folder, dict) and isinstance(folder.get("id"), str)
    }
    folder_ids_by_name = {
        folder.get("name"): folder["id"]
        for folder in folder_meta.values()
        if isinstance(folder.get("name"), str)
    }
    # 官方素材库的清单补全孤条的归属（个别条目 item.json 的 folders 为空）。
    gallery_folders: dict[str, str] = {}
    curated_manifest = kit / "manifest.json"
    if curated_manifest.is_file():
        for entry in load_json(curated_manifest).get("gallery", []):
            if entry.get("folder"):
                gallery_folders[entry["id"]] = entry["folder"]

    translations = load_en_translations()
    tag_en = {str(k).lower(): str(v) for k, v in translations["tags"].items()}
    image_count = 0
    article_count = 0
    video_count = 0
    highlight_count = 0
    snapshot_count = 0
    color_hits = {name: 0 for _, name in COLOR_CENTERS}
    items: list[dict] = []
    used_folders: set[str] = set()
    cache: dict[str, tuple[str, int, int]] = {}

    for item_json in sorted(library_root.rglob("item.json")):
        item_dir = item_json.parent
        raw = load_json(item_json)
        kind = raw.get("kind")
        if kind == "video":
            # 网页试玩没有本地视频文件：过滤视频条目，避免出现死播放器。
            video_count += 1
            continue
        if kind not in ("image", "article"):
            continue
        item_id = str(raw.get("id") or "").strip()
        if not item_id:
            print(f"showcase: 跳过缺少 id 的条目：{item_json}", file=sys.stderr)
            continue
        item_folders = raw.get("folders") or []
        folders = [
            fid
            for fid in item_folders
            if isinstance(fid, str) and fid in folder_meta
        ]
        if not folders and item_id in gallery_folders:
            curated = folder_ids_by_name.get(gallery_folders[item_id])
            if curated:
                folders = [curated]
        used_folders.update(folders)
        status = str(raw.get("status") or "filed")
        if status == "archived":
            # 在线试玩要把 63 张精选图全部展示在「全部」里；归档态只留在桌面库。
            status = "filed"
        raw_tags = raw.get("tags") or []
        raw_palette = raw.get("palette") or []
        published_raw = raw.get("published_at")
        entry = {
            "id": item_id,
            "kind": kind,
            "title": str(raw.get("title") or ""),
            "note": str(raw.get("note") or ""),
            "tags": sorted(
                {str(tag).lower() for tag in raw_tags if isinstance(tag, str)}
            ),
            "folders": folders,
            "favorite": bool(raw.get("favorite")),
            "status": status,
            "added_at": epoch_ms(raw.get("added_at")),
            "palette": [str(swatch) for swatch in raw_palette if isinstance(swatch, str)],
            "source_url": raw.get("source_url"),
            "author": raw.get("author"),
            "published_at": str(published_raw)[:10] if published_raw else None,
            "excerpt": raw.get("excerpt"),
            "read": bool(raw.get("read")),
            "read_progress": float(raw.get("read_progress") or 0.0),
            "sha256": str(raw.get("sha256") or ""),
        }
        en_item = translations["items"].get(item_id) or {}
        entry["tags_en"] = sorted(
            {
                tag_en.get(str(tag).lower(), str(tag))
                for tag in raw_tags
                if isinstance(tag, str)
            }
        )
        if en_item.get("title"):
            entry["title_en"] = str(en_item["title"])
        if en_item.get("note"):
            entry["note_en"] = str(en_item["note"])
        if en_item.get("author"):
            entry["author_en"] = str(en_item["author"])
        if en_item.get("source_url"):
            entry["source_url_en"] = str(en_item["source_url"])

        if kind == "image":
            originals = sorted((item_dir / "files").glob("original.*"))
            if not originals:
                raise SystemExit(f"图片条目缺少 original 文件：{item_json}")
            dest = out / PREFIX / "images" / f"{item_id}.webp"
            width, height, size = encode_webp(
                originals[0], dest, GALLERY_MAX_EDGE, GALLERY_MAX_BYTES
            )
            thumb = out / PREFIX / "images" / "thumbs" / f"{item_id}.webp"
            encode_webp(
                originals[0], thumb, THUMB_MAX_EDGE, THUMB_MAX_BYTES, THUMB_QUALITIES
            )
            entry.update(
                {
                    "original_filename": dest.name,
                    "ext": "webp",
                    "bytes": size,
                    "width": width,
                    "height": height,
                    "asset": f"{PREFIX}/images/{dest.name}",
                    "thumb": f"{PREFIX}/images/thumbs/{thumb.name}",
                    "reading_min": 0,
                    "duration_ms": 0,
                }
            )
            image_count += 1
            for hex_value, name in COLOR_CENTERS:
                if any(color_near(hex_value, swatch) for swatch in entry["palette"]):
                    color_hits[name] += 1
            items.append(entry)
            continue

        # 文章：封面、内联图与离线快照全部本地化。
        cover = raw.get("cover")
        cover_pseudo = None
        cover_thumb = None
        if cover:
            cover_pseudo = convert_reference(
                str(cover),
                item_dir,
                item_id,
                item_dir,
                out,
                cache,
                CLIP_MAX_EDGE,
                CLIP_MAX_BYTES,
                relative_result=False,
            )
            cover_src = item_dir / str(cover)
            if cover_src.is_file():
                thumb_dest = out / PREFIX / "clips" / item_id / "cover-thumb.webp"
                encode_webp(
                    cover_src,
                    thumb_dest,
                    THUMB_MAX_EDGE,
                    THUMB_MAX_BYTES,
                    THUMB_QUALITIES,
                )
                cover_thumb = f"{PREFIX}/clips/{item_id}/cover-thumb.webp"
        markdown_path = item_dir / "files" / "content.md"
        if not markdown_path.is_file():
            raise SystemExit(f"文章缺少正文文件：{markdown_path}")
        markdown = markdown_path.read_text(encoding="utf-8")
        markdown, inline_images = rewrite_markdown(
            markdown, item_id, item_dir, out, cache
        )
        raw_highlights = raw.get("highlights") or []
        highlights = relocate_highlights(markdown, raw_highlights)
        snapshot = localize_snapshot(item_dir, item_id, out, cache)
        if snapshot:
            snapshot_count += 1
        highlight_count += len(highlights)
        entry.update(
            {
                "original_filename": "content.md",
                "ext": "md",
                "bytes": len(markdown.encode("utf-8")),
                "width": 0,
                "height": 0,
                "reading_min": int(raw.get("reading_min") or 0),
                "duration_ms": int(raw.get("duration_ms") or 0),
                "cover": cover_pseudo,
                "thumb": cover_thumb,
                "inline_images": inline_images,
                "markdown": markdown,
                "highlights": highlights,
                "snapshot": snapshot,
            }
        )
        if en_item.get("excerpt"):
            entry["excerpt_en"] = str(en_item["excerpt"])
        if en_item.get("markdown"):
            en_markdown, _ = rewrite_markdown(
                str(en_item["markdown"]), item_id, item_dir, out, cache
            )
            translated_highlights = en_item.get("highlights") or []
            en_highlights = []
            for index, raw_highlight in enumerate(raw_highlights):
                if not isinstance(raw_highlight, dict):
                    continue
                highlight = dict(raw_highlight)
                if index < len(translated_highlights):
                    translated = translated_highlights[index] or {}
                    if translated.get("quote"):
                        highlight["quote"] = str(translated["quote"])
                    if translated.get("note"):
                        highlight["note"] = str(translated["note"])
                en_highlights.append(highlight)
            en_highlights = relocate_highlights(en_markdown, en_highlights)
            entry["markdown_en"] = en_markdown
            entry["highlights_en"] = en_highlights
        article_count += 1
        items.append(entry)

    if image_count != 63:
        raise SystemExit(f"精选图数量应为 63，实际 {image_count}")
    if article_count == 0:
        raise SystemExit("没有可用的剪藏文章")

    empty_colors = [name for name, count in color_hits.items() if count == 0]
    if empty_colors:
        raise SystemExit(f"这些颜色筛选会留白：{empty_colors}")

    folders = [
        {
            "id": folder["id"],
            "name": str(folder.get("name") or ""),
            "name_en": str(
                translations["folders"].get(
                    str(folder.get("name") or ""), str(folder.get("name") or "")
                )
            ),
            "parent": folder.get("parent"),
            "scope": folder.get("scope", "gallery"),
        }
        for folder in library_folders
        if isinstance(folder, dict) and folder.get("id") in used_folders
    ]
    items.sort(key=lambda entry: (entry["kind"] != "image", -entry["added_at"]))
    manifest = {
        "version": 1,
        "generated_at": datetime.now().astimezone().isoformat(timespec="seconds"),
        "source": "Fullfold 官方演示素材库",
        "counts": {
            "images": image_count,
            "articles": article_count,
            "videos_skipped": video_count,
            "highlights": highlight_count,
            "snapshots": snapshot_count,
        },
        "color_buckets": color_hits,
        "folders": folders,
        "items": items,
    }
    manifest_path = out / PREFIX / "manifest.json"
    manifest_path.parent.mkdir(parents=True, exist_ok=True)
    manifest_path.write_text(
        json.dumps(manifest, ensure_ascii=False, indent=1), encoding="utf-8"
    )

    gallery_files = sorted((out / PREFIX / "images").glob("*.webp"))
    gallery_thumbs = sorted((out / PREFIX / "images" / "thumbs").glob("*.webp"))
    clip_files = sorted((out / PREFIX / "clips").rglob("*.webp"))

    def stats(files: list[Path]) -> tuple[int, float, int, int]:
        sizes = [path.stat().st_size for path in files]
        total = sum(sizes)
        average = total / len(sizes) if sizes else 0
        return total, average, min(sizes) if sizes else 0, max(sizes) if sizes else 0

    gallery_total, gallery_avg, gallery_min, gallery_max = stats(gallery_files)
    thumb_total, thumb_avg, _, _ = stats(gallery_thumbs)
    clip_total, clip_avg, _, _ = stats(clip_files)
    print(
        f"showcase: {image_count} 图 · {article_count} 篇剪藏 · "
        f"{highlight_count} 处批注 · {snapshot_count} 份离线快照"
        f"（过滤 {video_count} 条视频）"
    )
    print(
        f"  画廊 WebP：{len(gallery_files)} 张，总 {gallery_total / 1024 / 1024:.2f} MB，"
        f"均 {gallery_avg / 1024:.1f} KB，最小 {gallery_min / 1024:.1f} KB，"
        f"最大 {gallery_max / 1024:.1f} KB"
    )
    print(
        f"  画廊缩略图：{len(gallery_thumbs)} 张，总 {thumb_total / 1024 / 1024:.2f} MB，"
        f"均 {thumb_avg / 1024:.1f} KB"
    )
    print(
        f"  剪藏配图：{len(clip_files)} 张，总 {clip_total / 1024 / 1024:.2f} MB，"
        f"均 {clip_avg / 1024:.1f} KB"
    )
    print("  12 色命中：" + " ".join(f"{name}={count}" for name, count in color_hits.items()))
    print(f"  清单：{manifest_path}")


def main() -> int:
    if len(sys.argv) != 2:
        sys.exit("用法：web_demo_showcase.py <网页演示输出目录>")
    out = Path(sys.argv[1]).resolve()
    kit = resolve_kit()
    if kit is None:
        clean_stale(out)
        # 写一个极小的「内置样本」标记而不是留空：运行期同样 fetch 清单，
        # 200 + mode=builtin 让无外置素材的预览也不会出现 404 噪声。
        marker = out / "demo-assets" / "showcase" / "manifest.json"
        marker.parent.mkdir(parents=True, exist_ok=True)
        marker.write_text('{"version":1,"mode":"builtin"}', encoding="utf-8")
        print(
            "showcase: 未发现外置演示素材库"
            f"（FULLFOLD_SHOWCASE_KIT 或 {DEFAULT_WIN_KIT}），"
            "回退内置 24 图样本"
        )
        return 0
    print(f"showcase: 读取 {kit}")
    build(out, kit)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
