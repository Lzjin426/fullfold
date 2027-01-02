#!/usr/bin/env python3
"""Fullfold 发布候选（Release Candidate）记录、干净包验证与发布前门禁。

候选由「完整提交 SHA + 目标版本 tag」唯一标识；Linux 正式包只在候选阶段构建一次：
  - 手动触发 `.github/workflows/ci.yml`（`candidate_tag` 可显式指定目标 tag，缺省取该提交
    Cargo.toml 的 workspace 版本）时，完整 CI（Full gates、三端 Rust、严格 Windows 矩阵）与
    `Linux candidate build (x86_64)` / `Linux candidate clean cold start` 作为同一次运行的独立
    并行 job 执行；
  - 构建 job 复用 `scripts/package_linux_release.sh` 与既有 release_verify / scan_build_paths
    校验，上传 `release-candidate-linux`（仅原包 tar.gz + SHA256SUMS.txt）；
  - 干净验证 job 运行在独立全新 Ubuntu 22.04 容器（不 checkout 源码、不安装 Rust/Node/构建工具），
    先核对入包 SHA-256，再解包并用隔离的 HOME/XDG/配置/图库运行原包：CLI 版本、核心库读写、
    窗口冷启动与可重启；最后上传 `release-candidate-manifest`；
  - 正式发布入口（release.yml 的 Linux job、release_publish.py、release_orchestrator.py）只消费
    该候选原包：核对同一提交/版本、可信 ci.yml 运行、候选 job 成功、产物未过期、manifest 来源与
    验证记录完整、原包字节 SHA-256 一致；任一项缺失/失败/过期/篡改/来源不符都阻断，禁止回退重编。

本脚本同时提供离线自测（`--self-test`），覆盖正例与错 SHA、错版本、缺包、过期、字节篡改、
错来源、必要检查失败/缺失等负例，以及「发布预演中原包最终 SHA 一致且 Linux 发布环节无编译」。
"""

from __future__ import annotations

import argparse
import contextlib
import datetime as dt
import hashlib
import io
import json
import os
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
from dataclasses import dataclass
from pathlib import Path

SCRIPTS_DIR = Path(__file__).resolve().parent
ROOT = SCRIPTS_DIR.parent
sys.path.insert(0, str(SCRIPTS_DIR))
import release_ci_gate as ci_gate  # noqa: E402
import release_verify  # noqa: E402

CI_WORKFLOW_PATH = ci_gate.CI_WORKFLOW_PATH
CANDIDATE_BUILD_JOB = ci_gate.CANDIDATE_BUILD_JOB
CANDIDATE_VERIFY_JOB = ci_gate.CANDIDATE_VERIFY_JOB
CANDIDATE_ARTIFACT = "release-candidate-linux"
CANDIDATE_MANIFEST_ARTIFACT = "release-candidate-manifest"
CANDIDATE_MANIFEST_FILE = "candidate-manifest.json"
CANDIDATE_TOOLS_ARTIFACT = "release-candidate-tools"
CHECKSUM_FILE = release_verify.CHECKSUM_FILE
CANDIDATE_SCHEMA = 1
ARCH = "x86_64"
SHA256_RE = re.compile(r"^[0-9a-f]{64}$")
COMMIT_RE = re.compile(r"^[0-9a-f]{40}$")
TAG_RE = re.compile(r"^v\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$")
REQUIRED_VERIFICATION_CHECKS = (
    "package_sha256",
    "extract_clean",
    "cli_version",
    "core_library",
    "cold_start",
    "window_visible",
    "restart",
)
EXPECTED_PACKAGE_FILES = ("fullfold", "fullfold-cli", "fullfold.png", "LICENSE")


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


def _now_iso() -> str:
    return dt.datetime.now(dt.timezone.utc).replace(microsecond=0).isoformat().replace("+00:00", "Z")


def linux_artifact_name(tag: str) -> str:
    return f"Fullfold-{tag}-linux-{ARCH}.tar.gz"


def _sha256_file(path: Path) -> str:
    return release_verify.sha256_file(path)


def _is_int(value: object) -> bool:
    return isinstance(value, int) and not isinstance(value, bool)


def resolve_tag_for_commit(tag_raw: str | None, commit: str, root: Path) -> dict:
    """校验目标 tag 与提交 Cargo.toml 版本、并输出规范 tag/version/commit。"""
    resolved = ci_gate.resolve_commit(commit, root)
    version = ci_gate.workspace_version_at(resolved, root)
    expected = f"v{version}"
    tag = (tag_raw or "").strip()
    if not tag:
        tag = expected
    if not TAG_RE.match(tag):
        raise ci_gate.GateInputError(f"非法目标版本 tag：{tag!r}（示例：v1.2.3）")
    if tag != expected:
        raise ci_gate.GateInputError(
            f"错版本：目标 tag {tag} 与提交 {resolved[:12]} 的 Cargo.toml 版本 {expected} 不一致"
        )
    return {"tag": tag, "version": version, "commit": resolved}


def validate_verification(data: object, *, tag: str, version: str, commit: str, arch: str, artifact_name: str) -> list[str]:
    errors: list[str] = []
    if not isinstance(data, dict):
        return ["干净环境原包验证记录不是 JSON 对象"]
    if data.get("schema") != CANDIDATE_SCHEMA:
        errors.append(f"验证记录 schema 必须为 {CANDIDATE_SCHEMA}")
    if data.get("passed") is not True:
        errors.append("干净环境原包验证未通过（passed 不为 true）")
    for key, expected in (
        ("tag", tag),
        ("version", version),
        ("commit", commit),
        ("arch", arch),
        ("platform", "linux"),
        ("artifact_name", artifact_name),
    ):
        if data.get(key) != expected:
            errors.append(f"验证记录 {key}={data.get(key)!r} 与候选要求 {expected!r} 不一致")
    if data.get("job") != CANDIDATE_VERIFY_JOB:
        errors.append(f"验证记录来源 job={data.get('job')!r} 不是 {CANDIDATE_VERIFY_JOB!r}")
    sha = data.get("package_sha256")
    if not isinstance(sha, str) or not SHA256_RE.match(sha):
        errors.append("验证记录 package_sha256 缺失或格式非法")
    size = data.get("package_bytes")
    if not _is_int(size) or size <= 0:
        errors.append("验证记录 package_bytes 缺失或非正整数")
    env = data.get("environment")
    if not isinstance(env, dict):
        errors.append("验证记录缺少 environment 说明")
    else:
        if env.get("kind") != "clean-linux-container":
            errors.append("验证环境不是独立干净 Linux 容器（environment.kind 不符）")
        for flag in ("isolated_home", "isolated_xdg"):
            if env.get(flag) is not True:
                errors.append(f"验证环境缺少隔离标记 {flag}=true")
        for flag in ("inherited_build_workspace", "dev_edition"):
            if env.get(flag) is not False:
                errors.append(f"验证环境标记 {flag} 必须为 false（避免继承构建环境/开发版）")
    checks = data.get("checks")
    if not isinstance(checks, dict):
        errors.append("验证记录缺少 checks 明细")
    else:
        for name in REQUIRED_VERIFICATION_CHECKS:
            item = checks.get(name)
            if not isinstance(item, dict):
                errors.append(f"验证记录缺少必要检查：{name}")
                continue
            if item.get("passed") is not True:
                errors.append(f"必要验证未通过：{name}")
            if not isinstance(item.get("detail"), str) or not item["detail"].strip():
                errors.append(f"必要检查 {name} 缺少可复核说明")
    return errors


def validate_manifest(
    manifest: object,
    *,
    tag: str,
    version: str,
    commit: str,
    repo: str,
    run: dict,
) -> list[str]:
    """严格校验候选 manifest 与 GitHub API 运行记录/目标身份一致。"""
    errors: list[str] = []
    if not isinstance(manifest, dict):
        return ["候选 manifest 不是 JSON 对象"]
    if manifest.get("schema") != CANDIDATE_SCHEMA:
        errors.append(f"候选 manifest schema 必须为 {CANDIDATE_SCHEMA}")
    if manifest.get("repository") != repo:
        errors.append(f"候选 manifest 来源仓库 {manifest.get('repository')!r} 与 {repo!r} 不一致")
    if manifest.get("workflow") != CI_WORKFLOW_PATH:
        errors.append(f"候选 manifest workflow={manifest.get('workflow')!r} 不是 {CI_WORKFLOW_PATH}")
    workflow_ref = manifest.get("workflow_ref")
    run_block = manifest.get("run")
    if not isinstance(run_block, dict):
        errors.append("候选 manifest 缺少 run 区块")
    else:
        run_id = run.get("id")
        attempt = run.get("run_attempt")
        if run_block.get("id") != run_id:
            errors.append(f"候选 manifest run.id={run_block.get('id')!r} 与运行 #{run_id} 不一致")
        if run_block.get("attempt") != attempt:
            errors.append(
                f"候选 manifest run.attempt={run_block.get('attempt')!r} 与运行 attempt {attempt} 不一致"
            )
        if run_block.get("event") != "workflow_dispatch" or run.get("event") != "workflow_dispatch":
            errors.append("候选必须来自手动 workflow_dispatch 运行")
        if run_block.get("path") != CI_WORKFLOW_PATH:
            errors.append(f"候选 manifest run.path={run_block.get('path')!r} 来源不符")
        if run_block.get("head_sha") != commit or run.get("head_sha") != commit:
            errors.append("候选 manifest head_sha 与目标完整提交不一致")
        head_branch = run.get("head_branch")
        if isinstance(head_branch, str) and head_branch:
            expected_ref = f"refs/heads/{head_branch}"
            run_ref = run.get("ref")
            if isinstance(run_ref, str) and run_ref and run_ref != expected_ref:
                errors.append(
                    f"候选运行记录 ref={run_ref!r} 与分支引用 {expected_ref} 不一致"
                )
            if run_block.get("head_branch") != head_branch:
                errors.append("候选 manifest head_branch 与运行记录不一致")
            if run_block.get("ref") != expected_ref:
                errors.append(
                    f"候选 manifest run.ref={run_block.get('ref')!r} 与运行分支引用 {expected_ref} 不一致"
                )
            expected_workflow_ref = f"{repo}/{CI_WORKFLOW_PATH}@{expected_ref}"
            if workflow_ref != expected_workflow_ref:
                errors.append(
                    f"候选 manifest workflow_ref={workflow_ref!r} 与可信分支引用 "
                    f"{expected_workflow_ref!r} 不一致"
                )
        else:
            errors.append("运行记录缺少 head_branch，无法确认候选来源")
            errors.append("候选 manifest workflow_ref 缺少可信分支引用可供核对")
        if run_block.get("build_job") != CANDIDATE_BUILD_JOB:
            errors.append("候选 manifest run.build_job 来源不符")
        if run_block.get("verify_job") != CANDIDATE_VERIFY_JOB:
            errors.append("候选 manifest run.verify_job 来源不符")

    candidate = manifest.get("candidate")
    if not isinstance(candidate, dict):
        errors.append("候选 manifest 缺少 candidate 区块")
    else:
        for key, expected in (
            ("commit", commit),
            ("tag", tag),
            ("version", version),
            ("arch", ARCH),
            ("platform", "linux"),
        ):
            if candidate.get(key) != expected:
                errors.append(f"候选 manifest candidate.{key}={candidate.get(key)!r} 与要求 {expected!r} 不一致")

    linux = manifest.get("linux")
    if not isinstance(linux, dict):
        errors.append("候选 manifest 缺少 linux 区块")
    else:
        expected_name = linux_artifact_name(tag)
        if linux.get("artifact_name") != expected_name:
            errors.append(
                f"候选 manifest linux.artifact_name={linux.get('artifact_name')!r} 与期望 {expected_name} 不一致"
            )
        sha = linux.get("sha256")
        if not isinstance(sha, str) or not SHA256_RE.match(sha):
            errors.append("候选 manifest linux.sha256 缺失或格式非法")
        size = linux.get("artifact_bytes")
        if not _is_int(size) or size <= 0:
            errors.append("候选 manifest linux.artifact_bytes 缺失或非正整数")
        if linux.get("checksums_file") != CHECKSUM_FILE:
            errors.append("候选 manifest linux.checksums_file 不是预期校验和文件")
        if linux.get("source_artifact") != CANDIDATE_ARTIFACT:
            errors.append("候选 manifest linux.source_artifact 来源不符")
        verification = linux.get("verification")
        verification_errors = validate_verification(
            verification,
            tag=tag,
            version=version,
            commit=commit,
            arch=ARCH,
            artifact_name=expected_name,
        )
        errors.extend(verification_errors)
        if isinstance(verification, dict):
            if verification.get("package_sha256") != linux.get("sha256"):
                errors.append("候选 manifest 验证记录 SHA-256 与 linux.sha256 不一致")
            if verification.get("package_bytes") != linux.get("artifact_bytes"):
                errors.append("候选 manifest 验证记录字节数与 linux.artifact_bytes 不一致")
    if not isinstance(manifest.get("generated_at"), str) or not manifest["generated_at"].strip():
        errors.append("候选 manifest 缺少 generated_at")
    return errors


