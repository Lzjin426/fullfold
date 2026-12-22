#!/usr/bin/env python3
"""5 维交叉矩阵的纯逻辑断言（可离线单元测试，不启动 GUI）。

输入均为 devtools 状态快照（dict）或像素统计/布局指标；所有断言返回
`Finding` 列表，失败项带具体差异值，避免只给「假绿」。
"""

from __future__ import annotations

from typing import Any

from matrix_lib import Finding, finding
from fixtures import analyze_frame


def rect_of(state: dict, name: str) -> list[float] | None:
    if not isinstance(state, dict):
        return None
    rects = state.get("rects") or {}
    if "." in name:
        head, tail = name.split(".", 1)
        nested = rects.get(head)
        if isinstance(nested, dict):
            value = nested.get(tail)
            if _valid_rect(value):
                return [float(v) for v in value]
    value = rects.get(name)
    if _valid_rect(value):
        return [float(v) for v in value]
    named = state.get("named_rects") or {}
    value = named.get(name)
    if _valid_rect(value):
        return [float(v) for v in value]
    return None


def _valid_rect(value: Any) -> bool:
    return isinstance(value, (list, tuple)) and len(value) == 4 and all(
        isinstance(v, (int, float)) for v in value
    )


def get_path(data: dict, dotted: str, default: Any = None) -> Any:
    cur: Any = data
    for part in dotted.split("."):
        if not isinstance(cur, dict) or part not in cur:
            return default
        cur = cur[part]
    return cur


def _rect_bounds(rect: list[float]) -> tuple[float, float, float, float]:
    x, y, w, h = rect
    return x, y, x + w, y + h


def _overlap_area(a: list[float], b: list[float]) -> float:
    ax0, ay0, ax1, ay1 = _rect_bounds(a)
    bx0, by0, bx1, by1 = _rect_bounds(b)
    w = max(0.0, min(ax1, bx1) - max(ax0, bx0))
    h = max(0.0, min(ay1, by1) - max(ay0, by0))
    return w * h


def _topbar_keys(states: list[dict]) -> set[str]:
    keys = {"toolbar_search", "sidebar_collapse_btn", "reader_header"}
    for state in states:
        tools = get_path(state, "rects.reader_tools", {})
        if isinstance(tools, dict):
            for key in tools:
                keys.add(f"reader_tools.{key}")
    return keys


def check_topbar_lock(
    states: list[dict],
    *,
    labels: list[str] | None = None,
    keys: list[str] | None = None,
    max_delta: float = 0.01,
    group_by: str | None = None,
) -> list[Finding]:
    """反复开关面板前后，顶栏按钮 X/Y 坐标偏移必须为 0px（浮点误差容差内）。

    `group_by` 可指向一个状态路径（如 `inspector_open`）：实时信息栏并排会合法压缩
    阅读区宽度，因此按该分组各自与组内首帧比较，同时要求开/关后都回到各自基线，
    跨组不强制相等。
    """
    out: list[Finding] = []
    if len(states) < 2:
        return [finding("topbar-lock.input", "顶栏坐标锁输入", False, "至少需要开关面板前后的 2 份状态")]
    probe_keys = keys or sorted(_topbar_keys(states))
    labels = labels or [f"state-{i}" for i in range(len(states))]
    groups: dict[str, list[int]] = {}
    if group_by:
        for ix, state in enumerate(states):
            gid = str(get_path(state, group_by, "default"))
            groups.setdefault(gid, []).append(ix)
    else:
        groups["all"] = list(range(len(states)))
    checked = 0
    for key in probe_keys:
        group_failed = False
        group_details: list[str] = []
        group_missing = False
        worst_all = 0.0
        for gid, indexes in groups.items():
            if len(indexes) < 2:
                continue
            baseline = states[indexes[0]]
            base = rect_of(baseline, key)
            if base is None:
                continue
            checked += 1
            worst = 0.0
            worst_label = labels[indexes[0]]
            missing: list[str] = []
            for ix in indexes[1:]:
                cur = rect_of(states[ix], key)
                if cur is None:
                    missing.append(labels[ix])
                    continue
                delta = max(abs(cur[0] - base[0]), abs(cur[1] - base[1]))
                if delta > worst:
                    worst = delta
                    worst_label = labels[ix]
            worst_all = max(worst_all, worst)
            if missing:
                group_missing = True
                group_failed = True
                group_details.append(f"{gid}: 在 {', '.join(missing)} 中探针缺失")
            elif worst > max_delta:
                group_failed = True
                group_details.append(
                    f"{gid}: {worst_label} 相对基线偏移 {worst:.2f}px（要求 ≤ {max_delta}px，基线 {base[:2]}）"
                )
            else:
                group_details.append(f"{gid}: 偏移 {worst:.2f}px")
        if checked == 0:
            # 本 key 没有任何可比较分组；若探针存在但只有一个分组帧（如仅 inspector=open 一帧），
            # 交由调用方状态序列保证；这里仅在完全无探针时报错。
            if not any(rect_of(st, key) is not None for st in states):
                out.append(finding(f"topbar-lock.{key}", f"顶栏控件 {key} 坐标锁", False, "所有状态均缺失该探针"))
            continue
        if group_failed:
            out.append(
                finding(
                    f"topbar-lock.{key}",
                    f"顶栏控件 {key} 坐标锁",
                    False,
                    "；".join(group_details),
                )
            )
        else:
            out.append(
                finding(
                    f"topbar-lock.{key}",
                    f"顶栏控件 {key} 坐标锁",
                    True,
                    "；".join(group_details),
                )
            )
    if checked == 0:
        out.append(finding("topbar-lock.probes", "顶栏探针存在性", False, "状态中找不到可比较的顶栏探针"))
    return out


