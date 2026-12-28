#!/usr/bin/env python3
"""Fullfold 发版前 CI 完整度校验：确认待打标签提交已有完整成功的 CI。

校验目标提交（默认 HEAD，可传 --commit）在 GitHub Actions 的 CI workflow
（`.github/workflows/ci.yml`）上必须同时具备：
  - Full gates（`scripts/check.py --full --matrix-ci-safe`）；
  - 三端 Rust：`Rust (ubuntu-22.04)` / `Rust (windows-2022)` / `Rust (macos-15-intel)`；
  - 手动 ci.yml 严格 Windows 真机矩阵：`Real GUI Matrix Gate (Windows, strict, manual)`。

证据来自同仓库、同一 head_sha 的夜间 schedule 或手动 workflow_dispatch 运行（可跨多次
运行聚合，例如夜间三端 CI 提供 Full gates + 三端 Rust，手动 ci.yml 开启
run_windows_strict_matrix=true 提供严格 Windows 矩阵）。按运行时间取每个必需 job
的最新一次实际执行记录（completed+skipped 视为未执行，不覆盖较早的手动成功）：
  - 同一 SHA 上夜间 strict skipped 之后的手动完整成功可放行；
  - 较早的失败/跳过不会永久阻断较新的完整成功；
  - 较新的失败、取消、运行中不会被任何过期成功掩盖。
以下情况一律拒绝：
  - 标签与目标提交 Cargo.toml 的 workspace 版本不一致（错版）；
  - 旧提交 / 错误 SHA 的 CI 记录；只有 quick job 成功的记录；
  - 最新必需 job 失败、取消、缺失、被跳过，或运行/任务仍在排队或进行中。

本脚本只读查询 GitHub API（`gh api`），不创建标签、不触发 workflow、不修改仓库。
它作为发版脚本 `scripts/release_publish.py` 的前置门禁自动执行，也可在推标签前手动运行；
直接 `git tag` 绕过脚本时无法拦截，标签推送后的 release.yml 门禁保持原样。

用法：
  python3 scripts/release_ci_gate.py --tag vx.y.z
  python3 scripts/release_ci_gate.py --tag vx.y.z --commit <sha|ref>
  python3 scripts/release_ci_gate.py --self-test

退出码：0 通过，1 校验失败，2 用法错误。
"""

from __future__ import annotations

import argparse
import contextlib
import io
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

RELEVANT_EVENTS = ("schedule", "workflow_dispatch")
REQUIRED_JOBS = (
    ("full-gates", "Full gates (check.py --full, CI-safe matrix)"),
    ("rust-ubuntu", "Rust (ubuntu-22.04)"),
    ("rust-windows", "Rust (windows-2022)"),
    ("rust-macos", "Rust (macos-15-intel)"),
    ("strict-windows-matrix", "Real GUI Matrix Gate (Windows, strict, manual)"),
)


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


def fetch_ci_runs(sha: str, *, runner=run_command, root: Path = ROOT) -> list[dict]:
    """查询目标提交在 ci.yml 的运行及其 jobs（仅保留匹配 SHA 的 schedule/dispatch 运行）。"""
    endpoint = (
        "repos/{owner}/{repo}/actions/workflows/ci.yml/runs"
        f"?head_sha={sha}&per_page=100"
    )
    result = runner(["gh", "api", endpoint], cwd=root)
    if result.returncode != 0:
        detail = (result.stderr or result.stdout).strip()
        raise GateError(f"查询 GitHub Actions CI 运行失败：{detail or 'gh api 退出码 ' + str(result.returncode)}")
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
            continue
        # 防御性再核对 SHA：错误提交 / 旧 CI 记录不能混入。
        if run.get("head_sha") != sha:
            continue
        if run.get("event") not in RELEVANT_EVENTS:
            continue
        run_id = run.get("id")
        if not isinstance(run_id, int) or isinstance(run_id, bool):
            raise GateError("CI 运行记录缺少整数 id")
        jobs_endpoint = f"repos/{{owner}}/{{repo}}/actions/runs/{run_id}/jobs?per_page=100"
        jobs_result = runner(["gh", "api", jobs_endpoint], cwd=root)
        if jobs_result.returncode != 0:
            detail = (jobs_result.stderr or jobs_result.stdout).strip()
            raise GateError(f"查询 CI 运行 #{run_id} 的 jobs 失败：{detail}")
        try:
            jobs_payload = json.loads(jobs_result.stdout)
        except json.JSONDecodeError as exc:
            raise GateError(f"无法解析 CI 运行 #{run_id} 的 jobs JSON：{exc}") from exc
        raw_jobs = jobs_payload.get("jobs") if isinstance(jobs_payload, dict) else None
        if not isinstance(raw_jobs, list):
            raise GateError(f"CI 运行 #{run_id} 的 jobs 响应缺少 jobs 数组")
        jobs = [
            {
                "name": job.get("name"),
                "status": job.get("status"),
                "conclusion": job.get("conclusion"),
            }
            for job in raw_jobs
            if isinstance(job, dict)
        ]
        detailed.append(
            {
                "id": run_id,
                "head_sha": run.get("head_sha"),
                "event": run.get("event"),
                "status": run.get("status"),
                "conclusion": run.get("conclusion"),
                "created_at": run.get("created_at"),
                "jobs": jobs,
            }
        )
    return detailed


