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

// ---------- 版本号 ----------

/// 语义化版本号：多段数字 + SemVer 预发布标识。
///
/// 缺失的 major/minor/patch 按 0 补齐（`v0.2` 等价于 `v0.2.0`），但核心段必须是纯数字；
/// 预发布按 SemVer 规则比较（数字标识按数值、字母标识按字典序，数字低于字母），
/// `0.2.0-alpha.1 < 0.2.0-rc.1 < 0.2.0-rc.2 < 0.2.0`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub nums: Vec<u64>,
    pub prerelease: Vec<String>,
}

impl Version {
    /// 严格解析 `v0.2.0` / `1.10.3-beta.1+build` 等写法；非法段一律拒绝。
    pub fn parse(raw: &str) -> Option<Self> {
        let s = raw.trim();
        let s = s.strip_prefix(['v', 'V']).unwrap_or(s);
        // 先拆 build metadata（校验后丢弃）与预发布段。
        let (core_and_pre, build) = match s.split_once('+') {
            Some((a, b)) => (a, Some(b)),
            None => (s, None),
        };
        if let Some(build) = build {
            if build.is_empty()
                || !build.split('.').all(|part| {
                    !part.is_empty()
                        && part
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '-')
                })
            {
                return None;
            }
        }
        let (core, pre) = match core_and_pre.split_once('-') {
            Some((core, pre)) => (core, Some(pre)),
            None => (core_and_pre, None),
        };
        if core.is_empty() {
            return None;
        }
        let mut nums = Vec::new();
        for part in core.split('.') {
            // 必须是纯数字段：`1abc`、`3foo`、空段都拒绝。
            if part.is_empty() || !part.chars().all(|c| c.is_ascii_digit()) {
                return None;
            }
            nums.push(part.parse::<u64>().ok()?);
        }
        while nums.len() < 3 {
            nums.push(0);
        }
        let mut prerelease = Vec::new();
        if let Some(pre) = pre {
            if pre.is_empty() {
                return None;
            }
            for id in pre.split('.') {
                if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                    return None;
                }
                // 数字标识不允许前导零（SemVer）。
                if id.len() > 1
                    && id.starts_with('0')
                    && id.chars().all(|c| c.is_ascii_digit())
                {
                    return None;
                }
                prerelease.push(id.to_string());
            }
        }
        Some(Version { nums, prerelease })
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        let len = self.nums.len().max(other.nums.len());
        for i in 0..len {
            let a = self.nums.get(i).copied().unwrap_or(0);
            let b = other.nums.get(i).copied().unwrap_or(0);
            match a.cmp(&b) {
                Ordering::Equal => {}
                other => return other,
            }
        }
        match (self.prerelease.is_empty(), other.prerelease.is_empty()) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            (false, false) => {
                for (a, b) in self.prerelease.iter().zip(other.prerelease.iter()) {
                    let ord = compare_prerelease_id(a, b);
                    if ord != Ordering::Equal {
                        return ord;
                    }
                }
                self.prerelease.len().cmp(&other.prerelease.len())
            }
        }
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

fn compare_prerelease_id(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let a_num = a.chars().all(|c| c.is_ascii_digit());
    let b_num = b.chars().all(|c| c.is_ascii_digit());
    match (a_num, b_num) {
        (true, true) => a
            .parse::<u64>()
            .unwrap_or(u64::MAX)
            .cmp(&b.parse::<u64>().unwrap_or(u64::MAX)),
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (false, false) => a.cmp(b),
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let core = self
            .nums
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join(".");
        write!(f, "{core}")?;
        if !self.prerelease.is_empty() {
            write!(f, "-{}", self.prerelease.join("."))?;
        }
        Ok(())
    }
}

/// 去掉标签前缀 `v`，用于界面展示。
pub fn display_version(tag: &str) -> String {
    let t = tag.trim();
    t.strip_prefix(['v', 'V']).unwrap_or(t).to_string()
}

// ---------- 平台资产 ----------

/// 需要匹配的安装包类型。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    MacosArm64,
    MacosX86_64,
    WindowsX64,
    LinuxX86_64,
}

