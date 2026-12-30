//! 翻译与 AI：划词轻译浮层交互（从 translation_actions 拆出以守单文件体量红线）。

use fullfold_core::translate::{AiPreset, SelectionTranslation, TranslationSettings};
use crate::ui::reader_pane::PendingSelection;
use crate::state::translation::SelectionTranslationUi;
use crate::*;

impl AppView {
    // ---------- 划词轻译 ----------

    /// 打开/展开划词轻译气泡并请求后台翻译。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn translation_open_selection(
        &mut self,
        quote: String,
        context: String,
        highlight_id: Option<String>,
        start: usize,
        end: usize,
        cx: &mut Context<Self>,
    ) {
        let quote = quote.trim().to_string();
        if quote.is_empty() {
            return;
        }
        let mut settings = self.settings.translation.clone();
        settings.normalize();
        let sel = &mut self.translation.sel;
        sel.request_id = sel.request_id.wrapping_add(1);
        sel.open = true;
        sel.quote = quote.clone();
        sel.context = context.clone();
        sel.highlight_id = highlight_id;
        sel.selection_start = start;
        sel.selection_end = end;
        sel.loading = true;
        sel.result = None;
        sel.error = None;
        let request_id = sel.request_id;
        let now = Instant::now();
        let reduce = cx.reduce_motion() || !crate::motion::ui_motion_enabled();
        if reduce {
            sel.anim.jump(1.0);
        } else {
            sel.anim.retarget(1.0, 220.0, crate::motion::Curve::CssEase, now);
        }
        if !self.translation.secrets.is_configured(&settings) {
            let sel = &mut self.translation.sel;
            sel.loading = false;
            sel.error = Some(crate::i18n::t("请先配置翻译引擎").to_string());
            cx.notify();
            return;
        }
        let clip_id = self
            .clip_reader
            .as_ref()
            .map(|c| c.id.clone())
            .unwrap_or_default();
        self.bg.send(Job::TranslationSelection {
            request_id,
            clip_id,
            text: quote,
            context,
            settings,
            secrets: self.translation.secrets.clone(),
        });
        cx.notify();
    }

    /// 关闭划词轻译气泡（保留内容播放退场动画）并归还焦点。
    pub(crate) fn translation_close_selection(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sel = &mut self.translation.sel;
        if !sel.open && sel.anim.value(Instant::now()) <= 0.001 {
            return;
        }
        sel.open = false;
        sel.loading = false;
        sel.request_id = sel.request_id.wrapping_add(1);
        let now = Instant::now();
        if cx.reduce_motion() || !crate::motion::ui_motion_enabled() {
            sel.anim.jump(0.0);
        } else {
            sel.anim.retarget(0.0, 160.0, crate::motion::Curve::CssEase, now);
        }
        self.grid_focus.focus(window, cx);
        cx.notify();
    }

    /// 复制划词轻译结果。
    pub(crate) fn translation_copy_selection(&mut self, cx: &mut Context<Self>) {
        let Some(text) = self
            .translation
            .sel
            .result
            .as_ref()
            .map(|r| r.translation.clone())
            .filter(|t| !t.trim().is_empty())
        else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.show_notice(crate::i18n::t("已复制译文").into());
        cx.notify();
    }

    /// 把轻译译文存为当前文章的批注。
    pub(crate) fn translation_save_selection_as_note(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(translation) = self
            .translation
            .sel
            .result
            .as_ref()
            .map(|r| r.translation.trim().to_string())
            .filter(|t| !t.is_empty())
        else {
            return;
        };
        let hl_id = self.translation.sel.highlight_id.clone();
        let mut patched: Option<(ItemId, crate::api::HighlightOp)> = None;
        {
            let Some(clip) = &mut self.clip_reader else {
                return;
            };
            let Some(item) = &mut clip.item else {
                return;
            };
            if let Some(id) = hl_id {
                if item.highlights.iter().any(|h| h.id == id) {
                    clip.hl_history.record(&item.highlights);
                    if let Some(hl) = item.highlights.iter_mut().find(|h| h.id == id) {
                        hl.note = super::translation_helpers::append_note_text(&hl.note, &translation);
                    }
                    let updated = item.highlights.iter().find(|h| h.id == id).cloned();
                    patched = updated.map(|hl| (item.id.clone(), crate::api::HighlightOp::Update(hl)));
                }
            } else {
                let fallback = PendingSelection {
                    start: self.translation.sel.selection_start,
                    end: self.translation.sel.selection_end,
                    quote: self.translation.sel.quote.clone(),
                };
                let sel = clip.pending_sel.clone().unwrap_or(fallback);
                if sel.start >= sel.end || sel.quote.trim().is_empty() {
                    return;
                }
                let md = clip.markdown.clone().unwrap_or_default();
                let (prefix, suffix) =
                    fullfold_core::highlight::context_around(&md, sel.start, sel.end);
                let color = clip.active_hl_color.clone();
                let style = clip.active_hl_style;
                clip.hl_history.record(&item.highlights);
                let new_id = fullfold_core::highlight::new_highlight_id();
                let hl = Highlight {
                    id: new_id.clone(),
                    start: sel.start,
                    end: sel.end,
                    quote: sel.quote,
                    color,
                    style,
                    note: translation,
                    created_at: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0),
                    prefix,
                    suffix,
                };
                item.highlights.push(hl.clone());
                item.highlights.sort_by_key(|h| h.start);
                clip.pending_sel = None;
                clip.active_hl_id = Some(new_id);
                patched = Some((item.id.clone(), crate::api::HighlightOp::Add(hl)));
            }
        }
        if let Some((id, op)) = patched {
            self.sync_clip_highlights(cx);
            self.bg.send(Job::Patch {
                id,
                patch: Patch {
                    highlight_ops: vec![op],
                    ..Default::default()
                },
            });
            self.show_notice(crate::i18n::t("已存为批注").into());
        }
        self.translation_close_selection(window, cx);
    }

}

/// 预设切换时的默认填充（供设置页与测试复用）。
pub(crate) fn apply_ai_preset(settings: &mut TranslationSettings, preset: AiPreset) {
    crate::state::translation::TranslationState::apply_preset_defaults(settings, preset);
}

/// 当前选择轻译结果的辅助读取。
pub(crate) fn selection_result_text(sel: &SelectionTranslationUi) -> Option<&SelectionTranslation> {
    sel.result.as_ref()
}
