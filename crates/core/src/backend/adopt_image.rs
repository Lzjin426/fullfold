//! 正文配图「加入图库」：同库硬链接复用原件，显式副本独立保存，绝不静默降级。

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use image::ImageFormat;

use crate::api::{
    AdoptImageOutcome, ArticleImageState, ArticleImageStatus, CoreError, ItemId, ItemKind,
    ItemSourceRef, ItemStatus, Result,
};
use crate::clip_images::normalize_article_dest;
use crate::model::ItemJson;

/// 可作为「派生 PNG 原件」的扩展名：文章捕获对这类格式保留原文件并另存同名 PNG 预览。
fn is_derived_original_ext(ext: &str) -> bool {
    matches!(
        ext,
        "svg" | "tiff" | "tif" | "bmp" | "ico" | "avif" | "heic" | "heif" | "hif"
    )
}

fn is_modern_ext(ext: &str) -> bool {
    matches!(ext, "avif" | "heic" | "heif" | "hif")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AdoptMode {
    /// 默认：只允许同库硬链接复用原件；失败返回 `LinkUnsupported`，绝不复制。
    Link,
    /// 用户明确点击「保存副本」后的显式独立复制。
    Copy,
}

/// 文件系统动作钩子：生产环境走真实 `fs`；单测可注入失败以验证回滚无残留。
struct FsHooks<'a> {
    link: &'a dyn Fn(&Path, &Path) -> io::Result<()>,
    copy: &'a dyn Fn(&Path, &Path) -> io::Result<u64>,
    write_item: &'a dyn Fn(&Path, &ItemJson) -> Result<()>,
}

/// 测试专用：在真实补出处写盘前注入一次失败（线程局部，避免并行单测互相干扰）。
#[cfg(test)]
thread_local! {
    static FAIL_NEXT_APPEND_SOURCE_WRITE: std::cell::Cell<bool> =
        const { std::cell::Cell::new(false) };
}

#[cfg(test)]
fn fail_next_append_source_write() {
    FAIL_NEXT_APPEND_SOURCE_WRITE.with(|flag| flag.set(true));
}

struct ExistingGalleryImage {
    id: ItemId,
    trashed: bool,
    sources: Vec<ItemSourceRef>,
}

fn fs_link(src: &Path, dst: &Path) -> io::Result<()> {
    fs::hard_link(src, dst)
}

fn fs_copy(src: &Path, dst: &Path) -> io::Result<u64> {
    fs::copy(src, dst)
}

fn fs_write_item(dir: &Path, item: &ItemJson) -> Result<()> {
    crate::model::write_item_json(dir, item)
}

fn default_hooks<'a>() -> FsHooks<'a> {
    FsHooks {
        link: &fs_link,
        copy: &fs_copy,
        write_item: &fs_write_item,
    }
}

/// 已知不支持硬链接的文件系统魔数（Linux `statfs.f_type`）：
/// vfat/msdos、exFAT、ISO9660、UDF。仅用于把 Linux 上这些文件系统 `link()` 返回的
/// `EPERM` 归类为「不支持共用」；ext4 等原生文件系统的权限错误绝不算。
#[cfg(target_os = "linux")]
fn is_non_hardlink_fs_magic(magic: i64) -> bool {
    matches!(magic, 0x4d44 | 0x2011bab0 | 0x9660 | 0x15013346)
}

#[cfg(target_os = "linux")]
fn statfs_magic(path: &Path) -> Option<i64> {
    use std::ffi::CString;
    use std::os::raw::{c_char, c_int, c_long, c_void};
    use std::os::unix::ffi::OsStrExt;

    unsafe extern "C" {
        fn statfs(path: *const c_char, buf: *mut c_void) -> c_int;
    }
    let cpath = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut buf = [0u64; 32];
    let rc = unsafe { statfs(cpath.as_ptr(), buf.as_mut_ptr() as *mut c_void) };
    if rc != 0 {
        return None;
    }
    let magic = unsafe { *(buf.as_ptr() as *const c_long) };
    Some(magic as i64)
}

/// 纯分类函数：`fs_magic` 为链接目标父目录的文件系统魔数（仅 Linux 用于判定 `EPERM`）。
fn link_error_unsupported_on_fs(error: &io::Error, fs_magic: Option<i64>) -> bool {
    if matches!(
        error.kind(),
        io::ErrorKind::Unsupported | io::ErrorKind::CrossesDevices
    ) {
        return true;
    }
    let Some(code) = error.raw_os_error() else {
        return false;
    };
    #[cfg(windows)]
    {
        let _ = fs_magic;
        // ERROR_INVALID_FUNCTION(1) / ERROR_NOT_SUPPORTED(50) / ERROR_NOT_SAME_DEVICE(17)
        matches!(code, 1 | 50 | 17)
    }
    #[cfg(unix)]
    {
        // EXDEV(18) / ENOTSUP(45 on macOS) / EOPNOTSUPP(95 on Linux)
        if matches!(code, 18 | 45 | 95) {
            return true;
        }
        // Linux 的 vfat/exFAT 等文件系统 link() 常返回 EPERM(1)：只在 statfs 确认
        // 目标位于已知不支持硬链接的文件系统时归类为「不支持」，避免把真实权限错误
        // 误当成「可保存副本」。
        #[cfg(target_os = "linux")]
        if code == 1 {
            return fs_magic.is_some_and(is_non_hardlink_fs_magic);
        }
        let _ = fs_magic;
        false
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = (code, fs_magic);
        false
    }
}

/// 硬链接失败是否属于「当前文件系统/卷不支持共用」而不是权限/写入故障。
///
/// 只有确定的「不支持 / 跨卷」错误才转为可选的独立「保存副本」；无权限、磁盘不足等
/// 一律按真实写入失败报错并回滚，绝不错导成复制。
fn link_error_unsupported(error: &io::Error, destination: &Path) -> bool {
    #[cfg(target_os = "linux")]
    let fs_magic = destination.parent().and_then(statfs_magic);
    #[cfg(not(target_os = "linux"))]
    let fs_magic: Option<i64> = {
        let _ = destination;
        None
    };
    link_error_unsupported_on_fs(error, fs_magic)
}

fn io_context(kind: io::ErrorKind, message: String) -> CoreError {
    CoreError::Io(io::Error::new(kind, message))
}

fn read_image_file(path: &Path, label: &str) -> Result<Vec<u8>> {
    match fs::read(path) {
        Ok(bytes) => Ok(bytes),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            Err(CoreError::Unsupported(format!("{label}缺失")))
        }
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            Err(CoreError::Unsupported(format!("无权限读取{label}")))
        }
        Err(error) => Err(io_context(
            error.kind(),
            format!("读取{label}失败：{error}"),
        )),
    }
}

fn hash_file(path: &Path, label: &str) -> Result<(u64, String)> {
    crate::util::sha256_file(path).map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => CoreError::Unsupported(format!("{label}缺失")),
        io::ErrorKind::PermissionDenied => {
            CoreError::Unsupported(format!("无权限读取{label}"))
        }
        _ => io_context(error.kind(), format!("读取{label}失败：{error}")),
    })
}

fn sha256_bytes(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// 校验本次读入参与解码/渲染的原图字节与前面记录的哈希一致，防止两次读取之间被替换。
fn verify_prepared_bytes(
    bytes: &[u8],
    expected_len: u64,
    expected_sha256: &str,
    dest: &str,
) -> Result<()> {
    if bytes.len() as u64 != expected_len || sha256_bytes(bytes) != expected_sha256 {
        return Err(CoreError::Unsupported(format!(
            "原图在检测期间发生变化，请重试：{dest}"
        )));
    }
    Ok(())
}

/// 解析后的正文配图路径事实（尚未读入图片内容）。
struct ResolvedPaths {
    normalized_dest: String,
    original: PathBuf,
    preview: Option<PathBuf>,
    ext: String,
    original_filename: String,
    stem: String,
    /// `dest` 是 8 位十六进制命名的 PNG 且旁边没有原件：需用哈希前缀确认它是真原图还是孤儿派生图。
    png_sha8_check: bool,
}

fn file_meta_regular(path: &Path, label: &str) -> Result<fs::Metadata> {
    let meta = fs::symlink_metadata(path).map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => CoreError::Unsupported(format!("{label}缺失")),
        io::ErrorKind::PermissionDenied => {
            CoreError::Unsupported(format!("无权限访问{label}"))
        }
        _ => io_context(error.kind(), format!("访问{label}失败：{error}")),
    })?;
    if meta.file_type().is_symlink() {
        return Err(CoreError::Unsupported(format!(
            "不支持符号链接{label}（防路径逃逸）"
        )));
    }
    if !meta.is_file() {
        return Err(CoreError::Unsupported(format!("{label}不是普通文件")));
    }
    Ok(meta)
}

