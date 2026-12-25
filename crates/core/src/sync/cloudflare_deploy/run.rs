//! 部署编排：校验 → 准备资源 → 连接初始化，按检查点幂等续跑。

use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::config::{
    extract_worker_url, invalid_config, map_connect_error, map_setup_failure, protocol_error,
    select_account, valid_subdomain, validate, worker_enabled_hint, ValidatedConfig,
};
use super::http::{self, CfEnvelope, HttpResponse, MultipartPart};
use super::worker_files::{self, WORKER_MAIN_MODULE};
use super::{
    mark_migrations_applied, migrations_applied_marker, random_hex, scrub_error,
    CloudflareAccount, CloudflareDeployConfig, DeployCheckpoint, DeployControl, DeployError,
    DeployErrorKind,
    DeployFailure, DeployOptions, DeployOutcome, DeployProgress, DeployStep,
    DEFAULT_QUOTA_DO_BYTES, DEFAULT_QUOTA_R2_BYTES, DEFAULT_WORKER_SUBDOMAIN_PREFIX,
    DEPLOY_SERVICE_UNREACHABLE_MESSAGE, READINESS_TIMEOUT_MS,
};
use crate::sync::remote::{RemoteError, RemoteErrorKind, SyncRemote};
use crate::sync::selfhost::{
    selfhost_setup_with_code, SelfHostConfig, SelfHostSetupFailure, SelfHostedRemote,
};

const WORKER_SERVICE: &str = "fullfold-cloud-sync";
const WORKER_PROTOCOL: &str = "fullfold-sync/1";
const MAX_LIST_PAGES: u32 = 20;
/// connect 段传播重试退避（setup / test_connection 各自有界）：最多 6 次尝试（含首次），
/// 退避合计约 11.5s。
const CONNECT_RETRY_DELAYS_MS: [u64; 5] = [500, 1000, 2000, 3000, 5000];
/// 传播瞬态（404/408、5xx、限流）最多退避重试 5 次（共 6 次尝试）。
const MAX_PROPAGATION_RETRIES: usize = CONNECT_RETRY_DELAYS_MS.len();
/// 网络不可达（经坏代理/断网时单请求已等满超时）最多额外重试 1 次，避免盲目重试拖长总耗时。
const MAX_NETWORK_RETRIES: usize = 1;

/// 有界传播重试的终态失败：耗尽后原样返回最后一次错误，或取消中断。
enum RetryError<E> {
    Exhausted(E),
    Interrupted(DeployError),
}

/// 仅非 JSON 的 HTTP 404/408 属于传播瞬态：`classify_error_kind` 对无错误码响应
/// 生成的 Protocol 文案恰好是 `HTTP {status}`（带错误码的 JSON 错误是 `HTTP {status}（code）`）。
fn is_propagation_protocol_status(text: &str) -> bool {
    text == "HTTP 404" || text == "HTTP 408"
}

/// setup 瞬态传播错误：Network、Server 5xx、RateLimited、非 JSON 404/408；
/// JSON 4xx（Auth/Permission/Config/already_initialized/forbidden 等）一律不重试。
fn is_transient_setup_failure(failure: &SelfHostSetupFailure) -> bool {
    match &failure.error.kind {
        RemoteErrorKind::Network => true,
        RemoteErrorKind::Server { status } => (500..=599).contains(status),
        RemoteErrorKind::RateLimited { .. } => true,
        RemoteErrorKind::Protocol(text) => {
            failure.code.is_none() && is_propagation_protocol_status(text)
        }
        _ => false,
    }
}

/// test_connection 瞬态传播错误：Network、Server 5xx、RateLimited、非 JSON 404/408；
/// Auth/Permission/Config/其它 Protocol 不重试。
fn is_transient_connection_error(error: &RemoteError) -> bool {
    match &error.kind {
        RemoteErrorKind::Network => true,
        RemoteErrorKind::Server { status } => (500..=599).contains(status),
        RemoteErrorKind::RateLimited { .. } => true,
        RemoteErrorKind::Protocol(text) => is_propagation_protocol_status(text),
        _ => false,
    }
}

/// 瞬态错误对应的额外重试次数：网络不可达只再试 1 次，传播瞬态最多 5 次，非瞬态 0 次。
fn retry_limit_for(is_transient: bool, is_network: bool) -> usize {
    if !is_transient {
        0
    } else if is_network {
        MAX_NETWORK_RETRIES
    } else {
        MAX_PROPAGATION_RETRIES
    }
}

fn setup_retry_limit(failure: &SelfHostSetupFailure) -> usize {
    retry_limit_for(
        is_transient_setup_failure(failure),
        matches!(failure.error.kind, RemoteErrorKind::Network),
    )
}

fn connection_retry_limit(error: &RemoteError) -> usize {
    retry_limit_for(
        is_transient_connection_error(error),
        matches!(error.kind, RemoteErrorKind::Network),
    )
}

/// 取消错误（与 `boundary()` 保持一致的分类与文案）。
fn cancelled_error() -> DeployError {
    DeployError::new(DeployErrorKind::Cancelled, "部署已取消。")
}

/// 连接校验重试间的退避等待：按 25ms 分片，只响应取消，不消费暂停请求。
///
/// `/v1/setup` 已返回连接密钥、`setup_done` 尚未置位，此刻属于不可中断原子段：
/// 暂停请求必须留到成功路径的 `take_pause_request` 清理，避免丢失密钥后死循环。
fn wait_retry_cancel_only(control: &DeployControl, delay_ms: u64) -> Result<(), DeployError> {
    let mut remaining = delay_ms;
    while remaining > 0 {
        if control.is_cancelled() {
            return Err(cancelled_error());
        }
        let slice = remaining.min(25);
        std::thread::sleep(Duration::from_millis(slice));
        remaining -= slice;
    }
    if control.is_cancelled() {
        return Err(cancelled_error());
    }
    Ok(())
}

/// 通用有界重试：`retry_limit` 给出该错误允许的额外重试次数（0 不重试），
/// 按固定退避等待后重试，总尝试次数不超过 `CONNECT_RETRY_DELAYS_MS.len() + 1`。
fn retry_transient<T, E>(
    mut attempt: impl FnMut() -> Result<T, E>,
    mut retry_limit: impl FnMut(&E) -> usize,
    mut wait: impl FnMut(u64) -> Result<(), DeployError>,
) -> Result<T, RetryError<E>> {
    let mut retries_used = 0usize;
    loop {
        match attempt() {
            Ok(value) => return Ok(value),
            Err(error) => {
                let limit = retry_limit(&error).min(CONNECT_RETRY_DELAYS_MS.len());
                if retries_used >= limit {
                    return Err(RetryError::Exhausted(error));
                }
                wait(CONNECT_RETRY_DELAYS_MS[retries_used]).map_err(RetryError::Interrupted)?;
                retries_used += 1;
            }
        }
    }
}

