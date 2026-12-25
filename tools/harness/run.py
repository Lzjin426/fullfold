#!/usr/bin/env python3
"""Fullfold 无焦点 GUI 测试脚手架（Phase 1）。

用非默认 debug 特性 `gpui-driver` 编译的 `fullfold`，经 `GPUI_KIT_DRIVER=stdin`
逐行发送剧本命令并收集 JSON 应答；示例库复制到临时隔离工作区，`APPDATA` /
`LOCALAPPDATA` / `HOME` / `USERPROFILE` 全部重定向，绝不触碰真实图库与正式设置。

用法：
    python tools/harness/run.py --self-test
    python tools/harness/run.py --plan tools/harness/scenarios/smoke.txt
    python tools/harness/run.py --scenario tools/harness/scenarios/smoke.txt \
        --library <示例库路径> --out <仓库外证据目录>

剧本是纯文本逐行命令（`#` 注释）：driver 命令原样转发（windows / resize / click /
type / key / wait / frame / appearance / foreground / find / move / drag / down / up /
scroll / target / record / screenshot / quit）；脚手架层命令：
  shot [name]        发送 screenshot <out>/<name>.png
  wheel DX DY [at X Y | at <selector>]  按最近 click/move 位置或显式目标滚动
  pointers [label]   只读采样系统指针与前台窗口
  bench [label]      记录阶段耗时标记（性能门禁留待 Phase 3）
平台边界：macOS 后台无焦点 + Metal 离屏截图；Linux 截图需 WGPU；
Windows 无后台免焦点与离屏渲染，须在独立 VM / Sandbox 运行（默认拒绝启动）。
"""

from __future__ import annotations

import argparse
import ctypes
import json
import math
import os
import queue
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from dataclasses import dataclass
from datetime import datetime, timezone
from pathlib import Path

IS_WIN = sys.platform == "win32"
ROOT = Path(__file__).resolve().parents[2]
HARNESS_DIR = Path(__file__).resolve().parent
SHARED_MOCK_DIR = ROOT / "shared-mock"
SCENARIOS_DIR = HARNESS_DIR / "scenarios"
TESTS_DIR = HARNESS_DIR / "tests"
EXE_NAME = "fullfold.exe" if IS_WIN else "fullfold"

LIBRARY_MINIMAL = {
    "schema_version": 1, "id": "lib_harness", "name": "Fullfold Harness",
    "folders": [], "clip_tags": [], "gallery_tags": [],
}

# 继承环境里这些变量会把运行引向真实图库、真实设置、外部 CLI 或启用诊断/性能日志（污染 stdout 协议）。
STRIPPED_ENV_KEYS = tuple(
    "FULLFOLD_FAKE FULLFOLD_DEMO_LIB FULLFOLD_SHOWCASE_SCENE FULLFOLD_DEVTOOLS "
    "FULLFOLD_DEVTOOLS_STATE FULLFOLD_DEVTOOLS_CMD FULLFOLD_THEME FULLFOLD_LOG_DIR "
    "FULLFOLD_PERF FULLFOLD_UPDATE_API FULLFOLD_UPDATE_RELAY FULLFOLD_UPDATE_FALLBACK "
    "FULLFOLD_UPDATE_SCENE FULLFOLD_UPDATE_AUTODOWNLOAD FULLFOLD_ISOLATED "
    "FULLFOLD_TEST_LIBRARY FULLFOLD_QUIET_CLI FULLFOLD_OBSIDIAN_CLI FULLFOLD_STAGE_DIR "
    "FULLFOLD_APPLE_SYNTHETIC_DIR FULLFOLD_ENGINES_DIR FULLFOLD_FEEDBACK_ENDPOINT "
    "FULLFOLD_WEBVIEW_LOG GPUI_KIT_DRIVER GPUI_KIT_DRIVER_FOREGROUND GPUI_KIT_DRIVER_SIZE".split()
)

# 复制示例库时排除的机密 / 可重建 / 易锁文件，避免把配对 token 或旧索引带进测试。
LIBRARY_COPY_IGNORE = ("bridge.json", "index.db", "index.db-wal", "index.db-shm", "cache", "staging")

SHOT_NAME_RE = re.compile(r"^[A-Za-z0-9._-]+$")
SHOT_PNG_NAME = "shot.png"

def encode_driver_token(value: str, what: str = "参数") -> str:
    """按 gpui-kit driver 的 tokenize 规则编码单个协议 token。

    driver 按空白切词；双引号内支持 `\\"` / `\\\\` 转义（`\\n` / `\\t` 会被解码），
    单引号内不支持转义；引号外反斜杠是普通字符。无空白、引号与控制字符时原样输出，
    其余用双引号包裹并把 `\\`、`"` 各自转义；控制字符无法安全编码，直接拒绝。
    """
    if not value:
        raise HarnessError(f"{what}不能为空")
    bad = next((c for c in value if ord(c) < 0x20 or ord(c) == 0x7F), None)
    if bad is not None:
        raise HarnessError(f"{what}包含无法安全编码的控制字符 {bad!r}：{value!r}")
    if not any(c.isspace() or c in "\"'" for c in value):
        return value
    return '"' + value.replace("\\", "\\\\").replace('"', '\\"') + '"'

