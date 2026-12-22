#!/usr/bin/env python3
"""5 维防翻车交叉矩阵、6 条核心回归与几何/主题矩阵的单一事实源清单。

矩阵编排器 `matrix.py` 与自测均从本文件读取场景与断言口径；新增场景时只改这里。
"""

from __future__ import annotations

MATRICES = [
    {
        "id": "matrix1",
        "title": "跨功能状态交叉矩阵",
        "hotline": "原生子视图返回能否继续打字、视频播放中交互是否打断、面板开关是否推歪顶栏",
        "description": (
            "专治「用完 A 把 B 弄坏」：原生子视图（快照/原位视频/实况）→ 输入法/焦点回流后侧栏新建文件夹、"
            "搜索框、备注框输入中英文；视频播放中段点 ··· 菜单 / 开关标注面板 / 滚动正文不中断不归零不被遮挡；"
            "反复开关标注面板与信息栏前后顶栏按钮 X/Y 偏移 = 0px。"
        ),
        "source": "2026-12-22 真机 45 分钟试用连抓缺陷",
    },
    {
        "id": "matrix2",
        "title": "真实量级缓存与闪烁矩阵",
        "hotline": "剪藏↔图库中段切换零闪回顶帧、保护项淘汰=0、连续抓帧无空白",
        "description": (
            "专治「玩具库全绿、真库狂闪」：高分辨率多图合成夹具；覆盖剪藏↔图像中段切换、连续 10 篇多图剪藏、"
            "大图/iCloud 快看；硬指标为保护项淘汰次数=0、切回首帧滚动偏移=目标偏移（零 offset=0 闪回顶帧）、"
            "连续抓帧无异常全白/空白帧。"
        ),
        "source": "2026-12-22 真机万级库闪烁与 Live 回退低清",
    },
    {
        "id": "matrix3",
        "title": "几何与主题适配矩阵",
        "hotline": "1040/1440 × 明暗 × 玻璃/实色，零截断/折行/锚定漂移",
        "description": (
            "专治「一拉窄就折行/截断/错位」：最小窗 1040 × 常规窗 1440 × 浅/深色 × 玻璃/实色，"
            "遍历高频核心页与关键弹层（日期筛选、标注面板、视频菜单、设置磁盘空间、iCloud 详情顶栏、空态双栏），"
            "校验零文字截断、按钮折行错位、弹层锚定不漂移。"
        ),
        "source": "2026-12-22 窄窗与弹层锚定真机问题",
    },
    {
        "id": "matrix4",
        "title": "真实网站剪藏与快照矩阵",
        "hotline": "原网页 vs 离线快照同视口宽度/居中一致，print 样式不泄漏到屏幕",
        "description": (
            "联动《真实网站测试库》与 extension/test/capture-quality：复用离线样本与 headless Chromium，"
            "同视口比对原网页 vs 网页快照的 body/主容器宽度与居中偏移（容差内），校验 media=print 打印样式"
            "绝不在屏幕态生效；真实站点清单与授权清单留好接口，默认只做离线与授权样本。"
        ),
        "source": "真实网站测试库 + 离线快照 <head>/<style> 保留策略",
    },
    {
        "id": "matrix5",
        "title": "故障与异常注入矩阵",
        "hotline": "桥超时/断网/坏图/大视频不卡死浮条、老图库升级零丢数据零炸库",
        "description": (
            "故意注入：桌面桥接永不回包/超时、网络断开、损坏图片、大体积视频、老版本旧图库升级；"
            "断言扩展浮条在硬超时内退出且保存中支持 Esc/点 × 立即关闭、绝不误报成功；"
            "老图库升级零丢数据零炸库（串起 backgroundStuckResponse / dragSaveStuck / legacy_upgrade_baseline 等）。"
        ),
        "source": "真机插件浮条卡死与老图库升级基线",
    },
]

