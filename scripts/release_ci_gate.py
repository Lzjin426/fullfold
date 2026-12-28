#!/usr/bin/env python3
"""Fullfold 发版前可信 CI 证据校验：确认待打标签提交已有同一次完整严格 CI 成功记录。

校验目标提交（默认 HEAD，可传 --commit）在 GitHub Actions 的 CI workflow
（`.github/workflows/ci.yml`）上，必须存在同仓库、同一 head_sha 的新可信记录：
  - 以最新一次 workflow_dispatch / schedule 运行的最新 attempt 为准；
  - 同一次运行的最新 attempt 必须同时包含且全部成功：
      * Full gates（`scripts/check.py --full --matrix-ci-safe`）；
      * 三端 Rust：`Rust (ubuntu-22.04)` / `Rust (windows-2022)` / `Rust (macos-15-intel)`；
      * 手动 ci.yml 严格 Windows 真机矩阵：`Real GUI Matrix Gate (Windows, strict, manual)`。
  - 兼容局部重试：重试失败 job 会生成新 attempt，未重跑 job 保留结果，统一以最新 attempt 为准。
以下情况一律拒绝（fail-closed）：
  - 标签与目标提交 Cargo.toml 的 workspace 版本不一致（错版）；
  - 不同仓库 / 不同 SHA / 错误 workflow path 的记录；
  - 同次运行缺少任一必需 job，或必需 job 被跳过、失败、取消、仍在运行；
  - 任何同仓库同 SHA 的 CI 运行仍在排队/进行中；
  - 最新一次相关运行未成功，或较新的失败运行（含 push quick）试图被旧成功掩盖；
  - 最新相关运行是 schedule / 未开启严格矩阵的手动运行（严格 Windows 被跳过）；
  - 只有 quick job 成功的 push/PR/手动记录；
  - GitHub API 失败或响应结构异常。

本脚本只读查询 GitHub API（`gh api` / `gh repo view`），不创建标签、不触发 workflow、
不修改仓库。它作为发版脚本 `scripts/release_publish.py` 与 release.yml 的 ci-evidence
门禁自动执行；失败时打印如何先在目标提交上补跑完整严格 CI。

用法：
  python3 scripts/release_ci_gate.py --tag vx.y.z
  python3 scripts/release_ci_gate.py --tag vx.y.z --commit <sha|ref>
  python3 scripts/release_ci_gate.py --tag vx.y.z --commit <sha> --repo owner/name
  python3 scripts/release_ci_gate.py --self-test

退出码：0 通过，1 校验失败，2 用法错误。
"""

from __future__ import annotations

import argparse
import contextlib
import io
import json
import os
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

CI_WORKFLOW_PATH = ".github/workflows/ci.yml"
RELEVANT_EVENTS = ("schedule", "workflow_dispatch")
REQUIRED_JOBS = (
    ("full-gates", "Full gates (check.py --full, CI-safe matrix)"),
    ("rust-ubuntu", "Rust (ubuntu-22.04)"),
    ("rust-windows", "Rust (windows-2022)"),
    ("rust-macos", "Rust (macos-15-intel)"),
    ("strict-windows-matrix", "Real GUI Matrix Gate (Windows, strict, manual)"),
)
REPO_RE = re.compile(r"^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$")
APPROVED_RUN_HINT = (
    "请先在同一仓库、同一提交上运行一次完整严格 CI（Full gates、三端 Rust 与严格 Windows 矩阵"
    "必须同属一次成功运行，局部失败可重试并等待最新 attempt 成功）："
)
RUN_HINT_CMD = "gh workflow run ci.yml --ref <包含目标提交的分支或标签> -f run_windows_strict_matrix=true"


class GateError(RuntimeError):
    pass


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


def run_git(args: list[str], root: Path) -> RunResult:
    return run_command(["git", *args], cwd=root)


def resolve_commit(commit: str, root: Path) -> str:
    result = run_git(["rev-parse", "--verify", f"{commit}^{{commit}}"], root)
    if result.returncode != 0:
        detail = (result.stderr or result.stdout).strip()
        raise GateError(f"无法解析目标提交 {commit!r}：{detail}")
    return result.stdout.strip()


def workspace_version_at(sha: str, root: Path) -> str:
    result = run_git(["show", f"{sha}:Cargo.toml"], root)
    if result.returncode != 0:
        raise GateError(f"无法读取提交 {sha[:12]} 的 Cargo.toml")
    match = release_verify.CARGO_VERSION_RE.search(result.stdout)
    if not match:
        raise GateError(f"提交 {sha[:12]} 的 Cargo.toml 找不到 workspace.package.version")
    return match.group(1)


def resolve_repo(
    repo: str | None = None,
    *,
    runner=run_command,
    root: Path = ROOT,
    env: dict[str, str] | None = None,
) -> str:
    """确定 owner/name：显式 --repo > GITHUB_REPOSITORY > gh repo view。"""
    candidate = (repo or "").strip()
    if not candidate:
        candidate = ((os.environ if env is None else env).get("GITHUB_REPOSITORY") or "").strip()
    if not candidate:
        result = runner(
            ["gh", "repo", "view", "--json", "nameWithOwner", "--jq", ".nameWithOwner"],
            cwd=root,
        )
        if result.returncode != 0:
            detail = (result.stderr or result.stdout).strip()
            raise GateError(f"无法确定当前 GitHub 仓库：{detail or 'gh repo view 失败'}")
        candidate = result.stdout.strip()
    if not REPO_RE.fullmatch(candidate):
        raise GateError(
            f"无法确定当前 GitHub 仓库（得到 {candidate!r}）；请传 --repo owner/name 或设置 GITHUB_REPOSITORY"
        )
    return candidate


