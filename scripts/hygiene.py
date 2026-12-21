#!/usr/bin/env python3
"""Fullfold 仓库卫生门禁（纯 Python 3 标准库，Windows / macOS / Linux 通用）。

扫描 git 跟踪文件，拦截：
  1. 本机路径、个人用户名、私有临时目录习惯；
  2. API Key / Token / 私钥 / 私人协作链接；
  3. 不该进入公开仓库的内部目录与文件（含任意层级的 node_modules、.env*）；
  4. 超过 1 MB 的大文件（白名单除外）；
  5. AGENTS.md 与 CLAUDE.md 缺失或不同步；
  6. 版本号不是合法 semver，或与发布 tag 不匹配；
  7. 结构防膨胀棘轮（R1 文件行数上限 / R2 禁止裸 Command::new / R3 UI target_os 泄漏 /
     R4 内嵌 #[cfg(test)] 膨胀 / R5 重复弹窗遮罩与多平台域名表）；
  8. R6 私有视觉样式 / R7 假锚点与气泡 / R8 缓存清理 / R9 快捷键测试接线。

用法：
  python3 scripts/hygiene.py              # 扫描工作区全部跟踪文件
  python3 scripts/hygiene.py --staged     # 扫描 Git 暂存区（pre-commit / 提交前）
  python3 scripts/hygiene.py --tag v0.0.2 # 额外校验 workspace 版本 == tag
  python3 scripts/hygiene.py --self-test  # 只跑规则自测（正反用例）

`--staged` 直接读 index 里的 blob（`git cat-file --batch`），因此也能拦住
「工作区已改回干净、但暂存区仍留着违规内容」的情况，并且不会误判已 `git rm` 的删除项。

退出码：0 通过，1 有违规，2 无法读取仓库/index。
"""

from __future__ import annotations

import argparse
import functools
import hashlib
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SELF_REL = "scripts/hygiene.py"
RATCHET_REL = "scripts/hygiene_ratchet.json"
MAX_FILE_BYTES = 1024 * 1024
BIG_FILE_ALLOW = {
    "assets/icons/fullfold.icns",
    "assets/icons/fullfold-dev.icns",
}

# 允许出现在路径里的匿名占位用户名（小写比较）。
ANON_USERS = {
    "alice",
    "alice smith",
    "bob",
    "user",
    "username",
    "you",
    "x",
    "a",
    "runner",
    "example",
    "demo",
}

# 允许出现 "fullstop" 字样的文件：版权行与演示库作者名。
FULLSTOP_ALLOW = {
    "LICENSE",
    "crates/core/examples/gen_showcase_lib.rs",
}

# 飞书站点适配器与测试必须匹配平台域名；按「域名 → 文件」放行对应域名的文本，
# 其它文件出现飞书链接仍按私人协作链接拦截，其它私人域名在任何文件都不放行，
# 密钥规则在所有文件继续生效。
PRIVATE_DOMAIN_ALLOW: dict[str, set[str]] = {
    "feishu" + ".cn": {
        "extension/src/lib/sites/feishu.ts",
        "extension/test/feishu.test.ts",
    },
}

# ---- 规则字面量全部拼接生成：本脚本自身被扫描时不会命中自己 ----
WIN_TEMP = "C:" + "\\temp"
WIN_TEMP_FWD = "C:" + "/temp"
PERSONAL_DIR = "02" + "-Code"
FULLSTOP_RE = re.compile("full" + r"[\s_-]?" + "stop", re.IGNORECASE)
PRIVATE_DOMAINS = (
    "feishu" + ".cn",
    "larksuite" + ".com",
    "notion" + ".so",
)

SECRET_PATTERNS = [
    # OpenAI / Anthropic 现行密钥都保留 sk- 前缀，后面可能带 - 与 _（sk-proj-、sk-ant-api03- 等）。
    ("OpenAI/Anthropic 风格密钥", re.compile(r"\bsk-[A-Za-z0-9_-]{20,}")),
    ("GitHub Token", re.compile(r"\bgh[pousr]_[A-Za-z0-9]{20,}")),
    ("GitHub 细粒度 Token", re.compile(r"github_pat_[A-Za-z0-9_]{20,}")),
    ("GitLab Token", re.compile(r"glpat-[A-Za-z0-9_-]{20,}")),
    ("AWS Access Key", re.compile(r"AKIA[0-9A-Z]{16}")),
    ("Google API Key", re.compile(r"AIza[0-9A-Za-z_-]{35}")),
    ("Slack Token", re.compile(r"xox[baprs]-[A-Za-z0-9-]+")),
    ("私钥块", re.compile(r"-----BEGIN [A-Z ]*PRIVATE KEY-----")),
]

FORBIDDEN_PREFIXES = (
    "reports/",
    "docs/CONTRACT-",
    "docs/PLAN-",
    "docs/reference/",
    "docs/evidence-",
    ".fullfold/",
    ".tuxia/",
    ".worktrees/",
    ".local/",
    ".claude/",
    ".qoder/",
    ".codex/",
    ".orca/",
    ".agents/",
    ".cursor/",
    ".oil-ui/",
    ".wrangler/",
    "website/demo/",
    "extension/dist/",
    "extension/dist-dev/",
    "extension/dist-release/",
    "dist/",
    "dist-preview/",
    "dist-release.",
    "target/",
    "archive/",
    "fullfold-evidence/",
    "opti_result_",
)
# 任意层级都禁入的目录段（与 .gitignore 对齐，`extension/node_modules/...` 同样拦截）。
FORBIDDEN_SEGMENTS = {
    "node_modules",
    "__pycache__",
    ".fullfold",
    ".tuxia",
    ".worktrees",
    ".local",
    ".claude",
    ".qoder",
    ".codex",
    ".orca",
    ".agents",
    ".cursor",
    ".oil-ui",
    ".wrangler",
    "fullfold-evidence",
}
FORBIDDEN_SUFFIXES = (
    ".patch",
    ".key",
    ".pem",
    ".pdb",
    ".p12",
    ".pfx",
    ".crt",
    ".mobileprovision",
    ".log",
    ".tmp",
    ".bak",
    ".orig",
    ".pyc",
)
ENV_ALLOW = {".env.example", ".env.sample", ".env.template"}
# 唯一允许跟踪的库内元数据文件：仓库内置 100% 合成轻样本库的 library.json。
# 派生索引 / 缓存 / 锁文件 / 其它 `.fullfold/` 路径仍全部禁入。
SHARED_MOCK_META_ALLOW = {"shared-mock/.fullfold/library.json"}

SEMVER_RE = re.compile(
    r"^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)"
    r"(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$"
)

# 反引号/括号/标点包裹的匿名路径（如 `C:\Users\alice`）不应误报：这些字符不进用户名。
_USER_STOP = r"\\/\r\n\"'<>|:*?`()\[\]{};,"
WIN_USER_RE = re.compile(r"[A-Za-z]:[\\/]+Users[\\/]+([^" + _USER_STOP + r"]+)")
UNIX_USER_RE = re.compile(
    r"(?<![\w.])/(?:Users|home)/([^" + _USER_STOP + r"\s]+)"
)


class Report:
    """收集违规项，统一打印。"""

    def __init__(self) -> None:
        self.items: list[tuple[str, str]] = []

    def add(self, where: str, message: str) -> None:
        self.items.append((where, message))

    def extend(self, where: str, messages: list[str]) -> None:
        for message in messages:
            self.add(where, message)

    def dump(self, scanned: int, label: str) -> int:
        for where, message in self.items[:80]:
            print(f"✗ {where}: {message}", file=sys.stderr)
        if len(self.items) > 80:
            print(f"… 其余 {len(self.items) - 80} 项从略", file=sys.stderr)
        if self.items:
            print(
                f"\n卫生门禁未通过：{len(self.items)} 项违规（扫描 {scanned} 个{label}）。",
                file=sys.stderr,
            )
            return 1
        print(f"卫生门禁通过：扫描 {scanned} 个{label}，0 项违规。")
        return 0


# ---------------------------------------------------------------- 纯规则


def _anon_known(user: str) -> bool:
    return user.strip().strip("`'\"()[]{}<>.,;:，。；：").lower() in ANON_USERS


def check_personal_paths(text: str) -> list[str]:
    """返回该段文本里的本机路径/个人用户/私有目录问题（不含行号）。"""
    problems: list[str] = []
    for match in WIN_USER_RE.finditer(text):
        user = match.group(1)
        if not _anon_known(user):
            problems.append(f"本机 Windows 用户路径：{match.group(0)}")
    for match in UNIX_USER_RE.finditer(text):
        user = match.group(1)
        if not _anon_known(user):
            problems.append(f"本机 Unix 用户路径：{match.group(0)}")
    # 临时目录习惯与私有工作目录
    lowered = text.lower()
    for token, label in (
        (WIN_TEMP.lower(), "个人临时目录写法"),
        (WIN_TEMP_FWD.lower(), "个人临时目录写法"),
        (PERSONAL_DIR.lower(), "私有工作目录名"),
    ):
        if token in lowered:
            problems.append(f"{label}：{token}")
    return problems


def check_secrets(text: str, rel_path: str = "") -> list[str]:
    problems: list[str] = []
    for label, pattern in SECRET_PATTERNS:
        match = pattern.search(text)
        if match:
            problems.append(f"{label}：{match.group(0)[:24]}…")
    lowered = text.lower()
    for domain in PRIVATE_DOMAINS:
        if domain in lowered and rel_path not in PRIVATE_DOMAIN_ALLOW.get(domain, set()):
            problems.append(f"私人协作链接域名：{domain}")
    return problems


def check_fullstop(text: str) -> list[str]:
    match = FULLSTOP_RE.search(text)
    if match:
        return [f"个人化命名：{match.group(0)}"]
    return []


def check_forbidden_path(rel_path: str) -> list[str]:
    if rel_path in SHARED_MOCK_META_ALLOW:
        return []
    problems: list[str] = []
    for prefix in FORBIDDEN_PREFIXES:
        if rel_path.startswith(prefix):
            problems.append(f"禁入目录：{prefix}")
    segments = rel_path.split("/")
    for segment in segments[:-1]:
        if segment in FORBIDDEN_SEGMENTS:
            problems.append(f"禁入目录：{segment}/")
            break
    name = segments[-1]
    if name == ".env" or (name.startswith(".env.") and name not in ENV_ALLOW):
        problems.append(f"禁入文件：{name}")
    for suffix in FORBIDDEN_SUFFIXES:
        if rel_path.endswith(suffix):
            problems.append(f"禁入后缀：{suffix}")
    return problems


def semver_ok(version: str) -> bool:
    return bool(SEMVER_RE.match(version.strip()))


def tag_matches(version: str, tag: str) -> bool:
    return tag.startswith("v") and version.strip() == tag[1:].strip()


def same_bytes(left: bytes, right: bytes) -> bool:
    return left == right


# ---------------------------------------------------------------- GPUI 圆角门禁