_FOCUS_TARGETS = {
    "search": "search",
    "search_box": "search",
    "panel_query": "panel_query",
    "dialog": "dialog",
    "new_folder": "dialog",
    "inline_folder": "inline_folder",
    "annotation_note": "annotation_note",
    "annotation": "annotation_note",
    "note_editor": "note_editor",
    "note": "note_editor",
    "reader_find": "reader_find",
}


def extract_focus_input(state: dict, target: str) -> dict:
    """从状态中取某输入目标的文本/焦点/是否打开。"""
    target = _FOCUS_TARGETS.get(target, target)
    focus = get_path(state, "matrix.focus", {}) or {}
    if target == "search":
        text = focus.get("search_text")
        if not text:
            text = state.get("search") or ""
        return {
            "text": str(text or ""),
            "focused": bool(focus.get("search") or state.get("search_open")),
            "open": bool(focus.get("search_open") or state.get("search_open")),
        }
    if target == "panel_query":
        return {
            "text": str(focus.get("panel_query") or state.get("panel_query") or ""),
            "focused": bool(focus.get("panel_query") is not None),
            "open": focus.get("panel_query") is not None or state.get("panel_open") is True,
        }
    if target == "dialog":
        dialog = focus.get("dialog") or {}
        return {
            "text": str(dialog.get("input_text") or ""),
            "focused": bool(dialog.get("input_focused")),
            "open": bool(dialog),
            "kind": dialog.get("kind"),
        }
    if target == "inline_folder":
        edit = focus.get("inline_folder") or {}
        return {"text": str(edit.get("text") or ""), "focused": bool(edit), "open": bool(edit)}
    if target == "annotation_note":
        edit = focus.get("editing_annotation") or {}
        return {"text": str(edit.get("text") or ""), "focused": bool(edit), "open": bool(edit)}
    if target == "note_editor":
        edit = focus.get("note_editor") or {}
        return {"text": str(edit.get("text") or ""), "focused": bool(edit), "open": bool(edit)}
    if target == "reader_find":
        find = focus.get("reader_find") or {}
        return {
            "text": str(find.get("query") or ""),
            "focused": bool(find.get("focused")),
            "open": bool(find.get("open")),
        }
    return {"text": "", "focused": False, "open": False, "error": f"未知输入目标 {target}"}


