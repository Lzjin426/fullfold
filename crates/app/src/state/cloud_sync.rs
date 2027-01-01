//! 设置 → 云同步：界面态、会话凭据、安全存储任务队列与非敏感偏好持久化。
//!
//! 凭据（WebDAV 密码、S3 Secret Key 与会话令牌）只保存在内存 `CloudSyncTarget`
//! 与系统安全存储（经用户显式允许）；`cloud-sync.json` 只写协议、地址、桶/前缀、
//! 自动同步/安全保存开关与上次成功摘要，绝不写凭据字段。

use std::path::PathBuf;

use fullfold_core::{
    CloudSyncLibraryList, CloudSyncLocalSummary, CloudSyncMergeResult, CloudSyncProvider,
    CloudSyncTarget,
};

use super::cloud_credentials::CredentialFailure;

pub(crate) const DEFAULT_CLOUD_PREFIX: &str = "Fullfold";

fn webdav_form_directory(raw: &str) -> Result<String, String> {
    if raw.chars().any(char::is_control) {
        return Err("WebDAV 同步目录名不能包含控制字符".into());
    }
    let directory = match raw.trim() {
        "" => DEFAULT_CLOUD_PREFIX,
        name => name,
    };
    fullfold_core::sync::webdav::validate_webdav_directory(directory).map_err(|error| match error {
        fullfold_core::CoreError::Unsupported(reason) => reason,
        error => error.to_string(),
    })
}

pub(crate) fn cloud_remote_prefix(provider: CloudSyncProvider, raw: &str) -> String {
    if raw.trim().is_empty() {
        return String::new();
    }
    match provider {
        CloudSyncProvider::WebDav => webdav_form_directory(raw),
        CloudSyncProvider::S3 => fullfold_core::sync::s3::normalize_prefix(raw)
            .map_err(|error| error.to_string()),
    }
    .unwrap_or_else(|_| raw.to_owned())
}

/// 新云库位置名称的最大字节数（留出重名后缀余量，且满足 WebDAV 目录 128 字节上限）。
pub const MAX_NEW_CLOUD_NAME_BYTES: usize = 96;

/// 用当前本机图库名生成云端位置名：保留可辨认文字，过滤路径/控制/保留符号，非法时回退 Fullfold。
pub fn sanitize_cloud_library_name(raw: &str) -> String {
    let mut cleaned = String::new();
    let mut last_space = false;
    for ch in raw.chars() {
        let replacement = ch.is_control()
            || ch.is_whitespace()
            || matches!(ch, '/' | '\\' | '?' | '#' | '%' | ':' | '*' | '"' | '<' | '>' | '|');
        if replacement {
            if !last_space && !cleaned.is_empty() {
                cleaned.push(' ');
                last_space = true;
            }
        } else {
            cleaned.push(ch);
            last_space = false;
        }
    }
    let mut out = String::new();
    for ch in cleaned.trim().trim_matches(|ch: char| ch == '.' || ch.is_whitespace()).chars() {
        if out.len() + ch.len_utf8() > MAX_NEW_CLOUD_NAME_BYTES {
            break;
        }
        out.push(ch);
    }
    let out = out
        .trim()
        .trim_matches(|ch: char| ch == '.' || ch.is_whitespace())
        .to_string();
    if out.is_empty() || out == "." || out == ".." {
        DEFAULT_CLOUD_PREFIX.to_string()
    } else {
        out
    }
}

/// 重名时为新建位置追加可读后缀；基数已限制字节长度，后缀不会超过 WebDAV 128 字节上限。
pub fn cloud_new_library_location(base: &str, attempt: usize) -> String {
    let base = sanitize_cloud_library_name(base);
    if attempt == 0 {
        base
    } else {
        format!("{base}-{}", attempt + 1)
    }
}

/// 覆盖目标位置前缀（保留凭据与其余配置）；空串表示服务地址/存储桶根目录。
pub fn target_with_cloud_location(target: &CloudSyncTarget, location: &str) -> CloudSyncTarget {
    let mut next = target.clone();
    next.prefix = location.to_string();
    next
}

#[path = "cloud_sync_prefs.rs"]
mod prefs;
pub use prefs::*;

#[path = "cloud_sync_location.rs"]
mod location;
#[path = "cloud_sync_target.rs"]
mod target;
#[path = "cloud_sync_picker_state.rs"]
mod picker_state;
pub(crate) use location::CloudSyncLocation;

#[path = "cloud_sync_transitions.rs"]
mod transitions;

#[path = "cloud_sync_progress.rs"]
mod progress;
pub(crate) use progress::CloudSyncProgressView;

