//! Logseq 文件版图谱与思源工作空间的只读本机登记发现。
//!
//! 数据来源严格限定为两家官方登记元数据：
//! - Logseq 文件版：`~/.logseq/graphs/*.transit` 的**文件名**（只恢复 `logseq_local_`
//!   编码路径，不读取缓存正文，也不读取数据库版图谱目录）；
//! - 思源：`~/.config/siyuan/workspace.json` 的字符串数组。
//!
//! 每个候选还必须通过既有 [`validate_preset_dir`] 与源结构校验：只读打开附件目录
//! （Logseq `assets/`、思源 `data/assets/`），不递归扫描、不读取笔记或内部数据库。

use std::path::{Path, PathBuf};

use crate::external_presets::{
    FolderPreset, ResolvedPresetDir, normalize_repo_path_key, validate_preset_dir,
};

/// 本机登记中发现的只读候选目录：名称、库根/工作空间根与实际附件扫描根。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalPresetCandidate {
    /// 候选显示名（取自目录名，自动发现阶段不额外命名）。
    pub name: String,
    /// 规范化后的库根或工作空间根。
    pub root: PathBuf,
    /// 仅用于只读浏览的附件根（Logseq `assets/`、思源 `data/assets/`）。
    pub scan_root: PathBuf,
    /// 仅确认到官方登记与附件目录、配置证据不足时置 true；界面标记待确认，仍需用户手动确认接入。
    pub needs_confirmation: bool,
}

/// 读取本机登记位置的失败分类；只影响提示，手动选择仍可用。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresetDiscoveryError {
    /// 登记文件/目录存在，但当前无法读取。
    Unreadable,
    /// 登记文件格式无法识别（例如思源 `workspace.json` 不是数组）。
    Invalid,
}

impl PresetDiscoveryError {
    /// 面向用户的简体中文提示（同时作为 i18n 键）。
    pub const fn message(self) -> &'static str {
        match self {
            Self::Unreadable => "读取本机登记信息失败，请手动选择文件夹",
            Self::Invalid => "本机登记信息格式无法识别，请手动选择文件夹",
        }
    }
}

impl std::fmt::Display for PresetDiscoveryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}

/// 某类本地预设是否由本机登记自动列出候选（仅 Logseq 文件版与思源）。
pub const fn preset_supports_discovery(preset: FolderPreset) -> bool {
    matches!(preset, FolderPreset::Logseq | FolderPreset::SiYuan)
}

/// 发现本机登记的 Logseq 文件版图谱 / 思源工作空间候选。
///
/// 非 Logseq / 思源类型返回空列表；桌面端缺少家目录时也返回空列表。
#[cfg(not(target_family = "wasm"))]
pub fn discover_preset_candidates(
    preset: FolderPreset,
) -> Result<Vec<LocalPresetCandidate>, PresetDiscoveryError> {
    if !preset_supports_discovery(preset) {
        return Ok(Vec::new());
    }
    let Some(home) = user_home() else {
        return Ok(Vec::new());
    };
    discover_preset_candidates_from_home(&home, preset)
}

/// 从指定家目录发现候选（便于隔离测试；只读，不扫描全盘）。
#[cfg(not(target_family = "wasm"))]
pub fn discover_preset_candidates_from_home(
    home: &Path,
    preset: FolderPreset,
) -> Result<Vec<LocalPresetCandidate>, PresetDiscoveryError> {
    match preset {
        FolderPreset::Logseq => discover_logseq(home),
        FolderPreset::SiYuan => discover_siyuan(home),
        _ => Ok(Vec::new()),
    }
}

/// 网页演示版没有本机登记目录。
#[cfg(target_family = "wasm")]
pub fn discover_preset_candidates(
    _preset: FolderPreset,
) -> Result<Vec<LocalPresetCandidate>, PresetDiscoveryError> {
    Ok(Vec::new())
}

#[cfg(not(target_family = "wasm"))]
fn user_home() -> Option<PathBuf> {
    let (primary, fallback) = if cfg!(windows) {
        ("USERPROFILE", "HOME")
    } else {
        ("HOME", "USERPROFILE")
    };
    std::env::var_os(primary)
        .filter(|value| !value.is_empty())
        .or_else(|| std::env::var_os(fallback).filter(|value| !value.is_empty()))
        .map(PathBuf::from)
}

