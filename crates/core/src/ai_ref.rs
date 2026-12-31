//! 「复制给 Agent」引用文本的唯一格式真相源（桌面端与测试共用）。
//!
//! 引用采用「短引用 + 真实可读路径 + CLI 线索」双保险：没装 Skill 的 AI 可直接按
//! 路径读取原文件，装了 Skill 的 AI 可顺着 ID 调用 `fullfold-cli` 读写元数据。
//! 所有输出均为纯函数，不触碰磁盘；非默认图库会自动追加 `--library "<绝对路径>"`，
//! 避免多库场景查错库。

use std::path::{Path, PathBuf};

use crate::api::QuarantineReason;

/// 生成引用时的图库信息。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AiLibraryRef {
    /// 图库根目录绝对路径。
    pub root: PathBuf,
    /// 是否为默认图库（默认图库省略 `--library`，其余一律显式指定）。
    pub is_default: bool,
}

impl AiLibraryRef {
    /// 构造图库引用信息。
    pub fn new(root: impl Into<PathBuf>, is_default: bool) -> Self {
        Self {
            root: root.into(),
            is_default,
        }
    }
}

/// 内部条目类型（与 `ItemKind` 对齐的最小枚举）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AiItemKind {
    /// 图片素材。
    Image,
    /// 网页剪藏 / 文章。
    Article,
    /// 视频条目。
    Video,
}

/// 单个内部条目的引用输入。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AiItemRef {
    /// 条目 ID（`cap_…`）。
    pub id: String,
    /// 标题。
    pub title: String,
    /// 条目类型。
    pub kind: AiItemKind,
    /// 标签（小写，不含 `#`）。
    pub tags: Vec<String>,
    /// 划词高亮 / 批注条数。
    pub highlight_count: usize,
    /// 来源链接。
    pub source_url: Option<String>,
    /// 添加时间（Unix 毫秒，用于推导规范目录）。
    pub added_at_ms: i64,
    /// 原文件扩展名（不含点）。
    pub ext: String,
    /// 条目当前位于回收站（路径改走 `.fullfold/trash/<id>`）。
    pub trashed: bool,
    /// 文章公开内容无法安全解析时的隔离原因；隔离时绝不输出原始 `content.md` 路径。
    pub quarantine: Option<QuarantineReason>,
}

/// 外部只读图库来源。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AiReadOnlySource {
    /// Quiet 笔记库。
    Quiet,
    /// Obsidian 库。
    Obsidian,
    /// 本机任意文件夹。
    Folder,
    /// Eagle 图库。
    Eagle,
    /// Apple / iCloud 照片。
    ApplePhotos,
}

impl AiReadOnlySource {
    /// 引用文本里的来源标签。
    pub const fn label(self) -> &'static str {
        match self {
            Self::Quiet => "Quiet",
            Self::Obsidian => "Obsidian",
            Self::Folder => "本机文件夹",
            Self::Eagle => "Eagle",
            Self::ApplePhotos => "Apple 照片",
        }
    }

    /// 是否由系统照片图库管理（没有普通磁盘路径）。
    pub const fn is_apple_photos(self) -> bool {
        matches!(self, Self::ApplePhotos)
    }
}

/// 外部只读图片引用输入。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AiReadOnlyImageRef {
    /// 只读来源类型。
    pub source: AiReadOnlySource,
    /// 仓库 / 图库显示名。
    pub repo_name: Option<String>,
    /// 图片文件名。
    pub name: String,
    /// 真实可读的只读文件路径；Apple 照片为 `None`。
    pub path: Option<PathBuf>,
    /// 外部源内部标识（如 Apple 照片 localIdentifier）。
    pub source_id: Option<String>,
}

/// 双引号安全转义：路径 / 含空格与特殊字符的参数放进双引号，转义 `$`、反引号、引号与
/// 会与双引号语法冲突的反斜杠；普通路径反斜杠保持原样（兼容 Windows 路径），尾随反斜杠
/// 或紧邻引号/反斜杠的反斜杠成对转义，避免 `\"` 吞掉结束引号。
pub fn quote_arg(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    let mut chars = value.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' | '$' | '`' => {
                out.push('\\');
                out.push(ch);
            }
            '\\' => {
                let next = chars.peek().copied();
                if matches!(next, None | Some('"' | '\\' | '$' | '`')) {
                    out.push('\\');
                    out.push('\\');
                } else {
                    out.push('\\');
                }
            }
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// 单个命令行参数：安全字符（含中文等 Unicode 字母数字）不额外加引号，否则双引号转义。
pub fn shell_arg(value: &str) -> String {
    if !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '#'))
    {
        return value.to_string();
    }
    quote_arg(value)
}

