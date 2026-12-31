//! Devtools-only reader interaction commands: quote selection (same PendingSelection
//! the real text-selection handler writes), translation entry cache/reload, and
//! notice action click routing.

use super::*;
use crate::ui::reader_pane::PendingSelection;

/// 在指定窗口当前阅读正文里按引文建立真实 `PendingSelection`（走现有划词浮条/批注/轻译链路）。
pub(super) fn select_quote_in_view(app: &mut AppView, quote: &str) -> bool {
    let quote = quote.trim();
    if quote.is_empty() {
        return false;
    }
    let Some(clip) = app.clip_reader.as_mut() else {
        return false;
    };
    let Some(markdown) = clip.markdown.clone() else {
        return false;
    };
    let Some(start) = markdown.find(quote) else {
        return false;
    };
    clip.pending_sel = Some(PendingSelection {
        start,
        end: start + quote.len(),
        quote: quote.to_string(),
    });
    true
}

pub(super) fn clear_selection_in_view(app: &mut AppView) {
    if let Some(clip) = app.clip_reader.as_mut() {
        clip.pending_sel = None;
    }
}

pub(super) fn trigger_notice_action(
    app: &mut AppView,
    arg: &str,
    window: &mut gpui_kit::Window,
    cx: &mut Context<AppView>,
) -> bool {
    let target = app
        .notices
        .cards
        .iter()
        .find(|card| {
            card.action.is_some()
                && (arg.is_empty() || card.key == arg || card.key.contains(arg))
        })
        .map(|card| (card.id, card.key.clone(), card.action.clone()));
    let Some((card_id, _key, action)) = target else {
        app.devtools_hub.action_error = Some(format!("notice-action-not-found:{arg}"));
        return false;
    };
    if matches!(action, Some(crate::ui::notifications::NoticeAction::CancelImport)) {
        app.cancel_import(cx);
        return true;
    }
    app.notices.remove_card_id(card_id);
    app.dev_dirty = true;
    app.perform_notice_action(action, window, cx);
    cx.notify();
    true
}

fn apply_translation(
    app: &mut AppView,
    value: &str,
    window: &mut gpui_kit::Window,
    cx: &mut Context<AppView>,
) -> bool {
    use fullfold_core::translate::TranslationMode;
    let (action, arg) = super::commands_mount::split_action(value);
    match action.to_ascii_lowercase().as_str() {
        "bilingual" => {
            app.translation_set_mode(TranslationMode::Bilingual, cx);
            true
        }
        "translation_only" | "translated" | "only" => {
            app.translation_set_mode(TranslationMode::TranslationOnly, cx);
            true
        }
        "original" => {
            app.translation_set_mode(TranslationMode::Original, cx);
            true
        }
        "reload" => {
            app.translation_reload_reader_cache(cx);
            true
        }
        "start" => {
            app.translation_start(false, cx);
            true
        }
        "refresh" => {
            app.translation_start(true, cx);
            true
        }
        "retry_all" | "retry_all_failed" => {
            app.translation_retry_all_failed(cx);
            true
        }
        "retry" => {
            if arg.trim().is_empty() {
                app.devtools_hub.action_error = Some("translation-retry-missing-id".to_string());
                false
            } else {
                let id = if arg.trim() == "title" {
                    fullfold_core::translate::TITLE_BLOCK_ID.to_string()
                } else {
                    arg.trim().to_string()
                };
                app.translation_retry_block(id, cx);
                true
            }
        }
        "copy_markdown" => app.clip_reader_copy_markdown(cx),
        "copy_html" => app.clip_reader_copy_html(cx),
        "menu" => match arg.to_ascii_lowercase().as_str() {
            "open" | "1" | "true" => {
                if !app.translation.reader.menu_open {
                    app.translation_toggle_menu(cx);
                }
                true
            }
            "close" | "0" | "false" => {
                app.translation_close_menu(cx);
                true
            }
            _ => {
                app.translation_toggle_menu(cx);
                true
            }
        },
        "selection_close" => {
            app.translation_close_selection(window, cx);
            true
        }
        "selection_save" => {
            app.translation_save_selection_as_note(window, cx);
            true
        }
        "selection_copy" => {
            app.translation_copy_selection(cx);
            true
        }
        _ => {
            app.devtools_hub.action_error = Some(format!("unknown-translation-action:{action}"));
            false
        }
    }
}

pub(super) fn apply_reader_command(
    app: &mut AppView,
    key: &str,
    value: &str,
    window: &mut gpui_kit::Window,
    cx: &mut Context<AppView>,
) -> bool {
    match key {
        "select" => {
            let ok = select_quote_in_view(app, value);
            if !ok {
                app.devtools_hub.action_error = Some(format!("quote-not-found:{value}"));
            }
            cx.notify();
            ok
        }
        "selection_clear" => {
            clear_selection_in_view(app);
            cx.notify();
            true
        }
        "translation" => apply_translation(app, value, window, cx),
        "recapture" => {
            if app.modal.recapture_queue.is_empty() {
                app.devtools_hub.action_error = Some("recapture-prompt-not-open".into());
                return false;
            }
            let choice = match value.trim().to_ascii_lowercase().as_str() {
                "new" | "create-new" | "createnew" => {
                    fullfold_core::recapture::RecaptureChoice::CreateNew
                }
                _ => fullfold_core::recapture::RecaptureChoice::Overwrite,
            };
            app.submit_recapture_choice(choice, cx);
            cx.notify();
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn trim_quote_is_required_and_blank_rejected() {
        // 纯函数边界：空白引文不得伪造选区（不依赖 AppView）。
        assert!(!select_quote_in_view_is_valid("   "));
        assert!(select_quote_in_view_is_valid(" 一段引文 "));
    }

    fn select_quote_in_view_is_valid(quote: &str) -> bool {
        !quote.trim().is_empty()
    }
}
