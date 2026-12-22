//! 设置 › Agent 技能：零终端一键接入（状态指示、AI 工具徽标、三步安装 / 续装、
//! 写权限确认与默认折叠的手动命令）。所有本机探测与安装都在 `platform::agent_setup`。

use super::rows::*;
use super::*;
use crate::palette::mix;
use crate::platform::agent_setup::StepState;

const INSTALL_COMMAND: &str = "npx skills add Lzjin426/fullfold -g -y";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StatusTone {
    Ready,
    Error,
    Active,
    Idle,
}

fn status_badge(s: &SettingsStyle, label: &str, tone: StatusTone) -> Div {
    let dot = match tone {
        StatusTone::Ready => s.ok_dot,
        StatusTone::Error => s.warn_text,
        StatusTone::Active => s.text2,
        StatusTone::Idle => s.text3,
    };
    let fg = match tone {
        StatusTone::Ready | StatusTone::Error | StatusTone::Active => s.text_strong,
        StatusTone::Idle => s.text2,
    };
    h_flex()
        .items_center()
        .gap(px(7.))
        .child(
            div()
                .w(px(8.))
                .h(px(8.))
                .flex_shrink_0()
                .rounded_full()
                .bg(dot),
        )
        .child(
            div()
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(fg)
                .child(label.to_string()),
        )
}

fn step_label(index: usize) -> &'static str {
    match index {
        0 => crate::i18n::t("安装 fullfold 技能"),
        1 => crate::i18n::t("配置 fullfold-cli 到命令路径"),
        _ => crate::i18n::t("连通自检"),
    }
}

fn step_line(s: &SettingsStyle, index: usize, state: &StepState, active: bool, ready: bool) -> Div {
    let (color, suffix) = match state {
        StepState::Ok => (
            ok_text(s),
            if index == 2 && ready {
                Some(crate::i18n::t("通过"))
            } else {
                None
            },
        ),
        StepState::Failed(_) => (warn_text(s), None),
        StepState::Pending if active => (s.text_strong, None),
        StepState::Pending => (s.text2, None),
    };
    let line = h_flex()
        .items_center()
        .gap(px(6.))
        .child(
            div()
                .w(px(14.))
                .flex_shrink_0()
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(color)
                .child(match state {
                    StepState::Ok => "✓".to_string(),
                    StepState::Failed(_) => "!".to_string(),
                    StepState::Pending if active => "•".to_string(),
                    StepState::Pending => format!("{}", index + 1),
                }),
        )
        .child(
            div()
                .text_size(px(11.5))
                .line_height(relative(1.4))
                .text_color(color)
                .child(step_label(index)),
        );
    match suffix {
        Some(suffix) => line.child(
            div()
                .text_size(px(11.5))
                .text_color(ok_text(s))
                .child(suffix),
        ),
        None => line,
    }
}

