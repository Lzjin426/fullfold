#!/usr/bin/env python3
"""Fullfold 一次授权、可续跑的本机发布编排（纯 Python 标准库）。

只做薄编排，所有校验/合并/发布/线上验真仍复用现有入口：
  - CI 完整度：`release_ci_gate.py`（先查询；明确 `--execute` 时仅在必要时触发
    `ci.yml` 候选严格检查并等待，不重复触发）；
  - 产物合并：`release_merge.py`；
  - 草稿/公开：`release_publish.py`（`--draft-only` 只核对草稿；`--publish` 才公开）；
  - 线上验真：`release_online_verify.py`。

流程（默认只演练，不写远端、不写本地状态；必须显式 `--execute`）：
  1. 绑定候选提交 SHA、Cargo.toml 版本与 tag；拒绝错版、已有 tag 指向别的 SHA、
     非顺序新版本与状态文件 SHA 不一致；
  2. 用 `release_ci_gate.py --tag TAG --commit SHA --json` 校验同 SHA 完整严格 CI：
     按结构化 status 区分 ok/missing/running/failed/api_error/usage_error，仅 missing
     且 may_trigger=true 时在明确执行模式触发一次；running 有界续等，failed/api_error
     直接停下不触发，等待超时重入不重复触发；同 SHA 的既有 tag 安全续接，不覆盖；
  3. CI 通过后才允许把候选提交正常快进到主线（不强制推送）、创建并推送顺序新标签；
  4. 并行执行：macOS 本机/远端 SSH 打包、Windows 本机/远端 SSH 打包，同时等待标签触发的
     `release.yml` 运行并精确绑定其 run id 与 head SHA，校验来源后取回 Linux/扩展 artifact，
     拒绝旧包、错 SHA 的 run 与校验和不符文件；
  5. 合并校验 → 草稿上传并核对（`--execute` 默认）→ 只有显式 `--publish` 才公开；
  6. 发布后部署官网、刷新/核对更新中转 `latest.json`、执行线上验真；
  7. 每步落盘可恢复状态；超时/失败打印并写入明确通知；重跑同一命令从断点续接，
     已完成步骤不重复触发、不重复发布；完成后重复执行是零写入空操作。

状态默认在 `<root>/dist/.release-orchestrator/`，交换目录默认在其下 `exchange/<tag>/`。
远端 SSH 配置与仓库目录全部通过参数传入，不硬编码任何个人环境。

用法：
  python3 scripts/release_orchestrator.py --help
  python3 scripts/release_orchestrator.py --tag vX.Y.Z --notes-file notes.md \\
      [--mac-ssh user@host --mac-dir /path/repo] \\
      [--windows-ssh user@host --windows-dir C:/path/repo] \\
      [--execute] [--publish] [--require-extension]

退出码：0 完成/演练/停在已核对草稿，1 失败，2 用法错误，3 等待超时（可续跑）。
"""

from __future__ import annotations

import argparse
import concurrent.futures
import datetime as dt
import json
import os
import re
import shlex
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
import urllib.error
import urllib.request
from dataclasses import dataclass
from pathlib import Path

SCRIPTS_DIR = Path(__file__).resolve().parent
ROOT = SCRIPTS_DIR.parent
sys.path.insert(0, str(SCRIPTS_DIR))
import release_merge  # noqa: E402
import release_online_verify  # noqa: E402
import release_verify  # noqa: E402

CHECKSUM_FILE = release_verify.CHECKSUM_FILE
CI_EVENTS = ("schedule", "workflow_dispatch")
RELEASE_EVENTS = ("push", "workflow_dispatch")
GATE_STATUSES = ("ok", "missing", "running", "failed", "api_error", "usage_error")
EXTENSION_JOB_NAME = "Browser Extension (Chromium MV3)"
LINUX_JOB_NAME = "Linux (x86_64)"
META_JOB_NAME = "Resolve release tag"
VERIFY_PUBLISHED_JOB_NAME = "Verify Published Release Online"
QUICK_JOB_NAME = "Quick checks (dev)"
TAG_SEMVER_RE = re.compile(r"^v(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?$")


@dataclass
class CommandResult:
    returncode: int
    stdout: str = ""
    stderr: str = ""
    timed_out: bool = False


def run_command(
    cmd: list[str],
    *,
    cwd: Path | str | None = None,
    timeout: float | None = None,
    env: dict[str, str] | None = None,
) -> CommandResult:
    try:
        proc = subprocess.run(
            cmd,
            cwd=str(cwd) if cwd is not None else None,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=timeout,
            env=env,
            stdin=subprocess.DEVNULL,
        )
    except subprocess.TimeoutExpired as exc:
        def _text(value) -> str:
            if isinstance(value, bytes):
                return value.decode("utf-8", errors="replace")
            return value if isinstance(value, str) else ""

        return CommandResult(
            124,
            _text(exc.stdout),
            _text(exc.stderr) + f"\n命令超时（{timeout}s）：{' '.join(cmd)}",
            True,
        )
    except OSError as exc:
        return CommandResult(127, "", str(exc))
    return CommandResult(proc.returncode, proc.stdout, proc.stderr)


class Failure(RuntimeError):
    def __init__(self, message: str, *, phase: str | None = None, code: int = 1):
        super().__init__(message)
        self.phase = phase
        self.code = code


class WaitingTimeout(RuntimeError):
    def __init__(self, phase: str, message: str):
        super().__init__(message)
        self.phase = phase


def _now_iso() -> str:
    return dt.datetime.now(dt.timezone.utc).replace(microsecond=0).isoformat().replace("+00:00", "Z")


def _print_result(label: str, result: CommandResult, *, stream=sys.stdout) -> None:
    print(f"\n▶ {label}", file=stream)
    if result.stdout:
        print(result.stdout, end="" if result.stdout.endswith("\n") else "\n", file=stream)
    if result.stderr:
        print(result.stderr, end="" if result.stderr.endswith("\n") else "\n", file=sys.stderr)


def _tag_semver_key(tag: str):
    match = TAG_SEMVER_RE.match(tag)
    if not match:
        return None
    major, minor, patch = int(match.group(1)), int(match.group(2)), int(match.group(3))
    pre = match.group(4)
    return (major, minor, patch, 1 if pre is None else 0, pre or "")


def _tag_in_use_text(tag: str, expected_sha: str, actual_sha: str) -> str:
    return (
        f"已有同名标签 {tag} 指向不同提交（期望 {expected_sha[:12]}，实际 {actual_sha[:12]}），"
        "拒绝覆盖已有标签"
    )


def _default_state(tag: str, sha: str) -> dict:
    return {
        "schema": 1,
        "tag": tag,
        "sha": sha,
        "require_extension": False,
        "phase": "prepare",
        "status": "running",
        "ci": {
            "verified": False,
            "trigger_attempted": False,
            "trigger_at": None,
            "trigger_run_id": None,
            "trigger_ref": None,
            "known_run_ids": [],
            "waited_run_id": None,
            "last_gate_status": None,
            "last_gate_at": None,
        },
        "candidate": {
            "verified": False,
            "run_id": None,
            "run_attempt": None,
            "artifact_name": None,
            "linux_sha256": None,
            "linux_bytes": None,
            "manifest": None,
            "verified_at": None,
            "reverified_at": None,
        },
        "tagging": {
            "main_pushed": False,
            "remote_main_sha": None,
            "local_created": False,
            "remote_exists": False,
            "pushed": False,
            "resumed_existing": False,
            "main_push": {
                "attempted": False,
                "intent_at": None,
                "pushed_at": None,
                "parent_sha": None,
                "known_run_ids": [],
                "run_id": None,
                "head_sha": None,
                "head_branch": None,
                "ref": None,
                "verified": False,
                "verified_at": None,
                "quick_job": None,
            },
        },
        "release_run": {
            "run_id": None,
            "trigger_attempted": False,
            "trigger_at": None,
            "known_run_ids": [],
            "head_sha": None,
            "head_branch": None,
            "event": None,
            "conclusion": None,
            "extension_built": False,
            "completed": False,
        },
        "builds": {
            "macos": {"done": False},
            "windows": {"done": False},
            "linux": {"done": False},
            "extension": {"done": False},
        },
        "merge": {"done": False, "dist": None, "checksums_sha256": None},
        "draft": {"verified": False, "at": None},
        "publish": {"released": False, "at": None},
        "website": {
            "deployed": False,
            "confirmed": False,
            "at": None,
            "confirmed_at": None,
            "deploy_attempts": 0,
        },
        "latest": {"checked": False, "refreshed": False, "at": None},
        "online_verify": {"passed": False, "at": None},
        "last_notice": None,
        "history": [],
    }


def _fill_defaults(target: dict, defaults: dict) -> None:
    for key, value in defaults.items():
        if key not in target:
            target[key] = value
        elif isinstance(value, dict) and isinstance(target.get(key), dict):
            _fill_defaults(target[key], value)


def _merge_defaults(state: dict, tag: str, sha: str) -> dict:
    baseline = _default_state(tag, sha)
    _fill_defaults(state, baseline)
    state["tag"] = tag
    state["sha"] = sha
    return state


def load_state(path: Path, tag: str, sha: str) -> dict | None:
    if not path.is_file():
        return None
    try:
        raw = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as exc:
        raise Failure(f"无法读取发布状态 {path}：{exc}")
    if not isinstance(raw, dict):
        raise Failure(f"发布状态 {path} 不是 JSON 对象")
    if raw.get("tag") != tag or raw.get("sha") != sha:
        raise Failure(
            f"发布状态 {path} 绑定的是 {raw.get('tag')}@{str(raw.get('sha'))[:12]}，"
            f"与本次 {tag}@{sha[:12]} 不一致；拒绝混用状态"
        )
    return _merge_defaults(raw, tag, sha)


