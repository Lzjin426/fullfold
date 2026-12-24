//! 云同步界面状态、状态机与纯辅助函数（凭据与连接配置见 [`config`]）。
//!
//! 本模块只描述「当前库的云同步状态」与纯推导逻辑，不触碰网络、不读写磁盘：
//! 后台执行器在 [`crate::bg::cloud_sync`] 中完成 I/O，经 `Msg::CloudSync*`
//! 回传快照；`AppView` 按库代次应用。所有状态/配置/冲突仍位于库外配置目录。

pub mod config;
mod conflict_view;
mod format;
mod m3c_state;
mod model;
mod selfhost;
mod status;
mod ui;

#[allow(unused_imports)]
pub use config::{
    cloud_secret_account, connection_path, delete_connection, load_connection, save_connection,
    secret_account_for, CloudBackendKind, CloudConnectionConfig, CloudSecret,
    CONNECTION_FILE_NAME, DEFAULT_S3_PREFIX, DEFAULT_S3_REGION, DEFAULT_WEBDAV_DIRECTORY,
};
pub use conflict_view::*;
pub use format::*;
pub use model::*;
pub use selfhost::*;
pub use status::*;
pub use ui::*;

#[cfg(test)]
#[path = "../../tests/unit/cloud_sync_m3c_tests.rs"]
mod m3c_tests;
