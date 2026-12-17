//! Search panel rendering.
//!
//! 对齐 `fullfold-search-oil-pro-v1.html`：540px 同心大圆角浮层、52px 纯净顶栏、
//! 空态自动收成单行；只有存在命中时才展开结果列表与极简底栏。

use super::*;
use crate::ui::search_panel::model::search_panel_geometry;
use gpui_kit::component::input::{IndentInline, OutdentInline};
use gpui_kit::prelude::FluentBuilder;

/// 浮层统一大圆角；与顶栏、结果行形成递进层级。
const SPOTLIGHT_RADIUS: f32 = 15.0;
/// 顶行输入栏高度：空态就是这个高度，下面不渲染任何空白区。
const SPOTLIGHT_HEADER_H: f32 = 52.0;
/// 结果行 / 悬停高亮圆角。
const RESULT_ROW_RADIUS: f32 = 9.0;
/// 缩略图与文档小图标边长。
const RESULT_ICON_SIZE: f32 = 30.0;
/// 缩略图圆角。
const RESULT_ICON_RADIUS: f32 = 6.0;

impl AppView {
    /// 面板渲染：遮罩 + 居中浮层；None 表示未打开。
    pub fn render_search_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let p = self.palette;
        let image_cache = self.library.image_cache.clone();
        let panel = self.navigation.search_panel.as_ref()?;
        let prog = panel.anim.value.clamp(0.0, 1.0);
        let frame = overlay_frame(prog);
        // 空态判定与范围开关取「当前输入」的实时解析，不等去抖后的查询快照。
        let (scope, live_text) = effective_panel_query(&panel.query, panel.scope);
        let query_text = live_text.trim().to_string();
        let has_text = !query_text.is_empty();
        let raw_has_text = !panel.query.trim().is_empty();
        let searching = has_text && query_text != panel.queried_text;
        let error = panel.error.clone();
        let title_hits = panel.title_hits.clone();
        let title_shown = panel.title_shown();
        let body_hits = panel.body_hits.clone();
        let body_shown = panel.body_shown();
        let order = panel.ordered_title_indices();
        let selected = panel.selected.min(panel.flat_rows().saturating_sub(1));
        let input = panel.input.clone();
        let ime = panel.ime_key_consumed.clone();
        let view = panel_view_state_with_external(
            has_text, searching, panel.external_pending, error.is_some(),
            title_shown + body_shown,
        );

        let mut base_style = window.text_style();
        base_style.color = p.text;
        let accent = p.accent;
        let text_color = p.text;
        // 固定顶部锚点向下生长：输入、结果 0↔多、Tab 换范围时输入框与顶栏 X/Y 零跳变。
        let geo = search_panel_geometry(self.viewport_w, self.viewport_h);
        let width = geo.width;
        let panel_left = geo.left;
        let panel_top = geo.top;
        let body_max_h = geo.body_max_h;

        let body: Option<Div> = match view {
            PanelViewState::Empty => None,
            PanelViewState::Searching => Some(spotlight_message(crate::i18n::t("搜索中…").into(), p.text_tertiary)),
            PanelViewState::NoResults => Some(spotlight_message(
                crate::i18n::tf("未找到「{query_text}」", &[("query_text", format!("{}", query_text))]),
                p.text_tertiary,
            )),
            PanelViewState::Error => Some(spotlight_message(
                crate::i18n::tf("搜索暂不可用：{}", &[("0", format!("{}", error.as_deref().unwrap_or(crate::i18n::t("未知错误"))))]),
                p.text_secondary,
            )),
            PanelViewState::Results => Some(self.search_results_body(
                &p,
                &base_style,
                &query_text,
                &title_hits,
                &body_hits,
                &order,
                title_shown,
                body_shown,
                selected,
                text_color,
                accent,
                cx,
            )),
        };

