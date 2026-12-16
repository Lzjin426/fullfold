#!/usr/bin/env python3
"""浏览器插件版本门禁（纯 Python 3 标准库，三端通用）。

插件独立编号：只有正式发版才能递增，日常开发与内部构建保持已发布版本。
版本核对不只比较两个文件相同，而是同时核对多个独立来源与发布策略：

  - extension/public/manifest.json 的 `version`（浏览器读取的纯数字版本）
  - extension/package.json 的 `version`（npm 元数据）
  - extension/package-lock.json 根版本与 packages[""].version（锁文件元数据）
  - release/extension-version.json 的 `published_version`（已公开发布基线）

规则：
  - 所有版本号必须是「数字.数字.数字」三段式，源 manifest 不得写 version_name；
  - 源码版本只能是已发布基线（当前 0.2.7），或正式发版时恰好 patch +1（0.2.8）；
    跳号（0.2.9 / 0.2.10）、降级或改主/次版本一律拦下；
  - release 模式只允许「已发布基线恰好 patch +1」（0.2.8）：源码仍是已发布基线
    （0.2.7）时拒绝，避免把未发布的开发改动按旧号打正式包；仅桌面端发版走桌面
    独立入口，不必也不应给扩展改号；
  - 开发构建产物 dist/manifest.json 必须带
    `version_name = <版本>-dev+[g<sha>[.dirty].]c<8位内容指纹>`（无 git 时仍带 c<指纹>），
    version 仍是纯数字；
  - 正式产物不得带 version_name 等开发标记，版本必须是待发布的下一号；开发包默认带
    开发后缀，正式打包拒绝开发产物。

用法：
  python3 scripts/extension_version.py
  python3 scripts/extension_version.py --mode release
  python3 scripts/extension_version.py --source-state   # 仅输出 published | pending-release
  python3 scripts/extension_version.py --mode dev --require-published --check-dist extension/dist
  python3 scripts/extension_version.py --mode release --check-dist extension/dist --check-zip out.zip
  python3 scripts/extension_version.py --self-test   # 只跑规则正反自测

退出码：0 一致且合规，1 有漂移、跳号或产物标记不合规。
"""

from __future__ import annotations

import argparse
import json
import re
import sys
import tempfile
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

MANIFEST_PATH = "extension/public/manifest.json"
PACKAGE_PATH = "extension/package.json"
LOCK_PATH = "extension/package-lock.json"
POLICY_PATH = "release/extension-version.json"
VERSION_RE = re.compile(r"^\d+\.\d+\.\d+$")
ZIP_MANIFEST_MEMBER = "fullfold-extension/manifest.json"


class VersionError(Exception):
    """版本号缺失、格式不对或来源不一致。"""


def parse_json(text: str, path: str) -> dict:
    try:
        data = json.loads(text)
    except json.JSONDecodeError as error:
        raise VersionError(f"{path} 不是合法 JSON：{error}") from error
    if not isinstance(data, dict):
        raise VersionError(f"{path} 顶层必须是对象")
    return data


def read_version_field(text: str, path: str, key: str = "version") -> str:
    data = parse_json(text, path)
    version = data.get(key)
    if not isinstance(version, str) or not version.strip():
        raise VersionError(f"{path} 缺少字符串字段 {key}")
    version = version.strip()
    if not VERSION_RE.match(version):
        raise VersionError(f"{path} 的 {key} = {version!r} 不是「数字.数字.数字」三段式")
    return version


def read_lock_versions(text: str) -> tuple[str, str]:
    data = parse_json(text, LOCK_PATH)
    root = data.get("version")
    packages = data.get("packages")
    nested = packages.get("") if isinstance(packages, dict) else None
    nested_version = nested.get("version") if isinstance(nested, dict) else None
    for label, value in (("version", root), ('packages[""].version', nested_version)):
        if not isinstance(value, str) or not value.strip():
            raise VersionError(f"{LOCK_PATH} 缺少字符串字段 {label}")
        if not VERSION_RE.match(value.strip()):
            raise VersionError(f"{LOCK_PATH} 的 {label} = {value!r} 不是「数字.数字.数字」三段式")
    return str(root).strip(), str(nested_version).strip()


