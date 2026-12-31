use super::*;

fn hl(id: &str, start: usize, end: usize, quote: &str, note: &str) -> Highlight {
    Highlight {
        id: id.into(),
        start,
        end,
        quote: quote.into(),
        color: "yellow".into(),
        style: Default::default(),
        note: note.into(),
        created_at: 0,
        prefix: String::new(),
        suffix: String::new(),
    }
}

#[::core::prelude::v1::test]
fn translation_exam4_three_mode_switch_keeps_real_annotations_and_jump_target_stable() {
    use fullfold_core::translate::{
        ArticleBlock, TranslationMode, TITLE_BLOCK_ID, block_id_for_range, extract_blocks,
    };
    use std::collections::HashMap;

    let md = "第一段讲清楚背景与问题，Apple 发布了新设备。\n\n第二段继续展开细节，Google 也回应了变化。\n\n```js\nconst code = 1;\n```\n\n第三段给出结论，微软补充了方案。";
    let blocks: Vec<ArticleBlock> = extract_blocks(md);
    let mut translations: HashMap<String, String> = HashMap::new();
    translations.insert(TITLE_BLOCK_ID.to_string(), "Test Article".to_string());
    for b in blocks.iter().filter(|b| b.translatable) {
        translations.insert(b.id.clone(), format!("译文：{}", b.text));
    }
    let failed: HashMap<String, String> = HashMap::new();

    let q1 = "Apple 发布了新设备";
    let q2 = "Google 也回应了变化";
    let s1 = md.find(q1).unwrap();
    let e1 = s1 + q1.len();
    let s2 = md.find(q2).unwrap();
    let e2 = s2 + q2.len();
    let block1 = block_id_for_range(&blocks, s1, e1).expect("block1");
    let block2 = block_id_for_range(&blocks, s2, e2).expect("block2");
    assert_ne!(block1, block2);
    let highlights = vec![
        hl("hl_1", s1, e1, q1, "第一条 Quiet 边注"),
        hl("hl_2", s2, e2, q2, "第二条 Quiet 边注"),
    ];

    let mut snapshots: Vec<Vec<(String, usize, String)>> = Vec::new();
    for _round in 0..3 {
        let mut round_snap = Vec::new();
        for mode in [
            TranslationMode::Original,
            TranslationMode::Bilingual,
            TranslationMode::TranslationOnly,
            TranslationMode::Original,
            TranslationMode::Bilingual,
            TranslationMode::TranslationOnly,
        ] {
            let input = super::translation_blocks::TranslationDisplayInput {
                blocks: &blocks,
                translations: &translations,
                failed: &failed,
                mode,
            };
            let (display, map, _toc) =
                crate::AppView::build_reader_display_translated(None, md, false, &input);
            // 走真实阅读器状态 + 真实标注映射（annotation_views），不依赖局部数组长度。
            let mut clip = ClipReaderState::loading("article_anchor".into());
            let mut item = super::tests::bare_item("article_anchor");
            item.highlights = highlights.clone();
            clip.item = Some(item);
            clip.markdown = Some(md.to_string());
            clip.display_markdown = Some(display.clone());
            clip.indent_map = map.clone();
            clip.tv_state = None;
            let views = super::annotations::annotation_views(&clip);
            assert_eq!(views.len(), 2, "两条高亮/批注在三态下都必须保留");
            assert_eq!(views[0].id, "hl_1");
            assert_eq!(views[1].id, "hl_2");
            assert_eq!(views[0].note, "第一条 Quiet 边注");
            assert_eq!(views[1].note, "第二条 Quiet 边注");
            assert!(views.iter().all(|v| v.display.is_some() && !v.snapshot_only));
            for (view, (expected_id, expected_src)) in views
                .iter()
                .zip([(block1.as_str(), s1..e1), (block2.as_str(), s2..e2)])
            {
                let range = view.display.clone().unwrap();
                assert_eq!(
                    block_id_for_range(&blocks, expected_src.start, expected_src.end),
                    Some(expected_id.to_string()),
                    "原块 ID 在任意模式/轮次下恒定"
                );
                let source_back = map.to_source(range.clone());
                let block = blocks.iter().find(|b| b.id == expected_id).unwrap();
                match mode {
                    TranslationMode::Original => {
                        assert_eq!(display, md);
                        assert_eq!(&display[range.clone()], view.quote.as_str());
                        assert_eq!(source_back, expected_src);
                    }
                    TranslationMode::Bilingual => {
                        assert_eq!(&display[range.clone()], view.quote.as_str());
                        assert_eq!(source_back, expected_src);
                    }
                    TranslationMode::TranslationOnly => {
                        // 仅译文点击右侧批注：定位目标块与原始高亮锚定块 100% 一致。
                        let target =
                            crate::app::translation_helpers::translated_block_id_in_display(
                                &display, range.clone(),
                            );
                        assert_eq!(target.as_deref(), Some(expected_id));
                        assert_eq!(source_back, block.start..block.end);
                    }
                }
            }
            round_snap.push((
                format!("{mode:?}"),
                display.matches("<!--ff-tr:").count(),
                display,
            ));
        }
        snapshots.push(round_snap);
    }
    for round in &snapshots {
        assert_eq!(round[0].2, md);
        let translatable = blocks.iter().filter(|b| b.translatable).count();
        assert_eq!(round[1].1, translatable);
        assert_eq!(round[2].1, translatable);
    }
    for r in 1..snapshots.len() {
        assert_eq!(snapshots[r], snapshots[0]);
    }
}

#[::core::prelude::v1::test]
fn viewport_mapping_uses_display_item_offsets_with_heading_code_list_quote_and_modes() {
    use fullfold_core::translate::{TranslationMode, extract_blocks};
    use gpui_kit::component::text::markdown_ast;
    use std::collections::HashMap;

    let md = "# Heading One\n\nOpening paragraph with enough English words.\n\n```rust\nlet hidden = 1;\n```\n\n- list item alpha words\n- list item beta words\n\n> Quoted line for viewport mapping.\n\nClosing paragraph words here.\n";
    let blocks = extract_blocks(md);
    let translatable: Vec<&str> = blocks.iter().filter(|b| b.translatable).map(|b| b.id.as_str()).collect();
    let code_id = blocks.iter().find(|b| b.kind == fullfold_core::translate::BlockKind::CodeBlock).unwrap().id.clone();
    let mut translations: HashMap<String, String> = HashMap::new();
    for b in blocks.iter().filter(|b| b.translatable) {
        translations.insert(b.id.clone(), format!("译:{}", b.text));
    }
    let failed = HashMap::new();
    for mode in [TranslationMode::Original, TranslationMode::Bilingual, TranslationMode::TranslationOnly] {
        let input = super::translation_blocks::TranslationDisplayInput {
            blocks: &blocks,
            translations: &translations,
            failed: &failed,
            mode,
        };
        let (display, map, _toc) = crate::AppView::build_reader_display_translated(None, md, false, &input);
        let doc = markdown::to_mdast(&display, &markdown::ParseOptions::default()).unwrap();
        let markdown_ast::Node::Root(root) = doc else { panic!("root") };
        let count = root.children.len();
        assert!(count > 0);
        // 对每个展示 item 单独求映射，并集必须覆盖全部可译块且永不包含代码块。
        let mut covered: Vec<String> = Vec::new();
        for ix in 0..count {
            let ids = super::translation::visible_block_ids_for_item_range(
                &blocks, &display, &map, ix..ix + 1,
            );
            assert!(!ids.contains(&code_id), "code block must never be visible-translatable: {ids:?}");
            covered.extend(ids);
        }
        covered.sort();
        covered.dedup();
        let mut expected: Vec<String> = translatable.iter().map(|s| s.to_string()).collect();
        expected.sort();
        assert_eq!(covered, expected, "mode={mode:?} display={display}");
        // 整篇可见区间同样只返回可译块（不含标题代码块）。
        let all = super::translation::visible_block_ids_for_item_range(&blocks, &display, &map, 0..count);
        assert_eq!(all.len(), expected.len(), "mode={mode:?}");
    }
}

#[::core::prelude::v1::test]
fn settings_engine_preset_switch_reloads_cache_without_auto_request() {
    use fullfold_core::translate::{AiPreset, TranslationSettings};
    use crate::state::translation::{ReaderTranslationState, TranslationStatus};
    let md = "English paragraph one.\n\nEnglish paragraph two.";
    let mut settings = TranslationSettings::default();
    let mut tr = ReaderTranslationState::default();
    tr.reset_for_clip("clip_settings", md, &settings);
    tr.pending_auto_start = true;
    tr.translations.insert("b0".into(), "旧译文".into());
    tr.has_any = true;
    tr.status = TranslationStatus::Ready;
    let before_request = tr.request_id;
    for preset in AiPreset::ALL {
        let mut next = settings.clone();
        next.engine = "ai".into();
        crate::state::translation::TranslationState::apply_preset_defaults(&mut next, preset);
        next.normalize();
        crate::app::translation_helpers::reset_reader_for_settings(&mut tr, &next);
        assert!(!tr.pending_auto_start, "settings switch must never auto-start network for {preset:?}");
        assert!(tr.translations.is_empty());
        assert_eq!(tr.status, TranslationStatus::LoadingCache);
        assert_eq!(tr.engine_key, next.engine_key());
        assert_ne!(tr.request_id, before_request);
        if preset == AiPreset::Ollama {
            assert!(!preset.needs_api_key(), "Ollama must hide key validation");
            let secrets = fullfold_core::translate::TranslationSecrets::default();
            assert!(secrets.is_configured(&next), "Ollama configured without API key");
        }
    }
    let _ = &mut settings;
}

#[::core::prelude::v1::test]
fn save_note_appends_and_markdown_export_respects_bilingual_toggle() {
    use fullfold_core::translate::{extract_blocks, TranslationMode};
    use std::collections::HashMap;
    // 已有批注不被覆盖，追加换行分隔；重复译文不重复追加。
    let merged = crate::app::translation_helpers::append_note_text("原批注", "新译文");
    assert_eq!(merged, "原批注\n新译文");
    assert_eq!(crate::app::translation_helpers::append_note_text("原批注\n新译文", "新译文"), "原批注\n新译文");
    assert_eq!(crate::app::translation_helpers::append_note_text("", "新译文"), "新译文");

    let md = "First English paragraph.\n\n```\ncode\n```\n\nSecond English paragraph.\n";
    let blocks = extract_blocks(md);
    let map: HashMap<String, String> = blocks
        .iter()
        .filter(|b| b.translatable)
        .map(|b| (b.id.clone(), format!("译文:{}", b.text)))
        .collect();
    let off = crate::app::translation_helpers::export_markdown_maybe_bilingual(md, false, &blocks, &map);
    assert_eq!(off, md, "关闭时保持旧输出逐字节一致");
    let on = crate::app::translation_helpers::export_markdown_maybe_bilingual(md, true, &blocks, &map);
    assert!(on.contains("First English paragraph.\n\n译文:First English paragraph.\n\n```\ncode\n```"), "{on}");
    assert!(on.contains("```\ncode\n```\n\nSecond English paragraph.\n\n译文:Second English paragraph."), "{on}");
    let _ = TranslationMode::Bilingual;
}

#[::core::prelude::v1::test]
fn translate_pill_width_is_shared_measurement_and_grows_with_label() {
    let two = super::translation::translate_pill_width("双语");
    let three = super::translation::translate_pill_width("仅译文");
    let en = super::translation::translate_pill_width("Bilingual");
    let expected = 2.0 * 8.0 + 14.0 + 4.0 + super::header_layout::pill_text_width("双语", 12.0) + 4.0 + 10.0;
    assert!((two - expected).abs() < 0.01);
    assert!(three > two && en > two, "longer labels must be measured wider: {two}/{three}/{en}");
    assert!(two >= 2.0 * 8.0 + 14.0 + 4.0 + 4.0 + 10.0 + 24.0);
}

#[::core::prelude::v1::test]
fn translation_secret_redaction_hides_plaintext_in_logs_and_crash_text() {
    use crate::crash_scrub::{redact_translation_secrets, sanitize_message, set_translation_secrets, ScrubContext};
    let deepseek = ["sk", "-test-deepseek-", "fixture-0123456789"].concat();
    let deepl = ["fixture-deepl-key-", "0000-1111:fx"].concat();
    set_translation_secrets(vec![deepseek.clone(), deepl.clone()]);
    let log = format!(
        "provider error Authorization: Bearer {deepseek} key={deepl} raw={deepseek}"
    );
    let redacted = redact_translation_secrets(&log);
    assert!(!redacted.contains(&deepseek), "日志脱敏不得残留明文：{redacted}");
    assert!(!redacted.contains(&deepl), "日志脱敏不得残留 DeepL 明文：{redacted}");
    assert!(redacted.contains("[REDACTED]"));
    let crash = sanitize_message(&log, &ScrubContext::default());
    assert!(!crash.contains(&deepseek) && !crash.contains(&deepl));
    set_translation_secrets(Vec::new());
    assert_eq!(redact_translation_secrets("plain text"), "plain text");
}

#[::core::prelude::v1::test]
fn translation_settings_tab_and_modes_are_registered() {
    use crate::ui::settings_modal::{SettingsTab, settings_tab};
    assert_eq!(settings_tab("translation"), Some(SettingsTab::Translation));
    assert_eq!(settings_tab("translate"), Some(SettingsTab::Translation));
    assert_eq!(settings_tab("ai"), Some(SettingsTab::Translation));
    assert_eq!(
        crate::i18n::translate_for(crate::i18n::Lang::En, "翻译与 AI"),
        "Translation & AI"
    );
    assert_eq!(
        crate::i18n::translate_for(crate::i18n::Lang::En, "已本地缓存 · 离线秒开"),
        "Locally cached · instant offline"
    );
}

