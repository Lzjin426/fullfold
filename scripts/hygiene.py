#!/usr/bin/env python3
"""Fullfold 仓库卫生门禁（纯 Python 3 标准库，Windows / macOS / Linux 通用）。

扫描所有 git 跟踪文件，拦截：
  1. 本机路径、个人用户名、私有临时目录习惯；
  2. API Key / Token / 私钥 / 私人协作链接；
  3. 不该进入公开仓库的内部目录与文件；
  4. 超过 1 MB 的大文件（白名单除外）；
  5. AGENTS.md 与 CLAUDE.md 不同步；
  6. 版本号不是合法 semver，或与发布 tag 不匹配。

用法：
  python3 scripts/hygiene.py              # 扫描全部跟踪文件
  python3 scripts/hygiene.py --tag v0.0.2 # 额外校验 workspace 版本 == tag
  python3 scripts/hygiene.py --self-test  # 只跑规则自测（正反用例）

退出码：0 通过，1 有违规，2 用法错误。
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SELF_REL = "scripts/hygiene.py"
MAX_FILE_BYTES = 1024 * 1024
BIG_FILE_ALLOW = {"assets/icons/fullfold.icns"}

# 允许出现在路径里的匿名占位用户名（小写比较）。
ANON_USERS = {
    "alice",
    "alice smith",
    "bob",
    "user",
    "username",
    "you",
    "x",
    "a",
    "runner",
    "example",
    "demo",
}

# 允许出现 "fullstop" 字样的文件：版权行与演示库作者名。
FULLSTOP_ALLOW = {
    "LICENSE",
    "crates/core/examples/gen_showcase_lib.rs",
}

# ---- 规则字面量全部拼接生成：本脚本自身被扫描时不会命中自己 ----
WIN_TEMP = "C:" + "\\temp"
WIN_TEMP_FWD = "C:" + "/temp"
PERSONAL_DIR = "02" + "-Code"
FULLSTOP_RE = re.compile("full" + r"[\s_-]?" + "stop", re.IGNORECASE)
PRIVATE_DOMAINS = (
    "feishu" + ".cn",
    "larksuite" + ".com",
    "notion" + ".so",
)

SECRET_PATTERNS = [
    ("OpenAI/Anthropic 风格密钥", re.compile(r"sk-[A-Za-z0-9]{20,}")),
    ("GitHub Token", re.compile(r"ghp_[A-Za-z0-9]{20,}")),
    ("GitHub 细粒度 Token", re.compile(r"github_pat_[A-Za-z0-9_]{20,}")),
    ("GitLab Token", re.compile(r"glpat-[A-Za-z0-9_-]{20,}")),
    ("AWS Access Key", re.compile(r"AKIA[0-9A-Z]{16}")),
    ("Google API Key", re.compile(r"AIza[0-9A-Za-z_-]{35}")),
    ("Slack Token", re.compile(r"xox[baprs]-[A-Za-z0-9-]+")),
    ("私钥块", re.compile(r"-----BEGIN [A-Z ]*PRIVATE KEY-----")),
]

FORBIDDEN_PREFIXES = (
    "reports/",
    "docs/CONTRACT-",
    "docs/PLAN-",
    "docs/reference/",
    ".fullfold/",
    "node_modules/",
    "extension/dist/",
)
FORBIDDEN_SUFFIXES = (".patch", ".key", ".pem", ".pdb")
FORBIDDEN_NAMES = {".env"}

SEMVER_RE = re.compile(
    r"^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)"
    r"(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$"
)

WIN_USER_RE = re.compile(r"[A-Za-z]:[\\/]+Users[\\/]+([^\\/\r\n\"'<>|:*?]+)")
UNIX_USER_RE = re.compile(r"(?<![\w.])/(?:Users|home)/([^/\s\"'<>|:*?]+)")


class Report:
    """收集违规项，统一打印。"""

    def __init__(self) -> None:
        self.items: list[tuple[str, str]] = []

    def add(self, where: str, message: str) -> None:
        self.items.append((where, message))

    def extend(self, where: str, messages: list[str]) -> None:
        for message in messages:
            self.add(where, message)

    def dump(self, scanned: int) -> int:
        for where, message in self.items[:80]:
            print(f"✗ {where}: {message}", file=sys.stderr)
        if len(self.items) > 80:
            print(f"… 其余 {len(self.items) - 80} 项从略", file=sys.stderr)
        if self.items:
            print(
                f"\n卫生门禁未通过：{len(self.items)} 项违规（扫描 {scanned} 个跟踪文件）。",
                file=sys.stderr,
            )
            return 1
        print(f"卫生门禁通过：扫描 {scanned} 个跟踪文件，0 项违规。")
        return 0


# ---------------------------------------------------------------- 纯规则


def _anon_known(user: str) -> bool:
    return user.strip().strip(".,;:，。；：").lower() in ANON_USERS


def check_personal_paths(text: str) -> list[str]:
    """返回该段文本里的本机路径/个人用户/私有目录问题（不含行号）。"""
    problems: list[str] = []
    for match in WIN_USER_RE.finditer(text):
        user = match.group(1)
        if not _anon_known(user):
            problems.append(f"本机 Windows 用户路径：{match.group(0)}")
    for match in UNIX_USER_RE.finditer(text):
        user = match.group(1)
        if not _anon_known(user):
            problems.append(f"本机 Unix 用户路径：{match.group(0)}")
    # 临时目录习惯与私有工作目录
    lowered = text.lower()
    for token, label in (
        (WIN_TEMP.lower(), "个人临时目录写法"),
        (WIN_TEMP_FWD.lower(), "个人临时目录写法"),
        (PERSONAL_DIR.lower(), "私有工作目录名"),
    ):
        if token in lowered:
            problems.append(f"{label}：{token}")
    return problems


def check_secrets(text: str) -> list[str]:
    problems: list[str] = []
    for label, pattern in SECRET_PATTERNS:
        match = pattern.search(text)
        if match:
            problems.append(f"{label}：{match.group(0)[:24]}…")
    lowered = text.lower()
    for domain in PRIVATE_DOMAINS:
        if domain in lowered:
            problems.append(f"私人协作链接域名：{domain}")
    return problems


def check_fullstop(text: str) -> list[str]:
    match = FULLSTOP_RE.search(text)
    if match:
        return [f"个人化命名：{match.group(0)}"]
    return []


def check_forbidden_path(rel_path: str) -> list[str]:
    problems: list[str] = []
    for prefix in FORBIDDEN_PREFIXES:
        if rel_path.startswith(prefix):
            problems.append(f"禁入目录：{prefix}")
    name = rel_path.rsplit("/", 1)[-1]
    if name in FORBIDDEN_NAMES:
        problems.append("禁入文件：.env")
    for suffix in FORBIDDEN_SUFFIXES:
        if rel_path.endswith(suffix):
            problems.append(f"禁入后缀：{suffix}")
    return problems


def semver_ok(version: str) -> bool:
    return bool(SEMVER_RE.match(version.strip()))


def tag_matches(version: str, tag: str) -> bool:
    return tag.startswith("v") and version.strip() == tag[1:].strip()


def same_bytes(left: bytes, right: bytes) -> bool:
    return left == right


# ---------------------------------------------------------------- 仓库扫描


def git_tracked_files() -> list[str]:
    out = subprocess.run(
        ["git", "ls-files", "-z"],
        cwd=ROOT,
        capture_output=True,
        check=True,
    ).stdout
    return [item.decode("utf-8", "surrogateescape") for item in out.split(b"\0") if item]


def read_text(path: Path) -> str | None:
    try:
        raw = path.read_bytes()
    except OSError:
        return None
    if b"\0" in raw[:8192]:
        return None
    return raw.decode("utf-8", "replace")


def scan(report: Report) -> int:
    files = git_tracked_files()
    for rel_path in files:
        report.extend(rel_path, check_forbidden_path(rel_path))

        full = ROOT / rel_path
        if not full.is_file():
            continue
        try:
            size = full.stat().st_size
        except OSError:
            continue
        if size > MAX_FILE_BYTES and rel_path not in BIG_FILE_ALLOW:
            report.add(rel_path, f"大文件：{size / 1024 / 1024:.2f} MB > 1 MB")

        target_name = rel_path.rsplit("/", 1)[-1]
        if rel_path == SELF_REL or target_name == "package-lock.json":
            # 本脚本自身与 lockfile：内容规则不适用（lockfile 是依赖清单，不是文案）。
            continue
        text = read_text(full)
        if text is None:
            continue
        if rel_path not in FULLSTOP_ALLOW:
            report.extend(rel_path, check_fullstop(text))
        for line_no, line in enumerate(text.splitlines(), start=1):
            for problem in check_personal_paths(line) + check_secrets(line):
                report.add(f"{rel_path}:{line_no}", problem)

    # 文档同步
    agents = ROOT / "AGENTS.md"
    claude = ROOT / "CLAUDE.md"
    if agents.is_file() and claude.is_file():
        if not same_bytes(agents.read_bytes(), claude.read_bytes()):
            report.add("AGENTS.md", "必须与 CLAUDE.md 逐字节一致（修改其一请同步另一份）")

    # 版本号
    versions: dict[str, str] = {}
    cargo = ROOT / "Cargo.toml"
    if cargo.is_file():
        match = re.search(
            r"^\[workspace\.package\][^\[]*?^version\s*=\s*\"([^\"]+)\"",
            cargo.read_text(encoding="utf-8"),
            re.MULTILINE | re.DOTALL,
        )
        if match:
            versions["Cargo.toml (workspace.package.version)"] = match.group(1)
        else:
            report.add("Cargo.toml", "找不到 workspace.package.version")
    for rel_path, key in (
        ("extension/public/manifest.json", "version"),
        ("extension/package.json", "version"),
        ("skills/fullfold/version.json", "version"),
    ):
        path = ROOT / rel_path
        if not path.is_file():
            report.add(rel_path, "文件缺失")
            continue
        try:
            data = json.loads(path.read_text(encoding="utf-8"))
        except json.JSONDecodeError as exc:
            report.add(rel_path, f"JSON 解析失败：{exc}")
            continue
        value = data.get(key)
        if not isinstance(value, str):
            report.add(rel_path, f"缺少 {key} 字段")
            continue
        versions[rel_path] = value
    for where, version in versions.items():
        if not semver_ok(version):
            report.add(where, f"版本号不是合法 semver：{version}")
    return len(files)


def check_tag(report: Report, tag: str) -> None:
    if not tag.startswith("v") or not semver_ok(tag[1:]):
        report.add("--tag", f"tag 必须是 v<semver> 形式：{tag}")
        return
    cargo = ROOT / "Cargo.toml"
    match = re.search(
        r"^\[workspace\.package\][^\[]*?^version\s*=\s*\"([^\"]+)\"",
        cargo.read_text(encoding="utf-8"),
        re.MULTILINE | re.DOTALL,
    )
    if not match:
        report.add("Cargo.toml", "找不到 workspace.package.version")
        return
    if not tag_matches(match.group(1), tag):
        report.add(
            "Cargo.toml",
            f"workspace.package.version={match.group(1)} 与发布 tag {tag} 不一致",
        )


# ---------------------------------------------------------------- 自测


def self_test() -> int:
    cases: list[tuple[str, bool, bool]] = []

    def expect(name: str, ok: bool, detail: str = "") -> None:
        cases.append((name, ok, detail))

    def has(fn, sample: str) -> bool:  # type: ignore[no-untyped-def]
        return bool(fn(sample))

    good_win = "C:" + "\\Users\\" + "alice" + "\\Desktop"
    good_win2 = "C:" + "/Users/" + "Alice Smith" + "/Pictures"
    bad_win = "C:" + "\\Users\\" + "natalia" + "\\Desktop"
    good_unix = "/home/" + "runner" + "/work"
    bad_unix = "/Users/" + "lzjin" + "/code"
    expect("放行匿名 Windows 路径", not has(check_personal_paths, good_win))
    expect("放行含空格的匿名路径", not has(check_personal_paths, good_win2))
    expect("拦截真实 Windows 用户名", has(check_personal_paths, bad_win))
    expect("放行 CI 用户目录", not has(check_personal_paths, good_unix))
    expect("拦截真实 macOS 用户名", has(check_personal_paths, bad_unix))
    expect(
        "拦截个人临时目录",
        has(check_personal_paths, WIN_TEMP + "\\evidence"),
    )
    expect("拦截私有工作目录", has(check_personal_paths, "D:/" + PERSONAL_DIR + "/x"))
    expect("拦截个人化命名", has(check_fullstop, "Full" + " stop"))
    expect("放行普通文本", not has(check_fullstop, "fullscreen"))

    expect("拦截 OpenAI 风格密钥", has(check_secrets, "sk-" + "a" * 24))
    expect("拦截 GitHub Token", has(check_secrets, "ghp_" + "b" * 24))
    expect("拦截私钥块", has(check_secrets, "-----BEGIN " + "RSA PRIVATE KEY-----"))
    expect("拦截私人协作域名", has(check_secrets, "https://" + "feishu" + ".cn/docx/x"))
    expect("放行普通 URL", not has(check_secrets, "https://github.com/x/y"))

    expect("拦截内部报告目录", bool(check_forbidden_path("reports/x.md")))
    expect("拦截过期契约", bool(check_forbidden_path("docs/CONTRACT-v1.md")))
    expect("拦截参考素材目录", bool(check_forbidden_path("docs/reference/a.png")))
    expect("拦截 patch 文件", bool(check_forbidden_path("fix.patch")))
    expect("拦截 .env", bool(check_forbidden_path(".env")))
    expect("拦截扩展产物", bool(check_forbidden_path("extension/dist/x.js")))
    expect("放行正常文档", not check_forbidden_path("docs/CORE-API.md"))

    expect("semver 合法", semver_ok("1.2.3"))
    expect("semver 预发布合法", semver_ok("1.2.3-beta.1"))
    expect("semver 拒绝 v 前缀", not semver_ok("v1.2.3"))
    expect("semver 拒绝两段", not semver_ok("1.2"))
    expect("tag 匹配版本", tag_matches("0.0.2", "v0.0.2"))
    expect("tag 不匹配版本", not tag_matches("0.0.3", "v0.0.2"))

    expect("文档同步判定", same_bytes(b"a", b"a") and not same_bytes(b"a", b"b"))
    expect(
        "大文件阈值",
        (2 * 1024 * 1024 > MAX_FILE_BYTES) and not (100 * 1024 > MAX_FILE_BYTES),
    )

    failed = [name for name, ok, _ in cases if not ok]
    for name, ok, _ in cases:
        print(("✓ " if ok else "✗ ") + name)
    if failed:
        print(f"\n自测失败：{len(failed)} 项未通过", file=sys.stderr)
        return 1
    print(f"\n自测通过：{len(cases)} 项规则正反用例。")
    return 0


# ---------------------------------------------------------------- 入口


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="Fullfold 仓库卫生门禁")
    parser.add_argument("--tag", help="发布 tag（vX.Y.Z），校验 workspace 版本一致")
    parser.add_argument("--self-test", action="store_true", help="只跑规则自测")
    args = parser.parse_args(argv)

    if args.self_test:
        return self_test()

    report = Report()
    scanned = scan(report)
    if args.tag:
        check_tag(report, args.tag)
    return report.dump(scanned)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
