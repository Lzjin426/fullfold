#!/usr/bin/env python3
"""Scan release artifacts for build-machine absolute path roots.

Checks UTF-8 and UTF-16LE bytes in archive member paths, symlink/hardlink
targets, regular file data, and directory trees so GitHub Actions and local
macOS/Windows/Linux gates share one implementation. Empty/directory-only
artifacts fail closed, and failure output redacts matched path roots.

Usage:
  python3 scripts/scan_build_paths.py --github-roots <artifact>...
  python3 scripts/scan_build_paths.py --root home=/build-agent --root workspace=/work/repo <path>...
  python3 scripts/scan_build_paths.py --self-test
"""

from __future__ import annotations

import argparse
import contextlib
import io
import os
import re
import sys
import tarfile
import tempfile
import zipfile
from pathlib import Path
from typing import Optional


def normalize_roots(roots: list[tuple[str, str]]) -> list[tuple[str, str]]:
    normalized: list[tuple[str, str]] = []
    seen: set[tuple[str, str]] = set()
    for label, raw in roots:
        base = (raw or "").strip().rstrip("/\\")
        if len(base) <= 1:
            continue
        key = (label, base)
        if key in seen:
            continue
        seen.add(key)
        normalized.append(key)
    return normalized


def root_forms(base: str) -> set[str]:
    forms = {base}
    if "\\" in base:
        forms.add(base.replace("\\", "/"))
    if "/" in base and not base.startswith("/"):
        forms.add(base.replace("/", "\\"))
    return forms


def redact_text(text: str, roots: list[tuple[str, str]]) -> str:
    result = text or ""
    for label, base in roots:
        for form in sorted(root_forms(base), key=len, reverse=True):
            result = re.sub(re.escape(form), lambda _m, name=label: f"<{name}>", result, flags=re.IGNORECASE)
    return result


def text_payloads(text: str) -> list[bytes]:
    return [text.encode("utf-8"), text.encode("utf-16le")]


def is_continuation(cp: int) -> bool:
    if cp >= 0x80:
        return True
    ch = chr(cp)
    return ch.isalnum() or ch in "_.-"


def scan_payload(data: bytes, roots: list[tuple[str, str]]) -> list[str]:
    hits: list[str] = []
    for label, base in roots:
        for form in root_forms(base):
            for encoding in ("utf-8", "utf-16le"):
                needle = form.encode(encoding)
                unit = 1 if encoding == "utf-8" else 2
                start = 0
                while True:
                    idx = data.find(needle, start)
                    if idx < 0:
                        break
                    start = idx + 1
                    before = None
                    if idx >= unit:
                        before = int.from_bytes(data[idx - unit : idx], "little") if unit == 2 else data[idx - 1]
                    after_pos = idx + len(needle)
                    after = None
                    if after_pos + unit <= len(data):
                        after = int.from_bytes(data[after_pos : after_pos + unit], "little") if unit == 2 else data[after_pos]
                    if before is not None and is_continuation(before):
                        continue
                    if after is not None and after not in (0x2F, 0x5C) and is_continuation(after):
                        continue
                    if label not in hits:
                        hits.append(label)
                    break
            if label in hits:
                break
    return hits


def iter_entries(path: Path):
    name = path.name.lower()
    if path.is_dir():
        root = path
        stack = [root]
        while stack:
            current = stack.pop()
            for entry in sorted(os.scandir(current), key=lambda e: e.name):
                item = Path(entry.path)
                rel = str(item.relative_to(root)).replace(os.sep, "/")
                if entry.is_symlink():
                    try:
                        target = os.readlink(item)
                    except OSError:
                        target = ""
                    yield rel, [*text_payloads(rel), *text_payloads(target)], True
                elif entry.is_dir(follow_symlinks=False):
                    yield rel + "/", text_payloads(rel), False
                    stack.append(item)
                elif entry.is_file(follow_symlinks=False):
                    yield rel, [*text_payloads(rel), item.read_bytes()], True
        return
    if name.endswith(".zip"):
        with zipfile.ZipFile(path) as zf:
            for info in zf.infolist():
                payloads = text_payloads(info.filename)
                is_content = not info.is_dir()
                if is_content:
                    payloads.append(zf.read(info))
                yield info.filename, payloads, is_content
        return
    if name.endswith((".tar.gz", ".tgz", ".tar")):
        with tarfile.open(path, "r:*") as tf:
            for member in tf.getmembers():
                payloads = text_payloads(member.name)
                if member.issym() or member.islnk():
                    payloads.extend(text_payloads(member.linkname))
                elif member.isfile():
                    extracted = tf.extractfile(member)
                    if extracted is not None:
                        payloads.append(extracted.read())
                yield member.name, payloads, not member.isdir()
        return
    yield path.name, [*text_payloads(path.name), path.read_bytes()], True


