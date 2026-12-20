//! 外部只读图库来源：Obsidian 库自动发现、默认附件目录解析，以及通用图片目录扫描。
//!
//! 三条硬边界：
//! - 只读：只做 `read_dir` / `metadata` / 图片头部解析，绝不写入、改名或删除源目录；
//! - 可回退：Obsidian 的 `attachmentFolderPath` 是「相对当前笔记」写法、为空或缺失时，
//!   回退扫描整个库，并跳过 `.obsidian` / `.git` / `.trash` / `node_modules` 等目录；
//! - 可解释：路径解析全部是纯函数，便于单元测试覆盖各种 Obsidian 常见写法。

use std::path::{Path, PathBuf};

#[cfg(not(target_family = "wasm"))]
use std::path::Component;
#[cfg(not(target_family = "wasm"))]
use std::collections::HashMap;
#[cfg(not(target_family = "wasm"))]
use std::sync::{Mutex, OnceLock};

#[cfg(not(target_family = "wasm"))]
use serde_json::Value;

#[cfg(not(target_family = "wasm"))]
use crate::quiet_gallery::{QuietGallery, QuietImage, ScanPhase, ScanProgress, is_image_ext, is_video_ext};

#[cfg(not(target_family = "wasm"))]
use crate::api::{CoreError, Result};

/// 一台机器上已登记的 Obsidian 库 + 解析后的扫描根。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObsidianVault {
    /// 库名（库根文件夹名；Obsidian 本身不另存展示名）。
    pub name: String,
    /// 库根绝对路径（挂载与持久化都用它）。
    pub root: PathBuf,
    /// 实际扫描根：默认素材/附件目录（存在时），否则就是库根。
    pub scan_root: PathBuf,
    /// `app.json` 里配置的原始 `attachmentFolderPath`（仅用于展示）。
    pub attachment_folder: Option<String>,
    /// `app.json` 里原始 `attachmentFolderPath` 原文（含 `./` 相对写法，供导出解析）。
    pub attachment_raw: Option<String>,
    /// 配置了明确子目录但目录不存在：展示「未找到，扫描整个库」。
    pub attachment_missing: bool,
}

impl ObsidianVault {
    /// 扫描根相对库根的子目录；`None` 表示整库扫描。
    pub fn attachment_rel(&self) -> Option<String> {
        self.scan_root
            .strip_prefix(&self.root)
            .ok()
            .filter(|rel| !rel.as_os_str().is_empty())
            .map(|rel| rel.to_string_lossy().replace('\\', "/"))
    }
}

/// `attachmentFolderPath` 的语义分类（纯函数结果）。
#[cfg(not(target_family = "wasm"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttachmentTarget {
    /// 空、`.`、`/` 或按当前笔记相对的 `./x` / `../x`：扫描整个库。
    VaultRoot,
    /// 明确的库内子目录（已做词法归一，保证仍在库内）。
    Subdir(PathBuf),
}

/// 解析 `attachmentFolderPath`：只保留「库内明确子目录」这一种可安全收窄的写法。
///
/// Obsidian 的取值习惯：
/// - `""` / `"."` / `"/"` → 库根；
/// - `"./assets"` / `"../assets"` → 相对当前笔记，无法在库级确定 → 回退整库；
/// - `"assets"` / `"/assets"` / `"Media/Images"` → 库内子目录。
#[cfg(not(target_family = "wasm"))]
pub fn attachment_target(raw: Option<&str>) -> AttachmentTarget {
    let Some(text) = raw else {
        return AttachmentTarget::VaultRoot;
    };
    let trimmed = text.trim().replace('\\', "/");
    if trimmed.is_empty() || trimmed == "." || trimmed == "./" || trimmed == "/" {
        return AttachmentTarget::VaultRoot;
    }
    // UNC 共享（`\\server\share` 形式）：绝不对网络共享做相对收窄，直接回退整库。
    if trimmed.starts_with("//") {
        return AttachmentTarget::VaultRoot;
    }
    // 相对笔记的写法（Obsidian 允许 `./` 前缀表示「当前笔记所在目录」）。
    if trimmed.starts_with("./") || trimmed.starts_with("../") {
        return AttachmentTarget::VaultRoot;
    }
    let rel = trimmed.trim_start_matches('/');
    if crate::util::has_windows_drive_prefix(rel) {
        return AttachmentTarget::VaultRoot;
    }
    let mut out = PathBuf::new();
    for comp in Path::new(rel).components() {
        match comp {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            // `..` / 盘符 / UNC：无法保证仍在库内，一律回退整库。
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return AttachmentTarget::VaultRoot;
            }
        }
    }
    if out.as_os_str().is_empty() {
        AttachmentTarget::VaultRoot
    } else {
        AttachmentTarget::Subdir(out)
    }
}

