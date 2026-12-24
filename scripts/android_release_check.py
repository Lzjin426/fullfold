#!/usr/bin/env python3
"""Fullfold Android release APK 自检（纯 Python 3 标准库，Windows / Linux / macOS 通用）。

在 `android/` 现有构建配置上校验 release APK，不修改签名、包名、版本或 ABI：
  1. 可选 `--build`：在 `android/` 执行 Gradle `assembleRelease --no-daemon`；
  2. 读取 APK 大小与 SHA-256；
  3. `aapt2 dump badging` 解析 package / versionCode / versionName / minSdk / targetSdk / native-code；
  4. 检查 zip 内 `lib/arm64-v8a/libfullfold_android_ffi.so` 与可选 `x86_64` 的存在性与大小；
  5. `zipalign -c -P 16 -v 4` 校验 16 KB 页对齐（缺工具时明确 WARN，不静默通过）；
  6. `apksigner verify --print-certs` 验签并输出证书 DN / SHA-256；
  7. 按 `--expect-*` 断言判定；debug 证书仅在 `--allow-debug-sign` 下记为 WARN
     （仅演练，不得对外分发），正式判定仍为 dry-run；
  8. 输出人类可读摘要与 `--json-out` 机器可读结果；任一 FAIL 退出码为 1。

工具路径只从 `ANDROID_HOME` / `--android-home` 与 `JAVA_HOME` / `--java-home` 推导，
脚本内不写死任何本机路径、用户名或密钥。

用法：
  python3 scripts/android_release_check.py --build --allow-debug-sign \\
      --json-out /path/to/android_release_check_dryrun.json
  python3 scripts/android_release_check.py --expect-version 0.1.0 --expect-code 1 \\
      --expect-min-sdk 29 --expect-abi arm64-v8a \\
      --expect-cert-sha256 <64 位十六进制指纹>
"""

from __future__ import annotations

import argparse
import hashlib
import json
import locale
import os
import re
import shutil
import subprocess
import sys
import zipfile
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ANDROID_DIR = ROOT / "android"
DEFAULT_APK_REL = "android/app/build/outputs/apk/release/app-release.apk"
DEFAULT_APK = ROOT / DEFAULT_APK_REL
FFI_SO = "libfullfold_android_ffi.so"
REQUIRED_ABI = "arm64-v8a"
OPTIONAL_ABI = "x86_64"
DEBUG_DN_RE = re.compile(r"\bCN=Android Debug\b", re.IGNORECASE)
BUILD_TIMEOUT_S = 1800
TOOL_TIMEOUT_S = 120

PASS = "PASS"
WARN = "WARN"
FAIL = "FAIL"
SKIP = "SKIP"


# ---------------------------------------------------------------- 通用工具


def display_path(path: Path) -> str:
    """仓库内路径显示为相对路径，仓库外保留原样。"""
    try:
        return path.resolve().relative_to(ROOT.resolve()).as_posix()
    except (OSError, ValueError):
        return str(path)


def display_tool(path: Path | None, android_home: Path | None) -> str | None:
    """工具只暴露相对 SDK 或文件名，避免把本机绝对路径写进证据。"""
    if path is None:
        return None
    if android_home is not None:
        try:
            return path.resolve().relative_to(android_home.resolve()).as_posix()
        except (OSError, ValueError):
            pass
    return path.name


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def normalize_sha256(value: str) -> str:
    return re.sub(r"[^0-9a-fA-F]", "", value).lower()


def exe_names(base: str) -> tuple[str, ...]:
    if os.name == "nt":
        return (f"{base}.exe", f"{base}.bat", base)
    return (base,)


def decode_output(data: bytes) -> str:
    for encoding in ("utf-8", locale.getpreferredencoding(False) or "utf-8"):
        try:
            return data.decode(encoding)
        except (UnicodeDecodeError, LookupError):
            continue
    return data.decode("utf-8", errors="replace")


def run_capture(
    argv: list[str],
    *,
    timeout: int = TOOL_TIMEOUT_S,
    cwd: Path | None = None,
    env: dict[str, str] | None = None,
) -> tuple[int | None, str, str]:
    """返回 (returncode, stdout, stderr)；超时/启动失败时 returncode 为 None。"""
    try:
        proc = subprocess.run(
            argv,
            cwd=str(cwd) if cwd else None,
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            timeout=timeout,
            check=False,
        )
    except subprocess.TimeoutExpired:
        return None, "", f"命令超时（>{timeout}s）"
    except OSError as exc:
        return None, "", f"命令启动失败：{exc}"
    return proc.returncode, decode_output(proc.stdout), decode_output(proc.stderr)


