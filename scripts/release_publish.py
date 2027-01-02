#!/usr/bin/env python3
"""Fullfold 本机直发编排：发版前门禁 → 草稿上传 → 远端核对 → 公开 → 线上验真。

长期发版规范：macOS / Windows 安装包在对应本机编打，Linux（及扩展）由 GitHub
Ubuntu 云端打包上传 artifact，合并后的完整 `dist/<tag>/` 在本机用本脚本发布。

脚本只做薄编排，全部复用现有门禁（不复制校验逻辑）：
  1. 发版前门禁：hygiene --tag、layers、payload_limits、extension_version、
     version_assets --check、licences --check、release_features、shared_mock --check、
     artifact_verify/release_verify/release_online_verify 规则自测、
     `release_online_verify.py --tag TAG --check-repo-sync`（离线阻断官网/README 漂移）、
     `release_ci_gate.py --tag TAG --commit COMMIT`（要求待发布提交已有完整 CI：Full gates、
     三端 Rust 与手动 ci.yml 严格 Windows 矩阵全部成功且 SHA 匹配）、
     `release_candidate.py gate --tag TAG --commit COMMIT --verify-linux-file ...`（默认
     与 release.yml/编排器共用同一短校验（复用 release_ci_gate 选定的可信 run/attempt）：
     干净冷启动验证记录/未过期/原包 SHA-256 逐字节一致，缺包/过期/错版本/错来源/篡改/
     验证不符均阻断，禁止本机重编绕道）、
     `release_verify.py --tag TAG --dist DIST --profile dist --platforms all --notes-file ...`
     （含扩展升号红线、发版说明、资产命名/数量与 SHA256SUMS 逐项校验）；
  2. 先草稿后公开：创建或续传草稿 Release，上传全部资产；
  3. 远端核对：远端资产清单与本地逐项一致（名称 + 字节数），`gh release view --json
     assets` 返回的资产 `digest` 与本地一致（Linux 原包必须等于本地/候选原包 SHA-256），
     且远端 `SHA256SUMS.txt` 与本地逐字节一致，任一不符立即中止、不公开；
  4. `gh release edit <tag> --draft=false` 公开；
  5. 发布后线上验真：`release_online_verify.py --tag TAG --online --website
     website/index.html --check-repo-sync [--require-extension]`，失败打印回滚提示并非零退出。

禁止覆盖已公开的同名 Release；发现非草稿 release 会直接拒绝。

用法：
  python3 scripts/release_publish.py --self-test
  python3 scripts/release_publish.py --tag vx.y.z --dist dist/vx.y.z \\
      --notes-file <发版说明.md> [--require-extension] [--draft-only] [--dry-run]
  # 无正式标签/草稿的只读预演：显式传完整 40 位候选提交 SHA（--commit 仅允许与 --dry-run 同用）
  python3 scripts/release_publish.py --tag vx.y.z --dist dist/vx.y.z \\
      --notes-file <发版说明.md> --dry-run --commit <完整 40 位候选 SHA>
  # 交给上层编排在官网/更新中转同步后再验真时追加 --defer-online-verify
  python3 scripts/release_publish.py --tag vx.y.z --dist dist/vx.y.z \\
      --notes-file <发版说明.md> [--require-extension] [--defer-online-verify]

退出码：0 通过，1 门禁/上传/验真失败，2 用法错误。
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
import tempfile
from dataclasses import dataclass
from pathlib import Path

SCRIPTS_DIR = Path(__file__).resolve().parent
ROOT = SCRIPTS_DIR.parent
sys.path.insert(0, str(SCRIPTS_DIR))
import release_verify  # noqa: E402

CHECKSUM_FILE = release_verify.CHECKSUM_FILE


@dataclass
class RunResult:
    returncode: int
    stdout: str = ""
    stderr: str = ""


def run_command(cmd: list[str], *, cwd: Path | str | None = None) -> RunResult:
    try:
        proc = subprocess.run(
            cmd,
            cwd=str(cwd) if cwd is not None else None,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
        )
    except OSError as exc:
        return RunResult(127, "", str(exc))
    return RunResult(proc.returncode, proc.stdout, proc.stderr)


def online_verify_command(tag: str, require_extension: bool) -> list[str]:
    cmd = [
        sys.executable,
        "scripts/release_online_verify.py",
        "--tag",
        tag,
        "--online",
        "--website",
        "website/index.html",
        "--check-repo-sync",
    ]
    if require_extension:
        cmd.append("--require-extension")
    return cmd


def preflight_commands(
    tag: str,
    dist: Path,
    notes_file: Path,
    require_extension: bool,
    *,
    commit: str | None = None,
) -> list[tuple[str, list[str]]]:
    commit_ref = commit or tag
    py = sys.executable
    verify_cmd = [
        py,
        "scripts/release_verify.py",
        "--tag",
        tag,
        "--dist",
        str(dist),
        "--profile",
        "dist",
        "--platforms",
        "all",
        "--notes-file",
        str(notes_file),
    ]
    if require_extension:
        verify_cmd.append("--require-extension")
    return [
        ("仓库卫生门禁（含 tag 校验）", [py, "scripts/hygiene.py", "--tag", tag]),
        ("分层依赖门禁", [py, "scripts/layers.py"]),
        ("共享载荷限额一致性", [py, "scripts/payload_limits.py"]),
        ("插件版本一致性", [py, "scripts/extension_version.py"]),
        ("版本资产一致性", [py, "scripts/version_assets.py", "--check"]),
        ("第三方许可检查", [py, "scripts/licences.py", "--check"]),
        ("发版特性白名单", [py, "scripts/release_features.py"]),
        ("合成样本库校验", [py, "scripts/shared_mock.py", "--check"]),
        ("打包产物验真规则自测", [py, "scripts/artifact_verify.py", "--self-test"]),
        ("发版成品规则自测", [py, "scripts/release_verify.py", "--self-test"]),
        ("线上验真规则自测", [py, "scripts/release_online_verify.py", "--self-test"]),
        (
            "发版前在线同步预检（官网/README 漂移阻断）",
            [
                py,
                "scripts/release_online_verify.py",
                "--tag",
                tag,
                "--check-repo-sync",
            ],
        ),
        (
            "发版提交完整 CI 校验（Full gates + 三端 Rust + 手动严格 Windows 矩阵）",
            [
                py,
                "scripts/release_ci_gate.py",
                "--tag",
                tag,
                "--commit",
                commit_ref,
            ],
        ),
        (
            "候选原包与干净冷启动验证校验（同一提交/版本/原包 SHA）",
            [
                py,
                "scripts/release_candidate.py",
                "gate",
                "--tag",
                tag,
                "--commit",
                commit_ref,
                "--verify-linux-file",
                str(dist / release_verify.expected_asset_names(tag)["linux"][0]),
            ],
        ),
        ("发版产物完整校验（release_verify）", verify_cmd),
    ]


def _print_result_output(result: RunResult, *, stream=sys.stdout) -> None:
    if result.stdout:
        print(result.stdout, end="" if result.stdout.endswith("\n") else "\n", file=stream)
    if result.stderr:
        print(result.stderr, end="" if result.stderr.endswith("\n") else "\n", file=sys.stderr)


def _local_assets(dist: Path) -> tuple[dict[str, Path], str | None]:
    if not dist.is_dir():
        return {}, f"dist 目录不存在：{dist}"
    entries = sorted(dist.iterdir())
    subdirs = [entry.name for entry in entries if not entry.is_file()]
    if subdirs:
        return {}, f"dist 目录含未识别子目录：{', '.join(subdirs)}"
    files = {entry.name: entry for entry in entries if entry.is_file()}
    if not files:
        return {}, f"dist 目录为空：{dist}"
    if CHECKSUM_FILE not in files:
        return {}, f"dist 目录缺少 {CHECKSUM_FILE}：{dist}"
    return files, None


def run_publish(
    tag_raw: str,
    dist_raw: Path | str,
    notes_raw: Path | str,
    *,
    require_extension: bool = False,
    draft_only: bool = False,
    dry_run: bool = False,
    defer_online_verify: bool = False,
    commit_raw: str | None = None,
    runner=run_command,
    root: Path = ROOT,
) -> int:
    tag = release_verify.normalize_tag(tag_raw)
    if tag is None:
        print(f"✗ 非法版本标签：{tag_raw!r}（示例：v0.1.8）", file=sys.stderr)
        return 2
    commit: str | None = None
    if commit_raw is not None:
        if not dry_run:
            print("✗ --commit 只允许与只读预演 --dry-run 一起使用；正式发布必须以本地 tag 提交为准。", file=sys.stderr)
            return 2
        if not re.fullmatch(r"[0-9a-f]{40}", commit_raw):
            print(f"✗ --commit 必须是完整 40 位小写提交 SHA：{commit_raw!r}", file=sys.stderr)
            return 2
        commit = commit_raw
    dist = Path(dist_raw).resolve()
    notes_file = Path(notes_raw).resolve()
    if not notes_file.is_file():
        print(f"✗ 发版说明文件不存在：{notes_file}", file=sys.stderr)
        return 1
    local_files, asset_error = _local_assets(dist)
    if asset_error:
        print(f"✗ {asset_error}", file=sys.stderr)
        return 1

    for label, cmd in preflight_commands(tag, dist, notes_file, require_extension, commit=commit):
        print(f"\n▶ 前置门禁：{label}")
        result = runner(cmd, cwd=root)
        if result.stdout:
            print(result.stdout, end="" if result.stdout.endswith("\n") else "\n")
        if result.stderr:
            print(result.stderr, end="" if result.stderr.endswith("\n") else "\n", file=sys.stderr)
        if result.returncode != 0:
            print(
                f"\n✗ 发版前置门禁失败：{label}（退出码 {result.returncode}）。"
                "已中止，未调用 gh，Release 未改动。",
                file=sys.stderr,
            )
            return 1
        print(f"  ✓ {label}")

    asset_names = sorted(local_files)
    online_cmd = online_verify_command(tag, require_extension)

    if dry_run:
        commit_label = commit or tag
        print(f"\n[dry-run] 前置门禁全部通过，tag={tag}，commit={commit_label}，将按以下顺序操作：")
        print(f"  - 检查 gh release view {tag}（非草稿则拒绝；已有草稿则续传）")
        print(f"  - gh release create/upload（--draft，资产 {len(asset_names)} 个）")
        print(f"  - 核对远端资产清单/字节数与 {CHECKSUM_FILE} 内容")
        if draft_only:
            print("  - --draft-only：停在草稿，不公开")
        else:
            print(f"  - gh release edit {tag} --draft=false")
            print("  - " + " ".join(online_cmd))
        print("  [dry-run] 未调用 gh，未改动任何 Release。")
        return 0

    view_cmd = ["gh", "release", "view", tag, "--json", "isDraft,assets"]
    print(f"\n▶ 查询 Release 状态：gh release view {tag}")
    view = runner(view_cmd, cwd=root)
    existing_draft = False
    if view.returncode == 0:
        try:
            payload = json.loads(view.stdout)
        except json.JSONDecodeError as exc:
            print(f"✗ 无法解析 gh release view 输出：{exc}", file=sys.stderr)
            return 1
        if not isinstance(payload, dict):
            print("✗ gh release view 输出不是 JSON 对象", file=sys.stderr)
            return 1
        if payload.get("isDraft") is not True:
            print(
                f"✗ Release {tag} 已存在且不是草稿，拒绝覆盖已公开版本。"
                "如需修订请发布下一个补丁版本；确需撤下时先手动 --draft=true。",
                file=sys.stderr,
            )
            return 1
        existing_draft = True
        print(f"  发现已有草稿 Release {tag}，将续传资产并更新说明。")
    else:
        detail = f"{view.stdout}\n{view.stderr}".lower()
        if not any(token in detail for token in ("not found", "404", "could not find")):
            print(
                f"✗ 无法查询 Release {tag} 状态（退出码 {view.returncode}）："
                f"{view.stderr.strip() or view.stdout.strip()}",
                file=sys.stderr,
            )
            return 1
        print(f"  未发现既有 Release {tag}，将创建草稿。")

    if existing_draft:
        upload_cmd = ["gh", "release", "upload", tag, *asset_names, "--clobber"]
        print(f"\n▶ 上传资产到草稿 Release（--clobber）：{len(asset_names)} 个文件")
        result = runner(upload_cmd, cwd=dist)
        if result.returncode != 0:
            _print_result_output(result, stream=sys.stderr)
            print(
                f"\n✗ 上传草稿资产失败（退出码 {result.returncode}），Release 保持草稿。",
                file=sys.stderr,
            )
            return 1
        edit_notes_cmd = [
            "gh",
            "release",
            "edit",
            tag,
            "--draft",
            "--notes-file",
            str(notes_file),
        ]
        print("▶ 刷新草稿 Release 说明")
        result = runner(edit_notes_cmd, cwd=root)
        if result.returncode != 0:
            _print_result_output(result, stream=sys.stderr)
            print(
                f"\n✗ 更新草稿 Release 说明失败（退出码 {result.returncode}）。",
                file=sys.stderr,
            )
            return 1
    else:
        create_cmd = [
            "gh",
            "release",
            "create",
            tag,
            *asset_names,
            "--draft",
            "--title",
            f"Fullfold {tag}",
            "--notes-file",
            str(notes_file),
        ]
        print(f"\n▶ 创建草稿 Release 并上传资产：{len(asset_names)} 个文件")
        result = runner(create_cmd, cwd=dist)
        if result.returncode != 0:
            _print_result_output(result, stream=sys.stderr)
            print(
                f"\n✗ 创建草稿 Release 失败（退出码 {result.returncode}）。",
                file=sys.stderr,
            )
            return 1

    # 核对远端资产清单（名称 + 字节数）。
    remote_view_cmd = ["gh", "release", "view", tag, "--json", "assets"]
    print("\n▶ 核对草稿远端资产清单与字节数")
    remote_view = runner(remote_view_cmd, cwd=root)
    if remote_view.returncode != 0:
        _print_result_output(remote_view, stream=sys.stderr)
        print(
            f"✗ 无法读取草稿 Release {tag} 的远端资产清单（退出码 {remote_view.returncode}）。",
            file=sys.stderr,
        )
        return 1
    try:
        remote_payload = json.loads(remote_view.stdout)
        remote_list = remote_payload.get("assets")
        if not isinstance(remote_list, list):
            raise ValueError("缺少 assets 数组")
        remote_sizes: dict[str, int] = {}
        remote_digests: dict[str, str] = {}
        for item in remote_list:
            if not isinstance(item, dict) or not isinstance(item.get("name"), str):
                raise ValueError("资产条目缺少 name")
            size = item.get("size")
            if not isinstance(size, int) or isinstance(size, bool):
                raise ValueError(f"资产 {item['name']} 缺少整数 size")
            remote_sizes[item["name"]] = size
            digest = item.get("digest")
            if isinstance(digest, str) and digest.strip():
                remote_digests[item["name"]] = digest.strip()
            elif digest is not None and not isinstance(digest, str):
                raise ValueError(f"资产 {item['name']} 的 digest 字段类型非法")
    except (json.JSONDecodeError, ValueError) as exc:
        print(f"✗ 无法解析远端资产清单：{exc}", file=sys.stderr)
        return 1

    expected_names = sorted(local_files)
    remote_names = sorted(remote_sizes)
    if expected_names != remote_names:
        missing = [name for name in expected_names if name not in remote_sizes]
        extra = [name for name in remote_names if name not in local_files]
        print(f"✗ 草稿 Release {tag} 远端资产清单与本地不一致，拒绝公开：", file=sys.stderr)
        if missing:
            print(f"  - 远端缺少：{', '.join(missing)}", file=sys.stderr)
        if extra:
            print(f"  - 远端多余：{', '.join(extra)}", file=sys.stderr)
        return 1
    size_mismatches = [
        f"{name}（本地 {local_files[name].stat().st_size}，远端 {remote_sizes[name]}）"
        for name in expected_names
        if local_files[name].stat().st_size != remote_sizes[name]
    ]
    if size_mismatches:
        print(f"✗ 草稿 Release {tag} 远端资产字节数与本地不一致，拒绝公开：", file=sys.stderr)
        for item in size_mismatches:
            print(f"  - {item}", file=sys.stderr)
        return 1
    if CHECKSUM_FILE not in remote_sizes:
        print(f"✗ 草稿 Release {tag} 缺少远端 {CHECKSUM_FILE}。", file=sys.stderr)
        return 1
    linux_asset = release_verify.expected_asset_names(tag)["linux"][0]
    digest_problems: list[str] = []
    for name in expected_names:
        raw_digest = remote_digests.get(name)
        if raw_digest is None:
            if name == linux_asset:
                digest_problems.append(f"{name}（远端缺少 digest，无法确认与候选原包 SHA-256 一致）")
            continue
        normalized = (
            raw_digest[7:].lower()
            if raw_digest.lower().startswith("sha256:") and len(raw_digest) == 71
            else raw_digest.lower()
        )
        local_sha = release_verify.sha256_file(local_files[name])
        if normalized != local_sha:
            digest_problems.append(
                f"{name}（远端 digest={raw_digest}，本地 SHA-256={local_sha}）"
            )
    if digest_problems:
        print(f"✗ 草稿 Release {tag} 远端资产 SHA-256 与本地不一致，拒绝公开：", file=sys.stderr)
        for item in digest_problems:
            print(f"  - {item}", file=sys.stderr)
        return 1
    print(
        f"  ✓ 远端资产清单一致：{len(expected_names)} 个文件，字节数全部匹配，"
        f"Linux 原包及已有 digest 的 SHA-256 全部一致"
    )

    # 下载远端 SHA256SUMS.txt 与本地逐字节比对。
    print(f"▶ 核对远端 {CHECKSUM_FILE} 内容")
    with tempfile.TemporaryDirectory(prefix="fullfold-release-publish-") as tmp:
        download_cmd = [
            "gh",
            "release",
            "download",
            tag,
            "--pattern",
            CHECKSUM_FILE,
            "--dir",
            tmp,
            "--clobber",
        ]
        download = runner(download_cmd, cwd=root)
        if download.returncode != 0:
            _print_result_output(download, stream=sys.stderr)
            print(
                f"✗ 下载远端 {CHECKSUM_FILE} 失败（退出码 {download.returncode}）。",
                file=sys.stderr,
            )
            return 1
        downloaded = Path(tmp) / CHECKSUM_FILE
        if not downloaded.is_file():
            print(f"✗ 远端未下载到 {CHECKSUM_FILE}。", file=sys.stderr)
            return 1
        if downloaded.read_bytes() != local_files[CHECKSUM_FILE].read_bytes():
            print(
                f"✗ 远端 {CHECKSUM_FILE} 与本地不一致，拒绝公开；请重新上传草稿资产。",
                file=sys.stderr,
            )
            return 1
    print(f"  ✓ 远端 {CHECKSUM_FILE} 与本地逐字节一致")

    if draft_only:
        print(
            f"\n✅ 草稿 {tag} 已上传并完成远端核对（--draft-only，未公开）。"
            "\n确认无误后执行："
            f"\n  gh release edit {tag} --draft=false"
            f"\n  {' '.join(online_cmd)}"
        )
        return 0

    publish_cmd = ["gh", "release", "edit", tag, "--draft=false"]
    print(f"\n▶ 公开 Release：gh release edit {tag} --draft=false")
    publish = runner(publish_cmd, cwd=root)
    if publish.returncode != 0:
        _print_result_output(publish, stream=sys.stderr)
        print(
            f"\n✗ 公开 Release {tag} 失败（退出码 {publish.returncode}），仍在草稿状态。",
            file=sys.stderr,
        )
        return 1
    print(f"  ✓ 已公开 {tag}")
    if defer_online_verify:
        print(
            "  （--defer-online-verify：线上验真延后，由上层编排在官网部署与更新中转刷新后执行）"
        )
        return 0

    print(f"  ✓ 已公开 {tag}，开始发布后线上验真")
    print("\n▶ 发布后线上验真（release_online_verify --online --check-repo-sync）")
    online = runner(online_cmd, cwd=root)
    if online.stdout:
        print(online.stdout, end="" if online.stdout.endswith("\n") else "\n")
    if online.stderr:
        print(online.stderr, end="" if online.stderr.endswith("\n") else "\n", file=sys.stderr)
    if online.returncode != 0:
        print(
            "\n✗ 发布后线上验真失败（线上资产/校验和/官网/README 未通过）。",
            file=sys.stderr,
        )
        print("  请先暂停分发并排查，详见 docs/RELEASE.md 回滚章节：", file=sys.stderr)
        print(f"    gh release edit {tag} --draft=true", file=sys.stderr)
        print("    " + " ".join(online_cmd), file=sys.stderr)
        return 1
    print(f"\n✅ Release {tag} 已公开并通过线上验真。")
    return 0


# ---------------------------------------------------------------------------
# 自测（离线；注入假 runner 与临时合成产物，不调用 gh/网络）
# ---------------------------------------------------------------------------


def _sha256(data: bytes) -> str:
    import hashlib

    return hashlib.sha256(data).hexdigest()


def _make_case(
    root: Path,
    tag: str,
    *,
    require_extension: bool = False,
) -> tuple[Path, Path, bytes]:
    dist = root / "dist"
    dist.mkdir(parents=True, exist_ok=True)
    names = [
        name
        for group in release_verify.expected_asset_names(tag).values()
        for name in group
    ]
    if require_extension:
        names.append(release_verify.extension_asset_name(tag))
    lines = []
    for name in sorted(names):
        data = f"fake-asset-{name}".encode("utf-8")
        (dist / name).write_bytes(data)
        lines.append(f"{_sha256(data)}  {name}")
    sums = ("\n".join(lines) + "\n").encode("utf-8")
    (dist / CHECKSUM_FILE).write_bytes(sums)
    notes = root / "notes.md"
    notes.write_text(
        f"## Fullfold {tag} · 更新亮点 / What's New\n\n- Fake notes for publish self-test ({tag}).\n",
        encoding="utf-8",
    )
    return dist, notes, sums


def _fake_runner(
    dist: Path,
    sums: bytes,
    *,
    existing: str | None = None,
    preflight_fail: str | None = None,
    create_fail: bool = False,
    publish_fail: bool = False,
    online_fail: bool = False,
    remote_mutator=None,
    sum_mismatch: bool = False,
):
    calls: list[list[str]] = []
    state = {"status": existing, "uploaded": False}

    def remote_assets() -> list[dict]:
        assets = [
            {
                "name": path.name,
                "size": path.stat().st_size,
                "digest": f"sha256:{_sha256(path.read_bytes())}",
            }
            for path in sorted(dist.iterdir(), key=lambda item: item.name)
            if path.is_file()
        ]
        if remote_mutator is not None:
            assets = remote_mutator(assets)
        return assets

    def runner(cmd: list[str], *, cwd=None) -> RunResult:
        calls.append(list(cmd))
        joined = " ".join(cmd)
        if cmd[0] != "gh":
            if "scripts/release_online_verify.py" in joined and "--online" in cmd and online_fail:
                return RunResult(1, "", "simulated online failure\n")
            if preflight_fail and preflight_fail in joined:
                return RunResult(1, "simulated gate failure\n", "gate error\n")
            return RunResult(0)
        if cmd[:3] == ["gh", "release", "view"] and "--json" in cmd:
            kind = cmd[cmd.index("--json") + 1]
            if kind == "isDraft,assets":
                if state["status"] is None:
                    return RunResult(1, "", "release not found")
                if state["status"] == "published":
                    return RunResult(0, json.dumps({"isDraft": False, "assets": []}))
                return RunResult(0, json.dumps({"isDraft": True, "assets": []}))
            if kind == "assets":
                return RunResult(0, json.dumps({"assets": remote_assets()}))
        if cmd[:3] == ["gh", "release", "create"]:
            if create_fail:
                return RunResult(1, "", "create failed")
            state["status"] = "draft"
            state["uploaded"] = True
            return RunResult(0)
        if cmd[:3] == ["gh", "release", "upload"]:
            state["status"] = "draft"
            state["uploaded"] = True
            return RunResult(0)
        if cmd[:3] == ["gh", "release", "edit"]:
            if "--draft=false" in cmd:
                if publish_fail:
                    return RunResult(1, "", "publish failed")
                state["status"] = "published"
                return RunResult(0)
            if "--draft" in cmd:
                return RunResult(0)
        if cmd[:3] == ["gh", "release", "download"]:
            target = Path(cmd[cmd.index("--dir") + 1]) / CHECKSUM_FILE
            target.write_bytes(b"tampered sums\n" if sum_mismatch else sums)
            return RunResult(0)
        return RunResult(0)

    return runner, calls


def _capture(run_publish_call):
    import contextlib
    import io

    out = io.StringIO()
    err = io.StringIO()
    with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
        code = run_publish_call()
    return code, out.getvalue(), err.getvalue()


def self_test() -> int:
    cases: list[tuple[str, bool]] = []
    tag = "v1.2.3"

    def expect(name: str, ok: bool) -> None:
        cases.append((name, ok))

    def prepare(root: Path, *, require_extension: bool = False):
        dist, notes, sums = _make_case(root, tag, require_extension=require_extension)
        return dist, notes, sums

    with tempfile.TemporaryDirectory(prefix="fullfold-publish-test-") as raw_tmp:
        tmp = Path(raw_tmp)

        # 1. 全新发布成功路径与顺序。
        case = tmp / "ok"
        dist, notes, sums = prepare(case)
        runner, calls = _fake_runner(dist, sums)
        code, out, _err = _capture(
            lambda: run_publish(tag, dist, notes, runner=runner, root=case)
        )
        preflight_count = len(preflight_commands(tag, dist, notes, False))
        gh_calls = [cmd for cmd in calls if cmd[0] == "gh"]
        joined = [" ".join(cmd) for cmd in calls]
        expect("全新发布成功", code == 0)
        expect("前置门禁覆盖在线同步与完整产物校验", any("--check-repo-sync" in cmd for cmd in joined)
               and any("scripts/release_verify.py --tag v1.2.3 --dist" in cmd for cmd in joined))
        expect(
            "前置门禁包含待发布提交完整 CI 校验（匹配标签提交）",
            any(
                "scripts/release_ci_gate.py --tag v1.2.3 --commit v1.2.3" in cmd
                for cmd in joined
            ),
        )
        expect(
            "前置门禁包含候选原包 SHA/来源校验（禁止本机重编绕道）",
            any(
                "scripts/release_candidate.py gate --tag v1.2.3 --commit v1.2.3" in cmd
                and "--verify-linux-file" in cmd
                and "Fullfold-v1.2.3-linux-x86_64.tar.gz" in cmd
                for cmd in joined
            ),
        )
        expect("全部前置门禁均执行", len(calls) >= preflight_count and len(gh_calls) >= 5)
        create_idx = next(
            (i for i, cmd in enumerate(calls) if cmd[:3] == ["gh", "release", "create"]),
            -1,
        )
        publish_idx = next(
            (
                i
                for i, cmd in enumerate(calls)
                if cmd[:3] == ["gh", "release", "edit"] and "--draft=false" in cmd
            ),
            -1,
        )
        online_idx = next(
            (
                i
                for i, cmd in enumerate(calls)
                if "scripts/release_online_verify.py" in " ".join(cmd)
                and "--online" in cmd
            ),
            -1,
        )
        expect(
            "草稿创建先于公开，公开先于线上验真",
            create_idx >= 0
            and "--draft" in calls[create_idx]
            and create_idx < publish_idx < online_idx,
        )
        expect(
            "公开后执行线上验真",
            any(
                "scripts/release_online_verify.py" in " ".join(cmd)
                and "--online" in cmd
                and "--check-repo-sync" in cmd
                for cmd in calls
            )
            and "已公开并通过线上验真" in out,
        )

        # 2. 续传已有草稿。
        case = tmp / "draft"
        dist, notes, sums = prepare(case)
        runner, calls = _fake_runner(dist, sums, existing="draft")
        code, _out, _err = _capture(
            lambda: run_publish(tag, dist, notes, runner=runner, root=case)
        )
        expect(
            "已有草稿走 upload --clobber + edit --draft 刷新说明",
            code == 0
            and any(cmd[:3] == ["gh", "release", "upload"] and "--clobber" in cmd for cmd in calls)
            and any(cmd[:3] == ["gh", "release", "edit"] and "--draft" in cmd for cmd in calls)
            and not any(cmd[:3] == ["gh", "release", "create"] for cmd in calls),
        )

        # 3. 已公开 Release 拒绝覆盖。
        case = tmp / "published"
        dist, notes, sums = prepare(case)
        runner, calls = _fake_runner(dist, sums, existing="published")
        code, _out, err = _capture(
            lambda: run_publish(tag, dist, notes, runner=runner, root=case)
        )
        expect(
            "已公开 Release 拒绝覆盖",
            code == 1
            and "不是草稿" in err
            and not any(
                cmd[:3] in (["gh", "release", "create"], ["gh", "release", "upload"])
                or "--draft=false" in cmd
                for cmd in calls
            ),
        )

        # 4. 前置门禁失败（在线同步阻断）不得调用 gh。
        case = tmp / "sync-fail"
        dist, notes, sums = prepare(case)
        runner, calls = _fake_runner(dist, sums, preflight_fail="--check-repo-sync")
        code, _out, err = _capture(
            lambda: run_publish(tag, dist, notes, runner=runner, root=case)
        )
        expect(
            "在线同步预检失败阻断且不调用 gh",
            code == 1
            and "在线同步" in err
            and all(cmd[0] != "gh" for cmd in calls),
        )

        # 5. 发版产物校验失败不得调用 gh。
        case = tmp / "verify-fail"
        dist, notes, sums = prepare(case)
        runner, calls = _fake_runner(dist, sums, preflight_fail="scripts/release_verify.py --tag v1.2.3 --dist")
        code, _out, err = _capture(
            lambda: run_publish(tag, dist, notes, runner=runner, root=case)
        )
        expect(
            "产物校验失败阻断且不调用 gh",
            code == 1 and "发版产物完整校验" in err and all(cmd[0] != "gh" for cmd in calls),
        )

        # 5b. 待发布提交完整 CI 校验失败不得调用 gh。
        case = tmp / "ci-fail"
        dist, notes, sums = prepare(case)
        runner, calls = _fake_runner(dist, sums, preflight_fail="scripts/release_ci_gate.py")
        code, _out, err = _capture(
            lambda: run_publish(tag, dist, notes, runner=runner, root=case)
        )
        expect(
            "完整 CI 校验失败阻断且不调用 gh",
            code == 1 and "完整 CI 校验" in err and all(cmd[0] != "gh" for cmd in calls),
        )

        # 5c. 候选原包/干净验证校验失败不得调用 gh。
        case = tmp / "candidate-fail"
        dist, notes, sums = prepare(case)
        runner, calls = _fake_runner(dist, sums, preflight_fail="scripts/release_candidate.py")
        code, _out, err = _capture(
            lambda: run_publish(tag, dist, notes, runner=runner, root=case)
        )
        expect(
            "候选原包校验失败阻断且不调用 gh",
            code == 1
            and "候选原包与干净冷启动验证校验" in err
            and all(cmd[0] != "gh" for cmd in calls),
        )

        # 6. 远端缺资产。
        case = tmp / "remote-miss"
        dist, notes, sums = prepare(case)
        runner, calls = _fake_runner(
            dist, sums, remote_mutator=lambda assets: assets[:-1]
        )
        code, _out, err = _capture(
            lambda: run_publish(tag, dist, notes, runner=runner, root=case)
        )
        expect(
            "远端缺资产拒绝公开",
            code == 1
            and "远端缺少" in err
            and not any("--draft=false" in cmd for cmd in calls),
        )

        # 7. 远端多余资产。
        case = tmp / "remote-extra"
        dist, notes, sums = prepare(case)
        runner, calls = _fake_runner(
            dist,
            sums,
            remote_mutator=lambda assets: assets + [{"name": "stray.bin", "size": 1}],
        )
        code, _out, err = _capture(
            lambda: run_publish(tag, dist, notes, runner=runner, root=case)
        )
        expect(
            "远端多余资产拒绝公开",
            code == 1
            and "远端多余" in err
            and not any("--draft=false" in cmd for cmd in calls),
        )

        # 8. 远端字节数不一致。
        case = tmp / "remote-size"
        dist, notes, sums = prepare(case)
        runner, calls = _fake_runner(
            dist,
            sums,
            remote_mutator=lambda assets: [
                dict(assets[0], size=assets[0]["size"] + 1),
                *assets[1:],
            ],
        )
        code, _out, err = _capture(
            lambda: run_publish(tag, dist, notes, runner=runner, root=case)
        )
        expect(
            "远端字节数不一致拒绝公开",
            code == 1
            and "字节数" in err
            and not any("--draft=false" in cmd for cmd in calls),
        )

        # 9. 远端 SHA256SUMS.txt 内容不一致。
        case = tmp / "sum-mismatch"
        dist, notes, sums = prepare(case)
        runner, calls = _fake_runner(dist, sums, sum_mismatch=True)
        code, _out, err = _capture(
            lambda: run_publish(tag, dist, notes, runner=runner, root=case)
        )
        expect(
            "远端 SHA256SUMS 不一致拒绝公开",
            code == 1
            and "SHA256SUMS.txt 与本地不一致" in err
            and not any("--draft=false" in cmd for cmd in calls),
        )

        # 10. --draft-only 停在草稿并提示后续命令。
        case = tmp / "draft-only"
        dist, notes, sums = prepare(case)
        runner, calls = _fake_runner(dist, sums)
        code, out, _err = _capture(
            lambda: run_publish(
                tag, dist, notes, draft_only=True, runner=runner, root=case
            )
        )
        expect(
            "--draft-only 不公开并提示命令",
            code == 0
            and f"gh release edit {tag} --draft=false" in out
            and not any("--draft=false" in cmd for cmd in calls)
            and not any("--online" in cmd for cmd in calls),
        )

        # 11. 发布后线上验真失败返回非零并给出回滚提示。
        case = tmp / "online-fail"
        dist, notes, sums = prepare(case)
        runner, calls = _fake_runner(dist, sums, online_fail=True)
        code, _out, err = _capture(
            lambda: run_publish(tag, dist, notes, runner=runner, root=case)
        )
        expect(
            "线上验真失败返回非零并提示回滚",
            code == 1
            and any("--draft=false" in cmd for cmd in calls)
            and f"gh release edit {tag} --draft=true" in err,
        )

        # 11b. --defer-online-verify 公开后不立即跑线上验真，交给上层编排收尾。
        case = tmp / "defer-online"
        dist, notes, sums = prepare(case)
        runner, calls = _fake_runner(dist, sums)
        code, out, _err = _capture(
            lambda: run_publish(
                tag,
                dist,
                notes,
                defer_online_verify=True,
                runner=runner,
                root=case,
            )
        )
        expect(
            "--defer-online-verify 公开后延后线上验真",
            code == 0
            and any("--draft=false" in cmd for cmd in calls)
            and not any(
                "scripts/release_online_verify.py" in " ".join(cmd)
                and "--online" in cmd
                for cmd in calls
            )
            and "线上验真延后" in out,
        )

        # 12. --dry-run 只过门禁与打印，不调用 gh。
        case = tmp / "dry-run"
        dist, notes, sums = prepare(case)
        runner, calls = _fake_runner(dist, sums)
        code, out, _err = _capture(
            lambda: run_publish(tag, dist, notes, dry_run=True, runner=runner, root=case)
        )
        expect(
            "--dry-run 不调用 gh",
            code == 0
            and "[dry-run]" in out
            and all(cmd[0] != "gh" for cmd in calls),
        )

        # 13. 扩展发版透传 --require-extension 到产物校验与线上验真。
        case = tmp / "with-ext"
        dist, notes, sums = prepare(case, require_extension=True)
        runner, calls = _fake_runner(dist, sums)
        code, out, _err = _capture(
            lambda: run_publish(
                tag,
                dist,
                notes,
                require_extension=True,
                runner=runner,
                root=case,
            )
        )
        expect(
            "扩展发版门禁透传 --require-extension",
            code == 0
            and any(
                "scripts/release_verify.py --tag v1.2.3 --dist" in " ".join(cmd)
                and "--require-extension" in cmd
                for cmd in calls
            )
            and any(
                "scripts/release_online_verify.py" in " ".join(cmd)
                and "--online" in cmd
                and "--require-extension" in cmd
                for cmd in calls
            ),
        )

        # 14. 本地缺 SHA256SUMS 在门禁前直接失败。
        case = tmp / "no-sum"
        dist, notes, sums = prepare(case)
        (dist / CHECKSUM_FILE).unlink()
        runner, calls = _fake_runner(dist, sums)
        code, _out, err = _capture(
            lambda: run_publish(tag, dist, notes, runner=runner, root=case)
        )
        expect(
            "本地缺 SHA256SUMS 直接失败",
            code == 1 and CHECKSUM_FILE in err and not calls,
        )

        # 15. 创建草稿失败不继续。
        case = tmp / "create-fail"
        dist, notes, sums = prepare(case)
        runner, calls = _fake_runner(dist, sums, create_fail=True)
        code, _out, err = _capture(
            lambda: run_publish(tag, dist, notes, runner=runner, root=case)
        )
        expect(
            "创建草稿失败返回非零",
            code == 1 and "创建草稿 Release 失败" in err and not any("--draft=false" in cmd for cmd in calls),
        )

        # 16. 公开失败保持草稿并返回非零。
        case = tmp / "publish-fail"
        dist, notes, sums = prepare(case)
        runner, calls = _fake_runner(dist, sums, publish_fail=True)
        code, _out, err = _capture(
            lambda: run_publish(tag, dist, notes, runner=runner, root=case)
        )
        expect(
            "公开失败返回非零且不执行线上验真",
            code == 1
            and "公开 Release v1.2.3 失败" in err
            and not any("--online" in cmd for cmd in calls),
        )

        # 16b. 远端 Linux 原包 digest 必须与本地/候选一致；缺 digest 或篡改 digest 均阻断公开。
        case = tmp / "digest-mismatch"
        dist, notes, sums = prepare(case)
        linux_name = release_verify.expected_asset_names(tag)["linux"][0]
        def _bad_digest(assets):
            out = []
            for item in assets:
                if item["name"] == linux_name:
                    item = dict(item, digest="sha256:" + "0" * 64)
                out.append(item)
            return out
        runner, calls = _fake_runner(dist, sums, remote_mutator=_bad_digest)
        code, _out, err = _capture(
            lambda: run_publish(tag, dist, notes, runner=runner, root=case)
        )
        expect(
            "远端 Linux 资产 digest 不一致拒绝公开",
            code == 1
            and "SHA-256 与本地不一致" in err
            and not any("--draft=false" in cmd for cmd in calls),
        )
        case = tmp / "digest-missing"
        dist, notes, sums = prepare(case)
        def _missing_digest(assets):
            out = []
            for item in assets:
                if item["name"] == linux_name:
                    item = {k: v for k, v in item.items() if k != "digest"}
                out.append(item)
            return out
        runner, calls = _fake_runner(dist, sums, remote_mutator=_missing_digest)
        code, _out, err = _capture(
            lambda: run_publish(tag, dist, notes, runner=runner, root=case)
        )
        expect(
            "远端 Linux 资产缺 digest 拒绝公开",
            code == 1
            and "缺少 digest" in err
            and not any("--draft=false" in cmd for cmd in calls),
        )

        # 16c. 只读预演可显式传完整 40 位提交 SHA；正式发布不允许 --commit。
        full_sha = "a" * 40
        case = tmp / "dry-run-commit"
        dist, notes, sums = prepare(case)
        runner, calls = _fake_runner(dist, sums)
        code, out, _err = _capture(
            lambda: run_publish(
                tag, dist, notes, dry_run=True, commit_raw=full_sha, runner=runner, root=case
            )
        )
        joined = [" ".join(cmd) for cmd in calls]
        expect(
            "只读预演显式传完整提交 SHA 时 CI/候选门禁均按该 SHA 校验",
            code == 0
            and all(cmd[0] != "gh" for cmd in calls)
            and any(
                f"scripts/release_ci_gate.py --tag {tag} --commit {full_sha}" in cmd
                for cmd in joined
            )
            and any(
                f"scripts/release_candidate.py gate --tag {tag} --commit {full_sha}" in cmd
                for cmd in joined
            ),
        )
        case = tmp / "commit-without-dryrun"
        dist, notes, sums = prepare(case)
        runner, calls = _fake_runner(dist, sums)
        code, _out, err = _capture(
            lambda: run_publish(tag, dist, notes, commit_raw=full_sha, runner=runner, root=case)
        )
        expect(
            "正式发布禁止 --commit（只允许只读预演）",
            code == 2 and "--dry-run" in err and not calls,
        )
        case = tmp / "bad-commit"
        dist, notes, sums = prepare(case)
        runner, calls = _fake_runner(dist, sums)
        code, _out, err = _capture(
            lambda: run_publish(tag, dist, notes, dry_run=True, commit_raw="abc", runner=runner, root=case)
        )
        expect("只读预演非法完整提交被挡", code == 2 and "40 位" in err and not calls)

        # 17. 非法 tag。
        case = tmp / "bad-tag"
        dist, notes, sums = prepare(case)
        runner, calls = _fake_runner(dist, sums)
        code, _out, _err = _capture(
            lambda: run_publish("not-a-tag", dist, notes, runner=runner, root=case)
        )
        expect("非法 tag 返回用法错误", code == 2 and not calls)

    failed = [name for name, ok in cases if not ok]
    for name, ok in cases:
        print(("✓ " if ok else "✗ ") + name)
    if failed:
        print(f"自测失败：{len(failed)} 项未通过", file=sys.stderr)
        return 1
    print(f"release_publish 自测通过：{len(cases)} 项。")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Fullfold 本机直发编排")
    parser.add_argument("--self-test", action="store_true", help="离线自测（假 runner，不联网）")
    parser.add_argument("--tag", help="发布 tag（示例：v0.1.8）")
    parser.add_argument("--dist", help="合并后的完整发版产物目录（含 SHA256SUMS.txt）")
    parser.add_argument("--notes-file", help="GitHub Release 发版说明 Markdown 文件")
    parser.add_argument("--require-extension", action="store_true", help="要求包含扩展离线 zip")
    parser.add_argument("--draft-only", action="store_true", help="只上传草稿并核对远端，不公开")
    parser.add_argument("--dry-run", action="store_true", help="只运行前置门禁并打印计划，不调用 gh")
    parser.add_argument(
        "--commit",
        help="只读预演（--dry-run）时显式指定完整 40 位候选提交 SHA；正式发布不可用",
    )
    parser.add_argument(
        "--defer-online-verify",
        action="store_true",
        help="公开后不立即执行线上验真（由上层编排在官网部署与更新中转刷新后统一验真）",
    )
    args = parser.parse_args(argv)

    if args.self_test:
        return self_test()
    if not args.tag or not args.dist or not args.notes_file:
        parser.error("需要同时提供 --tag、--dist 与 --notes-file")
    return run_publish(
        args.tag,
        args.dist,
        args.notes_file,
        require_extension=args.require_extension,
        draft_only=args.draft_only,
        dry_run=args.dry_run,
        defer_online_verify=args.defer_online_verify,
        commit_raw=args.commit,
    )


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
