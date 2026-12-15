//! 阅读标注的单一真相源：样式、8 色色板与跨表面导出映射。
//!
//! 标注的持久化键、中文/英文名、UI 色值、Quiet DocxXML 颜色名与 Obsidian
//! 标签都只在这里定义；界面层不得再维护第二份色表。所有读取都采用宽容
//! 解析：未知颜色回退暖黄，未知/缺失样式回退高亮，旧库升级零迁移。

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// 标注的绘制样式。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum HighlightStyle {
    /// 柔和底色高亮；旧数据缺省值。
    #[default]
    Highlight,
    /// 清爽实底横线。
    Underline,
    /// 波浪线（校对/待查语义）。
    Wavy,
}

impl HighlightStyle {
    /// 全部样式，按工具栏从左到右的顺序。
    pub const ALL: [Self; 3] = [Self::Highlight, Self::Underline, Self::Wavy];

    /// 持久化与协议里的稳定短名。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Highlight => "highlight",
            Self::Underline => "underline",
            Self::Wavy => "wavy",
        }
    }

    /// 中文显示名（渲染层仍应优先走 i18n 词典）。
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Highlight => "高亮",
            Self::Underline => "实底横线",
            Self::Wavy => "波浪线",
        }
    }

    /// 是否缺省样式（用于写盘时省略字段，保持旧版可读形态）。
    pub fn is_default(&self) -> bool {
        *self == Self::Highlight
    }

    /// 宽容解析：缺失或未知字符串一律回退高亮。
    pub fn from_wire(value: Option<&str>) -> Self {
        match value.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
            Some("underline") | Some("line") | Some("solid") => Self::Underline,
            Some("wavy") | Some("wave") | Some("squiggly") => Self::Wavy,
            _ => Self::Highlight,
        }
    }
}

impl Serialize for HighlightStyle {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for HighlightStyle {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = Option::<String>::deserialize(deserializer)?;
        Ok(Self::from_wire(raw.as_deref()))
    }
}

/// 一种标注颜色的完整定义。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HighlightColor {
    /// 持久化键，如 `yellow`。
    pub key: &'static str,
    /// 中文名（Obsidian 标签与原生提示共用）。
    pub label_zh: &'static str,
    /// English label for the snapshot/tooltip surface.
    pub label_en: &'static str,
    /// 色板圆点色（`0xRRGGBB`）。
    pub dot: u32,
    /// 浅色主题柔色背景的基色。
    pub light_bg: u32,
    /// 浅色主题柔色背景透明度。
    pub light_bg_alpha: f32,
    /// 暗色主题柔色背景的基色。
    pub dark_bg: u32,
    /// 暗色主题柔色背景透明度。
    pub dark_bg_alpha: f32,
    /// 浅色主题实底横线色。
    pub light_line: u32,
    /// 暗色主题实底横线色。
    pub dark_line: u32,
    /// 浅色主题选中/悬停轻晕透明度。
    pub light_halo_alpha: f32,
    /// 暗色主题选中/悬停轻晕透明度。
    pub dark_halo_alpha: f32,
    /// Quiet DocxXML 行内背景色名。
    pub quiet: &'static str,
}

