//! 翻译与 AI：全文翻译调度、三态切换、划词轻译、列表译题与后台消息处理。
use std::collections::HashMap;
use fullfold_core::translate::{
    looks_foreign, AiPreset, EngineKind, SelectionTranslation, TranslationKey, TranslationMode,
    TranslationRecord, TranslationSecrets, TranslationSettings, TITLE_BLOCK_ID,
};
use crate::bg::{Job, TranslationRunRequest, TranslationRunSummary};
use crate::ui::reader_pane::PendingSelection;
use crate::state::translation::{
    ReaderTranslationState, SelectionTranslationUi, TranslationStatus,
};
use crate::*;
impl AppView {
    fn translation_key_for_reader(&self) -> Option<TranslationKey> {
        let tr = &self.translation.reader;
        let clip_id = tr.clip_id.clone()?;
        Some(TranslationKey {
            clip_id,
            content_hash: tr.content_hash.clone(),
            target_lang: tr.target_lang.clone(),
            engine_key: tr.engine_key.clone(),
        })
    }
    /// 文章提交到阅读器后准备翻译状态并读取本地缓存（离线 0 秒命中）。
    pub(crate) fn translation_prepare_for_article(
        &mut self,
        clip_id: &ItemId,
        markdown: &str,
        cx: &mut Context<Self>,
    ) {
        self.translation
            .reader
            .reset_for_clip(clip_id, markdown, &self.settings.translation);
        self.translation.sel = SelectionTranslationUi::default();
        let target = self.settings.translation.target_lang_code();
        let foreign = looks_foreign(markdown, &target);
        self.translation.reader.pending_auto_start =
            self.settings.translation.auto_translate && foreign;
        self.translation.reader.status = TranslationStatus::LoadingCache;
        if let Some(key) = self.translation_key_for_reader() {
            self.bg.send(Job::TranslationLoad {
                request_id: self.translation.reader.request_id,
                key,
            });
        }
        self.translation_request_titles(cx);
    }
    /// 打开设置 › 翻译与 AI。
    pub(crate) fn translation_open_settings(&mut self, cx: &mut Context<Self>) {
        self.translation_close_menu(cx);
        self.open_settings(crate::ui::settings_modal::SettingsTab::Translation, cx);
    }
    /// 顶栏「译」按钮：展开/收起锚定菜单。
    pub(crate) fn translation_toggle_menu(&mut self, cx: &mut Context<Self>) {
        if !self.translation.reader.menu_open
            && self
                .translation
                .reader
                .menu_closed_at
                .is_some_and(|t| t.elapsed().as_millis() < 120)
        {
            self.translation.reader.menu_closed_at = None;
            return;
        }
        let next = !self.translation.reader.menu_open;
        self.translation.reader.menu_closed_at = None;
        if next {
            self.dismiss_transient_overlays();
            self.close_reader_find_silent(cx);
            if let Some(clip) = &mut self.clip_reader {
                clip.typography_open = false;
                clip.archive_confirm_open = false;
            }
        }
        self.translation.reader.menu_open = next;
        cx.notify();
    }
    /// 关闭翻译菜单并归还焦点。
    pub(crate) fn translation_close_menu(&mut self, cx: &mut Context<Self>) {
        if self.translation.reader.menu_open {
            self.translation.reader.menu_open = false;
            self.translation.reader.menu_closed_at = Some(Instant::now());
            cx.notify();
        }
    }
    /// 切换显示模式（原文 / 双语 / 仅译文）；无译文时自动触发翻译。
    pub(crate) fn translation_set_mode(&mut self, mode: TranslationMode, cx: &mut Context<Self>) {
        self.translation.reader.mode = mode;
        self.translation.reader.menu_open = false;
        self.translation.reader.visible_items = None;
        let has_tr = self.translation.reader.has_translations();
        let busy = self.translation.reader.status.is_busy();
        if mode != TranslationMode::Original && !has_tr && !busy {
            self.translation_start(false, cx);
            return;
        }
        self.translation_rebuild_display(cx);
        cx.notify();
    }

