//! 同步范围（图像 / 剪藏 / 视频）选择、显式开始门、容量统计与快照过滤。
//!
//! - [`SyncScope`]：三类内容是否纳入同步（默认图像开、剪藏开、视频关）；
//! - [`SyncStartState`]：新连接保存后待选范围（`NotStarted`），稍后设置（`Deferred`）
//!   与明确开始（`Started`）；仅 `Started` 允许任何上传/合并；
//! - 快照过滤：未选分类的条目与资产不进入本地快照（零上传），合并前从远端/基线
//!   视图剥离同类内容并保留远端已有版本（未选 ≠ 删除），合并后按选择还原远端
//!   已有内容而不落盘本地；
//! - 容量：本地按分类数量与字节、预计上传字节、云端已用（`None` 表示未知）。

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::sync::protocol::Tree;
use crate::sync::remote::{RemoteErrorKind, SyncRemote};
use crate::sync::snapshot::{SharedItem, Snapshot};
use crate::sync::state::{LibrarySyncState, SyncError};
use crate::sync::SyncEngine;
use crate::sync_manifest::{is_excluded_path, normalize_rel_path};

/// 三类同步内容的选择（`true` 表示纳入上传/下载）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncScope {
    /// 图像（`kind=image` 条目及其文件）。
    pub images: bool,
    /// 剪藏（`kind=article` 条目及其正文/附件/正文图）。
    pub clips: bool,
    /// 视频原文件（默认关闭：仅同步视频元数据与封面，原文件按需下载）。
    pub videos: bool,
}

impl Default for SyncScope {
    fn default() -> Self {
        Self {
            images: true,
            clips: true,
            videos: false,
        }
    }
}

impl SyncScope {
    /// 是否至少选择了一类内容。
    pub fn any_selected(&self) -> bool {
        self.images || self.clips || self.videos
    }

    /// 某分类是否被选中。
    pub fn includes(&self, category: ItemCategory) -> bool {
        match category {
            ItemCategory::Image => self.images,
            ItemCategory::Clip => self.clips,
            ItemCategory::Video => self.videos,
        }
    }
}

/// 显式开始状态（持久化门）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SyncStartState {
    /// 新连接已保存，尚未选择范围并开始（零上传）。
    #[default]
    NotStarted,
    /// 用户点了「稍后设置」：记住勾选但重启后不自动上传。
    Deferred,
    /// 用户明确点了「开始同步」（唯一允许上传/合并的状态）。
    Started,
}

impl SyncStartState {
    /// 是否已明确开始。
    pub fn is_started(self) -> bool {
        matches!(self, SyncStartState::Started)
    }
}

/// 条目内容分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemCategory {
    /// 图像。
    Image,
    /// 剪藏（文章）。
    Clip,
    /// 视频。
    Video,
}

/// 由 `item.json` 原始/共享 JSON 判定分类：`article` → 剪藏、`video` → 视频，其余 → 图像。
pub fn item_category_from_json(raw: &serde_json::Value) -> ItemCategory {
    match raw.get("kind").and_then(|value| value.as_str()) {
        Some("article") => ItemCategory::Clip,
        Some("video") => ItemCategory::Video,
        _ => ItemCategory::Image,
    }
}

/// 单分类本地数量与字节。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CategoryUsage {
    /// 条目数量。
    pub count: u64,
    /// 条目与其文件字节数。
    pub bytes: u64,
}

/// 本地按分类统计（按现有快照口径：条目 `item.json` + 条目目录内全部文件）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ScopeUsage {
    /// 图像。
    pub images: CategoryUsage,
    /// 剪藏。
    pub clips: CategoryUsage,
    /// 视频。
    pub videos: CategoryUsage,
}

impl ScopeUsage {
    /// 按选择汇总所选分类的本地字节。
    pub fn selected_bytes(&self, scope: &SyncScope) -> u64 {
        let mut total = 0u64;
        if scope.images {
            total = total.saturating_add(self.images.bytes);
        }
        if scope.clips {
            total = total.saturating_add(self.clips.bytes);
        }
        if scope.videos {
            total = total.saturating_add(self.videos.bytes);
        }
        total
    }
}

