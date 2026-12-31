//! 整库无锁定导出：公开选项/结果类型与跨平台文件名、Markdown 可读层纯函数。

use serde::{Deserialize, Serialize};

use crate::api::{Highlight, ImageNote, VideoNote};
use crate::model::ItemJson;
use crate::folder_import::{MigrationIssue, ScanFolderLine};

/// 导出包清单 schema（与 `sync_manifest::EXPORT_SCHEMA` 一致）。
pub const LIBRARY_EXPORT_SCHEMA: &str = crate::sync_manifest::EXPORT_SCHEMA;
/// 导出包顶层目录说明文件名。
pub const EXPORT_README_NAME: &str = "README.md";
/// 导出包原始无损层目录名。
pub const EXPORT_LIBRARY_DIR: &str = "library";
/// 导出包 Markdown 可读层目录名。
pub const EXPORT_MARKDOWN_DIR: &str = "markdown";

/// 整库无锁定导出选项。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryExportOptions {
    /// 是否生成通用可读 Markdown 层（默认开）。
    pub markdown: bool,
    /// 是否脱敏去掉本机绝对 `source_path` 与 `quiet_doc` 本地指针（默认开）。
    pub redact_local_paths: bool,
    /// 是否额外生成同级 ZIP 压缩包（默认关）。
    pub zip: bool,
}

impl Default for LibraryExportOptions {
    fn default() -> Self {
        Self {
            markdown: true,
            redact_local_paths: true,
            zip: false,
        }
    }
}

/// 整库导出预检结果（用于界面显示预计文件数与磁盘空间）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExportScan {
    /// 各主文件夹条目数（含根目录行）。
    pub folders: Vec<ScanFolderLine>,
    /// 活跃条目数。
    pub items: usize,
    /// 预计写出的文件总数（原始文件 + 脱敏 item.json + Markdown）。
    pub total_files: usize,
    /// 预计写出的字节数。
    pub total_bytes: u64,
    /// 预检发现的问题详情。
    pub issues: Vec<MigrationIssue>,
    /// 目标卷可用空间（字节）。
    pub free_bytes: Option<u64>,
    /// 预计所需空间（字节）。
    pub required_bytes: u64,
    /// 目标磁盘空间不足。
    pub insufficient_space: bool,
}

/// 整库导出结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LibraryExportReport {
    /// 实际落盘的导出包目录（目标非空时会自动在其下新建唯一子目录）。
    pub output_dir: std::path::PathBuf,
    /// 可选 ZIP 压缩包路径。
    pub zip_path: Option<std::path::PathBuf>,
    /// 导出的活跃条目数。
    pub items: usize,
    /// 导出包内文件总数（含 manifest / checksums / README）。
    pub files: usize,
    /// 导出包内文件总字节数。
    pub bytes: u64,
    /// 生成的 Markdown 文件数。
    pub markdown_files: usize,
    /// 已写出 `checksums.sha256`（清单与文件一一对应）。
    pub checksums_written: bool,
    /// 是否被用户取消（取消时临时目录已清理，不留下半成品）。
    pub canceled: bool,
    /// 耗时毫秒。
    pub elapsed_ms: u64,
    /// 导出过程中的问题明细（损坏条目等）。
    pub issues: Vec<MigrationIssue>,
    /// 因旧剪藏含无法安全解析内容而被隔离的条目数（需重新剪藏）。
    pub quarantined_items: usize,
}

/// 跨平台非法文件名字符集合清洗：保留可读文字，替换非法字符并去掉尾随点/空格。
///
/// `max_chars` 按字符数截断（中文按 1 字计），用于控制 Windows 260 路径长度。
pub fn sanitize_path_segment(input: &str, fallback: &str, max_chars: usize) -> String {
    let mut cleaned = String::with_capacity(input.len());
    for ch in input.chars() {
        if ch.is_control() || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
            cleaned.push(' ');
        } else {
            cleaned.push(ch);
        }
    }
    let mut collapsed = String::with_capacity(cleaned.len());
    let mut last_space = false;
    for ch in cleaned.chars() {
        if ch.is_whitespace() {
            if !last_space {
                collapsed.push(' ');
                last_space = true;
            }
        } else {
            collapsed.push(ch);
            last_space = false;
        }
    }
    let limit = max_chars.max(1);
    let mut out: String = collapsed
        .trim()
        .trim_end_matches(['.', ' '])
        .chars()
        .take(limit)
        .collect();
    out = out.trim().trim_end_matches(['.', ' ']).to_string();
    if out.is_empty() {
        out = fallback.to_string();
    }
    if is_reserved_windows_name(&out) {
        out.push_str("-x");
    }
    out
}

