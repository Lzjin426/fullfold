//! Fullfold本地桥。
//!
//! 浏览器扩展只能访问 `127.0.0.1` 的 HTTP/1.1 接口；本 crate 负责端口探测、
//! 配对码、Bearer token、请求限额与把捕获载荷转交给 app 线程。
//! 桥本身不写图库：捕获请求通过 channel 交给 app，由 app 调 `fullfold-core`。

#![deny(missing_docs)]

mod http;
mod pairing;
mod token;
mod video_upload;
mod wire;

use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

pub use pairing::PairCodeState;
pub use fullfold_core::{CapturePayload, CaptureReport, CaptureVideoMeta};

use pairing::PairState;
use token::TokenStore;

/// 桥协议版本：v3 增加网页视频上传（`POST /v1/capture/video`）。
pub const PROTOCOL_VERSION: u32 = 3;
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
/// 视频上传上限：1GB（流式落盘，不整体读进内存）。
pub const MAX_VIDEO_BODY_BYTES: u64 = 1024 * 1024 * 1024;
/// 页面批量存图数量上限（既有契约，不能随文章快照放宽）。
pub const MAX_PAGE_IMAGES: usize = 50;
/// 文章/整页快照图片数量上限。
pub const MAX_ARTICLE_IMAGES: usize = 200;
/// 兼容旧调用：文章图片数量上限。
pub const MAX_IMAGES: usize = MAX_ARTICLE_IMAGES;
/// 文章 Markdown 上限：1MB。
pub const MAX_MARKDOWN_BYTES: usize = 1024 * 1024;
/// 文章 HTML 上限：16MB（高保真整页快照会内联样式表，体积远大于正文片段）。
pub const MAX_HTML_BYTES: usize = 16 * 1024 * 1024;
/// 配对码默认有效期。
pub const DEFAULT_PAIR_CODE_TTL: Duration = Duration::from_secs(300);
/// 连续配对失败后的默认锁定时间。
pub const DEFAULT_PAIR_LOCKOUT: Duration = Duration::from_secs(60);

/// 暴露给扩展弹窗的文件夹摘要。
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct BridgeFolder {
    /// 文件夹 ID。
    pub id: String,
    /// 名称。
    pub name: String,
    /// 父文件夹 ID。
    pub parent: Option<String>,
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
    /// 桌面端「同时收集网页与 X 视频」总开关，默认 false。
    pub video_capture_enabled: bool,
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

/// 转交给 app 线程的一条捕获请求。
#[derive(Debug)]
pub struct CaptureRequest {
    /// 已通过协议/限额校验的捕获载荷。
    pub payload: CapturePayload,
    /// app 处理后回传核心库结果，或错误文本。
    pub reply: SyncSender<Result<CaptureReport, String>>,
}

/// 转交给 app 线程的一条视频落库请求（字节已由桥流式写进临时文件）。
#[derive(Debug)]
pub struct VideoCaptureRequest {
    /// 扩展在 `X-Fullfold-Meta` 里带的元数据。
    pub meta: CaptureVideoMeta,
    /// 暂存目录里的上传临时文件。
    pub temp_path: PathBuf,
    /// app 处理后回传核心库结果，或错误类别。
    pub reply: SyncSender<Result<CaptureReport, VideoCaptureError>>,
}

/// 视频落库失败类别；桥据此映射 HTTP 状态码。
#[derive(Debug, Clone)]
pub enum VideoCaptureError {
    /// 不是可识别的视频（下载到错误页、损坏容器等）→ 422。
    NotVideo(String),
    /// 当前平台不支持视频（保留给旧后端）→ 422。
    UnsupportedPlatform(String),
    /// `attach_to` 指向的文章不存在或已删除 → 404 `article_not_found`。
    ArticleNotFound(String),
    /// 其他内部错误 → 500。
    Internal(String),
}

/// 启动桥的配置。
pub struct BridgeConfig {
    /// app 生成的 6 位配对码。
    pub pair_code: String,
    /// 配对码有效期；生产用 5 分钟。
    pub pair_code_ttl: Duration,
    /// 连续失败 5 次后的锁定时间；生产用 60 秒。
    pub pair_lockout: Duration,
    /// 捕获请求发送端；app 持有接收端。
    pub capture_tx: Sender<CaptureRequest>,
    /// 视频上传的投递通道与 staging 临时目录；未启用时为 `None`。
    pub video: Option<(Sender<VideoCaptureRequest>, PathBuf)>,
    /// 库与收件箱状态。
    pub status: Arc<dyn StatusProvider>,
    /// token 持久化路径；无库时为 `None`（只在内存）。
    pub token_path: Option<PathBuf>,
    /// 端口探测范围（含两端）：正式版默认 47800–47809，开发版传 47810–47819。
    pub port_range: (u16, u16),
    /// 测试可覆盖绑定地址；`None` 时在 `port_range` 内探测。
    pub bind_addr: Option<SocketAddr>,
}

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
            pair_lockout: DEFAULT_PAIR_LOCKOUT,
            capture_tx,
            video: None,
            status,
            token_path: None,
            port_range: (PORT_RANGE_START, PORT_RANGE_END),
            bind_addr: None,
        }
    }

    /// 启用网页视频上传：投递通道 + 落盘临时目录（与库同卷）。
    pub fn with_video(
        mut self,
        tx: Sender<VideoCaptureRequest>,
        temp_dir: impl Into<PathBuf>,
    ) -> Self {
        self.video = Some((tx, temp_dir.into()));
        self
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

    /// 覆盖连续失败后的锁定时间（测试用）。
    pub fn with_pair_lockout(mut self, lockout: Duration) -> Self {
        self.pair_lockout = lockout;
        self
    }
}

