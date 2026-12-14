#!/usr/bin/env python3
"""6 场景 × 明暗两套的自动视觉巡检联系表（发版前交给审图用）。

复用 `scripts/smoke_gui.py` 的真窗口 + devtools 遥控基础设施：在隔离演示库下
**一次启动**真窗口，用命令文件逐个切换场景，浅色 / 深色各采 6 张整窗截图，
最后拼成 `audit-light.png` / `audit-dark.png` 两张高清联系表。

场景（两张表顺序一致）：
  01 图库首页（瀑布流 + 侧栏底栏）
  02 12 色筛选（蓝色 + 中文「蓝色」芯片）
  03 空格毛玻璃快看
  04 文章纯净阅读（含图文 + 原位视频块）
  05 网页离线快照
  06 窄窗展开右侧信息栏（含页内查找条）

用法：
  python3 scripts/reset_showcase_env.py                 # 先拉出隔离演示库
  python3 scripts/visual_audit_sheet.py --dry-run       # 只校验计划，不弹窗
  python3 scripts/visual_audit_sheet.py                 # 真窗口采集（会置前窗口）
  python3 scripts/visual_audit_sheet.py --skip-build --themes light
  python3 scripts/visual_audit_sheet.py --library /tmp/fullfold-showcase-live/library

退出码：0 成功，1 采集 / 拼图失败，2 环境缺失（平台 / 演示库 / 二进制）。
"""

from __future__ import annotations

import argparse
import json
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))

import smoke_gui as gui  # noqa: E402  （复用真窗口 / devtools 基础设施）

DEFAULT_DEST = Path(tempfile.gettempdir()) / "fullfold-showcase-live" / "library"
DEFAULT_OUT = Path(tempfile.gettempdir()) / "fullfold-visual-audit"
BLUE_HEX = "#3B82F6"
NARROW_SIZE = (1080, 800)
WIDE_SIZE = (1360, 860)


def log(message: str) -> None:
    print(message, flush=True)


# ---------------------------------------------------------------------------
# 演示库勘察：按场景需要挑选条目
# ---------------------------------------------------------------------------


def scan_items(library: Path) -> list[dict]:
    items: list[dict] = []
    for path in sorted(library.rglob("item.json")):
        try:
            data = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError):
            continue
        data["_dir"] = path.parent
        items.append(data)
    return items


def choose_reader_item(items: list[dict]) -> tuple[dict, bool]:
    """阅读场景优先选「带视频的剪藏」（原位视频块），否则选配图最多的文章。"""
    videos = [
        item
        for item in items
        if item.get("kind") == "video"
        and (item.get("video_file") or item.get("videos"))
        and (item["_dir"] / str(item.get("video_file") or "files/original.mp4")).is_file()
    ]
    articles = [item for item in items if item.get("kind") == "article"]
    with_video = [a for a in articles if a.get("videos")]
    with_images = [a for a in articles if a.get("inline_images")]
    if with_video:
        return sorted(with_video, key=lambda a: -len(a.get("inline_images") or []))[0], True
    if videos:
        return videos[0], True
    if with_images:
        return sorted(with_images, key=lambda a: -len(a.get("inline_images") or []))[0], False
    if articles:
        return articles[0], False
    raise SystemExit("演示库里没有可阅读的文章 / 视频剪藏，无法生成阅读场景。")


def choose_snapshot_item(items: list[dict], fallback: dict) -> dict:
    for item in items:
        if item.get("kind") != "article":
            continue
        if (item["_dir"] / "files" / "snapshot.html").is_file():
            return item
    # 没有独立快照时仍用阅读条目（脚本会在 manifest 里标记 snapshot=false）。
    return fallback


def find_query(item: dict) -> str:
    """从标题里取一个两字词作为页内查找查询词（CJK 优先，退化为 ASCII 片段）。"""
    title = str(item.get("title") or "").strip()
    cjk = "".join(ch for ch in title if "一" <= ch <= "鿿")
    if len(cjk) >= 2:
        return cjk[:2]
    latin = "".join(ch for ch in title if ch.isalnum())
    return latin[:4] or "the"


