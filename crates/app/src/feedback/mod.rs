//! 意见反馈：表单模型、校验、日志脱敏、本地追踪存储与可测试的接口抽象。
//!
//! - 客户端只把用户填写的内容、所选截图与（可关闭的）脱敏诊断信息发给反馈 Worker；
//!   绝不读取或上传图库内容、剪藏正文、本地文件路径；截图原始文件名也不会发送。
//! - 「我的反馈」只在本机配置目录的 `feedback.json` 保存 Issue 编号与不可猜测的追踪 token，
//!   不建账号、不建数据库；旧版本无 token 的本地记录安全降级为不可查询提示。
//! - Worker 地址通过 `FULLFOLD_FEEDBACK_ENDPOINT`（运行期或编译期）配置；未配置时返回
//!   [`FeedbackError::NotConfigured`]，由界面给出温和提示而不是崩溃。

use std::path::{Path, PathBuf};

pub(crate) const ENDPOINT_ENV: &str = "FULLFOLD_FEEDBACK_ENDPOINT";
pub(crate) const STORE_FILE: &str = "feedback.json";
pub(crate) const USER_AGENT: &str = "Fullfold-Feedback/1";
pub(crate) const TOKEN_HEADER: &str = "X-Feedback-Token";
pub(crate) const MAX_SCREENSHOTS: usize = 3;
pub(crate) const MAX_SCREENSHOT_BYTES: usize = 5 * 1024 * 1024;
pub(crate) const MAX_DESCRIPTION_CHARS: usize = 8000;
pub(crate) const MAX_DIAGNOSTICS_BYTES: usize = 64 * 1024;
pub(crate) const MAX_LOG_LINES: usize = 200;
pub(crate) const MAX_STORED_ISSUES: usize = 50;

pub(crate) const STATUS_RECEIVED_LABEL: &str = "已收到";
pub(crate) const STATUS_INVESTIGATING_LABEL: &str = "排查中";
pub(crate) const STATUS_FIXED_LABEL: &str = "已修复";
pub(crate) const STATUS_WONTFIX_LABEL: &str = "暂不计划";

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const REPLY_PREFIX: &str = "回复：";
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const REPLY_PREFIX_ASCII: &str = "回复:";

/// 反馈类型（与 Worker 的 `kind` 字段一致）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FeedbackKind {
    Bug,
    Suggestion,
    Other,
}

impl FeedbackKind {
    pub(crate) const ALL: [Self; 3] = [Self::Bug, Self::Suggestion, Self::Other];

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Bug => "bug",
            Self::Suggestion => "suggestion",
            Self::Other => "other",
        }
    }

    /// 界面展示文案的 i18n 源键（同时作为词典键）。
    pub(crate) const fn label_key(self) -> &'static str {
        match self {
            Self::Bug => "问题反馈",
            Self::Suggestion => "功能建议",
            Self::Other => "其他",
        }
    }
}

/// 允许上传的截图格式（按真实文件头识别，不信任扩展名）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ImageKind {
    Png,
    Jpeg,
    Webp,
    Gif,
}

impl ImageKind {
    pub(crate) const fn mime(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Webp => "image/webp",
            Self::Gif => "image/gif",
        }
    }

    pub(crate) const fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
            Self::Gif => "gif",
        }
    }
}

/// 按真实文件头嗅探图片格式；未知或非图片返回 `None`。
pub(crate) fn sniff_image_kind(bytes: &[u8]) -> Option<ImageKind> {
    if bytes.starts_with(&[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]) {
        return Some(ImageKind::Png);
    }
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        return Some(ImageKind::Jpeg);
    }
    if bytes.len() >= 6
        && &bytes[..4] == b"GIF8"
        && (bytes[4] == b'7' || bytes[4] == b'9')
        && bytes[5] == b'a'
    {
        return Some(ImageKind::Gif);
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(ImageKind::Webp);
    }
    None
}

