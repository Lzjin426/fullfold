"""release_orchestrator 的隔离模拟测试（假 gh/ssh/scp/npx/pwsh，绝不联网或真发版）。

所有子进程都使用隔离的 HOME / APPDATA / LOCALAPPDATA / TMPDIR / QUIET_MD_HOME，
git 远端指向临时 bare 仓库；设置 FULLFOLD_ORCH_KEEP_TMP=1 可保留临时目录供复核。
"""

from __future__ import annotations

import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from unittest import mock
from pathlib import Path

TESTS_DIR = Path(__file__).resolve().parent
ROOT = TESTS_DIR.parents[2]
REAL_SCRIPTS = ROOT / "scripts"
CANDIDATE_BUILD_JOB = "Linux candidate build (x86_64)"
CANDIDATE_VERIFY_JOB = "Linux candidate clean cold start"


def strip_ci_github_env(source=None):
    """Drop inherited CI/GitHub/Actions/auth env so simulations stay isolated."""
    env = dict(os.environ if source is None else source)
    for key in list(env):
        if key == "CI" or key.startswith("GITHUB_") or key.startswith("GH_"):
            env.pop(key, None)
    return env

FAKE_GH = r'''#!/usr/bin/env python3
import base64
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import time
from datetime import datetime, timezone
from pathlib import Path

STATE = Path(os.environ["FAKE_GH_STATE"])
LOG = Path(os.environ["FAKE_LOG"])
CONTROL = Path(os.environ["FAKE_CONTROL"]) if os.environ.get("FAKE_CONTROL") else None
ORIGIN = os.environ.get("FAKE_ORIGIN")
ARTIFACT_DIR = Path(os.environ["FAKE_ARTIFACT_DIR"]) if os.environ.get("FAKE_ARTIFACT_DIR") else None
CI_JOBS = [
    "Full gates (check.py --full, CI-safe matrix)",
    "Rust (ubuntu-22.04)",
    "Rust (windows-2022)",
    "Rust (macos-15-intel)",
    "Real GUI Matrix Gate (Windows, strict, manual)",
]
CANDIDATE_BUILD_JOB = "Linux candidate build (x86_64)"
CANDIDATE_VERIFY_JOB = "Linux candidate clean cold start"
CANDIDATE_JOBS = [CANDIDATE_BUILD_JOB, CANDIDATE_VERIFY_JOB]
EXT_JOB = "Browser Extension (Chromium MV3)"
LINUX_JOB = "Linux (x86_64)"
VERIFICATION_CHECKS = [
    "package_sha256",
    "extract_clean",
    "cli_version",
    "core_library",
    "cold_start",
    "window_visible",
    "restart",
]


def candidate_manifest(state, run):
    tag = state["tag"]
    sha = run.get("head_sha") or state["sha"]
    run_id = int(run["id"])
    attempt = int(run.get("run_attempt", 1))
    branch = run.get("head_branch") or "release-candidate"
    repo = state.get("repo_full_name", "alice/fullfold")
    linux_name = f"Fullfold-{tag}-linux-x86_64.tar.gz"
    linux_dir = ARTIFACT_DIR / "release-linux" if ARTIFACT_DIR else None
    data = b""
    if linux_dir and (linux_dir / linux_name).is_file():
        data = (linux_dir / linux_name).read_bytes()
    if not data:
        data = f"fixture-linux-{tag}\n".encode("utf-8")
    digest = hashlib.sha256(data).hexdigest()
    override = control().get("candidate_manifest_sha_override")
    if override:
        digest = override
    verification = {
        "schema": 1,
        "passed": True,
        "tag": tag,
        "version": tag[1:],
        "commit": sha,
        "arch": "x86_64",
        "platform": "linux",
        "artifact_name": linux_name,
        "package_sha256": digest,
        "package_bytes": len(data),
        "job": CANDIDATE_VERIFY_JOB,
        "environment": {
            "kind": "clean-linux-container",
            "isolated_home": True,
            "isolated_xdg": True,
            "inherited_build_workspace": False,
            "dev_edition": False,
        },
        "checks": {name: {"passed": True, "detail": "fixture clean container check"} for name in VERIFICATION_CHECKS},
        "observed": {},
        "started_at": "2026-01-01T00:00:00Z",
        "completed_at": "2026-01-01T00:00:10Z",
    }
    return {
        "schema": 1,
        "repository": repo,
        "workflow": ".github/workflows/ci.yml",
        "workflow_ref": f"{repo}/.github/workflows/ci.yml@refs/heads/{branch}",
        "run": {
            "id": run_id,
            "attempt": attempt,
            "event": "workflow_dispatch",
            "ref": f"refs/heads/{branch}",
            "head_branch": branch,
            "head_sha": sha,
            "path": ".github/workflows/ci.yml",
            "build_job": CANDIDATE_BUILD_JOB,
            "verify_job": CANDIDATE_VERIFY_JOB,
        },
        "candidate": {
            "commit": sha,
            "tag": tag,
            "version": tag[1:],
            "arch": "x86_64",
            "platform": "linux",
        },
        "linux": {
            "artifact_name": linux_name,
            "artifact_bytes": len(data),
            "sha256": digest,
            "checksums_file": "SHA256SUMS.txt",
            "source_artifact": "release-candidate-linux",
            "verification": verification,
        },
        "generated_at": "2026-01-01T00:00:10Z",
    }


def candidate_artifacts(state, run):
    manifest = candidate_manifest(state, run)
    manifest_size = len(json.dumps(manifest, ensure_ascii=False).encode("utf-8"))
    linux_size = 0
    if ARTIFACT_DIR:
        linux_dir = ARTIFACT_DIR / "release-linux"
        if linux_dir.is_dir():
            linux_size = sum(p.stat().st_size for p in linux_dir.iterdir() if p.is_file())
    missing = state.get("candidate_missing_artifact")
    items = [
        {
            "id": int(run["id"]) * 10 + 1,
            "name": "release-candidate-linux",
            "expired": bool(state.get("candidate_artifact_expired", False)),
            "size_in_bytes": linux_size,
        },
        {
            "id": int(run["id"]) * 10 + 2,
            "name": "release-candidate-manifest",
            "expired": bool(state.get("candidate_manifest_expired", False)),
            "size_in_bytes": manifest_size,
        },
    ]
    return [item for item in items if item["name"] != missing]


def log(argv, **extra):
    # 候选 manifest 的内部只读下载不计入发布 artifact 取件日志（既有断言只统计 release-linux/extension）。
    if len(argv) >= 2 and argv[:2] == ["run", "download"] and "release-candidate-manifest" in argv:
        return
    entry = {"ts": time.time(), "argv": argv}
    entry.update(extra)
    with LOG.open("a", encoding="utf-8") as handle:
        handle.write(json.dumps(entry, ensure_ascii=False) + "\n")


def load():
    return json.loads(STATE.read_text(encoding="utf-8"))


def save(state):
    tmp = STATE.with_name(STATE.name + f".tmp.{os.getpid()}")
    tmp.write_text(json.dumps(state, ensure_ascii=False, indent=2), encoding="utf-8")
    tmp.replace(STATE)


def control():
    if CONTROL and CONTROL.is_file():
        try:
            return json.loads(CONTROL.read_text(encoding="utf-8"))
        except Exception:
            return {}
    return {}


def parallel_barrier(marker):
    root = os.environ.get("FAKE_PARALLEL_BARRIER_DIR")
    if not root:
        return True
    directory = Path(root)
    directory.mkdir(parents=True, exist_ok=True)
    target = directory / marker
    if marker == "cloud_release_query":
        try:
            fd = os.open(target, os.O_CREAT | os.O_EXCL | os.O_WRONLY)
            os.close(fd)
        except FileExistsError:
            return True
    else:
        target.write_text(str(os.getpid()), encoding="utf-8")
    deadline = time.time() + float(os.environ.get("FAKE_BARRIER_TIMEOUT", "2"))
    required = [
        directory / "mac_started",
        directory / "win_started",
        directory / "cloud_release_query",
    ]
    while time.time() < deadline:
        if all(path.is_file() for path in required):
            return True
        time.sleep(0.01)
    return False


def iso(ts):
    return datetime.fromtimestamp(ts, timezone.utc).replace(microsecond=0).isoformat().replace("+00:00", "Z")


def refresh(state):
    now = time.time()
    changed = False
    completed_main_push = False
    for kind in ("ci_runs", "release_runs"):
        for run in state.get(kind, []):
            if run.get("status") == "completed":
                continue
            delay = run.get("auto_complete_after")
            created = float(run.get("created_epoch", now))
            if delay is not None and now - created >= float(delay):
                run["status"] = "completed"
                run["conclusion"] = run.get("auto_conclusion", "success")
                jobs = state.get("jobs_by_run", {}).get(str(run["id"]), [])
                job_conclusion = run.get("job_conclusion", "success" if run["conclusion"] == "success" else "failure")
                for job in jobs:
                    if job.get("conclusion") == "skipped":
                        continue
                    job["status"] = "completed"
                    job["conclusion"] = job_conclusion if run["conclusion"] == "success" else "failure"
                changed = True
                if run.get("auto_main_push") and run.get("conclusion") == "success":
                    completed_main_push = True
    if completed_main_push and ORIGIN:
        concurrent_main = state.get("concurrent_main_after_quick_sha")
        if concurrent_main and not state.get("concurrent_main_done"):
            subprocess.run(
                ["git", "--git-dir", ORIGIN, "update-ref", "refs/heads/main", concurrent_main],
                capture_output=True,
                text=True,
            )
            state["concurrent_main_done"] = True
            changed = True
        concurrent_tag = state.get("concurrent_tag_after_quick")
        if isinstance(concurrent_tag, dict) and not state.get("concurrent_tag_done"):
            subprocess.run(
                [
                    "git",
                    "--git-dir",
                    ORIGIN,
                    "update-ref",
                    f"refs/tags/{concurrent_tag['tag']}",
                    concurrent_tag["sha"],
                ],
                capture_output=True,
                text=True,
            )
            state["concurrent_tag_done"] = True
            changed = True
        if state.get("concurrent_ci_failure_after_quick") and not state.get("concurrent_ci_failure_done"):
            fail_id = int(state["next_run_id"])
            state["next_run_id"] = fail_id + 1
            fail_jobs = [
                {"name": name, "status": "completed", "conclusion": "failure"}
                for name in CI_JOBS
            ]
            state.setdefault("ci_runs", []).append(
                {
                    "id": fail_id,
                    "head_sha": state["sha"],
                    "head_branch": "release-candidate",
                    "ref": "refs/heads/release-candidate",
                    "event": "workflow_dispatch",
                    "path": ".github/workflows/ci.yml",
                    "status": "completed",
                    "conclusion": "failure",
                    "created_at": iso(now),
                    "created_epoch": now,
                    "auto_complete_after": 0,
                    "html_url": f"https://example.invalid/actions/runs/{fail_id}",
                }
            )
            state.setdefault("jobs_by_run", {})[str(fail_id)] = fail_jobs
            state["concurrent_ci_failure_done"] = True
            changed = True
    if changed:
        save(state)
    return state


def remote_ref_sha(state, ref):
    if not ORIGIN:
        return None
    proc = subprocess.run(
        ["git", "--git-dir", ORIGIN, "rev-parse", "--verify", "--quiet", ref],
        capture_output=True,
        text=True,
    )
    if proc.returncode != 0:
        return None
    return proc.stdout.strip()


def remote_tag_sha(state):
    return remote_ref_sha(state, f"refs/tags/{state['tag']}^{{commit}}")


def ensure_main_push_run(state):
    if not state.get("auto_main_push_run", True):
        return state
    if remote_ref_sha(state, "refs/heads/main") != state["sha"]:
        return state
    existing = [run for run in state.get("ci_runs", []) if run.get("auto_main_push")]
    if existing:
        return state
    run_id = int(state["next_run_id"])
    state["next_run_id"] = run_id + 1
    now = time.time()
    quick_mode = state.get("main_quick_job_mode", "success")
    jobs = []
    if quick_mode != "missing":
        jobs.append({"name": "Quick checks (dev)", "status": "queued", "conclusion": None})
    for name in CI_JOBS:
        jobs.append({"name": name, "status": "completed", "conclusion": "skipped"})
    repo_full = state.get("repo_full_name", "alice/fullfold")
    run = {
        "id": run_id,
        "head_sha": state["sha"],
        "head_branch": "main",
        "ref": "refs/heads/main",
        "event": "push",
        "path": ".github/workflows/ci.yml",
        "status": "in_progress",
        "conclusion": None,
        "created_at": iso(now),
        "created_epoch": now,
        "auto_complete_after": state.get("main_auto_complete_after", 0.2),
        "auto_conclusion": state.get("main_auto_conclusion", "success"),
        "auto_main_push": True,
        "repository": {"full_name": repo_full},
        "head_repository": {"full_name": state.get("main_head_repo", repo_full)},
        "html_url": f"https://example.invalid/actions/runs/{run_id}",
    }
    state.setdefault("ci_runs", []).append(run)
    state.setdefault("jobs_by_run", {})[str(run_id)] = jobs
    save(state)
    return state


def ensure_tag_push_run(state):
    if not state.get("auto_tag_push_run", True):
        return state
    if remote_tag_sha(state) != state["sha"]:
        return state
    existing = [
        run for run in state.get("release_runs", [])
        if run.get("event") == "push" and run.get("head_branch") == state["tag"]
        and run.get("head_sha") == state["sha"]
    ]
    if existing:
        return state
    run_id = int(state["next_run_id"])
    state["next_run_id"] = run_id + 1
    now = time.time()
    ext_enabled = bool(state.get("release_extension", False))
    jobs = [
        {"name": "Resolve release tag", "status": "queued", "conclusion": None},
        {"name": LINUX_JOB, "status": "queued", "conclusion": None},
    ]
    if ext_enabled:
        jobs.append({"name": EXT_JOB, "status": "queued", "conclusion": None})
    else:
        jobs.append({"name": EXT_JOB, "status": "completed", "conclusion": "skipped"})
    repo_full = state.get("repo_full_name", "alice/fullfold")
    run = {
        "id": run_id,
        "head_sha": state["sha"],
        "head_branch": state["tag"],
        "ref": f"refs/tags/{state['tag']}",
        "event": "push",
        "path": ".github/workflows/release.yml",
        "repository": {"full_name": repo_full},
        "head_repository": {"full_name": state.get("head_repo_full_name", repo_full)},
        "status": "in_progress",
        "conclusion": None,
        "created_at": iso(now),
        "created_epoch": now,
        "auto_complete_after": state.get("release_auto_complete_after", 0.25),
        "auto_conclusion": state.get("release_auto_conclusion", "success"),
        "html_url": f"https://example.invalid/actions/runs/{run_id}",
    }
    state.setdefault("release_runs", []).append(run)
    state.setdefault("jobs_by_run", {})[str(run_id)] = jobs
    save(state)
    return state


def create_ci_run(state, ref):
    run_id = int(state["next_run_id"])
    state["next_run_id"] = run_id + 1
    now = time.time()
    jobs = [{"name": name, "status": "queued", "conclusion": None} for name in CI_JOBS + CANDIDATE_JOBS]
    run = {
        "id": run_id,
        "head_sha": state["sha"],
        "head_branch": ref,
        "ref": f"refs/heads/{ref}",
        "event": "workflow_dispatch",
        "path": ".github/workflows/ci.yml",
        "status": "in_progress",
        "conclusion": None,
        "created_at": iso(now),
        "created_epoch": now,
        "auto_complete_after": state.get("ci_auto_complete_after", 0.25),
        "auto_conclusion": state.get("ci_auto_conclusion", "success"),
        "html_url": f"https://example.invalid/actions/runs/{run_id}",
    }
    state.setdefault("ci_runs", []).append(run)
    state.setdefault("jobs_by_run", {})[str(run_id)] = jobs
    save(state)
    return run


def create_release_dispatch_run(state, ref):
    run_id = int(state["next_run_id"])
    state["next_run_id"] = run_id + 1
    now = time.time()
    ext_enabled = bool(state.get("release_extension", False))
    jobs = [
        {"name": "Resolve release tag", "status": "queued", "conclusion": None},
        {"name": LINUX_JOB, "status": "queued", "conclusion": None},
        {"name": EXT_JOB, "status": "queued", "conclusion": None}
        if ext_enabled
        else {"name": EXT_JOB, "status": "completed", "conclusion": "skipped"},
    ]
    repo_full = state.get("repo_full_name", "alice/fullfold")
    run = {
        "id": run_id,
        "head_sha": state["sha"],
        "head_branch": ref,
        "ref": f"refs/tags/{ref}",
        "event": "workflow_dispatch",
        "path": ".github/workflows/release.yml",
        "repository": {"full_name": repo_full},
        "head_repository": {"full_name": state.get("head_repo_full_name", repo_full)},
        "status": "in_progress",
        "conclusion": None,
        "created_at": iso(now),
        "created_epoch": now,
        "auto_complete_after": state.get("release_auto_complete_after", 0.25),
        "auto_conclusion": state.get("release_auto_conclusion", "success"),
        "html_url": f"https://example.invalid/actions/runs/{run_id}",
    }
    state.setdefault("release_runs", []).append(run)
    state.setdefault("jobs_by_run", {})[str(run_id)] = jobs
    save(state)
    return run


def handle_api(state, endpoint):
    state = refresh(state)
    if "/actions/workflows/ci.yml/runs" in endpoint:
        ctrl = control()
        if ctrl.get("fail_ci_runs_api"):
            print("simulated ci runs api failure", file=sys.stderr)
            return 1
        state = ensure_main_push_run(state)
        state = refresh(state)
        match = re.search(r"head_sha=([0-9a-fA-F]+)", endpoint)
        sha = match.group(1) if match else None
        repo_full = state.get("repo_full_name", "alice/fullfold")
        runs = []
        for run in state.get("ci_runs", []):
            if sha and run.get("head_sha") != sha:
                continue
            item = dict(run)
            item.setdefault("repository", {"full_name": repo_full})
            item.setdefault("head_repository", {"full_name": repo_full})
            item.setdefault("run_attempt", 1)
            if not item.get("updated_at"):
                item["updated_at"] = item.get("created_at") or iso(time.time())
            if not item.get("run_started_at"):
                item["run_started_at"] = item.get("created_at") or iso(time.time())
            runs.append(item)
        print(json.dumps({"workflow_runs": runs}, ensure_ascii=False))
        return 0
    if "/actions/workflows/release.yml/runs" in endpoint:
        ctrl = control()
        if ctrl.get("fail_release_runs_api"):
            print("simulated release runs api failure", file=sys.stderr)
            return 1
        if not parallel_barrier("cloud_release_query"):
            print(
                "simulated parallel barrier timeout: cloud release query did not observe local builds",
                file=sys.stderr,
            )
            return 1
        state = ensure_tag_push_run(state)
        state = refresh(state)
        match = re.search(r"head_sha=([0-9a-fA-F]+)", endpoint)
        sha = match.group(1) if match else None
        runs = [run for run in state.get("release_runs", []) if not sha or run.get("head_sha") == sha]
        print(json.dumps({"workflow_runs": runs}, ensure_ascii=False))
        return 0
    match = re.search(r"/actions/runs/(\d+)/attempts/(\d+)/jobs", endpoint)
    if match:
        ctrl = control()
        run_id, attempt = match.group(1), int(match.group(2))
        fail_for = ctrl.get("fail_ci_jobs_api_for")
        matches = (
            fail_for == "*"
            or fail_for == run_id
            or fail_for == int(run_id)
            or (isinstance(fail_for, list) and (run_id in fail_for or int(run_id) in fail_for))
        )
        if matches:
            print("simulated ci jobs api failure", file=sys.stderr)
            return 1
        state = refresh(state)
        jobs = state.get("jobs_by_attempt", {}).get(f"{run_id}:{attempt}")
        if jobs is None:
            jobs = state.get("jobs_by_run", {}).get(run_id, [])
        run_match = next(
            (item for item in state.get("ci_runs", []) if str(item.get("id")) == str(run_id)),
            None,
        )
        if (
            run_match is not None
            and run_match.get("event") == "workflow_dispatch"
            and run_match.get("path") == ".github/workflows/ci.yml"
        ):
            present = {job.get("name") for job in jobs if isinstance(job, dict)}
            for job_name in CANDIDATE_JOBS:
                if job_name in present:
                    continue
                if run_match.get("status") == "completed":
                    conclusion = "success" if run_match.get("conclusion") == "success" else "failure"
                    jobs = [*jobs, {"name": job_name, "status": "completed", "conclusion": conclusion}]
                else:
                    jobs = [*jobs, {"name": job_name, "status": "queued", "conclusion": None}]
        print(json.dumps({"total_count": len(jobs), "jobs": jobs}, ensure_ascii=False))
        return 0
    match = re.search(r"/actions/runs/(\d+)/artifacts", endpoint)
    if match:
        ctrl = control()
        run_id = int(match.group(1))
        state = refresh(state)
        run = next((item for item in state.get("ci_runs", []) if item.get("id") == run_id), None)
        if run is None:
            print("run not found", file=sys.stderr)
            return 1
        if ctrl.get("fail_candidate_artifacts_api"):
            print("simulated artifacts api failure", file=sys.stderr)
            return 1
        print(json.dumps({"artifacts": candidate_artifacts(state, run)}, ensure_ascii=False))
        return 0
    match = re.search(r"/actions/runs/(\d+)/jobs", endpoint)
    if match:
        ctrl = control()
        run_id = match.group(1)
        fail_for = ctrl.get("fail_release_jobs_api_for")
        matches = (
            fail_for == "*"
            or fail_for == run_id
            or fail_for == int(run_id)
            or (isinstance(fail_for, list) and (run_id in fail_for or int(run_id) in fail_for))
        )
        if matches:
            print("simulated release jobs api failure", file=sys.stderr)
            return 1
        state = refresh(state)
        jobs = state.get("jobs_by_run", {}).get(run_id, [])
        print(json.dumps({"jobs": jobs}, ensure_ascii=False))
        return 0
    match = re.search(r"/actions/runs/(\d+)$", endpoint)
    if match:
        run_id = int(match.group(1))
        state = refresh(state)
        for run in state.get("ci_runs", []) + state.get("release_runs", []):
            if run.get("id") == run_id:
                print(json.dumps(run, ensure_ascii=False))
                return 0
        print("run not found", file=sys.stderr)
        return 1
    match = re.search(r"/releases/tags/([^/?]+)$", endpoint)
    if match:
        tag = match.group(1)
        ctrl = control()
        if ctrl.get("fail_release_api"):
            print("simulated release api failure", file=sys.stderr)
            return 1
        release = state.get("releases", {}).get(tag)
        if not release:
            print("release not found", file=sys.stderr)
            return 1
        assets = [
            {
                "name": name,
                "browser_download_url": f"https://example.invalid/downloads/{tag}/{name}",
                "size": size,
            }
            for name, size in sorted(release.get("assets", {}).items())
        ]
        print(
            json.dumps(
                {
                    "tag_name": tag,
                    "html_url": f"https://example.invalid/releases/{tag}",
                    "body": f"fixture release {tag}",
                    "published_at": release.get("published_at", "2026-12-01T00:00:00Z"),
                    "assets": assets,
                },
                ensure_ascii=False,
            )
        )
        return 0
    print(f"unknown api endpoint: {endpoint}", file=sys.stderr)
    return 1


def main():
    argv = sys.argv[1:]
    log(argv, cwd=os.getcwd())
    state = load()
    ctrl = control()
    if not argv:
        return 2
    if argv[:2] == ["repo", "view"]:
        print(state.get("repo_full_name", "alice/fullfold"))
        return 0
    if argv[0] == "api":
        if len(argv) < 2:
            return 2
        return handle_api(state, argv[1])
    if argv[:2] == ["workflow", "run"]:
        if len(argv) < 3:
            return 2
        workflow = argv[2]
        ref = None
        inputs = {}
        index = 3
        while index < len(argv):
            if argv[index] == "--ref" and index + 1 < len(argv):
                ref = argv[index + 1]
                index += 2
            elif argv[index] in ("-f", "--raw-field", "-F", "--field") and index + 1 < len(argv):
                key, _, value = argv[index + 1].partition("=")
                inputs[key] = value
                index += 2
            else:
                index += 1
        if workflow == "ci.yml":
            if ctrl.get("fail_ci_trigger"):
                print("simulated ci trigger failure", file=sys.stderr)
                return 1
            create_ci_run(state, ref or "main")
            print("Created workflow_dispatch event")
            return 0
        if workflow == "release.yml":
            if ctrl.get("fail_release_trigger"):
                print("simulated release trigger failure", file=sys.stderr)
                return 1
            create_release_dispatch_run(state, ref or state["tag"])
            print("Created workflow_dispatch event")
            return 0
        print(f"unknown workflow: {workflow}", file=sys.stderr)
        return 1
    if argv[:2] == ["release", "view"] and len(argv) >= 4:
        tag = argv[2]
        release = state.get("releases", {}).get(tag)
        if not release:
            print("release not found", file=sys.stderr)
            return 1
        if "--json" in argv and "assets" in argv[argv.index("--json") + 1]:
            digests = release.get("digests", {})
            payload = {
                "isDraft": bool(release.get("isDraft")),
                "assets": [
                    {
                        "name": name,
                        "size": size,
                        **(
                            {"digest": f"sha256:{digests[name]}"}
                            if name in digests
                            else {}
                        ),
                    }
                    for name, size in sorted(release.get("assets", {}).items())
                ],
            }
            print(json.dumps(payload, ensure_ascii=False))
            return 0
        print(tag)
        return 0
    if argv[:2] == ["release", "create"] and len(argv) >= 3:
        tag = argv[2]
        if ctrl.get("fail_release_create"):
            print("simulated create failure", file=sys.stderr)
            return 1
        if tag in state.get("releases", {}):
            print("release already exists", file=sys.stderr)
            return 1
        files = []
        skip_next = False
        for token in argv[3:]:
            if skip_next:
                skip_next = False
                continue
            if token in ("--title", "--notes-file", "--notes", "--target"):
                skip_next = True
                continue
            if token.startswith("-"):
                continue
            files.append(token)
        cwd = Path(os.getcwd())
        assets = {}
        digests = {}
        for name in files:
            path = cwd / name
            if not path.is_file():
                print(f"missing asset: {name}", file=sys.stderr)
                return 1
            assets[path.name] = path.stat().st_size
            digests[path.name] = hashlib.sha256(path.read_bytes()).hexdigest()
        sums_path = cwd / "SHA256SUMS.txt"
        if not sums_path.is_file():
            print("missing SHA256SUMS.txt", file=sys.stderr)
            return 1
        state.setdefault("releases", {})[tag] = {
            "isDraft": True,
            "assets": assets,
            "digests": digests,
            "sums_b64": base64.b64encode(sums_path.read_bytes()).decode("ascii"),
        }
        save(state)
        print(f"created draft {tag}")
        return 0
    if argv[:2] == ["release", "upload"] and len(argv) >= 3:
        tag = argv[2]
        if ctrl.get("fail_release_upload"):
            print("simulated upload failure", file=sys.stderr)
            return 1
        release = state.get("releases", {}).get(tag)
        if not release or not release.get("isDraft"):
            print("draft release not found", file=sys.stderr)
            return 1
        files = []
        for token in argv[3:]:
            if token.startswith("-"):
                continue
            files.append(token)
        cwd = Path(os.getcwd())
        assets = {}
        digests = {}
        for name in files:
            path = cwd / name
            if not path.is_file():
                print(f"missing asset: {name}", file=sys.stderr)
                return 1
            assets[path.name] = path.stat().st_size
            digests[path.name] = hashlib.sha256(path.read_bytes()).hexdigest()
        sums_path = cwd / "SHA256SUMS.txt"
        release["assets"] = assets
        release["digests"] = digests
        release["sums_b64"] = base64.b64encode(sums_path.read_bytes()).decode("ascii")
        save(state)
        print(f"uploaded to {tag}")
        return 0
    if argv[:2] == ["release", "edit"] and len(argv) >= 3:
        tag = argv[2]
        if "--draft=false" in argv:
            if ctrl.get("fail_publish"):
                print("simulated publish failure", file=sys.stderr)
                return 1
            release = state.get("releases", {}).get(tag)
            if not release or not release.get("isDraft"):
                print("draft release not found", file=sys.stderr)
                return 1
            release["isDraft"] = False
            release["published_at"] = "2026-12-01T00:00:00Z"
            save(state)
            print(f"published {tag}")
            return 0
        release = state.get("releases", {}).get(tag)
        if not release:
            print("release not found", file=sys.stderr)
            return 1
        print(f"updated draft {tag}")
        return 0
    if argv[:2] == ["release", "download"] and len(argv) >= 3:
        tag = argv[2]
        if ctrl.get("fail_release_download"):
            print("simulated download failure", file=sys.stderr)
            return 1
        pattern = None
        target_dir = None
        index = 3
        while index < len(argv):
            if argv[index] == "--pattern" and index + 1 < len(argv):
                pattern = argv[index + 1]
                index += 2
            elif argv[index] == "--dir" and index + 1 < len(argv):
                target_dir = Path(argv[index + 1])
                index += 2
            else:
                index += 1
        release = state.get("releases", {}).get(tag)
        if not release or pattern != "SHA256SUMS.txt" or not target_dir:
            print("invalid download params", file=sys.stderr)
            return 1
        target_dir.mkdir(parents=True, exist_ok=True)
        (target_dir / pattern).write_bytes(base64.b64decode(release["sums_b64"]))
        return 0
    if argv[0] == "run" and len(argv) >= 2 and argv[1] == "download":
        run_id = None
        artifact = None
        target_dir = None
        index = 2
        while index < len(argv):
            token = argv[index]
            if token.isdigit() and run_id is None:
                run_id = int(token)
                index += 1
            elif token == "-n" and index + 1 < len(argv):
                artifact = argv[index + 1]
                index += 2
            elif token == "-D" and index + 1 < len(argv):
                target_dir = Path(argv[index + 1])
                index += 2
            else:
                index += 1
        fail_artifact = ctrl.get("fail_run_download_artifact")
        artifact_failed = bool(fail_artifact) and (
            artifact == fail_artifact
            or (isinstance(fail_artifact, list) and artifact in fail_artifact)
        )
        if ctrl.get("fail_run_download") or artifact_failed or not run_id or not artifact or not target_dir:
            print("simulated run download failure", file=sys.stderr)
            return 1
        state = refresh(state)
        if artifact.startswith("release-candidate-"):
            run = next(
                (item for item in state.get("ci_runs", []) if item.get("id") == run_id),
                None,
            )
            if not run or run.get("head_sha") != state["sha"] or run.get("status") != "completed" or run.get("conclusion") != "success":
                print("candidate run not completed success / wrong sha", file=sys.stderr)
                return 1
            target_dir.mkdir(parents=True, exist_ok=True)
            if artifact == "release-candidate-manifest":
                manifest = candidate_manifest(state, run)
                (target_dir / "candidate-manifest.json").write_text(
                    json.dumps(manifest, ensure_ascii=False, indent=2), encoding="utf-8"
                )
                return 0
            if artifact == "release-candidate-linux":
                if not ARTIFACT_DIR:
                    print("artifact dir not configured", file=sys.stderr)
                    return 1
                source = ARTIFACT_DIR / "release-linux"
                if not source.is_dir():
                    print("candidate linux artifact missing", file=sys.stderr)
                    return 1
                for item in source.iterdir():
                    if item.is_file():
                        shutil.copy2(item, target_dir / item.name)
                return 0
            print("unknown candidate artifact", file=sys.stderr)
            return 1
        run = next(
            (item for item in state.get("release_runs", []) if item.get("id") == run_id),
            None,
        )
        if not run or run.get("head_sha") != state["sha"] or run.get("status") != "completed" or run.get("conclusion") != "success":
            print("bound run not completed success / wrong sha", file=sys.stderr)
            return 1
        artifact_dirs = ctrl.get("artifact_dirs_by_run") or {}
        source_key = f"{run_id}:{artifact}"
        if source_key in artifact_dirs:
            source = Path(artifact_dirs[source_key])
        else:
            if not ARTIFACT_DIR:
                print("artifact dir not configured", file=sys.stderr)
                return 1
            source = ARTIFACT_DIR / artifact
        if not source.is_dir():
            print(f"artifact missing: {artifact}", file=sys.stderr)
            return 1
        target_dir.mkdir(parents=True, exist_ok=True)
        for item in source.iterdir():
            if item.is_file():
                shutil.copy2(item, target_dir / item.name)
        return 0
    print(f"unsupported gh invocation: {argv}", file=sys.stderr)
    return 1


if __name__ == "__main__":
    sys.exit(main())
'''


