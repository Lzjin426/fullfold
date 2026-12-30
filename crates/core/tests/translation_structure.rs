//! 事项 298：结构感知翻译、行内保护、分片与缓存版本/源哈希回归。

use std::collections::HashMap;
use std::sync::Mutex;

use fullfold_core::translate::pipeline::{
    run_pipeline, PipelineRequest, TranslateError, TranslationCacheBackend, TranslationProvider,
};
use fullfold_core::translate::structure::{
    protect_inline_markdown, record_matches_source, render_block_markdown,
    restore_inline_markdown_checked, split_table_row, split_text_chunks,
};
use fullfold_core::translate::{
    append_bilingual_markdown, content_hash, extract_blocks, plan_batches, BlockKind,
    TranslationKey, TranslationMode, TranslationRecord, UnitKind,
};

fn fixture() -> String {
    let mut md = String::new();
    md.push_str("# H1 Title\n\n## H2 Section\n\n### H3 Detail\n\n");
    md.push_str("A paragraph with **bold**, *italic*, `inline()`, $x^2+y^2$, [docs](https://example.com/docs), [mail](mailto:a@example.com), [anchor](#h2-section), and ![pic](files/pic.png).\n\n");
    md.push_str("| Name | Value | Link | Note |\n");
    md.push_str("| --- | --- | --- | --- |\n");
    for row in 1..=13 {
        md.push_str(&format!(
            "| row{row} | `code_{row}` | [site{row}](https://example.com/{row}) | {} |\n",
            if row % 3 == 0 {
                "a \\| b".to_string()
            } else if row % 4 == 0 {
                String::new()
            } else {
                format!("**粗体 {row}**")
            }
        ));
    }
    md.push_str("\n1. Ordered one with **bold**\n2. Ordered two with [link](https://example.com/o)\n3. Ordered three\n\n");
    md.push_str("- Bullet one\n- Bullet two\n- Bullet three\n\n");
    md.push_str("- [ ] Todo one\n- [x] Todo two\n\n");
    md.push_str("- Outer\n  - Inner one\n  - Inner two\n\n");
    md.push_str("> Quoted paragraph with *emphasis*.\n> - Quoted list item\n> ```rust\n> let not_translated = true;\n> ```\n\n");
    md.push_str("    indented_code_not_translated();\n\n\talso_indented_code();\n\n");
    md.push_str("Paragraph with inline image ![inline](files/inline.png) end.\n\n");
    md.push_str("[ref]: https://example.com/reference \"Title\"\n\n");
    md.push_str("Math paragraph $a^2 + b^2 = c^2$ keeps formula.\n\n");
    md.push_str("<table><tr><td>HTML table cell</td></tr></table>\n");
    md
}