/// 待上传截图（仅保存在内存；不携带原始本地路径或文件名）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Screenshot {
    pub bytes: Vec<u8>,
    pub kind: ImageKind,
}

/// 创建反馈请求（客户端 → Worker）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CreateFeedbackRequest {
    pub kind: FeedbackKind,
    pub description: String,
    pub screenshots: Vec<Screenshot>,
    /// 以下三项仅在用户勾选「附带诊断信息」时填充；未勾选时为 `None` 且不上传。
    pub app_version: Option<String>,
    pub os_version: Option<String>,
    pub diagnostics: Option<String>,
}

/// 本地表单校验错误与对应的 i18n 文案键。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ValidationError {
    EmptyDescription,
    DescriptionTooLong,
    TooManyScreenshots,
    ScreenshotEmpty,
    ScreenshotTooLarge,
    ScreenshotInvalid,
    DiagnosticsTooLarge,
}

impl ValidationError {
    pub(crate) const fn message_key(self) -> &'static str {
        match self {
            Self::EmptyDescription => "请填写问题描述",
            Self::DescriptionTooLong => "问题描述过长（最多 8000 字）",
            Self::TooManyScreenshots => "最多上传 3 张截图",
            Self::ScreenshotEmpty => "所选截图文件为空",
            Self::ScreenshotTooLarge => "单张截图不能超过 5 MB",
            Self::ScreenshotInvalid => "仅支持 PNG、JPEG、WebP 或 GIF 图片",
            Self::DiagnosticsTooLarge => "诊断日志过长，请稍后重试",
        }
    }
}

/// 校验问题描述文本（非空且不超过上限）。
pub(crate) fn validate_description(description: &str) -> Result<(), ValidationError> {
    let trimmed = description.trim();
    if trimmed.is_empty() {
        return Err(ValidationError::EmptyDescription);
    }
    if trimmed.chars().count() > MAX_DESCRIPTION_CHARS {
        return Err(ValidationError::DescriptionTooLong);
    }
    Ok(())
}

/// 校验单张截图字节大小与格式。
pub(crate) fn validate_screenshot_bytes(bytes: &[u8]) -> Result<ImageKind, ValidationError> {
    if bytes.is_empty() {
        return Err(ValidationError::ScreenshotEmpty);
    }
    if bytes.len() > MAX_SCREENSHOT_BYTES {
        return Err(ValidationError::ScreenshotTooLarge);
    }
    sniff_image_kind(bytes).ok_or(ValidationError::ScreenshotInvalid)
}

/// 提交前完整校验（界面即时校验与后台防御性校验共用同一规则）。
pub(crate) fn validate_request(request: &CreateFeedbackRequest) -> Result<(), ValidationError> {
    validate_description(&request.description)?;
    if request.screenshots.len() > MAX_SCREENSHOTS {
        return Err(ValidationError::TooManyScreenshots);
    }
    for shot in &request.screenshots {
        validate_screenshot_bytes(&shot.bytes)?;
    }
    if let Some(diagnostics) = &request.diagnostics
        && diagnostics.len() > MAX_DIAGNOSTICS_BYTES
    {
        return Err(ValidationError::DiagnosticsTooLarge);
    }
    Ok(())
}

/// 软件内展示的反馈处理状态（来自 GitHub Issue 标签）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FeedbackStatus {
    Received,
    Investigating,
    Fixed,
    WontFix,
}

