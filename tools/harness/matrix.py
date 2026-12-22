#!/usr/bin/env python3
"""Fullfold 5 维防翻车交叉矩阵 + 6 条核心回归 + 性能红线统一入口。

用法：
  python tools/harness/matrix.py --all                 # 跑全部矩阵（按平台能力跳过不可用项）
  python tools/harness/matrix.py --matrix 4 --out <仓库外目录>
  python tools/harness/matrix.py --matrix 5 --ci-safe  # 发版前门禁可用的 CI-safe 子集
  python tools/harness/matrix.py --matrix core,perf
  python tools/harness/matrix.py --self-test

平台能力：
  - 默认 CI-safe：扩展故障注入、老图库升级、真实样本导出 + headless Chromium 布局对照、
    夹具与断言契约、自测实跑；未显式 `--gui` 时真机项显式 required skip/partial（不假绿）。
  - 真机（Windows 隔离桌面/VM 或 macOS 夜间闭环）：显式 `--gui --allow-focus-steal
    --build-devtools`（或 `--binary <debug devtools fullfold>`）驱动 `gui_matrix.py`
    真实窗口，覆盖矩阵 1/2/3 与 core-01..04；`--strict` 下必需真机项缺测即失败。
报告与夹具默认写入系统临时目录（仓库外）；`--out` 指向仓库内会被拒绝。
退出码：0 无失败（skipped 在 --strict 下视为失败），1 有失败，2 用法/环境错误。
"""

from __future__ import annotations

import argparse
import importlib.util
import json
import os
import re
import shutil
import sys
import time
import unittest
from dataclasses import dataclass, field
from pathlib import Path

HARNESS_DIR = Path(__file__).resolve().parent
if str(HARNESS_DIR) not in sys.path:
    sys.path.insert(0, str(HARNESS_DIR))

import assertions  # noqa: E402
import fixtures  # noqa: E402
import matrix_catalog as catalog  # noqa: E402
import perf_gate  # noqa: E402
import sample_states  # noqa: E402
from matrix_lib import (  # noqa: E402
    EXTENSION_DIR,
    ROOT,
    Capabilities,
    CheckResult,
    Finding,
    MatrixError,
    MatrixResult,
    Stopwatch,
    check_from_command,
    detect_capabilities,
    finding,
    is_inside_repo,
    isolated_child_env,
    now_iso,
    run_command,
    safe_out_dir,
    skip,
    tail,
    temp_work,
    write_report,
)


def _load_run_module():
    path = HARNESS_DIR / "run.py"
    spec = importlib.util.spec_from_file_location("fullfold_harness_run_for_matrix", path)
    module = importlib.util.module_from_spec(spec)
    assert spec is not None and spec.loader is not None
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


def load_gui_matrix():
    """加载真机 GUI 运行器；缺失时返回明确缺口说明而不是抛异常。"""
    try:
        import gui_matrix  # type: ignore
    except ImportError as exc:
        return None, f"真机 GUI 运行器 gui_matrix.py 加载失败：{exc}"
    return gui_matrix, None


@dataclass
class Ctx:
    args: argparse.Namespace
    caps: Capabilities
    out_dir: Path
    work_dir: Path
    started_at: str = field(default_factory=now_iso)
    temp_dirs: list[Path] = field(default_factory=list)

    def sub_work(self, name: str) -> Path:
        path = self.work_dir / name
        path.mkdir(parents=True, exist_ok=True)
        return path


# ---------------------------------------------------------------------------
# 通用检查
# ---------------------------------------------------------------------------


def _findings_check(
    check_id: str,
    title: str,
    findings: list[Finding],
    *,
    started: float = 0.0,
    kind: str = "real",
) -> CheckResult:
    fails = [f for f in findings if f.status == "fail"]
    passes = [f for f in findings if f.status == "pass"]
    skips = [f for f in findings if f.status == "skip"]
    required_skips = [f for f in skips if not f.optional]
    optional_skips = [f for f in skips if f.optional]
    if fails:
        status = "fail"
        detail = f"{len(passes)} 项通过 / {len(fails)} 项失败 / {len(skips)} 项跳过；" + "；".join(
            f"{f.id}: {f.detail}" for f in fails[:4]
        )
    elif passes:
        if required_skips:
            status = "partial"
            detail = f"{len(passes)} 项通过 / {len(required_skips)} 项必需跳过 / {len(optional_skips)} 项可选跳过"
        elif optional_skips:
            status = "partial"
            detail = f"{len(passes)} 项通过 / {len(optional_skips)} 项平台可选跳过（不计入通过）"
        else:
            status = "pass"
            detail = f"{len(passes)} 项通过"
    else:
        status = "skip"
        detail = skips[0].detail if skips else "无检查项"
    duration = int((time.monotonic() - started) * 1000) if started else 0
    return CheckResult(
        check_id,
        title,
        status,
        duration,
        detail,
        findings=findings,
        kind=kind,
        optional_skips=len(optional_skips),
        required_skips=len(required_skips),
    )


def _scenario_parse_check(scenario_names: list[str]) -> CheckResult:
    harness_run = _load_run_module()
    findings: list[Finding] = []
    for name in scenario_names:
        path = HARNESS_DIR / "scenarios" / name
        if not path.is_file():
            findings.append(finding(f"scenario.{name}", name, False, "剧本文件缺失"))
            continue
        try:
            steps = harness_run.parse_plan(path.read_text(encoding="utf-8"))
        except Exception as exc:  # noqa: BLE001
            findings.append(finding(f"scenario.{name}", name, False, f"解析失败：{exc}"))
            continue
        graceful = any(harness_run.is_graceful_exit_step(step) for step in steps)
        findings.append(
            finding(
                f"scenario.{name}",
                name,
                len(steps) > 0 and graceful,
                f"{len(steps)} 步，含优雅退出：{graceful}",
            )
        )
    return _findings_check("scenarios.parse", "剧本语法与优雅退出校验（契约自测）", findings, kind="contract")


# ---------------------------------------------------------------------------
# 矩阵 1：跨功能状态交叉
# ---------------------------------------------------------------------------


def _matrix1_contracts() -> CheckResult:
    findings: list[Finding] = []
    # 正例：原生视图返回后成功写入中英文
    timeline, expectations = sample_states.focus_timeline()
    good_focus = assertions.check_focus_return(timeline, expectations)
    findings.append(
        finding(
            "m1.focus-contract.valid",
            "焦点回流断言正例通过",
            not any(f.status == "fail" for f in good_focus),
            "；".join(f"{f.id}:{f.detail}" for f in good_focus if f.status == "fail") or f"{len(good_focus)} 项通过",
        )
    )
    # 反例：丢字/未获焦点必须判失败
    broken = json.loads(json.dumps(timeline, ensure_ascii=False))
    for step in broken:
        if step["label"] == "after-return":
            step["state"]["matrix"]["focus"]["dialog"]["input_text"] = ""
            step["state"]["matrix"]["focus"]["dialog"]["input_focused"] = False
    bad_focus = assertions.check_focus_return(broken, expectations)
    findings.append(
        finding(
            "m1.focus-contract.inject",
            "焦点回流断言可检出丢字/失焦",
            any(f.status == "fail" for f in bad_focus),
            "注入空文本与失焦后正确判失败" if any(f.status == "fail" for f in bad_focus) else "未检出注入缺陷",
        )
    )

    # 视频：正例 + 注入中断/归零
    video = sample_states.video_timeline()
    good_video = assertions.check_video_interaction(
        video, menu_label="menu", anno_expect={"anno-open": True, "anno-close": False}
    )
    findings.append(
        finding(
            "m1.video-contract.valid",
            "视频交互断言正例通过",
            not any(f.status == "fail" for f in good_video),
            "；".join(f"{f.id}:{f.detail}" for f in good_video if f.status == "fail") or f"{len(good_video)} 项通过",
        )
    )
    paused = json.loads(json.dumps(video, ensure_ascii=False))
    for step in paused:
        if step["label"] == "menu":
            step["state"]["video_tasks"]["playback"]["playing"] = False
            step["state"]["video_tasks"]["playback"]["sec"] = 0.0
    bad_video = assertions.check_video_interaction(
        paused, menu_label="menu", anno_expect={"anno-open": True, "anno-close": False}
    )
    findings.append(
        finding(
            "m1.video-contract.inject",
            "视频交互断言可检出暂停与进度归零",
            any(f.status == "fail" for f in bad_video),
            "注入暂停与 0 秒后正确判失败" if any(f.status == "fail" for f in bad_video) else "未检出注入缺陷",
        )
    )

    # 顶栏坐标锁：正例 + 1px 偏移必失败
    states, labels = sample_states.panel_states()
    good_lock = assertions.check_topbar_lock(states, labels=labels)
    findings.append(
        finding(
            "m1.topbar-contract.valid",
            "顶栏坐标锁正例通过",
            not any(f.status == "fail" for f in good_lock),
            "；".join(f"{f.id}:{f.detail}" for f in good_lock if f.status == "fail") or f"{len(good_lock)} 项通过",
        )
    )
    drifted = json.loads(json.dumps(states, ensure_ascii=False))
    drifted[3]["rects"]["reader_tools"]["rp:more"][0] += 1.0
    bad_lock = assertions.check_topbar_lock(drifted, labels=labels)
    findings.append(
        finding(
            "m1.topbar-contract.inject",
            "顶栏坐标锁可检出 1px 偏移",
            any(f.status == "fail" for f in bad_lock),
            "注入 1px 偏移后正确判失败" if any(f.status == "fail" for f in bad_lock) else "未检出注入缺陷",
        )
    )
    return _findings_check("m1.assertion-contracts", "矩阵 1 断言契约（正例 + 缺陷注入反例）", findings, kind="contract")