def check_focus_return(timeline: list[dict], expectations: dict) -> list[Finding]:
    """校验原生子视图返回后，侧栏新建文件夹 / 搜索 / 备注框能真实写入中英文。

    timeline: `[{label, state}]`；expectations: `{label: {target, text, require_focus?}}`。
    """
    out: list[Finding] = []
    by_label = {step.get("label"): step for step in timeline}
    for label, exp in expectations.items():
        step = by_label.get(label)
        if step is None:
            out.append(finding(f"focus.{label}", f"{label} 焦点回流输入", False, f"时间线缺少步骤 {label}"))
            continue
        state = step.get("state") or {}
        target = exp.get("target")
        expected = exp.get("text")
        got = extract_focus_input(state, target)
        if got.get("error"):
            out.append(finding(f"focus.{label}", f"{label} 焦点回流输入", False, got["error"]))
            continue
        text_ok = got["text"].strip() == str(expected).strip()
        focus_ok = got["focused"] if exp.get("require_focus", True) else True
        require = exp.get("require_state") or {}
        state_ok = True
        state_detail = ""
        for path, value in require.items():
            actual = get_path(state, path)
            if actual != value:
                state_ok = False
                state_detail = f"{path}={actual!r} 期望 {value!r}"
                break
        ok = text_ok and focus_ok and state_ok
        details = []
        if not text_ok:
            details.append(f"写入文本={got['text']!r} 期望 {expected!r}")
        if not focus_ok:
            details.append("输入框未保持焦点")
        if not state_ok:
            details.append(state_detail)
        out.append(
            finding(
                f"focus.{label}",
                f"{label} 原生视图返回后输入 {target}",
                ok,
                "中英文均真实写入且焦点正确" if ok else "；".join(details),
                {"actual": got, "expected": expected},
            )
        )
    return out


def _playback(state: dict) -> dict:
    playback = get_path(state, "video_tasks.playback")
    if isinstance(playback, dict):
        return playback
    playback = get_path(state, "inline_video.playback")
    return playback if isinstance(playback, dict) else {}


def check_video_interaction(
    timeline: list[dict],
    *,
    menu_label: str | None = None,
    anno_expect: dict[str, bool] | None = None,
    min_progress_sec: float = 0.0,
) -> list[Finding]:
    """视频播放中段点 `···` 菜单 / 开关标注面板 / 滚动正文：不中断、不归零、菜单在。"""
    out: list[Finding] = []
    if not timeline:
        return [finding("video.input", "视频交互时间线", False, "缺少视频交互时间线")]
    active_values = []
    prev_sec: float | None = None
    reset_detected = False
    reset_detail = ""
    for step in timeline:
        label = step.get("label", "?")
        state = step.get("state") or {}
        inline = state.get("inline_video") or {}
        active = inline.get("active")
        active_values.append(active)
        playback = _playback(state)
        playing = bool(playback.get("playing"))
        sec = playback.get("sec")
        sec = float(sec) if isinstance(sec, (int, float)) else None
        out.append(
            finding(
                f"video.playing.{label}",
                f"视频播放不中断（{label}）",
                playing and active is not None,
                f"playing={playing} active={active!r} sec={sec}",
            )
        )
        if sec is not None:
            if prev_sec is not None:
                if sec + 0.05 < prev_sec:
                    reset_detected = True
                    reset_detail = f"{label} 进度从 {prev_sec:.2f}s 回退到 {sec:.2f}s（疑似归零/重置）"
                elif prev_sec > 0.05 and sec <= 0.05:
                    reset_detected = True
                    reset_detail = f"{label} 进度被归零（{prev_sec:.2f}s → {sec:.2f}s）"
            prev_sec = sec
    out.append(
        finding(
            "video.progress",
            "视频进度不归零",
            not reset_detected,
            "进度单调递增，未归零" if not reset_detected else reset_detail,
        )
    )
    if len(set(map(repr, active_values))) != 1:
        out.append(
            finding(
                "video.active",
                "视频会话不被切走",
                False,
                f"active 在不同步骤变为 {active_values!r}",
            )
        )
    else:
        out.append(finding("video.active", "视频会话不被切走", active_values[0] is not None, f"active={active_values[0]!r}"))
    secs = [
        float(p["sec"])
        for p in (_playback(step.get("state") or {}) for step in timeline)
        if isinstance(p.get("sec"), (int, float))
    ]
    if min_progress_sec > 0 and secs:
        progressed = secs[-1] - secs[0]
        out.append(
            finding(
                "video.duration-advance",
                "播放进度实际推进",
                progressed >= min_progress_sec,
                f"推进 {progressed:.2f}s（要求 ≥ {min_progress_sec}s）",
            )
        )
    if menu_label is not None:
        step = next((s for s in timeline if s.get("label") == menu_label), None)
        if step is None:
            out.append(finding("video.menu", "视频 ··· 菜单打开", False, f"时间线缺少 {menu_label}"))
        else:
            state = step.get("state") or {}
            menu_open = state.get("context_menu") in ("inline-video", "inline_video", "video")
            out.append(
                finding(
                    "video.menu",
                    "视频 ··· 菜单打开且不被原生视频遮挡",
                    menu_open,
                    f"context_menu={state.get('context_menu')!r}",
                    {"frame": (step.get("frame") or {}), "video_probe": get_path(state, "inline_video.video_probe")},
                )
            )
            if step.get("screenshot"):
                stats = analyze_frame(step["screenshot"])
                out.append(
                    finding(
                        "video.menu-frame",
                        "菜单帧非空白",
                        not stats["blank"],
                        f"mean={stats['mean']} std={stats['std']} colors={stats['colors']}",
                        stats,
                    )
                )
    for label, expected in (anno_expect or {}).items():
        step = next((s for s in timeline if s.get("label") == label), None)
        if step is None:
            out.append(finding(f"video.anno.{label}", f"标注面板状态（{label}）", False, "时间线缺少该步骤"))
            continue
        actual = bool((step.get("state") or {}).get("anno_open"))
        out.append(
            finding(
                f"video.anno.{label}",
                f"标注面板状态（{label}）",
                actual == expected,
                f"anno_open={actual} 期望 {expected}",
            )
        )
    return out