/// Windows 保留设备名（不区分大小写，带任意扩展名也拒绝）。
pub fn is_reserved_windows_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim().to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL"
            | "COM1" | "COM2" | "COM3" | "COM4" | "COM5" | "COM6" | "COM7" | "COM8" | "COM9"
            | "LPT1" | "LPT2" | "LPT3" | "LPT4" | "LPT5" | "LPT6" | "LPT7" | "LPT8" | "LPT9"
    )
}

/// 条目 ID 的安全短指纹（取末尾 8 位 ASCII 字母数字，不足则全取）。
pub fn short_id8(id: &str) -> String {
    let cleaned: String = id
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase();
    let start = cleaned.len().saturating_sub(8);
    if cleaned.is_empty() {
        "item".to_string()
    } else {
        cleaned[start..].to_string()
    }
}

/// 计算从导出包内某目录到某个文件的相对 Markdown 链接（统一 `/` 分隔，自动转义）。
///
/// `from_rel_dir` 为相对导出根的目录（例如 `markdown/旅行`），`to_rel_path` 为目标文件
/// 相对导出根路径（例如 `library/2026/2026-12/cap_x/files/original.jpg`）。
pub fn relative_markdown_link(from_rel_dir: &str, to_rel_path: &str) -> String {
    let from: Vec<&str> = from_rel_dir
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    let to: Vec<&str> = to_rel_path
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    let mut common = 0usize;
    while common < from.len() && common + 1 < to.len() && from[common] == to[common] {
        common += 1;
    }
    let mut parts: Vec<String> = Vec::new();
    for _ in common..from.len() {
        parts.push("..".to_string());
    }
    for part in &to[common..] {
        parts.push((*part).to_string());
    }
    encode_markdown_target(&parts.join("/"))
}

fn encode_markdown_target(path: &str) -> String {
    let mut out = String::with_capacity(path.len() + 8);
    for ch in path.chars() {
        match ch {
            '%' => out.push_str("%25"),
            ' ' => out.push_str("%20"),
            '(' => out.push_str("%28"),
            ')' => out.push_str("%29"),
            '#' => out.push_str("%23"),
            '?' => out.push_str("%3F"),
            '<' => out.push_str("%3C"),
            '>' => out.push_str("%3E"),
            '[' => out.push_str("%5B"),
            ']' => out.push_str("%5D"),
            _ => out.push(ch),
        }
    }
    out
}

/// 把正文 Markdown 里的条目内相对资源引用（`files/...`）重写为指向导出 `library/` 的相对链接。
pub fn rewrite_body_links(body: &str, link_prefix_to_item_dir: &str) -> String {
    // link_prefix_to_item_dir 形如 "../../library/2026/2026-12/cap_x"，已含转义。
    let prefix = link_prefix_to_item_dir.trim_end_matches('/');
    let replacements = [
        ("](files/", format!("]({prefix}/files/")),
        ("](./files/", format!("](./{prefix}/files/")),
        ("](<files/", format!("](<{prefix}/files/")),
        ("src=\"files/", format!("src=\"{prefix}/files/")),
        ("src='files/", format!("src='{prefix}/files/")),
        ("src=\"./files/", format!("src=\"{prefix}/files/")),
        ("src='./files/", format!("src='{prefix}/files/")),
    ];
    let mut out = body.to_string();
    for (needle, replacement) in replacements {
        out = out.replace(needle, &replacement);
    }
    out
}

