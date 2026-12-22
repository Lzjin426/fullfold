//! 日志文件夹入口：wasm 无本地文件系统，桌面端只打开日志目录。

use crate::*;

impl AppView {
    /// wasm 网页演示没有本地日志文件夹与文件系统。
    #[cfg(target_family = "wasm")]
    pub fn open_log_folder(&mut self, _cx: &mut Context<Self>) {}

    /// 打开日志文件夹：凡提及「日志」的提示都直接附上这个动作。
    #[cfg(not(target_family = "wasm"))]
    pub fn open_log_folder(&mut self, cx: &mut Context<Self>) {
        let dir = crate::logging::log_dir();
        let _ = std::fs::create_dir_all(&dir);
        let _ = crate::platform::shell::open_path(&dir);
        cx.notify();
    }
}
