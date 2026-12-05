#!/usr/bin/env python3
"""检查 Fullfold 技能是否有新版本，并处理软链接 / 目录联接安装。

设计要点：
- **从自身文件位置反查**技能目录（本文件在 `<skill>/scripts/check_update.py`），
  不扫描磁盘、不猜安装路径。
- 技能目录或近邻父目录是软链接 / junction 时，解析真实源目录并明确提示去源目录
  更新；只读，绝不覆盖或删除链接。
- 远端版本取自 GitHub 公开仓库，默认 24 小时内最多联网一次；`--force` 跳过缓存。
- 离线、超时或任何网络错误都安静降级，退出码 0，不阻断 AI 主任务。

退出码：0 检查完成（含离线降级）；2 参数错误。
"""

from __future__ import annotations

import argparse
import http.client
import json
import os
import re
import sys
import tempfile
import time
import urllib.error
import urllib.request
from pathlib import Path

REPO = "Lzjin426/fullfold"
REMOTE_PATH = "skills/fullfold/version.json"
REMOTE_URL = f"https://raw.githubusercontent.com/{REPO}/main/{REMOTE_PATH}"
CACHE_TTL_SECONDS = 24 * 60 * 60
DEFAULT_TIMEOUT = 5.0
FILE_ATTRIBUTE_REPARSE_POINT = 0x400
IO_REPARSE_TAG_MOUNT_POINT = 0xA0000003


def script_skill_dir() -> Path:
    """不经 realpath 的技能目录，保留链接本身。"""
    return Path(os.path.abspath(__file__)).parent.parent


def link_kind(path: Path) -> str | None:
    if os.path.islink(path):
        return "symlink"
    if hasattr(os.path, "isjunction"):
        # Python 3.12+ 能准确区分 junction；isjunction 为 False 时不要再按
        # reparse 属性兜底，否则 OneDrive / Cloud Files 目录会被误判成软链接。
        return "junction" if os.path.isjunction(path) else None
    if os.name == "nt":
        # 旧版 Python 没有 isjunction：只认目录联接（mount point）标记。
        try:
            status = os.lstat(path)
        except OSError:
            return None
        attributes = getattr(status, "st_file_attributes", 0)
        tag = getattr(status, "st_reparse_tag", 0)
        if attributes & FILE_ATTRIBUTE_REPARSE_POINT and tag == IO_REPARSE_TAG_MOUNT_POINT:
            return "junction"
    return None


def find_links(skill_dir: Path) -> list[dict]:
    """检查技能目录及最近的三层父目录。"""
    found: list[dict] = []
    current = skill_dir
    for _ in range(4):
        kind = link_kind(current)
        if kind:
            found.append(
                {
                    "path": str(current),
                    "kind": kind,
                    "real": os.path.realpath(current),
                }
            )
        parent = current.parent
        if parent == current:
            break
        current = parent
    return found


def read_version(skill_dir: Path) -> str | None:
    path = skill_dir / "version.json"
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None
    version = data.get("version")
    return str(version) if version else None


def version_tuple(value: str) -> tuple[int, ...]:
    parts = [int(part) for part in re.findall(r"\d+", value)[:4]]
    return tuple(parts) if parts else (0,)


def cache_path(explicit: str | None) -> Path:
    if explicit:
        return Path(explicit).expanduser()
    env = os.environ.get("FULLFOLD_SKILL_CACHE")
    if env:
        return Path(env).expanduser()
    if os.name == "nt":
        base = os.environ.get("LOCALAPPDATA") or str(Path.home())
        return Path(base) / "fullfold" / "cache" / "skill-update.json"
    if sys.platform == "darwin":
        base = Path.home() / "Library" / "Caches"
    else:
        base = Path(os.environ.get("XDG_CACHE_HOME") or (Path.home() / ".cache"))
    return base / "fullfold" / "skill-update.json"


def read_cache(path: Path) -> dict | None:
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None
    if not isinstance(data, dict):
        return None
    return data


def write_cache(path: Path, remote_version: str | None, source: str) -> None:
    payload = {
        "checked_at": int(time.time()),
        "remote_version": remote_version,
        "offline": remote_version is None,
        "source": source,
    }
    try:
        path.parent.mkdir(parents=True, exist_ok=True)
        fd, tmp = tempfile.mkstemp(prefix="skill-update-", suffix=".json", dir=str(path.parent))
        with os.fdopen(fd, "w", encoding="utf-8") as handle:
            json.dump(payload, handle, ensure_ascii=False)
        os.replace(tmp, path)
    except OSError:
        # 缓存写不了不影响检查结果。
        pass


def fetch_remote(url: str, timeout: float) -> str | None:
    request = urllib.request.Request(
        url,
        headers={
            "User-Agent": "fullfold-skill-check/1.0",
            "Accept": "application/json",
        },
    )
    try:
        with urllib.request.urlopen(request, timeout=timeout) as response:
            body = response.read(256 * 1024)
    except (urllib.error.URLError, http.client.HTTPException, TimeoutError, OSError, ValueError):
        return None
    try:
        data = json.loads(body.decode("utf-8"))
    except (ValueError, UnicodeDecodeError):
        return None
    version = data.get("version") if isinstance(data, dict) else None
    return str(version) if version else None


