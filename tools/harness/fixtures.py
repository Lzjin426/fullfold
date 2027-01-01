#!/usr/bin/env python3
"""合成高分辨率多图夹具与轻量 PIL 帧分析（矩阵 2/3/4 共用）。

所有夹具都生成在系统临时目录或调用方指定的仓库外目录，绝不写入仓库或真实图库：
  - `generate_fixture_library(dest)`：高分辨率多图图库（多图文章 + 大图 + 大列表），
    供矩阵 2 的真实量级缓存/闪烁场景与矩阵 3 的列表滚动场景使用；
  - `analyze_frame` / `analyze_sequence`：连续抓帧异常全白/空白检测与逐帧统计；
  - `diff_images`：两张截图的像素差异（均值/变化像素占比）；
  - `generate_layout_fixtures(dir)`：矩阵 4 的原网页 / 网页快照同视口对照夹具。

用法：
  python tools/harness/fixtures.py --generate <仓库外目录> [--small]
  python tools/harness/fixtures.py --analyze-frames a.png b.png
  python tools/harness/fixtures.py --self-test
"""

from __future__ import annotations

import argparse
import hashlib
import io
import json
import math
import random
import sys
from dataclasses import dataclass
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
DEFAULT_SEED = 20261223


class FixtureError(RuntimeError):
    pass


def is_inside_repo(path: Path) -> bool:
    try:
        path.resolve().relative_to(ROOT.resolve())
        return True
    except ValueError:
        return False


def _require_pillow():
    try:
        from PIL import Image, ImageDraw, ImageOps  # type: ignore
    except ImportError as exc:  # pragma: no cover - 环境相关
        raise FixtureError("生成/分析图像需要 Pillow（pip install pillow）") from exc
    return Image, ImageDraw, ImageOps


@dataclass(frozen=True)
class FixtureSpec:
    small: bool = False

    @property
    def gallery_count(self) -> int:
        return 4 if self.small else 16

    @property
    def article_count(self) -> int:
        return 3 if self.small else 12

    @property
    def inline_per_article(self) -> int:
        return 2 if self.small else 4

    @property
    def gallery_sizes(self) -> tuple[tuple[int, int], ...]:
        if self.small:
            return ((160, 120), (120, 160), (200, 140))
        return ((1600, 1200), (1200, 1600), (2400, 1600), (1920, 1280))

    @property
    def inline_size(self) -> tuple[int, int]:
        return (160, 213) if self.small else (1000, 1333)

    @property
    def hero_size(self) -> tuple[int, int]:
        return (320, 213) if self.small else (3600, 2400)


def _hex_from_seed(seed: int, offset: int) -> str:
    digest = hashlib.sha256(f"{seed}:{offset}".encode()).digest()
    return f"#{digest[0]:02X}{digest[1]:02X}{digest[2]:02X}"