/// 同步容量与预计上传信息（纯数据，供 UI/后台快照使用）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncCapacity {
    /// 当前选择。
    pub scope: SyncScope,
    /// 本地分类统计（三类始终给出）。
    pub usage: ScopeUsage,
    /// 所选分类本地字节合计。
    pub selected_bytes: u64,
    /// 预计上传字节（所选范围快照中尚未存在于远端的部分；远端元数据未知时
    /// 退回所选范围本地快照总字节，不阻塞）。
    pub estimated_upload_bytes: u64,
    /// 云端已用字节；`None` 表示未知（不阻断、不冒充 0）。
    pub cloud_used_bytes: Option<u64>,
    /// 云端配额上限（未知为 `None`）。
    pub cloud_limit_bytes: Option<u64>,
}

impl SyncCapacity {
    /// 云端已用是否已知。
    pub fn cloud_used_known(&self) -> bool {
        self.cloud_used_bytes.is_some()
    }
}

impl LibrarySyncState {
    /// 是否已明确开始同步（未开始/稍后设置均禁止上传）。
    pub fn sync_started(&self) -> bool {
        self.sync_start.is_started()
    }
}

/// 本地分类统计：扫描 Truth 文件，按条目分类归集条目与其目录内文件字节（不哈希）。
pub fn scan_scope_usage(root: &Path) -> Result<ScopeUsage, SyncError> {
    let mut usage = ScopeUsage::default();
    let mut item_dirs: BTreeMap<String, ItemCategory> = BTreeMap::new();
    let mut files: Vec<(String, std::path::PathBuf)> = Vec::new();
    for entry in WalkDir::new(root)
        .follow_links(false)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|entry| {
            if entry.depth() == 0 {
                return true;
            }
            let Ok(rel) = entry.path().strip_prefix(root) else {
                return false;
            };
            let rel = normalize_rel_path(&rel.to_string_lossy());
            !is_excluded_path(&rel)
        })
    {
        let entry = entry.map_err(|error| SyncError::Io(error.to_string()))?;
        let file_type = entry.file_type();
        if !file_type.is_file() || file_type.is_symlink() {
            continue;
        }
        let Ok(rel) = entry.path().strip_prefix(root) else {
            continue;
        };
        let rel = normalize_rel_path(&rel.to_string_lossy());
        if rel.is_empty() || is_excluded_path(&rel) {
            continue;
        }
        files.push((rel, entry.path().to_path_buf()));
    }
    for (rel, path) in &files {
        if path.file_name().and_then(|name| name.to_str()) != Some("item.json") {
            continue;
        }
        let Some(dir_rel) = rel.strip_suffix("/item.json") else {
            continue;
        };
        if dir_rel.is_empty() {
            continue;
        }
        let Ok(bytes) = fs::read(path) else {
            continue;
        };
        let Ok(raw) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            continue;
        };
        let category = item_category_from_json(&raw);
        item_dirs.insert(dir_rel.to_string(), category);
        let stat = match category {
            ItemCategory::Image => &mut usage.images,
            ItemCategory::Clip => &mut usage.clips,
            ItemCategory::Video => &mut usage.videos,
        };
        stat.count = stat.count.saturating_add(1);
        stat.bytes = stat.bytes.saturating_add(bytes.len() as u64);
    }
    let dirs: BTreeSet<&str> = item_dirs.keys().map(String::as_str).collect();
    for (rel, path) in &files {
        if rel.ends_with("/item.json") || rel == "item.json" {
            continue;
        }
        let Some(owner) = find_owner_dir(rel, &dirs) else {
            continue;
        };
        let Some(category) = item_dirs.get(owner) else {
            continue;
        };
        let size = fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
        let stat = match category {
            ItemCategory::Image => &mut usage.images,
            ItemCategory::Clip => &mut usage.clips,
            ItemCategory::Video => &mut usage.videos,
        };
        stat.bytes = stat.bytes.saturating_add(size);
    }
    Ok(usage)
}