def read_published_version(text: str) -> str:
    data = parse_json(text, POLICY_PATH)
    published = data.get("published_version")
    if not isinstance(published, str) or not published.strip():
        raise VersionError(f"{POLICY_PATH} 缺少字符串字段 published_version")
    published = published.strip()
    if not VERSION_RE.match(published):
        raise VersionError(f"{POLICY_PATH} 的 published_version = {published!r} 不是三段式")
    return published


def next_patch_version(published: str) -> str:
    major, minor, patch = (int(part) for part in published.split("."))
    return f"{major}.{minor}.{patch + 1}"


def policy_state(version: str, published: str) -> tuple[str | None, str | None]:
    """返回 (状态, 问题)。状态为 published 或 pending-release。"""
    if not VERSION_RE.match(published):
        return None, f"已发布基线版本 {published!r} 不是三段式"
    if not VERSION_RE.match(version):
        return None, f"当前版本 {version!r} 不是三段式"
    allowed_next = next_patch_version(published)
    if version == published:
        return "published", None
    if version == allowed_next:
        return "pending-release", None
    return (
        None,
        f"扩展版本 {version} 不合规：已发布基线是 {published}，"
        f"只有明确正式发版才可 patch +1 到 {allowed_next}（禁止跳号/降级/改主/次版本）",
    )


def check(files: dict[str, str], verbose: bool = True) -> list[str]:
    versions: dict[str, str] = {}
    problems: list[str] = []
    manifest_data: dict | None = None
    for path, text in files.items():
        try:
            if path == LOCK_PATH:
                root, nested = read_lock_versions(text)
                versions[f"{LOCK_PATH} (version)"] = root
                versions[f'{LOCK_PATH} (packages[""])'] = nested
            elif path == POLICY_PATH:
                versions[f"{POLICY_PATH} (published_version)"] = read_published_version(text)
            else:
                versions[path] = read_version_field(text, path)
                if path == MANIFEST_PATH:
                    manifest_data = parse_json(text, path)
        except VersionError as error:
            problems.append(str(error))

    if manifest_data is not None and "version_name" in manifest_data:
        problems.append(
            f"{MANIFEST_PATH} 不得包含 version_name：开发标记只在构建产物 dist/manifest.json 注入，"
            "防止带进正式包"
        )

    if problems:
        return problems

    source_keys = [MANIFEST_PATH, PACKAGE_PATH, f"{LOCK_PATH} (version)", f'{LOCK_PATH} (packages[""])']
    source_versions = {key: versions[key] for key in source_keys}
    if len(set(source_versions.values())) != 1:
        return [
            "扩展版本来源不一致：\n"
            + "\n".join(f"    {path} = {version}" for path, version in source_versions.items())
            + "\n  manifest.json / package.json / package-lock.json 三处必须同步。"
        ]

    current = versions[MANIFEST_PATH]
    published = versions[f"{POLICY_PATH} (published_version)"]
    state, problem = policy_state(current, published)
    if problem:
        return [problem]
    if verbose:
        if state == "pending-release":
            print(
                f"  ✓ 插件版本 {current}（已发布基线 {published}，恰好 patch +1；"
                "仅正式发版可使用，开发打包会拒绝）"
            )
        else:
            print(
                f"  ✓ 插件版本 {current} "
                f"[{MANIFEST_PATH} = {PACKAGE_PATH} = {LOCK_PATH}，已发布基线 {published}]"
            )
    return []


def dev_version_name_re(version: str) -> re.Pattern[str]:
    return re.compile(
        rf"^{re.escape(version)}-dev\+(?:g[0-9a-f]+(?:\.dirty)?\.)?c[0-9a-f]{{8}}$"
    )