def cache_counters(state: dict) -> dict:
    return get_path(state, "matrix.cache", {}) or {}


def check_cache_no_protected_evictions(baseline_state: dict, final_state: dict) -> list[Finding]:
    """缓存/显存关键保护项（可见集与回访保留集）淘汰次数增量必须为 0。"""
    out: list[Finding] = []
    base = cache_counters(baseline_state)
    final = cache_counters(final_state)
    for pool in ("image", "reader"):
        b = base.get(pool)
        f = final.get(pool)
        if not isinstance(b, dict) or not isinstance(f, dict):
            out.append(
                finding(
                    f"cache.{pool}.probe",
                    f"{pool} 缓存探针",
                    False,
                    "状态缺少 matrix.cache 探针（需带 devtools 的构建）",
                )
            )
            continue
        before = b.get("protected_evictions_total")
        after = f.get("protected_evictions_total")
        if not isinstance(before, (int, float)) or not isinstance(after, (int, float)):
            out.append(finding(f"cache.{pool}.probe", f"{pool} 缓存保护淘汰计数", False, "protected_evictions_total 缺失"))
            continue
        delta = int(after - before)
        out.append(
            finding(
                f"cache.{pool}.protected-evictions",
                f"{pool} 缓存关键保护项淘汰次数 = 0",
                delta == 0,
                f"增量 {delta}（基线 {int(before)} → 结束 {int(after)}；entries {f.get('entries')}，"
                f"bytes {f.get('bytes')}/{f.get('budget')}）",
                {"baseline": b, "final": f, "delta": delta},
            )
        )
        out.append(
            finding(
                f"cache.{pool}.watermark",
                f"{pool} 缓存遵守预算水位",
                int(f.get("bytes", 0)) <= int(f.get("budget", 0)) or bool(f.get("pinned")),
                f"bytes={f.get('bytes')} budget={f.get('budget')} pinned={f.get('pinned')}",
            )
        )
    return out


def scroll_top(state: dict, surface: str = "list") -> float | None:
    value = get_path(state, f"matrix.scroll.{surface}_top")
    if isinstance(value, (int, float)):
        return float(value)
    if surface == "quiet":
        value = get_path(state, "quiet_gallery.scroll_top")
        if isinstance(value, (int, float)):
            return float(value)
    if surface == "list":
        value = get_path(state, "list_scroll_top")
        if isinstance(value, (int, float)):
            return float(value)
    return None


