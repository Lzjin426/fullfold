#!/usr/bin/env python3
"""一键拉出零污染的 Fullfold 演示 / 拍片现场。

把官方演示素材库（默认 `~/Desktop/fullfold-showcase-kit/library`，可用
`--source` 或 `FULLFOLD_SHOWCASE_KIT` 覆盖）复制到一个隔离目录（默认
`/tmp/fullfold-showcase-live`），并在同级生成一个极简的 Quiet 示例仓库：

  /tmp/fullfold-showcase-live/
    library/          标准 Fullfold 图库（item.json + files/，索引由打开时重建）
    quiet-sample/     2 篇清爽配图笔记（.md + .assets），可供 Quiet 图库演示
    .fullfold-showcase-env.json   本目录由脚本创建的标记与统计

安全边界：
  - 绝不读写用户真实图库与正式设置目录（脚本只碰 `--dest` 一个目录）；
  - 目标目录必须不存在、为空、或带本脚本的标记文件；否则拒绝覆盖；
  - 复制时剔除 `.fullfold/`（索引 / 缩略图缓存 / 回收站 / 暂存，全部可重建）；
  - Quiet 示例优先用本机 `quiet` CLI 写入（HOME 隔离到 dest 内），
    未安装 CLI 或 CLI 拒绝该目录时优雅跳过，并给出清晰提示。

用法：
  python3 scripts/reset_showcase_env.py
  python3 scripts/reset_showcase_env.py --dest /tmp/fullfold-showcase-live
  python3 scripts/reset_showcase_env.py --source ~/Desktop/fullfold-showcase-kit/library
  python3 scripts/reset_showcase_env.py --no-quiet-sample
  python3 scripts/reset_showcase_env.py --dry-run

退出码：0 成功（含优雅跳过 Quiet），1 参数 / 数据校验失败，2 环境缺失。
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MARKER_NAME = ".fullfold-showcase-env.json"
DEFAULT_DEST = Path(tempfile.gettempdir()) / "fullfold-showcase-live"
QUIET_SAMPLE_DIR = "quiet-sample"

# 可重建、且可能引用旧绝对路径的元数据目录：整体不入演示副本。
IGNORED_TOP_LEVEL = {".fullfold"}
IGNORED_NAMES = {".DS_Store", "Thumbs.db"}


def log(message: str) -> None:
    print(message, flush=True)


def source_candidates() -> list[Path]:
    """按「显式参数 > 环境变量 > 常见位置」列候选，全部基于 home 推导，不写死用户名。"""
    env = os.environ.get("FULLFOLD_SHOWCASE_KIT", "").strip()
    if env:
        # 环境变量优先且短路：不再探测桌面等可能触发 macOS TCC 的位置。
        p = Path(env).expanduser()
        return [p / "library" if (p / "library").is_dir() else p]
    out: list[Path] = []
    home = Path.home()
    out.append(home / "Desktop" / "fullfold-showcase-kit" / "library")
    out.append(home / "fullfold-showcase-kit" / "library")
    out.append(ROOT.parent / "fullfold-showcase-kit" / "library")
    # 常见布局：桌面下的项目目录里带一份素材库（不写死任何个人目录名）。
    # macOS 的桌面可能被 TCC 限制：遍历失败只跳过，不让整个脚本崩掉。
    try:
        desktop = home / "Desktop"
        if desktop.is_dir():
            for child in sorted(desktop.iterdir()):
                candidate = child / "fullfold-showcase-kit" / "library"
                try:
                    if candidate.is_dir():
                        out.append(candidate)
                except OSError:
                    continue
    except OSError:
        pass
    return out


def resolve_source(explicit: str | None) -> Path:
    if explicit:
        p = Path(explicit).expanduser().resolve()
        if p.is_dir():
            return p
        raise SystemExit(f"演示素材库不存在：{p}")
    for candidate in source_candidates():
        if candidate.is_dir():
            return candidate.resolve()
    raise SystemExit(
        "找不到 fullfold-showcase-kit/library。请用 --source 指定，或设置 "
        "FULLFOLD_SHOWCASE_KIT 指向素材库根。"
    )


def scan_library(root: Path) -> dict:
    """扫描 item.json：图片 / 剪藏（文章 + 视频）数量与视频文件可用性。"""
    images = clips = articles = videos = downloaded = 0
    for item in root.rglob("item.json"):
        try:
            data = json.loads(item.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError):
            continue
        kind = str(data.get("kind", ""))
        if kind == "image":
            images += 1
        elif kind == "article":
            clips += 1
            articles += 1
        elif kind == "video":
            clips += 1
            videos += 1
            rel = data.get("video_file")
            if rel and (item.parent / rel).is_file():
                downloaded += 1
    return {
        "images": images,
        "clips": clips,
        "articles": articles,
        "videos": videos,
        "videos_downloaded": downloaded,
        "total": images + clips,
    }


def is_within(child: Path, parent: Path) -> bool:
    try:
        child.relative_to(parent)
        return True
    except ValueError:
        return False


def special_dirs() -> list[Path]:
    home = Path.home()
    return [home, home / "Desktop", home / "Documents", home / "Downloads"]


def assert_dest_is_safe(dest: Path, source: Path, force: bool) -> None:
    """目标目录必须远离真实库 / 用户主目录；已有内容必须带本脚本标记。"""
    real_dest = dest.resolve()
    if real_dest == source or is_within(real_dest, source) or is_within(source, real_dest):
        raise SystemExit(f"目标目录与素材库重叠，拒绝执行：{real_dest}")
    temp_root = Path(tempfile.gettempdir()).resolve()
    if real_dest == temp_root or real_dest == real_dest.parent:
        raise SystemExit(f"目标目录不能是临时目录根或文件系统根：{real_dest}")
    for special in special_dirs():
        if real_dest == special.resolve():
            raise SystemExit(f"目标目录不能是 {special}：请放在独立子目录里")
    if not dest.exists():
        return
    if not dest.is_dir():
        raise SystemExit(f"目标已存在且不是目录：{dest}")
    marker = dest / MARKER_NAME
    if marker.is_file():
        return
    has_content = any(dest.iterdir())
    if not has_content:
        return
    if force and is_within(real_dest, temp_root):
        return
    raise SystemExit(
        f"目标目录已有内容且没有演示标记，拒绝覆盖：{dest}\n"
        "请换一个空目录，或确认这是临时演示目录后加 --force。"
    )


def copy_library(source: Path, dest_library: Path) -> None:
    dest_library.mkdir(parents=True, exist_ok=True)

    def ignore(dirpath: str, names: list[str]) -> set[str]:
        skipped = {name for name in names if name in IGNORED_NAMES}
        if Path(dirpath) == source:
            skipped |= {name for name in names if name in IGNORED_TOP_LEVEL}
        return skipped

    shutil.copytree(source, dest_library, dirs_exist_ok=True, ignore=ignore)


def pick_sample_images(library: Path, count: int = 2) -> list[Path]:
    picked: list[Path] = []
    for item in sorted(library.rglob("item.json")):
        try:
            data = json.loads(item.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError):
            continue
        if data.get("kind") != "image":
            continue
        files = item.parent / "files"
        for name in ("original.jpg", "original.jpeg", "original.png", "original.webp"):
            candidate = files / name
            if candidate.is_file():
                picked.append(candidate)
                break
        if len(picked) >= count:
            break
    return picked


QUIET_NOTES = (
    (
        "晨间笔记",
        "晨间笔记",
        "把一天里最重要的三件事写在纸上，再打开电脑。\n\n"
        "> 留白不是空，是把注意力还给你真正喜欢的那件东西。\n\n"
        "今天只想清楚一件事：先做最重要的那一步。",
    ),
    (
        "灵感摘录",
        "灵感摘录",
        "好的界面像呼吸：信息退后半步，内容自然浮出来。\n\n"
        "记录三个关键词：**克制**、**节奏**、**可读**。",
    ),
)


def write_quiet_sample_direct(sample_dir: Path, images: list[Path]) -> int:
    """无 CLI 时的最小 Quiet 兼容仓库：根级 .md + .assets 图片引用。"""
    assets = sample_dir / ".assets"
    assets.mkdir(parents=True, exist_ok=True)
    written = 0
    for index, (stem, title, body) in enumerate(QUIET_NOTES):
        markdown = f"# {title}\n\n{body}\n"
        if index < len(images):
            image = images[index]
            target = assets / f"{stem}{image.suffix.lower()}"
            shutil.copy2(image, target)
            markdown += f"\n![](.assets/{target.name})\n"
        (sample_dir / f"{stem}.md").write_text(markdown, encoding="utf-8")
        written += 1
    return written


def try_quiet_cli(sample_dir: Path, images: list[Path]) -> bool:
    """优先用 quiet CLI 写入 2 篇文档；任何失败返回 False，由调用方回退纯文件。"""
    quiet = shutil.which("quiet")
    if quiet is None:
        return False
    # CLI 会读写自己的配置目录：HOME 隔离到演示目录内，绝不碰真实配置。
    home = sample_dir.parent / ".quiet-cli-home"
    home.mkdir(parents=True, exist_ok=True)
    env = os.environ.copy()
    env["HOME"] = str(home)
    env["XDG_CONFIG_HOME"] = str(home / ".config")
    if os.name == "nt":
        # Windows 没有 HOME 语义：QUIET 与多数 CLI 认 USERPROFILE / APPDATA。
        appdata = home / "AppData" / "Roaming"
        localappdata = home / "AppData" / "Local"
        appdata.mkdir(parents=True, exist_ok=True)
        localappdata.mkdir(parents=True, exist_ok=True)
        env["USERPROFILE"] = str(home)
        env["APPDATA"] = str(appdata)
        env["LOCALAPPDATA"] = str(localappdata)
    env.pop("QUIET_LIBRARY", None)
    assets = sample_dir / ".assets"
    assets.mkdir(parents=True, exist_ok=True)
    for index, (_stem, title, body) in enumerate(QUIET_NOTES):
        markdown = f"# {title}\n\n{body}\n"
        if index < len(images):
            image = images[index]
            target = assets / f"{Path(_stem).name}{image.suffix.lower()}"
            shutil.copy2(image, target)
            markdown += f"\n![](.assets/{target.name})\n"
        result = subprocess.run(
            [
                quiet,
                "--library",
                str(sample_dir),
                "new",
                title,
                "--kind",
                "md",
                "--md",
                "-",
                "--json",
            ],
            input=markdown,
            capture_output=True,
            text=True,
            env=env,
            timeout=60,
        )
        if result.returncode != 0:
            return False
        combined = f"{result.stdout}\n{result.stderr}"
        if '"error"' in combined or "no_library" in combined:
            return False
    # CLI 成功时确认至少写出了 2 个 Markdown 文档。
    return len(list(sample_dir.rglob("*.md"))) >= 2


def reset_quiet_sample(dest_root: Path, library: Path, enabled: bool) -> dict:
    sample = dest_root / QUIET_SAMPLE_DIR
    if not enabled:
        return {"status": "disabled"}
    if sample.exists():
        shutil.rmtree(sample)
    sample.mkdir(parents=True, exist_ok=True)
    images = pick_sample_images(library)
    cli_ok = try_quiet_cli(sample, images)
    if cli_ok:
        return {"status": "quiet-cli", "notes": 2, "images": len(images)}
    # CLI 可能写到一半被拒（no_library 等）：清空后回退到纯文件，避免重复文档。
    shutil.rmtree(sample, ignore_errors=True)
    sample.mkdir(parents=True, exist_ok=True)
    notes = write_quiet_sample_direct(sample, images)
    quiet = shutil.which("quiet")
    reason = "quiet CLI 未安装" if quiet is None else "quiet CLI 未登记该目录，已写入兼容 Markdown"
    return {"status": "markdown-fallback", "notes": notes, "images": len(images), "reason": reason}


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="一键复位 Fullfold 隔离演示环境")
    parser.add_argument("--source", help="素材库路径（默认自动查找 fullfold-showcase-kit/library）")
    parser.add_argument("--dest", default=str(DEFAULT_DEST), help="隔离演示根目录")
    parser.add_argument("--no-quiet-sample", action="store_true", help="不生成 Quiet 示例仓库")
    parser.add_argument("--force", action="store_true", help="允许覆盖临时目录里无标记的旧内容")
    parser.add_argument("--dry-run", action="store_true", help="只检查来源与目标，不复制")
    args = parser.parse_args(argv)

    source = resolve_source(args.source)
    dest = Path(args.dest).expanduser().resolve()
    counts = scan_library(source)
    if counts["total"] == 0:
        raise SystemExit(f"来源里没有找到任何 item.json：{source}")
    assert_dest_is_safe(dest, source, args.force)

    log(f"来源：{source}")
    log(
        "盘点：{images} 张图片 + {clips} 条剪藏（文章 {articles} / 视频 {videos}，"
        "其中 {videos_downloaded} 条视频已下载）".format(**counts)
    )
    log(f"目标：{dest}")
    if args.dry_run:
        log("dry-run：不写入任何文件。")
        return 0

    dest.mkdir(parents=True, exist_ok=True)
    library = dest / "library"
    if library.exists():
        shutil.rmtree(library)
    log("复制图库（剔除 .fullfold/ 索引与缓存，打开时自动重建）…")
    copy_library(source, library)
    copied = scan_library(library)
    if copied["total"] != counts["total"]:
        raise SystemExit(
            f"复制后条目数不一致：源 {counts['total']} / 副本 {copied['total']}"
        )

    quiet = reset_quiet_sample(dest, library, not args.no_quiet_sample)
    marker = {
        "generated_by": "scripts/reset_showcase_env.py",
        "created_at": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
        "source": str(source),
        "counts": copied,
        "quiet_sample": quiet,
    }
    (dest / MARKER_NAME).write_text(
        json.dumps(marker, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )

    log(
        "完成：{total} 条（{images} 图 / {clips} 剪藏）→ {library}".format(
            library=library, **copied
        )
    )
    status = quiet.get("status")
    if status == "quiet-cli":
        log(f"Quiet 示例：已用 quiet CLI 写入 {quiet['notes']} 篇配图笔记 → {dest / QUIET_SAMPLE_DIR}")
    elif status == "markdown-fallback":
        log(
            f"Quiet 示例：{quiet.get('reason')}，已写入 {quiet['notes']} 篇图文笔记 → "
            f"{dest / QUIET_SAMPLE_DIR}"
        )
    else:
        log("Quiet 示例：已按参数跳过。")
    log("提示：演示前请用 Fullfold Dev 打开上面的 library；退出后本目录可随时整目录删除。")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
