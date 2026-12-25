//! 首次连接「先选同步范围再传」的界面纯逻辑（按 20261225 定稿原型 1:1）。
//!
//! 负责：分类勾选（图像/剪藏默认开、视频默认关）、容量条（云端已用 + 预计上传）、
//! 容量未知/不足态、超限提示、稍后设置（记住勾选不自动传）、显式开始与首次同步进度映射。
//!
//! 底层（第一批）职责：选择与开始状态持久化、云端已用/容量查询、按分类过滤上传、
//! 后台自动任务不可绕过。本模块只做纯状态与展示映射，不发起任何网络/磁盘操作。

use fullfold_core::sync::{SyncPhase, SyncProgress};

use super::super::CloudSyncScene;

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

/// 分类勾选状态（图像/剪藏默认开，视频默认关）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScopeSelection {
    /// 图像。
    pub images: bool,
    /// 剪藏。
    pub clips: bool,
    /// 视频原文件。
    pub videos: bool,
}

impl Default for ScopeSelection {
    fn default() -> Self {
        Self {
            images: true,
            clips: true,
            videos: false,
        }
    }
}

impl ScopeSelection {
    /// 是否一类都未选。
    pub fn none_selected(self) -> bool {
        !self.images && !self.clips && !self.videos
    }

    /// 已选分类数。
    pub fn count(self) -> usize {
        usize::from(self.images) + usize::from(self.clips) + usize::from(self.videos)
    }

    /// 读取某分类勾选态。
    pub fn get(self, category: ScopeCategory) -> bool {
        match category {
            ScopeCategory::Images => self.images,
            ScopeCategory::Clips => self.clips,
            ScopeCategory::Videos => self.videos,
        }
    }

    /// 写入某分类勾选态。
    pub fn set(&mut self, category: ScopeCategory, on: bool) {
        match category {
            ScopeCategory::Images => self.images = on,
            ScopeCategory::Clips => self.clips = on,
            ScopeCategory::Videos => self.videos = on,
        }
    }

    /// 已选分类名的顿号串（如「图像、剪藏」）。
    pub fn label(self) -> String {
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

/// 云端容量（已知或未知）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CloudQuota {
    /// 未获取到配额（允许提示后手动开始）。
    #[default]
    Unknown,
    /// 已获取到配额（已用 + 总量）。
    Known {
        /// 云端已用字节数。
        used_bytes: u64,
        /// 云端总容量字节数。
        total_bytes: u64,
    },
}

impl CloudQuota {
    /// 可用字节数；未知返回 `None`。
    pub fn available_bytes(self) -> Option<u64> {
        match self {
            Self::Unknown => None,
            Self::Known {
                used_bytes,
                total_bytes,
            } => Some(total_bytes.saturating_sub(used_bytes)),
        }
    }

