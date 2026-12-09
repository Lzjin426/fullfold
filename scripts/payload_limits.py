#!/usr/bin/env python3
"""共享载荷限额一致性门禁（纯 Python 3 标准库，三端通用）。

本地桥的载荷限额在多个文件里各写一份，任何一处改动都必须同步全部镜像；
这个脚本把它们逐个解析出来比对，漏改一处就报红：

  - 页面批量存图上限 MAX_PAGE_IMAGES
  - 文章图片上限 MAX_ARTICLE_IMAGES
  - 文章 Markdown 上限 MAX_MARKDOWN_BYTES
  - 文章 HTML 上限 MAX_HTML_BYTES
  - JSON 请求体上限 MAX_BODY_BYTES（含测试假桥）
  - 视频上传上限 MAX_VIDEO_BODY_BYTES / MAX_VIDEO_BYTES

比的是**解析后的整数值**，所以 `64 * 1024 * 1024`、`MAX_ARTICLE_IMAGES` 这类
写法都能正确展开；改名或删除常量同样会报错，避免门禁悄悄失效。

用法：
  python3 scripts/payload_limits.py             # 检查仓库里的真实文件
  python3 scripts/payload_limits.py --self-test # 只跑解析与比对规则自测

退出码：0 一致，1 有漂移或找不到常量。
"""

from __future__ import annotations

import argparse
import re
import sys
from dataclasses import dataclass
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

BRIDGE_RS = "crates/bridge/src/lib.rs"
CORE_CAPTURE_RS = "crates/core/src/capture.rs"
PAYLOAD_TS = "extension/src/lib/payload.ts"
BRIDGE_TS = "extension/src/lib/bridge.ts"
VIDEO_TS = "extension/src/lib/video.ts"
MOCK_BRIDGE_MJS = "extension/test/mock-bridge.mjs"


@dataclass(frozen=True)
class Location:
    path: str
    const: str


@dataclass(frozen=True)
class Group:
    label: str
    locations: tuple[Location, ...]


GROUPS: tuple[Group, ...] = (
    Group(
        "页面批量存图张数（MAX_PAGE_IMAGES）",
        (
            Location(BRIDGE_RS, "MAX_PAGE_IMAGES"),
            Location(CORE_CAPTURE_RS, "MAX_PAGE_IMAGES"),
            Location(PAYLOAD_TS, "MAX_PAGE_IMAGES"),
        ),
    ),
    Group(
        "文章图片张数（MAX_ARTICLE_IMAGES）",
        (
            Location(BRIDGE_RS, "MAX_ARTICLE_IMAGES"),
            Location(CORE_CAPTURE_RS, "MAX_ARTICLE_IMAGES"),
            Location(PAYLOAD_TS, "MAX_ARTICLE_IMAGES"),
        ),
    ),
    Group(
        "文章 Markdown 字节上限（MAX_MARKDOWN_BYTES）",
        (
            Location(BRIDGE_RS, "MAX_MARKDOWN_BYTES"),
            Location(CORE_CAPTURE_RS, "MAX_MARKDOWN_BYTES"),
            Location(PAYLOAD_TS, "MAX_MARKDOWN_BYTES"),
        ),
    ),
    Group(
        "文章 HTML 字节上限（MAX_HTML_BYTES）",
        (
            Location(BRIDGE_RS, "MAX_HTML_BYTES"),
            Location(CORE_CAPTURE_RS, "MAX_HTML_BYTES"),
            Location(PAYLOAD_TS, "MAX_HTML_BYTES"),
        ),
    ),
    Group(
        "JSON 请求体上限（MAX_BODY_BYTES，含测试假桥）",
        (
            Location(BRIDGE_RS, "MAX_BODY_BYTES"),
            Location(PAYLOAD_TS, "MAX_BODY_BYTES"),
            Location(BRIDGE_TS, "MAX_BODY_BYTES"),
            Location(MOCK_BRIDGE_MJS, "MAX_BODY_BYTES"),
        ),
    ),
    Group(
        "视频上传上限（真桥 MAX_VIDEO_BODY_BYTES / 扩展 MAX_VIDEO_BYTES / 假桥）",
        (
            Location(BRIDGE_RS, "MAX_VIDEO_BODY_BYTES"),
            Location(VIDEO_TS, "MAX_VIDEO_BYTES"),
            Location(MOCK_BRIDGE_MJS, "MAX_VIDEO_BODY_BYTES"),
        ),
    ),
)