def save_state(path: Path, state: dict) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(path.name + f".tmp.{os.getpid()}")
    tmp.write_text(json.dumps(state, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    os.replace(tmp, path)


@dataclass
class Options:
    root: Path
    tag: str
    commit: str
    notes_file: Path | None
    work_dir: Path
    exchange_dir: Path
    dist_dir: Path
    execute: bool
    publish: bool
    require_extension: bool
    main_branch: str
    ci_ref: str | None
    mac_ssh: str | None
    mac_dir: str | None
    mac_ssh_config: str | None
    windows_ssh: str | None
    windows_dir: str | None
    windows_ssh_config: str | None
    pages_project: str
    pages_branch: str
    website_url: str | None
    latest_url: str | None
    release_base: str | None
    stats_token_env: str
    ci_timeout: float
    main_quick_timeout: float
    build_timeout: float
    release_timeout: float
    download_timeout: float
    publish_timeout: float
    run_discovery_timeout: float
    online_timeout: float
    website_confirm_timeout: float
    poll_interval: float
    http_timeout: float


def _lexical_and_parts(
    root: Path, raw_root_abs: Path, raw: str | Path
) -> tuple[Path, Path, list[str] | None]:
    """返回不跟随最终符号链接的绝对路径、解析路径及仓库内相对分段。"""
    raw_path = Path(raw)
    if raw_path.is_absolute():
        lexical = Path(os.path.abspath(str(raw_path)))
    else:
        lexical = Path(os.path.abspath(str(raw_root_abs / raw_path)))
    resolved = lexical.resolve()
    for base in (raw_root_abs, root):
        try:
            rel = lexical.relative_to(base)
        except ValueError:
            continue
        return lexical, resolved, [part for part in rel.parts if part not in ("", ".")]
    try:
        rel = resolved.relative_to(root)
    except ValueError:
        return lexical, resolved, None
    return lexical, resolved, [part for part in rel.parts if part not in ("", ".")]


def _tracked_files(root: Path) -> list[str]:
    result = subprocess.run(
        ["git", "-C", str(root), "ls-files", "-z"],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        env={**os.environ, "LC_ALL": "C"},
    )
    if result.returncode != 0:
        detail = (result.stderr or result.stdout).strip()
        raise Failure(f"无法核对仓库跟踪文件以校验发布输出路径：{detail}", code=2)
    return [item for item in result.stdout.split("\0") if item]


def _has_tracked_under(tracked: list[str], prefix: str) -> bool:
    return any(path == prefix or path.startswith(prefix + "/") for path in tracked)


def _reject_symlink_and_tracked_prefixes(
    root: Path,
    parts: list[str],
    tracked: list[str],
    option: str,
    *,
    for_output_dir: bool,
) -> None:
    current = root
    for part in parts:
        current = current / part
        if current.is_symlink():
            raise Failure(
                f"{option} 路径含符号链接（拒绝链接逃逸/越界）：{current}",
                code=2,
            )
    check_count = len(parts) if for_output_dir else max(0, len(parts) - 1)
    for index in range(1, check_count + 1):
        prefix = "/".join(parts[:index])
        if not _has_tracked_under(tracked, prefix):
            continue
        if for_output_dir and index == len(parts):
            reason = "与仓库已跟踪文件冲突"
        else:
            reason = "位于已跟踪源码/website 目录内"
        raise Failure(
            f"{option} 不能指向{reason}：{prefix}", code=2
        )


def _validate_output_dir(
    root: Path,
    raw_root_abs: Path,
    raw: str | Path,
    option: str,
    tracked: list[str],
) -> Path:
    lexical, resolved, parts = _lexical_and_parts(root, raw_root_abs, raw)
    if lexical.is_symlink():
        raise Failure(f"{option} 路径本身是符号链接（拒绝链接逃逸/越界）：{lexical}", code=2)
    if resolved == root or resolved in root.parents:
        raise Failure(f"{option} 不能指向仓库根或父目录：{resolved}", code=2)
    if resolved.exists() and not resolved.is_dir():
        raise Failure(f"{option} 必须是目录（现为非目录文件）：{resolved}", code=2)
    ancestor = resolved.parent
    while not ancestor.exists() and ancestor != ancestor.parent:
        ancestor = ancestor.parent
    if ancestor.exists() and not ancestor.is_dir():
        raise Failure(f"{option} 的父路径不是目录：{ancestor}", code=2)
    if parts is not None:
        anchored = False
        for base in (raw_root_abs, root):
            try:
                lexical.relative_to(base)
                anchored = True
                break
            except ValueError:
                continue
        if not anchored:
            raise Failure(
                f"{option} 通过仓库外路径/符号链接进入仓库（拒绝链接逃逸/越界）：{lexical}",
                code=2,
            )
        if not parts:
            raise Failure(f"{option} 不能指向仓库根：{resolved}", code=2)
        if ".git" in parts:
            raise Failure(f"{option} 不能指向仓库 .git 元数据：{resolved}", code=2)
        _reject_symlink_and_tracked_prefixes(
            root, parts, tracked, option, for_output_dir=True
        )
        try:
            resolved.relative_to(root)
        except ValueError as exc:
            raise Failure(
                f"{option} 通过符号链接逃逸出仓库（拒绝链接逃逸/越界）：{lexical}",
                code=2,
            ) from exc
    return resolved


def _validate_notes_path(
    root: Path,
    raw_root_abs: Path,
    raw: str | Path,
    option: str,
    tracked: list[str],
) -> Path:
    lexical, resolved, parts = _lexical_and_parts(root, raw_root_abs, raw)
    if lexical.is_symlink():
        raise Failure(f"{option} 路径本身是符号链接（拒绝链接逃逸/越界）：{lexical}", code=2)
    if resolved == root or resolved in root.parents:
        raise Failure(f"{option} 不能指向仓库根或父目录：{resolved}", code=2)
    if resolved.exists() and resolved.is_dir():
        raise Failure(f"{option} 必须是文件（现为目录）：{resolved}", code=2)
    if parts is not None:
        anchored = False
        for base in (raw_root_abs, root):
            try:
                lexical.relative_to(base)
                anchored = True
                break
            except ValueError:
                continue
        if not anchored:
            raise Failure(
                f"{option} 通过仓库外路径/符号链接进入仓库（拒绝链接逃逸/越界）：{lexical}",
                code=2,
            )
        if not parts:
            raise Failure(f"{option} 不能指向仓库根：{resolved}", code=2)
        if ".git" in parts:
            raise Failure(f"{option} 不能指向仓库 .git 元数据：{resolved}", code=2)
        _reject_symlink_and_tracked_prefixes(
            root, parts, tracked, option, for_output_dir=False
        )
    return resolved


def _validate_remote_dir(path_value: str, option_name: str) -> str:
    if not path_value.strip():
        raise Failure(f"{option_name} 不能为空")
    if any(ch in path_value for ch in ('"', "\n", "\r")):
        raise Failure(f"{option_name} 含不安全字符（引号/换行）：{path_value!r}")
    return path_value.rstrip("/\\") or path_value


def _posix_quote(value: str) -> str:
    return shlex.quote(value)


def _win_quote(value: str) -> str:
    if any(ch in value for ch in ('"', "\n", "\r")):
        raise Failure(f"Windows 远端参数含不安全字符：{value!r}")
    return f'"{value}"'


def _join_remote(directory: str, *parts: str, sep: str | None = None) -> str:
    if sep is None:
        sep = "\\" if "\\" in directory else "/"
    base = directory.rstrip("/\\")
    return base + "".join(sep + part for part in parts)


def _file_digests(directory: Path) -> dict[str, str]:
    result: dict[str, str] = {}
    for entry in sorted(directory.iterdir(), key=lambda item: item.name):
        if entry.is_file():
            result[entry.name] = release_verify.sha256_file(entry)
    return result


class Orchestrator:
    def __init__(self, opts: Options, *, runner=run_command):
        self.opts = opts
        self.runner = runner
        self.py = sys.executable
        self.state_path = opts.work_dir / "state" / f"{opts.tag}.json"
        self.notice_path = opts.work_dir / "notices" / f"{opts.tag}.txt"
        self.state: dict = {}
        self.sha = ""
        self.phase = "prepare"
        self._repo_slug_cache: str | None = None

    # ------------------------------------------------------------ 基础工具

    def _git(self, *args: str, timeout: float = 120) -> CommandResult:
        return self.runner(["git", "-C", str(self.opts.root), *args], timeout=timeout)

    def verify_workspace_matches_target(self, context: str) -> None:
        """无论是否使用双 SSH 远端打包，都在真实写入/发布/部署前核对本机工作区。"""
        head = self._git("rev-parse", "HEAD")
        if head.returncode != 0:
            detail = (head.stderr or head.stdout).strip()
            raise Failure(f"{context}：无法读取本机工作区 HEAD：{detail}")
        actual = head.stdout.strip()
        if actual.lower() != self.sha.lower():
            raise Failure(
                f"{context}：本机工作区 HEAD {actual[:12]} 与候选提交 {self.sha[:12]} 不一致；"
                "拒绝未审工作区/发布/部署"
            )
        allowed_untracked = self._allowed_untracked_outputs()
        status = self._git("status", "--porcelain=v1", "-z", "--untracked-files=all")
        if status.returncode != 0:
            detail = (status.stderr or status.stdout).strip()
            raise Failure(f"{context}：无法检查本机工作区洁净状态：{detail}")
        dirty: list[str] = []
        for entry in status.stdout.split("\0"):
            if not entry:
                continue
            if not entry.startswith("?? "):
                dirty.append(entry)
                continue
            rel = entry[3:]
            if rel in allowed_untracked or self._is_own_state_tmp(rel):
                continue
            dirty.append(entry)
        if dirty:
            raise Failure(
                f"{context}：本机工作区不干净（含未提交/未跟踪文件），拒绝未审工作区/发布/部署：\n"
                + "\n".join(dirty)
            )

    def _allowed_untracked_outputs(self) -> set[str]:
        """仅豁免编排器自身输出布局与明确指定的说明文件，保持宿主仓库改动严格可见。"""
        allowed: set[str] = set()
        root = self.opts.root.resolve()
        tag = self.opts.tag

        def rel_inside(path: Path | None) -> str | None:
            if path is None:
                return None
            try:
                rel = path.resolve().relative_to(root)
            except ValueError:
                return None
            if not rel.parts:
                return None
            return rel.as_posix()

        notes_rel = rel_inside(self.opts.notes_file)
        if notes_rel:
            allowed.add(notes_rel)
        work_rel = rel_inside(self.opts.work_dir)
        if work_rel:
            allowed.add(f"{work_rel}/state/{tag}.json")
            allowed.add(f"{work_rel}/notices/{tag}.txt")
        exchange_rel = rel_inside(self.opts.exchange_dir)
        if exchange_rel:
            expected = release_verify.expected_asset_names(tag)
            for platform in ("macos", "windows", "linux"):
                for name in (*expected[platform], CHECKSUM_FILE):
                    allowed.add(f"{exchange_rel}/{tag}/{platform}/{name}")
            for name in (
                release_verify.extension_asset_name(tag),
                CHECKSUM_FILE,
            ):
                allowed.add(f"{exchange_rel}/{tag}/extension/{name}")
        dist_rel = rel_inside(self.opts.dist_dir)
        if dist_rel:
            for names in release_verify.expected_asset_names(tag).values():
                for name in (*names, CHECKSUM_FILE):
                    allowed.add(f"{dist_rel}/{name}")
            allowed.add(
                f"{dist_rel}/{release_verify.extension_asset_name(tag)}"
            )
        return allowed

    def _is_own_state_tmp(self, rel: str) -> bool:
        work_rel = None
        try:
            work_rel = self.opts.work_dir.resolve().relative_to(
                self.opts.root.resolve()
            ).as_posix()
        except ValueError:
            return False
        if not work_rel:
            return False
        prefix = f"{work_rel}/state/{self.opts.tag}.json.tmp."
        return rel.startswith(prefix) and rel[len(prefix):].isdigit()

    def _expected_repo_slug(self) -> str:
        if self._repo_slug_cache is None:
            result = self._run(
                ["gh", "repo", "view", "--json", "nameWithOwner", "--jq", ".nameWithOwner"],
                timeout=60,
            )
            if result.returncode != 0:
                detail = (result.stderr or result.stdout).strip()
                raise Failure(f"无法确认当前 GitHub 仓库：{detail or 'gh repo view 失败'}")
            slug = result.stdout.strip()
            if not slug:
                raise Failure("无法确认当前 GitHub 仓库：gh repo view 返回空")
            self._repo_slug_cache = slug
        return self._repo_slug_cache

    def _run(self, cmd: list[str], *, timeout: float | None = None, cwd: Path | None = None) -> CommandResult:
        return self.runner(cmd, cwd=str(cwd if cwd is not None else self.opts.root), timeout=timeout)

    def _save(self) -> None:
        save_state(self.state_path, self.state)

    def _record(self, action: str, detail: str = "") -> None:
        self.state.setdefault("history", []).append(
            {"at": _now_iso(), "action": action, "detail": detail}
        )

    def _set_phase(self, phase: str) -> None:
        self.phase = phase
        self.state["phase"] = phase

    def _write_notice(self, kind: str, message: str) -> None:
        notice = {
            "at": _now_iso(),
            "kind": kind,
            "tag": self.opts.tag,
            "sha": self.sha,
            "phase": self.phase,
            "message": message,
            "state_file": str(self.state_path),
            "resume": "修复后重新执行同一条 --execute 命令即可从当前阶段续跑；已完成步骤不会重复触发或重复发布。",
        }
        self.state["last_notice"] = notice
        self._save()
        self.notice_path.parent.mkdir(parents=True, exist_ok=True)
        block = (
            f"[{notice['at']}] {kind.upper()} tag={self.opts.tag} sha={self.sha} phase={self.phase}\n"
            f"  {message}\n"
            f"  状态文件：{self.state_path}\n"
            f"  续跑：{notice['resume']}\n"
        )
        with self.notice_path.open("a", encoding="utf-8") as handle:
            handle.write(block + "\n")
        print(f"\n!! 通知（{kind}）：{message}", file=sys.stderr)
        print(f"   状态文件：{self.state_path}", file=sys.stderr)
        print(f"   {notice['resume']}", file=sys.stderr)

    # ------------------------------------------------------------ 解析与校验

    def resolve_commit(self, ref: str) -> str:
        result = self._git("rev-parse", "--verify", f"{ref}^{{commit}}")
        if result.returncode != 0:
            detail = (result.stderr or result.stdout).strip()
            raise Failure(f"无法解析候选提交 {ref!r}：{detail}")
        return result.stdout.strip()

    def workspace_version_at(self, sha: str) -> str:
        result = self._git("show", f"{sha}:Cargo.toml")
        if result.returncode != 0:
            raise Failure(f"无法读取提交 {sha[:12]} 的 Cargo.toml")
        match = release_verify.CARGO_VERSION_RE.search(result.stdout)
        if not match:
            raise Failure(f"提交 {sha[:12]} 的 Cargo.toml 找不到 workspace.package.version")
        return match.group(1)

    def local_tag_commit(self, tag: str) -> str | None:
        result = self._git("rev-parse", "--verify", "--quiet", f"refs/tags/{tag}^{{commit}}")
        if result.returncode == 0:
            return result.stdout.strip()
        return None

    def local_tag_names(self) -> list[str]:
        result = self._git("tag", "--list", "v*")
        if result.returncode != 0:
            return []
        return [line.strip() for line in result.stdout.splitlines() if line.strip()]

    def remote_heads(self) -> dict[str, str]:
        result = self._git("ls-remote", "--heads", "origin", timeout=180)
        if result.returncode != 0:
            detail = (result.stderr or result.stdout).strip()
            raise Failure(f"查询远端分支失败（git ls-remote origin）：{detail}")
        heads: dict[str, str] = {}
        for line in result.stdout.splitlines():
            parts = line.split("\t")
            if len(parts) != 2:
                continue
            sha, ref = parts[0].strip(), parts[1].strip()
            prefix = "refs/heads/"
            if ref.startswith(prefix):
                heads[ref[len(prefix):]] = sha
        return heads

    def remote_tags(self) -> dict[str, str]:
        result = self._git("ls-remote", "--tags", "origin", timeout=180)
        if result.returncode != 0:
            detail = (result.stderr or result.stdout).strip()
            raise Failure(f"查询远端标签失败（git ls-remote origin）：{detail}")
        raw: dict[str, str] = {}
        peeled: dict[str, str] = {}
        for line in result.stdout.splitlines():
            parts = line.split("\t")
            if len(parts) != 2:
                continue
            sha, ref = parts[0].strip(), parts[1].strip()
            prefix = "refs/tags/"
            if not ref.startswith(prefix):
                continue
            name = ref[len(prefix):]
            if name.endswith("^{}"):
                peeled[name[:-3]] = sha
            else:
                raw[name] = sha
        for name, value in peeled.items():
            raw[name] = value
        return raw

    def _check_sequential_tag(self, target_tag: str, tags: list[str], *, existing_same_sha: bool) -> None:
        # 即使同名标签已指向同一 SHA，也不得在已有更高版本发布时回退操作旧标签。
        _ = existing_same_sha
        target_key = _tag_semver_key(target_tag)
        if target_key is None:
            raise Failure(f"非法版本标签：{target_tag!r}")
        others = [tag for tag in set(tags) if tag != target_tag]
        higher = [tag for tag in others if (_tag_semver_key(tag) or ()) > target_key]
        if higher:
            raise Failure(
                f"目标标签 {target_tag} 不是顺序新标签：已有更高版本标签 {', '.join(sorted(higher))}；"
                "拒绝回退/跳号覆盖"
            )

    # ------------------------------------------------------------ dry-run 计划

    def print_plan(self, sha: str, existing_state: dict | None) -> None:
        opts = self.opts
        print(f"[dry-run] 未设置 --execute：仅演练，不写远端/本地状态，不触发 CI/标签/构建/发布/部署。")
        print(f"  候选提交：{sha}")
        print(f"  目标标签：{opts.tag}")
        print(f"  仓库根目录：{opts.root}")
        print(f"  状态文件：{self.state_path}")
        print(f"  交换目录：{opts.exchange_dir / opts.tag}/{{macos,windows,linux,extension}}")
        print(f"  合并产物：{opts.dist_dir}")
        print(f"  发版说明：{opts.notes_file or '（未提供；执行时需要）'}")
        state = existing_state or _default_state(opts.tag, sha)
        planned: list[str] = []
        if not state["ci"]["verified"]:
            planned.append(
                f"门禁：release_ci_gate.py --tag {opts.tag} --commit {sha}；"
                "未通过且无候选运行时在 --execute 下触发 ci.yml 严格矩阵并等待"
            )
        else:
            planned.append("CI 已通过，状态命中后跳过")
        if not state.get("candidate", {}).get("verified"):
            planned.append(
                "候选原包短校验（release_candidate.py gate）：要求同一可信 ci.yml run/attempt 含完整严格 CI 与"
                "候选 build/verify job、manifest/干净容器冷启动验证/原包 SHA 一致；缺失/过期/错来源即阻断"
            )
        else:
            planned.append("候选原包已验证，状态命中后跳过（发布前仍复查未过期/未变化）")
        if not state["tagging"].get("pushed") and not state["tagging"].get("remote_exists"):
            planned.append(
                f"CI 与候选通过后如需快进主线 {opts.main_branch}（禁止 force）：普通快进 → "
                f"限时核对本次 main push 的 ci.yml 快检（{QUICK_JOB_NAME}，不引用历史快检）→ "
                f"复查严格证据/主线/标签 → 创建或推送顺序标签 {opts.tag}"
            )
        else:
            planned.append("标签/主线已就绪，续接已有同 SHA 标签（不覆盖、不重复推送）")
        planned.extend(
            [
                "并行：macOS 本机/SSH 打包、Windows 本机/SSH 打包、等待标签触发 release.yml 并精确绑定 run/SHA 取件",
                "release_merge.py 合并并校验三端（含扩展时追加 --require-extension）",
                (
                    f"release_publish.py {'公开（--publish）' if opts.publish else '--draft-only 草稿核对'}"
                ),
            ]
        )
        if opts.publish:
            planned.append(
                "发布后：官网部署（npx wrangler pages deploy）、刷新/核对更新中转 latest.json、release_online_verify.py --online"
            )
        else:
            planned.append("未传 --publish：停在草稿核对，不会公开/部署官网/刷新更新接口")
        for line in planned:
            print(f"  - {line}")
        print("  [dry-run] 未执行任何外部命令。")

    # ------------------------------------------------------------ 预检

    def preflight(self) -> None:
        opts = self.opts
        self._set_phase("preflight")
        self.verify_workspace_matches_target("执行发版前")
        if opts.notes_file is None or not opts.notes_file.is_file():
            raise Failure(f"发版说明文件不存在：{opts.notes_file}")
        local_tag = self.local_tag_commit(opts.tag)
        if local_tag and local_tag != self.sha:
            raise Failure(_tag_in_use_text(opts.tag, self.sha, local_tag))
        remote_heads = self.remote_heads()
        remote_tags = self.remote_tags()
        remote_tag = remote_tags.get(opts.tag)
        if remote_tag and remote_tag != self.sha:
            raise Failure(_tag_in_use_text(opts.tag, self.sha, remote_tag))
        existing_same = (local_tag == self.sha) or (remote_tag == self.sha)
        all_tags = set(self.local_tag_names()) | set(remote_tags)
        self._check_sequential_tag(opts.tag, sorted(all_tags), existing_same_sha=existing_same)

        if not self.state["tagging"].get("pushed") and not self.state["tagging"].get("remote_exists"):
            gates = [
                ("仓库卫生门禁", [self.py, "scripts/hygiene.py", "--tag", opts.tag]),
                (
                    "官网/README 版本同步预检",
                    [self.py, "scripts/release_online_verify.py", "--tag", opts.tag, "--check-repo-sync"],
                ),
            ]
            for label, cmd in gates:
                result = self._run(cmd, timeout=180)
                if result.returncode != 0:
                    _print_result(label, result, stream=sys.stderr)
                    raise Failure(f"发布前本机门禁失败：{label}")
                print(f"  ✓ {label}")
        self._record("preflight", "通过")
        self._save()

    # ------------------------------------------------------------ CI 门禁

    def _workspace_runs(self, workflow: str, sha: str) -> list[dict]:
        endpoint = (
            f"repos/{{owner}}/{{repo}}/actions/workflows/{workflow}/runs"
            f"?head_sha={sha}&per_page=100"
        )
        result = self._run(["gh", "api", endpoint], timeout=180)
        if result.returncode != 0:
            detail = (result.stderr or result.stdout).strip()
            raise Failure(f"查询 GitHub Actions {workflow} 运行失败：{detail}")
        try:
            payload = json.loads(result.stdout)
        except json.JSONDecodeError as exc:
            raise Failure(f"无法解析 {workflow} 运行列表 JSON：{exc}")
        runs = payload.get("workflow_runs") if isinstance(payload, dict) else None
        if not isinstance(runs, list):
            raise Failure(f"{workflow} 运行列表响应缺少 workflow_runs 数组")
        return [run for run in runs if isinstance(run, dict)]

    def _get_run(self, run_id: int) -> dict:
        result = self._run(["gh", "api", f"repos/{{owner}}/{{repo}}/actions/runs/{run_id}"], timeout=180)
        if result.returncode != 0:
            detail = (result.stderr or result.stdout).strip()
            raise Failure(f"查询运行 #{run_id} 失败：{detail}")
        try:
            payload = json.loads(result.stdout)
        except json.JSONDecodeError as exc:
            raise Failure(f"无法解析运行 #{run_id} JSON：{exc}")
        if not isinstance(payload, dict):
            raise Failure(f"运行 #{run_id} 响应不是 JSON 对象")
        return payload

    def _get_jobs(self, run_id: int) -> list[dict]:
        result = self._run(
            ["gh", "api", f"repos/{{owner}}/{{repo}}/actions/runs/{run_id}/jobs?per_page=100"],
            timeout=180,
        )
        if result.returncode != 0:
            detail = (result.stderr or result.stdout).strip()
            raise Failure(f"查询运行 #{run_id} 的 jobs 失败：{detail}")
        try:
            payload = json.loads(result.stdout)
        except json.JSONDecodeError as exc:
            raise Failure(f"无法解析运行 #{run_id} 的 jobs JSON：{exc}")
        jobs = payload.get("jobs") if isinstance(payload, dict) else None
        if not isinstance(jobs, list):
            raise Failure(f"运行 #{run_id} 的 jobs 响应缺少 jobs 数组")
        return [job for job in jobs if isinstance(job, dict)]

    @staticmethod
    def _recency_key(run: dict) -> tuple[str, int]:
        created = run.get("created_at")
        created_key = created if isinstance(created, str) else ""
        run_id = run.get("id")
        id_key = run_id if isinstance(run_id, int) and not isinstance(run_id, bool) else 0
        return (created_key, id_key)

    @staticmethod
    def _run_id(run: dict) -> int:
        run_id = run.get("id")
        if not isinstance(run_id, int) or isinstance(run_id, bool):
            raise Failure(f"GitHub Actions 运行记录缺少整数 id：{run!r}")
        return run_id

    def _run_ci_gate(self) -> CommandResult:
        return self._run(
            [
                self.py,
                "scripts/release_ci_gate.py",
                "--tag",
                self.opts.tag,
                "--commit",
                self.sha,
                "--candidate-mode",
                "--json",
            ],
            timeout=300,
        )

    @staticmethod
    def _gate_api_error_payload(detail: str) -> dict:
        return {
            "schema": 1,
            "status": "api_error",
            "ok": False,
            "may_trigger": False,
            "exit_code": 1,
            "problems": [detail],
            "active_runs": [],
            "candidate": None,
            "waitable_quick": False,
            "timed_out": False,
        }

    def _parse_gate_result(
        self,
        result: CommandResult,
        *,
        tool: str = "release_ci_gate.py",
        trigger_note: str = "不据此触发 CI",
    ) -> dict:
        """严格解析统一 gate --json；任何结构异常都归为 api_error（绝不触发）。"""
        if result.timed_out:
            return self._gate_api_error_payload(f"{tool} 查询超时（{trigger_note}）")
        try:
            payload = json.loads(result.stdout)
        except (TypeError, json.JSONDecodeError):
            detail = (result.stderr or result.stdout).strip()
            return self._gate_api_error_payload(
                f"{tool} 未返回可解析 JSON（退出码 {result.returncode}）："
                f"{detail[:500] or '空输出'}"
            )
        if not isinstance(payload, dict):
            return self._gate_api_error_payload(f"{tool} 返回的 JSON 不是对象")
        status = payload.get("status")
        if status not in GATE_STATUSES:
            return self._gate_api_error_payload(f"{tool} 返回未知状态 {status!r}")
        if not isinstance(payload.get("ok"), bool) or not isinstance(
            payload.get("problems"), list
        ):
            return self._gate_api_error_payload(
                f"{tool} JSON 缺少 ok/problems 字段或类型异常"
            )
        if payload.get("may_trigger") is not (status == "missing"):
            return self._gate_api_error_payload(
                f"{tool} JSON 的 may_trigger 与 status 不一致"
            )
        if payload.get("exit_code") != result.returncode:
            return self._gate_api_error_payload(
                f"{tool} JSON 的 exit_code 与进程退出码不一致"
            )
        if (status == "ok") != (payload.get("ok") is True):
            return self._gate_api_error_payload(
                f"{tool} JSON 的 ok 与 status 不一致"
            )
        if (status == "ok") != (result.returncode == 0):
            return self._gate_api_error_payload(
                f"{tool} JSON 的 status 与进程退出码不一致"
            )
        return payload

    def _print_gate_payload(
        self, label: str, result: CommandResult, payload: dict
    ) -> None:
        print(f"\n▶ {label}")
        print(f"  gate 状态：{payload.get('status')}（退出码 {result.returncode}）")
        for problem in payload.get("problems") or []:
            print(f"  - {problem}", file=sys.stderr)

    def _record_gate_payload(self, payload: dict, *, bucket: str = "ci") -> None:
        self.state[bucket]["last_gate_status"] = payload.get("status")
        self.state[bucket]["last_gate_at"] = _now_iso()

    @staticmethod
    def _gate_problem_detail(payload: dict) -> str:
        problems = payload.get("problems") or []
        detail = "；".join(str(item) for item in problems[:5])
        return detail or "（无详细原因）"

    def _gate_failure_message(self, payload: dict) -> str:
        status = payload.get("status")
        detail = self._gate_problem_detail(payload)
        if status == "api_error":
            return f"release_ci_gate 接口异常（status=api_error），不触发 CI/不创建标签：{detail}"
        if status == "failed":
            return f"release_ci_gate 判定检查失败（status=failed），不自动触发 CI/不创建标签：{detail}"
        if status == "usage_error":
            return f"release_ci_gate 参数或目标校验失败（status=usage_error）：{detail}"
        return f"release_ci_gate 未通过（status={status}）：{detail}"

    def _gate_with_wait(self, label: str, *, wait_running: bool) -> dict:
        """查询 release_ci_gate；status=running 时有界轮询等待，不触发任何新运行。"""
        deadline = time.time() + self.opts.ci_timeout
        while True:
            result = self._run_ci_gate()
            payload = self._parse_gate_result(result)
            self._print_gate_payload(label, result, payload)
            self._record_gate_payload(payload)
            active = payload.get("active_runs") or []
            if active and isinstance(active[0], dict):
                run_id = active[0].get("id")
                if isinstance(run_id, int) and not isinstance(run_id, bool):
                    self.state["ci"]["waited_run_id"] = run_id
            if payload.get("status") != "running" or not wait_running:
                self._save()
                return payload
            self._save()
            remaining = deadline - time.time()
            if remaining <= 0:
                raise WaitingTimeout(
                    "ci",
                    f"等待 CI 检查完成超时（status=running，超过 {self.opts.ci_timeout:g}s）；"
                    "不会重复触发，稍后重跑续等",
                )
            time.sleep(min(self.opts.poll_interval, remaining))

    # ------------------------------------------------------------ 候选原包门禁

    def _run_candidate_gate(self) -> CommandResult:
        return self._run(
            [
                self.py,
                "scripts/release_candidate.py",
                "gate",
                "--tag",
                self.opts.tag,
                "--commit",
                self.sha,
                "--json",
            ],
            timeout=300,
        )

    def _candidate_failure_message(self, payload: dict) -> str:
        status = payload.get("status")
        detail = "；".join(str(item) for item in (payload.get("problems") or [])[:5]) or "（无详细原因）"
        return f"release_candidate_gate 未通过（status={status}）：{detail}"

    def _apply_candidate_payload(self, payload: dict) -> None:
        cand = payload.get("candidate") or {}
        if not isinstance(cand, dict):
            raise Failure("候选门禁响应缺少 candidate 对象", phase="ci")
        run_id = cand.get("run_id")
        if not isinstance(run_id, int) or isinstance(run_id, bool):
            raise Failure("候选门禁响应缺少有效 run_id", phase="ci")
        manifest = cand.get("manifest")
        linux_sha = cand.get("linux_sha256")
        artifact_name = cand.get("artifact_name")
        if not isinstance(manifest, dict) or not isinstance(linux_sha, str) or not isinstance(artifact_name, str):
            raise Failure("候选门禁响应缺少 manifest/linux_sha256/artifact_name", phase="ci")
        self.state["candidate"].update(
            {
                "verified": True,
                "run_id": run_id,
                "run_attempt": cand.get("run_attempt"),
                "artifact_name": artifact_name,
                "linux_sha256": linux_sha,
                "linux_bytes": cand.get("linux_bytes"),
                "manifest": manifest,
                "verified_at": self.state["candidate"].get("verified_at") or _now_iso(),
                "reverified_at": _now_iso(),
            }
        )

    def _candidate_gate_once(self, label: str) -> dict:
        result = self._run_candidate_gate()
        payload = self._parse_gate_result(
            result,
            tool="release_candidate.py",
            trigger_note="不据此触发候选构建",
        )
        print(f"\n▶ {label}")
        print(f"  gate 状态：{payload.get('status')}（退出码 {result.returncode}）")
        for problem in payload.get("problems") or []:
            print(f"  - {problem}", file=sys.stderr)
        return payload

    def _ensure_candidate_verified(self) -> None:
        """直接复用统一短校验，不维护第二套候选搜索/触发/等待状态机。"""
        if self.state["candidate"].get("verified"):
            print("  ✓ 候选原包已验证（状态命中，跳过闸门与触发）")
            return
        payload = self._candidate_gate_once(
            "候选原包短校验（同一可信 ci.yml run/attempt，缺包/过期/来源/验证/字节不符均阻断）"
        )
        if payload.get("status") != "ok":
            raise Failure(self._candidate_failure_message(payload), phase="ci")
        self._apply_candidate_payload(payload)
        self._record(
            "candidate_verified",
            f"run #{self.state['candidate'].get('run_id')} sha256={self.state['candidate'].get('linux_sha256')}",
        )
        self._save()
        print(
            f"  ✓ 候选原包通过门禁（run #{self.state['candidate'].get('run_id')}，"
            f"sha256={str(self.state['candidate'].get('linux_sha256'))[:12]}…）"
        )

    def _verify_candidate_still_valid(self, context: str) -> None:
        if not self.state["candidate"].get("verified"):
            self._ensure_candidate_verified()
        payload = self._candidate_gate_once(
            f"{context}：复查候选原包未过期/未被替换/验证仍有效"
        )
        if payload.get("status") != "ok":
            raise Failure(
                f"{context}：候选原包门禁未通过（{self._candidate_failure_message(payload)}）；拒绝继续",
                phase="tag" if context != "草稿/公开前" else "publish",
            )
        cand = payload.get("candidate") or {}
        run_id = cand.get("run_id")
        linux_sha = cand.get("linux_sha256")
        expected_run = self.state["candidate"].get("run_id")
        expected_sha = self.state["candidate"].get("linux_sha256")
        if run_id != expected_run or linux_sha != expected_sha:
            raise Failure(
                f"{context}：候选运行或原包 SHA 已变化（此前 #{expected_run}/{str(expected_sha)[:12]}，"
                f"当前 #{run_id}/{str(linux_sha)[:12]}），旧候选记录已过期；拒绝继续",
                phase="tag",
            )
        self.state["candidate"]["reverified_at"] = _now_iso()
        self._record("candidate_reverified", f"{context} run #{run_id}")
        self._save()

    def _verify_ci_run_identity(self, run: dict, sha: str) -> None:
        if run.get("head_sha") != sha:
            raise Failure(
                f"CI 运行 #{run.get('id')} 的 head_sha={run.get('head_sha')!r} 与候选 SHA {sha} 不一致"
            )
        event = run.get("event")
        if event is not None and event not in CI_EVENTS:
            raise Failure(f"CI 运行 #{run.get('id')} 事件 {event!r} 不是 schedule/workflow_dispatch")

    def _resolve_ci_ref(self) -> str:
        heads = self.remote_heads()
        if self.opts.ci_ref:
            if heads.get(self.opts.ci_ref) != self.sha:
                raise Failure(
                    f"--ci-ref {self.opts.ci_ref!r} 的远端头是 {heads.get(self.opts.ci_ref)!r}，"
                    f"不是候选提交 {self.sha}；拒绝触发错误 SHA 的候选检查"
                )
            return self.opts.ci_ref
        if heads.get(self.opts.main_branch) == self.sha:
            return self.opts.main_branch
        current = self._git("rev-parse", "--abbrev-ref", "HEAD").stdout.strip()
        if heads.get(current) == self.sha:
            return current
        matches = sorted(name for name, sha in heads.items() if sha == self.sha)
        if len(matches) == 1:
            return matches[0]
        if not matches:
            raise Failure(
                f"没有任何远端分支头指向候选提交 {self.sha[:12]}，无法 workflow_dispatch；"
                "请先把候选提交推到分支或传 --ci-ref"
            )
        raise Failure(f"多个远端分支指向候选提交（{', '.join(matches)}），请显式传 --ci-ref")

    def _wait_ci_and_regate(self, run: dict) -> None:
        run_id = self._run_id(run)
        self._verify_ci_run_identity(run, self.sha)
        deadline = time.time() + self.opts.ci_timeout
        print(f"  等待 CI 运行 #{run_id} 完成（超时 {self.opts.ci_timeout:g}s）...")
        while run.get("status") != "completed":
            remaining = deadline - time.time()
            if remaining <= 0:
                self._save()
                raise WaitingTimeout(
                    "ci",
                    f"等待 CI 运行 #{run_id} 完成超时（status={run.get('status')}）；"
                    "已记录运行，不会重复触发，稍后重跑续等",
                )
            time.sleep(min(self.opts.poll_interval, remaining))
            run = self._get_run(run_id)
            self._verify_ci_run_identity(run, self.sha)
        if run.get("conclusion") != "success":
            raise Failure(
                f"CI 运行 #{run_id} 已完成但未成功（conclusion={run.get('conclusion')}）；"
                "不自动重复触发，修复后等待新的成功 CI 再续跑",
                phase="ci",
            )
        payload = self._gate_with_wait(
            "发版 CI 完整度复核（release_ci_gate）", wait_running=True
        )
        if payload.get("status") != "ok":
            raise Failure(
                f"CI 运行 #{run_id} 已成功但 release_ci_gate 未通过"
                f"（{self._gate_failure_message(payload)}）；不自动重复触发",
                phase="ci",
            )
        self.state["ci"]["verified"] = True
        self.state["ci"]["verified_run_id"] = run_id
        self.state["ci"]["verified_at"] = _now_iso()
        self._record("ci_verified", f"run #{run_id}")
        self._save()
        print(f"  ✓ 同 SHA 完整严格 CI 通过（run #{run_id}）")
        self._ensure_candidate_verified()

    def _trigger_ci_and_wait(self, all_ci_runs: list[dict]) -> None:
        ci_ref = self._resolve_ci_ref()
        known_ids = sorted(
            {
                int(run["id"])
                for run in all_ci_runs
                if isinstance(run.get("id"), int) and not isinstance(run.get("id"), bool)
            }
        )
        self.state["ci"]["trigger_attempted"] = True
        self.state["ci"]["trigger_at"] = _now_iso()
        self.state["ci"]["trigger_ref"] = ci_ref
        self.state["ci"]["known_run_ids"] = known_ids
        self._record("ci_trigger_intent", f"ref={ci_ref}")
        self._save()

        cmd = [
            "gh",
            "workflow",
            "run",
            "ci.yml",
            "--ref",
            ci_ref,
            "-f",
            "run_windows_strict_matrix=true",
            "-f",
            f"candidate_tag={self.opts.tag}",
        ]
        print(
            f"\n▶ 触发候选完整 CI 与 Linux dist 单次构建（ci.yml --ref {ci_ref}，"
            f"严格 Windows 矩阵 + candidate_tag={self.opts.tag}，同一运行独立并行）"
        )
        result = self._run(cmd, timeout=180)
        if result.returncode != 0:
            _print_result("触发 ci.yml 失败", result, stream=sys.stderr)
            raise Failure(
                "触发 ci.yml 候选检查失败；为避免重复触发不会自动重试（可手动触发后重跑，"
                "或确认后重置状态中的 ci.trigger_attempted）",
                phase="ci",
            )

        deadline = time.time() + min(self.opts.run_discovery_timeout, self.opts.ci_timeout)
        found: dict | None = None
        while True:
            runs = self._workspace_runs("ci.yml", self.sha)
            candidates = [
                run
                for run in runs
                if run.get("head_sha") == self.sha
                and run.get("event") == "workflow_dispatch"
                and isinstance(run.get("id"), int)
                and run["id"] not in known_ids
            ]
            if candidates:
                found = max(candidates, key=self._recency_key)
                break
            remaining = deadline - time.time()
            if remaining <= 0:
                self._save()
                raise WaitingTimeout(
                    "ci",
                    f"已触发 ci.yml（ref={ci_ref}）但未在 {self.opts.run_discovery_timeout:g}s 内"
                    "发现候选 run；不会重复触发，稍后重跑续接",
                )
            time.sleep(min(self.opts.poll_interval, remaining))
        found_id = self._run_id(found)
        self._verify_ci_run_identity(found, self.sha)
        self.state["ci"]["trigger_run_id"] = found_id
        self._record("ci_triggered", f"run #{found_id} ref={ci_ref}")
        self._save()
        print(f"  ✓ 已绑定候选 CI 运行 #{found_id}（head_sha={self.sha[:12]}）")
        self._wait_ci_and_regate(found)

    def phase_ci(self) -> None:
        self._set_phase("ci")
        self.verify_workspace_matches_target("CI 校验前")
        if self.state["ci"].get("verified") and self.state["candidate"].get("verified"):
            print("  ✓ CI 与候选原包已验证（状态命中，跳过闸门与触发）")
            return
        if self.state["ci"].get("verified"):
            print("  ! 已有 CI 成功但候选原包尚未验证；复用既有 CI 门禁/触发/等待路径补齐候选")
        payload = self._gate_with_wait(
            "发版 CI 完整度校验（release_ci_gate）", wait_running=True
        )
        status = payload.get("status")
        if status == "ok":
            candidate = payload.get("candidate") or {}
            run_id = candidate.get("id") if isinstance(candidate, dict) else None
            self.state["ci"]["verified"] = True
            self.state["ci"]["verified_at"] = _now_iso()
            if isinstance(run_id, int) and not isinstance(run_id, bool):
                self.state["ci"]["verified_run_id"] = run_id
                detail = f"release_ci_gate 直接通过（run #{run_id}）"
            else:
                detail = "release_ci_gate 直接通过"
            self._record("ci_verified", detail)
            self._save()
            self._ensure_candidate_verified()
            return
        if status in ("api_error", "failed", "usage_error"):
            raise Failure(self._gate_failure_message(payload), phase="ci")
        if status != "missing" or payload.get("may_trigger") is not True:
            raise Failure(
                f"release_ci_gate 未确认缺少完整检查（status={status!r}），不触发 CI",
                phase="ci",
            )

        runs = self._workspace_runs("ci.yml", self.sha)
        all_for_sha = [run for run in runs if run.get("head_sha") == self.sha]

        # 恢复此前已触发的候选 run，绝不重复触发。
        if self.state["ci"].get("trigger_run_id"):
            run_id = int(self.state["ci"]["trigger_run_id"])
            run = self._get_run(run_id)
            self._verify_ci_run_identity(run, self.sha)
            self._wait_ci_and_regate(run)
            return
        if self.state["ci"].get("trigger_attempted"):
            known = set(self.state["ci"].get("known_run_ids") or [])
            new_dispatches = [
                run
                for run in all_for_sha
                if run.get("event") == "workflow_dispatch"
                and isinstance(run.get("id"), int)
                and run["id"] not in known
            ]
            if new_dispatches:
                chosen = max(new_dispatches, key=self._recency_key)
                self.state["ci"]["trigger_run_id"] = self._run_id(chosen)
                self._save()
                self._wait_ci_and_regate(chosen)
                return
            deadline = time.time() + self.opts.run_discovery_timeout
            while time.time() < deadline:
                time.sleep(min(self.opts.poll_interval, max(0.0, deadline - time.time())))
                runs = self._workspace_runs("ci.yml", self.sha)
                new_dispatches = [
                    run
                    for run in runs
                    if run.get("head_sha") == self.sha
                    and run.get("event") == "workflow_dispatch"
                    and isinstance(run.get("id"), int)
                    and run["id"] not in known
                ]
                if new_dispatches:
                    chosen = max(new_dispatches, key=self._recency_key)
                    self.state["ci"]["trigger_run_id"] = self._run_id(chosen)
                    self._save()
                    self._wait_ci_and_regate(chosen)
                    return
            raise WaitingTimeout(
                "ci",
                "此前已触发过 ci.yml 候选检查但尚未发现对应 run；不会重复触发，稍后重跑续接",
            )

        # 结构化 gate 明确确认缺少完整检查、且从未尝试触发：按 --execute 授权触发一次。
        self._trigger_ci_and_wait(all_for_sha)

    # ------------------------------------------------------------ 主线快进与标签

    def _is_ancestor(self, ancestor: str, descendant: str) -> bool:
        result = self._git("merge-base", "--is-ancestor", ancestor, descendant)
        if result.returncode == 0:
            return True
        if result.returncode == 1:
            return False
        detail = (result.stderr or result.stdout).strip()
        raise Failure(f"无法判断主线是否可快进（{ancestor[:12]} -> {descendant[:12]}）：{detail}")

    @staticmethod
    def _repo_full_name(value) -> str | None:
        if isinstance(value, dict):
            name = value.get("full_name")
            if isinstance(name, str) and name.strip():
                return name.strip()
        return None

    def _main_push_run_problem(self, run: dict) -> str | None:
        """校验 main push 快检 run 是否严格对应本次同仓同 SHA 的 ci.yml push。"""
        if run.get("head_sha") != self.sha:
            return (
                f"main push 快检运行 #{run.get('id')} 的 head_sha={run.get('head_sha')!r} "
                f"与候选 SHA {self.sha} 不一致"
            )
        if run.get("event") != "push":
            return f"main push 快检运行 #{run.get('id')} 事件为 {run.get('event')!r}，不是 push"
        branch_ok = False
        if run.get("head_branch") is not None:
            if run.get("head_branch") != self.opts.main_branch:
                return (
                    f"main push 快检运行 #{run.get('id')} 的 head_branch="
                    f"{run.get('head_branch')!r} 不是 {self.opts.main_branch!r}"
                )
            branch_ok = True
        if run.get("ref") is not None:
            if run.get("ref") != f"refs/heads/{self.opts.main_branch}":
                return (
                    f"main push 快检运行 #{run.get('id')} 的 ref={run.get('ref')!r} "
                    f"不是 refs/heads/{self.opts.main_branch}"
                )
            branch_ok = True
        if not branch_ok:
            return f"main push 快检运行 #{run.get('id')} 缺少 main 分支引用"
        path = run.get("path")
        if isinstance(path, str) and path and not path.rstrip("/").endswith(".github/workflows/ci.yml"):
            return f"main push 快检运行 #{run.get('id')} 工作流路径不是 ci.yml：{path!r}"
        repo_name = self._repo_full_name(run.get("repository"))
        head_repo_name = self._repo_full_name(run.get("head_repository"))
        if repo_name and head_repo_name and repo_name != head_repo_name:
            return (
                f"main push 快检运行 #{run.get('id')} 不是同仓运行："
                f"repository={repo_name!r} / head_repository={head_repo_name!r}"
            )
        return None

    def _verify_main_push_run_identity(self, run: dict) -> None:
        problem = self._main_push_run_problem(run)
        if problem:
            raise Failure(f"{problem}；拒绝引用该运行并拒绝创建/推送标签", phase="main_push_quick")

    def _quick_job_result(self, jobs: list[dict]) -> tuple[bool, str]:
        matches = [job for job in jobs if job.get("name") == QUICK_JOB_NAME]
        if not matches:
            return False, f"缺少 job {QUICK_JOB_NAME}"
        for job in matches:
            if job.get("status") == "completed" and job.get("conclusion") == "success":
                return True, f"{QUICK_JOB_NAME} 成功"
        conclusion = matches[0].get("conclusion")
        status = matches[0].get("status")
        return False, f"{QUICK_JOB_NAME} 未成功（status={status}, conclusion={conclusion}）"

    def _verify_main_push_quick_check(self) -> None:
        mp = self.state["tagging"]["main_push"]
        if not mp.get("attempted"):
            print("  ✓ 远端主线已是目标提交，无需快进；无本次 main push 快检等待")
            return
        if mp.get("verified"):
            print(f"  ✓ 本次 main push 快检已验证（run #{mp.get('run_id')}，状态命中）")
            return
        op = self.opts
        known = {
            int(item)
            for item in (mp.get("known_run_ids") or [])
            if isinstance(item, int) and not isinstance(item, bool)
        }
        deadline = time.time() + op.main_quick_timeout
        run: dict | None = None
        if mp.get("run_id") is not None:
            run_id = int(mp["run_id"])
            if run_id in known:
                raise Failure(
                    f"状态绑定的 main push 快检运行 #{run_id} 属于快进前历史运行，拒绝引用",
                    phase="main_push_quick",
                )
            run = self._get_run(run_id)
            self._verify_main_push_run_identity(run)
        else:
            while True:
                runs = self._workspace_runs("ci.yml", self.sha)
                candidates: list[dict] = []
                for item in runs:
                    run_id_value = item.get("id")
                    if not isinstance(run_id_value, int) or isinstance(run_id_value, bool):
                        continue
                    if run_id_value in known:
                        continue
                    if item.get("head_sha") != self.sha or item.get("event") != "push":
                        continue
                    if self._main_push_run_problem(item) is not None:
                        continue
                    candidates.append(item)
                if candidates:
                    run = max(candidates, key=self._recency_key)
                    run_id = self._run_id(run)
                    self._verify_main_push_run_identity(run)
                    mp["run_id"] = run_id
                    mp["head_sha"] = run.get("head_sha")
                    mp["head_branch"] = run.get("head_branch")
                    mp["ref"] = run.get("ref")
                    self._record("main_push_quick_bound", f"run #{run_id}")
                    self._save()
                    print(
                        f"  ✓ 已绑定本次 main push 的 ci.yml 运行 #{run_id}"
                        f"（head_sha={self.sha[:12]}，同仓同 SHA main push，排除 {len(known)} 个历史运行）"
                    )
                    break
                remaining = deadline - time.time()
                if remaining <= 0:
                    self._save()
                    raise WaitingTimeout(
                        "main_push_quick",
                        f"限时 {op.main_quick_timeout:g}s 内未发现本次 main push 对应的 ci.yml 快检运行"
                        f"（已排除 {len(known)} 个快进前历史运行）；未创建/推送标签，稍后重跑续等",
                    )
                time.sleep(min(op.poll_interval, remaining))
        run_id = self._run_id(run)
        print(
            f"  等待本次 main push 的 ci.yml 快检运行 #{run_id} 完成"
            f"（限时 {op.main_quick_timeout:g}s）..."
        )
        while run.get("status") != "completed":
            remaining = deadline - time.time()
            if remaining <= 0:
                self._save()
                raise WaitingTimeout(
                    "main_push_quick",
                    f"等待本次 main push 快检运行 #{run_id} 完成超时"
                    f"（status={run.get('status')}）；未创建/推送标签，稍后重跑续等",
                )
            time.sleep(min(op.poll_interval, remaining))
            run = self._get_run(run_id)
            self._verify_main_push_run_identity(run)
        if run.get("conclusion") != "success":
            raise Failure(
                f"本次 main push 的 ci.yml 快检运行 #{run_id} 未成功"
                f"（conclusion={run.get('conclusion')}）；拒绝创建/推送标签",
                phase="main_push_quick",
            )
        jobs = self._get_jobs(run_id)
        quick_ok, quick_detail = self._quick_job_result(jobs)
        if not quick_ok:
            raise Failure(
                f"本次 main push 的 ci.yml 快检未确认成功：{quick_detail}；拒绝创建/推送标签",
                phase="main_push_quick",
            )
        mp.update(
            {
                "run_id": run_id,
                "verified": True,
                "verified_at": _now_iso(),
                "quick_job": quick_detail,
                "head_sha": run.get("head_sha"),
                "head_branch": run.get("head_branch"),
                "ref": run.get("ref"),
            }
        )
        self._record("main_push_quick_verified", f"run #{run_id} {quick_detail}")
        self._save()
        print(f"  ✓ 本次 main push 快检成功（run #{run_id}，{quick_detail}）")

    def phase_tag(self) -> None:
        opts = self.opts
        self._set_phase("tag")
        self.verify_workspace_matches_target("标签操作前")
        local_tag = self.local_tag_commit(opts.tag)
        if local_tag and local_tag != self.sha:
            raise Failure(_tag_in_use_text(opts.tag, self.sha, local_tag))
        heads = self.remote_heads()
        remote_tags = self.remote_tags()
        remote_tag = remote_tags.get(opts.tag)
        if remote_tag and remote_tag != self.sha:
            raise Failure(_tag_in_use_text(opts.tag, self.sha, remote_tag))

        main_sha = heads.get(opts.main_branch)
        if main_sha is None:
            raise Failure(f"远端缺少主线分支 origin/{opts.main_branch}，无法正常快进主线")
        tagging = self.state["tagging"]
        mp = tagging["main_push"]
        tag_exists_same = remote_tag == self.sha
        main_advanced_after_tag = False
        if tag_exists_same and main_sha != self.sha:
            # 同 SHA 远端标签已存在（草稿/发布后主线继续前进）：只要主线正常包含候选提交，
            # 就安全续接，绝不把主线倒退推回旧候选。
            if self._git("cat-file", "-e", f"{main_sha}^{{commit}}").returncode != 0:
                fetched = self._git(
                    "fetch", "--no-tags", "origin", f"refs/heads/{opts.main_branch}", timeout=180
                )
                if fetched.returncode != 0:
                    detail = (fetched.stderr or fetched.stdout).strip()
                    raise Failure(
                        f"无法读取前进后的远端主线提交 {main_sha[:12]}：{detail}",
                        phase="tag",
                    )
            main_advanced_after_tag = self._is_ancestor(self.sha, main_sha)
        if tagging.get("main_pushed") and not mp.get("attempted") and not mp.get("verified"):
            raise Failure(
                "状态显示主线曾快进但缺少本次 main push 快检绑定（无法排除历史无关快检）；"
                "拒绝继续创建/推送标签",
                phase="tag",
            )
        if (
            mp.get("attempted")
            and main_sha != self.sha
            and not main_advanced_after_tag
            and (mp.get("run_id") is not None or mp.get("pushed_at") or mp.get("verified"))
        ):
            raise Failure(
                f"主线在本次快进/快检期间被并发改变（期望 {self.sha[:12]}，实际 {main_sha[:12]}）；"
                "拒绝创建/推送标签",
                phase="tag",
            )
        if main_advanced_after_tag:
            if tagging.get("remote_main_sha") != main_sha:
                tagging["remote_main_sha"] = main_sha
                self._record(
                    "main_ahead_resumed",
                    f"候选 {self.sha[:12]} 已包含于主线 {main_sha[:12]}，不倒退推送",
                )
                print(
                    f"  ✓ 远端主线已前进到 #{main_sha[:12]}（仍包含候选提交 {self.sha[:12]}），"
                    "同 SHA 标签已存在，按安全续接不倒退主线"
                )
                self._save()
        elif main_sha != self.sha:
            if not self._is_ancestor(main_sha, self.sha):
                raise Failure(
                    f"候选提交 {self.sha[:12]} 不能快进主线 {opts.main_branch}（当前 {main_sha[:12]}）；"
                    "拒绝非快进/强制推送"
                )
            if mp.get("attempted"):
                parent = mp.get("parent_sha")
                if parent and main_sha != parent:
                    raise Failure(
                        f"主线已从预期待快进基线变化（期望 {parent[:12]}，实际 {main_sha[:12]}）；"
                        "拒绝重复快进/创建标签",
                        phase="tag",
                    )
                # 上次推送未生效/中断：刷新快进前基线历史运行，绝不把其当成本次快检。
                runs_now = self._workspace_runs("ci.yml", self.sha)
                known_ids = set(
                    int(item)
                    for item in (mp.get("known_run_ids") or [])
                    if isinstance(item, int) and not isinstance(item, bool)
                )
                for item in runs_now:
                    rid = item.get("id")
                    if isinstance(rid, int) and not isinstance(rid, bool):
                        known_ids.add(rid)
                mp["known_run_ids"] = sorted(known_ids)
                mp["run_id"] = None
                self._save()
            else:
                runs_before = self._workspace_runs("ci.yml", self.sha)
                known_ids = sorted(
                    {
                        int(item["id"])
                        for item in runs_before
                        if isinstance(item.get("id"), int) and not isinstance(item.get("id"), bool)
                    }
                )
                mp.update(
                    {
                        "attempted": True,
                        "intent_at": _now_iso(),
                        "parent_sha": main_sha,
                        "known_run_ids": known_ids,
                        "run_id": None,
                        "verified": False,
                    }
                )
                self._record(
                    "main_push_intent",
                    f"{main_sha[:12]} -> {self.sha[:12]} known_runs={len(known_ids)}",
                )
                self._save()
            print(f"\n▶ 正常快进主线 {opts.main_branch}：{main_sha[:12]} -> {self.sha[:12]}")
            result = self._run(
                ["git", "push", "origin", f"{self.sha}:refs/heads/{opts.main_branch}"],
                timeout=300,
            )
            if result.returncode != 0:
                _print_result("快进推送主线失败", result, stream=sys.stderr)
                raise Failure("快进推送主线失败（禁止强制推送）；未创建/推送标签", phase="tag")
            verify = self.remote_heads()
            after_main = verify.get(opts.main_branch)
            if after_main == self.sha:
                tagging["main_pushed"] = True
                tagging["remote_main_sha"] = self.sha
                mp["pushed_at"] = _now_iso()
                self._record("main_fast_forward", f"{main_sha[:12]} -> {self.sha[:12]}")
                self._save()
                print("  ✓ 主线已快进到候选提交")
            elif after_main == main_sha:
                raise Failure(
                    "快进推送主线后远端主线未变化，无法确认本次 push；拒绝创建/推送标签",
                    phase="tag",
                )
            else:
                raise Failure(
                    f"快进推送主线后主线被并发改变（当前 {str(after_main)[:12]}）；"
                    "拒绝创建/推送标签",
                    phase="tag",
                )
        else:
            tagging["remote_main_sha"] = self.sha

        # 如需快进主线：必须先核对本次（排除历史）同仓同 SHA main push 快检成功。
        self._verify_main_push_quick_check()

        # 重新读取标签现状，避免并发创建的同名标签被覆盖。
        local_tag = self.local_tag_commit(opts.tag)
        if local_tag and local_tag != self.sha:
            raise Failure(_tag_in_use_text(opts.tag, self.sha, local_tag))
        remote_tags = self.remote_tags()
        remote_tag = remote_tags.get(opts.tag)
        if remote_tag and remote_tag != self.sha:
            raise Failure(_tag_in_use_text(opts.tag, self.sha, remote_tag))
        if remote_tag == self.sha:
            if local_tag is None:
                result = self._git("tag", opts.tag, self.sha, timeout=60)
                if result.returncode != 0:
                    detail = (result.stderr or result.stdout).strip()
                    raise Failure(f"创建本机标签 {opts.tag} 失败：{detail}", phase="tag")
                tagging["local_created"] = True
                self._record("tag_created_local", opts.tag)
                self._save()
                print(f"  ✓ 已在本机创建标签 {opts.tag} -> {self.sha[:12]}")
            tagging["remote_exists"] = True
            tagging["resumed_existing"] = True
            self._record("tag_resumed_existing", opts.tag)
            self._save()
            print(f"  ✓ 远端已有同 SHA 标签 {opts.tag}，安全续接（不覆盖、不重复推送）")
            return

        # 创建顺序新标签前：复查完整严格 CI、主线、标签三件事。
        payload = self._gate_with_wait(
            "创建标签前复查完整严格 CI（release_ci_gate）", wait_running=False
        )
        if payload.get("status") != "ok":
            raise Failure(
                "创建标签前复查同 SHA 完整严格 CI 未通过"
                f"（{self._gate_failure_message(payload)}）；拒绝创建/推送标签",
                phase="tag",
            )
        self.state["ci"]["verified"] = True
        self.state["ci"]["reverified_at"] = _now_iso()
        self._record("ci_reverified_before_tag", "release_ci_gate")
        self._save()
        self._verify_candidate_still_valid("创建标签前")

        heads_after = self.remote_heads()
        main_after = heads_after.get(opts.main_branch)
        if main_after != self.sha:
            raise Failure(
                f"主线在创建标签前发生并发变化（期望 {self.sha[:12]}，实际 {str(main_after)[:12]}）；"
                "拒绝创建/推送标签",
                phase="tag",
            )
        tagging["remote_main_sha"] = self.sha

        local_tag = self.local_tag_commit(opts.tag)
        if local_tag and local_tag != self.sha:
            raise Failure(_tag_in_use_text(opts.tag, self.sha, local_tag))
        remote_tags = self.remote_tags()
        remote_tag = remote_tags.get(opts.tag)
        if remote_tag and remote_tag != self.sha:
            raise Failure(_tag_in_use_text(opts.tag, self.sha, remote_tag))
        if remote_tag == self.sha:
            if local_tag is None:
                result = self._git("tag", opts.tag, self.sha, timeout=60)
                if result.returncode != 0:
                    detail = (result.stderr or result.stdout).strip()
                    raise Failure(f"创建本机标签 {opts.tag} 失败：{detail}", phase="tag")
                tagging["local_created"] = True
                self._record("tag_created_local", opts.tag)
            tagging["remote_exists"] = True
            tagging["resumed_existing"] = True
            self._record("tag_resumed_existing", opts.tag)
            self._save()
            print(f"  ✓ 复查时发现远端已有同 SHA 标签 {opts.tag}，安全续接（不覆盖、不重复推送）")
            return
        existing_same = local_tag == self.sha
        all_tags = set(self.local_tag_names()) | set(remote_tags)
        self._check_sequential_tag(opts.tag, sorted(all_tags), existing_same_sha=existing_same)
        if local_tag is None:
            result = self._git("tag", opts.tag, self.sha, timeout=60)
            if result.returncode != 0:
                detail = (result.stderr or result.stdout).strip()
                raise Failure(f"创建标签 {opts.tag} 失败：{detail}", phase="tag")
            tagging["local_created"] = True
            self._record("tag_created_local", opts.tag)
            self._save()
            print(f"  ✓ 已在本机创建标签 {opts.tag} -> {self.sha[:12]}")

        print(f"\n▶ 推送标签 {opts.tag}（触发 release.yml）")
        result = self._run(["git", "push", "origin", f"refs/tags/{opts.tag}"], timeout=300)
        if result.returncode != 0:
            _print_result("推送标签失败", result, stream=sys.stderr)
            remote_after = self.remote_tags()
            if remote_after.get(opts.tag) == self.sha:
                tagging["remote_exists"] = True
                tagging["resumed_existing"] = True
                self._record("tag_resumed_existing", opts.tag)
                self._save()
                print(f"  ✓ 远端已有同 SHA 标签 {opts.tag}（并发创建），安全续接不覆盖")
                return
            raise Failure(f"推送标签 {opts.tag} 失败；未覆盖已有标签", phase="tag")
        verify_tags = self.remote_tags()
        if verify_tags.get(opts.tag) != self.sha:
            raise Failure(f"推送后远端标签 {opts.tag} 未指向候选提交，拒绝继续", phase="tag")
        tagging["remote_exists"] = True
        tagging["pushed"] = True
        tagging["pushed_at"] = _now_iso()
        self._record("tag_pushed", opts.tag)
        self._save()
        print(f"  ✓ 已推送标签 {opts.tag}（head_sha={self.sha[:12]}）")

    # ------------------------------------------------------------ 本机/远端打包

    def _ssh_command(self, host: str, config: str | None, remote_command: str) -> list[str]:
        cmd = ["ssh"]
        if config:
            cmd += ["-F", str(config)]
        cmd += ["-o", "BatchMode=yes", host, remote_command]
        return cmd

    def _ssh_run(self, label: str, host: str, config: str | None, remote_command: str, *, timeout: float) -> CommandResult:
        result = self.runner(self._ssh_command(host, config, remote_command), timeout=timeout)
        if result.timed_out:
            raise WaitingTimeout("build_local", f"{label} 超时：{remote_command}")
        if result.returncode != 0:
            _print_result(label, result, stream=sys.stderr)
            raise Failure(f"{label} 失败（退出码 {result.returncode}）")
        return result

    def _platform_expected_names(self, key: str) -> tuple[str, ...]:
        if key == "extension":
            return (release_verify.extension_asset_name(self.opts.tag),)
        return release_verify.expected_asset_names(self.opts.tag)[key]

    def _platform_done_valid(self, key: str) -> bool:
        info = self.state["builds"].get(key) or {}
        if not info.get("done"):
            return False
        if info.get("sha") != self.sha or info.get("tag") != self.opts.tag:
            return False
        directory = self.opts.exchange_dir / self.opts.tag / key
        expected = self._platform_expected_names(key)
        mapping, errors = release_merge.validate_source(
            key, directory, self.opts.tag, expected
        )
        if errors or not mapping:
            return False
        if info.get("files") != _file_digests(directory):
            return False
        return True

    def _verify_remote_checkout(self, key: str, host: str, config: str | None, directory: str) -> None:
        if key == "windows":
            dir_expr = _win_quote(directory)
        else:
            dir_expr = _posix_quote(directory)
        for label, suffix in (
            ("远端源码 SHA 校验", "rev-parse HEAD"),
            ("远端工作区洁净校验", "status --porcelain"),
        ):
            command = f"git -C {dir_expr} {suffix}"
            result = self._ssh_run(f"{key} {label}", host, config, command, timeout=120)
            output = result.stdout.strip()
            if suffix == "rev-parse HEAD":
                if output.lower() != self.sha.lower():
                    raise Failure(
                        f"{key} 远端源码 SHA 不匹配：期望 {self.sha}，实际 {output or '（空）'}；"
                        "拒绝用旧源码/旧包发布"
                    )
            elif output:
                raise Failure(f"{key} 远端工作区不干净（含未提交改动），拒绝构建旧包：\n{output}")

    def _verify_local_checkout(self, key: str) -> None:
        if key == "macos" and sys.platform != "darwin":
            raise Failure("未指定 --mac-ssh 且当前不是 macOS，无法本机打 macOS 包")
        if key == "windows" and os.name != "nt":
            raise Failure("未指定 --windows-ssh 且当前不是 Windows，无法本机打 Windows 包")
        head = self._git("rev-parse", "HEAD").stdout.strip()
        if head.lower() != self.sha.lower():
            raise Failure(
                f"{key} 本机检出 SHA 不匹配：期望 {self.sha}，实际 {head or '（空）'}；拒绝构建旧包"
            )
        status = self._git("status", "--porcelain")
        if status.returncode != 0 or status.stdout.strip():
            raise Failure(f"{key} 本机工作区不干净，拒绝构建：\n{status.stdout.strip()}")

    def _fetch_remote_artifacts(
        self,
        key: str,
        host: str,
        config: str | None,
        remote_dir: str,
        dest: Path,
        expected: tuple[str, ...],
    ) -> None:
        if dest.exists():
            shutil.rmtree(dest)
        dest.mkdir(parents=True)
        for name in [*expected, CHECKSUM_FILE]:
            remote_path = (
                remote_dir.replace("\\", "/").rstrip("/")
                + f"/dist/{self.opts.tag}/{name}"
            )
            cmd = ["scp"]
            if config:
                cmd += ["-F", str(config)]
            cmd += ["-q", "-o", "BatchMode=yes", f"{host}:{remote_path}", str(dest / name)]
            result = self.runner(cmd, timeout=600)
            if result.timed_out:
                raise WaitingTimeout("build_local", f"{key} 取件超时：{name}")
            if result.returncode != 0 or not (dest / name).is_file():
                _print_result(f"{key} 取件失败：{name}", result, stream=sys.stderr)
                raise Failure(f"{key} 从远端取件失败：{name}")

    def _copy_local_artifacts(self, key: str, dest: Path, expected: tuple[str, ...]) -> None:
        source = self.opts.root / "dist" / self.opts.tag
        if dest.exists():
            shutil.rmtree(dest)
        dest.mkdir(parents=True)
        for name in [*expected, CHECKSUM_FILE]:
            src = source / name
            if not src.is_file():
                raise Failure(f"{key} 本机打包产物缺失：{src}")
            shutil.copy2(src, dest / name)

    def _build_platform_task(self, key: str) -> dict:
        opts = self.opts
        if key == "macos":
            host, config = opts.mac_ssh, opts.mac_ssh_config
            direct_dir = opts.mac_dir
            expected = self._platform_expected_names("macos")
            if host:
                if not direct_dir:
                    raise Failure("使用 --mac-ssh 时必须同时提供 --mac-dir")
                remote_dir = _validate_remote_dir(direct_dir, "--mac-dir")
                self._verify_remote_checkout(key, host, config, remote_dir)
                for target in ("aarch64-apple-darwin", "x86_64-apple-darwin"):
                    command = (
                        f"cd {_posix_quote(remote_dir)} && ./scripts/package_release.sh "
                        f"{_posix_quote(opts.tag)} --only-app --profile dist --target {target} "
                        f"--expected-commit {self.sha}"
                    )
                    print(f"\n▶ macOS 远端打包（{target}）：ssh {host}")
                    self._ssh_run(
                        f"macOS 打包 {target}",
                        host,
                        config,
                        command,
                        timeout=opts.build_timeout,
                    )
                dest = opts.exchange_dir / opts.tag / "macos"
                self._fetch_remote_artifacts(key, host, config, remote_dir, dest, expected)
            else:
                self._verify_local_checkout(key)
                for target in ("aarch64-apple-darwin", "x86_64-apple-darwin"):
                    print(f"\n▶ macOS 本机打包（{target}）")
                    result = self._run(
                        [
                            "bash",
                            "scripts/package_release.sh",
                            opts.tag,
                            "--only-app",
                            "--profile",
                            "dist",
                            "--target",
                            target,
                            "--expected-commit",
                            self.sha,
                        ],
                        timeout=opts.build_timeout,
                    )
                    if result.timed_out:
                        raise WaitingTimeout("build_local", f"macOS 本机打包超时（{target}）")
                    if result.returncode != 0:
                        _print_result(f"macOS 本机打包失败（{target}）", result, stream=sys.stderr)
                        raise Failure(f"macOS 本机打包失败（{target}）")
                dest = opts.exchange_dir / opts.tag / "macos"
                self._copy_local_artifacts(key, dest, expected)
        elif key == "windows":
            host, config = opts.windows_ssh, opts.windows_ssh_config
            direct_dir = opts.windows_dir
            expected = self._platform_expected_names("windows")
            if host:
                if not direct_dir:
                    raise Failure("使用 --windows-ssh 时必须同时提供 --windows-dir")
                remote_dir = _validate_remote_dir(direct_dir, "--windows-dir")
                self._verify_remote_checkout(key, host, config, remote_dir)
                script_path = _join_remote(remote_dir, "scripts", "package_windows.ps1", sep="/")
                command = (
                    f"pwsh -NoProfile -ExecutionPolicy Bypass -File {_win_quote(script_path)} "
                    f"-Tag {_win_quote(opts.tag)} -Profile dist -ExpectedCommit {self.sha}"
                )
                print(f"\n▶ Windows 远端打包：ssh {host}")
                self._ssh_run(
                    "Windows 打包", host, config, command, timeout=opts.build_timeout
                )
                installer = _join_remote(
                    remote_dir,
                    "dist",
                    opts.tag,
                    f"Fullfold-{opts.tag}-windows-x64-setup.exe",
                    sep="/",
                )
                test_script = _join_remote(
                    remote_dir, "scripts", "test_windows_installer.ps1", sep="/"
                )
                test_command = (
                    f"pwsh -NoProfile -ExecutionPolicy Bypass -File {_win_quote(test_script)} "
                    f"-Installer {_win_quote(installer)} -SkipGuiLaunch"
                )
                print("▶ Windows 安装器自测（-SkipGuiLaunch）")
                self._ssh_run(
                    "Windows 安装器自测", host, config, test_command, timeout=opts.build_timeout
                )
                dest = opts.exchange_dir / opts.tag / "windows"
                self._fetch_remote_artifacts(key, host, config, remote_dir, dest, expected)
            else:
                self._verify_local_checkout(key)
                print("\n▶ Windows 本机打包")
                result = self._run(
                    [
                        "pwsh",
                        "-NoProfile",
                        "-ExecutionPolicy",
                        "Bypass",
                        "-File",
                        str(opts.root / "scripts" / "package_windows.ps1"),
                        "-Tag",
                        opts.tag,
                        "-Profile",
                        "dist",
                        "-ExpectedCommit",
                        self.sha,
                    ],
                    timeout=opts.build_timeout,
                )
                if result.timed_out:
                    raise WaitingTimeout("build_local", "Windows 本机打包超时")
                if result.returncode != 0:
                    _print_result("Windows 本机打包失败", result, stream=sys.stderr)
                    raise Failure("Windows 本机打包失败")
                installer_path = (
                    opts.root / "dist" / opts.tag / f"Fullfold-{opts.tag}-windows-x64-setup.exe"
                )
                print("▶ Windows 安装器自测（-SkipGuiLaunch）")
                result = self._run(
                    [
                        "pwsh",
                        "-NoProfile",
                        "-ExecutionPolicy",
                        "Bypass",
                        "-File",
                        str(opts.root / "scripts" / "test_windows_installer.ps1"),
                        "-Installer",
                        str(installer_path),
                        "-SkipGuiLaunch",
                    ],
                    timeout=opts.build_timeout,
                )
                if result.timed_out:
                    raise WaitingTimeout("build_local", "Windows 安装器自测超时")
                if result.returncode != 0:
                    _print_result("Windows 安装器自测失败", result, stream=sys.stderr)
                    raise Failure("Windows 安装器自测失败")
                dest = opts.exchange_dir / opts.tag / "windows"
                self._copy_local_artifacts(key, dest, expected)
        else:
            raise Failure(f"未知本机平台：{key}")

        dest = opts.exchange_dir / opts.tag / key
        mapping, errors = release_merge.validate_source(
            key, dest, opts.tag, self._platform_expected_names(key)
        )
        if errors or not mapping:
            raise Failure(f"{key} 产物来源/校验失败：\n" + "\n".join(errors or ["没有校验到资产"]))
        info = {
            "done": True,
            "sha": self.sha,
            "tag": opts.tag,
            "source": f"ssh:{host}" if host else "local",
            "files": _file_digests(dest),
            "at": _now_iso(),
        }
        self._record("build_done", key)
        return info

    def _record_platform_done(self, key: str, info: dict) -> None:
        self.state["builds"][key] = info
        self._save()
        print(f"  ✓ {key} 产物已校验并入库：{info.get('source')}")

    # ------------------------------------------------------------ 云端 release.yml

    def _release_run_identity_error(self, run: dict) -> str | None:
        opts = self.opts
        run_id = run.get("id")
        if run.get("head_sha") != self.sha:
            return (
                f"release 运行 #{run_id} 的 head_sha={run.get('head_sha')!r} "
                f"与候选 SHA {self.sha} 不一致，拒绝绑定/取件"
            )
        head_branch = run.get("head_branch")
        ref = run.get("ref")
        if head_branch is None and ref is None:
            return f"release 运行 #{run_id} 缺少标签分支/引用，拒绝绑定/取件"
        if head_branch is not None and head_branch != opts.tag:
            return (
                f"release 运行 #{run_id} 的 head_branch={head_branch!r} "
                f"不是目标标签 {opts.tag}，拒绝取件"
            )
        if ref is not None and ref != f"refs/tags/{opts.tag}":
            return (
                f"release 运行 #{run_id} 的 ref={ref!r} 不是 refs/tags/{opts.tag}，拒绝取件"
            )
        path = run.get("path")
        if isinstance(path, str) and path and not path.rstrip("/").endswith(".github/workflows/release.yml"):
            return f"release 运行 #{run_id} 工作流路径异常：{path!r}"
        event = run.get("event")
        if event is not None and event not in RELEASE_EVENTS:
            return f"release 运行 #{run_id} 事件 {event!r} 不是标签推送或手动触发"
        has_repo_info = (
            run.get("repository") is not None or run.get("head_repository") is not None
        )
        if has_repo_info:
            expected = self._expected_repo_slug()
            for key in ("repository", "head_repository"):
                if run.get(key) is None:
                    continue
                name = self._repo_full_name(run.get(key))
                if not name:
                    return (
                        f"release 运行 #{run_id} 的 {key} 缺少可确认的 full_name，拒绝取件"
                    )
                if name.lower() != expected.lower():
                    return (
                        f"release 运行 #{run_id} 来源仓库 {key}={name!r} 与当前仓库 "
                        f"{expected!r} 不一致，拒绝取件"
                    )
        return None

    def _verify_release_run_identity(self, run: dict) -> None:
        problem = self._release_run_identity_error(run)
        if problem:
            raise Failure(problem, phase="build_cloud")

    def _matching_release_runs(self, runs: list[dict]) -> list[dict]:
        return [run for run in runs if self._release_run_identity_error(run) is None]

    @staticmethod
    def _job_skipped(job: dict) -> bool:
        return job.get("status") == "skipped" or job.get("conclusion") == "skipped"

    def _confirmed_verify_only(self, run: dict, jobs: list[dict]) -> bool:
        """只有已完成且实际执行了验真 job、无任何实际打包 job 的记录才确认是仅验真运行。"""
        if run.get("status") != "completed":
            return False
        verify_executed = any(
            job.get("name") == VERIFY_PUBLISHED_JOB_NAME
            and job.get("status") == "completed"
            and job.get("conclusion") not in (None, "skipped")
            for job in jobs
        )
        if not verify_executed:
            return False
        packaging_names = {
            LINUX_JOB_NAME,
            EXTENSION_JOB_NAME,
            "Hygiene & third-party licences",
            "Trusted CI evidence (same repo & SHA)",
        }
        for job in jobs:
            if job.get("name") in packaging_names and not self._job_skipped(job):
                return False
        return True

    def _assess_release_jobs(self, run: dict, jobs: list[dict]) -> tuple[str, str]:
        """把 release.yml 运行分类；仅确定是仅验真任务才排除，失败/取消/不完整一律阻断。"""
        run_id = run.get("id")
        if self._confirmed_verify_only(run, jobs):
            return (
                "verify_only",
                f"运行 #{run_id} 仅执行发布后线上验真（{VERIFY_PUBLISHED_JOB_NAME}）",
            )
        completed = run.get("status") == "completed"
        if not completed:
            return (
                "packaging_pending",
                f"运行 #{run_id} 尚未完成（status={run.get('status')}）",
            )
        if run.get("conclusion") != "success":
            return (
                "packaging_failed",
                f"release.yml 运行 #{run_id} 未成功（conclusion={run.get('conclusion')}）",
            )
        meta_jobs = [job for job in jobs if job.get("name") == META_JOB_NAME]
        if not any(
            job.get("status") == "completed" and job.get("conclusion") == "success"
            for job in meta_jobs
        ):
            return (
                "packaging_invalid",
                f"运行 #{run_id} 缺少成功的 {META_JOB_NAME} job",
            )
        linux_jobs = [job for job in jobs if job.get("name") == LINUX_JOB_NAME]
        if not any(
            job.get("status") == "completed" and job.get("conclusion") == "success"
            for job in linux_jobs
        ):
            return (
                "packaging_invalid",
                f"运行 #{run_id} 缺少成功完成的 {LINUX_JOB_NAME} 构建 job",
            )
        extension_jobs = [
            job for job in jobs if job.get("name") == EXTENSION_JOB_NAME
        ]
        extension_success = any(
            job.get("status") == "completed" and job.get("conclusion") == "success"
            for job in extension_jobs
        )
        extension_failed = [
            job
            for job in extension_jobs
            if not self._job_skipped(job)
            and not (
                job.get("status") == "completed"
                and job.get("conclusion") == "success"
            )
        ]
        if self.state.get("require_extension") and not extension_success:
            if extension_failed:
                return (
                    "packaging_failed",
                    f"运行 #{run_id} 的 {EXTENSION_JOB_NAME} job 未成功",
                )
            return (
                "packaging_invalid",
                f"运行 #{run_id} 缺少成功的 {EXTENSION_JOB_NAME} job（已要求扩展发布）",
            )
        if extension_failed:
            return (
                "packaging_failed",
                f"运行 #{run_id} 的 {EXTENSION_JOB_NAME} job 未成功",
            )
        return ("packaging_ready", f"运行 #{run_id} 为完整打包运行")

    def _extension_built_in_jobs(self, jobs: list[dict]) -> bool:
        return any(
            job.get("name") == EXTENSION_JOB_NAME
            and job.get("status") == "completed"
            and job.get("conclusion") == "success"
            for job in jobs
        )

    def _select_release_candidate(
        self,
        runs: list[dict],
        *,
        min_key: tuple[str, int] | None = None,
        exclude_ids: set[int] | None = None,
    ) -> tuple[dict | None, list[str]]:
        """返回最新同仓同 SHA 同标签同工作流运行；只排除确定仅验真的运行。"""
        excluded = exclude_ids or set()
        candidates: list[tuple[dict, str, str]] = []
        rejected: list[str] = []
        for run in runs:
            if self._release_run_identity_error(run) is not None:
                continue
            run_id = run.get("id")
            if not isinstance(run_id, int) or isinstance(run_id, bool):
                continue
            if run_id in excluded:
                continue
            if min_key is not None and self._recency_key(run) <= min_key:
                continue
            jobs = self._get_jobs(run_id)
            kind, detail = self._assess_release_jobs(run, jobs)
            if kind == "verify_only":
                rejected.append(detail)
                continue
            candidates.append((run, kind, detail))
        if not candidates:
            return None, rejected
        run, kind, detail = max(candidates, key=lambda item: self._recency_key(item[0]))
        return {"run": run, "kind": kind, "detail": detail}, rejected

    def _recheck_bound_release_run(self, context: str) -> None:
        """恢复/发布前复查更新的同 SHA 运行，禁止用旧成功绕过更新失败或跨运行拼包。"""
        state_rr = self.state["release_run"]
        bound_id = state_rr.get("run_id")
        if not isinstance(bound_id, int) or isinstance(bound_id, bool):
            return
        deadline = time.time() + self.opts.release_timeout
        while True:
            runs = self._workspace_runs("release.yml", self.sha)
            candidate, _rejected = self._select_release_candidate(runs)
            if candidate is None:
                return
            newest = candidate["run"]
            newest_id = self._run_id(newest)
            if newest_id == bound_id:
                return
            bound_run = next(
                (item for item in runs if item.get("id") == bound_id), None
            )
            if bound_run is None:
                bound_run = self._get_run(bound_id)
            if self._recency_key(newest) <= self._recency_key(bound_run):
                return
            kind = candidate["kind"]
            detail = candidate["detail"]
            if kind == "packaging_pending":
                remaining = deadline - time.time()
                if remaining <= 0:
                    self._save()
                    raise WaitingTimeout(
                        "build_cloud",
                        f"{context}：存在比已绑定运行 #{bound_id} 更新的 release.yml "
                        f"打包运行 #{newest_id} 尚未完成（status={newest.get('status')}）；"
                        "不会沿用旧运行或继续发布，稍后重跑复查",
                    )
                time.sleep(min(self.opts.poll_interval, remaining))
                continue
            if kind in ("packaging_failed", "packaging_invalid"):
                raise Failure(
                    f"{context}：存在比已绑定运行 #{bound_id} 更新的 release.yml "
                    f"打包运行 #{newest_id} 未成功或不完整（{detail}）；"
                    "拒绝退回旧成功、跨运行拼包或继续发布",
                    phase="build_cloud",
                )
            return

    def _bind_release_run(self, run: dict) -> None:
        self._verify_release_run_identity(run)
        run_id = self._run_id(run)
        state_rr = self.state["release_run"]
        previous = state_rr.get("run_id")
        state_rr.update(
            {
                "run_id": run_id,
                "head_sha": run.get("head_sha"),
                "head_branch": run.get("head_branch"),
                "ref": run.get("ref"),
                "event": run.get("event"),
                "conclusion": None,
                "extension_built": False,
                "extension_required": bool(self.state.get("require_extension")),
                "completed": False,
            }
        )
        if isinstance(previous, int) and not isinstance(previous, bool) and previous != run_id:
            self._record("release_run_rebound", f"#{previous} -> #{run_id}")
        else:
            self._record("release_run_bound", f"run #{run_id}")
        self._save()
        print(f"  ✓ 已绑定云端 release.yml 运行 #{run_id}（head_sha={self.sha[:12]}）")

    def _trigger_release_workflow(self, all_runs: list[dict]) -> None:
        known_ids = sorted(
            {
                int(run["id"])
                for run in all_runs
                if isinstance(run.get("id"), int) and not isinstance(run.get("id"), bool)
            }
        )
        self.state["release_run"]["trigger_attempted"] = True
        self.state["release_run"]["trigger_at"] = _now_iso()
        self.state["release_run"]["known_run_ids"] = known_ids
        self._record("release_trigger_intent", self.opts.tag)
        self._save()
        cmd = [
            "gh",
            "workflow",
            "run",
            "release.yml",
            "--ref",
            self.opts.tag,
            "-f",
            f"tag={self.opts.tag}",
        ]
        print(f"\n▶ 手动触发 release.yml（tag={self.opts.tag}）")
        result = self._run(cmd, timeout=180)
        if result.returncode != 0:
            _print_result("触发 release.yml 失败", result, stream=sys.stderr)
            raise Failure(
                "触发 release.yml 失败；为避免重复触发不会自动重试（可手动触发后重跑续接）",
                phase="build_cloud",
            )

    def _valid_cloud_artifact_run_ids(self) -> dict[str, int]:
        result: dict[str, int] = {}
        for key in ("linux", "extension"):
            if not self._platform_done_valid(key):
                continue
            info = self.state["builds"].get(key) or {}
            run_id = info.get("run_id")
            if isinstance(run_id, int) and not isinstance(run_id, bool):
                result[key] = run_id
        return result

    def _cloud_artifacts_ready(self) -> bool:
        if not self.state["release_run"].get("completed"):
            return False
        run_id = self.state["release_run"].get("run_id")
        if not isinstance(run_id, int) or isinstance(run_id, bool):
            return False
        keys = ["linux"]
        if self.state.get("require_extension"):
            keys.append("extension")
        for key in keys:
            if not self._platform_done_valid(key):
                return False
            info = self.state["builds"].get(key) or {}
            if info.get("run_id") != run_id:
                return False
        return True

    def _download_cloud_artifact(self, key: str, artifact_name: str, run_id: int) -> None:
        if self._platform_done_valid(key):
            info = self.state["builds"].get(key) or {}
            existing_run = info.get("run_id")
            if existing_run == run_id:
                print(f"  ✓ 云端 {key} artifact 已有有效本地副本，跳过重复取件")
                return
            raise Failure(
                f"云端 {key} 产物已来自运行 #{existing_run}，本次绑定 #{run_id}，"
                "拒绝跨运行拼包；请清理对应产物后重试",
                phase="build_cloud",
            )
        dest = self.opts.exchange_dir / self.opts.tag / key
        if dest.exists():
            shutil.rmtree(dest)
        dest.mkdir(parents=True)
        print(f"\n▶ 取回云端 artifact：gh run download {run_id} -n {artifact_name}")
        result = self._run(
            ["gh", "run", "download", str(run_id), "-n", artifact_name, "-D", str(dest)],
            timeout=self.opts.download_timeout,
        )
        if result.timed_out:
            raise WaitingTimeout("build_cloud", f"下载 artifact {artifact_name} 超时")
        if result.returncode != 0:
            _print_result(f"下载 artifact {artifact_name} 失败", result, stream=sys.stderr)
            raise Failure(f"下载云端 artifact {artifact_name} 失败（run #{run_id}）")
        expected = self._platform_expected_names(key)
        mapping, errors = release_merge.validate_source(
            key, dest, self.opts.tag, expected
        )
        if errors or not mapping:
            raise Failure(
                f"云端 {key} artifact 来源/内容校验失败（拒绝旧包/旧 tag/错误 SHA）：\n"
                + "\n".join(errors or ["没有校验到资产"])
            )
        if key == "linux":
            expected_sha = self.state.get("candidate", {}).get("linux_sha256")
            linux_name = release_verify.expected_asset_names(self.opts.tag)["linux"][0]
            linux_file = dest / linux_name
            if not isinstance(expected_sha, str) or not expected_sha:
                raise Failure(
                    "发布 Linux 原包前缺少候选 manifest 原包 SHA，拒绝未验证发布",
                    phase="build_cloud",
                )
            actual_sha = release_verify.sha256_file(linux_file)
            if actual_sha != expected_sha:
                raise Failure(
                    f"发布 Linux 原包 SHA-256 {actual_sha} 与候选原包 {expected_sha} 不一致；"
                    "拒绝重编/换包发布",
                    phase="build_cloud",
                )
            if linux_name != self.state["candidate"].get("artifact_name"):
                raise Failure(
                    "发布 Linux 产物名与候选记录不一致，拒绝继续",
                    phase="build_cloud",
                )
        info = {
            "done": True,
            "sha": self.sha,
            "tag": self.opts.tag,
            "run_id": run_id,
            "artifact": artifact_name,
            "source": f"gh:run/{run_id}/{artifact_name}",
            "files": _file_digests(dest),
            "at": _now_iso(),
        }
        self.state["builds"][key] = info
        self._record("cloud_artifact_downloaded", f"{key} from run #{run_id}")
        self._save()
        print(f"  ✓ 云端 {key} artifact 已校验：{len(mapping)} 个文件")

    def _cloud_task(self) -> None:
        opts = self.opts
        self._set_phase("build_cloud")
        state_rr = self.state["release_run"]
        if state_rr.get("run_id") and not self.state["publish"].get("released"):
            self._recheck_bound_release_run("云端取件前")
        if self._cloud_artifacts_ready():
            print("  ✓ 云端产物已取件且校验通过，跳过重复等待/取件")
            return
        existing_artifacts = self._valid_cloud_artifact_run_ids()
        if len(set(existing_artifacts.values())) > 1:
            raise Failure(
                f"已有云端产物来自不同运行 {existing_artifacts}，拒绝跨运行拼包",
                phase="build_cloud",
            )
        locked_artifact_run = next(iter(existing_artifacts.values()), None)
        if (
            locked_artifact_run is not None
            and state_rr.get("run_id") is not None
            and int(state_rr["run_id"]) != locked_artifact_run
        ):
            raise Failure(
                f"状态绑定的 release.yml 运行 #{state_rr['run_id']} 与已有云端产物来源 "
                f"#{locked_artifact_run} 不一致，拒绝跨运行拼包",
                phase="build_cloud",
            )

        run: dict | None = None
        if state_rr.get("run_id"):
            bound_id = int(state_rr["run_id"])
            run = self._get_run(bound_id)
            self._verify_release_run_identity(run)
            if run.get("status") == "completed" and run.get("conclusion") != "success":
                if existing_artifacts:
                    state_rr["conclusion"] = run.get("conclusion")
                    self._save()
                    raise Failure(
                        f"release.yml 运行 #{bound_id} 未成功（conclusion={run.get('conclusion')}）"
                        "且已有部分云端产物锁定旧运行，拒绝跨运行拼包/取回半成品",
                        phase="build_cloud",
                    )
                runs = self._workspace_runs("release.yml", self.sha)
                candidate, rejected = self._select_release_candidate(
                    runs,
                    min_key=self._recency_key(run),
                    exclude_ids={bound_id},
                )
                if candidate is None:
                    state_rr["conclusion"] = run.get("conclusion")
                    self._save()
                    extra = (
                        "；更新的运行均被排除（" + "；".join(rejected[:3]) + "）"
                        if rejected
                        else ""
                    )
                    raise Failure(
                        f"release.yml 运行 #{bound_id} 未成功（conclusion={run.get('conclusion')}）"
                        f"{extra}；不取回半成品/旧产物，请修复后重跑",
                        phase="build_cloud",
                    )
                old_conclusion = run.get("conclusion")
                new_run = candidate["run"]
                new_id = self._run_id(new_run)
                self._bind_release_run(new_run)
                print(
                    f"  ! 原绑定 release.yml #{bound_id} 未成功（conclusion={old_conclusion}），"
                    f"续接更新的同仓同 SHA 同标签打包运行 #{new_id}"
                )
                run = new_run
        else:
            runs = self._workspace_runs("release.yml", self.sha)
            candidate, rejected = self._select_release_candidate(runs)
            if candidate is None:
                deadline = time.time() + opts.run_discovery_timeout
                while candidate is None:
                    remaining = deadline - time.time()
                    if remaining <= 0:
                        break
                    time.sleep(min(opts.poll_interval, remaining))
                    runs = self._workspace_runs("release.yml", self.sha)
                    candidate, rejected = self._select_release_candidate(runs)
                if candidate is None:
                    if self._matching_release_runs(runs):
                        details = rejected[:5] or ["没有完整打包运行"]
                        raise Failure(
                            "release.yml 现有同 SHA 运行均不是完整正确的打包运行，"
                            "拒绝取件/不自动重触发：" + "；".join(details),
                            phase="build_cloud",
                        )
                    if state_rr.get("trigger_attempted"):
                        raise WaitingTimeout(
                            "build_cloud",
                            "此前已触发 release.yml 但未发现对应运行；不会重复触发，稍后重跑续接",
                        )
                    self._trigger_release_workflow(runs)
                    known = set(state_rr.get("known_run_ids") or [])
                    deadline = time.time() + opts.run_discovery_timeout
                    while candidate is None:
                        remaining = deadline - time.time()
                        if remaining <= 0:
                            break
                        time.sleep(min(opts.poll_interval, remaining))
                        runs = self._workspace_runs("release.yml", self.sha)
                        new_runs = [
                            item
                            for item in runs
                            if isinstance(item.get("id"), int)
                            and not isinstance(item.get("id"), bool)
                            and item["id"] not in known
                        ]
                        candidate, rejected = self._select_release_candidate(new_runs)
                    if candidate is None:
                        raise WaitingTimeout(
                            "build_cloud",
                            "已触发 release.yml 但尚未发现完整打包运行；不会重复触发，稍后重跑续接",
                        )
            run = candidate["run"]
            self._bind_release_run(run)

        assert run is not None
        while True:
            run_id = self._run_id(run)
            self._verify_release_run_identity(run)
            deadline = time.time() + opts.release_timeout
            print(f"  等待云端 release.yml 运行 #{run_id} 完成（超时 {opts.release_timeout:g}s）...")
            while run.get("status") != "completed":
                remaining = deadline - time.time()
                if remaining <= 0:
                    self._save()
                    raise WaitingTimeout(
                        "build_cloud",
                        f"等待 release.yml 运行 #{run_id} 完成超时（status={run.get('status')}）；"
                        "已绑定 run，不会重复触发，稍后重跑续等",
                    )
                time.sleep(min(opts.poll_interval, remaining))
                run = self._get_run(run_id)
                self._verify_release_run_identity(run)
            if run.get("conclusion") != "success":
                state_rr["conclusion"] = run.get("conclusion")
                self._save()
                raise Failure(
                    f"release.yml 运行 #{run_id} 未成功（conclusion={run.get('conclusion')}）；"
                    "不取回半成品/旧产物，请修复后重跑",
                    phase="build_cloud",
                )

            jobs = self._get_jobs(run_id)
            kind, detail = self._assess_release_jobs(run, jobs)
            if kind == "verify_only":
                # 条件已决：确认仅验真后排除该运行，按规则回落到其它可用打包运行（不自动重派）。
                runs = self._workspace_runs("release.yml", self.sha)
                candidate, rejected = self._select_release_candidate(
                    runs, exclude_ids={run_id}
                )
                if candidate is None:
                    extra = (
                        "；更新的运行均不可用（" + "；".join(rejected[:3]) + "）"
                        if rejected
                        else ""
                    )
                    raise Failure(
                        f"release.yml 运行 #{run_id} 仅执行发布后线上验真，"
                        f"且没有其它完整正确的打包运行{extra}；拒绝取件/不自动重触发",
                        phase="build_cloud",
                    )
                new_run = candidate["run"]
                new_id = self._run_id(new_run)
                self._bind_release_run(new_run)
                print(
                    f"  ! 运行 #{run_id} 已确认仅执行发布后线上验真，"
                    f"排除并改用同仓同 SHA 打包运行 #{new_id}"
                )
                run = new_run
                continue
            if kind != "packaging_ready":
                raise Failure(
                    f"release.yml 运行 #{run_id} 不是完整正确的打包运行（{detail}），拒绝取件",
                    phase="build_cloud",
                )
            break
        extension_built = self._extension_built_in_jobs(jobs)
        if self.state.get("require_extension") and not extension_built:
            raise Failure(
                "已要求扩展发布（--require-extension），但 release.yml 未成功构建/上传 "
                "release-extension",
                phase="build_cloud",
            )
        self.state["require_extension"] = bool(
            opts.require_extension or self.state.get("require_extension") or extension_built
        )
        existing_artifacts = self._valid_cloud_artifact_run_ids()
        for key, artifact_run_id in existing_artifacts.items():
            if artifact_run_id != run_id:
                raise Failure(
                    f"云端 {key} 产物来自运行 #{artifact_run_id}，本次绑定 #{run_id}，"
                    "拒绝跨运行拼包",
                    phase="build_cloud",
                )
        state_rr.update(
            {
                "run_id": run_id,
                "head_sha": run.get("head_sha"),
                "head_branch": run.get("head_branch"),
                "ref": run.get("ref"),
                "event": run.get("event"),
                "conclusion": run.get("conclusion"),
                "extension_built": extension_built,
                "extension_required": bool(self.state["require_extension"]),
            }
        )
        self._save()
        self._download_cloud_artifact("linux", "release-linux", run_id)
        if self.state.get("require_extension"):
            self._download_cloud_artifact("extension", "release-extension", run_id)
        state_rr["completed"] = True
        self._record(
            "cloud_artifacts_ready",
            f"run #{run_id} extension={'yes' if extension_built else 'no'}",
        )
        self._save()

    def phase_build_parallel(self) -> None:
        self._set_phase("build")
        self.verify_workspace_matches_target("并行构建/取件前")
        if (
            not self.state["publish"].get("released")
            and self.state["release_run"].get("run_id")
        ):
            self._recheck_bound_release_run("并行构建/取件前")
        local_tasks: list[str] = []
        if not self._platform_done_valid("macos"):
            local_tasks.append("macos")
        else:
            print("  ✓ macOS 产物已有有效本地副本，跳过重复打包")
        if not self._platform_done_valid("windows"):
            local_tasks.append("windows")
        else:
            print("  ✓ Windows 产物已有有效本地副本，跳过重复打包")
        need_cloud = not self._cloud_artifacts_ready()
        if not local_tasks and not need_cloud:
            print("  ✓ 三端产物均已就绪，跳过重复构建/取件")
            return

        errors: list[tuple[str, Exception]] = []
        for key in local_tasks:
            self._record("build_start", key)
        with concurrent.futures.ThreadPoolExecutor(max_workers=2) as executor:
            futures = {
                executor.submit(self._build_platform_task, key): key
                for key in local_tasks
            }
            if need_cloud:
                try:
                    self._cloud_task()
                except (Failure, WaitingTimeout) as exc:
                    errors.append(("cloud", exc))
            for future, key in futures.items():
                try:
                    info = future.result()
                except (Failure, WaitingTimeout) as exc:
                    errors.append((key, exc))
                else:
                    self._record_platform_done(key, info)
        if errors:
            for key, exc in errors:
                print(f"✗ 构建/取件失败（{key}）：{exc}", file=sys.stderr)
            failures = [exc for _key, exc in errors if isinstance(exc, Failure)]
            if failures:
                raise failures[0]
            raise errors[0][1]  # type: ignore[misc]

    # ------------------------------------------------------------ 合并

    def _merge_valid(self) -> bool:
        info = self.state["merge"]
        if not info.get("done"):
            return False
        if info.get("dist") != str(self.opts.dist_dir):
            return False
        if not self.opts.dist_dir.is_dir():
            return False
        errors, _notes = release_verify.verify_dist(
            self.opts.dist_dir,
            self.opts.tag,
            ["windows", "macos", "linux"],
            partial=False,
            require_extension=bool(self.state.get("require_extension")),
            host=None,
        )
        if errors:
            return False
        checksum = self.opts.dist_dir / CHECKSUM_FILE
        if not checksum.is_file():
            return False
        return info.get("checksums_sha256") == release_verify.sha256_file(checksum)

    def phase_merge(self) -> None:
        self._set_phase("merge")
        self.verify_workspace_matches_target("合并产物前")
        if self._merge_valid():
            print("  ✓ 合并产物已校验且校验和一致，跳过重复合并")
            return
        opts = self.opts
        exchange = opts.exchange_dir / opts.tag
        expected_linux_sha = self.state.get("candidate", {}).get("linux_sha256")
        if not isinstance(expected_linux_sha, str) or not expected_linux_sha:
            raise Failure(
                "缺少候选 manifest 记录的 Linux 原包 SHA-256，拒绝合并/发布（禁止重编绕道）",
                phase="merge",
            )
        cmd = [
            self.py,
            "scripts/release_merge.py",
            "--tag",
            opts.tag,
            "--source",
            f"windows={exchange / 'windows'}",
            "--source",
            f"macos={exchange / 'macos'}",
            "--source",
            f"linux={exchange / 'linux'}",
            "--expect-linux-sha256",
            expected_linux_sha,
        ]
        if self.state.get("require_extension"):
            cmd += ["--source", f"extension={exchange / 'extension'}", "--require-extension"]
        cmd += ["--out", str(opts.dist_dir), "--notes-file", str(opts.notes_file)]
        print("\n▶ 合并三端产物并校验（release_merge）")
        result = self._run(cmd, timeout=600)
        if result.timed_out:
            raise WaitingTimeout("merge", "release_merge 超时")
        if result.returncode != 0:
            _print_result("三端产物合并校验失败", result, stream=sys.stderr)
            raise Failure("三端产物合并校验失败（未进入发布）", phase="merge")
        if result.stdout:
            print(result.stdout, end="" if result.stdout.endswith("\n") else "\n")
        checksum = opts.dist_dir / CHECKSUM_FILE
        if not checksum.is_file():
            raise Failure(f"合并后缺少 {checksum}", phase="merge")
        self.state["merge"] = {
            "done": True,
            "dist": str(opts.dist_dir),
            "checksums_sha256": release_verify.sha256_file(checksum),
            "at": _now_iso(),
        }
        self._record("merged", str(opts.dist_dir))
        self._save()
        print(f"  ✓ 合并完成：{opts.dist_dir}")

    # ------------------------------------------------------------ 草稿 / 公开

    def _release_publish_command(self) -> list[str]:
        cmd = [
            self.py,
            "scripts/release_publish.py",
            "--tag",
            self.opts.tag,
            "--dist",
            str(self.opts.dist_dir),
            "--notes-file",
            str(self.opts.notes_file),
        ]
        if self.state.get("require_extension"):
            cmd.append("--require-extension")
        return cmd

    def _reconcile_published(self) -> bool:
        """断点/中断恢复：若远端已公开且资产/校验和与本地一致，视为已发布。"""
        view = self._run(
            ["gh", "release", "view", self.opts.tag, "--json", "isDraft,assets"], timeout=120
        )
        if view.returncode != 0:
            return False
        try:
            payload = json.loads(view.stdout)
        except json.JSONDecodeError:
            return False
        if not isinstance(payload, dict) or payload.get("isDraft") is True:
            return False
        if payload.get("isDraft") is not False:
            return False
        remote_assets = payload.get("assets")
        if not isinstance(remote_assets, list):
            raise Failure("解析已公开 Release 资产清单失败", phase="publish")
        remote_sizes: dict[str, int] = {}
        for item in remote_assets:
            if not isinstance(item, dict) or not isinstance(item.get("name"), str):
                raise Failure("解析已公开 Release 资产条目失败", phase="publish")
            size = item.get("size")
            if not isinstance(size, int) or isinstance(size, bool):
                raise Failure("解析已公开 Release 资产字节数失败", phase="publish")
            remote_sizes[item["name"]] = size
        local_files = {
            entry.name: entry
            for entry in sorted(self.opts.dist_dir.iterdir(), key=lambda item: item.name)
            if entry.is_file()
        }
        if sorted(remote_sizes) != sorted(local_files):
            raise Failure(
                "远端已公开 Release 资产清单与本地不一致，拒绝覆盖/继续；请人工核对",
                phase="publish",
            )
        for name, path in local_files.items():
            if path.stat().st_size != remote_sizes[name]:
                raise Failure(
                    f"远端已公开 Release 资产 {name} 字节数与本地不一致，拒绝继续",
                    phase="publish",
                )
        with tempfile.TemporaryDirectory(prefix="fullfold-orch-checksum-") as tmp:
            download = self._run(
                [
                    "gh",
                    "release",
                    "download",
                    self.opts.tag,
                    "--pattern",
                    CHECKSUM_FILE,
                    "--dir",
                    tmp,
                    "--clobber",
                ],
                timeout=120,
            )
            if download.returncode != 0:
                return False
            downloaded = Path(tmp) / CHECKSUM_FILE
            if not downloaded.is_file():
                return False
            if downloaded.read_bytes() != local_files[CHECKSUM_FILE].read_bytes():
                raise Failure(
                    f"远端已公开 Release 的 {CHECKSUM_FILE} 与本地不一致，拒绝继续",
                    phase="publish",
                )
        return True

    def phase_publish(self) -> bool:
        """返回 True 表示停在已核对的草稿阶段；False 表示 Release 已公开。"""
        opts = self.opts
        self._set_phase("publish")
        if self.state["publish"].get("released"):
            print("  ✓ Release 已公开（状态命中，跳过重复上传/公开）")
            return False
        self._verify_candidate_still_valid("草稿/公开前")
        if self.state["draft"].get("verified") and not opts.publish:
            print("  ✓ 草稿已核对（状态命中），等待显式 --publish 授权公开；未重复上传")
            return True
        if not self.state["publish"].get("released") and self.state["release_run"].get("run_id"):
            self._recheck_bound_release_run("公开发布前")
        if opts.publish:
            self.verify_workspace_matches_target("公开发布前")
            print("\n▶ 公开 Release（release_publish，草稿核对通过后才公开；线上验真延后）")
            result = self._run(
                [*self._release_publish_command(), "--defer-online-verify"],
                timeout=opts.publish_timeout,
            )
            if result.timed_out:
                raise WaitingTimeout("publish", "release_publish 超时")
            if result.returncode != 0:
                _print_result("release_publish 公开流程失败", result, stream=sys.stderr)
                if self._reconcile_published():
                    print(
                        "  ! release_publish 返回非零，但远端已公开且资产/校验和与本地一致；"
                        "按已发布续接（不重复公开）"
                    )
                    self.state["draft"]["verified"] = True
                    self.state["draft"]["at"] = self.state["draft"].get("at") or _now_iso()
                    self.state["publish"]["released"] = True
                    self.state["publish"]["at"] = _now_iso()
                    self.state["publish"]["reconciled"] = True
                    self._record("publish_reconciled", self.opts.tag)
                    self._save()
                    return False
                raise Failure(
                    "Release 草稿上传/核对/公开失败（未确认公开）；详见上方输出",
                    phase="publish",
                )
            if result.stdout:
                print(result.stdout, end="" if result.stdout.endswith("\n") else "\n")
            self.state["draft"]["verified"] = True
            self.state["draft"]["at"] = self.state["draft"].get("at") or _now_iso()
            self.state["publish"]["released"] = True
            self.state["publish"]["at"] = _now_iso()
            self._record("published", self.opts.tag)
            self._save()
            print(f"  ✓ Release {opts.tag} 已公开（明确 --publish 授权）")
            return False

        self.verify_workspace_matches_target("草稿上传前")
        print("\n▶ 草稿上传与远端核对（release_publish --draft-only，不公开）")
        result = self._run(
            [*self._release_publish_command(), "--draft-only"],
            timeout=opts.publish_timeout,
        )
        if result.timed_out:
            raise WaitingTimeout("draft", "release_publish --draft-only 超时")
        if result.returncode != 0:
            _print_result("草稿上传/核对失败", result, stream=sys.stderr)
            raise Failure("草稿上传或远端核对失败（未公开）", phase="draft")
        if result.stdout:
            print(result.stdout, end="" if result.stdout.endswith("\n") else "\n")
        self.state["draft"]["verified"] = True
        self.state["draft"]["at"] = _now_iso()
        self.state["merge"]["dist"] = str(opts.dist_dir)
        self._record("draft_verified", self.opts.tag)
        self._save()
        print(
            f"  ✓ 草稿 {opts.tag} 已核对（未公开）。确认后使用同一条命令追加 --publish 才会公开。"
        )
        return True

    # ------------------------------------------------------------ 发布后收尾

    def _http_fetch(self, url: str, *, method: str = "GET") -> dict:
        headers = {"User-Agent": "Fullfold-ReleaseOrchestrator/1.0"}
        request = urllib.request.Request(url, method=method, headers=headers)
        try:
            with urllib.request.urlopen(request, timeout=self.opts.http_timeout) as response:
                body = response.read(4 << 20)
                return {
                    "status": getattr(response, "status", response.getcode()),
                    "headers": {key.lower(): value for key, value in response.headers.items()},
                    "body": body,
                }
        except urllib.error.HTTPError as exc:
            return {
                "status": exc.code,
                "headers": {key.lower(): value for key, value in (exc.headers or {}).items()},
                "body": b"",
                "error": str(exc),
            }
        except (urllib.error.URLError, OSError, TimeoutError) as exc:
            return {"status": 0, "headers": {}, "body": b"", "error": str(exc)}

    def _latest_url(self) -> str:
        return self.opts.latest_url or release_online_verify.DEFAULT_LATEST_URL

    def _relay_errors(self) -> list[str]:
        errors, _detail = release_online_verify.verify_latest_relay(
            self._latest_url(),
            self.opts.tag,
            self._http_fetch,
            require_extension=bool(self.state.get("require_extension")),
        )
        return errors

    def _refresh_latest(self) -> None:
        opts = self.opts
        errors = self._relay_errors()
        if not errors:
            self.state["latest"] = {
                "checked": True,
                "refreshed": False,
                "status": "already_fresh",
                "at": _now_iso(),
            }
            self._record("latest_already_fresh", self._latest_url())
            self._save()
            print("  ✓ 更新中转 latest.json 已是目标版本且非 STALE")
            return
        token = os.environ.get(opts.stats_token_env, "").strip()
        if not token:
            raise Failure(
                "更新中转 latest.json 尚未刷新到目标版本/仍为 STALE，且环境变量 "
                f"{opts.stats_token_env} 未设置；设置 Worker STATS_READ_TOKEN 后重跑即可续接"
                "（不会重复发布）",
                phase="latest",
            )
        release_endpoint = f"repos/{{owner}}/{{repo}}/releases/tags/{opts.tag}"
        data_result = self._run(["gh", "api", release_endpoint], timeout=120)
        if data_result.returncode != 0:
            detail = (data_result.stderr or data_result.stdout).strip()
            raise Failure(f"查询 GitHub Release 载荷失败：{detail}", phase="latest")
        try:
            release_payload = json.loads(data_result.stdout)
        except json.JSONDecodeError as exc:
            raise Failure(f"无法解析 GitHub Release 载荷：{exc}", phase="latest")
        if not isinstance(release_payload, dict) or release_payload.get("tag_name") != opts.tag:
            raise Failure(
                f"GitHub Release 载荷 tag_name={release_payload.get('tag_name') if isinstance(release_payload, dict) else None!r} "
                f"与目标 {opts.tag} 不一致，拒绝刷新更新中转",
                phase="latest",
            )
        assets = release_payload.get("assets")
        if not isinstance(assets, list):
            raise Failure("GitHub Release 载荷缺少 assets 数组", phase="latest")
        filtered_assets = []
        for item in assets:
            if not isinstance(item, dict) or not isinstance(item.get("name"), str):
                continue
            filtered_assets.append(
                {
                    "name": item["name"],
                    "browser_download_url": item.get("browser_download_url"),
                    "size": item.get("size"),
                }
            )
        expected_names = [
            name
            for group in release_verify.expected_asset_names(opts.tag).values()
            for name in group
        ] + [CHECKSUM_FILE]
        if self.state.get("require_extension"):
            expected_names.append(release_verify.extension_asset_name(opts.tag))
        present = {item["name"] for item in filtered_assets}
        missing = [name for name in expected_names if name not in present]
        if missing:
            raise Failure(
                f"GitHub Release 载荷缺少资产 {', '.join(missing)}，拒绝刷新更新中转",
                phase="latest",
            )
        payload = {
            "tag_name": release_payload.get("tag_name"),
            "html_url": release_payload.get("html_url"),
            "body": release_payload.get("body"),
            "published_at": release_payload.get("published_at"),
            "assets": filtered_assets,
        }
        request = urllib.request.Request(
            self._latest_url(),
            data=json.dumps(payload, ensure_ascii=False).encode("utf-8"),
            method="PUT",
            headers={
                "User-Agent": "Fullfold-ReleaseOrchestrator/1.0",
                "Authorization": f"Bearer {token}",
                "Content-Type": "application/json",
            },
        )
        try:
            with urllib.request.urlopen(request, timeout=opts.http_timeout) as response:
                status = getattr(response, "status", response.getcode())
                body = response.read()
        except urllib.error.HTTPError as exc:
            raise Failure(
                f"刷新更新中转 PUT 失败：HTTP {exc.code}（Token 来自环境变量 {opts.stats_token_env}，未记录）",
                phase="latest",
            )
        except (urllib.error.URLError, OSError, TimeoutError) as exc:
            raise Failure(f"刷新更新中转 PUT 网络失败：{exc}", phase="latest")
        if status < 200 or status >= 300:
            raise Failure(f"刷新更新中转 PUT 返回 HTTP {status}", phase="latest")
        verify_errors = self._relay_errors()
        if verify_errors:
            raise Failure(
                "已 PUT 更新中转但仍未通过核对：" + "；".join(verify_errors),
                phase="latest",
            )
        self.state["latest"] = {
            "checked": True,
            "refreshed": True,
            "status": "put_ok",
            "at": _now_iso(),
        }
        self._record("latest_refreshed", self._latest_url())
        self._save()
        print(f"  ✓ 已刷新更新中转 latest.json（HTTP {status}，响应 {len(body)} 字节）")

    def _website_confirm_url(self) -> str:
        raw = self.opts.website_url
        if raw is None:
            return release_online_verify.DEFAULT_WEBSITE_URL
        return raw.strip()

    def _website_live_errors(self) -> list[str]:
        url = self._website_confirm_url()
        if not url:
            return []
        fetched = self._http_fetch(url)
        status = int(fetched.get("status", 0) or 0)
        if status != 200:
            detail = str(fetched.get("error") or "").strip()
            suffix = f"（{detail}）" if detail else ""
            return [f"线上官网 {url} 返回 HTTP {status}（期望 200）{suffix}"]
        body = fetched.get("body") or b""
        if not body:
            return [f"线上官网 {url} 返回空页面"]
        html = body.decode("utf-8", errors="replace") if isinstance(body, bytes) else str(body)
        return [
            f"线上官网 {url}：{problem}"
            for problem in release_online_verify.check_website_sync(html, self.opts.tag)
        ]

    def _confirm_website_online(self) -> None:
        """部署命令成功 != 线上已切版：有限复查线上官网，超时则不标确认/完成。"""
        timeout = max(0.0, self.opts.website_confirm_timeout)
        deadline = time.time() + timeout
        attempts = 0
        last_errors: list[str] = []
        while True:
            attempts += 1
            last_errors = self._website_live_errors()
            if not last_errors:
                self.state["website"].update(
                    {
                        "confirmed": True,
                        "confirmed_at": _now_iso(),
                        "confirm_attempts": attempts,
                    }
                )
                self.state["website"].pop("last_confirm_errors", None)
                self._record("website_confirmed", f"attempts={attempts}")
                self._save()
                print(f"  ✓ 线上官网已确认切换到 {self.opts.tag}（复查 {attempts} 次）")
                return
            self.state["website"]["confirmed"] = False
            self.state["website"]["last_confirm_errors"] = last_errors[:5]
            self._save()
            remaining = deadline - time.time()
            if remaining <= 0:
                raise WaitingTimeout(
                    "website",
                    f"官网部署命令已完成，但线上官网在 {timeout:g}s 内未确认切换到 "
                    f"{self.opts.tag}（{'；'.join(last_errors[:3])}）；不会标记完成，"
                    "稍后重跑会重新部署并确认",
                )
            time.sleep(min(self.opts.poll_interval, remaining))

    def _export_website_snapshot(self, temp_root: Path) -> Path:
        """从候选精确提交导出仅跟踪文件，避免夹带工作区未跟踪/忽略文件。"""
        archive = temp_root / "website.tar"
        result = self._git(
            "archive", "--format=tar", "-o", str(archive), self.sha, "website"
        )
        if result.returncode != 0:
            detail = (result.stderr or result.stdout).strip()
            raise Failure(
                f"无法从候选提交 {self.sha[:12]} 导出官网跟踪文件：{detail}",
                phase="website",
            )
        snapshot = temp_root / "snapshot"
        snapshot.mkdir(parents=True, exist_ok=True)
        try:
            with tarfile.open(archive, "r:") as archive_file:
                members = archive_file.getmembers()
                for member in members:
                    member_path = Path(member.name)
                    if member_path.is_absolute() or ".." in member_path.parts:
                        raise Failure(
                            f"官网导出归档含非法路径：{member.name!r}", phase="website"
                        )
                    if not (member.isfile() or member.isdir()):
                        raise Failure(
                            f"官网导出归档含不支持的条目类型：{member.name!r}",
                            phase="website",
                        )
                archive_file.extractall(snapshot, members=members)
        except tarfile.TarError as exc:
            raise Failure(f"无法解包官网候选快照：{exc}", phase="website")
        site = snapshot / "website"
        if not (site / "index.html").is_file():
            raise Failure("候选提交缺少 website/index.html，拒绝部署空官网", phase="website")
        return site

    def phase_post_publish(self) -> None:
        opts = self.opts
        self._set_phase("website")
        self.verify_workspace_matches_target("发布后收尾/官网部署前")
        confirmed = bool(self.state["website"].get("confirmed"))
        if confirmed:
            live_errors = self._website_live_errors()
            if live_errors:
                print(
                    "  ! 线上官网与已确认状态不一致，重新部署修复："
                    + "；".join(live_errors[:2])
                )
                self.state["website"]["confirmed"] = False
                self.state["website"]["last_confirm_errors"] = live_errors[:5]
                self._record("website_confirmation_lost", "；".join(live_errors[:3]))
                self._save()
                confirmed = False
            else:
                print("  ✓ 官网已确认目标版本（状态命中，跳过重复部署）")
        if not confirmed:
            print(
                f"\n▶ 部署官网（Cloudflare Pages 项目 {opts.pages_project}，"
                f"分支 {opts.pages_branch}；仅导出候选提交跟踪文件）"
            )
            self.state["website"]["deploy_attempts"] = (
                int(self.state["website"].get("deploy_attempts") or 0) + 1
            )
            try:
                with tempfile.TemporaryDirectory(
                    prefix="fullfold-orchestrator-website-"
                ) as tmp:
                    deploy_dir = self._export_website_snapshot(Path(tmp))
                    deploy_cmd = [
                        "npx",
                        "wrangler",
                        "pages",
                        "deploy",
                        str(deploy_dir),
                        "--project-name",
                        opts.pages_project,
                        "--branch",
                        opts.pages_branch,
                    ]
                    result = self._run(deploy_cmd, timeout=900)
                    if result.timed_out:
                        raise WaitingTimeout("website", "官网部署超时")
                    if result.returncode != 0:
                        _print_result("官网部署失败", result, stream=sys.stderr)
                        self.state["website"].update(
                            {"deployed": False, "confirmed": False}
                        )
                        self._save()
                        raise Failure("官网部署失败（未完成发布收尾）", phase="website")
                    if result.stdout:
                        print(
                            result.stdout,
                            end="" if result.stdout.endswith("\n") else "\n",
                        )
            except (Failure, WaitingTimeout):
                self.state["website"]["confirmed"] = False
                self._save()
                raise
            # 命令成功只代表已提交部署；线上确认单独进行。
            self.state["website"].update(
                {
                    "deployed": True,
                    "confirmed": False,
                    "at": _now_iso(),
                    "project": opts.pages_project,
                    "branch": opts.pages_branch,
                    "source_commit": self.sha,
                }
            )
            self.state["website"].pop("last_confirm_errors", None)
            self._record(
                "website_deployed",
                f"{opts.pages_project}/{opts.pages_branch} source={self.sha[:12]}",
            )
            self._save()
            print("  ✓ 官网部署命令成功（等待线上确认）")
            self._confirm_website_online()

        self._set_phase("latest")
        self._refresh_latest()

        self._set_phase("online_verify")
        if self.state["online_verify"].get("passed"):
            print("  ✓ 线上验真已通过（状态命中，跳过重复验真）")
            return
        cmd = [
            self.py,
            "scripts/release_online_verify.py",
            "--tag",
            opts.tag,
            "--online",
            "--website",
            "website/index.html",
            "--check-repo-sync",
        ]
        if self.state.get("require_extension"):
            cmd.append("--require-extension")
        if opts.website_url is not None:
            cmd += ["--website-url", opts.website_url]
        if opts.latest_url is not None:
            cmd += ["--latest-url", opts.latest_url]
        if opts.release_base is not None:
            cmd += ["--release-base", opts.release_base]
        print("\n▶ 发布后线上验真（release_online_verify --online --check-repo-sync）")
        result = self._run(cmd, timeout=opts.online_timeout)
        if result.timed_out:
            raise WaitingTimeout("online_verify", "发布后线上验真超时；稍后重跑可续验")
        if result.stdout:
            print(result.stdout, end="" if result.stdout.endswith("\n") else "\n")
        if result.stderr:
            print(result.stderr, end="" if result.stderr.endswith("\n") else "\n", file=sys.stderr)
        if result.returncode != 0:
            raise Failure(
                "发布后线上验真失败（官网/更新中转/资产/校验和/README 未同步）；"
                "修复后重跑同一命令只复验，不会重复发布",
                phase="online_verify",
            )
        self.state["online_verify"] = {"passed": True, "at": _now_iso()}
        self._record("online_verified", opts.tag)
        self._save()
        print("  ✓ 线上验真通过")

    # ------------------------------------------------------------ 主流程

    def run(self, *, existing_state: dict | None) -> int:
        opts = self.opts
        if not opts.execute:
            self.print_plan(self.sha, existing_state)
            return 0

        self.state = existing_state or _default_state(opts.tag, self.sha)
        if opts.require_extension:
            self.state["require_extension"] = True
        if self.state.get("status") == "complete":
            print(f"✅ {opts.tag} 发布已完成（状态命中，未重复执行任何写入）")
            print(f"   状态文件：{self.state_path}")
            return 0
        if self.state.get("status") == "draft_ready" and not opts.publish:
            print(f"✅ {opts.tag} 草稿已核对，等待显式 --publish 授权公开（未重复上传）")
            print(f"   状态文件：{self.state_path}")
            return 0
        if self.state.get("publish", {}).get("released") and not opts.publish:
            print(
                f"ℹ {opts.tag} Release 已公开；追加 --publish 才会继续官网/更新中转/线上验真收尾"
            )
            return 0

        self._record("run_start", "execute" + ("+publish" if opts.publish else ""))
        self._save()
        try:
            if not self.state["publish"].get("released"):
                self.preflight()
                self.phase_ci()
                self.phase_tag()
                self.phase_build_parallel()
                self.phase_merge()
                stopped_at_draft = self.phase_publish()
                if stopped_at_draft:
                    self.state["status"] = "draft_ready"
                    self.state["phase"] = "draft_ready"
                    self._save()
                    print(
                        "\nℹ 已停在草稿核对阶段；确认后重跑同一条命令追加 --publish 才会公开。"
                    )
                    return 0
            if not opts.publish:
                return 0
            self.phase_post_publish()
            self.state["status"] = "complete"
            self.state["phase"] = "complete"
            self.state["completed_at"] = _now_iso()
            self._record("complete", opts.tag)
            self._save()
            print(f"\n✅ {opts.tag}（{self.sha[:12]}）发布全流程完成并通过线上验真。")
            return 0
        except WaitingTimeout as exc:
            self.state["status"] = "waiting"
            self.state["phase"] = exc.phase
            self._record("waiting_timeout", str(exc))
            self._write_notice("timeout", str(exc))
            return 3
        except Failure as exc:
            if exc.phase:
                self.state["phase"] = exc.phase
            self.state["status"] = "failed"
            self._record("failed", str(exc))
            self._write_notice("failure", str(exc))
            return exc.code


# ---------------------------------------------------------------------------
# CLI
# ---------------------------------------------------------------------------


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description="Fullfold 一次授权、可续跑的本机发布编排（默认只演练，不写远端）"
    )
    parser.add_argument("--tag", required=True, help="发布 tag（vX.Y.Z，须与候选提交 Cargo.toml 版本一致）")
    parser.add_argument("--commit", default="HEAD", help="候选提交（默认 HEAD）")
    parser.add_argument("--notes-file", help="GitHub Release 发版说明 Markdown 文件（--execute 必填）")
    parser.add_argument(
        "--root",
        help="仓库检出根目录（默认脚本所在仓库；仅在隔离测试/备用检出自定义）",
    )
    parser.add_argument("--work-dir", help="状态/通知/默认交换目录（默认 <root>/dist/.release-orchestrator）")
    parser.add_argument(
        "--exchange-dir",
        help="平台交换目录根（默认 <work-dir>/exchange，其下按 <tag>/<platform> 分目录）",
    )
    parser.add_argument("--dist-dir", help="合并后的完整产物目录（默认 <root>/dist/<tag>）")
    parser.add_argument(
        "--main-branch", default="main", help="主线分支名（默认 main；只做普通快进，禁止 force）"
    )
    parser.add_argument("--ci-ref", help="触发 ci.yml 候选检查时使用的远端分支引用（默认自动找指向候选 SHA 的分支）")
    parser.add_argument("--mac-ssh", help="macOS 打包机 SSH 目标（user@host 或 ssh config 别名）")
    parser.add_argument("--mac-dir", help="macOS 打包机仓库目录（使用 --mac-ssh 时必填）")
    parser.add_argument("--mac-ssh-config", help="macOS 打包机 SSH 配置文件（传给 ssh/scp -F）")
    parser.add_argument("--windows-ssh", help="Windows 打包机 SSH 目标（user@host 或 ssh config 别名）")
    parser.add_argument("--windows-dir", help="Windows 打包机仓库目录（使用 --windows-ssh 时必填）")
    parser.add_argument("--windows-ssh-config", help="Windows 打包机 SSH 配置文件（传给 ssh/scp -F）")
    parser.add_argument("--require-extension", action="store_true", help="要求包含扩展离线 zip")
    parser.add_argument("--pages-project", default="fullfold", help="Cloudflare Pages 项目名（默认 fullfold）")
    parser.add_argument("--pages-branch", default="main", help="Cloudflare Pages 分支（默认 main）")
    parser.add_argument(
        "--website-url", help="线上官网地址覆盖（默认沿用 release_online_verify.py 默认值）"
    )
    parser.add_argument(
        "--latest-url", help="更新中转 latest.json 地址覆盖（默认沿用 release_online_verify.py 默认值）"
    )
    parser.add_argument(
        "--release-base", help="Release 资产下载模板覆盖（默认沿用 release_online_verify.py 默认值）"
    )
    parser.add_argument(
        "--stats-token-env",
        default="FULLFOLD_STATS_TOKEN",
        help="读取 Worker STATS_READ_TOKEN 的环境变量名（默认 FULLFOLD_STATS_TOKEN；绝不写入状态/日志）",
    )
    parser.add_argument("--ci-timeout", type=float, default=7200.0, help="等待 CI 候选运行超时秒数")
    parser.add_argument(
        "--main-quick-timeout",
        type=float,
        default=1500.0,
        help="快进 main 后等待本次 main push 的 ci.yml 快检发现并成功的限时秒数（默认 1500）",
    )
    parser.add_argument("--build-timeout", type=float, default=7200.0, help="单端本机/远端打包超时秒数")
    parser.add_argument("--release-timeout", type=float, default=7200.0, help="等待云端 release.yml 运行超时秒数")
    parser.add_argument("--download-timeout", type=float, default=1800.0, help="下载单个 artifact 超时秒数")
    parser.add_argument("--publish-timeout", type=float, default=1800.0, help="release_publish 单步超时秒数")
    parser.add_argument(
        "--run-discovery-timeout",
        type=float,
        default=120.0,
        help="标签推送后/触发后等待 GitHub 出现对应 run 的发现超时秒数",
    )
    parser.add_argument("--online-timeout", type=float, default=300.0, help="线上验真超时秒数")
    parser.add_argument(
        "--website-confirm-timeout",
        type=float,
        default=60.0,
        help="官网部署命令成功后有限复查线上版本的秒数（默认 60）",
    )
    parser.add_argument("--poll-interval", type=float, default=20.0, help="等待 run 的轮询间隔秒数（仅本次进程内有界等待）")
    parser.add_argument("--http-timeout", type=float, default=30.0, help="更新中转 HTTP 请求超时秒数")
    parser.add_argument(
        "--execute",
        action="store_true",
        help="明确授权执行发布编排（写入远端/本地；默认不传则只演练）",
    )
    parser.add_argument(
        "--publish",
        action="store_true",
        help="明确授权公开 Release 并执行官网部署/更新中转刷新/线上验真（需同时 --execute）",
    )
    return parser


def _build_options(args: argparse.Namespace) -> Options:
    raw_root = Path(args.root).expanduser() if args.root else ROOT
    raw_root_abs = Path(os.path.abspath(str(raw_root)))
    root = raw_root.resolve()
    if not root.is_dir():
        raise Failure(f"--root 目录不存在：{root}", code=2)
    tag = release_verify.normalize_tag(args.tag)
    if tag is None:
        raise Failure(f"非法版本标签：{args.tag!r}（示例：v1.2.3）", code=2)
    if args.publish and not args.execute:
        raise Failure("--publish 需要同时传 --execute（默认只演练，不写远端）", code=2)
    tracked = _tracked_files(root)
    work_dir = _validate_output_dir(
        root,
        raw_root_abs,
        args.work_dir
        if args.work_dir is not None
        else root / "dist" / ".release-orchestrator",
        "--work-dir",
        tracked,
    )
    exchange_dir = _validate_output_dir(
        root,
        raw_root_abs,
        args.exchange_dir if args.exchange_dir is not None else work_dir / "exchange",
        "--exchange-dir",
        tracked,
    )
    dist_dir = _validate_output_dir(
        root,
        raw_root_abs,
        args.dist_dir if args.dist_dir is not None else root / "dist" / tag,
        "--dist-dir",
        tracked,
    )
    notes_file = None
    if args.notes_file:
        notes_file = _validate_notes_path(
            root,
            raw_root_abs,
            args.notes_file,
            "--notes-file",
            tracked,
        )
    if args.poll_interval <= 0:
        raise Failure("--poll-interval 必须大于 0", code=2)
    for name in ("ci_timeout", "main_quick_timeout", "build_timeout", "release_timeout", "download_timeout", "publish_timeout", "run_discovery_timeout", "online_timeout", "website_confirm_timeout", "http_timeout"):
        if getattr(args, name) < 0:
            raise Failure(f"--{name.replace('_', '-')} 不能为负", code=2)
    if args.mac_ssh and not args.mac_dir:
        raise Failure("使用 --mac-ssh 时必须同时提供 --mac-dir", code=2)
    if args.windows_ssh and not args.windows_dir:
        raise Failure("使用 --windows-ssh 时必须同时提供 --windows-dir", code=2)
    return Options(
        root=root,
        tag=tag,
        commit=args.commit,
        notes_file=notes_file,
        work_dir=work_dir,
        exchange_dir=exchange_dir,
        dist_dir=dist_dir,
        execute=bool(args.execute),
        publish=bool(args.publish),
        require_extension=bool(args.require_extension),
        main_branch=args.main_branch,
        ci_ref=args.ci_ref,
        mac_ssh=args.mac_ssh,
        mac_dir=args.mac_dir,
        mac_ssh_config=args.mac_ssh_config,
        windows_ssh=args.windows_ssh,
        windows_dir=args.windows_dir,
        windows_ssh_config=args.windows_ssh_config,
        pages_project=args.pages_project,
        pages_branch=args.pages_branch,
        website_url=args.website_url,
        latest_url=args.latest_url,
        release_base=args.release_base,
        stats_token_env=args.stats_token_env,
        ci_timeout=args.ci_timeout,
        main_quick_timeout=args.main_quick_timeout,
        build_timeout=args.build_timeout,
        release_timeout=args.release_timeout,
        download_timeout=args.download_timeout,
        publish_timeout=args.publish_timeout,
        run_discovery_timeout=args.run_discovery_timeout,
        online_timeout=args.online_timeout,
        website_confirm_timeout=args.website_confirm_timeout,
        poll_interval=args.poll_interval,
        http_timeout=args.http_timeout,
    )


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    try:
        opts = _build_options(args)
        orchestrator = Orchestrator(opts)
        sha = orchestrator.resolve_commit(opts.commit)
        version = orchestrator.workspace_version_at(sha)
        expected_tag = f"v{version}"
        if opts.tag != expected_tag:
            raise Failure(
                f"错版：标签 {opts.tag} 与提交 {sha[:12]} 的 Cargo.toml 版本 {expected_tag} 不一致"
            )
        local_tag = orchestrator.local_tag_commit(opts.tag)
        if local_tag and local_tag != sha:
            raise Failure(_tag_in_use_text(opts.tag, sha, local_tag))
        if opts.notes_file is None and opts.execute:
            raise Failure("--execute 需要同时提供 --notes-file", code=2)
        if opts.execute:
            existing = load_state(orchestrator.state_path, opts.tag, sha)
            if existing is not None:
                existing = _merge_defaults(existing, opts.tag, sha)
            # 远端标签冲突/顺序校验在 run() 的 preflight 中执行，确保失败也落盘通知与状态。
        else:
            existing = None
            if orchestrator.state_path.is_file():
                existing = load_state(orchestrator.state_path, opts.tag, sha)
            all_tags = set(orchestrator.local_tag_names())
            orchestrator._check_sequential_tag(
                opts.tag,
                sorted(all_tags),
                existing_same_sha=(local_tag == sha),
            )
        orchestrator.sha = sha
        return orchestrator.run(existing_state=existing)
    except Failure as exc:
        print(f"✗ {exc}", file=sys.stderr)
        return exc.code


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
