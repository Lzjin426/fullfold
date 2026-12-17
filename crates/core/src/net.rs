//! 统一网络出口：系统/手动代理探测、带读超时的共享 `ureq::Agent`，以及给
//! `yt-dlp` 的 `--proxy` 参数。
//!
//! 代理配置是进程级快照：桌面端与 CLI 在启动、修改设置后调用
//! [`set_proxy_config`] 注入；默认直连，因此库内单测与测试子进程永远不会被
//! 宿主机环境代理劫持。解析顺序为「显式模式 → 环境变量 → 系统设置」：
//!
//! - `System`：`HTTPS_PROXY` / `HTTP_PROXY` / `ALL_PROXY`（大小写皆可），
//!   其次 macOS `scutil --proxy`（Windows 走 WinHTTP 环境变量约定）；
//! - `Manual`：用户填写的地址，`http(s)://` 与 `socks5://` 都接受；
//! - `Direct`：永远直连。
//!
//! 读取超时固定 30s：弱网下连接能建立但数据不来时，绝不会假死到用户以为软件卡住。

use std::sync::{OnceLock, RwLock};
#[cfg(not(target_family = "wasm"))]
use std::sync::Mutex;
use std::time::Duration;
#[cfg(not(target_family = "wasm"))]
use std::time::Instant;

/// 代理模式（与 `AppSettings.proxy_mode` 的字符串一一对应）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProxyMode {
    /// 跟随系统代理（默认）。
    #[default]
    System,
    /// 使用手动填写的地址。
    Manual,
    /// 永远直连。
    Direct,
}

impl ProxyMode {
    /// 持久化字符串 → 模式；未知值回退跟随系统。
    pub fn from_setting(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "manual" => Self::Manual,
            "direct" => Self::Direct,
            _ => Self::System,
        }
    }

    /// 模式 → 持久化字符串。
    pub fn as_setting(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Manual => "manual",
            Self::Direct => "direct",
        }
    }
}

/// 进程级代理配置。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProxyConfig {
    /// 代理模式。
    pub mode: ProxyMode,
    /// 手动代理地址；`manual` 模式使用。
    pub manual_url: String,
}

impl ProxyConfig {
    /// 直连（测试与默认值）。
    pub fn direct() -> Self {
        Self {
            mode: ProxyMode::Direct,
            manual_url: String::new(),
        }
    }

    /// 由持久化设置构造。
    pub fn from_settings(mode: &str, manual_url: &str) -> Self {
        Self {
            mode: ProxyMode::from_setting(mode),
            manual_url: manual_url.trim().to_string(),
        }
    }
}

/// 解析后的代理出口：`http` 给 ureq，`ytdlp` 额外容纳 socks。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ResolvedProxy {
    /// HTTP(S) 代理（`http://host:port`）；无代理时为 `None`。
    pub http: Option<String>,
    /// 供 yt-dlp `--proxy` 使用的地址（支持 `socks5://`）；无代理时为 `None`。
    pub ytdlp: Option<String>,
}

impl ResolvedProxy {
    fn both(url: String) -> Self {
        Self {
            http: Some(url.clone()),
            ytdlp: Some(url),
        }
    }
}

static CONFIG: OnceLock<RwLock<ProxyConfig>> = OnceLock::new();

fn config_lock() -> &'static RwLock<ProxyConfig> {
    CONFIG.get_or_init(|| RwLock::new(ProxyConfig::direct()))
}

/// 注入进程级代理配置（桌面端 / CLI 启动与设置保存时调用）。
pub fn set_proxy_config(config: ProxyConfig) {
    *config_lock()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = config;
    // 用户刚改过设置：系统代理缓存立即作废，下一次请求按新配置探测。
    invalidate_system_proxy_cache();
}

