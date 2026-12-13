#!/usr/bin/env python3
"""Fullfold 一键自检（对标 Quiet 的 `scripts/check.sh`）。

默认依次运行：
  1. `scripts/hygiene.py`            仓库卫生门禁
  2. `scripts/hygiene.py --self-test` 卫生规则正反用例自测
  3. `skills/fullfold/scripts/test_check_update.py` 技能更新脚本单元测试
  4. `scripts/payload_limits.py`     共享载荷限额防漂移（真桥 / 核心库 / 扩展 / 假桥）
  5. `scripts/extension_version.py`  插件版本一致性（manifest.json 与 package.json）
  6. `scripts/version_assets.py --check` 版本资产登记表（Cargo/安装器/README/内置亮点）
  7. `scripts/version_assets.py --self-test` 版本资产规则自测
  8. `scripts/licences.py --check`   第三方许可清单是否与锁文件一致
  9. `scripts/release_checklist.py --self-test`  发版清单风险规则自测
 10. `cargo test --workspace --locked`
 11. 浏览器扩展 `npm test` + `npm run build` + 扩展 ↔ 真桌面桥联调

`--fast` 把第 10 步换成 `cargo check --workspace --locked`，适合提交前快速过一遍；
`--install` 会先跑 `npm ci` 补齐 `extension/node_modules`。

Windows 上若 `%TEMP%` 含空格，脚本会自动为子进程挑一个无空格的临时目录
（ProgramData / SystemRoot\\Temp / 系统盘下的 fullfold-check-*），跑完清理。

用法：
  python3 scripts/check.py
  python3 scripts/check.py --fast
  python3 scripts/check.py --install
  python3 scripts/check.py --skip-extension

退出码：0 全部通过，1 某一步失败，2 环境缺失（如没有 npm / node_modules）。
"""

from __future__ import annotations

import argparse
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
EXTENSION = ROOT / "extension"


class StepFailed(RuntimeError):
    def __init__(self, name: str, code: int) -> None:
        super().__init__(f"{name} 失败（退出码 {code}）")
        self.name = name
        self.code = code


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


class Runner:
    def __init__(self, env: dict[str, str]) -> None:
        self.env = env
        self.timings: list[tuple[str, float]] = []

    def run(self, name: str, cmd: list[str], cwd: Path = ROOT) -> None:
        print(f"\n▶ {name}")
        print(f"  $ {' '.join(cmd)}")
        started = time.time()
        result = subprocess.run(cmd, cwd=cwd, env=self.env)
        self.timings.append((name, time.time() - started))
        if result.returncode != 0:
            raise StepFailed(name, result.returncode)


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Fullfold 一键自检")
    parser.add_argument("--fast", action="store_true", help="cargo check 代替全量测试")
    parser.add_argument("--install", action="store_true", help="缺少 node_modules 时先 npm ci")
    parser.add_argument("--skip-extension", action="store_true", help="跳过扩展测试与构建")
    args = parser.parse_args(argv)

    work_temp = clean_temp_dir()
    env = dict(os.environ)
    if work_temp is not None:
        env["TEMP"] = str(work_temp)
        env["TMP"] = str(work_temp)
        print(f"检测到 %TEMP% 含空格，子进程改用无空格临时目录：{work_temp}")

    runner = Runner(env)
    started = time.time()
    try:
        runner.run("仓库卫生门禁", python_cmd() + ["scripts/hygiene.py"])
        runner.run(
            "卫生门禁规则自测",
            python_cmd() + ["scripts/hygiene.py", "--self-test"],
        )
        runner.run(
            "技能更新脚本自测",
            python_cmd() + ["skills/fullfold/scripts/test_check_update.py"],
        )
        runner.run("共享载荷限额一致性", python_cmd() + ["scripts/payload_limits.py"])
        runner.run("插件版本一致性", python_cmd() + ["scripts/extension_version.py"])
        runner.run("版本资产一致性", python_cmd() + ["scripts/version_assets.py", "--check"])
        runner.run(
            "版本资产规则自测",
            python_cmd() + ["scripts/version_assets.py", "--self-test"],
        )
        runner.run("第三方许可检查", python_cmd() + ["scripts/licences.py", "--check"])
        runner.run(
            "发版清单规则自测",
            python_cmd() + ["scripts/release_checklist.py", "--self-test"],
        )

        cargo_cmd = ["cargo", "check" if args.fast else "test", "--workspace", "--locked"]
        runner.run("Rust " + ("check" if args.fast else "test"), cargo_cmd)

        if not args.skip_extension:
            npm = npm_cmd()
            if npm is None:
                print("找不到 npm，请安装 Node.js 20+ 后重试", file=sys.stderr)
                return 2
            if not (EXTENSION / "node_modules").is_dir():
                if args.install:
                    runner.run("扩展依赖安装", npm + ["ci"], cwd=EXTENSION)
                else:
                    print(
                        "extension/node_modules 缺失：先运行 `cd extension && npm ci`，"
                        "或加 --install 让脚本自动安装。",
                        file=sys.stderr,
                    )
                    return 2
            runner.run("扩展测试", npm + ["test"], cwd=EXTENSION)
            runner.run("扩展构建", npm + ["run", "build"], cwd=EXTENSION)
            runner.run("扩展 ↔ 真桌面桥联调", npm + ["run", "test:real-bridge"], cwd=EXTENSION)
    except StepFailed as exc:
        print(f"\n✗ {exc}", file=sys.stderr)
        return exc.code if exc.code != 0 else 1
    finally:
        if work_temp is not None:
            shutil.rmtree(work_temp, ignore_errors=True)
            # 顺手清掉空的父目录，不在系统盘留下空壳。
            try:
                work_temp.parent.rmdir()
            except OSError:
                pass

    total = time.time() - started
    print("\n✅ 自检全部通过")
    for name, seconds in runner.timings:
        print(f"  - {name}: {seconds:.1f}s")
    print(f"  合计: {total:.1f}s")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