/// 单行化用户可见文本：折叠换行 / 制表符，避免破坏引用格式。
fn one_line(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut last_space = false;
    for ch in value.chars() {
        let ch = if ch.is_control() { ' ' } else { ch };
        if ch == ' ' {
            if !last_space && !out.is_empty() {
                out.push(' ');
            }
            last_space = true;
        } else {
            out.push(ch);
            last_space = false;
        }
    }
    out.trim().to_string()
}

/// 非默认图库的 CLI 前缀：`fullfold-cli ` 或 `fullfold-cli --library "<根路径>" `。
pub fn cli_prefix(library: &AiLibraryRef) -> String {
    if library.is_default {
        "fullfold-cli ".to_string()
    } else {
        format!(
            "fullfold-cli --library {} ",
            quote_arg(&library.root.display().to_string())
        )
    }
}

/// Unix 毫秒 → UTC `(年, 月)`，纯整数算法（不依赖 chrono，wasm 与桌面端共用）。
fn utc_year_month(added_at_ms: i64) -> (i64, u32) {
    // 与 chrono `DateTime::from_timestamp_millis` 越界回退 epoch 的行为保持一致。
    if !(-8_210_266_876_799_999..=8_210_266_876_799_999).contains(&added_at_ms) {
        return (1970, 1);
    }
    let days = added_at_ms.div_euclid(1000).div_euclid(86_400);
    // Howard Hinnant civil_from_days 算法：无时区/闰年特判。
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (if month <= 2 { y + 1 } else { y }, month as u32)
}

/// 条目规范目录：`<根>/YYYY/YYYY-MM/<id>`；回收站条目位于 `<meta>/trash/<id>`。
pub fn item_dir_path(library: &AiLibraryRef, added_at_ms: i64, id: &str, trashed: bool) -> PathBuf {
    if trashed {
        return crate::meta_dir(&library.root).join("trash").join(id);
    }
    let (year, month) = utc_year_month(added_at_ms);
    library
        .root
        .join(format!("{year:04}"))
        .join(format!("{year:04}-{month:02}"))
        .join(id)
}

/// 条目的原件路径：图片 / 视频为 `files/original.<ext>`，文章为 `files/content.md`。
pub fn item_file_path(item: &AiItemRef, library: &AiLibraryRef) -> PathBuf {
    let dir = item_dir_path(library, item.added_at_ms, &item.id, item.trashed);
    let files = dir.join("files");
    match item.kind {
        AiItemKind::Article => files.join("content.md"),
        AiItemKind::Image | AiItemKind::Video => {
            let ext = item.ext.trim().trim_start_matches('.').to_ascii_lowercase();
            if ext.is_empty() {
                files.join("original")
            } else {
                files.join(format!("original.{ext}"))
            }
        }
    }
}

/// 从 URL 提取站点域名（去掉协议、路径、端口与 `www.`，供剪藏引用展示）。
pub fn url_site(url: &str) -> Option<String> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return None;
    }
    let rest = trimmed.split_once("://").map(|(_, r)| r).unwrap_or(trimmed);
    let authority = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .trim();
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    let host = authority.split(':').next().unwrap_or("").trim();
    let host = host.trim_start_matches("www.").trim_end_matches('.');
    if host.is_empty() || host.contains(char::is_whitespace) {
        None
    } else {
        Some(host.to_string())
    }
}

fn tag_suffix(tags: &[String]) -> String {
    let rendered: Vec<String> = tags
        .iter()
        .map(|tag| one_line(tag))
        .filter(|tag| !tag.is_empty())
        .map(|tag| {
            if tag.starts_with('#') {
                tag
            } else {
                format!("#{tag}")
            }
        })
        .collect();
    if rendered.is_empty() {
        String::new()
    } else {
        format!("（{}）", rendered.join(" "))
    }
}

