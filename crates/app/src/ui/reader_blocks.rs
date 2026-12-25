//! 阅读器块级富文本扩展：callout 提示块、details 折叠、iframe/video 占位、
//! 代码块复制按钮。
//!
//! 视觉全部沿用现有 token：提示块色相取 `palette::FOLDER_COLORS` 里已有的语义色，
//! NOTE 用应用主强调色（主题 primary），圆角/描边/内边距走 `RADIUS_*` 与
//! `theme.border` / `theme.muted`；不引入新的视觉方向。

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use gpui_kit::assets::IconName;
use gpui_kit::base::text::CodeBlock;
use gpui_kit::component::text::{
    InlineElement, InlineRenderContext, MarkdownExtensions, MarkdownNode, MarkdownParseContext,
    MarkdownPlugin, TextView, TextViewState, TextViewStyle, markdown_ast,
};
use gpui_kit::component::{ActiveTheme, Theme, h_flex, v_flex};
use gpui_kit::*;

use crate::palette::{RADIUS_CHIP, RADIUS_CONTROL, alpha_mul, mix};
use crate::reader_images::ReaderImageResolver;
use crate::ui::widgets::icon_el;

// ---------- callout 提示块（GFM `> [!NOTE]` 等 5 种） ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CalloutKind {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

impl CalloutKind {
    pub(crate) const ALL: [CalloutKind; 5] = [
        CalloutKind::Note,
        CalloutKind::Tip,
        CalloutKind::Important,
        CalloutKind::Warning,
        CalloutKind::Caution,
    ];

    /// block surface 注册名（`[!NOTE]` 按 ASCII 大小写不敏感匹配）。
    pub(crate) fn surface(self) -> &'static str {
        match self {
            Self::Note => "note",
            Self::Tip => "tip",
            Self::Important => "important",
            Self::Warning => "warning",
            Self::Caution => "caution",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Note => crate::i18n::t("注意"),
            Self::Tip => crate::i18n::t("提示"),
            Self::Important => crate::i18n::t("重要"),
            Self::Warning => crate::i18n::t("警告"),
            Self::Caution => crate::i18n::t("当心"),
        }
    }

    fn icon(self) -> IconName {
        match self {
            Self::Note => IconName::Info,
            Self::Tip => IconName::Lightbulb,
            Self::Important => IconName::CircleAlert,
            Self::Warning => IconName::TriangleAlert,
            Self::Caution => IconName::OctagonAlert,
        }
    }

    /// 标题与描边色：NOTE 用应用强调色，其余取现有文件夹色盘里的语义色相。
    fn hue(self, theme: &Theme) -> Hsla {
        let base = match self {
            Self::Note => theme.primary,
            // FOLDER_COLORS：翡翠绿 / 紫罗兰 / 琥珀 / 玫瑰红。
            Self::Tip => rgb(0x10B981).into(),
            Self::Important => rgb(0x8B5CF6).into(),
            Self::Warning => rgb(0xF59E0B).into(),
            Self::Caution => rgb(0xF43F5E).into(),
        };
        if theme.is_dark() {
            mix(base, rgb(0xFFFFFF).into(), 0.16)
        } else {
            mix(base, rgb(0x000000).into(), 0.12)
        }
    }
}

/// 注册 5 种提示块的 block surface；`[!NOTE]` 标记行被解析器吃掉，其余块作为
/// 容器的子块排进来。未注册的 `[!xxx]` 自动降级为普通引用块（渲染器内建行为）。
fn register_callouts(extensions: MarkdownExtensions) -> MarkdownExtensions {
    let mut ext = extensions;
    for kind in CalloutKind::ALL {
        ext = ext.block_surface(kind.surface(), move |_window, cx: &mut App| {
            callout_surface(kind, cx.theme())
        });
    }
    ext
}