def run_matrix1(ctx: Ctx) -> MatrixResult:
    result = MatrixResult(
        "matrix1",
        "跨功能状态交叉矩阵",
        next(m["description"] for m in catalog.MATRICES if m["id"] == "matrix1"),
        problem_statement="原生子视图返回后输入法/焦点回流、视频播放中交互不打断、面板开关不推歪顶栏坐标。",
        started_at=now_iso(),
    )
    watch = Stopwatch()
    result.add(_scenario_parse_check(["core-01-focus-return.txt", "core-02-video-interaction.txt"]))
    result.add(_matrix1_contracts())
    gui_finding: list[Finding] = []
    gui_module, gui_gap = (
        load_gui_matrix() if ctx.args.gui and ctx.caps.gui_ready else (None, None)
    )
    if gui_module is not None:
        result.skipped_requirements = []
        try:
            gui_finding = gui_module.run_matrix1_gui(ctx)
        except Exception as exc:  # noqa: BLE001
            gui_finding = [finding("m1.gui", "矩阵 1 真机 GUI 执行", False, f"真机执行异常：{exc}")]
        result.add(
            _findings_check(
                "m1.gui",
                "矩阵 1 真机矩阵（快照/视频/实况返回 + 焦点/视频/顶栏，真机截图与探针）",
                gui_finding,
                kind="real",
            )
        )
    else:
        result.skipped_requirements = [
            "原生子视图（网页快照/原位视频/实况）→ 中英文输入法回流：需真机（--gui --allow-focus-steal --binary <debug devtools fullfold> 或 macOS 夜间闭环）",
            "视频播放中段点 ··· 菜单 / 开关标注面板 / 滚动正文不中断：需真实视频媒体与真窗口状态采集（真机 GUI 路径）",
        ]
        if ctx.args.gui and ctx.caps.gui_ready:
            reason = gui_gap or "真机 GUI 运行器不可用"
        elif not ctx.caps.gui_ready:
            reason = "本机不满足真机 GUI 前置：" + "；".join(ctx.caps.notes)
        else:
            reason = "未显式传入 --gui（避免在用户桌面弹窗；请用隔离 Windows VM 或 macOS 夜间闭环加 --gui）"
        result.add(skip("m1.gui-focus", "原生子视图返回后中英文输入成功", reason))
        result.add(skip("m1.gui-video", "视频播放中菜单/标注/滚动不中断 + 不被视频遮挡", reason))
        result.add(skip("m1.gui-topbar-lock", "反复开关面板顶栏按钮 X/Y 偏移 = 0px", reason))
    result.duration_ms = watch.elapsed_ms()
    return result


# ---------------------------------------------------------------------------
# 矩阵 2：真实量级缓存与闪烁
# ---------------------------------------------------------------------------


def _matrix2_contracts() -> CheckResult:
    findings: list[Finding] = []
    before, after = sample_states.cache_baseline_final()
    good_cache = assertions.check_cache_no_protected_evictions(before, after)
    findings.append(
        finding(
            "m2.cache-contract.valid",
            "缓存保护项淘汰=0 正例通过",
            not any(f.status == "fail" for f in good_cache),
            "；".join(f"{f.id}:{f.detail}" for f in good_cache if f.status == "fail") or f"{len(good_cache)} 项通过",
        )
    )
    bad_cache = json.loads(json.dumps(after, ensure_ascii=False))
    bad_cache["matrix"]["cache"]["image"]["protected_evictions_total"] += 1
    bad_results = assertions.check_cache_no_protected_evictions(before, bad_cache)
    findings.append(
        finding(
            "m2.cache-contract.inject",
            "缓存保护项淘汰断言可检出 1 次淘汰",
            any(f.status == "fail" for f in bad_results),
            "注入 1 次保护项淘汰后正确判失败" if any(f.status == "fail" for f in bad_results) else "未检出注入缺陷",
        )
    )

    before_scroll, frames = sample_states.scroll_before_after()
    good_scroll = assertions.check_scroll_restore(before_scroll, frames)
    findings.append(
        finding(
            "m2.scroll-contract.valid",
            "首帧滚动偏移=目标偏移 正例通过",
            not any(f.status == "fail" for f in good_scroll),
            "；".join(f"{f.id}:{f.detail}" for f in good_scroll if f.status == "fail") or f"{len(good_scroll)} 项通过",
        )
    )
    flash = json.loads(json.dumps(frames, ensure_ascii=False))
    flash[0]["state"]["matrix"]["scroll"]["list_top"] = 0.0
    bad_scroll = assertions.check_scroll_restore(before_scroll, flash)
    findings.append(
        finding(
            "m2.scroll-contract.inject",
            "首帧 offset=0 闪回顶帧必判失败",
            any(f.status == "fail" and "闪回" in f.detail for f in bad_scroll),
            "注入首帧 0 偏移后正确判失败" if any(f.status == "fail" for f in bad_scroll) else "未检出注入缺陷",
        )
    )
    return _findings_check("m2.assertion-contracts", "矩阵 2 断言契约（缓存淘汰/首帧偏移正反例）", findings, kind="contract")


def _fixture_check(ctx: Ctx) -> CheckResult:
    watch = Stopwatch()
    fixture_dir = ctx.sub_work("fixture-library")
    if fixture_dir.exists():
        shutil.rmtree(fixture_dir)
    small = bool(ctx.args.small_fixtures)
    findings: list[Finding] = []
    try:
        manifest = fixtures.generate_fixture_library(fixture_dir, small=small)
    except Exception as exc:  # noqa: BLE001
        return CheckResult("m2.fixtures", "高分辨率多图合成夹具", "fail", watch.elapsed_ms(), f"生成失败：{exc}")
    (ctx.work_dir / "fixture-manifest.json").write_text(
        json.dumps(manifest, ensure_ascii=False, indent=2), encoding="utf-8"
    )
    expected_gallery = 4 if small else 16
    expected_articles = 2 if small else 6
    findings.append(
        finding(
            "m2.fixtures.counts",
            "夹具图库/多图文章/大图数量",
            len(manifest["gallery"]) >= expected_gallery
            and len(manifest["articles"]) >= expected_articles
            and manifest["hero"] is not None,
            f"图库 {len(manifest['gallery'])}，多图文章 {len(manifest['articles'])}，"
            f"每篇内联图 {manifest['articles'][0]['inline_count']}，大图 {manifest['hero']['width']}x{manifest['hero']['height']}",
        )
    )
    first_image = next(fixture_dir.rglob("files/original.jpg"), None)
    if first_image is None:
        findings.append(finding("m2.fixtures.images", "夹具图片文件", False, "找不到 original.jpg"))
    else:
        stats = fixtures.analyze_frame(first_image)
        min_w = 64 if small else 1200
        findings.append(
            finding(
                "m2.fixtures.images",
                "夹具图片可解码且非空白",
                stats["width"] >= min_w and stats["height"] >= 64 and not stats["blank"],
                f"{stats['width']}x{stats['height']} mean={stats['mean']} std={stats['std']} blank={stats['blank']}",
            )
        )
    white = fixture_dir.parent / "white-frame.png"
    from PIL import Image  # type: ignore

    Image.new("RGB", (96, 64), (255, 255, 255)).save(white)
    seq = fixtures.analyze_sequence([str(first_image), str(white)])
    findings.append(
        finding(
            "m2.fixtures.frame-detector",
            "连续抓帧空白检测器正反例",
            seq["blank_count"] == 1 and not seq["ok"],
            f"正常图+纯白帧序列检出空白帧 {seq['blank_count']} 张",
        )
    )
    # 夹具与 state 合成图片生成在同一目录（均仓库外）；保留给后续真机/人工复跑。
    return _findings_check("m2.fixtures", "高分辨率多图夹具生成与空白帧检测（夹具预检）", findings, started=time.monotonic() - watch.elapsed_ms() / 1000.0, kind="fixture")


def run_matrix2(ctx: Ctx) -> MatrixResult:
    result = MatrixResult(
        "matrix2",
        "真实量级缓存与闪烁矩阵",
        next(m["description"] for m in catalog.MATRICES if m["id"] == "matrix2"),
        problem_statement="剪藏↔图库中段切换零闪回顶帧、缓存关键保护项淘汰=0、连续抓帧无空白帧。",
        started_at=now_iso(),
    )
    watch = Stopwatch()
    result.add(_scenario_parse_check(["core-03-cache-flicker.txt"]))
    result.add(_matrix2_contracts())
    result.add(_fixture_check(ctx))
    gui_module, gui_gap = (
        load_gui_matrix() if ctx.args.gui and ctx.caps.gui_ready else (None, None)
    )
    if gui_module is not None:
        result.skipped_requirements = ["大图 / iCloud 快看中的 iCloud 分支需 macOS Photos 授权（显式可选 skip）"]
        try:
            findings = gui_module.run_matrix2_gui(ctx)
        except Exception as exc:  # noqa: BLE001
            findings = [finding("m2.gui", "矩阵 2 真机 GUI 执行", False, f"真机执行异常：{exc}")]
        result.add(
            _findings_check(
                "m2.gui",
                "矩阵 2 真机矩阵（高分辨率多图夹具 + 中段切换 + 10 篇多图 + 大图快看）",
                findings,
                kind="real",
            )
        )
    else:
        result.skipped_requirements = [
            "真实量级缓存/闪烁真机断言（剪藏↔图库中段切换、连续 10 篇多图、大图/iCloud 快看）需真窗口滚动与连续抓帧（--gui 真机或 macOS 夜间闭环）",
        ]
        if ctx.args.gui and ctx.caps.gui_ready:
            reason = gui_gap or "真机 GUI 运行器不可用"
        elif not ctx.caps.gui_ready:
            reason = "本机不满足真机 GUI 前置：" + "；".join(ctx.caps.notes)
        else:
            reason = "未显式传入 --gui（避免在用户桌面弹窗；请用隔离 Windows VM 或 macOS 夜间闭环加 --gui）"
        result.add(
            skip(
                "m2.gui-switch",
                "剪藏 ↔ 图库中段切换首帧滚动偏移 = 目标偏移",
                reason,
                kind="real",
            )
        )
        result.add(
            skip(
                "m2.gui-ten-clips",
                "连续 10 篇多图剪藏保护项淘汰 = 0 且无空白帧",
                reason,
                kind="real",
            )
        )
        result.add(
            skip(
                "m2.gui-hero-quicklook",
                "大图 / iCloud 快看无空白帧与保护项淘汰",
                reason,
                kind="real",
            )
        )
    result.duration_ms = watch.elapsed_ms()
    return result