def _jobs_endpoint(repo: str, run_id: int, attempt: int) -> str:
    return f"repos/{repo}/actions/runs/{run_id}/attempts/{attempt}/jobs?per_page=100"


def fetch_ci_runs(
    sha: str,
    *,
    repo: str,
    runner=run_command,
    root: Path = ROOT,
) -> list[dict]:
    """查询目标提交在 ci.yml 的运行及其最新 attempt 的 jobs（只保留同仓库记录）。"""
    endpoint = (
        f"repos/{repo}/actions/workflows/ci.yml/runs"
        f"?head_sha={sha}&per_page=100"
    )
    result = runner(["gh", "api", endpoint], cwd=root)
    if result.returncode != 0:
        detail = (result.stderr or result.stdout).strip()
        raise GateError(
            f"查询 GitHub Actions CI 运行失败：{detail or 'gh api 退出码 ' + str(result.returncode)}"
        )
    try:
        payload = json.loads(result.stdout)
    except json.JSONDecodeError as exc:
        raise GateError(f"无法解析 CI 运行列表 JSON：{exc}") from exc
    raw_runs = payload.get("workflow_runs") if isinstance(payload, dict) else None
    if not isinstance(raw_runs, list):
        raise GateError("CI 运行列表响应缺少 workflow_runs 数组")

    detailed: list[dict] = []
    for run in raw_runs:
        if not isinstance(run, dict):
            raise GateError("CI 运行列表包含非对象条目")
        # 防御性再核对 SHA 与仓库：错误提交 / 其它仓库记录不能混入。
        if run.get("head_sha") != sha:
            continue
        repository = run.get("repository")
        repo_name = repository.get("full_name") if isinstance(repository, dict) else None
        if repo_name != repo:
            continue
        run_id = run.get("id")
        if not isinstance(run_id, int) or isinstance(run_id, bool):
            raise GateError("CI 运行记录缺少整数 id")
        attempt = run.get("run_attempt")
        if not isinstance(attempt, int) or isinstance(attempt, bool) or attempt < 1:
            raise GateError(f"CI 运行 #{run_id} 缺少有效 run_attempt（得到 {attempt!r}）")
        path = run.get("path")
        if not isinstance(path, str) or not path:
            raise GateError(f"CI 运行 #{run_id} 缺少 workflow path")

        jobs_result = runner(["gh", "api", _jobs_endpoint(repo, run_id, attempt)], cwd=root)
        if jobs_result.returncode != 0:
            detail = (jobs_result.stderr or jobs_result.stdout).strip()
            raise GateError(f"查询 CI 运行 #{run_id} attempt {attempt} 的 jobs 失败：{detail}")
        try:
            jobs_payload = json.loads(jobs_result.stdout)
        except json.JSONDecodeError as exc:
            raise GateError(f"无法解析 CI 运行 #{run_id} 的 jobs JSON：{exc}") from exc
        raw_jobs = jobs_payload.get("jobs") if isinstance(jobs_payload, dict) else None
        if not isinstance(raw_jobs, list):
            raise GateError(f"CI 运行 #{run_id} 的 jobs 响应缺少 jobs 数组")
        jobs: list[dict] = []
        for job in raw_jobs:
            if not isinstance(job, dict):
                raise GateError(f"CI 运行 #{run_id} 的 jobs 包含非对象条目")
            job_sha = job.get("head_sha")
            if isinstance(job_sha, str) and job_sha != sha:
                raise GateError(
                    f"CI 运行 #{run_id} 的 job {job.get('name')!r} head_sha 与目标提交不一致"
                )
            jobs.append(
                {
                    "name": job.get("name"),
                    "status": job.get("status"),
                    "conclusion": job.get("conclusion"),
                }
            )
        head_repository = run.get("head_repository")
        head_repo_name = (
            head_repository.get("full_name") if isinstance(head_repository, dict) else None
        )
        detailed.append(
            {
                "id": run_id,
                "head_sha": run.get("head_sha"),
                "event": run.get("event"),
                "status": run.get("status"),
                "conclusion": run.get("conclusion"),
                "run_attempt": attempt,
                "path": path,
                "repository": repo_name,
                "head_repository": head_repo_name,
                "html_url": run.get("html_url"),
                "created_at": run.get("created_at"),
                "updated_at": run.get("updated_at"),
                "run_started_at": run.get("run_started_at"),
                "jobs": jobs,
            }
        )
    return detailed


def _run_recency_key(run: dict) -> tuple[str, int]:
    """最新 attempt 的时间排序键：优先 updated_at（重试 attempt 会刷新），再退回 started/created。"""
    timestamp = (
        run.get("updated_at")
        or run.get("run_started_at")
        or run.get("created_at")
        or ""
    )
    run_id = run.get("id")
    id_key = run_id if isinstance(run_id, int) and not isinstance(run_id, bool) else 0
    return (timestamp if isinstance(timestamp, str) else "", id_key)


