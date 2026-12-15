//! 跨平台底层隔离层：集中封装平台能力快照、子进程调用、系统壳层与原生内嵌 WebView，
//! 避免 `Command::new` 与平台分支散落到业务和界面模块。

pub(crate) mod caps;
pub(crate) mod compare_window;
pub(crate) mod locale;
pub(crate) mod process;
pub(crate) mod shell;
#[doc(hidden)]
pub mod webview;

pub(crate) use caps::{caps, PlatformCaps};