    /// 切换引擎：未配 Key 引导去设置；已配置只重载缓存（Idle），不自动发网络请求。
    pub(crate) fn translation_select_engine(&mut self, kind: EngineKind, cx: &mut Context<Self>) {
        let mut settings = self.settings.translation.clone();
        settings.engine = kind.as_str().to_string();
        settings.normalize();
        if !self.translation.secrets.is_configured(&settings) {
            self.show_notice(
                crate::i18n::t("请先在「设置 › 翻译与 AI」中配置该引擎的 API Key").into(),
            );
            self.translation_open_settings(cx);
            return;
        }
        self.settings.translation = settings;
        self.save_preferences();
        self.translation_reload_reader_cache(cx);
        self.translation_request_titles(cx);
    }

    /// 设置/引擎变化后重载当前文章本地缓存：保持 Idle，不自动联网。
    pub(crate) fn translation_reload_reader_cache(&mut self, cx: &mut Context<Self>) {
        if self.translation.reader.clip_id.is_none() {
            cx.notify();
            return;
        }
        super::translation_helpers::reset_reader_for_settings(
            &mut self.translation.reader,
            &self.settings.translation,
        );
        let request_id = self.translation.reader.request_id;
        if let Some(key) = self.translation_key_for_reader() {
            self.bg.send(Job::TranslationLoad { request_id, key });
        }
        self.translation_rebuild_display(cx);
        cx.notify();
    }

    /// 开始（或重新翻译）当前文章全文翻译。
    pub(crate) fn translation_start(&mut self, force_refresh: bool, cx: &mut Context<Self>) {
        let Some(item) = self.clip_reader.as_ref().and_then(|c| c.item.clone()) else {
            return;
        };
        if item.kind != ItemKind::Article || self.clip_reader.as_ref().and_then(|c| c.markdown.clone()).is_none() {
            return;
        }
        let mut settings = self.settings.translation.clone();
        settings.normalize();
        if !self.translation.secrets.is_configured(&settings) {
            self.show_notice(
                crate::i18n::t("请先在「设置 › 翻译与 AI」中配置该引擎的 API Key").into(),
            );
            self.translation_open_settings(cx);
            return;
        }
        let target = settings.target_lang_code();
        let engine_key = settings.engine_key();
        let cancel = {
            let tr = &mut self.translation.reader;
            if tr.clip_id.is_none() {
                return;
            }
            if tr.mode == TranslationMode::Original {
                tr.mode = if settings.default_mode == "translation" {
                    TranslationMode::TranslationOnly
                } else {
                    TranslationMode::Bilingual
                };
            }
            tr.target_lang = target.clone();
            tr.engine_key = engine_key.clone();
            tr.request_id = tr.request_id.wrapping_add(1);
            tr.retranslating = force_refresh;
            tr.retry_block_id = None;
            tr.done_batches = 0;
            tr.failed.clear();
            if force_refresh {
                tr.translations.clear();
                tr.has_any = false;
            }
            let pending_blocks = tr
                .blocks
                .iter()
                .filter(|b| b.translatable && (force_refresh || !tr.translations.contains_key(&b.id)))
                .count()
                + usize::from(force_refresh || !tr.translations.contains_key(TITLE_BLOCK_ID));
            tr.total_batches = pending_blocks.div_ceil(4).max(1);
            tr.status = TranslationStatus::Translating { done: 0, total: tr.total_batches };
            tr.menu_open = false;
            tr.pending_auto_start = false;
            tr.begin_cancel_token()
        };
        let visible_block_ids = self.translation_visible_block_ids(cx);
        let Some(key) = self.translation_key_for_reader() else {
            return;
        };
        let request_id = self.translation.reader.request_id;
        let blocks = self.translation.reader.blocks.clone();
        let request = TranslationRunRequest {
            key,
            blocks,
            title: Some(item.title.clone()).filter(|t| !t.trim().is_empty()),
            visible_block_ids,
            batch_size: 4,
            concurrency: settings.concurrency(),
            force_refresh,
            settings,
            secrets: self.translation.secrets.clone(),
            cancel,
            retry_block_id: None,
        };
        self.bg.send(Job::TranslationRun {
            request_id,
            request,
        });
        self.translation_rebuild_display(cx);
        cx.notify();
    }

