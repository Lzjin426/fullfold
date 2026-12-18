//! 社交图集展开时正文连续重复图片区的只读隐藏裁决。
//!
//! 绝不修改原文 Markdown、偏移映射、高亮锚点、导出内容或普通文章；
//! 仅在图集实际展开且 `slots.len() >= 2` 时，由 `CenteredImagePlugin::render`
//! 跳过同一连续、无图注、无链接包裹、且与图集顺序一致的纯图片段落。

use std::collections::{HashMap, HashSet};

use gpui_kit::component::text::markdown_ast::Node;

use crate::image_adopt::{canonical_dest_key, is_local_image_dest};
use super::super::image_resize::{image_caption, image_paragraph_image};
use super::super::ClipReaderState;
use super::{
    collect_social_media_slots, detect_social_kind, detect_thread_count, social_deck_default_open,
    SocialMediaSlot,
};

fn slot_key(slot: &SocialMediaSlot) -> String {
    match slot {
        SocialMediaSlot::Local { dest, .. } => canonical_dest_key(dest),
        SocialMediaSlot::Missing { url, .. } => url.trim().to_string(),
    }
}

fn image_url_key(raw: &str) -> String {
    let trimmed = raw.trim();
    if is_local_image_dest(trimmed) {
        canonical_dest_key(trimmed)
    } else {
        trimmed.to_string()
    }
}

/// 返回在 `markdown` 中应临时隐藏的连续纯图片重复段落起始字节偏移集合。
pub(crate) fn hidden_social_body_image_offsets(
    markdown: &str,
    slots: &[SocialMediaSlot],
) -> HashSet<usize> {
    let mut hidden = HashSet::new();
    if slots.len() < 2 {
        return hidden;
    }
    let mut slot_pos: HashMap<String, usize> = HashMap::new();
    for (ix, slot) in slots.iter().enumerate() {
        let key = slot_key(slot);
        if !key.is_empty() {
            slot_pos.entry(key).or_insert(ix);
        }
    }
    let mut options = markdown::ParseOptions::gfm();
    options.constructs.math_text = true;
    options.constructs.math_flow = true;
    let Ok(Ok(Node::Root(root))) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        markdown::to_mdast(markdown, &options)
    })) else {
        return hidden;
    };

    let flush = |run: &mut Vec<(usize, usize)>, out: &mut HashSet<usize>| {
        if run.len() >= 2 && run.windows(2).all(|w| w[0].1 < w[1].1) {
            for &(offset, _) in run.iter() {
                out.insert(offset);
            }
        }
        run.clear();
    };

    let mut run: Vec<(usize, usize)> = Vec::new();
    for child in &root.children {
        let matched = if let Node::Paragraph(para) = child {
            image_paragraph_image(para).and_then(|(img, link)| {
                if link.is_some() || image_caption(img.title.as_deref(), &img.alt).is_some() {
                    return None;
                }
                let offset = para.position.as_ref()?.start.offset;
                let &ix = slot_pos.get(&image_url_key(&img.url))?;
                Some((offset, ix))
            })
        } else {
            None
        };
        if let Some(pair) = matched {
            run.push(pair);
        } else {
            flush(&mut run, &mut hidden);
        }
    }
    flush(&mut run, &mut hidden);
    hidden
}

/// 当前阅读器处于「社交图集展开态」且 `start_offset` 属于连续重复图片区时返回 `true`。
pub(crate) fn should_hide_social_body_image(clip: &ClipReaderState, start_offset: usize) -> bool {
    let Some(item) = clip.item.as_ref() else {
        return false;
    };
    if detect_social_kind(item).is_none() {
        return false;
    }
    let Some(raw_md) = clip.markdown.as_deref() else {
        return false;
    };
    let slots = collect_social_media_slots(item, raw_md);
    if slots.len() < 2 {
        return false;
    }
    let thread_count = detect_thread_count(raw_md);
    let is_open = clip
        .social_deck_open
        .unwrap_or_else(|| social_deck_default_open(slots.len(), thread_count));
    if !is_open {
        return false;
    }
    let display_md = clip.display_markdown.as_deref().unwrap_or(raw_md);
    hidden_social_body_image_offsets(display_md, &slots).contains(&start_offset)
}