def _required_job_problems(run: dict) -> list[str]:
    """检查单次运行最新 attempt 是否同一运行内包含全部必需 job 且全部成功。"""
    problems: list[str] = []
    jobs = [job for job in run.get("jobs", []) if isinstance(job, dict)]
    for key, job_name in REQUIRED_JOBS:
        matches = [job for job in jobs if job.get("name") == job_name]
        if not matches:
            problems.append(f"缺少必需 job：{job_name}（{key}）")
            continue
        bad = [
            job
            for job in matches
            if job.get("status") != "completed" or job.get("conclusion") != "success"
        ]
        if not bad:
            continue
        job = bad[0]
        if job.get("status") != "completed":
            problems.append(
                f"必需 job 仍在运行或未完成：{job_name}（{key}，status={job.get('status')}）"
            )
        elif job.get("conclusion") == "skipped":
            problems.append(f"必需 job 被跳过：{job_name}（{key}）")
        else:
            problems.append(
                f"必需 job 未成功：{job_name}（{key}，conclusion={job.get('conclusion')}）"
            )
    return problems


def evaluate_ci_runs(
    sha: str,
    runs: list[dict],
    *,
    repo: str | None = None,
) -> tuple[bool, list[str]]:
    """纯规则判定：最新相关 ci.yml 运行的最新 attempt 必须同次包含全部必需 job 且成功。"""
    same_repo = [
        run
        for run in runs
        if isinstance(run, dict)
        and run.get("head_sha") == sha
        and (not repo or run.get("repository") == repo)
    ]
    relevant = [run for run in same_repo if run.get("event") in RELEVANT_EVENTS]
    if not relevant:
        return False, [
            f"提交 {sha[:12]} 缺少同仓库的 ci.yml workflow_dispatch / schedule 运行记录"
            "（quick-only push/PR 不计为完整 CI 证据）"
        ]

    # 任意同仓库同 SHA 的 CI 运行仍在排队/进行中时都不放行（避免刚失败被旧成功掩盖）。
    unfinished = [run for run in same_repo if run.get("status") != "completed"]
    if unfinished:
        return False, [
            f"CI 运行 #{run.get('id')}（event={run.get('event')}）仍在运行或未完成（status={run.get('status')}）"
            for run in unfinished
        ]

    newest = max(relevant, key=_run_recency_key)
    newest_id = newest.get("id", "?")
    newest_attempt = newest.get("run_attempt", "?")
    problems: list[str] = []
    if newest.get("path") != CI_WORKFLOW_PATH:
        problems.append(
            f"最新 CI 运行 #{newest_id} 来源不是 {CI_WORKFLOW_PATH}（path={newest.get('path')!r}）"
        )
    if repo and newest.get("head_repository") != repo:
        problems.append(
            f"最新 CI 运行 #{newest_id} 来自其它仓库（head_repository={newest.get('head_repository')!r}）"
        )
    if newest.get("status") != "completed":
        problems.append(
            f"最新 CI 运行 #{newest_id} 仍在运行或未完成（status={newest.get('status')}）"
        )
    elif newest.get("conclusion") != "success":
        problems.append(
            f"最新 CI 运行 #{newest_id}（event={newest.get('event')}，attempt {newest_attempt}）"
            f"未成功（conclusion={newest.get('conclusion')}）"
        )
    job_problems = _required_job_problems(newest)
    if job_problems:
        problems.extend(
            f"最新 CI 运行 #{newest_id}（event={newest.get('event')}，attempt {newest_attempt}）"
            f"未满足同一次运行完整成功：{problem}"
            for problem in job_problems
        )
    if problems:
        return False, problems

    newest_key = _run_recency_key(newest)
    for run in same_repo:
        if run is newest:
            continue
        if _run_recency_key(run) <= newest_key:
            continue
        # 较新的非候选运行（例如 push quick）失败/取消也不得被较旧的完整成功掩盖；
        # 成功但仅含 quick / 跳过无关 job 的 push 运行不阻断（真实历史即如此）。
        if run.get("conclusion") != "success":
            problems.append(
                f"较新的 CI 运行 #{run.get('id')}（event={run.get('event')}）"
                f"未成功（conclusion={run.get('conclusion')}），旧成功不能掩盖新失败"
            )
    return len(problems) == 0, problems