def _run_recency_key(run: dict) -> tuple[str, int]:
    """运行时间排序键：优先 created_at（ISO 时间），缺失或同秒时用递增 run id 兜底。"""
    created_at = run.get("created_at")
    created_key = created_at if isinstance(created_at, str) else ""
    run_id = run.get("id")
    id_key = run_id if isinstance(run_id, int) and not isinstance(run_id, bool) else 0
    return (created_key, id_key)


def evaluate_ci_runs(sha: str, runs: list[dict]) -> tuple[bool, list[str]]:
    """纯规则判定：目标提交是否具备已完成的完整 CI（按最新实际执行记录，不把 quick-only 当全量）。"""
    problems: list[str] = []
    relevant = [
        run
        for run in runs
        if isinstance(run, dict)
        and run.get("head_sha") == sha
        and run.get("event") in RELEVANT_EVENTS
    ]
    if not relevant:
        return False, [
            f"提交 {sha[:12]} 缺少夜间 schedule 或手动 workflow_dispatch 的 CI 运行记录"
            "（quick-only push/PR 运行不计）"
        ]

    latest_run = max(relevant, key=_run_recency_key)
    latest_run_id = latest_run.get("id", "?")
    latest_status = latest_run.get("status")
    latest_conclusion = latest_run.get("conclusion")
    if latest_status != "completed":
        problems.append(f"最新 CI 运行 #{latest_run_id} 仍在运行或未完成（status={latest_status}）")
    elif latest_conclusion != "success":
        problems.append(f"最新 CI 运行 #{latest_run_id} 未成功（conclusion={latest_conclusion}）")

    for key, job_name in REQUIRED_JOBS:
        matches = [
            (_run_recency_key(run), job)
            for run in relevant
            for job in run.get("jobs", [])
            if isinstance(job, dict) and job.get("name") == job_name
        ]
        if not matches:
            problems.append(f"缺少必需 job：{job_name}（{key}）")
            continue
        # 被跳过的记录（如夜间 schedule 不跑严格 Windows / 不跑 quick）不覆盖真实执行记录；
        # 最近一次实际执行成功才通过，较新的失败或运行中会覆盖任何较早成功。
        executed = [
            item
            for item in matches
            if not (
                item[1].get("status") == "completed"
                and item[1].get("conclusion") == "skipped"
            )
        ]
        if not executed:
            problems.append(f"必需 job 未取得成功：{job_name}（被跳过）")
            continue
        _, latest_job = max(executed, key=lambda item: item[0])
        if latest_job.get("status") != "completed":
            problems.append(f"必需 job 仍在运行或未完成：{job_name}")
        elif latest_job.get("conclusion") != "success":
            problems.append(
                f"必需 job 最新一次未成功：{job_name}（conclusion={latest_job.get('conclusion')}）"
            )

    return len(problems) == 0, problems


