#!/usr/bin/env python3
"""
Fullfold 一键宣发图生成脚本（macOS 多显示器安全 + 真机原生液态玻璃截图）：

流程：
1. 调用 `cargo run -p fullfold-core --example gen_showcase_lib` 在 `target/showcase-lib`
   生成干净、可复现的预设演示库（完全不碰用户的真实图库与 settings.json）；
2. 构建最新 `fullfold-app` 二进制；
3. 依次以 `FULLFOLD_SHOWCASE_SCENE=clips|gallery|settings` 启动 Fullfold，
   读取 Fullfold 实际所在显示器的精确窗口坐标 `(wx, wy, ww, wh)`，
   在 Fullfold 正后方同心放置 16:10 像素海滨无边框背景窗（绝不改用户系统壁纸，也绝不跨屏错位！），
   把背景窗提到其他窗口之上、再把 Fullfold 置顶到背景窗正上方，
   让 macOS 原生液态玻璃侧栏实时透出像素蓝天大海沙滩，截取 Retina 画面并导出为：
   - `docs/images/readme-clips.webp`
   - `docs/images/readme-gallery.webp`
   - `docs/images/readme-settings.webp`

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
guard args.count >= 6,
      let cgX = Double(args[2]),
      let cgY = Double(args[3]),
      let cgW = Double(args[4]),
      let cgH = Double(args[5]) else {
    fputs("Usage: backdrop <image_path> <cgX> <cgY> <cgW> <cgH>\n", stderr)
    exit(2)
}
let imagePath = args[1]
guard let img = NSImage(contentsOfFile: imagePath) else {
    fputs("Failed to load wallpaper: \(imagePath)\n", stderr)
    exit(3)
}

let app = NSApplication.shared
app.setActivationPolicy(.accessory)

guard let primary = NSScreen.screens.first else {
    fputs("No screen available\n", stderr)
    exit(4)
}
// macOS CGWindow / screencapture 坐标系以主屏左上角为原点；Cocoa 以主屏左下角为原点
let primaryH = primary.frame.height
let cocoaY = primaryH - (cgY + cgH)
let rect = NSRect(x: cgX, y: cocoaY, width: cgW, height: cgH)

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

let iv = NSImageView(frame: NSRect(x: 0, y: 0, width: cgW, height: cgH))
iv.image = img
iv.imageScaling = .scaleAxesIndependently
iv.wantsLayer = true
iv.layer?.contentsGravity = .resizeAspectFill
iv.layer?.contents = img.cgImage(forProposedRect: nil, context: nil, hints: nil)
win.contentView = iv
win.orderFrontRegardless()

print("BACKDROP_READY \(Int(round(cgX))) \(Int(round(cgY))) \(Int(round(cgW))) \(Int(round(cgH)))")
fflush(stdout)

app.run()
"""

WIN_INFO_SWIFT = r"""
import AppKit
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

        // 同时找出该窗口所在屏幕的可见区域（CG 左上角坐标系），避免遮挡菜单栏或溢出屏幕
        let primaryH = NSScreen.screens.first?.frame.height ?? 982.0
        let cx = x + w / 2.0
        let cy = y + h / 2.0
        var sx = 0.0, sy = 38.0, sw = 1512.0, sh = 900.0
        for scr in NSScreen.screens {
            let vf = scr.visibleFrame
            let vx = Double(vf.origin.x)
            let vy = Double(primaryH - (vf.origin.y + vf.height))
            let vw = Double(vf.width)
            let vh = Double(vf.height)
            if cx >= vx && cx <= vx + vw && cy >= vy && cy <= vy + vh {
                sx = vx; sy = vy; sw = vw; sh = vh
                break
            }
        }
        print("\(wid) \(Int(round(x))) \(Int(round(y))) \(Int(round(w))) \(Int(round(h))) \(Int(round(sx))) \(Int(round(sy))) \(Int(round(sw))) \(Int(round(sh)))")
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


def find_app_window(
    win_info_bin: Path, pid: int, timeout: float = 10.0
) -> tuple[int, int, int, int, int, int, int, int, int]:
    deadline = time.time() + timeout
    while time.time() < deadline:
        res = subprocess.run([str(win_info_bin), str(pid)], capture_output=True, text=True)
        if res.returncode == 0 and res.stdout.strip():
            parts = [int(v) for v in res.stdout.strip().split()]
            return (
                parts[0],
                parts[1],
                parts[2],
                parts[3],
                parts[4],
                parts[5],
                parts[6],
                parts[7],
                parts[8],
            )
        time.sleep(0.15)
    raise TimeoutError(f"未能检测到 PID={pid} 的 Fullfold 窗口")


def compute_concentric_backdrop(
    wx: int, wy: int, ww: int, wh: int, sx: int, sy: int, sw: int, sh: int
) -> tuple[int, int, int, int]:
    """围绕 Fullfold 窗口中心计算严格 16:10 且不超出该屏可见区的同心背景画布。"""
    cx = wx + ww / 2.0
    cy = wy + wh / 2.0
    # 左右和上下分别算出屏幕内最大对称余量
    max_half_w = min(cx - sx - 4, (sx + sw) - cx - 4)
    max_half_h = min(cy - sy - 4, (sy + sh) - cy - 4)
    # 期望在窗口外留 ~52pt 上下余量，同时保持 16:10 比例且不越界
    target_h = min(wh + 108.0, max_half_h * 2.0, (max_half_w * 2.0) / 1.6)
    target_h = max(target_h, float(wh + 24))
    target_w = target_h * 1.6
    bx = int(round(cx - target_w / 2.0))
    by = int(round(cy - target_h / 2.0))
    return bx, by, int(round(target_w)), int(round(target_h))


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
    print(
        f"✓ 已生成宣发图：{webp_path.relative_to(REPO_ROOT)} "
        f"({im.size[0]}x{im.size[1]}, {webp_path.stat().st_size // 1024} KB)"
    )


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

    try:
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
            backdrop_proc: subprocess.Popen[str] | None = None
            try:
                wait_for_line(app_proc, "READY", timeout=25.0)
                wid, wx, wy, ww, wh, sx, sy, sw, sh = find_app_window(win_info_bin, app_proc.pid)
                bx, by, bw, bh = compute_concentric_backdrop(wx, wy, ww, wh, sx, sy, sw, sh)
                print(
                    f"  窗口 wid={wid} bounds=({wx},{wy},{ww}x{wh}) · "
                    f"同心背景 ({bx},{by},{bw}x{bh})"
                )

                # 先在 Fullfold 同屏同心位置升起背景窗（盖住终端等杂窗），再立刻把 Fullfold 置顶
                backdrop_proc = subprocess.Popen(
                    [str(backdrop_bin), str(WALLPAPER), str(bx), str(by), str(bw), str(bh)],
                    stdout=subprocess.PIPE,
                    stderr=subprocess.PIPE,
                    text=True,
                )
                wait_for_line(backdrop_proc, "BACKDROP_READY", timeout=10.0)
                time.sleep(0.15)
                activate_pid(app_proc.pid)
                time.sleep(args.settle)

                raw_png = tmp_dir / f"{scene}.png"
                region = f"{bx},{by},{bw},{bh}"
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
                terminate_quietly(backdrop_proc)
                time.sleep(0.25)
    finally:
        try:
            for f in tmp_dir.iterdir():
                f.unlink(missing_ok=True)
            tmp_dir.rmdir()
        except Exception:
            pass

    print("\n全部宣发图已生成完毕！")


if __name__ == "__main__":
    main()
