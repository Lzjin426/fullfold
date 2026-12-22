#!/usr/bin/env python3
"""矩阵断言契约用的合成状态样本（与 devtools 状态字段同构，不启动 GUI）。

仅用于自测/离线契约验证：证明断言引擎能区分「正确状态」与「注入缺陷」，
真实 GUI 结果仍必须来自带 devtools 的真实应用状态文件。
"""

from __future__ import annotations

from copy import deepcopy


def _rect(x: float, y: float, w: float, h: float) -> list[float]:
    return [x, y, w, h]


def base_state(*, space: str = "clips", width: float = 1440.0, height: float = 900.0) -> dict:
    return {
        "phase": "settled",
        "pid": 4242,
        "space": space,
        "theme": "light",
        "total": 12,
        "selection": 1,
        "view_mode": "waterfall",
        "inspector_open": False,
        "anno_open": False,
        "anno_mode": None,
        "context_menu": None,
        "popup": None,
        "reader_view": "clean",
        "reader_ready": True,
        "reader_article": True,
        "snapshot_state": "Ready",
        "settings_open": False,
        "settings_tab": None,
        "viewport": {"w": width, "h": height},
        "rects": {
            "sidebar_title": _rect(16, 14, 150, 24),
            "sidebar_collapse_btn": _rect(176, 12, 28, 28),
            "toolbar_search": _rect(224, 12, 260, 30),
            "inspector_toggle": _rect(width - 44, 12, 28, 28),
            "inspector_panel": None,
            "reader_header": _rect(260, 0, width - 260, 52),
            "reader_pane": _rect(260, 52, width - 260, height - 52),
            "reader_article_col": _rect(420, 140, 720, height - 200),
            "reader_anno_panel": None,
            "reader_anno_drawer": None,
            "gallery_tile_first": _rect(280, 80, 220, 300),
            "reader_tools": {
                "rp:focus": _rect(width - 420, 12, 28, 28),
                "rp:find": _rect(width - 384, 12, 28, 28),
                "rp:typo": _rect(width - 348, 12, 28, 28),
                "rp:annotations": _rect(width - 312, 12, 28, 28),
                "rp:archive": _rect(width - 276, 12, 28, 28),
                "rp:more": _rect(width - 240, 12, 28, 28),
                "rp:inspector": _rect(width - 204, 12, 28, 28),
            },
        },
        "named_rects": {},
        "inline_video": {"active": None, "error": None, "resume_sec": {}, "video_probe": {}, "scroll_probe": {}, "paint_gen": 0},
        "video_tasks": {"playback": {"playing": False, "sec": 0.0, "duration_ms": 0}},
        "quiet_gallery": {"apple": {"permission": "not_determined", "active": False}},
        "matrix": {
            "cache": {
                "image": {
                    "entries": 24,
                    "bytes": 12_000_000,
                    "budget": 75_497_472,
                    "entry_cap": 360,
                    "protected": 12,
                    "revisit_protected": 8,
                    "pinned": False,
                    "pending": 1,
                    "evictions_total": 5,
                    "protected_evictions_total": 0,
                },
                "reader": {
                    "entries": 6,
                    "bytes": 4_000_000,
                    "budget": 67_108_864,
                    "entry_cap": 200,
                    "protected": 0,
                    "revisit_protected": 0,
                    "pinned": False,
                    "pending": 0,
                    "evictions_total": 0,
                    "protected_evictions_total": 0,
                },
            },
            "scroll": {
                "list_top": 0.0,
                "list_pending_restore": None,
                "list_reset_pending": False,
                "list_memory": {},
                "quiet_top": 0.0,
                "quiet_pending_y": None,
                "reader_top": 0,
            },
            "focus": {
                "search": False,
                "search_text": "",
                "search_open": False,
                "panel_query": None,
                "dialog": None,
                "inline_folder": None,
                "reader_find": None,
                "editing_annotation": None,
                "note_editor": None,
                "annotation_panel_open": False,
                "media_panel_target": None,
            },
        },
    }


def scene_state(scene_id: str, *, width: float = 1440.0, theme: str = "light") -> dict:
    state = base_state(space="clips", width=width)
    state["theme"] = theme
    if scene_id == "gallery":
        state["space"] = "gallery"
        state["view_mode"] = "waterfall"
        state["inspector_open"] = True
        state["rects"]["inspector_panel"] = _rect(width - 320, 52, 320, 848)
    elif scene_id == "clips-reader":
        state["space"] = "clips"
    elif scene_id == "snapshot":
        state["reader_view"] = "snapshot"
        state["snapshot_state"] = "Ready"
    elif scene_id == "date-filter":
        state["popup"] = "filter"
    elif scene_id == "annotation-panel":
        state["anno_open"] = True
        state["anno_mode"] = "margin"
        state["rects"]["reader_anno_panel"] = _rect(width - 320, 52, 320, 848)
        state["matrix"]["focus"]["annotation_panel_open"] = True
    elif scene_id == "video-menu":
        state["context_menu"] = "inline-video"
    elif scene_id == "settings-disk-space":
        state["settings_open"] = True
        state["settings_tab"] = "storage"
        state["rects"]["settings_glass_row"] = _rect(360, 240, 640, 44)
        state["rects"]["settings_lang_select"] = _rect(360, 180, 280, 36)
    elif scene_id == "icloud-detail-header":
        state["space"] = "gallery"
        state["quiet_gallery"]["apple"] = {"permission": "authorized", "active": True}
        state["rects"]["quiet_info"] = _rect(600, 14, 28, 28)
        state["rects"]["quiet_prev"] = _rect(540, 14, 28, 28)
        state["rects"]["quiet_next"] = _rect(572, 14, 28, 28)
    elif scene_id == "empty-two-pane":
        state["total"] = 0
        state["reader_ready"] = False
    return state


