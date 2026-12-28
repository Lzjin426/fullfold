#!/usr/bin/env python3
"""Fullfold 三档自检入口（对标 Quiet 的三档加速检查）。

三档模式 + 按需测试入口：
  --dev      日常开发快检（几十秒级）：全套轻检查（卫生门禁、分层门禁、发版特性白名单、
             载荷/版本/许可/发版规则与样本库校验等）+ 按变更影响范围的
             `cargo check --profile quick --locked -p <受影响 crate>`（扩展变更跑 npm test）。
  默认      推送前检查（1～2 分钟级）：同一套轻检查 + 按 git diff 影响范围选择
             `cargo check --profile quick --locked --all-targets -p <受影响 crate 及反向依赖>`
             （扩展变更跑 npm test + npm run build）；工作区干净且相对 main 无差异时给出清晰提示，
             只跑轻检查。
  --full     发版前全量校验：轻检查 + 发布编排隔离演练（假 gh/ssh/scp/npx/pwsh，
             不联网）+ 统一发版前矩阵门禁（默认 --strict）+
             `cargo test --no-fail-fast --workspace --locked` + wasm 编译门禁
             + 扩展测试/构建/真桥联调 + 本机已打好的 dist 成品自检（存在时）。
             夜间 CI 等无真机 GUI 的环境可加 `--matrix-ci-safe`：矩阵门禁按
             CI-safe 非严格运行（真机项显式 skip/partial 记录，不当作失败）。
  --matrix   只运行统一发版前矩阵门禁（`tools/harness/matrix.py --all --ci-safe`）；
             真机 GUI 场景按平台能力显式 skipped，不假装通过。
  --tests    需求完成时按需验证：复用变更影响面，只对受影响 Rust crate 运行
             `cargo test --no-fail-fast --profile quick --locked -p <受影响 crate>`，扩展源码变更时运行
             扩展测试；仅文档/脚本等非代码改动不编译、不跑测试。
  --premerge 合入前本地完整 Rust 单测：先构建 fullfold-cli 前置二进制，再在隔离的
             HOME/APPDATA/LOCALAPPDATA/临时库环境下运行
             `cargo test --no-fail-fast --workspace --profile quick --locked`（不跑扩展/矩阵）。

兼容参数：
  --fast                  `--dev` 的兼容别名。
  --install               缺少 extension/node_modules 时先 npm ci。
  --skip-extension        跳过扩展测试与构建（含 --full 的扩展三步）。

轻检查包含：
  hygiene / hygiene --self-test / layers / layers --self-test /
  release_features / release_features --self-test / shared_mock --check /
  skills 更新脚本自测 / payload_limits / extension_version / version_assets --check
  / version_assets --self-test / licences --check / release_checklist --self-test
  / macos_release_gate --self-test / release_verify --self-test /
  release_ci_gate --self-test / artifact_verify --self-test /
  release_online_verify --self-test / release_merge --self-test /
  release_publish --self-test / matrix --self-test。

独立检查失败不中断后续独立检查：所有失败步骤会累计并在末尾统一汇总，最终以非零退出码结束
（依赖前置失败时仍会立即中止，如 fullfold-cli 前置构建失败或扩展依赖缺失，并保留已有失败汇总与失败码）。
测试隔离环境同时隔离 HOME / USERPROFILE / APPDATA / LOCALAPPDATA / XDG_* / TMPDIR / QUIET_MD_HOME。

Windows 上若 %TEMP% 含空格，脚本会自动为子进程挑一个无空格的临时目录
（ProgramData / SystemRoot\\Temp / 系统盘下的 fullfold-check-*），跑完清理。

用法：
  python3 scripts/check.py --dev
  python3 scripts/check.py                 # 推送前：只验变更影响面
  python3 scripts/check.py --tests         # 需求完成：按改动运行受影响 Rust/扩展测试
  python3 scripts/check.py --premerge      # 合入前：本机完整 Rust 单测（隔离环境 + CLI 前置）
  python3 scripts/check.py --full
  python3 scripts/check.py --full --matrix-ci-safe   # 夜间 CI：严格真机项改显式 skip/partial
  python3 scripts/check.py --fast --skip-extension
  python3 scripts/check.py --install
  python3 scripts/check.py --tests --base <基准提交>   # 显式指定变更基线

变更基线：
  - GitHub Actions push：用事件 before 到当前 SHA 计算推送区间（单提交/多提交均覆盖）；
  - GitHub Actions pull_request：用事件 pull_request.base.sha 到当前 SHA；
  - 浅克隆缺少 before/base 提交、零 SHA 或事件基准缺失时直接报错（退出 2），不静默成功；
    需确保 checkout 有足够历史（ci.yml quick 已设 fetch-depth: 0）或显式 --base <提交>；
  - 本地默认优先 origin/main（merge-base），没有时退回 main；找不到可用基线直接报错；
  - 本地显式 --tests 在干净且基线==HEAD（无任何改动文件）时提示需 --base 并退出 2，
    不把“无测试”当通过；真正文档/脚本改动仍不编译、不跑测试。
未提交改动与未跟踪文件始终纳入影响面。

退出码：0 全部通过，1 某一步失败，2 环境缺失/基线不可用（如没有 npm / node_modules）。
"""

from __future__ import annotations

import argparse
import contextlib
import io
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
EXTENSION = ROOT / "extension"

CRATE_PATHS = (
    ("crates/core/", "fullfold-core"),
    ("crates/bridge/", "fullfold-bridge"),
    ("crates/cli/", "fullfold-cli"),
    ("crates/app/", "fullfold-app"),
    ("crates/web/", "fullfold-web"),
)
ALL_CRATES = [crate for _, crate in CRATE_PATHS]
# 反向依赖：被依赖 crate 变化时，推送前检查需连带验证这些上游/宿主 crate 仍可编译。
REVERSE_DEPS = {
    "fullfold-core": ["fullfold-bridge", "fullfold-cli", "fullfold-app"],
    "fullfold-bridge": ["fullfold-app"],
    "fullfold-app": ["fullfold-web"],
}
WORKSPACE_FILES = {"Cargo.toml", "Cargo.lock", "rust-toolchain.toml"}
CARGO_VERSION_RE = re.compile(
    r"^\[workspace\.package\][^\[]*?^version\s*=\s*\"([^\"]+)\"",
    re.MULTILINE | re.DOTALL,
)
WASM_TARGET = "wasm32-unknown-unknown"


class StepFailed(RuntimeError):
    def __init__(self, name: str, code: int) -> None:
        super().__init__(f"{name} 失败（退出码 {code}）")
        self.name = name
        self.code = code


class EnvironmentMissing(RuntimeError):
    pass


class BaselineUnavailable(RuntimeError):
    pass


def python_cmd() -> list[str]:
    return [sys.executable]


def cargo_test_command(*args: str) -> list[str]:
    """构造 cargo test 命令：始终带 --no-fail-fast，单个 target 失败后仍收集其余 target 失败。"""
    return ["cargo", "test", "--no-fail-fast", *args]


def npm_cmd() -> list[str] | None:
    for candidate in ("npm.cmd", "npm"):
        found = shutil.which(candidate)
        if found:
            return [found]
    return None


