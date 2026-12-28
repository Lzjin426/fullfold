//! Content popup.

use super::*;
use fullfold_core::config::settings::ExternalRepoKind;

/// 外部仓库接入菜单：与紧凑菜单同宽，标题下按接入类型分组，组间由 MenuPanel 画分隔线。
pub(crate) const EXTERNAL_REPO_PANEL_W: f32 = menu_metrics::WIDTH;
pub(crate) const EXTERNAL_REPO_HEADER_H: f32 = menu_metrics::ROW_H;
pub(crate) const EXTERNAL_REPO_ROW_H: f32 = menu_metrics::ROW_H;

/// 菜单条目所属分组：0 为笔记/图库来源，1 为分隔线后的本地目录快捷入口。
pub(crate) const EXTERNAL_REPO_GROUP_MAIN: u8 = 0;
pub(crate) const EXTERNAL_REPO_GROUP_DIRECTORY: u8 = 1;

/// 外部仓库 `+` 菜单单一条目：文案、仓库类型、稳定 key 与分组是同一份清单。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ExternalRepoAddEntry {
    pub key: &'static str,
    pub kind: ExternalRepoKind,
    pub title: &'static str,
    pub group: u8,
}

fn external_repo_entry(
    key: &'static str,
    kind: ExternalRepoKind,
    title: &'static str,
    group: u8,
) -> ExternalRepoAddEntry {
    ExternalRepoAddEntry { key, kind, title, group }
}

/// 紧凑接入菜单条目：只有图标语义（kind）与名称；iCloud 照片随平台条件出现。
pub(crate) fn external_repo_add_entries(apple_supported: bool) -> Vec<ExternalRepoAddEntry> {
    use ExternalRepoKind as K;
    let mut entries = vec![
        external_repo_entry("ext:add:quiet", K::Quiet, crate::i18n::t("Quiet 仓库"), EXTERNAL_REPO_GROUP_MAIN),
        external_repo_entry("ext:add:obsidian", K::Obsidian, crate::i18n::t("Obsidian 仓库"), EXTERNAL_REPO_GROUP_MAIN),
        external_repo_entry("ext:add:logseq", K::Logseq, crate::i18n::t("Logseq 仓库"), EXTERNAL_REPO_GROUP_MAIN),
        external_repo_entry("ext:add:siyuan", K::SiYuan, crate::i18n::t("思源笔记"), EXTERNAL_REPO_GROUP_MAIN),
    ];
    if apple_supported {
        entries.push(external_repo_entry("ext:add:apple", K::ApplePhotos, crate::i18n::t("iCloud 照片"), EXTERNAL_REPO_GROUP_MAIN));
    }
    entries.extend([
        external_repo_entry("ext:add:eagle", K::Eagle, crate::i18n::t("Eagle 图库"), EXTERNAL_REPO_GROUP_MAIN),
        external_repo_entry("ext:add:folder", K::Folder, crate::i18n::t("挂载本机文件夹…"), EXTERNAL_REPO_GROUP_DIRECTORY),
    ]);
    entries
}

/// 直接由菜单清单推导自然高度（含面板内边距与分组分隔线），供布局测试和小窗校验共用。
#[cfg(test)]
pub(crate) fn external_repo_menu_est_height(apple_supported: bool) -> f32 {
    let mut blocks: Vec<Vec<f32>> = Vec::new();
    let mut current_group = None;
    for entry in external_repo_add_entries(apple_supported) {
        if current_group != Some(entry.group) {
            blocks.push(Vec::new());
            if current_group.is_none() {
                blocks.last_mut().expect("block").push(EXTERNAL_REPO_HEADER_H);
            }
            current_group = Some(entry.group);
        }
        blocks.last_mut().expect("block").push(EXTERNAL_REPO_ROW_H);
    }
    crate::ui::menu::menu_est_height(blocks.iter().map(Vec::as_slice))
}

/// 弹层内容可用高度（与窗口顶部安全区保持 16px 底边距；过矮时保留最小可操作高度）。
pub(crate) fn popup_max_height(viewport_h: f32, top_y: f32) -> f32 {
    (viewport_h - top_y - metrics::SPACE_16).min(720.0).max(80.0)
}

