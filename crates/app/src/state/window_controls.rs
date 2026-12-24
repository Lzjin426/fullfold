//! Settings, shortcut, and window-bound state.

use crate::platform::agent_setup::{AgentEnvInfo, StepState, STEP_COUNT};
use crate::*;

/// 设置 › Agent 技能页的界面状态（探测结果、三步进度、写权限确认与手动指引折叠）。
pub(crate) struct AgentUiState {
    /// 是否已至少探测过一次本机环境。
    pub(crate) probed: bool,
    /// 最近一次环境探测结果（工具徽标 / skillsbase / CLI / 技能安装）。
    pub(crate) env: AgentEnvInfo,
    /// 三个安装步骤的当前显示状态。
    pub(crate) steps: [StepState; STEP_COUNT],
    /// 正在后台配置（一键安装 / 重试）。
    pub(crate) busy: bool,
    /// 正在后台重新自检。
    pub(crate) checking: bool,
    /// 当前失败步骤索引。
    pub(crate) failed_step: Option<usize>,
    /// 失败原因（清晰可读）。
    pub(crate) failure: Option<String>,
    /// 是否展开底部「手动命令与高级路径」。
    pub(crate) advanced_open: bool,
    /// 开启写入前的温和确认条是否展开。
    pub(crate) confirm_write: bool,
    /// 最近一次自检是否已就绪。
    pub(crate) ready: bool,
    /// 自检返回的图库路径。
    pub(crate) library_path: Option<String>,
}

impl Default for AgentUiState {
    fn default() -> Self {
        Self {
            probed: false,
            env: AgentEnvInfo::default(),
            steps: std::array::from_fn(|_| StepState::Pending),
            busy: false,
            checking: false,
            failed_step: None,
            failure: None,
            advanced_open: false,
            confirm_write: false,
            ready: false,
            library_path: None,
        }
    }
}

/// 云同步表单输入框集合（随设置页云同步场景重建；字段值仅内存，不落盘）。
#[cfg(not(target_family = "wasm"))]
pub(crate) struct CloudSyncInputSet {
    /// 所属表单场景。
    pub(crate) scene: crate::state::cloud_sync::CloudSyncScene,
    /// 与字段顺序一一对应的输入框实体。
    pub(crate) fields: Vec<Entity<InputState>>,
    /// 字段变更观察订阅（随输入框集合一起释放）。
    #[allow(dead_code)]
    pub(crate) subs: Vec<Subscription>,
}

pub(crate) struct WindowControlsState {
    /// 设置 › Agent 技能页状态。
    pub(crate) agent: AgentUiState,
    /// 设置 › 云同步页界面子状态（纯内存表单/场景/弹层）。
    #[cfg(not(target_family = "wasm"))]
    pub(crate) cloud_sync_ui: crate::state::cloud_sync::CloudSyncUiState,
    /// 设置 › 云同步页当前表单的输入框实体。
    #[cfg(not(target_family = "wasm"))]
    pub(crate) cloud_sync_inputs: Option<CloudSyncInputSet>,
    /// 统一「设置」弹窗当前页签；`None` 表示关闭。
    pub(crate) settings_tab: Option<ui::settings_modal::SettingsTab>,
    /// 设置 → 通用：界面语言下拉面板是否展开。
    pub(crate) settings_language_open: bool,
    /// 设置 → 快捷键：实时过滤搜索词。
    pub(crate) shortcut_query: String,
    /// 设置 → 快捷键：搜索输入框。
    pub(crate) shortcut_search: Entity<InputState>,
    /// 设置内输入框处于 IME 组字态时，Action capture 阶段记下本次 Esc 属于输入法，
    /// 供后续 key_down 消费并放过，避免拼音选词按 Esc 误清搜索词或关闭设置。
    pub(crate) settings_ime_esc_consumed: std::rc::Rc<std::cell::Cell<bool>>,
    /// 窗口根捕获层在 InputState Escape/Enter action 执行前记录本次键属于 IME 组字；
    /// keydown 捕获阶段消费并整层吞掉，避免 gpui unmark 后误关任何输入层。
    pub(crate) ime_key_consumed: std::rc::Rc<std::cell::Cell<bool>>,
    /// 设置 → 快捷键：正在录制新键位的命令 ID。
    pub(crate) shortcut_reset_undo: Option<std::collections::BTreeMap<String, String>>,
    pub(crate) shortcut_recording: Option<String>,
    /// 设置 → 快捷键：录制命中冲突后的待确认替换（命令 + 新和弦 + 冲突命令）。
    pub(crate) shortcut_conflict: Option<crate::keymap::PendingConflict>,
    /// 设置 → 快捷键：录制被拒时的原地提示（i18n 键，如全局热键缺少修饰键）。
    pub(crate) shortcut_recording_error: Option<&'static str>,
    /// 设置 → 浏览器插件：是否展开「管理」子视图（配对码 / 记录 / 安装）。
    pub(crate) settings_ext_manage: bool,
    /// 设置 → 浏览器插件：等待二次确认断开的浏览器标识。
    pub(crate) settings_ext_disconnect: Option<String>,
    pub(crate) disconnect_trigger: Option<(String, FocusHandle)>,
    pub(crate) reveal_disconnect: bool,
    /// 设置 → 连接：展开管理的笔记库卡片（`Some("quiet")` / `Some("obsidian")`）。
    pub(crate) settings_conn_manage: Option<&'static str>,
    /// 上次落盘的窗口矩形；`bounds_pending` 是最近一次观察到、等待 2s 防抖写盘的矩形。
    /// 只记录「窗口态 + 可见」的窗口：最小化（Windows 会报 -32000）与最大化/全屏不覆盖。
    pub(crate) bounds_saved: Option<window_state::SavedBounds>,
    pub(crate) bounds_pending: Option<window_state::SavedBounds>,
    /// 是否已有一个 2s 防抖任务在等待（避免拖拽时为每次移动都起一个任务）。
    pub(crate) bounds_debounce_active: bool,
}

impl WindowControlsState {
    /// Settings, shortcut input, and saved window bounds survive library switches.
    pub(crate) fn reset_for_library(&mut self) {}
}
