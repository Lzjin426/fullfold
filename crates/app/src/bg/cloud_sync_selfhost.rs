//! 自部署服务端后台操作：健康检查、一次性配对码、首次初始化与生成新配对码。
//!
//! 连接密钥（`qk_`）、配对码（`qp_`）与部署令牌只经内存与核心客户端流转，
//! 不写入非密文件、状态日志或错误文案；失败一律给出 `SyncBackend::SelfHosted`
//! 人话分类。

use fullfold_core::sync::{
    selfhost_health as core_selfhost_health, selfhost_pair as core_selfhost_pair,
    selfhost_setup_with_code, HealthInfo, PairingCode, RemoteError, RemoteErrorKind,
    SelfHostConfig, SelfHostSetupFailure, SelfHostedRemote, SyncBackend,
};

use super::cloud_sync::{load_secret_for, CloudSyncContext};
use super::cloud_sync_msgs::{CloudSyncJob, CloudSyncMsg};
use crate::state::cloud_sync::{
    load_connection, CloudBackendKind, CloudConnectionConfig, CloudSecret, CANCELLED_MESSAGE,
};

fn is_cancelled_result<T>(result: &Result<T, String>) -> bool {
    matches!(result, Err(message) if message == CANCELLED_MESSAGE)
}

/// 查询自部署服务健康状态（`GET /v1/health`，不写任何本地状态）。
pub fn selfhost_health(url: &str) -> Result<HealthInfo, String> {
    core_selfhost_health(url).map_err(|error| error.human_message_for(SyncBackend::SelfHosted))
}

/// 配对流程错误文案：区分过期码与无效/已用码，其余沿用自部署人话分类。
fn pair_error_text(error: &RemoteError) -> String {
    match &error.kind {
        RemoteErrorKind::Permission => "配对码已过期，请在已连接的电脑上重新生成。".to_string(),
        RemoteErrorKind::Auth => "配对码无效或已使用，请在已连接的电脑上重新生成。".to_string(),
        _ => error.human_message_for(SyncBackend::SelfHosted),
    }
}

/// 用一次性配对码换取连接密钥（仅返回给调用方写入系统凭据存储）。
pub fn selfhost_pair(url: &str, pairing_code: &str) -> Result<String, String> {
    core_selfhost_pair(url, pairing_code).map_err(|error| pair_error_text(&error))
}

/// 首次初始化错误文案：按服务端安全错误码精确区分令牌错误、已完成初始化与禁用。
fn setup_error_text(failure: &SelfHostSetupFailure) -> String {
    match failure.code.as_deref() {
        Some("already_initialized") => {
            "服务器已完成初始化，请直接连接或使用配对码登录。".to_string()
        }
        Some("forbidden") => "部署令牌不正确，请核对后重试。".to_string(),
        Some("setup_disabled") => "服务器未开启初始化功能，请确认部署配置。".to_string(),
        _ => match failure.error.kind {
            RemoteErrorKind::Server { status: 503 } => {
                "服务器未开启初始化功能，请确认部署配置。".to_string()
            }
            _ => failure.error.human_message_for(SyncBackend::SelfHosted),
        },
    }
}

/// 部署向导首次初始化自部署服务（`POST /v1/setup`）；部署令牌不落盘不保留。
pub fn selfhost_setup(url: &str, setup_token: &str) -> Result<String, String> {
    selfhost_setup_with_code(url, setup_token).map_err(|failure| setup_error_text(&failure))
}

/// 为当前已连接的自部署服务端生成一次性配对码（`POST /v1/pairing-codes`）。
pub fn create_pairing_code(ctx: &CloudSyncContext) -> Result<PairingCode, String> {
    if ctx.is_cancelled() {
        return Err(CANCELLED_MESSAGE.to_string());
    }
    let Some(connection) = load_connection(&ctx.config_dir, &ctx.library_id) else {
        return Err("尚未连接云同步。".to_string());
    };
    let CloudConnectionConfig::SelfHosted { endpoint, .. } = &connection else {
        return Err("当前连接不是自部署服务端，无法生成配对码。".to_string());
    };
    let secret = load_secret_for(ctx, &connection).map_err(|failure| failure.message)?;
    let CloudSecret::SelfHosted { connection_key } = secret else {
        return Err("凭据类型与连接方式不匹配，请重新填写。".to_string());
    };
    let remote = SelfHostedRemote::new(SelfHostConfig {
        url: endpoint.clone(),
        connection_key,
    })
    .map_err(|error| error.human_message_for(SyncBackend::SelfHosted))?;
    let result = remote
        .create_pairing_code()
        .map_err(|error| error.human_message_for(SyncBackend::SelfHosted));
    if ctx.is_cancelled() {
        return Err(CANCELLED_MESSAGE.to_string());
    }
    result
}

