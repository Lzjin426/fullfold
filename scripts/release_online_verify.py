#!/usr/bin/env python3
"""发版后线上产物验真与双语同步门禁（纯 Python 标准库）。

默认 `--self-test` 完全离线（不联网、只读临时夹具）；联网检查必须显式传 `--online`，
供 GitHub Release 发布完成后执行：
  1. 所有平台下载链接返回 HTTP 200，且文件字节数（Content-Length / Range 总长）非空；
  2. `SHA256SUMS.txt` 可下载、格式合法、覆盖全部预期资产且每项校验和非空（64 位 hex）；
  3. 官网下载入口指向目标版本且平台入口齐全（macOS arm64/x86_64、Windows setup、Linux tar.gz）；
  4. 中英 README 最新更新日志版本号一致且等于目标 tag（双语同步无遗漏）。
不执行任何发版、部署、打 tag 或修改文件操作。

用法：
  python3 scripts/release_online_verify.py --self-test
  python3 scripts/release_online_verify.py --tag vX.Y.Z --check-repo-sync
  python3 scripts/release_online_verify.py --tag vX.Y.Z --online [--deep-checksum]
  python3 scripts/release_online_verify.py --tag vX.Y.Z --online \
      --release-base "https://github.com/Lzjin426/fullfold/releases/download/{tag}"
"""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
import tempfile
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(Path(__file__).resolve().parent))
import release_verify  # noqa: E402

VERSION_LINE_RE = re.compile(r"^\s*[-*]\s*\*\*(\d+\.\d+\.\d+)\*\*")
RELEASE_LINK_RE = re.compile(
    r"https://github\.com/[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+/releases/download/"
    r"(v?[0-9]+\.[0-9]+\.[0-9]+(?:[-+][0-9A-Za-z.-]+)?)/([A-Za-z0-9_.+-]+)"
)
PLATFORM_REQUIRED_SUFFIXES = (
    "macos-arm64.dmg",
    "macos-x86_64.dmg",
    "windows-x64-setup.exe",
    "linux-x86_64.tar.gz",
)
DEFAULT_RELEASE_BASE = "https://github.com/Lzjin426/fullfold/releases/download/{tag}"
USER_AGENT = "Fullfold-ReleaseOnlineVerify/1.0"


# ---------------------------------------------------------------------------
# 链接与同步解析
# ---------------------------------------------------------------------------


def readme_versions(text: str) -> list[str]:
    versions: list[str] = []
    for line in text.splitlines():
        match = VERSION_LINE_RE.match(line)
        if match:
            versions.append(match.group(1))
    return versions


def check_readme_sync(en_text: str, zh_text: str, expected_version: str) -> list[str]:
    errors: list[str] = []
    en_versions = readme_versions(en_text)
    zh_versions = readme_versions(zh_text)
    if not en_versions:
        errors.append("README.md 未找到 `- **x.y.z**` 形式的更新日志版本")
    if not zh_versions:
        errors.append("README.zh-CN.md 未找到 `- **x.y.z**` 形式的更新日志版本")
    if en_versions and zh_versions and en_versions[0] != zh_versions[0]:
        errors.append(
            f"中英 README 最新更新日志版本不一致：README.md={en_versions[0]} / "
            f"README.zh-CN.md={zh_versions[0]}"
        )
    expected = expected_version.lstrip("v")
    for label, versions in (("README.md", en_versions), ("README.zh-CN.md", zh_versions)):
        if not versions:
            continue
        if versions[0] != expected:
            errors.append(f"{label} 最新更新日志版本 {versions[0]} 与目标版本 {expected} 不同步")
        if expected not in versions:
            errors.append(f"{label} 缺少目标版本 {expected} 的更新日志条目")
    return errors


def extract_website_download_links(html: str) -> list[dict]:
    links: list[dict] = []
    seen: set[str] = set()
    for match in RELEASE_LINK_RE.finditer(html):
        tag, asset = match.group(1), match.group(2)
        key = f"{tag}/{asset}"
        if key in seen:
            continue
        seen.add(key)
        links.append({"url": match.group(0), "tag": tag, "asset": asset})
    return links