def validate_built_manifest(
    built: dict,
    source: dict,
    mode: str,
    require_published: bool = False,
) -> list[str]:
    """校验构建产物 manifest：开发带后缀、正式无开发标记，且版本数字与来源一致。"""
    problems: list[str] = []
    source_version = source.get("version")
    published = source.get("published")
    built_version = built.get("version")
    if not isinstance(built_version, str) or not VERSION_RE.match(built_version.strip()):
        problems.append(f"构建产物 version = {built_version!r} 不是纯数字三段式")
        return problems
    built_version = built_version.strip()
    if built_version != source_version:
        problems.append(f"构建产物版本 {built_version} 与源清单版本 {source_version} 不一致")
    version_name = built.get("version_name")
    if mode == "release":
        if "version_name" in built:
            problems.append(
                f"正式产物不得带开发标记：manifest.json 出现 version_name = {version_name!r}"
            )
        if not isinstance(published, str) or not VERSION_RE.match(published.strip()):
            problems.append(f"正式产物校验缺少合法的已发布基线 {published!r}")
        else:
            state, policy_problem = policy_state(built_version, published.strip())
            if state != "pending-release":
                if state == "published":
                    problems.append(
                        f"正式发版扩展版本不得沿用已发布基线 {published}（当前 {built_version}）："
                        f"必须先将源码 patch +1 到 {next_patch_version(published)}；"
                        "若仅发布桌面端请走桌面独立入口，不要打包扩展"
                    )
                else:
                    problems.append(f"正式产物版本不合规：{policy_problem}")
    else:
        if not isinstance(version_name, str) or not version_name.strip():
            problems.append(
                "开发构建产物缺少 version_name"
                "（预期 <版本>-dev+[g<sha>[.dirty].]c<8位内容指纹>）"
            )
        elif not dev_version_name_re(built_version).match(version_name.strip()):
            problems.append(
                f"开发构建产物 version_name = {version_name!r} 不符合 "
                f"{built_version}-dev+[g<sha>[.dirty].]c<8位内容指纹>"
            )
        if require_published and built_version != published:
            problems.append(
                f"普通开发打包只允许已发布基线 {published}（当前源码为 {built_version}）："
                "日常开发不升号，只有正式发版才递增"
            )
    return problems


def read_zip_manifest(zip_path: str) -> tuple[dict | None, list[str]]:
    try:
        with zipfile.ZipFile(zip_path) as archive:
            names = set(archive.namelist())
            if ZIP_MANIFEST_MEMBER not in names:
                return None, [f"{zip_path} 缺少 {ZIP_MANIFEST_MEMBER}"]
            raw = archive.read(ZIP_MANIFEST_MEMBER).decode("utf-8")
    except (OSError, zipfile.BadZipFile, UnicodeDecodeError) as error:
        return None, [f"无法读取 zip 清单 {zip_path}：{error}"]
    try:
        data = parse_json(raw, f"{zip_path}:{ZIP_MANIFEST_MEMBER}")
    except VersionError as error:
        return None, [str(error)]
    return data, []


