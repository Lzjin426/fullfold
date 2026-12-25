//! 远端存储抽象：`SyncRemote` trait、头部引用与面向用户的错误模型。
//!
//! 所有同步后端（S3 SigV4、内存假服务端、未来其它对象存储）实现同一组原子语义：
//! `put_head` 必须做到「当前 head 等于 expected 时才能写入 new」，不支持条件写的
//! 后端也必须写后回读校验，绝不允许静默覆盖其他设备的更新。

use std::fmt;
use std::time::Duration;

use crate::sync::protocol::{Head, ObjectKey};

/// 远端 catalog 清单快照：规范 manifest 原始字节与 etag（约定为 `sha256(bytes)`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogManifestRemote {
    /// 规范 manifest 原始字节（紧凑 JSON、字段序固定）。
    pub manifest_bytes: Vec<u8>,
    /// 清单版本令牌（`sha256_hex(manifest_bytes)`，或服务端返回的等价 etag）。
    pub etag: String,
}

/// `put_catalog_manifest` 的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogPutOutcome {
    /// 已写入，返回服务端确认的 etag。
    Stored {
        /// 清单 etag（用于下次 CAS）。
        etag: String,
    },
    /// 条件写冲突（Worker `409 conflict`）；尽量附带回读到的当前远端清单。
    Conflict {
        /// 当前远端 manifest；不存在或无法解析为 `None`。
        current: Option<CatalogManifestRemote>,
        /// 当前远端 etag（未知为 `None`）。
        etag: Option<String>,
    },
}

/// 头部快照与服务端版本令牌。
#[derive(Clone, PartialEq, Eq)]
pub struct HeadRef {
    /// 头部内容。
    pub head: Head,
    /// 服务端 ETag/版本标识，用于条件写；`None` 表示后端未提供。
    pub token: Option<String>,
}

impl fmt::Debug for HeadRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // token 是服务端版本凭据，调试输出只显示是否存在，避免整串外泄。
        struct RedactedToken(bool);
        impl fmt::Debug for RedactedToken {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                if self.0 {
                    f.write_str("Some(\"<redacted>\")")
                } else {
                    f.write_str("None")
                }
            }
        }
        f.debug_struct("HeadRef")
            .field("head", &self.head)
            .field("token", &RedactedToken(self.token.is_some()))
            .finish()
    }
}

/// 远端错误分类；用于重试决策、用户文案与测试断言。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteErrorKind {
    /// 密钥、密码或签名校验失败。
    Auth,
    /// 存储桶不存在。
    BucketNotFound,
    /// 身份有效但没有读写权限。
    Permission,
    /// 地址不可达、超时或断网。
    Network,
    /// 服务端限流（429/503/SlowDown）。
    RateLimited {
        /// 服务端 `Retry-After` 建议等待时长。
        retry_after: Option<Duration>,
    },
    /// 云端配额已满（507/QuotaExceeded）。
    QuotaExceeded,
    /// 头部条件写失败，远端已被其他设备更新。
    Conflict {
        /// 重新读取到的当前头部（读取失败时为 `None`）。
        current: Option<HeadRef>,
    },
    /// 服务端 5xx 故障。
    Server {
        /// HTTP 状态码。
        status: u16,
    },
    /// 协议对象或响应格式异常。
    Protocol(String),
    /// 本地读写或响应读取失败。
    Io(String),
    /// 同步配置本身无效（Endpoint、存储桶名、凭证缺失等）。
    Config(String),
    /// 本机时钟与服务端偏差过大（RequestTimeTooSkewed）。
    ClockSkew,
    /// 当前服务端不支持该可选能力（如旧 Worker 无 `/v1/catalog`）。
    Unsupported,
    /// 本次同步已被本机取消（切库/退出/断开连接），不是远端故障。
    Cancelled,
}

/// 同步后端类型；用于按后端选择 [`RemoteError::human_message_for`] 的人话文案。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncBackend {
    /// S3 兼容对象存储。
    S3,
    /// WebDAV（坚果云 / Nextcloud / 群晖等）。
    WebDav,
    /// 自建中转（后续里程碑）。
    SelfHosted,
}

/// 远端操作错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteError {
    /// 错误分类。
    pub kind: RemoteErrorKind,
}

impl RemoteError {
    /// 以分类构造错误。
    pub fn new(kind: RemoteErrorKind) -> Self {
        Self { kind }
    }

    /// 快捷构造协议错误。
    pub fn protocol(message: impl Into<String>) -> Self {
        Self::new(RemoteErrorKind::Protocol(message.into()))
    }