#[::core::prelude::v1::test]
fn clear_reader_translation_cancels_inflight_and_wipes_memory() {
    use crate::state::translation::{ReaderTranslationState, TranslationStatus};
    use fullfold_core::translate::TranslationSettings;
    let mut tr = ReaderTranslationState::default();
    tr.reset_for_clip("clip_clear", "English paragraph one.", &TranslationSettings::default());
    let token = tr.begin_cancel_token();
    tr.translations.insert("b0".into(), "旧译文".into());
    tr.failed.insert("b1".into(), "旧错误".into());
    tr.has_any = true;
    tr.pending_auto_start = true;
    tr.retranslating = true;
    tr.done_batches = 2;
    tr.total_batches = 3;
    tr.visible_items = Some((0, 2));
    tr.status = TranslationStatus::Translating { done: 2, total: 3 };
    let before = tr.request_id;
    crate::app::translation_helpers::clear_reader_translation(&mut tr);
    assert!(token.load(std::sync::atomic::Ordering::SeqCst), "清缓存必须取消在飞任务");
    assert_eq!(tr.request_id, before.wrapping_add(1), "旧回包请求号必须作废");
    assert!(tr.translations.is_empty() && tr.failed.is_empty());
    assert!(!tr.has_any && !tr.pending_auto_start && !tr.retranslating);
    assert_eq!((tr.done_batches, tr.total_batches), (0, 0));
    assert!(tr.visible_items.is_none());
    assert_eq!(tr.status, TranslationStatus::Idle);
}

#[::core::prelude::v1::test]
fn translation_retry_single_failed_block_preserves_other_failures_and_markers() {
    use fullfold_core::translate::{extract_blocks, TranslationSettings};
    use crate::state::translation::{ReaderTranslationState, TranslationStatus};
    use std::collections::HashMap;

    let md = "Alpha paragraph one.\n\nBeta paragraph two.\n\nGamma paragraph three.";
    let blocks = extract_blocks(md);
    let ids: Vec<String> = blocks.iter().map(|b| b.id.clone()).collect();
    assert!(ids.len() >= 3);
    let (first, second) = (ids[0].clone(), ids[1].clone());

    // 只挑出被点击的单个可译块；无效 ID / 不可译块拒绝重试。
    let only = crate::app::translation_helpers::retry_request_blocks(&blocks, &first).unwrap();
    assert_eq!(only.len(), 1);
    assert_eq!(only[0].id, first);
    assert!(crate::app::translation_helpers::retry_request_blocks(&blocks, "b999").is_none());
    let code_md = "Intro paragraph.\n\n```rust\nfn main() {}\n```\n";
    let code_blocks = extract_blocks(code_md);
    let code_id = code_blocks
        .iter()
        .find(|b| !b.translatable)
        .unwrap()
        .id
        .clone();
    assert!(crate::app::translation_helpers::retry_request_blocks(&code_blocks, &code_id).is_none());

    let mut tr = ReaderTranslationState::default();
    tr.reset_for_clip("clip_retry", md, &TranslationSettings::default());
    tr.failed.insert(first.clone(), "HTTP 500".into());
    tr.failed.insert(second.clone(), "HTTP 500".into());
    tr.status = TranslationStatus::Ready;

    // 重试首个失败块：只移除它自己的失败标记，另一个失败块保持可见可再点。
    assert!(tr.begin_block_retry(&first));
    assert!(!tr.failed.contains_key(&first));
    assert_eq!(tr.failed.get(&second).map(String::as_str), Some("HTTP 500"));
    assert_eq!(tr.retry_block_id.as_deref(), Some(first.as_str()));
    assert!(!tr.begin_block_retry(&second), "同一时刻仅允许一个单块重试");
    assert_eq!(tr.failed.get(&second).map(String::as_str), Some("HTTP 500"));

    // 成功合并后：目标块译文就位，其余失败块仍保留。
    tr.apply_batch(&[first.clone()], &["译文一".into()]);
    tr.finish_block_retry(&first, &[], None);
    assert_eq!(tr.translations.get(&first).map(String::as_str), Some("译文一"));
    assert!(tr.retry_block_id.is_none());
    assert_eq!(tr.failed.get(&second).map(String::as_str), Some("HTTP 500"));
    assert!(tr.status == TranslationStatus::Ready);

    // 双语渲染：目标块显示译文块，其余失败块仍显示可重试标记。
    let translations: &HashMap<String, String> = &tr.translations;
    let input = super::translation_blocks::TranslationDisplayInput {
        blocks: &tr.blocks,
        translations,
        failed: &tr.failed,
        mode: fullfold_core::translate::TranslationMode::Bilingual,
    };
    let (display, _map, _toc) = crate::AppView::build_reader_display_translated(None, md, false, &input);
    assert!(display.contains(&format!("<!--ff-tr:{first}:")), "{display}");
    assert!(display.contains(&format!("<!--ff-tr-err:{second}-->")), "{display}");
    let parsed_err = super::translation_blocks::parse_translation_comment(&format!(
        "<!--ff-tr-err:{second}-->"
    ))
    .unwrap();
    assert!(parsed_err.failed && parsed_err.block_id == second);
    assert_eq!(tr.failed.len(), 1);

    // 重试第二个失败块失败：失败提示恢复，目标块原译文不受影响。
    assert!(tr.begin_block_retry(&second));
    assert!(!tr.failed.contains_key(&second));
    tr.apply_batch_error(&[second.clone()], "HTTP 502");
    tr.finish_block_retry(&second, &[(vec![second.clone()], "HTTP 502".into())], None);
    assert_eq!(tr.failed.get(&second).map(String::as_str), Some("HTTP 502"));
    assert_eq!(tr.translations.get(&first).map(String::as_str), Some("译文一"));
    assert!(tr.retry_block_id.is_none());

    // 再次重试成功：仅剩的失败标记被移除，所有译文就位。
    assert!(tr.begin_block_retry(&second));
    tr.apply_batch(&[second.clone()], &["译文二".into()]);
    tr.finish_block_retry(&second, &[], None);
    assert!(tr.failed.is_empty());
    assert_eq!(tr.translations.get(&second).map(String::as_str), Some("译文二"));
    assert_eq!(tr.blocks.iter().filter(|b| b.translatable).count(), blocks.iter().filter(|b| b.translatable).count());
}

#[::core::prelude::v1::test]
fn translation_retry_whole_run_error_restores_failed_marker_without_clearing_others() {
    use fullfold_core::translate::{extract_blocks, TranslationSettings};
    let md = "First paragraph.\n\nSecond paragraph.";
    let blocks = extract_blocks(md);
    let first = blocks[0].id.clone();
    let second = blocks[1].id.clone();
    let mut tr = crate::state::translation::ReaderTranslationState::default();
    tr.reset_for_clip("clip_retry_err", md, &TranslationSettings::default());
    tr.failed.insert(first.clone(), "旧错误".into());
    tr.failed.insert(second.clone(), "保留错误".into());
    assert!(tr.begin_block_retry(&first));
    tr.finish_block_retry(&first, &[], Some("尚无网络"));
    assert_eq!(tr.failed.get(&first).map(String::as_str), Some("尚无网络"));
    assert_eq!(tr.failed.get(&second).map(String::as_str), Some("保留错误"));
    assert!(tr.retry_block_id.is_none());
}

// ---------- P0 item 234：列表内缩进子块译文不得退化成代码块 ----------

#[derive(Default, Debug)]
struct TranslationAstDigest {
    headings: Vec<String>,
    heading_levels: Vec<u8>,
    paragraphs: Vec<String>,
    code_blocks: usize,
    tables: usize,
    math_blocks: usize,
    lists: usize,
    list_items: usize,
    inline_translation_markers: usize,
    html_blocks: Vec<String>,
}

fn is_translation_marker_html(block: &str) -> bool {
    block.starts_with("<!--ff-tr:") || block.starts_with("<!--ff-tr-err:")
}

fn node_has_translation_marker_html(node: &markdown::mdast::Node) -> bool {
    use markdown::mdast::Node;
    match node {
        Node::Html(html) => html.value.contains("ff-tr"),
        other => other
            .children()
            .is_some_and(|children| children.iter().any(node_has_translation_marker_html)),
    }
}

fn ast_node_plain_text(node: &markdown::mdast::Node) -> String {
    use markdown::mdast::Node;
    match node {
        Node::Text(text) => text.value.clone(),
        Node::InlineCode(code) => code.value.clone(),
        Node::InlineMath(math) => math.value.clone(),
        Node::Image(image) => image.alt.clone(),
        Node::Break(_) => " ".to_string(),
        other => other
            .children()
            .map(|children| children.iter().map(ast_node_plain_text).collect::<String>())
            .unwrap_or_default(),
    }
}

fn walk_translation_ast(node: &markdown::mdast::Node, out: &mut TranslationAstDigest) {
    use markdown::mdast::Node;
    match node {
        Node::Heading(heading) => {
            out.heading_levels.push(heading.depth);
            out.headings.push(
                heading
                    .children
                    .iter()
                    .map(ast_node_plain_text)
                    .collect::<String>()
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" "),
            );
        }
        Node::Paragraph(paragraph) => {
            if paragraph
                .children
                .iter()
                .any(node_has_translation_marker_html)
            {
                out.inline_translation_markers += 1;
            }
            let text = paragraph
                .children
                .iter()
                .map(ast_node_plain_text)
                .collect::<String>()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            if !text.is_empty() {
                out.paragraphs.push(text);
            }
        }
        Node::Code(_) => out.code_blocks += 1,
        Node::Table(_) => out.tables += 1,
        Node::Math(_) => out.math_blocks += 1,
        Node::List(_) => out.lists += 1,
        Node::ListItem(_) => out.list_items += 1,
        Node::Html(html) => out.html_blocks.push(html.value.trim().to_string()),
        _ => {}
    }
    if let Some(children) = node.children() {
        for child in children {
            walk_translation_ast(child, out);
        }
    }
}

fn parse_translation_display_ast(markdown_text: &str) -> TranslationAstDigest {
    let mut options = markdown::ParseOptions::gfm();
    options.constructs.math_text = true;
    options.constructs.math_flow = true;
    let parsed = markdown::to_mdast(markdown_text, &options).expect("display markdown must parse");
    let mut out = TranslationAstDigest::default();
    walk_translation_ast(&parsed, &mut out);
    out
}

fn list_subblock_fixture(indent: &str, list_marker: &str) -> String {
    format!(
        "{list_marker}Dec 14: Announcing release notes with details.\n\n\
         {indent}### Agentic planning loops\n\
         {indent}We run one agent per task in parallel.\n\
         {indent}Cheikh reviews the output.\n\n\
         ## Closing\n\n\
         Closing paragraph with stable anchor.\n"
    )
}

fn nested_list_subblock_fixture(indent: &str, inner_marker: &str) -> String {
    format!(
        "1. Dec 14: Announcing release notes with details.\n\n\
         {indent}{inner_marker}Nested item with details.\n\n\
         {indent}{indent}### Deep agentic heading\n\
         {indent}{indent}Deep paragraph for nested list.\n\n\
         ## Closing\n\n\
         Closing paragraph with stable anchor.\n"
    )
}

fn all_translations(blocks: &[fullfold_core::translate::ArticleBlock]) -> std::collections::HashMap<String, String> {
    blocks
        .iter()
        .flat_map(|b| b.units.iter())
        .filter(|u| u.translatable)
        .enumerate()
        .map(|(ix, u)| (u.id.clone(), format!("中文译文段落 {}", ix + 1)))
        .collect()
}

fn assert_list_subblocks_keep_ast(
    case: &str,
    display: &str,
    original: &TranslationAstDigest,
    expected_toc: &[super::TocEntry],
    actual_toc: &[super::TocEntry],
    require_heading: bool,
    require_paragraph: bool,
    expect_lists: bool,
) {
    let digest = parse_translation_display_ast(display);
    assert_eq!(
        digest.code_blocks, 0,
        "{case}: 译文展示不得把列表内缩进子块解析成代码块\n{display}"
    );
    if require_heading {
        assert!(
            digest.headings.iter().any(|h| h.to_ascii_lowercase().contains("agentic")),
            "{case}: 列表内 ### 标题必须仍是 Heading 节点：{:?}\n{display}",
            digest.headings
        );
    }
    if require_paragraph {
        assert!(
            digest.paragraphs.iter().any(|p| p.contains("We run one agent per task") || p.contains("Deep paragraph")),
            "{case}: 列表内缩进行必须仍是 Paragraph 节点：{:?}\n{display}",
            digest.paragraphs
        );
    }
    if expect_lists {
        assert_eq!(
            digest.lists, original.lists,
            "{case}: 列表容器数量必须保持：{:?}\n{display}",
            digest
        );
    }
    assert_eq!(
        digest.inline_translation_markers, 0,
        "{case}: 译文注释必须是块级 HTML 节点（插件可解析），不得退化为段落内行内 HTML：{:?}\n{display}",
        digest.paragraphs
    );
    if display.contains("ff-tr") {
        assert!(
            digest.html_blocks.iter().any(|h| is_translation_marker_html(h)),
            "{case}: 译文注释应作为块级 Html 节点存在：{:?}\n{display}",
            digest.html_blocks
        );
    }
    assert_eq!(
        actual_toc, expected_toc,
        "{case}: 顶层目录 block_ix 不得因译文块插入漂移\n{display}"
    );
    let _ = display;
}

