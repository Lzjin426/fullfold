#!/usr/bin/env python3
"""Fullfold 真窗口 GUI 冒烟与关键截图（macOS / Windows）。

两种 profile：

1. `--profile showcase`（默认，向后兼容）：小型隔离演示库 + devtools 启动规格，
   逐场景截取真实窗口 PNG 并核验状态。
2. `--profile real`（Windows，真窗口非视频全链路 E2E）：
   - 用 `--library <path>` 或 `--use-real-library`（只读 `%APPDATA%\\fullfold\\settings.json`
     的 `last` 字段）定位真实库；
   - 把真实库复制到临时目录做隔离副本（严格排除配对 token `bridge.json` 与可重建的
     `index.db*` / `cache` / `staging` / `trash`），运行前后校验正式设置目录与正式库未被改动；
   - 校验交互桌面（`OpenInputDesktop` + 会话非纯色自检），锁屏时明确报错；
   - 用纯 `ctypes`（`SendInput` / `AttachThreadInput`）执行真实鼠标点击与真实键盘输入，
     配合 devtools 状态文件里的逻辑像素矩形探针，实跑 7 个核心用户场景：
       10 真实文章网页快照（reader_view=snapshot / snapshot_state=Ready）
       11 收件箱移入文件夹计数递减（counts.inbox N→N-1，目标文件夹 +1）
       15 信息面板并排分栏开关（真实点击开/关 + 阅读区零遮挡与开关避让硬断言）
       16 展开面板连续切换 3 篇（next ×3，条目逐个切换、无崩溃）
       17 切换图库 ASCII 整页（浅色 + 深色整窗截图，真实 Esc 关闭回主界面）
       18 真实图库网格 + 长库名防撞 + 真实空格快看 + 详情页与信息栏
       19 侧栏图片关键词搜索（真实 Ctrl+F 与键入，结果数变化并清空恢复）
   - 隔离副本的 `library.json` 名称固定为长名 `fullfold-e2e-long-library-name-check`，
     用于硬断言侧栏标题截断且不与「收起侧栏」按钮重叠
     （`sidebar_title.right <= sidebar_collapse_btn.left`）；
   - 产物（整窗 PNG、侧栏计数裁片、manifest.json、summary.md）全部写到仓库外目录。

证据默认写到系统临时目录 `fullfold-evidence/gui-smoke/`（real 建议显式 `--out-dir`），
演示库/真实库副本与隔离配置放在独立临时工作目录，跑完自动清理（`--keep-work` 可保留）。
脚本绝不读写用户真实图库与正式设置目录，截图与日志也不进 git。

真窗口冒烟技术注意点（DPI / 锁 / devtools / 端口）：
  - DPI：每台机器以 `state.scale_factor` 实测为准；DPI-aware 截图 PNG 为物理像素，
    点击坐标走逻辑原点且不做目测，操作前重取窗口几何并用像素/探针标定；捕获后自检尺寸。
  - 锁与前台：遵循单控制权（90s TTL / 30s 心跳续期），锁内 pid 以实活进程为准，
    收尾在 finally 仅释放自身实例；发现用户接管前台立即让位并停手。
  - devtools：本脚本与前后对比基线均依赖 `--features devtools` 输出状态与矩形探针；
    中文输入与标点快捷键（如 Windows `Ctrl+.`）优先经脚本/剪贴板或真键盘复核。
  - 端口与隔离：Fullfold Dev 桥固定使用 47810–47819 端口段与独立 `fullfold-dev` 目录，
    不与正式版（47800–47809）冲突；所有运行必须隔离 `APPDATA` / `LOCALAPPDATA` / `HOME`。

用法：
  python3 scripts/smoke_gui.py
  python3 scripts/smoke_gui.py --out-dir /tmp/fullfold-gui-smoke --skip-build
  python3 scripts/smoke_gui.py --scenes 01-gallery,05-quicklook
  python scripts/smoke_gui.py --profile real --use-real-library --out-dir "C:\\Temp\\e2e"

退出码：0 全部通过，1 有场景失败，2 环境缺失（平台 / 依赖 / 二进制 / 锁屏）。
"""

from __future__ import annotations

import argparse
import ctypes
import hashlib
import itertools
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

IS_WIN = sys.platform == "win32"
IS_MAC = sys.platform == "darwin"
ROOT = Path(__file__).resolve().parent.parent
DEFAULT_OUT = Path(
    os.environ.get("FULLFOLD_GUI_SMOKE_OUT")
    or (Path(tempfile.gettempdir()) / "fullfold-evidence" / "gui-smoke")
)
BIN = ROOT / "target" / "debug" / ("fullfold.exe" if IS_WIN else "fullfold")

# 每个场景只声明「要进入哪个界面」和「状态文件里必须成立的事实」。
SCENES = [
    {
        "name": "01-gallery",
        "title": "图库主界面（瀑布流 + 检查器）",
        "spec": "space=gallery;open=first",
        "delay_ms": 1800,
        "expect": {
            "space": "gallery",
            "theme": "light",
            "min_total": 5,
            "selection_min": 1,
            "inspector_open": True,
            "overlay": None,
            "context_menu": None,
            "popup": None,
        },
    },
    {
        "name": "02-gallery-filter",
        "title": "图库筛选弹窗",
        "spec": "space=gallery;popup=filter",
        "delay_ms": 2200,
        "expect": {
            "space": "gallery",
            "popup": "filter",
            "min_total": 5,
        },
    },
    {
        "name": "03-clip-reader",
        "title": "文章阅读区",
        "spec": "space=clips;open=first",
        "delay_ms": 2600,
        "expect": {
            "space": "clips",
            "reader_ready": True,
            "reader_article": True,
            "opened_nonempty": True,
            "min_total": 3,
        },
    },
    {
        "name": "04-reader-more",
        "title": "阅读区「更多」弹窗",
        "spec": "space=clips;open=first;popup=more",
        "delay_ms": 2600,
        "expect": {"space": "clips", "reader_article": True, "popup": "more"},
    },
    {
        "name": "05-quicklook",
        "title": "空格快看浮层",
        "spec": "space=gallery;overlay=quicklook",
        "delay_ms": 2000,
        "expect": {
            "space": "gallery",
            "overlay": "quicklook",
            "overlay_item_nonempty": True,
        },
    },
    {
        "name": "06-detail",
        "title": "图库内嵌详情",
        "spec": "space=gallery;overlay=detail",
        "delay_ms": 2000,
        "expect": {
            "space": "gallery",
            "overlay": "detail",
            "overlay_item_nonempty": True,
        },
    },
    {
        "name": "07-context-menu",
        "title": "素材右键菜单",
        "spec": "space=gallery;menu=item",
        "delay_ms": 1600,
        "expect": {"space": "gallery", "context_menu": "item"},
    },
    {
        "name": "08-inspector-closed",
        "title": "检查器收起",
        "spec": "space=gallery;open=first;inspector=closed",
        "delay_ms": 1600,
        "expect": {
            "space": "gallery",
            "selection_min": 1,
            "inspector_open": False,
        },
    },
    {
        "name": "09-dark-toggle",
        "title": "深浅色切换（浅色 → 深色）",
        "spec": "space=gallery;open=first;theme_toggle=1",
        "delay_ms": 1800,
        "expect": {"space": "gallery", "theme": "dark", "selection_min": 1},
    },
]


def log(msg: str) -> None:
    print(msg, flush=True)


def sha256_file(path: Path) -> str | None:
    if not path.is_file():
        return None
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def user_settings_snapshot() -> dict:
    """只读用户真实设置目录的文件元数据，用于证明本次运行没有改写它们。"""
    if IS_WIN:
        base = Path(os.environ.get("APPDATA", ""))
    else:
        base = Path.home() / "Library" / "Application Support"
    out: dict = {}
    for sub in ("fullfold", "fullfold-dev", "tuxia"):
        d = base / sub
        files = {}
        if d.is_dir():
            for p in sorted(d.rglob("*")):
                if p.is_file():
                    st = p.stat()
                    files[str(p.relative_to(base))] = {
                        "mtime_ns": st.st_mtime_ns,
                        "size": st.st_size,
                    }
        out[sub] = {"exists": d.is_dir(), "files": files}
    return out


def run_logged(cmd: list[str], log_path: Path, cwd: Path = ROOT) -> None:
    log(f"$ {' '.join(cmd)}")
    log_path.parent.mkdir(parents=True, exist_ok=True)
    with log_path.open("a", encoding="utf-8", errors="replace") as f:
        f.write("$ " + " ".join(cmd) + "\n")
        f.flush()
        proc = subprocess.run(
            cmd,
            cwd=str(cwd),
            stdout=f,
            stderr=subprocess.STDOUT,
            text=True,
            encoding="utf-8",
            errors="replace",
        )
    if proc.returncode != 0:
        raise RuntimeError(f"命令失败（exit {proc.returncode}）：{' '.join(cmd)}；日志：{log_path}")


# ---------------------------------------------------------------------------
# 隔离环境与演示库
# ---------------------------------------------------------------------------


def secondary_screen_bounds() -> dict | None:
    """选一块非主屏作为冒烟窗口落点；没有可用副屏返回 None（保持居中）。"""
    if not IS_MAC:
        return None
    script = (
        "import AppKit\n"
        "let primary = NSScreen.screens.first?.frame.height ?? 0\n"
        "for (i, s) in NSScreen.screens.enumerated() {\n"
        "  let f = s.frame\n"
        "  let cgY = primary - (f.origin.y + f.height)\n"
        "  print(\"\(i) \(Int(f.origin.x)) \(Int(cgY)) \(Int(f.width)) \(Int(f.height))\")\n"
        "}\n"
    )
    try:
        res = subprocess.run(
            ["swift", "-e", script], capture_output=True, text=True, timeout=20
        )
    except (OSError, subprocess.TimeoutExpired):
        return None
    if res.returncode != 0:
        return None
    for line in res.stdout.splitlines():
        parts = line.split()
        if len(parts) != 5:
            continue
        try:
            index, sx, sy, sw, sh = (int(v) for v in parts)
        except ValueError:
            continue
        if index == 0:
            continue
        # 副屏至少要能放下最小窗口（1040x660）再选它，避免小屏被钳回主屏。
        if sw < 1100 or sh < 720:
            continue
        w = min(1360, sw - 80)
        h = min(860, sh - 80)
        return {
            "x": sx + (sw - w) // 2,
            "y": sy + (sh - h) // 2,
            "w": w,
            "h": h,
            "screen": [sx, sy, sw, sh],
        }
    return None


def seed_window_bounds(home: Path, bounds: dict | None) -> None:
    """在隔离 HOME 的配置里预置窗口位置，让冒烟窗口直接开在副屏而非主屏。"""
    if not bounds:
        return
    payload = json.dumps(
        {
            "window_x": bounds["x"],
            "window_y": bounds["y"],
            "window_w": bounds["w"],
            "window_h": bounds["h"],
        }
    )
    for app_dir in ("fullfold-dev", "fullfold"):
        cfg = home / "Library" / "Application Support" / app_dir / "settings.json"
        cfg.parent.mkdir(parents=True, exist_ok=True)
        cfg.write_text(payload, encoding="utf-8")


def isolated_env(
    work: Path, scene: str, lib: Path, spec: str, state_path: Path,
    window_bounds: dict | None = None,
) -> dict:
    env = os.environ.copy()
    for key in (
        "FULLFOLD_FAKE",
        "FULLFOLD_SHOWCASE_SCENE",
        "FULLFOLD_SETTINGS_TAB",
        "FULLFOLD_THEME",
        "FULLFOLD_DEMO_LIB",
        "FULLFOLD_DEVTOOLS",
        "FULLFOLD_DEVTOOLS_STATE",
        "FULLFOLD_DEVTOOLS_CMD",
        "FULLFOLD_UPDATE_API",
        "FULLFOLD_UPDATE_AUTODOWNLOAD",
        "FULLFOLD_UPDATE_SCENE",
    ):
        env.pop(key, None)
    # 每个场景独立配置目录：前一个场景改过的主题/检查器/窗口状态不会串到下一个。
    base = work / "scenes" / scene
    home = base / "home"
    tmp = base / "tmp"
    logs = base / "logs"
    for d in (home, tmp, logs):
        d.mkdir(parents=True, exist_ok=True)

    if IS_WIN:
        appdata = base / "appdata"
        localappdata = base / "localappdata"
        appdata.mkdir(parents=True, exist_ok=True)
        localappdata.mkdir(parents=True, exist_ok=True)
        env["APPDATA"] = str(appdata)
        env["LOCALAPPDATA"] = str(localappdata)
        env["USERPROFILE"] = str(home)
    else:
        env["HOME"] = str(home)
    env["TMPDIR"] = str(tmp)
    env["TEMP"] = str(tmp)
    env["TMP"] = str(tmp)
    env["FULLFOLD_LOG_DIR"] = str(logs)
    env["FULLFOLD_DEMO_LIB"] = str(lib)
    if not IS_WIN:
        seed_window_bounds(home, window_bounds)
    # 跳过联网检查更新，并让首屏固定落在「全部」，避免收件箱子集影响断言。
    env["FULLFOLD_PERF"] = "1"
    env["FULLFOLD_DEVTOOLS"] = spec
    env["FULLFOLD_DEVTOOLS_STATE"] = str(state_path)
    return env