def screenshot_command(out_dir: Path, name: str) -> str:
    return f"screenshot {encode_driver_token(str(out_dir / name), '截图路径')}"

class HarnessError(Exception):
    """可预期的使用/环境错误（退出码 2）。"""

class PlanError(HarnessError):
    """剧本语法错误。"""

@dataclass
class Step:
    line_no: int
    raw: str
    op: str
    driver: str | None = None
    shot_name: str | None = None
    wheel: tuple[float, float, str | None] | None = None
    label: str | None = None
    quit: bool = False


def platform_capabilities(platform: str | None = None) -> dict:
    platform = platform or sys.platform
    if platform == "darwin":
        return {
            "platform": platform,
            "no_focus": True,
            "screenshot": True,
            "socket": True,
            "note": "macOS：gpui-kit driver 后台无焦点（Prohibited）+ Metal 离屏截图",
        }
    if platform == "win32":
        return {
            "platform": platform,
            "no_focus": False,
            "screenshot": False,
            "socket": False,
            "note": "Windows：无后台免焦点、无离屏渲染、无 Unix socket；需在独立 VM / Windows Sandbox 内运行",
        }
    if platform.startswith("linux"):
        return {
            "platform": platform,
            "no_focus": False,
            "screenshot": True,
            "socket": True,
            "note": "Linux：截图需 WGPU/软件 Vulkan，driver 不提供后台免焦点，建议无头显示会话",
        }
    return {
        "platform": platform,
        "no_focus": False,
        "screenshot": False,
        "socket": False,
        "note": f"未验证平台：{platform}",
    }

def launch_guard(platform: str, allow_focus_steal: bool) -> str | None:
    """非 macOS 平台会弹出真实窗口并抢前台；未显式授权时拒绝启动。"""
    caps = platform_capabilities(platform)
    if caps["no_focus"] or allow_focus_steal:
        return None
    return (
        f"{caps['note']}。为避免打扰当前桌面，默认拒绝在此平台启动 GUI；"
        "请在独立 VM / Windows Sandbox 内加 --allow-focus-steal 运行，"
        "或先用 --plan 干跑展开剧本。"
    )

def _sample_windows() -> dict:
    try:
        user32 = ctypes.windll.user32
        hwnd = user32.GetForegroundWindow()
        n = user32.GetWindowTextLengthW(hwnd)
        buf = ctypes.create_unicode_buffer(n + 1)
        user32.GetWindowTextW(hwnd, buf, n + 1)
        pid = ctypes.c_ulong()
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(pid))
        fg = {"hwnd": int(hwnd), "title": buf.value, "pid": int(pid.value)}
    except Exception as exc:  # pragma: no cover - 仅真实宿主触发
        fg = {"error": str(exc)}
    try:
        class POINT(ctypes.Structure):
            _fields_ = [("x", ctypes.c_long), ("y", ctypes.c_long)]
        p = POINT()
        if user32.GetCursorPos(ctypes.byref(p)):
            cur = {"x": int(p.x), "y": int(p.y)}
        else:
            cur = {"error": "GetCursorPos failed"}
    except Exception as exc:  # pragma: no cover
        cur = {"error": str(exc)}
    return {"platform": "win32", "supported": True, "cursor": cur, "foreground": fg}

def _sample_macos() -> dict:
    try:
        cg = ctypes.cdll.LoadLibrary("/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics")
        cg.CGEventCreate.restype = ctypes.c_void_p
        cg.CGEventCreate.argtypes = [ctypes.c_void_p]

        class CGPoint(ctypes.Structure):
            _fields_ = [("x", ctypes.c_double), ("y", ctypes.c_double)]

        cg.CGEventGetLocation.restype = CGPoint
        cg.CGEventGetLocation.argtypes = [ctypes.c_void_p]
        pt = cg.CGEventGetLocation(cg.CGEventCreate(None))
        cur = {"x": round(float(pt.x), 2), "y": round(float(pt.y), 2)}
    except Exception as exc:
        cur = {"error": str(exc)}
    script = (
        'tell application "System Events" to get name of first application '
        "process whose frontmost is true"
    )
    try:
        out = subprocess.run(["osascript", "-e", script], capture_output=True, text=True, timeout=3, check=False)
        name = out.stdout.strip()
        if out.returncode == 0 and name:
            fg = {"app": name}
        else:
            fg = {"error": (out.stderr or out.stdout).strip() or f"osascript rc={out.returncode}"}
    except Exception as exc:
        fg = {"error": str(exc)}
    return {"platform": "darwin", "supported": True, "cursor": cur, "foreground": fg}

