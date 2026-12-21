#!/usr/bin/env python3
"""Fullfold 发版成品自检（纯 Python 3 标准库，Windows / macOS / Linux 通用）。

在打包完成、发布公开之前核对最终产物，拦截「代码对但包错」：关键线上地址未编入最终二进制、
发版文案缺失或为空、资产名称/数量不符、SHA256SUMS 缺失或与文件不一致。

校验项：
  1. 关键线上地址（单一真相源取自源码，不硬编码猜测）必须真实出现在最终二进制中：
     反馈端点 endpoint_defaults.rs / 更新中转与回退 update.rs / 遥测 telemetry.rs /
     官网与项目地址 update.rs / Releases 地址 whats_new.rs；
  2. 发版说明（--notes-file 或 --notes）必须存在、非空、含当前 tag（完整 dist 校验缺省必填）；
  3. 资产清单：按 tag 校验命名（Windows 安装器+便携 zip、macOS arm64/x86_64 dmg、
     Linux tar.gz、可选扩展 zip）、数量、SHA256SUMS.txt 存在且逐项一致、无未知文件；
  4. 平台感知：在本机默认只要求本机平台资产，其它平台缺省时给出清晰说明而不误报；
     发版流水线用 --platforms all 要求三端齐全；打包阶段可用 --partial 只校验已产出的资产。

用法：
  python3 scripts/release_verify.py --self-test
  python3 scripts/release_verify.py --tag v1.2.3 --binary path/to/fullfold.exe
  python3 scripts/release_verify.py --tag v1.2.3 --dist dist/v1.2.3 --partial
  python3 scripts/release_verify.py --tag v1.2.3 --dist release-assets \\
      --platforms all --notes-file release-notes.md [--require-extension]

退出码：0 通过，1 校验失败，2 用法/环境错误。
"""

from __future__ import annotations

import argparse
import hashlib
import re
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CHECKSUM_FILE = "SHA256SUMS.txt"
TAG_RE = re.compile(r"^v?\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?$")
CARGO_VERSION_RE = re.compile(
    r"^\[workspace\.package\][^\[]*?^version\s*=\s*\"([^\"]+)\"",
    re.MULTILINE | re.DOTALL,
)

# (展示名, 源码相对路径, 常量名)。顺序即报告顺序。
ENDPOINT_SOURCES = (
    ("反馈服务默认地址", "crates/app/src/feedback/endpoint_defaults.rs", "DEFAULT_RELEASE_ENDPOINT"),
    ("更新检查中转地址", "crates/app/src/update.rs", "RELAY_API"),
    ("更新检查回退地址", "crates/app/src/update.rs", "DEFAULT_API"),
    ("匿名遥测地址", "crates/core/src/telemetry.rs", "DEFAULT_ENDPOINT"),
    ("官网地址", "crates/app/src/update.rs", "WEBSITE_URL"),
    ("项目地址", "crates/app/src/update.rs", "PROJECT_URL"),
    ("Releases 地址", "crates/app/src/whats_new.rs", "RELEASES_URL"),
)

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


def file_contains_all(path: Path, needles: list[bytes]) -> tuple[list[bytes], list[bytes]]:
    """流式检查二进制是否包含全部字节串；返回 (找到, 缺失)。"""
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
    found = [item for item in needles if item not in remaining]
    missing = [item for item in needles if item in remaining]
    return found, missing


def verify_binary_endpoints(binary: Path, endpoints: dict[str, str]) -> list[str]:
    if not binary.is_file():
        return [f"二进制不存在：{binary}"]
    if not endpoints:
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
    parser.add_argument("--binary", action="append", default=[], help="待校验的最终二进制（可重复）")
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
    if not args.dist and not args.binary and not args.notes_file and args.notes is None:
        print("✗ 至少提供 --dist、--binary、--notes-file 或 --notes 之一", file=sys.stderr)
        return 2

    tag_raw = args.tag or default_tag(ROOT)
    tag = normalize_tag(tag_raw) if tag_raw else None
    if tag is None:
        print(f"✗ 无法确定合法 tag（收到 {tag_raw!r}）；请传 --tag vX.Y.Z", file=sys.stderr)
        return 2

    errors: list[str] = []
    notes: list[str] = []

    endpoints, endpoint_errors = extract_expected_endpoints(ROOT)
    errors.extend(endpoint_errors)
    for binary in args.binary:
        errors.extend(verify_binary_endpoints(Path(binary), endpoints))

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

    if errors:
        for item in errors:
            print(f"✗ {item}", file=sys.stderr)
        print(f"\n发版成品自检未通过：{len(errors)} 项问题（tag={tag}）。", file=sys.stderr)
        return 1

    print(f"发版成品自检通过（tag={tag}）：")
    if endpoints:
        if args.binary:
            print(f"  - 关键线上地址 {len(endpoints)} 项已确认编入最终二进制（{len(args.binary)} 个）")
        else:
            print(f"  - 关键线上地址真相源已解析 {len(endpoints)} 项（未传 --binary，跳过二进制检索）")
    if args.dist:
        print(f"  - 资产清单与 {CHECKSUM_FILE} 校验通过：{args.dist}")
    if notes_text is not None:
        print("  - 发版说明非空且包含当前版本标签")
    for note in notes:
        print(f"  - 说明：{note}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