ROUND_OK = "gpui-round-ok"
ROUND_EDGE_NAMES = ("header", "footer", "body", "nav_col", "right_pane", "sc_footer")
ROUND_EDGE_LOCAL_RES = tuple(
    (name, re.compile(rf"\blet\s+(?:mut\s+)?{re.escape(name)}\b"))
    for name in ROUND_EDGE_NAMES
)
TOP_CONTAINER_RE = re.compile(r"(?:div|h_flex|v_flex)\s*\(")
SELF_ASSIGN_RE = re.compile(r"\b([A-Za-z_]\w*)\s*=\s*\1\b")
LOCAL_LET_RE = re.compile(r"\blet\s+(?:mut\s+)?([A-Za-z_]\w*)\s*=")
ASSIGN_HEAD_RE = re.compile(r"\s*([A-Za-z_]\w*)\s*=(?!=)")
ROUND_METHODS = (".rounded(", ".rounded_t(", ".rounded_b(", ".rounded_l(", ".rounded_r(")


def _char_literal_end(text: str, i: int) -> int | None:
    """识别合法 Rust 字符字面量并返回结束偏移；生命周期/标签返回 None。"""
    n = len(text)
    if i + 2 >= n or text[i] != "'":
        return None
    j = i + 1
    if text[j] == "\\":
        esc = text[j + 1] if j + 1 < n else ""
        if esc == "x":
            k = j + 4
        elif esc == "u" and j + 2 < n and text[j + 2] == "{":
            close = text.find("}", j + 3)
            if close < 0:
                return None
            k = close + 1
        else:
            k = j + 2
        if k < n and text[k] == "'":
            return k + 1
        return None
    # 'c' / '中'：引号后恰好一个字符，且不是换行。
    if text[i + 2] == "'" and text[i + 1] != "\n":
        return i + 3
    return None


@functools.lru_cache(maxsize=64)
def _mask_rust_literals(text: str) -> str:
    """把注释、字符串与字符字面量替换成空格，保留生命周期与偏移（按内容缓存）。"""
    out = list(text)
    i = 0
    n = len(text)
    while i < n:
        c = text[i]
        nxt = text[i + 1] if i + 1 < n else ""
        if c == "/" and nxt == "/":
            j = text.find("\n", i)
            if j < 0:
                j = n
            for k in range(i, j):
                out[k] = " "
            i = j
            continue
        if c == "/" and nxt == "*":
            j = text.find("*/", i + 2)
            j = n if j < 0 else j + 2
            for k in range(i, j):
                if out[k] != "\n":
                    out[k] = " "
            i = j
            continue
        if c == '"':
            j = i + 1
            while j < n:
                if text[j] == "\\":
                    j += 2
                    continue
                if text[j] == '"':
                    j += 1
                    break
                j += 1
            for k in range(i, min(j, n)):
                if out[k] != "\n":
                    out[k] = " "
            i = j
            continue
        if c == "'":
            end = _char_literal_end(text, i)
            if end is not None:
                for k in range(i, end):
                    if out[k] != "\n":
                        out[k] = " "
                i = end
                continue
        i += 1
    return "".join(out)


@functools.lru_cache(maxsize=64)
def _statements(masked: str) -> tuple[tuple[int, int], ...]:
    """按括号深度 0 的 `;` 切语句；闭包内部的 `;` 不会切断外层构建链。"""
    spans: list[tuple[int, int]] = []
    start = 0
    paren = bracket = 0
    for i, c in enumerate(masked):
        if c == "(":
            paren += 1
        elif c == ")":
            paren = max(0, paren - 1)
        elif c == "[":
            bracket += 1
        elif c == "]":
            bracket = max(0, bracket - 1)
        elif c == ";" and paren == 0 and bracket == 0:
            if masked[start:i].strip():
                spans.append((start, i + 1))
            start = i + 1
    if masked[start:].strip():
        spans.append((start, len(masked)))
    return tuple(spans)


def _line_start(text: str, pos: int) -> int:
    return text.rfind("\n", 0, pos) + 1


def _indent(text: str, pos: int) -> int:
    """该行前导空白长度；pos 通常落在行首，不能只看 pos 之前的内容。"""
    start = _line_start(text, pos)
    end = text.find("\n", start)
    if end < 0:
        end = len(text)
    line = text[start:end]
    return len(line) - len(line.lstrip())


def _offsets(text: str) -> list[tuple[int, str]]:
    """按行返回 (原始偏移, 去行尾文本)，供缩进过滤使用。

    必须保留原始行长度：Windows 工作区读入的是 `\r\n`，固定 `+1` 会让
    之后每一行的偏移逐渐漂移，缩进判定读到别的行。
    """
    out: list[tuple[int, str]] = []
    pos = 0
    for raw_line in text.splitlines(keepends=True):
        out.append((pos, raw_line.rstrip("\r\n")))
        pos += len(raw_line)
    return out


def _line_of(text: str, pos: int) -> int:
    return text.count("\n", 0, pos) + 1


def _chain_text(masked: str, start: int) -> str:
    """从 `img(` / `Input::new(` 起点取到该调用链结束（同层逗号/右括号/分号）。"""
    depth = 0
    i = start
    n = len(masked)
    while i < n:
        c = masked[i]
        if c in "([{":
            depth += 1
        elif c in ")]}":
            if depth == 0:
                break
            depth -= 1
        elif c in ",;" and depth == 0:
            break
        i += 1
    return masked[start:i]


def _has_round(chain: str) -> bool:
    return any(method in chain for method in ROUND_METHODS)


def _is_rounded_media_helper(chunk: str, img_at: int) -> bool:
    """`rounded_asset_img(` 是共享媒体原语，内部已按 `inner_border_radius` 施加圆角。"""
    return chunk[:img_at].endswith("rounded_asset_")


def _chain_head(expr: str) -> str:
    """容器自身的顶层链：到第一个顶层 `.child(` / `.children(` 为止。

    闭包参数里的 `d.child(...)` 深度不为 0，不能算外层容器的子节点。
    """
    paren = bracket = brace = 0
    i = 0
    while i < len(expr):
        for token in (".child(", ".children("):
            if (
                paren == 0
                and bracket == 0
                and brace == 0
                and expr.startswith(token, i)
            ):
                return expr[:i]
        c = expr[i]
        if c == "(":
            paren += 1
        elif c == "[":
            bracket += 1
        elif c == "{":
            brace += 1
        elif c == ")":
            paren = max(0, paren - 1)
        elif c == "]":
            bracket = max(0, bracket - 1)
        elif c == "}":
            brace = max(0, brace - 1)
        i += 1
    return expr


def _receiver_before(masked: str, dot_pos: int) -> str:
    """取 `.child(` 前紧邻的接收者链（只含 `.method()`，不含更外层语句）。"""
    i = dot_pos - 1
    while i >= 0 and masked[i].isspace():
        i -= 1
    end = i + 1
    while i >= 0:
        if masked[i] == ")":
            depth = 1
            j = i - 1
            while j >= 0 and depth:
                if masked[j] == ")":
                    depth += 1
                elif masked[j] == "(":
                    depth -= 1
                j -= 1
            if depth:
                break
            k = j
            while k >= 0 and (masked[k].isalnum() or masked[k] == "_"):
                k -= 1
            if k == j:
                break
            i = k
            if i >= 0 and masked[i] == ".":
                i -= 1
                while i >= 0 and masked[i].isspace():
                    i -= 1
                continue
            break
        if masked[i].isalnum() or masked[i] in "_.":
            i -= 1
            continue
        break
    return masked[i + 1 : end]


def _input_is_direct_child(masked: str, input_pos: int) -> bool:
    """Input 是否直接挂在自定义圆角+边框壳的 `.child(...)` 上。"""
    child_at = masked.rfind(".child(", 0, input_pos)
    if child_at < 0:
        return False
    receiver = _receiver_before(masked, child_at)
    return ".rounded(" in receiver and ".border_" in receiver


def _has_marker(text: str, start: int, end: int) -> bool:
    # 允许写在语句内，也允许写在语句结束分号的同一行行尾。
    line_end = text.find("\n", max(start, end - 1))
    if line_end < 0:
        line_end = len(text)
    return ROUND_OK in text[start:line_end]


def _function_spans(masked: str, name: str) -> list[tuple[int, int]]:
    """返回 `fn <name>` 函数体（花括号内部）的起止偏移。"""
    spans: list[tuple[int, int]] = []
    for match in re.finditer(rf"\bfn\s+{re.escape(name)}\b", masked):
        brace = masked.find("{", match.end())
        if brace < 0:
            continue
        depth = 0
        for i in range(brace, len(masked)):
            if masked[i] == "{":
                depth += 1
            elif masked[i] == "}":
                depth -= 1
                if depth == 0:
                    spans.append((brace + 1, i))
                    break
    return spans


def _top_level_containers(masked: str, start: int, end: int) -> list[int]:
    """函数体顶层（括号/花括号深度 0）的 div/h_flex/v_flex 构造起点。"""
    found: list[int] = []
    paren = brace = 0
    i = start
    while i < end:
        c = masked[i]
        if c in "([{":
            if c == "{" and brace == 0 and paren == 0:
                # 顶层闭包/块不是容器，继续深入但不把内部构造当返回值。
                pass
            if c == "(":
                paren += 1
            elif c == "{":
                brace += 1
        elif c in ")]}":
            if c == ")":
                paren = max(0, paren - 1)
            elif c == "}":
                brace = max(0, brace - 1)
        elif paren == 0 and brace == 0:
            m = TOP_CONTAINER_RE.match(masked, i)
            if m:
                found.append(i)
                i = m.end()
                continue
        i += 1
    return found


def _top_chain_before_child(masked: str, start: int, end: int) -> str:
    """从构造起点取到顶层分号/闭合花括号，再截掉 child 嵌套。

    圆括号、方括号、花括号必须分别计数；`.when(ok, |d| { ... })` 或
    `colors[0]` 若只增不减，后面的 `;` 会被误认为仍在嵌套里。
    """
    paren = bracket = brace = 0
    i = start
    while i < end:
        c = masked[i]
        if c == "(":
            paren += 1
        elif c == "[":
            bracket += 1
        elif c == "{":
            brace += 1
        elif c == ")":
            paren = max(0, paren - 1)
        elif c == "]":
            bracket = max(0, bracket - 1)
        elif c == "}":
            brace = max(0, brace - 1)
            if brace == 0 and paren == 0 and bracket == 0:
                break
        elif c == ";" and paren == 0 and bracket == 0 and brace == 0:
            break
        i += 1
    return _chain_head(masked[start:i])


def _report_modal_edge(
    problems: list[tuple[int, str]], masked: str, start: int, chain: str
) -> None:
    if ".bg(" in chain and not _has_round(chain):
        problems.append(
            (
                _line_of(masked, start),
                "模态弹窗贴边块设置 .bg() 但没有 rounded_* 内圆角；"
                "应补 rounded_t/b/l/r 或删除冗余底色",
            )
        )