def focus_timeline() -> tuple[list[dict], dict]:
    """原生视图返回后，新建文件夹 / 搜索框 / 备注框分别输入中英文的成功时间线。"""
    steps: list[dict] = []
    expectations: dict = {}
    texts = [("zh", "新建文件夹测试"), ("en", "Matrix Focus 123")]
    for view in ("snapshot", "inline_video", "live_photo"):
        steps.append({"label": f"view-{view}", "state": {"reader_view": "snapshot" if view == "snapshot" else "clean"}})
    dialog_state = base_state()
    dialog_state["search_open"] = True
    dialog_state["search"] = texts[0][1]
    dialog_state["matrix"]["focus"].update(
        {
            "search": True,
            "search_text": texts[0][1],
            "search_open": True,
            "dialog": {"kind": "new_folder", "input_focused": True, "input_text": texts[1][1], "busy": False},
            "note_editor": {"target": "Image { item_id: \"cap_demo\" }", "text": texts[0][1]},
        }
    )
    steps.append({"label": "after-return", "state": dialog_state})
    expectations["after-return"] = {"target": "dialog", "text": texts[1][1], "require_focus": True}
    search_state = deepcopy(dialog_state)
    search_state["matrix"]["focus"]["dialog"] = None
    search_state["matrix"]["focus"]["search_text"] = texts[0][1]
    steps.append({"label": "search-zh", "state": search_state})
    expectations["search-zh"] = {"target": "search", "text": texts[0][1]}
    note_state = deepcopy(search_state)
    note_state["matrix"]["focus"]["note_editor"]["text"] = texts[1][1]
    steps.append({"label": "note-en", "state": note_state})
    expectations["note-en"] = {"target": "note_editor", "text": texts[1][1]}
    return steps, expectations


def video_timeline() -> list[dict]:
    base = base_state()
    active = ["cap_video", "v0"]
    timeline = []
    for ix, (label, sec, playing) in enumerate(
        [
            ("playing", 4.2, True),
            ("menu", 5.1, True),
            ("anno-open", 6.0, True),
            ("anno-close", 6.8, True),
            ("scroll", 7.9, True),
        ]
    ):
        state = deepcopy(base)
        state["inline_video"]["active"] = active
        state["video_tasks"]["playback"] = {"playing": playing, "sec": sec, "duration_ms": 120000}
        state["anno_open"] = label in ("anno-open",)
        if label == "menu":
            state["context_menu"] = "inline-video"
        state["inline_video"]["video_probe"] = {"origin": [420.0, 200.0], "size": [640.0, 360.0], "paint_gen": ix + 1}
        state["inline_video"]["scroll_probe"] = {"origin": [420.0, 200.0], "size": [640.0, 360.0], "paint_gen": ix + 1}
        state["matrix"]["scroll"]["reader_top"] = ix * 120
        timeline.append({"label": label, "state": state})
    return timeline


def panel_states() -> tuple[list[dict], list[str]]:
    states = []
    labels = []
    for ix, (label, anno, inspector) in enumerate(
        [
            ("base", False, False),
            ("inspector-open", False, True),
            ("inspector-close", False, False),
            ("anno-open-1", True, False),
            ("anno-close-1", False, False),
            ("anno-open-2", True, False),
            ("anno-close-2", False, False),
        ]
    ):
        state = base_state()
        state["anno_open"] = anno
        state["inspector_open"] = inspector
        # 顶栏按钮坐标锁死：不随面板开关变化（合成基准）。
        state["rects"]["inspector_panel"] = _rect(1120, 52, 320, 848) if inspector else None
        states.append(state)
        labels.append(label)
    return states, labels


def cache_baseline_final() -> tuple[dict, dict]:
    before = base_state()
    after = deepcopy(before)
    after["matrix"]["cache"]["image"].update(
        {"entries": 30, "bytes": 30_000_000, "evictions_total": 17, "protected_evictions_total": 0}
    )
    after["matrix"]["cache"]["reader"].update(
        {"entries": 8, "bytes": 8_000_000, "evictions_total": 6, "protected_evictions_total": 0}
    )
    return before, after


def scroll_before_after() -> tuple[dict, list[dict]]:
    before = base_state(space="gallery")
    before["matrix"]["scroll"]["list_top"] = 1840.0
    frame = deepcopy(before)
    frame["matrix"]["scroll"]["list_top"] = 1840.0
    settled = deepcopy(before)
    settled["matrix"]["scroll"]["list_top"] = 1839.4
    return before, [{"label": "first-frame", "state": frame}, {"label": "settled", "state": settled}]


def layout_metrics_pair() -> tuple[dict, dict]:
    original = {
        "screen": {"bodyWidth": 1280.0, "mainWidth": 760.0, "mainCenterOffset": 0.0, "printMedia": False},
        "print": {"bodyWidth": 1280.0, "mainWidth": 640.0, "mainCenterOffset": 0.0, "printMedia": True},
    }
    snapshot = deepcopy(original)
    snapshot["screen"]["mainWidth"] = 761.2  # 容差 2px 内
    return original, snapshot
