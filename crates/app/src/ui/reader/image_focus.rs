//! 从图库出处 / 剪藏配图跳回原文后，把正文滚到对应配图并短暂描边强调。

use std::time::Duration;

use super::*;

/// 从图库跳回原文的定位目标。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ImageFocusTarget {
    /// 命中顶部社交图集槽位：切到对应下标并滚到领首图集块（头部块之后）。
    DeckSlot { index: usize, count: usize },
    /// 正文块下标（按展示用 Markdown 的 TextView 块序）。
    Block(usize),
}


/// 解析定位目标：优先命中顶部社交图集槽位；否则按展示用 Markdown（含领首图集块与
/// 隐藏视频注释）的顶层块下标精确定位。
pub(crate) fn resolve_image_focus_target(
    item: Option<&Item>,
    raw_markdown: &str,
    display_markdown: &str,
    dest: &str,
) -> Option<ImageFocusTarget> {
    if let Some(item) = item
        && let Some((index, count)) =
            super::social::social_deck_slot_match(item, raw_markdown, dest)
    {
        return Some(ImageFocusTarget::DeckSlot { index, count });
    }
    markdown_image_block_index(display_markdown, dest).map(ImageFocusTarget::Block)
}

/// 在 Markdown AST 的顶层块里找到包含指定本地配图目标的块下标（与 TextView 虚拟列表块号一致）。
fn markdown_image_block_index(markdown: &str, dest: &str) -> Option<usize> {
    use gpui_kit::component::text::markdown_ast::Node;
    fn contains_dest(node: &Node, wanted: &str) -> bool {
        match node {
            Node::Image(image) => {
                crate::image_adopt::canonical_dest_key(&image.url) == wanted
            }
            Node::ImageReference(image) => image.identifier == wanted,
            other => other
                .children()
                .map(|children| children.iter().any(|child| contains_dest(child, wanted)))
                .unwrap_or(false),
        }
    }
    let wanted = crate::image_adopt::canonical_dest_key(dest);
    if wanted.is_empty() {
        return None;
    }
    let mut options = markdown::ParseOptions::gfm();
    options.constructs.math_text = true;
    options.constructs.math_flow = true;
    let parsed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        markdown::to_mdast(markdown, &options)
    }))
    .ok()
    .and_then(|result| result.ok());
    let Some(Node::Root(root)) = parsed else {
        return None;
    };
    root.children
        .iter()
        .position(|node| contains_dest(node, &wanted))
}

impl AppView {
    fn schedule_image_focus_clear(&mut self, epoch: u64, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(2200))
                .await;
            let _ = this.update(cx, |app, cx| {
                let cleared = if let Some(clip) = &mut app.clip_reader
                    && clip.image_focus_epoch == epoch
                    && clip.focused_image_dest.take().is_some()
                {
                    true
                } else {
                    false
                };
                if cleared {
                    app.notify_reader_text_view(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// 消费跳转待定位目标：正文 TextView 就绪后滚到对应图片块并高亮片刻。
    pub(crate) fn reveal_clip_image_focus(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(clip) = self.clip_reader.as_ref() else {
            return false;
        };
        let Some(dest) = clip.pending_image_focus.clone() else {
            return false;
        };
        let Some(tv) = clip.tv_state.clone() else {
            return false;
        };
        let Some(raw_markdown) = clip.markdown.clone() else {
            return false;
        };
        let display_markdown = clip
            .display_markdown
            .clone()
            .unwrap_or_else(|| raw_markdown.clone());
        let item = clip.item.clone();
        let epoch = clip.image_focus_epoch.wrapping_add(1);
        let target = resolve_image_focus_target(
            item.as_ref(),
            &raw_markdown,
            &display_markdown,
            &dest,
        );
        let mut refresh_tv = false;
        match target {
            Some(ImageFocusTarget::DeckSlot { index, count }) => {
                let list = tv.read(cx).list_state().clone();
                // 与 layout 同源：头部占位块存在时为块 1，否则图集就在块 0。
                let deck_ix = head_block::deck_block_index(
                    item.as_ref().is_some_and(head_block::include_reader_head),
                );
                list.scroll_to(gpui_kit::ListOffset {
                    item_ix: deck_ix,
                    offset_in_item: px(0.),
                });
                if let Some(clip) = &mut self.clip_reader {
                    clip.set_social_media_ix(index, count);
                    clip.pending_image_focus = None;
                    clip.focused_image_dest = Some(dest);
                    clip.image_focus_epoch = epoch;
                }
                refresh_tv = true;
                self.schedule_image_focus_clear(epoch, cx);
            }
            Some(ImageFocusTarget::Block(ix)) => {
                let list = tv.read(cx).list_state().clone();
                list.scroll_to(gpui_kit::ListOffset {
                    item_ix: ix,
                    offset_in_item: px(36.),
                });
                if let Some(clip) = &mut self.clip_reader {
                    clip.pending_image_focus = None;
                    clip.focused_image_dest = Some(dest);
                    clip.image_focus_epoch = epoch;
                }
                self.schedule_image_focus_clear(epoch, cx);
            }
            None => {
                if let Some(clip) = &mut self.clip_reader {
                    // 正文里已找不到该配图：消费请求但不高亮，保持文档正常停留。
                    clip.pending_image_focus = None;
                }
            }
        }
        if refresh_tv {
            self.notify_reader_text_view(cx);
        }
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::markdown_image_block_index;

    #[::core::prelude::v1::test]
    fn finds_top_level_image_block_by_normalized_dest() {
        let md = "# 标题\n\n第一段。\n\n![封面](files/inline/abc.png)\n\n![二](<files/inline/def.png>)\n";
        assert_eq!(
            markdown_image_block_index(md, "files/inline/abc.png"),
            Some(2)
        );
        assert_eq!(
            markdown_image_block_index(md, "files/inline/def.png"),
            Some(3)
        );
        assert_eq!(
            markdown_image_block_index(md, "files/inline/%61bc.png"),
            Some(2),
            "百分号编码目标按规范化键匹配"
        );
        assert_eq!(markdown_image_block_index(md, "files/inline/missing.png"), None);
    }

    #[::core::prelude::v1::test]
    fn display_markdown_marker_shifts_block_index() {
        let raw = "主帖\n\n![](files/a.jpg)\n\n> **引用 Bob**\n>\n> ![](files/q.jpg)\n";
        let display = format!("<!--fullfold-social-deck-->\n\n{raw}");
        assert_eq!(markdown_image_block_index(raw, "files/q.jpg"), Some(2));
        assert_eq!(
            markdown_image_block_index(&display, "files/q.jpg"),
            Some(3),
            "领首图集块让展示串块下标整体后移 1"
        );
    }
}