fn canonical_inside_article(
    joined: &Path,
    article_root: &Path,
    normalized_dest: &str,
) -> Result<PathBuf> {
    let canonical = joined.canonicalize().map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => {
            CoreError::Unsupported(format!("正文配图文件缺失：{normalized_dest}"))
        }
        io::ErrorKind::PermissionDenied => {
            CoreError::Unsupported(format!("无权限访问正文配图：{normalized_dest}"))
        }
        _ => io_context(
            error.kind(),
            format!("定位正文配图失败：{normalized_dest}（{error}）"),
        ),
    })?;
    if !canonical.starts_with(article_root) {
        return Err(CoreError::Unsupported(format!(
            "正文配图路径越界：{normalized_dest}"
        )));
    }
    Ok(canonical)
}

fn find_sibling(
    article_dir: &Path,
    article_root: &Path,
    parent_rel: &Path,
    stem: &str,
    wanted_exts: &[&str],
) -> Result<Option<(PathBuf, String)>> {
    let dir = article_dir.join(parent_rel);
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(io_context(
                error.kind(),
                format!("读取正文配图目录失败：{error}"),
            ));
        }
    };
    let mut found: HashMap<String, PathBuf> = HashMap::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let candidate = Path::new(name);
        let Some(entry_stem) = candidate.file_stem().and_then(|value| value.to_str()) else {
            continue;
        };
        if entry_stem != stem {
            continue;
        }
        let Some(entry_ext) = candidate.extension().and_then(|value| value.to_str()) else {
            continue;
        };
        let lower = entry_ext.to_ascii_lowercase();
        if !wanted_exts.iter().any(|wanted| *wanted == lower) || found.contains_key(&lower) {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err(CoreError::Unsupported(format!(
                "不接受符号链接或非普通文件配图：{}",
                path.file_name().and_then(|n| n.to_str()).unwrap_or("")
            )));
        }
        let label = path.display().to_string();
        let canonical = canonical_inside_article(&path, article_root, &label)?;
        found.insert(lower, canonical);
    }
    for wanted in wanted_exts {
        if let Some(path) = found.remove(*wanted) {
            return Ok(Some((path, (*wanted).to_string())));
        }
    }
    let mut keys: Vec<String> = found.keys().cloned().collect();
    keys.sort();
    if let Some(key) = keys.first()
        && let Some(path) = found.remove(key)
    {
        return Ok(Some((path, key.clone())));
    }
    Ok(None)
}

fn resolve_paths(article_dir: &Path, article: &ItemJson, dest: &str) -> Result<ResolvedPaths> {
    let normalized_dest = normalize_article_dest(dest)?;
    let known = !article.inline_images.is_empty() || article.cover.is_some();
    if known {
        let matches_known = article.inline_images.iter().any(|image| {
            normalize_article_dest(&image.path)
                .map(|path| path == normalized_dest)
                .unwrap_or(false)
        }) || article
            .cover
            .as_deref()
            .and_then(|cover| normalize_article_dest(cover).ok())
            .as_deref()
            == Some(normalized_dest.as_str());
        if !matches_known {
            return Err(CoreError::Unsupported(
                "这张图片不是当前文章记录的正文配图，未加入图库".to_string(),
            ));
        }
    }
    let article_root = article_dir
        .canonicalize()
        .map_err(|error| io_context(error.kind(), format!("定位文章目录失败：{error}")))?;
    // 无论新旧条目都核对当前正文真实图片引用（复用 Markdown 图片解析器）：
    // 旧条目没有 inline_images/cover 记录时只保留正文实际引用的图片；仅出现在普通
    // 文本、旧残图或网页传入的路径一律拒绝。
    let content_path = article_dir.join("files").join("content.md");
    file_meta_regular(&content_path, "文章正文")?;
    let content_canonical =
        canonical_inside_article(&content_path, &article_root, "files/content.md")?;
    let content = fs::read_to_string(&content_canonical).map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => {
            CoreError::Unsupported("文章正文缺失，无法核对当前正文配图引用".to_string())
        }
        io::ErrorKind::PermissionDenied => {
            CoreError::Unsupported("无权限读取文章正文，无法核对当前正文配图引用".to_string())
        }
        _ => io_context(error.kind(), format!("读取文章正文失败：{error}")),
    })?;
    let referenced = crate::article::image_destinations(&content)
        .into_iter()
        .any(|target| {
            normalize_article_dest(&target)
                .map(|path| path == normalized_dest)
                .unwrap_or(false)
        });
    if !referenced {
        return Err(CoreError::Unsupported(
            "这张图片不是当前正文引用的配图，未加入图库".to_string(),
        ));
    }
    let joined = article_dir.join(&normalized_dest);
    file_meta_regular(&joined, "正文配图")?;
    let candidate = canonical_inside_article(&joined, &article_root, &normalized_dest)?;
    let file_name = joined
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| CoreError::Unsupported("正文配图文件名无效".to_string()))?
        .to_string();
    let ext = Path::new(&file_name)
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if ext.is_empty() {
        return Err(CoreError::Unsupported(format!(
            "正文配图缺少扩展名，无法确认格式：{normalized_dest}"
        )));
    }
    let stem = Path::new(&file_name)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("")
        .to_string();
    let parent_rel: PathBuf = joined
        .parent()
        .and_then(|parent| parent.strip_prefix(article_dir).ok())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("files"));

    if ext == "png" {
        if let Some((sibling, sibling_ext)) = find_sibling(
            article_dir,
            &article_root,
            &parent_rel,
            &stem,
            &["svg", "tiff", "tif", "bmp", "ico", "avif", "heic", "heif", "hif"],
        )? {
            // 文章对 SVG/TIFF/BMP/ICO/AVIF/HEIC 正文引用的是派生预览 PNG，原件在同名旁。
            let original_filename = sibling
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("original")
                .to_string();
            return Ok(ResolvedPaths {
                normalized_dest,
                original: sibling,
                preview: Some(candidate),
                ext: sibling_ext,
                original_filename,
                stem,
                png_sha8_check: false,
            });
        }
        if !is_sha8(&stem) {
            // 固定名 cover.png 与旧非哈希命名 inline PNG 都没有原图记录；旁无派生原件时，
            // 无法仅凭 PNG 字节区分「独立 PNG 原图」与「残留派生预览」，按无法确认原图拒绝。
            return Err(CoreError::Unsupported(format!(
                "无法确认原图，未加入图库：{normalized_dest} 缺少可核验的原图信息，可能是缺少同名原文件的预览图或旧版固定命名"
            )));
        }
        return Ok(ResolvedPaths {
            normalized_dest,
            original: candidate,
            preview: None,
            ext: "png".to_string(),
            original_filename: file_name,
            stem,
            png_sha8_check: true,
        });
    }

    if is_derived_original_ext(&ext) {
        let preview = find_sibling(article_dir, &article_root, &parent_rel, &stem, &["png"])?
            .map(|(path, _)| path);
        if is_modern_ext(&ext) && preview.is_none() {
            return Err(CoreError::Unsupported(format!(
                "原图缺少派生预览，无法在图库中显示：{normalized_dest}"
            )));
        }
        return Ok(ResolvedPaths {
            normalized_dest,
            original: candidate,
            preview,
            ext,
            original_filename: file_name,
            stem,
            png_sha8_check: false,
        });
    }

    Ok(ResolvedPaths {
        normalized_dest,
        original: candidate,
        preview: None,
        ext,
        original_filename: file_name,
        stem,
        png_sha8_check: false,
    })
}

fn is_sha8(stem: &str) -> bool {
    stem.len() == 8 && stem.bytes().all(|byte| byte.is_ascii_hexdigit())
}

enum PreviewPlan {
    None,
    /// 文章自带派生 PNG：硬链接（或显式副本时复制）到 `files/render.png`，不重新编码。
    Link {
        path: PathBuf,
        len: u64,
        sha256: String,
    },
    /// 文章未保留派生预览（旧条目 SVG/TIFF/BMP/ICO）：生成一份独立预览，原件仍硬链接。
    Bytes(Vec<u8>),
}

impl PreviewPlan {
    fn is_some(&self) -> bool {
        !matches!(self, PreviewPlan::None)
    }
}

struct PreparedSource {
    /// 规范化后的正文配图目标（写入出处记录）。
    dest: String,
    original_path: PathBuf,
    ext: String,
    original_filename: String,
    sha256: String,
    bytes: u64,
    width: u32,
    height: u32,
    palette: Vec<String>,
    preview_plan: PreviewPlan,
}

