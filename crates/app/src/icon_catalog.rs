//! 文件夹 / 标签图标目录：42 颗 1.5px 线性图标与对齐的精选 Emoji、分组与双语搜索。
//!
//! 线性图标 ID 与 `fullfold_core::LINE_ICON_IDS` 保持同一顺序（单测锁定），
//! SVG 路径取自方案 A 定稿原型，按实际渲染尺寸换算描边宽度保证视觉恒定 1.5px。

/// 图标分组（`Search` 仅用于非空搜索结果的统一分组）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum IconGroup {
    Common,
    ContentDev,
    Visual,
    ArchiveLife,
    Search,
}

impl IconGroup {
    /// 分组标题的中文词典键（同时用于 `i18n::t`）。
    pub(crate) fn label_key(self) -> &'static str {
        match self {
            Self::Common => "常用",
            Self::ContentDev => "内容与研发",
            Self::Visual => "视觉与灵感",
            Self::ArchiveLife => "归档与生活",
            Self::Search => "搜索结果",
        }
    }

    pub(crate) const ORDERED: [IconGroup; 4] = [
        Self::Common,
        Self::ContentDev,
        Self::Visual,
        Self::ArchiveLife,
    ];
}

/// 单条图标目录项：线性图标与 Emoji 按索引对齐。
#[derive(Clone, Copy, Debug)]
pub(crate) struct IconEntry {
    /// 线性图标稳定 ID（与核心白名单一致）。
    pub(crate) id: &'static str,
    /// 中文名称。
    pub(crate) zh: &'static str,
    /// 英文关键词（小写，空格分隔，用于中英双语实时搜索）。
    pub(crate) keywords: &'static str,
    /// 对齐的精选 Emoji。
    pub(crate) emoji: &'static str,
    /// 所属分组。
    pub(crate) group: IconGroup,
    /// 24×24 viewBox 的 SVG path `d`。
    pub(crate) path: &'static str,
}

const COMMON: IconGroup = IconGroup::Common;
const CONTENT: IconGroup = IconGroup::ContentDev;
const VISUAL: IconGroup = IconGroup::Visual;
const LIFE: IconGroup = IconGroup::ArchiveLife;

