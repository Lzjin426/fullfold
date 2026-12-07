//! 通用小部件与苹果/Resurf 级微阴影、胶囊原语。

use crate::palette::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::h_flex;
use gpui_kit::*;

pub(crate) fn icon_el(name: IconName, size: f32, color: Hsla) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(size))
        .text_color(color)
        .child(name)
}

pub(crate) fn sep(p: &Palette) -> Div {
    div().h(px(1.)).w_full().bg(p.divider).flex_shrink_0()
}

pub(crate) fn section_label(text: &str, p: &Palette) -> Div {
    div()
        .text_size(px(11.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.text_tertiary)
        .child(text.to_string())
}

pub(crate) fn pill(label: impl Into<String>, p: &Palette) -> Div {
    div()
        .h(px(24.))
        .px(px(9.))
        .rounded(px(crate::palette::RADIUS_PILL))
        .bg(p.subtle)
        .flex()
        .items_center()
        .gap(px(4.))
        .text_size(px(12.))
        .text_color(p.text_secondary)
        .child(label.into())
}

/// 轻量悬浮胶囊阴影（工具栏、底部浮岛用）。
pub(crate) fn pill_shadow(is_dark: bool) -> Vec<BoxShadow> {
    let (a1, a2) = if is_dark { (0.28, 0.36) } else { (0.04, 0.08) };
    vec![
        BoxShadow {
            color: hsla(0., 0., 0., a1),
            offset: point(px(0.), px(1.)),
            blur_radius: px(2.),
            spread_radius: px(0.),
            inset: false,
        },
        BoxShadow {
            color: hsla(0., 0., 0., a2),
            offset: point(px(0.), px(4.)),
            blur_radius: px(14.),
            spread_radius: px(0.),
            inset: false,
        },
    ]
}

/// 空间切换槽选中滑块的细腻投影（冻结方案 1）。
pub(crate) fn seg_thumb_shadow(is_dark: bool) -> Vec<BoxShadow> {
    if is_dark {
        vec![BoxShadow {
            color: hsla(0., 0., 0., 0.38),
            offset: point(px(0.), px(1.)),
            blur_radius: px(4.),
            spread_radius: px(0.),
            inset: false,
        }]
    } else {
        vec![
            BoxShadow {
                color: hsla(0., 0., 0., 0.12),
                offset: point(px(0.), px(1.)),
                blur_radius: px(3.),
                spread_radius: px(0.),
                inset: false,
            },
            BoxShadow {
                color: hsla(0., 0., 0., 0.08),
                offset: point(px(0.), px(0.5)),
                blur_radius: px(1.),
                spread_radius: px(0.),
                inset: false,
            },
        ]
    }
}

/// 空间切换槽凹槽的内阴影（冻结方案 1）。
pub(crate) fn seg_trough_shadow(is_dark: bool) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: if is_dark {
            hsla(0., 0., 0., 0.35)
        } else {
            hsla(0., 0., 0., 0.06)
        },
        offset: point(px(0.), px(1.)),
        blur_radius: px(2.),
        spread_radius: px(0.),
        inset: true,
    }]
}

/// 浮层 / 搜索框 / 对话框的大弥散阴影。
pub(crate) fn popup_shadow(is_dark: bool) -> Vec<BoxShadow> {
    let (a1, a2) = if is_dark { (0.35, 0.45) } else { (0.06, 0.14) };
    vec![
        BoxShadow {
            color: hsla(0., 0., 0., a1),
            offset: point(px(0.), px(2.)),
            blur_radius: px(6.),
            spread_radius: px(0.),
            inset: false,
        },
        BoxShadow {
            color: hsla(0., 0., 0., a2),
            offset: point(px(0.), px(12.)),
            blur_radius: px(36.),
            spread_radius: px(0.),
            inset: false,
        },
    ]
}

/// 正文浮动操作胶囊外壳的高度（px）；右键胶囊定位按它估算。
pub(crate) const ACTION_PILL_H: f32 = 36.0;