def clean_temp_dir() -> Path | None:
    """Windows：%TEMP% 含空格时挑一个无空格的临时目录。"""
    if os.name != "nt":
        return None
    current = Path(tempfile.gettempdir())
    if " " not in str(current):
        return None
    candidates: list[Path] = []
    if os.environ.get("ProgramData"):
        candidates.append(Path(os.environ["ProgramData"]) / "fullfold-check-tmp")
    if os.environ.get("SystemRoot"):
        candidates.append(Path(os.environ["SystemRoot"]) / "Temp" / "fullfold-check-tmp")
    drive = os.environ.get("SystemDrive")
    if drive:
        candidates.append(Path(drive + "\\") / "fullfold-check-tmp")
    for base in candidates:
        if " " in str(base):
            continue
        try:
            base.mkdir(parents=True, exist_ok=True)
            work = base / f"run-{os.getpid()}"
            work.mkdir(exist_ok=True)
            return work
        except OSError:
            continue
    return None


def wasm_target_installed() -> bool:
    """本机是否装了网页演示所需的 wasm 目标（找不到 rustup 时视为未安装）。"""
    rustup = shutil.which("rustup")
    if rustup is None:
        return False
    try:
        result = subprocess.run(
            [rustup, "target", "list", "--installed"],
            capture_output=True,
            text=True,
            cwd=ROOT,
        )
    except OSError:
        return False
    if result.returncode != 0:
        return False
    return WASM_TARGET in result.stdout.split()


# ---------------------------------------------------------------- 变更影响面


def _git(args: list[str], root: Path = ROOT) -> bytes | None:
    try:
        result = subprocess.run(["git", *args], cwd=root, capture_output=True)
    except OSError:
        return None
    return result.stdout if result.returncode == 0 else None


def _split_z(raw: bytes | None) -> list[str]:
    if not raw:
        return []
    return [
        item.decode("utf-8", "surrogateescape")
        for item in raw.split(b"\0")
        if item
    ]


def _resolve_commit(ref: str, root: Path = ROOT) -> str | None:
    raw = _git(["rev-parse", "--verify", f"{ref}^{{commit}}"], root)
    return raw.decode().strip() if raw else None


def _is_zero_sha(value: object) -> bool:
    return isinstance(value, str) and len(value) >= 40 and set(value) == {"0"}


def _is_shallow_repo(root: Path = ROOT) -> bool:
    raw = _git(["rev-parse", "--is-shallow-repository"], root)
    return raw is not None and raw.decode().strip() == "true"


def _working_changes(root: Path = ROOT) -> set[str]:
    files: set[str] = set()
    if _git(["rev-parse", "--verify", "HEAD"], root) is not None:
        files.update(_split_z(_git(["diff", "--name-only", "-z", "HEAD"], root)))
    files.update(_split_z(_git(["ls-files", "--others", "--exclude-standard", "-z"], root)))
    return files


def _diff_files(old: str, new: str, root: Path = ROOT, *, label: str) -> list[str]:
    raw = _git(["diff", "--name-only", "-z", old, new], root)
    if raw is None:
        raise BaselineUnavailable(
            f"无法计算变更区间 {label}（Git 对象缺失，可能是浅克隆；请使用 fetch-depth: 0 或 --base）"
        )
    return _split_z(raw)


def _require_commit(ref: object, *, kind: str, root: Path, hint: str) -> str:
    if not isinstance(ref, str) or not ref.strip():
        raise BaselineUnavailable(f"{kind} 缺失，无法确定变更范围；{hint}")
    if _is_zero_sha(ref):
        raise BaselineUnavailable(f"{kind} 是零 SHA（{ref}），无法确定变更范围；{hint}")
    sha = _resolve_commit(ref, root)
    if sha is None:
        if _is_shallow_repo(root):
            raise BaselineUnavailable(
                f"{kind} 提交 {ref[:12]} 不在浅克隆中（缺少历史）；"
                "请确保 actions/checkout 使用 fetch-depth: 0，或用 --base 指定可达基线"
            )
        raise BaselineUnavailable(f"{kind} 提交不存在：{ref}；{hint}")
    return sha


def _load_github_event(env: dict[str, str]) -> tuple[str, dict] | None:
    if env.get("GITHUB_ACTIONS") != "true":
        return None
    event_name = env.get("GITHUB_EVENT_NAME", "")
    if event_name not in ("push", "pull_request"):
        return None
    event_path = env.get("GITHUB_EVENT_PATH", "")
    if not event_path:
        raise BaselineUnavailable(
            f"GitHub Actions {event_name} 事件缺少 GITHUB_EVENT_PATH，无法确定变更基线；请用 --base 指定基线"
        )
    path = Path(event_path)
    if not path.is_file():
        raise BaselineUnavailable(f"GitHub Actions {event_name} 事件文件不存在：{event_path}")
    try:
        payload = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as exc:
        raise BaselineUnavailable(f"无法读取 GitHub Actions {event_name} 事件文件：{exc}") from exc
    if not isinstance(payload, dict):
        raise BaselineUnavailable(f"GitHub Actions {event_name} 事件内容不是 JSON 对象")
    return event_name, payload


def _collect_github_changes(
    event_name: str,
    payload: dict,
    env: dict[str, str],
    root: Path,
) -> tuple[list[str], str]:
    files = _working_changes(root)
    current_ref = env.get("GITHUB_SHA") or (
        payload.get("after") if event_name == "push" else None
    ) or "HEAD"
    current = _require_commit(
        current_ref,
        kind="当前提交",
        root=root,
        hint="请确认 checkout 与 GITHUB_SHA 指向有效提交",
    )
    if event_name == "push":
        base = _require_commit(
            payload.get("before"),
            kind="push 事件 before",
            root=root,
            hint="新分支/零 SHA 或浅克隆无法计算推送区间；请用 --base 显式指定基线",
        )
        label = f"GitHub push {base[:8]}..{current[:8]}"
    else:
        pull = payload.get("pull_request")
        base_obj = pull.get("base") if isinstance(pull, dict) else None
        base_ref = base_obj.get("sha") if isinstance(base_obj, dict) else None
        base = _require_commit(
            base_ref,
            kind="PR base.sha",
            root=root,
            hint="PR 事件缺少 base SHA 或浅克隆缺少该提交；请用 --base 显式指定基线",
        )
        label = f"GitHub PR base {base[:8]}..{current[:8]}"
    if base == current:
        return sorted(files), f"{label}（无提交区间差异）"
    files.update(_diff_files(base, current, root=root, label=label))
    return sorted(files), label


