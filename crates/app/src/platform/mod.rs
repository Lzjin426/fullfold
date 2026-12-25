//! 跨平台底层隔离层：集中封装平台能力快照、子进程调用、系统壳层与原生内嵌 WebView，
//! 避免 `Command::new` 与平台分支散落到业务和界面模块。

pub(crate) mod agent_setup;
pub(crate) mod apple_photos;
pub(crate) mod app_menu;
pub(crate) mod caps;
pub(crate) mod compare_window;
mod compare_window_motion;
#[cfg(any(test, feature = "gpui-driver"))]
pub(crate) mod driver_scale;
pub(crate) mod locale;
pub(crate) mod live_photo;
#[cfg(target_os = "macos")]
pub(crate) mod macos_cg;
mod macos_focus;
pub(crate) mod media_probe;
pub(crate) mod process;
pub(crate) mod quit_guard;
#[cfg(not(target_family = "wasm"))]
pub mod secrets;
pub(crate) mod shell;
pub(crate) mod signal_cleanup;
#[doc(hidden)]
pub mod webview;

pub(crate) use caps::{caps, PlatformCaps};
pub(crate) use macos_focus::{focus_monitor_guard, install_focus_monitor};
#[cfg(target_os = "macos")]
pub(crate) use macos_focus::give_up_focus_from_view;

pub(crate) mod shortcut_window;
pub(crate) mod system_info;
pub(crate) mod window_geometry;
