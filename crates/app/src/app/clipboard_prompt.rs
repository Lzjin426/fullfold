//! 剪贴板图片识别提示：仅在窗口切回前台时检测一次剪贴板图片，右上角非阻塞询问是否加入收件箱。
//!
//! 不轮询、不联网、不提前落盘；原始字节仅在用户点击确认后走既有后台导入管线。

#[cfg(not(target_family = "wasm"))]
use crate::clipboard_image::{ClipboardImageInput, PreparedClipboardImage};
use crate::state::clipboard_prompt::{CLIPBOARD_PROMPT_TTL, ClipboardPromptPhase};
#[cfg(not(target_family = "wasm"))]
use crate::state::clipboard_prompt::{ClipboardPrompt, PreparingClipboardPrompt};
use crate::*;

impl AppView {
    /// 前台激活事件入口：由主窗口激活观察者调用（不做后台轮询）。
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn handle_clipboard_prompt_activation(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let now = Instant::now();
        if !window.is_window_active() {
            let had_prompt = self.clipboard_prompt.prompt.is_some()
                || self.clipboard_prompt.preparing.is_some();
            self.clipboard_prompt.on_window_inactive(now);
            if had_prompt {
                cx.notify();
            }
            return;
        }
        self.clipboard_prompt.on_window_active(now);
        self.detect_clipboard_image_on_activation(cx);
        cx.notify();
    }

    /// 通用设置：剪贴板图片识别提示总开关（默认开启并持久化）。
    pub(crate) fn set_clipboard_image_prompt(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.settings.clipboard_image_prompt == on {
            return;
        }
        self.settings.clipboard_image_prompt = on;
        self.save_preferences();
        if !on {
            self.clipboard_prompt.cancel_preparing();
            self.clipboard_prompt.generation = self.clipboard_prompt.generation.wrapping_add(1);
            let importing = self
                .clipboard_prompt
                .prompt
                .as_ref()
                .is_some_and(|prompt| matches!(prompt.phase, ClipboardPromptPhase::Importing));
            if !importing {
                self.clipboard_prompt.prompt = None;
                self.clipboard_prompt.clear_memory();
                self.clipboard_prompt.skipped_source_id = None;
            }
        }
        self.show_notice(
            crate::i18n::t(if on {
                "已开启剪贴板图片提示"
            } else {
                "已关闭剪贴板图片提示"
            })
            .into(),
        );
        cx.notify();
    }

    /// 浮条悬停：暂停/恢复自动收起计时。
    pub(crate) fn clipboard_prompt_hover(&mut self, hovered: bool, now: Instant) {
        self.clipboard_prompt.hover(hovered, now);
    }

    /// 忽略当前提示：记住该图片指纹，同一张图再次切回前台不再询问。
    pub(crate) fn ignore_clipboard_prompt(&mut self, cx: &mut Context<Self>) {
        let Some(prompt) = self.clipboard_prompt.prompt.as_ref() else {
            return;
        };
        if matches!(prompt.phase, ClipboardPromptPhase::Importing) {
            return;
        }
        let prompt = self.clipboard_prompt.prompt.take().expect("prompt checked");
        self.clipboard_prompt
            .remember(prompt.fingerprint, prompt.source_id);
        self.clipboard_prompt.cancel_preparing();
        cx.notify();
    }

    /// 点击「加入收件箱」/「重试」：把已持有的原图字节交给既有后台导入管线。
    pub(crate) fn start_clipboard_prompt_import(&mut self, cx: &mut Context<Self>) {
        let Some(prompt) = self.clipboard_prompt.prompt.as_ref() else {
            return;
        };
        if matches!(prompt.phase, ClipboardPromptPhase::Importing) {
            return;
        }
        if self.lib.is_none() {
            self.show_notice(crate::i18n::t("先打开一个图库").into());
            cx.notify();
            return;
        }
        if self.interaction.import.is_some() {
            self.show_notice(crate::i18n::t("正在导入其他素材，请稍后再试").into());
            cx.notify();
            return;
        }
        let bytes = prompt.bytes.clone();
        let ext = prompt.ext;
        let stamp = Local::now().format("%Y%m%d-%H%M%S");
        let filename = crate::i18n::tf(
            "剪贴板_{stamp}{suffix}.{ext}",
            &[
                ("stamp", format!("{}", stamp)),
                ("suffix", String::new()),
                ("ext", ext.to_string()),
            ],
        );
        if let Some(prompt) = &mut self.clipboard_prompt.prompt {
            prompt.phase = ClipboardPromptPhase::Importing;
            prompt.expires_at = None;
            prompt.remaining = Duration::ZERO;
        }
        self.clipboard_prompt.import_in_flight = true;
        self.start_import_into(vec![ImportSource::Bytes { bytes, filename }], None);
        cx.notify();
    }

