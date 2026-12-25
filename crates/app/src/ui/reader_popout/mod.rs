//! 剪藏独立阅读窗（置顶 + 多窗对照 + 高亮批注与翻译实时同步）。
//!
//! 独立窗与主窗口阅读区 100% 复用 `AppView` 的同一套阅读器渲染、排版字号、划词高亮、
//! Quiet 右侧无框批注、双语翻译/划词轻译、目录与导出：本模块只新增开窗/去重追踪、
//! 拖出资格判定、置顶/尺寸记忆、跨窗广播同步与外部删除安全态，绝不复制阅读器代码。

use crate::api::ItemId;

pub(crate) mod logic;

#[cfg(not(target_family = "wasm"))]
pub(crate) mod open;
mod window;
#[cfg(target_family = "wasm")]
mod wasm_stub;

pub(crate) use logic::*;
pub(crate) use window::*;

/// 单个独立阅读窗的会话状态（挂在承载该窗口的 `AppView` 上）。
#[derive(Clone, Debug)]
pub(crate) struct PopoutWindowState {
    /// 去重键 `clip:{id}`。
    pub key: String,
    /// 正在展示的剪藏 ID。
    pub clip_id: ItemId,
    /// 是否系统级置顶（📌）。
    pub pinned: bool,
    /// 顶栏「…」菜单是否展开。
    pub menu_open: bool,
    /// 外部删除安全态：非 Alive 时只展示柔和提示与「恢复 / 关闭窗口」。
    pub safe_state: PopoutSafeState,
    /// 最近一次观测到的窗口尺寸（用于记忆与去重写盘）。
    pub last_size: (f32, f32),
    /// 上次落盘的尺寸，尺寸稳定变化后才写设置，避免拖拽缩放每帧写盘。
    pub saved_size: Option<(u32, u32)>,
    /// 打开时的设置快照：独立窗保存设置时据此三方合并，保留主窗并发修改。
    pub base_settings: crate::settings::Settings,
    /// 正文尚未载入时收到的同步事件（如批注更新 / 翻译更新），载入后补放。
    pub pending_event: Option<ReaderSyncEvent>,
}

impl PopoutWindowState {
    pub(crate) fn new(
        clip_id: &str,
        size: (f32, f32),
        saved: Option<(u32, u32)>,
        base_settings: crate::settings::Settings,
    ) -> Self {
        Self {
            key: reader_popout_key(clip_id),
            clip_id: clip_id.to_string(),
            pinned: false,
            menu_open: false,
            safe_state: PopoutSafeState::Alive,
            last_size: size,
            saved_size: saved,
            base_settings,
            pending_event: None,
        }
    }
}

/// 主窗口持有的独立阅读窗登记表（关窗/切库时统一清理）。
pub(crate) struct PopoutWindowRegistry {
    pub(crate) tracker: crate::ui::compare_window::CompareOpenTracker,
    #[cfg(not(target_family = "wasm"))]
    pub(crate) entries: Vec<PopoutWindowEntry>,
}

impl Default for PopoutWindowRegistry {
    fn default() -> Self {
        Self {
            tracker: Default::default(),
            #[cfg(not(target_family = "wasm"))]
            entries: Vec::new(),
        }
    }
}

/// 一个已创建的独立阅读窗登记项（持有弱视图引用，用户关窗后自动失效）。
#[cfg(not(target_family = "wasm"))]
pub(crate) struct PopoutWindowEntry {
    pub key: String,
    pub handle: gpui_kit::AnyWindowHandle,
    pub view: gpui_kit::WeakEntity<crate::AppView>,
    pub clip_id: ItemId,
}

#[cfg(test)]
#[path = "../../../tests/unit/ui_reader_popout_tests.rs"]
mod tests;