impl FeedbackStatus {
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) const fn wire(self) -> &'static str {
        match self {
            Self::Received => "received",
            Self::Investigating => "investigating",
            Self::Fixed => "fixed",
            Self::WontFix => "wontfix",
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Received => STATUS_RECEIVED_LABEL,
            Self::Investigating => STATUS_INVESTIGATING_LABEL,
            Self::Fixed => STATUS_FIXED_LABEL,
            Self::WontFix => STATUS_WONTFIX_LABEL,
        }
    }

    pub(crate) fn from_wire(raw: &str) -> Option<Self> {
        match raw.trim() {
            "received" => Some(Self::Received),
            "investigating" => Some(Self::Investigating),
            "fixed" => Some(Self::Fixed),
            "wontfix" => Some(Self::WontFix),
            _ => None,
        }
    }

    pub(crate) fn from_label(label: &str) -> Option<Self> {
        match label.trim() {
            STATUS_RECEIVED_LABEL => Some(Self::Received),
            STATUS_INVESTIGATING_LABEL => Some(Self::Investigating),
            STATUS_FIXED_LABEL => Some(Self::Fixed),
            STATUS_WONTFIX_LABEL => Some(Self::WontFix),
            _ => None,
        }
    }
}

/// 标签 → 状态：多条状态标签并存时按 已修复 → 暂不计划 → 排查中 → 已收到 取第一条。
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn status_from_labels(labels: &[String]) -> FeedbackStatus {
    for status in [
        FeedbackStatus::Fixed,
        FeedbackStatus::WontFix,
        FeedbackStatus::Investigating,
        FeedbackStatus::Received,
    ] {
        if labels.iter().any(|label| label.trim() == status.label()) {
            return status;
        }
    }
    FeedbackStatus::Received
}

/// 官方回复（仅带「回复：」前缀的评论，前缀已剥离）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OfficialReply {
    pub body: String,
    pub created_at: Option<String>,
}

impl OfficialReply {
    fn from_value(value: &serde_json::Value) -> Option<Self> {
        let object = value.as_object()?;
        let body = object
            .get("body")
            .and_then(|item| item.as_str())
            .unwrap_or("")
            .to_string();
        let created_at = object
            .get("created_at")
            .and_then(|item| item.as_str())
            .map(str::to_string);
        Some(Self { body, created_at })
    }
}

/// 单条反馈的查询结果。
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub(crate) struct FeedbackDetail {
    pub number: u64,
    pub status: String,
    pub status_label: Option<String>,
    pub title: String,
    pub created_at: Option<String>,
    pub images: Vec<String>,
    pub replies: Vec<OfficialReply>,
}

impl FeedbackDetail {
    pub(crate) fn from_json_str(raw: &str) -> Option<Self> {
        let value: serde_json::Value = serde_json::from_str(raw).ok()?;
        let object = value.as_object()?;
        let number = object
            .get("number")
            .and_then(|item| item.as_u64())
            .unwrap_or(0);
        let status = object
            .get("status")
            .and_then(|item| item.as_str())
            .unwrap_or("")
            .to_string();
        let status_label = object
            .get("status_label")
            .and_then(|item| item.as_str())
            .map(str::to_string);
        let title = object
            .get("title")
            .and_then(|item| item.as_str())
            .unwrap_or("")
            .to_string();
        let created_at = object
            .get("created_at")
            .and_then(|item| item.as_str())
            .map(str::to_string);
        let images = object
            .get("images")
            .and_then(|item| item.as_array())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let replies = object
            .get("replies")
            .and_then(|item| item.as_array())
            .map(|items| items.iter().filter_map(OfficialReply::from_value).collect())
            .unwrap_or_default();
        Some(Self {
            number,
            status,
            status_label,
            title,
            created_at,
            images,
            replies,
        })
    }
}

impl FeedbackDetail {
    pub(crate) fn resolved_status(&self) -> FeedbackStatus {
        FeedbackStatus::from_wire(&self.status)
            .or_else(|| self.status_label.as_deref().and_then(FeedbackStatus::from_label))
            .unwrap_or(FeedbackStatus::Received)
    }
}

/// 创建反馈成功的回执（含追踪编号与不可猜测的追踪能力 token）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CreatedFeedback {
    pub number: u64,
    pub token: String,
    pub tracking_id: Option<String>,
}