FAKE_SSH = r'''#!/usr/bin/env python3
import json
import os
import subprocess
import sys
import time
from pathlib import Path

LOG = Path(os.environ["FAKE_LOG"])
argv = sys.argv[1:]
entry = {"ts": time.time(), "argv": ["ssh", *argv]}
with LOG.open("a", encoding="utf-8") as handle:
    handle.write(json.dumps(entry, ensure_ascii=False) + "\n")
index = 0
while index < len(argv):
    token = argv[index]
    if token in ("-F", "-o", "-p", "-i"):
        index += 2
        continue
    if token.startswith("-"):
        index += 1
        continue
    break
if index + 1 >= len(argv):
    print("ssh missing command", file=sys.stderr)
    sys.exit(2)
host = argv[index]
command = " ".join(argv[index + 1:])
entry["host"] = host
entry["command"] = command
with LOG.open("a", encoding="utf-8") as handle:
    handle.write(json.dumps({"ts": time.time(), "event": "ssh_exec", "host": host, "command": command}, ensure_ascii=False) + "\n")
proc = subprocess.run(command, shell=True, executable="/bin/sh", capture_output=True, text=True)
if proc.stdout:
    sys.stdout.write(proc.stdout)
if proc.stderr:
    sys.stderr.write(proc.stderr)
sys.exit(proc.returncode)
'''


FAKE_SCP = r'''#!/usr/bin/env python3
import json
import os
import shutil
import sys
import time
from pathlib import Path

LOG = Path(os.environ["FAKE_LOG"])
CONTROL = Path(os.environ["FAKE_CONTROL"]) if os.environ.get("FAKE_CONTROL") else None
argv = sys.argv[1:]
with LOG.open("a", encoding="utf-8") as handle:
    handle.write(json.dumps({"ts": time.time(), "argv": ["scp", *argv]}, ensure_ascii=False) + "\n")
ctrl = {}
if CONTROL and CONTROL.is_file():
    try:
        ctrl = json.loads(CONTROL.read_text(encoding="utf-8"))
    except Exception:
        ctrl = {}
if ctrl.get("fail_scp"):
    print("simulated scp failure", file=sys.stderr)
    sys.exit(1)
positional = []
index = 0
while index < len(argv):
    token = argv[index]
    if token in ("-F", "-o", "-i", "-P"):
        index += 2
        continue
    if token.startswith("-"):
        index += 1
        continue
    positional.append(token)
    index += 1
if len(positional) != 2:
    print(f"unexpected scp args: {argv}", file=sys.stderr)
    sys.exit(2)
source, dest = positional
if ":" not in source:
    print("remote source missing host:", file=sys.stderr)
    sys.exit(2)
remote_path = Path(source.split(":", 1)[1])
if not remote_path.is_file():
    print(f"remote file missing: {remote_path}", file=sys.stderr)
    sys.exit(1)
dest_path = Path(dest)
if dest_path.is_dir():
    dest_path = dest_path / remote_path.name
dest_path.parent.mkdir(parents=True, exist_ok=True)
shutil.copy2(remote_path, dest_path)
sys.exit(0)
'''


FAKE_NPX = r'''#!/usr/bin/env python3
import json
import os
import sys
import time
from pathlib import Path

LOG = Path(os.environ["FAKE_LOG"])
CONTROL = Path(os.environ["FAKE_CONTROL"]) if os.environ.get("FAKE_CONTROL") else None
argv = sys.argv[1:]
with LOG.open("a", encoding="utf-8") as handle:
    handle.write(json.dumps({"ts": time.time(), "event": "npx", "argv": argv}, ensure_ascii=False) + "\n")
ctrl = {}
if CONTROL and CONTROL.is_file():
    try:
        ctrl = json.loads(CONTROL.read_text(encoding="utf-8"))
    except Exception:
        ctrl = {}
if ctrl.get("fail_website_deploy"):
    print("simulated website deploy failure", file=sys.stderr)
    sys.exit(1)
if len(argv) < 5 or argv[:3] != ["wrangler", "pages", "deploy"]:
    print(f"unexpected npx args: {argv}", file=sys.stderr)
    sys.exit(2)
deploy_dir = Path(argv[3])
if deploy_dir.name != "website" or not deploy_dir.is_dir():
    print(f"unexpected website deploy dir: {argv[3]}", file=sys.stderr)
    sys.exit(2)
files = sorted(
    str(path.relative_to(deploy_dir))
    for path in deploy_dir.rglob("*")
    if path.is_file()
)
index = deploy_dir / "index.html"
index_html = index.read_text(encoding="utf-8") if index.is_file() else ""
state_path = os.environ.get("FAKE_WEBSITE_STATE")
if state_path:
    state = {}
    try:
        state = json.loads(Path(state_path).read_text(encoding="utf-8"))
    except Exception:
        state = {}
    state["deployments"] = int(state.get("deployments", 0)) + 1
    state["files"] = files
    state["index_html"] = index_html
    Path(state_path).write_text(json.dumps(state, ensure_ascii=False, indent=2), encoding="utf-8")
with LOG.open("a", encoding="utf-8") as handle:
    handle.write(
        json.dumps(
            {"ts": time.time(), "event": "website_deploy_contents", "dir": str(deploy_dir), "files": files},
            ensure_ascii=False,
        )
        + "\n"
    )
print("Deployment complete (simulated)")
sys.exit(0)
'''


FAKE_GIT = r'''#!/usr/bin/env python3
import json
import os
import sys
import time

REAL = os.environ.get("FAKE_REAL_GIT")
if not REAL:
    sys.stderr.write("FAKE_REAL_GIT missing\n")
    sys.exit(127)
argv = sys.argv[1:]
if argv[:1] == ["push"]:
    log_path = os.environ.get("FAKE_LOG")
    if log_path:
        with open(log_path, "a", encoding="utf-8") as handle:
            handle.write(
                json.dumps({"ts": time.time(), "event": "git_push", "argv": ["git", *argv]}, ensure_ascii=False)
                + "\n"
            )
os.execv(REAL, [REAL, *argv])
'''


FAKE_PWSH = r'''#!/usr/bin/env python3
import hashlib
import json
import os
import sys
import time
from pathlib import Path

LOG = Path(os.environ["FAKE_LOG"])
CONTROL = Path(os.environ["FAKE_CONTROL"]) if os.environ.get("FAKE_CONTROL") else None
argv = sys.argv[1:]
with LOG.open("a", encoding="utf-8") as handle:
    handle.write(json.dumps({"ts": time.time(), "event": "pwsh", "argv": argv}, ensure_ascii=False) + "\n")


def flag(name):
    if name in argv:
        index = argv.index(name)
        if index + 1 < len(argv):
            return argv[index + 1]
    return None


def ctrl_data():
    if CONTROL and CONTROL.is_file():
        try:
            return json.loads(CONTROL.read_text(encoding="utf-8"))
        except Exception:
            return {}
    return {}


script = flag("-File") or ""
if script.replace("\\", "/").endswith("scripts/package_windows.ps1"):
    if ctrl_data().get("fail_windows_build"):
        print("simulated windows build failure", file=sys.stderr)
        sys.exit(1)
    tag = flag("-Tag") or ""
    if not tag or flag("-Profile") != "dist":
        print(f"bad package_windows args: {argv}", file=sys.stderr)
        sys.exit(2)
    with LOG.open("a", encoding="utf-8") as handle:
        handle.write(json.dumps({"ts": time.time(), "event": "win_build_start", "tag": tag}, ensure_ascii=False) + "\n")
    barrier_root = os.environ.get("FAKE_PARALLEL_BARRIER_DIR")
    if barrier_root:
        barrier = Path(barrier_root)
        barrier.mkdir(parents=True, exist_ok=True)
        (barrier / "win_started").write_text(str(os.getpid()), encoding="utf-8")
        deadline = time.time() + float(os.environ.get("FAKE_BARRIER_TIMEOUT", "2"))
        required = [
            barrier / "mac_started",
            barrier / "win_started",
            barrier / "cloud_release_query",
        ]
        while time.time() < deadline:
            if all(path.is_file() for path in required):
                break
            time.sleep(0.01)
        else:
            with LOG.open("a", encoding="utf-8") as handle:
                handle.write(json.dumps({"ts": time.time(), "event": "win_barrier_timeout"}, ensure_ascii=False) + "\n")
            print("simulated parallel barrier timeout: windows build started serially", file=sys.stderr)
            sys.exit(1)
    time.sleep(float(os.environ.get("FAKE_BUILD_SLEEP", "0.25")))
    root = Path(script).resolve().parents[1]
    out = root / "dist" / tag
    out.mkdir(parents=True, exist_ok=True)
    setup = f"Fullfold-{tag}-windows-x64-setup.exe"
    portable = f"Fullfold-{tag}-windows-x64.zip"
    (out / setup).write_bytes(f"fixture-windows-setup-{tag}\n".encode("utf-8"))
    (out / portable).write_bytes(f"fixture-windows-zip-{tag}\n".encode("utf-8"))
    lines = []
    for name in sorted([setup, portable]):
        digest = hashlib.sha256((out / name).read_bytes()).hexdigest()
        lines.append(f"{digest}  {name}")
    (out / "SHA256SUMS.txt").write_text("\n".join(lines) + "\n", encoding="utf-8")
    with LOG.open("a", encoding="utf-8") as handle:
        handle.write(json.dumps({"ts": time.time(), "event": "win_build_end", "tag": tag}, ensure_ascii=False) + "\n")
    print(f"Windows fixture package generated: {out}")
    sys.exit(0)
if script.replace("\\", "/").endswith("scripts/test_windows_installer.ps1"):
    installer = flag("-Installer")
    if not installer or not Path(installer).is_file():
        print("missing installer for test_windows_installer", file=sys.stderr)
        sys.exit(1)
    time.sleep(0.02)
    print("Windows installer self-test passed (simulated)")
    sys.exit(0)
print(f"unexpected pwsh invocation: {argv}", file=sys.stderr)
sys.exit(2)
'''


PACKAGE_RELEASE_FIXTURE = r'''#!/usr/bin/env python3
import hashlib
import json
import os
import sys
import time
from pathlib import Path

LOG_PATH = os.environ.get("FAKE_LOG")
CONTROL = Path(os.environ["FAKE_CONTROL"]) if os.environ.get("FAKE_CONTROL") else None


def log(payload):
    if LOG_PATH:
        payload = dict(payload, ts=time.time())
        with open(LOG_PATH, "a", encoding="utf-8") as handle:
            handle.write(json.dumps(payload, ensure_ascii=False) + "\n")


tag = sys.argv[1] if len(sys.argv) > 1 else ""
args = sys.argv[2:]
target = ""
if "--target" in args:
    index = args.index("--target")
    if index + 1 < len(args):
        target = args[index + 1]
expected_commit = ""
if "--expected-commit" in args:
    index = args.index("--expected-commit")
    if index + 1 < len(args):
        expected_commit = args[index + 1]
if "--only-app" not in args or "--profile" not in args or target not in ("aarch64-apple-darwin", "x86_64-apple-darwin"):
    print(f"bad package_release args: {sys.argv[1:]}", file=sys.stderr)
    sys.exit(2)
if CONTROL and CONTROL.is_file():
    try:
        if json.loads(CONTROL.read_text(encoding="utf-8")).get("fail_mac_build"):
            print("simulated mac build failure", file=sys.stderr)
            sys.exit(1)
    except Exception:
        pass
arch = "arm64" if target.startswith("aarch64") else "x86_64"
log({"event": "mac_build_start", "tag": tag, "target": target, "expected_commit": expected_commit})
barrier_root = os.environ.get("FAKE_PARALLEL_BARRIER_DIR")
if barrier_root:
    barrier = Path(barrier_root)
    barrier.mkdir(parents=True, exist_ok=True)
    (barrier / "mac_started").write_text(str(os.getpid()), encoding="utf-8")
    deadline = time.time() + float(os.environ.get("FAKE_BARRIER_TIMEOUT", "2"))
    required = [
        barrier / "mac_started",
        barrier / "win_started",
        barrier / "cloud_release_query",
    ]
    while time.time() < deadline:
        if all(path.is_file() for path in required):
            break
        time.sleep(0.01)
    else:
        log({"event": "mac_barrier_timeout", "tag": tag, "target": target})
        print("simulated parallel barrier timeout: mac build started serially", file=sys.stderr)
        sys.exit(1)
time.sleep(float(os.environ.get("FAKE_BUILD_SLEEP", "0.25")))
root = Path(__file__).resolve().parents[1]
out = root / "dist" / tag
out.mkdir(parents=True, exist_ok=True)
name = f"Fullfold-{tag}-macos-{arch}.dmg"
(out / name).write_bytes(f"fixture-macos-{tag}-{arch}\n".encode("utf-8"))
lines = []
for path in sorted(out.glob("*.dmg")):
    digest = hashlib.sha256(path.read_bytes()).hexdigest()
    lines.append(f"{digest}  {path.name}")
(out / "SHA256SUMS.txt").write_text("\n".join(lines) + "\n", encoding="utf-8")
log({"event": "mac_build_end", "tag": tag, "target": target, "expected_commit": expected_commit})
print(f"macOS fixture package generated: {out / name}")
'''


