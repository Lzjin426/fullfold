//! Fullfold本地桥。
//!
//! 浏览器扩展只能访问 `127.0.0.1` 的 HTTP/1.1 接口；本 crate 负责端口探测、
//! 配对码、Bearer token、请求限额与把捕获载荷转交给 app 线程。
//! 桥本身不写图库：捕获请求通过 channel 交给 app，由 app 调 `fullfold-core`。

#![deny(missing_docs)]

mod extension_reports;

#[cfg(not(target_family = "wasm"))]
mod http;
mod pair_request;
mod pairing;
#[cfg(not(target_family = "wasm"))]
mod token;
#[cfg(not(target_family = "wasm"))]
mod video;
#[cfg(not(target_family = "wasm"))]
mod wire;

#[cfg(not(target_family = "wasm"))]
use std::io;
#[cfg(not(target_family = "wasm"))]
use std::net::Ipv4Addr;
use std::net::SocketAddr;
use std::sync::mpsc::SyncSender;
#[cfg(not(target_family = "wasm"))]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(not(target_family = "wasm"))]
use std::sync::mpsc::Sender;
use std::sync::Arc;
#[cfg(not(target_family = "wasm"))]
use std::sync::Mutex;
#[cfg(not(target_family = "wasm"))]
use std::thread::{self, JoinHandle};
use std::time::Duration;

pub use extension_reports::{
    load_extension_reports, reports_path, ExtensionBrowserReport, ExtensionInfo,
};
pub use pair_request::{
    PairRequestInfo, PairRequestSink, DEFAULT_PAIR_REQUEST_TTL, PAIR_REQUEST_COOLDOWN,
};
pub use pairing::PairCodeState;
#[cfg(not(target_family = "wasm"))]
pub use video::{
    VideoCaptureRequest, VideoCaptureSink, VideoPlatform, VideoSessionCookies, VideoSubmitOutcome,
};
pub use fullfold_core::{CapturePayload, CaptureReport};

use std::path::{Path, PathBuf};
use pair_request::PairRequestState;
use pairing::PairState;
#[cfg(not(target_family = "wasm"))]
use token::{generate_token, TokenStore};

/// 桥协议版本：4 起提供视频捕获（`/v1/capture/video`）与一次性登录态会话
/// （`/v1/video/session-cookies`）；旧扩展按 `protocol >= 1` 继续兼容存图与文章。
pub const PROTOCOL_VERSION: u32 = 4;
/// 正式版端口探测范围起点。
pub const PORT_RANGE_START: u16 = 47800;
/// 正式版端口探测范围终点（含）。
pub const PORT_RANGE_END: u16 = 47809;
/// 开发版（Fullfold Dev）端口探测范围起点。
///
/// 与正式版端口段完全不相交：两个版本同时运行时各用各的端口段，扩展先探测正式版
/// 端口段、再探测开发版端口段，不会把剪藏发到错误的进程。
pub const DEV_PORT_RANGE_START: u16 = 47810;
/// 开发版端口探测范围终点（含）。
pub const DEV_PORT_RANGE_END: u16 = 47819;
/// HTTP 请求体上限：64MB（兼容扩展内联上传多张高清图片字节）。
pub const MAX_BODY_BYTES: usize = 64 * 1024 * 1024;
/// 页面批量存图数量上限（既有契约，不能随文章快照放宽）。
pub const MAX_PAGE_IMAGES: usize = 50;
/// 文章/整页快照图片数量上限。
pub const MAX_ARTICLE_IMAGES: usize = 500;
/// 兼容旧调用：文章图片数量上限。
pub const MAX_IMAGES: usize = MAX_ARTICLE_IMAGES;
/// 文章 Markdown 上限：1MB。
pub const MAX_MARKDOWN_BYTES: usize = 1024 * 1024;
/// 文章 HTML 上限：16MB（高保真整页快照会内联样式表，体积远大于正文片段）。
pub const MAX_HTML_BYTES: usize = 16 * 1024 * 1024;
/// 配对码默认有效期。
pub const DEFAULT_PAIR_CODE_TTL: Duration = Duration::from_secs(300);

/// 暴露给扩展弹窗的文件夹摘要。
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct BridgeFolder {
    /// 文件夹 ID。
    pub id: String,
    /// 名称。
    pub name: String,
    /// 父文件夹 ID。
    pub parent: Option<String>,
    /// 自定义图标颜色 `#RRGGBB`；`None` 表示按 id 哈希取色。
    pub color: Option<String>,
}

/// 桥暴露给 app 的库状态。
#[derive(Debug, Clone, Default)]
pub struct BridgeStatus {
    /// 当前打开的库 ID；没有库时为 `None`。
    pub library: Option<String>,
    /// 当前收件箱数量。
    pub inbox: usize,
    /// 当前库的文件夹列表（供扩展弹窗直接归类）。
    pub folders: Vec<BridgeFolder>,
    /// 当前库的常用标签列表（供扩展弹窗直接打标）。
    pub tags: Vec<String>,
}

/// app 侧状态提供者；每次 health/status/check 请求都会调用。
pub trait StatusProvider: Send + Sync {
    /// 返回当前库与收件箱数。
    fn status(&self) -> BridgeStatus;
    /// 检查某个 URL 是否已保存，已保存时返回条目 ID。
    fn check_url(&self, url: &str) -> Option<String> {
        let _ = url;
        None
    }
}

