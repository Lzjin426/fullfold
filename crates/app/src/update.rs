//! 软件更新（检查 + 应用内下载 + SHA-256 校验 + 静默安装）。
//!
//! 流程：
//! 1. 默认优先请求自有域名边缘中转 `https://api.fullfold.xyz/v1/latest.json`
//!    （附带轻量版本/系统/架构请求头，不含任何用户隐私或 install_id），失败、超时、
//!    非 2xx 或返回非法 JSON 时自动静默回退 GitHub Releases API；`FULLFOLD_UPDATE_API`
//!    / `FULLFOLD_UPDATE_RELAY` 与 `FULLFOLD_UPDATE_FALLBACK` 可覆盖地址便于本地 mock 实测；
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

/// 默认更新检查地址：自有域名边缘中转（优先，规避 GitHub API 限流与大陆直连不稳定）。
pub const RELAY_API: &str = "https://api.fullfold.xyz/v1/latest.json";
/// 直连 GitHub Releases API（中转失败后的自动静默回退地址）。
pub const DEFAULT_API: &str = "https://api.github.com/repos/Lzjin426/fullfold/releases/latest";
/// 覆盖中转地址的环境变量（本地 mock 服务器、内网镜像；兼容旧名 `FULLFOLD_UPDATE_API`）。
pub const API_ENV: &str = "FULLFOLD_UPDATE_API";
/// 中转地址的专用覆盖环境变量（与 `API_ENV` 二选一，`API_ENV` 优先）。
pub const RELAY_API_ENV: &str = "FULLFOLD_UPDATE_RELAY";
/// 覆盖回退地址的环境变量（mock 测试回退链路用；默认直连 GitHub）。
pub const FALLBACK_API_ENV: &str = "FULLFOLD_UPDATE_FALLBACK";
/// 自动检查的最小间隔：10 分钟防抖。
///
/// 用户每次重开应用都会走到自动检查，正常的打开节奏不会被拦住；这 10 分钟只用来
/// 挡住短时间反复开关，避免打满 GitHub 匿名 API 每小时 60 次的限额。
pub const CHECK_INTERVAL_SECS: u64 = 10 * 60;
/// 校验和文件名。
pub const SHA256SUMS: &str = "SHA256SUMS.txt";
const USER_AGENT: &str = "fullfold-updater";
/// 安装包硬上限（512 MiB）：超过即拒收并删除已写入的分片。
pub const MAX_DOWNLOAD_BYTES: u64 = 512 * 1024 * 1024;
/// 手动跟随重定向的最大跳数。
const MAX_REDIRECTS: usize = 5;

mod release;
pub use release::*;
mod download;
pub use download::*;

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
            None => crate::i18n::t("未知大小").to_string(),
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
    /// 下载完成，正在核对文件完整性（期间仍可取消，尚未安装）。
    Verifying { offer: Offer },
    /// 已下载并通过校验，等用户确认后重启更新（绝不自动强退）。
    Staged {
        version: String,
        path: PathBuf,
    },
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
    /// 取消正在进行的下载（保留断点，之后可续传）。
    CancelDownload,
    /// 用户确认后立即重启并完成更新。
    RestartNow,
    /// 打开「设置 → 关于与更新」。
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
            text: crate::i18n::tf("发现新版本 v{}", &[("0", format!("{}", offer.version))]),
            progress: None,
            trailing: Some(crate::i18n::t("更新").to_string()),
            action: PillAction::Download,
        }),
        State::Downloading {
            offer,
            received,
            total,
        } => Some(PillModel {
            text: crate::i18n::tf("正在下载 v{}（可随时取消）", &[("0", format!("{}", offer.version))]),
            progress: Some(download_progress(*received, *total).unwrap_or(0.0)),
            trailing: Some(crate::i18n::t("取消").to_string()),
            action: PillAction::CancelDownload,
        }),
        State::Verifying { offer } => Some(PillModel {
            text: crate::i18n::tf("正在核对 v{} 的更新包…", &[("0", format!("{}", offer.version))]),
            // 校验阶段已下载完毕：细线整条点亮。
            progress: Some(1.0),
            trailing: None,
            action: PillAction::OpenSettings,
        }),
        State::Installing { version, .. } => Some(PillModel {
            text: crate::i18n::tf("正在安装 v{version}…", &[("version", format!("{}", version))]),
            progress: None,
            trailing: None,
            action: PillAction::OpenSettings,
        }),
        State::Restarting { .. } => Some(PillModel {
            text: crate::i18n::t("正在重启完成更新…").to_string(),
            progress: None,
            trailing: None,
            action: PillAction::OpenSettings,
        }),
        State::Staged { version, .. } => Some(PillModel {
            text: crate::i18n::tf("v{version} 已就绪，重启即可更新", &[("version", format!("{}", version))]),
            progress: None,
            trailing: Some(crate::i18n::t("立即重启").to_string()),
            action: PillAction::RestartNow,
        }),
        State::Ready { version, path } => Some(PillModel {
            text: crate::i18n::tf("v{version} 已下载", &[("version", format!("{}", version))]),
            progress: None,
            trailing: Some(crate::i18n::t("打开安装包").to_string()),
            action: PillAction::Reveal(path.clone()),
        }),
        State::InstallFailed { version, path, .. } => Some(PillModel {
            text: crate::i18n::tf("v{version} 更新未完成", &[("version", format!("{}", version))]),
            progress: None,
            trailing: Some(crate::i18n::t("打开安装包").to_string()),
            action: PillAction::Reveal(path.clone()),
        }),
        State::Failed(_) => Some(PillModel {
            text: crate::i18n::t("更新失败").to_string(),
            progress: None,
            trailing: Some(crate::i18n::t("查看详情").to_string()),
            action: PillAction::OpenSettings,
        }),
        State::Idle | State::Checking | State::Current => None,
    }
}

