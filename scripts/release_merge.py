#!/usr/bin/env python3
"""Fullfold 三端发版产物合并与校验（纯 Python 标准库，离线）。

本机 macOS / Windows 直编、GitHub Ubuntu 云端编 Linux 后，把三端各自的
`dist/<tag>/` 片段（资产 + 该端生成的 `SHA256SUMS.txt`）汇总到同一目录：

  1. 每个 `--source <platform>=<dir>` 必须包含该平台全部预期资产与一份合法的
     `SHA256SUMS.txt` 片段，且片段逐项匹配目录内文件的 SHA-256；
  2. 缺平台、缺资产、多余/旧 tag 文件、片段缺失、哈希不匹配、发版说明无效都会
     清晰报错并非零退出，绝不产出半成品或覆盖已有输出目录；
  3. 校验全部通过后在临时目录生成合并产物，按文件名排序重算总
     `SHA256SUMS.txt`，再调用 `release_verify.py` 的成品/文案规则复核，
     最后原子替换到 `--out`（默认 `dist/<tag>`）。

用法：
  python3 scripts/release_merge.py --self-test
  python3 scripts/release_merge.py --tag vx.y.z \\
      --source windows=exchange/vx.y.z/windows \\
      --source macos=exchange/vx.y.z/macos \\
      --source linux=exchange/vx.y.z/linux \\
      --out dist/vx.y.z --notes-file <发版说明.md>
  # 本次包含扩展发布时追加：
  #   --source extension=exchange/vx.y.z/extension --require-extension

退出码：0 通过，1 合并校验失败，2 用法错误。
"""

from __future__ import annotations

import argparse
import os
import re
import shutil
import sys
import tempfile
from pathlib import Path

SCRIPTS_DIR = Path(__file__).resolve().parent
ROOT = SCRIPTS_DIR.parent
sys.path.insert(0, str(SCRIPTS_DIR))
import release_verify  # noqa: E402

CHECKSUM_FILE = release_verify.CHECKSUM_FILE
PLATFORMS = ("windows", "macos", "linux")
EXTENSION_KEY = "extension"
SOURCE_KEYS = PLATFORMS + (EXTENSION_KEY,)


class MergeError(RuntimeError):
    """合并校验失败；消息可能包含多行问题列表。"""


def normalize_tag(raw: str | None) -> str:
    tag = release_verify.normalize_tag(raw or "")
    if tag is None:
        raise MergeError(f"非法版本标签：{raw!r}（示例：v0.1.8）")
    return tag


def parse_source_specs(specs: list[str]) -> dict[str, Path]:
    sources: dict[str, Path] = {}
    errors: list[str] = []
    for spec in specs:
        if "=" not in spec:
            errors.append(f"--source 必须为 PLATFORM=DIR，收到：{spec!r}")
            continue
        raw_key, raw_dir = spec.split("=", 1)
        key = raw_key.strip().lower()
        if key not in SOURCE_KEYS:
            errors.append(
                f"未知来源平台 {raw_key!r}（可选：{', '.join(SOURCE_KEYS)}）"
            )
            continue
        if not raw_dir.strip():
            errors.append(f"来源 {key} 缺少目录路径")
            continue
        if key in sources:
            errors.append(f"来源 {key} 重复指定")
            continue
        sources[key] = Path(raw_dir)
    for platform in PLATFORMS:
        if platform not in sources:
            errors.append(f"缺少平台来源：{platform}（请传 --source {platform}=DIR）")
    if errors:
        raise MergeError("\n".join(errors))
    return sources


def expected_names_for(key: str, tag: str) -> tuple[str, ...]:
    if key == EXTENSION_KEY:
        return (release_verify.extension_asset_name(tag),)
    return release_verify.expected_asset_names(tag)[key]