def check_gpui_rounding(text: str) -> list[tuple[int, str]]:
    """低误报静态检查：GPUI 圆角容器内的直角贴边元素。

    规则 1：圆角 + overflow 容器里的 `img()` 自身必须有 rounded_*；
    自定义圆角+边框输入壳里的 `Input::new()` 必须有 `.appearance(false)`。
    支持同语句、函数返回链，以及 `let mut card = ...` 后 `card = card.child(img)`
    的跨语句追加链。

    行尾/函数体内写 `// gpui-round-ok` 可豁免。
    """
    masked = _mask_rust_literals(text)
    problems: list[tuple[int, str]] = []
    vars: dict[str, tuple[bool, bool]] = {}
    for start, end in _statements(masked):
        chunk = masked[start:end]
        exempt = _has_marker(text, start, end)

        # 跟踪本地容器变量（含跨语句追加链）。
        local = LOCAL_LET_RE.search(chunk)
        assignment = None if local else ASSIGN_HEAD_RE.match(chunk)
        if local:
            head = _chain_head(chunk[local.end() :])
            vars[local.group(1)] = (".rounded" in head, ".overflow_hidden()" in head)
        elif assignment:
            var = assignment.group(1)
            rhs = chunk[assignment.end() :]
            head = _chain_head(rhs)
            old_round, old_clip = vars.get(var, (False, False))
            if rhs.lstrip().startswith(var):
                vars[var] = (
                    old_round or ".rounded" in head,
                    old_clip or ".overflow_hidden()" in head,
                )
            else:
                vars[var] = (".rounded" in head, ".overflow_hidden()" in head)

        # 同语句的圆角+overflow 容器，检查 img 自身内圆角。
        if ".overflow_hidden()" in chunk:
            pos = 0
            while True:
                img_at = chunk.find("img(", pos)
                if img_at < 0:
                    break
                if _is_rounded_media_helper(chunk, img_at):
                    pos = img_at + 4
                    continue
                chain = _chain_text(masked, start + img_at)
                if not _has_round(chain) and not exempt:
                    line_at = start + img_at
                    img_indent = _indent(masked, line_at)
                    prefix = masked[start:line_at]
                    parent_rounded = any(
                        _has_round(line) and _indent(masked, start + off) <= img_indent
                        for off, line in _offsets(prefix)
                    )
                    parent_clip = any(
                        ".overflow_hidden()" in line
                        and _indent(masked, start + off) <= img_indent
                        for off, line in _offsets(prefix)
                    )
                    if parent_rounded and parent_clip:
                        problems.append(
                            (
                                _line_of(masked, line_at),
                                "圆角+overflow 容器内的 img() 缺少 rounded_* 内圆角"
                                "（确需直角请行尾写 // gpui-round-ok）",
                            )
                        )
                pos = img_at + 4

        # 跨语句：var = var... 可能只补 overflow，也可能追加 img。
        # 追加语句可能包在 `if let ... { }` 里，不能只在语句首找赋值。
        has_child = ".child(" in chunk or ".children(" in chunk
        if vars and "=" in chunk:
            seen_vars: set[str] = set()
            for assign in SELF_ASSIGN_RE.finditer(chunk):
                var = assign.group(1)
                if var not in vars or var in seen_vars:
                    continue
                seen_vars.add(var)
                head = _chain_head(chunk[assign.end() :])
                old_round, old_clip = vars[var]
                vars[var] = (
                    old_round or ".rounded" in head,
                    old_clip or ".overflow_hidden()" in head,
                )
                rounded, clipped = vars[var]
                if exempt or not has_child or not (rounded and clipped):
                    continue
                pos = 0
                while True:
                    img_at = chunk.find("img(", pos)
                    if img_at < 0:
                        break
                    if _is_rounded_media_helper(chunk, img_at):
                        pos = img_at + 4
                        continue
                    if not _has_round(_chain_text(masked, start + img_at)):
                        problems.append(
                            (
                                _line_of(masked, start + img_at),
                                "追加到圆角+overflow 容器的 img() 缺少 rounded_* 内圆角"
                                "（确需直角请行尾写 // gpui-round-ok）",
                            )
                        )
                    pos = img_at + 4

        # 自定义圆角+边框输入壳：只认直接 child，避免卡片内排版 div 误报。
        if not exempt:
            pos = 0
            while True:
                input_at = chunk.find("Input::new(", pos)
                if input_at < 0:
                    break
                if (
                    ".appearance(false)" not in _chain_text(masked, start + input_at)
                    and _input_is_direct_child(masked, start + input_at)
                ):
                    problems.append(
                        (
                            _line_of(masked, start + input_at),
                            "自定义圆角+边框输入壳里的 Input::new() 缺少 .appearance(false)",
                        )
                    )
                pos = input_at + 10

    # 同一行可能同时被同语句/跨语句命中，按行保留首条。
    seen_lines: set[int] = set()
    unique: list[tuple[int, str]] = []
    for line, message in problems:
        if line not in seen_lines:
            seen_lines.add(line)
            unique.append((line, message))
    return unique


def check_gpui_modal_edges(text: str) -> list[tuple[int, str]]:
    """规则 2：模态弹窗贴边块只检查自身顶层链，不因子节点圆角而豁免。"""
    if "RADIUS_DIALOG" not in text:
        return []
    masked = _mask_rust_literals(text)
    fn_spans_by_name = {name: _function_spans(masked, name) for name in ROUND_EDGE_NAMES}
    problems: list[tuple[int, str]] = []
    for start, end in _statements(masked):
        if _has_marker(text, start, end):
            continue
        chunk = masked[start:end]
        for name, local_re in ROUND_EDGE_LOCAL_RES:
            local = local_re.search(chunk)
            if local:
                eq = chunk.find("=", local.end())
                if eq >= 0:
                    expr = chunk[eq + 1 :]
                    _report_modal_edge(
                        problems, masked, start + local.start(), _chain_head(expr)
                    )
            for fs, fe in fn_spans_by_name[name]:
                if start <= fs < end:
                    if _has_marker(text, fs, fe):
                        continue
                    for ctor in _top_level_containers(masked, fs, fe):
                        chain = _top_chain_before_child(masked, ctor, fe)
                        _report_modal_edge(problems, masked, ctor, chain)
    # 按行去重：同一贴边块可能被 local 与 fn 两条路径同时命中。
    seen_lines: set[int] = set()
    unique: list[tuple[int, str]] = []
    for line, message in problems:
        if line not in seen_lines:
            seen_lines.add(line)
            unique.append((line, message))
    return unique

# ---------------------------------------------------------------- 内容来源


class WorkTree:
    """工作区文件：`git ls-files` + 磁盘内容。"""

    label = "跟踪文件"

    def __init__(self) -> None:
        self.files = git_tracked_files()

    def blob(self, rel_path: str) -> bytes | None:
        path = ROOT / rel_path
        try:
            return path.read_bytes() if path.is_file() else None
        except OSError:
            return None


class Index:
    """Git 暂存区：index 里的 blob（不含已删除项），即「下一次提交会写进去的内容」。"""

    label = "暂存文件"

    def __init__(self) -> None:
        self.files, self._blobs = git_index_blobs()

    def blob(self, rel_path: str) -> bytes | None:
        return self._blobs.get(rel_path)


def git_tracked_files() -> list[str]:
    out = subprocess.run(
        ["git", "ls-files", "-z"],
        cwd=ROOT,
        capture_output=True,
        check=True,
    ).stdout
    return [item.decode("utf-8", "surrogateescape") for item in out.split(b"\0") if item]


def git_index_blobs() -> tuple[list[str], dict[str, bytes | None]]:
    """一次批量读出 index 中所有 blob 的内容。"""
    out = subprocess.run(
        ["git", "ls-files", "-s", "-z"],
        cwd=ROOT,
        capture_output=True,
        check=True,
    ).stdout
    entries: list[tuple[str, str, bool]] = []  # (path, sha, is_regular_file)
    for record in out.split(b"\0"):
        if not record:
            continue
        meta, _, raw_path = record.partition(b"\t")
        parts = meta.split(b" ")
        if len(parts) != 3:
            continue
        mode, sha = parts[0], parts[1].decode("ascii", "replace")
        regular = mode in (b"100644", b"100755")
        entries.append((raw_path.decode("utf-8", "surrogateescape"), sha, regular))

    blobs: dict[str, bytes | None] = {}
    shas = [sha for _, sha, regular in entries if regular]
    if shas:
        data = subprocess.run(
            ["git", "cat-file", "--batch"],
            cwd=ROOT,
            input=("\n".join(shas) + "\n").encode("ascii"),
            capture_output=True,
            check=True,
        ).stdout
        pos = 0
        for sha in shas:
            newline = data.index(b"\n", pos)
            header = data[pos:newline].decode("utf-8", "replace")
            pos = newline + 1
            fields = header.split()
            if len(fields) == 2 and fields[1] == "missing":
                blobs[sha] = None
                continue
            size = int(fields[2])
            blobs[sha] = data[pos : pos + size]
            pos += size + 1

    files = [path for path, _, _ in entries]
    return files, {
        path: (blobs.get(sha) if regular else None) for path, sha, regular in entries
    }


# ---------------------------------------------------------------- 仓库扫描


DRAG_OVERLAY_OK = "gpui-drag-ok"
DRAG_AREA_RE = re.compile(r"\.window_control_area\(\s*WindowControlArea::Drag\s*,?\s*\)")


def check_full_drag_overlay(text: str) -> list[tuple[int, str]]:
    """全铺 absolute 层禁止放拖窗区：会盖住同层按钮的点击。

    只看 `WindowControlArea::Drag` 所在元素的构建链；外层全铺容器里嵌
    子元素拖窗区是合法的，不能因为同语句出现 `.absolute().inset_0()` 就误报。
    """
    masked = _mask_rust_literals(text)
    problems: list[tuple[int, str]] = []
    seen: set[int] = set()
    for match in DRAG_AREA_RE.finditer(masked):
        receiver = re.sub(r"\s+", "", _receiver_before(masked, match.start()))
        inset = ".inset_0()" in receiver
        four_edges = all(
            f".{edge}_0()" in receiver for edge in ("top", "bottom", "left", "right")
        )
        if ".absolute()" not in receiver or not (inset or four_edges):
            continue
        line_no = _line_of(masked, match.start())
        if line_no in seen:
            continue
        line_start = _line_start(text, match.start())
        line_end = text.find("\n", match.start())
        line_end = len(text) if line_end < 0 else line_end
        if DRAG_OVERLAY_OK in text[line_start:line_end]:
            continue
        seen.add(line_no)
        problems.append(
            (
                line_no,
                "全铺 absolute 层不能放 WindowControlArea::Drag，"
                "会盖死按钮点击；请把拖窗区放到标题/空白子元素上",
            )
        )
    return problems

# ---------------------------------------------------------------- 结构防膨胀棘轮（R1-R5）

RAW_COMMAND_RE = re.compile(r"\bCommand\s*::\s*new\b|\bstd\s*::\s*process\s*::\s*Command\b")
UI_TARGET_OS_RE = re.compile(
    r"#\[\s*cfg\s*\([^\]]*(?:target_os|\bwindows\b)[^\]]*\)"
    r"|\bcfg!\s*\([^)]*(?:target_os|\bwindows\b)[^)]*\)"
)
CFG_TEST_RE = re.compile(r"#\[\s*cfg\s*\(\s*test\s*\)\s*\]")
MODAL_BACKDROP_RE = re.compile(r"\.absolute\(\)\s*\.inset_0\(\)\s*\.bg\(")
PLATFORM_DOMAINS = (
    "x.com",
    "twitter.com",
    "xiaohongshu.com",
    "xhslink.com",
    "bilibili.com",
    "b23.tv",
    "mp.weixin.qq.com",
    "weibo.com",
    "weibo.cn",
    "unsplash.com",
    "zhihu.com",
    "douyin.com",
    "youtube.com",
    "youtu.be",
)


