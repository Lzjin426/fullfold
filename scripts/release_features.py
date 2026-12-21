#!/usr/bin/env python3
"""Fullfold 发版特性白名单门禁（纯 Python 3 标准库，秒级、不编译）。

发版产物只能启用生产默认特性：
  1. `crates/app/Cargo.toml` 的 `[features].default` 不得包含 `gpui-driver`
     （由并行 GPUI 自动化测试 worker 引入）或任何 debug/测试特性（如 `devtools`）；
  2. 发布流水线与打包脚本（`.github/workflows/*.yml`、`scripts/package_*.sh|ps1`、
     `scripts/macos_release_gate.py`、`scripts/check.py`）不得出现启用
     `gpui-driver` / `--all-features` / `--features` 的命令；
  3. 上述文件里的 `cargo build|test|check|run|install|package|publish` 命令必须显式带 `--locked`。

用法：
  python3 scripts/release_features.py              # 检查当前仓库
  python3 scripts/release_features.py --self-test  # 正反用例自测

退出码：0 通过，1 违规，2 用法/文件缺失。
"""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CARGO_TOML = "crates/app/Cargo.toml"
# 特征名与参数拼接生成：本脚本自身被静态扫描时不会命中自己。
DRIVER_FEATURE = "gpui-" + "driver"
ALL_FEATURES_FLAG = "--" + "all-features"
FEATURES_FLAG = "--" + "features"
SHORT_FEATURES_FLAG = "-" + "F"
DEBUG_FEATURES = {DRIVER_FEATURE, "devtools"}

SCAN_PATTERNS = (
    ".github/workflows/*.yml",
    "scripts/package_*.sh",
    "scripts/package_*.ps1",
    "scripts/macos_release_gate.py",
    "scripts/check.py",
)


def strip_comments(text: str, suffix: str) -> str:
    """去掉行注释，保留字符串内的 # 与行号（用空行占位）。"""
    if suffix == ".rs":
        return text
    out: list[str] = []
    in_block = False
    for raw_line in text.splitlines():
        if suffix == ".ps1":
            line = raw_line
            if in_block:
                if "#>" in line:
                    in_block = False
                out.append("")
                continue
            if "<#" in line:
                before = line.split("<#", 1)[0]
                if "#>" not in line.split("<#", 1)[1]:
                    in_block = True
                out.append(before)
                continue
        else:
            line = raw_line
        quote = ""
        cut = len(line)
        for i, ch in enumerate(line):
            if quote:
                if ch == quote and (i == 0 or line[i - 1] != "\\"):
                    quote = ""
            elif ch in ('"', "'"):
                quote = ch
            elif ch == "#" and (i == 0 or line[i - 1].isspace()):
                cut = i
                break
        out.append(line[:cut])
    return "\n".join(out)


def parse_features(cargo_text: str) -> dict[str, list[str]]:
    """解析 crates/app/Cargo.toml 的 [features] 表。"""
    features: dict[str, list[str]] = {}
    in_features = False
    section_lines: list[str] = []
    for raw_line in cargo_text.splitlines():
        stripped = raw_line.strip()
        if stripped.startswith("[") and stripped.endswith("]"):
            if in_features:
                break
            in_features = stripped == "[features]"
            continue
        if in_features:
            section_lines.append(raw_line)
    section = "\n".join(section_lines)
    # 支持多行数组：按 `name = [` 到对应 `]` 解析。
    for match in re.finditer(r"(?m)^([A-Za-z0-9_-]+)\s*=\s*\[(.*?)\]", section, re.DOTALL):
        name = match.group(1)
        body = match.group(2)
        features[name] = re.findall(r'"([^"]*)"', body)
    return features


def is_debug_feature(name: str) -> bool:
    lowered = name.lower()
    return (
        name in DEBUG_FEATURES
        or "driver" in lowered
        or "devtools" in lowered
        or lowered.startswith("test-")
        or lowered.endswith("-test")
    )


