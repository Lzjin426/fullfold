//! 非 macOS/Windows 平台（Linux / Wasm）的 WebView 空桩后端。
//!
//! 在 `#[cfg(any(test, not(any(target_os = "macos", target_os = "windows"))))]` 下始终参与编译，
//! 并实现与真后端完全一致的 `NativeWebView` trait，从编译期永久杜绝跨端契约漂移断编。

use super::freeze::FreezeOutcome;
use super::{CreateJob, NativeWebView};

#[allow(dead_code)]
pub(super) fn capture_freeze_supported() -> bool {
    false
}

/// 空桩实例：不创建原生子窗口，阅读区自动退回「在系统浏览器打开离线快照」。
#[allow(dead_code)]
pub(crate) struct Live;

impl NativeWebView for Live {
    fn set_rect(
        &self,
        _origin: (f64, f64),
        _size: (f64, f64),
        _scale: f32,
    ) -> Result<(), String> {
        Ok(())
    }

    fn set_clip_rects(&self, _rects: Option<&[(i32, i32, u32, u32)]>) -> Result<(), String> {
        Ok(())
    }

    fn set_visible(&self, _visible: bool) -> Result<(), String> {
        Ok(())
    }

    fn focus_parent(&self) -> Result<(), String> {
        Ok(())
    }

    fn focus_webview(&self) -> Result<(), String> {
        Ok(())
    }

    fn load(&self, _url: &str) -> Result<(), String> {
        Ok(())
    }

    fn eval(&self, _js: &str) -> Result<(), String> {
        Ok(())
    }

    fn capture_snapshot(
        &self,
    ) -> Option<(
        async_channel::Sender<FreezeOutcome>,
        async_channel::Receiver<FreezeOutcome>,
    )> {
        None
    }
}

#[allow(dead_code)]
pub(super) fn create_stub(_job: &CreateJob) -> Result<Live, String> {
    Err("当前平台未启用内嵌网页快照".to_string())
}