/// 从 `.obsidian/app.json` 文本读取 `attachmentFolderPath`（容忍 BOM 与未知字段）。
#[cfg(not(target_family = "wasm"))]
pub fn attachment_folder_from_app_json(text: &str) -> Option<String> {
    let cleaned = text.trim_start_matches('\u{feff}');
    let value: Value = serde_json::from_str(cleaned).ok()?;
    value
        .get("attachmentFolderPath")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|raw| !raw.is_empty())
        .map(ToOwned::to_owned)
}

/// 库内明确子目录存在时返回其绝对路径；其余情况返回 `None`（调用方回退库根）。
///
/// 安全边界：同时 canonicalize 库根与候选目录，要求真实路径仍在库根内；
/// 这样 `assets -> ../../outside` 之类符号链接/junction 不会被当作可扫描子目录，
/// 避免只读扫描意外越界到库外。
#[cfg(not(target_family = "wasm"))]
pub fn resolve_attachment_root(vault_root: &Path, raw: Option<&str>) -> Option<PathBuf> {
    use crate::quiet_gallery::strip_verbatim_path;
    let AttachmentTarget::Subdir(rel) = attachment_target(raw) else {
        return None;
    };
    let canonical_root = strip_verbatim_path(&std::fs::canonicalize(vault_root).ok()?);
    let candidate = vault_root.join(rel);
    let canonical_dir = strip_verbatim_path(&std::fs::canonicalize(&candidate).ok()?);
    if !canonical_dir.is_dir() || !canonical_dir.starts_with(&canonical_root) {
        return None;
    }
    Some(candidate)
}

/// 由库根构造挂载信息（读一次 `.obsidian/app.json`；读不到就整库扫描）。
#[cfg(not(target_family = "wasm"))]
pub fn vault_from_root(root: PathBuf) -> ObsidianVault {
    let app_json = std::fs::read_to_string(root.join(".obsidian").join("app.json")).ok();
    vault_from_parts(root, app_json.as_deref())
}

/// 纯装配函数：给定库根与 `app.json` 文本，算出扫描根与展示字段。
#[cfg(not(target_family = "wasm"))]
pub fn vault_from_parts(root: PathBuf, app_json: Option<&str>) -> ObsidianVault {
    let raw = app_json.and_then(attachment_folder_from_app_json);
    let configured_subdir = matches!(
        attachment_target(raw.as_deref()),
        AttachmentTarget::Subdir(_)
    );
    let resolved = resolve_attachment_root(&root, raw.as_deref());
    let scan_root = resolved.clone().unwrap_or_else(|| root.clone());
    ObsidianVault {
        name: root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Obsidian".to_string()),
        attachment_missing: configured_subdir && resolved.is_none(),
        attachment_folder: raw.clone().filter(|_| configured_subdir),
        attachment_raw: raw,
        root,
        scan_root,
    }
}