/// 可读 Markdown 层所需的外部链接信息（避免渲染函数直接碰文件系统）。
pub(crate) struct MarkdownLinks {
    /// 条目导出目录相对导出根的路径（如 `library/2026/2026-12/cap_x`）。
    pub item_dir_rel: String,
    /// 原始无损原件相对路径（如 `files/original.jpg`），图片条目主图。
    pub primary_media: Option<String>,
    /// 正文中引用的封面相对路径（如有）。
    pub cover: Option<String>,
    /// 视频封面相对路径（如有）。
    pub video_poster: Option<String>,
    /// 视频播放文件相对路径（如有）。
    pub video_file: Option<String>,
}

/// 渲染单个条目的通用可读 Markdown：保留正文、备注、全部高亮与批注以及媒体标注。
pub(crate) fn render_markdown_document(
    item: &ItemJson,
    body_markdown: Option<&str>,
    links: &MarkdownLinks,
    from_rel_dir: &str,
) -> String {
    let mut out = String::new();
    let title = item.title.trim();
    out.push_str("# ");
    out.push_str(if title.is_empty() { "未命名" } else { title });
    out.push_str("\n\n");
    out.push_str(&format!("- 类型：{}\n", kind_label(item.kind)));
    out.push_str(&format!("- 添加时间：{}\n", item.added_at));
    if let Some(url) = item.source_url.as_deref().filter(|url| !url.trim().is_empty()) {
        out.push_str(&format!("- 来源：<{url}>\n"));
    }
    if let Some(author) = item.author.as_deref().filter(|author| !author.trim().is_empty()) {
        out.push_str(&format!("- 作者：{author}\n"));
    }
    if let Some(date) = item.published_at.as_deref().filter(|date| !date.trim().is_empty()) {
        out.push_str(&format!("- 发布时间：{date}\n"));
    }
    if !item.tags.is_empty() {
        out.push_str(&format!("- 标签：{}\n", item.tags.join("、")));
    }
    if item.rating > 0 {
        out.push_str(&format!("- 评分：{}/5\n", item.rating.min(5)));
    }
    out.push('\n');

    let mut media_inserted = false;
    if let Some(cover) = links.cover.as_deref() {
        if !cover.is_empty() {
            let target = relative_markdown_link(
                from_rel_dir,
                &format!("{}/{}", links.item_dir_rel, cover),
            );
            out.push_str(&format!("![封面]({target})\n\n"));
            media_inserted = true;
        }
    }
    if let Some(body) = body_markdown {
        let prefix = relative_markdown_link(from_rel_dir, &format!("{}/__placeholder__", links.item_dir_rel));
        let prefix = prefix.trim_end_matches("/__placeholder__").to_string();
        let rewritten = rewrite_body_links(body.trim_end(), &prefix);
        if !rewritten.trim().is_empty() {
            out.push_str(&rewritten);
            out.push_str("\n\n");
            media_inserted = true;
        }
    }
    if !media_inserted {
        if let Some(primary) = links.primary_media.as_deref() {
            let target = relative_markdown_link(
                from_rel_dir,
                &format!("{}/{}", links.item_dir_rel, primary),
            );
            if item.kind == crate::api::ItemKind::Video {
                if let Some(poster) = links.video_poster.as_deref() {
                    let poster_target = relative_markdown_link(
                        from_rel_dir,
                        &format!("{}/{}", links.item_dir_rel, poster),
                    );
                    out.push_str(&format!("![视频封面]({poster_target})\n\n"));
                }
                out.push_str(&format!("[视频原件]({target})\n\n"));
            } else {
                out.push_str(&format!("![{}]({target})\n\n", if title.is_empty() { "图片" } else { title }));
            }
        }
    } else if item.kind == crate::api::ItemKind::Video {
        if let Some(video) = links.video_file.as_deref() {
            let target = relative_markdown_link(
                from_rel_dir,
                &format!("{}/{}", links.item_dir_rel, video),
            );
            out.push_str(&format!("[视频原件]({target})\n\n"));
        }
    }

    if !item.note.trim().is_empty() {
        out.push_str("## 备注\n\n");
        out.push_str(item.note.trim());
        out.push_str("\n\n");
    }
    if !item.highlights.is_empty() {
        out.push_str("## 高亮与批注\n\n");
        for hl in &item.highlights {
            out.push_str(&highlight_markdown(hl));
        }
        out.push('\n');
    }
    if !item.image_notes.is_empty() {
        out.push_str("## 图片标注\n\n");
        for note in &item.image_notes {
            out.push_str(&image_note_markdown(note));
        }
        out.push('\n');
    }
    if !item.video_notes.is_empty() {
        out.push_str("## 视频笔记\n\n");
        for note in &item.video_notes {
            out.push_str(&video_note_markdown(note));
        }
        out.push('\n');
    }
    crate::article::scrub_share_token_urls_in_text(&out)
}