fn callout_surface(kind: CalloutKind, theme: &Theme) -> Div {
    let hue = kind.hue(theme);
    div()
        .my(px(2.))
        .px(px(14.))
        .pt(px(10.))
        .pb(px(10.))
        .rounded(px(RADIUS_CONTROL))
        .bg(alpha_mul(hue, if theme.is_dark() { 0.14 } else { 0.09 }))
        .border_l_3()
        .border_color(alpha_mul(hue, if theme.is_dark() { 0.72 } else { 0.58 }))
        .child(
            h_flex()
                .gap(px(6.))
                .mb(px(2.))
                .child(icon_el(kind.icon(), 13., hue))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hue)
                        .child(kind.label()),
                ),
        )
}

// ---------- details / iframe / video 块 ----------

pub(crate) const DETAILS_BLOCK_NAME: &str = "fullfold-details";
pub(crate) const EMBED_BLOCK_NAME: &str = "fullfold-embed";
pub(crate) const EMBED_INLINE_NAME: &str = "fullfold-embed-inline";

#[derive(Clone, Debug)]
pub(crate) struct DetailsData {
    pub summary: String,
    /// `<summary>` 之外的全部内部 HTML，交给嵌套 TextView 原样排版。
    pub body_html: String,
}

impl DetailsData {
    /// AI 思考过程默认收起；普通详情块保持展开，零回归。
    pub(crate) fn folded_by_default(&self) -> bool {
        crate::ui::reader_chat::thinking_is_default_folded(&self.summary)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EmbedKind {
    Iframe,
    Video,
}

#[derive(Clone, Debug)]
pub(crate) struct EmbedData {
    pub kind: EmbedKind,
    /// 首个 `src`（video 也接受 `poster`），只用于展示域名，不加载。
    pub src: Option<String>,
}

impl EmbedData {
    fn host(&self) -> Option<String> {
        let src = self.src.as_deref()?;
        let rest = src.split_once("://").map(|(_, r)| r).unwrap_or(src);
        let host = rest.split(['/', '?', '#']).next()?.trim();
        (!host.is_empty()).then(|| host.to_string())
    }

    fn label(&self) -> String {
        let kind = match self.kind {
            EmbedKind::Iframe => crate::i18n::t("嵌入内容"),
            EmbedKind::Video => crate::i18n::t("视频"),
        };
        match self.host() {
            Some(host) => format!("{kind} · {host}"),
            None => crate::i18n::tf("{kind}（未加载）", &[("kind", format!("{}", kind))]),
        }
    }
}

/// 提取 `<details>…</details>` 块；只认同一节点内完整闭合的，跨空行拆开的
/// 保持原来的摊平渲染（内容绝不丢失）。
pub(crate) fn parse_details_block(html: &str) -> Option<DetailsData> {
    let trimmed = html.trim();
    let lower = trimmed.to_ascii_lowercase();
    let open_at = lower.find("<details")?;
    let close_at = lower.rfind("</details>")?;
    if close_at <= open_at {
        return None;
    }
    let open_end = trimmed[open_at..].find('>')? + open_at + 1;
    if open_end > close_at {
        return None;
    }
    let inner = &trimmed[open_end..close_at];
    // `</details>` 之后若还有任何内容（文字或别的标签），认领会把它吞掉：整块让出。
    let tail = &trimmed[close_at + "</details>".len()..];
    if !tail.trim().is_empty() {
        return None;
    }
    let (summary, body) = split_summary(inner);
    Some(DetailsData {
        summary: normalize_text(&summary),
        body_html: body,
    })
}

/// 从 details 内部切出 `<summary>` 与其余内容；无 summary 时标题留空。
fn split_summary(inner: &str) -> (String, String) {
    let lower = inner.to_ascii_lowercase();
    let Some(open_at) = lower.find("<summary") else {
        return (String::new(), inner.to_string());
    };
    let Some(open_end_rel) = inner[open_at..].find('>') else {
        return (String::new(), inner.to_string());
    };
    let open_end = open_at + open_end_rel + 1;
    let Some(close_rel) = lower[open_end..].find("</summary>") else {
        return (String::new(), inner.to_string());
    };
    let close_at = open_end + close_rel;
    let text = inner[open_end..close_at].to_string();
    let mut body = String::with_capacity(inner.len());
    body.push_str(&inner[..open_at]);
    body.push_str(&inner[close_at + "</summary>".len()..]);
    (text, body)
}

/// 标签之外是否只剩空白（认领整块 HTML 前的防吞守卫）。
pub(crate) fn outside_text_empty(html: &str) -> bool {
    let mut rest = html;
    while let Some(open) = rest.find('<') {
        if !rest[..open].trim().is_empty() {
            return false;
        }
        let Some(close) = rest[open..].find('>') else {
            return false;
        };
        rest = &rest[open + close + 1..];
    }
    rest.trim().is_empty()
}

/// 识别 iframe/video 开标签（块级整块或行内单标签都走这里）。
pub(crate) fn parse_embed_tag(html: &str) -> Option<EmbedData> {
    let trimmed = html.trim();
    let lower = trimmed.to_ascii_lowercase();
    let (kind, at) = if let Some(at) = lower.find("<iframe") {
        (EmbedKind::Iframe, at)
    } else if let Some(at) = lower.find("<video") {
        (EmbedKind::Video, at)
    } else {
        return None;
    };
    let src = attr_value(&trimmed[at..], "src").or_else(|| attr_value(&trimmed[at..], "poster"));
    Some(EmbedData { kind, src })
}

/// 在标签串里找属性值（大小写不敏感，支持单双引号与无引号）。
pub(crate) fn attr_value(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0usize;
    while let Some(rel) = lower[from..].find(name) {
        let at = from + rel;
        from = at + name.len();
        let before_ok = lower[..at]
            .chars()
            .next_back()
            .map(|c| c.is_whitespace())
            .unwrap_or(true);
        let after = &tag[at + name.len()..];
        let after_trim = after.trim_start();
        if !before_ok || !after_trim.starts_with('=') {
            continue;
        }
        let value = after_trim[1..].trim_start();
        let mut chars = value.chars();
        match chars.next() {
            Some(q @ ('"' | '\'')) => {
                let rest = &value[q.len_utf8()..];
                return rest.find(q).map(|end| rest[..end].trim().to_string());
            }
            Some(_) => {
                let end = value
                    .find(|c: char| c.is_whitespace() || c == '>')
                    .unwrap_or(value.len());
                return Some(value[..end].to_string());
            }
            None => return None,
        }
    }
    None
}

/// 文本归一：去标签、解实体、折叠空白（与行内标签内容同一套规则）。
fn normalize_text(html: &str) -> String {
    crate::ui::reader_inline_html::plain_text(html)
}

/// 块级解析：认领完整的 `<details>…</details>`、以 iframe/video 开头的 HTML 块，
/// 以及仅由嵌入标签组成的单行段落（`<video …></video>` 不成 HTML 块时落成段落）。
/// 只接管整块就是嵌入内容的节点；其余含 iframe 的杂 HTML 保持原摊平路径。
fn parse_reader_block(
    node: &markdown_ast::Node,
    cx: &MarkdownParseContext<'_>,
) -> Option<MarkdownNode> {
    let source = cx.node_source(node)?.to_string();
    let lower = source.trim_start().to_ascii_lowercase();
    if let markdown_ast::Node::Paragraph(_) = node {
        if !(lower.starts_with("<iframe") || lower.starts_with("<video")) {
            return None;
        }
        if crate::ui::reader_video::parse_video_block_node(node).is_some() {
            return None;
        }
        if !outside_text_empty(&source) {
            return None;
        }
        let embed = parse_embed_tag(&source)?;
        return Some(
            MarkdownNode::new(EMBED_BLOCK_NAME, embed)
                .text(source.clone())
                .markdown(source),
        );
    }
    let markdown_ast::Node::Html(val) = node else {
        return None;
    };
    // 只接管整块就是 details 的节点；含 details 的杂 HTML 保持原摊平路径，绝不吞外围内容。
    if lower.starts_with("<details") {
        if let Some(details) = parse_details_block(&val.value) {
            return Some(
                MarkdownNode::new(DETAILS_BLOCK_NAME, details)
                    .text(source.clone())
                    .markdown(source),
            );
        }
    }
    if !(lower.starts_with("<iframe") || lower.starts_with("<video")) {
        return None;
    }
    if crate::ui::reader_video::parse_video_block_html(&val.value).is_some() {
        return None;
    }
    // 同一 HTML 块里如果夹着标签外文字，认领会吞内容：整块让出，保持摊平。
    if !outside_text_empty(&val.value) {
        return None;
    }
    let embed = parse_embed_tag(&val.value)?;
    Some(
        MarkdownNode::new(EMBED_BLOCK_NAME, embed)
            .text(source.clone())
            .markdown(source),
    )
}

/// details 折叠块：标题行点击展开/收起；内容用嵌套 TextView 原样渲染内部 HTML。
struct DetailsBlockView {
    summary: SharedString,
    folded: bool,
    tv: Entity<TextViewState>,
    resolver: ReaderImageResolver,
    focus: FocusHandle,
    anim_key: u64,
    animated: bool,
}

impl DetailsBlockView {
    fn new(data: &DetailsData, resolver: ReaderImageResolver, cx: &mut Context<Self>) -> Self {
        let body = data.body_html.clone();
        let tv = cx.new(move |cx| TextViewState::html(&body, cx));
        let summary = if data.summary.is_empty() {
            crate::i18n::t("详情").to_string()
        } else {
            data.summary.clone()
        };
        let folded = data.folded_by_default();
        let mut hasher = DefaultHasher::new();
        summary.hash(&mut hasher);
        data.body_html.hash(&mut hasher);
        Self {
            summary: summary.into(),
            folded,
            tv,
            resolver,
            focus: cx.focus_handle(),
            anim_key: hasher.finish(),
            animated: folded,
        }
    }
}

fn nested_text_view_style() -> TextViewStyle {
    TextViewStyle::default().paragraph_gap(rems(0.75))
}

impl Render for DetailsBlockView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let text = theme.foreground;
        let muted = theme.muted_foreground;
        let hover = alpha_mul(text, 0.06);
        let focus_tint = alpha_mul(theme.primary, 0.16);
        let summary = self.summary.clone();
        let header = h_flex()
            .id(ElementId::Name(format!("details-toggle:{:x}", self.anim_key).into()))
            .track_focus(&self.focus)
            .focusable()
            .tab_index(0)
            .focus_visible(move |s| s.bg(focus_tint))
            .aria_label(summary.clone())
            .aria_expanded(!self.folded)
            .gap(px(4.))
            .py(px(4.))
            .px(px(2.))
            .rounded(px(RADIUS_CHIP))
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .text_color(text)
            .font_weight(FontWeight::SEMIBOLD)
            .child(icon_el(
                if self.folded {
                    IconName::ChevronRight
                } else {
                    IconName::ChevronDown
                },
                13.,
                muted,
            ))
            .child(div().child(summary))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if !ev.is_held && matches!(ev.keystroke.key.as_str(), "enter" | "space" | " ") {
                    cx.stop_propagation();
                    this.folded = !this.folded;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(|this, _, window, cx| {
                this.focus.focus(window, cx);
                this.folded = !this.folded;
                cx.notify();
            }));
        let mut block = v_flex().w_full().child(header);
        if !self.folded {
            let resolver = self.resolver.clone();
            let body = div().w_full().pt(px(2.)).child(
                TextView::new(&self.tv)
                    .style(nested_text_view_style())
                    .image_source(move |uri: &SharedUri| resolver.source(uri.as_ref())),
            );
            let animate = self.animated && !(cx.reduce_motion() || !crate::motion::ui_motion_enabled());
            block = block.child(if animate {
                body.with_animation(
                    ElementId::Name(format!("details-body:{:x}", self.anim_key).into()),
                    Animation::new(std::time::Duration::from_millis(160))
                        .with_easing(ease_out_quint()),
                    |el, delta| el.opacity(delta),
                )
                .into_any_element()
            } else {
                body.into_any_element()
            });
        }
        block
    }
}