def _artifact_map(artifacts: list, repo: str, run_id: int, attempt: int) -> tuple[dict[str, dict], list[str]]:
    result: dict[str, dict] = {}
    problems: list[str] = []
    for item in artifacts:
        if not isinstance(item, dict):
            problems.append(f"候选运行 #{run_id} artifacts 响应包含非对象条目")
            continue
        name = item.get("name")
        if not isinstance(name, str) or not name:
            problems.append(f"候选运行 #{run_id} artifact 缺少有效 name")
            continue
        if name not in (CANDIDATE_ARTIFACT, CANDIDATE_MANIFEST_ARTIFACT):
            continue
        if name in result:
            problems.append(f"候选运行 #{run_id} 存在重复 artifact {name}")
            continue
        result[name] = item
    return result, problems


def _download_artifact(
    runner,
    *,
    run_id: int,
    artifact_name: str,
    dest: Path,
    root: Path,
) -> RunResult:
    return runner(
        ["gh", "run", "download", str(run_id), "-n", artifact_name, "-D", str(dest)],
        cwd=root,
    )


def overall_gate_result(
    status: str,
    *,
    exit_code: int,
    tag: str | None,
    commit: str | None,
    repo: str | None,
    problems: list[str],
    candidate: dict | None = None,
    active_runs: list[dict] | None = None,
    ci: dict | None = None,
) -> dict:
    return {
        "schema": 1,
        "status": status,
        "ok": status == ci_gate.GATE_STATUS_OK,
        "may_trigger": status == ci_gate.GATE_STATUS_MISSING,
        "exit_code": exit_code,
        "tag": tag,
        "commit": commit,
        "repo": repo,
        "problems": list(problems or []),
        "candidate": candidate,
        "active_runs": list(active_runs or []),
        "ci": ci,
    }


def _emit_result(payload: dict, *, json_output: bool) -> int:
    code = int(payload["exit_code"])
    if json_output:
        print(json.dumps(payload, ensure_ascii=False, sort_keys=True))
        return code
    status = payload["status"]
    if status == ci_gate.GATE_STATUS_OK:
        cand = payload.get("candidate") or {}
        print(
            f"✓ 候选 {payload.get('tag')}@{str(payload.get('commit'))[:12]} 校验通过："
            f"ci.yml 运行 #{cand.get('run_id')}（attempt {cand.get('run_attempt')}），"
            "Linux 原包 SHA-256、干净冷启动/重启验证与来源均匹配"
        )
        print(f"  原包：{cand.get('artifact_name')} sha256={cand.get('linux_sha256')}")
        return code
    if status == ci_gate.GATE_STATUS_USAGE_ERROR:
        for problem in payload.get("problems") or []:
            print(f"✗ {problem}", file=sys.stderr)
        return code
    print(
        f"✗ 候选 {payload.get('tag')}@{str(payload.get('commit') or '')[:12]} "
        f"未通过发布门禁（status={status}）：",
        file=sys.stderr,
    )
    for problem in payload.get("problems") or []:
        print(f"  - {problem}", file=sys.stderr)
    return code


_is_candidate_attempt = ci_gate._is_candidate_attempt


def _candidate_source_problem(run: dict, repo: str, kind: str, detail: str | None) -> str:
    run_id = run.get("id", "?")
    reasons: list[str] = []
    if run.get("repository") != repo:
        reasons.append(f"repository={run.get('repository')!r}")
    if run.get("head_repository") != repo:
        reasons.append(f"head_repository={run.get('head_repository')!r}")
    if run.get("path") != CI_WORKFLOW_PATH:
        reasons.append(f"path={run.get('path')!r}")
    if run.get("event") != "workflow_dispatch":
        reasons.append(f"event={run.get('event')!r}")
    if detail:
        reasons.append(detail)
    detail_text = "；".join(reasons) if reasons else f"classification={kind}"
    return f"候选运行 #{run_id} 来源不可信（{detail_text}），必须来自 {repo} 的 {CI_WORKFLOW_PATH} workflow_dispatch"


