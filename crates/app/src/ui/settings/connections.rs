//! Settings connections.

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

    /// 自带 `fullfold-cli` 探测（同上，避免每帧扫 PATH）。
    pub(super) fn fullfold_cli_probe(&mut self) -> Option<PathBuf> {
        if self.cli_bin_cache.is_none() {
            self.cli_bin_cache = Some(find_fullfold_cli());
        }
        self.cli_bin_cache.clone().flatten()
    }

    /// 设置 → 连接：笔记软件导出（Quiet.md）与 AI / 命令行接入。
    pub(super) fn render_settings_connections(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let s = SettingsStyle::for_palette(p.is_dark);
        let quiet_bin = self.quiet_bin_probe();
        let quiet_ok = quiet_bin.is_some();
        let quiet_target = match (&self.settings.quiet_library, &self.settings.quiet_folder) {
            (Some(lib), Some(fld)) if !fld.is_empty() => Some(format!("{lib} / {fld}")),
            (Some(lib), _) => Some(lib.clone()),
            _ => None,
        };
        let include_hl = self.settings.quiet_include_highlights;
        let clear_hover = self.hover_value("set:conn:clear-quiet");

        // ---- 1. 笔记软件导出（Quiet.md 可选联动，不安装也能完整使用 Fullfold） ----
        let quiet_desc = match &quiet_bin {
            Some(bin) => crate::i18n::tf("连接组件已就绪 · {}", &[("0", format!("{}", bin.display()))]),
            None => crate::i18n::t("未找到 Quiet 连接组件，可在 Quiet 设置中安装").to_string(),
        };
        let quiet_status = div()
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(if quiet_ok { ok_text(&s) } else { s.text3 })
            .child(if quiet_ok { crate::i18n::t("可用") } else { crate::i18n::t("未安装") });
        let quiet_row = setting_row(&s, "Quiet.md", Some(quiet_desc), quiet_status);

        let mut clear_ctl = h_flex().items_center();
        if quiet_target.is_some() {
            clear_ctl = clear_ctl.child(
                ghost_button(&s, "set:conn:clear-quiet", crate::i18n::t("清除记忆"), clear_hover)
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target(
                            "set:conn:clear-quiet",
                            if *h { 1. } else { 0. },
                        );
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
        let target_row = setting_row(
            &s,
            crate::i18n::t("默认导出目标"),
            Some(
                quiet_target
                    .unwrap_or_else(|| crate::i18n::t("将在下次导出到 Quiet 时自动记住").to_string()),
            ),
            clear_ctl,
        );

        let hl_row = setting_row_clickable(
            &s,
            "set:conn:quiet-hl",
            crate::i18n::t("导出附带高亮与批注"),
            None,
            ink_switch(&s, include_hl),
        )
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.settings.quiet_include_highlights =
                !this.settings.quiet_include_highlights;
            this.save_preferences();
            cx.notify();
        }));

        let quiet_section = section(
            crate::i18n::t("笔记软件导出"),
            &s,
            vec![quiet_row, target_row, div().child(hl_row)],
        );

        // ---- 2. AI 与命令行 ----
        let cli_on = self.settings.cli_enabled;
        let cli_bin = self.fullfold_cli_probe();
        let recheck_hover = self.hover_value("set:conn:recheck");
        let copy_hover = self.hover_value("set:conn:copy-skill");

        let cli_toggle_row = setting_row_clickable(
            &s,
            "set:conn:cli-toggle",
            crate::i18n::t("命令行工具接入"),
            Some(crate::i18n::t("允许授权的 AI 助手读写本地库").to_string()),
            ink_switch(&s, cli_on),
        )
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            let next = !this.settings.cli_enabled;
            this.set_cli_enabled(next, cx);
        }));

        let cli_path = match &cli_bin {
            Some(bin) => crate::i18n::tf("自带命令：{}", &[("0", format!("{}", bin.display()))]),
            None => crate::i18n::t("自带命令：未检测到（随安装包分发）").to_string(),
        };
        let cli_info = v_flex()
            .flex_1()
            .min_w(px(0.))
            .gap(px(2.))
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.text)
                    .child(crate::i18n::t("命令行状态")),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(if cli_on { ok_text(&s) } else { s.text2 })
                    .child(if cli_on {
                        crate::i18n::t("已开启，fullfold-cli 可用")
                    } else {
                        crate::i18n::t("未开启")
                    }),
            )
            .child(
                div()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_size(px(11.))
                    .text_color(s.text3)
                    .child(cli_path),
            );
        let recheck_btn = ghost_button(&s, "set:conn:recheck", crate::i18n::t("重新检测"), recheck_hover)
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("set:conn:recheck", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.quiet_bin_cache = None;
                this.cli_bin_cache = None;
                // 重新检测后立即解除「Quiet CLI 不可用」的旧结论，
                // 让单向导出与外部仓库入口按真实探测结果恢复。
                this.quiet_integration.quiet_cli_missing = false;
                this.show_notice(crate::i18n::t("已重新检测 Quiet 连接组件").to_string());
                cx.notify();
            }));
        let cli_status_row = setting_row_custom(&s, cli_info, recheck_btn);

        let copy_btn = small_button(
            &s,
            "set:conn:copy-skill",
            crate::i18n::t("复制命令"),
            copy_hover,
        )
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("set:conn:copy-skill", if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(
                "npx skills add Lzjin426/fullfold -g -y".to_string(),
            ));
            this.show_notice(crate::i18n::t("已复制 AI 技能安装指令").into());
            cx.notify();
        }));
        let skill_row = setting_row(
            &s,
            crate::i18n::t("Agent 技能安装命令"),
            Some("npx skills add Lzjin426/fullfold -g -y".to_string()),
            copy_btn,
        );

        let cli_note = div()
            .px(px(12.))
            .py(px(8.))
            .child(muted_note(
                &s,
                crate::i18n::t("开启后，授权的工具可以读写本地储存库，请只交给信任的工具使用。"),
            ));
        let cli_section = section(
            crate::i18n::t("AI 与命令行"),
            &s,
            vec![div().child(cli_toggle_row), cli_status_row, skill_row, cli_note],
        );

        v_flex().gap(px(SECTION_GAP)).child(quiet_section).child(cli_section)
    }

    pub(super) fn render_settings_advanced(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let s = SettingsStyle::for_palette(p.is_dark);
        let telemetry_on = self.settings.telemetry_enabled;
        let telemetry_info = v_flex()
            .flex_1()
            .min_w(px(0.))
            .gap(px(2.))
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.text)
                    .child(crate::i18n::t("匿名使用统计")),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .line_height(relative(1.45))
                    .text_color(s.text2)
                    .child(crate::i18n::t("仅统计每日打开与基础功能次数，绝不上传内容、网址、路径或 IP；关闭立即清除本地随机编号")),
            );
        let data_saver_on = self.settings.apple_photos_data_saver;
        let data_saver_info = v_flex()
            .flex_1()
            .min_w(px(0.))
            .gap(px(2.))
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.text)
                    .child(crate::i18n::t("相册省流量")),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .line_height(relative(1.45))
                    .text_color(s.text2)
                    .child(crate::i18n::t("开启后停止在浏览时自动加载当前屏的 iCloud 缩略图；点云朵、主动打开大图或重试只按需加载当前一张。")),
            );
        let privacy = section(
            crate::i18n::t("隐私"),
            &s,
            vec![
                div().child(
                    setting_row_clickable_custom(
                        &s,
                        "set:adv:telemetry",
                        telemetry_info,
                        ink_switch(&s, telemetry_on),
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        let next = !this.settings.telemetry_enabled;
                        this.settings.telemetry_enabled = next;
                        crate::telemetry::set_enabled(next);
                        this.save_preferences();
                        cx.notify();
                    })),
                ),
                div().child(
                    setting_row_clickable_custom(
                        &s,
                        "set:adv:apple-data-saver",
                        data_saver_info,
                        ink_switch(&s, data_saver_on),
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        let next = !this.settings.apple_photos_data_saver;
                        this.set_apple_photos_data_saver(next, cx);
                    })),
                ),
            ],
        );
        v_flex()
            .gap(px(SECTION_GAP))
            .child(privacy)
            .child(self.render_proxy_section(window, cx))
            .child(self.render_video_section(cx))
    }
}