/// 显式读取当前自部署连接密钥（仅用户显式操作时调用，供复制/脱敏展示）。
pub fn reveal_connection_key(ctx: &CloudSyncContext) -> Result<String, String> {
    if ctx.is_cancelled() {
        return Err(CANCELLED_MESSAGE.to_string());
    }
    let Some(connection) = load_connection(&ctx.config_dir, &ctx.library_id) else {
        return Err("尚未连接云同步。".to_string());
    };
    if connection.kind() != CloudBackendKind::SelfHosted {
        return Err("当前连接不是自部署服务端。".to_string());
    }
    let secret = load_secret_for(ctx, &connection).map_err(|failure| failure.message)?;
    match secret {
        CloudSecret::SelfHosted { connection_key } => Ok(connection_key),
        _ => Err("当前连接不是自部署服务端。".to_string()),
    }
}

/// 执行一个自部署专属后台任务；取消时返回 `None`（丢弃回包）。
pub fn execute_selfhost_job(ctx: &CloudSyncContext, job: &CloudSyncJob) -> Option<CloudSyncMsg> {
    if ctx.is_cancelled() {
        return None;
    }
    let library_gen = job.target().library_gen;
    match job {
        CloudSyncJob::CloudSyncSelfHostedHealth { url, .. } => {
            let result = selfhost_health(url);
            if ctx.is_cancelled() || is_cancelled_result(&result) {
                return None;
            }
            Some(CloudSyncMsg::CloudSyncSelfHostedHealth {
                library_gen,
                url: url.clone(),
                result,
            })
        }
        CloudSyncJob::CloudSyncSelfHostedPair {
            url, pairing_code, ..
        } => {
            let result = selfhost_pair(url, pairing_code);
            if ctx.is_cancelled() || is_cancelled_result(&result) {
                return None;
            }
            Some(CloudSyncMsg::CloudSyncSelfHostedPair {
                library_gen,
                url: url.clone(),
                result,
            })
        }
        CloudSyncJob::CloudSyncSelfHostedSetup {
            url, setup_token, ..
        } => {
            let result = selfhost_setup(url, setup_token);
            if ctx.is_cancelled() || is_cancelled_result(&result) {
                return None;
            }
            Some(CloudSyncMsg::CloudSyncSelfHostedSetup {
                library_gen,
                url: url.clone(),
                result,
            })
        }
        CloudSyncJob::CloudSyncCreatePairingCode { .. } => {
            let result = create_pairing_code(ctx);
            if ctx.is_cancelled() || is_cancelled_result(&result) {
                return None;
            }
            Some(CloudSyncMsg::CloudSyncCreatePairingCode {
                library_gen,
                result,
            })
        }
        CloudSyncJob::CloudSyncRevealConnectionKey { .. } => {
            let result = reveal_connection_key(ctx);
            if ctx.is_cancelled() || is_cancelled_result(&result) {
                return None;
            }
            Some(CloudSyncMsg::CloudSyncRevealConnectionKey {
                library_gen,
                result,
            })
        }
        _ => None,
    }
}

/// 运行环境不可用时，为自部署专属任务生成对应失败回包。
pub fn selfhost_unavailable_msg(
    job: &CloudSyncJob,
    library_gen: u64,
    message: String,
) -> Option<CloudSyncMsg> {
    Some(match job {
        CloudSyncJob::CloudSyncSelfHostedHealth { url, .. } => {
            CloudSyncMsg::CloudSyncSelfHostedHealth {
                library_gen,
                url: url.clone(),
                result: Err(message),
            }
        }
        CloudSyncJob::CloudSyncSelfHostedPair { url, .. } => CloudSyncMsg::CloudSyncSelfHostedPair {
            library_gen,
            url: url.clone(),
            result: Err(message),
        },
        CloudSyncJob::CloudSyncSelfHostedSetup { url, .. } => {
            CloudSyncMsg::CloudSyncSelfHostedSetup {
                library_gen,
                url: url.clone(),
                result: Err(message),
            }
        }
        CloudSyncJob::CloudSyncCreatePairingCode { .. } => {
            CloudSyncMsg::CloudSyncCreatePairingCode {
                library_gen,
                result: Err(message),
            }
        }
        CloudSyncJob::CloudSyncRevealConnectionKey { .. } => {
            CloudSyncMsg::CloudSyncRevealConnectionKey {
                library_gen,
                result: Err(message),
            }
        }
        _ => return None,
    })
}