/// 当前进程级代理配置。
pub fn proxy_config() -> ProxyConfig {
    config_lock()
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

/// 解析当前配置实际会使用的代理。
pub fn resolve(config: &ProxyConfig) -> ResolvedProxy {
    match config.mode {
        ProxyMode::Direct => ResolvedProxy::default(),
        ProxyMode::Manual => resolve_manual(&config.manual_url),
        ProxyMode::System => detect_system_proxy_cached(),
    }
}

/// 系统代理探测结果的进程内缓存时长。
///
/// 探测要派生 `scutil` / `reg` 子进程；流式下载每跳重定向都重新探测会明显拖慢
/// 首字节。8 秒足够短，用户切换代理后几乎立刻生效（设置保存还会显式失效）。
pub const SYSTEM_PROXY_CACHE_TTL: Duration = Duration::from_secs(8);

#[cfg(not(target_family = "wasm"))]
#[derive(Default)]
struct ProxyCache {
    entry: Option<(Instant, ResolvedProxy)>,
}

#[cfg(not(target_family = "wasm"))]
impl ProxyCache {
    /// 命中且未过期时直接复用；否则重新探测并写入。
    fn get(&mut self, now: Instant, detect: impl FnOnce() -> ResolvedProxy) -> ResolvedProxy {
        if let Some((stored_at, proxy)) = &self.entry
            && now.saturating_duration_since(*stored_at) < SYSTEM_PROXY_CACHE_TTL
        {
            return proxy.clone();
        }
        let proxy = detect();
        self.entry = Some((now, proxy.clone()));
        proxy
    }

    fn invalidate(&mut self) {
        self.entry = None;
    }
}

#[cfg(not(target_family = "wasm"))]
static SYSTEM_PROXY_CACHE: Mutex<ProxyCache> = Mutex::new(ProxyCache { entry: None });

fn detect_system_proxy_cached() -> ResolvedProxy {
    // 浏览器演示没有系统代理与时钟能力：直接直连，避免 wasm 上 Instant::now() panic。
    #[cfg(target_family = "wasm")]
    {
        ResolvedProxy::default()
    }
    #[cfg(not(target_family = "wasm"))]
    {
        SYSTEM_PROXY_CACHE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(Instant::now(), detect_system_proxy)
    }
}

/// 显式失效系统代理缓存（设置保存、网络切换后调用）。
pub fn invalidate_system_proxy_cache() {
    #[cfg(not(target_family = "wasm"))]
    {
        SYSTEM_PROXY_CACHE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .invalidate();
    }
}

/// 海报等次要资源的 SSRF 防线：只接受公网 http(s) 主机。
///
/// 只在原生端使用（浏览器演示没有网络栈，也不依赖 `url` crate）。
///
/// 拒绝 localhost、回环 / 私有 / 链路本地 / 未指定 / 组播地址；DNS 名称在连接时
/// 由解析器决定，这里不做解析（避免额外阻塞），但字面量 IP 一律按网段判定。
#[cfg(not(target_family = "wasm"))]
pub fn is_public_http_url(url: &str) -> bool {
    let Ok(parsed) = url::Url::parse(url.trim()) else {
        return false;
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return false;
    }
    match parsed.host() {
        Some(url::Host::Domain(host)) => {
            // 末尾点（`localhost.`）与大小写等价，一并规范化后判定。
            let host = host.trim_end_matches('.').to_ascii_lowercase();
            !host.is_empty() && host != "localhost" && !host.ends_with(".localhost")
        }
        Some(url::Host::Ipv4(ip)) => is_public_ipv4(ip),
        Some(url::Host::Ipv6(ip)) => is_public_ipv6(ip),
        None => false,
    }
}

/// 正文点播使用的公网 IP 判定。
#[cfg(not(target_family = "wasm"))]
pub fn is_public_ip_addr(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    let ip = ip.to_canonical();
    if is_benchmark_addr(ip) {
        return false;
    }
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            is_public_ipv4(ip) && a != 0 && a < 240
                && (a, b, c) != (192, 0, 0) && (a, b, c) != (192, 88, 99)
        }
        IpAddr::V6(ip) => {
            let [first, second, ..] = ip.segments();
            first & 0xe000 == 0x2000
                && !(first == 0x2001 && (second < 0x0200 || second == 0x0db8))
                && first != 0x2002 && first != 0x3fff
        }
    }
}

#[cfg(not(target_family = "wasm"))]
fn is_benchmark_addr(ip: std::net::IpAddr) -> bool {
    match ip.to_canonical() {
        std::net::IpAddr::V4(ip) => matches!(ip.octets(), [198, 18 | 19, ..]),
        std::net::IpAddr::V6(ip) => matches!(ip.segments(), [0x2001, 2, 0, ..]),
    }
}

#[cfg(not(target_family = "wasm"))]
fn is_public_ipv6(ip: std::net::Ipv6Addr) -> bool {
    match ip.to_ipv4_mapped() {
        // IPv4-mapped（::ffff:127.0.0.1 等）按内嵌 IPv4 网段判定，防止绕过。
        Some(mapped) => is_public_ipv4(mapped),
        None => {
            !(ip.is_loopback()
                || ip.is_unspecified()
                || ip.is_multicast()
                // 唯一本地地址 fc00::/7 与链路本地 fe80::/10。
                || (ip.segments()[0] & 0xfe00) == 0xfc00
                || (ip.segments()[0] & 0xffc0) == 0xfe80)
        }
    }
}