CORE_REGRESSIONS = [
    {
        "id": "core-01-focus-return",
        "title": "核心回归 1：原生子视图返回后中英文输入成功",
        "covers": ["matrix1"],
        "scenario": "core-01-focus-return.txt",
        "description": "网页快照/原位视频/实况返回后，侧栏新建文件夹、搜索框、备注框输入中英文均真实写入且焦点归还。",
    },
    {
        "id": "core-02-video-interaction",
        "title": "核心回归 2：视频播放中菜单/标注/滚动不中断 + 顶栏坐标锁",
        "covers": ["matrix1"],
        "scenario": "core-02-video-interaction.txt",
        "description": "播放中段点 ··· 菜单、开关标注面板、滚动正文不暂停不归零；反复开关面板顶栏按钮 X/Y 偏移 0px。",
    },
    {
        "id": "core-03-cache-flicker",
        "title": "核心回归 3：真实量级缓存保护与切回零闪回",
        "covers": ["matrix2"],
        "scenario": "core-03-cache-flicker.txt",
        "description": "多图高分辨率夹具下剪藏↔图库中段切换、连续 10 篇多图、大图快看：保护项淘汰=0、首帧偏移=目标、无空白帧。",
    },
    {
        "id": "core-04-geometry-theme",
        "title": "核心回归 4：双窗宽 × 明暗 × 玻璃/实色几何无截断错位",
        "covers": ["matrix3"],
        "scenario": "core-04-geometry-theme.txt",
        "description": "1040/1440 × light/dark × glass/solid 遍历核心页与关键弹层，零截断/折行/锚定漂移。",
    },
    {
        "id": "core-05-real-site-snapshot",
        "title": "核心回归 5：真实站点同视口快照一致与 print 隔离",
        "covers": ["matrix4"],
        "scenario": "core-05-real-site-snapshot.txt",
        "description": "headless Chromium 同视口比对原网页与网页快照 body/主容器宽度和居中偏移；media=print 不泄漏到屏幕态。",
    },
    {
        "id": "core-06-faults-legacy-upgrade",
        "title": "核心回归 6：桥超时/断网/坏图/大视频 + 老图库升级零丢数据",
        "covers": ["matrix5"],
        "scenario": "core-06-faults-legacy-upgrade.txt",
        "description": "扩展浮条硬超时与 Esc/× 立即关闭、绝不误报成功；桥/网络/坏图/大视频错误路径；历史图库夹具升级后真相源字节不变、零炸库。",
    },
]

CORE_NOTE = "6 条核心回归分别映射矩阵 1-5 高频路径与老图库升级；真机 GUI 通过 gui_matrix.py 驱动真实窗口执行，macOS 夜间闭环或隔离 Windows VM 传 --gui 运行。"

# ---------------------------------------------------------------------------
# 矩阵 1：跨功能状态交叉
# ---------------------------------------------------------------------------

FOCUS_SUBVIEWS = ("snapshot", "inline_video", "live_photo")
FOCUS_INPUT_TARGETS = (
    {"target": "new_folder", "label": "侧栏新建文件夹", "require_state": {"matrix.focus.dialog.kind": "new_folder"}},
    {"target": "search", "label": "顶部搜索框", "require_state": {"search_open": True}},
    {"target": "note", "label": "信息栏/标注备注框"},
)
FOCUS_SAMPLE_TEXTS = [
    {"lang": "zh", "text": "新建文件夹测试"},
    {"lang": "en", "text": "Matrix Focus 123"},
]

VIDEO_INTERACTION_STEPS = [
    {"key": "play", "label": "视频播放中段", "action": "video_play", "min_sec": 1.5},
    {"key": "menu", "label": "点右下 ··· 菜单", "action": "video_menu", "expect_menu": "inline-video"},
    {"key": "anno-open", "label": "打开标注面板", "action": "anno=open", "expect_anno": True},
    {"key": "anno-close", "label": "关闭标注面板", "action": "anno=close", "expect_anno": False},
    {"key": "scroll", "label": "滚动正文到中段", "action": "scroll"},
]