def run_gate(
    tag_raw: str,
    *,
    commit: str = "HEAD",
    runner=run_command,
    root: Path = ROOT,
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
        runs = fetch_ci_runs(sha, runner=runner, root=root)
    except GateError as exc:
        print(f"✗ {exc}", file=sys.stderr)
        return 1
    ok, problems = evaluate_ci_runs(sha, runs)
    if not ok:
        print(f"✗ 提交 {sha} 未具备发版所需的完整 CI（tag={tag}）：", file=sys.stderr)
        for problem in problems:
            print(f"  - {problem}", file=sys.stderr)
        return 1

    print(f"✓ 提交 {sha} 完整 CI 通过（tag={tag}，命中 {len(runs)} 个 schedule/dispatch 运行）：")
    for key, job_name in REQUIRED_JOBS:
        run_ids = sorted(
            {
                run.get("id", "?")
                for run in runs
                if run.get("head_sha") == sha
                and run.get("event") in RELEVANT_EVENTS
                for job in run.get("jobs", [])
                if isinstance(job, dict)
                and job.get("name") == job_name
                and job.get("status") == "completed"
                and job.get("conclusion") == "success"
            }
        )
        print(f"  ✓ {key}: {job_name}（运行 {', '.join(f'#{rid}' for rid in run_ids)}）")
    return 0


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
        "jobs": jobs,
    }
    if created_at is not None:
        run["created_at"] = created_at
    return run


def _fake_gh(runs: list[dict], *, api_fail: bool = False):
    calls: list[list[str]] = []

    def runner(cmd: list[str], *, cwd=None) -> RunResult:
        calls.append(cmd)
        if api_fail:
            return RunResult(1, "", "gh api unavailable")
        if len(cmd) < 3 or cmd[0] != "gh" or cmd[1] != "api":
            return RunResult(1, "", "unexpected command")
        endpoint = cmd[2]
        if "/actions/workflows/ci.yml/runs" in endpoint:
            return RunResult(0, json.dumps({"workflow_runs": runs}), "")
        match = re.search(r"/actions/runs/(\d+)/jobs", endpoint)
        if match:
            run_id = int(match.group(1))
            fixture = next((run for run in runs if run.get("id") == run_id), None)
            jobs = fixture.get("jobs", []) if fixture else []
            return RunResult(0, json.dumps({"jobs": jobs}), "")
        return RunResult(1, "", "unknown endpoint")

    return runner, calls


