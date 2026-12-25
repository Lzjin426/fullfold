//! 首次连接「先选同步范围再传」的界面纯逻辑（按 20261225 定稿原型 1:1）。
//!
//! 负责：分类勾选（图像/剪藏默认开、视频默认关）、容量条（云端已用 + 预计上传）、
//! 容量未知/不足态、超限提示、稍后设置（记住勾选不自动传）、显式开始与首次同步进度映射。
//!
//! 底层（第一批）职责：选择与开始状态持久化、云端已用/容量查询、按分类过滤上传、
//! 后台自动任务不可绕过。本模块只做纯状态与展示映射，不发起任何网络/磁盘操作。

use fullfold_core::sync::{ScopeUsage, SyncCapacity, SyncProgress, SyncScope, SyncStartState};

use super::super::{CloudSyncScene, CloudSyncState};

/// 空选择提示（与定稿原型逐字一致）。
pub const SCOPE_HINT_EMPTY: &str = "请至少选择一类内容。";
/// 配额未知提示（与定稿原型逐字一致）。
pub const SCOPE_HINT_UNKNOWN: &str = "暂时无法读取剩余空间。可以先同步，空间不足时会暂停。";
/// 视频分类说明（与定稿原型逐字一致）。
pub const SCOPE_NOTE_VIDEO: &str = "视频占用较多云端空间和上传流量。";
/// 稍后设置页面提示（与定稿原型逐字一致）。
pub const SCOPE_DEFERRED_NOTE: &str = "已保留连接，稍后可在这里选择同步内容。";
/// 同步中状态说明（与定稿原型逐字一致）。
pub const SCOPE_RUNNING_NOTE: &str = "关闭设置后，同步会在后台继续。";
/// 暂停状态说明（与定稿原型逐字一致）。
pub const SCOPE_PAUSED_NOTE: &str = "已保留当前进度，继续后从这里接着同步。";
/// 容量不足暂停阶段文案（与定稿原型逐字一致）。
pub const SCOPE_BLOCKED_PHASE: &str = "空间不足，已暂停";
/// 容量不足暂停说明（与定稿原型逐字一致）。
pub const SCOPE_BLOCKED_NOTE: &str = "请释放云端空间后继续同步。";
/// 容量条「重新获取」按钮文案。
pub const SCOPE_FIX_REFRESH: &str = "重新获取";
/// 容量条「取消选择视频」按钮文案。
pub const SCOPE_FIX_DROP_VIDEOS: &str = "取消选择视频";
/// 同步范围区块标题。
pub const SCOPE_CHOOSE_TITLE: &str = "选择同步范围";
/// 同步内容分组标题。
pub const SCOPE_CONTENT_LABEL: &str = "同步内容";
/// 云端空间分组标题。
pub const SCOPE_QUOTA_LABEL: &str = "云端空间";
/// 首次同步区块标题。
pub const SCOPE_FIRST_SYNC_LABEL: &str = "首次同步";
/// 稍后设置后图库区提示。
pub const SCOPE_NOT_STARTED_LABEL: &str = "同步尚未开始";

/// 同步范围分类（列表顺序即定稿顺序：图像、剪藏、视频）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ScopeCategory {
    /// 图像。
    Images,
    /// 剪藏（文章/正文/快照/元数据）。
    Clips,
    /// 视频原文件。
    Videos,
}

impl ScopeCategory {
    /// 全部分类（定稿顺序）。
    pub const ALL: [Self; 3] = [Self::Images, Self::Clips, Self::Videos];

    /// 分类展示名。
    pub fn label(self) -> &'static str {
        match self {
            Self::Images => "图像",
            Self::Clips => "剪藏",
            Self::Videos => "视频",
        }
    }
}

/// 分类勾选状态（等价核心 `SyncScope`：图像/剪藏默认开、视频默认关）。
pub type ScopeSelection = SyncScope;

/// 界面侧对核心 `SyncScope` 的轻量读取/格式化扩展（不另存一份状态）。
pub trait ScopeSelectionExt {
    /// 是否一类都未选。
    fn none_selected(&self) -> bool;
    /// 已选分类数。
    fn count(&self) -> usize;
    /// 读取某分类勾选态。
    fn get(&self, category: ScopeCategory) -> bool;
    /// 写入某分类勾选态。
    fn set(&mut self, category: ScopeCategory, on: bool);
    /// 已选分类名的顿号串（如「图像、剪藏」）。
    fn label(&self) -> String;
}

