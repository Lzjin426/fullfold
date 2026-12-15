//! Quiet export targets.

use super::fields::*;
use super::*;

impl AppView {
    /// Quiet 库下拉菜单：与 Obsidian 仓库菜单同源的紧凑内联面板。
    pub(super) fn render_quiet_library_menu(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(q) = self.quiet_integration.quiet_dialog.as_ref() else {
            return div().into_any_element();
        };
        let p = self.palette;
        let libraries = q.libraries.clone();
        let selected_key = q.selected_lib_path.clone();
        let exporting = q.exporting;

        let mut menu = menu_panel(&p);
        for (ix, lib) in libraries.iter().enumerate() {
            let name = lib.name.clone();
            let lib_key = library_key(lib).to_string();
            let suffix = short_library_suffix(&libraries, lib);
            let available = lib.available;
            let active = lib_key == selected_key;
            let key = format!("qd:lib-menu:{ix}");
            let hover = self.hover_value(&key);
            let mut row = menu_row(&p, &key, active, hover)
                .text_size(px(12.5))
                .font_weight(if active {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if available { p.text } else { p.text_tertiary })
                .child(icon_el(
                    IconName::Folder,
                    13.,
                    if active {
                        p.accent
                    } else if available {
                        p.text_secondary
                    } else {
                        p.text_tertiary
                    },
                ))
                .child(
                    h_flex()
                        .flex_1()
                        .min_w(px(0.))
                        .gap(px(6.))
                        .items_baseline()
                        .child(div().flex_shrink_0().child(name.clone()))
                        .when_some(suffix, |d, tail| {
                            d.child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_size(px(10.5))
                                    .text_color(p.text_tertiary)
                                    .child(tail),
                            )
                        }),
                )
                .when(lib.is_default, |d| {
                    d.child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(10.5))
                            .text_color(p.text_tertiary)
                            .child(crate::i18n::t("默认")),
                    )
                })
                .when(!available, |d| {
                    d.child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(10.5))
                            .text_color(p.text_tertiary)
                            .child(crate::i18n::t("目录不可用")),
                    )
                })
                .when(active, |d| d.child(icon_el(IconName::Check, 12., p.accent)));

            if available && !exporting {
                let key2 = key.clone();
                row = row
                    .cursor_pointer()
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(&key2, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.select_quiet_library(lib_key.clone(), cx);
                    }));
            }
            menu = menu.child(row);
        }
        menu.into_any_element()
    }

    // ---------- 目标库与文件夹卡 ----------

    pub(super) fn render_quiet_target_card(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let q = self.quiet_integration.quiet_dialog.as_ref()?;
        let p = self.palette;
        let amber = hsla(38. / 360., 0.85, 0.50, 1.);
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
        let picker_open = q.folder_picker_open;

        // ---- CLI 缺失：按平台给准确引导 + 一键重测 / 去设置 ----
        if !has_cli && !loading_libs {
            let retry_h = self.hover_value("qd:retry");
            let open_h = self.hover_value("qd:open-settings");
            return Some(
                target_card(&p)
                    .child(
                        h_flex()
                            .gap(px(8.))
                            .items_start()
                            .child(icon_el(IconName::CircleAlert, 15., amber))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .gap(px(5.))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(p.text)
                                            .child(crate::i18n::t("未找到 Quiet 连接组件")),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .line_height(relative(1.5))
                                            .text_color(p.text_tertiary)
                                            .child(cli_missing_help()),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .justify_end()
                            .gap(px(8.))
                            .child({
                                let pick_h = self.hover_value("qd:pick-bin");
                                quiet_button(&p, "qd:pick-bin", crate::i18n::t("手动选择 quiet 程序"), false, pick_h)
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
                                                }
                                                this.bg.send(Job::QuietLoadLibraries);
                                                cx.notify();
                                            });
                                        })
                                        .detach();
                                    }))
                            })
                            .child(
                                quiet_button(&p, "qd:retry", crate::i18n::t("重新检测"), false, retry_h)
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
                                        }
                                        this.bg.send(Job::QuietLoadLibraries);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                quiet_button(&p, "qd:open-settings", crate::i18n::t("前往设置 → 连接"), true, open_h)
                                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                        this.set_hover_target(
                                            "qd:open-settings",
                                            if *h { 1. } else { 0. },
                                        );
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

        let mut card = target_card(&p);

        // ---- 第 1 行：目标仓库（Quiet 库下拉，与 Obsidian 仓库行同构） ----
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
        let mut lib_select = target_select_box(&p, "qd:lib-select", can_open_lib, lib_hover)
            .child(quiet_icon_el(
                13.,
                if selected_meta.is_some() && !loading_libs {
                    p.accent
                } else {
                    p.text_tertiary
                },
            ))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if selected_available && !loading_libs {
                        p.text
                    } else {
                        p.text_tertiary
                    })
                    .child(lib_label),
            )
            .when(!loading_libs && selected_default, |d| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(11.))
                        .text_color(p.text_tertiary)
                        .child(crate::i18n::t("默认库")),
                )
            })
            .when(!loading_libs && !selected_available, |d| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(11.))
                        .text_color(p.text_tertiary)
                        .child(crate::i18n::t("目录不可用")),
                )
            })
            .child(icon_el(IconName::ChevronDown, 12., p.text_tertiary))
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
            lib_select = lib_select.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.quiet_lib_select.clone(),
            ));
        }
        card = card.child(field_row(&p, crate::i18n::t("目标仓库"), lib_select));

        if lib_menu_open && !exporting {
            card = card.child(self.render_quiet_library_menu(cx));
        }

        if loading_libs {
            card = card.child(
                h_flex()
                    .gap(px(6.))
                    .items_center()
                    .child(icon_el(IconName::LoaderCircle, 13., p.text_tertiary))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(p.text_tertiary)
                            .child(crate::i18n::t("正在连接 Quiet…")),
                    ),
            );
        }

        // ---- 第 2 行：存放目录（下拉展开完整搜索 / 新建 / 目录树） ----
        let folder_hover = self.hover_value("qd:folder-select");
        let can_pick_folder = selected_meta.is_some() && !loading_libs && !exporting;
        let root_selected =
            selected_folder.trim().is_empty() || selected_folder == selected_lib;
        let folder_text = if root_selected {
            crate::i18n::t("库根目录").to_string()
        } else {
            relative_folder(&selected_lib, &selected_folder).to_string()
        };
        let folder_select = target_select_box(&p, "qd:folder-select", can_pick_folder, folder_hover)
            .child(icon_el(IconName::Folder, 13., p.text_secondary))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if can_pick_folder { p.text } else { p.text_tertiary })
                    .child(folder_text),
            )
            .child(icon_el(IconName::ChevronDown, 12., p.text_tertiary))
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
                    }
                    cx.notify();
                }))
            });
        card = card.child(field_row(&p, crate::i18n::t("存放目录"), folder_select));

        // ---- 展开的存放目录选择 / 搜索 / 新建（与 Obsidian 同源） ----
        if picker_open && can_pick_folder {
            let mut panel = picker_panel(&p);

            let clear_hover = self.hover_value("qd:search-clear");
            let new_hover = self.hover_value("qd:new-folder");
            let mut search_row = picker_search_row(&p, &search_input);
            #[cfg(feature = "devtools")]
            {
                search_row = search_row.child(crate::devtools::rect_probe(
                    self.devtools_hub.rects.quiet_search.clone(),
                ));
            }
            if !search_kw.is_empty() && !exporting {
                let empty = search_row;
                search_row = empty.child(
                    search_clear_button(&p, "qd:search-clear", clear_hover)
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
            let can_new = !exporting && new_folder_inp.is_none();
            let mut new_btn = new_folder_button(&p, "qd:new-folder", new_hover, can_new);
            #[cfg(feature = "devtools")]
            {
                new_btn = new_btn.child(crate::devtools::rect_probe(
                    self.devtools_hub.rects.quiet_new_folder.clone(),
                ));
            }
            new_btn = new_btn.on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("qd:new-folder", if *h { 1. } else { 0. });
                cx.notify();
            }));
            if can_new {
                new_btn = new_btn.on_click(cx.listener(
                    |this, _: &ClickEvent, window, cx| {
                        this.start_quiet_new_folder_input(window, cx);
                    },
                ));
            }
            panel = panel.child(
                h_flex()
                    .gap(px(6.))
                    .items_center()
                    .child(search_row)
                    .child(new_btn),
            );

            if let Some(nf_inp) = new_folder_inp {
                let parent_ctx = if root_selected {
                    crate::i18n::t("在库根目录新建子文件夹").to_string()
                } else {
                    crate::i18n::tf("在「{}」下新建子文件夹", &[("0", format!("{}", relative_folder(&selected_lib, &selected_folder)))])
                };
                let confirm_h = self.hover_value("qd:nf-confirm");
                let cancel_h = self.hover_value("qd:nf-cancel");
                let confirm_label = if creating { crate::i18n::t("创建中…") } else { crate::i18n::t("确认") };
                let confirm = text_button(&p, "qd:nf-confirm", TextButtonKind::Secondary, confirm_h)
                    .h(px(28.))
                    .px(px(10.))
                    .when(!creating && !exporting, |d| d.cursor_pointer())
                    .when(creating || exporting, |d| {
                        d.bg(p.hover).border_color(p.border).text_color(p.text_tertiary)
                    })
                    .child(confirm_label)
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("qd:nf-confirm", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.submit_quiet_new_folder(cx);
                    }));
                let cancel = text_button(&p, "qd:nf-cancel", TextButtonKind::Secondary, cancel_h)
                    .h(px(28.))
                    .px(px(10.))
                    .cursor_pointer()
                    .child(crate::i18n::t("取消"))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("qd:nf-cancel", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if this
                            .quiet_integration
                            .quiet_dialog
                            .as_ref()
                            .is_some_and(|q| q.exporting)
                        {
                            return;
                        }
                        this.cancel_quiet_new_folder();
                        cx.notify();
                    }));
                panel = panel.child(
                    new_folder_form(&p, parent_ctx).child(
                        h_flex()
                            .gap(px(6.))
                            .items_center()
                            .child(div().flex_1().min_w(px(0.)).child(Input::new(&nf_inp).small()))
                            .child(confirm)
                            .child(cancel),
                    ),
                );
            }

            if loading_folders {
                panel = panel.child(picker_loading(
                    &p,
                    crate::i18n::t("正在读取 Quiet 文件夹…"),
                ));
            } else {
                let indices = filtered_folder_indices(&folders, &selected_lib, &search_kw);
                let root_visible = root_matches(&selected_lib, &search_kw);
                let row_count = indices.len() + usize::from(root_visible);
                if row_count == 0 {
                    let empty_clear_h = self.hover_value("qd:empty-clear");
                    panel = panel.child(
                        v_flex()
                            .w_full()
                            .h(px(56.))
                            .items_center()
                            .justify_center()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(p.text_tertiary)
                                    .child(crate::i18n::t("未找到匹配的文件夹")),
                            )
                            .child(
                                quiet_button(&p, "qd:empty-clear", crate::i18n::t("清空筛选"), false, empty_clear_h)
                                    .h(px(24.))
                                    .px(px(9.))
                                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                        this.set_hover_target("qd:empty-clear", if *h { 1. } else { 0. });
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
                            ),
                    );
                } else {
                    let mut list = v_flex()
                        .id("qd:folder-list")
                        .w_full()
                        .max_h(px(168.))
                        .gap(px(1.))
                        .overflow_y_scrollbar();
                    if root_visible {
                        let active = root_selected;
                        let h = self.hover_value("qd:fld:root");
                        let lib = selected_lib.clone();
                        list = list.child(
                            picker_row(
                                &p,
                                "qd:fld:root",
                                crate::i18n::t("库根目录"),
                                8.0,
                                active,
                                h,
                                true,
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
                    for ix in indices {
                        let f = &folders[ix];
                        let fpath = f.path.clone();
                        let active = selected_folder == fpath;
                        let indent = if search_kw.is_empty() {
                            8.0 + (f.depth.min(6) as f32) * 14.0
                        } else {
                            8.0
                        };
                        let display = if search_kw.is_empty() {
                            f.title.clone()
                        } else {
                            relative_folder(&selected_lib, &f.path).to_string()
                        };
                        let key = format!("qd:fld:{fpath}");
                        let h = self.hover_value(&key);
                        let key2 = key.clone();
                        let fpath2 = fpath.clone();
                        list = list.child(
                            picker_row(&p, &key, &display, indent, active, h, false, exporting)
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
                    #[allow(unused_mut)]
                    let mut list_box = div().relative().w_full().child(list);
                    #[cfg(feature = "devtools")]
                    {
                        list_box = list_box.child(crate::devtools::rect_probe(
                            self.devtools_hub.rects.quiet_folder_list.clone(),
                        ));
                    }
                    panel = panel.child(list_box);
                }
            }
            card = card.child(panel);
        }

        // ---- 目标提示（与 Obsidian 附件目录提示同高同款） ----
        let target = if selected_lib.is_empty() {
            crate::i18n::t("选择 Quiet 库").to_string()
        } else if root_selected {
            crate::i18n::tf("{lib}（库根目录）", &[("lib", format!("{}", selected_lib))])
        } else {
            format!(
                "{} / {}",
                selected_lib,
                relative_folder(&selected_lib, &selected_folder)
            )
        };
        card = card.child(card_hint(
            &p,
            crate::i18n::tf("将导入到 {target}", &[("target", target)]),
        ));

        Some(card)
    }
}