fn clip_meta_suffix(highlight_count: usize, source_url: Option<&str>) -> String {
    let mut parts: Vec<String> = Vec::new();
    if highlight_count > 0 {
        parts.push(format!("含 {highlight_count} 条高亮批注"));
    }
    if let Some(site) = source_url.and_then(url_site) {
        parts.push(site);
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("（{}）", parts.join(" · "))
    }
}

fn quarantine_reason_label(reason: QuarantineReason) -> &'static str {
    match reason {
        QuarantineReason::BudgetExhausted => "budget_exhausted（解析预算耗尽，无法确认内容安全）",
        QuarantineReason::OpaqueEncoding => "opaque_encoding（编码层数超过上限，无法安全解析）",
        QuarantineReason::UnresolvedSensitiveStructure => {
            "unresolved_sensitive_structure（含无法确认安全的敏感结构）"
        }
    }
}

/// 单个内部条目（图片 / 剪藏 / 视频）的 AI 引用文本。
pub fn item_reference(library: &AiLibraryRef, item: &AiItemRef) -> String {
    let prefix = cli_prefix(library);
    let title = one_line(&item.title);
    let id = item.id.trim();
    let path = item_file_path(item, library).display().to_string();
    match item.kind {
        AiItemKind::Article if item.quarantine.is_some() => {
            let reason = item.quarantine.unwrap_or(QuarantineReason::BudgetExhausted);
            let mut lines = vec![format!(
                "[Fullfold 剪藏] {title}{}",
                clip_meta_suffix(item.highlight_count, item.source_url.as_deref())
            )];
            lines.push("状态: 已隔离".to_string());
            lines.push(format!("原因: {}", quarantine_reason_label(reason)));
            lines.push(format!("ID: {id}"));
            if let Some(url) = item
                .source_url
                .as_deref()
                .map(str::trim)
                .filter(|url| !url.is_empty())
            {
                lines.push(format!("来源: {}", one_line(url)));
            }
            lines.push(
                "提示: 旧剪藏含无法安全解析内容已隔离，请重新剪藏该页面，原件保留未改".to_string(),
            );
            lines.join("\n")
        }
        AiItemKind::Article => format!(
            "[Fullfold 剪藏] {title}{}\n正文: {path}\nID: {id}（可用 {prefix}read {id} --json 读取全文与全部批注）",
            clip_meta_suffix(item.highlight_count, item.source_url.as_deref())
        ),
        AiItemKind::Image => format!(
            "[Fullfold 图片] {title}{}\n路径: {path}\nID: {id}（可用 {prefix}read {id} --json 查看完整信息与批注）",
            tag_suffix(&item.tags)
        ),
        AiItemKind::Video => format!(
            "[Fullfold 视频] {title}{}\n路径: {path}\nID: {id}（可用 {prefix}read {id} --json 查看完整信息与批注）",
            tag_suffix(&item.tags)
        ),
    }
}

/// 多条目引用：每条紧凑成块，块间空行分隔；结果保持输入顺序。
pub fn items_reference(library: &AiLibraryRef, items: &[AiItemRef]) -> String {
    items
        .iter()
        .map(|item| item_reference(library, item))
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// 文件夹引用：固定用 `--folder-id`，同名文件夹不会查串。
pub fn folder_reference(
    library: &AiLibraryRef,
    folder_id: &str,
    folder_name: &str,
    item_count: usize,
) -> String {
    let prefix = cli_prefix(library);
    format!(
        "[Fullfold 文件夹] {}（{item_count} 项）\n查询: {prefix}list --folder-id {} --json",
        one_line(folder_name),
        folder_id.trim()
    )
}

/// 标签引用：命令行参数含特殊字符时自动安全转义。
pub fn tag_reference(library: &AiLibraryRef, tag_name: &str, item_count: usize) -> String {
    let prefix = cli_prefix(library);
    let name = one_line(tag_name);
    format!(
        "[Fullfold 标签] #{name}（{item_count} 项）\n查询: {prefix}list --tag {} --json",
        shell_arg(&name)
    )
}

/// 外部只读图库图片引用：只复制真实只读路径与来源说明，绝不暴露 CLI 写入线索。
pub fn read_only_image_reference(image: &AiReadOnlyImageRef) -> String {
    let source = image.source.label();
    let name = one_line(&image.name);
    let repo = image
        .repo_name
        .as_deref()
        .map(one_line)
        .filter(|name| !name.is_empty());
    let source_line = match (image.source.is_apple_photos(), repo) {
        (true, Some(repo)) => format!(
            "来源: {source}「{repo}」（系统照片图库只读；Fullfold 不会修改原图）"
        ),
        (true, None) => {
            "来源: Apple 照片（系统照片图库只读；Fullfold 不会修改原图）".to_string()
        }
        (false, Some(repo)) => {
            format!("来源: {source} 只读图库「{repo}」（仅只读访问；Fullfold 不会修改原文件）")
        }
        (false, None) => {
            format!("来源: {source} 只读图库（仅只读访问；Fullfold 不会修改原文件）")
        }
    };
    let mut lines = vec![format!("[Fullfold 只读图片 · {source}] {name}")];
    match &image.path {
        Some(path) => lines.push(format!("路径: {}", path.display())),
        None => {
            if let Some(source_id) = image.source_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                lines.push(format!("资源 ID: {}", one_line(source_id)));
            }
            lines.push("说明: 该资源由系统照片图库管理，没有可直接读取的普通磁盘路径".to_string());
        }
    }
    lines.push(source_line);
    lines.join("\n")
}

