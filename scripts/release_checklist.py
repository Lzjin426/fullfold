#!/usr/bin/env python3
"""按改动自动计算「跨平台必测项」，生成 GitHub 发版检查单（Issue）。

两台电脑协同发版：设备 A 开发自测并交棒，云端三端 CI 兜底，设备 B 跨平台补测回勾，
最后一道总闸签收。本脚本只读 git，不写仓库、不联网。

用法：
  python3 scripts/release_checklist.py                    # 最近 v* tag..HEAD
  python3 scripts/release_checklist.py --base v0.0.1 --head v0.0.2
  python3 scripts/release_checklist.py --version v0.0.3
  python3 scripts/release_checklist.py --platform windows # 只输出该平台接棒动作
  python3 scripts/release_checklist.py --json             # 结构化结果
  python3 scripts/release_checklist.py --out <仓库外临时路径>
  python3 scripts/release_checklist.py --self-test        # 规则自测，不读 git

风险分层（按改动文件自动判定，取最高值）：
  T0  文档 / CI / 测试：云端三端 CI 全绿即可，设备 B 免手工真机复测；
  T1  通用源码：本平台 2 分钟快检 + 触发文件对应功能手过一遍；
  T2  平台原生高危：双端真机逐条打勾后才能发版。

退出码：0 成功，2 用法错误或 git 状态不满足。
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from fnmatch import fnmatchcase
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
WHATS_NEW_PATH = ROOT / "crates/app/src/whats_new.rs"
CARGO_TOML_PATH = ROOT / "Cargo.toml"
PLATFORMS = ("windows", "macos", "linux")
PLATFORM_TITLES = {"windows": "Windows", "macos": "macOS", "linux": "Linux"}
TIER_RANK = {"T0": 0, "T1": 1, "T2": 2}

# 不产生跨端手工复测的改动：文档、CI 配置、测试与门禁脚本本身。
T0_PATTERNS = (
    "docs/**",
    "README*.md",
    "CONTRIBUTING.md",
    "AGENTS.md",
    "CLAUDE.md",
    "THIRD_PARTY.md",
    "LICENSE*",
    "scripts/hygiene.py",
    "scripts/licences.py",
    "scripts/release_checklist.py",
    "scripts/version_assets.py",
    "release/**",
    ".github/ISSUE_TEMPLATE/**",
    "crates/*/tests/**",
    "extension/test/**",
    "extension/*.md",
    "extension/**/*.md",
    "reports/**",
)

# 平台原生高危改动：命中即要求双端真机逐条签收。
CATEGORIES = (
    {
        "key": "snapshot",
        "title": "内嵌离线网页快照",
        "patterns": (
            "crates/app/src/snapshot_webview.rs",
            "crates/core/src/snapshot.rs",
            "crates/app/src/ui/reader_pane.rs",
            "crates/app/src/ui/reader/**",
        ),
        "rebuild_extension": False,
        "checks": {
            "windows": (
                "纯净阅读与网页快照来回切换不白屏，含 30 秒内切回",
                "快照内本地图片全部加载，无 404 / 白块",
                "展开、收起批注栏时快照宽度即时跟随，不遮挡",
                "设置 / 右键 / 导出弹窗打开时快照避让或定格，不穿帮",
                "静止画面点外链，系统浏览器打开正确页面",
                "切回图库或纯净阅读 30 秒后，WebView2 子进程回收为 0",
            ),
            "macos": (
                "纯净阅读与网页快照切换渲染正常，本地图片加载正常",
                "弹窗 / 浮层打开时快照定格且不穿帮，关闭后恢复",
                "快照内外链跳到系统默认浏览器",
                "切走后 WebView 子视图与内存释放",
            ),
            "linux": (
                "确认构建不引入 WebView 依赖",
                "「在浏览器打开离线快照」降级按钮可用",
            ),
        },
    },
    {
        "key": "window",
        "title": "窗口外观、毛玻璃、标题栏与浮层层级",
        "patterns": (
            "crates/app/src/native_glass.rs",
            "crates/app/src/overlay_pos.rs",
            "crates/app/src/motion.rs",
            "crates/app/src/ui/overlay.rs",
            "crates/app/src/ui/overlay/**",
            "crates/app/src/ui/settings_modal.rs",
            "crates/app/src/ui/settings/**",
            "crates/app/src/ui/onboarding.rs",
            "crates/app/src/lib.rs",
            "crates/app/src/app/**",
            "crates/app/src/state/**",
            "crates/app/src/ui/shared/**",
        ),
        "rebuild_extension": False,
        "checks": {
            "windows": (
                "Win11 原生毛玻璃侧栏正常，无黑框 / 白块",
                "高 DPI（125% / 150%）下文字与图标清晰",
                "最小化、最大化、还原后布局与原生子窗口位置同步",
                "浅色 / 深色主题切换后无残留色块",
            ),
            "macos": (
                "红绿灯区域与顶栏内容不重叠",
                "Retina 下文字与图标清晰，窗口圆角自然",
                "浅色 / 深色主题切换自然，无残影",
            ),
        },
    },
    {
        "key": "input",
        "title": "中文输入法、快捷键、剪贴板与系统拖拽",
        "patterns": (
            "crates/app/src/clipboard.rs",
            "crates/app/src/hotkey.rs",
            "crates/app/src/ui/toolbar.rs",
            "crates/app/src/ui/sidebar.rs",
            "crates/app/src/ui/sidebar/**",
            "crates/app/src/ui/content.rs",
            "crates/app/src/ui/content/**",
        ),
        "rebuild_extension": False,
        "checks": {
            "windows": (
                "中文输入法在搜索框、标签、批注中选词上屏，不吞字",
                "系统剪贴板粘贴图片与链接正确落库",
                "从资源管理器拖拽图片进图库 / 文件夹，入库正确且跟随预览不偏移",
            ),
            "macos": (
                "中文输入法正常上屏，不吞字",
                "Cmd 系列快捷键（搜索、新建、设置）正常",
                "从 Finder 拖拽与剪贴板粘贴正常",
            ),
        },
    },
    {
        "key": "quiet",
        "title": "Quiet 导出与含空格 / 中文路径",
        "patterns": (
            "crates/app/src/quiet_cli.rs",
            "crates/app/src/quiet_cli/**",
            "crates/app/src/bg/quiet_sync/**",
            "crates/app/src/ui/quiet_modal.rs",
            "crates/app/src/ui/quiet_modal/**",
            "crates/core/src/quiet_md.rs",
            "crates/app/src/logging.rs",
            "crates/app/src/settings.rs",
            "crates/core/src/backend.rs",
            "crates/core/src/util.rs",
        ),
        "rebuild_extension": False,
        "checks": {
            "windows": (
                "含空格 + 中文的隔离库路径下跑通 Quiet 导出（图片、公式、表格、高亮、重名处理）",
                "临时目录含空格时导出不报错",
                "确认未写入真实用户目录（隔离配置目录后再测）",
            ),
            "macos": (
                "隔离库路径下跑通 Quiet CLI 探测与导出",
                "路径与权限正常，无 EPERM / EACCES",
            ),
        },
    },
    {
        "key": "perf",
        "title": "大图缓存、缩略图、滚动与内存性能",
        "patterns": (
            "crates/app/src/image_cache.rs",
            "crates/app/src/boot_perf.rs",
            "crates/core/src/thumb.rs",
            "crates/core/src/index.rs",
            "tools/perf/**",
        ),
        "rebuild_extension": False,
        "checks": {
            "windows": (
                "复跑 `python tools/perf/run.py --mode smoke`（缓存大改跑 `full`）",
                "动图不再整帧解码，内存峰值不退化",
                "快速滚动 5 秒顺滑，无明显掉帧",
            ),
            "macos": (
                "复跑 `python tools/perf/run.py --mode smoke`（缓存大改跑 `full`）",
                "内存峰值与改动前基线对比无退化",
                "快速滚动 5 秒顺滑，无明显掉帧",
            ),
        },
    },
    {
        "key": "release",
        "title": "应用内更新、打包发布与三端依赖",
        "patterns": (
            "crates/app/src/update.rs",
            "scripts/package_release.sh",
            ".github/workflows/**",
            "Cargo.toml",
            "Cargo.lock",
            "rust-toolchain.toml",
        ),
        "rebuild_extension": False,
        "checks": {
            "windows": (
                "Cargo 版本与目标 tag 一致（hygiene.py --tag 通过），扩展与技能包按各自变更更新版本",
                "应用内更新检查与失败降级提示正常",
                "发版后抽查 Windows zip 安装启动，随包 fullfold-cli 可执行",
            ),
            "macos": (
                "Cargo 版本与目标 tag 一致（hygiene.py --tag 通过），扩展与技能包按各自变更更新版本",
                "应用内更新检查与失败降级提示正常",
                "发版后抽查 macOS dmg 安装启动，随包 fullfold-cli 可执行",
            ),
        },
    },
    {
        "key": "bridge",
        "title": "本地桥与浏览器扩展联调",
        "patterns": (
            "crates/bridge/**",
            "crates/core/src/capture.rs",
            "extension/**",
        ),
        "rebuild_extension": True,
        "checks": {
            "windows": (
                "扩展与桌面端配对连通（6 位配对码）",
                "网页文章剪藏：不自动滚屏、保留文末相关链接、离线快照完整",
                "右键存图正常入库",
            ),
            "macos": (
                "扩展与桌面端配对连通（6 位配对码）",
                "网页文章剪藏：不自动滚屏、保留文末相关链接、离线快照完整",
                "右键存图正常入库",
            ),
        },
    },
)

T1_CHECKS = {
    "windows": (
        "启动本平台应用，主界面、图库、阅读区正常渲染",
        "把触发文件对应的功能路径手工过一遍",
        "`python scripts/check.py --full` 与云端三端 CI 全绿",
    ),
    "macos": (
        "启动本平台应用，主界面、图库、阅读区正常渲染",
        "把触发文件对应的功能路径手工过一遍",
        "`python scripts/check.py --full` 与云端三端 CI 全绿",
    ),
    "linux": (
        "启动本平台应用，主界面、图库、阅读区正常渲染",
        "把触发文件对应的功能路径手工过一遍",
        "`python scripts/check.py --full` 与云端三端 CI 全绿",
    ),
}

PLATFORM_HINTS = {
    "windows": "启动前把 APPDATA、LOCALAPPDATA、TEMP 指向仓库外的临时目录（路径不要带空格），不碰真实图库。",
    "macos": "把 HOME 指向仓库外的临时目录，或使用隔离配置目录；不碰真实图库与正式设置。",
    "linux": "把 HOME、XDG_CONFIG_HOME 指向仓库外的临时目录；不碰真实图库与正式设置。",
}

REBUILD_BANNER = (
    "**先重编浏览器扩展**：`cd extension && npm ci && npm run build`（或 `./scripts/package_extension_dev.sh` 打开发预览包）；"
    "日常开发与普通开发打包保持 `manifest.json` / `package.json` / `package-lock.json` 为已发布基线"
    "（见 `release/extension-version.json`），构建自动给 `version_name` 加开发后缀，不升号；"
    "只有明确正式发版才允许 patch +1（禁止跳号），并由 `scripts/package_release.sh <tag> --only-ext` 打包、"
    "拒绝带开发标记的产物（`scripts/extension_version.py` 核对），然后到浏览器扩展管理页点刷新"
    "（否则测到的是旧版插件）。"
)


# ---------------------------------------------------------------- 规则匹配


def _dir_prefixes(path: str) -> list[str]:
    parts = path.split("/")
    return ["/".join(parts[:i]) for i in range(1, len(parts))]


def matches(path: str, pattern: str) -> bool:
    """`dir/**` 形式按目录前缀匹配，其余按 glob 匹配整条路径。"""
    if pattern.endswith("/**"):
        base = pattern[:-3]
        if fnmatchcase(path, base):
            return True
        return any(fnmatchcase(prefix, base) for prefix in _dir_prefixes(path))
    return fnmatchcase(path, pattern)


def classify(path: str) -> tuple[str, str | None, bool]:
    """返回 (风险等级, 高危类别 key 或 None, 是否要求重编扩展)。"""
    for pattern in T0_PATTERNS:
        if matches(path, pattern):
            return "T0", None, False
    for category in CATEGORIES:
        for pattern in category["patterns"]:
            if matches(path, pattern):
                return "T2", str(category["key"]), bool(category["rebuild_extension"])
    return "T1", None, False


def analyse(paths: list[str]) -> dict:
    """把改动文件汇总成风险等级、高危类别与各平台必测项。"""
    unique: list[str] = []
    seen: set[str] = set()
    for path in paths:
        if path and path not in seen:
            seen.add(path)
            unique.append(path)

    tier = "T0"
    rebuild = False
    tier_files: dict[str, list[str]] = {"T0": [], "T1": [], "T2": []}
    hits: dict[str, dict] = {}

    for path in unique:
        file_tier, key, needs_rebuild = classify(path)
        tier_files[file_tier].append(path)
        if TIER_RANK[file_tier] > TIER_RANK[tier]:
            tier = file_tier
        rebuild = rebuild or needs_rebuild
        if key is not None:
            entry = hits.setdefault(key, {"key": key, "files": []})
            entry["files"].append(path)

    categories = []
    for category in CATEGORIES:
        hit = hits.get(str(category["key"]))
        if hit:
            categories.append(
                {
                    "key": category["key"],
                    "title": category["title"],
                    "files": sorted(hit["files"]),
                    "checks": {p: list(v) for p, v in category["checks"].items()},
                }
            )

    return {
        "files": unique,
        "tier": tier,
        "tier_files": tier_files,
        "rebuild_extension": rebuild,
        "categories": categories,
    }


# ---------------------------------------------------------------- Markdown


def _bullet_list(items: list[str], prefix: str = "- [ ] ") -> list[str]:
    return [f"{prefix}{item}" for item in items]


def _file_list(files: list[str], limit: int = 12) -> str:
    shown = "、".join(f"`{name}`" for name in files[:limit])
    if len(files) > limit:
        shown += f" … 等 {len(files)} 个"
    return shown


def _summary_lines(result: dict, base: str, head: str, version: str | None) -> list[str]:
    tier = result["tier"]
    notes = {
        "T0": "文档 / CI / 测试改动：云端三端 CI 全绿即可，设备 B 免手工真机复测。",
        "T1": "通用界面与逻辑改动：设备 B 做本平台 2 分钟快检。",
        "T2": "平台原生高危改动：设备 B 必须逐条真机签收。",
    }
    lines = [
        "| 项目 | 值 |",
        "|---|---|",
        f"| 目标版本 | {version or '未指定（发版前用 --version 补上）'} |",
        f"| 对比区间 | `{base}..{head}` |",
        f"| 改动文件数 | {len(result['files'])} |",
        f"| 最高风险等级 | **{tier}**（{notes[tier]}） |",
        f"| 需重编浏览器扩展 | {'是' if result['rebuild_extension'] else '否'} |",
    ]
    if result["categories"]:
        titles = "、".join(category["title"] for category in result["categories"])
        lines.append(f"| 命中高危类别 | {titles} |")
    return lines


def render_full(result: dict, base: str, head: str, version: str | None) -> str:
    title = f"# Release {version} 跨设备发版测试清单" if version else "# 跨设备发版测试清单"
    lines = [title, ""]
    lines.append(
        "> 由 `python scripts/release_checklist.py` 生成，可直接粘贴进 GitHub Issue。"
        "测试记录只回填 Issue，不提交进 git 仓库。"
    )
    lines += ["", "## 摘要", ""] + _summary_lines(result, base, head, version)

    if result["rebuild_extension"]:
        lines += ["", f"> ⚠️ {REBUILD_BANNER}"]

    lines += ["", "## 一、设备 A（开发端）交接自检", ""]
    lines += _bullet_list(
        [
            "`python scripts/check.py --full` 全绿",
            "`python scripts/hygiene.py --tag <版本>` 通过（本次要发版时必做）",
            "README.md 与 README.zh-CN.md 的功能描述与「Recent updates / 更新记录」已同步本次版本；面向用户的 docs/ 如接口或用法有变一并更新",
            "本机隔离库跑通本次改动的功能路径（配置目录指向临时目录，不碰真实图库）",
            "已知未覆盖项写在本 Issue 评论里，交给设备 B 重点补测",
        ]
    )

    lines += ["", "## 二、云端三端 CI 自动体检", ""]
    lines += _bullet_list(
        [
            "`hygiene-and-extension` 全绿（卫生门禁 + 第三方许可 + 扩展测试与构建）",
            "三端 Rust 矩阵全绿（Linux / Windows / macOS 各一份）",
        ]
    )

    lines += ["", "## 三、设备 B（跨平台补测端）必测清单"]
    if result["rebuild_extension"]:
        lines += ["", f"> ⚠️ {REBUILD_BANNER}"]

    for platform in PLATFORMS:
        lines += ["", f"### {PLATFORM_TITLES[platform]}"]
        boxes: list[str] = []
        for category in result["categories"]:
            checks = category["checks"].get(platform) or []
            if not checks:
                continue
            boxes.append(f"- **{category['title']}**（触发文件：{_file_list(category['files'])}）")
            boxes.extend(["  " + line for line in _bullet_list(list(checks))])
        if not boxes and result["tier"] == "T1":
            boxes.append(f"- **通用快检**（触发文件：{_file_list(result['files'])}）")
            boxes.extend(["  " + line for line in _bullet_list(list(T1_CHECKS[platform]))])
        if boxes:
            lines += ["", f"> 环境：{PLATFORM_HINTS[platform]}", ""]
            lines += boxes
        else:
            lines += ["", "本次无强制手工项，云端 CI 通过即可。"]

    lines += ["", "## 四、发版总闸签收", ""]
    lines += _bullet_list(
        [
            "版本号与 tag 完全一致：`python scripts/hygiene.py --tag <版本>` 通过",
            "双端必测清单全部勾选，Issue 里写明验证结论（若附截图或日志片段须已脱敏、不含本机路径与真实库数据）",
            "维护者明确同意发版，再执行打 tag 与发布",
        ]
    )
    lines += ["", "## 五、发版后双端抽查（必做）", ""]
    lines += _bullet_list(
        [
            "`SHA256SUMS.txt` 与全部下载产物逐一比对一致",
            "线上更新中转已刷新到新版本：`https://api.fullfold.xyz/v1/latest.json` 返回 200、`tag_name` 为 `<版本>` 且 `X-Fullfold-Cache` 非 `STALE`",
            "官网已部署并校验线上域名：`https://fullfold.xyz/` 首页下载链接全部指向新版本、旧版本号清零、关键子页返回 200（零插件商店链接）",
            "`python3 scripts/release_online_verify.py --tag <版本> --online --check-repo-sync` 实测线上官网与更新中转通过",
            "**Windows**：`setup.exe` 安装/卸载正常；卸载后用户 PATH 无残留、本地图库不受影响；首次启动 SmartScreen 提示可继续",
            "**macOS**：dmg 挂载、拖入 `/Applications` 正常；当前 ad-hoc 未公证，确认 Gatekeeper 提示与 `xattr` 放行步骤有效",
            "双端随包 `fullfold-cli` 可执行；应用内更新检查与失败降级正常",
        ]
    )
    lines += ["", f"<sub>触发文件：{_file_list(result['files'], 40)}</sub>"]
    return "\n".join(lines)


def render_platform(result: dict, platform: str, base: str, head: str, version: str | None) -> str:
    title = f"# 设备 B 接棒：{PLATFORM_TITLES[platform]}"
    if version:
        title += f"（{version}）"
    lines = [title, ""]
    lines.append(f"> 由 `python scripts/release_checklist.py --platform {platform}` 生成。")
    lines += ["", "## 摘要", ""] + _summary_lines(result, base, head, version)
    if result["rebuild_extension"]:
        lines += ["", f"> ⚠️ {REBUILD_BANNER}"]

    lines += ["", "## 接棒动作", ""]
    actions = ["拉取最新代码，确认 `git status --short` 干净"]
    if result["rebuild_extension"]:
        actions.append("先重编浏览器扩展：`cd extension && npm ci && npm run build`，再到扩展管理页点刷新")
    actions.append("按摘要里的风险等级确认本平台要测的范围")
    actions.append("测完回到 GitHub Issue 勾选本平台对应的条目，写明结果（如附截图或日志片段先脱敏）")
    lines += _bullet_list(actions)
    lines += ["", f"> 环境：{PLATFORM_HINTS[platform]}"]

    lines += ["", "## 本平台必测项"]
    boxes: list[str] = []
    for category in result["categories"]:
        checks = category["checks"].get(platform) or []
        if not checks:
            continue
        boxes.append(f"### {category['title']}")
        boxes.append(f"触发文件：{_file_list(category['files'])}")
        boxes.append("")
        boxes += _bullet_list(list(checks))
        boxes.append("")
    if boxes:
        lines += [""] + boxes
    elif result["tier"] == "T0":
        lines += ["", "本次无强制手工项，云端 CI 通过即可。"]
    else:
        lines += ["", "### 通用快检", "", f"触发文件：{_file_list(result['files'])}", ""]
        lines += _bullet_list(list(T1_CHECKS[platform]))

    lines += ["", "## 回勾提醒", ""]
    lines += _bullet_list(
        [
            "在 GitHub Issue 里勾选本平台条目，写明验证结论（附截图/日志片段须脱敏）",
            "发现平台坑：修完回推后只需补测受影响项，并在 Issue 里说明原因",
            "未测完不要把清单勾满，发版总闸以 Issue 勾选状态为准",
        ]
    )
    return "\n".join(lines)


def build_json(result: dict, base: str, head: str, version: str | None) -> dict:
    return {
        "base": base,
        "head": head,
        "version": version,
        "tier": result["tier"],
        "files": result["files"],
        "tier_files": result["tier_files"],
        "rebuild_extension": result["rebuild_extension"],
        "categories": result["categories"],
    }


# ---------------------------------------------------------------- git


class GitError(RuntimeError):
    pass


def run_git(args: list[str]) -> str:
    proc = subprocess.run(
        ["git", *args],
        cwd=ROOT,
        capture_output=True,
        encoding="utf-8",
        errors="replace",
    )
    if proc.returncode != 0:
        raise GitError((proc.stderr or proc.stdout).strip() or f"git {' '.join(args)} 失败")
    return proc.stdout


def verify_ref(ref: str) -> str:
    try:
        return run_git(["rev-parse", "--verify", "--quiet", f"{ref}^{{commit}}"]).strip()
    except GitError:
        raise GitError(f"引用不存在：{ref}（确认拼写，或先 git fetch --tags）")


def nearest_tag(head: str) -> str:
    try:
        return run_git(["describe", "--tags", "--abbrev=0", "--match", "v[0-9]*", head]).strip()
    except GitError:
        raise GitError(
            "找不到可作为基准的 v* tag：请用 --base 指定基准引用（如 --base <上一个 tag> 或某个提交）。"
        )


def changed_files(base: str, head: str) -> list[str]:
    raw = run_git(["diff", "--name-only", "-z", "--no-renames", f"{base}..{head}"])
    return [item for item in raw.split("\0") if item]


# ---------------------------------------------------------------- 自测


def self_test() -> int:
    cases: list[tuple[str, bool, str]] = []

    def expect(name: str, ok: bool, detail: str = "") -> None:
        cases.append((name, ok, detail))

    def tier_of(path: str) -> str:
        return classify(path)[0]

    # T0：文档、CI、测试与门禁脚本
    expect("T0 文档", tier_of("docs/CORE-API.md") == "T0")
    expect("T0 根 README", tier_of("README.zh-CN.md") == "T0")
    expect("T0 门禁脚本", tier_of("scripts/hygiene.py") == "T0")
    expect("T0 版本资产脚本", tier_of("scripts/version_assets.py") == "T0")
    expect("T0 版本资产登记表", tier_of("release/version-assets.json") == "T0")
    expect("T0 issue 模板", tier_of(".github/ISSUE_TEMPLATE/release-checklist.md") == "T0")
    expect("T0 core 测试", tier_of("crates/core/tests/backend.rs") == "T0")
    expect("T0 扩展测试优先于扩展高危", tier_of("extension/test/mock-bridge.mjs") == "T0")
    expect("T0 扩展说明文档", tier_of("extension/README.md") == "T0")
    expect("T0 内部报告删除", tier_of("reports/lead-acceptance-v1.md") == "T0")

    # T2：七个平台原生高危类别
    snapshot = classify("crates/app/src/snapshot_webview.rs")
    expect("T2 网页快照", snapshot[0] == "T2" and snapshot[1] == "snapshot")
    expect("T2 快照读取页", classify("crates/app/src/ui/reader/mod.rs")[1] == "snapshot")
    expect("T2 毛玻璃窗口", classify("crates/app/src/native_glass.rs")[1] == "window")
    expect("T2 入口接线", classify("crates/app/src/lib.rs")[1] == "window")
    expect("T2 拆分窗口代码", classify("crates/app/src/app/window_render.rs")[1] == "window")
    expect("T2 拆分 Quiet 代码", classify("crates/app/src/quiet_cli/staging.rs")[1] == "quiet")
    expect("T2 中文输入法", classify("crates/app/src/clipboard.rs")[1] == "input")
    expect("T2 Quiet 导出", classify("crates/app/src/quiet_cli.rs")[1] == "quiet")
    expect("T2 大图缓存", classify("crates/app/src/image_cache.rs")[1] == "perf")
    expect("T2 发布依赖", classify("Cargo.toml")[1] == "release")
    expect("T2 工作流", classify(".github/workflows/ci.yml")[1] == "release")

    # 扩展重编：只有桥 / 扩展相关改动才要求重编
    expect("扩展改动要求重编", classify("extension/src/background.js")[2] is True)
    expect("桥改动要求重编", classify("crates/bridge/src/http.rs")[2] is True)
    expect("快照改动不要求重编", classify("crates/app/src/snapshot_webview.rs")[2] is False)

    # T1：其余源码与未知兜底
    expect("T1 通用源码", tier_of("crates/core/src/meta.rs") == "T1")
    expect("T1 未知新文件兜底", tier_of("crates/app/src/new_feature.rs") == "T1")
    expect("T1 工具脚本", tier_of("tools/misc.py") == "T1")

    # 聚合
    t0_only = analyse(["docs/a.md", "README.md"])
    expect(
        "全 T0 聚合为 T0",
        t0_only["tier"] == "T0" and t0_only["categories"] == [] and t0_only["rebuild_extension"] is False,
    )
    mixed = analyse(["docs/a.md", "crates/core/src/meta.rs"])
    expect("文档 + 源码聚合为 T1", mixed["tier"] == "T1")
    hot = analyse(["crates/core/src/meta.rs", "crates/app/src/lib.rs"])
    expect("源码 + 高危聚合为 T2", hot["tier"] == "T2")
    expect(
        "去重后触发文件只算一次",
        len(analyse(["crates/app/src/lib.rs", "crates/app/src/lib.rs"])["files"]) == 1,
    )
    expect(
        "快照改动命中两类时不重复",
        [c["key"] for c in hot["categories"]] == ["window"],
    )

    # Markdown 渲染
    snapshot_result = analyse(["crates/app/src/snapshot_webview.rs", "docs/a.md"])
    full_md = render_full(snapshot_result, "v0.0.2", "HEAD", "v0.0.3")
    expect("Markdown 含标题与四段", full_md.count("## ") >= 4 and full_md.startswith("# Release v0.0.3"))
    expect("Markdown 含勾选框", "- [ ] " in full_md)
    expect("Markdown 含触发文件", "snapshot_webview.rs" in full_md)
    expect("无扩展改动时不提示重编", "npm ci" not in full_md)

    bridge_result = analyse(["extension/src/content.js"])
    bridge_md = render_full(bridge_result, "v0.0.2", "HEAD", None)
    expect("扩展改动出现重编警告", "npm ci" in bridge_md and "npm run build" in bridge_md)

    windows_md = render_platform(bridge_result, "windows", "v0.0.2", "HEAD", None)
    expect("单平台输出含本平台", "Windows" in windows_md)
    expect("单平台输出不含其它平台", "macOS" not in windows_md and "Linux" not in windows_md)

    t0_md = render_full(t0_only, "v0.0.2", "HEAD", None)
    expect("T0 清单明确免手工复测", "云端 CI 通过即可" in t0_md)

    t1_result = analyse(["crates/core/src/meta.rs"])
    t1_md = render_platform(t1_result, "linux", "v0.0.2", "HEAD", None)
    expect("T1 单平台给通用快检", "通用快检" in t1_md)
    t1_full = render_full(t1_result, "v0.0.2", "HEAD", None)
    expect("T1 完整清单给通用快检", t1_full.count("通用快检") == 3)
    expect("T1 不写成免手工", "本次无强制手工项" not in t1_full)

    linux_result = analyse(["crates/app/src/native_glass.rs"])
    linux_md = render_full(linux_result, "v0.0.2", "HEAD", None)
    expect("无 Linux 条目的平台写明免测", "本次无强制手工项" in linux_md)

    # JSON 结构
    payload = build_json(snapshot_result, "v0.0.2", "HEAD", "v0.0.3")
    expect(
        "JSON 字段完整",
        set(payload) == {
            "base",
            "head",
            "version",
            "tier",
            "files",
            "tier_files",
            "rebuild_extension",
            "categories",
        },
    )
    expect("JSON 可序列化", isinstance(json.dumps(payload, ensure_ascii=False), str))

    # 发版亮点登记
    sample_cargo = '[workspace]\nmembers = ["crates/app"]\n\n[workspace.package]\nversion = "1.2.3"\nedition = "2024"\n'
    expect("从 workspace 读取版本号", workspace_version(sample_cargo) == "1.2.3")
    sample_whats_new = '''pub const RELEASES: &[Release] = &[Release {
    version: "1.2.3",
    highlights: &[Highlight { title: "标题", detail: "说明" }],
}];'''
    expect("已登记版本通过核对", whats_new_audit("1.2.3", sample_whats_new) == [])
    expect(
        "未登记版本被拦下",
        whats_new_audit("1.2.4", sample_whats_new) != [],
    )
    empty_whats_new = '''Release {
    version: "1.2.3",
    highlights: &[],
}'''
    expect(
        "空亮点被拦下",
        whats_new_audit("1.2.3", empty_whats_new) != [],
    )
    blank_title_whats_new = '''pub const RELEASES: &[Release] = &[Release {
    version: "1.2.3",
    highlights: &[Highlight { title: "  ", detail: "说明" }],
}];'''
    expect(
        "空标题被拦下",
        whats_new_audit("1.2.3", blank_title_whats_new) != [],
    )
    blank_detail_whats_new = '''pub const RELEASES: &[Release] = &[Release {
    version: "1.2.3",
    highlights: &[Highlight { title: "标题", detail: "" }],
}];'''
    expect(
        "空说明被拦下",
        whats_new_audit("1.2.3", blank_detail_whats_new) != [],
    )
    polluted_whats_new = '''pub const RELEASES: &[Release] = &[Release {
    version: "1.2.3",
    highlights: &[Highlight { title: "标题", detail: "说明" }],
}];

#[cfg(test)]
mod tests {
    fn sample() -> Release {
        Release { version: "1.2.3", highlights: &[Highlight { title: "", detail: "" }] }
    }
}'''
    expect(
        "测试段示例条目不污染发版核对",
        whats_new_audit("1.2.3", polluted_whats_new) == [],
    )
    expect("真实仓库当前版本已登记亮点", whats_new_audit_repo() == [], "; ".join(whats_new_audit_repo()))

    # 路径匹配
    expect("目录通配匹配子目录", matches("docs/images/a.png", "docs/**"))
    expect("测试通配匹配任意 crate", matches("crates/bridge/tests/x.rs", "crates/*/tests/**"))
    expect("扩展通配匹配源码", matches("extension/src/popup.js", "extension/**"))
    expect("通配不跨包误匹配", not matches("crates/app/src/api.rs", "crates/*/tests/**"))

    failed = [name for name, ok, _ in cases if not ok]
    for name, ok, _ in cases:
        print(("✓ " if ok else "✗ ") + name)
    if failed:
        print(f"\n自测失败：{len(failed)} 项未通过", file=sys.stderr)
        return 1
    print(f"\n自测通过：{len(cases)} 项规则正反用例。")
    return 0


# ---------------------------------------------------------------- 发版亮点登记核对


def workspace_version(source: str) -> str | None:
    """从根 Cargo.toml 的 `[workspace.package]` 里取当前版本号。"""
    in_section = False
    for line in source.splitlines():
        stripped = line.strip()
        if stripped.startswith("["):
            in_section = stripped == "[workspace.package]"
            continue
        if in_section:
            match = re.match(r'version\s*=\s*"([^"]+)"', stripped)
            if match:
                return match.group(1)
    return None


def whats_new_audit(version: str, source: str) -> list[str]:
    """核对 `whats_new.rs` 是否登记了该版本，且亮点标题/说明均非空。

    只在 `RELEASES` 定义切片里查找，避免文件后半段的 `#[cfg(test)]`
    示例条目被误当成真实发版数据（或者反过来掩盖漏登记）。
    """
    start = source.find("pub const RELEASES")
    if start == -1:
        return ["whats_new.rs 里找不到 RELEASES 定义"]
    end = source.find("];", start)
    if end == -1:
        return ["whats_new.rs 的 RELEASES 定义不完整（缺少 `];` 收尾）"]
    section = source[start:end]
    for block in section.split("Release {")[1:]:
        match = re.search(r'version:\s*"([^"]+)"', block)
        if not match or match.group(1) != version:
            continue
        titles = [
            title.strip()
            for title in re.findall(r'title:\s*"((?:[^"\\]|\\.)*)"', block)
        ]
        details = [
            detail.strip()
            for detail in re.findall(r'detail:\s*"((?:[^"\\]|\\.)*)"', block)
        ]
        errors: list[str] = []
        if not titles:
            errors.append(f"whats_new.rs 里 v{version} 没有填写任何亮点标题")
        if any(not title for title in titles):
            errors.append(f"whats_new.rs 里 v{version} 存在空亮点标题")
        if len(details) != len(titles):
            errors.append(f"whats_new.rs 里 v{version} 的 title/detail 数量不一致")
        if any(not detail for detail in details):
            errors.append(f"whats_new.rs 里 v{version} 存在空亮点说明")
        return errors
    return [f"whats_new.rs 尚未登记当前版本 v{version} 的更新亮点"]


def whats_new_audit_repo() -> list[str]:
    """真实仓库核对：当前 Cargo.toml 版本必须有非空的离线亮点条目。"""
    try:
        cargo = CARGO_TOML_PATH.read_text(encoding="utf-8")
        source = WHATS_NEW_PATH.read_text(encoding="utf-8")
    except OSError as exc:
        return [f"读取发版亮点文件失败：{exc}"]
    version = workspace_version(cargo)
    if not version:
        return ["无法从 Cargo.toml 的 [workspace.package] 读取当前版本号"]
    return whats_new_audit(version, source)


# ---------------------------------------------------------------- 入口


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description="按改动生成跨设备发版测试清单")
    parser.add_argument("--base", help="基准引用（默认取距离 --head 最近的 v* tag）")
    parser.add_argument("--head", default="HEAD", help="目标引用，默认 HEAD")
    parser.add_argument("--version", help="目标版本，如 v0.0.3")
    parser.add_argument(
        "--platform",
        choices=("all", "windows", "macos", "linux"),
        default="all",
        help="all 出完整 GitHub 检查单；单平台只出接棒动作与必测项",
    )
    parser.add_argument("--out", help="写入文件（请放仓库外临时目录，不要提交）")
    parser.add_argument("--json", action="store_true", help="输出结构化结果")
    parser.add_argument("--self-test", action="store_true", help="只跑规则自测")
    args = parser.parse_args(argv)

    if args.self_test:
        return self_test()

    whats_new_errors = whats_new_audit_repo()
    if whats_new_errors:
        for message in whats_new_errors:
            print(f"✗ {message}", file=sys.stderr)
        print(
            "发版前请先在 crates/app/src/whats_new.rs 补齐当前版本的更新亮点。",
            file=sys.stderr,
        )
        return 2

    try:
        head_sha = verify_ref(args.head)
        if args.base:
            base = args.base
            base_sha = verify_ref(base)
        else:
            base = nearest_tag(args.head)
            base_sha = verify_ref(base)
        if base_sha == head_sha:
            print(
                "基准与目标指向同一个提交：请用 --base 指定上一个 tag 或该提交的父提交。",
                file=sys.stderr,
            )
            return 2
        paths = changed_files(base_sha, head_sha)
    except GitError as exc:
        print(str(exc), file=sys.stderr)
        return 2

    if not paths:
        print(
            f"`{base}..{args.head}` 之间没有文件差异：确认基准是否正确（换 --base 或先提交改动）。",
            file=sys.stderr,
        )
        return 2

    result = analyse(paths)

    if args.json:
        print(json.dumps(build_json(result, base, args.head, args.version), ensure_ascii=False, indent=2))
        return 0

    if args.platform == "all":
        text = render_full(result, base, args.head, args.version)
    else:
        text = render_platform(result, args.platform, base, args.head, args.version)

    if args.out:
        target = Path(args.out).expanduser()
        if not target.is_absolute():
            target = (Path.cwd() / target).resolve()
        try:
            repo = ROOT.resolve()
            target.relative_to(repo)
        except ValueError:
            pass
        else:
            print(
                f"提示：{target} 在仓库内，验收记录不要提交进 git；建议写到仓库外的临时目录。",
                file=sys.stderr,
            )
        try:
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(text + "\n", encoding="utf-8", newline="\n")
        except OSError as exc:
            print(f"写入失败：{exc}", file=sys.stderr)
            return 2
        print(f"已写入 {target}")
        return 0

    print(text)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
