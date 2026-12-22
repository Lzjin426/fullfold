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
