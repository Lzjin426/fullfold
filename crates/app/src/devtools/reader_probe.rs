//! Devtools-only reader probes: AI chat display plan / live details fold state,
//! translation state, annotation highlights and notice card text.
//!
//! 只读现有 UI 状态，不改变任何产品交互；所有输出写入 FULLFOLD_DEVTOOLS_STATE。

use gpui_kit::component::scroll::ScrollbarHandle;
use std::cell::RefCell;
use std::collections::HashMap;

use gpui_kit::*;
use serde_json::{json, Value};

use crate::AppView;

#[derive(Clone)]
struct DetailsLive {
    item: String,
    key: u64,
    summary: String,
    folded: bool,
    rect: Option<[f32; 4]>,
}

thread_local! {
    static DETAILS: RefCell<HashMap<(u64, String, u64), DetailsLive>> =
        RefCell::new(HashMap::new());
    static CITATION_COPY: RefCell<Option<Value>> = const { RefCell::new(None) };
}

/// 记录一次文末「复制引用」点击结果（只读探针，供真窗验收确认按钮真的走到剪贴板回读）。
pub(crate) fn note_citation_copy(succeeded: bool, body_chars: usize) {
    CITATION_COPY.with(|slot| {
        *slot.borrow_mut() = Some(json!({
            "attempted": true,
            "succeeded": succeeded,
            "feedback": if succeeded { "copied" } else { "failed" },
            "body_chars": body_chars,
        }));
    });
}

pub(crate) fn citation_copy_json() -> Value {
    CITATION_COPY.with(|slot| slot.borrow().clone().unwrap_or_else(|| json!({ "attempted": false })))
}

/// 记录一个 `<details>` 折叠块的实时摘要与折叠态（按窗口 + 条目 + 块键隔离）。
pub(crate) fn details_record(
    window: &Window,
    item: &str,
    key: u64,
    summary: &str,
    folded: bool,
) {
    let window_id = window.window_handle().window_id().as_u64();
    DETAILS.with(|map| {
        let mut map = map.borrow_mut();
        let entry = map
            .entry((window_id, item.to_string(), key))
            .or_insert_with(|| DetailsLive {
                item: item.to_string(),
                key,
                summary: String::new(),
                folded,
                rect: None,
            });
        entry.summary = summary.to_string();
        entry.folded = folded;
    });
}