def evaluate_candidate_gate(
    tag_raw: str,
    *,
    commit: str = "HEAD",
    repo: str | None = None,
    runner=run_command,
    root: Path = ROOT,
    part: str = "all",
    artifact_dir: Path | None = None,
    manifest_out: Path | None = None,
    verify_linux_file: Path | None = None,
    json_output: bool = False,
) -> int:
    tag = release_verify.normalize_tag(tag_raw)
    if tag is None:
        return _emit_result(
            overall_gate_result(
                ci_gate.GATE_STATUS_USAGE_ERROR,
                exit_code=2,
                tag=tag_raw,
                commit=None,
                repo=None,
                problems=[f"非法版本标签：{tag_raw!r}（示例：v1.2.3）"],
            ),
            json_output=json_output,
        )
    if part not in ("all", "candidate"):
        return _emit_result(
            overall_gate_result(
                ci_gate.GATE_STATUS_USAGE_ERROR,
                exit_code=2,
                tag=tag,
                commit=None,
                repo=None,
                problems=[f"--part 只支持 all / candidate（兼容参数，校验逻辑相同），收到 {part!r}"],
            ),
            json_output=json_output,
        )
    try:
        identity = resolve_tag_for_commit(tag, commit, root)
        sha = identity["commit"]
        version = identity["version"]
    except ci_gate.GateError as exc:
        return _emit_result(
            overall_gate_result(
                ci_gate.GATE_STATUS_USAGE_ERROR,
                exit_code=1,
                tag=tag,
                commit=None,
                repo=None,
                problems=[str(exc)],
            ),
            json_output=json_output,
        )
    try:
        repo_slug = ci_gate.resolve_repo(repo, runner=runner, root=root)
    except ci_gate.GateInputError as exc:
        return _emit_result(
            overall_gate_result(
                ci_gate.GATE_STATUS_USAGE_ERROR,
                exit_code=1,
                tag=tag,
                commit=sha,
                repo=None,
                problems=[str(exc)],
            ),
            json_output=json_output,
        )
    except ci_gate.GateError as exc:
        return _emit_result(
            overall_gate_result(
                ci_gate.GATE_STATUS_API_ERROR,
                exit_code=1,
                tag=tag,
                commit=sha,
                repo=None,
                problems=[str(exc)],
            ),
            json_output=json_output,
        )
    try:
        runs = ci_gate.fetch_ci_runs(sha, repo=repo_slug, runner=runner, root=root)
    except ci_gate.GateError as exc:
        return _emit_result(
            overall_gate_result(
                ci_gate.GATE_STATUS_API_ERROR,
                exit_code=1,
                tag=tag,
                commit=sha,
                repo=repo_slug,
                problems=[str(exc)],
            ),
            json_output=json_output,
        )
    # 短校验：直接复用 release_ci_gate 对同 SHA、同仓可信来源、同次运行全部必要 job
    # 与较新失败/未完成的统一判定；只额外拒绝来源不可信的候选 job 运行，并要求被选中的
    # 那一次可信 ci.yml run/attempt 自身带有候选 build/verify job 成功。
    untrusted: list[tuple[dict, str]] = []
    for run in runs:
        if not _is_candidate_attempt(run):
            continue
        kind, detail = ci_gate._classify_run(run, sha, repo_slug)
        if kind != "trusted" or run.get("event") != "workflow_dispatch":
            untrusted.append((run, _candidate_source_problem(run, repo_slug, kind, detail)))
    if untrusted:
        newest_bad, bad_problem = max(untrusted, key=lambda item: ci_gate._run_recency_key(item[0]))
        return _emit_result(
            overall_gate_result(
                ci_gate.GATE_STATUS_FAILED,
                exit_code=1,
                tag=tag,
                commit=sha,
                repo=repo_slug,
                problems=[bad_problem],
                candidate=ci_gate._run_summary(newest_bad),
            ),
            json_output=json_output,
        )

    evaluation = ci_gate._evaluate_ci_runs(sha, runs, repo=repo_slug, candidate_mode=True)
    ci_summary = {
        "status": evaluation.get("status"),
        "problems": list(evaluation.get("problems") or []),
        "candidate": evaluation.get("candidate"),
    }
    if evaluation.get("status") != ci_gate.GATE_STATUS_OK:
        status = evaluation.get("status") or ci_gate.GATE_STATUS_FAILED
        if status not in ci_gate.GATE_STATUSES:
            status = ci_gate.GATE_STATUS_API_ERROR
        return _emit_result(
            overall_gate_result(
                status,
                exit_code=1,
                tag=tag,
                commit=sha,
                repo=repo_slug,
                problems=[f"必要完整检查未通过：{item}" for item in (evaluation.get("problems") or [])]
                or ["必要完整检查未通过"],
                active_runs=evaluation.get("active_runs") or [],
                ci=ci_summary,
            ),
            json_output=json_output,
        )

    selected = evaluation.get("candidate") or {}
    selected_id = selected.get("id")
    selected_attempt = selected.get("run_attempt")
    newest = next(
        (
            run
            for run in runs
            if run.get("id") == selected_id and run.get("run_attempt") == selected_attempt
        ),
        None,
    )
    if newest is None:
        return _emit_result(
            overall_gate_result(
                ci_gate.GATE_STATUS_API_ERROR,
                exit_code=1,
                tag=tag,
                commit=sha,
                repo=repo_slug,
                problems=[f"无法在运行列表中定位可信 CI 运行 #{selected_id} attempt {selected_attempt}"],
                ci=ci_summary,
            ),
            json_output=json_output,
        )
    run_id = newest.get("id")
    attempt = newest.get("run_attempt")
    base_candidate = ci_gate._run_summary(newest)
    base_candidate["run_id"] = run_id
    base_candidate["run_attempt"] = attempt
    base_candidate["attempt"] = attempt
    if newest.get("event") != "workflow_dispatch":
        return _emit_result(
            overall_gate_result(
                ci_gate.GATE_STATUS_FAILED,
                exit_code=1,
                tag=tag,
                commit=sha,
                repo=repo_slug,
                problems=[
                    f"可信 CI 运行 #{run_id}（event={newest.get('event')}）不是显式手动候选运行；"
                    "候选原包只能来自带 candidate_tag 的 workflow_dispatch 运行"
                ],
                candidate=base_candidate,
                ci=ci_summary,
            ),
            json_output=json_output,
        )

    problems: list[str] = []
    jobs = [job for job in newest.get("jobs", []) if isinstance(job, dict)]
    for job_name in (CANDIDATE_BUILD_JOB, CANDIDATE_VERIFY_JOB):
        matches = [job for job in jobs if job.get("name") == job_name]
        if not matches:
            problems.append(f"可信 CI 运行 #{run_id} 缺少必要 job：{job_name}")
            continue
        bad = [
            job
            for job in matches
            if job.get("status") != "completed" or job.get("conclusion") != "success"
        ]
        if bad:
            problems.append(
                f"候选必要 job 未成功：{job_name}（status={bad[0].get('status')}，"
                f"conclusion={bad[0].get('conclusion')}）"
            )
    if problems:
        return _emit_result(
            overall_gate_result(
                ci_gate.GATE_STATUS_FAILED,
                exit_code=1,
                tag=tag,
                commit=sha,
                repo=repo_slug,
                problems=problems,
                candidate=base_candidate,
                ci=ci_summary,
            ),
            json_output=json_output,
        )

    try:
        artifacts = ci_gate._gh_api_paginated(
            runner,
            f"repos/{repo_slug}/actions/runs/{run_id}/artifacts",
            key="artifacts",
            root=root,
            error_prefix=f"查询候选运行 #{run_id} 的 artifacts",
        )
    except ci_gate.GateError as exc:
        return _emit_result(
            overall_gate_result(
                ci_gate.GATE_STATUS_API_ERROR,
                exit_code=1,
                tag=tag,
                commit=sha,
                repo=repo_slug,
                problems=[str(exc)],
                candidate=base_candidate,
                ci=ci_summary,
            ),
            json_output=json_output,
        )
    artifacts_by_name, artifact_problems = _artifact_map(artifacts, repo_slug, run_id, attempt)
    if artifact_problems:
        return _emit_result(
            overall_gate_result(
                ci_gate.GATE_STATUS_API_ERROR,
                exit_code=1,
                tag=tag,
                commit=sha,
                repo=repo_slug,
                problems=artifact_problems,
                candidate=base_candidate,
                ci=ci_summary,
            ),
            json_output=json_output,
        )
    for required_name in (CANDIDATE_ARTIFACT, CANDIDATE_MANIFEST_ARTIFACT):
        info = artifacts_by_name.get(required_name)
        if info is None:
            problems.append(f"缺包：候选运行 #{run_id} 缺少 artifact {required_name}")
            continue
        if info.get("expired") is True:
            problems.append(f"过期：候选 artifact {required_name} 已被 GitHub 标记过期（expired=true）")
        size = info.get("size_in_bytes")
        if not _is_int(size) or size <= 0:
            problems.append(f"候选 artifact {required_name} 大小非法或为空")
    if problems:
        return _emit_result(
            overall_gate_result(
                ci_gate.GATE_STATUS_FAILED,
                exit_code=1,
                tag=tag,
                commit=sha,
                repo=repo_slug,
                problems=problems,
                candidate=base_candidate,
                ci=ci_summary,
            ),
            json_output=json_output,
        )

    with tempfile.TemporaryDirectory(prefix="fullfold-candidate-manifest-") as tmp_raw:
        tmp = Path(tmp_raw)
        manifest_dir = tmp / "manifest"
        manifest_dir.mkdir()
        downloaded = _download_artifact(
            runner,
            run_id=run_id,
            artifact_name=CANDIDATE_MANIFEST_ARTIFACT,
            dest=manifest_dir,
            root=root,
        )
        if downloaded.returncode != 0:
            detail = (downloaded.stderr or downloaded.stdout).strip()
            return _emit_result(
                overall_gate_result(
                    ci_gate.GATE_STATUS_API_ERROR,
                    exit_code=1,
                    tag=tag,
                    commit=sha,
                    repo=repo_slug,
                    problems=[f"下载候选 manifest artifact 失败：{detail or downloaded.returncode}"],
                    candidate=base_candidate,
                    ci=ci_summary,
                ),
                json_output=json_output,
            )
        manifest_path = manifest_dir / CANDIDATE_MANIFEST_FILE
        if not manifest_path.is_file():
            return _emit_result(
                overall_gate_result(
                    ci_gate.GATE_STATUS_FAILED,
                    exit_code=1,
                    tag=tag,
                    commit=sha,
                    repo=repo_slug,
                    problems=[f"缺包：候选 manifest artifact 中缺少 {CANDIDATE_MANIFEST_FILE}"],
                    candidate=base_candidate,
                    ci=ci_summary,
                ),
                json_output=json_output,
            )
        try:
            manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError) as exc:
            return _emit_result(
                overall_gate_result(
                    ci_gate.GATE_STATUS_API_ERROR,
                    exit_code=1,
                    tag=tag,
                    commit=sha,
                    repo=repo_slug,
                    problems=[f"候选 manifest JSON 无法解析：{exc}"],
                    candidate=base_candidate,
                    ci=ci_summary,
                ),
                json_output=json_output,
            )
        manifest_errors = validate_manifest(
            manifest,
            tag=tag,
            version=version,
            commit=sha,
            repo=repo_slug,
            run=newest,
        )
        if manifest_errors:
            return _emit_result(
                overall_gate_result(
                    ci_gate.GATE_STATUS_FAILED,
                    exit_code=1,
                    tag=tag,
                    commit=sha,
                    repo=repo_slug,
                    problems=manifest_errors,
                    candidate=base_candidate,
                    ci=ci_summary,
                ),
                json_output=json_output,
            )
        linux_block = manifest["linux"]
        expected_sha = linux_block["sha256"]
        expected_bytes = linux_block["artifact_bytes"]
        expected_name = linux_artifact_name(tag)
        candidate_result = {
            **base_candidate,
            "artifact_name": expected_name,
            "linux_sha256": expected_sha,
            "linux_bytes": expected_bytes,
            "manifest": manifest,
            "artifact_id": artifacts_by_name[CANDIDATE_ARTIFACT].get("id"),
            "manifest_artifact_id": artifacts_by_name[CANDIDATE_MANIFEST_ARTIFACT].get("id"),
            "verification_passed": True,
        }

        if verify_linux_file is not None:
            local_file = Path(verify_linux_file)
            local_problems: list[str] = []
            if not local_file.is_file():
                local_problems.append(f"缺包：待发布 Linux 原包不存在：{local_file}")
            else:
                if local_file.name != expected_name:
                    local_problems.append(
                        f"错版本：待发布 Linux 包文件名 {local_file.name} 与候选要求 {expected_name} 不一致"
                    )
                actual_sha = _sha256_file(local_file)
                if actual_sha != expected_sha:
                    local_problems.append(
                        f"字节篡改/校验值不符：待发布 Linux 原包 SHA-256 {actual_sha} "
                        f"与候选记录 {expected_sha} 不一致"
                    )
                actual_bytes = local_file.stat().st_size
                if actual_bytes != expected_bytes:
                    local_problems.append(
                        f"字节篡改：待发布 Linux 原包字节数 {actual_bytes} 与候选记录 {expected_bytes} 不一致"
                    )
            if local_problems:
                return _emit_result(
                    overall_gate_result(
                        ci_gate.GATE_STATUS_FAILED,
                        exit_code=1,
                        tag=tag,
                        commit=sha,
                        repo=repo_slug,
                        problems=local_problems,
                        candidate=candidate_result,
                        ci=ci_summary,
                    ),
                    json_output=json_output,
                )

        if artifact_dir is not None:
            dest = Path(artifact_dir)
            if dest.exists() and any(dest.iterdir()):
                return _emit_result(
                    overall_gate_result(
                        ci_gate.GATE_STATUS_USAGE_ERROR,
                        exit_code=1,
                        tag=tag,
                        commit=sha,
                        repo=repo_slug,
                        problems=[f"--artifact-dir 必须为空目录：{dest}"],
                        candidate=candidate_result,
                        ci=ci_summary,
                    ),
                    json_output=json_output,
                )
            dest.mkdir(parents=True, exist_ok=True)
            pkg_download = _download_artifact(
                runner,
                run_id=run_id,
                artifact_name=CANDIDATE_ARTIFACT,
                dest=dest,
                root=root,
            )
            if pkg_download.returncode != 0:
                detail = (pkg_download.stderr or pkg_download.stdout).strip()
                return _emit_result(
                    overall_gate_result(
                        ci_gate.GATE_STATUS_FAILED,
                        exit_code=1,
                        tag=tag,
                        commit=sha,
                        repo=repo_slug,
                        problems=[f"缺包：下载候选 Linux 原包失败：{detail or pkg_download.returncode}"],
                        candidate=candidate_result,
                        ci=ci_summary,
                    ),
                    json_output=json_output,
                )
            entries = sorted(item.name for item in dest.iterdir())
            expected_entries = sorted([expected_name, CHECKSUM_FILE])
            pkg_problems: list[str] = []
            if entries != expected_entries:
                pkg_problems.append(
                    f"候选 Linux artifact 文件清单不符：期望 {expected_entries}，实际 {entries}"
                )
            pkg_file = dest / expected_name
            if not pkg_file.is_file():
                pkg_problems.append(f"缺包：候选 artifact 中缺少 {expected_name}")
            else:
                actual_sha = _sha256_file(pkg_file)
                if actual_sha != expected_sha:
                    pkg_problems.append(
                        f"字节篡改：候选 Linux 原包 SHA-256 {actual_sha} 与 manifest {expected_sha} 不一致"
                    )
                if pkg_file.stat().st_size != expected_bytes:
                    pkg_problems.append(
                        f"字节篡改：候选 Linux 原包字节数与 manifest 不一致"
                    )
            sums_file = dest / CHECKSUM_FILE
            if not sums_file.is_file():
                pkg_problems.append(f"缺包：候选 artifact 中缺少 {CHECKSUM_FILE}")
            else:
                listed, parse_errors = release_verify.parse_checksums(
                    sums_file.read_text(encoding="utf-8")
                )
                pkg_problems.extend(parse_errors)
                if listed != {expected_name: expected_sha}:
                    pkg_problems.append("候选校验和片段与 manifest 记录不一致")
            if pkg_problems:
                return _emit_result(
                    overall_gate_result(
                        ci_gate.GATE_STATUS_FAILED,
                        exit_code=1,
                        tag=tag,
                        commit=sha,
                        repo=repo_slug,
                        problems=pkg_problems,
                        candidate=candidate_result,
                        ci=ci_summary,
                    ),
                    json_output=json_output,
                )

        if manifest_out is not None:
            out_path = Path(manifest_out)
            out_path.parent.mkdir(parents=True, exist_ok=True)
            out_path.write_text(
                json.dumps(manifest, ensure_ascii=False, indent=2, sort_keys=True) + "\n",
                encoding="utf-8",
            )
        return _emit_result(
            overall_gate_result(
                ci_gate.GATE_STATUS_OK,
                exit_code=0,
                tag=tag,
                commit=sha,
                repo=repo_slug,
                problems=[],
                candidate=candidate_result,
                ci=ci_summary,
            ),
            json_output=json_output,
        )


# ---------------------------------------------------------------------------
# 干净环境原包验证（Linux candidate clean cold start job）
# ---------------------------------------------------------------------------


def _isolated_env(
    root: Path,
    *,
    extra: dict[str, str] | None = None,
    tool_path_prefix: str | None = None,
) -> dict[str, str]:
    home = root / "home"
    config = root / "config"
    cache = root / "cache"
    data = root / "data"
    state = root / "state"
    tmp = root / "tmp"
    logs = root / "logs"
    lib = root / "library"
    runtime = root / "runtime"
    for directory in (home, config, cache, data, state, tmp, logs, lib, runtime):
        directory.mkdir(parents=True, exist_ok=True)
    config_app_dir = config / "fullfold"
    config_app_dir.mkdir(parents=True, exist_ok=True)
    runtime.chmod(0o700)
    settings_file = config_app_dir / "settings.json"
    path = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"
    if tool_path_prefix:
        path = f"{tool_path_prefix}:{path}"
    env = {
        "PATH": path,
        "HOME": str(home),
        "USERPROFILE": str(home),
        "XDG_CONFIG_HOME": str(config),
        "XDG_CACHE_HOME": str(cache),
        "XDG_DATA_HOME": str(data),
        "XDG_STATE_HOME": str(state),
        "TMPDIR": str(tmp),
        "TMP": str(tmp),
        "TEMP": str(tmp),
        "XDG_RUNTIME_DIR": str(runtime),
        "FULLFOLD_LOG_DIR": str(logs),
        "FULLFOLD_CONFIG": str(settings_file),
        "FULLFOLD_LIBRARY": str(lib),
        "FULLFOLD_DEV_EDITION": "0",
        "LANG": "C.UTF-8",
        "LC_ALL": "C.UTF-8",
    }
    if extra:
        env.update(extra)
    return env


def _run_isolated(
    cmd: list[str],
    *,
    cwd: Path,
    env: dict[str, str],
    timeout: float,
) -> subprocess.CompletedProcess:
    return subprocess.run(
        cmd,
        cwd=str(cwd),
        env=env,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=timeout,
    )


def _write_verification(path: Path, payload: dict) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(
        json.dumps(payload, ensure_ascii=False, indent=2, sort_keys=True) + "\n",
        encoding="utf-8",
    )