RUST_CONST_RE = re.compile(
    r"^\s*(?:pub(?:\s*\([^)]*\))?\s+)?const\s+([A-Z][A-Z0-9_]*)\s*:\s*(?:usize|u64|u32)\s*=\s*([^;]+);",
    re.MULTILINE,
)
TS_CONST_RE = re.compile(
    r"^\s*(?:export\s+)?const\s+([A-Z][A-Z0-9_]*)\s*(?::\s*number\s*)?=\s*([^;]+);",
    re.MULTILINE,
)
TOKEN_RE = re.compile(r"\s*(?:(\d[\d_]*)|([A-Za-z_][A-Za-z0-9_]*)|([()*]))")


class LimitError(Exception):
    """某个常量缺失、表达式不支持或比较不一致。"""


def parse_consts(path: str, text: str) -> dict[str, str]:
    pattern = RUST_CONST_RE if path.endswith(".rs") else TS_CONST_RE
    return {name: expr.strip() for name, expr in pattern.findall(text)}


def evaluate(expr: str, consts: dict[str, str], path: str, stack: tuple[str, ...] = ()) -> int:
    """展开整数常量表达式（只允许数字、标识符、*、括号与 +）。

    支持跨常量引用（如 `MAX_IMAGES = MAX_ARTICLE_IMAGES`），并用 stack 防止循环引用。
    """
    tokens: list[str] = []
    pos = 0
    while pos < len(expr):
        match = TOKEN_RE.match(expr, pos)
        if not match:
            if expr[pos:].strip() == "":
                break
            raise LimitError(f"{path} 的限额表达式无法解析：{expr!r}")
        number, name, symbol = match.groups()
        if number is not None:
            tokens.append(str(int(number.replace("_", ""))))
        elif name is not None:
            if name not in consts:
                raise LimitError(f"{path} 的限额表达式引用了未定义常量 {name}")
            if name in stack:
                raise LimitError(f"{path} 的限额常量存在循环引用：{' -> '.join(stack + (name,))}")
            tokens.append(str(evaluate(consts[name], consts, path, stack + (name,))))
        else:
            tokens.append(symbol)
        pos = match.end()

    allowed = set("0123456789()*+ ")
    if any(ch not in allowed for token in tokens for ch in token):
        raise LimitError(f"{path} 的限额表达式包含不支持的记号：{expr!r}")
    try:
        # 只由数字、括号、* 与 + 组成，且 token 已按整数校验，可安全求值。
        value = eval("".join(tokens), {"__builtins__": {}}, {})
    except Exception as error:  # noqa: BLE001 - 统一转成门禁错误
        raise LimitError(f"{path} 的限额表达式无法求值：{expr!r}（{error}）") from error
    if not isinstance(value, int):
        raise LimitError(f"{path} 的限额表达式不是整数：{expr!r}")
    return value


def check(files: dict[str, str], verbose: bool = True) -> list[str]:
    parsed = {path: parse_consts(path, text) for path, text in files.items()}
    problems: list[str] = []
    if verbose:
        print("载荷限额一致性检查（改一处必须同步全部镜像）")
    for group in GROUPS:
        resolved: list[tuple[Location, int | None]] = []
        for location in group.locations:
            consts = parsed[location.path]
            if location.const not in consts:
                problems.append(
                    f"{group.label}：在 {location.path} 找不到常量 {location.const}；"
                    "改名或删除时必须同步本门禁与全部镜像。"
                )
                resolved.append((location, None))
                continue
            try:
                value = evaluate(consts[location.const], consts, location.path)
            except LimitError as error:
                problems.append(f"{group.label}：{error}")
                resolved.append((location, None))
                continue
            resolved.append((location, value))
        values = {value for _, value in resolved if value is not None}
        all_found = all(value is not None for _, value in resolved)
        if all_found and len(values) == 1:
            value = next(iter(values))
            if verbose:
                mirrors = "、".join(location.path for location in group.locations)
                print(f"  ✓ {group.label} = {value}  [{mirrors}]")
            continue
        if not all_found:
            # 缺失或解析失败已经在上面逐条记录，这里不再重复报“不一致”。
            continue
        problems.append(
            f"{group.label} 不一致：\n"
            + "\n".join(f"    {location.path} = {value}" for location, value in resolved)
            + "\n  修改限额时必须同步以上全部位置；本地桥约定见 AGENTS.md。"
        )
    return problems


