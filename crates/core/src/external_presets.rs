//! 外部图片/视频目录预设：Logseq `assets/`、思源 `data/assets/`、截图目录、Telegram 已另存目录。
//!
//! 只读边界：
//! - 校验与扫描只做 `canonicalize` / `read_dir` / `metadata` / 图片头部读取，绝不写入源目录；
//! - 只扫描目标附件目录（Logseq 仅 `assets/`，思源仅 `data/assets/`），绝不扫整库 pages /
//!   journals / data/storage / 聊天库 / 客户端数据与缓存；
//! - 扫描不跟随符号链接、Windows 目录联接（junction）或其它 reparse point，越出选定根的链接
//!   一律跳过并计数；根自身先规范化为真实路径（剥掉 `\\?\` 前缀）。

use std::path::{Path, PathBuf};

use crate::config::settings::ExternalRepoKind;

/// 本地目录挂载类型：由菜单入口固定，决定目录校验规则、实际扫描根与仓库类型。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FolderPreset {
    /// 任意文件夹（既有本机文件夹）。
    Any,
    /// Logseq 文件库：选库根或 `assets/` 目录，只扫 `assets/`。
    Logseq,
    /// 思源笔记：选工作区 / `data` / `data/assets/`，只扫 `data/assets/`。
    SiYuan,
    /// 本地截图文件夹（用户主动选择）。
    Screenshots,
    /// Telegram 已另存到本地的图片/视频目录（不接客户端数据、聊天库或缓存）。
    Telegram,
}

impl FolderPreset {
    /// 全部挂载类型（任意文件夹 → Logseq → 思源 → 截图 → Telegram）。
    pub const ALL: [Self; 5] = [
        Self::Any,
        Self::Logseq,
        Self::SiYuan,
        Self::Screenshots,
        Self::Telegram,
    ];

    /// 持久化/协议稳定短名。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Any => "folder",
            Self::Logseq => "logseq",
            Self::SiYuan => "siyuan",
            Self::Screenshots => "screenshots",
            Self::Telegram => "telegram",
        }
    }

    /// 对应的外部仓库类型。
    pub const fn repo_kind(self) -> ExternalRepoKind {
        match self {
            Self::Any => ExternalRepoKind::Folder,
            Self::Logseq => ExternalRepoKind::Logseq,
            Self::SiYuan => ExternalRepoKind::SiYuan,
            Self::Screenshots => ExternalRepoKind::Screenshots,
            Self::Telegram => ExternalRepoKind::Telegram,
        }
    }

    /// 从外部仓库类型还原预设；非本组类型返回 `None`。
    pub const fn from_repo_kind(kind: ExternalRepoKind) -> Option<Self> {
        match kind {
            ExternalRepoKind::Folder => Some(Self::Any),
            ExternalRepoKind::Logseq => Some(Self::Logseq),
            ExternalRepoKind::SiYuan => Some(Self::SiYuan),
            ExternalRepoKind::Screenshots => Some(Self::Screenshots),
            ExternalRepoKind::Telegram => Some(Self::Telegram),
            ExternalRepoKind::Quiet
            | ExternalRepoKind::Obsidian
            | ExternalRepoKind::ApplePhotos
            | ExternalRepoKind::Eagle => None,
        }
    }
}

/// 目录校验失败原因（可翻译的人话提示）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresetError {
    /// 路径为空或不存在。
    Missing,
    /// 路径存在但不是文件夹。
    NotDir,
    /// 文件夹存在但当前不可读（权限丢失/盘未连接）。
    Unreadable,
    /// Logseq 库根下没有 `assets/` 附件目录。
    LogseqAssetsMissing,
    /// 所选目录不像 Logseq 库（缺少库结构且不是 `assets/`）。
    LogseqNotVault,
    /// 所选目录是 Logseq 数据库版图谱（当前只支持文件版）。
    LogseqDatabaseVersion,
    /// 思源工作区/数据目录下没有 `data/assets/`。
    SiYuanAssetsMissing,
    /// 所选目录像思源内部数据目录（如 data/storage），拒绝整库扫描。
    SiYuanInternalDir,
    /// 所选目录像 Telegram 客户端数据目录（tdata），拒绝接入。
    TelegramClientData,
    /// 目标附件目录本身是指向选定根之外的链接/联接。
    SymlinkEscape,
}