def check_cargo_features(cargo_text: str) -> list[str]:
    features = parse_features(cargo_text)
    default = list(features.get("default", []))
    problems: list[str] = []
    # 传递展开 default 启用的特性闭包：default → 其它特性 → 第三方特性名。
    seen: set[str] = set()
    pending = list(default)
    while pending:
        name = pending.pop()
        if name in seen:
            continue
        seen.add(name)
        if is_debug_feature(name):
            problems.append(
                f"{CARGO_TOML}: [features].default 禁止包含 debug/测试特性 {name}"
                "（发布构建只能使用生产默认配置）"
            )
        pending.extend(features.get(name, []))
    return problems


def logical_lines(code: str) -> list[tuple[int, str]]:
    """合并反斜杠续行，返回 (起始行号, 合并后的逻辑行)。"""
    result: list[tuple[int, str]] = []
    pending: list[str] = []
    start = 0
    for line_no, line in enumerate(code.splitlines(), start=1):
        if not pending:
            start = line_no
        stripped = line.rstrip()
        if stripped.endswith("\\"):
            pending.append(stripped[:-1])
            continue
        pending.append(line)
        result.append((start, " ".join(part.strip() for part in pending)))
        pending = []
    if pending:
        result.append((start, " ".join(part.strip() for part in pending)))
    return result


def scan_text(rel_path: str, text: str) -> list[str]:
    suffix = Path(rel_path).suffix
    code = strip_comments(text, suffix)
    problems: list[str] = []
    forbidden_tokens = (DRIVER_FEATURE, ALL_FEATURES_FLAG, FEATURES_FLAG)
    for line_no, line in enumerate(code.splitlines(), start=1):
        lower = line.lower()
        for token in forbidden_tokens:
            if token.lower() in lower:
                problems.append(
                    f"{rel_path}:{line_no}: 发布流水线/脚本禁止使用 {token}（发布构建只能用默认生产特性）"
                )
                break
    cargo_cmd = re.compile(
        r"\bcargo\s+(?:build|test|check|run|install|package|publish)\b(?=\s+-|\s*$)([^\n]*)"
    )
    short_features = re.compile(r"(?<![\w-])" + re.escape(SHORT_FEATURES_FLAG))
    for line_no, line in logical_lines(code):
        for match in cargo_cmd.finditer(line):
            args = match.group(1)
            if not re.search(r"(?<![\w-])--locked(?![\w-])", args):
                problems.append(
                    f"{rel_path}:{line_no}: cargo 命令必须显式带 --locked（{line.strip()}）"
                )
            if short_features.search(args):
                problems.append(
                    f"{rel_path}:{line_no}: 发布流水线/脚本禁止使用 {SHORT_FEATURES_FLAG}"
                    "（--features 短参数；发布构建只能用默认生产特性）"
                )
    return problems


def check_repo(root: Path) -> tuple[list[str], list[str], int]:
    """返回 (违规列表, 扫描文件列表, 扫描数量)。"""
    problems: list[str] = []
    scanned_files: list[str] = []
    cargo_path = root / CARGO_TOML
    if not cargo_path.is_file():
        problems.append(f"{CARGO_TOML}: 文件缺失")
    else:
        scanned_files.append(CARGO_TOML)
        problems.extend(check_cargo_features(cargo_path.read_text(encoding="utf-8")))
    for pattern in SCAN_PATTERNS:
        for path in sorted(root.glob(pattern)):
            if not path.is_file():
                continue
            rel = path.relative_to(root).as_posix()
            if rel in scanned_files:
                continue
            scanned_files.append(rel)
            try:
                text = path.read_text(encoding="utf-8")
            except OSError as exc:
                problems.append(f"{rel}: 无法读取：{exc}")
                continue
            problems.extend(scan_text(rel, text))
    return problems, scanned_files, len(scanned_files)