/// iframe/video 占位卡：可观、不加载任何外部内容。
fn render_embed_block(node: &MarkdownNode, cx: &mut App) -> AnyElement {
    let Some(data) = node.data::<EmbedData>() else {
        return div().into_any_element();
    };
    let theme = cx.theme();
    let icon = match data.kind {
        EmbedKind::Iframe => IconName::Globe,
        EmbedKind::Video => IconName::Video,
    };
    div()
        .w_full()
        .my(px(4.))
        .px(px(12.))
        .py(px(10.))
        .rounded(px(RADIUS_CONTROL))
        .bg(theme.muted)
        .border_1()
        .border_color(theme.border)
        .child(
            h_flex()
                .gap(px(8.))
                .child(icon_el(icon, 14., theme.muted_foreground))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme.muted_foreground)
                        .child(data.label()),
                ),
        )
        .into_any_element()
}

// ---------- 代码块复制按钮 ----------

/// 每个代码块一个轻量反馈实体：点击复制内容，图标短暂变为对勾。
struct CodeCopyButton {
    code: SharedString,
    lang: Option<SharedString>,
    copied: bool,
}

impl CodeCopyButton {
    fn new(code: SharedString, lang: Option<SharedString>) -> Self {
        Self {
            code,
            lang,
            copied: false,
        }
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(self.code.to_string()));
        self.copied = true;
        cx.notify();
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1400))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.copied = false;
                cx.notify();
            });
        });
        task.detach();
    }
}

