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
    folder_menu_plan, item_menu_plan, menu_folder_list, menu_item, menu_panel, menu_section,
    open_label, tag_menu_plan, trash_nav_menu_plan, MenuEntry, MenuPanel, SelectionSummary,
};
use crate::ui::metrics::{self, menu as menu_metrics};
use crate::ui::shortcuts::{current_combo_label, current_delete_label};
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

mod preview;
mod reader;
mod menu_items;
mod menu;
mod dialog;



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

/// Quiet 图库「导入到图库」菜单的文件夹清单：按父子树展开，层级用全角空格缩进。
pub(crate) fn quiet_import_folder_choices(
    folders: &[crate::api::Folder],
) -> Vec<(crate::api::FolderId, String)> {
    fn walk(
        folders: &[crate::api::Folder],
        parent: Option<&str>,
        depth: usize,
        out: &mut Vec<(crate::api::FolderId, String)>,
    ) {
        let mut children: Vec<&crate::api::Folder> = folders
            .iter()
            .filter(|f| f.parent.as_deref() == parent)
            .collect();
        children.sort_by(|a, b| crate::ui::widgets::nat_cmp(&a.name, &b.name));
        for folder in children {
            out.push((
                folder.id.clone(),
                format!("{}{}", "　".repeat(depth), folder.name),
            ));
            walk(folders, Some(folder.id.as_str()), depth + 1, out);
        }
    }
    let mut out = Vec::new();
    walk(folders, None, 0, &mut out);
    out
}

/// 侧栏「文件夹 +」菜单项：新建文件夹恒可用；导入 Quiet 仓库按 CLI 是否就绪启用。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FolderAddEntry {
    NewFolder,
    ImportQuiet,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FolderAddItem {
    pub entry: FolderAddEntry,
    pub label: &'static str,
    /// 副标题：导入项给出「可用 / 未安装」引导。
    pub hint: Option<&'static str>,
    pub enabled: bool,
}

/// 侧栏「文件夹 +」当前空间是否弹出菜单：
/// 仅图像模式保留菜单（新建文件夹 + 导入外部仓库…）；剪藏模式直接新建文件夹。
pub(crate) fn folder_add_opens_menu(space: AppSpace) -> bool {
    space == AppSpace::Gallery
}

pub(crate) fn folder_add_menu_items(space: AppSpace, quiet_cli_present: bool) -> Vec<FolderAddItem> {
    if !folder_add_opens_menu(space) {
        return Vec::new();
    }
    vec![
        FolderAddItem {
            entry: FolderAddEntry::NewFolder,
            label: crate::i18n::t("新建文件夹"),
            hint: None,
            enabled: true,
        },
        FolderAddItem {
            entry: FolderAddEntry::ImportQuiet,
            label: crate::i18n::t("导入外部仓库…"),
            hint: Some(if quiet_cli_present {
                crate::i18n::t("把本机 Quiet 库作为只读图库来源")
            } else {
                crate::i18n::t("未找到 Quiet 连接组件 · 装好后可用")
            }),
            enabled: quiet_cli_present,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::{
        copyable_source_url, folder_add_menu_items, folder_add_opens_menu,
        folder_color_popover_menu, is_folder_color_popover_name, quicklook_card_rect, scrim_alphas,
        FolderAddEntry,
    };
    use crate::AppSpace;
    use gpui_kit::{point, px};

    #[::core::prelude::v1::test]
    fn folder_add_menu_disables_quiet_import_without_cli() {
        // 图像模式 + CLI 就绪：两项都可点，导入项带一句可用说明。
        let ready = folder_add_menu_items(AppSpace::Gallery, true);
        assert_eq!(ready.len(), 2);
        assert!(ready.iter().all(|item| item.enabled));
        let quiet_ready = ready
            .iter()
            .find(|item| item.entry == FolderAddEntry::ImportQuiet)
            .expect("必须提供导入外部仓库项");
        assert!(quiet_ready.hint.unwrap().contains("只读"));

        // CLI 缺失：导入项禁用并附安装引导；新建文件夹不受影响。
        let missing = folder_add_menu_items(AppSpace::Gallery, false);
        let quiet_missing = missing
            .iter()
            .find(|item| item.entry == FolderAddEntry::ImportQuiet)
            .unwrap();
        assert!(!quiet_missing.enabled, "未装 CLI 时导入项必须禁用");
        assert!(quiet_missing.hint.unwrap().contains("未找到 Quiet 连接组件"));
        let new_folder = missing
            .iter()
            .find(|item| item.entry == FolderAddEntry::NewFolder)
            .unwrap();
        assert!(new_folder.enabled, "新建文件夹不受 quiet CLI 影响");
        assert_eq!(new_folder.label, "新建文件夹");
    }

    #[::core::prelude::v1::test]
    fn clips_folder_add_skips_menu_and_external_vault_import() {
        // 剪藏模式：点「+」直接进入新建文件夹，不弹菜单，任何情况下都不出现导入外部仓库入口。
        assert!(!folder_add_opens_menu(AppSpace::Clips));
        assert!(folder_add_menu_items(AppSpace::Clips, true).is_empty());
        assert!(folder_add_menu_items(AppSpace::Clips, false).is_empty());
        // 图像模式仍保留原菜单（含导入外部仓库…）。
        assert!(folder_add_opens_menu(AppSpace::Gallery));
        assert!(
            folder_add_menu_items(AppSpace::Gallery, true)
                .iter()
                .any(|item| item.entry == FolderAddEntry::ImportQuiet)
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
        // 「导入到图库」菜单：按父子树展开、同级按名称排序、子级用全角空格缩进。
        let folders = vec![
            crate::api::Folder {
                id: "b".into(),
                name: "B 项目".into(),
                parent: None,
                color: None,
                item_count: 0,
            },
            crate::api::Folder {
                id: "a".into(),
                name: "A 目录".into(),
                parent: None,
                color: None,
                item_count: 0,
            },
            crate::api::Folder {
                id: "b1".into(),
                name: "子文件夹".into(),
                parent: Some("b".into()),
                color: None,
                item_count: 0,
            },
        ];
        let choices = super::quiet_import_folder_choices(&folders);
        let labels: Vec<String> = choices.iter().map(|(_, l)| l.clone()).collect();
        assert_eq!(
            labels,
            vec!["A 目录".to_string(), "B 项目".to_string(), "　子文件夹".to_string()]
        );
        assert_eq!(choices[2].0, "b1");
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
