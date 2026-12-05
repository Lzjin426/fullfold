//! 软件更新（方案 1：检查 + 应用内下载 + SHA-256 校验 + 引导安装）。
//!
//! 流程：
//! 1. 通过 GitHub Releases API（`FULLFOLD_UPDATE_API` 可覆盖，便于本地 mock 服务器实测）
//!    读取最新 release 的版本号、平台安装包与 `SHA256SUMS.txt`；
//! 2. 语义化版本比较，只有严格更新才提示；
//! 3. 用户点击「下载更新」后把安装包下载到临时缓存目录，按 `SHA256SUMS.txt` 核对 SHA-256；
//!    校验失败会删除损坏文件并报告原因，校验通过后由 UI 引导打开安装包所在文件夹。
//!
//! 自动检查由调用方负责节流（[`auto_check_due`]，12 小时）与静默降级；性能基准
//! （`FULLFOLD_PERF`）模式下调用方不应发起联网检查。

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

/// 默认更新检查地址（GitHub Releases API）。
pub const DEFAULT_API: &str = "https://api.github.com/repos/Lzjin426/fullfold/releases/latest";
/// 覆盖检查地址的环境变量（本地 mock 服务器、内网镜像）。
pub const API_ENV: &str = "FULLFOLD_UPDATE_API";
/// 自动检查的最小间隔：12 小时。
pub const CHECK_INTERVAL_SECS: u64 = 12 * 60 * 60;
/// 校验和文件名。
pub const SHA256SUMS: &str = "SHA256SUMS.txt";
const USER_AGENT: &str = "fullfold-updater";
const HTTP_TIMEOUT_SECS: u64 = 25;

// ---------- 版本号 ----------

/// 语义化版本号（缺失段按 0 补齐；`-beta` 等预发布版本低于同号正式版）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Version {
    pub nums: [u64; 3],
    pub prerelease: bool,
}

impl Version {
    /// 解析 `v0.2.0` / `0.2` / `1.10.3-beta.1+build` 等常见写法。
    pub fn parse(raw: &str) -> Option<Self> {
        let s = raw.trim();
        let s = s.strip_prefix(['v', 'V']).unwrap_or(s);
        // 丢弃 build metadata，只保留 core + pre-release。
        let s = s.split('+').next().unwrap_or(s);
        let (core, prerelease) = match s.split_once('-') {
            Some((core, _)) => (core, true),
            None => (s, false),
        };
        let mut nums = [0u64; 3];
        let mut seen = false;
        for (i, part) in core.split('.').take(3).enumerate() {
            let digits: String = part.chars().take_while(|c| c.is_ascii_digit()).collect();
            if digits.is_empty() {
                return None;
            }
            nums[i] = digits.parse().ok()?;
            seen = true;
        }
        if !seen {
            return None;
        }
        Some(Version { nums, prerelease })
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.nums.cmp(&other.nums).then_with(|| {
            // false（正式版）高于 true（预发布版）。
            (!self.prerelease).cmp(&(!other.prerelease))
        })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.nums[0], self.nums[1], self.nums[2])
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
                n.ends_with(".zip") && n.contains("windows") && (n.contains("x64") || n.contains("x86_64"))
            }
            Target::LinuxX86_64 => {
                (n.ends_with(".tar.gz") || n.ends_with(".tgz"))
                    && n.contains("linux")
                    && (n.contains("x86_64") || n.contains("x64"))
            }
        }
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

/// 更新检查 / 下载的界面状态。
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// 尚未检查，或自动检查静默失败。
    Idle,
    Checking,
    /// 已是最新版本。
    Current,
    /// 发现新版本，等待用户下载。
    Available(Offer),
    Downloading(Offer),
    /// 已下载并通过 SHA-256 校验。
    Ready { version: String, path: PathBuf },
    Failed(String),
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

