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
  python3 scripts/build_showcase.py [--theme light|dark] [--scenes clips,gallery,settings,onboarding] [--skip-build]
  python3 scripts/build_showcase.py --png-dir <temp>/preview --scenes clips,gallery

Windows 11 22H2+ 会使用隔离配置默认开启真实 DWM Acrylic 毛玻璃；macOS 仍走原有原生液态玻璃路径。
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
WALLPAPER = REPO_ROOT / "docs" / "images" / "showcase-wallpaper.webp"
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



# ---------------------------------------------------------------------------
# Windows 11 22H2+：真实 DWM Acrylic 毛玻璃截图路径
# ---------------------------------------------------------------------------

WINDOWS_BACKDROP_SCRIPT = r"""
import ctypes
from ctypes import wintypes
import sys

from PIL import Image, ImageTk
import tkinter as tk

path = sys.argv[1]
user32 = ctypes.windll.user32
gdi32 = ctypes.windll.gdi32
user32.SetProcessDPIAware.argtypes = []
user32.SetProcessDPIAware.restype = wintypes.BOOL
user32.GetDC.argtypes = [wintypes.HWND]
user32.GetDC.restype = wintypes.HDC
gdi32.GetDeviceCaps.argtypes = [wintypes.HDC, ctypes.c_int]
gdi32.GetDeviceCaps.restype = ctypes.c_int
user32.ReleaseDC.argtypes = [wintypes.HWND, wintypes.HDC]
user32.ReleaseDC.restype = ctypes.c_int
user32.SetProcessDPIAware()
hdc = user32.GetDC(0)
w = gdi32.GetDeviceCaps(hdc, 8)   # HORZRES
h = gdi32.GetDeviceCaps(hdc, 10)  # VERTRES
user32.ReleaseDC(0, hdc)

root = tk.Tk()
root.overrideredirect(True)
root.geometry(f"{w}x{h}+0+0")
root.attributes("-topmost", True)
img = Image.open(path).convert("RGB")
scale = max(w / img.width, h / img.height)
img = img.resize((int(img.width * scale) + 1, int(img.height * scale) + 1), Image.Resampling.LANCZOS)
left = (img.width - w) // 2
top = (img.height - h) // 2
img = img.crop((left, top, left + w, top + h))
photo = ImageTk.PhotoImage(img)
tk.Label(root, image=photo, borderwidth=0, highlightthickness=0).pack()
root.update_idletasks()
print("BACKDROP_READY", flush=True)
root.mainloop()
"""

# 预览图固定命名（仅 Windows 实拍路径使用）。
WINDOWS_PREVIEW_NAMES = {
    ("clips", "light"): "01-clips-light-glass.png",
    ("gallery", "light"): "02-gallery-light-glass.png",
    ("settings", "light"): "03-settings-light-glass.png",
    ("clips", "dark"): "04-clips-dark-glass.png",
    ("onboarding", "light"): "05-onboarding-light.png",
}


def windows_ctypes():
    import ctypes
    from ctypes import wintypes

    user32 = ctypes.windll.user32
    user32.SetProcessDPIAware()

    user32.GetSystemMetrics.argtypes = [ctypes.c_int]
    user32.GetSystemMetrics.restype = ctypes.c_int
    user32.SystemParametersInfoW.argtypes = [
        wintypes.UINT,
        wintypes.UINT,
        ctypes.c_void_p,
        wintypes.UINT,
    ]
    user32.SystemParametersInfoW.restype = wintypes.BOOL
    user32.GetWindowRect.argtypes = [wintypes.HWND, ctypes.POINTER(wintypes.RECT)]
    user32.GetWindowRect.restype = wintypes.BOOL
    user32.SetWindowPos.argtypes = [
        wintypes.HWND,
        wintypes.HWND,
        ctypes.c_int,
        ctypes.c_int,
        ctypes.c_int,
        ctypes.c_int,
        wintypes.UINT,
    ]
    user32.SetWindowPos.restype = wintypes.BOOL
    user32.SetForegroundWindow.argtypes = [wintypes.HWND]
    user32.SetForegroundWindow.restype = wintypes.BOOL
    user32.IsWindowVisible.argtypes = [wintypes.HWND]
    user32.IsWindowVisible.restype = wintypes.BOOL
    user32.GetWindowTextLengthW.argtypes = [wintypes.HWND]
    user32.GetWindowTextLengthW.restype = ctypes.c_int
    user32.GetWindowTextW.argtypes = [wintypes.HWND, wintypes.LPWSTR, ctypes.c_int]
    user32.GetWindowTextW.restype = ctypes.c_int
    user32.GetWindowThreadProcessId.argtypes = [
        wintypes.HWND,
        ctypes.POINTER(wintypes.DWORD),
    ]
    user32.GetWindowThreadProcessId.restype = wintypes.DWORD
    return ctypes, wintypes, user32