    /// 快捷构造本地 IO 错误。
    pub fn io(message: impl Into<String>) -> Self {
        Self::new(RemoteErrorKind::Io(message.into()))
    }

    /// 面向用户的中文人话文案；不包含任何密钥、令牌或内部认证头。
    pub fn human_message(&self) -> String {
        match &self.kind {
            RemoteErrorKind::Auth => "密钥不对，请核对 Access Key ID 和 Secret Key。".to_string(),
            RemoteErrorKind::BucketNotFound => "找不到存储桶，请核对名称和区域。".to_string(),
            RemoteErrorKind::Permission => "无法写入，请检查存储桶权限。".to_string(),
            RemoteErrorKind::Network => "网络不通，请检查 Endpoint 地址。".to_string(),
            RemoteErrorKind::RateLimited { retry_after } => match retry_after {
                Some(delay) => {
                    format!("云端服务暂时限流，请在 {} 秒后重试。", delay.as_secs().max(1))
                }
                None => "云端服务暂时限流，请稍后重试。".to_string(),
            },
            RemoteErrorKind::QuotaExceeded => "云端存储空间已满，请清理云端数据后重试。".to_string(),
            RemoteErrorKind::Conflict { .. } => {
                "云端数据已被其他设备更新，请重新同步。".to_string()
            }
            RemoteErrorKind::Server { status } => {
                format!("云端服务暂时不可用（HTTP {status}），请稍后重试。")
            }
            RemoteErrorKind::Protocol(message) => format!("云端协议异常：{message}"),
            RemoteErrorKind::Io(message) => format!("读写数据失败：{message}"),
            RemoteErrorKind::Config(message) => message.clone(),
            RemoteErrorKind::ClockSkew => {
                "本机时间与服务器相差过大，请校准系统时间后重试。".to_string()
            }
            RemoteErrorKind::Unsupported => "该同步服务端不支持手机只读目录。".to_string(),
            RemoteErrorKind::Cancelled => "同步已取消。".to_string(),
        }
    }

    /// 按后端返回面向用户的中文人话文案；不包含任何密钥、令牌或内部认证头。
    ///
    /// [`SyncBackend::S3`] 与 [`Self::human_message`] 完全等价；WebDAV 使用账号/
    /// 应用密码、目录写入权限与服务器地址等专属文案；自建中转使用连接密钥与
    /// 配对码占位文案。
    pub fn human_message_for(&self, backend: SyncBackend) -> String {
        match backend {
            SyncBackend::S3 => self.human_message(),
            SyncBackend::WebDav => match &self.kind {
                RemoteErrorKind::Auth => "认证失败，请核对账号和应用密码。".to_string(),
                RemoteErrorKind::BucketNotFound => {
                    "找不到同步目录，请检查 WebDAV 地址并确认目录可用。".to_string()
                }
                RemoteErrorKind::Permission => "没有写入权限，请换一个目录。".to_string(),
                RemoteErrorKind::Network => "地址不可达，请检查 WebDAV 地址。".to_string(),
                RemoteErrorKind::RateLimited { .. } => {
                    "请求过于频繁，请稍后再试。".to_string()
                }
                RemoteErrorKind::QuotaExceeded => {
                    "存储空间已满，释放一些空间后再试。".to_string()
                }
                RemoteErrorKind::Conflict { .. } => {
                    "云端数据已被其他设备更新，请重新同步。".to_string()
                }
                RemoteErrorKind::Server { status } => {
                    format!("WebDAV 服务暂时不可用（HTTP {status}），请稍后重试。")
                }
                RemoteErrorKind::Protocol(message) => format!("云端协议异常：{message}"),
                RemoteErrorKind::Io(message) => format!("读写数据失败：{message}"),
                RemoteErrorKind::Config(message) => message.clone(),
                RemoteErrorKind::ClockSkew => {
                    "本机时间与服务器相差过大，请校准系统时间后重试。".to_string()
                }
                RemoteErrorKind::Unsupported => "该同步服务端不支持手机只读目录。".to_string(),
                RemoteErrorKind::Cancelled => "同步已取消。".to_string(),
            },
            SyncBackend::SelfHosted => match &self.kind {
                RemoteErrorKind::Auth => "连接密钥无效，请重新复制。".to_string(),
                RemoteErrorKind::BucketNotFound => "无法访问服务器，请检查地址。".to_string(),
                RemoteErrorKind::Permission => {
                    "配对码已过期，请在已连接的电脑上重新生成。".to_string()
                }
                RemoteErrorKind::Network => "无法访问服务器，请检查地址。".to_string(),
                RemoteErrorKind::RateLimited { .. } => {
                    "请求过于频繁，请稍后再试。".to_string()
                }
                RemoteErrorKind::QuotaExceeded => {
                    "服务器存储空间不足，请清理后重试。".to_string()
                }
                RemoteErrorKind::Conflict { .. } => {
                    "数据已被其他设备更新，请重新同步。".to_string()
                }
                RemoteErrorKind::Server { status } => {
                    format!("服务器暂时不可用（HTTP {status}），请稍后重试。")
                }
                RemoteErrorKind::Protocol(message) => format!("服务器响应异常：{message}"),
                RemoteErrorKind::Io(message) => format!("读写数据失败：{message}"),
                RemoteErrorKind::Config(message) => message.clone(),
                RemoteErrorKind::ClockSkew => {
                    "本机时间与服务器相差过大，请校准系统时间后重试。".to_string()
                }
                RemoteErrorKind::Unsupported => "该同步服务端不支持手机只读目录。".to_string(),
                RemoteErrorKind::Cancelled => "同步已取消。".to_string(),
            },
        }
    }