def verify_package(
    *,
    tag: str,
    version: str,
    commit: str,
    arch: str,
    package_dir: Path,
    artifact_name: str | None = None,
    expected_sha256: str | None = None,
    out: Path | None = None,
    ready_timeout: float = 90.0,
    tool_path_prefix: str | None = None,
) -> dict:
    started_at = _now_iso()
    expected_tag = f"v{version}"
    if tag != expected_tag:
        raise ValueError(f"错版本：tag {tag} 与 version {version} 不一致")
    if arch != ARCH:
        raise ValueError(f"不支持的架构：{arch}（仅支持 {ARCH}）")
    if not COMMIT_RE.match(commit):
        raise ValueError(f"commit 必须是完整 40 位小写 SHA：{commit!r}")
    expected_name = linux_artifact_name(tag)
    if artifact_name is None:
        artifact_name = expected_name
    if artifact_name != expected_name:
        raise ValueError(f"产物名 {artifact_name!r} 与目标版本期望 {expected_name!r} 不一致")
    package_dir = Path(package_dir).resolve()
    package_file = package_dir / artifact_name
    checksums_file = package_dir / CHECKSUM_FILE
    checks: dict[str, dict] = {}
    observed: dict = {}

    def record(name: str, passed: bool, detail: str) -> bool:
        checks[name] = {"passed": bool(passed), "detail": detail}
        return passed

    def finish(passed: bool) -> dict:
        payload = {
            "schema": CANDIDATE_SCHEMA,
            "passed": bool(passed),
            "tag": tag,
            "version": version,
            "commit": commit,
            "arch": arch,
            "platform": "linux",
            "artifact_name": artifact_name,
            "package_sha256": checks.get("package_sha256", {}).get("sha256", ""),
            "package_bytes": checks.get("package_sha256", {}).get("bytes", 0),
            "job": CANDIDATE_VERIFY_JOB,
            "environment": {
                "kind": "clean-linux-container",
                "isolated_home": True,
                "isolated_xdg": True,
                "inherited_build_workspace": False,
                "dev_edition": False,
            },
            "checks": {
                name: {"passed": item["passed"], "detail": item["detail"]}
                for name, item in checks.items()
            },
            "observed": observed,
            "started_at": started_at,
            "completed_at": _now_iso(),
        }
        if out is not None:
            _write_verification(Path(out), payload)
        return payload

    if not package_file.is_file():
        record("package_sha256", False, f"缺包：原包不存在：{package_file}")
        return finish(False)
    if not checksums_file.is_file():
        record("package_sha256", False, f"缺包：缺少 {CHECKSUM_FILE}")
        return finish(False)
    listed, parse_errors = release_verify.parse_checksums(
        checksums_file.read_text(encoding="utf-8")
    )
    actual_sha = _sha256_file(package_file)
    actual_bytes = package_file.stat().st_size
    checksum_ok = not parse_errors and listed == {artifact_name: actual_sha}
    if expected_sha256 is not None and actual_sha != expected_sha256:
        checksum_ok = False
    checks["package_sha256"] = {
        "passed": checksum_ok,
        "detail": (
            f"核对入包 {artifact_name} 字节数与 SHA-256={actual_sha}"
            if checksum_ok
            else f"入包 SHA-256/校验和不匹配（实际 {actual_sha}，清单 {listed}，解析错误 {parse_errors}）"
        ),
        "sha256": actual_sha,
        "bytes": actual_bytes,
    }
    if not checksum_ok:
        return finish(False)

    with tempfile.TemporaryDirectory(prefix="fullfold-candidate-verify-") as tmp_raw:
        work = Path(tmp_raw)
        extract_dir = work / "extracted"
        extract_dir.mkdir()
        # 安全解包：只允许相对常规文件，拒绝绝对路径、..、软链接/硬链接与设备文件。
        extract_errors: list[str] = []
        try:
            with tarfile.open(package_file, "r:gz") as archive:
                members = archive.getmembers()
                root_names = {member.name.split("/", 1)[0] for member in members if member.name}
                expected_root = f"fullfold-{tag}-linux-{ARCH}"
                if root_names != {expected_root}:
                    extract_errors.append(
                        f"tar 顶层目录 {sorted(root_names)} 与期望 {expected_root} 不一致"
                    )
                for member in members:
                    name = member.name
                    if name.startswith("/") or ".." in Path(name).parts:
                        extract_errors.append(f"tar 包含非法路径：{name}")
                        continue
                    target = (extract_dir / name).resolve()
                    if not str(target).startswith(str(extract_dir.resolve())):
                        extract_errors.append(f"tar 路径逃逸：{name}")
                        continue
                    if member.issym() or member.islnk() or not (member.isfile() or member.isdir()):
                        extract_errors.append(f"tar 包含不允许的条目类型：{name}")
            if not extract_errors:
                with tarfile.open(package_file, "r:gz") as archive:
                    archive.extractall(extract_dir)
        except (tarfile.TarError, OSError) as exc:
            extract_errors.append(f"解包失败：{exc}")
        package_root = None
        if not extract_errors:
            dirs = [item for item in extract_dir.iterdir() if item.is_dir()]
            if len(dirs) != 1:
                extract_errors.append(f"解包后顶层目录不是唯一目录：{[item.name for item in extract_dir.iterdir()]}")
            else:
                package_root = dirs[0]
        if package_root is not None:
            missing_files = [name for name in EXPECTED_PACKAGE_FILES if not (package_root / name).is_file()]
            if missing_files:
                extract_errors.append(f"解包缺少预期文件：{', '.join(missing_files)}")
            for exe in ("fullfold", "fullfold-cli"):
                path = package_root / exe
                if path.is_file() and not os.access(path, os.X_OK):
                    extract_errors.append(f"解包后 {exe} 不可执行")
        record(
            "extract_clean",
            not extract_errors,
            "全新临时目录安全解包并核对预期文件/可执行位" if not extract_errors else "；".join(extract_errors),
        )
        if extract_errors or package_root is None:
            return finish(False)

        env_root = work / "isolated"
        env = _isolated_env(env_root, tool_path_prefix=tool_path_prefix)
        settings_path = Path(env["FULLFOLD_CONFIG"])
        settings_path.write_text(
            json.dumps(
                {
                    "cli_enabled": True,
                    "cli_write_enabled": True,
                    "last": env["FULLFOLD_LIBRARY"],
                },
                ensure_ascii=False,
            ),
            encoding="utf-8",
        )
        # 隔离图库最小种子（.fullfold/library.json）：CLI/桌面只打开已有图库，不在无库时自动建库。
        lib_meta = Path(env["FULLFOLD_LIBRARY"]) / ".fullfold"
        lib_meta.mkdir(parents=True, exist_ok=True)
        (lib_meta / "library.json").write_text(
            json.dumps(
                {
                    "schema_version": 1,
                    "revision": 0,
                    "id": "lib_01j9x2k4m8q0r3s5t7v9w1y3z4",
                    "name": "Candidate Verification",
                    "folders": [],
                    "clip_tags": [],
                    "gallery_tags": [],
                },
                ensure_ascii=False,
            ),
            encoding="utf-8",
        )
        cli = package_root / "fullfold-cli"
        app = package_root / "fullfold"

        # 1) CLI 版本（不启动桌面、不读继承环境）。
        try:
            version_proc = _run_isolated(
                [str(cli), "--version"], cwd=work, env=env, timeout=30
            )
            expected_version_line = f"fullfold-cli {version}"
            version_ok = version_proc.returncode == 0 and version_proc.stdout.strip() == expected_version_line
            observed["cli_version"] = version_proc.stdout.strip()
            record(
                "cli_version",
                version_ok,
                f"独立环境运行 fullfold-cli --version → {version_proc.stdout.strip()!r}（rc={version_proc.returncode}）",
            )
        except (OSError, subprocess.TimeoutExpired) as exc:
            record("cli_version", False, f"fullfold-cli --version 失败：{exc}")
        if not checks["cli_version"]["passed"]:
            return finish(False)

        # 2) 核心库读写（隔离配置/图库；导入合成 Markdown 后读取统计与列表）。
        library_ok = False
        library_detail = ""
        try:
            fixture = work / "candidate-fixture.md"
            fixture.write_text(
                "# Candidate Cold Start Fixture\n\n"
                "Synthetic content for isolated release package verification.\n"
                "\n"
                "- 核心库冷启动验证\n- 合成样本，不含真实用户数据\n",
                encoding="utf-8",
            )
            base = [str(cli), "--config", str(settings_path), "--library", env["FULLFOLD_LIBRARY"]]
            imp = _run_isolated(
                [*base, "import", str(fixture), "--title", "Candidate Cold Start Fixture"],
                cwd=work,
                env=env,
                timeout=60,
            )
            status_proc = _run_isolated(
                [str(cli), "--json", "--config", str(settings_path), "--library", env["FULLFOLD_LIBRARY"], "status"],
                cwd=work,
                env=env,
                timeout=60,
            )
            imported = False
            total = 0
            if status_proc.returncode == 0:
                try:
                    payload = json.loads(status_proc.stdout)
                    counts = payload.get("counts") if isinstance(payload, dict) else None
                    raw_total = counts.get("total") if isinstance(counts, dict) else None
                    total = raw_total if _is_int(raw_total) and raw_total >= 0 else 0
                    imported = total >= 1
                except json.JSONDecodeError:
                    imported = False
            library_ok = imp.returncode == 0 and status_proc.returncode == 0 and imported
            observed["import_returncode"] = imp.returncode
            observed["status_returncode"] = status_proc.returncode
            observed["library_total"] = total
            library_detail = (
                f"隔离配置/图库导入合成 Markdown 后 status 返回 total={total}"
                if library_ok
                else f"核心库读写失败（import rc={imp.returncode}，status rc={status_proc.returncode}，total={total}）"
            )
        except (OSError, subprocess.TimeoutExpired) as exc:
            library_detail = f"核心库检查异常：{exc}"
        record("core_library", library_ok, library_detail)
        if not library_ok:
            return finish(False)

        # 3) 原包桌面进程在干净容器内用 Xvfb 启动，检查 READY、可见窗口与重启。
        def launch_once(label: str) -> tuple[bool, int | None, list[str], str]:
            out_file = work / f"{label}.stdout.log"
            err_file = work / f"{label}.stderr.log"
            window_file = work / f"{label}.window-ids.log"
            response_file = work / f"{label}.ui-response.log"
            app_env = dict(env)
            app_env["FULLFOLD_PERF"] = "1"
            wrapper = work / f"{label}-run.sh"
            wrapper.write_text(
                "#!/bin/bash\n"
                "set -u\n"
                f"OUT={shlex_quote(str(out_file))}\n"
                f"ERR={shlex_quote(str(err_file))}\n"
                f"WINDOWS={shlex_quote(str(window_file))}\n"
                f"UIRESP={shlex_quote(str(response_file))}\n"
                f"APP={shlex_quote(str(app))}\n"
                "CWD=" + shlex_quote(str(work)) + "\n"
                f"READY_TIMEOUT={int(ready_timeout)}\n"
                f"PIDFILE={shlex_quote(str(work / (label + '.pid')))}\n"
                "cd \"$CWD\"\n"
                "\"$APP\" >\"$OUT\" 2>\"$ERR\" &\n"
                "pid=$!\n"
                "echo \"$pid\" > \"$PIDFILE\"\n"
                "deadline=$(( $(date +%s) + READY_TIMEOUT ))\n"
                "ready=0\n"
                "while [ \"$(date +%s)\" -lt \"$deadline\" ]; do\n"
                "  if ! kill -0 \"$pid\" 2>/dev/null; then break; fi\n"
                "  if grep -q '^READY ' \"$OUT\" 2>/dev/null; then ready=1; break; fi\n"
                "  sleep 0.2\n"
                "done\n"
                "if [ \"$ready\" -ne 1 ]; then\n"
                "  kill -TERM \"$pid\" 2>/dev/null || true\n"
                "  sleep 1\n"
                "  kill -KILL \"$pid\" 2>/dev/null || true\n"
                "  wait \"$pid\" 2>/dev/null || true\n"
                "  echo 'not-ready' > \"$WINDOWS\"\n"
                "  exit 11\n"
                "fi\n"
                "if ! command -v xdotool >/dev/null 2>&1; then\n"
                "  echo 'missing-xdotool' > \"$WINDOWS\"\n"
                "  kill -TERM \"$pid\" 2>/dev/null || true\n"
                "  exit 12\n"
                "fi\n"
                "for attempt in 1 2 3 4 5 6 7 8 9 10; do\n"
                "  ids=\"$(xdotool search --onlyvisible --pid \"$pid\" 2>/dev/null || true)\"\n"
                "  if [ -z \"$ids\" ]; then ids=\"$(xdotool search --onlyvisible --name 'Fullfold' 2>/dev/null || true)\"; fi\n"
                "  if [ -z \"$ids\" ]; then ids=\"$(xdotool search --onlyvisible --class 'fullfold' 2>/dev/null || true)\"; fi\n"
                "  if [ -n \"$ids\" ]; then printf '%s\\n' \"$ids\" > \"$WINDOWS\"; break; fi\n"
                "  sleep 0.5\n"
                "done\n"
                "first_id=\"$(printf '%s\\n' \"$ids\" | head -n 1)\"\n"
                "geom=\"$(xdotool getwindowgeometry --shell \"$first_id\" 2>/dev/null || true)\"\n"
                "if ! printf '%s\\n' \"$geom\" | grep -q '^WIDTH=[1-9]' || ! printf '%s\\n' \"$geom\" | grep -q '^HEIGHT=[1-9]'; then exit 14; fi\n"
                "if ! command -v xwd >/dev/null 2>&1; then\n"
                "  echo 'missing-xwd' > \"$WINDOWS\"\n"
                "  kill -TERM \"$pid\" 2>/dev/null || true\n"
                "  exit 16\n"
                "fi\n"
                "before=\"$(pwd)/ui-before.xwd\"\n"
                "after=\"$(pwd)/ui-after.xwd\"\n"
                "ui_ok=0\n"
                "ui_op=''\n"
                "if xwd -root -silent -out \"$before\" 2>/dev/null && [ -s \"$before\" ]; then\n"
                "  for spec in 'ctrl+comma' 'ctrl+2'; do\n"
                "    xdotool windowfocus \"$first_id\" 2>/dev/null || true\n"
                "    xdotool key --clearmodifiers \"$spec\" 2>/dev/null || true\n"
                "    sleep 1.0\n"
                "    rm -f \"$after\"\n"
                "    if xwd -root -silent -out \"$after\" 2>/dev/null && [ -s \"$after\" ] && ! cmp -s \"$before\" \"$after\"; then\n"
                "      ui_ok=1; ui_op=\"$spec\"; break\n"
                "    fi\n"
                "    xdotool key --clearmodifiers --window \"$first_id\" \"$spec\" 2>/dev/null || true\n"
                "    sleep 1.0\n"
                "    rm -f \"$after\"\n"
                "    if xwd -root -silent -out \"$after\" 2>/dev/null && [ -s \"$after\" ] && ! cmp -s \"$before\" \"$after\"; then\n"
                "      ui_ok=1; ui_op=\"$spec\"; break\n"
                "    fi\n"
                "  done\n"
                "fi\n"
                "if [ \"$ui_ok\" -ne 1 ]; then exit 17; fi\n"
                "printf '%s\\n' \"$ui_op\" > \"$UIRESP\"\n"
                "sleep 0.3\n"
                "if ! kill -0 \"$pid\" 2>/dev/null; then exit 15; fi\n"
                "kill -TERM \"$pid\" 2>/dev/null || true\n"
                "for _ in 1 2 3 4 5 6 7 8 9 10; do\n"
                "  if ! kill -0 \"$pid\" 2>/dev/null; then break; fi\n"
                "  sleep 0.3\n"
                "done\n"
                "kill -KILL \"$pid\" 2>/dev/null || true\n"
                "wait \"$pid\" 2>/dev/null || true\n"
                "if [ -s \"$WINDOWS\" ]; then exit 0; fi\n"
                "exit 13\n",
                encoding="utf-8",
            )
            wrapper.chmod(0o755)
            try:
                proc = subprocess.run(
                    [
                        "xvfb-run",
                        "-a",
                        "-s",
                        "-screen 0 1360x860x24 -ac +extension GLX +render -noreset",
                        "bash",
                        str(wrapper),
                    ],
                    cwd=str(work),
                    env=app_env,
                    capture_output=True,
                    text=True,
                    encoding="utf-8",
                    errors="replace",
                    timeout=ready_timeout + 60,
                )
            except (OSError, subprocess.TimeoutExpired) as exc:
                return False, None, [], f"启动包装异常：{exc}"
            window_ids: list[str] = []
            if window_file.is_file():
                window_ids = [
                    line.strip()
                    for line in window_file.read_text(encoding="utf-8").splitlines()
                    if line.strip()
                ]
            stdout = out_file.read_text(encoding="utf-8", errors="replace") if out_file.is_file() else ""
            stderr = err_file.read_text(encoding="utf-8", errors="replace") if err_file.is_file() else ""
            ready_seen = any(line.startswith("READY ") for line in stdout.splitlines())
            ui_response = (
                response_file.read_text(encoding="utf-8").strip()
                if response_file.is_file()
                else ""
            )
            error_detail = (
                f"rc={proc.returncode} ready={ready_seen} windows={window_ids}"
                + (f" ui_response={ui_response}" if ui_response else "")
            )
            tail = (stderr or stdout).strip().splitlines()[-5:]
            if tail:
                error_detail += " tail=" + " | ".join(tail)
            return (
                proc.returncode == 0 and ready_seen and bool(window_ids),
                None,
                window_ids,
                error_detail,
            )

        cold_ok, _pid, cold_windows, cold_detail = launch_once("cold-start")
        record(
            "cold_start",
            cold_ok,
            f"原包桌面进程在干净容器 Xvfb 中输出 READY 并保持运行（{cold_detail}）"
            if cold_ok
            else f"原包冷启动失败：{cold_detail}",
        )
        window_ok = cold_ok and bool(cold_windows)
        ui_op = ""
        if cold_ok and "ui_response=" in cold_detail:
            ui_op = cold_detail.split("ui_response=", 1)[1].split()[0]
        record(
            "window_visible",
            window_ok,
            (
                f"xdotool 发现可见窗口 ID={cold_windows}，发送 {ui_op} 后 Xvfb 画面发生可观测变化"
                if ui_op
                else f"xdotool 发现可见窗口 ID={cold_windows}，但未观测到界面响应"
            )
            if window_ok
            else f"未发现可见窗口或界面无可观测响应（{cold_detail}）",
        )
        observed["ui_operation"] = ui_op
        if not (cold_ok and window_ok):
            return finish(False)

        restart_ok, _pid2, restart_windows, restart_detail = launch_once("restart")
        # 重启后再次核对核心库仍可读（同一隔离图库）。
        try:
            status_after = _run_isolated(
                [str(cli), "--json", "--config", str(settings_path), "--library", env["FULLFOLD_LIBRARY"], "status"],
                cwd=work,
                env=env,
                timeout=60,
            )
            after_total = 0
            if status_after.returncode == 0:
                payload = json.loads(status_after.stdout)
                counts = payload.get("counts") if isinstance(payload, dict) else None
                raw_total = counts.get("total") if isinstance(counts, dict) else None
                after_total = raw_total if _is_int(raw_total) and raw_total >= 0 else 0
            restart_ok = restart_ok and after_total >= 1
            observed["restart_library_total"] = after_total
            observed["restart_window_ids"] = restart_windows
            restart_detail += f" library_total_after_restart={after_total}"
        except (OSError, subprocess.TimeoutExpired, json.JSONDecodeError) as exc:
            restart_ok = False
            restart_detail += f" 重启后核心库读取异常：{exc}"
        record(
            "restart",
            restart_ok,
            f"同一隔离图库二次冷启动输出 READY、窗口可见且核心库仍可读（{restart_detail}）"
            if restart_ok
            else f"重启验证失败：{restart_detail}",
        )
        return finish(all(item["passed"] for item in checks.values()))


