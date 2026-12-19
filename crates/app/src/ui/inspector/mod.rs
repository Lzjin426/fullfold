//! 右侧并排信息栏（图库与剪藏共用，Resurf 风格）。
//!
//! - 两个空间都是右侧正常分栏：展开时挤开主内容区，绝不悬浮遮挡。
//! - 单选：预览图、圆角一体式色带（左键复制 HEX / 右键搜相似色）、快捷输出条（复制/Finder/外部打开/导出）、
//!   标题、真正多行自动增高备注、标签与树形文件夹（点主体跳转筛选、点 × 移除归属，绝不误删）、
//!   可编辑/可打开来源链接、极淡圆角属性卡片、EXIF 折叠。
//!   文章条目不显示图库专属色带，也没有封面时不再渲染空灰框。
//! - 多选：真实缩略图叠卡、总体积统计、批量复制/导出/删除、原子批量标签与文件夹归属。
//! - 统一弹窗创建/重命名/删除确认方法。

use crate::api::{Exif, Folder, ItemStatus, Patch};
use crate::bg::Job;
use crate::fake::{fmt_datetime_cn, fmt_num, fmt_size};
use crate::motion::Spring;
use crate::palette::{alpha_mul, hex_to_hsla, mix, transparent};
use crate::ui::menu::list_natural_height;
use crate::ui::metrics;
use crate::ui::widgets::*;
use crate::{
    edit_commit_plan, purge_summary_of, AppView, DialogKind, DialogState, EditCommit, EditField,
    EditInput, Editing, ItemId, ItemKind, NavSel, PurgeSummary,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::cell::Cell;
use std::rc::Rc;
use web_time::Instant;

/// 检查器顶部预览图的显示条件：
/// 内嵌详情工作区已经有大画布，检查器不再重复展示同一张图，把空间留给
/// 色板、备注、标签与元数据；普通网格/列表选中素材时照常展示。
pub(crate) fn show_inspector_preview(mode: Option<crate::PreviewMode>) -> bool {
    mode != Some(crate::PreviewMode::Detail)
}

/// 多选操作按钮的最小可读宽度：4 个汉字 52 + 图标 14 + 间距 6 + 左右内边距 12 = 84。
/// 再小会挤掉「完成整理」，再大会把 3 个按钮挤成两行。
const INSP_ACTION_MIN_W: f32 = 84.0;
const INSP_ACTION_GAP: f32 = 6.0;

/// 多选操作按钮按面板可用宽度均衡分行：返回每行按钮数。
///
/// 每行按钮的最小总宽都不超过可用宽度，因此任何窗口宽度下都不会横向溢出、
/// 裁掉最右侧按钮；行内由 `flex_1` 均分剩余宽度。
fn balanced_action_rows(count: usize, avail_w: f32) -> Vec<usize> {
    if count == 0 {
        return Vec::new();
    }
    let mut per_row = 1usize;
    while (per_row + 1) as f32 * INSP_ACTION_MIN_W + per_row as f32 * INSP_ACTION_GAP
        <= avail_w + 0.01
    {
        per_row += 1;
    }
    let row_count = count.div_ceil(per_row);
    let base = count / row_count;
    let extra = count % row_count;
    (0..row_count)
        .map(|i| base + usize::from(i < extra))
        .collect()
}

/// 把操作按钮按均衡分行包成行元素；`flex_wrap` 兜底字体异常变宽的极端情况。
fn wrapped_action_rows(buttons: Vec<Stateful<Div>>) -> Vec<Div> {
    let mut buttons = buttons.into_iter();
    let avail = (crate::INSPECTOR_W - 32.0).max(INSP_ACTION_MIN_W);
    let mut rows = Vec::new();
    for row_len in balanced_action_rows(buttons.len(), avail) {
        let mut row = h_flex().gap(px(INSP_ACTION_GAP)).flex_wrap();
        for _ in 0..row_len {
            if let Some(btn) = buttons.next() {
                row = row.child(btn);
            }
        }
        rows.push(row);
    }
    rows
}

/// EXIF 段是否有任意可展示字段；全空时整段隐藏，不再显示「无 EXIF 数据」占位。
fn exif_has_any(exif: &Exif) -> bool {
    exif.camera.is_some()
        || exif.lens.is_some()
        || exif.taken_at.is_some()
        || exif.iso.is_some()
        || exif.aperture.is_some()
        || exif.shutter.is_some()
        || exif.focal.is_some()
}

/// 预览卡内图片的内圆角。
///
/// 渲染器（gpui-pre）把 `rounded` 作用到「元素框 ∩ 图片内容框」上，再按交集矩形钳制：
/// - 宽图上下留边（内容条高度 < 卡片高）时，圆角落在内容条的角上，会在留边处刻出
///   弧形缺口（底部两角最明显）→ 此时不给图片圆角（0），留白交给卡片自己的色板渐变；
/// - 图片高度贴满或超出卡片（同比例、竖图、4:3 等）时，可见区域就是整个元素框，
///   圆角正好作用在卡片四角 → 给 1px 内圆角，避免直角顶穿外框圆角。
fn preview_image_radius(image_w: u32, image_h: u32, box_w: f32, box_h: f32) -> f32 {
    let image_ratio = image_w.max(1) as f32 / image_h.max(1) as f32;
    let draw_h = box_w / image_ratio;
    if draw_h >= box_h - 0.5 {
        crate::palette::inner_border_radius(crate::palette::RADIUS_CARD, 1.0)
    } else {
        0.0
    }
}

fn open_url_in_browser(url: &str) {
    if let Ok(normalized) = crate::platform::shell::normalize_user_http_url(url) {
        let _ = crate::platform::shell::open_url(&normalized);
    }
}

mod widgets;
mod trash_panel;
pub(crate) mod popovers;
mod export_popover;
pub(crate) mod tag_batch;
mod panel;
mod article_fields;
mod image_panel;
mod meta_more;
mod rating;
mod sources;
mod video_info;
mod quiet;
mod sections;
mod folder_picker;
mod actions;
mod trash_done;
mod quiet_tags;
mod quiet_tags_batch;
mod external;
mod tag_cleanup_actions;
pub(crate) use actions::tag_op_error_title;



/// 图片详情里的作者行：去除首尾空白后为空则不展示（不占高度）。
fn image_author(author: Option<&str>) -> Option<&str> {
    author.map(str::trim).filter(|author| !author.is_empty())
}

/// 多选标签区为空时的诚实提示：若已选条目里至少有一张带标签则提示「无共同标签」，否则「无标签」。
pub(super) fn empty_tags_label(batch: bool, any_selected_has_tag: bool) -> &'static str {
    if batch && any_selected_has_tag {
        crate::i18n::t("无共同标签")
    } else {
        crate::i18n::t("无标签")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn image_author_hides_blank_values() {
        assert_eq!(image_author(Some("Jane Doe")), Some("Jane Doe"));
        assert_eq!(image_author(Some("   ")), None);
        assert_eq!(image_author(None), None);
    }

    #[::core::prelude::v1::test]
    fn exif_section_hides_only_when_every_field_is_empty() {
        let empty = Exif::default();
        assert!(!exif_has_any(&empty), "全空必须整段隐藏");
        // 任意一个字段有值都必须照常展示。
        let cases: Vec<Exif> = vec![
            Exif {
                camera: Some("Canon EOS R6".into()),
                ..Default::default()
            },
            Exif {
                lens: Some("RF 35mm F1.8".into()),
                ..Default::default()
            },
            Exif {
                taken_at: Some("2026-10-07 15:55".into()),
                ..Default::default()
            },
            Exif {
                iso: Some(400),
                ..Default::default()
            },
            Exif {
                aperture: Some("f/2.8".into()),
                ..Default::default()
            },
            Exif {
                shutter: Some("1/250 s".into()),
                ..Default::default()
            },
            Exif {
                focal: Some("35 mm".into()),
                ..Default::default()
            },
        ];
        for exif in cases {
            assert!(exif_has_any(&exif), "{exif:?} 不应隐藏");
        }
    }

    #[::core::prelude::v1::test]
    fn preview_image_radius_only_when_content_reaches_card_corners() {
        // 卡片内盒：308 − 2×16 − 2×1 边框 = 274 × 182。渲染器按宽度铺满、高度随比例：
        // 内容高度 < 卡片高（上下留边）时圆角会刻在内容条上，必须为 0；
        // 高度贴满/超出（含竖图溢出裁切）时可见区=元素框，圆角落在卡片四角，必须给内圆角。
        let (bw, bh) = (274.0, 182.0);
        let inner = crate::palette::inner_border_radius(crate::palette::RADIUS_CARD, 1.0);
        // 3:2：高度 182.7 ≥ 182 → 贴满四角，需要内圆角。
        assert_eq!(preview_image_radius(1500, 1000, bw, bh), inner);
        // 16:9 宽图：内容高 154 < 182 → 上下留边，不给图片圆角。
        assert_eq!(preview_image_radius(1600, 900, bw, bh), 0.0);
        // 3:4 竖图：内容高 365 溢出裁切 → 可见区是整框，需要内圆角。
        assert_eq!(preview_image_radius(900, 1200, bw, bh), inner);
        // 方图：内容高 274 溢出 → 内圆角。
        assert_eq!(preview_image_radius(1000, 1000, bw, bh), inner);
        // 防御：宽高为 0 时按 1 计算，不出现 NaN/除零。
        let r = preview_image_radius(0, 0, bw, bh);
        assert!(r == 0.0 || r == inner, "0 尺寸不应产生非法圆角：{r}");
    }

    #[::core::prelude::v1::test]
    fn multi_action_rows_never_overflow_the_panel() {
        // 面板 308、左右各 16 内边距 → 可用 276。
        let avail = crate::INSPECTOR_W - 32.0;
        assert_eq!(balanced_action_rows(5, avail), vec![3, 2], "收件箱五项分两行");
        assert_eq!(balanced_action_rows(4, avail), vec![2, 2], "归档四项均衡两行");
        assert_eq!(balanced_action_rows(3, avail), vec![3], "全部三项单行");
        assert_eq!(balanced_action_rows(2, avail), vec![2], "回收站两项单行");
        assert_eq!(balanced_action_rows(0, avail), Vec::<usize>::new());
        // 从单个按钮的最小可读宽度起，任意可用宽度下每行都不横向裁切。
        for width in INSP_ACTION_MIN_W.ceil() as usize..=500 {
            let avail = width as f32;
            let rows = balanced_action_rows(5, avail);
            assert_eq!(rows.iter().sum::<usize>(), 5, "按钮不能丢");
            for &n in &rows {
                let need = n as f32 * INSP_ACTION_MIN_W
                    + (n.saturating_sub(1)) as f32 * INSP_ACTION_GAP;
                assert!(need <= avail + 0.01, "avail={avail} row={n} 需要 {need}");
            }
        }
    }

    #[::core::prelude::v1::test]
    fn empty_tags_label_distinguishes_batch_with_tags() {
        assert_eq!(empty_tags_label(false, false), crate::i18n::t("无标签"));
        assert_eq!(empty_tags_label(false, true), crate::i18n::t("无标签"));
        assert_eq!(empty_tags_label(true, false), crate::i18n::t("无标签"));
        assert_eq!(empty_tags_label(true, true), crate::i18n::t("无共同标签"));
    }

    #[::core::prelude::v1::test]
    fn inspector_preview_is_hidden_only_in_embedded_detail() {
        assert!(
            !show_inspector_preview(Some(crate::PreviewMode::Detail)),
            "详情工作区已有大画布，检查器不再重复预览图"
        );
        assert!(show_inspector_preview(None), "普通选中素材照常展示预览");
        assert!(
            show_inspector_preview(Some(crate::PreviewMode::QuickLook)),
            "空格快看是浮层，检查器预览保持"
        );
    }
}