# ---------------------------------------------------------------------------
# 矩阵 3：几何与主题适配
# ---------------------------------------------------------------------------


def _matrix3_contracts() -> CheckResult:
    findings: list[Finding] = []
    combos = catalog.geometry_combos()
    ok_scenes = 0
    for combo in combos:
        for scene in catalog.GEOMETRY_SCENES:
            state = sample_states.scene_state(scene["id"], width=float(combo["width"]), theme=combo["theme"])
            state["viewport"] = {"w": float(combo["width"]), "h": 900.0}
            # 标注面板在不同窗宽下可能用抽屉或随文边注；契约样例按场景定义提供。
            if scene["id"] == "annotation-panel":
                state["rects"]["reader_anno_drawer"] = state["rects"]["reader_anno_panel"]
            results = assertions.check_geometry_scene(state, scene)
            fails = [f for f in results if f.status == "fail"]
            if fails:
                findings.append(
                    finding(
                        f"m3.contract.{combo['id']}.{scene['id']}",
                        f"契约场景 {combo['id']} / {scene['id']}",
                        False,
                        "；".join(f"{f.id}: {f.detail}" for f in fails[:3]),
                    )
                )
            else:
                ok_scenes += 1
    findings.insert(
        0,
        finding(
            "m3.contract.scenes",
            "8 组合 × 9 场景合成状态几何契约",
            ok_scenes == len(combos) * len(catalog.GEOMETRY_SCENES),
            f"{ok_scenes}/{len(combos) * len(catalog.GEOMETRY_SCENES)} 场景组合通过",
        ),
    )
    # 缺陷注入反例：1px 漂移 / 标题压按钮 / 顶栏高度跳变 / 面板出界
    base_scene = next(s for s in catalog.GEOMETRY_SCENES if s["id"] == "gallery")
    state = sample_states.scene_state("gallery", width=1040.0)
    state["viewport"] = {"w": 1040.0, "h": 900.0}
    state["rects"]["sidebar_collapse_btn"][0] = state["rects"]["sidebar_title"][0] + 20
    overlap_fail = assertions.check_geometry_scene(state, base_scene)
    findings.append(
        finding(
            "m3.contract.inject-overlap",
            "可检出标题压住收起按钮",
            any(f.status == "fail" and "left_of" in f.id for f in overlap_fail),
            "注入标题/按钮重叠后判失败",
        )
    )
    reader_scene = next(s for s in catalog.GEOMETRY_SCENES if s["id"] == "clips-reader")
    state = sample_states.scene_state("clips-reader", width=1440.0)
    state["rects"]["reader_header"][3] = 60.0
    height_fail = assertions.check_geometry_scene(state, reader_scene)
    findings.append(
        finding(
            "m3.contract.inject-header",
            "可检出阅读顶栏高度跳变",
            any(f.status == "fail" and "fixed_height" in f.id for f in height_fail),
            "注入顶栏 60px 高度后判失败",
        )
    )
    anno_scene = next(s for s in catalog.GEOMETRY_SCENES if s["id"] == "annotation-panel")
    state = sample_states.scene_state("annotation-panel", width=1440.0)
    state["rects"]["reader_anno_panel"] = [1380.0, 52.0, 320.0, 848.0]
    anno_fail = assertions.check_geometry_scene(state, anno_scene)
    findings.append(
        finding(
            "m3.contract.inject-panel-overflow",
            "可检出面板块越出视口",
            any(f.status == "fail" for f in anno_fail),
            "注入面板右溢出后判失败" if any(f.status == "fail" for f in anno_fail) else "未检出注入缺陷",
        )
    )
    return _findings_check("m3.contracts", "矩阵 3 几何规则契约（8 组合 × 9 场景 + 缺陷注入，契约自测）", findings, kind="contract")


def run_matrix3(ctx: Ctx) -> MatrixResult:
    result = MatrixResult(
        "matrix3",
        "几何与主题适配矩阵",
        next(m["description"] for m in catalog.MATRICES if m["id"] == "matrix3"),
        problem_statement="最小窗 1040 × 常规窗 1440 × 浅/深色 × 玻璃/实色，遍历核心页与关键弹层零截断/折行/锚定漂移。",
        started_at=now_iso(),
    )
    watch = Stopwatch()
    result.add(_scenario_parse_check(["core-04-geometry-theme.txt"]))
    result.add(_matrix3_contracts())
    combos = [c["id"] for c in catalog.geometry_combos()]
    scenes = [s["id"] for s in catalog.GEOMETRY_SCENES]
    # 主题明暗像素差异契约（用 PIL 生成两张临时图，证明 luma 检查器非空转）
    luma_dir = ctx.sub_work("m3-luma")
    from PIL import Image, ImageDraw  # type: ignore

    light_png = luma_dir / "light.png"
    dark_png = luma_dir / "dark.png"
    for path, bg, fg in ((light_png, (246, 247, 249), (30, 30, 30)), (dark_png, (22, 24, 28), (220, 220, 220))):
        image = Image.new("RGB", (160, 100), bg)
        draw = ImageDraw.Draw(image)
        draw.rectangle((20, 20, 140, 80), fill=fg)
        image.save(path)
    luma_findings = assertions.check_theme_luma(str(light_png), str(dark_png))
    result.add(_findings_check("m3.theme-luma-contract", "浅色/深色截图亮度差断言契约（合成图自测）", luma_findings, kind="contract"))
    gui_module, gui_gap = (
        load_gui_matrix() if ctx.args.gui and ctx.caps.gui_ready else (None, None)
    )
    if gui_module is not None:
        result.skipped_requirements = ["iCloud 详情顶栏：需 macOS Photos 授权与真实图库（平台可选 skip，计入清单）"]
        try:
            gui_findings = gui_module.run_matrix3_gui(ctx)
        except Exception as exc:  # noqa: BLE001
            gui_findings = [finding("m3.gui", "矩阵 3 真机几何巡检", False, f"真机执行异常：{exc}")]
        result.add(
            _findings_check(
                "m3.gui",
                "矩阵 3 真机矩阵（8 组合 × 9 场景几何/主题/材质 + 真实截图，iCloud 可选 skip）",
                gui_findings,
                kind="real",
            )
        )
    else:
        result.skipped_requirements = [
            "真机 8 组合 × 9 场景截图与探针采集：需真机（--gui --allow-focus-steal --binary <debug devtools fullfold> 或 macOS 夜间闭环）",
            "iCloud 详情顶栏：需 macOS Photos 授权与真实图库（平台可选 skip）",
        ]
        if ctx.args.gui and ctx.caps.gui_ready:
            reason = gui_gap or "真机 GUI 运行器不可用"
        elif not ctx.caps.gui_ready:
            reason = "本机不满足真机 GUI 前置：" + "；".join(ctx.caps.notes)
        else:
            reason = "未显式传入 --gui（避免打扰桌面；请用隔离 Windows VM 或 macOS 夜间闭环）"
        result.add(
            skip(
                "m3.gui-sweep",
                f"真机几何巡检（{len(combos)} 组合 × {len(scenes)} 场景：{', '.join(scenes)}）",
                reason,
            )
        )
    result.duration_ms = watch.elapsed_ms()
    return result


# ---------------------------------------------------------------------------
# 矩阵 4：真实网站剪藏与快照
# ---------------------------------------------------------------------------