/// 重新读取库的附件配置并给出当前扫描根（Obsidian 仓库每次扫描前调用）。
#[cfg(not(target_family = "wasm"))]
pub fn obsidian_scan_root(vault_root: &Path) -> PathBuf {
    let app_json = std::fs::read_to_string(vault_root.join(".obsidian").join("app.json")).ok();
    let raw = app_json
        .as_deref()
        .and_then(attachment_folder_from_app_json);
    resolve_attachment_root(vault_root, raw.as_deref()).unwrap_or_else(|| vault_root.to_path_buf())
}

/// 网页演示没有本机文件系统：扫描根就是传入的库根。
#[cfg(target_family = "wasm")]
pub fn obsidian_scan_root(vault_root: &Path) -> PathBuf {
    vault_root.to_path_buf()
}

/// 网页演示没有本机文件系统：手动选择入口不会到达这里，仍给出可编译的空实现。
#[cfg(target_family = "wasm")]
pub fn vault_from_root(root: PathBuf) -> ObsidianVault {
    ObsidianVault {
        name: root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Obsidian".to_string()),
        scan_root: root.clone(),
        root,
        attachment_folder: None,
        attachment_raw: None,
        attachment_missing: false,
    }
}

/// Obsidian 全局配置 `obsidian.json` 的路径（按平台约定）。
#[cfg(not(target_family = "wasm"))]
pub fn obsidian_config_path() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        let appdata = std::env::var_os("APPDATA")?;
        if appdata.is_empty() {
            return None;
        }
        Some(
            PathBuf::from(appdata)
                .join("obsidian")
                .join("obsidian.json"),
        )
    }
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME")?;
        Some(
            PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("obsidian")
                .join("obsidian.json"),
        )
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
            if !xdg.is_empty() {
                return Some(PathBuf::from(xdg).join("obsidian").join("obsidian.json"));
            }
        }
        let home = std::env::var_os("HOME")?;
        Some(
            PathBuf::from(home)
                .join(".config")
                .join("obsidian")
                .join("obsidian.json"),
        )
    }
}

/// 解析 `obsidian.json`：兼容 `{"vaults": {"id": {"path": ...}}}` 与数组形态。
///
/// 纯函数、不碰文件系统；空路径、重复路径在这里就被过滤掉。
#[cfg(not(target_family = "wasm"))]
pub fn parse_vault_paths(text: &str) -> Vec<PathBuf> {
    let cleaned = text.trim_start_matches('\u{feff}');
    let Ok(value) = serde_json::from_str::<Value>(cleaned) else {
        return Vec::new();
    };
    let Some(vaults) = value.get("vaults") else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = Vec::new();
    let mut push = |path: &str| {
        let trimmed = path.trim();
        if trimmed.is_empty() {
            return;
        }
        let path = PathBuf::from(trimmed);
        let duplicate = out.iter().any(|existing| {
            if cfg!(windows) {
                existing
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&path.to_string_lossy())
            } else {
                existing == &path
            }
        });
        if !duplicate {
            out.push(path);
        }
    };
    match vaults {
        Value::Object(map) => {
            for entry in map.values() {
                if let Some(path) = entry.get("path").and_then(Value::as_str) {
                    push(path);
                }
            }
        }
        Value::Array(items) => {
            for entry in items {
                if let Some(path) = entry.get("path").and_then(Value::as_str) {
                    push(path);
                }
            }
        }
        _ => {}
    }
    out
}

/// 从指定配置文件发现库；目录不存在/不可读时返回空列表。
#[cfg(not(target_family = "wasm"))]
pub fn discover_vaults_from(config: &Path) -> Vec<ObsidianVault> {
    let Ok(text) = std::fs::read_to_string(config) else {
        return Vec::new();
    };
    let mut vaults: Vec<ObsidianVault> = parse_vault_paths(&text)
        .into_iter()
        .filter(|path| path.is_dir())
        .map(vault_from_root)
        .collect();
    vaults.sort_by(|a, b| {
        (
            a.name.to_lowercase(),
            a.root.to_string_lossy().to_lowercase(),
        )
            .cmp(&(
                b.name.to_lowercase(),
                b.root.to_string_lossy().to_lowercase(),
            ))
    });
    vaults
}