def _sample_linux() -> dict:
    out: dict = {"platform": sys.platform, "supported": False}
    try:
        loc = subprocess.run(["xdotool", "getmouselocation", "--shell"], capture_output=True, text=True, timeout=2, check=False)
        if loc.returncode == 0:
            vals = dict(line.split("=", 1) for line in loc.stdout.splitlines() if "=" in line)
            out["cursor"] = {"x": int(vals.get("X", 0)), "y": int(vals.get("Y", 0))}
    except Exception as exc:
        out["cursor_error"] = str(exc)
    return out

def sample_pointers(platform: str | None = None) -> dict:
    """只读采样系统指针与前台窗口；失败时返回 error 字段而不抛异常。"""
    platform = platform or sys.platform
    if platform == "win32":
        return _sample_windows()
    if platform == "darwin":
        return _sample_macos()
    return _sample_linux()


def _finite_number(token: str, what: str, line_no: int) -> float:
    try:
        value = float(token)
    except ValueError:
        raise PlanError(f"第 {line_no} 行：{what} 需要数字，得到 {token!r}") from None
    if not math.isfinite(value):
        raise PlanError(f"第 {line_no} 行：{what} 需要有限数字，得到 {token!r}")
    return value

def _safe_shot_name(name: str, line_no: int) -> str:
    if not SHOT_NAME_RE.match(name) or name in (".", ".."):
        raise PlanError(f"第 {line_no} 行：shot 名称只能是文件名（字母数字 . _ -），得到 {name!r}")
    return name if name.lower().endswith(".png") else name + ".png"

def parse_plan(text: str) -> list[Step]:
    steps: list[Step] = []
    shots = 0
    for line_no, raw_line in enumerate(text.splitlines(), start=1):
        raw = raw_line.strip()
        if not raw or raw.startswith("#"):
            continue
        parts = raw.split(None, 1)
        op = parts[0]
        rest = parts[1].strip() if len(parts) > 1 else ""
        tokens = rest.split()

        def fail(msg: str) -> None:
            raise PlanError(f"第 {line_no} 行：{msg}")

        if op in ("appearance", "foreground"):
            allowed = ("light", "dark") if op == "appearance" else ("on", "off")
            if len(tokens) != 1 or tokens[0] not in allowed:
                fail(f"{op} 只接受 {' 或 '.join(allowed)}")
            steps.append(Step(line_no, raw, op, driver=f"{op} {tokens[0]}"))
        elif op == "resize":
            if len(tokens) != 2:
                fail("resize 需要 W H")
            w, h = _finite_number(tokens[0], "宽度", line_no), _finite_number(tokens[1], "高度", line_no)
            if w < 1 or h < 1:
                fail("resize 宽高必须为正数")
            steps.append(Step(line_no, raw, op, driver=f"resize {w:g} {h:g}"))
        elif op == "wait":
            if len(tokens) != 1 or not tokens[0].isdigit():
                fail("wait 需要毫秒整数")
            steps.append(Step(line_no, raw, op, driver=f"wait {tokens[0]}"))
        elif op == "frame":
            if len(tokens) > 1 or (tokens and not tokens[0].isdigit()):
                fail("frame 需要可选正整数帧数")
            steps.append(Step(line_no, raw, op, driver=raw))
        elif op == "windows":
            if tokens:
                fail("windows 不接受参数")
            steps.append(Step(line_no, raw, op, driver="windows"))
        elif op == "click":
            if not tokens:
                fail("click 需要坐标 `x y` 或选择器（如 id:save）")
            if len(tokens) >= 2 and _looks_number(tokens[0]) and _looks_number(tokens[1]):
                _finite_number(tokens[0], "x", line_no)
                _finite_number(tokens[1], "y", line_no)
            elif not any(":" in t or "=" in t for t in tokens):
                fail("click 需要坐标 `x y` 或选择器（如 id:save）")
            steps.append(Step(line_no, raw, op, driver=f"click {rest}"))
        elif op == "wheel":
            steps.extend(_parse_wheel(line_no, raw, rest, tokens))
        elif op in ("type", "key"):
            if not (rest if op == "type" else tokens):
                fail(f"{op} 需要{'文本' if op == 'type' else '至少一个按键'}")
            steps.append(Step(line_no, raw, op, driver=f"{op} {rest}"))
        elif op == "shot":
            if len(tokens) > 1:
                fail("shot 最多一个文件名")
            shots += 1
            name = _safe_shot_name(tokens[0] if tokens else f"shot-{shots:02d}", line_no)
            steps.append(Step(line_no, raw, op, shot_name=name))
        elif op in ("pointers", "bench"):
            if len(tokens) > 1:
                fail(f"{op} 最多一个标签")
            steps.append(Step(line_no, raw, op, label=rest or None))
        elif op == "quit":
            if tokens:
                fail("quit 不接受参数")
            steps.append(Step(line_no, raw, op, driver="quit", quit=True))
        elif op in ("target", "find", "move", "down", "up", "drag", "scroll", "record", "screenshot"):
            if not rest:
                fail(f"{op} 需要参数")
            steps.append(Step(line_no, raw, op, driver=raw))
        else:
            fail(f"未知命令 {op!r}")
    return steps