STUB_SCRIPT = r'''#!/usr/bin/env python3
import sys

if "--fail" in sys.argv[1:]:
    print("simulated preflight failure", file=sys.stderr)
    sys.exit(1)
sys.exit(0)
'''


RELEASE_VERIFY_WRAPPER = r'''#!/usr/bin/env python3
"""测试夹具：导入真实 release_verify 规则；--self-test 在临时仓库跳过依赖真实源码树的自测。"""
import importlib.util
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
_spec = importlib.util.spec_from_file_location(
    "_fullfold_release_verify_impl", HERE / "_release_verify_impl.py"
)
_impl = importlib.util.module_from_spec(_spec)
sys.modules[_spec.name] = _impl
_spec.loader.exec_module(_impl)
for _name in dir(_impl):
    if not _name.startswith("__"):
        globals()[_name] = getattr(_impl, _name)

if __name__ == "__main__":
    if "--self-test" in sys.argv[1:]:
        sys.exit(0)
    sys.exit(_impl.main(sys.argv[1:]))
'''


ONLINE_VERIFY_STUB = r'''#!/usr/bin/env python3
import importlib.util
import json
import os
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
LOG = Path(os.environ["FAKE_LOG"]) if os.environ.get("FAKE_LOG") else None
CONTROL = Path(os.environ["FAKE_CONTROL"]) if os.environ.get("FAKE_CONTROL") else None


def _log(argv):
    if LOG:
        with LOG.open("a", encoding="utf-8") as handle:
            handle.write(json.dumps({"ts": time.time(), "event": "online_verify", "argv": argv}, ensure_ascii=False) + "\n")


def _read_ctrl():
    if CONTROL and CONTROL.is_file():
        try:
            return json.loads(CONTROL.read_text(encoding="utf-8"))
        except Exception:
            return {}
    return {}


def _write_ctrl(data):
    if CONTROL:
        tmp = CONTROL.with_name(CONTROL.name + f".tmp.{os.getpid()}")
        tmp.write_text(json.dumps(data, ensure_ascii=False), encoding="utf-8")
        tmp.replace(CONTROL)


if __name__ == "__main__":
    argv = sys.argv[1:]
    if "--self-test" in argv:
        sys.exit(0)
    ctrl = _read_ctrl()
    if "--check-repo-sync" in argv and ctrl.get("fail_repo_sync"):
        print("simulated repo sync failure", file=sys.stderr)
        sys.exit(1)
    if "--online" in argv:
        _log(argv)
        failures = int(ctrl.get("online_verify_failures", 0) or 0)
        if failures > 0:
            ctrl["online_verify_failures"] = failures - 1
            _write_ctrl(ctrl)
            print("simulated online verification failure", file=sys.stderr)
            sys.exit(1)
    sys.exit(0)


def _load_impl():
    path = HERE / "_release_online_verify_impl.py"
    spec = importlib.util.spec_from_file_location("_fullfold_online_verify_impl", path)
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


_impl = _load_impl()
DEFAULT_WEBSITE_URL = _impl.DEFAULT_WEBSITE_URL
DEFAULT_LATEST_URL = _impl.DEFAULT_LATEST_URL
DEFAULT_RELEASE_BASE = _impl.DEFAULT_RELEASE_BASE


def verify_latest_relay(*args, **kwargs):
    return _impl.verify_latest_relay(*args, **kwargs)


def check_website_sync(html, tag):
    return _impl.check_website_sync(html, tag)
'''


class LatestRelayServer:
    def __init__(self, tag: str, expected_token: str):
        self.tag = tag
        self.expected_token = expected_token
        self.current = None
        self.puts: list[dict] = []
        self.gets = 0
        outer = self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, _format, *_args):  # noqa: A003
                return

            def do_GET(self):
                outer.gets += 1
                if self.path != "/v1/latest.json":
                    self.send_response(404)
                    self.end_headers()
                    return
                if outer.current is None:
                    payload = {
                        "tag_name": "v1.1.0",
                        "html_url": "https://example.invalid/releases/v1.1.0",
                        "body": "old",
                        "published_at": "2026-11-01T00:00:00Z",
                        "assets": [],
                    }
                    header = "STALE"
                else:
                    payload = outer.current
                    header = "HIT"
                body = json.dumps(payload).encode("utf-8")
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("X-Fullfold-Cache", header)
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def do_PUT(self):
                length = int(self.headers.get("Content-Length", "0") or "0")
                raw = self.rfile.read(length)
                auth = self.headers.get("Authorization", "")
                expected = f"Bearer {outer.expected_token}"
                if auth != expected:
                    self.send_response(401)
                    self.end_headers()
                    return
                try:
                    payload = json.loads(raw.decode("utf-8"))
                except json.JSONDecodeError:
                    self.send_response(400)
                    self.end_headers()
                    return
                outer.current = payload
                outer.puts.append(
                    {"payload": payload, "auth_ok": True, "content_type": self.headers.get("Content-Type")}
                )
                body = json.dumps({"ok": True}).encode("utf-8")
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()

    @property
    def url(self) -> str:
        host, port = self.server.server_address[:2]
        return f"http://{host}:{port}/v1/latest.json"

    def close(self) -> None:
        self.server.shutdown()
        self.server.server_close()
        self.thread.join(timeout=5)


def fixture_website_html(tag: str) -> str:
    links = [
        f"Fullfold-{tag}-macos-arm64.dmg",
        f"Fullfold-{tag}-macos-x86_64.dmg",
        f"Fullfold-{tag}-windows-x64-setup.exe",
        f"Fullfold-{tag}-linux-x86_64.tar.gz",
    ]
    rows = [
        f'<a href="https://github.com/alice/fullfold/releases/download/{tag}/{name}">{name}</a>'
        for name in links
    ]
    rows.append(
        f'<a href="https://github.com/alice/fullfold/releases/download/{tag}/'
        f'fullfold-extension-chromium-{tag}.zip">extension</a>'
    )
    return "<html><body>\n" + "\n".join(rows) + "\n</body></html>\n"


class FakeWebsiteServer:
    def __init__(self, old_html: str, state_path: Path, *, required_deployments: int = 1):
        self.old_html = old_html
        self.state_path = state_path
        self.required_deployments = required_deployments
        self.gets = 0
        outer = self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, _format, *_args):  # noqa: A003
                return

            def do_GET(self):
                outer.gets += 1
                if self.path not in ("/", "/index.html"):
                    self.send_response(404)
                    self.end_headers()
                    return
                state = {}
                try:
                    state = json.loads(outer.state_path.read_text(encoding="utf-8"))
                except Exception:
                    state = {}
                deployments = int(state.get("deployments", 0))
                if (
                    deployments >= outer.required_deployments
                    and isinstance(state.get("index_html"), str)
                    and state.get("index_html")
                ):
                    body = state["index_html"].encode("utf-8")
                else:
                    body = outer.old_html.encode("utf-8")
                self.send_response(200)
                self.send_header("Content-Type", "text/html; charset=utf-8")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()

    @property
    def url(self) -> str:
        host, port = self.server.server_address[:2]
        return f"http://{host}:{port}/"

    def close(self) -> None:
        self.server.shutdown()
        self.server.server_close()
        self.thread.join(timeout=5)


class Simulation:
    def __init__(
        self,
        *,
        target_version: str = "1.2.3",
        base_version: str = "1.2.2",
        preexisting_tag_same_sha: bool = False,
        extension: bool = True,
    ):
        self.tag = f"v{target_version}"
        self.target_version = target_version
        keep = os.environ.get("FULLFOLD_ORCH_KEEP_TMP") == "1"
        temp_parent = os.environ.get("TMPDIR") or None
        self.base = Path(
            tempfile.mkdtemp(prefix=f"fullfold-orch-sim-{self.tag}-", dir=temp_parent)
        )
        self.keep = keep
        self.home = self.base / "home"
        self.appdata = self.base / "appdata"
        self.localappdata = self.base / "localappdata"
        self.tmpdir = self.base / "tmp"
        self.quiet_md = self.base / "quiet-md"
        for directory in (self.home, self.appdata, self.localappdata, self.tmpdir, self.quiet_md):
            directory.mkdir(parents=True, exist_ok=True)
        self.gitconfig = self.base / "gitconfig"
        self.gitconfig.write_text("", encoding="utf-8")
        self.fakebin = self.base / "bin"
        self.fakebin.mkdir()
        self.real_git = shutil.which("git")
        if not self.real_git:
            raise RuntimeError("git not found in PATH")
        self.log = self.base / "fake.log"
        self.control_path = self.base / "control.json"
        self.gh_state_path = self.base / "gh-state.json"
        self.artifacts = self.base / "artifacts"
        self.artifacts.mkdir()
        self.repo = self.base / "repo"
        self.origin = self.base / "origin.git"
        self.mac_repo = self.base / "mac repo"
        self.win_repo = self.base / "win repo"
        self.work_dir = self.base / "work"
        self.exchange_dir = self.base / "exchange"
        self.notes = self.base / "notes.md"
        self.notes.write_text(
            f"## Fullfold {self.tag} · 更新亮点 / What's New\n\n"
            f"- Fixture release notes for {self.tag} validation.\n",
            encoding="utf-8",
        )
        self.mac_ssh_config = self.base / "ssh-mac.conf"
        self.mac_ssh_config.write_text("Host mac-builder\n", encoding="utf-8")
        self.windows_ssh_config = self.base / "ssh-windows.conf"
        self.windows_ssh_config.write_text("Host win-builder\n", encoding="utf-8")
        self.latest_server = LatestRelayServer(self.tag, "fixture-token-123")
        self.website_state_path = self.base / "website-deploy-state.json"
        self.website_server = FakeWebsiteServer(
            fixture_website_html(f"v{base_version}"), self.website_state_path
        )
        self.set_control()
        self._install_fakes()
        self._setup_git_repo(target_version, base_version, preexisting_tag_same_sha)
        self._install_repo_scripts()
        self._setup_artifacts(extension)
        self._write_initial_gh_state(pre_extension=extension)
        self._write_control()

    def cleanup(self):
        try:
            self.latest_server.close()
            self.website_server.close()
        finally:
            if self.keep:
                print(f"[keep] {self.base}")
            else:
                shutil.rmtree(self.base, ignore_errors=True)

    def _install_fakes(self):
        files = {
            "gh": FAKE_GH,
            "git": FAKE_GIT,
            "ssh": FAKE_SSH,
            "scp": FAKE_SCP,
            "npx": FAKE_NPX,
            "pwsh": FAKE_PWSH,
        }
        for name, content in files.items():
            path = self.fakebin / name
            path.write_text(content, encoding="utf-8")
            path.chmod(0o755)

    def _git_env(self):
        env = strip_ci_github_env()
        env.update(
            {
                "HOME": str(self.home),
                "GIT_CONFIG_NOSYSTEM": "1",
                "GIT_CONFIG_GLOBAL": str(self.gitconfig),
                "GIT_TERMINAL_PROMPT": "0",
                "GIT_AUTHOR_NAME": "alice",
                "GIT_AUTHOR_EMAIL": "alice@example.com",
                "GIT_COMMITTER_NAME": "alice",
                "GIT_COMMITTER_EMAIL": "alice@example.com",
            }
        )
        return env

    def _git(self, args, *, cwd=None, check=True):
        proc = subprocess.run(
            ["git", *args],
            cwd=str(cwd or self.repo),
            env=self._git_env(),
            capture_output=True,
            text=True,
        )
        if check and proc.returncode != 0:
            raise RuntimeError(f"git failed: {args}: {proc.stderr or proc.stdout}")
        return proc

    def _setup_git_repo(self, target_version, base_version, preexisting_tag_same_sha):
        self.repo.mkdir()
        self._git(["-c", "init.defaultBranch=main", "init", "-q"], cwd=self.repo)
        self._git(["config", "user.name", "alice"])
        self._git(["config", "user.email", "alice@example.com"])
        self._git(["config", "commit.gpgsign", "false"])
        cargo = self.repo / "Cargo.toml"
        cargo.write_text(
            f'[workspace.package]\nversion = "{base_version}"\n', encoding="utf-8"
        )
        (self.repo / "README.md").write_text("# Fixture\n", encoding="utf-8")
        (self.repo / "README.zh-CN.md").write_text("# Fixture\n", encoding="utf-8")
        website = self.repo / "website"
        website.mkdir()
        (website / "index.html").write_text(
            fixture_website_html(f"v{base_version}"), encoding="utf-8"
        )
        scripts = self.repo / "scripts"
        scripts.mkdir()
        package_script = scripts / "package_release.sh"
        package_script.write_text(PACKAGE_RELEASE_FIXTURE, encoding="utf-8")
        package_script.chmod(0o755)
        (scripts / "package_windows.ps1").write_text("# fixture windows build script\n", encoding="utf-8")
        (scripts / "test_windows_installer.ps1").write_text("# fixture installer test\n", encoding="utf-8")
        self._git(["add", "-A"])
        self._git(["commit", "-q", "-m", "fixture base"])
        base_sha = self._git(["rev-parse", "HEAD"]).stdout.strip()
        self._git(["tag", "v" + base_version])
        subprocess.run(
            ["git", "-c", "init.defaultBranch=main", "init", "--bare", "-q", str(self.origin)],
            env=self._git_env(),
            check=True,
        )
        self._git(["remote", "add", "origin", str(self.origin)])
        self._git(["push", "-q", "origin", "main"])
        self._git(["push", "-q", "origin", f"refs/tags/v{base_version}"])
        self._git(["checkout", "-q", "-b", "release-candidate"])
        cargo.write_text(
            f'[workspace.package]\nversion = "{target_version}"\n', encoding="utf-8"
        )
        (website / "index.html").write_text(fixture_website_html(self.tag), encoding="utf-8")
        self._git(["add", "Cargo.toml", "website/index.html"])
        self._git(["commit", "-q", "-m", "fixture release candidate"])
        self.target_sha = self._git(["rev-parse", "HEAD"]).stdout.strip()
        self.base_sha = base_sha
        self._git(["push", "-q", "origin", "release-candidate"])
        if preexisting_tag_same_sha:
            self._git(["tag", self.tag])
            self._git(["push", "-q", "origin", f"refs/tags/{self.tag}"])
        for dest in (self.mac_repo, self.win_repo):
            self._git(
                ["clone", "-q", "--branch", "release-candidate", str(self.origin), str(dest)],
                cwd=self.base,
            )
            self._git(["config", "user.name", "alice"], cwd=dest)
            self._git(["config", "user.email", "alice@example.com"], cwd=dest)
        self._add_local_excludes(
            self.repo, ["dist/", "scripts/*.py", "__pycache__/", "*.pyc"]
        )
        for dest in (self.mac_repo, self.win_repo):
            self._add_local_excludes(
                dest, ["dist/", "__pycache__/", "*.pyc"]
            )

    def _add_local_excludes(self, repo: Path, patterns: list[str]) -> None:
        exclude = repo / ".git" / "info" / "exclude"
        exclude.parent.mkdir(parents=True, exist_ok=True)
        existing = exclude.read_text(encoding="utf-8") if exclude.is_file() else ""
        lines = existing.splitlines()
        for pattern in patterns:
            if pattern not in lines:
                lines.append(pattern)
        exclude.write_text("\n".join(lines) + "\n", encoding="utf-8")

    def _install_repo_scripts(self):
        scripts = self.repo / "scripts"
        for name in (
            "release_orchestrator.py",
            "release_merge.py",
            "release_ci_gate.py",
            "release_publish.py",
            "release_candidate.py",
        ):
            shutil.copy2(REAL_SCRIPTS / name, scripts / name)
        shutil.copy2(
            REAL_SCRIPTS / "release_verify.py",
            scripts / "_release_verify_impl.py",
        )
        (scripts / "release_verify.py").write_text(
            RELEASE_VERIFY_WRAPPER, encoding="utf-8"
        )
        shutil.copy2(
            REAL_SCRIPTS / "release_online_verify.py",
            scripts / "_release_online_verify_impl.py",
        )
        (scripts / "release_online_verify.py").write_text(ONLINE_VERIFY_STUB, encoding="utf-8")
        for name in (
            "hygiene.py",
            "layers.py",
            "payload_limits.py",
            "extension_version.py",
            "version_assets.py",
            "licences.py",
            "release_features.py",
            "shared_mock.py",
            "artifact_verify.py",
        ):
            (scripts / name).write_text(STUB_SCRIPT, encoding="utf-8")

    def _setup_artifacts(self, extension):
        linux_dir = self.artifacts / "release-linux"
        linux_dir.mkdir(parents=True)
        linux_name = f"Fullfold-{self.tag}-linux-x86_64.tar.gz"
        linux_data = f"fixture-linux-{self.tag}\n".encode("utf-8")
        (linux_dir / linux_name).write_bytes(linux_data)
        (linux_dir / "SHA256SUMS.txt").write_text(
            f"{hashlib.sha256(linux_data).hexdigest()}  {linux_name}\n",
            encoding="utf-8",
        )
        if extension:
            ext_dir = self.artifacts / "release-extension"
            ext_dir.mkdir(parents=True)
            ext_name = f"fullfold-extension-chromium-{self.tag}.zip"
            ext_data = f"fixture-extension-{self.tag}\n".encode("utf-8")
            (ext_dir / ext_name).write_bytes(ext_data)
            (ext_dir / "SHA256SUMS.txt").write_text(
                f"{hashlib.sha256(ext_data).hexdigest()}  {ext_name}\n",
                encoding="utf-8",
            )

    def _write_initial_gh_state(self, *, pre_extension: bool):
        state = {
            "sha": self.target_sha,
            "tag": self.tag,
            "next_run_id": 900,
            "ci_runs": [],
            "release_runs": [],
            "jobs_by_run": {},
            "releases": {},
            "ci_auto_complete_after": 0.25,
            "release_auto_complete_after": 0.25,
            "release_extension": pre_extension,
            "auto_tag_push_run": True,
            "auto_main_push_run": True,
            "main_auto_complete_after": 0.2,
            "main_auto_conclusion": "success",
            "main_quick_job_mode": "success",
            "repo_full_name": "alice/fullfold",
        }
        self.gh_state_path.write_text(json.dumps(state, indent=2), encoding="utf-8")

    def _write_control(self):
        self.control_path.write_text(json.dumps(self._control, indent=2), encoding="utf-8")

    def set_control(self, **kwargs):
        if not hasattr(self, "_control"):
            self._control = {}
        self._control.update(kwargs)
        if hasattr(self, "control_path") and self.control_path.parent.is_dir():
            self._write_control()

    def read_control(self):
        return json.loads(self.control_path.read_text(encoding="utf-8"))

    def read_gh_state(self):
        return json.loads(self.gh_state_path.read_text(encoding="utf-8"))

    def write_gh_state(self, state):
        self.gh_state_path.write_text(json.dumps(state, indent=2), encoding="utf-8")

    def update_gh_state(self, mutator):
        state = self.read_gh_state()
        mutator(state)
        self.write_gh_state(state)

    def seed_strict_ci_success(self, run_id: int = 7100):
        def mutator(state):
            if any(run.get("id") == run_id for run in state.get("ci_runs", [])):
                return
            state["ci_runs"].append(
                {
                    "id": run_id,
                    "head_sha": self.target_sha,
                    "head_branch": "release-candidate",
                    "ref": "refs/heads/release-candidate",
                    "event": "workflow_dispatch",
                    "path": ".github/workflows/ci.yml",
                    "status": "completed",
                    "conclusion": "success",
                    "created_at": "2026-12-01T00:00:00Z",
                    "created_epoch": time.time() - 10,
                    "auto_complete_after": 0,
                    "html_url": f"https://example.invalid/actions/runs/{run_id}",
                }
            )
            state.setdefault("jobs_by_run", {})[str(run_id)] = [
                {"name": "Full gates (check.py --full, CI-safe matrix)", "status": "completed", "conclusion": "success"},
                {"name": "Rust (ubuntu-22.04)", "status": "completed", "conclusion": "success"},
                {"name": "Rust (windows-2022)", "status": "completed", "conclusion": "success"},
                {"name": "Rust (macos-15-intel)", "status": "completed", "conclusion": "success"},
                {"name": "Real GUI Matrix Gate (Windows, strict, manual)", "status": "completed", "conclusion": "success"},
                {"name": CANDIDATE_BUILD_JOB, "status": "completed", "conclusion": "success"},
                {"name": CANDIDATE_VERIFY_JOB, "status": "completed", "conclusion": "success"},
            ]

        self.update_gh_state(mutator)

    def log_entries(self):
        if not self.log.is_file():
            return []
        return [
            json.loads(line)
            for line in self.log.read_text(encoding="utf-8").splitlines()
            if line.strip()
        ]

    def args(self, *, execute=False, publish=False, extra=None):
        args = [
            "--tag",
            self.tag,
            "--root",
            str(self.repo),
            "--notes-file",
            str(self.notes),
            "--work-dir",
            str(self.work_dir),
            "--exchange-dir",
            str(self.exchange_dir),
            "--dist-dir",
            str(self.repo / "dist" / self.tag),
            "--main-branch",
            "main",
            "--mac-ssh",
            "alice@mac-builder",
            "--mac-dir",
            str(self.mac_repo),
            "--mac-ssh-config",
            str(self.mac_ssh_config),
            "--windows-ssh",
            "alice@win-builder",
            "--windows-dir",
            str(self.win_repo),
            "--windows-ssh-config",
            str(self.windows_ssh_config),
            "--pages-project",
            "fullfold",
            "--pages-branch",
            "main",
            "--latest-url",
            self.latest_server.url,
            "--website-url",
            self.website_server.url,
            "--website-confirm-timeout",
            "0.8",
            "--release-base",
            "http://127.0.0.1:9/releases/{tag}",
            "--poll-interval",
            "0.05",
            "--run-discovery-timeout",
            "0.6",
            "--ci-timeout",
            "3",
            "--main-quick-timeout",
            "3",
            "--release-timeout",
            "3",
            "--build-timeout",
            "5",
        ]
        if execute:
            args.append("--execute")
        if publish:
            args.append("--publish")
        if extra:
            args.extend(extra)
        return args

    def _env(self, extra_env=None):
        env = strip_ci_github_env()
        env.update(
            {
                "GITHUB_REPOSITORY": "alice/fullfold",
                "FAKE_WEBSITE_STATE": str(self.website_state_path),
                "HOME": str(self.home),
                "APPDATA": str(self.appdata),
                "LOCALAPPDATA": str(self.localappdata),
                "TMPDIR": str(self.tmpdir),
                "QUIET_MD_HOME": str(self.quiet_md),
                "XDG_CACHE_HOME": str(self.home / ".cache"),
                "XDG_CONFIG_HOME": str(self.home / ".config"),
                "PATH": f"{self.fakebin}:{os.environ.get('PATH', '')}",
                "FAKE_LOG": str(self.log),
                "FAKE_GH_STATE": str(self.gh_state_path),
                "FAKE_CONTROL": str(self.control_path),
                "FAKE_ORIGIN": str(self.origin),
                "FAKE_ARTIFACT_DIR": str(self.artifacts),
                "FAKE_REAL_GIT": str(self.real_git),
                "FAKE_BUILD_SLEEP": "0.25",
                "FULLFOLD_STATS_TOKEN": "fixture-token-123",
                "GIT_CONFIG_NOSYSTEM": "1",
                "GIT_CONFIG_GLOBAL": str(self.gitconfig),
                "GIT_TERMINAL_PROMPT": "0",
                "NO_PROXY": "127.0.0.1,localhost",
                "no_proxy": "127.0.0.1,localhost",
            }
        )
        for proxy in (
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "ALL_PROXY",
            "http_proxy",
            "https_proxy",
            "all_proxy",
        ):
            env.pop(proxy, None)
        if extra_env:
            env.update(extra_env)
        return env

    def run(self, args, *, extra_env=None, timeout=120):
        cmd = [
            sys.executable,
            str(self.repo / "scripts" / "release_orchestrator.py"),
            *args,
        ]
        return subprocess.run(
            cmd,
            cwd=str(self.repo),
            env=self._env(extra_env),
            capture_output=True,
            text=True,
            timeout=timeout,
        )

    def state_path(self, tag=None):
        return self.work_dir / "state" / f"{tag or self.tag}.json"

    def notice_path(self, tag=None):
        return self.work_dir / "notices" / f"{tag or self.tag}.txt"

    def read_state(self, tag=None):
        return json.loads(self.state_path(tag).read_text(encoding="utf-8"))

    def git_log_or_ref(self, ref):
        proc = self._git(["rev-parse", "--verify", f"{ref}^{{commit}}"], check=False)
        return proc.stdout.strip() if proc.returncode == 0 else None

    def git_tags(self):
        return self._git(["tag", "--list"]).stdout.split()

    def origin_ref(self, ref: str):
        proc = subprocess.run(
            ["git", "--git-dir", str(self.origin), "rev-parse", "--verify", "--quiet", ref],
            capture_output=True,
            text=True,
        )
        return proc.stdout.strip() if proc.returncode == 0 else None