def read_real_files() -> dict[str, str]:
    files: dict[str, str] = {}
    for path in {location.path for group in GROUPS for location in group.locations}:
        full = ROOT / path
        if not full.is_file():
            raise LimitError(f"找不到文件：{path}")
        files[path] = full.read_text(encoding="utf-8")
    return files


def self_test() -> int:
    """用合成内容验证解析、别名展开与漂移检测，不读真实文件。"""

    def rust(*extra: str) -> str:
        return (
            "pub const MAX_PAGE_IMAGES: usize = 50;\n"
            "pub const MAX_ARTICLE_IMAGES: usize = 200;\n"
            "pub const MAX_MARKDOWN_BYTES: usize = 1024 * 1024;\n"
            "pub const MAX_HTML_BYTES: usize = 16 * 1024 * 1024;\n"
            "pub const MAX_BODY_BYTES: usize = 64 * 1024 * 1024;\n"
            "pub const MAX_VIDEO_BODY_BYTES: u64 = 1024 * 1024 * 1024;\n"
            + "\n".join(extra)
        )

    def core_rust(*extra: str) -> str:
        return (
            "pub(crate) const MAX_PAGE_IMAGES: usize = 50;\n"
            "pub(crate) const MAX_ARTICLE_IMAGES: usize = 200;\n"
            "pub(crate) const MAX_MARKDOWN_BYTES: usize = 1024 * 1024;\n"
            "pub(crate) const MAX_HTML_BYTES: usize = 16 * 1024 * 1024;\n"
            + "\n".join(extra)
        )

    def ts(*extra: str) -> str:
        return (
            "export const MAX_PAGE_IMAGES = 50;\n"
            "export const MAX_ARTICLE_IMAGES = 200;\n"
            "export const MAX_MARKDOWN_BYTES = 1024 * 1024;\n"
            "export const MAX_HTML_BYTES = 16 * 1024 * 1024;\n"
            "export const MAX_BODY_BYTES = 64 * 1024 * 1024;\n"
            + "\n".join(extra)
        )

    def snapshot(mock_body: str) -> dict[str, str]:
        return {
            BRIDGE_RS: rust("pub const MAX_IMAGES: usize = MAX_ARTICLE_IMAGES;"),
            CORE_CAPTURE_RS: core_rust(),
            PAYLOAD_TS: ts("export const MAX_IMAGES_PER_CAPTURE = MAX_PAGE_IMAGES;"),
            BRIDGE_TS: ts(),
            VIDEO_TS: ts("export const MAX_VIDEO_BYTES = 1024 * 1024 * 1024;"),
            MOCK_BRIDGE_MJS: (
                f"const MAX_BODY_BYTES = {mock_body};\n"
                "const MAX_VIDEO_BODY_BYTES = 1024 * 1024 * 1024;\n"
            ),
        }

    failures: list[str] = []
    aligned = check(snapshot("64 * 1024 * 1024"), verbose=False)
    if aligned:
        failures.append("对齐的合成文件不应报错，却得到：" + "; ".join(aligned))
    drifted = check(snapshot("8 * 1024 * 1024"), verbose=False)
    if not any(MOCK_BRIDGE_MJS in problem for problem in drifted):
        failures.append("假桥改成 8MB 时没有定位到 mock-bridge.mjs")
    missing = snapshot("64 * 1024 * 1024")
    missing[PAYLOAD_TS] = missing[PAYLOAD_TS].replace("export const MAX_HTML_BYTES = 16 * 1024 * 1024;", "")
    if not any("MAX_HTML_BYTES" in problem and PAYLOAD_TS in problem for problem in check(missing, verbose=False)):
        failures.append("删除常量时没有报出缺失位置")
    if failures:
        print("✗ 限额门禁自测失败：", file=sys.stderr)
        for failure in failures:
            print(f"  - {failure}", file=sys.stderr)
        return 1
    print("✅ 限额门禁自测通过")
    return 0


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Fullfold 共享载荷限额一致性门禁")
    parser.add_argument("--self-test", action="store_true", help="只跑解析与比对规则自测")
    args = parser.parse_args(argv)

    if args.self_test:
        return self_test()

    try:
        files = read_real_files()
    except (LimitError, OSError) as error:
        print(f"✗ {error}", file=sys.stderr)
        return 1
    problems = check(files)
    if problems:
        print("\n✗ 共享载荷限额不一致：", file=sys.stderr)
        for problem in problems:
            print(f"  - {problem}", file=sys.stderr)
        return 1
    print(f"✅ {len(GROUPS)} 组限额全部一致")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