fn kind_label(kind: crate::api::ItemKind) -> &'static str {
    match kind {
        crate::api::ItemKind::Image => "图片",
        crate::api::ItemKind::Article => "文章",
        crate::api::ItemKind::Video => "视频",
    }
}

fn one_line(text: &str) -> String {
    text.trim().replace(['\r', '\n'], " ")
}

fn highlight_markdown(hl: &Highlight) -> String {
    let quote = one_line(&hl.quote);
    let mut line = format!("- 「{}」", if quote.is_empty() { "（无引文）" } else { &quote });
    if !hl.note.trim().is_empty() {
        line.push_str(" —— ");
        line.push_str(&one_line(&hl.note));
    }
    line.push('\n');
    line
}

fn image_note_markdown(note: &ImageNote) -> String {
    let x = (note.x * 100.0).round() as i32;
    let y = (note.y * 100.0).round() as i32;
    format!("- ({x}%, {y}%)：{}\n", one_line(&note.text))
}

fn video_note_markdown(note: &VideoNote) -> String {
    format!(
        "- [{} · {:02}:{:02}] {}\n",
        if note.video_id.is_empty() { "v0" } else { &note.video_id },
        note.at_ms / 60_000,
        (note.at_ms / 1000) % 60,
        one_line(&note.text)
    )
}

/// 生成导出包 `README.md` 的固定大白话说明（含隐私提示）。
pub fn export_readme(library_name: &str) -> String {
    format!(
        "# Fullfold 图库导出包：{library_name}\n\n\
本目录是 Fullfold 的无锁定离线导出包：所有原件保持原始字节，不依赖 Fullfold 也能直接阅读与迁移。\n\n\
## 目录结构\n\n\
- `library/YYYY/YYYY-MM/<条目ID>/`：原始无损文件与脱敏后的 `item.json`。\n\
- `markdown/`：按文件夹树组织的通用可读 Markdown（保留正文、备注、高亮与批注，图片使用相对路径）。\n\
- `manifest.json`：`schema` 为 `{schema}` 的完整清单，包含库信息、统计、条目映射、标签/文件夹/高亮/批注元数据，并在全部内容写完后才写入 `export_complete: true`。\n\
- `checksums.sha256`：导出包内全部文件的 SHA-256 校验和，可用 `sha256sum -c checksums.sha256` 回读核验。\n\n\
## 隐私提示\n\n\
- 导出包不包含 `.fullfold/` 元数据目录、`bridge.json` 配对密钥、SQLite 索引、缩略图缓存、下载锁或暂存目录。\n\
- 默认已脱敏：去掉本机绝对 `source_path` 与 Quiet 本地指针，不携带设备路径。\n\
- Markdown 层的图片与附件都指向本包内的 `library/` 原文件，移动整个目录不会破坏链接。\n",
        schema = crate::sync_manifest::EXPORT_SCHEMA,
    )
}

/// 导出条目 ID 白名单：`cap_` 前缀 + 非空 ASCII 字母/数字/下划线，杜绝路径分隔符或 `..`。
pub fn valid_export_item_id(id: &str) -> bool {
    id.strip_prefix("cap_").is_some_and(|rest| {
        !rest.is_empty()
            && rest.len() <= 60
            && rest.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    })
}

/** 防御性路径片段：非法 ID 绝不允许进入导出相对路径。 */
fn safe_export_item_segment(id: &str) -> String {
    if valid_export_item_id(id) {
        return id.to_string();
    }
    let cleaned: String = id
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
        .take(40)
        .collect();
    if cleaned.is_empty() {
        "invalid_item_id".to_string()
    } else {
        format!("invalid_{cleaned}")
    }
}