def _looks_number(token: str) -> bool:
    try:
        float(token)
        return True
    except ValueError:
        return False

def _parse_wheel(line_no: int, raw: str, rest: str, tokens: list[str]) -> list[Step]:
    if len(tokens) < 2:
        raise PlanError(f"第 {line_no} 行：wheel 需要 DX DY，可选 `at X Y` 或 `at <selector>`")
    dx = _finite_number(tokens[0], "dx", line_no)
    dy = _finite_number(tokens[1], "dy", line_no)
    tail = tokens[2:]
    target: str | None = None
    if tail:
        if tail[0] != "at" or len(tail) < 2:
            raise PlanError(f"第 {line_no} 行：wheel 额外参数只接受 `at X Y` 或 `at <selector>`")
        args = tail[1:]
        if len(args) >= 2 and _looks_number(args[0]) and _looks_number(args[1]) and len(args) == 2:
            x = _finite_number(args[0], "x", line_no)
            y = _finite_number(args[1], "y", line_no)
            target = f"{x:g} {y:g}"
        else:
            if all(":" not in t and "=" not in t for t in args):
                raise PlanError(f"第 {line_no} 行：wheel at 需要坐标 `X Y` 或选择器")
            target = " ".join(args)
    return [Step(line_no, raw, "wheel", wheel=(dx, dy, target))]

def expand_plan(steps: list[Step], out_dir: Path) -> list[dict]:
    """把解析后的步骤展开为可执行/可干跑的清单（不触碰文件系统）。"""
    expanded = []
    for step in steps:
        entry = {"line": step.line_no, "op": step.op, "raw": step.raw}
        if step.op == "shot":
            name = step.shot_name or SHOT_PNG_NAME
            entry["driver"] = screenshot_command(out_dir, name)
            entry["path"] = str(out_dir / name)
        elif step.op == "wheel":
            dx, dy, target = step.wheel or (0.0, 0.0, None)
            shown = target if target is not None else "<last-pointer>"
            entry["driver"] = f"scroll {shown} {dx:g} {dy:g} pixel"
        elif step.op in ("pointers", "bench"):
            entry["driver"] = None
            if step.label:
                entry["label"] = step.label
        else:
            entry["driver"] = step.driver
        expanded.append(entry)
    return expanded


def resolve_library_source(
    explicit: Path | None, shared_mock: Path | None = None
) -> tuple[str, Path | None]:
    shared_mock = SHARED_MOCK_DIR if shared_mock is None else shared_mock
    if explicit is not None:
        if not explicit.is_dir():
            raise HarnessError(f"--library 路径不存在或不是目录：{explicit}")
        return "explicit", explicit.resolve()
    if shared_mock.is_dir():
        return "shared-mock", shared_mock.resolve()
    return "minimal", None

def _copy_ignore(_directory: str, names: list[str]) -> set[str]:
    ignored = set()
    for name in names:
        if name in LIBRARY_COPY_IGNORE or name.startswith("index.db"):
            ignored.add(name)
    return ignored

