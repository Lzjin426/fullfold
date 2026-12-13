//! 软件更新（检查 + 应用内下载 + SHA-256 校验 + 静默安装）。
//!
//! 流程：
//! 1. 通过 GitHub Releases API（`FULLFOLD_UPDATE_API` 可覆盖，便于本地 mock 服务器实测）
//!    读取最新 release 的版本号、平台安装包与 `SHA256SUMS.txt`；
//! 2. 语义化版本比较，只有严格更新才提示；
//! 3. 后台把安装包下载到临时缓存目录（可取消，胶囊上显示细进度），按 `SHA256SUMS.txt`
//!    核对 SHA-256；校验失败会删除损坏文件并报告原因；
//! 4. 校验通过后交给 `update_install` 静默安装并自动重启；安装失败时保留安装包，
//!    UI 提供「打开安装包位置」兜底。
//!
//! 自动检查由调用方负责节流（[`auto_check_due`]，10 分钟防抖）与静默降级；性能基准
//! （`FULLFOLD_PERF`）模式下调用方不应发起联网检查。开发版（Fullfold Dev）不参与更新。

#[cfg(not(target_family = "wasm"))]
use std::fs;
#[cfg(not(target_family = "wasm"))]
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
#[cfg(not(target_family = "wasm"))]
use std::time::Duration;
use web_time::{Instant, SystemTime, UNIX_EPOCH};

#[cfg(not(target_family = "wasm"))]
use sha2::{Digest, Sha256};

/// 默认更新检查地址（GitHub Releases API）。
pub const DEFAULT_API: &str = "https://api.github.com/repos/Lzjin426/fullfold/releases/latest";
/// 覆盖检查地址的环境变量（本地 mock 服务器、内网镜像）。
pub const API_ENV: &str = "FULLFOLD_UPDATE_API";
/// 自动检查的最小间隔：10 分钟防抖。
///
/// 用户每次重开应用都会走到自动检查，正常的打开节奏不会被拦住；这 10 分钟只用来
/// 挡住短时间反复开关，避免打满 GitHub 匿名 API 每小时 60 次的限额。
pub const CHECK_INTERVAL_SECS: u64 = 10 * 60;
/// 校验和文件名。
pub const SHA256SUMS: &str = "SHA256SUMS.txt";
const USER_AGENT: &str = "fullfold-updater";
/// 元数据 API（release JSON / 校验和）的短总超时。
const API_TIMEOUT_SECS: u64 = 25;
/// 安装包流式下载：只限制连接与单次读取，避免大包被整次超时掐断。
const DOWNLOAD_CONNECT_TIMEOUT_SECS: u64 = 15;
const DOWNLOAD_READ_TIMEOUT_SECS: u64 = 30;
/// 安装包硬上限（512 MiB）：超过即拒收并删除已写入的分片。
pub const MAX_DOWNLOAD_BYTES: u64 = 512 * 1024 * 1024;
/// 手动跟随重定向的最大跳数。
const MAX_REDIRECTS: usize = 5;

mod release;
pub use release::*;

/// 可下载的新版本（已匹配当前平台安装包与校验和文件）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    /// 归一化版本号（如 `0.2.0`）。
    pub version: String,
    /// 原始标签（如 `v0.2.0`）。
    pub tag: String,
    pub asset: Asset,
    pub sums_url: String,
    pub notes: Option<String>,
    pub page_url: Option<String>,
}

impl Offer {
    pub fn asset_size_label(&self) -> String {
        match self.asset.size {
            Some(size) if size >= 1024 * 1024 => {
                format!("{:.1} MB", size as f64 / (1024.0 * 1024.0))
            }
            Some(size) if size >= 1024 => format!("{:.0} KB", size as f64 / 1024.0),
            Some(size) => format!("{size} B"),
            None => "未知大小".to_string(),
        }
    }
}

// ---------- 运行状态 ----------

