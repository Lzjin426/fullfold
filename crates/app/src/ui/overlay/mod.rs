//! 全窗浮层：
//! - 高清空格预览（优先加载无损原图，ObjectFit::Contain 不裁切长图/宽图，双边视口适配，
//!   顶栏快捷复制/Finder/删除/缩放还原，点背景关闭，双击缩放，翻页同步选区）
//! - 统一右键上下文菜单（卡片/多选、文件夹、回收站）
//! - 统一弹窗（新建根/子文件夹、重命名、删除确认、清空回收站、彻底删除）
//! - 欢迎页与外部拖拽导入蒙层

use crate::api::{Folder, ItemKind};
use crate::bg::Job;
use crate::motion::overlay_frame;
use crate::palette::{
    FOLDER_COLORS, alpha_mul, hex_to_hsla, inner_border_radius, mix, RADIUS_DIALOG,
};
use crate::ui::dialog::{dialog_meta, dialog_validate_for_state, DialogValidation};
use crate::PreviewSource;
use crate::ui::menu::{
    folder_menu_plan, folder_more_menu_plan, item_menu_plan, item_more_menu_plan, menu_folder_list, menu_item, menu_item_tree, menu_panel, menu_section,
    open_label, tag_menu_plan, trash_nav_menu_plan, MenuEntry, MenuPanel, SelectionSummary,
};
use crate::ui::metrics::{self, menu as menu_metrics};
use crate::ui::shortcuts::command_combo_label;
use crate::ui::widgets::*;
use crate::{AppSpace, AppView, ContextMenuKind, NavSel};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Enter, Escape, Input};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::text::TextView;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use web_time::Instant;

/// 图片快看整窗版式四周留给按钮与底部胶囊的适应边距（顶/底各 60、左/右各 56）。
// 适应倍率四周留白：给左上 Live / 右上关闭 / 左右切图 / 底部缩放胶囊让出完整安全区，
// 让静态图与原生实况视图的矩形都不与 GPUI 控件重叠。
pub(crate) const QUICKLOOK_IMAGE_FIT_PAD_X: f32 = 56.0;
pub(crate) const QUICKLOOK_IMAGE_FIT_PAD_Y: f32 = 60.0;
// 详情画布四周留白：横向避开画布左右切图按钮（12..40），纵向留出呼吸边距。
pub(crate) const DETAIL_IMAGE_FIT_PAD_X: f32 = 48.0;
pub(crate) const DETAIL_IMAGE_FIT_PAD_Y: f32 = QUICKLOOK_IMAGE_FIT_PAD_Y;
pub(crate) const DETAIL_INSPECTOR_MIN_W: f32 = 420.0;

/// 图片快看遮罩：对齐主稿 `#171c2448`，轻压暗背景但仍可辨认应用内容。
pub(crate) fn quicklook_image_scrim_alpha(alpha: f32) -> f32 {
    (0x48 as f32 / 255.0) * alpha.clamp(0.0, 1.0)
}

/// 图片快看控件几何（逻辑像素）：渲染与原生虚化保护区共用同一份尺寸。
pub(crate) const QUICKLOOK_IMAGE_CLOSE_INSET: f32 = 20.0;
pub(crate) const QUICKLOOK_IMAGE_CLOSE_SIZE: f32 = 34.0;
/// 快看右上角「复制给 Agent」与关闭钮之间的间距。
pub(crate) const QUICKLOOK_IMAGE_AGENT_GAP: f32 = 8.0;

/// 图片快看右上角关闭键的实际右内缩：窗口控制按钮在右侧时整体左移避让。
pub(crate) fn quicklook_close_right_inset() -> f32 {
    crate::platform::caps::topbar_right_inset(QUICKLOOK_IMAGE_CLOSE_INSET)
}