# ---------------------------------------------------------------------------
# 场景定义
# ---------------------------------------------------------------------------


def build_scenes(items: list[dict]) -> list[dict]:
    reader, has_video = choose_reader_item(items)
    snapshot = choose_snapshot_item(items, reader)
    reader_id = str(reader.get("id"))
    snapshot_id = str(snapshot.get("id"))
    query = find_query(snapshot)

    def clips_loaded(st: dict) -> bool:
        # 剪藏空间查询完成：总数落在剪藏范围内（图库库通常远大于 30）。
        return st.get("space") == "clips" and int(
            (st.get("counts") or {}).get("all") or 0
        ) <= 40

    return [
        {
            "key": "01-gallery",
            "title": "图库首页（瀑布流 + 侧栏底栏）",
            "steps": [
                (f"window={WIDE_SIZE[0]}x{WIDE_SIZE[1]}", None, ""),
                ("inspector=close", None, ""),
                ("preview=close", None, ""),
                ("chip_clear=1", None, ""),
                ("space=gallery", lambda st: st.get("space") == "gallery", "图库空间"),
            ],
            "expect": "space=gallery / 条件清空 / 信息栏收起",
            "check": lambda st: (
                st.get("space") == "gallery"
                and ((st.get("conditions") or {}).get("count") == 0)
                and not st.get("inspector_open")
            ),
        },
        {
            "key": "02-color-blue",
            "title": "12 色筛选（蓝色 + 中文「蓝色」芯片）",
            "steps": [("space=gallery", None, ""), ("chip_color=" + BLUE_HEX, None, "")],
            "expect": "条件芯片含 #3B82F6（界面显示「蓝色」）",
            "check": lambda st: BLUE_HEX
            in ((st.get("conditions") or {}).get("colors") or []),
        },
        {
            "key": "03-quicklook",
            "title": "空格毛玻璃快看",
            "steps": [
                ("chip_clear=1", None, ""),
                ("space=gallery", None, ""),
                ("preview=quicklook", None, ""),
            ],
            "expect": "overlay=quicklook",
            "check": lambda st: st.get("overlay") == "quicklook",
        },
        {
            "key": "04-article-clean",
            "title": "文章纯净阅读（含图文 + 原位视频块）",
            "steps": [
                ("preview=close", None, ""),
                ("space=clips", clips_loaded, "剪藏列表加载"),
                (f"open={reader_id}", None, ""),
                ("view=clean", None, ""),
                ("inspector=close", None, ""),
            ],
            "expect": f"reader_item={reader_id} / reader_view=clean",
            "check": lambda st: (
                st.get("space") == "clips"
                and st.get("reader_item") == reader_id
                and st.get("reader_view") == "clean"
                and bool(st.get("reader_ready"))
            ),
            "meta": {"inline_video": has_video, "item": reader_id},
        },
        {
            "key": "05-snapshot",
            "title": "网页离线快照",
            "steps": [
                (f"open={snapshot_id}", None, ""),
                ("view=snapshot", None, ""),
                ("inspector=close", None, ""),
            ],
            "expect": f"reader_item={snapshot_id} / reader_view=snapshot",
            "check": lambda st: (
                st.get("reader_item") == snapshot_id
                and st.get("reader_view") == "snapshot"
                and bool(st.get("reader_has_snapshot"))
            ),
            "meta": {"item": snapshot_id},
        },
        {
            "key": "06-inspector-find-narrow",
            "title": "窄窗展开右侧信息栏（含页内查找条）",
            "steps": [
                ("view=clean", None, ""),
                (f"window={NARROW_SIZE[0]}x{NARROW_SIZE[1]}", None, ""),
                ("inspector=open", None, ""),
                (f"find={query}", None, ""),
            ],
            "expect": "窄窗 + 信息栏展开 + 查找条打开",
            "check": lambda st: (
                bool(st.get("inspector_open"))
                and bool((st.get("reader_find") or {}).get("open"))
                and float((st.get("viewport") or {}).get("w", 0)) <= NARROW_SIZE[0]
            ),
            "meta": {"query": query},
        },
    ]