impl PresetError {
    /// 源文案（简体中文，同时作为 i18n 键）。
    pub const fn message(self) -> &'static str {
        match self {
            Self::Missing => "所选目录不存在，请重新选择",
            Self::NotDir => "所选路径不是文件夹，请重新选择",
            Self::Unreadable => "所选目录当前无法读取（可能权限不足或磁盘未连接），请检查后重试",
            Self::LogseqAssetsMissing => "没有找到 Logseq 的 assets 附件目录；请改选库内 assets 目录或正确的 Logseq 库根目录",
            Self::LogseqNotVault => "所选目录不像 Logseq 库（缺少 pages、journals、logseq 或 db 结构）；请改选库内 assets 目录或正确的 Logseq 库根目录",
            Self::LogseqDatabaseVersion => "所选目录是 Logseq 数据库版图谱，当前仅支持文件版；请选择含 logseq/config.edn 的文件版图谱",
            Self::SiYuanAssetsMissing => "没有找到思源的 data/assets 附件目录；请改选工作区、data 目录或 data/assets 目录",
            Self::SiYuanInternalDir => "不能直接挂载思源内部数据或缓存目录；请改选 data/assets 附件目录",
            Self::TelegramClientData => "不能接入 Telegram 客户端数据目录；请改选已另存到本地的图片或视频文件夹",
            Self::SymlinkEscape => "目标附件目录是指向所选目录之外的链接或目录联接，已拒绝接入；请选择真实目录",
        }
    }
}

impl std::fmt::Display for PresetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}

/// 校验并解析后的目录结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedPresetDir {
    /// 实际扫描根（已规范化，剥掉 `\\?\` 前缀）。
    pub scan_root: PathBuf,
    /// 用户选择的原始目录（规范化后）。
    pub selected_root: PathBuf,
    /// 本次校验使用的目录挂载类型。
    pub preset: FolderPreset,
}

fn same_name(a: &std::ffi::OsStr, b: &str) -> bool {
    a.to_string_lossy().eq_ignore_ascii_case(b)
}

fn has_child_named(base: &Path, name: &str) -> bool {
    std::fs::read_dir(base).is_ok_and(|mut it| {
        it.any(|entry| {
            entry
                .ok()
                .is_some_and(|entry| entry.file_name().to_string_lossy().eq_ignore_ascii_case(name))
        })
    })
}

/// 路径本身是否落在名为 `tdata` 的目录（或其后代）内。
#[cfg(not(target_family = "wasm"))]
fn has_tdata_component(canonical: &Path) -> bool {
    canonical
        .components()
        .any(|comp| same_name(comp.as_os_str(), "tdata"))
}

/// Telegram 客户端数据边界：路径任意一级为 `tdata`，或目录下直接含 `tdata`。
/// 仅 Telegram 专用预设使用；通用文件夹只拒绝选择 `tdata` 本身或其内部，
/// 含 `tdata` 子目录的普通父目录仍保留，扫描时跳过该子目录。
#[cfg(not(target_family = "wasm"))]
fn is_telegram_client_data(canonical: &Path) -> bool {
    has_tdata_component(canonical) || has_child_named(canonical, "tdata")
}

fn child_path(base: &Path, name: &str) -> Option<PathBuf> {
    std::fs::read_dir(base).ok()?.find_map(|entry| {
        let entry = entry.ok()?;
        entry
            .file_name()
            .to_string_lossy()
            .eq_ignore_ascii_case(name)
            .then(|| entry.path())
    })
}

/// 校验并解析四类预设目录；`Any` 只要求存在且可读。
#[cfg(not(target_family = "wasm"))]
pub fn validate_preset_dir(
    preset: FolderPreset,
    selected: &Path,
) -> Result<ResolvedPresetDir, PresetError> {
    use crate::quiet_gallery::strip_verbatim_path;
    if selected.as_os_str().is_empty() {
        return Err(PresetError::Missing);
    }
    let meta = std::fs::symlink_metadata(selected).map_err(|_| PresetError::Missing)?;
    if meta.is_dir() && std::fs::read_dir(selected).is_err() {
        return Err(PresetError::Unreadable);
    }
    let canonical = strip_verbatim_path(&std::fs::canonicalize(selected).map_err(|_| PresetError::Missing)?);
    let meta = std::fs::metadata(&canonical).map_err(|_| PresetError::Missing)?;
    if !meta.is_dir() {
        return Err(PresetError::NotDir);
    }
    if std::fs::read_dir(&canonical).is_err() {
        return Err(PresetError::Unreadable);
    }

    match preset {
        FolderPreset::Any => {
            // 通用入口不得选择 tdata 本身或其内部；仅直接含 tdata 子目录的
            // 普通父目录仍可用，扫描沿用既有行为跳过该子目录。
            if has_tdata_component(&canonical) {
                return Err(PresetError::TelegramClientData);
            }
            Ok(ResolvedPresetDir {
                scan_root: canonical.clone(),
                selected_root: canonical,
                preset,
            })
        }
        FolderPreset::Screenshots => Ok(ResolvedPresetDir {
            scan_root: canonical.clone(),
            selected_root: canonical,
            preset,
        }),
        FolderPreset::Telegram => {
            if is_telegram_client_data(&canonical) {
                return Err(PresetError::TelegramClientData);
            }
            Ok(ResolvedPresetDir {
                scan_root: canonical.clone(),
                selected_root: canonical,
                preset,
            })
        }
        FolderPreset::Logseq => resolve_logseq(canonical),
        FolderPreset::SiYuan => resolve_siyuan(canonical),
    }
}

