#!/usr/bin/env python3
"""浏览器插件版本一致性门禁（纯 Python 3 标准库，三端通用）。

插件版本独立编号：只有插件真的改了才升版本（桌面端设置页据此提醒旧版插件）。
版本号写在两处，任何改动都必须保持一致，否则这里报红：

  - extension/public/manifest.json 的 `version`（浏览器读取的清单版本）
  - extension/package.json 的 `version`（构建与 npm 元数据）

同时要求是「数字.数字.数字」三段式：桌面端按三段做新旧比较，别的写法会
让比较退化成不提示，所以在门禁里直接拦下。

用法：
  python3 scripts/extension_version.py
  python3 scripts/extension_version.py --self-test   # 只跑规则自测

退出码：0 一致，1 有漂移或格式不对。
"""

from __future__ import annotations

import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

MANIFEST_PATH = "extension/public/manifest.json"
PACKAGE_PATH = "extension/package.json"
VERSION_RE = re.compile(r"^\d+\.\d+\.\d+$")


class VersionError(Exception):
    """版本号缺失、格式不对或两处不一致。"""


def read_version(text: str, path: str) -> str:
    try:
        data = json.loads(text)
    except json.JSONDecodeError as error:
        raise VersionError(f"{path} 不是合法 JSON：{error}") from error
    version = data.get("version")
    if not isinstance(version, str) or not version.strip():
        raise VersionError(f"{path} 缺少字符串字段 version")
    version = version.strip()
    if not VERSION_RE.match(version):
        raise VersionError(f"{path} 的版本号 {version!r} 不是「数字.数字.数字」三段式")
    return version


def check(files: dict[str, str], verbose: bool = True) -> list[str]:
    versions: dict[str, str] = {}
    problems: list[str] = []
    for path, text in files.items():
        try:
            versions[path] = read_version(text, path)
        except VersionError as error:
            problems.append(str(error))
    if len(versions) == len(files):
        unique = set(versions.values())
        if len(unique) == 1:
            if verbose:
                version = next(iter(unique))
                print(f"  ✓ 插件版本 {version}  [{MANIFEST_PATH} = {PACKAGE_PATH}]")
        else:
            problems.append(
                "插件版本不一致：\n"
                + "\n".join(f"    {path} = {version}" for path, version in versions.items())
                + "\n  升插件版本时两处必须同步改（scripts/check.py 会核对）。"
            )
    return problems


def self_test() -> int:
    """用合成内容验证一致、漂移与格式检查，不读真实文件。"""

    def snapshot(manifest: str, package: str) -> dict[str, str]:
        return {
            MANIFEST_PATH: json.dumps({"manifest_version": 3, "version": manifest}),
            PACKAGE_PATH: json.dumps({"name": "x", "version": package}),
        }

    failures: list[str] = []
    if check(snapshot("0.2.1", "0.2.1"), verbose=False):
        failures.append("两处一致时不应报错")
    drifted = check(snapshot("0.2.1", "0.2.0"), verbose=False)
    if not any("不一致" in problem for problem in drifted):
        failures.append("两处不一致时没有报错")
    bad = check(snapshot("0.2", "0.2"), verbose=False)
    if not any("三段式" in problem for problem in bad):
        failures.append("非三段式版本号没有报错")
    if failures:
        print("✗ 插件版本门禁自测失败：", file=sys.stderr)
        for failure in failures:
            print(f"  - {failure}", file=sys.stderr)
        return 1
    print("✅ 插件版本门禁自测通过")
    return 0


def main(argv: list[str]) -> int:
    if "--self-test" in argv:
        return self_test()
    files: dict[str, str] = {}
    try:
        for path in (MANIFEST_PATH, PACKAGE_PATH):
            full = ROOT / path
            if not full.is_file():
                raise VersionError(f"找不到文件：{path}")
            files[path] = full.read_text(encoding="utf-8")
    except (VersionError, OSError) as error:
        print(f"✗ {error}", file=sys.stderr)
        return 1
    print("浏览器插件版本一致性检查（manifest.json 与 package.json 必须同步）")
    problems = check(files)
    if problems:
        print("\n✗ 插件版本检查失败：", file=sys.stderr)
        for problem in problems:
            print(f"  - {problem}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