def shlex_quote(value: str) -> str:
    import shlex

    return shlex.quote(value)


# ---------------------------------------------------------------------------
# manifest 写入（clean cold start job 最后一步）
# ---------------------------------------------------------------------------


def write_manifest(
    *,
    tag: str,
    version: str,
    commit: str,
    arch: str,
    repository: str,
    run_id: int,
    run_attempt: int,
    event: str,
    ref: str,
    head_branch: str,
    workflow: str,
    workflow_ref: str,
    package_dir: Path,
    artifact_name: str,
    verification_path: Path,
    out: Path,
) -> dict:
    if tag != f"v{version}":
        raise ValueError(f"错版本：tag {tag} 与 version {version} 不一致")
    if not COMMIT_RE.match(commit):
        raise ValueError("commit 必须是完整 40 位小写 SHA")
    if arch != ARCH:
        raise ValueError(f"不支持的架构：{arch!r}")
    if workflow != CI_WORKFLOW_PATH:
        raise ValueError(f"workflow 必须是 {CI_WORKFLOW_PATH}")
    if not ci_gate.REPO_RE.fullmatch(repository):
        raise ValueError(f"repository 非法：{repository!r}")
    if event != "workflow_dispatch":
        raise ValueError("候选 manifest 只能由 workflow_dispatch 运行生成")
    expected_name = linux_artifact_name(tag)
    if artifact_name != expected_name:
        raise ValueError(f"artifact_name 期望 {expected_name}")
    package_file = Path(package_dir) / artifact_name
    if not package_file.is_file():
        raise ValueError(f"缺包：找不到原包 {package_file}")
    actual_sha = _sha256_file(package_file)
    actual_bytes = package_file.stat().st_size
    verification = json.loads(Path(verification_path).read_text(encoding="utf-8"))
    verification_errors = validate_verification(
        verification,
        tag=tag,
        version=version,
        commit=commit,
        arch=arch,
        artifact_name=artifact_name,
    )
    if verification_errors:
        raise ValueError("干净环境验证记录无效：" + "；".join(verification_errors))
    if verification.get("package_sha256") != actual_sha:
        raise ValueError("验证记录 package_sha256 与实际原包 SHA-256 不一致")
    if verification.get("package_bytes") != actual_bytes:
        raise ValueError("验证记录 package_bytes 与实际原包字节数不一致")
    manifest = {
        "schema": CANDIDATE_SCHEMA,
        "repository": repository,
        "workflow": workflow,
        "workflow_ref": workflow_ref,
        "run": {
            "id": run_id,
            "attempt": run_attempt,
            "event": event,
            "ref": ref,
            "head_branch": head_branch,
            "head_sha": commit,
            "path": workflow,
            "build_job": CANDIDATE_BUILD_JOB,
            "verify_job": CANDIDATE_VERIFY_JOB,
        },
        "candidate": {
            "commit": commit,
            "tag": tag,
            "version": version,
            "arch": arch,
            "platform": "linux",
        },
        "linux": {
            "artifact_name": artifact_name,
            "artifact_bytes": actual_bytes,
            "sha256": actual_sha,
            "checksums_file": CHECKSUM_FILE,
            "source_artifact": CANDIDATE_ARTIFACT,
            "verification": verification,
        },
        "generated_at": _now_iso(),
    }
    out_path = Path(out)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(
        json.dumps(manifest, ensure_ascii=False, indent=2, sort_keys=True) + "\n",
        encoding="utf-8",
    )
    return manifest


# ---------------------------------------------------------------------------
# 离线自测（正例 + 错 SHA/错版本/缺包/过期/篡改/错来源/必要检查失败/缺失/预演）
# ---------------------------------------------------------------------------


def _git_fixture(root: Path) -> tuple[str, str]:
    (root / "Cargo.toml").write_text(
        '[workspace.package]\nversion = "1.2.3"\n', encoding="utf-8"
    )
    env = dict(os.environ)
    env.update(
        {
            "GIT_AUTHOR_NAME": "alice",
            "GIT_AUTHOR_EMAIL": "alice@example.com",
            "GIT_COMMITTER_NAME": "alice",
            "GIT_COMMITTER_EMAIL": "alice@example.com",
        }
    )
    for cmd in (
        ["git", "-C", str(root), "init", "-q"],
        ["git", "-C", str(root), "add", "Cargo.toml"],
        ["git", "-C", str(root), "commit", "-q", "-m", "fixture"],
    ):
        subprocess.run(cmd, check=True, capture_output=True, env=env)
    sha = subprocess.run(
        ["git", "-C", str(root), "rev-parse", "HEAD"],
        check=True,
        capture_output=True,
        text=True,
        env=env,
    ).stdout.strip()
    return sha, "1.2.3"


def _make_candidate_package(root: Path, tag: str, *, fake_binaries: bool = False) -> tuple[Path, str, bytes]:
    pkg_dir = root / "package"
    pkg_dir.mkdir(parents=True, exist_ok=True)
    stage = root / "stage"
    bundle = stage / f"fullfold-{tag}-linux-{ARCH}"
    bundle.mkdir(parents=True, exist_ok=True)
    (bundle / "LICENSE").write_text("fixture license\n", encoding="utf-8")
    (bundle / "fullfold.png").write_bytes(b"fixture-png")
    if fake_binaries:
        # 本机替代夹具：仅验证脚本的隔离流程与失败判定，不代表真实 Linux 干净冷启动。
        (bundle / "fullfold-cli").write_text(
            "#!/bin/bash\n"
            "set -e\n"
            "case \"${1:-}\" in\n"
            "  --version) echo \"fullfold-cli 1.2.3\" ;;\n"
            "  --config)\n"
            "    if printf '%s\\n' \"$@\" | grep -q 'import'; then\n"
            "      echo ''\n"
            "    elif printf '%s\\n' \"$@\" | grep -q 'status'; then\n"
            "      echo '{\"ok\":true,\"counts\":{\"total\":1,\"active\":1}}'\n"
            "    fi ;;\n"
            "  *) exit 0 ;;\n"
            "esac\n",
            encoding="utf-8",
        )
        (bundle / "fullfold").write_text(
            "#!/bin/bash\n"
            "trap 'exit 0' TERM INT\n"
            "echo 'READY total=1 in 12ms proc=4ms'\n"
            "while :; do sleep 0.2; done\n",
            encoding="utf-8",
        )
    else:
        (bundle / "fullfold-cli").write_bytes(b"#!/bin/sh\nexit 0\n")
        (bundle / "fullfold").write_bytes(b"#!/bin/sh\nexit 0\n")
    for exe in ("fullfold", "fullfold-cli"):
        (bundle / exe).chmod(0o755)
    artifact_name = linux_artifact_name(tag)
    artifact_path = pkg_dir / artifact_name
    with tarfile.open(artifact_path, "w:gz") as archive:
        archive.add(bundle, arcname=bundle.name)
    checksum = _sha256_file(artifact_path)
    (pkg_dir / CHECKSUM_FILE).write_text(
        f"{checksum}  {artifact_name}\n", encoding="utf-8"
    )
    return pkg_dir, checksum, artifact_path.read_bytes()


