#!/usr/bin/env python3
"""macOS 发版构建门禁：SDK >= 26、二进制 minos == 13.0，并核对 CI/打包接线。

长期发版规范：macOS 正式包在 Mac 本机用 `scripts/package_release.sh` 编打，不再依赖云端
macOS runner；CI 测试阶段仍跑 `macos-15`（不依赖 macOS 26 SDK）。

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
CI_MACOS_RUNNER = "macos-15"


def check_sdk(raw: str) -> str | None:
    value = raw.strip()
    match = re.fullmatch(r"(\d+)(?:\.\d+)*", value)
    if not match:
        return f"macOS SDK 版本无法识别：{value or '<empty>'}（需要 >= {MIN_SDK_MAJOR}）"
    if int(match.group(1)) < MIN_SDK_MAJOR:
        return f"macOS SDK >= {MIN_SDK_MAJOR} 才允许正式构建，当前 SDK={value}"
    return None


def parse_minos(otool_text: str) -> list[str]:
    values: list[str] = []
    command = ""
    for raw_line in otool_text.splitlines():
        line = raw_line.strip()
        if line.startswith("cmd "):
            command = line[4:].strip()
            continue
        if command == "LC_BUILD_VERSION" and line.startswith("minos "):
            parts = line.split()
            if len(parts) >= 2:
                values.append(parts[1])
        elif command == "LC_VERSION_MIN_MACOSX" and line.startswith("version "):
            parts = line.split()
            if len(parts) >= 2:
                values.append(parts[1])
    return values


def check_minos(label: str, otool_text: str) -> str | None:
    values = parse_minos(otool_text)
    if not values:
        return (
            f"macOS {label} 的最低系统版本 minos=<missing>，"
            f"要求必须为 {EXPECTED_MINOS}"
        )
    if any(value != EXPECTED_MINOS for value in values):
        return (
            f"macOS {label} 共发现 {len(values)} 处 minos={', '.join(values)}，"
            f"要求所有架构/加载命令都必须为 {EXPECTED_MINOS}"
        )
    return None


def strip_comments(text: str) -> str:
    """去掉整行与行尾注释（忽略引号内 # 与 ${#...} 之类非空白前缀），避免注释误触发接线检查。"""
    out: list[str] = []
    for raw_line in text.splitlines():
        quote = ""
        cut = len(raw_line)
        for i, ch in enumerate(raw_line):
            if quote:
                if ch == quote and (i == 0 or raw_line[i - 1] != "\\"):
                    quote = ""
            elif ch in ("'", '"'):
                quote = ch
            elif ch == "#" and (i == 0 or raw_line[i - 1].isspace()):
                cut = i
                break
        out.append(raw_line[:cut].rstrip())
    return "\n".join(out)