    /// 是否值得原样重试（网络抖动、限流、5xx 或头部冲突后重读）。
    pub fn is_retryable(&self) -> bool {
        match &self.kind {
            RemoteErrorKind::Network
            | RemoteErrorKind::RateLimited { .. }
            | RemoteErrorKind::Conflict { .. } => true,
            RemoteErrorKind::Server { status } => *status >= 500 && *status <= 599,
            _ => false,
        }
    }

    /// 服务端建议的重试等待时长（仅限流响应会提供）。
    pub fn retry_after(&self) -> Option<Duration> {
        match &self.kind {
            RemoteErrorKind::RateLimited { retry_after } => *retry_after,
            _ => None,
        }
    }
}

impl fmt::Display for RemoteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.human_message())
    }
}

impl std::error::Error for RemoteError {}

/// 远端对象存储最小接口。
///
/// 对象键不可变且按内容寻址；只有 `head.json` 可变，且只能通过 [`Self::put_head`]
/// 的条件写更新。
pub trait SyncRemote: Send + Sync {
    /// 本机是否已请求取消当前同步（包装适配器覆写；默认永不取消）。
    fn is_cancelled(&self) -> bool {
        false
    }

    /// 本机是否已请求暂停当前同步（包装适配器覆写；默认永不暂停）。
    ///
    /// 暂停与取消相互独立：暂停在对象/分块安全边界停下并保留续传进度，
    /// 取消（切库/断开/退出）走原有立即中止语义。
    fn is_paused(&self) -> bool {
        false
    }

    /// 校验配置、凭证与读写权限；失败时返回能区分密钥/桶名/权限/网络的人话错误。
    ///
    /// 桌面完整权限流程使用本方法（可能写入并清理探针对象）；只读场景请用
    /// [`Self::test_connection_readonly`]。
    fn test_connection(&self) -> Result<(), RemoteError>;

    /// 只读连接探测：只发读取类请求（列出约束范围、读取 `head.json` 或健康检查），
    /// 绝不写入、删除、建目录或建桶；供手机端与桌面只读模式使用。
    ///
    /// 默认实现不发起任何请求并返回协议错误，避免未覆写的后端意外触达写路径。
    fn test_connection_readonly(&self) -> Result<(), RemoteError> {
        Err(RemoteError::protocol("该同步后端未实现只读连接探测"))
    }

    /// 读取当前头部；远端尚无 `head.json` 返回 `Ok(None)`。
    fn get_head(&self) -> Result<Option<HeadRef>, RemoteError>;

    /// 条件写头部：当前头部必须等于 `expected` 才写入 `new`。
    ///
    /// `expected = None` 表示仅当远端尚无头部时创建；远端已变化时返回
    /// [`RemoteErrorKind::Conflict`] 并尽量携带最新头部。
    fn put_head(&self, expected: Option<&HeadRef>, new: &Head) -> Result<HeadRef, RemoteError>;

    /// 判断不可变对象是否存在。
    fn object_exists(&self, key: &ObjectKey) -> Result<bool, RemoteError>;

    /// 读取不可变对象；不存在返回 `Ok(None)`；读回内容必须与键哈希一致。
    fn get_object(&self, key: &ObjectKey) -> Result<Option<Vec<u8>>, RemoteError>;