#[test]
fn structure_parser_preserves_tables_lists_headings_quotes_code_and_html_degradation() {
    let md = fixture();
    let blocks = extract_blocks(&md);

    let headings: Vec<(u8, String)> = blocks
        .iter()
        .filter(|b| b.kind == BlockKind::Heading)
        .map(|b| (b.heading_level, b.units[0].source.clone()))
        .collect();
    assert_eq!(
        headings,
        vec![
            (1, "H1 Title".to_string()),
            (2, "H2 Section".to_string()),
            (3, "H3 Detail".to_string())
        ]
    );

    let table = blocks.iter().find(|b| b.kind == BlockKind::Table).expect("table block");
    let meta = table.table.as_ref().expect("table meta");
    assert_eq!(meta.rows.len(), 14, "1 header + 13 data rows");
    assert_eq!(meta.rows[0].len(), 4, "4 columns");
    assert_eq!(meta.rows[0][0].text, "Name");
    assert_eq!(meta.rows[1][1].text, "`code_1`");
    assert!(meta.rows[3][3].text.contains("a \\| b"), "escaped pipe stays in one cell: {:?}", meta.rows[3][3].text);
    assert!(meta.rows[4][3].unit_id.is_none(), "empty cell has no translation unit");
    assert_eq!(table.units.len(), 28, "header 4 + col1 13 + col4 11 (empty rows skipped; pure-link/pure-code columns skipped)");
    let cell_ids: Vec<&str> = table.units.iter().map(|u| u.id.as_str()).collect();
    assert!(cell_ids.iter().any(|id| id.ends_with(":r0:c0")));
    assert!(table.units.iter().all(|u| u.kind == UnitKind::TableCell));
    // Pure-link cell stays original (not a translatable unit), while mixed cells are units.
    assert!(meta.rows[1][2].unit_id.is_none());

    // Lists: ordered / unordered / task / nested.
    let lists: Vec<_> = blocks.iter().filter(|b| b.kind == BlockKind::List).collect();
    assert_eq!(lists.len(), 4, "4 list blocks in fixture");
    let ordered = lists[0].list.as_ref().unwrap();
    assert_eq!(ordered.items.len(), 3);
    assert_eq!(ordered.items[0].marker, "1. ");
    assert_eq!(ordered.items[1].marker, "2. ");
    assert_eq!(lists[2].list.as_ref().unwrap().items[0].task, Some(false));
    assert_eq!(lists[2].list.as_ref().unwrap().items[1].task, Some(true));
    let nested = lists[3].list.as_ref().unwrap();
    assert_eq!(nested.items.len(), 3);
    assert_eq!(nested.items[0].indent, "");
    assert_eq!(nested.items[1].indent, "  ");
    assert_eq!(nested.items[1].marker, "- ");

    // Quote: keeps quote lines, skips fenced code inside quote.
    let quote = blocks.iter().find(|b| b.kind == BlockKind::Blockquote).expect("quote");
    let qmeta = quote.quote.as_ref().unwrap();
    assert!(qmeta.lines.iter().any(|l| l.code && l.text.contains("let not_translated")));
    assert!(!quote.units.iter().any(|u| u.source.contains("not_translated")));
    assert!(quote.units.iter().any(|u| u.source.contains("Quoted list item")));

    // Indented code blocks (4 spaces and tab) skipped.
    let code_blocks: Vec<_> = blocks.iter().filter(|b| b.kind == BlockKind::CodeBlock).collect();
    assert_eq!(code_blocks.len(), 1, "contiguous indented code block (blank line then indented line stays one CommonMark block)");
    assert!(code_blocks.iter().all(|b| !b.translatable && b.units.is_empty()));
    assert!(!blocks.iter().any(|b| b.units.iter().any(|u| u.source.contains("indented_code"))));

    // Reference link definition unchanged/untranslatable.
    let ref_block = blocks.iter().find(|b| b.text.contains("example.com/reference") || b.start == md.find("[ref]:").unwrap());
    if let Some(block) = ref_block {
        assert!(block.units.iter().all(|u| !u.translatable));
    }

    // Raw HTML <table> explicitly degraded, not pretend-translated.
    let html_table = blocks.iter().find(|b| b.kind == BlockKind::Html).expect("html block");
    assert!(!html_table.translatable);
    assert_eq!(html_table.degraded.as_deref(), Some("html_table"));
}

#[test]
fn inline_protection_keeps_code_math_images_links_bold_and_validates_structure() {
    let source = "Use `code()` at $x^2$ see ![pic](files/a.png) and [docs](https://example.com/d) with **bold** and *italic*.";
    let (protected, saved) = protect_inline_markdown(source);
    assert!(!protected.contains("https://example.com/d"));
    assert!(!protected.contains("`code()`"));
    assert!(!protected.contains("files/a.png"));
    // Simulate translation keeping placeholders.
    let translated = protected.replace("see", "查看").replace("with", "带");
    let restored = restore_inline_markdown_checked(source, &translated, &saved);
    assert!(restored.contains("`code()`"));
    assert!(restored.contains("$x^2$"));
    assert!(restored.contains("![pic](files/a.png)"));
    assert!(restored.contains("[docs](https://example.com/d)"));
    assert!(restored.contains("**bold**"));
    assert!(restored.contains("*italic*"));
    assert!(restored.contains("查看"));
    // Provider mangling/dropping placeholder: fall back to source, never lose structure.
    let mangled = protected.replace("https", "http");
    let broken = restore_inline_markdown_checked(source, &mangled, &saved);
    assert!(broken.contains("`code()`"));
    assert!(broken.contains("![pic](files/a.png)"));
    // Even when placeholder dropped completely, fallback source keeps all original structures.
    let dropped = protected
        .split("\u{E000}")
        .next()
        .unwrap_or("")
        .to_string();
    let fallback = restore_inline_markdown_checked(source, &dropped, &saved);
    assert_eq!(fallback, source);
}

#[test]
fn table_split_handles_escaped_pipe_and_inline_code_pipe() {
    let cells = split_table_row("| `a|b` | c \\| d | e |");
    assert_eq!(cells, vec!["`a|b`", "c \\| d", "e"]);
}

struct RecordingProvider {
    calls: Mutex<Vec<Vec<String>>>,
}

impl TranslationProvider for RecordingProvider {
    fn translate_batch(&self, texts: &[String]) -> Result<Vec<String>, TranslateError> {
        self.calls.lock().unwrap().push(texts.to_vec());
        Ok(texts.iter().map(|t| format!("译:{t}")).collect())
    }
}

#[derive(Default)]
struct MapCache {
    rows: Mutex<Vec<TranslationRecord>>,
}