    fn translation_visible_block_ids(&self, cx: &Context<Self>) -> Vec<String> {
        let tr = &self.translation.reader;
        let Some(clip) = self.clip_reader.as_ref() else {
            return Vec::new();
        };
        let Some(display) = clip.display_markdown.as_deref() else {
            return Vec::new();
        };
        let range = match tr.visible_items {
            Some((start, end)) if end > start => start..end,
            _ => {
                let top = clip
                    .tv_state
                    .as_ref()
                    .map(|tv| tv.read(cx).list_state().logical_scroll_top().item_ix)
                    .unwrap_or(0);
                top..top.saturating_add(4)
            }
        };
        let mut ids = crate::ui::reader_pane::translation::visible_block_ids_for_item_range(
            &tr.blocks,
            display,
            &clip.indent_map,
            range.clone(),
        );
        if ids.is_empty() {
            ids = crate::ui::reader_pane::translation::visible_block_ids_for_item_range(
                &tr.blocks,
                display,
                &clip.indent_map,
                range.start..range.end.max(range.start.saturating_add(8)),
            );
        }
        ids
    }

    /// 滚动事件上报当前展示列表 item 区间，供视口优先映射到原文块。
    pub(crate) fn translation_note_visible_items(&mut self, range: std::ops::Range<usize>) {
        if self.translation.reader.clip_id.is_some() && range.end > range.start {
            self.translation.reader.visible_items = Some((range.start, range.end));
        }
    }

    /// 单段失败原地重试：只请求被点击的这一个块，保留其它失败块及其「翻译失败 · 重试」。
    pub(crate) fn translation_retry_block(&mut self, block_id: String, cx: &mut Context<Self>) {
        let Some(item) = self.clip_reader.as_ref().and_then(|c| c.item.clone()) else {
            return;
        };
        if item.kind != ItemKind::Article
            || self.clip_reader.as_ref().and_then(|c| c.markdown.clone()).is_none()
        {
            return;
        }
        let Some(blocks) = crate::app::translation_helpers::retry_request_blocks(
            &self.translation.reader.blocks,
            &block_id,
        ) else {
            return;
        };
        if self.translation.reader.clip_id.is_none()
            || self.translation.reader.status.is_busy()
            || self.translation.reader.retry_block_id.is_some()
        {
            return;
        }
        let mut settings = self.settings.translation.clone();
        settings.normalize();
        if !self.translation.secrets.is_configured(&settings) {
            self.show_notice(
                crate::i18n::t("请先在「设置 › 翻译与 AI」中配置该引擎的 API Key").into(),
            );
            self.translation_open_settings(cx);
            return;
        }
        let target = settings.target_lang_code();
        let engine_key = settings.engine_key();
        let cancel = {
            let tr = &mut self.translation.reader;
            if !tr.begin_block_retry(&block_id) {
                return;
            }
            tr.target_lang = target;
            tr.engine_key = engine_key;
            tr.menu_open = false;
            tr.pending_auto_start = false;
            tr.begin_cancel_token()
        };
        let Some(key) = self.translation_key_for_reader() else {
            return;
        };
        let request_id = self.translation.reader.request_id;
        let request = TranslationRunRequest {
            key,
            blocks,
            title: None,
            visible_block_ids: vec![block_id.clone()],
            batch_size: 1,
            concurrency: 1,
            force_refresh: true,
            settings,
            secrets: self.translation.secrets.clone(),
            cancel,
            retry_block_id: Some(block_id),
        };
        self.bg.send(Job::TranslationRun {
            request_id,
            request,
        });
        self.translation_rebuild_display(cx);
        cx.notify();
    }