    /// 上传不可变对象（幂等）；上传前校验键哈希与内容一致。
    fn put_object(&self, key: &ObjectKey, bytes: &[u8]) -> Result<(), RemoteError>;

    /// 删除不可变对象；对象不存在视为成功。
    fn delete_object(&self, key: &ObjectKey) -> Result<(), RemoteError>;

    /// 读取 catalog manifest：不存在返回 `Ok(None)`；旧 Worker 无此路由返回
    /// [`RemoteErrorKind::Unsupported`]。
    ///
    /// 默认实现返回 `Unsupported`，供既有测试远端与未实现该可选能力的包装器复用。
    fn get_catalog_manifest(&self) -> Result<Option<CatalogManifestRemote>, RemoteError> {
        Err(RemoteError::new(RemoteErrorKind::Unsupported))
    }

    /// catalog manifest/分片应写入的 `library_id`。
    ///
    /// 默认返回本地图库 id（S3/WebDAV 等读写同一库）；自部署 Worker 覆写为服务端
    /// 签发的服务端 `library_id`（`GET /v1/library`，与 `/v1/mobile/pair` 返回一致）。
    /// 旧 Worker 无该路由返回 [`RemoteErrorKind::Unsupported`]，桌面据此跳过 catalog。
    fn catalog_library_id(&self, local_library_id: &str) -> Result<String, RemoteError> {
        Ok(local_library_id.to_string())
    }

    /// catalog 增量状态的远端身份指纹（稳定、**不含密钥/口令**）；用于换远端时重置缓存。
    ///
    /// 默认返回空串（不参与指纹比较，保持旧行为）。
    fn catalog_remote_fingerprint(&self) -> String {
        String::new()
    }

    /// 发布 catalog manifest；`expected_etag = None` 表示首次写入。
    ///
    /// Worker 走 CAS 并在冲突时返回 [`CatalogPutOutcome::Conflict`]；S3/WebDAV 覆盖写后
    /// 回读校验。旧 Worker 返回 [`RemoteErrorKind::Unsupported`]。默认实现同上。
    fn put_catalog_manifest(
        &self,
        manifest_bytes: &[u8],
        expected_etag: Option<&str>,
    ) -> Result<CatalogPutOutcome, RemoteError> {
        let _ = (manifest_bytes, expected_etag);
        Err(RemoteError::new(RemoteErrorKind::Unsupported))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::protocol::sha256_hex;

    #[test]
    fn human_messages_cover_required_wording() {
        assert_eq!(
            RemoteError::new(RemoteErrorKind::Auth).human_message(),
            "密钥不对，请核对 Access Key ID 和 Secret Key。"
        );
        assert_eq!(
            RemoteError::new(RemoteErrorKind::BucketNotFound).human_message(),
            "找不到存储桶，请核对名称和区域。"
        );
        assert_eq!(
            RemoteError::new(RemoteErrorKind::Network).human_message(),
            "网络不通，请检查 Endpoint 地址。"
        );
        assert_eq!(
            RemoteError::new(RemoteErrorKind::Permission).human_message(),
            "无法写入，请检查存储桶权限。"
        );
    }

    #[test]
    fn retryability_and_retry_after() {
        let limited = RemoteError::new(RemoteErrorKind::RateLimited {
            retry_after: Some(Duration::from_secs(7)),
        });
        assert!(limited.is_retryable());
        assert_eq!(limited.retry_after(), Some(Duration::from_secs(7)));
        assert!(RemoteError::new(RemoteErrorKind::Server { status: 503 }).is_retryable());
        assert!(!RemoteError::new(RemoteErrorKind::Server { status: 400 }).is_retryable());
        assert!(RemoteError::new(RemoteErrorKind::Conflict { current: None }).is_retryable());
        assert!(!RemoteError::new(RemoteErrorKind::Auth).is_retryable());
        assert!(!RemoteError::new(RemoteErrorKind::QuotaExceeded).is_retryable());
    }

    #[test]
    fn head_ref_debug_redacts_token() {
        let head = Head::new(
            1,
            sha256_hex(b"tree"),
            "head-1",
            1_700_000_000_000,
            "alice-device",
        );
        let head_ref = HeadRef {
            head,
            token: Some("super-secret-etag-value".to_string()),
        };
        let rendered = format!("{head_ref:?}");
        assert!(!rendered.contains("super-secret-etag-value"));
        assert!(rendered.contains("redacted"));
    }
}