/// 卡片/浮层右上角控件需要为窗口控制按钮额外让出的水平内边距。
pub(crate) fn window_controls_overlap_pad(viewport_w: f32, rect_right: f32) -> f32 {
    if !crate::platform::caps().window_controls_on_right {
        return 0.0;
    }
    let controls_left = viewport_w - crate::WINDOW_CONTROLS_W;
    (rect_right - (controls_left - 8.0)).max(0.0)
}
pub(crate) const QUICKLOOK_IMAGE_STEP_INSET: f32 = 18.0;
pub(crate) const QUICKLOOK_IMAGE_STEP_SIZE: f32 = 34.0;
pub(crate) const QUICKLOOK_IMAGE_CTRL_H: f32 = 40.0;
pub(crate) const QUICKLOOK_IMAGE_CTRL_BOTTOM: f32 = 17.0;
pub(crate) const QUICKLOOK_IMAGE_CTRL_RADIUS: f32 = 12.0;
/// 详情画布图片圆角（静态图与原生实况视图共用，避免两处漂移）。
pub(crate) const DETAIL_IMAGE_RADIUS: f32 = 6.0;
pub(crate) const QUICKLOOK_IMAGE_RADIUS: f32 = 5.0;
/// 底部胶囊首帧尚未实测时的保守宽度（下一帧由 canvas 探针写回真实矩形）。
pub(crate) const QUICKLOOK_IMAGE_CTRL_FALLBACK_W_MULTI: f32 = 320.0;
pub(crate) const QUICKLOOK_IMAGE_CTRL_FALLBACK_W_SINGLE: f32 = 220.0;
/// 图片缩放百分比文本的固定宽度：跨一位/两位/三位百分比不推挤相邻按钮。
pub(crate) const QUICKLOOK_ZOOM_PILL_W: f32 = 48.0;
/// 底栏计数「当前 / 总数」固定宽度：按总数位数一次性预留，切图不左右跳动。
pub(crate) fn quicklook_counter_width(total: usize) -> f32 {
    let digits = total.max(1).to_string().len();
    49.0 + digits.saturating_sub(2) as f32 * 14.0
}

/// 静态图片快看原生虚化保护区：主图 + 四周控件（右上关闭、左右切图、底部缩放胶囊）。
pub(crate) fn image_quicklook_glass_holes(
    viewport_w: f32,
    viewport_h: f32,
    total: usize,
    image: Option<crate::overlay_pos::Rect>,
    ctrl: Option<crate::ui::image_viewer::ViewerRect>,
) -> Vec<crate::quicklook_glass::BlurHole> {
    use crate::quicklook_glass::BlurHole;
    let mut holes = Vec::with_capacity(5);
    holes.push(BlurHole::rounded(
        viewport_w - quicklook_close_right_inset() - QUICKLOOK_IMAGE_CLOSE_SIZE,
        QUICKLOOK_IMAGE_CLOSE_INSET,
        QUICKLOOK_IMAGE_CLOSE_SIZE,
        QUICKLOOK_IMAGE_CLOSE_SIZE,
        QUICKLOOK_IMAGE_CLOSE_SIZE * 0.5,
    ));
    if total > 1 {
        let step_y = (viewport_h - QUICKLOOK_IMAGE_STEP_SIZE) * 0.5;
        holes.push(BlurHole::rounded(
            QUICKLOOK_IMAGE_STEP_INSET,
            step_y,
            QUICKLOOK_IMAGE_STEP_SIZE,
            QUICKLOOK_IMAGE_STEP_SIZE,
            QUICKLOOK_IMAGE_STEP_SIZE * 0.5,
        ));
        holes.push(BlurHole::rounded(
            viewport_w - QUICKLOOK_IMAGE_STEP_INSET - QUICKLOOK_IMAGE_STEP_SIZE,
            step_y,
            QUICKLOOK_IMAGE_STEP_SIZE,
            QUICKLOOK_IMAGE_STEP_SIZE,
            QUICKLOOK_IMAGE_STEP_SIZE * 0.5,
        ));
    }
    let ctrl = ctrl.unwrap_or_else(|| {
        let w = if total > 1 {
            QUICKLOOK_IMAGE_CTRL_FALLBACK_W_MULTI
        } else {
            QUICKLOOK_IMAGE_CTRL_FALLBACK_W_SINGLE
        };
        crate::ui::image_viewer::ViewerRect::new(
            (viewport_w - w) * 0.5,
            viewport_h - QUICKLOOK_IMAGE_CTRL_BOTTOM - QUICKLOOK_IMAGE_CTRL_H,
            w,
            QUICKLOOK_IMAGE_CTRL_H,
        )
    });
    holes.push(BlurHole::rounded(
        ctrl.x,
        ctrl.y,
        ctrl.w,
        ctrl.h,
        QUICKLOOK_IMAGE_CTRL_RADIUS,
    ));
    if let Some(img) = image.filter(|r| r.w > 0.5 && r.h > 0.5) {
        holes.push(BlurHole::rounded(
            img.x,
            img.y,
            img.w,
            img.h,
            QUICKLOOK_IMAGE_RADIUS,
        ));
    }
    holes.push(BlurHole::rounded(
        viewport_w
            - quicklook_close_right_inset()
            - QUICKLOOK_IMAGE_CLOSE_SIZE
            - QUICKLOOK_IMAGE_AGENT_GAP
            - QUICKLOOK_IMAGE_CLOSE_SIZE,
        QUICKLOOK_IMAGE_CLOSE_INSET,
        QUICKLOOK_IMAGE_CLOSE_SIZE,
        QUICKLOOK_IMAGE_CLOSE_SIZE,
        QUICKLOOK_IMAGE_CLOSE_SIZE * 0.5,
    ));
    holes
}