/// 完整 8 色表，顺序即工具栏色点顺序。
pub const HIGHLIGHT_COLORS: [HighlightColor; 8] = [
    HighlightColor {
        key: "yellow",
        label_zh: "暖黄",
        label_en: "Warm yellow",
        dot: 0xEAB308,
        light_bg: 0xFACC15,
        light_bg_alpha: 0.34,
        dark_bg: 0xFACC15,
        dark_bg_alpha: 0.24,
        light_line: 0xCA8A04,
        dark_line: 0xFACC15,
        light_halo_alpha: 0.22,
        dark_halo_alpha: 0.18,
        quiet: "light-yellow",
    },
    HighlightColor {
        key: "red",
        label_zh: "珊瑚红",
        label_en: "Coral red",
        dot: 0xEF4444,
        light_bg: 0xF87171,
        light_bg_alpha: 0.28,
        dark_bg: 0xF87171,
        dark_bg_alpha: 0.24,
        light_line: 0xDC2626,
        dark_line: 0xF87171,
        light_halo_alpha: 0.18,
        dark_halo_alpha: 0.16,
        quiet: "light-red",
    },
    HighlightColor {
        key: "green",
        label_zh: "青草绿",
        label_en: "Grass green",
        dot: 0x22C55E,
        light_bg: 0x4ADE80,
        light_bg_alpha: 0.28,
        dark_bg: 0x4ADE80,
        dark_bg_alpha: 0.22,
        light_line: 0x16A34A,
        dark_line: 0x4ADE80,
        light_halo_alpha: 0.18,
        dark_halo_alpha: 0.16,
        quiet: "light-green",
    },
    HighlightColor {
        key: "blue",
        label_zh: "天空蓝",
        label_en: "Sky blue",
        dot: 0x3B82F6,
        light_bg: 0x60A5FA,
        light_bg_alpha: 0.28,
        dark_bg: 0x60A5FA,
        dark_bg_alpha: 0.24,
        light_line: 0x2563EB,
        dark_line: 0x60A5FA,
        light_halo_alpha: 0.18,
        dark_halo_alpha: 0.16,
        quiet: "light-blue",
    },
    HighlightColor {
        key: "purple",
        label_zh: "淡紫",
        label_en: "Soft purple",
        dot: 0xA855F7,
        light_bg: 0xC084FC,
        light_bg_alpha: 0.28,
        dark_bg: 0xC084FC,
        dark_bg_alpha: 0.24,
        light_line: 0x9333EA,
        dark_line: 0xC084FC,
        light_halo_alpha: 0.18,
        dark_halo_alpha: 0.16,
        quiet: "light-purple",
    },
    HighlightColor {
        key: "gray",
        label_zh: "暖灰",
        label_en: "Warm gray",
        dot: 0x9CA3AF,
        light_bg: 0x9CA3AF,
        light_bg_alpha: 0.30,
        dark_bg: 0x9CA3AF,
        dark_bg_alpha: 0.24,
        light_line: 0x6B7280,
        dark_line: 0x9CA3AF,
        light_halo_alpha: 0.20,
        dark_halo_alpha: 0.18,
        quiet: "light-gray",
    },
    HighlightColor {
        key: "orange",
        label_zh: "琥珀橙",
        label_en: "Amber orange",
        dot: 0xF97316,
        light_bg: 0xFB923C,
        light_bg_alpha: 0.30,
        dark_bg: 0xFB923C,
        dark_bg_alpha: 0.24,
        light_line: 0xEA580C,
        dark_line: 0xFB923C,
        light_halo_alpha: 0.18,
        dark_halo_alpha: 0.16,
        quiet: "light-orange",
    },
    HighlightColor {
        key: "pink",
        label_zh: "玫瑰粉",
        label_en: "Rose pink",
        dot: 0xEC4899,
        light_bg: 0xF472B6,
        light_bg_alpha: 0.28,
        dark_bg: 0xF472B6,
        dark_bg_alpha: 0.24,
        light_line: 0xDB2777,
        dark_line: 0xF472B6,
        light_halo_alpha: 0.18,
        dark_halo_alpha: 0.16,
        quiet: "light-red",
    },
];

/// 默认颜色键。
pub const DEFAULT_HIGHLIGHT_COLOR: &str = "yellow";

/// 把任意历史/未知颜色键归一为 8 色表里的稳定键。
///
/// 兼容旧版 `coral` 别名；未知值一律回退暖黄，绝不报错或丢标注。
pub fn normalize_color_key(color: &str) -> &'static str {
    match color.trim().to_ascii_lowercase().as_str() {
        "yellow" | "amber" | "gold" => "yellow",
        "red" | "coral" | "rose" => "red",
        "green" => "green",
        "blue" => "blue",
        "purple" | "violet" => "purple",
        "gray" | "grey" => "gray",
        "orange" | "tangerine" => "orange",
        "pink" => "pink",
        _ => DEFAULT_HIGHLIGHT_COLOR,
    }
}

/// 按颜色键取色板定义；未知键回退暖黄。
pub fn color_spec(color: &str) -> &'static HighlightColor {
    let key = normalize_color_key(color);
    HIGHLIGHT_COLORS
        .iter()
        .find(|spec| spec.key == key)
        .unwrap_or(&HIGHLIGHT_COLORS[0])
}

/// 颜色键对应的中文名。
pub fn color_label_zh(color: &str) -> &'static str {
    color_spec(color).label_zh
}

/// Quiet DocxXML 的行内背景色名（8 色完整映射，不再静默变黄）。
pub fn quiet_color(color: &str) -> &'static str {
    color_spec(color).quiet
}

/// Obsidian callout 的颜色标签（8 色完整中文名）。
pub fn obsidian_color_label(color: &str) -> &'static str {
    color_spec(color).label_zh
}

/// 取 `start..end` 前后各 32 个字符的纯文本语境，供跨视图重锚。
pub fn context_around(markdown: &str, start: usize, end: usize) -> (String, String) {
    let len = markdown.len();
    // 异常偏移可能落在多字节字符中间：向下/向上夹到最近字符边界，绝不切片 panic。
    let start = markdown.floor_char_boundary(start.min(len));
    let end = markdown.ceil_char_boundary(end.min(len)).max(start);
    let prefix: String = markdown[..start]
        .chars()
        .rev()
        .take(32)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let suffix: String = markdown[end..].chars().take(32).collect();
    (prefix, suffix)
}

