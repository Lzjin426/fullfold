#!/usr/bin/env python3
"""Fullfold 发版前可信 CI 证据校验：确认待打标签提交已有同一次完整严格 CI 成功记录。

校验目标提交（默认 HEAD，可传 --commit）在 GitHub Actions 的 CI workflow
（`.github/workflows/ci.yml`）上，必须存在同仓库、同一 head_sha、同 ci.yml 的可信记录：
  - 同一次 workflow_dispatch（开启 run_windows_strict_matrix）或 schedule 运行的最新 attempt
    必须同时包含且全部成功：
      * Full gates（`scripts/check.py --full --matrix-ci-safe`）；
      * 三端 Rust：`Rust (ubuntu-22.04)` / `Rust (windows-2022)` / `Rust (macos-15-intel)`；
      * 手动 ci.yml 严格 Windows 真机矩阵：`Real GUI Matrix Gate (Windows, strict, manual)`。
  - 兼容局部重试：重试失败 job 会生成新 attempt，未重跑 job 保留结果，统一以最新 attempt 为准；
    attempt 时序按 updated_at 排序，运行列表与 jobs 分页全部读取，任一分页失败/超上限均拒绝。
  - 较新的常规 nightly / 非严格 dispatch（仅 strict 正常 skipped 或缺失）或主线 push quick
    成功不作废已有完整成功，但本身不能单独作证。
以下情况一律拒绝（fail-closed）：
  - 标签与目标提交 Cargo.toml 的 workspace 版本不一致（错版）；
  - 不同 SHA、未确认字段（缺 repository/head_repository/path/status/conclusion/jobs 等）、
    缺必需 job 或必需 job 被跳过/失败/取消/仍在运行的记录不能冒充成功；
  - 较新的可信失败/取消/未完成（含主线 push quick 失败）不能被旧成功掩盖；
  - 较新的成功运行若异常缺 Full gates / 三端 Rust 或 strict 非正常 skipped，仍拒绝；
  - 仅 quick-only、普通外仓 fork PR 与无关 PR 不作证也不误拦；
  - GitHub API 失败、响应结构异常或分页不完整。
  - 同 SHA 主线 push quick 临时进行中时：默认拒绝；发布 workflow 传入 --wait-quick-seconds
    可限时复查，复查后成功放行，超时/失败/API 异常仍拒绝（禁止直接忽略）。

本脚本只读查询 GitHub API（`gh api` / `gh repo view`），不创建标签、不触发 workflow、
不修改仓库。它作为发版脚本 `scripts/release_publish.py` 与 release.yml 的 ci-evidence
门禁自动执行；失败时打印如何先在目标提交上补跑完整严格 CI。

用法：
  python3 scripts/release_ci_gate.py --tag vx.y.z
  python3 scripts/release_ci_gate.py --tag vx.y.z --commit <sha|ref>
  python3 scripts/release_ci_gate.py --tag vx.y.z --commit <sha> --repo owner/name
  python3 scripts/release_ci_gate.py --tag vx.y.z --commit <sha> --wait-quick-seconds 600
  python3 scripts/release_ci_gate.py --tag vx.y.z --commit <sha> --json
  python3 scripts/release_ci_gate.py --self-test

机器可读结果（`--json` 时 stdout 仅输出单个 JSON）：
  status = ok | missing | running | failed | api_error | usage_error
  - missing：确实缺少同次完整严格 ci.yml 记录，`may_trigger=true`（编排器仅此时可按授权触发一次）；
  - running：存在可信检查仍在运行（含同 SHA 主线 push 快检），`active_runs` 给出运行列表；
  - failed：可信检查失败/取消或较新失败推翻旧成功；
  - api_error：GitHub API/响应结构/分页异常，绝不据此触发；
  - usage_error：标签、提交、版本或参数错误。

退出码：0 通过，1 校验失败，2 用法错误（JSON `status` 提供更细分类）。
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
import time
from dataclasses import dataclass
from pathlib import Path
from urllib.parse import parse_qs, urlparse

SCRIPTS_DIR = Path(__file__).resolve().parent
ROOT = SCRIPTS_DIR.parent
sys.path.insert(0, str(SCRIPTS_DIR))
import release_verify  # noqa: E402

CI_WORKFLOW_PATH = ".github/workflows/ci.yml"
CANDIDATE_BUILD_JOB = "Linux candidate build (x86_64)"
CANDIDATE_VERIFY_JOB = "Linux candidate clean cold start"
RELEVANT_EVENTS = ("schedule", "workflow_dispatch")
DEFAULT_BRANCH = "main"
MAX_API_PAGES = 20
QUICK_WAIT_POLL_SECONDS = 15.0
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
RUN_HINT_CMD = "gh workflow run ci.yml --ref <包含目标提交的分支或标签> -f run_windows_strict_matrix=true -f candidate_tag=<目标标签>"


class GateError(RuntimeError):
    pass


class GateInputError(GateError):
    """目标提交/标签/版本等本地输入错误。"""


class GateApiError(GateError):
    """GitHub API 查询、响应结构或分页异常（不可据此触发 CI）。"""


GATE_STATUS_OK = "ok"
GATE_STATUS_MISSING = "missing"
GATE_STATUS_RUNNING = "running"
GATE_STATUS_FAILED = "failed"
GATE_STATUS_API_ERROR = "api_error"
GATE_STATUS_USAGE_ERROR = "usage_error"
GATE_STATUSES = (
    GATE_STATUS_OK,
    GATE_STATUS_MISSING,
    GATE_STATUS_RUNNING,
    GATE_STATUS_FAILED,
    GATE_STATUS_API_ERROR,
    GATE_STATUS_USAGE_ERROR,
)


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
        raise GateInputError(f"无法解析目标提交 {commit!r}：{detail}")
    return result.stdout.strip()


def workspace_version_at(sha: str, root: Path) -> str:
    result = run_git(["show", f"{sha}:Cargo.toml"], root)
    if result.returncode != 0:
        raise GateInputError(f"无法读取提交 {sha[:12]} 的 Cargo.toml")
    match = release_verify.CARGO_VERSION_RE.search(result.stdout)
    if not match:
        raise GateInputError(f"提交 {sha[:12]} 的 Cargo.toml 找不到 workspace.package.version")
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
            raise GateApiError(f"无法确定当前 GitHub 仓库：{detail or 'gh repo view 失败'}")
        candidate = result.stdout.strip()
    if not REPO_RE.fullmatch(candidate):
        raise GateInputError(
            f"无法确定当前 GitHub 仓库（得到 {candidate!r}）；请传 --repo owner/name 或设置 GITHUB_REPOSITORY"
        )
    return candidate


def _gh_api_paginated(
    runner,
    base_endpoint: str,
    *,
    key: str,
    root: Path,
    page_size: int = 100,
    max_pages: int = MAX_API_PAGES,
    error_prefix: str = "",
) -> list:
    """分页读取 GitHub API 列表；任何一页失败/异常/超上限都 fail-closed，不静默漏页。"""
    items: list = []
    for page in range(1, max_pages + 1):
        sep = "&" if "?" in base_endpoint else "?"
        endpoint = f"{base_endpoint}{sep}per_page={page_size}&page={page}"
        result = runner(["gh", "api", endpoint], cwd=root)
        if result.returncode != 0:
            detail = (result.stderr or result.stdout).strip()
            raise GateApiError(
                f"{error_prefix}失败：{detail or 'gh api 退出码 ' + str(result.returncode)}"
            )
        try:
            payload = json.loads(result.stdout)
        except json.JSONDecodeError as exc:
            raise GateApiError(f"{error_prefix} JSON 解析失败：{exc}") from exc
        raw = payload.get(key) if isinstance(payload, dict) else None
        if not isinstance(raw, list):
            raise GateApiError(f"{error_prefix}响应缺少 {key} 数组")
        items.extend(raw)
        if len(raw) < page_size:
            return items
    raise GateApiError(
        f"{error_prefix}分页超过上限（{max_pages} 页 × 每页 {page_size}），拒绝静默漏验"
    )


def fetch_ci_runs(
    sha: str,
    *,
    repo: str,
    runner=run_command,
    root: Path = ROOT,
    page_size: int = 100,
    max_pages: int = MAX_API_PAGES,
) -> list[dict]:
    """分页查询目标提交在 ci.yml 的运行及最新 attempt 的全部分页 jobs（只保留同仓库记录）。"""
    raw_runs = _gh_api_paginated(
        runner,
        f"repos/{repo}/actions/workflows/ci.yml/runs?head_sha={sha}",
        key="workflow_runs",
        root=root,
        page_size=page_size,
        max_pages=max_pages,
        error_prefix="查询 GitHub Actions CI 运行",
    )

    detailed: list[dict] = []
    for run in raw_runs:
        if not isinstance(run, dict):
            raise GateApiError("CI 运行列表包含非对象条目")
        # 防御性再核对 SHA：旧提交/错误 SHA 不混入证据；字段缺失/异常直接拒绝。
        run_sha = run.get("head_sha")
        if not isinstance(run_sha, str) or not run_sha:
            raise GateApiError(f"CI 运行记录缺少有效 head_sha（得到 {run_sha!r}）")
        if run_sha != sha:
            continue
        repository = run.get("repository")
        repo_name = repository.get("full_name") if isinstance(repository, dict) else None
        if not isinstance(repo_name, str) or not repo_name:
            raise GateApiError(f"CI 运行记录缺少有效的 repository.full_name（得到 {repo_name!r}）")
        if repo_name != repo:
            continue
        run_id = run.get("id")
        if not isinstance(run_id, int) or isinstance(run_id, bool):
            raise GateApiError("CI 运行记录缺少整数 id")
        attempt = run.get("run_attempt")
        if not isinstance(attempt, int) or isinstance(attempt, bool) or attempt < 1:
            raise GateApiError(f"CI 运行 #{run_id} 缺少有效 run_attempt（得到 {attempt!r}）")
        path = run.get("path")
        if not isinstance(path, str) or not path:
            raise GateApiError(f"CI 运行 #{run_id} 缺少 workflow path")
        event = run.get("event")
        if not isinstance(event, str) or not event:
            raise GateApiError(f"CI 运行 #{run_id} 缺少 event")
        status = run.get("status")
        if not isinstance(status, str) or not status:
            raise GateApiError(f"CI 运行 #{run_id} 缺少 status")
        if "conclusion" not in run or not (
            run.get("conclusion") is None or isinstance(run.get("conclusion"), str)
        ):
            raise GateApiError(f"CI 运行 #{run_id} 缺少有效 conclusion 字段")
        head_branch = run.get("head_branch")
        if head_branch is not None and not isinstance(head_branch, str):
            raise GateApiError(f"CI 运行 #{run_id} 的 head_branch 字段类型异常")
        run_ref = run.get("ref")
        if run_ref is not None and not isinstance(run_ref, str):
            raise GateApiError(f"CI 运行 #{run_id} 的 ref 字段类型异常")
        head_repository = run.get("head_repository")
        if head_repository is None:
            head_repo_name = None
        elif isinstance(head_repository, dict):
            head_repo_name = head_repository.get("full_name")
            if not isinstance(head_repo_name, str) or not head_repo_name:
                raise GateApiError(
                    f"CI 运行 #{run_id} 的 head_repository.full_name 无效（得到 {head_repo_name!r}）"
                )
        else:
            raise GateApiError(f"CI 运行 #{run_id} 的 head_repository 字段类型异常")

        raw_jobs = _gh_api_paginated(
            runner,
            f"repos/{repo}/actions/runs/{run_id}/attempts/{attempt}/jobs",
            key="jobs",
            root=root,
            page_size=page_size,
            max_pages=max_pages,
            error_prefix=f"查询 CI 运行 #{run_id} attempt {attempt} 的 jobs",
        )
        jobs: list[dict] = []
        for job in raw_jobs:
            if not isinstance(job, dict):
                raise GateApiError(f"CI 运行 #{run_id} 的 jobs 包含非对象条目")
            if "name" not in job or "status" not in job or "conclusion" not in job:
                raise GateApiError(f"CI 运行 #{run_id} 的 job 缺少 name/status/conclusion 字段")
            if not isinstance(job.get("name"), str) or not job.get("name"):
                raise GateApiError(f"CI 运行 #{run_id} 的 job name 无效")
            if not isinstance(job.get("status"), str) or not job.get("status"):
                raise GateApiError(f"CI 运行 #{run_id} 的 job {job.get('name')!r} status 无效")
            if not (job.get("conclusion") is None or isinstance(job.get("conclusion"), str)):
                raise GateApiError(
                    f"CI 运行 #{run_id} 的 job {job.get('name')!r} conclusion 字段类型异常"
                )
            job_sha = job.get("head_sha")
            if "head_sha" in job and not isinstance(job_sha, str):
                raise GateApiError(
                    f"CI 运行 #{run_id} 的 job {job.get('name')!r} head_sha 字段类型异常"
                )
            if isinstance(job_sha, str) and job_sha != sha:
                raise GateApiError(
                    f"CI 运行 #{run_id} 的 job {job.get('name')!r} head_sha 与目标提交不一致"
                )
            jobs.append(
                {
                    "name": job.get("name"),
                    "status": job.get("status"),
                    "conclusion": job.get("conclusion"),
                }
            )
        detailed.append(
            {
                "id": run_id,
                "head_sha": run.get("head_sha"),
                "event": event,
                "status": status,
                "conclusion": run.get("conclusion"),
                "run_attempt": attempt,
                "path": path,
                "repository": repo_name,
                "head_repository": head_repo_name,
                "head_branch": head_branch,
                "ref": run_ref,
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


def _classify_run(run: object, sha: str, repo: str) -> tuple[str, str | None]:
    """严格校验来源：trusted（可作证/可阻断）、ignored（外仓/PR/非主线，不误拦）、malformed。"""
    if not isinstance(run, dict):
        return "ignored", None
    run_sha = run.get("head_sha")
    if not isinstance(run_sha, str) or not run_sha:
        return "malformed", f"CI 运行 #{run.get('id', '?')} 缺少可确认的 head_sha 字段"
    if run_sha != sha:
        return "ignored", None
    run_id = run.get("id", "?")
    repository = run.get("repository")
    if repository is None or not isinstance(repository, str) or not repository:
        return "malformed", f"CI 运行 #{run_id} 缺少可确认的 repository 字段"
    if repository != repo:
        return "ignored", None
    event = run.get("event")
    if not isinstance(event, str) or not event:
        return "malformed", f"CI 运行 #{run_id} 缺少 event 字段"
    # 外仓 fork PR 与无关 PR 一律不作证、不阻断。
    if event == "pull_request":
        return "ignored", None
    head_repo = run.get("head_repository")
    if isinstance(head_repo, str) and head_repo and head_repo != repo:
        return "ignored", None
    if head_repo != repo:
        return "malformed", f"CI 运行 #{run_id} 缺少可确认的 head_repository 字段"
    path = run.get("path")
    if not isinstance(path, str) or not path:
        return "malformed", f"CI 运行 #{run_id} 缺少 path 字段"
    if path != CI_WORKFLOW_PATH:
        return "ignored", None
    if event not in ("schedule", "workflow_dispatch", "push"):
        return "ignored", None
    if event == "push":
        branch = run.get("head_branch")
        if not isinstance(branch, str) or not branch:
            return "malformed", f"CI 运行 #{run_id} 的 push 记录缺少 head_branch"
        if branch != DEFAULT_BRANCH:
            return "ignored", None
    status = run.get("status")
    if not isinstance(status, str) or not status:
        return "malformed", f"CI 运行 #{run_id} 缺少可确认的 status 字段"
    if "conclusion" not in run or not (
        run.get("conclusion") is None or isinstance(run.get("conclusion"), str)
    ):
        return "malformed", f"CI 运行 #{run_id} 缺少可确认的 conclusion 字段"
    attempt = run.get("run_attempt")
    if not isinstance(attempt, int) or isinstance(attempt, bool) or attempt < 1:
        return "malformed", f"CI 运行 #{run_id} 缺少可确认的 run_attempt 字段"
    if not isinstance(run.get("jobs"), list):
        return "malformed", f"CI 运行 #{run_id} 缺少可确认的 jobs 数组"
    return "trusted", None


def _is_main_push_quick(run: dict) -> bool:
    """可信同仓同 SHA 主线 push 记录（ci.yml 仅在 main 跑 quick）。"""
    return (
        run.get("event") == "push"
        and run.get("head_branch") == DEFAULT_BRANCH
        and run.get("path") == CI_WORKFLOW_PATH
    )


def _nonstrict_success_problems(run: dict) -> list[str]:
    """常规 nightly / 非严格 dispatch 成功：前四个必需 job 成功，仅 strict 正常 skipped/缺失。"""
    problems: list[str] = []
    jobs = [job for job in run.get("jobs", []) if isinstance(job, dict)]
    for key, job_name in REQUIRED_JOBS[:-1]:
        matches = [job for job in jobs if job.get("name") == job_name]
        if not matches:
            problems.append(f"缺少必需 job：{job_name}（{key}）")
            continue
        bad = [
            job
            for job in matches
            if job.get("status") != "completed" or job.get("conclusion") != "success"
        ]
        if bad:
            job = bad[0]
            problems.append(
                f"必需 job 未成功：{job_name}（{key}，status={job.get('status')}，conclusion={job.get('conclusion')}）"
            )
    strict_name = REQUIRED_JOBS[-1][1]
    for job in jobs:
        if job.get("name") != strict_name:
            continue
        if job.get("status") != "completed" or job.get("conclusion") != "skipped":
            problems.append(
                f"严格 Windows 矩阵非正常 skipped（status={job.get('status')}，conclusion={job.get('conclusion')}）"
            )
            break
    for candidate_name in (CANDIDATE_BUILD_JOB, CANDIDATE_VERIFY_JOB):
        for job in jobs:
            if job.get("name") != candidate_name:
                continue
            if job.get("status") != "completed" or job.get("conclusion") != "skipped":
                problems.append(
                    f"非严格/常规 CI 不应运行候选 job：{candidate_name}"
                    f"（status={job.get('status')}，conclusion={job.get('conclusion')}）"
                )
                break
    return problems


def _run_summary(run: dict) -> dict:
    return {
        "id": run.get("id"),
        "run_attempt": run.get("run_attempt"),
        "event": run.get("event"),
        "status": run.get("status"),
        "conclusion": run.get("conclusion"),
        "head_branch": run.get("head_branch"),
        "html_url": run.get("html_url"),
    }


def _required_job_outcome(run: dict) -> tuple[list[str], list[str], list[str]]:
    """返回 (failed, missing, running) 三类必需 job 问题文本。"""
    failed: list[str] = []
    missing: list[str] = []
    running: list[str] = []
    jobs = [job for job in run.get("jobs", []) if isinstance(job, dict)]
    for key, job_name in REQUIRED_JOBS:
        matches = [job for job in jobs if job.get("name") == job_name]
        if not matches:
            missing.append(f"缺少必需 job：{job_name}（{key}）")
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
            running.append(
                f"必需 job 仍在运行或未完成：{job_name}（{key}，status={job.get('status')}）"
            )
        elif job.get("conclusion") == "skipped":
            missing.append(f"必需 job 被跳过：{job_name}（{key}）")
        else:
            failed.append(
                f"必需 job 未成功：{job_name}（{key}，conclusion={job.get('conclusion')}）"
            )
    return failed, missing, running


def _is_candidate_attempt(run: dict) -> bool:
    """实际候选尝试：出现候选 build/verify job 且至少一个不是正常 skipped。"""
    jobs = [job for job in run.get("jobs", []) if isinstance(job, dict)]
    matched = [
        job
        for job in jobs
        if job.get("name") in (CANDIDATE_BUILD_JOB, CANDIDATE_VERIFY_JOB)
    ]
    if not matched:
        return False
    return not all(
        job.get("status") == "completed" and job.get("conclusion") == "skipped"
        for job in matched
    )


def _evaluate_ci_runs(
    sha: str,
    runs: list[dict],
    *,
    repo: str | None = None,
    candidate_mode: bool = False,
) -> dict:
    """返回结构化判定（status: ok/missing/running/failed/api_error）。

    规则：
    - 可信来源 = 同仓库、同 SHA、同 ci.yml、head_repository 一致；外仓 fork PR 与无关 PR 忽略；
    - 完整证据 = 同一次运行（最新 attempt）Full gates、三端 Rust、严格 Windows 全部成功；
    - 较新的常规 nightly / 非严格 dispatch（仅 strict 正常 skipped）或 quick 成功不作废完整成功，
      也不能单独作证；较新的可信失败/未完成/异常缺 job 仍阻断；
    - 只有“完整证据已存在且唯一待定项是同 SHA 主线 push quick 进行中”才可 waitable；
    - candidate_mode 只从实际候选尝试（候选 build/verify 非 skipped）选择同一次严格完整成功 run；
      更晚的普通严格成功（候选 job skipped）不覆盖旧有效候选，较新实际候选失败/运行中及必要 CI
      失败仍阻断；没有任何实际候选尝试且只有普通严格成功时返回 missing。
    """
    empty = {
        "ok": False,
        "status": GATE_STATUS_API_ERROR,
        "problems": [],
        "waitable_quick": False,
        "candidate": None,
        "active_runs": [],
    }
    if not isinstance(repo, str) or not repo:
        return {
            **empty,
            "status": GATE_STATUS_API_ERROR,
            "problems": ["缺少可确认的仓库标识（repo），无法严格校验可信来源"],
        }

    malformed: list[str] = []
    trusted: list[dict] = []
    for run in runs:
        kind, detail = _classify_run(run, sha, repo)
        if kind == "malformed" and detail:
            malformed.append(detail)
        elif kind == "trusted" and isinstance(run, dict):
            trusted.append(run)
    if malformed:
        return {
            **empty,
            "status": GATE_STATUS_API_ERROR,
            "problems": malformed,
        }
    if not trusted:
        return {
            **empty,
            "status": GATE_STATUS_MISSING,
            "problems": [
                f"提交 {sha[:12]} 缺少同仓库同 SHA 的可信 ci.yml 运行记录"
                "（quick-only、外仓/无关 PR 或未确认来源记录不计为完整 CI 证据）"
            ],
        }

    candidate_attempts: list[dict] = []
    if candidate_mode:
        candidate_attempts = [
            run
            for run in trusted
            if run.get("event") == "workflow_dispatch" and _is_candidate_attempt(run)
        ]
        if not candidate_attempts:
            # 没有实际候选尝试：保留普通 CI 的失败/运行中/API 异常判定；仅普通严格成功时改报 missing。
            normal = _evaluate_ci_runs(sha, runs, repo=repo, candidate_mode=False)
            if normal.get("status") != GATE_STATUS_OK:
                return normal
            return {
                **empty,
                "status": GATE_STATUS_MISSING,
                "problems": [
                    f"提交 {sha[:12]} 只有普通严格 CI 成功记录（未传 candidate_tag，候选 build/verify 为 skipped/缺失）；"
                    "请用 candidate_tag 重跑一次 ci.yml 产出候选原包"
                ],
            }

    relevant = [run for run in trusted if run.get("event") in RELEVANT_EVENTS]
    candidate_source = candidate_attempts if candidate_mode else relevant
    candidates = [
        run
        for run in candidate_source
        if run.get("status") == "completed"
        and run.get("conclusion") == "success"
        and not _required_job_problems(run)
    ]
    if not candidates:
        if candidate_mode and candidate_attempts:
            newest_attempt = max(candidate_attempts, key=_run_recency_key)
            attempt_id = newest_attempt.get("id", "?")
            attempt_no = newest_attempt.get("run_attempt", "?")
            if newest_attempt.get("status") != "completed":
                return {
                    **empty,
                    "status": GATE_STATUS_RUNNING,
                    "problems": [
                        f"实际候选运行 #{attempt_id}（attempt {attempt_no}）仍在运行或未完成"
                        f"（status={newest_attempt.get('status')}）"
                    ],
                    "candidate": _run_summary(newest_attempt),
                    "active_runs": [_run_summary(newest_attempt)],
                }
            job_failed, job_missing, job_running = _required_job_outcome(newest_attempt)
            problems: list[str] = []
            if newest_attempt.get("conclusion") != "success":
                problems.append(
                    f"实际候选运行 #{attempt_id}（attempt {attempt_no}）未成功"
                    f"（conclusion={newest_attempt.get('conclusion')}）"
                )
            problems.extend(
                f"实际候选运行 #{attempt_id}（attempt {attempt_no}）未满足同次严格完整成功：{item}"
                for item in [*job_failed, *job_missing, *job_running]
            )
            if not problems:
                problems.append(f"实际候选运行 #{attempt_id}（attempt {attempt_no}）未提供同次严格完整成功记录")
            status = GATE_STATUS_RUNNING if job_running and not job_failed and not job_missing and newest_attempt.get("conclusion") == "success" else GATE_STATUS_FAILED
            result = {
                **empty,
                "status": status,
                "problems": problems,
                "candidate": _run_summary(newest_attempt),
            }
            if status == GATE_STATUS_RUNNING:
                result["active_runs"] = [_run_summary(newest_attempt)]
            return result
        unfinished = [run for run in trusted if run.get("status") != "completed"]
        if not relevant:
            if unfinished:
                problems = []
                for run in unfinished:
                    if _is_main_push_quick(run):
                        problems.append(
                            f"CI 运行 #{run.get('id', '?')}（event=push，主线快检）仍在运行或未完成"
                            f"（status={run.get('status')}）"
                        )
                    else:
                        problems.append(
                            f"CI 运行 #{run.get('id', '?')}（event={run.get('event')}）仍在运行或未完成"
                            f"（status={run.get('status')}）"
                        )
                return {
                    **empty,
                    "status": GATE_STATUS_RUNNING,
                    "problems": problems,
                    "active_runs": [_run_summary(run) for run in unfinished],
                }
            return {
                **empty,
                "status": GATE_STATUS_MISSING,
                "problems": [
                    f"提交 {sha[:12]} 缺少同仓库可信 ci.yml workflow_dispatch / schedule 运行记录"
                    "（quick-only push/PR 不计为完整 CI 证据）"
                ],
            }
        newest = max(relevant, key=_run_recency_key)
        newest_id = newest.get("id", "?")
        newest_attempt = newest.get("run_attempt", "?")
        prefix = (
            f"最新 CI 运行 #{newest_id}（event={newest.get('event')}，"
            f"attempt {newest_attempt}）"
        )
        if newest.get("status") != "completed":
            active = unfinished or [newest]
            problems = [
                f"最新 CI 运行 #{newest_id}（event={newest.get('event')}）仍在运行或未完成"
                f"（status={newest.get('status')}）"
            ]
            for run in active:
                if run is newest:
                    continue
                problems.append(
                    f"CI 运行 #{run.get('id', '?')}（event={run.get('event')}）仍在运行或未完成"
                    f"（status={run.get('status')}）"
                )
            return {
                **empty,
                "status": GATE_STATUS_RUNNING,
                "problems": problems,
                "active_runs": [_run_summary(run) for run in active],
            }
        job_failed, job_missing, job_running = _required_job_outcome(newest)
        problems: list[str] = []
        if newest.get("conclusion") != "success":
            problems.append(
                f"最新 CI 运行 #{newest_id}（event={newest.get('event')}，attempt {newest_attempt}）"
                f"未成功（conclusion={newest.get('conclusion')}）"
            )
        job_problems = [*job_failed, *job_missing, *job_running]
        problems.extend(f"{prefix}未满足同一次运行完整成功：{problem}" for problem in job_problems)
        if not problems:
            problems.append(f"最新 CI 运行 #{newest_id} 未提供可信的同次完整成功记录")
        if newest.get("conclusion") != "success" or job_failed:
            status = GATE_STATUS_FAILED
        elif job_running:
            status = GATE_STATUS_RUNNING
        else:
            status = GATE_STATUS_MISSING
        result = {
            **empty,
            "status": status,
            "problems": problems,
        }
        if status == GATE_STATUS_RUNNING:
            result["active_runs"] = [_run_summary(newest)]
        return result

    candidate = max(candidates, key=_run_recency_key)
    candidate_key = _run_recency_key(candidate)
    pending_quick: list[dict] = []
    other_running: list[str] = []
    active_runs: list[dict] = []
    failed_problems: list[str] = []
    for run in trusted:
        if run is candidate:
            continue
        status = run.get("status")
        run_id = run.get("id", "?")
        if status != "completed":
            active_runs.append(run)
            if _is_main_push_quick(run):
                pending_quick.append(run)
            else:
                other_running.append(
                    f"CI 运行 #{run_id}（event={run.get('event')}）仍在运行或未完成（status={status}）"
                )
            continue
        if _run_recency_key(run) <= candidate_key:
            # 较早的失败/成功均不覆盖较新的完整成功；较早进行中已在上方阻断。
            continue
        if run.get("conclusion") != "success":
            failed_problems.append(
                f"较新的 CI 运行 #{run_id}（event={run.get('event')}，attempt={run.get('run_attempt')}）"
                f"未成功（conclusion={run.get('conclusion')}），旧成功不能掩盖新失败"
            )
            continue
        if run.get("event") == "push":
            # 稍后成功的主线 quick 不作废已有完整成功，也不能单独作证。
            continue
        if (
            candidate_mode
            and not _is_candidate_attempt(run)
            and not _required_job_problems(run)
        ):
            # 较后的普通严格成功（候选 job 为 skipped）不覆盖也不作废旧的有效候选原包。
            continue
        nonstrict_problems = _nonstrict_success_problems(run)
        if nonstrict_problems:
            failed_problems.append(
                f"较新的 CI 运行 #{run_id}（event={run.get('event')}，attempt={run.get('run_attempt')}）"
                f"成功但不符合常规非严格跳过：{'；'.join(nonstrict_problems)}"
            )
        # 常规 nightly / 非严格 dispatch（仅 strict 正常 skipped/缺失）允许，且不能单独作证。

    pending_problems = [
        f"CI 运行 #{run.get('id', '?')}（event=push，主线快检）仍在运行或未完成（status={run.get('status')}）"
        for run in pending_quick
    ]
    if failed_problems:
        return {
            **empty,
            "status": GATE_STATUS_FAILED,
            "problems": [*failed_problems, *other_running, *pending_problems],
            "candidate": _run_summary(candidate),
            "active_runs": [_run_summary(run) for run in active_runs],
        }
    if other_running or pending_quick:
        waitable = bool(pending_quick) and not other_running
        return {
            **empty,
            "status": GATE_STATUS_RUNNING,
            "problems": [*other_running, *pending_problems],
            "waitable_quick": waitable,
            "candidate": _run_summary(candidate),
            "active_runs": [_run_summary(run) for run in active_runs],
        }
    return {
        "ok": True,
        "status": GATE_STATUS_OK,
        "problems": [],
        "waitable_quick": False,
        "candidate": _run_summary(candidate),
        "active_runs": [],
    }


def evaluate_ci_runs(
    sha: str,
    runs: list[dict],
    *,
    repo: str | None = None,
) -> tuple[bool, list[str]]:
    """纯规则判定：同一次可信 ci.yml 完整严格成功且不被较新的可信失败/未完成推翻。"""
    result = _evaluate_ci_runs(sha, runs, repo=repo)
    return bool(result.get("ok")), list(result.get("problems") or [])


def _base_gate_result(
    status: str,
    *,
    exit_code: int,
    tag: str | None,
    commit: str | None = None,
    repo: str | None = None,
    problems: list[str] | None = None,
    waitable_quick: bool = False,
    timed_out: bool = False,
    candidate: dict | None = None,
    active_runs: list[dict] | None = None,
    waited_quick: bool = False,
) -> dict:
    return {
        "schema": 1,
        "status": status,
        "ok": status == GATE_STATUS_OK,
        "may_trigger": status == GATE_STATUS_MISSING,
        "exit_code": exit_code,
        "tag": tag,
        "commit": commit,
        "repo": repo,
        "problems": list(problems or []),
        "waitable_quick": bool(waitable_quick),
        "timed_out": bool(timed_out),
        "waited_quick": bool(waited_quick),
        "candidate": candidate,
        "active_runs": list(active_runs or []),
    }


def _emit_gate_result(payload: dict, *, json_output: bool) -> int:
    code = int(payload["exit_code"])
    if json_output:
        print(json.dumps(payload, ensure_ascii=False, sort_keys=True))
        return code
    status = payload["status"]
    tag = payload.get("tag")
    sha = payload.get("commit")
    problems = payload.get("problems") or []
    if status == GATE_STATUS_OK:
        cand = payload.get("candidate") or {}
        attempts_note = f"，attempt {cand.get('run_attempt')}" if cand.get("run_attempt") else ""
        waited_note = "；已限时复查主线 push 快检完成" if payload.get("waited_quick") else ""
        print(
            f"✓ 提交 {sha} 具备同仓库同 SHA 的可信 ci.yml 完整成功记录"
            f"（tag={tag}，运行 #{cand.get('id')}{attempts_note}，"
            f"event={cand.get('event')}{waited_note}）："
        )
        for key, job_name in REQUIRED_JOBS:
            print(f"  ✓ {key}: {job_name}")
        url = cand.get("html_url")
        if isinstance(url, str) and url:
            print(f"  运行记录：{url}（允许局部重试，已按最新 attempt 校验全部 5 个必需 job）")
        return code
    if status == GATE_STATUS_USAGE_ERROR:
        for problem in problems:
            print(f"✗ {problem}", file=sys.stderr)
        return code
    if status == GATE_STATUS_API_ERROR:
        print(f"✗ release_ci_gate 接口异常（tag={tag}，不据此触发 CI）：", file=sys.stderr)
        for problem in problems:
            print(f"  - {problem}", file=sys.stderr)
        return code
    # missing / running / failed：保留原有失败提示格式。
    if isinstance(tag, str) and isinstance(sha, str):
        _print_gate_failure(tag, sha, problems)
    else:
        for problem in problems:
            print(f"✗ {problem}", file=sys.stderr)
    return code


def _print_gate_failure(tag: str, sha: str, problems: list[str], *, waited_timeout: str | None = None) -> None:
    print(f"✗ 提交 {sha} 未具备发版所需的可信 CI 完整成功记录（tag={tag}）：", file=sys.stderr)
    for problem in problems:
        print(f"  - {problem}", file=sys.stderr)
    if waited_timeout is not None:
        print(f"  - {waited_timeout}", file=sys.stderr)
    print(APPROVED_RUN_HINT, file=sys.stderr)
    print(f"  {RUN_HINT_CMD}", file=sys.stderr)
    print(
        "  # 合入前可在目标分支/标签上手动 dispatch；日常 push/PR 仍只跑轻量快检。",
        file=sys.stderr,
    )
    print(f"  python3 scripts/release_ci_gate.py --tag {tag} --commit {sha}", file=sys.stderr)


def run_gate(
    tag_raw: str,
    *,
    commit: str = "HEAD",
    runner=run_command,
    root: Path = ROOT,
    repo: str | None = None,
    wait_quick_seconds: int = 0,
    clock=time.monotonic,
    sleeper=time.sleep,
    json_output: bool = False,
    candidate_mode: bool = False,
) -> int:
    tag = release_verify.normalize_tag(tag_raw)
    if tag is None:
        return _emit_gate_result(
            _base_gate_result(
                GATE_STATUS_USAGE_ERROR,
                exit_code=2,
                tag=tag_raw,
                problems=[f"非法版本标签：{tag_raw!r}（示例：v1.2.3）"],
            ),
            json_output=json_output,
        )
    if wait_quick_seconds < 0:
        return _emit_gate_result(
            _base_gate_result(
                GATE_STATUS_USAGE_ERROR,
                exit_code=2,
                tag=tag,
                problems=["--wait-quick-seconds 不能为负数"],
            ),
            json_output=json_output,
        )
    try:
        sha = resolve_commit(commit, root)
        version = workspace_version_at(sha, root)
    except GateError as exc:
        return _emit_gate_result(
            _base_gate_result(
                GATE_STATUS_USAGE_ERROR,
                exit_code=1,
                tag=tag,
                problems=[str(exc)],
            ),
            json_output=json_output,
        )
    expected_tag = f"v{version}"
    if tag != expected_tag:
        return _emit_gate_result(
            _base_gate_result(
                GATE_STATUS_USAGE_ERROR,
                exit_code=1,
                tag=tag,
                commit=sha,
                problems=[
                    f"错版：标签 {tag} 与提交 {sha[:12]} 的 Cargo.toml 版本 {expected_tag} 不一致"
                ],
            ),
            json_output=json_output,
        )

    try:
        repo_slug = resolve_repo(repo, runner=runner, root=root)
    except GateInputError as exc:
        return _emit_gate_result(
            _base_gate_result(
                GATE_STATUS_USAGE_ERROR,
                exit_code=1,
                tag=tag,
                commit=sha,
                problems=[str(exc)],
            ),
            json_output=json_output,
        )
    except GateError as exc:
        return _emit_gate_result(
            _base_gate_result(
                GATE_STATUS_API_ERROR,
                exit_code=1,
                tag=tag,
                commit=sha,
                problems=[str(exc)],
            ),
            json_output=json_output,
        )

    deadline = clock() + max(0, wait_quick_seconds)
    waited = False
    while True:
        try:
            runs = fetch_ci_runs(sha, repo=repo_slug, runner=runner, root=root)
        except GateError as exc:
            return _emit_gate_result(
                _base_gate_result(
                    GATE_STATUS_API_ERROR,
                    exit_code=1,
                    tag=tag,
                    commit=sha,
                    repo=repo_slug,
                    problems=[str(exc)],
                ),
                json_output=json_output,
            )
        evaluation = _evaluate_ci_runs(
            sha, runs, repo=repo_slug, candidate_mode=candidate_mode
        )
        status = evaluation["status"]
        common = {
            "tag": tag,
            "commit": sha,
            "repo": repo_slug,
            "problems": evaluation.get("problems") or [],
            "waitable_quick": bool(evaluation.get("waitable_quick")),
            "candidate": evaluation.get("candidate"),
            "active_runs": evaluation.get("active_runs") or [],
            "waited_quick": waited,
        }
        if status == GATE_STATUS_OK:
            return _emit_gate_result(
                _base_gate_result(GATE_STATUS_OK, exit_code=0, **common),
                json_output=json_output,
            )
        if status == GATE_STATUS_RUNNING and common["waitable_quick"] and wait_quick_seconds > 0:
            remaining = deadline - clock()
            if remaining > 0:
                wait_for = min(QUICK_WAIT_POLL_SECONDS, remaining)
                print(
                    f"⏳ 同 SHA 主线 push 快检仍在运行，等待完成后复查（剩余 {remaining:.0f}s，最多 {wait_quick_seconds}s）...",
                    file=sys.stderr,
                )
                waited = True
                sleeper(wait_for)
                continue
            timeout_msg = (
                f"等待同 SHA 主线 push 快检完成超时（上限 {wait_quick_seconds}s），超时仍拒绝发版"
            )
            return _emit_gate_result(
                _base_gate_result(
                    GATE_STATUS_RUNNING,
                    exit_code=1,
                    timed_out=True,
                    **{**common, "problems": [*common["problems"], timeout_msg]},
                ),
                json_output=json_output,
            )
        return _emit_gate_result(
            _base_gate_result(status, exit_code=1, **common),
            json_output=json_output,
        )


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
    push_pr_cond = "if: ${{ github.event_name == 'push' || github.event_name == 'pull_request' }}"
    if ci_text.count(push_pr_cond) < 2:
        problems.append(
            "ci.yml quick 与 Linux compile check 都必须由 push/PR 无条件触发（日常轻检与必过编译快检）"
        )
    if "continue-on-error" in ci_text:
        problems.append("ci.yml 不得用 continue-on-error 软跳过必过检查")
    if "name: Linux compile check" not in ci_text:
        problems.append("ci.yml 缺少固定稳定 job 名 Linux compile check（PR 必过 Linux 真实编译快检）")
    if "cargo check --profile quick --locked --workspace --all-targets" not in ci_text:
        problems.append("ci.yml 的 Linux compile check 必须真实编译 workspace/all-targets（--profile quick --locked）")
    if "paths:" in ci_text:
        problems.append("ci.yml 不得用 paths 路径过滤跳过必过编译快检")
    if "name: Linux candidate build (x86_64)" not in ci_text or "name: Linux candidate clean cold start" not in ci_text:
        problems.append("ci.yml 缺少候选 Linux 构建/干净冷启动 job")
    if "scripts/package_linux_release.sh" not in ci_text:
        problems.append("ci.yml 候选 Linux 构建必须复用 scripts/package_linux_release.sh")
    if "release-candidate-linux" not in ci_text or "release-candidate-manifest" not in ci_text:
        problems.append("ci.yml 候选构建必须上传原包与 manifest artifact")
    if "container: ubuntu:22.04" not in ci_text:
        problems.append("ci.yml 候选干净冷启动 job 必须在独立干净容器运行")

    def _job_block(text: str, job_id: str) -> str:
        match = re.search(rf"(?ms)^  {re.escape(job_id)}:\n(.*?)(?=^  [A-Za-z0-9_-]+:\n|\Z)", text)
        return match.group(1) if match else ""

    candidate_block = _job_block(ci_text, "linux-candidate-build")
    if not candidate_block or "needs:" in candidate_block:
        problems.append("Linux candidate build 必须与其他完整 CI job 独立并行（无 needs）")
    if (
        "if: ${{ github.event_name == 'workflow_dispatch' && github.event.inputs.candidate_tag != '' }}"
        not in candidate_block
    ):
        problems.append("Linux candidate build 必须仅在显式 candidate_tag 的手动 workflow_dispatch 候选运行执行")
    if "cargo build" in candidate_block:
        problems.append("Linux candidate build 应复用 scripts/package_linux_release.sh 而非内联重复构建")
    clean_block = _job_block(ci_text, "linux-candidate-verify")
    if not clean_block or "actions/checkout" in clean_block:
        problems.append("Linux candidate clean cold start 不得 checkout 源码/继承构建目录")
    if clean_block and re.search(r"\bcargo\b|\brustc\b|\bnpm\b", clean_block):
        problems.append("Linux candidate clean cold start 不得安装/调用 Rust 或 Node 构建工具")
    if clean_block and "shell: bash" not in clean_block:
        problems.append("Linux candidate clean cold start 含 pipefail 的步骤必须显式 shell: bash")
    for dep in ("fonts-dejavu-core", "fontconfig", "xauth", "x11-apps"):
        if dep not in ci_text:
            problems.append(f"Linux candidate clean cold start 缺少字体/X11 运行时依赖声明：{dep}")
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
    if "${test_exit}" not in ci_text or "${check_exit}" not in ci_text:
        problems.append("ci.yml Mac Bash 3.2 中文标点前的退出码必须用 ${var} 显式大括号")
    if "Real GUI Matrix Gate (Windows, strict, manual)" not in ci_text:
        problems.append("ci.yml 缺少严格 Windows 真机矩阵 job（release 可信证据必需）")

    if re.search(r"^\s*uses:\s*\./\.github/workflows/ci\.yml\s*$", release_text, re.MULTILINE):
        problems.append("release.yml 不得再 workflow_call 调用 ci.yml（会重复执行完整 CI）")
    if "release_ci_gate.py" not in release_text:
        problems.append("release.yml 必须用 release_ci_gate.py 校验同仓同 SHA 可信 CI 证据")
    if "--commit" not in release_text or "--tag" not in release_text:
        problems.append("release.yml 必须把 --tag 与 --commit 传给 release_ci_gate.py")
    if "--wait-quick-seconds" not in release_text:
        problems.append("release.yml 必须为同 SHA 主线临时进行中的 push 快检开启限时复查（--wait-quick-seconds）")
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
    if re.search(r"(?m)^\s*(?:-\s*)?.*\bcargo\s+(?:build|check|test)\b", release_text):
        problems.append("release.yml Linux 发布环节不得编译（必须消费候选阶段唯一一次构建的原包）")
    if "scripts/release_candidate.py" not in release_text:
        problems.append("release.yml Linux 发布环节必须用 release_candidate.py 校验并取用同一候选原包")
    if "scripts/release_candidate.py --self-test" not in release_text:
        problems.append("release.yml hygiene 自测清单必须包含 release_candidate.py --self-test")
    if "release-candidate-linux" in release_text and "gh run download" in release_text:
        problems.append("release.yml 不得自行下载候选 artifact（由 release_candidate.py 统一校验来源/SHA）")
    if "secrets." in ci_text:
        problems.append("ci.yml 构建/PR 阶段不得使用正式发布凭据（secrets.*）")
    if "contents: write" in ci_text or "contents: write" in release_text:
        problems.append("ci.yml/release.yml 不得声明 contents: write")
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
    head_branch: str = "main",
    attempt_jobs: dict[int, list[dict]] | None = None,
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
        "head_branch": head_branch,
        "html_url": f"https://github.com/{repo}/actions/runs/{run_id}",
        "jobs": jobs,
    }
    if attempt_jobs is not None:
        run["attempt_jobs"] = attempt_jobs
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
            attempt_jobs = fixture.get("attempt_jobs")
            if isinstance(attempt_jobs, dict):
                return RunResult(0, json.dumps({"jobs": attempt_jobs.get(attempt, [])}), "")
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
        # 14. 较新的常规 nightly / 非严格 dispatch（仅 strict 正常 skipped/缺失）不作废完整成功，也不能单独作证。
        run_case(
            "较新手动运行仅 strict 正常 skipped 不作废完整成功",
            [
                _make_run(47, sha, updated_at="2026-12-01T00:00:00Z"),
                _make_run(48, sha, missing=(strict_name,), updated_at="2026-12-01T03:00:00Z"),
            ],
            expect_ok=True,
        )
        run_case(
            "较新手动运行 strict 显式 skipped 不作废完整成功",
            [
                _make_run(47, sha, updated_at="2026-12-01T00:00:00Z"),
                _make_run(
                    48,
                    sha,
                    overrides={strict_name: {"conclusion": "skipped"}},
                    updated_at="2026-12-01T03:00:00Z",
                ),
            ],
            expect_ok=True,
        )
        run_case(
            "较新非严格运行实际执行了候选 job 被拒绝（候选运行缺严格检查）",
            [
                _make_run(47, sha, updated_at="2026-12-01T00:00:00Z"),
                _make_run(
                    48,
                    sha,
                    overrides={strict_name: {"conclusion": "skipped"}},
                    extra_jobs=[
                        {"name": CANDIDATE_BUILD_JOB, "status": "completed", "conclusion": "success"},
                        {"name": CANDIDATE_VERIFY_JOB, "status": "completed", "conclusion": "success"},
                    ],
                    updated_at="2026-12-01T03:00:00Z",
                ),
            ],
        )
        run_case(
            "较新普通手动 CI 候选 job 正常 skipped 不作废完整成功",
            [
                _make_run(47, sha, updated_at="2026-12-01T00:00:00Z"),
                _make_run(
                    48,
                    sha,
                    overrides={strict_name: {"conclusion": "skipped"}},
                    extra_jobs=[
                        {"name": CANDIDATE_BUILD_JOB, "status": "completed", "conclusion": "skipped"},
                        {"name": CANDIDATE_VERIFY_JOB, "status": "completed", "conclusion": "skipped"},
                    ],
                    updated_at="2026-12-01T03:00:00Z",
                ),
            ],
            expect_ok=True,
        )
        # 15. 较新的夜间 schedule 成功（无严格 Windows）不作废已有完整成功，也不能单独作证。
        run_case(
            "较新夜间 schedule 成功缺严格 Windows 不作废完整成功",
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
            expect_ok=True,
        )
        run_case(
            "仅手动非严格 dispatch（无 strict）不能单独作证",
            [_make_run(51, sha, missing=(strict_name,))],
        )
        run_case(
            "较新手动成功但 Full gates 异常跳过被拒绝",
            [
                _make_run(52, sha, updated_at="2026-12-01T00:00:00Z"),
                _make_run(
                    53,
                    sha,
                    missing=(strict_name,),
                    overrides={
                        "Full gates (check.py --full, CI-safe matrix)": {"conclusion": "skipped"}
                    },
                    updated_at="2026-12-01T03:00:00Z",
                ),
            ],
        )
        run_case(
            "较新 schedule 成功但缺 Full gates 被拒绝",
            [
                _make_run(54, sha, updated_at="2026-12-01T00:00:00Z"),
                _make_run(
                    55,
                    sha,
                    "schedule",
                    missing=(strict_name, "Full gates (check.py --full, CI-safe matrix)"),
                    updated_at="2026-12-01T03:00:00Z",
                ),
            ],
        )
        # 15b. 外仓 fork PR 与无关 PR：不作证也不误拦。
        fork_pr_fail = _make_run(
            104,
            sha,
            "pull_request",
            conclusion="failure",
            head_repo="bob/fullfold",
            missing=tuple(name for _, name in REQUIRED_JOBS),
            extra_jobs=[
                {"name": "Quick checks (dev)", "status": "completed", "conclusion": "failure"}
            ],
            updated_at="2026-12-01T04:00:00Z",
        )
        fork_pr_running = _make_run(
            105,
            sha,
            "pull_request",
            status="in_progress",
            conclusion=None,
            head_repo="bob/fullfold",
            updated_at="2026-12-01T04:10:00Z",
        )
        run_case(
            "外仓 fork PR 失败不误拦已有完整成功",
            [_make_run(103, sha, updated_at="2026-12-01T00:00:00Z"), fork_pr_fail],
            expect_ok=True,
        )
        run_case(
            "外仓 fork PR 进行中不误拦已有完整成功",
            [_make_run(103, sha, updated_at="2026-12-01T00:00:00Z"), fork_pr_running],
            expect_ok=True,
        )
        same_repo_pr_fail = _make_run(
            106,
            sha,
            "pull_request",
            conclusion="failure",
            missing=tuple(name for _, name in REQUIRED_JOBS),
            extra_jobs=[
                {"name": "Quick checks (dev)", "status": "completed", "conclusion": "failure"}
            ],
            updated_at="2026-12-01T04:20:00Z",
        )
        same_repo_pr_running = _make_run(
            107,
            sha,
            "pull_request",
            status="in_progress",
            conclusion=None,
            updated_at="2026-12-01T04:30:00Z",
        )
        run_case(
            "无关 PR 失败不误拦已有完整成功",
            [_make_run(103, sha, updated_at="2026-12-01T00:00:00Z"), same_repo_pr_fail],
            expect_ok=True,
        )
        run_case(
            "无关 PR 进行中不误拦已有完整成功",
            [_make_run(103, sha, updated_at="2026-12-01T00:00:00Z"), same_repo_pr_running],
            expect_ok=True,
        )
        run_case(
            "外仓 fork PR 完整成功不能单独作证",
            [_make_run(108, sha, "workflow_dispatch", head_repo="bob/fullfold")],
        )
        run_case(
            "无关 PR 完整成功不能单独作证",
            [_make_run(109, sha, "pull_request")],
        )
        # 15c. 未确认字段 / 缺 job 不能冒充成功；不可信来源字段异常 fail-closed。
        missing_head_repo = _make_run(110, sha)
        del missing_head_repo["head_repository"]
        run_case("缺少 head_repository 不能冒充成功", [missing_head_repo])
        missing_repository = _make_run(111, sha)
        del missing_repository["repository"]
        run_case("缺少 repository 不能冒充成功", [missing_repository])
        missing_conclusion = _make_run(112, sha)
        del missing_conclusion["conclusion"]
        run_case("缺少 conclusion 不能冒充成功", [missing_conclusion])
        missing_jobs_field = _make_run(113, sha)
        del missing_jobs_field["jobs"]
        run_case("缺少 jobs 字段不能冒充成功", [missing_jobs_field])
        missing_head_sha = _make_run(116, sha)
        del missing_head_sha["head_sha"]
        run_case("缺少 head_sha 不能冒充成功", [missing_head_sha])
        bad_job = _make_run(114, sha)
        for job in bad_job["jobs"]:
            if job["name"] == strict_name:
                del job["conclusion"]
        run_case("必需 job 缺少 conclusion 不能冒充成功", [bad_job])
        push_bad_branch = _make_run(115, sha, "push", head_branch="")
        run_case("push 缺 head_branch 不能作为主线快检", [push_bad_branch])
        # 15d. 多次 attempt 时序：updated_at 优先；attempt 2 以最新 attempt 为准。
        run_case(
            "attempt 重试后较新 updated_at 成功覆盖较早失败",
            [
                _make_run(
                    200,
                    sha,
                    run_attempt=2,
                    created_at="2026-12-01T00:00:00Z",
                    run_started_at="2026-12-01T04:00:00Z",
                    updated_at="2026-12-01T05:00:00Z",
                ),
                _make_run(
                    201,
                    sha,
                    conclusion="failure",
                    overrides={strict_name: {"conclusion": "failure"}},
                    created_at="2026-12-01T03:00:00Z",
                    updated_at="2026-12-01T03:30:00Z",
                ),
            ],
            expect_ok=True,
        )
        run_case(
            "较新 attempt 失败按 updated_at 阻断较早成功",
            [
                _make_run(
                    202,
                    sha,
                    created_at="2026-12-01T00:00:00Z",
                    updated_at="2026-12-01T05:00:00Z",
                ),
                _make_run(
                    203,
                    sha,
                    conclusion="failure",
                    overrides={strict_name: {"conclusion": "failure"}},
                    created_at="2026-12-01T04:00:00Z",
                    updated_at="2026-12-01T06:00:00Z",
                ),
            ],
        )
        success_jobs = [
            {"name": name, "status": "completed", "conclusion": "success"}
            for _, name in REQUIRED_JOBS
        ]
        attempt_bad_jobs = [
            {
                "name": name,
                "status": "completed",
                "conclusion": "skipped" if name == strict_name else "success",
            }
            for _, name in REQUIRED_JOBS
        ]
        run_case(
            "同 run 最新 attempt 2 跳过 strict 不能用 attempt 1 成功冒充",
            [
                _make_run(
                    204,
                    sha,
                    run_attempt=2,
                    attempt_jobs={1: success_jobs, 2: attempt_bad_jobs},
                )
            ],
            expect_endpoint="/actions/runs/204/attempts/2/jobs",
        )
        run_case(
            "同 run 最新 attempt 2 成功覆盖 attempt 1 失败",
            [
                _make_run(
                    205,
                    sha,
                    run_attempt=2,
                    attempt_jobs={1: attempt_bad_jobs, 2: success_jobs},
                )
            ],
            expect_ok=True,
            expect_endpoint="/actions/runs/205/attempts/2/jobs",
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

        # 21b. 同 SHA 主线 push quick 临时进行中：发布 workflow 限时复查，超时/失败/API 异常仍拒绝。
        strict_ok = _make_run(300, sha, updated_at="2026-12-01T00:00:00Z")
        push_in_progress = _make_run(
            301,
            sha,
            "push",
            status="in_progress",
            conclusion=None,
            missing=tuple(name for _, name in REQUIRED_JOBS),
            extra_jobs=[
                {"name": "Quick checks (dev)", "status": "in_progress", "conclusion": None}
            ],
            updated_at="2026-12-01T01:00:00Z",
        )
        push_success = _make_run(
            301,
            sha,
            "push",
            missing=tuple(name for _, name in REQUIRED_JOBS),
            extra_jobs=[
                {"name": "Quick checks (dev)", "status": "completed", "conclusion": "success"}
            ],
            updated_at="2026-12-01T01:01:00Z",
        )
        push_failure = _make_run(
            301,
            sha,
            "push",
            conclusion="failure",
            missing=tuple(name for _, name in REQUIRED_JOBS),
            extra_jobs=[
                {"name": "Quick checks (dev)", "status": "completed", "conclusion": "failure"}
            ],
            updated_at="2026-12-01T01:01:00Z",
        )
        schedule_in_progress = _make_run(
            302,
            sha,
            "schedule",
            status="in_progress",
            conclusion=None,
            missing=(strict_name,),
            overrides={
                name: {"status": "completed", "conclusion": "success"}
                for _, name in REQUIRED_JOBS[:-1]
            },
            updated_at="2026-12-01T02:00:00Z",
        )

        def stateful_runner(state: dict, *, fail_runs_after: int | None = None):
            calls = {"runs": 0}

            def runner(cmd: list[str], *, cwd=None) -> RunResult:
                if len(cmd) < 3 or cmd[0] != "gh" or cmd[1] != "api":
                    return RunResult(1, "", "unexpected command")
                endpoint = cmd[2]
                if "/actions/workflows/ci.yml/runs" in endpoint:
                    calls["runs"] += 1
                    if fail_runs_after is not None and calls["runs"] > fail_runs_after:
                        return RunResult(1, "", "late api failure")
                    return RunResult(0, json.dumps({"workflow_runs": state["runs"]}), "")
                match = re.search(r"/actions/runs/(\d+)/attempts/(\d+)/jobs", endpoint)
                if match:
                    run_id = int(match.group(1))
                    fixture = next((r for r in state["runs"] if r.get("id") == run_id), None)
                    jobs = fixture.get("jobs", []) if fixture else []
                    return RunResult(0, json.dumps({"jobs": jobs}), "")
                return RunResult(1, "", "unknown endpoint")

            return runner

        def wait_case(
            name: str,
            before: list[dict],
            after: list[dict] | None,
            *,
            wait: int = 10,
            expect_ok: bool = False,
            expect_timeout: bool = False,
            expect_error_substr: str | None = None,
            expect_sleep: bool | None = None,
            fail_after_first_fetch: bool = False,
        ) -> None:
            state = {"runs": list(before), "now": 0.0, "sleeps": []}

            def clock() -> float:
                return state["now"]

            def sleeper(seconds: float) -> None:
                state["sleeps"].append(seconds)
                state["now"] += seconds
                if after is not None:
                    state["runs"] = list(after)

            runner = stateful_runner(
                state, fail_runs_after=1 if fail_after_first_fetch else None
            )
            out, err = io.StringIO(), io.StringIO()
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                code = run_gate(
                    "v1.2.3",
                    commit="HEAD",
                    runner=runner,
                    root=root,
                    repo="alice/fullfold",
                    wait_quick_seconds=wait,
                    clock=clock,
                    sleeper=sleeper,
                )
            ok = (code == 0) == expect_ok
            if expect_timeout:
                ok = ok and "超时" in err.getvalue()
            if expect_error_substr is not None:
                ok = ok and expect_error_substr in err.getvalue()
            if expect_sleep is not None:
                ok = ok and (bool(state["sleeps"]) == expect_sleep)
            expect(name, ok)

        wait_case(
            "主线 push 快检临时进行中：限时复查到成功放行",
            [strict_ok, push_in_progress],
            [strict_ok, push_success],
            expect_ok=True,
            expect_sleep=True,
        )
        wait_case(
            "主线 push 快检等待超时仍拒绝（禁止直接忽略）",
            [strict_ok, push_in_progress],
            None,
            expect_timeout=True,
            expect_sleep=True,
        )
        wait_case(
            "主线 push 快检等待后失败仍拒绝",
            [strict_ok, push_in_progress],
            [strict_ok, push_failure],
            expect_error_substr="未成功",
            expect_sleep=True,
        )
        wait_case(
            "主线 push 快检复查时 API 异常仍拒绝",
            [strict_ok, push_in_progress],
            [strict_ok, push_success],
            fail_after_first_fetch=True,
            expect_error_substr="查询 GitHub Actions CI 运行失败",
            expect_sleep=True,
        )
        wait_case(
            "未开启复查时主线 push 快检进行中直接拒绝",
            [strict_ok, push_in_progress],
            None,
            wait=0,
            expect_sleep=False,
        )
        wait_case(
            "schedule 进行中不属主线 quick 复查范围，直接拒绝",
            [strict_ok, schedule_in_progress],
            [strict_ok, push_success],
            expect_sleep=False,
        )
        wait_case(
            "无完整严格证据时 busy quick 也不等待",
            [push_in_progress],
            [push_success],
            expect_sleep=False,
        )

        # 21c. 分页完整性：所有页都必须读到；任何一页失败/超上限都不静默漏验。
        def paged_runner(
            runs_data: list[dict],
            *,
            fail_runs_page: int | None = None,
            fail_jobs_page: int | None = None,
            calls: list[list[str]] | None = None,
        ):
            def runner(cmd: list[str], *, cwd=None) -> RunResult:
                if calls is not None:
                    calls.append(cmd)
                if len(cmd) < 3 or cmd[0] != "gh" or cmd[1] != "api":
                    return RunResult(1, "", "unexpected command")
                endpoint = cmd[2]
                parsed = urlparse(endpoint)
                qs = parse_qs(parsed.query)
                page = int(qs.get("page", ["1"])[0])
                per_page = int(qs.get("per_page", ["100"])[0])
                if "/actions/workflows/ci.yml/runs" in endpoint:
                    if fail_runs_page == page:
                        return RunResult(1, "", "runs page failure")
                    chunk = runs_data[(page - 1) * per_page : page * per_page]
                    return RunResult(0, json.dumps({"workflow_runs": chunk}), "")
                match = re.search(r"/actions/runs/(\d+)/attempts/(\d+)/jobs", endpoint)
                if match:
                    if fail_jobs_page == page:
                        return RunResult(1, "", "jobs page failure")
                    run_id = int(match.group(1))
                    fixture = next((r for r in runs_data if r.get("id") == run_id), None)
                    jobs = fixture.get("jobs", []) if fixture else []
                    chunk = jobs[(page - 1) * per_page : page * per_page]
                    return RunResult(0, json.dumps({"jobs": chunk}), "")
                return RunResult(1, "", "unknown endpoint")

            return runner

        page_strict = _make_run(400, sha, updated_at="2026-12-01T00:00:00Z")
        page_newer_fail = _make_run(
            401,
            sha,
            conclusion="failure",
            overrides={strict_name: {"conclusion": "failure"}},
            updated_at="2026-12-01T02:00:00Z",
        )
        page_calls: list[list[str]] = []
        paged_fetched = fetch_ci_runs(
            sha,
            repo="alice/fullfold",
            runner=paged_runner(
                [page_strict, page_newer_fail], calls=page_calls
            ),
            root=root,
            page_size=1,
        )
        paged_ok, _ = evaluate_ci_runs(sha, paged_fetched, repo="alice/fullfold")
        requested_pages = [
            parse_qs(urlparse(call[2]).query).get("page", [""])[0]
            for call in page_calls
            if "/actions/workflows/ci.yml/runs" in call[2]
        ]
        expect(
            "运行列表分页完整：第 2 页较新失败不被漏掉",
            len(paged_fetched) == 2 and not paged_ok and "2" in requested_pages and "3" in requested_pages,
        )
        jobs_fetched = fetch_ci_runs(
            sha,
            repo="alice/fullfold",
            runner=paged_runner([page_strict]),
            root=root,
            page_size=2,
        )
        jobs_paged_ok, _ = evaluate_ci_runs(sha, jobs_fetched, repo="alice/fullfold")
        expect(
            "jobs 分页完整：5 个必需 job 跨 3 页仍能同次匹配",
            jobs_paged_ok and len(jobs_fetched) == 1 and len(jobs_fetched[0]["jobs"]) == 5,
        )
        runs_page_failed = False
        try:
            fetch_ci_runs(
                sha,
                repo="alice/fullfold",
                runner=paged_runner([page_strict, page_newer_fail], fail_runs_page=2),
                root=root,
                page_size=1,
            )
        except GateError:
            runs_page_failed = True
        expect("运行列表第 2 页 API 失败拒绝而非静默截断", runs_page_failed)
        jobs_page_failed = False
        try:
            fetch_ci_runs(
                sha,
                repo="alice/fullfold",
                runner=paged_runner([page_strict], fail_jobs_page=2),
                root=root,
                page_size=2,
            )
        except GateError:
            jobs_page_failed = True
        expect("jobs 第 2 页 API 失败拒绝而非静默漏验", jobs_page_failed)
        page_capped = False
        try:
            fetch_ci_runs(
                sha,
                repo="alice/fullfold",
                runner=paged_runner([page_strict, page_newer_fail]),
                root=root,
                page_size=1,
                max_pages=2,
            )
        except GateError:
            page_capped = True
        expect("分页超过上限拒绝而非静默漏验", page_capped)

        # 21d. --json 机器可读结果：ok/missing/running/failed/api_error/usage_error。
        def json_case(
            name: str,
            runs: list[dict],
            *,
            tag: str = "v1.2.3",
            api_fail: bool = False,
            jobs_fail_for: int | None = None,
            runs_bad_json: bool = False,
            jobs_bad_json_for: int | None = None,
            expect_exit: int,
            expect_status: str,
            check=None,
            candidate_mode: bool = False,
        ) -> None:
            runner, _calls = _fake_gh(
                runs,
                api_fail=api_fail,
                jobs_fail_for=jobs_fail_for,
                runs_bad_json=runs_bad_json,
                jobs_bad_json_for=jobs_bad_json_for,
            )
            out, err = io.StringIO(), io.StringIO()
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                code = run_gate(
                    tag,
                    commit="HEAD",
                    runner=runner,
                    root=root,
                    repo="alice/fullfold",
                    json_output=True,
                    candidate_mode=candidate_mode,
                )
            try:
                payload = json.loads(out.getvalue())
            except json.JSONDecodeError:
                payload = None
            ok = (
                isinstance(payload, dict)
                and code == expect_exit
                and payload.get("schema") == 1
                and payload.get("status") == expect_status
                and payload.get("exit_code") == code
                and payload.get("ok") is (expect_status == GATE_STATUS_OK)
                and payload.get("may_trigger") is (expect_status == GATE_STATUS_MISSING)
                and isinstance(payload.get("problems"), list)
                and isinstance(payload.get("active_runs"), list)
            )
            if check is not None and isinstance(payload, dict):
                ok = ok and bool(check(payload))
            expect(name, ok)

        json_case(
            "JSON ok：完整严格成功",
            [_make_run(90, sha)],
            expect_exit=0,
            expect_status=GATE_STATUS_OK,
            check=lambda p: (p.get("candidate") or {}).get("id") == 90,
        )
        json_case(
            "JSON missing：无运行 / 仅非严格运行",
            [],
            expect_exit=1,
            expect_status=GATE_STATUS_MISSING,
        )
        json_case(
            "JSON missing：schedule 缺严格 Windows 不得冒充完整",
            [_make_run(91, sha, "schedule", missing=(strict_name,))],
            expect_exit=1,
            expect_status=GATE_STATUS_MISSING,
        )
        candidate_jobs_ok = [
            {"name": CANDIDATE_BUILD_JOB, "status": "completed", "conclusion": "success"},
            {"name": CANDIDATE_VERIFY_JOB, "status": "completed", "conclusion": "success"},
        ]
        candidate_jobs_skipped = [
            {"name": CANDIDATE_BUILD_JOB, "status": "completed", "conclusion": "skipped"},
            {"name": CANDIDATE_VERIFY_JOB, "status": "completed", "conclusion": "skipped"},
        ]
        json_case(
            "候选模式回归：较新普通严格 CI（候选 skipped）不覆盖旧有效候选",
            [
                _make_run(93, sha, extra_jobs=candidate_jobs_ok, updated_at="2026-01-01T00:00:00Z"),
                _make_run(94, sha, extra_jobs=candidate_jobs_skipped, updated_at="2026-01-02T00:00:00Z"),
            ],
            expect_exit=0,
            expect_status=GATE_STATUS_OK,
            check=lambda p: (p.get("candidate") or {}).get("id") == 93,
            candidate_mode=True,
        )
        json_case(
            "候选模式回归：只有普通严格成功（候选 skipped）返回 missing",
            [_make_run(95, sha, extra_jobs=candidate_jobs_skipped)],
            expect_exit=1,
            expect_status=GATE_STATUS_MISSING,
            check=lambda p: any("candidate_tag" in item for item in p.get("problems") or []),
            candidate_mode=True,
        )
        json_case(
            "JSON running：主线 push 快检进行中且已有完整证据",
            [strict_ok, push_in_progress],
            expect_exit=1,
            expect_status=GATE_STATUS_RUNNING,
            check=lambda p: p.get("waitable_quick") is True
            and any(run.get("id") == 301 for run in p.get("active_runs") or []),
        )
        json_case(
            "JSON running：schedule 运行中",
            [schedule_in_progress],
            expect_exit=1,
            expect_status=GATE_STATUS_RUNNING,
            check=lambda p: p.get("waitable_quick") is False,
        )
        json_case(
            "JSON failed：必需 job 失败",
            [
                _make_run(
                    92,
                    sha,
                    conclusion="failure",
                    overrides={"Full gates (check.py --full, CI-safe matrix)": {"conclusion": "failure"}},
                )
            ],
            expect_exit=1,
            expect_status=GATE_STATUS_FAILED,
        )
        json_case(
            "JSON failed：较新 push 快检失败覆盖旧成功",
            [strict_ok, push_failure],
            expect_exit=1,
            expect_status=GATE_STATUS_FAILED,
        )
        json_case(
            "JSON api_error：gh api 失败",
            [_make_run(93, sha)],
            api_fail=True,
            expect_exit=1,
            expect_status=GATE_STATUS_API_ERROR,
        )
        json_case(
            "JSON api_error：jobs API 失败",
            [_make_run(94, sha)],
            jobs_fail_for=94,
            expect_exit=1,
            expect_status=GATE_STATUS_API_ERROR,
        )
        json_case(
            "JSON api_error：响应 JSON 异常",
            [_make_run(95, sha)],
            runs_bad_json=True,
            expect_exit=1,
            expect_status=GATE_STATUS_API_ERROR,
        )
        json_case(
            "JSON usage_error：错版",
            [_make_run(96, sha)],
            tag="v1.2.4",
            expect_exit=1,
            expect_status=GATE_STATUS_USAGE_ERROR,
        )
        json_case(
            "JSON usage_error：非法标签",
            [],
            tag="not-a-tag",
            expect_exit=2,
            expect_status=GATE_STATUS_USAGE_ERROR,
        )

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
                "ci.yml Mac Bash 中文标点前缺显式大括号被拦下",
                check_repo_workflow_contract(
                    ci_text.replace("${test_exit}", "$test_exit"), release_text
                )
                != [],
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
                "release.yml 去掉主线快检限时复查被拦下",
                check_repo_workflow_contract(
                    ci_text, release_text.replace("--wait-quick-seconds", "--ignore-quick")
                )
                != [],
            )
            expect(
                "release.yml 去掉上传 success 守卫被拦下",
                check_repo_workflow_contract(ci_text, release_text.replace("if: ${{ success() }}", "if: always()")) != [],
            )
            expect(
                "ci.yml 必过编译快检软跳过 continue-on-error 被拦下",
                check_repo_workflow_contract(
                    ci_text.replace("  linux-compile:\n", "  linux-compile:\n    continue-on-error: true\n", 1),
                    release_text,
                ) != [],
            )
            expect(
                "ci.yml 候选构建未要求显式 candidate_tag 被拦下",
                check_repo_workflow_contract(
                    ci_text.replace(
                        "if: ${{ github.event_name == 'workflow_dispatch' && github.event.inputs.candidate_tag != '' }}",
                        "if: ${{ github.event_name == 'workflow_dispatch' }}",
                    ),
                    release_text,
                ) != [],
            )
            expect(
                "ci.yml 去掉 Linux compile check 被拦下",
                check_repo_workflow_contract(ci_text.replace("name: Linux compile check", "name: other"), release_text) != [],
            )
            expect(
                "ci.yml 给必过编译快检加 paths 过滤被拦下",
                check_repo_workflow_contract(ci_text.replace("  pull_request:\n    branches: [main]", "  pull_request:\n    branches: [main]\n    paths: ['docs/**']"), release_text) != [],
            )
            expect(
                "release.yml 重新加入 Linux 编译步骤被拦下",
                check_repo_workflow_contract(ci_text, release_text.replace("--manifest-out", "--manifest-out\n      - run: cargo build --profile dist --locked -p fullfold-app")) != [],
            )
            expect(
                "release.yml 去掉候选原包校验被拦下",
                check_repo_workflow_contract(ci_text, release_text.replace("scripts/release_candidate.py", "scripts/other.py")) != [],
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
    parser.add_argument(
        "--wait-quick-seconds",
        type=int,
        default=0,
        help="同 SHA 主线 push 快检临时进行中时的限时复查秒数（默认 0 不等待；超时/失败/API 异常仍拒绝）",
    )
    parser.add_argument(
        "--json",
        action="store_true",
        help="stdout 仅输出机器可读 JSON（status=ok/missing/running/failed/api_error/usage_error）",
    )
    parser.add_argument(
        "--candidate-mode",
        action="store_true",
        help="候选模式：只从实际候选尝试（候选 build/verify 非 skipped）选同次严格完整成功运行；仅普通严格成功时返回 missing",
    )
    args = parser.parse_args(argv)

    if args.self_test:
        return self_test()
    if not args.tag:
        parser.error("需要 --tag（或使用 --self-test）")
    if args.wait_quick_seconds < 0:
        parser.error("--wait-quick-seconds 不能为负数")
    return run_gate(
        args.tag,
        commit=args.commit,
        repo=args.repo,
        wait_quick_seconds=args.wait_quick_seconds,
        json_output=args.json,
        candidate_mode=args.candidate_mode,
    )


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