def _matrix4_registry_check(ctx: Ctx) -> CheckResult:
    findings: list[Finding] = []
    quality_dir = ROOT / catalog.CAPTURE_QUALITY_DIR
    live_path = ROOT / catalog.LIVE_URLS_FILE
    auth_path = ROOT / catalog.AUTHORIZED_SAMPLES_FILE
    scenarios_path = quality_dir / "scenarios.ts"
    findings.append(
        finding(
            "m4.registry.files",
            "capture-quality 场景与授权清单存在",
            quality_dir.is_dir() and live_path.is_file() and auth_path.is_file() and scenarios_path.is_file(),
            f"目录 {catalog.CAPTURE_QUALITY_DIR}；live-urls={live_path.is_file()}；"
            f"authorized={auth_path.is_file()}；scenarios.ts={scenarios_path.is_file()}",
        )
    )
    live_count = 0
    live_platforms: set[str] = set()
    live_problem: list[str] = []
    if live_path.is_file():
        try:
            live = json.loads(live_path.read_text(encoding="utf-8"))
            urls = live.get("urls") or []
            live_count = len(urls)
            ids: set[str] = set()
            urls_seen: set[str] = set()
            for item in urls:
                uid = str(item.get("id") or "")
                url = str(item.get("url") or "")
                platform = str(item.get("platform") or "")
                checks = item.get("check") or []
                if not uid or uid in ids:
                    live_problem.append(f"id 重复/缺失：{uid!r}")
                ids.add(uid)
                if not re.match(r"^https?://", url) or url in urls_seen:
                    live_problem.append(f"url 非法/重复：{url!r}")
                urls_seen.add(url)
                if not platform:
                    live_problem.append(f"{uid} 缺少 platform")
                else:
                    live_platforms.add(platform)
                if not isinstance(checks, list) or not checks:
                    live_problem.append(f"{uid} 缺少 check 清单")
        except ValueError as exc:
            findings.append(finding("m4.registry.live-json", "live-urls.json 可解析", False, str(exc)))
    findings.append(
        finding(
            "m4.registry.live-list",
            "公开真实站点清单可用（17+ 站点、≥4 类平台、字段完整）",
            live_count >= 17 and len(live_platforms) >= 4 and not live_problem,
            f"{live_count} 条，覆盖 {len(live_platforms)} 类平台：{', '.join(sorted(live_platforms))}"
            + (f"；问题：{'；'.join(live_problem[:4])}" if live_problem else ""),
        )
    )
    scenario_count = 0
    scenario_platforms: set[str] = set()
    scenario_tests: set[str] = set()
    scenario_ids: list[str] = []
    if scenarios_path.is_file():
        text = scenarios_path.read_text(encoding="utf-8")
        scenario_ids = re.findall(r"\bid:\s*'([^']+)'", text)
        scenario_count = len(scenario_ids)
        scenario_platforms = set(re.findall(r"\bplatform:\s*'([^']+)'", text))
        scenario_tests = set(re.findall(r"\btestFile:\s*'([^']+)'", text))
        if re.search(r"\bnetwork:\s*true", text):
            findings.append(finding("m4.registry.scenario-network", "离线场景不联网", False, "scenarios.ts 出现 network: true"))
    missing_tests = sorted(t for t in scenario_tests if not (quality_dir / t).is_file())
    findings.append(
        finding(
            "m4.registry.scenarios",
            "capture-quality 离线真实场景清单（≥20 个、≥4 类平台、测试文件齐全）",
            scenario_count >= 20
            and len(set(scenario_ids)) == scenario_count
            and len(scenario_platforms) >= 4
            and not missing_tests,
            f"scenarios.ts 登记 {scenario_count} 个场景/{len(scenario_platforms)} 类平台：{', '.join(sorted(scenario_platforms))}"
            + (f"；缺失测试文件：{', '.join(missing_tests)}" if missing_tests else ""),
        )
    )
    if auth_path.is_file():
        try:
            auth = json.loads(auth_path.read_text(encoding="utf-8"))
            required = auth.get("requiredSampleFields") or []
            samples = auth.get("samples")
            sample_problems: list[str] = []
            if isinstance(samples, list):
                for sample in samples:
                    if not isinstance(sample, dict):
                        sample_problems.append("sample 非对象")
                        continue
                    missing = [field for field in required if field not in sample]
                    if missing:
                        sample_problems.append(f"缺少字段 {', '.join(missing)}")
                    authorization = sample.get("authorization") or {}
                    if authorization.get("approved") is not True:
                        sample_problems.append(f"{sample.get('id')} 未 approved")
                    if not str(sample.get("screenshotLocationOutsideGit") or "").startswith("outside-git"):
                        sample_problems.append(f"{sample.get('id')} 截图必须标记在 git 外")
            findings.append(
                finding(
                    "m4.registry.authorization",
                    "真实站点授权清单结构完整（离线不读取）",
                    isinstance(samples, list)
                    and "enabled" in auth
                    and auth.get("offlineResults") is False
                    and len(required) >= 8
                    and not str(auth.get("policy", "")).count("离线") == 0
                    and not sample_problems,
                    f"enabled={auth.get('enabled')} samples={len(samples or [])} requiredFields={len(required)}"
                    + (f"；问题：{'；'.join(sample_problems[:3])}" if sample_problems else ""),
                )
            )
        except ValueError as exc:
            findings.append(finding("m4.registry.authorized-json", "real-network-authorized.json 可解析", False, str(exc)))
    return _findings_check("m4.registry", "真实网站测试库接口与清单（注册表预检）", findings, kind="fixture")


def _vitest_run(ctx: Ctx, test_files: list[str], *, timeout: float = 180.0, extra_env: dict | None = None) -> dict:
    env = isolated_child_env(ctx.sub_work("vitest-env"), extra=extra_env)
    argv = ctx.caps.vitest + ["run", *test_files]
    return run_command(argv, cwd=EXTENSION_DIR, env=env, timeout=timeout)


def _matrix4_snapshot_media_check(ctx: Ctx) -> CheckResult:
    if not ctx.caps.vitest:
        return skip(
            "m4.snapshot-media-vitest",
            "扩展离线快照 print 样式隔离单测（snapshotMedia.test.ts）",
            "extension/node_modules 缺失（需 cd extension && npm ci）",
            kind="real",
        )
    res = _vitest_run(ctx, [catalog.SNAPSHOT_MEDIA_TEST], timeout=120)
    check = check_from_command(
        "m4.snapshot-media-vitest",
        "扩展离线快照 print 样式隔离单测（snapshotMedia.test.ts）",
        res,
    )
    check.kind = "real"
    check.detail = "打印样式保留在 @media print 内、不泄漏屏幕态（真实扩展代码单测）" if check.status == "pass" else check.detail
    return check


MATRIX4_EXPORT_TEST = "test/capture-quality/matrix4-export.test.ts"
MATRIX4_PRINT_PAIR = "real-link-media-print"


def _matrix4_export_check(ctx: Ctx) -> CheckResult:
    watch = Stopwatch()
    if not ctx.caps.vitest:
        return skip(
            "m4.export-real",
            "真实扩展样本提取 + sanitize 快照导出（生产代码 → 仓库外目录）",
            "extension/node_modules 缺失（需 cd extension && npm ci）",
            kind="real",
        )
    export_dir = ctx.sub_work("m4-export")
    if export_dir.exists():
        shutil.rmtree(export_dir)
    res = _vitest_run(
        ctx,
        [MATRIX4_EXPORT_TEST],
        timeout=180,
        extra_env={"FULLFOLD_MATRIX4_OUT": str(export_dir)},
    )
    findings: list[Finding] = [
        finding(
            "m4.export.vitest",
            "生产提取+快照清洗 vitest 导出执行",
            res.get("returncode") == 0 and not res.get("timed_out"),
            f"exit={res.get('returncode')} timeout={res.get('timed_out')} stderr={tail(res.get('stderr', ''), 300)}",
            {"stdout_tail": tail(res.get("stdout", ""), 800), "stderr_tail": tail(res.get("stderr", ""), 800)},
        )
    ]
    manifest_path = export_dir / "manifest.json"
    if not manifest_path.is_file():
        findings.append(
            finding(
                "m4.export.manifest",
                "真实样本导出清单生成",
                False,
                f"未找到 {manifest_path}（需先 cd extension && npm ci）",
            )
        )
        return _findings_check(
            "m4.export-real",
            "真实扩展样本提取 + sanitize 快照导出（生产代码 → 仓库外目录）",
            findings,
            started=time.monotonic() - watch.elapsed_ms() / 1000.0,
            kind="real",
        )
    try:
        data = json.loads(manifest_path.read_text(encoding="utf-8"))
        pairs = data.get("pairs") or []
    except ValueError as exc:
        findings.append(finding("m4.export.manifest", "真实样本导出清单解析", False, str(exc)))
        pairs = []
    platforms = {str(p.get("platform")) for p in pairs if p.get("platform")}
    files_ok = True
    snapshot_marker_ok = True
    outside_repo_ok = True
    print_pair_ok = False
    for pair in pairs:
        orig = Path(str(pair.get("original") or ""))
        snap = Path(str(pair.get("snapshot") or ""))
        if not orig.is_file() or not snap.is_file():
            files_ok = False
            continue
        if is_inside_repo(orig) or is_inside_repo(snap):
            outside_repo_ok = False
        try:
            snap_text = snap.read_text(encoding="utf-8", errors="replace")
        except OSError:
            snapshot_marker_ok = False
            continue
        if "data-fullfold-snapshot" not in snap_text:
            snapshot_marker_ok = False
        if pair.get("id") == MATRIX4_PRINT_PAIR:
            orig_text = orig.read_text(encoding="utf-8", errors="replace")
            print_pair_ok = (
                'media="print"' in orig_text
                and "@media print" in snap_text
                and 'media="print"' not in snap_text
            )
    findings.append(
        finding(
            "m4.export.pairs",
            "真实样本对导出（≥8 组、≥4 类平台、仓库外、生产 sanitize 标记）",
            len(pairs) >= 8
            and len(platforms) >= 4
            and files_ok
            and snapshot_marker_ok
            and outside_repo_ok,
            f"{len(pairs)} 组，{len(platforms)} 类平台：{', '.join(sorted(platforms))}；"
            f"files={files_ok} marker={snapshot_marker_ok} outsideRepo={outside_repo_ok}",
        )
    )
    findings.append(
        finding(
            "m4.export.link-print",
            "真实 `<link rel=stylesheet media=print>` 样本经生产清洗收进 @media print",
            print_pair_ok,
            f"样本 {MATRIX4_PRINT_PAIR}：原页保留 link、快照含 @media print 且无屏幕态 link 泄漏={print_pair_ok}",
        )
    )
    setattr(ctx, "_m4_export_manifest", manifest_path)
    return _findings_check(
        "m4.export-real",
        "真实扩展样本提取 + sanitize 快照导出（生产代码 → 仓库外目录）",
        findings,
        started=time.monotonic() - watch.elapsed_ms() / 1000.0,
        kind="real",
    )