def run_gate(
    tag_raw: str,
    *,
    commit: str = "HEAD",
    runner=run_command,
    root: Path = ROOT,
    repo: str | None = None,
) -> int:
    tag = release_verify.normalize_tag(tag_raw)
    if tag is None:
        print(f"✗ 非法版本标签：{tag_raw!r}（示例：v1.2.3）", file=sys.stderr)
        return 2
    try:
        sha = resolve_commit(commit, root)
        version = workspace_version_at(sha, root)
    except GateError as exc:
        print(f"✗ {exc}", file=sys.stderr)
        return 1
    expected_tag = f"v{version}"
    if tag != expected_tag:
        print(
            f"✗ 错版：标签 {tag} 与提交 {sha[:12]} 的 Cargo.toml 版本 {expected_tag} 不一致",
            file=sys.stderr,
        )
        return 1

    try:
        repo_slug = resolve_repo(repo, runner=runner, root=root)
        runs = fetch_ci_runs(sha, repo=repo_slug, runner=runner, root=root)
    except GateError as exc:
        print(f"✗ {exc}", file=sys.stderr)
        return 1
    ok, problems = evaluate_ci_runs(sha, runs, repo=repo_slug)
    if not ok:
        print(f"✗ 提交 {sha} 未具备发版所需的可信 CI 完整成功记录（tag={tag}）：", file=sys.stderr)
        for problem in problems:
            print(f"  - {problem}", file=sys.stderr)
        print(APPROVED_RUN_HINT, file=sys.stderr)
        print(f"  {RUN_HINT_CMD}", file=sys.stderr)
        print(
            "  # 合入前可在目标分支/标签上手动 dispatch；日常 push/PR 仍只跑轻量快检。",
            file=sys.stderr,
        )
        print(f"  python3 scripts/release_ci_gate.py --tag {tag} --commit {sha}", file=sys.stderr)
        return 1

    relevant = [
        run
        for run in runs
        if run.get("head_sha") == sha
        and run.get("repository") == repo_slug
        and run.get("event") in RELEVANT_EVENTS
    ]
    newest = max(relevant, key=_run_recency_key)
    print(
        f"✓ 提交 {sha} 具备同仓库同 SHA 的可信 ci.yml 完整成功记录"
        f"（tag={tag}，运行 #{newest.get('id')} attempt {newest.get('run_attempt')}，"
        f"event={newest.get('event')}）："
    )
    for key, job_name in REQUIRED_JOBS:
        print(f"  ✓ {key}: {job_name}")
    url = newest.get("html_url")
    if isinstance(url, str) and url:
        print(f"  运行记录：{url}（允许局部重试，已按最新 attempt 校验全部 5 个必需 job）")
    return 0


# ---------------------------------------------------------------------------
# 仓库 workflow 接线自测（离线文本检查；真实语义检查用 actionlint）
# ---------------------------------------------------------------------------


def check_repo_workflow_contract(ci_text: str, release_text: str) -> list[str]:
    """核对 ci.yml 与 release.yml 的关键接线（防止退回重复 CI / 首错即停 / 失败发布）。"""
    problems: list[str] = []
    if "workflow_call" in ci_text:
        problems.append("ci.yml 不得保留 workflow_call（release 不再重复执行全量 CI）")
    if "scripts/check.py --dev" not in ci_text:
        problems.append("ci.yml 缺少日常轻检 scripts/check.py --dev")
    if "if: ${{ github.event_name == 'push' || github.event_name == 'pull_request' }}" not in ci_text:
        problems.append("ci.yml quick job 必须只由 push/PR 触发（日常轻检成本不变）")
    full_if = "if: ${{ github.event_name == 'schedule' || github.event_name == 'workflow_dispatch' }}"
    if ci_text.count(full_if) < 2:
        problems.append("ci.yml Full gates 与三端 Rust 必须支持 schedule 与手动 workflow_dispatch（合入前可触发）")
    if "if: ${{ github.event_name == 'workflow_dispatch' && inputs.run_windows_strict_matrix }}" not in ci_text:
        problems.append("ci.yml 严格 Windows 矩阵必须可由手动 dispatch 开启（合入前完整严格检查）")
    if "scripts/check.py --full --matrix-ci-safe" not in ci_text:
        problems.append("ci.yml 缺少 Full gates（check.py --full --matrix-ci-safe）")
    if "run_windows_strict_matrix" not in ci_text:
        problems.append("ci.yml 缺少严格 Windows 矩阵手动输入 run_windows_strict_matrix")
    if "fail-fast: false" not in ci_text:
        problems.append("ci.yml 三端矩阵必须 fail-fast: false（避免首个平台失败中断其余平台）")
    for minutes, label in ((60, "Windows"), (75, "Intel Mac"), (45, "ubuntu")):
        if len(re.findall(rf"timeout_minutes:\s*{minutes}\b", ci_text)) != 1:
            problems.append(f"ci.yml 三端超时必须为 ubuntu 45 / Windows 60 / Intel Mac 75（{label}）")
    cargo_test_lines = re.findall(r"(?m)^\s*(?:&\s*)?cargo test\b.*$", ci_text)
    if (
        len(cargo_test_lines) < 2
        or any(
            "--no-fail-fast" not in line or "--workspace" not in line or "--locked" not in line
            for line in cargo_test_lines
        )
        or "cargo check --workspace --locked --all-targets" not in ci_text
    ):
        problems.append(
            "ci.yml 三端必须同时执行 cargo test --no-fail-fast 与 cargo check（保持 --locked，目标失败继续收集）"
        )
    if "失败汇总" not in ci_text or "set +e" not in ci_text or "$PSNativeCommandUseErrorActionPreference = $false" not in ci_text:
        problems.append("ci.yml 三端独立检查必须失败后继续并汇总（test/check 均执行）")
    if "Real GUI Matrix Gate (Windows, strict, manual)" not in ci_text:
        problems.append("ci.yml 缺少严格 Windows 真机矩阵 job（release 可信证据必需）")

    if re.search(r"^\s*uses:\s*\./\.github/workflows/ci\.yml\s*$", release_text, re.MULTILINE):
        problems.append("release.yml 不得再 workflow_call 调用 ci.yml（会重复执行完整 CI）")
    if "release_ci_gate.py" not in release_text:
        problems.append("release.yml 必须用 release_ci_gate.py 校验同仓同 SHA 可信 CI 证据")
    if "--commit" not in release_text or "--tag" not in release_text:
        problems.append("release.yml 必须把 --tag 与 --commit 传给 release_ci_gate.py")
    if "actions: read" not in release_text:
        problems.append("release.yml 需要 actions: read 权限才能只读查询 ci.yml 记录")
    if "GH_TOKEN: ${{ github.token }}" not in release_text:
        problems.append("release.yml 的 gh api 查询必须提供 GH_TOKEN")
    if release_text.count("needs: [meta, hygiene, ci-evidence]") < 2:
        problems.append("release.yml 的 linux 与 extension 必须在同一校验门禁通过后并行（均 needs hygiene + ci-evidence）")
    if "if: ${{ success() }}" not in release_text or release_text.count("if: ${{ success() }}") < 2:
        problems.append("release.yml 上传 artifact 必须限定 success()，失败不发布产物")
    if re.search(r"^\s{2}(matrix|matrix-windows|ci):\s*$", release_text, re.MULTILINE):
        problems.append("release.yml 不得保留重复的 matrix / matrix-windows / ci job")
    if "tools/harness/matrix.py --all --ci-safe" in release_text:
        problems.append("release.yml 不得重复执行 CI-safe 矩阵（已由 ci.yml Full gates 覆盖）")
    if "--check-repo-sync" not in release_text or "verify_published" not in release_text:
        problems.append("release.yml 必须保留发布专用同步预检与 verify_published 手动验证入口")
    if "cargo build --profile dist --locked" not in release_text:
        problems.append("release.yml Linux 构建必须保留 --locked")
    return problems


