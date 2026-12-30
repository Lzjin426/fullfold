//! 浏览器插件上报的按浏览器记录与跨进程持久化。
//!
//! 插件在每个已鉴权请求里带 `X-Fullfold-Extension: <manifest 版本>`，并在新版本里
//! 附带 `X-Fullfold-Browser: <浏览器标识>`；没有标识的旧插件按 User-Agent 归类。
//! 桥按浏览器分别记录最近一次版本与连接时间，app 据此在设置页列出每个浏览器的
//! 插件版本，并在启动时提醒「任一浏览器插件落后」。
//!
//! 持久化文件由 app 指定在配置目录（正式版 `fullfold`，开发版 `fullfold-dev`，
//! 与用户图库无关）：只写浏览器标识、版本号与 Unix 时间戳，不含页面、token、
//! 路径等任何个人数据；文件损坏或不可写时静默降级为内存记录。

use std::collections::BTreeMap;
#[cfg(not(target_family = "wasm"))]
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;
#[cfg(not(target_family = "wasm"))]
use std::time::{SystemTime, UNIX_EPOCH};
#[cfg(target_family = "wasm")]
use web_time::{SystemTime, UNIX_EPOCH};

#[cfg(not(target_family = "wasm"))]
use serde::{Deserialize, Serialize};

/// 上报文件名；app 与桥共用同一位置。
pub const REPORTS_FILE_NAME: &str = "extension_reports.json";
/// 浏览器标识最大长度。
const MAX_BROWSER_LEN: usize = 24;
/// 版本串最大长度（与请求头校验一致）。
const MAX_VERSION_LEN: usize = 32;
/// 同一浏览器在版本不变时，刷新 `seen_at` 的最小落盘间隔。
const PERSIST_INTERVAL: Duration = Duration::from_secs(60);
/// 持久化 schema 版本。
const SCHEMA_VERSION: u32 = 1;

/// 单个浏览器的插件上报记录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionBrowserReport {
    /// 浏览器标识，如 `chrome` / `edge` / `firefox` / `safari` / `ego`。
    pub browser: String,
    /// 最近一次上报的插件清单版本；旧插件不带版本头时为 `None`。
    pub version: Option<String>,
    /// 最近一次连接时间。
    pub seen_at: SystemTime,
}

/// 按浏览器去重的插件上报快照。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExtensionInfo {
    /// 浏览器标识 → 最近一次记录；顺序稳定（按标识排序）。
    pub browsers: BTreeMap<String, ExtensionBrowserReport>,
}

impl ExtensionInfo {
    /// 记录一次上报；返回版本信息是否发生变化（新浏览器或版本号变化）。
    ///
    /// 版本头缺失时保留上一次已知版本，只刷新连接时间：老插件（不带版本头）
    /// 不会把新插件上报过的版本抹掉。
    pub(crate) fn record(
        &mut self,
        browser: &str,
        version: Option<&str>,
        now: SystemTime,
    ) -> bool {
        if let Some(entry) = self.browsers.get_mut(browser) {
            let changed = match version {
                Some(version) => {
                    let changed = entry.version.as_deref() != Some(version);
                    entry.version = Some(version.to_string());
                    changed
                }
                None => false,
            };
            entry.seen_at = now;
            changed
        } else {
            self.browsers.insert(
                browser.to_string(),
                ExtensionBrowserReport {
                    browser: browser.to_string(),
                    version: version.map(str::to_string),
                    seen_at: now,
                },
            );
            true
        }
    }
}

/// 桥内部的记录仓库：内存快照 + 节流落盘。
#[cfg(not(target_family = "wasm"))]
pub(crate) struct ExtensionRegistry {
    path: Option<PathBuf>,
    info: ExtensionInfo,
    last_persist: BTreeMap<String, SystemTime>,
}

#[cfg(not(target_family = "wasm"))]
impl ExtensionRegistry {
    /// 从持久化文件加载；缺失或损坏时从空记录开始。
    pub(crate) fn load(path: Option<PathBuf>) -> Self {
        let info = path
            .as_deref()
            .map(load_extension_reports)
            .unwrap_or_default()
            .into_iter()
            .fold(ExtensionInfo::default(), |mut info, report| {
                info.browsers.insert(report.browser.clone(), report);
                info
            });
        Self {
            path,
            info,
            last_persist: BTreeMap::new(),
        }
    }