def collect_changed_files(
    base: str | None = None,
    *,
    root: Path = ROOT,
    env: dict[str, str] | None = None,
) -> tuple[list[str], str]:
    """工作区改动 + 未跟踪文件 + 提交区间改动（GitHub 事件优先，否则本地基线）。

    GitHub Actions push 用事件 before..当前 SHA，pull_request 用 base.sha..当前 SHA；
    浅克隆/零 SHA/事件基准缺失抛 BaselineUnavailable，不静默跳过。本地默认
    origin/main 优先（merge-base），退回 main；显式 base 不存在也抛 BaselineUnavailable。
    """
    source_env = os.environ if env is None else env
    if base is None:
        github_event = _load_github_event(source_env)
        if github_event is not None:
            return _collect_github_changes(github_event[0], github_event[1], source_env, root)

    files = _working_changes(root)
    has_head = _git(["rev-parse", "--verify", "HEAD"], root) is not None
    if not has_head:
        if base:
            raise BaselineUnavailable(f"仓库还没有任何提交，无法解析基线 {base!r}")
        return sorted(files), "尚无提交"
    candidates = (base,) if base else ("origin/main", "main")
    for candidate in candidates:
        if _resolve_commit(candidate, root) is None:
            if base:
                raise BaselineUnavailable(f"基线引用不存在：{base!r}")
            continue
        merge_base = _git(["merge-base", candidate, "HEAD"], root)
        if not merge_base:
            if base:
                raise BaselineUnavailable(f"基线与 HEAD 没有共同祖先：{base!r}")
            continue
        sha = merge_base.decode().strip()
        files.update(_diff_files(sha, "HEAD", root=root, label=f"{candidate}..HEAD"))
        base_label = f"{candidate}（merge-base {sha[:8]}）"
        return sorted(files), base_label
    raise BaselineUnavailable(
        "找不到可用基线（origin/main 或 main）；请先同步 main 或用 --base 显式指定基准提交"
    )


def changed_scope(files: list[str]) -> tuple[list[str], bool, list[str]]:
    """返回 (受影响 Rust crate, 扩展是否变更, 其它说明)。"""
    crates: set[str] = set()
    extension = False
    other: set[str] = set()
    for path in files:
        matched = False
        for prefix, crate in CRATE_PATHS:
            if path.startswith(prefix):
                crates.add(crate)
                matched = True
                if path == "crates/app/Cargo.toml":
                    crates.add("fullfold-web")
                break
        if matched:
            continue
        if path in WORKSPACE_FILES:
            crates.update(ALL_CRATES)
            continue
        if path.startswith("extension/"):
            extension = True
            continue
        other.add(path.split("/", 1)[0])
    return sorted(crates), extension, sorted(other)


def expand_reverse_deps(crates: list[str]) -> list[str]:
    expanded = set(crates)
    pending = list(crates)
    while pending:
        crate = pending.pop()
        for dependent in REVERSE_DEPS.get(crate, []):
            if dependent not in expanded:
                expanded.add(dependent)
                pending.append(dependent)
    return sorted(expanded)


def isolated_test_env(base: Path, source: dict[str, str]) -> dict[str, str]:
    """为 Rust 单测构造隔离环境：临时 HOME/APPDATA/LOCALAPPDATA/QUIET_MD_HOME/库/日志/临时目录。

    保留 CARGO_HOME/RUSTUP_HOME（避免改 HOME 后 cargo/rustup 找不到工具链与缓存），
    清掉可能把测试指到真实设置或真实图库的 FULLFOLD_CONFIG/FULLFOLD_LIBRARY。
    """
    env = dict(source)
    home = base / "home"
    appdata = base / "appdata"
    localappdata = base / "localappdata"
    tmp = base / "tmp"
    quiet = base / "quiet"
    for path in (
        home,
        home / "Documents",
        home / "Pictures",
        appdata,
        localappdata,
        tmp,
        quiet,
        base / "config",
        base / "library",
        base / "logs",
        base / "cache",
    ):
        path.mkdir(parents=True, exist_ok=True)
    original_home = source.get("HOME") or source.get("USERPROFILE")
    if original_home:
        for key, sub in (("CARGO_HOME", ".cargo"), ("RUSTUP_HOME", ".rustup")):
            if not env.get(key):
                env[key] = str(Path(original_home) / sub)
    env.update(
        {
            "HOME": str(home),
            "USERPROFILE": str(home),
            "APPDATA": str(appdata),
            "LOCALAPPDATA": str(localappdata),
            "XDG_CONFIG_HOME": str(base / "config"),
            "XDG_DATA_HOME": str(base / "data"),
            "XDG_CACHE_HOME": str(base / "cache"),
            "XDG_STATE_HOME": str(base / "state"),
            "TMPDIR": str(tmp),
            "TMP": str(tmp),
            "TEMP": str(tmp),
            "QUIET_MD_HOME": str(quiet),
            "FULLFOLD_LOG_DIR": str(base / "logs"),
        }
    )
    for key in ("FULLFOLD_CONFIG", "FULLFOLD_LIBRARY", "FULLFOLD_TEST_REAL_CLI"):
        env.pop(key, None)
    return env


# ---------------------------------------------------------------- 执行器


def format_failure_summary(failures: list[tuple[str, int]]) -> str:
    """把收集到的独立检查失败汇总为清晰文本（供末尾统一输出）。"""
    lines = [f"✗ 共 {len(failures)} 项独立检查失败："]
    for name, code in failures:
        lines.append(f"  - {name}（退出码 {code}）")
    return "\n".join(lines)


