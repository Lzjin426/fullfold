//! Search panel rendering.

use super::*;

impl AppView {
    /// 面板渲染：遮罩 + 居中浮层；None 表示未打开。
    pub fn render_search_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let p = self.palette;
        let panel = self.navigation.search_panel.as_ref()?;
        let prog = panel.anim.value.clamp(0.0, 1.0);
        let frame = overlay_frame(prog);
        // 空态判定与作用域芯片取「当前输入」的实时解析，不等去抖后的查询快照，避免闪回提示。
        let (scope, live_text) = parse_panel_query(&panel.query);
        let query_text = live_text.trim().to_string();
        let has_text = !query_text.is_empty();
        let rows = panel.flat_rows();
        let selected = panel.selected.min(rows.saturating_sub(1));
        let title_len = panel.title_shown();
        let body_len = panel.body_shown();
        let title_total = panel.title_total;
        let body_total = panel.body_total;
        let error = panel.error.clone();
        let recents = self.navigation.panel_recents.clone();
        let input = panel.input.clone();
        let ime = panel.ime_key_consumed.clone();
        let mut base_style = window.text_style();
        base_style.color = p.text;
        let accent = p.accent;
        let text_color = p.text;
        let width = 560.0f32.min((self.viewport_w - 48.0).max(320.0));
        let panel_left = ((self.viewport_w - width) * 0.5).max(12.0);
        let panel_top = 88.0 + frame.translate_y;
        let max_body_h = (self.viewport_h - 240.0).max(160.0);

        let mut body = v_flex().w_full().min_w(px(0.));

