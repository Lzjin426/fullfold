//! 匿名每日使用统计的本地数据模型与落盘（桌面端专用，wasm 不编译）。
//!
//! 只保存随机 UUID v4、当天日期、白名单功能计数与上次已成功上报的计数；
//! 不绑定硬件、账号、路径、标题或 URL。真正的上报开关、环境隔离与定时任务
//! 在桌面端 `crate::telemetry` 中统一裁决。

use std::collections::hash_map::RandomState;
use std::fs;
use std::hash::{BuildHasher, Hash, Hasher};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// 本地匿名统计文件名（位于应用配置目录）。
pub const TELEMETRY_FILE: &str = "telemetry.json";
/// 默认上报地址（自有域名 Worker）。
pub const DEFAULT_ENDPOINT: &str = "https://api.fullfold.xyz/v1/telemetry";
/// 覆盖上报地址的环境变量（本地集成测试用）。
pub const ENDPOINT_ENV: &str = "FULLFOLD_TELEMETRY_ENDPOINT";
/// 单个计数器单日上限（与服务端校验保持一致）。
pub const MAX_COUNTER_VALUE: u64 = 1_000_000;

static UUID_COUNTER: AtomicU64 = AtomicU64::new(0);

/// 白名单计数器集合；序列化字段名与服务端 `/v1/telemetry` 严格一致。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Counts {
    /// 当日打开应用次数（每次启动 +1）。
    pub app_open: u64,
    /// 保存网页剪藏次数。
    pub clip_save: u64,
    /// 保存图片素材次数。
    pub image_save: u64,
    /// 导出到 Quiet 次数。
    pub export_quiet: u64,
    /// 导出到 Obsidian 次数。
    pub export_obsidian: u64,
    /// 打开外部只读仓库次数。
    pub external_vault_open: u64,
    /// 打开全局搜索次数。
    pub search_open: u64,
}

impl Counts {
    /// 按白名单键名读取计数值；未知键返回 `None`。
    pub fn get(&self, key: &str) -> Option<u64> {
        match key {
            "app_open" => Some(self.app_open),
            "clip_save" => Some(self.clip_save),
            "image_save" => Some(self.image_save),
            "export_quiet" => Some(self.export_quiet),
            "export_obsidian" => Some(self.export_obsidian),
            "external_vault_open" => Some(self.external_vault_open),
            "search_open" => Some(self.search_open),
            _ => None,
        }
    }

    /// 白名单键名递增 1（封顶 `MAX_COUNTER_VALUE`）；未知键返回 `false` 且不修改。
    pub fn increment(&mut self, key: &str) -> bool {
        let slot = match key {
            "app_open" => &mut self.app_open,
            "clip_save" => &mut self.clip_save,
            "image_save" => &mut self.image_save,
            "export_quiet" => &mut self.export_quiet,
            "export_obsidian" => &mut self.export_obsidian,
            "external_vault_open" => &mut self.external_vault_open,
            "search_open" => &mut self.search_open,
            _ => return false,
        };
        *slot = slot.saturating_add(1).min(MAX_COUNTER_VALUE);
        true
    }

    /// 逐项取 `MAX(self, other)`，保证幂等合并不会让计数回退。
    pub fn merge_max(&mut self, other: &Counts) {
        self.app_open = self.app_open.max(other.app_open);
        self.clip_save = self.clip_save.max(other.clip_save);
        self.image_save = self.image_save.max(other.image_save);
        self.export_quiet = self.export_quiet.max(other.export_quiet);
        self.export_obsidian = self.export_obsidian.max(other.export_obsidian);
        self.external_vault_open = self.external_vault_open.max(other.external_vault_open);
        self.search_open = self.search_open.max(other.search_open);
    }

    /// 相对上次已成功上报计数是否存在增长。
    pub fn has_growth_over(&self, reported: &Counts) -> bool {
        self.app_open > reported.app_open
            || self.clip_save > reported.clip_save
            || self.image_save > reported.image_save
            || self.export_quiet > reported.export_quiet
            || self.export_obsidian > reported.export_obsidian
            || self.external_vault_open > reported.external_vault_open
            || self.search_open > reported.search_open
    }
}

/// 本地 `telemetry.json` 持久化结构。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TelemetryStore {
    /// 随机 UUID v4，仅用于区分当天独立设备数；不停用就保持不变。
    pub install_id: String,
    /// 计数所属日期（UTC `YYYY-MM-DD`）。
    pub day: String,
    /// 当天累计白名单计数。
    #[serde(default)]
    pub counts: Counts,
    /// 上一次成功上报的计数快照（用于只发有增量的日子）。
    #[serde(default)]
    pub reported: Counts,
}