    /// 是否已知。
    pub fn is_known(self) -> bool {
        !matches!(self, Self::Unknown)
    }
}

/// 字节数按定稿口径格式化：≥1000 MB 显示 GB（1024 进制、最多两位小数去尾零），否则四舍五入 MB。
pub fn format_scope_size(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb >= 1000.0 {
        let gb = bytes as f64 / (1024.0 * 1024.0 * 1024.0);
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

/// 按定稿口径求值勾选、容量与提示（图像/剪藏默认开、视频默认关由 `selection` 决定）。
pub fn evaluate_scope(
    selection: ScopeSelection,
    inventory: ScopeInventory,
    quota: CloudQuota,
) -> ScopeEvaluation {
    let selected = inventory.selected(selection);
    let selected_count = selected.count;
    let selected_bytes = selected.bytes;
    let empty = selection.none_selected();
    let (unknown, used_bytes, total_bytes, available) = match quota {
        CloudQuota::Unknown => (true, 0, 0, None),
        CloudQuota::Known {
            used_bytes,
            total_bytes,
        } => (
            false,
            used_bytes,
            total_bytes,
            Some(total_bytes.saturating_sub(used_bytes)),
        ),
    };
    let over_by = available.and_then(|avail| (selected_bytes > avail).then(|| selected_bytes - avail));
    let remaining = available.and_then(|avail| (selected_bytes <= avail).then(|| avail - selected_bytes));
    let warn = over_by.is_some();
    let can_start = !empty && !warn;
    let show_fix = !empty && (unknown || warn);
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
    let used_label = if unknown {
        "未获取到配额".to_string()
    } else {
        format!(
            "已用 {} / {}",
            format_scope_size(used_bytes),
            format_scope_size(total_bytes)
        )
    };
    let (used_fraction, estimate_fraction) = if unknown || total_bytes == 0 {
        (0.0, 0.0)
    } else {
        let total = total_bytes as f64;
        let used = (used_bytes as f64 / total).clamp(0.0, 1.0);
        let est = (selected_bytes as f64 / total).clamp(0.0, 1.0 - used);
        (used as f32, est as f32)
    };
    ScopeEvaluation {
        selected_count,
        selected_bytes,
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
        expected_label: format!("预计上传 {}", format_scope_size(selected_bytes)),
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

/// 首次连接范围选择/开始/稍后设置状态（挂在 `CloudSyncState.scope`，跟随快照代次重置）。
#[derive(Clone, Debug, PartialEq)]
pub struct CloudScopeState {
    /// 流程阶段。
    pub phase: ScopeFlowPhase,
    /// 当前勾选（图像/剪藏默认开、视频默认关）。
    pub selection: ScopeSelection,
    /// 本机分类统计（底层提供；未就绪为 None）。
    pub inventory: Option<ScopeInventory>,
    /// 云端容量。
    pub quota: CloudQuota,
    /// 是否正在重新获取配额。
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
    /// 旧库/已连接（升级不被强制打断）：直接视为已开始并完成首次同步。
    pub fn legacy() -> Self {
        Self {
            phase: ScopeFlowPhase::Started,
            selection: ScopeSelection::default(),
            inventory: None,
            quota: CloudQuota::Unknown,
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

    /// 当前求值（未就绪库存按空统计）。
    pub fn evaluation(&self) -> ScopeEvaluation {
        evaluate_scope(
            self.selection,
            self.inventory.unwrap_or_default(),
            self.quota,
        )
    }

    /// 切换分类勾选：仅在待选/稍后阶段（未开始时）允许改勾选。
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
        self.selection.set(category, on);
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

/// 首次同步进度展示（真实 `SyncProgress` + 暂停/容量不足/超限状态映射）。
#[derive(Clone, Debug, PartialEq)]
pub struct ScopeRunView {
    /// 当前阶段文案（如「正在扫描图库」「正在上传」）。
    pub phase: String,
    /// 百分比 0..=100。
    pub percent: u32,
    /// 进度条占比 0..=1。
    pub fraction: f32,
    /// 已扫描计数文案。
    pub scanned_label: String,
    /// 已上传计数文案。
    pub uploaded_label: String,
    /// 字节文案（`已上传 X / Y`）。
    pub bytes_label: String,
    /// 状态说明。
    pub status: String,
    /// 暂停/继续按钮文案（完成后为 None）。
    pub pause_label: Option<&'static str>,
    /// 暂停/继续按钮是否为主按钮（暂停中/空间不足时为 true）。
    pub pause_primary: bool,
    /// 是否已完成。
    pub done: bool,
    /// 是否因空间不足暂停。
    pub blocked: bool,
    /// 超限文件局部提示（其余继续，不阻断）。
    pub oversize_note: Option<String>,
}

/// 由真实进度与冻结/暂停状态推导首次同步展示。
#[allow(clippy::too_many_arguments)]
pub fn scope_run_view(
    selection: ScopeSelection,
    inventory: Option<ScopeInventory>,
    progress: Option<&SyncProgress>,
    paused: bool,
    completed: bool,
    quota_blocked: bool,
    provider: &str,
    skipped_oversize: usize,
) -> ScopeRunView {
    let inv = inventory.unwrap_or_default();
    let selected = inv.selected(selection);
    let total_count = selected.count;
    let total_bytes = selected.bytes;
    let oversize_note = (skipped_oversize > 0)
        .then(|| fullfold_core::sync::oversize_notice(skipped_oversize));
    if completed && !quota_blocked {
        return ScopeRunView {
            phase: "同步完成".to_string(),
            percent: 100,
            fraction: 1.0,
            scanned_label: format!("{} / {} 项", format_scope_count(total_count), format_scope_count(total_count)),
            uploaded_label: format!("{} / {} 项", format_scope_count(total_count), format_scope_count(total_count)),
            bytes_label: format!(
                "已上传 {} / {}",
                format_scope_size(total_bytes),
                format_scope_size(total_bytes)
            ),
            status: format!("所选内容已同步到 {provider}。"),
            pause_label: None,
            pause_primary: false,
            done: true,
            blocked: false,
            oversize_note,
        };
    }
    let Some(progress) = progress else {
        let phase = if paused {
            "已暂停".to_string()
        } else {
            "等待开始".to_string()
        };
        return ScopeRunView {
            phase,
            percent: 0,
            fraction: 0.0,
            scanned_label: format!("0 / {} 项", format_scope_count(total_count)),
            uploaded_label: format!("0 / {} 项", format_scope_count(total_count)),
            bytes_label: format!("已上传 0 MB / {}", format_scope_size(total_bytes)),
            status: if paused {
                SCOPE_PAUSED_NOTE.to_string()
            } else {
                SCOPE_RUNNING_NOTE.to_string()
            },
            pause_label: Some(if paused { "继续同步" } else { "暂停同步" }),
            pause_primary: paused,
            done: false,
            blocked: false,
            oversize_note,
        };
    };
    let scanning = progress.phase == SyncPhase::Scanning;
    let scanned_total = progress.items_total.or(inv_selected_count(inv, selection));
    let scanned = match progress.phase {
        SyncPhase::Scanning => match scanned_total {
            Some(total) if total > 0 => format!(
                "{} / {} 项",
                format_scope_count(progress.items_scanned.min(total)),
                format_scope_count(total)
            ),
            _ => format!("已扫描 {} 条", format_scope_count(progress.items_scanned)),
        },
        _ => match scanned_total {
            Some(total) if total > 0 => format!(
                "{} / {} 项",
                format_scope_count(total),
                format_scope_count(total)
            ),
            _ => format!("已扫描 {} 条", format_scope_count(progress.items_scanned)),
        },
    };
    let mut fraction = if scanning {
        0.0
    } else if let Some(total) = progress.bytes_upload_total.filter(|t| *t > 0) {
        (progress.bytes_uploaded as f64 / total as f64).clamp(0.0, 1.0) as f32
    } else if let Some(total) = progress.objects_total.filter(|t| *t > 0) {
        (progress.objects_done as f64 / total as f64).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let uploaded_total_bytes = progress.bytes_upload_total.unwrap_or(total_bytes);
    let blocked = quota_blocked;
    if blocked {
        fraction = fraction.min(0.999);
    }
    let percent = (fraction * 100.0).floor() as u32;
    let mut phase = if scanning {
        "正在扫描图库".to_string()
    } else if progress.phase == SyncPhase::Uploading {
        if progress.detail.trim().is_empty() {
            "正在上传".to_string()
        } else {
            format!("正在上传 · {}", progress.detail.trim())
        }
    } else if progress.phase == SyncPhase::Downloading {
        "正在读取云端变更".to_string()
    } else {
        "正在完成同步".to_string()
    };
    let uploaded_label = match (scanning, progress.objects_total) {
        (true, _) => format!("0 / {} 项", format_scope_count(total_count)),
        (false, Some(total)) => format!(
            "{} / {} 个对象",
            format_scope_count(progress.objects_done.min(total)),
            format_scope_count(total)
        ),
        (false, None) => format!(
            "{} / {} 项",
            format_scope_count(progress.objects_done.min(total_count)),
            format_scope_count(total_count)
        ),
    };
    let bytes_label = if scanning {
        format!(
            "已扫描 {} / {}",
            format_scope_size(progress.bytes_scanned),
            format_scope_size(progress.bytes_total.unwrap_or(total_bytes))
        )
    } else {
        format!(
            "已上传 {} / {}",
            format_scope_size(progress.bytes_uploaded.min(uploaded_total_bytes)),
            format_scope_size(uploaded_total_bytes)
        )
    };
    let status = if blocked {
        SCOPE_BLOCKED_NOTE.to_string()
    } else if paused {
        SCOPE_PAUSED_NOTE.to_string()
    } else {
        SCOPE_RUNNING_NOTE.to_string()
    };
    if blocked {
        phase = SCOPE_BLOCKED_PHASE.to_string();
    } else if paused {
        phase = format!("已暂停 · {phase}");
    }
    let (pause_label, pause_primary) = if blocked || paused {
        (Some("继续同步"), true)
    } else {
        (Some("暂停同步"), false)
    };
    ScopeRunView {
        phase,
        percent: if blocked { percent.min(99) } else { percent },
        fraction,
        scanned_label: scanned,
        uploaded_label,
        bytes_label,
        status,
        pause_label,
        pause_primary,
        done: false,
        blocked,
        oversize_note,
    }
}

fn inv_selected_count(inv: ScopeInventory, selection: ScopeSelection) -> Option<usize> {
    let count = inv.selected(selection).count;
    (count > 0).then_some(count)
}

#[cfg(test)]
#[path = "../../../../tests/unit/cloud_scope_ui_tests.rs"]
mod tests;