/// setup 阶段的有界传播重试（拿到 connection_key 后调用方必须固定，绝不重复 setup）。
fn setup_with_retry(
    attempt: impl FnMut() -> Result<String, SelfHostSetupFailure>,
    wait: impl FnMut(u64) -> Result<(), DeployError>,
) -> Result<String, RetryError<SelfHostSetupFailure>> {
    retry_transient(attempt, setup_retry_limit, wait)
}

/// test_connection 阶段的有界传播重试。
fn test_connection_with_retry<T>(
    attempt: impl FnMut() -> Result<T, RemoteError>,
    wait: impl FnMut(u64) -> Result<(), DeployError>,
) -> Result<T, RetryError<RemoteError>> {
    retry_transient(attempt, connection_retry_limit, wait)
}

/// 公开入口实现：统一收口脱敏与最新检查点回传。
pub(crate) fn execute(
    config: &CloudflareDeployConfig,
    options: &DeployOptions,
    control: &DeployControl,
    on_progress: &mut dyn FnMut(DeployProgress),
) -> Result<DeployOutcome, DeployFailure> {
    let now_ms = if options.now_ms > 0 {
        options.now_ms
    } else {
        crate::util::now_ms()
    };
    let mut checkpoint = options.previous.clone().unwrap_or_default();
    checkpoint.v = 1;
    if checkpoint.updated_ms <= 0 {
        checkpoint.updated_ms = now_ms;
    }
    let mut secrets = vec![config.api_token.clone(), options.setup_token.clone()];
    let validated = match validate(config, options) {
        Ok(validated) => validated,
        Err(error) => {
            return Err(DeployFailure {
                error: scrub_error(error, &secrets),
                checkpoint,
            });
        }
    };
    secrets.push(validated.api_token.clone());
    secrets.push(validated.setup_token.clone());
    let api_agent = http::agent_for_url(&validated.api_base);
    let mut run = DeployRun {
        config: validated,
        now_ms,
        control,
        on_progress,
        checkpoint,
        api_agent,
        connection_key: None,
        storage: None,
    };
    match run.run() {
        Ok(outcome) => Ok(outcome),
        Err(error) => {
            if let Some(key) = run.connection_key.clone() {
                secrets.push(key);
            }
            let checkpoint = run.checkpoint;
            Err(DeployFailure {
                error: scrub_error(error, &secrets),
                checkpoint,
            })
        }
    }
}

struct DeployRun<'a> {
    config: ValidatedConfig,
    now_ms: i64,
    control: &'a DeployControl,
    on_progress: &'a mut dyn FnMut(DeployProgress),
    checkpoint: DeployCheckpoint,
    api_agent: ureq::Agent,
    connection_key: Option<String>,
    storage: Option<String>,
}

