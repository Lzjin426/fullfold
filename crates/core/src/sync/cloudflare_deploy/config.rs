//! 配置校验与错误/账号映射辅助（部署编排与测试共用的纯逻辑）。

use serde_json::Value;

use super::http;
use super::{
    CloudflareAccount, CloudflareDeployConfig, DeployError, DeployErrorKind, DeployOptions,
    DEPLOY_SERVICE_UNREACHABLE_MESSAGE,
};
use crate::sync::remote::{RemoteError, RemoteErrorKind, SyncBackend};
use crate::sync::selfhost::SelfHostSetupFailure;

/// 通过校验并归一化的配置。
pub(super) struct ValidatedConfig {
    pub(super) api_base: String,
    pub(super) api_token: String,
    pub(super) worker_name: String,
    pub(super) d1_name: String,
    pub(super) r2_bucket_name: String,
    pub(super) compatibility_date: String,
    pub(super) enable_r2: bool,
    pub(super) setup_token: String,
}

pub(super) fn invalid_config(message: impl Into<String>) -> DeployError {
    let message = message.into();
    DeployError::new(DeployErrorKind::InvalidConfig(message.clone()), message)
}

pub(super) fn protocol_error(detail: impl Into<String>) -> DeployError {
    let detail = detail.into();
    DeployError::new(DeployErrorKind::Protocol(detail.clone()), detail)
}

pub(super) fn validate(
    config: &CloudflareDeployConfig,
    options: &DeployOptions,
) -> Result<ValidatedConfig, DeployError> {
    let api_base = http::normalize_api_base(&config.api_base).map_err(invalid_config)?;
    let api_token = http::validate_secret_text(&config.api_token).map_err(|_| {
        invalid_config("请填写有效的 Cloudflare API 令牌（不能为空或包含空白/控制字符）。")
    })?;
    let setup_token = http::validate_secret_text(&options.setup_token).map_err(|_| {
        invalid_config("部署令牌不能为空或包含空白/控制字符。")
    })?;
    let worker_name = config.worker_name.trim().to_string();
    if !http::is_valid_host_label(&worker_name) {
        return Err(invalid_config(
            "Worker 名称只能包含字母、数字和连字符，且不能以连字符开头或结尾。",
        ));
    }
    let d1_name = config.d1_name.trim().to_string();
    if !http::is_safe_name(&d1_name) {
        return Err(invalid_config(
            "D1 数据库名称只能包含字母、数字、连字符、下划线和点。",
        ));
    }
    let r2_bucket_name = config.r2_bucket_name.trim().to_string();
    if config.enable_r2 && !http::is_safe_name(&r2_bucket_name) {
        return Err(invalid_config(
            "R2 存储桶名称只能包含字母、数字、连字符、下划线和点。",
        ));
    }
    let compatibility_date = config.compatibility_date.trim().to_string();
    if compatibility_date.is_empty()
        || !compatibility_date
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'-')
    {
        return Err(invalid_config("Worker 兼容日期格式非法（应为 YYYY-MM-DD）。"));
    }
    Ok(ValidatedConfig {
        api_base,
        api_token,
        worker_name,
        d1_name,
        r2_bucket_name,
        compatibility_date,
        enable_r2: config.enable_r2,
        setup_token,
    })
}

pub(super) fn valid_subdomain(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 253
        && value.split('.').all(http::is_valid_host_label)
}

pub(super) fn extract_worker_url(
    result: &Value,
    worker_name: &str,
    subdomain: &str,
) -> Result<String, DeployError> {
    if let Some(raw) = http::string_field(result, "url")
        .or_else(|| http::string_field(result, "worker_url"))
    {
        return http::normalize_worker_url(raw).map_err(invalid_config);
    }
    Ok(format!("https://{worker_name}.{subdomain}.workers.dev"))
}

pub(super) fn select_account(
    accounts: &[CloudflareAccount],
    previous: Option<&str>,
) -> Result<CloudflareAccount, DeployError> {
    if accounts.is_empty() {
        return Err(invalid_config(
            "没有可用的 Cloudflare 账号，请确认 API 令牌拥有账号读取权限。",
        ));
    }
    if let Some(previous_id) = previous {
        if let Some(found) = accounts.iter().find(|account| account.id == previous_id) {
            return Ok(found.clone());
        }
    }
    let mut sorted = accounts.to_vec();
    sorted.sort_by(|left, right| left.id.cmp(&right.id));
    Ok(sorted[0].clone())
}