def check_scroll_restore(
    before_state: dict,
    frames: list[dict],
    *,
    surface: str = "list",
    target_top: float | None = None,
    tolerance: float = 2.0,
) -> list[Finding]:
    """切回图库首帧滚动偏移必须等于目标偏移（零 offset=0 闪回顶帧）。"""
    out: list[Finding] = []
    if target_top is None:
        target_top = scroll_top(before_state, surface)
    if target_top is None:
        return [finding("scroll.probe", "滚动偏移探针", False, f"状态缺少 matrix.scroll.{surface}_top")]
    if not frames:
        return [finding("scroll.input", "切回后抓帧", False, "缺少切回后的帧/状态序列")]
    tops = []
    for index, item in enumerate(frames):
        if isinstance(item, dict) and isinstance(item.get("state"), dict):
            state = item.get("state")
            label = item.get("label", f"frame-{index}")
        elif isinstance(item, dict):
            state = item
            label = item.get("label", f"frame-{index}")
        else:
            state = None
            label = f"frame-{index}"
        top = scroll_top(state or {}, surface)
        tops.append((label, top))
    first_label, first_top = tops[0]
    if first_top is None:
        out.append(finding("scroll.first-frame", "切回首帧滚动偏移", False, "首帧缺少滚动偏移探针"))
    else:
        delta = abs(first_top - target_top)
        flash_zero = target_top > tolerance and first_top <= tolerance
        ok = delta <= tolerance and not flash_zero
        detail = f"首帧 {first_label}: top={first_top:.2f} 目标 {target_top:.2f}（容差 {tolerance}px）"
        if flash_zero:
            detail += "；检测到 offset=0 闪回顶帧"
        out.append(finding("scroll.first-frame", "切回首帧滚动偏移 = 目标偏移", ok, detail))
    for label, top in tops[1:]:
        if top is None:
            out.append(finding(f"scroll.{label}", f"切回后滚动稳定（{label}）", False, "缺少滚动偏移探针"))
        else:
            delta = abs(top - target_top)
            out.append(
                finding(
                    f"scroll.{label}",
                    f"切回后滚动稳定（{label}）",
                    delta <= tolerance,
                    f"top={top:.2f} 目标 {target_top:.2f} 差 {delta:.2f}px",
                )
            )
    return out


def _check_rule(state: dict, rule: dict, viewport: tuple[float, float]) -> Finding:
    kind = rule.get("kind")
    rid = rule.get("id") or f"geometry.{kind}.{rule.get('rect') or rule.get('a') or ''}"
    title = rule.get("title") or f"几何规则 {kind}"
    tol = float(rule.get("tol", 2.0))
    if kind == "inside_viewport":
        name = rule["rect"]
        rect = rect_of(state, name)
        if rect is None:
            return finding(rid, title, False, f"矩形探针 {name} 缺失")
        x0, y0, x1, y1 = _rect_bounds(rect)
        vw, vh = viewport
        ok = x0 >= -tol and y0 >= -tol and x1 <= vw + tol and y1 <= vh + tol
        return finding(rid, title, ok, f"{name}={rect} 视口={vw:.0f}x{vh:.0f}")
    if kind == "min_size":
        rect = rect_of(state, rule["rect"])
        if rect is None:
            return finding(rid, title, False, f"矩形探针 {rule['rect']} 缺失")
        ok = rect[2] >= float(rule.get("w", 0)) - tol and rect[3] >= float(rule.get("h", 0)) - tol
        return finding(rid, title, ok, f"{rule['rect']}={rect} 最小 {rule.get('w')}x{rule.get('h')}")
    if kind == "left_of":
        a = rect_of(state, rule["left"])
        b = rect_of(state, rule["right"])
        if a is None or b is None:
            return finding(rid, title, False, f"探针缺失 {rule['left']}/{rule['right']}")
        gap = float(rule.get("gap", 0.0))
        ok = a[0] + a[2] <= b[0] - gap + tol
        return finding(rid, title, ok, f"{rule['left']} 右缘 {a[0] + a[2]:.1f} vs {rule['right']} 左缘 {b[0]:.1f}（留白 ≥ {gap}）")
    if kind == "no_overlap":
        a = rect_of(state, rule["a"])
        b = rect_of(state, rule["b"])
        if a is None or b is None:
            return finding(rid, title, False, f"探针缺失 {rule['a']}/{rule['b']}")
        area = _overlap_area(a, b)
        ok = area <= float(rule.get("max_area", 1.0))
        return finding(rid, title, ok, f"重叠面积 {area:.1f}px²")
    if kind == "fixed_height":
        rect = rect_of(state, rule["rect"])
        if rect is None:
            return finding(rid, title, False, f"矩形探针 {rule['rect']} 缺失")
        ok = abs(rect[3] - float(rule["height"])) <= tol
        return finding(rid, title, ok, f"高度 {rect[3]:.1f} 期望 {rule['height']}±{tol}")
    if kind == "inside_container":
        child = rect_of(state, rule["rect"])
        parent = rect_of(state, rule["container"])
        if child is None or parent is None:
            return finding(rid, title, False, f"探针缺失 {rule['rect']}/{rule['container']}")
        cx0, cy0, cx1, cy1 = _rect_bounds(child)
        px0, py0, px1, py1 = _rect_bounds(parent)
        ok = cx0 >= px0 - tol and cy0 >= py0 - tol and cx1 <= px1 + tol and cy1 <= py1 + tol
        return finding(rid, title, ok, f"{rule['rect']}={child} 容器 {rule['container']}={parent}")
    if kind == "anchor":
        popup = rect_of(state, rule["rect"])
        anchor = rect_of(state, rule["anchor"])
        if popup is None or anchor is None:
            return finding(rid, title, False, f"探针缺失 {rule['rect']}/{rule['anchor']}")
        axis = rule.get("axis", "x")
        anchor_tol = float(rule.get("tol", 24.0))
        if axis == "x":
            popup_center = popup[0] + popup[2] / 2.0
            anchor_center = anchor[0] + anchor[2] / 2.0
            delta = abs(popup_center - anchor_center)
        elif axis == "left":
            delta = abs(popup[0] - anchor[0])
        elif axis == "y":
            delta = abs(popup[1] - (anchor[1] + anchor[3]))
        else:
            delta = min(
                abs(popup[0] - anchor[0]),
                abs(popup[1] - (anchor[1] + anchor[3])),
            )
        return finding(rid, title, delta <= anchor_tol, f"锚定偏移 {delta:.1f}px（容差 ≤ {anchor_tol}px）")
    if kind == "present":
        r = rect_of(state, rule["rect"])
        return finding(rid, title, r is not None and r[2] > 0 and r[3] > 0, f"{rule['rect']}={r}")
    if kind == "any_present":
        names = rule.get("rects") or []
        found = {name: rect_of(state, name) for name in names}
        visible = [name for name, rect in found.items() if rect is not None and rect[2] > 0 and rect[3] > 0]
        return finding(rid, title, bool(visible), f"候选 {names} 可见：{visible}", {"found": found})
    if kind == "inside_viewport_any":
        names = rule.get("rects") or []
        visible = [(name, rect_of(state, name)) for name in names]
        visible = [(name, rect) for name, rect in visible if rect is not None and rect[2] > 0 and rect[3] > 0]
        if not visible:
            return finding(rid, title, False, f"候选探针均不可见：{names}")
        vw, vh = viewport
        problems = []
        for name, rect in visible:
            x0, y0, x1, y1 = _rect_bounds(rect)
            if x0 < -tol or y0 < -tol or x1 > vw + tol or y1 > vh + tol:
                problems.append(f"{name}={rect}")
        return finding(rid, title, not problems, "全部在视口内" if not problems else f"越界：{', '.join(problems)}")
    return finding(rid, title, False, f"未知几何规则类型 {kind!r}")