/// 校验一次解析结果：任一地址非公网即整体拒绝；返回列表将直接用于建立连接。
#[cfg(not(target_family = "wasm"))]
#[doc(hidden)]
pub fn filter_public_socket_addrs(
    addrs: Vec<std::net::SocketAddr>,
) -> std::io::Result<Vec<std::net::SocketAddr>> {
    if addrs.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "empty dns result",
        ));
    }
    if addrs.iter().any(|addr| !is_public_ip_addr(addr.ip())) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "non-public target address",
        ));
    }
    Ok(addrs)
}

#[cfg(not(target_family = "wasm"))]
mod media;
#[cfg(not(target_family = "wasm"))]
pub use media::{RemoteMediaHopError, remote_media_hop_agent};

/// 以可注入解析器校验 URL 主机（供防御性单测与点播前逐跳预检复用）。
#[cfg(not(target_family = "wasm"))]
#[doc(hidden)]
pub fn resolve_public_url_with(
    url: &str,
    resolver: &dyn Fn(&str) -> std::io::Result<Vec<std::net::SocketAddr>>,
) -> std::io::Result<Vec<std::net::SocketAddr>> {
    let parsed = parse_media_url(url).ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::PermissionDenied, "non-public media url")
    })?;
    let host = parsed
        .host_str()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "missing host"))?;
    let port = parsed.port_or_known_default().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "missing port")
    })?;
    let netloc = format!("{host}:{port}");
    let addrs = resolver(&netloc)?;
    filter_public_socket_addrs(addrs)
}

/// 生产解析器：按系统 DNS 解析并只接受全部公网地址。
#[cfg(not(target_family = "wasm"))]
#[doc(hidden)]
pub fn resolve_public_url(url: &str) -> std::io::Result<Vec<std::net::SocketAddr>> {
    resolve_public_url_with(url, &|netloc| {
        use std::net::ToSocketAddrs;
        Ok(netloc.to_socket_addrs()?.collect())
    })
}

/// 在线播放直链只接受公开 HTTP(S) 主机、默认端口与无凭据的明确 URL。
#[cfg(not(target_family = "wasm"))]
pub fn is_public_media_url(url: &str) -> bool {
    parse_media_url(url).is_some()
}

#[cfg(not(target_family = "wasm"))]
fn parse_media_url(raw: &str) -> Option<url::Url> {
    use url::Host;

    if !clean_media_reference(raw) {
        return None;
    }
    let (_, rest) = raw.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let parsed = url::Url::parse(raw).ok()?;
    let port = match parsed.scheme() {
        "https" => 443,
        "http" => 80,
        _ => return None,
    };
    let host = parsed.host_str()?;
    // 检查解析前的 authority，拒绝 userinfo、转义主机、缩写/非十进制 IP 与歧义端口。
    if !authority.eq_ignore_ascii_case(host)
        && !authority.eq_ignore_ascii_case(&format!("{host}:{port}"))
    {
        return None;
    }
    if parsed.port_or_known_default() != Some(port) || parsed.fragment().is_some() {
        return None;
    }
    match parsed.host()? {
        Host::Domain(name) => {
            let (prefix, suffix) = name.rsplit_once('.')?;
            if prefix.is_empty()
                || matches!(suffix, "local" | "localhost" | "localdomain" | "internal" | "lan" | "home" | "test" | "invalid" | "onion")
                || name == "home.arpa" || name.ends_with(".home.arpa")
                || name.split('.').any(|label| {
                    label.is_empty() || label.len() > 63
                        || label.starts_with('-') || label.ends_with('-')
                        || !label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                })
            {
                return None;
            }
        }
        Host::Ipv4(ip) if !is_public_ip_addr(ip.into()) => return None,
        Host::Ipv6(ip) if !is_public_ip_addr(ip.into()) => return None,
        _ => {}
    }
    Some(parsed)
}

