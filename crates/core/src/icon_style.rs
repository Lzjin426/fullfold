//! 文件夹与标签的自定义图标契约、校验与 `tag_styles` 同步预留。
//!
//! 真相源只存 `{"kind":"line"|"emoji","value":"..."}`：线性图标取值限定在内置
//! 目录白名单，Emoji 必须是单个合法 Emoji（含 ZWJ 组合、肤色、旗帜与键帽），
//! 绝不保存任意文件路径或 base64。

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};

use crate::api::{CoreError, Result};

/// 自定义图标种类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IconKind {
    /// 内置 1.5px 线性图标。
    Line,
    /// 单个 Emoji（含组合序列）。
    Emoji,
}

/// 自定义图标规格：持久化形态固定为 `{"kind":"line"|"emoji","value":"..."}`。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct IconSpec {
    /// 图标种类。
    pub kind: IconKind,
    /// 线性图标 ID（白名单）或单个 Emoji 字符。
    pub value: String,
}

/// 内置线性图标 ID 白名单（与侧栏图标选择器的 42 颗线性图标一一对应）。
pub const LINE_ICON_IDS: [&str; 42] = [
    "folder", "star", "heart", "bookmark", "bolt", "flag", "tag",
    "book", "file", "note", "code", "terminal", "database", "cube",
    "layers", "monitor", "phone", "workflow", "gear", "chart", "link",
    "camera", "image", "video", "music", "pen", "idea", "sparkle",
    "archive", "inbox", "calendar", "clock", "check", "home", "work",
    "coffee", "leaf", "mountain", "sun", "moon", "pin", "globe",
];

/// 文件夹未自定义图标时使用的默认线性图标 ID。
pub const DEFAULT_FOLDER_LINE_ICON: &str = "folder";

/// 判断线性图标 ID 是否在白名单内。
pub fn is_valid_line_icon(value: &str) -> bool {
    LINE_ICON_IDS.contains(&value)
}

/// 判断字符串是否为单个合法 Emoji（支持 ZWJ 组合、肤色修饰、区域旗帜、标签旗帜与键帽）。
pub fn is_valid_emoji(raw: &str) -> bool {
    let s = raw.trim();
    if s.is_empty() || s.len() > 64 || s.chars().count() > 16 {
        return false;
    }
    let chars: Vec<char> = s.chars().collect();
    parse_single_emoji(&chars)
}

fn parse_single_emoji(chars: &[char]) -> bool {
    let first = chars[0];
    // 键帽：`0-9` / `#` / `*` + 可选 VS16 + U+20E3。
    if is_keycap_base(first) {
        let rest = &chars[1..];
        return match rest {
            ['\u{FE0F}', '\u{20E3}'] => true,
            ['\u{20E3}'] => true,
            _ => false,
        };
    }
    // 区域指示符旗帜：恰好两枚。
    if is_regional_indicator(first) {
        return chars.len() == 2 && is_regional_indicator(chars[1]);
    }
    // 标签序列旗帜：黑旗 + 若干 tag 字符 + 取消 tag。
    if first == '\u{1F3F4}' {
        let mut i = 1;
        while i < chars.len() && is_tag_char(chars[i]) {
            i += 1;
        }
        if i > 1 && i < chars.len() && chars[i] == '\u{E007F}' {
            return i + 1 == chars.len();
        }
    }
    // 一般序列：emoji 基字符 + 可选 VS16/肤色，可按 ZWJ 连接下一个基字符。
    let mut i = 0;
    loop {
        if i >= chars.len() || !is_emoji_base(chars[i]) {
            return false;
        }
        i += 1;
        if i < chars.len() && chars[i] == '\u{FE0F}' {
            i += 1;
        }
        if i < chars.len() && is_skin_tone(chars[i]) {
            i += 1;
        }
        if i == chars.len() {
            return true;
        }
        if chars[i] == '\u{200D}' {
            i += 1;
            if i >= chars.len() {
                return false;
            }
            continue;
        }
        return false;
    }
}

fn is_keycap_base(c: char) -> bool {
    c.is_ascii_digit() || matches!(c, '#' | '*')
}

fn is_skin_tone(c: char) -> bool {
    ('\u{1F3FB}'..='\u{1F3FF}').contains(&c)
}

fn is_regional_indicator(c: char) -> bool {
    ('\u{1F1E6}'..='\u{1F1FF}').contains(&c)
}

fn is_tag_char(c: char) -> bool {
    ('\u{E0020}'..='\u{E007E}').contains(&c)
}

