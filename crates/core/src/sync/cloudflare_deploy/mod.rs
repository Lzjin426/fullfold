//! Cloudflare 一键自部署客户端（核心库）：验证令牌、幂等就绪 D1/R2、上传内嵌
//! Worker、等待就绪并完成首次初始化与连接校验。
//!
//! 设计约束：
//! - 只经 `crate::net` 的 Agent 访问网络：回环强制直连，非回环禁用自动重定向；
//!   非回环地址必须 HTTPS。
//! - API Token、SETUP_TOKEN 与 `qk_` 连接密钥不进入检查点、错误文案、`Debug`
//!   或进度日志；错误详情只保留状态码、错误码与非敏感资源名。
//! - 检查点 [`DeployCheckpoint`] 只记录公开资源标识（账号、子域、D1 uuid、R2 桶名、
//!   步骤完成位与未知字段），可安全持久化后用于续跑；续跑按名称复用资源，不重复
//!   创建 D1/R2，不重复携带 Durable Object 迁移。
//! - 暂停只在安全边界生效（步骤/子步骤之间与就绪轮询内）；暂停与错误均可通过
//!   [`cloudflare_deploy_resumable`] 取回最新检查点。

mod config;
mod http;
mod run;
mod worker_files;

use std::collections::hash_map::RandomState;
use std::fmt;
use std::hash::{BuildHasher, Hasher};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Cloudflare API 基址（实际请求路径拼接 `/client/v4`）。
pub const CLOUDFLARE_API_BASE: &str = "https://api.cloudflare.com";
/// 默认 Worker 脚本名。
pub const DEFAULT_WORKER_NAME: &str = "fullfold-cloud-sync";
/// 默认 D1 数据库名。
pub const DEFAULT_D1_NAME: &str = "fullfold-cloud-sync";
/// 默认自动生成的 workers.dev 子域前缀（后缀为 8 位随机 hex）。
pub const DEFAULT_WORKER_SUBDOMAIN_PREFIX: &str = "fullfold-sync";
/// 默认 Worker 兼容日期。
pub const DEFAULT_COMPATIBILITY_DATE: &str = "2026-12-01";
/// 默认可选 R2 存储桶名。
pub const DEFAULT_R2_BUCKET_NAME: &str = "fullfold-cloud-sync-objects";
/// 默认 DO 配额环境变量值（4 GiB，与 `wrangler.toml` 一致）。
pub const DEFAULT_QUOTA_DO_BYTES: &str = "4294967296";
/// 默认 R2 配额环境变量值（9 GiB，与 `wrangler.toml` 一致）。
pub const DEFAULT_QUOTA_R2_BYTES: &str = "9663676416";
/// Worker 就绪轮询总超时（毫秒）。
pub const READINESS_TIMEOUT_MS: u64 = 30_000;
/// 刚部署的同步服务（workers.dev）不可达时的人话提示：资源已创建，不应让用户误以为要重来。
pub const DEPLOY_SERVICE_UNREACHABLE_MESSAGE: &str = "无法连接刚部署的同步服务，请检查网络或代理能否访问 workers.dev 后重试；服务已创建，不会重复创建。";

/// 检查点中记录「Worker 迁移已应用」的扩展字段名（未知字段原样保留）。
const MIGRATIONS_APPLIED_KEY: &str = "worker_migrations_applied";
static ENTROPY_COUNTER: AtomicU64 = AtomicU64::new(0);

/// 一键部署配置；`Debug` 输出对 API 令牌脱敏。默认值取各公开常量。
#[derive(Clone, PartialEq, Eq)]
pub struct CloudflareDeployConfig {
    /// Cloudflare API 基址；默认 [`CLOUDFLARE_API_BASE`]，测试可传回环 HTTP stub。
    pub api_base: String,
    /// Cloudflare API Token（只经 Bearer 头发送；`Debug` 脱敏）。
    pub api_token: String,
    /// Worker 脚本名；默认 [`DEFAULT_WORKER_NAME`]。
    pub worker_name: String,
    /// D1 数据库名；默认 [`DEFAULT_D1_NAME`]。
    pub d1_name: String,
    /// 可选 R2 存储桶名；默认 [`DEFAULT_R2_BUCKET_NAME`]。
    pub r2_bucket_name: String,
    /// Worker 兼容日期；默认 [`DEFAULT_COMPATIBILITY_DATE`]。
    pub compatibility_date: String,
    /// 是否尝试启用 R2；`false` 直接回落 Blobs DO（默认 `true`）。
    pub enable_r2: bool,
}