#[cfg(not(target_family = "wasm"))]
fn clean_media_reference(raw: &str) -> bool {
    !raw.contains('\\') && !raw.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// 逐跳校验重定向，包括原始 authority 和禁止 HTTPS 降级。
#[cfg(not(target_family = "wasm"))]
pub fn resolve_public_media_redirect(current: &str, location: &str) -> Option<String> {
    let base = parse_media_url(current)?;
    if location.is_empty() || !clean_media_reference(location) {
        return None;
    }
    let next = if let Some(authority) = location.strip_prefix("//") {
        parse_media_url(&format!("{}://{authority}", base.scheme()))?
    } else if location.split(['/', '?', '#']).next()?.contains(':') {
        parse_media_url(location)?
    } else {
        base.join(location).ok()?
    };
    if base.scheme() == "https" && next.scheme() != "https" {
        return None;
    }
    let text = next.as_str().to_string();
    is_public_media_url(&text).then_some(text)
}

/// IPv4 公网判定：拒绝回环 / 私有 / 链路本地 / CGNAT（100.64.0.0/10）等保留网段。
#[cfg(not(target_family = "wasm"))]
fn is_public_ipv4(ip: std::net::Ipv4Addr) -> bool {
    let octets = ip.octets();
    // 运营商级 NAT：100.64.0.0/10。
    let cgnat = octets[0] == 100 && (64..=127).contains(&octets[1]);
    !(ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || cgnat)
}

fn resolve_manual(raw: &str) -> ResolvedProxy {
    let url = raw.trim();
    if url.is_empty() {
        return ResolvedProxy::default();
    }
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("socks5://") || lower.starts_with("socks4://") || lower.starts_with("socks://") {
        // ureq 默认特性不带 socks 传输层：只交给 yt-dlp，HTTP 抓图退回直连。
        return ResolvedProxy {
            http: None,
            ytdlp: Some(url.to_string()),
        };
    }
    if lower.starts_with("http://") || lower.starts_with("https://") {
        ResolvedProxy::both(url.to_string())
    } else if lower.contains(':') && !lower.contains(char::is_whitespace) {
        // 只填了 `127.0.0.1:7890`：按 HTTP 代理补全 scheme。
        ResolvedProxy::both(format!("http://{url}"))
    } else {
        ResolvedProxy::default()
    }
}

/// 系统代理：环境变量优先，macOS 读 `scutil --proxy`，Windows 读 Internet Settings 注册表。
pub fn detect_system_proxy() -> ResolvedProxy {
    if let Some(proxy) = proxy_from_env() {
        return proxy;
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(proxy) = proxy_from_scutil() {
            return proxy;
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(proxy) = proxy_from_windows_registry() {
            return proxy;
        }
    }
    ResolvedProxy::default()
}

/// Windows：`HKCU\...\Internet Settings` 的 `ProxyEnable` + `ProxyServer`。
/// 值形如 `host:port` 或 `http=h:p;https=h:p;socks=h:p`；SOCKS 只交给 yt-dlp
///（ureq 不支持 SOCKS）。读取走 `reg query`，错误一律静默回退直连。
#[cfg(target_os = "windows")]
fn proxy_from_windows_registry() -> Option<ResolvedProxy> {
    const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings";
    let enable = reg_query_value(KEY, "ProxyEnable")?;
    let server = reg_query_value(KEY, "ProxyServer").unwrap_or_default();
    parse_windows_proxy_values(&enable, &server)
}

#[cfg(target_os = "windows")]
fn reg_query_value(key: &str, name: &str) -> Option<String> {
    let output = crate::util::child_command("reg")
        .args(["query", key, "/v", name])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    parse_reg_query_output(&text, name)
}

/// 从 `reg query` 输出里取指定值：`    ProxyEnable    REG_DWORD    0x1`。
fn parse_reg_query_output(text: &str, name: &str) -> Option<String> {
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        if parts.next() != Some(name) {
            continue;
        }
        let rest: Vec<&str> = parts.collect();
        // 至少要有类型与值两列；值取最后一列。
        if rest.len() >= 2 {
            return rest.last().map(|value| (*value).to_string());
        }
    }
    None
}

fn windows_proxy_enabled(enable: &str) -> bool {
    matches!(enable.trim().to_ascii_lowercase().as_str(), "0x1" | "1")
        || enable.trim().eq_ignore_ascii_case("true")
}

/// 纯函数：解释注册表的开关与代理串，便于在任意平台单测。
fn parse_windows_proxy_values(enable: &str, server: &str) -> Option<ResolvedProxy> {
    if !windows_proxy_enabled(enable) {
        return None;
    }
    let server = server.trim();
    if server.is_empty() {
        return None;
    }
    if !server.contains('=') {
        // 裸 `host:port` 视为 HTTP 代理；SOCKS 前缀直接交给 yt-dlp。
        let ytdlp = server.to_string();
        let http = (!is_socks(server)).then(|| normalize_http_proxy(server));
        return Some(ResolvedProxy { http, ytdlp: Some(ytdlp) });
    }
    let mut http: Option<String> = None;
    let mut socks: Option<String> = None;
    for part in server.split(';') {
        let Some((scheme, value)) = part.split_once('=') else {
            continue;
        };
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        match scheme.trim().to_ascii_lowercase().as_str() {
            "http" | "https" => {
                if http.is_none() {
                    http = Some(normalize_http_proxy(value));
                }
            }
            "socks" => socks = Some(normalize_socks_proxy(value)),
            _ => {}
        }
    }
    let ytdlp = socks
        .or_else(|| http.clone())
        .or_else(|| Some(server.to_string()));
    if http.is_none() && ytdlp.is_none() {
        return None;
    }
    Some(ResolvedProxy { http, ytdlp })
}

fn normalize_socks_proxy(value: &str) -> String {
    if is_socks(value) {
        value.to_string()
    } else {
        format!("socks5://{value}")
    }
}

fn env_non_empty(keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| {
        std::env::var(key)
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    })
}