impl TranslationCacheBackend for MapCache {
    fn load_translations(
        &self,
        _key: &TranslationKey,
    ) -> Result<HashMap<String, String>, String> {
        Ok(self
            .rows
            .lock()
            .unwrap()
            .iter()
            .map(|r| (r.item_id.clone(), r.translated_text.clone()))
            .collect())
    }
    fn load_translation_records(
        &self,
        _key: &TranslationKey,
    ) -> Result<Vec<TranslationRecord>, String> {
        Ok(self.rows.lock().unwrap().clone())
    }
    fn save_translations(
        &self,
        _key: &TranslationKey,
        rows: &[TranslationRecord],
    ) -> Result<(), String> {
        let mut guard = self.rows.lock().unwrap();
        for row in rows {
            guard.retain(|r| r.item_id != row.item_id || r.item_kind != row.item_kind);
            guard.push(row.clone());
        }
        Ok(())
    }
}

fn key(md: &str) -> TranslationKey {
    TranslationKey {
        clip_id: "clip_structure".into(),
        content_hash: content_hash(md),
        target_lang: "zh-CN".into(),
        engine_key: "free".into(),
    }
}

#[test]
fn pipeline_translates_table_cells_and_list_items_with_versioned_source_hash() {
    let md = "| Name | Link |\n| --- | --- |\n| Alpha | [site](https://example.com) |\n| Beta |  |\n\n1. First item\n2. Second item\n\n> Quote one.\n";
    let blocks = extract_blocks(md);
    let req = PipelineRequest {
        key: key(md),
        blocks: blocks.clone(),
        title: None,
        visible_block_ids: vec!["b0".into()],
        batch_size: 4,
        concurrency: 2,
        force_refresh: false,
    };
    let provider = RecordingProvider {
        calls: Mutex::new(Vec::new()),
    };
    let cache = MapCache::default();
    let outcome = run_pipeline(&req, &provider, &cache, &|_| {}).unwrap();
    assert!(outcome.failed_block_ids.is_empty());
    let table = blocks.iter().find(|b| b.kind == BlockKind::Table).unwrap();
    let expected_units = table.units.len();
    assert_eq!(expected_units, 4, "Name/Link/Alpha/Beta cells are separate units");
    for unit in &table.units {
        assert!(outcome.translations.contains_key(&unit.id), "missing cell {}", unit.id);
    }
    let list = blocks.iter().find(|b| b.kind == BlockKind::List).unwrap();
    for unit in &list.units {
        assert!(outcome.translations.contains_key(&unit.id));
    }
    let quote = blocks.iter().find(|b| b.kind == BlockKind::Blockquote).unwrap();
    for unit in &quote.units {
        assert!(outcome.translations.contains_key(&unit.id));
    }
    // Requests must never contain flattened table row text.
    let all_text: String = provider
        .calls
        .lock()
        .unwrap()
        .iter()
        .flatten()
        .cloned()
        .collect::<Vec<_>>()
        .join("\n");
    assert!(!all_text.contains("Name | Link"), "table must not be flattened into one request: {all_text}");
    assert!(all_text.contains("Alpha"));
    assert!(all_text.contains("First item"));
    // Cache rows carry schema/version + source hash.
    let rows = cache.rows.lock().unwrap().clone();
    assert!(!rows.is_empty());
    assert!(rows.iter().all(|r| r.source_hash.starts_with("v2-structure:preserve-md-v2:")));
    let alpha = table.units.iter().find(|u| u.source == "Alpha").unwrap();
    let row = rows.iter().find(|r| r.item_id == alpha.id).unwrap();
    assert!(record_matches_source(&row.source_hash, "Alpha"));
    assert!(!record_matches_source(&row.source_hash, "Alpha changed"));

    // Second run is 100% cache hit.
    let provider2 = RecordingProvider {
        calls: Mutex::new(Vec::new()),
    };
    let outcome2 = run_pipeline(&req, &provider2, &cache, &|_| {}).unwrap();
    assert!(provider2.calls.lock().unwrap().is_empty());
    assert_eq!(outcome2.translations.len(), outcome.translations.len());

    // Old schema/source-hash cache rows are rejected and re-translated.
    let stale: Vec<TranslationRecord> = rows
        .iter()
        .map(|r| TranslationRecord {
            source_hash: "legacy-plain-hash".to_string(),
            translated_text: "旧译文".to_string(),
            ..r.clone()
        })
        .collect();
    *cache.rows.lock().unwrap() = stale;
    let provider3 = RecordingProvider {
        calls: Mutex::new(Vec::new()),
    };
    let outcome3 = run_pipeline(&req, &provider3, &cache, &|_| {}).unwrap();
    assert!(!provider3.calls.lock().unwrap().is_empty(), "stale cache must be re-translated");
    assert!(outcome3.translations.values().all(|v| v.starts_with("译:")));
}