def load_ratchet(source: WorkTree | Index, report: Report) -> dict:
    """从当前扫描源读取结构棘轮基线；缺失或损坏时记录门禁错误。"""
    blob = source.blob(RATCHET_REL)
    if blob is None:
        report.add(RATCHET_REL, "结构棘轮基线文件缺失")
        return {}
    try:
        data = json.loads(blob.decode("utf-8"))
    except (UnicodeDecodeError, json.JSONDecodeError) as exc:
        report.add(RATCHET_REL, f"结构棘轮基线 JSON 解析失败：{exc}")
        return {}
    if not isinstance(data, dict):
        report.add(RATCHET_REL, "结构棘轮基线顶层必须是 JSON 对象")
        return {}
    return data


def _cfg_test_spans(masked: str) -> list[tuple[int, int]]:
    """返回非重叠的 `#[cfg(test)]` 项起止字节偏移（使用已掩码文本防注释/字面量误报）。"""
    spans: list[tuple[int, int]] = []
    last_end = 0
    n = len(masked)
    for match in CFG_TEST_RE.finditer(masked):
        if match.start() < last_end:
            continue
        i = match.end()
        brace = -1
        semi = -1
        while i < n:
            if masked[i] == "{":
                brace = i
                break
            if masked[i] == ";":
                semi = i
                break
            i += 1
        if brace >= 0:
            depth = 0
            end = n
            for j in range(brace, n):
                if masked[j] == "{":
                    depth += 1
                elif masked[j] == "}":
                    depth -= 1
                    if depth == 0:
                        end = j + 1
                        break
            spans.append((match.start(), end))
            last_end = end
        elif semi >= 0:
            end = semi + 1
            spans.append((match.start(), end))
            last_end = end
    return spans


def _strip_rust_comments(text: str) -> str:
    """只剥离 Rust 注释，保留字符串字面量（供 R5 域名表识别使用）。"""
    out = list(text)
    i = 0
    n = len(text)
    while i < n:
        c = text[i]
        nxt = text[i + 1] if i + 1 < n else ""
        if c == '"':
            j = i + 1
            while j < n:
                if text[j] == "\\":
                    j += 2
                    continue
                if text[j] == '"':
                    j += 1
                    break
                j += 1
            i = j
            continue
        if c == "/" and nxt == "/":
            j = text.find("\n", i)
            j = n if j < 0 else j
            for k in range(i, j):
                out[k] = " "
            i = j
            continue
        if c == "/" and nxt == "*":
            j = text.find("*/", i + 2)
            j = n if j < 0 else j + 2
            for k in range(i, j):
                if out[k] != "\n":
                    out[k] = " "
            i = j
            continue
        i += 1
    return "".join(out)


def _strip_cfg_test_blocks(text: str) -> str:
    """把源码中全部 `#[cfg(test)]` 块置空（保留换行），只保留生产代码。"""
    masked = _mask_rust_literals(text)
    spans = _cfg_test_spans(masked)
    if not spans:
        return text
    out = list(text)
    for start, end in spans:
        for k in range(start, min(end, len(out))):
            if out[k] != "\n":
                out[k] = " "
    return "".join(out)


def check_file_line_budget(rel_path: str, text: str, ratchet: dict) -> list[str]:
    """R1：crates/app/src/**/*.rs 新文件硬上限 <= 800 行，存量只准降不准涨。"""
    if not (rel_path.startswith("crates/app/src/") and rel_path.endswith(".rs")):
        return []
    cfg = ratchet.get("file_line_budget", {})
    default_max = int(cfg.get("default_max", 800))
    overrides = cfg.get("overrides", {})
    limit = int(overrides.get(rel_path, default_max))
    lines = len(text.splitlines())
    if lines > limit:
        kind = "存量棘轮上限" if rel_path in overrides else "新文件硬上限"
        return [
            f"[R1] 文件行数超标：{lines} 行 > {kind} {limit} 行（请拆分模块，禁止继续膨胀）"
        ]
    return []


def check_raw_command_new(rel_path: str, text: str, ratchet: dict) -> list[tuple[int, str]]:
    """R2：禁止 crates/app/src/ 新增裸 Command::new / std::process::Command。"""
    if not (rel_path.startswith("crates/app/src/") and rel_path.endswith(".rs")):
        return []
    cfg = ratchet.get("raw_command_new", {})
    whitelist = set(cfg.get("whitelist", ["crates/app/src/platform/process.rs"]))
    if rel_path in whitelist:
        return []
    overrides = cfg.get("overrides", {})
    limit = int(overrides.get(rel_path, 0))
    masked = _mask_rust_literals(text)
    hits = list(RAW_COMMAND_RE.finditer(masked))
    if len(hits) > limit:
        line_no = _line_of(masked, hits[limit].start())
        return [
            (
                line_no,
                f"[R2] 禁止新增裸 Command::new / std::process::Command（当前 {len(hits)} 处 > 上限 {limit} 处；请统一走 platform::process / platform::shell）",
            )
        ]
    return []


def check_ui_target_os_leak(rel_path: str, text: str, ratchet: dict) -> list[tuple[int, str]]:
    """R3：禁止 crates/app/src/ui/ 新增 target_os / windows 平台条件判断。"""
    if not (rel_path.startswith("crates/app/src/ui/") and rel_path.endswith(".rs")):
        return []
    cfg = ratchet.get("ui_target_os_leak", {})
    overrides = cfg.get("overrides", {})
    limit = int(overrides.get(rel_path, 0))
    masked = _mask_rust_literals(text)
    hits = list(UI_TARGET_OS_RE.finditer(masked))
    if len(hits) > limit:
        line_no = _line_of(masked, hits[limit].start())
        return [
            (
                line_no,
                f"[R3] 禁止在 ui/ 新增平台条件分支 target_os/windows（当前 {len(hits)} 处 > 上限 {limit} 处；请下沉到 platform/ 或非 UI 模块）",
            )
        ]
    return []


def check_embedded_test_bloat(rel_path: str, text: str, ratchet: dict) -> list[str]:
    """R4：crates/app/src/**/*.rs 内嵌 #[cfg(test)] 块新文件 <= 200 行，存量只准降不准涨。"""
    if not (rel_path.startswith("crates/app/src/") and rel_path.endswith(".rs")):
        return []
    cfg = ratchet.get("embedded_test_bloat", {})
    default_max = int(cfg.get("default_max", 200))
    overrides = cfg.get("overrides", {})
    limit = int(overrides.get(rel_path, default_max))
    masked = _mask_rust_literals(text)
    total_lines = 0
    for start, end in _cfg_test_spans(masked):
        start_line = _line_of(masked, start)
        end_line = _line_of(masked, max(start, end - 1))
        total_lines += end_line - start_line + 1
    if total_lines > limit:
        kind = "存量棘轮上限" if rel_path in overrides else "新文件硬上限"
        return [
            f"[R4] 内嵌 #[cfg(test)] 块行数超标：{total_lines} 行 > {kind} {limit} 行（重型测试请迁到 crates/app/tests/）"
        ]
    return []


def check_duplicated_patterns(rel_path: str, text: str, ratchet: dict) -> list[str]:
    """R5：拦截新增重复全屏弹窗遮罩与 app/src 内重复多平台域名表。"""
    if not (rel_path.startswith("crates/app/src/") and rel_path.endswith(".rs")):
        return []
    problems: list[str] = []
    cfg = ratchet.get("duplicated_patterns", {})

    # R5a：重复全屏弹窗遮罩（.absolute().inset_0().bg(...)）
    backdrop_cfg = cfg.get("modal_backdrop", {})
    backdrop_limit = int(backdrop_cfg.get("overrides", {}).get(rel_path, 0))
    masked = _mask_rust_literals(text)
    backdrop_hits = list(MODAL_BACKDROP_RE.finditer(masked))
    if rel_path != "crates/app/src/ui/shared/modal_shell.rs" and len(backdrop_hits) > backdrop_limit:
        problems.append(
            f"[R5] 禁止新增重复全屏弹窗遮罩 .absolute().inset_0().bg(...)（当前 {len(backdrop_hits)} 处 > 上限 {backdrop_limit} 处）"
        )

    # R5b：重复多平台域名表（非测试代码中命中 >= N 个不同平台域名）
    domain_cfg = cfg.get("platform_domain_table", {})
    min_domains = int(domain_cfg.get("min_distinct_domains", 3))
    domain_limit = int(domain_cfg.get("overrides", {}).get(rel_path, 0))
    prod_code = _strip_rust_comments(_strip_cfg_test_blocks(text))
    matched_domains = [
        d
        for d in PLATFORM_DOMAINS
        if f'"{d}"' in prod_code or f".{d}" in prod_code or f"/{d}" in prod_code
    ]
    has_table = 1 if len(matched_domains) >= min_domains else 0
    if has_table > domain_limit:
        sample = ", ".join(matched_domains[:5])
        problems.append(
            f"[R5] 禁止在 app/src 新增重复多平台域名表（命中 {len(matched_domains)} 个域名：{sample}；请复用单一真相源）"
        )

    return problems


# 仅保留 9a7b6176 的公开试玩快照。清单自身也锁定，禁止自动纳入本地构建产物。
SITE_MANIFEST = "release/website-9a7b6176.json"
SITE_DIGEST = "dc9bf70e057a43f6a6477aa90ba7830b5942a7286b1fd9c62932451ea943596d"


# R6–R8 只识别明确的 Rust 构造。普通数据、色号解析、右键点位不按 UI 绘制处理。
_UI_RULES = {
    "R6.color": (r"\b0x(?:[\da-fA-F]_?){6}(?:(?:[\da-fA-F]_?){2})?(?:u32)?\b",
                 "业务色值请取 Palette 或共享样式"),
    "R6.shadow": (r"\bBoxShadow\s*(?:\{|::)", "请复用共享阴影"),
    "R6.stroke": (r"\.border(?:_[1248])?\s*\([^;{}]{0,48}?\)\s*\.border_color\s*\(",
                  "请复用共享描边配方"),
    "R7.anchor": (r"(?:\b(?:Rect|Bounds)::new\s*\([^;{}]{0,240}?,|\b(?:Size::new|size)\s*\()"
                  r"\s*(?:px\(\s*)?0(?:\.0*)?\)?\s*,\s*(?:px\(\s*)?20(?:\.0*)?\)?\s*,?\s*\)",
                  "请用真实行框替换 0×20 假锚点"),
    "R7.tip": (r"(?:\blet\s+(?:mut\s+)?\w*(?:bubble|tooltip|hover_tip)\w*\s*=\s*"
               r"|\bfn\s+\w*(?:tooltip|hover_tip)\w*\s*\([^;{}]*\)[^{;]*\{\s*)"
               r"(?:div|[vh]_flex)\s*\(\s*\)[^;]{0,700}?\.(?:bg|shadow)\s*\(",
               "请用 with_icon_tip，禁止复制气泡绘制"),
    "R8.cache": (r"(?:\.|::)\s*clear_cache\b", "桌面端禁止转接 clear_cache，仅查询缓存用量"),
}
_UI_PRIMITIVES = {
    "widgets.rs", "widgets/controls.rs", "shared/pill.rs", "settings/style.rs",
    "tooltip.rs", "menu.rs", "dialog.rs",
}


