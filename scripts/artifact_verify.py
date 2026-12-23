#!/usr/bin/env python3
"""本地开发版装包验真：校验打包产物与最新编译产物 SHA-256 完全一致、关键字符串已编入。

防「前端新 / 内核旧」误测旧包：
  1. 复制进 .app（或本地装包目录）的每个可执行文件，SHA-256 必须与刚编译出的产物逐字节一致；
  2. 可选校验关键符号/配置字面量确已打入二进制（先扫原始字节，再回退 `strings` / `nm`）；
  3. 可清理陈旧中间产物（partial / 临时验真回执等），拒绝清理根目录或危险路径。

用法：
  python3 scripts/artifact_verify.py --built target/release/fullfold \
      --bundled "dist/Fullfold Dev.app/Contents/MacOS/fullfold" \
      --built target/release/fullfold-cli \
      --bundled "dist/Fullfold Dev.app/Contents/MacOS/fullfold-cli" \
      --needle fullfold-dev --needle "Fullfold Dev"
  python3 scripts/artifact_verify.py --bundled-only --bundled <最终已 strip 二进制> \
      --needle fullfold-dev --needle "Fullfold Dev"
  python3 scripts/artifact_verify.py --clean <陈旧中间产物路径> [...]
  python3 scripts/artifact_verify.py --self-test

退出码：0 通过，1 验真失败，2 用法/环境错误。
"""

from __future__ import annotations

import argparse
import contextlib
import hashlib
import io
import json
import os
import shutil
import stat
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


class VerifyError(RuntimeError):
    pass


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with Path(path).open("rb") as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def tool_available(name: str) -> bool:
    return shutil.which(name) is not None


def _scan_with_tool(binary: Path, needle: str, tool: str) -> bool | None:
    """用 strings / nm 检查关键字符串或符号；工具不存在返回 None。"""
    exe = shutil.which(tool)
    if not exe:
        return None
    argv = [exe, "-a", str(binary)] if tool == "strings" else [exe, "-a", "--defined-only", str(binary)]
    try:
        result = subprocess.run(argv, capture_output=True, timeout=60, check=False)
    except (OSError, subprocess.TimeoutExpired):
        return None
    if result.returncode != 0:
        # GNU nm 不认 --defined-only 之外的组合时退回普通 nm；仍失败则视为不可判定。
        try:
            result = subprocess.run([exe, str(binary)], capture_output=True, timeout=60, check=False)
        except (OSError, subprocess.TimeoutExpired):
            return None
        if result.returncode != 0:
            return None
    return needle.encode("utf-8", errors="ignore") in result.stdout


def scan_needles(binary: Path, needles: list[str], *, use_tools: bool = True) -> dict:
    """检查关键符号/字符串：原始字节命中即通过；否则依次回退 strings / nm。"""
    data = Path(binary).read_bytes()
    results: list[dict] = []
    for needle in needles:
        raw = needle.encode("utf-8") in data
        method = "bytes" if raw else None
        if not raw and use_tools:
            for tool in ("strings", "nm"):
                found = _scan_with_tool(Path(binary), needle, tool)
                if found:
                    raw = True
                    method = tool
                    break
        results.append({"needle": needle, "found": raw, "method": method})
    missing = [item["needle"] for item in results if not item["found"]]
    return {"ok": not missing, "missing": missing, "results": results}


def clean_stale(paths: list[Path], *, root: Path = ROOT) -> list[str]:
    """清理陈旧中间产物；拒绝根目录、仓库根与父目录。返回已删除路径列表。"""
    removed: list[str] = []
    root_resolved = root.resolve()
    for raw in paths:
        path = Path(raw)
        try:
            resolved = path.resolve()
        except OSError:
            continue
        if resolved == Path(resolved.anchor) or resolved == root_resolved or resolved in root_resolved.parents:
            raise VerifyError(f"拒绝清理危险路径：{path}")
        if not path.exists() and not path.is_symlink():
            continue
        if path.is_symlink() or path.is_file():
            path.unlink()
        else:
            shutil.rmtree(path)
        removed.append(str(path))
    return removed


