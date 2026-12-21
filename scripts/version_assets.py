#!/usr/bin/env python3
"""版本资产登记表检查与一键同步（纯 Python 3 标准库，三端通用）。

发版时最容易漏改的几处版本号集中登记在 `release/version-assets.json`，本脚本
按登记表逐项核对；`--set` 一条命令改完所有联动位置（Cargo.lock 顺带同步，
构建仍可用 `--locked`）。

核对范围：
  1. `Cargo.toml` 的 `workspace.package.version`（唯一版本来源）；
  2. `Cargo.lock` 里全部工作区包（与根 `Cargo.toml` 的 `[workspace] members` 逐一对齐）与来源一致（`--set` 会重新生成 lock）；
  3. Windows 安装器 `packaging/windows/fullfold.iss` 的 AppVersion / AppTag 默认值，
     以及 `.github/workflows/release.yml` 手动触发的默认 tag；
  4. `README.md` / `README.zh-CN.md` 极简更新区：只保留最新一版 4～6 条
     一句话亮点（中文每条含短标题 ≤40 字，最后一条为「其他 / Other」）与
     一行 Releases 历史链接；不再保留旧版本流水账或三层分类嵌套，不得留
     「发布前补写」占位；
  5. `crates/app/src/whats_new.rs` 内置版本亮点的最新条目与版本一致且无占位；
  6. 独立编号的扩展（manifest.json 与 package.json 两处一致）与技能包
     （skills/fullfold/version.json）只做自身一致性登记，不随应用版本联动；
  7. 覆盖兜底：扫描全部 git 跟踪文件，出现当前版本字面量却未登记的位置报红
     （测试夹具等已登记豁免）；
  8. `link_assets`：正文里直接写着 Release 下载直链（`vX.Y.Z` 出现在 URL 中）
     的资产（官网下载按钮），版本必须与当前一致，`--set` 一并改写。

用法：
  python3 scripts/version_assets.py --check       # 门禁：任何不一致即退出 1
  python3 scripts/version_assets.py --set 0.0.6   # 一条命令同步所有联动位置
  python3 scripts/version_assets.py --self-test   # 只跑规则自测（不读仓库数据）

`--set` 先对所有目标做预检，再快照写入并重新生成 `Cargo.lock`（含 `--locked`
复验）；任一步失败会整体回滚到修改前，修复后可直接重跑。同步成功后仍会跑一遍
`--check`：README / whats_new 的「发布前补写」占位与旧版本超行数属于发版前待办，
会让 `--check` 保持红色，但不影响本次同步结果（`--set` 仍退出 0）。
扩展与技能包是独立编号，`--set` 不会改动它们，需要时按各自流程单独升级。

退出码：0 通过（含 --set 同步完成），1 有漂移，2 用法或环境错误
（如缺少 cargo / 登记表损坏 / --set 失败已回滚）。
"""

from __future__ import annotations

import argparse
import json
import re
import shutil
import subprocess
import sys
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
REGISTRY_PATH = "release/version-assets.json"

SEMVER_RE = re.compile(r"^\d+\.\d+\.\d+$")
CARGO_SECTION_RE = re.compile(
    r"^\[workspace\.package\][^\[]*?^version\s*=\s*\"([^\"]+)\"",
    re.MULTILINE | re.DOTALL,
)
WORKSPACE_MEMBERS_RE = re.compile(
    r"^\[workspace\][^\[]*?^members\s*=\s*\[([^\]]*)\]",
    re.MULTILINE | re.DOTALL,
)
PACKAGE_NAME_RE = re.compile(
    r"^\[package\][^\[]*?^name\s*=\s*\"([^\"]+)\"",
    re.MULTILINE | re.DOTALL,
)
VERSION_ITEM_RE = re.compile(r"^- \*\*(\d+\.\d+\.\d+)\*\*")
ISS_APPVERSION_RE = re.compile(r'(#define\s+AppVersion\s+)"[^"]*"')
ISS_APPTAG_RE = re.compile(r'(#define\s+AppTag\s+)"[^"]*"')
RELEASE_WORKFLOW_DEFAULT_RE = re.compile(r"default:\s*'v(\d+\.\d+\.\d+)'")
LINK_VERSION_RE = re.compile(r"v(\d+\.\d+\.\d+)")
PLACEHOLDER_MARKERS = ("（发布前补写", "TODO(release-notes)")
CHANGELOG_ITEM_RE = re.compile(r"^  - \*\*([^*]+)\*\*(.*)$")
RELEASES_URL_MARKER = "https://github.com/Lzjin426/fullfold/releases"
# 英文 README 的日期写法：Dec 12, 2026。
EN_MONTHS = (
    "Jan", "Feb", "Mar", "Apr", "May", "Jun",
    "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
)


class RegistryError(Exception):
    """登记表损坏或缺失。"""


def load_registry(root: Path = ROOT) -> dict:
    path = root / REGISTRY_PATH
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except OSError as error:
        raise RegistryError(f"无法读取 {REGISTRY_PATH}：{error}") from error
    except json.JSONDecodeError as error:
        raise RegistryError(f"{REGISTRY_PATH} 不是合法 JSON：{error}") from error
    for key in ("workspace_crates", "installer", "changelogs", "whats_new", "independent"):
        if key not in data:
            raise RegistryError(f"{REGISTRY_PATH} 缺少字段 {key}")
    return data