    /// 剪贴板提示发起的导入完成回调：成功进入图库收件箱，重复给出清晰说明，失败保留重试。
    pub(crate) fn finish_clipboard_prompt_import(
        &mut self,
        result: std::result::Result<crate::api::ImportReport, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clipboard_prompt.import_in_flight = false;
        let cancelled = self
            .interaction
            .import
            .as_ref()
            .map(|import| import.cancelling)
            .unwrap_or(false);
        self.interaction.import = None;
        self.interaction.import_hint = None;
        self.notices.remove_card("import-progress");
        let meta = self
            .clipboard_prompt
            .prompt
            .as_ref()
            .map(|prompt| (prompt.fingerprint.clone(), prompt.source_id));
        match result {
            Ok(report) if report.imported > 0 => {
                crate::telemetry::increment("image_save");
                if let Some((fingerprint, source_id)) = meta {
                    self.clipboard_prompt.remember(fingerprint, source_id);
                }
                self.clipboard_prompt.cancel_preparing();
                self.clipboard_prompt.prompt = None;
                self.refresh_stats();
                cloud_note_local_change!(self, cx);
                self.enter_gallery_inbox(window, cx);
                self.show_notice(crate::i18n::t("已加入收件箱").into());
                cx.notify();
            }
            Ok(report) if report.duplicates > 0 && report.failed.is_empty() => {
                if let Some((fingerprint, source_id)) = meta {
                    self.clipboard_prompt.remember(fingerprint, source_id);
                }
                self.clipboard_prompt.prompt = None;
                self.show_notice(crate::i18n::t("这张图片已经在图库中，不会重复保存").into());
                cx.notify();
            }
            Ok(report) if !report.failed.is_empty() => {
                let reason = crate::error_copy::humanize(&report.failed[0].1);
                self.set_clipboard_prompt_failed(reason);
                cx.notify();
            }
            Ok(_report) if cancelled => {
                let now = Instant::now();
                if let Some(prompt) = &mut self.clipboard_prompt.prompt {
                    prompt.phase = ClipboardPromptPhase::Ready;
                    prompt.remaining = CLIPBOARD_PROMPT_TTL;
                    prompt.expires_at = self
                        .clipboard_prompt
                        .active
                        .then(|| now + CLIPBOARD_PROMPT_TTL);
                }
                self.show_notice(crate::i18n::t("已取消导入").into());
                cx.notify();
            }
            Ok(_) => {
                let reason = crate::error_copy::humanize("");
                self.set_clipboard_prompt_failed(reason);
                cx.notify();
            }
            Err(error) => {
                let reason = crate::error_copy::humanize(&error);
                self.set_clipboard_prompt_failed(reason);
                cx.notify();
            }
        }
    }

    /// 换库时清空提示、候选与记忆（旧库在途回包不再认领）。
    pub(crate) fn reset_clipboard_prompt_for_library(&mut self) {
        self.clipboard_prompt.reset_for_library();
    }

    fn set_clipboard_prompt_failed(&mut self, reason: String) {
        if let Some(prompt) = &mut self.clipboard_prompt.prompt {
            prompt.phase = ClipboardPromptPhase::Failed(reason);
            prompt.expires_at = None;
            prompt.remaining = Duration::ZERO;
        }
    }

    #[cfg(not(target_family = "wasm"))]
    fn detect_clipboard_image_on_activation(&mut self, cx: &mut Context<Self>) {
        if !self.clipboard_prompt_candidate_enabled() {
            return;
        }
        #[cfg(windows)]
        self.detect_clipboard_image_async(cx);
        #[cfg(not(windows))]
        {
            let candidate = Self::read_gpui_clipboard_image_candidate(cx);
            self.apply_clipboard_image_candidate(candidate, cx);
        }
    }