// ---------- 环境 ----------

/// 检查地址（主用的中转接口）：环境变量覆盖优先，默认自有域名中转。
pub fn api_url() -> String {
    api_urls().0
}

/// 更新检查的两个地址：`(优先中转地址, 失败回退地址)`。
///
/// 默认中转 `api.fullfold.xyz/v1/latest.json`，失败自动静默回退 GitHub Releases API；
/// 两个地址都可被环境变量覆盖，便于本地 mock 服务器与离线单测。
pub fn api_urls() -> (String, String) {
    let env_url = |name: &str| {
        std::env::var(name)
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };
    let primary = env_url(API_ENV)
        .or_else(|| env_url(RELAY_API_ENV))
        .unwrap_or_else(|| RELAY_API.to_string());
    let fallback = env_url(FALLBACK_API_ENV).unwrap_or_else(|| DEFAULT_API.to_string());
    (primary, fallback)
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
        return Err(crate::i18n::tf("更新地址缺少协议：{url}", &[("url", format!("{}", url))]));
    };
    match scheme.to_ascii_lowercase().as_str() {
        "https" => Ok(()),
        "http" => {
            if is_loopback_host(url_host(rest)) {
                Ok(())
            } else {
                Err(crate::i18n::tf("更新地址必须使用 HTTPS（仅本地回环调试允许 HTTP）：{url}", &[("url", format!("{}", url))]))
            }
        }
        other => Err(crate::i18n::tf("不支持的更新地址协议：{other}", &[("other", format!("{}", other))])),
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
        return Err(crate::i18n::tf("安装包文件名非法：{name}", &[("name", format!("{:?}", name))]));
    }
    if name.chars().any(|c| c.is_control()) {
        return Err(crate::i18n::tf("安装包文件名包含控制字符：{name}", &[("name", format!("{:?}", name))]));
    }
    if name.contains(['/', '\\', ':']) || name.contains("..") {
        return Err(crate::i18n::tf("安装包文件名包含路径片段：{name}", &[("name", format!("{:?}", name))]));
    }
    if name
        .chars()
        .any(|c| matches!(c, '<' | '>' | '"' | '|' | '?' | '*'))
    {
        return Err(crate::i18n::tf("安装包文件名包含 Windows 非法字符：{name}", &[("name", format!("{:?}", name))]));
    }
    if name.ends_with(' ') || name.ends_with('.') {
        return Err(crate::i18n::tf("安装包文件名以空格或点结尾：{name}", &[("name", format!("{:?}", name))]));
    }
    let mut comps = Path::new(name).components();
    match (comps.next(), comps.next()) {
        (Some(std::path::Component::Normal(_)), None) => Ok(()),
        _ => Err(crate::i18n::tf("安装包文件名不是单一文件名：{name}", &[("name", format!("{:?}", name))])),
    }
}

// ---------- HTTP ----------

