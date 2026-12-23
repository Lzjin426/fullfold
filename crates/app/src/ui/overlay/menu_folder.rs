//! Folder context menu and folder color palette (shared by right-click and icon popover).

use super::*;
use crate::ContextMenu;

impl AppView {
    /// 文件夹右键菜单（V9 文件夹稿）：顶部色板 → 更改图标 / 重命名 / 新建文件夹 / 移至根目录 → 危险删除。
    pub(super) fn build_folder_context_menu(
        &mut self,
        panel: &mut MenuPanel,
        id: crate::api::FolderId,
        name: String,
        cx: &mut Context<Self>,
    ) {
        let p = self.palette;
        let is_child = self
            .collection
            .folders
            .iter()
            .find(|f| f.id == id)
            .and_then(|f| f.parent.as_ref())
            .is_some();

        for block in folder_menu_plan(is_child) {
            panel.block();
            for entry in block {
                match entry {
                    MenuEntry::CopyAi => {
                        let id_copy = id.clone();
                        let name_copy = name.clone();
                        let key = "ctx:f:copy-ai";
                        let shortcut = crate::ui::shortcuts::command_combo_label("item.copy_ai");
                        let item = menu_item(
                            key,
                            IconName::Sparkles,
                            crate::i18n::t("复制给 Agent"),
                            Some(shortcut.as_str()),
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.close_context_menu();
                            this.copy_ai_folder(&id_copy, &name_copy, cx);
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::ChangeIcon => {
                        let id_icon = id.clone();
                        let key = "ctx:f:icon";
                        let item = menu_item(
                            key,
                            IconName::Palette,
                            crate::i18n::t("更改图标…"),
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, window, cx| {
                                this.close_context_menu();
                                this.open_icon_picker(
                                    crate::state::icon_picker::IconPickerTarget::Folder(
                                        id_icon.clone(),
                                    ),
                                    window,
                                    cx,
                                );
                            },
                        ));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::RenameFolder => {
                        let id_ren = id.clone();
                        let name_ren = name.clone();
                        let key = "ctx:f:ren";
                        let item = menu_item(
                            key,
                            IconName::Pencil,
                            crate::i18n::t("重命名"),
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, window, cx| {
                                this.start_inline_rename_folder(
                                    id_ren.clone(),
                                    name_ren.clone(),
                                    window,
                                    cx,
                                );
                            },
                        ));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::NewSubfolder => {
                        let id_sub = id.clone();
                        let key = "ctx:f:sub";
                        let item = menu_item(
                            key,
                            IconName::FolderPlus,
                            crate::i18n::t("新建文件夹"),
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, window, cx| {
                                this.start_inline_new_folder(Some(id_sub.clone()), window, cx);
                            },
                        ));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::More => {
                        let id_more = id.clone();
                        let name_more = name.clone();
                        let key = "ctx:f:more";
                        let item = menu_item(
                            key,
                            IconName::Ellipsis,
                            crate::i18n::t("更多"),
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            let pos = this
                                .navigation
                                .context_menu
                                .as_ref()
                                .map(|m| point(m.pos.x + px(menu_metrics::WIDTH + 4.0), m.pos.y))
                                .unwrap_or_else(|| point(px(0.), px(0.)));
                            this.open_context_submenu(ContextMenu {
                                kind: ContextMenuKind::FolderMore {
                                    id: id_more.clone(),
                                    name: name_more.clone(),
                                },
                                pos,
                            });
                            if !this.quiet_gallery_active() {
                                this.grid_focus.focus(window, cx);
                            }
                            cx.notify();
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::MoveToRoot => {
                        let id_root = id.clone();
                        let name_root = name.clone();
                        let key = "ctx:f:root";
                        let item = menu_item(
                            key,
                            IconName::FolderInput,
                            crate::i18n::t("移至根目录"),
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.close_context_menu();
                            this.bg.send(Job::MoveFolder {
                                id: id_root.clone(),
                                new_parent: None,
                            });
                            this.show_notice(crate::i18n::tf(
                                "已将「{name_root}」移至根目录",
                                &[("name_root", format!("{}", name_root))],
                            ));
                            cx.notify();
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::FolderColor => {
                        self.push_folder_color_section(&mut *panel, &id, cx);
                    }
                    MenuEntry::DeleteFolder => {
                        let id_del = id.clone();
                        let name_del = name.clone();
                        let key = "ctx:f:del";
                        let item = menu_item(
                            key,
                            IconName::Trash,
                            crate::i18n::t("删除文件夹"),
                            None,
                            true,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.open_confirm_delete_folder_dialog(
                                id_del.clone(),
                                name_del.clone(),
                                cx,
                            );
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    _ => {}
                }
            }
        }
    }

    /// 子文件夹「更多」子菜单：保留「移至根目录」真实能力。
    pub(super) fn build_folder_more_context_menu(
        &mut self,
        panel: &mut MenuPanel,
        id: crate::api::FolderId,
        name: String,
        cx: &mut Context<Self>,
    ) {
        let p = self.palette;
        for block in folder_more_menu_plan() {
            panel.block();
            for entry in block {
                if entry == MenuEntry::MoveToRoot {
                    let key = "ctx:f:root";
                    let item = menu_item(
                        key,
                        IconName::FolderInput,
                        crate::i18n::t("移至根目录"),
                        None,
                        false,
                        &p,
                        self.hover_value(key),
                        cx,
                    )
                    .on_click(cx.listener({
                        let id_root = id.clone();
                        let name_root = name.clone();
                        move |this, _: &ClickEvent, _, cx| {
                            this.close_context_menu();
                            this.bg.send(Job::MoveFolder {
                                id: id_root.clone(),
                                new_parent: None,
                            });
                            this.show_notice(crate::i18n::tf(
                                "已将「{name_root}」移至根目录",
                                &[("name_root", format!("{}", name_root))],
                            ));
                            cx.notify();
                        }
                    }));
                    panel.push(item, menu_metrics::ROW_H);
                }
            }
        }
    }

    /// 设置文件夹图标颜色：先本地立即生效，后台落盘后由文件夹刷新统一校正。
    pub(super) fn apply_folder_color(
        &mut self,
        id: crate::api::FolderId,
        color: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.navigation.context_menu = None;
        let color = color.map(|c| c.to_ascii_uppercase());
        if let Some(folder) = self.collection.folders.iter_mut().find(|f| f.id == id) {
            folder.color = color.clone();
        }
        self.bg.send(Job::SetFolderColor { id, color });
        cx.notify();
    }

    fn apply_palette_color(
        &mut self,
        id: String,
        color: Option<String>,
        quiet: bool,
        cx: &mut Context<Self>,
    ) {
        if quiet {
            self.navigation.context_menu = None;
            if let Some(repo) = self.quiet.repos.iter_mut().find(|r| r.id == id) {
                repo.color = color;
                self.persist_quiet_repos();
            }
            cx.notify();
        } else {
            self.apply_folder_color(id, color, cx);
        }
    }

    /// V9 文件夹色板：8 枚 15px 圆点（命中区 20×22），无标题行与「恢复默认」文字；
    /// 第 8 枚默认石板灰本身就是恢复默认。右键菜单与左键图标色板浮层共用。
    pub(super) fn push_folder_color_section(
        &mut self,
        panel: &mut MenuPanel,
        id: &str,
        cx: &mut Context<Self>,
    ) {
        self.push_color_section(panel, id, false, cx);
    }

    pub(super) fn push_quiet_color_section(
        &mut self,
        panel: &mut MenuPanel,
        id: &str,
        cx: &mut Context<Self>,
    ) {
        self.push_color_section(panel, id, true, cx);
    }

    fn push_color_section(
        &mut self,
        panel: &mut MenuPanel,
        id: &str,
        quiet: bool,
        cx: &mut Context<Self>,
    ) {
        let p = self.palette;
        let current = if quiet {
            self.quiet
                .repos
                .iter()
                .find(|r| r.id == id)
                .and_then(|r| r.color.clone())
        } else {
            self.collection
                .folders
                .iter()
                .find(|f| f.id == id)
                .and_then(|f| f.color.clone())
        };
        let mut swatches = h_flex()
            .flex_shrink_0()
            .w_full()
            .h(px(menu_metrics::SWATCH_ROW_H))
            .px(px(menu_metrics::SWATCH_PAD_X))
            .gap(px(menu_metrics::SWATCH_GAP))
            .items_center()
            .justify_between();
        for hex in FOLDER_COLORS {
            let value = format!("#{hex:06X}");
            let is_default = hex == crate::palette::DEFAULT_FOLDER_COLOR;
            let active = match current.as_deref() {
                Some(c) => c.eq_ignore_ascii_case(value.as_str()),
                None => is_default,
            };
            let tone = hex_to_hsla(&value);
            let value_click = if is_default {
                None
            } else {
                Some(value.clone())
            };
            let id_click = id.to_string();
            let key = format!("ctx:f:color:{value}");
            swatches = swatches.child(
                div()
                    .id(key)
                    .flex_shrink_0()
                    .w(px(menu_metrics::SWATCH_HIT_W))
                    .h(px(menu_metrics::SWATCH_HIT_H))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .when(!quiet, move |d| {
                        d.focusable().tab_index(0).focus_visible(move |st| st.bg(alpha_mul(p.accent_soft, 0.9)))
                    })
                    .rounded_full()
                    .child(
                        div()
                            .w(px(19.))
                            .h(px(19.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .border_1()
                            .border_color(if active { tone } else { alpha_mul(p.text, 0.0) })
                            .hover(|s| s.border_color(p.text))
                            .child(
                                div()
                                    .w(px(menu_metrics::SWATCH_DOT))
                                    .h(px(menu_metrics::SWATCH_DOT))
                                    .rounded_full()
                                    .bg(tone),
                            ),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.apply_palette_color(
                            id_click.clone(),
                            value_click.clone(),
                            quiet,
                            cx,
                        );
                    })),
            );
        }
        panel.push(swatches, menu_metrics::SWATCH_ROW_H);
    }
}