impl ScopeSelectionExt for ScopeSelection {
    fn none_selected(&self) -> bool {
        !self.any_selected()
    }

    fn count(&self) -> usize {
        usize::from(self.images) + usize::from(self.clips) + usize::from(self.videos)
    }

    fn get(&self, category: ScopeCategory) -> bool {
        match category {
            ScopeCategory::Images => self.images,
            ScopeCategory::Clips => self.clips,
            ScopeCategory::Videos => self.videos,
        }
    }

    fn set(&mut self, category: ScopeCategory, on: bool) {
        match category {
            ScopeCategory::Images => self.images = on,
            ScopeCategory::Clips => self.clips = on,
            ScopeCategory::Videos => self.videos = on,
        }
    }

    fn label(&self) -> String {
        ScopeCategory::ALL
            .iter()
            .filter(|cat| self.get(**cat))
            .map(|cat| cat.label())
            .collect::<Vec<_>>()
            .join("、")
    }
}

/// 单一分类的数量与大小。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScopeCategoryStats {
    /// 数量。
    pub count: usize,
    /// 总字节数。
    pub bytes: u64,
}

/// 本机图库按分类统计（由底层第一批扫描/索引提供）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScopeInventory {
    /// 图像。
    pub images: ScopeCategoryStats,
    /// 剪藏。
    pub clips: ScopeCategoryStats,
    /// 视频。
    pub videos: ScopeCategoryStats,
}

impl ScopeInventory {
    /// 由底层真实分类统计（`SyncCapacity.usage`）构造。
    pub fn from_usage(usage: &ScopeUsage) -> Self {
        let convert = |item: fullfold_core::sync::CategoryUsage| ScopeCategoryStats {
            count: item.count.min(usize::MAX as u64) as usize,
            bytes: item.bytes,
        };
        Self {
            images: convert(usage.images),
            clips: convert(usage.clips),
            videos: convert(usage.videos),
        }
    }

    /// 读取某分类统计。
    pub fn get(&self, category: ScopeCategory) -> ScopeCategoryStats {
        match category {
            ScopeCategory::Images => self.images,
            ScopeCategory::Clips => self.clips,
            ScopeCategory::Videos => self.videos,
        }
    }

    /// 按勾选汇总已选数量与字节数。
    pub fn selected(&self, selection: ScopeSelection) -> ScopeCategoryStats {
        let mut total = ScopeCategoryStats::default();
        for cat in ScopeCategory::ALL {
            if selection.get(cat) {
                let stats = self.get(cat);
                total.count += stats.count;
                total.bytes = total.bytes.saturating_add(stats.bytes);
            }
        }
        total
    }
}

/// 云端容量（真实来自 `SyncCapacity.cloud_used_bytes / cloud_limit_bytes`）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CloudQuota {
    /// 未获取到配额（云端已用未知 `None` 或查询失败）。
    #[default]
    Unknown,
    /// 已知云端已用、未知配额上限：不阻断手动开始，也不冒充剩余空间。
    UsedOnly {
        /// 云端已用字节数。
        used_bytes: u64,
    },
    /// 已获取到已用与配额上限。
    Known {
        /// 云端已用字节数。
        used_bytes: u64,
        /// 云端总容量字节数。
        total_bytes: u64,
    },
}

impl CloudQuota {
    /// 由底层容量结果映射（已用 `None` → 未知；上限 `None` → 仅已用）。
    pub fn from_capacity(capacity: &SyncCapacity) -> Self {
        match capacity.cloud_used_bytes {
            None => Self::Unknown,
            Some(used_bytes) => match capacity.cloud_limit_bytes {
                Some(total_bytes) => Self::Known {
                    used_bytes,
                    total_bytes,
                },
                None => Self::UsedOnly { used_bytes },
            },
        }
    }

    /// 可用字节数；未知（含仅已用）返回 `None`。
    pub fn available_bytes(self) -> Option<u64> {
        match self {
            Self::Known {
                used_bytes,
                total_bytes,
            } => Some(total_bytes.saturating_sub(used_bytes)),
            Self::Unknown | Self::UsedOnly { .. } => None,
        }
    }

    /// 云端已用字节数（未知返回 `None`）。
    pub fn used_bytes(self) -> Option<u64> {
        match self {
            Self::Unknown => None,
            Self::UsedOnly { used_bytes } | Self::Known { used_bytes, .. } => Some(used_bytes),
        }
    }

