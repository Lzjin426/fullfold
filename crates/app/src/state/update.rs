//! Update and version-history state owned by the main window.

use crate::update;
use gpui_kit::ScrollHandle;
use std::path::PathBuf;

pub(crate) struct UpdateState {
    pub status: update::State,
    /// 进行中下载的取消旗标（取消后保留 `.part` 断点）。
    pub cancel: Option<update::CancelFlag>,
    /// 下载代际：取消后立刻重下时，旧线程的迟到事件/结果直接丢弃。
    pub download_gen: u64,
    /// 用户选了「下次退出时更新」：退出时尝试完成安装（Windows 独立助手进程）。
    pub install_on_quit: Option<(String, PathBuf)>,
    pub whats_new_open: bool,
    pub whats_new_scroll: ScrollHandle,
    pub whats_new_measured: bool,
    pub version_history_open: Option<&'static str>,
}

impl UpdateState {
    pub fn new(status: update::State) -> Self {
        Self {
            status,
            cancel: None,
            download_gen: 0,
            install_on_quit: None,
            whats_new_open: false,
            whats_new_scroll: ScrollHandle::new(),
            whats_new_measured: false,
            // 默认展开最新一版亮点，其余版本点开查看。
            version_history_open: crate::whats_new::RELEASES.first().map(|r| r.version),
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