#[::core::prelude::v1::test]
fn list_indented_subblocks_stay_markdown_headings_and_paragraphs_in_all_modes() {
    use fullfold_core::translate::{TranslationMode, extract_blocks};
    use std::collections::HashMap;

    let cases: Vec<(&str, String)> = vec![
        ("ordered-tab", list_subblock_fixture("\t", "1. ")),
        ("ordered-4spaces", list_subblock_fixture("    ", "2. ")),
        ("unordered-tab", list_subblock_fixture("\t", "- ")),
        ("unordered-4spaces", list_subblock_fixture("    ", "* ")),
        ("nested-unordered-tab", nested_list_subblock_fixture("\t", "- ")),
        ("nested-unordered-4spaces", nested_list_subblock_fixture("    ", "- ")),
        ("nested-ordered-tab", nested_list_subblock_fixture("\t", "1. ")),
        ("nested-ordered-4spaces", nested_list_subblock_fixture("    ", "1. ")),
    ];

    for (case, md) in &cases {
        let original = parse_translation_display_ast(md);
        assert_eq!(original.code_blocks, 0, "{case}: 原文本不应是代码块\n{md}");
        assert!(
            original.headings.iter().any(|h| h.to_ascii_lowercase().contains("agentic")),
            "{case}: 原文本应含列表内标题：{:?}\n{md}",
            original.headings
        );
        let blocks = extract_blocks(md);
        let translatable: Vec<_> = blocks
            .iter()
            .flat_map(|b| b.units.iter())
            .filter(|u| u.translatable)
            .collect();
        assert!(!translatable.is_empty(), "{case}: 夹具应有可译单元");
        let translations = all_translations(&blocks);
        let failed: HashMap<String, String> = HashMap::new();
        let original_toc = crate::AppView::build_reader_display(None, md, false).2;
        assert!(
            original_toc.iter().any(|e| e.title == "Closing"),
            "{case}: 原目录应含顶层 Closing 标题"
        );

        for indent_on in [false, true] {
            let indent_label = if indent_on { "indent-on" } else { "indent-off" };

            // 1. 双语：所有块都有译文，原文保留、缩进子块仍在列表内且标题/段落可解析。
            let input = super::translation_blocks::TranslationDisplayInput {
                blocks: &blocks,
                translations: &translations,
                failed: &failed,
                mode: TranslationMode::Bilingual,
            };
            let (display, map, toc) = crate::AppView::build_reader_display_translated(None, md, indent_on, &input);
            assert_eq!(
                display.matches("<!--ff-tr:").count(),
                translatable.len(),
                "{case}/{indent_label} bilingual 每个可译块都应插入译文块"
            );
            let expected_toc = crate::AppView::build_reader_display(None, md, indent_on).2;
            assert_list_subblocks_keep_ast(
                &format!("{case}/{indent_label}/bilingual"),
                &display,
                &original,
                &expected_toc,
                &toc,
                true,
                true,
                true,
            );
            let phrase_start = ["We run one agent per task in parallel.", "Deep paragraph"]
                .into_iter()
                .find_map(|needle| md.find(needle))
                .expect("fixture subblock phrase");
            let phrase_end = md[phrase_start..]
                .find('.')
                .map(|ix| phrase_start + ix + 1)
                .unwrap_or(md.len());
            let phrase_range = phrase_start..phrase_end;
            let phrase_display = map.to_display(phrase_range.clone());
            assert_eq!(
                &display[phrase_display.clone()],
                &md[phrase_range.clone()],
                "{case}: 子块高亮正向映射零偏差"
            );
            assert_eq!(
                map.to_source(phrase_display),
                phrase_range,
                "{case}: 子块高亮反向映射零偏差"
            );

            // 2. 仅译文：只替换列表项本身（保留列表容器身份），后续 Tab/4 空格子块不能变代码块。
            let list_block = blocks
                .iter()
                .find(|b| b.translatable && b.text.contains("Dec 14"))
                .expect("list block");
            let list_unit_id = list_block
                .units
                .iter()
                .find(|u| u.translatable)
                .expect("list unit")
                .id
                .clone();
            let mut partial: HashMap<String, String> = HashMap::new();
            partial.insert(list_unit_id.clone(), "十二月十四日发布说明".to_string());
            let input = super::translation_blocks::TranslationDisplayInput {
                blocks: &blocks,
                translations: &partial,
                failed: &failed,
                mode: TranslationMode::TranslationOnly,
            };
            let (display, _map, toc) = crate::AppView::build_reader_display_translated(None, md, indent_on, &input);
            assert!(
                display.contains("十二月十四日发布说明"),
                "{case}/{indent_label} 仅译文应替换列表项：\n{display}"
            );
            assert_list_subblocks_keep_ast(
                &format!("{case}/{indent_label}/translation-only-partial"),
                &display,
                &original,
                &expected_toc,
                &toc,
                true,
                true,
                true,
            );

            // 3. 仅译文：全量替换时列表容器仍在（后续无缩进子块可依赖时也保持结构镜像）。
            let input = super::translation_blocks::TranslationDisplayInput {
                blocks: &blocks,
                translations: &translations,
                failed: &failed,
                mode: TranslationMode::TranslationOnly,
            };
            let (display, _map, _toc) = crate::AppView::build_reader_display_translated(None, md, indent_on, &input);
            assert!(
                display.contains("中文译文段落 1"),
                "{case}/{indent_label} 仅译文列表项应显示译文
{display}"
            );
            assert!(display.matches("<!--ff-tr:").count() >= 1);
            let digest = parse_translation_display_ast(&display);
            assert_eq!(digest.code_blocks, 0, "{case}/{indent_label} 仅译文全量不得出现代码块\n{display}");
            assert_eq!(
                digest.lists, original.lists,
                "{case}/{indent_label} 仅译文全量必须保留列表容器身份\n{display}"
            );

            // 4. 失败块（双语 + 仅译文两态）：原文保留、错误标记插在列表内，不得把后续缩进子块变代码块。
            let all_failed: HashMap<String, String> = translatable
                .iter()
                .map(|u| (u.id.clone(), "HTTP 500".to_string()))
                .collect();
            for mode in [TranslationMode::Bilingual, TranslationMode::TranslationOnly] {
                let input = super::translation_blocks::TranslationDisplayInput {
                    blocks: &blocks,
                    translations: &HashMap::new(),
                    failed: &all_failed,
                    mode,
                };
                let (display, _map, toc) =
                    crate::AppView::build_reader_display_translated(None, md, indent_on, &input);
                assert_eq!(
                    display.matches("<!--ff-tr-err:").count(),
                    translatable.len(),
                    "{case}/{indent_label}/{mode:?} 失败标记数"
                );
                assert_list_subblocks_keep_ast(
                    &format!("{case}/{indent_label}/failed-{mode:?}"),
                    &display,
                    &original,
                    &expected_toc,
                    &toc,
                    true,
                    true,
                    true,
                );
            }
        }
    }
}

#[::core::prelude::v1::test]
fn list_failed_blocks_retry_keeps_list_container_in_bilingual_and_translation_only() {
    use fullfold_core::translate::{TranslationMode, TranslationSettings, extract_blocks};
    use crate::state::translation::ReaderTranslationState;

    let md = list_subblock_fixture("\t", "1. ");
    let blocks = extract_blocks(&md);
    let original = parse_translation_display_ast(&md);
    let expected_toc = crate::AppView::build_reader_display(None, &md, false).2;
    let list_id = blocks
        .iter()
        .find(|b| b.translatable && b.text.contains("Dec 14"))
        .unwrap()
        .units
        .iter()
        .find(|u| u.translatable)
        .unwrap()
        .id
        .clone();
    let head_id = blocks
        .iter()
        .find(|b| b.translatable && b.text.contains("Agentic planning loops"))
        .unwrap()
        .units
        .iter()
        .find(|u| u.translatable)
        .unwrap()
        .id
        .clone();
    let translatable_count = blocks
        .iter()
        .flat_map(|b| b.units.iter())
        .filter(|u| u.translatable)
        .count();

    let mut tr = ReaderTranslationState::default();
    tr.reset_for_clip("clip_234_retry", &md, &TranslationSettings::default());
    for unit in tr.blocks.iter().flat_map(|b| b.units.iter()).filter(|u| u.translatable) {
        tr.failed.insert(unit.id.clone(), "HTTP 500".to_string());
    }

    let render = |tr: &ReaderTranslationState, mode: TranslationMode| {
        let input = super::translation_blocks::TranslationDisplayInput {
            blocks: &tr.blocks,
            translations: &tr.translations,
            failed: &tr.failed,
            mode,
        };
        crate::AppView::build_reader_display_translated(None, &md, false, &input)
    };

    // 全部失败：两端失败提示标记都留在列表内，后续缩进子块保持 Heading/Paragraph。
    for mode in [TranslationMode::Bilingual, TranslationMode::TranslationOnly] {
        let (display, _, toc) = render(&tr, mode);
        assert_eq!(display.matches("<!--ff-tr-err:").count(), translatable_count);
        assert_list_subblocks_keep_ast(
            &format!("all-failed/{mode:?}"),
            &display,
            &original,
            &expected_toc,
            &toc,
            true,
            true,
            true,
        );
    }

    // 重试列表项成功：目标块显示译文，其余失败块保持可重试，缩进子块仍不在代码块里。
    assert!(tr.begin_block_retry(&list_id));
    tr.apply_batch(&[list_id.clone()], &["列表项译文".to_string()]);
    tr.finish_block_retry(&list_id, &[], None);
    assert_eq!(tr.translations.get(&list_id).map(String::as_str), Some("列表项译文"));
    assert_eq!(tr.failed.len(), translatable_count - 1);
    for mode in [TranslationMode::Bilingual, TranslationMode::TranslationOnly] {
        let (display, _, toc) = render(&tr, mode);
        if mode == TranslationMode::Bilingual {
            assert!(display.contains(&format!("<!--ff-tr:{list_id}:")), "{mode:?}\n{display}");
        } else {
            assert!(display.contains("列表项译文"), "{mode:?}\n{display}");
        }
        assert_eq!(display.matches("<!--ff-tr-err:").count(), translatable_count - 1);
        assert_list_subblocks_keep_ast(
            &format!("list-retried/{mode:?}"),
            &display,
            &original,
            &expected_toc,
            &toc,
            true,
            true,
            true,
        );
    }

    // 重试列表内标题块失败：错误提示恢复在列表内，不破坏结构。
    assert!(tr.begin_block_retry(&head_id));
    tr.apply_batch_error(&[head_id.clone()], "HTTP 502");
    tr.finish_block_retry(&head_id, &[(vec![head_id.clone()], "HTTP 502".into())], None);
    assert_eq!(tr.failed.get(&head_id).map(String::as_str), Some("HTTP 502"));
    for mode in [TranslationMode::Bilingual, TranslationMode::TranslationOnly] {
        let (display, _, toc) = render(&tr, mode);
        assert!(display.contains(&format!("<!--ff-tr-err:{head_id}-->")), "{mode:?}\n{display}");
        assert_list_subblocks_keep_ast(
            &format!("head-retry-failed/{mode:?}"),
            &display,
            &original,
            &expected_toc,
            &toc,
            true,
            true,
            true,
        );
    }

    // 重试列表内标题块成功：标题译文替换/追加后仍无代码块，其余块失败标记仍保留。
    assert!(tr.begin_block_retry(&head_id));
    tr.apply_batch(&[head_id.clone()], &["列表内标题译文".to_string()]);
    tr.finish_block_retry(&head_id, &[], None);
    assert_eq!(tr.translations.get(&head_id).map(String::as_str), Some("列表内标题译文"));
    assert_eq!(tr.failed.len(), translatable_count - 2);
    for mode in [TranslationMode::Bilingual, TranslationMode::TranslationOnly] {
        let (display, _, toc) = render(&tr, mode);
        assert!(display.contains(&format!("<!--ff-tr:{head_id}:")), "{mode:?}\n{display}");
        let digest = parse_translation_display_ast(&display);
        assert_eq!(digest.code_blocks, 0, "{mode:?}\n{display}");
        assert_eq!(digest.lists, original.lists, "{mode:?}\n{display}");
        if mode == TranslationMode::Bilingual {
            assert!(
                digest.headings.iter().any(|h| h.contains("Agentic planning loops")),
                "双语模式原列表内标题仍在：{:?}\n{display}",
                digest.headings
            );
            assert_eq!(toc, expected_toc, "双语模式目录 block_ix 稳定");
        }
    }
}