        if error.is_none() && !has_text {
            // 空态：会话内最近搜索；没有记录时给安静的两行提示。
            if recents.is_empty() {
                body = body
                    .child(
                        div()
                            .px(px(16.))
                            .pt(px(10.))
                            .text_size(px(12.5))
                            .text_color(p.text_secondary)
                            .child("输入关键词，搜索标题与正文。"),
                    )
                    .child(
                        div()
                            .px(px(16.))
                            .pt(px(4.))
                            .pb(px(12.))
                            .text_size(px(11.5))
                            .text_color(p.text_tertiary)
                            .child("前缀「图:」只看图像，「集:」只看剪藏。"),
                    );
            } else {
                body = body.child(group_header("最近搜索", None, &p));
                for (ix, recent) in recents.iter().enumerate() {
                    let key = format!("sp:recent:{ix}");
                    let hover = self.hover_value(&key);
                    let value = recent.clone();
                    body = body.child(
                        h_flex()
                            .id(key.clone())
                            .mx(px(6.))
                            .px(px(10.))
                            .h(px(32.))
                            .gap(px(10.))
                            .rounded(px(8.))
                            .bg(alpha_mul(p.hover, hover))
                            .items_center()
                            .cursor_pointer()
                            .child(icon_el(IconName::Search, 13., p.text_tertiary))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .text_size(px(12.5))
                                    .text_color(p.text_secondary)
                                    .text_ellipsis()
                                    .child(recent.clone()),
                            )
                            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                this.set_hover_target(&key, if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.search_panel_set_query(&value, window, cx);
                            })),
                    );
                }
                body = body.child(div().h(px(8.)));
            }
        } else if error.is_none() && query_text != panel.queried_text {
            body = body.child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .text_size(px(12.))
                    .text_color(p.text_tertiary)
                    .child("搜索中…"),
            );
        } else if error.is_none() && title_len + body_len == 0 {
            body = body
                .child(
                    div()
                        .px(px(16.))
                        .pt(px(14.))
                        .text_size(px(13.))
                        .text_color(p.text_secondary)
                        .child(format!("没有找到“{query_text}”")),
                )
                .child(
                    div()
                        .px(px(16.))
                        .pt(px(4.))
                        .pb(px(14.))
                        .text_size(px(11.5))
                        .text_color(p.text_tertiary)
                        .child("换个关键词，或试试更长、更具体的词；已有条件条上的筛选也会影响就地结果。"),
                );
        } else if let Some(err) = &error {
            body = body.child(
                div()
                    .px(px(16.))
                    .py(px(14.))
                    .text_size(px(12.5))
                    .text_color(p.text_secondary)
                    .child(format!("搜索暂不可用：{err}")),
            );
        } else {
            let mut flat = 0usize;
            if title_len > 0 {
                body = body.child(group_header("标题命中", Some(title_total), &p));
                for (ix, item) in panel.title_hits.iter().take(title_len).enumerate() {
                    let row_key = format!("sp:hit:{ix}");
                    let row = panel_row(
                        &p,
                        &base_style,
                        &row_key,
                        item,
                        &query_text,
                        selected == flat,
                        self.hover_value(&row_key),
                        accent,
                        text_color,
                    );
                    let row = row.on_hover(cx.listener({
                        let key = format!("sp:hit:{ix}");
                        move |this, h: &bool, _, cx| {
                            this.set_hover_target(&key, if *h { 1. } else { 0. });
                            cx.notify();
                        }
                    }));
                    let flat_hit = flat;
                    let row = row.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.panel_open_hit(flat_hit, window, cx);
                    }));
                    body = body.child(row);
                    flat += 1;
                }
            }
            if body_len > 0 {
                body = body.child(group_header("正文命中", Some(body_total), &p));
                for (ix, hit) in panel.body_hits.iter().take(body_len).enumerate() {
                    let flat_hit = flat;
                    let body_key = format!("sp:body:{ix}");
                    let row = panel_body_row(
                        &p,
                        &base_style,
                        &body_key,
                        hit,
                        selected == flat_hit,
                        self.hover_value(&body_key),
                        accent,
                        text_color,
                    );
                    let row = row.on_hover(cx.listener({
                        let key = format!("sp:body:{ix}");
                        move |this, h: &bool, _, cx| {
                            this.set_hover_target(&key, if *h { 1. } else { 0. });
                            cx.notify();
                        }
                    }));
                    let row = row.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.panel_open_hit(flat_hit, window, cx);
                    }));
                    body = body.child(row);
                    flat += 1;
                }
            }
            // 末行「查看全部」：落到就地过滤。
            {
                let key = "sp:view-all".to_string();
                let hover = self.hover_value(&key);
                let is_sel = selected == title_len + body_len;
                let dest = match scope {
                    PanelScope::All => "在当前列表继续筛选",
                    PanelScope::Images => "在图像中继续筛选",
                    PanelScope::Clips => "在剪藏中继续筛选",
                };
                body = body.child(div().mx(px(6.)).my(px(3.)).h(px(1.)).bg(p.divider));
                body = body.child(
                    h_flex()
                        .id(key.clone())
                        .mx(px(6.))
                        .px(px(10.))
                        .h(px(34.))
                        .gap(px(10.))
                        .rounded(px(8.))
                        .bg(if is_sel {
                            alpha_mul(p.hover, 1.0)
                        } else {
                            alpha_mul(p.hover, hover)
                        })
                        .items_center()
                        .cursor_pointer()
                        .child(icon_el(IconName::ListFilter, 13., p.text_secondary))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px(12.5))
                                .text_color(p.text_secondary)
                                .text_ellipsis()
                                .child("查看全部结果"),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(p.text_tertiary)
                                .child(dest),
                        )
                        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                            this.set_hover_target("sp:view-all", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.panel_view_all_click(window, cx);
                        })),
                );
                body = body.child(div().h(px(6.)));
            }
        }

        // 输入行。
        let scope_chip = scope.label().map(|label| {
            div()
                .flex_shrink_0()
                .px(px(7.))
                .h(px(18.))
                .rounded(px(9.))
                .bg(p.accent_soft)
                .flex()
                .items_center()
                .text_size(px(10.5))
                .text_color(p.accent)
                .child(label)
        });
        let header = h_flex()
            .h(px(50.))
            .px(px(14.))
            .gap(px(10.))
            .items_center()
            .border_b_1()
            .border_color(alpha_mul(p.divider, 0.7))
            .child(icon_el(IconName::Search, 15., p.accent))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .h_full()
                    .flex()
                    .items_center()
                    .child(Input::new(&input).appearance(false)),
            )
            .children(scope_chip)
            .child(
                div()
                    .flex_shrink_0()
                    .px(px(5.))
                    .h(px(18.))
                    .rounded(px(4.))
                    .bg(p.subtle)
                    .flex()
                    .items_center()
                    .text_size(px(10.))
                    .text_color(p.text_tertiary)
                    .child("Esc"),
            );

        let footer = h_flex()
            .h(px(30.))
            .px(px(14.))
            .gap(px(12.))
            .items_center()
            .border_t_1()
            .border_color(alpha_mul(p.divider, 0.7))
            .text_size(px(10.5))
            .text_color(p.text_tertiary)
            .child("↑↓ 选择")
            .child("Enter 打开")
            .child("图: / 集: 限定空间");

        let shell = v_flex()
            .absolute()
            .left(px(panel_left))
            .top(px(panel_top))
            .w(px(width))
            .max_h(px((self.viewport_h - 96.0).max(220.0)))
            .rounded(px(RADIUS_DIALOG))
            .overflow_hidden()
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark))
            .occlude()
            .opacity(frame.alpha)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .capture_action::<Escape>({
                let input = input.clone();
                let consumed = ime.clone();
                move |_, _, cx| {
                    if input.read(cx).is_composing() {
                        consumed.set(true);
                    }
                }
            })
            .capture_action::<Enter>({
                let input = input.clone();
                let consumed = ime.clone();
                move |_, _, cx| {
                    if input.read(cx).is_composing() {
                        consumed.set(true);
                    }
                }
            })
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if this.handle_search_panel_key(ev, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(header)
            .child(
                v_flex()
                    .w_full()
                    .max_h(px(max_body_h))
                    .overflow_y_scrollbar()
                    .child(body),
            )
            .child(footer);

        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_move(|_, _, cx| cx.stop_propagation())
                .bg(hsla(0., 0., 0., if p.is_dark { 0.44 } else { 0.20 } * prog))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        this.close_search_panel(window, cx);
                    }),
                )
                .child(shell),
        )
    }

}