/// 自动检查是否到期（12 小时节流）。
pub fn auto_check_due(last_checked_at: Option<u64>) -> bool {
    match last_checked_at {
        None => true,
        Some(at) => now_secs().saturating_sub(at) >= CHECK_INTERVAL_SECS,
    }
}

/// 下载缓存目录（系统临时目录下的 `fullfold-updates`，不写入用户设置目录）。
pub fn download_dir() -> PathBuf {
    std::env::temp_dir().join("fullfold-updates")
}

// ---------- HTTP ----------

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(HTTP_TIMEOUT_SECS))
        .build()
}

fn http_get_text(url: &str) -> Result<String, String> {
    let resp = agent()
        .get(url)
        .set("User-Agent", USER_AGENT)
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("无法连接更新服务器：{e}"))?;
    resp.into_string()
        .map_err(|e| format!("读取更新信息失败：{e}"))
}

/// 检查最新版本；无更新返回 `Ok(None)`，网络/解析问题返回 `Err`（调用方决定是否静默）。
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
    let asset = release
        .assets
        .iter()
        .find(|a| target.matches(&a.name))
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
        .ok_or_else(|| format!("新版本 {} 缺少 {SHA256SUMS}", display_version(&release.tag)))?;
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
pub fn find_sha256(sums: &str, name: &str) -> Option<String> {
    for line in sums.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut it = line.split_whitespace();
        let hash = it.next()?;
        let file = it.next()?.trim_start_matches('*');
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

fn safe_file_name(name: &str) -> String {
    name.rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty() && *s != "." && *s != "..")
        .unwrap_or("fullfold-update")
        .to_string()
}

/// 下载安装包并按 `SHA256SUMS.txt` 校验；校验失败删除文件并返回原因。
pub fn download(offer: &Offer, dir: &Path) -> Result<PathBuf, String> {
    let _ = fs::create_dir_all(dir);
    let dest = dir.join(safe_file_name(&offer.asset.name));
    let tmp = dir.join(format!("{}.part", safe_file_name(&offer.asset.name)));
    let result = download_inner(offer, &tmp, &dest);
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
        let _ = fs::remove_file(&dest);
    }
    result.map(|_| dest)
}