fn proxy_from_env() -> Option<ResolvedProxy> {
    let https = env_non_empty(&["HTTPS_PROXY", "https_proxy"]);
    let http = env_non_empty(&["HTTP_PROXY", "http_proxy"]);
    let all = env_non_empty(&["ALL_PROXY", "all_proxy"]);
    let agent_url = https
        .clone()
        .or_else(|| http.clone())
        .filter(|value| !is_socks(value));
    let ytdlp_url = https.or(http).or(all);
    if agent_url.is_none() && ytdlp_url.is_none() {
        return None;
    }
    Some(ResolvedProxy {
        http: agent_url.map(|value| normalize_http_proxy(&value)),
        ytdlp: ytdlp_url,
    })
}

fn is_socks(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    lower.starts_with("socks5://") || lower.starts_with("socks4://") || lower.starts_with("socks://")
}

fn normalize_http_proxy(value: &str) -> String {
    let lower = value.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        value.to_string()
    } else {
        format!("http://{value}")
    }
}

#[cfg(target_os = "macos")]
fn proxy_from_scutil() -> Option<ResolvedProxy> {
    let output = std::process::Command::new("scutil")
        .arg("--proxy")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let parsed = parse_scutil(&text);
    (parsed.http.is_some() || parsed.ytdlp.is_some()).then_some(parsed)
}

#[cfg(any(test, target_os = "macos"))]
fn parse_scutil_map(text: &str) -> std::collections::HashMap<String, String> {
    let mut map: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        map.insert(key.trim().to_string(), value.trim().to_string());
    }
    map
}

#[cfg(any(test, target_os = "macos"))]
fn parse_scutil_from_map(map: &std::collections::HashMap<String, String>) -> ResolvedProxy {
    let enabled = |key: &str| map.get(key).is_some_and(|value| value == "1");
    let pick = |prefix: &str, default_port: u16| -> Option<String> {
        if !enabled(&format!("{prefix}Enable")) {
            return None;
        }
        let host = map
            .get(&format!("{prefix}Proxy"))
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())?;
        let port = map
            .get(&format!("{prefix}Port"))
            .and_then(|value| value.parse::<u16>().ok())
            .unwrap_or(default_port);
        Some(format!("{host}:{port}"))
    };
    if let Some(addr) = pick("HTTPS", 443) {
        // HTTPSProxy 用 HTTP CONNECT 转发 HTTPS 流量。
        return ResolvedProxy::both(format!("http://{addr}"));
    }
    if let Some(addr) = pick("HTTP", 8080) {
        return ResolvedProxy::both(format!("http://{addr}"));
    }
    if let Some(addr) = pick("SOCKS", 1080) {
        return ResolvedProxy {
            http: None,
            ytdlp: Some(format!("socks5://{addr}")),
        };
    }
    ResolvedProxy::default()
}

/// 解析 `scutil --proxy` 输出：HTTPS > HTTP > SOCKS5。
#[cfg(any(test, target_os = "macos"))]
pub(crate) fn parse_scutil(text: &str) -> ResolvedProxy {
    parse_scutil_from_map(&parse_scutil_map(text))
}

#[cfg(not(target_family = "wasm"))]
mod transport {
    use std::time::Duration;

    /// 连接超时：弱网下建连也别让用户干等。
    pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
    /// 读取超时：数据迟迟不来时立刻失败，绝不假死。
    pub const READ_TIMEOUT: Duration = Duration::from_secs(30);

    /// 统一构造带代理与超时的 ureq Agent。
    pub fn agent() -> ureq::Agent {
        agent_with_redirects(3)
    }

    /// 统一代理感知 Agent；`redirects` 为 0 时由调用方手动跟随并逐跳校验协议
    ///（软件更新器必须保留这一安全语义）。
    pub fn agent_with_redirects(redirects: u32) -> ureq::Agent {
        agent_with_timeouts(CONNECT_TIMEOUT, READ_TIMEOUT, redirects)
    }