fn group_header(label: &str, count: Option<usize>, p: &crate::palette::Palette) -> Div {
    let mut row = h_flex()
        .h(px(26.))
        .px(px(16.))
        .gap(px(6.))
        .items_center()
        .text_size(px(10.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.text_tertiary)
        .child(label.to_string());
    if let Some(count) = count {
        row = row.child(format!("· {count}"));
    }
    row
}

#[allow(clippy::too_many_arguments)]
fn panel_row(
    p: &crate::palette::Palette,
    base_style: &TextStyle,
    id: &str,
    item: &ItemSummary,
    query: &str,
    selected: bool,
    hover: f32,
    accent: Hsla,
    text_color: Hsla,
) -> Stateful<Div> {
    let is_image = item.kind == ItemKind::Image;
    let icon = if is_image {
        IconName::Images
    } else {
        IconName::BookOpen
    };
    let spans = title_highlight_spans(&item.title, query);
    let highlights = spans.into_iter().map(|(b, e)| {
        (
            b..e,
            HighlightStyle {
                color: Some(accent),
                font_weight: Some(FontWeight::MEDIUM),
                ..Default::default()
            },
        )
    });
    let title = StyledText::new(item.title.clone())
        .with_default_highlights(base_style, highlights);
    let meta = if is_image {
        format!("{}×{}", item.width, item.height)
    } else {
        crate::site_name(item.source_url.as_deref()).unwrap_or_default()
    };
    h_flex()
        .id(id.to_string())
        .mx(px(6.))
        .px(px(10.))
        .h(px(34.))
        .gap(px(10.))
        .rounded(px(8.))
        .bg(if selected {
            alpha_mul(p.hover, 1.0)
        } else if hover > 0.001 {
            alpha_mul(p.hover, hover * 0.75)
        } else {
            crate::palette::transparent()
        })
        .items_center()
        .cursor_pointer()
        .child(icon_el(
            icon,
            13.,
            if selected { p.accent } else { p.text_tertiary },
        ))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .overflow_hidden()
                .text_size(px(12.5))
                .text_color(text_color)
                .line_height(relative(metrics::LH_BODY))
                .text_ellipsis()
                .child(title),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(10.5))
                .text_color(p.text_tertiary)
                .child(meta),
        )
}

/// 拆正文摘要：返回去掉标记的文本与命中词的字节区间。
pub fn split_snippet(snippet: &str) -> (String, Vec<(usize, usize)>) {
    let mut text = String::with_capacity(snippet.len());
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for piece in snippet.split('\u{1}') {
        if let Some(end) = piece.find('\u{2}') {
            let start = text.len();
            text.push_str(&piece[..end]);
            spans.push((start, text.len()));
            text.push_str(&piece[end + '\u{2}'.len_utf8()..]);
        } else {
            text.push_str(piece);
        }
    }
    (text, spans)
}

/// 正文命中行：标题 + 摘要（命中词描色打底），点击打开文章并定位。
fn panel_body_row(
    p: &crate::palette::Palette,
    base_style: &TextStyle,
    id: &str,
    hit: &BodyHit,
    selected: bool,
    hover: f32,
    accent: Hsla,
    text_color: Hsla,
) -> Stateful<Div> {
    let title_style = TextStyle {
        color: text_color,
        ..base_style.clone()
    };
    let title = StyledText::new(hit.title.clone()).with_default_highlights(&title_style, []);
    let (snippet, spans) = split_snippet(&hit.snippet);
    let mut snippet_style = TextStyle {
        color: p.text_secondary,
        ..base_style.clone()
    };
    snippet_style.font_size = px(11.5).into();
    let highlights = spans.into_iter().map(|(b, e)| {
        (
            b..e,
            HighlightStyle {
                color: Some(p.text),
                background_color: Some(alpha_mul(accent, 0.16)),
                font_weight: Some(FontWeight::MEDIUM),
                ..Default::default()
            },
        )
    });
    let snippet = StyledText::new(snippet).with_default_highlights(&snippet_style, highlights);
    v_flex()
        .id(id.to_string())
        .mx(px(6.))
        .px(px(10.))
        .py(px(6.))
        .gap(px(2.))
        .rounded(px(8.))
        .bg(if selected {
            alpha_mul(p.hover, 1.0)
        } else if hover > 0.001 {
            alpha_mul(p.hover, hover * 0.75)
        } else {
            crate::palette::transparent()
        })
        .cursor_pointer()
        .child(
            h_flex()
                .gap(px(10.))
                .items_center()
                .child(icon_el(
                    IconName::BookOpen,
                    13.,
                    if selected { p.accent } else { p.text_tertiary },
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .text_size(px(12.5))
                        .text_color(text_color)
                        .line_height(relative(metrics::LH_BODY))
                        .text_ellipsis()
                        .child(title),
                ),
        )
        .child(
            div()
                .pl(px(23.))
                .w_full()
                .min_w(px(0.))
                .overflow_hidden()
                .text_size(px(11.5))
                .text_color(p.text_secondary)
                .line_height(relative(1.45))
                .line_clamp(2)
                .child(snippet),
        )
}