/// 把绝对添加时间转为条目导出年月路径（`YYYY/YYYY-MM/<id>`）。
pub(crate) fn export_item_rel_dir(added_at_ms: i64, id: &str) -> String {
    let dt = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(added_at_ms)
        .unwrap_or_else(|| chrono::DateTime::<chrono::Utc>::from_timestamp(0, 0).expect("epoch 有效"));
    format!(
        "{}/{}/{}/{}",
        crate::library_export::EXPORT_LIBRARY_DIR,
        dt.format("%Y"),
        dt.format("%Y-%m"),
        safe_export_item_segment(id)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_segments_handles_illegal_chars_reserved_names_and_limits() {
        assert_eq!(sanitize_path_segment("a:b/c\\d*e?f", "x", 60), "a b c d e f");
        assert_eq!(sanitize_path_segment("  name...  ", "x", 60), "name");
        assert_eq!(sanitize_path_segment("CON", "x", 60), "CON-x");
        assert_eq!(sanitize_path_segment("lpt1.md", "x", 60), "lpt1.md-x");
        assert_eq!(sanitize_path_segment("", "未命名", 60), "未命名");
        assert_eq!(sanitize_path_segment("中文标题很长的", "x", 3), "中文标");
        assert_eq!(sanitize_path_segment("a\nb\tc", "x", 60), "a b c");
    }

    #[test]
    fn relative_links_are_portable_and_encoded() {
        let link = relative_markdown_link(
            "markdown/旅行 2026/日本",
            "library/2026/2026-12/cap_abc/files/inline/ab12.png",
        );
        assert_eq!(link, "../../../library/2026/2026-12/cap_abc/files/inline/ab12.png");
        let link = relative_markdown_link("markdown", "library/2026/2026-12/cap_abc/files/original (1).jpg");
        assert_eq!(link, "../library/2026/2026-12/cap_abc/files/original%20%281%29.jpg");
        let short = short_id8("cap_0123456789abcdefghjkmnpqr");
        assert_eq!(short.chars().count(), 8);
        assert!(short.chars().all(|ch| ch.is_ascii_alphanumeric()));
    }

    #[test]
    fn body_links_rewrite_only_known_local_resource_prefixes() {
        let body = "![x](files/inline/ab12.png)\n<img src=\"files/cover.jpg\">\n[外链](https://example.com/files/a)";
        let out = rewrite_body_links(body, "../../library/2026/2026-12/cap_x");
        assert!(out.contains("![x](../../library/2026/2026-12/cap_x/files/inline/ab12.png)"));
        assert!(out.contains("src=\"../../library/2026/2026-12/cap_x/files/cover.jpg\""));
        assert!(out.contains("[外链](https://example.com/files/a)"));
    }

    #[test]
    fn export_item_rel_dir_splits_by_utc_year_month() {
        let ms = chrono::DateTime::parse_from_rfc3339("2026-12-22T10:00:00Z")
            .unwrap()
            .timestamp_millis();
        assert_eq!(
            export_item_rel_dir(ms, "cap_abc"),
            "library/2026/2026-12/cap_abc"
        );
    }

    #[test]
    fn invalid_export_item_ids_cannot_traverse_paths() {
        assert!(!valid_export_item_id("../../x"));
        assert!(!valid_export_item_id("/etc/passwd"));
        assert!(!valid_export_item_id("cap_a/b"));
        assert!(!valid_export_item_id("cap_a..b"));
        assert!(!valid_export_item_id("cap_"));
        assert!(valid_export_item_id("cap_0123456789abcdefghjkmnpqr"));
        let ms = chrono::DateTime::parse_from_rfc3339("2026-12-22T10:00:00Z")
            .unwrap()
            .timestamp_millis();
        let rel = export_item_rel_dir(ms, "../../escape");
        assert!(!rel.contains(".."));
        assert!(!rel.contains('\\'));
        assert_eq!(rel.split('/').count(), 4);
    }
}