/// 外部仓库 `+` 弹出块定位：从触发点向右下方展开并夹紧在窗口可视区内。
///
/// 水平与垂直都只做「向右下偏移 + 越界回夹」，与侧栏右键菜单同一方向手感；
/// 窄窗/矮窗时自动收进窗口内，绝不出界。
pub(crate) fn external_popup_position(
    ax: f32,
    ay: f32,
    est_h: f32,
    viewport_w: f32,
    viewport_h: f32,
    panel_w: f32,
) -> (f32, f32) {
    let max_x = (viewport_w - panel_w - 10.0).max(10.0);
    let max_y = (viewport_h - est_h - 10.0).max(10.0);
    ((ax + 4.0).clamp(10.0, max_x), (ay + 6.0).clamp(10.0, max_y))
}

/// 剪藏「更多」菜单横坐标：锚定触发按钮真实右缘（与菜单右缘对齐），
/// 只在触发按钮矩形尚未登记时用阅读顶栏同源右缘偏移兜底，并夹紧进窗口。
pub(crate) fn reader_more_menu_x(
    anchor_right: Option<f32>,
    pane_right: f32,
    right_inset: f32,
    panel_w: f32,
    viewport_w: f32,
) -> f32 {
    let right = anchor_right.unwrap_or(pane_right - right_inset);
    let max_x = (viewport_w - panel_w - 10.0).max(10.0);
    (right - panel_w).clamp(10.0, max_x)
}

