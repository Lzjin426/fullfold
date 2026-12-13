//! 跨平台底层隔离层：集中封装平台能力快照、子进程调用与系统壳层（打开链接、打开路径、
//! 文件管理器定位），避免 `Command::new` 与平台分支散落到业务和界面模块。

pub(crate) mod caps;
pub(crate) mod process;
pub(crate) mod shell;

pub(crate) use caps::{caps, PlatformCaps};