def read_text(path: Path) -> str:
    return path.read_text(encoding="utf-8")


def app_version(text: str) -> str:
    match = CARGO_SECTION_RE.search(text)
    if not match:
        raise RegistryError("Cargo.toml 找不到 [workspace.package] version")
    return match.group(1)


def version_tuple(text: str) -> tuple[int, int, int]:
    major, minor, patch = text.split(".")
    return int(major), int(minor), int(patch)


# ---------------------------------------------------------------- changelog


def parse_changelog(text: str, heading: str) -> list[dict] | None:
    """把「Recent updates / 最近更新」解析成版本块；找不到标题返回 None。

    一个版本块 = `- **x.y.z**` 行 + 紧随其后的非空行（子条目），直到下一个版本
    条目或下一个二级标题。空行不计入行数。
    """
    lines = text.splitlines()
    start = None
    for index, line in enumerate(lines):
        if line.strip() == heading:
            start = index + 1
            break
    if start is None:
        return None
    blocks: list[dict] = []
    current: dict | None = None
    for line in lines[start:]:
        if line.startswith("## "):
            break
        match = VERSION_ITEM_RE.match(line)
        if match:
            current = {"version": match.group(1), "lines": [line]}
            blocks.append(current)
        elif current is not None and line.strip():
            current["lines"].append(line)
    return blocks


def changelog_problems(
    blocks: list[dict] | None,
    expected: str,
    label: str,
) -> list[str]:
    """README 极简更新区检查；返回问题清单（空 = 通过）。"""
    if blocks is None:
        return [f"{label}：找不到更新记录标题"]
    if not blocks:
        return [f"{label}：更新记录为空"]
    problems: list[str] = []
    if len(blocks) != 1:
        problems.append(
            f"{label}：更新记录只保留最新一版与 Releases 链接，不保留旧版历史"
            f"（发现 {len(blocks)} 个版本）"
        )
    newest = blocks[0]
    if newest["version"] != expected:
        problems.append(
            f"{label}：最新一节是 {newest['version']}，应等于 workspace 版本 {expected}"
        )
    if any(
        marker in line
        for block in blocks
        for line in block["lines"]
        for marker in PLACEHOLDER_MARKERS
    ):
        problems.append(f"{label}：更新记录仍有「发布前补写」占位")
    zh = label.endswith("zh-CN.md")
    items: list[str] = []
    release_links = 0
    for line in newest["lines"][1:]:
        if line.startswith("  - "):
            match = CHANGELOG_ITEM_RE.match(line)
            if not match or not match.group(2).strip(" \t。.：:"):
                problems.append(
                    f"{label}：更新条目须为「  - **短标题**。一句话」（取消分类嵌套）："
                    f"{line.strip()}"
                )
            else:
                items.append(line)
        elif "[Releases]" in line and RELEASES_URL_MARKER in line:
            release_links += 1
        else:
            problems.append(
                f"{label}：更新区只允许最新版条目与 Releases 链接，发现多余行："
                f"{line.strip()}"
            )
    if release_links != 1:
        problems.append(f"{label}：更新区须有且仅有一行「全部历史更新见 Releases」链接")
    if not 4 <= len(items) <= 6:
        problems.append(
            f"{label}：最新一版需 4～6 条极简亮点（小修并入「其他」），实际 {len(items)} 条"
        )
    for item in items:
        match = CHANGELOG_ITEM_RE.match(item)
        if not match:
            continue
        title, rest = match.group(1), match.group(2)
        plain = (title + rest).strip()
        if zh and len(plain) > 40:
            problems.append(
                f"{label}：中文条目含短标题需 ≤40 字（{len(plain)} 字）：{item.strip()}"
            )
    if items:
        last = CHANGELOG_ITEM_RE.match(items[-1])
        last_title = last.group(1).strip().rstrip(".。") if last else ""
        expected_last = "其他" if zh else "Other"
        if last_title != expected_last:
            problems.append(
                f"{label}：最后一条须为「{expected_last}」合并小修，实际是「{last_title}」"
            )
    return problems


def set_changelog_stub(
    text: str, heading: str, entry: str, footer: str
) -> str:
    """--set 升号时把 README 更新区重置为最新一版的占位块（不再堆叠旧版历史）。"""
    lines = text.splitlines()
    try:
        idx = next(i for i, line in enumerate(lines) if line.strip() == heading)
    except StopIteration as error:
        raise RegistryError(f"找不到更新记录标题 {heading}") from error
    end = next(
        (i for i in range(idx + 1, len(lines)) if lines[i].startswith("## ")),
        len(lines),
    )
    body = [heading, "", entry, "", footer, ""]
    if end < len(lines) and end > idx + 1 and not lines[end - 1].strip():
        pass
    new_lines = lines[:idx] + body + lines[end:]
    result = "\n".join(new_lines)
    if text.endswith("\n"):
        result += "\n"
    return result


def changelog_versions(blocks: list[dict] | None) -> list[str]:
    return [block["version"] for block in blocks] if blocks else []


# ---------------------------------------------------------------- installer