def check_website_sync(html: str, tag: str) -> list[str]:
    errors: list[str] = []
    links = extract_website_download_links(html)
    if not links:
        return ["官网未找到任何 GitHub Release 下载入口"]
    desktop_links = [item for item in links if item["asset"].startswith("Fullfold-")]
    if not desktop_links:
        return ["官网未找到桌面端下载入口（Fullfold-*.exe/.dmg/.tar.gz）"]
    stale = sorted({item["tag"] for item in desktop_links if item["tag"] != tag})
    if stale:
        errors.append(f"官网桌面端下载入口版本与目标 {tag} 不一致：{', '.join(stale)}")
    target_assets = [item["asset"] for item in desktop_links if item["tag"] == tag]
    for item in desktop_links:
        if item["tag"] != tag:
            continue
        expected_prefix = f"Fullfold-{tag}-"
        if not item["asset"].startswith(expected_prefix):
            errors.append(f"官网桌面端下载资产命名与 tag 不一致：{item['url']}")
    missing = [
        suffix
        for suffix in PLATFORM_REQUIRED_SUFFIXES
        if not any(asset.endswith(suffix) for asset in target_assets)
    ]
    if missing:
        errors.append(f"官网缺少目标版本 {tag} 的平台下载入口：{', '.join(missing)}")
    # 扩展离线 zip 独立编号：允许指向扩展发布 tag，但链接命名必须与自身 tag 一致。
    for item in links:
        if item["asset"].startswith("fullfold-extension-chromium-"):
            expected_name = f"fullfold-extension-chromium-{item['tag']}.zip"
            if item["asset"] != expected_name:
                errors.append(f"官网扩展离线包链接命名与 tag 不一致：{item['url']}")
    return errors


# ---------------------------------------------------------------------------
# HTTP 获取（默认实现可被测试注入替换）
# ---------------------------------------------------------------------------


def _default_fetcher(
    url: str,
    *,
    method: str = "HEAD",
    byte_range: tuple[int, int] | None = None,
    timeout: float = 30.0,
) -> dict:
    """返回 {status, headers, body}；Range GET 只读前缀，普通 GET 读完（SHA256SUMS 很小）。"""
    headers = {"User-Agent": USER_AGENT}
    if byte_range is not None:
        headers["Range"] = f"bytes={byte_range[0]}-{byte_range[1]}"
    request = urllib.request.Request(url, method=method, headers=headers)
    try:
        with urllib.request.urlopen(request, timeout=timeout) as response:
            status = getattr(response, "status", response.getcode())
            resp_headers = {key.lower(): value for key, value in response.headers.items()}
            if method == "HEAD":
                body = b""
            elif byte_range is not None:
                body = response.read(4096)
            else:
                body = response.read(4 << 20)
            return {"status": status, "headers": resp_headers, "body": body}
    except urllib.error.HTTPError as exc:
        return {"status": exc.code, "headers": {}, "body": b"", "error": str(exc)}
    except (urllib.error.URLError, OSError, TimeoutError) as exc:
        return {"status": 0, "headers": {}, "body": b"", "error": str(exc)}


def parse_content_range_total(value: str | None) -> int | None:
    if not value:
        return None
    match = re.search(r"/(\d+)$", value.strip())
    return int(match.group(1)) if match else None