#[cfg(not(target_family = "wasm"))]
fn is_within_root(root: &Path, candidate: &Path) -> bool {
    path_key(root).is_some_and(|root_key| {
        path_key(candidate).is_some_and(|cand_key| {
            cand_key == root_key
                || (cand_key.starts_with(&root_key)
                    && cand_key.as_bytes().get(root_key.len()) == Some(&b'/'))
        })
    })
}

/// 路径自身是否为符号链接 / Windows 目录联接（junction）等链接（Rust 标准库在
/// Windows 上把 symlink 与 mount point 两类 reparse tag 统一报告为 symlink，OneDrive
/// 等云端占位 reparse tag 不会被误判为链接）。
#[cfg(not(target_family = "wasm"))]
fn is_link_path(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
}

/// 严格解析 base 下逐级真实子目录：任何一级是链接/联接、或 canonical 路径与词法路径
/// 不一致（含指回根自身、指向根内兄弟目录、指向根外）都拒绝。
#[cfg(not(target_family = "wasm"))]
fn resolve_child_inside(base: &Path, rel: &[&str]) -> Result<PathBuf, PresetError> {
    use crate::quiet_gallery::strip_verbatim_path;
    let base = strip_verbatim_path(&std::fs::canonicalize(base).map_err(|_| PresetError::Missing)?);
    let base_key = path_key(&base).ok_or(PresetError::SymlinkEscape)?;
    let mut current = base.clone();
    for part in rel {
        current.push(part);
        let expected = strip_verbatim_path(&current);
        let meta = std::fs::symlink_metadata(&expected).map_err(|_| PresetError::Missing)?;
        if meta.file_type().is_symlink() {
            return Err(PresetError::SymlinkEscape);
        }
        if !meta.is_dir() {
            return Err(PresetError::NotDir);
        }
        let canonical = strip_verbatim_path(&std::fs::canonicalize(&expected).map_err(|_| PresetError::Missing)?);
        let canon_key = path_key(&canonical).ok_or(PresetError::SymlinkEscape)?;
        // 与词法路径不一致 = 经过了链接/联接/别名；等于 base = 指回根自身。
        if canon_key == base_key
            || canon_key != path_key(&expected).unwrap_or_default()
            || canonical.parent().and_then(path_key) != expected.parent().and_then(path_key)
        {
            return Err(PresetError::SymlinkEscape);
        }
        current = canonical;
    }
    Ok(current)
}

#[cfg(not(target_family = "wasm"))]
fn resolve_logseq(base: PathBuf) -> Result<ResolvedPresetDir, PresetError> {
    // 数据库版图谱根目录含 db.sqlite：文件版入口明确拒绝，旧挂载扫描不受影响。
    let has_db_version_marker = |dir: &Path| {
        child_path(dir, "db.sqlite").is_some_and(|path| path.is_file())
    };
    // 直接选 assets 目录：扫描根本身；但若父图谱是数据库版仍拒绝。
    if base
        .file_name()
        .is_some_and(|name| same_name(name, "assets"))
        && base.is_dir()
    {
        if base.parent().is_some_and(has_db_version_marker) {
            return Err(PresetError::LogseqDatabaseVersion);
        }
        return Ok(ResolvedPresetDir {
            scan_root: base.clone(),
            selected_root: base,
            preset: FolderPreset::Logseq,
        });
    }
    if has_db_version_marker(&base) {
        return Err(PresetError::LogseqDatabaseVersion);
    }
    let vault_markers = ["pages", "journals", "logseq", "db", "logseq.db", "logseq.sqlite"];
    let looks_like_vault = vault_markers
        .iter()
        .any(|marker| child_path(&base, marker).is_some());
    match child_path(&base, "assets") {
        Some(_) => {
            let resolved = resolve_child_inside(&base, &["assets"])?;
            // 仅凭 assets 子目录不足以证明是 Logseq 库根：避免把普通文件夹误判成 Logseq。
            if !looks_like_vault {
                return Err(PresetError::LogseqNotVault);
            }
            Ok(ResolvedPresetDir {
                scan_root: resolved,
                selected_root: base,
                preset: FolderPreset::Logseq,
            })
        }
        None if looks_like_vault => Err(PresetError::LogseqAssetsMissing),
        None => Err(PresetError::LogseqNotVault),
    }
}

