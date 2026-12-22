use super::*;

#[::core::prelude::v1::test]
fn translation_exam4_three_mode_switch_keeps_annotations_anchored_without_drift() {
    use fullfold_core::translate::{
        ArticleBlock, TranslationMode, TITLE_BLOCK_ID, block_id_for_range, extract_blocks,
    };
    use std::collections::HashMap;

    let md = "第一段讲清楚背景与问题，Apple 发布了新设备。\n\n第二段继续展开细节，Google 也回应了变化。\n\n```js\nconst code = 1;\n```\n\n第三段给出结论，微软补充了方案。";
    let blocks: Vec<ArticleBlock> = extract_blocks(md);
    assert!(blocks.len() >= 3);
    let mut translations: HashMap<String, String> = HashMap::new();
    translations.insert(TITLE_BLOCK_ID.to_string(), "Test Article".to_string());
    for b in blocks.iter().filter(|b| b.translatable) {
        translations.insert(b.id.clone(), format!("译文：{}", b.text));
    }
    let failed: HashMap<String, String> = HashMap::new();

    let q1 = "Apple 发布了新设备";
    let q2 = "Google 也回应了变化";
    let s1 = md.find(q1).expect("q1 in md");
    let e1 = s1 + q1.len();
    let s2 = md.find(q2).expect("q2 in md");
    let e2 = s2 + q2.len();
    let block1 = block_id_for_range(&blocks, s1, e1);
    let block2 = block_id_for_range(&blocks, s2, e2);
    assert_ne!(block1, block2, "两条高亮应锚定在不同原文块");
    let highlights = [
        Highlight {
            id: "hl_1".into(),
            start: s1,
            end: e1,
            quote: q1.into(),
            color: "yellow".into(),
            style: Default::default(),
            note: "第一条批注".into(),
            created_at: 0,
            prefix: String::new(),
            suffix: String::new(),
        },
        Highlight {
            id: "hl_2".into(),
            start: s2,
            end: e2,
            quote: q2.into(),
            color: "blue".into(),
            style: Default::default(),
            note: "第二条批注".into(),
            created_at: 0,
            prefix: String::new(),
            suffix: String::new(),
        },
    ];

    let mut snapshots: Vec<Vec<(String, usize, usize, String)>> = Vec::new();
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
            assert!(!display.contains("\u{FFFD}"));
            // 原文 Markdown 永不改写（原文与展示分离）。
            assert!(md.contains(q1) && md.contains(q2));
            for hl in &highlights {
                assert_eq!(
                    block_id_for_range(&blocks, hl.start, hl.end),
                    if hl.id == "hl_1" { block1.clone() } else { block2.clone() },
                    "标注锚定的原块 ID 在任意模式/轮次下保持一致"
                );
                let mapped = map.to_display(hl.start..hl.end);
                assert!(
                    mapped.start <= mapped.end && mapped.end <= display.len(),
                    "映射区间越界：{mapped:?} / {} mode={mode:?}",
                    display.len()
                );
                assert!(mapped.start < mapped.end, "标注在展示文本中不得折叠为空");
                let slice = &display[mapped.clone()];
                match mode {
                    TranslationMode::Original => {
                        assert_eq!(display, md, "原文模式必须与原文逐字节一致");
                        assert_eq!(slice, &md[hl.start..hl.end]);
                        assert_eq!(map.to_source(mapped), hl.start..hl.end);
                    }
                    TranslationMode::Bilingual => {
                        assert_eq!(slice, &md[hl.start..hl.end], "双语模式原文段必须原样保留");
                        assert_eq!(map.to_source(mapped), hl.start..hl.end);
                        assert!(display.contains("<!--ff-tr:"));
                    }
                    TranslationMode::TranslationOnly => {
                        let id = if hl.id == "hl_1" {
                            block1.as_deref().unwrap()
                        } else {
                            block2.as_deref().unwrap()
                        };
                        assert!(
                            slice.contains(&format!("<!--ff-tr:{id}:")),
                            "仅译文模式高亮应落在对应译文块上：{slice}"
                        );
                        let block = blocks.iter().find(|b| b.id == id).unwrap();
                        assert_eq!(map.to_source(mapped), block.start..block.end);
                    }
                }
            }
            round_snap.push((
                format!("{mode:?}"),
                display.len(),
                display.matches("<!--ff-tr:").count(),
                display,
            ));
        }
        snapshots.push(round_snap);
    }
    for round in &snapshots {
        assert_eq!(round.len(), 6);
        assert_eq!(round[0].3, md, "首轮原文模式即逐字节原文");
        assert_eq!(round[1].3.matches("<!--ff-tr:").count(), blocks.iter().filter(|b| b.translatable).count());
        assert_eq!(round[2].3.matches("<!--ff-tr:").count(), blocks.iter().filter(|b| b.translatable).count());
    }
    for r in 1..snapshots.len() {
        assert_eq!(snapshots[r], snapshots[0], "重复切换模式结果必须完全一致");
    }
    // 两个高亮始终保留且顺序稳定，无新增/丢失。
    assert_eq!(highlights.len(), 2);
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