impl<F> StatusProvider for F
where
    F: Fn() -> BridgeStatus + Send + Sync,
{
    fn status(&self) -> BridgeStatus {
        self()
    }
}

/// `POST /open-item` 的桌面端处理器：把「在 Fullfold 中打开」落到主窗口。
pub trait OpenItemHandler: Send + Sync {
    /// 打开指定条目；条目不存在或窗口不可用时返回错误文本。
    fn open(&self, id: &str) -> Result<(), String>;
}

impl<F> OpenItemHandler for F
where
    F: Fn(&str) -> Result<(), String> + Send + Sync,
{
    fn open(&self, id: &str) -> Result<(), String> {
        self(id)
    }
}

/// 转交给 app 线程的一条捕获请求。
#[derive(Debug)]
pub struct CaptureRequest {
    /// 已通过协议/限额校验的捕获载荷。
    pub payload: CapturePayload,
    /// app 处理后回传核心库结果，或错误文本。
    pub reply: SyncSender<Result<CaptureReport, String>>,
}

/// 启动桥的配置。
#[cfg(not(target_family = "wasm"))]
pub struct BridgeConfig {
    /// app 生成的 6 位配对码。
    pub pair_code: String,
    /// 配对码有效期；生产用 5 分钟。
    pub pair_code_ttl: Duration,
    /// 桌面端身份标签：`"release"` 或 `"dev"`，经 `/v1/health` 暴露给扩展显示。
    pub edition: String,
    /// 软件内置的最新插件版本，经 `/v1/health` 暴露给插件判断自己是否落后。
    pub extension_version: Option<String>,
    /// 捕获请求发送端；app 持有接收端。
    pub capture_tx: Sender<CaptureRequest>,
    /// 库与收件箱状态。
    pub status: Arc<dyn StatusProvider>,
    /// token 持久化路径；无库时为 `None`（只在内存）。
    pub token_path: Option<PathBuf>,
    /// 插件版本上报的持久化路径（app 配置目录）；`None` 时只保存在内存。
    pub extension_reports_path: Option<PathBuf>,
    /// 端口探测范围（含两端）：正式版默认 47800–47809，开发版传 47810–47819。
    pub port_range: (u16, u16),
    /// 测试可覆盖绑定地址；`None` 时在 `port_range` 内探测。
    pub bind_addr: Option<SocketAddr>,
    /// 视频捕获请求的消费者；`None` 时使用内置回执桩（M1 语义）。
    pub video_sink: Option<Arc<dyn VideoCaptureSink>>,
    /// 「在 Fullfold 中打开」处理器；`None` 时该端点返回 503。
    pub open_item: Option<Arc<dyn OpenItemHandler>>,
    /// 自动配对请求有效期（默认 60 秒）。
    pub pair_request_ttl: Duration,
    /// 自动配对请求防抖间隔（默认 1.5 秒）。
    pub pair_request_cooldown: Duration,
    /// 新自动配对请求创建时的桌面端通知回调。
    pub pair_request_sink: Option<Arc<dyn PairRequestSink>>,
}

#[cfg(not(target_family = "wasm"))]
impl BridgeConfig {
    /// 以默认 5 分钟有效期创建配置。
    pub fn new(
        pair_code: impl Into<String>,
        capture_tx: Sender<CaptureRequest>,
        status: Arc<dyn StatusProvider>,
    ) -> Self {
        Self {
            pair_code: pair_code.into(),
            pair_code_ttl: DEFAULT_PAIR_CODE_TTL,
            edition: "release".to_string(),
            extension_version: None,
            capture_tx,
            status,
            token_path: None,
            extension_reports_path: None,
            port_range: (PORT_RANGE_START, PORT_RANGE_END),
            bind_addr: None,
            video_sink: None,
            open_item: None,
            pair_request_ttl: DEFAULT_PAIR_REQUEST_TTL,
            pair_request_cooldown: PAIR_REQUEST_COOLDOWN,
            pair_request_sink: None,
        }
    }