#[cfg(not(target_family = "wasm"))]
fn resolve_siyuan(base: PathBuf) -> Result<ResolvedPresetDir, PresetError> {
    let name_is = |path: &Path, want: &str| path.file_name().is_some_and(|n| same_name(n, want));
    // 直接选 data/assets。
    if name_is(&base, "assets")
        && base
            .parent()
            .is_some_and(|parent| name_is(parent, "data"))
    {
        return Ok(ResolvedPresetDir {
            scan_root: base.clone(),
            selected_root: base,
            preset: FolderPreset::SiYuan,
        });
    }
    // 拒绝选中思源内部数据/缓存目录（storage / temp / cache / conf 等）。
    if base
        .file_name()
        .is_some_and(|name| ["storage", "temp", "cache", "conf", "history"].iter().any(|bad| same_name(name, bad)))
    {
        return Err(PresetError::SiYuanInternalDir);
    }
    // 选 data 目录：必须含 assets 真实子目录。
    if name_is(&base, "data") {
        return match child_path(&base, "assets") {
            Some(_) => {
                let resolved = resolve_child_inside(&base, &["assets"])?;
                Ok(ResolvedPresetDir {
                    scan_root: resolved,
                    selected_root: base,
                    preset: FolderPreset::SiYuan,
                })
            }
            None => Err(PresetError::SiYuanAssetsMissing),
        };
    }
    // 选工作区根：含 data/assets 真实子目录链。
    if let Some(data) = child_path(&base, "data") {
        if data.is_dir() {
            if child_path(&data, "assets").is_some() {
                let resolved = resolve_child_inside(&base, &["data", "assets"])?;
                return Ok(ResolvedPresetDir {
                    scan_root: resolved,
                    selected_root: base,
                    preset: FolderPreset::SiYuan,
                });
            }
            return Err(PresetError::SiYuanAssetsMissing);
        }
    }
    Err(PresetError::SiYuanAssetsMissing)
}

/// 扫描/计数前的二次校验（TOCTOU 防护）：持久化的 scan_root 必须仍是真实的预设资产目录，
/// 不得被替换为指向库根/兄弟目录/根外的 junction/符号链接，也不得经过链接分量。
#[cfg(not(target_family = "wasm"))]
pub fn validate_scan_root(preset: FolderPreset, scan_root: &Path) -> Result<PathBuf, PresetError> {
    use crate::quiet_gallery::strip_verbatim_path;
    if scan_root.as_os_str().is_empty() {
        return Err(PresetError::Missing);
    }
    let lexical = strip_verbatim_path(scan_root);
    let meta = std::fs::symlink_metadata(&lexical).map_err(|_| PresetError::Missing)?;
    if meta.file_type().is_symlink() {
        return Err(PresetError::SymlinkEscape);
    }
    if !meta.is_dir() {
        return Err(PresetError::NotDir);
    }
    // 路径任一分量（根自身或其祖先）被替换为符号链接/目录联接即拒绝；
    // 8.3 短路径等非链接别名仍允许，后续用 canonical 路径做结构判断。
    if lexical
        .ancestors()
        .any(|anc| !anc.as_os_str().is_empty() && is_link_path(anc))
    {
        return Err(PresetError::SymlinkEscape);
    }
    if std::fs::read_dir(&lexical).is_err() {
        return Err(PresetError::Unreadable);
    }
    let canonical = strip_verbatim_path(
        &std::fs::canonicalize(&lexical).map_err(|_| PresetError::Missing)?,
    );
    if !canonical.is_dir() {
        return Err(PresetError::NotDir);
    }
    if is_link_path(&canonical) {
        return Err(PresetError::SymlinkEscape);
    }
    let real_dir = |dir: &Path| -> bool { !dir.as_os_str().is_empty() && !is_link_path(dir) };
    match preset {
        FolderPreset::Logseq => {
            if !canonical.file_name().is_some_and(|n| same_name(n, "assets")) {
                return Err(PresetError::LogseqNotVault);
            }
            let parent = canonical.parent().ok_or(PresetError::LogseqNotVault)?;
            if !real_dir(parent) {
                return Err(PresetError::SymlinkEscape);
            }
        }
        FolderPreset::SiYuan => {
            if !canonical.file_name().is_some_and(|n| same_name(n, "assets")) {
                return Err(PresetError::SiYuanAssetsMissing);
            }
            let parent = canonical.parent().ok_or(PresetError::SiYuanAssetsMissing)?;
            if !parent.file_name().is_some_and(|n| same_name(n, "data")) {
                return Err(PresetError::SiYuanAssetsMissing);
            }
            if !real_dir(parent) {
                return Err(PresetError::SymlinkEscape);
            }
            if parent
                .parent()
                .is_some_and(|grand| grand.as_os_str().is_empty())
            {
                return Err(PresetError::SymlinkEscape);
            }
        }
        FolderPreset::Any => {
            if has_tdata_component(&canonical) {
                return Err(PresetError::TelegramClientData);
            }
        }
        FolderPreset::Telegram => {
            if is_telegram_client_data(&canonical) {
                return Err(PresetError::TelegramClientData);
            }
        }
        FolderPreset::Screenshots => {}
    }
    Ok(canonical)
}