/// 在正文里按「引文 + 前后语境 + 相对位置」选择最佳出现位置。
///
/// 返回 Markdown 字节区间；正文确实没有该引文时返回 `None`，调用方应保留
/// 标注数据并降级展示，而不是随意标到别处。
pub fn locate_quote(
    markdown: &str,
    quote: &str,
    prefix: &str,
    suffix: &str,
    rel_pos: usize,
) -> Option<std::ops::Range<usize>> {
    if quote.is_empty() {
        return None;
    }
    let mut best: Option<(i64, usize)> = None;
    for (pos, _) in markdown.match_indices(quote) {
        let before = markdown[..pos].chars().rev();
        let after = markdown[pos + quote.len()..].chars();
        let prefix_match = before
            .zip(prefix.chars().rev())
            .take_while(|(text, ctx)| *text == *ctx)
            .count() as i64;
        let suffix_match = after
            .zip(suffix.chars())
            .take_while(|(text, ctx)| *text == *ctx)
            .count() as i64;
        let distance = pos.abs_diff(rel_pos) as i64;
        // 语境匹配优先，其次离原文偏移更近；同分保留最早出现。
        let score = (prefix_match + suffix_match) * 1_000_000 - distance;
        if best.is_none_or(|(best_score, _)| score > best_score) {
            best = Some((score, pos));
        }
    }
    best.map(|(_, pos)| pos..pos + quote.len())
}

/// 生成抗碰撞的标注 ID：`hl_<ULID>`（同一毫秒连续创建也不会重复）。
#[cfg(not(target_family = "wasm"))]
pub fn new_highlight_id() -> String {
    crate::util::new_id("hl")
}