impl Render for CodeCopyButton {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let hover = alpha_mul(theme.foreground, 0.08);
        let active = theme.primary;
        let icon = if self.copied {
            IconName::Check
        } else {
            IconName::Copy
        };
        let color = if self.copied { active } else { muted };
        h_flex()
            .items_center()
            .gap(px(6.))
            .pr(px(2.))
            .children(self.lang.clone().map(|lang| {
                div()
                    .text_size(px(11.))
                    .text_color(muted)
                    .child(lang)
            }))
            .child(
                div()
                    .id("copy")
                    .w(px(22.))
                    .h(px(22.))
                    .rounded(px(5.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .child(icon_el(icon, 13., color))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.copy(cx);
                    })),
            )
    }
}

fn copy_button_key(lang: Option<&str>, code: &str) -> ElementId {
    let mut hasher = DefaultHasher::new();
    lang.hash(&mut hasher);
    code.hash(&mut hasher);
    ElementId::Name(format!("reader-copy:{:x}", hasher.finish()).into())
}

/// 阅读器代码块动作：语言标签 + 复制按钮（点击后短暂显示对勾）。
pub(crate) fn code_block_actions()
-> impl Fn(&CodeBlock, &mut Window, &mut App) -> AnyElement + Send + Sync + 'static {
    |block: &CodeBlock, window: &mut Window, cx: &mut App| {
        let code = block.code();
        let lang = block.lang();
        let key = copy_button_key(lang.as_deref(), &code);
        let view = window.use_keyed_state(key, cx, move |_, _| CodeCopyButton::new(code, lang));
        view.into_any_element()
    }
}

