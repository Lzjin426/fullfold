//! Update and version-history state owned by the main window.

use crate::update;
use gpui_kit::{FocusHandle, ScrollHandle};
use web_time::Instant;

/// 更新结果弹窗内“稍后 / 主按钮”两枚共享按钮之间的焦点位置。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UpdateDialogFocus {
    Secondary,
    Primary,
}

/// 打开中的更新结果模态弹窗状态：展示模型 + 焦点 + 说明滚动位置。
pub(crate) struct UpdateDialogState {
    pub model: update::UpdateDialogModel,
    pub focus: UpdateDialogFocus,
    pub scroll: ScrollHandle,
    /// 打开前窗口焦点句柄；关闭弹窗时原样归还，保留页面/输入/设置上下文。
    pub return_focus: Option<FocusHandle>,
}

impl UpdateDialogState {
    pub fn new(model: update::UpdateDialogModel, return_focus: Option<FocusHandle>) -> Self {
        Self {
            model,
            // 默认可安全关闭的「稍后」，避免回车误触下载/重启/打开安装包。
            focus: UpdateDialogFocus::Secondary,
            scroll: ScrollHandle::new(),
            return_focus,
        }
    }
}

pub(crate) struct UpdateState {
    pub status: update::State,
    /// 进行中下载的取消旗标（取消后保留 `.part` 断点）。
    pub cancel: Option<update::CancelFlag>,
    /// 下载代际：取消后立刻重下时，旧线程的迟到事件/结果直接丢弃。
    pub download_gen: u64,
    /// 设置-关于页是否展开失败原始技术细节（点红圆徽会跳到关于页并展开）。
    pub failure_detail_open: bool,
    /// 原生菜单「检查更新…」已发起/加入一次检查：完成后必须给出可见反馈。
    pub menu_feedback_pending: bool,
    /// 打开中的更新结果弹窗（失败/新版本/就绪/安装失败统一走此组件）。
    pub update_dialog: Option<UpdateDialogState>,
    /// 下一帧把键盘焦点交给更新弹窗容器（打开时可能发生在无 Window 的异步回调里）。
    pub update_dialog_focus_pending: bool,
    /// 弹窗关闭后的外层焦点句柄；`None` 表示打开时窗口无焦点、回落到主图库焦点。
    pub update_dialog_return_focus: Option<FocusHandle>,
    /// 没有 Window 的关闭路径标记下一帧归还焦点。
    pub update_dialog_refocus_pending: bool,
    /// devtools 验收证据：最近一次更新弹窗主按钮/关闭动作名称。
    #[cfg(feature = "devtools")]
    pub dev_last_update_action: Option<&'static str>,
    /// devtools 验收证据：当前窗口焦点是否落在更新弹窗容器。
    #[cfg(feature = "devtools")]
    pub dev_dialog_focused: bool,
    /// devtools 验收证据：待确认归还的焦点句柄与是否已成功归还。
    #[cfg(feature = "devtools")]
    pub dev_restore_target: Option<FocusHandle>,
    #[cfg(feature = "devtools")]
    pub dev_return_focus_restored: bool,
    /// 安装中旋转弧的相位基准。
    pub spin_epoch: Instant,
    pub whats_new_open: bool,
    pub whats_new_scroll: ScrollHandle,
    pub whats_new_measured: bool,
    pub version_history_open: Option<&'static str>,
}

impl UpdateState {
    pub fn new(status: update::State) -> Self {
        let mut state = Self {
            status,
            cancel: None,
            download_gen: 0,
            failure_detail_open: false,
            menu_feedback_pending: false,
            update_dialog: None,
            update_dialog_focus_pending: false,
            update_dialog_return_focus: None,
            update_dialog_refocus_pending: false,
            #[cfg(feature = "devtools")]
            dev_last_update_action: None,
            #[cfg(feature = "devtools")]
            dev_dialog_focused: false,
            #[cfg(feature = "devtools")]
            dev_restore_target: None,
            #[cfg(feature = "devtools")]
            dev_return_focus_restored: false,
            spin_epoch: Instant::now(),
            whats_new_open: false,
            whats_new_scroll: ScrollHandle::new(),
            whats_new_measured: false,
            // 默认展开最新一版亮点，其余版本点开查看。
            version_history_open: crate::whats_new::RELEASES.first().map(|r| r.version),
        };
        #[cfg(feature = "devtools")]
        state.apply_demo_scene_flags();
        state
    }

