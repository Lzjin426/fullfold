#!/usr/bin/env python3
"""Fullfold 真窗口 GUI 冒烟与关键截图（macOS / Windows）。

流程：
1. 在系统临时目录生成小型隔离演示库（4 篇文章 + 7 张图库素材，全部仓库自带匿名素材）；
2. 构建带 `devtools` feature 的 `fullfold-app`（默认 debug，仅用于测试）；
3. 逐场景启动真实窗口：把 `HOME` / `APPDATA` / `LOCALAPPDATA` / `FULLFOLD_LOG_DIR`
   全部指向隔离目录，通过 `FULLFOLD_DEVTOOLS` 驱动图库、筛选、阅读区、快看、
   内嵌详情、右键菜单、弹窗、检查器与深浅色，并轮询 `FULLFOLD_DEVTOOLS_STATE`
   的 `phase="settled"` 状态核验目标界面确实到位；
4. 聚焦窗口后截取真实窗口 PNG，做尺寸/非纯色校验，最后干净关闭进程；
5. 对比运行前后用户真实设置目录（只读文件元数据），打印逐项通过/失败汇总。

证据默认写到系统临时目录 `fullfold-evidence/gui-smoke/`，可用 `--out-dir` 覆盖；
演示库与隔离配置放在独立的临时工作目录，跑完自动清理（`--keep-work` 可保留）。
脚本绝不读写用户真实图库与正式设置目录，截图与日志也不进 git。

用法：
  python3 scripts/smoke_gui.py
  python3 scripts/smoke_gui.py --out-dir /tmp/fullfold-gui-smoke --skip-build
  python3 scripts/smoke_gui.py --scenes 01-gallery,05-quicklook

退出码：0 全部通过，1 有场景失败，2 环境缺失（平台 / 依赖 / 二进制）。
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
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
        "title": "图库筛选弹窗（仅图片）",
        "spec": "space=gallery;filter=images;popup=filter",
        "delay_ms": 2200,
        "expect": {
            "space": "gallery",
            "media_filter": "images",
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


def isolated_env(
    work: Path, scene: str, lib: Path, spec: str, state_path: Path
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
        "FULLFOLD_UPDATE_API",
        "FULLFOLD_UPDATE_AUTODOWNLOAD",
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
    if "media_filter" in exp:
        need(
            state.get("media_filter") == exp["media_filter"],
            f"media_filter={state.get('media_filter')} 期望 {exp['media_filter']}",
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
    env = isolated_env(work, name, lib, spec, state_path)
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


def main(argv: list[str]) -> int:
    if not (IS_WIN or IS_MAC):
        print(
            f"暂不支持当前平台：{sys.platform}（真窗口截图仅实现 macOS / Windows）",
            file=sys.stderr,
        )
        return 2

    parser = argparse.ArgumentParser(description="Fullfold 真窗口 GUI 冒烟与截图")
    parser.add_argument("--out-dir", type=Path, default=DEFAULT_OUT, help="截图与报告目录")
    parser.add_argument("--bin", type=Path, default=BIN, help="已构建的 fullfold 二进制")
    parser.add_argument("--skip-build", action="store_true", help="跳过 cargo build / 演示库生成")
    parser.add_argument("--lib", type=Path, default=None, help="复用已有演示库（需 --skip-build）")
    parser.add_argument("--scenes", default="", help="只跑指定场景，逗号分隔")
    parser.add_argument("--settle", type=float, default=0.5, help="截图前额外等待秒数")
    parser.add_argument("--timeout", type=float, default=60.0, help="单场景状态等待上限秒数")
    parser.add_argument("--keep-work", action="store_true", help="保留隔离工作目录供排查")
    args = parser.parse_args(argv)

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