PANEL_TOGGLE_SEQUENCE = [
    {"key": "base", "label": "初始"},
    {"key": "inspector-open", "label": "信息栏展开", "action": "inspector=open"},
    {"key": "inspector-close", "label": "信息栏收起", "action": "inspector=close"},
    {"key": "anno-open-1", "label": "标注面板展开 1", "action": "anno=open"},
    {"key": "anno-close-1", "label": "标注面板收起 1", "action": "anno=close"},
    {"key": "anno-open-2", "label": "标注面板展开 2", "action": "anno=open"},
    {"key": "anno-close-2", "label": "标注面板收起 2", "action": "anno=close"},
]

# ---------------------------------------------------------------------------
# 矩阵 2：缓存与闪烁
# ---------------------------------------------------------------------------

CACHE_SCENARIOS = [
    {
        "id": "clip-gallery-mid-switch",
        "title": "剪藏 ↔ 图库中段切换首帧滚动偏移",
        "surface": "list",
        "steps": [
            "打开图库并滚动到列表中段，记录目标偏移",
            "切到剪藏再切回图库，连续抓取首帧与稳定帧",
        ],
        "assertions": ["scroll.first-frame", "cache.protected-evictions", "frames.blank"],
    },
    {
        "id": "ten-multi-image-clips",
        "title": "连续 10 篇多图剪藏",
        "surface": "reader",
        "steps": [
            "使用高分辨率多图文章夹具，依次切换 10 篇（每篇 ≥4 张内联图）",
            "逐篇记录状态与帧，校验保护项淘汰计数恒为 0",
        ],
        "assertions": ["cache.protected-evictions", "cache.watermark", "frames.blank"],
    },
    {
        "id": "hero-icloud-quicklook",
        "title": "大图 / iCloud 快看",
        "surface": "list",
        "steps": [
            "打开 3600×2400 大图与快看/详情覆盖层，来回切换图库与剪藏",
            "抓帧并校验无空白帧、无保护项淘汰、滚动偏移不闪回顶帧",
        ],
        "assertions": ["cache.protected-evictions", "scroll.first-frame", "frames.blank"],
    },
]

FRAME_BLANK_RULES = {
    "allow_blank": 0,
    "description": "连续抓帧允许 0 张异常全白/空白帧（std≤2.5 且均值极端或纯色）。",
}

# ---------------------------------------------------------------------------
# 矩阵 3：几何与主题适配
# ---------------------------------------------------------------------------

GEOMETRY_WIDTHS = (1040, 1440)
GEOMETRY_THEMES = ("light", "dark")
GEOMETRY_MATERIALS = ("glass", "solid")


def geometry_combos() -> list[dict]:
    combos = []
    for width in GEOMETRY_WIDTHS:
        for theme in GEOMETRY_THEMES:
            for material in GEOMETRY_MATERIALS:
                combos.append({"id": f"{width}-{theme}-{material}", "width": width, "theme": theme, "material": material})
    return combos