def validate_source(
    key: str,
    source: Path,
    tag: str,
    expected_names: tuple[str, ...],
) -> tuple[dict[str, Path], list[str]]:
    errors: list[str] = []
    if not source.is_dir():
        return {}, [f"{key}: 来源目录不存在：{source}"]

    entries = sorted(source.iterdir())
    subdirs = [entry.name for entry in entries if not entry.is_file()]
    if subdirs:
        errors.append(f"{key}: 来源目录含未识别子目录：{', '.join(subdirs)}")

    files = {entry.name: entry for entry in entries if entry.is_file()}
    actual = set(files) - {CHECKSUM_FILE}
    expected = set(expected_names)
    missing_assets = sorted(expected - actual)
    unexpected_assets = sorted(actual - expected)
    if missing_assets:
        errors.append(f"{key}: 缺少资产：{', '.join(missing_assets)}")
    if unexpected_assets:
        errors.append(
            f"{key}: 资产 tag 不一致或存在多余文件（期望 {tag}）："
            f"{', '.join(unexpected_assets)}"
        )

    fragment_path = files.get(CHECKSUM_FILE)
    if fragment_path is None:
        errors.append(f"{key}: 缺少 {CHECKSUM_FILE} 片段：{source / CHECKSUM_FILE}")
        return files, errors

    listed, parse_errors = release_verify.parse_checksums(
        fragment_path.read_text(encoding="utf-8")
    )
    for problem in parse_errors:
        errors.append(f"{key}: {problem}")
    listed_names = set(listed)
    fragment_missing = sorted(actual - listed_names)
    fragment_extra = sorted(listed_names - actual)
    if fragment_missing:
        errors.append(
            f"{key}: 片段 {CHECKSUM_FILE} 未登记以下资产：{', '.join(fragment_missing)}"
        )
    if fragment_extra:
        errors.append(
            f"{key}: 片段 {CHECKSUM_FILE} 登记了目录中不存在的资产："
            f"{', '.join(fragment_extra)}"
        )
    for name in sorted(actual & listed_names):
        digest = release_verify.sha256_file(files[name])
        if digest != listed[name]:
            errors.append(
                f"{key}: {name} 与片段 SHA256 不一致（片段 {listed[name]}，实际 {digest}）"
            )
    return {name: files[name] for name in sorted(actual & expected)}, errors


def write_checksums(directory: Path) -> Path:
    lines: list[str] = []
    for path in sorted(directory.iterdir(), key=lambda item: item.name):
        if not path.is_file() or path.name == CHECKSUM_FILE:
            continue
        lines.append(f"{release_verify.sha256_file(path)}  {path.name}")
    checksum_path = directory / CHECKSUM_FILE
    checksum_path.write_text("\n".join(lines) + ("\n" if lines else ""), encoding="utf-8")
    return checksum_path


