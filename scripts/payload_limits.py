#!/usr/bin/env python3
"""共享载荷限额与跨端桥接契约一致性门禁（纯 Python 3 标准库，三端通用）。

本地桥的载荷限额、视频协议限额、端口段与协议版本在 Rust 与扩展 TS/JS 多处镜像，
任何一处改动都必须同步全部镜像；本脚本逐项解析比对，漏改一处即报红：

  一、5 组共享载荷限额（原有门禁，严格保持不变）：
    - 页面批量存图上限 MAX_PAGE_IMAGES
    - 文章图片上限 MAX_ARTICLE_IMAGES
    - 文章 Markdown 上限 MAX_MARKDOWN_BYTES
    - 文章 HTML 上限 MAX_HTML_BYTES
    - JSON 请求体上限 MAX_BODY_BYTES（含测试假桥）

  二、跨端桥接与协议契约：
    - 视频元数据上限 MAX_VIDEO_BYTES（真桥 / 扩展 / 假桥）
    - 一次性 Cookie header 上限 MAX_COOKIE_HEADER_BYTES（真桥 / 扩展）
    - 站点图标字节上限 MAX_SITE_ICON_BYTES / SITE_ICON_MAX_BYTES（核心库 / 扩展）
    - 内联 data URL 图片张数上限 MAX_INLINE_DATA_IMAGES / MAX_DATA_URL_IMAGES（核心库 / 扩展）
    - 正式版端口段 47800–47809（真桥 / 核心库 edition / 扩展 / 假桥）
    - 开发版端口段 47810–47819（真桥 / 核心库 edition / 扩展，且与正式版互不相交）
    - 桥协议版本 PROTOCOL_VERSION（真桥 / 假桥）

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
BRIDGE_VIDEO_RS = "crates/bridge/src/video.rs"
CORE_CAPTURE_RS = "crates/core/src/capture.rs"
CORE_EDITION_RS = "crates/core/src/config/edition.rs"
PAYLOAD_TS = "extension/src/lib/payload.ts"
BRIDGE_TS = "extension/src/lib/bridge.ts"
VIDEO_TS = "extension/src/lib/video.ts"
SAVE_TASKS_TS = "extension/src/lib/saveTasks.ts"
SITE_ICON_TS = "extension/src/lib/siteIcon.ts"
AUTHOR_AVATAR_TS = "extension/src/lib/authorAvatar.ts"
ARTICLE_TS = "extension/src/lib/article.ts"
MOCK_BRIDGE_MJS = "extension/test/mock-bridge.mjs"


@dataclass(frozen=True)
class Location:
    path: str
    const: str


@dataclass(frozen=True)
class Group:
    label: str
    locations: tuple[Location, ...]


# 原有 5 组共享载荷限额（保持语义与结构不变）
GROUPS: tuple[Group, ...] = (
    Group(
        "视频会话有效期（SESSION_TTL_SECONDS）",
        (Location(BRIDGE_VIDEO_RS, "SESSION_TTL_SECONDS"), Location(SAVE_TASKS_TS, "SESSION_TTL_SECONDS")),
    ),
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
)

# 新增跨端视频与采集协议整数契约组
CONTRACT_GROUPS: tuple[Group, ...] = (
    Group(
        "视频元数据请求体上限（MAX_VIDEO_BYTES）",
        (
            Location(BRIDGE_VIDEO_RS, "MAX_VIDEO_BYTES"),
            Location(VIDEO_TS, "MAX_VIDEO_BYTES"),
            Location(MOCK_BRIDGE_MJS, "MAX_VIDEO_BYTES"),
        ),
    ),
    Group(
        "一次性 Cookie header 上限（MAX_COOKIE_HEADER_BYTES）",
        (
            Location(BRIDGE_VIDEO_RS, "MAX_COOKIE_HEADER_BYTES"),
            Location(VIDEO_TS, "MAX_COOKIE_HEADER_BYTES"),
        ),
    ),
    Group(
        "站点图标字节上限（MAX_SITE_ICON_BYTES / SITE_ICON_MAX_BYTES）",
        (
            Location(CORE_CAPTURE_RS, "MAX_SITE_ICON_BYTES"),
            Location(SITE_ICON_TS, "SITE_ICON_MAX_BYTES"),
        ),
    ),
    Group(
        "作者头像字节上限（MAX_AUTHOR_AVATAR_BYTES / AUTHOR_AVATAR_MAX_BYTES）",
        (
            Location(CORE_CAPTURE_RS, "MAX_AUTHOR_AVATAR_BYTES"),
            Location(AUTHOR_AVATAR_TS, "AUTHOR_AVATAR_MAX_BYTES"),
        ),
    ),
    Group(
        "引用头像张数上限（MAX_QUOTE_AVATARS）",
        (
            Location(CORE_CAPTURE_RS, "MAX_QUOTE_AVATARS"),
            Location(AUTHOR_AVATAR_TS, "MAX_QUOTE_AVATARS"),
        ),
    ),
    Group(
        "内联 data URL 图片张数上限（MAX_INLINE_DATA_IMAGES / MAX_DATA_URL_IMAGES）",
        (
            Location(CORE_CAPTURE_RS, "MAX_INLINE_DATA_IMAGES"),
            Location(ARTICLE_TS, "MAX_DATA_URL_IMAGES"),
        ),
    ),
    Group(
        "模板单段文本上限（MAX_TEMPLATE_TEXT_CHARS / MAX_TEMPLATE_TEXT）",
        (
            Location("crates/core/src/template.rs", "MAX_TEMPLATE_TEXT_CHARS"),
            Location("extension/src/lib/templates/types.ts", "MAX_TEMPLATE_TEXT"),
        ),
    ),
    Group(
        "模板图片张数上限（MAX_TEMPLATE_IMAGES）",
        (
            Location("crates/core/src/template.rs", "MAX_TEMPLATE_IMAGES"),
            Location("extension/src/lib/templates/types.ts", "MAX_TEMPLATE_IMAGES"),
        ),
    ),
    Group(
        "模板价格条件上限（MAX_TEMPLATE_PRICE_CONDITIONS）",
        (
            Location("crates/core/src/template.rs", "MAX_TEMPLATE_PRICE_CONDITIONS"),
            Location("extension/src/lib/templates/types.ts", "MAX_TEMPLATE_PRICE_CONDITIONS"),
        ),
    ),
    Group(
        "模板表格行数上限（MAX_TEMPLATE_TABLE_ROWS / MAX_TABLE_ROWS）",
        (
            Location("crates/core/src/template.rs", "MAX_TEMPLATE_TABLE_ROWS"),
            Location("extension/src/lib/templates/types.ts", "MAX_TABLE_ROWS"),
        ),
    ),
    Group(
        "模板表格列数上限（MAX_TEMPLATE_TABLE_COLUMNS / MAX_TABLE_COLUMNS）",
        (
            Location("crates/core/src/template.rs", "MAX_TEMPLATE_TABLE_COLUMNS"),
            Location("extension/src/lib/templates/types.ts", "MAX_TABLE_COLUMNS"),
        ),
    ),
    Group(
        "模板表头单元格上限（MAX_TEMPLATE_HEADER_CELLS / MAX_TABLE_HEADER_CELLS）",
        (
            Location("crates/core/src/template.rs", "MAX_TEMPLATE_HEADER_CELLS"),
            Location("extension/src/lib/templates/types.ts", "MAX_TABLE_HEADER_CELLS"),
        ),
    ),
    Group(
        "模板表头行数上限（MAX_TEMPLATE_HEADER_ROWS / MAX_TABLE_HEADER_ROWS）",
        (
            Location("crates/core/src/template.rs", "MAX_TEMPLATE_HEADER_ROWS"),
            Location("extension/src/lib/templates/types.ts", "MAX_TABLE_HEADER_ROWS"),
        ),
    ),
    Group(
        "模板选型型号上限（MAX_TEMPLATE_SELECTION_MODELS / MAX_SELECTION_MODELS）",
        (
            Location("crates/core/src/template.rs", "MAX_TEMPLATE_SELECTION_MODELS"),
            Location("extension/src/lib/templates/types.ts", "MAX_SELECTION_MODELS"),
        ),
    ),
    Group(
        "模板选型参数行上限（MAX_TEMPLATE_SELECTION_ROWS / MAX_SELECTION_ROWS）",
        (
            Location("crates/core/src/template.rs", "MAX_TEMPLATE_SELECTION_ROWS"),
            Location("extension/src/lib/templates/types.ts", "MAX_SELECTION_ROWS"),
        ),
    ),
    Group(
        "模板款式/属性字段上限（MAX_TEMPLATE_FIELDS）",
        (
            Location("crates/core/src/template.rs", "MAX_TEMPLATE_FIELDS"),
            Location("extension/src/lib/templates/types.ts", "MAX_TEMPLATE_FIELDS"),
        ),
    ),
    Group(
        "模板选型出处上限（MAX_TEMPLATE_PROVENANCE）",
        (
            Location("crates/core/src/template.rs", "MAX_TEMPLATE_PROVENANCE"),
            Location("extension/src/lib/templates/types.ts", "MAX_TEMPLATE_PROVENANCE"),
        ),
    ),
    Group(
        "模板表格脚注上限（MAX_TEMPLATE_FOOTNOTES）",
        (
            Location("crates/core/src/template.rs", "MAX_TEMPLATE_FOOTNOTES"),
            Location("extension/src/lib/templates/types.ts", "MAX_TEMPLATE_FOOTNOTES"),
        ),
    ),
    Group(
        "模板表前后上下文块上限（MAX_TEMPLATE_CONTEXT_BLOCKS）",
        (
            Location("crates/core/src/template.rs", "MAX_TEMPLATE_CONTEXT_BLOCKS"),
            Location("extension/src/lib/templates/types.ts", "MAX_TEMPLATE_CONTEXT_BLOCKS"),
        ),
    ),
    Group(
        "实况伴生短视频字节上限（MAX_LIVE_VIDEO_BYTES）",
        (
            Location("crates/core/src/api.rs", "MAX_LIVE_VIDEO_BYTES"),
            Location("extension/src/lib/imageFetch.ts", "MAX_LIVE_VIDEO_BYTES"),
        ),
    ),
)

ALL_GROUPS: tuple[Group, ...] = GROUPS + CONTRACT_GROUPS

EXTRA_CONTRACT_FILES: tuple[str, ...] = (
    BRIDGE_RS,
    CORE_EDITION_RS,
    BRIDGE_TS,
    MOCK_BRIDGE_MJS,
)

RUST_CONST_RE = re.compile(
    r"^\s*(?:pub(?:\s*\([^)]*\))?\s+)?const\s+([A-Z][A-Z0-9_]*)\s*:\s*(?:usize|u64|u32|u16)\s*=\s*([^;]+);",
    re.MULTILINE,
)
TS_CONST_RE = re.compile(
    r"^\s*(?:export\s+)?const\s+([A-Z][A-Z0-9_]*)\s*(?::\s*number\s*)?=\s*([^;]+);",
    re.MULTILINE,
)
TS_PORT_ARRAY_FROM_RE = re.compile(
    r"export\s+const\s+([A-Z][A-Z0-9_]*)\s*:\s*readonly\s+number\[\]\s*=\s*"
    r"Array\.from\(\s*\{\s*length\s*:\s*(\d+)\s*\}\s*,\s*\([^)]*\)\s*=>\s*(\d+)\s*\+\s*\w+\s*\)\s*;"
)
JS_PORT_LIST_RE = re.compile(
    r"const\s+DEFAULT_PORTS\s*=\s*\[([0-9,\s]+)\]\s*;"
)
JS_MOCK_PROTOCOL_RE = re.compile(
    r"const\s+protocol\s*=\s*options\.protocol\s*\?\?\s*(\d+)\s*;"
)
TOKEN_RE = re.compile(r"\s*(?:(\d[\d_]*)|([A-Za-z_][A-Za-z0-9_]*)|([()*+]))")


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


def _resolve_int(parsed: dict[str, dict[str, str]], path: str, const: str) -> tuple[int | None, str | None]:
    consts = parsed.get(path, {})
    if const not in consts:
        return None, f"在 {path} 找不到常量 {const}"
    try:
        return evaluate(consts[const], consts, path), None
    except LimitError as error:
        return None, str(error)


def _parse_ts_port_ranges(text: str) -> dict[str, tuple[int, int]]:
    ranges: dict[str, tuple[int, int]] = {}
    for name, length_s, start_s in TS_PORT_ARRAY_FROM_RE.findall(text):
        length = int(length_s)
        start = int(start_s)
        if length > 0:
            ranges[name] = (start, start + length - 1)
    return ranges


def _parse_mock_default_ports(text: str) -> tuple[int, int] | None:
    match = JS_PORT_LIST_RE.search(text)
    if not match:
        return None
    ports = [int(tok.strip()) for tok in match.group(1).split(",") if tok.strip()]
    if not ports:
        return None
    expected = list(range(ports[0], ports[0] + len(ports)))
    if ports != expected:
        return None
    return (ports[0], ports[-1])


def _parse_mock_protocol(text: str) -> int | None:
    match = JS_MOCK_PROTOCOL_RE.search(text)
    return int(match.group(1)) if match else None


def _check_bridge_contracts(
    files: dict[str, str],
    parsed: dict[str, dict[str, str]],
    verbose: bool,
) -> list[str]:
    problems: list[str] = []

    # 1. 正式版端口段
    rel_entries: list[tuple[str, tuple[int, int]]] = []
    for path, start_name, end_name in (
        (BRIDGE_RS, "PORT_RANGE_START", "PORT_RANGE_END"),
        (CORE_EDITION_RS, "RELEASE_PORT_RANGE_START", "RELEASE_PORT_RANGE_END"),
    ):
        s_val, s_err = _resolve_int(parsed, path, start_name)
        e_val, e_err = _resolve_int(parsed, path, end_name)
        if s_err or e_err:
            problems.append(f"正式版端口段：{s_err or e_err}")
        elif s_val is not None and e_val is not None:
            rel_entries.append((path, (s_val, e_val)))

    ts_ranges = _parse_ts_port_ranges(files.get(BRIDGE_TS, ""))
    if "RELEASE_BRIDGE_PORTS" not in ts_ranges:
        problems.append(f"正式版端口段：在 {BRIDGE_TS} 找不到 RELEASE_BRIDGE_PORTS 定义")
    else:
        rel_entries.append((BRIDGE_TS, ts_ranges["RELEASE_BRIDGE_PORTS"]))

    mock_ports = _parse_mock_default_ports(files.get(MOCK_BRIDGE_MJS, ""))
    if mock_ports is None:
        problems.append(f"正式版端口段：在 {MOCK_BRIDGE_MJS} 找不到连续递增的 DEFAULT_PORTS 定义")
    else:
        rel_entries.append((MOCK_BRIDGE_MJS, mock_ports))

    rel_range: tuple[int, int] | None = None
    if len(rel_entries) == 4:
        distinct = {r for _, r in rel_entries}
        if len(distinct) == 1:
            rel_range = next(iter(distinct))
            if verbose:
                mirrors = "、".join(p for p, _ in rel_entries)
                print(f"  ✓ 正式版端口段 = {rel_range[0]}–{rel_range[1]}  [{mirrors}]")
        else:
            problems.append(
                "正式版端口段不一致：\n"
                + "\n".join(f"    {p} = {r[0]}–{r[1]}" for p, r in rel_entries)
            )

    # 2. 开发版端口段
    dev_entries: list[tuple[str, tuple[int, int]]] = []
    for path, start_name, end_name in (
        (BRIDGE_RS, "DEV_PORT_RANGE_START", "DEV_PORT_RANGE_END"),
        (CORE_EDITION_RS, "DEV_PORT_RANGE_START", "DEV_PORT_RANGE_END"),
    ):
        s_val, s_err = _resolve_int(parsed, path, start_name)
        e_val, e_err = _resolve_int(parsed, path, end_name)
        if s_err or e_err:
            problems.append(f"开发版端口段：{s_err or e_err}")
        elif s_val is not None and e_val is not None:
            dev_entries.append((path, (s_val, e_val)))

    if "DEV_BRIDGE_PORTS" not in ts_ranges:
        problems.append(f"开发版端口段：在 {BRIDGE_TS} 找不到 DEV_BRIDGE_PORTS 定义")
    else:
        dev_entries.append((BRIDGE_TS, ts_ranges["DEV_BRIDGE_PORTS"]))

    dev_range: tuple[int, int] | None = None
    if len(dev_entries) == 3:
        distinct = {r for _, r in dev_entries}
        if len(distinct) == 1:
            dev_range = next(iter(distinct))
            if verbose:
                mirrors = "、".join(p for p, _ in dev_entries)
                print(f"  ✓ 开发版端口段 = {dev_range[0]}–{dev_range[1]}  [{mirrors}]")
        else:
            problems.append(
                "开发版端口段不一致：\n"
                + "\n".join(f"    {p} = {r[0]}–{r[1]}" for p, r in dev_entries)
            )

    if rel_range is not None and dev_range is not None:
        if not (rel_range[0] <= rel_range[1] < dev_range[0] <= dev_range[1]):
            problems.append(
                f"正式版端口段（{rel_range[0]}–{rel_range[1]}）与开发版端口段（{dev_range[0]}–{dev_range[1]}）必须严格递增且互不相交"
            )

    # 3. 本地桥协议版本
    proto_rs, proto_err = _resolve_int(parsed, BRIDGE_RS, "PROTOCOL_VERSION")
    proto_mock = _parse_mock_protocol(files.get(MOCK_BRIDGE_MJS, ""))
    if proto_err:
        problems.append(f"桥协议版本（PROTOCOL_VERSION）：{proto_err}")
    elif proto_mock is None:
        problems.append(f"桥协议版本（PROTOCOL_VERSION）：在 {MOCK_BRIDGE_MJS} 找不到默认 protocol 版本")
    elif proto_rs != proto_mock:
        problems.append(
            f"桥协议版本（PROTOCOL_VERSION）不一致：\n"
            f"    {BRIDGE_RS} = {proto_rs}\n"
            f"    {MOCK_BRIDGE_MJS} = {proto_mock}"
        )
    elif verbose:
        print(f"  ✓ 桥协议版本（PROTOCOL_VERSION） = {proto_rs}  [{BRIDGE_RS}、{MOCK_BRIDGE_MJS}]")

    return problems


def check(files: dict[str, str], verbose: bool = True) -> list[str]:
    parsed = {path: parse_consts(path, text) for path, text in files.items()}
    problems: list[str] = []
    if verbose:
        print("载荷限额与跨端桥接契约一致性检查（改一处必须同步全部镜像）")
    for group in ALL_GROUPS:
        resolved: list[tuple[Location, int | None]] = []
        for location in group.locations:
            consts = parsed.get(location.path, {})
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
    problems.extend(_check_bridge_contracts(files, parsed, verbose))
    return problems


def read_real_files() -> dict[str, str]:
    files: dict[str, str] = {}
    paths = {location.path for group in ALL_GROUPS for location in group.locations} | set(
        EXTRA_CONTRACT_FILES
    )
    for path in sorted(paths):
        full = ROOT / path
        if not full.is_file():
            raise LimitError(f"找不到文件：{path}")
        files[path] = full.read_text(encoding="utf-8")
    return files


def self_test() -> int:
    """用合成内容验证解析、别名展开与跨端契约漂移检测，不读真实文件。"""

    def snapshot(
        mock_body: str = "64 * 1024 * 1024",
        mock_video: str = "16 * 1024",
        mock_protocol: int = 4,
        ts_dev_start: int = 47810,
    ) -> dict[str, str]:
        return {
            BRIDGE_RS: (
                "pub const PROTOCOL_VERSION: u32 = 4;\n"
                "pub const PORT_RANGE_START: u16 = 47800;\n"
                "pub const PORT_RANGE_END: u16 = 47809;\n"
                "pub const DEV_PORT_RANGE_START: u16 = 47810;\n"
                "pub const DEV_PORT_RANGE_END: u16 = 47819;\n"
                "pub const MAX_PAGE_IMAGES: usize = 50;\n"
                "pub const MAX_ARTICLE_IMAGES: usize = 500;\n"
                "pub const MAX_IMAGES: usize = MAX_ARTICLE_IMAGES;\n"
                "pub const MAX_MARKDOWN_BYTES: usize = 1024 * 1024;\n"
                "pub const MAX_HTML_BYTES: usize = 16 * 1024 * 1024;\n"
                "pub const MAX_BODY_BYTES: usize = 64 * 1024 * 1024;\n"
            ),
            BRIDGE_VIDEO_RS: (
                "const SESSION_TTL_SECONDS: u64 = 30 * 60;\n"
                "pub const MAX_VIDEO_BYTES: usize = 16 * 1024;\n"
                "const MAX_COOKIE_HEADER_BYTES: usize = 8 * 1024;\n"
            ),
            CORE_CAPTURE_RS: (
                "pub(crate) const MAX_PAGE_IMAGES: usize = 50;\n"
                "pub(crate) const MAX_ARTICLE_IMAGES: usize = 500;\n"
                "pub(crate) const MAX_MARKDOWN_BYTES: usize = 1024 * 1024;\n"
                "pub(crate) const MAX_HTML_BYTES: usize = 16 * 1024 * 1024;\n"
                "pub(crate) const MAX_SITE_ICON_BYTES: usize = 256 * 1024;\n"
                "pub(crate) const MAX_AUTHOR_AVATAR_BYTES: usize = 256 * 1024;\n"
                "pub(crate) const MAX_INLINE_DATA_IMAGES: usize = 20;\n"
            ),
            "crates/core/src/api.rs": "pub const MAX_LIVE_VIDEO_BYTES: u64 = 24 * 1024 * 1024;\n",
            CORE_EDITION_RS: (
                "pub const RELEASE_PORT_RANGE_START: u16 = 47800;\n"
                "pub const RELEASE_PORT_RANGE_END: u16 = 47809;\n"
                "pub const DEV_PORT_RANGE_START: u16 = 47810;\n"
                "pub const DEV_PORT_RANGE_END: u16 = 47819;\n"
            ),
            PAYLOAD_TS: (
                "export const MAX_PAGE_IMAGES = 50;\n"
                "export const MAX_ARTICLE_IMAGES = 500;\n"
                "export const MAX_IMAGES_PER_CAPTURE = MAX_PAGE_IMAGES;\n"
                "export const MAX_MARKDOWN_BYTES = 1024 * 1024;\n"
                "export const MAX_HTML_BYTES = 16 * 1024 * 1024;\n"
                "export const MAX_BODY_BYTES = 64 * 1024 * 1024;\n"
            ),
            BRIDGE_TS: (
                "export const RELEASE_BRIDGE_PORTS: readonly number[] = Array.from({ length: 10 }, (_, i) => 47800 + i);\n"
                f"export const DEV_BRIDGE_PORTS: readonly number[] = Array.from({{ length: 10 }}, (_, i) => {ts_dev_start} + i);\n"
                "const MAX_BODY_BYTES = 64 * 1024 * 1024;\n"
            ),
            VIDEO_TS: (
                "export const MAX_VIDEO_BYTES = 16 * 1024;\n"
                "export const MAX_COOKIE_HEADER_BYTES = 8 * 1024;\n"
            ),
            SAVE_TASKS_TS: "const SESSION_TTL_SECONDS = 30 * 60;\n",
            SITE_ICON_TS: "export const SITE_ICON_MAX_BYTES = 256 * 1024;\n",
            AUTHOR_AVATAR_TS: "export const AUTHOR_AVATAR_MAX_BYTES = 256 * 1024;\n",
            ARTICLE_TS: "const MAX_DATA_URL_IMAGES = 20;\n",
            "crates/core/src/template.rs": (
                "pub const MAX_TEMPLATE_TEXT_CHARS: usize = 4000;\n"
                "pub const MAX_TEMPLATE_IMAGES: usize = 16;\n"
                "pub const MAX_TEMPLATE_PRICE_CONDITIONS: usize = 8;\n"
                "pub const MAX_TEMPLATE_FIELDS: usize = 64;\n"
                "pub const MAX_TEMPLATE_SELECTION_MODELS: usize = 500;\n"
                "pub const MAX_TEMPLATE_SELECTION_ROWS: usize = 300;\n"
                "pub const MAX_TEMPLATE_PROVENANCE: usize = 12;\n"
                "pub const MAX_TEMPLATE_TABLE_COLUMNS: u32 = 64;\n"
                "pub const MAX_TEMPLATE_TABLE_ROWS: usize = 1000;\n"
                "pub const MAX_TEMPLATE_HEADER_CELLS: usize = 1024;\n"
                "pub const MAX_TEMPLATE_HEADER_ROWS: u32 = 32;\n"
                "pub const MAX_TEMPLATE_FOOTNOTES: usize = 20;\n"
                "pub const MAX_TEMPLATE_CONTEXT_BLOCKS: usize = 12;\n"
            ),
            "extension/src/lib/templates/types.ts": (
                "export const MAX_TEMPLATE_TEXT = 4000;\n"
                "export const MAX_TEMPLATE_IMAGES = 16;\n"
                "export const MAX_TEMPLATE_PRICE_CONDITIONS = 8;\n"
                "export const MAX_TEMPLATE_FIELDS = 64;\n"
                "export const MAX_SELECTION_MODELS = 500;\n"
                "export const MAX_SELECTION_ROWS = 300;\n"
                "export const MAX_TEMPLATE_PROVENANCE = 12;\n"
                "export const MAX_TABLE_COLUMNS = 64;\n"
                "export const MAX_TABLE_ROWS = 1000;\n"
                "export const MAX_TABLE_HEADER_CELLS = 1024;\n"
                "export const MAX_TABLE_HEADER_ROWS = 32;\n"
                "export const MAX_TEMPLATE_FOOTNOTES = 20;\n"
                "export const MAX_TEMPLATE_CONTEXT_BLOCKS = 12;\n"
            ),
            "extension/src/lib/imageFetch.ts": "export const MAX_LIVE_VIDEO_BYTES = 24 * 1024 * 1024;\n",
            MOCK_BRIDGE_MJS: (
                "const DEFAULT_PORTS = [47800, 47801, 47802, 47803, 47804, 47805, 47806, 47807, 47808, 47809];\n"
                f"const MAX_BODY_BYTES = {mock_body};\n"
                f"const MAX_VIDEO_BYTES = {mock_video};\n"
                f"const protocol = options.protocol ?? {mock_protocol};\n"
            ),
        }

    failures: list[str] = []
    aligned = check(snapshot(), verbose=False)
    if aligned:
        failures.append("对齐的合成文件不应报错，却得到：" + "; ".join(aligned))

    drifted = check(snapshot(mock_body="8 * 1024 * 1024"), verbose=False)
    if not any(MOCK_BRIDGE_MJS in problem for problem in drifted):
        failures.append("假桥改成 8MB 时没有定位到 mock-bridge.mjs")

    drifted_video = check(snapshot(mock_video="32 * 1024"), verbose=False)
    if not any("MAX_VIDEO_BYTES" in problem for problem in drifted_video):
        failures.append("假桥视频限额漂移时没有报 MAX_VIDEO_BYTES")

    drifted_proto = check(snapshot(mock_protocol=3), verbose=False)
    if not any("PROTOCOL_VERSION" in problem for problem in drifted_proto):
        failures.append("假桥协议版本漂移时没有报 PROTOCOL_VERSION")

    drifted_port = check(snapshot(ts_dev_start=47820), verbose=False)
    if not any("开发版端口段" in problem for problem in drifted_port):
        failures.append("扩展开发版端口段漂移时没有报错")

    drifted_template = snapshot()
    drifted_template["extension/src/lib/templates/types.ts"] = drifted_template[
        "extension/src/lib/templates/types.ts"
    ].replace("MAX_TEMPLATE_FOOTNOTES = 20", "MAX_TEMPLATE_FOOTNOTES = 21")
    if not any("MAX_TEMPLATE_FOOTNOTES" in problem for problem in check(drifted_template, verbose=False)):
        failures.append("模板脚注限额漂移时没有报 MAX_TEMPLATE_FOOTNOTES")

    missing = snapshot()
    missing[PAYLOAD_TS] = missing[PAYLOAD_TS].replace("export const MAX_HTML_BYTES = 16 * 1024 * 1024;", "")
    if not any("MAX_HTML_BYTES" in problem and PAYLOAD_TS in problem for problem in check(missing, verbose=False)):
        failures.append("删除常量时没有报出缺失位置")

    if failures:
        print("✗ 限额门禁自测失败：", file=sys.stderr)
        for failure in failures:
            print(f"  - {failure}", file=sys.stderr)
        return 1
    print("✅ 限额与跨端契约门禁自测通过")
    return 0


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Fullfold 共享载荷限额与跨端桥接契约一致性门禁")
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
        print("\n✗ 共享载荷限额或跨端桥接契约不一致：", file=sys.stderr)
        for problem in problems:
            print(f"  - {problem}", file=sys.stderr)
        return 1
    print(f"✅ {len(ALL_GROUPS)} 组限额 + 3 项桥接端口/协议契约全部一致")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
