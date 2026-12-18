//! 外部文件夹跨目录标签筛选状态：作用域仅限当前库已挂载且可用的 `Folder` 仓库。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use fullfold_core::config::settings::ExternalRepoKind;
use fullfold_core::quiet_gallery::QuietImage;

use crate::ui::quiet_gallery_view::QuietRepo;

/// 筛选范围栏在网格顶部占用的高度（仅筛选激活时加到顶部安全区）。
pub(crate) const QUIET_FILTER_BAR_H: f32 = 36.0;

/// 外部 Folder 来源标识：与核心 store 同一口径；wasm 演示不启用此功能。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn folder_source_id(root: &Path) -> String {
    fullfold_core::external_tags::source_id_for_root(root)
}

#[cfg(target_family = "wasm")]
pub(crate) fn folder_source_id(_root: &Path) -> String {
    String::new()
}

/// 一次跨文件夹筛选允许访问的来源（已挂载、可用的 Folder 仓库）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct QuietFilterSource {
    pub repo_id: String,
    pub source_id: String,
    pub root: PathBuf,
}

/// 单条筛选结果的身份映射：由来源 + 相对路径共同标识，不依赖易重名的相对路径。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct QuietFilterItem {
    pub key: String,
    pub repo_id: String,
    pub source_id: String,
    pub root: PathBuf,
    pub rel: String,
}

impl QuietFilterItem {
    pub(crate) fn new(
        repo_id: String,
        source_id: String,
        root: PathBuf,
        rel: String,
    ) -> Self {
        let key = format!("{source_id}|{rel}");
        Self {
            key,
            repo_id,
            source_id,
            root,
            rel,
        }
    }
}

/// 进入筛选前的原目录视图快照：清除筛选时恢复列表、选中项与滚动位置。
pub(crate) struct QuietFilterSaved {
    pub flat: Rc<Vec<QuietImage>>,
    pub owners: Rc<HashMap<String, String>>,
    pub selection: Vec<String>,
    pub anchor_rel: Option<String>,
    pub scroll_y: f32,
}

/// 跨文件夹标签筛选状态（会话内；切换仓库 / 刷新扫描 / 切库 / 移除时清空）。
#[derive(Default)]
pub(crate) struct QuietFolderFilterState {
    /// 当前所选标签（AND，归一化去重）。
    pub(crate) selected_tags: Vec<String>,
    /// Eagle 文件夹浏览范围；`Some` 时复用本筛选状态保存原目录快照并展示范围条，
    /// 不参与 Folder 跨目录标签筛选的后台请求。
    pub(crate) eagle_folder: Option<crate::bg::EagleFolderScope>,
    /// 筛选中保存的原目录快照；`Some` 表示筛选激活。
    pub(crate) saved: Option<QuietFilterSaved>,
    /// 当前 `quiet.flat` 是否已是筛选结果（初次请求返回前仍显示原目录）。
    pub(crate) results_applied: bool,
    /// 与 `quiet.flat` 下标对齐的来源映射。
    pub(crate) items: Vec<QuietFilterItem>,
    /// 请求轮次：每次请求/清空/重置递增，迟到回包按轮次丢弃。
    pub(crate) round: u64,
    pub(crate) pending: bool,
    /// 结果落地时要恢复的滚动位置（重新筛选保留位置；首次应用回顶部）。
    pub(crate) pending_scroll: Option<f32>,
}

impl QuietFolderFilterState {
    pub(crate) fn active(&self) -> bool {
        self.saved.is_some()
    }

    pub(crate) fn active_with_results(&self) -> bool {
        self.saved.is_some() && self.results_applied
    }

    /// 仅 Folder 跨目录标签筛选的结果映射有效；Eagle 文件夹浏览复用 `saved` 但走 `flat.rel`。
    pub(crate) fn tag_results_applied(&self) -> bool {
        self.active_with_results() && self.eagle_folder.is_none()
    }

    /// 清空筛选状态并推进轮次（迟到回包全部作废）。
    pub(crate) fn reset(&mut self) {
        self.round = self.round.wrapping_add(1);
        self.pending = false;
        self.selected_tags.clear();
        self.eagle_folder = None;
        self.saved = None;
        self.results_applied = false;
        self.items.clear();
        self.pending_scroll = None;
    }

    /// 开始新一轮筛选请求：归一化标签、推进轮次并登记是否保留滚动位置。
    pub(crate) fn begin_round(&mut self, tags: &[String], keep_scroll: Option<f32>) -> u64 {
        self.selected_tags = normalize_selected_tags(tags);
        self.eagle_folder = None;
        self.round = self.round.wrapping_add(1);
        self.pending = true;
        self.pending_scroll = keep_scroll;
        self.round
    }
}

/// 所选标签归一化：trim、小写、去重并稳定排序（AND 集合语义）。
pub(crate) fn normalize_selected_tags(tags: &[String]) -> Vec<String> {
    let mut set = std::collections::BTreeSet::new();
    for tag in tags {
        let tag = tag.trim().to_lowercase();
        if !tag.is_empty() {
            set.insert(tag);
        }
    }
    set.into_iter().collect()
}

/// 从已挂载仓库里取允许参与跨文件夹筛选的来源：仅本机 Folder 且当前可用；
/// 明确排除 Quiet / Obsidian / Apple 与失联仓库，并按来源标识去重（不扫盘）。
pub(crate) fn mounted_folder_filter_sources(repos: &[QuietRepo]) -> Vec<QuietFilterSource> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for repo in repos {
        if repo.kind != ExternalRepoKind::Folder || !repo.available {
            continue;
        }
        if repo.path.trim().is_empty() {
            continue;
        }
        let source_id = folder_source_id(Path::new(&repo.path));
        if source_id.is_empty() || !seen.insert(source_id.clone()) {
            continue;
        }
        out.push(QuietFilterSource {
            repo_id: repo.id.clone(),
            source_id,
            root: PathBuf::from(&repo.path),
        });
    }
    out
}

/// 迟到筛选回包是否仍属于当前库、当前 Folder 视图、当前轮次与当前所选标签。
pub(crate) fn filter_reply_is_current(
    library_matches: bool,
    quiet_folder_active: bool,
    filter_active: bool,
    reply_round: u64,
    state_round: u64,
    reply_tags: &[String],
    state_tags: &[String],
) -> bool {
    library_matches
        && quiet_folder_active
        && filter_active
        && reply_round == state_round
        && reply_tags == state_tags
}

#[cfg(test)]
#[path = "../../tests/unit/quiet_folder_filter_tests.rs"]
mod tests;