def check_installer(text: str, expected: str) -> list[str]:
    problems: list[str] = []
    appversion = ISS_APPVERSION_RE.search(text)
    apptag = ISS_APPTAG_RE.search(text)
    if not appversion:
        problems.append("fullfold.iss：找不到 #define AppVersion")
    elif appversion.group(0).split('"')[1] != expected:
        problems.append(
            f"fullfold.iss：AppVersion 默认值 {appversion.group(0).split(chr(34))[1]}"
            f" ≠ {expected}"
        )
    if not apptag:
        problems.append("fullfold.iss：找不到 #define AppTag")
    elif apptag.group(0).split('"')[1] != f"v{expected}":
        problems.append(
            f"fullfold.iss：AppTag 默认值 {apptag.group(0).split(chr(34))[1]}"
            f" ≠ v{expected}"
        )
    return problems


def set_installer(text: str, expected: str) -> str:
    text = ISS_APPVERSION_RE.sub(
        lambda m: f'{m.group(1)}"{expected}"', text, count=1
    )
    text = ISS_APPTAG_RE.sub(
        lambda m: f'{m.group(1)}"v{expected}"', text, count=1
    )
    return text


# ---------------------------------------------------------------- release ci


def check_release_workflow(text: str, expected: str) -> list[str]:
    match = RELEASE_WORKFLOW_DEFAULT_RE.search(text)
    if not match:
        return ["release.yml：找不到 workflow_dispatch 的 tag 默认值 default: 'v…'"]
    if match.group(1) != expected:
        return [
            f"release.yml：dispatch 默认 tag v{match.group(1)} ≠ v{expected}"
        ]
    return []


def set_release_workflow(text: str, expected: str) -> str:
    return RELEASE_WORKFLOW_DEFAULT_RE.sub(
        lambda m: f"default: 'v{expected}'", text, count=1
    )


# ---------------------------------------------------------------- lockfile


def lock_block_problem(text: str, crate: str, expected: str) -> str | None:
    pattern = re.compile(
        r'^name = "' + re.escape(crate) + r'"\nversion = "([^"]+)"',
        re.MULTILINE,
    )
    match = pattern.search(text)
    if not match:
        return f"Cargo.lock：找不到 {crate} 条目"
    if match.group(1) != expected:
        return f"Cargo.lock：{crate} 是 {match.group(1)} ≠ {expected}"
    return None


def workspace_member_paths(cargo_text: str) -> list[str]:
    match = WORKSPACE_MEMBERS_RE.search(cargo_text)
    if not match:
        return []
    return re.findall(r'"([^"]+)"', match.group(1))


def package_name(member_toml: str) -> str | None:
    match = PACKAGE_NAME_RE.search(member_toml)
    return match.group(1) if match else None


def check_workspace_crates_alignment(
    root: Path, cargo_text: str, registered: list[str]
) -> list[str]:
    """核对 release/version-assets.json 的 workspace_crates 与 Cargo.toml members 完全对齐。"""
    problems: list[str] = []
    discovered: list[str] = []
    for rel_dir in workspace_member_paths(cargo_text):
        manifest = root / rel_dir / "Cargo.toml"
        try:
            name = package_name(read_text(manifest))
        except OSError as error:
            problems.append(f"{rel_dir}/Cargo.toml：读取失败（{error}）")
            continue
        if not name:
            problems.append(f"{rel_dir}/Cargo.toml：找不到 [package] name")
            continue
        discovered.append(name)
    reg_set = set(registered)
    disc_set = set(discovered)
    missing = sorted(disc_set - reg_set)
    extra = sorted(reg_set - disc_set)
    if missing:
        problems.append(
            f"{REGISTRY_PATH}：workspace_crates 遗漏工作区包 {', '.join(missing)}"
        )
    if extra:
        problems.append(
            f"{REGISTRY_PATH}：workspace_crates 包含不存在的工作区包 {', '.join(extra)}"
        )
    return problems


# ---------------------------------------------------------------- whats_new


def whats_new_problems(text: str, expected: str) -> list[str]:
    problems: list[str] = []
    anchor = text.find("RELEASES: &[Release]")
    if anchor < 0:
        problems.append("whats_new.rs：找不到 RELEASES 常量")
        return problems
    match = re.search(r'version:\s*"([^"]+)"', text[anchor:])
    if not match:
        problems.append("whats_new.rs：RELEASES 里没有任何版本条目")
        return problems
    if match.group(1) != expected:
        problems.append(
            f"whats_new.rs：最新内置版本 {match.group(1)} ≠ {expected}"
            "（发版前要为当前版本补一条亮点）"
        )
    if any(marker in text for marker in PLACEHOLDER_MARKERS):
        problems.append("whats_new.rs：仍有「发布前补写」占位")
    rest = text[anchor + match.start():]
    next_version = re.search(r'version:\s*"', rest[10:])
    block = rest[: 10 + next_version.start()] if next_version else rest
    if not re.search(
        r'kind:\s*Some\(ChangeKind::(?:New|Improved|Fixed|Removed)\)', block
    ):
        problems.append(
            f"whats_new.rs：最新版本 {expected} 的亮点未按「新增 / 改进 / 修复 / 移除」分类"
            "（见 docs/RELEASE-NOTES.md）"
        )
    return problems