def _matrix4_layout_check(ctx: Ctx) -> CheckResult:
    watch = Stopwatch()
    export_manifest = getattr(ctx, "_m4_export_manifest", None)
    if not ctx.caps.headless_browser or not ctx.caps.node:
        return skip(
            "m4.layout-headless",
            "headless Chromium 同视口原网页 vs 真实 sanitize 快照布局对照",
            "未发现 Chrome/Edge/Chromium 或 node（无法执行同视口对照）",
            kind="real",
        )
    if not export_manifest or not Path(export_manifest).is_file():
        return skip(
            "m4.layout-headless",
            "headless Chromium 同视口原网页 vs 真实 sanitize 快照布局对照",
            "缺少真实样本导出清单（矩阵 4 导出检查未产出；不会退回合成夹具自比）",
            kind="real",
        )
    try:
        exported = json.loads(Path(export_manifest).read_text(encoding="utf-8"))
        pairs = exported.get("pairs") or []
    except ValueError as exc:
        return CheckResult(
            "m4.layout-headless",
            "headless Chromium 同视口原网页 vs 真实 sanitize 快照布局对照",
            "fail",
            watch.elapsed_ms(),
            f"真实样本导出清单解析失败：{exc}",
            kind="real",
        )
    if not pairs:
        return CheckResult(
            "m4.layout-headless",
            "headless Chromium 同视口原网页 vs 真实 sanitize 快照布局对照",
            "fail",
            watch.elapsed_ms(),
            "真实样本导出清单为空",
            kind="real",
        )
    layout_dir = ctx.sub_work("layout-real")
    if layout_dir.exists():
        shutil.rmtree(layout_dir)
    layout_dir.mkdir(parents=True, exist_ok=True)
    viewport = catalog.LAYOUT_VIEWPORT
    prepared = []
    for pair in pairs:
        if pair.get("layout_comparable") is False:
            continue
        item = dict(pair)
        item["viewport"] = viewport
        item["expect_print_width"] = item.get("id") == MATRIX4_PRINT_PAIR
        prepared.append(item)
    if not prepared:
        return CheckResult(
            "m4.layout-headless",
            "headless Chromium 同视口原网页 vs 真实 sanitize 快照布局对照",
            "fail",
            watch.elapsed_ms(),
            "真实样本中缺少可做同视口整页布局对照的快照（全部为平台组合壳）",
            kind="real",
        )
    manifest_path = layout_dir / "manifest.json"
    manifest_path.write_text(json.dumps(prepared, ensure_ascii=False, indent=2), encoding="utf-8")
    out_path = layout_dir / "layout-result.json"
    script = HARNESS_DIR / "layout_compare.mjs"
    res = run_command(
        [ctx.caps.node, str(script), str(manifest_path), str(out_path), str(ctx.caps.headless_browser)],
        cwd=ROOT,
        env=isolated_child_env(
            ctx.sub_work("layout-env"),
            extra={"FULLFOLD_HOST_HOME": os.environ.get("USERPROFILE") or os.environ.get("HOME") or str(Path.home())},
        ),
        timeout=180,
    )
    findings: list[Finding] = []
    if res.get("timed_out") or res.get("returncode") != 0 or not out_path.is_file():
        findings.append(
            finding(
                "m4.layout.run",
                "headless Chromium 布局对照执行",
                False,
                f"退出码 {res.get('returncode')} timeout={res.get('timed_out')} stderr={tail(res.get('stderr', ''), 400)}",
            )
        )
        return _findings_check(
            "m4.layout-headless",
            "headless Chromium 同视口原网页 vs 真实 sanitize 快照布局对照",
            findings,
            started=time.monotonic() - watch.elapsed_ms() / 1000.0,
            kind="real",
        )
    try:
        report = json.loads(out_path.read_text(encoding="utf-8"))
    except ValueError as exc:
        findings.append(finding("m4.layout.json", "布局对照结果解析", False, str(exc)))
        return _findings_check(
            "m4.layout-headless",
            "headless Chromium 同视口原网页 vs 真实 sanitize 快照布局对照",
            findings,
            started=time.monotonic() - watch.elapsed_ms() / 1000.0,
            kind="real",
        )
    if not report.get("ok"):
        findings.append(finding("m4.layout.run", "headless Chromium 正常完成", False, str(report.get("error"))))
        return _findings_check(
            "m4.layout-headless",
            "headless Chromium 同视口原网页 vs 真实 sanitize 快照布局对照",
            findings,
            started=time.monotonic() - watch.elapsed_ms() / 1000.0,
            kind="real",
        )
    result_pairs = report.get("pairs") or []
    findings.append(
        finding(
            "m4.layout.run",
            "headless Chromium 同视口真实样本对照完成",
            len(result_pairs) == len(prepared),
            f"browser={Path(report.get('browser', '')).name} 对照 {len(result_pairs)}/{len(prepared)} 组整页可对照真实样本"
            f"（共导出 {len(pairs)} 组，平台组合壳样本仅做 sanitize 抽查），viewport={viewport['width']}x{viewport['height']}",
        )
    )
    by_id = {str(p.get("id")): p for p in prepared}
    for pair in result_pairs:
        pair_id = str(pair.get("id"))
        expect_print = bool((by_id.get(pair_id) or {}).get("expect_print_width"))
        pair_findings = assertions.check_layout_metrics(
            pair.get("original") or {},
            pair.get("snapshot") or {},
            expect_print_width=expect_print,
        )
        fails = [item for item in pair_findings if item.status == "fail"]
        findings.append(
            finding(
                f"m4.layout.pair.{pair_id}",
                f"真实样本 {pair_id} 原页 vs 快照同视口一致 + print 不泄漏",
                not fails,
                "；".join(f"{item.title}: {item.detail}" for item in fails[:3])
                if fails
                else f"{len(pair_findings)} 项布局指标通过"
                + ("（含打印态 640px）" if expect_print else ""),
                {"failures": [item.to_dict() for item in fails], "original": (pair.get("original") or {}).get("screen"), "snapshot": (pair.get("snapshot") or {}).get("screen")},
            )
        )
    return _findings_check(
        "m4.layout-headless",
        "headless Chromium 同视口原网页 vs 真实 sanitize 快照布局对照",
        findings,
        started=time.monotonic() - watch.elapsed_ms() / 1000.0,
        kind="real",
    )


def _matrix4_online_check(ctx: Ctx) -> CheckResult:
    auth_path = ROOT / catalog.AUTHORIZED_SAMPLES_FILE
    auth_summary = "授权清单不存在"
    enabled = False
    samples: list = []
    required: list = []
    if auth_path.is_file():
        try:
            auth = json.loads(auth_path.read_text(encoding="utf-8"))
            samples = auth.get("samples") or []
            enabled = bool(auth.get("enabled"))
            required = auth.get("requiredSampleFields") or []
            auth_summary = f"enabled={enabled} samples={len(samples)}"
        except ValueError as exc:
            auth_summary = f"授权清单解析失败：{exc}"
    if not ctx.args.online:
        return skip(
            "m4.real-sites-online",
            "公开真实站点在线原页 vs 快照核对",
            f"未传 --online（默认不联网；{auth_summary}）；离线真实样本导出与同视口对照已执行",
            optional=True,
            kind="real",
        )
    if not enabled or not samples:
        return skip(
            "m4.real-sites-online",
            "公开真实站点在线原页 vs 快照核对",
            f"--online 已请求但未获授权或授权样本为空（{auth_summary}）：明确 skipped，不伪装通过",
            kind="real",
        )
    if not ctx.caps.node:
        return CheckResult(
            "m4.real-sites-online",
            "公开真实站点在线原页 vs 快照核对",
            "fail",
            0,
            "已授权但缺少 node，无法执行 run-live-urls.mjs",
            kind="real",
        )
    script = EXTENSION_DIR / "test" / "capture-quality" / "run-live-urls.mjs"
    if not script.is_file():
        return CheckResult(
            "m4.real-sites-online",
            "公开真实站点在线原页 vs 快照核对",
            "fail",
            0,
            f"缺少在线遍历脚本：{script}",
            kind="real",
        )
    live_path = ROOT / catalog.LIVE_URLS_FILE
    live_ids: set[str] = set()
    live_urls: set[str] = set()
    if live_path.is_file():
        try:
            live = json.loads(live_path.read_text(encoding="utf-8"))
            for item in live.get("urls") or []:
                if item.get("id"):
                    live_ids.add(str(item["id"]))
                if item.get("url"):
                    live_urls.add(str(item["url"]))
        except ValueError:
            pass
    findings: list[Finding] = []
    for sample in samples:
        if not isinstance(sample, dict):
            findings.append(finding("m4.online.sample", "授权样本结构", False, "样本非对象"))
            continue
        missing = [field for field in required if field not in sample]
        authorization = sample.get("authorization") or {}
        sample_id = str(sample.get("id") or "unknown")
        live_id = str(sample.get("liveUrlId") or sample_id)
        in_live = live_id in live_ids or str(sample.get("publicUrl") or "") in live_urls
        valid = not missing and authorization.get("approved") is True and in_live
        findings.append(
            finding(
                f"m4.online.auth.{sample_id}",
                f"授权样本 {sample_id} 字段/授权/网址登记",
                valid,
                f"missing={missing} approved={authorization.get('approved')} liveUrl={live_id} in_live={in_live}",
            )
        )
        if not valid:
            continue
        out_dir = ctx.sub_work(f"m4-online-{re.sub(r'[^A-Za-z0-9_.-]', '_', live_id)}")
        if out_dir.exists():
            shutil.rmtree(out_dir)
        env = isolated_child_env(
            ctx.sub_work(f"m4-online-env-{re.sub(r'[^A-Za-z0-9_.-]', '_', live_id)}"),
            extra={"FULLFOLD_ONLINE_AUTHORIZED": "1"},
        )
        res = run_command(
            [ctx.caps.node, str(script), "--only", live_id, "--out", str(out_dir)],
            cwd=EXTENSION_DIR,
            env=env,
            timeout=240,
        )
        findings.append(
            finding(
                f"m4.online.run.{sample_id}",
                f"真实站点在线遍历 {live_id}（授权清单驱动）",
                res.get("returncode") == 0 and not res.get("timed_out"),
                f"exit={res.get('returncode')} timeout={res.get('timed_out')} stdout={tail(res.get('stdout', ''), 260)} stderr={tail(res.get('stderr', ''), 260)}",
            )
        )
    return _findings_check("m4.real-sites-online", "公开真实站点在线原页 vs 快照核对（授权清单）", findings, kind="real")


