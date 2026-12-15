//! 跨端配置、运行身份、路径解析与阅读排版常量的唯一真相源。
//!
//! 桌面端（`fullfold-app`）、命令行（`fullfold-cli`）与网页演示（`fullfold-web`）共用本模块；
//! `wasm32` 目标仅编译纯数据类型、身份常量与排版边界，磁盘读写与环境变量路径收口在
//! `#[cfg(not(target_family = "wasm"))]` 下。

pub mod edition;
pub mod language;
#[cfg(not(target_family = "wasm"))]
pub mod paths;
pub mod settings;
pub mod typography;

pub use edition::Edition;
pub use settings::{AppSettings, QuietRepoSettings};
