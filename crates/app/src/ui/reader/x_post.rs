//! X 的合成元信息只在展示层消隐。引用头独立渲染，其余引用节点仍由 Markdown 处理。
use super::*;
use crate::ui::metrics::{ICON_EMPTY, SPACE_6, TEXT_BODY, TEXT_CAPTION};
use crate::ui::reader_chat::ChatDisplayPlan;
use crate::ui::reader_inline_html::InlineHtmlRewrite;
use gpui_kit::component::text::{
    MarkdownNode, MarkdownParseContext, MarkdownPlugin, markdown_ast::Node,
};

pub(super) fn is_article(md: &str) -> bool {
    md.trim_start().lines().next() == Some("<!--fullfold-x-article-->")
}

fn is_x(item: &Item) -> bool {
    is_x_tweet_source(item)
        || fullfold_core::sites::display_site_name(item.source_url.as_deref()).as_deref()
            == Some("X")
}

/// 只消费首个独立斜体段，且所有字段均须与条目吻合。后续手写署名不动。
pub(super) fn body<'a>(item: &Item, md: &'a str) -> &'a str {
    let input = md.trim_start_matches(['\r', '\n']);
    let Some((line, rest)) = input.split_once('\n') else {
        return md;
    };
    if !rest.starts_with(['\n', '\r']) || !line.starts_with('*') {
        return md;
    }
    let Some(meta) = line
        .trim_end()
        .strip_prefix('*')
        .and_then(|v| v.strip_suffix('*'))
    else {
        return md;
    };
    let mut parts = Vec::new();
    if let Some(author) = item
        .author
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let mut escaped = String::new();
        for c in author.chars() {
            if r#"\`*_[]<>#|~"#.contains(c) {
                escaped.push('\\');
            }
            escaped.push(c);
        }
        parts.push(format!("作者：{escaped}"));
    }
    if let Some(date) = clip_source_date(item.published_at.as_deref()) {
        parts.push(format!("发布：{date}"));
    }
    if !parts.is_empty() && parts.join(" · ") == meta {
        rest.trim_start_matches(['\r', '\n'])
    } else {
        md
    }
}

pub(super) fn display_plan(item: &Item, md: &str) -> Option<ChatDisplayPlan> {
    if !is_x(item) {
        return None;
    }
    let end = md.len() - body(item, md).len();
    (end > 0).then(|| ChatDisplayPlan {
        rewrites: vec![InlineHtmlRewrite {
            src: 0..end,
            replacement: String::new(),
        }],
        inserts: Vec::new(),
    })
}

#[derive(Clone, Debug)]
struct Quote {
    text: String,
    link: Option<(String, String)>,
    avatar: Option<String>,
}

fn avatar_dest(value: &str) -> Option<String> {
    let id = value
        .strip_prefix("files/quote-avatar-")?
        .strip_suffix(".png")?;
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())).then(|| value.to_owned())
}

fn quote_header(source: &str) -> Option<Quote> {
    if source.contains(['\r', '\n']) {
        return None;
    }
    let (line, avatar) = match source.rsplit_once(" <!--fullfold-quote-avatar:") {
        Some((line, marker)) => (line, marker.strip_suffix("-->").and_then(avatar_dest)),
        None => (source, None),
    };
    let (label, tail) = line.strip_prefix("**")?.split_once("**")?;
    if !(label.starts_with("引用 ")
        || label == "引用推文"
        || label.starts_with("Quoted ")
        || label.starts_with("Quote "))
    {
        return None;
    }
    let (date, link) = if let Some((date, raw)) = tail.rsplit_once(" · [") {
        let (caption, url) = raw.strip_suffix(')')?.split_once("](")?;
        (
            date,
            Some((caption.to_owned(), resolve_link_url(url, None)?)),
        )
    } else {
        (tail, None)
    };
    if !date.is_empty() && !date.starts_with(" · ") {
        return None;
    }
    Some(Quote {
        text: format!("{label}{date}"),
        link,
        avatar,
    })
}

