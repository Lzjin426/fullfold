//! 剪藏阅读器正文排版参数表（纯函数 + 共享视觉 token）。
//!
//! 文字层级、段落节奏、引用/代码/表格/行内代码与列表样式全部从 `palette.rs`
//! 与 `metrics.rs` 取色取尺度；`TextViewStyle` 只负责把这些 token 折进
//! Markdown 渲染器。用户可调的 4 个排版项（字号 / 行距 / 版心宽度 / 字体）与
//! 首行缩进开关只在展示层生效，不改正文持久化内容与数据格式。

use gpui_kit::component::text::TextViewStyle;
use gpui_kit::*;

use crate::palette::{Palette, RADIUS_CHIP, RADIUS_CONTROL, alpha_mul};
use crate::ui::metrics::{SPACE_12, SPACE_16, SPACE_8};

/// 正文排版基准字号（用户字号未设置时的原型换算基准）。
pub(crate) const READER_BODY_BASE_PX: f32 = 15.0;

/// 各级 Markdown 标题相对正文字号的倍率（H1～H4 为主层级，H5/H6 降级弱化）。
fn heading_scale(level: u8) -> f32 {
    match level {
        1 => 1.72,
        2 => 1.33,
        3 => 1.15,
        4 => 1.0,
        5 => 0.93,
        _ => 0.86,
    }
}

/// 标题字号：随正文字号等比缩放并四舍五入到整数像素（避免半像素抖动）。
pub(crate) fn heading_font_px(level: u8, body_px: f32) -> f32 {
    let body = if body_px.is_finite() && body_px > 0.0 {
        body_px
    } else {
        READER_BODY_BASE_PX
    };
    (body * heading_scale(level)).round().max(11.0)
}

/// 段落间距（rem）：随正文字号等比增长，16px 基准下约 1.12em。
pub(crate) fn paragraph_gap_rems(body_px: f32) -> f32 {
    let body = if body_px.is_finite() && body_px > 0.0 {
        body_px
    } else {
        READER_BODY_BASE_PX
    };
    ((body * 1.12) / 16.0).clamp(0.7, 1.5)
}

/// 代码块外壳：走共享 `subtle` / `divider` token，顶部留出语言标识与复制按钮位。
pub(crate) fn code_block_style(p: &Palette) -> StyleRefinement {
    StyleRefinement::default()
        .bg(alpha_mul(p.subtle, 0.9))
        .border_1()
        .border_color(p.divider)
        .rounded(px(RADIUS_CONTROL))
        .pt(px(30.))
        .pl(px(SPACE_16))
        .pr(px(SPACE_16))
        .pb(px(SPACE_12))
}

/// 表格外框：圆角 + 细分隔线 + 主画布底。
pub(crate) fn table_style(p: &Palette) -> StyleRefinement {
    StyleRefinement::default()
        .rounded(px(RADIUS_CONTROL))
        .border_color(p.divider)
        .bg(p.raised)
}

/// 表头行：轻底色 + 次级墨色 + 中等字重。
pub(crate) fn table_head_style(p: &Palette) -> StyleRefinement {
    StyleRefinement::default()
        .bg(p.subtle)
        .text_color(p.text_secondary)
        .font_weight(FontWeight::MEDIUM)
}

/// 表格单元格：统一内边距与行高；颜色沿用表头/正文继承，避免盖掉表头墨色。
pub(crate) fn table_cell_style(_p: &Palette, body_px: f32) -> StyleRefinement {
    StyleRefinement::default()
        .px(px(SPACE_12))
        .py(px(SPACE_8))
        .line_height(relative(1.5))
        .text_size(px((body_px - 1.0).clamp(12.5, 20.0)))
}

/// 引用块：3px 左侧细条 + 柔和浅底 + 轻内边距（配色全部取自 `palette.rs`）。
pub(crate) fn blockquote_style(p: &Palette) -> StyleRefinement {
    StyleRefinement::default()
        .border_l_3()
        .border_color(alpha_mul(p.text_tertiary, 0.45))
        .bg(alpha_mul(p.subtle, 0.9))
        .pl(px(SPACE_16))
        .pr(px(SPACE_16))
        .pt(px(SPACE_12))
        .pb(px(SPACE_12))
        .rounded(px(RADIUS_CONTROL))
        .text_color(p.text_secondary)
}

/// 行内代码芯片：沿用 `hover` 底与 `RADIUS_CHIP`，等宽字形由渲染器默认提供。
pub(crate) fn inline_code_style(p: &Palette) -> StyleRefinement {
    StyleRefinement::default()
        .bg(p.hover)
        .rounded(px(RADIUS_CHIP))
        .px(px(4.))
        .py(px(1.))
}

/// 列表标记（无序圆点 / 有序数字 / 任务勾选框轮廓）：弱化为三级墨色。
pub(crate) fn list_marker_style(p: &Palette) -> StyleRefinement {
    StyleRefinement::default().text_color(p.text_tertiary)
}

/// 组装剪藏正文 `TextViewStyle`：唯一入口，调用点不再散写字号/间距/表格样式。
pub(crate) fn reader_text_view_style(p: &Palette, body_px: f32) -> TextViewStyle {
    let body = if body_px.is_finite() && body_px > 0.0 {
        body_px
    } else {
        READER_BODY_BASE_PX
    };
    let mut style = TextViewStyle::default()
        .paragraph_gap(rems(paragraph_gap_rems(body)))
        .heading_font_size(move |level, _base| px(heading_font_px(level, body)))
        .code_block(code_block_style(p))
        .table(table_style(p))
        .table_head(table_head_style(p))
        .table_cell(table_cell_style(p, body))
        .inline_code(gpui_kit::HighlightStyle {
            background_color: Some(p.hover),
            ..Default::default()
        });
    style.is_dark = p.is_dark;
    style
}