def prepare_library(work: Path, source_kind: str, source: Path | None) -> Path:
    """在 work 内生成隔离库副本；绝不写回 source，也不带出 bridge.json / 旧索引。"""
    dest = work / "library"
    if dest.exists():
        raise HarnessError(f"隔离库目录已存在：{dest}")
    if source_kind == "minimal":
        meta = dest / ".fullfold"
        meta.mkdir(parents=True)
        (meta / "library.json").write_text(
            json.dumps(LIBRARY_MINIMAL, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
        )
        return dest
    if source is None or not source.is_dir():
        raise HarnessError(f"示例库源目录无效：{source}")
    if dest.resolve() == source.resolve() or source in dest.resolve().parents:
        raise HarnessError("隔离库不能与示例库源目录重叠")
    shutil.copytree(source, dest, ignore=_copy_ignore)
    return dest

def isolated_env(work: Path, library: Path, base_env: dict[str, str] | None = None,
                 devtools: str | None = None, driver_size: str = "1000x720",
                 demo_library: bool = True) -> dict[str, str]:
    env = dict(os.environ if base_env is None else base_env)
    for key in STRIPPED_ENV_KEYS:
        env.pop(key, None)
    home, appdata, localappdata = work / "home", work / "appdata", work / "localappdata"
    tmp, logs = work / "tmp", work / "logs"
    for path in (home, appdata, localappdata, tmp, logs):
        path.mkdir(parents=True, exist_ok=True)
    env.update({
        "APPDATA": str(appdata), "LOCALAPPDATA": str(localappdata),
        "HOME": str(home), "USERPROFILE": str(home),
        "XDG_CONFIG_HOME": str(home / ".config"), "XDG_DATA_HOME": str(home / ".local" / "share"),
        "XDG_CACHE_HOME": str(home / ".cache"),
        "TEMP": str(tmp), "TMP": str(tmp), "TMPDIR": str(tmp),
        "FULLFOLD_LOG_DIR": str(logs),
        "FULLFOLD_NO_TELEMETRY": "1", "FULLFOLD_NO_HOTKEY": "1",
        "FULLFOLD_QUIET_CLI": "off", "FULLFOLD_OBSIDIAN_CLI": "off",
        "GPUI_KIT_DRIVER": "stdin", "GPUI_KIT_DRIVER_SIZE": driver_size,
    })
    if demo_library:
        # 演示/夹具模式：应用标 is_fake（跳过外部仓库真扫描等），供仅需界面驱动的场景使用。
        env["FULLFOLD_DEMO_LIB"] = str(library)
    # 注意：不设置 FULLFOLD_PERF（会把 BOOT/FRAME_DT 等日志写到 stdout，污染驱动 JSON 协议；
    # 开发版本身跳过自动更新检查）。
    if devtools:
        env["FULLFOLD_DEVTOOLS"] = devtools
    return env

def assert_isolated_env(env: dict[str, str], work: Path, require_demo_library: bool = True) -> None:
    work_resolved = work.resolve()
    keys = ("APPDATA", "LOCALAPPDATA", "HOME", "USERPROFILE", "TEMP", "TMP", "TMPDIR",
            "FULLFOLD_LOG_DIR")
    if require_demo_library:
        keys += ("FULLFOLD_DEMO_LIB",)
    elif env.get("FULLFOLD_DEMO_LIB") is not None:
        raise HarnessError("非演示隔离环境不得设置 FULLFOLD_DEMO_LIB")
    for key in keys:
        value = env.get(key)
        if not value:
            raise HarnessError(f"隔离环境缺少 {key}")
        resolved = Path(value).resolve()
        if resolved != work_resolved and work_resolved not in resolved.parents:
            raise HarnessError(f"隔离环境 {key}={value} 不在工作目录 {work} 内")
    for key in ("FULLFOLD_PERF", "FULLFOLD_STAGE_DIR", "FULLFOLD_APPLE_SYNTHETIC_DIR",
                "FULLFOLD_ENGINES_DIR", "FULLFOLD_FEEDBACK_ENDPOINT", "FULLFOLD_WEBVIEW_LOG"):
        if env.get(key) is not None:
            raise HarnessError(f"隔离环境不得设置 {key}")
    for key in ("FULLFOLD_QUIET_CLI", "FULLFOLD_OBSIDIAN_CLI"):
        if env.get(key) != "off":
            raise HarnessError(f"隔离环境必须设置 {key}=off")


def parse_driver_reply(line: str) -> dict | None:
    text = line.strip()
    if not text.startswith("{"):
        return None
    try:
        value = json.loads(text)
    except json.JSONDecodeError:
        return None
    return value if isinstance(value, dict) else None

class DriverProcess:
    """通过 stdin 驱动 fullfold，过滤非 JSON 日志行后按行读取 JSON 应答。"""

    def __init__(self, argv: list[str], env: dict[str, str], cwd: Path):
        self.proc = subprocess.Popen(
            argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            text=True, encoding="utf-8", errors="replace", bufsize=1, env=env, cwd=str(cwd),
        )
        self.queue: queue.Queue[str | None] = queue.Queue()
        self.stderr_lines: list[str] = []
        threading.Thread(target=self._read_stdout, daemon=True).start()
        threading.Thread(target=self._read_stderr, daemon=True).start()

    def _read_stdout(self) -> None:
        try:
            for line in self.proc.stdout:  # type: ignore[union-attr]
                self.queue.put(line.rstrip("\r\n"))
        finally:
            self.queue.put(None)

    def _read_stderr(self) -> None:
        try:
            for line in self.proc.stderr:  # type: ignore[union-attr]
                if len(self.stderr_lines) < 400:
                    self.stderr_lines.append(line.rstrip("\r\n"))
        except Exception:
            pass

    def send(self, command: str, timeout: float) -> tuple[dict | None, list[str], str | None]:
        logs: list[str] = []
        deadline = time.monotonic() + timeout
        try:
            assert self.proc.stdin is not None
            self.proc.stdin.write(command + "\n")
            self.proc.stdin.flush()
        except OSError as exc:
            return None, logs, f"写入驱动 stdin 失败：{exc}（应用可能已退出）"
        while True:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                return None, logs, f"等待驱动应答超时（{timeout:.0f}s）：{command}"
            try:
                line = self.queue.get(timeout=min(remaining, 0.5))
            except queue.Empty:
                if self.proc.poll() is not None and self.queue.empty():
                    return None, logs, f"应用在应答前退出（退出码 {self.proc.returncode}）：{command}"
                continue
            if line is None:
                return None, logs, f"应用在应答前退出（退出码 {self.proc.poll()}）：{command}"
            reply = parse_driver_reply(line)
            if reply is not None:
                return reply, logs, None
            logs.append(line)

    def stop(self, timeout: float = 3.0) -> bool:
        """关闭 stdin 触发优雅退出；超时后强制终止。返回是否强制终止。"""
        if self.proc.poll() is not None:
            return False
        try:
            if self.proc.stdin is not None:
                self.proc.stdin.close()
            self.proc.wait(timeout=timeout)
            return False
        except OSError:
            pass
        except subprocess.TimeoutExpired:
            pass
        self.proc.terminate()
        try:
            self.proc.wait(timeout=2.0)
        except subprocess.TimeoutExpired:
            self.proc.kill()
            self.proc.wait(timeout=5.0)
        return True


def find_binary(explicit: Path | None) -> Path:
    if explicit is not None:
        path = explicit.resolve()
        if not path.is_file():
            raise HarnessError(f"--binary 指定的可执行文件不存在：{path}")
        return path
    target_dir = os.environ.get("CARGO_TARGET_DIR")
    if not target_dir:
        try:
            meta = subprocess.run(["cargo", "metadata", "--no-deps", "--format-version", "1"],
                                  capture_output=True, text=True, timeout=15, cwd=str(ROOT), check=False)
            if meta.returncode == 0:
                target_dir = json.loads(meta.stdout).get("target_directory")
        except Exception:
            target_dir = None
    candidates = [Path(target_dir) / "debug" / EXE_NAME] if target_dir else []
    candidates.append(ROOT / "target" / "debug" / EXE_NAME)
    for candidate in candidates:
        if candidate.is_file():
            return candidate.resolve()
    raise HarnessError("找不到 debug 版 fullfold；请先运行 "
                       "`cargo build -p fullfold-app --features devtools,gpui-driver --locked` "
                       "或用 --binary 指定路径")

def default_out_dir(scenario_path: Path) -> Path:
    override = os.environ.get("FULLFOLD_HARNESS_OUT")
    if override:
        return Path(override).resolve()
    stamp = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ")
    return Path(tempfile.gettempdir()) / "fullfold-harness" / "reports" / f"{stamp}-{scenario_path.stem}"

def _wheel_command(step: Step, last_pointer: tuple[float, float] | None) -> str | None:
    dx, dy, target = step.wheel or (0.0, 0.0, None)
    if target is None:
        if last_pointer is None:
            return None
        target = f"{last_pointer[0]:g} {last_pointer[1]:g}"
    return f"scroll {target} {dx:g} {dy:g} pixel"

def is_graceful_exit_step(step: Step) -> bool:
    """是否显式表达了优雅退出期望：quit 命令或 cmd/secondary-q 快捷键。"""
    if step.op == "quit":
        return True
    if step.op != "key" or not step.driver:
        return False
    prefix = "key "
    if not step.driver.startswith(prefix):
        return False
    for token in step.driver[len(prefix):].split():
        parts = token.split("->", 1)[0].lower().split("-")
        if len(parts) < 2 or parts[-1] != "q":
            continue
        if set(parts[:-1]) <= {"cmd", "super", "win", "secondary"}:
            return True
    return False

def run_failure_reason(
    records: list[dict],
    process_failed: bool,
    killed: bool,
    process_exit_code: int | None,
) -> str | None:
    """真实运行结束后的失败判定；`killed=true`（含优雅退出后仍被强杀）一定算失败。"""
    if killed:
        return "进程未在期望的优雅退出（quit / cmd-q）后自行结束，已被测试脚手架强制终止（killed=true）"
    if process_failed:
        return "驱动步骤无应答或进程提前退出"
    if process_exit_code != 0:
        return f"进程未以正常退出码结束（exit_code={process_exit_code}）"
    failed = sum(1 for record in records if not record.get("ok"))
    if failed:
        return f"{failed} 个步骤返回 ok:false"
    return None

def execute_steps(steps: list[Step], dp: DriverProcess, out_dir: Path,
                  timeout: float) -> tuple[list[dict], bool]:
    records: list[dict] = []
    last_pointer: tuple[float, float] | None = None
    started = last_bench = time.monotonic()
    process_failed = False

    for step in steps:
        record: dict = {"line": step.line_no, "op": step.op, "raw": step.raw}
        if step.op == "pointers":
            record.update(ok=True, reply={"ok": True, "pointers": sample_pointers()}, label=step.label)
            records.append(record)
            continue
        if step.op == "bench":
            now = time.monotonic()
            record.update(ok=True, reply={"ok": True, "bench": step.label or "mark",
                                          "elapsed_ms": round((now - started) * 1000),
                                          "since_last_ms": round((now - last_bench) * 1000)})
            last_bench = now
            records.append(record)
            continue

        if step.op == "wheel":
            command = _wheel_command(step, last_pointer)
            if command is None:
                record.update(
                    ok=False,
                    reply=None,
                    error="wheel 没有显式 target，且此前没有可用的 click/move 指针位置",
                )
                records.append(record)
                continue
        elif step.op == "shot":
            command = screenshot_command(out_dir, step.shot_name or SHOT_PNG_NAME)
        else:
            command = step.driver or ""
        record["driver"] = command
        step_started = time.monotonic()
        reply, logs, error = dp.send(command, timeout)
        record["duration_ms"] = round((time.monotonic() - step_started) * 1000)
        if logs:
            record["logs"] = logs
        if error is not None:
            record.update(ok=False, reply=None, error=error)
            records.append(record)
            process_failed = True
            break
        record["reply"] = reply
        record["ok"] = bool(reply and reply.get("ok") is True)
        if reply and isinstance(reply.get("x"), (int, float)) and isinstance(
            reply.get("y"), (int, float)
        ):
            last_pointer = (float(reply["x"]), float(reply["y"]))
        records.append(record)
        if step.quit:
            break
    return records, process_failed

def print_step_record(record: dict) -> None:
    print(json.dumps(record, ensure_ascii=False), flush=True)

def print_plan(scenario: Path, source_kind: str, source_path: Path | None,
               expanded: list[dict], out_dir: Path, caps: dict, guard: str | None) -> None:
    guard_text = f"真实运行将被拒绝 -> {guard}" if guard else "可启动（macOS 无焦点，或已显式 --allow-focus-steal）"
    source_label = f"{source_kind}: {source_path}" if source_path else "minimal（自动生成极小临时库）"
    print(f"scenario: {scenario}\n"
          f"platform: {caps['platform']}  no_focus={caps['no_focus']}  screenshot={caps['screenshot']}\n"
          f"platform_note: {caps['note']}\nlaunch_guard: {guard_text}\n"
          f"library_source: {source_label}\nlibrary_copy_to: <temp-work>/library\n"
          "isolation: APPDATA/LOCALAPPDATA/HOME/USERPROFILE/TEMP/FULLFOLD_LOG_DIR -> <temp-work>/*\n"
          "env: GPUI_KIT_DRIVER=stdin  FULLFOLD_DEMO_LIB=<temp-work>/library  FULLFOLD_PERF=<unset>\n"
          "cli: FULLFOLD_QUIET_CLI=off  FULLFOLD_OBSIDIAN_CLI=off\n"
          f"out_dir: {out_dir}\nsteps: {len(expanded)}")
    for entry in expanded:
        detail = entry.get("driver") or f"<harness:{entry['op']}>"
        label = f" ({entry['label']})" if entry.get("label") else ""
        print(f"  [{entry['line']:>3}] {entry['op']:<10} {detail}{label}")

def run_scenario(args: argparse.Namespace) -> int:
    scenario = Path(args.scenario).resolve()
    if not scenario.is_file():
        raise HarnessError(f"找不到剧本文件：{scenario}")
    steps = parse_plan(scenario.read_text(encoding="utf-8"))
    if not any(is_graceful_exit_step(step) for step in steps):
        raise PlanError("剧本缺少 quit（或 key cmd-q / secondary-q）；真实运行需要显式优雅退出以保证应用退出")
    caps = platform_capabilities()
    guard = launch_guard(sys.platform, args.allow_focus_steal)
    out_dir = Path(args.out).resolve() if args.out else default_out_dir(scenario)
    source_kind, source_path = resolve_library_source(
        Path(args.library).resolve() if args.library else None
    )
    if args.plan or args.dry_run:
        expanded = expand_plan(steps, out_dir)
        print_plan(scenario, source_kind, source_path, expanded, out_dir, caps, guard)
        return 0
    if guard:
        raise HarnessError(guard)
    # 启动前预校验截图协议行（控制字符等无法编码的路径在此明确拒绝）。
    for step in steps:
        if step.op == "shot":
            screenshot_command(out_dir, step.shot_name or SHOT_PNG_NAME)
    binary = find_binary(Path(args.binary).resolve() if args.binary else None)
    out_dir.mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix="fullfold-harness-work-"))
    report: dict = {
        "scenario": str(scenario), "platform": sys.platform, "capabilities": caps,
        "binary": str(binary), "library_source": source_kind,
        "library_source_path": str(source_path) if source_path else None,
        "out_dir": str(out_dir), "work_dir": str(work),
        "started_at": datetime.now(timezone.utc).isoformat(),
    }
    dp: DriverProcess | None = None
    exit_code = 0
    records: list[dict] = []
    process_failed = False
    try:
        library = prepare_library(work, source_kind, source_path)
        env = isolated_env(work, library, devtools=args.devtools, driver_size=args.driver_size)
        assert_isolated_env(env, work)
        report["isolated_library"] = str(library)
        pointers_before = sample_pointers()
        report["pointers_before"] = pointers_before
        if not args.quiet:
            print(json.dumps({"event": "start", "binary": str(binary), "library": str(library),
                              "out_dir": str(out_dir), "platform": sys.platform,
                              "capabilities": caps}, ensure_ascii=False), flush=True)
        dp = DriverProcess([str(binary)], env, cwd=work)
        records, process_failed = execute_steps(steps, dp, out_dir, args.timeout)
        for record in records:
            print_step_record(record)
        report["steps"] = records
        report["pointers_after"] = sample_pointers()
    finally:
        if dp is not None:
            report["killed"] = dp.stop()
            report["exit_code"] = dp.proc.poll()
            report["stderr"] = dp.stderr_lines[-80:]
            failure = run_failure_reason(
                records, process_failed, report["killed"], report["exit_code"]
            )
            if failure is not None:
                exit_code = 1
                report["failure"] = failure
                print(f"失败：{failure}", file=sys.stderr, flush=True)
        report["finished_at"] = datetime.now(timezone.utc).isoformat()
        report_path = out_dir / "report.json"
        try:
            report_path.write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n",
                                   encoding="utf-8")
            if not args.quiet:
                event = {"event": "report", "path": str(report_path),
                         "exit_code": exit_code}
                if "failure" in report:
                    event["failure"] = report["failure"]
                print(json.dumps(event, ensure_ascii=False), flush=True)
        except OSError:
            pass
        if args.keep_work:
            print(json.dumps({"event": "work_kept", "path": str(work)}, ensure_ascii=False))
        else:
            shutil.rmtree(work, ignore_errors=True)
    return exit_code