/// 拼接条目所在目录的真实绝对路径（外部只读来源 `root.join(rel)`）。
pub fn external_file_path(root: &Path, rel: &str) -> PathBuf {
    root.join(rel)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slash(text: &str) -> String {
        text.replace('\\', "/")
    }

    fn image(id: &str, title: &str, tags: &[&str]) -> AiItemRef {
        AiItemRef {
            id: id.into(),
            title: title.into(),
            kind: AiItemKind::Image,
            tags: tags.iter().map(|t| t.to_string()).collect(),
            highlight_count: 0,
            source_url: None,
            added_at_ms: 1_766_000_000_000,
            ext: "jpg".into(),
            trashed: false,
            quarantine: None,
        }
    }

    #[test]
    fn image_and_multi_reference_follow_fixed_format() {
        let lib = AiLibraryRef::new("/Users/alice/Pictures/灵感图库", true);
        let text = item_reference(&lib, &image("cap_1", "钴蓝窗景", &["极简", "建筑"]));
        assert!(text.starts_with("[Fullfold 图片] 钴蓝窗景（#极简 #建筑）\n路径: "));
        assert!(slash(&text).contains("/cap_1/files/original.jpg"));
        assert!(text.ends_with("ID: cap_1（可用 fullfold-cli read cap_1 --json 查看完整信息与批注）"));
        let multi = items_reference(&lib, &[image("cap_1", "一", &[]), image("cap_2", "二", &[]), image("cap_3", "三", &[])]);
        assert_eq!(multi.matches("[Fullfold 图片]").count(), 3);
        assert_eq!(multi.split("\n\n").count(), 3);
    }

    #[test]
    fn non_default_library_adds_quoted_library_flag_everywhere() {
        let lib = AiLibraryRef::new("/Users/alice/Pictures/项目 图库", false);
        let image = item_reference(&lib, &image("cap_1", "图", &[]));
        assert!(image.contains("可用 fullfold-cli --library \"/Users/alice/Pictures/项目 图库\" read cap_1 --json"));
        let folder = folder_reference(&lib, "fld_1", "参考", 2);
        assert!(folder.contains("查询: fullfold-cli --library \"/Users/alice/Pictures/项目 图库\" list --folder-id fld_1 --json"));
        let tag = tag_reference(&lib, "极简 风", 5);
        assert!(tag.contains("--tag \"极简 风\""));
    }

    #[test]
    fn clip_reference_reports_highlights_and_site() {
        let lib = AiLibraryRef::new("/Users/alice/Pictures/灵感图库", true);
        let mut clip = image("cap_2", "变速箱可靠性试验", &[]);
        clip.kind = AiItemKind::Article;
        clip.ext = "md".into();
        clip.highlight_count = 4;
        clip.source_url = Some("https://data.nlr.gov/report?id=1".into());
        let text = item_reference(&lib, &clip);
        assert!(text.starts_with("[Fullfold 剪藏] 变速箱可靠性试验（含 4 条高亮批注 · data.nlr.gov）\n正文: "));
        assert!(slash(&text).contains("/cap_2/files/content.md"));
        assert!(text.contains("读取全文与全部批注"));
    }

    #[test]
    fn readonly_reference_has_real_path_or_apple_source() {
        let quiet = AiReadOnlyImageRef {
            source: AiReadOnlySource::Quiet,
            repo_name: Some("我的笔记".into()),
            name: "图 .png".into(),
            path: Some(PathBuf::from("/Users/alice/docs/.assets/a.png")),
            source_id: None,
        };
        let text = read_only_image_reference(&quiet);
        assert!(text.contains("[Fullfold 只读图片 · Quiet] 图 .png"));
        assert!(text.contains("路径: /Users/alice/docs/.assets/a.png"));
        assert!(text.contains("只读"));
        assert!(!text.contains("fullfold-cli"));
        let apple = AiReadOnlyImageRef {
            source: AiReadOnlySource::ApplePhotos,
            repo_name: None,
            name: "IMG_0001.HEIC".into(),
            path: None,
            source_id: Some("UUID/L0/001".into()),
        };
        let text = read_only_image_reference(&apple);
        assert!(text.contains("资源 ID: UUID/L0/001"));
        assert!(text.contains("Apple 照片"));
        assert!(!text.contains("fullfold-cli"));
    }

    #[test]
    fn escaping_and_line_sanitizing() {
        assert_eq!(quote_arg("a b\"c$d"), "\"a b\\\"c\\$d\"");
        assert_eq!(quote_arg("C:\\dir\\"), "\"C:\\dir\\\\\"");
        assert_eq!(quote_arg(r#"a\"b"#), r#""a\\\"b""#);
        assert_eq!(quote_arg("a\\\\b"), r#""a\\\b""#);
        assert_eq!(shell_arg("极简"), "极简");
        assert_eq!(shell_arg("a b"), "\"a b\"");
        let mut item = image("cap_1", "第一行\n第二行", &[]);
        item.title = "第一行\n第二行".into();
        let text = item_reference(&AiLibraryRef::new("/lib", true), &item);
        assert!(text.starts_with("[Fullfold 图片] 第一行 第二行\n"));
        assert!(slash(&text).contains("路径: /lib/"));
        assert_eq!(url_site("https://www.example.com:8443/a/b"), Some("example.com".into()));
        assert_eq!(url_site("not a url"), None);
    }

    #[test]
    fn quarantined_clip_reference_hides_raw_path_and_guides_recapture() {
        let lib = AiLibraryRef::new("/Users/alice/Pictures/灵感图库", true);
        let mut clip = image("cap_9", "隔离旧剪藏", &[]);
        clip.kind = AiItemKind::Article;
        clip.ext = "md".into();
        clip.source_url =
            Some("https://www.xiaohongshu.com/explore/6b2a736d000000000902d745".into());
        clip.quarantine = Some(QuarantineReason::OpaqueEncoding);
        let text = item_reference(&lib, &clip);
        assert!(text.contains("隔离旧剪藏"), "{text}");
        assert!(text.contains("ID: cap_9"), "{text}");
        assert!(text.contains("已隔离"), "{text}");
        assert!(text.contains("opaque_encoding"), "{text}");
        assert!(
            text.contains("来源: https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"),
            "{text}"
        );
        assert!(
            text.contains("旧剪藏含无法安全解析内容已隔离，请重新剪藏该页面，原件保留未改"),
            "{text}"
        );
        assert!(!text.contains("files/content.md"), "{text}");
        assert!(!text.contains("正文: "), "{text}");
        assert!(!text.contains("fullfold-cli read"), "{text}");
    }

    #[test]
    fn item_dir_path_uses_utc_calendar_without_chrono_dependency() {
        assert_eq!(utc_year_month(0), (1970, 1));
        assert_eq!(utc_year_month(-1), (1969, 12));
        assert_eq!(utc_year_month(1_798_029_296_000), (2026, 12));
        assert_eq!(utc_year_month(1_709_251_199_999), (2024, 2));
        assert_eq!(utc_year_month(i64::MAX), (1970, 1));
        let lib = AiLibraryRef::new("/lib", true);
        let dir = item_dir_path(&lib, 1_704_067_200_000, "cap_1", false);
        assert!(slash(&dir.display().to_string()).ends_with("/lib/2024/2024-01/cap_1"));
    }
}