/// 找到资产路径所属条目目录（最长前缀匹配）。
pub(crate) fn find_owner_dir<'a>(
    rel: &str,
    item_dirs: &BTreeSet<&'a str>,
) -> Option<&'a str> {
    let bytes = rel.as_bytes();
    let mut end = rel.len();
    while let Some(pos) = rel[..end].rfind('/') {
        let candidate = &rel[..pos];
        if let Some(found) = item_dirs.get(candidate) {
            return Some(*found);
        }
        end = pos;
        if end == 0 || pos == 0 || bytes.len() == 0 {
            break;
        }
    }
    None
}

/// 读取远端 head → commit → tree；`Ok(None)` 表示远端元数据不可用（未知）。
fn fetch_remote_tree(remote: &dyn SyncRemote) -> Result<Option<Option<Tree>>, SyncError> {
    let head_ref = match remote.get_head() {
        Ok(head) => head,
        Err(error) => {
            if matches!(error.kind, RemoteErrorKind::Cancelled) {
                return Err(error.into());
            }
            return Ok(None);
        }
    };
    let Some(head_ref) = head_ref else {
        return Ok(Some(None));
    };
    let commit_key = crate::sync::protocol::ObjectKey::Commit(head_ref.head.commit.clone());
    let commit_bytes = match remote.get_object(&commit_key) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Ok(None),
        Err(error) => {
            if matches!(error.kind, RemoteErrorKind::Cancelled) {
                return Err(error.into());
            }
            return Ok(None);
        }
    };
    let commit = match crate::sync::protocol::Commit::parse(&commit_bytes) {
        Ok(commit) => commit,
        Err(_) => return Ok(None),
    };
    let tree_key = crate::sync::protocol::ObjectKey::Tree(commit.tree.clone());
    let tree_bytes = match remote.get_object(&tree_key) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Ok(None),
        Err(error) => {
            if matches!(error.kind, RemoteErrorKind::Cancelled) {
                return Err(error.into());
            }
            return Ok(None);
        }
    };
    match Tree::parse(&tree_bytes) {
        Ok(tree) => Ok(Some(Some(tree))),
        Err(_) => Ok(None),
    }
}

/// 计算远端已用字节：读取 head 提交与树对象，按内容寻址去重求树条目大小之和。
///
/// - 远端无 head（空库）→ `Ok(Some(0))`；
/// - 远端不可达/鉴权/协议等任何错误 → `Ok(None)`（容量未知，不阻断不报错）；
/// - 取消仍按错误返回。
pub fn remote_used_bytes(remote: &dyn SyncRemote) -> Result<Option<u64>, SyncError> {
    match fetch_remote_tree(remote)? {
        None => Ok(None),
        Some(None) => Ok(Some(0)),
        Some(Some(tree)) => Ok(Some(tree_used_bytes(&tree))),
    }
}

/// 树条目按内容寻址（sha + size）去重后的字节合计。
pub fn tree_used_bytes(tree: &Tree) -> u64 {
    let mut seen: BTreeSet<(&str, u64)> = BTreeSet::new();
    let mut total = 0u64;
    for entry in &tree.entries {
        if seen.insert((entry.sha.as_str(), entry.size)) {
            total = total.saturating_add(entry.size);
        }
    }
    total
}

impl SyncEngine {
    /// 计算本地分类统计、预计上传与云端已用（远端错误降级为未知，不阻断）。
    ///
    /// `remote = None` 时不做任何网络请求，`cloud_used_bytes = None`。
    pub fn capacity(
        &self,
        remote: Option<&dyn SyncRemote>,
        scope: SyncScope,
    ) -> Result<SyncCapacity, SyncError> {
        let usage = scan_scope_usage(self.root())?;
        let state = self.load_state()?;
        let local = Snapshot::from_library(
            self.root(),
            &crate::sync::snapshot::SnapshotOptions {
                scope,
                tombstones: state.tombstones.clone(),
            },
        )?;
        let remote_tree: Option<Option<Tree>> = match remote {
            Some(remote) => fetch_remote_tree(remote)?,
            None => None,
        };
        let estimated_upload_bytes = match &remote_tree {
            Some(Some(tree)) => pending_bytes_against(&local.tree, tree),
            _ => local.tree.entries.iter().map(|entry| entry.size).sum(),
        };
        let cloud_used_bytes = match &remote_tree {
            None => None,
            Some(None) => Some(0),
            Some(Some(tree)) => Some(tree_used_bytes(tree)),
        };
        Ok(SyncCapacity {
            scope,
            usage,
            selected_bytes: usage.selected_bytes(&scope),
            estimated_upload_bytes,
            cloud_used_bytes,
            cloud_limit_bytes: None,
        })
    }
}

