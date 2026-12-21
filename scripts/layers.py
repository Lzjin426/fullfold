#!/usr/bin/env python3
"""Fullfold 分层依赖门禁（纯 Python 3 标准库，秒级、不编译，Windows / macOS / Linux 通用）。

分层边界（详见 docs/ARCHITECTURE.md）：
  L0 crates/core    纯数据、存储、格式与撤回；禁止依赖 GPUI / 窗口壳 / UI / bridge / cli / app。
  L1 crates/bridge  本地 HTTP 桥：只允许依赖 fullfold-core，禁止反向依赖 app / UI。
     crates/cli     无界面 CLI：只允许依赖 fullfold-core，禁止依赖 bridge / app / UI。
  L2 crates/app     桌面端壳层（platform/、bg/、state/、app/）与界面层（ui/）。
     crates/app/src/ui/** 不得绕开 Backend trait + bg/ 通道直接写盘、起子进程/联网、
     持有具体后端或自建后台执行器、直接持久化设置（只降不涨精确基线见 scripts/layers_ratchet.json）。
  L3 crates/web     wasm 演示：只允许复用 fullfold-app / fullfold-core，不得直接依赖 bridge / cli。
     extension/     MV3 扩展：只通过本地桥与桌面端通信（不在本脚本 Rust 依赖范围内）。

用法：
  python3 scripts/layers.py              # 扫描当前仓库
  python3 scripts/layers.py --self-test  # 规则正反用例自测
  python3 scripts/layers.py --json       # 机器可读结果（可选）

退出码：0 通过，1 有越界或基线超标，2 基线/环境错误。
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RATCHET_REL = "scripts/layers_ratchet.json"

# 外部 UI / 窗口壳 crate：任何底层 crate 都不得依赖。
UI_CRATES = {
    "gpui",
    "gpui-base",
    "gpui-kit",
    "gpui-kit-assets",
    "gpui-kit-component",
    "gpui-kit-macros",
}
FORBIDDEN_IN_CORE = UI_CRATES | {
    "fullfold-app",
    "fullfold-bridge",
    "fullfold-cli",
    "fullfold-web",
}
FORBIDDEN_IN_BRIDGE = UI_CRATES | {"fullfold-app", "fullfold-cli", "fullfold-web"}
FORBIDDEN_IN_CLI = UI_CRATES | {"fullfold-app", "fullfold-bridge", "fullfold-web"}
FORBIDDEN_IN_WEB = UI_CRATES | {"fullfold-bridge", "fullfold-cli"}

# 各 crate 允许的工作区内部依赖（只检查 fullfold-* 与 UI crate；第三方依赖不在此列）。
ALLOWED_WORKSPACE_DEPS = {
    "crates/core/Cargo.toml": {"fullfold-core"},
    "crates/bridge/Cargo.toml": {"fullfold-core"},
    "crates/cli/Cargo.toml": {"fullfold-core"},
    "crates/web/Cargo.toml": {"fullfold-app", "fullfold-core"},
    "crates/app/Cargo.toml": {"fullfold-core", "fullfold-bridge", "fullfold-app"},
}

WORKSPACE_CRATE_NAMES = {
    "fullfold-core",
    "fullfold-bridge",
    "fullfold-cli",
    "fullfold-app",
    "fullfold-web",
}

# Rust 源码禁止引用模式（在掩码后的代码上匹配：注释与字符串不会误报）。
GPUI_REF_RE = re.compile(r"\bgpui(?:_kit|_base)?\s*::|\buse\s+gpui\b|\bextern\s+crate\s+gpui")
SOURCE_RULES = {
    "core": [
        ("core-source-no-ui", GPUI_REF_RE, "core 禁止引用 GPUI/界面库"),
        (
            "core-source-no-upper",
            re.compile(r"\bfullfold_(?:app|bridge|cli|web)\b|\bcrate\s*::\s*(?:ui|app|platform|state)\b"),
            "core 禁止依赖 app/bridge/cli/web 或界面模块",
        ),
    ],
    "bridge": [
        ("bridge-source-no-ui", GPUI_REF_RE, "bridge 禁止引用 GPUI/界面库"),
        (
            "bridge-source-no-app",
            re.compile(r"\bfullfold_(?:app|cli|web)\b"),
            "bridge 禁止反向依赖 app/cli/web",
        ),
    ],
    "cli": [
        ("cli-source-no-ui", GPUI_REF_RE, "cli 禁止引用 GPUI/界面库"),
        (
            "cli-source-only-core",
            re.compile(r"\bfullfold_(?:app|bridge|web)\b"),
            "cli 只允许依赖 fullfold-core，禁止依赖 bridge/app/web",
        ),
    ],
    "web": [
        ("web-source-no-ui", GPUI_REF_RE, "web 禁止直接引用 GPUI 底层库"),
        (
            "web-source-no-bridge",
            re.compile(r"\bfullfold_(?:bridge|cli)\b"),
            "web 只允许复用 fullfold-app/core，禁止依赖 bridge/cli",
        ),
    ],
}

# 界面层（crates/app/src/ui/**）边界规则：业务页只能发 bg::Job / 收 bg::Msg，经 Backend 读写图库。
UI_RULES = {
    "ui-fs-write": (
        re.compile(
            r"\b(?:std\s*::\s*)?fs\s*::\s*(?:write|create_dir|create_dir_all|remove_file|"
            r"remove_dir|remove_dir_all|rename|copy|set_permissions|hard_link|soft_link)\s*\("
            r"|\bFile\s*::\s*create\s*\(|\bOpenOptions\s*::\s*new\s*\("
        ),
        "ui/ 禁止直接写盘/建删目录/改权限，请走 Backend/bg 通道",
    ),
    "ui-shell-net": (
        re.compile(
            r"crate\s*::\s*platform\s*::\s*process\b|\bstd\s*::\s*(?:process|net)\s*::"
            r"|\b(?:TcpStream|TcpListener|UdpSocket|Command)\s*::\s*new\b|\bureq\s*::"
        ),
        "ui/ 禁止直接起子进程或联网，请走 platform/ 或 bg/",
    ),
    "ui-concrete-backend": (
        re.compile(
            r"\bfullfold_core\s*::\s*Fullfold\b|\bFullfold\s*::\s*open\b"
            r"|\b(?:FakeBackend|DemoBackend)\b"
        ),
        "ui/ 禁止绕过 Backend trait 直接持有具体后端",
    ),
    "ui-bg-bypass": (
        re.compile(
            r"\bBg\s*::\s*start\s*\(|\bcrate\s*::\s*bg\s*::\s*(?:run_job|SharedBackend)\b"
            r"|\.forwarder\s*\("
        ),
        "ui/ 禁止自建后台执行器或绕过 bg 消息通道",
    ),
    "ui-settings-persist": (
        re.compile(
            r"(?:crate\s*::\s*)?settings\s*::\s*save\s*\("
            r"|fullfold_core\s*::\s*config\s*::\s*settings\s*::\s*save"
        ),
        "ui/ 禁止直接持久化设置，请由 app/ 或 bg/ 状态入口统一落盘",
    ),
}


# ---------------------------------------------------------------- Rust 掩码


def _char_literal_end(text: str, i: int) -> int | None:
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
        return k + 1 if k < n and text[k] == "'" else None
    if text[i + 2] == "'" and text[i + 1] != "\n":
        return i + 3
    return None


def mask_rust(text: str) -> str:
    """把 Rust 注释、字符串与字符字面量替换成空格，保留换行与偏移。"""
    out = list(text)
    i = 0
    n = len(text)
    while i < n:
        c = text[i]
        nxt = text[i + 1] if i + 1 < n else ""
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


def line_of(text: str, pos: int) -> int:
    return text.count("\n", 0, pos) + 1


# ---------------------------------------------------------------- Cargo 依赖


def dependency_subtable(header: str) -> tuple[str, str] | None:
    """识别 `[dependencies.foo]` / `[dev-dependencies.foo]` / `[target...dependencies.foo]`。"""
    if "." not in header:
        return None
    parent, _, raw_name = header.rpartition(".")
    parent = parent.strip()
    name = raw_name.strip().strip('"').strip("'")
    if not name:
        return None
    is_dep_parent = (
        parent in ("dependencies", "dev-dependencies", "build-dependencies")
        or parent.endswith((".dependencies", ".dev-dependencies", ".build-dependencies"))
    )
    if not is_dep_parent:
        return None
    return parent, name


def cargo_dependencies(text: str) -> list[tuple[str, str, str | None, str]]:
    """解析 Cargo.toml 的依赖项：返回 (section, dep_name, 实际 package 名, 原始片段)。

    同时支持 `name = ...` / `name = { package = "..." }` 行内写法与 `[dependencies.name]`
    表头写法；`package` 重命名时以实际包名判定依赖。
    """
    deps: list[tuple[str, str, str | None, str]] = []
    section = ""
    table_dep: str | None = None
    table_package: str | None = None
    table_lines: list[str] = []
    in_multiline = False

    def flush_table() -> None:
        nonlocal table_dep, table_package, table_lines
        if table_dep is not None:
            deps.append((section, table_dep, table_package, " ".join(table_lines)))
        table_dep = None
        table_package = None
        table_lines = []

    package_re = re.compile(r'\bpackage\s*=\s*["\']([^"\']+)["\']')
    for raw_line in text.splitlines():
        line = raw_line
        if in_multiline:
            if "]" in line:
                in_multiline = False
            if table_dep is not None:
                table_lines.append(line.strip())
            continue
        # 去掉行注释（忽略引号内的 #）。
        quote = ""
        cut = len(line)
        for idx, ch in enumerate(line):
            if quote:
                if ch == quote and line[idx - 1] != "\\":
                    quote = ""
            elif ch in ('"', "'"):
                quote = ch
            elif ch == "#":
                cut = idx
                break
        stripped = line[:cut].strip()
        if not stripped:
            continue
        if stripped.startswith("[") and stripped.endswith("]"):
            flush_table()
            header = stripped[1:-1].strip()
            subtable = dependency_subtable(header)
            if subtable is not None:
                section, table_dep = subtable
                table_package = None
                table_lines = []
            else:
                section = header
            continue
        if table_dep is not None:
            table_lines.append(stripped)
            package_match = package_re.search(stripped)
            if package_match:
                table_package = package_match.group(1)
            continue
        if not section.endswith("dependencies"):
            continue
        if "=" not in stripped:
            continue
        key = stripped.split("=", 1)[0].strip().strip('"').strip("'")
        value = stripped.split("=", 1)[1]
        if value.count("[") > value.count("]"):
            in_multiline = True
        package_match = package_re.search(value)
        package = package_match.group(1) if package_match else None
        deps.append((section, key, package, stripped))
    flush_table()
    return deps


def check_cargo_deps(rel_path: str, text: str) -> list[tuple[int, str]]:
    problems: list[tuple[int, str]] = []
    allowed = ALLOWED_WORKSPACE_DEPS.get(rel_path, set())
    is_app = rel_path == "crates/app/Cargo.toml"
    for section, dep, package, raw in cargo_dependencies(text):
        # 桌面端自身就是 GPUI 壳层：只限制工作区内部依赖方向，不限制 gpui-kit。
        forbidden_names = WORKSPACE_CRATE_NAMES if is_app else (UI_CRATES | WORKSPACE_CRATE_NAMES)
        effective = package or dep
        if effective in forbidden_names and effective not in allowed:
            alias = f"，依赖别名 {dep}" if package and package != dep else ""
            problems.append(
                (
                    0,
                    f"禁止依赖 {effective}（{section}{alias}）；该 crate 允许的工作区依赖："
                    f"{', '.join(sorted(allowed)) or '无'}",
                )
            )
        if re.search(r'path\s*=\s*["\']\.\./(?:app|bridge|cli|web)\b', raw):
            if rel_path in ("crates/core/Cargo.toml", "crates/cli/Cargo.toml"):
                problems.append((0, f"禁止跨层路径依赖：{raw}"))
    return problems


# ---------------------------------------------------------------- 源码扫描


def scan_source_rules(layer: str, rel_path: str, text: str) -> list[tuple[int, str, str]]:
    """返回 [(line, rule, message)]。"""
    rules = SOURCE_RULES.get(layer)
    if not rules:
        return []
    code = mask_rust(text)
    found: list[tuple[int, str, str]] = []
    for rule, pattern, message in rules:
        for match in pattern.finditer(code):
            found.append((line_of(code, match.start()), rule, message))
    return found


def scan_ui_rules(rel_path: str, text: str) -> list[tuple[int, str, str]]:
    """返回 [(line, rule, message)]；规则只在掩码后的代码上匹配。"""
    code = mask_rust(text)
    found: list[tuple[int, str, str]] = []
    for rule, (pattern, message) in UI_RULES.items():
        for match in pattern.finditer(code):
            found.append((line_of(code, match.start()), rule, message))
    return found


# ---------------------------------------------------------------- 基线


class RatchetError(RuntimeError):
    pass


def load_ratchet(path: Path) -> dict:
    if not path.is_file():
        raise RatchetError(f"分层基线文件缺失：{path}")
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as exc:
        raise RatchetError(f"分层基线读取失败：{exc}") from exc
    ui_occ = data.get("ui_occurrences")
    if not isinstance(ui_occ, dict):
        raise RatchetError("分层基线缺少 ui_occurrences 对象")
    for key, value in ui_occ.items():
        if not isinstance(key, str) or not isinstance(value, int) or value < 0:
            raise RatchetError(f"分层基线条目非法：{key}={value!r}")
    return data


def iter_rust_files(root: Path, crate_rel: str) -> list[Path]:
    base = root / crate_rel
    if not base.is_dir():
        return []
    files: list[Path] = []
    for path in base.rglob("*.rs"):
        rel = path.relative_to(root).as_posix()
        if "/target/" in rel:
            continue
        files.append(path)
    return sorted(files)


def scan_repo(root: Path, ratchet: dict) -> tuple[list[str], dict[str, int], int]:
    """返回 (违规列表, 基线命中计数, 扫描文件数)。"""
    violations: list[str] = []
    scanned = 0

    for rel_path in sorted(ALLOWED_WORKSPACE_DEPS):
        path = root / rel_path
        if not path.is_file():
            violations.append(f"{rel_path}: 文件缺失")
            continue
        text = path.read_text(encoding="utf-8")
        scanned += 1
        layer = rel_path.split("/")[1]
        for _, message in check_cargo_deps(rel_path, text):
            violations.append(f"{rel_path}: [cargo-{layer}] {message}")

    for layer, crate_rel in (
        ("core", "crates/core"),
        ("bridge", "crates/bridge"),
        ("cli", "crates/cli"),
        ("web", "crates/web"),
    ):
        for path in iter_rust_files(root, crate_rel):
            rel = path.relative_to(root).as_posix()
            try:
                text = path.read_text(encoding="utf-8")
            except OSError as exc:
                violations.append(f"{rel}: 无法读取：{exc}")
                continue
            scanned += 1
            for line, rule, message in scan_source_rules(layer, rel, text):
                violations.append(f"{rel}:{line}: [{rule}] {message}")

    ui_root = root / "crates/app/src/ui"
    baseline = ratchet["ui_occurrences"]
    counts: dict[str, int] = {}
    if ui_root.is_dir():
        for path in sorted(ui_root.rglob("*.rs")):
            rel = path.relative_to(root).as_posix()
            try:
                text = path.read_text(encoding="utf-8")
            except OSError as exc:
                violations.append(f"{rel}: 无法读取：{exc}")
                continue
            scanned += 1
            occurrences = scan_ui_rules(rel, text)
            by_rule: dict[str, list[tuple[int, str]]] = {}
            for line, rule, message in occurrences:
                by_rule.setdefault(rule, []).append((line, message))
            for rule, items in by_rule.items():
                key = f"{rel}:{rule}"
                counts[key] = len(items)
                allowed = int(baseline.get(key, 0))
                for line, message in items[allowed:]:
                    violations.append(
                        f"{rel}:{line}: [{rule}] {message}（当前 {len(items)} 处 > 基线 {allowed} 处；"
                        "基线只降不涨）"
                    )

    stale = [key for key, limit in sorted(baseline.items()) if counts.get(key, 0) < int(limit)]
    for key in stale:
        print(f"提示：分层基线可下调 {key}：{baseline[key]} → {counts.get(key, 0)}", file=sys.stderr)

    return violations, counts, scanned


# ---------------------------------------------------------------- 自测


def self_test() -> int:
    cases: list[tuple[str, bool]] = []

    def expect(name: str, ok: bool) -> None:
        cases.append((name, ok))

    # Cargo 依赖边界
    core_ok = '[dependencies]\nserde = "1"\n[dev-dependencies]\ntempfile = "3"\n'
    core_bad = '[dependencies]\ngpui-kit = "1.0.0"\n'
    core_bad_path = '[dependencies]\nfullfold-app = { path = "../app" }\n'
    expect("core 仅依赖纯库/第三方放行", not check_cargo_deps("crates/core/Cargo.toml", core_ok))
    expect("core 依赖 gpui-kit 被拦截", bool(check_cargo_deps("crates/core/Cargo.toml", core_bad)))
    expect("core 路径依赖 app 被拦截", bool(check_cargo_deps("crates/core/Cargo.toml", core_bad_path)))
    expect(
        "core 注释里的 gpui-kit 不误报",
        not check_cargo_deps("crates/core/Cargo.toml", '[dependencies]\nserde = "1"\n# 曾与 gpui-kit 对齐\n'),
    )
    expect(
        "bridge 依赖 core 放行",
        not check_cargo_deps("crates/bridge/Cargo.toml", '[dependencies]\nfullfold-core = { path = "../core" }\n'),
    )
    expect(
        "bridge 依赖 app 被拦截",
        bool(check_cargo_deps("crates/bridge/Cargo.toml", '[dependencies]\nfullfold-app = { path = "../app" }\n')),
    )
    expect(
        "cli 依赖 bridge 被拦截",
        bool(check_cargo_deps("crates/cli/Cargo.toml", '[dependencies]\nfullfold-bridge = "0.1.0"\n')),
    )
    expect(
        "cli 依赖 core 放行",
        not check_cargo_deps("crates/cli/Cargo.toml", '[dependencies]\nfullfold-core = { path = "../core" }\n'),
    )
    expect(
        "web 依赖 bridge 被拦截",
        bool(check_cargo_deps("crates/web/Cargo.toml", '[dependencies]\nfullfold-bridge = { path = "../bridge" }\n')),
    )
    expect(
        "web 依赖 app/core 放行",
        not check_cargo_deps(
            "crates/web/Cargo.toml",
            '[dependencies]\nfullfold-app = { path = "../app" }\nfullfold-core = { path = "../core" }\n',
        ),
    )
    core_bad_subtable = '[dependencies.gpui-kit]\nversion = "1.0.0"\n'
    expect(
        "core [dependencies.foo] 表头式依赖 gpui-kit 被拦截",
        bool(check_cargo_deps("crates/core/Cargo.toml", core_bad_subtable)),
    )
    expect(
        "core [dependencies.foo] 表头式路径依赖 app 被拦截",
        bool(check_cargo_deps(
            "crates/core/Cargo.toml",
            '[dependencies.fullfold-app]\npath = "../app"\n',
        )),
    )
    expect(
        "bridge 表头式依赖 fullfold-app 被拦截",
        bool(check_cargo_deps(
            "crates/bridge/Cargo.toml",
            '[target.\'cfg(unix)\'.dependencies.fullfold-app]\npath = "../app"\n',
        )),
    )
    expect(
        "bridge 表头式依赖 fullfold-core 放行",
        not check_cargo_deps(
            "crates/bridge/Cargo.toml",
            '[dependencies.fullfold-core]\npath = "../core"\n',
        ),
    )
    expect(
        "core package 重命名依赖 gpui-kit 被拦截",
        bool(check_cargo_deps(
            "crates/core/Cargo.toml",
            '[dependencies]\nui = { package = "gpui-kit", version = "1.0.0" }\n',
        )),
    )
    expect(
        "cli package 重命名依赖 fullfold-bridge 被拦截",
        bool(check_cargo_deps(
            "crates/cli/Cargo.toml",
            '[dependencies]\nbridge = { package = "fullfold-bridge", path = "../bridge" }\n',
        )),
    )
    expect(
        "bridge package 重命名依赖 fullfold-core 放行",
        not check_cargo_deps(
            "crates/bridge/Cargo.toml",
            '[dependencies]\ncore = { package = "fullfold-core", path = "../core" }\n',
        ),
    )
    expect(
        "表头式 package 重命名依赖 gpui-kit 被拦截",
        bool(check_cargo_deps(
            "crates/core/Cargo.toml",
            '[dependencies.ui]\npackage = "gpui-kit"\nversion = "1.0.0"\n',
        )),
    )

    # 源码层间引用
    expect(
        "core 引用 gpui 被拦截",
        bool(scan_source_rules("core", "crates/core/src/lib.rs", "use gpui_kit::prelude::*;")),
    )
    expect(
        "core 注释/字符串里的 gpui 不误报",
        not scan_source_rules(
            "core",
            "crates/core/src/lib.rs",
            '// use gpui_kit::prelude::*;\nconst S: &str = "https://example.com/rust-gpui-craft";\n',
        ),
    )
    expect(
        "core 引用 fullfold_bridge 被拦截",
        bool(scan_source_rules("core", "crates/core/src/lib.rs", "use fullfold_bridge::Pairing;")),
    )
    expect(
        "bridge 引用 fullfold_app 被拦截",
        bool(scan_source_rules("bridge", "crates/bridge/src/lib.rs", "let _ = fullfold_app::App;")),
    )
    expect(
        "cli 引用 fullfold_bridge 被拦截",
        bool(scan_source_rules("cli", "crates/cli/src/main.rs", "fullfold_bridge::run();")),
    )
    expect(
        "web 引用 fullfold_bridge 被拦截",
        bool(scan_source_rules("web", "crates/web/src/lib.rs", "use fullfold_bridge;")),
    )

    # 界面层边界
    ui = "crates/app/src/ui/page.rs"
    expect(
        "ui 直接写盘被拦截",
        bool(scan_ui_rules(ui, "fn f() { let _ = std::fs::create_dir_all(&dir); }")),
    )
    expect(
        "ui 只读元数据放行",
        not scan_ui_rules(ui, "fn f() { let _ = std::fs::symlink_metadata(&p); }"),
    )
    expect(
        "ui 注释/字符串里的写盘不误报",
        not scan_ui_rules(ui, '// std::fs::remove_file(p)\nlet s = "std::fs::write(p)";\n'),
    )
    expect(
        "ui 直接起命令被拦截",
        bool(scan_ui_rules(ui, 'fn f() { Command::new("open"); }')),
    )
    expect(
        "ui 直接调用平台进程被拦截",
        bool(scan_ui_rules(ui, "crate::platform::process::run_capture();")),
    )
    expect(
        "ui 既有平台壳层只读入口不误报",
        not scan_ui_rules(ui, "crate::platform::shell::open_url(url);"),
    )
    expect(
        "ui 持有具体 Fullfold 后端被拦截",
        bool(scan_ui_rules(ui, "let _ = fullfold_core::Fullfold::open(root);")),
    )
    expect(
        "ui 使用格式化纯函数助手不误报",
        not scan_ui_rules(ui, "let label = crate::fake::fmt_size(bytes);"),
    )
    expect(
        "ui 自建 Bg 执行器被拦截",
        bool(scan_ui_rules(ui, "let bg = Bg::start();")),
    )
    expect(
        "ui 通过 bg 通道收发消息不误报",
        not scan_ui_rules(ui, "self.bg.send(crate::bg::Job::Rescan); let _ = crate::bg::Msg::Done;"),
    )
    expect(
        "ui 直接持久化设置被拦截",
        bool(scan_ui_rules(ui, "crate::settings::save(&self.settings);")),
    )
    expect(
        "ui 仅读写内存设置字段不误报",
        not scan_ui_rules(ui, "self.settings.telemetry_enabled = false;"),
    )
    expect(
        "ui 通过 bg 发任务放行",
        not scan_ui_rules(ui, "self.bg.send(crate::bg::Job::Rescan);"),
    )

    # 基线棘轮：精确到文件+规则，只降不涨
    sample_text = "crate::settings::save(&s);"
    mock = {"ui_occurrences": {f"{ui}:ui-settings-persist": 1}}
    expect(
        "app 自身依赖 gpui-kit 放行、依赖 cli 被拦截",
        not check_cargo_deps("crates/app/Cargo.toml", '[dependencies]\ngpui-kit = "1.0.0"\n')
        and bool(check_cargo_deps("crates/app/Cargo.toml", '[dependencies]\nfullfold-cli = "0.1.0"\n')),
    )
    hits = scan_ui_rules(ui, sample_text)
    key = f"{ui}:ui-settings-persist"
    expect("基线键按文件+规则生成", len(hits) == 1 and key.endswith("ui-settings-persist"))
    expect(
        "基线只作用于登记文件",
        bool(scan_ui_rules("crates/app/src/ui/other.rs", sample_text)),
    )
    # 直接模拟 scan_repo 的基线比较逻辑：超一即违规、持平放行。
    expect("基线持平放行", not (len(hits) > mock["ui_occurrences"][key]))
    expect(
        "基线超标被拦截",
        bool(len(scan_ui_rules(ui, sample_text * 2)) > mock["ui_occurrences"][key]),
    )

    failed = [name for name, ok in cases if not ok]
    for name, ok in cases:
        print(("✓ " if ok else "✗ ") + name)
    if failed:
        print(f"\n自测失败：{len(failed)} 项未通过", file=sys.stderr)
        return 1
    print(f"\n自测通过：{len(cases)} 项分层规则正反用例。")
    return 0


# ---------------------------------------------------------------- 入口


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Fullfold 分层依赖门禁")
    parser.add_argument("--self-test", action="store_true", help="只跑规则正反自测")
    parser.add_argument("--json", action="store_true", help="输出 JSON")
    parser.add_argument("--root", default=str(ROOT), help=argparse.SUPPRESS)
    args = parser.parse_args(argv)

    if args.self_test:
        return self_test()

    root = Path(args.root).resolve()
    try:
        ratchet = load_ratchet(root / RATCHET_REL)
    except RatchetError as exc:
        print(f"✗ {exc}", file=sys.stderr)
        return 2

    violations, counts, scanned = scan_repo(root, ratchet)
    baseline_hits = {
        key: count for key, count in sorted(counts.items())
        if key in ratchet["ui_occurrences"]
    }
    if args.json:
        print(json.dumps({
            "ok": not violations,
            "scanned": scanned,
            "baseline_hits": baseline_hits,
            "violations": violations,
        }, ensure_ascii=False, indent=2))
        return 1 if violations else 0

    if violations:
        for item in violations[:80]:
            print(f"✗ {item}", file=sys.stderr)
        if len(violations) > 80:
            print(f"… 其余 {len(violations) - 80} 项从略", file=sys.stderr)
        print(f"\n分层门禁未通过：{len(violations)} 项越界（扫描 {scanned} 个文件）。", file=sys.stderr)
        return 1
    exceptions = sum(baseline_hits.values())
    print(
        f"分层门禁通过：扫描 {scanned} 个文件，0 项越界，"
        f"基线例外 {len(baseline_hits)} 条 / {exceptions} 处（只降不涨）。"
    )
    for key, count in baseline_hits.items():
        print(f"  - 基线 {key}: {count}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