    #[cfg(not(target_family = "wasm"))]
    fn clipboard_prompt_candidate_enabled(&self) -> bool {
        self.settings.clipboard_image_prompt
            && self.lib.is_some()
            && !self.is_fake
            && self.showcase_scene.is_none()
    }

    /// Windows：OpenClipboard 重试、格式拷贝、文件 metadata 与 DIB 转换全部放到后台，
    /// 回 UI 线程后按激活态与 generation 校验，过期结果不得显示。
    #[cfg(all(not(target_family = "wasm"), windows))]
    fn detect_clipboard_image_async(&mut self, cx: &mut Context<Self>) {
        let generation = self.clipboard_prompt.begin_candidate_read();
        cx.spawn(async move |this, cx| {
            let candidate = cx
                .background_executor()
                .spawn(async move { crate::clipboard::read_clipboard_image_candidate() })
                .await;
            let _ = this.update(cx, |app, cx| {
                if !app.clipboard_prompt.finish_candidate_read(generation) {
                    return;
                }
                if app.apply_clipboard_image_candidate(candidate, cx) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// 把候选应用到 UI 状态；返回是否立即改变可见提示（调用方据此决定是否重绘）。
    /// Windows 异步回调拿到结果时若没有动画帧驱动，必须由返回值为 true 触发 `cx.notify()`。
    #[cfg(not(target_family = "wasm"))]
    fn apply_clipboard_image_candidate(
        &mut self,
        candidate: Option<(u64, ClipboardImageInput)>,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.clipboard_prompt.active || !self.clipboard_prompt_candidate_enabled() {
            return false;
        }
        let Some((source_id, input)) = candidate else {
            return self.clear_clipboard_prompt_for_non_image_clipboard();
        };
        if self.clipboard_prompt.is_source_suppressed(source_id) {
            return false;
        }
        let mut prompt_changed = false;
        if let Some(prompt) = &self.clipboard_prompt.prompt {
            if prompt.source_id != source_id {
                if matches!(prompt.phase, ClipboardPromptPhase::Importing) {
                    // 当前图片正在导入：不打断，完成后按真实结果处理。
                    return false;
                }
                self.clipboard_prompt.prompt = None;
                prompt_changed = true;
            }
        }
        self.clipboard_prompt.cancel_preparing();
        self.begin_clipboard_prompt_prepare(source_id, input, cx);
        prompt_changed
    }

    /// 非 Windows 的 GPUI 剪贴板候选读取（Explorer / Finder 的 ExternalPaths 或图片字节）。
    /// Windows 已有覆盖更全的平台读取器，不再回退到无大小上限的 GPUI 读取。
    #[cfg(all(not(target_family = "wasm"), not(windows)))]
    fn read_gpui_clipboard_image_candidate(cx: &Context<Self>)
    -> Option<(u64, ClipboardImageInput)> {
        let item = cx.read_from_clipboard()?;
        clipboard_image_file_candidate_from_item(&item)
            .or_else(|| clipboard_image_bytes_candidate_from_item(&item))
    }

    /// 剪贴板已不是图片：清掉旧提示；返回是否清掉了可见提示。
    #[cfg(not(target_family = "wasm"))]
    fn clear_clipboard_prompt_for_non_image_clipboard(&mut self) -> bool {
        let importing = self
            .clipboard_prompt
            .prompt
            .as_ref()
            .is_some_and(|prompt| matches!(prompt.phase, ClipboardPromptPhase::Importing));
        if importing {
            return false;
        }
        let changed = self.clipboard_prompt.prompt.is_some()
            || self.clipboard_prompt.preparing.is_some();
        self.clipboard_prompt.prompt = None;
        self.clipboard_prompt.cancel_preparing();
        self.clipboard_prompt.clear_memory();
        self.clipboard_prompt.skipped_source_id = None;
        changed
    }

    #[cfg(not(target_family = "wasm"))]
    fn begin_clipboard_prompt_prepare(
        &mut self,
        source_id: u64,
        input: ClipboardImageInput,
        cx: &mut Context<Self>,
    ) {
        self.clipboard_prompt.generation = self.clipboard_prompt.generation.wrapping_add(1);
        let generation = self.clipboard_prompt.generation;
        self.clipboard_prompt.preparing = Some(PreparingClipboardPrompt {
            generation,
            source_id,
        });
        cx.spawn(async move |this, cx| {
            let prepared = cx
                .background_executor()
                .spawn(async move { crate::clipboard_image::prepare_input(input) })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.clipboard_prompt.generation != generation {
                    return;
                }
                app.clipboard_prompt.preparing = None;
                match prepared {
                    Ok(prepared) => {
                        app.apply_prepared_clipboard_prompt(source_id, prepared, cx);
                    }
                    Err(_reason) => {
                        app.clipboard_prompt.skipped_source_id = Some(source_id);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    #[cfg(not(target_family = "wasm"))]
    fn apply_prepared_clipboard_prompt(
        &mut self,
        source_id: u64,
        prepared: PreparedClipboardImage,
        cx: &mut Context<Self>,
    ) {
        if !self.clipboard_prompt.active
            || !self.settings.clipboard_image_prompt
            || self.lib.is_none()
        {
            return;
        }
        if !self
            .clipboard_prompt
            .should_present_prepared(source_id, prepared.fingerprint.as_str())
        {
            return;
        }
        if self
            .clipboard_prompt
            .prompt
            .as_ref()
            .is_some_and(|prompt| matches!(prompt.phase, ClipboardPromptPhase::Importing))
        {
            return;
        }
        let preview = Arc::new(Image::from_bytes(ImageFormat::Png, prepared.preview_png));
        let prompt = ClipboardPrompt::new(
            source_id,
            prepared.bytes,
            prepared.fingerprint,
            prepared.width,
            prepared.height,
            prepared.byte_len,
            prepared.ext,
            preview,
            Instant::now(),
        );
        self.clipboard_prompt.prompt = Some(prompt);
        cx.notify();
    }

    /// 成功入库后直接切到图库「收件箱」，清空搜索/筛选并把列表滚回顶部让新素材立即可见。
    fn enter_gallery_inbox(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal.overlay.is_some() {
            self.dismiss_preview_immediately(cx);
        }
        self.navigation.search_text.clear();
        self.navigation.search_open = false;
        self.navigation.search_debounce_at = None;
        self.navigation.search_dirty_at = None;
        let search = self.navigation.search.clone();
        search.update(cx, |state, cx| state.set_value("", window, cx));
        self.navigation.conds.clear();
        let inbox_scroll_key = (
            AppSpace::Gallery,
            crate::state::navigation::nav_scroll_key(&NavSel::Inbox),
        );
        self.collection.scroll_memory.remove(&inbox_scroll_key);
        let changed = self.space != AppSpace::Gallery || self.navigation.nav != NavSel::Inbox;
        if self.space != AppSpace::Gallery {
            self.set_space(AppSpace::Gallery, window, cx);
        }
        if self.navigation.nav != NavSel::Inbox {
            self.set_nav(NavSel::Inbox, window, cx);
        }
        self.collection.scroll_memory.remove(&inbox_scroll_key);
        self.collection.pending_scroll_restore = Some(0.0);
        self.collection.reset_scroll_pending = true;
        if !changed {
            self.request_query(false);
        }
        cx.notify();
    }
}

/// GPUI 剪贴板条目里的图片文件候选（Explorer / Finder 复制图片文件）。
#[cfg(all(not(target_family = "wasm"), not(windows)))]
fn clipboard_image_file_candidate_from_item(
    item: &gpui_kit::ClipboardItem,
) -> Option<(u64, ClipboardImageInput)> {
    let mut paths: Vec<std::path::PathBuf> = Vec::new();
    for entry in item.entries() {
        if let ClipboardEntry::ExternalPaths(external) = entry {
            paths.extend(external.paths().iter().cloned());
        }
    }
    let path = crate::clipboard_image::pick_image_file(&paths)?;
    let source_id = crate::clipboard_image::source_id_file(&path);
    Some((source_id, ClipboardImageInput::File(path)))
}

/// GPUI 剪贴板条目里的图片字节候选（仅非 Windows 平台使用）。
#[cfg(all(not(target_family = "wasm"), not(windows)))]
fn clipboard_image_bytes_candidate_from_item(
    item: &gpui_kit::ClipboardItem,
) -> Option<(u64, ClipboardImageInput)> {
    let image = item.entries().iter().find_map(|entry| match entry {
        ClipboardEntry::Image(image) => Some(image),
        _ => None,
    })?;
    Some((image.id(), ClipboardImageInput::Bytes(image.bytes().to_vec())))
}
