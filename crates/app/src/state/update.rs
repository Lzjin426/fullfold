//! Update and version-history state owned by the main window.

use crate::update;
use gpui_kit::ScrollHandle;
use web_time::Instant;

pub(crate) struct UpdateState {
    pub status: update::State,
    /// 进行中下载的取消旗标（取消后保留 `.part` 断点）。
    pub cancel: Option<update::CancelFlag>,
    /// 下载代际：取消后立刻重下时，旧线程的迟到事件/结果直接丢弃。
    pub download_gen: u64,
    /// 设置-关于页是否展开失败原始技术细节（点红圆徽会跳到关于页并展开）。
    pub failure_detail_open: bool,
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

    /// Keep update status and reset the library-specific release-note card.
    pub(crate) fn reset_for_library(&mut self, show: bool) {
        self.whats_new_open = show;
        self.whats_new_measured = false;
        self.whats_new_scroll
            .set_offset(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(0.)));
    }
}