class Runner:
    def __init__(self, env: dict[str, str], install: bool, skip_extension: bool) -> None:
        self.env = env
        self.install = install
        self.skip_extension = skip_extension
        self.timings: list[tuple[str, float]] = []
        self.failures: list[tuple[str, int]] = []
        self._npm: list[str] | None | bool = False

    def run(
        self,
        name: str,
        cmd: list[str],
        cwd: Path = ROOT,
        *,
        required: bool = False,
    ) -> bool:
        """执行一步；独立检查失败只记录并继续，required 前置失败立即抛出 StepFailed。"""
        print(f"\n▶ {name}")
        print(f"  $ {' '.join(cmd)}")
        started = time.time()
        result = subprocess.run(cmd, cwd=cwd, env=self.env)
        self.timings.append((name, time.time() - started))
        if result.returncode != 0:
            if required:
                raise StepFailed(name, result.returncode)
            self.failures.append((name, result.returncode))
            print(f"  ✗ {name} 失败（退出码 {result.returncode}），继续执行其余独立检查")
            return False
        return True

    def info(self, message: str) -> None:
        print(f"\n▶ {message}")

    def ensure_extension(self) -> list[str] | None:
        """返回 npm 命令；--skip-extension 时返回 None；环境缺失抛 EnvironmentMissing。"""
        if self.skip_extension:
            print("\n▶ 扩展检查（--skip-extension 已跳过）")
            return None
        if self._npm is False:
            self._npm = npm_cmd()
        if self._npm is None:
            raise EnvironmentMissing("找不到 npm，请安装 Node.js 20+ 后重试")
        npm: list[str] = self._npm  # type: ignore[assignment]
        if not (EXTENSION / "node_modules").is_dir():
            if self.install:
                self.run("扩展依赖安装", npm + ["ci"], cwd=EXTENSION, required=True)
            else:
                raise EnvironmentMissing(
                    "extension/node_modules 缺失：先运行 `cd extension && npm ci`，"
                    "或加 --install 让脚本自动安装。"
                )
        return npm

    def run_light_checks(self) -> None:
        py = python_cmd()
        steps = (
            ("仓库卫生门禁", py + ["scripts/hygiene.py"]),
            ("卫生门禁规则自测", py + ["scripts/hygiene.py", "--self-test"]),
            ("变更影响面规则自测", py + ["scripts/check.py", "--self-test"]),
            ("分层依赖门禁", py + ["scripts/layers.py"]),
            ("分层门禁规则自测", py + ["scripts/layers.py", "--self-test"]),
            ("发版特性白名单", py + ["scripts/release_features.py"]),
            ("发版特性白名单自测", py + ["scripts/release_features.py", "--self-test"]),
            ("轻样本库校验", py + ["scripts/shared_mock.py", "--check"]),
            ("技能更新脚本自测", py + ["skills/fullfold/scripts/test_check_update.py"]),
            ("共享载荷限额一致性", py + ["scripts/payload_limits.py"]),
            ("插件版本一致性", py + ["scripts/extension_version.py"]),
            ("版本资产一致性", py + ["scripts/version_assets.py", "--check"]),
            ("版本资产规则自测", py + ["scripts/version_assets.py", "--self-test"]),
            ("第三方许可检查", py + ["scripts/licences.py", "--check"]),
            ("发版清单规则自测", py + ["scripts/release_checklist.py", "--self-test"]),
            ("macOS 发版门禁自测", py + ["scripts/macos_release_gate.py", "--self-test"]),
            ("发版成品自检规则自测", py + ["scripts/release_verify.py", "--self-test"]),
            ("发版提交 CI 校验规则自测", py + ["scripts/release_ci_gate.py", "--self-test"]),
            ("打包产物验真规则自测", py + ["scripts/artifact_verify.py", "--self-test"]),
            ("线上产物验真规则自测", py + ["scripts/release_online_verify.py", "--self-test"]),
            ("三端产物合并规则自测", py + ["scripts/release_merge.py", "--self-test"]),
            ("本机直发编排规则自测", py + ["scripts/release_publish.py", "--self-test"]),
            ("交叉矩阵规则自测", py + ["tools/harness/matrix.py", "--self-test"]),
        )
        for name, cmd in steps:
            self.run(name, cmd)

    def check_rust(self, crates: list[str], *, mode: str) -> None:
        if not crates:
            return
        if mode == "dev":
            self.run(
                "Rust 快检（受影响 crate）",
                ["cargo", "check", "--profile", "quick", "--locked", *sum((["-p", c] for c in crates), [])],
            )
        else:
            targets = expand_reverse_deps(crates)
            self.run(
                "Rust 推送前检查（受影响 crate 及反向依赖，含测试目标）",
                [
                    "cargo", "check", "--profile", "quick", "--locked", "--all-targets",
                    *sum((["-p", c] for c in targets), []),
                ],
            )

    def target_dir(self) -> Path:
        raw = self.env.get("CARGO_TARGET_DIR")
        if raw:
            path = Path(raw)
            return path if path.is_absolute() else ROOT / path
        return ROOT / "target"

    def ensure_fullfold_cli(self, profile: str = "quick") -> Path:
        """构建并校验 fullfold-cli 前置二进制，供 app 单测定位真实 CLI。"""
        self.run(
            "构建 fullfold-cli 前置二进制",
            ["cargo", "build", "--profile", profile, "--locked", "-p", "fullfold-cli"],
            required=True,
        )
        exe = "fullfold-cli.exe" if os.name == "nt" else "fullfold-cli"
        path = self.target_dir() / profile / exe
        if not path.is_file() or path.stat().st_size == 0:
            raise StepFailed("fullfold-cli 前置二进制缺失", 1)
        self.env["FULLFOLD_TEST_REAL_CLI"] = str(path)
        print(f"  fullfold-cli 就绪：{path}")
        return path

    def run_targeted_tests(self, crates: list[str]) -> None:
        if "fullfold-app" in crates:
            self.ensure_fullfold_cli()
        cmd = cargo_test_command("--profile", "quick", "--locked")
        for crate in crates:
            cmd += ["-p", crate]
        self.run("Rust 定向测试（受影响 crate）", cmd)

    def run_premerge_tests(self) -> None:
        self.ensure_fullfold_cli()
        self.run(
            "Rust 全量单测（本机 workspace，隔离设置与临时库）",
            cargo_test_command("--workspace", "--profile", "quick", "--locked"),
        )

    def check_extension(self, *, mode: str) -> None:
        npm = self.ensure_extension()
        if npm is None:
            return
        if mode == "dev":
            self.run("扩展测试", npm + ["test"], cwd=EXTENSION)
        elif mode == "push":
            self.run("扩展测试", npm + ["test"], cwd=EXTENSION)
            self.run("扩展构建", npm + ["run", "build"], cwd=EXTENSION)
        else:
            self.run("扩展测试", npm + ["test"], cwd=EXTENSION)
            self.run("扩展构建", npm + ["run", "build"], cwd=EXTENSION)
            self.run("扩展 ↔ 真桌面桥联调", npm + ["run", "test:real-bridge"], cwd=EXTENSION)

    def run_matrix_gate(
        self,
        *,
        strict: bool = False,
        gui: bool = False,
        allow_focus_steal: bool = False,
        perf_report: str | None = None,
    ) -> None:
        cmd = python_cmd() + ["tools/harness/matrix.py", "--all", "--ci-safe"]
        if strict:
            cmd.append("--strict")
        if gui:
            cmd += ["--gui", "--build-devtools"]
            if allow_focus_steal:
                cmd.append("--allow-focus-steal")
        if perf_report:
            cmd += ["--perf-report", perf_report]
        if strict and not perf_report:
            print(
                "注意：未传 --perf-report，矩阵性能红线仅按 informational 可选跳过提示，"
                "不代表真机性能实测通过；夜间/发版请附带 tools/perf 产出的 metrics.json。"
            )
        if not strict:
            print(
                "注意：CI-safe 矩阵门禁未启用 --strict，真机 GUI 必需项按显式 skip/partial 记录，"
                "不计作真机通过；发版前严格真机验证仍按 docs/RELEASE.md 执行。"
            )
        if strict and not gui and sys.platform == "win32":
            print(
                "注意：Windows --full/--strict 需要真机矩阵；未传 --gui 时 matrix1/2/3/core 真机项将按必需缺测失败。"
                "请在隔离桌面/VM 中加 --gui --allow-focus-steal。"
            )
        self.run(
            "统一发版前矩阵门禁（5 维交叉矩阵 + 核心回归 + 性能红线，"
            + ("严格真机/" if strict else "CI-safe 契约/夹具/真实无 GUI、")
            + "明细见报告）",
            cmd,
        )

    def check_artifacts(self) -> None:
        cargo = ROOT / "Cargo.toml"
        version = None
        try:
            match = CARGO_VERSION_RE.search(cargo.read_text(encoding="utf-8"))
            if match:
                version = match.group(1)
        except OSError:
            pass
        if not version:
            print("\n▶ 发版成品自检（跳过）\n  无法读取 workspace 版本号。")
            return
        tag = f"v{version}"
        dist = ROOT / "dist" / tag
        if not dist.is_dir() or not any(dist.iterdir()):
            print(f"\n▶ 发版成品自检（跳过）\n  本机未发现 dist/{tag}/ 成品；发版打包时由 package_release.sh 与 release.yml 强制执行。")
            return
        self.run(
            f"本机发版成品自检（dist/{tag}）",
            python_cmd() + ["scripts/release_verify.py", "--tag", tag, "--dist", str(dist), "--partial"],
        )


