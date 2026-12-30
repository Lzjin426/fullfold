//! 翻译与 AI 的界面运行态（不持久化；密钥由独立凭据文件管理）。

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use fullfold_core::translate::{
    content_hash, extract_blocks, AiPreset, ArticleBlock, SelectionTranslation, TranslationMode,
    TranslationSecrets, TranslationSettings, TITLE_BLOCK_ID,
};
use gpui_kit::component::input::InputState;

use crate::motion::Tween;

/// 当前文章的翻译状态。
#[derive(Clone, Debug, PartialEq)]
pub enum TranslationStatus {
    /// 尚未翻译或未触发。
    Idle,
    /// 正在读取本地缓存。
    LoadingCache,
    /// 正在翻译：已完成批次数 / 总批次数（0/0 表示估算中）。
    Translating { done: usize, total: usize },
    /// 全部段落已翻译（可能来自缓存）。
    Ready,
    /// 整体失败（网络/配置错误）。
    Failed(String),
}

impl TranslationStatus {
    /// 是否正在请求中。
    pub fn is_busy(&self) -> bool {
        matches!(self, TranslationStatus::LoadingCache | TranslationStatus::Translating { .. })
    }
}

/// 译文展示重建后的滚动恢复目标：等新展示文本提交到 TextView 后由正文渲染消费一次。
#[derive(Clone, Debug, PartialEq)]
pub struct PendingTranslationScroll {
    /// 归属文章 ID；切文章后不沿用旧锚点。
    pub clip_id: String,
    /// 原文稳定字节锚（连续重建时沿用同一锚点）。
    pub source_offset: usize,
    /// 旧锚是否来自译文/领首辅助块。
    pub prefer_collapsed_match: bool,
    /// 新展示 Markdown 顶层块下标与块内像素偏移。
    pub item_ix: usize,
    pub offset_in_item: f32,
    /// 目标展示串指纹与顶层块数。
    pub expected_display_hash: u64,
    pub expected_block_count: usize,
}

/// 当前打开文章的翻译数据与模式。
#[derive(Clone, Debug)]
pub struct ReaderTranslationState {
    /// 当前文章 ID。
    pub clip_id: Option<String>,
    /// 原文内容哈希（缓存键）。
    pub content_hash: String,
    /// 原文块（来自 Markdown 原文，字节范围不改原文）。
    pub blocks: Vec<ArticleBlock>,
    /// 已缓存/已翻译的块译文（含标题 `__title__`）。
    pub translations: HashMap<String, String>,
    /// 失败单元 ID -> 错误提示（标题为 `__title__`）。
    pub failed: HashMap<String, String>,
    /// 标题翻译失败错误（独立入口可重试）。
    pub title_failed: Option<String>,
    /// 当前正在原地重试的单单元 ID（`Some` 时仅该单元重试，不清其它失败提示）。
    pub retry_block_id: Option<String>,
    /// 当前显示模式。
    pub mode: TranslationMode,
    /// 翻译状态。
    pub status: TranslationStatus,
    /// 翻译菜单是否展开。
    pub menu_open: bool,
    /// 最近一次菜单关闭时刻（吸收按钮外点先关后开的同一次点击）。
    pub menu_closed_at: Option<web_time::Instant>,
    /// 最近一次请求号（丢弃迟到回包）。
    pub request_id: u64,
    /// 是否正在「重新翻译」。
    pub retranslating: bool,
    /// 最近一次翻译命中的缓存键信息。
    pub engine_key: String,
    pub target_lang: String,
    /// 总批次数（进度显示）。
    pub total_batches: usize,
    pub done_batches: usize,
    /// 是否已有任一译文（用于顶栏胶囊/元信息标注）。
    pub has_any: bool,
    /// 缓存读取完成后是否自动开始翻译（仅自动翻译开关或显式点译）。
    pub pending_auto_start: bool,
    /// 当前在飞翻译任务的取消令牌（切文章/切库/清缓存/重新翻译时置位）。
    pub cancel: Option<Arc<AtomicBool>>,
    /// 当前视口覆盖的展示列表 item 区间（由滚动事件更新）。
    pub visible_items: Option<(usize, usize)>,
    /// 译文重建待恢复的滚动锚（新展示提交后消费一次）。
    pub pending_scroll: Option<PendingTranslationScroll>,
    /// 批量译文到达后是否已排定合并重建（120ms 节流窗口）。
    pub rebuild_scheduled: bool,
    /// 节流定时器代次：立即重建/切模式时递增使旧定时器失效。
    pub rebuild_token: u64,
    /// 可观测计数：译文批次到达次数。
    pub batch_events: u64,
    /// 可观测计数：实际触发展示重建次数。
    pub rebuild_count: u64,
    /// 可观测计数：展示 Markdown 全量解析（目录+顶层块）次数。
    pub display_parse_count: u64,
    /// 可观测计数：全量 `remeasure_items(0..count)` 次数。
    pub full_remeasure_count: u64,
    /// 当前展示串的顶层块区间缓存（同一指纹不重复解析）。
    pub display_spans_cache: Option<(u64, Vec<std::ops::Range<usize>>)>,
}