fn decode_png_preview(path: &Path, label: &str) -> Result<(u32, u32, Vec<String>, u64, String)> {
    let bytes = read_image_file(path, label)?;
    let image = image::load_from_memory(&bytes)
        .map_err(|error| CoreError::Unsupported(format!("{label}损坏或无法解析：{error}")))?;
    let width = image.width();
    let height = image.height();
    if width == 0 || height == 0 {
        return Err(CoreError::Unsupported(format!("{label}尺寸无效")));
    }
    Ok((
        width,
        height,
        crate::palette::extract(&image),
        bytes.len() as u64,
        sha256_bytes(&bytes),
    ))
}

fn decode_image_bytes_meta(
    bytes: &[u8],
    normalized_dest: &str,
    label: &str,
) -> Result<(ImageFormat, u32, u32, Vec<String>)> {
    if bytes.is_empty() {
        return Err(CoreError::Unsupported(format!("{label}为空")));
    }
    let format = image::guess_format(bytes).map_err(|error| {
        CoreError::Unsupported(format!("无法解析{label}（{normalized_dest}）：{error}"))
    })?;
    if !matches!(
        format,
        ImageFormat::Jpeg
            | ImageFormat::Png
            | ImageFormat::Gif
            | ImageFormat::WebP
            | ImageFormat::Bmp
            | ImageFormat::Tiff
            | ImageFormat::Ico
    ) {
        return Err(CoreError::Unsupported(format!(
            "不支持把该图片格式加入图库：{normalized_dest}"
        )));
    }
    let decoded = image::load_from_memory_with_format(bytes, format).map_err(|error| {
        CoreError::Unsupported(format!("无法解析{label}（{normalized_dest}）：{error}"))
    })?;
    let orientation = crate::meta::orientation_bytes(bytes);
    let image = crate::meta::apply_orientation(decoded, orientation);
    let width = image.width();
    let height = image.height();
    if width == 0 || height == 0 {
        return Err(CoreError::Unsupported(format!("{label}尺寸无效")));
    }
    let palette = crate::palette::extract(&image);
    Ok((format, width, height, palette))
}

fn format_ext(format: ImageFormat) -> Option<&'static str> {
    match format {
        ImageFormat::Jpeg => Some("jpg"),
        ImageFormat::Png => Some("png"),
        ImageFormat::Gif => Some("gif"),
        ImageFormat::WebP => Some("webp"),
        ImageFormat::Bmp => Some("bmp"),
        ImageFormat::Tiff => Some("tiff"),
        ImageFormat::Ico => Some("ico"),
        _ => None,
    }
}

impl super::Fullfold {
    fn adopt_article_context(&self, article_id: &ItemId) -> Result<(ItemJson, PathBuf)> {
        let located = self.locate(article_id)?;
        let article = crate::model::read_item_json(&located.dir)?;
        if article.kind != ItemKind::Article {
            return Err(CoreError::Unsupported(
                "只有文章条目的正文配图可以加入图库".to_string(),
            ));
        }
        if located.trashed || article.deleted_at.is_some() {
            return Err(CoreError::Unsupported(
                "文章在回收站中，恢复后才能把配图加入图库".to_string(),
            ));
        }
        Ok((article, located.dir))
    }

    /// 按原图 SHA 找已有图库图片，但必须核验候选条目的真实原件内容与哈希一致。
    ///
    /// 只核对命中的候选文件，绝不为此扫全库或批量哈希图库所有图片；哈希记录与真实
    /// 文件不一致的旧候选不算同一张图，既不误报已入库，也不把出处写到异源条目上。
    fn find_existing_gallery_image(
        &self,
        sha256: &str,
    ) -> Result<Option<ExistingGalleryImage>> {
        let candidates = self.db()?.find_images_by_sha(sha256)?;
        for (id, trashed) in candidates {
            let Ok(located) = self.locate(&id) else {
                continue;
            };
            let Some(path) = super::original_file(&located.dir) else {
                continue;
            };
            let Ok((_len, actual)) = crate::util::sha256_file(&path) else {
                continue;
            };
            if actual.eq_ignore_ascii_case(sha256) {
                let Ok(item) = crate::model::read_item_json(&located.dir) else {
                    continue;
                };
                return Ok(Some(ExistingGalleryImage {
                    id,
                    trashed,
                    sources: item.sources,
                }));
            }
        }
        Ok(None)
    }

    fn prepare_article_image(
        &self,
        article: &ItemJson,
        article_dir: &Path,
        dest: &str,
    ) -> Result<PreparedSource> {
        let paths = resolve_paths(article_dir, article, dest)?;
        let (bytes, sha256) = hash_file(&paths.original, "原图文件")?;
        if bytes == 0 {
            return Err(CoreError::Unsupported(format!(
                "原图文件为空：{}",
                paths.normalized_dest
            )));
        }
        if paths.png_sha8_check && !sha256.starts_with(&paths.stem.to_ascii_lowercase()) {
            return Err(CoreError::Unsupported(format!(
                "无法确认原图，未加入图库：{} 的文件名与内容哈希不一致，可能是缺少同名原件的预览图",
                paths.normalized_dest
            )));
        }
        let (ext, width, height, palette, preview_plan) = if let Some(preview_path) = &paths.preview {
            let (width, height, palette, preview_len, preview_sha) =
                decode_png_preview(preview_path, "派生预览")?;
            (
                paths.ext.clone(),
                width,
                height,
                palette,
                PreviewPlan::Link {
                    path: preview_path.clone(),
                    len: preview_len,
                    sha256: preview_sha,
                },
            )
        } else if crate::render::needs_render(&paths.ext) {
            let original_bytes = read_image_file(&paths.original, "原图文件")?;
            verify_prepared_bytes(&original_bytes, bytes, &sha256, &paths.normalized_dest)?;
            let rendered = if paths.ext == "svg"
                || (image::guess_format(&original_bytes).is_err()
                    && crate::render::looks_like_svg(&original_bytes))
            {
                crate::render::rasterize_svg(&original_bytes)?
            } else {
                let (format, _, _, _) =
                    decode_image_bytes_meta(&original_bytes, &paths.normalized_dest, "原图")?;
                let decoded = image::load_from_memory_with_format(&original_bytes, format)
                    .map_err(|error| {
                        CoreError::Unsupported(format!(
                            "无法解析原图（{}）：{error}",
                            paths.normalized_dest
                        ))
                    })?;
                let orientation = crate::meta::orientation_bytes(&original_bytes);
                let image = crate::meta::apply_orientation(decoded, orientation);
                crate::render::render_image(&image)?
            };
            (
                paths.ext.clone(),
                rendered.width,
                rendered.height,
                rendered.palette,
                PreviewPlan::Bytes(rendered.png),
            )
        } else {
            let original_bytes = read_image_file(&paths.original, "原图文件")?;
            verify_prepared_bytes(&original_bytes, bytes, &sha256, &paths.normalized_dest)?;
            let (format, width, height, palette) =
                decode_image_bytes_meta(&original_bytes, &paths.normalized_dest, "原图")?;
            let ext = format_ext(format)
                .ok_or_else(|| {
                    CoreError::Unsupported(format!(
                        "不支持把该图片格式加入图库：{}",
                        paths.normalized_dest
                    ))
                })?
                .to_string();
            (ext, width, height, palette, PreviewPlan::None)
        };
        Ok(PreparedSource {
            dest: paths.normalized_dest,
            original_path: paths.original,
            ext,
            original_filename: paths.original_filename,
            sha256,
            bytes,
            width,
            height,
            palette,
            preview_plan,
        })
    }

    fn build_gallery_item(
        article: &ItemJson,
        prepared: &PreparedSource,
        source_ref: ItemSourceRef,
        id: ItemId,
        added_at: i64,
    ) -> ItemJson {
        let clean_opt = |value: &Option<String>| -> Option<String> {
            value
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(ToOwned::to_owned)
        };
        let title = {
            let from_article = article.title.trim();
            if from_article.is_empty() {
                Path::new(&prepared.original_filename)
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .filter(|stem| !stem.is_empty())
                    .unwrap_or("未命名")
                    .to_string()
            } else {
                from_article.to_string()
            }
        };
        ItemJson {
            schema_version: crate::model::ITEM_SCHEMA_VERSION,
            id,
            title,
            note: String::new(),
            tags: Vec::new(),
            folders: Vec::new(),
            favorite: false,
            kind: ItemKind::Image,
            status: ItemStatus::Inbox,
            added_at: crate::util::ms_to_rfc3339(added_at),
            original_filename: prepared.original_filename.clone(),
            ext: prepared.ext.clone(),
            bytes: prepared.bytes,
            width: prepared.width,
            height: prepared.height,
            sha256: prepared.sha256.clone(),
            palette: prepared.palette.clone(),
            palette_version: crate::palette::VERSION,
            source_path: None,
            source_url: clean_opt(&article.source_url),
            source_open_url: None,
            author: clean_opt(&article.author),
            published_at: clean_opt(&article.published_at),
            excerpt: clean_opt(&article.excerpt),
            reading_min: 0,
            duration_ms: 0,
            platform: None,
            media_url: None,
            expected_bytes: None,
            video_file: None,
            videos: Vec::new(),
            cover: None,
            cover_derived: false,
            inline_images: Vec::new(),
            image_widths: std::collections::BTreeMap::new(),
            site_icon: None,
            author_avatar: None,
            render: prepared
                .preview_plan
                .is_some()
                .then(|| "files/render.png".to_string()),
            read: true,
            read_progress: 0.0,
            highlights: Vec::new(),
            image_notes: Vec::new(),
            video_notes: Vec::new(),
            failed_images: Vec::new(),
            failed_images_dismissed: false,
            deleted_at: None,
            exif: None,
            quiet_doc: None,
            rating: 0,
            sources: vec![source_ref],
            template: None,
            is_live_photo: false,
            live_photo_video: None,
            updated_at: None,
            rev: 0,
            chat: None,
            extra: Default::default(),
        }
    }