def run_self_test() -> int:
    loader = unittest.TestLoader()
    suite = loader.discover(str(TESTS_DIR), pattern="test_*.py")
    result = unittest.TextTestRunner(verbosity=2).run(suite)
    return 0 if result.wasSuccessful() else 1

def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="Fullfold 无焦点 GUI 测试脚手架（Phase 1）")
    parser.add_argument("--self-test", action="store_true", help="运行纯 Python 自测（不启动 GUI）")
    parser.add_argument("--plan", metavar="SCENARIO", help="只展开剧本干跑，不启动 GUI")
    parser.add_argument("--scenario", help="要执行的剧本文件")
    parser.add_argument("--dry-run", action="store_true", help="与 --plan 配合；不启动 GUI")
    parser.add_argument("--library", help="干净示例库路径；缺省优先仓库根 shared-mock/，否则生成极小临时库")
    parser.add_argument("--binary", help="debug 版 fullfold 可执行文件路径")
    parser.add_argument("--out", help="产物/截图/报告输出目录（默认系统临时目录）")
    parser.add_argument("--devtools", help="传给 FULLFOLD_DEVTOOLS 的启动规格")
    parser.add_argument("--driver-size", default="1000x720", help="GPUI_KIT_DRIVER_SIZE（默认 1000x720）")
    parser.add_argument("--timeout", type=float, default=20.0, help="单步等待驱动应答秒数（默认 20）")
    parser.add_argument("--allow-focus-steal", action="store_true",
                        help="允许在无后台免焦点平台（Windows/Linux，通常为 VM 内）启动真实窗口")
    parser.add_argument("--keep-work", action="store_true", help="保留隔离工作目录便于排查")
    parser.add_argument("--quiet", action="store_true", help="不打印 start/report 事件行")
    return parser

def main(argv: list[str] | None = None) -> int:
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            try:
                stream.reconfigure(encoding="utf-8", errors="replace")
            except Exception:
                pass
    parser = build_parser()
    args = parser.parse_args(argv)
    if args.self_test:
        return run_self_test()
    if args.plan:
        args.scenario = args.plan
    if not args.scenario:
        parser.print_help(sys.stderr)
        print("错误：需要 --self-test、--plan <剧本> 或 --scenario <剧本>", file=sys.stderr)
        return 2
    try:
        return run_scenario(args)
    except (HarnessError, PlanError) as exc:
        print(f"错误：{exc}", file=sys.stderr)
        return 2

if __name__ == "__main__":
    raise SystemExit(main())