def run_matrix4(ctx: Ctx) -> MatrixResult:
    result = MatrixResult(
        "matrix4",
        "真实网站剪藏与快照矩阵",
        next(m["description"] for m in catalog.MATRICES if m["id"] == "matrix4"),
        problem_statement="原网页 vs 网页快照同视口 body/主容器宽度与居中偏移一致；media=print 绝不在屏幕态生效。",
        started_at=now_iso(),
    )
    watch = Stopwatch()
    result.add(_scenario_parse_check(["core-05-real-site-snapshot.txt"]))
    result.add(_matrix4_registry_check(ctx))
    result.add(_matrix4_snapshot_media_check(ctx))
    result.add(_matrix4_export_check(ctx))
    result.add(_matrix4_layout_check(ctx))
    result.add(_matrix4_online_check(ctx))
    result.skipped_requirements = [
        "公开真实站点在线遍历：授权清单 enabled=false/samples=[]，未访问网络；授权后传 --online 执行 run-live-urls.mjs",
    ]
    result.duration_ms = watch.elapsed_ms()
    return result


# ---------------------------------------------------------------------------
# 矩阵 5：故障与异常注入
# ---------------------------------------------------------------------------


def _matrix5_source_contract() -> CheckResult:
    findings: list[Finding] = []
    expectations = {
        "test/dragSaveStuck.test.ts": ["SAVE_REQUEST_TIMEOUT_MS", "Escape", "ff-dock-close", "正在保存原图"],
        "test/backgroundStuckResponse.test.ts": ["永久悬空", "saved", "failed"],
        "test/bridgeTimeout.test.ts": ["45s", "network_error"],
        "test/offlineFlush.test.ts": ["HTTP 200 全失败不清队列"],
        "test/partialSave.test.ts": ["不报成功", "重试只发失败项"],
        "test/matrixFaults.test.ts": ["not_image", "http_403", "too_large", "16KB"],
        "test/videoDragSave.test.ts": ["正在提交视频", "Esc"],
    }
    for rel, needles in expectations.items():
        path = EXTENSION_DIR / rel
        if not path.is_file():
            findings.append(finding(f"m5.source.{rel}", rel, False, "测试文件缺失"))
            continue
        text = path.read_text(encoding="utf-8", errors="replace")
        missing = [needle for needle in needles if needle not in text]
        findings.append(
            finding(
                f"m5.source.{rel}",
                f"故障注入回归覆盖 {rel}",
                not missing,
                "关键断言齐全" if not missing else f"缺少关键字：{', '.join(missing)}",
            )
        )
    return _findings_check("m5.test-contracts", "故障注入测试契约覆盖检查（浮条硬超时 / Esc / × / 不误报成功，契约自测）", findings, kind="contract")


def _matrix5_legacy_fixture_preflight(ctx: Ctx) -> CheckResult:
    findings: list[Finding] = []
    base = ROOT / "crates/core/tests/fixtures/legacy_libraries"
    for name in catalog.LEGACY_FIXTURES:
        fixture = base / name
        files = [p for p in fixture.rglob("*") if p.is_file()] if fixture.is_dir() else []
        has_item = any(p.name == "item.json" for p in files)
        has_meta = any(p.name == "library.json" for p in files)
        # 异常夹具可能没有 item.json，但必须至少含 meta 或条目文件之一。
        ok = fixture.is_dir() and len(files) > 0 and (has_item or has_meta or name.startswith("anomaly"))
        findings.append(
            finding(
                f"m5.legacy.{name}",
                f"老图库夹具 {name}",
                ok,
                f"{len(files)} 个文件（item.json={has_item} library.json={has_meta}）",
            )
        )
    # 复制到临时隔离目录验证只读夹具可物化、映射 meta→.fullfold 且不改写源目录。
    work = ctx.sub_work("legacy-preflight")
    sample = work / "generation_a_v6"
    if sample.exists():
        shutil.rmtree(sample)
    src = base / "generation_a_v6"
    if src.is_dir():
        before = {
            str(p.relative_to(src)): p.read_bytes()
            for p in sorted(src.rglob("*"))
            if p.is_file()
        }
        shutil.copytree(src, sample)
        meta = sample / "meta"
        if meta.is_dir():
            meta.rename(sample / ".fullfold")
        after = {
            str(p.relative_to(src)): p.read_bytes()
            for p in sorted(src.rglob("*"))
            if p.is_file()
        }
        findings.append(
            finding(
                "m5.legacy.materialize",
                "老图库夹具只读物化（meta → .fullfold）",
                before == after and (sample / ".fullfold").is_dir(),
                f"复制 {len(before)} 个文件，源夹具字节未变",
            )
        )
    return _findings_check("m5.legacy-fixtures", "老图库升级夹具完整性预检", findings, kind="fixture")


def _matrix5_extension_case(ctx: Ctx, case: dict) -> CheckResult:
    if not ctx.caps.vitest:
        return skip(
            f"m5.{case['id']}",
            case["title"],
            "extension/node_modules 缺失（需 cd extension && npm ci 后运行失败注入回归）",
            kind="real",
        )
    res = _vitest_run(ctx, case["tests"], timeout=180)
    check = check_from_command(f"m5.{case['id']}", case["title"], res)
    check.kind = "real"
    check.detail = case["assertion"] if check.status == "pass" else f"{check.detail}；{case['assertion']}"
    m = re.search(r"Tests\s+(\d+)\s+passed", res.get("stdout", "") + res.get("stderr", ""))
    if m:
        check.detail = f"{check.detail}（{m.group(1)} 个用例通过）"
    return check


def _matrix5_legacy_upgrade(ctx: Ctx) -> CheckResult:
    if not ctx.caps.cargo:
        return skip(
            "m5.legacy-library-upgrade",
            "老版本旧图库升级零丢数据零炸库",
            "未发现 cargo（无法运行 legacy_upgrade_baseline）",
        )
    command = [
        ctx.caps.cargo,
        "test",
        "--profile",
        "quick",
        "--locked",
        "-p",
        "fullfold-core",
        "--test",
        "legacy_upgrade_baseline",
    ]
    # Cargo/sccache 需要宿主 HOME 读取 ~/.cargo/config.toml 与 sccache 配置；
    # 仅恢复工具链定位所需的 HOME/USERPROFILE，APPDATA/LOCALAPPDATA/TEMP 仍保持隔离，
    # legacy_upgrade_baseline 自身只用 tempfile 临时库，不读写真实图库/设置。
    host_home = os.environ.get("USERPROFILE") or os.environ.get("HOME") or str(Path.home())
    res = run_command(
        command,
        cwd=ROOT,
        env=isolated_child_env(
            ctx.sub_work("legacy-env"),
            extra={"HOME": host_home, "USERPROFILE": host_home},
        ),
        timeout=float(ctx.args.cargo_timeout),
    )
    check = check_from_command(
        "m5.legacy-library-upgrade",
        "老版本旧图库升级零丢数据零炸库（legacy_upgrade_baseline）",
        res,
        ok_detail="v6/v9/v12/v13/v14 与 6 类异常夹具升级后真相源字节不变、索引升到当前 schema",
    )
    check.kind = "real"
    if check.status == "pass":
        m = re.search(r"(\d+)\s+passed", res.get("stdout", "") + res.get("stderr", ""))
        if m:
            check.detail = f"{check.detail}（{m.group(1)} 个 Rust 集成用例通过）"
    return check


def run_matrix5(ctx: Ctx) -> MatrixResult:
    result = MatrixResult(
        "matrix5",
        "故障与异常注入矩阵",
        next(m["description"] for m in catalog.MATRICES if m["id"] == "matrix5"),
        problem_statement="桥超时/断网/坏图/大视频不卡死浮条、保存中 Esc/× 立即关闭、老图库升级零丢数据零炸库。",
        started_at=now_iso(),
    )
    watch = Stopwatch()
    result.add(_scenario_parse_check(["core-06-faults-legacy-upgrade.txt"]))
    result.add(_matrix5_source_contract())
    result.add(_matrix5_legacy_fixture_preflight(ctx))
    for case in catalog.FAULT_INJECTION_CASES:
        if case.get("cargo_test"):
            result.add(_matrix5_legacy_upgrade(ctx))
        else:
            result.add(_matrix5_extension_case(ctx, case))
    result.duration_ms = watch.elapsed_ms()
    return result


# ---------------------------------------------------------------------------
# 核心 6 条回归 + 性能红线
# ---------------------------------------------------------------------------