#[cfg(not(target_family = "wasm"))]
fn discover_logseq(
    home: &Path,
) -> Result<Vec<LocalPresetCandidate>, PresetDiscoveryError> {
    let registry = home.join(".logseq").join("graphs");
    let entries = match std::fs::read_dir(&registry) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(PresetDiscoveryError::Unreadable),
    };
    let mut candidates = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for entry in entries.flatten() {
        // 不读取 `.transit` 正文，也不跟随缓存文件链接；只取真实文件名元数据。
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let file_name = entry.file_name();
        let Some(file_name) = file_name.to_str() else {
            continue;
        };
        let Some(root) = logseq_root_from_transit_name(file_name) else {
            continue;
        };
        if !is_logseq_file_vault(&root) {
            continue;
        }
        let Ok(resolved) = validate_preset_dir(FolderPreset::Logseq, &root) else {
            continue;
        };
        // 只接受图谱根下的真实 assets/，避免目录本身命名为 assets 时误把整库当附件根。
        if resolved.scan_root != resolved.selected_root.join("assets") {
            continue;
        }
        if let Some(candidate) = build_candidate(&resolved, "Logseq", &mut seen, false) {
            candidates.push(candidate);
        }
    }
    sort_candidates(&mut candidates);
    Ok(candidates)
}

/// 从文件版缓存文件名恢复图谱根：`logseq_local_<编码路径>.transit`。
///
/// 官方编码把 `/` 写成 `++`、`:` 写成 `+3A+`；这里只解码文件名，不读取缓存内容。
#[cfg(not(target_family = "wasm"))]
fn logseq_root_from_transit_name(file_name: &str) -> Option<PathBuf> {
    let stem = file_name.strip_suffix(".transit")?;
    let encoded = stem.strip_prefix("logseq_local_")?;
    if encoded.is_empty() {
        return None;
    }
    let decoded = encoded.replace("+3A+", ":").replace("++", "/");
    let root = PathBuf::from(decoded);
    root.is_absolute().then_some(root)
}

/// 仅接受 Logseq 文件版图谱：真实目录、含 `logseq/config.edn`，且不是数据库版。
#[cfg(not(target_family = "wasm"))]
fn is_logseq_file_vault(root: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(root) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return false;
    }
    if std::fs::read_dir(root).is_err() {
        return false;
    }
    if root
        .join("db.sqlite")
        .symlink_metadata()
        .is_ok_and(|meta| meta.is_file())
    {
        return false;
    }
    let logseq_dir = root.join("logseq");
    let Ok(meta) = std::fs::symlink_metadata(&logseq_dir) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return false;
    }
    let config = logseq_dir.join("config.edn");
    let Ok(meta) = std::fs::symlink_metadata(&config) else {
        return false;
    };
    !meta.file_type().is_symlink() && meta.is_file()
}

/// 思源配置证据等级：已确认，或仅登记/结构可确认、需用户手动确认。
#[cfg(not(target_family = "wasm"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SiYuanEvidence {
    Confirmed,
    NeedsConfirmation,
}

#[cfg(not(target_family = "wasm"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum KernelMarker {
    Absent,
    Valid,
    Invalid,
}

/// 思源配置中的已知配置段/字段名（小写比较，覆盖旧版与新版大小写写法）。
#[cfg(not(target_family = "wasm"))]
const SIYUAN_SECTION_KEYS: &[&str] = &[
    "appearance",
    "editor",
    "filetree",
    "export",
    "search",
    "keymap",
    "sync",
    "system",
    "flashcard",
    "repo",
    "uilayout",
    "notebookcrypto",
    "snippet",
    "bazaar",
    "ai",
    "onboarding",
];

#[cfg(not(target_family = "wasm"))]
const SIYUAN_SCALAR_KEYS: &[&str] = &[
    "lang",
    "langs",
    "confversion",
    "readonly",
    "loglevel",
    "dataindexstate",
    "cloudregion",
    "showchangelog",
    "cookiekey",
    "userdata",
];

#[cfg(not(target_family = "wasm"))]
fn scan_kernel_marker(value: &serde_json::Value, depth: usize) -> KernelMarker {
    if depth > 8 {
        return KernelMarker::Absent;
    }
    match value {
        serde_json::Value::Object(map) => {
            for (key, raw) in map {
                if key.eq_ignore_ascii_case("kernelVersion") {
                    return if raw.as_str().is_some_and(|text| !text.trim().is_empty()) {
                        KernelMarker::Valid
                    } else {
                        KernelMarker::Invalid
                    };
                }
            }
            let mut found = KernelMarker::Absent;
            for raw in map.values() {
                match scan_kernel_marker(raw, depth + 1) {
                    KernelMarker::Invalid => return KernelMarker::Invalid,
                    KernelMarker::Valid => found = KernelMarker::Valid,
                    KernelMarker::Absent => {}
                }
            }
            found
        }
        serde_json::Value::Array(items) => {
            let mut found = KernelMarker::Absent;
            for raw in items.iter().take(64) {
                match scan_kernel_marker(raw, depth + 1) {
                    KernelMarker::Invalid => return KernelMarker::Invalid,
                    KernelMarker::Valid => found = KernelMarker::Valid,
                    KernelMarker::Absent => {}
                }
            }
            found
        }
        _ => KernelMarker::Absent,
    }
}