    /// 是否已知可用空间（仅 `Known`）。
    pub fn is_known(self) -> bool {
        matches!(self, Self::Known { .. })
    }
}

/// 字节数按定稿原型口径格式化：MB 先按 1024 进制换算，≥1000 再按 1000 进制显示 GB
/// （最多两位小数、去尾零：2300 MB → `2.3 GB`、2386 MB → `2.39 GB`），否则四舍五入 MB。
pub fn format_scope_size(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb >= 1000.0 {
        let gb = mb / 1000.0;
        let raw = format!("{gb:.2}");
        let trimmed = raw.trim_end_matches('0').trim_end_matches('.');
        format!("{trimmed} GB")
    } else {
        format!("{} MB", mb.round() as u64)
    }
}

/// 数量千分位格式化（`1,284`）。
pub fn format_scope_count(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// 容量条与底部提示的完整求值结果（纯函数，供渲染与单测共用）。
#[derive(Clone, Debug, PartialEq)]
pub struct ScopeEvaluation {
    /// 已选数量。
    pub selected_count: usize,
    /// 已选字节数。
    pub selected_bytes: u64,
    /// 是否一类都未选。
    pub empty: bool,
    /// 配额是否未知。
    pub unknown: bool,
    /// 是否容量不足。
    pub warn: bool,
    /// 超出可用空间的字节数（仅不足态）。
    pub over_by: Option<u64>,
    /// 是否允许点击「开始同步」。
    pub can_start: bool,
    /// 是否显示提示旁修复按钮。
    pub show_fix: bool,
    /// 修复按钮文案（不显示时为空串）。
    pub fix_label: &'static str,
    /// 标题左侧总量文案（`可用 3.5 GB` / `容量未知`）。
    pub total_label: String,
    /// 标题右侧已选计数（`已选 1,596 项`）。
    pub count_label: String,
    /// 图例左侧（`已用 1.5 GB / 5 GB` / `未获取到配额`）。
    pub used_label: String,
    /// 图例右侧（`预计上传 2.3 GB`）。
    pub expected_label: String,
    /// 提示说明（空选择 / 未知 / 不足 / 剩余）。
    pub hint: String,
    /// 已用占比 0..=1。
    pub used_fraction: f32,
    /// 预计上传占比 0..=1（不超过剩余空间比例）。
    pub estimate_fraction: f32,
}

/// 按定稿口径求值勾选、容量与提示（预计上传缺省取所选分类本地字节）。
pub fn evaluate_scope(
    selection: ScopeSelection,
    inventory: ScopeInventory,
    quota: CloudQuota,
) -> ScopeEvaluation {
    evaluate_scope_estimated(selection, inventory, quota, None)
}

/// 按定稿口径求值；`estimated_upload_bytes` 为底层真实「预计上传」字节（未知时回落所选本地字节）。
pub fn evaluate_scope_estimated(
    selection: ScopeSelection,
    inventory: ScopeInventory,
    quota: CloudQuota,
    estimated_upload_bytes: Option<u64>,
) -> ScopeEvaluation {
    let selected = inventory.selected(selection);
    let selected_count = selected.count;
    let selected_bytes = selected.bytes;
    let estimate_bytes = estimated_upload_bytes.unwrap_or(selected_bytes);
    let empty = selection.none_selected();
    let available = quota.available_bytes();
    let unknown = available.is_none();
    let total_bytes = match quota {
        CloudQuota::Known { total_bytes, .. } => total_bytes,
        _ => 0,
    };
    let over_by = available.and_then(|avail| (estimate_bytes > avail).then(|| estimate_bytes - avail));
    let remaining = available.and_then(|avail| (estimate_bytes <= avail).then(|| avail - estimate_bytes));
    let warn = over_by.is_some();
    let can_start = !empty && !warn;
    // 视频已关仍超限时没有「取消选择视频」可做，只显示提示，不摆无效修复按钮。
    let show_fix = !empty && (unknown || (warn && selection.videos));
    let fix_label = if !show_fix {
        ""
    } else if unknown {
        SCOPE_FIX_REFRESH
    } else {
        SCOPE_FIX_DROP_VIDEOS
    };
    let hint = if empty {
        SCOPE_HINT_EMPTY.to_string()
    } else if unknown {
        SCOPE_HINT_UNKNOWN.to_string()
    } else if let Some(over) = over_by {
        format!(
            "云端还差 {}。请减少同步内容或释放云端空间。",
            format_scope_size(over)
        )
    } else {
        format!(
            "同步后预计还剩 {}。",
            format_scope_size(remaining.unwrap_or(0))
        )
    };
    let total_label = if unknown {
        "容量未知".to_string()
    } else {
        format!("可用 {}", format_scope_size(available.unwrap_or(0)))
    };
    let used_label = match quota {
        CloudQuota::Unknown => "未获取到配额".to_string(),
        CloudQuota::UsedOnly { used_bytes } => {
            format!("已用 {}", format_scope_size(used_bytes))
        }
        CloudQuota::Known {
            used_bytes,
            total_bytes,
        } => format!(
            "已用 {} / {}",
            format_scope_size(used_bytes),
            format_scope_size(total_bytes)
        ),
    };
    let (used_fraction, estimate_fraction) = match quota {
        CloudQuota::Known {
            used_bytes,
            total_bytes,
        } if total_bytes > 0 => {
            let total = total_bytes as f64;
            let used = (used_bytes as f64 / total).clamp(0.0, 1.0);
            let est = (estimate_bytes as f64 / total).clamp(0.0, 1.0 - used);
            (used as f32, est as f32)
        }
        // 仅已知云端已用、上限未知：按「已用 + 预计上传」占比填充分段条（不冒充剩余/上限）。
        CloudQuota::UsedOnly { used_bytes } => {
            let denom = used_bytes.saturating_add(estimate_bytes);
            if denom > 0 {
                let used = (used_bytes as f64 / denom as f64).clamp(0.0, 1.0);
                let est = (estimate_bytes as f64 / denom as f64).clamp(0.0, 1.0 - used);
                (used as f32, est as f32)
            } else {
                (0.0, 0.0)
            }
        }
        _ => (0.0, 0.0),
    };
    ScopeEvaluation {
        selected_count,
        selected_bytes: estimate_bytes,
        empty,
        unknown,
        warn,
        over_by,
        can_start,
        show_fix,
        fix_label,
        total_label,
        count_label: format!("已选 {} 项", format_scope_count(selected_count)),
        used_label,
        expected_label: format!("预计上传 {}", format_scope_size(estimate_bytes)),
        hint,
        used_fraction,
        estimate_fraction,
    }
}

/// 首次连接流程所处阶段。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScopeFlowPhase {
    /// 已开始（含旧库升级：保持运行态不被强制打断）。
    #[default]
    Started,
    /// 待选范围（首次连接/更换存储保存后）。
    Choosing,
    /// 稍后设置：已记住勾选，重启不自动传。
    Deferred,
}