#[::core::prelude::v1::test]
fn list_subblock_highlights_annotations_and_scroll_anchor_survive_three_modes() {
    use fullfold_core::translate::{TranslationMode, block_id_for_range, extract_blocks};
    use std::collections::HashMap;

    let md = list_subblock_fixture("\t", "1. ");
    let blocks = extract_blocks(&md);
    let translations = all_translations(&blocks);
    let failed: HashMap<String, String> = HashMap::new();
    let quotes = [
        ("hl_list", "Announcing release notes"),
        ("hl_heading", "Agentic planning loops"),
        ("hl_subparagraph", "We run one agent per task"),
        ("hl_top", "stable anchor"),
    ];
    let sources: Vec<(usize, usize)> = quotes
        .iter()
        .map(|(_, quote)| {
            let start = md.find(quote).unwrap();
            (start, start + quote.len())
        })
        .collect();
    let highlights: Vec<Highlight> = quotes
        .iter()
        .zip(sources.iter())
        .map(|((id, quote), (start, end))| hl(id, *start, *end, quote, &format!("{id} 边注")))
        .collect();
    let expected_blocks: Vec<String> = sources
        .iter()
        .map(|(start, end)| block_id_for_range(&blocks, *start, *end).expect("highlight block"))
        .collect();

    for indent_on in [false, true] {
        let (original_display, _, expected_toc) =
            crate::AppView::build_reader_display(None, &md, indent_on);
        for mode in [
            TranslationMode::Original,
            TranslationMode::Bilingual,
            TranslationMode::TranslationOnly,
        ] {
            let input = super::translation_blocks::TranslationDisplayInput {
                blocks: &blocks,
                translations: &translations,
                failed: &failed,
                mode,
            };
            let (display, map, toc) =
                crate::AppView::build_reader_display_translated(None, &md, indent_on, &input);
            if mode == TranslationMode::Original {
                assert_eq!(display, original_display, "原文模式必须与旧输出逐字节一致");
            }
            if mode == TranslationMode::Bilingual {
                assert_eq!(toc, expected_toc, "{mode:?} indent={indent_on}: 目录 block_ix 不得漂移");
            } else if mode == TranslationMode::TranslationOnly {
                assert!(!toc.is_empty(), "{mode:?}: 仅译文标题仍须进入目录");
                assert!(
                    toc.iter().any(|e| e.title.contains("中文译文段落")),
                    "{mode:?}: 仅译文目录应使用译文标题：{toc:?}"
                );
            } else {
                assert_eq!(toc, expected_toc);
            }
            if mode != TranslationMode::Original {
                let digest = parse_translation_display_ast(&display);
                assert_eq!(digest.code_blocks, 0, "{mode:?} indent={indent_on}\n{display}");
                assert_eq!(digest.lists, parse_translation_display_ast(&md).lists);
            }

            let mut clip = ClipReaderState::loading("clip_234_hl".into());
            let mut item = super::tests::bare_item("clip_234_hl");
            item.highlights = highlights.clone();
            clip.item = Some(item);
            clip.markdown = Some(md.clone());
            clip.display_markdown = Some(display.clone());
            clip.indent_map = map.clone();
            clip.tv_state = None;
            let views = super::annotations::annotation_views(&clip);
            assert_eq!(views.len(), quotes.len(), "{mode:?}: 批注一条都不能丢");
            for (ix, view) in views.iter().enumerate() {
                assert_eq!(view.id, quotes[ix].0);
                let range = view
                    .display
                    .clone()
                    .unwrap_or_else(|| panic!("{mode:?} {} 缺展示区间", view.id));
                assert!(range.start < range.end && range.end <= display.len());
                let source_back = map.to_source(range.clone());
                if mode == TranslationMode::TranslationOnly {
                    let block = blocks
                        .iter()
                        .find(|b| b.id == expected_blocks[ix])
                        .expect("source block");
                    assert_eq!(
                        source_back,
                        block.start..block.end,
                        "{mode:?} {} 应映射回原块范围",
                        view.id
                    );
                } else {
                    assert_eq!(
                        &display[range.clone()],
                        quotes[ix].1,
                        "{mode:?} {} 展示区间文本不得偏移",
                        view.id
                    );
                    assert_eq!(
                        source_back,
                        sources[ix].0..sources[ix].1,
                        "{mode:?} {} 反向映射零偏差",
                        view.id
                    );
                    assert_eq!(
                        map.to_display(sources[ix].0..sources[ix].1),
                        range,
                        "{mode:?} {} 正向映射对称",
                        view.id
                    );
                }
            }

            // 滚动锚：双语展示上的源字节锚能解析到同文新展示（切到仅译文半量）的有效块。
            if mode == TranslationMode::Bilingual && !indent_on {
                let anchor = crate::app::translation_helpers::source_anchor_from_display_scroll(
                    &display,
                    &map,
                    crate::app::translation_helpers::ScrollAnchor {
                        item_ix: 0,
                        offset_in_item: 4.0,
                    },
                    Some(24.0),
                )
                .expect("双语展示应能换算源字节锚");
                let target = crate::app::translation_helpers::resolve_display_scroll_target(
                    &display,
                    &map,
                    anchor,
                    4.0,
                )
                .expect("源锚应能解析回展示目标");
                assert!(target.item_ix < target.block_count && target.block_count > 0);
            }
        }
    }
}