# ---------------------------------------------------------------------------
# 真窗口采集
# ---------------------------------------------------------------------------


def write_command(cmd_path: Path, seq: int, body: str) -> None:
    gui.write_cmd(cmd_path, seq, body)


def wait_seq(state_path: Path, proc: subprocess.Popen, seq: int, timeout: float) -> dict:
    return gui.wait_state_where(
        state_path,
        proc,
        lambda st: int(st.get("dev_last_seq") or 0) >= seq,
        timeout,
        f"命令 seq={seq} 生效",
    )


def run_theme(
    theme: str,
    scenes: list[dict],
    bin_path: Path,
    library: Path,
    work: Path,
    out: Path,
    helper: Path | None,
    settle: float,
    timeout: float,
) -> list[dict]:
    state_path = work / "state" / f"{theme}.json"
    state_path.parent.mkdir(parents=True, exist_ok=True)
    state_path.unlink(missing_ok=True)
    cmd_path = work / "cmd" / f"{theme}.txt"
    cmd_path.parent.mkdir(parents=True, exist_ok=True)
    cmd_path.unlink(missing_ok=True)
    log_path = out / "logs" / f"{theme}.log"
    log_path.parent.mkdir(parents=True, exist_ok=True)

    spec = f"theme={theme};state_delay_ms=1500"
    env = gui.isolated_env(work, f"audit-{theme}", library, spec, state_path)
    env["FULLFOLD_DEVTOOLS_CMD"] = str(cmd_path)

    results: list[dict] = []
    log(f"\n▶ {theme} · 一次启动，顺序采集 {len(scenes)} 个场景")
    with log_path.open("w", encoding="utf-8", errors="replace") as log_file:
        proc = subprocess.Popen(
            [str(bin_path)],
            cwd=str(ROOT),
            env=env,
            stdout=log_file,
            stderr=subprocess.STDOUT,
            text=True,
            encoding="utf-8",
            errors="replace",
        )
        try:
            if gui.IS_MAC:
                if helper is None:
                    raise RuntimeError("缺少 macOS 窗口辅助工具")
                win = gui.mac_window(helper, proc.pid, timeout=20.0)
                if not win:
                    raise RuntimeError("未找到属于本进程的 Fullfold 窗口")
                if not gui.mac_focus(helper, proc.pid):
                    log("  ! 窗口置前失败（锁屏或缺少辅助功能权限）；仍按窗口截图继续")
            else:
                win = gui.windows_window(proc.pid, timeout=20.0)
                if not win:
                    raise RuntimeError("未找到属于本进程的 Fullfold 窗口")
                gui.windows_focus(win)

            gui.wait_settled(state_path, proc, timeout)
            seq = 0
            for scene in scenes:
                for body, gate, desc in scene["steps"]:
                    seq += 1
                    write_command(cmd_path, seq, body)
                    wait_seq(state_path, proc, seq, timeout)
                    if gate is not None:
                        gui.wait_state_where(state_path, proc, gate, timeout, desc)
                state = gui.wait_state_where(
                    state_path,
                    proc,
                    scene["check"],
                    timeout,
                    scene["expect"],
                )
                time.sleep(settle)
                if gui.IS_MAC:
                    assert helper is not None
                    win = gui.mac_window(helper, proc.pid, timeout=5.0) or win
                else:
                    win = gui.windows_window(proc.pid, timeout=5.0) or win
                png = out / f"{theme}-{scene['key']}.png"
                png.unlink(missing_ok=True)
                if gui.IS_MAC:
                    assert helper is not None
                    gui.mac_capture(helper, proc.pid, win, png)
                else:
                    gui.windows_capture(win, png)
                info = gui.check_png(png)
                results.append(
                    {
                        "theme": theme,
                        "key": scene["key"],
                        "title": scene["title"],
                        "png": str(png),
                        "width": info["width"],
                        "height": info["height"],
                        "bytes": info["bytes"],
                        "state": {
                            "space": state.get("space"),
                            "reader_item": state.get("reader_item"),
                            "reader_view": state.get("reader_view"),
                            "overlay": state.get("overlay"),
                            "inspector_open": state.get("inspector_open"),
                            "conditions": state.get("conditions"),
                        },
                        "meta": scene.get("meta", {}),
                    }
                )
                log(f"  ✓ {scene['key']} · {png.name} ({info['width']}×{info['height']})")
        finally:
            gui.terminate_process(proc)
    return results