def whats_new_insert_stub(text: str, expected: str) -> str:
    anchor = "RELEASES: &[Release] = &[\n"
    index = text.find(anchor)
    if index < 0:
        raise RegistryError("whats_new.rs：找不到 RELEASES 常量插入点")
    stub = (
        "    Release {\n"
        f'        version: "{expected}",\n'
        "        highlights: &[\n"
        "            Highlight {\n"
        '                title: "发布前补写本版亮点",\n'
        '                detail: "（发布前补写本版更新说明）",\n'
        "                kind: Some(ChangeKind::New),\n"
        "            },\n"
        "        ],\n"
        "    },\n"
    )
    point = index + len(anchor)
    return text[:point] + stub + text[point:]


# ---------------------------------------------------------------- coverage scan


def version_literal_re(version: str) -> re.Pattern[str]:
    return re.compile(r"(?<![\d.])" + re.escape(version) + r"(?![\d.])")


def link_asset_problems(rel: str, text: str, expected: str) -> list[str]:
    """下载直链资产：URL 里的 vX.Y.Z 必须全部等于当前版本。"""
    found = set(LINK_VERSION_RE.findall(text))
    if not found:
        return [f"{rel}：登记为版本直链资产，但找不到 vX.Y.Z 下载直链"]
    bad = sorted(v for v in found if v != expected)
    if bad:
        return [
            f"{rel}：下载直链版本 {', '.join(bad)} 与当前 {expected} 不一致"
        ]
    return []


def set_link_versions(text: str, current: str, version: str) -> str:
    """把直链里的 v{current} 全部改写为 v{version}（不动其它版本号）。"""
    return re.sub(
        r"v" + re.escape(current) + r"(?!\d)(?!\.\d)", f"v{version}", text
    )


def plan_link_asset_updates(
    registry: dict, current: str, version: str, texts: dict[str, str]
) -> dict[str, str]:
    """仅改写 link_assets 登记的随桌面版本联动的文件。

    独立编号的扩展离线包直链（如固定指向扩展发布 v0.1.7）不属于
    link_assets，登记在 scan_ignore；桌面端 --set 升号时保持原样。
    """
    planned: dict[str, str] = {}
    for entry in registry.get("link_assets", []):
        rel = entry["path"]
        text = texts[rel]
        if f"v{current}" not in text:
            raise RegistryError(
                f"{rel} 里找不到 v{current} 下载直链，无法同步"
            )
        planned[rel] = set_link_versions(text, current, version)
    return planned


def scan_untracked_mentions(root: Path, expected: str, allowed: set[str]) -> list[str]:
    """git 跟踪文件中出现当前版本字面量、却未登记也未豁免的位置。"""
    result = subprocess.run(
        ["git", "-C", str(root), "ls-files", "-z"],
        capture_output=True,
    )
    if result.returncode != 0:
        raise RegistryError("git ls-files 失败：请在 git 仓库内运行")
    pattern = version_literal_re(expected)
    problems: list[str] = []
    for raw in result.stdout.decode("utf-8", "replace").split("\0"):
        if not raw:
            continue
        if raw in allowed:
            continue
        path = root / raw
        try:
            if path.stat().st_size > 1024 * 1024:
                continue
            text = path.read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError):
            continue
        if pattern.search(text):
            problems.append(
                f"{raw}：出现当前版本 {expected} 却未登记"
                f"（如属测试夹具，请加入 {REGISTRY_PATH} 的 scan_ignore）"
            )
    return problems


# ---------------------------------------------------------------- commands


