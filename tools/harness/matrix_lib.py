#!/usr/bin/env python3
"""矩阵编排共用基础设施：能力探测、隔离环境、子进程执行、结果模型与报告落盘。

严格沿用 `tools/harness/run.py` 的隔离红线：所有子进程配置目录/临时目录都重定向
到仓库外工作区；矩阵报告与截图/夹具默认写入系统临时目录，拒绝写进仓库。
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from dataclasses import dataclass, field
from datetime import datetime, timezone
from pathlib import Path

IS_WIN = sys.platform == "win32"
IS_MAC = sys.platform == "darwin"
ROOT = Path(__file__).resolve().parents[2]
HARNESS_DIR = Path(__file__).resolve().parent
SCENARIOS_DIR = HARNESS_DIR / "scenarios"
EXTENSION_DIR = ROOT / "extension"
DEFAULT_OUT_ROOT = Path(tempfile.gettempdir()) / "fullfold-evidence" / "matrix"

# 继承环境里会把子进程引向真实数据或外部服务的变量：一律剔除。
STRIPPED_ENV_KEYS = tuple(
    "FULLFOLD_FAKE FULLFOLD_DEMO_LIB FULLFOLD_SHOWCASE_SCENE FULLFOLD_DEVTOOLS "
    "FULLFOLD_DEVTOOLS_STATE FULLFOLD_DEVTOOLS_CMD FULLFOLD_THEME FULLFOLD_LOG_DIR "
    "FULLFOLD_PERF FULLFOLD_UPDATE_API FULLFOLD_UPDATE_RELAY FULLFOLD_UPDATE_FALLBACK "
    "FULLFOLD_UPDATE_SCENE FULLFOLD_UPDATE_AUTODOWNLOAD FULLFOLD_ISOLATED "
    "FULLFOLD_TEST_LIBRARY FULLFOLD_QUIET_CLI FULLFOLD_OBSIDIAN_CLI FULLFOLD_STAGE_DIR "
    "FULLFOLD_APPLE_SYNTHETIC_DIR FULLFOLD_ENGINES_DIR FULLFOLD_FEEDBACK_ENDPOINT "
    "FULLFOLD_WEBVIEW_LOG GPUI_KIT_DRIVER GPUI_KIT_DRIVER_FOREGROUND GPUI_KIT_DRIVER_SIZE".split()
)


class MatrixError(RuntimeError):
    """可预期的环境/用法错误。"""


def is_inside_repo(path: Path) -> bool:
    try:
        Path(path).resolve().relative_to(ROOT.resolve())
        return True
    except ValueError:
        return False


def safe_out_dir(path: Path | None, *, label: str = "fullfold-matrix") -> Path:
    """矩阵证据目录必须位于仓库外；缺省写到系统临时目录。"""
    if path is None:
        stamp = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ")
        return DEFAULT_OUT_ROOT / f"{stamp}-{os.getpid()}"
    resolved = Path(path).resolve()
    if is_inside_repo(resolved):
        raise MatrixError(f"矩阵输出目录必须位于仓库外（避免截图/日志/夹具进 git）：{resolved}")
    return resolved


def platform_caps(platform: str | None = None) -> dict:
    platform = platform or sys.platform
    return {
        "platform": platform,
        "no_focus": platform == "darwin",
        "offscreen_screenshot": platform in ("darwin",) or platform.startswith("linux"),
        "note": {
            "darwin": "macOS：无焦点后台窗口 + Metal 离屏截图（夜间真机闭环）",
            "win32": "Windows：真实 GUI 需在独立 VM/Sandbox 或显式 --allow-focus-steal；无离屏截图",
        }.get(platform, f"{platform}：按可用能力运行，缺项明确 skipped"),
    }


def find_binary(explicit: Path | None = None) -> Path | None:
    exe = "fullfold.exe" if IS_WIN else "fullfold"
    candidates: list[Path] = []
    if explicit:
        candidates.append(Path(explicit))
    target_dir = os.environ.get("CARGO_TARGET_DIR")
    if target_dir:
        candidates.append(Path(target_dir) / "debug" / exe)
    candidates.append(ROOT / "target" / "debug" / exe)
    candidates.append(ROOT / "target" / "release" / exe)
    for candidate in candidates:
        if candidate.is_file():
            return candidate.resolve()
    return None


def find_headless_browser(explicit: str | None = None) -> Path | None:
    env = explicit or os.environ.get("FULLFOLD_CHROME")
    candidates: list[str] = []
    if env:
        candidates.append(env)
    if IS_WIN:
        for base in (os.environ.get("PROGRAMFILES"), os.environ.get("PROGRAMFILES(X86)")):
            if base:
                candidates.extend(
                    [
                        str(Path(base) / "Google/Chrome/Application/chrome.exe"),
                        str(Path(base) / "Microsoft/Edge/Application/msedge.exe"),
                    ]
                )
    elif IS_MAC:
        candidates.extend(
            [
                "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
                "/Applications/Chromium.app/Contents/MacOS/Chromium",
                "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
            ]
        )
    else:
        for name in ("google-chrome", "chromium", "chromium-browser", "microsoft-edge"):
            found = shutil.which(name)
            if found:
                candidates.append(found)
    for candidate in candidates:
        if candidate and Path(candidate).is_file():
            return Path(candidate).resolve()
    return None


def find_node() -> str | None:
    return shutil.which("node")


def find_cargo() -> str | None:
    return shutil.which("cargo")


def find_vitest_runner(extension_dir: Path = EXTENSION_DIR) -> list[str] | None:
    """优先直接调用本地 vitest.mjs（离线、无需 npx 网络探测）。"""
    node = find_node()
    if not node:
        return None
    entry = extension_dir / "node_modules" / "vitest" / "vitest.mjs"
    if entry.is_file():
        return [node, str(entry)]
    bin_dir = extension_dir / "node_modules" / ".bin"
    for name in ("vitest.cmd", "vitest"):
        candidate = bin_dir / name
        if candidate.is_file():
            return [str(candidate)]
    return None


@dataclass
class Capabilities:
    platform: str
    no_focus: bool
    offscreen_screenshot: bool
    binary: Path | None
    allow_focus_steal: bool
    headless_browser: Path | None
    node: str | None
    vitest: list[str] | None
    cargo: str | None
    gui_ready: bool
    notes: list[str] = field(default_factory=list)

    def to_dict(self) -> dict:
        return {
            "platform": self.platform,
            "no_focus": self.no_focus,
            "offscreen_screenshot": self.offscreen_screenshot,
            "binary": str(self.binary) if self.binary else None,
            "allow_focus_steal": self.allow_focus_steal,
            "headless_browser": str(self.headless_browser) if self.headless_browser else None,
            "node": self.node,
            "vitest": self.vitest,
            "cargo": self.cargo,
            "gui_ready": self.gui_ready,
            "notes": self.notes,
        }


def detect_capabilities(
    *,
    binary: Path | None = None,
    allow_focus_steal: bool = False,
    browser: str | None = None,
    platform: str | None = None,
) -> Capabilities:
    platform = platform or sys.platform
    caps = platform_caps(platform)
    found_binary = find_binary(binary)
    headless = find_headless_browser(browser)
    node = find_node()
    vitest = find_vitest_runner()
    cargo = find_cargo()
    notes = [caps["note"]]
    # 真实 GUI 只在具备二进制且平台允许（macOS 无焦点；Windows/Linux 显式授权或独立 VM）时可用。
    gui_ready = bool(found_binary and (caps["no_focus"] or allow_focus_steal))
    if not found_binary:
        notes.append("未构建 debug 版 fullfold 二进制（需 --features devtools,gpui-driver）→ 真 GUI 场景 skipped")
    elif not (caps["no_focus"] or allow_focus_steal):
        notes.append("Windows/Linux 未显式 --allow-focus-steal（避免打扰桌面）→ 真 GUI 场景 skipped")
    if not headless:
        notes.append("未发现 Chrome/Edge/Chromium → 矩阵 4 同视口对照 skipped")
    if not vitest:
        notes.append("extension/node_modules 缺失（需 npm ci）→ 扩展测试项 skipped")
    if not cargo:
        notes.append("未发现 cargo → 老图库升级/Rust 自检 skipped")
    return Capabilities(
        platform=platform,
        no_focus=caps["no_focus"],
        offscreen_screenshot=caps["offscreen_screenshot"],
        binary=found_binary,
        allow_focus_steal=allow_focus_steal,
        headless_browser=headless,
        node=node,
        vitest=vitest,
        cargo=cargo,
        gui_ready=gui_ready,
        notes=notes,
    )


def isolated_child_env(work: Path, *, base: dict[str, str] | None = None, extra: dict[str, str] | None = None) -> dict[str, str]:
    """为子进程构造仓库外隔离环境；保留只读工具链缓存位置（CARGO_HOME 等）。"""
    env = dict(os.environ if base is None else base)
    for key in STRIPPED_ENV_KEYS:
        env.pop(key, None)
    home = work / "home"
    appdata = work / "appdata"
    local = work / "localappdata"
    tmp = work / "tmp"
    logs = work / "logs"
    for path in (home, appdata, local, tmp, logs):
        path.mkdir(parents=True, exist_ok=True)
    env.update(
        {
            "APPDATA": str(appdata),
            "LOCALAPPDATA": str(local),
            "HOME": str(home),
            "USERPROFILE": str(home),
            "XDG_CONFIG_HOME": str(home / ".config"),
            "XDG_DATA_HOME": str(home / ".local" / "share"),
            "XDG_CACHE_HOME": str(home / ".cache"),
            "TEMP": str(tmp),
            "TMP": str(tmp),
            "TMPDIR": str(tmp),
            "FULLFOLD_LOG_DIR": str(logs),
            "FULLFOLD_NO_TELEMETRY": "1",
            "FULLFOLD_NO_HOTKEY": "1",
            "FULLFOLD_QUIET_CLI": "off",
            "FULLFOLD_OBSIDIAN_CLI": "off",
        }
    )
    # 工具链缓存目录不是用户数据：显式固定到宿主实际位置，避免隔离 HOME 后 cargo/npm 找不到缓存。
    real_home = Path.home()
    env.setdefault("CARGO_HOME", os.environ.get("CARGO_HOME") or str(real_home / ".cargo"))
    env.setdefault("RUSTUP_HOME", os.environ.get("RUSTUP_HOME") or str(real_home / ".rustup"))
    if "npm_config_cache" not in env:
        env["npm_config_cache"] = os.environ.get(
            "npm_config_cache",
            str(Path(os.environ.get("LOCALAPPDATA") or real_home) / "npm-cache"),
        )
    if extra:
        env.update(extra)
    return env


def assert_isolated_env(env: dict[str, str], work: Path) -> None:
    resolved_work = work.resolve()
    for key in ("APPDATA", "LOCALAPPDATA", "HOME", "USERPROFILE", "TEMP", "TMP", "TMPDIR", "FULLFOLD_LOG_DIR"):
        value = env.get(key)
        if not value:
            raise MatrixError(f"隔离环境缺少 {key}")
        resolved = Path(value).resolve()
        if resolved != resolved_work and resolved_work not in resolved.parents:
            raise MatrixError(f"隔离环境 {key}={value} 不在工作目录 {work} 内")
    for key in ("FULLFOLD_PERF", "FULLFOLD_DEMO_LIB", "FULLFOLD_STAGE_DIR", "FULLFOLD_QUIET_CLI", "FULLFOLD_OBSIDIAN_CLI"):
        if key in ("FULLFOLD_QUIET_CLI", "FULLFOLD_OBSIDIAN_CLI"):
            if env.get(key) != "off":
                raise MatrixError(f"隔离环境必须设置 {key}=off")
        elif env.get(key) is not None:
            raise MatrixError(f"隔离环境不得设置 {key}")


@dataclass
class Finding:
    id: str
    title: str
    status: str  # pass | fail | skip
    detail: str = ""
    data: dict | None = None
    optional: bool = False  # 平台专属/授权缺失的可选跳过（不算必需项失败）

    def to_dict(self) -> dict:
        out = {"id": self.id, "title": self.title, "status": self.status, "detail": self.detail}
        if self.optional:
            out["optional"] = True
        if self.data is not None:
            out["data"] = self.data
        return out


def finding(
    id_: str,
    title: str,
    ok: bool | None,
    detail: str = "",
    data: dict | None = None,
    *,
    optional: bool = False,
) -> Finding:
    status = "skip" if ok is None else ("pass" if ok else "fail")
    return Finding(id_, title, status, detail, data, optional)


@dataclass
class CheckResult:
    id: str
    title: str
    status: str  # pass | fail | skip | partial
    duration_ms: int = 0
    detail: str = ""
    findings: list[Finding] = field(default_factory=list)
    data: dict | None = None
    reason: str = ""
    kind: str = "real"  # real（真机/真实运行）| contract（契约自测）| fixture（夹具/预检）
    optional_skips: int = 0
    required_skips: int = 0

    def to_dict(self) -> dict:
        out = {
            "id": self.id,
            "title": self.title,
            "status": self.status,
            "kind": self.kind,
            "duration_ms": self.duration_ms,
            "detail": self.detail,
        }
        if self.reason:
            out["reason"] = self.reason
        if self.findings:
            out["findings"] = [f.to_dict() for f in self.findings]
        if self.optional_skips:
            out["optional_skips"] = self.optional_skips
        if self.required_skips:
            out["required_skips"] = self.required_skips
        if self.data is not None:
            out["data"] = self.data
        return out


@dataclass
class MatrixResult:
    id: str
    title: str
    description: str
    problem_statement: str = ""
    checks: list[CheckResult] = field(default_factory=list)
    skipped_requirements: list[str] = field(default_factory=list)
    started_at: str = ""
    duration_ms: int = 0

    def add(self, check: CheckResult) -> None:
        self.checks.append(check)

    @property
    def status(self) -> str:
        statuses = [c.status for c in self.checks]
        if any(s == "fail" for s in statuses):
            return "fail"
        if not statuses:
            return "skip"
        if all(s == "skip" for s in statuses):
            return "skip"
        if any(s in ("skip", "partial") for s in statuses):
            return "partial"
        return "pass"

    @property
    def required_failed(self) -> bool:
        return any(
            c.status == "fail"
            or (c.status in ("skip", "partial") and c.required_skips > 0)
            or (c.status == "skip" and c.required_skips == 0 and not c.optional_skips)
            for c in self.checks
        )

    def to_dict(self) -> dict:
        return {
            "id": self.id,
            "title": self.title,
            "description": self.description,
            "problem_statement": self.problem_statement,
            "status": self.status,
            "started_at": self.started_at,
            "duration_ms": self.duration_ms,
            "skipped_requirements": list(self.skipped_requirements),
            "checks": [c.to_dict() for c in self.checks],
        }


class Stopwatch:
    def __init__(self) -> None:
        self.started = time.monotonic()

    def elapsed_ms(self) -> int:
        return int((time.monotonic() - self.started) * 1000)


def run_command(
    argv: list[str],
    *,
    cwd: Path = ROOT,
    env: dict[str, str] | None = None,
    timeout: float = 300.0,
    input_text: str | None = None,
) -> dict:
    """运行命令并返回结构化结果；超时杀进程树（Windows 用 taskkill /T）。"""
    started = time.monotonic()
    result: dict = {"argv": argv, "cwd": str(cwd), "timed_out": False}
    try:
        proc = subprocess.Popen(
            argv,
            cwd=str(cwd),
            env=env,
            stdin=subprocess.PIPE if input_text is not None else subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            errors="replace",
        )
        try:
            stdout, stderr = proc.communicate(input=input_text, timeout=timeout)
            result["returncode"] = proc.returncode
        except subprocess.TimeoutExpired:
            result["timed_out"] = True
            if IS_WIN:
                subprocess.run(
                    ["taskkill", "/F", "/T", "/PID", str(proc.pid)],
                    capture_output=True,
                    timeout=10,
                    check=False,
                )
            else:
                proc.terminate()
                try:
                    proc.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    proc.kill()
            try:
                stdout, stderr = proc.communicate(timeout=5)
            except Exception:
                stdout, stderr = "", ""
            result["returncode"] = proc.returncode if proc.returncode is not None else -9
        result["stdout"] = stdout or ""
        result["stderr"] = stderr or ""
    except OSError as exc:
        result.update(returncode=127, stdout="", stderr=str(exc), error=str(exc))
    result["duration_ms"] = int((time.monotonic() - started) * 1000)
    return result


def tail(text: str, limit: int = 1800) -> str:
    if len(text) <= limit:
        return text
    return "…" + text[-limit:]


def check_from_command(
    check_id: str,
    title: str,
    result: dict,
    *,
    ok_detail: str = "",
    timeout: bool = False,
) -> CheckResult:
    if timeout or result.get("timed_out"):
        return CheckResult(
            check_id, title, "fail", result.get("duration_ms", 0), f"命令超时：{' '.join(result['argv'])}",
            data={"stderr_tail": tail(result.get("stderr", ""))},
        )
    ok = result.get("returncode") == 0
    detail = ok_detail or ("通过" if ok else f"退出码 {result.get('returncode')}")
    return CheckResult(
        check_id,
        title,
        "pass" if ok else "fail",
        result.get("duration_ms", 0),
        detail,
        data={
            "argv": result["argv"],
            "returncode": result.get("returncode"),
            "stdout_tail": tail(result.get("stdout", "")),
            "stderr_tail": tail(result.get("stderr", "")),
        },
    )


def skip(
    check_id: str,
    title: str,
    reason: str,
    *,
    optional: bool = False,
    kind: str = "real",
) -> CheckResult:
    return CheckResult(
        check_id,
        title,
        "skip",
        0,
        reason,
        reason=reason,
        kind=kind,
        optional_skips=1 if optional else 0,
        required_skips=0 if optional else 1,
    )


def temp_work(prefix: str = "fullfold-matrix-work-") -> Path:
    work = Path(tempfile.mkdtemp(prefix=prefix))
    if is_inside_repo(work):
        shutil.rmtree(work, ignore_errors=True)
        raise MatrixError("临时工作区落在仓库内，已拒绝")
    return work


def now_iso() -> str:
    return datetime.now(timezone.utc).isoformat()


def write_report(out_dir: Path, results: list[MatrixResult], meta: dict) -> dict:
    """写出 matrix-report.json / matrix-report.md（必须在仓库外）。"""
    out_dir = safe_out_dir(out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)
    if any(r.status == "fail" for r in results):
        overall_status = "fail"
    elif any(r.status == "partial" for r in results):
        overall_status = "partial"
    elif any(r.status == "pass" for r in results):
        overall_status = "pass"
    else:
        overall_status = "skip"
    summary = {
        "schema_version": 1,
        "generated_at": now_iso(),
        "meta": meta,
        "overall": {
            "status": overall_status,
            "pass": sum(1 for r in results if r.status == "pass"),
            "partial": sum(1 for r in results if r.status == "partial"),
            "fail": sum(1 for r in results if r.status == "fail"),
            "skip": sum(1 for r in results if r.status == "skip"),
            "checks_pass": sum(1 for r in results for c in r.checks if c.status == "pass"),
            "checks_partial": sum(1 for r in results for c in r.checks if c.status == "partial"),
            "checks_fail": sum(1 for r in results for c in r.checks if c.status == "fail"),
            "checks_skip": sum(1 for r in results for c in r.checks if c.status == "skip"),
            "checks_real": sum(1 for r in results for c in r.checks if c.kind == "real"),
            "checks_contract": sum(1 for r in results for c in r.checks if c.kind != "real"),
            "optional_skips": sum(c.optional_skips for r in results for c in r.checks),
            "required_skips": sum(c.required_skips for r in results for c in r.checks),
        },
        "matrices": [r.to_dict() for r in results],
    }
    report_path = out_dir / "matrix-report.json"
    report_path.write_text(json.dumps(summary, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    markdown = render_markdown(summary)
    (out_dir / "matrix-report.md").write_text(markdown, encoding="utf-8")
    return summary


def render_markdown(summary: dict) -> str:
    lines = ["# Fullfold 5 维防翻车交叉矩阵报告", ""]
    lines.append(f"- 生成时间：`{summary['generated_at']}`")
    meta = summary.get("meta", {})
    caps = meta.get("capabilities", {})
    lines.append(f"- 平台：`{caps.get('platform')}`，GUI 可用：`{caps.get('gui_ready')}`")
    if caps.get("notes"):
        for note in caps["notes"]:
            lines.append(f"- 能力说明：{note}")
    ov = summary.get("overall", {})
    lines.append(
        f"- 汇总：通过 {ov.get('pass', 0)} / 部分 {ov.get('partial', 0)} / "
        f"失败 {ov.get('fail', 0)} / 跳过 {ov.get('skip', 0)}"
        f"（检查项：真机/真实 {ov.get('checks_real', 0)} / 契约自测 {ov.get('checks_contract', 0)}；"
        f"通过 {ov.get('checks_pass', 0)} / 部分 {ov.get('checks_partial', 0)} / "
        f"失败 {ov.get('checks_fail', 0)} / 跳过 {ov.get('checks_skip', 0)}；"
        f"必需跳过 {ov.get('required_skips', 0)} / 可选平台跳过 {ov.get('optional_skips', 0)}）"
    )
    lines.append("")
    for matrix in summary["matrices"]:
        mark = {
            "pass": "✅ 真机/真实通过",
            "partial": "⚠️ 部分通过（含未执行/跳过）",
            "fail": "❌ 失败",
            "skip": "⏭️ 跳过",
        }.get(matrix["status"], matrix["status"])
        lines.append(f"## {matrix['id']} · {matrix['title']} — {mark}")
        if matrix.get("description"):
            lines.append("")
            lines.append(matrix["description"])
        if matrix.get("problem_statement"):
            lines.append("")
            lines.append(f"> {matrix['problem_statement']}")
        if matrix.get("skipped_requirements"):
            lines.append("")
            lines.append("未在本机执行的外部/平台前置：")
            for req in matrix["skipped_requirements"]:
                lines.append(f"- {req}")
        lines.append("")
        lines.append("| 检查项 | 类型 | 状态 | 耗时 | 说明 |")
        lines.append("|---|---|---|---|---|")
        for check in matrix.get("checks", []):
            mark = {"pass": "通过", "partial": "部分", "fail": "失败", "skip": "跳过"}.get(
                check["status"], check["status"]
            )
            kind = {"real": "真机/真实", "contract": "契约自测", "fixture": "夹具/预检"}.get(
                check.get("kind", "real"), check.get("kind", "real")
            )
            detail = (check.get("detail") or "").replace("|", "\\|").replace("\n", " ")[:300]
            lines.append(
                f"| `{check['id']}` · {check['title']} | {kind} | {mark} | {check.get('duration_ms', 0)}ms | {detail} |"
            )
            for f in check.get("findings", []):
                fmark = {"pass": "✓", "fail": "✗", "skip": "⏭"}.get(f["status"], f["status"])
                if f.get("optional"):
                    fmark += "(可选)"
                fdetail = (f.get("detail") or "").replace("|", "\\|").replace("\n", " ")[:260]
                lines.append(f"| ↳ `{f['id']}` {f['title']} | | {fmark} | | {fdetail} |")
        lines.append("")
    return "\n".join(lines).rstrip() + "\n"
