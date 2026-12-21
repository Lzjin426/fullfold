//! 独立对照窗的 Apple / iCloud 照片：虚拟地址解析、缓存路径校验、按需加载状态机与重试入口。
//!
//! 真实图像始终走既有 Apple 高清预览缓存链（`.fullfold/cache/apple-photos/previews`），
//! 绝不把 `apple-photos://` 当普通本地文件路径读取。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use fullfold_core::quiet_gallery::QuietImage;

use crate::PreviewAssetState;

const APPLE_VIRTUAL_SCHEME: &str = "apple-photos://";
const APPLE_PHOTO_SCHEME: &str = "apple-photo://";
const APPLE_REL_PREFIX: &str = "apple-photo/";

/// 对照窗传入的 Quiet 路径分类：Apple 虚拟地址绝不落回本地文件读取。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum QuietComparePath {
    Local,
    AppleVirtualRel(String),
    AppleSourceId(String),
    InvalidAppleUri,
}

impl QuietComparePath {
    pub(crate) fn is_local(&self) -> bool {
        matches!(self, Self::Local)
    }
}

/// 解析 `apple-photos://library/apple-photo/<hex>` 虚拟库路径与 `apple-photo://<id>` 来源键。
///
/// 仅接受严格形状；任何越权/穿越/近似 scheme 形式一律判非法，调用方不得再当本地文件读取。
pub(crate) fn classify_quiet_compare_path(path: &Path) -> QuietComparePath {
    let text = path.to_string_lossy();
    let normalized = text.replace('\\', "/");
    let lower_raw = text.to_ascii_lowercase();
    if lower_raw.starts_with("apple-photos:") {
        if !lower_raw.starts_with(APPLE_VIRTUAL_SCHEME) {
            return QuietComparePath::InvalidAppleUri;
        }
        let Some(rest) = normalized
            .strip_prefix(fullfold_core::config::settings::APPLE_PHOTOS_REPO_PATH)
        else {
            return QuietComparePath::InvalidAppleUri;
        };
        let Some(rel) = rest.strip_prefix('/') else {
            return QuietComparePath::InvalidAppleUri;
        };
        if !is_safe_apple_rel(rel) {
            return QuietComparePath::InvalidAppleUri;
        }
        return QuietComparePath::AppleVirtualRel(rel.to_string());
    }
    if lower_raw.starts_with("apple-photo:") {
        if !lower_raw.starts_with(APPLE_PHOTO_SCHEME) {
            return QuietComparePath::InvalidAppleUri;
        }
        let Some(id) = normalized.strip_prefix(APPLE_PHOTO_SCHEME) else {
            return QuietComparePath::InvalidAppleUri;
        };
        if id.is_empty() || id.chars().any(|c| c.is_control()) {
            return QuietComparePath::InvalidAppleUri;
        }
        return QuietComparePath::AppleSourceId(id.to_string());
    }
    QuietComparePath::Local
}

fn is_safe_apple_rel(rel: &str) -> bool {
    let Some(hex) = rel.strip_prefix(APPLE_REL_PREFIX) else {
        return false;
    };
    hex.len() == 16 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// 在当前 Quiet 列表中定位 Apple 虚拟地址对应的图片（仅映射到当前可见清单，不读盘）。
pub(crate) fn resolve_apple_compare_index(
    flat: &[QuietImage],
    class: &QuietComparePath,
) -> Option<usize> {
    match class {
        QuietComparePath::AppleVirtualRel(rel) => flat
            .iter()
            .position(|image| image.is_apple_photo() && image.rel == *rel),
        QuietComparePath::AppleSourceId(local_id) => flat
            .iter()
            .position(|image| image.is_apple_photo() && image.source_id == *local_id),
        _ => None,
    }
}

/// 对照窗 Apple 来源的阻塞原因（明确 UI 状态，不冒充「原图文件丢失」）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CompareAppleBlock {
    Permission,
    Verifying,
    Removed,
    NotAppleRepo,
    NoLibrary,
}

/// Apple 对照窗加载阶段。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CompareApplePhase {
    Loading,
    Ready(PathBuf),
    CloudOnly,
    Canceled,
    Failed(String),
    Blocked(CompareAppleBlock),
}

/// 后台 Apple 预览回包归并后的纯结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CompareAppleResult {
    Ready(PathBuf),
    CloudOnly,
    Canceled,
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CompareAppleNoticeIcon {
    Cloud,
    Refresh,
    Alert,
}