def self_test() -> int:
    cases: list[tuple[str, bool]] = []

    def expect(name: str, ok: bool) -> None:
        cases.append((name, ok))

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

        def run_case(name: str, runs: list[dict], *, tag: str = "v1.2.3", expect_ok: bool = False, api_fail: bool = False):
            runner, _calls = _fake_gh(runs, api_fail=api_fail)
            with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
                code = run_gate(tag, commit="HEAD", runner=runner, root=root)
            expect(name, (code == 0) == expect_ok)

        # 1. 夜间 schedule 提供 Full gates + 三端 Rust，手动 dispatch 提供严格 Windows。
        run_case(
            "夜间三端 + 手动严格 Windows 聚合通过",
            [
                _make_run(1, sha, "schedule", missing=(strict_name,)),
                _make_run(2, sha, "workflow_dispatch", missing=tuple(name for _, name in REQUIRED_JOBS[:-1])),
            ],
            expect_ok=True,
        )
        # 2. 单次手动 ci.yml（开启 strict Windows）全量通过。
        run_case("手动 ci.yml 全量（含严格 Windows）通过", [_make_run(10, sha)], expect_ok=True)
        # 3. quick-only push 成功不算全量。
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
        # 4. workflow_dispatch 只有 quick 成功也不算全量。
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
        # 5. 缺一个平台 Rust job。
        run_case(
            "缺少 macOS Rust 平台失败",
            [_make_run(30, sha, missing=("Rust (macos-15-intel)",))],
        )
        # 6. 必需 job 失败。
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
        # 7. 仍在运行。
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
        # 8. 必需 job 被跳过。
        run_case(
            "严格 Windows 被跳过被拒绝",
            [_make_run(33, sha, overrides={strict_name: {"conclusion": "skipped"}})],
        )
        # 9. 只有夜间 schedule、没有严格 Windows。
        run_case(
            "缺严格 Windows 矩阵被拒绝",
            [_make_run(34, sha, "schedule", missing=(strict_name,))],
        )
        # 10. 旧 SHA 的完整成功记录不能给新提交假绿。
        run_case("旧提交 SHA 的 CI 不能复用", [_make_run(40, old_sha)],)
        # 11. 同 SHA 一条成功 + 一条失败，失败不能被成功掩盖。
        run_case(
            "同 SHA 存在失败运行被拒绝",
            [
                _make_run(41, sha),
                _make_run(42, sha, conclusion="failure", overrides={strict_name: {"conclusion": "failure"}}),
            ],
        )
        # 11b. 同一 SHA：夜间 strict skipped 之后的手动完整成功可放行。
        run_case(
            "夜间 strict skipped 后的最新手动完整成功可放行",
            [
                _make_run(
                    43,
                    sha,
                    "schedule",
                    overrides={strict_name: {"conclusion": "skipped"}},
                    extra_jobs=[{"name": "Quick checks (dev)", "status": "completed", "conclusion": "skipped"}],
                    created_at="2026-12-01T00:00:00Z",
                ),
                _make_run(44, sha, "workflow_dispatch", created_at="2026-12-01T01:00:00Z"),
            ],
            expect_ok=True,
        )
        # 11c. 同一 SHA：较早失败被较新完整成功覆盖（不永久失败）。
        run_case(
            "较早失败被较新完整成功手动检查覆盖可放行",
            [
                _make_run(
                    45,
                    sha,
                    "schedule",
                    conclusion="failure",
                    overrides={"Full gates (check.py --full, CI-safe matrix)": {"conclusion": "failure"}},
                    created_at="2026-12-01T00:00:00Z",
                ),
                _make_run(46, sha, "workflow_dispatch", created_at="2026-12-01T02:00:00Z"),
            ],
            expect_ok=True,
        )
        # 11d. 同一 SHA：较新失败不得被任何较早成功掩盖（即使旧运行 id 更大/时间更晚排序）。
        run_case(
            "较新失败覆盖较早完整成功被拒绝",
            [
                _make_run(47, sha, "workflow_dispatch", created_at="2026-12-01T00:00:00Z"),
                _make_run(
                    48,
                    sha,
                    "workflow_dispatch",
                    conclusion="failure",
                    overrides={strict_name: {"conclusion": "failure"}},
                    created_at="2026-12-01T03:00:00Z",
                ),
            ],
        )
        # 12. 错版：标签版本与目标提交 Cargo.toml 不一致。
        run_case("标签与 Cargo.toml 版本不一致被拒绝", [_make_run(50, sha)], tag="v1.2.4")
        # 13. GitHub API 失败不得假绿。
        run_case("gh api 失败被拒绝", [_make_run(60, sha)], api_fail=True)
        # 14. 非法 tag 返回用法错误。
        code = run_gate("not-a-tag", commit="HEAD", runner=_fake_gh([])[0], root=root)
        expect("非法 tag 返回用法错误", code == 2)

    failed = [name for name, ok in cases if not ok]
    for name, ok in cases:
        print(("✓ " if ok else "✗ ") + name)
    if failed:
        print(f"自测失败：{len(failed)} 项未通过", file=sys.stderr)
        return 1
    print(f"release_ci_gate 自测通过：{len(cases)} 项。")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="发版前校验待发布提交的完整 CI")
    parser.add_argument("--self-test", action="store_true", help="离线自测（临时 git 仓库 + 假 gh，不联网）")
    parser.add_argument("--tag", help="待打/已打标签（如 v1.2.3；须与目标提交 Cargo.toml 版本一致）")
    parser.add_argument("--commit", default="HEAD", help="目标提交（默认 HEAD；release_publish 会传标签对应提交）")
    args = parser.parse_args(argv)

    if args.self_test:
        return self_test()
    if not args.tag:
        parser.error("需要 --tag（或使用 --self-test）")
    return run_gate(args.tag, commit=args.commit)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