impl Default for ReaderTranslationState {
    fn default() -> Self {
        Self {
            clip_id: None,
            content_hash: String::new(),
            blocks: Vec::new(),
            translations: HashMap::new(),
            failed: HashMap::new(),
            title_failed: None,
            retry_block_id: None,
            mode: TranslationMode::Original,
            status: TranslationStatus::Idle,
            menu_open: false,
            menu_closed_at: None,
            request_id: 0,
            retranslating: false,
            engine_key: String::new(),
            target_lang: String::from("zh-CN"),
            total_batches: 0,
            done_batches: 0,
            has_any: false,
            pending_auto_start: false,
            cancel: None,
            visible_items: None,
            pending_scroll: None,
            rebuild_scheduled: false,
            rebuild_token: 0,
            batch_events: 0,
            rebuild_count: 0,
            display_parse_count: 0,
            full_remeasure_count: 0,
            display_spans_cache: None,
        }
    }
}

impl ReaderTranslationState {
    /// 切入新文章时重置；显示模式按设置默认值，未翻译前仍渲染原文。
    /// 取消当前在飞翻译并清空令牌（切文章/切库/清缓存时调用）。
    pub fn cancel_in_flight(&mut self) {
        if let Some(token) = self.cancel.take() {
            token.store(true, Ordering::SeqCst);
        }
    }

    /// 为新的翻译请求创建取消令牌（旧令牌立即置位失效）。
    pub fn begin_cancel_token(&mut self) -> Arc<AtomicBool> {
        self.cancel_in_flight();
        let token = Arc::new(AtomicBool::new(false));
        self.cancel = Some(token.clone());
        token
    }

    pub fn reset_for_clip(
        &mut self,
        clip_id: &str,
        markdown: &str,
        settings: &TranslationSettings,
    ) {
        self.cancel_in_flight();
        self.clip_id = Some(clip_id.to_string());
        self.content_hash = content_hash(markdown);
        self.blocks = extract_blocks(markdown);
        self.translations.clear();
        self.failed.clear();
        self.title_failed = None;
        self.retry_block_id = None;
        self.rebuild_scheduled = false;
        self.rebuild_token = self.rebuild_token.wrapping_add(1);
        self.display_spans_cache = None;
        self.mode = if settings.default_mode == "translation" {
            TranslationMode::TranslationOnly
        } else {
            TranslationMode::Bilingual
        };
        self.status = TranslationStatus::Idle;
        self.menu_open = false;
        self.menu_closed_at = None;
        self.request_id = self.request_id.wrapping_add(1);
        self.retranslating = false;
        self.engine_key = settings.engine_key();
        self.target_lang = settings.target_lang_code();
        self.total_batches = 0;
        self.done_batches = 0;
        self.has_any = false;
        self.pending_auto_start = false;
        self.visible_items = None;
        self.pending_scroll = None;
    }

    /// 标题译文。
    pub fn title_translation(&self) -> Option<&str> {
        self.translations
            .get(TITLE_BLOCK_ID)
            .map(String::as_str)
            .filter(|s| !s.trim().is_empty())
    }

    /// 某块的译文。
    pub fn block_translation(&self, block_id: &str) -> Option<&str> {
        self.translations
            .get(block_id)
            .map(String::as_str)
            .filter(|s| !s.trim().is_empty())
    }

    /// 是否至少有一段译文可显示。
    pub fn has_translations(&self) -> bool {
        self.has_any
            || self
                .blocks
                .iter()
                .flat_map(|b| b.units.iter())
                .any(|u| u.translatable && self.translations.contains_key(&u.id))
            || self
                .blocks
                .iter()
                .any(|b| b.translatable && self.translations.contains_key(&b.id))
    }

    /// 全部可译翻译单元数量（进度与完成判定）。
    pub fn translatable_unit_count(&self) -> usize {
        self.blocks
            .iter()
            .flat_map(|b| b.units.iter())
            .filter(|u| u.translatable)
            .count()
    }

    /// 应用一批新到达的译文（块/单元或标题）。
    pub fn apply_batch(&mut self, block_ids: &[String], translations: &[String]) {
        for (id, text) in block_ids.iter().zip(translations.iter()) {
            if id == TITLE_BLOCK_ID {
                if !text.trim().is_empty() {
                    self.translations.insert(id.clone(), text.clone());
                    self.title_failed = None;
                    self.has_any = true;
                }
            } else if !text.trim().is_empty() {
                self.translations.insert(id.clone(), text.clone());
                self.failed.remove(id);
                self.has_any = true;
            }
        }
        self.done_batches = self.done_batches.saturating_add(1);
    }