/// 状态对应的展示文案（标题是 i18n 静态 key，明细为动态原因）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CompareAppleNotice {
    pub(crate) title_key: &'static str,
    pub(crate) detail: Option<String>,
    pub(crate) retry: bool,
    pub(crate) icon: CompareAppleNoticeIcon,
}

pub(crate) fn compare_apple_notice(phase: &CompareApplePhase) -> Option<CompareAppleNotice> {
    let notice = match phase {
        CompareApplePhase::Ready(_) => return None,
        CompareApplePhase::Loading => CompareAppleNotice {
            title_key: "正在加载原图…",
            detail: None,
            retry: false,
            icon: CompareAppleNoticeIcon::Refresh,
        },
        CompareApplePhase::CloudOnly => CompareAppleNotice {
            title_key: crate::app::CLOUD_OFFLINE_MESSAGE,
            detail: None,
            retry: true,
            icon: CompareAppleNoticeIcon::Cloud,
        },
        CompareApplePhase::Canceled => CompareAppleNotice {
            title_key: "加载已取消",
            detail: None,
            retry: true,
            icon: CompareAppleNoticeIcon::Alert,
        },
        CompareApplePhase::Failed(message) => CompareAppleNotice {
            title_key: "图片加载失败",
            detail: Some(message.clone()),
            retry: true,
            icon: CompareAppleNoticeIcon::Alert,
        },
        CompareApplePhase::Blocked(CompareAppleBlock::Permission) => CompareAppleNotice {
            title_key: "需要照片访问权限",
            detail: Some(
                crate::i18n::t("请在系统设置里允许 Fullfold 访问照片，然后回到这里重新检查。")
                    .to_string(),
            ),
            retry: true,
            icon: CompareAppleNoticeIcon::Alert,
        },
        CompareApplePhase::Blocked(CompareAppleBlock::Verifying) => CompareAppleNotice {
            title_key: "正在检查照片访问权限…",
            detail: None,
            retry: true,
            icon: CompareAppleNoticeIcon::Refresh,
        },
        CompareApplePhase::Blocked(CompareAppleBlock::Removed) => CompareAppleNotice {
            title_key: "这张照片已不在当前 iCloud 照片列表，可能已被删除或移出授权范围",
            detail: None,
            retry: true,
            icon: CompareAppleNoticeIcon::Alert,
        },
        CompareApplePhase::Blocked(CompareAppleBlock::NotAppleRepo) => CompareAppleNotice {
            title_key: "请先切换回 iCloud 照片仓库后重试",
            detail: None,
            retry: true,
            icon: CompareAppleNoticeIcon::Alert,
        },
        CompareApplePhase::Blocked(CompareAppleBlock::NoLibrary) => CompareAppleNotice {
            title_key: "尚未打开图库",
            detail: None,
            retry: false,
            icon: CompareAppleNoticeIcon::Alert,
        },
    };
    Some(notice)
}

/// 按阶段生成对照窗图片资产：加载中/失败时优先铺已有本地缩略图，否则留出明确状态面板。
pub(crate) fn compare_apple_asset(
    phase: &CompareApplePhase,
    thumb: Option<PathBuf>,
) -> PreviewAssetState {
    let thumb = match phase {
        CompareApplePhase::Blocked(_) => None,
        _ => thumb,
    };
    match phase {
        CompareApplePhase::Ready(path) => PreviewAssetState::Ready {
            underlay: crate::preview_underlay(path, thumb),
            path: path.clone(),
        },
        CompareApplePhase::Loading => match thumb {
            Some(path) => PreviewAssetState::Ready {
                path,
                underlay: None,
            },
            None => PreviewAssetState::Loading,
        },
        _ => match thumb {
            Some(path) => PreviewAssetState::Ready {
                path,
                underlay: None,
            },
            None => PreviewAssetState::Missing(
                compare_apple_notice(phase)
                    .map(|notice| crate::i18n::t(notice.title_key).to_string())
                    .unwrap_or_default(),
            ),
        },
    }
}