def ui_occurrences(rel_path: str, text: str):
    path = rel_path.removeprefix("crates/app/src/")
    if not path.startswith(("ui/", "app/", "bg/", "settings/", "actions/")) and path not in {
        "settings.rs", "actions.rs", "bg.rs", "app.rs",
    }:
        return
    code = _mask_rust_literals(_strip_cfg_test_blocks(text))
    page = path.removeprefix("ui/")
    for rule, (pattern, _) in _UI_RULES.items():
        if rule != "R8.cache" and not path.startswith("ui/"):
            continue
        if rule.startswith("R6") and page in _UI_PRIMITIVES:
            continue
        if rule == "R7.tip" and page == "tooltip.rs":
            continue
        for hit in re.finditer(pattern, code):
            # 文件 + 最近的函数/常量名 + 模式。色值再细分，避免替换存量时引入新色。
            symbols = re.findall(r"(?<!')\b(?:fn|const|static)\s+(\w+)", code[:hit.start()])
            symbol = symbols[-1] if symbols else "<module>"
            if rule == "R6.color":
                # 位掩码和调色器渐变端点属于像素数据，调色器自身的背景、投影仍受检。
                before = code[max(0, hit.start() - 80):hit.start()]
                if re.search(r"(?:[&|^]|linear_color_stop\(\s*with_alpha\()\s*$", before):
                    continue
            key = f"{path}:{symbol}:{rule}"
            if rule == "R6.color":
                key += ":" + hit[0]
            yield key, rule, _line_of(text, hit.start())


def check_ui_contracts(rel_path: str, text: str, ratchet: dict) -> list[tuple[int, str]]:
    limits = ratchet.get("ui_contracts", {})
    counts = {}
    problems = []
    for key, rule, line in ui_occurrences(rel_path, text):
        counts[key] = counts.get(key, 0) + 1
        if counts[key] > limits.get(key, 0):
            problems.append((line, f"{rule} {_UI_RULES[rule][1]}（{key}）"))
    return problems


# R9 快速门禁检查测试接线。行为由 cargo test 运行，不能用源码匹配推断焦点。
_BOUNDARY = "crates/app/tests/unit/shortcut_boundary.rs"
_BOUNDARY_PARENT = "crates/app/tests/unit/ui_external_vaults_keyboard_tests.rs"


def shortcut_suite_wired(parent: str, suite: str) -> bool:
    parent = _strip_rust_comments(parent)
    code = _mask_rust_literals(suite)
    return bool(re.search(r'#\[path\s*=\s*"shortcut_boundary\.rs"\]\s*mod\s+shortcut_boundary\s*;', parent)
                and re.search(r"\bfor\s+\w+\s+in\s+COMMANDS\b", code)
                and all(re.search(r"#\[test\]\s*fn\s+" + name + r"\b", code) for name in (
                    "command_matrix", "no_focus_and_external_selection",
                    "empty_reader_history", "closing_dialog_rejects_enter",
                )))


def asset_problems(path: str, blob: bytes | None, pins: dict[str, str]) -> list[str]:
    problems = check_forbidden_path(path)
    pinned = path in pins and (
        path.startswith("website/demo/") or path == "website/media/aegean.mp4"
    )
    verified = pinned and blob is not None and hashlib.sha256(blob).hexdigest() == pins[path]
    if pinned and not verified:
        problems.append("官网快照与 9a7b6176 的 SHA256 不符")
    if verified and path.startswith("website/demo/"):
        problems.remove("禁入目录：website/demo/")
    if blob and len(blob) > MAX_FILE_BYTES and path not in BIG_FILE_ALLOW and not verified:
        problems.append(f"大文件：{len(blob) / 1024 / 1024:.2f} MB > 1 MB")
    return problems


def scan(source: WorkTree | Index, report: Report) -> int:
    ratchet = load_ratchet(source, report)
    manifest = source.blob(SITE_MANIFEST) or b""
    pins = {}
    if hashlib.sha256(manifest).hexdigest() == SITE_DIGEST:
        pins = json.loads(manifest)
        for missing in sorted(pins.keys() - set(source.files)):
            report.add(missing, "缺少官网快照文件")
    else:
        report.add(SITE_MANIFEST, "官网快照清单缺失或已改变")
    for rel_path in source.files:
        blob = source.blob(rel_path)
        report.extend(rel_path, asset_problems(rel_path, blob, pins))
        if blob is None:
            continue

        target_name = rel_path.rsplit("/", 1)[-1]
        if rel_path == SELF_REL or target_name == "package-lock.json":
            # 本脚本自身与 lockfile：内容规则不适用（lockfile 是依赖清单，不是文案）。
            continue
        if b"\0" in blob[:8192]:
            # 二进制文件：不做文本规则。
            continue
        text = blob.decode("utf-8", "replace")
        if rel_path not in FULLSTOP_ALLOW:
            report.extend(rel_path, check_fullstop(text))
        for line_no, line in enumerate(text.splitlines(), start=1):
            for problem in check_personal_paths(line) + check_secrets(line, rel_path):
                report.add(f"{rel_path}:{line_no}", problem)
        if rel_path.startswith("crates/app/src/") and rel_path.endswith(".rs"):
            rounding = (
                check_gpui_rounding(text)
                + check_gpui_modal_edges(text)
                + check_full_drag_overlay(text)
                + check_ui_contracts(rel_path, text, ratchet)
            )
            for line_no, problem in rounding:
                report.add(f"{rel_path}:{line_no}", problem)
            if ratchet:
                report.extend(rel_path, check_file_line_budget(rel_path, text, ratchet))
                for line_no, problem in check_raw_command_new(rel_path, text, ratchet):
                    report.add(f"{rel_path}:{line_no}", problem)
                for line_no, problem in check_ui_target_os_leak(rel_path, text, ratchet):
                    report.add(f"{rel_path}:{line_no}", problem)
                report.extend(rel_path, check_embedded_test_bloat(rel_path, text, ratchet))
                report.extend(rel_path, check_duplicated_patterns(rel_path, text, ratchet))

    if not shortcut_suite_wired(
        (source.blob(_BOUNDARY_PARENT) or b"").decode("utf-8", "replace"),
        (source.blob(_BOUNDARY) or b"").decode("utf-8", "replace"),
    ):
        report.add(_BOUNDARY, "R9 快捷键边界回归测试缺失、断挂或未遍历命令表")

    # 文档同步：两份都必须存在且逐字节一致。
    agents = source.blob("AGENTS.md")
    claude = source.blob("CLAUDE.md")
    if agents is None:
        report.add("AGENTS.md", "文件缺失（必须与 CLAUDE.md 同时存在且逐字节一致）")
    if claude is None:
        report.add("CLAUDE.md", "文件缺失（必须与 AGENTS.md 同时存在且逐字节一致）")
    if agents is not None and claude is not None and not same_bytes(agents, claude):
        report.add("AGENTS.md", "必须与 CLAUDE.md 逐字节一致（修改其一请同步另一份）")

    scan_versions(source, report)
    return len(source.files)


def scan_versions(source: WorkTree | Index, report: Report) -> None:
    versions: dict[str, str] = {}
    cargo = source.blob("Cargo.toml")
    if cargo is None:
        report.add("Cargo.toml", "文件缺失")
    else:
        match = re.search(
            r"^\[workspace\.package\][^\[]*?^version\s*=\s*\"([^\"]+)\"",
            cargo.decode("utf-8", "replace"),
            re.MULTILINE | re.DOTALL,
        )
        if match:
            versions["Cargo.toml (workspace.package.version)"] = match.group(1)
        else:
            report.add("Cargo.toml", "找不到 workspace.package.version")
    for rel_path, key in (
        ("extension/public/manifest.json", "version"),
        ("extension/package.json", "version"),
        ("skills/fullfold/version.json", "version"),
    ):
        blob = source.blob(rel_path)
        if blob is None:
            report.add(rel_path, "文件缺失")
            continue
        try:
            data = json.loads(blob.decode("utf-8", "replace"))
        except json.JSONDecodeError as exc:
            report.add(rel_path, f"JSON 解析失败：{exc}")
            continue
        value = data.get(key)
        if not isinstance(value, str):
            report.add(rel_path, f"缺少 {key} 字段")
            continue
        versions[rel_path] = value
    for where, version in versions.items():
        if not semver_ok(version):
            report.add(where, f"版本号不是合法 semver：{version}")


def check_tag(source: WorkTree | Index, report: Report, tag: str) -> None:
    if not tag.startswith("v") or not semver_ok(tag[1:]):
        report.add("--tag", f"tag 必须是 v<semver> 形式：{tag}")
        return
    cargo = source.blob("Cargo.toml")
    if cargo is None:
        report.add("Cargo.toml", "文件缺失")
        return
    match = re.search(
        r"^\[workspace\.package\][^\[]*?^version\s*=\s*\"([^\"]+)\"",
        cargo.decode("utf-8", "replace"),
        re.MULTILINE | re.DOTALL,
    )
    if not match:
        report.add("Cargo.toml", "找不到 workspace.package.version")
        return
    if not tag_matches(match.group(1), tag):
        report.add(
            "Cargo.toml",
            f"workspace.package.version={match.group(1)} 与发布 tag {tag} 不一致",
        )


# ---------------------------------------------------------------- 自测