impl Default for CloudflareDeployConfig {
    fn default() -> Self {
        Self {
            api_base: CLOUDFLARE_API_BASE.to_string(),
            api_token: String::new(),
            worker_name: DEFAULT_WORKER_NAME.to_string(),
            d1_name: DEFAULT_D1_NAME.to_string(),
            r2_bucket_name: DEFAULT_R2_BUCKET_NAME.to_string(),
            compatibility_date: DEFAULT_COMPATIBILITY_DATE.to_string(),
            enable_r2: true,
        }
    }
}

impl fmt::Debug for CloudflareDeployConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CloudflareDeployConfig")
            .field("api_base", &self.api_base)
            .field("api_token", &"<redacted>")
            .field("worker_name", &self.worker_name)
            .field("d1_name", &self.d1_name)
            .field("r2_bucket_name", &self.r2_bucket_name)
            .field("compatibility_date", &self.compatibility_date)
            .field("enable_r2", &self.enable_r2)
            .finish()
    }
}

/// Cloudflare 账号（来自 `GET /accounts`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudflareAccount {
    /// 账号 ID。
    pub id: String,
    /// 账号名称（仅展示）。
    pub name: String,
}

/// 可持久化的部署检查点（非密）：只含公开资源标识与步骤完成位，未知字段原样保留。
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeployCheckpoint {
    /// 检查点版本（当前固定为 1）。
    pub v: u32,
    /// 已确认的 Cloudflare 账号 ID。
    pub account_id: Option<String>,
    /// 账号展示名。
    pub account_name: Option<String>,
    /// workers.dev 子域（不含 `.workers.dev`）。
    pub subdomain: Option<String>,
    /// D1 数据库 uuid。
    pub d1_database_id: Option<String>,
    /// 已确认可用的 R2 桶名。
    pub r2_bucket: Option<String>,
    /// 是否已因 R2 不可用而回落 Blobs DO。
    pub r2_fallback: bool,
    /// Worker 脚本是否已成功上传。
    pub worker_uploaded: bool,
    /// workers.dev 子域是否已启用。
    pub worker_subdomain_enabled: bool,
    /// Worker 基址（生产为 `https://{worker}.{subdomain}.workers.dev`）。
    pub worker_url: Option<String>,
    /// D1 初始化迁移是否已完成。
    pub d1_migrated: bool,
    /// `/v1/setup` 与连接校验是否已全部完成（仅在拿到连接密钥后置位）。
    pub setup_done: bool,
    /// 最近更新时间（调用方传入的毫秒时间戳）。
    pub updated_ms: i64,
    /// 未知扩展字段（向前兼容，原样保留）。
    #[serde(flatten, default)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

/// 部署阶段（0=校验、1=准备资源、2=连接与初始化）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum DeployStep {
    /// 校验令牌与选择账号。
    Verify = 0,
    /// 子域、D1、迁移、R2 与 Worker 上传。
    Provision = 1,
    /// 等待就绪、首次初始化与连接校验。
    Connect = 2,
}

/// 部署错误分类（用于文案、重试决策与调用方分支）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeployErrorKind {
    /// API 令牌无效或缺少权限。
    TokenInvalid,
    /// 网络中断、连接拒绝或超时。
    Network,
    /// 刚部署的同步服务（workers.dev）经当前网络/代理不可达（资源已创建，可重试连接）。
    ServiceUnreachable,
    /// 在安全边界被暂停（可凭检查点续跑）。
    Paused,
    /// 已被取消。
    Cancelled,
    /// Cloudflare API 返回的非成功状态（3xx/4xx/5xx）。
    Api {
        /// HTTP 状态码。
        status: u16,
        /// Cloudflare 错误码（若响应提供）。
        code: Option<u32>,
    },
    /// 协议/响应格式异常（例如 `already_initialized`）。
    Protocol(String),
    /// 本地配置非法（令牌、地址、名称等）。
    InvalidConfig(String),
}