def tail_lines(text: str, limit: int = 12) -> str:
    lines = [line.rstrip() for line in text.strip().splitlines() if line.strip()]
    return "\n".join(lines[-limit:])


# ---------------------------------------------------------------- 环境与工具定位


def resolve_android_home(cli_value: str | None) -> tuple[Path | None, str]:
    raw = cli_value or os.environ.get("ANDROID_HOME") or os.environ.get("ANDROID_SDK_ROOT")
    if not raw:
        return None, "未设置 ANDROID_HOME / ANDROID_SDK_ROOT，且未提供 --android-home"
    path = Path(raw).expanduser()
    if not path.is_dir():
        return None, f"Android SDK 目录不存在：{path}"
    return path, ""


def _build_tools_dirs(android_home: Path) -> list[Path]:
    root = android_home / "build-tools"
    if not root.is_dir():
        return []

    def sort_key(path: Path) -> tuple[int, ...]:
        nums = re.findall(r"\d+", path.name)
        return tuple(int(n) for n in nums) if nums else (-1,)

    return sorted((p for p in root.iterdir() if p.is_dir()), key=sort_key, reverse=True)


def find_build_tool(android_home: Path | None, base: str) -> Path | None:
    if android_home is None:
        return None
    for directory in _build_tools_dirs(android_home):
        for name in exe_names(base):
            candidate = directory / name
            if candidate.is_file():
                return candidate
    return None


def find_apksigner_jar(android_home: Path | None) -> Path | None:
    if android_home is None:
        return None
    for directory in _build_tools_dirs(android_home):
        for candidate in (directory / "lib" / "apksigner.jar", directory / "apksigner.jar"):
            if candidate.is_file():
                return candidate
    return None


def resolve_java(cli_value: str | None) -> tuple[Path | None, str, str]:
    """返回 (java 可执行文件, 来源, 错误说明)。"""
    raw = cli_value or os.environ.get("JAVA_HOME")
    source = "--java-home" if cli_value else "JAVA_HOME"
    if raw:
        home = Path(raw).expanduser()
        names = ("java.exe", "java") if os.name == "nt" else ("java",)
        for name in names:
            candidate = home / "bin" / name
            if candidate.is_file():
                return candidate, source, ""
        return None, source, f"{source} 指向的目录缺少 bin/java：{home}"
    found = shutil.which("java")
    if found:
        return Path(found), "PATH", ""
    return None, "未设置", "未设置 JAVA_HOME / --java-home，且 PATH 中找不到 java"


# ---------------------------------------------------------------- 构建


def run_build(android_home: Path | None, java_home_cli: str | None, java_exe: Path | None) -> dict:
    env = os.environ.copy()
    if android_home is not None:
        env["ANDROID_HOME"] = str(android_home)
        env["ANDROID_SDK_ROOT"] = str(android_home)
    if java_home_cli:
        env["JAVA_HOME"] = str(Path(java_home_cli).expanduser())
    elif java_exe is not None:
        home = java_exe.resolve().parent.parent
        env.setdefault("JAVA_HOME", str(home))

    if os.name == "nt":
        gradlew = ANDROID_DIR / "gradlew.bat"
        cmd = [os.environ.get("COMSPEC", "cmd.exe"), "/c", r".\gradlew.bat", "assembleRelease", "--no-daemon"]
    else:
        gradlew = ANDROID_DIR / "gradlew"
        if os.access(gradlew, os.X_OK):
            cmd = ["./gradlew", "assembleRelease", "--no-daemon"]
        else:
            cmd = ["sh", "gradlew", "assembleRelease", "--no-daemon"]

    result: dict = {
        "requested": True,
        "ran": False,
        "ok": False,
        "returncode": None,
        "command": " ".join(Path(part).name if os.path.isabs(part) else part for part in cmd),
        "tail": "",
    }
    if not gradlew.is_file():
        result["error"] = f"找不到 Gradle Wrapper：{display_path(gradlew)}"
        return result

    print(f"[build] 在 android/ 执行 Gradle assembleRelease --no-daemon（最长 {BUILD_TIMEOUT_S}s）...", flush=True)
    code, stdout, stderr = run_capture(cmd, timeout=BUILD_TIMEOUT_S, cwd=ANDROID_DIR, env=env)
    combined = "\n".join(part for part in (stdout, stderr) if part)
    result["ran"] = True
    result["returncode"] = code
    result["ok"] = code == 0
    result["tail"] = tail_lines(combined, 40 if code != 0 else 8)
    if code != 0:
        result["error"] = "Gradle 构建超时或启动失败" if code is None else f"Gradle 构建失败（exit {code}）"
    return result


