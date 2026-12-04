#!/usr/bin/env python3
"""
Fullfold 一键宣发图生成脚本（macOS 原生真机液态玻璃截图）：

流程：
1. 调用 `cargo run -p fullfold-core --example gen_showcase_lib` 在 `target/showcase-lib`
   生成干净、可复现的预设演示库（完全不碰用户的真实图库与 settings.json）；
2. 构建最新 `fullfold-app` 二进制；
3. 启动轻量无边框原生 macOS 背景窗展示 `docs/images/showcase-wallpaper.png`（不改用户系统壁纸！）；
4. 依次以 `FULLFOLD_SHOWCASE_SCENE=clips|gallery|settings` 启动 Fullfold 浮在像素海滨背景窗之上，
   让 macOS 原生液态玻璃侧栏实时透出蓝天大海沙滩，截取 Retina 画面并导出为
   `docs/images/readme-clips.webp`、`docs/images/readme-gallery.webp`、`docs/images/readme-settings.webp`。

用法：
  python3 scripts/build_showcase.py [--theme light|dark] [--scenes clips,gallery,settings] [--skip-build]
"""

from __future__ import annotations

import argparse
import os
import signal
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from PIL import Image

REPO_ROOT = Path(__file__).resolve().parent.parent
WALLPAPER = REPO_ROOT / "docs" / "images" / "showcase-wallpaper.png"
DEMO_LIB = REPO_ROOT / "target" / "showcase-lib"
OUT_DIR = REPO_ROOT / "docs" / "images"

BACKDROP_SWIFT = r"""
import AppKit
import Foundation

let args = CommandLine.arguments
guard args.count >= 2 else {
    fputs("Usage: backdrop <image_path>\n", stderr)
    exit(2)
}
let imagePath = args[1]
guard let img = NSImage(contentsOfFile: imagePath) else {
    fputs("Failed to load wallpaper: \(imagePath)\n", stderr)
    exit(3)
}

let app = NSApplication.shared
app.setActivationPolicy(.accessory)

guard let screen = NSScreen.main ?? NSScreen.screens.first else {
    fputs("No screen available\n", stderr)
    exit(4)
}
let vf = screen.visibleFrame
let full = screen.frame

// 16:10 画布，居中于 visibleFrame（与 GPUI WindowBounds::centered 完全同心），
// 让 Fullfold 1220x762 窗口四周留出完全对称的像素海岸呼吸边
let desiredW: CGFloat = min(1440.0, vf.width - 24.0)
let desiredH: CGFloat = min(desiredW / 1.6, vf.height - 24.0)
let finalW: CGFloat = desiredH * 1.6
let finalH: CGFloat = desiredH

let originX = vf.origin.x + (vf.width - finalW) / 2.0
let originY = vf.origin.y + (vf.height - finalH) / 2.0
let rect = NSRect(x: originX, y: originY, width: finalW, height: finalH)

let win = NSWindow(
    contentRect: rect,
    styleMask: [.borderless],
    backing: .buffered,
    defer: false
)
win.isOpaque = true
win.hasShadow = false
win.backgroundColor = .clear
win.level = .normal
win.collectionBehavior = [.canJoinAllSpaces, .stationary]

let iv = NSImageView(frame: NSRect(x: 0, y: 0, width: finalW, height: finalH))
iv.image = img
iv.imageScaling = .scaleAxesIndependently
iv.wantsLayer = true
iv.layer?.contentsGravity = .resizeAspectFill
iv.layer?.contents = img.cgImage(forProposedRect: nil, context: nil, hints: nil)
win.contentView = iv
win.orderFrontRegardless()

// screencapture -R 使用左上角为原点的屏幕坐标
let topY = full.height - (originY + finalH)
print("BACKDROP_RECT \(Int(round(originX))) \(Int(round(topY))) \(Int(round(finalW))) \(Int(round(finalH)))")
fflush(stdout)

app.run()
"""

