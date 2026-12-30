//! Obsidian 导出：Markdown 生成、默认附件目录解析、防同名覆盖与安全原子写入。
//!
//! 硬边界：
//! - 只新增：笔记与配图一律取不冲突的新文件名，绝不覆盖或删除库内任何已有文件；
//! - 路径不出库：存放目录、附件目录都做词法归一，`..` / 盘符 / UNC 逃逸一律回退安全位置；
//! - 图片链接可出图：按「笔记目录 → 附件目录」计算相对路径并做标准 URL 编码。

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use crate::api::Highlight;
use crate::article;

/// 未配置附件目录时使用的安全落点（库根下的 `attachments/`）。
pub const DEFAULT_ATTACHMENT_DIR: &str = "attachments";
/// 标题清洗后的最大字符数（不含 `.md`）。
pub const MAX_TITLE_CHARS: usize = 120;
/// Obsidian 可直接显示的图片扩展名；其余格式转存 PNG。
const KEEP_IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp"];

/// 一篇待导出的剪藏。
#[derive(Debug, Clone)]
pub struct ObsidianNote<'a> {
    /// 笔记标题（会写入 frontmatter，并清洗为安全文件名）。
    pub title: &'a str,
    /// 正文 Markdown（图片目标保持原相对路径，落盘前统一改写）。
    pub body: &'a str,
    /// 原文链接。
    pub source_url: Option<&'a str>,
    /// 作者。
    pub author: Option<&'a str>,
    /// 原文发布日期。
    pub published_at: Option<&'a str>,
    /// 标签。
    pub tags: &'a [String],
    /// 剪藏时间（RFC3339 或 `YYYY-MM-DD`）。
    pub added_at: Option<&'a str>,
    /// 用户备注。
    pub note: &'a str,
    /// 封面图相对条目目录的路径。
    pub cover: Option<&'a str>,
    /// 划词高亮与批注。
    pub highlights: &'a [Highlight],
    /// 是否在文首汇总高亮与批注。
    pub include_highlights: bool,
}

/// 本地图片源：`key` 是正文里可能出现的原始链接目标。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetSource {
    /// 正文中的原始图片目标（`files/inline/…` 或封面相对路径）。
    pub key: String,
    /// 条目目录内的真实文件路径。
    pub path: PathBuf,
}

/// 已规划好最终文件名的一张配图。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedAsset {
    /// 条目目录内的真实文件路径。
    pub source: PathBuf,
    /// 正文中的原始图片目标。
    pub key: String,
    /// 附件目录内的最终文件名（已避让同名文件）。
    pub name: String,
    /// 需要转存为 PNG（Obsidian 不直接显示的格式）。
    pub transcode: bool,
}

/// 一次导出的完整计划；生成后即可安全落盘。
#[derive(Debug, Clone)]
pub struct ObsidianPlan {
    /// 笔记最终绝对路径。
    pub note_path: PathBuf,
    /// 库内相对路径（含 `.md`，用 `/` 分隔）。
    pub note_rel: String,
    /// 库内相对路径（不含 `.md`），供官方 CLI `path=` 使用。
    pub note_rel_no_ext: String,
    /// 附件目录绝对路径。
    pub attachment_dir: PathBuf,
    /// 附件目录相对库根的展示文本。
    pub attachment_rel: String,
    /// 最终 Markdown 内容。
    pub markdown: String,
    /// 待复制的配图。
    pub assets: Vec<PlannedAsset>,
}

/// 收集封面与 `files/inline/` 下的全部本地图片。
pub fn note_asset_sources(
    item_dir: &Path,
    _markdown: &str,
    cover: Option<&str>,
) -> Vec<AssetSource> {
    let mut out: Vec<AssetSource> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    if let Some(cover) = cover.map(str::trim).filter(|s| !s.is_empty()) {
        let path = item_dir.join(cover);
        if path.is_file() {
            let key = cover.replace('\\', "/");
            if seen.insert(key.clone()) {
                out.push(AssetSource { key, path });
            }
        }
    }
    let inline_dir = item_dir.join("files").join("inline");
    if let Ok(entries) = std::fs::read_dir(&inline_dir) {
        let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        files.sort();
        for path in files {
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let key = format!("files/inline/{name}");
            if seen.insert(key.clone()) {
                out.push(AssetSource { key, path });
            }
        }
    }
    out
}