# ---------------------------------------------------------------- 各项校验


def parse_badging(text: str) -> dict:
    info: dict = {
        "package": None,
        "version_code": None,
        "version_name": None,
        "min_sdk": None,
        "target_sdk": None,
        "native_code": [],
    }
    native: list[str] = []
    for line in text.splitlines():
        stripped = line.strip()
        if stripped.startswith("package:"):
            for key, field in (("package", "name"), ("version_code", "versionCode"), ("version_name", "versionName")):
                match = re.search(rf"\b{field}='([^']*)'", stripped)
                if match:
                    info[key] = match.group(1)
        elif stripped.startswith(("minSdkVersion:", "sdkVersion:")):
            match = re.search(r"'(\d+)'", stripped)
            if match:
                info["min_sdk"] = int(match.group(1))
        elif stripped.startswith("targetSdkVersion:"):
            match = re.search(r"'(\d+)'", stripped)
            if match:
                info["target_sdk"] = int(match.group(1))
        elif stripped.startswith("native-code:"):
            for abi in re.findall(r"'([^']+)'", stripped):
                if abi not in native:
                    native.append(abi)
    info["native_code"] = native
    if isinstance(info["version_code"], str):
        try:
            info["version_code"] = int(info["version_code"])
        except ValueError:
            pass
    return info


def parse_signers(text: str) -> tuple[list[dict], dict[str, bool]]:
    """兼容 apksigner 新旧输出：`Signer #1 certificate DN:` 与 `V2 Signer: certificate DN:`。"""
    signers: dict[int, dict] = {}
    for line in text.splitlines():
        index_match = re.search(r"Signer #(\d+)\b", line)
        index = int(index_match.group(1)) if index_match else 1
        dn_match = re.search(r"certificate DN:\s*(.+)$", line)
        if dn_match:
            signers.setdefault(index, {"index": index})["dn"] = dn_match.group(1).strip()
            continue
        digest_match = re.search(r"certificate (SHA-256|SHA-1|MD5) digest:\s*([0-9a-fA-F:]+)", line)
        if digest_match:
            kind, value = digest_match.group(1), digest_match.group(2).strip()
            entry = signers.setdefault(index, {"index": index})
            entry[kind.lower()] = normalize_sha256(value) if kind == "SHA-256" else value.lower()
    schemes: dict[str, bool] = {}
    for match in re.finditer(r"Verified using (v[\d.]+) scheme[^:]*:\s*(true|false)", text, re.IGNORECASE):
        schemes[match.group(1)] = match.group(2).lower() == "true"
    ordered = [signers[key] for key in sorted(signers)]
    return ordered, schemes


def inspect_zip(apk: Path) -> tuple[list[dict], dict[str, dict], list[str]]:
    native_libs: list[dict] = []
    ffi: dict[str, dict] = {}
    abis: set[str] = set()
    with zipfile.ZipFile(apk) as archive:
        for info in archive.infolist():
            name = info.filename
            parts = name.split("/")
            if len(parts) == 3 and parts[0] == "lib" and parts[2].endswith(".so"):
                abi, lib_name = parts[1], parts[2]
                abis.add(abi)
                native_libs.append(
                    {
                        "path": name,
                        "abi": abi,
                        "name": lib_name,
                        "size_bytes": info.file_size,
                        "compressed_bytes": info.compress_size,
                    }
                )
                if lib_name == FFI_SO:
                    ffi[abi] = {
                        "path": name,
                        "present": True,
                        "size_bytes": info.file_size,
                        "compressed_bytes": info.compress_size,
                    }
    native_libs.sort(key=lambda item: item["path"])
    return native_libs, ffi, sorted(abis)


def zipalign_16kb(zipalign: Path | None, apk: Path) -> dict:
    if zipalign is None:
        return {
            "status": WARN,
            "verified": False,
            "message": "未找到 zipalign（检查 ANDROID_HOME/--android-home 与 build-tools）：16 KB 对齐未验证",
            "tail": "",
        }
    code, stdout, stderr = run_capture([str(zipalign), "-c", "-P", "16", "-v", "4", str(apk)])
    combined = "\n".join(part for part in (stdout, stderr) if part)
    success_marker = bool(re.search(r"verification succes", combined, re.IGNORECASE))
    if code == 0:
        return {
            "status": PASS,
            "verified": True,
            "message": "zipalign -c -P 16 -v 4 通过（16 KB 页对齐）",
            "tail": tail_lines(combined, 3),
        }
    return {
        "status": FAIL,
        "verified": False,
        "message": f"zipalign -c -P 16 -v 4 未通过（exit {code}）：16 KB 对齐校验失败",
        "tail": tail_lines(combined, 8),
        "success_marker": success_marker,
    }