/// 首次同步区块「继续同步/暂停同步」点击语义。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScopePauseAction {
    /// 空间不足阻塞且未暂停：手动重试（清退避、不改 paused）。
    RetryNow,
    /// 真实暂停态或正常同步中：切换暂停开关。
    TogglePause,
}

/// 按阻塞/暂停状态裁决点击动作：阻塞态第一次点不得把同步反而暂停。
pub fn scope_pause_action(blocked: bool, paused: bool) -> ScopePauseAction {
    if blocked && !paused {
        ScopePauseAction::RetryNow
    } else {
        ScopePauseAction::TogglePause
    }
}

/// 运行态顶部/首次同步区块的暂停-继续按钮文案：空间不足阻塞且未暂停时显示「继续同步」。
pub fn daily_pause_toggle_label(quota_blocked: bool, paused: bool) -> &'static str {
    if (quota_blocked && !paused) || paused {
        "继续同步"
    } else {
        "暂停同步"
    }
}

/// 修复按钮动作（纯状态结果，调用方按需派发底层刷新）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScopeFixOutcome {
    /// 未知容量：重新获取配额。
    RefreshQuota,
    /// 容量不足：取消勾选视频。
    DroppedVideos,
    /// 当前无需修复。
    Noop,
}

/// 首次连接范围选择/开始/稍后设置视图（由 `CloudSyncState` 的真实同步范围/开始门/容量推导）。
#[derive(Clone, Debug, PartialEq)]
pub struct CloudScopeState {
    /// 流程阶段。
    pub phase: ScopeFlowPhase,
    /// 当前勾选（图像/剪藏默认开、视频默认关）。
    pub selection: ScopeSelection,
    /// 本机分类统计（底层 `SyncCapacity.usage`；未就绪为 None）。
    pub inventory: Option<ScopeInventory>,
    /// 云端容量（底层 `cloud_used_bytes / cloud_limit_bytes`）。
    pub quota: CloudQuota,
    /// 底层真实「预计上传」字节（容量回包与当前勾选一致时生效）。
    pub estimated_upload_bytes: Option<u64>,
    /// 是否正在重新获取容量/配额。
    pub loading_quota: bool,
    /// 首次同步是否已完成。
    pub first_sync_completed: bool,
}