def _cached_matrix_result(ctx: Ctx, key: str, runner) -> MatrixResult:
    cache = getattr(ctx, "_computed", None)
    if cache is None:
        cache = {}
        setattr(ctx, "_computed", cache)
    if key not in cache:
        cache[key] = runner(ctx)
    return cache[key]


def _combine_real_checks(check_id: str, title: str, checks: list[CheckResult]) -> CheckResult:
    fails = [c for c in checks if c.status == "fail"]
    partials = [c for c in checks if c.status in ("partial", "skip")]
    passes = [c for c in checks if c.status == "pass"]
    optional_skips = sum(c.optional_skips for c in checks)
    required_skips = sum(c.required_skips for c in checks)
    if fails:
        status = "fail"
    elif partials:
        status = "partial" if passes else "skip"
    else:
        status = "pass"
    detail = "；".join(f"{c.id}:{c.status}({c.detail[:120]})" for c in checks)
    return CheckResult(
        check_id,
        title,
        status,
        0,
        detail,
        kind="real",
        optional_skips=optional_skips,
        required_skips=required_skips,
    )


def run_core(ctx: Ctx) -> MatrixResult:
    result = MatrixResult(
        "core-regressions",
        "核心 6 条回归剧本",
        "覆盖矩阵 1-5 高频路径与老图库升级的 6 条可执行核心回归。",
        started_at=now_iso(),
    )
    watch = Stopwatch()
    findings: list[Finding] = []
    covered: set[str] = set()
    for item in catalog.CORE_REGRESSIONS:
        path = HARNESS_DIR / "scenarios" / item["scenario"]
        ok = path.is_file()
        covered.update(item["covers"])
        findings.append(
            finding(
                item["id"],
                item["title"],
                ok,
                f"剧本 {item['scenario']}；覆盖 {', '.join(item['covers'])}" if ok else f"缺少剧本 {item['scenario']}",
            )
        )
    expected_matrices = {"matrix1", "matrix2", "matrix3", "matrix4", "matrix5"}
    findings.append(
        finding(
            "core.coverage",
            "6 条核心回归覆盖矩阵 1-5 + 老图库升级",
            covered == expected_matrices,
            f"覆盖：{', '.join(sorted(covered))}",
        )
    )
    result.add(_scenario_parse_check([item["scenario"] for item in catalog.CORE_REGRESSIONS]))
    result.add(
        _findings_check(
            "core.catalog",
            "核心 6 条回归清单与覆盖（契约自测）",
            findings,
            kind="contract",
        )
    )
    gui_module, gui_gap = (
        load_gui_matrix() if ctx.args.gui and ctx.caps.gui_ready else (None, None)
    )

    def gui_core(core_id: str, title: str, attr: str) -> CheckResult:
        if gui_module is None:
            if ctx.args.gui and ctx.caps.gui_ready:
                reason = gui_gap or "真机 GUI 运行器不可用"
            elif not ctx.caps.gui_ready:
                reason = "本机不满足真机 GUI 前置：" + "；".join(ctx.caps.notes)
            else:
                reason = "未显式传入 --gui，核心真机回归未执行（--strict 下计必需缺测）"
            return skip(core_id, title, reason, kind="real")
        try:
            fn = getattr(gui_module, attr)
            executed = fn(ctx)
        except Exception as exc:  # noqa: BLE001
            return CheckResult(core_id, title, "fail", 0, f"真机执行异常：{exc}", kind="real")
        return _findings_check(core_id, title, executed, kind="real")

    result.add(gui_core("core-01-focus-return", "核心回归 1 真机：原生子视图返回后中英文输入成功", "run_core01_gui"))
    result.add(gui_core("core-02-video-interaction", "核心回归 2 真机：视频播放中菜单/标注/滚动不中断 + 顶栏坐标锁", "run_core02_gui"))
    result.add(gui_core("core-03-cache-flicker", "核心回归 3 真机：真实量级缓存保护与切回零闪回", "run_core03_gui"))
    result.add(gui_core("core-04-geometry-theme", "核心回归 4 真机：双窗宽 × 明暗 × 玻璃/实色几何无截断错位", "run_core04_gui"))

    m4 = _cached_matrix_result(ctx, "matrix4", run_matrix4)
    m4_ids = ["m4.export-real", "m4.layout-headless", "m4.snapshot-media-vitest"]
    m4_checks = [c for c in m4.checks if c.id in m4_ids]
    missing_m4 = [cid for cid in m4_ids if not any(c.id == cid for c in m4_checks)]
    if missing_m4:
        m4_checks.append(
            CheckResult(
                "core-05-real",
                "核心回归 5 缺少真实检查项",
                "fail",
                0,
                f"缺少：{', '.join(missing_m4)}",
                kind="real",
            )
        )
    result.add(
        _combine_real_checks(
            "core-05-real-site-snapshot",
            "核心回归 5 真实执行：扩展真实样本快照导出 + headless 同视口布局对照 + print 隔离单测",
            m4_checks,
        )
    )

    m5 = _cached_matrix_result(ctx, "matrix5", run_matrix5)
    m5_ids = [f"m5.{case['id']}" for case in catalog.FAULT_INJECTION_CASES]
    m5_checks = [c for c in m5.checks if c.id in m5_ids]
    missing_m5 = [cid for cid in m5_ids if not any(c.id == cid for c in m5_checks)]
    if missing_m5:
        m5_checks.append(
            CheckResult(
                "core-06-real",
                "核心回归 6 缺少真实检查项",
                "fail",
                0,
                f"缺少：{', '.join(missing_m5)}",
                kind="real",
            )
        )
    result.add(
        _combine_real_checks(
            "core-06-faults-legacy-upgrade",
            "核心回归 6 真实执行：扩展故障注入 vitest + 老图库升级 legacy_upgrade_baseline",
            m5_checks,
        )
    )
    result.duration_ms = watch.elapsed_ms()
    return result


def run_perf(ctx: Ctx) -> MatrixResult:
    result = MatrixResult(
        "perf-redlines",
        "性能红线（帧间隔/过滤/启动/滚动响应）",
        "复用 tools/perf 与 FRAME_DT/BOOT 日志；阈值见 tools/harness/thresholds.json，按平台/CI 容差放宽避免误伤。",
        started_at=now_iso(),
    )
    watch = Stopwatch()
    try:
        config = perf_gate.load_thresholds()
    except perf_gate.PerfConfigError as exc:
        result.add(CheckResult("perf.config", "性能阈值配置", "fail", 0, str(exc)))
        result.duration_ms = watch.elapsed_ms()
        return result
    limits, env = perf_gate.effective_limits(
        config,
        ctx.args.perf_mode,
        platform=ctx.caps.platform,
        ci=ctx.args.ci_safe,
    )
    result.add(
        CheckResult(
            "perf.config",
            "性能阈值配置与跨平台/CI 容差",
            "pass",
            0,
            f"mode={env['mode']} platform={env['platform']} ci={env['ci']} tolerance={env['tolerance_pct']}%",
            data={"limits": limits, "environment": env},
        )
    )
    explicit_perf = ctx.args.perf_report is not None
    explicit_report = ctx.args.report is not None
    if not explicit_perf and not explicit_report:
        result.add(
            skip(
                "perf.metrics",
                "性能红线实测评估",
                "未显式传入 --perf-report 或 --report：本挡只校验阈值配置；真机帧间隔/启动/滚动样本需在夜间/发版流程带报告重跑。"
                "此项按 informational 可选跳过明确标记（不计入通过，也不冒充实测达标）",
                optional=True,
                kind="real",
            )
        )
        result.duration_ms = watch.elapsed_ms()
        return result

    metrics: dict[str, float] = {}
    findings: list[Finding] = []
    load_failed = False

    def load_report(raw_path: str, label: str, extractor, *, required_metrics: list[str] | None = None) -> None:
        nonlocal metrics, load_failed
        path = Path(raw_path)
        if not path.is_file():
            findings.append(finding(f"perf.{label}", f"{label} 报告文件", False, f"显式传入但文件不存在：{path}"))
            load_failed = True
            return
        try:
            data = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, ValueError) as exc:
            findings.append(finding(f"perf.{label}", f"{label} 报告解析", False, f"解析失败：{exc}"))
            load_failed = True
            return
        if not isinstance(data, dict):
            findings.append(finding(f"perf.{label}", f"{label} 报告格式", False, "顶层必须为 JSON 对象"))
            load_failed = True
            return
        extracted = extractor(data)
        if required_metrics:
            missing = [key for key in required_metrics if key not in extracted]
            if missing:
                findings.append(
                    finding(
                        f"perf.{label}",
                        f"{label} 报告指标",
                        False,
                        f"显式报告缺少必需指标：{', '.join(missing)}",
                    )
                )
                load_failed = True
        metrics = perf_gate.merge_metrics(metrics, extracted)

    if explicit_perf:
        load_report(
            ctx.args.perf_report,
            "perf-report",
            perf_gate.metrics_from_perf_report,
            required_metrics=["startup_warm_open_ms", "filter_query_p95_ms"],
        )
    if explicit_report:
        load_report(ctx.args.report, "matrix-report", perf_gate.metrics_from_harness_report)

    if load_failed:
        result.add(_findings_check("perf.metrics", "性能红线实测评估", findings, kind="real"))
        result.duration_ms = watch.elapsed_ms()
        return result

    evaluated = perf_gate.evaluate(
        metrics,
        config,
        mode=ctx.args.perf_mode,
        platform=ctx.caps.platform,
        ci=ctx.args.ci_safe,
    )
    for row in evaluated["rows"]:
        status = row["status"]
        if status == "missing":
            ok: bool | None = False
            detail = f"必需指标缺测（缺测即失败；实测样本 {len(metrics)} 项）"
        elif status == "skip":
            ok = None
            detail = "非必需指标缺测（informational 可选跳过，不计入通过）"
            findings.append(
                finding(f"perf.{row['metric']}", row["metric"], ok, detail, optional=True)
            )
            continue
        else:
            ok = status == "pass"
            bound = row["limit"].get("max", row["limit"].get("min"))
            detail = f"实测 {row['value']} 限值 {bound}"
        findings.append(finding(f"perf.{row['metric']}", row["metric"], ok, detail))
    result.add(_findings_check("perf.metrics", "性能红线实测评估", findings, kind="real"))
    result.duration_ms = watch.elapsed_ms()
    return result