def check_url_nonempty(url: str, fetcher, *, require_200: bool = True) -> tuple[list[str], dict]:
    """检查链接返回 200 且文件字节数非空（HEAD 优先，405/无长度时 Range GET 回退）。"""
    errors: list[str] = []
    head = fetcher(url, method="HEAD")
    status = int(head.get("status", 0))
    headers = {str(k).lower(): str(v) for k, v in (head.get("headers") or {}).items()}
    length = headers.get("content-length")
    size = int(length) if length and length.isdigit() else None
    method_used = "HEAD"
    if status == 405 or (status == 200 and not size):
        ranged = fetcher(url, method="GET", byte_range=(0, 0))
        method_used = "GET-Range"
        status = int(ranged.get("status", 0))
        rheaders = {str(k).lower(): str(v) for k, v in (ranged.get("headers") or {}).items()}
        total = parse_content_range_total(rheaders.get("content-range"))
        if total is not None:
            size = total
        elif rheaders.get("content-length", "").isdigit():
            size = int(rheaders["content-length"])
        headers = rheaders
        if require_200 and status == 206:
            status = 200
    if require_200 and status != 200:
        errors.append(f"{url} 返回 HTTP {status}（期望 200）")
    if size is None:
        errors.append(f"{url} 缺少 Content-Length / Content-Range 文件字节数")
    elif size <= 0:
        errors.append(f"{url} 文件字节数为 {size}（必须非空）")
    return errors, {"url": url, "status": status, "bytes": size, "method": method_used}


def verify_checksums_text(
    text: str, expected_assets: list[str], source: str
) -> tuple[list[str], dict[str, str]]:
    listed, parse_errors = release_verify.parse_checksums(text)
    errors = [f"{source}: {err}" for err in parse_errors]
    for asset in expected_assets:
        digest = listed.get(asset)
        if digest is None:
            errors.append(f"{source} 缺少资产校验和：{asset}")
            continue
        if not re.fullmatch(r"[0-9a-f]{64}", digest):
            errors.append(f"{source} 校验和格式非法：{asset}={digest!r}")
    return errors, listed


def _deep_checksum(url: str, expected_digest: str) -> list[str]:
    try:
        request = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
        with urllib.request.urlopen(request, timeout=300) as response, tempfile.TemporaryFile() as tmp:
            digest = hashlib.sha256()
            while True:
                chunk = response.read(1 << 20)
                if not chunk:
                    break
                digest.update(chunk)
                tmp.write(chunk)
            actual = digest.hexdigest()
    except Exception as exc:  # noqa: BLE001 - 记录为验真失败而不是崩溃
        return [f"{url} 深度校验下载失败：{exc}"]
    if expected_digest and actual != expected_digest:
        return [f"{url} 下载后 SHA-256 与 {release_verify.CHECKSUM_FILE} 不一致"]
    return []