def self_test() -> int:
    cases: list[tuple[str, bool, str]] = []

    def expect(name: str, ok: bool, detail: str = "") -> None:
        cases.append((name, ok, detail))

    def has(fn, sample: str, *args: str) -> bool:  # type: ignore[no-untyped-def]
        return bool(fn(sample, *args))

    demo = "website/demo/index.html"
    video = "website/media/aegean.mp4"
    large = b"x" * (MAX_FILE_BYTES + 1)
    pins = {demo: hashlib.sha256(b"demo").hexdigest(), video: hashlib.sha256(large).hexdigest()}
    expect("放行已核验试玩文件", not asset_problems(demo, b"demo", pins))
    expect("放行已核验官网视频", not asset_problems(video, large, pins))
    expect("拒绝篡改试玩文件", bool(asset_problems(demo, b"edit", pins)))
    expect("拒绝截短视频", bool(asset_problems(video, b"x", pins)))
    expect("拒绝额外试玩文件", bool(asset_problems("website/demo/new.js", b"demo", pins)))
    expect("拒绝其他大文件", bool(asset_problems("website/media/new.mp4", large, pins)))

    good_win = "C:" + "\\Users\\" + "alice" + "\\Desktop"
    good_win2 = "C:" + "/Users/" + "Alice Smith" + "/Pictures"
    bad_win = "C:" + "\\Users\\" + "natalia" + "\\Desktop"
    good_unix = "/home/" + "runner" + "/work"
    bad_unix = "/Users/" + "lzjin" + "/code"
    expect("放行匿名 Windows 路径", not has(check_personal_paths, good_win))
    expect("放行含空格的匿名路径", not has(check_personal_paths, good_win2))
    expect(
        "放行反引号包裹的匿名路径",
        not has(check_personal_paths, "`" + good_win + "`"),
    )
    expect(
        "放行括号包裹的匿名路径",
        not has(check_personal_paths, "见 (" + good_win + ") 说明"),
    )
    expect("拦截真实 Windows 用户名", has(check_personal_paths, bad_win))
    expect("放行 CI 用户目录", not has(check_personal_paths, good_unix))
    expect("拦截真实 macOS 用户名", has(check_personal_paths, bad_unix))
    expect(
        "拦截个人临时目录",
        has(check_personal_paths, WIN_TEMP + "\\evidence"),
    )
    expect("拦截私有工作目录", has(check_personal_paths, "D:/" + PERSONAL_DIR + "/x"))
    expect("拦截个人化命名", has(check_fullstop, "Full" + " stop"))
    expect("放行普通文本", not has(check_fullstop, "fullscreen"))

    expect("拦截 OpenAI 风格密钥", has(check_secrets, "sk-" + "a" * 24))
    expect("拦截 sk-proj 密钥", has(check_secrets, "sk-" + "proj-" + "A" * 40))
    expect("拦截 sk-ant 密钥", has(check_secrets, "sk-" + "ant-api03-" + "B" * 40))
    expect("拦截 GitHub Token", has(check_secrets, "ghp_" + "b" * 24))
    expect("拦截 GitHub OAuth Token", has(check_secrets, "gho_" + "c" * 24))
    expect("拦截 GitHub App Token", has(check_secrets, "ghs_" + "d" * 24))
    expect("拦截 GitHub 刷新 Token", has(check_secrets, "ghr_" + "e" * 24))
    expect("拦截私钥块", has(check_secrets, "-----BEGIN " + "RSA PRIVATE KEY-----"))
    expect("拦截私人协作域名", has(check_secrets, "https://" + "feishu" + ".cn/docx/x"))
    expect(
        "飞书适配文件放行平台域名",
        not has(
            check_secrets,
            "https://" + "feishu" + ".cn/docx/x",
            "extension/src/lib/sites/feishu.ts",
        ),
    )
    expect(
        "飞书适配文件仍拦截密钥",
        has(check_secrets, "sk-" + "a" * 24, "extension/src/lib/sites/feishu.ts"),
    )
    expect(
        "飞书适配文件仍拦截其它私人域名",
        has(
            check_secrets,
            "https://" + "notion" + ".so/x",
            "extension/src/lib/sites/feishu.ts",
        ),
    )
    expect("放行普通 URL", not has(check_secrets, "https://github.com/x/y"))
    expect("放行磁盘相关普通词", not has(check_secrets, "disk-usage-report"))

    expect("拦截内部报告目录", bool(check_forbidden_path("reports/x.md")))
    expect("拦截过期契约", bool(check_forbidden_path("docs/CONTRACT-v1.md")))
    expect("拦截阶段计划", bool(check_forbidden_path("docs/PLAN-CUBOX.md")))
    expect("拦截参考素材目录", bool(check_forbidden_path("docs/reference/a.png")))
    expect("拦截 patch 文件", bool(check_forbidden_path("fix.patch")))
    expect("拦截 .env", bool(check_forbidden_path(".env")))
    expect("拦截 .env.local", bool(check_forbidden_path(".env.local")))
    expect("拦截子目录 .env", bool(check_forbidden_path("extension/.env.production")))
    expect("放行 .env.example", not check_forbidden_path(".env.example"))
    expect("放行 .env.sample", not check_forbidden_path(".env.sample"))
    expect("放行 .env.template", not check_forbidden_path(".env.template"))
    expect("拦截根 node_modules", bool(check_forbidden_path("node_modules/x/index.js")))
    expect(
        "拦截嵌套 node_modules",
        bool(check_forbidden_path("extension/node_modules/foo/index.js")),
    )
    expect("拦截 p12 证书", bool(check_forbidden_path("keys/app.p12")))
    expect("拦截 pfx 证书", bool(check_forbidden_path("keys/app.pfx")))
    expect("拦截扩展产物", bool(check_forbidden_path("extension/dist/x.js")))
    expect("拦截扩展开发快照", bool(check_forbidden_path("extension/dist-dev/x.js")))
    expect("拦截扩展正式快照", bool(check_forbidden_path("extension/dist-release/x.js")))
    for label, sample in (
        (".oil-ui/", ".oil-ui/state.json"),
        (".claude/", ".claude/settings.json"),
        (".qoder/", ".qoder/cache.json"),
        (".codex/", ".codex/session.json"),
        (".orca/", ".orca/state.json"),
        (".agents/", ".agents/tmp.md"),
        (".cursor/", ".cursor/rules.mdc"),
        (".wrangler/", ".wrangler/state/kv.db"),
        (".worktrees/", ".worktrees/feat/a.rs"),
        (".tuxia/", ".tuxia/index.db"),
        (".local/", ".local/notes.md"),
        ("website/demo/", "website/demo/index.wasm"),
        ("dist/", "dist/v0.0.2/app.dmg"),
        ("target/", "target/debug/fullfold"),
        ("archive/", "archive/old.zip"),
        ("docs/evidence-*", "docs/evidence-w1/shot.png"),
        ("fullfold-evidence/", "fullfold-evidence/run.png"),
        ("*.log", "logs/debug.log"),
        ("*.tmp", "scratch.tmp"),
        ("*.bak", "config.bak"),
        ("*.orig", "merge.orig"),
    ):
        expect(f"拦截与 .gitignore 对齐的禁入路径 {label}", bool(check_forbidden_path(sample)))
    expect("放行正常文档", not check_forbidden_path("docs/CORE-API.md"))
    expect(
        "放行 shared-mock 轻样本库手写元数据",
        not check_forbidden_path("shared-mock/.fullfold/library.json"),
    )
    expect(
        "拦截 shared-mock 轻样本库派生索引",
        bool(check_forbidden_path("shared-mock/.fullfold/index.db")),
    )

    expect("semver 合法", semver_ok("1.2.3"))
    expect("semver 预发布合法", semver_ok("1.2.3-beta.1"))
    expect("semver 拒绝 v 前缀", not semver_ok("v1.2.3"))
    expect("semver 拒绝两段", not semver_ok("1.2"))
    expect("tag 匹配版本", tag_matches("0.0.2", "v0.0.2"))
    expect("tag 不匹配版本", not tag_matches("0.0.3", "v0.0.2"))

    expect("文档同步判定", same_bytes(b"a", b"a") and not same_bytes(b"a", b"b"))

    rounded_img = "div().rounded(px(10.)).overflow_hidden().child(img(p).rounded(px(9.)))"
    plain_img = "div().rounded(px(10.)).overflow_hidden().child(img(p))"
    expect("圆角容器内未配内圆角的 img 被拦截", bool(check_gpui_rounding(plain_img)))
    expect("圆角容器内已配内圆角的 img 放行", not check_gpui_rounding(rounded_img))
    helper_img = "div().rounded(px(10.)).overflow_hidden().child(crate::ui::widgets::rounded_asset_img(p, 10.0, 2.0))"
    expect("共享圆角媒体助手在圆角容器内放行", not check_gpui_rounding(helper_img))
    expect(
        "行尾豁免标记放行直角 img",
        not check_gpui_rounding(plain_img + "; // " + ROUND_OK),
    )
    expect(
        "只有 overflow 没有 rounded 的 img 不误报",
        not check_gpui_rounding("div().overflow_hidden().child(img(p))"),
    )
    input_shell = "div().rounded(px(8.)).border_1().child(Input::new(&q))"
    input_ok = "div().rounded(px(8.)).border_1().child(Input::new(&q).appearance(false))"
    expect("自定义圆角边框输入壳未去外观被拦截", bool(check_gpui_rounding(input_shell)))
    expect("自定义圆角边框输入壳已去外观放行", not check_gpui_rounding(input_ok))
    modal_bad = "let footer = h_flex().bg(p.subtle);"
    modal_ok = "let footer = h_flex().bg(p.subtle).rounded_b(px(15.));"
    expect(
        "模态贴边块有底色无圆角被拦截",
        bool(check_gpui_modal_edges("// RADIUS_DIALOG\n" + modal_bad)),
    )
    expect(
        "模态贴边块有底色有圆角放行",
        not check_gpui_modal_edges("// RADIUS_DIALOG\n" + modal_ok),
    )
    expect(
        "模态贴边块豁免标记放行",
        not check_gpui_modal_edges("// RADIUS_DIALOG\n" + modal_bad + " // " + ROUND_OK),
    )
    expect(
        "非模态文件的普通 footer 底色不误报",
        not check_gpui_modal_edges(modal_bad),
    )
    # B1：生命周期不能被当成字符字面量吞掉；全 UI 文件掩码后括号仍平衡。
    lifetime_src = (
        "fn f<'a>(x: &'static str) -> &'a str { x } "
        "let a = '\\n'; let b = '\\x41'; let c = '\\u{1F600}';"
    )
    lifetime_masked = _mask_rust_literals(lifetime_src)
    expect(
        "掩码保留生命周期 &'static / 'a",
        "&'static str" in lifetime_masked and "&'a str" in lifetime_masked,
    )
    expect(
        "掩码仍能去掉普通/转义/Unicode 字符字面量",
        all(
            lit not in lifetime_masked
            for lit in ("'\\n'", "'\\x41'", "'\\u{1F600}'")
        )
        and "let a = " in lifetime_masked,
    )
    ui_files = sorted((ROOT / "crates/app/src/ui").glob("*.rs"))
    balanced = True
    detail = ""
    for ui_file in ui_files:
        try:
            masked_ui = _mask_rust_literals(ui_file.read_text(encoding="utf-8"))
        except OSError:
            balanced = False
            detail = str(ui_file)
            break
        for left, right in (("(", ")"), ("[", "]"), ("{", "}")):
            if masked_ui.count(left) != masked_ui.count(right):
                balanced = False
                detail = f"{ui_file.name} {left}{right}"
                break
        if not balanced:
            break
    expect("全 UI 文件掩码后括号平衡", balanced, detail)
    shortcuts_text = (ROOT / "crates/app/src/ui/shortcuts.rs").read_text(encoding="utf-8")
    expect(
        "shortcuts.rs 不再被合并成 1 条巨型语句",
        len(_statements(_mask_rust_literals(shortcuts_text))) > 20,
    )

    # B2：贴边块只看自身顶层链，子节点圆角不能替外层兜底。
    b2_right_pane = """// RADIUS_DIALOG
let right_pane = v_flex()
    .bg(p.raised)
    .child(div().rounded(px(8.)).child("x"));
"""
    b2_header = """// RADIUS_DIALOG
let header = h_flex()
    .bg(p.raised)
    .child(div().rounded(px(8.)).child("x"));
"""
    b2_sc_footer = """// RADIUS_DIALOG
fn sc_footer(&self) -> Div {
    let p = self.palette;
    h_flex()
        .bg(p.subtle)
        .child(div().rounded(px(8.)))
}
"""
    expect("B2a 设置右栏子节点圆角不豁免外层", bool(check_gpui_modal_edges(b2_right_pane)))
    expect("B2a QuickLook 顶栏子节点圆角不豁免外层", bool(check_gpui_modal_edges(b2_header)))
    expect("B2b sc_footer 先有 let 后返回容器仍被拦截", bool(check_gpui_modal_edges(b2_sc_footer)))
    expect(
        "B2b sc_footer 补圆角后放行",
        not check_gpui_modal_edges(
            b2_sc_footer.replace(".bg(p.subtle)", ".bg(p.subtle).rounded_b(px(15.))")
        ),
    )

    # B3a：缩进过滤必须真实生效；B3b：父容器圆角支持 rounded_t/b/l/r。
    indent_false_positive = """let body = v_flex()
    .overflow_hidden()
    .child(
        div()
            .rounded(px(12.))
            .child("card"),
    )
    .child(img(p));
"""
    rounded_t_bad = """let card = div()
    .rounded_t(px(9.))
    .overflow_hidden()
    .child(img(p));
"""
    expect("B3a 前序兄弟圆角不误报父级 img", not check_gpui_rounding(indent_false_positive))
    expect("B3b rounded_t 父容器仍要求 img 内圆角", bool(check_gpui_rounding(rounded_t_bad)))

    # B3c：跨语句 let mut -> var = var.child(img) 追加链。
    cross_bad = """let mut cell = div()
    .rounded(px(7.))
    .overflow_hidden();
if ok {
    cell = cell.child(
        img(p)
            .size_full()
            .object_fit(ObjectFit::Cover),
    );
}
"""
    cross_ok = cross_bad.replace(
        ".object_fit(ObjectFit::Cover)",
        ".rounded(px(5.)).object_fit(ObjectFit::Cover)",
    )
    expect("B3c 跨语句追加 img 未配圆角被拦截", bool(check_gpui_rounding(cross_bad)))
    expect("B3c 跨语句追加 img 已配圆角放行", not check_gpui_rounding(cross_ok))
    chained_bad = """let mut box_el = div().rounded(px(15.));
if ok {
    box_el = box_el.overflow_hidden();
}
box_el = box_el.children(img(p));
"""
    expect("B3c 分两步补 overflow 的追加链也被拦截", bool(check_gpui_rounding(chained_bad)))

    # 验收清单的 6 个典型回退，逐一必须被门禁拦下。
    fallback_cases = [
        ("settings right_pane", b2_right_pane, check_gpui_modal_edges),
        ("overlay QuickLook header", b2_header, check_gpui_modal_edges),
        ("shortcuts fn sc_footer", b2_sc_footer, check_gpui_modal_edges),
        ("content cover rounded_t", rounded_t_bad, check_gpui_rounding),
        ("detail filmstrip append", cross_bad, check_gpui_rounding),
        ("drag ghost append", chained_bad, check_gpui_rounding),
    ]
    expect(
        "6 个典型回退全部被拦截",
        all(fn(sample) for _, sample, fn in fallback_cases),
        ",".join(name for name, sample, fn in fallback_cases if not fn(sample)),
    )

    # 真实源文件逐点模拟回退：防止规则只对自造文本有效。
    def real_revert(
        rel: str, old: str, new: str, check: object, replace_all: bool = False
    ) -> bool:
        path = ROOT / rel
        try:
            source = path.read_text(encoding="utf-8")
        except OSError:
            return False
        if old not in source:
            return False
        changed = source.replace(old, new) if replace_all else source.replace(old, new, 1)
        return bool(check(changed))  # type: ignore[operator]

    real_reverts = [
        (
            "image preview header",
            "crates/app/src/app/image_preview.rs",
            """        let mut header = h_flex()
            .flex_shrink_0()
            .h(px(header_h))
            .px(px(12.))
            .pr(px(12.0 + controls_pad))
            .gap(px(6.))
            .items_center()
            .border_b_1()""",
            """        let mut header = h_flex()
            .flex_shrink_0()
            .h(px(header_h))
            .px(px(12.))
            .pr(px(12.0 + controls_pad))
            .gap(px(6.))
            .items_center()
            .bg(p.raised)
            .border_b_1()""",
            check_gpui_modal_edges,
        ),
        (
            "export dialog header",
            "crates/app/src/ui/quiet_modal/dialog.rs",
            """        let header = h_flex()
            .flex_shrink_0()
            .w_full()
            .h(px(46.))""",
            """        let header = h_flex()
            .bg(s.raised)
            .flex_shrink_0()
            .w_full()
            .h(px(46.))""",
            check_gpui_modal_edges,
        ),
        (
            "quiet modal footer",
            "crates/app/src/ui/quiet_modal/options.rs",
            """        let footer = h_flex()
            .flex_shrink_0()
            .px(px(24.))
            .py(px(12.))
            .border_t_1()""",
            """        let footer = h_flex()
            .flex_shrink_0()
            .px(px(24.))
            .py(px(12.))
            .bg(p.raised)
            .border_t_1()""",
            check_gpui_modal_edges,
        ),
        (
            "content cover",
            "crates/app/src/ui/content/rows.rs",
            """                    crate::ui::widgets::asset_img(path.as_path())
                        .size_full()
                        .rounded_t(px(inner_border_radius(RADIUS_BUTTON, 1.0)))
                        .object_fit(ObjectFit::Cover)""",
            """                    crate::ui::widgets::asset_img(path.as_path())
                        .size_full()
                        .object_fit(ObjectFit::Cover)""",
            check_gpui_rounding,
        ),
        (
            "detail filmstrip",
            "crates/app/src/ui/detail_view.rs",
            """                    crate::ui::widgets::asset_img(path.as_path())
                        .size_full()
                        .rounded(px(inner_border_radius(7.0, 2.0)))
                        .object_fit(ObjectFit::Cover)""",
            """                    crate::ui::widgets::asset_img(path.as_path())
                        .size_full()
                        .object_fit(ObjectFit::Cover)""",
            check_gpui_rounding,
        ),
        (
            "drag ghost",
            "crates/app/src/ui/shared/drag_ghost.rs",
            """                crate::ui::widgets::asset_img(p.as_path())
                    .size_full()
                    .rounded(px(crate::palette::inner_border_radius(self.radius, 1.0)))
                    .object_fit(ObjectFit::Cover)
                    .image_cache(&self.image_cache)""",
            """                crate::ui::widgets::asset_img(p.as_path())
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .image_cache(&self.image_cache)""",
            check_gpui_rounding,
        ),
    ]
    failed_reverts = [
        name
        for name, rel, old, new, check in real_reverts
        if not real_revert(rel, old, new, check)
    ]
    # CRLF：Windows 原始文本不能让后续行偏移漂移。
    crlf_sibling = (
        "let body = v_flex()\r\n"
        "    .overflow_hidden()\r\n"
        "    .child(\r\n"
        "        div()\r\n"
        "            .rounded(px(12.))\r\n"
        "            .child(\"card\"),\r\n"
        "    )\r\n"
        "    .child(img(p));\r\n"
    )
    crlf_parent = (
        "let card = div()\r\n"
        "    .rounded_t(px(9.))\r\n"
        "    .overflow_hidden()\r\n"
        "    .child(img(p));\r\n"
    )
    expect("CRLF 深缩进兄弟块不误报", not check_gpui_rounding(crlf_sibling))
    expect("CRLF 父容器圆角仍能命中漏检", bool(check_gpui_rounding(crlf_parent)))

    # 顶层链括号计数：闭包花括号与索引方括号不能吞掉后续语句。
    brace_chain = "h_flex().when(ok, |d| { d.child(div()) }).bg(p.subtle); let next = div();"
    bracket_chain = "h_flex().w(px(colors[0])).bg(p.subtle); let next = div();"
    brace_top = _top_chain_before_child(brace_chain, 0, len(brace_chain))
    bracket_top = _top_chain_before_child(bracket_chain, 0, len(bracket_chain))
    expect(
        "花括号闭包后顶层链仍按分号截断",
        ".bg(p.subtle)" in brace_top and "let next" not in brace_top,
    )
    expect(
        "方括号索引后顶层链仍按分号截断",
        ".bg(p.subtle)" in bracket_top and "let next" not in bracket_top,
    )

    # 同一行同语句/跨语句双命中只保留一条。
    content_source = (ROOT / "crates/app/src/ui/content/rows.rs").read_text(encoding="utf-8")
    content_fallback = content_source.replace(
        """                    crate::ui::widgets::asset_img(path.as_path())
                        .size_full()
                        .rounded_t(px(inner_border_radius(RADIUS_BUTTON, 1.0)))
                        .object_fit(ObjectFit::Cover)""",
        """                    crate::ui::widgets::asset_img(path.as_path())
                        .size_full()
                        .object_fit(ObjectFit::Cover)""",
        1,
    )
    dedup_problems = check_gpui_rounding(content_fallback)
    dedup_lines = [line for line, _ in dedup_problems]
    expect(
        "同行重复告警按行去重",
        bool(dedup_lines) and len(dedup_lines) == len(set(dedup_lines)),
        str(dedup_lines),
    )

    expect(
        "真实文件模拟回退 6 项全部拦截",
        not failed_reverts,
        ",".join(failed_reverts),
    )

    drag_bad = "div().absolute().inset_0().window_control_area(WindowControlArea::Drag);"
    drag_good = "div().absolute().inset_0();\nbar.child(div().window_control_area(WindowControlArea::Drag));"
    drag_nested = "div().absolute().inset_0().child(div().window_control_area(WindowControlArea::Drag));"
    drag_four = (
        "div().absolute()\n  .top_0()\n  .right_0()\n  .bottom_0()\n  .left_0()\n"
        "  .window_control_area(\n      WindowControlArea::Drag,\n  );"
    )
    expect("全铺拖窗层被拦截", bool(check_full_drag_overlay(drag_bad)))
    expect("独立标题拖窗区放行", not check_full_drag_overlay(drag_good))
    expect("外层全铺容器内子元素拖窗放行", not check_full_drag_overlay(drag_nested))
    expect("四边全铺拖窗层被拦截", bool(check_full_drag_overlay(drag_four)))
    expect(
        "拖窗层豁免标记放行",
        not check_full_drag_overlay(drag_bad + " // " + DRAG_OVERLAY_OK),
    )

    expect(
        "大文件阈值",
        (2 * 1024 * 1024 > MAX_FILE_BYTES) and not (100 * 1024 > MAX_FILE_BYTES),
    )

    # ---- R1-R5 结构防膨胀棘轮正反自测 ----
    mock_ratchet = {
        "file_line_budget": {
            "default_max": 800,
            "overrides": {"crates/app/src/legacy.rs": 950},
        },
        "raw_command_new": {
            "whitelist": ["crates/app/src/platform/process.rs"],
            "overrides": {"crates/app/src/legacy.rs": 1},
        },
        "ui_target_os_leak": {
            "overrides": {"crates/app/src/ui/legacy_ui.rs": 1},
        },
        "embedded_test_bloat": {
            "default_max": 200,
            "overrides": {"crates/app/src/legacy.rs": 260},
        },
        "duplicated_patterns": {
            "modal_backdrop": {
                "overrides": {"crates/app/src/ui/legacy_ui.rs": 1},
            },
            "platform_domain_table": {
                "min_distinct_domains": 3,
                "overrides": {"crates/app/src/lib.rs": 1},
            },
        },
    }

    # R1: 文件行数上限 + 棘轮
    expect(
        "R1 新文件 800 行放行",
        not check_file_line_budget("crates/app/src/fresh.rs", "fn a() {}\n" * 800, mock_ratchet),
    )
    expect(
        "R1 新文件 801 行拦截",
        bool(check_file_line_budget("crates/app/src/fresh.rs", "fn a() {}\n" * 801, mock_ratchet)),
    )
    expect(
        "R1 存量文件持平棘轮放行",
        not check_file_line_budget("crates/app/src/legacy.rs", "fn a() {}\n" * 950, mock_ratchet),
    )
    expect(
        "R1 存量文件突破棘轮拦截",
        bool(check_file_line_budget("crates/app/src/legacy.rs", "fn a() {}\n" * 951, mock_ratchet)),
    )

    # R2: 禁止裸 Command::new / std::process::Command
    expect(
        "R2 裸 Command::new 拦截",
        bool(check_raw_command_new("crates/app/src/foo.rs", 'fn f() { Command::new("ls"); }', mock_ratchet)),
    )
    expect(
        "R2 std::process::Command 拦截",
        bool(check_raw_command_new("crates/app/src/foo.rs", "use std::process::Command;", mock_ratchet)),
    )
    expect(
        "R2 platform/process.rs 白名单放行",
        not check_raw_command_new(
            "crates/app/src/platform/process.rs",
            'use std::process::Command;\nfn f() { Command::new("ls"); }',
            mock_ratchet,
        ),
    )
    expect(
        "R2 注释与字符串里的 Command::new 不误报",
        not check_raw_command_new(
            "crates/app/src/foo.rs",
            '// Command::new("ls")\nlet s = "std::process::Command::new";\n',
            mock_ratchet,
        ),
    )
    expect(
        "R2 存量棘轮持平放行、新增拦截",
        not check_raw_command_new("crates/app/src/legacy.rs", 'Command::new("a");', mock_ratchet)
        and bool(
            check_raw_command_new(
                "crates/app/src/legacy.rs",
                'Command::new("a"); Command::new("b");',
                mock_ratchet,
            )
        ),
    )

    # R3: ui/ 禁止新增 target_os / windows
    expect(
        "R3 ui/ 新增 #[cfg(target_os)] 拦截",
        bool(
            check_ui_target_os_leak(
                "crates/app/src/ui/new_panel.rs",
                '#[cfg(target_os = "macos")] fn f() {}',
                mock_ratchet,
            )
        ),
    )
    expect(
        "R3 ui/ 新增 cfg!(windows) 拦截",
        bool(
            check_ui_target_os_leak(
                "crates/app/src/ui/new_panel.rs",
                "let w = cfg!(windows);",
                mock_ratchet,
            )
        ),
    )
    expect(
        "R3 非 ui/ 模块放行",
        not check_ui_target_os_leak(
            "crates/app/src/platform/shell.rs",
            '#[cfg(target_os = "macos")] fn f() {}',
            mock_ratchet,
        ),
    )
    expect(
        "R3 注释与字符串里的 target_os 不误报",
        not check_ui_target_os_leak(
            "crates/app/src/ui/new_panel.rs",
            '// #[cfg(target_os = "macos")] cfg!(windows)\nlet s = "cfg!(target_os = \\"macos\\")";\n',
            mock_ratchet,
        ),
    )
    expect(
        "R3 ui/ 存量棘轮持平放行、新增拦截",
        not check_ui_target_os_leak(
            "crates/app/src/ui/legacy_ui.rs",
            'let m = cfg!(target_os = "macos");',
            mock_ratchet,
        )
        and bool(
            check_ui_target_os_leak(
                "crates/app/src/ui/legacy_ui.rs",
                'let m = cfg!(target_os = "macos"); let w = cfg!(windows);',
                mock_ratchet,
            )
        ),
    )

    # R4: 内嵌 #[cfg(test)] 膨胀
    small_test = "fn prod() {}\n#[cfg(test)]\nmod tests {\n" + "    // line\n" * 100 + "}\n"
    bloated_test = "fn prod() {}\n#[cfg(test)]\nmod tests {\n" + "    // line\n" * 205 + "}\n"
    comment_test = '// #[cfg(test)] mod fake {\n' + '// x\n' * 250 + '// }\n'
    nested_test = (
        "#[cfg(test)]\nmod tests {\n    #[cfg(test)]\n    fn helper() {\n"
        + "        let _ = 1;\n" * 120
        + "    }\n}\n"
    )
    expect(
        "R4 内嵌测试 <= 200 行放行",
        not check_embedded_test_bloat("crates/app/src/fresh.rs", small_test, mock_ratchet),
    )
    expect(
        "R4 内嵌测试 > 200 行拦截",
        bool(check_embedded_test_bloat("crates/app/src/fresh.rs", bloated_test, mock_ratchet)),
    )
    expect(
        "R4 注释里的 #[cfg(test)] 不误报",
        not check_embedded_test_bloat("crates/app/src/fresh.rs", comment_test, mock_ratchet),
    )
    expect(
        "R4 嵌套 #[cfg(test)] 不重复计数",
        not check_embedded_test_bloat("crates/app/src/fresh.rs", nested_test, mock_ratchet),
    )
    expect(
        "R4 存量内嵌测试持平棘轮放行、突破拦截",
        not check_embedded_test_bloat("crates/app/src/legacy.rs", bloated_test, mock_ratchet)
        and bool(
            check_embedded_test_bloat(
                "crates/app/src/legacy.rs",
                "#[cfg(test)]\nmod tests {\n" + "    let _ = 1;\n" * 265 + "}\n",
                mock_ratchet,
            )
        ),
    )

    # R5: 重复全屏弹窗遮罩与多平台域名表
    backdrop_src = "div().absolute().inset_0().bg(hsla(0., 0., 0.04, 0.48));\n"
    expect(
        "R5a 新文件重复全屏遮罩拦截",
        bool(check_duplicated_patterns("crates/app/src/ui/new_modal.rs", backdrop_src, mock_ratchet)),
    )
    expect(
        "R5a 仅共享遮罩壳放行",
        not check_duplicated_patterns("crates/app/src/ui/shared/modal_shell.rs", backdrop_src, mock_ratchet)
        and bool(check_duplicated_patterns("crates/app/src/ui/shared/other.rs", backdrop_src, mock_ratchet)),
    )
    expect(
        "R5a 注释与字符串里的遮罩不误报",
        not check_duplicated_patterns(
            "crates/app/src/ui/new_modal.rs",
            '// div().absolute().inset_0().bg(hsla(0., 0., 0., 0.5))\nlet s = ".absolute().inset_0().bg(";\n',
            mock_ratchet,
        ),
    )
    expect(
        "R5a 存量遮罩持平放行、新增拦截",
        not check_duplicated_patterns("crates/app/src/ui/legacy_ui.rs", backdrop_src, mock_ratchet)
        and bool(
            check_duplicated_patterns(
                "crates/app/src/ui/legacy_ui.rs",
                backdrop_src * 2,
                mock_ratchet,
            )
        ),
    )
    domain_table_src = 'match host { "x.com" => "X", "xiaohongshu.com" => "小红书", "bilibili.com" => "B站", _ => "" }\n'
    domain_in_test_only = (
        "fn ok() {}\n#[cfg(test)]\nmod tests {\n"
        '    const A: &str = "https://x.com/1";\n'
        '    const B: &str = "https://xiaohongshu.com/2";\n'
        '    const C: &str = "https://bilibili.com/3";\n'
        "}\n"
    )
    expect(
        "R5b 新文件重复多平台域名表拦截",
        bool(check_duplicated_patterns("crates/app/src/other.rs", domain_table_src, mock_ratchet)),
    )
    expect(
        "R5b 存量唯一域名表 lib.rs 放行",
        not check_duplicated_patterns("crates/app/src/lib.rs", domain_table_src, mock_ratchet),
    )
    expect(
        "R5b 仅出现在 #[cfg(test)] 里的多平台 URL 不误报",
        not check_duplicated_patterns("crates/app/src/other.rs", domain_in_test_only, mock_ratchet),
    )

    ui = "crates/app/src/ui/page.rs"
    for rule, bad, good in (
        ("R6.color", "rgb(0x123456)", 'parse_hex("#123456"); // rgb(0x123456)'),
        ("R6.shadow", "BoxShadow { color }", "popup_shadow(dark)"),
        ("R6.stroke", "div().border_1().border_color(c)", "button_surface(p)"),
        ("R7.anchor", "Rect::new(a.x(), a.y(), 0., 20.)", "place_point(x, y)"),
        ("R7.tip", "let bubble = div().bg(c);", "with_icon_tip(button)"),
        ("R8.cache", "let clear = Backend::clear_cache;", "backend.cache_usage()"),
    ):
        expect(rule + " 拦新增", any(rule in msg for _, msg in check_ui_contracts(ui, bad, {})))
        expect(rule + " 放行", not check_ui_contracts(ui, good, {}))
    expect("R6 放行像素掩码和渐变数据", not check_ui_contracts(
        ui, "pixel & 0xffffff; linear_color_stop(with_alpha(0xffffff, a), t)", {}))
    expect("R7 拦尺寸构造", bool(check_ui_contracts(ui, "size(px(0.), px(20.))", {})))
    expect("R8 拦后台调用", bool(check_ui_contracts("crates/app/src/bg/jobs.rs", "b.clear_cache()", {})))
    expect("R8 放行测试", not check_ui_contracts(ui, "#[cfg(test)] mod t { fn f(){ b.clear_cache(); } }", {}))
    sample = "fn render() { rgb(0xabcdef); }"
    limit = {"ui_contracts": {"ui/page.rs:render:R6.color:0xabcdef": 1}}
    expect("R6 存量只降不涨", not check_ui_contracts(ui, sample, limit)
           and bool(check_ui_contracts(ui, sample * 2, limit)))
    parent = '#[path = "shortcut_boundary.rs"] mod shortcut_boundary;'
    suite = "for spec in COMMANDS {}" + "".join("#[test] fn " + n + "() {}" for n in (
        "command_matrix", "no_focus_and_external_selection", "empty_reader_history", "closing_dialog_rejects_enter"))
    expect("R9 表驱动测试已挂载", shortcut_suite_wired(parent, suite))
    expect("R9 拦测试断挂或遗漏", not shortcut_suite_wired("// " + parent, suite)
           and not shortcut_suite_wired(parent, suite.replace("command_matrix", "other")))

    failed = [name for name, ok, _ in cases if not ok]
    for name, ok, _ in cases:
        print(("✓ " if ok else "✗ ") + name)
    if failed:
        print(f"\n自测失败：{len(failed)} 项未通过", file=sys.stderr)
        return 1
    print(f"\n自测通过：{len(cases)} 项规则正反用例。")
    return 0


# ---------------------------------------------------------------- 入口


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Fullfold 仓库卫生门禁")
    parser.add_argument("--tag", help="发布 tag（vX.Y.Z），校验 workspace 版本一致")
    parser.add_argument("--staged", action="store_true", help="扫描 Git 暂存区（index）")
    parser.add_argument("--self-test", action="store_true", help="只跑规则自测")
    args = parser.parse_args(argv)

    if args.self_test:
        return self_test()

    try:
        source: WorkTree | Index = Index() if args.staged else WorkTree()
    except (OSError, subprocess.CalledProcessError, ValueError) as exc:
        print(f"无法读取仓库内容：{exc}", file=sys.stderr)
        return 2

    report = Report()
    scanned = scan(source, report)
    if args.tag:
        check_tag(source, report, args.tag)
    return report.dump(scanned, source.label)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
