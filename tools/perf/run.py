#!/usr/bin/env python3
"""Fullfold 性能基准一键复现入口（Windows / macOS）。

用法：
    python3 tools/perf/run.py --mode smoke          # 千级快速验证
    python3 tools/perf/run.py --mode full           # 万级完整基准
    python3 tools/perf/run.py --mode smoke --skip-scroll   # 无窗口：核心/存储/Quiet 扫描一键跑通
    python3 tools/perf/run.py --self-test           # 纯 Python 自检（阈值判定 / 基线对比 / 汇总解析）
    python3 tools/perf/run.py --mode smoke --check-thresholds --compare <基线 metrics.json>

脚本只写仓库外的证据目录（默认 `<系统临时目录>/fullfold-evidence/perf-bench`，
可用 `--out` 或 `FULLFOLD_PERF_OUT` 覆盖），启动 GUI 时把配置目录指向隔离目录，
并用 FULLFOLD_DEMO_LIB 打开合成库，绝不触碰用户正式库与真实应用设置。
"""

from __future__ import annotations

import argparse
import ctypes
import hashlib
import json
import os
import shutil
import struct
import subprocess
import sys
import tempfile
import threading
import time
from datetime import datetime
from pathlib import Path

IS_WIN = sys.platform == "win32"
IS_MAC = sys.platform == "darwin"
if not (IS_WIN or IS_MAC):
    raise SystemExit(f"暂不支持当前平台：{sys.platform}（仅支持 Windows / macOS）")

ROOT = Path(__file__).resolve().parents[2]
DEFAULT_OUT = Path(
    os.environ.get("FULLFOLD_PERF_OUT")
    or (Path(tempfile.gettempdir()) / "fullfold-evidence" / "perf-bench")
)
BIN = ROOT / "target" / "release" / ("fullfold.exe" if IS_WIN else "fullfold")
PERF_BENCH_BIN = (
    ROOT / "target" / "release" / "examples" / ("perf_bench.exe" if IS_WIN else "perf_bench")
)

MODES = {
    "smoke": {
        "items": 1000,
        "reps": 10,
        "ingest_images": 10,
        "scroll_steps": 240,
        "idle_window_s": 5,
    },
    "full": {
        "items": 10000,
        "reps": 20,
        "ingest_images": 50,
        "scroll_steps": 600,
        "idle_window_s": 30,
    },
}

if IS_WIN:
    import ctypes.wintypes as wt

    user32 = ctypes.windll.user32
    kernel32 = ctypes.windll.kernel32
    psapi = ctypes.windll.psapi
    gdi32 = ctypes.windll.gdi32

    # 声明 per-monitor DPI 感知：否则 user32 返回逻辑坐标，而 GPUI 窗口按物理像素
    # 接收 WM_MOUSEWHEEL，滚轮会落到错误的位置。
    try:
        ctypes.windll.shcore.SetProcessDpiAwareness(2)
    except Exception:
        try:
            user32.SetProcessDPIAware()
        except Exception:
            pass

    SIZE_T = ctypes.c_size_t
    DWORD = wt.DWORD
    HWND = wt.HWND

    class PROCESS_MEMORY_COUNTERS_EX(ctypes.Structure):
        _fields_ = [
            ("cb", DWORD),
            ("PageFaultCount", DWORD),
            ("PeakWorkingSetSize", SIZE_T),
            ("WorkingSetSize", SIZE_T),
            ("QuotaPeakPagedPoolUsage", SIZE_T),
            ("QuotaPagedPoolUsage", SIZE_T),
            ("QuotaPeakNonPagedPoolUsage", SIZE_T),
            ("QuotaNonPagedPoolUsage", SIZE_T),
            ("PagefileUsage", SIZE_T),
            ("PeakPagefileUsage", SIZE_T),
            ("PrivateUsage", SIZE_T),
        ]

    kernel32.OpenProcess.argtypes = [DWORD, wt.BOOL, DWORD]
    kernel32.OpenProcess.restype = wt.HANDLE
    kernel32.TerminateProcess.argtypes = [wt.HANDLE, wt.UINT]
    kernel32.TerminateProcess.restype = wt.BOOL
    kernel32.CloseHandle.argtypes = [wt.HANDLE]
    kernel32.CloseHandle.restype = wt.BOOL
    psapi.GetProcessMemoryInfo.argtypes = [
        wt.HANDLE,
        ctypes.POINTER(PROCESS_MEMORY_COUNTERS_EX),
        DWORD,
    ]
    psapi.GetProcessMemoryInfo.restype = wt.BOOL
    user32.PostMessageW.argtypes = [HWND, wt.UINT, wt.WPARAM, wt.LPARAM]
    user32.PostMessageW.restype = wt.BOOL
    user32.GetClientRect.argtypes = [HWND, ctypes.POINTER(wt.RECT)]
    user32.GetClientRect.restype = wt.BOOL
    user32.ClientToScreen.argtypes = [HWND, ctypes.POINTER(wt.POINT)]
    user32.ClientToScreen.restype = wt.BOOL
    user32.GetWindowThreadProcessId.argtypes = [HWND, ctypes.POINTER(DWORD)]
    user32.GetWindowThreadProcessId.restype = DWORD
    user32.GetWindowTextW.argtypes = [HWND, wt.LPWSTR, ctypes.c_int]
    user32.GetWindowTextW.restype = ctypes.c_int
    user32.EnumWindows.restype = wt.BOOL
    user32.GetDC.argtypes = [HWND]
    user32.GetDC.restype = wt.HDC
    user32.ReleaseDC.argtypes = [HWND, wt.HDC]
    gdi32.GetDeviceCaps.argtypes = [wt.HDC, ctypes.c_int]
    gdi32.GetDeviceCaps.restype = ctypes.c_int
    user32.GetCursorPos.argtypes = [ctypes.POINTER(wt.POINT)]
    user32.GetCursorPos.restype = wt.BOOL
    user32.SetCursorPos.argtypes = [ctypes.c_int, ctypes.c_int]
    user32.SetCursorPos.restype = wt.BOOL
    user32.SetForegroundWindow.argtypes = [HWND]
    user32.SetForegroundWindow.restype = wt.BOOL
    user32.GetForegroundWindow.restype = HWND
    user32.ShowWindow.argtypes = [HWND, ctypes.c_int]
    user32.ShowWindow.restype = wt.BOOL
    user32.SetWindowPos.argtypes = [HWND, HWND, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_int, wt.UINT]
    user32.SetWindowPos.restype = wt.BOOL
    user32.AttachThreadInput.argtypes = [DWORD, DWORD, wt.BOOL]
    user32.AttachThreadInput.restype = wt.BOOL
    kernel32.GetCurrentThreadId.restype = DWORD
    user32.mouse_event.argtypes = [DWORD, DWORD, DWORD, DWORD, ctypes.c_size_t]

    class FILETIME(ctypes.Structure):
        _fields_ = [("low", DWORD), ("high", DWORD)]

    kernel32.GetProcessTimes.argtypes = [
        wt.HANDLE,
        ctypes.POINTER(FILETIME),
        ctypes.POINTER(FILETIME),
        ctypes.POINTER(FILETIME),
        ctypes.POINTER(FILETIME),
    ]
    kernel32.GetProcessTimes.restype = wt.BOOL
    user32.keybd_event.argtypes = [wt.BYTE, wt.BYTE, DWORD, ctypes.c_size_t]
    user32.keybd_event.restype = None

    def win_sample_cpu(handle) -> float | None:
        """累计 CPU 秒数（内核 + 用户态，FILETIME 单位 100ns）。"""
        if not handle:
            return None
        creation, exit_t, kernel_t, user_t = FILETIME(), FILETIME(), FILETIME(), FILETIME()
        ok = kernel32.GetProcessTimes(
            handle,
            ctypes.byref(creation),
            ctypes.byref(exit_t),
            ctypes.byref(kernel_t),
            ctypes.byref(user_t),
        )
        if not ok:
            return None
        ticks = ((kernel_t.high << 32) | kernel_t.low) + ((user_t.high << 32) | user_t.low)
        return ticks * 1e-7

    def send_key(name: str, base: Path) -> None:
        """向已置前的基准窗口注入无修饰键（Enter / Esc）；窗口必须在后台采样期间保持前台。"""
        vk = {"enter": 0x0D, "escape": 0x1B}[name]
        user32.keybd_event(vk, 0, 0, 0)
        time.sleep(0.05)
        user32.keybd_event(vk, 0, 0x0002, 0)
