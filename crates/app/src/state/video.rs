//! Video download and engine state owned by the main window.

use crate::{VideoDlUi, VideoEngineInstallUi, api::ItemId, bg};
use std::collections::HashMap;

#[derive(Default)]
pub(crate) struct VideoState {
    pub downloads: HashMap<ItemId, VideoDlUi>,
    pub failures: HashMap<ItemId, String>,
    pub engines: Option<std::result::Result<bg::VideoEnginesReport, String>>,
    pub install: Option<VideoEngineInstallUi>,
    /// 上次引擎安装/导入的失败原因：持久留在卡片下方，直到重试成功。
    pub install_error: Option<String>,
    /// 正在从本地文件导入引擎（防重复触发）。
    pub importing: bool,
    /// 代理「测试连接」进行中。
    pub proxy_testing: bool,
    /// 代理「测试连接」结果（中文人话）。
    pub proxy_result: Option<std::result::Result<String, String>>,
    /// 点了「下载视频」却缺引擎的待下载条目：组件装好后自动续下，仅当前会话内存。
    pub pending_download: Option<ItemId>,
}

impl VideoState {
    pub(crate) fn reset_for_library(&mut self) {
        // 切库后旧条目 ID 失去意义，挂起的自动续下必须一起清空。
        self.pending_download = None;
    }

    /// 引擎安装回调的续下裁决：安装成功且两类引擎都已就绪才取走挂起条目；
    /// 条目恰好已下载完成时只清挂起、不重复下载；失败/缺引擎时保留挂起等下次。
    pub(crate) fn resume_after_engine_install(
        &mut self,
        install_ok: bool,
        engines_ready: bool,
        item_ready: bool,
    ) -> Option<ItemId> {
        if !install_ok || !engines_ready {
            return None;
        }
        let id = self.pending_download.take()?;
        (!item_ready).then_some(id)
    }
}

#[cfg(test)]
mod tests {
    use super::VideoState;

    #[test]
    fn pending_download_resumes_only_after_successful_engine_install() {
        let mut state = VideoState::default();
        state.pending_download = Some("cap_video_1".to_string());

        // 安装失败 / 只装好一半引擎：都不误触发，挂起保留。
        assert_eq!(state.resume_after_engine_install(false, true, false), None);
        assert_eq!(state.resume_after_engine_install(true, false, false), None);
        assert!(state.pending_download.is_some());

        // 安装成功且引擎齐备：自动续下并清空挂起 ID。
        assert_eq!(
            state.resume_after_engine_install(true, true, false),
            Some("cap_video_1".to_string())
        );
        assert_eq!(state.pending_download, None);
        // 再来一次安装回调不会重复续下。
        assert_eq!(state.resume_after_engine_install(true, true, false), None);

        // 条目已下载完成：只清挂起，不重复下载。
        state.pending_download = Some("cap_video_2".to_string());
        assert_eq!(state.resume_after_engine_install(true, true, true), None);
        assert_eq!(state.pending_download, None);

        // 切库清空挂起：之后的安装成功也不会误触发。
        state.pending_download = Some("cap_video_3".to_string());
        state.reset_for_library();
        assert_eq!(state.resume_after_engine_install(true, true, false), None);
    }
}