    /// 当前记录快照。
    pub(crate) fn info(&self) -> ExtensionInfo {
        self.info.clone()
    }

    /// 记录一次上报，并在信息变化或距上次落盘超过 [`PERSIST_INTERVAL`] 时写盘。
    pub(crate) fn record(&mut self, browser: &str, version: Option<&str>, now: SystemTime) {
        let changed = self.info.record(browser, version, now);
        let due = self
            .last_persist
            .get(browser)
            .map(|last| now.duration_since(*last).unwrap_or_default() >= PERSIST_INTERVAL)
            .unwrap_or(true);
        if changed || due {
            self.last_persist.insert(browser.to_string(), now);
            // 上报路径保持静默降级：写盘失败不影响扩展继续使用，内存记录仍可展示。
            let _ = self.persist();
        }
    }

    /// 移除单个浏览器的历史记录（不涉及 token/授权）；落盘失败时回滚并返回错误。
    pub(crate) fn remove(&mut self, browser: &str) -> Result<bool, String> {
        let Some(key) = normalize_browser_id(browser) else {
            return Ok(false);
        };
        let previous_last = self.last_persist.remove(&key);
        let Some(removed) = self.info.browsers.remove(&key) else {
            return Ok(false);
        };
        if let Err(error) = self.persist() {
            self.info.browsers.insert(key.clone(), removed);
            if let Some(last) = previous_last {
                self.last_persist.insert(key, last);
            }
            return Err(error);
        }
        Ok(true)
    }

    /// 清空全部浏览器记录与节流状态，并立即写盘；落盘失败时内存保持原样。
    pub(crate) fn clear(&mut self) -> Result<(), String> {
        let previous_info = std::mem::take(&mut self.info);
        let previous_last = std::mem::take(&mut self.last_persist);
        if let Err(error) = self.persist() {
            self.info = previous_info;
            self.last_persist = previous_last;
            return Err(error);
        }
        Ok(())
    }

    fn persist(&self) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let fail = |error: std::io::Error| format!("写入浏览器插件记录失败：{error}");
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(fail)?;
        }
        let bytes = serde_json::to_vec_pretty(&to_file(&self.info))
            .map_err(|error| format!("序列化浏览器插件记录失败：{error}"))?;
        let temp = path.with_extension("json.tmp");
        let result = (|| -> std::io::Result<()> {
            fs::write(&temp, &bytes)?;
            fs::rename(&temp, path)
        })();
        if let Err(error) = result {
            let _ = fs::remove_file(&temp);
            return Err(fail(error));
        }
        Ok(())
    }
}

#[cfg(not(target_family = "wasm"))]
#[derive(Serialize, Deserialize)]
struct ReportFile {
    #[serde(default = "schema_version")]
    schema_version: u32,
    #[serde(default)]
    browsers: BTreeMap<String, StoredReport>,
}

#[cfg(not(target_family = "wasm"))]
fn schema_version() -> u32 {
    SCHEMA_VERSION
}

#[cfg(not(target_family = "wasm"))]
#[derive(Serialize, Deserialize)]
struct StoredReport {
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    seen_at: u64,
}

#[cfg(not(target_family = "wasm"))]
fn to_file(info: &ExtensionInfo) -> ReportFile {
    ReportFile {
        schema_version: SCHEMA_VERSION,
        browsers: info
            .browsers
            .iter()
            .map(|(browser, report)| {
                (
                    browser.clone(),
                    StoredReport {
                        version: report.version.clone(),
                        seen_at: report
                            .seen_at
                            .duration_since(UNIX_EPOCH)
                            .map(|d| d.as_secs())
                            .unwrap_or(0),
                    },
                )
            })
            .collect(),
    }
}

/// 配置目录下的上报文件路径。
pub fn reports_path(config_dir: impl AsRef<Path>) -> PathBuf {
    config_dir.as_ref().join(REPORTS_FILE_NAME)
}

/// 只读加载上报文件；缺失、损坏或条目非法时跳过，绝不报错阻塞启动。
#[cfg(not(target_family = "wasm"))]
pub fn load_extension_reports(path: &Path) -> Vec<ExtensionBrowserReport> {
    let Ok(bytes) = fs::read(path) else {
        return Vec::new();
    };
    let Ok(file) = serde_json::from_slice::<ReportFile>(&bytes) else {
        return Vec::new();
    };
    file.browsers
        .into_iter()
        .filter_map(|(raw_browser, stored)| {
            let browser = normalize_browser_id(&raw_browser)?;
            let version = stored.version.and_then(|v| sanitize_version(&v));
            Some(ExtensionBrowserReport {
                browser,
                version,
                // 损坏/伪造的超大时间戳按纪元起点处理，绝不因本地文件异常 panic。
                seen_at: UNIX_EPOCH
                    .checked_add(Duration::from_secs(stored.seen_at))
                    .unwrap_or(UNIX_EPOCH),
            })
        })
        .collect()
}