def generate_demo_lib(work: Path, out_log: Path) -> Path:
    lib = work / "library"
    run_logged(
        [
            "cargo",
            "run",
            "--locked",
            "-p",
            "fullfold-core",
            "--example",
            "gen_showcase_lib",
            "--",
            str(lib),
            str(ROOT / "assets" / "showcase"),
        ],
        out_log,
    )
    return lib


def build_app(out_log: Path, skip_build: bool, bin_path: Path) -> None:
    if not skip_build:
        run_logged(
            [
                "cargo",
                "build",
                "--locked",
                "-p",
                "fullfold-app",
                "--features",
                "devtools",
            ],
            out_log,
        )
    if not bin_path.is_file():
        raise SystemExit(f"找不到二进制：{bin_path}（请去掉 --skip-build 重新构建）")


# ---------------------------------------------------------------------------
# macOS：Swift 小工具负责找窗口与置前，screencapture 负责按窗口截图
# ---------------------------------------------------------------------------

MAC_HELPER_SWIFT = r"""
import AppKit
import ApplicationServices
import CoreGraphics
import Foundation

let args = CommandLine.arguments
guard args.count >= 3, let pid = Int32(args[2]) else { exit(2) }
let cmd = args[1]

func windowInfo(pid targetPid: Int32) -> (Int, Double, Double, Double, Double)? {
    guard let list = CGWindowListCopyWindowInfo(
        [.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID
    ) as? [[String: Any]] else { return nil }
    var best: (Int, Double, Double, Double, Double)? = nil
    var bestArea: Double = 0
    for info in list {
        guard let p = info[kCGWindowOwnerPID as String] as? Int32, p == targetPid else { continue }
        guard let bounds = info[kCGWindowBounds as String] as? [String: Any] else { continue }
        let w = (bounds["Width"] as? Double) ?? 0
        let h = (bounds["Height"] as? Double) ?? 0
        if w < 400 || h < 300 { continue }
        let area = w * h
        if area <= bestArea { continue }
        bestArea = area
        best = (
            (info[kCGWindowNumber as String] as? Int) ?? 0,
            (bounds["X"] as? Double) ?? 0,
            (bounds["Y"] as? Double) ?? 0,
            w,
            h
        )
    }
    return best
}

switch cmd {
case "win":
    if let (wid, x, y, w, h) = windowInfo(pid: pid) {
        print("\(wid) \(Int(round(x))) \(Int(round(y))) \(Int(round(w))) \(Int(round(h)))")
        exit(0)
    }
    exit(1)

case "focus":
    let axApp = AXUIElementCreateApplication(pid)
    AXUIElementSetAttributeValue(axApp, kAXFrontmostAttribute as CFString, kCFBooleanTrue)
    var winsRef: CFTypeRef?
    if AXUIElementCopyAttributeValue(axApp, kAXWindowsAttribute as CFString, &winsRef) == .success,
       let wins = winsRef as? [AXUIElement], let firstWin = wins.first {
        AXUIElementPerformAction(firstWin, kAXRaiseAction as CFString)
    }
    if let app = NSRunningApplication(processIdentifier: pid) {
        _ = app.activate(options: [.activateAllWindows])
    }
    let script = Process()
    script.executableURL = URL(fileURLWithPath: "/usr/bin/osascript")
    script.arguments = [
        "-e",
        "tell application \"System Events\" to set frontmost of (first process whose unix id is \(pid)) to true"
    ]
    try? script.run()
    script.waitUntilExit()
    for _ in 0..<20 {
        if NSWorkspace.shared.frontmostApplication?.processIdentifier == pid {
            print("OK")
            exit(0)
        }
        Thread.sleep(forTimeInterval: 0.08)
    }
    exit(1)

default:
    exit(2)
}
"""


def compile_mac_helper(work: Path) -> Path:
    src = work / "mac_window_helper.swift"
    dst = work / "mac_window_helper"
    src.write_text(MAC_HELPER_SWIFT, encoding="utf-8")
    subprocess.run(["swiftc", "-O", str(src), "-o", str(dst)], check=True)
    return dst


def mac_window(helper: Path, pid: int, timeout: float = 15.0) -> dict | None:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            res = subprocess.run(
                [str(helper), "win", str(pid)],
                capture_output=True,
                text=True,
                timeout=5,
            )
        except subprocess.TimeoutExpired:
            time.sleep(0.15)
            continue
        if res.returncode == 0 and res.stdout.strip():
            parts = [int(v) for v in res.stdout.strip().split()]
            if len(parts) == 5:
                wid, x, y, w, h = parts
                return {"id": wid, "x": x, "y": y, "w": w, "h": h}
        time.sleep(0.15)
    return None


def mac_screen_locked() -> bool:
    """当前 GUI 会话是否锁屏。

    锁屏时 macOS 会暂停窗口合成，GPUI 随之停掉 display link：真窗口不再出新帧，
    状态文件永远等不到 settled。这里只读取会话状态，不改任何系统设置。
    """
    try:
        res = subprocess.run(
            ["ioreg", "-n", "Root", "-d1"],
            capture_output=True,
            text=True,
            timeout=5,
        )
    except (OSError, subprocess.TimeoutExpired):
        return False
    return '"CGSSessionScreenIsLocked"=Yes' in res.stdout


def mac_screen_ready() -> bool:
    """唤醒显示器（若只是休眠），并确认会话没有锁屏。"""
    subprocess.run(["caffeinate", "-u", "-t", "1"], capture_output=True)
    return not mac_screen_locked()


def mac_focus(helper: Path, pid: int) -> bool:
    try:
        res = subprocess.run(
            [str(helper), "focus", str(pid)],
            capture_output=True,
            text=True,
            timeout=15,
        )
    except subprocess.TimeoutExpired:
        return False
    return res.returncode == 0


def mac_capture(helper: Path, pid: int, win: dict, png: Path) -> dict:
    focused = mac_focus(helper, pid)
    time.sleep(0.35)
    wid = win["id"]
    res = subprocess.run(
        ["screencapture", "-x", "-o", f"-l{wid}", str(png)],
        capture_output=True,
        text=True,
    )
    mode = "window"
    if res.returncode != 0 or not png.is_file() or png.stat().st_size == 0:
        region = f"{win['x']},{win['y']},{win['w']},{win['h']}"
        res = subprocess.run(
            ["screencapture", "-x", "-R", region, str(png)],
            capture_output=True,
            text=True,
        )
        mode = "region"
    if res.returncode != 0 or not png.is_file() or png.stat().st_size == 0:
        raise RuntimeError(
            "screencapture 失败（请在「系统设置 → 隐私与安全性 → 录屏与系统录音」"
            "允许当前终端 / IDE）：" + (res.stderr.strip() or f"exit={res.returncode}")
        )
    return {"capture": mode, "focused": focused, "window_id": wid}


# ---------------------------------------------------------------------------
# Windows：ctypes 找窗口 / 置前，PIL 抓窗口矩形
# ---------------------------------------------------------------------------

if IS_WIN:
    import ctypes
    import ctypes.wintypes as wt

    user32 = ctypes.windll.user32
    try:
        ctypes.windll.shcore.SetProcessDpiAwareness(2)
    except Exception:
        try:
            user32.SetProcessDPIAware()
        except Exception:
            pass

    user32.GetWindowThreadProcessId.argtypes = [wt.HWND, ctypes.POINTER(wt.DWORD)]
    user32.GetWindowThreadProcessId.restype = wt.DWORD
    user32.GetWindowTextLengthW.argtypes = [wt.HWND]
    user32.GetWindowTextLengthW.restype = ctypes.c_int
    user32.GetWindowTextW.argtypes = [wt.HWND, wt.LPWSTR, ctypes.c_int]
    user32.GetWindowTextW.restype = ctypes.c_int
    user32.IsWindowVisible.argtypes = [wt.HWND]
    user32.IsWindowVisible.restype = wt.BOOL
    user32.EnumWindows.restype = wt.BOOL
    user32.GetWindowRect.argtypes = [wt.HWND, ctypes.POINTER(wt.RECT)]
    user32.GetWindowRect.restype = wt.BOOL
    user32.ShowWindow.argtypes = [wt.HWND, ctypes.c_int]
    user32.ShowWindow.restype = wt.BOOL
    user32.SetForegroundWindow.argtypes = [wt.HWND]
    user32.SetForegroundWindow.restype = wt.BOOL
    user32.SetWindowPos.argtypes = [
        wt.HWND,
        wt.HWND,
        ctypes.c_int,
        ctypes.c_int,
        ctypes.c_int,
        ctypes.c_int,
        wt.UINT,
    ]
    user32.SetWindowPos.restype = wt.BOOL
    # —— real profile：真实鼠标点击 / 前台抢占 / 输入桌面守卫 ——
    kernel32 = ctypes.windll.kernel32
    kernel32.GetCurrentThreadId.restype = wt.DWORD
    user32.GetForegroundWindow.restype = wt.HWND
    user32.AttachThreadInput.argtypes = [wt.DWORD, wt.DWORD, wt.BOOL]
    user32.AttachThreadInput.restype = wt.BOOL
    user32.GetClientRect.argtypes = [wt.HWND, ctypes.POINTER(wt.RECT)]
    user32.GetClientRect.restype = wt.BOOL
    user32.ClientToScreen.argtypes = [wt.HWND, ctypes.POINTER(wt.POINT)]
    user32.ClientToScreen.restype = wt.BOOL
    user32.SetCursorPos.argtypes = [ctypes.c_int, ctypes.c_int]
    user32.SetCursorPos.restype = wt.BOOL
    user32.OpenInputDesktop.argtypes = [wt.DWORD, wt.BOOL, wt.DWORD]
    user32.OpenInputDesktop.restype = wt.HANDLE
    user32.CloseDesktop.argtypes = [wt.HANDLE]
    user32.CloseDesktop.restype = wt.BOOL
    user32.GetUserObjectInformationW.argtypes = [
        wt.HANDLE,
        ctypes.c_int,
        ctypes.c_void_p,
        wt.DWORD,
        ctypes.POINTER(wt.DWORD),
    ]
    user32.GetUserObjectInformationW.restype = wt.BOOL
    user32.SendInput.argtypes = [wt.UINT, ctypes.c_void_p, ctypes.c_int]
    user32.SendInput.restype = wt.UINT

    class _MOUSEINPUT(ctypes.Structure):
        _fields_ = [
            ("dx", wt.LONG),
            ("dy", wt.LONG),
            ("mouseData", wt.DWORD),
            ("dwFlags", wt.DWORD),
            ("time", wt.DWORD),
            ("dwExtraInfo", ctypes.POINTER(ctypes.c_ulong)),
        ]

    class _KEYBDINPUT(ctypes.Structure):
        _fields_ = [
            ("wVk", wt.WORD),
            ("wScan", wt.WORD),
            ("dwFlags", wt.DWORD),
            ("time", wt.DWORD),
            ("dwExtraInfo", ctypes.POINTER(ctypes.c_ulong)),
        ]

    class _HARDWAREINPUT(ctypes.Structure):
        _fields_ = [
            ("uMsg", wt.DWORD),
            ("wParamL", wt.WORD),
            ("wParamH", wt.WORD),
        ]

    class _INPUT_UNION(ctypes.Union):
        _fields_ = [
            ("mi", _MOUSEINPUT),
            ("ki", _KEYBDINPUT),
            ("hi", _HARDWAREINPUT),
        ]

    class _INPUT(ctypes.Structure):
        _anonymous_ = ("u",)
        _fields_ = [("type", wt.DWORD), ("u", _INPUT_UNION)]


