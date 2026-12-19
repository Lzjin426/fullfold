//! 搜索预览高度/宽度/分栏判定、淡入补间与时长格式化纯函数。

use super::grid::{image_grid_tile_size, GRID_COLS, GRID_GAP, GRID_PAD_BOTTOM, GRID_PAD_TOP};
use super::v3::{
    SearchPanelV3State, SEARCH_COLLAPSE_MS, SEARCH_EXPAND_MS, SEARCH_PREVIEW_FADE_MS,
    SEARCH_PREVIEW_SHIFT_PX, SPLIT_MIN_VIEWPORT_W,
};
use super::*;
use crate::motion::{Curve, Tween};

/// 双栏预览是否真实可见（宽度计算、布局、行点击与 `Esc` 共享唯一判定）。
pub fn search_split_visible(
    expanded: bool,
    preview_open: bool,
    total_visible: usize,
    viewport_w: f32,
) -> bool {
    expanded && preview_open && total_visible > 0 && viewport_w >= SPLIT_MIN_VIEWPORT_W
}

/// 顶栏预览切换按钮是否显示：无结果/无命中隐藏；最近视图只在有最近打开项时显示。
pub fn search_preview_toggle_visible(
    show_recents: bool,
    recent_opened_len: usize,
    visible_total: usize,
) -> bool {
    if show_recents {
        recent_opened_len > 0
    } else {
        visible_total > 0
    }
}

/// 少量/单组结果判定（对齐 `search4.html` `#win.few`）。
pub fn search_panel_is_few(
    multi_mode: bool,
    type_tab: PanelType,
    total_visible: usize,
    show_recents: bool,
    distinct_groups: usize,
) -> bool {
    !multi_mode
        && type_tab == PanelType::All
        && (total_visible < 3 || show_recents || distinct_groups <= 1)
}

/// 是否渲染整行来源筛选条（少量结果隐藏整行来源；已激活非全部筛选或外部查询在途时保留）。
pub fn search_show_source_bar(
    is_few: bool,
    source_filter: PanelSourceFilter,
    external_pending: bool,
) -> bool {
    !is_few || source_filter != PanelSourceFilter::All || external_pending
}

/// 估算列表区自然内容高度（px），用于动态内容高度连续过渡，避免固定 `520px` 死白。
pub fn estimate_search_list_height(
    image_count: usize,
    clip_row_count: usize,
    body_row_count: usize,
    show_headers: bool,
    left_pane_w: f32,
) -> f32 {
    let mut h = super::frame::SEARCH_RESULT_LIST_PAD_TOP + super::frame::SEARCH_RESULT_LIST_PAD_BOTTOM;
    if image_count > 0 {
        if show_headers {
            h += super::frame::SEARCH_RESULT_GROUP_HEADER_FIRST_H;
        }
        let rows = image_count.div_ceil(GRID_COLS);
        let (_, tile_h) = image_grid_tile_size((left_pane_w - super::frame::SEARCH_RESULT_LIST_PAD_X * 2.0).max(180.0));
        h += GRID_PAD_TOP + rows as f32 * tile_h + rows.saturating_sub(1) as f32 * GRID_GAP + GRID_PAD_BOTTOM;
    }
    let text_rows = clip_row_count + body_row_count;
    if text_rows > 0 {
        if show_headers {
            h += super::frame::SEARCH_RESULT_GROUP_HEADER_H;
        }
        h += text_rows as f32 * super::frame::SEARCH_RESULT_ROW_H;
    }
    h
}

/// 同步托盘目标高度补间（展开/增高 285ms，收起 180ms；打断平滑；减弱动效瞬时落位）。
pub fn sync_search_panel_height(
    v3: &mut SearchPanelV3State,
    target_h: f32,
    expanded: bool,
    reduce_motion: bool,
    now: Instant,
) {
    let target = if expanded { target_h.max(0.0) } else { 0.0 };
    if reduce_motion {
        v3.height_anim.jump(target);
        return;
    }
    let cur = v3.height_anim.value(now);
    if (cur - target).abs() <= 0.5 && v3.height_anim.done(now) {
        return;
    }
    let (dur, curve) = if expanded {
        (SEARCH_EXPAND_MS, Curve::EaseOut)
    } else {
        (SEARCH_COLLAPSE_MS, Curve::EaseIn)
    };
    v3.height_anim.retarget(target, dur, curve, now);
}

/// 双栏切换选中条目时触发第四版 `peekIn` 淡入（230ms ease，从 -6px 滑入；减弱动效直接 1.0）。
pub fn sync_search_preview_fade(
    v3: &mut SearchPanelV3State,
    key: &str,
    reduce_motion: bool,
    now: Instant,
) -> f32 {
    if v3.preview_fade_key.as_deref() != Some(key) {
        v3.preview_fade_key = Some(key.to_string());
        if reduce_motion {
            v3.preview_fade.jump(1.0);
        } else {
            let mut tw = Tween::new(0.0);
            tw.retarget(1.0, SEARCH_PREVIEW_FADE_MS, Curve::CssEase, now);
            v3.preview_fade = tw;
        }
    } else if reduce_motion && !v3.preview_fade.done(now) {
        v3.preview_fade.jump(1.0);
    }
    v3.preview_fade.value(now).clamp(0.0, 1.0)
}

/// 预览层帧映射：进度 → (不透明度, 水平偏移 px)；起点 -6px，落位 0。
pub fn search_preview_fade_frame(progress: f32) -> (f32, f32) {
    let p = progress.clamp(0.0, 1.0);
    (p, -SEARCH_PREVIEW_SHIFT_PX * (1.0 - p))
}

/// 预览分栏关闭（按钮切换/Esc/零结果/收起）时清掉淡入 key，下次重新打开重新播放 `peekIn`。
pub fn reset_search_preview_fade_if_hidden(v3: &mut SearchPanelV3State, split_active: bool) {
    if !split_active {
        v3.preview_fade_key = None;
    }
}

pub fn format_video_duration(ms: u64) -> String {
    let total = ms / 1000;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}