impl Target {
    /// 当前编译目标对应的安装包类型；不支持的平台返回 `None`。
    pub fn current() -> Option<Self> {
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        {
            Some(Target::MacosArm64)
        }
        #[cfg(all(target_os = "macos", not(target_arch = "aarch64")))]
        {
            Some(Target::MacosX86_64)
        }
        #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
        {
            Some(Target::WindowsX64)
        }
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        {
            Some(Target::LinuxX86_64)
        }
        #[cfg(not(any(
            all(target_os = "macos", target_arch = "aarch64"),
            all(target_os = "macos", not(target_arch = "aarch64")),
            all(target_os = "windows", target_arch = "x86_64"),
            all(target_os = "linux", target_arch = "x86_64"),
        )))]
        {
            None
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Target::MacosArm64 => "macOS Apple Silicon",
            Target::MacosX86_64 => "macOS Intel",
            Target::WindowsX64 => "Windows x64",
            Target::LinuxX86_64 => "Linux x86_64",
        }
    }

    /// 资产名是否属于该平台的安装包（`Fullfold-v0.2.0-macos-arm64.dmg` 等）。
    pub fn matches(self, name: &str) -> bool {
        let n = name.to_ascii_lowercase();
        match self {
            Target::MacosArm64 => {
                n.ends_with(".dmg") && (n.contains("macos-arm64") || n.contains("mac-arm64"))
            }
            Target::MacosX86_64 => {
                n.ends_with(".dmg")
                    && (n.contains("macos-x86_64")
                        || n.contains("macos-x64")
                        || n.contains("macos-intel"))
            }
            Target::WindowsX64 => {
                let is_setup_exe =
                    n.ends_with(".exe") && (n.contains("setup") || n.contains("installer"));
                (is_setup_exe || n.ends_with(".zip"))
                    && n.contains("windows")
                    && (n.contains("x64") || n.contains("x86_64"))
            }
            Target::LinuxX86_64 => {
                (n.ends_with(".tar.gz") || n.ends_with(".tgz"))
                    && n.contains("linux")
                    && (n.contains("x86_64") || n.contains("x64"))
            }
        }
    }

    /// 从一组 Release 资产中挑选最适合当前平台的安装包。
    ///
    /// Windows x64 同时发布一键安装向导（`.exe`）与绿色便携包（`.zip`）时，优先选 `.exe` 安装向导；
    /// 旧版本仅提供 `.zip` 时自动回退到 `.zip`，保证平滑升级。
    pub fn select_asset<'a>(self, assets: &'a [Asset]) -> Option<&'a Asset> {
        if matches!(self, Target::WindowsX64) {
            if let Some(installer) = assets.iter().find(|a| {
                self.matches(&a.name) && a.name.to_ascii_lowercase().ends_with(".exe")
            }) {
                return Some(installer);
            }
        }
        assets.iter().find(|a| self.matches(&a.name))
    }
}

// ---------- Release 解析 ----------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub tag: String,
    pub notes: Option<String>,
    pub page_url: Option<String>,
    pub assets: Vec<Asset>,
}

/// 解析 GitHub `releases/latest` JSON（只取更新需要的字段）。
pub fn parse_release(json: &str) -> Result<Release, String> {
    let v: serde_json::Value =
        serde_json::from_str(json).map_err(|e| format!("更新信息解析失败：{e}"))?;
    let tag = v
        .get("tag_name")
        .and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .ok_or_else(|| "更新信息缺少 tag_name".to_string())?
        .to_string();
    let notes = v
        .get("body")
        .and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string);
    let page_url = v
        .get("html_url")
        .and_then(|x| x.as_str())
        .map(str::to_string);
    let mut assets = Vec::new();
    if let Some(list) = v.get("assets").and_then(|x| x.as_array()) {
        for a in list {
            let Some(name) = a.get("name").and_then(|x| x.as_str()) else {
                continue;
            };
            let Some(url) = a.get("browser_download_url").and_then(|x| x.as_str()) else {
                continue;
            };
            assets.push(Asset {
                name: name.to_string(),
                url: url.to_string(),
                size: a.get("size").and_then(|x| x.as_u64()),
            });
        }
    }
    Ok(Release {
        tag,
        notes,
        page_url,
        assets,
    })
}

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