/// 网页演示没有本地配置文件：始终返回空列表。
#[cfg(target_family = "wasm")]
pub fn load_extension_reports(_path: &Path) -> Vec<ExtensionBrowserReport> {
    Vec::new()
}

/// 仅从持久化文件移除单个浏览器记录（桥未启动时的兜底，不涉及 token/授权）。
#[cfg(not(target_family = "wasm"))]
pub fn remove_extension_report(path: &Path, browser: &str) -> Result<bool, String> {
    let mut registry = ExtensionRegistry::load(Some(path.to_path_buf()));
    registry.remove(browser)
}

/// 网页演示没有本地配置文件；移除记录恒为无事发生。
#[cfg(target_family = "wasm")]
pub fn remove_extension_report(_path: &Path, _browser: &str) -> Result<bool, String> {
    Ok(false)
}

/// 清空全部持久化浏览器记录与节流状态（桥未启动/无库时的兜底，不触及任何 token）。
#[cfg(not(target_family = "wasm"))]
pub fn clear_extension_reports(path: &Path) -> Result<(), String> {
    let mut registry = ExtensionRegistry::load(Some(path.to_path_buf()));
    registry.clear()
}

/// 网页演示没有本地配置文件；清空记录恒为成功。
#[cfg(target_family = "wasm")]
pub fn clear_extension_reports(_path: &Path) -> Result<(), String> {
    Ok(())
}

/// 浏览器标识归一化：保留已知别名并限制字符集/长度，非法值返回 `None`。
pub(crate) fn normalize_browser_id(raw: &str) -> Option<String> {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() || lower.len() > MAX_BROWSER_LEN {
        return None;
    }
    if !lower
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
    {
        return None;
    }
    let normalized = match lower.as_str() {
        "google-chrome" | "chrome" | "chromium" | "chrome_os" => "chrome",
        "msedge" | "edge" | "edg" | "microsoft-edge" => "edge",
        "mozilla-firefox" | "firefox" => "firefox",
        "apple-safari" | "safari" => "safari",
        other => other,
    };
    Some(normalized.to_string())
}