def verify_online(
    tag: str,
    *,
    fetcher=_default_fetcher,
    release_base: str = DEFAULT_RELEASE_BASE,
    require_extension: bool = False,
    website_html: str | None = None,
    deep_checksum: bool = False,
) -> dict:
    errors: list[str] = []
    notes: list[str] = []
    normalized = release_verify.normalize_tag(tag)
    if normalized is None:
        return {
            "ok": False,
            "tag": tag,
            "assets_checked": 0,
            "urls": [],
            "errors": [f"非法 tag：{tag!r}"],
            "notes": [],
        }
    tag = normalized
    expected = release_verify.expected_asset_names(tag)
    desktop_assets = [name for names in expected.values() for name in names]
    url_assets = list(desktop_assets)
    ext_name = release_verify.extension_asset_name(tag)
    if require_extension:
        url_assets.append(ext_name)
    base = release_base.format(tag=tag)
    if not base.endswith("/"):
        base += "/"

    # 1) 所有平台资产下载链接：HTTP 200 + 非空字节数
    url_results: list[dict] = []
    for asset in url_assets:
        asset_errors, detail = check_url_nonempty(base + asset, fetcher)
        errors.extend(asset_errors)
        url_results.append({"asset": asset, **detail})

    # 2) SHA256SUMS.txt：可下载、格式合法、覆盖桌面端全部资产、校验和非空
    checksum_url = base + release_verify.CHECKSUM_FILE
    checksum_errors, _checksum_detail = check_url_nonempty(checksum_url, fetcher)
    errors.extend(checksum_errors)
    checksum_text: str | None = None
    if not checksum_errors:
        fetched = fetcher(checksum_url, method="GET")
        if int(fetched.get("status", 0)) == 200 and fetched.get("body"):
            checksum_text = fetched["body"].decode("utf-8", errors="replace")
        else:
            errors.append(
                f"{checksum_url} 无法读取 {release_verify.CHECKSUM_FILE} 内容（HTTP {fetched.get('status')}）"
            )
    listed: dict[str, str] = {}
    if checksum_text is not None:
        checksum_text_errors, listed = verify_checksums_text(
            checksum_text, desktop_assets, release_verify.CHECKSUM_FILE
        )
        errors.extend(checksum_text_errors)
    if require_extension and checksum_text is not None and ext_name not in listed:
        errors.append(f"{release_verify.CHECKSUM_FILE} 缺少扩展资产校验和：{ext_name}")
    if deep_checksum:
        for asset, digest in listed.items():
            errors.extend(_deep_checksum(base + asset, digest))

    # 3) 官网下载入口：版本同步 + 逐个链接 HTTP 200 / 非空
    if website_html is not None:
        errors.extend(check_website_sync(website_html, tag))
        for item in extract_website_download_links(website_html):
            link_errors, _detail = check_url_nonempty(item["url"], fetcher)
            errors.extend(link_errors)
    else:
        notes.append("未提供官网 HTML，跳过官网入口核对")

    return {
        "ok": not errors,
        "tag": tag,
        "assets_checked": len(url_assets),
        "urls": url_results,
        "errors": errors,
        "notes": notes,
    }


def check_repo_sync(tag: str, *, root: Path = ROOT) -> dict:
    """离线同步检查：中英 README 版本号 + 官网下载入口（不联网）。"""
    errors: list[str] = []
    normalized = release_verify.normalize_tag(tag)
    if normalized is None:
        return {"ok": False, "tag": tag, "errors": [f"非法 tag：{tag!r}"]}
    readme_en = root / "README.md"
    readme_zh = root / "README.zh-CN.md"
    website = root / "website" / "index.html"
    for path in (readme_en, readme_zh, website):
        if not path.is_file():
            errors.append(f"缺少同步检查文件：{path}")
    if not errors:
        errors.extend(
            check_readme_sync(
                readme_en.read_text(encoding="utf-8"),
                readme_zh.read_text(encoding="utf-8"),
                normalized,
            )
        )
        errors.extend(check_website_sync(website.read_text(encoding="utf-8"), normalized))
    return {"ok": not errors, "tag": normalized, "errors": errors}


# ---------------------------------------------------------------------------
# 自测（完全离线，不访问网络）
# ---------------------------------------------------------------------------


def _fake_release(
    tag: str,
    *,
    status_overrides: dict | None = None,
    missing_from_sums: int = 0,
):
    assets = release_verify.expected_asset_names(tag)
    names = [name for group in assets.values() for name in group]
    base = DEFAULT_RELEASE_BASE.format(tag=tag) + "/"
    sum_lines = []
    for index, name in enumerate(names):
        if index < missing_from_sums:
            continue
        sum_lines.append(f"{index + 1:064x}  {name}")
    sums = "\n".join(sum_lines) + "\n"
    overrides = status_overrides or {}

    def fetcher(url: str, *, method: str = "HEAD", byte_range=None, timeout: float = 30.0) -> dict:
        if url in overrides:
            return overrides[url]
        if url == base + release_verify.CHECKSUM_FILE:
            size = str(len(sums.encode("utf-8")))
            if method == "HEAD":
                return {"status": 200, "headers": {"content-length": size}, "body": b""}
            return {"status": 200, "headers": {"content-length": size}, "body": sums.encode("utf-8")}
        name = url[len(base):] if url.startswith(base) else ""
        if name in names:
            return {"status": 200, "headers": {"content-length": "1024"}, "body": b""}
        if name.startswith("fullfold-extension-chromium-") and name.endswith(".zip"):
            return {"status": 200, "headers": {"content-length": "2048"}, "body": b""}
        return {"status": 404, "headers": {}, "body": b""}

    return fetcher, base, names, sums


