#!/usr/bin/env python3
"""Fullfold 性能基准一键复现入口（Windows / macOS）。

用法：
    python3 tools/perf/run.py --mode smoke          # 千级快速验证
    python3 tools/perf/run.py --mode full           # 万级完整基准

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
    "smoke": {"items": 1000, "reps": 10, "ingest_images": 10, "scroll_steps": 240},
    "full": {"items": 10000, "reps": 20, "ingest_images": 50, "scroll_steps": 600},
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
else:
    _libsystem = ctypes.CDLL("/usr/lib/libSystem.B.dylib")
    _libsystem.proc_pid_rusage.argtypes = [ctypes.c_int, ctypes.c_int, ctypes.c_void_p]
    _libsystem.proc_pid_rusage.restype = ctypes.c_int
    _MAC_RUSAGE_INFO_V4 = 4
    _MAC_RUSAGE_BUF_LEN = 384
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

    def mac_sample_memory(pid: int) -> tuple[float, float] | None:
        buf = ctypes.create_string_buffer(_MAC_RUSAGE_BUF_LEN)
        rc = _libsystem.proc_pid_rusage(pid, _MAC_RUSAGE_INFO_V4, ctypes.byref(buf))
        if rc != 0:
            return None
        res_bytes = struct.unpack_from("<Q", buf.raw, _MAC_RESIDENT_OFFSET)[0]
        phys_bytes = struct.unpack_from("<Q", buf.raw, _MAC_PHYS_FOOTPRINT_OFFSET)[0]
        return (phys_bytes / (1024 * 1024), res_bytes / (1024 * 1024))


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


def build_release(log_path: Path) -> None:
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
    """按 50ms 采样进程内存。"""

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
                            }
                        )
            else:
                mem = mac_sample_memory(self.pid)
                if mem is not None:
                    phys_mb, res_mb = mem
                    with self.lock:
                        self.samples.append(
                            {
                                "t": time.monotonic(),
                                "ws_mb": res_mb,
                                "private_mb": phys_mb,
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
            time.sleep(10.0)
            phase_samples = []
            end = time.monotonic()
            idle_samples = [s for s in (sampler.snapshot() if sampler else []) if s["t"] >= end - 5.0]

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


def main() -> None:
    ap = argparse.ArgumentParser(description="Fullfold 性能基准一键复现")
    ap.add_argument("--mode", choices=sorted(MODES), default="full")
    ap.add_argument("--out", type=Path, default=DEFAULT_OUT)
    ap.add_argument("--bin", type=Path, default=BIN)
    ap.add_argument("--skip-build", action="store_true", help="跳过 cargo build，直接用现有二进制")
    ap.add_argument("--skip-scroll", action="store_true", help="只跑核心指标，不启动 GUI")
    args = ap.parse_args()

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
        build_release(logs / "build.log")
    if not args.bin.is_file():
        raise SystemExit(f"找不到 release 二进制：{args.bin}，请去掉 --skip-build 重新运行")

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
        scenes.append(scene_retry(name="cold-idle", bin_path=args.bin, lib=lib, base=mode_dir, scroll_space=None, scroll_steps=0, cold=True))
        scenes.append(scene_retry(name="warm-idle", bin_path=args.bin, lib=lib, base=mode_dir, scroll_space=None, scroll_steps=0, cold=False))
        scenes.append(
            scene_retry(
                name="reader-scroll", bin_path=args.bin, lib=lib, base=mode_dir, scroll_space="clips", scroll_steps=cfg["scroll_steps"], cold=False, click_before_scroll=True, min_clip_bytes=200_000, min_list_total=min_list
            )
        )
        scenes.append(
            scene_retry(
                name="gallery-scroll", bin_path=args.bin, lib=lib, base=mode_dir, scroll_space="gallery", scroll_steps=cfg["scroll_steps"], cold=False, min_list_total=min_list
            )
        )
    (results / "scenes.json").write_text(
        json.dumps(scenes, ensure_ascii=False, indent=2), encoding="utf-8"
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
    }
    (results / "summary.json").write_text(
        json.dumps(summary, ensure_ascii=False, indent=2), encoding="utf-8"
    )

    core = json.loads((results / "core.json").read_text(encoding="utf-8"))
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