def _verification_payload(
    *,
    tag: str,
    version: str,
    commit: str,
    artifact_name: str,
    sha: str,
    size: int,
    passed: bool = True,
) -> dict:
    checks = {
        name: {"passed": passed, "detail": "fixture check detail"}
        for name in REQUIRED_VERIFICATION_CHECKS
    }
    return {
        "schema": CANDIDATE_SCHEMA,
        "passed": passed,
        "tag": tag,
        "version": version,
        "commit": commit,
        "arch": ARCH,
        "platform": "linux",
        "artifact_name": artifact_name,
        "package_sha256": sha,
        "package_bytes": size,
        "job": CANDIDATE_VERIFY_JOB,
        "environment": {
            "kind": "clean-linux-container",
            "isolated_home": True,
            "isolated_xdg": True,
            "inherited_build_workspace": False,
            "dev_edition": False,
        },
        "checks": checks,
        "observed": {},
        "started_at": "2026-01-01T00:00:00Z",
        "completed_at": "2026-01-01T00:00:10Z",
    }


def _fixture_manifest(
    root: Path,
    *,
    tag: str,
    version: str,
    commit: str,
    run_id: int,
    run_attempt: int,
    pkg_dir: Path,
    artifact_name: str,
    manifest_path: Path,
) -> dict:
    ver_path = root / "verification.json"
    artifact = pkg_dir / artifact_name
    ver = _verification_payload(
        tag=tag,
        version=version,
        commit=commit,
        artifact_name=artifact_name,
        sha=_sha256_file(artifact),
        size=artifact.stat().st_size,
    )
    _write_verification(ver_path, ver)
    return write_manifest(
        tag=tag,
        version=version,
        commit=commit,
        arch=ARCH,
        repository="alice/fullfold",
        run_id=run_id,
        run_attempt=run_attempt,
        event="workflow_dispatch",
        ref="refs/heads/release-candidate",
        head_branch="release-candidate",
        workflow=CI_WORKFLOW_PATH,
        workflow_ref=f"alice/fullfold/{CI_WORKFLOW_PATH}@refs/heads/release-candidate",
        package_dir=pkg_dir,
        artifact_name=artifact_name,
        verification_path=ver_path,
        out=manifest_path,
    )


def _fixture_run(
    run_id: int,
    sha: str,
    *,
    event: str = "workflow_dispatch",
    status: str = "completed",
    conclusion: str | None = "success",
    run_attempt: int = 1,
    head_branch: str = "release-candidate",
    repo: str = "alice/fullfold",
    head_repo: str | None = None,
    path: str = CI_WORKFLOW_PATH,
    jobs: list[dict] | None = None,
    created_at: str = "2026-01-01T00:00:00Z",
) -> dict:
    job_names = [
        name for _key, name in ci_gate.REQUIRED_JOBS
    ] + [CANDIDATE_BUILD_JOB, CANDIDATE_VERIFY_JOB]
    if jobs is None:
        jobs = [
            {"name": name, "status": "completed", "conclusion": "success"}
            for name in job_names
        ]
    return {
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
        "ref": f"refs/heads/{head_branch}" if event == "workflow_dispatch" else "refs/heads/main",
        "html_url": f"https://example.invalid/actions/runs/{run_id}",
        "created_at": created_at,
        "updated_at": created_at,
        "run_started_at": created_at,
        "jobs": jobs,
    }


def _fake_candidate_runner(
    runs: list[dict],
    artifact_maps: dict[int, dict[str, list[dict]]],
    downloads: dict[tuple[int, str], Path],
    *,
    fail_jobs_for: int | None = None,
):
    calls: list[list[str]] = []

    def runner(cmd: list[str], *, cwd=None) -> RunResult:
        calls.append(list(cmd))
        if cmd[:2] == ["gh", "api"] and len(cmd) >= 3:
            endpoint = cmd[2]
            if "/actions/workflows/ci.yml/runs" in endpoint:
                return RunResult(0, json.dumps({"workflow_runs": runs}), "")
            match = re.search(r"/actions/runs/(\d+)/attempts/(\d+)/jobs", endpoint)
            if match:
                rid = int(match.group(1))
                if fail_jobs_for == rid:
                    return RunResult(1, "", "simulated jobs api failure")
                fixture = next((run for run in runs if run.get("id") == rid), None)
                if fixture is None:
                    return RunResult(1, "", "run not found")
                return RunResult(0, json.dumps({"jobs": fixture.get("jobs", [])}), "")
            match = re.search(r"/actions/runs/(\d+)/artifacts", endpoint)
            if match:
                rid = int(match.group(1))
                arts = artifact_maps.get(rid)
                if arts is None:
                    return RunResult(1, "", "artifacts unavailable")
                return RunResult(0, json.dumps({"artifacts": arts}), "")
            return RunResult(1, "", f"unknown api endpoint: {endpoint}")
        if cmd[:2] == ["gh", "run"] and len(cmd) >= 3 and cmd[2] == "download":
            try:
                rid = int(cmd[3])
                name = cmd[cmd.index("-n") + 1]
                dest = Path(cmd[cmd.index("-D") + 1])
            except (ValueError, IndexError):
                return RunResult(2, "", "bad download args")
            source = downloads.get((rid, name))
            if source is None or not source.is_dir():
                return RunResult(1, "", "artifact not found")
            dest.mkdir(parents=True, exist_ok=True)
            for item in source.iterdir():
                if item.is_file():
                    shutil.copy2(item, dest / item.name)
            return RunResult(0, "", "")
        if cmd[:2] == ["gh", "repo"]:
            return RunResult(0, "alice/fullfold\n", "")
        return RunResult(1, "", f"unexpected command: {cmd}")

    return runner, calls