def verify_binary_pair(
    built: Path | None,
    bundled: Path,
    *,
    needles: list[str] | None = None,
    skip_hash: bool = False,
    require_executable: bool = False,
) -> dict:
    """校验单个二进制对；返回结构化结果（ok / problems / 哈希 / needles）。"""
    problems: list[str] = []
    result: dict = {
        "built": str(built) if built else None,
        "bundled": str(bundled),
        "ok": False,
        "problems": problems,
    }
    if not Path(bundled).is_file():
        problems.append(f"打包产物不存在：{bundled}")
        return result
    bundled_size = Path(bundled).stat().st_size
    if bundled_size <= 0:
        problems.append(f"打包产物为空文件：{bundled}")
    if require_executable and os.name != "nt":
        mode = Path(bundled).stat().st_mode
        if not (mode & (stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)):
            problems.append(f"打包产物缺少可执行权限：{bundled}")
    bundled_hash = sha256_file(bundled) if bundled_size > 0 else None
    result["bundled_sha256"] = bundled_hash
    result["bundled_bytes"] = bundled_size
    if not skip_hash:
        if built is None:
            problems.append("缺少 --built 编译产物路径")
        elif not Path(built).is_file():
            problems.append(f"最新编译产物不存在：{built}")
        else:
            built_hash = sha256_file(built)
            result["built_sha256"] = built_hash
            result["built_bytes"] = Path(built).stat().st_size
            if built_hash != bundled_hash:
                problems.append(
                    "SHA-256 不一致（误测旧包）："
                    f"built={built_hash[:16]}… bundled={bundled_hash[:16] if bundled_hash else '<empty>'}…"
                )
    if needles:
        needle_report = scan_needles(Path(bundled), needles)
        result["needles"] = needle_report
        if not needle_report["ok"]:
            problems.append(f"关键符号/配置未打入二进制：{', '.join(needle_report['missing'])}")
    result["ok"] = not problems
    return result


def verify_many(
    built_paths: list[Path],
    bundled_paths: list[Path],
    *,
    labels: list[str] | None = None,
    needles: list[str] | None = None,
    skip_hash: bool = False,
    bundled_only: bool = False,
    require_executable: bool = False,
) -> dict:
    if bundled_only:
        if built_paths:
            raise VerifyError("--bundled-only 不能与 --built 同时使用")
    elif len(built_paths) != len(bundled_paths):
        raise VerifyError(
            f"--built 与 --bundled 数量必须一致（{len(built_paths)} != {len(bundled_paths)}）；"
            "只校验 bundled（如 strip 后阶段）请用 --bundled-only"
        )
    results: list[dict] = []
    for ix, bundled in enumerate(bundled_paths):
        built = None if (skip_hash or bundled_only) else built_paths[ix]
        label = labels[ix] if labels and ix < len(labels) else Path(bundled).name
        item = verify_binary_pair(
            built,
            bundled,
            needles=needles,
            skip_hash=skip_hash or bundled_only,
            require_executable=require_executable,
        )
        item["label"] = label
        results.append(item)
    return {"ok": all(item["ok"] for item in results) and bool(results), "results": results}