/// 空格快看卡片矩形（GPUI 顶左原点、逻辑像素）：渲染与原生虚化背板共用同一份布局。
pub(crate) fn quicklook_card_rect(
    viewport_w: f32,
    viewport_h: f32,
) -> (f32, f32, f32, f32) {
    // 先按视口取 76%×84%，再受 960px 上限和窗口安全边距约束；不用 clamp，
    // 避免极窄/极矮窗口出现 min > max 的 panic。
    let card_w = (viewport_w * 0.76)
        .min(960.0)
        .max(320.0)
        .min((viewport_w - 24.0).max(240.0));
    let card_h = (viewport_h * 0.84)
        .max(200.0)
        .min((viewport_h - 32.0).max(200.0));
    (
        (viewport_w - card_w) * 0.5,
        (viewport_h - card_h) * 0.5,
        card_w,
        card_h,
    )
}

/// 遮罩只允许一层：有定格图时外层透明、内层 tint；无图时外层 scrim、内层透明。
fn scrim_alphas(has_backdrop: bool, is_dark: bool, alpha: f32) -> (f32, f32) {
    if has_backdrop {
        (0.0, (if is_dark { 0.38 } else { 0.08 }) * alpha)
    } else {
        ((if is_dark { 0.50 } else { 0.16 }) * alpha, 0.0)
    }
}

/// 「文件夹颜色」左键浮层在右键菜单槽位里的标记名。
///
/// 左键点侧栏文件夹图标时，复用 `ContextMenuKind::Folder` 槽位打开一个只含色板的浮层；
/// 判定靠这个不可见前缀（不会进入任何渲染文本）。Esc、点外关闭与「单键不穿透」
/// 全部沿用右键菜单的现成机制，浮层状态互斥与状态文件口径也自动一致。
/// 不用 Window keyed state：`use_keyed_state` 只允许在渲染阶段调用，事件处理器里调用会直接 panic。
pub(crate) const FOLDER_COLOR_POPOVER_MARKER: &str = "\u{1}folder-color-popover";

/// 构造「只含色板」的文件夹菜单槽位：`anchor` 为图标点击位置，浮层贴其右侧展开，
/// 越界由 `overlay_pos::clamp_into` 统一收进窗口安全区。
pub(crate) fn folder_color_popover_menu(
    id: crate::api::FolderId,
    anchor: gpui_kit::Point<gpui_kit::Pixels>,
) -> crate::ContextMenu {
    crate::ContextMenu {
        kind: ContextMenuKind::Folder {
            id,
            name: FOLDER_COLOR_POPOVER_MARKER.to_string(),
        },
        pos: gpui_kit::point(
            anchor.x + gpui_kit::px(8.0),
            anchor.y - gpui_kit::px(32.0),
        ),
    }
}

/// 打开中的文件夹菜单是否应渲染成只含色板的浮层。
pub(crate) fn is_folder_color_popover_name(name: &str) -> bool {
    name == FOLDER_COLOR_POPOVER_MARKER
}

pub(crate) mod live_photo;
mod preview;
mod quicklook_image;
mod reader;
mod menu_items;
mod menu_more;
mod toolbar_menu;
mod menu_folder;
mod menu;
pub(crate) mod inline_video_menu;
mod dialog;
pub(crate) mod recapture_dialog;



/// 右键菜单「复制原网页链接」可用的来源网址：仅单选、且去空白后非空时才显示。
pub(crate) fn copyable_source_url(n: usize, source_url: Option<&str>) -> Option<String> {
    if n != 1 {
        return None;
    }
    let url = source_url?.trim();
    if url.is_empty() {
        None
    } else {
        Some(url.to_string())
    }
}

/// Quiet 图库「导入到图库」菜单的文件夹条目：结构化 `(id, name, depth)`，
/// 名称保持原样，层级缩进由菜单行渲染（`menu_item_tree`）负责，绝不拼进文案。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct QuietImportFolderChoice {
    pub(crate) id: crate::api::FolderId,
    pub(crate) name: String,
    pub(crate) depth: usize,
}