/// 折叠块标题行的真实矩形探针（挂在 header 内，absolute 铺满不改变布局）。
pub(crate) fn details_rect_probe(item: &str, key: u64) -> impl IntoElement {
    let item = item.to_string();
    canvas(
        move |bounds, window, _cx| {
            let window_id = window.window_handle().window_id().as_u64();
            let next = [
                bounds.origin.x.as_f32(),
                bounds.origin.y.as_f32(),
                bounds.size.width.as_f32(),
                bounds.size.height.as_f32(),
            ];
            DETAILS.with(|map| {
                if let Some(entry) = map.borrow_mut().get_mut(&(window_id, item.clone(), key)) {
                    entry.rect = Some(next);
                }
            });
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

fn details_json(window_id: u64, item: &str) -> Value {
    let mut list: Vec<DetailsLive> = DETAILS.with(|map| {
        map.borrow()
            .iter()
            .filter(|((wid, entry_item, _), _)| *wid == window_id && entry_item == item)
            .map(|(_, value)| value.clone())
            .collect()
    });
    list.sort_by(|a, b| {
        let ya = a.rect.map(|r| r[1]).unwrap_or(f32::MAX);
        let yb = b.rect.map(|r| r[1]).unwrap_or(f32::MAX);
        ya.partial_cmp(&yb)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.key.cmp(&b.key))
    });
    json!(
        list.iter()
            .map(|entry| json!({
                "item": entry.item,
                "key": format!("{:x}", entry.key),
                "summary": entry.summary,
                "folded": entry.folded,
                "rect": entry.rect.map(|r| json!(r)),
            }))
            .collect::<Vec<_>>()
    )
}

/// 归档内容的稳定结构摘要（纯函数，单测可覆盖）。
pub(crate) fn chat_archive_summary(archive: &fullfold_core::chat::ChatArchive) -> Value {
    let mut thinking = 0usize;
    let mut code = 0usize;
    let mut formula = 0usize;
    let mut table = 0usize;
    let mut quote = 0usize;
    let mut langs: Vec<String> = Vec::new();
    let mut images: Vec<Value> = Vec::new();
    let mut sources: Vec<Value> = Vec::new();
    let mut inline_formula = false;
    for round in &archive.rounds {
        if round.question.contains('$') {
            inline_formula = true;
        }
        for block in &round.answer {
            match block.kind.as_str() {
                "thinking" => thinking += 1,
                "code" => {
                    code += 1;
                    if let Some(lang) = block.lang.as_deref().filter(|l| !l.trim().is_empty()) {
                        if !langs.iter().any(|item| item == lang) {
                            langs.push(lang.to_string());
                        }
                    }
                }
                "formula" => formula += 1,
                "table" => table += 1,
                "quote" => quote += 1,
                "source" => {
                    sources.push(json!({
                        "title": block.title,
                        "url": block.url,
                        "text": block.text,
                    }));
                }
                "image" => {
                    images.push(json!({
                        "alt": block.alt,
                        "prompt": block.prompt,
                        "local_path": block.local_path,
                        "url": block.url,
                    }));
                }
                "paragraph" if block.text.contains('$') => inline_formula = true,
                _ => {}
            }
        }
    }
    json!({
        "rounds": archive.rounds.len(),
        "thinking_blocks": thinking,
        "code_blocks": code,
        "code_langs": langs,
        "formula_blocks": formula,
        "inline_formula": inline_formula,
        "table_blocks": table,
        "quote_blocks": quote,
        "source_links": sources,
        "images": images,
    })
}

pub(crate) fn reader_chat_json(app: &AppView, window_id: u64) -> Value {
    let Some(clip) = app.clip_reader.as_ref() else {
        return json!({ "present": false });
    };
    let item_id = clip.item.as_ref().map(|item| item.id.clone());
    let Some(item) = clip.item.as_ref() else {
        return json!({ "present": false, "item": item_id });
    };
    let Some(archive) = item.chat.as_ref() else {
        return json!({ "present": false, "item": item.id, "non_chat": true });
    };
    let markdown = clip.markdown.as_deref().unwrap_or("");
    let plan = crate::ui::reader_chat::display_plan(markdown, archive);
    let ask_markers = plan
        .inserts
        .iter()
        .filter(|(_, text)| text == crate::ui::reader_chat::ASK_MARKER)
        .count();
    let summary = chat_archive_summary(archive);
    let (platform, model, rounds_label) = crate::ui::reader_chat::meta_parts(archive);
    let details = details_json(window_id, &item.id);
    let thinking_details: Vec<&Value> = details
        .as_array()
        .map(|list| {
            list.iter()
                .filter(|entry| {
                    entry["summary"].as_str().is_some_and(|text| {
                        crate::ui::reader_chat::thinking_is_default_folded(text)
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let all_thinking_folded = !thinking_details.is_empty()
        && thinking_details
            .iter()
            .all(|entry| entry["folded"].as_bool() == Some(true));
    json!({
        "present": true,
        "item": item.id,
        "platform": archive.platform,
        "platform_label": archive.platform_label,
        "model": archive.model,
        "scope": archive.scope,
        "title": archive.title,
        "source_url": archive.source_url,
        "meta": { "platform": platform, "model": model, "rounds": rounds_label },
        "ask_surface": {
            "markers": ask_markers,
            "enabled": ask_markers > 0,
            "round_labels_hidden": plan.rewrites.len() > 0,
            "plan_rewrites": plan.rewrites.len(),
        },
        "blocks": summary,
        "thinking_summary": fullfold_core::chat::THINKING_SUMMARY,
        "details": details,
        "thinking": {
            "rendered": thinking_details.len(),
            "all_folded": all_thinking_folded,
        },
        "markdown_len": markdown.len(),
    })
}

fn translation_mode_name(mode: fullfold_core::translate::TranslationMode) -> &'static str {
    use fullfold_core::translate::TranslationMode;
    match mode {
        TranslationMode::Original => "original",
        TranslationMode::Bilingual => "bilingual",
        TranslationMode::TranslationOnly => "translation_only",
    }
}

fn translation_status_name(status: &crate::state::translation::TranslationStatus) -> Value {
    use crate::state::translation::TranslationStatus;
    match status {
        TranslationStatus::Idle => json!({"kind": "idle"}),
        TranslationStatus::LoadingCache => json!({"kind": "loading_cache"}),
        TranslationStatus::Translating { done, total } => {
            json!({"kind": "translating", "done": done, "total": total})
        }
        TranslationStatus::Ready => json!({"kind": "ready"}),
        TranslationStatus::Failed(message) => json!({"kind": "failed", "message": message}),
    }
}

pub(crate) fn reader_translation_json(app: &AppView) -> Value {
    let tr = &app.translation.reader;
    let sel = &app.translation.sel;
    let blocks: Vec<Value> = tr
        .blocks
        .iter()
        .map(|block| {
            json!({
                "id": block.id,
                "kind": format!("{:?}", block.kind),
                "translatable": block.translatable,
                "source_hash": fullfold_core::translate::text_hash(&block.text),
                "text": block.text,
            })
        })
        .collect();
    json!({
        "clip_id": tr.clip_id,
        "mode": translation_mode_name(tr.mode),
        "status": translation_status_name(&tr.status),
        "menu_open": tr.menu_open,
        "has_translations": tr.has_translations(),
        "translations_count": tr.translations.len(),
        "translation_ids": tr.translations.keys().cloned().collect::<Vec<_>>(),
        "blocks": blocks,
        "content_hash": tr.content_hash,
        "engine_key": tr.engine_key,
        "target_lang": tr.target_lang,
        "request_id": tr.request_id,
        "sync_echo": app.translation.sync_echo,
        "selection": {
            "open": sel.open,
            "loading": sel.loading,
            "quote": sel.quote,
            "context": sel.context,
            "highlight_id": sel.highlight_id,
            "error": sel.error,
            "result": sel.result.as_ref().map(|result| json!({
                "translation": result.translation,
                "terms": result.terms.len(),
            })),
        },
    })
}

pub(crate) fn annotation_extra_json(app: &AppView) -> Value {
    let Some(clip) = app.clip_reader.as_ref() else {
        return json!({});
    };
    let highlights: Vec<Value> = clip
        .item
        .as_ref()
        .map(|item| {
            item.highlights
                .iter()
                .map(|hl| {
                    json!({
                        "id": hl.id,
                        "start": hl.start,
                        "end": hl.end,
                        "quote": hl.quote,
                        "color": hl.color,
                        "style": hl.style.as_str(),
                        "note": hl.note,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let pending_sel = clip.pending_sel.as_ref().map(|sel| {
        json!({ "start": sel.start, "end": sel.end, "quote": sel.quote })
    });
    let active_quote = clip
        .active_hl_id
        .as_ref()
        .and_then(|id| {
            clip.item
                .as_ref()?
                .highlights
                .iter()
                .find(|hl| &hl.id == id)
        })
        .map(|hl| hl.quote.clone());
    let toolbar_visible = clip.view_mode
        == crate::ui::reader_pane::ReaderViewMode::Clean
        && (pending_sel.is_some()
            || (clip.active_hl_pill_open && clip.active_hl_id.is_some()));
    json!({
        "pending_sel": pending_sel,
        "active_quote": active_quote,
        "toolbar_visible": toolbar_visible,
        "note_editing": clip.editing_hl.as_ref().map(|(id, _, _)| id.clone()),
        "highlights": highlights,
    })
}

pub(crate) fn notice_cards_json(app: &AppView) -> Value {
    let cards: Vec<Value> = app
        .notices
        .cards
        .iter()
        .map(|card| {
            json!({
                "key": card.key,
                "title": card.title,
                "body": card.body,
                "tone": format!("{:?}", card.tone).to_ascii_lowercase(),
                "has_action": card.action.is_some(),
                "action": card.action.as_ref().map(notice_action_kind),
            })
        })
        .collect();
    json!({ "cards": cards, "toast": app.notices.toast.as_ref().map(|t| t.text.clone()) })
}

pub(crate) fn notice_action_kind(action: &crate::ui::notifications::NoticeAction) -> &'static str {
    use crate::ui::notifications::NoticeAction;
    match action {
        NoticeAction::RetryRescan => "retry_rescan",
        NoticeAction::OpenConnections => "open_connections",
        NoticeAction::OpenExtension => "open_extension",
        NoticeAction::OpenVideoSettings => "open_video_settings",
        NoticeAction::OpenLogFolder => "open_log_folder",
        NoticeAction::CancelImport => "cancel_import",
        NoticeAction::RetryTagCleanup { .. } => "retry_tag_cleanup",
        NoticeAction::LocateGalleryItem { .. } => "locate_gallery_item",
        NoticeAction::RetryExit => "retry_exit",
        NoticeAction::RetryTagBatch { .. } => "retry_tag_batch",
        NoticeAction::RetryExternalTagBatch { .. } => "retry_external_tag_batch",
        NoticeAction::RetryFolderUndo { .. } => "retry_folder_undo",
    }
}

/// 更新状态与菜单检查待反馈标记（devtools 状态文件验收证据）。
pub(crate) fn update_menu_json(app: &AppView) -> Value {
    use crate::update::{self, State};
    let status = match &app.updates.status {
        State::Idle => json!({ "kind": "idle" }),
        State::Checking => json!({ "kind": "checking" }),
        State::Current => json!({ "kind": "current" }),
        State::Available(offer) => json!({
            "kind": "available",
            "version": offer.version.as_str(),
            "notes": offer.notes,
            "asset": offer.asset.name.as_str(),
            "size": offer.asset.size,
        }),
        State::Downloading { offer, received, total } => json!({
            "kind": "downloading",
            "version": offer.version.as_str(),
            "received": received,
            "total": total,
        }),
        State::Verifying { offer } => {
            json!({ "kind": "verifying", "version": offer.version.as_str() })
        }
        State::Staged { version, .. } => json!({ "kind": "staged", "version": version.as_str() }),
        State::Ready { version, .. } => json!({ "kind": "ready", "version": version.as_str() }),
        State::Installing { version, .. } => {
            json!({ "kind": "installing", "version": version.as_str() })
        }
        State::Restarting { version } => {
            json!({ "kind": "restarting", "version": version.as_str() })
        }
        State::InstallFailed { version, message, .. } => json!({
            "kind": "install_failed",
            "version": version.as_str(),
            "message": message.as_str(),
        }),
        State::Failed(message) => json!({ "kind": "failed", "message": message.as_str() }),
    };
    let dialog = app.updates.update_dialog.as_ref().map(|dialog| {
        let blocks = dialog.model.notes.as_deref().unwrap_or(&[]);
        let visual = match dialog.model.visual {
            update::UpdateDialogVisual::Available => "available",
            update::UpdateDialogVisual::Staged => "staged",
            update::UpdateDialogVisual::Failed => "failed",
        };
        let action = match dialog.model.action {
            update::UpdateDialogAction::DownloadUpdate => "download_update",
            update::UpdateDialogAction::RetryCheck => "retry_check",
            update::UpdateDialogAction::RestartUpdate => "restart_update",
            update::UpdateDialogAction::OpenInstaller => "open_installer",
            update::UpdateDialogAction::RetryInstall => "retry_install",
        };
        let focus = match dialog.focus {
            crate::state::update::UpdateDialogFocus::Secondary => "secondary",
            crate::state::update::UpdateDialogFocus::Primary => "primary",
        };
        let scroll = &dialog.scroll;
        json!({
            "open": true,
            "title": dialog.model.title.as_str(),
            "subtitle": dialog.model.subtitle.as_str(),
            "visual": visual,
            "primary_label": dialog.model.primary_label.as_str(),
            "secondary_label": dialog.model.secondary_label.as_str(),
            "action": action,
            "focus": focus,
            "message": dialog.model.message,
            "hint": dialog.model.hint,
            "notes_block_count": blocks.len(),
            "notes_plain": update::release_notes_plain_text(blocks),
            "return_focus": dialog.return_focus.is_some(),
            "scroll_offset": scroll.offset().y.as_f32(),
            "scroll_viewport_h": scroll.bounds().size.height.as_f32(),
            "scroll_content_h": scroll.content_size().height.as_f32(),
        })
    });
    #[cfg(feature = "devtools")]
    let last_action = app.updates.dev_last_update_action;
    #[cfg(not(feature = "devtools"))]
    let last_action: Option<&'static str> = None;
    #[cfg(feature = "devtools")]
    let dialog_focused = app.updates.dev_dialog_focused;
    #[cfg(not(feature = "devtools"))]
    let dialog_focused = false;
    #[cfg(feature = "devtools")]
    let focus_restored = app.updates.dev_return_focus_restored;
    #[cfg(not(feature = "devtools"))]
    let focus_restored = false;
    json!({
        "status": status,
        "menu_feedback_pending": app.updates.menu_feedback_pending,
        "dialog": dialog,
        "last_action": last_action,
        "dialog_focused": dialog_focused,
        "focus_restored": focus_restored,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fullfold_core::chat::{ChatArchive, ChatBlock, ChatRound};

    fn block(kind: &str, text: &str) -> ChatBlock {
        ChatBlock { kind: kind.into(), text: text.into(), ..Default::default() }
    }

    #[::core::prelude::v1::test]
    fn chat_summary_counts_all_nine_site_block_shapes() {
        let archive = ChatArchive {
            platform: "deepseek".into(),
            platform_label: "DeepSeek".into(),
            model: Some("deepseek-v4.1".into()),
            title: "对话".into(),
            source_url: "https://example.com/chat".into(),
            scope: "whole".into(),
            rounds: vec![
                ChatRound {
                    index: 0,
                    question: "质能关系 $E=mc^2$".into(),
                    answer: vec![
                        block("thinking", "先分析"),
                        block("paragraph", "正文"),
                        ChatBlock { kind: "code".into(), lang: Some("rust".into()), text: "fn a() {}".into(), ..Default::default() },
                        block("formula", "\\int_0^1 x^2 dx"),
                        block("table", "| a | b |\n| - | - |"),
                        block("quote", "引用"),
                        ChatBlock { kind: "source".into(), title: Some("文档".into()), url: Some("https://example.com/doc".into()), ..Default::default() },
                        ChatBlock { kind: "image".into(), alt: Some("示意图".into()), prompt: Some("提示词".into()), local_path: Some("files/inline/a.png".into()), url: Some("https://example.com/a.png".into()), ..Default::default() },
                    ],
                },
                ChatRound {
                    index: 1,
                    question: "继续追问".into(),
                    answer: vec![block("thinking", "第二轮"), block("paragraph", "只读")],
                },
            ],
            clip: None,
            captured_at: "2026-12-25T00:00:00Z".into(),
            updated_at: "2026-12-25T00:00:00Z".into(),
        };
        assert!(archive.validate().is_ok());
        let summary = chat_archive_summary(&archive);
        assert_eq!(summary["rounds"], 2);
        assert_eq!(summary["thinking_blocks"], 2);
        assert_eq!(summary["code_blocks"], 1);
        assert_eq!(summary["code_langs"], json!(["rust"]));
        assert_eq!(summary["formula_blocks"], 1);
        assert_eq!(summary["inline_formula"], true);
        assert_eq!(summary["table_blocks"], 1);
        assert_eq!(summary["quote_blocks"], 1);
        assert_eq!(summary["source_links"][0]["url"], "https://example.com/doc");
        assert_eq!(summary["images"][0]["alt"], "示意图");
        assert_eq!(summary["images"][0]["prompt"], "提示词");
        assert_eq!(summary["images"][0]["local_path"], "files/inline/a.png");
    }
}