/// 部署错误；`detail` 已脱敏，绝不包含令牌、部署令牌或连接密钥。
#[derive(Clone, PartialEq, Eq)]
pub struct DeployError {
    /// 错误分类。
    pub kind: DeployErrorKind,
    /// 面向排查的中文细节（不含敏感信息）。
    pub detail: String,
}

impl DeployError {
    /// 构造错误（调用方不得把密钥或原始响应体放入 `detail`）。
    pub fn new(kind: DeployErrorKind, detail: impl Into<String>) -> Self {
        Self {
            kind,
            detail: detail.into(),
        }
    }

    /// 面向用户的中文人话文案（不含密钥与内部认证头）。
    pub fn human_message(&self) -> String {
        match &self.kind {
            DeployErrorKind::TokenInvalid => "令牌无效，请重新生成。".to_string(),
            DeployErrorKind::Network => "部署中断，请检查网络后重试。".to_string(),
            DeployErrorKind::ServiceUnreachable => DEPLOY_SERVICE_UNREACHABLE_MESSAGE.to_string(),
            DeployErrorKind::Paused => "部署已暂停，可稍后继续。".to_string(),
            DeployErrorKind::Cancelled => "部署已取消。".to_string(),
            DeployErrorKind::Api { status, code } => {
                let suffix = code
                    .map(|value| format!("，错误码 {value}"))
                    .unwrap_or_default();
                if self.retryable() {
                    format!("部署请求暂时失败（HTTP {status}{suffix}），请稍后重试。")
                } else {
                    format!("部署请求被拒绝（HTTP {status}{suffix}），请检查令牌权限与配置。")
                }
            }
            DeployErrorKind::Protocol(code) if code == "already_initialized" => {
                "服务已完成初始化，请使用已有连接密钥连接。".to_string()
            }
            DeployErrorKind::Protocol(code) if code == "connection_check_failed" => {
                "连接校验失败，请检查 Worker 状态后重试。".to_string()
            }
            DeployErrorKind::Protocol(code) if code == "setup_failed" => {
                "首次初始化失败，请检查 Worker 配置与部署令牌。".to_string()
            }
            DeployErrorKind::Protocol(message) => format!("部署协议异常：{message}"),
            DeployErrorKind::InvalidConfig(message) => message.clone(),
        }
    }

    /// 是否适合直接重试（网络、限流、3xx/5xx 与暂停）；令牌/配置/协议错误不可重试。
    pub fn retryable(&self) -> bool {
        match &self.kind {
            DeployErrorKind::Network | DeployErrorKind::ServiceUnreachable | DeployErrorKind::Paused => true,
            DeployErrorKind::TokenInvalid | DeployErrorKind::Cancelled => false,
            DeployErrorKind::Api { status, .. } => {
                matches!(status, 300..=399 | 408 | 429 | 500..=599)
            }
            DeployErrorKind::Protocol(_) | DeployErrorKind::InvalidConfig(_) => false,
        }
    }
}

impl fmt::Debug for DeployError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeployError")
            .field("kind", &self.kind)
            .field("detail", &self.detail)
            .finish()
    }
}

impl fmt::Display for DeployError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.human_message())
    }
}

impl std::error::Error for DeployError {}

/// 进度事件（`detail` 与可选的 Worker 地址/存储模式均不含密钥）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeployProgress {
    /// 当前阶段。
    pub step: DeployStep,
    /// 中文进度描述。
    pub detail: String,
    /// 已确定的 Worker 基址。
    pub worker_url: Option<String>,
    /// 已确定的存储模式（`r2` 或 `do`）。
    pub storage: Option<String>,
}

/// 部署控制：协作式暂停（安全边界消费一次）、取消与暂停确认。
#[derive(Debug, Default)]
pub struct DeployControl {
    pause_requested: AtomicBool,
    pause_ack: AtomicBool,
    cancel_requested: AtomicBool,
}

impl DeployControl {
    /// 新建未暂停/未取消的控制对象。
    pub fn new() -> Self {
        Self::default()
    }

    /// 请求在当前安全边界暂停（若已取消则无效）；暂停请求被边界消费后自动清除。
    pub fn request_pause(&self) {
        if !self.cancel_requested.load(Ordering::SeqCst) {
            self.pause_requested.store(true, Ordering::SeqCst);
        }
    }