/// 下载安装包并按 `SHA256SUMS.txt` 校验（无进度回调版本，供单测与脚本复用）。
#[cfg(test)]
#[cfg(not(target_family = "wasm"))]
pub fn download(offer: &Offer, dir: &Path) -> Result<PathBuf, String> {
    download_with_progress(offer, dir, &CancelFlag::new(), &mut |_| {})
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
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        // raw_arg 让 `/select,"含空格的完整路径"` 原样传给资源管理器，避免被再次加引号。
        let _ = std::process::Command::new("explorer")
            .raw_arg(format!("/select,\"{}\"", path.display()))
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg("-R").arg(path).spawn();
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        if let Some(dir) = path.parent() {
            let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
        }
    }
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
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    #[test]
    fn version_parsing_and_ordering() {
        assert!(Version::parse("v0.2.0").unwrap() > Version::parse("0.1.0").unwrap());
        assert!(Version::parse("1.10.0").unwrap() > Version::parse("1.9.9").unwrap());
        assert_eq!(Version::parse("0.2").unwrap(), Version::parse("v0.2.0").unwrap());
        assert_eq!(Version::parse("0.1.0+build7").unwrap(), Version::parse("0.1.0").unwrap());
        assert_eq!(Version::parse("v1.2.3").unwrap().to_string(), "1.2.3");
        // 多段数字版本：按段比较，末尾 0 不改变大小关系。
        assert!(Version::parse("1.2.3.4").unwrap() > Version::parse("1.2.3").unwrap());
        assert_eq!(
            Version::parse("1.2.3.0")
                .unwrap()
                .cmp(&Version::parse("1.2.3").unwrap()),
            std::cmp::Ordering::Equal
        );
        assert_eq!(
            Version::parse("1.2.3.4").unwrap().to_string(),
            "1.2.3.4"
        );
    }

    #[test]
    fn version_prerelease_follows_semver_order() {
        let order = [
            "0.2.0-alpha.1",
            "0.2.0-rc.1",
            "0.2.0-rc.2",
            "0.2.0",
        ];
        for pair in order.windows(2) {
            let low = Version::parse(pair[0]).unwrap();
            let high = Version::parse(pair[1]).unwrap();
            assert!(low < high, "{} 应低于 {}", pair[0], pair[1]);
        }
        // 数字标识低于字母标识，数字间按数值比较。
        assert!(Version::parse("1.0.0-2").unwrap() < Version::parse("1.0.0-alpha").unwrap());
        assert!(Version::parse("1.0.0-9").unwrap() < Version::parse("1.0.0-10").unwrap());
        assert!(Version::parse("1.0.0").unwrap() > Version::parse("1.0.0-beta").unwrap());
    }

    #[test]
    fn version_parsing_rejects_malformed_tags() {
        for bad in [
            "main", "v", "1abc.2.3", "1.2.3foo", "1.2.3.bad", "1..2", "", "1.2.",
            "1.2.3-", "1.2.3-alpha..1", "1.2.3-alpha_1", "1.2.3+", "1.2.3-beta+",
            "1.2.3-01",
        ] {
            assert!(Version::parse(bad).is_none(), "应拒绝非法版本号：{bad:?}");
        }
        // 连字符标识与合法预发布仍被接受。
        assert!(Version::parse("1.2.3-rc-1").is_some());
        assert!(Version::parse("1.2.3-0.3.7").is_some());
    }

    #[test]
    fn update_urls_require_https_except_loopback() {
        assert!(validate_url("https://api.github.com/repos/Lzjin426/fullfold/releases/latest").is_ok());
        assert!(validate_url("https://example.com/path?q=1").is_ok());
        assert!(validate_url("http://127.0.0.1:47832/latest").is_ok());
        assert!(validate_url("http://localhost:47832/latest").is_ok());
        assert!(validate_url("http://[::1]:47832/latest").is_ok());
        for bad in [
            "http://example.com/latest",
            "http://127.0.0.2/latest",
            "ftp://example.com/latest",
            "file:///C:/x.zip",
            "api.github.com/latest",
            "http://localhost.evil.com/latest",
        ] {
            assert!(validate_url(bad).is_err(), "应拒绝更新地址：{bad}");
        }
    }

    #[test]
    fn asset_names_must_be_single_safe_file_names() {
        for good in [
            "Fullfold-v0.2.0-windows-x64-setup.exe",
            "Fullfold-v0.2.0-windows-x64.zip",
            "Fullfold-v0.2.0-macos-arm64.dmg",
            "Fullfold-v0.2.0-linux-x86_64.tar.gz",
        ] {
            assert!(validate_asset_name(good).is_ok(), "应接受合法资产名：{good}");
        }
        for bad in [
            "../evil.zip",
            "..\\evil.zip",
            "dir/evil.zip",
            "dir\\evil.zip",
            "C:Fullfold-v1.0.0-windows-x64.zip",
            "C:\\Temp\\evil.zip",
            "evil\u{0}.zip",
            "evil?.zip",
            "evil*.zip",
            "evil|.zip",
            "evil\".zip",
            "evil<.zip",
            "evil>.zip",
            "evil.zip.",
            "evil ",
            "evil .",
            "",
        ] {
            assert!(validate_asset_name(bad).is_err(), "应拒绝非法资产名：{bad:?}");
        }
        // 盘符前缀即便没有分隔符也会被拒（Windows 上 Path 会把它拆成 Prefix + Normal）。
        assert!(validate_asset_name("C:Fullfold-v1.0.0-windows-x64.zip").is_err());
    }

    #[test]
    fn redirects_to_plain_http_are_rejected_before_following() {
        let server = MockServer::start(|port| {
            vec![
                (
                    "/latest".to_string(),
                    redirect("http://evil.invalid/fullfold/latest"),
                ),
                // 未使用的合法路由，占位便于端口探测
                (format!("/unused-{port}"), ok_body(b"unused")),
            ]
        });
        let api = format!("http://127.0.0.1:{}/latest", server.port);
        let err = check(&api, "0.1.0", Target::WindowsX64).expect_err("HTTP 降级必须被拒绝");
        assert!(err.contains("HTTPS"), "{err}");
    }

    #[test]
    fn platform_assets_match_release_names() {
        let names = [
            "Fullfold-v0.2.0-macos-arm64.dmg",
            "Fullfold-v0.2.0-macos-x86_64.dmg",
            "Fullfold-v0.2.0-windows-x64-setup.exe",
            "Fullfold-v0.2.0-windows-x64.zip",
            "Fullfold-v0.2.0-linux-x86_64.tar.gz",
        ];
        assert!(Target::MacosArm64.matches(names[0]));
        assert!(!Target::MacosX86_64.matches(names[0]));
        assert!(Target::MacosX86_64.matches(names[1]));
        assert!(Target::WindowsX64.matches(names[2]));
        assert!(Target::WindowsX64.matches("Fullfold-v0.2.0-windows-x64-SETUP.EXE"));
        assert!(Target::WindowsX64.matches(names[3]));
        assert!(!Target::WindowsX64.matches("Fullfold-v0.2.0-windows-arm64-setup.exe"));
        assert!(!Target::WindowsX64.matches("fullfold-cli-v0.2.0-windows-x64.exe"));
        assert!(!Target::WindowsX64.matches("fullfold-extension-chromium-v0.2.0.zip"));
        assert!(Target::LinuxX86_64.matches(names[4]));
        assert!(!Target::LinuxX86_64.matches(names[2]));
        assert!(!Target::LinuxX86_64.matches(names[3]));
        for t in [
            Target::MacosArm64,
            Target::MacosX86_64,
            Target::WindowsX64,
            Target::LinuxX86_64,
        ] {
            assert!(!t.matches(SHA256SUMS));
        }
    }

    #[test]
    fn windows_select_asset_prefers_installer_over_portable_zip() {
        let zip = Asset {
            name: "Fullfold-v0.3.0-windows-x64.zip".to_string(),
            url: "https://example.invalid/zip".to_string(),
            size: Some(100),
        };
        let setup = Asset {
            name: "Fullfold-v0.3.0-windows-x64-setup.exe".to_string(),
            url: "https://example.invalid/setup".to_string(),
            size: Some(90),
        };
        // 无论便携 zip 在前还是安装向导在前，都必须优先选中一键安装向导 .exe。
        let zip_first = [zip.clone(), setup.clone()];
        assert_eq!(
            Target::WindowsX64.select_asset(&zip_first).map(|a| a.name.as_str()),
            Some("Fullfold-v0.3.0-windows-x64-setup.exe")
        );
        let setup_first = [setup, zip.clone()];
        assert_eq!(
            Target::WindowsX64.select_asset(&setup_first).map(|a| a.name.as_str()),
            Some("Fullfold-v0.3.0-windows-x64-setup.exe")
        );
        // 仅提供旧版便携 zip 时自动回退，不破坏兼容。
        let zip_only = [zip];
        assert_eq!(
            Target::WindowsX64.select_asset(&zip_only).map(|a| a.name.as_str()),
            Some("Fullfold-v0.3.0-windows-x64.zip")
        );
    }

    #[test]
    fn release_json_is_parsed_into_offer() {
        let release = parse_release(&release_json(4242, "v9.9.9")).unwrap();
        assert_eq!(release.tag, "v9.9.9");
        let offer = offer_from(&release, Target::WindowsX64).expect("应匹配 Windows 安装包");
        assert_eq!(offer.version, "9.9.9");
        assert_eq!(offer.asset.name, "Fullfold-v9.9.9-windows-x64.zip");
        assert_eq!(offer.sums_url, "http://127.0.0.1:4242/SHA256SUMS.txt");

        // 当前平台没有对应资产时要给出明确原因。
        let err = offer_from(&release, Target::MacosArm64).unwrap_err();
        assert!(err.contains("macOS Apple Silicon"), "{err}");
    }

    #[test]
    fn sha256sums_lookup_supports_star_and_paths() {
        let h = "a".repeat(64);
        // 单列杂行在前，扫描不应提前终止。
        let sums = format!("just-one-column\n\n{h}  dist/Fullfold-v1.0.0-windows-x64.zip\n");
        assert_eq!(
            find_sha256(&sums, "Fullfold-v1.0.0-windows-x64.zip").as_deref(),
            Some(h.as_str())
        );
        let star = format!("{} *Other.zip\n", "b".repeat(64));
        assert_eq!(
            find_sha256(&star, "Other.zip").as_deref(),
            Some("b".repeat(64).as_str())
        );
        assert!(find_sha256(&sums, "missing.zip").is_none());
        assert!(find_sha256("not-a-hash  file.zip", "file.zip").is_none());
        assert!(find_sha256("only-one-column\nalso-only", "file.zip").is_none());
    }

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

    #[test]
    fn auto_download_gating_respects_plan_and_blocked_version() {
        // 可自动安装且版本未被记录拦截：自动下载。
        assert!(auto_download_allowed(true, false, false));
        // 便携版 / Linux 等不可自动安装：自动路径不下整包。
        assert!(!auto_download_allowed(false, false, false));
        // 同版本失败过 / 已下载待手动：自动路径不重复下载（新版本会清掉记录）。
        assert!(!auto_download_allowed(true, true, false));
        assert!(!auto_download_allowed(false, true, false));
        // 用户显式「重试安装」：始终允许。
        assert!(auto_download_allowed(false, true, true));
        assert!(auto_download_allowed(true, true, true));
    }

    #[test]
    fn check_download_and_verify_end_to_end() {
        let payload = b"fullfold fake installer payload for sha256 e2e test".to_vec();
        let hash = hex_sha256(&payload);
        let server = MockServer::start(|port| {
            vec![
                (
                    "/latest".to_string(),
                    ok_body(release_json(port, "v9.9.9")),
                ),
                (
                    "/SHA256SUMS.txt".to_string(),
                    ok_body(format!("{hash}  Fullfold-v9.9.9-windows-x64.zip\n")),
                ),
                (
                    "/download/Fullfold-v9.9.9-windows-x64.zip".to_string(),
                    ok_body(payload.clone()),
                ),
            ]
        });
        let api = format!("http://127.0.0.1:{}/latest", server.port);
        let offer = check(&api, "0.1.0", Target::WindowsX64)
            .expect("检查更新应成功")
            .expect("应发现新版本");
        assert_eq!(offer.version, "9.9.9");

        let dir = std::env::temp_dir().join(format!("fullfold_update_e2e_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = download(&offer, &dir).expect("下载与校验应通过");
        assert!(path.is_file());
        assert_eq!(sha256_file(&path).unwrap(), hash);
        assert_eq!(fs::read(&path).unwrap(), payload);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn oversized_declared_package_is_rejected_and_cleaned() {
        let server = MockServer::start(|port| {
            vec![
                (
                    "/latest".to_string(),
                    ok_body(release_json(port, "v9.9.9")),
                ),
                (
                    "/SHA256SUMS.txt".to_string(),
                    ok_body(format!("{}  Fullfold-v9.9.9-windows-x64.zip\n", "0".repeat(64))),
                ),
                (
                    "/download/Fullfold-v9.9.9-windows-x64.zip".to_string(),
                    Route {
                        status: 200,
                        location: None,
                        // 声明体积超过上限，应在读取前即被拒绝。
                        declared: Some(MAX_DOWNLOAD_BYTES + 1),
                        body: b"tiny body that must not be trusted".to_vec(),
                        ..Route::default()
                    },
                ),
            ]
        });
        let api = format!("http://127.0.0.1:{}/latest", server.port);
        let offer = check(&api, "0.1.0", Target::WindowsX64).unwrap().unwrap();
        let dir = std::env::temp_dir().join(format!("fullfold_update_cap_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let err = download(&offer, &dir).expect_err("超过上限的安装包必须被拒绝");
        assert!(err.contains("上限"), "{err}");
        assert!(!dir.join("Fullfold-v9.9.9-windows-x64.zip").exists());
        assert!(!dir.join("Fullfold-v9.9.9-windows-x64.zip.part").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn tampered_package_is_rejected_and_deleted() {
        let payload = b"fullfold fake installer payload".to_vec();
        let wrong = "0".repeat(64);
        let server = MockServer::start(|port| {
            vec![
                (
                    "/latest".to_string(),
                    ok_body(release_json(port, "v9.9.9")),
                ),
                (
                    "/SHA256SUMS.txt".to_string(),
                    ok_body(format!("{wrong}  Fullfold-v9.9.9-windows-x64.zip\n")),
                ),
                (
                    "/download/Fullfold-v9.9.9-windows-x64.zip".to_string(),
                    ok_body(payload.clone()),
                ),
            ]
        });
        let api = format!("http://127.0.0.1:{}/latest", server.port);
        let offer = check(&api, "0.1.0", Target::WindowsX64)
            .unwrap()
            .unwrap();
        let dir = std::env::temp_dir().join(format!("fullfold_update_bad_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let err = download(&offer, &dir).expect_err("篡改的安装包必须被拒绝");
        assert!(err.contains("SHA-256"), "{err}");
        // 损坏文件（含 .part 中间文件）必须被清理。
        assert!(!dir.join("Fullfold-v9.9.9-windows-x64.zip").exists());
        assert!(!dir.join("Fullfold-v9.9.9-windows-x64.zip.part").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_checksum_entry_is_rejected() {
        let payload = b"whatever".to_vec();
        let server = MockServer::start(|port| {
            vec![
                (
                    "/latest".to_string(),
                    ok_body(release_json(port, "v9.9.9")),
                ),
                ("/SHA256SUMS.txt".to_string(), ok_body(b"# empty sums\n".to_vec())),
                (
                    "/download/Fullfold-v9.9.9-windows-x64.zip".to_string(),
                    ok_body(payload.clone()),
                ),
            ]
        });
        let api = format!("http://127.0.0.1:{}/latest", server.port);
        let offer = check(&api, "0.1.0", Target::WindowsX64).unwrap().unwrap();
        let dir = std::env::temp_dir().join(format!("fullfold_update_nosum_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let err = download(&offer, &dir).expect_err("缺少校验和必须拒绝");
        assert!(err.contains("SHA256SUMS.txt"), "{err}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn pill_model_covers_every_installer_state() {
        let offer = Offer {
            version: "0.0.4".to_string(),
            tag: "v0.0.4".to_string(),
            asset: Asset {
                name: "Fullfold-v0.0.4-windows-x64-setup.exe".to_string(),
                url: "https://example.invalid/setup".to_string(),
                size: Some(10_000),
            },
            sums_url: "https://example.invalid/SHA256SUMS.txt".to_string(),
            notes: None,
            page_url: None,
        };
        let available = State::Available(offer.clone());
        let model = pill_model(&available).expect("发现新版应展示胶囊");
        assert_eq!(model.text, "发现新版本 v0.0.4");
        assert_eq!(model.trailing.as_deref(), Some("更新"));
        assert_eq!(model.action, PillAction::Download);
        assert!(model.progress.is_none());

        let downloading = State::Downloading {
            offer: offer.clone(),
            received: 4_200,
            total: Some(10_000),
        };
        let model = pill_model(&downloading).unwrap();
        // 文案不带百分比：进度只由胶囊内 2px 细线表达。
        assert_eq!(model.text, "正在下载 v0.0.4");
        assert!(model.trailing.is_none());
        assert!((model.progress.unwrap() - 0.42).abs() < 0.001);

        let verifying = State::Verifying {
            offer: offer.clone(),
        };
        let model = pill_model(&verifying).unwrap();
        assert_eq!(model.text, "正在校验 v0.0.4…");
        assert_eq!(model.progress, Some(1.0));
        assert!(model.trailing.is_none());

        let installing = State::Installing {
            version: "0.0.4".to_string(),
            path: PathBuf::from("/tmp/setup.exe"),
        };
        let model = pill_model(&installing).unwrap();
        assert_eq!(model.text, "正在安装 v0.0.4…");
        assert!(model.trailing.is_none());

        let restarting = State::Restarting {
            version: "0.0.4".to_string(),
        };
        assert_eq!(pill_model(&restarting).unwrap().text, "即将重启…");

        let ready = State::Ready {
            version: "0.0.4".to_string(),
            path: PathBuf::from("C:/Users/alice/AppData/Local/Temp/setup.exe"),
        };
        let model = pill_model(&ready).unwrap();
        assert_eq!(model.text, "v0.0.4 已下载");
        assert_eq!(model.trailing.as_deref(), Some("打开安装包"));
        assert_eq!(
            model.action,
            PillAction::Reveal(PathBuf::from("C:/Users/alice/AppData/Local/Temp/setup.exe"))
        );

        let failed = State::InstallFailed {
            version: "0.0.4".to_string(),
            path: PathBuf::from("C:/Users/alice/AppData/Local/Temp/setup.exe"),
            message: "被拦截".to_string(),
        };
        let model = pill_model(&failed).unwrap();
        assert_eq!(model.text, "v0.0.4 更新未完成");
        assert_eq!(model.trailing.as_deref(), Some("打开安装包"));
        assert_eq!(
            model.action,
            PillAction::Reveal(PathBuf::from("C:/Users/alice/AppData/Local/Temp/setup.exe"))
        );

        // 检查 / 下载失败：可点进设置页查看详情。
        let model = pill_model(&State::Failed("网络错误".into())).unwrap();
        assert_eq!(model.text, "更新失败");
        assert_eq!(model.trailing.as_deref(), Some("查看详情"));
        assert_eq!(model.action, PillAction::OpenSettings);

        // 静默状态不展示胶囊。
        assert!(pill_model(&State::Idle).is_none());
        assert!(pill_model(&State::Checking).is_none());
        assert!(pill_model(&State::Current).is_none());
        assert!(installing.is_busy());
        assert!(!available.is_busy());
    }

    #[test]
    fn progress_percent_never_reports_done_early() {
        assert_eq!(download_progress(0, Some(100)), Some(0.0));
        assert_eq!(download_progress(50, Some(100)), Some(0.5));
        assert_eq!(download_progress(100, Some(100)), Some(1.0));
        // 超出声明大小（分块下载 / 服务端长度不准）仍钳制在 100%。
        assert_eq!(download_progress(200, Some(100)), Some(1.0));
        assert_eq!(download_progress(10, None), None);
        assert_eq!(download_progress(10, Some(0)), None);

        assert_eq!(progress_percent(0, Some(100)), Some(0));
        assert_eq!(progress_percent(1, Some(3)), Some(33));
        assert_eq!(progress_percent(99, Some(100)), Some(99));
        // 未收满时四舍五入也不许显示 100%。
        assert_eq!(progress_percent(999, Some(1000)), Some(99));
        assert_eq!(progress_percent(1000, Some(1000)), Some(100));
        assert_eq!(progress_percent(1, None), None);
    }

    #[test]
    fn download_reports_progress_and_verifying_in_order() {
        let payload = vec![7u8; 200 * 1024];
        let hash = hex_sha256(&payload);
        let server = MockServer::start(|port| {
            vec![
                (
                    "/latest".to_string(),
                    ok_body(release_json(port, "v9.9.9")),
                ),
                (
                    "/SHA256SUMS.txt".to_string(),
                    ok_body(format!("{hash}  Fullfold-v9.9.9-windows-x64.zip\n")),
                ),
                (
                    "/download/Fullfold-v9.9.9-windows-x64.zip".to_string(),
                    ok_body(payload.clone()),
                ),
            ]
        });
        let api = format!("http://127.0.0.1:{}/latest", server.port);
        let offer = check(&api, "0.1.0", Target::WindowsX64).unwrap().unwrap();
        let dir = std::env::temp_dir().join(format!("fullfold_update_progress_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut events = Vec::new();
        let path = download_with_progress(&offer, &dir, &CancelFlag::new(), &mut |ev| {
            events.push(ev)
        })
        .expect("带进度的下载应成功");
        assert!(path.is_file());
        let first = events.first().expect("至少应有初始进度事件");
        assert_eq!(
            *first,
            DownloadEvent::Progress {
                received: 0,
                total: Some(payload.len() as u64)
            }
        );
        let last_progress = events
            .iter()
            .rev()
            .find_map(|ev| match ev {
                DownloadEvent::Progress { received, .. } => Some(*received),
                _ => None,
            })
            .unwrap();
        assert_eq!(last_progress, payload.len() as u64);
        assert!(
            matches!(events.last(), Some(DownloadEvent::Verifying)),
            "校验事件应在所有进度事件之后：{events:?}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cancelled_download_stops_and_cleans_partial_file() {
        let payload = vec![3u8; 512 * 1024];
        let hash = hex_sha256(&payload);
        let server = MockServer::start(|port| {
            vec![
                (
                    "/latest".to_string(),
                    ok_body(release_json(port, "v9.9.9")),
                ),
                (
                    "/SHA256SUMS.txt".to_string(),
                    ok_body(format!("{hash}  Fullfold-v9.9.9-windows-x64.zip\n")),
                ),
                (
                    "/download/Fullfold-v9.9.9-windows-x64.zip".to_string(),
                    ok_body(payload.clone()),
                ),
            ]
        });
        let api = format!("http://127.0.0.1:{}/latest", server.port);
        let offer = check(&api, "0.1.0", Target::WindowsX64).unwrap().unwrap();
        let dir = std::env::temp_dir().join(format!("fullfold_update_cancel_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        // 下载开始前就置位：即使数据已在路上也必须立刻中止。
        let cancel = CancelFlag::new();
        cancel.cancel();
        let err = download_with_progress(&offer, &dir, &cancel, &mut |_| {})
            .expect_err("取消后不得完成下载");
        assert_eq!(err, CANCELLED);
        assert!(!dir.join("Fullfold-v9.9.9-windows-x64.zip").exists());
        assert!(!dir.join("Fullfold-v9.9.9-windows-x64.zip.part").exists());
        let _ = fs::remove_dir_all(&dir);
    }



    // ---------- 测试辅助 ----------

    fn offer_from(release: &Release, target: Target) -> Result<Offer, String> {
        let latest = Version::parse(&release.tag).ok_or("bad tag")?;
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
        let sums = release
            .assets
            .iter()
            .find(|a| a.name == SHA256SUMS)
            .ok_or_else(|| format!("缺少 {SHA256SUMS}"))?;
        Ok(Offer {
            version: latest.to_string(),
            tag: release.tag.clone(),
            asset,
            sums_url: sums.url.clone(),
            notes: release.notes.clone(),
            page_url: release.page_url.clone(),
        })
    }

    fn release_json(port: u16, tag: &str) -> String {
        format!(
            r#"{{"tag_name":"{tag}","name":"Fullfold {tag}","body":"测试版本说明","html_url":"https://example.invalid/releases/{tag}","assets":[{{"name":"Fullfold-{tag}-windows-x64.zip","browser_download_url":"http://127.0.0.1:{port}/download/Fullfold-{tag}-windows-x64.zip","size":43}},{{"name":"SHA256SUMS.txt","browser_download_url":"http://127.0.0.1:{port}/SHA256SUMS.txt","size":80}}]}}"#
        )
    }

    fn hex_sha256(bytes: &[u8]) -> String {
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        format!("{:x}", hasher.finalize())
    }

    /// 极简 HTTP/1.1 mock 服务器（仅测试用，零额外依赖）。
    struct MockServer {
        port: u16,
        stop: Arc<AtomicBool>,
        handle: Option<std::thread::JoinHandle<()>>,
    }

    impl MockServer {
        fn start<F>(build: F) -> MockServer
        where
            F: FnOnce(u16) -> Vec<(String, Route)>,
        {
            let listener = TcpListener::bind("127.0.0.1:0").expect("mock 服务器绑定端口失败");
            let port = listener.local_addr().unwrap().port();
            let routes = build(port);
            listener.set_nonblocking(true).unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            let stop_thread = stop.clone();
            let handle = std::thread::spawn(move || {
                while !stop_thread.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            // macOS/BSD 上 accept() 出来的连接会继承 listener 的 O_NONBLOCK，
                            // 不切回阻塞态会导致 read_line 立刻 WouldBlock 断连。
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                            let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
                            serve(&mut stream, &routes);
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => break,
                    }
                }
            });
            MockServer {
                port,
                stop,
                handle: Some(handle),
            }
        }
    }

    impl Drop for MockServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(h) = self.handle.take() {
                let _ = h.join();
            }
        }
    }

    #[derive(Default)]
    struct Route {
        body: Vec<u8>,
        status: u16,
        location: Option<String>,
        declared: Option<u64>,
    }

    fn ok_body(body: impl Into<Vec<u8>>) -> Route {
        Route {
            body: body.into(),
            status: 200,
            ..Route::default()
        }
    }

    fn redirect(location: &str) -> Route {
        Route {
            body: Vec::new(),
            status: 302,
            location: Some(location.to_string()),
            ..Route::default()
        }
    }

    fn serve(stream: &mut std::net::TcpStream, routes: &[(String, Route)]) {
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut request = String::new();
        if reader.read_line(&mut request).is_err() {
            return;
        }
        // 读完请求头。
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) if line == "\r\n" || line == "\n" => break,
                Ok(_) => {}
                Err(_) => break,
            }
        }
        let path = request
            .split_whitespace()
            .nth(1)
            .unwrap_or("/")
            .to_string();
        let route = routes.iter().find(|(p, _)| *p == path).map(|(_, r)| r);
        let (status, body, location, declared) = match route {
            Some(route) => (
                route.status,
                route.body.as_slice(),
                route.location.as_deref(),
                route.declared,
            ),
            None => (404, b"not found".as_slice(), None, None),
        };
        let status_text = match status {
            200 => "200 OK",
            302 => "302 Found",
            _ => "404 Not Found",
        };
        let mut head = format!(
            "HTTP/1.1 {status_text}\r\nContent-Length: {}\r\nContent-Type: application/octet-stream\r\nConnection: close\r\n",
            declared.unwrap_or(body.len() as u64)
        );
        if let Some(loc) = location {
            head.push_str(&format!("Location: {loc}\r\n"));
        }
        head.push_str("\r\n");
        let _ = stream.write_all(head.as_bytes());
        let _ = stream.write_all(body);
        let _ = stream.flush();
    }
}