// ---------- iframe/video 行内占位 ----------

/// 行内 `<iframe …>` / `<video …>` 开标签：渲染为一个带图标的小胶囊，不加载。
pub(crate) struct EmbedInlinePlugin;

impl MarkdownPlugin for EmbedInlinePlugin {
    fn name(&self) -> &str {
        EMBED_INLINE_NAME
    }

    fn parse(
        &self,
        node: &markdown_ast::Node,
        _cx: &MarkdownParseContext<'_>,
    ) -> Option<MarkdownNode> {
        let markdown_ast::Node::Html(val) = node else {
            return None;
        };
        let trimmed = val.value.trim();
        let lower = trimmed.to_ascii_lowercase();
        let is_open = (lower.starts_with("<iframe") || lower.starts_with("<video"))
            && !trimmed.ends_with("/>");
        if !is_open {
            return None;
        }
        let embed = parse_embed_tag(trimmed)?;
        let label = embed.label();
        Some(
            MarkdownNode::new(EMBED_INLINE_NAME, embed)
                .text(label.clone())
                .markdown(label),
        )
    }

    fn render_inline(
        &self,
        node: &MarkdownNode,
        context: &InlineRenderContext,
        _window: &mut Window,
        cx: &mut App,
    ) -> Option<InlineElement> {
        let data = node.data::<EmbedData>()?;
        let theme = cx.theme();
        let font_px = f32::from(context.font_size()).max(6.);
        let icon = match data.kind {
            EmbedKind::Iframe => IconName::Globe,
            EmbedKind::Video => IconName::Video,
        };
        let element = h_flex()
            .items_center()
            .gap(px(4.))
            .px(px(6.))
            .py(px(1.))
            .rounded(px(5.))
            .bg(theme.muted)
            .border_1()
            .border_color(theme.border)
            .text_size(px(font_px * 0.85))
            .text_color(theme.muted_foreground)
            .child(icon_el(icon, 11., theme.muted_foreground))
            .child(div().child(data.label()));
        Some(InlineElement::new(element))
    }
}