def self_test() -> int:
    cases: list[tuple[str, bool]] = []

    def expect(name: str, ok: bool) -> None:
        cases.append((name, ok))

    with tempfile.TemporaryDirectory(prefix="fullfold-artifact-verify-") as tmp:
        root = Path(tmp)
        built = root / "built-fullfold"
        bundled = root / "bundle" / "fullfold"
        bundled.parent.mkdir(parents=True)
        payload = b"\x7fELF synthetic binary fullfold-dev config Fullfold Dev 47810"
        built.write_bytes(payload)
        bundled.write_bytes(payload)
        shutil.copy2(built, built.with_name("cli"))

        ok = verify_binary_pair(built, bundled, needles=["fullfold-dev", "Fullfold Dev"])
        expect("SHA-256 一致 + 关键字符串存在通过", ok["ok"])

        bundled.write_bytes(payload + b"older")
        stale = verify_binary_pair(built, bundled)
        expect("陈旧旧包 SHA-256 不一致被拦下", not stale["ok"] and any("SHA-256" in p for p in stale["problems"]))
        expect("不一致时报错含两个哈希前缀", any("built=" in p and "bundled=" in p for p in stale["problems"]))

        bundled.write_bytes(payload)
        missing = verify_binary_pair(built, bundled, needles=["MatrixProbeNeverExists"])
        expect("缺少关键符号/配置被拦下", not missing["ok"] and any("未打入" in p for p in missing["problems"]))

        skip_hash = verify_binary_pair(None, bundled, skip_hash=True, needles=["fullfold-dev"])
        expect("--skip-hash 只校验关键字符串通过", skip_hash["ok"])
        skip_missing = verify_binary_pair(None, bundled, skip_hash=True, needles=["never"])
        expect("--skip-hash 缺关键字符串失败", not skip_missing["ok"])

        empty = root / "empty"
        empty.write_bytes(b"")
        expect("空文件失败", not verify_binary_pair(None, empty, skip_hash=True)["ok"])
        expect("缺失文件失败", not verify_binary_pair(built, root / "missing")["ok"])
        expect("built 缺失失败", not verify_binary_pair(root / "missing-built", bundled)["ok"])

        many = verify_many([built, built.with_name("cli")], [bundled, bundled], needles=["fullfold-dev"])
        expect("多二进制对校验通过", many["ok"])
        try:
            verify_many([built], [bundled, bundled])
            expect("数量不一致被拒", False)
        except VerifyError:
            expect("数量不一致被拒", True)

        def run_cli(argv: list[str]) -> tuple[int, str, str]:
            out, err = io.StringIO(), io.StringIO()
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                code = main(argv)
            return code, out.getvalue(), err.getvalue()

        # 回归：旧写法 --skip-hash --bundled 但不传 --built 曾绕过 main 预检后在 verify_many
        # 撞上数量不一致（build_app.sh 夜间 Mac 构建 EXIT=2）。现在必须明确报错并指向 --bundled-only。
        code, _out, err = run_cli(["--skip-hash", "--bundled", str(bundled), "--needle", "fullfold-dev"])
        expect(
            "旧写法 skip-hash 不带 built 明确报数量不一致并要求成对/--bundled-only",
            code == 2 and "数量必须一致" in err and "--bundled-only" in err,
        )
        code, _out, err = run_cli(
            ["--bundled-only", "--bundled", str(bundled), "--needle", "fullfold-dev", "--skip-hash"]
        )
        expect("新契约 --bundled-only 校验关键字符串通过", code == 0)
        code, _out, _err = run_cli(["--bundled-only", "--bundled", str(bundled), "--needle", "never"])
        expect("新契约 --bundled-only 缺关键字符串失败", code == 1)
        code, _out, err = run_cli(
            ["--bundled-only", "--built", str(built), "--bundled", str(bundled)]
        )
        expect(
            "新契约 --bundled-only 与 --built 互斥被拒",
            code == 2 and "--bundled-only" in err and "--built" in err,
        )
        # 原有成对严格校验不回退（无论是否加 --skip-hash）。
        code, _out, err = run_cli(["--built", str(built), "--bundled", str(bundled), "--bundled", str(bundled)])
        expect(
            "成对模式 built/bundled 数量不一致仍被拒",
            code == 2 and "数量必须一致" in err,
        )
        code, _out, err = run_cli(
            ["--built", str(built), "--bundled", str(bundled), "--skip-hash", "--bundled", str(bundled)]
        )
        expect(
            "成对模式 skip-hash 数量不一致仍被拒",
            code == 2 and "数量必须一致" in err,
        )
        code, _out, _err = run_cli(["--built", str(built), "--bundled", str(bundled), "--needle", "fullfold-dev"])
        expect("成对模式 built/bundled 一致通过", code == 0)

        # 清理陈旧中间产物
        stale_dir = root / "stale.verify-tmp"
        stale_dir.mkdir()
        (stale_dir / "old.bin").write_bytes(b"x")
        stale_file = root / "old.partial"
        stale_file.write_bytes(b"x")
        removed = clean_stale([stale_dir, stale_file, root / "not-exist"])
        expect("清理陈旧中间产物", not stale_dir.exists() and not stale_file.exists() and len(removed) == 2)
        try:
            clean_stale([Path("/")])
            expect("拒绝清理根目录", False)
        except VerifyError:
            expect("拒绝清理根目录", True)
        try:
            clean_stale([ROOT])
            expect("拒绝清理仓库根", False)
        except VerifyError:
            expect("拒绝清理仓库根", True)

        # scan_needles 工具回退路径：只测真实存在的原始字节命中即可。
        report = scan_needles(bundled, ["fullfold-dev", "Fullfold Dev"], use_tools=False)
        expect("scan_needles 原始字节可判定", report["ok"] and all(i["method"] == "bytes" for i in report["results"]))
        report_missing = scan_needles(bundled, ["absent-needle"], use_tools=False)
        expect("scan_needles 缺失可判定", not report_missing["ok"] and report_missing["missing"] == ["absent-needle"])

    failed = [name for name, ok in cases if not ok]
    for name, ok in cases:
        print(("✓ " if ok else "✗ ") + name)
    if failed:
        print(f"自测失败：{len(failed)} 项", file=sys.stderr)
        return 1
    print(f"artifact_verify 自测通过：{len(cases)} 项。")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Fullfold 本地装包产物 SHA-256 与关键符号验真")
    parser.add_argument("--built", action="append", default=[], help="最新编译产物（可重复）")
    parser.add_argument("--bundled", action="append", default=[], help="打入 .app/安装包的产物（可重复）")
    parser.add_argument("--label", action="append", default=[], help="对应标签（可选，可重复）")
    parser.add_argument("--needle", action="append", default=[], help="必须编入二进制的关键字符串/符号（可重复）")
    parser.add_argument(
        "--skip-hash",
        action="store_true",
        help="只校验 bundled 的关键字符串/可执行性（需与 --built 成对；不可配对时用 --bundled-only）",
    )
    parser.add_argument(
        "--bundled-only",
        action="store_true",
        help="显式只校验 --bundled（不与 --built 成对；如 strip 后阶段），跳过哈希",
    )
    parser.add_argument("--require-executable", action="store_true", help="检查 POSIX 可执行权限")
    parser.add_argument("--clean", nargs="+", default=[], metavar="PATH", help="清理陈旧中间产物路径")
    parser.add_argument("--json", action="store_true", help="输出 JSON")
    parser.add_argument("--self-test", action="store_true", help="纯 Python 自测")
    args = parser.parse_args(argv)
    if args.self_test:
        return self_test()
    try:
        removed: list[str] = []
        if args.clean:
            removed = clean_stale([Path(item) for item in args.clean])
        if not args.bundled and not args.clean:
            parser.print_help(sys.stderr)
            return 2
        report: dict = {"cleaned": removed}
        code = 0
        if args.bundled:
            built_paths = [Path(item) for item in args.built]
            if args.bundled_only and built_paths:
                raise VerifyError("--bundled-only 不能与 --built 同时使用")
            if not args.bundled_only and len(built_paths) != len(args.bundled):
                raise VerifyError(
                    f"--built 与 --bundled 数量必须一致（{len(built_paths)} != {len(args.bundled)}）；"
                    "只校验 bundled（如 strip 后阶段）请用 --bundled-only（显式不成对）；"
                    "否则请成对传入 --built"
                )
            verify = verify_many(
                built_paths,
                [Path(item) for item in args.bundled],
                labels=args.label,
                needles=args.needle,
                skip_hash=args.skip_hash,
                bundled_only=args.bundled_only,
                require_executable=args.require_executable,
            )
            report.update(verify)
            code = 0 if verify["ok"] else 1
            if args.json:
                print(json.dumps(report, ensure_ascii=False, indent=2))
            else:
                for item in verify["results"]:
                    mark = "✓" if item["ok"] else "✗"
                    print(
                        f"{mark} {item.get('label', Path(item['bundled']).name)}: "
                        f"bundled={item.get('bundled_sha256', '')[:16]}… "
                        f"built={(item.get('built_sha256') or 'skip')[:16]}…"
                    )
                    for problem in item["problems"]:
                        print(f"    - {problem}", file=sys.stderr)
                for path in removed:
                    print(f"已清理陈旧中间产物：{path}")
        elif args.json:
            print(json.dumps(report, ensure_ascii=False, indent=2))
        return code
    except VerifyError as exc:
        print(f"错误：{exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
