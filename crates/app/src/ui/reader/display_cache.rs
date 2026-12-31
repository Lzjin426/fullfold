//! 阅读正文展示层（展示 Markdown + 偏移表 + 目录）的内存缓存。
//!
//! 键包含条目 ID、Markdown 全量 SHA-256 与影响展示改写的条目元数据指纹；
//! 内容变化、重捕获或条目元数据变化都会自然 miss 并重新构建。

use std::collections::{HashMap, VecDeque};

use sha2::{Digest, Sha256};

use crate::api::Item;

use super::{IndentMap, TocEntry};

const CACHE_CAP: usize = 12;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ReaderDisplayKey {
    item_id: String,
    markdown_hash: [u8; 32],
    indent: bool,
    context: String,
}

#[derive(Clone)]
pub(crate) struct PreparedReaderDisplay {
    pub display: String,
    pub indent_map: IndentMap,
    pub toc: Vec<TocEntry>,
}

#[derive(Default)]
pub(crate) struct ReaderDisplayCache {
    entries: HashMap<ReaderDisplayKey, PreparedReaderDisplay>,
    order: VecDeque<ReaderDisplayKey>,
}

impl ReaderDisplayKey {
    pub(crate) fn for_item(item: Option<&Item>, markdown: &str, indent: bool) -> Self {
        let markdown_hash: [u8; 32] = Sha256::digest(markdown.as_bytes()).into();
        let item_id = item.map(|value| value.id.clone()).unwrap_or_default();
        let context = item
            .map(|value| {
                let effective_videos = value.effective_videos();
                let videos: Vec<(&str, Option<&str>)> = effective_videos
                    .iter()
                    .map(|video| (video.id.as_str(), video.file.as_deref()))
                    .collect();
                let inline: Vec<(&str, u32, u32)> = value
                    .inline_images
                    .iter()
                    .map(|image| (image.path.as_str(), image.width, image.height))
                    .collect();
                format!(
                    "{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}",
                    value.kind,
                    value.kind == crate::api::ItemKind::Article,
                    value.template.is_some(),
                    value.chat.is_some(),
                    value.source_url,
                    value.platform,
                    value.author,
                    value.published_at,
                    videos,
                    inline,
                    value.failed_images,
                )
            })
            .unwrap_or_default();
        Self {
            item_id,
            markdown_hash,
            indent,
            context,
        }
    }
}

impl ReaderDisplayCache {
    pub(crate) fn get(&self, key: &ReaderDisplayKey) -> Option<PreparedReaderDisplay> {
        self.entries.get(key).cloned()
    }

    pub(crate) fn insert(&mut self, key: ReaderDisplayKey, value: PreparedReaderDisplay) {
        if self.entries.insert(key.clone(), value).is_some() {
            if let Some(pos) = self.order.iter().position(|old| old == &key) {
                self.order.remove(pos);
            }
        } else if self.order.len() >= CACHE_CAP
            && let Some(oldest) = self.order.pop_front()
        {
            self.entries.remove(&oldest);
        }
        self.order.push_back(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prepared(display: &str) -> PreparedReaderDisplay {
        PreparedReaderDisplay {
            display: display.to_string(),
            indent_map: IndentMap::default(),
            toc: Vec::new(),
        }
    }

    #[test]
    fn display_cache_key_invalidates_on_content_and_indent_changes() {
        let first = ReaderDisplayKey::for_item(None, "# A", false);
        let same = ReaderDisplayKey::for_item(None, "# A", false);
        let changed = ReaderDisplayKey::for_item(None, "# B", false);
        let indented = ReaderDisplayKey::for_item(None, "# A", true);
        assert_eq!(first, same);
        assert_ne!(first, changed, "Markdown 内容变化必须换键");
        assert_ne!(first, indented, "首行缩进设置变化必须换键");
    }

    #[test]
    fn display_cache_returns_cached_prepared_display_and_bounds_entries() {
        let mut cache = ReaderDisplayCache::default();
        let first = ReaderDisplayKey::for_item(None, "# A", false);
        cache.insert(first.clone(), prepared("# A"));
        assert_eq!(cache.get(&first).unwrap().display, "# A");
        let miss = ReaderDisplayKey::for_item(None, "# A2", false);
        assert!(cache.get(&miss).is_none());

        for index in 0..=CACHE_CAP {
            let key = ReaderDisplayKey::for_item(None, &format!("# item {index}"), false);
            cache.insert(key, prepared("# item"));
        }
        assert!(cache.get(&first).is_none(), "最旧条目应按容量淘汰");
    }
}