else:
    _libsystem = ctypes.CDLL("/usr/lib/libSystem.B.dylib")
    _libsystem.proc_pid_rusage.argtypes = [ctypes.c_int, ctypes.c_int, ctypes.c_void_p]
    _libsystem.proc_pid_rusage.restype = ctypes.c_int
    _MAC_RUSAGE_INFO_V4 = 4
    _MAC_RUSAGE_BUF_LEN = 384
    _MAC_USER_TIME_OFFSET = 16
    _MAC_SYSTEM_TIME_OFFSET = 24
    _MAC_RESIDENT_OFFSET = 64
    _MAC_PHYS_FOOTPRINT_OFFSET = 72
    _MAC_HELPER_BIN: Path | None = None

    MAC_HELPER_SWIFT = r"""
import AppKit
import ApplicationServices
import CoreGraphics
import Foundation

let args = CommandLine.arguments
guard args.count >= 2 else { exit(2) }
let cmd = args[1]

func findWindow(pid targetPid: Int32) -> (Int, Double, Double, Double, Double, Int)? {
    guard let list = CGWindowListCopyWindowInfo([.excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] else {
        return nil
    }
    let primaryH = NSScreen.screens.first?.frame.height ?? 982.0
    var best: (Int, Double, Double, Double, Double, Int)? = nil
    var bestArea: Double = 0
    for info in list {
        guard let pid = info[kCGWindowOwnerPID as String] as? Int32, pid == targetPid else { continue }
        guard let bounds = info[kCGWindowBounds as String] as? [String: Any] else { continue }
        let w = (bounds["Width"] as? Double) ?? 0
        let h = (bounds["Height"] as? Double) ?? 0
        if w < 800 || h < 500 { continue }
        let area = w * h
        if area <= bestArea { continue }
        let x = (bounds["X"] as? Double) ?? 0
        let y = (bounds["Y"] as? Double) ?? 0
        let wid = (info[kCGWindowNumber as String] as? Int) ?? 0
        let cx = x + w / 2.0
        let cy = y + h / 2.0
        var hz = 60
        for scr in NSScreen.screens {
            let f = scr.frame
            let vx = Double(f.origin.x)
            let vy = Double(primaryH - (f.origin.y + f.height))
            if cx >= vx && cx <= vx + Double(f.width) && cy >= vy && cy <= vy + Double(f.height) {
                let maxFps = scr.maximumFramesPerSecond
                if maxFps > 1 { hz = maxFps }
                break
            }
        }
        bestArea = area
        best = (wid, x, y, w, h, hz)
    }
    return best
}

switch cmd {
case "win":
    guard args.count >= 3, let pid = Int32(args[2]) else { exit(2) }
    if let (wid, x, y, w, h, hz) = findWindow(pid: pid) {
        print("\(wid) \(Int(round(x))) \(Int(round(y))) \(Int(round(w))) \(Int(round(h))) \(hz)")
        exit(0)
    }
    exit(1)

case "focus":
    guard args.count >= 3, let pid = Int32(args[2]) else { exit(2) }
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
    script.arguments = ["-e", "tell application \"System Events\" to set frontmost of (first process whose unix id is \(pid)) to true"]
    try? script.run()
    script.waitUntilExit()
    for _ in 0..<15 {
        if NSWorkspace.shared.frontmostApplication?.processIdentifier == pid {
            print("OK")
            exit(0)
        }
        Thread.sleep(forTimeInterval: 0.08)
    }
    exit(1)

case "scroll":
    guard args.count >= 7,
          let x = Double(args[2]),
          let y = Double(args[3]),
          let count = Int(args[4]),
          let intervalMs = Double(args[5]),
          let clickFirst = Int(args[6]) else { exit(2) }
    let saved = CGEvent(source: nil)?.location ?? CGPoint(x: x, y: y)
    let pt = CGPoint(x: x, y: y)
    CGWarpMouseCursorPosition(pt)
    CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: pt, mouseButton: .left)?.post(tap: .cghidEventTap)
    Thread.sleep(forTimeInterval: 0.15)
    if clickFirst != 0 {
        CGEvent(mouseEventSource: nil, mouseType: .leftMouseDown, mouseCursorPosition: pt, mouseButton: .left)?.post(tap: .cghidEventTap)
        Thread.sleep(forTimeInterval: 0.03)
        CGEvent(mouseEventSource: nil, mouseType: .leftMouseUp, mouseCursorPosition: pt, mouseButton: .left)?.post(tap: .cghidEventTap)
        Thread.sleep(forTimeInterval: 0.35)
    }
    let sleepSec = max(0.001, intervalMs / 1000.0)
    for _ in 0..<count {
        if let ev = CGEvent(scrollWheelEvent2Source: nil, units: .line, wheelCount: 1, wheel1: -3, wheel2: 0, wheel3: 0) {
            ev.location = pt
            ev.post(tap: .cghidEventTap)
        }
        Thread.sleep(forTimeInterval: sleepSec)
    }
    CGWarpMouseCursorPosition(saved)
    CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: saved, mouseButton: .left)?.post(tap: .cghidEventTap)
    print("OK")
    exit(0)

case "key":
    guard args.count >= 3, let code = UInt16(args[2]) else { exit(2) }
    if let down = CGEvent(keyboardEventSource: nil, virtualKey: code, keyDown: true) {
        down.post(tap: .cghidEventTap)
    }
    Thread.sleep(forTimeInterval: 0.05)
    if let up = CGEvent(keyboardEventSource: nil, virtualKey: code, keyDown: false) {
        up.post(tap: .cghidEventTap)
    }
    print("OK")
    exit(0)

default:
    exit(2)
}
"""

    def ensure_mac_helper(out_dir: Path) -> Path:
        global _MAC_HELPER_BIN
        if _MAC_HELPER_BIN and _MAC_HELPER_BIN.is_file():
            return _MAC_HELPER_BIN
        out_dir.mkdir(parents=True, exist_ok=True)
        src = out_dir / "mac_perf_helper.swift"
        dst = out_dir / "mac_perf_helper"
        src.write_text(MAC_HELPER_SWIFT, encoding="utf-8")
        subprocess.run(["swiftc", "-O", str(src), "-o", str(dst)], check=True)
        _MAC_HELPER_BIN = dst
        return dst

    def mac_sample_memory(pid: int) -> tuple[float, float, float | None] | None:
        buf = ctypes.create_string_buffer(_MAC_RUSAGE_BUF_LEN)
        rc = _libsystem.proc_pid_rusage(pid, _MAC_RUSAGE_INFO_V4, ctypes.byref(buf))
        if rc != 0:
            return None
        res_bytes = struct.unpack_from("<Q", buf.raw, _MAC_RESIDENT_OFFSET)[0]
        phys_bytes = struct.unpack_from("<Q", buf.raw, _MAC_PHYS_FOOTPRINT_OFFSET)[0]
        user_ns = struct.unpack_from("<Q", buf.raw, _MAC_USER_TIME_OFFSET)[0]
        system_ns = struct.unpack_from("<Q", buf.raw, _MAC_SYSTEM_TIME_OFFSET)[0]
        cpu_s = (user_ns + system_ns) / 1e9
        return (phys_bytes / (1024 * 1024), res_bytes / (1024 * 1024), cpu_s)

    def send_key(name: str, base: Path) -> None:
        """用 Swift 辅助程序向基准进程注入无修饰键（Return=36 / Esc=53）。"""
        helper = ensure_mac_helper(base)
        code = {"enter": "36", "escape": "53"}[name]
        res = subprocess.run(
            [str(helper), "key", code], capture_output=True, text=True
        )
        if res.returncode != 0:
            raise RuntimeError(f"注入按键 {name} 失败：{res.stdout.strip()}")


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


def guard_snapshot() -> dict:
    """记录用户真实设置目录的状态，结束时对比。"""
    base_dir = (
        Path(os.environ.get("APPDATA", ""))
        if IS_WIN
        else Path.home() / "Library" / "Application Support"
    )
    out = {}
    for sub in ("fullfold", "fullfold-dev", "tuxia"):
        d = base_dir / sub
        files = {}
        if d.is_dir():
            for p in sorted(d.rglob("*")):
                if p.is_file():
                    st = p.stat()
                    files[str(p.relative_to(base_dir))] = {
                        "mtime_ns": st.st_mtime_ns,
                        "size": st.st_size,
                        "sha256": sha256_file(p),
                    }
        out[sub] = {"exists": d.is_dir(), "files": files}
    return out


def run_logged(cmd: list[str], log_path: Path, cwd: Path = ROOT, env: dict | None = None) -> None:
    log(f"$ {' '.join(cmd)}")
    log_path.parent.mkdir(parents=True, exist_ok=True)
    with log_path.open("w", encoding="utf-8", errors="replace") as f:
        f.write("$ " + " ".join(cmd) + "\n")
        f.flush()
        proc = subprocess.Popen(
            cmd,
            cwd=str(cwd),
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            encoding="utf-8",
            errors="replace",
            bufsize=1,
        )
        assert proc.stdout is not None
        for line in proc.stdout:
            f.write(line)
            f.flush()
        code = proc.wait()
    if code != 0:
        raise SystemExit(f"命令失败（exit {code}）：{' '.join(cmd)}\n日志：{log_path}")


def build_release(log_path: Path, with_app: bool) -> None:
    if with_app:
        run_logged(["cargo", "build", "--release", "--locked", "-p", "fullfold-app"], log_path)
    run_logged(
        [
            "cargo",
            "build",
            "--release",
            "--locked",
            "-p",
            "fullfold-core",
            "--example",
            "perf_bench",
        ],
        log_path.with_name("build-core-example.log"),
    )