        // 输入行：放大镜 + 极简输入框 + 轻量清除 + 无槽范围开关。
        let clear_hover = self.hover_value("sp:clear");
        let clear = raw_has_text.then(|| {
            div()
                .id("sp:clear")
                .w(px(20.))
                .h(px(20.))
                .flex_shrink_0()
                .rounded(px(10.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .bg(if clear_hover > 0.001 {
                    alpha_mul(p.hover, clear_hover)
                } else {
                    p.subtle
                })
                .child(icon_el(
                    IconName::X,
                    11.,
                    mix(p.text_tertiary, p.text, clear_hover),
                ))
                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                    this.set_hover_target("sp:clear", if *hovered { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.clear_search_panel_query(window, cx);
                }))
        });

        let mut scopes = h_flex().flex_shrink_0().gap(px(2.)).items_center();
        for target in [PanelScope::All, PanelScope::Images, PanelScope::Clips] {
            let key = match target {
                PanelScope::All => "sp:scope:all",
                PanelScope::Images => "sp:scope:images",
                PanelScope::Clips => "sp:scope:clips",
            };
            let hover = self.hover_value(key);
            let active = scope == target;
            scopes = scopes.child(
                div()
                    .id(key)
                    .h(px(24.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if active {
                        p.accent
                    } else {
                        mix(p.text_tertiary, p.text, hover)
                    })
                    .bg(if active {
                        p.accent_soft
                    } else {
                        alpha_mul(p.hover, hover)
                    })
                    .child(target.label())
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        this.set_hover_target(key, if *hovered { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.set_search_panel_scope(target, window, cx);
                    })),
            );
        }

        let header = h_flex()
            .flex_shrink_0()
            .h(px(SPOTLIGHT_HEADER_H))
            .pl(px(16.))
            .pr(px(14.))
            .gap(px(10.))
            .items_center()
            .child(icon_el(IconName::Search, 16., p.text_tertiary))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .h_full()
                    .flex()
                    .items_center()
                    .child(
                        Input::new(&input)
                            .appearance(false)
                            .px(px(0.))
                            .text_size(px(15.)),
                    ),
            )
            .children(clear)
            .child(scopes);

        let footer =
            (view == PanelViewState::Results).then(|| self.search_footer(&p, scope, accent, cx));

