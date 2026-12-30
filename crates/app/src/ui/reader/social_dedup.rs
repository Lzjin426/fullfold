//! 社交图集展示时正文连续重复图片区的只读隐藏裁决。
//!
//! 绝不修改原文 Markdown、偏移映射、高亮锚点、导出内容或普通文章；
//! 仅在 X / 小红书图集实际展示且 `slots.len() >= 2` 时，由
//! `CenteredImagePlugin::render` 跳过同一连续、无图注、无链接包裹、且与图集
//! 顺序一致的纯图片段落。

use std::collections::{HashMap, HashSet};

use gpui_kit::component::text::markdown_ast::Node;

use super::super::image_resize::{image_caption, image_paragraph_image};
use super::super::ClipReaderState;
use super::{
    collect_social_media_slots, detect_social_kind_in, social_image_key, social_slot_key,
    SocialMediaSlot,
};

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
        let key = social_slot_key(slot);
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
                let &ix = slot_pos.get(&social_image_key(&img.url))?;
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

/// 当前阅读器是 X / 小红书多图图集且 `start_offset` 属于连续重复图片区时返回 `true`。
pub(crate) fn should_hide_social_body_image(clip: &ClipReaderState, start_offset: usize) -> bool {
    let Some(item) = clip.item.as_ref() else {
        return false;
    };
    let Some(raw_md) = clip.markdown.as_deref() else {
        return false;
    };
    if detect_social_kind_in(item, raw_md).is_none() {
        return false;
    }
    let slots = collect_social_media_slots(item, raw_md);
    if slots.len() < 2 {
        return false;
    }
    let display_md = clip.display_markdown.as_deref().unwrap_or(raw_md);
    hidden_social_body_image_offsets(display_md, &slots).contains(&start_offset)
}

/// 解析社交条目的本地作者头像路径（必须在条目目录内、文件存在且为安全静态图）。
pub(crate) fn resolve_social_avatar_path(
    item: &crate::api::Item,
    dir: Option<&std::path::Path>,
) -> Option<std::path::PathBuf> {
    let rel = item.author_avatar.as_deref().map(str::trim).filter(|s| !s.is_empty())?;
    let path = crate::reader_frames::safe_local_join(dir?, rel)?;
    (path.is_file() && crate::animated_images::is_safe_static_original(&path)).then_some(path)
}

/// 拆分 `Name (@handle)` 形式的作者字段；若不含合法 handle 则原样返回。
pub(crate) fn split_social_author(raw: &str) -> (String, Option<String>) {
    let trimmed = raw.trim();
    if let Some(without_end) = trimmed.strip_suffix(')') {
        if let Some(open) = without_end.rfind('(') {
            let inside = without_end[open + 1..].trim();
            let name = without_end[..open].trim();
            if !name.is_empty()
                && inside.starts_with('@')
                && inside.len() > 1
                && !inside.chars().any(char::is_whitespace)
            {
                return (name.to_string(), Some(inside.to_string()));
            }
        }
    }
    (trimmed.to_string(), None)
}

/// 格式化发布时间：若为带时分的 ISO 时间戳保留 `YYYY-MM-DD · HH:MM`，否则沿用日期。
pub(crate) fn format_social_timestamp(raw: Option<&str>) -> Option<String> {
    let value = raw.map(str::trim).filter(|v| !v.is_empty())?;
    let date = super::super::clip_source_date(Some(value))?;
    if let Some((_, rest)) = value.split_once(['T', ' ']) {
        let bytes = rest.as_bytes();
        if bytes.len() >= 5
            && bytes[2] == b':'
            && bytes[0].is_ascii_digit()
            && bytes[1].is_ascii_digit()
            && bytes[3].is_ascii_digit()
            && bytes[4].is_ascii_digit()
        {
            return Some(format!("{date} · {}", &rest[..5]));
        }
    }
    Some(date)
}