pub(super) fn worker_enabled_hint(result: &Value) -> bool {
    result.get("workers_dev").and_then(Value::as_bool) == Some(true)
        || result
            .get("subdomain")
            .and_then(|subdomain| subdomain.get("enabled"))
            .and_then(Value::as_bool)
            == Some(true)
        || result.get("subdomain_enabled").and_then(Value::as_bool) == Some(true)
}

pub(super) fn map_setup_failure(failure: SelfHostSetupFailure) -> DeployError {
    match failure.code.as_deref() {
        Some("already_initialized") => DeployError::new(
            DeployErrorKind::Protocol("already_initialized".to_string()),
            "服务已完成初始化（already_initialized），请使用已有连接密钥连接。",
        ),
        Some("forbidden") => DeployError::new(
            DeployErrorKind::TokenInvalid,
            "部署令牌被服务端拒绝（forbidden），请重新生成 SETUP_TOKEN。",
        ),
        Some("setup_disabled") => DeployError::new(
            DeployErrorKind::Api {
                status: 503,
                code: None,
            },
            "服务端未启用部署令牌（setup_disabled），请检查 Worker 的 SETUP_TOKEN 环境变量。",
        ),
        code => map_setup_remote_error(failure.error, code),
    }
}

pub(super) fn map_setup_remote_error(error: RemoteError, code: Option<&str>) -> DeployError {
    match error.kind {
        RemoteErrorKind::Network | RemoteErrorKind::Io(_) => DeployError::new(
            DeployErrorKind::ServiceUnreachable,
            DEPLOY_SERVICE_UNREACHABLE_MESSAGE,
        ),
        RemoteErrorKind::Auth | RemoteErrorKind::Permission => DeployError::new(
            DeployErrorKind::TokenInvalid,
            "部署令牌被服务端拒绝。",
        ),
        RemoteErrorKind::RateLimited { .. } => DeployError::new(
            DeployErrorKind::Api {
                status: 429,
                code: None,
            },
            "首次初始化请求被限流。",
        ),
        RemoteErrorKind::Server { status } => DeployError::new(
            DeployErrorKind::Api {
                status,
                code: None,
            },
            format!("首次初始化接口暂时不可用（HTTP {status}）。"),
        ),
        RemoteErrorKind::QuotaExceeded => DeployError::new(
            DeployErrorKind::Api {
                status: 507,
                code: None,
            },
            "首次初始化接口返回配额不足（HTTP 507）。",
        ),
        RemoteErrorKind::Protocol(message) => {
            let detail = match code {
                Some(code) => format!("首次初始化响应异常（{code}）。"),
                None => format!("首次初始化响应异常：{message}"),
            };
            DeployError::new(DeployErrorKind::Protocol("setup_failed".to_string()), detail)
        }
        RemoteErrorKind::Config(message) => invalid_config(message),
        RemoteErrorKind::Conflict { .. } => DeployError::new(
            DeployErrorKind::Protocol("setup_failed".to_string()),
            "首次初始化接口返回状态冲突。",
        ),
        RemoteErrorKind::BucketNotFound => DeployError::new(
            DeployErrorKind::Api {
                status: 404,
                code: None,
            },
            "首次初始化接口返回 404。",
        ),
        RemoteErrorKind::ClockSkew | RemoteErrorKind::Cancelled | RemoteErrorKind::Unsupported => {
            DeployError::new(
                DeployErrorKind::Protocol("setup_failed".to_string()),
                "首次初始化失败。",
            )
        }
    }
}

pub(super) fn map_connect_error(error: &RemoteError) -> DeployError {
    match &error.kind {
        RemoteErrorKind::Network | RemoteErrorKind::Io(_) => DeployError::new(
            DeployErrorKind::ServiceUnreachable,
            DEPLOY_SERVICE_UNREACHABLE_MESSAGE,
        ),
        RemoteErrorKind::Config(message) => invalid_config(message.clone()),
        _ => DeployError::new(
            DeployErrorKind::Protocol("connection_check_failed".to_string()),
            format!("连接校验未通过：{}", error.human_message_for(SyncBackend::SelfHosted)),
        ),
    }
}