impl CreatedFeedback {
    pub(crate) fn from_json_str(raw: &str) -> Option<Self> {
        let value: serde_json::Value = serde_json::from_str(raw).ok()?;
        let object = value.as_object()?;
        let number = object.get("number").and_then(|item| item.as_u64())?;
        if number == 0 {
            return None;
        }
        let token = object
            .get("token")
            .and_then(|item| item.as_str())
            .map(str::trim)
            .filter(|token| !token.is_empty())?
            .to_string();
        let tracking_id = object
            .get("tracking_id")
            .and_then(|item| item.as_str())
            .map(str::to_string);
        Some(Self {
            number,
            token,
            tracking_id,
        })
    }

    /// 界面展示的追踪编号（优先服务端回传，其次 `#IssueNumber`）。
    pub(crate) fn tracking_label(&self) -> String {
        self.tracking_id
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(|value| {
                if value.starts_with('#') {
                    value.to_string()
                } else {
                    format!("#{value}")
                }
            })
            .unwrap_or_else(|| format!("#{}", self.number))
    }
}

/// 反馈相关错误（映射为界面温和文案，不泄露令牌或上游细节）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FeedbackError {
    /// Worker 地址或服务端凭据未配置。
    NotConfigured,
    Network,
    RateLimited,
    TooLarge,
    Rejected(String),
    NotFound,
    /// 旧版本本地记录缺少追踪 token，无法安全查询（不向服务端发匿名请求）。
    MissingToken,
    Server,
}

impl FeedbackError {
    pub(crate) const fn message_key(&self) -> &'static str {
        match self {
            Self::NotConfigured => "反馈服务暂未配置，暂时无法提交或同步",
            Self::Network => "网络连接失败，请检查网络后重试",
            Self::RateLimited => "操作过于频繁，请稍后再试",
            Self::TooLarge => "提交内容超出大小限制，请精简后重试",
            Self::Rejected(_) => "提交内容未通过校验，请检查后重试",
            Self::NotFound => "未找到这条反馈，可能已被删除",
            Self::MissingToken => {
                "此记录来自旧版本，缺少追踪凭据，无法查询；请重新提交反馈"
            }
            Self::Server => "反馈服务暂时不可用，请稍后重试",
        }
    }
}

impl From<ValidationError> for FeedbackError {
    fn from(error: ValidationError) -> Self {
        Self::Rejected(error.message_key().to_string())
    }
}

/// 可测试的反馈服务接口：UI 只依赖此抽象，测试可注入假实现。
pub(crate) trait FeedbackApi: Send + Sync {
    fn create(&self, request: &CreateFeedbackRequest) -> Result<CreatedFeedback, FeedbackError>;
    fn status(&self, number: u64, token: &str) -> Result<FeedbackDetail, FeedbackError>;
    fn image(&self, url: &str, token: &str) -> Result<Vec<u8>, FeedbackError>;
}

/// 本机保存的一条反馈记录：Issue 编号 + 不可猜测的追踪 token。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FeedbackRecord {
    pub number: u64,
    /// `None` 表示旧版本本地数据遗留的无凭据记录（安全降级，不发起匿名查询）。
    pub token: Option<String>,
}

impl FeedbackRecord {
    pub(crate) fn new(number: u64, token: impl Into<String>) -> Self {
        let token = token.into().trim().to_string();
        Self {
            number,
            token: (!token.is_empty()).then_some(token),
        }
    }

    pub(crate) fn usable_token(&self) -> Option<&str> {
        self.token
            .as_deref()
            .map(str::trim)
            .filter(|token| !token.is_empty())
    }
}

/// 本机保存的「我的反馈」记录列表（不建账号、不建数据库）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FeedbackStore {
    pub records: Vec<FeedbackRecord>,
}

impl FeedbackStore {
    /// 加入一条记录（去重、最新在前、封顶 50 条）；token 为空视为旧版无凭据记录。
    pub(crate) fn add(&mut self, number: u64, token: Option<String>) {
        if number == 0 {
            return;
        }
        let token = token
            .map(|token| token.trim().to_string())
            .filter(|token| !token.is_empty());
        self.records.retain(|existing| existing.number != number);
        self.records.insert(0, FeedbackRecord { number, token });
        self.records.truncate(MAX_STORED_ISSUES);
    }