GEOMETRY_SCENES = [
    {
        "id": "gallery",
        "title": "图库核心页",
        "state_checks": {"space": "gallery"},
        "state_checks_min": {"total": 1},
        "required_rects": ["sidebar_title", "sidebar_collapse_btn", "toolbar_search", "inspector_toggle"],
        "optional_rects": ["inspector_panel", "gallery_tile_first"],
        "rules": [
            {"kind": "left_of", "left": "sidebar_title", "right": "sidebar_collapse_btn", "gap": 2, "title": "长库名不压收起按钮"},
            {"kind": "inside_viewport", "rect": "sidebar_collapse_btn"},
            {"kind": "inside_viewport", "rect": "toolbar_search"},
            {"kind": "min_size", "rect": "sidebar_collapse_btn", "w": 26, "h": 26, "title": "收起按钮不可挤压"},
        ],
    },
    {
        "id": "clips-reader",
        "title": "剪藏阅读核心页",
        "state_checks": {"space": "clips"},
        "state_checks_min": {"total": 1},
        "required_rects": ["reader_header", "reader_pane", "reader_article_col", "sidebar_title", "sidebar_collapse_btn"],
        "optional_rects": ["toc_panel"],
        "rules": [
            {"kind": "left_of", "left": "sidebar_title", "right": "sidebar_collapse_btn", "gap": 2, "title": "侧栏标题不与收起按钮重叠"},
            {"kind": "fixed_height", "rect": "reader_header", "height": 52, "title": "阅读顶栏高度稳定"},
            {"kind": "min_size", "rect": "reader_article_col", "w": 360, "title": "正文列宽可读下限"},
            {"kind": "inside_viewport", "rect": "reader_header"},
            {"kind": "inside_viewport", "rect": "reader_pane"},
        ],
    },
    {
        "id": "snapshot",
        "title": "网页快照阅读页",
        "state_checks": {"reader_view": "snapshot"},
        "required_rects": ["reader_header", "reader_pane"],
        "optional_rects": ["reader_article_col"],
        "rules": [
            {"kind": "fixed_height", "rect": "reader_header", "height": 52},
            {"kind": "inside_viewport", "rect": "reader_header"},
            {"kind": "inside_viewport", "rect": "reader_pane"},
        ],
    },
    {
        "id": "date-filter",
        "title": "日期筛选弹层",
        "state_checks": {"popup": "filter"},
        "required_rects": ["toolbar_search"],
        "optional_rects": ["filter_popup", "sidebar_title"],
        "rules": [
            {"kind": "inside_viewport", "rect": "toolbar_search"},
            {"kind": "present", "rect": "sidebar_title"},
        ],
        "visual_only": "日期弹层四列月份网格文字截断与锚定需真机截图核验（探针未暴露）。",
    },
    {
        "id": "annotation-panel",
        "title": "右侧标注面板",
        "state_checks": {"anno_open": True},
        "optional_rects": ["reader_anno_drawer", "reader_anno_panel"],
        "rules": [
            {"kind": "any_present", "rects": ["reader_anno_drawer", "reader_anno_panel"], "title": "标注面板（抽屉或随文边注）可见"},
            {"kind": "inside_viewport_any", "rects": ["reader_anno_drawer", "reader_anno_panel"], "title": "标注面板在视口内"},
            {"kind": "fixed_height", "rect": "reader_header", "height": 52, "title": "展开标注面板时顶栏高度不变"},
        ],
        "visual_only": "面板内文字截断由真机截图/裁片核验。",
    },
    {
        "id": "video-menu",
        "title": "视频 ··· 菜单",
        "state_checks": {"context_menu": "inline-video"},
        "required_rects": ["reader_header", "reader_pane"],
        "rules": [
            {"kind": "fixed_height", "rect": "reader_header", "height": 52},
            {"kind": "inside_viewport", "rect": "reader_header"},
        ],
        "visual_only": "视频菜单不被原生视频遮挡需真机截图与像素采样核验。",
    },
    {
        "id": "settings-disk-space",
        "title": "设置 · 磁盘空间",
        "state_checks": {"settings_open": True, "settings_tab": "storage"},
        "optional_rects": ["settings_glass_row", "settings_lang_select"],
        "rules": [],
        "visual_only": "磁盘空间卡片文字截断/按钮折行需真机截图核验。",
    },
    {
        "id": "icloud-detail-header",
        "title": "iCloud 详情顶栏",
        "platform_requires": "darwin-apple-photos",
        "state_checks": {"quiet_gallery.apple.permission": "authorized"},
        "optional_rects": ["quiet_info", "quiet_prev", "quiet_next"],
        "rules": [
            {"kind": "any_present", "rects": ["quiet_info", "quiet_prev", "quiet_next"], "title": "iCloud 详情顶栏入口可见"},
        ],
        "visual_only": "iCloud 详情顶栏 6 个入口的截断/错位需 macOS 真机授权后截图核验。",
    },
    {
        "id": "empty-two-pane",
        "title": "空态双栏",
        "state_checks": {"total": 0},
        "required_rects": ["sidebar_title", "sidebar_collapse_btn"],
        "optional_rects": ["toolbar_search"],
        "rules": [
            {"kind": "left_of", "left": "sidebar_title", "right": "sidebar_collapse_btn", "gap": 2},
            {"kind": "inside_viewport", "rect": "sidebar_collapse_btn"},
        ],
        "visual_only": "空态双栏文案截断需真机截图核验。",
    },
]