    /// 只读探测：解析路径并计算原图哈希，不解码图片、不生成预览、不写库。
    fn readonly_image_lookup(
        &self,
        article: &ItemJson,
        article_dir: &Path,
        dest: &str,
    ) -> Result<Option<(ItemId, bool, bool)>> {
        let paths = resolve_paths(article_dir, article, dest)?;
        let (bytes, sha256) = hash_file(&paths.original, "原图文件")?;
        if bytes == 0 {
            return Err(CoreError::Unsupported(format!(
                "原图文件为空：{}",
                paths.normalized_dest
            )));
        }
        if paths.png_sha8_check && !sha256.starts_with(&paths.stem.to_ascii_lowercase()) {
            return Err(CoreError::Unsupported(format!(
                "无法确认原图，未加入图库：{} 的文件名与内容哈希不一致，可能是缺少同名原件的预览图",
                paths.normalized_dest
            )));
        }
        let Some(existing) = self.find_existing_gallery_image(&sha256)? else {
            return Ok(None);
        };
        // 仅当同图条目里已记录当前库、当前文章、当前目标的出处时，才算“已记入当前出处”。
        let source_recorded = existing.sources.iter().any(|source| {
            source.library_id == self.library_id
                && source.article_id == article.id
                && source.dest == paths.normalized_dest
        });
        Ok(Some((existing.id, existing.trashed, source_recorded)))
    }

    pub(crate) fn article_image_statuses_impl(
        &self,
        article_id: &ItemId,
        dests: &[String],
    ) -> Result<Vec<ArticleImageStatus>> {
        let (article, article_dir) = self.adopt_article_context(article_id)?;
        let mut out = Vec::with_capacity(dests.len());
        for dest in dests {
            let state = match self.readonly_image_lookup(&article, &article_dir, dest) {
                Ok(Some((id, trashed, source_recorded))) => {
                    if trashed {
                        ArticleImageState::InTrash { id }
                    } else if source_recorded {
                        ArticleImageState::InGallery { id }
                    } else {
                        ArticleImageState::InGalleryUnlinked { id }
                    }
                }
                Ok(None) => ArticleImageState::Available,
                Err(error) => ArticleImageState::Unusable {
                    reason: error.to_string(),
                },
            };
            out.push(ArticleImageStatus {
                dest: dest.clone(),
                state,
            });
        }
        Ok(out)
    }

    /// 为已有图库图片追加出处：仅由采纳流程在写锁内调用；重复出处不重复写盘。
    fn append_source_ref(&self, id: &ItemId, source_ref: &ItemSourceRef) -> Result<()> {
        let located = self.locate(id)?;
        let mut item = crate::model::read_item_json(&located.dir)?;
        if item.sources.iter().any(|existing| {
            existing.library_id == source_ref.library_id
                && existing.article_id == source_ref.article_id
                && existing.dest == source_ref.dest
        }) {
            return Ok(());
        }
        item.sources.push(source_ref.clone());
        let was_dirty = self.mark_dirty()?;
        #[cfg(test)]
        if FAIL_NEXT_APPEND_SOURCE_WRITE.with(|flag| flag.replace(false)) {
            return Err(CoreError::Io(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "测试注入：补出处写入失败",
            )));
        }
        crate::model::write_item_json(&located.dir, &item)?;
        self.db()?.update_fields(&item, located.trashed)?;
        self.finish_mutation(was_dirty)?;
        Ok(())
    }

    /// 用户确认后恢复回收站同图条目，并一次幂等补齐当前库出处。
    ///
    /// 先核验目标条目的存储哈希与磁盘真实原件都和当前正文配图一致；异源、损坏或
    /// 缺失一律拒绝，不恢复、不改写任何文件。恢复成功后若补出处失败，下次重试仍可
    /// 在已恢复的条目上幂等补齐。
    pub(crate) fn restore_adopted_image_impl(
        &self,
        article_id: &ItemId,
        dest: &str,
        item_id: &ItemId,
    ) -> Result<()> {
        let _guard = self.write_guard()?;
        let (article, article_dir) = self.adopt_article_context(article_id)?;
        let prepared = self.prepare_article_image(&article, &article_dir, dest)?;
        let located = self.locate(item_id)?;
        let item = crate::model::read_item_json(&located.dir)?;
        if item.kind != ItemKind::Image || item.id != *item_id {
            return Err(CoreError::Unsupported(
                "目标条目不是可恢复的图库图片，未恢复".to_string(),
            ));
        }
        let original = super::original_file(&located.dir).ok_or_else(|| {
            CoreError::Unsupported("图库条目缺少可核验的原件，未恢复".to_string())
        })?;
        let (actual_len, actual_sha) = hash_file(&original, "图库原件")?;
        if !item.sha256.eq_ignore_ascii_case(&prepared.sha256)
            || actual_len != prepared.bytes
            || !actual_sha.eq_ignore_ascii_case(&prepared.sha256)
        {
            return Err(CoreError::Unsupported(
                "回收站条目的原件与当前剪藏配图不一致，未恢复".to_string(),
            ));
        }
        if located.trashed {
            self.restore_one_locked(item_id)?;
        }
        let source_ref = ItemSourceRef {
            library_id: self.library_id.clone(),
            article_id: article.id.clone(),
            dest: prepared.dest.clone(),
        };
        self.append_source_ref(item_id, &source_ref)?;
        Ok(())
    }

    pub(crate) fn adopt_article_image_impl(
        &self,
        article_id: &ItemId,
        dest: &str,
    ) -> Result<AdoptImageOutcome> {
        let hooks = default_hooks();
        self.adopt_or_copy_with(article_id, dest, AdoptMode::Link, &hooks)
    }

    pub(crate) fn save_article_image_copy_impl(
        &self,
        article_id: &ItemId,
        dest: &str,
    ) -> Result<AdoptImageOutcome> {
        let hooks = default_hooks();
        self.adopt_or_copy_with(article_id, dest, AdoptMode::Copy, &hooks)
    }

    fn adopt_or_copy_with(
        &self,
        article_id: &ItemId,
        dest: &str,
        mode: AdoptMode,
        hooks: &FsHooks<'_>,
    ) -> Result<AdoptImageOutcome> {
        let _guard = self.write_guard()?;
        let (article, article_dir) = self.adopt_article_context(article_id)?;
        let prepared = self.prepare_article_image(&article, &article_dir, dest)?;
        let source_ref = ItemSourceRef {
            library_id: self.library_id.clone(),
            article_id: article.id.clone(),
            dest: prepared.dest.clone(),
        };
        if let Some(existing) = self.find_existing_gallery_image(&prepared.sha256)? {
            if existing.trashed {
                return Ok(AdoptImageOutcome::InTrash { id: existing.id });
            }
            // 同一张原图从另一篇剪藏再次加入：不新建条目，补记一条出处（多出处）。
            self.append_source_ref(&existing.id, &source_ref)?;
            return Ok(AdoptImageOutcome::AlreadyInGallery { id: existing.id });
        }
        let added_at = crate::util::now_ms();
        let id = crate::util::new_id("cap");
        let item = Self::build_gallery_item(&article, &prepared, source_ref, id.clone(), added_at);
        let final_dir = crate::util::item_dir(&self.root, added_at, &id);
        let was_dirty = self.mark_dirty()?;
        let result = (|| -> std::result::Result<(), EntryFailure> {
            let files_dir = final_dir.join("files");
            fs::create_dir_all(&files_dir).map_err(|error| {
                EntryFailure::Error(io_context(
                    error.kind(),
                    format!("创建图库条目目录失败：{error}"),
                ))
            })?;
            let original_target = files_dir.join(format!("original.{}", prepared.ext));
            match mode {
                AdoptMode::Link => match (hooks.link)(&prepared.original_path, &original_target) {
                    Ok(()) => {}
                    Err(error) if link_error_unsupported(&error, &original_target) => {
                        return Err(EntryFailure::LinkUnsupported(format!(
                            "当前磁盘或文件系统不支持硬链接共用原图（{error}）"
                        )));
                    }
                    Err(error) => {
                        return Err(EntryFailure::Error(io_context(
                            error.kind(),
                            format!("硬链接原图到图库失败：{error}"),
                        )));
                    }
                },
                AdoptMode::Copy => {
                    let copied = (hooks.copy)(&prepared.original_path, &original_target).map_err(
                        |error| {
                            EntryFailure::Error(io_context(
                                error.kind(),
                                format!("复制原图到图库失败：{error}"),
                            ))
                        },
                    )?;
                    if copied != prepared.bytes {
                        return Err(EntryFailure::Error(CoreError::Unsupported(format!(
                            "复制原图不完整：预期 {} 字节，实际 {copied} 字节",
                            prepared.bytes
                        ))));
                    }
                }
            }
            // 复制后与硬链接建立后都复核目标字节哈希：防止准备与落盘之间被同大小换图，
            // 也防止复制钩子只写对长度却写了另一份内容。校验失败统一走回滚。
            verify_entry_file(
                &original_target,
                prepared.bytes,
                &prepared.sha256,
                "原图",
            )?;
            match &prepared.preview_plan {
                PreviewPlan::None => {}
                PreviewPlan::Link { path, len, sha256 } => {
                    let target = files_dir.join("render.png");
                    match mode {
                        AdoptMode::Link => match (hooks.link)(path, &target) {
                            Ok(()) => {}
                            Err(error) if link_error_unsupported(&error, &target) => {
                                return Err(EntryFailure::LinkUnsupported(format!(
                                    "当前磁盘或文件系统不支持硬链接共用派生预览（{error}）"
                                )));
                            }
                            Err(error) => {
                                return Err(EntryFailure::Error(io_context(
                                    error.kind(),
                                    format!("硬链接派生预览到图库失败：{error}"),
                                )));
                            }
                        },
                        AdoptMode::Copy => {
                            let copied = (hooks.copy)(path, &target).map_err(|error| {
                                EntryFailure::Error(io_context(
                                    error.kind(),
                                    format!("复制派生预览到图库失败：{error}"),
                                ))
                            })?;
                            if copied != *len {
                                return Err(EntryFailure::Error(CoreError::Unsupported(format!(
                                    "复制派生预览不完整：预期 {len} 字节，实际 {copied} 字节"
                                ))));
                            }
                        }
                    }
                    verify_entry_file(&target, *len, sha256, "派生预览")?;
                }
                PreviewPlan::Bytes(bytes) => {
                    crate::util::atomic_write(&files_dir.join("render.png"), bytes).map_err(
                        |error| {
                            EntryFailure::Error(io_context(
                                io::ErrorKind::Other,
                                format!("写入图库派生预览失败：{error}"),
                            ))
                        },
                    )?;
                }
            }
            (hooks.write_item)(&final_dir, &item).map_err(|error| {
                EntryFailure::Error(io_context(
                    io::ErrorKind::Other,
                    format!("写入图库条目信息失败：{error}"),
                ))
            })?;
            self.db()
                .map_err(EntryFailure::Error)?
                .upsert(&item, false, None)
                .map_err(EntryFailure::Error)?;
            Ok(())
        })();

        match result {
            Ok(()) => {
                self.finish_mutation(was_dirty)?;
                Ok(AdoptImageOutcome::Added { id })
            }
            Err(EntryFailure::LinkUnsupported(reason)) => {
                remove_created_entry(&final_dir);
                let _ = self.finish_mutation(was_dirty);
                Ok(AdoptImageOutcome::LinkUnsupported { reason })
            }
            Err(EntryFailure::Error(error)) => {
                if let Ok(db) = self.db() {
                    let _ = db.delete(&id);
                }
                remove_created_entry(&final_dir);
                let _ = self.finish_mutation(was_dirty);
                Err(error)
            }
        }
    }
}