/// 发现本机 Obsidian 已登记且当前存在的库。
#[cfg(not(target_family = "wasm"))]
pub fn discover_vaults() -> Vec<ObsidianVault> {
    obsidian_config_path()
        .map(|config| discover_vaults_from(&config))
        .unwrap_or_default()
}

/// 网页演示没有本机 Obsidian 配置。
#[cfg(target_family = "wasm")]
pub fn discover_vaults() -> Vec<ObsidianVault> {
    Vec::new()
}

/// 扫描深度与条目安全上限：超大目录/深目录不把 UI 卡死，仍未入册的图片留在下次。
#[cfg(not(target_family = "wasm"))]
const MAX_SCAN_DEPTH: usize = 32;
#[cfg(not(target_family = "wasm"))]
const MAX_SCAN_ENTRIES: usize = 200_000;

/// 扫描层级：跳过隐藏目录、系统目录与常见生成目录（根目录本身不跳过）。
#[cfg(not(target_family = "wasm"))]
fn keep_entry(entry: &walkdir::DirEntry) -> bool {
    if entry.depth() == 0 || !entry.file_type().is_dir() {
        return true;
    }
    let name = entry.file_name().to_string_lossy();
    if name.starts_with('.') {
        return false;
    }
    let lower = name.to_ascii_lowercase();
    !matches!(
        lower.as_str(),
        "node_modules" | "$recycle.bin" | "system volume information" | "lost+found"
    )
}

#[cfg(not(target_family = "wasm"))]
fn rel_string(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    Some(rel.to_string_lossy().replace('\\', "/"))
}