def run_check(root: Path) -> int:
    print(f"▶ 版本资产登记表：{REGISTRY_PATH}")
    try:
        registry = load_registry(root)
        cargo_text = read_text(root / "Cargo.toml")
        expected = app_version(cargo_text)
    except (RegistryError, OSError) as error:
        print(f"✗ {error}", file=sys.stderr)
        return 2
    if not SEMVER_RE.match(expected):
        print(f"✗ Cargo.toml 版本不是三段式 semver：{expected}", file=sys.stderr)
        return 1

    problems: list[str] = []
    problems.extend(
        check_workspace_crates_alignment(root, cargo_text, registry["workspace_crates"])
    )

    try:
        lock_text = read_text(root / "Cargo.lock")
    except OSError as error:
        print(f"✗ 读取 Cargo.lock 失败（{error}）", file=sys.stderr)
        return 2
    for crate in registry["workspace_crates"]:
        problem = lock_block_problem(lock_text, crate, expected)
        if problem:
            problems.append(problem)

    try:
        installer_text = read_text(root / registry["installer"])
    except OSError as error:
        print(f"✗ 读取 {registry['installer']} 失败（{error}）", file=sys.stderr)
        return 2
    problems.extend(check_installer(installer_text, expected))

    workflow = registry.get("release_workflow")
    if workflow:
        try:
            workflow_text = read_text(root / workflow)
        except OSError as error:
            print(f"✗ 读取 {workflow} 失败（{error}）", file=sys.stderr)
            return 2
        problems.extend(check_release_workflow(workflow_text, expected))

    changelog_lists: dict[str, list[str]] = {}
    for rel in registry["changelogs"]:
        try:
            text = read_text(root / rel)
        except OSError as error:
            print(f"✗ 读取 {rel} 失败（{error}）", file=sys.stderr)
            return 2
        heading = "## 最近更新" if rel.endswith("zh-CN.md") else "## Recent updates"
        blocks = parse_changelog(text, heading)
        problems.extend(changelog_problems(blocks, expected, rel))
        changelog_lists[rel] = changelog_versions(blocks)
    lists = list(changelog_lists.values())
    if len(lists) == 2 and lists[0] != lists[1]:
        problems.append(
            "README.md 与 README.zh-CN.md 的版本清单不一致："
            f"{lists[0]} vs {lists[1]}"
        )

    try:
        whats_new_text = read_text(root / registry["whats_new"])
    except OSError as error:
        print(f"✗ 读取 {registry['whats_new']} 失败（{error}）", file=sys.stderr)
        return 2
    problems.extend(whats_new_problems(whats_new_text, expected))

    link_assets = registry.get("link_assets", [])
    for entry in link_assets:
        try:
            text = read_text(root / entry["path"])
        except OSError as error:
            problems.append(f"{entry['path']}：读取失败（{error}）")
            continue
        problems.extend(link_asset_problems(entry["path"], text, expected))

    allowed = {
        "Cargo.toml",
        "Cargo.lock",
        registry["installer"],
        registry["whats_new"],
        *registry["changelogs"],
        *registry.get("scan_ignore", []),
        REGISTRY_PATH,
        *(entry["path"] for entry in registry["independent"]),
        *(entry["path"] for entry in link_assets),
        *([registry["release_workflow"]] if registry.get("release_workflow") else []),
    }
    for entry in registry["independent"]:
        path = root / entry["path"]
        try:
            data = json.loads(read_text(path))
        except (OSError, json.JSONDecodeError) as error:
            problems.append(f"{entry['path']}：读取失败（{error}）")
            continue
        value = data.get("version")
        if not isinstance(value, str) or not SEMVER_RE.match(value):
            problems.append(f"{entry['path']}：版本不是三段式 semver：{value!r}")

    manifest = root / "extension/public/manifest.json"
    package = root / "extension/package.json"
    try:
        manifest_version = json.loads(read_text(manifest)).get("version")
        package_version = json.loads(read_text(package)).get("version")
        if manifest_version != package_version:
            problems.append(
                f"扩展两处版本不一致：manifest {manifest_version} vs package {package_version}"
            )
    except (OSError, json.JSONDecodeError) as error:
        problems.append(f"扩展版本文件读取失败（{error}）")

    problems.extend(scan_untracked_mentions(root, expected, allowed))

    if problems:
        for problem in problems:
            print(f"✗ {problem}", file=sys.stderr)
        return 1
    print(f"✓ 当前版本 {expected}：Cargo.toml/lock、安装器、两份 README、whats_new 一致")
    print(
        "✓ 独立编号：扩展 "
        f"{manifest_version}（仅登记不联动）、技能包 "
        f"{json.loads(read_text(root / 'skills/fullfold/version.json')).get('version')}"
    )
    print("✓ 覆盖扫描：没有未登记的版本字面量")
    print(f"ℹ 仓库外资产清单见 {registry.get('off_repo', 'docs/RELEASE-ASSETS.md')}")
    return 0