/// 生成可落盘的导出计划：解析附件目录、避让同名笔记/配图并渲染 Markdown。
pub fn plan_export(
    vault_root: &Path,
    note_folder: &str,
    attachment_raw: Option<&str>,
    note: &ObsidianNote<'_>,
    sources: &[AssetSource],
) -> Result<ObsidianPlan, String> {
    let vault_root = lexical_normalize(vault_root);
    let note_dir = safe_vault_subdir(&vault_root, note_folder)?;
    let stem = sanitize_note_title(note.title);
    let note_path = unique_note_path(&note_dir, &stem);
    let attachment_dir = resolve_attachment_dir(&vault_root, &note_dir, attachment_raw);
    let assets = plan_assets(sources, &attachment_dir);
    let markdown = render_note(note, &assets, &note_dir, &attachment_dir);

    let note_rel = rel_string(&vault_root, &note_path)
        .ok_or_else(|| "笔记路径不在库内".to_string())?;
    let note_rel_no_ext = note_rel
        .strip_suffix(".md")
        .unwrap_or(note_rel.as_str())
        .to_string();
    let attachment_rel = rel_string(&vault_root, &attachment_dir).unwrap_or_default();
    Ok(ObsidianPlan {
        note_path,
        note_rel,
        note_rel_no_ext,
        attachment_dir,
        attachment_rel,
        markdown,
        assets,
    })
}

/// 复制全部配图；任一目标已存在都视为冲突并中止（绝不覆盖）。
pub fn commit_assets(plan: &ObsidianPlan) -> Result<Vec<PathBuf>, String> {
    if !plan.assets.is_empty() {
        std::fs::create_dir_all(&plan.attachment_dir)
            .map_err(|e| format!("创建附件目录失败：{e}"))?;
    }
    let mut written = Vec::new();
    for asset in &plan.assets {
        let dest = plan.attachment_dir.join(&asset.name);
        if dest.exists() {
            return Err(format!("附件目录已有同名文件：{}", asset.name));
        }
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("创建附件目录失败：{e}"))?;
        }
        copy_asset(&asset.source, &dest, asset.transcode)?;
        written.push(dest);
    }
    Ok(written)
}

/// 直接安全写入 `.md`（临时文件 + rename；目标已存在则拒绝）。
pub fn write_note_direct(plan: &ObsidianPlan) -> Result<(), String> {
    if plan.note_path.exists() {
        return Err(format!("目标笔记已存在：{}", plan.note_path.display()));
    }
    if let Some(parent) = plan.note_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建笔记目录失败：{e}"))?;
    }
    let parent = plan.note_path.parent().unwrap_or(Path::new("."));
    let file_name = plan
        .note_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "note.md".to_string());
    let tmp = parent.join(format!(
        ".{file_name}.tmp-{}-{}",
        std::process::id(),
        now_nanos()
    ));
    std::fs::write(&tmp, plan.markdown.as_bytes())
        .map_err(|e| format!("写入临时笔记失败：{e}"))?;
    match std::fs::rename(&tmp, &plan.note_path) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(format!("保存笔记失败：{e}"))
        }
    }
}