fn is_emoji_base(c: char) -> bool {
    if is_skin_tone(c) || is_regional_indicator(c) {
        return false;
    }
    matches!(
        c,
        '\u{00A9}'
            | '\u{00AE}'
            | '\u{203C}'
            | '\u{2049}'
            | '\u{2122}'
            | '\u{2139}'
            | '\u{2194}'..='\u{2199}'
            | '\u{21A9}'..='\u{21AA}'
            | '\u{231A}'..='\u{231B}'
            | '\u{2328}'
            | '\u{23CF}'
            | '\u{23E9}'..='\u{23F3}'
            | '\u{23F8}'..='\u{23FA}'
            | '\u{24C2}'
            | '\u{25AA}'..='\u{25AB}'
            | '\u{25B6}'
            | '\u{25C0}'
            | '\u{25FB}'..='\u{25FE}'
            | '\u{2600}'..='\u{27BF}'
            | '\u{2934}'..='\u{2935}'
            | '\u{2B05}'..='\u{2B07}'
            | '\u{2B1B}'..='\u{2B1C}'
            | '\u{2B50}'
            | '\u{2B55}'
            | '\u{3030}'
            | '\u{303D}'
            | '\u{3297}'
            | '\u{3299}'
            | '\u{1F000}'..='\u{1FAFF}'
    )
}

/// 归一化并校验图标规格：`None` 表示恢复默认；非法输入返回 `Unsupported`。
pub fn normalize_icon_spec(icon: Option<&IconSpec>) -> Result<Option<IconSpec>> {
    let Some(icon) = icon else {
        return Ok(None);
    };
    let value = icon.value.trim();
    match icon.kind {
        IconKind::Line => {
            let normalized = value.to_ascii_lowercase();
            if !is_valid_line_icon(&normalized) {
                return Err(CoreError::Unsupported(format!(
                    "未知的线性图标：{}",
                    icon.value
                )));
            }
            Ok(Some(IconSpec {
                kind: IconKind::Line,
                value: normalized,
            }))
        }
        IconKind::Emoji => {
            if !is_valid_emoji(value) {
                return Err(CoreError::Unsupported(format!(
                    "图标必须是单个有效的 Emoji：{}",
                    icon.value
                )));
            }
            Ok(Some(IconSpec {
                kind: IconKind::Emoji,
                value: value.to_string(),
            }))
        }
    }
}

/// 宽松读取：非法或未知图标规格返回 `None`，不让单条坏数据阻断整个图库打开。
pub fn sanitize_icon_spec(icon: Option<&IconSpec>) -> Option<IconSpec> {
    normalize_icon_spec(icon).ok().flatten()
}

/// 统一校验 `#RRGGBB` 颜色并转大写；非法返回 `None`。
pub(crate) fn normalized_hex_color(color: &str) -> Option<String> {
    let color = color.trim();
    let valid = color.len() == 7
        && color.starts_with('#')
        && color[1..].chars().all(|c| c.is_ascii_hexdigit());
    valid.then(|| color.to_ascii_uppercase())
}

/// 自定义 `Option<IconSpec>` 反序列化：坏值/未知种类静默降级为 `None`，保留旧库兼容性。
pub(crate) fn deserialize_icon_opt<'de, D>(
    deserializer: D,
) -> std::result::Result<Option<IconSpec>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value
        .and_then(|v| serde_json::from_value::<IconSpec>(v).ok())
        .and_then(|spec| sanitize_icon_spec(Some(&spec))))
}

/// `library.json` 中单个标签的样式记录（`tag_styles` 的值）。
///
/// - `id` 预留稳定身份 `tag_<ULID>`；旧记录缺省为 `None`，写入样式时补齐；
/// - `icon` 只存 `{"kind":"line"|"emoji","value":"..."}`，不存路径/base64；
/// - `updated_at` / `deleted_at` 为 unix 毫秒；删除保留墓碑记录，不物理丢弃；
/// - 未知字段保留在 `extra` 中写回。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TagStyleRecord {
    /// 稳定身份 `tag_<ULID>`（预留，可为空）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// 自定义图标；`None` 恢复默认 `#` 标签图标。
    #[serde(
        default,
        deserialize_with = "deserialize_icon_opt",
        skip_serializing_if = "Option::is_none"
    )]
    pub icon: Option<IconSpec>,
    /// 自定义图标颜色 `#RRGGBB`；`None` 表示默认中性灰。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// 最近修改时间（unix 毫秒）；缺省按最旧处理。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<i64>,
    /// 删除墓碑时间（unix 毫秒）；非空表示该记录已删除但仍为云同步保留。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<i64>,
    /// 未知字段保留，写回时原样输出。
    #[serde(flatten, default)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl TagStyleRecord {
    /// 记录是否为有效样式（未删除）。
    pub fn is_active(&self) -> bool {
        self.deleted_at.is_none()
    }

    /// 有效图标（墓碑、非法或缺失返回 `None`）。
    pub fn effective_icon(&self) -> Option<IconSpec> {
        if !self.is_active() {
            return None;
        }
        sanitize_icon_spec(self.icon.as_ref())
    }

    /// 有效颜色（墓碑、非法或缺失返回 `None`）。
    pub fn effective_color(&self) -> Option<String> {
        if !self.is_active() {
            return None;
        }
        self.color
            .as_deref()
            .and_then(normalized_hex_color)
    }
}