WIN_INFO_SWIFT = r"""
import CoreGraphics
import Foundation

guard CommandLine.arguments.count >= 2, let targetPid = Int32(CommandLine.arguments[1]) else {
    exit(2)
}
if let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] {
    for info in list {
        guard let pid = info[kCGWindowOwnerPID as String] as? Int32, pid == targetPid else { continue }
        guard let bounds = info[kCGWindowBounds as String] as? [String: Any] else { continue }
        let w = (bounds["Width"] as? Double) ?? 0
        let h = (bounds["Height"] as? Double) ?? 0
        if w < 400 || h < 300 { continue }
        let x = (bounds["X"] as? Double) ?? 0
        let y = (bounds["Y"] as? Double) ?? 0
        let wid = (info[kCGWindowNumber as String] as? Int) ?? 0
        print("\(wid) \(Int(round(x))) \(Int(round(y))) \(Int(round(w))) \(Int(round(h)))")
        exit(0)
    }
}
exit(1)
"""


def run_checked(cmd: list[str], cwd: Path = REPO_ROOT) -> None:
    print(f"→ {' '.join(cmd)}")
    subprocess.run(cmd, cwd=cwd, check=True)


def wait_for_line(proc: subprocess.Popen[str], prefix: str, timeout: float = 25.0) -> str:
    deadline = time.time() + timeout
    assert proc.stdout is not None
    while time.time() < deadline:
        line = proc.stdout.readline()
        if not line:
            if proc.poll() is not None:
                raise RuntimeError(f"进程提前退出（code={proc.returncode}），未等到 {prefix}")
            time.sleep(0.05)
            continue
        text = line.strip()
        if text:
            print(f"  [{prefix}] {text}")
        if text.startswith(prefix):
            return text
    raise TimeoutError(f"等待 {prefix} 超时（{timeout}s）")


def compile_swift_helper(source: str, out_bin: Path) -> Path:
    src_file = out_bin.with_suffix(".swift")
    src_file.write_text(source, encoding="utf-8")
    subprocess.run(["swiftc", "-O", str(src_file), "-o", str(out_bin)], check=True)
    return out_bin


def find_app_window(win_info_bin: Path, pid: int, timeout: float = 10.0) -> tuple[int, int, int, int, int]:
    deadline = time.time() + timeout
    while time.time() < deadline:
        res = subprocess.run([str(win_info_bin), str(pid)], capture_output=True, text=True)
        if res.returncode == 0 and res.stdout.strip():
            parts = [int(v) for v in res.stdout.strip().split()]
            return parts[0], parts[1], parts[2], parts[3], parts[4]
        time.sleep(0.15)
    raise TimeoutError(f"未能检测到 PID={pid} 的 Fullfold 窗口")


def activate_pid(pid: int) -> None:
    subprocess.run(
        [
            "osascript",
            "-e",
            f'tell application "System Events" to set frontmost of (first process whose unix id is {pid}) to true',
        ],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )


def save_webp(png_path: Path, webp_path: Path, target_w: int = 2400, target_h: int = 1500) -> None:
    im = Image.open(png_path).convert("RGB")
    if im.width > target_w or im.height > target_h:
        im = im.resize((target_w, target_h), Image.Resampling.LANCZOS)
    webp_path.parent.mkdir(parents=True, exist_ok=True)
    im.save(webp_path, format="WEBP", quality=91, method=6)
    print(f"✓ 已生成宣发图：{webp_path.relative_to(REPO_ROOT)} ({im.size[0]}x{im.size[1]}, {webp_path.stat().st_size // 1024} KB)")


def terminate_quietly(proc: subprocess.Popen[str] | None) -> None:
    if proc is None or proc.poll() is not None:
        return
    try:
        proc.send_signal(signal.SIGTERM)
        proc.wait(timeout=3)
    except Exception:
        try:
            proc.kill()
        except Exception:
            pass