def scan_path(path: Path, roots: list[tuple[str, str]]) -> tuple[int, list[tuple[str, list[str]]]]:
    scanned = 0
    failures: list[tuple[str, list[str]]] = []
    for member, payloads, is_content in iter_entries(path):
        if is_content:
            scanned += 1
        hits: list[str] = []
        for payload in payloads:
            for label in scan_payload(payload, roots):
                if label not in hits:
                    hits.append(label)
        if hits:
            failures.append((member, hits))
    return scanned, failures


def is_clean(scanned: int, failures: list[tuple[str, list[str]]]) -> bool:
    return scanned > 0 and not failures


def self_test() -> int:
    failures: list[str] = []
    checks = 0

    def expect(name: str, condition: bool) -> None:
        nonlocal checks
        checks += 1
        if not condition:
            failures.append(name)

    home_roots = normalize_roots([("home", "/home/runner")])
    expect("bare UTF-8 HOME rejected", scan_payload(b"/home/runner", home_roots) == ["home"])
    expect("subpath UTF-8 HOME rejected", scan_payload(b"x /home/runner/cache y", home_roots) == ["home"])
    expect("UTF-16LE HOME rejected", scan_payload("/home/runner".encode("utf-16le"), home_roots) == ["home"])
    expect("same-prefix other user allowed", scan_payload(("/home/" + "runner2/cache").encode(), home_roots) == [])
    expect("prefixed other path allowed", scan_payload(b"/x/home/runner", home_roots) == [])
    expect("failure root redacted", "/home/runner" not in redact_text("/home/runner/member", home_roots))

    win_roots = normalize_roots([("winuser", r"C:\Users\alice")])
    expect("bare Windows root rejected", scan_payload(b"C:\\Users\\alice\x00", win_roots) == ["winuser"])
    expect("forward-slash Windows root rejected", scan_payload(b"C:/Users/alice/cache", win_roots) == ["winuser"])
    expect("same-prefix Windows user allowed", scan_payload(("C:" + "\\Users\\" + "alice2\\cache").encode(), win_roots) == [])

    with tempfile.TemporaryDirectory(prefix="fullfold-scan-selftest-") as tmp:
        tmp_path = Path(tmp)
        empty_dir = tmp_path / "empty-dir"
        empty_dir.mkdir()
        scanned, bad = scan_path(empty_dir, home_roots)
        expect("empty directory rejected", not is_clean(scanned, bad))
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            empty_rc = main(["--root", "home=/home/runner", str(empty_dir)])
        expect("empty directory CLI rejected", empty_rc != 0 and "no scannable" in (out.getvalue() + err.getvalue()))

        empty_zip = tmp_path / "empty.zip"
        with zipfile.ZipFile(empty_zip, "w"):
            pass
        scanned, bad = scan_path(empty_zip, home_roots)
        expect("empty zip rejected", not is_clean(scanned, bad))

        dir_only_tar = tmp_path / "dirs.tar.gz"
        with tarfile.open(dir_only_tar, "w:gz") as tf:
            directory = tarfile.TarInfo("pkg/")
            directory.type = tarfile.DIRTYPE
            tf.addfile(directory)
        scanned, bad = scan_path(dir_only_tar, home_roots)
        expect("directory-only tar rejected", not is_clean(scanned, bad))

        dir_only_zip = tmp_path / "dirs.zip"
        with zipfile.ZipFile(dir_only_zip, "w") as zf:
            zf.writestr("pkg/", b"")
        scanned, bad = scan_path(dir_only_zip, home_roots)
        expect("directory-only zip rejected", not is_clean(scanned, bad))

        clean_tar = tmp_path / "clean.tar.gz"
        with tarfile.open(clean_tar, "w:gz") as tf:
            src = tmp_path / "clean.bin"
            src.write_bytes(b"/build/home/cache/x.rs\x00/rustc/abc/library/std/lib.rs\x00")
            tf.add(src, arcname="pkg/clean.bin")
        scanned, bad = scan_path(clean_tar, home_roots)
        expect("clean archive passes", is_clean(scanned, bad))

        leak_tar = tmp_path / "leak.tar.gz"
        with tarfile.open(leak_tar, "w:gz") as tf:
            member = tarfile.TarInfo("/home/runner/member.txt")
            payload = b"member"
            member.size = len(payload)
            tf.addfile(member, io.BytesIO(payload))
            link = tarfile.TarInfo("pkg/link")
            link.type = tarfile.SYMTYPE
            link.linkname = "/home/runner/symlink-target"
            tf.addfile(link)
        _scanned, bad = scan_path(leak_tar, home_roots)
        bad_members = {member: hits for member, hits in bad}
        expect("archive member path rejected", bad_members.get("/home/runner/member.txt") == ["home"])
        expect("archive symlink target rejected", bad_members.get("pkg/link") == ["home"])

        leak_zip = tmp_path / "leak.zip"
        with zipfile.ZipFile(leak_zip, "w") as zf:
            zf.writestr("pkg/normal.txt", b"clean")
            info = zipfile.ZipInfo("pkg/link")
            info.external_attr = (0o120777 << 16)
            zf.writestr(info, b"/home/runner/zip-symlink")
        _scanned, bad = scan_path(leak_zip, home_roots)
        bad_members = {member: hits for member, hits in bad}
        expect("zip symlink target rejected", bad_members.get("pkg/link") == ["home"])

        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            leak_rc = main(["--root", "home=/home/runner", str(leak_tar)])
        leak_output = out.getvalue() + err.getvalue()
        expect("leak CLI rejects and redacts root", leak_rc != 0 and "/home/runner" not in leak_output and "<home>" in leak_output)
        member_text = redact_text("/home/runner/member.txt", home_roots)
        expect("failure member rendered safely", "/home/runner" not in member_text and "<home>" in member_text)

    if failures:
        for failure in failures:
            print(f"FAIL self-test: {failure}", file=sys.stderr)
        return 1
    print(f"scan_build_paths 自测通过：{checks} 项")
    return 0