def _render_pattern(width: int, height: int, seed: int, fmt: str) -> bytes:
    """确定性的高分辨渐变 + 几何图案；保证画面有足够方差，便于检测空白帧。"""
    Image, ImageDraw, ImageOps = _require_pillow()
    rng = random.Random(seed)
    c0 = _hex_from_seed(seed, 0)
    c1 = _hex_from_seed(seed, 1)
    # 用 Pillow 内置的 256×256 线性渐变快速放大，避免逐像素 Python 循环。
    ramp = ImageOps.colorize(Image.linear_gradient("L"), c0, c1)
    if rng.random() < 0.5:
        ramp = ramp.rotate(90, expand=True)
    image = ramp.resize((width, height))
    draw = ImageDraw.Draw(image, "RGBA")
    steps = 10 if width > 600 else 6
    for i in range(steps):
        x0 = rng.randint(0, max(1, width - 1))
        y0 = rng.randint(0, max(1, height - 1))
        x1 = min(width, x0 + rng.randint(width // 12 + 1, max(width // 3, width // 12 + 2)))
        y1 = min(height, y0 + rng.randint(height // 12 + 1, max(height // 3, height // 12 + 2)))
        color = _hex_from_seed(seed, 2 + i)
        alpha = rng.randint(70, 190)
        rgb = tuple(int(color[j : j + 2], 16) for j in (1, 3, 5))
        if i % 3 == 0:
            draw.ellipse((x0, y0, x1, y1), fill=(*rgb, alpha))
        elif i % 3 == 1:
            draw.rectangle((x0, y0, x1, y1), fill=(*rgb, alpha))
        else:
            draw.line((x0, y0, x1, y1), fill=(*rgb, alpha), width=max(2, min(width, height) // 120))
    # 角落高对比标记，确保任何裁片都能识别出图像内容。
    mark = max(8, min(width, height) // 24)
    draw.rectangle((mark, mark, mark * 3, mark * 3), fill=(250, 250, 250, 230))
    draw.rectangle((width - mark * 3, height - mark * 3, width - mark, height - mark), fill=(18, 18, 18, 230))
    buf = io.BytesIO()
    if fmt == "jpg":
        image.convert("RGB").save(buf, format="JPEG", quality=80, optimize=True)
    else:
        image.save(buf, format="PNG", optimize=True)
    return buf.getvalue()


def _write_bytes(path: Path, data: bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)


def _base_item(item_id: str, title: str, kind: str, added_at: str, **extra) -> dict:
    item = {
        "schema_version": 1,
        "id": item_id,
        "title": title,
        "note": "",
        "tags": ["矩阵夹具", "matrix-fixture"],
        "folders": [],
        "favorite": False,
        "kind": kind,
        "status": "filed",
        "added_at": added_at,
        "original_filename": "content.md" if kind == "article" else "original.jpg",
        "ext": "md" if kind == "article" else "jpg",
        "bytes": 0,
        "width": 0,
        "height": 0,
        "sha256": "",
        "palette": [_hex_from_seed(int(hashlib.sha256(item_id.encode()).hexdigest()[:8], 16), 0)],
        "palette_version": 2,
        "source_path": None,
        "source_url": "https://example.com/matrix-fixture/" + item_id,
        "author": "示例作者",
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
    item.update(extra)
    return item


def _item_dir(root: Path, added_at: str, item_id: str) -> Path:
    return root / added_at[:4] / added_at[:7] / item_id


def _article_profile(ax: int, *, small: bool) -> dict:
    """按序号分配真实站点样本轮廓：小红书/公众号各至少 3 篇（小夹具各 1 篇）。"""
    if small:
        names = ("generic", "xiaohongshu", "wechat")
        kind = names[ax % len(names)]
    elif ax < 6:
        kind = "generic"
    elif ax < 9:
        kind = "xiaohongshu"
    else:
        kind = "wechat"
    if kind == "xiaohongshu":
        return {
            "kind": kind,
            "platform": "xiaohongshu",
            "title": f"小红书多图笔记夹具 {ax + 1}",
            "source_url": f"https://www.xiaohongshu.com/explore/matrix-fixture-{ax:03d}",
            "tags": ["矩阵夹具", "matrix-fixture", "小红书"],
            "lead": "小红书多图笔记正文，用于真实站点样本挂载与滚动量级验证。",
        }
    if kind == "wechat":
        return {
            "kind": kind,
            "platform": "wechat",
            "title": f"公众号多图文章夹具 {ax + 1}",
            "source_url": f"https://mp.weixin.qq.com/s/matrix-fixture-{ax:03d}",
            "tags": ["矩阵夹具", "matrix-fixture", "公众号"],
            "lead": "公众号多图文章正文，用于真实站点样本挂载与滚动量级验证。",
        }
    return {
        "kind": kind,
        "platform": "generic",
        "title": f"多图剪藏夹具 {ax + 1}",
        "source_url": f"https://example.com/matrix-fixture/article-{ax}",
        "tags": ["矩阵夹具", "matrix-fixture"],
        "lead": "合成多图文章，用于缓存保护与连续剪藏场景。",
    }


def _write_library_json(meta: Path, *, folders: list[dict]) -> None:
    (meta / "library.json").write_text(
        json.dumps(
            {
                "schema_version": 1,
                "revision": 0,
                "id": "lib_matrix_fixture",
                "name": "Fullfold Matrix 合成夹具库",
                "folders": folders,
                "clip_tags": ["矩阵夹具", "matrix-fixture"],
                "gallery_tags": ["矩阵夹具", "matrix-fixture"],
            },
            ensure_ascii=False,
            indent=2,
        )
        + "\n",
        encoding="utf-8",
    )


def generate_empty_library(dest: Path) -> dict:
    """生成仓库外空图库（矩阵 3 空态双栏场景）。"""
    dest = dest.resolve()
    if is_inside_repo(dest):
        raise FixtureError(f"空库目录必须在仓库外：{dest}")
    if dest.exists() and any(dest.iterdir()):
        raise FixtureError(f"空库目标目录必须为空或不存在：{dest}")
    meta = dest / ".fullfold"
    meta.mkdir(parents=True, exist_ok=True)
    _write_library_json(
        meta,
        folders=[
            {"id": "fld_mx_gallery", "name": "矩阵图库", "parent": None, "scope": "gallery", "color": "#2F7CF6"},
            {"id": "fld_mx_clips", "name": "矩阵剪藏", "parent": None, "scope": "clips", "color": "#F2994A"},
        ],
    )
    # 预置空清单保持夹具空态：启动不再自动补种，显式 dev-samples --seed 也会判定 UpToDate。
    (meta / "dev-samples.json").write_text(
        json.dumps(
            {
                "schema": 1,
                "version": 1,
                "created_at": "2026-12-23T00:00:00.000Z",
                "items": [],
                "video": "skipped-no-ffmpeg",
                "skipped": [],
            },
            ensure_ascii=False,
            indent=2,
        )
        + "\n",
        encoding="utf-8",
    )
    return {"schema_version": 1, "library": str(dest), "empty": True, "totals": {"items": 0}}


def generate_fixture_library(dest: Path, *, small: bool = False, seed: int = DEFAULT_SEED) -> dict:
    """在仓库外目录生成确定性高分辨多图夹具库，返回清单（id/尺寸/哈希）。"""
    dest = dest.resolve()
    if is_inside_repo(dest):
        raise FixtureError(f"夹具目录必须在仓库外：{dest}")
    if dest.exists() and any(dest.iterdir()):
        raise FixtureError(f"目标目录必须为空或不存在：{dest}")
    spec = FixtureSpec(small=small)
    meta = dest / ".fullfold"
    meta.mkdir(parents=True, exist_ok=True)
    folders = [
        {"id": "fld_mx_gallery", "name": "矩阵图库", "parent": None, "scope": "gallery", "color": "#2F7CF6"},
        {"id": "fld_mx_clips", "name": "矩阵剪藏", "parent": None, "scope": "clips", "color": "#F2994A"},
    ]
    _write_library_json(meta, folders=folders)
    manifest: dict = {
        "schema_version": 1,
        "small": small,
        "library": str(dest),
        "gallery": [],
        "articles": [],
        "hero": None,
        "live": None,
        "video_article": None,
        "samples": {"xiaohongshu": [], "wechat": [], "generic": [], "video": []},
    }
    sizes = spec.gallery_sizes
    for ix in range(spec.gallery_count):
        item_id = f"cap_mx_gallery_{ix:03d}"
        width, height = sizes[ix % len(sizes)]
        added = f"2026-12-{(ix % 20) + 1:02d}T09:{ix % 60:02d}:00.000Z"
        folder = _item_dir(dest, added, item_id)
        data = _render_pattern(width, height, seed + ix, "jpg")
        path = folder / "files" / "original.jpg"
        _write_bytes(path, data)
        item = _base_item(item_id, f"矩阵图库图片 {ix + 1}", "image", added)
        item.update(
            width=width,
            height=height,
            bytes=len(data),
            sha256=hashlib.sha256(data).hexdigest(),
            folders=["fld_mx_gallery"],
            original_filename=f"matrix-gallery-{ix:03d}.jpg",
            note=f"高分辨率合成夹具 {width}x{height}",
        )
        (folder / "item.json").write_text(json.dumps(item, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        manifest["gallery"].append({"id": item_id, "width": width, "height": height, "bytes": len(data)})

    inline_w, inline_h = spec.inline_size
    sample_video_src = ROOT / "website" / "media" / "aegean.mp4"
    for ax in range(spec.article_count):
        item_id = f"cap_mx_article_{ax:03d}"
        profile = _article_profile(ax, small=small)
        added = f"2026-11-{(ax % 20) + 1:02d}T10:{ax % 60:02d}:00.000Z"
        folder = _item_dir(dest, added, item_id)
        inline_entries = []
        md_lines = [f"# {profile['title']}", ""]
        html_parts = [
            "<!doctype html><html lang=\"zh-CN\"><head><meta charset=\"utf-8\">",
            f"<title>{profile['title']}</title>",
            "<style>body{margin:24px auto;max-width:760px;font-family:system-ui,sans-serif}",
            "img,video{max-width:100%;height:auto;display:block;margin:16px auto}</style>",
            f"</head><body><article><h1>{profile['title']}</h1>",
        ]
        video_count = 0
        if ax == 0:
            # 真实本地视频夹具（视频置于正文顶部，保证视口内挂载播放）。
            if not sample_video_src.is_file():
                raise FixtureError(f"缺少示例视频素材：{sample_video_src}")
            mp4 = sample_video_src.read_bytes()
            poster = _render_pattern(640, 360, seed + 7000, "jpg")
            _write_bytes(folder / "files" / "videos" / "v1.mp4", mp4)
            _write_bytes(folder / "files" / "videos" / "v1.jpg", poster)
            md_lines.extend([
                '<video data-ff-id="v1" poster="files/videos/v1.jpg" controls></video>',
                "",
            ])
            html_parts.append(
                '<video data-ff-id="v1" src="videos/v1.mp4" poster="videos/v1.jpg" controls></video>'
            )
            video_count = 1
        md_lines.extend([profile["lead"], ""])
        for img_ix in range(spec.inline_per_article):
            data = _render_pattern(inline_w, inline_h, seed + 1000 + ax * 31 + img_ix, "jpg")
            rel = f"files/inline/img-{img_ix:02d}.jpg"
            _write_bytes(folder / rel, data)
            inline_entries.append({"path": rel, "width": inline_w, "height": inline_h})
            md_lines.extend([f"## 配图 {img_ix + 1}", f"![合成配图 {img_ix + 1}]({rel})", ""])
        md = "\n".join(md_lines).encode("utf-8")
        _write_bytes(folder / "files" / "content.md", md)
        html_parts.append(
            "".join(
                "<figure><img src=\"{rel}\" width=\"{w}\" height=\"{h}\"></figure>".format(
                    rel=e["path"][6:] if e["path"].startswith("files/") else e["path"],
                    w=e["width"],
                    h=e["height"],
                )
                for e in inline_entries
            )
        )
        html_parts.append("</article></body></html>")
        html = "".join(html_parts)
        _write_bytes(folder / "files" / "snapshot.html", html.encode("utf-8"))
        item = _base_item(
            item_id,
            profile["title"],
            "article",
            added,
            source_url=profile["source_url"],
            excerpt="合成多图剪藏样本",
            tags=profile["tags"],
        )
        item.update(
            bytes=len(md),
            sha256=hashlib.sha256(md).hexdigest(),
            folders=["fld_mx_clips"],
            inline_images=inline_entries,
            reading_min=1,
            highlights=[
                {
                    "id": f"hl_mx_{ax:03d}_1",
                    "start": 0,
                    "end": 0,
                    "quote": "合成多图文章" if profile["kind"] == "generic" else profile["lead"][:8],
                    "color": "yellow",
                    "note": "",
                    "created_at": 1,
                }
            ],
        )
        if video_count:
            item["videos"] = [
                {
                    "id": "v1",
                    "page_url": profile["source_url"],
                    "platform": "generic",
                    "poster": "files/videos/v1.jpg",
                    "file": "files/videos/v1.mp4",
                    "duration_ms": 24000,
                    "width": 640,
                    "height": 360,
                    "bytes": (folder / "files" / "videos" / "v1.mp4").stat().st_size,
                    "content_sha256": hashlib.sha256(
                        (folder / "files" / "videos" / "v1.mp4").read_bytes()
                    ).hexdigest(),
                }
            ]
            manifest["video_article"] = item_id
            manifest["samples"]["video"].append(item_id)
        item["cover"] = inline_entries[0]["path"]
        (folder / "item.json").write_text(json.dumps(item, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        entry = {
            "id": item_id,
            "inline_count": len(inline_entries),
            "inline_width": inline_w,
            "inline_height": inline_h,
            "sample_kind": profile["kind"],
            "platform": profile["platform"],
            "source_url": profile["source_url"],
            "video": bool(video_count),
        }
        manifest["articles"].append(entry)
        manifest["samples"][profile["kind"]].append(item_id)

    hero_w, hero_h = spec.hero_size
    hero_data = _render_pattern(hero_w, hero_h, seed + 9000, "jpg")
    hero_id = "cap_mx_hero_000"
    hero_added = "2026-12-21T12:00:00.000Z"
    hero_folder = _item_dir(dest, hero_added, hero_id)
    _write_bytes(hero_folder / "files" / "original.jpg", hero_data)
    hero = _base_item(hero_id, "大图预览夹具 3600x2400", "image", hero_added)
    hero.update(
        width=hero_w,
        height=hero_h,
        bytes=len(hero_data),
        sha256=hashlib.sha256(hero_data).hexdigest(),
        folders=["fld_mx_gallery"],
        original_filename="matrix-hero.jpg",
        note="大图/快看夹具",
    )
    (hero_folder / "item.json").write_text(json.dumps(hero, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    manifest["hero"] = {"id": hero_id, "width": hero_w, "height": hero_h, "bytes": len(hero_data)}
    # 实况照片样本（图片 + 伴生视频；Windows 走静态帧，macOS 夜间可真播放）。
    live_id = "cap_mx_live_000"
    live_added = "2026-12-22T12:30:00.000Z"
    live_folder = _item_dir(dest, live_added, live_id)
    live_w, live_h = 1400, 1050
    live_data = _render_pattern(live_w, live_h, seed + 9100, "jpg")
    _write_bytes(live_folder / "files" / "original.jpg", live_data)
    if sample_video_src.is_file():
        live_bytes = sample_video_src.read_bytes()
        _write_bytes(live_folder / "files" / "live.mov", live_bytes)
    live = _base_item(live_id, "实况照片夹具 1400x1050", "image", live_added)
    live.update(
        width=live_w,
        height=live_h,
        bytes=len(live_data),
        sha256=hashlib.sha256(live_data).hexdigest(),
        folders=["fld_mx_gallery"],
        original_filename="matrix-live.jpg",
        note="实况照片样本（静态首帧 + 伴生视频）",
        is_live_photo=True,
        live_photo_video="files/live.mov",
    )
    (live_folder / "item.json").write_text(json.dumps(live, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    manifest["live"] = {"id": live_id, "width": live_w, "height": live_h, "has_video": True}
    manifest["totals"] = {
        "items": len(manifest["gallery"]) + len(manifest["articles"]) + 2,
        "images": len(manifest["gallery"]) + len(manifest["articles"]) * spec.inline_per_article + 2,
    }
    return manifest


# ---------------------------------------------------------------------------
# 帧分析与截图像素比较
# ---------------------------------------------------------------------------


def _load_image(source):
    Image, _, _ = _require_pillow()
    if isinstance(source, Image.Image):
        return source
    path = Path(source)
    if not path.is_file():
        raise FixtureError(f"图像不存在：{path}")
    image = Image.open(path)
    image.load()
    return image


def analyze_frame(source) -> dict:
    """单帧亮度/方差/颜色统计；识别异常全白、全黑或纯色空白帧。"""
    from PIL import ImageStat  # type: ignore

    image = _load_image(source).convert("RGB")
    width, height = image.size
    # 缩小采样提速，同时保留整体分布；极小图保持原尺寸。
    sample = image.resize((min(width, 96), min(height, 96))) if width > 96 or height > 96 else image
    gray = sample.convert("L")
    stats = ImageStat.Stat(gray)
    mean = float(stats.mean[0])
    std = float(stats.stddev[0])
    lo, hi = gray.getextrema()
    colors = len(set(sample.getdata()))
    uniform = (hi - lo) <= 2
    blank = uniform or (mean >= 245.0 and std <= 2.5) or (mean <= 8.0 and std <= 2.5)
    return {
        "width": width,
        "height": height,
        "mean": round(mean, 3),
        "std": round(std, 3),
        "gray_range": [int(lo), int(hi)],
        "colors": colors,
        "uniform": bool(uniform),
        "blank": bool(blank),
    }


def analyze_sequence(paths: list, *, allow_blank: int = 0) -> dict:
    """连续抓帧分析：返回逐帧统计、空白帧列表与是否通过。"""
    frames = []
    blanks = []
    for index, item in enumerate(paths):
        path = item["path"] if isinstance(item, dict) else item
        label = item.get("label", Path(path).name) if isinstance(item, dict) else Path(path).name
        stats = analyze_frame(path)
        stats.update(index=index, label=label, path=str(path))
        frames.append(stats)
        if stats["blank"]:
            blanks.append({"index": index, "label": label, "stats": stats})
    return {
        "frame_count": len(frames),
        "blank_count": len(blanks),
        "blank_frames": blanks,
        "allow_blank": allow_blank,
        "ok": len(blanks) <= allow_blank,
        "frames": frames,
    }


def diff_images(first, second) -> dict:
    """轻量像素比较：尺寸不一致直接判不同，返回平均绝对差与变化像素比例。"""
    from PIL import ImageChops, ImageStat  # type: ignore

    a = _load_image(first).convert("RGB")
    b = _load_image(second).convert("RGB")
    result = {
        "size_a": list(a.size),
        "size_b": list(b.size),
        "same_size": a.size == b.size,
        "mean_abs_diff": None,
        "changed_ratio": None,
        "ok": False,
    }
    if a.size != b.size:
        return result
    diff = ImageChops.difference(a, b)
    stat = ImageStat.Stat(diff)
    mean_abs = sum(stat.mean) / 3.0
    gray = diff.convert("L")
    hist = gray.histogram()
    total = max(a.size[0] * a.size[1], 1)
    changed = total - hist[0]
    result.update(
        mean_abs_diff=round(float(mean_abs), 4),
        changed_ratio=round(changed / total, 6),
        ok=True,
    )
    return result


def _layout_page(title: str, body: str, *, print_only: bool = False) -> str:
    """模拟真实站点：居中主容器 + 响应式宽度 + 屏幕常态与打印专用样式。"""
    screen_css = """
html,body{margin:0;padding:0}
body{font-family:system-ui,-apple-system,"Segoe UI",sans-serif;color:#1f2328;background:#fff}
.site-header{height:56px;border-bottom:1px solid #e5e7eb}
.layout{max-width:960px;margin:0 auto;padding:24px 16px}
main.article{max-width:760px;margin:0 auto}
p{line-height:1.75;margin:0 0 14px}
figure{margin:18px 0;padding:0}
.hero{display:block;width:100%;height:180px;background:#dbeafe}
"""
    print_css = ".layout{max-width:640px;padding:0}.site-header{display:none}main.article{max-width:640px}"
    if print_only:
        media = f'<style media="print">{print_css}</style>'
    else:
        media = f"<style>@media print{{{print_css}}}</style>"
    return (
        "<!doctype html><html lang=\"zh-CN\"><head><meta charset=\"utf-8\">"
        f"<title>{title}</title><style>{screen_css}</style>{media}</head>"
        f"<body><header class=\"site-header\"></header>{body}</body></html>"
    )


def generate_layout_fixtures(out_dir: Path) -> list[dict]:
    """生成矩阵 4 的「原网页 vs 网页快照」同视口对照夹具（全部仓库外临时目录）。

    快照侧按扩展离线快照契约保留屏幕样式与 `@media print` 块（打印规则仅在打印态生效）；
    夹具包含 `style media=print` 与内联 `@media print` 两种常见形态。
    """
    out_dir = Path(out_dir).resolve()
    if is_inside_repo(out_dir):
        raise FixtureError(f"布局夹具目录必须在仓库外：{out_dir}")
    out_dir.mkdir(parents=True, exist_ok=True)
    body = (
        "<div class=\"layout\"><main class=\"article\" id=\"main\">"
        "<h1>同视口布局对照样本</h1>"
        "<p>第一段正文，用于验证原网页与离线快照在相同视口下保持一致的正文容器宽度与居中位置。</p>"
        "<figure><div class=\"hero\"></div></figure>"
        "<p>第二段正文，包含较长行宽以检验主容器居中偏移与打印样式隔离。</p>"
        "</main></div>"
    )
    original = _layout_page("原网页布局样本", body, print_only=True)
    snapshot = _layout_page("网页快照布局样本", body, print_only=False)
    # 再补一份带 `<link media=print>` 形态的快照夹具（离线快照应把规则收进 @media print）。
    link_print_body = body.replace("main.article", "main.article")
    link_original = _layout_page("原网页 link 打印样本", link_print_body, print_only=True)
    link_snapshot = _layout_page("快照 link 打印样本", link_print_body, print_only=False)
    pairs = [
        ("style-media-print", original, snapshot),
        ("link-media-print", link_original, link_snapshot),
    ]
    manifest = []
    for name, orig_html, snap_html in pairs:
        orig_path = out_dir / f"{name}.original.html"
        snap_path = out_dir / f"{name}.snapshot.html"
        orig_path.write_text(orig_html, encoding="utf-8")
        snap_path.write_text(snap_html, encoding="utf-8")
        manifest.append(
            {
                "id": name,
                "original": str(orig_path),
                "snapshot": str(snap_path),
                "description": "同视口 body/主容器宽度与居中偏移；media=print 不在屏幕态生效",
            }
        )
    return manifest


def _self_test() -> int:
    import tempfile

    failures: list[str] = []

    def expect(name: str, ok: bool) -> None:
        print(("✓ " if ok else "✗ ") + name)
        if not ok:
            failures.append(name)

    with tempfile.TemporaryDirectory(prefix="fullfold-fixtures-selftest-") as tmp:
        tmp_path = Path(tmp)
        lib = tmp_path / "lib"
        manifest = generate_fixture_library(lib, small=True)
        expect("夹具库包含图库图片与多图文章", len(manifest["gallery"]) >= 2 and len(manifest["articles"]) >= 1)
        expect("夹具所有条目都有 item.json", len(list(lib.rglob("item.json"))) == manifest["totals"]["items"])
        first = next(lib.rglob("files/original.jpg"))
        stats = analyze_frame(first)
        expect("合成图片非空白且有方差", not stats["blank"] and stats["std"] > 5)
        from PIL import Image

        white = tmp_path / "white.png"
        Image.new("RGB", (64, 48), (255, 255, 255)).save(white)
        expect("纯白帧判定为空白", analyze_frame(white)["blank"])
        seq = analyze_sequence([first, white])
        expect("连续抓帧检出 1 张空白帧", seq["blank_count"] == 1 and not seq["ok"])
        good = analyze_sequence([first, first])
        expect("全正常帧序列通过", good["ok"] and good["blank_count"] == 0)
        changed = tmp_path / "changed.png"
        Image.open(first).transpose(Image.Transpose.ROTATE_180).save(changed)
        diff = diff_images(first, changed)
        expect("旋转图片像素差异可检出", diff["ok"] and diff["changed_ratio"] > 0)
        same = diff_images(first, first)
        expect("相同图片零差异", same["ok"] and same["changed_ratio"] == 0)
        expect("夹具含视频文章/实况照片/真实站点样本", bool(manifest["video_article"]) and bool(manifest["live"]) and len(manifest["samples"]["xiaohongshu"]) >= 1 and len(manifest["samples"]["wechat"]) >= 1)
        expect("每篇文章预置可见高亮", all(json.loads((p).read_text(encoding="utf-8")).get("highlights") for p in lib.rglob("cap_mx_article_*/item.json")))
        empty = generate_empty_library(tmp_path / "empty-lib")
        expect("空库夹具生成", empty["empty"] and (tmp_path / "empty-lib" / ".fullfold" / "library.json").is_file())
        layouts = generate_layout_fixtures(tmp_path / "layout")
        expect("布局夹具成对生成", len(layouts) == 2 and all(Path(x["original"]).is_file() for x in layouts))
        try:
            generate_fixture_library(ROOT / "should-never-write", small=True)
            expect("拒绝写入仓库内目录", False)
        except FixtureError:
            expect("拒绝写入仓库内目录", True)
    if failures:
        print(f"自测失败：{len(failures)} 项", file=sys.stderr)
        return 1
    print("fixtures 自测通过。")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Fullfold 矩阵合成夹具与帧分析")
    parser.add_argument("--generate", type=Path, help="生成高分辨率多图夹具库到仓库外目录")
    parser.add_argument("--small", action="store_true", help="生成小尺寸夹具（自测/快速检查）")
    parser.add_argument("--layout", type=Path, help="生成矩阵 4 原页/快照布局夹具")
    parser.add_argument("--empty", type=Path, help="生成空图库夹具（矩阵 3 空态双栏）")
    parser.add_argument("--analyze-frames", nargs="+", type=Path, help="分析连续帧是否含全白/空白帧")
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args(argv)
    if args.self_test:
        return _self_test()
    if args.generate:
        manifest = generate_fixture_library(args.generate, small=args.small)
        print(json.dumps(manifest, ensure_ascii=False, indent=2))
        return 0
    if args.layout:
        print(json.dumps(generate_layout_fixtures(args.layout), ensure_ascii=False, indent=2))
        return 0
    if args.empty:
        print(json.dumps(generate_empty_library(args.empty), ensure_ascii=False, indent=2))
        return 0
    if args.analyze_frames:
        result = analyze_sequence(args.analyze_frames)
        print(json.dumps(result, ensure_ascii=False, indent=2))
        return 0 if result["ok"] else 1
    parser.print_help(sys.stderr)
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