def perf_bench(args: list[str], log_path: Path) -> None:
    run_logged(
        [
            str(PERF_BENCH_BIN),
            *args,
        ],
        log_path,
    )


def window_for_pid(pid: int, title: str = "Fullfold", timeout: float = 30.0) -> int | None:
    end = time.monotonic() + timeout
    found: list[int] = []

    @ctypes.WINFUNCTYPE(wt.BOOL, HWND, wt.LPARAM)
    def enum_proc(hwnd, _lparam):
        wpid = DWORD()
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(wpid))
        if wpid.value == pid:
            buf = ctypes.create_unicode_buffer(256)
            user32.GetWindowTextW(hwnd, buf, 256)
            if title in buf.value:
                found.append(hwnd)
                return False
        return True

    while time.monotonic() < end:
        found.clear()
        user32.EnumWindows(enum_proc, 0)
        if found:
            return found[0]
        time.sleep(0.1)
    return None


def client_screen_point(hwnd: int, fx: float, fy: float) -> tuple[int, int, int, int]:
    rect = wt.RECT()
    user32.GetClientRect(hwnd, ctypes.byref(rect))
    cw, ch = rect.right - rect.left, rect.bottom - rect.top
    pt = wt.POINT(int(cw * fx), int(ch * fy))
    user32.ClientToScreen(hwnd, ctypes.byref(pt))
    return pt.x, pt.y, cw, ch


def ensure_foreground(hwnd: int) -> bool:
    """把基准窗口置顶并拿到前台；后台窗口会被系统节流到约 1 fps。"""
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


def click_left() -> None:
    user32.mouse_event(0x0002, 0, 0, 0, 0)  # MOUSEEVENTF_LEFTDOWN
    time.sleep(0.03)
    user32.mouse_event(0x0004, 0, 0, 0, 0)  # MOUSEEVENTF_LEFTUP


def wheel_notches(count: int, interval: float = 0.008) -> None:
    for _ in range(count):
        user32.mouse_event(0x0800, 0, 0, -120, 0)  # MOUSEEVENTF_WHEEL
        time.sleep(interval)


def refresh_hz(hwnd: int) -> int:
    hdc = user32.GetDC(hwnd)
    try:
        hz = ctypes.windll.gdi32.GetDeviceCaps(hdc, 116)  # VREFRESH
    finally:
        user32.ReleaseDC(hwnd, hdc)
    return hz if hz and hz > 1 else 60


class ProcSampler(threading.Thread):
    """按 50ms 采样进程内存与累计 CPU 时间。"""

    def __init__(self, pid: int, handle: int | None):
        super().__init__(daemon=True)
        self.pid = pid
        self.handle = handle
        self.samples: list[dict] = []
        self.lock = threading.Lock()
        self.stop = threading.Event()

    def run(self) -> None:
        while not self.stop.is_set():
            if IS_WIN:
                pmc = PROCESS_MEMORY_COUNTERS_EX()
                pmc.cb = ctypes.sizeof(PROCESS_MEMORY_COUNTERS_EX)
                ok = psapi.GetProcessMemoryInfo(
                    self.handle, ctypes.byref(pmc), ctypes.sizeof(pmc)
                )
                if ok:
                    with self.lock:
                        self.samples.append(
                            {
                                "t": time.monotonic(),
                                "ws_mb": pmc.WorkingSetSize / (1024 * 1024),
                                "private_mb": pmc.PrivateUsage / (1024 * 1024),
                                "cpu_s": win_sample_cpu(self.handle),
                            }
                        )
            else:
                mem = mac_sample_memory(self.pid)
                if mem is not None:
                    phys_mb, res_mb, cpu_s = mem
                    with self.lock:
                        self.samples.append(
                            {
                                "t": time.monotonic(),
                                "ws_mb": res_mb,
                                "private_mb": phys_mb,
                                "cpu_s": cpu_s,
                            }
                        )
            time.sleep(0.05)

    def snapshot(self) -> list[dict]:
        with self.lock:
            return list(self.samples)


class LineCollector(threading.Thread):
    def __init__(self, proc: subprocess.Popen, log_path: Path):
        super().__init__(daemon=True)
        self.proc = proc
        self.lines: list[str] = []
        self.lock = threading.Lock()
        self.log_path = log_path

    def run(self) -> None:
        assert self.proc.stdout is not None
        with self.log_path.open("w", encoding="utf-8", errors="replace") as f:
            for line in self.proc.stdout:
                line = line.rstrip("\n")
                with self.lock:
                    self.lines.append(line)
                f.write(line + "\n")
                f.flush()

    def snapshot(self) -> list[str]:
        with self.lock:
            return list(self.lines)

    def wait_for(self, needle: str, timeout: float) -> tuple[int, str] | None:
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            lines = self.snapshot()
            for ix, line in enumerate(lines):
                if needle in line:
                    return ix, line
            if self.proc.poll() is not None:
                return None
            time.sleep(0.05)
        return None

    def wait_count(self, count: int, timeout: float) -> bool:
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            if len(self.snapshot()) >= count:
                return True
            time.sleep(0.05)
        return False


def parse_markers(lines: list[str]) -> dict:
    markers = {}
    for line in lines:
        if line.startswith("BOOT "):
            parts = line.split()
            if len(parts) >= 3:
                markers[parts[1]] = int(parts[2].rstrip("ms").replace("ms", "") or 0)
        elif line.startswith("OPENED "):
            if "proc=" in line:
                markers["opened_proc_ms"] = int(line.split("proc=")[1].split("ms")[0])
            if " in " in line:
                markers["opened_ms"] = int(line.split(" in ")[1].split("ms")[0])
        elif line.startswith("READY "):
            if "proc=" in line:
                markers["ready_proc_ms"] = int(line.split("proc=")[1].split("ms")[0])
            if " in " in line:
                markers["ready_ms"] = int(line.split(" in ")[1].split("ms")[0])
            if "total=" in line:
                markers["total"] = int(line.split("total=")[1].split()[0])
    return markers