def run_set(root: Path, version: str) -> int:
    if not SEMVER_RE.match(version):
        print(f"✗ 版本号必须是三段式 semver：{version}", file=sys.stderr)
        return 2
    try:
        registry = load_registry(root)
        current = app_version(read_text(root / "Cargo.toml"))
    except (RegistryError, OSError) as error:
        print(f"✗ {error}", file=sys.stderr)
        return 2
    if version == current:
        print(f"✗ 版本已经是 {version}，无需修改", file=sys.stderr)
        return 2
    if shutil.which("cargo") is None:
        print("✗ 找不到 cargo，无法同步 Cargo.lock", file=sys.stderr)
        return 2

    # ---- 预检：全部通过之前不写任何文件，保证失败时不留下半截状态 ----
    planned: dict[Path, str] = {}
    try:
        cargo_path = root / "Cargo.toml"
        cargo_text = read_text(cargo_path)
        if not CARGO_SECTION_RE.search(cargo_text):
            raise RegistryError("Cargo.toml 找不到 [workspace.package] version")
        planned[cargo_path] = CARGO_SECTION_RE.sub(
            lambda m: m.group(0).replace(
                f'version = "{current}"', f'version = "{version}"', 1
            ),
            cargo_text,
            count=1,
        )

        installer_path = root / registry["installer"]
        installer_text = read_text(installer_path)
        if not (
            ISS_APPVERSION_RE.search(installer_text)
            and ISS_APPTAG_RE.search(installer_text)
        ):
            raise RegistryError(
                f"{registry['installer']} 找不到 AppVersion/AppTag 默认值"
            )
        planned[installer_path] = set_installer(installer_text, version)

        whats_new_path = root / registry["whats_new"]
        planned[whats_new_path] = whats_new_insert_stub(
            read_text(whats_new_path), version
        )

        workflow = registry.get("release_workflow")
        if workflow:
            workflow_path = root / workflow
            workflow_text = read_text(workflow_path)
            if not RELEASE_WORKFLOW_DEFAULT_RE.search(workflow_text):
                raise RegistryError(
                    f"{workflow} 找不到 workflow_dispatch 的 tag 默认值"
                )
            planned[workflow_path] = set_release_workflow(workflow_text, version)

        link_texts = {
            entry["path"]: read_text(root / entry["path"])
            for entry in registry.get("link_assets", [])
        }
        for rel, text in plan_link_asset_updates(
            registry, current, version, link_texts
        ).items():
            planned[root / rel] = text

        now = datetime.now(timezone.utc)
        zh_date = now.strftime("%Y-%m-%d")
        en_date = f"{EN_MONTHS[now.month - 1]} {now.day}, {now.year}"
        for rel in registry["changelogs"]:
            path = root / rel
            text = read_text(path)
            heading = "## 最近更新" if rel.endswith("zh-CN.md") else "## Recent updates"
            if heading not in text:
                raise RegistryError(f"{rel}：找不到标题 {heading}")
            if rel.endswith("zh-CN.md"):
                entry = f"- **{version}**（{zh_date}）：（发布前补写本版更新说明）"
                footer = (
                    "全部历史更新见 [Releases]"
                    "(https://github.com/Lzjin426/fullfold/releases)。"
                )
            else:
                entry = (
                    f"- **{version}** ({en_date}): "
                    "TODO(release-notes): summarize this release"
                )
                footer = (
                    "All past updates are on [Releases]"
                    "(https://github.com/Lzjin426/fullfold/releases)."
                )
            planned[path] = set_changelog_stub(text, heading, entry, footer)
    except (RegistryError, OSError) as error:
        print(f"✗ 预检失败，未写入任何文件：{error}", file=sys.stderr)
        return 2

    # ---- 快照 → 写入 → 同步 lock；任一步失败整体回滚，可直接重跑 ----
    lock_path = root / "Cargo.lock"
    snapshot: dict[Path, str | None] = {}
    for path in [*planned, lock_path]:
        snapshot[path] = read_text(path) if path.exists() else None

    def rollback() -> None:
        for path, text in snapshot.items():
            try:
                if text is None:
                    path.unlink(missing_ok=True)
                else:
                    path.write_text(text, encoding="utf-8")
            except OSError:
                pass

    try:
        for path, text in planned.items():
            path.write_text(text, encoding="utf-8")
        print(f"▶ 重新生成 Cargo.lock（{current} → {version}）")
        # 完整 metadata 才会重写 lock（--no-deps 不落锁）；已有 lock 时无需联网。
        sync = subprocess.run(
            ["cargo", "metadata", "--format-version", "1"],
            cwd=root,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
        )
        if sync.returncode != 0:
            print(sync.stderr.strip(), file=sys.stderr)
            raise RegistryError("cargo metadata 失败，Cargo.lock 未同步")
        if not lock_path.exists():
            raise RegistryError("cargo metadata 未生成 Cargo.lock")
        verify = subprocess.run(
            ["cargo", "metadata", "--locked", "--format-version", "1"],
            cwd=root,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
        )
        if verify.returncode != 0:
            print(verify.stderr.strip(), file=sys.stderr)
            raise RegistryError("--locked 校验失败，Cargo.lock 与 Cargo.toml 不一致")
    except (RegistryError, OSError) as error:
        rollback()
        print(f"✗ {error}", file=sys.stderr)
        print("✗ 已回滚到修改前状态；修复问题后可直接重跑 --set", file=sys.stderr)
        return 2

    targets = "Cargo.toml、Cargo.lock、fullfold.iss、两份 README、whats_new"
    if registry.get("release_workflow"):
        targets += "、release.yml dispatch 默认 tag"
    if registry.get("link_assets"):
        targets += "、官网下载直链"
    print(f"✓ 已同步到 {version}：{targets}")
    print("ℹ 扩展与技能包为独立编号，未改动；扩展有变更时单独 bump 并重建 zip")
    print(
        f"ℹ 仓库外资产（商店 listing/截图等）按 "
        f"{registry.get('off_repo', 'docs/RELEASE-ASSETS.md')} 人工核对"
    )
    print("▶ 复跑 --check（正文占位与旧版本裁剪是发版前待办，不影响本次同步结果）")
    if run_check(root) != 0:
        print(
            "ℹ --check 当前为红：补写最新一节正文、把旧版本压到 3 行内后，"
            "python scripts/check.py 才会转绿。",
            file=sys.stderr,
        )
    return 0


# ---------------------------------------------------------------- self-test