def main(argv: Optional[list[str]] = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("paths", nargs="*", help="Archive, directory, or file to scan")
    parser.add_argument("--root", action="append", default=[], metavar="LABEL=PATH", help="Forbidden absolute path root (repeatable)")
    parser.add_argument("--github-roots", action="store_true", help="Add GitHub Actions workspace/home/cargo/rustup/runner_temp roots from the environment")
    parser.add_argument("--self-test", action="store_true", help="Run built-in positive/negative regression cases")
    args = parser.parse_args(argv)

    if args.self_test:
        return self_test()
    if not args.paths:
        parser.error("至少提供一个待扫描路径")

    roots: list[tuple[str, str]] = []
    if args.github_roots:
        home = os.environ.get("HOME", "").rstrip("/\\")
        roots.extend(
            [
                ("workspace", os.environ.get("GITHUB_WORKSPACE", "")),
                ("home", home),
                ("cargo", os.environ.get("CARGO_HOME", "") or (home + "/.cargo" if home else "")),
                ("rustup", os.environ.get("RUSTUP_HOME", "") or (home + "/.rustup" if home else "")),
                ("runner_temp", os.environ.get("RUNNER_TEMP", "")),
            ]
        )
    for item in args.root:
        if "=" not in item:
            print("Invalid --root (expected LABEL=PATH)", file=sys.stderr)
            return 2
        label, value = item.split("=", 1)
        if not label.strip() or not value.strip():
            print("Invalid --root (empty label/path)", file=sys.stderr)
            return 2
        roots.append((label.strip(), value.strip()))
    roots = normalize_roots(roots)
    if not roots:
        print("No usable forbidden roots configured", file=sys.stderr)
        return 2
    labels = ", ".join(dict.fromkeys(label for label, _ in roots))

    failed = False
    for raw_path in args.paths:
        path = Path(raw_path)
        safe_name = redact_text(path.name or "<path>", roots)
        if not path.exists():
            print("Path not found (input name redacted)", file=sys.stderr)
            failed = True
            continue
        try:
            scanned, failures = scan_path(path, roots)
        except (OSError, tarfile.TarError, zipfile.BadZipFile) as exc:
            print(f"FAIL {safe_name}: cannot scan artifact ({redact_text(str(exc), roots)})", file=sys.stderr)
            failed = True
            continue
        if failures:
            print(f"FAIL {safe_name}: build-machine absolute path prefixes found", file=sys.stderr)
            for member, hits in failures:
                print(f"  {redact_text(member, roots)}: {', '.join(sorted(set(hits)))}", file=sys.stderr)
            failed = True
        elif scanned == 0:
            print(f"FAIL {safe_name}: no scannable files (empty or directory-only artifact)", file=sys.stderr)
            failed = True
        else:
            print(f"OK {safe_name}: scanned {scanned} files, no build-machine absolute path prefixes (roots: {labels})")
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