def _print_scope(runner: Runner, files: list[str], base_label: str) -> tuple[list[str], bool, list[str]]:
    crates, extension_changed, other = changed_scope(files)
    label = f"相对 {base_label} + 工作区" if base_label else "工作区"
    runner.info(f"变更影响面（{label}，共 {len(files)} 个文件）")
    print(f"  受影响 crate：{', '.join(crates) if crates else '无'}")
    print(f"  扩展变更：{'是' if extension_changed else '否'}")
    if other:
        print(f"  其它目录：{', '.join(other)}")
    return crates, extension_changed, other


def run_checks(
    runner: Runner,
    mode: str,
    base: str | None = None,
    *,
    root: Path = ROOT,
    env: dict[str, str] | None = None,
) -> None:
    if mode == "matrix":
        runner.run_matrix_gate(
            strict=bool(getattr(runner, "matrix_strict", False)),
            gui=bool(getattr(runner, "matrix_gui", False)),
            allow_focus_steal=bool(getattr(runner, "allow_focus_steal", False)),
            perf_report=getattr(runner, "perf_report", None),
        )
        return
    if mode == "premerge":
        runner.run_premerge_tests()
        return
    if mode == "tests":
        files, base_label = collect_changed_files(base, root=root, env=env)
        if not files:
            raise BaselineUnavailable(
                f"显式 --tests 未检测到任何可验证改动（工作区干净，基线：{base_label} 与 HEAD 无差异）；"
                "不把“无测试”当作通过，请用 --base <更早提交> 显式指定对照基线"
            )
        crates, extension_changed, _other = _print_scope(runner, files, base_label)
        if not crates and not extension_changed:
            print("  本次为文档/脚本等非代码改动（有明确变更文件），无需编译或运行测试。")
            return
        if crates:
            runner.run_targeted_tests(crates)
        if extension_changed:
            runner.check_extension(mode="dev")
        return
    runner.run_light_checks()
    if mode == "full":
        runner.run(
            "发布编排隔离演练（假 gh/ssh/scp/npx/pwsh，不联网）",
            python_cmd() + ["-m", "unittest", "tools.harness.tests.test_release_orchestrator"],
        )
        runner.run_matrix_gate(
            strict=not bool(getattr(runner, "matrix_ci_safe", False)),
            gui=bool(getattr(runner, "matrix_gui", False)),
            allow_focus_steal=bool(getattr(runner, "allow_focus_steal", False)),
            perf_report=getattr(runner, "perf_report", None),
        )
        runner.run("Rust 全量测试", cargo_test_command("--workspace", "--locked"))
        # 网页演示是发版资产：完整体检必须证明最新 main 仍能编出 wasm。
        if wasm_target_installed():
            runner.run(
                "网页版 wasm 编译门禁",
                [
                    "cargo", "check", "--target", WASM_TARGET, "--profile", "quick",
                    "--locked", "-p", "fullfold-web",
                ],
            )
        else:
            runner.info("网页版 wasm 编译门禁（跳过）")
            print(
                f"  本机未安装 {WASM_TARGET}。发版前请先执行："
                f"rustup target add {WASM_TARGET}"
            )
        runner.check_extension(mode="full")
        runner.check_artifacts()
    else:
        files, base_label = collect_changed_files(base, root=root, env=env)
        if not files:
            runner.info("变更影响面（工作区干净且相对基线无差异）")
            print("  仅运行轻检查；如需编译校验请用 --dev 或 --full，或对 --tests 指定 --base <更早提交>。")
        else:
            crates, extension_changed, _other = _print_scope(runner, files, base_label)
            runner.check_rust(crates, mode=mode)
            if extension_changed:
                runner.check_extension(mode=mode)
            elif not crates:
                print("  变更未命中 Rust crate 或扩展源码，无需 cargo 或扩展构建。")


# ---------------------------------------------------------------- 自测