def windows_window(pid: int, timeout: float = 15.0) -> dict | None:
    found: list[int] = []

    @ctypes.WINFUNCTYPE(wt.BOOL, wt.HWND, wt.LPARAM)
    def cb(hwnd, _):
        owner = wt.DWORD()
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(owner))
        if owner.value == pid and user32.IsWindowVisible(hwnd):
            n = user32.GetWindowTextLengthW(hwnd)
            if n > 0:
                buf = ctypes.create_unicode_buffer(n + 1)
                user32.GetWindowTextW(hwnd, buf, n + 1)
                if "Fullfold" in buf.value:
                    found.append(hwnd)
                    return False
        return True

    user32.EnumWindows.argtypes = [
        ctypes.WINFUNCTYPE(wt.BOOL, wt.HWND, wt.LPARAM),
        wt.LPARAM,
    ]
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        found.clear()
        user32.EnumWindows(cb, 0)
        if found:
            rect = wt.RECT()
            user32.GetWindowRect(found[0], ctypes.byref(rect))
            return {
                "id": found[0],
                "x": rect.left,
                "y": rect.top,
                "w": rect.right - rect.left,
                "h": rect.bottom - rect.top,
            }
        time.sleep(0.15)
    return None


def windows_focus(win: dict) -> bool:
    hwnd = win["id"]
    user32.ShowWindow(hwnd, 9)  # SW_RESTORE
    HWND_TOPMOST = wt.HWND(-1)
    SWP_NOMOVE = 0x0002
    SWP_NOSIZE = 0x0001
    SWP_SHOWWINDOW = 0x0040
    user32.SetWindowPos(
        hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW
    )
    return bool(user32.SetForegroundWindow(hwnd))


def windows_capture(win: dict, png: Path) -> dict:
    try:
        from PIL import ImageGrab
    except ImportError as exc:
        raise RuntimeError("Windows 截图需要 Pillow：pip install pillow") from exc
    focused = windows_focus(win)
    time.sleep(0.35)
    bbox = (win["x"], win["y"], win["x"] + win["w"], win["y"] + win["h"])
    ImageGrab.grab(bbox=bbox).save(png)
    return {"capture": "window", "focused": focused, "window_id": win["id"]}


# ---------------------------------------------------------------------------
# 状态轮询、截图校验与进程收尾
# ---------------------------------------------------------------------------


def read_state(path: Path) -> dict | None:
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None


def wait_settled(path: Path, proc: subprocess.Popen, timeout: float) -> dict:
    deadline = time.monotonic() + timeout
    next_lock_check = 0.0
    while time.monotonic() < deadline:
        data = read_state(path)
        if data and data.get("phase") == "settled":
            return data
        if proc.poll() is not None:
            raise RuntimeError(f"应用提前退出（exit={proc.returncode}），状态文件未就绪")
        now = time.monotonic()
        if IS_MAC and now >= next_lock_check:
            next_lock_check = now + 2.0
            if mac_screen_locked():
                raise RuntimeError(
                    "macOS 在等待状态期间进入锁屏：系统暂停窗口合成，真窗口无法继续渲染；"
                    "请解锁屏幕后重跑"
                )
        time.sleep(0.1)
    raise TimeoutError(f"等待状态文件 settled 超时（{timeout}s）：{path}")


def mean_luma(png: Path) -> float | None:
    """整窗平均亮度；用于深浅色截图必须显著不同的硬断言。"""
    try:
        from PIL import Image
    except ImportError:
        return None
    im = Image.open(png).convert("L").resize((64, 40))
    pixels = list(im.getdata())
    return sum(pixels) / max(len(pixels), 1)


def check_png(png: Path) -> dict:
    if not png.is_file():
        raise RuntimeError(f"截图不存在：{png}")
    size = png.stat().st_size
    if size < 12_000:
        raise RuntimeError(f"截图文件过小（{size} B），可能没有真正截到窗口")
    try:
        from PIL import Image
    except ImportError:
        return {"bytes": size, "pixel_check": "skipped (无 Pillow)"}
    im = Image.open(png)
    im.load()
    if im.width < 800 or im.height < 500:
        raise RuntimeError(f"截图尺寸过小：{im.width}x{im.height}")
    gray = im.convert("L")
    lo, hi = gray.getextrema()
    small = im.convert("RGB").resize((80, 50))
    colors = len(set(small.getdata()))
    if hi - lo < 12 or colors < 16:
        raise RuntimeError(
            f"截图近乎纯色（灰度 {lo}-{hi}，颜色 {colors}），"
            "可能窗口未绘制或录屏权限被拒"
        )
    return {
        "bytes": size,
        "width": im.width,
        "height": im.height,
        "gray_range": [lo, hi],
        "colors": colors,
        "pixel_check": "ok",
    }


def terminate_process(proc: subprocess.Popen) -> None:
    if proc.poll() is not None:
        return
    try:
        if IS_WIN:
            subprocess.run(
                ["taskkill", "/F", "/T", "/PID", str(proc.pid)],
                capture_output=True,
                timeout=10,
            )
        else:
            proc.terminate()
        proc.wait(timeout=8)
    except Exception:
        try:
            proc.kill()
            proc.wait(timeout=5)
        except Exception:
            pass


def check_expectations(scene: dict, state: dict, proc: subprocess.Popen) -> list[str]:
    exp = scene.get("expect", {})
    problems: list[str] = []

    def need(ok: bool, msg: str) -> None:
        if not ok:
            problems.append(msg)

    need(state.get("pid") == proc.pid, f"状态文件 pid={state.get('pid')} != 进程 {proc.pid}")
    if "space" in exp:
        need(state.get("space") == exp["space"], f"space={state.get('space')} 期望 {exp['space']}")
    if "theme" in exp:
        need(state.get("theme") == exp["theme"], f"theme={state.get('theme')} 期望 {exp['theme']}")
    if "min_total" in exp:
        total = state.get("total") or 0
        need(total >= exp["min_total"], f"列表总数 {total} < {exp['min_total']}")
    if "selection_min" in exp:
        sel = state.get("selection") or 0
        need(sel >= exp["selection_min"], f"选中数 {sel} < {exp['selection_min']}")
    if exp.get("opened_nonempty"):
        need(bool(state.get("opened")), "opened 为空")
    if "reader_ready" in exp:
        need(
            bool(state.get("reader_ready")) == exp["reader_ready"],
            f"reader_ready={state.get('reader_ready')} 期望 {exp['reader_ready']}",
        )
    if "reader_article" in exp:
        need(
            bool(state.get("reader_article")) == exp["reader_article"],
            f"reader_article={state.get('reader_article')} 期望 {exp['reader_article']}",
        )
    if "overlay" in exp:
        need(
            state.get("overlay") == exp["overlay"],
            f"overlay={state.get('overlay')} 期望 {exp['overlay']}",
        )
    if exp.get("overlay_item_nonempty"):
        need(bool(state.get("overlay_item")), "overlay_item 为空")
    if "popup" in exp:
        need(
            state.get("popup") == exp["popup"],
            f"popup={state.get('popup')} 期望 {exp['popup']}",
        )
    if "context_menu" in exp:
        need(
            state.get("context_menu") == exp["context_menu"],
            f"context_menu={state.get('context_menu')} 期望 {exp['context_menu']}",
        )
    if "inspector_open" in exp:
        need(
            bool(state.get("inspector_open")) == exp["inspector_open"],
            f"inspector_open={state.get('inspector_open')} 期望 {exp['inspector_open']}",
        )
    return problems


def tail(path: Path, lines: int = 12) -> str:
    try:
        text = path.read_text(encoding="utf-8", errors="replace").splitlines()
    except OSError:
        return ""
    return "\n".join(text[-lines:])


def run_scene(
    scene: dict,
    bin_path: Path,
    lib: Path,
    work: Path,
    out: Path,
    helper: Path | None,
    settle: float,
    timeout: float,
    window_bounds: dict | None = None,
) -> dict:
    name = scene["name"]
    state_path = work / "state" / f"{name}.json"
    state_path.parent.mkdir(parents=True, exist_ok=True)
    state_path.unlink(missing_ok=True)
    log_path = out / "logs" / f"{name}.log"
    log_path.parent.mkdir(parents=True, exist_ok=True)
    png = out / f"{name}.png"
    png.unlink(missing_ok=True)

    spec = f"{scene['spec']};state_delay_ms={scene['delay_ms']}"
    env = isolated_env(work, name, lib, spec, state_path, window_bounds)
    log(f"\n▶ {name} · {scene['title']}")
    log(f"  spec: {spec}")

    result: dict = {"name": name, "title": scene["title"], "spec": spec, "png": str(png)}
    proc = None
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
            # 先把窗口找到并置前：macOS 会把后台窗口降频，晚聚焦会让状态与动画变慢。
            if IS_MAC:
                assert helper is not None
                win = mac_window(helper, proc.pid, timeout=20.0)
                if not win:
                    raise RuntimeError("未找到属于本进程的 Fullfold 窗口")
                if not mac_focus(helper, proc.pid):
                    log("  ! 窗口置前失败（锁屏或缺少辅助功能权限）；继续按状态与窗口截图核验")
            else:
                win = windows_window(proc.pid, timeout=20.0)
                if not win:
                    raise RuntimeError("未找到属于本进程的 Fullfold 窗口")
                windows_focus(win)
            result["window"] = win

            state = wait_settled(state_path, proc, timeout)
            result["state"] = state
            problems = check_expectations(scene, state, proc)
            if problems:
                raise RuntimeError("；".join(problems))
            if proc.poll() is not None:
                raise RuntimeError(f"应用在校验后退出（exit={proc.returncode}）")

            # 状态到位后再给渲染/动画一点时间，确保截图是稳定帧。
            time.sleep(settle)
            if IS_MAC:
                assert helper is not None
                result.update(mac_capture(helper, proc.pid, win, png))
            else:
                result.update(windows_capture(win, png))

            if proc.poll() is not None:
                raise RuntimeError(f"应用在截图后退出（exit={proc.returncode}）")
            result["image"] = check_png(png)
            log(f"  ✓ 状态与截图通过 · {png} ({result['image']['bytes'] // 1024} KB)")
            result["ok"] = True
        except Exception as exc:
            result["ok"] = False
            result["error"] = str(exc)
            log(f"  ✗ {exc}")
            result["log_tail"] = tail(log_path)
        finally:
            terminate_process(proc)

    text = log_path.read_text(encoding="utf-8", errors="replace")
    if "panicked at" in text or "thread 'main' panicked" in text:
        result["ok"] = False
        result["error"] = (result.get("error", "") + "；日志出现 panic").strip("；")
        log("  ✗ 日志出现 panic")
    result["exit_code"] = proc.returncode
    return result


def write_summary(out: Path, summary: dict) -> None:
    (out / "summary.json").write_text(
        json.dumps(summary, ensure_ascii=False, indent=2), encoding="utf-8"
    )
    lines = ["# Fullfold GUI 冒烟结果", ""]
    lines.append(f"- 平台：`{summary['platform']}`")
    lines.append(f"- 提交：`{summary['git']['commit']}`（{summary['git']['branch']}）")
    lines.append(f"- 二进制：`{summary['binary']['path']}`")
    lines.append(
        f"- 用户真实设置目录未被改写：{'是' if summary['user_settings_unchanged'] else '否'}"
    )
    lines.append("")
    lines.append("| 场景 | 结果 | 截图 |")
    lines.append("|---|---|---|")
    for scene in summary["scenes"]:
        mark = "通过" if scene.get("ok") else "失败"
        lines.append(f"| {scene['name']} · {scene['title']} | {mark} | `{scene['png']}` |")
    if summary["failures"]:
        lines.append("")
        lines.append("## 失败")
        for failure in summary["failures"]:
            lines.append(f"- {failure}")
    (out / "summary.md").write_text("\n".join(lines) + "\n", encoding="utf-8")


# ---------------------------------------------------------------------------
# real profile：真实库隔离副本 + 真实鼠标点击 E2E（Windows 第一期）
# ---------------------------------------------------------------------------