    /// 请求取消（优先于暂停，取消后不可恢复当前次部署）。
    pub fn request_cancel(&self) {
        self.cancel_requested.store(true, Ordering::SeqCst);
        self.pause_requested.store(false, Ordering::SeqCst);
    }

    /// 是否有尚未被消费的暂停请求。
    pub fn is_paused(&self) -> bool {
        self.pause_requested.load(Ordering::SeqCst)
    }

    /// 是否已请求取消。
    pub fn is_cancelled(&self) -> bool {
        self.cancel_requested.load(Ordering::SeqCst)
    }

    /// 取走一次「暂停已被采纳」确认（调用方据此显示已暂停状态）。
    pub fn take_pause_ack(&self) -> bool {
        self.pause_ack.swap(false, Ordering::SeqCst)
    }

    fn take_pause_request(&self) -> bool {
        self.pause_requested.swap(false, Ordering::SeqCst)
    }

    fn mark_pause_ack(&self) {
        self.pause_ack.store(true, Ordering::SeqCst);
    }
}

/// 单次部署输入；`Debug` 对部署令牌脱敏。
#[derive(Clone, PartialEq, Eq)]
pub struct DeployOptions {
    /// 上次返回/保存的检查点（续跑时传入）。
    pub previous: Option<DeployCheckpoint>,
    /// 写入 Worker Secret `SETUP_TOKEN` 的高熵随机值（≥32 字节，`Debug` 脱敏）。
    pub setup_token: String,
    /// 当前时间（毫秒，用于检查点 `updated_ms`；≤0 时取系统时间）。
    pub now_ms: i64,
}

impl fmt::Debug for DeployOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeployOptions")
            .field("previous", &self.previous)
            .field("setup_token", &"<redacted>")
            .field("now_ms", &self.now_ms)
            .finish()
    }
}

/// 成功结果；`Debug` 对连接密钥脱敏。
#[derive(Clone, PartialEq, Eq)]
pub struct DeployOutcome {
    /// 最终检查点（`setup_done == true`）。
    pub checkpoint: DeployCheckpoint,
    /// Worker 基址（与检查点 `worker_url` 一致）。
    pub worker_url: String,
    /// 首次初始化返回的连接密钥 `qk_...`。
    pub connection_key: String,
    /// 实际存储模式（`r2` 或 `do`）。
    pub storage: String,
}

impl fmt::Debug for DeployOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeployOutcome")
            .field("checkpoint", &self.checkpoint)
            .field("worker_url", &self.worker_url)
            .field("connection_key", &"<redacted>")
            .field("storage", &self.storage)
            .finish()
    }
}

/// 失败/暂停/取消结果：错误 + 最新检查点，供调用方持久化后从断点续跑。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeployFailure {
    /// 分类错误（`Paused`/`Cancelled` 也走此处）。
    pub error: DeployError,
    /// 截至失败/暂停时的最新检查点。
    pub checkpoint: DeployCheckpoint,
}

impl DeployFailure {
    /// 只取错误（丢弃检查点）。
    pub fn into_error(self) -> DeployError {
        self.error
    }
}

/// 生成 ≥32 字节高熵随机 hex 字符串（64 位 hex），用作 Worker `SETUP_TOKEN`。
///
/// 混合系统时间纳秒、进程 ID、计数、`RandomState` 系统随机种子与栈地址，经
/// SHA-256 扩展输出；返回值只应写入 Secret 与请求体，不进入日志/检查点。
pub fn generate_setup_token() -> String {
    random_hex(32)
}