    /// 用当前译文状态重建阅读器展示（原文/双语/仅译文 0 延迟切换）。
    pub(crate) fn translation_rebuild_display(&mut self, cx: &mut Context<Self>) {
        let Some((display, indent_map, toc, tv)) = (|| {
            let clip = self.clip_reader.as_ref()?;
            let md = clip.markdown.clone()?;
            let tr = &self.translation.reader;
            let (display, map, toc) = if tr.clip_id.as_deref() == Some(clip.id.as_str()) {
                let input = crate::ui::reader_pane::translation_blocks::TranslationDisplayInput {
                    blocks: &tr.blocks,
                    translations: &tr.translations,
                    failed: &tr.failed,
                    mode: tr.mode,
                };
                Self::build_reader_display_translated(
                    clip.item.as_ref(),
                    &md,
                    self.settings.reader_indent,
                    &input,
                )
            } else {
                Self::build_reader_display(clip.item.as_ref(), &md, self.settings.reader_indent)
            };
            Some((display, map, toc, clip.tv_state.clone()))
        })() else {
            return;
        };
        // 重建前把旧展示滚动位置换算成原文稳定字节锚；同文章连续重建沿用首个锚点，
        // 避免异步解析尚未提交时重复换算错位。
        let clip_id = self.clip_reader.as_ref().map(|c| c.id.clone());
        let anchor_input = clip_id.as_ref().and_then(|clip_id| {
            use super::translation_helpers::{
                ScrollAnchor, SourceByteAnchor, display_fingerprint,
                source_anchor_from_display_scroll,
            };
            let clip = self.clip_reader.as_ref()?;
            if let Some(existing) = self
                .translation
                .reader
                .pending_scroll
                .as_ref()
                .filter(|p| {
                    &p.clip_id == clip_id
                        && clip
                            .display_markdown
                            .as_deref()
                            .is_some_and(|d| display_fingerprint(d) == p.expected_display_hash)
                })
            {
                return Some((
                    SourceByteAnchor {
                        offset: existing.source_offset,
                        prefer_collapsed_match: existing.prefer_collapsed_match,
                    },
                    existing.offset_in_item,
                ));
            }
            if self.translation.reader.clip_id.as_deref() != Some(clip.id.as_str()) {
                return None;
            }
            let old_display = clip.display_markdown.as_deref()?;
            let tv = clip.tv_state.as_ref()?;
            let list = tv.read(cx).list_state();
            let top = list.logical_scroll_top();
            let height = list
                .bounds_for_item(top.item_ix)
                .map(|bounds| bounds.size.height.as_f32());
            let scroll = ScrollAnchor {
                item_ix: top.item_ix,
                offset_in_item: top.offset_in_item.as_f32(),
            };
            source_anchor_from_display_scroll(old_display, &clip.indent_map, scroll, height)
                .map(|source| (source, scroll.offset_in_item))
        });
        let pending_scroll = clip_id.as_ref().and_then(|clip_id| {
            let (source, offset_in_item) = anchor_input?;
            let target = super::translation_helpers::resolve_display_scroll_target(
                &display,
                &indent_map,
                source,
                offset_in_item,
            )?;
            Some(crate::state::translation::PendingTranslationScroll {
                clip_id: clip_id.clone(),
                source_offset: source.offset,
                prefer_collapsed_match: source.prefer_collapsed_match,
                item_ix: target.item_ix,
                offset_in_item: target.offset_in_item,
                expected_display_hash: super::translation_helpers::display_fingerprint(&display),
                expected_block_count: target.block_count,
            })
        });
        if let Some(tv) = tv {
            if let Some(clip) = &mut self.clip_reader {
                clip.display_markdown = Some(display.clone());
                clip.indent_map = indent_map;
                clip.toc = toc;
                if let Some(cur) = clip.toc_current
                    && cur >= clip.toc.len()
                {
                    clip.toc_current = None;
                }
                clip.hl_sync_pending = true;
            }
            self.translation.reader.pending_scroll = pending_scroll;
            tv.update(cx, |state, cx| state.set_text(&display, cx));
            self.sync_clip_highlights(cx);
            cx.notify();
        } else {
            self.translation.reader.pending_scroll = None;
            self.rebuild_clip_text_view(cx);
        }
    }

    /// 正文渲染前消费译文重建滚动锚：等新展示文本提交后再恢复同一原文块位置。
    pub(crate) fn consume_pending_translation_scroll(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = self.translation.reader.pending_scroll.clone() else {
            return;
        };
        let state = self.clip_reader.as_ref().map(|clip| {
            (
                clip.id.clone(),
                clip.display_markdown.clone(),
                clip.tv_state.clone(),
            )
        });
        let Some((clip_id, display, tv)) = state else {
            self.translation.reader.pending_scroll = None;
            return;
        };
        if clip_id != pending.clip_id
            || display.as_deref().is_none_or(|d| {
                super::translation_helpers::display_fingerprint(d) != pending.expected_display_hash
            })
        {
            self.translation.reader.pending_scroll = None;
            return;
        }
        let (Some(display), Some(tv)) = (display, tv) else {
            self.translation.reader.pending_scroll = None;
            return;
        };
        let rendered_matches = tv.read(cx).rendered_text().source() == display;
        if !rendered_matches {
            return;
        }
        let count = pending.expected_block_count;
        if count == 0 {
            self.translation.reader.pending_scroll = None;
            return;
        }
        let item_ix = pending.item_ix.min(count - 1);
        let offset = if pending.offset_in_item.is_finite() {
            gpui_kit::px(pending.offset_in_item.max(0.0))
        } else {
            gpui_kit::px(0.)
        };
        let list = tv.read(cx).list_state().clone();
        if list.item_count() != count {
            list.reset(count);
        }
        list.scroll_to(gpui_kit::ListOffset {
            item_ix,
            offset_in_item: offset,
        });
        // 新块高度未测时让列表按真实高度夹取块内偏移，避免长段偏移越过短译文块。
        list.remeasure_items(0..count);
        self.translation.reader.pending_scroll = None;
    }