def self_test() -> int:
    """用合成内容验证一致、漂移、跳号、开发/正式产物标记与 zip 校验。"""

    def snapshot(
        manifest: str,
        package: str,
        lock: str | None = None,
        published: str = "0.2.7",
        version_name: str | None = None,
    ) -> dict[str, str]:
        lock_version = package if lock is None else lock
        manifest_obj: dict = {"manifest_version": 3, "version": manifest}
        if version_name is not None:
            manifest_obj["version_name"] = version_name
        return {
            MANIFEST_PATH: json.dumps(manifest_obj),
            PACKAGE_PATH: json.dumps({"name": "x", "version": package}),
            LOCK_PATH: json.dumps(
                {
                    "name": "x",
                    "version": lock_version,
                    "packages": {"": {"name": "x", "version": lock_version}},
                }
            ),
            POLICY_PATH: json.dumps({"published_version": published}),
        }

    failures: list[str] = []
    if check(snapshot("0.2.7", "0.2.7"), verbose=False):
        failures.append("三处一致且等于已发布基线时不应报错")
    pending_problems = check(snapshot("0.2.8", "0.2.8"), verbose=False)
    if pending_problems:
        failures.append(f"正式发版恰好 +1 应通过：{pending_problems}")
    for bad, label in (("0.2.9", "跳号 +2"), ("0.2.10", "内部误升号 +3")):
        problems = check(snapshot(bad, bad), verbose=False)
        if not any("只有明确正式发版" in problem for problem in problems):
            failures.append(f"{label}（{bad}）没有报错")
    drifted = check(snapshot("0.2.7", "0.2.8"), verbose=False)
    if not any("不一致" in problem for problem in drifted):
        failures.append("manifest 与 package.json 漂移时没有报错")
    lock_drift = check(snapshot("0.2.7", "0.2.7", lock="0.2.6"), verbose=False)
    if not any("不一致" in problem for problem in lock_drift):
        failures.append("package-lock.json 漂移时没有报错")
    leaked = check(snapshot("0.2.7", "0.2.7", version_name="0.2.7-dev+gabc"), verbose=False)
    if not any("不得包含 version_name" in problem for problem in leaked):
        failures.append("源清单写 version_name 时没有报错")
    bad_format = check(snapshot("0.2", "0.2"), verbose=False)
    if not any("三段式" in problem for problem in bad_format):
        failures.append("非三段式版本号没有报错")
    bad_policy = check(snapshot("0.2.7", "0.2.7", published="0.2.x"), verbose=False)
    if not bad_policy:
        failures.append("已发布基线格式错误时没有报错")

    source = {"version": "0.2.7", "published": "0.2.7"}
    release_source = {"version": "0.2.8", "published": "0.2.7"}
    dev_ok = {
        "manifest_version": 3,
        "version": "0.2.7",
        "version_name": "0.2.7-dev+gabc1234.dirty.c1234abcd",
    }
    release_ok = {"manifest_version": 3, "version": "0.2.8"}
    if validate_built_manifest(dev_ok, source, "dev"):
        failures.append("合法开发产物不应报错")
    if validate_built_manifest(release_ok, release_source, "release"):
        failures.append("合法正式产物（下一号 0.2.8）不应报错")
    if not validate_built_manifest(
        {"manifest_version": 3, "version": "0.2.7"}, source, "release"
    ):
        failures.append("正式产物沿用已发布旧号 0.2.7 时应报错")
    if not validate_built_manifest({"version": "0.2.7"}, source, "dev"):
        failures.append("开发产物缺少 version_name 时应报错")
    for marker in ("0.2.8-dev", "0.2.8-dev+gabc1234.dirty.c1234abcd"):
        if not validate_built_manifest({**release_ok, "version_name": marker}, release_source, "release"):
            failures.append(f"正式产物带开发标记 {marker} 时应报错")
    if validate_built_manifest(
        {"manifest_version": 3, "version": "0.2.7", "version_name": "0.2.7-dev+c1234abcd"},
        source,
        "dev",
        require_published=False,
    ):
        failures.append("无 git 开发产物 0.2.7-dev+c<指纹> 应通过")
    if not validate_built_manifest(
        {"manifest_version": 3, "version": "0.2.7", "version_name": "0.2.7-dev"},
        source,
        "dev",
        require_published=False,
    ):
        failures.append("无内容指纹的 0.2.7-dev 应被拒绝")
    if not validate_built_manifest(
        {
            "manifest_version": 3,
            "version": "0.2.7",
            "version_name": "0.2.7-dev+gabc1234.dirty.c1234",
        },
        source,
        "dev",
        require_published=False,
    ):
        failures.append("短于 8 位的指纹应被拒绝")
    if not validate_built_manifest(
        {"version": "0.2.10"},
        {"version": "0.2.10", "published": "0.2.7"},
        "release",
    ):
        failures.append("跳号 0.2.10 正式产物应被拒绝")
    if not validate_built_manifest(
        {"version": "0.2.9"},
        {"version": "0.2.9", "published": "0.2.7"},
        "release",
    ):
        failures.append("跳号 0.2.9 正式产物应被拒绝")
    if not validate_built_manifest(
        {"manifest_version": 3, "version": "0.2.8", "version_name": "0.2.8-dev"},
        {"version": "0.2.8", "published": "0.2.7"},
        "dev",
        require_published=True,
    ):
        failures.append("开发打包拒绝待发布 0.2.8 的检查失效")
    if not validate_built_manifest(
        {"manifest_version": 3, "version": "0.2.8", "version_name": "0.2.8-dev+c1234abcd"},
        release_source,
        "release",
    ):
        failures.append("正式产物带开发标记 0.2.8-dev+c1234abcd 时应报错")

    with tempfile.TemporaryDirectory() as tmp:
        zip_path = Path(tmp) / "ext.zip"
        with zipfile.ZipFile(zip_path, "w") as archive:
            archive.writestr(ZIP_MANIFEST_MEMBER, json.dumps(dev_ok))
        data, problems = read_zip_manifest(str(zip_path))
        if problems or data != dev_ok:
            failures.append("zip 内开发清单读取失败")
        if not validate_built_manifest(data or {}, source, "release"):
            failures.append("zip 内带开发标记的清单应被正式模式拒绝")

    if failures:
        print("✗ 插件版本门禁自测失败：", file=sys.stderr)
        for failure in failures:
            print(f"  - {failure}", file=sys.stderr)
        return 1
    print("✅ 插件版本门禁自测通过")
    return 0


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="浏览器插件版本门禁")
    parser.add_argument("--self-test", action="store_true", help="只跑规则自测")
    parser.add_argument("--mode", choices=("dev", "release"), default="dev")
    parser.add_argument(
        "--source-state",
        action="store_true",
        help="只校验源码并输出 published | pending-release（供发布入口决定是否打扩展包）",
    )
    parser.add_argument("--release", action="store_true", help="等价 --mode release")
    parser.add_argument(
        "--require-published",
        action="store_true",
        help="要求当前源码版本等于已发布基线（普通开发打包使用）",
    )
    parser.add_argument("--check-dist", metavar="DIR", help="校验构建产物目录的 manifest.json")
    parser.add_argument("--check-zip", metavar="ZIP", help="校验 zip 内插件 manifest")
    parser.add_argument("--dist", metavar="DIR", help="配合 --check-zip 要求 zip 清单与 dist 一致")
    args = parser.parse_args(argv)

    if args.self_test:
        return self_test()

    mode = "release" if args.release else args.mode
    files: dict[str, str] = {}
    try:
        for path in (MANIFEST_PATH, PACKAGE_PATH, LOCK_PATH, POLICY_PATH):
            full = ROOT / path
            if not full.is_file():
                raise VersionError(f"找不到文件：{path}")
            files[path] = full.read_text(encoding="utf-8")
    except (VersionError, OSError) as error:
        print(f"✗ {error}", file=sys.stderr)
        return 1

    if args.source_state:
        problems = check(files, verbose=False)
        if problems:
            print("\n✗ 插件版本检查失败：", file=sys.stderr)
            for problem in problems:
                print(f"  - {problem}", file=sys.stderr)
            return 1
        source_manifest = parse_json(files[MANIFEST_PATH], MANIFEST_PATH)
        published = read_published_version(files[POLICY_PATH])
        state, problem = policy_state(source_manifest["version"].strip(), published)
        if problem or state is None:
            print(f"✗ 插件版本状态不合规：{problem}", file=sys.stderr)
            return 1
        print(state)
        return 0

    print(
        "浏览器插件版本检查（manifest.json / package.json / package-lock.json / "
        "已发布基线必须一致且不跳号）"
    )
    problems = check(files)
    if problems:
        print("\n✗ 插件版本检查失败：", file=sys.stderr)
        for problem in problems:
            print(f"  - {problem}", file=sys.stderr)
        return 1

    source_manifest = parse_json(files[MANIFEST_PATH], MANIFEST_PATH)
    published = read_published_version(files[POLICY_PATH])
    source_state = {"version": source_manifest["version"].strip(), "published": published}
    if args.require_published and source_state["version"] != published:
        print(
            f"\n✗ 普通开发打包只允许已发布基线 {published}（当前源码为 {source_state['version']}）："
            "日常开发不升号，只有正式发版才递增",
            file=sys.stderr,
        )
        return 1
    if mode == "release":
        if args.require_published:
            print(
                "\n✗ --mode release 与 --require-published 冲突：正式发版必须使用待发布下一号，"
                "不能停留在已发布基线",
                file=sys.stderr,
            )
            return 1
        next_version = next_patch_version(published)
        if source_state["version"] != next_version:
            print(
                f"\n✗ 正式发版扩展版本必须是已发布基线 {published} 的下一号 {next_version}"
                f"（当前源码为 {source_state['version']}）：不得沿用旧号打包未发布改动；"
                "仅发布桌面端请走桌面独立入口，不需要给扩展升号",
                file=sys.stderr,
            )
            return 1

    if args.check_dist:
        dist_manifest_path = Path(args.check_dist) / "manifest.json"
        try:
            dist_manifest = parse_json(
                dist_manifest_path.read_text(encoding="utf-8"), str(dist_manifest_path)
            )
        except (OSError, VersionError) as error:
            print(f"\n✗ 无法读取构建产物 {dist_manifest_path}：{error}", file=sys.stderr)
            return 1
        problems = validate_built_manifest(
            dist_manifest, source_state, mode, require_published=args.require_published
        )
        if problems:
            print(f"\n✗ 构建产物检查失败（mode={mode}）：", file=sys.stderr)
            for problem in problems:
                print(f"  - {problem}", file=sys.stderr)
            return 1
        marker = dist_manifest.get("version_name", "<无 version_name>")
        print(f"  ✓ 构建产物 {dist_manifest_path}：version={dist_manifest['version']}，version_name={marker}")

    if args.check_zip:
        zip_manifest, problems = read_zip_manifest(args.check_zip)
        if zip_manifest is None:
            print(f"\n✗ zip 检查失败：", file=sys.stderr)
            for problem in problems:
                print(f"  - {problem}", file=sys.stderr)
            return 1
        problems = validate_built_manifest(
            zip_manifest, source_state, mode, require_published=args.require_published
        )
        if problems:
            print(f"\n✗ zip 产物检查失败（mode={mode}）：", file=sys.stderr)
            for problem in problems:
                print(f"  - {problem}", file=sys.stderr)
            return 1
        if args.dist:
            dist_manifest_path = Path(args.dist) / "manifest.json"
            try:
                dist_manifest = parse_json(
                    dist_manifest_path.read_text(encoding="utf-8"), str(dist_manifest_path)
                )
            except (OSError, VersionError) as error:
                print(f"\n✗ 无法读取构建产物 {dist_manifest_path}：{error}", file=sys.stderr)
                return 1
            if zip_manifest != dist_manifest:
                print(
                    f"\n✗ zip 内清单与 {dist_manifest_path} 不一致，拒绝发布/交付",
                    file=sys.stderr,
                )
                return 1
        print(f"  ✓ zip 产物 {args.check_zip}：manifest 校验通过（mode={mode}）")

    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