def verify_signature(
    java_exe: Path | None, java_error: str, apksigner_jar: Path | None, apk: Path
) -> dict:
    result: dict = {
        "verified": False,
        "is_debug": False,
        "signers": [],
        "cert_dn": None,
        "cert_sha256": None,
        "schemes": {},
        "message": "",
        "tail": "",
    }
    if apksigner_jar is None:
        result["message"] = "未找到 apksigner.jar（检查 ANDROID_HOME/--android-home 与 build-tools）：无法验签"
        return result
    if java_exe is None:
        result["message"] = f"找不到 Java（{java_error}）：无法运行 apksigner"
        return result

    code, stdout, stderr = run_capture(
        [
            str(java_exe),
            "-Xmx1024M",
            "-jar",
            str(apksigner_jar),
            "verify",
            "--verbose",
            "--print-certs",
            str(apk),
        ]
    )
    combined = "\n".join(part for part in (stdout, stderr) if part)
    signers, schemes = parse_signers(combined)
    result["signers"] = signers
    result["schemes"] = schemes
    if code != 0:
        result["message"] = f"apksigner verify 失败（exit {code}）：APK 未通过签名校验"
        result["tail"] = tail_lines(combined, 12)
        return result
    if not signers or not signers[0].get("sha-256"):
        result["message"] = "apksigner 返回成功但未解析到签名证书信息"
        result["tail"] = tail_lines(combined, 12)
        return result

    primary = signers[0]
    result["verified"] = True
    result["cert_dn"] = primary.get("dn")
    result["cert_sha256"] = primary.get("sha-256")
    result["is_debug"] = bool(DEBUG_DN_RE.search(primary.get("dn") or "")) or any(
        bool(DEBUG_DN_RE.search(signer.get("dn") or "")) for signer in signers
    )
    scheme_names = [name for name, ok in schemes.items() if ok]
    scheme_text = "、".join(scheme_names) if scheme_names else "未报告"
    result["message"] = f"apksigner verify 通过（scheme：{scheme_text}）"
    return result


# ---------------------------------------------------------------- 主流程


def add_check(checks: list[dict], check_id: str, status: str, message: str) -> None:
    checks.append({"id": check_id, "status": status, "message": message})


def finalize(result: dict) -> dict:
    checks = result["checks"]
    counts = {PASS: 0, WARN: 0, FAIL: 0, SKIP: 0}
    for item in checks:
        counts[item["status"]] = counts.get(item["status"], 0) + 1
    result["summary"] = counts
    result["failed"] = counts[FAIL] > 0
    result["status"] = "release-ready" if not result["failed"] and not result["pending"] else "dry-run"
    result["exit_code"] = 1 if result["failed"] else 0
    return result


def build_expectations(args: argparse.Namespace) -> dict:
    return {
        "version": args.expect_version,
        "code": args.expect_code,
        "min_sdk": args.expect_min_sdk,
        "abi": args.expect_abi_normalized if args.expect_abi is not None else None,
        "cert_sha256": args.expect_cert_normalized,
    }


def describe_badging(info: dict | None) -> str:
    if not info:
        return "（badging 不可用）"
    native = ",".join(info.get("native_code") or []) or "（无）"
    return (
        f"package={info.get('package')} versionCode={info.get('version_code')} "
        f"versionName={info.get('version_name')} minSdk={info.get('min_sdk')} "
        f"targetSdk={info.get('target_sdk')} native-code={native}"
    )