impl TelemetryStore {
    /// 为某一天创建全新记录（生成新的随机 UUID v4）。
    pub fn fresh(day: &str) -> Self {
        Self {
            install_id: generate_install_id(),
            day: day.to_string(),
            counts: Counts::default(),
            reported: Counts::default(),
        }
    }

    /// 容错解析已有文件内容：损坏/非法 UUID 重新生成 ID；跨天自动清零计数并保留 ID。
    pub fn from_json_for_day(text: &str, day: &str) -> Self {
        let Ok(mut store) = serde_json::from_str::<TelemetryStore>(text) else {
            return Self::fresh(day);
        };
        if !is_valid_uuid_v4(&store.install_id) {
            store.install_id = generate_install_id();
        }
        if !is_valid_day(&store.day) || store.day != day {
            store.rotate_to(day);
        }
        store
    }

    /// 读取或创建本地记录；缺失、损坏或跨天都会按最终状态落盘。
    pub fn load_or_create(path: &Path, day: &str) -> Self {
        let existing = fs::read_to_string(path).ok();
        let needs_write = existing.is_none();
        let store = match existing {
            Some(text) => {
                let parsed = serde_json::from_str::<TelemetryStore>(&text).ok();
                let valid = parsed.as_ref().is_some_and(|s| {
                    is_valid_uuid_v4(&s.install_id) && is_valid_day(&s.day) && s.day == day
                });
                if valid {
                    parsed.expect("刚才校验过")
                } else {
                    Self::from_json_for_day(&text, day)
                }
            }
            None => Self::fresh(day),
        };
        if needs_write || fs::read_to_string(path).ok().as_deref() != Some(&serde_json::to_string(&store).unwrap_or_default()) {
            let _ = store.save(path);
        }
        store
    }

    /// 原子写入本地记录（临时文件 + sync + rename）。
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let body = serde_json::to_string(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let tmp = path.with_extension("json.tmp");
        let res = (|| -> std::io::Result<()> {
            let mut file = fs::File::create(&tmp)?;
            file.write_all(body.as_bytes())?;
            file.sync_all()?;
            fs::rename(&tmp, path)
        })();
        if res.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        res
    }

    /// 删除本地记录（关闭统计时立即调用）；文件本就不存在视为成功。
    pub fn delete(path: &Path) -> std::io::Result<()> {
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// 读取并递增一个白名单计数，随后立即原子落盘；未知键不落盘。
    pub fn record(path: &Path, day: &str, key: &str) -> Option<Self> {
        if !is_valid_day(day) {
            return None;
        }
        let mut store = Self::load_or_create(path, day);
        if !store.counts.increment(key) {
            return None;
        }
        let _ = store.save(path);
        Some(store)
    }

    /// 跨天时清零计数与已上报快照（保留随机 ID）；同一天什么都不做。
    pub fn rotate_to(&mut self, day: &str) {
        if self.day != day {
            self.day = day.to_string();
            self.counts = Counts::default();
            self.reported = Counts::default();
        }
    }

    /// 相对上次已成功上报计数是否有增长。
    pub fn should_report(&self) -> bool {
        self.counts.has_growth_over(&self.reported)
    }

    /// 上报成功后记录已确认计数（同时推进成功时间戳）。
    pub fn mark_reported(&mut self, sent: &Counts) {
        self.reported.merge_max(sent);
    }
}

/// 校验 `YYYY-MM-DD` 是否为真实存在的 UTC 日期。
pub fn is_valid_day(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    let Ok(year) = value[0..4].parse::<u32>() else {
        return false;
    };
    let Ok(month) = value[5..7].parse::<u32>() else {
        return false;
    };
    let Ok(day) = value[8..10].parse::<u32>() else {
        return false;
    };
    if !(2000..=2100).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return false;
    }
    chrono::NaiveDate::from_ymd_opt(year as i32, month, day).is_some()
}

/// 当前 UTC 日期（`YYYY-MM-DD`）。
pub fn today_utc() -> String {
    chrono::Utc::now().format("%Y-%m-%d").to_string()
}