def release_run_fixture(
    sim: Simulation,
    run_id: int,
    *,
    created_at: str,
    status: str = "completed",
    conclusion: str | None = "success",
    event: str = "push",
    head_branch: str | None = None,
    ref: str | None = None,
    path: str = ".github/workflows/release.yml",
    jobs: list[dict] | None = None,
    repo: str | None = "alice/fullfold",
    head_repo: str | None = None,
    head_sha: str | None = None,
) -> dict:
    run = {
        "id": run_id,
        "head_sha": head_sha or sim.target_sha,
        "head_branch": sim.tag if head_branch is None else head_branch,
        "ref": ref if ref is not None else f"refs/tags/{sim.tag}",
        "event": event,
        "path": path,
        "status": status,
        "conclusion": conclusion,
        "created_at": created_at,
        "created_epoch": time.time() - 10,
        "auto_complete_after": 0,
        "html_url": f"https://example.invalid/actions/runs/{run_id}",
    }
    if repo is not None:
        run["repository"] = {"full_name": repo}
    if head_repo is not None or repo is not None:
        run["head_repository"] = {"full_name": head_repo or repo}
    if jobs is not None:
        state_jobs = list(jobs)
    else:
        state_jobs = [
            {"name": "Resolve release tag", "status": "completed", "conclusion": "success"},
            {"name": "Linux (x86_64)", "status": "completed", "conclusion": "success"},
            {"name": "Browser Extension (Chromium MV3)", "status": "completed", "conclusion": "success"},
        ]
    def mutate(state):
        state.setdefault("release_runs", []).append(run)
        state.setdefault("jobs_by_run", {})[str(run_id)] = state_jobs
    sim.update_gh_state(mutate)
    return run


def verify_only_jobs() -> list[dict]:
    return [
        {"name": "Resolve release tag", "status": "completed", "conclusion": "success"},
        {"name": "Verify Published Release Online", "status": "completed", "conclusion": "success"},
        {"name": "Linux (x86_64)", "status": "completed", "conclusion": "skipped"},
        {"name": "Browser Extension (Chromium MV3)", "status": "completed", "conclusion": "skipped"},
    ]