    /// 单块失败原地重试开始：只移除目标块的失败标记并登记重试态，其它失败块保持不动。
    /// 正在重试其它块或目标块不可译时返回 `false`。
    pub fn begin_block_retry(&mut self, block_id: &str) -> bool {
        let translatable = block_id == TITLE_BLOCK_ID
            || self.blocks.iter().any(|b| {
                (b.id == block_id && b.translatable)
                    || b.units
                        .iter()
                        .any(|u| u.id == block_id && u.translatable)
            });
        if !translatable || self.retry_block_id.is_some() {
            return false;
        }
        self.failed.remove(block_id);
        if block_id == TITLE_BLOCK_ID {
            self.title_failed = None;
        }
        self.retry_block_id = Some(block_id.to_string());
        self.request_id = self.request_id.wrapping_add(1);
        self.retranslating = false;
        self.done_batches = 0;
        self.total_batches = 1;
        self.status = TranslationStatus::Translating { done: 0, total: 1 };
        true
    }

    /// 单块重试收尾：仅合并目标块的失败结果，其它失败块及其重试提示原样保留。
    pub fn finish_block_retry(
        &mut self,
        block_id: &str,
        failed_batches: &[(Vec<String>, String)],
        error: Option<&str>,
    ) {
        if self.retry_block_id.as_deref() == Some(block_id) {
            self.retry_block_id = None;
        }
        let mut failure: Option<String> = None;
        if let Some(err) = error {
            failure = Some(err.to_string());
        } else {
            for (ids, err) in failed_batches {
                if ids.iter().any(|id| id == block_id) {
                    failure = Some(err.clone());
                }
            }
        }
        if let Some(err) = failure {
            if block_id == TITLE_BLOCK_ID {
                self.title_failed = Some(err);
            } else {
                self.failed.insert(block_id.to_string(), err);
            }
        }
        if self.translations.contains_key(block_id) {
            self.failed.remove(block_id);
            if block_id == TITLE_BLOCK_ID {
                self.title_failed = None;
            }
        }
        self.total_batches = self.total_batches.max(1);
        self.done_batches = 1.min(self.total_batches);
        self.status = if self.has_translations() {
            TranslationStatus::Ready
        } else if let Some(err) = self.failed.values().next() {
            TranslationStatus::Failed(err.clone())
        } else {
            TranslationStatus::Ready
        };
    }

    /// 记录一批失败块。
    pub fn apply_batch_error(&mut self, block_ids: &[String], error: &str) {
        for id in block_ids {
            if id == TITLE_BLOCK_ID {
                self.title_failed = Some(error.to_string());
            } else {
                self.failed.insert(id.clone(), error.to_string());
            }
        }
        self.done_batches = self.done_batches.saturating_add(1);
    }

    /// 是否全部可翻译单元都有译文（失败项除外）。
    pub fn all_done(&self) -> bool {
        let units_done = self
            .blocks
            .iter()
            .flat_map(|b| b.units.iter())
            .filter(|u| u.translatable)
            .all(|u| self.translations.contains_key(&u.id));
        let legacy_done = self
            .blocks
            .iter()
            .filter(|b| b.translatable && b.units.is_empty())
            .all(|b| self.translations.contains_key(&b.id));
        units_done && legacy_done
    }
}

/// 划词轻译浮层状态。
#[derive(Clone)]
pub struct SelectionTranslationUi {
    /// 是否展开/请求中。
    pub open: bool,
    /// 被翻译的原文片段。
    pub quote: String,
    /// 周围语境。
    pub context: String,
    /// 是否正在请求。
    pub loading: bool,
    /// 成功结果。
    pub result: Option<SelectionTranslation>,
    /// 失败提示。
    pub error: Option<String>,
    /// 请求号。
    pub request_id: u64,
    /// 关联的已有高亮 ID（从已有标注浮条发起时）。
    pub highlight_id: Option<String>,
    /// 对应待创建选区的源偏移（用于「存为批注」）。
    pub selection_start: usize,
    pub selection_end: usize,
    /// 展开/收起动画进度（0..=1；220ms 进 / 160ms 出）。
    pub anim: Tween,
}

impl Default for SelectionTranslationUi {
    fn default() -> Self {
        Self {
            open: false,
            quote: String::new(),
            context: String::new(),
            loading: false,
            result: None,
            error: None,
            request_id: 0,
            highlight_id: None,
            selection_start: 0,
            selection_end: 0,
            anim: Tween::new(0.0),
        }
    }
}

/// 测试连接状态。
#[derive(Clone, Debug, Default)]
pub struct TranslationTestUi {
    pub pending: bool,
    pub result: Option<Result<String, String>>,
    pub request_id: u64,
}

