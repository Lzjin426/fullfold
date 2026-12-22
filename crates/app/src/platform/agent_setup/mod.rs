//! 设置 › Agent 技能：零终端一键接入（跨平台路径、软链 / 目录联接与连通自检）。
//!
//! 所有平台差异（macOS / Linux 软链、Windows 目录联接与 exe 复制、用户 PATH 写入）
//! 都收口在本模块；界面层只调用这里的纯结果与状态，不直接操作进程或写盘。

#[cfg(not(target_family = "wasm"))]
mod desktop;
#[cfg(target_family = "wasm")]
mod wasm;

#[cfg(not(target_family = "wasm"))]
pub(crate) use desktop::*;
#[cfg(target_family = "wasm")]
pub(crate) use wasm::*;

#[cfg(all(test, not(target_family = "wasm")))]
#[path = "../../../tests/unit/agent_setup_tests.rs"]
mod agent_setup_tests;