    /// 设置 token 持久化路径。
    pub fn with_token_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.token_path = Some(path.into());
        self
    }

    /// 覆盖端口探测范围（开发版传 47810–47819；闭区间，首尾写反时启动直接返回 `NoPort`）。
    pub fn with_port_range(mut self, start: u16, end: u16) -> Self {
        self.port_range = (start, end);
        self
    }

    /// 覆盖绑定地址（测试用；生产不要设置）。
    pub fn with_bind_addr(mut self, addr: SocketAddr) -> Self {
        self.bind_addr = Some(addr);
        self
    }

    /// 覆盖配对码有效期（测试用）。
    pub fn with_pair_code_ttl(mut self, ttl: Duration) -> Self {
        self.pair_code_ttl = ttl;
        self
    }

    /// 覆盖 `/v1/health` 返回的身份标签（app 传 `edition::current().tag()`）。
    pub fn with_edition(mut self, edition: impl Into<String>) -> Self {
        self.edition = edition.into();
        self
    }

    /// 设置软件内置的最新插件版本（app 传编译期 manifest 版本）；插件弹窗据此提示升级。
    pub fn with_extension_version(mut self, version: Option<String>) -> Self {
        self.extension_version = version;
        self
    }

    /// 设置插件版本上报的持久化路径（app 配置目录，与用户图库无关）。
    pub fn with_extension_reports_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.extension_reports_path = Some(path.into());
        self
    }

    /// 注入视频捕获请求的消费者（app / video-core 的真实下载队列）。
    ///
    /// 不注入时桥返回 M1 回执（`202 {job_id}`）但不保留请求本体；
    /// 接入真实队列前该能力只用于协议联调。
    pub fn with_video_sink(mut self, sink: Arc<dyn VideoCaptureSink>) -> Self {
        self.video_sink = Some(sink);
        self
    }

    /// 注入「在 Fullfold 中打开」处理器（扩展保存成功后一键跳转桌面端条目）。
    pub fn with_open_item(mut self, handler: Arc<dyn OpenItemHandler>) -> Self {
        self.open_item = Some(handler);
        self
    }

    /// 覆盖自动配对请求有效期（测试用；生产为 60 秒）。
    pub fn with_pair_request_ttl(mut self, ttl: Duration) -> Self {
        self.pair_request_ttl = ttl;
        self
    }

    /// 覆盖自动配对请求防抖间隔（测试用）。
    pub fn with_pair_request_cooldown(mut self, cooldown: Duration) -> Self {
        self.pair_request_cooldown = cooldown;
        self
    }

    /// 注入新自动配对请求回调（桌面端顶部确认条）。
    pub fn with_pair_request_sink(mut self, sink: Arc<dyn PairRequestSink>) -> Self {
        self.pair_request_sink = Some(sink);
        self
    }
}

/// 网页演示的桥句柄空桩：浏览器里没有本地桥，应用从不构造它。
#[cfg(target_family = "wasm")]
pub struct BridgeHandle {
    status: Arc<dyn StatusProvider>,
}

#[cfg(target_family = "wasm")]
impl BridgeHandle {
    /// 占位监听地址。
    pub fn addr(&self) -> SocketAddr {
        SocketAddr::from(([127, 0, 0, 1], 0))
    }

    /// 占位配对码。
    pub fn pair_code(&self) -> PairCodeState {
        PairState::new("000000", Duration::ZERO).snapshot()
    }

    /// 网页版没有配对流程。
    pub fn refresh_pair_code(&self) -> String {
        "000000".to_string()
    }

    /// 当前库状态。
    pub fn status(&self) -> BridgeStatus {
        self.status.status()
    }

    /// 网页演示没有浏览器插件上报。
    pub fn extension_info(&self) -> ExtensionInfo {
        ExtensionInfo::default()
    }

    // 网页演示没有视频登录态会话：`/v1/video/session-cookies` 与 `video` 模块
    // 都是原生端能力，wasm 下不暴露这三个方法。

    /// 网页演示没有已配对浏览器。
    pub fn revoke_all_tokens(&self) -> Result<(), String> {
        Ok(())
    }

    /// 网页演示没有自动配对请求。
    pub fn pending_pair_request(&self) -> Option<PairRequestInfo> {
        None
    }

    /// 网页演示没有自动配对请求。
    pub fn approve_pair_request(&self, _request_id: &str) -> Result<(), String> {
        Ok(())
    }

    /// 网页演示没有自动配对请求。
    pub fn reject_pair_request(&self, _request_id: &str) -> Result<(), String> {
        Ok(())
    }
}

/// 桥启动后的控制句柄。drop 时停止 accept 线程。
#[cfg(not(target_family = "wasm"))]
pub struct BridgeHandle {
    addr: SocketAddr,
    pair: Arc<Mutex<PairState>>,
    pair_ttl: Duration,
    status: Arc<dyn StatusProvider>,
    extension: Arc<Mutex<extension_reports::ExtensionRegistry>>,
    video_session: Arc<video::VideoSessionSlot>,
    pair_requests: Arc<Mutex<PairRequestState>>,
    tokens: Arc<TokenStore>,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

#[cfg(not(target_family = "wasm"))]
impl BridgeHandle {
    /// 实际监听地址。
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// 当前配对码及剩余有效期；用过的码也会返回。
    pub fn pair_code(&self) -> PairCodeState {
        self.pair
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .snapshot()
    }

    /// 生成并启用新的 6 位配对码。
    pub fn refresh_pair_code(&self) -> String {
        let code = generate_pair_code();
        self.set_pair_code(&code).expect("生成的配对码必然合法");
        code
    }

    /// 启用 app 指定的 6 位配对码；重置过期时间与一次性状态。
    pub fn set_pair_code(&self, code: &str) -> Result<(), BridgeError> {
        if !is_valid_pair_code(code) {
            return Err(BridgeError::InvalidPairCode);
        }
        let mut pair = self
            .pair
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *pair = PairState::new(code, self.pair_ttl);
        Ok(())
    }

    /// 当前库状态。
    pub fn status(&self) -> BridgeStatus {
        self.status.status()
    }

    /// 各浏览器的最近插件版本与连接时间；从未上报过的浏览器不出现在列表里。
    pub fn extension_info(&self) -> ExtensionInfo {
        self.extension
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .info()
    }

    /// 取指定平台未过期的登录态会话（克隆，不消费；TTL 30 分钟，可重试复用）。
    /// 过期会话自动清空；桥不落盘、不回显。
    pub fn video_session_for(&self, platform: &str) -> Option<VideoSessionCookies> {
        self.video_session.get(platform)
    }