pub(super) struct QuotePlugin {
    enabled: bool,
    weak: WeakEntity<AppView>,
}

impl QuotePlugin {
    pub(super) fn new(clip: &ClipReaderState, weak: WeakEntity<AppView>) -> Self {
        Self {
            enabled: clip.item.as_ref().is_some_and(is_x),
            weak,
        }
    }
}

impl MarkdownPlugin for QuotePlugin {
    fn name(&self) -> &str {
        "fullfold-x-quote-header"
    }
    fn is_block(&self) -> bool {
        true
    }
    fn parse(&self, node: &Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        if !self.enabled || !matches!(node, Node::Paragraph(_)) {
            return None;
        }
        let start = node.position()?.start.offset;
        if !cx.source().get(..start)?.ends_with("> ") {
            return None;
        }
        let source = cx.node_source(node)?;
        let quote = quote_header(source)?;
        let text = quote.text.clone();
        Some(
            MarkdownNode::new(self.name(), quote)
                .text(text)
                .markdown(source.to_owned()),
        )
    }

    fn render(&self, node: &MarkdownNode, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (Some(quote), Some(entity)) = (node.data::<Quote>(), self.weak.upgrade()) else {
            return div().into_any_element();
        };
        let app = entity.read(cx);
        let p = app.palette;
        let path = quote.avatar.as_deref().and_then(|dest| {
            let dir = app.clip_reader.as_ref()?.dir.as_deref()?;
            crate::reader_frames::safe_local_asset_path(dir, dest).filter(|path| {
                path.is_file() && crate::animated_images::is_safe_static_original(path)
            })
        });
        let placeholder = move || {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(p.text_tertiary)
                .child("𝕏")
                .into_any_element()
        };
        let avatar = div()
            .size(px(ICON_EMPTY))
            .rounded_full()
            .overflow_hidden()
            .flex_shrink_0()
            .bg(p.subtle)
            .child(match path {
                Some(path) => img(path)
                    .size_full()
                    .rounded_full()
                    .object_fit(ObjectFit::Cover)
                    .with_fallback(placeholder)
                    .into_any_element(),
                None => placeholder(),
            });
        let mut row = h_flex()
            .w_full()
            .gap(px(SPACE_6))
            .items_center()
            .flex_wrap()
            .child(avatar)
            .child(
                div()
                    .min_w(px(0.))
                    .text_size(px(TEXT_BODY))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text_secondary)
                    .child(quote.text.clone()),
            );
        if let Some((caption, target)) = quote.link.clone() {
            let start = node.source_range().map(|r| r.start).unwrap_or_default();
            row = row.child(
                div()
                    .id(("quote-original", start))
                    .cursor_pointer()
                    .text_size(px(TEXT_CAPTION))
                    .text_color(p.accent)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, _, cx| cx.open_url(&target))
                    .child(caption),
            );
        }
        row.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn quote_header_keeps_link_and_only_accepts_local_avatar() {
        let head = "**引用 Bob (@bob)** · 2026-12-26 · [查看原帖](https://x.com/bob/status/123)";
        let old = quote_header(head).unwrap();
        assert_eq!(old.avatar, None);
        assert_eq!(old.link.unwrap().1, "https://x.com/bob/status/123");
        let dest = "files/quote-avatar-1.png";
        let new = quote_header(&format!("{head} <!--fullfold-quote-avatar:{dest}-->")).unwrap();
        assert_eq!(new.avatar.as_deref(), Some(dest));
        assert_eq!(new.text, "引用 Bob (@bob) · 2026-12-26");
        for bad in [
            "../files/quote-avatar-1.png",
            "files/quote-avatar-.png",
            "files/quote-avatar-../a.png",
            "https://example.com/avatar.png",
        ] {
            assert!(avatar_dest(bad).is_none());
        }
        assert!(quote_header("**引用文献**").is_none());
    }
}
