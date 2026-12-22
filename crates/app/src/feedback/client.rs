//! 反馈 Worker HTTP 客户端（桌面端）：multipart 提交、状态查询与图片读取。

use std::io::Read;
use std::sync::Arc;
use std::time::Duration;

use super::{
    CreateFeedbackRequest, CreatedFeedback, FeedbackApi, FeedbackDetail, FeedbackError,
    MAX_SCREENSHOT_BYTES, TOKEN_HEADER, USER_AGENT, endpoint_allowed, resolve_image_url,
};

/// 构造提交用的 multipart/form-data 正文；不包含任何本地路径或原始文件名。
pub(crate) fn build_multipart_body(request: &CreateFeedbackRequest, boundary: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let push_field = |out: &mut Vec<u8>, name: &str, value: &str| {
        out.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        out.extend_from_slice(
            format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes(),
        );
        out.extend_from_slice(value.as_bytes());
        out.extend_from_slice(b"\r\n");
    };
    push_field(&mut out, "kind", request.kind.as_str());
    push_field(&mut out, "description", request.description.trim());
    push_field(&mut out, "app_version", request.app_version.trim());
    push_field(&mut out, "os_version", request.os_version.trim());
    for (index, shot) in request.screenshots.iter().enumerate() {
        let filename = format!("screenshot-{}.{}", index + 1, shot.kind.extension());
        out.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        out.extend_from_slice(
            format!(
                "Content-Disposition: form-data; name=\"screenshots\"; filename=\"{filename}\"\r\n"
            )
            .as_bytes(),
        );
        out.extend_from_slice(format!("Content-Type: {}\r\n\r\n", shot.kind.mime()).as_bytes());
        out.extend_from_slice(&shot.bytes);
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    out
}

/// 判断 endpoint 是否指向回环主机（`127.0.0.1` / `localhost` / `::1`）。
pub(crate) fn is_loopback_base(base: &str) -> bool {
    let Some((_, rest)) = base.trim().split_once("://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    let host = if let Some(stripped) = authority.strip_prefix('[') {
        stripped.split(']').next().unwrap_or("")
    } else {
        authority.split(':').next().unwrap_or("")
    };
    host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "::1"
}

fn parse_error_code(body: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    value
        .get("error")
        .and_then(|error| error.as_str())
        .map(str::to_string)
}

fn classify_response(status: u16, response: ureq::Response) -> FeedbackError {
    let body = response.into_string().unwrap_or_default();
    let code = parse_error_code(&body).unwrap_or_else(|| format!("http_{status}"));
    match status {
        404 => FeedbackError::NotFound,
        413 => FeedbackError::TooLarge,
        429 => FeedbackError::RateLimited,
        503 => FeedbackError::NotConfigured,
        400 => FeedbackError::Rejected(code),
        _ => FeedbackError::Server,
    }
}

/// 反馈 Worker 客户端；实现 [`FeedbackApi`] 便于界面与测试解耦。
pub(crate) struct FeedbackClient {
    base: String,
    agent: ureq::Agent,
}

impl FeedbackClient {
    pub(crate) fn from_env() -> Result<Self, FeedbackError> {
        let base = super::configured_endpoint().ok_or(FeedbackError::NotConfigured)?;
        Self::new(&base)
    }

    pub(crate) fn new(base: &str) -> Result<Self, FeedbackError> {
        let base = base.trim().trim_end_matches('/').to_string();
        if !endpoint_allowed(&base) {
            return Err(FeedbackError::NotConfigured);
        }
        let connect = Duration::from_secs(15);
        let read = Duration::from_secs(60);
        // 回环地址（本地 mock / 本机服务）必须直连：系统或手动代理会把本地请求
        // 劫持到代理端口，导致并行测试或本机联调偶发 Network 失败。
        let agent = if is_loopback_base(&base) {
            fullfold_core::net::direct_agent_with_timeouts(connect, read, 2)
        } else {
            fullfold_core::net::agent_with_timeouts(connect, read, 2)
        };
        Ok(Self { base, agent })
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.base, path)
    }

    fn send_create(&self, request: &CreateFeedbackRequest) -> Result<CreatedFeedback, FeedbackError> {
        let nanos = web_time::SystemTime::now()
            .duration_since(web_time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let boundary = format!("----FullfoldFeedback{nanos}{}", std::process::id());
        let body = build_multipart_body(request, &boundary);
        let response = self
            .agent
            .post(&self.url("/v1/feedback"))
            .set(
                "Content-Type",
                &format!("multipart/form-data; boundary={boundary}"),
            )
            .set("Accept", "application/json")
            .set("User-Agent", USER_AGENT)
            .send_bytes(&body);
        match response {
            Ok(response) => {
                let text = response
                    .into_string()
                    .map_err(|_| FeedbackError::Network)?;
                CreatedFeedback::from_json_str(&text).ok_or(FeedbackError::Server)
            }
            Err(ureq::Error::Status(status, response)) => {
                Err(classify_response(status, response))
            }
            Err(ureq::Error::Transport(_)) => Err(FeedbackError::Network),
        }
    }

    fn send_status(&self, number: u64, token: &str) -> Result<FeedbackDetail, FeedbackError> {
        let token = token.trim();
        if token.is_empty() {
            return Err(FeedbackError::MissingToken);
        }
        let response = self
            .agent
            .get(&self.url(&format!("/v1/feedback/{number}")))
            .set("Accept", "application/json")
            .set(TOKEN_HEADER, token)
            .set("User-Agent", USER_AGENT)
            .call();
        match response {
            Ok(response) => {
                let text = response
                    .into_string()
                    .map_err(|_| FeedbackError::Network)?;
                let detail =
                    FeedbackDetail::from_json_str(&text).ok_or(FeedbackError::Server)?;
                if detail.number == 0 {
                    Ok(FeedbackDetail {
                        number,
                        ..detail
                    })
                } else {
                    Ok(detail)
                }
            }
            Err(ureq::Error::Status(status, response)) => {
                Err(classify_response(status, response))
            }
            Err(ureq::Error::Transport(_)) => Err(FeedbackError::Network),
        }
    }

    fn send_image(&self, url: &str, token: &str) -> Result<Vec<u8>, FeedbackError> {
        let target = resolve_image_url(&self.base, url).ok_or(FeedbackError::Server)?;
        let mut request = self.agent.get(&target).set("User-Agent", USER_AGENT);
        let token = token.trim();
        if !token.is_empty() {
            request = request.set(TOKEN_HEADER, token);
        }
        let response = request.call();
        match response {
            Ok(response) => {
                let mut bytes = Vec::new();
                let mut reader = response.into_reader();
                let max = (MAX_SCREENSHOT_BYTES + 1) as u64;
                reader
                    .by_ref()
                    .take(max)
                    .read_to_end(&mut bytes)
                    .map_err(|_| FeedbackError::Network)?;
                if bytes.len() > MAX_SCREENSHOT_BYTES {
                    return Err(FeedbackError::TooLarge);
                }
                Ok(bytes)
            }
            Err(ureq::Error::Status(status, response)) => {
                Err(classify_response(status, response))
            }
            Err(ureq::Error::Transport(_)) => Err(FeedbackError::Network),
        }
    }
}

impl FeedbackApi for FeedbackClient {
    fn create(&self, request: &CreateFeedbackRequest) -> Result<CreatedFeedback, FeedbackError> {
        self.send_create(request)
    }

    fn status(&self, number: u64, token: &str) -> Result<FeedbackDetail, FeedbackError> {
        self.send_status(number, token)
    }

    fn image(&self, url: &str, token: &str) -> Result<Vec<u8>, FeedbackError> {
        self.send_image(url, token)
    }
}

/// 默认接口实现：本地 Worker 地址未配置时返回 [`FeedbackError::NotConfigured`]，
/// 由 UI 给出温和提示，同时保持 [`FeedbackApi`] 可注入测试替身。
pub(crate) fn default_feedback_api() -> Result<Arc<dyn FeedbackApi>, FeedbackError> {
    FeedbackClient::from_env().map(|client| Arc::new(client) as Arc<dyn FeedbackApi>)
}