/// 生成 `bytes` 字节的随机 hex（2×bytes 个字符）。
pub(crate) fn random_hex(bytes: usize) -> String {
    let mut output = String::with_capacity(bytes * 2);
    let mut counter = 0u32;
    while output.len() < bytes * 2 {
        let mut hasher = Sha256::new();
        hasher.update(b"fullfold-cloudflare-deploy-entropy-v1");
        hasher.update((counter as u64).to_le_bytes());
        hasher.update(ENTROPY_COUNTER.fetch_add(1, Ordering::Relaxed).to_le_bytes());
        if let Ok(elapsed) = SystemTime::now().duration_since(UNIX_EPOCH) {
            hasher.update(elapsed.as_nanos().to_le_bytes());
        }
        hasher.update(std::process::id().to_le_bytes());
        for salt in 0..2u64 {
            let state = RandomState::new();
            let mut hasher_state = state.build_hasher();
            hasher_state.write_u64(counter as u64 ^ salt);
            hasher_state.write_u64(salt);
            hasher.update(hasher_state.finish().to_le_bytes());
        }
        let stack_probe = 0u8;
        hasher.update((&stack_probe as *const u8 as usize).to_le_bytes());
        let digest = hasher.finalize();
        for byte in digest.iter() {
            output.push_str(&format!("{byte:02x}"));
        }
        counter = counter.wrapping_add(1);
    }
    output.truncate(bytes * 2);
    output
}

/// 把文本中的密钥替换为 `<redacted>`（纵深防御，正常路径本就不构造含密钥文本）。
pub(crate) fn scrub_text(text: &str, secrets: &[String]) -> String {
    let mut output = text.to_string();
    for secret in secrets {
        if secret.is_empty() {
            continue;
        }
        if output.contains(secret.as_str()) {
            output = output.replace(secret.as_str(), "<redacted>");
        }
    }
    output
}

/// 对错误详情与协议/配置消息统一脱敏。
pub(crate) fn scrub_error(mut error: DeployError, secrets: &[String]) -> DeployError {
    error.detail = scrub_text(&error.detail, secrets);
    match &mut error.kind {
        DeployErrorKind::Protocol(message) | DeployErrorKind::InvalidConfig(message) => {
            *message = scrub_text(message, secrets);
        }
        _ => {}
    }
    error
}

/// 返回内嵌的 Worker 源模块表 `(模块路径, Content-Type, 原始字节)`，与仓库
/// `services/cloud-sync-worker/src/*.js` 及 `shared/protocol.json` 逐字节一致，供一致性回归校验。
/// 实际上传时由内部打包把 `shared/protocol.json` 内联进 `src/constants.js` 并跳过独立 JSON 模块。
pub fn embedded_worker_modules() -> Vec<(&'static str, &'static str, &'static [u8])> {
    worker_files::WORKER_MODULES
        .iter()
        .map(|module| (module.name, module.content_type, module.bytes))
        .collect()
}

/// 一键部署（丢弃失败/暂停时的最新检查点）。
///
/// 若需要在暂停、取消或失败后持久化最新检查点以续跑，请使用
/// [`cloudflare_deploy_resumable`]。
pub fn cloudflare_deploy(
    config: &CloudflareDeployConfig,
    options: &DeployOptions,
    control: &DeployControl,
    on_progress: &mut dyn FnMut(DeployProgress),
) -> Result<DeployOutcome, DeployError> {
    cloudflare_deploy_resumable(config, options, control, on_progress).map_err(DeployFailure::into_error)
}

/// 一键部署（可续跑）：失败、暂停或取消时返回 [`DeployFailure`]（错误 + 最新检查点）。
///
/// 调用方把 `failure.checkpoint` 持久化后，在下次调用时作为 `options.previous`
/// 传入即可跳过已完成步骤；`Paused` 需先让控制对象解除暂停（边界已消费一次暂停
/// 请求，可直接复用同一 [`DeployControl`] 或新建）。
pub fn cloudflare_deploy_resumable(
    config: &CloudflareDeployConfig,
    options: &DeployOptions,
    control: &DeployControl,
    on_progress: &mut dyn FnMut(DeployProgress),
) -> Result<DeployOutcome, DeployFailure> {
    run::execute(config, options, control, on_progress)
}

/// 检查点扩展字段：是否已成功向 Worker 应用过 Durable Object 迁移。
pub(crate) fn migrations_applied_marker(checkpoint: &DeployCheckpoint) -> bool {
    checkpoint.worker_uploaded
        || checkpoint
            .extra
            .get(MIGRATIONS_APPLIED_KEY)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
}

/// 记录「Worker 迁移已应用」到检查点扩展字段。
pub(crate) fn mark_migrations_applied(checkpoint: &mut DeployCheckpoint) {
    checkpoint.extra.insert(
        MIGRATIONS_APPLIED_KEY.to_string(),
        serde_json::Value::Bool(true),
    );
}