/// 比较两条同键记录的版本：较新 `updated_at` 胜出；时间相同则墓碑优先；
/// 再相同按规范 JSON 字典序取较大者，保证合并结果确定且可交换。
fn prefer_record(candidate: &TagStyleRecord, existing: &TagStyleRecord) -> bool {
    let candidate_ts = candidate.updated_at.unwrap_or(0);
    let existing_ts = existing.updated_at.unwrap_or(0);
    if candidate_ts != existing_ts {
        return candidate_ts > existing_ts;
    }
    let candidate_tombstone = candidate.deleted_at.is_some();
    let existing_tombstone = existing.deleted_at.is_some();
    if candidate_tombstone != existing_tombstone {
        return candidate_tombstone;
    }
    match (
        serde_json::to_string(candidate),
        serde_json::to_string(existing),
    ) {
        (Ok(a), Ok(b)) => a > b,
        _ => false,
    }
}

/// 规范化并迁移一份 `tag_styles` 映射（纯函数，不触碰磁盘）。
///
/// - 键按 [`crate::api::normalize_tag_name`] 归一（去空白、去 `#`、小写）；
/// - 非法图标与非法颜色降级为 `None`，未知字段与删除墓碑原样保留；
/// - 同键冲突按较新 `updated_at` 胜出，不会物理丢弃任何墓碑记录。
pub fn migrate_tag_styles(
    raw: &BTreeMap<String, TagStyleRecord>,
) -> BTreeMap<String, TagStyleRecord> {
    let mut out: BTreeMap<String, TagStyleRecord> = BTreeMap::new();
    for (raw_key, record) in raw {
        let Some(key) = crate::api::normalize_tag_name(raw_key) else {
            continue;
        };
        let mut record = record.clone();
        record.icon = sanitize_icon_spec(record.icon.as_ref());
        record.color = record.color.as_deref().and_then(normalized_hex_color);
        match out.get_mut(&key) {
            Some(existing) => {
                if prefer_record(&record, existing) {
                    *existing = record;
                }
            }
            None => {
                out.insert(key, record);
            }
        }
    }
    out
}

