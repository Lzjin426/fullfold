//! 云同步设置页内共享的小组合件（字段行、结果行、提示段、记录时间人话）。

use super::*;
use gpui_kit::component::input::{Input, InputState};

/// 页面/表单介绍语（原型 `.intro`：12.5px 次文字，下方 17px）。
pub(super) fn cloud_intro(s: &SettingsStyle, text: &str) -> Div {
    div()
        .mb(px(17.))
        .text_size(px(12.5))
        .line_height(relative(1.45))
        .text_color(s.text2)
        .child(text.to_string())
}

/// 多行说明（原型 `.note`：11.5px 次文字，行高 1.45）。
pub(super) fn cloud_note_lines(s: &SettingsStyle, lines: &[&str]) -> Div {
    let mut col = v_flex().gap(px(1.));
    for line in lines {
        col = col.child(
            div()
                .text_size(px(11.5))
                .line_height(relative(1.45))
                .text_color(s.text2)
                .child((*line).to_string()),
        );
    }
    col
}

/// 分组卡片内的可折行提示（11.5px 次文字，足够窄时换行不截断）。
pub(super) fn cloud_hint_line(s: &SettingsStyle, text: &str) -> Div {
    div()
        .w_full()
        .min_w(px(0.))
        .whitespace_normal()
        .text_size(px(11.5))
        .line_height(relative(1.45))
        .text_color(s.text2)
        .child(text.to_string())
}

/// 分组卡片内的帮助行：与输入列对齐（标签 116px + 间距 8px），放提示文字与/或外链按钮。
pub(super) fn cloud_help_row(
    s: &SettingsStyle,
    hint: Option<&str>,
    action: Option<AnyElement>,
) -> Div {
    let mut body = v_flex().w_full().min_w(px(0.)).gap(px(8.));
    if let Some(hint) = hint {
        body = body.child(cloud_hint_line(s, hint));
    }
    if let Some(action) = action {
        body = body.child(
            h_flex()
                .w_full()
                .min_w(px(0.))
                .items_center()
                .flex_wrap()
                .gap(px(8.))
                .child(action),
        );
    }
    h_flex()
        .w_full()
        .min_w(px(0.))
        .items_start()
        .pt(px(11.))
        .pb(px(12.))
        .child(div().w(px(116.)).flex_shrink_0())
        .child(div().w(px(8.)).flex_shrink_0())
        .child(body)
}

/// 帮助外链按钮（次按钮轻描边 + 外链图标）：点击统一发送 `Job::OpenUrl` 交由系统默认浏览器打开。
pub(super) fn cloud_help_link_button(
    s: &SettingsStyle,
    key: &'static str,
    link: CloudHelpLink,
    hover: f32,
    cx: &mut Context<AppView>,
) -> Stateful<Div> {
    let fg = crate::palette::mix(s.text2, s.text_strong, hover);
    button_shell(s, key, SettingsButtonKind::Secondary, hover, true)
        .text_size(px(12.))
        .gap(px(5.))
        .child(icon_el(IconName::ExternalLink, 11.5, fg))
        .child(link.label)
        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
            this.set_hover_target(key, if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            this.bg
                .send(crate::state::cloud_sync::help_link_job(link.url));
            cx.notify();
        }))
}

/// 分组卡片内的一行字段：固定 116px 标签 + 无底输入壳 + 可选尾部控件。
pub(super) fn cloud_field_row(
    s: &SettingsStyle,
    label: &str,
    input: Entity<InputState>,
    trailing: Option<AnyElement>,
) -> Div {
    let row = h_flex()
        .w_full()
        .min_w(px(0.))
        .min_h(px(44.))
        .items_center()
        .gap(px(8.))
        .child(
            div()
                .w(px(116.))
                .flex_shrink_0()
                .text_size(px(12.))
                .text_color(s.text2)
                .child(label.to_string()),
        )
        .child(
            inline_field_shell(s).child(Input::new(&input).appearance(false)),
        );
    match trailing {
        Some(trailing) => row.child(trailing),
        None => row,
    }
}

/// 表单结果行（原型 `.result`：最小高 34px，失败警示色，成功绿色带勾）。
pub(super) fn cloud_feedback_row(s: &SettingsStyle, feedback: Option<FormFeedback>) -> Div {
    match feedback {
        None => h_flex().min_h(px(34.)),
        Some(feedback) => {
            let (color, ok) = match feedback.kind {
                FormFeedbackKind::Busy => (s.text2, false),
                FormFeedbackKind::Ok => (ok_text(s), true),
                FormFeedbackKind::Fail => (s.warn_text, false),
            };
            let row = h_flex()
                .min_h(px(34.))
                .items_center()
                .gap(px(6.))
                .text_size(px(12.))
                .text_color(color);
            let row = if ok {
                row.child(icon_el(IconName::CircleCheck, 14., color))
            } else {
                row
            };
            row.child(feedback.text)
        }
    }
}

/// 主操作栏分隔线 + 按钮行（原型 `.actionbar`：上边 1px 线 + 顶部 14px 留白）。
pub(super) fn cloud_actionbar(s: &SettingsStyle, buttons: Vec<AnyElement>) -> Div {
    v_flex()
        .mt(px(5.))
        .child(div().h(px(1.)).w_full().bg(s.divider))
        .child(
            h_flex()
                .w_full()
                .items_center()
                .gap(px(8.))
                .pt(px(14.))
                .child(div().flex_1())
                .children(buttons),
        )
}

/// 运行态/原型通用按钮：启用时绑定悬停反馈与点击，禁用时保持视觉禁用且不响应。
pub(super) fn cloud_button(
    s: &SettingsStyle,
    key: &str,
    label: &str,
    kind: SettingsButtonKind,
    enabled: bool,
    hover: f32,
    on_click: impl Fn(&mut AppView, &ClickEvent, &mut Window, &mut Context<AppView>) + 'static,
    cx: &mut Context<AppView>,
) -> Stateful<Div> {
    let mut btn = button_shell(s, key, kind, hover, enabled).child(label.to_string());
    if enabled {
        let hover_key = key.to_string();
        btn = btn.on_hover(cx.listener(move |this, h: &bool, _, cx| {
            this.set_hover_target(&hover_key, if *h { 1. } else { 0. });
            cx.notify();
        }));
        btn = btn.on_click(cx.listener(on_click));
    }
    btn
}

/// 连接类型的原型展示名称（当前存储标题）。
pub(super) fn cloud_provider_name(kind: crate::state::cloud_sync::CloudBackendKind) -> &'static str {
    use crate::state::cloud_sync::CloudBackendKind;
    match kind {
        CloudBackendKind::S3 => "S3 兼容对象存储",
        CloudBackendKind::WebDav => "WebDAV",
        CloudBackendKind::SelfHosted => "Cloudflare 自部署",
    }
}

/// 同步记录时间人话：刚刚 / N 分钟前 / 今天 HH:MM / MM-DD HH:MM。
pub(crate) fn format_sync_time(at_ms: i64, now_ms: i64) -> String {
    use chrono::{Local, TimeZone};
    let diff = now_ms.saturating_sub(at_ms);
    if diff >= 0 && diff < 60_000 {
        return "刚刚".to_string();
    }
    let Some(at) = Local.timestamp_millis_opt(at_ms).single() else {
        return String::new();
    };
    let same_day = Local
        .timestamp_millis_opt(now_ms)
        .single()
        .is_some_and(|now| now.date_naive() == at.date_naive());
    if same_day {
        at.format("%H:%M").to_string()
    } else {
        at.format("%m-%d %H:%M").to_string()
    }
}
