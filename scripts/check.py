#!/usr/bin/env python3
"""Fullfold 三档自检入口（对标 Quiet 的三档加速检查）。

三档模式：
  --dev      日常开发快检（几十秒级）：全套轻检查（卫生门禁、分层门禁、发版特性白名单、
             载荷/版本/许可/发版规则与样本库校验等）+ 按变更影响范围的
             `cargo check --profile quick --locked -p <受影响 crate>`（扩展变更跑 npm test）。
  默认      推送前检查（1～2 分钟级）：同一套轻检查 + 按 git diff 影响范围选择
             `cargo check --profile quick --locked --all-targets -p <受影响 crate 及反向依赖>`
             （扩展变更跑 npm test + npm run build）；工作区干净且相对 main 无差异时给出清晰提示，
             只跑轻检查。
  --full     发版前全量校验：轻检查 + 统一发版前矩阵门禁（默认 --strict）+
             `cargo test --workspace --locked` + wasm 编译门禁
             + 扩展测试/构建/真桥联调 + 本机已打好的 dist 成品自检（存在时）。
             夜间 CI 等无真机 GUI 的环境可加 `--matrix-ci-safe`：矩阵门禁按
             CI-safe 非严格运行（真机项显式 skip/partial 记录，不当作失败）。
  --matrix   只运行统一发版前矩阵门禁（`tools/harness/matrix.py --all --ci-safe`）；
             真机 GUI 场景按平台能力显式 skipped，不假装通过。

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
  artifact_verify --self-test / release_online_verify --self-test /
  release_merge --self-test / release_publish --self-test / matrix --self-test。

Windows 上若 %TEMP% 含空格，脚本会自动为子进程挑一个无空格的临时目录
（ProgramData / SystemRoot\\Temp / 系统盘下的 fullfold-check-*），跑完清理。

用法：
  python3 scripts/check.py --dev
  python3 scripts/check.py                 # 推送前：只验变更影响面
  python3 scripts/check.py --full
  python3 scripts/check.py --full --matrix-ci-safe   # 夜间 CI：严格真机项改显式 skip/partial
  python3 scripts/check.py --fast --skip-extension
  python3 scripts/check.py --install

退出码：0 全部通过，1 某一步失败，2 环境缺失（如没有 npm / node_modules）。
"""

from __future__ import annotations

import argparse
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


def python_cmd() -> list[str]:
    return [sys.executable]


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


def _git(args: list[str]) -> bytes | None:
    try:
        result = subprocess.run(["git", *args], cwd=ROOT, capture_output=True)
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


def collect_changed_files() -> tuple[list[str], str]:
    """工作区相对 HEAD 的改动 + 当前分支相对 main 的提交；返回 (文件列表, 基线说明)。"""
    files: set[str] = set()
    if _git(["rev-parse", "--verify", "HEAD"]) is not None:
        files.update(_split_z(_git(["diff", "--name-only", "-z", "HEAD"])))
    files.update(_split_z(_git(["ls-files", "--others", "--exclude-standard", "-z"])))
    base_label = ""
    for candidate in ("main", "origin/main"):
        if _git(["rev-parse", "--verify", candidate]) is None:
            continue
        merge_base = _git(["merge-base", candidate, "HEAD"])
        if merge_base:
            sha = merge_base.decode().strip()
            files.update(_split_z(_git(["diff", "--name-only", "-z", sha, "HEAD"])))
            base_label = f"{candidate}（merge-base {sha[:8]}）"
            break
    return sorted(files), base_label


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


# ---------------------------------------------------------------- 执行器


class Runner:
    def __init__(self, env: dict[str, str], install: bool, skip_extension: bool) -> None:
        self.env = env
        self.install = install
        self.skip_extension = skip_extension
        self.timings: list[tuple[str, float]] = []
        self._npm: list[str] | None | bool = False

    def run(self, name: str, cmd: list[str], cwd: Path = ROOT) -> None:
        print(f"\n▶ {name}")
        print(f"  $ {' '.join(cmd)}")
        started = time.time()
        result = subprocess.run(cmd, cwd=cwd, env=self.env)
        self.timings.append((name, time.time() - started))
        if result.returncode != 0:
            raise StepFailed(name, result.returncode)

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
                self.run("扩展依赖安装", npm + ["ci"], cwd=EXTENSION)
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


