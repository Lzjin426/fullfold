//! Update and version-history state owned by the main window.

use crate::update;
use gpui_kit::ScrollHandle;
use std::path::PathBuf;
use web_time::Instant;

pub(crate) struct UpdateState {
    pub status: update::State,
    /// 进行中下载的取消旗标（取消后保留 `.part` 断点）。
    pub cancel: Option<update::CancelFlag>,
    /// 下载代际：取消后立刻重下时，旧线程的迟到事件/结果直接丢弃。
    pub download_gen: u64,
    /// 用户选了「下次退出时更新」：退出时尝试完成安装（Windows 独立助手进程）。
    pub install_on_quit: Option<(String, PathBuf)>,
    /// 下载校验通过后的安装确认轻卡是否可见。
    pub install_prompt_open: bool,
    /// 失败原因轻卡是否可见（失败当下自动弹出；点红圆徽可再次打开）。
    pub failure_card_open: bool,
    /// 失败轻卡 / 设置页是否展开原始技术细节。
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
            install_on_quit: None,
            install_prompt_open: false,
            failure_card_open: false,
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

    /// devtools 截图：按 `FULLFOLD_UPDATE_SCENE` 同步浮卡显隐，
    /// 让实拍能分别覆盖安装确认轻卡、失败轻卡与展开的原始细节。
    #[cfg(feature = "devtools")]
    fn apply_demo_scene_flags(&mut self) {
        let Ok(scene) = std::env::var("FULLFOLD_UPDATE_SCENE") else {
            return;
        };
        match scene.trim().to_ascii_lowercase().as_str() {
            "ask" | "install-ask" | "staged-ask" => self.install_prompt_open = true,
            "failed" | "install-failed" => self.failure_card_open = true,
            "failed-details" | "install-failed-details" => {
                self.failure_card_open = true;
                self.failure_detail_open = true;
            }
            _ => {}
        }
    }

    /// 开始下载：清掉上一轮的安装询问 / 失败浮卡与详情展开状态。
    pub fn start_download(&mut self, status: update::State) {
        self.status = status;
        self.install_prompt_open = false;
        self.failure_card_open = false;
        self.failure_detail_open = false;
    }

    /// 下载并校验通过：进入已下载状态，立刻弹出安装确认轻卡（绝不自动安装）。
    pub fn on_download_verified(&mut self, status: update::State) {
        self.status = status;
        self.cancel = None;
        self.install_prompt_open = true;
        self.failure_card_open = false;
        self.failure_detail_open = false;
        self.spin_epoch = Instant::now();
    }

    /// 更新失败：保留失败状态并轻弹一次失败原因轻卡。
    pub fn on_failure(&mut self, status: update::State) {
        self.status = status;
        self.cancel = None;
        self.install_prompt_open = false;
        self.failure_card_open = true;
        self.failure_detail_open = false;
    }

    /// 用户点「稍后再说」：只收起询问卡，保留已校验好的安装包与当前状态。
    pub fn dismiss_install_prompt(&mut self) {
        self.install_prompt_open = false;
    }

    /// 点击绿圆徽 / 设置页「安装并重启」：重新弹出确认询问，不直接安装。
    pub fn open_install_prompt(&mut self) -> bool {
        if matches!(
            self.status,
            update::State::Staged { .. } | update::State::Ready { .. }
        ) {
            self.install_prompt_open = true;
            self.failure_card_open = false;
            true
        } else {
            false
        }
    }

    /// 点击红圆徽：随时重新打开失败原因轻卡。
    pub fn open_failure_card(&mut self) -> bool {
        if matches!(
            self.status,
            update::State::Failed(_) | update::State::InstallFailed { .. }
        ) {
            self.failure_card_open = true;
            self.install_prompt_open = false;
            true
        } else {
            false
        }
    }

    pub fn close_failure_card(&mut self) {
        self.failure_card_open = false;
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