/// 解析三段式插件版本（数字.数字.数字）；其他写法返回 `None`。
///
/// 与桌面端设置页、扩展弹窗共用同一套版本判断口径，避免各端各写一份比较规则。
pub fn parse_extension_version(raw: &str) -> Option<(u64, u64, u64)> {
    let version = raw.trim();
    let mut parts = version.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

/// 已知插件版本是否真正不兼容（低于最低兼容版本）。
///
/// - 带版本且可解析：严格小于最低兼容版本才算不兼容；
/// - 不带版本头：升级前的极老插件，视为不兼容（最低兼容版本缺失时不误报）；
/// - 版本或最低兼容线格式异常：绝不误报。
pub fn extension_version_incompatible(
    known: Option<&str>,
    min_compatible: Option<&str>,
) -> bool {
    let Some(min) = min_compatible.and_then(parse_extension_version) else {
        return false;
    };
    match known {
        Some(version) => match parse_extension_version(version) {
            Some(known) => known < min,
            None => false,
        },
        None => true,
    }
}

/// 版本串清洗：去掉首尾空白并限制长度；空串或超长返回 `None`。
pub(crate) fn sanitize_version(raw: &str) -> Option<String> {
    let version = raw.trim();
    if version.is_empty() || version.len() > MAX_VERSION_LEN {
        return None;
    }
    Some(version.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn at(secs: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(secs)
    }

    #[test]
    fn records_each_browser_separately_and_keeps_latest() {
        let mut info = ExtensionInfo::default();
        assert!(info.record("chrome", Some("0.2.0"), at(100)));
        assert!(info.record("edge", Some("0.2.1"), at(200)));
        info.record("chrome", Some("0.2.0"), at(300));
        assert_eq!(info.browsers.len(), 2);
        assert_eq!(info.browsers["chrome"].seen_at, at(300));
        assert_eq!(
            info.browsers["chrome"].version.as_deref(),
            Some("0.2.0"),
            "同一版本重复上报必须刷新时间"
        );
        assert_eq!(info.browsers["edge"].version.as_deref(), Some("0.2.1"));
    }

    #[test]
    fn missing_version_keeps_previous_version() {
        let mut info = ExtensionInfo::default();
        info.record("chrome", Some("0.2.1"), at(100));
        info.record("chrome", None, at(200));
        assert_eq!(info.browsers["chrome"].version.as_deref(), Some("0.2.1"));
        assert_eq!(info.browsers["chrome"].seen_at, at(200));
        // 新浏览器不带版本头也要记录，供设置页显示「版本未知」。
        info.record("safari", None, at(300));
        assert_eq!(info.browsers["safari"].version, None);
    }

    #[test]
    fn report_file_roundtrips_versions_and_times() {
        let dir = tempfile::tempdir().expect("临时目录");
        let path = reports_path(dir.path());
        {
            let mut registry = ExtensionRegistry::load(Some(path.clone()));
            registry.record("chrome", Some("0.2.0"), at(1_700_000_000));
            registry.record("edge", Some("0.2.1"), at(1_700_000_100));
        }
        let loaded = load_extension_reports(&path);
        assert_eq!(loaded.len(), 2);
        let chrome = loaded.iter().find(|r| r.browser == "chrome").unwrap();
        assert_eq!(chrome.version.as_deref(), Some("0.2.0"));
        assert_eq!(chrome.seen_at, at(1_700_000_000));
        // 重新加载后继续记录另一浏览器不会丢掉已有条目。
        let mut registry = ExtensionRegistry::load(Some(path.clone()));
        registry.record("firefox", Some("0.2.1"), at(1_700_000_200));
        assert_eq!(registry.info().browsers.len(), 3);
    }

    #[test]
    fn corrupt_or_missing_file_loads_empty() {
        let dir = tempfile::tempdir().expect("临时目录");
        let path = reports_path(dir.path());
        assert!(load_extension_reports(&path).is_empty());
        fs::write(&path, b"not json").unwrap();
        assert!(load_extension_reports(&path).is_empty());
        // 非法浏览器标识 / 超长版本被跳过，合法条目保留。
        fs::write(
            &path,
            br#"{"schema_version":1,"browsers":{
                "chrome":{"version":" 0.2.0 ","seen_at":1700000000},
                "../evil":{"version":"0.2.0","seen_at":1700000000},
                "edge":{"version":"this-version-is-way-too-long-to-keep-around","seen_at":1700000000}
            }}"#,
        )
        .unwrap();
        let loaded = load_extension_reports(&path);
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0].browser, "chrome");
        assert_eq!(loaded[0].version.as_deref(), Some("0.2.0"));
        assert_eq!(loaded[1].browser, "edge");
        assert_eq!(loaded[1].version, None, "超长版本清洗为未知而不是写入");
    }

    #[test]
    fn remove_single_browser_keeps_others_and_persists() {
        let dir = tempfile::tempdir().expect("临时目录");
        let path = reports_path(dir.path());
        let mut registry = ExtensionRegistry::load(Some(path.clone()));
        registry.record("chrome", Some("0.2.9"), at(1_700_000_000));
        registry.record("safari", Some("0.2.6"), at(1_700_000_100));
        assert_eq!(registry.last_persist.len(), 2);

        assert!(registry.remove("safari").expect("移除应成功"));
        assert!(registry.info().browsers.contains_key("chrome"));
        assert!(!registry.info().browsers.contains_key("safari"));
        assert!(!registry.last_persist.contains_key("safari"), "被移除浏览器的节流时间必须一并清掉");
        assert!(registry.last_persist.contains_key("chrome"));
        let loaded = load_extension_reports(&path);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].browser, "chrome");
        assert_eq!(loaded[0].version.as_deref(), Some("0.2.9"));
        // 幂等：再次移除已不存在的记录不报错。
        assert!(!registry.remove("safari").expect("重复移除应幂等"));
    }

    #[test]
    fn clear_empties_memory_file_and_throttle_and_is_idempotent() {
        let dir = tempfile::tempdir().expect("临时目录");
        let path = reports_path(dir.path());
        let mut registry = ExtensionRegistry::load(Some(path.clone()));
        registry.record("chrome", Some("0.2.9"), at(1_700_000_000));
        registry.record("safari", Some("0.2.6"), at(1_700_000_100));

        registry.clear().expect("清空应成功");
        assert!(registry.info().browsers.is_empty());
        assert!(registry.last_persist.is_empty());
        assert!(load_extension_reports(&path).is_empty());
        // 已无记录时再次清空仍幂等，且会确保磁盘保持空。
        registry.clear().expect("重复清空应幂等");
        assert!(load_extension_reports(&path).is_empty());
        // 无持久化路径时仅清内存也成功。
        let mut memory_only = ExtensionRegistry::load(None);
        memory_only.record("chrome", Some("0.2.9"), at(1_700_000_000));
        memory_only.clear().expect("内存记录清空应成功");
        assert!(memory_only.info().browsers.is_empty());
    }

    #[test]
    fn file_helper_removes_only_target_browser() {
        let dir = tempfile::tempdir().expect("临时目录");
        let path = reports_path(dir.path());
        {
            let mut registry = ExtensionRegistry::load(Some(path.clone()));
            registry.record("chrome", Some("0.2.9"), at(1_700_000_000));
            registry.record("safari", Some("0.2.6"), at(1_700_000_100));
        }
        assert!(remove_extension_report(&path, "safari").expect("移除应成功"));
        let loaded = load_extension_reports(&path);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].browser, "chrome");
        assert_eq!(loaded[0].version.as_deref(), Some("0.2.9"));
    }

    #[test]
    fn clear_file_helper_empties_persisted_records_only() {
        let dir = tempfile::tempdir().expect("临时目录");
        let path = reports_path(dir.path());
        {
            let mut registry = ExtensionRegistry::load(Some(path.clone()));
            registry.record("chrome", Some("0.2.9"), at(1_700_000_000));
            registry.record("safari", Some("0.2.6"), at(1_700_000_100));
        }
        clear_extension_reports(&path).expect("清空应成功");
        assert!(load_extension_reports(&path).is_empty());
        // 再次清空幂等。
        clear_extension_reports(&path).expect("重复清空应成功");
        assert!(load_extension_reports(&path).is_empty());
    }

    #[test]
    fn write_failure_rolls_back_remove_and_clear() {
        let dir = tempfile::tempdir().expect("临时目录");
        let good_path = reports_path(dir.path());
        let mut registry = ExtensionRegistry::load(Some(good_path));
        registry.record("chrome", Some("0.2.9"), at(1_700_000_000));
        registry.record("safari", Some("0.2.6"), at(1_700_000_100));
        let before = registry.info();
        let before_last = registry.last_persist.clone();

        // 父路径是普通文件，create_dir_all 必然失败。
        let blocker = dir.path().join("blocked");
        fs::write(&blocker, b"x").unwrap();
        registry.path = Some(blocker.join(REPORTS_FILE_NAME));

        let error = registry.remove("safari").expect_err("写盘失败必须报错");
        assert!(error.contains("写入"), "{error}");
        assert_eq!(registry.info(), before, "失败后内存记录必须回滚");
        assert_eq!(registry.last_persist, before_last, "失败后节流时间必须回滚");

        let error = registry.clear().expect_err("写盘失败必须报错");
        assert!(error.contains("写入"), "{error}");
        assert_eq!(registry.info(), before, "清空失败后内存记录必须回滚");
        assert_eq!(registry.last_persist, before_last);
    }

    #[test]
    fn browser_ids_are_normalized_and_sanitized() {
        assert_eq!(normalize_browser_id("Chrome").as_deref(), Some("chrome"));
        assert_eq!(
            normalize_browser_id(" google-chrome ").as_deref(),
            Some("chrome")
        );
        assert_eq!(normalize_browser_id("Edg").as_deref(), Some("edge"));
        assert_eq!(normalize_browser_id("msedge").as_deref(), Some("edge"));
        assert_eq!(normalize_browser_id("Mozilla-Firefox").as_deref(), Some("firefox"));
        assert_eq!(normalize_browser_id("ego").as_deref(), Some("ego"));
        assert_eq!(normalize_browser_id("arc").as_deref(), Some("arc"));
        assert_eq!(normalize_browser_id("../evil"), None);
        assert_eq!(normalize_browser_id("chrome; rm -rf"), None);
        assert_eq!(normalize_browser_id(&"a".repeat(25)), None);
        assert_eq!(normalize_browser_id(""), None);
    }
}