def windows_work_area(user32, ctypes, wintypes) -> tuple[int, int, int, int]:
    """返回主屏工作区（已排除任务栏），物理像素。"""
    rect = wintypes.RECT()
    SPI_GETWORKAREA = 0x0030
    if user32.SystemParametersInfoW(SPI_GETWORKAREA, 0, ctypes.byref(rect), 0):
        return rect.left, rect.top, rect.right, rect.bottom
    return 0, 0, user32.GetSystemMetrics(0), user32.GetSystemMetrics(1)


def windows_find_window(pid: int, timeout: float = 12.0):
    ctypes, wintypes, user32 = windows_ctypes()
    found: list[int] = []

    @ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
    def cb(hwnd, _):
        owner = wintypes.DWORD()
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(owner))
        if owner.value == pid and user32.IsWindowVisible(hwnd):
            n = user32.GetWindowTextLengthW(hwnd)
            if n > 0:
                buf = ctypes.create_unicode_buffer(n + 1)
                user32.GetWindowTextW(hwnd, buf, n + 1)
                if buf.value.strip() == "Fullfold":
                    found.append(hwnd)
                    return False
        return True

    user32.EnumWindows.argtypes = [ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM), wintypes.LPARAM]
    user32.EnumWindows.restype = wintypes.BOOL

    deadline = time.time() + timeout
    while time.time() < deadline:
        user32.EnumWindows(cb, 0)
        if found:
            return found[0]
        time.sleep(0.15)
    raise TimeoutError(f"未能检测到 PID={pid} 的 Fullfold 窗口")


def windows_rect(user32, ctypes, wintypes, hwnd) -> tuple[int, int, int, int]:
    rect = wintypes.RECT()
    user32.GetWindowRect(hwnd, ctypes.byref(rect))
    return rect.left, rect.top, rect.right, rect.bottom


def windows_center_on_work_area(user32, ctypes, wintypes, hwnd, work) -> tuple[int, int, int, int]:
    wl, wt, wr, wb = work
    # 先置顶到壁纸窗之上，再按工作区中心定位（避免标题栏/任务栏干扰）。
    HWND_TOPMOST = wintypes.HWND(-1)
    SWP_NOSIZE = 0x0001
    SWP_SHOWWINDOW = 0x0040
    left, top, right, bottom = windows_rect(user32, ctypes, wintypes, hwnd)
    ww, wh = right - left, bottom - top
    x = (wl + wr - ww) // 2
    y = (wt + wb - wh) // 2
    user32.SetWindowPos(hwnd, HWND_TOPMOST, x, y, 0, 0, SWP_NOSIZE | SWP_SHOWWINDOW)
    user32.SetForegroundWindow(hwnd)
    time.sleep(0.4)
    return windows_rect(user32, ctypes, wintypes, hwnd)