def self_test() -> int:
    cases: list[tuple[str, bool]] = []

    def expect(name: str, ok: bool) -> None:
        cases.append((name, bool(ok)))

    with tempfile.TemporaryDirectory(prefix="fullfold-candidate-test-") as raw_tmp:
        root = Path(raw_tmp)
        repo_root = root / "repo"
        repo_root.mkdir()
        sha, version = _git_fixture(repo_root)
        tag = f"v{version}"
        pkg_dir, pkg_sha, pkg_bytes = _make_candidate_package(root, tag)
        artifact_name = linux_artifact_name(tag)

        def build_fixture(case_name: str, *, run_id: int = 100, run_attempt: int = 1):
            case_root = root / case_name
            case_root.mkdir(parents=True, exist_ok=True)
            manifest_path = case_root / "candidate-manifest.json"
            manifest = _fixture_manifest(
                case_root,
                tag=tag,
                version=version,
                commit=sha,
                run_id=run_id,
                run_attempt=run_attempt,
                pkg_dir=pkg_dir,
                artifact_name=artifact_name,
                manifest_path=manifest_path,
            )
            manifest_dir = case_root / "release-candidate-manifest"
            manifest_dir.mkdir()
            shutil.copy2(manifest_path, manifest_dir / CANDIDATE_MANIFEST_FILE)
            pkg_artifact_dir = case_root / "release-candidate-linux"
            pkg_artifact_dir.mkdir()
            shutil.copy2(pkg_dir / artifact_name, pkg_artifact_dir / artifact_name)
            shutil.copy2(pkg_dir / CHECKSUM_FILE, pkg_artifact_dir / CHECKSUM_FILE)
            run = _fixture_run(run_id, sha, run_attempt=run_attempt)
            artifacts = [
                {
                    "id": 5001,
                    "name": CANDIDATE_ARTIFACT,
                    "expired": False,
                    "size_in_bytes": sum(p.stat().st_size for p in pkg_artifact_dir.iterdir()),
                },
                {
                    "id": 5002,
                    "name": CANDIDATE_MANIFEST_ARTIFACT,
                    "expired": False,
                    "size_in_bytes": (manifest_dir / CANDIDATE_MANIFEST_FILE).stat().st_size,
                },
            ]
            return {
                "case_root": case_root,
                "manifest": manifest,
                "manifest_path": manifest_path,
                "manifest_dir": manifest_dir,
                "pkg_dir": pkg_artifact_dir,
                "run": run,
                "runs": [run],
                "artifacts": {run_id: artifacts},
                "downloads": {
                    (run_id, CANDIDATE_MANIFEST_ARTIFACT): manifest_dir,
                    (run_id, CANDIDATE_ARTIFACT): pkg_artifact_dir,
                },
            }

        def run_gate(case: dict, *, tag_arg: str = tag, commit: str = "HEAD", artifact_dir: Path | None = None, verify_file: Path | None = None, manifest_out: Path | None = None):
            runner, calls = _fake_candidate_runner(case["runs"], case["artifacts"], case["downloads"])
            out = io.StringIO()
            err = io.StringIO()
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                code = evaluate_candidate_gate(
                    tag_arg,
                    commit=commit,
                    repo="alice/fullfold",
                    runner=runner,
                    root=repo_root,
                    artifact_dir=artifact_dir,
                    manifest_out=manifest_out,
                    verify_linux_file=verify_file,
                    json_output=True,
                )
            try:
                payload = json.loads(out.getvalue())
            except json.JSONDecodeError:
                payload = {"status": "parse_error", "problems": [out.getvalue(), err.getvalue()], "ok": False, "exit_code": code}
            return code, payload, calls

        # 1. 正例：同仓库同 SHA、完整 CI + 候选 jobs/manifest/干净验证/SHA 全匹配。
        case = build_fixture("positive")
        out_dir = case["case_root"] / "download"
        manifest_out = case["case_root"] / "checked-manifest.json"
        code, payload, calls = run_gate(
            case,
            artifact_dir=out_dir,
            verify_file=pkg_dir / artifact_name,
            manifest_out=manifest_out,
        )
        expect("正例：有效候选原包通过发布门禁", code == 0 and payload.get("status") == "ok")
        expect(
            "正例：下载并校验同一候选原包与 manifest",
            (out_dir / artifact_name).is_file()
            and _sha256_file(out_dir / artifact_name) == pkg_sha
            and manifest_out.is_file(),
        )

        # 2. 错 SHA / 错版本。
        bad_sha = build_fixture("wrong-sha")
        bad_sha["manifest"]["candidate"]["commit"] = "0" * 40
        (bad_sha["manifest_dir"] / CANDIDATE_MANIFEST_FILE).write_text(
            json.dumps(bad_sha["manifest"]), encoding="utf-8"
        )
        code, payload, _ = run_gate(bad_sha)
        expect(
            "负例：错 SHA 被挡",
            code == 1 and any("commit" in item or "SHA" in item for item in payload.get("problems", [])),
        )
        code, payload, _ = run_gate(case, tag_arg="v9.9.9")
        expect(
            "负例：错版本 tag 被挡",
            code == 1 and payload.get("status") == "usage_error" and any("错版本" in item for item in payload.get("problems", [])),
        )
        wrong_version = build_fixture("wrong-version")
        manifest = json.loads((wrong_version["manifest_dir"] / CANDIDATE_MANIFEST_FILE).read_text(encoding="utf-8"))
        manifest["candidate"]["version"] = "1.2.4"
        manifest["candidate"]["tag"] = "v1.2.4"
        (wrong_version["manifest_dir"] / CANDIDATE_MANIFEST_FILE).write_text(json.dumps(manifest), encoding="utf-8")
        code, payload, _ = run_gate(wrong_version)
        expect("负例：manifest 错版本被挡", code == 1 and any("版本" in item or "tag" in item for item in payload.get("problems", [])))

        # 3. 缺包。
        missing_pkg = build_fixture("missing-pkg")
        missing_pkg["artifacts"][100] = [
            item for item in missing_pkg["artifacts"][100] if item["name"] != CANDIDATE_ARTIFACT
        ]
        code, payload, _ = run_gate(missing_pkg)
        expect("负例：缺 Linux 原包 artifact 被挡", code == 1 and any("缺包" in item for item in payload.get("problems", [])))

        # 4. 过期（artifact expired）。
        expired = build_fixture("expired")
        for item in expired["artifacts"][100]:
            item["expired"] = True
        code, payload, _ = run_gate(expired)
        expect("负例：候选 artifact 过期被挡", code == 1 and any("过期" in item for item in payload.get("problems", [])))

        # 4b. 过期/取代：较新失败或运行中的候选运行使旧成功不可用。
        stale = build_fixture("superseded")
        newer_failed = _fixture_run(
            101, sha, conclusion="failure", created_at="2026-01-02T00:00:00Z"
        )
        stale["runs"].append(newer_failed)
        stale["artifacts"][101] = []
        code, payload, _ = run_gate(stale)
        expect("负例：较新候选运行失败不被旧成功掩盖", code == 1 and payload.get("status") == "failed")
        stale_running = build_fixture("newer-running")
        newer_running = _fixture_run(
            102, sha, status="in_progress", conclusion=None, created_at="2026-01-02T00:00:00Z"
        )
        stale_running["runs"].append(newer_running)
        code, payload, _ = run_gate(stale_running)
        expect("负例：较新候选运行未完成时旧候选过期被挡", code == 1 and payload.get("status") == "running")

        # 4c. 普通严格手动 CI（候选 job skipped）不算候选尝试；不覆盖旧有效候选，只有普通严格时报 missing。
        ordinary_skipped = build_fixture("ordinary-manual-ci-skipped")
        ordinary_run = _fixture_run(
            103, sha, created_at="2026-01-02T00:00:00Z"
        )
        for job in ordinary_run["jobs"]:
            if job["name"] in (CANDIDATE_BUILD_JOB, CANDIDATE_VERIFY_JOB):
                job["conclusion"] = "skipped"
        ordinary_skipped["runs"].append(ordinary_run)
        code, payload, _ = run_gate(ordinary_skipped)
        expect(
            "正例：较新普通严格手动 CI（候选 job skipped）不阻断已有可信候选",
            code == 0 and payload.get("status") == "ok",
        )
        only_ordinary = build_fixture("only-ordinary-strict")
        only_ordinary["runs"] = [ordinary_run]
        only_ordinary["artifacts"] = {}
        only_ordinary["downloads"] = {}
        code, payload, _ = run_gate(only_ordinary)
        expect(
            "回归：只有普通严格成功（候选 job skipped）明确 missing",
            code == 1
            and payload.get("status") == "missing"
            and any("candidate_tag" in item for item in payload.get("problems", [])),
        )
        newer_strict_skipped = build_fixture("newer-candidate-strict-skipped")
        skipped_strict_run = _fixture_run(
            104, sha, created_at="2026-01-02T00:00:00Z"
        )
        for job in skipped_strict_run["jobs"]:
            if job["name"] == "Real GUI Matrix Gate (Windows, strict, manual)":
                job["conclusion"] = "skipped"
        newer_strict_skipped["runs"].append(skipped_strict_run)
        code, payload, _ = run_gate(newer_strict_skipped)
        expect(
            "负例：旧可信严格候选 #100 搭新候选 #104 strict skipped 被挡",
            code == 1 and payload.get("status") == "failed",
        )
        # 4d. 可信来源/引用反例：外仓 fork、错 workflow path、PR、错 ref。
        for label, mutator, needle in (
            ("fork", lambda r, m: r.__setitem__("head_repository", {"full_name": "bob/fullfold"}), "head_repository"),
            ("wrong-path", lambda r, m: r.__setitem__("path", ".github/workflows/other.yml"), "path="),
            ("pr-event", lambda r, m: (r.__setitem__("event", "pull_request"), r.__setitem__("ref", "refs/pull/1/merge")), "event="),
            ("wrong-run-ref", lambda r, m: r.__setitem__("ref", "refs/heads/untrusted-branch"), "ref="),
        ):
            bad_source = build_fixture(f"source-{label}")
            mutator(bad_source["run"], bad_source["manifest"])
            code, payload, _ = run_gate(bad_source)
            expect(
                f"负例：候选运行来源 {label} 被挡",
                code == 1
                and payload.get("status") == "failed"
                and any(needle in item for item in payload.get("problems", [])),
            )
        # 旧可信 #100 + 新 #105 fork 候选运行亦必须阻断。
        old_plus_fork = build_fixture("old-trusted-new-fork")
        fork_run = _fixture_run(105, sha, created_at="2026-01-02T00:00:00Z")
        fork_run["head_repository"] = {"full_name": "bob/fullfold"}
        old_plus_fork["runs"].append(fork_run)
        code, payload, _ = run_gate(old_plus_fork)
        expect(
            "负例：旧可信严格候选 #100 搭新 #105 外仓 fork 被挡",
            code == 1 and payload.get("status") == "failed",
        )
        wrong_workflow_ref = build_fixture("workflow-ref-branch")
        manifest = json.loads((wrong_workflow_ref["manifest_dir"] / CANDIDATE_MANIFEST_FILE).read_text(encoding="utf-8"))
        manifest["workflow_ref"] = f"alice/fullfold/{CI_WORKFLOW_PATH}@refs/heads/untrusted-branch"
        (wrong_workflow_ref["manifest_dir"] / CANDIDATE_MANIFEST_FILE).write_text(json.dumps(manifest), encoding="utf-8")
        code, payload, _ = run_gate(wrong_workflow_ref)
        expect(
            "负例：manifest workflow_ref 未精确匹配可信分支引用被挡",
            code == 1 and any("workflow_ref" in item for item in payload.get("problems", [])),
        )
        # 4e. attempt 规则：只接受最新 attempt 且 manifest 同 attempt；显式重跑成功 attempt 可用。
        attempt_mismatch = build_fixture("attempt-mismatch", run_attempt=2)
        # build_fixture 用同一 attempt 写 manifest；再改成旧 attempt 1 模拟旧包混入。
        manifest = json.loads((attempt_mismatch["manifest_dir"] / CANDIDATE_MANIFEST_FILE).read_text(encoding="utf-8"))
        manifest["run"]["attempt"] = 1
        (attempt_mismatch["manifest_dir"] / CANDIDATE_MANIFEST_FILE).write_text(json.dumps(manifest), encoding="utf-8")
        code, payload, _ = run_gate(attempt_mismatch)
        expect(
            "负例：run attempt 2 拒绝旧 attempt 1 候选原包",
            code == 1 and any("attempt" in item for item in payload.get("problems", [])),
        )
        attempt_match = build_fixture("attempt-match", run_attempt=2)
        code, payload, _ = run_gate(attempt_match)
        expect(
            "正例：最新 attempt 2 的候选原包与 manifest attempt 一致可通过",
            code == 0 and payload.get("status") == "ok",
        )

        # 5. 字节篡改。
        tampered = build_fixture("tampered")
        tfile = tampered["pkg_dir"] / artifact_name
        tfile.write_bytes(tfile.read_bytes() + b"tamper")
        code, payload, _ = run_gate(tampered, artifact_dir=tampered["case_root"] / "out")
        expect("负例：候选 artifact 字节篡改被挡", code == 1 and any("篡改" in item or "SHA-256" in item for item in payload.get("problems", [])))
        local_tampered = case["case_root"] / "local-tampered.tar.gz"
        local_tampered.write_bytes(pkg_bytes + b"x")
        code, payload, _ = run_gate(case, verify_file=local_tampered)
        expect("负例：待发布本地 Linux 原包篡改被挡", code == 1 and any("篡改" in item for item in payload.get("problems", [])))

        # 6. 错来源（manifest 仓库/工作流/引用/验证环境）。
        wrong_source = build_fixture("wrong-source")
        manifest = json.loads((wrong_source["manifest_dir"] / CANDIDATE_MANIFEST_FILE).read_text(encoding="utf-8"))
        manifest["repository"] = "bob/fullfold"
        (wrong_source["manifest_dir"] / CANDIDATE_MANIFEST_FILE).write_text(json.dumps(manifest), encoding="utf-8")
        code, payload, _ = run_gate(wrong_source)
        expect("负例：错仓库来源被挡", code == 1 and any("来源仓库" in item for item in payload.get("problems", [])))
        wrong_ref = build_fixture("wrong-ref")
        manifest = json.loads((wrong_ref["manifest_dir"] / CANDIDATE_MANIFEST_FILE).read_text(encoding="utf-8"))
        manifest["run"]["ref"] = "refs/heads/other-branch"
        manifest["linux"]["verification"]["environment"]["inherited_build_workspace"] = True
        (wrong_ref["manifest_dir"] / CANDIDATE_MANIFEST_FILE).write_text(json.dumps(manifest), encoding="utf-8")
        code, payload, _ = run_gate(wrong_ref)
        expect(
            "负例：错运行引用/继承构建环境来源被挡",
            code == 1
            and any("ref" in item for item in payload.get("problems", []))
            and any("inherited_build_workspace" in item for item in payload.get("problems", [])),
        )
        wrong_run = build_fixture("wrong-run-source")
        manifest = json.loads((wrong_run["manifest_dir"] / CANDIDATE_MANIFEST_FILE).read_text(encoding="utf-8"))
        manifest["run"]["id"] = 999
        manifest["workflow"] = ".github/workflows/other.yml"
        (wrong_run["manifest_dir"] / CANDIDATE_MANIFEST_FILE).write_text(json.dumps(manifest), encoding="utf-8")
        code, payload, _ = run_gate(wrong_run)
        expect(
            "负例：manifest 错运行 ID/工作流来源被挡",
            code == 1
            and any("run.id" in item for item in payload.get("problems", []))
            and any("workflow" in item for item in payload.get("problems", [])),
        )

        # 7. 必要检查失败/缺失（完整 CI、候选 job、验证检查）。
        ci_failed = build_fixture("ci-failed")
        for job in ci_failed["run"]["jobs"]:
            if job["name"] == "Rust (ubuntu-22.04)":
                job["conclusion"] = "failure"
        code, payload, _ = run_gate(ci_failed)
        expect("负例：完整 CI 必要 job 失败被挡", code == 1 and payload.get("status") == "failed")
        ci_missing = build_fixture("ci-missing")
        ci_missing["run"]["jobs"] = [
            job for job in ci_missing["run"]["jobs"] if job["name"] != "Full gates (check.py --full, CI-safe matrix)"
        ]
        code, payload, _ = run_gate(ci_missing)
        expect("负例：完整 CI 必要 job 缺失被挡", code == 1 and any("缺少必需 job" in item for item in payload.get("problems", [])))
        cand_job_missing = build_fixture("candidate-job-missing")
        cand_job_missing["run"]["jobs"] = [
            job for job in cand_job_missing["run"]["jobs"] if job["name"] != CANDIDATE_VERIFY_JOB
        ]
        code, payload, _ = run_gate(cand_job_missing)
        expect("负例：候选必要 job 缺失被挡", code == 1 and any("缺少必要 job" in item for item in payload.get("problems", [])))
        verify_failed = build_fixture("verify-failed")
        manifest = json.loads((verify_failed["manifest_dir"] / CANDIDATE_MANIFEST_FILE).read_text(encoding="utf-8"))
        manifest["linux"]["verification"]["checks"]["cold_start"]["passed"] = False
        manifest["linux"]["verification"]["checks"].pop("restart", None)
        (verify_failed["manifest_dir"] / CANDIDATE_MANIFEST_FILE).write_text(json.dumps(manifest), encoding="utf-8")
        code, payload, _ = run_gate(verify_failed)
        expect(
            "负例：隔离冷启动/重启验证失败或缺失被挡",
            code == 1
            and any("cold_start" in item for item in payload.get("problems", []))
            and any("restart" in item for item in payload.get("problems", [])),
        )

        # 8. 预演：同一候选原包经合并后最终 SHA 不变，且 Linux 发布环节无编译步骤。
        rehearsal = root / "rehearsal"
        sources = {}
        for platform, names in (
            ("windows", [f"Fullfold-{tag}-windows-x64-setup.exe", f"Fullfold-{tag}-windows-x64.zip"]),
            ("macos", [f"Fullfold-{tag}-macos-arm64.dmg", f"Fullfold-{tag}-macos-x86_64.dmg"]),
        ):
            src = rehearsal / "sources" / platform
            src.mkdir(parents=True, exist_ok=True)
            lines = []
            for name in names:
                data = f"fixture-{name}".encode()
                (src / name).write_bytes(data)
                lines.append(f"{hashlib.sha256(data).hexdigest()}  {name}")
            (src / CHECKSUM_FILE).write_text("\n".join(lines) + "\n", encoding="utf-8")
            sources[platform] = src
        linux_src = rehearsal / "sources" / "linux"
        linux_src.mkdir(parents=True, exist_ok=True)
        shutil.copy2(pkg_dir / artifact_name, linux_src / artifact_name)
        shutil.copy2(pkg_dir / CHECKSUM_FILE, linux_src / CHECKSUM_FILE)
        sources["linux"] = linux_src
        notes = rehearsal / "notes.md"
        notes.write_text(
            f"## Fullfold {tag} · 更新亮点 / What's New\n\n- 预演合成发版说明（{tag}）。\n",
            encoding="utf-8",
        )
        import release_merge  # noqa: E402

        try:
            merged = release_merge.merge_sources(tag, sources, rehearsal / "dist", notes)
            merged_linux_sha = _sha256_file(
                rehearsal / "dist" / artifact_name
            )
            expect(
                "预演：合并后最终 Linux 原包 SHA 与候选 manifest 一致（无重编）",
                merged_linux_sha == case["manifest"]["linux"]["sha256"] == pkg_sha
                and artifact_name in merged["assets"],
            )
        except Exception as exc:  # pragma: no cover
            expect(f"预演合并异常：{exc}", False)

        release_wf = ROOT / ".github/workflows/release.yml"
        ci_wf = ROOT / ".github/workflows/ci.yml"
        if release_wf.is_file() and ci_wf.is_file():
            release_text = release_wf.read_text(encoding="utf-8")
            ci_text = ci_wf.read_text(encoding="utf-8")
            expect(
                "预演：release.yml Linux 发布环节无编译步骤且只消费候选原包",
                "cargo build" not in release_text
                and "cargo check" not in release_text
                and "scripts/release_candidate.py" in release_text
                and CANDIDATE_BUILD_JOB in ci_text
                and CANDIDATE_VERIFY_JOB in ci_text
                and "scripts/package_linux_release.sh" in ci_text,
            )
            expect(
                "静态接线：候选构建步骤带 --locked 且干净验证 job 不编译",
                "--locked" in (ROOT / "scripts/package_linux_release.sh").read_text(encoding="utf-8")
                and "cargo" not in ci_text.split(f"name: {CANDIDATE_VERIFY_JOB}", 1)[1].split("\n  ", 1)[0]
                if (ROOT / "scripts/package_linux_release.sh").is_file()
                else False,
            )
        else:
            expect("仓库 workflow 文件存在", False)

        # 9. verify-package 正反例（本机替代夹具：仅证明脚本隔离流程/判定，真实 Linux 干净冷启需真跑）。
        fake_bin = root / "fakebin"
        fake_bin.mkdir()
        (fake_bin / "xvfb-run").write_text(
            "#!/bin/bash\nfor last; do :; done\nexec bash \"$last\"\n", encoding="utf-8"
        )
        (fake_bin / "xdotool").write_text(
            "#!/bin/bash\n"
            "if [ \"${1:-}\" = \"getwindowgeometry\" ]; then echo 'WIDTH=1360'; echo 'HEIGHT=860'; exit 0; fi\n"
            "if [ \"${1:-}\" = \"key\" ]; then printf 'x' >> \"$PWD/.fake-ui-response\"; exit 0; fi\n"
            "echo 12345\n",
            encoding="utf-8",
        )
        (fake_bin / "xwd").write_text(
            "#!/bin/bash\n"
            "out=''\n"
            "while [ $# -gt 0 ]; do\n"
            "  if [ \"$1\" = \"-out\" ]; then out=\"$2\"; shift 2; else shift; fi\n"
            "done\n"
            "test -n \"$out\" || exit 2\n"
            "if [ -f \"$PWD/.fake-ui-response\" ]; then cat \"$PWD/.fake-ui-response\" > \"$out\"; else printf 'base-image' > \"$out\"; fi\n",
            encoding="utf-8",
        )
        for item in fake_bin.iterdir():
            item.chmod(0o755)
        fake_pkg = root / "fake-package"
        fake_pkg.mkdir()
        stage = root / "fake-stage"
        bundle = stage / f"fullfold-{tag}-linux-{ARCH}"
        bundle.mkdir(parents=True)
        (bundle / "LICENSE").write_text("license\n", encoding="utf-8")
        (bundle / "fullfold.png").write_bytes(b"png")
        (bundle / "fullfold-cli").write_text(
            "#!/bin/bash\n"
            "args=\" $* \"\n"
            "case \"$args\" in\n"
            "  *\" --version \"*) echo 'fullfold-cli 1.2.3' ;;\n"
            "  *\" status \"*) echo '{\"ok\":true,\"counts\":{\"total\":1,\"active\":1}}' ;;\n"
            "  *) exit 0 ;;\n"
            "esac\n",
            encoding="utf-8",
        )
        (bundle / "fullfold").write_text(
            "#!/bin/bash\n"
            "trap 'exit 0' TERM INT\n"
            "echo 'READY total=1 in 12ms proc=4ms'\n"
            "while :; do sleep 0.2; done\n",
            encoding="utf-8",
        )
        for exe in ("fullfold", "fullfold-cli"):
            (bundle / exe).chmod(0o755)
        fname = linux_artifact_name(tag)
        fpath = fake_pkg / fname
        with tarfile.open(fpath, "w:gz") as archive:
            archive.add(bundle, arcname=bundle.name)
        fsha = _sha256_file(fpath)
        (fake_pkg / CHECKSUM_FILE).write_text(f"{fsha}  {fname}\n", encoding="utf-8")
        verification_out = root / "fake-verification.json"
        payload = verify_package(
            tag=tag,
            version=version,
            commit=sha,
            arch=ARCH,
            package_dir=fake_pkg,
            artifact_name=fname,
            expected_sha256=fsha,
            out=verification_out,
            ready_timeout=4,
            tool_path_prefix=str(fake_bin),
        )
        expect(
            "verify-package 夹具正例：隔离流程/重启全部通过并写验证记录",
            payload.get("passed") is True
            and verification_out.is_file()
            and all(
                item.get("passed") is True
                for item in payload.get("checks", {}).values()
            ),
        )
        bad_app_pkg = root / "bad-app-package"
        bad_app_pkg.mkdir()
        bad_stage = root / "bad-app-stage"
        bad_bundle = bad_stage / f"fullfold-{tag}-linux-{ARCH}"
        shutil.copytree(bundle, bad_bundle)
        (bad_bundle / "fullfold").write_text("#!/bin/bash\nexit 2\n", encoding="utf-8")
        (bad_bundle / "fullfold").chmod(0o755)
        bad_path = bad_app_pkg / fname
        with tarfile.open(bad_path, "w:gz") as archive:
            archive.add(bad_bundle, arcname=bad_bundle.name)
        bad_sha = _sha256_file(bad_path)
        (bad_app_pkg / CHECKSUM_FILE).write_text(f"{bad_sha}  {fname}\n", encoding="utf-8")
        bad_payload = verify_package(
            tag=tag,
            version=version,
            commit=sha,
            arch=ARCH,
            package_dir=bad_app_pkg,
            artifact_name=fname,
            expected_sha256=bad_sha,
            ready_timeout=1,
            tool_path_prefix=str(fake_bin),
        )
        expect(
            "verify-package 夹具反例：桌面进程无法 READY 时判失败",
            bad_payload.get("passed") is False
            and bad_payload.get("checks", {}).get("cold_start", {}).get("passed") is False,
        )
        bad_sha_payload = verify_package(
            tag=tag,
            version=version,
            commit=sha,
            arch=ARCH,
            package_dir=fake_pkg,
            artifact_name=fname,
            expected_sha256="0" * 64,
            ready_timeout=1,
            tool_path_prefix=str(fake_bin),
        )
        expect(
            "verify-package 夹具反例：入包 SHA 不匹配在解包/启动前即失败",
            bad_sha_payload.get("passed") is False
            and bad_sha_payload.get("checks", {}).get("package_sha256", {}).get("passed") is False
            and list(bad_sha_payload.get("checks", {})) == ["package_sha256"],
        )

    failed = [name for name, ok in cases if not ok]
    for name, ok in cases:
        print(("✓ " if ok else "✗ ") + name)
    if failed:
        print(f"自测失败：{len(failed)} 项未通过", file=sys.stderr)
        return 1
    print(f"release_candidate 自测通过：{len(cases)} 项。")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Fullfold 发布候选校验/干净包验证/候选 manifest 生成"
    )
    parser.add_argument("--self-test", action="store_true", help="离线正反例自测")
    sub = parser.add_subparsers(dest="command")

    resolve_p = sub.add_parser("resolve-tag", help="解析并校验候选目标 tag/version/commit")
    resolve_p.add_argument("--tag", default="", help="目标 tag（缺省取 Cargo.toml 版本 vX.Y.Z）")
    resolve_p.add_argument("--commit", default="HEAD", help="候选提交（默认 HEAD）")
    resolve_p.add_argument("--format", choices=("json", "env"), default="json")

    gate_p = sub.add_parser("gate", help="发布前门禁：校验必需 CI、候选 manifest/验证/原包 SHA")
    gate_p.add_argument("--tag", required=True)
    gate_p.add_argument("--commit", default="HEAD")
    gate_p.add_argument("--repo")
    gate_p.add_argument("--artifact-dir", help="下载并校验候选 Linux 原包到该空目录")
    gate_p.add_argument("--manifest-out", help="把已校验 manifest 写到该路径")
    gate_p.add_argument("--verify-linux-file", help="核对本地待发布 Linux 原包 SHA 与该候选一致")
    gate_p.add_argument("--json", action="store_true")
    gate_p.add_argument(
        "--part",
        choices=("all", "candidate"),
        default="all",
        help="兼容旧调用保留；两值执行同一个短校验（不再拆分候选/全局路径）",
    )

    verify_p = sub.add_parser("verify-package", help="在隔离干净环境验证原包（冷启动/窗口/重启）")
    verify_p.add_argument("--tag", required=True)
    verify_p.add_argument("--version", required=True)
    verify_p.add_argument("--commit", required=True)
    verify_p.add_argument("--arch", default=ARCH)
    verify_p.add_argument("--package-dir", required=True)
    verify_p.add_argument("--artifact-name")
    verify_p.add_argument("--expected-sha256")
    verify_p.add_argument("--out")
    verify_p.add_argument("--ready-timeout", type=float, default=90.0)

    manifest_p = sub.add_parser("write-manifest", help="写入候选 manifest")
    manifest_p.add_argument("--tag", required=True)
    manifest_p.add_argument("--version", required=True)
    manifest_p.add_argument("--commit", required=True)
    manifest_p.add_argument("--arch", default=ARCH)
    manifest_p.add_argument("--repository", required=True)
    manifest_p.add_argument("--run-id", required=True, type=int)
    manifest_p.add_argument("--run-attempt", required=True, type=int)
    manifest_p.add_argument("--event", required=True)
    manifest_p.add_argument("--ref", required=True)
    manifest_p.add_argument("--head-branch", required=True)
    manifest_p.add_argument("--workflow", required=True)
    manifest_p.add_argument("--workflow-ref", required=True)
    manifest_p.add_argument("--package-dir", required=True)
    manifest_p.add_argument("--artifact-name", required=True)
    manifest_p.add_argument("--verification", required=True)
    manifest_p.add_argument("--out", required=True)

    args = parser.parse_args(argv)
    if args.self_test:
        return self_test()
    if args.command == "resolve-tag":
        try:
            identity = resolve_tag_for_commit(args.tag, args.commit, ROOT)
        except ci_gate.GateError as exc:
            print(f"✗ {exc}", file=sys.stderr)
            return 1
        if args.format == "env":
            print(f"TAG={identity['tag']}")
            print(f"VERSION={identity['version']}")
            print(f"COMMIT={identity['commit']}")
        else:
            print(json.dumps(identity, ensure_ascii=False, sort_keys=True))
        return 0
    if args.command == "gate":
        # gate 子命令复用 evaluate_candidate_gate 的 json 输出控制；直接调用而不打印两次。
        return _run_gate_cli(args)
    if args.command == "verify-package":
        try:
            payload = verify_package(
                tag=args.tag,
                version=args.version,
                commit=args.commit,
                arch=args.arch,
                package_dir=Path(args.package_dir),
                artifact_name=args.artifact_name,
                expected_sha256=args.expected_sha256,
                out=Path(args.out) if args.out else None,
                ready_timeout=args.ready_timeout,
            )
        except (ValueError, OSError) as exc:
            print(f"✗ {exc}", file=sys.stderr)
            return 1
        if payload.get("passed") is True:
            print(
                f"✓ 原包干净环境验证通过：{payload['artifact_name']} "
                f"sha256={payload['package_sha256']} 全部检查通过（冷启动/窗口/重启）"
            )
            return 0
        print("✗ 原包干净环境验证失败：", file=sys.stderr)
        for name, item in payload.get("checks", {}).items():
            if not item.get("passed"):
                print(f"  - {name}: {item.get('detail')}", file=sys.stderr)
        return 1
    if args.command == "write-manifest":
        try:
            manifest = write_manifest(
                tag=args.tag,
                version=args.version,
                commit=args.commit,
                arch=args.arch,
                repository=args.repository,
                run_id=args.run_id,
                run_attempt=args.run_attempt,
                event=args.event,
                ref=args.ref,
                head_branch=args.head_branch,
                workflow=args.workflow,
                workflow_ref=args.workflow_ref,
                package_dir=Path(args.package_dir),
                artifact_name=args.artifact_name,
                verification_path=Path(args.verification),
                out=Path(args.out),
            )
        except (ValueError, OSError, json.JSONDecodeError) as exc:
            print(f"✗ {exc}", file=sys.stderr)
            return 1
        print(
            f"✓ 已写入候选 manifest：{args.out}（{manifest['linux']['artifact_name']} "
            f"sha256={manifest['linux']['sha256']}）"
        )
        return 0
    parser.print_help(sys.stderr)
    return 2


def _run_gate_cli(args: argparse.Namespace) -> int:
    # 避免 evaluate_candidate_gate 的参数接口只接受 json_output 名称差异；直接转发。
    return evaluate_candidate_gate(
        args.tag,
        commit=args.commit,
        repo=args.repo,
        artifact_dir=Path(args.artifact_dir) if args.artifact_dir else None,
        manifest_out=Path(args.manifest_out) if args.manifest_out else None,
        verify_linux_file=Path(args.verify_linux_file) if args.verify_linux_file else None,
        json_output=bool(args.json),
        part=args.part,
    )


if __name__ == "__main__":
    sys.exit(main())