impl DeployRun<'_> {
    fn touch(&mut self) {
        self.checkpoint.v = 1;
        self.checkpoint.updated_ms = self.now_ms;
    }

    fn emit(&mut self, step: DeployStep, detail: impl Into<String>) {
        let mut detail = detail.into();
        for secret in [&self.config.api_token, &self.config.setup_token] {
            if !secret.is_empty() {
                detail = detail.replace(secret.as_str(), "<redacted>");
            }
        }
        if let Some(key) = &self.connection_key {
            if !key.is_empty() {
                detail = detail.replace(key.as_str(), "<redacted>");
            }
        }
        let progress = DeployProgress {
            step,
            detail,
            worker_url: self.checkpoint.worker_url.clone(),
            storage: self.storage.clone(),
        };
        (self.on_progress)(progress);
    }

    /// 安全边界：取消优先；一次暂停请求被消费并留下确认标记。
    fn boundary(&mut self) -> Result<(), DeployError> {
        if self.control.is_cancelled() {
            return Err(cancelled_error());
        }
        if self.control.take_pause_request() {
            self.control.mark_pause_ack();
            return Err(DeployError::new(
                DeployErrorKind::Paused,
                "部署已暂停，可凭当前进度继续。",
            ));
        }
        Ok(())
    }

    fn api_send(
        &self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
        content_type: Option<&str>,
    ) -> Result<HttpResponse, DeployError> {
        let url = http::api_url(&self.config.api_base, path);
        http::send(
            &self.api_agent,
            method,
            &url,
            Some(&self.config.api_token),
            content_type,
            body,
        )
        .map_err(|_| {
            DeployError::new(
                DeployErrorKind::Network,
                "连接 Cloudflare API 失败或读取响应超时。",
            )
        })
    }

    fn api_envelope(
        &self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
        content_type: Option<&str>,
    ) -> Result<CfEnvelope, DeployError> {
        let response = self.api_send(method, path, body, content_type)?;
        Ok(http::parse_envelope(&response))
    }

    /// 在任何网络请求之前校验续跑检查点中的 Worker 地址，防止被篡改的检查点
    /// 把健康检查与 `X-Setup-Token` 引向非回环 HTTP/带路径地址。
    fn preflight_checkpoint(&mut self) -> Result<(), DeployError> {
        if let Some(raw) = self
            .checkpoint
            .worker_url
            .clone()
            .filter(|url| !url.trim().is_empty())
        {
            let normalized = http::normalize_worker_url(&raw).map_err(invalid_config)?;
            if self.checkpoint.worker_url.as_deref() != Some(normalized.as_str()) {
                self.checkpoint.worker_url = Some(normalized);
                self.touch();
            }
        }
        Ok(())
    }

    fn run(&mut self) -> Result<DeployOutcome, DeployError> {
        self.preflight_checkpoint()?;
        self.boundary()?;
        if self.checkpoint.setup_done {
            return Err(DeployError::new(
                DeployErrorKind::Protocol("already_initialized".to_string()),
                "该检查点已完成初始化（already_initialized），请使用已保存的连接密钥连接。",
            ));
        }
        self.step_verify()?;
        self.boundary()?;
        self.step_provision()?;
        self.boundary()?;
        self.step_connect()
    }

    // ------------------------------------------------------------ Verify

    fn step_verify(&mut self) -> Result<(), DeployError> {
        let reusable = self
            .checkpoint
            .account_id
            .clone()
            .filter(|id| http::is_safe_path_segment(id));
        if let Some(account_id) = reusable {
            let label = self
                .checkpoint
                .account_name
                .clone()
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| account_id.clone());
            self.emit(DeployStep::Verify, format!("复用已确认的 Cloudflare 账号：{label}"));
            return Ok(());
        }
        self.emit(DeployStep::Verify, "校验 Cloudflare API 令牌");
        self.boundary()?;
        let verify = self.api_envelope("GET", "/user/tokens/verify", None, None)?;
        http::expect_token_active(&verify)?;
        self.boundary()?;
        self.emit(DeployStep::Verify, "查询 Cloudflare 账号");
        let accounts = self.fetch_accounts()?;
        let selected = select_account(&accounts, self.checkpoint.account_id.as_deref())?;
        if !http::is_safe_path_segment(&selected.id) {
            return Err(protocol_error("Cloudflare 账号 ID 格式非法。"));
        }
        self.checkpoint.account_id = Some(selected.id.clone());
        self.checkpoint.account_name = Some(selected.name.clone());
        self.touch();
        let label = if selected.name.is_empty() {
            selected.id
        } else {
            selected.name
        };
        self.emit(DeployStep::Verify, format!("已选择 Cloudflare 账号：{label}"));
        Ok(())
    }

    fn fetch_accounts(&self) -> Result<Vec<CloudflareAccount>, DeployError> {
        let mut accounts = Vec::new();
        let mut page = 1u32;
        loop {
            let path = format!("/accounts?page={page}&per_page=50");
            let envelope = self.api_envelope("GET", &path, None, None)?;
            let _ = http::expect_success(&envelope)?;
            for item in http::result_items(&envelope.result) {
                let Some(id) = http::string_field(item, "id").map(str::to_string) else {
                    continue;
                };
                let name = http::string_field(item, "name").unwrap_or("").to_string();
                accounts.push(CloudflareAccount { id, name });
            }
            let total_pages = envelope
                .result_info
                .as_ref()
                .and_then(|info| info.get("total_pages"))
                .and_then(Value::as_u64)
                .unwrap_or(1);
            if page as u64 >= total_pages || page >= MAX_LIST_PAGES {
                break;
            }
            page += 1;
        }
        Ok(accounts)
    }

    // ------------------------------------------------------------ Provision

    fn step_provision(&mut self) -> Result<(), DeployError> {
        let account_id = self
            .checkpoint
            .account_id
            .clone()
            .filter(|id| http::is_safe_path_segment(id))
            .ok_or_else(|| protocol_error("缺少已确认的 Cloudflare 账号 ID。"))?;
        self.ensure_subdomain(&account_id)?;
        self.boundary()?;
        self.ensure_d1(&account_id)?;
        self.boundary()?;
        self.run_d1_migrations(&account_id)?;
        self.boundary()?;
        self.resolve_r2(&account_id)?;
        self.boundary()?;
        self.upload_worker(&account_id)?;
        Ok(())
    }

    fn ensure_subdomain(&mut self, account_id: &str) -> Result<(), DeployError> {
        if let Some(subdomain) = self
            .checkpoint
            .subdomain
            .clone()
            .filter(|value| !value.is_empty())
        {
            if !valid_subdomain(&subdomain) {
                return Err(protocol_error("检查点中的 workers.dev 子域格式非法。"));
            }
            if let Some(raw) = self
                .checkpoint
                .worker_url
                .clone()
                .filter(|url| !url.trim().is_empty())
            {
                let normalized = http::normalize_worker_url(&raw).map_err(invalid_config)?;
                if self.checkpoint.worker_url.as_deref() != Some(normalized.as_str()) {
                    self.checkpoint.worker_url = Some(normalized);
                    self.touch();
                }
            } else {
                self.checkpoint.worker_url = Some(format!(
                    "https://{}.{}.workers.dev",
                    self.config.worker_name, subdomain
                ));
                self.touch();
            }
            self.emit(DeployStep::Provision, format!("复用已有 workers.dev 子域：{subdomain}"));
            return Ok(());
        }
        self.emit(DeployStep::Provision, "准备 workers.dev 子域");
        self.boundary()?;
        let path = format!("/accounts/{account_id}/workers/subdomain");
        let get = self.api_envelope("GET", &path, None, None)?;
        let mut resolved: Option<(String, String)> = None;
        if http::is_token_failure(&get) {
            return Err(http::classify_failure(&get));
        }
        if get.ok_status && get.parsed && get.success {
            if let Some(subdomain) = http::string_field(&get.result, "subdomain") {
                if !valid_subdomain(subdomain) {
                    return Err(protocol_error("workers.dev 子域格式非法。"));
                }
                let worker_url = extract_worker_url(&get.result, &self.config.worker_name, subdomain)?;
                resolved = Some((subdomain.to_string(), worker_url));
            }
        } else if (300..=399).contains(&get.status)
            || get.status == 408
            || get.status == 429
            || get.status >= 500
        {
            return Err(http::classify_failure(&get));
        }
        let (subdomain, worker_url) = match resolved {
            Some(pair) => pair,
            None => self.create_subdomain(account_id)?,
        };
        self.checkpoint.subdomain = Some(subdomain.clone());
        self.checkpoint.worker_url = Some(worker_url);
        self.touch();
        self.emit(DeployStep::Provision, format!("workers.dev 子域已就绪：{subdomain}"));
        Ok(())
    }

    fn create_subdomain(&mut self, account_id: &str) -> Result<(String, String), DeployError> {
        let path = format!("/accounts/{account_id}/workers/subdomain");
        let mut last_conflict: Option<(u16, Option<u32>)> = None;
        for _attempt in 0..2 {
            let proposed = format!(
                "{}-{}",
                DEFAULT_WORKER_SUBDOMAIN_PREFIX,
                random_hex(4)
            );
            let body = serde_json::to_vec(&json!({ "subdomain": proposed }))
                .map_err(|_| protocol_error("子域请求序列化失败。"))?;
            let envelope =
                self.api_envelope("POST", &path, Some(&body), Some("application/json"))?;
            if envelope.ok_status && envelope.parsed && envelope.success {
                let subdomain = http::string_field(&envelope.result, "subdomain")
                    .unwrap_or(proposed.as_str())
                    .to_string();
                if !valid_subdomain(&subdomain) {
                    return Err(protocol_error("workers.dev 子域格式非法。"));
                }
                let worker_url =
                    extract_worker_url(&envelope.result, &self.config.worker_name, &subdomain)?;
                return Ok((subdomain, worker_url));
            }
            if envelope.status == 409 {
                last_conflict = Some((envelope.status, envelope.error_codes.first().copied()));
                continue;
            }
            return Err(http::classify_failure(&envelope));
        }
        let (status, code) = last_conflict.unwrap_or((409, None));
        Err(DeployError::new(
            DeployErrorKind::Api { status, code },
            "workers.dev 子域已被占用，自动生成重试失败。",
        ))
    }

    fn ensure_d1(&mut self, account_id: &str) -> Result<(), DeployError> {
        let name = self.config.d1_name.clone();
        self.emit(DeployStep::Provision, format!("查找 D1 数据库：{name}"));
        self.boundary()?;
        let mut found: Option<String> = None;
        let mut page = 1u32;
        loop {
            let path = format!("/accounts/{account_id}/d1/database?page={page}&per_page=100");
            let envelope = self.api_envelope("GET", &path, None, None)?;
            let _ = http::expect_success(&envelope)?;
            if let Some(item) = http::find_named(http::result_items(&envelope.result), &name, "name")
            {
                if let Some(uuid) = http::string_field(item, "uuid")
                    .or_else(|| http::string_field(item, "database_id"))
                {
                    found = Some(uuid.to_string());
                    break;
                }
            }
            let total_pages = envelope
                .result_info
                .as_ref()
                .and_then(|info| info.get("total_pages"))
                .and_then(Value::as_u64)
                .unwrap_or(1);
            if page as u64 >= total_pages || page >= MAX_LIST_PAGES {
                break;
            }
            page += 1;
        }
        let database_id = match found {
            Some(uuid) => {
                if !http::is_safe_path_segment(&uuid) {
                    return Err(protocol_error("D1 数据库 ID 格式非法。"));
                }
                self.emit(DeployStep::Provision, format!("复用已有 D1 数据库：{name}"));
                uuid
            }
            None => {
                self.boundary()?;
                let body = serde_json::to_vec(&json!({ "name": name }))
                    .map_err(|_| protocol_error("D1 创建请求序列化失败。"))?;
                let path = format!("/accounts/{account_id}/d1/database");
                let envelope =
                    self.api_envelope("POST", &path, Some(&body), Some("application/json"))?;
                let result = http::expect_success(&envelope)?;
                let uuid = http::string_field(&result, "uuid")
                    .or_else(|| http::string_field(&result, "database_id"))
                    .ok_or_else(|| protocol_error("D1 创建响应缺少 uuid。"))?
                    .to_string();
                if !http::is_safe_path_segment(&uuid) {
                    return Err(protocol_error("D1 创建响应中的 uuid 格式非法。"));
                }
                self.emit(DeployStep::Provision, format!("已创建 D1 数据库：{name}"));
                uuid
            }
        };
        self.checkpoint.d1_database_id = Some(database_id);
        self.touch();
        Ok(())
    }

    fn run_d1_migrations(&mut self, account_id: &str) -> Result<(), DeployError> {
        if self.checkpoint.d1_migrated {
            self.emit(DeployStep::Provision, "跳过已完成的 D1 初始化迁移");
            return Ok(());
        }
        let database_id = self
            .checkpoint
            .d1_database_id
            .clone()
            .filter(|id| http::is_safe_path_segment(id))
            .ok_or_else(|| protocol_error("缺少 D1 数据库 ID，无法执行迁移。"))?;
        let statements = worker_files::migration_statements(worker_files::D1_MIGRATION_SQL);
        if statements.is_empty() {
            return Err(protocol_error("内嵌的 D1 初始化迁移脚本为空。"));
        }
        self.emit(
            DeployStep::Provision,
            format!("执行 D1 初始化迁移（{} 条语句）", statements.len()),
        );
        let path = format!("/accounts/{account_id}/d1/database/{database_id}/query");
        for statement in statements {
            self.boundary()?;
            let body = serde_json::to_vec(&json!({ "sql": statement }))
                .map_err(|_| protocol_error("迁移请求序列化失败。"))?;
            let envelope =
                self.api_envelope("POST", &path, Some(&body), Some("application/json"))?;
            if envelope.ok_status && envelope.parsed && envelope.success {
                continue;
            }
            if http::looks_already_exists(&envelope) {
                self.emit(DeployStep::Provision, "迁移语句已存在，按幂等跳过");
                continue;
            }
            return Err(http::classify_failure(&envelope));
        }
        self.checkpoint.d1_migrated = true;
        self.touch();
        self.emit(DeployStep::Provision, "D1 初始化迁移已完成");
        Ok(())
    }

    fn resolve_r2(&mut self, account_id: &str) -> Result<(), DeployError> {
        if !self.config.enable_r2 {
            self.checkpoint.r2_bucket = None;
            self.touch();
            self.set_storage("do", "未启用 R2，使用 Blobs DO 存储");
            return Ok(());
        }
        if self.checkpoint.r2_fallback {
            self.checkpoint.r2_bucket = None;
            self.set_storage("do", "沿用 Blobs DO 存储（R2 不可用）");
            return Ok(());
        }
        let name = self.config.r2_bucket_name.clone();
        let previous = self.checkpoint.r2_bucket.clone();
        self.emit(DeployStep::Provision, format!("准备 R2 存储桶：{name}"));
        self.boundary()?;
        let list_path = format!("/accounts/{account_id}/r2/buckets?page=1&per_page=100");
        let list_response = self.api_send("GET", &list_path, None, None)?;
        let list = http::parse_envelope(&list_response);
        // 认证失败必须中断部署：既不能写 r2_fallback，也不能沿用 previous 桶继续 setup。
        if http::is_r2_auth_failure(&list) {
            return Err(http::classify_failure(&list));
        }
        if list.ok_status && list.parsed && list.success {
            if http::find_named(http::r2_bucket_items(&list.result), &name, "name").is_some() {
                return self.finish_r2(&name, &format!("复用已有 R2 存储桶：{name}"));
            }
            self.boundary()?;
            let body = serde_json::to_vec(&json!({ "name": name }))
                .map_err(|_| protocol_error("R2 创建请求序列化失败。"))?;
            let create_path = format!("/accounts/{account_id}/r2/buckets");
            let envelope =
                self.api_envelope("POST", &create_path, Some(&body), Some("application/json"))?;
            if http::is_r2_auth_failure(&envelope) {
                return Err(http::classify_failure(&envelope));
            }
            if envelope.ok_status && envelope.parsed && envelope.success {
                return self.finish_r2(&name, &format!("已创建 R2 存储桶：{name}"));
            }
            if envelope.status == 409 || http::looks_already_exists(&envelope) {
                return self.finish_r2(&name, &format!("复用已存在的 R2 存储桶：{name}"));
            }
            return self.r2_fallback(&format!("R2 创建失败（HTTP {}）", envelope.status));
        }
        if let Some(previous_bucket) = previous {
            self.checkpoint.r2_bucket = Some(previous_bucket.clone());
            self.checkpoint.r2_fallback = false;
            self.touch();
            self.set_storage(
                "r2",
                format!("R2 列表暂不可用（HTTP {}），沿用已确认的 R2 存储桶：{previous_bucket}", list.status),
            );
            return Ok(());
        }
        self.r2_fallback(&format!("R2 列表不可用（HTTP {}）", list.status))
    }

    fn finish_r2(&mut self, name: &str, detail: &str) -> Result<(), DeployError> {
        self.checkpoint.r2_bucket = Some(name.to_string());
        self.checkpoint.r2_fallback = false;
        self.touch();
        self.set_storage("r2", detail.to_string());
        Ok(())
    }

    fn r2_fallback(&mut self, reason: &str) -> Result<(), DeployError> {
        self.checkpoint.r2_bucket = None;
        self.checkpoint.r2_fallback = true;
        self.touch();
        self.set_storage("do", format!("{reason}，已回落 Blobs DO 存储"));
        Ok(())
    }

    fn set_storage(&mut self, storage: &str, detail: impl Into<String>) {
        self.storage = Some(storage.to_string());
        self.emit(DeployStep::Provision, detail);
    }

    fn upload_worker(&mut self, account_id: &str) -> Result<(), DeployError> {
        let migrations_applied = migrations_applied_marker(&self.checkpoint);
        let include_migrations = !self.checkpoint.worker_uploaded && !migrations_applied;
        let database_id = self
            .checkpoint
            .d1_database_id
            .clone()
            .filter(|id| http::is_safe_path_segment(id))
            .ok_or_else(|| protocol_error("缺少 D1 数据库 ID，无法生成 Worker 绑定。"))?;
        let r2_bucket = self.checkpoint.r2_bucket.clone();
        self.emit(
            DeployStep::Provision,
            if include_migrations {
                "上传 Worker 脚本（首次，含迁移）"
            } else {
                "上传 Worker 脚本（更新，不含迁移）"
            },
        );
        self.boundary()?;
        let path = format!(
            "/accounts/{account_id}/workers/scripts/{}",
            self.config.worker_name
        );
        let mut attempts = vec![include_migrations];
        if include_migrations {
            // 上一次上传可能已被服务端接收但响应丢失：服务端提示迁移已应用时去掉迁移重试一次。
            attempts.push(false);
        }
        let mut uploaded_result: Option<Value> = None;
        for with_migrations in attempts {
            let (boundary, body) = self.build_worker_upload(
                &database_id,
                r2_bucket.as_deref(),
                with_migrations,
            )?;
            let content_type = format!("multipart/form-data; boundary={boundary}");
            let envelope =
                self.api_envelope("PUT", &path, Some(&body), Some(&content_type))?;
            if envelope.ok_status && envelope.parsed && envelope.success {
                uploaded_result = Some(envelope.result);
                break;
            }
            if with_migrations && http::looks_migration_already_applied(&envelope) {
                continue;
            }
            return Err(http::classify_failure(&envelope));
        }
        let uploaded_result =
            uploaded_result.ok_or_else(|| protocol_error("Worker 脚本上传未完成。"))?;
        self.checkpoint.worker_uploaded = true;
        mark_migrations_applied(&mut self.checkpoint);
        self.touch();
        self.emit(DeployStep::Provision, "Worker 脚本已上传");
        self.boundary()?;
        if self.checkpoint.worker_subdomain_enabled {
            self.emit(DeployStep::Provision, "跳过已启用的 workers.dev 子域");
            return Ok(());
        }
        if worker_enabled_hint(&uploaded_result) {
            self.emit(DeployStep::Provision, "workers.dev 子域已随上传结果启用");
        } else {
            self.emit(DeployStep::Provision, "启用 workers.dev 子域");
            let body = serde_json::to_vec(&json!({
                "enabled": true,
                "previews_enabled": false
            }))
            .map_err(|_| protocol_error("子域启用请求序列化失败。"))?;
            let subdomain_path = format!(
                "/accounts/{account_id}/workers/scripts/{}/subdomain",
                self.config.worker_name
            );
            let envelope = self.api_envelope(
                "POST",
                &subdomain_path,
                Some(&body),
                Some("application/json"),
            )?;
            if !(envelope.ok_status && envelope.parsed && envelope.success)
                && envelope.status != 409
            {
                return Err(http::classify_failure(&envelope));
            }
        }
        self.checkpoint.worker_subdomain_enabled = true;
        self.touch();
        self.emit(DeployStep::Provision, "workers.dev 子域已启用");
        Ok(())
    }

    fn build_worker_upload(
        &self,
        database_id: &str,
        r2_bucket: Option<&str>,
        include_migrations: bool,
    ) -> Result<(String, Vec<u8>), DeployError> {
        let mut bindings = vec![
            json!({ "type": "d1", "name": "DB", "id": database_id }),
            json!({ "type": "durable_object_namespace", "name": "LIBRARY", "class_name": "LibraryDO" }),
            json!({ "type": "durable_object_namespace", "name": "ACCOUNT", "class_name": "AccountDO" }),
            json!({ "type": "durable_object_namespace", "name": "BLOBS", "class_name": "BlobsDO" }),
            json!({ "type": "plain_text", "name": "QUOTA_DO_BYTES", "text": DEFAULT_QUOTA_DO_BYTES }),
            json!({ "type": "plain_text", "name": "QUOTA_R2_BYTES", "text": DEFAULT_QUOTA_R2_BYTES }),
        ];
        if let Some(bucket) = r2_bucket {
            bindings.push(json!({
                "type": "r2_bucket",
                "name": "R2_BUCKET",
                "bucket_name": bucket
            }));
        }
        bindings.push(json!({
            "type": "secret_text",
            "name": "SETUP_TOKEN",
            "text": self.config.setup_token
        }));
        let mut metadata = json!({
            "main_module": WORKER_MAIN_MODULE,
            "compatibility_date": self.config.compatibility_date,
            "workers_dev": true,
            "bindings": bindings,
        });
        if include_migrations {
            // 真实 Cloudflare API 要求单步 ActorMigrations 对象（数组会被 400/10021 拒绝）。
            metadata["migrations"] = json!({
                "new_tag": "v1",
                "new_sqlite_classes": ["LibraryDO", "AccountDO", "BlobsDO"]
            });
        }
        let metadata_bytes = serde_json::to_vec(&metadata)
            .map_err(|_| protocol_error("Worker metadata 序列化失败。"))?;
        let modules = worker_files::upload_worker_modules()?;
        let boundary = format!("----fullfold-{}", random_hex(16));
        let mut parts = Vec::with_capacity(modules.len() + 1);
        parts.push(MultipartPart {
            name: "metadata",
            filename: None,
            content_type: "application/json",
            bytes: &metadata_bytes,
        });
        for module in &modules {
            parts.push(MultipartPart {
                name: module.name,
                filename: Some(module.name),
                content_type: module.content_type,
                bytes: &module.bytes,
            });
        }
        let body = http::build_multipart(&boundary, &parts);
        Ok((boundary, body))
    }

    // ------------------------------------------------------------ Connect

    fn step_connect(&mut self) -> Result<DeployOutcome, DeployError> {
        let worker_url = self
            .checkpoint
            .worker_url
            .clone()
            .filter(|url| !url.trim().is_empty())
            .ok_or_else(|| protocol_error("缺少 Worker 地址，无法连接。"))?;
        self.emit(DeployStep::Connect, "等待 Worker 服务就绪");
        self.wait_worker_ready(&worker_url)?;
        self.boundary()?;
        self.emit(DeployStep::Connect, "调用首次初始化接口");
        self.boundary()?;
        let setup_token = self.config.setup_token.clone();
        let control = self.control;
        let connection_key = match setup_with_retry(
            || selfhost_setup_with_code(&worker_url, &setup_token),
            |delay_ms| wait_retry_cancel_only(control, delay_ms),
        ) {
            Ok(key) => key,
            Err(RetryError::Exhausted(failure)) => return Err(map_setup_failure(failure)),
            Err(RetryError::Interrupted(error)) => return Err(error),
        };
        self.connection_key = Some(connection_key.clone());
        let remote = SelfHostedRemote::new(SelfHostConfig {
            url: worker_url.clone(),
            connection_key: connection_key.clone(),
        })
        .map_err(|error| map_connect_error(&error))?;
        match test_connection_with_retry(
            || remote.test_connection(),
            |delay_ms| wait_retry_cancel_only(control, delay_ms),
        ) {
            Ok(()) => {}
            Err(RetryError::Exhausted(error)) => {
                return Err(map_connect_error(&error));
            }
            Err(RetryError::Interrupted(error)) => return Err(error),
        }
        self.checkpoint.setup_done = true;
        self.touch();
        self.emit(DeployStep::Connect, "部署完成，服务已就绪");
        // 初始化与连接校验为不可中断原子段：完成后的暂停请求不再有意义，清掉避免污染下一次调用。
        let _ = self.control.take_pause_request();
        let storage = self.storage.clone().unwrap_or_else(|| {
            if self.config.enable_r2 && self.checkpoint.r2_bucket.is_some() {
                "r2".to_string()
            } else {
                "do".to_string()
            }
        });
        Ok(DeployOutcome {
            checkpoint: self.checkpoint.clone(),
            worker_url,
            connection_key,
            storage,
        })
    }

    fn wait_worker_ready(&mut self, worker_url: &str) -> Result<(), DeployError> {
        let agent = http::readiness_agent(worker_url);
        let health_url = format!("{}/v1/health", worker_url.trim_end_matches('/'));
        let deadline = Instant::now() + Duration::from_millis(READINESS_TIMEOUT_MS);
        let mut interval_ms: u64 = 100;
        loop {
            self.boundary()?;
            match http::send(&agent, "GET", &health_url, None, None, None) {
                Ok(response) if response.status == 200 => {
                    let value: Value = serde_json::from_slice(&response.body).map_err(|_| {
                        DeployError::new(
                            DeployErrorKind::Protocol("worker_health_invalid".to_string()),
                            "Worker 健康检查响应不是合法 JSON。",
                        )
                    })?;
                    let service = value.get("service").and_then(Value::as_str).unwrap_or("");
                    let protocol = value.get("protocol").and_then(Value::as_str).unwrap_or("");
                    let ok = value.get("ok").and_then(Value::as_bool).unwrap_or(false);
                    if service != WORKER_SERVICE || protocol != WORKER_PROTOCOL || !ok {
                        return Err(DeployError::new(
                            DeployErrorKind::Protocol("worker_health_mismatch".to_string()),
                            "Worker 健康检查的服务标识或协议版本不匹配。",
                        ));
                    }
                    return Ok(());
                }
                Ok(_) | Err(()) => {}
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(DeployError::new(
                    DeployErrorKind::ServiceUnreachable,
                    DEPLOY_SERVICE_UNREACHABLE_MESSAGE,
                ));
            }
            let remaining = deadline.saturating_duration_since(now).as_millis() as u64;
            let mut sleep_ms = interval_ms.min(remaining.max(1)).max(1);
            while sleep_ms > 0 {
                self.boundary()?;
                let slice = sleep_ms.min(25);
                std::thread::sleep(Duration::from_millis(slice));
                sleep_ms -= slice;
            }
            interval_ms = (interval_ms * 2).min(1600);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_retry<T>(
        attempt: impl FnMut() -> Result<T, RemoteError>,
        wait: impl FnMut(u64) -> Result<(), DeployError>,
    ) -> Result<T, RetryError<RemoteError>> {
        test_connection_with_retry(attempt, wait)
    }

    fn setup_failure(kind: RemoteErrorKind, code: Option<&str>) -> SelfHostSetupFailure {
        SelfHostSetupFailure {
            error: RemoteError::new(kind),
            code: code.map(str::to_string),
        }
    }

    #[test]
    fn test_connection_retries_protocol_twice_then_succeeds() {
        let mut attempts = 0;
        let mut delays = Vec::new();
        let result = run_retry::<()>(
            || {
                attempts += 1;
                if attempts <= 2 {
                    Err(RemoteError::protocol(if attempts == 1 {
                        "HTTP 404"
                    } else {
                        "HTTP 408"
                    }))
                } else {
                    Ok(())
                }
            },
            |delay| {
                delays.push(delay);
                Ok(())
            },
        );
        assert!(result.is_ok());
        assert_eq!(attempts, 3);
        assert_eq!(delays, vec![500, 1000]);
    }

    #[test]
    fn test_connection_auth_failure_is_not_retried() {
        let mut attempts = 0;
        let mut delays: Vec<u64> = Vec::new();
        let result = run_retry::<()>(
            || {
                attempts += 1;
                Err(RemoteError::new(RemoteErrorKind::Auth))
            },
            |delay| {
                delays.push(delay);
                Ok(())
            },
        );
        match result {
            Err(RetryError::Exhausted(error)) => {
                assert_eq!(error.kind, RemoteErrorKind::Auth);
            }
            _ => panic!("认证错误必须首次即失败"),
        }
        assert_eq!(attempts, 1);
        assert!(delays.is_empty());
    }

    #[test]
    fn test_connection_three_protocol_failures_return_last_error() {
        let mut attempts = 0;
        let mut delays = Vec::new();
        let result = run_retry::<()>(
            || {
                attempts += 1;
                Err(RemoteError::protocol(if attempts <= 2 {
                    "HTTP 404"
                } else {
                    "HTTP 408"
                }))
            },
            |delay| {
                delays.push(delay);
                Ok(())
            },
        );
        match result {
            Err(RetryError::Exhausted(error)) => {
                assert_eq!(error.kind, RemoteErrorKind::Protocol("HTTP 408".to_string()));
            }
            _ => panic!("连续瞬态失败应返回最后一次错误"),
        }
        assert_eq!(attempts, 6);
        assert_eq!(delays, vec![500, 1000, 2000, 3000, 5000]);
    }

    #[test]
    fn test_connection_json_protocol_errors_are_not_retried() {
        let mut attempts = 0;
        let mut delays = Vec::new();
        let result = run_retry::<()>(
            || {
                attempts += 1;
                Err(RemoteError::protocol("HTTP 404（not_found）"))
            },
            |delay| {
                delays.push(delay);
                Ok(())
            },
        );
        assert!(matches!(result, Err(RetryError::Exhausted(_))));
        assert_eq!(attempts, 1, "带 JSON 错误码的 404 不得重试");
        assert!(delays.is_empty());
        assert!(!is_transient_connection_error(&RemoteError::new(
            RemoteErrorKind::Permission
        )));
        assert!(!is_transient_connection_error(&RemoteError::protocol(
            "HTTP 400（invalid_request）"
        )));
        assert!(!is_transient_connection_error(&RemoteError::protocol(
            "健康检查响应格式非法"
        )));
        assert!(is_transient_connection_error(&RemoteError::new(
            RemoteErrorKind::Server { status: 502 }
        )));
        assert!(is_transient_connection_error(&RemoteError::new(
            RemoteErrorKind::RateLimited { retry_after: None }
        )));
    }

    #[test]
    fn test_connection_retries_until_budget_exhausted() {
        let mut attempts = 0;
        let mut delays = Vec::new();
        let result = run_retry::<()>(
            || {
                attempts += 1;
                Err(RemoteError::protocol("HTTP 404"))
            },
            |delay| {
                delays.push(delay);
                Ok(())
            },
        );
        assert!(matches!(result, Err(RetryError::Exhausted(_))));
        assert_eq!(attempts, 6, "最多 6 次尝试（含首次）");
        assert_eq!(delays, vec![500, 1000, 2000, 3000, 5000]);
    }

    #[test]
    fn test_connection_cancel_stops_retrying() {
        let mut attempts = 0;
        let result = run_retry::<()>(
            || {
                attempts += 1;
                Err(RemoteError::new(RemoteErrorKind::Network))
            },
            |_| {
                Err(DeployError::new(
                    DeployErrorKind::Cancelled,
                    "部署已取消。",
                ))
            },
        );
        match result {
            Err(RetryError::Interrupted(error)) => {
                assert_eq!(error.kind, DeployErrorKind::Cancelled);
            }
            _ => panic!("取消必须原样中断，不得继续重试"),
        }
        assert_eq!(attempts, 1, "取消后不得再发起下一次尝试");
    }

    #[test]
    fn test_connection_network_error_is_retried_at_most_once() {
        let mut attempts = 0;
        let mut delays = Vec::new();
        let result = run_retry::<()>(
            || {
                attempts += 1;
                Err(RemoteError::new(RemoteErrorKind::Network))
            },
            |delay| {
                delays.push(delay);
                Ok(())
            },
        );
        match result {
            Err(RetryError::Exhausted(error)) => {
                assert_eq!(error.kind, RemoteErrorKind::Network);
            }
            _ => panic!("网络不可达应在有界重试后失败"),
        }
        assert_eq!(attempts, 2, "网络不可达只额外重试 1 次，不盲重试拖长总耗时");
        assert_eq!(delays, vec![500]);
    }

    #[test]
    fn setup_network_error_is_retried_at_most_once() {
        let mut attempts = 0;
        let mut delays = Vec::new();
        let result = setup_with_retry(
            || {
                attempts += 1;
                Err(setup_failure(RemoteErrorKind::Network, None))
            },
            |delay| {
                delays.push(delay);
                Ok(())
            },
        );
        assert!(matches!(result, Err(RetryError::Exhausted(_))));
        assert_eq!(attempts, 2, "setup 网络不可达只额外重试 1 次");
        assert_eq!(delays, vec![500]);
    }

    #[test]
    fn transient_server_errors_still_retry_with_backoff_budget() {
        let mut attempts = 0;
        let mut delays = Vec::new();
        let result = run_retry::<()>(
            || {
                attempts += 1;
                Err(RemoteError::new(RemoteErrorKind::Server { status: 502 }))
            },
            |delay| {
                delays.push(delay);
                Ok(())
            },
        );
        assert!(matches!(result, Err(RetryError::Exhausted(_))));
        assert_eq!(attempts, 6, "传播期 5xx 仍按 6 次上限退避重试");
        assert_eq!(delays, vec![500, 1000, 2000, 3000, 5000]);
    }

    #[test]
    fn unreachable_worker_maps_to_human_proxy_hint_without_leaking() {
        let setup = crate::sync::cloudflare_deploy::config::map_setup_remote_error(
            RemoteError::new(RemoteErrorKind::Network),
            None,
        );
        assert_eq!(setup.kind, DeployErrorKind::ServiceUnreachable);
        assert!(setup.retryable());
        let human = setup.human_message();
        assert!(human.contains("workers.dev"), "{human}");
        assert!(human.contains("代理"), "{human}");
        assert!(human.contains("服务已创建"), "{human}");
        assert!(human.contains("不会重复创建"), "{human}");
        assert!(!human.contains("http"), "不得泄露 URL：{human}");
        assert!(!human.contains("qk_"), "不得泄露连接密钥：{human}");
        assert!(!human.contains("token"), "不得泄露令牌：{human}");

        let connect = map_connect_error(&RemoteError::new(RemoteErrorKind::Network));
        assert_eq!(connect.kind, DeployErrorKind::ServiceUnreachable);
        assert_eq!(connect.human_message(), setup.human_message());
        assert!(connect.retryable());

        // 非网络连接错误仍走协议失败，不误报为「服务不可达」。
        let auth = map_connect_error(&RemoteError::new(RemoteErrorKind::Auth));
        assert_eq!(
            auth.kind,
            DeployErrorKind::Protocol("connection_check_failed".to_string())
        );
        assert!(!auth.human_message().contains("workers.dev"));
    }

    #[test]
    fn setup_transient_classification_is_narrow() {
        assert!(is_transient_setup_failure(&setup_failure(
            RemoteErrorKind::Network,
            None
        )));
        assert!(is_transient_setup_failure(&setup_failure(
            RemoteErrorKind::Server { status: 503 },
            None
        )));
        assert!(is_transient_setup_failure(&setup_failure(
            RemoteErrorKind::RateLimited { retry_after: None },
            None
        )));
        assert!(is_transient_setup_failure(&setup_failure(
            RemoteErrorKind::Protocol("HTTP 404".to_string()),
            None
        )));
        assert!(is_transient_setup_failure(&setup_failure(
            RemoteErrorKind::Protocol("HTTP 408".to_string()),
            None
        )));
        // 非瞬态：JSON 4xx 与其它协议错误一律不重试。
        assert!(!is_transient_setup_failure(&setup_failure(
            RemoteErrorKind::Permission,
            Some("already_initialized")
        )));
        assert!(!is_transient_setup_failure(&setup_failure(
            RemoteErrorKind::Permission,
            Some("forbidden")
        )));
        assert!(!is_transient_setup_failure(&setup_failure(
            RemoteErrorKind::Auth,
            None
        )));
        assert!(!is_transient_setup_failure(&setup_failure(
            RemoteErrorKind::Protocol("HTTP 404".to_string()),
            Some("not_found")
        )));
        assert!(!is_transient_setup_failure(&setup_failure(
            RemoteErrorKind::Protocol("HTTP 400（invalid_request）".to_string()),
            Some("invalid_request")
        )));
        assert!(!is_transient_setup_failure(&setup_failure(
            RemoteErrorKind::Protocol("连接密钥响应格式非法".to_string()),
            None
        )));
    }

    #[test]
    fn setup_retries_non_json_404_then_succeeds() {
        let mut attempts = 0;
        let mut delays = Vec::new();
        let result = setup_with_retry(
            || {
                attempts += 1;
                if attempts == 1 {
                    Err(setup_failure(
                        RemoteErrorKind::Protocol("HTTP 404".to_string()),
                        None,
                    ))
                } else {
                    Ok("qk_test_key".to_string())
                }
            },
            |delay| {
                delays.push(delay);
                Ok(())
            },
        );
        assert_eq!(result.ok().as_deref(), Some("qk_test_key"));
        assert_eq!(attempts, 2, "仅重试一次后固定连接密钥");
        assert_eq!(delays, vec![500]);
    }

    #[test]
    fn setup_json_errors_fail_first_attempt_without_retry() {
        let mut attempts = 0;
        let mut delays = Vec::new();
        let result = setup_with_retry(
            || {
                attempts += 1;
                Err(setup_failure(
                    RemoteErrorKind::Permission,
                    Some("already_initialized"),
                ))
            },
            |delay| {
                delays.push(delay);
                Ok(())
            },
        );
        match result {
            Err(RetryError::Exhausted(failure)) => {
                assert_eq!(failure.code.as_deref(), Some("already_initialized"));
            }
            _ => panic!("JSON 409 必须首次即失败"),
        }
        assert_eq!(attempts, 1);
        assert!(delays.is_empty());

        let mut attempts = 0;
        let result = setup_with_retry(
            || {
                attempts += 1;
                Err(setup_failure(RemoteErrorKind::Permission, Some("forbidden")))
            },
            |_| Ok(()),
        );
        assert!(matches!(result, Err(RetryError::Exhausted(_))));
        assert_eq!(attempts, 1, "JSON 403 必须首次即失败");
    }

    #[test]
    fn wait_retry_preserves_pause_request() {
        let control = DeployControl::new();
        control.request_pause();
        assert!(wait_retry_cancel_only(&control, 10).is_ok());
        assert!(control.is_paused(), "重试退避不得消费暂停请求");
        assert!(control.take_pause_request(), "暂停请求应留给成功路径清理");
        assert!(!control.is_paused());
    }

    #[test]
    fn wait_retry_cancel_returns_immediately_with_boundary_semantics() {
        let control = DeployControl::new();
        control.request_cancel();
        let started = Instant::now();
        let error = wait_retry_cancel_only(&control, 5000).expect_err("取消后应立即失败");
        assert_eq!(error.kind, DeployErrorKind::Cancelled);
        assert_eq!(error.detail, "部署已取消。");
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "取消后不得睡满退避时长"
        );
    }

    #[test]
    fn transient_setup_retry_succeeds_with_pause_pending_then_success_clears_it() {
        let control = DeployControl::new();
        control.request_pause();
        let mut attempts = 0;
        let result = setup_with_retry(
            || {
                attempts += 1;
                if attempts == 1 {
                    Err(setup_failure(
                        RemoteErrorKind::Protocol("HTTP 404".to_string()),
                        None,
                    ))
                } else {
                    Ok("qk_test_key".to_string())
                }
            },
            |delay_ms| wait_retry_cancel_only(&control, delay_ms),
        );
        assert_eq!(result.ok().as_deref(), Some("qk_test_key"));
        assert_eq!(attempts, 2);
        assert!(control.is_paused(), "setup 重试期间暂停请求不被消费");
        // 成功路径（step_connect 完成后）清理暂停请求。
        let _ = control.take_pause_request();
        assert!(!control.is_paused());
    }

    #[test]
    fn transient_retry_succeeds_with_pause_pending_then_success_clears_it() {
        let control = DeployControl::new();
        control.request_pause();
        let mut attempts = 0;
        let result = test_connection_with_retry::<()>(
            || {
                attempts += 1;
                if attempts == 1 {
                    Err(RemoteError::protocol("HTTP 404"))
                } else {
                    Ok(())
                }
            },
            |delay_ms| wait_retry_cancel_only(&control, delay_ms),
        );
        assert!(result.is_ok());
        assert_eq!(attempts, 2);
        assert!(control.is_paused(), "退避期间暂停请求不被消费");
        let _ = control.take_pause_request();
        assert!(!control.is_paused());
    }
}