fn pending_bytes_against(local: &Tree, remote: &Tree) -> u64 {
    let remote_entries: BTreeMap<&str, (&str, u64)> = remote
        .entries
        .iter()
        .map(|entry| (entry.path.as_str(), (entry.sha.as_str(), entry.size)))
        .collect();
    let mut total = 0u64;
    let mut seen: BTreeSet<(&str, u64)> = BTreeSet::new();
    for entry in &local.entries {
        let already = remote_entries
            .get(entry.path.as_str())
            .is_some_and(|(sha, size)| *sha == entry.sha && *size == entry.size);
        if already {
            continue;
        }
        if seen.insert((entry.sha.as_str(), entry.size)) {
            total = total.saturating_add(entry.size);
        }
    }
    total
}

/// 墓碑是否属于未选分类或分类未知（fail-safe：images/clips 任一无选时不上传未知分类墓碑）。
pub fn tombstone_is_unselected_or_unsafe(
    tombstone: &crate::sync::snapshot::ItemTombstone,
    scope: &SyncScope,
) -> bool {
    match tombstone.kind {
        Some(ItemCategory::Image) => !scope.images,
        Some(ItemCategory::Clip) => !scope.clips,
        Some(ItemCategory::Video) => false,
        None => !(scope.images && scope.clips),
    }
}

/// 一次范围过滤的结果集合：被排除的条目 ID、条目目录与资产路径。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScopeExclusions {
    /// 未选分类条目 ID。
    pub item_ids: BTreeSet<String>,
    /// 未选分类条目目录（相对库根）。
    pub item_dirs: BTreeSet<String>,
    /// 未选分类条目目录下的资产路径。
    pub asset_paths: BTreeSet<String>,
}

/// 按选择计算快照中应排除的条目与资产（不修改快照）。
pub fn scope_exclusions(
    snapshot: &Snapshot,
    scope: &SyncScope,
    video_paths: &BTreeSet<String>,
) -> ScopeExclusions {
    let mut exclusions = ScopeExclusions::default();
    exclusions
        .item_dirs
        .extend(snapshot.excluded_item_dirs.iter().cloned());
    exclusions
        .item_ids
        .extend(snapshot.excluded_item_ids.iter().cloned());
    let mut dirs: BTreeMap<String, ItemCategory> = BTreeMap::new();
    for item in snapshot.items.values() {
        let category = item_category_from_json(&item.json);
        let dir = item_dir_rel(item);
        dirs.insert(dir.clone(), category);
        let excluded = match category {
            ItemCategory::Image => !scope.images,
            ItemCategory::Clip => !scope.clips,
            ItemCategory::Video => false,
        };
        if excluded {
            exclusions.item_ids.insert(item.id.clone());
            exclusions.item_dirs.insert(dir);
        }
    }
    let dir_set: BTreeSet<&str> = dirs.keys().map(String::as_str).collect();
    for path in snapshot.assets.keys() {
        if let Some(owner) = find_owner_dir(path, &dir_set) {
            if exclusions.item_dirs.contains(owner) {
                exclusions.asset_paths.insert(path.clone());
            }
        }
    }
    if !scope.videos {
        for path in video_paths {
            if snapshot.assets.contains_key(path) {
                exclusions.asset_paths.insert(path.clone());
            }
        }
    }
    exclusions
}

/// 条目所在目录（`.../item.json` 去掉文件名）。
pub fn item_dir_rel(item: &SharedItem) -> String {
    item.path
        .strip_suffix("/item.json")
        .unwrap_or(item.path.as_str())
        .to_string()
}

