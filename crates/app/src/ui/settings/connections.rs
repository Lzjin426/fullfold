//! 设置 → 连接：笔记库（Quiet / Obsidian）、系统照片。

use super::rows::*;
use super::*;

impl AppView {
    /// Quiet CLI 探测（连接页内缓存一次，点「重新检测」才刷新）。
    pub(super) fn quiet_bin_probe(&mut self) -> Option<PathBuf> {
        if self.quiet_bin_cache.is_none() {
            self.quiet_bin_cache = Some(crate::quiet_cli::find_quiet_bin());
        }
        self.quiet_bin_cache.clone().flatten()
    }

    /// 设置 → 连接：笔记软件导出（Quiet.md / Obsidian）、系统照片。
    pub(super) fn render_settings_connections(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let s = SettingsStyle::dialog(p.is_dark);
        let manage_quiet = self.window_controls.settings_conn_manage == Some("quiet");
        let manage_obsidian = self.window_controls.settings_conn_manage == Some("obsidian");

        // ---- 1. 笔记库：Quiet / Obsidian（真实连接与导出目标记忆） ----
        let quiet_bin = self.quiet_bin_probe();
        let (quiet_color, obsidian_color) = crate::ui::quiet_modal::note_brand_colors(p.is_dark);
        let target_status = |configured| {
            status_dot_label(
                &s,
                if configured {
                    crate::i18n::t("已设置")
                } else {
                    crate::i18n::t("未设置")
                },
                configured,
            )
        };
        let quiet_target = match (&self.settings.quiet_library, &self.settings.quiet_folder) {
            (Some(lib), Some(fld)) if !fld.is_empty() => Some(format!("{lib} / {fld}")),
            (Some(lib), _) => Some(lib.clone()),
            _ => None,
        };
        let obsidian_target = match (
            &self.settings.obsidian_vault,
            &self.settings.obsidian_folder,
        ) {
            (Some(vault), Some(fld)) if !fld.is_empty() => Some(format!("{vault} / {fld}")),
            (Some(vault), _) => Some(vault.clone()),
            _ => None,
        };

        let quiet_manage_hover = self.hover_value("set:conn:quiet-manage");
        let quiet_row = setting_row_custom(
            &s,
            app_row_info(
                &s,
                quiet_hippo_icon(17., quiet_color, 1.),
                "Quiet",
                [quiet_target
                    .clone()
                    .unwrap_or_else(|| crate::i18n::t("导出时选择目标笔记库").to_string())],
            ),
            h_flex()
                .items_center()
                .gap(px(8.))
                .child(target_status(quiet_target.is_some()))
                .child(
                    ghost_button(
                        &s,
                        "set:conn:quiet-manage",
                        crate::i18n::t("管理"),
                        quiet_manage_hover,
                    )
                    .child(icon_el(IconName::ChevronRight, 11.5, s.text2))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("set:conn:quiet-manage", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.window_controls.settings_conn_manage =
                            if this.window_controls.settings_conn_manage == Some("quiet") {
                                None
                            } else {
                                Some("quiet")
                            };
                        cx.notify();
                    })),
                ),
        )
        .py(px(5.));

        let obsidian_manage_hover = self.hover_value("set:conn:obs-manage");
        let obsidian_row = setting_row_custom(
            &s,
            app_row_info(
                &s,
                obsidian_icon(17., obsidian_color),
                "Obsidian",
                [obsidian_target
                    .clone()
                    .unwrap_or_else(|| crate::i18n::t("导出时选择目标仓库").to_string())],
            ),
            h_flex()
                .items_center()
                .gap(px(8.))
                .child(target_status(obsidian_target.is_some()))
                .child(
                    ghost_button(
                        &s,
                        "set:conn:obs-manage",
                        crate::i18n::t("管理"),
                        obsidian_manage_hover,
                    )
                    .child(icon_el(IconName::ChevronRight, 11.5, s.text2))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("set:conn:obs-manage", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.window_controls.settings_conn_manage =
                            if this.window_controls.settings_conn_manage == Some("obsidian") {
                                None
                            } else {
                                Some("obsidian")
                            };
                        cx.notify();
                    })),
                ),
        )
        .py(px(5.));

        // 每个品牌行与自己的管理内容保持相邻，避免展开项被追加到笔记库分组底部。
        let mut quiet_rows: Vec<Div> = vec![quiet_row];

        if manage_quiet {
            let quiet_desc = match &quiet_bin {
                Some(bin) => crate::i18n::tf(
                    "连接组件已就绪 · {}",
                    &[("0", format!("{}", bin.display()))],
                ),
                None => crate::i18n::t("未找到 Quiet 连接组件，可在 Quiet 设置中安装").to_string(),
            };
            let recheck_hover = self.hover_value("set:conn:recheck-quiet");
            let recheck_btn = ghost_button(
                &s,
                "set:conn:recheck-quiet",
                crate::i18n::t("重新检测"),
                recheck_hover,
            )
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("set:conn:recheck-quiet", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.quiet_bin_cache = None;
                this.quiet_integration.quiet_cli_missing = false;
                this.show_notice(crate::i18n::t("已重新检测 Quiet 连接组件").to_string());
                cx.notify();
            }));
            quiet_rows.push(setting_row(
                &s,
                crate::i18n::t("Quiet 连接组件"),
                Some(quiet_desc),
                recheck_btn,
            ));

            let clear_hover = self.hover_value("set:conn:clear-quiet");
            let mut target_ctl = h_flex().items_center().gap(px(6.));
            let pick_hover = self.hover_value("set:conn:pick-quiet");
            target_ctl = target_ctl.child(
                ghost_button(
                    &s,
                    "set:conn:pick-quiet",
                    crate::i18n::t("选择文件夹"),
                    pick_hover,
                )
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("set:conn:pick-quiet", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    cx.spawn(async move |this, cx| {
                        let Some(path) =
                            crate::pick::folder(crate::i18n::t("选择 Quiet 导出文件夹")).await
                        else {
                            return;
                        };
                        let _ = this.update_in(cx, |this, _window, cx| {
                            this.settings.quiet_folder = Some(path.display().to_string());
                            this.save_preferences();
                            this.show_notice(crate::i18n::t("已记住 Quiet 默认导出目标").into());
                            cx.notify();
                        });
                    })
                    .detach();
                })),
            );
            if quiet_target.is_some() {
                target_ctl = target_ctl.child(
                    ghost_button(
                        &s,
                        "set:conn:clear-quiet",
                        crate::i18n::t("清除记忆"),
                        clear_hover,
                    )
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("set:conn:clear-quiet", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.settings.quiet_library = None;
                        this.settings.quiet_folder = None;
                        this.save_preferences();
                        this.show_notice(crate::i18n::t("已清除默认 Quiet 导出目标").into());
                        cx.notify();
                    })),
                );
            }
            quiet_rows.push(setting_row(
                &s,
                crate::i18n::t("默认导出目标"),
                Some(quiet_target.clone().unwrap_or_else(|| {
                    crate::i18n::t("将在下次导出到 Quiet 时自动记住").to_string()
                })),
                target_ctl,
            ));

            let hl_row = setting_row_clickable(
                &s,
                "set:conn:quiet-hl",
                crate::i18n::t("导出附带高亮与批注"),
                None,
                ink_switch(&s, self.settings.quiet_include_highlights),
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.settings.quiet_include_highlights = !this.settings.quiet_include_highlights;
                this.save_preferences();
                cx.notify();
            }));
            quiet_rows.push(div().child(hl_row));
        }

        // Obsidian 行必须在 Quiet 的展开内容之后，随后紧跟自己的展开内容。
        let mut obsidian_rows: Vec<Div> = vec![obsidian_row];

        if manage_obsidian {
            let pick_hover = self.hover_value("set:conn:pick-obsidian");
            let clear_hover = self.hover_value("set:conn:clear-obsidian");
            let mut obs_ctl = h_flex().items_center().gap(px(6.));
            obs_ctl = obs_ctl.child(
                ghost_button(
                    &s,
                    "set:conn:pick-obsidian",
                    crate::i18n::t("选择仓库"),
                    pick_hover,
                )
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("set:conn:pick-obsidian", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.pick_obsidian_vault_for_export(cx);
                })),
            );
            if obsidian_target.is_some() {
                obs_ctl = obs_ctl.child(
                    ghost_button(
                        &s,
                        "set:conn:clear-obsidian",
                        crate::i18n::t("清除记忆"),
                        clear_hover,
                    )
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("set:conn:clear-obsidian", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.settings.obsidian_vault = None;
                        this.settings.obsidian_folder = None;
                        this.save_preferences();
                        this.show_notice(crate::i18n::t("已清除 Obsidian 导出目标").into());
                        cx.notify();
                    })),
                );
            }
            obsidian_rows.push(setting_row(
                &s,
                crate::i18n::t("默认导出目标"),
                Some(obsidian_target.clone().unwrap_or_else(|| {
                    crate::i18n::t("将在下次导出到 Obsidian 时自动记住").to_string()
                })),
                obs_ctl,
            ));
        }

        let surface = |rows: Vec<Div>| {
            let mut surface = group_surface(&s);
            let mut iter = rows.into_iter();
            if let Some(first) = iter.next() {
                surface = surface.child(first);
                for row in iter {
                    surface = surface
                        .child(div().flex_shrink_0().h(px(1.)).bg(s.divider))
                        .child(row);
                }
            }
            surface
        };
        let vault_section = v_flex()
            .gap(px(7.))
            .child(group_label(crate::i18n::t("笔记库"), &s))
            .child(surface(quiet_rows))
            .child(surface(obsidian_rows))
            .child(muted_note(
                &s,
                crate::i18n::t("导出时才写入笔记库。浏览库内图片不会修改原件。"),
            ));

        // ---- 2. 系统照片（真实权限状态 + 相册省流量） ----
        let photos_supported = crate::platform::apple_photos::supported();
        let permission = if photos_supported {
            crate::platform::apple_photos::authorization_status()
        } else {
            fullfold_core::apple_photos::PhotoPermission::NotDetermined
        };
        let (perm_label, perm_ok) = match permission {
            fullfold_core::apple_photos::PhotoPermission::Authorized => {
                (crate::i18n::t("所有照片"), true)
            }
            fullfold_core::apple_photos::PhotoPermission::Limited => {
                (crate::i18n::t("部分照片"), true)
            }
            fullfold_core::apple_photos::PhotoPermission::NotDetermined => {
                (crate::i18n::t("未授权"), false)
            }
            fullfold_core::apple_photos::PhotoPermission::Denied
            | fullfold_core::apple_photos::PhotoPermission::Restricted => {
                (crate::i18n::t("未授权"), false)
            }
        };
        let perm_label = if photos_supported {
            perm_label
        } else {
            crate::i18n::t("当前平台不支持")
        };
        let photos_manage_hover = self.hover_value("set:conn:photos-manage");
        let mut photos_right = h_flex().items_center().gap(px(8.)).child(status_dot_label(
            &s,
            perm_label,
            perm_ok && photos_supported,
        ));
        if photos_supported {
            photos_right = photos_right.child(
                small_button(
                    &s,
                    "set:conn:photos-manage",
                    crate::i18n::t("管理权限"),
                    photos_manage_hover,
                )
                .child(icon_el(IconName::ChevronRight, 11.5, s.text2))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("set:conn:photos-manage", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if permission.needs_request() {
                        this.request_apple_photos_permission(cx);
                    } else {
                        this.open_apple_photos_settings(cx);
                    }
                })),
            );
        }
        let photos_desc = if permission.is_limited() {
            crate::i18n::t("仅可访问你在系统设置中选中的照片")
        } else {
            crate::i18n::t("Apple 照片与 iCloud 图库")
        };
        let photos_row = setting_row_custom(
            &s,
            app_row_info_icon(
                &s,
                IconName::Images,
                crate::i18n::t("照片"),
                [photos_desc.to_string()],
            ),
            photos_right,
        );
        let data_saver_on = self.settings.apple_photos_data_saver;
        let data_saver_row = setting_row_clickable(
            &s,
            "set:conn:photos-data-saver",
            crate::i18n::t("相册省流量"),
            Some(
                crate::i18n::t("开启后仅在点开照片或云朵时加载云端图片，浏览时不再自动补当前屏")
                    .to_string(),
            ),
            ink_switch(&s, data_saver_on),
        )
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            let next = !this.settings.apple_photos_data_saver;
            this.set_apple_photos_data_saver(next, cx);
        }));
        let photos_section = section(
            crate::i18n::t("系统照片"),
            &s,
            vec![photos_row, div().child(data_saver_row)],
        );

        v_flex()
            .gap(px(SECTION_GAP))
            .child(vault_section)
            .child(photos_section)
    }
}