def frame_stats(values: list[float], budget_ms: float) -> dict:
    vals = sorted(values)
    if not vals:
        return {"samples": 0}
    p50 = vals[len(vals) // 2]
    p95 = vals[min(len(vals) * 95 // 100, len(vals) - 1)]
    return {
        "samples": len(vals),
        "p50_ms": round(p50, 3),
        "p95_ms": round(p95, 3),
        "max_ms": round(vals[-1], 3),
        "avg_ms": round(sum(vals) / len(vals), 3),
        "over_budget": sum(1 for v in vals if v > budget_ms * 1.5),
        "over_16_7": sum(1 for v in vals if v > 16.7),
    }


def parse_article_first_open(lines: list[str]) -> dict | None:
    """取最后一条 `ARTICLE_FIRST_OPEN_MS <ms> bytes=<n>`（只在该场景打开过长文时存在）。"""
    for line in reversed(lines):
        if line.startswith("ARTICLE_FIRST_OPEN_MS "):
            try:
                ms = float(line.split()[1].rstrip("ms"))
                body_bytes = int(line.split("bytes=")[1].split()[0])
                return {"ms": ms, "bytes": body_bytes}
            except (ValueError, IndexError):
                return None
    return None


def cpu_pct_stats(samples: list[dict], t0: float, t1: float) -> dict | None:
    """窗口内相邻采样的累计 CPU 时间差 / 墙钟差 = 进程 CPU 占用率。"""
    window = [s for s in samples if t0 <= s["t"] <= t1 and s.get("cpu_s") is not None]
    pcts: list[float] = []
    for a, b in zip(window, window[1:]):
        dt = b["t"] - a["t"]
        if dt <= 0:
            continue
        pcts.append(max(0.0, (b["cpu_s"] - a["cpu_s"]) / dt * 100.0))
    if not pcts:
        return None
    pcts.sort()
    return {
        "samples": len(pcts),
        "median_pct": round(pcts[len(pcts) // 2], 2),
        "max_pct": round(pcts[-1], 2),
    }


def measure_memory_reclaim(proc, base: Path, sampler: "ProcSampler") -> dict:
    """打开详情大图 → 关闭视图回到列表 → 3 秒稳态，量峰值到稳态的内存回落。"""
    try:

        def private_max(since: float | None = None) -> float | None:
            vals = [
                s["private_mb"]
                for s in sampler.snapshot()
                if since is None or s["t"] >= since
            ]
            return round(max(vals), 1) if vals else None

        def private_median(t0: float, t1: float) -> float | None:
            vals = sorted(s["private_mb"] for s in sampler.snapshot() if t0 <= s["t"] <= t1)
            return round(vals[len(vals) // 2], 1) if vals else None

        peak_before = private_max()
        opened = time.monotonic()
        send_key("enter", base)
        time.sleep(4.0)
        detail_peak = private_max(opened)
        closed = time.monotonic()
        send_key("escape", base)
        time.sleep(3.0)
        steady = private_median(closed + 1.5, time.monotonic())
        if steady is None or peak_before is None:
            return {"error": "缺少峰值或稳态内存样本"}
        peak = max(v for v in (peak_before, detail_peak) if v is not None)
        reclaimed = round(peak - steady, 1)
        return {
            "peak_mb": peak,
            "detail_peak_mb": detail_peak,
            "steady_mb": steady,
            "reclaimed_mb": reclaimed,
            "ratio": round(reclaimed / peak, 4) if peak else 0.0,
        }
    except Exception as exc:  # 键注入失败只记录，不拖垮整个场景
        return {"error": str(exc)}


def start_app(bin_path: Path, lib: Path, appdata: Path, localappdata: Path, log_path: Path, theme: str = "light"):
    env = os.environ.copy()
    if IS_WIN:
        env["APPDATA"] = str(appdata)
        env["LOCALAPPDATA"] = str(localappdata)
    else:
        env["HOME"] = str(appdata)
        env["FULLFOLD_LOG_DIR"] = str(localappdata / "logs")
    env["FULLFOLD_DEMO_LIB"] = str(lib)
    env["FULLFOLD_PERF"] = "1"
    env["FULLFOLD_THEME"] = theme
    log_path.parent.mkdir(parents=True, exist_ok=True)
    proc = subprocess.Popen(
        [str(bin_path)],
        cwd=str(ROOT),
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        encoding="utf-8",
        errors="replace",
        bufsize=1,
    )
    collector = LineCollector(proc, log_path)
    collector.start()
    return proc, collector, env


def write_settings(appdata: Path, space: str) -> None:
    body = json.dumps(
        {
            "recent": [],
            "last": None,
            "theme": "light",
            "space": space,
            "view_mode": "waterfall",
            "tile_scale": 215,
            "reader_font_size": 15,
            "reader_line_height": 175,
            "reader_width": "medium",
            "sidebar_width": 224,
            "clip_feed_width": 336,
        }
    )
    # 隔离配置同时写正式版与开发版目录：无论 release 产物是哪种身份都能读到，
    # 也保证基准进程不会碰用户真实配置（目录都在证据目录内）。
    for sub in ("fullfold", "fullfold-dev"):
        d = (
            appdata / sub
            if IS_WIN
            else appdata / "Library" / "Application Support" / sub
        )
        d.mkdir(parents=True, exist_ok=True)
        (d / "settings.json").write_text(body, encoding="utf-8")


def terminate_pid(proc: subprocess.Popen) -> None:
    if proc.poll() is not None:
        return
    if IS_WIN:
        handle = kernel32.OpenProcess(0x0001, False, proc.pid)  # PROCESS_TERMINATE
        if handle:
            kernel32.TerminateProcess(handle, 1)
            kernel32.CloseHandle(handle)
    else:
        proc.terminate()
    try:
        proc.wait(timeout=10)
    except subprocess.TimeoutExpired:
        proc.kill()
        proc.wait(timeout=10)


def remove_index(lib: Path) -> None:
    for name in ("index.db", "index.db-wal", "index.db-shm"):
        try:
            (lib / ".fullfold" / name).unlink()
        except FileNotFoundError:
            pass


def run_scene(
    name: str,
    bin_path: Path,
    lib: Path,
    base: Path,
    scroll_space: str | None,
    scroll_steps: int,
    cold: bool,
    click_before_scroll: bool = False,
    min_clip_bytes: int = 0,
    min_list_total: int = 0,
    idle_window: float = 0.0,
    reclaim: bool = False,
) -> dict:
    appdata = base / "appdata" / name / "roaming"
    localappdata = base / "appdata" / name / "local"
    appdata.mkdir(parents=True, exist_ok=True)
    localappdata.mkdir(parents=True, exist_ok=True)
    write_settings(appdata, scroll_space or "clips")
    if cold:
        remove_index(lib)

    log_path = base / "logs" / f"app-{name}.log"
    log(f"[scene] {name}（{'冷启动' if cold else '热启动'}）")
    t0 = time.monotonic()
    proc, collector, _env = start_app(bin_path, lib, appdata, localappdata, log_path)
    result: dict = {"scene": name, "cold_index": cold}
    handle = None
    if IS_WIN:
        for _ in range(20):
            handle = kernel32.OpenProcess(0x1000, False, proc.pid)  # QUERY_LIMITED_INFORMATION
            if handle:
                break
            time.sleep(0.1)
        result["memory_handle"] = bool(handle)
        sampler = ProcSampler(proc.pid, handle) if handle else None
    else:
        mac_ok = False
        for _ in range(20):
            if mac_sample_memory(proc.pid) is not None:
                mac_ok = True
                break
            time.sleep(0.1)
        result["memory_handle"] = mac_ok
        sampler = ProcSampler(proc.pid, None) if mac_ok else None
    if sampler:
        sampler.start()
    try:
        if IS_MAC:
            helper = ensure_mac_helper(base)
            # 窗口创建后尽早置前，避免 macOS 后台窗口节流拖慢首屏加载与 READY。
            collector.wait_for("BOOT first_frame", timeout=30.0)
            subprocess.run([str(helper), "focus", str(proc.pid)], capture_output=True, text=True)
        ready = collector.wait_for("READY ", timeout=300.0)
        wall_ready_ms = (time.monotonic() - t0) * 1000.0
        result["wall_launch_ms"] = round(wall_ready_ms, 1)
        if ready is None:
            result["error"] = "等待 READY 超时或应用提前退出"
            result["exit_code"] = proc.poll()
            return result
        result["markers"] = parse_markers(collector.snapshot())

        def last_line(prefix: str) -> str | None:
            lines = collector.snapshot()
            for line in reversed(lines):
                if line.startswith(prefix):
                    return line
            return None

        if scroll_steps > 0:
            # 先确认待滚动对象正确，再开始采集：长文必须是真的长文，图库必须是全量列表。
            target_end = time.monotonic() + 30.0
            list_line = None
            while time.monotonic() < target_end:
                list_line = last_line("LIST ")
                if list_line and f"space={scroll_space}" in list_line:
                    break
                list_line = None
                time.sleep(0.2)
            if list_line is None:
                result["error"] = f"未观察到 {scroll_space} 空间的列表总数"
            else:
                parts = dict(p.split("=", 1) for p in list_line.split()[1:] if "=" in p)
                result["list_total"] = int(parts.get("total", "0"))
                result["list_space"] = parts.get("space", "")
                if result["list_total"] < min_list_total:
                    result["error"] = (
                        f"列表总数 {result['list_total']} < 期望 {min_list_total}"
                        "（可能落到了收件箱或子集）"
                    )
            if click_before_scroll:
                clip = collector.wait_for("CLIP_READY", timeout=120.0)
                clip_line = last_line("CLIP_READY ")
                result["clip_ready_proc_ms"] = (
                    int(clip_line.split("proc=")[1].split("ms")[0]) if clip_line else None
                )
                bytes_ready = int(clip_line.split("bytes=")[1].split()[0]) if clip_line else -1
                result["clip_ready_bytes"] = bytes_ready
                if bytes_ready < min_clip_bytes:
                    result["error"] = (
                        f"阅读器正文 {bytes_ready} 字节 < 期望 {min_clip_bytes}"
                        "（长文被切换或尚未加载）"
                    )
                # 长文首次布局会占住 UI 线程，等它结束再滚。
                time.sleep(8.0)
        if IS_WIN:
            hwnd = window_for_pid(proc.pid, timeout=30.0)
            if not hwnd:
                result["error"] = "未找到属于本进程的 Fullfold 窗口"
                return result
            result["refresh_hz"] = refresh_hz(hwnd)
        else:
            helper = ensure_mac_helper(base)
            mac_win = None
            end_w = time.monotonic() + 30.0
            while time.monotonic() < end_w:
                res = subprocess.run(
                    [str(helper), "win", str(proc.pid)],
                    capture_output=True,
                    text=True,
                )
                if res.returncode == 0 and res.stdout.strip():
                    parts_w = [int(v) for v in res.stdout.strip().split()]
                    if len(parts_w) == 6:
                        mac_win = tuple(parts_w)
                        break
                time.sleep(0.15)
            if not mac_win:
                result["error"] = "未找到属于本进程的 Fullfold 窗口"
                return result
            hwnd = mac_win[0]
            result["refresh_hz"] = mac_win[5]
        budget = 1000.0 / result["refresh_hz"]

        if scroll_steps > 0:
            # 让首屏内容与阅读器完成加载。
            time.sleep(2.0)
            fx = 0.72 if scroll_space == "clips" else 0.45
            fy = 0.55
            if IS_WIN:
                sx, sy, cw, ch = client_screen_point(hwnd, fx, fy)
                saved = wt.POINT()
                user32.GetCursorPos(ctypes.byref(saved))
                saved_cursor = (saved.x, saved.y)
                result["window"] = {"client_w": cw, "client_h": ch, "wheel_at": [sx, sy]}
                log(f"[scene] {name} 滚动 {scroll_steps} 格，窗口 {cw}x{ch}，刷新率 {result['refresh_hz']} Hz")
                focused = ensure_foreground(hwnd)
                result["foreground"] = focused
                if not focused:
                    result["error"] = "窗口未获得前台，系统节流会导致帧数据无效"
                user32.SetCursorPos(sx, sy)
                time.sleep(0.2)
                if click_before_scroll:
                    click_left()
                    time.sleep(0.4)
                before = len(collector.snapshot())
                scroll_start = time.monotonic()
                wheel_notches(scroll_steps)
                scroll_end = time.monotonic()
                user32.SetCursorPos(saved_cursor[0], saved_cursor[1])
            else:
                _, wx, wy, cw, ch, _ = mac_win
                sx, sy = int(wx + cw * fx), int(wy + ch * fy)
                result["window"] = {"client_w": cw, "client_h": ch, "wheel_at": [sx, sy]}
                log(f"[scene] {name} 滚动 {scroll_steps} 格，窗口 {cw}x{ch}，刷新率 {result['refresh_hz']} Hz")
                f_res = subprocess.run([str(helper), "focus", str(proc.pid)], capture_output=True, text=True)
                focused = f_res.returncode == 0
                result["foreground"] = focused
                if not focused:
                    result["error"] = "窗口未获得前台，系统节流会导致帧数据无效"
                before = len(collector.snapshot())
                scroll_start = time.monotonic()
                subprocess.run(
                    [
                        str(helper),
                        "scroll",
                        str(sx),
                        str(sy),
                        str(scroll_steps),
                        "8",
                        "1" if click_before_scroll else "0",
                    ],
                    check=False,
                    capture_output=True,
                )
                scroll_end = time.monotonic()
            time.sleep(0.6)
            lines = collector.snapshot()[before:]
            frames = []
            for line in lines:
                if line.startswith("FRAME_DT "):
                    try:
                        frames.append(float(line.split()[1]))
                    except (ValueError, IndexError):
                        pass
            # 丢掉滚动开始前的残留帧与首帧的大间隔。
            frames = frames[5:]
            result["frames"] = frame_stats(frames, budget)
            result["frames"]["refresh_budget_ms"] = round(budget, 3)
            phase_samples = [
                s for s in (sampler.snapshot() if sampler else []) if scroll_start - 1.0 <= s["t"] <= scroll_end + 0.6
            ]
            idle_samples = [s for s in (sampler.snapshot() if sampler else []) if s["t"] < scroll_start - 0.5][-100:]
        else:
            # 待机采样：启动稳定 2s 后静置一个窗口，量 CPU 占用率与空载内存。
            time.sleep(2.0 + idle_window)
            idle_end = time.monotonic()
            idle_start = idle_end - max(idle_window, 5.0)
            phase_samples = []
            idle_samples = [
                s for s in (sampler.snapshot() if sampler else []) if s["t"] >= idle_start
            ]
            cpu = cpu_pct_stats(sampler.snapshot() if sampler else [], idle_start, idle_end)
            if cpu:
                result["idle_cpu"] = cpu
                log(
                    f"[scene] {name} 待机 {idle_window:.0f}s CPU 中位 {cpu['median_pct']}%"
                    f"（max {cpu['max_pct']}%）"
                )

        article = parse_article_first_open(collector.snapshot())
        if article is not None:
            result["article_first_open_ms"] = round(article["ms"], 1)
            result["article_first_open_bytes"] = article["bytes"]

        if reclaim and sampler:
            result["memory_reclaim"] = measure_memory_reclaim(proc, base, sampler)
            mr = result["memory_reclaim"]
            if "error" not in mr:
                log(
                    f"[scene] {name} 内存峰值 {mr['peak_mb']} MB → 关闭回落后 {mr['steady_mb']} MB"
                    f"（回落 {mr['ratio']:.1%}）"
                )
            else:
                log(f"[scene] {name} 内存回落测量跳过：{mr['error']}")

        samples = sampler.snapshot() if sampler else []
        if samples:
            idle_ref = idle_samples or samples[-100:]
            result["memory"] = {
                "samples": len(samples),
                "idle_private_mb": round(sorted(s["private_mb"] for s in idle_ref)[len(idle_ref) // 2], 1),
                "idle_ws_mb": round(sorted(s["ws_mb"] for s in idle_ref)[len(idle_ref) // 2], 1),
                "peak_private_mb": round(max(s["private_mb"] for s in samples), 1),
                "peak_ws_mb": round(max(s["ws_mb"] for s in samples), 1),
            }
            if phase_samples:
                result["memory"]["scroll_peak_private_mb"] = round(
                    max(s["private_mb"] for s in phase_samples), 1
                )
                result["memory"]["scroll_peak_ws_mb"] = round(
                    max(s["ws_mb"] for s in phase_samples), 1
                )
    finally:
        if sampler:
            sampler.stop.set()
            sampler.join(timeout=2)
        if IS_WIN and handle:
            kernel32.CloseHandle(handle)
        terminate_pid(proc)
        collector.join(timeout=5)
    return result


def load_json(path: Path) -> dict | None:
    try:
        data = json.loads(Path(path).read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError):
        return None
    return data if isinstance(data, dict) else None


def load_thresholds(path: Path) -> dict:
    data = load_json(path)
    if data is None or not isinstance(data.get("modes"), dict):
        raise SystemExit(f"thresholds 文件无效（缺少 modes）：{path}")
    return data


def thresholds_for_mode(data: dict, mode: str) -> dict:
    spec = data.get("modes", {}).get(mode, {})
    return spec if isinstance(spec, dict) else {}


def baseline_metrics(data: dict) -> dict:
    """兼容 metrics.json（{"metrics": …}）与 summary.json（内嵌 metrics）。"""
    if isinstance(data.get("metrics"), dict):
        return data["metrics"]
    return {
        key: value
        for key, value in data.items()
        if isinstance(value, dict) and "value" in value
    }


def build_metrics(
    core: dict, storage: dict | None, scenes: list[dict], warm: dict | None
) -> dict:
    """把各结果 JSON 拍平成「指标名 → {value, unit}」的单一字典。"""
    metrics: dict[str, dict] = {}

    def put(key: str, value, unit: str = "") -> None:
        if value is None or isinstance(value, bool):
            return
        try:
            metrics[key] = {"value": round(float(value), 3), "unit": unit}
        except (TypeError, ValueError):
            pass

    op = core.get("open", {})
    put("open.first_ms", op.get("first_ms"), "ms")
    put("open.warm_ms", op.get("warm_ms"), "ms")
    for q in core.get("queries", []):
        name = q.get("name", "")
        put(f"query.{name}.p50_ms", q.get("p50_ms"), "ms")
        put(f"query.{name}.p95_ms", q.get("p95_ms"), "ms")
    ing = core.get("ingest", {})
    put("ingest.article_1mb_ms", ing.get("article_1mb_ms"), "ms")
    put("ingest.image_import_ms", ing.get("image_import_ms"), "ms")
    put("ingest.thumbnail_512_ms", ing.get("thumbnail_512_ms"), "ms")
    if warm:
        put("warm_thumbs.avg_ms", warm.get("avg_ms"), "ms")
    if storage:
        put("storage.raw_bytes", storage.get("raw", {}).get("total_bytes"), "B")
        put("storage.index_bytes", storage.get("index", {}).get("bytes"), "B")
        put("storage.index_ratio", storage.get("index", {}).get("ratio"), "ratio")
        put("storage.thumb_count", storage.get("thumbs", {}).get("count"))
        put("storage.thumb_avg_kb", storage.get("thumbs", {}).get("avg_kb"), "KB")
        for probe in storage.get("search_groups", []):
            key = "1cn" if "1 字" in probe.get("name", "") else "2cn"
            put(f"storage.search_{key}_p50_ms", probe.get("p50_ms"), "ms")
            put(f"storage.search_{key}_p95_ms", probe.get("p95_ms"), "ms")
        quiet = storage.get("quiet", {})
        put("storage.quiet_scan_cold_ms", quiet.get("cold_ms"), "ms")
        put("storage.quiet_scan_warm_ms", quiet.get("warm_ms"), "ms")
        put("storage.quiet_dim_per_image_us", quiet.get("dim_per_image_us"), "us")
        trash = storage.get("trash", {})
        put("storage.trash_reclaim_ratio", trash.get("reclaim_ratio"), "ratio")
        put("storage.trash_orphan_files", trash.get("orphan_files"))
        put("storage.thumb_cleanup_ratio", trash.get("thumb_cleanup_ratio"), "ratio")
    for scene in scenes:
        name = scene.get("scene", "?")
        frames = scene.get("frames", {})
        put(f"scene.{name}.frames_p95_ms", frames.get("p95_ms"), "ms")
        put(
            f"scene.{name}.peak_private_mb",
            scene.get("memory", {}).get("peak_private_mb"),
            "MB",
        )
        put(f"scene.{name}.idle_cpu_pct", scene.get("idle_cpu", {}).get("median_pct"), "%")
        put(
            f"scene.{name}.memory_reclaim_ratio",
            scene.get("memory_reclaim", {}).get("ratio"),
            "ratio",
        )
        put(
            f"scene.{name}.article_first_open_ms",
            scene.get("article_first_open_ms"),
            "ms",
        )
    return metrics


def metric_direction(key: str, spec: dict) -> str:
    """阈值只给了下限（min）的指标越大越好，其余默认越小越好。"""
    rule = spec.get(key, {})
    if rule.get("min") is not None and rule.get("max") is None:
        return "higher"
    return "lower"


def evaluate_thresholds(metrics: dict, spec: dict) -> tuple[list[dict], list[str]]:
    """按阈值体检；返回（明细行，超标说明列表）。缺测仅在 required 时算违规。"""
    rows: list[dict] = []
    violations: list[str] = []
    for key, rule in spec.items():
        entry = metrics.get(key)
        value = entry.get("value") if isinstance(entry, dict) else None
        limit_max = rule.get("max")
        limit_min = rule.get("min")
        required = bool(rule.get("required", False))
        if value is None:
            status = "缺测" if required else "跳过"
            rows.append({"metric": key, "value": None, "rule": rule, "status": status})
            if required:
                violations.append(f"{key}: 缺测（必需指标）")
            continue
        ok = True
        if limit_max is not None and value > limit_max:
            ok = False
        if limit_min is not None and value < limit_min:
            ok = False
        rows.append({"metric": key, "value": value, "rule": rule, "status": "OK" if ok else "超标"})
        if not ok:
            bounds = []
            if limit_max is not None:
                bounds.append(f"≤ {limit_max}")
            if limit_min is not None:
                bounds.append(f"≥ {limit_min}")
            violations.append(f"{key}: 实测 {value} 超出 {' / '.join(bounds)}")
    return rows, violations


def fmt_value(value) -> str:
    if value is None:
        return "—"
    if isinstance(value, float):
        return f"{value:g}"
    return str(value)


def compare_metrics(
    current: dict, baseline: dict, spec: dict, pct: float = 20.0
) -> tuple[list[dict], list[str]]:
    """基线对比；恶化超过 pct% 判回归（方向由阈值语义决定，缺省越小越好）。"""
    rows: list[dict] = []
    regressions: list[str] = []
    for key in sorted(current):
        entry = current.get(key)
        cur = entry.get("value") if isinstance(entry, dict) else None
        if cur is None:
            continue
        base_entry = baseline.get(key)
        base = base_entry.get("value") if isinstance(base_entry, dict) else base_entry
        if base is None or isinstance(base, bool):
            rows.append(
                {"metric": key, "baseline": None, "current": cur, "delta_pct": None, "status": "新增"}
            )
            continue
        direction = metric_direction(key, spec)
        delta: float | None = None
        if base == 0:
            worse = cur > 0 and direction == "lower"
        else:
            delta = (cur - base) / abs(base) * 100.0
            worse = delta < -pct if direction == "higher" else delta > pct
        status = "回归" if worse else "OK"
        rows.append(
            {
                "metric": key,
                "baseline": base,
                "current": cur,
                "delta_pct": None if delta is None else round(delta, 1),
                "status": status,
            }
        )
        if worse:
            shown = "—" if delta is None else f"{round(delta, 1):+}%"
            regressions.append(f"{key}: {fmt_value(base)} → {fmt_value(cur)}（{shown}）")
    return rows, regressions


def self_test() -> int:
    """纯 Python 自检：阈值判定、基线对比、指标拍平、阈值文件结构。"""
    failures: list[str] = []
    checks = 0

    def check(name: str, cond: bool, detail: str = "") -> None:
        nonlocal checks
        checks += 1
        if not cond:
            failures.append(f"{name}: {detail}")

    spec = {
        "a_ms": {"max": 10, "required": True},
        "b_ratio": {"min": 0.9},
        "c_missing": {"max": 1, "required": True},
        "d_optional": {"max": 1},
    }
    metrics = {"a_ms": {"value": 5}, "b_ratio": {"value": 0.95}}
    rows, violations = evaluate_thresholds(metrics, spec)
    status = {r["metric"]: r["status"] for r in rows}
    check("阈值-通过", status.get("a_ms") == "OK" and status.get("b_ratio") == "OK", str(status))
    check("阈值-缺测必需项违规", any("c_missing" in v for v in violations), str(violations))
    check("阈值-缺测可选项跳过", status.get("d_optional") == "跳过", str(status))
    bad = {"a_ms": {"value": 11}, "b_ratio": {"value": 0.5}, "c_missing": {"value": 0}}
    _, violations = evaluate_thresholds(bad, spec)
    check("阈值-上限超标", any("a_ms" in v for v in violations), str(violations))
    check("阈值-下限超标", any("b_ratio" in v for v in violations), str(violations))

    base = {"x_ms": {"value": 100}, "r_ratio": {"value": 0.5}, "flat": {"value": 3}}
    cur = {
        "x_ms": {"value": 125},
        "r_ratio": {"value": 0.3},
        "flat": {"value": 3},
        "brand_new": {"value": 1},
    }
    spec2 = {"r_ratio": {"min": 0.2}}
    rows, regressions = compare_metrics(cur, base, spec2, 20)
    check("对比-越小越好恶化算回归", any("x_ms" in r for r in regressions), str(regressions))
    check("对比-越大越好下降算回归", any("r_ratio" in r for r in regressions), str(regressions))
    check("对比-阈值内不算回归", not any("flat" in r for r in regressions), str(regressions))
    status = {row["metric"]: row["status"] for row in rows}
    check("对比-新增指标标记", status.get("brand_new") == "新增", str(status))
    rows, regressions = compare_metrics(
        {"x_ms": {"value": 110}}, {"x_ms": {"value": 100}}, {}, 20
    )
    check("对比-20%以内放行", not regressions and rows[0]["status"] == "OK", str(rows))

    core = {
        "open": {"first_ms": 1234.5, "warm_ms": 1.2},
        "queries": [{"name": "中文两字 风景", "p50_ms": 60.0, "p95_ms": 66.0}],
        "ingest": {"article_1mb_ms": 38.0, "image_import_ms": 1.0, "thumbnail_512_ms": 2.0},
    }
    storage = {
        "raw": {"total_bytes": 100},
        "index": {"bytes": 10, "ratio": 0.1},
        "thumbs": {"count": 5, "avg_kb": 32.4},
        "search_groups": [{"name": "中文 1 字", "p50_ms": 70.0, "p95_ms": 75.0}],
        "quiet": {"cold_ms": 40.0, "warm_ms": 2.0, "dim_per_image_us": 30.0},
        "trash": {"reclaim_ratio": 1.0, "orphan_files": 0, "thumb_cleanup_ratio": 1.0},
    }
    scenes = [
        {
            "scene": "gallery-scroll",
            "frames": {"p95_ms": 8.3},
            "memory": {"peak_private_mb": 400.0},
            "memory_reclaim": {"ratio": 0.02},
            "idle_cpu": {"median_pct": 0.5},
        }
    ]
    m = build_metrics(core, storage, scenes, {"avg_ms": 15.0})
    check("指标-open", m["open.warm_ms"]["value"] == 1.2, str(m.get("open.warm_ms")))
    check(
        "指标-查询P95",
        m["query.中文两字 风景.p95_ms"]["value"] == 66.0,
        str(m.get("query.中文两字 风景.p95_ms")),
    )
    check("指标-存储索引比", m["storage.index_ratio"]["value"] == 0.1)
    check("指标-短词搜索", m["storage.search_1cn_p95_ms"]["value"] == 75.0)
    check("指标-内存回落比", m["scene.gallery-scroll.memory_reclaim_ratio"]["value"] == 0.02)
    check("指标-待机CPU", m["scene.gallery-scroll.idle_cpu_pct"]["value"] == 0.5)
    check("指标-布尔值不入表", "storage.trash_orphan_files" not in m or m["storage.trash_orphan_files"]["value"] == 0.0)

    data = load_thresholds(ROOT / "tools" / "perf" / "thresholds.json")
    check("阈值文件-smoke", len(thresholds_for_mode(data, "smoke")) >= 5)
    check("阈值文件-full", len(thresholds_for_mode(data, "full")) >= 5)

    parsed = parse_article_first_open(
        [
            "BOOT first_frame 100ms",
            "CLIP_READY bytes=204800 proc=1200ms",
            "ARTICLE_FIRST_OPEN_MS 2450.7ms bytes=204800",
        ]
    )
    check(
        "解析-ARTICLE_FIRST_OPEN_MS",
        parsed == {"ms": 2450.7, "bytes": 204800},
        str(parsed),
    )
    check(
        "解析-空列表",
        parse_article_first_open(["BOOT first_frame 100ms"]) is None,
    )

    cpu = cpu_pct_stats(
        [
            {"t": 0.0, "cpu_s": 1.0},
            {"t": 1.0, "cpu_s": 1.02},
            {"t": 2.0, "cpu_s": 1.04},
        ],
        0.0,
        2.0,
    )
    check("CPU-中位占用率", cpu is not None and cpu["median_pct"] == 2.0, str(cpu))

    for name in failures:
        print(f"[self-test][fail] {name}")
    if failures:
        print(f"自检失败：{len(failures)}/{checks}")
        return 1
    print(f"自检通过：{checks} 项")
    return 0


def main() -> None:
    ap = argparse.ArgumentParser(description="Fullfold 性能基准一键复现")
    ap.add_argument("--mode", choices=sorted(MODES), default="full")
    ap.add_argument("--out", type=Path, default=DEFAULT_OUT)
    ap.add_argument("--bin", type=Path, default=BIN)
    ap.add_argument("--skip-build", action="store_true", help="跳过 cargo build，直接用现有二进制")
    ap.add_argument("--skip-scroll", action="store_true", help="只跑核心指标，不启动 GUI")
    ap.add_argument(
        "--thresholds",
        type=Path,
        default=ROOT / "tools" / "perf" / "thresholds.json",
        help="退化红线阈值文件（默认 tools/perf/thresholds.json）",
    )
    ap.add_argument(
        "--check-thresholds",
        action="store_true",
        help="按 thresholds.json 做红线体检，超标在汇总中标红并以退出码 1 结束",
    )
    ap.add_argument(
        "--compare",
        type=Path,
        default=None,
        help="与上次基线（metrics.json 或 summary.json）对比，恶化超过 regression_pct 判回归",
    )
    ap.add_argument(
        "--self-test",
        action="store_true",
        help="只跑阈值判定 / 基线对比 / 汇总解析的自检，不构建不实测",
    )
    args = ap.parse_args()

    if args.self_test:
        raise SystemExit(self_test())

    cfg = MODES[args.mode]
    mode_dir = args.out / args.mode
    logs = mode_dir / "logs"
    results = mode_dir / "results"
    lib = mode_dir / "library"
    logs.mkdir(parents=True, exist_ok=True)
    results.mkdir(parents=True, exist_ok=True)

    started = datetime.now().astimezone()
    log(f"Fullfold 性能基准 · mode={args.mode} · {started.isoformat(timespec='seconds')}")
    log(f"证据目录：{mode_dir}")

    guard_before = guard_snapshot()
    (results / "env-guard-before.json").write_text(
        json.dumps(guard_before, ensure_ascii=False, indent=2), encoding="utf-8"
    )

    git = subprocess.run(
        ["git", "rev-parse", "HEAD"], cwd=ROOT, capture_output=True, text=True
    ).stdout.strip()
    branch = subprocess.run(
        ["git", "rev-parse", "--abbrev-ref", "HEAD"], cwd=ROOT, capture_output=True, text=True
    ).stdout.strip()

    if not args.skip_build:
        log("[build] cargo build --release --locked …")
        build_release(logs / "build.log", with_app=not args.skip_scroll)
    if not args.skip_scroll and not args.bin.is_file():
        raise SystemExit(f"找不到 release 二进制：{args.bin}，请去掉 --skip-build 重新运行")
    if not PERF_BENCH_BIN.is_file():
        raise SystemExit(
            f"找不到 perf_bench：{PERF_BENCH_BIN}，请去掉 --skip-build 重新运行"
        )

    log(f"[gen] 合成 {cfg['items']} 条混合库 → {lib}")
    perf_bench(
        [
            "gen",
            str(lib),
            "--items",
            str(cfg["items"]),
            "--json",
            str(results / "gen.json"),
        ],
        logs / "gen.log",
    )

    log("[core] 冷/热启动、检索筛选、入库")
    perf_bench(
        [
            "core",
            str(lib),
            "--reps",
            str(cfg["reps"]),
            "--ingest-images",
            str(cfg["ingest_images"]),
            "--ingest-dir",
            str(mode_dir / "ingest-library"),
            "--json",
            str(results / "core.json"),
        ],
        logs / "core.log",
    )

    log("[thumbs] 预热 512px 缩略图（图库滚动实测前置）")
    perf_bench(
        ["warm-thumbs", str(lib), "--json", str(results / "warm-thumbs.json")],
        logs / "warm-thumbs.log",
    )

    min_list = int(cfg["items"] * 0.3)

    def scene_retry(**kwargs) -> dict:
        for attempt in range(2):
            r = run_scene(**kwargs)
            ok = (
                "error" not in r
                and r.get("memory_handle", True)
                and (kwargs["scroll_steps"] == 0 or r.get("frames", {}).get("samples", 0) >= 20)
            )
            r["attempt"] = attempt + 1
            if ok:
                return r
            log(f"[scene] {kwargs['name']} 数据无效，重试（{r.get('error', '帧数不足')}）")
            time.sleep(1.0)
        return r

    scenes = []
    if not args.skip_scroll:
        scenes.append(
            scene_retry(
                name="cold-idle", bin_path=args.bin, lib=lib, base=mode_dir, scroll_space=None, scroll_steps=0, cold=True, idle_window=cfg["idle_window_s"]
            )
        )
        scenes.append(
            scene_retry(
                name="warm-idle", bin_path=args.bin, lib=lib, base=mode_dir, scroll_space=None, scroll_steps=0, cold=False, idle_window=cfg["idle_window_s"]
            )
        )
        scenes.append(
            scene_retry(
                name="reader-scroll", bin_path=args.bin, lib=lib, base=mode_dir, scroll_space="clips", scroll_steps=cfg["scroll_steps"], cold=False, click_before_scroll=True, min_clip_bytes=200_000, min_list_total=min_list
            )
        )
        scenes.append(
            scene_retry(
                name="gallery-scroll", bin_path=args.bin, lib=lib, base=mode_dir, scroll_space="gallery", scroll_steps=cfg["scroll_steps"], cold=False, min_list_total=min_list, reclaim=True
            )
        )
    (results / "scenes.json").write_text(
        json.dumps(scenes, ensure_ascii=False, indent=2), encoding="utf-8"
    )

    log("[storage] 磁盘占用、回收站释放、Quiet 扫描、短词全局搜索")
    perf_bench(
        [
            "storage",
            str(lib),
            "--reps",
            str(cfg["reps"]),
            "--quiet-dir",
            str(mode_dir / "quiet-repo"),
            "--quiet-images",
            "1000",
            "--trash-dir",
            str(mode_dir / "storage-delete-library"),
            "--json",
            str(results / "storage.json"),
        ],
        logs / "storage.log",
    )

    guard_after = guard_snapshot()
    (results / "env-guard-after.json").write_text(
        json.dumps(guard_after, ensure_ascii=False, indent=2), encoding="utf-8"
    )
    guard_ok = guard_before == guard_after
    failures: list[str] = []
    if not guard_ok:
        failures.append("用户真实设置目录文件被改写")
    for scene in scenes:
        name = scene["scene"]
        if "error" in scene:
            failures.append(f"{name}: {scene['error']}")
        if not scene.get("memory_handle", True):
            failures.append(f"{name}: 无法打开进程内存句柄")
        if name.endswith("-scroll") and scene.get("frames", {}).get("samples", 0) < 20:
            failures.append(f"{name}: 帧样本不足 20")
        if name == "reader-scroll" and scene.get("clip_ready_bytes", 0) < 200_000:
            failures.append(f"{name}: 阅读正文不足 200 KB")
        if name == "gallery-scroll" and scene.get("list_total", 0) < min_list:
            failures.append(f"{name}: 图库列表不是全量")

    core = json.loads((results / "core.json").read_text(encoding="utf-8"))
    storage = load_json(results / "storage.json")
    warm = load_json(results / "warm-thumbs.json")
    metrics = build_metrics(core, storage, scenes, warm)
    (results / "metrics.json").write_text(
        json.dumps(
            {
                "mode": args.mode,
                "generated_at": datetime.now().astimezone().isoformat(timespec="seconds"),
                "metrics": metrics,
            },
            ensure_ascii=False,
            indent=2,
        ),
        encoding="utf-8",
    )

    threshold_rows: list[dict] = []
    threshold_violations: list[str] = []
    compare_rows: list[dict] = []
    compare_regressions: list[str] = []
    regression_pct = 20.0
    if args.check_thresholds or args.compare:
        thresholds_data = load_thresholds(args.thresholds)
        regression_pct = float(thresholds_data.get("regression_pct", 20))
        mode_spec = thresholds_for_mode(thresholds_data, args.mode)
        if args.check_thresholds:
            if not mode_spec:
                failures.append(f"thresholds.json 缺少 {args.mode} 档位")
            else:
                threshold_rows, threshold_violations = evaluate_thresholds(metrics, mode_spec)
                failures.extend(f"阈值超标 {item}" for item in threshold_violations)
        if args.compare:
            baseline = load_json(args.compare)
            if baseline is None:
                failures.append(f"无法读取基线文件：{args.compare}")
            else:
                compare_rows, compare_regressions = compare_metrics(
                    metrics, baseline_metrics(baseline), mode_spec, regression_pct
                )
                failures.extend(f"基线回归 {item}" for item in compare_regressions)

    summary = {
        "mode": args.mode,
        "started_at": started.isoformat(timespec="seconds"),
        "finished_at": datetime.now().astimezone().isoformat(timespec="seconds"),
        "git": {"commit": git, "branch": branch},
        "binary": {
            "path": str(args.bin),
            "sha256": sha256_file(args.bin),
            "bytes": args.bin.stat().st_size if args.bin.is_file() else None,
        },
        "config": cfg,
        "library": str(lib),
        "evidence": str(mode_dir),
        "user_settings_unchanged": guard_ok,
        "failures": failures,
        "metrics": metrics,
        "thresholds": {
            "file": str(args.thresholds),
            "checked": bool(args.check_thresholds),
            "rows": threshold_rows,
            "violations": threshold_violations,
        },
        "compare": {
            "baseline": str(args.compare) if args.compare else None,
            "regression_pct": regression_pct,
            "rows": compare_rows,
            "regressions": compare_regressions,
        },
    }
    (results / "summary.json").write_text(
        json.dumps(summary, ensure_ascii=False, indent=2), encoding="utf-8"
    )
    lines = ["# Fullfold 性能基准实测摘要", ""]
    lines.append(f"- 模式：`{args.mode}`，库规模 {cfg['items']} 条")
    lines.append(f"- 提交：`{git}`（{branch}）")
    lines.append(f"- 用户设置未被改写：{'是' if guard_ok else '否'}")
    lines.append("")
    lines.append("## 启动")
    lines.append(f"- 核心库冷启动 {core['open']['first_ms']:.0f} ms，热启动 {core['open']['warm_ms']:.1f} ms")
    for scene in scenes:
        m = scene.get("markers", {})
        target = ""
        if scene["scene"] == "reader-scroll":
            target = f"，正文 {scene.get('clip_ready_bytes', '—')} B"
            if scene.get("article_first_open_ms") is not None:
                target += f"，长文首开 {scene['article_first_open_ms']} ms"
        elif scene["scene"] == "gallery-scroll":
            target = f"，图库 {scene.get('list_total', '—')} 条"
        lines.append(
            f"- {scene['scene']}：窗口 {m.get('window', '—')} ms，首帧 {m.get('first_frame', '—')} ms，"
            f"READY {m.get('ready_proc_ms', '—')} ms，内存 {scene.get('memory', {}).get('idle_private_mb', '—')} MB{target}"
        )
    lines.append("")
    lines.append("## 检索与筛选（ms）")
    lines.append("| 场景 | P50 | P95 | Max | 命中 |")
    lines.append("|---|---:|---:|---:|---:|")
    for q in core["queries"]:
        lines.append(
            f"| {q['name']} | {q['p50_ms']:.2f} | {q['p95_ms']:.2f} | {q['max_ms']:.2f} | {q['total']} |"
        )
    lines.append("")
    lines.append("## 帧间隔与内存")
    lines.append("| 场景 | 帧数 | P50 | P95 | Max | 超预算 | 滚动内存峰值 |")
    lines.append("|---|---:|---:|---:|---:|---:|---:|")
    for scene in scenes:
        f = scene.get("frames", {})
        mem = scene.get("memory", {})
        lines.append(
            f"| {scene['scene']} | {f.get('samples', '—')} | {f.get('p50_ms', '—')} | "
            f"{f.get('p95_ms', '—')} | {f.get('max_ms', '—')} | {f.get('over_budget', '—')} | "
            f"{mem.get('scroll_peak_private_mb', mem.get('peak_private_mb', '—'))} MB |"
        )
    lines.append("")
    lines.append("## 入库")
    ing = core["ingest"]
    lines.append(
        f"- 1MB 文章：{ing['article_1mb_ms']:.0f} ms；"
        f"{ing['images']} 张图片导入 {ing['image_import_ms']:.0f} ms，"
        f"缩略图 {ing['thumbnail_512_ms']:.0f} ms，合计 {ing['total_ms']:.0f} ms"
    )
    if storage:
        raw = storage.get("raw", {})
        index = storage.get("index", {})
        thumbs = storage.get("thumbs", {})
        lines.append("")
        lines.append("## 存储占用（磁盘真实字节）")
        lines.append("| 项目 | 数值 |")
        lines.append("|---|---:|")
        lines.append(f"| 原始素材（files/ + item.json） | {raw.get('total_bytes', 0):,} B |")
        lines.append(
            f"| `.fullfold/index.db`（含 WAL） | {index.get('bytes', 0):,} B"
            f"（占原始数据 {index.get('ratio', 0) * 100:.1f}%） |"
        )
        lines.append(
            f"| `cache/thumbs/` | {thumbs.get('bytes', 0):,} B，"
            f"{thumbs.get('count', 0)} 张，张均 {thumbs.get('avg_kb', 0):.1f} KB |"
        )
        trash = storage.get("trash", {})
        lines.append(
            f"| 回收站闭环（删除 {trash.get('items_deleted', 0)} 条） | 回收 "
            f"{trash.get('reclaimed_bytes', 0):,} B（{trash.get('reclaim_ratio', 0) * 100:.1f}%）；"
            f"孤儿文件 {trash.get('orphan_files', '—')}，回收站残留 {trash.get('trash_left_files', '—')} |"
        )
        quiet = storage.get("quiet", {})
        lines.append("")
        lines.append("## Quiet 扫描与短词全局搜索")
        lines.append(
            f"- Quiet 仓库 {quiet.get('images', '—')} 张图 / {quiet.get('docs', '—')} 篇文档："
            f"首扫 {quiet.get('cold_ms', 0):.1f} ms，增量 {quiet.get('warm_ms', 0):.1f} ms，"
            f"宽高解析 {quiet.get('dim_per_image_us', 0):.1f} µs/张"
        )
        lines.append("| 短词 | P50 | P95 | Max | 标题命中 | 正文命中 |")
        lines.append("|---|---:|---:|---:|---:|---:|")
        for probe in storage.get("search_groups", []):
            lines.append(
                f"| {probe.get('name', '')}「{probe.get('text', '')}」 | "
                f"{probe.get('p50_ms', 0):.2f} | {probe.get('p95_ms', 0):.2f} | "
                f"{probe.get('max_ms', 0):.2f} | {probe.get('title_total', 0)} | "
                f"{probe.get('body_total', 0)} |"
            )
    if scenes:
        lines.append("")
        lines.append("## 待机 CPU 与内存回落")
        lines.append("| 场景 | 待机 CPU 中位 | 内存峰值 | 回落后稳态 | 回落比 |")
        lines.append("|---|---:|---:|---:|---:|")
        for scene in scenes:
            cpu = scene.get("idle_cpu", {})
            mr = scene.get("memory_reclaim", {})
            mr_ok = bool(mr) and "error" not in mr
            cpu_txt = f"{cpu['median_pct']} %" if cpu else "—"
            peak_txt = f"{mr['peak_mb']} MB" if mr_ok else "—"
            steady_txt = f"{mr['steady_mb']} MB" if mr_ok else "—"
            ratio_txt = f"{mr['ratio'] * 100:.1f} %" if mr_ok else "—"
            lines.append(
                f"| {scene['scene']} | {cpu_txt} | {peak_txt} | {steady_txt} | {ratio_txt} |"
            )
    if threshold_rows:
        lines.append("")
        lines.append(f"## 阈值体检（{args.mode} 档 · {args.thresholds.name}）")
        lines.append("| 指标 | 实测 | 阈值 | 状态 |")
        lines.append("|---|---:|---|---|")
        for row in threshold_rows:
            rule = row["rule"]
            bounds = []
            if rule.get("max") is not None:
                bounds.append(f"≤ {fmt_value(rule['max'])}")
            if rule.get("min") is not None:
                bounds.append(f"≥ {fmt_value(rule['min'])}")
            mark = "**超标**" if row["status"] == "超标" else row["status"]
            lines.append(
                f"| {row['metric']} | {fmt_value(row['value'])} | {' / '.join(bounds) or '—'} | {mark} |"
            )
    if compare_rows:
        lines.append("")
        lines.append(f"## 基线对比（警戒线 +{regression_pct:g}%）")
        lines.append("| 指标 | 基线 | 本次 | 变化 | 判定 |")
        lines.append("|---|---:|---:|---:|---|")
        for row in compare_rows:
            delta = (
                f"{row['delta_pct']:+}%"
                if row.get("delta_pct") is not None
                else ("—" if row["status"] != "新增" else "新增")
            )
            mark = "**回归**" if row["status"] == "回归" else row["status"]
            lines.append(
                f"| {row['metric']} | {fmt_value(row.get('baseline'))} | "
                f"{fmt_value(row.get('current'))} | {delta} | {mark} |"
            )
    if failures:
        lines.append("")
        lines.append("## 失败")
        for failure in failures:
            lines.append(f"- {failure}")
    (mode_dir / "summary.md").write_text("\n".join(lines) + "\n", encoding="utf-8")

    log("")
    log(f"[done] 汇总：{mode_dir / 'summary.md'}")
    log(f"[done] JSON：{mode_dir / 'results'}")
    log(f"[done] 用户设置未改写：{guard_ok}")
    log(f"[done] 合成库保留在：{lib}（可手动删除，全部在仓库外）")
    if failures:
        for failure in failures:
            log(f"[fail] {failure}")
        raise SystemExit(1)


if __name__ == "__main__":
    main()
