//! 从图库出处 / 剪藏配图跳回原文后，把正文滚到对应配图并短暂描边强调。

use std::time::Duration;

use super::*;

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

/// X / 小红书多图图集（≥2 张）中定位目标配图：展开图集并选中对应下标，避免滚到被折叠隐藏的正文图块。
fn social_deck_slot_for_dest(item: &Item, markdown: &str, dest: &str) -> Option<usize> {
    if super::social::detect_social_kind(item).is_none() {
        return None;
    }
    let slots = super::social::collect_social_media_slots(item, markdown);
    if slots.len() < 2 {
        return None;
    }
    let wanted = crate::image_adopt::canonical_dest_key(dest);
    if wanted.is_empty() {
        return None;
    }
    slots.iter().enumerate().find_map(|(ix, slot)| match slot {
        super::social::SocialMediaSlot::Local { dest: slot_dest, .. }
            if crate::image_adopt::canonical_dest_key(slot_dest) == wanted =>
        {
            Some(ix)
        }
        _ => None,
    })
}

impl AppView {
    fn schedule_image_focus_clear(&mut self, epoch: u64, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(2200))
                .await;
            let _ = this.update(cx, |app, cx| {
                if let Some(clip) = &mut app.clip_reader
                    && clip.image_focus_epoch == epoch
                    && clip.focused_image_dest.take().is_some()
                {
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
        let Some(markdown) = clip.markdown.clone() else {
            return false;
        };
        let social_slot = clip
            .item
            .as_ref()
            .and_then(|item| social_deck_slot_for_dest(item, &markdown, &dest));
        let epoch = clip.image_focus_epoch.wrapping_add(1);
        if let Some(slot_ix) = social_slot {
            if let Some(clip) = &mut self.clip_reader {
                clip.pending_image_focus = None;
                clip.focused_image_dest = Some(dest);
                clip.image_focus_epoch = epoch;
                clip.social_deck_open = Some(true);
                clip.social_media_ix = slot_ix;
            }
            self.schedule_image_focus_clear(epoch, cx);
            cx.notify();
            return true;
        }
        let block = markdown_image_block_index(&markdown, &dest);
        if let Some(ix) = block {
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
        } else if let Some(clip) = &mut self.clip_reader {
            // 正文里已找不到该配图：消费请求但不高亮，保持文档正常停留。
            clip.pending_image_focus = None;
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
}