    pub(crate) fn add_record(&mut self, record: FeedbackRecord) {
        self.add(record.number, record.token);
    }

    /// 规范化反序列化/损坏数据：只保留正整数、去重、封顶。
    pub(crate) fn normalized(mut self) -> Self {
        let mut out: Vec<FeedbackRecord> = Vec::new();
        for record in self.records.drain(..) {
            if record.number == 0
                || out.iter().any(|existing| existing.number == record.number)
                || out.len() >= MAX_STORED_ISSUES
            {
                continue;
            }
            let token = record
                .token
                .map(|token| token.trim().to_string())
                .filter(|token| !token.is_empty());
            out.push(FeedbackRecord {
                number: record.number,
                token,
            });
        }
        Self { records: out }
    }

    pub(crate) fn store_path(config_dir: &Path) -> PathBuf {
        config_dir.join(STORE_FILE)
    }

    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn load(path: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
            return Self::default();
        };
        let records = if let Some(items) = value.get("records").and_then(|item| item.as_array()) {
            items
                .iter()
                .filter_map(|item| {
                    let object = item.as_object()?;
                    let number = object.get("number").and_then(|value| value.as_u64())?;
                    let token = object
                        .get("token")
                        .and_then(|value| value.as_str())
                        .map(str::to_string);
                    Some(FeedbackRecord { number, token })
                })
                .collect()
        } else {
            // 旧版 `{"issues":[1,2]}`：保留编号并标记无 token，由界面给出安全降级提示。
            value
                .get("issues")
                .and_then(|item| item.as_array())
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item.as_u64())
                        .map(|number| FeedbackRecord { number, token: None })
                        .collect()
                })
                .unwrap_or_default()
        };
        Self { records }.normalized()
    }

    #[cfg(target_family = "wasm")]
    pub(crate) fn load(_path: &Path) -> Self {
        Self::default()
    }

    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let records: Vec<serde_json::Value> = self
            .records
            .iter()
            .map(|record| {
                serde_json::json!({
                    "number": record.number,
                    "token": record.token.as_deref().unwrap_or(""),
                })
            })
            .collect();
        let json = serde_json::to_vec_pretty(&serde_json::json!({
            "version": 2,
            "records": records,
        }))
        .map_err(std::io::Error::other)?;
        // 唯一临时文件 + 原子替换；rename 失败只清理临时文件，绝不先删旧文件。
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let filename = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(STORE_FILE);
        let tmp = path.with_file_name(format!(".{filename}.{}.{unique}.tmp", std::process::id()));
        let write_result = (|| -> std::io::Result<()> {
            use std::io::Write as _;
            let mut file = std::fs::File::create(&tmp)?;
            file.write_all(&json)?;
            file.sync_all()?;
            Ok(())
        })();
        if let Err(error) = write_result {
            let _ = std::fs::remove_file(&tmp);
            return Err(error);
        }
        if let Err(error) = std::fs::rename(&tmp, path) {
            let _ = std::fs::remove_file(&tmp);
            return Err(error);
        }
        Ok(())
    }

    #[cfg(target_family = "wasm")]
    pub(crate) fn save(&self, _path: &Path) -> std::io::Result<()> {
        Ok(())
    }
}

/// 仅带「回复：」/「回复:」前缀的评论才是官方回复；返回剥离前缀后的正文。
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn parse_official_reply(raw: &str) -> Option<String> {
    let trimmed = raw.trim_start();
    let rest = trimmed
        .strip_prefix(REPLY_PREFIX)
        .or_else(|| trimmed.strip_prefix(REPLY_PREFIX_ASCII))?;
    let reply = rest.trim();
    (!reply.is_empty()).then(|| reply.to_string())
}