/// 渲染 Obsidian 可读的 Markdown（frontmatter + 可选高亮汇总 + 正文）。
pub fn render_note(
    note: &ObsidianNote<'_>,
    assets: &[PlannedAsset],
    note_dir: &Path,
    attachment_dir: &Path,
) -> String {
    let mut out = String::new();
    out.push_str("---\n");
    out.push_str(&format!("title: {}\n", yaml_string(note.title)));
    out.push_str(&format!(
        "source: {}\n",
        yaml_string(note.source_url.unwrap_or(""))
    ));
    out.push_str(&format!(
        "author: {}\n",
        yaml_string(note.author.unwrap_or(""))
    ));
    out.push_str(&format!(
        "clipped: {}\n",
        yaml_string(&capture_date(note.added_at).unwrap_or_default())
    ));
    let tags = note
        .tags
        .iter()
        .map(|tag| yaml_string(tag))
        .collect::<Vec<_>>()
        .join(", ");
    out.push_str(&format!("tags: [{tags}]\n"));
    out.push_str("---\n\n");

    if !note.note.trim().is_empty() {
        out.push_str("## 备注\n\n");
        out.push_str(note.note.trim());
        out.push_str("\n\n");
    }

    if note.include_highlights && !note.highlights.is_empty() {
        out.push_str(&highlight_callout(note.highlights));
        out.push_str("\n\n");
    }

    let mut mapping: HashMap<String, String> = HashMap::new();
    for asset in assets {
        let link = relative_link(note_dir, &attachment_dir.join(&asset.name));
        mapping.insert(asset.key.clone(), link.clone());
        if let Some(base) = asset.key.rsplit('/').next() {
            mapping.entry(base.to_string()).or_insert(link);
        }
    }
    let rewritten = article::rewrite_markdown_urls(note.body, &mapping);
    let referenced: HashSet<String> = article::image_destinations(note.body).into_iter().collect();

    if let Some(cover) = note.cover.map(str::trim).filter(|s| !s.is_empty()) {
        let key = cover.replace('\\', "/");
        if !referenced.contains(&key)
            && let Some(link) = mapping.get(&key)
        {
            out.push_str(&format!("![{}]({link})\n\n", alt_text(note.title)));
        }
    }

    let sections = !note.note.trim().is_empty()
        || (note.include_highlights && !note.highlights.is_empty());
    let body = crate::quiet_md::fix_heading_levels(&rewritten, note.title, sections);
    let body = body.trim();
    if !body.is_empty() {
        out.push_str(body);
        out.push('\n');
    } else {
        out.push_str("（网页正文未提取到文字内容，已保留来源与封面。）\n");
    }
    crate::article::scrub_share_token_urls_in_text(&out)
}

/// 附件目录解析：
/// - 空 / `.` / `/`：库根 `attachments/`；
/// - `./x` / `../x`：相对目标笔记所在目录，越出库则回退 `attachments/`；
/// - `assets` / `/Media`：库根相对目录，越出库则回退 `attachments/`。
pub fn resolve_attachment_dir(vault_root: &Path, note_dir: &Path, raw: Option<&str>) -> PathBuf {
    let vault_root = lexical_normalize(vault_root);
    let fallback = vault_root.join(DEFAULT_ATTACHMENT_DIR);
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return fallback;
    };
    let normalized = raw.replace('\\', "/");
    if normalized == "."
        || normalized == "./"
        || normalized == "/"
        || normalized == "."
        || normalized == "//"
    {
        return fallback;
    }
    // UNC 共享：绝不做库内相对收窄。
    if normalized.starts_with("//") {
        return fallback;
    }
    let candidate = if normalized.starts_with("./") || normalized.starts_with("../") {
        lexical_normalize(&note_dir.join(&normalized))
    } else {
        let rel = normalized.trim_start_matches('/');
        if crate::util::has_windows_drive_prefix(rel) {
            return fallback;
        }
        let path = Path::new(rel);
        if path
            .components()
            .any(|c| matches!(c, Component::Prefix(_) | Component::RootDir))
        {
            return fallback;
        }
        lexical_normalize(&vault_root.join(rel))
    };
    if candidate.starts_with(&vault_root) && candidate != vault_root {
        candidate
    } else {
        fallback
    }
}

/// 清洗标题为安全文件名：去掉非法字符、折叠空白、限制长度并避开 Windows 保留名。
pub fn sanitize_note_title(title: &str) -> String {
    let mut cleaned = String::with_capacity(title.len());
    for ch in title.chars() {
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
    let mut out: String = collapsed
        .trim()
        .trim_end_matches(['.', ' '])
        .chars()
        .take(MAX_TITLE_CHARS)
        .collect();
    if out.is_empty() {
        out = "未命名剪藏".to_string();
    }
    if is_reserved_windows_name(&out) {
        out.push_str("-note");
    }
    out
}

fn is_reserved_windows_name(name: &str) -> bool {
    let upper = name.trim().to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "COM1" | "COM2" | "COM3" | "COM4" | "COM5" | "COM6"
            | "COM7" | "COM8" | "COM9" | "LPT1" | "LPT2" | "LPT3" | "LPT4" | "LPT5" | "LPT6"
            | "LPT7" | "LPT8" | "LPT9"
    )
}