        let mut shell = v_flex()
            .absolute()
            .left(px(panel_left))
            .top(px(panel_top))
            .w(px(width))
            .max_h(px(geo.max_h))
            .rounded(px(SPOTLIGHT_RADIUS))
            .overflow_hidden()
            .bg(p.raised)
            .border_1()
            .border_color(alpha_mul(p.border, 0.85))
            .shadow(popup_shadow(p.is_dark))
            .occlude()
            // 搜索结果的 30px 缩略图统一走有界图片缓存，杜绝绕过主缓存池常驻全局资产缓存。
            .image_cache(image_cache)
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
            // Input 把 Tab / Shift+Tab 绑成 IndentInline / OutdentInline（单行输入会
            // 冒泡给 Root 的焦点切换）；先在捕获阶段收编为范围循环并锁住输入框焦点。
            .capture_action::<IndentInline>(cx.listener(|this, _: &IndentInline, window, cx| {
                if this.handle_search_panel_tab(1, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action::<OutdentInline>(cx.listener(|this, _: &OutdentInline, window, cx| {
                if this.handle_search_panel_tab(-1, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if this.handle_search_panel_key(ev, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(header);

        if let Some(body) = body {
            shell = shell.child(
                v_flex()
                    .w_full()
                    .max_h(px(body_max_h))
                    .overflow_y_scrollbar()
                    .border_t_1()
                    .border_color(alpha_mul(p.divider, 0.8))
                    .child(body),
            );
        }
        if let Some(footer) = footer {
            shell = shell.child(footer);
        }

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

    /// 结果列表：图像命中在前、剪藏命中（含正文摘要）在后，行高紧凑可滚动。
    #[allow(clippy::too_many_arguments)]
    fn search_results_body(
        &mut self,
        p: &crate::palette::Palette,
        base_style: &TextStyle,
        query: &str,
        title_hits: &[ItemSummary],
        body_hits: &[BodyHit],
        order: &[usize],
        title_shown: usize,
        body_shown: usize,
        selected: usize,
        text_color: Hsla,
        accent: Hsla,
        cx: &mut Context<Self>,
    ) -> Div {
        let thumb_paths: Vec<Option<PathBuf>> = title_hits
            .iter()
            .take(title_shown)
            .map(|item| {
                if item.kind == ItemKind::Image {
                    if item.origin.is_some() {
                        self.external_thumb_for(item, 256)
                    } else {
                        self.thumb_for(&item.id, 256)
                    }
                } else {
                    None
                }
            })
            .collect();
        let image_count = order
            .iter()
            .take_while(|&&ix| title_hits[ix].kind == ItemKind::Image)
            .count();

        let mut list = v_flex().w_full().px(px(6.)).py(px(5.));
        if image_count > 0 {
            list = list.child(group_header(crate::i18n::t("图像"), image_count, p));
        }
        for (flat, &ix) in order.iter().enumerate() {
            if flat == image_count && order.len() > image_count {
                let clip_count = order.len() - image_count + body_shown;
                list = list.child(group_header(crate::i18n::t("剪藏"), clip_count, p));
            }
            let key = format!("sp:row:{flat}");
            let hover = self.hover_value(&key);
            let item = &title_hits[ix];
            let row = item_row(
                p,
                base_style,
                &key,
                item,
                thumb_paths[ix].as_deref(),
                query,
                selected == flat,
                hover,
                text_color,
                accent,
            );
            let row = row.on_hover(cx.listener({
                let key = key.clone();
                move |this, hovered: &bool, _, cx| {
                    this.set_hover_target(&key, if *hovered { 1. } else { 0. });
                    cx.notify();
                }
            }));
            let row = row.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.panel_open_hit(flat, window, cx);
            }));
            list = list.child(row);
        }
        if body_shown > 0 && order.len() == image_count {
            list = list.child(group_header(crate::i18n::t("剪藏"), body_shown, p));
        }
        for (ix, hit) in body_hits.iter().take(body_shown).enumerate() {
            let flat = order.len() + ix;
            let key = format!("sp:row:{flat}");
            let hover = self.hover_value(&key);
            let row = body_row(
                p,
                base_style,
                &key,
                hit,
                query,
                selected == flat,
                hover,
                text_color,
                accent,
            );
            let row = row.on_hover(cx.listener({
                let key = key.clone();
                move |this, hovered: &bool, _, cx| {
                    this.set_hover_target(&key, if *hovered { 1. } else { 0. });
                    cx.notify();
                }
            }));
            let row = row.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.panel_open_hit(flat, window, cx);
            }));
            list = list.child(row);
        }
        list
    }

    /// 极简底栏：仅在有结果时出现，只留键帽与「筛选全部」。
    fn search_footer(
        &mut self,
        p: &crate::palette::Palette,
        scope: PanelScope,
        accent: Hsla,
        cx: &mut Context<Self>,
    ) -> Div {
        let keycap = |label: &str| {
            div()
                .h(px(17.))
                .min_w(px(18.))
                .px(px(4.))
                .rounded(px(4.))
                .bg(p.subtle)
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(10.))
                .text_color(p.text_secondary)
                .child(label.to_string())
        };
        let enter_key = div()
            .h(px(17.))
            .min_w(px(18.))
            .px(px(4.))
            .rounded(px(4.))
            .bg(p.subtle)
            .flex()
            .items_center()
            .justify_center()
            .child(icon_el(IconName::CornerDownLeft, 10., p.text_secondary));
        let hints = h_flex()
            .gap(px(10.))
            .items_center()
            .text_size(px(11.))
            .text_color(p.text_tertiary)
            .child(
                h_flex()
                    .gap(px(4.))
                    .items_center()
                    .child(keycap("↑↓"))
                    .child(crate::i18n::t("选择")),
            )
            .child(
                h_flex()
                    .gap(px(4.))
                    .items_center()
                    .child(enter_key)
                    .child(crate::i18n::t("打开")),
            )
            .child(
                h_flex()
                    .gap(px(4.))
                    .items_center()
                    .child(keycap("Esc"))
                    .child(crate::i18n::t("关闭")),
            );

        let view_all_key = "sp:view-all";
        let hover = self.hover_value(view_all_key);
        let dest = match scope {
            PanelScope::All => crate::i18n::t("在列表中筛选全部"),
            PanelScope::Images => crate::i18n::t("在图像中筛选全部"),
            PanelScope::Clips => crate::i18n::t("在剪藏中筛选全部"),
        };
        let view_all = h_flex()
            .id(view_all_key)
            .gap(px(2.))
            .items_center()
            .cursor_pointer()
            .text_size(px(11.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(mix(accent, p.text, hover * 0.2))
            .child(dest)
            .child(icon_el(IconName::ChevronRight, 10.5, accent))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.set_hover_target("sp:view-all", if *hovered { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.panel_view_all_click(window, cx);
            }));

        h_flex()
            .flex_shrink_0()
            .w_full()
            .h(px(30.))
            .px(px(14.))
            .items_center()
            .justify_between()
            .border_t_1()
            .border_color(alpha_mul(p.divider, 0.8))
            .child(hints)
            .child(view_all)
    }
}

/// 展开态的极简单行提示（搜索中 / 无命中 / 错误），不撑大盒子。
fn spotlight_message(text: String, color: Hsla) -> Div {
    div()
        .w_full()
        .px(px(16.))
        .py(px(18.))
        .flex()
        .justify_center()
        .items_center()
        .text_size(px(12.5))
        .text_color(color)
        .whitespace_nowrap()
        .text_ellipsis()
        .child(text)
}

fn group_header(label: &str, count: usize, p: &crate::palette::Palette) -> Div {
    h_flex()
        .w_full()
        .px(px(10.))
        .pt(px(6.))
        .pb(px(4.))
        .items_center()
        .justify_between()
        .text_size(px(11.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.text_tertiary)
        .child(label.to_string())
        .child(count.to_string())
}

/// 结果行的共同外壳：30px 内容 + 两行文字 + 右侧极淡类型标记。
fn result_row(p: &crate::palette::Palette, id: &str, selected: bool, hover: f32) -> Stateful<Div> {
    h_flex()
        .id(id.to_string())
        .w_full()
        .px(px(10.))
        .py(px(7.))
        .gap(px(10.))
        .items_center()
        .rounded(px(RESULT_ROW_RADIUS))
        .bg(if selected {
            p.hover
        } else {
            alpha_mul(p.hover, hover)
        })
        .cursor_pointer()
}

fn result_thumb(p: &crate::palette::Palette, item: &ItemSummary, path: Option<&Path>) -> Div {
    let placeholder = item
        .palette
        .first()
        .map(|hex| crate::palette::hex_to_hsla(hex))
        .unwrap_or(p.subtle);
    let mut thumb = div()
        .w(px(RESULT_ICON_SIZE))
        .h(px(RESULT_ICON_SIZE))
        .flex_shrink_0()
        .rounded(px(RESULT_ICON_RADIUS))
        .border_1()
        .border_color(p.divider)
        .overflow_hidden()
        .bg(placeholder);
    if let Some(path) = path {
        thumb = thumb.child(
            crate::ui::widgets::asset_img(path)
                .size_full()
                .rounded(px(inner_border_radius(RESULT_ICON_RADIUS, 1.0)))
                .object_fit(ObjectFit::Cover),
        );
    }
    thumb
}

fn result_doc_icon(p: &crate::palette::Palette, kind: ItemKind) -> Div {
    let icon = if kind == ItemKind::Video {
        IconName::Video
    } else {
        IconName::BookOpen
    };
    div()
        .w(px(RESULT_ICON_SIZE))
        .h(px(RESULT_ICON_SIZE))
        .flex_shrink_0()
        .rounded(px(RESULT_ICON_RADIUS))
        .bg(p.subtle)
        .flex()
        .items_center()
        .justify_center()
        .child(icon_el(icon, 14., p.text_secondary))
}

fn item_subtitle(item: &ItemSummary) -> String {
    if item.kind == ItemKind::Image {
        if let Some(origin) = &item.origin {
            let badge = crate::state::external_search::source_badge(origin);
            return if origin.folder.is_empty() {
                badge
            } else {
                format!("{badge} · {}", origin.folder)
            };
        }
        let dims = format!("{} × {}", item.width, item.height);
        let ext = item.ext.to_uppercase();
        if ext.is_empty() {
            dims
        } else {
            format!("{dims} · {ext}")
        }
    } else {
        let site = crate::site_name(item.source_url.as_deref()).unwrap_or_default();
        let excerpt = item.excerpt.as_deref().unwrap_or("").trim();
        match (site.is_empty(), excerpt.is_empty()) {
            (false, false) => format!("{site} · {excerpt}"),
            (false, true) => site,
            (true, false) => excerpt.to_string(),
            (true, true) => String::new(),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn item_row(
    p: &crate::palette::Palette,
    base_style: &TextStyle,
    id: &str,
    item: &ItemSummary,
    thumb: Option<&Path>,
    query: &str,
    selected: bool,
    hover: f32,
    text_color: Hsla,
    accent: Hsla,
) -> Stateful<Div> {
    let mut title_style = TextStyle {
        color: text_color,
        ..base_style.clone()
    };
    title_style.font_size = px(13.).into();
    title_style.font_weight = FontWeight::MEDIUM;
    let highlights = title_highlight_spans(&item.title, query)
        .into_iter()
        .map(|(b, e)| {
            (
                b..e,
                HighlightStyle {
                    color: Some(accent),
                    font_weight: Some(FontWeight::SEMIBOLD),
                    ..Default::default()
                },
            )
        });
    let title =
        StyledText::new(item.title.clone()).with_default_highlights(&title_style, highlights);
    let subtitle = item_subtitle(item);
    let marker = if item.kind == ItemKind::Image {
        crate::i18n::t("图像")
    } else {
        crate::i18n::t("剪藏")
    };
    let media = if item.kind == ItemKind::Image {
        result_thumb(p, item, thumb)
    } else {
        result_doc_icon(p, item.kind)
    };

    result_row(p, id, selected, hover)
        .child(media)
        .child(
            v_flex()
                .flex_1()
                .min_w(px(0.))
                .gap(px(1.))
                .child(
                    div()
                        .w_full()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .line_height(relative(1.25))
                        .child(title),
                )
                .when(!subtitle.is_empty(), |d| {
                    d.child(
                        div()
                            .w_full()
                            .min_w(px(0.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(11.5))
                            .line_height(relative(1.3))
                            .text_color(p.text_tertiary)
                            .child(subtitle),
                    )
                }),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(10.5))
                .text_color(p.text_tertiary)
                .child(marker),
        )
}

#[allow(clippy::too_many_arguments)]
fn body_row(
    p: &crate::palette::Palette,
    base_style: &TextStyle,
    id: &str,
    hit: &BodyHit,
    query: &str,
    selected: bool,
    hover: f32,
    text_color: Hsla,
    accent: Hsla,
) -> Stateful<Div> {
    let mut title_style = TextStyle {
        color: text_color,
        ..base_style.clone()
    };
    title_style.font_size = px(13.).into();
    title_style.font_weight = FontWeight::MEDIUM;
    let title_highlights = title_highlight_spans(&hit.title, query)
        .into_iter()
        .map(|(b, e)| {
            (
                b..e,
                HighlightStyle {
                    color: Some(accent),
                    font_weight: Some(FontWeight::SEMIBOLD),
                    ..Default::default()
                },
            )
        });
    let title =
        StyledText::new(hit.title.clone()).with_default_highlights(&title_style, title_highlights);

    let (snippet, spans) = split_snippet(&hit.snippet);
    let mut snippet_style = TextStyle {
        color: p.text_tertiary,
        ..base_style.clone()
    };
    snippet_style.font_size = px(11.5).into();
    let snippet_highlights = spans.into_iter().map(|(b, e)| {
        (
            b..e,
            HighlightStyle {
                color: Some(accent),
                font_weight: Some(FontWeight::MEDIUM),
                ..Default::default()
            },
        )
    });
    let snippet =
        StyledText::new(snippet).with_default_highlights(&snippet_style, snippet_highlights);

    result_row(p, id, selected, hover)
        .child(result_doc_icon(p, ItemKind::Article))
        .child(
            v_flex()
                .flex_1()
                .min_w(px(0.))
                .gap(px(1.))
                .child(
                    div()
                        .w_full()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .line_height(relative(1.25))
                        .child(title),
                )
                .child(
                    div()
                        .w_full()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .line_height(relative(1.3))
                        .child(snippet),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(10.5))
                .text_color(p.text_tertiary)
                .child(crate::i18n::t("剪藏")),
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