    /// 自定义连接/读取超时的代理感知 Agent（匿名统计等低频上报用短超时，绝不拖慢退出）。
    pub fn agent_with_timeouts(
        connect: Duration,
        read: Duration,
        redirects: u32,
    ) -> ureq::Agent {
        let resolved = super::resolve(&super::proxy_config());
        let mut builder = ureq::AgentBuilder::new()
            .timeout_connect(connect)
            .timeout_read(read)
            .redirects(redirects);
        if let Some(proxy) = resolved.http.as_deref() {
            if let Ok(parsed) = ureq::Proxy::new(proxy) {
                builder = builder.proxy(parsed);
            }
        }
        builder.build()
    }

    /// 给 yt-dlp 的 `--proxy` 参数值；没配代理时返回 `None`。
    pub fn ytdlp_proxy() -> Option<String> {
        super::resolve(&super::proxy_config()).ytdlp
    }

    /// 连通性测试：经当前代理访问一个 204 探测点，返回 HTTP 状态码。
    pub fn probe_connectivity() -> std::result::Result<u16, String> {
        let agent = agent();
        match agent.get("https://www.gstatic.com/generate_204").call() {
            Ok(response) => Ok(response.status()),
            Err(ureq::Error::Status(code, _)) => Ok(code),
            Err(ureq::Error::Transport(error)) => Err(format!("{error}")),
        }
    }
}