def run_checks(runner: Runner, mode: str) -> None:
    if mode == "matrix":
        runner.run_matrix_gate(
            strict=bool(getattr(runner, "matrix_strict", False)),
            gui=bool(getattr(runner, "matrix_gui", False)),
            allow_focus_steal=bool(getattr(runner, "allow_focus_steal", False)),
            perf_report=getattr(runner, "perf_report", None),
        )
        return
    runner.run_light_checks()
    if mode == "full":
        runner.run_matrix_gate(
            strict=not bool(getattr(runner, "matrix_ci_safe", False)),
            gui=bool(getattr(runner, "matrix_gui", False)),
            allow_focus_steal=bool(getattr(runner, "allow_focus_steal", False)),
            perf_report=getattr(runner, "perf_report", None),
        )
        runner.run("Rust 全量测试", ["cargo", "test", "--workspace", "--locked"])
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
        files, base_label = collect_changed_files()
        if not files:
            runner.info("变更影响面（工作区干净且相对 main 无差异）")
            print("  仅运行轻检查；如需编译校验请用 --dev 或 --full。")
        else:
            crates, extension_changed, other = changed_scope(files)
            label = f"相对 {base_label} + 工作区" if base_label else "工作区"
            runner.info(f"变更影响面（{label}，共 {len(files)} 个文件）")
            print(f"  受影响 crate：{', '.join(crates) if crates else '无'}")
            print(f"  扩展变更：{'是' if extension_changed else '否'}")
            if other:
                print(f"  其它目录：{', '.join(other)}")
            runner.check_rust(crates, mode=mode)
            if extension_changed:
                runner.check_extension(mode=mode)
            elif not crates:
                print("  变更未命中 Rust crate 或扩展源码，无需 cargo 或扩展构建。")


# ---------------------------------------------------------------- 入口


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Fullfold 三档自检（--dev / 默认推送前 / --full）")
    parser.add_argument("--dev", action="store_true", help="日常开发快检（几十秒）")
    parser.add_argument("--full", action="store_true", help="发版前全量校验（默认严格矩阵；夜间 CI 可加 --matrix-ci-safe）")
    parser.add_argument("--matrix", action="store_true", help="只运行统一发版前矩阵门禁（--all --ci-safe）")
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

    dev_mode = args.dev or args.fast
    if dev_mode and args.full:
        parser.error("--dev/--fast 与 --full 不能同时使用")
    if args.matrix and (dev_mode or args.full):
        parser.error("--matrix 需单独使用（--full 已内置矩阵门禁）")
    if args.matrix_ci_safe and not args.full:
        parser.error("--matrix-ci-safe 仅与 --full 搭配使用")
    mode = "full" if args.full else ("dev" if dev_mode else ("matrix" if args.matrix else "push"))

    work_temp = clean_temp_dir()
    env = dict(os.environ)
    if work_temp is not None:
        env["TEMP"] = str(work_temp)
        env["TMP"] = str(work_temp)
        print(f"检测到 %TEMP% 含空格，子进程改用无空格临时目录：{work_temp}")

    runner = Runner(env, install=args.install, skip_extension=args.skip_extension)
    runner.matrix_gui = bool(args.gui)
    runner.allow_focus_steal = bool(args.allow_focus_steal)
    runner.matrix_strict = bool(args.strict)
    runner.matrix_ci_safe = bool(args.matrix_ci_safe)
    runner.perf_report = args.perf_report
    started = time.time()
    try:
        run_checks(runner, mode)
    except EnvironmentMissing as exc:
        print(f"\n✗ 环境缺失：{exc}", file=sys.stderr)
        return 2
    except StepFailed as exc:
        print(f"\n✗ {exc}", file=sys.stderr)
        return exc.code if exc.code != 0 else 1
    finally:
        if work_temp is not None:
            shutil.rmtree(work_temp, ignore_errors=True)
            try:
                work_temp.parent.rmdir()
            except OSError:
                pass

    total = time.time() - started
    print(f"\n✅ 自检全部通过（模式：{mode}）")
    for name, seconds in runner.timings:
        print(f"  - {name}: {seconds:.1f}s")
    print(f"  合计: {total:.1f}s")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