def run_checks(args: argparse.Namespace) -> dict:
    checks: list[dict] = []
    pending: list[str] = []
    expectations = build_expectations(args)
    apk_path = Path(args.apk).expanduser() if args.apk else DEFAULT_APK
    if args.apk and not apk_path.is_absolute():
        apk_path = Path.cwd() / apk_path
    result: dict = {
        "schema_version": 1,
        "generated_at_utc": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "status": "dry-run",
        "failed": False,
        "exit_code": 1,
        "rehearsal": bool(args.allow_debug_sign),
        "apk": {"path": display_path(apk_path), "exists": False},
        "build": None,
        "tools": {},
        "badging": None,
        "native_libs": [],
        "abi": [],
        "ffi": {},
        "zipalign_16kb": None,
        "signing": None,
        "expectations": expectations,
        "checks": checks,
        "pending": pending,
        "notes": [
            "本脚本只校验本地 APK 产物；官网 / update.json 上传、发布说明与商店提交由人工按发布清单确认，本脚本不执行任何上传。"
        ],
    }

    android_home, android_error = resolve_android_home(args.android_home)
    java_exe, java_source, java_error = resolve_java(args.java_home)
    if android_home is not None:
        aapt2 = find_build_tool(android_home, "aapt2")
        zipalign = find_build_tool(android_home, "zipalign")
        apksigner_jar = find_apksigner_jar(android_home)
    else:
        aapt2 = zipalign = apksigner_jar = None
    result["tools"] = {
        "android_home_set": android_home is not None,
        "android_home_error": android_error,
        "aapt2": display_tool(aapt2, android_home),
        "zipalign": display_tool(zipalign, android_home),
        "apksigner_jar": display_tool(apksigner_jar, android_home),
        "java": java_exe.name if java_exe is not None else None,
        "java_source": java_source,
        "java_error": java_error,
    }

    if args.build:
        build = run_build(android_home, args.java_home, java_exe)
        result["build"] = build
        if build["ok"]:
            add_check(checks, "gradle_build", PASS, "Gradle assembleRelease --no-daemon 构建成功")
        else:
            add_check(checks, "gradle_build", FAIL, build.get("error", "Gradle 构建失败"))
            if build.get("tail"):
                print(build["tail"], file=sys.stderr)
            return finalize(result)

    if not apk_path.is_file():
        add_check(checks, "apk_exists", FAIL, f"APK 不存在：{display_path(apk_path)}")
        return finalize(result)
    result["apk"]["exists"] = True
    size_bytes = apk_path.stat().st_size
    result["apk"]["size_bytes"] = size_bytes
    result["apk"]["sha256"] = sha256_file(apk_path)
    add_check(checks, "apk_exists", PASS, f"APK 存在：{display_path(apk_path)}（{size_bytes:,} 字节）")

    # ---- badging ----
    badging = None
    if aapt2 is None:
        add_check(checks, "badging", FAIL, "未找到 aapt2（检查 ANDROID_HOME/--android-home 与 build-tools）：无法读取 badging")
    else:
        code, stdout, stderr = run_capture([str(aapt2), "dump", "badging", str(apk_path)])
        if code != 0:
            tail = tail_lines("\n".join(part for part in (stdout, stderr) if part), 8)
            add_check(checks, "badging", FAIL, f"aapt2 dump badging 失败（exit {code}）：{tail}")
        else:
            badging = parse_badging(stdout)
            result["badging"] = badging
            if badging.get("package"):
                add_check(checks, "badging", PASS, describe_badging(badging))
            else:
                add_check(checks, "badging", FAIL, "aapt2 dump badging 成功但未解析到 package 信息")

    # ---- zip 原生库 ----
    try:
        native_libs, ffi, abis = inspect_zip(apk_path)
    except (OSError, zipfile.BadZipFile) as exc:
        add_check(checks, "zip_read", FAIL, f"无法读取 APK zip：{exc}")
        return finalize(result)
    result["native_libs"] = native_libs
    result["abi"] = abis
    result["ffi"] = {
        abi: ffi.get(abi, {"path": f"lib/{abi}/{FFI_SO}", "present": False, "size_bytes": None})
        for abi in (REQUIRED_ABI, OPTIONAL_ABI)
    }
    for abi in sorted(set(ffi) - {REQUIRED_ABI, OPTIONAL_ABI}):
        result["ffi"][abi] = ffi[abi]

    arm64 = ffi.get(REQUIRED_ABI)
    if arm64:
        add_check(checks, "ffi_arm64", PASS, f"lib/{REQUIRED_ABI}/{FFI_SO} 存在（{arm64['size_bytes']:,} 字节）")
    else:
        add_check(checks, "ffi_arm64", FAIL, f"缺少必需原生库 lib/{REQUIRED_ABI}/{FFI_SO}")

    expected_abis = expectations["abi"]
    x86 = ffi.get(OPTIONAL_ABI)
    if x86:
        add_check(checks, "ffi_x86_64", PASS, f"lib/{OPTIONAL_ABI}/{FFI_SO} 存在（{x86['size_bytes']:,} 字节）")
    elif expected_abis is not None and OPTIONAL_ABI in expected_abis:
        add_check(checks, "ffi_x86_64", FAIL, f"期望包含 {OPTIONAL_ABI}，但缺少 lib/{OPTIONAL_ABI}/{FFI_SO}")
    elif expected_abis is not None:
        add_check(checks, "ffi_x86_64", SKIP, f"未包含可选 {OPTIONAL_ABI} 原生库（与期望 ABI 一致）")
    else:
        add_check(checks, "ffi_x86_64", SKIP, f"未包含可选 {OPTIONAL_ABI} 原生库（可选；单 ABI 发布可忽略）")

    if badging and badging.get("native_code"):
        badging_abis = sorted(badging["native_code"])
        if badging_abis == abis:
            add_check(checks, "native_abi_consistency", PASS, f"zip ABI 与 badging native-code 一致：{','.join(abis) or '（无）'}")
        else:
            add_check(
                checks,
                "native_abi_consistency",
                WARN,
                f"zip ABI {','.join(abis) or '（无）'} 与 badging native-code {','.join(badging_abis)} 不一致",
            )

    # ---- 版本 / ABI 断言 ----
    if expectations["version"] is not None:
        actual = badging.get("version_name") if badging else None
        if actual is None:
            add_check(checks, "expect_version", FAIL, f"无法读取 versionName（期望 {expectations['version']}）")
        elif str(actual) == str(expectations["version"]):
            add_check(checks, "expect_version", PASS, f"versionName 匹配：{actual}")
        else:
            add_check(checks, "expect_version", FAIL, f"versionName 不匹配：期望 {expectations['version']}，实际 {actual}")

    if expectations["code"] is not None:
        actual = badging.get("version_code") if badging else None
        if actual is None:
            add_check(checks, "expect_code", FAIL, f"无法读取 versionCode（期望 {expectations['code']}）")
        elif str(actual) == str(expectations["code"]):
            add_check(checks, "expect_code", PASS, f"versionCode 匹配：{actual}")
        else:
            add_check(checks, "expect_code", FAIL, f"versionCode 不匹配：期望 {expectations['code']}，实际 {actual}")

    if expectations["min_sdk"] is not None:
        actual = badging.get("min_sdk") if badging else None
        if actual is None:
            add_check(checks, "expect_min_sdk", FAIL, f"无法读取 minSdk（期望 {expectations['min_sdk']}）")
        elif str(actual) == str(expectations["min_sdk"]):
            add_check(checks, "expect_min_sdk", PASS, f"minSdk 匹配：{actual}")
        else:
            add_check(checks, "expect_min_sdk", FAIL, f"minSdk 不匹配：期望 {expectations['min_sdk']}，实际 {actual}")

    if expected_abis is not None:
        if sorted(expected_abis) == abis:
            add_check(checks, "expect_abi", PASS, f"ABI 集合匹配：{','.join(abis) or '（无）'}")
        else:
            add_check(
                checks,
                "expect_abi",
                FAIL,
                f"ABI 集合不匹配：期望 {','.join(sorted(expected_abis)) or '（无）'}，实际 {','.join(abis) or '（无）'}",
            )

    # ---- 16 KB 对齐 ----
    zipalign_result = zipalign_16kb(zipalign, apk_path)
    result["zipalign_16kb"] = zipalign_result
    add_check(checks, "zipalign_16kb", zipalign_result["status"], zipalign_result["message"])
    if zipalign_result["status"] == WARN:
        pending.append("16 KB 对齐未验证（缺少 zipalign，无法判定 release-ready）")

    # ---- 签名 ----
    signing = verify_signature(java_exe, java_error, apksigner_jar, apk_path)
    result["signing"] = signing
    if signing["verified"]:
        add_check(checks, "signing_verify", PASS, signing["message"])
        if signing["is_debug"]:
            if args.allow_debug_sign:
                add_check(
                    checks,
                    "signing_certificate",
                    WARN,
                    "当前为 Android Debug 证书（CN=Android Debug）：仅演练，不得对外分发",
                )
                pending.append("正式签名证书未配置（当前为 Android Debug 证书，仅演练，不得对外分发）")
            else:
                add_check(
                    checks,
                    "signing_certificate",
                    FAIL,
                    "当前为 Android Debug 证书（CN=Android Debug）：不得对外分发；演练请加 --allow-debug-sign",
                )
                pending.append("正式签名证书未配置（当前为 Android Debug 证书）")
        else:
            add_check(checks, "signing_certificate", PASS, f"签名证书非 debug：{signing['cert_dn']}")
        if len(signing["signers"]) > 1:
            add_check(checks, "signing_signers", WARN, f"检测到 {len(signing['signers'])} 个签名者，期望指纹按 Signer #1 判定")
        if expectations["cert_sha256"] is not None:
            actual_sha = signing["cert_sha256"]
            if actual_sha == expectations["cert_sha256"]:
                add_check(checks, "expect_cert_sha256", PASS, f"证书 SHA-256 匹配：{actual_sha}")
            else:
                add_check(
                    checks,
                    "expect_cert_sha256",
                    FAIL,
                    f"证书 SHA-256 不匹配：期望 {expectations['cert_sha256']}，实际 {actual_sha}",
                )
        else:
            add_check(checks, "expect_cert_sha256", SKIP, "未提供 --expect-cert-sha256（演练可忽略；正式发布必须固定证书指纹）")
    else:
        add_check(checks, "signing_verify", FAIL, signing["message"])
        if signing.get("tail"):
            result["signing_tail"] = signing["tail"]
        if expectations["cert_sha256"] is not None:
            add_check(checks, "expect_cert_sha256", FAIL, "无法读取证书 SHA-256，期望指纹无法比对")

    # ---- 未完成项（release-ready 门槛）----
    if args.allow_debug_sign:
        pending.append("处于演练模式（--allow-debug-sign），不能判定为 release-ready")
    if signing["verified"] and not signing["is_debug"] and expectations["cert_sha256"] is None:
        pending.append("未提供 --expect-cert-sha256，未固定正式签名证书指纹")
    for key, label in (
        ("version", "未提供 --expect-version，未对 versionName 做发布断言"),
        ("code", "未提供 --expect-code，未对 versionCode 做发布断言"),
        ("min_sdk", "未提供 --expect-min-sdk，未对 minSdk 做发布断言"),
        ("abi", "未提供 --expect-abi，未对打包 ABI 集合做发布断言"),
    ):
        if expectations[key] is None:
            pending.append(label)
    if expectations["cert_sha256"] is None and not any("--expect-cert-sha256" in item for item in pending):
        pending.append("未提供 --expect-cert-sha256，未固定签名证书指纹")

    # 去重并保持顺序
    seen: set[str] = set()
    result["pending"] = [item for item in pending if not (item in seen or seen.add(item))]
    return finalize(result)