def windows_capture_region(wx: int, wy: int, ww: int, wh: int, work) -> tuple[int, int, int, int]:
    """以窗口中心为圆心，取严格 16:10、约 8% 呼吸边距且不越工作区的截图区域。"""
    wl, wt, wr, wb = work
    work_w, work_h = wr - wl, wb - wt
    target_w = ww / (1.0 - 2.0 * 0.08)
    target_h = target_w / 1.6
    min_h = wh / (1.0 - 2.0 * 0.08)
    if target_h < min_h:
        target_h = min_h
        target_w = target_h * 1.6
    # 严格保持 16:10，并夹进工作区。
    target_w = min(target_w, float(work_w))
    target_h = min(target_h, float(work_h), target_w / 1.6)
    target_w = target_h * 1.6
    if target_w > work_w:
        target_w = float(work_w)
        target_h = target_w / 1.6
    cx, cy = wx + ww / 2.0, wy + wh / 2.0
    bx = int(round(cx - target_w / 2.0))
    by = int(round(cy - target_h / 2.0))
    bx = max(wl, min(bx, wr - int(round(target_w))))
    by = max(wt, min(by, wb - int(round(target_h))))
    return bx, by, int(round(target_w)), int(round(target_h))


def windows_save_preview(raw_png: Path, png_dir: Path, scene: str, theme: str) -> None:
    from PIL import Image

    png_dir.mkdir(parents=True, exist_ok=True)
    name = WINDOWS_PREVIEW_NAMES.get((scene, theme), f"{scene}-{theme}.png")
    im = Image.open(raw_png).convert("RGB").resize((1920, 1200), Image.Resampling.LANCZOS)
    out = png_dir / name
    im.save(out, format="PNG")
    print(f"✓ 已生成预览图：{out} ({im.size[0]}x{im.size[1]})")


def windows_stop(proc: subprocess.Popen | None, label: str) -> None:
    if proc is None or proc.poll() is not None:
        return
    try:
        subprocess.run(
            ["taskkill", "/F", "/T", "/PID", str(proc.pid)],
            capture_output=True,
            timeout=10,
        )
    except Exception:
        try:
            proc.kill()
        except Exception:
            pass
    try:
        proc.wait(timeout=5)
    except Exception:
        pass
    print(f"  已结束 {label}（pid={proc.pid}）")


