#!/usr/bin/env python3
"""生成 / 校验 `THIRD_PARTY.md`（第三方组件与许可清单）。

数据来源全部是本地已解析的结果，不调用远端服务、不重新解析版本：
  - `cargo metadata --locked --format-version 1`（Rust 依赖图；要求本机 Cargo.lock 完整，
    依赖已解析过，`--locked` 不允许改锁文件）
  - `extension/package-lock.json`（浏览器扩展的运行时依赖）
首次运行前请确保 `cargo metadata --locked` 能成功（依赖已下载或本地有缓存）。

用法：
  python3 scripts/licences.py           # 重新生成 THIRD_PARTY.md
  python3 scripts/licences.py --check   # 校验当前文件是否与锁文件一致（CI 用）

退出码：0 通过，1 需要更新，2 环境问题（缺 cargo / 解析失败）。
"""

from __future__ import annotations

import argparse
import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TARGET = ROOT / "THIRD_PARTY.md"
HEADER = (
    "# 第三方组件与许可\n\n"
    "本文件由 `python scripts/licences.py` 依据 `Cargo.lock` 与 "
    "`extension/package-lock.json` 自动生成，**请勿手改**；"
    "升级依赖后重新生成并随提交一起更新。\n\n"
)


def cargo_dependencies() -> list[dict[str, str]]:
    """Rust 依赖（排除本仓库自己的 workspace 包）。"""
    try:
        out = subprocess.run(
            ["cargo", "metadata", "--locked", "--format-version", "1"],
            cwd=ROOT,
            capture_output=True,
            check=True,
        ).stdout
    except (OSError, subprocess.CalledProcessError) as exc:
        print(f"cargo metadata 失败：{exc}", file=sys.stderr)
        raise SystemExit(2)
    data = json.loads(out)
    workspace = set(data["workspace_members"])
    rows: list[dict[str, str]] = []
    for pkg in data["packages"]:
        if pkg["id"] in workspace:
            continue
        license_name = pkg.get("license") or (
            f"见 {pkg['license_file'].replace(chr(92), '/')}"
            if pkg.get("license_file")
            else "未声明"
        )
        rows.append(
            {
                "name": pkg["name"],
                "version": pkg["version"],
                "license": license_name,
                "repo": pkg.get("repository") or "",
            }
        )
    rows.sort(key=lambda row: (row["name"].lower(), row["version"]))
    return rows


def node_dependencies() -> list[dict[str, str]]:
    """扩展的运行时依赖（不含只在开发/构建期使用的包）。"""
    lock_path = ROOT / "extension" / "package-lock.json"
    if not lock_path.is_file():
        print("缺少 extension/package-lock.json", file=sys.stderr)
        raise SystemExit(2)
    data = json.loads(lock_path.read_text(encoding="utf-8"))
    packages = data.get("packages") or {}
    seen: set[tuple[str, str]] = set()
    rows: list[dict[str, str]] = []
    for key, meta in packages.items():
        if not key or "node_modules/" not in key:
            continue
        if meta.get("dev") or not meta.get("version"):
            continue
        name = key.rsplit("node_modules/", 1)[-1]
        version = meta["version"]
        if (name, version) in seen:
            continue
        seen.add((name, version))
        rows.append(
            {
                "name": name,
                "version": version,
                "license": meta.get("license") or "未声明",
                "repo": (meta.get("resolved") or "").split("#", 1)[0],
            }
        )
    rows.sort(key=lambda row: (row["name"].lower(), row["version"]))
    return rows


def table(rows: list[dict[str, str]]) -> str:
    lines = ["| 组件 | 版本 | 许可证 | 来源 |", "|---|---|---|---|"]
    for row in rows:
        repo = row["repo"].replace("|", "\\|")
        lines.append(f"| `{row['name']}` | {row['version']} | {row['license']} | {repo} |")
    return "\n".join(lines)


def render() -> str:
    rust = cargo_dependencies()
    node = node_dependencies()
    parts = [
        HEADER,
        "## Rust 依赖\n\n",
        f"共 {len(rust)} 个 crate（`cargo metadata --locked`，包含构建期依赖）。\n\n",
        table(rust),
        "\n\n## 浏览器扩展依赖\n\n",
        f"共 {len(node)} 个运行时包（`extension/package-lock.json`；"
        "只在开发/构建期使用的包未列出）。\n\n",
        table(node),
        "\n\n## 随应用分发的字体与素材\n\n",
        "- **KaTeX 字体**：`crates/app/assets/fonts/katex/` 下 21 个 TTF，"
        "来自 [KaTeX](https://katex.org/)，MIT License（字体部分遵循 SIL OFL 1.1）。\n"
        "- **应用图标**：`assets/icons/`，本项目自有素材。\n"
        "- **界面截图**：`docs/images/`，本项目自有截图（用合成演示库生成）。\n\n",
        "## 更新方式\n\n",
        "```sh\n"
        "python scripts/licences.py          # 重新生成\n"
        "python scripts/licences.py --check  # CI 校验\n"
        "```\n",
    ]
    return "".join(parts).replace("\r\n", "\n")


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="生成 / 校验 THIRD_PARTY.md")
    parser.add_argument("--check", action="store_true", help="只校验，不写文件")
    args = parser.parse_args(argv)

    content = render()
    if not content.endswith("\n"):
        content += "\n"

    if args.check:
        if not TARGET.is_file():
            print("THIRD_PARTY.md 不存在，请运行：python scripts/licences.py", file=sys.stderr)
            return 1
        current = TARGET.read_text(encoding="utf-8").replace("\r\n", "\n")
        if current != content:
            print(
                "THIRD_PARTY.md 与锁文件不一致，请运行：python scripts/licences.py",
                file=sys.stderr,
            )
            return 1
        print("THIRD_PARTY.md 与锁文件一致。")
        return 0

    TARGET.write_text(content, encoding="utf-8", newline="\n")
    print(f"已写入 {TARGET.relative_to(ROOT)}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