/// 网页演示版的目录预设校验：没有本地文件系统，只拒绝空路径并原样回填扫描根/所选根；
/// 不检查目录是否存在、类型或预设结构，也不做规范化。桌面端才执行真实目录校验。
#[cfg(target_family = "wasm")]
pub fn validate_preset_dir(
    preset: FolderPreset,
    selected: &Path,
) -> Result<ResolvedPresetDir, PresetError> {
    if selected.as_os_str().is_empty() {
        return Err(PresetError::Missing);
    }
    Ok(ResolvedPresetDir {
        scan_root: selected.to_path_buf(),
        selected_root: selected.to_path_buf(),
        preset,
    })
}

/// 路径规范化为去重键：存在时 canonicalize（解析 junction/短路径/大小写/`\\?\`），
/// UNC 不做 canonicalize（避免访问网络共享）；不存在时做词法归一：Windows 盘符/UNC
/// 绝对路径不拼 cwd，普通 POSIX 相对路径拼 cwd；剥掉 verbatim 前缀，Windows 统一小写。
pub fn normalize_repo_path_key(path: &str) -> String {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    #[cfg(not(target_family = "wasm"))]
    {
        use crate::quiet_gallery::strip_verbatim_path;

        // UNC 可能指向真实网络共享；先识别并做纯字符串归一，绝不触发文件系统访问。
        if is_windows_unc_path(trimmed) {
            return windows_path_key(trimmed).unwrap_or_default();
        }
        if let Ok(canonical) = std::fs::canonicalize(trimmed) {
            return path_key(&strip_verbatim_path(&canonical)).unwrap_or_default();
        }
        // Windows 绝对路径在 POSIX 上不是相对 POSIX 路径，不能拼 cwd。
        if is_windows_verbatim_path(trimmed) || is_windows_drive_absolute(trimmed) {
            return windows_path_key(trimmed).unwrap_or_default();
        }
        let absolute = if Path::new(trimmed).is_absolute() {
            PathBuf::from(trimmed)
        } else {
            std::env::current_dir()
                .map(|cwd| cwd.join(trimmed))
                .unwrap_or_else(|_| PathBuf::from(trimmed))
        };
        let cleaned = strip_verbatim_path(&lexical_normalize(&absolute));
        path_key(&cleaned).unwrap_or_default()
    }
    #[cfg(target_family = "wasm")]
    {
        trimmed.replace('\\', "/").to_ascii_lowercase()
    }
}

/// Windows UNC（含 verbatim UNC）路径；在 Windows 上 `//server/share` 也按 UNC 处理。
#[cfg(not(target_family = "wasm"))]
fn is_windows_unc_path(path: &str) -> bool {
    let slash = path.replace('\\', "/");
    if let Some(rest) = slash.strip_prefix("//?/") {
        return rest
            .as_bytes()
            .get(..4)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"UNC/"));
    }
    path.starts_with(r"\\") || (cfg!(windows) && path.starts_with("//"))
}