/// 云同步页面当前阶段（已连接主面板/断开页由独立 page 表示）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudSyncPage {
    Home,
    Form,
    PickLibrary,
    ChooseLibrary,
    LocalChoice,
    JoinConfirm,
    MergePreview,
    MergePreparing,
    SyncChoice,
    Connected,
    Disconnected,
}

#[derive(Clone, Default)]
pub struct CloudSyncTestUi {
    pub pending: bool,
    pub request_id: u64,
    pub result: Option<Result<(), String>>,
    pub inspect_on_success: bool,
}

impl CloudSyncTestUi {
    pub fn finish(&mut self, result: Result<(), String>) -> bool {
        self.pending = false;
        let inspect = std::mem::take(&mut self.inspect_on_success) && result.is_ok();
        self.result = Some(result);
        inspect
    }
}

/// 连接成功后的三种同步方式选择。
/// 当前只读目录检查的用途；决定回包落到选库、确认还是新建重试。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CloudInspectPurpose {
    /// 高级/手动精确位置或旧流程。
    #[default]
    Manual,
    /// 在选库页点选了一个已有云端图库。
    PickExisting,
    /// 新建时核对按本机库名生成的位置。
    CreateGenerated,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudSyncSyncMode {
    AutoWithSecure,
    AutoSession,
    Manual,
}

/// 非空库合并准备完成后、切换图库前暂存的准备结果（仅内存，含本次目标凭据）。
#[derive(Clone)]
pub struct PendingCloudMergeReady {
    pub target: CloudSyncTarget,
    pub dest_root: PathBuf,
    pub dest_name: String,
    pub source_root: PathBuf,
    pub source_name: String,
    pub result: CloudSyncMergeResult,
}

/// 一次自动同步失败后的有界重试提示。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudSyncRetryInfo {
    pub attempt: u32,
    pub max_attempts: u32,
    pub delay_ms: u64,
}

/// 设置弹窗 Esc：只有未组字且存在云同步确认时，才优先消费取消确认。
pub fn cloud_sync_escape_cancels(composing: bool, has_confirm: bool) -> bool {
    !composing && has_confirm
}


/// 启动恢复失败分类：缺凭据/失效凭据归为「重启需凭据」，系统存储读写故障归为安全保存失败。
pub fn restore_failure_category(failure: CredentialFailure) -> CloudSyncErrorCategory {
    match failure {
        CredentialFailure::Missing | CredentialFailure::Invalid => {
            CloudSyncErrorCategory::RestartNeedsCreds
        }
        CredentialFailure::Denied
        | CredentialFailure::Unavailable
        | CredentialFailure::Storage => CloudSyncErrorCategory::SecureStoreFailed,
    }
}

/// 只读检查结果是否允许确认新建云端图库（WebDAV Missing/Empty；S3 按 core 映射）。
pub fn directory_allows_create(state: fullfold_core::CloudSyncDirectoryState) -> bool {
    matches!(
        state,
        fullfold_core::CloudSyncDirectoryState::Missing
            | fullfold_core::CloudSyncDirectoryState::Empty
    )
}

/// 加入已有云端图库必须确认目标确实是有效 v2 云端图库。
pub fn directory_allows_join(state: fullfold_core::CloudSyncDirectoryState) -> bool {
    matches!(state, fullfold_core::CloudSyncDirectoryState::LibraryExists)
}

/// 选择云端图库页两个入口的可用性：既有云库（即使 0 条）只允许加入，空/缺失位置才允许新建。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CloudLibraryChoiceAvailability {
    pub join: bool,
    pub create: bool,
}

pub fn cloud_library_choice_availability(
    state: fullfold_core::CloudSyncDirectoryState,
) -> CloudLibraryChoiceAvailability {
    CloudLibraryChoiceAvailability {
        join: directory_allows_join(state),
        create: directory_allows_create(state),
    }
}

/// 本机图库（活跃+回收站+配置）是否为空库；非空时加入必须先进入 LocalChoice。
pub fn local_summary_is_empty(summary: &CloudSyncLocalSummary) -> bool {
    summary.active_items == 0 && summary.trashed_items == 0 && !summary.has_config
}

/// 同步对象提示里的当前本机活跃条目数：已扫描摘要优先，否则用侧栏活跃+归档计数。
pub fn local_active_items_for_display(
    summary: Option<&CloudSyncLocalSummary>,
    counts_all: usize,
    counts_archived: usize,
) -> usize {
    summary.map_or(counts_all + counts_archived, |summary| summary.active_items)
}