def resolve_remote(args: argparse.Namespace) -> tuple[str | None, str]:
    """返回（远端版本，来源）；拿不到版本时来源为 offline/error。"""
    if args.mock_remote_version:
        return args.mock_remote_version, "mock"

    if args.remote_file:
        try:
            data = json.loads(Path(args.remote_file).expanduser().read_text(encoding="utf-8"))
        except (OSError, ValueError):
            return None, "error"
        version = data.get("version") if isinstance(data, dict) else None
        return (str(version), "file") if version else (None, "error")

    url = args.remote_url
    path = cache_path(args.cache)
    now = int(time.time())
    if not args.force:
        cached = read_cache(path)
        if (
            cached
            and isinstance(cached.get("checked_at"), (int, float))
            and now - cached["checked_at"] < CACHE_TTL_SECONDS
        ):
            remote = cached.get("remote_version")
            if isinstance(remote, str):
                return remote, "cache"
            # 24 小时内已经失败过，不再重复联网。
            if cached.get("offline"):
                return None, "cache-offline"

    version = fetch_remote(url, args.timeout)
    if version is None:
        write_cache(path, None, url)
        return None, "offline"
    write_cache(path, version, url)
    return version, "github"


def repo_root_of(skill_dir: Path) -> Path | None:
    current = skill_dir
    for _ in range(6):
        if (current / ".git").exists():
            return current
        parent = current.parent
        if parent == current:
            break
        current = parent
    return None


def update_hint(skill_dir: Path, real_dir: Path, links: list[dict]) -> tuple[str, str]:
    """返回（安装方式，更新提示）。"""
    if links:
        inner = links[0]
        text = (
            f"检测到通过软链接安装，真实源目录在 {inner['real']}，"
            "请前往源目录更新或使用你的技能管理工具更新"
            "（不要直接覆盖或删除当前链接目录，否则会破坏链接）。"
        )
        repo = repo_root_of(real_dir)
        if repo:
            text += f" 源仓库：git -C \"{repo}\" pull 后重新运行检查。"
        return "symlink", text

    repo = repo_root_of(skill_dir)
    if repo:
        return (
            "directory",
            f"当前是普通目录，位于仓库 {repo}：在仓库里 git pull 即可获得新版。",
        )
    return (
        "directory",
        "当前是普通目录：用你的技能管理工具更新，或从 "
        f"https://github.com/{REPO} 下载最新的 skills/fullfold 覆盖本目录。",
    )


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(
        description="检查 Fullfold 技能更新（软链接安全，离线自动降级）"
    )
    parser.add_argument("--force", action="store_true", help="忽略 24 小时缓存，强制联网检查")
    parser.add_argument("--json", action="store_true", help="输出单行 JSON")
    parser.add_argument("--mock-remote-version", help="用指定版本模拟远端（离线单测）")
    parser.add_argument("--remote-file", help="从本地 version.json 读取远端版本（离线单测）")
    parser.add_argument("--remote-url", default=REMOTE_URL, help="远端 version.json 地址")
    parser.add_argument("--timeout", type=float, default=DEFAULT_TIMEOUT, help="网络超时秒数")
    parser.add_argument("--cache", help="缓存文件路径")
    args = parser.parse_args(argv)

    skill_dir = script_skill_dir()
    links = find_links(skill_dir)
    real_dir = Path(os.path.realpath(skill_dir))
    local_version = read_version(real_dir)
    install_kind, hint = update_hint(skill_dir, real_dir, links)
    remote_version, source = resolve_remote(args)

    if local_version is None:
        status = "unknown"
        message = "读不到技能版本（version.json 缺失或损坏），请重新安装技能。"
    elif remote_version is None:
        status = "offline"
        message = "离线或网络不可用，已跳过更新检查（不影响使用）。"
    else:
        local_tuple = version_tuple(local_version)
        remote_tuple = version_tuple(remote_version)
        if remote_tuple > local_tuple:
            status = "update-available"
            message = f"发现新版本 {remote_version}（当前 {local_version}）。"
        elif remote_tuple == local_tuple:
            status = "up-to-date"
            message = f"已是最新版本（{local_version}）。"
        else:
            status = "local-ahead"
            message = f"本地版本 {local_version} 高于远端 {remote_version}（可能是开发版）。"

    payload = {
        "ok": True,
        "skill_dir": str(skill_dir),
        "real_source": str(real_dir),
        "install_kind": install_kind,
        "links": links,
        "local_version": local_version,
        "remote_version": remote_version,
        "source": source,
        "status": status,
        "message": message,
        "update_hint": hint,
        "checked_at": int(time.time()),
    }

    if args.json:
        print(json.dumps(payload, ensure_ascii=False))
        return 0

    print(f"技能目录：{skill_dir}")
    if links:
        print(f"安装方式：软链接（{links[0]['kind']}）")
        print(hint)
    print(f"本地版本：{local_version or '未知'}")
    if remote_version:
        print(f"远端版本：{remote_version}（来源：{source}）")
    print(message)
    if status == "update-available" and not links:
        print(hint)
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except KeyboardInterrupt:
        sys.exit(130)