def run_windows(args) -> None:
    from PIL import Image, ImageGrab

    ctypes, wintypes, user32 = windows_ctypes()
    scenes = [s.strip() for s in args.scenes.split(",") if s.strip()]
    if not scenes:
        sys.exit("--scenes 不能为空")

    needs_demo = any(s != "onboarding" for s in scenes)
    if needs_demo:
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

    release_bin = REPO_ROOT / "target" / "release" / "fullfold.exe"
    debug_bin = REPO_ROOT / "target" / "debug" / "fullfold.exe"
    if not args.skip_build:
        run_checked(["cargo", "build", "--release", "--locked", "-p", "fullfold-app"])
        app_bin = release_bin
    elif release_bin.is_file():
        app_bin = release_bin
    elif debug_bin.is_file():
        app_bin = debug_bin
    else:
        sys.exit("未找到 fullfold.exe：请先运行 cargo build --release -p fullfold-app")
    print(f"  Windows 截图二进制：{app_bin.relative_to(REPO_ROOT)}")

    tmp_dir = Path(tempfile.mkdtemp(prefix="fullfold_showcase_win_"))
    appdata = tmp_dir / "appdata"
    localappdata = tmp_dir / "localappdata"
    logdir = tmp_dir / "logs"
    localappdata.mkdir(parents=True, exist_ok=True)
    logdir.mkdir(parents=True, exist_ok=True)
    # 关键：只写隔离的临时 settings，显式开启真实毛玻璃；绝不读写用户真实配置。
    # 同时写入正式版与开发版目录：release 二进制读 `fullfold`，debug 二进制读 `fullfold-dev`。
    for app_dir in ("fullfold", "fullfold-dev"):
        (appdata / app_dir).mkdir(parents=True, exist_ok=True)
        (appdata / app_dir / "settings.json").write_text(
            '{"translucent_glass":true}', encoding="utf-8"
        )

    backdrop_proc: subprocess.Popen[str] | None = None
    try:
        backdrop_proc = subprocess.Popen(
            [sys.executable, "-c", WINDOWS_BACKDROP_SCRIPT, str(WALLPAPER)],
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            encoding="utf-8",
            errors="replace",
        )
        wait_for_line(backdrop_proc, "BACKDROP_READY", timeout=15.0)
        time.sleep(0.5)

        work = windows_work_area(user32, ctypes, wintypes)
        print(f"  工作区（避任务栏）：{work}")

        for scene in scenes:
            print(f"\n=== 正在生成场景：{scene} ({args.theme}) ===")
            env = os.environ.copy()
            for key in (
                "FULLFOLD_FAKE",
                "FULLFOLD_DEMO_LIB",
                "FULLFOLD_SHOWCASE_SCENE",
                "FULLFOLD_SETTINGS_TAB",
            ):
                env.pop(key, None)
            env["APPDATA"] = str(appdata)
            env["LOCALAPPDATA"] = str(localappdata)
            env["FULLFOLD_LOG_DIR"] = str(logdir)
            env["TEMP"] = str(tmp_dir)
            env["TMP"] = str(tmp_dir)
            env["FULLFOLD_THEME"] = args.theme
            env["FULLFOLD_SHOWCASE_SCENE"] = scene
            if scene != "onboarding":
                env["FULLFOLD_DEMO_LIB"] = str(DEMO_LIB)
            if scene == "settings":
                env["FULLFOLD_SETTINGS_TAB"] = "general"

            app_proc = subprocess.Popen(
                [str(app_bin)],
                cwd=REPO_ROOT,
                env=env,
                stdout=subprocess.PIPE,
                stderr=subprocess.STDOUT,
                text=True,
                encoding="utf-8",
                errors="replace",
            )
            try:
                if scene == "onboarding":
                    # 首次引导没有图库查询，不会打印 READY；直接等窗口出现。
                    hwnd = windows_find_window(app_proc.pid, timeout=20.0)
                else:
                    wait_for_line(app_proc, "READY", timeout=30.0)
                    hwnd = windows_find_window(app_proc.pid)
                wx, wy, wr, wb = windows_center_on_work_area(
                    user32, ctypes, wintypes, hwnd, work
                )
                ww, wh = wr - wx, wb - wy
                time.sleep(max(args.settle, 1.2))
                bx, by, bw, bh = windows_capture_region(wx, wy, ww, wh, work)
                print(
                    f"  窗口 ({wx},{wy},{ww}x{wh}) · 同心 16:10 截图 "
                    f"({bx},{by},{bw}x{bh})"
                )
                raw_png = tmp_dir / f"{scene}-{args.theme}.png"
                ImageGrab.grab(bbox=(bx, by, bx + bw, by + bh)).convert("RGB").save(raw_png)

                if not args.no_webp:
                    out_webp = OUT_DIR / f"readme-{scene}.webp"
                    save_webp(raw_png, out_webp)
                if args.png_dir:
                    windows_save_preview(raw_png, Path(args.png_dir), scene, args.theme)
            finally:
                windows_stop(app_proc, "Fullfold")
                time.sleep(0.3)
    finally:
        windows_stop(backdrop_proc, "底图窗")
        try:
            for f in tmp_dir.rglob("*"):
                if f.is_file():
                    f.unlink(missing_ok=True)
            for d in sorted(tmp_dir.rglob("*"), reverse=True):
                if d.is_dir():
                    d.rmdir()
            tmp_dir.rmdir()
        except Exception:
            pass

    print("\n全部 Windows 宣发图已生成完毕！")


def main() -> None:
    parser = argparse.ArgumentParser(description="一键生成 Fullfold 液态玻璃宣发图")
    parser.add_argument("--theme", choices=["light", "dark"], default="light")
    parser.add_argument("--scenes", default="clips,gallery")
    parser.add_argument("--skip-build", action="store_true")
    parser.add_argument("--png-dir", type=Path, default=None, help="额外输出 1920x1200 PNG 预览图目录")
    parser.add_argument("--no-webp", action="store_true", help="只出预览图，不覆盖 docs/images/readme-*.webp")
    parser.add_argument("--settle", type=float, default=1.6, help="窗口就绪后等待缩略图与毛玻璃稳定秒数")
    args = parser.parse_args()

    if not WALLPAPER.is_file():
        sys.exit(f"缺少壁纸文件：{WALLPAPER}")

    if sys.platform == "win32":
        run_windows(args)
        return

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