#[cfg(not(target_family = "wasm"))]
pub use transport::{
    agent, agent_with_redirects, agent_with_timeouts, probe_connectivity,
    ytdlp_proxy, CONNECT_TIMEOUT, READ_TIMEOUT,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxy_mode_parsing_is_lenient() {
        assert_eq!(ProxyMode::from_setting("manual"), ProxyMode::Manual);
        assert_eq!(ProxyMode::from_setting(" DIRECT "), ProxyMode::Direct);
        assert_eq!(ProxyMode::from_setting("bogus"), ProxyMode::System);
        assert_eq!(ProxyMode::default(), ProxyMode::System);
        assert_eq!(ProxyMode::Manual.as_setting(), "manual");
    }

    #[test]
    fn manual_proxy_resolution_handles_http_and_socks() {
        let http = resolve(&ProxyConfig::from_settings("manual", "http://127.0.0.1:7890"));
        assert_eq!(http.http.as_deref(), Some("http://127.0.0.1:7890"));
        assert_eq!(http.ytdlp.as_deref(), Some("http://127.0.0.1:7890"));

        // 只填 host:port 时自动补 http://。
        let bare = resolve(&ProxyConfig::from_settings("manual", "127.0.0.1:7891"));
        assert_eq!(bare.http.as_deref(), Some("http://127.0.0.1:7891"));

        // socks 只交给 yt-dlp（ureq 默认特性没有 socks 传输层）。
        let socks = resolve(&ProxyConfig::from_settings("manual", "socks5://127.0.0.1:1080"));
        assert_eq!(socks.http, None);
        assert_eq!(socks.ytdlp.as_deref(), Some("socks5://127.0.0.1:1080"));

        let direct = resolve(&ProxyConfig::from_settings("direct", "http://127.0.0.1:7890"));
        assert_eq!(direct, ResolvedProxy::default());
    }

    #[test]
    fn scutil_output_prefers_https_then_socks() {
        let https = "\
<dictionary> {
  HTTPEnable : 1
  HTTPPort : 7890
  HTTPProxy : 127.0.0.1
  HTTPSEnable : 1
  HTTPSPort : 7891
  HTTPSProxy : 127.0.0.1
  SOCKSEnable : 1
  SOCKSPort : 1080
  SOCKSProxy : 127.0.0.1
}";
        let parsed = parse_scutil(https);
        assert_eq!(parsed.http.as_deref(), Some("http://127.0.0.1:7891"));
        assert_eq!(parsed.ytdlp.as_deref(), Some("http://127.0.0.1:7891"));

        assert!(!parsed.http.as_deref().unwrap().starts_with("https://"));
        assert!(!parsed.ytdlp.as_deref().unwrap().starts_with("https://"));

        let socks = "\
<dictionary> {
  HTTPEnable : 0
  HTTPSEnable : 0
  SOCKSEnable : 1
  SOCKSPort : 1080
  SOCKSProxy : 127.0.0.1
}";
        let parsed = parse_scutil(socks);
        assert_eq!(parsed.http, None);
        assert_eq!(parsed.ytdlp.as_deref(), Some("socks5://127.0.0.1:1080"));

        assert_eq!(
            parse_scutil("<dictionary> {\n  HTTPEnable : 0\n}"),
            ResolvedProxy::default()
        );
        // 残缺输出（代理开着但主机缺失）按无代理处理，不构造无主机的代理地址。
        assert_eq!(
            parse_scutil("<dictionary> {\n  HTTPSEnable : 1\n  HTTPSPort : 7890\n}"),
            ResolvedProxy::default()
        );
    }

    #[test]
    fn windows_registry_proxy_values_are_parsed() {
        // 关闭状态即使有地址也不生效。
        assert!(parse_windows_proxy_values("0x0", "127.0.0.1:7890").is_none());
        // 裸 host:port：ureq 与 yt-dlp 都用 HTTP。
        let plain = parse_windows_proxy_values("0x1", "127.0.0.1:7890").unwrap();
        assert_eq!(plain.http.as_deref(), Some("http://127.0.0.1:7890"));
        assert_eq!(plain.ytdlp.as_deref(), Some("127.0.0.1:7890"));
        // 分协议：HTTP 给 ureq，SOCKS 只给 yt-dlp，不被误当 HTTP。
        let split = parse_windows_proxy_values(
            "0x1",
            "http=127.0.0.1:7890;https=127.0.0.1:7890;socks=127.0.0.1:1080",
        )
        .unwrap();
        assert_eq!(split.http.as_deref(), Some("http://127.0.0.1:7890"));
        assert_eq!(split.ytdlp.as_deref(), Some("socks5://127.0.0.1:1080"));
        // reg query 输出解析：取最后一列值。
        assert_eq!(
            parse_reg_query_output("    ProxyEnable    REG_DWORD    0x1\n", "ProxyEnable")
                .as_deref(),
            Some("0x1")
        );
    }

    #[test]
    fn process_config_roundtrips() {
        // 全局状态有并发风险：本测试只做一次设值与回读，结束后恢复直连。
        let original = proxy_config();
        set_proxy_config(ProxyConfig::from_settings("manual", " http://127.0.0.1:7890 "));
        let current = proxy_config();
        assert_eq!(current.mode, ProxyMode::Manual);
        assert_eq!(current.manual_url, "http://127.0.0.1:7890");
        set_proxy_config(original);
    }

    #[test]
    fn system_proxy_cache_reuses_within_ttl_and_reprobes_after_expiry() {
        let mut cache = ProxyCache::default();
        let start = Instant::now();
        let hit = ProxyConfig::from_settings("manual", "http://127.0.0.1:7890");
        let detected = ResolvedProxy::both(hit.manual_url.clone());
        let calls = std::cell::Cell::new(0u32);
        let mut detect = || {
            calls.set(calls.get() + 1);
            detected.clone()
        };
        // 首次探测 → 写缓存。
        assert_eq!(cache.get(start, &mut detect), detected);
        assert_eq!(calls.get(), 1);
        // TTL 内不重复派生系统子进程。
        let within = start + SYSTEM_PROXY_CACHE_TTL / 2;
        assert_eq!(cache.get(within, &mut detect), detected);
        assert_eq!(calls.get(), 1, "缓存期内必须复用");
        // 超过 TTL 重新探测。
        let after = start + SYSTEM_PROXY_CACHE_TTL + Duration::from_millis(1);
        cache.get(after, &mut detect);
        assert_eq!(calls.get(), 2, "TTL 到期必须重新探测");
        // 显式失效后立即重读。
        cache.invalidate();
        cache.get(after, &mut detect);
        assert_eq!(calls.get(), 3, "显式失效后必须重新探测");
        // 全局入口可安全调用（不校验探测结果，只验证不 panic）。
        invalidate_system_proxy_cache();
    }

    #[test]
    fn poster_ssrf_guard_rejects_local_and_private_hosts() {
        for url in [
            "http://127.0.0.1/poster.jpg",
            "http://localhost:8080/p.jpg",
            "https://10.0.0.8/p.jpg",
            "https://172.16.3.4/p.jpg",
            "https://192.168.1.2/p.jpg",
            "https://169.254.1.1/p.jpg",
            "http://100.64.1.1/p.jpg",
            "http://[::1]/p.jpg",
            "http://[::ffff:127.0.0.1]/p.jpg",
            "http://[::ffff:10.0.0.8]/p.jpg",
            "https://[fe80::1]/p.jpg",
            "https://[fc00::1]/p.jpg",
            "file:///etc/passwd",
            "not a url",
        ] {
            assert!(!is_public_http_url(url), "{url} 必须被拒绝");
        }
        for url in [
            "https://i0.hdslb.com/bfs/archive/a.jpg",
            "https://pbs.twimg.com/media/x.jpg",
            "https://example.com/p.jpg",
            "http://[::ffff:8.8.8.8]/p.jpg",
        ] {
            assert!(is_public_http_url(url), "{url} 必须允许");
        }
    }

    #[test]
    fn public_addr_filter_rejects_private_and_mixed_resolution() {
        use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
        assert!(is_public_ip_addr(IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))));
        for ip in [
            IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)),
            IpAddr::V4(Ipv4Addr::new(10, 0, 0, 8)),
            IpAddr::V4(Ipv4Addr::new(192, 168, 1, 2)),
            IpAddr::V4(Ipv4Addr::new(169, 254, 1, 1)),
            IpAddr::V4(Ipv4Addr::new(100, 64, 1, 1)),
            IpAddr::V6(Ipv6Addr::LOCALHOST),
            IpAddr::V6("::ffff:127.0.0.1".parse().unwrap()),
            IpAddr::V6("fc00::1".parse().unwrap()),
            IpAddr::V6("fe80::1".parse().unwrap()),
        ] {
            assert!(!is_public_ip_addr(ip), "{ip} 必须被视为非公网");
        }
        let public = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34)), 443);
        let private = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 8)), 443);
        assert_eq!(filter_public_socket_addrs(vec![public]).unwrap(), vec![public]);
        assert!(filter_public_socket_addrs(vec![private]).is_err());
        assert!(
            filter_public_socket_addrs(vec![public, private]).is_err(),
            "公私混合的解析结果必须整体拒绝"
        );
        assert!(filter_public_socket_addrs(vec![]).is_err());
    }

    #[test]
    fn resolve_public_url_with_uses_injected_resolver_and_rejects_private_hosts() {
        use std::net::{IpAddr, Ipv4Addr, SocketAddr};
        let public = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34)), 443);
        let private = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 8)), 443);
        let good = |netloc: &str| {
            assert_eq!(netloc, "cdn.example.com:443");
            Ok(vec![public])
        };
        assert_eq!(
            resolve_public_url_with("https://cdn.example.com:443/v.mp4", &good).unwrap(),
            vec![public]
        );
        let bad = |_netloc: &str| Ok(vec![private]);
        assert!(resolve_public_url_with("https://cdn.example.com/v.mp4", &bad).is_err());
        // 字面量私网/回环/尾点 localhost 在解析前就应拒绝（不调用解析器）。
        let never = |_netloc: &str| -> std::io::Result<Vec<SocketAddr>> {
            panic!("受限 URL 不得触发解析")
        };
        for url in [
            "http://127.0.0.1/v.mp4",
            "http://localhost./v.mp4",
            "https://alice:secret@cdn.example.com/v.mp4",
            "file:///tmp/v.mp4",
        ] {
            assert!(resolve_public_url_with(url, &never).is_err(), "{url} 必须拒绝");
        }
    }

    #[test]
    fn online_media_url_rejects_credentials_and_non_public_redirects() {
        for url in [
            "https://alice:secret@example.com/v.mp4",
            "https://alice@example.com/v.mp4",
            "http://127.0.0.1/v.mp4",
            "http://localhost/v.mp4",
            "file:///tmp/v.mp4",
            "blob:https://example.com/abc",
        ] {
            assert!(!is_public_media_url(url), "{url} 必须被拒绝");
        }
        for url in [
            "https://cdn.example.com/video.mp4",
            "https://cdn.example.com/video.mp4?sig=abc",
        ] {
            assert!(is_public_media_url(url), "{url} 必须允许");
        }
        assert_eq!(
            resolve_public_media_redirect("https://cdn.example.com/a/v.mp4", "/b/v.mp4").as_deref(),
            Some("https://cdn.example.com/b/v.mp4")
        );
        assert_eq!(
            resolve_public_media_redirect("https://cdn.example.com/a/v.mp4", "../c.mp4").as_deref(),
            Some("https://cdn.example.com/c.mp4")
        );
        for location in [
            "http://127.0.0.1/v.mp4",
            "http://localhost/v.mp4",
            "https://user:pass@cdn.example.com/v.mp4",
            "file:///etc/passwd",
            "blob:https://example.com/x",
        ] {
            assert_eq!(
                resolve_public_media_redirect("https://cdn.example.com/a/v.mp4", location),
                None,
                "{location} 重定向必须被拒绝"
            );
        }
    }
}
