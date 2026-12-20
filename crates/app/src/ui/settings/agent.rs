//! Agent 授权与命令行检测相互独立，复制指令不执行安装。

use super::rows::*;
use super::*;

const INSTALL_COMMAND: &str = "npx skills add Lzjin426/fullfold -g -y";

fn detection_label(found: bool) -> &'static str {
    if found {
        crate::i18n::t("已检测到 fullfold-cli")
    } else {
        crate::i18n::t("未检测到 fullfold-cli")
    }
}

impl AppView {
    pub(super) fn render_settings_agent(&mut self, cx: &mut Context<Self>) -> Div {
        let s = SettingsStyle::dialog(self.palette.is_dark);
        let bin = self
            .cli_bin_cache
            .get_or_insert_with(find_fullfold_cli)
            .clone();
        let toggle = setting_row_clickable(
            &s,
            "set:agent:access",
            crate::i18n::t("允许 Agent 读写资料库"),
            Some(crate::i18n::t("通过 fullfold-cli 接入，仅向信任的工具开放。").into()),
            ink_switch(&s, self.settings.cli_enabled),
        )
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.set_cli_enabled(!this.settings.cli_enabled, cx);
        }));

        let recheck = "set:agent:recheck";
        let probe = ghost_button(
            &s,
            recheck,
            crate::i18n::t("重新检测"),
            self.hover_value(recheck),
        )
        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
            this.set_hover_target(recheck, if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            let bin = find_fullfold_cli();
            this.show_notice(detection_label(bin.is_some()).into());
            this.cli_bin_cache = Some(bin);
            cx.notify();
        }));
        let mut rows = vec![
            div().child(toggle),
            setting_row(
                &s,
                crate::i18n::t("命令行状态"),
                Some(detection_label(bin.is_some()).into()),
                probe,
            ),
        ];
        if let Some(bin) = bin {
            let path = bin.display().to_string();
            let copy = self.agent_copy_button(
                &s,
                "set:agent:path",
                crate::i18n::t("复制路径"),
                path.clone(),
                crate::i18n::t("已复制工具路径"),
                cx,
            );
            rows.push(setting_row(
                &s,
                crate::i18n::t("工具路径"),
                Some(path),
                copy,
            ));
        }
        let copy = self.agent_copy_button(
            &s,
            "set:agent:skill",
            crate::i18n::t("复制命令"),
            INSTALL_COMMAND.into(),
            crate::i18n::t("已复制 AI 技能安装指令"),
            cx,
        );
        let skill = v_flex()
            .py(px(9.))
            .gap(px(6.))
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.text)
                    .child(crate::i18n::t("安装 Fullfold 技能")),
            )
            .child(muted_note(
                &s,
                crate::i18n::t("在终端运行以下命令，让 Agent 了解如何使用 Fullfold。"),
            ))
            .child(
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(CONTROL_FONT_SIZE))
                            .text_color(s.text)
                            .child(INSTALL_COMMAND),
                    )
                    .child(copy),
            );
        v_flex()
            .gap(px(SECTION_GAP))
            .child(section(crate::i18n::t("本地资料库"), &s, rows))
            .child(
                v_flex()
                    .gap(px(7.))
                    .child(section(crate::i18n::t("Agent 技能"), &s, vec![skill]))
                    .child(muted_note(
                        &s,
                        crate::i18n::t("复制命令不会自动安装或开启访问。"),
                    )),
            )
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