    /// 下载用完或用户主动清空时移除该平台会话。
    pub fn clear_video_session(&self, platform: &str) {
        self.video_session.clear(platform);
    }

    /// 是否已收到指定平台待用的登录态（不取走）；供界面显示就绪状态。
    pub fn has_video_session(&self, platform: &str) -> bool {
        self.video_session.has(platform)
    }

    /// 清除全部已配对浏览器（撤销所有 token 并落盘）。
    pub fn revoke_all_tokens(&self) -> Result<(), String> {
        self.tokens.revoke_all().map_err(|error| error.to_string())
    }

    /// 当前待确认的自动配对请求；没有或已过期返回 `None`。
    pub fn pending_pair_request(&self) -> Option<PairRequestInfo> {
        self.pair_requests
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .pending_info()
    }

    /// 允许一条待确认请求：签发并持久化正式 token，同时记录浏览器版本。
    pub fn approve_pair_request(&self, request_id: &str) -> Result<(), String> {
        let mut requests = self
            .pair_requests
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // 先校验再签发 token：无效/已过期/已处理的请求不能留下孤儿 token。
        requests
            .check_pending(request_id)
            .map_err(|error| error.to_string())?;
        let token = generate_token();
        self.tokens
            .add(&token)
            .map_err(|error| error.to_string())?;
        let (browser, version) = requests
            .approve(request_id, token)
            .map_err(|error| error.to_string())?;
        drop(requests);
        let mut registry = self
            .extension
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        registry.record(&browser, version.as_deref(), std::time::SystemTime::now());
        Ok(())
    }

    /// 拒绝一条待确认请求（不签发 token）。
    pub fn reject_pair_request(&self, request_id: &str) -> Result<(), String> {
        self.pair_requests
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .reject(request_id)
            .map_err(|error| error.to_string())
    }

    /// 停止 accept 循环；可重复调用。
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

#[cfg(not(target_family = "wasm"))]
impl Drop for BridgeHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// 启动桥；先加载 token，再探测端口并启动后台线程。
#[cfg(not(target_family = "wasm"))]
pub fn start(config: BridgeConfig) -> Result<BridgeHandle, BridgeError> {
    if !is_valid_pair_code(&config.pair_code) {
        return Err(BridgeError::InvalidPairCode);
    }
    let token_store = Arc::new(TokenStore::load(config.token_path)?);
    let (listener, addr) = bind_listener(config.bind_addr, config.port_range)?;
    let pair = Arc::new(Mutex::new(PairState::new(
        &config.pair_code,
        config.pair_code_ttl,
    )));
    let stop = Arc::new(AtomicBool::new(false));
    let extension = Arc::new(Mutex::new(extension_reports::ExtensionRegistry::load(
        config.extension_reports_path.clone(),
    )));
    let video_session = Arc::new(video::VideoSessionSlot::default());
    let pair_requests = Arc::new(Mutex::new(PairRequestState::new(
        config.pair_request_ttl,
        config.pair_request_cooldown,
    )));
    let pair_request_ttl = config.pair_request_ttl;
    let pair_request_sink = config.pair_request_sink.clone();
    let video_sink: Arc<dyn VideoCaptureSink> = config
        .video_sink
        .clone()
        .unwrap_or_else(|| Arc::new(video::ReceiptVideoSink::new()));
    let state = http::ServerState {
        pair: pair.clone(),
        tokens: token_store.clone(),
        status: config.status.clone(),
        capture_tx: config.capture_tx,
        edition: config.edition,
        extension_version: config.extension_version,
        extension: extension.clone(),
        video_sink,
        video_session: video_session.clone(),
        open_item: config.open_item.clone(),
        pair_requests: pair_requests.clone(),
        pair_request_ttl,
        pair_request_sink,
    };
    let stop_thread = stop.clone();
    let join = thread::Builder::new()
        .name("fullfold-bridge-http".to_string())
        .spawn(move || http::serve(listener, state, stop_thread))?;

    Ok(BridgeHandle {
        addr,
        pair,
        pair_ttl: config.pair_code_ttl,
        status: config.status,
        extension,
        video_session,
        pair_requests,
        tokens: token_store,
        stop,
        join: Some(join),
    })
}

#[cfg(not(target_family = "wasm"))]
fn bind_listener(
    override_addr: Option<SocketAddr>,
    port_range: (u16, u16),
) -> Result<(std::net::TcpListener, SocketAddr), BridgeError> {
    if let Some(addr) = override_addr {
        let listener = std::net::TcpListener::bind(addr)?;
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;
        return Ok((listener, addr));
    }
    let host = Ipv4Addr::LOCALHOST;
    for port in port_candidates(port_range) {
        match std::net::TcpListener::bind((host, port)) {
            Ok(listener) => {
                listener.set_nonblocking(true)?;
                let addr = listener.local_addr()?;
                return Ok((listener, addr));
            }
            Err(error) if error.kind() == io::ErrorKind::AddrInUse => continue,
            Err(error) => return Err(BridgeError::Io(error)),
        }
    }
    Err(BridgeError::NoPort {
        start: port_range.0,
        end: port_range.1,
    })
}

/// 端口探测顺序：闭区间内从小到大；范围写反时为空（启动即报 `NoPort`）。
#[cfg(not(target_family = "wasm"))]
fn port_candidates((start, end): (u16, u16)) -> impl Iterator<Item = u16> {
    start..=end
}

/// 生成 6 位数字配对码。
#[cfg(not(target_family = "wasm"))]
pub fn generate_pair_code() -> String {
    let mut bytes = [0u8; 4];
    if getrandom::fill(&mut bytes).is_err() {
        // 极端情况下退回时间低位，仍保证 6 位。
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.subsec_nanos())
            .unwrap_or(0);
        return format!("{:06}", nanos % 1_000_000);
    }
    format!("{:06}", u32::from_le_bytes(bytes) % 1_000_000)
}

/// 6 位 ASCII 数字。
pub fn is_valid_pair_code(code: &str) -> bool {
    code.len() == 6 && code.bytes().all(|byte| byte.is_ascii_digit())
}

/// 库的 token 文件路径：优先 `<root>/.fullfold/bridge.json`，若存在旧 `.fullfold` 则向后兼容。
#[cfg(not(target_family = "wasm"))]
pub fn token_path_for(library_root: impl AsRef<Path>) -> PathBuf {
    fullfold_core::meta_dir(library_root.as_ref()).join("bridge.json")
}

/// 网页演示没有本地桥与 token 文件，路径只用于界面占位。
#[cfg(target_family = "wasm")]
pub fn token_path_for(library_root: impl AsRef<Path>) -> PathBuf {
    library_root.as_ref().join(".fullfold").join("bridge.json")
}

/// 桥错误。
#[cfg(not(target_family = "wasm"))]
#[derive(Debug, thiserror::Error)]
pub enum BridgeError {
    /// 网络或文件 IO 失败。
    #[error("IO 失败：{0}")]
    Io(#[from] io::Error),
    /// 端口探测范围内全部被占用。
    #[error("端口 {start}–{end} 全部被占用")]
    NoPort {
        /// 探测范围起点。
        start: u16,
        /// 探测范围终点（含）。
        end: u16,
    },
    /// 配对码不是 6 位数字。
    #[error("配对码必须是 6 位数字")]
    InvalidPairCode,
    /// token 文件读写失败。
    #[error("token 文件：{0}")]
    TokenStore(String),
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read as _, Write as _};
    use std::net::TcpStream;
    use std::sync::Arc;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    fn status() -> Arc<dyn StatusProvider> {
        Arc::new(|| BridgeStatus::default())
    }