def check_repo_wiring(ci_text: str, release_text: str, package_text: str) -> list[str]:
    errors: list[str] = []
    ci = strip_comments(ci_text)
    release = strip_comments(release_text)
    package = strip_comments(package_text)
    ci_macos = set(re.findall(r"\bmacos-\d+\b", ci))
    if CI_MACOS_RUNNER not in ci_macos or any(runner != CI_MACOS_RUNNER for runner in ci_macos):
        errors.append(f"ci.yml 的 macOS 测试 runner 必须且只能为 {CI_MACOS_RUNNER}")
    release_macos = set(re.findall(r"\bmacos-\d+\b", release))
    if release_macos:
        errors.append(
            "release.yml 不得再使用云端 macOS runner（正式 dmg 由 Mac 本机 package_release.sh 构建）"
        )
    if re.search(r"package_release\.sh[^\n]*--only-app", release):
        errors.append("release.yml 不得云端构建 macOS 安装包（改由 Mac 本机执行 package_release.sh --only-app）")
    uses_ci = bool(re.search(r"^\s*uses:\s*\./\.github/workflows/ci\.yml\s*$", release, re.MULTILINE))
    uses_trusted_evidence = (
        "release_ci_gate.py" in release
        and "--tag" in release
        and "--commit" in release
        and "actions: read" in release
    )
    if not (uses_ci or uses_trusted_evidence):
        errors.append(
            "release.yml 必须复用 ci.yml 全量测试阶段（直接调用或同仓同 SHA 可信 CI 证据门禁）"
        )
    if "release_online_verify.py" not in release or "--check-repo-sync" not in release:
        errors.append("release.yml 必须保留 release_online_verify.py --check-repo-sync 发版前预检")
    if "macos_release_gate.py" not in package:
        errors.append("package_release.sh 必须接入 macos_release_gate.py 构建门禁")
    if "--check-sdk" not in package or "--check-minos" not in package:
        errors.append("package_release.sh 必须同时校验 SDK 与二进制 minos")
    if "xcrun --show-sdk-version" not in package or "otool -l" not in package:
        errors.append("package_release.sh 必须使用真实 xcrun --show-sdk-version / otool -l")
    if "MACOSX_DEPLOYMENT_TARGET" not in package or '13.0' not in package:
        errors.append("package_release.sh 必须固定 macOS 最低系统版本 13.0")
    if "x86_64-apple-darwin" not in package:
        errors.append("package_release.sh 必须保留 x86_64 交叉构建（Mac 本机双架构）")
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

    fat_ok = build_version + "\n" + build_version.replace("Load command 8", "Load command 18")
    expect("fat 两架构 minos 均为 13.0 通过", check_minos("fat app", fat_ok) is None)
    fat_mixed = build_version + "\n" + build_version.replace("13.0", "14.0")
    expect(
        "fat 混合架构 minos 不一致被拦下",
        check_minos("fat app", fat_mixed) is not None,
    )
    old_mixed = old_command + "\n" + old_command.replace("version 13.0", "version 13.0")
    expect("两处旧式 minos 13.0 通过", check_minos("legacy app", old_mixed) is None)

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
            "ci 误用 macos-26 被拦下",
            check_repo_wiring(
                ci_text.replace(CI_MACOS_RUNNER, "macos-26"),
                release_text,
                package_text,
            )
            != [],
        )
        expect(
            "release 重新云端使用 macOS runner 被拦下",
            check_repo_wiring(
                ci_text,
                release_text + "\njobs:\n  macos:\n    runs-on: macos-26\n",
                package_text,
            )
            != [],
        )
        expect(
            "release 云端调用 package_release.sh --only-app 被拦下",
            check_repo_wiring(
                ci_text,
                release_text + "\n      - run: ./scripts/package_release.sh vX.Y.Z --only-app\n",
                package_text,
            )
            != [],
        )
        no_ci_reuse = re.sub(
            r"^\s*uses:\s*\./\.github/workflows/ci\.yml\s*$",
            "",
            release_text,
            flags=re.MULTILINE,
        ).replace("release_ci_gate.py", "other_gate.py")
        expect(
            "release 未复用 ci.yml 被拦下",
            check_repo_wiring(ci_text, no_ci_reuse, package_text) != [],
        )
        expect(
            "release 缺少 check-repo-sync 预检被拦下",
            check_repo_wiring(
                ci_text,
                release_text.replace("--check-repo-sync", "--no-sync-check"),
                package_text,
            )
            != [],
        )
        expect(
            "缺少 minos 门禁被拦下",
            check_repo_wiring(ci_text, release_text, package_text.replace("--check-minos", "")) != [],
        )
        expect(
            "缺少 x86_64 交叉构建被拦下",
            check_repo_wiring(
                ci_text, release_text, package_text.replace("x86_64-apple-darwin", "")
            )
            != [],
        )
        expect(
            "注释中的其它 runner 不误报",
            check_repo_wiring(
                ci_text + "\n# 历史 runner: macos-26\n",
                release_text + "\n# 历史 runner: macos-15\n",
                package_text,
            )
            == [],
        )
        expect(
            "仅注释出现 macos-15 不能通过",
            check_repo_wiring(
                ci_text.replace(CI_MACOS_RUNNER, "macos-26") + "\n# macos-15\n",
                release_text,
                package_text,
            )
            != [],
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