/// 更新检查 / 下载 / 安装的界面状态。
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// 尚未检查，或自动检查静默失败。
    Idle,
    Checking,
    /// 已是最新版本。
    Current,
    /// 发现新版本，等待（或即将自动开始）下载。
    Available(Offer),
    /// 正在下载安装包；`total` 来自 Content-Length / 资产大小，未知时为 `None`。
    Downloading {
        offer: Offer,
        received: u64,
        total: Option<u64>,
    },
    /// 下载完成，正在核对 SHA-256（期间仍可取消，尚未安装）。
    Verifying { offer: Offer },
    /// 已下载并通过校验，但当前运行方式不支持自动安装（需要用户手动打开安装包）。
    Ready {
        version: String,
        path: PathBuf,
    },
    /// 正在静默安装（Windows 由更新助手接手，macOS 在进程内执行）。
    Installing {
        version: String,
        path: PathBuf,
    },
    /// 安装完成，即将退出并由安装器 / 启动脚本拉起新版。
    Restarting { version: String },
    /// 自动安装失败：保留安装包路径，胶囊与设置页给出「打开安装包位置」兜底。
    InstallFailed {
        version: String,
        path: PathBuf,
        message: String,
    },
    /// 检查 / 下载阶段的失败（没有可用的安装包路径）。
    Failed(String),
}

impl State {
    /// 更新链路是否正在进行（用于避免重复检查、设置页按钮禁用）。
    pub fn is_busy(&self) -> bool {
        matches!(
            self,
            State::Checking
                | State::Downloading { .. }
                | State::Verifying { .. }
                | State::Installing { .. }
                | State::Restarting { .. }
        )
    }
}

// ---------- 胶囊展示模型 ----------

/// 胶囊点击行为。
#[derive(Clone, Debug, PartialEq)]
pub enum PillAction {
    /// 开始下载（发现新版本时）。
    Download,
    /// 打开设置页「软件更新」卡片。
    OpenSettings,
    /// 打开安装包所在文件夹（安装失败 / 需手动安装时的兜底）。
    Reveal(PathBuf),
}

/// 侧栏底部 32px 更新胶囊的展示数据（纯函数生成，便于单测各状态文案与进度）。
#[derive(Clone, Debug, PartialEq)]
pub struct PillModel {
    pub text: String,
    /// 细进度条的填充比例（0..=1）；`None` 表示该状态不显示进度条。
    pub progress: Option<f32>,
    /// 右侧动作文字（如「更新」「打开安装包」）。
    pub trailing: Option<String>,
    pub action: PillAction,
}

/// 下载进度比例：未知总大小时返回 `None`。
pub fn download_progress(received: u64, total: Option<u64>) -> Option<f32> {
    let total = total?;
    if total == 0 {
        return None;
    }
    Some((received as f64 / total as f64).clamp(0.0, 1.0) as f32)
}

/// 胶囊百分比：未完成时最多显示 99%，避免「100% 却还在下载」的错觉。
pub fn progress_percent(received: u64, total: Option<u64>) -> Option<u32> {
    let fraction = download_progress(received, total)?;
    Some(if fraction >= 1.0 {
        100
    } else {
        (fraction * 100.0).floor().clamp(0.0, 99.0) as u32
    })
}

/// 把更新状态映射成侧栏底部胶囊；`None` 表示不展示（静默状态）。
///
/// 进度只用胶囊内的 2px 细线表达，文案不再带百分比；失败与「已下载待手动安装」
/// 都给出右侧「打开安装包」兜底。
pub fn pill_model(state: &State) -> Option<PillModel> {
    match state {
        State::Available(offer) => Some(PillModel {
            text: format!("发现新版本 v{}", offer.version),
            progress: None,
            trailing: Some("更新".to_string()),
            action: PillAction::Download,
        }),
        State::Downloading {
            offer,
            received,
            total,
        } => Some(PillModel {
            text: format!("正在下载 v{}", offer.version),
            progress: Some(download_progress(*received, *total).unwrap_or(0.0)),
            trailing: None,
            action: PillAction::OpenSettings,
        }),
        State::Verifying { offer } => Some(PillModel {
            text: format!("正在校验 v{}…", offer.version),
            // 校验阶段已下载完毕：细线整条点亮。
            progress: Some(1.0),
            trailing: None,
            action: PillAction::OpenSettings,
        }),
        State::Installing { version, .. } => Some(PillModel {
            text: format!("正在安装 v{version}…"),
            progress: None,
            trailing: None,
            action: PillAction::OpenSettings,
        }),
        State::Restarting { .. } => Some(PillModel {
            text: "即将重启…".to_string(),
            progress: None,
            trailing: None,
            action: PillAction::OpenSettings,
        }),
        State::Ready { version, path } => Some(PillModel {
            text: format!("v{version} 已下载"),
            progress: None,
            trailing: Some("打开安装包".to_string()),
            action: PillAction::Reveal(path.clone()),
        }),
        State::InstallFailed { version, path, .. } => Some(PillModel {
            text: format!("v{version} 更新未完成"),
            progress: None,
            trailing: Some("打开安装包".to_string()),
            action: PillAction::Reveal(path.clone()),
        }),
        State::Failed(_) => Some(PillModel {
            text: "更新失败".to_string(),
            progress: None,
            trailing: Some("查看详情".to_string()),
            action: PillAction::OpenSettings,
        }),
        State::Idle | State::Checking | State::Current => None,
    }
}

