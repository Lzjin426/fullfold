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
}

impl VideoState {
    /// Video jobs and engine installation previously survived library switches.
    pub(crate) fn reset_for_library(&mut self) {}
}