#[cfg(not(target_family = "wasm"))]
fn siyuan_conf_evidence(value: &serde_json::Value) -> Option<SiYuanEvidence> {
    let object = value.as_object()?;
    match scan_kernel_marker(value, 0) {
        KernelMarker::Valid => return Some(SiYuanEvidence::Confirmed),
        KernelMarker::Invalid => return None,
        KernelMarker::Absent => {}
    }
    let mut recognized = 0usize;
    let mut section_object = false;
    for (key, raw) in object {
        let lower = key.to_ascii_lowercase();
        if SIYUAN_SECTION_KEYS.contains(&lower.as_str()) {
            recognized += 1;
            if raw.is_object() {
                section_object = true;
            }
        } else if SIYUAN_SCALAR_KEYS.contains(&lower.as_str()) {
            recognized += 1;
        }
    }
    // 旧版工作区可能早于 kernelVersion 字段：多个已知配置段/字段且有对象配置段，
    // 才算可信的思源配置组合；证据不足时仍保留为待确认候选，不静默丢弃。
    if recognized >= 3 && section_object {
        Some(SiYuanEvidence::Confirmed)
    } else {
        Some(SiYuanEvidence::NeedsConfirmation)
    }
}

#[cfg(not(target_family = "wasm"))]
fn siyuan_workspace_evidence(root: &Path) -> Option<SiYuanEvidence> {
    let Ok(meta) = std::fs::symlink_metadata(root) else {
        return None;
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return None;
    }
    let conf_dir = root.join("conf");
    let Ok(meta) = std::fs::symlink_metadata(&conf_dir) else {
        return None;
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return None;
    }
    let conf = conf_dir.join("conf.json");
    let Ok(meta) = std::fs::symlink_metadata(&conf) else {
        return None;
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return None;
    }
    let Ok(bytes) = std::fs::read(&conf) else {
        return None;
    };
    let Ok(text) = String::from_utf8(bytes) else {
        return None;
    };
    let cleaned = text.trim_start_matches('\u{feff}');
    let Ok(value) = serde_json::from_str::<serde_json::Value>(cleaned) else {
        return None;
    };
    siyuan_conf_evidence(&value)
}

#[cfg(not(target_family = "wasm"))]
fn discover_siyuan(
    home: &Path,
) -> Result<Vec<LocalPresetCandidate>, PresetDiscoveryError> {
    let registry = home.join(".config").join("siyuan").join("workspace.json");
    let text = match std::fs::read_to_string(&registry) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(PresetDiscoveryError::Unreadable),
    };
    let cleaned = text.trim_start_matches('\u{feff}');
    let value: serde_json::Value =
        serde_json::from_str(cleaned).map_err(|_| PresetDiscoveryError::Invalid)?;
    let entries = value.as_array().ok_or(PresetDiscoveryError::Invalid)?;
    let mut candidates = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for raw in entries {
        let Some(path) = raw.as_str() else {
            continue;
        };
        let trimmed = path.trim();
        if trimmed.is_empty() {
            continue;
        }
        let root = PathBuf::from(trimmed);
        if !root.is_absolute() {
            continue;
        }
        let Some(evidence) = siyuan_workspace_evidence(&root) else {
            continue;
        };
        let Ok(resolved) = validate_preset_dir(FolderPreset::SiYuan, &root) else {
            continue;
        };
        // 只接受工作空间根下的真实 data/assets/，不因目录名称触发别的分支。
        if resolved.scan_root != resolved.selected_root.join("data").join("assets") {
            continue;
        }
        let needs_confirmation = evidence == SiYuanEvidence::NeedsConfirmation;
        if let Some(candidate) =
            build_candidate(&resolved, "SiYuan", &mut seen, needs_confirmation)
        {
            candidates.push(candidate);
        }
    }
    sort_candidates(&mut candidates);
    Ok(candidates)
}

#[cfg(not(target_family = "wasm"))]
fn build_candidate(
    resolved: &ResolvedPresetDir,
    fallback_name: &str,
    seen: &mut std::collections::HashSet<String>,
    needs_confirmation: bool,
) -> Option<LocalPresetCandidate> {
    // 校验通过后扫描根必须仍位于所选库/工作空间根内（防越界）。
    if !resolved.scan_root.starts_with(&resolved.selected_root) {
        return None;
    }
    let key = normalize_repo_path_key(&resolved.scan_root.to_string_lossy());
    if key.is_empty() || !seen.insert(key) {
        return None;
    }
    let name = resolved
        .selected_root
        .file_name()
        .map(|name| name.to_string_lossy().trim().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| fallback_name.to_string());
    Some(LocalPresetCandidate {
        name,
        root: resolved.selected_root.clone(),
        scan_root: resolved.scan_root.clone(),
        needs_confirmation,
    })
}

#[cfg(not(target_family = "wasm"))]
fn sort_candidates(candidates: &mut [LocalPresetCandidate]) {
    candidates.sort_by(|a, b| {
        (
            a.name.to_lowercase(),
            a.root.to_string_lossy().to_lowercase(),
        )
            .cmp(&(
                b.name.to_lowercase(),
                b.root.to_string_lossy().to_lowercase(),
            ))
    });
}