class ReleaseOrchestratorTests(unittest.TestCase):
    maxDiff = None

    def setUp(self):
        self._sims: list[Simulation] = []

    def tearDown(self):
        for sim in self._sims:
            sim.cleanup()

    def make_sim(self, **kwargs) -> Simulation:
        sim = Simulation(**kwargs)
        self._sims.append(sim)
        return sim

    def git_pushes(self, sim: Simulation) -> list[dict]:
        return [e for e in sim.log_entries() if e.get("event") == "git_push"]

    # ------------------------------------------------------------ 基础安全

    def test_dry_run_and_usage_guards_never_call_external_commands(self):
        sim = self.make_sim()
        proc = sim.run(sim.args())
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("[dry-run]", proc.stdout)
        self.assertIn("未执行任何外部命令", proc.stdout)
        self.assertIn("限时核对本次 main push 的 ci.yml 快检", proc.stdout)
        self.assertIn("不引用历史快检", proc.stdout)
        self.assertEqual(sim.log_entries(), [])
        self.assertEqual(self.git_pushes(sim), [])
        self.assertFalse(sim.state_path().exists())

        proc = sim.run(sim.args(publish=True))
        self.assertEqual(proc.returncode, 2)
        self.assertIn("--publish 需要同时传 --execute", proc.stderr)
        self.assertEqual(sim.log_entries(), [])
        self.assertFalse(sim.state_path().exists())

    # ------------------------------------------------------------ 全链路成功 + 并行

    def test_full_success_chain_with_extension_parallel_and_token_redaction(self):
        sim = self.make_sim()
        barrier_dir = sim.base / "parallel-barrier"
        proc = sim.run(
            sim.args(execute=True, publish=True),
            extra_env={
                "FAKE_PARALLEL_BARRIER_DIR": str(barrier_dir),
                "FAKE_BARRIER_TIMEOUT": "2",
            },
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + "\n---\n" + proc.stderr)
        self.assertIn("发布全流程完成", proc.stdout)
        state = sim.read_state()
        self.assertEqual(state["status"], "complete")
        self.assertEqual(state["sha"], sim.target_sha)
        self.assertTrue(state["ci"]["verified"])
        self.assertEqual(state["ci"]["trigger_run_id"] is not None, True)
        self.assertTrue(state["tagging"]["pushed"])
        self.assertTrue(state["tagging"]["remote_exists"])
        self.assertTrue(state["publish"]["released"])
        self.assertTrue(state["merge"]["done"])
        self.assertTrue(state["website"]["deployed"])
        self.assertTrue(state["website"]["confirmed"])
        self.assertTrue(state["online_verify"]["passed"])
        self.assertTrue(state["require_extension"])
        self.assertTrue(state["release_run"]["extension_built"])
        self.assertTrue(state["builds"]["extension"]["done"])
        main_push = state["tagging"]["main_push"]
        self.assertTrue(main_push["attempted"])
        self.assertTrue(main_push["verified"])
        self.assertEqual(main_push["parent_sha"], sim.base_sha)
        self.assertIsNotNone(main_push["run_id"])
        self.assertEqual(main_push["head_sha"], sim.target_sha)
        self.assertEqual(main_push["head_branch"], "main")
        self.assertEqual(main_push["ref"], "refs/heads/main")
        self.assertIn("Quick checks (dev)", main_push["quick_job"])
        gh_runs = sim.read_gh_state()["ci_runs"]
        matched_run = next(run for run in gh_runs if run["id"] == main_push["run_id"])
        self.assertTrue(matched_run.get("auto_main_push"))
        self.assertEqual(matched_run["event"], "push")
        self.assertEqual(matched_run["head_branch"], "main")
        pushes = self.git_pushes(sim)
        self.assertEqual(len(pushes), 2)
        self.assertTrue(any(f"{sim.target_sha}:refs/heads/main" in p["argv"] for p in pushes))
        self.assertTrue(any(f"refs/tags/{sim.tag}" in p["argv"] for p in pushes))
        self.assertFalse(any("--force" in p["argv"] or "-f" in p["argv"] for p in pushes))
        self.assertIsNone(state["last_notice"])

        # 精确绑定：远端 tag 与主线都指向候选 SHA。
        self.assertEqual(sim.git_log_or_ref(f"refs/tags/{sim.tag}"), sim.target_sha)
        origin_main = subprocess.run(
            ["git", "--git-dir", str(sim.origin), "rev-parse", "refs/heads/main"],
            capture_output=True,
            text=True,
            check=True,
        ).stdout.strip()
        self.assertEqual(origin_main, sim.target_sha)

        log = sim.log_entries()
        ci_triggers = [
            e for e in log
            if e.get("argv", [])[:3] == ["workflow", "run", "ci.yml"]
        ]
        self.assertEqual(len(ci_triggers), 1)
        self.assertIn("run_windows_strict_matrix=true", ci_triggers[0]["argv"])
        self.assertNotIn("--force", ci_triggers[0]["argv"])
        release_triggers = [
            e for e in log
            if e.get("argv", [])[:3] == ["workflow", "run", "release.yml"]
        ]
        self.assertEqual(release_triggers, [], "标签已触发 release.yml 时不得重复手动触发")
        downloads = [e for e in log if e.get("argv", [])[:2] == ["run", "download"]]
        self.assertEqual(len(downloads), 2)
        artifact_names = sorted(
            e["argv"][e["argv"].index("-n") + 1] for e in downloads
        )
        self.assertEqual(artifact_names, ["release-extension", "release-linux"])

        gh_state = sim.read_gh_state()
        self.assertFalse(gh_state["releases"][sim.tag]["isDraft"])
        self.assertEqual(set(gh_state["releases"][sim.tag]["assets"]), {
            f"Fullfold-{sim.tag}-windows-x64-setup.exe",
            f"Fullfold-{sim.tag}-windows-x64.zip",
            f"Fullfold-{sim.tag}-macos-arm64.dmg",
            f"Fullfold-{sim.tag}-macos-x86_64.dmg",
            f"Fullfold-{sim.tag}-linux-x86_64.tar.gz",
            f"fullfold-extension-chromium-{sim.tag}.zip",
            "SHA256SUMS.txt",
        })
        release_edits = [
            e for e in log
            if e.get("argv", [])[:3] == ["release", "edit", sim.tag]
            and "--draft=false" in e["argv"]
        ]
        self.assertEqual(len(release_edits), 1)

        # 官网部署、更新中转刷新与线上验真。
        npx_calls = [e for e in log if e.get("event") == "npx"]
        self.assertEqual(len(npx_calls), 1)
        self.assertEqual(npx_calls[0]["argv"][:3], ["wrangler", "pages", "deploy"])
        self.assertEqual(Path(npx_calls[0]["argv"][3]).name, "website")
        self.assertEqual(
            npx_calls[0]["argv"][4:6],
            ["--project-name", "fullfold"],
        )
        deploy_contents = [e for e in log if e.get("event") == "website_deploy_contents"]
        self.assertEqual(len(deploy_contents), 1)
        self.assertEqual(deploy_contents[0]["files"], ["index.html"])
        self.assertEqual(len(sim.latest_server.puts), 1)
        put_payload = sim.latest_server.puts[0]["payload"]
        self.assertEqual(put_payload["tag_name"], sim.tag)
        self.assertTrue(sim.latest_server.puts[0]["auth_ok"])
        online_calls = [e for e in log if e.get("event") == "online_verify"]
        self.assertEqual(len(online_calls), 1)
        self.assertIn("--online", online_calls[0]["argv"])
        self.assertIn("--require-extension", online_calls[0]["argv"])
        self.assertIn("--check-repo-sync", online_calls[0]["argv"])
        self.assertIn(sim.latest_server.url, online_calls[0]["argv"])

        # macOS / Windows 本机脚本并行启动（远端命令字符串包含真实参数）。
        mac_starts = [e for e in log if e.get("event") == "mac_build_start"]
        mac_ends = [e for e in log if e.get("event") == "mac_build_end"]
        win_starts = [e for e in log if e.get("event") == "win_build_start"]
        self.assertEqual(len(mac_starts), 2)
        self.assertEqual(len(mac_ends), 2)
        self.assertEqual(len(win_starts), 1)
        for marker in ("mac_started", "win_started", "cloud_release_query"):
            self.assertTrue(
                (barrier_dir / marker).is_file(),
                f"并行握手未完成：缺少 {marker}",
            )
        ssh_exec = [e for e in log if e.get("event") == "ssh_exec"]
        mac_commands = [
            e["command"] for e in ssh_exec
            if "./scripts/package_release.sh" in e.get("command", "")
        ]
        self.assertEqual(len(mac_commands), 2)
        self.assertTrue(any("--target aarch64-apple-darwin" in cmd for cmd in mac_commands))
        self.assertTrue(any("--target x86_64-apple-darwin" in cmd for cmd in mac_commands))
        win_commands = [
            e["command"] for e in ssh_exec
            if "package_windows.ps1" in e.get("command", "")
        ]
        self.assertEqual(len(win_commands), 1)
        self.assertIn("-Tag", win_commands[0])
        self.assertIn("-Profile dist", win_commands[0])
        self.assertTrue(
            any(
                e.get("argv", [])[:1] == ["ssh"]
                and "-F" in e.get("argv", [])
                and str(sim.mac_ssh_config) in e.get("argv", [])
                for e in log
            )
        )
        self.assertTrue(
            any(
                e.get("argv", [])[:1] == ["ssh"]
                and "-F" in e.get("argv", [])
                and str(sim.windows_ssh_config) in e.get("argv", [])
                for e in log
            )
        )
        self.assertTrue(
            any(
                "test_windows_installer.ps1" in e.get("command", "")
                and "-SkipGuiLaunch" in e.get("command", "")
                for e in ssh_exec
            )
        )
        # 云端 run 查询在并行打包期间即开始（不是等本机打包完成后才启动）。
        release_queries = [
            e for e in log
            if e.get("argv", [])[:1] == ["api"]
            and "/actions/workflows/release.yml/runs" in e.get("argv", ["", ""])[1]
        ]
        self.assertGreaterEqual(len(release_queries), 1)
        self.assertEqual(
            sorted(p.name for p in barrier_dir.iterdir()),
            ["cloud_release_query", "mac_started", "win_started"],
        )

        # Token 绝不进入状态、通知或命令日志。
        token = "fixture-token-123"
        self.assertNotIn(token, sim.state_path().read_text(encoding="utf-8"))
        self.assertNotIn(token, json.dumps(log))
        self.assertFalse(sim.notice_path().exists())

    # ------------------------------------------------------------ 草稿 -> 显式公开 & 重复执行

    def test_draft_requires_explicit_publish_and_repeat_is_noop(self):
        sim = self.make_sim()
        draft_proc = sim.run(sim.args(execute=True))
        self.assertEqual(draft_proc.returncode, 0, draft_proc.stdout + draft_proc.stderr)
        state = sim.read_state()
        self.assertEqual(state["status"], "draft_ready")
        self.assertTrue(state["draft"]["verified"])
        self.assertFalse(state["publish"]["released"])
        self.assertTrue(sim.read_gh_state()["releases"][sim.tag]["isDraft"])
        log_after_draft = sim.log_entries()
        self.assertFalse(
            any(
                e.get("argv", [])[:3] == ["release", "edit", sim.tag]
                and "--draft=false" in e["argv"]
                for e in log_after_draft
            )
        )
        self.assertEqual(sim.latest_server.puts, [])
        self.assertEqual(
            [e for e in log_after_draft if e.get("event") == "npx"], []
        )

        # 重复执行阶段相同命令：零写入空操作（日志与状态都不变）。
        before_state_text = sim.state_path().read_text(encoding="utf-8")
        repeat_proc = sim.run(sim.args(execute=True))
        self.assertEqual(repeat_proc.returncode, 0, repeat_proc.stderr)
        self.assertIn("草稿已核对", repeat_proc.stdout)
        self.assertEqual(len(sim.log_entries()), len(log_after_draft))
        self.assertEqual(sim.state_path().read_text(encoding="utf-8"), before_state_text)

        self.assertEqual(len(self.git_pushes(sim)), 2)

        # 显式 --publish 才公开；已有草稿走 upload --clobber，不重复 create。
        publish_proc = sim.run(sim.args(execute=True, publish=True))
        self.assertEqual(publish_proc.returncode, 0, publish_proc.stdout + publish_proc.stderr)
        state = sim.read_state()
        self.assertEqual(state["status"], "complete")
        self.assertEqual(len(self.git_pushes(sim)), 2)
        log_after_publish = sim.log_entries()
        releases = [
            e for e in log_after_publish if e.get("argv", [])[:2] == ["release", "create"]
        ]
        self.assertEqual(len(releases), 1)
        self.assertTrue(
            any(e.get("argv", [])[:2] == ["release", "upload"] and "--clobber" in e["argv"] for e in log_after_publish)
        )
        self.assertEqual(len(sim.latest_server.puts), 1)

        # 完成后重复执行：不再做任何外部写入。
        count_after_complete = len(sim.log_entries())
        state_text = sim.state_path().read_text(encoding="utf-8")
        again = sim.run(sim.args(execute=True, publish=True))
        self.assertEqual(again.returncode, 0, again.stderr)
        self.assertIn("已完成", again.stdout)
        self.assertEqual(len(sim.log_entries()), count_after_complete)
        self.assertEqual(sim.state_path().read_text(encoding="utf-8"), state_text)
        self.assertEqual(len(self.git_pushes(sim)), 2)

    # ------------------------------------------------------------ 失败通知与断点恢复

    def test_failure_notifications_and_breakpoint_resume_avoid_duplicate_writes(self):
        sim = self.make_sim()
        sim.set_control(fail_website_deploy=True, online_verify_failures=1)

        first = sim.run(sim.args(execute=True, publish=True))
        self.assertEqual(first.returncode, 1, first.stdout + first.stderr)
        self.assertIn("官网部署失败", first.stderr)
        self.assertTrue(sim.notice_path().is_file())
        notice_text = sim.notice_path().read_text(encoding="utf-8")
        self.assertIn("FAILURE", notice_text)
        self.assertIn("官网部署失败", notice_text)
        self.assertIn("续跑", notice_text)
        state = sim.read_state()
        self.assertEqual(state["status"], "failed")
        self.assertEqual(state["phase"], "website")
        self.assertTrue(state["publish"]["released"])
        self.assertFalse(state["website"]["deployed"])
        log_first = sim.log_entries()
        release_creates = len(
            [e for e in log_first if e.get("argv", [])[:2] == ["release", "create"]]
        )
        publish_edits = len(
            [
                e for e in log_first
                if e.get("argv", [])[:3] == ["release", "edit", sim.tag]
                and "--draft=false" in e["argv"]
            ]
        )
        self.assertEqual(release_creates, 1)
        self.assertEqual(publish_edits, 1)
        self.assertEqual(len(sim.latest_server.puts), 0)

        # 修复官网后恢复：只做未完成步骤；线上验真首次失败（模拟传播/校验未过）。
        sim.set_control(fail_website_deploy=False)
        second = sim.run(sim.args(execute=True, publish=True))
        self.assertEqual(second.returncode, 1, second.stdout + second.stderr)
        self.assertIn("线上验真失败", second.stderr)
        state = sim.read_state()
        self.assertEqual(state["status"], "failed")
        self.assertEqual(state["phase"], "online_verify")
        self.assertTrue(state["website"]["deployed"])
        self.assertTrue(state["latest"]["checked"])
        self.assertTrue(state["latest"]["refreshed"])
        log_second = sim.log_entries()
        self.assertEqual(
            len([e for e in log_second if e.get("argv", [])[:2] == ["release", "create"]]),
            release_creates,
        )
        self.assertEqual(
            len(
                [
                    e for e in log_second
                    if e.get("argv", [])[:3] == ["release", "edit", sim.tag]
                    and "--draft=false" in e["argv"]
                ]
            ),
            publish_edits,
        )
        # 首次失败的官网部署会在续跑时重试一次；发布/构建不再重复。
        self.assertEqual(len([e for e in log_second if e.get("event") == "npx"]), 2)
        self.assertEqual(len(sim.latest_server.puts), 1)
        online_logs = [e for e in log_second if e.get("event") == "online_verify"]
        self.assertEqual(len(online_logs), 1)

        # 再次续跑：仅补跑线上验真，不重复部署/刷新/发布/构建。
        third = sim.run(sim.args(execute=True, publish=True))
        self.assertEqual(third.returncode, 0, third.stdout + third.stderr)
        state = sim.read_state()
        self.assertEqual(state["status"], "complete")
        self.assertTrue(state["online_verify"]["passed"])
        log_third = sim.log_entries()
        self.assertEqual(len([e for e in log_third if e.get("event") == "npx"]), 2)
        self.assertEqual(len(sim.latest_server.puts), 1)
        self.assertEqual(
            len([e for e in log_third if e.get("argv", [])[:2] == ["release", "create"]]),
            1,
        )
        self.assertEqual(
            len(
                [
                    e for e in log_third
                    if e.get("argv", [])[:3] == ["release", "edit", sim.tag]
                    and "--draft=false" in e["argv"]
                ]
            ),
            1,
        )
        self.assertEqual(
            len([e for e in log_third if e.get("event") == "online_verify"]), 2
        )
        # 构建/取件命令也不重复。
        self.assertEqual(
            len(
                [
                    e for e in log_third
                    if e.get("event") == "ssh_exec"
                    and "package_release.sh" in e.get("command", "")
                ]
            ),
            2,
        )
        self.assertEqual(
            len([e for e in log_third if e.get("argv", [])[:2] == ["run", "download"]]),
            2,
        )
        self.assertNotIn("fixture-token-123", sim.notice_path().read_text(encoding="utf-8"))
        self.assertNotIn("fixture-token-123", sim.state_path().read_text(encoding="utf-8"))

    # ------------------------------------------------------------ 超时状态与续等

    def test_ci_timeout_is_resumable_without_retrigger(self):
        sim = self.make_sim()
        # 预置一个同 SHA 但仍在运行的手动 CI 运行；编排器应等待而不是再触发。
        def seed_in_progress(state):
            # created_epoch 放到未来 -> 不会自动完成，稳定触发等待超时。
            state["ci_runs"].append(
                {
                    "id": 7001,
                    "head_sha": sim.target_sha,
                    "head_branch": "release-candidate",
                    "ref": "refs/heads/release-candidate",
                    "event": "workflow_dispatch",
                    "path": ".github/workflows/ci.yml",
                    "status": "in_progress",
                    "conclusion": None,
                    "created_at": "2026-12-01T00:00:00Z",
                    "created_epoch": time.time() + 3600,
                    "auto_complete_after": 0,
                    "html_url": "https://example.invalid/actions/runs/7001",
                }
            )
            state["jobs_by_run"]["7001"] = [
                {"name": "Full gates (check.py --full, CI-safe matrix)", "status": "queued", "conclusion": None},
                {"name": "Rust (ubuntu-22.04)", "status": "queued", "conclusion": None},
                {"name": "Rust (windows-2022)", "status": "queued", "conclusion": None},
                {"name": "Rust (macos-15-intel)", "status": "queued", "conclusion": None},
                {"name": "Real GUI Matrix Gate (Windows, strict, manual)", "status": "queued", "conclusion": None},
            ]

        sim.update_gh_state(seed_in_progress)

        first = sim.run(
            sim.args(execute=True, extra=["--ci-timeout", "0.2", "--poll-interval", "0.05"])
        )
        self.assertEqual(first.returncode, 3, first.stdout + first.stderr)
        state = sim.read_state()
        self.assertEqual(state["status"], "waiting")
        self.assertEqual(state["phase"], "ci")
        self.assertEqual(state["ci"]["waited_run_id"], 7001)
        self.assertIn("超时", sim.notice_path().read_text(encoding="utf-8"))
        log_first = sim.log_entries()
        self.assertEqual(
            [e for e in log_first if e.get("argv", [])[:3] == ["workflow", "run", "ci.yml"]],
            [],
        )
        # 不重复触发。
        self.assertEqual(
            len([run for run in sim.read_gh_state()["ci_runs"] if run.get("event") == "workflow_dispatch"]),
            1,
        )

        # 运行完成后续跑：复用同一 run，不触发新 run，并继续到草稿核对。
        def complete_run(state):
            run = state["ci_runs"][0]
            run["created_epoch"] = time.time() - 10
            run["auto_complete_after"] = 0
            run["auto_conclusion"] = "success"

        sim.update_gh_state(complete_run)
        second = sim.run(sim.args(execute=True))
        self.assertEqual(second.returncode, 0, second.stdout + second.stderr)
        state = sim.read_state()
        self.assertEqual(state["status"], "draft_ready")
        self.assertTrue(state["ci"]["verified"])
        log_second = sim.log_entries()
        self.assertEqual(
            [e for e in log_second if e.get("argv", [])[:3] == ["workflow", "run", "ci.yml"]],
            [],
        )
        self.assertEqual(
            len([run for run in sim.read_gh_state()["ci_runs"] if run.get("event") == "workflow_dispatch"]),
            1,
        )

    # ------------------------------------------------------------ 错误 SHA / 已有版本 / 已有同 SHA 标签

    def test_rejects_wrong_sha_tag_and_non_sequential_or_mismatched_state(self):
        # 1) 同名 tag 指向别的 SHA：拒绝覆盖，不调用任何外部命令。
        sim = self.make_sim()
        sim._git(["tag", sim.tag, sim.base_sha])
        proc = sim.run(sim.args(execute=True))
        self.assertEqual(proc.returncode, 1)
        self.assertIn("拒绝覆盖已有标签", proc.stderr)
        self.assertEqual(sim.git_log_or_ref(f"refs/tags/{sim.tag}"), sim.base_sha)
        self.assertEqual(sim.log_entries(), [])

        # 2) 已有更高版本 tag，目标版本更低：拒绝非顺序新标签。
        sim2 = self.make_sim(target_version="1.1.0", extension=False)
        proc = sim2.run(sim2.args(execute=True))
        self.assertEqual(proc.returncode, 1, proc.stderr)
        self.assertIn("不是顺序新标签", proc.stderr)
        self.assertEqual(sim2.git_log_or_ref(f"refs/tags/{sim2.tag}"), None)
        self.assertEqual(sim2.log_entries(), [])
        self.assertTrue(sim2.notice_path().is_file())

        # 3) 状态文件绑定不同 SHA：拒绝混用。
        sim3 = self.make_sim()
        sim3.state_path().parent.mkdir(parents=True, exist_ok=True)
        sim3.state_path().write_text(
            json.dumps(
                {
                    "schema": 1,
                    "tag": sim3.tag,
                    "sha": "0" * 40,
                    "status": "running",
                },
                indent=2,
            ),
            encoding="utf-8",
        )
        proc = sim3.run(sim3.args(execute=True))
        self.assertEqual(proc.returncode, 1)
        self.assertIn("绑定的是", proc.stderr)
        self.assertEqual(sim3.log_entries(), [])

    def test_existing_tag_same_sha_resumes_without_recreating_or_retriggering(self):
        sim = self.make_sim(preexisting_tag_same_sha=True)

        def seed_successful_ci(state):
            state["ci_runs"].append(
                {
                    "id": 7100,
                    "head_sha": sim.target_sha,
                    "head_branch": "release-candidate",
                    "ref": "refs/heads/release-candidate",
                    "event": "workflow_dispatch",
                    "path": ".github/workflows/ci.yml",
                    "status": "completed",
                    "conclusion": "success",
                    "created_at": "2026-12-01T00:00:00Z",
                    "created_epoch": time.time() - 10,
                    "auto_complete_after": 0,
                    "html_url": "https://example.invalid/actions/runs/7100",
                }
            )
            state["jobs_by_run"]["7100"] = [
                {"name": "Full gates (check.py --full, CI-safe matrix)", "status": "completed", "conclusion": "success"},
                {"name": "Rust (ubuntu-22.04)", "status": "completed", "conclusion": "success"},
                {"name": "Rust (windows-2022)", "status": "completed", "conclusion": "success"},
                {"name": "Rust (macos-15-intel)", "status": "completed", "conclusion": "success"},
                {"name": "Real GUI Matrix Gate (Windows, strict, manual)", "status": "completed", "conclusion": "success"},
            ]

        sim.update_gh_state(seed_successful_ci)
        proc = sim.run(sim.args(execute=True, publish=True))
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stdout + proc.stderr)
        self.assertIn("安全续接", proc.stdout)
        state = sim.read_state()
        self.assertEqual(state["status"], "complete")
        self.assertTrue(state["tagging"]["resumed_existing"])
        self.assertFalse(state["tagging"]["pushed"])
        self.assertTrue(state["tagging"]["remote_exists"])
        self.assertTrue(state["tagging"]["main_push"]["attempted"])
        self.assertTrue(state["tagging"]["main_push"]["verified"])
        self.assertEqual(sim.git_log_or_ref(f"refs/tags/{sim.tag}"), sim.target_sha)
        pushes = self.git_pushes(sim)
        self.assertEqual(len(pushes), 1, "主线需快进时只推送 main；已有同 SHA 标签不重复推送")
        self.assertIn(f"{sim.target_sha}:refs/heads/main", pushes[0]["argv"])
        self.assertFalse(any(f"refs/tags/{sim.tag}" in p["argv"] for p in pushes))
        log = sim.log_entries()
        self.assertEqual(
            [e for e in log if e.get("argv", [])[:3] == ["workflow", "run", "release.yml"]],
            [],
        )
        self.assertEqual(
            [e for e in log if e.get("argv", [])[:3] == ["workflow", "run", "ci.yml"]],
            [],
        )

    def test_wrong_sha_release_run_rejected_and_stale_artifact_rejected(self):
        # 1) 状态绑定的 release run 的 head_sha 不是候选 SHA：拒绝取件。
        sim = self.make_sim(
            preexisting_tag_same_sha=True, extension=True
        )
        wrong_sha = "f" * 40
        run_id = 777

        def seed_wrong_run(state):
            state["release_runs"].append(
                {
                    "id": run_id,
                    "head_sha": wrong_sha,
                    "head_branch": sim.tag,
                    "ref": f"refs/tags/{sim.tag}",
                    "event": "push",
                    "path": ".github/workflows/release.yml",
                    "status": "completed",
                    "conclusion": "success",
                    "created_at": "2026-12-01T00:00:00Z",
                    "created_epoch": time.time() - 10,
                    "auto_complete_after": 0,
                    "html_url": "https://example.invalid/actions/runs/777",
                }
            )
            state["jobs_by_run"]["777"] = [
                {"name": "Resolve release tag", "status": "completed", "conclusion": "success"},
                {"name": "Linux (x86_64)", "status": "completed", "conclusion": "success"},
                {"name": "Browser Extension (Chromium MV3)", "status": "completed", "conclusion": "success"},
            ]

        sim.update_gh_state(seed_wrong_run)
        # 预置状态：CI 已验证 + 绑定错误 run，跳过初始 CI 触发，直接验证云端绑定。
        sim.work_dir.mkdir(parents=True, exist_ok=True)
        (sim.work_dir / "state").mkdir(parents=True, exist_ok=True)
        state_path = sim.state_path()
        state_path.write_text(
            json.dumps(
                {
                    "schema": 1,
                    "tag": sim.tag,
                    "sha": sim.target_sha,
                    "status": "running",
                    "ci": {"verified": True},
                    "release_run": {"run_id": run_id},
                },
                indent=2,
            ),
            encoding="utf-8",
        )
        proc = sim.run(sim.args(execute=True))
        self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
        self.assertIn("head_sha", proc.stderr)
        log = sim.log_entries()
        self.assertEqual([e for e in log if e.get("argv", [])[:2] == ["run", "download"]], [])
        self.assertEqual([e for e in log if e.get("argv", [])[:2] == ["release", "create"]], [])
        self.assertEqual(sim.read_state()["status"], "failed")

        # 2) 云端 artifact 是旧 tag/多余文件：拒绝合并与发布。
        sim2 = self.make_sim()
        linux_dir = sim2.artifacts / "release-linux"
        for item in linux_dir.iterdir():
            item.unlink()
        stale_name = "Fullfold-v1.1.0-linux-x86_64.tar.gz"
        stale_data = b"stale-old-tag\n"
        (linux_dir / stale_name).write_bytes(stale_data)
        (linux_dir / "SHA256SUMS.txt").write_text(
            f"{hashlib.sha256(stale_data).hexdigest()}  {stale_name}\n", encoding="utf-8"
        )
        proc2 = sim2.run(sim2.args(execute=True))
        self.assertEqual(proc2.returncode, 1, proc2.stdout + proc2.stderr)
        self.assertIn("云端 linux artifact 来源/内容校验失败", proc2.stderr)
        self.assertFalse((sim2.repo / "dist" / sim2.tag).exists())
        self.assertTrue(sim2.notice_path().is_file())
        log2 = sim2.log_entries()
        self.assertEqual([e for e in log2 if e.get("argv", [])[:2] == ["release", "create"]], [])
        self.assertFalse(sim2.read_state()["merge"]["done"])

    def test_release_workflow_manual_trigger_once_when_tag_push_run_missing(self):
        sim = self.make_sim(preexisting_tag_same_sha=True)
        sim.update_gh_state(lambda state: state.update({"auto_tag_push_run": False}))
        proc = sim.run(
            sim.args(execute=True, extra=["--run-discovery-timeout", "0.15"])
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        state = sim.read_state()
        self.assertEqual(state["status"], "draft_ready")
        log = sim.log_entries()
        release_triggers = [
            e for e in log if e.get("argv", [])[:3] == ["workflow", "run", "release.yml"]
        ]
        self.assertEqual(len(release_triggers), 1)
        self.assertEqual(state["release_run"]["event"], "workflow_dispatch")
        self.assertEqual(state["release_run"]["head_sha"], sim.target_sha)

    # ------------------------------------------------------------ main 快进后的本次 push 快检与并发

    def _seed_historical_push_success(self, sim: Simulation, run_id: int = 800):
        def mutator(state):
            state["ci_runs"].append(
                {
                    "id": run_id,
                    "head_sha": sim.target_sha,
                    "head_branch": "main",
                    "ref": "refs/heads/main",
                    "event": "push",
                    "path": ".github/workflows/ci.yml",
                    "status": "completed",
                    "conclusion": "success",
                    "created_at": "2026-12-01T00:00:00Z",
                    "created_epoch": time.time() - 1000,
                    "auto_complete_after": 0,
                    "repository": {"full_name": "alice/fullfold"},
                    "head_repository": {"full_name": "alice/fullfold"},
                    "html_url": f"https://example.invalid/actions/runs/{run_id}",
                }
            )
            state.setdefault("jobs_by_run", {})[str(run_id)] = [
                {"name": "Quick checks (dev)", "status": "completed", "conclusion": "success"}
            ]

        sim.update_gh_state(mutator)

    def _make_other_commit(self, sim: Simulation) -> str:
        sim._git(["checkout", "-q", "-b", "other", sim.base_sha])
        (sim.repo / "other.txt").write_text("concurrent change\n", encoding="utf-8")
        sim._git(["add", "other.txt"])
        sim._git(["commit", "-q", "-m", "concurrent other commit"])
        other_sha = sim._git(["rev-parse", "HEAD"]).stdout.strip()
        sim._git(["push", "-q", "origin", "other"])
        sim._git(["checkout", "-q", "release-candidate"])
        return other_sha

    def test_main_push_quick_excludes_history_and_resumes_without_repush(self):
        sim = self.make_sim()
        sim.seed_strict_ci_success()
        self._seed_historical_push_success(sim, 800)
        sim.update_gh_state(lambda state: state.update({"auto_main_push_run": False}))

        first = sim.run(sim.args(execute=True, extra=["--main-quick-timeout", "0.2"]))
        self.assertEqual(first.returncode, 3, first.stdout + first.stderr)
        state = sim.read_state()
        self.assertEqual(state["status"], "waiting")
        self.assertEqual(state["phase"], "main_push_quick")
        self.assertTrue(state["tagging"]["main_pushed"])
        main_push = state["tagging"]["main_push"]
        self.assertTrue(main_push["attempted"])
        self.assertIsNone(main_push["run_id"])
        self.assertFalse(main_push["verified"])
        self.assertEqual(state["tagging"]["pushed"], False)
        self.assertIsNone(sim.origin_ref(f"refs/tags/{sim.tag}^{{commit}}"))
        self.assertIsNone(sim.git_log_or_ref(f"refs/tags/{sim.tag}"))
        pushes = self.git_pushes(sim)
        self.assertEqual(len(pushes), 1, "仅应普通快进 main 一次")
        self.assertIn(f"{sim.target_sha}:refs/heads/main", pushes[0]["argv"])
        notice = sim.notice_path().read_text(encoding="utf-8")
        self.assertIn("TIMEOUT", notice)
        self.assertIn("main push", notice)
        self.assertIn("续跑", notice)

        # 恢复：同 SHA main 已是目标，不重复推送；排除历史 800 后找到本次 push 快检。
        sim.update_gh_state(lambda state: state.update({"auto_main_push_run": True}))
        second = sim.run(sim.args(execute=True))
        self.assertEqual(second.returncode, 0, second.stdout + second.stderr)
        state = sim.read_state()
        self.assertEqual(state["status"], "draft_ready")
        main_push = state["tagging"]["main_push"]
        self.assertTrue(main_push["verified"])
        self.assertNotEqual(main_push["run_id"], 800)
        self.assertIn("Quick checks (dev)", main_push["quick_job"])
        pushes = self.git_pushes(sim)
        self.assertEqual(len(pushes), 2, "恢复后不得重复推送 main，只应补推标签")
        self.assertEqual(
            len([p for p in pushes if f"{sim.target_sha}:refs/heads/main" in p["argv"]]),
            1,
        )
        self.assertTrue(any(f"refs/tags/{sim.tag}" in p["argv"] for p in pushes))
        self.assertEqual(sim.git_log_or_ref(f"refs/tags/{sim.tag}"), sim.target_sha)

    def test_main_push_quick_inprogress_timeout_resumes_same_run_without_repush(self):
        sim = self.make_sim()
        sim.seed_strict_ci_success()
        sim.update_gh_state(lambda state: state.update({"main_auto_complete_after": 999}))
        first = sim.run(sim.args(execute=True, extra=["--main-quick-timeout", "0.2"]))
        self.assertEqual(first.returncode, 3, first.stdout + first.stderr)
        state = sim.read_state()
        self.assertEqual(state["phase"], "main_push_quick")
        bound_id = state["tagging"]["main_push"]["run_id"]
        self.assertIsNotNone(bound_id)
        self.assertFalse(state["tagging"]["main_push"]["verified"])
        self.assertIsNone(sim.origin_ref(f"refs/tags/{sim.tag}^{{commit}}"))
        self.assertEqual(len(self.git_pushes(sim)), 1)

        def complete_existing(state):
            runs = [run for run in state["ci_runs"] if run.get("auto_main_push")]
            self.assertEqual(len(runs), 1)
            runs[0]["created_epoch"] = time.time() - 10
            runs[0]["auto_complete_after"] = 0
            runs[0]["auto_conclusion"] = "success"

        sim.update_gh_state(complete_existing)
        second = sim.run(sim.args(execute=True))
        self.assertEqual(second.returncode, 0, second.stdout + second.stderr)
        state = sim.read_state()
        self.assertEqual(state["status"], "draft_ready")
        self.assertTrue(state["tagging"]["main_push"]["verified"])
        self.assertEqual(state["tagging"]["main_push"]["run_id"], bound_id)
        self.assertEqual(
            len([run for run in sim.read_gh_state()["ci_runs"] if run.get("auto_main_push")]),
            1,
            "续等只能复用已绑定的 run，不得重复推送/新建快检",
        )
        pushes = self.git_pushes(sim)
        self.assertEqual(len(pushes), 2)
        self.assertEqual(
            len([p for p in pushes if f"{sim.target_sha}:refs/heads/main" in p["argv"]]),
            1,
            "断点恢复不得重复快进 main",
        )
        self.assertTrue(any(f"refs/tags/{sim.tag}" in p["argv"] for p in pushes))

    def test_main_push_quick_failure_missing_job_and_wrong_repo_block_tag(self):
        # 1) 本次 push 快检失败：即使存在同 SHA/main 的历史成功快检也不得放行。
        sim = self.make_sim()
        sim.seed_strict_ci_success()
        self._seed_historical_push_success(sim, 800)
        sim.update_gh_state(lambda state: state.update({"main_auto_conclusion": "failure"}))
        proc = sim.run(sim.args(execute=True))
        self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
        self.assertIn("快检运行", proc.stderr)
        self.assertIn("未成功", proc.stderr)
        state = sim.read_state()
        self.assertEqual(state["status"], "failed")
        self.assertEqual(state["phase"], "main_push_quick")
        self.assertFalse(state["tagging"]["main_push"]["verified"])
        self.assertIsNone(sim.git_log_or_ref(f"refs/tags/{sim.tag}"))
        pushes = self.git_pushes(sim)
        self.assertEqual(len(pushes), 1)
        self.assertEqual(len([p for p in pushes if "refs/tags/" in " ".join(p["argv"])]), 0)
        self.assertTrue(sim.notice_path().is_file())

        # 2) run 成功但缺少 Quick checks (dev) job：不得创建/推送标签。
        sim2 = self.make_sim()
        sim2.seed_strict_ci_success()
        sim2.update_gh_state(lambda state: state.update({"main_quick_job_mode": "missing"}))
        proc2 = sim2.run(sim2.args(execute=True))
        self.assertEqual(proc2.returncode, 1, proc2.stdout + proc2.stderr)
        self.assertIn("Quick checks (dev)", proc2.stderr)
        self.assertIsNone(sim2.git_log_or_ref(f"refs/tags/{sim2.tag}"))
        self.assertEqual(len(self.git_pushes(sim2)), 1)

        # 3) 非同一仓库的 main push 快检：不引用、超时拒绝。
        sim3 = self.make_sim()
        sim3.seed_strict_ci_success()
        sim3.update_gh_state(lambda state: state.update({"main_head_repo": "other/fullfold"}))
        proc3 = sim3.run(sim3.args(execute=True, extra=["--main-quick-timeout", "0.2"]))
        self.assertEqual(proc3.returncode, 3, proc3.stdout + proc3.stderr)
        state3 = sim3.read_state()
        self.assertEqual(state3["status"], "waiting")
        self.assertEqual(state3["phase"], "main_push_quick")
        self.assertIsNone(state3["tagging"]["main_push"]["run_id"])
        self.assertIsNone(sim3.git_log_or_ref(f"refs/tags/{sim3.tag}"))
        self.assertEqual(len(self.git_pushes(sim3)), 1)

    def test_remote_main_already_target_skips_push_and_quick_check(self):
        sim = self.make_sim()
        sim.seed_strict_ci_success()
        sim.update_gh_state(lambda state: state.update({"auto_main_push_run": False}))
        sim._git(["push", "-q", "origin", f"{sim.target_sha}:refs/heads/main"])
        proc = sim.run(sim.args(execute=True))
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        state = sim.read_state()
        self.assertEqual(state["status"], "draft_ready")
        self.assertFalse(state["tagging"]["main_pushed"])
        self.assertFalse(state["tagging"]["main_push"]["attempted"])
        self.assertFalse(state["tagging"]["main_push"]["verified"])
        self.assertIn("远端主线已是目标提交，无需快进；无本次 main push 快检等待", proc.stdout)
        self.assertIn("创建标签前复查", proc.stdout)
        pushes = self.git_pushes(sim)
        self.assertEqual(len(pushes), 1, "远端主线已是目标时只推送标签，不重复推送 main")
        self.assertFalse(any("refs/heads/main" in " ".join(p["argv"]) for p in pushes))
        self.assertTrue(any(f"refs/tags/{sim.tag}" in p["argv"] for p in pushes))
        self.assertEqual(sim.git_log_or_ref(f"refs/tags/{sim.tag}"), sim.target_sha)

    def test_concurrent_main_tag_or_strict_ci_change_blocks_tag_creation(self):
        # 1) 快检完成后并发把 main 推到别的提交：复查主线失败，不创建标签。
        sim = self.make_sim()
        sim.seed_strict_ci_success()
        other_sha = self._make_other_commit(sim)
        sim.update_gh_state(
            lambda state: state.update({"concurrent_main_after_quick_sha": other_sha})
        )
        proc = sim.run(sim.args(execute=True))
        self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
        self.assertIn("主线在创建标签前发生并发变化", proc.stderr)
        self.assertIsNone(sim.git_log_or_ref(f"refs/tags/{sim.tag}"))
        self.assertEqual(len(self.git_pushes(sim)), 1)
        self.assertEqual(sim.read_state()["status"], "failed")
        self.assertEqual(sim.read_state()["phase"], "tag")

        # 2) 快检完成后并发出现同名但不同 SHA 的标签：复查标签失败，不覆盖不推送。
        sim2 = self.make_sim()
        sim2.seed_strict_ci_success()
        sim2.update_gh_state(
            lambda state: state.update(
                {"concurrent_tag_after_quick": {"tag": sim2.tag, "sha": sim2.base_sha}}
            )
        )
        proc2 = sim2.run(sim2.args(execute=True))
        self.assertEqual(proc2.returncode, 1, proc2.stdout + proc2.stderr)
        self.assertIn("拒绝覆盖已有标签", proc2.stderr)
        remote_tag = subprocess.run(
            ["git", "--git-dir", str(sim2.origin), "rev-parse", f"refs/tags/{sim2.tag}^{{commit}}"],
            capture_output=True,
            text=True,
            check=True,
        ).stdout.strip()
        self.assertEqual(remote_tag, sim2.base_sha)
        self.assertEqual(len(self.git_pushes(sim2)), 1)

        # 3) 快检完成后同一 SHA 出现较新失败严格 CI 记录：复查严格证据失败，不创建标签。
        sim3 = self.make_sim()
        sim3.seed_strict_ci_success()
        sim3.update_gh_state(
            lambda state: state.update({"concurrent_ci_failure_after_quick": True})
        )
        proc3 = sim3.run(sim3.args(execute=True))
        self.assertEqual(proc3.returncode, 1, proc3.stdout + proc3.stderr)
        self.assertIn("创建标签前复查同 SHA 完整严格 CI 未通过", proc3.stderr)
        self.assertIsNone(sim3.git_log_or_ref(f"refs/tags/{sim3.tag}"))
        self.assertEqual(len(self.git_pushes(sim3)), 1)
        self.assertEqual(sim3.read_state()["phase"], "tag")

    # ------------------------------------------------------------ 结构化 gate 与触发边界

    def test_gate_api_error_and_check_failure_never_trigger_ci(self):
        # 1) gate 查询 API 异常：即使已有完整成功证据也不得误触发；API 恢复后复用既有证据。
        sim = self.make_sim()
        sim.seed_strict_ci_success()
        sim.set_control(fail_ci_runs_api=True)
        first = sim.run(sim.args(execute=True))
        self.assertEqual(first.returncode, 1, first.stdout + first.stderr)
        state = sim.read_state()
        self.assertEqual(state["status"], "failed")
        self.assertEqual(state["phase"], "ci")
        self.assertFalse(state["ci"]["trigger_attempted"])
        self.assertEqual(state["ci"]["last_gate_status"], "api_error")
        self.assertEqual(
            [e for e in sim.log_entries() if e.get("argv", [])[:3] == ["workflow", "run", "ci.yml"]],
            [],
        )
        notice = sim.notice_path().read_text(encoding="utf-8")
        self.assertIn("接口异常", notice)
        self.assertIn("不触发 CI", notice)

        sim.set_control(fail_ci_runs_api=False)
        second = sim.run(sim.args(execute=True))
        self.assertEqual(second.returncode, 0, second.stdout + second.stderr)
        state = sim.read_state()
        self.assertEqual(state["status"], "draft_ready")
        self.assertTrue(state["ci"]["verified"])
        self.assertFalse(state["ci"]["trigger_attempted"])
        self.assertEqual(
            [e for e in sim.log_entries() if e.get("argv", [])[:3] == ["workflow", "run", "ci.yml"]],
            [],
        )

        # 2) jobs API 异常同样归为 api_error，不触发。
        sim2 = self.make_sim()
        sim2.seed_strict_ci_success()
        sim2.set_control(fail_ci_jobs_api_for=7100)
        proc2 = sim2.run(sim2.args(execute=True))
        self.assertEqual(proc2.returncode, 1, proc2.stdout + proc2.stderr)
        state2 = sim2.read_state()
        self.assertEqual(state2["status"], "failed")
        self.assertEqual(state2["phase"], "ci")
        self.assertFalse(state2["ci"]["trigger_attempted"])
        self.assertEqual(state2["ci"]["last_gate_status"], "api_error")
        self.assertEqual(
            [e for e in sim2.log_entries() if e.get("argv", [])[:3] == ["workflow", "run", "ci.yml"]],
            [],
        )

        # 3) 明确检查失败（较新失败覆盖旧成功）：不自动触发。
        sim3 = self.make_sim()
        sim3.seed_strict_ci_success()

        def seed_failed(state):
            state["ci_runs"].append(
                {
                    "id": 7200,
                    "head_sha": sim3.target_sha,
                    "head_branch": "release-candidate",
                    "ref": "refs/heads/release-candidate",
                    "event": "workflow_dispatch",
                    "path": ".github/workflows/ci.yml",
                    "status": "completed",
                    "conclusion": "failure",
                    "created_at": "2026-12-02T00:00:00Z",
                    "created_epoch": time.time() - 10,
                    "auto_complete_after": 0,
                    "html_url": "https://example.invalid/actions/runs/7200",
                }
            )
            state["jobs_by_run"]["7200"] = [
                {"name": name, "status": "completed", "conclusion": "failure"}
                for name in [
                    "Full gates (check.py --full, CI-safe matrix)",
                    "Rust (ubuntu-22.04)",
                    "Rust (windows-2022)",
                    "Rust (macos-15-intel)",
                    "Real GUI Matrix Gate (Windows, strict, manual)",
                ]
            ]

        sim3.update_gh_state(seed_failed)
        proc3 = sim3.run(sim3.args(execute=True))
        self.assertEqual(proc3.returncode, 1, proc3.stdout + proc3.stderr)
        state3 = sim3.read_state()
        self.assertEqual(state3["status"], "failed")
        self.assertEqual(state3["phase"], "ci")
        self.assertFalse(state3["ci"]["trigger_attempted"])
        self.assertEqual(state3["ci"]["last_gate_status"], "failed")
        self.assertEqual(
            [e for e in sim3.log_entries() if e.get("argv", [])[:3] == ["workflow", "run", "ci.yml"]],
            [],
        )

    def test_existing_main_quick_running_waits_without_triggering_ci(self):
        sim = self.make_sim()
        sim.seed_strict_ci_success()
        sim.update_gh_state(lambda state: state.update({"auto_main_push_run": False}))
        sim._git(["push", "-q", "origin", f"{sim.target_sha}:refs/heads/main"])

        def seed_quick(state):
            state["ci_runs"].append(
                {
                    "id": 7300,
                    "head_sha": sim.target_sha,
                    "head_branch": "main",
                    "ref": "refs/heads/main",
                    "event": "push",
                    "path": ".github/workflows/ci.yml",
                    "status": "in_progress",
                    "conclusion": None,
                    "created_at": "2026-12-02T00:00:00Z",
                    "created_epoch": time.time() + 3600,
                    "auto_complete_after": 0,
                    "html_url": "https://example.invalid/actions/runs/7300",
                    "repository": {"full_name": "alice/fullfold"},
                    "head_repository": {"full_name": "alice/fullfold"},
                }
            )
            state["jobs_by_run"]["7300"] = [
                {"name": "Quick checks (dev)", "status": "in_progress", "conclusion": None}
            ] + [
                {"name": name, "status": "completed", "conclusion": "skipped"}
                for name in [
                    "Full gates (check.py --full, CI-safe matrix)",
                    "Rust (ubuntu-22.04)",
                    "Rust (windows-2022)",
                    "Rust (macos-15-intel)",
                    "Real GUI Matrix Gate (Windows, strict, manual)",
                ]
            ]

        sim.update_gh_state(seed_quick)
        first = sim.run(
            sim.args(
                execute=True,
                extra=["--ci-timeout", "0.2", "--poll-interval", "0.05"],
            )
        )
        self.assertEqual(first.returncode, 3, first.stdout + first.stderr)
        state = sim.read_state()
        self.assertEqual(state["status"], "waiting")
        self.assertEqual(state["phase"], "ci")
        self.assertFalse(state["ci"]["trigger_attempted"])
        self.assertEqual(state["ci"]["waited_run_id"], 7300)
        self.assertEqual(state["ci"]["last_gate_status"], "running")
        self.assertIn("超时", sim.notice_path().read_text(encoding="utf-8"))
        self.assertEqual(
            [e for e in sim.log_entries() if e.get("argv", [])[:3] == ["workflow", "run", "ci.yml"]],
            [],
        )

        def complete_quick(state):
            run = next(item for item in state["ci_runs"] if item.get("id") == 7300)
            run["status"] = "completed"
            run["conclusion"] = "success"
            state["jobs_by_run"]["7300"] = [
                {"name": "Quick checks (dev)", "status": "completed", "conclusion": "success"}
            ] + [
                {"name": name, "status": "completed", "conclusion": "skipped"}
                for name in [
                    "Full gates (check.py --full, CI-safe matrix)",
                    "Rust (ubuntu-22.04)",
                    "Rust (windows-2022)",
                    "Rust (macos-15-intel)",
                    "Real GUI Matrix Gate (Windows, strict, manual)",
                ]
            ]

        sim.update_gh_state(complete_quick)
        second = sim.run(sim.args(execute=True))
        self.assertEqual(second.returncode, 0, second.stdout + second.stderr)
        state = sim.read_state()
        self.assertEqual(state["status"], "draft_ready")
        self.assertTrue(state["ci"]["verified"])
        self.assertFalse(state["ci"]["trigger_attempted"])
        self.assertEqual(state["ci"]["last_gate_status"], "ok")
        self.assertEqual(
            [e for e in sim.log_entries() if e.get("argv", [])[:3] == ["workflow", "run", "ci.yml"]],
            [],
        )

    def test_triggered_ci_wait_timeout_resume_without_retrigger(self):
        sim = self.make_sim()
        sim.update_gh_state(lambda state: state.update({"ci_auto_complete_after": 999}))
        first = sim.run(
            sim.args(
                execute=True,
                extra=["--ci-timeout", "0.2", "--poll-interval", "0.05"],
            )
        )
        self.assertEqual(first.returncode, 3, first.stdout + first.stderr)
        state = sim.read_state()
        self.assertEqual(state["status"], "waiting")
        self.assertEqual(state["phase"], "ci")
        self.assertTrue(state["ci"]["trigger_attempted"])
        self.assertEqual(state["ci"]["trigger_run_id"], 900)
        self.assertIn("超时", sim.notice_path().read_text(encoding="utf-8"))
        triggers_first = [
            e for e in sim.log_entries() if e.get("argv", [])[:3] == ["workflow", "run", "ci.yml"]
        ]
        self.assertEqual(len(triggers_first), 1, "仅在确认 missing 时触发一次")

        def complete_run(state):
            run = next(item for item in state["ci_runs"] if item.get("id") == 900)
            run["created_epoch"] = time.time() - 10
            run["auto_complete_after"] = 0
            run["auto_conclusion"] = "success"

        sim.update_gh_state(complete_run)
        second = sim.run(sim.args(execute=True))
        self.assertEqual(second.returncode, 0, second.stdout + second.stderr)
        state = sim.read_state()
        self.assertEqual(state["status"], "draft_ready")
        self.assertTrue(state["ci"]["verified"])
        self.assertEqual(state["ci"]["trigger_run_id"], 900)
        self.assertEqual(state["ci"]["trigger_attempted"], True)
        triggers_all = [
            e for e in sim.log_entries() if e.get("argv", [])[:3] == ["workflow", "run", "ci.yml"]
        ]
        self.assertEqual(len(triggers_all), 1, "超时重入不得重复触发 ci.yml")

    # ------------------------------------------------------------ 复核 #17 六项回归

    def test_simulation_env_isolates_github_actions_and_auth_vars(self):
        polluted = {
            "GITHUB_ACTIONS": "true",
            "CI": "true",
            "GITHUB_REPOSITORY": "Lzjin426/fullfold",
            "GITHUB_EVENT_NAME": "push",
            "GITHUB_EVENT_PATH": "/tmp/nonexistent-event.json",
            "GITHUB_SHA": "0" * 40,
            "GH_TOKEN": "secret-gh-token",
            "GITHUB_TOKEN": "secret-github-token",
            "GH_HOST": "evil.example",
        }
        with mock.patch.dict(os.environ, polluted, clear=False):
            sim = self.make_sim()
            env = sim._env()
            for key in (
                "GITHUB_ACTIONS",
                "CI",
                "GITHUB_EVENT_NAME",
                "GITHUB_EVENT_PATH",
                "GITHUB_SHA",
                "GH_TOKEN",
                "GITHUB_TOKEN",
                "GH_HOST",
            ):
                self.assertNotIn(key, env)
            self.assertEqual(env["GITHUB_REPOSITORY"], "alice/fullfold")
            self.assertNotIn("Lzjin426/fullfold", json.dumps(env))
            git_env = sim._git_env()
            for key in ("GITHUB_ACTIONS", "CI", "GITHUB_REPOSITORY", "GH_TOKEN", "GITHUB_TOKEN"):
                self.assertNotIn(key, git_env)

    def test_parallel_barrier_rejects_serial_execution(self):
        sim = self.make_sim()
        barrier = sim.base / "serial-barrier"
        env = sim._env(
            {
                "FAKE_PARALLEL_BARRIER_DIR": str(barrier),
                "FAKE_BARRIER_TIMEOUT": "0.25",
            }
        )
        proc = subprocess.run(
            [
                sys.executable,
                str(sim.mac_repo / "scripts" / "package_release.sh"),
                sim.tag,
                "--only-app",
                "--profile",
                "dist",
                "--target",
                "aarch64-apple-darwin",
            ],
            cwd=str(sim.mac_repo),
            env=env,
            capture_output=True,
            text=True,
            timeout=10,
        )
        self.assertNotEqual(proc.returncode, 0)
        self.assertIn("parallel barrier timeout", proc.stderr)
        self.assertTrue((barrier / "mac_started").is_file())
        self.assertFalse((barrier / "cloud_release_query").is_file())

    def test_resume_after_main_advances_with_existing_same_sha_tag_and_draft(self):
        sim = self.make_sim()
        first = sim.run(sim.args(execute=True))
        self.assertEqual(first.returncode, 0, first.stdout + first.stderr)
        self.assertEqual(sim.read_state()["status"], "draft_ready")
        self.assertEqual(sim.git_log_or_ref(f"refs/tags/{sim.tag}"), sim.target_sha)
        releases = sim.read_gh_state()["releases"]
        self.assertTrue(releases[sim.tag]["isDraft"])

        other = sim.base / "post-release-main"
        sim._git(["clone", "-q", "--branch", "main", str(sim.origin), str(other)], cwd=sim.base)
        sim._git(["config", "user.name", "alice"], cwd=other)
        sim._git(["config", "user.email", "alice@example.com"], cwd=other)
        (other / "later.txt").write_text("post release commit\n", encoding="utf-8")
        sim._git(["add", "later.txt"], cwd=other)
        sim._git(["commit", "-q", "-m", "post release"], cwd=other)
        sim._git(["push", "-q", "origin", "main"], cwd=other)
        advanced_main = subprocess.run(
            ["git", "--git-dir", str(sim.origin), "rev-parse", "refs/heads/main"],
            capture_output=True, text=True, check=True,
        ).stdout.strip()
        self.assertNotEqual(advanced_main, sim.target_sha)

        pushes_before = len(self.git_pushes(sim))
        log_before = len(sim.log_entries())
        second = sim.run(sim.args(execute=True, publish=True))
        self.assertEqual(second.returncode, 0, second.stdout + "\n---\n" + second.stderr)
        state = sim.read_state()
        self.assertEqual(state["status"], "complete")
        self.assertTrue(state["tagging"]["resumed_existing"])
        main_after = subprocess.run(
            ["git", "--git-dir", str(sim.origin), "rev-parse", "refs/heads/main"],
            capture_output=True, text=True, check=True,
        ).stdout.strip()
        self.assertEqual(main_after, advanced_main, "不得把已前进主线倒退推回旧候选")
        self.assertEqual(len(self.git_pushes(sim)), pushes_before, "恢复发布不得再推送 main/tag")
        self.assertEqual(sim.git_log_or_ref(f"refs/tags/{sim.tag}"), sim.target_sha)
        self.assertFalse(sim.read_gh_state()["releases"][sim.tag]["isDraft"])
        new_log = sim.log_entries()[log_before:]
        self.assertFalse(
            any(
                e.get("argv", [])[:2] == ["release", "create"] for e in new_log
            )
        )
        self.assertEqual(
            len([
                e for e in new_log
                if e.get("argv", [])[:3] == ["release", "edit", sim.tag]
                and "--draft=false" in e["argv"]
            ]),
            1,
        )

    def test_existing_same_sha_tag_rejects_higher_release_regression(self):
        sim = self.make_sim()
        first = sim.run(sim.args(execute=True))
        self.assertEqual(first.returncode, 0, first.stdout + first.stderr)
        sim._git(["tag", "v1.3.0", sim.target_sha])
        sim._git(["push", "-q", "origin", "refs/tags/v1.3.0"])
        log_before = len(sim.log_entries())
        second = sim.run(sim.args(execute=True, publish=True))
        self.assertEqual(second.returncode, 1, second.stdout + second.stderr)
        self.assertIn("不是顺序新标签", second.stderr)
        self.assertEqual(sim.read_state()["status"], "failed")
        self.assertTrue(sim.read_gh_state()["releases"][sim.tag]["isDraft"])
        new_log = sim.log_entries()[log_before:]
        self.assertFalse(
            any(
                e.get("argv", [])[:3] == ["release", "edit", sim.tag]
                and "--draft=false" in e["argv"]
                for e in new_log
            )
        )
        self.assertFalse(any(e.get("event") == "npx" for e in new_log))

    def test_wrong_head_dirty_or_untracked_tree_blocks_before_real_writes(self):
        # 1) HEAD 不等于目标 SHA（即使显式 --commit 指向目标）。
        sim = self.make_sim()
        (sim.repo / "wip.txt").write_text("unapproved\n", encoding="utf-8")
        sim._git(["add", "wip.txt"])
        sim._git(["commit", "-q", "-m", "unapproved wip"])
        proc = sim.run(sim.args(execute=True, extra=["--commit", sim.target_sha]))
        self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
        self.assertIn("HEAD", proc.stderr)
        self.assertIn("不一致", proc.stderr)
        self.assertEqual(sim.log_entries(), [])
        self.assertEqual(self.git_pushes(sim), [])
        self.assertIsNone(sim.git_log_or_ref(f"refs/tags/{sim.tag}"))
        self.assertEqual(sim.read_state()["phase"], "preflight")

        # 2) 已跟踪文件脏。
        sim2 = self.make_sim()
        website = sim2.repo / "website" / "index.html"
        website.write_text(website.read_text(encoding="utf-8") + "<!-- dirty -->\n", encoding="utf-8")
        proc2 = sim2.run(sim2.args(execute=True))
        self.assertEqual(proc2.returncode, 1, proc2.stdout + proc2.stderr)
        self.assertIn("不干净", proc2.stderr)
        self.assertEqual(sim2.log_entries(), [])

        # 3) 未跟踪额外文件。
        sim3 = self.make_sim()
        (sim3.repo / "website" / "unapproved-extra.html").write_text("extra\n", encoding="utf-8")
        proc3 = sim3.run(sim3.args(execute=True))
        self.assertEqual(proc3.returncode, 1, proc3.stdout + proc3.stderr)
        self.assertIn("不干净", proc3.stderr)
        self.assertIn("unapproved-extra.html", proc3.stderr)
        self.assertEqual(sim3.log_entries(), [])

    def test_resume_drift_after_draft_blocks_publish_and_deploy(self):
        sim = self.make_sim()
        first = sim.run(sim.args(execute=True))
        self.assertEqual(first.returncode, 0, first.stdout + first.stderr)
        self.assertEqual(sim.read_state()["status"], "draft_ready")
        (sim.repo / "website" / "index.html").write_text(
            "<html><body>UNAPPROVED WIP WEBSITE</body></html>\n", encoding="utf-8"
        )
        sim._git(["add", "website/index.html"])
        sim._git(["commit", "-q", "-m", "unapproved website"])
        log_before = len(sim.log_entries())
        publish = sim.run(
            sim.args(execute=True, publish=True, extra=["--commit", sim.target_sha])
        )
        self.assertEqual(publish.returncode, 1, publish.stdout + publish.stderr)
        self.assertIn("HEAD", publish.stderr)
        self.assertEqual(sim.read_state()["status"], "failed")
        self.assertTrue(sim.read_gh_state()["releases"][sim.tag]["isDraft"])
        new_log = sim.log_entries()[log_before:]
        self.assertFalse(
            any(
                e.get("argv", [])[:3] == ["release", "edit", sim.tag]
                and "--draft=false" in e["argv"]
                for e in new_log
            )
        )
        self.assertFalse(any(e.get("event") == "npx" for e in new_log))
        self.assertFalse(any(e.get("event") == "online_verify" for e in new_log))

        # 恢复 HEAD 后但工作区脏，同样在公开/部署前拒绝。
        sim._git(["reset", "--hard", sim.target_sha])
        website = sim.repo / "website" / "index.html"
        website.write_text(website.read_text(encoding="utf-8") + "<!-- dirty -->\n", encoding="utf-8")
        log_before2 = len(sim.log_entries())
        publish2 = sim.run(sim.args(execute=True, publish=True))
        self.assertEqual(publish2.returncode, 1, publish2.stdout + publish2.stderr)
        self.assertIn("不干净", publish2.stderr)
        new_log2 = sim.log_entries()[log_before2:]
        self.assertFalse(
            any(
                e.get("argv", [])[:3] == ["release", "edit", sim.tag]
                and "--draft=false" in e["argv"]
                for e in new_log2
            )
        )
        self.assertFalse(any(e.get("event") == "npx" for e in new_log2))

    def test_website_deploy_exports_only_candidate_tracked_files(self):
        sim = self.make_sim()
        exclude = sim.repo / ".git" / "info" / "exclude"
        exclude.write_text(
            exclude.read_text(encoding="utf-8") + "website/ignored-extra.html\n",
            encoding="utf-8",
        )
        ignored = sim.repo / "website" / "ignored-extra.html"
        ignored.write_text("<html>IGNORED EXTRA</html>\n", encoding="utf-8")
        proc = sim.run(sim.args(execute=True, publish=True))
        self.assertEqual(proc.returncode, 0, proc.stdout + "\n---\n" + proc.stderr)
        log = sim.log_entries()
        deploy_contents = [e for e in log if e.get("event") == "website_deploy_contents"]
        self.assertEqual(len(deploy_contents), 1)
        self.assertEqual(deploy_contents[0]["files"], ["index.html"])
        deployed_state = json.loads(sim.website_state_path.read_text(encoding="utf-8"))
        self.assertNotIn("IGNORED EXTRA", deployed_state.get("index_html", ""))
        self.assertTrue((sim.repo / "website" / "ignored-extra.html").is_file())
        self.assertFalse(Path(deploy_contents[0]["dir"]).exists(), "部署隔离目录应已清理")

    def test_stale_website_bounded_recheck_redeploys_on_resume(self):
        sim = self.make_sim()
        sim.website_server.required_deployments = 2
        first = sim.run(
            sim.args(
                execute=True,
                publish=True,
                extra=["--website-confirm-timeout", "0.25", "--poll-interval", "0.05"],
            )
        )
        self.assertEqual(first.returncode, 3, first.stdout + first.stderr)
        state = sim.read_state()
        self.assertEqual(state["status"], "waiting")
        self.assertEqual(state["phase"], "website")
        self.assertTrue(state["publish"]["released"])
        self.assertTrue(state["website"]["deployed"])
        self.assertFalse(state["website"]["confirmed"])
        self.assertFalse(state["online_verify"]["passed"])
        self.assertNotEqual(state["status"], "complete")
        log_first = sim.log_entries()
        self.assertEqual(len([e for e in log_first if e.get("event") == "npx"]), 1)
        self.assertEqual(
            len([
                e for e in log_first
                if e.get("argv", [])[:3] == ["release", "edit", sim.tag]
                and "--draft=false" in e["argv"]
            ]),
            1,
        )
        self.assertEqual([e for e in log_first if e.get("event") == "online_verify"], [])
        self.assertGreaterEqual(sim.website_server.gets, 2, "应对仍为旧版的线上官网有限复查")
        self.assertIn("未确认切换", first.stderr + first.stdout)

        second = sim.run(
            sim.args(
                execute=True,
                publish=True,
                extra=["--website-confirm-timeout", "0.5", "--poll-interval", "0.05"],
            )
        )
        self.assertEqual(second.returncode, 0, second.stdout + "\n---\n" + second.stderr)
        state = sim.read_state()
        self.assertEqual(state["status"], "complete")
        self.assertTrue(state["website"]["deployed"])
        self.assertTrue(state["website"]["confirmed"])
        self.assertTrue(state["online_verify"]["passed"])
        log_all = sim.log_entries()
        self.assertEqual(len([e for e in log_all if e.get("event") == "npx"]), 2)
        self.assertEqual(len(sim.latest_server.puts), 1)
        self.assertEqual(
            len([
                e for e in log_all
                if e.get("argv", [])[:2] == ["release", "create"]
            ]),
            1,
        )
        self.assertEqual(
            len([
                e for e in log_all
                if e.get("argv", [])[:3] == ["release", "edit", sim.tag]
                and "--draft=false" in e["argv"]
            ]),
            1,
            "续跑修复官网不得重复公开 Release",
        )

    def test_latest_api_failure_does_not_redeploy_website_or_republish(self):
        sim = self.make_sim()
        sim.set_control(fail_release_api=True)
        first = sim.run(sim.args(execute=True, publish=True))
        self.assertEqual(first.returncode, 1, first.stdout + first.stderr)
        state = sim.read_state()
        self.assertEqual(state["status"], "failed")
        self.assertEqual(state["phase"], "latest")
        self.assertTrue(state["publish"]["released"])
        self.assertTrue(state["website"]["confirmed"])
        self.assertFalse(state["online_verify"]["passed"])
        log_first = sim.log_entries()
        self.assertEqual(len([e for e in log_first if e.get("event") == "npx"]), 1)

        sim.set_control(fail_release_api=False)
        second = sim.run(sim.args(execute=True, publish=True))
        self.assertEqual(second.returncode, 0, second.stdout + "\n---\n" + second.stderr)
        state = sim.read_state()
        self.assertEqual(state["status"], "complete")
        self.assertTrue(state["online_verify"]["passed"])
        log_all = sim.log_entries()
        self.assertEqual(
            len([e for e in log_all if e.get("event") == "npx"]),
            1,
            "更新接口失败属于缓存/API问题，不得无端重复部署官网",
        )
        self.assertEqual(len(sim.latest_server.puts), 1)
        self.assertEqual(
            len([
                e for e in log_all
                if e.get("argv", [])[:3] == ["release", "edit", sim.tag]
                and "--draft=false" in e["argv"]
            ]),
            1,
            "续跑不得重复公开",
        )

    def _manual_release_dispatch(self, sim: Simulation) -> subprocess.CompletedProcess:
        return subprocess.run(
            [
                "gh",
                "workflow",
                "run",
                "release.yml",
                "--ref",
                sim.tag,
                "-f",
                f"tag={sim.tag}",
            ],
            cwd=str(sim.repo),
            env=sim._env(),
            capture_output=True,
            text=True,
        )

    def test_failed_or_cancelled_release_run_resumes_newer_packaging_run(self):
        for bad_conclusion in ("failure", "cancelled"):
            with self.subTest(conclusion=bad_conclusion):
                sim = self.make_sim()
                sim.update_gh_state(
                    lambda state, bad=bad_conclusion: state.update(
                        {"release_auto_conclusion": bad}
                    )
                )
                first = sim.run(sim.args(execute=True))
                self.assertEqual(first.returncode, 1, first.stdout + first.stderr)
                state = sim.read_state()
                self.assertEqual(state["status"], "failed")
                self.assertEqual(state["phase"], "build_cloud")
                old_run = state["release_run"]["run_id"]
                self.assertIsInstance(old_run, int)
                self.assertEqual(
                    [e for e in sim.log_entries() if e.get("argv", [])[:2] == ["run", "download"]],
                    [],
                )

                sim.update_gh_state(lambda state: state.update({"release_auto_conclusion": "success"}))
                dispatched = self._manual_release_dispatch(sim)
                self.assertEqual(dispatched.returncode, 0, dispatched.stderr)
                time.sleep(0.4)
                new_run = max(
                    run["id"] for run in sim.read_gh_state()["release_runs"]
                )
                self.assertNotEqual(new_run, old_run)
                log_before = len(sim.log_entries())
                second = sim.run(sim.args(execute=True))
                self.assertEqual(second.returncode, 0, second.stdout + "\n---\n" + second.stderr)
                state = sim.read_state()
                self.assertEqual(state["status"], "draft_ready")
                self.assertEqual(state["release_run"]["run_id"], new_run)
                self.assertEqual(state["release_run"]["conclusion"], "success")
                new_log = sim.log_entries()[log_before:]
                self.assertFalse(
                    any(
                        e.get("argv", [])[:3] == ["workflow", "run", "release.yml"]
                        for e in new_log
                    ),
                    "已有更新的打包运行可用时不得再次触发 release.yml",
                )
                downloads = [e for e in new_log if e.get("argv", [])[:2] == ["run", "download"]]
                self.assertEqual(len(downloads), 2)
                for entry in downloads:
                    argv = entry["argv"]
                    self.assertIn(str(new_run), argv)
                    self.assertNotIn(str(old_run), argv)

    def test_failed_bound_run_ignores_newer_verify_only_or_incomplete_runs(self):
        sim = self.make_sim(preexisting_tag_same_sha=True, extension=True)
        sim.seed_strict_ci_success()
        sim.update_gh_state(
            lambda state: state.update({"release_auto_conclusion": "failure"})
        )
        first = sim.run(sim.args(execute=True))
        self.assertEqual(first.returncode, 1, first.stdout + first.stderr)
        old_run = sim.read_state()["release_run"]["run_id"]

        release_run_fixture(
            sim, 880 + (old_run % 100),
            created_at="2030-01-01T00:00:00Z",
            event="workflow_dispatch",
            jobs=verify_only_jobs(),
        )
        release_run_fixture(
            sim, 881 + (old_run % 100),
            created_at="2030-01-01T01:00:00Z",
            event="workflow_dispatch",
            jobs=[{"name": "Resolve release tag", "status": "completed", "conclusion": "success"}],
        )
        log_before = len(sim.log_entries())
        second = sim.run(sim.args(execute=True))
        self.assertEqual(second.returncode, 1, second.stdout + second.stderr)
        self.assertIn("未成功", second.stderr)
        self.assertEqual(sim.read_state()["release_run"]["run_id"], old_run)
        new_log = sim.log_entries()[log_before:]
        self.assertFalse(
            any(e.get("argv", [])[:3] == ["workflow", "run", "release.yml"] for e in new_log)
        )
        self.assertFalse(any(e.get("argv", [])[:2] == ["run", "download"] for e in new_log))

    def test_release_run_selection_excludes_only_verified_verify_only_and_wrong_source(self):
        sim = self.make_sim(preexisting_tag_same_sha=True, extension=True)
        sim.seed_strict_ci_success()
        state = sim.read_gh_state()
        state["auto_tag_push_run"] = False
        sim.write_gh_state(state)
        release_run_fixture(sim, 800, created_at="2026-12-01T00:00:00Z")
        release_run_fixture(
            sim, 801, created_at="2026-12-01T01:00:00Z", event="workflow_dispatch",
            jobs=verify_only_jobs(),
        )
        release_run_fixture(
            sim, 802, created_at="2026-12-01T02:00:00Z", event="workflow_dispatch",
            repo="evil/fullfold", head_repo="evil/fullfold",
        )
        release_run_fixture(
            sim, 803, created_at="2026-12-01T03:00:00Z", event="workflow_dispatch",
            head_branch="v9.9.9", ref="refs/tags/v9.9.9",
        )
        log_before = len(sim.log_entries())
        proc = sim.run(sim.args(execute=True))
        self.assertEqual(proc.returncode, 0, proc.stdout + "\n---\n" + proc.stderr)
        state = sim.read_state()
        self.assertEqual(state["status"], "draft_ready")
        self.assertEqual(state["release_run"]["run_id"], 800)
        new_log = sim.log_entries()[log_before:]
        self.assertFalse(
            any(e.get("argv", [])[:3] == ["workflow", "run", "release.yml"] for e in new_log)
        )
        downloads = [e for e in new_log if e.get("argv", [])[:2] == ["run", "download"]]
        self.assertEqual(len(downloads), 2)
        for entry in downloads:
            self.assertIn("800", entry["argv"])
            self.assertNotIn("801", entry["argv"])

    def test_incomplete_completed_success_run_blocks_older_success(self):
        cases = {
            "only_meta": [
                {"name": "Resolve release tag", "status": "completed", "conclusion": "success"},
            ],
            "verify_queued": [
                {"name": "Resolve release tag", "status": "completed", "conclusion": "success"},
                {"name": "Verify Published Release Online", "status": "queued", "conclusion": None},
                {"name": "Linux (x86_64)", "status": "completed", "conclusion": "skipped"},
                {"name": "Browser Extension (Chromium MV3)", "status": "completed", "conclusion": "skipped"},
            ],
            "verify_skipped": [
                {"name": "Resolve release tag", "status": "completed", "conclusion": "success"},
                {"name": "Verify Published Release Online", "status": "completed", "conclusion": "skipped"},
                {"name": "Linux (x86_64)", "status": "completed", "conclusion": "skipped"},
                {"name": "Browser Extension (Chromium MV3)", "status": "completed", "conclusion": "skipped"},
            ],
        }
        for label, jobs in cases.items():
            with self.subTest(case=label):
                sim = self.make_sim(preexisting_tag_same_sha=True, extension=True)
                sim.seed_strict_ci_success()
                sim.update_gh_state(lambda state: state.update({"auto_tag_push_run": False}))
                release_run_fixture(sim, 800, created_at="2026-12-01T00:00:00Z")
                release_run_fixture(
                    sim, 804, created_at="2026-12-02T00:00:00Z",
                    event="workflow_dispatch", jobs=jobs,
                )
                log_before = len(sim.log_entries())
                proc = sim.run(sim.args(execute=True))
                self.assertEqual(proc.returncode, 1, proc.stdout + "\n---\n" + proc.stderr)
                state = sim.read_state()
                self.assertEqual(state["status"], "failed")
                self.assertEqual(state["release_run"]["run_id"], 804)
                new_log = sim.log_entries()[log_before:]
                self.assertFalse(
                    any(e.get("argv", [])[:3] == ["workflow", "run", "release.yml"] for e in new_log)
                )
                self.assertFalse(
                    any(e.get("argv", [])[:2] == ["run", "download"] for e in new_log)
                )

    def test_newer_failed_or_cancelled_release_run_with_skipped_or_empty_jobs_blocks(self):
        for label, conclusion, jobs in (
            (
                "failed_linux_skipped",
                "failure",
                [
                    {"name": "Resolve release tag", "status": "completed", "conclusion": "success"},
                    {"name": "Hygiene & third-party licences", "status": "completed", "conclusion": "failure"},
                    {"name": "Linux (x86_64)", "status": "completed", "conclusion": "skipped"},
                    {"name": "Browser Extension (Chromium MV3)", "status": "completed", "conclusion": "skipped"},
                ],
            ),
            ("failed_empty_jobs", "failure", []),
            (
                "cancelled_linux_skipped",
                "cancelled",
                [
                    {"name": "Resolve release tag", "status": "completed", "conclusion": "success"},
                    {"name": "Linux (x86_64)", "status": "completed", "conclusion": "skipped"},
                    {"name": "Browser Extension (Chromium MV3)", "status": "completed", "conclusion": "skipped"},
                ],
            ),
        ):
            with self.subTest(case=label):
                sim = self.make_sim(preexisting_tag_same_sha=True, extension=True)
                sim.seed_strict_ci_success()
                sim.update_gh_state(lambda state: state.update({"auto_tag_push_run": False}))
                release_run_fixture(sim, 800, created_at="2026-12-01T00:00:00Z")
                release_run_fixture(
                    sim, 805, created_at="2026-12-02T00:00:00Z",
                    event="workflow_dispatch", conclusion=conclusion, jobs=jobs,
                )
                log_before = len(sim.log_entries())
                proc = sim.run(sim.args(execute=True))
                self.assertEqual(proc.returncode, 1, proc.stdout + "\n---\n" + proc.stderr)
                state = sim.read_state()
                self.assertEqual(state["status"], "failed")
                self.assertEqual(state["release_run"]["run_id"], 805)
                new_log = sim.log_entries()[log_before:]
                self.assertFalse(
                    any(e.get("argv", [])[:3] == ["workflow", "run", "release.yml"] for e in new_log)
                )
                self.assertFalse(
                    any(e.get("argv", [])[:2] == ["run", "download"] for e in new_log)
                )

    def test_bound_partial_or_draft_resume_rechecks_newer_failed_run(self):
        # 已下载部分云端产物：旧绑定运行是成功且 Linux 已落盘，新打包失败也必须阻断补取件/公开。
        sim = self.make_sim(preexisting_tag_same_sha=True, extension=True)
        sim.seed_strict_ci_success()
        sim.set_control(fail_run_download_artifact="release-extension")
        first = sim.run(sim.args(execute=True))
        self.assertEqual(first.returncode, 1, first.stdout + first.stderr)
        state = sim.read_state()
        old_run = state["release_run"]["run_id"]
        self.assertTrue(state["builds"]["linux"]["done"])
        self.assertEqual(state["builds"]["linux"]["run_id"], old_run)
        sim.set_control(fail_run_download_artifact=None)
        dispatched = self._manual_release_dispatch(sim)
        self.assertEqual(dispatched.returncode, 0, dispatched.stderr)
        time.sleep(0.2)
        new_run = max(run["id"] for run in sim.read_gh_state()["release_runs"])
        self.assertNotEqual(new_run, old_run)
        sim.update_gh_state(
            lambda gh: gh.setdefault("jobs_by_run", {}).update(
                {
                    str(new_run): [
                        {"name": "Resolve release tag", "status": "completed", "conclusion": "success"},
                        {"name": "Hygiene & third-party licences", "status": "completed", "conclusion": "failure"},
                        {"name": "Linux (x86_64)", "status": "completed", "conclusion": "skipped"},
                        {"name": "Browser Extension (Chromium MV3)", "status": "completed", "conclusion": "skipped"},
                    ]
                }
            )
        )
        runs = sim.read_gh_state()["release_runs"]
        for run in runs:
            if run["id"] == new_run:
                run["status"] = "completed"
                run["conclusion"] = "failure"
                run["auto_complete_after"] = 0
        sim.write_gh_state(sim.read_gh_state())
        log_before = len(sim.log_entries())
        second = sim.run(sim.args(execute=True))
        self.assertEqual(second.returncode, 1, second.stdout + second.stderr)
        self.assertIn("更新", second.stderr)
        self.assertEqual(sim.read_state()["release_run"]["run_id"], old_run)
        new_log = sim.log_entries()[log_before:]
        self.assertFalse(
            any(e.get("argv", [])[:2] == ["run", "download"] for e in new_log)
        )
        self.assertFalse(
            any(e.get("argv", [])[:3] == ["release", "create"] for e in new_log)
        )

        # 准备公开（draft_ready + --publish）：新失败运行阻断公开/部署。
        sim2 = self.make_sim(preexisting_tag_same_sha=True, extension=True)
        sim2.seed_strict_ci_success()
        first2 = sim2.run(sim2.args(execute=True))
        self.assertEqual(first2.returncode, 0, first2.stdout + first2.stderr)
        self.assertEqual(sim2.read_state()["status"], "draft_ready")
        old_run2 = sim2.read_state()["release_run"]["run_id"]
        old_created_epoch = next(
            run["created_epoch"]
            for run in sim2.read_gh_state()["release_runs"]
            if run["id"] == old_run2
        )
        newer_created_at = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(old_created_epoch + 1))
        release_run_fixture(
            sim2, 902, created_at=newer_created_at,
            event="workflow_dispatch", conclusion="failure",
            jobs=[
                {"name": "Resolve release tag", "status": "completed", "conclusion": "success"},
                {"name": "Hygiene & third-party licences", "status": "completed", "conclusion": "failure"},
                {"name": "Linux (x86_64)", "status": "completed", "conclusion": "skipped"},
                {"name": "Browser Extension (Chromium MV3)", "status": "completed", "conclusion": "skipped"},
            ],
        )
        log_before2 = len(sim2.log_entries())
        publish = sim2.run(sim2.args(execute=True, publish=True))
        self.assertEqual(publish.returncode, 1, publish.stdout + publish.stderr)
        self.assertEqual(sim2.read_state()["release_run"]["run_id"], old_run2)
        self.assertFalse(sim2.read_state()["publish"]["released"])
        new_log2 = sim2.log_entries()[log_before2:]
        self.assertFalse(
            any(
                e.get("argv", [])[:3] == ["release", "edit", sim2.tag]
                and "--draft=false" in e["argv"]
                for e in new_log2
            )
        )
        self.assertFalse(any(e.get("event") == "npx" for e in new_log2))

    def test_unfinished_verify_job_queued_waits_for_completion_not_verify_only(self):
        sim = self.make_sim(preexisting_tag_same_sha=True, extension=True)
        sim.seed_strict_ci_success()
        sim.update_gh_state(lambda state: state.update({"auto_tag_push_run": False}))
        def seed(state):
            state["release_runs"].append({
                "id": 800,
                "head_sha": sim.target_sha,
                "head_branch": sim.tag,
                "ref": f"refs/tags/{sim.tag}",
                "event": "push",
                "path": ".github/workflows/release.yml",
                "status": "in_progress",
                "conclusion": None,
                "created_at": "2026-12-29T00:00:00Z",
                "created_epoch": time.time(),
                "auto_complete_after": 0.4,
                "html_url": "https://example.invalid/actions/runs/800",
                "repository": {"full_name": "alice/fullfold"},
                "head_repository": {"full_name": "alice/fullfold"},
            })
            state["jobs_by_run"]["800"] = [
                {"name": "Resolve release tag", "status": "in_progress", "conclusion": None},
                {"name": "Linux (x86_64)", "status": "queued", "conclusion": None},
                {"name": "Browser Extension (Chromium MV3)", "status": "queued", "conclusion": None},
                {"name": "Verify Published Release Online", "status": "queued", "conclusion": None},
            ]
        sim.update_gh_state(seed)
        log_before = len(sim.log_entries())
        proc = sim.run(
            sim.args(
                execute=True,
                extra=[
                    "--run-discovery-timeout", "0.3",
                    "--poll-interval", "0.05",
                    "--release-timeout", "5",
                ],
            )
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + "\n---\n" + proc.stderr)
        state = sim.read_state()
        self.assertEqual(state["status"], "draft_ready")
        self.assertEqual(state["release_run"]["run_id"], 800)
        new_log = sim.log_entries()[log_before:]
        downloads = [e for e in new_log if e.get("argv", [])[:2] == ["run", "download"]]
        self.assertEqual(len(downloads), 2)
        for entry in downloads:
            self.assertIn("800", entry["argv"])
        self.assertFalse(
            any(e.get("argv", [])[:3] == ["workflow", "run", "release.yml"] for e in new_log)
        )

    def test_unfinished_verify_only_run_completes_then_falls_back_to_packaging_run(self):
        sim = self.make_sim(preexisting_tag_same_sha=True, extension=True)
        sim.seed_strict_ci_success()
        sim.update_gh_state(lambda state: state.update({"auto_tag_push_run": False}))
        release_run_fixture(sim, 800, created_at="2026-12-01T00:00:00Z")
        def seed(state):
            state["release_runs"].append({
                "id": 810,
                "head_sha": sim.target_sha,
                "head_branch": sim.tag,
                "ref": f"refs/tags/{sim.tag}",
                "event": "push",
                "path": ".github/workflows/release.yml",
                "status": "in_progress",
                "conclusion": None,
                "created_at": "2026-12-29T01:00:00Z",
                "created_epoch": time.time(),
                "auto_complete_after": 0.4,
                "html_url": "https://example.invalid/actions/runs/810",
                "repository": {"full_name": "alice/fullfold"},
                "head_repository": {"full_name": "alice/fullfold"},
            })
            state["jobs_by_run"]["810"] = [
                {"name": "Resolve release tag", "status": "queued", "conclusion": None},
                {"name": "Linux (x86_64)", "status": "completed", "conclusion": "skipped"},
                {"name": "Browser Extension (Chromium MV3)", "status": "completed", "conclusion": "skipped"},
                {"name": "Verify Published Release Online", "status": "queued", "conclusion": None},
            ]
        sim.update_gh_state(seed)
        log_before = len(sim.log_entries())
        proc = sim.run(
            sim.args(
                execute=True,
                extra=[
                    "--run-discovery-timeout", "0.3",
                    "--poll-interval", "0.05",
                    "--release-timeout", "5",
                ],
            )
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + "\n---\n" + proc.stderr)
        state = sim.read_state()
        self.assertEqual(state["status"], "draft_ready")
        self.assertEqual(state["release_run"]["run_id"], 800)
        new_log = sim.log_entries()[log_before:]
        downloads = [e for e in new_log if e.get("argv", [])[:2] == ["run", "download"]]
        self.assertEqual(len(downloads), 2)
        for entry in downloads:
            self.assertIn("800", entry["argv"])
            self.assertNotIn("810", entry["argv"])
        self.assertFalse(
            any(e.get("argv", [])[:3] == ["workflow", "run", "release.yml"] for e in new_log)
        )

    def test_unfinished_verify_job_queued_timeout_waits_without_download_or_retrigger(self):
        sim = self.make_sim(preexisting_tag_same_sha=True, extension=True)
        sim.seed_strict_ci_success()
        sim.update_gh_state(lambda state: state.update({"auto_tag_push_run": False}))
        def seed(state):
            state["release_runs"].append({
                "id": 800,
                "head_sha": sim.target_sha,
                "head_branch": sim.tag,
                "ref": f"refs/tags/{sim.tag}",
                "event": "push",
                "path": ".github/workflows/release.yml",
                "status": "in_progress",
                "conclusion": None,
                "created_at": "2026-12-29T00:00:00Z",
                "created_epoch": time.time(),
                "auto_complete_after": 60,
                "html_url": "https://example.invalid/actions/runs/800",
                "repository": {"full_name": "alice/fullfold"},
                "head_repository": {"full_name": "alice/fullfold"},
            })
            state["jobs_by_run"]["800"] = [
                {"name": "Resolve release tag", "status": "completed", "conclusion": "success"},
                {"name": "Linux (x86_64)", "status": "completed", "conclusion": "skipped"},
                {"name": "Browser Extension (Chromium MV3)", "status": "completed", "conclusion": "skipped"},
                {"name": "Verify Published Release Online", "status": "queued", "conclusion": None},
            ]
        sim.update_gh_state(seed)
        log_before = len(sim.log_entries())
        proc = sim.run(
            sim.args(
                execute=True,
                extra=[
                    "--run-discovery-timeout", "0.2",
                    "--poll-interval", "0.05",
                    "--release-timeout", "0.25",
                ],
            )
        )
        self.assertEqual(proc.returncode, 3, proc.stdout + "\n---\n" + proc.stderr)
        state = sim.read_state()
        self.assertEqual(state["status"], "waiting")
        self.assertEqual(state["phase"], "build_cloud")
        self.assertEqual(state["release_run"]["run_id"], 800)
        new_log = sim.log_entries()[log_before:]
        self.assertFalse(
            any(e.get("argv", [])[:2] == ["run", "download"] for e in new_log)
        )
        self.assertFalse(
            any(e.get("argv", [])[:3] == ["workflow", "run", "release.yml"] for e in new_log)
        )

    def test_newer_failed_release_run_not_bypassed_by_older_success(self):
        sim = self.make_sim(preexisting_tag_same_sha=True, extension=True)
        sim.seed_strict_ci_success()
        sim.update_gh_state(lambda state: state.update({"auto_tag_push_run": False}))
        release_run_fixture(sim, 800, created_at="2026-12-01T00:00:00Z")
        release_run_fixture(
            sim,
            805,
            created_at="2026-12-02T00:00:00Z",
            event="workflow_dispatch",
            conclusion="failure",
            jobs=[
                {"name": "Resolve release tag", "status": "completed", "conclusion": "success"},
                {"name": "Linux (x86_64)", "status": "completed", "conclusion": "failure"},
                {"name": "Browser Extension (Chromium MV3)", "status": "completed", "conclusion": "skipped"},
            ],
        )
        log_before = len(sim.log_entries())
        proc = sim.run(sim.args(execute=True))
        self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
        state = sim.read_state()
        self.assertEqual(state["status"], "failed")
        self.assertEqual(state["release_run"]["run_id"], 805)
        self.assertIn("#805", proc.stderr)
        new_log = sim.log_entries()[log_before:]
        self.assertFalse(
            any(e.get("argv", [])[:3] == ["workflow", "run", "release.yml"] for e in new_log)
        )
        self.assertFalse(any(e.get("argv", [])[:2] == ["run", "download"] for e in new_log))

    def test_release_run_api_error_never_triggers_and_partial_resume_no_cross_mix(self):
        # 1) release.yml 运行列表 API 异常：不误触发、不取件；恢复后正常触发一次。
        sim = self.make_sim(preexisting_tag_same_sha=True, extension=True)
        sim.seed_strict_ci_success()
        sim.update_gh_state(lambda state: state.update({"auto_tag_push_run": False}))
        sim.set_control(fail_release_runs_api=True)
        first = sim.run(sim.args(execute=True))
        self.assertEqual(first.returncode, 1, first.stdout + first.stderr)
        self.assertEqual(
            [e for e in sim.log_entries() if e.get("argv", [])[:3] == ["workflow", "run", "release.yml"]],
            [],
        )
        self.assertEqual(
            [e for e in sim.log_entries() if e.get("argv", [])[:2] == ["run", "download"]],
            [],
        )
        sim.set_control(fail_release_runs_api=False)
        second = sim.run(sim.args(execute=True))
        self.assertEqual(second.returncode, 0, second.stdout + "\n---\n" + second.stderr)
        self.assertEqual(
            len([
                e for e in sim.log_entries()
                if e.get("argv", [])[:3] == ["workflow", "run", "release.yml"]
            ]),
            1,
        )

        # 2) release.yml jobs 接口异常：同样不得误触发/误取件。
        sim_jobs = self.make_sim(preexisting_tag_same_sha=True, extension=True)
        sim_jobs.seed_strict_ci_success()
        sim_jobs.set_control(fail_release_jobs_api_for="*")
        jobs_error = sim_jobs.run(sim_jobs.args(execute=True))
        self.assertEqual(jobs_error.returncode, 1, jobs_error.stdout + jobs_error.stderr)
        self.assertFalse(sim_jobs.read_state()["release_run"].get("trigger_attempted"))
        self.assertEqual(
            [e for e in sim_jobs.log_entries() if e.get("argv", [])[:3] == ["workflow", "run", "release.yml"]],
            [],
        )
        self.assertEqual(
            [e for e in sim_jobs.log_entries() if e.get("argv", [])[:2] == ["run", "download"]],
            [],
        )
        sim_jobs.set_control(fail_release_jobs_api_for=False)
        time.sleep(0.3)
        jobs_resumed = sim_jobs.run(sim_jobs.args(execute=True))
        self.assertEqual(jobs_resumed.returncode, 0, jobs_resumed.stdout + "\n---\n" + jobs_resumed.stderr)
        self.assertEqual(sim_jobs.read_state()["status"], "draft_ready")

        # 3) 部分产物锁定旧运行后，即使有更新运行也不得跨运行拼包；修复同运行后继续。
        sim2 = self.make_sim(preexisting_tag_same_sha=True, extension=True)
        sim2.seed_strict_ci_success()
        sim2.set_control(fail_run_download_artifact="release-extension")
        failed = sim2.run(sim2.args(execute=True))
        self.assertEqual(failed.returncode, 1, failed.stdout + failed.stderr)
        state = sim2.read_state()
        old_run = state["release_run"]["run_id"]
        self.assertIsInstance(old_run, int)
        self.assertTrue(state["builds"]["linux"]["done"])
        self.assertEqual(state["builds"]["linux"]["run_id"], old_run)

        sim2.set_control(fail_run_download_artifact=None)
        dispatched = self._manual_release_dispatch(sim2)
        self.assertEqual(dispatched.returncode, 0, dispatched.stderr)
        time.sleep(0.4)
        new_run = max(run["id"] for run in sim2.read_gh_state()["release_runs"])
        self.assertNotEqual(new_run, old_run)

        # 人为把状态绑定改成新运行 -> 已有 Linux 产物来自旧运行，必须拒绝跨运行拼包。
        tampered = sim2.read_state()
        tampered["release_run"]["run_id"] = new_run
        sim2.state_path().write_text(json.dumps(tampered, indent=2), encoding="utf-8")
        log_before = len(sim2.log_entries())
        rejected = sim2.run(sim2.args(execute=True))
        self.assertEqual(rejected.returncode, 1, rejected.stdout + rejected.stderr)
        self.assertIn("跨运行拼包", rejected.stderr)
        self.assertFalse(
            any(
                e.get("argv", [])[:2] == ["run", "download"]
                for e in sim2.log_entries()[log_before:]
            )
        )

        # 恢复绑定到旧运行：只补缺的 extension，且仍来自旧运行，不与新运行混用。
        tampered["release_run"]["run_id"] = old_run
        sim2.state_path().write_text(json.dumps(tampered, indent=2), encoding="utf-8")
        log_before2 = len(sim2.log_entries())
        resumed = sim2.run(sim2.args(execute=True))
        self.assertEqual(resumed.returncode, 0, resumed.stdout + "\n---\n" + resumed.stderr)
        state = sim2.read_state()
        self.assertEqual(state["status"], "draft_ready")
        self.assertEqual(state["builds"]["linux"]["run_id"], old_run)
        self.assertEqual(state["builds"]["extension"]["run_id"], old_run)
        new_log = sim2.log_entries()[log_before2:]
        downloads = [e for e in new_log if e.get("argv", [])[:2] == ["run", "download"]]
        self.assertEqual(len(downloads), 1, "linux 已校验应跳过，只补下载 extension")
        self.assertIn(str(old_run), downloads[0]["argv"])
        self.assertNotIn(str(new_run), downloads[0]["argv"])

    # ------------------------------------------------------------ 仓内输出路径安全

    def test_custom_in_repo_output_dirs_and_untracked_notes_allowed(self):
        def replace_arg(args, flag, value):
            index = args.index(flag)
            args[index + 1] = value

        for label in ("work", "exchange", "dist", "notes"):
            with self.subTest(case=label):
                sim = self.make_sim()
                args = sim.args(execute=True)
                state_path = sim.state_path()
                if label == "work":
                    custom = sim.repo / "orch-work"
                    replace_arg(args, "--work-dir", str(custom))
                    replace_arg(args, "--exchange-dir", str(custom / "exchange"))
                    state_path = custom / "state" / f"{sim.tag}.json"
                elif label == "exchange":
                    custom = sim.repo / "exchange"
                    replace_arg(args, "--exchange-dir", str(custom))
                elif label == "dist":
                    custom = sim.repo / "release-out"
                    replace_arg(args, "--dist-dir", str(custom))
                else:
                    notes = sim.repo / "release-notes.md"
                    notes.write_text(
                        f"## Fullfold {sim.tag} · 更新亮点 / What's New\n\n- notes\n",
                        encoding="utf-8",
                    )
                    replace_arg(args, "--notes-file", str(notes))
                proc = sim.run(args)
                self.assertEqual(proc.returncode, 0, proc.stdout + "\n---\n" + proc.stderr)
                state = json.loads(state_path.read_text(encoding="utf-8"))
                self.assertEqual(state["status"], "draft_ready")
                self.assertTrue(self.git_pushes(sim))
                self.assertEqual(sim.git_log_or_ref(f"refs/tags/{sim.tag}"), sim.target_sha)

    def test_unsafe_in_repo_output_paths_rejected_before_state_write(self):
        def replace_arg(args, flag, value):
            index = args.index(flag)
            args[index + 1] = value

        def run_case(label, configure):
            with self.subTest(case=label):
                sim = self.make_sim()
                args = sim.args(execute=True)
                configure(sim, args)
                proc = sim.run(args)
                self.assertEqual(proc.returncode, 2, proc.stdout + "\n---\n" + proc.stderr)
                self.assertFalse(sim.state_path().exists())
                self.assertFalse((sim.repo / "state").exists())
                self.assertEqual(sim.log_entries(), [])
                self.assertEqual(self.git_pushes(sim), [])

        run_case(
            "repo_root",
            lambda sim, args: replace_arg(args, "--work-dir", str(sim.repo)),
        )
        run_case(
            "website",
            lambda sim, args: replace_arg(args, "--dist-dir", str(sim.repo / "website")),
        )
        run_case(
            "tracked_source_dir",
            lambda sim, args: replace_arg(args, "--exchange-dir", str(sim.repo / "scripts")),
        )
        run_case(
            "repo_parent",
            lambda sim, args: replace_arg(args, "--dist-dir", str(sim.base)),
        )

        def symlink_file(sim, args):
            outside = sim.base / "outside-output"
            outside.mkdir()
            link = sim.repo / "escaped-out"
            link.symlink_to(outside, target_is_directory=True)
            replace_arg(args, "--work-dir", str(link))

        run_case("symlink_output_dir", symlink_file)

        def symlink_parent(sim, args):
            outside = sim.base / "outside-parent"
            outside.mkdir()
            link = sim.repo / "escaped-dir"
            link.symlink_to(outside, target_is_directory=True)
            replace_arg(args, "--dist-dir", str(link / "release-out"))

        run_case("symlink_parent_component", symlink_parent)

        def notes_in_website(sim, args):
            notes = sim.repo / "website" / "notes-untracked.md"
            notes.write_text(
                f"## Fullfold {sim.tag} · 更新亮点 / What's New\n\n- notes\n",
                encoding="utf-8",
            )
            replace_arg(args, "--notes-file", str(notes))

        run_case("notes_in_website", notes_in_website)

        def symlink_outside_into_repo(sim, args):
            alias = sim.base / "outside-alias"
            alias.symlink_to(sim.repo / "orch-work", target_is_directory=True)
            replace_arg(args, "--work-dir", str(alias / "nested"))

        run_case("symlink_outside_into_repo", symlink_outside_into_repo)

        def notes_symlink_escape(sim, args):
            outside = sim.base / "outside-notes.md"
            outside.write_text("# outside\n", encoding="utf-8")
            link = sim.repo / "release-notes-link.md"
            link.symlink_to(outside)
            replace_arg(args, "--notes-file", str(link))

        run_case("notes_symlink_escape", notes_symlink_escape)

    def test_unrelated_untracked_file_in_custom_output_dir_still_blocks(self):
        sim = self.make_sim()
        custom = sim.repo / "orch-work"
        (custom / "state").mkdir(parents=True)
        (custom / "unrelated.txt").write_text("unapproved\n", encoding="utf-8")
        args = sim.args(execute=True)
        index = args.index("--work-dir")
        args[index + 1] = str(custom)
        args[args.index("--exchange-dir") + 1] = str(custom / "exchange")
        proc = sim.run(args)
        self.assertEqual(proc.returncode, 1, proc.stdout + "\n---\n" + proc.stderr)
        self.assertIn("不干净", proc.stderr)
        self.assertIn("unrelated.txt", proc.stderr)
        self.assertEqual(sim.log_entries(), [])
        self.assertEqual(self.git_pushes(sim), [])

    def test_custom_in_repo_output_resume_keeps_tracked_modification_check(self):
        sim = self.make_sim()
        custom = sim.repo / "orch-work"
        args = sim.args(execute=True)
        args[args.index("--work-dir") + 1] = str(custom)
        args[args.index("--exchange-dir") + 1] = str(custom / "exchange")
        first = sim.run(args)
        self.assertEqual(first.returncode, 0, first.stdout + "\n---\n" + first.stderr)
        website = sim.repo / "website" / "index.html"
        website.write_text(
            website.read_text(encoding="utf-8") + "<!-- dirty -->\n",
            encoding="utf-8",
        )
        log_before = len(sim.log_entries())
        publish = sim.run([*args, "--publish"])
        self.assertEqual(publish.returncode, 1, publish.stdout + publish.stderr)
        self.assertIn("不干净", publish.stderr)
        self.assertIn("website/index.html", publish.stderr)
        new_log = sim.log_entries()[log_before:]
        self.assertFalse(
            any(
                e.get("argv", [])[:3] == ["release", "edit", sim.tag]
                and "--draft=false" in e["argv"]
                for e in new_log
            )
        )
        self.assertFalse(any(e.get("event") == "npx" for e in new_log))

    # ------------------------------------------------------------ 候选原包门禁

    def test_candidate_expired_or_missing_blocks_before_tag_and_release(self):
        for label, flag in (
            ("expired", {"candidate_artifact_expired": True}),
            ("missing", {"candidate_missing_artifact": "release-candidate-linux"}),
        ):
            with self.subTest(case=label):
                sim = self.make_sim()
                sim.update_gh_state(lambda state, flag=flag: state.update(flag))
                proc = sim.run(sim.args(execute=True))
                self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
                expected = "过期" if label == "expired" else "缺包"
                self.assertIn(expected, proc.stderr)
                self.assertIsNone(sim.git_log_or_ref(f"refs/tags/{sim.tag}"))
                self.assertFalse(
                    any(
                        e.get("argv", [])[:3] == ["workflow", "run", "release.yml"]
                        for e in sim.log_entries()
                    )
                )
                state = sim.read_state()
                self.assertFalse(state["candidate"]["verified"])
                self.assertEqual(state["status"], "failed")

    def test_candidate_linux_sha_mismatch_blocks_cloud_artifact_without_merge_or_release(self):
        sim = self.make_sim()
        sim.set_control(candidate_manifest_sha_override="0" * 64)
        proc = sim.run(sim.args(execute=True))
        self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
        self.assertIn("发布 Linux 原包 SHA-256", proc.stderr)
        self.assertFalse((sim.repo / "dist" / sim.tag).exists())
        self.assertFalse(sim.read_state()["merge"]["done"])
        self.assertFalse(
            any(e.get("argv", [])[:2] == ["release", "create"] for e in sim.log_entries())
        )

    def test_candidate_trigger_binds_tag_and_package_builds_bind_same_commit(self):
        sim = self.make_sim(extension=True)
        proc = sim.run(sim.args(execute=True))
        self.assertEqual(proc.returncode, 0, proc.stdout + "\n---\n" + proc.stderr)
        log = sim.log_entries()
        ci_triggers = [
            e for e in log if e.get("argv", [])[:3] == ["workflow", "run", "ci.yml"]
        ]
        self.assertEqual(len(ci_triggers), 1)
        self.assertIn(f"candidate_tag={sim.tag}", ci_triggers[0]["argv"])
        self.assertIn("run_windows_strict_matrix=true", ci_triggers[0]["argv"])
        mac_entries = [e for e in log if e.get("event") in ("mac_build_start", "mac_build_end")]
        self.assertTrue(mac_entries)
        for entry in mac_entries:
            self.assertEqual(entry.get("expected_commit"), sim.target_sha)
        pwsh_entries = [e for e in log if e.get("event") == "pwsh"]
        self.assertTrue(
            any(
                "-ExpectedCommit" in e.get("argv", [])
                and sim.target_sha in e.get("argv", [])
                for e in pwsh_entries
            )
        )
        state = sim.read_state()
        self.assertTrue(state["candidate"]["verified"])
        self.assertEqual(state["candidate"]["run_id"], state["ci"]["trigger_run_id"])
        self.assertEqual(state["candidate"]["linux_sha256"], state["builds"]["linux"]["files"].get(
            f"Fullfold-{sim.tag}-linux-x86_64.tar.gz"
        ))

    # ------------------------------------------------------------ 真实 CLI 参数兼容

    def test_real_cli_parameter_compatibility(self):
        env = strip_ci_github_env()
        controlled = {
            "HOME": str(self._isolated_dir("home")),
            "APPDATA": str(self._isolated_dir("appdata")),
            "LOCALAPPDATA": str(self._isolated_dir("localappdata")),
            "TMPDIR": str(self._isolated_dir("tmp")),
            "QUIET_MD_HOME": str(self._isolated_dir("quiet")),
        }
        env.update(controlled)

        expected_flags = {
            "release_orchestrator.py": (
                "--tag",
                "--execute",
                "--publish",
                "--main-quick-timeout",
                "--website-confirm-timeout",
            ),
            "release_ci_gate.py": ("--tag", "--commit", "--json", "--wait-quick-seconds"),
            "release_merge.py": (
                "--tag",
                "--source",
                "--out",
                "--notes-file",
                "--require-extension",
                "--expect-linux-sha256",
            ),
            "release_candidate.py": (
                "gate",
                "resolve-tag",
                "verify-package",
                "write-manifest",
            ),
            "release_publish.py": (
                "--tag",
                "--dist",
                "--notes-file",
                "--require-extension",
                "--draft-only",
                "--dry-run",
                "--defer-online-verify",
            ),
            "release_online_verify.py": (
                "--tag",
                "--online",
                "--website",
                "--check-repo-sync",
                "--require-extension",
                "--website-url",
                "--latest-url",
                "--release-base",
            ),
            "hygiene.py": ("--tag",),
        }
        for script_name, flags in expected_flags.items():
            proc = subprocess.run(
                [sys.executable, str(REAL_SCRIPTS / script_name), "--help"],
                cwd=str(ROOT),
                env=env,
                capture_output=True,
                text=True,
                timeout=60,
            )
            self.assertEqual(proc.returncode, 0, f"{script_name} --help failed: {proc.stderr}")
            for flag in flags:
                self.assertIn(flag, proc.stdout, f"{script_name} 缺少 CLI 参数 {flag}")

        package_release = (REAL_SCRIPTS / "package_release.sh").read_text(encoding="utf-8")
        for flag in ("--only-app", "--profile", "--target", "--skip-build", "--expected-commit"):
            self.assertIn(flag, package_release)
        package_windows = (REAL_SCRIPTS / "package_windows.ps1").read_text(encoding="utf-8")
        for flag in ("$Tag", "$Profile", "$SkipBuild", "$ExpectedCommit"):
            self.assertIn(flag, package_windows)
        installer_test = (REAL_SCRIPTS / "test_windows_installer.ps1").read_text(encoding="utf-8")
        for flag in ("$Installer", "$SkipGuiLaunch"):
            self.assertIn(flag, installer_test)

        for script_name in (
            "release_ci_gate.py",
            "release_candidate.py",
            "release_merge.py",
            "release_publish.py",
            "release_verify.py",
            "release_online_verify.py",
        ):
            proc = subprocess.run(
                [sys.executable, str(REAL_SCRIPTS / script_name), "--self-test"],
                cwd=str(ROOT),
                env=env,
                capture_output=True,
                text=True,
                timeout=120,
            )
            self.assertEqual(
                proc.returncode,
                0,
                f"{script_name} --self-test failed:\n{proc.stdout}\n{proc.stderr}",
            )

    def _isolated_dir(self, name: str) -> Path:
        directory = Path(tempfile.mkdtemp(prefix=f"fullfold-orch-cli-{name}-", dir=Path(os.environ.get("TMPDIR") or tempfile.gettempdir())))
        self.addCleanup(lambda path=directory: None if os.environ.get("FULLFOLD_ORCH_KEEP_TMP") == "1" else shutil.rmtree(path, ignore_errors=True))
        return directory


if __name__ == "__main__":
    unittest.main()