/// 库内子目录：逐段清洗，拒绝 `..` / 盘符 / UNC；空路径即库根。
pub fn safe_vault_subdir(vault_root: &Path, rel: &str) -> Result<PathBuf, String> {
    let vault_root = lexical_normalize(vault_root);
    let text = rel.trim().replace('\\', "/");
    if text.is_empty() || text == "." || text == "/" {
        return Ok(vault_root);
    }
    if text.starts_with('/') || text.starts_with("//") {
        return Err("存放目录必须是库内相对路径".to_string());
    }
    let mut out = vault_root.clone();
    for segment in text.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            return Err("存放目录不能越出库根".to_string());
        }
        let clean = sanitize_path_segment(segment);
        if clean.is_empty() {
            continue;
        }
        out.push(clean);
    }
    if !out.starts_with(&vault_root) {
        return Err("存放目录不能越出库根".to_string());
    }
    Ok(out)
}

fn sanitize_path_segment(segment: &str) -> String {
    let mut out: String = segment
        .chars()
        .map(|ch| {
            if ch.is_control() || matches!(ch, '<' | '>' | ':' | '"' | '\\' | '|' | '?' | '*') {
                ' '
            } else {
                ch
            }
        })
        .collect();
    out = out.trim().trim_end_matches(['.', ' ']).to_string();
    out.chars().take(80).collect()
}

fn unique_note_path(dir: &Path, stem: &str) -> PathBuf {
    let first = dir.join(format!("{stem}.md"));
    if !first.exists() {
        return first;
    }
    for n in 2..=9999u32 {
        let candidate = dir.join(format!("{stem}-{n}.md"));
        if !candidate.exists() {
            return candidate;
        }
    }
    dir.join(format!("{stem}-{}.md", now_nanos()))
}

fn plan_assets(sources: &[AssetSource], attachment_dir: &Path) -> Vec<PlannedAsset> {
    let mut used: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for source in sources {
        let ext = source
            .path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let transcode = !KEEP_IMAGE_EXTS.contains(&ext.as_str());
        let raw_stem = source
            .path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("image");
        let stem = sanitize_asset_stem(raw_stem);
        let ext = if transcode {
            "png".to_string()
        } else if ext.is_empty() {
            "png".to_string()
        } else {
            ext
        };
        let mut name = format!("{stem}.{ext}");
        let mut n = 2u32;
        while used.contains(&name) || attachment_dir.join(&name).exists() {
            name = format!("{stem}-{n}.{ext}");
            n += 1;
            if n > 9999 {
                break;
            }
        }
        used.insert(name.clone());
        out.push(PlannedAsset {
            source: source.path.clone(),
            key: source.key.clone(),
            name,
            transcode: transcode || ext == "png" && source.path.extension().is_none(),
        });
    }
    out
}

fn sanitize_asset_stem(stem: &str) -> String {
    let mut out: String = stem
        .chars()
        .map(|ch| {
            if ch.is_control() || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                '_'
            } else {
                ch
            }
        })
        .collect();
    out = out.trim().trim_matches('.').to_string();
    out = out.chars().take(80).collect();
    if out.is_empty() {
        "image".to_string()
    } else {
        out
    }
}

fn copy_asset(source: &Path, dest: &Path, transcode: bool) -> Result<(), String> {
    let parent = dest.parent().unwrap_or(Path::new("."));
    let tmp = parent.join(format!(
        ".{}.tmp-{}-{}",
        dest.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "asset".to_string()),
        std::process::id(),
        now_nanos()
    ));
    let result = if transcode {
        let decoded = image::open(source).map_err(|e| format!("图片解码失败：{e}"))?;
        decoded
            .save_with_format(&tmp, image::ImageFormat::Png)
            .map_err(|e| format!("图片转存失败：{e}"))
    } else {
        std::fs::copy(source, &tmp)
            .map(|_| ())
            .map_err(|e| e.to_string())
    };
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("复制配图失败：{e}"));
    }
    if dest.exists() {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("附件目录已有同名文件：{}", dest.display()));
    }
    std::fs::rename(&tmp, dest).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("保存配图失败：{e}")
    })
}