E2E_FOLDER = "E2E_Folder"
# 隔离副本的库名/目录名固定为长名：用于侧栏标题截断与 `+` 按钮防撞硬断言。
LONG_LIB_NAME = "fullfold-e2e-long-library-name-check"
# 固定隔离窗口几何（逻辑像素）；每场景独立配置目录，互不串扰。
REAL_WINDOW = {"window_x": 60, "window_y": 40, "window_w": 1360, "window_h": 840}
REAL_SCENES = [
    {"name": "10-real-reader-snapshot", "title": "真实文章网页快照"},
    {"name": "15-inspector-toggle-adjacency", "title": "信息栏并排开关（真实点击）与零遮挡断言"},
    {"name": "16-switch-items-stability", "title": "展开面板连续切换 3 篇文章"},
    {"name": "17-switch-library-ascii", "title": "切换图库 ASCII 整页（浅色 / 深色 / Esc 关闭）"},
    {"name": "18-real-gallery-quicklook-detail", "title": "真实图库快看、详情与长库名防撞"},
    {"name": "19-sidebar-filter-search", "title": "侧栏图片关键词搜索与清空恢复"},
    {"name": "11-inbox-move-decrement", "title": "收件箱条目移入文件夹后计数递减"},
]
# 场景执行顺序：11 会改变隔离副本的收件箱计数，放到最后避免影响其他场景。
REAL_RUN_ORDER = [
    "10-real-reader-snapshot",
    "15-inspector-toggle-adjacency",
    "16-switch-items-stability",
    "17-switch-library-ascii",
    "18-real-gallery-quicklook-detail",
    "19-sidebar-filter-search",
    "11-inbox-move-decrement",
]

# 真实键盘注入：VK 码与 SendInput 标志。
VK_RETURN = 0x0D
VK_ESCAPE = 0x1B
VK_SPACE = 0x20
VK_CONTROL = 0x11
KEYEVENTF_KEYUP = 0x0002
KEYEVENTF_UNICODE = 0x0004


def release_settings_file() -> Path:
    return Path(os.environ.get("APPDATA", "")) / "fullfold" / "settings.json"


def read_release_last_library() -> str | None:
    """只读正式版设置里的 `last` 字段；绝不写入。"""
    path = release_settings_file()
    try:
        text = path.read_text(encoding="utf-8")
    except OSError:
        return None
    try:
        data = json.loads(text)
        last = data.get("last")
        if isinstance(last, str) and last.strip():
            return last.strip()
    except ValueError:
        pass
    match = re.search(r'"last"\s*:\s*"((?:[^"\\]|\\.)*)"', text)
    if match:
        try:
            return json.loads(f'"{match.group(1)}"').strip() or None
        except ValueError:
            return None
    return None


def meta_dir_name(root: Path) -> str:
    if (root / ".fullfold").is_dir():
        return ".fullfold"
    if (root / ".tuxia").is_dir():
        return ".tuxia"
    return ".fullfold"


def copy_real_library(src: Path, dst: Path) -> None:
    """把真实库复制成隔离副本；排除配对 token 与所有可重建缓存。"""

    def ignore(dirpath: str, names: list[str]) -> set[str]:
        rel = Path(dirpath).relative_to(src)
        if len(rel.parts) == 1 and rel.parts[0] in (".fullfold", ".tuxia"):
            skip = {
                name
                for name in names
                if name in ("cache", "staging", "trash", "tmp", "bridge.json")
                or name.startswith("index.db")
            }
            return skip
        return set()

    shutil.copytree(src, dst, ignore=ignore)
    skipped = [p for p in dst.rglob("bridge.json")]
    if skipped:
        for p in skipped:
            p.unlink()


def ensure_e2e_folder(lib: Path) -> str:
    """在隔离副本的 library.json 里补测试文件夹，并把库名改成固定长名。"""
    meta = lib / meta_dir_name(lib)
    meta.mkdir(parents=True, exist_ok=True)
    lib_file = meta / "library.json"
    if lib_file.is_file():
        try:
            data = json.loads(lib_file.read_text(encoding="utf-8"))
        except ValueError as exc:
            raise RuntimeError(f"隔离副本的 library.json 无法解析：{exc}") from exc
    else:
        data = {"schema_version": 1, "id": "lib_e2e_p1", "name": LONG_LIB_NAME}
    data.setdefault("schema_version", 1)
    data.setdefault("id", "lib_e2e_p1")
    # 不改真实库文件：只改隔离副本，并让侧栏标题足以触发省略截断。
    data["name"] = LONG_LIB_NAME
    data.setdefault("folders", [])
    data.setdefault("clip_tags", [])
    data.setdefault("gallery_tags", [])
    for folder in data["folders"]:
        if folder.get("name") == E2E_FOLDER:
            return folder["id"]
    fid = "fld_e2ep120261210"
    data["folders"].append(
        {"id": fid, "name": E2E_FOLDER, "parent": None, "scope": "clips"}
    )
    tmp = lib_file.with_suffix(".json.tmp")
    tmp.write_text(json.dumps(data, ensure_ascii=False, indent=2), encoding="utf-8")
    os.replace(tmp, lib_file)
    return fid


def scan_active_articles(root: Path) -> list[dict]:
    """扫描库里未归档、未删除的文章（按 added_at 倒序）；只读 item.json。"""
    out: list[dict] = []
    try:
        years = [p for p in root.iterdir() if p.is_dir() and p.name.isdigit()]
    except OSError:
        return out
    for year in years:
        try:
            months = [p for p in year.iterdir() if p.is_dir()]
        except OSError:
            continue
        for month in months:
            try:
                items = [p for p in month.iterdir() if p.is_dir()]
            except OSError:
                continue
            for item_dir in items:
                item_json = item_dir / "item.json"
                if not item_json.is_file():
                    continue
                try:
                    data = json.loads(item_json.read_text(encoding="utf-8"))
                except (OSError, ValueError):
                    continue
                if data.get("kind") != "article":
                    continue
                if data.get("deleted_at") is not None:
                    continue
                if data.get("status") == "archived":
                    continue
                out.append(
                    {
                        "id": data.get("id", item_dir.name),
                        "title": data.get("title", ""),
                        "status": data.get("status"),
                        "has_cover": bool(data.get("cover")),
                        "added_at": data.get("added_at", ""),
                        "has_snapshot": (item_dir / "files" / "snapshot.html").is_file(),
                    }
                )
    out.sort(key=lambda a: a["added_at"], reverse=True)
    return out


def scan_gallery_images(root: Path) -> list[dict]:
    """扫描图库空间的真实图片（未归档、未删除）；只读 item.json。"""
    out: list[dict] = []
    try:
        years = [p for p in root.iterdir() if p.is_dir() and p.name.isdigit()]
    except OSError:
        return out
    for year in years:
        try:
            months = [p for p in year.iterdir() if p.is_dir()]
        except OSError:
            continue
        for month in months:
            try:
                items = [p for p in month.iterdir() if p.is_dir()]
            except OSError:
                continue
            for item_dir in items:
                item_json = item_dir / "item.json"
                if not item_json.is_file():
                    continue
                try:
                    data = json.loads(item_json.read_text(encoding="utf-8"))
                except (OSError, ValueError):
                    continue
                if data.get("kind", "image") != "image":
                    continue
                if data.get("deleted_at") is not None:
                    continue
                if data.get("status") == "archived":
                    continue
                out.append(
                    {
                        "id": data.get("id", item_dir.name),
                        "title": data.get("title", ""),
                        "note": data.get("note", ""),
                        "tags": data.get("tags") or [],
                        "original_filename": data.get("original_filename", ""),
                        "source_url": data.get("source_url"),
                        "author": data.get("author"),
                        "excerpt": data.get("excerpt"),
                        "highlights": data.get("highlights") or [],
                    }
                )
    return out


def gallery_search_text(item: dict) -> str:
    """镜像核心 `ItemJson::search_text()`：图片无正文，只拼条目字段。"""
    parts = [str(item.get("title") or "").lower(), str(item.get("note") or "").lower()]
    parts.extend(str(tag).lower() for tag in item.get("tags") or [])
    parts.append(str(item.get("original_filename") or "").lower())
    for key in ("source_url", "author", "excerpt"):
        raw = item.get(key)
        if raw:
            parts.append(str(raw).lower())
    for hl in item.get("highlights") or []:
        for key in ("quote", "note"):
            text = str(hl.get(key) or "")
            if text.strip():
                parts.append(text.lower())
    return " ".join(parts)


def pick_search_keyword(items: list[dict]) -> tuple[str, int]:
    """挑一个 2 字符 ASCII 关键词：走 LIKE 子串匹配，命中数 0 < hits < total。"""
    from collections import Counter

    texts = {item["id"]: gallery_search_text(item) for item in items}
    total = len(texts)
    candidates: Counter = Counter()
    for text in texts.values():
        for i in range(len(text) - 1):
            token = text[i : i + 2]
            if len(token) == 2 and token.isascii() and token.isalnum() and token.isalpha():
                candidates[token] += 1
    for token, _ in candidates.most_common():
        hits = sum(1 for text in texts.values() if token in text)
        if 0 < hits < total:
            return token, hits
    raise RuntimeError(f"图库图片中找不到可区分的关键词（total={total}）")


def library_manifest(root: Path) -> dict | None:
    """正式库只读元数据清单，用于证明 E2E 前后未被改动。"""
    if not root.is_dir():
        return None
    entries: dict[str, tuple[int, int]] = {}
    for dirpath, _dirnames, filenames in os.walk(root):
        for name in filenames:
            p = Path(dirpath) / name
            try:
                st = p.stat()
            except OSError:
                continue
            entries[str(p.relative_to(root))] = (st.st_mtime_ns, st.st_size)
    return {"files": len(entries), "digest": hashlib.sha256(
        json.dumps(sorted(entries.items()), ensure_ascii=False).encode("utf-8")
    ).hexdigest()}


def write_isolated_settings(appdata: Path) -> None:
    """给隔离配置目录预置固定窗口几何的 settings.json（开发版与正式版目录都写）。"""
    body = {
        "recent": [],
        "last": None,
        "theme": "light",
        "space": "clips",
        "view_mode": "waterfall",
        "tile_scale": 215,
        "reader_font_size": 15,
        "reader_line_height": 175,
        "reader_width": "medium",
        "sidebar_width": 224,
        "clip_feed_width": 336,
        "quiet_library": None,
        "quiet_folder": None,
        "quiet_include_highlights": True,
        "translucent_glass": False,
        "cli_enabled": False,
        "auto_check_updates": False,
        "gallery_inspector_open": True,
        "clips_inspector_open": False,
        "sort": "added-desc",
        "sidebar_collapsed": False,
        "window_x": REAL_WINDOW["window_x"],
        "window_y": REAL_WINDOW["window_y"],
        "window_w": REAL_WINDOW["window_w"],
        "window_h": REAL_WINDOW["window_h"],
    }
    for app_dir in ("fullfold-dev", "fullfold"):
        d = appdata / app_dir
        d.mkdir(parents=True, exist_ok=True)
        (d / "settings.json").write_text(
            json.dumps(body, ensure_ascii=False), encoding="utf-8"
        )


def real_env(work: Path, scene: str, lib: Path, spec: str, state: Path, cmd: Path) -> dict:
    env = os.environ.copy()
    for key in (
        "FULLFOLD_FAKE",
        "FULLFOLD_SHOWCASE_SCENE",
        "FULLFOLD_SETTINGS_TAB",
        "FULLFOLD_THEME",
        "FULLFOLD_DEMO_LIB",
        "FULLFOLD_DEVTOOLS",
        "FULLFOLD_DEVTOOLS_STATE",
        "FULLFOLD_DEVTOOLS_CMD",
        "FULLFOLD_UPDATE_API",
        "FULLFOLD_UPDATE_AUTODOWNLOAD",
    ):
        env.pop(key, None)
    base = work / "scenes" / scene
    home = base / "home"
    tmp = base / "tmp"
    logs = base / "logs"
    appdata = base / "appdata"
    localappdata = base / "localappdata"
    for d in (home, tmp, logs, appdata, localappdata):
        d.mkdir(parents=True, exist_ok=True)
    write_isolated_settings(appdata)
    env["APPDATA"] = str(appdata)
    env["LOCALAPPDATA"] = str(localappdata)
    env["USERPROFILE"] = str(home)
    env["HOME"] = str(home)
    env["TMPDIR"] = str(tmp)
    env["TEMP"] = str(tmp)
    env["TMP"] = str(tmp)
    env["FULLFOLD_LOG_DIR"] = str(logs)
    env["FULLFOLD_DEMO_LIB"] = str(lib)
    # 跳过联网检查更新，并让首屏固定落在「全部」，避免收件箱子集替换列表。
    env["FULLFOLD_PERF"] = "1"
    env["FULLFOLD_DEVTOOLS"] = spec
    env["FULLFOLD_DEVTOOLS_STATE"] = str(state)
    env["FULLFOLD_DEVTOOLS_CMD"] = str(cmd)
    return env


