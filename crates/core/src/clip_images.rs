//! 剪藏正文配图的纯逻辑：目标规范化、正文顺序与本地文件路径校验。
//!
//! 只做路径与结构推导，不读写索引、不碰网络；供采纳、出处解析与剪藏配图目录共用。

use std::path::{Path, PathBuf};

use crate::model::ItemJson;

/// UTF-8 安全的 percent-decode（非法序列原样保留）。
pub(crate) fn percent_decode(input: &str) -> String {
    if !input.contains('%') {
        return input.to_string();
    }
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(hi), Some(lo)) = (hi, lo) {
                out.push(((hi << 4) | lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// 规范化并校验正文配图目标：只接受 `files/inline/<file>` 或 `files/cover.<ext>`。
pub(crate) fn normalize_article_dest(dest: &str) -> crate::api::Result<String> {
    use crate::api::CoreError;
    let raw = dest.trim();
    if raw.is_empty() {
        return Err(CoreError::Unsupported("正文配图路径为空".to_string()));
    }
    let decoded = percent_decode(raw);
    if decoded.contains('\0') || decoded.contains('\\') || decoded.contains(':') {
        return Err(CoreError::Unsupported(
            "正文配图路径无效：包含不允许的字符".to_string(),
        ));
    }
    if decoded.starts_with('/') {
        return Err(CoreError::Unsupported(
            "正文配图路径无效：不接受绝对路径".to_string(),
        ));
    }
    let parts: Vec<&str> = decoded.split('/').collect();
    if parts
        .iter()
        .any(|part| part.is_empty() || *part == "." || *part == "..")
    {
        return Err(CoreError::Unsupported(
            "正文配图路径无效：不接受相对跳转或空路径段".to_string(),
        ));
    }
    let allowed = match parts.as_slice() {
        ["files", "inline", file] => !file.is_empty(),
        ["files", file] => {
            let path = Path::new(file);
            path.file_stem()
                .and_then(|stem| stem.to_str())
                .is_some_and(|stem| stem == "cover")
                && path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| !ext.is_empty())
        }
        _ => false,
    };
    if !allowed {
        return Err(CoreError::Unsupported(
            "只支持文章已保存的正文配图（files/inline 或 files/cover）".to_string(),
        ));
    }
    Ok(parts.join("/"))
}

/// 正文里一张已保存的本地配图位置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ArticleImageSlot {
    /// 规范化后的相对目标（`files/inline/...` 或 `files/cover.<ext>`）。
    pub dest: String,
    /// 像素宽；旧条目未记录时为 0。
    pub width: u32,
    /// 像素高；旧条目未记录时为 0。
    pub height: u32,
    /// 正文内序号（从 1 开始）。
    pub index: u32,
    /// 正文内本地配图总数。
    pub total: u32,
}

/// 从文章记录与正文提取有序本地配图槽位（去重、保持首次出现顺序）。
///
/// 正文存在时以 Markdown 引用顺序为准；正文不可读时退回 `inline_images` 与封面的记录顺序。
pub(crate) fn article_image_slots(
    article: &ItemJson,
    markdown: Option<&str>,
) -> Vec<ArticleImageSlot> {
    let mut dims: std::collections::HashMap<String, (u32, u32)> =
        std::collections::HashMap::new();
    for image in &article.inline_images {
        if let Ok(path) = normalize_article_dest(&image.path) {
            dims.entry(path).or_insert((image.width, image.height));
        }
    }
    if let Some(cover) = article.cover.as_deref()
        && let Ok(path) = normalize_article_dest(cover)
    {
        dims.entry(path).or_insert((article.width, article.height));
    }

    let mut dests: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut push = |raw: &str| {
        if let Ok(path) = normalize_article_dest(raw)
            && seen.insert(path.clone())
        {
            dests.push(path);
        }
    };
    match markdown {
        Some(markdown) => {
            for dest in crate::article::image_destinations(markdown) {
                push(&dest);
            }
        }
        None => {
            for image in &article.inline_images {
                push(&image.path);
            }
            if let Some(cover) = article.cover.as_deref() {
                push(cover);
            }
        }
    }
    let total = dests.len() as u32;
    dests
        .into_iter()
        .enumerate()
        .map(|(ix, dest)| {
            let (width, height) = dims.get(&dest).copied().unwrap_or((0, 0));
            ArticleImageSlot {
                dest,
                width,
                height,
                index: ix as u32 + 1,
                total,
            }
        })
        .collect()
}

/// 在槽位表里按规范化目标找到序号与总数。
pub(crate) fn slot_position(slots: &[ArticleImageSlot], dest: &str) -> Option<(u32, u32)> {
    let wanted = normalize_article_dest(dest).ok()?;
    slots
        .iter()
        .find(|slot| slot.dest == wanted)
        .map(|slot| (slot.index, slot.total))
}

/// 把正文配图目标解析成文章目录内的真实本地文件路径。
///
/// 拒绝绝对路径、相对跳转、符号链接与目录逃逸；文件缺失或越界时返回可直接展示的原因。
pub(crate) fn resolve_article_image_path(
    article_dir: &Path,
    dest: &str,
) -> std::result::Result<PathBuf, String> {
    let normalized = normalize_article_dest(dest).map_err(|error| error.to_string())?;
    let joined = article_dir.join(&normalized);
    let meta = std::fs::symlink_metadata(&joined).map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => format!("正文配图文件缺失：{normalized}"),
        std::io::ErrorKind::PermissionDenied => format!("无权限访问正文配图：{normalized}"),
        _ => format!("访问正文配图失败：{normalized}"),
    })?;
    if meta.file_type().is_symlink() {
        return Err(format!("不支持符号链接正文配图：{normalized}"));
    }
    if !meta.is_file() {
        return Err(format!("正文配图不是普通文件：{normalized}"));
    }
    let root = article_dir
        .canonicalize()
        .map_err(|error| format!("定位文章目录失败：{error}"))?;
    let canonical = joined
        .canonicalize()
        .map_err(|error| format!("定位正文配图失败：{normalized}（{error}）"))?;
    if !canonical.starts_with(&root) {
        return Err(format!("正文配图路径越界：{normalized}"));
    }
    Ok(canonical)
}