/// 表单服务商示例：只预填地址/端点与区域，不覆盖目录/前缀，也不触发测试或保存。
pub fn apply_form_provider_preset(
    endpoint: &mut String,
    region: &mut String,
    preset_endpoint: &str,
    preset_region: Option<&str>,
) {
    if !preset_endpoint.trim().is_empty() {
        *endpoint = preset_endpoint.trim().to_string();
    }
    if let Some(region_value) = preset_region {
        let trimmed = region_value.trim();
        if !trimmed.is_empty() {
            *region = trimmed.to_string();
        }
    }
}

/// 「填入占位示例」：只补空字段，绝不覆盖已输入内容；不触发测试、联网、保存或样例种子。
pub fn apply_form_example(
    provider: CloudSyncProvider,
    endpoint: &mut String,
    bucket: &mut String,
    region: &mut String,
    username: &mut String,
    secret: &mut String,
    prefix: &mut String,
) {
    match provider {
        CloudSyncProvider::WebDav => {
            if endpoint.trim().is_empty() {
                *endpoint = "https://example.com/dav/".to_string();
            }
            if username.trim().is_empty() {
                *username = "example@example.com".to_string();
            }
            if secret.is_empty() {
                *secret = "example-password".to_string();
            }
        }
        CloudSyncProvider::S3 => {
            if endpoint.trim().is_empty() {
                *endpoint = "https://s3.example.com".to_string();
            }
            if bucket.trim().is_empty() {
                *bucket = "example-bucket".to_string();
            }
            if region.trim().is_empty() {
                *region = "example-region".to_string();
            }
            if username.trim().is_empty() {
                *username = "example-key".to_string();
            }
            if secret.is_empty() {
                *secret = "example-secret".to_string();
            }
        }
    }
    if prefix.trim().is_empty() {
        *prefix = DEFAULT_CLOUD_PREFIX.to_string();
    }
}

/// 后端 Join 因本机图库非空被拒时的友好引导：仅精确识别该安全限制，其他错误原样透传。
pub const JOIN_NONEMPTY_LIBRARY_GUIDANCE: &str = "本机已有内容，请选择合并或另建空图库下载";

pub fn join_nonempty_library_guidance(error: &str) -> Option<&'static str> {
    let reason = error.trim();
    let core_reason = reason.strip_prefix("不支持：").unwrap_or(reason);
    (core_reason == "只有空图库可以加入已有远端图库")
        .then_some(JOIN_NONEMPTY_LIBRARY_GUIDANCE)
}

/// Join 因本机非空被拒后的引导页：保留云端图库检查上下文时回合并/另建选择页。
pub fn join_nonempty_library_page(has_join_context: bool) -> CloudSyncPage {
    if has_join_context {
        CloudSyncPage::LocalChoice
    } else {
        CloudSyncPage::Form
    }
}

/// 自动同步开关切换是否应立即触发一轮同步：仅打开且当前连接活跃时触发。
pub fn auto_toggle_triggers_sync(next_enabled: bool, active: bool) -> bool {
    next_enabled && active
}

/// 自动同步开启且连接活跃、无待上传/进行中任务时的状态卡说明；其余状态保持原文案。
pub fn cloud_idle_status_key(
    auto_sync: bool,
    active: bool,
    last_success: bool,
) -> &'static str {
    if auto_sync && active {
        "自动同步已开启：本机改动自动上传；启动或切回应用会立即核对；应用后台运行时约每 2 分钟自动核对云端更新"
    } else if last_success {
        "这台电脑与云端图库已完成最近一轮同步。"
    } else {
        "当前图库没有待上传的内容。"
    }
}

/// 当前是否为网页/wasm 演示构建（UI 不直接写平台条件，统一从这里取）。
pub fn cloud_sync_is_web_demo() -> bool {
    cfg!(target_family = "wasm")
}

/// 云同步在当前界面不可用的原因；演示数据、未打开图库、外部只读/iCloud 与网页端一律禁用。
pub fn cloud_sync_unavailable_reason(
    is_fake: bool,
    has_library: bool,
    quiet_gallery: bool,
    wasm: bool,
) -> Option<&'static str> {
    if wasm {
        Some("网页演示不支持云同步")
    } else if is_fake {
        Some("演示数据不支持云同步")
    } else if !has_library {
        Some("打开本地图库后可配置云同步")
    } else if quiet_gallery {
        Some("外部只读图库与 iCloud 照片不能启用云同步")
    } else {
        None
    }
}

#[path = "cloud_sync_state.rs"]
mod state_impl;
pub use state_impl::*;

#[cfg(test)]
#[path = "../../tests/unit/cloud_sync_tests.rs"]
mod tests;