def main() -> None:
    parser = argparse.ArgumentParser(description="一键生成 Fullfold 液态玻璃宣发图")
    parser.add_argument("--theme", choices=["light", "dark"], default="light")
    parser.add_argument("--scenes", default="clips,gallery,settings")
    parser.add_argument("--skip-build", action="store_true")
    parser.add_argument("--settle", type=float, default=1.6, help="窗口就绪后等待缩略图与毛玻璃稳定秒数")
    args = parser.parse_args()

    if not WALLPAPER.is_file():
        sys.exit(f"缺少壁纸文件：{WALLPAPER}")

    # 1. 生成全新预设演示库
    run_checked(
        [
            "cargo",
            "run",
            "-p",
            "fullfold-core",
            "--example",
            "gen_showcase_lib",
            "--",
            str(DEMO_LIB),
            str(REPO_ROOT / "assets" / "showcase"),
        ]
    )

    # 2. 编译 Fullfold 应用
    if not args.skip_build:
        run_checked(["cargo", "build", "-p", "fullfold-app"])
    app_bin = REPO_ROOT / "target" / "debug" / "fullfold"
    if not app_bin.is_file():
        sys.exit(f"未找到编译产物：{app_bin}")

    scenes = [s.strip() for s in args.scenes.split(",") if s.strip()]
    tmp_dir = Path(tempfile.mkdtemp(prefix="fullfold_showcase_"))
    backdrop_bin = compile_swift_helper(BACKDROP_SWIFT, tmp_dir / "backdrop")
    win_info_bin = compile_swift_helper(WIN_INFO_SWIFT, tmp_dir / "wininfo")

    backdrop_proc: subprocess.Popen[str] | None = None
    try:
        # 3. 启动无边框像素海滨背景窗（垫在 Fullfold 正后方，不改系统壁纸）
        backdrop_proc = subprocess.Popen(
            [str(backdrop_bin), str(WALLPAPER)],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        rect_line = wait_for_line(backdrop_proc, "BACKDROP_RECT", timeout=10.0)
        _, bx, by, bw, bh = rect_line.split()
        bx_i, by_i, bw_i, bh_i = int(bx), int(by), int(bw), int(bh)
        time.sleep(0.35)

        for scene in scenes:
            print(f"\n=== 正在生成场景：{scene} ({args.theme}) ===")
            env = os.environ.copy()
            env["FULLFOLD_DEMO_LIB"] = str(DEMO_LIB)
            env["FULLFOLD_SHOWCASE_SCENE"] = scene
            env["FULLFOLD_THEME"] = args.theme

            app_proc = subprocess.Popen(
                [str(app_bin)],
                cwd=REPO_ROOT,
                env=env,
                stdout=subprocess.PIPE,
                stderr=subprocess.STDOUT,
                text=True,
            )
            try:
                wait_for_line(app_proc, "READY", timeout=25.0)
                wid, wx, wy, ww, wh = find_app_window(win_info_bin, app_proc.pid)
                print(f"  窗口就绪 wid={wid} bounds=({wx},{wy},{ww}x{wh})")
                activate_pid(app_proc.pid)
                time.sleep(args.settle)

                raw_png = tmp_dir / f"{scene}.png"
                # 截取背景窗与 Fullfold 叠合区域（真实 macOS 原生液态玻璃 + 窗口阴影！）
                region = f"{bx_i},{by_i},{bw_i},{bh_i}"
                sc = subprocess.run(
                    ["screencapture", "-x", "-R", region, str(raw_png)],
                    capture_output=True,
                    text=True,
                )
                if sc.returncode != 0 or not raw_png.is_file():
                    raise RuntimeError(
                        "screencapture 失败（请在「系统设置 → 隐私与安全性 → 录屏与系统录音」允许当前终端/IDE 权限）："
                        + (sc.stderr.strip() or f"exit={sc.returncode}")
                    )

                out_webp = OUT_DIR / f"readme-{scene}.webp"
                save_webp(raw_png, out_webp)
            finally:
                terminate_quietly(app_proc)
                time.sleep(0.3)
    finally:
        terminate_quietly(backdrop_proc)
        try:
            for f in tmp_dir.iterdir():
                f.unlink(missing_ok=True)
            tmp_dir.rmdir()
        except Exception:
            pass

    print("\n全部宣发图已生成完毕！")


if __name__ == "__main__":
    main()