impl Default for CloudScopeState {
    fn default() -> Self {
        Self::legacy()
    }
}

impl CloudScopeState {
    /// 由界面云同步真实状态推导（不另存一份选择/开始/容量，避免双真相）。
    pub fn from_sync_state(state: &CloudSyncState) -> Self {
        let phase = if !state.connected() {
            ScopeFlowPhase::Choosing
        } else {
            match state.sync_start {
                // 与底层 `scope_started()` 同口径：Started 且至少选了一类才算已开始（空选择 fail-closed）。
                SyncStartState::Started if state.sync_scope.any_selected() => ScopeFlowPhase::Started,
                SyncStartState::Deferred if state.sync_scope.any_selected() => {
                    ScopeFlowPhase::Deferred
                }
                SyncStartState::Started | SyncStartState::Deferred | SyncStartState::NotStarted => {
                    ScopeFlowPhase::Choosing
                }
            }
        };
        let (inventory, quota, estimated_upload_bytes) = match state.capacity.as_ref() {
            Some(capacity) => (
                Some(ScopeInventory::from_usage(&capacity.usage)),
                CloudQuota::from_capacity(capacity),
                (capacity.scope == state.sync_scope).then_some(capacity.estimated_upload_bytes),
            ),
            None => (None, CloudQuota::Unknown, None),
        };
        let first_sync_completed =
            phase == ScopeFlowPhase::Started && state.last_sync_ms.is_some();
        Self {
            phase,
            selection: state.sync_scope,
            inventory,
            quota,
            estimated_upload_bytes,
            loading_quota: state.capacity_loading,
            first_sync_completed,
        }
    }

    /// 旧库/已连接（升级不被强制打断）：直接视为已开始并完成首次同步。
    pub fn legacy() -> Self {
        Self {
            phase: ScopeFlowPhase::Started,
            selection: ScopeSelection::default(),
            inventory: None,
            quota: CloudQuota::Unknown,
            estimated_upload_bytes: None,
            loading_quota: false,
            first_sync_completed: true,
        }
    }

    /// 新连接保存后进入待选范围（默认勾选，尚未开始、零上传）。
    pub fn begin_pending() -> Self {
        Self {
            phase: ScopeFlowPhase::Choosing,
            selection: ScopeSelection::default(),
            inventory: None,
            quota: CloudQuota::Unknown,
            estimated_upload_bytes: None,
            loading_quota: false,
            first_sync_completed: false,
        }
    }

    /// 从底层持久化恢复（重启）：稍后设置保持稍后、绝不自动开始。
    pub fn restore(
        selection: ScopeSelection,
        started: bool,
        deferred: bool,
        first_sync_completed: bool,
    ) -> Self {
        let phase = if started {
            ScopeFlowPhase::Started
        } else if deferred {
            ScopeFlowPhase::Deferred
        } else {
            ScopeFlowPhase::Choosing
        };
        Self {
            phase,
            selection,
            inventory: None,
            quota: CloudQuota::Unknown,
            estimated_upload_bytes: None,
            loading_quota: false,
            first_sync_completed: if started { first_sync_completed } else { false },
        }
    }

    /// 进入设置页时应落位的场景：已开始→Running，稍后→ScopeDeferred，待选→ScopeChoose。
    pub fn entry_scene(&self) -> CloudSyncScene {
        match self.phase {
            ScopeFlowPhase::Started => CloudSyncScene::Running,
            ScopeFlowPhase::Choosing => CloudSyncScene::ScopeChoose,
            ScopeFlowPhase::Deferred => CloudSyncScene::ScopeDeferred,
        }
    }

    /// 是否已显式开始（旧库为 true）。
    pub fn started(&self) -> bool {
        self.phase == ScopeFlowPhase::Started
    }

    /// 是否处于稍后设置态。
    pub fn deferred(&self) -> bool {
        self.phase == ScopeFlowPhase::Deferred
    }

    /// 当前求值（含底层真实预计上传字节；未就绪库存按空统计）。
    pub fn evaluation(&self) -> ScopeEvaluation {
        evaluate_scope_estimated(
            self.selection,
            self.inventory.unwrap_or_default(),
            self.quota,
            self.estimated_upload_bytes,
        )
    }