# ---------------------------------------------------------------------------
# 联系表拼图
# ---------------------------------------------------------------------------


def compose_with_pillow(images: list[Path], out: Path, cols: int = 2) -> bool:
    try:
        from PIL import Image, ImageDraw
    except ImportError:
        return False
    tile_w, tile_h, pad, label_h = 960, 600, 12, 34
    rows = (len(images) + cols - 1) // cols
    sheet = Image.new(
        "RGB",
        (cols * tile_w + (cols + 1) * pad, rows * (tile_h + label_h) + (rows + 1) * pad),
        (20, 20, 22),
    )
    draw = ImageDraw.Draw(sheet)
    for index, path in enumerate(images):
        shot = Image.open(path).convert("RGB")
        shot.thumbnail((tile_w, tile_h), Image.Resampling.LANCZOS)
        x = pad + (index % cols) * (tile_w + pad)
        y = pad + (index // cols) * (tile_h + label_h + pad)
        sheet.paste(shot, (x + (tile_w - shot.width) // 2, y + label_h))
        draw.text((x + 6, y + 8), path.stem, fill=(235, 235, 240))
    sheet.save(out, optimize=True)
    return True


def compose_with_ffmpeg(images: list[Path], out: Path, cols: int = 2) -> bool:
    if shutil.which("ffmpeg") is None:
        return False
    if len(images) == 1:
        # xstack 至少需要两路输入：单场景直接复制原图，保持原始分辨率。
        shutil.copy2(images[0], out)
        return out.is_file()
    tile_w, tile_h, pad = 960, 600, 10
    rows = (len(images) + cols - 1) // cols
    inputs: list[str] = []
    for path in images:
        inputs.extend(["-i", str(path)])
    filters: list[str] = []
    for index in range(len(images)):
        filters.append(
            f"[{index}:v]scale={tile_w - pad * 2}:{tile_h - pad * 2}"
            ":force_original_aspect_ratio=decrease,"
            f"pad={tile_w}:{tile_h}:(ow-iw)/2:(oh-ih)/2:color=0x141416,setsar=1[v{index}]"
        )
    layout = "|".join(
        [
            f"{pad + (i % cols) * tile_w}_{pad + (i // cols) * tile_h}"
            for i in range(len(images))
        ]
    )
    stacks = "".join(f"[v{i}]" for i in range(len(images)))
    filters.append(
        f"{stacks}xstack=inputs={len(images)}:layout={layout}:fill=0x141416[out]"
    )
    width = cols * tile_w + pad
    height = rows * tile_h + pad
    cmd = [
        "ffmpeg",
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        *inputs,
        "-filter_complex",
        ";".join(filters),
        "-map",
        "[out]",
        "-frames:v",
        "1",
        "-s",
        f"{width}x{height}",
        str(out),
    ]
    result = subprocess.run(cmd, capture_output=True, text=True)
    if result.returncode != 0:
        log(f"  ! ffmpeg 拼图失败：{result.stderr.strip()[:300]}")
        return False
    return out.is_file()


def compose_sheet(images: list[Path], out: Path) -> str:
    out.parent.mkdir(parents=True, exist_ok=True)
    if compose_with_pillow(images, out):
        return "pillow"
    if compose_with_ffmpeg(images, out):
        return "ffmpeg"
    log(f"  ! 没有 Pillow / ffmpeg，联系表未生成；单张截图见 {out.parent}")
    return "none"


# ---------------------------------------------------------------------------
# main
# ---------------------------------------------------------------------------


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Fullfold 6 场景明暗视觉巡检联系表")
    parser.add_argument("--library", type=Path, default=DEFAULT_DEST, help="隔离演示库根")
    parser.add_argument("--app", type=Path, default=gui.BIN, help="已构建的 fullfold 二进制")
    parser.add_argument("--out-dir", type=Path, default=DEFAULT_OUT, help="截图与联系表目录")
    parser.add_argument("--skip-build", action="store_true", help="跳过 cargo build")
    parser.add_argument("--themes", default="light,dark", help="逗号分隔：light,dark")
    parser.add_argument("--scenes", default="", help="只跑指定场景 key（逗号分隔）")
    parser.add_argument("--settle", type=float, default=0.8, help="截图前额外等待秒数")
    parser.add_argument("--timeout", type=float, default=60.0, help="单场景状态等待上限")
    parser.add_argument("--keep-work", action="store_true", help="保留隔离工作目录")
    parser.add_argument("--dry-run", action="store_true", help="只校验计划，不启动窗口")
    args = parser.parse_args(argv)

    library = args.library.expanduser().resolve()
    if not library.is_dir():
        print(
            f"演示库不存在：{library}\n先运行：python3 scripts/reset_showcase_env.py",
            file=sys.stderr,
        )
        return 2
    items = scan_items(library)
    if not items:
        print(f"演示库里没有 item.json：{library}", file=sys.stderr)
        return 2

    scenes = build_scenes(items)
    selected = [s.strip() for s in args.scenes.split(",") if s.strip()]
    if selected:
        scenes = [s for s in scenes if s["key"] in selected]
        if not scenes:
            print(f"没有匹配的场景：{args.scenes}", file=sys.stderr)
            return 2
    themes = [t.strip() for t in args.themes.split(",") if t.strip()]
    invalid = [t for t in themes if t not in ("light", "dark")]
    if invalid:
        print(f"未知主题：{', '.join(invalid)}", file=sys.stderr)
        return 2

    log(f"演示库：{library}（{len(items)} 条）")
    for scene in scenes:
        log(f"  · {scene['key']} · {scene['title']}")
        log(f"    命令：{'; '.join(step[0] for step in scene['steps'])}")
        if scene.get("meta"):
            log(f"    参数：{scene['meta']}")

    if args.dry_run:
        log("dry-run：不启动窗口、不写截图。")
        return 0

    if not (gui.IS_MAC or gui.IS_WIN):
        print(f"暂不支持当前平台：{sys.platform}（真窗口截图仅实现 macOS / Windows）", file=sys.stderr)
        return 2

    out = args.out_dir.expanduser().resolve()
    out.mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix="fullfold-visual-audit-work-"))
    helper = None
    try:
        if not args.skip_build:
            gui.build_app(out / "build.log", False, args.app)
        if not args.app.is_file():
            print(f"找不到二进制：{args.app}（去掉 --skip-build 重新构建）", file=sys.stderr)
            return 2
        if gui.IS_MAC:
            helper = gui.compile_mac_helper(work)
            if gui.mac_screen_locked():
                print("屏幕已锁定：请解锁后再跑真窗口巡检。", file=sys.stderr)
                return 2

        all_results: list[dict] = []
        for theme in themes:
            all_results.extend(
                run_theme(
                    theme,
                    scenes,
                    args.app,
                    library,
                    work,
                    out,
                    helper,
                    args.settle,
                    args.timeout,
                )
            )

        sheets: dict[str, str] = {}
        for theme in themes:
            shots = [Path(r["png"]) for r in all_results if r["theme"] == theme]
            sheet = out / f"audit-{theme}.png"
            mode = compose_sheet(shots, sheet)
            if mode != "none":
                sheets[theme] = str(sheet)
                log(f"  ✓ {sheet.name}（{mode}）")

        manifest = {
            "library": str(library),
            "generated_at": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
            "themes": themes,
            "scenes": [
                {
                    "key": s["key"],
                    "title": s["title"],
                    "commands": [step[0] for step in s["steps"]],
                    "meta": s.get("meta", {}),
                }
                for s in scenes
            ],
            "shots": all_results,
            "sheets": sheets,
        }
        (out / "manifest.json").write_text(
            json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
        )
        log(f"\n完成：{len(all_results)} 张截图 + {len(sheets)} 张联系表 → {out}")
        return 0
    finally:
        if args.keep_work:
            log(f"隔离工作目录保留：{work}")
        else:
            shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