// ---------- 环境 ----------

/// 检查地址：`FULLFOLD_UPDATE_API` 优先。
pub fn api_url() -> String {
    std::env::var(API_ENV)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| DEFAULT_API.to_string())
}

/// 性能基准模式（自动检查必须跳过联网，避免影响帧率数据）。
pub fn perf_mode() -> bool {
    std::env::var_os("FULLFOLD_PERF").is_some()
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 自动检查是否到期（10 分钟防抖）。
pub fn auto_check_due(last_checked_at: Option<u64>) -> bool {
    auto_check_due_at(last_checked_at, now_secs())
}

/// 纯函数形式：`now` 由调用方给定，便于单测精确覆盖防抖边界。
fn auto_check_due_at(last_checked_at: Option<u64>, now: u64) -> bool {
    match last_checked_at {
        None => true,
        Some(at) => now.saturating_sub(at) >= CHECK_INTERVAL_SECS,
    }
}

/// 自动下载是否应当启动（纯函数，便于单测）：
/// - 用户显式「重试安装」时永远允许（即使当前形态只能手动安装，也下载后落到 Ready 兜底）；
/// - 当前运行形态不支持自动静默安装（便携版 / Linux 等）时，自动路径不再下载整包；
/// - 该版本已失败过或已下载待手动安装时，自动路径不重复下载。
pub fn auto_download_allowed(can_auto_install: bool, same_blocked_version: bool, force: bool) -> bool {
    force || (can_auto_install && !same_blocked_version)
}

/// 下载缓存目录（系统临时目录下的 `fullfold-updates`，不写入用户设置目录）。
#[cfg(not(target_family = "wasm"))]
pub fn download_dir() -> PathBuf {
    std::env::temp_dir().join("fullfold-updates")
}

// ---------- URL 与文件名安全 ----------

/// 更新源协议校验：默认只允许 HTTPS；仅本地回环（mock 测试）允许 HTTP。
pub fn validate_url(url: &str) -> Result<(), String> {
    let Some((scheme, rest)) = url.split_once("://") else {
        return Err(format!("更新地址缺少协议：{url}"));
    };
    match scheme.to_ascii_lowercase().as_str() {
        "https" => Ok(()),
        "http" => {
            if is_loopback_host(url_host(rest)) {
                Ok(())
            } else {
                Err(format!(
                    "更新地址必须使用 HTTPS（仅本地回环调试允许 HTTP）：{url}"
                ))
            }
        }
        other => Err(format!("不支持的更新地址协议：{other}")),
    }
}

fn url_host(rest: &str) -> &str {
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    if let Some(stripped) = authority.strip_prefix('[') {
        if let Some((host, _)) = stripped.split_once(']') {
            return host;
        }
    }
    authority.split(':').next().unwrap_or("")
}

fn is_loopback_host(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "localhost" | "::1")
}

/// 资产名必须是纯单段文件名：拒绝路径分隔符、盘符、`..`、控制字符与 Windows 非法字符。
pub fn validate_asset_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > 255 {
        return Err(format!("安装包文件名非法：{name:?}"));
    }
    if name.chars().any(|c| c.is_control()) {
        return Err(format!("安装包文件名包含控制字符：{name:?}"));
    }
    if name.contains(['/', '\\', ':']) || name.contains("..") {
        return Err(format!("安装包文件名包含路径片段：{name:?}"));
    }
    if name
        .chars()
        .any(|c| matches!(c, '<' | '>' | '"' | '|' | '?' | '*'))
    {
        return Err(format!("安装包文件名包含 Windows 非法字符：{name:?}"));
    }
    if name.ends_with(' ') || name.ends_with('.') {
        return Err(format!("安装包文件名以空格或点结尾：{name:?}"));
    }
    let mut comps = Path::new(name).components();
    match (comps.next(), comps.next()) {
        (Some(std::path::Component::Normal(_)), None) => Ok(()),
        _ => Err(format!("安装包文件名不是单一文件名：{name:?}")),
    }
}

// ---------- HTTP ----------

/// 元数据请求：短总超时（release JSON、SHA256SUMS）。
#[cfg(not(target_family = "wasm"))]
fn api_agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .redirects(0)
        .timeout(Duration::from_secs(API_TIMEOUT_SECS))
        .build()
}