/// Quiet 图库「导入到图库」菜单的文件夹清单：按父子树展开，同级按名称排序。
pub(crate) fn quiet_import_folder_choices(
    folders: &[crate::api::Folder],
) -> Vec<QuietImportFolderChoice> {
    fn walk(
        folders: &[crate::api::Folder],
        parent: Option<&str>,
        depth: usize,
        out: &mut Vec<QuietImportFolderChoice>,
    ) {
        let mut children: Vec<&crate::api::Folder> = folders
            .iter()
            .filter(|f| f.parent.as_deref() == parent)
            .collect();
        children.sort_by(|a, b| crate::ui::widgets::nat_cmp(&a.name, &b.name));
        for folder in children {
            out.push(QuietImportFolderChoice {
                id: folder.id.clone(),
                name: folder.name.clone(),
                depth,
            });
            walk(folders, Some(folder.id.as_str()), depth + 1, out);
        }
    }
    let mut out = Vec::new();
    walk(folders, None, 0, &mut out);
    out
}

/// 侧栏「文件夹 +」点击后的唯一动作：无论剪藏页还是图像页，都直接打开
/// 纯粹的「新建文件夹」弹窗；外部图库接入统一只走上方独立的「外部仓库 +」。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FolderAddAction {
    OpenNewFolderDialog,
}

pub(crate) const fn folder_add_action(_space: AppSpace) -> FolderAddAction {
    FolderAddAction::OpenNewFolderDialog
}

#[cfg(test)]
mod tests {
    use super::{
        copyable_source_url, folder_add_action, folder_color_popover_menu, image_quicklook_glass_holes,
        is_folder_color_popover_name, quicklook_card_rect, quicklook_close_right_inset,
        quicklook_image_scrim_alpha, scrim_alphas, FolderAddAction,
    };
    use crate::AppSpace;
    use gpui_kit::{point, px};

    #[::core::prelude::v1::test]
    fn folder_add_opens_new_folder_dialog_in_both_spaces() {
        // 剪藏与图像两页统一：点「文件夹 +」直接新建文件夹，不再弹出任何二级菜单。
        assert_eq!(
            folder_add_action(AppSpace::Clips),
            FolderAddAction::OpenNewFolderDialog
        );
        assert_eq!(
            folder_add_action(AppSpace::Gallery),
            FolderAddAction::OpenNewFolderDialog
        );
    }

    #[::core::prelude::v1::test]
    fn quicklook_card_is_centered_and_inside_safe_margins() {
        let (x, y, w, h) = quicklook_card_rect(1360.0, 861.0);
        assert!((x * 2.0 + w - 1360.0).abs() < 0.01, "卡片水平居中");
        assert!((y * 2.0 + h - 861.0).abs() < 0.01, "卡片垂直居中");
        assert!(w >= 320.0 && h >= 200.0);
        // 小窗口也必须是合法矩形，供原生虚化层直接使用。
        let (x, y, w, h) = quicklook_card_rect(400.0, 300.0);
        assert!(w > 0.0 && h > 0.0 && x >= 0.0 && y >= 0.0);
        assert!(x + w <= 400.0 + 0.01 && y + h <= 300.0 + 0.01);
    }

    #[::core::prelude::v1::test]
    fn copy_url_only_for_single_selection_with_real_source() {
        assert_eq!(
            copyable_source_url(1, Some(" https://x.com/alice/status/1 \n")),
            Some("https://x.com/alice/status/1".to_string())
        );
        assert_eq!(copyable_source_url(1, None), None, "本地素材无来源网址");
        assert_eq!(copyable_source_url(1, Some("   ")), None, "空白网址不显示");
        assert_eq!(
            copyable_source_url(2, Some("https://example.com/a")),
            None,
            "多选不显示复制链接"
        );
    }

    #[::core::prelude::v1::test]
    fn quiet_import_folder_choices_walk_tree_and_indent() {
        // 「导入到图库」菜单：按父子树展开、同级按名称排序；名称保持原名、层级结构化返回。
        let folders = vec![
            crate::api::Folder {
                id: "b".into(),
                name: "B 项目".into(),
                parent: None,
                color: None,
                icon: None,
                item_count: 0,
            },
            crate::api::Folder {
                id: "a".into(),
                name: "A 目录".into(),
                parent: None,
                color: None,
                icon: None,
                item_count: 0,
            },
            crate::api::Folder {
                id: "b1".into(),
                name: "子文件夹".into(),
                parent: Some("b".into()),
                color: None,
                icon: None,
                item_count: 0,
            },
        ];
        let choices = super::quiet_import_folder_choices(&folders);
        let rows: Vec<(&str, &str, usize)> = choices
            .iter()
            .map(|c| (c.id.as_str(), c.name.as_str(), c.depth))
            .collect();
        assert_eq!(
            rows,
            vec![("a", "A 目录", 0), ("b", "B 项目", 0), ("b1", "子文件夹", 1)]
        );
        assert_eq!(choices[2].name, "子文件夹", "子级名称必须与原名完全相等");
        assert!(!choices[2].name.contains('　'), "名称里绝不拼全角空格缩进");
    }