impl AppView {
    pub(super) fn render_settings_agent(&mut self, cx: &mut Context<Self>) -> Div {
        let s = SettingsStyle::dialog(self.palette.is_dark);
        let env = self.window_controls.agent.env.clone();
        let checking = self.window_controls.agent.checking;
        let busy = self.window_controls.agent.busy;
        let ready = self.window_controls.agent.ready;
        let failed_step = self.window_controls.agent.failed_step;
        let failure = self.window_controls.agent.failure.clone();
        let steps = self.window_controls.agent.steps.clone();
        let advanced_open = self.window_controls.agent.advanced_open;
        let confirm_write = self.window_controls.agent.confirm_write;
        let library_path = self.window_controls.agent.library_path.clone();

        // ---------- 顶部状态行 ----------
        let (status_text, tone) = if checking {
            (crate::i18n::t("检测中…"), StatusTone::Active)
        } else if busy {
            (crate::i18n::t("正在配置…"), StatusTone::Active)
        } else if ready {
            (crate::i18n::t("已就绪"), StatusTone::Ready)
        } else if failure.is_some() {
            (crate::i18n::t("配置未完成"), StatusTone::Error)
        } else {
            (crate::i18n::t("未配置"), StatusTone::Idle)
        };
        let recheck_key = "set:agent:recheck";
        let recheck_hover = self.hover_value(recheck_key);
        let recheck_fg = mix(s.text2, s.text_strong, recheck_hover);
        let recheck_enabled = !busy && !checking;
        let recheck = button_shell(
            &s,
            recheck_key,
            SettingsButtonKind::Ghost,
            recheck_hover,
            recheck_enabled,
        )
        .gap(px(5.))
        .child(icon_el(IconName::RefreshCw, 12., recheck_fg))
        .child(crate::i18n::t("重新自检"))
        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
            this.set_hover_target(recheck_key, if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.recheck_agent_setup(cx);
        }));
        let status_row = h_flex()
            .justify_between()
            .items_center()
            .gap(px(9.))
            .min_h(px(ROW_MIN_H))
            .py(px(9.))
            .child(status_badge(&s, status_text, tone))
            .child(recheck);

        // ---------- 检测到的 AI 工具 + skillsbase 提示 ----------
        let tool_chips: AnyElement = if env.tools.is_empty() {
            div()
                .text_size(px(11.5))
                .text_color(s.text2)
                .child(crate::i18n::t("未检测到常见 AI 工具目录；仍会安装技能到 ~/.skillsbase/skills"))
                .into_any_element()
        } else {
            let mut chips = h_flex().flex_wrap().gap(px(5.));
            for tool in &env.tools {
                chips = chips.child(
                    div()
                        .px(px(7.))
                        .py(px(4.))
                        .rounded(px(6.))
                        .bg(s.modal_bg)
                        .text_size(px(11.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(s.text)
                        .child(tool.label()),
                );
            }
            chips.into_any_element()
        };
        let skillsbase_note = if env.skillsbase {
            crate::i18n::t("检测到 ~/.skillsbase/skills，将通过软链接安装，不覆写现有配置。")
        } else {
            crate::i18n::t("将使用软链接安装到 ~/.skillsbase/skills，不覆写现有配置。")
        };
        let tools_row = h_flex()
            .items_start()
            .gap(px(9.))
            .min_h(px(ROW_MIN_H))
            .py(px(10.))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.text)
                            .child(crate::i18n::t("检测到的 AI 工具")),
                    )
                    .child(tool_chips)
                    .child(
                        div()
                            .text_size(px(11.5))
                            .line_height(relative(1.36))
                            .text_color(s.text2)
                            .child(skillsbase_note),
                    ),
            );

        // ---------- 接入进度 / 一键按钮 ----------
        let show_steps = busy || checking || failure.is_some() || steps.iter().any(|st| !matches!(st, StepState::Pending));
        let active_step = steps
            .iter()
            .position(|st| !st.is_ok())
            .unwrap_or(0);
        let mut progress_info = v_flex().flex_1().min_w(px(0.)).gap(px(4.));
        if show_steps {
            for index in 0..steps.len() {
                let is_active = busy && active_step == index && failure.is_none();
                progress_info = progress_info.child(step_line(&s, index, &steps[index], is_active, ready));
            }
        } else {
            progress_info = progress_info
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(s.text)
                        .child(crate::i18n::t("接入 Fullfold")),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .line_height(relative(1.36))
                        .text_color(s.text2)
                        .child(crate::i18n::t("自动安装技能、配置命令路径并检查连接。")),
                );
        }
        let action_ctl: Option<AnyElement> = if ready {
            Some(
                icon_el(IconName::CircleCheck, 18., ok_text(&s)).into_any_element(),
            )
        } else if busy || checking {
            None
        } else if failed_step.is_some() {
            let help_key = "set:agent:help";
            let help_hover = self.hover_value(help_key);
            let help_btn = button_shell(
                &s,
                help_key,
                SettingsButtonKind::Secondary,
                help_hover,
                true,
            )
            .child(crate::i18n::t("手动指引"))
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(help_key, if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.window_controls.agent.advanced_open = true;
                cx.notify();
            }));
            let retry_key = "set:agent:retry";
            let retry_hover = self.hover_value(retry_key);
            let retry_step = failed_step.unwrap_or(0);
            let retry_btn = button_shell(
                &s,
                retry_key,
                SettingsButtonKind::Primary,
                retry_hover,
                true,
            )
            .child(crate::i18n::t("重试此步"))
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(retry_key, if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.start_agent_setup(retry_step, cx);
            }));
            Some(
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(6.))
                    .child(help_btn)
                    .child(retry_btn)
                    .into_any_element(),
            )
        } else {
            let install_key = "set:agent:install";
            let install_hover = self.hover_value(install_key);
            let install_btn = button_shell(
                &s,
                install_key,
                SettingsButtonKind::Primary,
                install_hover,
                true,
            )
            .child(crate::i18n::t("一键安装并配置"))
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(install_key, if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.start_agent_setup(0, cx);
            }));
            Some(install_btn.into_any_element())
        };
        let mut action_row = h_flex().items_center().justify_between().gap(px(10.)).py(px(10.)).child(progress_info);
        if let Some(ctl) = action_ctl {
            action_row = action_row.child(ctl);
        }
        let mut card_rows = vec![status_row, tools_row, action_row];
        if let Some(failure_text) = failure.clone() {
            card_rows.push(
                div()
                    .pb(px(10.))
                    .text_size(px(11.5))
                    .line_height(relative(1.45))
                    .text_color(warn_text(&s))
                    .child(failure_text),
            );
        }
        let _ = library_path;

        // ---------- 权限与安全 ----------
        let write_on = self.settings.cli_write_enabled;
        let write_toggle = setting_row_clickable(
            &s,
            "set:agent:write",
            crate::i18n::t("允许 Agent 写入资料库"),
            Some(crate::i18n::t(
                "默认仅允许 AI 检索、看图、读正文与批注。开启后可协助打标签、归类文件夹、写备注和归档。永不开放清空回收站或删除图库。",
            ).to_string()),
            ink_switch(&s, write_on),
        )
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.request_agent_write_toggle(cx);
        }));
        let mut security_rows: Vec<Div> = vec![div().child(write_toggle)];
        if confirm_write {
            let cancel_key = "set:agent:write-cancel";
            let cancel_hover = self.hover_value(cancel_key);
            let cancel = button_shell(
                &s,
                cancel_key,
                SettingsButtonKind::Secondary,
                cancel_hover,
                true,
            )
            .child(crate::i18n::t("取消"))
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(cancel_key, if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.confirm_agent_write(false, cx);
            }));
            let allow_key = "set:agent:write-allow";
            let allow_hover = self.hover_value(allow_key);
            let allow = button_shell(
                &s,
                allow_key,
                SettingsButtonKind::Primary,
                allow_hover,
                true,
            )
            .child(crate::i18n::t("允许写入"))
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(allow_key, if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.confirm_agent_write(true, cx);
            }));
            security_rows.push(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap(px(9.))
                    .min_h(px(ROW_MIN_H))
                    .py(px(9.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.text)
                            .child(crate::i18n::t("允许 AI 修改当前本地图库的内容？")),
                    )
                    .child(h_flex().flex_shrink_0().items_center().gap(px(6.)).child(cancel).child(allow)),
            );
        }
        security_rows.push(setting_row(
            &s,
            crate::i18n::t("当前生效范围"),
            Some(crate::i18n::t("仅限当前打开的本地图库，外部只读库始终只读。").into()),
            div()
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if write_on { s.text_strong } else { s.text2 })
                .child(if write_on {
                    crate::i18n::t("可读写")
                } else {
                    crate::i18n::t("只读")
                }),
        ));

        // ---------- 底部折叠：手动命令与高级路径 ----------
        let adv_key = "set:agent:advanced";
        let adv_hover = self.hover_value(adv_key);
        let adv_header = h_flex()
            .id(adv_key)
            .items_center()
            .gap(px(6.))
            .min_h(px(34.))
            .px(px(3.))
            .rounded(px(CONTROL_RADIUS))
            .cursor_pointer()
            .hover(|d| d.bg(s.hover))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("set:agent:advanced", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.window_controls.agent.advanced_open = !this.window_controls.agent.advanced_open;
                cx.notify();
            }))
            .child(icon_el(
                if advanced_open {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                },
                13.,
                mix(s.text2, s.text_strong, adv_hover),
            ))
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(mix(s.text2, s.text_strong, adv_hover))
                    .child(crate::i18n::t("手动命令与高级路径")),
            );
        let mut content = v_flex()
            .gap(px(SECTION_GAP))
            .child(section(crate::i18n::t("Agent 技能"), &s, card_rows))
            .child(section(crate::i18n::t("权限与安全"), &s, security_rows))
            .child(adv_header);
        if advanced_open {
            let copy_cmd = self.agent_copy_button(
                &s,
                "set:agent:skill",
                crate::i18n::t("复制命令"),
                INSTALL_COMMAND.to_string(),
                crate::i18n::t("已复制 AI 技能安装指令"),
                cx,
            );
            let skill_row = setting_row_custom(
                &s,
                row_info_lines(
                    &s,
                    crate::i18n::t("安装 Fullfold 技能"),
                    [INSTALL_COMMAND.to_string()],
                ),
                copy_cmd,
            );
            let mut adv_rows = vec![skill_row];
            let cli_text = env
                .cli_path
                .as_ref()
                .map(|path| path.display().to_string());
            if let Some(path) = cli_text {
                let copy_path = self.agent_copy_button(
                    &s,
                    "set:agent:path",
                    crate::i18n::t("复制路径"),
                    path.clone(),
                    crate::i18n::t("已复制工具路径"),
                    cx,
                );
                adv_rows.push(setting_row_custom(
                    &s,
                    row_info_lines(&s, crate::i18n::t("工具路径"), [path]),
                    copy_path,
                ));
            } else {
                adv_rows.push(setting_row(
                    &s,
                    crate::i18n::t("工具路径"),
                    Some(crate::i18n::t("未检测到 fullfold-cli").into()),
                    div(),
                ));
            }
            content = content.child(group_rows(&s, adv_rows));
        }
        content
    }

    fn agent_copy_button(
        &mut self,
        s: &SettingsStyle,
        key: &'static str,
        label: &'static str,
        value: String,
        notice: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        small_button(s, key, label, self.hover_value(key))
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(key, if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
                this.show_notice(notice.into());
                cx.notify();
            }))
    }
}