    /// 请求刷新剪藏列表译题（带缓存标记避免重复；按当前目标语言与引擎取）。
    pub(crate) fn translation_request_titles(&mut self, _cx: &mut Context<Self>) {
        let lang = self.settings.translation.target_lang_code();
        let engine_key = self.settings.translation.engine_key();
        if self.translation.titles_pending
            && self.translation.titles_lang == lang
            && self.translation.titles_engine_key == engine_key
        {
            return;
        }
        self.translation.titles_pending = true;
        self.translation.titles_lang = lang.clone();
        self.translation.titles_engine_key = engine_key.clone();
        self.translation.titles_request_id =
            self.translation.titles_request_id.wrapping_add(1);
        self.bg.send(Job::TranslationTitles {
            request_id: self.translation.titles_request_id,
            target_lang: lang,
            engine_key,
        });
    }

    /// 请求本地译文缓存占用。
    pub(crate) fn translation_request_cache_info(&mut self) {
        self.translation.cache_pending = true;
        self.translation.cache_request_id = self.translation.cache_request_id.wrapping_add(1);
        self.bg.send(Job::TranslationCacheInfo {
            request_id: self.translation.cache_request_id,
        });
    }

    /// 清理译文缓存（仅独立译文表；由界面二次确认后调用）。
    /// 同时取消在飞任务、作废旧回包并清空当前阅读器内存译文，避免回写或残留旧译文。
    pub(crate) fn translation_clear_cache(&mut self, cx: &mut Context<Self>) {
        self.translation.cache_confirm = false;
        crate::app::translation_helpers::clear_reader_translation(&mut self.translation.reader);
        self.translation.titles.clear();
        self.collection.layout_sig = (255, 0, 0, 0, false);
        self.translation.cache_request_id = self.translation.cache_request_id.wrapping_add(1);
        self.bg.send(Job::TranslationCacheClear {
            request_id: self.translation.cache_request_id,
        });
        self.translation_rebuild_display(cx);
        cx.notify();
    }

    /// 测试当前引擎连接。
    pub(crate) fn translation_test_connection(&mut self) {
        let mut settings = self.settings.translation.clone();
        settings.normalize();
        self.translation.test.pending = true;
        self.translation.test.result = None;
        self.translation.test.request_id = self.translation.test.request_id.wrapping_add(1);
        self.bg.send(Job::TranslationTest {
            request_id: self.translation.test.request_id,
            settings,
            secrets: self.translation.secrets.clone(),
        });
    }

    /// 保存凭据到独立受限权限文件（绝不写入 settings.json / 日志）。
    pub(crate) fn save_translation_secrets(&mut self) {
        #[cfg(not(target_family = "wasm"))]
        fullfold_core::translate::credentials::save_for_edition(
            crate::edition::current(),
            &self.translation.secrets,
        );
        crate::crash_scrub::set_translation_secrets(self.translation.secrets.all_values());
    }

    /// 修改翻译设置并持久化（设置页统一入口）。
    /// 引擎/预设/目标语言变化只重载本地缓存并刷新译题，绝不自动发起网络请求。
    pub(crate) fn update_translation_settings(
        &mut self,
        update: impl FnOnce(&mut TranslationSettings),
        cx: &mut Context<Self>,
    ) {
        let before_engine = self.settings.translation.engine_key();
        let before_lang = self.settings.translation.target_lang_code();
        update(&mut self.settings.translation);
        self.settings.translation.normalize();
        self.save_preferences();
        let after_engine = self.settings.translation.engine_key();
        let after_lang = self.settings.translation.target_lang_code();
        if before_lang != after_lang || before_engine != after_engine {
            self.translation.titles.clear();
            self.collection.layout_sig = (255, 0, 0, 0, false);
            self.translation_request_titles(cx);
            if self.translation.reader.clip_id.is_some() {
                self.translation_reload_reader_cache(cx);
                return;
            }
        }
        cx.notify();
    }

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