enum EntryFailure {
    LinkUnsupported(String),
    Error(CoreError),
}

/// 复核最终落盘文件，必须与准备阶段记录的长度和 SHA-256 完全一致。
fn verify_entry_file(
    path: &Path,
    expected_len: u64,
    expected_sha256: &str,
    label: &str,
) -> std::result::Result<(), EntryFailure> {
    let (len, sha) = crate::util::sha256_file(path).map_err(|error| {
        EntryFailure::Error(io_context(
            io::ErrorKind::Other,
            format!("校验{label}失败：{error}"),
        ))
    })?;
    if len != expected_len || sha != expected_sha256 {
        return Err(EntryFailure::Error(CoreError::Unsupported(format!(
            "{label}校验不一致：图库目标文件与准备时内容不一致，已回滚"
        ))));
    }
    Ok(())
}

fn remove_created_entry(final_dir: &Path) {
    let _ = fs::remove_dir_all(final_dir);
    if let Some(month) = final_dir.parent() {
        let _ = fs::remove_dir(month);
        if let Some(year) = month.parent() {
            let _ = fs::remove_dir(year);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Backend;
    use sha2::{Digest, Sha256};
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn png_bytes(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(width, height, image::Rgba(color));
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
            .unwrap();
        bytes
    }

    fn hex(bytes: &[u8]) -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    fn cap_dirs(root: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let Ok(years) = fs::read_dir(root) else {
            return out;
        };
        for year in years.flatten() {
            if !year.file_type().unwrap().is_dir() {
                continue;
            }
            let name = year.file_name();
            if !name.to_string_lossy().chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            for month in fs::read_dir(year.path()).unwrap().flatten() {
                if !month.file_type().unwrap().is_dir() {
                    continue;
                }
                for entry in fs::read_dir(month.path()).unwrap().flatten() {
                    if entry.file_name().to_string_lossy().starts_with("cap_")
                        && entry.path().join("item.json").is_file()
                    {
                        out.push(entry.path());
                    }
                }
            }
        }
        out.sort();
        out
    }

    fn write_article(
        root: &Path,
        id: &str,
        inline_path: &str,
        inline_images: serde_json::Value,
    ) -> PathBuf {
        let dir = root.join("2026").join("2026-12").join(id);
        let file = dir.join(inline_path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let item = serde_json::json!({
            "schema_version": 1,
            "id": id,
            "title": "单元文章",
            "kind": "article",
            "added_at": "2026-12-17T00:00:00.000Z",
            "original_filename": "content.md",
            "ext": "md",
            "bytes": 10,
            "width": 0,
            "height": 0,
            "sha256": "articlehash",
            "source_url": "https://example.com/unit",
            "author": "作者",
            "published_at": "2026-12-17",
            "excerpt": "摘要",
            "inline_images": inline_images,
        });
        fs::write(
            dir.join("item.json"),
            serde_json::to_vec_pretty(&item).unwrap(),
        )
        .unwrap();
        fs::write(
            dir.join("files").join("content.md"),
            format!("# 单元文章\n\n![图]({inline_path})\n").as_bytes(),
        )
        .unwrap();
        dir
    }

    fn png_article() -> (tempfile::TempDir, super::super::Fullfold, String, String) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("lib");
        let bytes = png_bytes(4, 3, [10, 120, 220, 255]);
        let name = format!("{}.png", &hex(&bytes)[..8]);
        let rel = format!("files/inline/{name}");
        write_article(
            &root,
            "cap_unit_article",
            &rel,
            serde_json::json!([{"path": rel, "width": 4, "height": 3}]),
        );
        let article_file = root
            .join("2026")
            .join("2026-12")
            .join("cap_unit_article")
            .join(&rel);
        fs::write(&article_file, &bytes).unwrap();
        let backend = super::super::Fullfold::open(&root).unwrap();
        (tmp, backend, "cap_unit_article".to_string(), rel)
    }

    fn svg_article() -> (tempfile::TempDir, super::super::Fullfold, String, String) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("lib");
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="30"><rect width="40" height="30" fill="#224488"/></svg>"##.as_bytes().to_vec();
        let stem = hex(&svg)[..8].to_string();
        let rel = format!("files/inline/{stem}.png");
        let dir = write_article(
            &root,
            "cap_unit_svg",
            &rel,
            serde_json::json!([{"path": rel, "width": 40, "height": 30}]),
        );
        fs::write(dir.join("files").join("inline").join(format!("{stem}.svg")), &svg).unwrap();
        fs::write(
            dir.join("files")
                .join("inline")
                .join(format!("{stem}.png")),
            png_bytes(40, 30, [30, 60, 120, 255]),
        )
        .unwrap();
        let backend = super::super::Fullfold::open(&root).unwrap();
        (tmp, backend, "cap_unit_svg".to_string(), rel)
    }

    #[test]
    fn link_error_classification_is_narrow() {
        let probe = Path::new("probe");
        assert!(link_error_unsupported(
            &io::Error::new(io::ErrorKind::Unsupported, "x"),
            probe
        ));
        assert!(link_error_unsupported(
            &io::Error::new(io::ErrorKind::CrossesDevices, "x"),
            probe
        ));
        assert!(!link_error_unsupported(
            &io::Error::new(io::ErrorKind::PermissionDenied, "x"),
            probe
        ));
        assert!(!link_error_unsupported(
            &io::Error::new(io::ErrorKind::AlreadyExists, "x"),
            probe
        ));
        #[cfg(windows)]
        {
            assert!(link_error_unsupported(
                &io::Error::from_raw_os_error(1),
                probe
            ));
            assert!(link_error_unsupported(
                &io::Error::from_raw_os_error(50),
                probe
            ));
            assert!(link_error_unsupported(
                &io::Error::from_raw_os_error(17),
                probe
            ));
            assert!(!link_error_unsupported(
                &io::Error::from_raw_os_error(5),
                probe
            ));
        }
        #[cfg(unix)]
        {
            assert!(link_error_unsupported(
                &io::Error::from_raw_os_error(18),
                probe
            ));
            assert!(link_error_unsupported(
                &io::Error::from_raw_os_error(95),
                probe
            ));
            assert!(!link_error_unsupported(
                &io::Error::from_raw_os_error(13),
                probe
            ));
            // 未知文件系统上的 EPERM 不能当成「不支持共用」。
            assert!(!link_error_unsupported(
                &io::Error::from_raw_os_error(1),
                probe
            ));
        }
        #[cfg(target_os = "linux")]
        {
            let eperm = io::Error::from_raw_os_error(1);
            assert!(link_error_unsupported_on_fs(&eperm, Some(0x4d44)));
            assert!(link_error_unsupported_on_fs(&eperm, Some(0x2011bab0)));
            assert!(link_error_unsupported_on_fs(&eperm, Some(0x9660)));
            assert!(link_error_unsupported_on_fs(&eperm, Some(0x15013346)));
            assert!(!link_error_unsupported_on_fs(&eperm, Some(0xef53)));
            assert!(!link_error_unsupported_on_fs(&eperm, None));
            assert!(!link_error_unsupported_on_fs(
                &io::Error::from_raw_os_error(13),
                Some(0x2011bab0)
            ));
        }
    }

    #[test]
    fn normalize_dest_accepts_only_article_image_layouts() {
        assert_eq!(
            normalize_article_dest("files/inline/ab.png").unwrap(),
            "files/inline/ab.png"
        );
        assert_eq!(
            normalize_article_dest("files/inline/a%20b.png").unwrap(),
            "files/inline/a b.png"
        );
        assert_eq!(
            normalize_article_dest("files/cover.jpg").unwrap(),
            "files/cover.jpg"
        );
        for bad in [
            "",
            "../x.png",
            "files/../x.png",
            "files/inline/../cover.png",
            "files/inline/",
            "files/inline/a/b.png",
            "https://example.com/a.png",
            "data:image/png;base64,AA",
            "files/snapshot.html",
            "files/cover",
            "files/inline/a\\b.png",
            "C:/x.png",
            "/files/inline/x.png",
        ] {
            assert!(normalize_article_dest(bad).is_err(), "应拒绝：{bad}");
        }
    }

    #[test]
    fn link_unsupported_is_explicit_without_copy_or_residue() {
        let (tmp, backend, article_id, dest) = png_article();
        let root = tmp.path().join("lib");
        let link = |_src: &Path, _dst: &Path| -> io::Result<()> {
            Err(io::Error::new(io::ErrorKind::Unsupported, "not supported"))
        };
        let hooks = FsHooks {
            link: &link,
            copy: &fs_copy,
            write_item: &fs_write_item,
        };
        let outcome = backend
            .adopt_or_copy_with(&article_id, &dest, AdoptMode::Link, &hooks)
            .unwrap();
        let AdoptImageOutcome::LinkUnsupported { reason } = outcome else {
            panic!("不支持共用应返回 LinkUnsupported：{outcome:?}");
        };
        assert!(reason.contains("不支持"), "{reason}");
        assert_eq!(cap_dirs(&root).len(), 1, "不得新建条目或复制回退");
        assert_eq!(backend.counts().unwrap().all, 1);
        let original = root.join("2026/2026-12/cap_unit_article").join(&dest);
        assert_eq!(
            fs::read(&original).unwrap(),
            png_bytes(4, 3, [10, 120, 220, 255]),
            "文章原件保持不变"
        );
    }

    #[test]
    fn permission_link_failure_returns_error_and_rolls_back() {
        let (tmp, backend, article_id, dest) = png_article();
        let root = tmp.path().join("lib");
        let link = |_src: &Path, _dst: &Path| -> io::Result<()> {
            Err(io::Error::new(io::ErrorKind::PermissionDenied, "denied"))
        };
        let hooks = FsHooks {
            link: &link,
            copy: &fs_copy,
            write_item: &fs_write_item,
        };
        let error = backend
            .adopt_or_copy_with(&article_id, &dest, AdoptMode::Link, &hooks)
            .unwrap_err();
        assert!(error.to_string().contains("硬链接原图到图库失败"), "{error}");
        assert_eq!(cap_dirs(&root).len(), 1, "真实失败必须回滚无残留");
        assert_eq!(backend.counts().unwrap().all, 1);
    }

    #[test]
    fn preview_link_failure_rolls_back_original_link() {
        let (tmp, backend, article_id, dest) = svg_article();
        let root = tmp.path().join("lib");
        let calls = AtomicUsize::new(0);
        let link = |src: &Path, dst: &Path| -> io::Result<()> {
            let n = calls.fetch_add(1, Ordering::SeqCst);
            if n == 1 {
                Err(io::Error::new(io::ErrorKind::PermissionDenied, "denied"))
            } else {
                fs::hard_link(src, dst)
            }
        };
        let hooks = FsHooks {
            link: &link,
            copy: &fs_copy,
            write_item: &fs_write_item,
        };
        let error = backend
            .adopt_or_copy_with(&article_id, &dest, AdoptMode::Link, &hooks)
            .unwrap_err();
        assert!(error.to_string().contains("硬链接派生预览"), "{error}");
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(cap_dirs(&root).len(), 1, "已建的原图链接随目录一同回滚");
        assert_eq!(backend.counts().unwrap().all, 1);
    }

    #[test]
    fn item_json_write_failure_rolls_back_entry_files() {
        let (tmp, backend, article_id, dest) = png_article();
        let root = tmp.path().join("lib");
        let link = |src: &Path, dst: &Path| fs::hard_link(src, dst);
        let write_fail = |_dir: &Path, _item: &ItemJson| {
            Err(CoreError::Corrupt("模拟 item.json 写入失败".to_string()))
        };
        let hooks = FsHooks {
            link: &link,
            copy: &fs_copy,
            write_item: &write_fail,
        };
        let error = backend
            .adopt_or_copy_with(&article_id, &dest, AdoptMode::Link, &hooks)
            .unwrap_err();
        assert!(error.to_string().contains("写入图库条目信息失败"), "{error}");
        assert_eq!(cap_dirs(&root).len(), 1, "item.json 失败不得留半成品目录");
        assert_eq!(backend.counts().unwrap().all, 1);
    }

    #[test]
    fn copy_failure_and_short_copy_roll_back() {
        let (tmp, backend, article_id, dest) = png_article();
        let root = tmp.path().join("lib");
        let link = |src: &Path, dst: &Path| fs::hard_link(src, dst);
        let copy_fail = |_src: &Path, _dst: &Path| -> io::Result<u64> {
            Err(io::Error::new(io::ErrorKind::PermissionDenied, "denied"))
        };
        let hooks = FsHooks {
            link: &link,
            copy: &copy_fail,
            write_item: &fs_write_item,
        };
        let error = backend
            .adopt_or_copy_with(&article_id, &dest, AdoptMode::Copy, &hooks)
            .unwrap_err();
        assert!(error.to_string().contains("复制原图到图库失败"), "{error}");
        assert_eq!(cap_dirs(&root).len(), 1);

        let copy_short = |_src: &Path, _dst: &Path| -> io::Result<u64> { Ok(1) };
        let hooks = FsHooks {
            link: &link,
            copy: &copy_short,
            write_item: &fs_write_item,
        };
        let error = backend
            .adopt_or_copy_with(&article_id, &dest, AdoptMode::Copy, &hooks)
            .unwrap_err();
        assert!(error.to_string().contains("复制原图不完整"), "{error}");
        assert_eq!(cap_dirs(&root).len(), 1);
    }

    #[test]
    fn orphan_derived_png_is_rejected_as_unknown_original() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("lib");
        // 8 位十六进制命名，但 PNG 自身哈希前缀不等于文件名：属于无原件的派生预览。
        let rel = "files/inline/deadbeef.png".to_string();
        let dir = write_article(
            &root,
            "cap_unit_orphan",
            &rel,
            serde_json::json!([{"path": rel, "width": 4, "height": 3}]),
        );
        fs::write(
            dir.join(&rel),
            png_bytes(4, 3, [1, 2, 3, 255]),
        )
        .unwrap();
        let backend = super::super::Fullfold::open(&root).unwrap();
        let status = backend
            .article_image_statuses(&"cap_unit_orphan".to_string(), &[rel.clone()])
            .unwrap();
        let ArticleImageState::Unusable { reason } = &status[0].state else {
            panic!("无法确认原图必须不可用：{status:?}");
        };
        assert!(reason.contains("无法确认原图"), "{reason}");
        let error = backend
            .adopt_article_image(&"cap_unit_orphan".to_string(), &rel)
            .unwrap_err();
        assert!(error.to_string().contains("无法确认原图"), "{error}");
        assert_eq!(cap_dirs(&root).len(), 1, "不得把派生 PNG 当原图入库");
    }
    fn write_article_custom(
        root: &Path,
        id: &str,
        content: &str,
        inline_images: serde_json::Value,
        cover: Option<&str>,
    ) -> PathBuf {
        let dir = root.join("2026").join("2026-12").join(id);
        fs::create_dir_all(dir.join("files/inline")).unwrap();
        let mut item = serde_json::json!({
            "schema_version": 1,
            "id": id,
            "title": "复核文章",
            "kind": "article",
            "added_at": "2026-12-17T00:00:00.000Z",
            "original_filename": "content.md",
            "ext": "md",
            "bytes": content.len(),
            "width": 0,
            "height": 0,
            "sha256": "articlehash",
            "source_url": "https://example.com/review",
            "author": null,
            "published_at": null,
            "excerpt": null,
            "cover": cover,
            "inline_images": inline_images,
        });
        if cover.is_none() {
            item.as_object_mut().unwrap().remove("cover");
        }
        fs::write(
            dir.join("item.json"),
            serde_json::to_vec_pretty(&item).unwrap(),
        )
        .unwrap();
        fs::write(dir.join("files").join("content.md"), content.as_bytes()).unwrap();
        dir
    }

    #[test]
    fn review_cover_png_without_original_is_rejected() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("lib");
        let rel = "files/cover.png";
        let dir = write_article_custom(
            &root,
            "cap_review_cover",
            "![封面](files/cover.png)\n",
            serde_json::json!([{"path": rel, "width": 4, "height": 3}]),
            Some(rel),
        );
        fs::write(dir.join(rel), png_bytes(4, 3, [10, 20, 30, 255])).unwrap();
        let backend = super::super::Fullfold::open(&root).unwrap();
        let status = backend
            .article_image_statuses(&"cap_review_cover".to_string(), &[rel.to_string()])
            .unwrap();
        let ArticleImageState::Unusable { reason } = &status[0].state else {
            panic!("只剩 cover.png 时无法确认原图，必须不可用：{status:?}");
        };
        assert!(reason.contains("无法确认原图"), "{reason}");
        let error = backend
            .adopt_article_image(&"cap_review_cover".to_string(), rel)
            .unwrap_err();
        assert!(error.to_string().contains("无法确认原图"), "{error}");
        assert_eq!(cap_dirs(&root).len(), 1);
        assert_eq!(backend.counts().unwrap().all, 1);

        // 非哈希命名的旧内联 PNG 同样不能臆断为真原图。
        let root2 = tmp.path().join("lib2");
        let rel2 = "files/inline/legacy-name.png";
        let dir2 = write_article_custom(
            &root2,
            "cap_review_legacy_png",
            "![旧图](files/inline/legacy-name.png)\n",
            serde_json::json!([{"path": rel2, "width": 4, "height": 3}]),
            None,
        );
        fs::write(dir2.join(rel2), png_bytes(4, 3, [50, 60, 70, 255])).unwrap();
        let backend2 = super::super::Fullfold::open(&root2).unwrap();
        let error = backend2
            .adopt_article_image(&"cap_review_legacy_png".to_string(), rel2)
            .unwrap_err();
        assert!(error.to_string().contains("无法确认原图"), "{error}");
        assert_eq!(cap_dirs(&root2).len(), 1);
    }

    #[test]
    fn review_complete_cover_derived_pair_still_adopts_real_original() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("lib");
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="30"><rect width="40" height="30" fill="#224488"/></svg>"##.as_bytes().to_vec();
        let dir = write_article_custom(
            &root,
            "cap_review_cover_pair",
            "![封面](files/cover.png)\n",
            serde_json::json!([{"path": "files/cover.png", "width": 40, "height": 30}]),
            Some("files/cover.png"),
        );
        fs::write(dir.join("files/cover.svg"), &svg).unwrap();
        fs::write(dir.join("files/cover.png"), png_bytes(40, 30, [30, 60, 120, 255])).unwrap();
        let backend = super::super::Fullfold::open(&root).unwrap();
        let outcome = backend
            .adopt_article_image(&"cap_review_cover_pair".to_string(), "files/cover.png")
            .unwrap();
        let AdoptImageOutcome::Added { id } = outcome else {
            panic!("完整派生对应以 SVG 原件入库：{outcome:?}");
        };
        let gallery = backend.item(&id).unwrap();
        assert_eq!(gallery.ext, "svg");
        assert_eq!(gallery.sha256, hex(&svg));
        assert_eq!(gallery.bytes, svg.len() as u64);
    }

    #[test]
    fn review_legacy_unreferenced_residual_is_rejected_in_both_modes() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("lib");
        let png = png_bytes(4, 3, [80, 90, 100, 255]);
        let name = format!("{}.png", &hex(&png)[..8]);
        let rel = format!("files/inline/{name}");
        // 没有 inline_images / cover 记录，正文也不引用该图（只在普通文本里出现文件名）。
        let dir = write_article_custom(
            &root,
            "cap_review_residual",
            &format!("# 旧文章\n\n这里只是文字提到 {rel}，不是图片语法。\n"),
            serde_json::json!([]),
            None,
        );
        fs::write(dir.join(&rel), &png).unwrap();
        let backend = super::super::Fullfold::open(&root).unwrap();
        let err = backend
            .adopt_article_image(&"cap_review_residual".to_string(), &rel)
            .unwrap_err();
        assert!(err.to_string().contains("不是当前正文引用"), "{err}");
        let copy_err = backend
            .save_article_image_copy(&"cap_review_residual".to_string(), &rel)
            .unwrap_err();
        assert!(copy_err.to_string().contains("不是当前正文引用"), "{copy_err}");
        assert_eq!(cap_dirs(&root).len(), 1, "两种模式都不得产生新条目或残留");
        assert_eq!(backend.counts().unwrap().all, 1);

        // 旧正文确实以图片语法引用、且 PNG 自哈希核对通过：保留为有依据的真 PNG 正例。
        fs::write(
            dir.join("files").join("content.md"),
            format!("![旧图]({rel})\n").as_bytes(),
        )
        .unwrap();
        let outcome = backend
            .adopt_article_image(&"cap_review_residual".to_string(), &rel)
            .unwrap();
        let AdoptImageOutcome::Added { id } = outcome else {
            panic!("正文真实引用且有哈希依据的旧 PNG 应可入库：{outcome:?}");
        };
        let gallery = backend.item(&id).unwrap();
        assert_eq!(gallery.sha256, hex(&png));
    }

    #[test]
    fn review_copy_same_size_wrong_content_rolls_back() {
        let (tmp, backend, article_id, dest) = png_article();
        let root = tmp.path().join("lib");
        let link = |src: &Path, dst: &Path| fs::hard_link(src, dst);
        let copy_wrong = |src: &Path, dst: &Path| -> io::Result<u64> {
            let mut bytes = fs::read(src)?;
            let len = bytes.len() as u64;
            let ix = bytes.len() / 2;
            bytes[ix] ^= 0x01;
            fs::write(dst, &bytes)?;
            Ok(len)
        };
        let hooks = FsHooks {
            link: &link,
            copy: &copy_wrong,
            write_item: &fs_write_item,
        };
        let error = backend
            .adopt_or_copy_with(&article_id, &dest, AdoptMode::Copy, &hooks)
            .unwrap_err();
        assert!(error.to_string().contains("校验"), "{error}");
        assert_eq!(cap_dirs(&root).len(), 1, "副本内容不一致必须回滚无残留");
        assert_eq!(backend.counts().unwrap().all, 1);
    }

    #[test]
    fn review_link_replacement_window_rolls_back() {
        let (tmp, backend, article_id, dest) = png_article();
        let root = tmp.path().join("lib");
        let link_replace = |src: &Path, dst: &Path| -> io::Result<()> {
            let mut bytes = fs::read(src)?;
            let ix = bytes.len() / 2;
            bytes[ix] ^= 0x01;
            fs::write(src, &bytes)?;
            fs::hard_link(src, dst)
        };
        let hooks = FsHooks {
            link: &link_replace,
            copy: &fs_copy,
            write_item: &fs_write_item,
        };
        let error = backend
            .adopt_or_copy_with(&article_id, &dest, AdoptMode::Link, &hooks)
            .unwrap_err();
        assert!(error.to_string().contains("校验"), "{error}");
        assert_eq!(cap_dirs(&root).len(), 1, "链接后内容不一致必须回滚无残留");
        assert_eq!(backend.counts().unwrap().all, 1);
    }

    #[test]
    fn review_copy_preview_same_size_wrong_content_rolls_back() {
        let (tmp, backend, article_id, dest) = svg_article();
        let root = tmp.path().join("lib");
        let link = |src: &Path, dst: &Path| fs::hard_link(src, dst);
        let copy_preview_wrong = |src: &Path, dst: &Path| -> io::Result<u64> {
            let is_preview = dst
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name == "render.png");
            if !is_preview {
                return fs::copy(src, dst);
            }
            let mut bytes = fs::read(src)?;
            let len = bytes.len() as u64;
            let ix = bytes.len() / 2;
            bytes[ix] ^= 0x01;
            fs::write(dst, &bytes)?;
            Ok(len)
        };
        let hooks = FsHooks {
            link: &link,
            copy: &copy_preview_wrong,
            write_item: &fs_write_item,
        };
        let error = backend
            .adopt_or_copy_with(&article_id, &dest, AdoptMode::Copy, &hooks)
            .unwrap_err();
        assert!(error.to_string().contains("校验"), "{error}");
        assert_eq!(cap_dirs(&root).len(), 1, "派生预览内容不一致必须整体回滚");
        assert_eq!(backend.counts().unwrap().all, 1);
    }

    #[test]
    fn review_link_preview_replacement_window_rolls_back() {
        let (tmp, backend, article_id, dest) = svg_article();
        let root = tmp.path().join("lib");
        let preview_links = AtomicUsize::new(0);
        let link_preview_replace = |src: &Path, dst: &Path| -> io::Result<()> {
            let is_preview = dst
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name == "render.png");
            if !is_preview {
                return fs::hard_link(src, dst);
            }
            preview_links.fetch_add(1, Ordering::SeqCst);
            let mut bytes = fs::read(src)?;
            let ix = bytes.len() / 2;
            bytes[ix] ^= 0x01;
            fs::write(src, &bytes)?;
            fs::hard_link(src, dst)
        };
        let hooks = FsHooks {
            link: &link_preview_replace,
            copy: &fs_copy,
            write_item: &fs_write_item,
        };
        let error = backend
            .adopt_or_copy_with(&article_id, &dest, AdoptMode::Link, &hooks)
            .unwrap_err();
        assert!(error.to_string().contains("校验"), "{error}");
        assert_eq!(preview_links.load(Ordering::SeqCst), 1);
        assert_eq!(cap_dirs(&root).len(), 1, "预览链接被替换必须回滚原图链接");
        assert_eq!(backend.counts().unwrap().all, 1);
    }


    #[test]
    fn restore_append_write_failure_is_retryable_from_reopened_article_without_browse_writes() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("lib");
        let bytes = png_bytes(4, 3, [18, 90, 200, 255]);
        let article_a = "cap_source_a".to_string();
        let article_b = "cap_source_b".to_string();
        let dest_a = format!("files/inline/{}.png", &hex(&bytes)[..8]);
        let dest_b = dest_a.clone();
        for (id, dest) in [(&article_a, dest_a.as_str()), (&article_b, dest_b.as_str())] {
            let dir = write_article(
                &root,
                id,
                dest,
                serde_json::json!([{"path": dest, "width": 4, "height": 3}]),
            );
            fs::write(dir.join(dest), &bytes).unwrap();
        }
        let backend = super::super::Fullfold::open(&root).unwrap();
        let AdoptImageOutcome::Added { id: gallery_id } =
            backend.adopt_article_image(&article_a, &dest_a).unwrap()
        else {
            panic!("首篇同图应新建图库条目");
        };
        backend.trash(&[gallery_id.clone()]).unwrap();
        let status = |backend: &super::super::Fullfold, article: &str, dest: &str| {
            backend
                .article_image_statuses(&article.to_string(), &[dest.to_string()])
                .unwrap()
                .into_iter()
                .next()
                .unwrap()
                .state
        };
        assert_eq!(
            status(&backend, &article_b, &dest_b),
            ArticleImageState::InTrash { id: gallery_id.clone() }
        );

        // 真实补出处写盘注入失败：恢复本身已成功，但 B 的出处没有落到 item.json。
        fail_next_append_source_write();
        let error = backend
            .restore_adopted_image(&article_b, &dest_b, &gallery_id)
            .unwrap_err();
        assert!(error.to_string().contains("测试注入"), "{error}");
        let restored = backend.item(&gallery_id).unwrap();
        assert!(restored.deleted_at.is_none(), "恢复本身已成功");
        assert_eq!(restored.sources.len(), 1, "补出处失败不得写入 B");
        assert_eq!(restored.sources[0].article_id, article_a);

        let gallery_dir = cap_dirs(&root)
            .into_iter()
            .find(|dir| dir.file_name().is_some_and(|name| name == gallery_id.as_str()))
            .unwrap();
        let item_json = gallery_dir.join("item.json");
        let before_browse = fs::read(&item_json).unwrap();
        assert_eq!(
            status(&backend, &article_b, &dest_b),
            ArticleImageState::InGalleryUnlinked { id: gallery_id.clone() },
            "仅凭哈希存在不能算已记入当前库文章出处"
        );
        assert_eq!(
            status(&backend, &article_a, &dest_a),
            ArticleImageState::InGallery { id: gallery_id.clone() },
            "已记录出处的来源保持已入库"
        );
        let catalog_entry = backend
            .clip_images()
            .unwrap()
            .entries
            .into_iter()
            .find(|entry| entry.article_id == article_b && entry.dest == dest_b.as_str())
            .unwrap();
        assert_eq!(catalog_entry.gallery_id, None, "目录只认已记录出处");
        assert_eq!(fs::read(&item_json).unwrap(), before_browse, "浏览/探测不得写库");

        // 切走重开文章/重开库后，哈希仍在但状态必须仍是待补出处，并保留重试入口。
        drop(backend);
        let backend = super::super::Fullfold::open(&root).unwrap();
        assert_eq!(
            status(&backend, &article_b, &dest_b),
            ArticleImageState::InGalleryUnlinked { id: gallery_id.clone() }
        );
        assert_eq!(backend.item(&gallery_id).unwrap().sources.len(), 1);

        // 显式重试：不新建条目，只补出处；已有其他来源与原件保持不变。
        let retried = backend.adopt_article_image(&article_b, &dest_b).unwrap();
        assert_eq!(
            retried,
            AdoptImageOutcome::AlreadyInGallery { id: gallery_id.clone() }
        );
        let sources = backend.item_sources(&gallery_id).unwrap();
        assert_eq!(sources.len(), 2);
        assert!(sources.iter().any(|source| source.article_id == article_a));
        assert!(sources.iter().any(|source| source.article_id == article_b));
        assert_eq!(
            status(&backend, &article_b, &dest_b),
            ArticleImageState::InGallery { id: gallery_id.clone() }
        );
        assert_eq!(
            status(&backend, &article_a, &dest_a),
            ArticleImageState::InGallery { id: gallery_id.clone() }
        );
        let catalog_entry = backend
            .clip_images()
            .unwrap()
            .entries
            .into_iter()
            .find(|entry| entry.article_id == article_b && entry.dest == dest_b.as_str())
            .unwrap();
        assert_eq!(catalog_entry.gallery_id.as_deref(), Some(gallery_id.as_str()));

        // 幂等重试：不会再写出处，也不破坏任何其他来源。
        let again = backend.adopt_article_image(&article_b, &dest_b).unwrap();
        assert_eq!(
            again,
            AdoptImageOutcome::AlreadyInGallery { id: gallery_id.clone() }
        );
        assert_eq!(backend.item(&gallery_id).unwrap().sources.len(), 2);
        assert_eq!(backend.item_sources(&gallery_id).unwrap().len(), 2);
    }

}