    /// 测试用最小 HTTP/1.1 客户端：发一整段请求并读回整个响应。
    fn http_request(addr: SocketAddr, request: &str) -> String {
        let mut stream = TcpStream::connect(addr).expect("连接桥失败");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        response
    }

    #[test]
    fn bridge_records_each_browser_and_exposes_bundled_version() {
        let dir = tempfile::tempdir().expect("临时目录");
        let reports_path = extension_reports::reports_path(dir.path());
        let (tx, _rx) = channel();
        let config = BridgeConfig::new("123456", tx, status())
            .with_bind_addr(SocketAddr::from(([127, 0, 0, 1], 0)))
            .with_extension_reports_path(reports_path.clone())
            .with_extension_version(Some("0.2.1".to_string()));
        let handle = start(config).expect("启动桥失败");
        let addr = handle.addr();

        let health = http_request(
            addr,
            "GET /v1/health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
        );
        assert!(
            health.contains("\"extension_version\":\"0.2.1\""),
            "health 必须暴露内置插件版本：{health}"
        );

        let pair_body = r#"{"code":"123456"}"#;
        let pair = http_request(
            addr,
            &format!(
                "POST /v1/pair HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{pair_body}",
                pair_body.len()
            ),
        );
        let body = pair.split_once("\r\n\r\n").expect("配对响应缺少 body").1;
        let token = serde_json::from_str::<serde_json::Value>(body).unwrap()["token"]
            .as_str()
            .expect("配对响应缺少 token")
            .to_string();

        let chrome = http_request(
            addr,
            &format!(
                "GET /v1/status HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nX-Fullfold-Extension: 0.2.0\r\nX-Fullfold-Browser: chrome\r\nConnection: close\r\n\r\n"
            ),
        );
        assert!(chrome.starts_with("HTTP/1.1 200"), "status 失败：{chrome}");
        // 不带头的老插件按 User-Agent 归类；版本较新，不能覆盖 Chrome 的旧版本。
        let edge = http_request(
            addr,
            &format!(
                "GET /v1/status HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nX-Fullfold-Extension: 0.2.1\r\nUser-Agent: Mozilla/5.0 Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0\r\nConnection: close\r\n\r\n"
            ),
        );
        assert!(edge.starts_with("HTTP/1.1 200"), "status 失败：{edge}");

        let info = handle.extension_info();
        assert_eq!(info.browsers.len(), 2, "两个浏览器必须分别记录");
        assert_eq!(info.browsers["chrome"].version.as_deref(), Some("0.2.0"));
        assert_eq!(info.browsers["edge"].version.as_deref(), Some("0.2.1"));

        // 版本变化立即落盘，供下次启动的提示判定。
        let persisted = extension_reports::load_extension_reports(&reports_path);
        assert_eq!(persisted.len(), 2);
        assert!(persisted
            .iter()
            .any(|report| report.browser == "chrome" && report.version.as_deref() == Some("0.2.0")));
    }

