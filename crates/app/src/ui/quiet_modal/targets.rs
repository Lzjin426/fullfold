//! Quiet export targets.

use super::*;

impl AppView {
    /// 库下拉菜单：绝对定位覆盖搜索行与列表，选中项用淡蓝底 + 勾选。
    pub(super) fn render_quiet_library_menu(&mut self, cx: &mut Context<Self>) -> Div {
        let Some(q) = self.quiet_integration.quiet_dialog.as_ref() else {
            return div();
        };
        let p = self.palette;
        let libraries = q.libraries.clone();
        let selected_key = q.selected_lib_path.clone();
        let exporting = q.exporting;

        let menu = v_flex()
            .absolute()
            .top(px(LIB_MENU_TOP))
            .left_0()
            .right_0()
            .rounded(px(RADIUS_CONTROL))
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark));
        let mut menu_list = v_flex()
            .p(px(4.))
            .gap(px(2.))
            .max_h(px(220.))
            .overflow_y_scrollbar();

        for (ix, lib) in libraries.iter().enumerate() {
            let name = lib.name.clone();
            let lib_key = library_key(lib).to_string();
            let suffix = short_library_suffix(&libraries, lib);
            let available = lib.available;
            let active = lib_key == selected_key;
            let key = format!("qd:lib-menu:{ix}");
            let hover = self.hover_value(&key);
            let mut row = h_flex()
                .id(key.clone())
                .h(px(30.))
                .px(px(8.))
                .gap(px(6.))
                .rounded(px(RADIUS_CHIP))
                .bg(if active {
                    p.accent_soft
                } else {
                    alpha_mul(p.hover, hover)
                })
                .items_center()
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
                        .child(
                            div()
                                .flex_shrink_0()
                                .child(name.clone()),
                        )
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
            menu_list = menu_list.child(row);
        }
        menu.child(menu_list)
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
        let search_text = q.search_text.clone();
        let search_kw = normalize_query(&q.search_text);
        let new_folder_inp = q.new_folder_input.as_ref().map(|(i, _)| i.clone());
        let lib_menu_open = q.lib_menu_open;

        let card = || {
            v_flex()
                .flex_shrink_0()
                .rounded(px(RADIUS_CARD))
                .bg(p.subtle)
                .border_1()
                .border_color(p.divider)
                .p(px(11.))
                .gap(px(8.))
        };

        // ---- CLI 缺失：按平台给准确引导 + 一键重测 / 去设置 ----
        if !has_cli && !loading_libs {
            let retry_h = self.hover_value("qd:retry");
            let open_h = self.hover_value("qd:open-settings");
            return Some(
                card()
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

        let mut section = v_flex().relative().flex_shrink_0().gap(px(8.));
        section = section.child(
            div()
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.text_tertiary)
                .child(crate::i18n::t("目标位置")),
        );

        // 库选择：一行下拉，按唯一路径键匹配并在同名库时展示简短路径尾段区分。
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
        let select = h_flex()
            .id("qd:lib-select")
            .relative()
            .h(px(32.))
            .w_full()
            .px(px(10.))
            .gap(px(7.))
            .rounded(px(RADIUS_CONTROL))
            .bg(if lib_hover > 0.01 {
                alpha_mul(p.hover, lib_hover)
            } else {
                p.canvas
            })
            .border_1()
            .border_color(p.border)
            .items_center()
            .when(!exporting && !loading_libs && !libraries.is_empty(), |d| {
                d.cursor_pointer()
            })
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
            .when(!exporting && !loading_libs && !libraries.is_empty(), |d| {
                d.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    if let Some(qd) = &mut this.quiet_integration.quiet_dialog {
                        if qd.exporting {
                            return;
                        }
                        qd.lib_menu_open = !qd.lib_menu_open;
                    }
                    cx.notify();
                }))
            });
        #[cfg(feature = "devtools")]
        let select = select.child(crate::devtools::rect_probe(
            self.devtools_hub.rects.quiet_lib_select.clone(),
        ));
        section = section.child(select);

        if loading_libs {
            section = section.child(
                v_flex()
                    .w_full()
                    .h(px(120.))
                    .rounded(px(RADIUS_CARD))
                    .bg(p.canvas)
                    .border_1()
                    .border_color(p.divider)
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .child(icon_el(IconName::LoaderCircle, 15., p.text_tertiary))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(p.text_tertiary)
                            .child(crate::i18n::t("正在连接 Quiet…")),
                    ),
            );
            return Some(section);
        }

        // 搜索 + 新建子文件夹
        let new_hover = self.hover_value("qd:new-folder");
        let clear_hover = self.hover_value("qd:search-clear");
        let mut search_row = h_flex()
            .relative()
            .h(px(32.))
            .px(px(9.))
            .gap(px(6.))
            .rounded(px(RADIUS_CONTROL))
            .bg(p.canvas)
            .border_1()
            .border_color(p.border)
            .items_center()
            .child(icon_el(IconName::Search, 13., p.text_tertiary));
        #[cfg(feature = "devtools")]
        {
            search_row = search_row.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.quiet_search.clone(),
            ));
        }
        if exporting {
            let empty = search_text.trim().is_empty();
            let shown = if empty {
                crate::i18n::t("筛选 Quiet 文件夹（支持关键词）…").to_string()
            } else {
                search_text.clone()
            };
            search_row = search_row.child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .child(
                        div()
                            .min_w(px(0.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(12.5))
                            .text_color(if empty { p.text_tertiary } else { p.text_secondary })
                            .child(shown),
                    ),
            );
        } else {
            search_row = search_row.child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .child(Input::new(&search_input).appearance(false)),
            );
        }
        if !search_kw.is_empty() && !exporting {
            search_row = search_row.child(
                div()
                    .id("qd:search-clear")
                    .w(px(20.))
                    .h(px(20.))
                    .rounded(px(RADIUS_CHIP))
                    .bg(alpha_mul(p.hover, clear_hover))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon_el(IconName::X, 11., p.text_tertiary))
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
        let mut new_btn = div()
            .id("qd:new-folder")
            .relative()
            .flex_shrink_0()
            .h(px(32.))
            .px(px(10.))
            .gap(px(5.))
            .rounded(px(RADIUS_CONTROL))
            .bg(alpha_mul(p.hover, new_hover))
            .flex()
            .items_center()
            .text_size(px(12.))
            .text_color(if exporting {
                p.text_tertiary
            } else {
                p.text_secondary
            })
            .child(icon_el(IconName::FolderPlus, 13., p.text_secondary))
            .child(crate::i18n::t("新建子文件夹"))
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
        if !exporting && new_folder_inp.is_none() {
            new_btn = new_btn.cursor_pointer().on_click(cx.listener(
                |this, _: &ClickEvent, window, cx| {
                    this.start_quiet_new_folder_input(window, cx);
                },
            ));
        }
        section = section.child(
            h_flex()
                .justify_between()
                .items_center()
                .gap(px(8.))
                .child(div().flex_1().min_w(px(0.)).child(search_row))
                .child(new_btn),
        );

        // 内联新建子文件夹：明确父目录上下文 + 确认 / 取消
        if let Some(nf_inp) = new_folder_inp {
            let parent_ctx = if selected_folder.is_empty() || selected_folder == selected_lib {
                crate::i18n::t("在库根目录新建子文件夹").to_string()
            } else {
                crate::i18n::tf("在「{}」下新建子文件夹", &[("0", format!("{}", relative_folder(&selected_lib, &selected_folder)))])
            };
            let confirm_h = self.hover_value("qd:nf-confirm");
            let cancel_h = self.hover_value("qd:nf-cancel");
            let confirm_label = if creating { crate::i18n::t("创建中…") } else { crate::i18n::t("确认") };
            // 内联新建是次级流程：确认/取消保持中性按钮，主操作只留给底部「导出到 Quiet」。
            let mut confirm = quiet_button(&p, "qd:nf-confirm", confirm_label, false, confirm_h);
            if !creating && !exporting {
                confirm = confirm
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("qd:nf-confirm", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.submit_quiet_new_folder(cx);
                    }));
            } else {
                confirm = confirm
                    .bg(p.hover)
                    .border_color(p.border)
                    .text_color(p.text_tertiary);
            }
            section = section.child(
                v_flex()
                    .w_full()
                    .gap(px(8.))
                    .p(px(10.))
                    .rounded(px(RADIUS_CONTROL))
                    .bg(p.canvas)
                    .border_1()
                    .border_color(p.border)
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(p.text_tertiary)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(parent_ctx),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.))
                            .items_center()
                            .child(div().flex_1().min_w(px(0.)).child(Input::new(&nf_inp).small()))
                            .child(confirm.h(px(28.)).px(px(11.)))
                            .child(
                                quiet_button(&p, "qd:nf-cancel", crate::i18n::t("取消"), false, cancel_h)
                                    .h(px(28.))
                                    .px(px(11.))
                                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                        this.set_hover_target(
                                            "qd:nf-cancel",
                                            if *h { 1. } else { 0. },
                                        );
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        if this
                                            .quiet_integration.quiet_dialog
                                            .as_ref()
                                            .is_some_and(|q| q.exporting)
                                        {
                                            return;
                                        }
                                        this.cancel_quiet_new_folder();
                                        cx.notify();
                                    })),
                            ),
                    ),
            );
        }

        // 目录列表（外框 CADR 12 + 4px 内衬 → 行 8px 同心圆角）
        let indices = filtered_folder_indices(&folders, &selected_lib, &search_kw);
        let root_visible = root_matches(&selected_lib, &search_kw);
        let row_count = indices.len() + usize::from(root_visible);

        if loading_folders {
            let loading = v_flex()
                .relative()
                .w_full()
                .h(px(120.))
                .rounded(px(RADIUS_CARD))
                .bg(p.canvas)
                .border_1()
                .border_color(p.divider)
                .items_center()
                .justify_center()
                .gap(px(8.))
                .child(icon_el(IconName::LoaderCircle, 15., p.text_tertiary))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(p.text_tertiary)
                        .child(crate::i18n::t("正在读取 Quiet 文件夹…")),
                );
            #[cfg(feature = "devtools")]
            let loading = loading.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.quiet_folder_list.clone(),
            ));
            section = section.child(loading);
        } else if row_count == 0 {
            let empty_clear_h = self.hover_value("qd:empty-clear");
            let empty = v_flex()
                .relative()
                .w_full()
                .h(px(120.))
                .rounded(px(RADIUS_CARD))
                .bg(p.canvas)
                .border_1()
                .border_color(p.divider)
                .items_center()
                .justify_center()
                .gap(px(8.))
                .child(icon_el(IconName::Search, 16., p.text_tertiary))
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(p.text_tertiary)
                        .child(crate::i18n::t("未找到匹配的文件夹")),
                )
                .child(
                    quiet_button(&p, "qd:empty-clear", crate::i18n::t("清空筛选"), false, empty_clear_h)
                        .h(px(26.))
                        .px(px(10.))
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
                );
            #[cfg(feature = "devtools")]
            let empty = empty.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.quiet_folder_list.clone(),
            ));
            section = section.child(empty);
        } else {
            let mut list = v_flex()
                .id("qd:folder-list")
                .size_full()
                .p(px(4.))
                .gap(px(2.))
                .overflow_y_scrollbar();

            if root_visible {
                let active = selected_folder == selected_lib;
                let h = self.hover_value("qd:fld:root");
                let lib = selected_lib.clone();
                list = list.child(
                    folder_row(
                        &p,
                        "qd:fld:root",
                        &crate::i18n::tf("{lib}（库根目录）", &[("lib", format!("{}", lib))]),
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
                            if let Some(qd) = &mut this.quiet_integration.quiet_dialog {
                                if qd.exporting {
                                    return;
                                }
                                qd.selected_folder = lib.clone();
                            }
                            cx.notify();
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
                list = list.child(
                    folder_row(&p, &key, &display, indent, active, h, false, exporting)
                        .on_hover(cx.listener(move |this, hov: &bool, _, cx| {
                            this.set_hover_target(&key2, if *hov { 1. } else { 0. });
                            cx.notify();
                        }))
                        .when(!exporting, |d| {
                            d.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if let Some(qd) = &mut this.quiet_integration.quiet_dialog {
                                    if qd.exporting {
                                        return;
                                    }
                                    qd.selected_folder = fpath.clone();
                                }
                                cx.notify();
                            }))
                        }),
                );
            }

            let list_h = (row_count as f32 * FOLDER_ROW_H + 12.0).clamp(64.0, FOLDER_LIST_H);
            let list_box = div()
                .relative()
                .h(px(list_h))
                .w_full()
                .rounded(px(RADIUS_CARD))
                .bg(p.canvas)
                .border_1()
                .border_color(p.divider)
                .overflow_hidden()
                .child(list);
            #[cfg(feature = "devtools")]
            let list_box = list_box.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.quiet_folder_list.clone(),
            ));
            section = section.child(list_box);
        }

        // 下拉菜单最后渲染：绝对定位覆盖搜索行与列表，保证绘制在最上层。
        if lib_menu_open && !exporting {
            section = section.child(self.render_quiet_library_menu(cx));
        }

        Some(section)
    }

    // ---------- 导出选项卡 ----------
}