def self_test() -> int:
    cases: list[tuple[str, bool]] = []

    def expect(name: str, ok: bool) -> None:
        cases.append((name, ok))

    good_cargo = """[features]
default = []
devtools = []
"""
    driver_defined = good_cargo + DRIVER_FEATURE + ' = ["gpui-kit/driver"]\n'
    bad_default = """[features]
default = ["gpui-driver"]
devtools = []
"""
    bad_devtools_default = """[features]
default = ["devtools"]
"""
    bad_transitive = """[features]
default = ["bundle"]
bundle = ["gpui-driver"]
""" + DRIVER_FEATURE + ' = ["gpui-kit/driver"]\n'
    expect("默认特性为空放行", not check_cargo_features(good_cargo))
    expect("非默认登记 gpui-driver 定义放行", not check_cargo_features(driver_defined))
    expect("default 启用 gpui-driver 被拦截", bool(check_cargo_features(bad_default)))
    expect("default 启用 devtools 被拦截", bool(check_cargo_features(bad_devtools_default)))
    expect("default 经传递依赖启用 gpui-driver 被拦截", bool(check_cargo_features(bad_transitive)))

    good_release = """jobs:
  build:
    steps:
      - run: cargo build --profile dist --locked -p fullfold-app
      - run: cargo test --workspace --locked
"""
    missing_locked = "      - run: cargo build --profile dist -p fullfold-app\n"
    all_features = "      - run: cargo build --profile dist --locked --all-features\n"
    features_driver = "      - run: cargo build --locked --features " + DRIVER_FEATURE + "\n"
    commented = "      # 历史命令：cargo build --all-features --features " + DRIVER_FEATURE + "\n"
    expect("带 --locked 的发布命令放行", not scan_text(".github/workflows/release.yml", good_release))
    expect("缺少 --locked 被拦截", bool(scan_text(".github/workflows/release.yml", missing_locked)))
    expect("--all-features 被拦截", bool(scan_text(".github/workflows/release.yml", all_features)))
    expect("--features 启用 gpui-driver 被拦截", bool(scan_text(".github/workflows/release.yml", features_driver)))
    expect("注释里的历史命令不误报", not scan_text(".github/workflows/release.yml", commented))
    expect(
        "打包脚本启用 --features 被拦截",
        bool(scan_text("scripts/package_release.sh", "cargo build --locked --features " + DRIVER_FEATURE + "\n")),
    )
    expect(
        "check.py 里的 --all-features 被拦截",
        bool(scan_text("scripts/check.py", 'cmd = ["cargo", "check", "' + ALL_FEATURES_FLAG + '"]\n')),
    )
    expect(
        "两行续行的 cargo 命令缺少 --locked 被拦截",
        bool(scan_text("scripts/package_release.sh", "cargo build --profile dist \\\n  -p fullfold-app\n")),
    )
    expect(
        "cargo -F 短参数空格形式被拦截",
        bool(scan_text(
            ".github/workflows/release.yml",
            "      - run: cargo build --profile dist --locked -F devtools\n",
        )),
    )
    expect(
        "cargo -F 短参数贴连形式被拦截",
        bool(scan_text(
            "scripts/package_release.sh",
            "cargo build --profile dist --locked -Fdevtools\n",
        )),
    )
    expect(
        "cargo -F= 短参数形式被拦截",
        bool(scan_text(
            "scripts/package_release.sh",
            "cargo build --profile dist --locked -F=devtools\n",
        )),
    )
    expect(
        "续行里的 cargo -F 短参数被拦截",
        bool(scan_text(
            "scripts/package_release.sh",
            "cargo build --profile dist --locked \\\n  -F devtools\n",
        )),
    )
    expect(
        "非 cargo 的 PowerShell -Force 不误报",
        not scan_text("scripts/package_windows.ps1", "Remove-Item -LiteralPath $p -Force\n"),
    )

    failed = [name for name, ok in cases if not ok]
    for name, ok in cases:
        print(("✓ " if ok else "✗ ") + name)
    if failed:
        print(f"\n自测失败：{len(failed)} 项未通过", file=sys.stderr)
        return 1
    print(f"\n自测通过：{len(cases)} 项发版特性白名单用例。")
    return 0


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Fullfold 发版特性白名单门禁")
    parser.add_argument("--self-test", action="store_true", help="只跑规则自测")
    args = parser.parse_args(argv)
    if args.self_test:
        return self_test()
    if not ROOT.is_dir():
        print(f"✗ 找不到仓库根目录：{ROOT}", file=sys.stderr)
        return 2
    problems, _, scanned = check_repo(ROOT)
    if problems:
        for item in problems:
            print(f"✗ {item}", file=sys.stderr)
        print(f"\n发版特性白名单未通过：{len(problems)} 项违规。", file=sys.stderr)
        return 1
    print(f"发版特性白名单通过：扫描 {scanned} 个文件，0 项违规（发布构建仅默认特性且全部 --locked）。")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