fn download_inner(offer: &Offer, tmp: &Path, dest: &Path) -> Result<(), String> {
    let resp = agent()
        .get(&offer.asset.url)
        .set("User-Agent", USER_AGENT)
        .call()
        .map_err(|e| format!("下载安装包失败：{e}"))?;
    {
        let mut file = fs::File::create(tmp).map_err(|e| format!("创建下载文件失败：{e}"))?;
        let mut reader = resp.into_reader();
        std::io::copy(&mut reader, &mut file).map_err(|e| format!("写入下载文件失败：{e}"))?;
        file.flush().map_err(|e| format!("写入下载文件失败：{e}"))?;
        file.sync_all().map_err(|e| format!("写入下载文件失败：{e}"))?;
    }
    let sums = http_get_text(&offer.sums_url)?;
    let expected = find_sha256(&sums, &offer.asset.name).ok_or_else(|| {
        format!(
            "{SHA256SUMS} 中缺少 {} 的校验和，已拒绝安装",
            offer.asset.name
        )
    })?;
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
pub fn reveal_installer(path: &Path) {
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("explorer")
            .arg(format!("/select,{}", path.display()))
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
        assert!(Version::parse("0.2.0").unwrap() > Version::parse("0.2.0-beta.1").unwrap());
        assert_eq!(Version::parse("0.1.0+build7").unwrap(), Version::parse("0.1.0").unwrap());
        assert_eq!(Version::parse("v1.2.3").unwrap().to_string(), "1.2.3");
        assert!(Version::parse("main").is_none());
        assert!(Version::parse("v").is_none());
    }

    #[test]
    fn platform_assets_match_release_names() {
        let names = [
            "Fullfold-v0.2.0-macos-arm64.dmg",
            "Fullfold-v0.2.0-macos-x86_64.dmg",
            "Fullfold-v0.2.0-windows-x64.zip",
            "Fullfold-v0.2.0-linux-x86_64.tar.gz",
        ];
        assert!(Target::MacosArm64.matches(names[0]));
        assert!(!Target::MacosX86_64.matches(names[0]));
        assert!(Target::MacosX86_64.matches(names[1]));
        assert!(Target::WindowsX64.matches(names[2]));
        assert!(!Target::WindowsX64.matches("fullfold-extension-chromium-v0.2.0.zip"));
        assert!(Target::LinuxX86_64.matches(names[3]));
        assert!(!Target::LinuxX86_64.matches(names[2]));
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
        let sums = format!("{h}  dist/Fullfold-v1.0.0-windows-x64.zip\n");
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
    }

    #[test]
    fn auto_check_is_throttled_for_twelve_hours() {
        assert!(auto_check_due(None));
        assert!(!auto_check_due(Some(now_secs())));
        assert!(!auto_check_due(Some(now_secs() - CHECK_INTERVAL_SECS + 60)));
        assert!(auto_check_due(Some(now_secs() - CHECK_INTERVAL_SECS)));
        // 时钟回拨（未来时间戳）不应触发联网。
        assert!(!auto_check_due(Some(now_secs() + 10_000)));
    }

    #[test]
    fn check_download_and_verify_end_to_end() {
        let payload = b"fullfold fake installer payload for sha256 e2e test".to_vec();
        let hash = hex_sha256(&payload);
        let server = MockServer::start(|port| {
            vec![
                (format!("/latest"), release_json(port, "v9.9.9").into_bytes()),
                (
                    "/SHA256SUMS.txt".to_string(),
                    format!("{hash}  Fullfold-v9.9.9-windows-x64.zip\n").into_bytes(),
                ),
                (
                    "/download/Fullfold-v9.9.9-windows-x64.zip".to_string(),
                    payload.clone(),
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
    fn tampered_package_is_rejected_and_deleted() {
        let payload = b"fullfold fake installer payload".to_vec();
        let wrong = "0".repeat(64);
        let server = MockServer::start(|port| {
            vec![
                (format!("/latest"), release_json(port, "v9.9.9").into_bytes()),
                (
                    "/SHA256SUMS.txt".to_string(),
                    format!("{wrong}  Fullfold-v9.9.9-windows-x64.zip\n").into_bytes(),
                ),
                (
                    "/download/Fullfold-v9.9.9-windows-x64.zip".to_string(),
                    payload.clone(),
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
                (format!("/latest"), release_json(port, "v9.9.9").into_bytes()),
                (
                    "/SHA256SUMS.txt".to_string(),
                    b"# empty sums\n".to_vec(),
                ),
                (
                    "/download/Fullfold-v9.9.9-windows-x64.zip".to_string(),
                    payload.clone(),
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

    // ---------- 测试辅助 ----------

    fn offer_from(release: &Release, target: Target) -> Result<Offer, String> {
        let latest = Version::parse(&release.tag).ok_or("bad tag")?;
        let asset = release
            .assets
            .iter()
            .find(|a| target.matches(&a.name))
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
            F: FnOnce(u16) -> Vec<(String, Vec<u8>)>,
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
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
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

    fn serve(stream: &mut std::net::TcpStream, routes: &[(String, Vec<u8>)]) {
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
        let body = routes
            .iter()
            .find(|(p, _)| *p == path)
            .map(|(_, b)| b.as_slice())
            .unwrap_or(b"not found");
        let status = if routes.iter().any(|(p, _)| *p == path) {
            "200 OK"
        } else {
            "404 Not Found"
        };
        let head = format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nContent-Type: application/octet-stream\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = stream.write_all(head.as_bytes());
        let _ = stream.write_all(body);
        let _ = stream.flush();
    }
}