def merge_sources(
    tag: str,
    sources: dict[str, Path],
    out_dir: Path,
    notes_file: Path,
    *,
    require_extension: bool = False,
    expect_linux_sha256: str | None = None,
) -> dict:
    """校验并合并三端产物；失败时抛 MergeError 且不触碰已有 out_dir。"""
    normalized_tag = normalize_tag(tag)
    errors: list[str] = []

    missing_platforms = [p for p in PLATFORMS if p not in sources]
    if missing_platforms:
        errors.append(f"缺少平台来源：{', '.join(missing_platforms)}")
    unknown = sorted(set(sources) - set(SOURCE_KEYS))
    if unknown:
        errors.append(f"未知来源平台：{', '.join(unknown)}")

    include_extension = require_extension or EXTENSION_KEY in sources
    if require_extension and EXTENSION_KEY not in sources:
        errors.append("已要求扩展资产（--require-extension），缺少 --source extension=DIR")

    if not notes_file.is_file():
        errors.append(f"发版说明文件不存在：{notes_file}")
        notes_text = ""
    else:
        notes_text = notes_file.read_text(encoding="utf-8")
        errors.extend(f"发版说明：{item}" for item in release_verify.verify_notes(notes_text, normalized_tag))

    validated: dict[str, dict[str, Path]] = {}
    for key in SOURCE_KEYS:
        if key not in sources:
            continue
        mapping, source_errors = validate_source(
            key, sources[key], normalized_tag, expected_names_for(key, normalized_tag)
        )
        validated[key] = mapping
        errors.extend(source_errors)

    if expect_linux_sha256 is not None:
        expected = expect_linux_sha256.strip().lower()
        if not re.fullmatch(r"[0-9a-f]{64}", expected):
            errors.append(
                f"--expect-linux-sha256 必须是 64 位 SHA-256，收到：{expect_linux_sha256!r}"
            )
        else:
            linux_names = expected_names_for("linux", normalized_tag)
            linux_path = validated.get("linux", {}).get(linux_names[0])
            if linux_path is None:
                errors.append("缺少 Linux 原包，无法核对候选 SHA-256")
            else:
                actual = release_verify.sha256_file(linux_path)
                if actual != expected:
                    errors.append(
                        f"linux 原包 SHA-256 与候选 manifest 不一致（期望候选 {expected}，实际 {actual}）；"
                        "拒绝合并非候选原包"
                    )

    if errors:
        raise MergeError("\n".join(errors))

    out_dir = Path(out_dir)
    parent = out_dir.parent
    try:
        parent.mkdir(parents=True, exist_ok=True)
    except OSError as exc:
        raise MergeError(f"无法创建输出目录父路径 {parent}：{exc}") from exc

    stage = Path(tempfile.mkdtemp(prefix=".fullfold-release-merge-", dir=str(parent)))
    try:
        for key in SOURCE_KEYS:
            for name, path in validated.get(key, {}).items():
                shutil.copy2(path, stage / name)
        write_checksums(stage)

        verify_errors, _notes = release_verify.verify_dist(
            stage,
            normalized_tag,
            list(PLATFORMS),
            partial=False,
            require_extension=include_extension,
            host=None,
        )
        verify_errors.extend(release_verify.verify_notes(notes_text, normalized_tag))
        if verify_errors:
            raise MergeError(
                "合并产物未通过 release_verify 规则：\n"
                + "\n".join(f"- {item}" for item in verify_errors)
            )

        if out_dir.exists():
            if not out_dir.is_dir():
                raise MergeError(f"输出路径不是目录，拒绝覆盖：{out_dir}")
            shutil.rmtree(out_dir)
        os.replace(stage, out_dir)
    except Exception:
        shutil.rmtree(stage, ignore_errors=True)
        raise

    assets = sorted(path.name for path in out_dir.iterdir() if path.is_file())
    return {
        "tag": normalized_tag,
        "out_dir": out_dir,
        "assets": assets,
        "checksum": out_dir / CHECKSUM_FILE,
        "extension": include_extension,
    }


# ---------------------------------------------------------------------------
# 自测（离线、临时目录、合成假产物）
# ---------------------------------------------------------------------------


def _sha256_bytes(data: bytes) -> str:
    import hashlib

    return hashlib.sha256(data).hexdigest()


def _make_source(
    root: Path,
    key: str,
    tag: str,
    *,
    contents: dict[str, bytes] | None = None,
    fragment_entries: dict[str, str] | None = None,
    write_fragment: bool = True,
) -> Path:
    directory = root / key
    directory.mkdir(parents=True, exist_ok=True)
    if contents is None:
        names = expected_names_for(key, tag)
        contents = {name: f"fake-{key}-{name}".encode("utf-8") for name in names}
    for name, data in contents.items():
        (directory / name).write_bytes(data)
    if write_fragment:
        if fragment_entries is None:
            fragment_entries = {
                name: _sha256_bytes(data) for name, data in sorted(contents.items())
            }
        lines = [f"{digest}  {name}" for name, digest in sorted(fragment_entries.items())]
        (directory / CHECKSUM_FILE).write_text(
            "\n".join(lines) + ("\n" if lines else ""), encoding="utf-8"
        )
    return directory