fn highlight_callout(highlights: &[Highlight]) -> String {
    let mut ordered: Vec<&Highlight> = highlights.iter().collect();
    ordered.sort_by_key(|h| (h.start, h.end));
    let mut out = format!("> [!abstract] 划词高亮与批注（{}）\n", ordered.len());
    for hl in ordered {
        let quote = one_line(&hl.quote);
        let color = color_label(&hl.color);
        if !quote.is_empty() {
            out.push_str(&format!("> - **{color}** “{quote}”\n"));
        }
        let note = one_line(&hl.note);
        if !note.is_empty() {
            out.push_str(&format!(">   批注：{note}\n"));
        }
    }
    out
}

fn color_label(color: &str) -> &'static str {
    crate::highlight::obsidian_color_label(color)
}

fn one_line(text: &str) -> String {
    text.replace(['\r', '\n'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn capture_date(added_at: Option<&str>) -> Option<String> {
    let text = added_at?.trim();
    if text.is_empty() {
        return None;
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(text) {
        return Some(dt.format("%Y-%m-%d").to_string());
    }
    let head: String = text.chars().take(10).collect();
    (head.len() == 10 && head.as_bytes().get(4) == Some(&b'-')).then_some(head)
}

fn yaml_string(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_string())
}

fn alt_text(title: &str) -> String {
    title
        .replace(['[', ']'], " ")
        .replace(['\r', '\n'], " ")
        .trim()
        .to_string()
}

/// 计算从 `from_dir` 到 `to_file` 的相对链接（`/` 分隔，已做 URL 编码）。
fn relative_link(from_dir: &Path, to_file: &Path) -> String {
    let from = components(from_dir);
    let to = components(to_file);
    let mut common = 0usize;
    while common < from.len() && common + 1 < to.len() && from[common] == to[common] {
        common += 1;
    }
    let mut parts: Vec<String> = Vec::new();
    for _ in common..from.len() {
        parts.push("..".to_string());
    }
    for part in &to[common..] {
        parts.push(part.clone());
    }
    encode_link_path(&parts.join("/"))
}

fn components(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|c| match c {
            Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
            Component::Prefix(prefix) => Some(prefix.as_os_str().to_string_lossy().into_owned()),
            Component::RootDir => Some(String::new()),
            Component::CurDir => None,
            Component::ParentDir => Some("..".to_string()),
        })
        .collect()
}

fn encode_link_path(path: &str) -> String {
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

fn rel_string(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    Some(rel.to_string_lossy().replace('\\', "/"))
}

/// 纯词法归一：不访问文件系统，逐段解析 `.` / `..`。
fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn now_nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note<'a>(body: &'a str, highlights: &'a [Highlight]) -> ObsidianNote<'a> {
        ObsidianNote {
            title: "A/B: 标题?",
            body,
            source_url: Some("https://example.com/post"),
            author: Some("alice"),
            published_at: Some("2026-01-02"),
            tags: &[],
            added_at: Some("2026-01-03T10:00:00Z"),
            note: "",
            cover: None,
            highlights,
            include_highlights: true,
        }
    }

    fn hl(color: &str, quote: &str, note: &str, start: usize) -> Highlight {

        Highlight { prefix: String::new(), style: Default::default(), suffix: String::new(), 
            id: format!("hl_{start}"),
            start,
            end: start + quote.len(),
            quote: quote.to_string(),
            color: color.to_string(),
            note: note.to_string(),
            created_at: 0,
        }
    }

    #[test]
    fn title_is_cleaned_for_cross_platform_filenames() {
        assert_eq!(sanitize_note_title("A/B: 标题?*"), "A B 标题");
        assert_eq!(sanitize_note_title("  ...  "), "未命名剪藏");
        assert_eq!(sanitize_note_title("CON"), "CON-note");
        let long = "字".repeat(MAX_TITLE_CHARS + 20);
        assert_eq!(sanitize_note_title(&long).chars().count(), MAX_TITLE_CHARS);
    }

    #[test]
    fn attachment_folder_forms_resolve_inside_vault_only() {
        let vault = PathBuf::from("/tmp/Vault");
        let note_dir = vault.join("Inbox").join("Clippings");
        assert_eq!(
            resolve_attachment_dir(&vault, &note_dir, None),
            vault.join(DEFAULT_ATTACHMENT_DIR)
        );
        assert_eq!(
            resolve_attachment_dir(&vault, &note_dir, Some("assets")),
            vault.join("assets")
        );
        assert_eq!(
            resolve_attachment_dir(&vault, &note_dir, Some("/Media/Images")),
            vault.join("Media").join("Images")
        );
        assert_eq!(
            resolve_attachment_dir(&vault, &note_dir, Some("./assets")),
            note_dir.join("assets")
        );
        assert_eq!(
            resolve_attachment_dir(&vault, &note_dir, Some("../assets")),
            vault.join("Inbox").join("assets")
        );
        // 越出库的写法一律回退安全目录。
        for raw in [
            "../../../outside",
            "C:\\photos",
            "//server/share",
        ] {
            assert_eq!(
                resolve_attachment_dir(&vault, &note_dir, Some(raw)),
                vault.join(DEFAULT_ATTACHMENT_DIR),
                "raw={raw}"
            );
        }
        // 库根笔记的相对写法一旦越出库，也必须回退。
        assert_eq!(
            resolve_attachment_dir(&vault, &vault, Some("../outside")),
            vault.join(DEFAULT_ATTACHMENT_DIR)
        );
    }

    #[test]
    fn note_folder_rejects_escape_and_cleans_segments() {
        let vault = PathBuf::from("/tmp/Vault");
        assert_eq!(
            safe_vault_subdir(&vault, "Inbox/Clippings").unwrap(),
            vault.join("Inbox").join("Clippings")
        );
        assert_eq!(
            safe_vault_subdir(&vault, "Inbox/A:B").unwrap(),
            vault.join("Inbox").join("A B")
        );
        assert!(safe_vault_subdir(&vault, "../outside").is_err());
        assert!(safe_vault_subdir(&vault, "/abs").is_err());
    }

    #[test]
    fn markdown_has_frontmatter_four_color_summary_and_encoded_links() {
        let dir = tempfile::tempdir().unwrap();
        let note_dir = dir.path().join("Inbox");
        let attachment = dir.path().join("assets");
        std::fs::create_dir_all(&note_dir).unwrap();
        std::fs::create_dir_all(&attachment).unwrap();
        let assets = vec![
            PlannedAsset {
                source: dir.path().join("a.png"),
                key: "files/inline/a.png".into(),
                name: "封面 图(1).png".into(),
                transcode: false,
            },
            PlannedAsset {
                source: dir.path().join("b.png"),
                key: "files/inline/b.png".into(),
                name: "b.png".into(),
                transcode: false,
            },
        ];
        let highlights = [
            hl("yellow", "黄色引用", "", 0),
            hl("green", "绿色引用", "绿色批注", 10),
            hl("blue", "蓝色引用", "", 20),
            hl("pink", "粉色引用", "粉色批注", 30),
        ];
        let body = "正文\n\n![a](files/inline/a.png)\n\n![b](files/inline/b.png)\n";
        let text = render_note(&note(body, &highlights), &assets, &note_dir, &attachment);

        assert!(text.starts_with("---\n"));
        assert!(text.contains("title: \"A/B: 标题?\""));
        assert!(text.contains("source: \"https://example.com/post\""));
        assert!(text.contains("author: \"alice\""));
        assert!(text.contains("clipped: \"2026-01-03\""));
        assert!(text.contains("tags: []"));
        assert!(text.contains("划词高亮与批注（4）"));
        for label in ["暖黄", "青草绿", "天空蓝", "玫瑰粉"] {
            assert!(text.contains(&format!("**{label}**")), "missing {label}");
        }
        assert!(text.contains("批注：绿色批注"));
        // 笔记在 Inbox，附件在库根 assets：相对路径 + 空格/括号编码。
        assert!(
            text.contains("![a](../assets/封面%20图%281%29.png)"),
            "{text}"
        );
        assert!(text.contains("![b](../assets/b.png)"));
    }

    #[test]
    fn obsidian_export_labels_all_eight_colors() {
        for spec in crate::highlight::HIGHLIGHT_COLORS {
            assert_eq!(color_label(spec.key), spec.label_zh);
        }
        assert_eq!(color_label("purple"), "淡紫");
        assert_eq!(color_label("coral"), "珊瑚红");
    }

    #[test]
    fn plan_avoids_note_and_asset_name_collisions() {
        let dir = tempfile::tempdir().unwrap();
        let vault = dir.path().join("Vault");
        std::fs::create_dir_all(vault.join("assets")).unwrap();
        std::fs::create_dir_all(vault.join("Inbox")).unwrap();
        std::fs::write(vault.join("Inbox").join("A B 标题.md"), "old").unwrap();
        std::fs::write(vault.join("assets").join("pic.png"), "old").unwrap();

        let source = vault.join("src").join("pic.png");
        std::fs::create_dir_all(source.parent().unwrap()).unwrap();
        std::fs::write(&source, b"new").unwrap();
        let sources = vec![AssetSource {
            key: "files/inline/pic.png".into(),
            path: source,
        }];
        let n = note("![x](files/inline/pic.png)", &[]);
        let plan = plan_export(&vault, "Inbox", Some("assets"), &n, &sources).unwrap();
        assert!(plan.note_path.ends_with("A B 标题-2.md"));
        assert!(plan.markdown.contains("title: \"A/B: 标题?\""));
        assert_eq!(plan.assets[0].name, "pic-2.png");
        assert!(plan.markdown.contains("../assets/pic-2.png"));
    }

    #[test]
    fn commit_writes_note_and_assets_without_touching_existing_files() {
        let dir = tempfile::tempdir().unwrap();
        let vault = dir.path().join("Vault");
        std::fs::create_dir_all(vault.join(".obsidian")).unwrap();
        std::fs::create_dir_all(vault.join("assets")).unwrap();
        std::fs::write(vault.join("assets").join("keep.png"), b"keep").unwrap();
        let src = dir.path().join("inline").join("photo.png");
        std::fs::create_dir_all(src.parent().unwrap()).unwrap();
        std::fs::write(&src, b"photo").unwrap();

        let sources = vec![AssetSource {
            key: "files/inline/photo.png".into(),
            path: src.clone(),
        }];
        let n = note("正文\n\n![p](files/inline/photo.png)", &[]);
        let plan = plan_export(&vault, "Inbox/Clippings", Some("./assets"), &n, &sources).unwrap();
        assert_eq!(
            plan.attachment_dir,
            vault.join("Inbox").join("Clippings").join("assets")
        );
        commit_assets(&plan).unwrap();
        write_note_direct(&plan).unwrap();

        let saved = std::fs::read_to_string(&plan.note_path).unwrap();
        assert!(saved.contains("正文"));
        assert!(saved.contains("photo.png"));
        assert_eq!(
            std::fs::read(vault.join("assets").join("keep.png")).unwrap(),
            b"keep"
        );
        assert!(plan.attachment_dir.join("photo.png").is_file());

        // 再导一次：笔记与配图都必须自动加后缀，旧文件保持原样。
        let again = plan_export(&vault, "Inbox/Clippings", Some("./assets"), &n, &sources).unwrap();
        assert!(again.note_path.ends_with("A B 标题-2.md"));
        assert_eq!(again.assets[0].name, "photo-2.png");
        commit_assets(&again).unwrap();
        write_note_direct(&again).unwrap();
        assert!(plan.note_path.is_file());
        assert!(again.note_path.is_file());
        assert!(plan.attachment_dir.join("photo.png").is_file());
        assert!(plan.attachment_dir.join("photo-2.png").is_file());
    }

    #[test]
    fn direct_write_refuses_to_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let plan = ObsidianPlan {
            note_path: dir.path().join("note.md"),
            note_rel: "note.md".into(),
            note_rel_no_ext: "note".into(),
            attachment_dir: dir.path().join("assets"),
            attachment_rel: "assets".into(),
            markdown: "new".into(),
            assets: Vec::new(),
        };
        write_note_direct(&plan).unwrap();
        assert!(write_note_direct(&plan).is_err());
        assert_eq!(std::fs::read_to_string(&plan.note_path).unwrap(), "new");
    }
}