    #[test]
    fn dev_port_range_is_disjoint_from_release_range() {
        assert_eq!((PORT_RANGE_START, PORT_RANGE_END), (47800, 47809));
        assert_eq!((DEV_PORT_RANGE_START, DEV_PORT_RANGE_END), (47810, 47819));
        assert!(
            PORT_RANGE_END < DEV_PORT_RANGE_START,
            "两个版本同时运行时不能抢同一批端口"
        );
    }

    #[test]
    fn port_candidates_stay_inside_the_configured_range() {
        let ports: Vec<u16> =
            port_candidates((DEV_PORT_RANGE_START, DEV_PORT_RANGE_END)).collect();
        assert_eq!(ports.len(), 10);
        assert_eq!(ports.first().copied(), Some(DEV_PORT_RANGE_START));
        assert_eq!(ports.last().copied(), Some(DEV_PORT_RANGE_END));
        assert!(port_candidates((50000, 49999)).next().is_none());
    }

    #[test]
    fn config_defaults_to_release_range_and_accepts_dev_range() {
        let (tx, _rx) = channel();
        let config = BridgeConfig::new("123456", tx, status());
        assert_eq!(config.port_range, (PORT_RANGE_START, PORT_RANGE_END));
        assert_eq!(config.edition, "release");
        assert_eq!(config.extension_version, None);
        assert_eq!(config.extension_reports_path, None);

        let (tx, _rx) = channel();
        let config = BridgeConfig::new("123456", tx, status())
            .with_port_range(DEV_PORT_RANGE_START, DEV_PORT_RANGE_END)
            .with_edition("dev")
            .with_extension_version(Some("0.2.1".to_string()))
            .with_extension_reports_path(std::path::PathBuf::from("/tmp/reports.json"));
        assert_eq!(config.port_range, (DEV_PORT_RANGE_START, DEV_PORT_RANGE_END));
        assert_eq!(config.edition, "dev");
        assert_eq!(config.extension_version.as_deref(), Some("0.2.1"));
        assert_eq!(
            config.extension_reports_path.as_deref(),
            Some(std::path::Path::new("/tmp/reports.json"))
        );
    }

    #[test]
    fn no_port_error_reports_the_probed_range() {
        let error = BridgeError::NoPort {
            start: DEV_PORT_RANGE_START,
            end: DEV_PORT_RANGE_END,
        };
        assert_eq!(error.to_string(), "端口 47810–47819 全部被占用");
    }

    // ---------- 视频捕获与一次性登录态会话（M1，协议 4） ----------

    fn status_with_library() -> Arc<dyn StatusProvider> {
        Arc::new(|| BridgeStatus {
            library: Some("lib-test".to_string()),
            ..BridgeStatus::default()
        })
    }

    fn pair_for_token(addr: SocketAddr) -> String {
        let pair_body = r#"{"code":"123456"}"#;
        let pair = http_request(
            addr,
            &format!(
                "POST /v1/pair HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{pair_body}",
                pair_body.len()
            ),
        );
        assert!(pair.starts_with("HTTP/1.1 200"), "配对失败：{pair}");
        response_json(&pair)["token"]
            .as_str()
            .expect("配对响应缺少 token")
            .to_string()
    }