/// 纯闸门：Apple 对照窗加载前必须处于已核验可读的 Apple 仓库且目标仍在当前清单。
pub(crate) fn compare_apple_gate(
    apple_repo_active: bool,
    permission_checked: bool,
    permission_can_read: bool,
    requests_allowed: bool,
    image_available: bool,
) -> Option<CompareAppleBlock> {
    if !apple_repo_active {
        return Some(CompareAppleBlock::NotAppleRepo);
    }
    if !image_available {
        return Some(CompareAppleBlock::Removed);
    }
    if !permission_can_read {
        return Some(if permission_checked {
            CompareAppleBlock::Permission
        } else {
            CompareAppleBlock::Verifying
        });
    }
    if !requests_allowed {
        return Some(CompareAppleBlock::Verifying);
    }
    None
}

/// 单个对照窗 Apple 请求的取消句柄：重试会武装新一代开关并取消旧一代；关窗可立即取消当前代。
#[derive(Default)]
pub(crate) struct CompareAppleCancel {
    current: Mutex<Option<Arc<AtomicBool>>>,
}

impl CompareAppleCancel {
    fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Arc<AtomicBool>>> {
        self.current
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn arm(&self, flag: Arc<AtomicBool>) {
        if let Some(previous) = self.lock().replace(flag) {
            previous.store(true, Ordering::Relaxed);
        }
    }

    pub(crate) fn cancel(&self) {
        if let Some(flag) = self.lock().take() {
            flag.store(true, Ordering::Relaxed);
        }
    }
}

pub(crate) struct CompareAppleRequestStart {
    pub(crate) generation: u64,
    pub(crate) cancel_flag: Arc<AtomicBool>,
    pub(crate) cancel: Arc<CompareAppleCancel>,
}

pub(crate) struct CompareAppleEntry {
    pub(crate) local_id: String,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) dest: PathBuf,
    pub(crate) generation: u64,
    pub(crate) cancel: Arc<CompareAppleCancel>,
    pub(crate) phase: CompareApplePhase,
}

/// 独立对照窗 Apple 预览状态表（按对照窗去重键索引，和主预览状态机互不 cancel）。
#[derive(Default)]
pub(crate) struct CompareAppleState {
    entries: HashMap<String, CompareAppleEntry>,
    next_generation: u64,
}

impl CompareAppleState {
    fn next_generation(&mut self) -> u64 {
        self.next_generation = self.next_generation.wrapping_add(1).max(1);
        self.next_generation
    }

    fn cancel_handle(&self, key: &str) -> Arc<CompareAppleCancel> {
        self.entries
            .get(key)
            .map(|entry| entry.cancel.clone())
            .unwrap_or_else(|| Arc::new(CompareAppleCancel::new()))
    }

    pub(crate) fn entry(&self, key: &str) -> Option<&CompareAppleEntry> {
        self.entries.get(key)
    }

    pub(crate) fn phase(&self, key: &str) -> Option<&CompareApplePhase> {
        self.entries.get(key).map(|entry| &entry.phase)
    }

    pub(crate) fn keys_for_local_id(&self, local_id: &str) -> Vec<String> {
        self.entries
            .iter()
            .filter(|(_, entry)| entry.local_id == local_id)
            .map(|(key, _)| key.clone())
            .collect()
    }

    pub(crate) fn keys_blocked(&self, block: CompareAppleBlock) -> Vec<String> {
        self.entries
            .iter()
            .filter(|(_, entry)| entry.phase == CompareApplePhase::Blocked(block))
            .map(|(key, _)| key.clone())
            .collect()
    }

