//! 冲突卡共享控件与左右对照段落（从 cloud_conflict.rs 拆出，保持单文件体量红线）。

use super::*;

pub(super) fn choice_button(
    p: &Palette,
    key: &'static str,
    kind: TextButtonKind,
    label: &str,
    icon: Option<IconName>,
    tip: &'static str,
    enabled: bool,
    hover: f32,
    cx: &mut Context<AppView>,
    on_click: impl Fn(&mut AppView, &ClickEvent, &mut Window, &mut Context<AppView>) + 'static,
) -> Stateful<Div> {
    let mut btn = crate::ui::widgets::text_button(p, key, kind, hover)
        .h(px(26.))
        .px(px(8.))
        .gap(px(4.))
        .rounded(px(RADIUS_CONTROL))
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .aria_label(tip.to_string())
        .child({
            let mut row = h_flex().items_center().gap(px(4.));
            if let Some(icon) = icon {
                row = row.child(icon_el(icon, 13., crate::ui::widgets::text_button_style(p, kind, hover).1));
            }
            row.child(label.to_string())
        });
    if enabled {
        btn = btn.cursor_pointer().on_hover(cx.listener(move |this, h: &bool, _, cx| {
            this.set_hover_target(key, if *h { 1. } else { 0. });
            if *h {
                this.tip_enter("cloud-conflict", key);
            } else {
                this.tip_leave("cloud-conflict", key);
            }
            cx.notify();
        }));
        btn = btn
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                this.tip_press("cloud-conflict", key);
                cx.notify();
            }))
            .on_click(cx.listener(on_click));
    } else {
        btn = btn.opacity(0.55);
    }
    btn
}

pub(super) fn passage_block(
    p: &Palette,
    window: &Window,
    change: &ConflictChangeView,
    ours: bool,
    very_narrow: bool,
    theirs_clock: &str,
) -> Div {
    let passage = if ours { &change.ours } else { &change.theirs };
    let source = if ours {
        format!("这台设备 · {}", local_device_name())
    } else if theirs_clock.trim().is_empty() {
        "另一台设备".to_string()
    } else {
        format!("另一台设备 · {}", theirs_clock.trim())
    };
    let mut box_ = v_flex()
        .flex_1()
        .min_w(px(0.))
        .px(px(12.))
        .pt(px(10.))
        .pb(px(11.));
    if !ours {
        if very_narrow {
            box_ = box_.border_t_1().border_color(p.divider);
        } else {
            box_ = box_.border_l_1().border_color(p.divider);
        }
    }
    let icon = if ours {
        IconName::Laptop
    } else {
        IconName::Monitor
    };
    box_.child(
        h_flex()
            .gap(px(5.))
            .items_center()
            .mb(px(4.))
            .text_size(px(11.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(p.text_secondary)
            .child(icon_el(icon, 14., p.text_secondary))
            .child(div().min_w(px(0.)).overflow_hidden().whitespace_nowrap().text_ellipsis().child(source)),
    )
    .child({
        let mut style = TextStyle::default();
        style.color = p.text;
        style.font_size = px(13.).into();
        style.line_height = relative(1.65);
        let (bg, fg) = if ours {
            cloud_mark_ours(p.is_dark)
        } else {
            cloud_mark_theirs(p.is_dark)
        };
        let highlights = passage.marks.iter().map(move |(start, end)| {
            (
                *start..*end,
                gpui_kit::HighlightStyle {
                    color: Some(fg),
                    background_color: Some(bg),
                    ..Default::default()
                },
            )
        });
        div().w_full().child(
            StyledText::new(passage.text.clone()).with_default_highlights(&style, highlights),
        )
    })
}