/// 42 颗线性图标与 Emoji 目录（顺序与核心 `LINE_ICON_IDS` 一致）。
pub(crate) const ICON_ENTRIES: [IconEntry; 42] = [
    IconEntry { id: "folder", zh: "文件夹", keywords: "folder directory file", emoji: "📁", group: COMMON, path: "M2 7V5a2 2 0 0 1 2-2h5l3 3h8a2 2 0 0 1 2 2v11a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2z" },
    IconEntry { id: "star", zh: "星标", keywords: "star favorite rating", emoji: "⭐", group: COMMON, path: "M12 2l3 6.4 7 1-5 5 1.2 7-6.2-3.3-6.2 3.3L7 14.4l-5-5 7-1z" },
    IconEntry { id: "heart", zh: "爱心", keywords: "heart love favorite", emoji: "❤️", group: COMMON, path: "M12 21 3.5 12a5.6 5.6 0 0 1 8.5-7.2A5.6 5.6 0 0 1 20.5 12z" },
    IconEntry { id: "bookmark", zh: "书签", keywords: "bookmark save read later", emoji: "🔖", group: COMMON, path: "M5 21V5q0-2 2-2h10q2 0 2 2v16l-7-5z" },
    IconEntry { id: "bolt", zh: "闪电", keywords: "bolt lightning fast flash", emoji: "⚡", group: COMMON, path: "M14 2 4 14h7l-1 8 10-12h-7z" },
    IconEntry { id: "flag", zh: "旗帜", keywords: "flag report mark", emoji: "🚩", group: COMMON, path: "M5 22V4c5-5 9 4 15-1v12c-6 5-10-4-15 1" },
    IconEntry { id: "tag", zh: "标签", keywords: "tag label price", emoji: "🏷️", group: COMMON, path: "M3 3h9l10 10-9 9L3 12zM8 7a1 1 0 1 0 .01 2A1 1 0 0 0 8 7" },
    IconEntry { id: "book", zh: "书籍", keywords: "book library read study", emoji: "📚", group: CONTENT, path: "M12 6Q7 3 2 5v15q5-2 10 1 5-3 10-1V5q-5-2-10 1v15" },
    IconEntry { id: "file", zh: "文档", keywords: "file document page doc", emoji: "📄", group: CONTENT, path: "M5 3h9l5 5v13H5zM14 3v6h5M8 13h8m-8 4h6" },
    IconEntry { id: "note", zh: "笔记", keywords: "note notebook memo journal", emoji: "📓", group: CONTENT, path: "M6 3h13v18H6zM3 7h5m-5 5h5m-5 5h5m3-10h5" },
    IconEntry { id: "code", zh: "代码", keywords: "code dev program develop", emoji: "💻", group: CONTENT, path: "M7 6l-6 6 6 6m10-12 6 6-6 6M14 3l-4 18" },
    IconEntry { id: "terminal", zh: "终端", keywords: "terminal console shell cli", emoji: "🖥️", group: CONTENT, path: "M3 4h18v16H3zM7 9l3 3-3 3m6 0h4" },
    IconEntry { id: "database", zh: "数据库", keywords: "database sql storage data", emoji: "🗄️", group: CONTENT, path: "M3 6a9 3.5 0 1 0 18 0 9 3.5 0 1 0-18 0v12a9 3.5 0 0 0 18 0V6M3 12a9 3.5 0 0 0 18 0" },
    IconEntry { id: "cube", zh: "立方体", keywords: "cube box 3d package", emoji: "📦", group: CONTENT, path: "M12 2 3 7v10l9 5 9-5V7zM3 7l9 5 9-5m-9 5v10" },
    IconEntry { id: "layers", zh: "图层", keywords: "layers stack level", emoji: "🗂️", group: CONTENT, path: "M2 7l10-5 10 5-10 5zM2 12l10 5 10-5M2 17l10 5 10-5" },
    IconEntry { id: "monitor", zh: "屏幕", keywords: "monitor screen display desktop", emoji: "🖼️", group: CONTENT, path: "M3 4h18v13H3zM12 17v4m-5 0h10" },
    IconEntry { id: "phone", zh: "手机", keywords: "phone mobile device", emoji: "📱", group: CONTENT, path: "M8 2h8q2 0 2 2v16q0 2-2 2H8q-2 0-2-2V4q0-2 2-2M11 18h2" },
    IconEntry { id: "workflow", zh: "流程", keywords: "workflow flow process pipeline", emoji: "🔀", group: CONTENT, path: "M3 3h6v6H3zM15 15h6v6h-6zM6 9v6q0 3 3 3h6" },
    IconEntry { id: "gear", zh: "齿轮机械", keywords: "gear settings machine config", emoji: "⚙️", group: CONTENT, path: "M10 2h4l.6 2.8 2 .9 2.6-1.2 2 3.5-2 2v4l2 2-2 3.5-2.6-1.2-2 .9L14 22h-4l-.6-2.8-2-.9-2.6 1.2-2-3.5 2-2v-4l-2-2 2-3.5 2.6 1.2 2-.9zM15 12a3 3 0 1 1-6 0 3 3 0 1 1 6 0" },
    IconEntry { id: "chart", zh: "图表", keywords: "chart graph analytics statistics data", emoji: "📊", group: CONTENT, path: "M3 3v18h18M8 16v-5m5 5V5m5 11V8" },
    IconEntry { id: "link", zh: "链接", keywords: "link url chain hyperlink", emoji: "🔗", group: CONTENT, path: "M10 14l4-4M8 11l-3 3a4 4 0 0 0 6 6l3-3m-4-10 3-3a4 4 0 0 1 6 6l-3 3" },
    IconEntry { id: "camera", zh: "相机", keywords: "camera photo lens shoot", emoji: "📷", group: VISUAL, path: "M3 7h4l2-3h6l2 3h4q1 0 1 2v9q0 2-2 2H4q-2 0-2-2V9q0-2 1-2M16 13a4 4 0 1 1-8 0 4 4 0 1 1 8 0" },
    IconEntry { id: "image", zh: "图片", keywords: "image picture photo gallery", emoji: "🌄", group: VISUAL, path: "M3 3h18v18H3zM3 17l5-5 4 4 4-5 5 6M10 8a1.5 1.5 0 1 1-3 0 1.5 1.5 0 1 1 3 0" },
    IconEntry { id: "video", zh: "视频", keywords: "video movie film clip", emoji: "🎬", group: VISUAL, path: "M3 5h13v14H3zM16 10l6-4v12l-6-4" },
    IconEntry { id: "music", zh: "音乐", keywords: "music audio song sound", emoji: "🎵", group: VISUAL, path: "M9 18V5l12-2v13M9 18a3.5 3.5 0 1 1-7 0 3.5 3.5 0 1 1 7 0m12-2a3.5 3.5 0 1 1-7 0 3.5 3.5 0 1 1 7 0" },
    IconEntry { id: "pen", zh: "画笔", keywords: "pen draw design edit brush", emoji: "✏️", group: VISUAL, path: "M4 15 16 3q1-1 2 0l3 3q1 1 0 2L9 20l-7 2zM14 5l5 5M4 15l5 5" },
    IconEntry { id: "idea", zh: "灵感灯泡", keywords: "idea lightbulb inspiration brainstorm", emoji: "💡", group: VISUAL, path: "M9 17c0-4-4-4-4-9a7 7 0 0 1 14 0c0 5-4 5-4 9zM10 21h4" },
    IconEntry { id: "sparkle", zh: "闪耀", keywords: "sparkle magic shine star", emoji: "✨", group: VISUAL, path: "M10 3Q10 12 2 12q8 0 8 9 0-9 8-9-8 0-8-9M19 2v6m-3-3h6" },
    IconEntry { id: "archive", zh: "归档", keywords: "archive box store storage", emoji: "🗃️", group: LIFE, path: "M2 3h20v5H2zM4 8v13h16V8M10 12h4" },
    IconEntry { id: "inbox", zh: "收件箱", keywords: "inbox mail receive tray", emoji: "📥", group: LIFE, path: "M2 14 6 4h12l4 10v6H2zM2 14h6l2 3h4l2-3h6" },
    IconEntry { id: "calendar", zh: "日历", keywords: "calendar date schedule plan", emoji: "📅", group: LIFE, path: "M3 5h18v16H3zM7 2v6m10-6v6M3 10h18" },
    IconEntry { id: "clock", zh: "时钟", keywords: "clock time schedule watch", emoji: "🕒", group: LIFE, path: "M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0M12 6v6l4 2" },
    IconEntry { id: "check", zh: "勾选", keywords: "check done task complete", emoji: "✅", group: LIFE, path: "M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0M7 12l4 4 6-7" },
    IconEntry { id: "home", zh: "家", keywords: "home house family", emoji: "🏠", group: LIFE, path: "M2 11 12 2l10 9M5 9v12h5v-7h4v7h5V9" },
    IconEntry { id: "work", zh: "公文包", keywords: "work briefcase job office", emoji: "💼", group: LIFE, path: "M2 7h20v14H2zM8 7V3h8v4M2 12q10 4 20 0m-10 1v3" },
    IconEntry { id: "coffee", zh: "咖啡", keywords: "coffee cafe drink cup", emoji: "☕", group: LIFE, path: "M3 9h14v6q0 6-6 6H9q-6 0-6-6zM17 10h2a3 3 0 0 1 0 6h-2M6 3v2m4-3v3m4-2v2" },
    IconEntry { id: "leaf", zh: "叶子", keywords: "leaf nature plant green", emoji: "🍃", group: LIFE, path: "M4 18C-1 4 14 7 21 2c1 16-7 21-17 16zm-2 4 13-13" },
    IconEntry { id: "mountain", zh: "山峰", keywords: "mountain peak nature hike", emoji: "🏔️", group: LIFE, path: "M2 20 9 5l4 8 3-6 6 13zM6 12l3 2 2-3" },
    IconEntry { id: "sun", zh: "太阳", keywords: "sun light day weather", emoji: "☀️", group: LIFE, path: "M17 12a5 5 0 1 1-10 0 5 5 0 1 1 10 0M12 1v3m0 16v3M1 12h3m16 0h3M4 4l2 2m12 12 2 2M4 20l2-2M18 6l2-2" },
    IconEntry { id: "moon", zh: "月亮", keywords: "moon night dark weather", emoji: "🌙", group: LIFE, path: "M20 15A9 9 0 0 1 9 3a9.5 9.5 0 1 0 11 12z" },
    IconEntry { id: "pin", zh: "定位", keywords: "pin location map place", emoji: "📍", group: LIFE, path: "M12 22S4 15 4 10a8 8 0 1 1 16 0q0 5-8 12M15 10a3 3 0 1 1-6 0 3 3 0 1 1 6 0" },
    IconEntry { id: "globe", zh: "地球", keywords: "globe world earth web international", emoji: "🌍", group: LIFE, path: "M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0M2 12h20M12 2q-8 10 0 20 8-10 0-20" },
];