def windows_input_desktop_error() -> str | None:
    """`OpenInputDesktop` 校验交互桌面；锁屏/安全桌面直接给出明确错误。"""
    h = user32.OpenInputDesktop(0, False, 0x0100)  # DESKTOP_READOBJECTS
    if not h:
        return "OpenInputDesktop 失败：当前可能已锁屏或处于安全桌面，无法执行真实点击"
    try:
        need = wt.DWORD(0)
        user32.GetUserObjectInformationW(h, 2, None, 0, ctypes.byref(need))  # UOI_NAME
        if need.value > 0:
            buf = ctypes.create_unicode_buffer(need.value // 2 + 1)
            if user32.GetUserObjectInformationW(
                h, 2, buf, ctypes.sizeof(buf), ctypes.byref(need)
            ):
                if buf.value.lower() != "default":
                    return f"当前输入桌面为 {buf.value!r}（非 Default），疑似锁屏/安全桌面"
        return None
    finally:
        user32.CloseDesktop(h)


def windows_session_probe() -> str | None:
    """会话守卫：交互桌面 + 会话画面非纯色自检。返回 None 表示可以继续。"""
    err = windows_input_desktop_error()
    if err:
        return err
    try:
        from PIL import ImageGrab
    except ImportError:
        return None
    im = ImageGrab.grab()
    small = im.convert("RGB").resize((64, 40))
    colors = len(set(small.getdata()))
    if colors < 3:
        return f"会话画面近乎纯色（{colors} 色），疑似锁屏或合成未就绪"
    return None


def ensure_foreground(hwnd: int) -> bool:
    """置顶并抢前台；后台窗口会被系统节流，真实点击也可能落不到。"""
    HWND_TOPMOST = ctypes.c_void_p(2**64 - 1)
    user32.ShowWindow(hwnd, 9)  # SW_RESTORE
    user32.SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, 0x0001 | 0x0002)
    user32.SetForegroundWindow(hwnd)
    if user32.GetForegroundWindow() != hwnd:
        fg = user32.GetForegroundWindow()
        fg_tid = user32.GetWindowThreadProcessId(fg, None) if fg else 0
        cur_tid = kernel32.GetCurrentThreadId()
        if fg_tid:
            user32.AttachThreadInput(cur_tid, fg_tid, True)
        user32.SetForegroundWindow(hwnd)
        if fg_tid:
            user32.AttachThreadInput(cur_tid, fg_tid, False)
    time.sleep(0.3)
    return user32.GetForegroundWindow() == hwnd


def windows_click_screen(x: int, y: int) -> None:
    user32.SetCursorPos(int(x), int(y))
    time.sleep(0.06)
    down = _INPUT()
    down.type = 0
    down.mi = _MOUSEINPUT(0, 0, 0, 0x0002, 0, None)  # MOUSEEVENTF_LEFTDOWN
    up = _INPUT()
    up.type = 0
    up.mi = _MOUSEINPUT(0, 0, 0, 0x0004, 0, None)  # MOUSEEVENTF_LEFTUP
    user32.SendInput(1, ctypes.byref(down), ctypes.sizeof(_INPUT))
    time.sleep(0.05)
    user32.SendInput(1, ctypes.byref(up), ctypes.sizeof(_INPUT))


def windows_client_origin(hwnd: int) -> tuple[int, int]:
    pt = wt.POINT(0, 0)
    user32.ClientToScreen(hwnd, ctypes.byref(pt))
    return pt.x, pt.y


def _send_key(vk: int, up: bool, scan: int = 0, flags: int = 0) -> None:
    inp = _INPUT()
    inp.type = 1  # INPUT_KEYBOARD
    inp.ki = _KEYBDINPUT(
        vk, scan, flags | (KEYEVENTF_KEYUP if up else 0), 0, None
    )
    if user32.SendInput(1, ctypes.byref(inp), ctypes.sizeof(_INPUT)) != 1:
        raise RuntimeError("SendInput 键盘注入失败")


def windows_key_press(vk: int) -> None:
    """真实键盘单击（按下 + 抬起）。"""
    _send_key(vk, up=False)
    time.sleep(0.04)
    _send_key(vk, up=True)


def windows_ctrl_hotkey(vk: int) -> None:
    """真实 Ctrl+<vk> 组合键。"""
    _send_key(VK_CONTROL, up=False)
    time.sleep(0.03)
    windows_key_press(vk)
    _send_key(VK_CONTROL, up=True)


def windows_type_text(text: str) -> None:
    """按 Unicode 逐字键入（等价用户真实敲字，走 WM_CHAR 文本通道）。"""
    for ch in text:
        _send_key(0, up=False, scan=ord(ch), flags=KEYEVENTF_UNICODE)
        _send_key(0, up=True, scan=ord(ch), flags=KEYEVENTF_UNICODE)
        time.sleep(0.03)


def click_logical(win: dict, rect: list[float], scale: float) -> dict:
    """把逻辑像素矩形中心换算成屏幕物理坐标，执行真实鼠标点击。"""
    hwnd = win["id"]
    if not ensure_foreground(hwnd):
        raise RuntimeError("窗口无法置前（锁屏/其他全屏应用抢占），拒绝盲点")
    if user32.GetForegroundWindow() != hwnd:
        raise RuntimeError("点击前窗口不在前台，拒绝盲点")
    ox, oy = windows_client_origin(hwnd)
    cx = float(rect[0]) + max(float(rect[2]), 1.0) / 2.0
    cy = float(rect[1]) + max(float(rect[3]), 1.0) / 2.0
    x = ox + int(round(cx * scale))
    y = oy + int(round(cy * scale))
    windows_click_screen(x, y)
    return {"screen_x": x, "screen_y": y, "logical_x": cx, "logical_y": cy}


def park_mouse(win: dict) -> None:
    """点击后把鼠标挪到正文区域：避免悬停高亮/提示气泡进入截图。"""
    hwnd = win["id"]
    ox, oy = windows_client_origin(hwnd)
    rect = wt.RECT()
    user32.GetClientRect(hwnd, ctypes.byref(rect))
    w = rect.right - rect.left
    h = rect.bottom - rect.top
    user32.SetCursorPos(ox + int(w * 0.62), oy + int(h * 0.72))


def state_rect(state: dict, name: str) -> list[float] | None:
    rect = (state.get("rects") or {}).get(name)
    if not rect or len(rect) != 4:
        return None
    if rect[2] <= 0 or rect[3] <= 0:
        return None
    return [float(v) for v in rect]


def wait_state_where(
    state_path: Path,
    proc: subprocess.Popen,
    predicate,
    timeout: float,
    desc: str,
) -> dict:
    deadline = time.monotonic() + timeout
    last: dict | None = None
    while time.monotonic() < deadline:
        if proc.poll() is not None:
            raise RuntimeError(f"应用提前退出（exit={proc.returncode}）：{desc}")
        data = read_state(state_path)
        if data and data.get("pid") == proc.pid:
            last = data
            try:
                if predicate(data):
                    return data
            except (KeyError, TypeError, IndexError):
                pass
        time.sleep(0.08)
    snippet = json.dumps(last, ensure_ascii=False)[:600] if last else "<无状态>"
    raise TimeoutError(f"等待「{desc}」超时（{timeout}s）；最后状态：{snippet}")


def write_cmd(cmd_path: Path, seq: int, body: str) -> None:
    tmp = cmd_path.with_suffix(".tmp")
    tmp.write_text(f"seq={seq};{body}", encoding="utf-8")
    os.replace(tmp, cmd_path)


def wait_state_poking(
    state_path: Path,
    proc: subprocess.Popen,
    predicate,
    timeout: float,
    desc: str,
    poke,
    interval: float = 0.6,
) -> dict:
    """等待状态谓词成立；期间周期性发 noop 命令强制落盘最新状态。

    真实键盘操作（Esc / 空格 / 回车）不会主动触发状态重写，关闭动画等
    状态变化也没有后台消息；用 noop 命令把当前内存状态刷进状态文件。
    首次 poke 延后一个周期，避免盖掉调用方刚写入的命令（应用每 150ms 轮询）。
    """
    deadline = time.monotonic() + timeout
    last: dict | None = None
    last_poke = time.monotonic()
    while time.monotonic() < deadline:
        if proc.poll() is not None:
            raise RuntimeError(f"应用提前退出（exit={proc.returncode}）：{desc}")
        data = read_state(state_path)
        if data and data.get("pid") == proc.pid:
            last = data
            try:
                if predicate(data):
                    return data
            except (KeyError, TypeError, IndexError):
                pass
        now = time.monotonic()
        if now - last_poke >= interval:
            last_poke = now
            poke()
        time.sleep(0.08)
    snippet = json.dumps(last, ensure_ascii=False)[:600] if last else "<无状态>"
    raise TimeoutError(f"等待「{desc}」超时（{timeout}s）；最后状态：{snippet}")


def crop_logical(png_src: Path, rect: list[float], scale: float, png_dst: Path, pad: float = 10.0) -> dict:
    from PIL import Image

    im = Image.open(png_src)
    x0 = max(0, int((rect[0] - pad) * scale))
    y0 = max(0, int((rect[1] - pad) * scale))
    x1 = min(im.width, int((rect[0] + rect[2] + pad) * scale))
    y1 = min(im.height, int((rect[1] + rect[3] + pad) * scale))
    if x1 - x0 < 4 or y1 - y0 < 4:
        raise RuntimeError(f"裁片区域无效：{rect} scale={scale}")
    im.crop((x0, y0, x1, y1)).save(png_dst)
    return {"path": str(png_dst), "box": [x0, y0, x1, y1]}


def find_folder(state: dict, name: str) -> dict | None:
    for folder in state.get("folders") or []:
        if folder.get("name") == name:
            return folder
    return None


def shot(win: dict, png: Path) -> dict:
    png.unlink(missing_ok=True)
    info = windows_capture(win, png)
    info.update(check_png(png))
    info["path"] = str(png)
    return info