/// wasm 演示没有系统时钟/文件系统依赖：同进程内单调计数即可保证不重复。
#[cfg(target_family = "wasm")]
pub fn new_highlight_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    format!("hl_w{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn style_wire_roundtrip_and_tolerant_fallback() {
        for style in HighlightStyle::ALL {
            let json = serde_json::to_string(&style).unwrap();
            assert_eq!(json, format!("\"{}\"", style.as_str()));
            assert_eq!(serde_json::from_str::<HighlightStyle>(&json).unwrap(), style);
        }
        assert_eq!(
            serde_json::from_str::<HighlightStyle>("\"wave\"").unwrap(),
            HighlightStyle::Wavy
        );
        assert_eq!(
            serde_json::from_str::<HighlightStyle>("\"unknown\"").unwrap(),
            HighlightStyle::Highlight
        );
        assert_eq!(
            serde_json::from_str::<HighlightStyle>("null").unwrap(),
            HighlightStyle::Highlight
        );
        assert!(HighlightStyle::Highlight.is_default());
        assert!(!HighlightStyle::Underline.is_default());
    }

    #[test]
    fn eight_colors_are_unique_and_complete() {
        let mut keys = std::collections::HashSet::new();
        for spec in HIGHLIGHT_COLORS {
            assert!(keys.insert(spec.key), "颜色键重复：{}", spec.key);
            assert!(!spec.label_zh.is_empty());
            assert!(!spec.label_en.is_empty());
            assert!(!spec.quiet.is_empty());
            assert!(spec.light_bg_alpha > 0.0 && spec.dark_bg_alpha > 0.0);
            assert!(spec.light_halo_alpha > 0.0 && spec.dark_halo_alpha > 0.0);
        }
        assert_eq!(keys.len(), 8);
        assert_eq!(normalize_color_key("coral"), "red");
        assert_eq!(normalize_color_key("unknown"), "yellow");
        assert_eq!(color_spec("coral").key, "red");
        assert_eq!(color_spec("nope").key, "yellow");
    }

    #[test]
    fn export_mappings_never_silently_turn_new_colors_yellow() {
        for spec in HIGHLIGHT_COLORS {
            let quiet = quiet_color(spec.key);
            let label = obsidian_color_label(spec.key);
            assert_eq!(quiet, spec.quiet);
            assert_eq!(label, spec.label_zh);
        }
        assert_eq!(quiet_color("green"), "light-green");
        assert_eq!(quiet_color("blue"), "light-blue");
        assert_eq!(quiet_color("pink"), "light-red");
        assert_eq!(quiet_color("red"), "light-red");
        assert_eq!(quiet_color("purple"), "light-purple");
        assert_eq!(quiet_color("gray"), "light-gray");
        assert_eq!(quiet_color("orange"), "light-orange");
        assert_ne!(quiet_color("purple"), "light-yellow");
        assert_eq!(obsidian_color_label("purple"), "淡紫");
    }

    #[test]
    fn locate_quote_uses_context_for_repeated_text() {
        let md = "前言。\n\n第一段 同词 之后。\n\n第二段 同词 之后。\n";
        let first = md.find("同词").unwrap();
        let second = md.find("同词").unwrap() + md[first + "同词".len()..].find("同词").unwrap() + "同词".len();
        // 已知精确偏移：前缀命中第二段的「第二段 」。
        let got = locate_quote(md, "同词", "第二段 ", " 之后", second).unwrap();
        assert_eq!(got.start, second);
        // 空语境时按相对位置消歧。
        let got = locate_quote(md, "同词", "", "", second).unwrap();
        assert_eq!(got.start, second);
        // 引文不存在时返回 None，调用方保留数据降级展示。
        assert_eq!(locate_quote(md, "不存在", "", "", 0), None);
        assert_eq!(locate_quote(md, "", "", "", 0), None);
    }


    #[test]
    fn legacy_highlight_json_deserializes_with_default_style_and_roundtrips() {
        let old = r#"{"id":"hl_old","start":2,"end":8,"quote":"旧数据","color":"purple","note":"旧批注","created_at":7}"#;
        let parsed: crate::api::Highlight = serde_json::from_str(old).unwrap();
        assert_eq!(parsed.style, HighlightStyle::Highlight);
        assert!(parsed.prefix.is_empty() && parsed.suffix.is_empty());
        assert_eq!(parsed.color, "purple");
        // 缺省字段不写回，保持旧版可读形态。
        let serialized = serde_json::to_value(&parsed).unwrap();
        assert!(serialized.get("style").is_none());
        assert!(serialized.get("prefix").is_none());
        assert!(serialized.get("suffix").is_none());

        for style in HighlightStyle::ALL {
            let hl = crate::api::Highlight {
                id: "hl_new".into(),
                start: 0,
                end: 2,
                quote: "新".into(),
                color: "orange".into(),
                style,
                note: String::new(),
                created_at: 1,
                prefix: "前".into(),
                suffix: "后".into(),
            };
            let text = serde_json::to_string(&hl).unwrap();
            let back: crate::api::Highlight = serde_json::from_str(&text).unwrap();
            assert_eq!(back, hl);
        }
        // 旧 4 色与未知值都能安全解析。
        for (wire, expected) in [
            ("yellow", "yellow"),
            ("green", "green"),
            ("blue", "blue"),
            ("pink", "pink"),
            ("purple", "purple"),
            ("coral", "red"),
            ("bogus", "yellow"),
        ] {
            let hl: crate::api::Highlight = serde_json::from_str(&format!(
                r#"{{"id":"h","start":0,"end":1,"quote":"q","color":"{wire}"}}"#
            ))
            .unwrap();
            assert_eq!(normalize_color_key(&hl.color), expected);
        }
    }

    #[test]
    fn context_around_is_char_safe_and_bounded() {
        let md = "一二三四五六七八九十一二三四五六七八九十一二三四五六七八九十一二三四五六七八九十尾巴";
        let start = md.find("尾巴").unwrap();
        let (prefix, suffix) = context_around(md, start, md.len());
        assert_eq!(prefix.chars().count(), 32);
        assert_eq!(suffix, "");
        let (prefix, _) = context_around(md, 0, 0);
        assert!(prefix.is_empty());
    }
    #[test]
    fn context_around_clamps_mid_character_offsets_without_panicking() {
        let md = "开头😀中间文字结尾";
        let emoji_start = md.find('😀').unwrap();
        let inside = emoji_start + 1; // 落在 4 字节 emoji 中间
        let (prefix, suffix) = context_around(md, inside, inside);
        assert_eq!(prefix, "开头");
        // 区间两端被夹到合法字符边界，恰好覆盖整枚 emoji。
        let safe_start = md.floor_char_boundary(inside);
        let safe_end = md.ceil_char_boundary(inside);
        assert_eq!(&md[safe_start..safe_end], "😀");
        assert_eq!(suffix, "中间文字结尾");
        let (prefix, suffix) = context_around(md, usize::MAX, usize::MAX);
        assert_eq!(prefix, "开头😀中间文字结尾");
        assert!(suffix.is_empty());
        let (prefix, suffix) = context_around(md, inside + 2, inside + 1);
        assert!(md.starts_with(&prefix));
        assert!(md.ends_with(&suffix));
    }

}