impl AppView {
    pub fn render_root_popup(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let kind = self.navigation.popup?;
        let p = self.palette;
        let now = Instant::now();
        let prog = self.navigation.popup_anim.value(now);
        let frame = overlay_frame(prog);
        let is_gallery = self.space == AppSpace::Gallery;
        let panel_w = match kind {
            PopupKind::ImportMenu => menu_metrics::WIDTH,
            PopupKind::ExternalRepoAdd => EXTERNAL_REPO_PANEL_W,
            PopupKind::Filter => super::filter_popup::FILTER_PANEL_W,
            PopupKind::ReaderMore => menu_metrics::WIDTH,
        };
        let is_reader_menu = matches!(kind, PopupKind::ReaderMore);
        let mut top_y = if is_reader_menu { 54.0 } else { 48.0 };
        // 只有预估内容超过可用高度才限高滚动；短弹层保持自然高度，绝不留白。
        // 上限给足（720），让图库筛选这类中长弹层在常见窗口高度下完整展开；
        // 真正超高时由 MenuPanel 在保留圆角外壳的前提下滚动内容。
        let max_h = popup_max_height(self.viewport_h, top_y);
        let mut menu = menu_panel("pop-panel", panel_w);
        if is_reader_menu {
            // 对齐 V9 参考稿：剪藏「更多」用浅灰圆角浮壳（与排版弹层同一档浮壳色）。
            menu = menu.with_surface(
                crate::ui::settings_modal::SettingsStyle::for_palette(p.is_dark).modal_bg,
            );
        }
        menu.set_max_height(Some(max_h));

        match kind {
            PopupKind::ExternalRepoAdd => {
                menu.block();
                menu.push(
                    h_flex()
                        .h(px(EXTERNAL_REPO_HEADER_H))
                        .px(px(menu_metrics::ROW_PAD_X))
                        .items_center()
                        .child(
                            div()
                                .text_size(px(menu_metrics::FONT))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text)
                                .child(crate::i18n::t("接入外部图库")),
                        ),
                    EXTERNAL_REPO_HEADER_H,
                );
                let mut current_group = None;
                for entry in external_repo_add_entries(crate::platform::apple_photos::supported()) {
                    if current_group != Some(entry.group) {
                        if current_group.is_some() {
                            menu.block();
                        }
                        current_group = Some(entry.group);
                    }
                    let ExternalRepoAddEntry { key, kind, title, .. } = entry;
                    let hover = self.hover_value(key);
                    let tint = crate::ui::quiet_gallery_view::external_repo_color(kind, None, key);
                    let icon = crate::ui::quiet_gallery_view::external_repo_icon(
                        kind,
                        menu_metrics::ICON,
                        if matches!(kind, ExternalRepoKind::Quiet) {
                            p.text_secondary
                        } else {
                            tint
                        },
                        0.0,
                        p.is_dark,
                    );
                    let mut row = h_flex()
                        .id(key)
                        .relative()
                        .h(px(EXTERNAL_REPO_ROW_H))
                        .px(px(menu_metrics::ROW_PAD_X))
                        .gap(px(8.))
                        .rounded(px(menu_metrics::ROW_RADIUS))
                        .bg(alpha_mul(p.hover, hover))
                        .items_center()
                        .cursor_pointer()
                        .child(
                            div()
                                .flex_shrink_0()
                                .w(px(22.))
                                .h(px(22.))
                                .rounded(px(6.))
                                .bg(p.subtle)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(menu_metrics::FONT))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text)
                                .child(title),
                        );
                    #[cfg(feature = "devtools")]
                    {
                        row = row.child(crate::devtools::named_rect_probe(&format!(
                            "ext_add:{}",
                            kind.as_str()
                        )));
                    }
                    let row = row
                        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                            this.set_hover_target(key, if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.close_popup();
                            match kind {
                                ExternalRepoKind::Quiet => this.open_quiet_repo_picker(window, cx),
                                ExternalRepoKind::Obsidian => this.open_obsidian_picker(window, cx),
                                ExternalRepoKind::Folder => this.open_external_mount_dialog(
                                    fullfold_core::external_presets::FolderPreset::Any,
                                    window,
                                    cx,
                                ),
                                ExternalRepoKind::Logseq => this.open_external_mount_dialog(
                                    fullfold_core::external_presets::FolderPreset::Logseq,
                                    window,
                                    cx,
                                ),
                                ExternalRepoKind::SiYuan => this.open_external_mount_dialog(
                                    fullfold_core::external_presets::FolderPreset::SiYuan,
                                    window,
                                    cx,
                                ),
                                ExternalRepoKind::Screenshots => this.open_external_mount_dialog(
                                    fullfold_core::external_presets::FolderPreset::Screenshots,
                                    window,
                                    cx,
                                ),
                                ExternalRepoKind::Telegram => this.open_external_mount_dialog(
                                    fullfold_core::external_presets::FolderPreset::Telegram,
                                    window,
                                    cx,
                                ),
                                ExternalRepoKind::Eagle => this.pick_eagle_library_and_mount(cx),
                                ExternalRepoKind::ApplePhotos => this.mount_apple_photos_repo(window, cx),
                            }
                            cx.notify();
                        }));
                    menu.push(row, EXTERNAL_REPO_ROW_H);
                }
            }
            PopupKind::Filter => {
                self.fill_filter_popup(&mut menu, window, cx, is_gallery);
            }
            PopupKind::ImportMenu => {
                menu.block();
                if let Some(fid) = self.current_folder_id() {
                    let fname = self
                        .collection.folders
                        .iter()
                        .find(|f| f.id == fid)
                        .map(|f| f.name.clone())
                        .unwrap_or_default();
                    if !fname.is_empty() {
                        menu.push(
                            menu_section(crate::i18n::tf("将自动归入「{fname}」", &[("fname", format!("{}", fname))]), &p),
                            menu_metrics::SECTION_H,
                        );
                    }
                }
                {
                    let key = String::from("pop:import:paste");
                    let hover = self.hover_value(&key);
                    let row = menu_item(
                        &key,
                        IconName::ClipboardPaste,
                        crate::i18n::t("从剪贴板粘贴"),
                        None,
                        false,
                        &p,
                        hover,
                        cx,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.close_popup();
                        // 与 Cmd/Ctrl+V、全局捕获同一条入口：视频链接优先秒存。
                        if this.paste_video_link(cx) {
                            cx.notify();
                            return;
                        }
                        let folder = this.current_folder_id();
                        this.import_from_clipboard(folder, cx);
                        cx.notify();
                    }));
                    menu.push(row, menu_metrics::ROW_H);
                }
                let items = [(crate::i18n::t("导入图片文件…"), true), (crate::i18n::t("导入文件夹…"), false)];
                for (label, files) in items {
                    let key = format!("pop:import:{files}");
                    let hover = self.hover_value(&key);
                    let row = menu_item(
                        &key,
                        if files {
                            IconName::FileImage
                        } else {
                            IconName::FolderOpen
                        },
                        label,
                        None,
                        false,
                        &p,
                        hover,
                        cx,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _window, cx| {
                            this.close_popup();
                            let target_folder = this.current_folder_id();
                            cx.spawn(async move |this, cx| {
                                let picked: Vec<std::path::PathBuf> =
                                    crate::pick::images_or_folder(files).await;
                                if !picked.is_empty() {
                                    let _ = this.update(cx, |this, cx| {
                                        this.start_import_into(
                                            vec![crate::api::ImportSource::Paths(picked)],
                                            target_folder,
                                        );
                                        cx.notify();
                                    });
                                }
                            })
                            .detach();
                        },
                    ));
                    menu.push(row, menu_metrics::ROW_H);
                }
                {
                    let key = "pop:import:migrate";
                    let hover = self.hover_value(key);
                    let row = menu_item(
                        key,
                        IconName::FolderInput,
                        crate::i18n::t("导入素材…"),
                        None,
                        false,
                        &p,
                        hover,
                        cx,
                    )
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("pop:import:migrate", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.close_popup();
                        this.open_migration_modal(
                            crate::state::migration::MigrationMode::Import,
                            window,
                            cx,
                        );
                    }));
                    menu.push(row, menu_metrics::ROW_H);
                }
            }
            PopupKind::ReaderMore => self.fill_reader_more_menu(&mut menu, window, cx),
        }
        // 窗口根层定位：按触发按钮的全局 X 坐标锚定并夹紧到窗口可见区内，永不被窄中栏裁切
        let sb = if self.space == AppSpace::Clips && self.clip_focus_mode {
            0.0
        } else {
            self.chrome.sidebar_spring.value.max(0.0)
        };
        let insp = self.chrome.inspector_spring.value.max(0.0);
        let desired_x = if self.navigation.popup_anchor_left {
            12.0
        } else if is_reader_menu {
            // 锚定「···」按钮真实右缘；不再写死扣窗口控制区（信息栏展开时
            // 窗口控制区已由 inspector 宽度让出，重复扣减会把菜单推向左漂）。
            let anchor_right = self
                .navigation
                .tile_rects
                .get_visible("rp:more", self.viewport_w, self.viewport_h)
                .map(|r| r.right());
            let pane_right = (self.viewport_w - insp).max(0.0);
            reader_more_menu_x(
                anchor_right,
                pane_right,
                self.navigation.reader_more_right_inset,
                panel_w,
                self.viewport_w,
            )
        } else if is_gallery {
            self.viewport_w - insp - panel_w - 16.0
        } else {
            sb + self.collection.content_w - panel_w - 10.0
        };
        let max_x = (self.viewport_w - panel_w - 10.0).max(10.0);
        let x = if let Some((ax, ay)) = self
            .navigation
            .popup_anchor
            .filter(|_| matches!(kind, PopupKind::ExternalRepoAdd))
        {
            // 外部仓库 `+` 菜单紧贴按钮右下角向右下展开，并与右键菜单同向。
            let (px_x, px_y) = external_popup_position(
                ax,
                ay,
                menu.est_height(),
                self.viewport_w,
                self.viewport_h,
                panel_w,
            );
            top_y = px_y;
            px_x
        } else {
            desired_x.clamp(10.0, max_x)
        };

        if matches!(kind, PopupKind::ExternalRepoAdd) {
            // 菜单实际 top_y 可能在矮窗中被上收；按最终位置重算限高，避免底部越出窗口。
            menu.set_max_height(Some(popup_max_height(self.viewport_h, top_y)));
        }
        let card = menu.render(&p);

        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                    // root_popup 是 root 的兄弟节点：HEX 输入框聚焦后 Esc 不会
                    // 经过根 handle_key，这里必须自己接住并关闭浮层。
                    if ev.keystroke.key.as_str() != "escape" {
                        return;
                    }
                    cx.stop_propagation();
                    this.close_popup();
                    if !this.navigation.filter_picker.hex_focused && !this.quiet_gallery_active() {
                        this.navigation.filter_picker.restore_grid_focus = true;
                    }
                    cx.notify();
                }))
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        let hex_focused = this.navigation.filter_picker.hex_focused;
                        this.close_popup();
                        if !hex_focused && !this.quiet_gallery_active() {
                            this.navigation.filter_picker.restore_grid_focus = true;
                        }
                        cx.notify();
                    }),
                )
                .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                    this.filter_picker_drag_move(ev, window, cx);
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        this.filter_picker_end_drag(window, cx);
                    }),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(x))
                        .top(px(top_y))
                        .mt(px(frame.translate_y))
                        .opacity(frame.alpha)
                        .child(card)
                        .when(matches!(kind, PopupKind::Filter), |el| {
                            #[cfg(feature = "devtools")]
                            {
                                if let Some(probe) = crate::ui::video::dev_probe("filter_popup") {
                                    return el.child(probe);
                                }
                            }
                            el
                        }),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::reader_more_menu_x;
    use crate::overlay_pos::pane_width;
    use crate::ui::reader_pane::header_layout::{plan_reader_header, ReaderHeaderInput};
    use crate::ui::metrics::menu as menu_metrics;

    fn more_inset(pane_w: f32, controls_avoid: f32) -> f32 {
        let tools = ["rp:find", "rp:typo", "rp:translate", "rp:annotations", "rp:archive", "rp:more", "rp:inspector"];
        let plan = plan_reader_header(&ReaderHeaderInput {
            pane_w,
            focus_mac: false,
            controls_avoid,
            tools: &tools,
            annotations_label: "标注 (3)",
            clean_label: "纯净阅读",
            snapshot_label: "网页快照",
            translate_label: None,
            show_view_toggle: true,
            has_update_badge: false,
        });
        plan.tooltip_offset(&tools, "rp:more", controls_avoid)
    }

    #[::core::prelude::v1::test]
    fn reader_more_menu_stays_anchored_when_inspector_opens_and_closes() {
        let vw = 1280.0;
        let panel_w = menu_metrics::WIDTH;
        let sidebar = 240.0;
        let feed = 320.0;
        let controls = crate::WINDOW_CONTROLS_W;

        // 信息栏收起：窗口控制区由 controls_avoid 让出，菜单右缘对齐「···」按钮右缘。
        let pane_closed = pane_width(vw, sidebar, feed, 0.0);
        let inset_closed = more_inset(pane_closed, controls);
        let x_closed = reader_more_menu_x(None, vw, inset_closed, panel_w, vw);
        let btn_right_closed = vw - inset_closed;
        assert!((x_closed + panel_w - btn_right_closed).abs() < 0.01);

        // 信息栏展开 300px：阅读面板与按钮整体左移，controls_avoid 已归零。
        let insp = 300.0;
        let pane_open = pane_width(vw, sidebar, feed, insp);
        let inset_open = more_inset(pane_open, 0.0);
        let x_open = reader_more_menu_x(None, vw - insp, inset_open, panel_w, vw);
        let btn_right_open = vw - insp - inset_open;
        assert!((x_open + panel_w - btn_right_open).abs() < 0.01);
        // 关键回归：展开信息栏后不能再额外扣一遍窗口控制区宽度（旧实现左漂 ~100px）。
        let buggy_x = vw - insp - panel_w - (14.0 + controls);
        assert!(x_open > buggy_x + 60.0, "x_open={x_open}, buggy={buggy_x}");
        assert!(x_open >= 10.0 && x_open + panel_w <= vw - 10.0 + 0.01);

        // 侧栏收起：阅读区变宽导致顶栏档位重新计算，同源 inset 仍与按钮右缘对齐；
        // 窄窗与宽窗都夹紧在安全区内。
        let pane_sidebar_collapsed = pane_width(vw, 0.0, feed, 0.0);
        let inset_sidebar_collapsed = more_inset(pane_sidebar_collapsed, controls);
        let x_sidebar_collapsed = reader_more_menu_x(
            None,
            vw,
            inset_sidebar_collapsed,
            panel_w,
            vw,
        );
        assert!(
            (x_sidebar_collapsed + panel_w - (vw - inset_sidebar_collapsed)).abs() < 0.01
        );

        // 有真实按钮矩形时始终以矩形为准（含侧栏展开/收起与任意档位）。
        let anchor = Some(btn_right_open);
        assert_eq!(
            reader_more_menu_x(anchor, vw - insp, inset_open, panel_w, vw),
            x_open
        );
        let x_narrow = reader_more_menu_x(Some(120.0), 120.0, inset_closed, panel_w, 520.0);
        assert_eq!(x_narrow, 10.0);
        let x_wide = reader_more_menu_x(Some(1280.0), vw, inset_closed, panel_w, vw);
        assert_eq!(x_wide, vw - panel_w - 10.0);
        assert!(x_wide + panel_w <= vw - 10.0 + 0.01);
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/ui_external_repo_menu_tests.rs"]
mod external_repo_menu_tests;