/// 按 ID 查目录项。
pub(crate) fn entry_by_id(id: &str) -> Option<&'static IconEntry> {
    ICON_ENTRIES.iter().find(|entry| entry.id == id)
}

/// 判断线性图标 ID 是否在目录内。
pub(crate) fn is_catalog_line_icon(id: &str) -> bool {
    entry_by_id(id).is_some()
}

/// 中英双语实时搜索并分组：空查询按四组展示，非空查询合并为「搜索结果」。
pub(crate) fn grouped_entries(query: &str) -> Vec<(IconGroup, Vec<&'static IconEntry>)> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return IconGroup::ORDERED
            .iter()
            .map(|group| {
                (
                    *group,
                    ICON_ENTRIES
                        .iter()
                        .filter(|entry| entry.group == *group)
                        .collect(),
                )
            })
            .collect();
    }
    let matches: Vec<&'static IconEntry> = ICON_ENTRIES
        .iter()
        .filter(|entry| entry_matches(entry, &q))
        .collect();
    if matches.is_empty() {
        Vec::new()
    } else {
        vec![(IconGroup::Search, matches)]
    }
}

fn entry_matches(entry: &IconEntry, q: &str) -> bool {
    entry.id.contains(q)
        || entry.zh.contains(q)
        || entry.keywords.contains(q)
        || entry.emoji.to_lowercase().contains(q)
}