/// 从快照中剥离未选分类的条目与资产（以及 `video_paths` 指定的视频原文件），重建树。
///
/// 用于合并前把 `theirs` / `base` 对齐到「本机只管理所选范围」的视图，避免把本地
/// 未选内容误判为删除；也用于生成只含所选范围的上传视图与落盘目标。
pub fn strip_scope(
    snapshot: &Snapshot,
    scope: &SyncScope,
    video_paths: &BTreeSet<String>,
    strip_video_assets: bool,
) -> Result<Snapshot, SyncError> {
    Ok(strip_scope_cow(snapshot, scope, video_paths, strip_video_assets)?.into_owned())
}

/// 与 [`strip_scope`] 同语义，但无可剥离内容时零拷贝借用输入快照。
///
/// 全选范围且无视频排除时直接返回 [`Cow::Borrowed`]，避免整库 `Snapshot`
/// （含条目 JSON DOM 与正文/资产映射）在同步主路径上被无谓深拷贝。
pub fn strip_scope_cow<'a>(
    snapshot: &'a Snapshot,
    scope: &SyncScope,
    video_paths: &BTreeSet<String>,
    strip_video_assets: bool,
) -> Result<Cow<'a, Snapshot>, SyncError> {
    let exclusions = scope_exclusions(snapshot, scope, video_paths);
    let extra_video = strip_video_assets
        && video_paths
            .iter()
            .any(|path| snapshot.assets.contains_key(path) || snapshot.content_files.contains_key(path));
    if exclusions.item_ids.is_empty() && exclusions.asset_paths.is_empty() && !extra_video {
        return Ok(Cow::Borrowed(snapshot));
    }
    let mut out = snapshot.clone();
    let mut changed = false;
    for id in &exclusions.item_ids {
        if out.items.remove(id).is_some() {
            changed = true;
        }
    }
    for path in &exclusions.asset_paths {
        if out.assets.remove(path).is_some() {
            changed = true;
        }
        out.content_files.remove(path);
    }
    if strip_video_assets {
        for path in video_paths {
            if out.assets.remove(path).is_some() {
                changed = true;
            }
            out.content_files.remove(path);
        }
    }
    if changed {
        out.rebuild_tree()?;
    }
    Ok(Cow::Owned(out))
}

/// 合并后把远端已有的未选分类内容与视频原文件按选择还原进合并快照，
/// 保证远端已有内容不被误删；还原后需调用 [`Snapshot::rebuild_tree`]。
pub fn reattach_unselected(
    merged: &mut Snapshot,
    theirs: &Snapshot,
    scope: &SyncScope,
    video_paths: &BTreeSet<String>,
) -> Result<(), SyncError> {
    let exclusions = scope_exclusions(theirs, scope, video_paths);
    let has_video = !scope.videos
        && video_paths
            .iter()
            .any(|path| theirs.assets.contains_key(path));
    if exclusions.item_ids.is_empty() && exclusions.asset_paths.is_empty() && !has_video {
        // 没有未选内容/视频原件需要还原：合并结果已带有完整树，不再无谓重建。
        return Ok(());
    }
    for (id, item) in &theirs.items {
        if exclusions.item_ids.contains(id) {
            merged.items.insert(id.clone(), item.clone());
            // 还原远端已有未选条目时清掉同名墓碑，绝不出现「条目存在 + 墓碑」。
            merged.tombstones.remove(id);
        }
    }
    for path in &exclusions.asset_paths {
        if let Some(entry) = theirs.assets.get(path) {
            merged.assets.insert(path.clone(), entry.clone());
        }
        if let Some(bytes) = theirs.content_files.get(path) {
            merged.content_files.insert(path.clone(), bytes.clone());
        }
    }
    // 视频原文件：本机未开启视频同步时保留远端已有版本，绝不删除。
    if !scope.videos {
        for path in video_paths {
            if let Some(entry) = theirs.assets.get(path) {
                merged.assets.insert(path.clone(), entry.clone());
            }
        }
    }
    merged.rebuild_tree()?;
    Ok(())
}

/// 列出快照中某条目分类（辅助 UI/测试）。
pub fn snapshot_item_categories(snapshot: &Snapshot) -> BTreeMap<String, ItemCategory> {
    snapshot
        .items
        .values()
        .map(|item| (item.id.clone(), item_category_from_json(&item.json)))
        .collect()
}