/// 元数据请求：统一走代理感知 Agent；重定向仍由本模块手动跟随并逐跳校验。
#[cfg(not(target_family = "wasm"))]
fn api_agent() -> ureq::Agent {
    fullfold_core::net::agent_with_redirects(0)
}

/// 安装包下载：同样走统一代理（连接 15s / 单次读取 30s），不自动跟随重定向。
#[cfg(not(target_family = "wasm"))]
fn download_agent() -> ureq::Agent {
    fullfold_core::net::agent_with_redirects(0)
}

/// 手动跟随重定向：每一跳都先做协议校验，杜绝 HTTPS → HTTP 降级（不以事后检查代替）。
/// 打开安装包所在文件夹（Windows 资源管理器 / macOS Finder）。
#[cfg(not(target_family = "wasm"))]
pub fn reveal_installer(path: &Path) {
    let _ = crate::platform::shell::reveal_in_file_manager(path);
}

/// 网页演示不连更新服务器。
#[cfg(target_family = "wasm")]
pub fn check(_api: &str, _current: &str, _target: Target) -> Result<Option<Offer>, String> {
    Err(crate::i18n::t("网页演示版不检查更新").to_string())
}

/// 网页演示没有安装包下载。
#[cfg(target_family = "wasm")]
pub fn download_dir() -> PathBuf {
    PathBuf::from("web-demo-downloads")
}

/// 网页演示没有本地安装包可定位。
#[cfg(target_family = "wasm")]
pub fn reveal_installer(_path: &Path) {}

#[cfg(test)]
#[path = "../tests/unit/update_relay_tests.rs"]
mod relay_tests;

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

    #[test]
    fn resume_plan_keeps_partial_downloads_and_skips_complete_ones() {
        assert_eq!(resume_plan(0, Some(100)), ResumePlan::Fresh);
        assert_eq!(resume_plan(0, None), ResumePlan::Fresh);
        assert_eq!(resume_plan(40, Some(100)), ResumePlan::Resume(40));
        assert_eq!(resume_plan(100, Some(100)), ResumePlan::Complete);
        // 分片比声明还大：旧残留，重下。
        assert_eq!(resume_plan(120, Some(100)), ResumePlan::Fresh);
        // 总大小未知时只能信分片，从它的末尾续传。
        assert_eq!(resume_plan(70, None), ResumePlan::Resume(70));
    }

    #[test]
    fn network_errors_are_translated_to_plain_chinese() {
        let dns = friendly_network_error("Dns Failed: failed to lookup address");
        assert!(dns.contains("网络"), "{dns}");
        let timeout = friendly_network_error("Network Error: timed out reading response");
        assert!(timeout.contains("超时"), "{timeout}");
        let tls = friendly_network_error("tls handshake certificate error");
        assert!(tls.contains("安全连接"), "{tls}");
        let generic = friendly_network_error("io: unexpected eof");
        assert!(!generic.to_ascii_lowercase().contains("eof"), "{generic}");
        assert!(generic.contains("稍后重试"), "{generic}");
    }

    #[test]
    fn verified_update_is_staged_not_auto_restarted() {
        // 下载校验通过后只进入「已就绪」：提示用户自行决定何时重启，绝不自动强退。
        let state = State::Staged {
            version: "0.4.0".into(),
            path: PathBuf::from("/tmp/Fullfold.dmg"),
        };
        let model = pill_model(&state).expect("已就绪必须展示胶囊");
        assert_eq!(model.action, PillAction::RestartNow);
        assert!(model.text.contains("重启即可更新"), "{}", model.text);
        assert!(!state.is_busy(), "已就绪不属于忙碌态");
        assert_eq!(model.progress, None);
        // 下载中必须提供取消入口，文案不再带裸百分比。
        let offer = Offer {
            version: "0.4.0".into(),
            tag: "v0.4.0".into(),
            asset: Asset {
                name: "Fullfold.dmg".into(),
                url: "https://example.com/Fullfold.dmg".into(),
                size: Some(1024),
            },
            sums_url: "https://example.com/SHA256SUMS.txt".into(),
            notes: None,
            page_url: None,
        };
        let downloading = State::Downloading {
            offer,
            received: 512,
            total: Some(1024),
        };
        let model = pill_model(&downloading).unwrap();
        assert_eq!(model.action, PillAction::CancelDownload);
        assert_eq!(model.trailing.as_deref(), Some("取消"));
        assert!((model.progress.unwrap() - 0.5).abs() < 0.01);
    }


}