/// 浮层宽度下每行可放下的图标列数（32px 格子 + 间距，范围 4..=7）。
pub(crate) fn grid_columns(content_width: f32) -> usize {
    ((content_width.max(0.0) / 36.0).floor() as usize).clamp(4, 7)
}

/// 生成指定尺寸的 1.5px 描边线性图标 SVG（字节可直接交给 `gpui_kit::component::Icon::data`）。
pub(crate) fn line_svg(icon_id: &str, size_px: f32) -> Option<Vec<u8>> {
    let entry = entry_by_id(icon_id)?;
    let size = size_px.max(8.0);
    let stroke = 1.5 * 24.0 / size;
    Some(
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{size}" height="{size}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="{stroke:.3}" stroke-linecap="round" stroke-linejoin="round"><path d="{}"/></svg>"#,
            entry.path
        )
        .into_bytes(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use fullfold_core::LINE_ICON_IDS;

    #[test]
    fn catalog_ids_match_core_whitelist_in_order() {
        let ids: Vec<&str> = ICON_ENTRIES.iter().map(|e| e.id).collect();
        assert_eq!(ids, LINE_ICON_IDS.to_vec());
        for entry in ICON_ENTRIES {
            assert!(fullfold_core::is_valid_emoji(entry.emoji), "{} 的 Emoji 非法", entry.id);
            assert!(!entry.zh.is_empty() && !entry.keywords.is_empty());
        }
    }

    #[test]
    fn search_is_bilingual_and_grouped() {
        let all = grouped_entries("");
        assert_eq!(all.len(), 4);
        assert_eq!(all.iter().map(|(_, v)| v.len()).sum::<usize>(), 42);
        // 中文搜索
        let zh = grouped_entries("视频");
        assert_eq!(zh.len(), 1);
        assert_eq!(zh[0].0, IconGroup::Search);
        assert_eq!(zh[0].1[0].id, "video");
        // 英文搜索（大小写不敏感）
        let en = grouped_entries("  CAMERA ");
        assert_eq!(en[0].1[0].id, "camera");
        // 关键词搜索
        let kw = grouped_entries("briefcase");
        assert_eq!(kw[0].1[0].id, "work");
        // Emoji 搜索
        let em = grouped_entries("🎬");
        assert_eq!(em[0].1[0].id, "video");
        // 无结果
        assert!(grouped_entries("zzzz-no-match").is_empty());
    }

    #[test]
    fn line_svg_uses_constant_1_5px_stroke_and_grid_columns_adapt() {
        for size in [14.0, 16.0, 18.0, 30.0] {
            let svg = String::from_utf8(line_svg("folder", size).unwrap()).unwrap();
            let expected = 1.5 * 24.0 / size;
            assert!(svg.contains(&format!("stroke-width=\"{expected:.3}\"")), "{svg}");
            assert!(svg.contains("viewBox=\"0 0 24 24\""));
        }
        assert!(line_svg("hash", 18.0).is_none(), "默认 # 不在自定义目录");
        assert_eq!(grid_columns(264.0), 7);
        assert_eq!(grid_columns(196.0), 5);
        assert_eq!(grid_columns(10.0), 4);
    }
}
