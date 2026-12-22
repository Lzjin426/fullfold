//! 命令行错误与退出码。
//!
//! 退出码是对外契约（技能与 AI 依赖它判断失败类型）：
//! 0 成功；1 运行错误；2 用法错误；3 图库不可用；4 找不到；
//! 5 命令行已在设置中关闭；6 不支持。

use std::fmt;

/// 命令统一返回类型。
pub type Result<T> = std::result::Result<T, CliError>;

#[derive(Debug)]
pub enum CliError {
    /// 参数不合法。
    Usage(String),
    /// 设置里 `cli_enabled` 不是 true。
    Disabled,
    /// 设置里未开启「允许 Agent 写入资料库」（只读模式拒绝写命令）。
    WriteDisabled,
    /// 没有可用图库，或路径不是 Fullfold 图库。
    Library(String),
    /// 条目 / 文件夹不存在。
    NotFound(String),
    /// 能力不支持。
    Unsupported(String),
    /// 核心库错误。
    Core(fullfold_core::CoreError),
    /// 文件系统或序列化错误。
    Io(String),
}

impl CliError {
    /// 进程退出码。
    pub fn code(&self) -> i32 {
        match self {
            CliError::Usage(_) => 2,
            CliError::Library(_) => 3,
            CliError::NotFound(_) => 4,
            CliError::Disabled => 5,
            CliError::WriteDisabled => 5,
            CliError::Unsupported(_) => 6,
            CliError::Core(error) => match error {
                fullfold_core::CoreError::NotFound(_) => 4,
                fullfold_core::CoreError::Unsupported(_) => 6,
                _ => 1,
            },
            CliError::Io(_) => 1,
        }
    }

    /// 稳定的错误类型名，写进 `--json` 的 stderr。
    pub fn kind(&self) -> &'static str {
        match self {
            CliError::Usage(_) => "usage",
            CliError::Disabled => "cli_disabled",
            CliError::WriteDisabled => "cli_write_disabled",
            CliError::Library(_) => "library_unavailable",
            CliError::NotFound(_) => "not_found",
            CliError::Unsupported(_) => "unsupported",
            CliError::Core(error) => match error {
                fullfold_core::CoreError::NotFound(_) => "not_found",
                fullfold_core::CoreError::Unsupported(_) => "unsupported",
                fullfold_core::CoreError::Locked(_) => "locked",
                fullfold_core::CoreError::Corrupt(_) => "corrupt",
                fullfold_core::CoreError::Canceled => "canceled",
                fullfold_core::CoreError::Io(_) => "io",
            },
            CliError::Io(_) => "io",
        }
    }
}

impl fmt::Display for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CliError::Usage(message) => write!(f, "{message}"),
            CliError::Disabled => write!(
                f,
                "命令行工具已在设置中关闭，请在 Fullfold 设置中开启"
            ),
            CliError::WriteDisabled => write!(
                f,
                "Agent 写入资料库已在设置中关闭，请在 Fullfold 设置 → Agent 中开启「允许 Agent 写入资料库」"
            ),
            CliError::Library(message) => write!(f, "{message}"),
            CliError::NotFound(message) => write!(f, "{message}"),
            CliError::Unsupported(message) => write!(f, "{message}"),
            CliError::Core(error) => write!(f, "{error}"),
            CliError::Io(message) => write!(f, "{message}"),
        }
    }
}

impl From<fullfold_core::CoreError> for CliError {
    fn from(error: fullfold_core::CoreError) -> Self {
        CliError::Core(error)
    }
}

impl From<std::io::Error> for CliError {
    fn from(error: std::io::Error) -> Self {
        CliError::Io(error.to_string())
    }
}

impl From<serde_json::Error> for CliError {
    fn from(error: serde_json::Error) -> Self {
        CliError::Io(format!("JSON 序列化失败：{error}"))
    }
}