def self_test() -> int:
    """离线规则自测：临时 git 仓库覆盖 push/PR/文档-only/基线缺失/浅克隆/脏工作区。"""
    cases: list[tuple[str, bool]] = []

    def expect(name: str, ok: bool) -> None:
        cases.append((name, bool(ok)))

    class RecordingRunner:
        def __init__(self) -> None:
            self.infos: list[str] = []
            self.targeted: list[list[str]] = []
            self.extensions: list[str] = []

        def info(self, message: str) -> None:
            self.infos.append(message)

        def run_targeted_tests(self, crates: list[str]) -> None:
            self.targeted.append(list(crates))

        def check_extension(self, *, mode: str) -> None:
            self.extensions.append(mode)

    def git(repo: Path, *args: str) -> str:
        result = subprocess.run(
            ["git", "-C", str(repo), *args],
            check=True,
            capture_output=True,
            text=True,
        )
        return result.stdout.strip()

    def new_repo(root: Path, name: str) -> Path:
        repo = root / name
        repo.mkdir()
        subprocess.run(["git", "init", "-q", "-b", "main", str(repo)], check=True, capture_output=True)
        git(repo, "config", "user.name", "alice")
        git(repo, "config", "user.email", "alice@example.com")
        return repo

    def write(repo: Path, rel: str, text: str = "x\n") -> None:
        path = repo / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")

    def commit(repo: Path, message: str) -> str:
        git(repo, "add", "-A")
        git(repo, "commit", "-q", "-m", message)
        return git(repo, "rev-parse", "HEAD")

    def event_env(root: Path, label: str, event_name: str, payload: dict, sha: str) -> dict[str, str]:
        path = root / f"event-{label}.json"
        path.write_text(json.dumps(payload), encoding="utf-8")
        return {
            "GITHUB_ACTIONS": "true",
            "GITHUB_EVENT_NAME": event_name,
            "GITHUB_EVENT_PATH": str(path),
            "GITHUB_SHA": sha,
        }

    def baseline_error(call) -> str | None:
        try:
            call()
        except BaselineUnavailable as exc:
            return str(exc)
        return None

    with tempfile.TemporaryDirectory(prefix="fullfold-check-selftest-") as raw_tmp:
        tmp = Path(raw_tmp)

        # 1. GitHub push：多提交 before..SHA 覆盖全部推送提交；单提交仅覆盖当次提交。
        repo = new_repo(tmp, "push")
        write(repo, "README.md", "base\n")
        base = commit(repo, "base")
        write(repo, "crates/cli/src/a.rs")
        first = commit(repo, "cli")
        write(repo, "crates/core/src/b.rs")
        tip = commit(repo, "core")
        files, label = collect_changed_files(
            root=repo,
            env=event_env(tmp, "push-multi", "push", {"before": base, "after": tip}, tip),
        )
        expect(
            "push 多提交 before..SHA 覆盖全部改动",
            files == ["crates/cli/src/a.rs", "crates/core/src/b.rs"]
            and "GitHub push" in label
            and changed_scope(files)[0] == ["fullfold-cli", "fullfold-core"],
        )
        single_files, _ = collect_changed_files(
            root=repo,
            env=event_env(tmp, "push-single", "push", {"before": first, "after": tip}, tip),
        )
        expect("push 单提交 before..SHA 仅覆盖本次提交", single_files == ["crates/core/src/b.rs"])

        # 2. GitHub PR：用事件 base.sha（即使本地 origin/main==HEAD 也不应漏验）。
        repo = new_repo(tmp, "pr")
        write(repo, "README.md", "base\n")
        base = commit(repo, "base")
        git(repo, "checkout", "-q", "-b", "feature")
        write(repo, "crates/app/src/ui.rs")
        head = commit(repo, "ui")
        git(repo, "update-ref", "refs/remotes/origin/main", head)
        files, label = collect_changed_files(
            root=repo,
            env=event_env(tmp, "pr-base", "pull_request", {"pull_request": {"base": {"sha": base}}}, head),
        )
        expect(
            "PR 使用事件 base.sha 且不受 origin/main==HEAD 影响",
            files == ["crates/app/src/ui.rs"] and "GitHub PR base" in label,
        )
        pr_missing = baseline_error(
            lambda: collect_changed_files(
                root=repo,
                env=event_env(tmp, "pr-no-base", "pull_request", {"pull_request": {}}, head),
            )
        )
        expect("PR 缺 base.sha 报错不静默成功", bool(pr_missing) and "base.sha" in (pr_missing or ""))
        pr_zero = baseline_error(
            lambda: collect_changed_files(
                root=repo,
                env=event_env(tmp, "pr-zero", "pull_request", {"pull_request": {"base": {"sha": "0" * 40}}}, head),
            )
        )
        expect("PR base 为零 SHA 报错", bool(pr_zero) and "零 SHA" in (pr_zero or ""))
        pr_unknown = baseline_error(
            lambda: collect_changed_files(
                root=repo,
                env=event_env(tmp, "pr-unknown", "pull_request", {"pull_request": {"base": {"sha": "b" * 40}}}, head),
            )
        )
        expect("PR base 提交不存在报错", bool(pr_unknown) and "不存在" in (pr_unknown or ""))

        # 3. 真正文档-only：有明确改动文件但不命中代码影响面，不调用测试。
        repo = new_repo(tmp, "docs")
        write(repo, "README.md", "base\n")
        commit(repo, "base")
        git(repo, "checkout", "-q", "-b", "docs-branch")
        write(repo, "docs/guide.md", "doc\n")
        commit(repo, "docs")
        runner = RecordingRunner()
        with contextlib.redirect_stdout(io.StringIO()):
            docs_err = baseline_error(lambda: run_checks(runner, "tests", root=repo, env={}))
        expect(
            "真正文档-only 通过且不编译/不跑测试",
            docs_err is None and not runner.targeted and not runner.extensions,
        )

        # 4. 本地干净且 origin/main==HEAD：显式 --tests 非零提示 --base，不把无测试当通过。
        repo = new_repo(tmp, "clean")
        write(repo, "README.md", "base\n")
        tip = commit(repo, "base")
        git(repo, "update-ref", "refs/remotes/origin/main", tip)
        runner = RecordingRunner()
        clean_err = baseline_error(lambda: run_checks(runner, "tests", root=repo, env={}))
        expect(
            "干净 origin/main==HEAD 的 --tests 报错并提示 --base",
            bool(clean_err) and "--base" in (clean_err or "") and not runner.targeted,
        )
        unchanged, _ = collect_changed_files(root=repo, env={})
        expect("本地干净基线相等时非 --tests 路径仍返回空集合（不增加日常成本）", unchanged == [])

        # 5. 本地错误基线：明确报错。
        repo = new_repo(tmp, "wrong")
        write(repo, "README.md", "base\n")
        commit(repo, "base")
        git(repo, "checkout", "-q", "-b", "feature")
        write(repo, "crates/cli/src/a.rs")
        commit(repo, "cli")
        wrong_err = baseline_error(
            lambda: collect_changed_files(base="no-such-ref", root=repo, env={})
        )
        expect("本地错误 --base 报错", bool(wrong_err) and "基线引用不存在" in (wrong_err or ""))

        # 6. 未提交修改与未跟踪文件纳入影响面。
        repo = new_repo(tmp, "dirty")
        write(repo, "crates/cli/src/a.rs", "1\n")
        write(repo, "crates/bridge/src/b.rs", "1\n")
        base = commit(repo, "base")
        git(repo, "update-ref", "refs/remotes/origin/main", base)
        write(repo, "crates/cli/src/a.rs", "2\n")
        write(repo, "crates/bridge/src/new.rs", "2\n")
        runner = RecordingRunner()
        with contextlib.redirect_stdout(io.StringIO()):
            dirty_err = baseline_error(lambda: run_checks(runner, "tests", root=repo, env={}))
        expect(
            "未提交修改与未跟踪文件纳入 --tests 影响面",
            dirty_err is None
            and len(runner.targeted) == 1
            and runner.targeted[0] == ["fullfold-bridge", "fullfold-cli"]
            and not runner.extensions,
        )

        # 7. 零 SHA、缺失 before 提交、事件文件缺失、浅克隆历史不足均不得静默成功。
        repo = new_repo(tmp, "broken-push")
        write(repo, "README.md", "base\n")
        base = commit(repo, "base")
        write(repo, "crates/cli/src/a.rs")
        tip = commit(repo, "cli")
        zero_err = baseline_error(
            lambda: collect_changed_files(
                root=repo,
                env=event_env(tmp, "zero", "push", {"before": "0" * 40, "after": tip}, tip),
            )
        )
        expect("push 零 SHA before 报错", bool(zero_err) and "零 SHA" in (zero_err or ""))
        missing_err = baseline_error(
            lambda: collect_changed_files(
                root=repo,
                env=event_env(tmp, "missing-before", "push", {"before": "a" * 40, "after": tip}, tip),
            )
        )
        expect("push before 缺失提交报错", bool(missing_err) and "不存在" in (missing_err or ""))
        no_file_env = {
            "GITHUB_ACTIONS": "true",
            "GITHUB_EVENT_NAME": "push",
            "GITHUB_EVENT_PATH": str(tmp / "no-such-event.json"),
            "GITHUB_SHA": tip,
        }
        no_file_err = baseline_error(
            lambda: collect_changed_files(root=repo, env=no_file_env)
        )
        expect("GitHub 事件文件缺失报错", bool(no_file_err) and "事件文件不存在" in (no_file_err or ""))

        shallow = tmp / "shallow"
        subprocess.run(
            ["git", "clone", "-q", "--depth", "1", repo.as_uri(), str(shallow)],
            check=True,
            capture_output=True,
        )
        shallow_err = baseline_error(
            lambda: collect_changed_files(
                root=shallow,
                env=event_env(tmp, "shallow", "push", {"before": base, "after": tip}, tip),
            )
        )
        expect(
            "浅克隆缺少 push before 报错并提示 fetch-depth: 0",
            bool(shallow_err)
            and "浅克隆" in (shallow_err or "")
            and "fetch-depth: 0" in (shallow_err or ""),
        )
        shallow_pr_err = baseline_error(
            lambda: collect_changed_files(
                root=shallow,
                env=event_env(
                    tmp,
                    "shallow-pr",
                    "pull_request",
                    {"pull_request": {"base": {"sha": base}}},
                    tip,
                ),
            )
        )
        expect(
            "浅克隆缺少 PR base 报错并提示 fetch-depth: 0",
            bool(shallow_pr_err)
            and "浅克隆" in (shallow_pr_err or "")
            and "fetch-depth: 0" in (shallow_pr_err or ""),
        )

        # 8. 独立检查失败不中断后续：收集全部失败、统一汇总、最终非零；required 前置立即失败。
        runner_env = Runner(
            isolated_test_env(tmp / "runner-env", dict(os.environ)),
            install=False,
            skip_extension=True,
        )
        with contextlib.redirect_stdout(io.StringIO()):
            ok_first = runner_env.run("检查 A", [sys.executable, "-c", "print('a')"], cwd=tmp)
            bad_second = runner_env.run(
                "检查 B", [sys.executable, "-c", "import sys; sys.exit(3)"], cwd=tmp
            )
            ok_third = runner_env.run("检查 C", [sys.executable, "-c", "print('c')"], cwd=tmp)
            bad_fourth = runner_env.run(
                "检查 D", [sys.executable, "-c", "import sys; sys.exit(4)"], cwd=tmp
            )
        summary = format_failure_summary(runner_env.failures)
        expect(
            "独立检查失败后继续执行、记录全部失败并明确汇总",
            ok_first
            and not bad_second
            and ok_third
            and not bad_fourth
            and runner_env.failures == [("检查 B", 3), ("检查 D", 4)]
            and "共 2 项独立检查失败" in summary
            and "检查 B（退出码 3）" in summary
            and "检查 D（退出码 4）" in summary,
        )
        required_raised = False
        try:
            with contextlib.redirect_stdout(io.StringIO()):
                runner_env.run(
                    "前置依赖",
                    [sys.executable, "-c", "import sys; sys.exit(5)"],
                    cwd=tmp,
                    required=True,
                )
        except StepFailed as exc:
            required_raised = exc.name == "前置依赖" and exc.code == 5
        expect(
            "required 前置失败立即抛出 StepFailed 且不混入独立失败汇总",
            required_raised and len(runner_env.failures) == 2,
        )
        env_check = isolated_test_env(tmp / "env-check", dict(os.environ))
        expect(
            "测试隔离环境设置 QUIET_MD_HOME 与临时 HOME/APPDATA/LOCALAPPDATA/TMPDIR",
            env_check.get("QUIET_MD_HOME") == str(tmp / "env-check" / "quiet")
            and env_check.get("HOME") == str(tmp / "env-check" / "home")
            and env_check.get("APPDATA") == str(tmp / "env-check" / "appdata")
            and env_check.get("LOCALAPPDATA") == str(tmp / "env-check" / "localappdata")
            and env_check.get("TMPDIR") == str(tmp / "env-check" / "tmp"),
        )

        # 9. 每个独立 cargo test 都带 --no-fail-fast（目标间失败也收集），并做多目标失败模拟。
        class PreviewRunner(Runner):
            def __init__(self) -> None:
                super().__init__({}, install=False, skip_extension=True)
                self.commands: list[list[str]] = []

            def run(self, name, cmd, cwd=ROOT, *, required=False) -> bool:
                self.commands.append(list(cmd))
                return True

            def ensure_fullfold_cli(self, profile: str = "quick") -> Path:
                return ROOT / "Cargo.toml"

        preview = PreviewRunner()
        preview.run_targeted_tests(["fullfold-core", "fullfold-cli"])
        targeted_cmd = next(
            (cmd for cmd in preview.commands if cmd[:2] == ["cargo", "test"]), []
        )
        preview.commands.clear()
        preview.run_premerge_tests()
        premerge_cmd = next(
            (cmd for cmd in preview.commands if cmd[:2] == ["cargo", "test"]), []
        )
        preview.commands.clear()

        class FullPreviewRunner(PreviewRunner):
            def run_light_checks(self) -> None:
                pass

            def run_matrix_gate(self, **kwargs) -> None:
                pass

            def check_extension(self, *, mode: str) -> None:
                pass

            def check_artifacts(self) -> None:
                pass

            def info(self, message: str) -> None:
                pass

        full_preview = FullPreviewRunner()
        with contextlib.redirect_stdout(io.StringIO()):
            run_checks(full_preview, "full")
        full_cmd = next(
            (cmd for cmd in full_preview.commands if cmd[:2] == ["cargo", "test"]), []
        )
        expect(
            "定向 / 合入前 / 全量 cargo test 均带 --no-fail-fast 且保留 --locked",
            targeted_cmd[:3] == ["cargo", "test", "--no-fail-fast"]
            and "--locked" in targeted_cmd
            and targeted_cmd.count("-p") == 2
            and premerge_cmd[:3] == ["cargo", "test", "--no-fail-fast"]
            and "--workspace" in premerge_cmd
            and "--profile" in premerge_cmd
            and "--locked" in premerge_cmd
            and full_cmd[:3] == ["cargo", "test", "--no-fail-fast"]
            and "--workspace" in full_cmd
            and "--locked" in full_cmd,
        )
        orchestrator_cmd = next(
            (
                cmd
                for cmd in full_preview.commands
                if "tools.harness.tests.test_release_orchestrator" in cmd
            ),
            [],
        )
        expect(
            "--full 接入发布编排隔离演练（unittest -m，失败走独立检查汇总）",
            orchestrator_cmd
            == [
                sys.executable,
                "-m",
                "unittest",
                "tools.harness.tests.test_release_orchestrator",
            ],
        )

        fake_cargo = tmp / "fake_cargo.py"
        failure_log = tmp / "fake-cargo-failures.txt"
        fake_cargo.write_text(
            "import os, sys\n"
            "args = sys.argv[1:]\n"
            "targets = [args[i + 1] for i, a in enumerate(args) if a == '-p' and i + 1 < len(args)]\n"
            "failed = targets if '--no-fail-fast' in args else targets[:1]\n"
            "with open(os.environ['FAKE_CARGO_FAILURE_LOG'], 'a', encoding='utf-8') as out:\n"
            "    for target in failed:\n"
            "        out.write(f'FAILED target {target}\\n')\n"
            "sys.exit(101)\n",
            encoding="utf-8",
        )
        sim_env = isolated_test_env(tmp / "cargo-sim-env", dict(os.environ))
        sim_env["FAKE_CARGO_FAILURE_LOG"] = str(failure_log)
        sim_runner = Runner(sim_env, install=False, skip_extension=True)
        with contextlib.redirect_stdout(io.StringIO()):
            sim_ok = sim_runner.run(
                "模拟 cargo test 多目标失败",
                [
                    sys.executable,
                    str(fake_cargo),
                    *cargo_test_command(
                        "--profile", "quick", "--locked", "-p", "fullfold-core", "-p", "fullfold-cli"
                    )[1:],
                ],
                cwd=tmp,
            )
            after_ok = sim_runner.run(
                "模拟失败后的独立检查",
                [sys.executable, "-c", "print('next')"],
                cwd=tmp,
            )
        sim_output = failure_log.read_text(encoding="utf-8") if failure_log.is_file() else ""
        expect(
            "cargo test 多目标失败模拟：--no-fail-fast 收集两个目标失败且后续独立检查继续",
            not sim_ok
            and after_ok
            and sim_runner.failures == [("模拟 cargo test 多目标失败", 101)]
            and "FAILED target fullfold-core" in sim_output
            and "FAILED target fullfold-cli" in sim_output,
        )

        # 10. 前置 required 错误提前退出前仍打印已有失败汇总，并保留失败码。
        original_run_checks = globals()["run_checks"]

        def aborting_run_checks(runner, mode, base=None, root=None, env=None):
            runner.run(
                "独立检查A", [sys.executable, "-c", "import sys; sys.exit(3)"], cwd=tmp
            )
            runner.run(
                "前置依赖B",
                [sys.executable, "-c", "import sys; sys.exit(4)"],
                cwd=tmp,
                required=True,
            )

        globals()["run_checks"] = aborting_run_checks
        abort_out, abort_err = io.StringIO(), io.StringIO()
        try:
            with contextlib.redirect_stdout(abort_out), contextlib.redirect_stderr(abort_err):
                abort_code = main(["--dev"])
        finally:
            globals()["run_checks"] = original_run_checks
        abort_stderr = abort_err.getvalue()
        expect(
            "前置错误提前退出前仍打印已有失败汇总并保留失败码",
            abort_code == 4
            and "共 1 项独立检查失败" in abort_stderr
            and "独立检查A（退出码 3）" in abort_stderr
            and "前置依赖B" in abort_stderr,
        )

    failed = [name for name, ok in cases if not ok]
    for name, ok in cases:
        print(("✓ " if ok else "✗ ") + name)
    if failed:
        print(f"自测失败：{len(failed)} 项未通过", file=sys.stderr)
        return 1
    print(f"check 变更影响面自测通过：{len(cases)} 项。")
    return 0