// ---------- 组合注册 ----------

/// 提示块 + details + 原位视频块 + iframe/video + 行内标签全部挂到同一份扩展上。
///
/// `item_key` 区分文章：details 折叠状态按 (文章, 块位置) 缓存，换文章不串。
/// `resolver` 供 details 内部的图片解析（与正文同一份目录与预处理映射）。
pub(crate) fn register_reader_blocks(
    ext: MarkdownExtensions,
    item_key: &str,
    resolver: ReaderImageResolver,
    weak: WeakEntity<crate::AppView>,
    content_w: f32,
) -> MarkdownExtensions {
    let ext = register_callouts(ext)
        .block_surface(crate::ui::reader_chat::ASK_SURFACE, |_window, cx: &mut App| {
            crate::ui::reader_chat::ask_surface(cx.theme())
        })
        .plugin(crate::ui::reader_video_group::VideoGroupPlugin::new(
            weak.clone(),
            content_w,
        ))
        .plugin(crate::ui::reader_video::VideoBlockPlugin::new(
            weak,
            content_w,
        ))
        .block_parser(parse_reader_block)
        .block_renderer(EMBED_BLOCK_NAME, |node, _window, cx| {
            render_embed_block(node, cx)
        })
        .plugin(EmbedInlinePlugin);
    ext.block_renderer(DETAILS_BLOCK_NAME, {
        let item_key = item_key.to_string();
        move |node: &MarkdownNode, window: &mut Window, cx: &mut App| {
            let Some(data) = node.data::<DetailsData>() else {
                return div().into_any_element();
            };
            let span = node.source_range().map(|r| r.start).unwrap_or(0);
            let key = ElementId::Name(format!("details:{item_key}:{span}").into());
            let data = data.clone();
            let resolver = resolver.clone();
            let view = window.use_keyed_state(key, cx, move |_window, cx| {
                DetailsBlockView::new(&data, resolver, cx)
            });
            div().w_full().child(view).into_any_element()
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn callout_specs_are_distinct_and_labelled() {
        let mut seen = std::collections::HashSet::new();
        for kind in CalloutKind::ALL {
            assert!(seen.insert(kind.surface()), "{kind:?}");
            assert!(!kind.label().is_empty());
        }
        assert_eq!(CalloutKind::Note.surface(), "note");
        assert_eq!(CalloutKind::Caution.surface(), "caution");
    }

    #[::core::prelude::v1::test]
    fn details_block_extracts_summary_and_body() {
        let html = "<details open>\n<summary>点击 <b>展开</b> &amp; 查看</summary>\n<p>正文 <img src=\"a.png\"></p>\n</details>";
        let data = parse_details_block(html).expect("claimed");
        assert_eq!(data.summary, "点击 展开 & 查看");
        assert!(data.body_html.contains("<p>正文"), "{}", data.body_html);
        assert!(!data.body_html.contains("<summary"), "{}", data.body_html);
        assert!(!data.body_html.contains("</details>"));
    }

    #[::core::prelude::v1::test]
    fn details_without_summary_or_unclosed_stays_flat() {
        let open = parse_details_block("<details><p>裸内容</p></details>").unwrap();
        assert!(open.summary.is_empty());
        assert!(open.body_html.contains("裸内容"));
        assert!(parse_details_block("<details><p>无闭合").is_none());
        assert!(parse_details_block("<summary>只有标题</summary>").is_none());
    }

    #[::core::prelude::v1::test]
    fn details_after_close_with_foreign_tag_gives_way() {
        // `</details>` 后只剩标签也会被底层 HTML 解析器渲染：认领会把它整个吞掉。
        assert!(parse_details_block("<details><p>x</p></details><img src=\"a.png\">").is_none());
        assert!(parse_details_block("<details><p>x</p></details><div>块</div>").is_none());
        assert!(parse_details_block("<details><p>x</p></details>  \n").is_some());
    }

    #[::core::prelude::v1::test]
    fn embed_tag_picks_kind_and_host() {
        let iframe = parse_embed_tag(
            "<iframe src=\"https://player.example.com/v/1\" allowfullscreen></iframe>",
        )
        .unwrap();
        assert_eq!(iframe.kind, EmbedKind::Iframe);
        assert_eq!(iframe.host().as_deref(), Some("player.example.com"));
        assert_eq!(iframe.label(), "嵌入内容 · player.example.com");
        let video = parse_embed_tag(
            "<video controls poster='https://cdn.example.com/p.jpg'><source src=\"a.mp4\"></video>",
        )
        .unwrap();
        assert_eq!(video.kind, EmbedKind::Video);
        assert!(video.label().starts_with("视频 · "));
        let bare = EmbedData {
            kind: EmbedKind::Video,
            src: None,
        };
        assert_eq!(bare.label(), "视频（未加载）");
        assert!(parse_embed_tag("<p>普通段落</p>").is_none());
    }

    #[::core::prelude::v1::test]
    fn attr_value_handles_quotes_and_case() {
        assert_eq!(
            attr_value("<IFRAME SRC = \"x y\">", "src").as_deref(),
            Some("x y")
        );
        assert_eq!(
            attr_value("<video src=a.mp4>", "src").as_deref(),
            Some("a.mp4")
        );
        assert_eq!(attr_value("<video data-src=\"no\">", "src"), None);
    }

    #[::core::prelude::v1::test]
    fn claiming_whole_blocks_never_drops_outer_text() {
        // details 之后同一 HTML 块还挂着文字：整块让出，不认领。
        assert!(parse_details_block("<details><p>x</p></details>尾巴文字").is_none());
        assert!(outside_text_empty("<iframe src=\"a\"></iframe>\n<video src=\"b\"></video>"));
        assert!(!outside_text_empty("<video src=\"a\">降级提示文字</video>"));
        assert!(outside_text_empty(""));
    }
}