#[cfg(not(target_family = "wasm"))]
fn mtime_ms(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 进程内有限的图片尺寸缓存：按路径 + mtime + 大小识别未变化文件，避免重复读头。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn cached_image_size(path: &Path, mtime: i64, size: u64) -> (u32, u32) {
    static CACHE: OnceLock<Mutex<HashMap<(PathBuf, i64, u64), (u32, u32)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let key = (path.to_path_buf(), mtime, size);
    if let Ok(guard) = cache.lock()
        && let Some(dim) = guard.get(&key).copied()
    {
        return dim;
    }
    let dim = crate::quiet_image_size::image_size(path).unwrap_or((0, 0));
    if let Ok(mut guard) = cache.lock() {
        if guard.len() >= 8192 {
            guard.clear();
        }
        guard.insert(key, dim);
    }
    dim
}

/// 启动计数专用轻量统计：只遍历文件名/后缀，不读图片头、不探测视频、不建图库。
#[cfg(not(target_family = "wasm"))]
pub fn count_images_lightweight(root: &Path) -> std::result::Result<usize, String> {
    let root = crate::quiet_gallery::strip_verbatim_path(
        &std::fs::canonicalize(root)
            .map_err(|e| format!("外部文件夹不可用（{}）：{e}", root.display()))?,
    );
    if !root.is_dir() {
        return Err(format!("外部文件夹不存在：{}", root.display()));
    }
    let mut count = 0usize;
    let mut seen = 0usize;
    for entry in walkdir::WalkDir::new(&root)
        .follow_links(false)
        .max_depth(MAX_SCAN_DEPTH)
        .into_iter()
        .filter_entry(keep_entry)
        .flatten()
    {
        seen += 1;
        if seen > MAX_SCAN_ENTRIES {
            break;
        }
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        if path
            .file_name()
            .map(|name| name.to_string_lossy().starts_with('.'))
            .unwrap_or(false)
        {
            continue;
        }
        let ext = path
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if is_image_ext(&ext) || is_video_ext(&ext) {
            count += 1;
        }
    }
    Ok(count)
}

/// 递归扫描一个普通图片文件夹 / Obsidian 库，所有图片都进「未归类」。
///
/// 与 Quiet 扫描共用 `QuietImage` 管线（尺寸、mtime、大小），裁剪/缩略图/主色/12 色筛选
/// 全部沿用现有实现；回调返回 `false` 立即取消且不返回半成品。
#[cfg(not(target_family = "wasm"))]
pub fn scan_images_with_progress(
    root: &Path,
    mut report: impl FnMut(&ScanProgress) -> bool,
) -> Result<QuietGallery> {
    let root =
        crate::quiet_gallery::strip_verbatim_path(&std::fs::canonicalize(root).map_err(|e| {
            CoreError::NotFound(format!("外部文件夹不可用（{}）：{e}", root.display()))
        })?);
    if !root.is_dir() {
        return Err(CoreError::NotFound(format!(
            "外部文件夹不存在：{}",
            root.display()
        )));
    }

    let walking = |images: usize| ScanProgress {
        phase: ScanPhase::Walking,
        images,
        docs_done: 0,
        docs_total: 0,
    };
    if !report(&walking(0)) {
        return Err(CoreError::Canceled);
    }

    let mut images: Vec<QuietImage> = Vec::new();
    let mut seen = 0usize;
    for entry in walkdir::WalkDir::new(&root)
        .follow_links(false)
        .max_depth(MAX_SCAN_DEPTH)
        .into_iter()
        .filter_entry(keep_entry)
        .flatten()
    {
        seen += 1;
        if seen > MAX_SCAN_ENTRIES {
            break;
        }
        if seen % 256 == 0 && !report(&walking(images.len())) {
            return Err(CoreError::Canceled);
        }
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        // macOS AppleDouble（`._photo.png`）与其它隐藏文件一律不入册。
        if path
            .file_name()
            .map(|name| name.to_string_lossy().starts_with('.'))
            .unwrap_or(false)
        {
            continue;
        }
        let ext = path
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let is_video = is_video_ext(&ext);
        if !is_image_ext(&ext) && !is_video {
            continue;
        }
        let Some(rel) = rel_string(&root, path) else {
            continue;
        };
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let mtime = mtime_ms(&meta);
        let size = meta.len();
        let (width, height) = if is_video {
            (0, 0)
        } else {
            cached_image_size(path, mtime, size)
        };
        images.push(QuietImage {
            name: path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            rel,
            mtime,
            size,
            width,
            height,
            is_video,
            is_screenshot: false,
            is_live_photo: false,
            duration_ms: 0,
            favorite: false,
            source_id: String::new(),
            source_tags: Vec::new(),
            source_folder: String::new(),
        });
    }
    if !report(&ScanProgress {
        phase: ScanPhase::Assembling,
        images: images.len(),
        docs_done: 0,
        docs_total: 0,
    }) {
        return Err(CoreError::Canceled);
    }

    images.sort_by(|a, b| {
        (a.name.to_lowercase(), a.rel.to_lowercase(), a.rel.as_str()).cmp(&(
            b.name.to_lowercase(),
            b.rel.to_lowercase(),
            b.rel.as_str(),
        ))
    });
    Ok(QuietGallery {
        groups: Vec::new(),
        total_images: images.len(),
        uncategorized: images,
        docs_total: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, text).unwrap();
    }

    fn tiny_png() -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(2, 2, image::Rgba([30, 120, 220, 255]));
        let mut out = Vec::new();
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    #[test]
    fn obsidian_json_parses_map_and_array_and_dedupes() {
        let map = r#"{
            "vaults": {
                "aaa": {"path": "/tmp/Vault", "ts": 1, "open": true},
                "bbb": {"path": "/tmp/Vault", "ts": 2},
                "ccc": {"path": "  "},
                "ddd": {"ts": 3}
            }
        }"#;
        let paths = parse_vault_paths(map);
        assert_eq!(paths.len(), 1);
        assert!(paths[0].ends_with("Vault"));

        let array = r#"{"vaults":[{"path":"/tmp/a"},{"path":"/tmp/b"}]}"#;
        assert_eq!(parse_vault_paths(array).len(), 2);
        assert!(parse_vault_paths("not json").is_empty());
        assert!(parse_vault_paths(r#"{"vaults":{}}"#).is_empty());
    }

    #[test]
    fn attachment_folder_path_forms_map_to_expected_targets() {
        use AttachmentTarget::{Subdir, VaultRoot};
        for raw in [
            None,
            Some(""),
            Some("."),
            Some("./"),
            Some("/"),
            Some("./attachments"),
        ] {
            assert_eq!(attachment_target(raw), VaultRoot, "raw={raw:?}");
        }
        assert_eq!(attachment_target(Some("../assets")), VaultRoot);
        assert_eq!(
            attachment_target(Some("assets")),
            Subdir(PathBuf::from("assets"))
        );
        assert_eq!(
            attachment_target(Some("/Media/Images/")),
            Subdir(PathBuf::from("Media").join("Images"))
        );
        assert_eq!(
            attachment_target(Some("assets\\photos\\")),
            Subdir(PathBuf::from("assets").join("photos"))
        );
        // 逃逸、盘符与 UNC 共享都不允许收窄扫描根。
        assert_eq!(attachment_target(Some("a/../../outside")), VaultRoot);
        assert_eq!(attachment_target(Some("C:\\photos")), VaultRoot);
        assert_eq!(attachment_target(Some("\\\\server\\share\\photos")), VaultRoot);
    }

    #[test]
    fn app_json_attachment_forms_are_read_tolerantly() {
        assert_eq!(
            attachment_folder_from_app_json(r##"{"attachmentFolderPath":"assets"}"##).as_deref(),
            Some("assets")
        );
        assert_eq!(
            attachment_folder_from_app_json("\u{feff}{\"attachmentFolderPath\":\" /Media \"}")
                .as_deref(),
            Some("/Media")
        );
        assert_eq!(
            attachment_folder_from_app_json(r#"{"attachmentFolderPath":""}"#),
            None
        );
        assert_eq!(
            attachment_folder_from_app_json(r#"{"newFileLocation":"folder"}"#),
            None
        );
        assert_eq!(attachment_folder_from_app_json("broken"), None);
    }

    #[test]
    fn vault_resolves_existing_attachment_dir_and_falls_back_when_missing() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("SecondBrain");
        std::fs::create_dir_all(root.join("assets")).unwrap();

        let vault = vault_from_parts(root.clone(), Some(r#"{"attachmentFolderPath":"assets"}"#));
        assert_eq!(vault.scan_root, root.join("assets"));
        assert_eq!(vault.attachment_folder.as_deref(), Some("assets"));
        assert_eq!(vault.attachment_rel().as_deref(), Some("assets"));
        assert!(!vault.attachment_missing);

        let missing = vault_from_parts(
            root.clone(),
            Some(r#"{"attachmentFolderPath":"attachments"}"#),
        );
        assert_eq!(missing.scan_root, root);
        assert!(missing.attachment_missing);

        let per_note =
            vault_from_parts(root.clone(), Some(r#"{"attachmentFolderPath":"./assets"}"#));
        assert_eq!(per_note.scan_root, root);
        assert_eq!(per_note.attachment_folder, None);
        assert!(!per_note.attachment_missing);
    }

    #[cfg(unix)]
    #[test]
    fn attachment_dir_symlink_outside_vault_is_rejected() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Vault");
        let outside = dir.path().join("outside");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        symlink(&outside, root.join("assets")).unwrap();

        assert_eq!(resolve_attachment_root(&root, Some("assets")), None);
    }

    #[test]
    fn discovery_reads_config_and_skips_missing_vaults() {
        let dir = tempfile::tempdir().unwrap();
        let existing = dir.path().join("SecondBrain");
        std::fs::create_dir_all(existing.join(".obsidian")).unwrap();
        write(
            &existing.join(".obsidian").join("app.json"),
            r#"{"attachmentFolderPath":"assets"}"#,
        );
        std::fs::create_dir_all(existing.join("assets")).unwrap();
        let gone = dir.path().join("Gone");
        let config = dir.path().join("obsidian.json");
        let existing_text = existing.to_string_lossy().replace('\\', "/");
        let gone_text = gone.to_string_lossy().replace('\\', "/");
        write(
            &config,
            &format!(
                r#"{{"vaults":{{"a":{{"path":"{existing_text}"}},"b":{{"path":"{gone_text}"}}}}}}"#
            ),
        );
        let vaults = discover_vaults_from(&config);
        assert_eq!(vaults.len(), 1);
        assert_eq!(vaults[0].name, "SecondBrain");
        assert_eq!(vaults[0].scan_root, existing.join("assets"));
    }

    #[test]
    fn folder_scan_finds_images_and_skips_hidden_git_node_modules() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("pics");
        let png = tiny_png();
        for rel in [
            "keep/one.png",
            ".git/two.png",
            ".hidden/three.png",
            "node_modules/four.png",
            "keep/notes.txt",
            "keep/._one.png",
            "keep/.hidden.png",
        ] {
            let path = root.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &png).unwrap();
        }

        let gallery = scan_images_with_progress(&root, |_| true).unwrap();
        assert_eq!(gallery.total_images, 1);
        assert!(gallery.groups.is_empty());
        assert_eq!(gallery.uncategorized[0].rel, "keep/one.png");
        assert!(gallery.uncategorized[0].width > 0);
    }

    #[test]
    fn folder_scan_includes_videos_as_video_items() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("pics");
        let png = tiny_png();
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("one.png"), &png).unwrap();
        std::fs::write(root.join("clip.MP4"), b"not-a-real-video").unwrap();
        std::fs::write(root.join("notes.txt"), b"plain").unwrap();
        let gallery = scan_images_with_progress(&root, |_| true).unwrap();
        assert_eq!(gallery.total_images, 2);
        let video = gallery
            .uncategorized
            .iter()
            .find(|image| image.is_video)
            .expect("视频文件必须进入扫描结果");
        assert_eq!(video.name, "clip.MP4");
        assert_eq!(video.duration_ms, 0);
        assert!(!video.favorite);
        assert!(!gallery
            .uncategorized
            .iter()
            .find(|image| image.name == "one.png")
            .unwrap()
            .is_video);
    }

    #[test]
    fn folder_scan_stops_at_depth_limit() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("pics");
        let png = tiny_png();
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("shallow.png"), &png).unwrap();

        let mut deep = root.clone();
        for level in 0..(MAX_SCAN_DEPTH + 4) {
            deep.push(format!("d{level}"));
        }
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join("too-deep.png"), &png).unwrap();

        let gallery = scan_images_with_progress(&root, |_| true).unwrap();
        assert_eq!(gallery.total_images, 1);
        assert_eq!(gallery.uncategorized[0].rel, "shallow.png");
    }

    #[test]
    fn lightweight_folder_count_matches_full_scan() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("pics");
        let png = tiny_png();
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::create_dir_all(root.join("node_modules")).unwrap();
        std::fs::write(root.join("a.png"), &png).unwrap();
        std::fs::write(root.join("sub/b.jpg"), b"x").unwrap();
        std::fs::write(root.join("clip.mp4"), b"x").unwrap();
        std::fs::write(root.join(".hidden.png"), b"x").unwrap();
        std::fs::write(root.join("node_modules/ignored.png"), b"x").unwrap();
        let gallery = scan_images_with_progress(&root, |_| true).unwrap();
        assert_eq!(gallery.total_images, 3);
        assert_eq!(count_images_lightweight(&root).unwrap(), gallery.total_images);
    }

    #[test]
    fn folder_scan_can_be_canceled_without_partial_result() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("pics");
        std::fs::create_dir_all(root.join("a")).unwrap();
        std::fs::write(root.join("a").join("one.png"), b"x").unwrap();
        let err = scan_images_with_progress(&root, |_| false).unwrap_err();
        assert!(matches!(err, CoreError::Canceled));
    }
}