#[test]
fn long_paragraph_is_chunked_for_requests_and_joined_back() {
    let long = "This is a long paragraph sentence that needs splitting across multiple requests. ".repeat(30);
    let md = format!("{long}\n");
    let blocks = extract_blocks(&md);
    let source = blocks[0].units[0].source.clone();
    assert!(source.chars().count() > 900);
    let chunks = split_text_chunks(&source, 900);
    assert!(chunks.len() >= 3, "chunks={}", chunks.len());
    let req = PipelineRequest {
        key: key(&md),
        blocks,
        title: None,
        visible_block_ids: Vec::new(),
        batch_size: 3,
        concurrency: 2,
        force_refresh: false,
    };
    let provider = RecordingProvider {
        calls: Mutex::new(Vec::new()),
    };
    let cache = MapCache::default();
    let outcome = run_pipeline(&req, &provider, &cache, &|_| {}).unwrap();
    assert!(outcome.failed_block_ids.is_empty());
    assert_eq!(outcome.translations.len(), 1);
    assert!(outcome.translations.get("b0").unwrap().contains("译:"));
    let calls = provider.calls.lock().unwrap();
    let all_texts: Vec<&String> = calls.iter().flatten().collect();
    assert!(all_texts.len() > 1, "long paragraph must be split into multiple chunks");
    assert!(calls.iter().all(|batch| batch.iter().map(|t| t.chars().count()).sum::<usize>() <= 1900));
    assert!(all_texts.iter().all(|t| t.chars().count() <= 950));
}

#[test]
fn structured_export_keeps_tables_lists_and_quotes() {
    let md = "| Name | Value |\n| --- | --- |\n| Alpha | Beta |\n\n- item one\n- item two\n\n> Quote here.\n";
    let blocks = extract_blocks(md);
    let map: HashMap<String, String> = blocks
        .iter()
        .flat_map(|b| b.units.iter())
        .filter(|u| u.translatable)
        .map(|u| (u.id.clone(), format!("译:{}", u.source)))
        .collect();
    let out = append_bilingual_markdown(md, &blocks, &map, TranslationMode::Bilingual);
    assert!(out.contains("| Name | Value |\n| --- | --- |\n| Alpha | Beta |"), "{out}");
    assert!(out.contains("| 译:Name | 译:Value |\n| --- | --- |\n| 译:Alpha | 译:Beta |"), "{out}");
    assert!(out.contains("- item one\n- item two\n\n- 译:item one\n- 译:item two"), "{out}");
    assert!(out.contains("> Quote here.\n\n> 译:Quote here."), "{out}");
    // render_block_markdown is reused by app display logic.
    let table = blocks.iter().find(|b| b.kind == BlockKind::Table).unwrap();
    let rendered = render_block_markdown(table, &map).unwrap();
    assert!(rendered.starts_with("| 译:Name | 译:Value |"));
}

#[test]
fn plan_batches_uses_unit_ids_and_keeps_viewport_first() {
    let md = "| A | B |\n| --- | --- |\n| one | two |\n\n- item a\n- item b\n";
    let blocks = extract_blocks(md);
    let visible = vec![blocks[0].id.clone()];
    let batches = plan_batches(&blocks, &visible, 3);
    assert!(!batches.is_empty());
    assert!(batches[0].visible);
    assert!(batches[0].block_ids.iter().any(|id| id.contains(":r")));
    assert!(batches.iter().flat_map(|b| b.block_ids.iter()).any(|id| id.contains(":i")));
}

#[test]
fn paragraph_with_text_before_inline_image_is_translated_and_keeps_image() {
    let md = "Caption before image ![pic](files/pic.png)

![only image](files/only.png)
";
    let blocks = extract_blocks(md);
    let caption = &blocks[0];
    assert!(caption.translatable, "text + trailing inline image must be translatable");
    assert_eq!(caption.units.len(), 1);
    assert!(caption.units[0].source.contains("![pic](files/pic.png)"));
    let (protected, saved) = protect_inline_markdown(&caption.units[0].source);
    let translated = protected.replace("Caption before image", "图片前的说明");
    let restored = restore_inline_markdown_checked(&caption.units[0].source, &translated, &saved);
    assert!(restored.contains("图片前的说明"));
    assert!(restored.contains("![pic](files/pic.png)"));
    let only_image = &blocks[1];
    assert!(!only_image.translatable, "standalone image block stays skipped");
    assert!(only_image.units.iter().all(|u| !u.translatable));
}