def check_geometry_scene(state: dict, scene: dict) -> list[Finding]:
    """按场景规格断言几何：状态事实 + 必需/可选探针 + 规则。"""
    out: list[Finding] = []
    scene_id = scene.get("id", "scene")
    viewport_data = state.get("viewport") or {}
    vw = float(viewport_data.get("w", 0) or 0)
    vh = float(viewport_data.get("h", 0) or 0)
    if vw <= 0 or vh <= 0:
        out.append(finding(f"{scene_id}.viewport", f"{scene_id} 视口", False, f"viewport 无效：{viewport_data}"))
        vw, vh = 1440.0, 900.0
    for path, expected in (scene.get("state_checks") or {}).items():
        actual = get_path(state, path)
        ok = actual == expected
        out.append(
            finding(
                f"{scene_id}.state.{path}",
                f"{scene_id} 状态 {path}",
                ok,
                f"实际 {actual!r} 期望 {expected!r}",
            )
        )
    for path, expected in (scene.get("state_checks_min") or {}).items():
        actual = get_path(state, path)
        ok = isinstance(actual, (int, float)) and actual >= expected
        out.append(
            finding(
                f"{scene_id}.state-min.{path}",
                f"{scene_id} 状态下限 {path}",
                ok,
                f"实际 {actual!r} 期望 ≥ {expected!r}",
            )
        )
    zero_height_allowed = set(scene.get("zero_height_rects") or ["reader_article_col"])
    for name in scene.get("required_rects") or []:
        rect = rect_of(state, name)
        if name in zero_height_allowed:
            ok = rect is not None and rect[2] > 0 and rect[3] >= 0
        else:
            ok = rect is not None and rect[2] > 0 and rect[3] > 0
        out.append(
            finding(
                f"{scene_id}.rect.{name}",
                f"{scene_id} 必需探针 {name}",
                ok,
                f"{name}={rect}",
            )
        )
    for name in scene.get("optional_rects") or []:
        rect = rect_of(state, name)
        out.append(
            finding(
                f"{scene_id}.optional.{name}",
                f"{scene_id} 可选探针 {name}",
                None if rect is None else True,
                "探针未暴露（需真机补探针/人工复核）" if rect is None else f"{name}={rect}",
            )
        )
    for rule in scene.get("rules") or []:
        out.append(_check_rule(state, rule, (vw, vh)))
    if scene.get("viewport_width") is not None:
        expected_w = float(scene["viewport_width"])
        tol = float(scene.get("viewport_tolerance", 8.0))
        out.append(
            finding(
                f"{scene_id}.viewport-width",
                f"{scene_id} 窗口宽度档位",
                abs(vw - expected_w) <= tol,
                f"viewport.w={vw:.1f} 期望 {expected_w:.0f}±{tol:.0f}",
            )
        )
    return out