    /// 切换分类勾选：仅在待选阶段允许改勾选（稍后/已开始走各自流程）。
    pub fn toggle(&mut self, category: ScopeCategory) -> bool {
        if self.phase != ScopeFlowPhase::Choosing {
            return false;
        }
        let next = !self.selection.get(category);
        self.selection.set(category, next);
        true
    }

    /// 运行态调整已开始的范围（已开始后回看/调整；由底层决定增量上传/不误删）。
    pub fn adjust_started(&mut self, category: ScopeCategory, on: bool) -> bool {
        if self.phase != ScopeFlowPhase::Started || self.selection.get(category) == on {
            return false;
        }
        let mut next = self.selection;
        next.set(category, on);
        if next.none_selected() {
            // 运行态不让取消最后一个已选分类（避免空范围回落 NotStarted/报错回滚）。
            return false;
        }
        self.selection = next;
        true
    }

    /// 「稍后设置」：记住勾选、保留连接，重启不自动传。
    pub fn defer(&mut self) -> bool {
        if self.phase != ScopeFlowPhase::Choosing {
            return false;
        }
        self.phase = ScopeFlowPhase::Deferred;
        true
    }

    /// 从稍后设置回到选择页（保留勾选）。
    pub fn reopen(&mut self) -> bool {
        if self.phase != ScopeFlowPhase::Deferred {
            return false;
        }
        self.phase = ScopeFlowPhase::Choosing;
        true
    }

    /// 显式「开始同步」：容量不足/未选时拒绝；未知容量允许手动开始；返回带勾选的开始请求。
    pub fn start(&mut self) -> Option<ScopeSelection> {
        if !matches!(self.phase, ScopeFlowPhase::Choosing | ScopeFlowPhase::Deferred) {
            return None;
        }
        if !self.evaluation().can_start {
            return None;
        }
        self.phase = ScopeFlowPhase::Started;
        self.first_sync_completed = false;
        Some(self.selection)
    }

    /// 容量提示旁的修复动作：未知→重新获取配额；不足→取消选择视频。
    pub fn fix(&mut self) -> ScopeFixOutcome {
        let eval = self.evaluation();
        if !eval.show_fix {
            return ScopeFixOutcome::Noop;
        }
        if eval.unknown {
            self.loading_quota = true;
            ScopeFixOutcome::RefreshQuota
        } else {
            self.selection.videos = false;
            ScopeFixOutcome::DroppedVideos
        }
    }

    /// 配额刷新回包（未知回填或保持未知）。
    pub fn apply_quota(&mut self, quota: CloudQuota) {
        self.quota = quota;
        self.loading_quota = false;
    }

    /// 库存统计回包。
    pub fn apply_inventory(&mut self, inventory: ScopeInventory) {
        self.inventory = Some(inventory);
    }

    /// 首次同步成功完成。
    pub fn mark_first_sync_complete(&mut self) {
        self.first_sync_completed = true;
    }

    /// 断开连接/换库复位为旧库基线（随后新连接会再 `begin_pending`）。
    pub fn reset(&mut self) {
        *self = Self::legacy();
    }
}

impl CloudSyncState {
    /// 当前首次连接范围视图（真实来自 `sync_scope` / `sync_start` / `capacity`）。
    pub fn scope_view(&self) -> CloudScopeState {
        CloudScopeState::from_sync_state(self)
    }

    /// 乐观写入本地勾选（随后由 `cloud_sync_defer_scope` / `cloud_sync_start_sync` 持久化）。
    pub fn set_local_scope(&mut self, scope: SyncScope) {
        self.sync_scope = scope;
        self.sync_videos = scope.videos;
        self.recompute_status();
    }

    /// 应用后台节流回传的真实同步进度；代次不匹配返回 `false`。
    pub fn apply_progress(&mut self, library_gen: u64, progress: SyncProgress) -> bool {
        if !self.is_current_library(library_gen) {
            return false;
        }
        if self.paused || !self.connected() {
            return false;
        }
        self.progress = Some(progress);
        true
    }

    /// 应用底层容量回包（失败保留旧值，未知仍为 None，不冒充 0）。
    pub fn apply_capacity(&mut self, library_gen: u64, result: Result<SyncCapacity, String>) -> bool {
        if !self.is_current_library(library_gen) {
            return false;
        }
        self.capacity_loading = false;
        if let Ok(capacity) = result {
            self.capacity = Some(capacity);
        }
        true
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/cloud_scope_ui_tests.rs"]
mod tests;