/// 校验随机标识是否为合法 UUID v4。
pub fn is_valid_uuid_v4(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (index, &byte) in bytes.iter().enumerate() {
        match index {
            8 | 13 | 18 | 23 => {
                if byte != b'-' {
                    return false;
                }
            }
            14 => {
                if byte != b'4' {
                    return false;
                }
            }
            19 => {
                if !matches!(byte, b'8' | b'9' | b'a' | b'b' | b'A' | b'B') {
                    return false;
                }
            }
            _ => {
                if !byte.is_ascii_hexdigit() {
                    return false;
                }
            }
        }
    }
    true
}

/// 生成不绑定任何硬件信息的随机 UUID v4。
pub fn generate_install_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let counter = UUID_COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut h1 = RandomState::new().build_hasher();
    (nanos, counter).hash(&mut h1);
    let high = h1.finish();
    let mut h2 = RandomState::new().build_hasher();
    (high, counter, nanos).hash(&mut h2);
    let low = h2.finish();
    let mut bytes = (((high as u128) << 64) | low as u128).to_be_bytes();
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_ids_are_unique_uuid_v4() {
        let a = generate_install_id();
        let b = generate_install_id();
        assert!(is_valid_uuid_v4(&a), "{a}");
        assert!(is_valid_uuid_v4(&b), "{b}");
        assert_ne!(a, b);
        assert!(!is_valid_uuid_v4("11111111-1111-1111-8111-111111111111"));
        assert!(!is_valid_uuid_v4("not-a-uuid"));
    }

    #[test]
    fn counts_increment_merge_and_growth_detection() {
        let mut counts = Counts::default();
        assert!(counts.increment("app_open"));
        assert!(counts.increment("clip_save"));
        assert!(!counts.increment("title"));
        assert_eq!(counts.get("app_open"), Some(1));
        assert_eq!(counts.get("search_open"), Some(0));
        assert_eq!(counts.get("url"), None);

        let reported = Counts::default();
        assert!(counts.has_growth_over(&reported));
        let mut reported = counts.clone();
        assert!(!counts.has_growth_over(&reported));
        reported.app_open = 5;
        counts.merge_max(&reported);
        assert_eq!(counts.app_open, 5);
        assert_eq!(counts.clip_save, 1);
    }

    #[test]
    fn store_rotates_days_preserves_id_and_recovers_corruption() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("telemetry.json");
        let day = "2026-12-15";
        let mut store = TelemetryStore::load_or_create(&path, day);
        assert!(path.is_file());
        let id = store.install_id.clone();
        assert!(is_valid_uuid_v4(&id));

        let recorded = TelemetryStore::record(&path, day, "app_open").unwrap();
        assert_eq!(recorded.counts.app_open, 1);
        assert!(recorded.should_report());
        store = TelemetryStore::load_or_create(&path, day);
        assert_eq!(store.install_id, id);
        assert_eq!(store.counts.app_open, 1);

        // 上报成功后无新增量则不再发送。
        let sent = store.counts.clone();
        store.mark_reported(&sent);
        store.save(&path).unwrap();
        assert!(!TelemetryStore::load_or_create(&path, day).should_report());
        assert_eq!(TelemetryStore::record(&path, day, "search_open").unwrap().counts.search_open, 1);
        assert!(TelemetryStore::load_or_create(&path, day).should_report());

        // 跨天：保留随机 ID，计数清零归新一天。
        let next = TelemetryStore::load_or_create(&path, "2026-12-16");
        assert_eq!(next.install_id, id);
        assert_eq!(next.day, "2026-12-16");
        assert_eq!(next.counts, Counts::default());
        assert_eq!(next.reported, Counts::default());

        // 损坏 JSON：安全重建，不崩溃且重新生成合法 ID。
        fs::write(&path, "{broken").unwrap();
        let recovered = TelemetryStore::load_or_create(&path, "2026-12-16");
        assert!(is_valid_uuid_v4(&recovered.install_id));
        assert_eq!(recovered.day, "2026-12-16");

        // 关闭统计立即删除本地文件。
        TelemetryStore::delete(&path).unwrap();
        assert!(!path.exists());
        TelemetryStore::delete(&path).unwrap();
    }

    #[test]
    fn day_validation_rejects_impossible_calendar_days() {
        assert!(is_valid_day("2026-12-15"));
        assert!(is_valid_day("2024-02-29"));
        assert!(!is_valid_day("2026-02-30"));
        assert!(!is_valid_day("2026-13-01"));
        assert!(!is_valid_day("2026/12/15"));
        assert!(!is_valid_day("today"));
    }
}