/// 提取 URL 的规范化 origin（scheme + host + 显式/默认端口）；拒绝 userinfo 与非法 URL。
fn url_origin_key(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "https" && scheme != "http" {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next()?.trim();
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let lower = authority.to_ascii_lowercase();
    let (host, port) = if lower.starts_with('[') {
        let end = lower.find(']')?;
        let host = &lower[..=end];
        let port = lower[end + 1..].strip_prefix(':');
        (host.to_string(), port.map(str::to_string))
    } else if let Some((host, port)) = lower.rsplit_once(':') {
        (host.to_string(), Some(port.to_string()))
    } else {
        (lower.clone(), None)
    };
    if host.is_empty() {
        return None;
    }
    let port = port.unwrap_or_else(|| {
        if scheme == "https" {
            "443".to_string()
        } else {
            "80".to_string()
        }
    });
    Some(format!("{scheme}://{host}:{port}"))
}

/// 把服务端返回的相对/绝对图片地址解析为可请求的 URL：仅允许 HTTPS 或回环 HTTP，
/// 且绝对地址必须与配置的反馈 endpoint 同源（避免跨站取图与凭据外泄）。
pub(crate) fn resolve_image_url(base: &str, url: &str) -> Option<String> {
    let base = base.trim().trim_end_matches('/');
    let url = url.trim();
    if url.is_empty() || url.starts_with("//") {
        return None;
    }
    if url.starts_with("https://") || url.starts_with("http://") {
        if !endpoint_allowed(url) {
            return None;
        }
        let base_origin = url_origin_key(base)?;
        let url_origin = url_origin_key(url)?;
        return (base_origin == url_origin).then(|| url.to_string());
    }
    let rest = url.strip_prefix('/')?;
    let joined = format!("{base}/{rest}");
    endpoint_allowed(&joined).then_some(joined)
}

/// 仅允许 HTTPS；本地回环 HTTP 供单测/本地 mock 使用。
pub(crate) fn endpoint_allowed(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    if scheme.eq_ignore_ascii_case("https") {
        return !rest.is_empty() && !rest.starts_with('/');
    }
    if !scheme.eq_ignore_ascii_case("http") {
        return false;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority
        .rsplit('@')
        .next()
        .unwrap_or(authority)
        .split(':')
        .next()
        .unwrap_or("");
    matches!(host, "127.0.0.1" | "localhost" | "::1")
}

/// 解析 Worker 地址：运行期环境变量优先，其次编译期注入，最后视为未配置。
pub(crate) fn resolve_endpoint(runtime_env: Option<&str>, compiled_env: Option<&str>) -> Option<String> {
    let pick = |raw: Option<&str>| {
        raw.map(str::trim)
            .filter(|value| !value.is_empty())
            .map(|value| value.trim_end_matches('/').to_string())
    };
    pick(runtime_env).or_else(|| pick(compiled_env))
}

#[cfg(not(target_family = "wasm"))]
pub(crate) fn configured_endpoint() -> Option<String> {
    resolve_endpoint(
        std::env::var(ENDPOINT_ENV).ok().as_deref(),
        option_env!("FULLFOLD_FEEDBACK_ENDPOINT"),
    )
}

#[cfg(target_family = "wasm")]
pub(crate) fn configured_endpoint() -> Option<String> {
    resolve_endpoint(None, None)
}

mod redact;
pub(crate) use redact::{redact_and_tail_logs, redact_log_line};

mod support;
pub(crate) use support::{collect_redacted_logs, load_store, preview_png, save_store};

#[cfg(not(target_family = "wasm"))]
mod client;
#[cfg(not(target_family = "wasm"))]
pub(crate) use client::default_feedback_api;
#[cfg(all(test, not(target_family = "wasm")))]
pub(crate) use client::{FeedbackClient, build_multipart_body};

#[cfg(test)]
#[path = "../../tests/unit/feedback_tests.rs"]
mod tests;
