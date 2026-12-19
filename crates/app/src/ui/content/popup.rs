//! Content popup.

use super::*;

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
            PopupKind::ExternalRepoAdd => 264.0,
            PopupKind::Filter => super::filter_popup::FILTER_PANEL_W,
            PopupKind::ReaderMore => menu_metrics::WIDTH,
        };
        let is_reader_menu = matches!(kind, PopupKind::ReaderMore);
        let mut top_y = if is_reader_menu { 54.0 } else { 48.0 };
        // 只有预估内容超过可用高度才限高滚动；短弹层保持自然高度，绝不留白。
        // 上限给足（720），让图库筛选这类中长弹层在常见窗口高度下完整展开；
        // 真正超高时由 MenuPanel 在保留圆角外壳的前提下滚动内容。
        let max_h = (self.viewport_h - top_y - metrics::SPACE_16)
            .min(720.0)
            .max(80.0);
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
                    v_flex()
                        .px(px(menu_metrics::ROW_PAD_X))
                        .pt(px(2.))
                        .pb(px(4.))
                        .gap(px(1.))
                        .child(
                            div()
                                .text_size(px(menu_metrics::FONT))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text)
                                .child(crate::i18n::t("接入外部图库")),
                        )
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(p.text_tertiary)
                                .child(crate::i18n::t("只读，不动原文件")),
                        ),
                    34.0,
                );
                use fullfold_core::config::settings::ExternalRepoKind;
                let mut options = vec![
                    (
                        "ext:add:quiet",
                        ExternalRepoKind::Quiet,
                        crate::i18n::t("Quiet 仓库"),
                        crate::i18n::t("自动发现或选择本机 Quiet 笔记库"),
                    ),
                    (
                        "ext:add:obsidian",
                        ExternalRepoKind::Obsidian,
                        crate::i18n::t("Obsidian 仓库"),
                        crate::i18n::t("自动定位库内默认素材/附件目录"),
                    ),
                ];
                if crate::platform::apple_photos::supported() {
                    options.push((
                        "ext:add:apple",
                        ExternalRepoKind::ApplePhotos,
                        crate::i18n::t("iCloud 照片"),
                        crate::i18n::t("只读浏览系统照片库，不修改原相册"),
                    ));
                }
                options.push((
                    "ext:add:eagle",
                    ExternalRepoKind::Eagle,
                    crate::i18n::t("Eagle 图库"),
                    crate::i18n::t("选择已有 .library，离线只读浏览原素材与标签"),
                ));
                options.push((
                    "ext:add:folder",
                    ExternalRepoKind::Folder,
                    crate::i18n::t("本机文件夹"),
                    crate::i18n::t("任选电脑目录直接浏览里面的图片"),
                ));
                for (key, kind, title, subtitle) in options {
                    let hover = self.hover_value(key);
                    let tint =
                        crate::ui::quiet_gallery_view::external_repo_color(kind, None, key);
                    let icon = crate::ui::quiet_gallery_view::external_repo_icon(
                        kind,
                        menu_metrics::ICON + 1.0,
                        if matches!(kind, ExternalRepoKind::Quiet) {
                            p.text_secondary
                        } else {
                            tint
                        },
                        0.0,
                        p.is_dark,
                    );
                    let row = h_flex()
                        .id(key)
                        .h(px(46.))
                        .px(px(menu_metrics::ROW_PAD_X))
                        .gap(px(9.))
                        .rounded(px(menu_metrics::ROW_RADIUS))
                        .bg(alpha_mul(p.hover, hover))
                        .items_center()
                        .cursor_pointer()
                        .child(
                            div()
                                .flex_shrink_0()
                                .w(px(28.))
                                .h(px(28.))
                                .rounded(px(7.))
                                .bg(p.subtle)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon),
                        )
                        .child(
                            v_flex()
                                .min_w(px(0.))
                                .gap(px(1.))
                                .child(
                                    div()
                                        .text_size(px(menu_metrics::FONT))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(p.text)
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(p.text_tertiary)
                                        .child(subtitle),
                                ),
                        )
                        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                            this.set_hover_target(key, if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.close_popup();
                            match kind {
                                ExternalRepoKind::Quiet => this.open_quiet_repo_picker(cx),
                                ExternalRepoKind::Obsidian => this.open_obsidian_picker(cx),
                                ExternalRepoKind::Folder => this.pick_local_folder_and_mount(cx),
                                ExternalRepoKind::Eagle => this.pick_eagle_library_and_mount(cx),
                                ExternalRepoKind::ApplePhotos => {
                                    this.mount_apple_photos_repo(window, cx);
                                }
                            }
                            cx.notify();
                        }));
                    menu.push(row, 46.0);
                }
                menu.push(
                    div()
                        .px(px(menu_metrics::ROW_PAD_X))
                        .pt(px(2.))
                        .text_size(px(10.5))
                        .text_color(p.text_tertiary)
                        .child(crate::i18n::t("挂载后只读浏览，绝不写入或删除源文件")),
                    22.0,
                );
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
            // 与「···」按钮右缘对齐。
            let controls = crate::platform::caps::topbar_right_inset(14.0);
            self.viewport_w - insp - panel_w - controls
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
                    cx.notify();
                }))
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.close_popup();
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
                        .child(card),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::external_popup_position;

    #[::core::prelude::v1::test]
    fn external_repo_popup_expands_right_down_from_plus_button() {
        // 图像页「外部仓库 +」：从按钮右下角往右下方展开，不再向左压住侧栏列表。
        let (x, y) = external_popup_position(200.0, 120.0, 260.0, 1200.0, 800.0, 264.0);
        assert!(x >= 200.0, "弹出块左缘必须 >= 触发点 x（向右展开），实际 {x}");
        assert_eq!(x, 204.0);
        assert!(y > 120.0, "弹出块顶部必须位于触发点下方（向下展开），实际 {y}");
        assert_eq!(y, 126.0);
        // 常规窗口右侧余量充足时不被夹紧。
        assert!(x + 264.0 <= 1200.0);
    }

    #[::core::prelude::v1::test]
    fn external_repo_popup_clamps_inside_narrow_or_short_window() {
        // 窄窗：右侧不足时回夹到窗口内，不越右界。
        let (vw, panel_w) = (520.0, 264.0);
        let (x, _) = external_popup_position(480.0, 100.0, 260.0, vw, 800.0, panel_w);
        assert_eq!(x, vw - panel_w - 10.0);
        assert!(x + panel_w <= vw - 10.0 + 0.01);
        assert!(x >= 10.0);
        // 矮窗：底部不足时上收夹紧，不越底界。
        let (vh, est_h) = (300.0, 260.0);
        let (_, y) = external_popup_position(200.0, 280.0, est_h, 1200.0, vh, 264.0);
        assert_eq!(y, vh - est_h - 10.0);
        assert!(y + est_h <= vh - 10.0 + 0.01);
        assert!(y >= 10.0);
        // 极窄/极矮窗口：安全下限仍为 10，绝不出现非法夹紧。
        let (x, y) = external_popup_position(0.0, 0.0, 999.0, 100.0, 100.0, 264.0);
        assert_eq!((x, y), (10.0, 10.0));
    }
}