def check_theme_luma(light_frame: str, dark_frame: str, *, min_delta: float = 10.0) -> list[Finding]:
    light = analyze_frame(light_frame)
    dark = analyze_frame(dark_frame)
    ok = light["mean"] - dark["mean"] >= min_delta
    return [
        finding(
            "theme.luma",
            "浅色/深色主题实际生效",
            ok,
            f"浅色均值 {light['mean']} vs 深色均值 {dark['mean']}（差值需 ≥ {min_delta}）",
            {"light": light, "dark": dark},
        )
    ]


def check_layout_metrics(
    original: dict,
    snapshot: dict,
    *,
    tol_px: float = 2.0,
    print_width: float = 640.0,
    expect_print_width: bool = False,
) -> list[Finding]:
    """矩阵 4：原网页 vs 网页快照同视口 body/主容器宽度与居中偏移 + print 样式隔离。

    `expect_print_width=True` 用于带 print 规则的样本，额外核对打印态主容器宽=640；
    其它样本只验证屏幕态未泄漏与同视口布局一致。
    """
    out: list[Finding] = []
    for side_name, side in (("original", original), ("snapshot", snapshot)):
        screen = (side or {}).get("screen") or {}
        if side.get("error"):
            out.append(finding(f"layout.{side_name}", f"{side_name} 加载", False, str(side["error"])))
            continue
        out.append(
            finding(
                f"layout.{side_name}.print-media-screen",
                f"{side_name} 屏幕态 print 样式不生效",
                screen.get("printMedia") is False,
                f"matchMedia('print').matches={screen.get('printMedia')!r}，主容器法向宽度 {screen.get('mainWidth')}",
            )
        )
        leaked = abs(float(screen.get("mainWidth", 0)) - print_width) <= 1.0 and abs(
            float(screen.get("bodyWidth", 0)) - print_width
        ) <= 1.0
        out.append(
            finding(
                f"layout.{side_name}.print-rule-isolated",
                f"{side_name} 屏幕态未被打印宽度覆盖",
                not leaked,
                f"screen.mainWidth={screen.get('mainWidth')} screen.bodyWidth={screen.get('bodyWidth')}（打印宽度 {print_width}）",
            )
        )
        printed = side.get("print") or {}
        if printed and expect_print_width:
            out.append(
                finding(
                    f"layout.{side_name}.print-rule-present",
                    f"{side_name} 打印态样式保留",
                    abs(float(printed.get("mainWidth", 0)) - print_width) <= 1.0,
                    f"print.mainWidth={printed.get('mainWidth')}（期望 {print_width}）",
                )
            )
    if original.get("error") or snapshot.get("error"):
        return out
    o = original.get("screen") or {}
    s = snapshot.get("screen") or {}
    for key, title in (
        ("bodyWidth", "body 宽度一致"),
        ("mainWidth", "主容器宽度一致"),
        ("mainCenterOffset", "主容器居中偏移一致"),
    ):
        a = o.get(key)
        b = s.get(key)
        if not isinstance(a, (int, float)) or not isinstance(b, (int, float)):
            out.append(finding(f"layout.{key}", title, False, f"指标缺失 original={a!r} snapshot={b!r}"))
            continue
        delta = abs(float(a) - float(b))
        out.append(
            finding(
                f"layout.{key}",
                title,
                delta <= tol_px,
                f"original={float(a):.2f} snapshot={float(b):.2f} 差 {delta:.2f}px（容差 {tol_px}px）",
            )
        )
    return out
