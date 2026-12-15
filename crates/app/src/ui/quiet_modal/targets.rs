//! Quiet export target form rows, vault/folder popovers and folder-tree picker.

use super::fields::*;
use super::folder_tree::{
    build_folder_tree_rows, folder_row_indent, quiet_folder_tree_items, toggle_folder_node,
};
use super::theme::ExportStyle;
use super::*;

impl AppView {
    pub(super) fn render_quiet_target_card(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let q = self.quiet_integration.quiet_dialog.as_ref()?;
        let p = self.palette;
        let s = ExportStyle::for_palette(p.is_dark);
        let loading_libs = q.loading_libs;
        let loading_folders = q.loading_folders;
        let has_cli = q.cli_bin.is_some();
        let exporting = q.exporting;
        let creating = q.creating_folder;
        let libraries = q.libraries.clone();
        let selected_lib = q.selected_lib.clone();
        let selected_lib_path = q.selected_lib_path.clone();
        let selected_folder = q.selected_folder.clone();
        let folders = q.folders.clone();
        let search_input = q.search_input.clone();
        let search_kw = normalize_query(&q.search_text);
        let new_folder_inp = q.new_folder_input.as_ref().map(|(i, _)| i.clone());
        let lib_menu_open = q.lib_menu_open;
        let folder_picker_open = q.folder_picker_open;
        let folder_toggled = q.folder_toggled.clone();

        // ---- CLI 缺失：指引 + 一键重测 / 去设置 ----
        if !has_cli && !loading_libs {
            let amber = hsla(38. / 360., 0.85, 0.50, 1.);
            let retry_h = self.hover_value("qd:retry");
            let open_h = self.hover_value("qd:open-settings");
            let pick_h = self.hover_value("qd:pick-bin");
            return Some(
                v_flex()
                    .w_full()
                    .flex_shrink_0()
                    .gap(px(10.))
                    .p(px(12.))
                    .rounded(px(11.))
                    .bg(s.surface)
                    .border_1()
                    .border_color(s.border_soft)
                    .child(
                        h_flex()
                            .gap(px(8.))
                            .items_start()
                            .child(icon_el(IconName::CircleAlert, 15., amber))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(s.text)
                                            .child(crate::i18n::t("未找到 Quiet 连接组件")),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .line_height(relative(1.5))
                                            .text_color(s.text3)
                                            .child(cli_missing_help()),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .justify_end()
                            .gap(px(6.))
                            .child(
                                secondary_button(&s, "qd:pick-bin", pick_h, true)
                                    .h(px(28.))
                                    .px(px(10.))
                                    .text_size(px(12.))
                                    .child(crate::i18n::t("手动选择 quiet 程序"))
                                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                        this.set_hover_target("qd:pick-bin", if *h { 1. } else { 0. });
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(|_this, _: &ClickEvent, _, cx| {
                                        cx.spawn(async move |this, cx| {
                                            let Some(path) = crate::pick::quiet_bin().await else {
                                                return;
                                            };
                                            #[cfg(not(target_family = "wasm"))]
                                            let _ = crate::quiet_cli::save_quiet_bin(&path);
                                            let _ = this.update(cx, |this, cx| {
                                                this.quiet_bin_cache = Some(Some(path.clone()));
                                                if let Some(q) = &mut this.quiet_integration.quiet_dialog {
                                                    q.cli_bin = Some(path);
                                                    q.loading_libs = true;
                                                    q.error = None;
                                                    q.libraries.clear();
                                                    q.folders.clear();
                                                    q.folder_toggled.clear();
                                                }
                                                this.bg.send(Job::QuietLoadLibraries);
                                                cx.notify();
                                            });
                                        })
                                        .detach();
                                    })),
                            )
                            .child(
                                secondary_button(&s, "qd:retry", retry_h, true)
                                    .h(px(28.))
                                    .px(px(10.))
                                    .text_size(px(12.))
                                    .child(crate::i18n::t("重新检测"))
                                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                        this.set_hover_target("qd:retry", if *h { 1. } else { 0. });
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        if let Some(q) = &mut this.quiet_integration.quiet_dialog {
                                            q.loading_libs = true;
                                            q.error = None;
                                            q.libraries.clear();
                                            q.folders.clear();
                                            q.folder_toggled.clear();
                                        }
                                        this.bg.send(Job::QuietLoadLibraries);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                primary_button(&s, "qd:open-settings", open_h, true)
                                    .h(px(28.))
                                    .px(px(10.))
                                    .text_size(px(12.))
                                    .child(crate::i18n::t("前往设置 → 连接"))
                                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                        this.set_hover_target("qd:open-settings", if *h { 1. } else { 0. });
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.close_quiet_export_dialog();
                                        this.open_settings(
                                            crate::ui::settings_modal::SettingsTab::Connections,
                                            cx,
                                        );
                                        cx.notify();
                                    })),
                            ),
                    ),
            );
        }

        let mut rows = v_flex().w_full().flex_shrink_0().gap(px(9.));

        // ---- 第 1 行：目标仓库 ----
        let selected_meta = libraries
            .iter()
            .find(|l| !selected_lib_path.is_empty() && library_key(l) == selected_lib_path)
            .or_else(|| libraries.iter().find(|l| l.name == selected_lib));
        let selected_default = selected_meta.map(|l| l.is_default).unwrap_or(false);
        let selected_available = selected_meta.map(|l| l.available).unwrap_or(true);
        let selected_suffix = selected_meta.and_then(|l| short_library_suffix(&libraries, l));
        let lib_hover = self.hover_value("qd:lib-select");
        let lib_label = if loading_libs {
            crate::i18n::t("正在连接 Quiet…").to_string()
        } else if selected_lib.is_empty() {
            crate::i18n::t("选择 Quiet 库").to_string()
        } else if let Some(tail) = selected_suffix {
            format!("{selected_lib} · {tail}")
        } else {
            selected_lib.clone()
        };
        let can_open_lib = !exporting && !loading_libs && !libraries.is_empty();
        let lib_open = lib_menu_open && !exporting;
        let mut lib_trigger = trigger_shell(&s, "qd:lib-select", lib_open, can_open_lib, lib_hover)
            .child(trigger_main(
                &s,
                brand_icon(
                    ExportTarget::Quiet,
                    if selected_meta.is_some() && !loading_libs {
                        s.quiet
                    } else {
                        s.text3
                    },
                ),
                lib_label,
                !(selected_available && !loading_libs),
            ))
            .child(
                trigger_side()
                    .when(!loading_libs && selected_default, |d| {
                        d.child(tag_muted(&s, crate::i18n::t("默认")))
                    })
                    .when(!loading_libs && !selected_available, |d| {
                        d.child(tag_muted(&s, crate::i18n::t("目录不可用")))
                    })
                    .child(trigger_chevron(&s, lib_open)),
            )
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("qd:lib-select", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .when(can_open_lib, |d| {
                d.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    if let Some(qd) = &mut this.quiet_integration.quiet_dialog {
                        if qd.exporting {
                            return;
                        }
                        qd.lib_menu_open = !qd.lib_menu_open;
                        qd.folder_picker_open = false;
                    }
                    cx.notify();
                }))
            });
        #[cfg(feature = "devtools")]
        {
            lib_trigger = lib_trigger.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.quiet_lib_select.clone(),
            ));
        }
        let mut row1 = form_row(&s, crate::i18n::t("目标仓库"), lib_trigger);
        if lib_open && can_open_lib {
            let mut list = popover_list();
            for (ix, lib) in libraries.iter().enumerate() {
                let name = lib.name.clone();
                let lib_key = library_key(lib).to_string();
                let suffix = short_library_suffix(&libraries, lib);
                let display = match suffix {
                    Some(tail) => format!("{name} · {tail}"),
                    None => name,
                };
                let available = lib.available;
                let active = lib_key == selected_lib_path;
                let key = format!("qd:lib-menu:{ix}");
                let hover = self.hover_value(&key);
                let mut row = popover_row(&s, &key, active, hover, !available || exporting)
                    .child(popover_item_left(
                        &s,
                        brand_icon(ExportTarget::Quiet, s.quiet),
                        display,
                        active,
                    ))
                    .when(active, |d| d.child(popover_check(&s)))
                    .when(!active && lib.is_default, |d| {
                        d.child(tag_muted(&s, crate::i18n::t("默认")))
                    })
                    .when(!available, |d| {
                        d.child(tag_muted(&s, crate::i18n::t("目录不可用")))
                    });
                if available && !exporting {
                    let key2 = key.clone();
                    row = row
                        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                            this.set_hover_target(&key2, if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.select_quiet_library(lib_key.clone(), cx);
                        }));
                }
                list = list.child(row);
            }
            row1 = row1.child(deferred(popover_shell(&s).child(list)));
        }
        rows = rows.child(row1);

        // ---- 第 2 行：存放目录 ----
        let folder_hover = self.hover_value("qd:folder-select");
        let can_pick_folder = selected_meta.is_some() && !loading_libs && !exporting;
        let root_selected =
            selected_folder.trim().is_empty() || selected_folder == selected_lib;
        let folder_text = if root_selected {
            crate::i18n::t("库根目录").to_string()
        } else {
            relative_folder(&selected_lib, &selected_folder).to_string()
        };
        let folder_open = folder_picker_open && !exporting;
        let mut folder_trigger = trigger_shell(
            &s,
            "qd:folder-select",
            folder_open && can_pick_folder,
            can_pick_folder,
            folder_hover,
        )
        .child(trigger_main(
            &s,
            icon_el(IconName::Folder, 14., s.text2),
            folder_text,
            !can_pick_folder,
        ))
        .child(trigger_side().child(trigger_chevron(&s, folder_open)))
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("qd:folder-select", if *h { 1. } else { 0. });
            cx.notify();
        }))
        .when(can_pick_folder, |d| {
            d.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if let Some(qd) = &mut this.quiet_integration.quiet_dialog {
                    if qd.exporting {
                        return;
                    }
                    qd.folder_picker_open = !qd.folder_picker_open;
                    qd.lib_menu_open = false;
                    if !qd.folder_picker_open {
                        qd.new_folder_input = None;
                        qd.creating_folder = false;
                    }
                }
                cx.notify();
            }))
        });
        #[cfg(feature = "devtools")]
        {
            folder_trigger = folder_trigger.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.quiet_search.clone(),
            ));
        }
        let mut row2 = form_row(&s, crate::i18n::t("存放目录"), folder_trigger);

        if folder_picker_open && can_pick_folder {
            let mut pop = popover_shell(&s);
            let clear_hover = self.hover_value("qd:search-clear");
            let new_hover = self.hover_value("qd:new-folder");
            let mut search_wrap = pop_search_wrap(&s, &search_input);
            if !search_kw.is_empty() && !exporting {
                search_wrap = search_wrap.child(
                    div()
                        .id("qd:search-clear")
                        .w(px(18.))
                        .h(px(18.))
                        .rounded(px(6.))
                        .bg(alpha_mul(s.hover, clear_hover))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .child(icon_el(IconName::X, 10., s.text3))
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("qd:search-clear", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            if let Some(q) = &mut this.quiet_integration.quiet_dialog {
                                if q.exporting {
                                    return;
                                }
                                q.search_text.clear();
                                let input = q.search_input.clone();
                                input.update(cx, |st, cx| st.set_value("", window, cx));
                            }
                            cx.notify();
                        })),
                );
            }
            let mut new_btn = pop_new_button(&s, "qd:new-folder", new_hover, !exporting)
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("qd:new-folder", if *h { 1. } else { 0. });
                    cx.notify();
                }));
            #[cfg(feature = "devtools")]
            {
                new_btn = new_btn.child(crate::devtools::rect_probe(
                    self.devtools_hub.rects.quiet_new_folder.clone(),
                ));
            }
            if !exporting {
                new_btn = new_btn.on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    let has_input = this
                        .quiet_integration
                        .quiet_dialog
                        .as_ref()
                        .and_then(|q| q.new_folder_input.as_ref())
                        .is_some();
                    if has_input {
                        this.cancel_quiet_new_folder();
                        cx.notify();
                    } else {
                        this.start_quiet_new_folder_input(window, cx);
                    }
                }));
            }
            pop = pop.child(
                h_flex()
                    .w_full()
                    .gap(px(6.))
                    .items_center()
                    .mb(px(6.))
                    .child(search_wrap)
                    .child(new_btn),
            );

            if let Some(nf_inp) = new_folder_inp {
                let create_hover = self.hover_value("qd:nf-confirm");
                let can_create = !creating && !exporting;
                let create_label = if creating {
                    crate::i18n::t("创建中…")
                } else {
                    crate::i18n::t("创建")
                };
                let create = pop_create_button(
                    &s,
                    "qd:nf-confirm",
                    create_label,
                    create_hover,
                    can_create,
                )
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("qd:nf-confirm", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.submit_quiet_new_folder(cx);
                }));
                pop = pop.child(
                    h_flex()
                        .w_full()
                        .gap(px(6.))
                        .items_center()
                        .mb(px(6.))
                        .child(pop_new_input_shell(&s, &nf_inp))
                        .child(create),
                );
            }

            if loading_folders {
                pop = pop.child(pop_loading(
                    &s,
                    crate::i18n::t("正在读取 Quiet 文件夹…"),
                ));
            } else {
                let items = quiet_folder_tree_items(&folders, &selected_lib);
                let tree_rows = build_folder_tree_rows(&items, &search_kw, &folder_toggled);
                let search_active = !search_kw.is_empty();
                let root_visible = root_matches(&selected_lib, &search_kw);
                let row_count = tree_rows.len() + usize::from(root_visible);
                if row_count == 0 {
                    pop = pop.child(pop_empty(&s, crate::i18n::t("没有匹配的文件夹")));
                } else {
                    let mut list = popover_list();
                    if root_visible {
                        let active = root_selected;
                        let h = self.hover_value("qd:fld:root");
                        let lib = selected_lib.clone();
                        list = list.child(
                            folder_row(
                                &s,
                                "qd:fld:root",
                                crate::i18n::t("库根目录"),
                                9.0,
                                active,
                                h,
                                exporting,
                            )
                            .on_hover(cx.listener(|this, hov: &bool, _, cx| {
                                this.set_hover_target("qd:fld:root", if *hov { 1. } else { 0. });
                                cx.notify();
                            }))
                            .when(!exporting, |d| {
                                d.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.pick_quiet_folder(lib.clone(), cx);
                                }))
                            }),
                        );
                    }
                    for row in tree_rows {
                        let fpath = row.key.clone();
                        let active = selected_folder == fpath;
                        let indent = folder_row_indent(row.depth);
                        let key = format!("qd:fld:{fpath}");
                        let h = self.hover_value(&key);
                        let key2 = key.clone();
                        let fpath2 = fpath.clone();
                        let show_chevron = row.has_children && !search_active;
                        let toggle_listener = if show_chevron {
                            let toggle_key = fpath.clone();
                            Some(Box::new(cx.listener(
                                move |this, _: &ClickEvent, _, cx| {
                                    cx.stop_propagation();
                                    if let Some(q) = &mut this.quiet_integration.quiet_dialog {
                                        toggle_folder_node(&mut q.folder_toggled, &toggle_key);
                                    }
                                    cx.notify();
                                },
                            ))
                                as Box<dyn Fn(&ClickEvent, &mut gpui_kit::Window, &mut gpui_kit::App)>)
                        } else {
                            None
                        };
                        let muted = search_active && !row.matched;
                        list = list.child(
                            folder_tree_row(
                                &s,
                                &key,
                                &row.name,
                                indent,
                                active,
                                h,
                                exporting,
                                show_chevron.then_some(row.expanded),
                                toggle_listener,
                                muted,
                            )
                            .on_hover(cx.listener(move |this, hov: &bool, _, cx| {
                                this.set_hover_target(&key2, if *hov { 1. } else { 0. });
                                cx.notify();
                            }))
                            .when(!exporting, |d| {
                                d.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.pick_quiet_folder(fpath2.clone(), cx);
                                }))
                            }),
                        );
                    }
                    let mut list_wrap = div().relative().w_full().child(list);
                    #[cfg(feature = "devtools")]
                    {
                        list_wrap = list_wrap.child(crate::devtools::rect_probe(
                            self.devtools_hub.rects.quiet_folder_list.clone(),
                        ));
                    }
                    pop = pop.child(list_wrap);
                }
            }
            row2 = row2.child(deferred(pop));
        }
        rows = rows.child(row2);

        Some(rows)
    }
}
