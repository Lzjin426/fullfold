//! 网页演示双语切换与英文映射回归测试。

use super::*;
use crate::api::{Backend, Filter, Sort};

fn has_cjk(text: &str) -> bool {
    text.chars()
        .any(|c| matches!(c as u32, 0x3400..=0x9FFF | 0xF900..=0xFAFF))
}

fn builtin() -> DemoBackend {
    showcase::install(br#"{"version":1,"mode":"builtin"}"#).expect("builtin marker");
    DemoBackend::new_with_lang(Lang::ZhCn)
}

fn all_items(backend: &DemoBackend, scope: Option<ScopeFilter>) -> Vec<ItemSummary> {
    let filter = Filter {
        scope,
        ..Filter::default()
    };
    backend
        .query(&filter, Sort::AddedDesc, 0, 5000)
        .expect("query")
        .items
}

#[test]
fn builtin_images_switch_to_english_without_cjk() {
    let backend = builtin();
    let zh = all_items(&backend, Some(ScopeFilter::Gallery));
    assert_eq!(zh.len(), 24);
    assert!(zh.iter().any(|item| item.title == "钴蓝天空下的混凝土折面"));

    backend.set_locale_for_test(Lang::En);
    let en = all_items(&backend, Some(ScopeFilter::Gallery));
    assert_eq!(en.len(), 24);
    for item in &en {
        assert!(!has_cjk(&item.title), "英文标题残留中文：{}", item.title);
        assert!(!item.tags.is_empty());
        for tag in &item.tags {
            assert!(!has_cjk(tag), "英文标签残留中文：{tag}");
        }
    }
    assert!(en
        .iter()
        .any(|item| item.title == "Concrete Folds under a Cobalt Sky"));
    let folders = backend.folders_for(Some(ScopeFilter::Gallery)).unwrap();
    assert!(folders.iter().any(|f| f.name == "Architecture & Light"));
    assert!(folders.iter().all(|f| !has_cjk(&f.name)));

    backend.set_locale_for_test(Lang::ZhCn);
    let back = all_items(&backend, Some(ScopeFilter::Gallery));
    assert!(back.iter().any(|item| item.title == "钴蓝天空下的混凝土折面"));
    let folders = backend.folders_for(Some(ScopeFilter::Gallery)).unwrap();
    assert!(folders.iter().any(|f| f.name == "建筑与光影"));
}

#[test]
fn builtin_folders_articles_and_highlights_have_english_copy() {
    let backend = builtin();
    backend.set_locale_for_test(Lang::En);

    let clip_folders = backend.folders_for(Some(ScopeFilter::Clips)).unwrap();
    assert!(clip_folders.iter().any(|f| f.name == "Deep Reading"));
    assert!(clip_folders.iter().any(|f| f.name == "Design Systems"));
    assert!(clip_folders.iter().all(|f| !has_cjk(&f.name)));

    let articles = all_items(&backend, Some(ScopeFilter::Clips));
    assert_eq!(articles.len(), 4);
    for summary in &articles {
        assert!(!has_cjk(&summary.title), "英文文章标题残留中文：{}", summary.title);
        assert!(
            !has_cjk(summary.excerpt.as_deref().unwrap_or("")),
            "英文文章摘要残留中文：{:?}",
            summary.excerpt
        );
        assert!(!has_cjk(&summary.title));
        let item = backend.item(&summary.id).unwrap();
        let doc = backend.article(&summary.id).unwrap();
        assert!(!has_cjk(&doc.text), "英文正文残留中文：{}", summary.id);
        assert!(!item.highlights.is_empty());
        for highlight in &item.highlights {
            assert!(
                doc.text.contains(&highlight.quote),
                "英文高亮引文不在英文正文内：{} → {}",
                summary.id,
                highlight.quote
            );
            assert!(!has_cjk(&highlight.note), "英文批注残留中文：{}", highlight.note);
        }
    }
    assert!(articles
        .iter()
        .any(|a| a.title == "Local-first: Keep Your Work in Your Own Hands"));
    let tags = backend.tags_for(Some(ScopeFilter::Clips)).unwrap();
    assert!(tags.iter().any(|t| t.name == "local-first"));
    assert!(tags.iter().all(|t| !has_cjk(&t.name)));
}

#[test]
fn showcase_manifest_maps_english_fields_and_falls_back_to_chinese() {
    let manifest = serde_json::json!({
        "version": 1,
        "folders": [
            {"id": "f1", "name": "建筑与光影", "name_en": "Architecture & Light",
             "parent": null, "scope": "gallery"},
            {"id": "f2", "name": "深度阅读", "name_en": "Deep Reading",
             "parent": null, "scope": "clips"}
        ],
        "items": [
            {
                "id": "img1", "kind": "image",
                "title": "钴蓝天空下的混凝土折面",
                "title_en": "Concrete Folds under a Cobalt Sky",
                "note": "", "note_en": "Low-angle concrete folds.",
                "tags": ["建筑", "极简"], "tags_en": ["Architecture", "Minimal"],
                "folders": ["f1"], "favorite": false, "status": "filed",
                "original_filename": "img1.webp", "ext": "webp",
                "width": 800, "height": 600, "bytes": 1000, "sha256": "aa",
                "palette": [], "read": true,
                "asset": "demo-assets/showcase/images/img1.webp",
                "thumb": "demo-assets/showcase/images/thumbs/img1.webp"
            },
            {
                "id": "art1", "kind": "article",
                "title": "为什么数字记忆应该存在普通文件里",
                "title_en": "Why Digital Memories Should Live in Ordinary Files",
                "excerpt": "中文摘要",
                "excerpt_en": "English excerpt.",
                "tags": ["本地优先", "文件"], "tags_en": ["Local-first", "Files"],
                "author": "阿岚 Aran", "author_en": "Aran",
                "source_url": "https://www.xiaohongshu.com/discovery/item/abc",
                "source_url_en": "https://example.com/notes/ordinary-files",
                "folders": ["f2"], "favorite": true, "status": "filed",
                "original_filename": "content.md", "ext": "md",
                "width": 0, "height": 0, "bytes": 10, "sha256": "bb",
                "palette": [], "read": false,
                "markdown": "# 标题\n\n中文正文段落。",
                "markdown_en": "# Heading\n\nEnglish body paragraph.",
                "highlights": [{
                    "id": "h1", "start": 0, "end": 6, "quote": "中文正文段落",
                    "color": "yellow", "note": "中文批注"
                }],
                "highlights_en": [{
                    "id": "h1", "start": 0, "end": 21,
                    "quote": "English body paragraph.",
                    "color": "yellow", "note": "English note."
                }]
            }
        ]
    });
    let bytes = serde_json::to_vec(&manifest).unwrap();

    showcase::install(&bytes).expect("install en manifest");
    let en = DemoBackend::new_with_lang(Lang::En);
    assert_eq!(en.info().name, "Fullfold Official Demo Library");
    let folders = en.folders_for(Some(ScopeFilter::Gallery)).unwrap();
    assert_eq!(folders[0].name, "Architecture & Light");
    let image = en.query(&Filter::default(), Sort::AddedDesc, 0, 10).unwrap();
    let img = image.items.iter().find(|i| i.id == "img1").unwrap();
    assert_eq!(img.title, "Concrete Folds under a Cobalt Sky");
    assert_eq!(img.tags, vec!["architecture".to_string(), "minimal".to_string()]);
    let art_item = en.item(&"art1".to_string()).unwrap();
    assert_eq!(art_item.title, "Why Digital Memories Should Live in Ordinary Files");
    assert_eq!(art_item.excerpt.as_deref(), Some("English excerpt."));
    assert_eq!(art_item.author.as_deref(), Some("Aran"));
    assert_eq!(
        art_item.source_url.as_deref(),
        Some("https://example.com/notes/ordinary-files")
    );
    let doc = en.article(&"art1".to_string()).unwrap();
    assert!(doc.text.contains("English body paragraph."));
    assert_eq!(art_item.highlights[0].quote, "English body paragraph.");
    assert_eq!(art_item.highlights[0].note, "English note.");

    showcase::install(&bytes).expect("install zh manifest");
    let zh = DemoBackend::new_with_lang(Lang::ZhCn);
    let img = zh.item(&"img1".to_string()).unwrap();
    assert_eq!(img.title, "钴蓝天空下的混凝土折面");
    let zh_art = zh.item(&"art1".to_string()).unwrap();
    assert_eq!(zh_art.title, "为什么数字记忆应该存在普通文件里");
    assert_eq!(zh_art.author.as_deref(), Some("阿岚 Aran"));
    assert!(zh_art.source_url.as_deref().unwrap().contains("xiaohongshu.com"));
    let doc = zh.article(&"art1".to_string()).unwrap();
    assert!(doc.text.contains("中文正文段落"));
    let folders = zh.folders_for(Some(ScopeFilter::Clips)).unwrap();
    assert_eq!(folders[0].name, "深度阅读");
}