#[cfg(not(target_family = "wasm"))]
fn is_windows_verbatim_path(path: &str) -> bool {
    path.starts_with(r"\\?\") || path.starts_with("//?/")
}

#[cfg(not(target_family = "wasm"))]
fn is_windows_drive_absolute(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/')
}

/// 不访问文件系统的 Windows 路径键：剥离 verbatim/UNC 前缀、归一分隔符与 `.`/`..`；
/// 大小写仅在 Windows 上折叠，POSIX 保留原样。
#[cfg(not(target_family = "wasm"))]
fn windows_path_key(raw: &str) -> Option<String> {
    let text = crate::quiet_gallery::strip_verbatim_text(raw).replace('\\', "/");
    let (root, tail_parts): (String, Vec<&str>) = if let Some(body) = text.strip_prefix("//") {
        let parts: Vec<&str> = body.split('/').filter(|p| !p.is_empty()).collect();
        match parts.as_slice() {
            [server, share, rest @ ..] => (format!("//{server}/{share}"), rest.to_vec()),
            [server] => (format!("//{server}"), Vec::new()),
            [] => ("//".to_string(), Vec::new()),
        }
    } else if is_windows_drive_absolute(&text) {
        let parts = text[3..].split('/').filter(|p| !p.is_empty()).collect();
        (text[..2].to_string(), parts)
    } else {
        (
            String::new(),
            text.split('/').filter(|p| !p.is_empty()).collect(),
        )
    };

    let mut tail: Vec<&str> = Vec::new();
    for part in tail_parts {
        match part {
            "." => {}
            ".." => {
                if tail.pop().is_none() && root.is_empty() {
                    tail.push("..");
                }
            }
            other => tail.push(other),
        }
    }

    let mut key = if root.is_empty() {
        tail.join("/")
    } else if root.starts_with("//") {
        if tail.is_empty() {
            root
        } else {
            format!("{root}/{}", tail.join("/"))
        }
    } else if tail.is_empty() {
        format!("{root}/")
    } else {
        format!("{root}/{}", tail.join("/"))
    };
    if cfg!(windows) {
        key = key.to_ascii_lowercase();
    }
    (!key.is_empty()).then_some(key)
}

/// 已是真实路径的字符串键（不碰文件系统）；Windows 统一小写并剥 `\\?\`。
#[cfg(not(target_family = "wasm"))]
fn path_key(path: &Path) -> Option<String> {
    let text = path.to_string_lossy();
    let mut text = crate::quiet_gallery::strip_verbatim_text(&text).replace('\\', "/");
    while text.len() > 1 && text.ends_with('/') && !text.ends_with(":/") {
        text.pop();
    }
    if cfg!(windows) {
        text = text.to_ascii_lowercase();
    }
    (!text.is_empty()).then_some(text)
}

/// 词法归一：折叠 `.` / `..` / 重复分隔符（不解析链接）。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn lexical_normalize(path: &Path) -> PathBuf {
    use std::path::Component;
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

/// 两个路径是否指向同一物理目录/文件（存在时解析链接与大小写）。
pub fn same_repo_path(a: &str, b: &str) -> bool {
    let ka = normalize_repo_path_key(a);
    let kb = normalize_repo_path_key(b);
    !ka.is_empty() && ka == kb
}

/// 扫描护栏统计：跳过/越界的链接计数，供界面提示。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScanGuardStats {
    /// 根内指向根外的符号链接/junction/reparse point 数量（已跳过，绝不跟随）。
    pub skipped_outside_links: usize,
    /// 根内指向根内的链接/联接数量（同样不跟随，按安全边界跳过）。
    pub skipped_links: usize,
    /// 黑名单/隐藏目录名跳过的目录数量。
    pub skipped_dirs: usize,
}

impl ScanGuardStats {
    /// 需要向用户提示的跳过链接总数。
    pub fn skipped_link_total(&self) -> usize {
        self.skipped_outside_links + self.skipped_links
    }
}

#[cfg(not(target_family = "wasm"))]
mod walk {
    use super::*;
    use crate::api::{CoreError, Result};
    use crate::external_source::cached_image_size;
    use crate::quiet_gallery::{
        QuietGallery, QuietImage, ScanPhase, ScanProgress, is_image_ext, is_video_ext,
        strip_verbatim_path,
    };
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// 与既有扫描一致的深度与条目安全上限。
    pub const MAX_SCAN_DEPTH: usize = 32;
    pub const MAX_SCAN_ENTRIES: usize = 200_000;

    /// 目录黑名单：隐藏目录、常见生成/系统目录、聊天客户端数据与缓存。
    pub fn blocked_dir_name(name: &str) -> bool {
        if name.starts_with('.') {
            return true;
        }
        let lower = name.to_ascii_lowercase();
        matches!(
            lower.as_str(),
            "node_modules"
                | "$recycle.bin"
                | "system volume information"
                | "lost+found"
                | "tdata"
                | "cache"
                | "caches"
                | "cache_data"
        )
    }

    /// 判断条目是否为需要跳过的链接/目录联接边界（根条目 depth 0 单独由
    /// `validate_scan_root` 校验，不在此拦截）。Windows 上仅 symlink 与 mount point
    /// 两类 reparse tag 会被标准库报告为 symlink；OneDrive 等云端占位 reparse tag
    /// 不会被当成链接整片跳过。
    pub fn is_link_like(entry: &walkdir::DirEntry) -> bool {
        if entry.depth() == 0 {
            return false;
        }
        if entry.file_type().is_symlink() || entry.path_is_symlink() {
            return true;
        }
        std::fs::symlink_metadata(entry.path())
            .is_ok_and(|meta| meta.file_type().is_symlink())
    }