# ---------------------------------------------------------------------------
# 矩阵 4：真实网站剪藏与快照
# ---------------------------------------------------------------------------

CAPTURE_QUALITY_DIR = "extension/test/capture-quality"
LIVE_URLS_FILE = "extension/test/capture-quality/live-urls.json"
AUTHORIZED_SAMPLES_FILE = "extension/test/capture-quality/real-network-authorized.json"
SNAPSHOT_MEDIA_TEST = "test/snapshotMedia.test.ts"
LAYOUT_VIEWPORT = {"width": 1280, "height": 900}

# ---------------------------------------------------------------------------
# 矩阵 5：故障与异常注入
# ---------------------------------------------------------------------------

LEGACY_FIXTURES = [
    "generation_a_v6",
    "generation_b_v9",
    "generation_c_v12",
    "generation_d_v13",
    "generation_d_v14",
    "anomaly_meta_missing_version",
    "anomaly_meta_corrupt",
    "anomaly_index_zero",
    "anomaly_index_garbage",
    "anomaly_future_library_schema",
    "anomaly_future_item_schema",
]

FAULT_INJECTION_CASES = [
    {
        "id": "bridge-stuck-timeout",
        "title": "桌面桥接永不回包 / 超时",
        "tests": ["test/bridgeTimeout.test.ts", "test/backgroundStuckResponse.test.ts"],
        "assertion": "请求硬超时收口并映射为错误/未知，绝不误报成功，不阻塞后续保存。",
    },
    {
        "id": "floating-bar-exit",
        "title": "浮条硬超时退出 + 保存中 Esc / 点 × 立即关闭",
        "tests": ["test/dragSaveStuck.test.ts"],
        "assertion": "28s 硬超时退出保存态；Esc 与 × 立即隐藏、阻止事件穿透、释放占位、旧回包不覆盖新保存。",
    },
    {
        "id": "network-disconnected",
        "title": "网络断开 / 离线队列",
        "tests": ["test/offlineFlush.test.ts", "test/offlineQueue.test.ts", "test/partialSave.test.ts"],
        "assertion": "断网进离线暂存或明确失败，绝不把暂存/部分失败报成完全成功。",
    },
    {
        "id": "corrupted-image",
        "title": "损坏图片",
        "tests": ["test/imageFetch.test.ts", "test/captureErrors.test.ts", "test/matrixFaults.test.ts"],
        "assertion": "损坏/零字节/不支持格式图片安全降级并保留失败原因，不崩溃不误报成功。",
    },
    {
        "id": "large-video",
        "title": "大体积视频",
        "tests": ["test/video.test.ts", "test/videoDragSave.test.ts", "test/matrixFaults.test.ts"],
        "assertion": "超大视频元数据/载荷在本地与桥端拒绝并提示；视频保存态文案与取消路径不卡死。",
    },
    {
        "id": "legacy-library-upgrade",
        "title": "老版本旧图库升级",
        "tests": [],
        "cargo_test": "legacy_upgrade_baseline",
        "assertion": "v6/v9/v12/v13/v14 与 6 类异常夹具升级后真相源字节不变、索引升到当前 schema、零炸库。",
    },
]

# ---------------------------------------------------------------------------
# 性能阈值映射说明（具体数值见 thresholds.json）
# ---------------------------------------------------------------------------

PERF_REDLINES = {
    "config": "tools/harness/thresholds.json",
    "reuse": ["tools/perf/thresholds.json", "tools/perf/run.py", "crates/app/src/boot_perf.rs", "FRAME_DT"],
    "notes": "阈值按平台与 CI 容差放宽，只拦截断崖式退化；真机帧间隔/启动/滚动指标需带 FULLFOLD_PERF 或 perf 套件采集。",
}