/// 合并两份 `tag_styles`（纯函数）：键按标签名归一，冲突按较新 `updated_at` 胜出，
/// 删除墓碑保留而不物理丢弃；相同时间戳的合并结果确定且可交换。
pub fn merge_tag_styles(
    local: &BTreeMap<String, TagStyleRecord>,
    remote: &BTreeMap<String, TagStyleRecord>,
) -> BTreeMap<String, TagStyleRecord> {
    let mut out = migrate_tag_styles(local);
    for (key, record) in migrate_tag_styles(remote) {
        match out.get_mut(&key) {
            Some(existing) => {
                if prefer_record(&record, existing) {
                    *existing = record;
                }
            }
            None => {
                out.insert(key, record);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(kind: IconKind, value: &str) -> IconSpec {
        IconSpec {
            kind,
            value: value.to_string(),
        }
    }

    #[test]
    fn icon_spec_json_shape_is_strict() {
        let line = spec(IconKind::Line, "star");
        assert_eq!(
            serde_json::to_string(&line).unwrap(),
            r#"{"kind":"line","value":"star"}"#
        );
        let emoji = spec(IconKind::Emoji, "🎬");
        assert_eq!(
            serde_json::to_string(&emoji).unwrap(),
            r#"{"kind":"emoji","value":"🎬"}"#
        );
    }

    #[test]
    fn line_icon_validation_uses_whitelist() {
        assert!(normalize_icon_spec(Some(&spec(IconKind::Line, "Folder"))).unwrap()
            == Some(spec(IconKind::Line, "folder")));
        for bad in ["", "hash", "../x", "<svg>", "folder;rm", "a"] {
            assert!(
                normalize_icon_spec(Some(&spec(IconKind::Line, bad))).is_err(),
                "{bad:?} 应被拒绝"
            );
        }
        assert_eq!(LINE_ICON_IDS.len(), 42);
    }

    #[test]
    fn emoji_validation_accepts_sequences_and_rejects_junk() {
        for good in [
            "📁", "⭐", "❤️", "🏷️", "⚙️", "🗄️", "☀️", "✏️",
            "👍🏽", "👨‍👩‍👧", "🇨🇳", "1️⃣", "#️⃣", "*️⃣", "🏴‍☠️",
            "🏴\u{E0067}\u{E0062}\u{E007F}",
        ] {
            assert!(is_valid_emoji(good), "{good:?} 应为合法 Emoji");
        }
        for bad in [
            "", " ", "a", "abc", "😀😀", "📁/../x", "/tmp/a.png",
            "data:image/png;base64,AAAA", "<svg>", "1", "🇨", "👨‍", "\u{200D}😀",
        ] {
            assert!(!is_valid_emoji(bad), "{bad:?} 应被拒绝");
        }
        assert!(normalize_icon_spec(Some(&spec(IconKind::Emoji, " 🎬 "))).unwrap()
            == Some(spec(IconKind::Emoji, "🎬")));
        assert!(normalize_icon_spec(Some(&spec(IconKind::Emoji, "not emoji"))).is_err());
    }

    #[test]
    fn invalid_icon_in_json_degrades_to_none_instead_of_failing() {
        let value = serde_json::json!({"icon": {"kind": "path", "value": "/etc/passwd"}});
        let record: TagStyleRecord = serde_json::from_value(value).unwrap();
        assert_eq!(record.icon, None);
        let value = serde_json::json!({"icon": {"kind": "emoji", "value": "a"}});
        let record: TagStyleRecord = serde_json::from_value(value).unwrap();
        assert_eq!(record.icon, None);
        let value = serde_json::json!({"icon": {"kind": "line", "value": "star"}});
        let record: TagStyleRecord = serde_json::from_value(value).unwrap();
        assert_eq!(record.icon, Some(spec(IconKind::Line, "star")));
    }

    fn record(icon: Option<IconSpec>, color: Option<&str>, updated_at: i64, deleted_at: Option<i64>) -> TagStyleRecord {
        TagStyleRecord {
            id: None,
            icon,
            color: color.map(str::to_string),
            updated_at: Some(updated_at),
            deleted_at,
            extra: Default::default(),
        }
    }

    #[test]
    fn merge_prefers_newer_timestamp_and_keeps_tombstones() {
        let mut local = BTreeMap::new();
        local.insert("设计".into(), record(Some(spec(IconKind::Line, "star")), Some("#3b82f6"), 100, None));
        local.insert("旧".into(), record(Some(spec(IconKind::Emoji, "📚")), None, 50, None));
        let mut remote = BTreeMap::new();
        remote.insert("设计".into(), record(Some(spec(IconKind::Emoji, "🎬")), Some("#f59e0b"), 200, None));
        remote.insert("旧".into(), record(None, None, 300, Some(300)));
        remote.insert("新".into(), record(Some(spec(IconKind::Line, "bolt")), None, 10, None));
        let merged = merge_tag_styles(&local, &remote);
        // 较新 updated_at 胜出并规范化颜色/键名。
        assert_eq!(merged["设计"].icon, Some(spec(IconKind::Emoji, "🎬")));
        assert_eq!(merged["设计"].color.as_deref(), Some("#F59E0B"));
        // 删除保留墓碑，不物理丢记录。
        assert_eq!(merged["旧"].deleted_at, Some(300));
        assert_eq!(merged["旧"].effective_icon(), None);
        assert!(merged.contains_key("旧"));
        assert!(merged.contains_key("新"));
        // 交换顺序结果一致（可交换）。
        assert_eq!(merged, merge_tag_styles(&remote, &local));
    }

    #[test]
    fn older_tombstone_does_not_beat_newer_resurrection() {
        let mut local = BTreeMap::new();
        local.insert("t".into(), record(Some(spec(IconKind::Line, "heart")), None, 400, None));
        let mut remote = BTreeMap::new();
        remote.insert("t".into(), record(Some(spec(IconKind::Line, "heart")), None, 300, Some(300)));
        let merged = merge_tag_styles(&local, &remote);
        assert_eq!(merged["t"].deleted_at, None);
        assert_eq!(merged["t"].icon, Some(spec(IconKind::Line, "heart")));
    }

    #[test]
    fn migrate_normalizes_keys_and_drops_invalid_values_but_keeps_tombstones() {
        let mut raw = BTreeMap::new();
        raw.insert("#设计 ".into(), record(Some(spec(IconKind::Line, "star")), Some("#abcdef"), 10, None));
        raw.insert("设计".into(), record(Some(spec(IconKind::Line, "bolt")), Some("#123456"), 20, None));
        raw.insert("坏图标".into(), record(Some(spec(IconKind::Line, "not-real")), Some("red"), 5, None));
        raw.insert("墓碑".into(), record(None, None, 30, Some(30)));
        let migrated = migrate_tag_styles(&raw);
        assert_eq!(migrated.len(), 3);
        assert_eq!(migrated["设计"].icon, Some(spec(IconKind::Line, "bolt")));
        assert_eq!(migrated["设计"].color.as_deref(), Some("#123456"));
        assert_eq!(migrated["坏图标"].icon, None);
        assert_eq!(migrated["坏图标"].color, None);
        assert_eq!(migrated["墓碑"].deleted_at, Some(30));
    }
}