    /// 供外部搜索索引复用：与目录扫描完全一致的根条目放行口径。
    pub fn entry_is_link_boundary(entry: &walkdir::DirEntry) -> bool {
        is_link_like(entry)
    }

    /// 目标是否仍在规范化根内（不区分 Windows 大小写，剥 verbatim 前缀）。
    fn inside_root(root: &Path, target: &Path) -> bool {
        let root = strip_verbatim_path(root);
        let target = strip_verbatim_path(target);
        path_key(&root).is_some_and(|root_key| {
            path_key(&target).is_some_and(|t| {
                t == root_key
                    || (t.starts_with(&root_key) && t.as_bytes().get(root_key.len()) == Some(&b'/'))
            })
        })
    }

    fn mtime_ms(meta: &std::fs::Metadata) -> i64 {
        meta.modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    }

    fn rel_string(root: &Path, path: &Path) -> Option<String> {
        path.strip_prefix(root)
            .ok()
            .map(|rel| rel.to_string_lossy().replace('\\', "/"))
    }

    /// 安全扫描目标目录：不跟随任何链接/联接/reparse point，越界链接计数并跳过。
    pub fn scan_dir(
        preset: FolderPreset,
        root: &Path,
        mut report: impl FnMut(&ScanProgress) -> bool,
    ) -> Result<(QuietGallery, ScanGuardStats)> {
        // 每次扫描前复核 scan_root：目录被替换为 junction/符号链接（或结构不再匹配预设）时拒扫。
        let root = validate_scan_root(preset, root).map_err(|err| {
            CoreError::NotFound(format!("{}（{}）", err.message(), root.display()))
        })?;

        let walking = |images: usize| ScanProgress {
            phase: ScanPhase::Walking,
            images,
            docs_done: 0,
            docs_total: 0,
        };
        if !report(&walking(0)) {
            return Err(CoreError::Canceled);
        }

        let outside_count = Arc::new(AtomicUsize::new(0));
        let link_count = Arc::new(AtomicUsize::new(0));
        let dir_count = Arc::new(AtomicUsize::new(0));
        let (oc, lc, dc) = (outside_count.clone(), link_count.clone(), dir_count.clone());
        let root_for_filter = root.clone();
        let filter = move |entry: &walkdir::DirEntry| -> bool {
            if entry.depth() == 0 {
                return true;
            }
            if is_link_like(entry) {
                // 绝不跟随链接：能解析且仍在根内记 skipped_links，解析失败/越界记 skipped_outside_links。
                let escaped = match std::fs::canonicalize(entry.path()) {
                    Ok(target) => !inside_root(&root_for_filter, &strip_verbatim_path(&target)),
                    Err(_) => true,
                };
                if escaped {
                    oc.fetch_add(1, Ordering::Relaxed);
                } else {
                    lc.fetch_add(1, Ordering::Relaxed);
                }
                return false;
            }
            if entry.file_type().is_dir() && blocked_dir_name(&entry.file_name().to_string_lossy()) {
                dc.fetch_add(1, Ordering::Relaxed);
                return false;
            }
            true
        };

        let mut images: Vec<QuietImage> = Vec::new();
        let mut seen = 0usize;
        for entry in walkdir::WalkDir::new(&root)
            .follow_links(false)
            .max_depth(MAX_SCAN_DEPTH)
            .into_iter()
            .filter_entry(filter)
            .flatten()
        {
            seen += 1;
            if seen > MAX_SCAN_ENTRIES {
                break;
            }
            if seen % 256 == 0 && !report(&walking(images.len())) {
                return Err(CoreError::Canceled);
            }
            if is_link_like(&entry) || !entry.file_type().is_file() {
                continue;
            }
            let path = entry.path();
            let name = path
                .file_name()
                .map(|value| value.to_string_lossy().into_owned())
                .unwrap_or_default();
            if name.is_empty() || name.starts_with('.') {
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
                name,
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
        let stats = ScanGuardStats {
            skipped_outside_links: outside_count.load(Ordering::Relaxed),
            skipped_links: link_count.load(Ordering::Relaxed),
            skipped_dirs: dir_count.load(Ordering::Relaxed),
        };
        Ok((
            QuietGallery {
                groups: Vec::new(),
                total_images: images.len(),
                uncategorized: images,
                docs_total: 0,
            },
            stats,
        ))
    }

    /// 轻量计数：与 [`scan_dir`] 同一套安全护栏、预设二次校验与扩展名口径。
    pub fn count_dir(
        preset: FolderPreset,
        root: &Path,
    ) -> std::result::Result<(usize, ScanGuardStats), String> {
        let root = validate_scan_root(preset, root)
            .map_err(|err| format!("{}（{}）", err.message(), root.display()))?;
        let outside_count = Arc::new(AtomicUsize::new(0));
        let link_count = Arc::new(AtomicUsize::new(0));
        let dir_count = Arc::new(AtomicUsize::new(0));
        let (oc, lc, dc) = (outside_count.clone(), link_count.clone(), dir_count.clone());
        let root_for_filter = root.clone();
        let filter = move |entry: &walkdir::DirEntry| -> bool {
            if entry.depth() == 0 {
                return true;
            }
            if is_link_like(entry) {
                let escaped = match std::fs::canonicalize(entry.path()) {
                    Ok(target) => !inside_root(&root_for_filter, &strip_verbatim_path(&target)),
                    Err(_) => true,
                };
                if escaped {
                    oc.fetch_add(1, Ordering::Relaxed);
                } else {
                    lc.fetch_add(1, Ordering::Relaxed);
                }
                return false;
            }
            if entry.file_type().is_dir() && blocked_dir_name(&entry.file_name().to_string_lossy()) {
                dc.fetch_add(1, Ordering::Relaxed);
                return false;
            }
            true
        };
        let mut count = 0usize;
        let mut seen = 0usize;
        for entry in walkdir::WalkDir::new(&root)
            .follow_links(false)
            .max_depth(MAX_SCAN_DEPTH)
            .into_iter()
            .filter_entry(filter)
            .flatten()
        {
            seen += 1;
            if seen > MAX_SCAN_ENTRIES {
                break;
            }
            if is_link_like(&entry) || !entry.file_type().is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let ext = entry
                .path()
                .extension()
                .and_then(|value| value.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if is_image_ext(&ext) || is_video_ext(&ext) {
                count += 1;
            }
        }
        Ok((
            count,
            ScanGuardStats {
                skipped_outside_links: outside_count.load(Ordering::Relaxed),
                skipped_links: link_count.load(Ordering::Relaxed),
                skipped_dirs: dir_count.load(Ordering::Relaxed),
            },
        ))
    }
}

#[cfg(not(target_family = "wasm"))]
pub use walk::{blocked_dir_name, count_dir, entry_is_link_boundary, is_link_like, scan_dir};

/// 安全扫描一个外部图片/视频目录（预设已解析到 scan_root）。
#[cfg(not(target_family = "wasm"))]
pub fn scan_preset_dir(
    preset: FolderPreset,
    root: &Path,
    report: impl FnMut(&crate::quiet_gallery::ScanProgress) -> bool,
) -> crate::api::Result<(crate::quiet_gallery::QuietGallery, ScanGuardStats)> {
    scan_dir(preset, root, report)
}

/// 轻量计数（安全护栏、预设二次校验与全量扫描一致）。
#[cfg(not(target_family = "wasm"))]
pub fn count_preset_dir(
    preset: FolderPreset,
    root: &Path,
) -> std::result::Result<(usize, ScanGuardStats), String> {
    count_dir(preset, root)
}

#[cfg(all(test, not(target_family = "wasm")))]
mod path_key_tests {
    use super::path_key;
    use std::path::Path;

    #[test]
    fn path_key_normalizes_windows_drive_and_unc_prefixes() {
        let drive = path_key(Path::new(r"\\?\C:\tmp\NotExistingDir\Lib")).unwrap();
        let unc = path_key(Path::new(r"\\?\UNC\Server\Share\Lib")).unwrap();
        if cfg!(windows) {
            assert_eq!(drive, "c:/tmp/notexistingdir/lib");
            assert_eq!(unc, "//server/share/lib");
            assert_eq!(path_key(Path::new(r"\\?\C:\")).unwrap(), "c:/");
            assert_eq!(
                path_key(Path::new(r"\\?\UNC\Server\Share\")).unwrap(),
                "//server/share"
            );
        } else {
            // POSIX 保持大小写，但前缀剥离与反斜杠归一仍跨平台一致。
            assert_eq!(drive, "C:/tmp/NotExistingDir/Lib");
            assert_eq!(unc, "//Server/Share/Lib");
            assert_eq!(path_key(Path::new(r"\\?\C:\")).unwrap(), "C:/");
            assert_eq!(
                path_key(Path::new(r"\\?\UNC\Server\Share\")).unwrap(),
                "//Server/Share"
            );
        }
    }
}