# ---------------------------------------------------------------------------
# 自测（离线；临时 git 仓库 + 假 gh runner，不联网、不触发任务）
# ---------------------------------------------------------------------------


def _make_run(
    run_id: int,
    sha: str,
    event: str = "workflow_dispatch",
    *,
    status: str = "completed",
    conclusion: str | None = "success",
    missing: tuple[str, ...] = (),
    overrides: dict[str, dict] | None = None,
    extra_jobs: list[dict] | None = None,
    created_at: str | None = None,
    updated_at: str | None = None,
    run_started_at: str | None = None,
    run_attempt: int = 1,
    repo: str = "alice/fullfold",
    head_repo: str | None = None,
    path: str = CI_WORKFLOW_PATH,
) -> dict:
    overrides = overrides or {}
    jobs: list[dict] = []
    if extra_jobs:
        jobs.extend(extra_jobs)
    for _, name in REQUIRED_JOBS:
        if name in missing:
            continue
        job = {"name": name, "status": "completed", "conclusion": "success"}
        job.update(overrides.get(name, {}))
        jobs.append(job)
    run = {
        "id": run_id,
        "head_sha": sha,
        "event": event,
        "status": status,
        "conclusion": conclusion,
        "run_attempt": run_attempt,
        "path": path,
        "repository": {"full_name": repo},
        "head_repository": {"full_name": head_repo or repo},
        "html_url": f"https://github.com/{repo}/actions/runs/{run_id}",
        "jobs": jobs,
    }
    if created_at is not None:
        run["created_at"] = created_at
    if updated_at is not None:
        run["updated_at"] = updated_at
    if run_started_at is not None:
        run["run_started_at"] = run_started_at
    return run


def _fake_gh(
    runs: list[dict],
    *,
    api_fail: bool = False,
    jobs_fail_for: int | None = None,
    runs_bad_json: bool = False,
    jobs_bad_json_for: int | None = None,
):
    calls: list[list[str]] = []

    def runner(cmd: list[str], *, cwd=None) -> RunResult:
        calls.append(cmd)
        if api_fail:
            return RunResult(1, "", "gh api unavailable")
        if len(cmd) < 3 or cmd[0] != "gh" or cmd[1] != "api":
            return RunResult(1, "", "unexpected command")
        endpoint = cmd[2]
        if "/actions/workflows/ci.yml/runs" in endpoint:
            if runs_bad_json:
                return RunResult(0, "{not-json", "")
            return RunResult(0, json.dumps({"workflow_runs": runs}), "")
        match = re.search(r"/actions/runs/(\d+)/attempts/(\d+)/jobs", endpoint)
        if match:
            run_id = int(match.group(1))
            attempt = int(match.group(2))
            if jobs_fail_for == run_id:
                return RunResult(1, "", "jobs api unavailable")
            if jobs_bad_json_for == run_id:
                return RunResult(0, "{not-json", "")
            fixture = next((run for run in runs if run.get("id") == run_id), None)
            if fixture is None:
                return RunResult(1, "", "run not found")
            # 模拟 GitHub：查询非最新 attempt 的旧执行结果，不能拿旧 attempt 成功冒充最新。
            if attempt != fixture.get("run_attempt", 1):
                jobs = [job for job in fixture.get("jobs", []) if job.get("name") == "__old_attempt__"]
                return RunResult(0, json.dumps({"jobs": jobs}), "")
            return RunResult(0, json.dumps({"jobs": fixture.get("jobs", [])}), "")
        if "/actions/runs/" in endpoint and "/jobs" in endpoint:
            return RunResult(1, "", "must query jobs via attempts/{attempt}")
        return RunResult(1, "", "unknown endpoint")

    return runner, calls


