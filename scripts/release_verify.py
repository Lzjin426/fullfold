#!/usr/bin/env python3
"""Fullfold 发版成品自检（纯 Python 3 标准库，Windows / macOS / Linux 通用）。

在打包完成、发布公开之前核对最终产物，拦截「代码对但包错」：关键线上地址未编入最终二进制、
发版文案缺失或为空、资产名称/数量不符、SHA256SUMS 缺失或与文件不一致。

校验项：
  1. 关键线上地址（单一真相源取自源码，不硬编码猜测）必须真实出现在最终二进制中：
     反馈端点 endpoint_defaults.rs / 更新中转与回退 update.rs / 遥测 telemetry.rs /
     官网与项目地址 update.rs / Releases 地址 whats_new.rs。桌面端二进制校验全部适用
     地址；fullfold-cli 只校验 crates/core/ 拥有的地址子集（按来源路径自动推导）。
     反馈地址按构建上下文计算（--profile + --feedback-endpoint/环境变量）：非空覆盖值
     优先且不要求默认地址，正式 dist/release 无覆盖要求默认地址，dev 无覆盖不要求。
  2. 扩展升号红线：相对上一个发布 tag（按版本排序，排除目标 tag/HEAD）extension/ 有
     改动时，manifest.json / package.json / package-lock.json 版本必须同步递增；
     git 历史不可用或无上一个 tag 时输出醒目警告而非静默通过。
  3. 发版说明（--notes-file 或 --notes）必须存在、非空、含当前 tag（完整 dist 校验缺省必填）；
  4. 资产清单：按 tag 校验命名（Windows 安装器+便携 zip、macOS arm64/x86_64 dmg、
     Linux tar.gz、可选扩展 zip）、数量、SHA256SUMS.txt 存在且逐项一致、无未知文件；
  5. 平台感知：在本机默认只要求本机平台资产，其它平台缺省时给出清晰说明而不误报；
     发版流水线用 --platforms all 要求三端齐全；打包阶段可用 --partial 只校验已产出的资产。

用法：
  python3 scripts/release_verify.py --self-test
  python3 scripts/release_verify.py --tag v1.2.3 --profile dist --binary path/to/fullfold.exe --cli-binary path/to/fullfold-cli
  python3 scripts/release_verify.py --tag v1.2.3 --dist dist/v1.2.3 --partial
  python3 scripts/release_verify.py --tag v1.2.3 --check-extension-bump
  python3 scripts/release_verify.py --tag v1.2.3 --dist release-assets --profile dist --platforms all --notes-file release-notes.md [--require-extension]

退出码：0 通过，1 校验失败，2 用法/环境错误。
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path
from urllib.parse import urlsplit

ROOT = Path(__file__).resolve().parent.parent
CHECKSUM_FILE = "SHA256SUMS.txt"
TAG_RE = re.compile(r"^v?\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?$")
CARGO_VERSION_RE = re.compile(
    r"^\[workspace\.package\][^\[]*?^version\s*=\s*\"([^\"]+)\"",
    re.MULTILINE | re.DOTALL,
)

# (展示名, 源码相对路径, 常量名)。顺序即报告顺序。
FEEDBACK_LABEL = "反馈服务默认地址"
ENDPOINT_SOURCES = (
    (FEEDBACK_LABEL, "crates/app/src/feedback/endpoint_defaults.rs", "DEFAULT_RELEASE_ENDPOINT"),
    ("更新检查中转地址", "crates/app/src/update.rs", "RELAY_API"),
    ("更新检查回退地址", "crates/app/src/update.rs", "DEFAULT_API"),
    ("匿名遥测地址", "crates/core/src/telemetry.rs", "DEFAULT_ENDPOINT"),
    ("官网地址", "crates/app/src/update.rs", "WEBSITE_URL"),
    ("项目地址", "crates/app/src/update.rs", "PROJECT_URL"),
    ("Releases 地址", "crates/app/src/whats_new.rs", "RELEASES_URL"),
)
CORE_SOURCE_PREFIX = "crates/core/"
# fullfold-cli 不链接桌面端专用的遥测模块（见 crates/core/src/telemetry.rs 模块注释），
# 实测 debug/quick/dist CLI 二进制都不含该常量；其余 crates/core/ 地址默认同时要求 CLI 编入。
CLI_EXCLUDED_CORE_ENDPOINTS = {("crates/core/src/telemetry.rs", "DEFAULT_ENDPOINT")}
BUILD_PROFILES = ("dist", "release", "dev")
BINARY_ROLES = ("app", "cli")
# 事故版本标签：拆分字面量，避免 version_assets 的当前版本字面量兜底扫描误报自测夹具。
INCIDENT_BASE_TAG = "v" + ".".join(["0", "1", "6"])
INCIDENT_TAG = "v" + ".".join(["0", "1", "7"])
EXTENSION_DIR = "extension"
EXTENSION_VERSION_FILES = (
    ("manifest", "extension/public/manifest.json"),
    ("package", "extension/package.json"),
    ("lock", "extension/package-lock.json"),
)
EXTENSION_VERSION_LABELS = (
    ("manifest.json", "manifest"),
    ("package.json", "package"),
    ("package-lock.json (version)", "lock_root"),
    ('package-lock.json (packages[""].version)', "lock_pkg"),
)
EXTENSION_VERSION_RE = re.compile(r"^\d+\.\d+\.\d+$")

PLATFORM_ASSETS = {
    "windows": (
        "Fullfold-{tag}-windows-x64-setup.exe",
        "Fullfold-{tag}-windows-x64.zip",
    ),
    "macos": (
        "Fullfold-{tag}-macos-arm64.dmg",
        "Fullfold-{tag}-macos-x86_64.dmg",
    ),
    "linux": (
        "Fullfold-{tag}-linux-x86_64.tar.gz",
    ),
}
PLATFORM_LABELS = {"windows": "Windows", "macos": "macOS", "linux": "Linux"}
EXTENSION_ASSET = "fullfold-extension-chromium-{tag}.zip"


def normalize_tag(raw: str) -> str | None:
    value = raw.strip()
    if not TAG_RE.match(value):
        return None
    return value if value.startswith("v") else "v" + value


def default_tag(root: Path = ROOT) -> str | None:
    cargo = root / "Cargo.toml"
    try:
        text = cargo.read_text(encoding="utf-8")
    except OSError:
        return None
    match = CARGO_VERSION_RE.search(text)
    return f"v{match.group(1)}" if match else None


def platform_for_sys(value: str) -> str | None:
    if value.startswith("win"):
        return "windows"
    if value == "darwin":
        return "macos"
    if value.startswith("linux"):
        return "linux"
    return None


def expected_asset_names(tag: str) -> dict[str, tuple[str, ...]]:
    return {
        platform: tuple(name.format(tag=tag) for name in names)
        for platform, names in PLATFORM_ASSETS.items()
    }


def extension_asset_name(tag: str) -> str:
    return EXTENSION_ASSET.format(tag=tag)


# ---------------------------------------------------------------- 端点抽取


def extract_const_url(text: str, name: str) -> str | None:
    pattern = re.compile(
        r"(?:pub(?:\([^)]*\))?\s+)?const\s+"
        + re.escape(name)
        + r"\s*:\s*&(?:'static\s+)?str\s*=\s*\"([^\"]+)\""
    )
    match = pattern.search(text)
    return match.group(1) if match else None


def extract_expected_endpoints(root: Path = ROOT) -> tuple[dict[str, str], list[str]]:
    endpoints: dict[str, str] = {}
    errors: list[str] = []
    for label, rel_path, const in ENDPOINT_SOURCES:
        path = root / rel_path
        try:
            text = path.read_text(encoding="utf-8")
        except OSError as exc:
            errors.append(f"读取端点真相源失败 {rel_path}: {exc}")
            continue
        value = extract_const_url(text, const)
        if not value:
            errors.append(f"{rel_path} 找不到常量 {const}（端点单一真相源发生变化，请同步 release_verify.py）")
            continue
        if not value.startswith(("https://", "http://")):
            errors.append(f"{rel_path} 的 {const} 不是合法 URL：{value!r}")
            continue
        endpoints[label] = value
    return endpoints, errors


# x86_64 macOS 在 dist 优化下把 URL 等长字面量拆成多条 8 字节 movabs 立即数，
# 块与块之间夹着指令操作码，连续字节扫描会假阴性。
ENDPOINT_CHUNK_SIZE = 8
# 至少需要 2 个完整块（needle >= 16 字节）才启用分块回退；单块匹配近似于任意
# 8 字节碰巧出现，阈值过低会放大假阳性。
MIN_ENDPOINT_CHUNKS = 2


def chunked_needle_parts(needle: bytes) -> list[bytes] | None:
    """把 needle 切成完整的 8 字节块供分块回退匹配；不满足安全前提返回 None。

    只取完整 8 字节块，不足 8 字节的尾部剔除：短块熵低、易在无关二进制里碰巧命中，
    且 movabs 立即数本身按 8 字节对齐存放，完整块已覆盖 URL 主体。若去重后的完整块
    少于 2 个（needle 过短或高度重复），回退不可靠，返回 None 保持原判定。
    """
    if len(needle) < ENDPOINT_CHUNK_SIZE * MIN_ENDPOINT_CHUNKS:
        return None
    parts: list[bytes] = []
    for offset in range(0, len(needle) - ENDPOINT_CHUNK_SIZE + 1, ENDPOINT_CHUNK_SIZE):
        part = needle[offset:offset + ENDPOINT_CHUNK_SIZE]
        if part not in parts:
            parts.append(part)
    if len(parts) < MIN_ENDPOINT_CHUNKS:
        return None
    return parts


def _missing_after_chunk_scan(
    path: Path, candidates: dict[bytes, list[bytes]]
) -> set[bytes]:
    """流式检查候选 needle 的全部 8 字节块是否都出现；返回仍缺失的 needle。"""
    remaining = {needle: set(parts) for needle, parts in candidates.items()}
    overlap = ENDPOINT_CHUNK_SIZE - 1
    tail = b""
    with path.open("rb") as handle:
        while True:
            chunk = handle.read(1 << 20)
            if not chunk:
                break
            window = tail + chunk
            for needle in list(remaining):
                parts = remaining[needle]
                for part in list(parts):
                    if part in window:
                        parts.discard(part)
                if not parts:
                    del remaining[needle]
            if not remaining:
                break
            tail = window[-overlap:] if overlap else b""
    return set(remaining)


def file_contains_all(path: Path, needles: list[bytes]) -> tuple[list[bytes], list[bytes]]:
    """流式检查二进制是否包含全部字节串；返回 (找到, 缺失)。

    先做连续字节扫描；对连续扫描未命中的 needle，若满足 chunked_needle_parts 的安全
    前提，则回退到「全部完整 8 字节块都出现」的分块匹配（兼容 x86_64 macOS 的分块
    字面量）；缺任一块、或过短不可安全分块时仍判缺失。
    """
    if not needles:
        return [], []
    remaining = set(needles)
    overlap = max(len(item) for item in needles) - 1
    tail = b""
    with path.open("rb") as handle:
        while True:
            chunk = handle.read(1 << 20)
            if not chunk:
                break
            window = tail + chunk
            for needle in list(remaining):
                if needle in window:
                    remaining.remove(needle)
            if not remaining:
                break
            tail = window[-overlap:] if overlap else b""
    if remaining:
        candidates: dict[bytes, list[bytes]] = {}
        for needle in remaining:
            parts = chunked_needle_parts(needle)
            if parts is not None:
                candidates[needle] = parts
        if candidates:
            still_missing = _missing_after_chunk_scan(path, candidates)
            remaining -= set(candidates) - still_missing
    found = [item for item in needles if item not in remaining]
    missing = [item for item in needles if item in remaining]
    return found, missing


def verify_binary_endpoints(
    binary: Path,
    endpoints: dict[str, str],
    *,
    allow_empty: bool = False,
) -> list[str]:
    if not binary.is_file():
        return [f"二进制不存在：{binary}"]
    if not endpoints:
        if allow_empty:
            return []
        return ["没有可校验的端点（源码真相源抽取失败）"]
    needles = [value.encode("utf-8") for value in endpoints.values()]
    try:
        _, missing = file_contains_all(binary, needles)
    except OSError as exc:
        return [f"读取二进制失败 {binary}: {exc}"]
    errors: list[str] = []
    missing_text = {item.decode("utf-8") for item in missing}
    for label, url in endpoints.items():
        if url in missing_text:
            errors.append(f"{binary} 缺少关键线上地址（{label}）：{url}")
    return errors


def expected_endpoints_for_role(
    endpoints: dict[str, str],
    role: str,
    *,
    sources: tuple[tuple[str, str, str], ...] = ENDPOINT_SOURCES,
    excluded_core: set[tuple[str, str]] | None = None,
) -> dict[str, str]:
    """按二进制角色计算源码真相源中应编入的地址。

    app：桌面端二进制要求全部适用地址；cli：只要求来源路径位于 crates/core/ 的地址子集
    （按 ENDPOINT_SOURCES 自动推导，不写死数量），其中桌面端专用的 core 地址（遥测）除外。
    """
    if role == "app":
        return dict(endpoints)
    if role != "cli":
        raise ValueError(f"unknown binary role: {role}")
    exclusions = CLI_EXCLUDED_CORE_ENDPOINTS if excluded_core is None else excluded_core
    by_label = {label: (rel_path, const) for label, rel_path, const in sources}
    selected: dict[str, str] = {}
    for label, url in endpoints.items():
        entry = by_label.get(label)
        if entry is None:
            continue
        rel_path, const = entry
        if rel_path.startswith(CORE_SOURCE_PREFIX) and (rel_path, const) not in exclusions:
            selected[label] = url
    return selected


def valid_feedback_endpoint(raw: str) -> bool:
    value = raw.strip()
    if not value or any(ch.isspace() for ch in value):
        return False
    try:
        parsed = urlsplit(value)
        hostname = parsed.hostname
    except ValueError:
        return False
    return parsed.scheme.lower() in ("http", "https") and bool(parsed.netloc) and bool(hostname)


def resolve_app_endpoints(
    endpoints: dict[str, str],
    *,
    profile: str = "dist",
    feedback_override: str | None = None,
) -> tuple[dict[str, str], list[str], list[str]]:
    """按构建档与覆盖地址计算桌面端二进制应编入的地址（返回 endpoints, errors, notes）。

    非空覆盖值（打包/校验时的 FULLFOLD_FEEDBACK_ENDPOINT）优先于默认地址，且要求被编入的是
    覆盖值而不是默认地址；正式 release/dist 且无覆盖时要求默认地址；dev 档且无覆盖时不要求
    反馈地址，其余适用地址仍校验。
    """
    errors: list[str] = []
    notes: list[str] = []
    app_endpoints = dict(endpoints)
    if profile not in BUILD_PROFILES:
        errors.append(
            f"未知构建档 {profile!r}（可选：{', '.join(BUILD_PROFILES)}）"
        )
        return app_endpoints, errors, notes
    override = (feedback_override or "").strip()
    if override:
        if not valid_feedback_endpoint(override):
            errors.append(
                f"FULLFOLD_FEEDBACK_ENDPOINT 不是合法 http/https URL：{override!r}"
            )
            return app_endpoints, errors, notes
        app_endpoints[FEEDBACK_LABEL] = override
        notes.append(
            f"{profile} 档使用 FULLFOLD_FEEDBACK_ENDPOINT 覆盖反馈地址：{override}"
            "（不要求编入默认反馈地址）"
        )
    elif profile == "dev":
        app_endpoints.pop(FEEDBACK_LABEL, None)
        notes.append("dev 档构建不要求编入反馈服务地址（其余适用地址仍校验）")
    else:
        notes.append(f"{profile} 档构建未覆盖反馈地址，要求编入默认反馈地址")
    return app_endpoints, errors, notes


# ---------------------------------------------------------------- 发版说明


def verify_notes(text: str, tag: str) -> list[str]:
    errors: list[str] = []
    stripped = text.strip()
    if not stripped:
        return ["发版说明为空，拒绝发布"]
    if len(stripped) < 20:
        errors.append("发版说明过短（少于 20 个字符），拒绝发布")
    if tag not in text:
        errors.append(f"发版说明未包含当前版本标签 {tag}")
    return errors


# ---------------------------------------------------------------- 资产与校验和


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def parse_checksums(text: str) -> tuple[dict[str, str], list[str]]:
    listed: dict[str, str] = {}
    errors: list[str] = []
    line_re = re.compile(r"^([0-9a-fA-F]{64}) [ *](.+)$")
    for line_no, raw_line in enumerate(text.splitlines(), start=1):
        line = raw_line.strip()
        if not line:
            continue
        match = line_re.match(line)
        if not match:
            errors.append(f"{CHECKSUM_FILE}:{line_no} 格式非法：{raw_line}")
            continue
        digest, name = match.group(1).lower(), match.group(2)
        if "/" in name or "\\" in name or name in (".", "..") or name == CHECKSUM_FILE:
            errors.append(f"{CHECKSUM_FILE}:{line_no} 文件名非法：{name}")
            continue
        if name in listed:
            errors.append(f"{CHECKSUM_FILE}:{line_no} 重复登记：{name}")
            continue
        listed[name] = digest
    if not listed:
        errors.append(f"{CHECKSUM_FILE} 为空")
    return listed, errors


def verify_dist(
    dist: Path,
    tag: str,
    selected_platforms: list[str] | None,
    *,
    partial: bool,
    require_extension: bool,
    host: str | None,
) -> tuple[list[str], list[str]]:
    """返回 (errors, notes)。selected_platforms=None 表示使用 host 平台。"""
    errors: list[str] = []
    notes: list[str] = []
    if not dist.is_dir():
        return [f"dist 目录不存在：{dist}"], notes
    entries = sorted(dist.iterdir())
    subdirs = [entry.name for entry in entries if not entry.is_file()]
    if subdirs:
        errors.append(f"dist 目录下存在未识别子目录：{', '.join(subdirs)}")
    files = {entry.name: entry for entry in entries if entry.is_file()}
    artifact_files = {name: path for name, path in files.items() if name != CHECKSUM_FILE}

    checksum_path = files.get(CHECKSUM_FILE)
    listed: dict[str, str] = {}
    if checksum_path is None:
        errors.append(f"缺少 {CHECKSUM_FILE}（必须覆盖全部资产）")
    else:
        listed, parse_errors = parse_checksums(checksum_path.read_text(encoding="utf-8"))
        errors.extend(parse_errors)
        for name, digest in sorted(listed.items()):
            path = artifact_files.get(name)
            if path is None:
                errors.append(f"{CHECKSUM_FILE} 登记的资产不存在：{name}")
                continue
            actual = sha256_file(path)
            if actual != digest:
                errors.append(f"{name} SHA256 不一致：清单 {digest}，实际 {actual}")
        for name in sorted(artifact_files):
            if name not in listed:
                errors.append(f"资产未登记在 {CHECKSUM_FILE}：{name}")

    names_by_platform = expected_asset_names(tag)
    valid_desktop = {name for names in names_by_platform.values() for name in names}
    ext_name = extension_asset_name(tag)
    for name in sorted(artifact_files):
        if name not in valid_desktop and name != ext_name:
            errors.append(
                f"资产名称不符合当前 tag {tag} 的登记命名（或多余文件）：{name}"
            )

    selected = selected_platforms
    if selected is None:
        if host in PLATFORM_ASSETS:
            selected = [host]
        else:
            errors.append(
                f"无法识别当前平台 {host!r}，请显式传 --platforms windows,macos,linux"
            )
            selected = []
    if selected is not None:
        invalid = [item for item in selected if item not in PLATFORM_ASSETS]
        if invalid:
            errors.append(f"--platforms 含未知平台：{', '.join(invalid)}")
            selected = [item for item in selected if item in PLATFORM_ASSETS]

    if partial:
        if not artifact_files:
            errors.append("dist 目录没有可校验的成品资产")
        if require_extension and ext_name not in artifact_files:
            errors.append(f"缺少扩展资产：{ext_name}")
        notes.append("partial 模式：只核对已提供资产的命名/数量/校验和，不要求补齐其它平台资产")
    elif selected is not None:
        required = {name for platform in selected for name in names_by_platform[platform]}
        if require_extension:
            required.add(ext_name)
        missing = sorted(required - set(artifact_files))
        if missing:
            errors.append("缺少必须资产：" + ", ".join(missing))
        for platform in PLATFORM_ASSETS:
            if platform in selected:
                continue
            platform_present = any(name in artifact_files for name in names_by_platform[platform])
            label = PLATFORM_LABELS[platform]
            if platform_present:
                notes.append(f"检测到 {label} 资产并已校验命名与校验和（非当前必需平台）")
            else:
                notes.append(
                    f"{label} 资产未提供（本机 {host or '未知'} 不要求；发版流水线请传 --platforms all）"
                )
        if not require_extension and ext_name not in artifact_files:
            notes.append("未要求扩展资产（仅桌面发布时属正常）")

    return errors, notes


# ---------------------------------------------------------------- 扩展版本升号红线


def parse_extension_versions(
    manifest_text: str,
    package_text: str,
    lock_text: str,
) -> tuple[dict[str, str], list[str]]:
    """解析扩展三处版本号（manifest / package / package-lock 根与 packages[""]）。"""
    errors: list[str] = []
    versions: dict[str, str] = {}

    def check_version(label: str, raw: object) -> str | None:
        if not isinstance(raw, str) or not raw.strip():
            errors.append(f"{label} 缺少字符串 version 字段")
            return None
        value = raw.strip()
        if not EXTENSION_VERSION_RE.match(value):
            errors.append(f"{label} 的 version = {value!r} 不是「数字.数字.数字」三段式")
            return None
        return value

    for name, raw_text in (
        ("manifest", manifest_text),
        ("package", package_text),
        ("lock", lock_text),
    ):
        try:
            data = json.loads(raw_text)
        except json.JSONDecodeError as exc:
            errors.append(f"extension {name} JSON 解析失败：{exc}")
            continue
        if not isinstance(data, dict):
            errors.append(f"extension {name} 顶层必须是对象")
            continue
        if name == "manifest":
            value = check_version("manifest.json", data.get("version"))
            if value:
                versions["manifest"] = value
        elif name == "package":
            value = check_version("package.json", data.get("version"))
            if value:
                versions["package"] = value
        else:
            root_value = check_version("package-lock.json (version)", data.get("version"))
            packages = data.get("packages")
            nested = packages.get("") if isinstance(packages, dict) else None
            nested_raw = nested.get("version") if isinstance(nested, dict) else None
            nested_value = check_version(
                'package-lock.json (packages[""].version)', nested_raw
            )
            if root_value:
                versions["lock_root"] = root_value
            if nested_value:
                versions["lock_pkg"] = nested_value
    return versions, errors


def evaluate_extension_version_bump(
    changed_files: list[str],
    previous_versions: dict[str, str],
    current_versions: dict[str, str],
) -> list[str]:
    """extension/ 有改动时要求三处版本号相对上一个发布 tag 严格递增。"""
    changed = sorted(
        name for name in changed_files
        if name == EXTENSION_DIR or name.startswith(EXTENSION_DIR + "/")
    )
    if not changed:
        return []
    not_bumped: list[str] = []
    for label, key in EXTENSION_VERSION_LABELS:
        prev = previous_versions.get(key)
        cur = current_versions.get(key)
        if not prev or not cur:
            not_bumped.append(f"{label} 缺少可比版本（{prev!r} → {cur!r}）")
            continue
        prev_tuple = tuple(int(part) for part in prev.split("."))
        cur_tuple = tuple(int(part) for part in cur.split("."))
        if cur_tuple <= prev_tuple:
            not_bumped.append(f"{label} {prev} → {cur}")
    if not not_bumped:
        return []
    return [
        f"extension/ 相对上一个发布 tag 有 {len(changed)} 个文件改动，"
        "但插件版本未相对上一个 tag 递增："
        + "；".join(not_bumped)
        + "。必须在 manifest.json / package.json / package-lock.json 同步 patch +1，"
        f"否则正式发版会静默跳过扩展打包（{INCIDENT_TAG} 事故场景）"
    ]


def run_git(root: Path, args: list[str]) -> tuple[int, str, str]:
    try:
        proc = subprocess.run(
            ["git", "-C", str(root), *args],
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=30,
        )
    except (OSError, subprocess.SubprocessError) as exc:
        return 127, "", str(exc)
    return proc.returncode, proc.stdout, proc.stderr


def find_previous_release_tag(
    root: Path,
    target_tag: str,
) -> tuple[str | None, str | None]:
    """按版本排序找早于目标 tag 的最近发布 tag，排除目标 tag 与 HEAD 所在 tag。"""
    code, out, err = run_git(root, ["rev-parse", "--is-inside-work-tree"])
    if code != 0 or out.strip() != "true":
        detail = err.strip() or "不在 git 工作区"
        return None, f"git 历史不可用（{detail}），无法执行扩展升号检查（不是静默通过）"
    code, head_out, _ = run_git(root, ["rev-parse", "HEAD"])
    head_commit = head_out.strip() if code == 0 else ""
    target_match = re.match(r"^v(\d+)\.(\d+)\.(\d+)", target_tag)
    if not target_match:
        return None, f"目标 tag {target_tag!r} 无法解析版本号，无法执行扩展升号检查"
    target_key = tuple(int(part) for part in target_match.groups())
    code, out, err = run_git(root, ["tag", "--list", "v*"])
    if code != 0:
        detail = err.strip() or "git tag 读取失败"
        return None, f"读取发布 tag 失败（{detail}），无法执行扩展升号检查"
    candidates: list[tuple[tuple[int, int, int], str]] = []
    seen_tags: list[str] = []
    for raw_tag in out.splitlines():
        tag = raw_tag.strip()
        if not tag:
            continue
        seen_tags.append(tag)
        match = re.match(r"^v(\d+)\.(\d+)\.(\d+)$", tag)
        if not match or tag == target_tag:
            continue
        key = tuple(int(part) for part in match.groups())
        if key >= target_key:
            continue
        if head_commit:
            code_t, commit_out, _ = run_git(root, ["rev-parse", f"{tag}^{{commit}}"])
            if code_t == 0 and commit_out.strip() == head_commit:
                continue
        candidates.append((key, tag))
    if not candidates:
        listed = ", ".join(sorted(seen_tags)) or "无"
        return None, (
            f"未找到早于 {target_tag} 的上一个发布 tag（现有 tag：{listed}），"
            "无法执行扩展升号检查（不是静默通过）"
        )
    candidates.sort(key=lambda item: item[0], reverse=True)
    return candidates[0][1], None


def read_extension_versions_at(
    root: Path,
    ref: str | None,
) -> tuple[dict[str, str] | None, list[str]]:
    texts: dict[str, str] = {}
    for key, rel_path in EXTENSION_VERSION_FILES:
        if ref is None:
            path = root / rel_path
            try:
                texts[key] = path.read_text(encoding="utf-8")
            except OSError as exc:
                return None, [f"读取当前 {rel_path} 失败：{exc}"]
        else:
            code, out, err = run_git(root, ["show", f"{ref}:{rel_path}"])
            if code != 0:
                detail = err.strip() or "git show 失败"
                return None, [f"无法从上一个发布 tag {ref} 读取 {rel_path}：{detail}"]
            texts[key] = out
    versions, errors = parse_extension_versions(
        texts["manifest"], texts["package"], texts["lock"]
    )
    if errors:
        prefix = "当前" if ref is None else f"上一个发布 tag {ref}"
        return None, [f"{prefix}扩展版本不可解析：{item}" for item in errors]
    return versions, []


def changed_extension_files(
    root: Path,
    previous_ref: str,
) -> tuple[list[str] | None, list[str]]:
    code, out, err = run_git(root, ["diff", "--name-only", previous_ref, "--", EXTENSION_DIR])
    if code != 0:
        detail = err.strip() or "git diff 失败"
        return None, [f"无法比较 {previous_ref} 以来的 extension/ 改动：{detail}"]
    changed = {line.strip() for line in out.splitlines() if line.strip()}
    code, untracked_out, _ = run_git(
        root, ["ls-files", "--others", "--exclude-standard", "--", EXTENSION_DIR]
    )
    if code == 0:
        changed.update(line.strip() for line in untracked_out.splitlines() if line.strip())
    return sorted(changed), []


def verify_extension_version_bump(
    root: Path,
    tag: str,
) -> tuple[list[str], list[str]]:
    """扩展升号红线：与上一个发布 tag 相比 extension/ 有改动则版本必须递增。

    无法读取 git 历史/找不到上一个 tag 时返回醒目警告（不是静默通过），但不算校验通过结论。
    """
    previous_tag, problem = find_previous_release_tag(root, tag)
    if previous_tag is None:
        return [], [f"警告：{problem}"]
    changed, change_errors = changed_extension_files(root, previous_tag)
    if changed is None:
        return [], [f"警告：{'；'.join(change_errors)}（扩展升号检查未执行，不是静默通过）"]
    if not changed:
        return [], [f"扩展升号检查：相较上一个发布 tag {previous_tag}，extension/ 无改动"]
    previous_versions, prev_errors = read_extension_versions_at(root, previous_tag)
    current_versions, curr_errors = read_extension_versions_at(root, None)
    errors = [*prev_errors, *curr_errors]
    if errors or previous_versions is None or current_versions is None:
        return errors, []
    bump_errors = evaluate_extension_version_bump(
        changed, previous_versions, current_versions
    )
    if bump_errors:
        return [f"扩展升号红线（基线 {previous_tag}）：{item}" for item in bump_errors], []
    manifest_current = current_versions.get("manifest", "?")
    manifest_previous = previous_versions.get("manifest", "?")
    return [], [
        f"扩展升号检查：相较上一个发布 tag {previous_tag}，extension/ 改动 "
        f"{len(changed)} 个文件，插件版本 {manifest_previous} → {manifest_current} 已递增"
    ]


# ---------------------------------------------------------------- 自测


def self_test() -> int:
    cases: list[tuple[str, bool]] = []

    def expect(name: str, ok: bool) -> None:
        cases.append((name, ok))

    sample_rs = 'pub(crate) const DEFAULT_RELEASE_ENDPOINT: &str = "https://feedback-api.fullfold.xyz";\n'
    expect(
        "端点常量抽取",
        extract_const_url(sample_rs, "DEFAULT_RELEASE_ENDPOINT") == "https://feedback-api.fullfold.xyz",
    )
    expect("缺失常量返回 None", extract_const_url(sample_rs, "MISSING") is None)
    endpoints, endpoint_errors = extract_expected_endpoints(ROOT)
    expect(
        "仓库端点真相源可全部抽取",
        not endpoint_errors and len(endpoints) == len(ENDPOINT_SOURCES),
    )
    expect(
        "关键端点包含反馈、遥测与更新中转",
        "https://feedback-api.fullfold.xyz" in endpoints.values()
        and "https://api.fullfold.xyz/v1/telemetry" in endpoints.values()
        and "https://api.fullfold.xyz/v1/latest.json" in endpoints.values(),
    )

    with tempfile.TemporaryDirectory(prefix="fullfold-release-verify-") as tmp:
        tmp_path = Path(tmp)
        binary = tmp_path / "fullfold.bin"
        payload = b"\x00ELF" + b"\x00\xff".join(
            [f"https://example.com/{index}".encode() for index in range(4)]
        )
        binary.write_bytes(payload)
        fake_endpoints = {f"e{index}": f"https://example.com/{index}" for index in range(4)}
        expect("二进制包含全部端点放行", not verify_binary_endpoints(binary, fake_endpoints))
        missing_one = dict(fake_endpoints)
        missing_one["missing"] = "https://example.com/not-present"
        expect("二进制缺少端点被拦截", bool(verify_binary_endpoints(binary, missing_one)))
        expect("二进制不存在被拦截", bool(verify_binary_endpoints(tmp_path / "nope", fake_endpoints)))

        # x86_64 macOS 分块字面量：URL 被编译成多条 8 字节立即数，块间夹指令操作码。
        chunked_url = "https://downloads.fullfold.xyz/updates/latest.json"
        chunked_bytes = chunked_url.encode("utf-8")
        full_chunks = [
            chunked_bytes[index:index + ENDPOINT_CHUNK_SIZE]
            for index in range(0, len(chunked_bytes), ENDPOINT_CHUNK_SIZE)
            if len(chunked_bytes[index:index + ENDPOINT_CHUNK_SIZE]) == ENDPOINT_CHUNK_SIZE
        ]
        separators = (b"\x48\xb8", b"\x49\xba\x0f\x1f", b"\x66\x90\x48\x8d")

        def chunked_binary(name: str, parts: list[bytes]) -> Path:
            target = tmp_path / name
            target.write_bytes(
                b"\x00ELF"
                + b"".join(
                    part + separators[index % len(separators)]
                    for index, part in enumerate(parts)
                )
            )
            return target

        chunked_ok = chunked_binary("fullfold-x86_64-chunked.bin", full_chunks)
        expect(
            "分块夹具：至少 2 个完整 8 字节块且连续扫描必失败",
            len(full_chunks) >= MIN_ENDPOINT_CHUNKS
            and chunked_bytes not in chunked_ok.read_bytes(),
        )
        expect(
            "x86_64 分块字面量全部 8 字节块命中放行",
            not verify_binary_endpoints(chunked_ok, {"chunked": chunked_url}),
        )
        found_chunked, missing_chunked = file_contains_all(chunked_ok, [chunked_bytes])
        expect(
            "file_contains_all 分块回退返回找到而非缺失",
            found_chunked == [chunked_bytes] and not missing_chunked,
        )
        chunked_missing = chunked_binary(
            "fullfold-x86_64-missing.bin",
            [part for index, part in enumerate(full_chunks) if index != 2],
        )
        chunked_missing_errors = verify_binary_endpoints(
            chunked_missing, {"chunked": chunked_url}
        )
        expect(
            "分块字面量缺少任一 8 字节块仍被拦截",
            len(chunked_missing_errors) == 1
            and "缺少关键线上地址（chunked）" in chunked_missing_errors[0],
        )

        short_url = "https://a.io/x"
        expect("短 URL 夹具少于 2 个完整块", len(short_url.encode("utf-8")) < 16)
        short_contig = tmp_path / "short-contig.bin"
        short_contig.write_bytes(b"\x00" + short_url.encode("utf-8") + b"\x00")
        expect(
            "短 URL 连续出现正常放行（不回归）",
            not verify_binary_endpoints(short_contig, {"short": short_url}),
        )
        short_split = tmp_path / "short-split.bin"
        short_split.write_bytes(b"\x00https://\x48\xb8a.io/x\x00")
        expect(
            "短 URL 分块不足 2 个完整块不启用回退仍拦截",
            bool(verify_binary_endpoints(short_split, {"short": short_url})),
        )

        unrelated = tmp_path / "unrelated.bin"
        unrelated.write_bytes(b"\x00" + full_chunks[0] + b"\x00" * 64)
        expect(
            "无关二进制仅命中单个完整块不误放行",
            bool(verify_binary_endpoints(unrelated, {"chunked": chunked_url})),
        )
        nine_bytes = b"abcdefgh!"
        nine_binary = tmp_path / "nine.bin"
        nine_binary.write_bytes(b"abcdefgh\x00\xff!")
        expect(
            "9 字节字面量不因 8+1 极短分块误放行",
            chunked_needle_parts(nine_bytes) is None
            and bool(
                verify_binary_endpoints(
                    nine_binary, {"nine": nine_bytes.decode("ascii")}
                )
            ),
        )

        # 二进制角色：app 全部地址，cli 只要求 crates/core/ 自动推导的子集
        fake_sources = (
            ("app-only", "crates/app/src/update.rs", "APP_ONLY"),
            ("core-one", "crates/core/src/demo.rs", "CORE_ONE"),
        )
        role_endpoints = {
            "app-only": "https://app.example.test/only",
            "core-one": "https://core.example.test/one",
        }
        cli_subset = expected_endpoints_for_role(role_endpoints, "cli", sources=fake_sources)
        expect(
            "CLI 角色只期望 crates/core/ 拥有的地址子集",
            cli_subset == {"core-one": "https://core.example.test/one"},
        )
        multi_sources = fake_sources + (("core-two", "crates/core/src/other.rs", "CORE_TWO"),)
        multi_endpoints = dict(role_endpoints, **{"core-two": "https://core.example.test/two"})
        expect(
            "CLI core 子集随 ENDPOINT_SOURCES 自动扩展（不写死数量）",
            set(expected_endpoints_for_role(multi_endpoints, "cli", sources=multi_sources))
            == {"core-one", "core-two"},
        )
        expect(
            "app 角色要求全部适用地址",
            expected_endpoints_for_role(role_endpoints, "app", sources=fake_sources)
            == role_endpoints,
        )
        expect(
            "仓库 CLI 角色不误要求桌面端专用遥测地址",
            expected_endpoints_for_role(endpoints, "cli") == {},
        )
        core_only_bin = tmp_path / "fullfold-cli-core.bin"
        core_only_bin.write_bytes(b"\x00" + b"https://core.example.test/one" + b"\x00")
        app_only_bin = tmp_path / "fullfold-cli-app.bin"
        app_only_bin.write_bytes(b"\x00" + b"https://app.example.test/only" + b"\x00")
        expect(
            "CLI 二进制缺 app 专属地址放行",
            not verify_binary_endpoints(core_only_bin, cli_subset, allow_empty=True),
        )
        expect(
            "CLI 二进制缺 core 地址拦截",
            bool(verify_binary_endpoints(app_only_bin, cli_subset, allow_empty=True)),
        )
        expect(
            "app 二进制缺任一地址拦截",
            bool(verify_binary_endpoints(core_only_bin, role_endpoints)),
        )

        # 反馈地址构建上下文：覆盖值 / 正式默认 / dev 档不要求
        non_feedback = {
            label: url for label, url in endpoints.items() if label != FEEDBACK_LABEL
        }
        default_feedback = endpoints.get(FEEDBACK_LABEL, "https://feedback-api.fullfold.xyz")

        def binary_with_urls(name: str, urls: list[str]) -> Path:
            target = tmp_path / name
            target.write_bytes(b"\x00".join(url.encode("utf-8") for url in urls))
            return target

        all_with_default = binary_with_urls(
            "app-default.bin", [*non_feedback.values(), default_feedback]
        )
        all_without_feedback = binary_with_urls(
            "app-no-feedback.bin", list(non_feedback.values())
        )
        dist_eps, dist_ctx_errors, _ = resolve_app_endpoints(
            endpoints, profile="dist", feedback_override=""
        )
        expect("dist 无覆盖解析无错误且保留默认反馈地址", not dist_ctx_errors)
        expect(
            "正式 dist 无覆盖二进制含默认地址放行",
            not verify_binary_endpoints(all_with_default, dist_eps),
        )
        expect(
            "正式 dist 缺反馈地址仍拦截",
            bool(verify_binary_endpoints(all_without_feedback, dist_eps)),
        )
        override_url = "https://feedback-override.example.test/api"
        override_eps, override_errors, _ = resolve_app_endpoints(
            endpoints, profile="dist", feedback_override=override_url
        )
        expect("覆盖地址为合法 http/https URL 解析无错误", not override_errors)
        expect(
            "有覆盖时要求编入覆盖地址而不是默认地址",
            override_eps.get(FEEDBACK_LABEL) == override_url,
        )
        override_bin = binary_with_urls(
            "app-override.bin", [*non_feedback.values(), override_url]
        )
        expect(
            "有覆盖且缺默认地址不误报",
            not verify_binary_endpoints(override_bin, override_eps),
        )
        default_only_bin = binary_with_urls(
            "app-default-only.bin", [*non_feedback.values(), default_feedback]
        )
        expect(
            "有覆盖但缺覆盖地址被拦截",
            bool(verify_binary_endpoints(default_only_bin, override_eps)),
        )
        _, invalid_override_errors, _ = resolve_app_endpoints(
            endpoints, profile="dist", feedback_override="not-a-url"
        )
        expect("非法覆盖地址被拦截", bool(invalid_override_errors))
        http_ok, http_errors, _ = resolve_app_endpoints(
            endpoints, profile="dist", feedback_override="http://127.0.0.1:8787/feedback"
        )
        expect(
            "合法 http 覆盖地址放行",
            not http_errors and http_ok.get(FEEDBACK_LABEL) == "http://127.0.0.1:8787/feedback",
        )
        dev_eps, dev_errors, _ = resolve_app_endpoints(
            endpoints, profile="dev", feedback_override=""
        )
        expect("dev 档解析无错误且不要求反馈地址", not dev_errors and FEEDBACK_LABEL not in dev_eps)
        expect(
            "dev 档二进制缺默认反馈地址不误报",
            not verify_binary_endpoints(all_without_feedback, dev_eps),
        )
        missing_other = dict(non_feedback)
        missing_other.pop(next(iter(missing_other)))
        dev_missing_other_bin = binary_with_urls(
            "app-dev-missing.bin", list(missing_other.values())
        )
        expect(
            "dev 档其余适用地址缺失仍拦截",
            bool(verify_binary_endpoints(dev_missing_other_bin, dev_eps)),
        )
        dev_override_eps, dev_ov_errors, _ = resolve_app_endpoints(
            endpoints, profile="dev", feedback_override=override_url
        )
        expect(
            "dev 档显式覆盖仍要求覆盖地址",
            not dev_ov_errors and FEEDBACK_LABEL in dev_override_eps,
        )

        valid_notes = "## Fullfold v1.2.3 · 更新亮点 / What's New\n\n- 示例说明：合成占位测试文本。\n"
        expect("合法发版说明放行", not verify_notes(valid_notes, "v1.2.3"))
        expect("空发版说明被拦截", bool(verify_notes("   \n", "v1.2.3")))
        expect("过短发版说明被拦截", bool(verify_notes("v1.2.3 更新", "v1.2.3")))
        expect(
            "发版说明缺少 tag 被拦截",
            bool(verify_notes("## 更新亮点\n\n- 一段足够长的中文更新说明，但没有版本号。", "v1.2.3")),
        )

        tag = "v1.2.3"
        names = expected_asset_names(tag)
        expect("本机平台映射 win32→windows", platform_for_sys("win32") == "windows")
        expect("本机平台映射 darwin→macos", platform_for_sys("darwin") == "macos")
        expect("本机平台映射 linux→linux", platform_for_sys("linux") == "linux")

        def make_dist(files: dict[str, bytes], *, checksum: bool = True, tamper: str | None = None) -> Path:
            target = tmp_path / f"dist-{len(list(tmp_path.iterdir()))}"
            target.mkdir()
            for name, content in files.items():
                (target / name).write_bytes(content)
            if checksum:
                lines = []
                for name in sorted(files):
                    content = files[name]
                    digest = hashlib.sha256(content).hexdigest()
                    if tamper == name:
                        digest = "0" * 64
                    lines.append(f"{digest}  {name}")
                (target / CHECKSUM_FILE).write_text("\n".join(lines) + "\n", encoding="utf-8")
            return target

        win_files = {name: b"asset-" + name.encode() for name in names["windows"]}
        dist_win = make_dist(win_files)
        errors, notes = verify_dist(
            dist_win, tag, None, partial=False, require_extension=False, host="windows"
        )
        expect("Windows 本机仅校验本机资产通过", not errors)
        expect(
            "未提供的 macOS/Linux 资产给出清晰说明不误报",
            any("macOS" in note and "不要求" in note for note in notes)
            and any("Linux" in note for note in notes),
        )
        errors, _ = verify_dist(
            dist_win, tag, ["windows", "macos", "linux"], partial=False, require_extension=False, host="linux"
        )
        expect("要求三端时缺少 macOS/Linux 资产被拦截", bool(errors))

        dist_tamper = make_dist(win_files, tamper=names["windows"][0])
        errors, _ = verify_dist(
            dist_tamper, tag, ["windows"], partial=False, require_extension=False, host="windows"
        )
        expect("SHA256 不一致被拦截", bool(errors))

        dist_no_sum = make_dist(win_files, checksum=False)
        errors, _ = verify_dist(
            dist_no_sum, tag, ["windows"], partial=False, require_extension=False, host="windows"
        )
        expect("缺少 SHA256SUMS 被拦截", bool(errors))

        extra_files = dict(win_files)
        extra_files["unexpected.bin"] = b"x"
        dist_extra = make_dist(extra_files)
        errors, _ = verify_dist(
            dist_extra, tag, ["windows"], partial=False, require_extension=False, host="windows"
        )
        expect("未知多余资产被拦截", bool(errors))

        wrong_tag_files = {
            name.replace(tag, "v9.9.9"): b"old" for name in names["windows"]
        }
        dist_wrong_tag = make_dist(wrong_tag_files)
        errors, _ = verify_dist(
            dist_wrong_tag, tag, ["windows"], partial=False, require_extension=False, host="windows"
        )
        expect("资产 tag 不一致被拦截", bool(errors))

        errors, _ = verify_dist(
            dist_win, tag, ["windows"], partial=False, require_extension=True, host="windows"
        )
        expect("要求扩展但缺失被拦截", bool(errors))

        partial_files = {names["macos"][0]: b"only-one-dmg"}
        dist_partial = make_dist(partial_files)
        errors, notes = verify_dist(
            dist_partial, tag, None, partial=True, require_extension=False, host="windows"
        )
        expect("partial 模式只校验已产出资产放行", not errors and any("partial" in n for n in notes))

        ext_files = {extension_asset_name(tag): b"ext-zip"}
        dist_ext = make_dist(ext_files)
        expect(
            "partial 扩展模板校验通过",
            not verify_dist(
                dist_ext, tag, None, partial=True, require_extension=True, host="windows"
            )[0],
        )
        expect(
            "partial 缺少要求扩展被拦截",
            bool(verify_dist(
                dist_win, tag, None, partial=True, require_extension=True, host="windows"
            )[0]),
        )

        all_files: dict[str, bytes] = {}
        for platform_names in names.values():
            for name in platform_names:
                all_files[name] = b"asset-" + name.encode()
        all_files[extension_asset_name(tag)] = b"ext"
        dist_all = make_dist(all_files)
        errors, _ = verify_dist(
            dist_all, tag, ["windows", "macos", "linux"], partial=False, require_extension=True, host="linux"
        )
        expect("三端 + 扩展全量资产校验通过", not errors)

        # 扩展升号红线：纯函数 + 临时 git 仓库（含事故版本场景自测）
        def ext_versions(version: str) -> dict[str, str]:
            return {
                "manifest": version,
                "package": version,
                "lock_root": version,
                "lock_pkg": version,
            }

        base_versions = ext_versions("0.2.11")
        next_versions = ext_versions("0.2.12")
        expect(
            "extension/ 无改动放行（版本不变也不误报）",
            not evaluate_extension_version_bump(["src/main.rs"], base_versions, base_versions),
        )
        expect(
            "extension/ 有改动且版本未升被拦截",
            bool(evaluate_extension_version_bump(
                ["extension/src/bridge.ts"], base_versions, base_versions
            )),
        )
        expect(
            "extension/ 有改动且版本已升放行",
            not evaluate_extension_version_bump(
                ["extension/src/bridge.ts"], base_versions, next_versions
            ),
        )
        partial_bump = dict(next_versions, package="0.2.11")
        expect(
            "extension/ 有改动但 package 未同步升号被拦截",
            bool(evaluate_extension_version_bump(
                ["extension/src/bridge.ts"], base_versions, partial_bump
            )),
        )

        if shutil.which("git") is not None:
            repo = tmp_path / "ext-git"
            repo.mkdir()

            def git(*args: str) -> None:
                code, out, err = run_git(repo, list(args))
                if code != 0:
                    raise RuntimeError(f"git {' '.join(args)} failed: {out} {err}")

            def write_extension(version: str, marker: str) -> None:
                (repo / "extension" / "public").mkdir(parents=True, exist_ok=True)
                (repo / "extension" / "public" / "manifest.json").write_text(
                    json.dumps({"manifest_version": 3, "version": version}), encoding="utf-8"
                )
                (repo / "extension" / "package.json").write_text(
                    json.dumps({"name": "fullfold-ext", "version": version}), encoding="utf-8"
                )
                (repo / "extension" / "package-lock.json").write_text(
                    json.dumps({
                        "name": "fullfold-ext",
                        "version": version,
                        "packages": {"": {"name": "fullfold-ext", "version": version}},
                    }),
                    encoding="utf-8",
                )
                (repo / "extension" / "src.js").write_text(f"// {marker}\n", encoding="utf-8")

            def commit(message: str, tag_name: str | None = None) -> None:
                git("add", "-A")
                git(
                    "-c", "user.name=Release Verify Test",
                    "-c", "user.email=release-verify@example.invalid",
                    "-c", "commit.gpgsign=false",
                    "commit", "-q", "-m", message,
                )
                if tag_name:
                    git("tag", tag_name)

            git("init", "-q")
            write_extension("0.2.11", "base")
            (repo / "app.txt").write_text("base\n", encoding="utf-8")
            bumped_tag = "v" + "0.1.8"
            untouched_tag = "v" + "0.1.9"
            never_released_tag = "v" + "0.1.10"
            commit("base", INCIDENT_BASE_TAG)
            write_extension("0.2.11", "changed")
            commit("ext change without bump", INCIDENT_TAG)
            incident_errors, _ = verify_extension_version_bump(repo, INCIDENT_TAG)
            expect(
                f"{INCIDENT_TAG} 事故场景（extension 有改动但版本停在 0.2.11）被拦下",
                any("未相对上一个 tag 递增" in item for item in incident_errors),
            )
            write_extension("0.2.12", "bumped")
            commit("bump extension", bumped_tag)
            bumped_errors, bumped_notes = verify_extension_version_bump(repo, bumped_tag)
            expect(
                "git 仓库：extension 改动且版本递增到 0.2.12 放行",
                not bumped_errors and any("0.2.11 → 0.2.12" in note for note in bumped_notes),
            )
            (repo / "app.txt").write_text("only app change\n", encoding="utf-8")
            commit("app only", untouched_tag)
            untouched_errors, untouched_notes = verify_extension_version_bump(repo, untouched_tag)
            expect(
                "git 仓库：extension 无改动放行（版本未升也不误报）",
                not untouched_errors and any("无改动" in note for note in untouched_notes),
            )
            git("tag", "-d", INCIDENT_BASE_TAG, INCIDENT_TAG, bumped_tag, untouched_tag)
            _, no_tag_notes = verify_extension_version_bump(repo, never_released_tag)
            expect(
                "无上一个发布 tag 给出清晰警告而非静默通过",
                any("警告" in note and "未找到" in note for note in no_tag_notes),
            )
        else:
            expect("git 可用（扩展升号红线仓库自测）", False)

        _, no_git_notes = verify_extension_version_bump(tmp_path / "not-a-repo", INCIDENT_TAG)
        expect(
            "git 历史不可用给出清晰警告而非静默通过",
            any("警告" in note and "git 历史不可用" in note for note in no_git_notes),
        )

    failed = [name for name, ok in cases if not ok]
    for name, ok in cases:
        print(("✓ " if ok else "✗ ") + name)
    if failed:
        print(f"\n自测失败：{len(failed)} 项未通过", file=sys.stderr)
        return 1
    print(f"\n自测通过：{len(cases)} 项发版成品校验用例。")
    return 0


# ---------------------------------------------------------------- 入口


def parse_platforms(raw: str | None) -> list[str] | None:
    if raw is None:
        return None
    value = raw.strip().lower()
    if not value:
        return None
    if value == "all":
        return ["windows", "macos", "linux"]
    items = [item.strip() for item in value.split(",") if item.strip()]
    return items


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Fullfold 发版成品自检")
    parser.add_argument("--self-test", action="store_true", help="只跑规则自测")
    parser.add_argument("--tag", help="发布 tag（如 v1.2.3；缺省取 Cargo.toml workspace 版本）")
    parser.add_argument("--dist", help="打包产物目录（含资产与 SHA256SUMS.txt）")
    parser.add_argument(
        "--binary", "--app-binary", dest="binaries", action="append", default=[],
        help="桌面端最终二进制（可重复；校验全部适用线上地址）",
    )
    parser.add_argument(
        "--cli-binary", dest="cli_binaries", action="append", default=[],
        help="fullfold-cli 二进制（可重复；只校验 crates/core/ 拥有的地址子集）",
    )
    parser.add_argument(
        "--profile", choices=BUILD_PROFILES, default="dist",
        help="构建档（dist/release/dev；默认 dist）",
    )
    parser.add_argument(
        "--feedback-endpoint", default=None,
        help="构建期 FULLFOLD_FEEDBACK_ENDPOINT 覆盖值（缺省读取同名环境变量）",
    )
    parser.add_argument(
        "--check-extension-bump", action="store_true",
        help="只执行扩展版本升号红线检查",
    )
    parser.add_argument("--notes-file", help="发版说明文件")
    parser.add_argument("--notes", help="发版说明文本")
    parser.add_argument("--platforms", help="要求校验的平台：all 或 windows,macos,linux 逗号列表")
    parser.add_argument("--partial", action="store_true", help="打包阶段：只校验已产出的资产")
    parser.add_argument("--require-extension", action="store_true", help="要求扩展 zip 资产存在")
    args = parser.parse_args(argv)

    if args.self_test:
        return self_test()

    if args.notes_file and args.notes is not None:
        print("✗ --notes-file 与 --notes 不能同时使用", file=sys.stderr)
        return 2
    if (
        not args.dist
        and not args.binaries
        and not args.cli_binaries
        and not args.notes_file
        and args.notes is None
        and not args.check_extension_bump
    ):
        print(
            "✗ 至少提供 --dist、--binary、--cli-binary、--notes-file、--notes 或 --check-extension-bump 之一",
            file=sys.stderr,
        )
        return 2

    tag_raw = args.tag or default_tag(ROOT)
    tag = normalize_tag(tag_raw) if tag_raw else None
    if tag is None:
        print(f"✗ 无法确定合法 tag（收到 {tag_raw!r}）；请传 --tag vX.Y.Z", file=sys.stderr)
        return 2

    errors: list[str] = []
    notes: list[str] = []

    extension_errors, extension_notes = verify_extension_version_bump(ROOT, tag)
    errors.extend(extension_errors)
    notes.extend(extension_notes)

    raw_feedback = args.feedback_endpoint
    if raw_feedback is None:
        raw_feedback = os.environ.get("FULLFOLD_FEEDBACK_ENDPOINT", "")
    app_endpoints: dict[str, str] = {}
    cli_endpoints: dict[str, str] = {}

    if args.binaries or args.cli_binaries:
        endpoints, endpoint_errors = extract_expected_endpoints(ROOT)
        errors.extend(endpoint_errors)
        if args.binaries:
            app_endpoints, context_errors, context_notes = resolve_app_endpoints(
                endpoints, profile=args.profile, feedback_override=raw_feedback
            )
            errors.extend(context_errors)
            notes.extend(context_notes)
            for binary in args.binaries:
                errors.extend(verify_binary_endpoints(Path(binary), app_endpoints))
        if args.cli_binaries:
            cli_endpoints = expected_endpoints_for_role(endpoints, "cli")
            for binary in args.cli_binaries:
                errors.extend(
                    verify_binary_endpoints(Path(binary), cli_endpoints, allow_empty=True)
                )
            if not cli_endpoints and not endpoint_errors:
                notes.append(
                    "CLI 二进制不要求内嵌桌面端地址（当前 fullfold-core 无 fullfold-cli 链接的地址常量）"
                )

    notes_text: str | None = None
    if args.notes_file:
        notes_path = Path(args.notes_file)
        if not notes_path.is_file():
            errors.append(f"发版说明文件不存在：{notes_path}")
        else:
            notes_text = notes_path.read_text(encoding="utf-8")
    elif args.notes is not None:
        notes_text = args.notes
    elif args.dist and not args.partial:
        errors.append("缺少发版说明：完整成品校验必须提供 --notes-file 或 --notes")

    if notes_text is not None:
        errors.extend(verify_notes(notes_text, tag))

    if args.dist:
        dist = Path(args.dist)
        selected = parse_platforms(args.platforms)
        host = platform_for_sys(sys.platform)
        dist_errors, dist_notes = verify_dist(
            dist,
            tag,
            selected,
            partial=args.partial,
            require_extension=args.require_extension,
            host=host,
        )
        errors.extend(dist_errors)
        notes.extend(dist_notes)

    for note in notes:
        if note.startswith("警告："):
            print(f"! {note}", file=sys.stderr)

    if errors:
        for item in errors:
            print(f"✗ {item}", file=sys.stderr)
        print(f"\n发版成品自检未通过：{len(errors)} 项问题（tag={tag}）。", file=sys.stderr)
        return 1

    print(f"发版成品自检通过（tag={tag}）：")
    if args.binaries or args.cli_binaries:
        if args.binaries:
            print(
                f"  - 桌面端关键线上地址 {len(app_endpoints)} 项已确认编入最终二进制"
                f"（{len(args.binaries)} 个，profile={args.profile}）"
            )
        if args.cli_binaries:
            if cli_endpoints:
                print(
                    f"  - CLI 关键线上地址 {len(cli_endpoints)} 项已确认编入最终二进制"
                    f"（{len(args.cli_binaries)} 个）"
                )
            else:
                print(
                    f"  - CLI 二进制已确认存在（{len(args.cli_binaries)} 个）；"
                    "当前无要求内嵌的 crates/core/ 地址"
                )
    if args.dist:
        print(f"  - 资产清单与 {CHECKSUM_FILE} 校验通过：{args.dist}")
    if notes_text is not None:
        print("  - 发版说明非空且包含当前版本标签")
    for note in notes:
        print(f"  - 说明：{note}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