def run_real_scene(
    scene: dict,
    bin_path: Path,
    lib: Path,
    work: Path,
    out: Path,
    ids: dict,
    timeout: float,
    settle: float,
) -> dict:
    name = scene["name"]
    result: dict = {"name": name, "title": scene["title"], "ok": False, "shots": [], "checks": []}
    state_path = work / "state" / f"{name}.json"
    cmd_path = work / "cmd" / f"{name}.txt"
    state_path.parent.mkdir(parents=True, exist_ok=True)
    cmd_path.parent.mkdir(parents=True, exist_ok=True)
    state_path.unlink(missing_ok=True)
    write_cmd(cmd_path, 0, "noop=1")
    log_path = out / "logs" / f"{name}.log"
    log_path.parent.mkdir(parents=True, exist_ok=True)

    open_id = ids["snapshot_article"] if name == "10-real-reader-snapshot" else ids["start_article"]
    if name == "16-switch-items-stability":
        open_id = ids["switch_start"]
    if name == "18-real-gallery-quicklook-detail":
        spec = "space=gallery;open=first"
    elif name == "19-sidebar-filter-search":
        spec = "space=gallery"
    else:
        spec = f"space=clips;open={open_id}"
    env = real_env(work, name, lib, spec, state_path, cmd_path)
    log(f"\n▶ {name} · {scene['title']}")
    log(f"  spec: {spec}")

    seq = itertools.count(1)

    def poke() -> None:
        """强制应用把当前内存状态刷进状态文件（真实键盘操作不触发重写）。"""
        write_cmd(cmd_path, next(seq), "noop=1")
    proc = None
    try:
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
        win = windows_window(proc.pid, timeout=25.0)
        if not win:
            raise RuntimeError("未找到属于本进程的 Fullfold 窗口")
        result["window"] = win
        ensure_foreground(win["id"])

        st = wait_state_where(
            state_path,
            proc,
            lambda s: bool(s.get("reader_ready")) or s.get("space") != "clips",
            timeout,
            "阅读区就绪",
        )
        result["initial_state"] = {
            "counts": st.get("counts"),
            "reader_ready": st.get("reader_ready"),
            "nav": st.get("nav"),
            "total": st.get("total"),
        }
        scale = float(st.get("scale_factor") or 1.0)

        def check(ok: bool, msg: str) -> None:
            result["checks"].append({"ok": bool(ok), "msg": msg})
            if not ok:
                raise RuntimeError(msg)

        def add_shot(png: Path) -> dict:
            info = shot(win, png)
            result["shots"].append(info)
            return info

        if name == "10-real-reader-snapshot":
            st = wait_state_where(
                state_path,
                proc,
                lambda s: s.get("reader_item") == open_id and s.get("reader_has_snapshot"),
                timeout,
                "含快照文章就绪",
            )
            check(st.get("clip_reader") == open_id, "打开的条目应为扫描出的快照文章")
            write_cmd(cmd_path, next(seq), "view=snapshot")
            st = wait_state_where(
                state_path,
                proc,
                lambda s: s.get("reader_view") == "snapshot"
                and str(s.get("snapshot_state", "")).startswith("Ready"),
                20.0,
                "网页快照视图就绪",
            )
            check(st.get("popup") is None, "不应残留弹窗")
            check(st.get("overlay") is None, "不应残留浮层")
            check(st.get("context_menu") is None, "不应残留右键菜单")
            check(not st.get("inspector_open"), "快照场景中信息面板应保持收起")
            time.sleep(max(settle, 0.8))
            info = add_shot(out / f"{name}.png")
            check(info["width"] >= 800 and info["height"] >= 500, "整窗截图尺寸正常")
            header = state_rect(st, "reader_header")
            check(header is not None, "reader_header 探针缺失")
            check(abs(header[3] - 52.0) <= 2.0, f"阅读顶栏高度应为 52（实际 {header[3]}）")
            result["final_state"] = {
                "reader_view": st.get("reader_view"),
                "snapshot_state": st.get("snapshot_state"),
                "opened": st.get("opened"),
            }

        elif name == "15-inspector-toggle-adjacency":
            st = wait_state_where(
                state_path,
                proc,
                lambda s: s.get("reader_ready") and s.get("reader_item") == open_id,
                timeout,
                "文章渲染完成",
            )
            check(not st.get("inspector_open"), "初始状态信息面板应为收起")
            check(st.get("reader_article") is True, "场景 15 应打开真实文章")
            toggle = state_rect(st, "inspector_toggle")
            header = state_rect(st, "reader_header")
            check(toggle is not None, "inspector_toggle 探针缺失")
            check(header is not None, "reader_header 探针缺失")
            check(
                header[1] - 1 <= toggle[1] and toggle[1] + toggle[3] <= header[1] + header[3] + 1,
                f"信息开关应位于阅读顶栏内（header={header} toggle={toggle}）",
            )
            viewport = st.get("viewport") or {}
            vw = float(viewport.get("w", 0))
            vh = float(viewport.get("h", 0))
            check(
                toggle[0] + toggle[2] >= vw * 0.55,
                "信息开关应位于顶栏右侧区域",
            )
            closed_toggle = list(toggle)
            closed_reader = state_rect(st, "reader_pane")
            check(closed_reader is not None, "reader_pane 探针缺失")
            check(
                closed_reader[0] + closed_reader[2] >= vw - 2.0,
                f"收起时阅读区应铺满窗口右缘（reader={closed_reader} vw={vw}）",
            )
            result["click_toggle"] = click_logical(win, toggle, scale)
            park_mouse(win)

            def panel_open(s: dict) -> bool:
                panel = state_rect(s, "inspector_panel")
                return bool(
                    s.get("inspector_open")
                    and panel is not None
                    and panel[2] > 250.0
                )

            wait_state_where(state_path, proc, panel_open, 12.0, "信息面板展开完成")
            # 弹簧动画约 400ms：等落定后补一条 noop 命令，强制把最终几何写进状态文件。
            time.sleep(0.6)
            write_cmd(cmd_path, next(seq), "noop=1")
            st = wait_state_where(
                state_path,
                proc,
                lambda s: state_rect(s, "inspector_panel") is not None
                and state_rect(s, "inspector_panel")[2] >= 300.0,
                6.0,
                "信息面板完全展开",
            )
            panel = state_rect(st, "inspector_panel")
            close = state_rect(st, "inspector_close")
            reader = state_rect(st, "reader_pane")
            toggle_open = state_rect(st, "inspector_toggle")
            check(
                close is None,
                "右侧信息栏顶栏只保留「信息」标题，不应再渲染圆圈 × 关闭按钮",
            )
            check(reader is not None, "展开后 reader_pane 探针缺失")
            check(toggle_open is not None, "展开后 inspector_toggle 探针缺失")
            check(panel[1] <= 2.0, f"面板应贴顶（top={panel[1]}）")
            check(abs(panel[1] + panel[3] - vh) <= 2.0, "面板应铺满窗口高度")
            check(panel[0] + panel[2] >= vw - 2.0, "面板应贴窗口右缘")
            # 方案 A 硬断言：信息栏是并排分栏，展开后阅读区右边界必须不越过信息栏左边界。
            check(
                reader[0] + reader[2] <= panel[0] + 1.0,
                f"展开后阅读区右边界必须 ≤ 信息栏左边界，零遮挡（reader={reader} panel={panel}）",
            )
            check(
                panel[0] - (reader[0] + reader[2]) <= 8.0,
                f"阅读区与信息栏应相邻无缝（reader={reader} panel={panel}）",
            )
            check(
                toggle_open[0] + toggle_open[2] <= panel[0] + 1.0,
                f"展开后 [|] 开关不得被信息栏遮挡（toggle={toggle_open} panel={panel}）",
            )
            check(
                toggle_open[0] < closed_toggle[0] - 1.0,
                "展开后阅读区收缩，[|] 开关应随顶栏左移而非被浮层盖住",
            )
            check(
                panel[1] <= toggle_open[1] <= panel[1] + 60.0,
                "开关应与面板顶部同带（无跨栏割裂）",
            )
            # 文章信息栏精简：无封面不渲染预览灰框，且不显示图库专属色板区块。
            if not ids.get("start_article_has_cover"):
                check(
                    state_rect(st, "inspector_preview") is None,
                    "无封面文章不应渲染预览占位灰框",
                )
            check(
                state_rect(st, "inspector_palette") is None,
                "文章信息栏不应出现图库专属色板区块",
            )
            time.sleep(max(settle, 0.5))
            add_shot(out / f"{name}-open.png")
            # 真实鼠标再次点击顶栏 [|] 开关收合信息栏（不再依赖面板内圆圈 ×）。
            check(toggle_open is not None, "展开后缺少可点击的 inspector_toggle")
            result["click_toggle_close"] = click_logical(win, toggle_open, scale)
            park_mouse(win)
            wait_state_where(
                state_path, proc, lambda s: s.get("inspector_open") is False, 12.0, "信息面板收起"
            )
            time.sleep(0.6)
            write_cmd(cmd_path, next(seq), "noop=1")
            st_after = wait_state_where(
                state_path,
                proc,
                lambda s: state_rect(s, "reader_pane") is not None
                and abs(state_rect(s, "reader_pane")[2] - closed_reader[2]) <= 2.0,
                6.0,
                "阅读区恢复全宽",
            )
            time.sleep(max(settle, 0.5))
            add_shot(out / f"{name}-closed.png")
            toggle_after = state_rect(st_after, "inspector_toggle")
            check(toggle_after is not None, "收起后开关探针应仍存在")
            check(
                abs(toggle_after[0] - closed_toggle[0]) <= 1.0
                and abs(toggle_after[1] - closed_toggle[1]) <= 1.0,
                "收起后开关应回到原位（顶栏恢复全宽）",
            )
            reader_after = state_rect(st_after, "reader_pane")
            check(reader_after is not None, "收起后 reader_pane 探针应仍存在")
            check(
                reader_after[0] + reader_after[2] >= vw - 2.0,
                "收起后阅读区应重新铺满窗口右缘",
            )
            result["panel_rect"] = panel
            result["toggle_open_rect"] = toggle_open
            result["final_state"] = {"inspector_open": st_after.get("inspector_open")}

        elif name == "16-switch-items-stability":
            chain = ids["switch_chain"]
            st = wait_state_where(
                state_path,
                proc,
                lambda s: s.get("reader_ready") and s.get("reader_item") == open_id,
                timeout,
                "首篇文章渲染完成",
            )
            toggle = state_rect(st, "inspector_toggle")
            check(toggle is not None, "inspector_toggle 探针缺失")
            click_logical(win, toggle, scale)
            park_mouse(win)
            wait_state_where(
                state_path,
                proc,
                lambda s: s.get("inspector_open") and state_rect(s, "inspector_panel") is not None,
                12.0,
                "信息面板展开",
            )
            visited = [open_id]
            for step, expected in enumerate(chain, start=1):
                write_cmd(cmd_path, next(seq), "next=1")
                st = wait_state_where(
                    state_path,
                    proc,
                    lambda s, exp=expected: s.get("clip_reader") == exp
                    and s.get("reader_item") == exp,
                    15.0,
                    f"切换到第 {step} 篇（{expected}）",
                )
                check(st.get("reader_ready") is True, f"第 {step} 篇应完成渲染")
                check(st.get("inspector_open") is True, f"切到第 {step} 篇时信息面板应保持展开")
                visited.append(expected)
                time.sleep(max(settle, 0.4))
                add_shot(out / f"{name}-{step}.png")
            check(len(set(visited)) == len(visited), "3 次切换应落在不同条目")
            result["visited"] = visited
            result["final_state"] = {"clip_reader": st.get("clip_reader"), "total": st.get("total")}

        elif name == "17-switch-library-ascii":
            st = wait_state_where(
                state_path,
                proc,
                lambda s: bool(s.get("reader_ready")) and s.get("reader_item") == open_id,
                timeout,
                "主界面文章渲染完成",
            )
            check(st.get("theme") == "light", "场景 17 开局应为浅色主题")
            check(st.get("welcome_open") is not True, "初始不应残留切换图库页")
            write_cmd(cmd_path, next(seq), "welcome=switch")
            st = wait_state_poking(
                state_path,
                proc,
                lambda s: s.get("welcome_open") is True,
                timeout,
                "切换图库 ASCII 整页打开",
                poke,
            )
            check(st.get("welcome_can_cancel") is True, "切换模式应允许 Esc 关闭（can_cancel=true）")
            time.sleep(max(settle, 0.6))
            light = add_shot(out / f"{name}-light.png")
            check(light["width"] >= 800 and light["height"] >= 500, "浅色整窗截图尺寸正常")

            write_cmd(cmd_path, next(seq), "theme=dark")
            st = wait_state_poking(
                state_path,
                proc,
                lambda s: s.get("theme") == "dark" and s.get("welcome_open") is True,
                timeout,
                "切换图库页深色主题生效",
                poke,
            )
            time.sleep(max(settle, 0.5))
            dark = add_shot(out / f"{name}-dark.png")
            check(dark["width"] >= 800 and dark["height"] >= 500, "深色整窗截图尺寸正常")
            # 两张截图必须不同：深色页应以暗色画布渲染（平均亮度显著更低）。
            light_luma = mean_luma(Path(light["path"]))
            dark_luma = mean_luma(Path(dark["path"]))
            if light_luma is not None and dark_luma is not None:
                check(
                    dark_luma < light_luma - 10.0,
                    f"深色页应明显更暗（light={light_luma:.1f} dark={dark_luma:.1f}）",
                )

            # 真实键盘 Esc：关闭切换页并回到主界面。
            windows_key_press(VK_ESCAPE)
            st = wait_state_poking(
                state_path,
                proc,
                lambda s: s.get("welcome_open") is False,
                timeout,
                "Esc 关闭切换图库页",
                poke,
            )
            check(st.get("space") == "clips", "关闭后应回到剪藏主界面")
            check(st.get("reader_ready") is True, "关闭后主界面文章应仍在")
            time.sleep(max(settle, 0.5))
            add_shot(out / f"{name}-back.png")
            result["final_state"] = {
                "welcome_open": st.get("welcome_open"),
                "space": st.get("space"),
                "theme": st.get("theme"),
            }

        elif name == "18-real-gallery-quicklook-detail":
            gallery_total = int(ids.get("gallery_total") or 0)
            st = wait_state_where(
                state_path,
                proc,
                lambda s: s.get("space") == "gallery"
                and int(s.get("total", 0)) >= 5
                and int(s.get("selection", 0)) == 1
                and bool(s.get("opened")),
                timeout,
                "真实图库网格加载",
            )
            total = int(st.get("total"))
            check(total >= 5, f"真实图库应加载至少 5 张图片（实际 {total}）")
            if gallery_total:
                check(total == gallery_total, f"图库总览数量应与磁盘扫描一致（{total} != {gallery_total}）")
            check(st.get("view_mode") == "waterfall", "图库默认应为瀑布流视图")
            first_id = st.get("opened")
            check(bool(first_id), "应已选中第一张真实图片")
            check(st.get("inspector_open") is True, "图库信息栏默认应展开")

            # 长库名防撞：标题文字节点右边界必须留出间距，绝不压住「收起侧栏」按钮。
            title = state_rect(st, "sidebar_title")
            collapse_btn = state_rect(st, "sidebar_collapse_btn")
            check(title is not None, "sidebar_title 探针缺失")
            check(collapse_btn is not None, "sidebar_collapse_btn 探针缺失")
            check(title[2] >= 20.0, f"侧栏标题应有可见宽度（title={title}）")
            check(
                title[0] + title[2] <= collapse_btn[0] - 2.0,
                f"长库名不得压住收起侧栏按钮：title={title} collapse_btn={collapse_btn}",
            )
            check(
                abs(collapse_btn[2] - 28.0) <= 2.0,
                f"收起侧栏按钮宽度应为 28 逻辑 px（实际 {collapse_btn[2]}）",
            )
            time.sleep(max(settle, 0.6))
            add_shot(out / f"{name}-gallery.png")

            # 真实键盘 Space：打开真实图片快看浮层。
            windows_key_press(VK_SPACE)
            st = wait_state_poking(
                state_path,
                proc,
                lambda s: s.get("overlay") == "quicklook" and s.get("overlay_item") == first_id,
                timeout,
                "空格打开快看浮层",
                poke,
            )
            check(st.get("welcome_open") is not True, "快看时不应叠加切换图库页")
            time.sleep(max(settle, 0.6))
            add_shot(out / f"{name}-quicklook.png")

            # 真实键盘 Enter：快看进入内嵌详情页，信息栏保持可见。
            windows_key_press(VK_RETURN)
            st = wait_state_poking(
                state_path,
                proc,
                lambda s: s.get("overlay") == "detail" and s.get("overlay_item") == first_id,
                timeout,
                "进入真实图片详情页",
                poke,
            )
            panel = state_rect(st, "inspector_panel")
            check(st.get("inspector_open") is True, "详情页信息栏应可见")
            check(panel is not None, "详情页 inspector_panel 探针缺失")
            check(panel[2] >= 250.0, f"详情页信息栏宽度应正常（panel={panel}）")
            viewport = st.get("viewport") or {}
            check(
                panel[0] + panel[2] >= float(viewport.get("w", 0)) - 2.0,
                f"详情页信息栏应贴窗口右缘（panel={panel}）",
            )
            time.sleep(max(settle, 0.7))
            add_shot(out / f"{name}-detail.png")

            # 真实键盘 Esc：关闭详情回到网格。
            windows_key_press(VK_ESCAPE)
            st = wait_state_poking(
                state_path,
                proc,
                lambda s: s.get("overlay") is None and s.get("space") == "gallery",
                timeout,
                "Esc 关闭详情回到图库",
                poke,
            )
            check(int(st.get("total", 0)) == total, "关闭详情后图库数量不应变化")
            result["gallery"] = {
                "total": total,
                "first_id": first_id,
                "title_rect": title,
                "add_rect": add_btn,
                "panel_rect": panel,
            }
            result["final_state"] = {"overlay": st.get("overlay"), "space": st.get("space")}

        elif name == "19-sidebar-filter-search":
            gallery_total = int(ids.get("gallery_total") or 0)
            keyword = ids.get("search_token") or ""
            expected = int(ids.get("search_expected") or 0)
            check(bool(keyword), "缺少图库搜索关键词（真实库无可用图片？）")
            st = wait_state_where(
                state_path,
                proc,
                lambda s: s.get("space") == "gallery" and int(s.get("total", 0)) >= 5,
                timeout,
                "真实图库网格加载",
            )
            total0 = int(st.get("total"))
            if gallery_total:
                check(total0 == gallery_total, f"搜索前图库数量应一致（{total0} != {gallery_total}）")
            check(
                0 < expected < total0,
                f"关键词 {keyword!r} 命中数应介于 1..{total0 - 1}（实际 {expected}）",
            )
            check(st.get("search_open") is not True, "初始不应打开搜索栏")
            check(st.get("search") is None, "初始不应残留搜索词")

            # 真实 Ctrl+F 打开搜索栏并聚焦输入框。
            windows_ctrl_hotkey(ord("F"))
            st = wait_state_poking(
                state_path,
                proc,
                lambda s: s.get("search_open") is True,
                timeout,
                "Ctrl+F 打开搜索栏",
                poke,
            )
            # 真实键入关键词（Unicode 文本通道）。
            windows_type_text(keyword)
            st = wait_state_poking(
                state_path,
                proc,
                lambda s: (s.get("search") or "").lower() == keyword
                and int(s.get("total", -1)) == expected,
                timeout,
                "关键词过滤命中",
                poke,
            )
            check(int(st.get("total", -1)) == expected, "搜索结果数应与磁盘扫描一致")
            time.sleep(max(settle, 0.5))
            add_shot(out / f"{name}-filtered.png")

            # Esc：收起搜索栏；若单次 Esc 已清空搜索则直接验证恢复，否则再按一次 Esc 清空。
            windows_key_press(VK_ESCAPE)
            st = wait_state_poking(
                state_path,
                proc,
                lambda s: s.get("search_open") is False,
                timeout,
                "Esc 收起搜索栏",
                poke,
            )
            if (st.get("search") or "") != "" or int(st.get("total", -1)) != total0:
                windows_key_press(VK_ESCAPE)
                st = wait_state_poking(
                    state_path,
                    proc,
                    lambda s: (s.get("search") or "") == "" and int(s.get("total", -1)) == total0,
                    timeout,
                    "Esc 清空搜索并恢复列表",
                    poke,
                )
            check((st.get("search") or "") == "", "Esc 后搜索词应已清空")
            check(int(st.get("total", -1)) == total0, "清空搜索后列表应恢复")
            time.sleep(max(settle, 0.4))
            add_shot(out / f"{name}-restored.png")
            result["search"] = {
                "keyword": keyword,
                "matches": expected,
                "total_before": total0,
            }
            result["final_state"] = {"search": st.get("search"), "total": st.get("total")}

        elif name == "11-inbox-move-decrement":
            st = wait_state_where(
                state_path,
                proc,
                lambda s: s.get("reader_ready") and find_folder(s, E2E_FOLDER) is not None,
                timeout,
                "侧栏计数与文件夹就绪",
            )
            counts = st.get("counts") or {}
            n0 = int(counts.get("inbox", 0))
            folder = find_folder(st, E2E_FOLDER)
            check(folder is not None, f"隔离副本中应有 {E2E_FOLDER} 文件夹")
            c0 = int(folder.get("item_count", 0))
            check(n0 >= 1, f"真实库收件箱为空（inbox={n0}），无法验证「移入后计数递减」")
            inbox_row = state_rect(st, "sidebar_inbox_row")
            check(inbox_row is not None, "sidebar_inbox_row 探针缺失")
            before = add_shot(out / f"{name}-before.png")
            crop = crop_logical(
                Path(before["path"]),
                [0.0, inbox_row[1] - 150.0, inbox_row[0] + inbox_row[2] + 40.0, 260.0],
                scale,
                out / f"{name}-before-sidebar.png",
            )
            result.setdefault("crops", []).append(crop)

            result["click_inbox"] = click_logical(win, inbox_row, scale)
            park_mouse(win)
            expected_inbox_articles = int(ids["inbox_article_count"])
            st = wait_state_where(
                state_path,
                proc,
                lambda s: s.get("nav") == "inbox" and int(s.get("total", -1)) == expected_inbox_articles,
                20.0,
                "收件箱列表加载",
            )
            check(
                int((st.get("counts") or {}).get("inbox", -1)) == n0,
                "进入收件箱后计数不应变化",
            )
            write_cmd(cmd_path, next(seq), f"move=first:{E2E_FOLDER}")
            st = wait_state_where(
                state_path,
                proc,
                lambda s: int((s.get("counts") or {}).get("inbox", -1)) == n0 - 1
                and find_folder(s, E2E_FOLDER) is not None
                and int(find_folder(s, E2E_FOLDER).get("item_count", -1)) == c0 + 1,
                20.0,
                "收件箱计数 -1 且目标文件夹 +1",
            )
            check(not st.get("dev_action_error"), f"移动动作错误：{st.get('dev_action_error')}")
            time.sleep(max(settle, 0.6))
            after = add_shot(out / f"{name}-after.png")
            crop = crop_logical(
                Path(after["path"]),
                [0.0, inbox_row[1] - 150.0, inbox_row[0] + inbox_row[2] + 40.0, 260.0],
                scale,
                out / f"{name}-after-sidebar.png",
            )
            result.setdefault("crops", []).append(crop)
            result["counts_before"] = {"inbox": n0, "folder": c0}
            result["counts_after"] = {
                "inbox": int((st.get("counts") or {}).get("inbox", -1)),
                "folder": int(find_folder(st, E2E_FOLDER).get("item_count", -1)),
            }

        if proc.poll() is not None:
            raise RuntimeError(f"应用在场景收尾时退出（exit={proc.returncode}）")
        result["ok"] = True
        log(f"  ✓ 场景通过 · {len(result['shots'])} 张截图")
    except Exception as exc:
        result["ok"] = False
        result["error"] = str(exc)
        log(f"  ✗ {exc}")
    finally:
        if proc is not None:
            terminate_process(proc)
    if log_path.is_file():
        text = log_path.read_text(encoding="utf-8", errors="replace")
        if "panicked at" in text or "thread 'main' panicked" in text:
            result["ok"] = False
            result["error"] = (result.get("error", "") + "；日志出现 panic").strip("；")
            log("  ✗ 日志出现 panic")
        result["log_tail"] = tail(log_path)
    result["state_file"] = str(state_path)
    return result