    pub(crate) fn stale_entries(
        &self,
        present_ids: &std::collections::HashSet<String>,
    ) -> Vec<(String, String, u32, u32, PathBuf)> {
        self.entries
            .iter()
            .filter(|(_, entry)| !present_ids.contains(&entry.local_id))
            .map(|(key, entry)| {
                (
                    key.clone(),
                    entry.local_id.clone(),
                    entry.width,
                    entry.height,
                    entry.dest.clone(),
                )
            })
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn put_phase(
        &mut self,
        key: &str,
        local_id: &str,
        width: u32,
        height: u32,
        dest: PathBuf,
        phase: CompareApplePhase,
    ) -> Arc<CompareAppleCancel> {
        let cancel = self.cancel_handle(key);
        cancel.cancel();
        let generation = self.next_generation();
        self.entries.insert(
            key.to_string(),
            CompareAppleEntry {
                local_id: local_id.to_string(),
                width,
                height,
                dest,
                generation,
                cancel: cancel.clone(),
                phase,
            },
        );
        cancel
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn begin_loading(
        &mut self,
        key: &str,
        local_id: &str,
        width: u32,
        height: u32,
        dest: PathBuf,
    ) -> CompareAppleRequestStart {
        let cancel = self.cancel_handle(key);
        let flag = Arc::new(AtomicBool::new(false));
        cancel.arm(flag.clone());
        let generation = self.next_generation();
        self.entries.insert(
            key.to_string(),
            CompareAppleEntry {
                local_id: local_id.to_string(),
                width,
                height,
                dest,
                generation,
                cancel: cancel.clone(),
                phase: CompareApplePhase::Loading,
            },
        );
        CompareAppleRequestStart {
            generation,
            cancel_flag: flag,
            cancel,
        }
    }

    /// 回包仅作用于同代同资产的当前请求；`ready_ok` 校验显式缓存路径确实落盘。
    pub(crate) fn apply_result<F: FnOnce(&Path) -> bool>(
        &mut self,
        local_id: &str,
        generation: u64,
        result: CompareAppleResult,
        ready_ok: F,
    ) -> Option<(String, CompareApplePhase)> {
        let key = self.entries.iter().find_map(|(key, entry)| {
            (entry.generation == generation && entry.local_id == local_id).then(|| key.clone())
        })?;
        let entry = self.entries.get_mut(&key)?;
        let phase = match result {
            CompareAppleResult::Ready(path) => {
                if path == entry.dest && ready_ok(&path) {
                    CompareApplePhase::Ready(path)
                } else {
                    CompareApplePhase::Failed(
                        crate::i18n::t("无法读取照片图像").to_string(),
                    )
                }
            }
            CompareAppleResult::CloudOnly => CompareApplePhase::CloudOnly,
            CompareAppleResult::Canceled => CompareApplePhase::Canceled,
            CompareAppleResult::Failed(message) => CompareApplePhase::Failed(message),
        };
        entry.phase = phase.clone();
        Some((key, phase))
    }

    /// 权限变化 / 激活复核：把全部 Apple 对照窗（含异步开窗中的状态项）切入明确终态，
    /// 取消在途请求并推进代次丢弃迟到回包；保留条目以便窗口重试。
    pub(crate) fn block_all(&mut self, block: CompareAppleBlock) -> Vec<(String, CompareApplePhase)> {
        let mut changed = Vec::new();
        let keys: Vec<String> = self.entries.keys().cloned().collect();
        for key in keys {
            let generation = self.next_generation();
            if let Some(entry) = self.entries.get_mut(&key) {
                entry.cancel.cancel();
                entry.generation = generation;
                entry.phase = CompareApplePhase::Blocked(block);
                changed.push((key, entry.phase.clone()));
            }
        }
        changed
    }

    pub(crate) fn forget(&mut self, key: &str) {
        if let Some(entry) = self.entries.remove(key) {
            entry.cancel.cancel();
        }
    }

    pub(crate) fn clear(&mut self) {
        for (_, entry) in self.entries.drain() {
            entry.cancel.cancel();
        }
    }
}

/// 对照窗激活时是否应异步触发 Apple 权限复核：只对 Apple 来源且窗口成为 key 生效，
/// 普通主图库 / 外部图片对照窗保持原有焦点行为，不触发任何 Apple 复核。
pub(crate) fn compare_activation_should_recheck_apple(
    window_active: bool,
    has_apple_source: bool,
) -> bool {
    window_active && has_apple_source
}

/// 异步开窗完成时的登记校验：仍属当前 Apple 仓库，且状态项存在并绑定同一 localIdentifier。
/// 权限变化 / 扫描失败 / busy 清掉状态后，迟到窗口据此拒绝登记并关闭，绝不停在僵尸 Loading。
pub(crate) fn apple_compare_open_binding_valid(
    state: &CompareAppleState,
    key: &str,
    local_id: &str,
    apple_repo_active: bool,
) -> bool {
    apple_repo_active && state.entry(key).is_some_and(|entry| entry.local_id == local_id)
}

/// 已创建对照窗内保存的 Apple 预览身份（供重试回调与视图取消）。
#[cfg(not(target_family = "wasm"))]
pub(crate) struct CompareAppleView {
    pub(crate) key: String,
    pub(crate) phase: CompareApplePhase,
    pub(crate) cancel: Arc<CompareAppleCancel>,
    pub(crate) app: gpui_kit::WeakEntity<crate::AppView>,
}


#[cfg(test)]
#[path = "../../../tests/unit/ui_compare_window_apple_tests.rs"]
mod tests;