def self_test() -> int:
    cases: list[tuple[str, bool, str]] = []

    def expect(name: str, ok: bool, detail: str = "") -> None:
        cases.append((name, ok, detail))

    footer_zh = "全部历史更新见 [Releases](https://github.com/Lzjin426/fullfold/releases)。"
    good_zh = (
        "## 最近更新\n\n"
        "- **0.1.0**（2026-12-01）\n"
        "  - **新增能力**。在正文直接完成新的操作。\n"
        "  - **体验改进**。常用步骤现在更加顺手。\n"
        "  - **问题修复**。修正了一处界面显示异常。\n"
        "  - **其他**。合并若干稳定性小修。\n\n"
        + footer_zh + "\n"
    )
    blocks_zh = parse_changelog(good_zh, "## 最近更新")
    expect(
        "中文极简更新区通过",
        changelog_problems(blocks_zh, "0.1.0", "README.zh-CN.md") == [],
    )
    too_long = good_zh.replace(
        "常用步骤现在更加顺手",
        "常用步骤现在更加顺手而且每一步都更清楚更快更稳更好用更省心更可靠更自然更清爽更明确更简单更完整",
    )
    expect(
        "中文条目超过 40 字报红",
        any(
            "40 字" in p
            for p in changelog_problems(
                parse_changelog(too_long, "## 最近更新"), "0.1.0", "README.zh-CN.md"
            )
        ),
    )
    bad_last = good_zh.replace("**其他**", "**修复**", 1)
    expect(
        "最后一条不是其他报红",
        any(
            "最后一条" in p
            for p in changelog_problems(
                parse_changelog(bad_last, "## 最近更新"), "0.1.0", "README.zh-CN.md"
            )
        ),
    )
    too_few = good_zh.replace("  - **问题修复**。修正了一处界面显示异常。\n", "").replace(
        "  - **其他**。合并若干稳定性小修。\n", ""
    ).replace("  - **体验改进**。常用步骤现在更加顺手。\n", "")
    expect(
        "亮点少于 4 条报红",
        any(
            "4～6" in p
            for p in changelog_problems(
                parse_changelog(too_few, "## 最近更新"), "0.1.0", "README.zh-CN.md"
            )
        ),
    )
    extra_old = good_zh.replace(
        footer_zh, "- **0.0.9**（2026-11-01）：旧版流水账。\n" + footer_zh
    )
    expect(
        "保留旧版本流水账报红",
        any(
            "不保留旧版历史" in p
            for p in changelog_problems(
                parse_changelog(extra_old, "## 最近更新"), "0.1.0", "README.zh-CN.md"
            )
        ),
    )
    missing_link = good_zh.replace(footer_zh + "\n", "")
    expect(
        "缺少 Releases 历史链接报红",
        any(
            "Releases" in p
            for p in changelog_problems(
                parse_changelog(missing_link, "## 最近更新"), "0.1.0", "README.zh-CN.md"
            )
        ),
    )
    nested = good_zh.replace(
        "  - **新增能力**。在正文直接完成新的操作。\n",
        "  - **新增**\n    - **新增能力**。在正文直接完成新的操作。\n",
    )
    expect(
        "取消三层分类嵌套",
        bool(changelog_problems(parse_changelog(nested, "## 最近更新"), "0.1.0", "README.zh-CN.md")),
    )
    placeholder = good_zh.replace("在正文直接完成新的操作", PLACEHOLDER_MARKERS[0] + "说明）", 1)
    expect(
        "最新一节占位报红",
        any(
            "占位" in p
            for p in changelog_problems(
                parse_changelog(placeholder, "## 最近更新"), "0.1.0", "README.zh-CN.md"
            )
        ),
    )
    wrong_latest = changelog_problems(blocks_zh, "0.2.0", "README.zh-CN.md")
    expect("最新版本不一致报红", any("0.1.0" in p for p in wrong_latest))
    expect("缺少标题返回 None", parse_changelog("- **0.1.0** x", "## Recent updates") is None)

    good_en = (
        "## Recent updates\n\n"
        "- **0.1.0** (Dec 1, 2026)\n"
        "  - **New ability.** Do the new thing in the article.\n"
        "  - **Better flow.** Common steps are smoother.\n"
        "  - **Fixes.** Fixed a display issue.\n"
        "  - **Other.** Combined minor stability fixes.\n\n"
        "All past updates are on [Releases](https://github.com/Lzjin426/fullfold/releases).\n"
    )
    blocks_en = parse_changelog(good_en, "## Recent updates")
    expect(
        "英文极简更新区通过",
        changelog_problems(blocks_en, "0.1.0", "README.md") == [],
    )
    stub = set_changelog_stub(
        "## Recent updates\n\n- **0.0.9** (Nov 1, 2026): old.\n\n## License\n",
        "## Recent updates",
        "- **0.1.0** (Dec 1, 2026): TODO(release-notes): summarize this release",
        "All past updates are on [Releases](https://github.com/Lzjin426/fullfold/releases).",
    )
    expect(
        "--set 重置更新区不再保留旧历史",
        "0.0.9" not in stub and "0.1.0" in stub and stub.count("## ") == 2,
    )

    iss = '#ifndef AppVersion\n  #define AppVersion "0.0.2"\n#endif\n#ifndef AppTag\n  #define AppTag "v0.0.2"\n#endif\n'
    expect("iss 旧版本报红", check_installer(iss, "0.0.3") != [])
    updated = set_installer(iss, "0.0.3")
    expect("iss 同步后通过", check_installer(updated, "0.0.3") == [])
    expect("iss 同步保留结构", '#ifndef AppVersion' in updated and '#define AppTag "v0.0.3"' in updated)

    workflow = (
        "on:\n  workflow_dispatch:\n    inputs:\n      tag:\n"
        "        default: 'v0.0.2'\n"
    )
    expect("release.yml 旧默认 tag 报红", check_release_workflow(workflow, "0.0.3") != [])
    expect(
        "release.yml 同步后通过",
        check_release_workflow(set_release_workflow(workflow, "0.0.3"), "0.0.3") == [],
    )
    expect("release.yml 缺默认值报红", check_release_workflow("inputs: []\n", "0.0.3") != [])

    lock = (
        '[[package]]\nname = "fullfold-app"\nversion = "0.0.5"\n\n'
        '[[package]]\nname = "fullfold-core"\nversion = "0.0.5"\n\n'
        '[[package]]\nname = "fullfold-web"\nversion = "0.0.5"\n'
    )
    expect("lock 命中版本", lock_block_problem(lock, "fullfold-app", "0.0.5") is None)
    expect("lock 命中 fullfold-web", lock_block_problem(lock, "fullfold-web", "0.0.5") is None)
    expect("lock 版本漂移报红", lock_block_problem(lock, "fullfold-core", "0.0.6") is not None)
    expect("lock 缺条目报红", lock_block_problem(lock, "fullfold-cli", "0.0.5") is not None)
    sample_ws = '[workspace]\nmembers = ["crates/core", "crates/web"]\n'
    expect(
        "workspace members 解析",
        workspace_member_paths(sample_ws) == ["crates/core", "crates/web"],
    )
    expect(
        "package name 解析",
        package_name('[package]\nname = "fullfold-web"\nversion.workspace = true\n') == "fullfold-web",
    )

    web = 'href="https://github.com/o/r/releases/download/v0.0.5/Fullfold-v0.0.5-macos.dmg"'
    expect("官网直链版本一致", link_asset_problems("w", web, "0.0.5") == [])
    expect("官网直链版本漂移报红", link_asset_problems("w", web, "0.0.6") != [])
    expect("官网直链缺失报红", link_asset_problems("w", "no links here", "0.0.5") != [])
    web_updated = set_link_versions(web, "0.0.5", "0.0.6")
    expect(
        "官网直链同步替换全部出现",
        "v0.0.6" in web_updated and "v0.0.5" not in web_updated,
    )
    expect(
        "官网直链同步后通过检查",
        link_asset_problems("w", web_updated, "0.0.6") == [],
    )
    web_zip = (
        'href="https://github.com/o/r/releases/download/v0.0.5/'
        'fullfold-extension-chromium-v0.0.5.zip"'
    )
    web_zip_updated = set_link_versions(web_zip, "0.0.5", "0.0.6")
    expect(
        "官网直链同步替换带 .zip 文件名的版本",
        "v0.0.5" not in web_zip_updated
        and link_asset_problems("w", web_zip_updated, "0.0.6") == [],
    )
    fixed_ext_rel = "crates/app/src/extension_version.rs"
    fixed_ext_zip = (
        'href="https://github.com/o/r/releases/download/v0.1.7/'
        'fullfold-extension-chromium-v0.1.7.zip"'
    )
    desktop_link = (
        'href="https://github.com/o/r/releases/download/v0.1.7/'
        'Fullfold-v0.1.7-macos-arm64.dmg"'
    )
    desktop_release_registry = {
        "link_assets": [{"path": "website/index.html"}],
        "scan_ignore": [fixed_ext_rel],
    }
    desktop_planned = plan_link_asset_updates(
        desktop_release_registry,
        "0.1.7",
        "0.1.8",
        {"website/index.html": desktop_link, fixed_ext_rel: fixed_ext_zip},
    )
    expect(
        "仅桌面发版不改扩展 zip 链接",
        "v0.1.8" in desktop_planned["website/index.html"]
        and fixed_ext_rel not in desktop_planned
        and "v0.1.7/fullfold-extension-chromium-v0.1.7.zip" in fixed_ext_zip,
    )

    pattern = version_literal_re("0.0.5")
    expect("字面量扫描命中 v0.0.5", pattern.search("Fullfold-v0.0.5-windows.zip") is not None)
    expect("字面量扫描放过 10.0.5", pattern.search("10.0.5") is None)
    expect("字面量扫描放过 0.0.50", pattern.search("0.0.50") is None)

    whats = (
        'pub const RELEASES: &[Release] = &[\n'
        '    Release {\n'
        '        version: "0.0.5",\n'
        '        highlights: &[Highlight { title: "标题", detail: "说明", kind: Some(ChangeKind::New) }],\n'
        '    },\n'
        '];\n'
    )
    expect("whats_new 版本一致", whats_new_problems(whats, "0.0.5") == [])
    expect("whats_new 版本漂移报红", whats_new_problems(whats, "0.0.6") != [])
    uncat = whats.replace("kind: Some(ChangeKind::New)", "kind: None")
    expect(
        "whats_new 最新版未分类报红",
        any("分类" in p for p in whats_new_problems(uncat, "0.0.5")),
    )
    stub = whats_new_insert_stub(whats, "0.0.6")
    expect("whats_new 插入占位后报红", any("占位" in p for p in whats_new_problems(stub, "0.0.6")))
    expect("whats_new 插入后最新版本命中", 'version: "0.0.6"' in stub)
    expect("whats_new 占位带分类", "kind: Some(ChangeKind::New)" in stub)

    failed = [case for case in cases if not case[1]]
    for name, ok, detail in cases:
        print(("✓ " if ok else "✗ ") + name + ("" if ok else f"（{detail}）"))
    if failed:
        print(f"\n✗ 版本资产规则自测失败：{len(failed)} 项", file=sys.stderr)
        return 1
    print(f"\n✓ 版本资产规则自测全部通过（{len(cases)} 项）")
    return 0


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Fullfold 版本资产登记表检查 / 同步")
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--check", action="store_true", help="核对全部登记位置（默认）")
    group.add_argument("--set", metavar="X.Y.Z", help="一条命令同步所有联动位置")
    group.add_argument("--self-test", action="store_true", help="只跑规则自测")
    args = parser.parse_args(argv)
    if args.self_test:
        return self_test()
    if args.set is not None:
        return run_set(ROOT, args.set.strip())
    return run_check(ROOT)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