    #[::core::prelude::v1::test]
    fn quicklook_image_scrim_uses_light_draft_tint() {
        assert!((quicklook_image_scrim_alpha(1.0) - 0x48 as f32 / 255.0).abs() < 1e-6);
        assert_eq!(quicklook_image_scrim_alpha(0.0), 0.0);
        assert!((quicklook_image_scrim_alpha(0.5) - 0x48 as f32 / 510.0).abs() < 1e-6);
    }

    #[::core::prelude::v1::test]
    fn image_quicklook_glass_holes_cover_image_and_four_controls() {
        let image = crate::overlay_pos::Rect::new(100.0, 80.0, 800.0, 600.0);
        let ctrl = crate::ui::image_viewer::ViewerRect::new(810.0, 1023.0, 260.0, 40.0);
        let holes = image_quicklook_glass_holes(1920.0, 1080.0, 11, Some(image), Some(ctrl));
        assert_eq!(holes.len(), 6, "主图 + 关闭 + 左右切图 + 底部胶囊 + 复制给 Agent");
        assert_eq!(
            holes[0],
            crate::quicklook_glass::BlurHole::rounded(
                1920.0 - quicklook_close_right_inset() - 34.0,
                20.0,
                34.0,
                34.0,
                17.0
            )
        );
        assert_eq!(holes[1], crate::quicklook_glass::BlurHole::rounded(18.0, 523.0, 34.0, 34.0, 17.0));
        assert_eq!(holes[2], crate::quicklook_glass::BlurHole::rounded(1868.0, 523.0, 34.0, 34.0, 17.0));
        assert_eq!(holes[3], crate::quicklook_glass::BlurHole::rounded(810.0, 1023.0, 260.0, 40.0, 12.0));
        assert_eq!(holes[4], crate::quicklook_glass::BlurHole::rounded(100.0, 80.0, 800.0, 600.0, 5.0));
        assert_eq!(
            holes[5],
            crate::quicklook_glass::BlurHole::rounded(
                1920.0 - quicklook_close_right_inset() - 34.0 - 8.0 - 34.0,
                20.0,
                34.0,
                34.0,
                17.0
            )
        );
        // 单图时不生成左右切图孔；胶囊未实测前按居中保守区域保护。
        let single = image_quicklook_glass_holes(1360.0, 860.0, 1, None, None);
        assert_eq!(single.len(), 3);
        assert_eq!(single[0].x, 1360.0 - quicklook_close_right_inset() - 34.0);
        assert_eq!(single[1].w, 220.0);
        assert!((single[1].x - (1360.0 - 220.0) * 0.5).abs() < 0.01);
        assert_eq!(single[2].x, 1360.0 - quicklook_close_right_inset() - 34.0 - 8.0 - 34.0);
    }

    #[::core::prelude::v1::test]
    fn scrim_never_double_layers() {
        let (outer, inner) = scrim_alphas(true, true, 1.0);
        assert_eq!(outer, 0.0);
        assert_eq!(inner, 0.38);
        let (outer, inner) = scrim_alphas(false, true, 1.0);
        assert_eq!(outer, 0.50);
        assert_eq!(inner, 0.0);
    }

    #[::core::prelude::v1::test]
    fn folder_color_popover_menu_is_marked_and_anchored_next_to_icon() {
        // 左键图标入口复用右键菜单槽位：kind 保持 Folder，但 name 是专用标记。
        let anchor = point(px(40.0), px(300.0));
        let menu = folder_color_popover_menu("fld_a".to_string(), anchor);
        match &menu.kind {
            crate::ContextMenuKind::Folder { id, name } => {
                assert_eq!(id, "fld_a");
                assert!(
                    is_folder_color_popover_name(name),
                    "左键入口必须带色板浮层标记：{name:?}"
                );
            }
            _ => panic!("色板浮层必须复用 Folder 槽位"),
        }
        // 锚点 = 图标右侧 8px、纵向以图标为中线的面板左上角（越界由 clamp_into 收口）。
        assert_eq!(menu.pos.x.as_f32(), 48.0);
        assert_eq!(menu.pos.y.as_f32(), 268.0);
        // 普通右键菜单不受影响。
        assert!(!is_folder_color_popover_name("alpha"));
        assert!(!is_folder_color_popover_name("文件夹颜色"));
    }

}