/// 安装包下载：只限制连接与单次读取，避免真实网络下大包被整次超时掐断。
#[cfg(not(target_family = "wasm"))]
fn download_agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_secs(DOWNLOAD_CONNECT_TIMEOUT_SECS))
        .timeout_read(Duration::from_secs(DOWNLOAD_READ_TIMEOUT_SECS))
        .build()
}

/// 手动跟随重定向：每一跳都先做协议校验，杜绝 HTTPS → HTTP 降级（不以事后检查代替）。
#[cfg(not(target_family = "wasm"))]
fn call_following(url: &str, agent: &ureq::Agent, accept_json: bool) -> Result<ureq::Response, String> {
    let mut current = url.to_string();
    for _ in 0..=MAX_REDIRECTS {
        validate_url(&current)?;
        let mut req = agent.get(&current).set("User-Agent", USER_AGENT);
        if accept_json {
            req = req.set("Accept", "application/vnd.github+json");
        }
        match req.call() {
            Ok(resp) => {
                // redirects(0) 时 3xx 是正常响应，需要手动校验并跟随。
                let status = resp.status();
                if (300..400).contains(&status) {
                    let location = resp
                        .header("Location")
                        .ok_or_else(|| "更新服务器重定向缺少 Location".to_string())?;
                    current = resolve_location(&current, location);
                    continue;
                }
                // 纵深防御：最终 URL 也必须是允许的协议。
                validate_url(resp.get_url())?;
                return Ok(resp);
            }
            Err(ureq::Error::Status(code, resp)) if (300..400).contains(&code) => {
                let location = resp
                    .header("Location")
                    .ok_or_else(|| "更新服务器重定向缺少 Location".to_string())?;
                current = resolve_location(&current, location);
                continue;
            }
            Err(e) => return Err(format!("无法连接更新服务器：{e}")),
        }
    }
    Err(format!("更新地址重定向次数超过上限（{MAX_REDIRECTS}）"))
}

/// 解析 `Location`：支持绝对地址与以 `/` 开头的站内路径。
#[cfg(not(target_family = "wasm"))]
fn resolve_location(base: &str, location: &str) -> String {
    let loc = location.trim();
    if loc.starts_with("https://") || loc.starts_with("http://") {
        return loc.to_string();
    }
    if loc.starts_with('/') {
        if let Some(idx) = base.find("://") {
            let rest = &base[idx + 3..];
            let end = rest
                .find('/')
                .map(|i| idx + 3 + i)
                .unwrap_or(base.len());
            return format!("{}{}", &base[..end], loc);
        }
    }
    loc.to_string()
}

#[cfg(not(target_family = "wasm"))]
fn http_get_text(url: &str) -> Result<String, String> {
    let resp = call_following(url, &api_agent(), true)?;
    resp.into_string()
        .map_err(|e| format!("读取更新信息失败：{e}"))
}

/// 检查最新版本；无更新返回 `Ok(None)`，网络/解析问题返回 `Err`（调用方决定是否静默）。
#[cfg(not(target_family = "wasm"))]
pub fn check(api: &str, current: &str, target: Target) -> Result<Option<Offer>, String> {
    let current_version =
        Version::parse(current).ok_or_else(|| format!("当前版本号无法解析：{current}"))?;
    let body = http_get_text(api)?;
    let release = parse_release(&body)?;
    let Some(latest) = Version::parse(&release.tag) else {
        return Err(format!("发布标签无法解析：{}", release.tag));
    };
    if latest <= current_version {
        return Ok(None);
    }
    let asset = target
        .select_asset(&release.assets)
        .cloned()
        .ok_or_else(|| {
            format!(
                "新版本 {} 未提供当前平台（{}）的安装包",
                display_version(&release.tag),
                target.label()
            )
        })?;
    // 下载前就拒绝带路径的资产名，避免后续落盘阶段才暴露问题。
    validate_asset_name(&asset.name)?;
    validate_url(&asset.url)?;
    let sums = release
        .assets
        .iter()
        .find(|a| a.name == SHA256SUMS)
        .ok_or_else(|| format!("新版本 {} 缺少 {SHA256SUMS}", display_version(&release.tag)))?;
    validate_url(&sums.url)?;
    Ok(Some(Offer {
        version: latest.to_string(),
        tag: release.tag.clone(),
        asset,
        sums_url: sums.url.clone(),
        notes: release.notes,
        page_url: release.page_url,
    }))
}