/// 正文浮动操作胶囊外壳（划词胶囊下层、正文右键「插入」胶囊共用）。
pub(crate) fn action_pill_shell(p: &Palette) -> Div {
    h_flex()
        .h(px(ACTION_PILL_H))
        .px(px(6.))
        .gap(px(4.))
        .rounded(px(crate::palette::RADIUS_CARD))
        .bg(p.raised)
        .border_1()
        .border_color(p.border)
        .shadow(popup_shadow(p.is_dark))
        .items_center()
}

/// 浮动操作胶囊里的「插入」按钮（图标 + 文字）；点击行为由调用方挂。
pub(crate) fn insert_action_button(id: &'static str, p: &Palette) -> Stateful<Div> {
    let hover_bg = p.hover;
    div()
        .id(id)
        .h(px(26.))
        .px(px(7.))
        .gap(px(4.))
        .rounded(px(7.))
        .hover(move |s| s.bg(hover_bg))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .child(icon_el(IconName::Plus, 13.5, p.text))
        .child(div().text_size(px(12.)).text_color(p.text).child("插入"))
}

/// 统一的悬浮液态玻璃胶囊容器（外层 32px 高、圆角 16px、内边距 2px；内部按钮绝对无外边框）。
pub(crate) fn pill_group(p: &Palette) -> Div {
    h_flex()
        .h(px(32.))
        .p(px(2.))
        .gap(px(2.))
        .rounded(px(crate::palette::RADIUS_PILL))
        .bg(crate::palette::glass_pill(p))
        .border_1()
        .border_color(p.border)
        .items_center()
        .shadow(pill_shadow(p.is_dark))
}

/// Finder 风格自然排序比较（`Chapter 2` 排在 `Chapter 10` 前面）。
pub(crate) fn nat_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let mut ai = a.chars().peekable();
    let mut bi = b.chars().peekable();
    loop {
        match (ai.peek(), bi.peek()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(&ac), Some(&bc)) if ac.is_ascii_digit() && bc.is_ascii_digit() => {
                let mut an = String::new();
                while let Some(&c) = ai.peek() {
                    if c.is_ascii_digit() {
                        an.push(c);
                        ai.next();
                    } else {
                        break;
                    }
                }
                let mut bn = String::new();
                while let Some(&c) = bi.peek() {
                    if c.is_ascii_digit() {
                        bn.push(c);
                        bi.next();
                    } else {
                        break;
                    }
                }
                let at = an.trim_start_matches('0');
                let bt = bn.trim_start_matches('0');
                let cmp = at
                    .len()
                    .cmp(&bt.len())
                    .then_with(|| at.cmp(bt))
                    .then_with(|| an.len().cmp(&bn.len()));
                if cmp != Ordering::Equal {
                    return cmp;
                }
            }
            (Some(_), Some(_)) => {
                let ac = ai.next().unwrap();
                let bc = bi.next().unwrap();
                let cmp = ac.to_lowercase().cmp(bc.to_lowercase());
                if cmp != Ordering::Equal {
                    return cmp;
                }
            }
        }
    }
}

/// 视频时长文本：不足一小时 `m:ss`，否则 `h:mm:ss`。
pub(crate) fn format_duration(ms: u64) -> String {
    let total = ms / 1000;
    let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::{format_duration, nat_cmp};

    #[test]
    fn duration_text_switches_to_hours() {
        assert_eq!(format_duration(0), "0:00");
        assert_eq!(format_duration(65_400), "1:05");
        assert_eq!(format_duration(3_725_000), "1:02:05");
    }

    #[test]
    fn natural_sort_orders_numbers_like_finder() {
        let mut names = vec!["Chapter 10", "Chapter 2", "Chapter 1", "chapter 3"];
        names.sort_by(|a, b| nat_cmp(a, b));
        assert_eq!(names, vec!["Chapter 1", "Chapter 2", "chapter 3", "Chapter 10"]);
    }
}