# ---------------------------------------------------------------- 入口


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Fullfold 自检入口（--dev / 推送前 / --tests / --premerge / --full）")
    parser.add_argument("--dev", action="store_true", help="日常开发快检（几十秒）")
    parser.add_argument("--full", action="store_true", help="发版前全量校验（默认严格矩阵；夜间 CI 可加 --matrix-ci-safe）")
    parser.add_argument("--matrix", action="store_true", help="只运行统一发版前矩阵门禁（--all --ci-safe）")
    parser.add_argument("--tests", action="store_true", help="需求完成：按改动范围运行受影响 Rust crate 单测与扩展测试（文档改动不编译）")
    parser.add_argument("--premerge", action="store_true", help="合入前：隔离环境下运行本机完整 Rust 单测（含 fullfold-cli 前置构建）")
    parser.add_argument("--base", help="变更影响面基准引用（默认 origin/main，其次 main；CI push/PR 默认用事件 before/base）")
    parser.add_argument("--self-test", action="store_true", help="只跑变更影响面规则自测（离线临时仓库）")
    parser.add_argument("--fast", action="store_true", help="--dev 的兼容别名")
    parser.add_argument("--install", action="store_true", help="缺少 node_modules 时先 npm ci")
    parser.add_argument("--skip-extension", action="store_true", help="跳过扩展测试与构建")
    parser.add_argument("--gui", action="store_true", help="矩阵门禁启动真机 GUI（隔离桌面/VM；构建 debug devtools 并跑矩阵 1/2/3/core）")
    parser.add_argument("--allow-focus-steal", action="store_true", help="Windows 真机矩阵允许窗口置前（仅在隔离桌面/VM 使用）")
    parser.add_argument("--strict", action="store_true", help="矩阵门禁启用 --strict（--full 默认启用）")
    parser.add_argument(
        "--matrix-ci-safe",
        action="store_true",
        help="仅与 --full 搭配：矩阵门禁不启用 --strict，真机 GUI 项显式 skip/partial（夜间 CI 用）",
    )
    parser.add_argument("--perf-report", help="传给矩阵门禁的 tools/perf metrics.json 路径")
    args = parser.parse_args(argv)

    if args.self_test:
        return self_test()

    dev_mode = args.dev or args.fast
    selected = [
        name
        for name, flag in (
            ("dev", dev_mode),
            ("full", args.full),
            ("matrix", args.matrix),
            ("tests", args.tests),
            ("premerge", args.premerge),
        )
        if flag
    ]
    if len(selected) > 1:
        parser.error(f"模式参数互斥：{' / '.join(selected)} 只能选一个")
    if args.matrix_ci_safe and not args.full:
        parser.error("--matrix-ci-safe 仅与 --full 搭配使用")
    if args.base and selected and selected[0] in ("full", "matrix", "premerge"):
        parser.error("--base 仅用于 --dev / 默认推送前 / --tests 的变更影响面")
    mode = selected[0] if selected else "push"

    work_temp = clean_temp_dir()
    scope_env = dict(os.environ)
    env = dict(os.environ)
    if work_temp is not None:
        env["TEMP"] = str(work_temp)
        env["TMP"] = str(work_temp)
        print(f"检测到 %TEMP% 含空格，子进程改用无空格临时目录：{work_temp}")

    test_env_root: Path | None = None
    if mode in ("tests", "premerge"):
        test_env_root = Path(
            tempfile.mkdtemp(
                prefix="fullfold-test-env-",
                dir=str(work_temp) if work_temp is not None else None,
            )
        )
        env = isolated_test_env(test_env_root, env)
        print(f"测试隔离环境（临时 HOME/APPDATA/LOCALAPPDATA/库/日志）：{test_env_root}")

    runner = Runner(env, install=args.install, skip_extension=args.skip_extension)
    runner.matrix_gui = bool(args.gui)
    runner.allow_focus_steal = bool(args.allow_focus_steal)
    runner.matrix_strict = bool(args.strict)
    runner.matrix_ci_safe = bool(args.matrix_ci_safe)
    runner.perf_report = args.perf_report
    started = time.time()
    try:
        run_checks(runner, mode, base=args.base, root=ROOT, env=scope_env)
    except BaselineUnavailable as exc:
        if runner.failures:
            print(format_failure_summary(runner.failures), file=sys.stderr)
        print(f"\n✗ 无法确定变更基线：{exc}", file=sys.stderr)
        return 2
    except EnvironmentMissing as exc:
        if runner.failures:
            print(format_failure_summary(runner.failures), file=sys.stderr)
        print(f"\n✗ 环境缺失：{exc}", file=sys.stderr)
        return 2
    except StepFailed as exc:
        if runner.failures:
            print(format_failure_summary(runner.failures), file=sys.stderr)
        print(f"\n✗ {exc}", file=sys.stderr)
        return exc.code if exc.code != 0 else 1
    finally:
        if test_env_root is not None:
            shutil.rmtree(test_env_root, ignore_errors=True)
        if work_temp is not None:
            shutil.rmtree(work_temp, ignore_errors=True)
            try:
                work_temp.parent.rmdir()
            except OSError:
                pass

    total = time.time() - started
    if runner.failures:
        print(format_failure_summary(runner.failures), file=sys.stderr)
        print(f"\n✗ 自检未通过（模式：{mode}）", file=sys.stderr)
        for name, seconds in runner.timings:
            print(f"  - {name}: {seconds:.1f}s")
        print(f"  合计: {total:.1f}s")
        return next((code for _, code in runner.failures if code), 1)
    print(f"\n✅ 自检全部通过（模式：{mode}）")
    for name, seconds in runner.timings:
        print(f"  - {name}: {seconds:.1f}s")
    print(f"  合计: {total:.1f}s")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