def write_real_summary(out: Path, summary: dict) -> None:
    manifest = {
        "profile": "real",
        "generated_at": summary["finished_at"],
        "platform": summary["platform"],
        "git": summary["git"],
        "binary": summary["binary"],
        "real_library": summary["real_library"],
        "isolated_library": summary["isolated_library"],
        "guard": summary["guard"],
        "scenes": summary["scenes"],
        "failures": summary["failures"],
    }
    (out / "manifest.json").write_text(
        json.dumps(manifest, ensure_ascii=False, indent=2), encoding="utf-8"
    )
    lines = ["# Fullfold 真窗口 E2E（真实库 · 7 大核心场景）", ""]
    lines.append(f"- 平台：`{summary['platform']}`")
    lines.append(f"- 提交：`{summary['git']['commit']}`（{summary['git']['branch']}）")
    lines.append(f"- 二进制：`{summary['binary']['path']}`")
    lines.append(f"- 真实库（只读来源）：`{summary['real_library']}`")
    lines.append(f"- 隔离副本：`{summary['isolated_library']}`")
    guard = summary["guard"]
    lines.append(
        f"- 正式设置目录未改动：{'是' if guard['settings_unchanged'] else '否'}"
        f"；正式库未改动：{'是' if guard['library_unchanged'] else '否'}"
    )
    lines.append("")
    lines.append("| 场景 | 结果 | 截图 |")
    lines.append("|---|---|---|")
    for scene in summary["scenes"]:
        mark = "通过" if scene.get("ok") else "失败"
        shots = "<br>".join(f"`{s['path']}`" for s in scene.get("shots", []))
        lines.append(f"| {scene['name']} · {scene['title']} | {mark} | {shots} |")
    crops = [c for scene in summary["scenes"] for c in scene.get("crops", [])]
    if crops:
        lines.append("")
        lines.append("## 关键裁片")
        for crop in crops:
            lines.append(f"- `{crop['path']}`（box={crop['box']}）")
    if summary["failures"]:
        lines.append("")
        lines.append("## 失败")
        for failure in summary["failures"]:
            lines.append(f"- {failure}")
    (out / "summary.md").write_text("\n".join(lines) + "\n", encoding="utf-8")