    fn json_post(addr: SocketAddr, path: &str, token: Option<&str>, body: &str) -> String {
        let auth = token
            .map(|token| format!("Authorization: Bearer {token}\r\n"))
            .unwrap_or_default();
        http_request(
            addr,
            &format!(
                "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n{auth}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            ),
        )
    }

    fn response_json(response: &str) -> serde_json::Value {
        let body = response
            .split_once("\r\n\r\n")
            .expect("响应缺少 body")
            .1;
        serde_json::from_str(body).expect("响应不是 JSON")
    }

    struct RecordingSink {
        seen: Arc<Mutex<Vec<VideoCaptureRequest>>>,
    }

    impl VideoCaptureSink for RecordingSink {
        fn submit(
            &self,
            request: VideoCaptureRequest,
        ) -> Result<VideoSubmitOutcome, String> {
            self.seen.lock().unwrap().push(request);
            Ok(VideoSubmitOutcome {
                job_id: "job-42".to_string(),
                need_session: Some("xiaohongshu".to_string()),
            })
        }
    }

    #[test]
    fn health_advertises_protocol_4_and_video_capability() {
        let (tx, _rx) = channel();
        let config = BridgeConfig::new("123456", tx, status())
            .with_bind_addr(SocketAddr::from(([127, 0, 0, 1], 0)));
        let handle = start(config).expect("启动桥失败");
        let health = http_request(
            handle.addr(),
            "GET /v1/health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
        );
        assert!(health.starts_with("HTTP/1.1 200"), "health 失败：{health}");
        let value = response_json(&health);
        assert_eq!(value["protocol"], 4, "协议版本必须升到 4");
        assert_eq!(
            value["capabilities"]["video_capture"], true,
            "旧桌面端没有该能力位 → 扩展不显示存视频菜单"
        );
        assert_eq!(
            value["capabilities"]["video_drag_download"], true,
            "拖拽视频松手后自动下载能力位"
        );
    }

    #[test]
    fn video_capture_requires_bearer_token_and_open_library() {
        let (tx, _rx) = channel();
        let no_library_handle = start(
            BridgeConfig::new("123456", tx, status())
                .with_bind_addr(SocketAddr::from(([127, 0, 0, 1], 0))),
        )
        .expect("启动桥失败");
        let body = r#"{"page_url":"https://x.com/a/status/1","title":"t","platform":"x","captured_at":"2026-12-12T20:00:00Z"}"#;
        let unauthorized = json_post(no_library_handle.addr(), "/v1/capture/video", None, body);
        assert!(unauthorized.starts_with("HTTP/1.1 401"), "无令牌必须 401：{unauthorized}");
        let token = pair_for_token(no_library_handle.addr());
        let no_library = json_post(no_library_handle.addr(), "/v1/capture/video", Some(&token), body);
        assert!(no_library.starts_with("HTTP/1.1 409"), "未打开图库必须 409：{no_library}");
    }

    #[test]
    fn video_capture_rejects_blob_and_returns_202_to_sink() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (tx, _rx) = channel();
        let handle = start(
            BridgeConfig::new("123456", tx, status_with_library())
                .with_bind_addr(SocketAddr::from(([127, 0, 0, 1], 0)))
                .with_video_sink(Arc::new(RecordingSink { seen: seen.clone() })),
        )
        .expect("启动桥失败");
        let token = pair_for_token(handle.addr());

        let blob_body = r#"{"page_url":"https://x.com/a/status/1","media_url":"blob:https://x.com/123","title":"t","platform":"x","captured_at":"2026-12-12T20:00:00Z"}"#;
        let rejected = json_post(handle.addr(), "/v1/capture/video", Some(&token), blob_body);
        assert!(rejected.starts_with("HTTP/1.1 400"), "blob: 必须拒绝：{rejected}");
        assert_eq!(response_json(&rejected)["error"], "bad_media_url");
        assert!(seen.lock().unwrap().is_empty(), "被拒绝的请求不能交给队列");

        let body = r#"{"page_url":"https://www.xiaohongshu.com/explore/abc","media_url":"https://sns-video.example.com/v.mp4","title":"示例","poster":"https://sns-img.example.com/p.jpg","platform":"xiaohongshu","captured_at":"2026-12-12T20:00:00.000Z"}"#;
        let accepted = json_post(handle.addr(), "/v1/capture/video", Some(&token), body);
        assert!(accepted.starts_with("HTTP/1.1 202"), "合法请求必须 202：{accepted}");
        let value = response_json(&accepted);
        assert_eq!(value["job_id"], "job-42");
        assert_eq!(value["need_session"], "xiaohongshu");
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].platform, crate::VideoPlatform::Xiaohongshu);
        assert_eq!(seen[0].poster.as_deref(), Some("https://sns-img.example.com/p.jpg"));
    }

    #[test]
    fn video_capture_rejects_oversized_metadata_body() {
        let (tx, _rx) = channel();
        let handle = start(
            BridgeConfig::new("123456", tx, status_with_library())
                .with_bind_addr(SocketAddr::from(([127, 0, 0, 1], 0))),
        )
        .expect("启动桥失败");
        let token = pair_for_token(handle.addr());
        let mut body = r#"{"page_url":"https://x.com/a/status/1","title":"t","platform":"x","captured_at":"2026-12-12T20:00:00Z"}"#.to_string();
        body.push_str(&" ".repeat(17 * 1024));
        let response = json_post(handle.addr(), "/v1/capture/video", Some(&token), &body);
        assert!(
            response.starts_with("HTTP/1.1 413"),
            "超过 16KB 必须 413：{response}"
        );
    }

    #[test]
    fn video_session_is_memory_only_reusable_within_ttl_and_never_echoed() {
        let (tx, _rx) = channel();
        let handle = start(
            BridgeConfig::new("123456", tx, status_with_library())
                .with_bind_addr(SocketAddr::from(([127, 0, 0, 1], 0))),
        )
        .expect("启动桥失败");
        let token = pair_for_token(handle.addr());

        let wrong_platform = r#"{"platform":"tiktok","cookie_header":"a=1","expires_at":"2026-12-12T20:10:00Z"}"#;
        let rejected = json_post(
            handle.addr(),
            "/v1/video/session-cookies",
            Some(&token),
            wrong_platform,
        );
        assert!(rejected.starts_with("HTTP/1.1 400"), "未登记平台必须拒绝：{rejected}");
        assert_eq!(response_json(&rejected)["error"], "unsupported_platform");
        assert_eq!(handle.video_session_for("tiktok"), None, "被拒绝的会话不能进内存槽");

        let body = r#"{"platform":"xiaohongshu","cookie_header":"web_session=SECRET123; a1=SECRET456","expires_at":"2026-12-12T20:10:00Z"}"#;
        let accepted = json_post(
            handle.addr(),
            "/v1/video/session-cookies",
            Some(&token),
            body,
        );
        assert!(accepted.starts_with("HTTP/1.1 204"), "合法会话必须 204：{accepted}");
        assert!(
            !accepted.contains("SECRET"),
            "响应绝不能回显 Cookie 内容：{accepted}"
        );

        let session = handle
            .video_session_for("xiaohongshu")
            .expect("会话必须进入内存槽");
        assert_eq!(session.platform, "xiaohongshu");
        assert_eq!(
            session.cookie_header.as_deref(),
            Some("web_session=SECRET123; a1=SECRET456")
        );
        // TTL 内可重试复用：读取不消费，第二次仍能拿到同样的会话。
        assert_eq!(
            handle
                .video_session_for("xiaohongshu")
                .and_then(|s| s.cookie_header),
            Some("web_session=SECRET123; a1=SECRET456".to_string())
        );
        assert!(handle.has_video_session("xiaohongshu"));
        // 不同平台互不串用。
        assert!(!handle.has_video_session("weibo"));
        handle.clear_video_session("xiaohongshu");
        assert!(!handle.has_video_session("xiaohongshu"), "清空后必须失效");

        let injected = r#"{"platform":"xiaohongshu","cookie_header":"a=1\r\nSet-Cookie: evil=1","expires_at":"2026-12-12T20:10:00Z"}"#;
        let rejected = json_post(
            handle.addr(),
            "/v1/video/session-cookies",
            Some(&token),
            injected,
        );
        assert!(rejected.starts_with("HTTP/1.1 400"), "Cookie header 注入必须拒绝：{rejected}");
        assert_eq!(response_json(&rejected)["error"], "bad_cookie_header");

        // X / 微博 / B 站同样可以转交（回归：曾只允许小红书）。
        for platform in ["x", "weibo", "bilibili"] {
            let body = format!(
                r#"{{"platform":"{platform}","cookie_header":"sid=1","expires_at":"2026-12-12T20:10:00Z"}}"#
            );
            let accepted = json_post(
                handle.addr(),
                "/v1/video/session-cookies",
                Some(&token),
                &body,
            );
            assert!(
                accepted.starts_with("HTTP/1.1 204"),
                "{platform} 会话必须接受：{accepted}"
            );
            assert!(handle.has_video_session(platform));
        }
    }

    #[test]
    fn video_routes_reject_wrong_methods() {
        let (tx, _rx) = channel();
        let handle = start(
            BridgeConfig::new("123456", tx, status())
                .with_bind_addr(SocketAddr::from(([127, 0, 0, 1], 0))),
        )
        .expect("启动桥失败");
        for path in ["/v1/capture/video", "/v1/video/session-cookies", "/open-item"] {
            let response = http_request(
                handle.addr(),
                &format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"),
            );
            assert!(response.starts_with("HTTP/1.1 405"), "{path} 必须 405：{response}");
        }
    }

    #[test]
    fn open_item_requires_token_library_and_handler() {
        // 未注入处理器：带库也必须 503（扩展据此显示「请更新桌面端」而不是静默失败）。
        let (tx, _rx) = channel();
        let bare = start(
            BridgeConfig::new("123456", tx, status_with_library())
                .with_bind_addr(SocketAddr::from(([127, 0, 0, 1], 0))),
        )
        .expect("启动桥失败");
        let token = pair_for_token(bare.addr());
        let unauth = json_post(bare.addr(), "/open-item", None, r#"{"id":"cap_1"}"#);
        assert!(unauth.starts_with("HTTP/1.1 401"), "无令牌必须 401：{unauth}");
        let unavailable = json_post(bare.addr(), "/open-item", Some(&token), r#"{"id":"cap_1"}"#);
        assert!(
            unavailable.starts_with("HTTP/1.1 503"),
            "未注入处理器必须 503：{unavailable}"
        );

        // 注入处理器：合法请求 204 并收到条目 ID。
        let seen: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let seen_for_handler = seen.clone();
        let handler: Arc<dyn OpenItemHandler> = Arc::new(move |id: &str| {
            seen_for_handler.lock().unwrap().push(id.to_string());
            Ok(())
        });
        let (tx, _rx) = channel();
        let with_handler = start(
            BridgeConfig::new("123456", tx, status_with_library())
                .with_bind_addr(SocketAddr::from(([127, 0, 0, 1], 0)))
                .with_open_item(handler),
        )
        .expect("启动桥失败");
        let token = pair_for_token(with_handler.addr());
        let ok = json_post(
            with_handler.addr(),
            "/open-item",
            Some(&token),
            r#"{"id":"  cap_demo  "}"#,
        );
        assert!(ok.starts_with("HTTP/1.1 204"), "必须 204：{ok}");
        assert_eq!(seen.lock().unwrap().as_slice(), ["cap_demo"]);

        // 非法 ID 与超长体全部拒绝。
        let bad = json_post(with_handler.addr(), "/open-item", Some(&token), r#"{"id":"  "}"#);
        assert!(bad.starts_with("HTTP/1.1 400"), "空 ID 必须 400：{bad}");
        let mut huge = r#"{"id":"x"}"#.to_string();
        huge.push_str(&" ".repeat(2 * 1024));
        let too_large = json_post(with_handler.addr(), "/open-item", Some(&token), &huge);
        assert!(too_large.starts_with("HTTP/1.1 413"), "超长体必须 413：{too_large}");

        // 未开库：409，扩展保留「在 Fullfold 中打开」按钮但提示先选库。
        let (tx, _rx) = channel();
        let no_library = start(
            BridgeConfig::new("123456", tx, status())
                .with_bind_addr(SocketAddr::from(([127, 0, 0, 1], 0))),
        )
        .expect("启动桥失败");
        let token = pair_for_token(no_library.addr());
        let response = json_post(no_library.addr(), "/open-item", Some(&token), r#"{"id":"cap_1"}"#);
        assert!(response.starts_with("HTTP/1.1 409"), "未开库必须 409：{response}");
    }
}