def self_test() -> int:
    cases: list[tuple[str, bool]] = []

    def expect(name: str, ok: bool) -> None:
        cases.append((name, bool(ok)))

    with tempfile.TemporaryDirectory(prefix="fullfold-ci-gate-test-") as raw_tmp:
        root = Path(raw_tmp)
        (root / "Cargo.toml").write_text(
            '[workspace.package]\nversion = "1.2.3"\n', encoding="utf-8"
        )
        git_env = ["git", "-C", str(root)]
        subprocess.run([*git_env, "init", "-q"], check=True)
        subprocess.run([*git_env, "add", "Cargo.toml"], check=True)
        subprocess.run(
            [
                *git_env,
                "-c",
                "user.name=alice",
                "-c",
                "user.email=alice@example.com",
                "commit",
                "-q",
                "-m",
                "fixture",
            ],
            check=True,
        )
        sha = subprocess.run(
            [*git_env, "rev-parse", "HEAD"],
            check=True,
            capture_output=True,
            text=True,
        ).stdout.strip()
        old_sha = "0" * 40
        strict_name = REQUIRED_JOBS[-1][1]

        def run_case(
            name: str,
            runs: list[dict],
            *,
            tag: str = "v1.2.3",
            expect_ok: bool = False,
            api_fail: bool = False,
            jobs_fail_for: int | None = None,
            runs_bad_json: bool = False,
            jobs_bad_json_for: int | None = None,
            expect_endpoint: str | None = None,
        ) -> None:
            runner, calls = _fake_gh(
                runs,
                api_fail=api_fail,
                jobs_fail_for=jobs_fail_for,
                runs_bad_json=runs_bad_json,
                jobs_bad_json_for=jobs_bad_json_for,
            )
            with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
                code = run_gate(tag, commit="HEAD", runner=runner, root=root, repo="alice/fullfold")
            ok = (code == 0) == expect_ok
            if expect_endpoint is not None:
                ok = ok and any(expect_endpoint in " ".join(call) for call in calls)
            expect(name, ok)

        # 1. 真实历史 run 52294896930 attempt 2 形状：手动全量、局部重试、之后还有同 SHA push quick 成功。
        run_case(
            "真实历史 attempt 2 局部重试成功 + 较新 push quick 成功放行",
            [
                _make_run(
                    52294896930,
                    sha,
                    "workflow_dispatch",
                    run_attempt=2,
                    created_at="2026-12-28T12:27:46Z",
                    run_started_at="2026-12-28T13:23:27Z",
                    updated_at="2026-12-28T13:39:39Z",
                ),
                _make_run(
                    52309965933,
                    sha,
                    "push",
                    created_at="2026-12-28T13:58:18Z",
                    updated_at="2026-12-28T13:59:34Z",
                    missing=tuple(name for _, name in REQUIRED_JOBS),
                    overrides={
                        "Full gates (check.py --full, CI-safe matrix)": {"conclusion": "skipped"},
                        strict_name: {"conclusion": "skipped"},
                    },
                    extra_jobs=[
                        {"name": "Quick checks (dev)", "status": "completed", "conclusion": "success"}
                    ],
                ),
            ],
            expect_ok=True,
            expect_endpoint="/actions/runs/52294896930/attempts/2/jobs",
        )
        # 2. 单次手动 ci.yml（开启 strict Windows）全量通过。
        run_case("手动 ci.yml 同次全量（含严格 Windows）通过", [_make_run(10, sha)], expect_ok=True)
        # 3. 跨多次运行聚合不再算数（必须同一次运行包含全部必需 job）。
        run_case(
            "夜间三端 + 手动严格 Windows 跨运行聚合被拒绝",
            [
                _make_run(1, sha, "schedule", missing=(strict_name,), updated_at="2026-12-01T00:00:00Z"),
                _make_run(
                    2,
                    sha,
                    "workflow_dispatch",
                    missing=tuple(name for _, name in REQUIRED_JOBS[:-1]),
                    updated_at="2026-12-01T01:00:00Z",
                ),
            ],
        )
        # 4. quick-only push 成功不算全量。
        run_case(
            "quick-only push 成功不算全量",
            [
                _make_run(
                    20,
                    sha,
                    "push",
                    missing=tuple(name for _, name in REQUIRED_JOBS),
                    extra_jobs=[{"name": "Quick checks (dev)", "status": "completed", "conclusion": "success"}],
                )
            ],
        )
        # 5. workflow_dispatch 只有 quick 成功也不算全量。
        run_case(
            "手动 dispatch 仅 quick 成功不算全量",
            [
                _make_run(
                    21,
                    sha,
                    "workflow_dispatch",
                    missing=tuple(name for _, name in REQUIRED_JOBS),
                    extra_jobs=[{"name": "Quick checks (dev)", "status": "completed", "conclusion": "success"}],
                )
            ],
        )
        # 6. 缺一个平台 Rust job。
        run_case("缺少 macOS Rust 平台失败", [_make_run(30, sha, missing=("Rust (macos-15-intel)",))])
        # 7. 必需 job 失败。
        run_case(
            "Full gates 失败被拒绝",
            [
                _make_run(
                    31,
                    sha,
                    conclusion="failure",
                    overrides={"Full gates (check.py --full, CI-safe matrix)": {"conclusion": "failure"}},
                )
            ],
        )
        # 8. 仍在运行。
        run_case(
            "CI 仍在运行被拒绝",
            [
                _make_run(
                    32,
                    sha,
                    status="in_progress",
                    conclusion=None,
                    overrides={strict_name: {"status": "in_progress", "conclusion": None}},
                )
            ],
        )
        # 9. 必需 job 被跳过。
        run_case("严格 Windows 被跳过被拒绝", [_make_run(33, sha, overrides={strict_name: {"conclusion": "skipped"}})])
        # 10. 只有夜间 schedule、没有严格 Windows。
        run_case("仅夜间 schedule 缺严格 Windows 被拒绝", [_make_run(34, sha, "schedule", missing=(strict_name,))])
        # 11. 旧 SHA 的完整成功记录不能给新提交假绿。
        run_case("旧提交 SHA 的 CI 不能复用", [_make_run(40, old_sha)])
        # 12. 同 SHA 一条成功 + 一条较新失败，失败不能被成功掩盖。
        run_case(
            "同 SHA 存在较新失败运行被拒绝",
            [
                _make_run(50, sha, updated_at="2026-12-01T00:00:00Z"),
                _make_run(
                    41,
                    sha,
                    conclusion="failure",
                    overrides={strict_name: {"conclusion": "failure"}},
                    updated_at="2026-12-01T01:00:00Z",
                ),
            ],
        )
        # 12b. 较新失败即使 run id 更小也不能被较早成功掩盖。
        run_case(
            "较新失败按时间覆盖较早成功（run id 更小也拒绝）",
            [
                _make_run(99, sha, updated_at="2026-12-01T00:00:00Z"),
                _make_run(
                    40,
                    sha,
                    conclusion="failure",
                    overrides={strict_name: {"conclusion": "failure"}},
                    updated_at="2026-12-01T02:00:00Z",
                ),
            ],
        )
        # 12c. 较新的非相关 push quick 失败也不能被旧成功掩盖。
        run_case(
            "较新 push quick 失败不能被旧成功掩盖",
            [
                _make_run(60, sha, updated_at="2026-12-01T00:00:00Z"),
                _make_run(
                    61,
                    sha,
                    "push",
                    conclusion="failure",
                    missing=tuple(name for _, name in REQUIRED_JOBS),
                    extra_jobs=[{"name": "Quick checks (dev)", "status": "completed", "conclusion": "failure"}],
                    updated_at="2026-12-01T03:00:00Z",
                ),
            ],
        )
        # 13. 较早失败可被较新完整成功覆盖（局部重试/重跑后以最新为准）。
        run_case(
            "较早失败被较新完整成功覆盖可放行",
            [
                _make_run(
                    45,
                    sha,
                    "schedule",
                    conclusion="failure",
                    overrides={"Full gates (check.py --full, CI-safe matrix)": {"conclusion": "failure"}},
                    updated_at="2026-12-01T00:00:00Z",
                ),
                _make_run(46, sha, updated_at="2026-12-01T02:00:00Z"),
            ],
            expect_ok=True,
        )
        # 14. 较新的手动运行跳过严格 Windows，不得被较早完整成功掩盖。
        run_case(
            "较新手动运行跳过严格 Windows 被拒绝",
            [
                _make_run(47, sha, updated_at="2026-12-01T00:00:00Z"),
                _make_run(
                    48,
                    sha,
                    overrides={strict_name: {"conclusion": "skipped"}},
                    updated_at="2026-12-01T03:00:00Z",
                ),
            ],
        )
        # 15. 较新的夜间 schedule 成功（无严格 Windows）也不得被旧成功省略为完整证据。
        run_case(
            "较新夜间 schedule 成功缺严格 Windows 被拒绝",
            [
                _make_run(49, sha, updated_at="2026-12-01T00:00:00Z"),
                _make_run(
                    50,
                    sha,
                    "schedule",
                    missing=(strict_name,),
                    updated_at="2026-12-01T03:00:00Z",
                ),
            ],
        )
        # 16. 不同仓库 / 非本仓 head_repository 记录被拒绝。
        run_case("不同仓库的完整成功记录被拒绝", [_make_run(70, sha, repo="bob/fullfold")])
        run_case("head_repository 非本仓被拒绝", [_make_run(71, sha, head_repo="bob/fullfold")])
        # 17. workflow path 非 ci.yml 被拒绝。
        run_case(
            "非 ci.yml workflow path 被拒绝",
            [_make_run(72, sha, path=".github/workflows/other.yml")],
        )
        # 18. 运行缺少 run_attempt / 响应异常 / API 失败均拒绝。
        missing_attempt = _make_run(73, sha)
        del missing_attempt["run_attempt"]
        run_case("缺少 run_attempt 的响应被拒绝", [missing_attempt])
        run_case("gh api 失败被拒绝", [_make_run(74, sha)], api_fail=True)
        run_case("jobs API 失败被拒绝", [_make_run(75, sha)], jobs_fail_for=75)
        run_case("运行列表 JSON 异常被拒绝", [_make_run(76, sha)], runs_bad_json=True)
        run_case("jobs JSON 异常被拒绝", [_make_run(77, sha)], jobs_bad_json_for=77)
        # 19. 最新 attempt 失败时不能拿旧 attempt 成功冒充（attempt 2 jobs 查询即使返回旧空集也拒绝）。
        run_case(
            "最新 attempt 失败不能拿旧 attempt 成功冒充",
            [
                _make_run(
                    78,
                    sha,
                    run_attempt=2,
                    conclusion="failure",
                    overrides={strict_name: {"conclusion": "failure"}},
                )
            ],
        )
        # 20. 错版。
        run_case("标签与 Cargo.toml 版本不一致被拒绝", [_make_run(80, sha)], tag="v1.2.4")
        # 21. 非法 tag 返回用法错误。
        code = run_gate(
            "not-a-tag",
            commit="HEAD",
            runner=_fake_gh([])[0],
            root=root,
            repo="alice/fullfold",
        )
        expect("非法 tag 返回用法错误", code == 2)

        # 22. 仓库 workflow 接线自测（实际文件 + 反例）。
        ci_path = ROOT / ".github/workflows/ci.yml"
        release_path = ROOT / ".github/workflows/release.yml"
        if ci_path.is_file() and release_path.is_file():
            ci_text = ci_path.read_text(encoding="utf-8")
            release_text = release_path.read_text(encoding="utf-8")
            expect("仓库 ci.yml / release.yml 接线自测通过", check_repo_workflow_contract(ci_text, release_text) == [])
            expect(
                "ci.yml 误留 workflow_call 被拦下",
                check_repo_workflow_contract(ci_text + "\non: workflow_call\n", release_text) != [],
            )
            expect(
                "ci.yml Windows 超时退回 45 被拦下",
                check_repo_workflow_contract(ci_text.replace("timeout_minutes: 60", "timeout_minutes: 45"), release_text) != [],
            )
            expect(
                "ci.yml 矩阵改回 fail-fast 被拦下",
                check_repo_workflow_contract(ci_text.replace("fail-fast: false", "fail-fast: true"), release_text) != [],
            )
            expect(
                "ci.yml cargo test 缺少 --no-fail-fast 被拦下",
                check_repo_workflow_contract(
                    ci_text.replace("cargo test --no-fail-fast --workspace --locked", "cargo test --workspace --locked"),
                    release_text,
                )
                != [],
            )
            expect(
                "ci.yml 日常轻检混入 workflow_dispatch 被拦下",
                check_repo_workflow_contract(
                    ci_text.replace(
                        "if: ${{ github.event_name == 'push' || github.event_name == 'pull_request' }}",
                        "if: ${{ github.event_name == 'push' || github.event_name == 'pull_request' || github.event_name == 'workflow_dispatch' }}",
                    ),
                    release_text,
                )
                != [],
            )
            expect(
                "ci.yml 手动 dispatch 不能触发严格矩阵被拦下",
                check_repo_workflow_contract(
                    ci_text.replace("inputs.run_windows_strict_matrix", "false"),
                    release_text,
                )
                != [],
            )
            expect(
                "release.yml 重新 workflow_call ci.yml 被拦下",
                check_repo_workflow_contract(
                    ci_text,
                    release_text + "\njobs:\n  ci:\n    uses: ./.github/workflows/ci.yml\n",
                )
                != [],
            )
            expect(
                "release.yml 缺少 release_ci_gate 被拦下",
                check_repo_workflow_contract(ci_text, release_text.replace("release_ci_gate.py", "other.py")) != [],
            )
            expect(
                "release.yml 缺少 actions: read 被拦下",
                check_repo_workflow_contract(ci_text, release_text.replace("actions: read", "actions: none")) != [],
            )
            expect(
                "release.yml 去掉上传 success 守卫被拦下",
                check_repo_workflow_contract(ci_text, release_text.replace("if: ${{ success() }}", "if: always()")) != [],
            )

    failed = [name for name, ok in cases if not ok]
    for name, ok in cases:
        print(("✓ " if ok else "✗ ") + name)
    if failed:
        print(f"自测失败：{len(failed)} 项未通过", file=sys.stderr)
        return 1
    print(f"release_ci_gate 自测通过：{len(cases)} 项。")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="发版前校验同仓同 SHA 的可信 CI 完整严格成功记录")
    parser.add_argument("--self-test", action="store_true", help="离线自测（临时 git 仓库 + 假 gh，不联网）")
    parser.add_argument("--tag", help="待打/已打标签（如 v1.2.3；须与目标提交 Cargo.toml 版本一致）")
    parser.add_argument("--commit", default="HEAD", help="目标提交（默认 HEAD；release_publish 会传标签对应提交）")
    parser.add_argument("--repo", help="目标仓库 owner/name（默认 GITHUB_REPOSITORY 或 gh repo view）")
    args = parser.parse_args(argv)

    if args.self_test:
        return self_test()
    if not args.tag:
        parser.error("需要 --tag（或使用 --self-test）")
    return run_gate(args.tag, commit=args.commit, repo=args.repo)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
