#!/usr/bin/env python3
"""macOS 发版构建门禁：SDK >= 26、二进制 minos == 13.0，并核对 CI/打包接线。

用法：
  python3 scripts/macos_release_gate.py --self-test
  python3 scripts/macos_release_gate.py --check-sdk "$(xcrun --show-sdk-version)"
  otool -l <binary> | python3 scripts/macos_release_gate.py --check-minos fullfold

退出码：0 通过，1 门禁未通过，2 用法错误。
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MIN_SDK_MAJOR = 26
EXPECTED_MINOS = "13.0"


def check_sdk(raw: str) -> str | None:
    value = raw.strip()
    match = re.fullmatch(r"(\d+)(?:\.\d+)*", value)
    if not match:
        return f"macOS SDK 版本无法识别：{value or '<empty>'}（需要 >= {MIN_SDK_MAJOR}）"
    if int(match.group(1)) < MIN_SDK_MAJOR:
        return f"macOS SDK >= {MIN_SDK_MAJOR} 才允许正式构建，当前 SDK={value}"
    return None


def parse_minos(otool_text: str) -> str | None:
    command = ""
    for raw_line in otool_text.splitlines():
        line = raw_line.strip()
        if line.startswith("cmd "):
            command = line[4:].strip()
            continue
        if command == "LC_BUILD_VERSION" and line.startswith("minos "):
            parts = line.split()
            if len(parts) >= 2:
                return parts[1]
        if command == "LC_VERSION_MIN_MACOSX" and line.startswith("version "):
            parts = line.split()
            if len(parts) >= 2:
                return parts[1]
    return None


def check_minos(label: str, otool_text: str) -> str | None:
    minos = parse_minos(otool_text)
    if minos != EXPECTED_MINOS:
        return (
            f"macOS {label} 的最低系统版本 minos={minos or '<missing>'}，"
            f"要求必须为 {EXPECTED_MINOS}"
        )
    return None


def check_repo_wiring(ci_text: str, release_text: str, package_text: str) -> list[str]:
    errors: list[str] = []
    if "macos-26" not in ci_text or "macos-15" in ci_text:
        errors.append("ci.yml 的 macOS runner 必须为 macos-26")
    if "runs-on: macos-26" not in release_text or "macos-15" in release_text:
        errors.append("release.yml 的 macOS runner 必须为 macos-26")
    if 'MACOSX_DEPLOYMENT_TARGET: "13.0"' not in release_text:
        errors.append("release.yml 必须保留 MACOSX_DEPLOYMENT_TARGET=13.0")
    if "x86_64-apple-darwin" not in release_text:
        errors.append("release.yml 必须保留 x86_64 交叉构建")
    if "macos_release_gate.py" not in package_text:
        errors.append("package_release.sh 必须接入 macos_release_gate.py 构建门禁")
    if "--check-sdk" not in package_text or "--check-minos" not in package_text:
        errors.append("package_release.sh 必须同时校验 SDK 与二进制 minos")
    if "xcrun --show-sdk-version" not in package_text or "otool -l" not in package_text:
        errors.append("package_release.sh 必须使用真实 xcrun --show-sdk-version / otool -l")
    return errors


def self_test() -> int:
    cases: list[tuple[str, bool]] = []

    def expect(name: str, ok: bool) -> None:
        cases.append((name, ok))

    expect("SDK 26.0 通过", check_sdk("26.0") is None)
    expect("SDK 26.1.2 通过", check_sdk("26.1.2") is None)
    expect("SDK 25.5 被拦下", check_sdk("25.5") is not None)
    expect("SDK 空串被拦下", check_sdk("") is not None)
    expect("SDK 非数字被拦下", check_sdk("beta") is not None)

    build_version = """Load command 8
      cmd LC_BUILD_VERSION
  cmdsize 32
 platform 1
    minos 13.0
      sdk 26.0
"""
    expect("LC_BUILD_VERSION minos 13.0 通过", check_minos("app", build_version) is None)
    expect(
        "LC_BUILD_VERSION minos 12.0 被拦下",
        check_minos("app", build_version.replace("13.0", "12.0")) is not None,
    )
    old_command = """Load command 8
      cmd LC_VERSION_MIN_MACOSX
  cmdsize 16
  version 13.0
      sdk 26.0
"""
    expect("LC_VERSION_MIN_MACOSX 13.0 兼容通过", check_minos("app", old_command) is None)
    expect("缺少 minos 被拦下", check_minos("app", "Load command 0\n") is not None)

    ci_path = ROOT / ".github/workflows/ci.yml"
    release_path = ROOT / ".github/workflows/release.yml"
    package_path = ROOT / "scripts/package_release.sh"
    if ci_path.is_file() and release_path.is_file() and package_path.is_file():
        ci_text = ci_path.read_text(encoding="utf-8")
        release_text = release_path.read_text(encoding="utf-8")
        package_text = package_path.read_text(encoding="utf-8")
        expect(
            "仓库 workflow / package 接线通过",
            check_repo_wiring(ci_text, release_text, package_text) == [],
        )
        expect(
            "旧 macos-15 runner 被拦下",
            check_repo_wiring(
                ci_text.replace("macos-26", "macos-15"),
                release_text,
                package_text,
            )
            != [],
        )
        expect(
            "缺少 minos 门禁被拦下",
            check_repo_wiring(ci_text, release_text, package_text.replace("--check-minos", "")) != [],
        )
    else:
        expect("仓库 workflow / package 文件存在", False)

    failed = [name for name, ok in cases if not ok]
    for name, ok in cases:
        print(("✓ " if ok else "✗ ") + name)
    if failed:
        print(f"自测失败：{len(failed)} 项", file=sys.stderr)
        return 1
    print(f"自测通过：{len(cases)} 项。")
    return 0


def main(argv: list[str]) -> int:
    if argv == ["--self-test"]:
        return self_test()
    if len(argv) == 2 and argv[0] == "--check-sdk":
        error = check_sdk(argv[1])
        if error:
            print(error, file=sys.stderr)
            return 1
        return 0
    if len(argv) == 2 and argv[0] == "--check-minos":
        error = check_minos(argv[1], sys.stdin.read())
        if error:
            print(error, file=sys.stderr)
            return 1
        return 0
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