# ---------------------------------------------------------------------------
# CLI
# ---------------------------------------------------------------------------


def _select_matrices(raw: list[str] | None) -> list[str]:
    if not raw:
        return ["matrix1", "matrix2", "matrix3", "matrix4", "matrix5", "core", "perf"]
    selected: list[str] = []
    for item in raw:
        for part in item.split(","):
            key = part.strip().lower()
            if not key:
                continue
            if key == "all":
                return ["matrix1", "matrix2", "matrix3", "matrix4", "matrix5", "core", "perf"]
            mapping = {
                "1": "matrix1",
                "2": "matrix2",
                "3": "matrix3",
                "4": "matrix4",
                "5": "matrix5",
                "m1": "matrix1",
                "m2": "matrix2",
                "m3": "matrix3",
                "m4": "matrix4",
                "m5": "matrix5",
                "matrix1": "matrix1",
                "matrix2": "matrix2",
                "matrix3": "matrix3",
                "matrix4": "matrix4",
                "matrix5": "matrix5",
                "core": "core",
                "regressions": "core",
                "perf": "perf",
            }
            if key not in mapping:
                raise MatrixError(f"未知矩阵/分组：{part}")
            selected.append(mapping[key])
    # 去重保序
    seen: set[str] = set()
    out: list[str] = []
    for item in selected:
        if item not in seen:
            seen.add(item)
            out.append(item)
    return out


def _build_devtools_binary() -> dict:
    """按需构建 debug devtools 版 fullfold（release_features 禁止 workflow 写 feature 开关，统一收口在此）。"""
    cargo = shutil.which("cargo") or "cargo"
    host_home = os.environ.get("USERPROFILE") or os.environ.get("HOME") or str(Path.home())
    env = isolated_child_env(
        temp_work(prefix="fullfold-matrix-build-"),
        extra={"HOME": host_home, "USERPROFILE": host_home},
    )
    argv = [cargo, "build", "-p", "fullfold-app", "--features", "devtools", "--locked"]
    return run_command(argv, cwd=ROOT, env=env, timeout=1800.0)


def run_matrix_all(args: argparse.Namespace) -> int:
    out_dir = safe_out_dir(Path(args.out) if args.out else None)
    work_dir = temp_work()
    build_result: dict | None = None
    if getattr(args, "build_devtools", False):
        build_result = _build_devtools_binary()
        if build_result.get("returncode") != 0:
            print(
                f"构建 debug devtools fullfold 失败：exit={build_result.get('returncode')} "
                f"{tail(build_result.get('stderr', ''), 600)}",
                file=sys.stderr,
            )
            return 2
    caps = detect_capabilities(
        binary=Path(args.binary) if args.binary else None,
        allow_focus_steal=bool(args.allow_focus_steal),
        browser=args.browser,
    )
    ctx = Ctx(args=args, caps=caps, out_dir=out_dir, work_dir=work_dir)
    setattr(ctx, "_computed", {})
    selected = _select_matrices(args.matrix)
    runners = {
        "matrix1": run_matrix1,
        "matrix2": run_matrix2,
        "matrix3": run_matrix3,
        "matrix4": run_matrix4,
        "matrix5": run_matrix5,
        "core": run_core,
        "perf": run_perf,
    }
    results: list[MatrixResult] = []
    try:
        computed = getattr(ctx, "_computed")
        for key in selected:
            if key in computed:
                matrix = computed[key]
            else:
                try:
                    matrix = runners[key](ctx)
                except Exception as exc:  # noqa: BLE001 - 单个矩阵异常不能掩盖其它矩阵
                    matrix = MatrixResult(key, key, "矩阵执行异常")
                    matrix.add(CheckResult(f"{key}.exception", "矩阵执行", "fail", 0, str(exc), kind="real"))
                computed[key] = matrix
            results.append(matrix)
        meta = {
            "argv": sys.argv[1:],
            "selected": selected,
            "ci_safe": bool(args.ci_safe),
            "gui": bool(args.gui),
            "strict": bool(args.strict),
            "capabilities": caps.to_dict(),
            "fixture_small": bool(args.small_fixtures),
            "out_dir": str(out_dir),
            "build_devtools": None if build_result is None else build_result.get("returncode"),
        }
        summary = write_report(out_dir, results, meta)
        print(f"矩阵报告：{out_dir / 'matrix-report.md'}")
        print(f"JSON 报告：{out_dir / 'matrix-report.json'}")
        for matrix in results:
            counts = {
                status: sum(1 for c in matrix.checks if c.status == status)
                for status in ("pass", "partial", "fail", "skip")
            }
            print(
                f"  {matrix.id:16} {matrix.status:7}  pass={counts['pass']} partial={counts['partial']} "
                f"fail={counts['fail']} skip={counts['skip']}"
            )
            for check in matrix.checks:
                if check.status in ("fail", "skip", "partial"):
                    print(f"      [{check.status}] {check.id} ({check.kind}): {check.detail}")
        total_fail = summary["overall"]["checks_fail"]
        if total_fail:
            return 1
        if args.strict:
            required_failed = [m for m in results if m.required_failed]
            if required_failed:
                detail = "；".join(
                    f"{m.id}:"
                    + ",".join(
                        c.id
                        for c in m.checks
                        if c.status == "fail"
                        or (c.status in ("skip", "partial") and c.required_skips > 0)
                        or (c.status == "skip" and c.required_skips == 0 and not c.optional_skips)
                    )
                    for m in required_failed
                )
                print(f"--strict：存在必需真机/真实检查未执行或未通过：{detail}", file=sys.stderr)
                return 1
        return 0
    finally:
        if args.keep_work or args.keep_fixtures:
            print(f"工作目录保留：{work_dir}")
        else:
            shutil.rmtree(work_dir, ignore_errors=True)


def run_self_test() -> int:
    tests_dir = HARNESS_DIR / "tests"
    loader = unittest.TestLoader()
    suite = unittest.TestSuite()
    for pattern in ("test_matrix.py", "test_perf_gate.py"):
        suite.addTests(loader.discover(str(tests_dir), pattern=pattern))
    result = unittest.TextTestRunner(verbosity=2).run(suite)
    return 0 if result.wasSuccessful() else 1


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="Fullfold 5 维防翻车交叉矩阵")
    parser.add_argument("--all", action="store_true", help="运行全部矩阵（默认）")
    parser.add_argument("--matrix", action="append", help="选择矩阵：1..5 / matrix1..5 / core / perf（可逗号分隔）")
    parser.add_argument("--ci-safe", action="store_true", help="CI-safe 模式（附加 CI 性能容差，不改变跳过语义）")
    parser.add_argument("--strict", action="store_true", help="skipped 也视为失败（Mac 夜间全量闭环用）")
    parser.add_argument("--gui", action="store_true", help="显式允许真机 GUI 检查（需二进制与平台前提）")
    parser.add_argument("--build-devtools", action="store_true", help="先构建 debug devtools 版 fullfold（隔离环境，供真机矩阵）")
    parser.add_argument("--allow-focus-steal", action="store_true", help="Windows/Linux 隔离 VM 内允许前台窗口")
    parser.add_argument("--binary", help="debug 版 fullfold 路径（devtools,gpui-driver）")
    parser.add_argument("--browser", help="headless Chromium 可执行文件路径（默认探测 Chrome/Edge）")
    parser.add_argument("--out", help="报告输出目录（必须在仓库外；默认系统临时目录）")
    parser.add_argument("--online", action="store_true", help="允许真实站点在线核对的接口开关（默认不联网）")
    parser.add_argument("--self-test", action="store_true", help="运行纯 Python 自测（不启动 GUI、不联网）")
    parser.add_argument("--small-fixtures", action="store_true", help="矩阵 2 使用小尺寸夹具（自测/快速验证）")
    parser.add_argument("--keep-work", action="store_true", help="保留隔离工作目录")
    parser.add_argument("--keep-fixtures", action="store_true", help="保留矩阵夹具与工作目录")
    parser.add_argument("--cargo-timeout", type=float, default=600.0, help="老图库升级 cargo test 超时秒数")
    parser.add_argument("--perf-mode", choices=["smoke", "full"], default="smoke")
    parser.add_argument("--perf-report", help="tools/perf metrics.json 路径")
    parser.add_argument("--report", help="矩阵/剧本 report.json 路径（提取帧/耗时样本）")
    return parser


def main(argv: list[str] | None = None) -> int:
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            try:
                stream.reconfigure(encoding="utf-8", errors="replace")
            except Exception:
                pass
    parser = build_parser()
    args = parser.parse_args(argv)
    if args.self_test:
        return run_self_test()
    if args.all:
        args.matrix = ["all"]
    if not args.matrix:
        args.matrix = ["all"]
    try:
        return run_matrix_all(args)
    except MatrixError as exc:
        print(f"错误：{exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