def _make_notes(root: Path, tag: str, *, tag_in_text: str | None = None) -> Path:
    path = root / "release-notes.md"
    shown = tag if tag_in_text is None else tag_in_text
    path.write_text(
        f"## Fullfold {shown} · 更新亮点 / What's New\n\n- Fake release note for merge self-test ({shown}).\n",
        encoding="utf-8",
    )
    return path


def self_test() -> int:
    cases: list[tuple[str, bool]] = []

    def expect(name: str, ok: bool) -> None:
        cases.append((name, ok))

    tag = "v1.2.3"

    def base_sources(root: Path, *, extension: bool = False) -> dict[str, Path]:
        result = {
            key: _make_source(root, key, tag) for key in PLATFORMS
        }
        if extension:
            result[EXTENSION_KEY] = _make_source(root, EXTENSION_KEY, tag)
        return result

    with tempfile.TemporaryDirectory(prefix="fullfold-merge-test-") as raw_tmp:
        tmp = Path(raw_tmp)

        # 1. 成功合并：重算总表并被 release_verify 规则接受。
        case_root = tmp / "ok"
        sources = base_sources(case_root / "sources")
        out = case_root / "merged"
        notes = _make_notes(case_root, tag)
        result = merge_sources(tag, sources, out, notes)
        checksum_text = (out / CHECKSUM_FILE).read_text(encoding="utf-8")
        expected_assets = sorted(
            name for names in release_verify.expected_asset_names(tag).values() for name in names
        )
        expect("成功合并产出全部资产", sorted(result["assets"]) == sorted(expected_assets + [CHECKSUM_FILE]))
        expect(
            "总 SHA256SUMS 按文件名排序且覆盖全部资产",
            [line.split("  ", 1)[1] for line in checksum_text.splitlines()] == expected_assets,
        )
        parsed, parse_errors = release_verify.parse_checksums(checksum_text)
        expect(
            "总 SHA256SUMS 哈希逐项匹配",
            not parse_errors
            and all(parsed[name] == release_verify.sha256_file(out / name) for name in expected_assets),
        )
        errors, _ = release_verify.verify_dist(
            out, tag, list(PLATFORMS), partial=False, require_extension=False, host=None
        )
        expect("合并结果通过 release_verify.verify_dist", not errors)

        # 2. 带扩展来源时一并合并。
        ext_root = tmp / "with-ext"
        ext_sources = base_sources(ext_root / "sources", extension=True)
        ext_out = ext_root / "merged"
        ext_notes = _make_notes(ext_root, tag)
        ext_result = merge_sources(
            tag, ext_sources, ext_out, ext_notes, require_extension=True
        )
        expect(
            "带扩展发布合并产出扩展 zip",
            release_verify.extension_asset_name(tag) in ext_result["assets"],
        )

        # 3. 缺平台来源。
        miss_platform_root = tmp / "miss-platform"
        sources = base_sources(miss_platform_root / "sources")
        sources.pop("linux")
        try:
            merge_sources(tag, sources, miss_platform_root / "merged", _make_notes(miss_platform_root, tag))
            ok = False
        except MergeError as exc:
            ok = "缺少平台来源" in str(exc) and "linux" in str(exc)
        expect("缺平台来源被拦截", ok)

        # 4. 来源缺资产。
        miss_asset_root = tmp / "miss-asset"
        sources = base_sources(miss_asset_root / "sources")
        target = sources["windows"] / f"Fullfold-{tag}-windows-x64.zip"
        target.unlink()
        try:
            merge_sources(tag, sources, miss_asset_root / "merged", _make_notes(miss_asset_root, tag))
            ok = False
        except MergeError as exc:
            ok = "缺少资产" in str(exc)
        expect("缺资产被拦截", ok)

        # 5. 来源缺 SHA256SUMS 片段。
        miss_sum_root = tmp / "miss-sum"
        sources = base_sources(miss_sum_root / "sources")
        (sources["linux"] / CHECKSUM_FILE).unlink()
        try:
            merge_sources(tag, sources, miss_sum_root / "merged", _make_notes(miss_sum_root, tag))
            ok = False
        except MergeError as exc:
            ok = "缺少 SHA256SUMS.txt 片段" in str(exc)
        expect("缺端点校验和片段被拦截", ok)

        # 6. 来源文件被篡改导致哈希不匹配。
        bad_hash_root = tmp / "bad-hash"
        sources = base_sources(bad_hash_root / "sources")
        target = sources["macos"] / f"Fullfold-{tag}-macos-arm64.dmg"
        target.write_bytes(target.read_bytes() + b"tampered")
        try:
            merge_sources(tag, sources, bad_hash_root / "merged", _make_notes(bad_hash_root, tag))
            ok = False
        except MergeError as exc:
            ok = "SHA256 不一致" in str(exc)
        expect("来源哈希不匹配被拦截", ok)

        # 7. 来源资产 tag 不一致。
        wrong_tag_root = tmp / "wrong-tag"
        sources = base_sources(wrong_tag_root / "sources")
        old_tag = "v0.9.9"
        sources["windows"] = _make_source(
            wrong_tag_root / "sources-old",
            "windows",
            old_tag,
        )
        try:
            merge_sources(tag, sources, wrong_tag_root / "merged", _make_notes(wrong_tag_root, tag))
            ok = False
        except MergeError as exc:
            text = str(exc)
            ok = "tag 不一致" in text and old_tag in text
        expect("资产 tag 不一致被拦截", ok)

        # 8. 多余未知文件。
        extra_root = tmp / "extra"
        sources = base_sources(extra_root / "sources")
        (sources["linux"] / "stray.txt").write_text("extra", encoding="utf-8")
        try:
            merge_sources(tag, sources, extra_root / "merged", _make_notes(extra_root, tag))
            ok = False
        except MergeError as exc:
            ok = "多余文件" in str(exc)
        expect("多余文件被拦截", ok)

        # 9. 要求扩展但缺少扩展来源。
        no_ext_root = tmp / "no-ext"
        sources = base_sources(no_ext_root / "sources")
        try:
            merge_sources(
                tag, sources, no_ext_root / "merged", _make_notes(no_ext_root, tag), require_extension=True
            )
            ok = False
        except MergeError as exc:
            ok = "缺少 --source extension" in str(exc)
        expect("要求扩展但缺扩展来源被拦截", ok)

        # 10. 发版说明缺少 tag。
        bad_notes_root = tmp / "bad-notes"
        sources = base_sources(bad_notes_root / "sources")
        try:
            merge_sources(
                tag,
                sources,
                bad_notes_root / "merged",
                _make_notes(bad_notes_root, tag, tag_in_text="v9.9.9"),
            )
            ok = False
        except MergeError as exc:
            ok = "发版说明" in str(exc)
        expect("发版说明缺 tag 被拦截", ok)

        # 11. 校验失败时不得覆盖已有输出目录。
        keep_root = tmp / "keep-existing"
        sources = base_sources(keep_root / "sources")
        existing_out = keep_root / "merged"
        existing_out.mkdir(parents=True)
        marker = existing_out / "keep.txt"
        marker.write_text("old-output", encoding="utf-8")
        target = sources["linux"] / f"Fullfold-{tag}-linux-x86_64.tar.gz"
        target.write_bytes(target.read_bytes() + b"tampered")
        try:
            merge_sources(tag, sources, existing_out, _make_notes(keep_root, tag))
            ok = False
        except MergeError:
            ok = marker.is_file() and marker.read_text(encoding="utf-8") == "old-output"
        expect("合并失败不覆盖已有输出目录", ok)

        # 12. 候选 Linux 原包 SHA 匹配放行；篡改/错 SHA 拒绝。
        cand_root = tmp / "candidate-sha"
        sources = base_sources(cand_root / "sources")
        linux_name = f"Fullfold-{tag}-linux-x86_64.tar.gz"
        linux_sha = release_verify.sha256_file(sources["linux"] / linux_name)
        try:
            merge_sources(
                tag,
                sources,
                cand_root / "merged-ok",
                _make_notes(cand_root, tag),
                expect_linux_sha256=linux_sha,
            )
            ok = True
        except MergeError:
            ok = False
        expect("候选 Linux 原包 SHA 匹配放行", ok)
        mismatch_root = tmp / "candidate-sha-mismatch"
        sources = base_sources(mismatch_root / "sources")
        try:
            merge_sources(
                tag,
                sources,
                mismatch_root / "merged",
                _make_notes(mismatch_root, tag),
                expect_linux_sha256="0" * 64,
            )
            ok = False
        except MergeError as exc:
            ok = "候选 manifest 不一致" in str(exc)
        expect("候选 Linux 原包 SHA 不匹配被拦截（拒绝重编/换包）", ok)

    failed = [name for name, ok in cases if not ok]
    for name, ok in cases:
        print(("✓ " if ok else "✗ ") + name)
    if failed:
        print(f"自测失败：{len(failed)} 项未通过", file=sys.stderr)
        return 1
    print(f"release_merge 自测通过：{len(cases)} 项。")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Fullfold 三端发版产物合并与校验")
    parser.add_argument("--self-test", action="store_true", help="离线自测（临时目录合成假产物）")
    parser.add_argument("--tag", help="发布 tag（缺省取 Cargo.toml workspace 版本）")
    parser.add_argument(
        "--source",
        action="append",
        default=[],
        metavar="PLATFORM=DIR",
        help="平台来源目录（windows/macos/linux，可重复；扩展发布加 extension=DIR）",
    )
    parser.add_argument("--out", help="合并输出目录（默认 dist/<tag>）")
    parser.add_argument("--notes-file", help="GitHub Release 发版说明 Markdown 文件")
    parser.add_argument(
        "--require-extension", action="store_true", help="要求包含扩展离线 zip"
    )
    parser.add_argument(
        "--expect-linux-sha256",
        help="候选 manifest 记录的 Linux 原包 SHA-256；不一致时拒绝合并（防止重编/换包）",
    )
    args = parser.parse_args(argv)

    if args.self_test:
        return self_test()

    try:
        tag = normalize_tag(args.tag or release_verify.default_tag(ROOT))
    except MergeError as exc:
        print(f"✗ {exc}", file=sys.stderr)
        return 2
    if not args.notes_file:
        print("✗ 缺少 --notes-file（完整发版校验必须提供发版说明）", file=sys.stderr)
        return 2
    try:
        sources = parse_source_specs(args.source)
    except MergeError as exc:
        for line in str(exc).splitlines():
            print(f"✗ {line}", file=sys.stderr)
        return 2

    out_dir = Path(args.out) if args.out else ROOT / "dist" / tag
    try:
        result = merge_sources(
            tag,
            sources,
            out_dir,
            Path(args.notes_file),
            require_extension=args.require_extension,
            expect_linux_sha256=args.expect_linux_sha256,
        )
    except MergeError as exc:
        for line in str(exc).splitlines():
            print(f"✗ {line}", file=sys.stderr)
        print("\n发版产物合并不通过，未生成可发布目录。", file=sys.stderr)
        return 1

    print(f"发版产物合并完成（tag={result['tag']}）：{result['out_dir']}")
    for name in result["assets"]:
        print(f"  - {name}")
    print(f"  - {CHECKSUM_FILE}")
    if result["extension"]:
        print("  - 已包含扩展离线包")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