/// 桥启动后的控制句柄。drop 时停止 accept 线程。
pub struct BridgeHandle {
    addr: SocketAddr,
    pair: Arc<Mutex<PairState>>,
    pair_ttl: Duration,
    pair_lockout: Duration,
    status: Arc<dyn StatusProvider>,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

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
        *pair = PairState::new(code, self.pair_ttl, self.pair_lockout);
        Ok(())
    }

    /// 当前库状态。
    pub fn status(&self) -> BridgeStatus {
        self.status.status()
    }

    /// 停止 accept 循环；可重复调用。
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for BridgeHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// 启动桥；先加载 token，再探测端口并启动后台线程。
pub fn start(config: BridgeConfig) -> Result<BridgeHandle, BridgeError> {
    if !is_valid_pair_code(&config.pair_code) {
        return Err(BridgeError::InvalidPairCode);
    }
    let token_store = Arc::new(TokenStore::load(config.token_path)?);
    let (listener, addr) = bind_listener(config.bind_addr, config.port_range)?;
    let pair = Arc::new(Mutex::new(PairState::new(
        &config.pair_code,
        config.pair_code_ttl,
        config.pair_lockout,
    )));
    let stop = Arc::new(AtomicBool::new(false));
    let state = http::ServerState {
        pair: pair.clone(),
        tokens: token_store,
        status: config.status.clone(),
        capture_tx: config.capture_tx,
        video: config.video,
    };
    let stop_thread = stop.clone();
    let join = thread::Builder::new()
        .name("fullfold-bridge-http".to_string())
        .spawn(move || http::serve(listener, state, stop_thread))?;

    Ok(BridgeHandle {
        addr,
        pair,
        pair_ttl: config.pair_code_ttl,
        pair_lockout: config.pair_lockout,
        status: config.status,
        stop,
        join: Some(join),
    })
}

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
fn port_candidates((start, end): (u16, u16)) -> impl Iterator<Item = u16> {
    start..=end
}

/// 生成 6 位数字配对码。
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
pub fn token_path_for(library_root: impl AsRef<Path>) -> PathBuf {
    fullfold_core::meta_dir(library_root.as_ref()).join("bridge.json")
}

/// 桥错误。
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
    use std::sync::Arc;
    use std::sync::mpsc::channel;

    fn status() -> Arc<dyn StatusProvider> {
        Arc::new(|| BridgeStatus::default())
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

        let (tx, _rx) = channel();
        let config = BridgeConfig::new("123456", tx, status())
            .with_port_range(DEV_PORT_RANGE_START, DEV_PORT_RANGE_END);
        assert_eq!(config.port_range, (DEV_PORT_RANGE_START, DEV_PORT_RANGE_END));
    }

    #[test]
    fn no_port_error_reports_the_probed_range() {
        let error = BridgeError::NoPort {
            start: DEV_PORT_RANGE_START,
            end: DEV_PORT_RANGE_END,
        };
        assert_eq!(error.to_string(), "端口 47810–47819 全部被占用");
    }
}