// ---------- 下载与校验 ----------

/// 从 `SHA256SUMS.txt` 中取出指定文件的校验和（支持 `hash  name` 与 `hash *name`）。
/// 单列/格式不符的行直接跳过，不影响后面的有效行。
pub fn find_sha256(sums: &str, name: &str) -> Option<String> {
    for line in sums.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut it = line.split_whitespace();
        let Some(hash) = it.next() else { continue };
        let Some(file) = it.next() else { continue };
        let file = file.trim_start_matches('*');
        let leaf = file.rsplit(['/', '\\']).next().unwrap_or(file);
        if (leaf == name || file == name)
            && hash.len() == 64
            && hash.chars().all(|c| c.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

/// 计算文件 SHA-256（小写十六进制）。
#[cfg(not(target_family = "wasm"))]
pub fn sha256_file(path: &Path) -> Result<String, String> {
    let mut f = fs::File::open(path).map_err(|e| format!("打开文件失败：{e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|e| format!("读取文件失败：{e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// 用户取消下载的共享标记（胶囊上的 × = 「本次稍后」）。
#[derive(Clone, Debug, Default)]
pub struct CancelFlag(Arc<AtomicBool>);

impl CancelFlag {
    pub fn new() -> Self {
        Self::default()
    }

    /// 取消下载（当前侧栏 UI 不提供取消入口，保留给单测与后续入口）。
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// 用户主动取消下载时的错误文案；调用方据此回到「稍后」而不是失败。
pub const CANCELLED: &str = "更新已取消";

/// 下载过程中的事件：进度（含总大小，未知为 None）与开始校验。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadEvent {
    Progress { received: u64, total: Option<u64> },
    Verifying,
}

/// 是否超过安装包硬上限（预检 Content-Length 与读取后复核共用）。
fn exceeds_download_cap(bytes: u64) -> bool {
    bytes > MAX_DOWNLOAD_BYTES
}

/// 带进度回调与取消能力的下载：写入 `.part` 后再校验，成功才改名为正式文件。
///
/// 进度回调在 UI 线程之外被调用（下载线程），调用方通过通道把事件送回界面；
/// 取消标记在每次读取分片之间检查，最多等一个读取超时（30s）就会中止。
#[cfg(not(target_family = "wasm"))]
pub fn download_with_progress(
    offer: &Offer,
    dir: &Path,
    cancel: &CancelFlag,
    on_event: &mut dyn FnMut(DownloadEvent),
) -> Result<PathBuf, String> {
    validate_asset_name(&offer.asset.name)?;
    validate_url(&offer.asset.url)?;
    validate_url(&offer.sums_url)?;
    let name = offer.asset.name.clone();
    let _ = fs::create_dir_all(dir);
    let dest = dir.join(&name);
    let tmp = dir.join(format!("{name}.part"));
    let result = download_inner(offer, &name, &tmp, &dest, cancel, on_event);
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
        let _ = fs::remove_file(&dest);
    }
    result.map(|_| dest)
}

#[cfg(not(target_family = "wasm"))]
fn download_inner(
    offer: &Offer,
    name: &str,
    tmp: &Path,
    dest: &Path,
    cancel: &CancelFlag,
    on_event: &mut dyn FnMut(DownloadEvent),
) -> Result<(), String> {
    let resp = call_following(&offer.asset.url, &download_agent(), false)
        .map_err(|e| format!("下载安装包失败：{e}"))?;
    if cancel.is_cancelled() {
        return Err(CANCELLED.to_string());
    }
    // 预检声明的体积；未知长度时由 reader 的 take 上限兜底。
    let total = resp
        .header("Content-Length")
        .and_then(|v| v.trim().parse::<u64>().ok());
    if let Some(declared) = total {
        if exceeds_download_cap(declared) {
            return Err(format!(
                "安装包体积（{declared} 字节）超过下载上限（{MAX_DOWNLOAD_BYTES} 字节），已取消下载"
            ));
        }
    }
    on_event(DownloadEvent::Progress { received: 0, total });
    {
        let mut file = fs::File::create(tmp).map_err(|e| format!("创建下载文件失败：{e}"))?;
        let mut reader = resp.into_reader().take(MAX_DOWNLOAD_BYTES + 1);
        let mut buf = [0u8; 64 * 1024];
        let mut received = 0u64;
        let mut last_emit = Instant::now();
        loop {
            if cancel.is_cancelled() {
                return Err(CANCELLED.to_string());
            }
            let n = reader
                .read(&mut buf)
                .map_err(|e| format!("读取下载数据失败：{e}"))?;
            if n == 0 {
                break;
            }
            received += n as u64;
            file.write_all(&buf[..n])
                .map_err(|e| format!("写入下载文件失败：{e}"))?;
            // 界面只需要约 20Hz 的进度：分片事件按 50ms 节流，收尾再补一次。
            if last_emit.elapsed() >= Duration::from_millis(50) {
                last_emit = Instant::now();
                on_event(DownloadEvent::Progress { received, total });
            }
        }
        file.flush().map_err(|e| format!("写入下载文件失败：{e}"))?;
        file.sync_all()
            .map_err(|e| format!("写入下载文件失败：{e}"))?;
        on_event(DownloadEvent::Progress { received, total });
    }
    let written = fs::metadata(tmp).map(|m| m.len()).unwrap_or(0);
    if exceeds_download_cap(written) {
        return Err(format!(
            "安装包下载超过上限（{written} > {MAX_DOWNLOAD_BYTES} 字节），已删除不完整文件"
        ));
    }
    if cancel.is_cancelled() {
        return Err(CANCELLED.to_string());
    }
    let sums = http_get_text(&offer.sums_url)?;
    let expected = find_sha256(&sums, name).ok_or_else(|| {
        format!("{SHA256SUMS} 中缺少 {name} 的校验和，已拒绝安装")
    })?;
    if cancel.is_cancelled() {
        return Err(CANCELLED.to_string());
    }
    on_event(DownloadEvent::Verifying);
    let actual = sha256_file(tmp)?;
    if actual != expected {
        return Err(format!(
            "安装包校验失败（SHA-256 不匹配：期望 {expected}，实际 {actual}），已删除损坏文件"
        ));
    }
    fs::rename(tmp, dest).map_err(|e| format!("保存安装包失败：{e}"))?;
    Ok(())
}

/// 打开安装包所在文件夹（Windows 资源管理器 / macOS Finder）。
#[cfg(not(target_family = "wasm"))]
pub fn reveal_installer(path: &Path) {
    let _ = crate::platform::shell::reveal_in_file_manager(path);
}

/// 网页演示不连更新服务器。
#[cfg(target_family = "wasm")]
pub fn check(_api: &str, _current: &str, _target: Target) -> Result<Option<Offer>, String> {
    Err("网页演示版不检查更新".to_string())
}

/// 网页演示没有安装包下载。
#[cfg(target_family = "wasm")]
pub fn download_dir() -> PathBuf {
    PathBuf::from("web-demo-downloads")
}

/// 网页演示没有安装包下载。
#[cfg(target_family = "wasm")]
pub fn download_with_progress(
    _offer: &Offer,
    _dir: &Path,
    _cancel: &CancelFlag,
    _on_event: &mut dyn FnMut(DownloadEvent),
) -> Result<PathBuf, String> {
    Err("网页演示版不支持下载更新".to_string())
}

/// 网页演示没有本地安装包可定位。
#[cfg(target_family = "wasm")]
pub fn reveal_installer(_path: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_check_is_debounced_for_ten_minutes() {
        assert_eq!(CHECK_INTERVAL_SECS, 10 * 60, "防抖间隔应固定为 10 分钟");

        let now = 1_800_000_000;
        // 从未检查过：立即到期。
        assert!(auto_check_due_at(None, now));
        assert!(auto_check_due(None));
        // 9 分钟内（含刚好 9 分钟、差 1 秒满 10 分钟）：跳过。
        assert!(!auto_check_due_at(Some(now), now));
        assert!(!auto_check_due_at(Some(now - 9 * 60), now));
        assert!(!auto_check_due_at(Some(now - CHECK_INTERVAL_SECS + 1), now));
        // 满 10 分钟：到期。
        assert!(auto_check_due_at(Some(now - CHECK_INTERVAL_SECS), now));
        assert!(auto_check_due_at(Some(now - CHECK_INTERVAL_SECS - 1), now));
        // 时钟回拨（未来时间戳）不应触发联网。
        assert!(!auto_check_due_at(Some(now + 10_000), now));
    }

    #[test]
    fn download_cap_boundary_is_enforced() {
        assert!(!exceeds_download_cap(0));
        assert!(!exceeds_download_cap(MAX_DOWNLOAD_BYTES));
        assert!(exceeds_download_cap(MAX_DOWNLOAD_BYTES + 1));
        assert!(exceeds_download_cap(u64::MAX));
    }

}