def self_test() -> int:
    cases: list[tuple[str, bool]] = []

    def expect(name: str, ok: bool) -> None:
        cases.append((name, bool(ok)))

    tag = "v1.2.3"
    good_readme_en = "## What's New\n\n- **1.2.3** (Dec 22, 2026)\n- **1.2.2** (Nov 1, 2026)\n"
    good_readme_zh = "## 更新日志\n\n- **1.2.3**（2026-12-22）\n- **1.2.2**（2026-11-01）\n"
    expect("中英 README 同步通过", check_readme_sync(good_readme_en, good_readme_zh, "1.2.3") == [])
    expect(
        "英文 README 版本落后被拦下",
        bool(check_readme_sync("## What's New\n- **1.2.2**\n", good_readme_zh, "1.2.3")),
    )
    expect(
        "中文 README 版本落后被拦下",
        bool(check_readme_sync(good_readme_en, "## 更新日志\n- **1.2.2**\n", "1.2.3")),
    )
    expect(
        "中英 README 最新版本不一致被拦下",
        bool(check_readme_sync(good_readme_en, "## 更新日志\n- **1.2.4**\n- **1.2.3**\n", "1.2.3")),
    )
    expect("README 缺少更新日志被拦下", bool(check_readme_sync("no changelog", good_readme_zh, "1.2.3")))

    good_site = "\n".join(
        f'<a href="https://github.com/Lzjin426/fullfold/releases/download/{tag}/{name}">{name}</a>'
        for name in (
            "Fullfold-v1.2.3-macos-arm64.dmg",
            "Fullfold-v1.2.3-macos-x86_64.dmg",
            "Fullfold-v1.2.3-windows-x64-setup.exe",
            "Fullfold-v1.2.3-linux-x86_64.tar.gz",
        )
    ) + (
        '\n<a href="https://github.com/Lzjin426/fullfold/releases/download/v1.2.3/'
        'fullfold-extension-chromium-v1.2.3.zip">zip</a>'
    )
    expect("官网下载入口同步通过", check_website_sync(good_site, tag) == [])
    stale_site = (
        good_site.replace(f"releases/download/{tag}/", "releases/download/v1.2.2/")
        .replace("v1.2.3-", "v1.2.2-")
        .replace("chromium-v1.2.3", "chromium-v1.2.2")
    )
    expect("官网版本落后被拦下", bool(check_website_sync(stale_site, tag)))
    expect(
        "官网缺 Linux 入口被拦下",
        bool(check_website_sync(good_site.replace("linux-x86_64.tar.gz", "windows-x64.zip"), tag)),
    )
    expect(
        "官网扩展独立版本可接受",
        check_website_sync(
            good_site.replace(
                "releases/download/v1.2.3/fullfold-extension-chromium-v1.2.3.zip",
                "releases/download/v1.2.2/fullfold-extension-chromium-v1.2.2.zip",
            ),
            tag,
        ) == [],
    )
    expect("官网无下载链接被拦下", bool(check_website_sync("<html></html>", tag)))

    checksum_errors, listed = verify_checksums_text(
        "a" * 64 + "  one.zip\n" + "b" * 64 + "  two.zip\n", ["one.zip", "two.zip"], "SHA256SUMS.txt"
    )
    expect("完整 SHA256SUMS 通过", checksum_errors == [] and listed["two.zip"] == "b" * 64)
    missing_errors, _ = verify_checksums_text(
        "a" * 64 + "  one.zip\n", ["one.zip", "two.zip"], "SHA256SUMS.txt"
    )
    expect("缺失资产校验和被拦下", bool(missing_errors))
    expect("空校验文件被拦下", verify_checksums_text("", ["one.zip"], "SHA256SUMS.txt")[0] != [])
    expect(
        "非法校验行被拦下",
        verify_checksums_text("not-a-checksum  one.zip\n", ["one.zip"], "SHA256SUMS.txt")[0] != [],
    )

    fetcher, base, names, _sums = _fake_release(tag)
    result = verify_online(tag, fetcher=fetcher, website_html=good_site)
    expect("线上产物验真全通过", result["ok"])
    expect("资产数量正确", result["assets_checked"] == len(names))
    expect(
        "不带 v 前缀 tag 自动归一",
        verify_online("1.2.3", fetcher=fetcher, website_html=good_site)["ok"],
    )

    single_url = base + names[0]
    not_found = verify_online(
        tag,
        fetcher=_fake_release(
            tag, status_overrides={single_url: {"status": 404, "headers": {}, "body": b""}}
        )[0],
        website_html=good_site,
    )
    expect("单个下载链接 404 被拦下", not not_found["ok"] and any("404" in e for e in not_found["errors"]))
    empty_file = verify_online(
        tag,
        fetcher=_fake_release(
            tag,
            status_overrides={single_url: {"status": 200, "headers": {"content-length": "0"}, "body": b""}},
        )[0],
        website_html=good_site,
    )
    expect(
        "零字节下载文件被拦下",
        not empty_file["ok"] and any("文件字节数为 0" in e for e in empty_file["errors"]),
    )
    no_length = verify_online(
        tag,
        fetcher=_fake_release(
            tag, status_overrides={single_url: {"status": 200, "headers": {}, "body": b""}}
        )[0],
        website_html=good_site,
    )
    expect(
        "缺少文件字节数被拦下",
        not no_length["ok"] and any("缺少 Content-Length" in e for e in no_length["errors"]),
    )
    missing_sums = verify_online(
        tag, fetcher=_fake_release(tag, missing_from_sums=1)[0], website_html=good_site
    )
    expect(
        "SHA256SUMS 漏资产被拦下",
        not missing_sums["ok"] and any("缺少资产校验和" in e for e in missing_sums["errors"]),
    )
    bad_checksum_file = verify_online(
        tag,
        fetcher=_fake_release(
            tag,
            status_overrides={base + release_verify.CHECKSUM_FILE: {"status": 404, "headers": {}, "body": b""}},
        )[0],
        website_html=good_site,
    )
    expect("SHA256SUMS 链接 404 被拦下", not bad_checksum_file["ok"])
    stale_result = verify_online(tag, fetcher=_fake_release(tag)[0], website_html=stale_site)
    expect("官网版本不同步被拦下", not stale_result["ok"])
    ext_ok = verify_online(
        tag, fetcher=_fake_release(tag)[0], website_html=good_site, require_extension=True
    )
    expect("要求扩展资产时缺失校验和被拦下", not ext_ok["ok"])

    # 仓库离线同步（临时夹具目录，绝不读取/修改真实图库）
    with tempfile.TemporaryDirectory(prefix="fullfold-online-verify-") as tmp:
        root = Path(tmp)
        (root / "website").mkdir()
        (root / "README.md").write_text(good_readme_en, encoding="utf-8")
        (root / "README.zh-CN.md").write_text(good_readme_zh, encoding="utf-8")
        (root / "website" / "index.html").write_text(good_site, encoding="utf-8")
        expect("离线仓库同步检查通过", check_repo_sync(tag, root=root)["ok"])
        (root / "README.zh-CN.md").write_text("## 更新日志\n- **1.2.2**\n", encoding="utf-8")
        expect("离线仓库同步检出中文 README 落后", not check_repo_sync(tag, root=root)["ok"])
        (root / "README.zh-CN.md").write_text(good_readme_zh, encoding="utf-8")
        (root / "website" / "index.html").write_text(stale_site, encoding="utf-8")
        expect("离线仓库同步检出官网版本落后", not check_repo_sync(tag, root=root)["ok"])
        expect("离线同步缺失文件被拦下", not check_repo_sync(tag, root=root / "missing")["ok"])

    # HEAD 405 回退 Range GET
    def fallback_fetcher(url: str, *, method: str = "HEAD", byte_range=None, timeout: float = 30.0):
        if method == "HEAD":
            return {"status": 405, "headers": {}, "body": b""}
        return {
            "status": 206,
            "headers": {"content-range": "bytes 0-0/4096", "content-length": "1"},
            "body": b"x",
        }

    errs, detail = check_url_nonempty("https://example.invalid/a.zip", fallback_fetcher)
    expect(
        "HEAD 405 自动回退 Range GET 并读到总长",
        errs == [] and detail["bytes"] == 4096 and detail["method"] == "GET-Range",
    )

    failed = [name for name, ok in cases if not ok]
    for name, ok in cases:
        print(("✓ " if ok else "✗ ") + name)
    if failed:
        print(f"自测失败：{len(failed)} 项未通过", file=sys.stderr)
        return 1
    print(f"release_online_verify 自测通过：{len(cases)} 项。")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Fullfold 发版后线上产物验真与双语同步门禁")
    parser.add_argument("--self-test", action="store_true", help="离线自测（不联网）")
    parser.add_argument("--tag", help="目标发布 tag（缺省取 Cargo.toml workspace 版本）")
    parser.add_argument(
        "--check-repo-sync", action="store_true", help="离线检查仓库 README/官网版本同步（不联网）"
    )
    parser.add_argument(
        "--online", action="store_true", help="联网校验下载链接、字节数、SHA256SUMS 与官网入口"
    )
    parser.add_argument("--require-extension", action="store_true", help="额外要求扩展离线 zip 资产")
    parser.add_argument(
        "--deep-checksum", action="store_true", help="联网下载完整资产并核对 SHA-256（耗时）"
    )
    parser.add_argument(
        "--release-base", default=DEFAULT_RELEASE_BASE, help="Release 资产下载 URL 模板（{tag} 占位）"
    )
    parser.add_argument(
        "--website", type=Path, default=ROOT / "website/index.html", help="官网入口 HTML 路径"
    )
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)
    if args.self_test:
        return self_test()
    raw_tag = args.tag or release_verify.default_tag()
    tag = release_verify.normalize_tag(raw_tag) if raw_tag else None
    if tag is None:
        print(f"无法确定合法发布 tag（收到 {raw_tag!r}；请传 --tag vX.Y.Z）", file=sys.stderr)
        return 2
    if not args.online and not args.check_repo_sync:
        parser.print_help(sys.stderr)
        return 2
    report: dict = {"tag": tag}
    code = 0
    if args.check_repo_sync:
        sync = check_repo_sync(tag, root=ROOT)
        report["repo_sync"] = sync
        if not sync["ok"]:
            code = 1
    if args.online:
        html = args.website.read_text(encoding="utf-8") if args.website.is_file() else None
        online = verify_online(
            tag,
            release_base=args.release_base,
            require_extension=args.require_extension,
            website_html=html,
            deep_checksum=args.deep_checksum,
        )
        report["online"] = online
        if not online["ok"]:
            code = 1
    if args.json:
        print(json.dumps(report, ensure_ascii=False, indent=2))
    else:
        print(f"目标 tag：{tag}")
        if "repo_sync" in report:
            status = "✓" if report["repo_sync"]["ok"] else "✗"
            print(status + " 仓库双语/官网同步（离线）")
            for error in report["repo_sync"]["errors"]:
                print(f"  - {error}", file=sys.stderr)
        if "online" in report:
            status = "✓" if report["online"]["ok"] else "✗"
            print(status + f" 线上产物验真（{report['online']['assets_checked']} 个资产）")
            for error in report["online"]["errors"]:
                print(f"  - {error}", file=sys.stderr)
    return code


if __name__ == "__main__":
    raise SystemExit(main())