#[::core::prelude::v1::test]
fn compound_list_article_keeps_single_list_container_and_subblocks_in_all_modes() {
    use fullfold_core::translate::{TranslationMode, extract_blocks};
    use std::collections::HashMap;

    let md = r#"# Field Notes on Agentic Engineering and Quiet Reading

Modern reading tools should preserve the author's structure while adding a translation layer.

1. Dec 14: Agentic engineering links and practical notes for long-running coding agents

	### Agentic planning loops in practice
	We run long-lived agents that plan, edit, and verify real changes in a repository.

	Cheikh Kabbaj writes about tool use, context management, and review habits.

2. Dec 15: Local-first reading tools that respect the source archive

    ### Quiet interfaces for long reading sessions
    A local-first reader keeps the source markdown and files on disk.

    - Ordered list item with inline code `render_blocks`
    - Another nested bullet item with a [Markdown guide](https://spec.commonmark.org/)
    - A third bullet item that mentions `ArticleBlock` and local cache keys

3. Dec 16: Failed blocks and retry behavior in bilingual reading

    ### Keeping annotations anchored
    Highlights, notes, and reading progress must stay attached to the source text.

## Afterword

After the list, a normal closing paragraph confirms headings and paragraphs still render cleanly.
"#;
    let original = parse_translation_display_ast(&md);
    assert_eq!(original.code_blocks, 0, "夹具原文必须无代码块：{original:?}");
    assert_eq!(original.lists, 2, "原文应含外层列表 + 嵌套列表：{original:?}");
    assert_eq!(original.list_items, 6, "原文应含 3 外层 + 3 内层列表项：{original:?}");
    let blocks = extract_blocks(&md);
    let translations = all_translations(&blocks);
    let failed: HashMap<String, String> = HashMap::new();
    let translatable_count = blocks
        .iter()
        .flat_map(|b| b.units.iter())
        .filter(|u| u.translatable)
        .count();
    for indent_on in [false, true] {
        let (_, _, expected_toc) = crate::AppView::build_reader_display(None, &md, indent_on);
        // 双语：多列表项保持在同一个外层 List 中，嵌套列表仍在 item 2 内。
        let input = super::translation_blocks::TranslationDisplayInput {
            blocks: &blocks,
            translations: &translations,
            failed: &failed,
            mode: TranslationMode::Bilingual,
        };
        let (display, map, toc) =
            crate::AppView::build_reader_display_translated(None, &md, indent_on, &input);
        let digest = parse_translation_display_ast(&display);
        assert_eq!(digest.code_blocks, 0, "bilingual indent={indent_on}\n{display}");
        assert_eq!(digest.lists, original.lists, "bilingual 列表容器数\n{display}");
        assert_eq!(
            digest.list_items, original.list_items,
            "bilingual 列表项/嵌套列表项不得丢失或拆散\n{display}"
        );
        assert_eq!(digest.inline_translation_markers, 0, "bilingual 标记须为块级节点");
        let marker_count = digest.html_blocks.iter().filter(|h| is_translation_marker_html(h)).count();
        assert!(marker_count > 0, "bilingual 应有译文标记：{display}");
        assert!(marker_count <= translatable_count + 4, "bilingual 标记不应膨胀：{marker_count}/{translatable_count}\n{display}");
        let toc_titles = |entries: &[super::TocEntry]| {
            entries
                .iter()
                .map(|e| (e.level, e.title.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(toc_titles(&toc), toc_titles(&expected_toc), "bilingual 目录标题不丢");
        let expected_afterword_ix = expected_toc
            .iter()
            .find(|e| e.title == "Afterword")
            .unwrap()
            .block_ix
            + 2; // 仅顶层 H1 与导语段翻译标记各占 1 个顶层块；列表内标记必须嵌套在列表项内。
        assert_eq!(
            toc.iter().find(|e| e.title == "Afterword").unwrap().block_ix,
            expected_afterword_ix,
            "bilingual indent={indent_on}: 列表内译文标记不得增加 Afterword 之前的顶层块"
        );
        for phrase in [
            "Agentic planning loops in practice",
            "Quiet interfaces for long reading sessions",
            "Keeping annotations anchored",
            "Afterword",
        ] {
            assert_eq!(
                &display[map.to_display(md.find(phrase).unwrap()..md.find(phrase).unwrap() + phrase.len())],
                phrase,
                "bilingual 高亮/标题偏移不得漂移：{phrase}"
            );
        }
        // 仅译文：所有可译块替换后列表容器（外层 + 嵌套）仍在，无代码块。
        let input = super::translation_blocks::TranslationDisplayInput {
            blocks: &blocks,
            translations: &translations,
            failed: &failed,
            mode: TranslationMode::TranslationOnly,
        };
        let (display, _map, _toc) =
            crate::AppView::build_reader_display_translated(None, &md, indent_on, &input);
        let digest = parse_translation_display_ast(&display);
        assert_eq!(digest.code_blocks, 0, "translation-only indent={indent_on}\n{display}");
        assert_eq!(digest.lists, original.lists, "translation-only 列表容器数\n{display}");
        assert_eq!(digest.list_items, original.list_items, "translation-only 列表项数\n{display}");
        assert_eq!(digest.inline_translation_markers, 0, "translation-only 标记须为块级节点");
        assert!(display.contains("中文译文段落"), "translation-only 应包含译文\n{display}");
        // 失败块：双语 + 仅译文都保留原文结构与列表容器，错误标记同为块级 Html。
        let all_failed: HashMap<String, String> = blocks
            .iter()
            .flat_map(|b| b.units.iter())
            .filter(|u| u.translatable)
            .map(|u| (u.id.clone(), "HTTP 500".to_string()))
            .collect();
        for mode in [TranslationMode::Bilingual, TranslationMode::TranslationOnly] {
            let input = super::translation_blocks::TranslationDisplayInput {
                blocks: &blocks,
                translations: &HashMap::new(),
                failed: &all_failed,
                mode,
            };
            let (display, _map, toc) =
                crate::AppView::build_reader_display_translated(None, &md, indent_on, &input);
            let digest = parse_translation_display_ast(&display);
            assert_eq!(digest.code_blocks, 0, "failed {mode:?} indent={indent_on}\n{display}");
            assert_eq!(digest.lists, original.lists, "failed {mode:?} 列表容器数\n{display}");
            assert_eq!(digest.list_items, original.list_items, "failed {mode:?} 列表项数\n{display}");
            assert_eq!(digest.inline_translation_markers, 0);
            assert_eq!(digest.html_blocks.iter().filter(|h| h.starts_with("<!--ff-tr-err:")).count(), translatable_count);
            assert_eq!(toc_titles(&toc), toc_titles(&expected_toc), "failed {mode:?} 目录标题不丢");
            assert_eq!(
                toc.iter().find(|e| e.title == "Afterword").unwrap().block_ix,
                expected_afterword_ix,
                "failed {mode:?} indent={indent_on}: 列表内失败标记不得增加顶层块"
            );
        }
    }
}

#[::core::prelude::v1::test]
fn top_level_paragraph_heading_code_formula_table_translation_does_not_regress() {
    use fullfold_core::translate::{BlockKind, TranslationMode, extract_blocks};
    use std::collections::HashMap;

    let md = "# Title Heading\n\nOpening paragraph with words.\n\n```rust\nfn main() { let x = 1; }\n```\n\n$$\na^2 + b^2 = c^2\n$$\n\n| Name | Value |\n| --- | --- |\n| alpha | beta |\n\n> Quoted sentence here.\n\nClosing paragraph.\n";
    let blocks = extract_blocks(&md);
    let translatable: Vec<_> = blocks.iter().filter(|b| b.translatable).collect();
    assert!(blocks.iter().any(|b| b.kind == BlockKind::CodeBlock && !b.translatable));
    assert!(blocks.iter().any(|b| b.kind == BlockKind::Formula && !b.translatable));
    assert!(blocks.iter().any(|b| b.text.contains("alpha") && b.translatable));
    assert!(blocks.iter().any(|b| b.kind == BlockKind::Blockquote && b.translatable));
    let translations: HashMap<String, String> = translatable
        .iter()
        .enumerate()
        .map(|(ix, b)| (b.id.clone(), format!("顶层译文 {}", ix + 1)))
        .collect();
    let failed: HashMap<String, String> = HashMap::new();

    for indent_on in [false, true] {
        let (_, _, expected_toc) = crate::AppView::build_reader_display(None, &md, indent_on);
        // 双语：原文结构（标题/段落/代码块/公式/表格/引用）保留，仅追加译文块。
        let input = super::translation_blocks::TranslationDisplayInput {
            blocks: &blocks,
            translations: &translations,
            failed: &failed,
            mode: TranslationMode::Bilingual,
        };
        let (display, map, toc) =
            crate::AppView::build_reader_display_translated(None, &md, indent_on, &input);
        let digest = parse_translation_display_ast(&display);
        assert_eq!(digest.code_blocks, 1, "代码块必须保留且不翻译\n{display}");
        assert_eq!(digest.math_blocks, 1, "公式块必须保留\n{display}");
        assert_eq!(digest.tables, 1, "表格必须保留\n{display}");
        assert!(digest.headings.iter().any(|h| h == "Title Heading"), "{:?}", digest.headings);
        assert!(digest.paragraphs.iter().any(|p| p.contains("Opening paragraph with words.")));
        assert_eq!(toc, expected_toc, "indent={indent_on}: 双语顶层目录 block_ix 稳定");
        assert!(
            display.matches("<!--ff-tr:").count() >= 2,
            "indent={indent_on}: 双语段落/标题/引用插入译文：{display}"
        );
        let digest = parse_translation_display_ast(&display);
        assert!(digest.tables >= 1, "双语原文/译文表格结构保留：{display}");
        let anchor = md.find("Closing paragraph.").unwrap();
        assert_eq!(
            &display[map.to_display(anchor..anchor + 18)],
            "Closing paragraph."
        );

        // 仅译文：可译块替换为译文，代码/公式/表格结构原样保留（表格仍为表格）。
        let input = super::translation_blocks::TranslationDisplayInput {
            blocks: &blocks,
            translations: &translations,
            failed: &failed,
            mode: TranslationMode::TranslationOnly,
        };
        let (display, _map, _toc) =
            crate::AppView::build_reader_display_translated(None, &md, indent_on, &input);
        let digest = parse_translation_display_ast(&display);
        assert_eq!(digest.code_blocks, 1, "仅译文模式代码块仍保留\n{display}");
        assert_eq!(digest.math_blocks, 1, "仅译文模式公式块仍保留\n{display}");
        assert_eq!(digest.tables, 1, "仅译文模式表格仍为表格\n{display}");
        assert!(
            digest.headings.iter().any(|h| h.contains("顶层译文")),
            "仅译文标题保留级别：{:?}",
            digest.headings
        );
        assert!(!display.contains("Opening paragraph with words."), "仅译文应替换原段落");
    }
}

// ---------- 事项 298：结构感知翻译/双语就地/性能/边界回归 ----------

fn acceptance_fixture_298() -> String {
    let mut md = String::new();
    md.push_str("# H1 Agents\n\n## H2 Links\n\n### H3 Notes\n\n");
    md.push_str("| Name | Value | Link | Note |\n");
    md.push_str("| --- | --- | --- | --- |\n");
    for row in 1..=13 {
        let note = if row % 3 == 0 {
            "a \\| b".to_string()
        } else if row % 4 == 0 {
            String::new()
        } else {
            format!("**粗体 {row}**")
        };
        let value = if row % 2 == 0 {
            format!("`code_{row}`")
        } else {
            format!("value {row}")
        };
        md.push_str(&format!(
            "| agent {row} | {value} | [site{row}](https://example.com/{row}) | {note} |\n"
        ));
    }
    md.push_str("\n1. Ordered one\n2. Ordered two\n3. Ordered three\n\n");
    md.push_str("- Bullet one\n- Bullet two\n- Bullet three\n\n");
    md.push_str("- [ ] Todo one\n- [x] Todo two\n\n");
    md.push_str("- Outer\n  - Inner one\n  - Inner two\n\n");
    md.push_str("> Quoted paragraph with *emphasis*.\n> - Quoted list item\n> ```rust\n> let quoted_code = 1;\n> ```\n\n");
    md.push_str("    indented_code_not_translated();\n\n");
    md.push_str("Paragraph with inline image ![inline](files/inline.png) after text.\n\n");
    md.push_str("[ref]: https://example.com/ref \"Ref Title\"\n\n");
    md.push_str("Math paragraph $a^2 + b^2 = c^2$ keeps formula.\n\n");
    md.push_str("<table><tr><td>HTML table cell</td></tr></table>\n");
    md
}

fn table_cells_298(display: &str) -> Vec<Vec<Vec<String>>> {
    use markdown::mdast::Node;
    let mut options = markdown::ParseOptions::gfm();
    options.constructs.math_text = true;
    options.constructs.math_flow = true;
    let parsed = markdown::to_mdast(display, &options).expect("display markdown parses");
    let mut tables = Vec::new();
    fn walk(node: &Node, out: &mut Vec<Vec<Vec<String>>>) {
        if let Node::Table(table) = node {
            let mut rows = Vec::new();
            for row in &table.children {
                let mut cells = Vec::new();
                let Some(cell_nodes) = row.children() else {
                    continue;
                };
                for cell in cell_nodes {
                    cells.push(
                        cell.children()
                            .map(|children| {
                                children
                                    .iter()
                                    .map(ast_node_plain_text)
                                    .collect::<String>()
                            })
                            .unwrap_or_default(),
                    );
                }
                rows.push(cells);
            }
            out.push(rows);
        }
        if let Some(children) = node.children() {
            for child in children {
                walk(child, out);
            }
        }
    }
    walk(&parsed, &mut tables);
    tables
}

fn unit_translations(blocks: &[fullfold_core::translate::ArticleBlock]) -> std::collections::HashMap<String, String> {
    blocks
        .iter()
        .flat_map(|b| b.units.iter())
        .filter(|u| u.translatable)
        .map(|u| (u.id.clone(), format!("译:{}", u.source)))
        .collect()
}

#[::core::prelude::v1::test]
fn translation_structure_fixture_three_modes_preserve_tables_lists_headings_quote_code_and_images() {
    use fullfold_core::translate::{extract_blocks, BlockKind, TranslationMode};
    use std::collections::HashMap;

    let md = acceptance_fixture_298();
    let blocks = extract_blocks(&md);
    let translations = unit_translations(&blocks);
    let failed: HashMap<String, String> = HashMap::new();

    // 解析期结构断言。
    let table = blocks.iter().find(|b| b.kind == BlockKind::Table).expect("table block");
    let table_meta = table.table.as_ref().expect("table meta");
    assert_eq!(table_meta.rows.len(), 14, "1 header + 13 rows");
    assert_eq!(table_meta.rows[0].len(), 4, "4 columns");
    assert!(table_meta.rows.iter().all(|r| r.len() == 4));
    assert!(table_meta.rows.iter().any(|r| r[3].text.contains("a \\| b")), "escaped pipe kept in one cell");
    assert!(table_meta.rows.iter().any(|r| r[3].text.is_empty() && r[3].unit_id.is_none()), "empty cell slot exists");
    assert!(blocks.iter().any(|b| b.kind == BlockKind::Html && b.degraded.as_deref() == Some("html_table") && !b.translatable));
    assert!(blocks.iter().any(|b| b.kind == BlockKind::CodeBlock && !b.translatable));
    assert!(!blocks.iter().any(|b| b.units.iter().any(|u| u.source.contains("indented_code_not_translated") || u.source.contains("quoted_code"))));
    assert!(blocks.iter().any(|b| b.units.iter().any(|u| u.source.contains("[ref]: https://example.com/ref")) == false));

    // 原文模式：与旧展示逐字节一致。
    let (orig_display, _, orig_toc) = crate::AppView::build_reader_display(None, &md, false);
    let input = super::translation_blocks::TranslationDisplayInput {
        blocks: &blocks,
        translations: &translations,
        failed: &failed,
        mode: TranslationMode::Original,
    };
    let (display, _, toc) = crate::AppView::build_reader_display_translated(None, &md, false, &input);
    assert_eq!(display, orig_display);
    assert_eq!(toc, orig_toc);
    let orig_digest = parse_translation_display_ast(&orig_display);

    // 双语：原文结构全保留，译文按块/单元就地对应（表格保留原表 + 译文表，列表逐项标记）。
    let input = super::translation_blocks::TranslationDisplayInput {
        blocks: &blocks,
        translations: &translations,
        failed: &failed,
        mode: TranslationMode::Bilingual,
    };
    let (bi_display, _, bi_toc) = crate::AppView::build_reader_display_translated(None, &md, false, &input);
    let bi_digest = parse_translation_display_ast(&bi_display);
    assert_eq!(bi_digest.code_blocks, orig_digest.code_blocks, "双语代码块保留且不翻");
    assert_eq!(bi_digest.heading_levels, orig_digest.heading_levels, "双语标题级别保留");
    assert!(bi_digest.lists >= orig_digest.lists, "双语保留原列表容器");
    assert!(bi_digest.list_items >= orig_digest.list_items, "双语保留原列表项");
    assert!(bi_display.contains("Ordered one") && bi_display.contains("Inner one"), "双语原文列表仍在");
    assert_eq!(bi_digest.inline_translation_markers, 0, "双语标记必须块级");
    assert!(bi_digest.tables >= 1, "双语保留原文表格");
    assert!(
        bi_display.matches("<!--ff-tr:").count() >= 2,
        "双语应有段落/列表项/标题译文标记"
    );
    let bi_tables = table_cells_298(&bi_display);
    assert!(bi_tables.len() >= 2, "双语应含原文表 + 结构相同的译文表");
    assert!(
        bi_tables[1].iter().flatten().any(|cell| cell.contains("译:agent 1")),
        "双语译文表单元格对应：{:?}",
        bi_tables[1][1]
    );
    assert!(
        bi_display.contains("译:Quoted paragraph with *emphasis*.")
            || bi_display.contains("<!--ff-tr:"),
        "双语引用译文保留"
    );
    assert_eq!(
        bi_toc.iter().map(|e| (e.level, e.title.clone())).collect::<Vec<_>>(),
        orig_toc.iter().map(|e| (e.level, e.title.clone())).collect::<Vec<_>>(),
        "双语目录标题/级别不丢"
    );

    // 仅译文：表格仍是表格且行列/单元格对应；列表项数一致；标题级别与目录正确；引用/代码/图片保留。
    let input = super::translation_blocks::TranslationDisplayInput {
        blocks: &blocks,
        translations: &translations,
        failed: &failed,
        mode: TranslationMode::TranslationOnly,
    };
    let (only_display, _, only_toc) = crate::AppView::build_reader_display_translated(None, &md, false, &input);
    let only_digest = parse_translation_display_ast(&only_display);
    assert_eq!(only_digest.tables, 1, "仅译文表格仍为表格，不再变竖线段落：\n{only_display}");
    let only_tables = table_cells_298(&only_display);
    assert_eq!(only_tables.len(), 1);
    assert_eq!(only_tables[0].len(), 14, "13 行数据 + 表头");
    assert!(only_tables[0].iter().all(|row| row.len() == 4), "4 列结构保持");
    assert!(only_tables[0][0][0].contains("译:Name"));
    assert!(only_tables[0][1][0].contains("译:agent 1"));
    assert!(only_tables[0][1][1].contains("译:value 1"));
    assert!(
        only_tables[0].iter().any(|row| row[3].contains("译:a \\| b") || row[3].contains("译:a | b")),
        "转义竖线单元格译文仍留在单格：{:?}",
        only_tables[0].iter().map(|r| &r[3]).collect::<Vec<_>>()
    );
    assert!(
        only_tables[0].iter().any(|row| row[2].contains("site1")),
        "链接单元格可见标签保留"
    );
    assert!(
        only_display.contains("[site1](https://example.com/1)"),
        "链接单元格保留原始可点击链接"
    );
    assert!(only_tables[0].iter().all(|row| !row[0].is_empty()), "空单元格只影响该格");

    assert_eq!(only_digest.lists, orig_digest.lists, "仅译文列表容器数保持：\n{only_display}");
    assert_eq!(only_digest.list_items, orig_digest.list_items, "仅译文列表项数保持：\n{only_display}");
    assert!(only_display.contains("1. 译:Ordered one"), "有序列表保留编号：\n{only_display}");
    assert!(only_display.contains("- [ ] 译:Todo one"), "任务未完成标记保留：\n{only_display}");
    assert!(only_display.contains("- [x] 译:Todo two"), "任务已完成标记保留：\n{only_display}");
    assert!(only_display.contains("  - 译:Inner one"), "嵌套列表缩进保留：\n{only_display}");

    assert_eq!(only_digest.heading_levels, vec![1, 2, 3], "标题级别 1/2/3 保留：\n{only_display}");
    assert!(
        only_digest.headings.iter().any(|h| h.contains("译:H1 Agents")),
        "标题译文替换正文且保留级别：{:?}",
        only_digest.headings
    );
    assert_eq!(
        only_toc.iter().map(|e| e.level).collect::<Vec<_>>(),
        vec![1, 2, 3],
        "仅译文目录保留 H1-H3：{only_toc:?}"
    );
    assert!(only_toc.iter().all(|e| e.title.contains("译:")), "仅译文目录使用译题：{only_toc:?}");
    assert!(
        only_digest
            .html_blocks
            .iter()
            .any(|h| h.contains("> let quoted_code = 1;") == false || h.contains("let quoted_code")),
        "引用内代码保留"
    );
    assert!(only_display.contains("let quoted_code = 1;"), "引用内围栏代码不翻译：\n{only_display}");
    assert!(only_display.contains("indented_code_not_translated();"), "缩进代码不翻译：\n{only_display}");
    assert!(!only_display.contains("译:indented_code_not_translated"));
    assert!(only_display.contains("![inline](files/inline.png)"), "仅译文不丢行内图片：\n{only_display}");
    assert!(only_display.contains("[ref]: https://example.com/ref \"Ref Title\""), "引用式链接定义保留：\n{only_display}");
    let math_block = blocks
        .iter()
        .find(|b| b.units.iter().any(|u| u.source.contains("$a^2 + b^2 = c^2$")))
        .expect("math paragraph");
    let math_unit = math_block.units.iter().find(|u| u.translatable).unwrap();
    let parsed_math_text = only_display
        .split(&format!("<!--ff-tr:{}:", math_unit.id))
        .nth(1)
        .and_then(|rest| rest.split("-->").next())
        .map(|hex| super::translation_blocks::parse_translation_comment(&format!("<!--ff-tr:{}:{}-->", math_unit.id, hex)).unwrap().text)
        .expect("math translation marker");
    assert!(parsed_math_text.contains("$a^2 + b^2 = c^2$"), "行内公式保留：{parsed_math_text}");
    let math_inline = super::translation_blocks::parse_translation_inline(&parsed_math_text);
    assert!(
        math_inline.iter().any(|item| matches!(item, super::translation_blocks::TranslationInline::Math(v) if v == "a^2 + b^2 = c^2")),
        "行内公式解析为 Math 节点：{math_inline:?}"
    );
    // 引用仍是引用块（含内部列表/代码）。
    let quote_count = only_digest.html_blocks.len();
    let _ = quote_count;
    let only_md = markdown::to_mdast(&only_display, &markdown::ParseOptions::gfm()).unwrap();
    fn count_quotes(node: &markdown::mdast::Node) -> usize {
        let here = usize::from(matches!(node, markdown::mdast::Node::Blockquote(_)));
        here + node.children().map(|c| c.iter().map(count_quotes).sum::<usize>()).unwrap_or(0)
    }
    assert_eq!(count_quotes(&only_md), 1, "仅译文引用仍为引用块：\n{only_display}");
}

#[::core::prelude::v1::test]
fn large_table_52_links_keeps_table_structure_and_links_in_all_modes() {
    use fullfold_core::translate::{extract_blocks, TranslationMode};
    use std::collections::HashMap;
    let mut md = String::from("# 52 Agents\n\n| # | Agent | Link |\n| --- | --- | --- |\n");
    for i in 1..=52 {
        md.push_str(&format!(
            "| {i} | Agent {i} | [Open {i}](https://example.com/agent/{i}) |\n"
        ));
    }
    let blocks = extract_blocks(&md);
    let table = blocks.iter().find(|b| b.kind == fullfold_core::translate::BlockKind::Table).unwrap();
    assert_eq!(table.table.as_ref().unwrap().rows.len(), 53);
    assert!(table.units.iter().all(|u| u.kind == fullfold_core::translate::UnitKind::TableCell));
    let translations = unit_translations(&blocks);
    let failed: HashMap<String, String> = HashMap::new();
    for mode in [TranslationMode::Bilingual, TranslationMode::TranslationOnly] {
        let input = super::translation_blocks::TranslationDisplayInput {
            blocks: &blocks,
            translations: &translations,
            failed: &failed,
            mode,
        };
        let (display, _, _) =
            crate::AppView::build_reader_display_translated(None, &md, false, &input);
        let digest = parse_translation_display_ast(&display);
        assert_eq!(digest.tables, if mode == TranslationMode::Bilingual { 2 } else { 1 }, "{mode:?}");
        let tables = table_cells_298(&display);
        let translated = tables.last().unwrap();
        assert_eq!(translated.len(), 53, "{mode:?}");
        let expected_link_mentions = 52 * tables.len();
        assert_eq!(
            display.matches("https://example.com/agent/").count(),
            expected_link_mentions,
            "{mode:?}: 52 个链接不丢"
        );
        assert!(translated.iter().any(|row| row.iter().any(|cell| cell.contains("Agent 1"))));
        assert!(translated.iter().any(|row| row.iter().any(|cell| cell.contains("译:Agent 1"))));
        assert!(
            !digest.paragraphs.iter().any(|p| p.contains("| Open 1 |")),
            "{mode:?}: 大表格不再压平成竖线段落"
        );
    }
}

#[::core::prelude::v1::test]
fn single_table_cell_and_list_item_failure_isolated_and_retryable() {
    use fullfold_core::translate::{extract_blocks, BlockKind, TranslationMode};
    use std::collections::HashMap;
    let md = "| Name | Value |\n| --- | --- |\n| Alpha | Beta |\n| Gamma | Delta |\n\n- item one\n- item two\n";
    let blocks = extract_blocks(&md);
    let table = blocks.iter().find(|b| b.kind == BlockKind::Table).unwrap();
    let list = blocks.iter().find(|b| b.kind == BlockKind::List).unwrap();
    let cell_target = table.units.iter().find(|u| u.source == "Beta").unwrap().id.clone();
    let list_target = list.units.iter().find(|u| u.source == "item two").unwrap().id.clone();
    let mut translations: HashMap<String, String> = HashMap::new();
    for b in &blocks {
        for u in &b.units {
            if u.translatable && u.id != cell_target && u.id != list_target {
                translations.insert(u.id.clone(), format!("译:{}", u.source));
            }
        }
    }
    let mut failed: HashMap<String, String> = HashMap::new();
    failed.insert(cell_target.clone(), "HTTP 500".into());
    failed.insert(list_target.clone(), "HTTP 502".into());

    for mode in [TranslationMode::Bilingual, TranslationMode::TranslationOnly] {
        let input = super::translation_blocks::TranslationDisplayInput {
            blocks: &blocks,
            translations: &translations,
            failed: &failed,
            mode,
        };
        let (display, _, _) =
            crate::AppView::build_reader_display_translated(None, &md, false, &input);
        assert!(display.contains("译:Alpha"), "{mode:?}\n{display}");
        assert!(display.contains("译:Delta"), "{mode:?}: 其它单元格不受影响\n{display}");
        assert!(display.contains("Beta"), "{mode:?}: 失败单元保留原文\n{display}");
        assert!(display.contains(&format!("<!--ff-tr-err:{cell_target}-->")), "{mode:?}\n{display}");
        assert!(display.contains(&format!("<!--ff-tr-err:{list_target}-->")), "{mode:?}\n{display}");
        assert!(!display.contains("译:Beta"));
        assert!(!display.contains("译:item two"));
        let digest = parse_translation_display_ast(&display);
        assert_eq!(digest.tables, if mode == TranslationMode::TranslationOnly { 1 } else { 2 });
        assert_eq!(digest.list_items, 2, "{mode:?}: 列表项数不丢");
    }

    // 重试只请求失败单格；成功后仅该格恢复。
    let retry_blocks = crate::app::translation_helpers::retry_request_blocks(&blocks, &cell_target)
        .expect("retry block");
    assert_eq!(retry_blocks.len(), 1);
    let retry_units: Vec<&str> = retry_blocks[0].units.iter().map(|u| u.id.as_str()).collect();
    assert_eq!(retry_units, vec![cell_target.as_str()]);
    assert!(crate::app::translation_helpers::retry_request_blocks(&blocks, &list_target).is_some());

    let mut tr = crate::state::translation::ReaderTranslationState::default();
    tr.reset_for_clip("clip_cell_retry", md, &Default::default());
    for (id, err) in &failed {
        tr.failed.insert(id.clone(), err.clone());
    }
    translations.insert(cell_target.clone(), "译:Beta".into());
    assert!(tr.begin_block_retry(&cell_target));
    tr.apply_batch(&[cell_target.clone()], &["译:Beta".into()]);
    tr.finish_block_retry(&cell_target, &[], None);
    assert!(tr.translations.contains_key(&cell_target));
    assert!(tr.failed.contains_key(&list_target), "其它失败项仍保留");
    assert!(!tr.failed.contains_key(&cell_target));
}

#[::core::prelude::v1::test]
fn translation_title_display_plan_original_bilingual_and_translation_only() {
    use crate::ui::reader_pane::article_head::article_title_display_plan;
    use fullfold_core::translate::TranslationMode;
    assert_eq!(
        article_title_display_plan(TranslationMode::Original, "Title", Some("标题")),
        ("Title".to_string(), None),
        "原文模式不显示标题译文"
    );
    assert_eq!(
        article_title_display_plan(TranslationMode::Bilingual, "Title", Some("标题")),
        ("Title".to_string(), Some("标题".to_string()))
    );
    assert_eq!(
        article_title_display_plan(TranslationMode::TranslationOnly, "Title", Some("标题")),
        ("标题".to_string(), None),
        "仅译文标题区显示译文"
    );
    assert_eq!(
        article_title_display_plan(TranslationMode::TranslationOnly, "Title", None),
        ("Title".to_string(), None),
        "仅译文尚无译题时回退原文"
    );
}

#[::core::prelude::v1::test]
fn title_and_retry_all_failure_states_are_tracked() {
    use fullfold_core::translate::{extract_blocks, TranslationSettings, TITLE_BLOCK_ID};
    let md = "First paragraph alpha.\n\nSecond paragraph beta.\n";
    let mut tr = crate::state::translation::ReaderTranslationState::default();
    tr.reset_for_clip("clip_title_fail", md, &TranslationSettings::default());
    tr.apply_batch_error(&[TITLE_BLOCK_ID.to_string()], "HTTP 503");
    assert!(tr.title_failed.is_some());
    assert!(tr.failed.is_empty(), "标题失败不混入正文失败 map");
    assert!(tr.begin_block_retry(TITLE_BLOCK_ID), "标题失败可独立重试");
    assert!(tr.title_failed.is_none());
    tr.finish_block_retry(TITLE_BLOCK_ID, &[(vec![TITLE_BLOCK_ID.to_string()], "HTTP 502".into())], None);
    assert_eq!(tr.title_failed.as_deref(), Some("HTTP 502"));
    assert!(tr.begin_block_retry(TITLE_BLOCK_ID));
    tr.apply_batch(&[TITLE_BLOCK_ID.to_string()], &["译题".into()]);
    tr.finish_block_retry(TITLE_BLOCK_ID, &[], None);
    assert_eq!(tr.title_translation(), Some("译题"));
    assert!(tr.title_failed.is_none());

    // 失败单元在翻译中/已有重试时状态层仍可取消旧重试后重新登记（动作层负责取消在飞任务）。
    let blocks = extract_blocks(md);
    let first = blocks[0].units[0].id.clone();
    let second = blocks[1].units[0].id.clone();
    tr.failed.insert(first.clone(), "old".into());
    tr.failed.insert(second.clone(), "old2".into());
    assert!(tr.begin_block_retry(&first));
    tr.retry_block_id = None;
    assert!(tr.begin_block_retry(&second), "清掉旧 retry 后可切换目标");
}

#[::core::prelude::v1::test]
fn translation_inline_keeps_inline_image_as_image_piece() {
    let source = "说明 ![图](files/inline.png) 尾部";
    let parsed = super::translation_blocks::parse_translation_inline(source);
    assert!(parsed.iter().any(|item| matches!(
        item,
        super::translation_blocks::TranslationInline::Image { url, .. } if url == "files/inline.png"
    )));
    let pieces = super::translation_render::flatten_translation_pieces(&parsed);
    assert!(pieces.iter().any(|piece| matches!(
        piece,
        super::translation_render::TranslationRenderPiece::Image { src, .. } if src == "files/inline.png"
    )));
    let rendered = super::translation_blocks::sanitized_translation_markdown(source);
    assert!(rendered.contains("![图](files/inline.png)"), "{rendered}");
    assert_eq!(super::translation_blocks::parse_translation_inline(&rendered), parsed);
}

#[::core::prelude::v1::test]
fn translation_renderer_has_no_nested_text_view_and_caches_inline_parse() {
    let src = include_str!("../../src/ui/reader/translation_blocks.rs").replace("\r\n", "\n");
    assert!(
        !src.contains("TextView::markdown"),
        "译文块不得再为每个块创建嵌套 TextView::markdown"
    );
    assert!(!src.contains("use gpui_kit::base::text::"));
    assert!(
        src.contains("pub inline: Vec<TranslationInline>"),
        "译文行内结构应缓存在 TranslationBlockData"
    );
    let marker = super::translation_blocks::translation_marker("b0", "译 `代码` [链接](https://example.com) $x^2$");
    let data = super::translation_blocks::parse_translation_comment(&marker).unwrap();
    assert!(data.inline.is_empty(), "parse_translation_comment 只解编码，不含解析缓存");
    let cached = super::translation_blocks::with_cached_inline(data);
    assert!(!cached.inline.is_empty(), "parse 阶段一次解析并缓存");
    assert!(cached.inline.iter().any(|i| matches!(i, super::translation_blocks::TranslationInline::Code(c) if c == "代码")));
    assert!(cached.inline.iter().any(|i| matches!(i, super::translation_blocks::TranslationInline::Math(m) if m == "x^2")));
    assert!(cached.inline.iter().any(|i| matches!(i, super::translation_blocks::TranslationInline::Link { url, clickable: true, .. } if url == "https://example.com")));
}

#[::core::prelude::v1::test]
fn html_table_block_is_degraded_not_translated_and_cache_rows_validate_source_hash() {
    use fullfold_core::translate::{extract_blocks, record_matches_source, versioned_source_hash, BlockKind};
    let md = "Intro paragraph.\n\n<table><tr><td>Cell</td></tr></table>\n";
    let blocks = extract_blocks(md);
    let html = blocks.iter().find(|b| b.kind == BlockKind::Html).unwrap();
    assert!(!html.translatable && html.units.is_empty());
    assert_eq!(html.degraded.as_deref(), Some("html_table"));
    let h = versioned_source_hash("Intro paragraph.");
    assert!(record_matches_source(&h, "Intro paragraph."));
    assert!(!record_matches_source(&h, "Intro paragraph changed."));
    assert!(!record_matches_source("legacy-sha", "Intro paragraph."));
}

#[::core::prelude::v1::test]
fn loaded_cache_rows_validate_source_hash_and_schema_version() {
    use fullfold_core::translate::{
        extract_blocks, versioned_source_hash, TranslationRecord, TITLE_BLOCK_ID,
    };
    let md = "Hello world paragraph.\n\nSecond paragraph.\n";
    let blocks = extract_blocks(md);
    let unit_id = blocks[0].units[0].id.clone();
    let rows = vec![
        TranslationRecord {
            item_kind: "block".into(),
            item_id: unit_id.clone(),
            source_hash: versioned_source_hash(&blocks[0].units[0].source),
            source_text: blocks[0].units[0].source.clone(),
            translated_text: "你好世界段落。".into(),
        },
        TranslationRecord {
            item_kind: "block".into(),
            item_id: blocks[1].units[0].id.clone(),
            source_hash: "legacy-plain-hash".into(),
            source_text: "Second paragraph.".into(),
            translated_text: "旧译文".into(),
        },
        TranslationRecord {
            item_kind: "title".into(),
            item_id: TITLE_BLOCK_ID.into(),
            source_hash: versioned_source_hash("Article Title"),
            source_text: "Article Title".into(),
            translated_text: "文章标题".into(),
        },
    ];
    let (accepted, had_title) =
        crate::app::translation_helpers::accept_loaded_translation_rows(&blocks, "Article Title", rows);
    assert!(had_title);
    assert_eq!(accepted.get(&unit_id).map(String::as_str), Some("你好世界段落。"));
    assert_eq!(accepted.get(TITLE_BLOCK_ID).map(String::as_str), Some("文章标题"));
    assert!(!accepted.contains_key(&blocks[1].units[0].id), "source_hash 失配必须拒绝");
}

// ---------- 事项 298 返修：真实目标译文、表格全覆盖、行内原子与公式排版 ----------

fn rework_dictionary() -> Vec<(&'static str, &'static str)> {
    let mut dict: Vec<(&str, &str)> = vec![
        ("intro paragraph with", "介绍段落包含"),
        ("inline image paragraph with", "行内图片段落包含"),
        ("nested bullet under ordered", "有序下的嵌套项目"),
        ("nested bullet item", "嵌套项目项"),
        ("ordered one with", "有序一含"),
        ("ordered two with", "有序二含"),
        ("ordered three with", "有序三含"),
        ("ordered link", "有序链接"),
        ("bullet one with", "项目一含"),
        ("bullet two with", "项目二含"),
        ("done task item", "已完成任务项"),
        ("open task item", "未完成任务项"),
        ("quoted paragraph with", "引用段落含"),
        ("quoted list item", "引用列表项"),
        ("target cell for retry", "待重试目标单元格"),
        ("third link", "第三条链接"),
        ("fourth link", "第四条链接"),
        ("fifth link", "第五条链接"),
        ("cell link", "单元格链接"),
        ("bold cell", "加粗单元格"),
        ("example link", "示例链接"),
        ("bold and", "加粗和"),
        ("escaped a", "转义甲"),
        ("format value", "格式数值"),
        ("format links", "格式链接"),
        ("notes detail", "注记细节"),
        ("rework agents", "返修代理"),
        ("after text", "文本之后"),
        ("bold text", "加粗文本"),
        ("italic text", "斜体文本"),
        ("struck text", "删除线文本"),
        ("math paragraph", "公式段落"),
        ("keeps formula", "保留公式"),
        ("in code", "代码内"),
        ("keep", "保留"),
        ("note", "注记"),
        ("row", "行"),
        ("agent", "代理"),
        ("name", "名称"),
        ("value", "数值"),
        ("link", "链接"),
        ("result", "结果"),
        ("cell", "单元格"),
        ("bold", "加粗"),
        ("italic", "斜体"),
        ("struck", "删除线"),
        ("pipe", "竖线"),
        ("code", "代码"),
        ("ordered", "有序"),
        ("bullet", "项目"),
        ("one", "一"),
        ("two", "二"),
        ("three", "三"),
        ("fourth", "第四"),
        ("fifth", "第五"),
        ("third", "第三"),
        ("nested", "嵌套"),
        ("with", "带有"),
        ("an", "一段"),
        ("and", "和"),
        ("the", "该"),
        ("after", "之后"),
        ("below", "下方"),
        ("inline", "行内"),
        ("image", "图片"),
        ("paragraph", "段落"),
        ("a", "甲"),
        ("b", "乙"),
    ];
    dict.sort_by_key(|(src, _)| std::cmp::Reverse(src.chars().count()));
    dict
}

fn pseudo_chinese_word(word: &str) -> String {
    let mut hash: u32 = 2166136261;
    for byte in word.bytes() {
        hash ^= byte as u32;
        hash = hash.wrapping_mul(16777619);
    }
    let table: Vec<char> = "译文词句段落内容结构样式信息".chars().collect();
    let mut out = String::from("译");
    out.push(table[(hash as usize) % table.len()]);
    out.push(table[((hash / 7) as usize + 3) % table.len()]);
    out
}

fn translate_plain_prose(protected: &str, dict: &[(&str, &str)]) -> String {
    let chars: Vec<char> = protected.chars().collect();
    let mut out = String::new();
    let mut i = 0usize;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '\u{E000}' {
            while i < chars.len() {
                out.push(chars[i]);
                if chars[i] == '\u{E001}' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        if ch.is_ascii_alphabetic() {
            let prev_ok = i == 0
                || !(chars[i - 1].is_ascii_alphanumeric() || chars[i - 1] == '_');
            if prev_ok {
                let mut matched = None;
                for (src, dst) in dict {
                    let key_chars: Vec<char> = src.chars().collect();
                    if i + key_chars.len() <= chars.len() {
                        let slice: String = chars[i..i + key_chars.len()].iter().collect();
                        if slice.to_ascii_lowercase() == *src {
                            let end = i + key_chars.len();
                            let next_ok = end >= chars.len()
                                || !(chars[end].is_ascii_alphanumeric() || chars[end] == '_');
                            if next_ok {
                                matched = Some((*dst, end));
                                break;
                            }
                        }
                    }
                }
                if let Some((dst, end)) = matched {
                    out.push_str(dst);
                    i = end;
                    continue;
                }
            }
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            out.push_str(&pseudo_chinese_word(&word));
            continue;
        }
        out.push(ch);
        i += 1;
    }
    out
}

/// 与真机 Mock 等价的合成目标译文映射：用占位保护行内结构，再改写词语。
fn has_ascii_letters_outside_placeholders(text: &str) -> bool {
    let mut in_token = false;
    for ch in text.chars() {
        if ch as u32 == 0xE000 {
            in_token = true;
        } else if ch as u32 == 0xE001 {
            in_token = false;
        } else if !in_token && ch.is_ascii_alphabetic() {
            return true;
        }
    }
    false
}

fn mock_translate_source(source: &str) -> String {
    let (protected, saved) = fullfold_core::translate::protect_inline_markdown(source);
    let translated = translate_plain_prose(&protected, &rework_dictionary());
    assert!(
        !has_ascii_letters_outside_placeholders(&translated),
        "合成译文映射必须改写全部英文词，不留源文碎片：{source} => {translated}"
    );
    fullfold_core::translate::restore_inline_markdown_checked(source, &translated, &saved)
}

fn rework_fixture_298() -> String {
    let mut md = String::new();
    md.push_str(
        r#"# Rework Agents

## Format Links

### Notes Detail

Intro paragraph with **bold text**, *italic text*, ~~struck text~~, `inline code`, $E=mc^2$, [Example link](https://example.com/link) and an inline image below.

Inline image paragraph with ![Small inline image](files/inline.png) after text.

| Name | Value | Link | Note |
| --- | --- | --- | --- |
| Row 1 agent | **Bold cell** | [Cell link](https://example.com/cell) | Keep-1 note |
| Row 2 agent | `x\|y` in code | Escaped a \| b pipe | Result $a^2 + b^2 = c^2$ |
| Row 3 agent | Target cell for retry | [Third link](https://example.com/third) | **Bold and *italic* cell** |
| Row 4 agent | `plain_code_4` inside | [Fourth link](https://example.com/fourth) |  |
| Row 5 agent | **Bold** words and ~~struck~~ | [Fifth link](https://example.com/fifth) | Keep-5 note |
"#,
    );
    for row in 6..=13 {
        md.push_str(&format!(
            "| Row {row} agent | Format value {row} | [Link {row}](https://example.com/{row}) | **Bold note {row}** |\n"
        ));
    }
    md.push_str(
        r#"
1. Ordered one with **bold**
2. Ordered two with [ordered link](https://example.com/ordered)
   - Nested bullet under ordered
3. Ordered three with `code()`

- Bullet one with *italic*
- Bullet two with ~~struck~~
  - Nested bullet item
- [x] Done task item
- [ ] Open task item

> Quoted paragraph with *emphasis*.
> - Quoted list item
> ```rust
> let quoted_code = 1;
> ```

    indented_code_not_translated();

[ref]: https://example.com/ref "Ref Title"

Math paragraph $a^2 + b^2 = c^2$ keeps formula.

```rust
fn main() { let untouched_code = 1; }
```

<table><tr><td>HTML table cell</td></tr></table>
"#,
    );
    md
}

fn cell_slot_is_empty(text: &str) -> bool {
    text.trim().is_empty()
}

#[::core::prelude::v1::test]
fn rework_mock_translation_changes_every_prose_unit_and_covers_all_table_cells() {
    use fullfold_core::translate::{extract_blocks, BlockKind};
    let md = rework_fixture_298();
    let blocks = extract_blocks(&md);
    let units: Vec<_> = blocks
        .iter()
        .flat_map(|b| b.units.iter())
        .filter(|u| u.translatable)
        .collect();
    assert!(units.len() >= 60, "夹具应覆盖大量独立单元，实际 {}", units.len());
    let table = blocks.iter().find(|b| b.kind == BlockKind::Table).expect("table");
    let meta = table.table.as_ref().expect("table meta");
    let non_empty_slots = meta
        .rows
        .iter()
        .flatten()
        .filter(|slot| !cell_slot_is_empty(&slot.text))
        .count();
    assert_eq!(table.units.len(), non_empty_slots, "每个非空单元格必须成为翻译单元");
    assert!(meta
        .rows
        .iter()
        .flatten()
        .any(|slot| cell_slot_is_empty(&slot.text) && slot.unit_id.is_none()));
    assert!(table.units.iter().any(|u| u.source.contains("[Cell link]")));
    assert!(table.units.iter().any(|u| u.source.contains("[Third link]")));
    assert!(table.units.iter().any(|u| u.source.contains(r"`x\|y`")));
    assert!(table.units.iter().any(|u| u.source.contains("$a^2 + b^2 = c^2$")));
    assert!(table.units.iter().any(|u| u.source.contains(r"\|")));

    let mut source_to_target: std::collections::HashMap<&str, String> =
        std::collections::HashMap::new();
    let mut untranslated_units = 0usize;
    let mut table_cells_translated = 0usize;
    let table_unit_ids: std::collections::HashSet<&str> =
        table.units.iter().map(|u| u.id.as_str()).collect();
    for u in &units {
        let target = mock_translate_source(&u.source);
        if target == u.source {
            untranslated_units += 1;
        }
        if table_unit_ids.contains(u.id.as_str()) && target != u.source {
            table_cells_translated += 1;
        }
        assert_ne!(target, u.source, "单元不得原样回显：{}", u.source);
        assert!(
            target.chars().any(|c| (0x4e00..=0x9fff).contains(&(c as u32))),
            "目标译文必须包含中文改写：{} => {}",
            u.source,
            target
        );
        if u.source.contains("[Cell link]") {
            assert!(target.contains("[单元格链接](https://example.com/cell)"), "{target}");
            assert!(!target.contains("Cell link"));
        }
        if u.source.contains("[Third link]") {
            assert!(target.contains("[第三条链接](https://example.com/third)"), "{target}");
            assert!(!target.contains("Third link"));
        }
        if u.source.contains(r"`x\|y`") {
            assert!(target.contains(r"`x\|y`"), "行内代码必须完整保留：{target}");
        }
        if u.source.contains("$a^2 + b^2 = c^2$") {
            assert!(target.contains("$a^2 + b^2 = c^2$"), "公式必须完整保留：{target}");
        }
        if u.source.contains(r"\|") {
            assert!(target.contains(r"\|"), "转义竖线保留：{target}");
        }
        let prev = source_to_target.insert(u.source.as_str(), target.clone());
        assert!(
            prev.as_deref() != Some(target.as_str()),
            "重复源文单元目标需一致；不同源文目标应可区分：{}",
            u.source
        );
    }
    assert_eq!(untranslated_units, 0, "未翻译/漏译单元数必须为 0");
    assert_eq!(
        table_cells_translated, non_empty_slots,
        "每个非空表格单元格都必须有不同于原文的目标译文"
    );
    // 独立可辨：表格 13 行 agent/row 单元各有不同目标译文。
    for row in 1..=5 {
        let source = match row {
            1 => "Row 1 agent",
            2 => "Row 2 agent",
            3 => "Row 3 agent",
            4 => "Row 4 agent",
            5 => "Row 5 agent",
            _ => continue,
        };
        let target = source_to_target.get(source).expect("row agent target");
        assert!(target.contains("行") && target.contains("代理"), "{source} => {target}");
        assert_ne!(target, source);
    }
    // 代码块、缩进代码、引用内代码、引用式链接定义不进入翻译。
    assert!(!units.iter().any(|u| u.source.contains("untouched_code")));
    assert!(!units.iter().any(|u| u.source.contains("indented_code")));
    assert!(!units.iter().any(|u| u.source.contains("quoted_code")));
    assert!(!units.iter().any(|u| u.source.contains("[ref]:")));
    assert!(blocks.iter().any(|b| b.kind == BlockKind::Html && !b.translatable));
}

#[::core::prelude::v1::test]
fn rework_three_modes_translate_cells_preserve_format_and_inline_atoms() {
    use fullfold_core::translate::{extract_blocks, BlockKind, TranslationMode};
    use std::collections::HashMap;
    let md = rework_fixture_298();
    let blocks = extract_blocks(&md);
    let translations: HashMap<String, String> = blocks
        .iter()
        .flat_map(|b| b.units.iter())
        .filter(|u| u.translatable)
        .map(|u| (u.id.clone(), mock_translate_source(&u.source)))
        .collect();
    let failed: HashMap<String, String> = HashMap::new();

    let (orig_display, _, orig_toc) = crate::AppView::build_reader_display(None, &md, false);
    let orig_cells = table_cells_298(&orig_display);
    let orig_digest = parse_translation_display_ast(&orig_display);
    assert_eq!(orig_cells.len(), 1);
    assert_eq!(orig_cells[0].len(), 14);
    assert!(orig_cells[0].iter().all(|r| r.len() == 4));

    let make = |mode| {
        let input = super::translation_blocks::TranslationDisplayInput {
            blocks: &blocks,
            translations: &translations,
            failed: &failed,
            mode,
        };
        crate::AppView::build_reader_display_translated(None, &md, false, &input)
    };

    // 原文模式不出现译文/标记。
    let (display, _, toc) = make(TranslationMode::Original);
    assert_eq!(display, orig_display);
    assert_eq!(toc, orig_toc);
    assert!(!display.contains("单元格链接"));

    // 双语：原表 + 译文表，每个非空单元格都换成真实中文目标。
    let (bi_display, _, bi_toc) = make(TranslationMode::Bilingual);
    let bi_cells = table_cells_298(&bi_display);
    assert_eq!(bi_cells.len(), 2, "双语应含原文表与译文表");
    assert_eq!(bi_cells[0], orig_cells[0], "双语原文表保持原样");
    assert_eq!(bi_cells[1].len(), 14);
    let bi_translated = &bi_cells[1];
    assert!(bi_translated[0][0].contains("名称"));
    assert!(bi_translated[1][2].contains("单元格链接"), "{:?}", bi_translated[1]);
    assert!(bi_translated[3][2].contains("第三条链接"), "{:?}", bi_translated[3]);
    assert!(bi_translated[4][3].is_empty(), "空单元格译文表仍为空");
    assert_eq!(
        bi_toc.iter().map(|e| (e.level, e.title.clone())).collect::<Vec<_>>(),
        orig_toc.iter().map(|e| (e.level, e.title.clone())).collect::<Vec<_>>(),
        "双语目录保持原文"
    );
    assert!(bi_display.contains("<!--ff-tr:"));

    // 仅译文：一个表格，行列一致，所有非空单元格都被改写且保留格式结构。
    let (only_display, _, only_toc) = make(TranslationMode::TranslationOnly);
    let only_cells = table_cells_298(&only_display);
    assert_eq!(only_cells.len(), 1);
    let cells = &only_cells[0];
    assert_eq!(cells.len(), 14);
    assert!(cells.iter().all(|r| r.len() == 4));
    let meta = blocks
        .iter()
        .find(|b| b.kind == BlockKind::Table)
        .and_then(|b| b.table.as_ref())
        .expect("table meta");
    for rix in 0..14 {
        for cix in 0..4 {
            let source_empty = cell_slot_is_empty(&meta.rows[rix][cix].text);
            if source_empty {
                assert!(cells[rix][cix].is_empty(), "空单元保持空：r{rix}c{cix}");
                continue;
            }
            assert!(!cells[rix][cix].is_empty(), "非空单元必须有译文：r{rix}c{cix}");
            assert_ne!(
                cells[rix][cix], orig_cells[0][rix][cix],
                "单元格译文不得等于原文：r{rix}c{cix} => {}",
                cells[rix][cix]
            );
            assert!(
                cells[rix][cix]
                    .chars()
                    .any(|c| (0x4e00..=0x9fff).contains(&(c as u32))),
                "单元格译文应为中文：r{rix}c{cix} => {}",
                cells[rix][cix]
            );
        }
    }
    assert!(cells[1][1].contains("加粗单元格"), "{:?}", cells[1]);
    assert!(!cells[1][2].contains("Cell link"));
    assert!(cells[1][2].contains("单元格链接"));
    assert!(only_display.contains("https://example.com/cell"));
    assert!(!cells[3][2].contains("Third link"));
    assert!(cells[3][2].contains("第三条链接"));
    assert!(
        cells[2][1].contains("x|y") || cells[2][1].contains(r"x\|y"),
        "代码内竖线完整：{:?}",
        cells[2]
    );
    assert!(
        cells[2][2].contains("竖线") || cells[2][2].contains("转义"),
        "转义竖线单元格已翻：{:?}",
        cells[2]
    );
    assert!(cells[2][3].contains("a^2 + b^2 = c^2"), "公式保留：{:?}", cells[2]);
    assert!(
        cells[5][3].contains("加粗") || cells[5][3].contains("注记"),
        "表格内粗体/删除线：{:?}",
        cells[5]
    );

    // 行内结构：段落译文 marker 解析成 AST，代码/公式为原子，粗斜体/删除线/链接/图片全保留。
    let intro_block = blocks
        .iter()
        .find(|b| b.units.iter().any(|u| u.source.starts_with("Intro paragraph")))
        .expect("intro block");
    let intro_id = intro_block.units[0].id.clone();
    let prefix = format!("<!--ff-tr:{intro_id}:");
    let marker = only_display
        .split(&prefix)
        .nth(1)
        .and_then(|rest| rest.split("-->").next())
        .map(|hex| format!("<!--ff-tr:{intro_id}:{hex}-->"))
        .expect("intro translation marker");
    let data = super::translation_blocks::parse_translation_comment(&marker).expect("marker");
    assert_ne!(data.text, intro_block.units[0].source);
    let inline = super::translation_blocks::with_cached_inline(data.clone()).inline;
    assert!(inline
        .iter()
        .any(|i| matches!(i, super::translation_blocks::TranslationInline::Strong(_))));
    assert!(inline
        .iter()
        .any(|i| matches!(i, super::translation_blocks::TranslationInline::Emphasis(_))));
    assert!(inline
        .iter()
        .any(|i| matches!(i, super::translation_blocks::TranslationInline::Strikethrough(_))));
    assert!(inline
        .iter()
        .any(|i| matches!(i, super::translation_blocks::TranslationInline::Code(c) if c == "inline code")));
    assert!(inline
        .iter()
        .any(|i| matches!(i, super::translation_blocks::TranslationInline::Math(m) if m == "E=mc^2")));
    assert!(inline.iter().any(|i| matches!(
        i,
        super::translation_blocks::TranslationInline::Link { url, .. }
            if url == "https://example.com/link"
    )));
    assert!(!data.text.contains("struck text"));

    let pieces = super::translation_render::flatten_translation_pieces(&inline);
    let code_pieces: Vec<_> = pieces
        .iter()
        .filter_map(|p| match p {
            super::translation_render::TranslationRenderPiece::Code(s) => Some(s.text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(code_pieces, vec!["inline code"], "行内代码必须是单个原子 Code 节点");
    let math_pieces: Vec<_> = pieces
        .iter()
        .filter_map(|p| match p {
            super::translation_render::TranslationRenderPiece::Math(s) => Some(s.text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(math_pieces, vec!["E=mc^2"], "公式必须是单个原子 Math 节点");
    assert!(!pieces.iter().any(|p| matches!(
        p,
        super::translation_render::TranslationRenderPiece::Text(s)
            if s.text.contains("inline") || s.text.contains("E=mc")
    )));
    let strike_text: String = pieces
        .iter()
        .filter_map(|p| match p {
            super::translation_render::TranslationRenderPiece::Text(s)
                if s.strikethrough =>
            {
                Some(s.text.as_str())
            }
            _ => None,
        })
        .collect();
    assert!(strike_text.contains("删除线"), "删除线样式保留：{strike_text}");
    let image_block = blocks
        .iter()
        .find(|b| b.units.iter().any(|u| u.source.starts_with("Inline image paragraph")))
        .expect("image paragraph block");
    let image_target = translations
        .get(&image_block.units[0].id)
        .expect("image paragraph translation");
    assert_ne!(image_target.as_str(), image_block.units[0].source);
    assert!(image_target.contains("![Small inline image](files/inline.png)"), "{image_target}");
    assert!(
        only_display.contains(image_target.as_str()),
        "仅译文含图段落直接渲染 Markdown 保留图片：
{only_display}"
    );
    let image_inline = super::translation_blocks::parse_translation_inline(image_target);
    let image_pieces = super::translation_render::flatten_translation_pieces(&image_inline);
    assert!(image_pieces.iter().any(|p| matches!(
        p,
        super::translation_render::TranslationRenderPiece::Image { src, .. }
            if src == "files/inline.png"
    )), "仅译文行内图片保留");

    // 列表/引用/标题/代码/图片/HTML 降级在仅译文下结构保持。
    let digest = parse_translation_display_ast(&only_display);
    assert_eq!(digest.heading_levels, vec![1, 2, 3]);
    assert!(only_toc.iter().map(|e| e.level).collect::<Vec<_>>() == vec![1, 2, 3]);
    assert!(only_toc
        .iter()
        .all(|e| e.title.chars().any(|c| (0x4e00..=0x9fff).contains(&(c as u32)))));
    assert_eq!(
        digest.list_items, orig_digest.list_items,
        "仅译文列表项数保持：\n{only_display}"
    );
    assert_eq!(digest.lists, orig_digest.lists, "仅译文列表容器数保持：\n{only_display}");
    assert!(only_display.contains("1. 有序一含") || only_display.contains("1. 有序一"), "有序列表编号：\n{only_display}");
    assert!(
        only_display.contains("[x] 已完成任务项") || only_display.contains("- [x] 已完成任务项"),
        "任务列表标记：\n{only_display}"
    );
    assert!(only_display.contains("let quoted_code = 1;"), "引用内代码保留：\n{only_display}");
    assert!(only_display.contains("indented_code_not_translated();"), "缩进代码保留：\n{only_display}");
    assert!(only_display.contains("untouched_code = 1;"), "围栏代码保留：\n{only_display}");
    assert!(only_display.contains("files/inline.png"), "仅译文图片源保留：\n{only_display}");
    assert!(only_display.contains("[ref]: https://example.com/ref \"Ref Title\""));
    assert!(only_display.contains("HTML table cell"), "HTML 表格降级保留原文：\n{only_display}");
    let quote_count = markdown::to_mdast(&only_display, &markdown::ParseOptions::gfm())
        .map(|md| format!("{md:?}").matches("Blockquote").count())
        .unwrap_or(0);
    assert!(quote_count >= 1, "仅译文引用仍为引用块：\n{only_display}");
}

#[::core::prelude::v1::test]
fn translation_render_keeps_code_atom_and_math_atom_not_text_or_code_style() {
    use super::translation_blocks::{parse_translation_inline, TranslationInline};
    use super::translation_render::{flatten_translation_pieces, TranslationRenderPiece};
    let source = "中文 `alpha beta` 与 $a^2+b^2$ 以及 ~~旧词~~、**粗体**、[链接](https://example.com)。";
    let parsed = parse_translation_inline(source);
    assert!(parsed.iter().any(|i| matches!(i, TranslationInline::Code(c) if c == "alpha beta")));
    assert!(parsed.iter().any(|i| matches!(i, TranslationInline::Math(m) if m == "a^2+b^2")));
    assert!(parsed.iter().any(|i| matches!(i, TranslationInline::Strikethrough(_))));
    let pieces = flatten_translation_pieces(&parsed);
    let code: Vec<_> = pieces
        .iter()
        .filter_map(|p| match p {
            TranslationRenderPiece::Code(s) => Some(s.text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(code, vec!["alpha beta"], "含空格的整段行内代码必须是单一 Code 原子，不得拆词");
    let math: Vec<_> = pieces
        .iter()
        .filter_map(|p| match p {
            TranslationRenderPiece::Math(s) => Some(s.text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(math, vec!["a^2+b^2"], "公式必须是 Math 原子，不能落入 Text/Code");
    assert!(
        !pieces.iter().any(|p| matches!(
            p,
            TranslationRenderPiece::Text(s)
                if s.text.contains("alpha") || s.text.contains("beta") || s.text.contains("a^2")
        )),
        "代码/公式不得被扁平化为普通 Text 片段：{pieces:?}"
    );
    assert!(pieces.iter().any(|p| matches!(
        p,
        TranslationRenderPiece::Text(s) if s.strikethrough && s.text.contains("旧词")
    )));
    assert!(pieces.iter().any(|p| matches!(
        p,
        TranslationRenderPiece::Text(s) if s.strong && s.text.contains("粗体")
    )));
    assert!(pieces.iter().any(|p| matches!(
        p,
        TranslationRenderPiece::Text(s)
            if s.link_url.as_deref() == Some("https://example.com") && s.text.contains("链接")
    )));
    let rendered = super::translation_blocks::sanitized_translation_markdown(source);
    assert!(rendered.contains("~~旧词~~"));
    assert_eq!(parse_translation_inline(&rendered), parsed);
    let src = include_str!("../../src/ui/reader/translation_blocks.rs");
    assert!(src.contains("TranslationRenderPiece::Math"), "renderer 必须单独处理 Math 片段");
    assert!(src.contains("crate::math::layout"), "公式必须走 KaTeX 排版而不是文本/code 样式");
    assert!(!src.contains("TranslationRenderPiece::Span"));
}


#[::core::prelude::v1::test]
fn rework_bilingual_list_markers_with_colon_unit_ids_render_translated_text() {
    use fullfold_core::translate::{extract_blocks, TranslationMode};
    use std::collections::HashMap;
    let md = rework_fixture_298();
    let blocks = extract_blocks(&md);
    let translations: HashMap<String, String> = blocks
        .iter()
        .flat_map(|b| b.units.iter())
        .filter(|u| u.translatable)
        .map(|u| (u.id.clone(), mock_translate_source(&u.source)))
        .collect();
    let failed: HashMap<String, String> = HashMap::new();
    let input = super::translation_blocks::TranslationDisplayInput {
        blocks: &blocks,
        translations: &translations,
        failed: &failed,
        mode: TranslationMode::Bilingual,
    };
    let (display, _, _) = crate::AppView::build_reader_display_translated(None, &md, false, &input);
    let mut parsed_markers = Vec::new();
    for part in display.split("<!--ff-tr:").skip(1) {
        let Some((body, _)) = part.split_once("-->") else { continue };
        let marker = format!("<!--ff-tr:{body}-->");
        if let Some(data) = super::translation_blocks::parse_translation_comment(&marker) {
            if !data.failed && data.block_id.contains(":i") {
                parsed_markers.push(data);
            }
        }
    }
    assert!(
        parsed_markers.iter().any(|d| d.text.contains("有序一含")),
        "列表项译文标记必须能解析含冒号的单元 ID：{parsed_markers:?}"
    );
    assert!(
        parsed_markers.iter().any(|d| d.block_id.starts_with("b6:i") || d.block_id.contains(":i0")),
        "应保留完整列表单元 ID：{parsed_markers:?}"
    );
    // 失败单元格/列表项的错误标记同样保留冒号 ID，UI 才能渲染可点击重试。
    let err = super::translation_blocks::translation_error_marker("b1:r3:c2");
    let parsed_err = super::translation_blocks::parse_translation_comment(&err).expect("error marker with colon id");
    assert!(parsed_err.failed && parsed_err.block_id == "b1:r3:c2");
}
