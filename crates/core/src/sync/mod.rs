//! 云同步（v0.1.10）：协议对象模型、远端抽象与 S3 后端。
//!
//! M1a 只提供冻结的协议层与传输层：
//! - [`protocol`]：对象键、规范序列化、内容寻址哈希、分块计划与大文件流式扫描；
//! - [`remote`]：最小 `SyncRemote` 抽象、头部引用与可重试错误模型；
//! - [`s3`]：S3 兼容对象存储的 SigV4 实现（条件写头部、错误人话分类）；
//! - [`webdav`]：WebDAV（坚果云 / Nextcloud / 群晖等）适配（Basic 认证、限频、
//!   条件写头部与同源重定向保护）；
//! - [`fake_remote`]：测试/演练用内存假服务端。
//!
//! 同步状态机、快照、合并与引擎在 M1b 补齐；本模块不依赖 GPUI/界面，也不在
//! wasm 构建中编译。

pub mod fake_remote;
pub mod protocol;
pub mod remote;
pub mod s3;
pub mod webdav;

pub use fake_remote::MemoryRemote;
pub use protocol::*;
pub use remote::{HeadRef, RemoteError, RemoteErrorKind, SyncBackend, SyncRemote};
pub use s3::{S3Config, S3Remote};
pub use webdav::{WebDavConfig, WebDavRemote};