/// 翻译与 AI 的总界面状态。
pub struct TranslationState {
    /// 当前文章翻译。
    pub reader: ReaderTranslationState,
    /// 剪藏列表已缓存译题（clip_id -> 译题）。
    pub titles: HashMap<String, String>,
    pub titles_lang: String,
    pub titles_engine_key: String,
    pub titles_pending: bool,
    pub titles_request_id: u64,
    /// 划词轻译。
    pub sel: SelectionTranslationUi,
    /// 密钥（仅内存；独立受限权限文件落盘）。
    pub secrets: TranslationSecrets,
    /// 本地译文缓存占用（字节）。
    pub cache_usage: Option<u64>,
    pub cache_pending: bool,
    pub cache_request_id: u64,
    /// 「清理译文缓存」二次确认是否展开。
    pub cache_confirm: bool,
    /// 跨窗翻译同步：本窗因同伴广播而重载缓存时置真，避免回环再广播。
    pub sync_echo: bool,
    /// 测试连接状态。
    pub test: TranslationTestUi,
    /// 设置页：目标语言下拉是否展开。
    pub lang_dropdown_open: bool,
    /// 设置页：AI 预设下拉是否展开。
    pub preset_dropdown_open: bool,
    /// 设置页：免费通道下拉是否展开。
    pub transient_channel_open: bool,
    /// 设置页：DeepL Key 是否明文显示。
    pub deepl_key_visible: bool,
    /// 设置页：AI Key 是否明文显示。
    pub ai_key_visible: bool,
    /// 设置页输入框实体（懒创建）。
    pub deepl_key_input: Option<gpui_kit::Entity<InputState>>,
    pub ai_key_input: Option<gpui_kit::Entity<InputState>>,
    pub ai_base_input: Option<gpui_kit::Entity<InputState>>,
    pub ai_model_input: Option<gpui_kit::Entity<InputState>>,
}

impl Default for TranslationState {
    fn default() -> Self {
        Self {
            reader: ReaderTranslationState::default(),
            titles: HashMap::new(),
            titles_lang: String::new(),
            titles_engine_key: String::new(),
            titles_pending: false,
            titles_request_id: 0,
            sel: SelectionTranslationUi::default(),
            secrets: TranslationSecrets::default(),
            cache_usage: None,
            cache_pending: false,
            cache_request_id: 0,
            cache_confirm: false,
            sync_echo: false,
            test: TranslationTestUi::default(),
            lang_dropdown_open: false,
            preset_dropdown_open: false,
            transient_channel_open: false,
            deepl_key_visible: false,
            ai_key_visible: false,
            deepl_key_input: None,
            ai_key_input: None,
            ai_base_input: None,
            ai_model_input: None,
        }
    }
}

impl TranslationState {
    /// 启动时构造：按运行身份加载独立凭据文件（网页演示版恒为空）。
    pub fn new() -> Self {
        let mut state = Self::default();
        #[cfg(not(target_family = "wasm"))]
        {
            state.secrets =
                fullfold_core::translate::credentials::load_for_edition(crate::edition::current());
            crate::crash_scrub::set_translation_secrets(state.secrets.all_values());
        }
        state
    }

    /// 切库/重开图库：清空文章、译题、划词与测试态（密钥保留）。
    pub fn reset_for_library(&mut self) {
        self.reader.cancel_in_flight();
        let request_id = self.reader.request_id;
        self.reader = ReaderTranslationState::default();
        self.reader.request_id = request_id.wrapping_add(1);
        self.titles.clear();
        self.titles_lang.clear();
        self.titles_engine_key.clear();
        self.titles_pending = false;
        self.sel = SelectionTranslationUi::default();
        self.cache_usage = None;
        self.cache_pending = false;
        self.cache_confirm = false;
        self.test = TranslationTestUi::default();
        self.lang_dropdown_open = false;
        self.preset_dropdown_open = false;
        self.transient_channel_open = false;
        self.cache_confirm = false;
    }

    /// 当前引擎是否已具备调用条件（免费档恒为真；Ollama 无需 Key）。
    pub fn engine_configured(&self, settings: &TranslationSettings) -> bool {
        self.secrets.is_configured(settings)
    }

    /// 预设默认填充：切换 AI 预设时自动填入默认 Base URL 与极速非思考模型。
    pub fn apply_preset_defaults(settings: &mut TranslationSettings, preset: AiPreset) {
        settings.ai_preset = preset.as_str().to_string();
        settings.ai_base_url = preset.default_base_url().to_string();
        settings.ai_model = preset.default_model().to_string();
        settings.normalize();
    }

    /// 失败块 ID 集合（供界面判断重试提示）。
    pub fn failed_ids(&self) -> HashSet<&str> {
        self.reader.failed.keys().map(String::as_str).collect()
    }
}

/// 字节数展示（缓存占用）。
pub fn format_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}
