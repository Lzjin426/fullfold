//! 云同步（v0.1.10）：协议对象模型、远端抽象、库外状态、快照与三方合并。
//!
//! - [`protocol`]：对象键、规范序列化、内容寻址哈希、分块计划与大文件流式扫描；
//! - [`remote`]：最小 `SyncRemote` 抽象、头部引用与可重试错误模型；
//! - [`s3`]：S3 兼容对象存储的 SigV4 实现（条件写头部、错误人话分类）；
//! - [`webdav`]：WebDAV（坚果云 / Nextcloud / 群晖等）适配（Basic 认证、限频、
//!   条件写头部与同源重定向保护）；
//! - [`selfhost`]：自部署云同步服务端（Cloudflare Worker）适配、配对/初始化 API
//!   与连接密钥脱敏；
//! - [`cloudflare_deploy`]：Cloudflare 一键自部署客户端（API 编排、内嵌 Worker
//!   模块上传、检查点幂等续跑、暂停/取消与错误脱敏）；
//! - [`fake_remote`]：测试/演练用内存假服务端；
//! - [`state`]：库外本地同步状态、首次备份、同步日志/历史与错误类型；
//! - [`snapshot`]：本机 Truth 快照、脱敏、视频开关与落盘应用；
//! - [`merge`]：资产/条目/正文块/库元数据/墓碑三方合并与词级差异；
//! - [`engine`]：同步引擎编排（上传/下载/分块续传/头部 CAS/状态缓存/日志/退避）；
//! - [`conflict`]：冲突视图、无损解决与 10 秒撤销（记录全部位于库外配置目录）；
//! - [`history`]：版本历史回溯与「恢复到此版本」（写新提交，不毁旧历史）；
//! - [`catalog`]：手机只读目录（manifest/分片规范 JSON、校验、预览引用与图库构建）；
//! - [`preview`]：catalog 512px 预览图生成（复用缩略图解码/透明检测/缓存）。
//!
//! 本模块不依赖 GPUI/界面，也不在 wasm 构建中编译。

mod backoff;
mod baseline;
pub mod catalog;
pub mod cloudflare_deploy;
mod conflict;
pub mod engine;
pub mod fake_remote;
mod history;
pub mod merge;
mod objects;
pub mod preview;
mod progress;
pub mod protocol;
mod report;
pub mod remote;
pub mod scope;
pub mod s3;
pub mod selfhost;
pub mod snapshot;
pub mod state;
mod video;
pub mod webdav;

pub use backoff::BackoffPolicy;
pub use catalog::*;
pub use preview::*;
pub use cloudflare_deploy::{
    cloudflare_deploy, cloudflare_deploy_resumable, embedded_worker_modules, generate_setup_token,
    CloudflareAccount, CloudflareDeployConfig, DeployCheckpoint, DeployControl, DeployError,
    DeployErrorKind, DeployFailure, DeployOptions, DeployOutcome, DeployProgress, DeployStep,
    CLOUDFLARE_API_BASE, DEFAULT_COMPATIBILITY_DATE, DEFAULT_D1_NAME, DEFAULT_QUOTA_DO_BYTES,
    DEFAULT_QUOTA_R2_BYTES, DEFAULT_R2_BUCKET_NAME, DEFAULT_WORKER_NAME,
    DEFAULT_WORKER_SUBDOMAIN_PREFIX, READINESS_TIMEOUT_MS,
};
pub use conflict::{
    ConflictChoice, ConflictDetail, ConflictResolution, VersionEntry, UNDO_WINDOW_MS,
};
pub use history::VersionPreview;
pub use engine::{SyncEngine, SyncOutcome, SyncOutcomeStatus, MAX_HEAD_CAS_ATTEMPTS};
pub use fake_remote::MemoryRemote;
pub use merge::*;
pub use progress::*;
pub use scope::*;
pub use protocol::*;
pub use remote::{HeadRef, RemoteError, RemoteErrorKind, SyncBackend, SyncRemote};
pub use s3::{S3Config, S3Remote};
pub use selfhost::{
    classify_selfhost_error, selfhost_health, selfhost_pair, selfhost_setup,
    selfhost_setup_with_code, HealthInfo, PairingCode, SelfHostConfig, SelfHostSetupFailure,
    SelfHostedRemote, SELFHOST_PROTOCOL,
};
pub use snapshot::*;
pub use state::*;
pub use webdav::{WebDavConfig, WebDavRemote};
