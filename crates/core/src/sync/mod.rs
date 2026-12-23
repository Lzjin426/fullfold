//! 云同步（v0.1.10）：协议对象模型、远端抽象、库外状态、快照与三方合并。
//!
//! - [`protocol`]：对象键、规范序列化、内容寻址哈希、分块计划与大文件流式扫描；
//! - [`remote`]：最小 `SyncRemote` 抽象、头部引用与可重试错误模型；
//! - [`s3`]：S3 兼容对象存储的 SigV4 实现（条件写头部、错误人话分类）；
//! - [`webdav`]：WebDAV（坚果云 / Nextcloud / 群晖等）适配（Basic 认证、限频、
//!   条件写头部与同源重定向保护）；
//! - [`fake_remote`]：测试/演练用内存假服务端；
//! - [`state`]：库外本地同步状态、首次备份、同步日志/历史与错误类型；
//! - [`snapshot`]：本机 Truth 快照、脱敏、视频开关与落盘应用；
//! - [`merge`]：资产/条目/正文块/库元数据/墓碑三方合并与词级差异。
//!
//! 本模块不依赖 GPUI/界面，也不在 wasm 构建中编译。

pub mod fake_remote;
pub mod merge;
pub mod protocol;
pub mod remote;
pub mod s3;
pub mod snapshot;
pub mod state;
pub mod webdav;

pub use fake_remote::MemoryRemote;
pub use merge::*;
pub use protocol::*;
pub use remote::{HeadRef, RemoteError, RemoteErrorKind, SyncBackend, SyncRemote};
pub use s3::{S3Config, S3Remote};
pub use snapshot::*;
pub use state::*;
pub use webdav::{WebDavConfig, WebDavRemote};
