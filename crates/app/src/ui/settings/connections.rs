//! Settings connections.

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

    pub(super) fn render_settings_connections(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let green = hsla(142. / 360., 0.65, 0.45, 1.);
        let green_text = if p.is_dark {
            hsla(142. / 360., 0.55, 0.56, 1.)
        } else {
            hsla(142. / 360., 0.65, 0.36, 1.)
        };
        let quiet_bin = self.quiet_bin_probe();
        let quiet_ok = quiet_bin.is_some();
        let quiet_open = self.conn_quiet_open;
        let quiet_target = match (&self.settings.quiet_library, &self.settings.quiet_folder) {
            (Some(lib), Some(fld)) if !fld.is_empty() => Some(format!("{lib} / {fld}")),
            (Some(lib), _) => Some(lib.clone()),
            _ => None,
        };
        let include_hl = self.settings.quiet_include_highlights;
        let clear_hover = self.hover_value("set:conn:clear-quiet");
        let head_hover = self.hover_value("set:conn:quiet-head");

        // ---- 目标 1：Quiet.md（已内置可用，可展开配置） ----
        let quiet_card = v_flex()
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(p.subtle)
            .border_1()
            .border_color(p.divider)
            .p(px(12.))
            .gap(px(9.))
            .child(
                h_flex()
                    .id("set:conn:quiet-head")
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .rounded(px(crate::palette::RADIUS_CONTROL))
                    .bg(alpha_mul(p.hover, head_hover))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(2.))
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(7.))
                                    .child(
                                        div().w(px(8.)).h(px(8.)).rounded(px(4.)).bg(if quiet_ok {
                                            green
                                        } else {
                                            p.border
                                        }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.text)
                                            .child("Quiet.md"),
                                    )
                                    .child(
                                        div()
                                            .px(px(7.))
                                            .py(px(1.))
                                            .rounded(px(crate::palette::RADIUS_PILL))
                                            .bg(p.accent_soft)
                                            .text_size(px(10.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(p.accent)
                                            .child("已内置"),
                                    ),
                            )
                            .child(
                                div()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_size(px(11.))
                                    .text_color(p.text_tertiary)
                                    .child(match &quiet_bin {
                                        Some(bin) => format!(
                                            "Quiet CLI 已就绪 · {}",
                                            bin.display()
                                        ),
                                        None => "未检测到 quiet CLI（可在 Quiet 设置 → 连接 Agent 中安装）"
                                            .to_string(),
                                    }),
                            ),
                    )
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .items_center()
                            .gap(px(9.))
                            .child(
                                div()
                                    .px(px(8.))
                                    .py(px(2.))
                                    .rounded(px(crate::palette::RADIUS_PILL))
                                    .bg(if quiet_ok { p.accent_soft } else { p.hover })
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if quiet_ok { green_text } else { p.text_secondary })
                                    .child(if quiet_ok { "可用" } else { "未安装" }),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.text_tertiary)
                                    .child(if quiet_open { "收起 ▴" } else { "配置 ▾" }),
                            ),
                    )
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("set:conn:quiet-head", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.conn_quiet_open = !this.conn_quiet_open;
                        cx.notify();
                    })),
            )
            .when(quiet_open, |d| {
                d.child(sep(&p))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.))
                            .child(
                                v_flex()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(p.text)
                                            .child("默认导出目标"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(p.text_tertiary)
                                            .child(quiet_target.clone().unwrap_or_else(|| {
                                                "将在下次导出到 Quiet 时自动记住".into()
                                            })),
                                    ),
                            )
                            .when(quiet_target.is_some(), |d| {
                                d.child(
                                    text_button(
                                        &p,
                                        "set:conn:clear-quiet",
                                        TextButtonKind::Secondary,
                                        clear_hover,
                                    )
                                    .h(px(26.))
                                    .px(px(10.))
                                    .text_size(px(11.5))
                                    .cursor_pointer()
                                    .child("清除记忆")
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
                                        this.show_notice(
                                            "已清除默认 Quiet 导出目标".into(),
                                        );
                                        cx.notify();
                                    })),
                                )
                            }),
                    )
                    .child(sep(&p))
                    .child(
                        h_flex()
                            .id("set:conn:quiet-hl")
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .child(
                                v_flex()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(p.text)
                                            .child("默认附带划词高亮与批注"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(p.text_tertiary)
                                            .child("导出到 Quiet 富文本文档时，自动在文首汇总高亮和批注"),
                                    ),
                            )
                            .child(toggle_switch(&p, include_hl))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.settings.quiet_include_highlights =
                                    !this.settings.quiet_include_highlights;
                                this.save_preferences();
                                cx.notify();
                            })),
                    )
            });

        // ---- 目标 2/3：Notion、Obsidian（预留扩展位） ----
        let notion_card = reserved_target_card(
            &p,
            "N",
            "Notion",
            "同步剪藏与批注到数据库",
        );
        let obsidian_card = reserved_target_card(
            &p,
            "O",
            "Obsidian",
            "写入本地 Markdown 笔记库",
        );

        // ---- 本地 Fullfold 图库 ----
        let lib_name = self
            .lib
            .as_ref()
            .map(|l| l.name.clone())
            .unwrap_or_else(|| "未打开库".to_string());
        let lib_root = self.lib.as_ref().map(|l| l.root.clone());
        let lib_root_display = lib_root
            .as_ref()
            .map(|r| r.display().to_string())
            .unwrap_or_else(|| "请选择或新建一个本地库目录".to_string());
        let open_lib_hover = self.hover_value("set:conn:open-lib");
        let lib_root_click = lib_root.clone();

        // 名称/路径与操作按钮同一行，保持连接中心清爽。
        let lib_card = h_flex()
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(p.subtle)
            .border_1()
            .border_color(p.divider)
            .p(px(12.))
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(3.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child(format!("本地库 · {lib_name}")),
                    )
                    .child(
                        div()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_size(px(11.))
                            .text_color(p.text_tertiary)
                            .child(lib_root_display),
                    ),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap(px(8.))
                    .when(lib_root.is_some(), |d| {
                        let (_, fg, _) =
                            text_button_style(&p, TextButtonKind::Secondary, open_lib_hover);
                        d.child(
                            text_button(
                                &p,
                                "set:conn:open-lib",
                                TextButtonKind::Secondary,
                                open_lib_hover,
                            )
                            .h(px(28.))
                            .px(px(11.))
                            .gap(px(5.))
                            .text_size(px(12.))
                            .cursor_pointer()
                            .child(icon_el(IconName::FolderOpen, 13., fg))
                            .child("打开所在文件夹")
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target(
                                    "set:conn:open-lib",
                                    if *h { 1. } else { 0. },
                                );
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |_, _: &ClickEvent, _, _| {
                                if let Some(root) = &lib_root_click {
                                    reveal_in_file_manager(root);
                                }
                            })),
                        )
                    }),
            );

        // ---- AI 与命令行（第一波 fullfold-cli 的 cli_enabled 总开关） ----
        let cli_on = self.settings.cli_enabled;
        let cli_bin = self.fullfold_cli_probe();
        let copy_hover = self.hover_value("set:conn:copy-skill");
        let recheck_hover = self.hover_value("set:conn:recheck");
        let cli_card = v_flex()
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(p.subtle)
            .border_1()
            .border_color(p.divider)
            .p(px(12.))
            .gap(px(8.))
            .child(
                h_flex()
                    .id("set:conn:cli-toggle")
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .child(
                        v_flex()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.text)
                                    .child("命令行工具（AI 接入）"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.text_tertiary)
                                    .child("让 Claude Code / Codex 等 Agent 通过 fullfold-cli 直接读写本地库"),
                            ),
                    )
                    .child(toggle_switch(&p, cli_on))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        let next = !this.settings.cli_enabled;
                        this.set_cli_enabled(next, cx);
                    })),
            )
            .child(sep(&p))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(2.))
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(7.))
                                    .child(
                                        div()
                                            .w(px(7.))
                                            .h(px(7.))
                                            .rounded(px(4.))
                                            .bg(if cli_on { green } else { p.border }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(if cli_on {
                                                green_text
                                            } else {
                                                p.text_secondary
                                            })
                                            .child(if cli_on {
                                                "当前状态：已开启，fullfold-cli 可用"
                                            } else {
                                                "当前状态：已关闭，fullfold-cli 返回退出码 5"
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .text_size(px(10.5))
                                    .text_color(p.text_tertiary)
                                    .child(match &cli_bin {
                                        Some(bin) => format!("自带命令：{}", bin.display()),
                                        None => "自带命令：未检测到（随安装包分发）".to_string(),
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .id("set:conn:recheck")
                            .flex_shrink_0()
                            .h(px(22.))
                            .px(px(7.))
                            .rounded(px(6.))
                            .bg(if recheck_hover > 0.01 { p.hover } else { transparent() })
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .text_size(px(10.5))
                            .text_color(p.text_tertiary)
                            .child("重新检测")
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target(
                                    "set:conn:recheck",
                                    if *h { 1. } else { 0. },
                                );
                                cx.notify();
                            }))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.quiet_bin_cache = None;
                                this.cli_bin_cache = None;
                                this.show_notice("已重新检测本地 CLI".into());
                                cx.notify();
                            })),
                    ),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(8.))
                    .bg(p.raised)
                    .border_1()
                    .border_color(p.divider)
                    .p(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(11.))
                            .text_color(p.text_secondary)
                            .child("npx skills add Lzjin426/fullfold -g -y"),
                    )
                    .child(
                        h_flex()
                            .id("set:conn:copy-skill")
                            .h(px(24.))
                            .px(px(9.))
                            .rounded(px(6.))
                            .bg(if copy_hover > 0.01 { p.hover } else { p.subtle })
                            .items_center()
                            .gap(px(4.))
                            .cursor_pointer()
                            .child(icon_el(IconName::Copy, 11.5, p.text_secondary))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.text_secondary)
                                    .child("复制技能安装指令"),
                            )
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target(
                                    "set:conn:copy-skill",
                                    if *h { 1. } else { 0. },
                                );
                                cx.notify();
                            }))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    "npx skills add Lzjin426/fullfold -g -y".to_string(),
                                ));
                                this.show_notice("已复制 AI 技能安装指令".into());
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(p.text_tertiary)
                    .child("把指令粘贴给 Agent 即可安装技能；开关与 fullfold-cli 共用同一份 settings.json。"),
            );

        let engines_card = self.render_video_engines_card(window, cx);

        v_flex()
            .gap(px(6.))
            .child(section_label("网络代理", &p))
            .child(self.render_proxy_card(window, cx))
            .child(section_label("视频下载引擎", &p))
            .child(engines_card)
            .child(section_label("导出与连接目标", &p))
            .child(quiet_card)
            .child(
                h_flex()
                    .gap(px(10.))
                    .child(notion_card.flex_1())
                    .child(obsidian_card.flex_1()),
            )
            .child(section_label("本地图库", &p))
            .child(lib_card)
            .child(section_label("AI 与命令行", &p))
            .child(cli_card)
    }
}