    /// devtools 截图：按 `FULLFOLD_UPDATE_SCENE` 展开失败技术详情。
    #[cfg(feature = "devtools")]
    fn apply_demo_scene_flags(&mut self) {
        let Ok(scene) = std::env::var("FULLFOLD_UPDATE_SCENE") else {
            return;
        };
        if matches!(
            scene.trim().to_ascii_lowercase().as_str(),
            "failed-details" | "install-failed-details"
        ) {
            self.failure_detail_open = true;
        }
    }

    /// 开始下载：清掉上一轮的失败详情展开状态。
    pub fn start_download(&mut self, status: update::State) {
        self.status = status;
        self.failure_detail_open = false;
    }

    /// 下载并校验通过：进入绿色开口重启弧就绪态（不再弹出任何右下角卡片）。
    pub fn on_download_verified(&mut self, status: update::State) {
        self.status = status;
        self.cancel = None;
        self.failure_detail_open = false;
        self.spin_epoch = Instant::now();
    }

    /// 更新失败：只保留红圆徽与状态，由用户点红圆徽跳关于页查看原因与退路。
    pub fn on_failure(&mut self, status: update::State) {
        self.status = status;
        self.cancel = None;
        self.failure_detail_open = false;
    }

    /// 点击红圆徽：跳到设置-关于页并展开失败原因与技术详情。
    pub fn open_failure_details(&mut self) -> bool {
        if matches!(
            self.status,
            update::State::Failed(_) | update::State::InstallFailed { .. }
        ) {
            self.failure_detail_open = true;
            true
        } else {
            false
        }
    }

    pub fn close_failure_details(&mut self) {
        self.failure_detail_open = false;
    }

    /// 展开 / 收起失败原始技术细节。
    pub fn toggle_failure_detail(&mut self) -> bool {
        let next = !self.failure_detail_open;
        self.failure_detail_open = next;
        next
    }

    /// 失败状态的原始技术细节（供复制）。
    pub fn failure_raw(&self) -> Option<&str> {
        match &self.status {
            update::State::Failed(message)
            | update::State::InstallFailed { message, .. } => Some(message.as_str()),
            _ => None,
        }
    }

    /// 打开/替换更新结果弹窗（默认聚焦「稍后」）；保留同一轮打开前的归还焦点。
    pub fn open_update_dialog(&mut self, model: update::UpdateDialogModel) {
        let return_focus = self
            .update_dialog
            .take()
            .and_then(|old| old.return_focus)
            .or_else(|| self.update_dialog_return_focus.clone());
        self.update_dialog_return_focus = return_focus.clone();
        self.update_dialog = Some(UpdateDialogState::new(model, return_focus));
        self.update_dialog_focus_pending = true;
        self.update_dialog_refocus_pending = false;
    }

    /// 关闭更新结果弹窗并返回是否确实关闭了一层；归还焦点由调用方处理。
    pub fn close_update_dialog(&mut self) -> bool {
        if self.update_dialog.take().is_some() {
            self.update_dialog_focus_pending = false;
            true
        } else {
            false
        }
    }

    /// Keep update status and reset the library-specific release-note card.
    pub(crate) fn reset_for_library(&mut self, show: bool) {
        self.update_dialog = None;
        self.update_dialog_focus_pending = false;
        self.update_dialog_refocus_pending = false;
        self.update_dialog_return_focus = None;
        self.whats_new_open = show;
        self.whats_new_measured = false;
        self.whats_new_scroll
            .set_offset(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(0.)));
    }
}