def run_real_profile(args) -> int:
    if not IS_WIN:
        print("--profile real 目前只实现 Windows 真窗口链路", file=sys.stderr)
        return 2

    if args.library is not None and args.use_real_library:
        print("--library 与 --use-real-library 只能二选一", file=sys.stderr)
        return 2
    if args.library is not None:
        real_lib = Path(args.library).expanduser().resolve()
    elif args.use_real_library:
        last = read_release_last_library()
        if not last:
            print(
                f"无法从 {release_settings_file()} 读取 last 字段（文件不存在或未设置）",
                file=sys.stderr,
            )
            return 2
        real_lib = Path(last).expanduser()
    else:
        print("--profile real 需要 --library <path> 或 --use-real-library", file=sys.stderr)
        return 2
    if not real_lib.is_dir():
        print(f"真实库目录不存在：{real_lib}", file=sys.stderr)
        return 2

    err = windows_session_probe()
    if err:
        print(f"✗ 会话不可用：{err}", file=sys.stderr)
        return 2

    out = args.out_dir
    out.mkdir(parents=True, exist_ok=True)
    (out / "logs").mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix="fullfold-e2e-p1-work-"))
    started = time.time()
    failures: list[str] = []
    results: list[dict] = []

    settings_before = user_settings_snapshot()
    lib_before = library_manifest(real_lib)
    lib = work / LONG_LIB_NAME

    try:
        log(f"Fullfold 真窗口 E2E（real）· 真实库 {real_lib}")
        log(f"隔离工作目录：{work}")
        build_app(out / "build.log", args.skip_build, args.bin)
        log("[1/4] 复制真实库为隔离副本（排除配对 token 与可重建缓存）…")
        copy_real_library(real_lib, lib)
        folder_id = ensure_e2e_folder(lib)
        articles = scan_active_articles(lib)
        if not articles:
            raise SystemExit("隔离副本里没有任何未归档文章，无法执行阅读器场景")
        log(f"[2/4] 扫描到 {len(articles)} 篇活跃文章；E2E 文件夹 {folder_id}")

        with_snapshot = [a for a in articles if a["has_snapshot"]]
        snapshot_article = with_snapshot[0]["id"] if with_snapshot else articles[0]["id"]
        if not with_snapshot:
            failures.append("真实库没有含 snapshot.html 的活跃文章，场景 10 将失败")
        # 场景 15 优先选无封面文章，用硬断言验证「无封面不渲染预览灰框」。
        no_cover = [a for a in articles if not a["has_cover"]]
        start_article = no_cover[0] if no_cover else articles[0]
        if len(articles) >= 4:
            switch_start_ix = min(3, len(articles) - 4)
            switch_chain = [
                articles[switch_start_ix + k]["id"] for k in (1, 2, 3)
            ]
            switch_start = articles[switch_start_ix]["id"]
        else:
            switch_chain = [a["id"] for a in articles[1:]]
            switch_start = articles[0]["id"]
        inbox_article_count = sum(1 for a in articles if a["status"] == "inbox")
        gallery = scan_gallery_images(lib)
        if not gallery:
            failures.append("真实库没有任何活跃图片，场景 18 / 19 将失败")
        search_token, search_hits = ("", 0)
        if len(gallery) >= 2:
            try:
                search_token, search_hits = pick_search_keyword(gallery)
            except RuntimeError as exc:
                failures.append(str(exc))
        ids = {
            "snapshot_article": snapshot_article,
            "start_article": start_article["id"],
            "start_article_has_cover": start_article["has_cover"],
            "switch_start": switch_start,
            "switch_chain": switch_chain,
            "inbox_article_count": inbox_article_count,
            "gallery_total": len(gallery),
            "search_token": search_token,
            "search_expected": search_hits,
        }
        log(
            f"[3/4] 场景选材：快照文章={snapshot_article} 切换起点={switch_start} "
            f"收件箱文章={inbox_article_count} 图库图片={len(gallery)} "
            f"搜索词={search_token!r}({search_hits})"
        )
        if len(switch_chain) < 3:
            failures.append(f"活跃文章不足 4 篇（{len(articles)}），场景 16 无法连续切换 3 篇")

        by_name = {s["name"]: s for s in REAL_SCENES}
        selected = [s.strip() for s in args.scenes.split(",") if s.strip()]
        order = [n for n in REAL_RUN_ORDER if not selected or n in selected]
        if not order:
            raise SystemExit(f"没有匹配的真实场景：{args.scenes}")
        # 首次打开隔离副本要重建索引（大库可能十几秒），real 场景放宽默认等待上限。
        scene_timeout = max(args.timeout, 90.0)
        for name in order:
            results.append(
                run_real_scene(
                    by_name[name],
                    args.bin,
                    lib,
                    work,
                    out,
                    ids,
                    scene_timeout,
                    args.settle,
                )
            )

        settings_after = user_settings_snapshot()
        lib_after = library_manifest(real_lib)
        guard = {
            "settings_unchanged": settings_before == settings_after,
            "library_unchanged": lib_before == lib_after,
            "library_files": (lib_before or {}).get("files"),
        }
        if not guard["settings_unchanged"]:
            failures.append("正式设置目录文件被改写")
        if not guard["library_unchanged"]:
            failures.append("正式库文件被改写")

        for result in results:
            if not result.get("ok"):
                failures.append(f"{result['name']}: {result.get('error', '未知失败')}")

        git_commit = subprocess.run(
            ["git", "rev-parse", "HEAD"], cwd=ROOT, capture_output=True, text=True
        ).stdout.strip()
        git_branch = subprocess.run(
            ["git", "rev-parse", "--abbrev-ref", "HEAD"], cwd=ROOT, capture_output=True, text=True
        ).stdout.strip()
        summary = {
            "started_at": time.strftime("%Y-%m-%dT%H:%M:%S%z", time.localtime(started)),
            "finished_at": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
            "seconds": round(time.time() - started, 1),
            "platform": sys.platform,
            "git": {"commit": git_commit, "branch": git_branch},
            "binary": {
                "path": str(args.bin),
                "sha256": sha256_file(args.bin),
                "bytes": args.bin.stat().st_size if args.bin.is_file() else None,
            },
            "real_library": str(real_lib),
            "isolated_library": str(lib),
            "out_dir": str(out),
            "guard": guard,
            "scenes": results,
            "failures": failures,
        }
        write_real_summary(out, summary)

        log("\n" + "=" * 60)
        for result in results:
            mark = "✓" if result.get("ok") else "✗"
            log(f"  {mark} {result['name']} · {result['title']}")
            for info in result.get("shots", []):
                log(f"      {info['path']}")
        log("=" * 60)
        log(f"正式设置目录未改动：{'是' if guard['settings_unchanged'] else '否'}")
        log(f"正式库未改动：{'是' if guard['library_unchanged'] else '否'}")
        log(f"汇总：{out / 'summary.md'} · {out / 'manifest.json'}")
        if failures:
            log("\n失败：")
            for failure in failures:
                log(f"  - {failure}")
            return 1
        log(f"\n✅ {len(results)} 个真实场景全部通过，用时 {time.time() - started:.1f}s")
        return 0
    except Exception as exc:
        log(f"\n✗ 真窗口 E2E 未完成：{exc}")
        return 1
    finally:
        if args.keep_work:
            log(f"隔离工作目录保留：{work}")
        else:
            shutil.rmtree(work, ignore_errors=True)


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Fullfold 真窗口 GUI 冒烟与截图")
    parser.add_argument(
        "--profile",
        choices=["showcase", "real"],
        default="showcase",
        help="showcase=演示库启动规格（默认）；real=真实库隔离副本 + 真实鼠标点击 E2E（Windows）",
    )
    parser.add_argument("--out-dir", type=Path, default=DEFAULT_OUT, help="截图与报告目录")
    parser.add_argument("--bin", type=Path, default=BIN, help="已构建的 fullfold 二进制")
    parser.add_argument("--skip-build", action="store_true", help="跳过 cargo build / 演示库生成")
    parser.add_argument("--lib", type=Path, default=None, help="复用已有演示库（需 --skip-build）")
    parser.add_argument("--library", type=Path, default=None, help="真实库路径（--profile real，会复制隔离副本）")
    parser.add_argument(
        "--use-real-library",
        action="store_true",
        help="只读 %%APPDATA%%\\fullfold\\settings.json 的 last 字段作为真实库（--profile real）",
    )
    parser.add_argument("--scenes", default="", help="只跑指定场景，逗号分隔")
    parser.add_argument("--settle", type=float, default=0.5, help="截图前额外等待秒数")
    parser.add_argument("--timeout", type=float, default=60.0, help="单场景状态等待上限秒数")
    parser.add_argument("--keep-work", action="store_true", help="保留隔离工作目录供排查")
    args = parser.parse_args(argv)

    if args.profile == "real":
        return run_real_profile(args)

    if not (IS_WIN or IS_MAC):
        print(
            f"暂不支持当前平台：{sys.platform}（真窗口截图仅实现 macOS / Windows）",
            file=sys.stderr,
        )
        return 2

    out = args.out_dir
    out.mkdir(parents=True, exist_ok=True)
    logs = out / "logs"
    logs.mkdir(parents=True, exist_ok=True)

    selected = [s.strip() for s in args.scenes.split(",") if s.strip()]
    scenes = [s for s in SCENES if not selected or s["name"] in selected]
    if not scenes:
        print(f"没有匹配的场景：{args.scenes}", file=sys.stderr)
        return 2

    work = Path(tempfile.mkdtemp(prefix="fullfold-gui-smoke-work-"))
    started = time.time()
    failures: list[str] = []
    results: list[dict] = []
    guard_before = user_settings_snapshot()
    helper: Path | None = None

    try:
        log(f"Fullfold GUI 冒烟 · {len(scenes)} 个场景 · 证据目录 {out}")
        log(f"隔离工作目录：{work}")

        # 锁屏会暂停窗口合成，应用不会继续渲染，状态永远等不到 settled；
        # 在构建前明确拦截，避免每个场景空等 60s 才报超时。
        if IS_MAC and not mac_screen_ready():
            log(
                "✗ macOS 屏幕已锁定：锁屏时系统暂停窗口合成，真窗口无法继续渲染；"
                "请解锁屏幕后重跑。"
            )
            return 2

        if args.skip_build:
            lib = args.lib
            if lib is None:
                raise SystemExit("--skip-build 需要同时用 --lib 指定已存在的演示库")
            if not Path(lib).is_dir():
                raise SystemExit(f"演示库不存在：{lib}")
        else:
            log("\n[1/3] 构建带 devtools 的应用 …")
            build_app(out / "build.log", skip_build=False, bin_path=args.bin)
            log("[2/3] 生成隔离演示库 …")
            lib = generate_demo_lib(work, out / "build.log")
        window_bounds = secondary_screen_bounds()
        if window_bounds:
            log(
                "副屏放置：屏幕 [%d,%d %dx%d] -> 窗口 (%d,%d) %dx%d"
                % (
                    *window_bounds["screen"],
                    window_bounds["x"],
                    window_bounds["y"],
                    window_bounds["w"],
                    window_bounds["h"],
                )
            )
        else:
            log("副屏放置：未检测到可用副屏，窗口按默认居中显示")
        log("[3/3] 逐场景启动真窗口 …")

        if IS_MAC:
            try:
                helper = compile_mac_helper(work)
            except Exception as exc:
                raise SystemExit(
                    "编译 macOS 窗口辅助工具失败（需要 Xcode Command Line Tools：xcode-select --install）："
                    f"{exc}"
                )

        for scene in scenes:
            results.append(
                run_scene(
                    scene,
                    args.bin,
                    Path(lib),
                    work,
                    out,
                    helper,
                    args.settle,
                    args.timeout,
                    window_bounds,
                )
            )

        guard_after = user_settings_snapshot()
        guard_ok = guard_before == guard_after
        if not guard_ok:
            failures.append("用户真实设置目录文件被改写")

        for result in results:
            if not result.get("ok"):
                failures.append(f"{result['name']}: {result.get('error', '未知失败')}")

        git_commit = subprocess.run(
            ["git", "rev-parse", "HEAD"], cwd=ROOT, capture_output=True, text=True
        ).stdout.strip()
        git_branch = subprocess.run(
            ["git", "rev-parse", "--abbrev-ref", "HEAD"],
            cwd=ROOT,
            capture_output=True,
            text=True,
        ).stdout.strip()
        summary = {
            "started_at": time.strftime("%Y-%m-%dT%H:%M:%S%z", time.localtime(started)),
            "finished_at": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
            "seconds": round(time.time() - started, 1),
            "platform": sys.platform,
            "git": {"commit": git_commit, "branch": git_branch},
            "binary": {
                "path": str(args.bin),
                "sha256": sha256_file(args.bin),
                "bytes": args.bin.stat().st_size if args.bin.is_file() else None,
            },
            "library": str(lib),
            "out_dir": str(out),
            "user_settings_unchanged": guard_ok,
            "scenes": results,
            "failures": failures,
        }
        write_summary(out, summary)

        log("\n" + "=" * 60)
        for result in results:
            mark = "✓" if result.get("ok") else "✗"
            log(f"  {mark} {result['name']} · {result['title']}")
            log(f"      {result['png']}")
        log("=" * 60)
        log(f"用户真实设置目录未改写：{'是' if guard_ok else '否'}")
        log(f"汇总：{out / 'summary.md'}")
        if failures:
            log("\n失败：")
            for failure in failures:
                log(f"  - {failure}")
            return 1
        log(f"\n✅ {len(results)} 个场景全部通过，用时 {time.time() - started:.1f}s")
        return 0
    except Exception as exc:
        log(f"\n✗ 冒烟未完成：{exc}")
        return 1
    finally:
        if args.keep_work:
            log(f"隔离工作目录保留：{work}")
        else:
            shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