def build_human_summary(result: dict) -> str:
    lines: list[str] = []
    lines.append("== Fullfold Android release APK 自检 ==")
    failed = result.get("failed", False)
    status_note = "" if result.get("status") == "release-ready" else "（有 FAIL 或未完成项）"
    lines.append(f"状态: {result.get('status')}{status_note}")

    apk = result.get("apk") or {}
    if apk.get("exists"):
        size = apk.get("size_bytes") or 0
        lines.append(f"APK: {apk.get('path')}（{size:,} 字节 / {size / (1024 * 1024):.2f} MiB）")
        lines.append(f"SHA-256: {apk.get('sha256')}")
    else:
        lines.append(f"APK: {apk.get('path', '（未知）')}（不存在或未构建）")

    badging = result.get("badging")
    if badging:
        lines.append("badging: " + describe_badging(badging))
    else:
        lines.append("badging: （不可用）")

    ffi = result.get("ffi") or {}
    if ffi:
        lines.append("原生 FFI 库:")
        for abi in ("arm64-v8a", "x86_64"):
            item = ffi.get(abi)
            if not item:
                continue
            if item.get("present"):
                lines.append(f"  {item.get('path')}: {item.get('size_bytes', 0):,} 字节")
            else:
                lines.append(f"  {item.get('path')}: 未包含")
    if result.get("abi"):
        lines.append(f"打包 ABI: {','.join(result['abi'])}")

    zipalign = result.get("zipalign_16kb") or {}
    if zipalign:
        lines.append(f"16 KB 对齐: {zipalign.get('status')} - {zipalign.get('message')}")

    signing = result.get("signing") or {}
    if signing.get("verified"):
        lines.append("签名:")
        lines.append(f"  验签: 通过（scheme：{', '.join(k for k, v in (signing.get('schemes') or {}).items() if v) or '未报告'}）")
        lines.append(f"  证书 DN: {signing.get('cert_dn')}")
        lines.append(f"  证书 SHA-256: {signing.get('cert_sha256')}")
        lines.append(f"  debug 证书: {'是（仅演练，不得对外分发）' if signing.get('is_debug') else '否'}")
        if len(signing.get("signers") or []) > 1:
            lines.append(f"  签名者数量: {len(signing['signers'])}")
    elif signing:
        lines.append(f"签名: 未通过 - {signing.get('message')}")

    lines.append("检查项:")
    for item in result.get("checks", []):
        lines.append(f"  [{item['status']}] {item['id']}: {item['message']}")

    pending = result.get("pending") or []
    if pending:
        lines.append("未完成项:")
        for item in pending:
            lines.append(f"  - {item}")
    else:
        lines.append("未完成项: 无")

    for note in result.get("notes") or []:
        lines.append(f"说明: {note}")

    counts = result.get("summary") or {}
    lines.append(
        "汇总: PASS={PASS} WARN={WARN} FAIL={FAIL} SKIP={SKIP}，退出码={exit_code}".format(
            PASS=counts.get(PASS, 0),
            WARN=counts.get(WARN, 0),
            FAIL=counts.get(FAIL, 0),
            SKIP=counts.get(SKIP, 0),
            exit_code=result.get("exit_code", 1),
        )
    )
    if failed:
        lines.append("结论: 存在 FAIL，校验未通过。")
    elif result.get("status") == "release-ready":
        lines.append("结论: release-ready，所有发布断言通过。")
    else:
        lines.append("结论: dry-run，校验未发现 FAIL，但存在未完成项，不能对外分发。")
    return "\n".join(lines)


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Fullfold Android release APK 自检（不修改构建配置、不执行上传）。",
        formatter_class=argparse.ArgumentDefaultsHelpFormatter,
    )
    parser.add_argument("--build", action="store_true", help="先在 android/ 执行 Gradle assembleRelease --no-daemon")
    parser.add_argument("--apk", default=None, help=f"APK 路径（默认仓库内 {DEFAULT_APK_REL}）")
    parser.add_argument("--android-home", default=None, help="Android SDK 目录（默认取 ANDROID_HOME / ANDROID_SDK_ROOT）")
    parser.add_argument("--java-home", default=None, help="JDK 目录（默认取 JAVA_HOME；未设置时回退 PATH 中的 java）")
    parser.add_argument("--json-out", default=None, help="机器可读 JSON 输出路径")
    parser.add_argument("--expect-version", default=None, help="期望 versionName")
    parser.add_argument("--expect-code", type=int, default=None, help="期望 versionCode")
    parser.add_argument("--expect-min-sdk", type=int, default=None, help="期望 minSdk")
    parser.add_argument(
        "--expect-abi",
        action="append",
        default=None,
        metavar="ABI[,ABI]",
        help="期望打包的 ABI 集合（精确匹配，可逗号分隔或重复给出，例如 arm64-v8a 或 arm64-v8a,x86_64）",
    )
    parser.add_argument("--expect-cert-sha256", default=None, help="期望签名证书 SHA-256（64 位十六进制，可带冒号）")
    parser.add_argument(
        "--allow-debug-sign",
        action="store_true",
        help="允许 Android Debug 证书仅用于演练（标 WARN「仅演练，不得对外分发」，状态保持 dry-run）",
    )
    args = parser.parse_args(argv)

    if args.expect_abi is not None:
        abis: list[str] = []
        for raw in args.expect_abi:
            for part in re.split(r"[\s,]+", raw.strip()):
                if part and part not in abis:
                    abis.append(part)
        if not abis:
            parser.error("--expect-abi 不能为空")
        args.expect_abi_normalized = sorted(abis)
    else:
        args.expect_abi_normalized = None

    if args.expect_cert_sha256 is not None:
        normalized = normalize_sha256(args.expect_cert_sha256)
        if len(normalized) != 64:
            parser.error("--expect-cert-sha256 必须是 64 位十六进制 SHA-256 指纹")
        args.expect_cert_normalized = normalized
    else:
        args.expect_cert_normalized = None
    return args


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    result = run_checks(args)
    print(build_human_summary(result))
    if args.json_out:
        out_path = Path(args.json_out).expanduser()
        try:
            out_path.parent.mkdir(parents=True, exist_ok=True)
            out_path.write_text(json.dumps(result, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        except OSError as exc:
            print(f"写入 --json-out 失败：{exc}", file=sys.stderr)
            return 2
        print(f"JSON 已写入: {out_path}")
    return int(result.get("exit_code", 1))


if __name__ == "__main__":
    sys.exit(main())
