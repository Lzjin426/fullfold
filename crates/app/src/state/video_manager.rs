//! 「离线视频管理」弹窗状态与纯函数（方案 A：独立居中管理弹窗）。
//!
//! 只保留可单测的视图模型、选择集合、保护分类文案、确认层级按键裁决与离场动画状态，
//! 不直接触达 GPUI 实体或后台通道。

use std::collections::BTreeSet;

use web_time::Instant;

use crate::api::{
    DiskSpaceReport, OfflineVideoEntry, VideoProtection, VideoReleaseOutcome, VideoReleaseTarget,
};

/// 视频槽位稳定键：`(item_id, video_id)`。
pub(crate) type VideoKey = (String, String);

/// 释放成功后的列表平滑离场时长（毫秒）。
pub(crate) const VIDEO_REMOVE_FADE_MS: u64 = 180;
/// 离场横向位移（px）。
pub(crate) const VIDEO_REMOVE_SHIFT_PX: f32 = 8.0;

pub(crate) fn video_key(item_id: &str, video_id: &str) -> VideoKey {
    (item_id.to_string(), video_id.to_string())
}

/// 管理弹窗顶部筛选胶囊。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum VideoManagerFilter {
    #[default]
    All,
    Releasable,
    Protected,
}

impl VideoManagerFilter {
    pub(crate) fn matches(self, entry: &OfflineVideoEntry) -> bool {
        match self {
            Self::All => true,
            Self::Releasable => entry.protection.is_none(),
            Self::Protected => entry.protection.is_some(),
        }
    }
}

/// 管理弹窗排序方式：体积从大到小 / 时间最新。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum VideoManagerSort {
    #[default]
    SizeDesc,
    TimeDesc,
}

impl VideoManagerSort {
    pub(crate) fn toggled(self) -> Self {
        match self {
            Self::SizeDesc => Self::TimeDesc,
            Self::TimeDesc => Self::SizeDesc,
        }
    }
}

/// 排序按钮文案：体积最大 / 最新（英文 Newest）。
pub(crate) fn sort_label(sort: VideoManagerSort) -> &'static str {
    match sort {
        VideoManagerSort::SizeDesc => crate::i18n::t("体积最大"),
        VideoManagerSort::TimeDesc => {
            if crate::i18n::lang() == crate::i18n::Lang::En {
                "Newest"
            } else {
                "最新"
            }
        }
    }
}

/// 直接入口（右键菜单 / 阅读器内联菜单「删除本地视频（仅保留封面）」）的确认目标。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DirectVideoReleaseConfirm {
    pub item_id: String,
    /// 指定视频槽位；`None` 沿用条目首条已下载视频。
    pub video_id: Option<String>,
}

/// 释放前的二次确认层（默认聚焦取消，回车不误删；确认所示数量/体积与执行集合一致）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct VideoReleaseConfirm {
    pub stamp: String,
    pub request_id: u64,
    /// 锁定的执行目标（只含可释放网页剪藏缓存，已去重）。
    pub targets: Vec<VideoReleaseTarget>,
    /// 锁定目标的本地文件字节数合计。
    pub bytes: u64,
    /// 单条释放时用于确认文案的标题提示。
    pub single_title: Option<String>,
    /// 当前焦点是否在危险确认按钮；默认 false（安全停在「取消」）。
    pub confirm_focused: bool,
    pub busy: bool,
    pub error: Option<String>,
    /// 直接入口目标；`None` 表示来自「离线视频管理」弹窗（按报告集合释放）。
    pub direct: Option<DirectVideoReleaseConfirm>,
}

impl VideoReleaseConfirm {
    pub(crate) fn can_confirm(&self) -> bool {
        !self.busy && !self.targets.is_empty()
    }
}

/// 已成功释放、正在等待平滑离场后从列表移除的行。
#[derive(Clone, Debug)]
pub(crate) struct PendingVideoRemoval {
    pub key: VideoKey,
    pub target: VideoReleaseTarget,
    pub bytes: u64,
    pub started: Instant,
}

/// 「离线视频管理」弹窗界面状态（切库时整体复位）。
#[derive(Debug, Default)]
pub(crate) struct VideoManagerState {
    pub open: bool,
    pub filter: VideoManagerFilter,
    pub sort: VideoManagerSort,
    pub selected: BTreeSet<VideoKey>,
    pub confirm: Option<VideoReleaseConfirm>,
    /// 在途释放请求号（匹配迟到回包）。
    pub pending_request_id: Option<u64>,
    /// 正在平滑离场的已释放行。
    pub removing: Vec<PendingVideoRemoval>,
    /// 离场动画期间迟到的磁盘扫描回包，待移除完成后再应用，避免行提前消失。
    pub deferred_report: Option<DiskSpaceReport>,
    /// 弹窗内联错误（清晰可读，不阻塞继续操作）。
    pub error: Option<String>,
    /// 底部 ⓘ 说明浮层是否被点击固定展开。
    pub info_open: bool,
    /// 底部 ⓘ 说明浮层是否因悬停显示。
    pub info_hovered: bool,
}

impl VideoManagerState {
    pub(crate) fn open_fresh(&mut self) {
        self.open = true;
        self.selected.clear();
        self.confirm = None;
        self.error = None;
        self.info_open = false;
        self.info_hovered = false;
    }

    pub(crate) fn close(&mut self) {
        self.open = false;
        self.selected.clear();
        self.confirm = None;
        self.error = None;
        self.info_open = false;
        self.info_hovered = false;
    }

    pub(crate) fn confirm_open(&self) -> bool {
        self.confirm.is_some()
    }

    pub(crate) fn release_pending(&self) -> bool {
        self.pending_request_id.is_some()
    }

    pub(crate) fn has_removing(&self) -> bool {
        !self.removing.is_empty()
    }

    pub(crate) fn begin_removing(
        &mut self,
        entries: &[OfflineVideoEntry],
        released: &[VideoReleaseTarget],
        now: Instant,
    ) {
        for target in released {
            let key = video_key(&target.item_id, &target.video_id);
            if self.removing.iter().any(|row| row.key == key) {
                continue;
            }
            let Some(entry) = entries
                .iter()
                .find(|entry| entry.item_id == target.item_id && entry.video_id == target.video_id)
            else {
                continue;
            };
            self.removing.push(PendingVideoRemoval {
                key,
                target: target.clone(),
                bytes: entry.bytes,
                started: now,
            });
        }
    }

    /// 推进离场状态：返回已到期的行（调用方据此从报告缓存中移除）以及是否还有在途动画。
    pub(crate) fn step_removals(
        &mut self,
        now: Instant,
        immediate: bool,
    ) -> Vec<PendingVideoRemoval> {
        let mut finished = Vec::new();
        let mut keep = Vec::new();
        for row in self.removing.drain(..) {
            let elapsed = now.saturating_duration_since(row.started).as_millis() as u64;
            if immediate || elapsed >= VIDEO_REMOVE_FADE_MS {
                finished.push(row);
            } else {
                keep.push(row);
            }
        }
        self.removing = keep;
        finished
    }

    /// 当前行离场视觉：`(透明度, 横向位移 px)`；不在离场中返回 `None`。
    pub(crate) fn removal_visual(
        &self,
        item_id: &str,
        video_id: &str,
        now: Instant,
    ) -> Option<(f32, f32)> {
        let row = self
            .removing
            .iter()
            .find(|row| row.key.0 == item_id && row.key.1 == video_id)?;
        let elapsed = now.saturating_duration_since(row.started).as_millis() as f32;
        let t = (elapsed / VIDEO_REMOVE_FADE_MS as f32).clamp(0.0, 1.0);
        let eased = 1.0 - (1.0 - t).powi(3);
        Some((1.0 - eased, VIDEO_REMOVE_SHIFT_PX * eased))
    }

    /// 清理已不存在或已受保护的选择项，防止迟到扫描让旧选择仍被计入。
    pub(crate) fn prune_selection(&mut self, entries: &[OfflineVideoEntry]) {
        self.selected.retain(|key| {
            entries.iter().any(|entry| {
                entry.item_id == key.0 && entry.video_id == key.1 && entry.protection.is_none()
            })
        });
    }
}

/// 按筛选胶囊过滤（保序）。
pub(crate) fn filter_entries<'a>(
    entries: &'a [OfflineVideoEntry],
    filter: VideoManagerFilter,
) -> Vec<&'a OfflineVideoEntry> {
    entries
        .iter()
        .filter(|entry| filter.matches(entry))
        .collect()
}

/// 筛选并按当前排序输出（返回克隆，便于渲染阶段独立于借用）。
pub(crate) fn visible_entries(
    entries: &[OfflineVideoEntry],
    filter: VideoManagerFilter,
    sort: VideoManagerSort,
) -> Vec<OfflineVideoEntry> {
    let mut out: Vec<OfflineVideoEntry> = filter_entries(entries, filter)
        .into_iter()
        .cloned()
        .collect();
    out.sort_by(|left, right| match sort {
        VideoManagerSort::SizeDesc => right
            .bytes
            .cmp(&left.bytes)
            .then_with(|| right.added_at_ms.cmp(&left.added_at_ms))
            .then_with(|| left.item_id.cmp(&right.item_id))
            .then_with(|| left.video_id.cmp(&right.video_id)),
        VideoManagerSort::TimeDesc => right
            .added_at_ms
            .cmp(&left.added_at_ms)
            .then_with(|| right.bytes.cmp(&left.bytes))
            .then_with(|| left.item_id.cmp(&right.item_id))
            .then_with(|| left.video_id.cmp(&right.video_id)),
    });
    out
}

/// 当前筛选下可全选集合的勾选/半选视图。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SelectionSummary {
    pub selectable: usize,
    pub selected: usize,
    pub all_selected: bool,
    pub partial: bool,
}

/// 计算当前筛选下的全选/半选状态（只统计仍可释放且可见的条目）。
pub(crate) fn selection_summary(
    entries: &[OfflineVideoEntry],
    filter: VideoManagerFilter,
    selected: &BTreeSet<VideoKey>,
) -> SelectionSummary {
    let keys = selectable_keys(entries, filter);
    let total = keys.len();
    let chosen = keys.iter().filter(|key| selected.contains(*key)).count();
    SelectionSummary {
        selectable: total,
        selected: chosen,
        all_selected: total > 0 && chosen == total,
        partial: chosen > 0 && chosen < total,
    }
}

/// 切换单条释放勾选；受保护、已消失或在途释放期间一律忽略。
pub(crate) fn toggle_selection(
    selected: &mut BTreeSet<VideoKey>,
    entries: &[OfflineVideoEntry],
    key: &VideoKey,
    pending: bool,
) -> bool {
    if pending {
        return false;
    }
    let releasable = entries.iter().any(|entry| {
        entry.protection.is_none() && entry.item_id == key.0 && entry.video_id == key.1
    });
    if !releasable {
        return false;
    }
    if !selected.remove(key) {
        selected.insert(key.clone());
    }
    true
}

/// 全选/取消当前筛选下全部可释放项（受保护筛选下为空操作）。
pub(crate) fn toggle_select_all(
    selected: &mut BTreeSet<VideoKey>,
    entries: &[OfflineVideoEntry],
    filter: VideoManagerFilter,
    pending: bool,
) -> bool {
    if pending {
        return false;
    }
    let keys = selectable_keys(entries, filter);
    if keys.is_empty() {
        return false;
    }
    let all_selected = keys.iter().all(|key| selected.contains(key));
    for key in keys {
        if all_selected {
            selected.remove(&key);
        } else {
            selected.insert(key);
        }
    }
    true
}

/// 空列表的安静空态文案与是否提供「查看全部」入口。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct EmptyStateCopy {
    pub message: &'static str,
    pub show_view_all: bool,
}

pub(crate) fn empty_state_copy(filter: VideoManagerFilter) -> EmptyStateCopy {
    match filter {
        VideoManagerFilter::All => EmptyStateCopy {
            message: crate::i18n::t("暂无本地离线视频"),
            show_view_all: false,
        },
        VideoManagerFilter::Releasable => EmptyStateCopy {
            message: crate::i18n::t("可释放缓存已清空"),
            show_view_all: true,
        },
        VideoManagerFilter::Protected => EmptyStateCopy {
            message: crate::i18n::t("暂无受保护视频"),
            show_view_all: false,
        },
    }
}

/// 底部 ⓘ 说明浮层文案（悬停/聚焦浮出，不常驻页面）。
pub(crate) fn info_popover_copy() -> &'static str {
    crate::i18n::t("仅删除本地离线视频文件，保留网页剪藏正文与原链接，随时可重新下载")
}

/// 当前筛选下可被全选的键（受保护筛选下恒为空）。
pub(crate) fn selectable_keys(
    entries: &[OfflineVideoEntry],
    filter: VideoManagerFilter,
) -> Vec<VideoKey> {
    filter_entries(entries, filter)
        .into_iter()
        .filter(|entry| entry.protection.is_none())
        .map(|entry| video_key(&entry.item_id, &entry.video_id))
        .collect()
}

/// 已选统计：只统计当前报告中仍存在且可释放的条目。
pub(crate) fn selected_stats(
    entries: &[OfflineVideoEntry],
    selected: &BTreeSet<VideoKey>,
) -> (usize, u64) {
    let mut count = 0usize;
    let mut bytes = 0u64;
    for entry in entries {
        if entry.protection.is_some() {
            continue;
        }
        let key = video_key(&entry.item_id, &entry.video_id);
        if selected.contains(&key) {
            count += 1;
            bytes = bytes.saturating_add(entry.bytes);
        }
    }
    (count, bytes)
}

/// 将键集合解析为锁定的释放目标与按当前报告计算的精确字节数（受保护/已消失目标被过滤）。
pub(crate) fn resolve_release_targets(
    entries: &[OfflineVideoEntry],
    keys: &[VideoKey],
) -> (Vec<VideoReleaseTarget>, u64) {
    let mut targets = Vec::new();
    let mut bytes = 0u64;
    for entry in entries {
        if entry.protection.is_some() {
            continue;
        }
        let key = video_key(&entry.item_id, &entry.video_id);
        if !keys.contains(&key) {
            continue;
        }
        if targets.iter().any(|target: &VideoReleaseTarget| {
            target.item_id == entry.item_id && target.video_id == entry.video_id
        }) {
            continue;
        }
        targets.push(VideoReleaseTarget {
            item_id: entry.item_id.clone(),
            video_id: entry.video_id.clone(),
        });
        bytes = bytes.saturating_add(entry.bytes);
    }
    (targets, bytes)
}

/// 释放成功后的温和结果文案（按真实结果，不误报）。
pub(crate) fn release_success_notice(outcome: &VideoReleaseOutcome) -> String {
    let remaining = outcome.failed.saturating_add(outcome.skipped_ineligible);
    if outcome.released_count > 0 {
        let bytes = crate::video_intake::bytes_label(outcome.released_bytes);
        if remaining == 0 {
            return crate::i18n::tf(
                "已释放 {count} 个视频（省出 {bytes}）· 网页剪藏已保留",
                &[
                    ("count", outcome.released_count.to_string()),
                    ("bytes", bytes),
                ],
            );
        }
        let mut text = crate::i18n::tf(
            "已释放 {count} 个视频（省出 {bytes}），{rest} 个未能释放",
            &[
                ("count", outcome.released_count.to_string()),
                ("bytes", bytes),
                ("rest", remaining.to_string()),
            ],
        );
        if let Some(error) = outcome
            .error
            .as_deref()
            .map(str::trim)
            .filter(|e| !e.is_empty())
        {
            text.push_str("：");
            text.push_str(error);
        }
        return text;
    }
    if outcome.failed > 0 {
        let reason = outcome
            .error
            .as_deref()
            .map(str::trim)
            .filter(|error| !error.is_empty())
            .unwrap_or_else(|| crate::i18n::t("文件可能正被占用或无法删除"));
        return crate::i18n::tf("释放失败：{err}", &[("err", reason.to_string())]);
    }
    if outcome.skipped_ineligible > 0 {
        return crate::i18n::t("视频列表已变化，未释放任何视频").to_string();
    }
    crate::i18n::t("没有可释放的离线视频").to_string()
}

/// 释放失败的清晰可读文案。
pub(crate) fn release_failure_notice(error: &str) -> String {
    crate::i18n::tf("释放失败：{err}", &[("err", error.to_string())])
}

/// 受保护类别的界面文案（列表状态列固定显示「受保护」，来源/元信息可复用类别名）。
pub(crate) fn protection_label(protection: VideoProtection) -> &'static str {
    match protection {
        VideoProtection::LocalOriginal => crate::i18n::t("本地导入唯一原片"),
        VideoProtection::LiveCompanion => crate::i18n::t("实况伴生视频"),
        VideoProtection::SharedReference => crate::i18n::t("共享引用文件"),
        VideoProtection::UnknownOrigin => crate::i18n::t("来源不明视频"),
    }
}

/// 来源站点展示名：受保护行显示保护类别；可释放行显示平台或真实来源站点。
pub(crate) fn source_label(entry: &OfflineVideoEntry) -> String {
    if let Some(protection) = entry.protection {
        return protection_label(protection).to_string();
    }
    if let Some(platform) = fullfold_core::sites::video_platform_display_name(entry.platform.trim())
    {
        return platform.to_string();
    }
    if let Some(site) =
        crate::site_name((!entry.page_url.trim().is_empty()).then_some(entry.page_url.as_str()))
    {
        return site;
    }
    crate::i18n::t("网页").to_string()
}

/// 添加日期短文案：中文 `12 月 17 日`，英文 `Dec 17`；缺失/无效时间返回空串。
pub(crate) fn date_label(ms: i64) -> String {
    use chrono::{Datelike, Local, TimeZone};
    if ms <= 0 {
        return String::new();
    }
    let Some(dt) = Local.timestamp_millis_opt(ms).single() else {
        return String::new();
    };
    if crate::i18n::lang() == crate::i18n::Lang::En {
        format!("{} {}", dt.format("%b"), dt.day())
    } else {
        format!("{} 月 {} 日", dt.month(), dt.day())
    }
}

/// 顶部概览：已选与可释放体积。
pub(crate) fn selected_summary_label(count: usize, bytes: u64) -> String {
    crate::i18n::tf(
        "已选 {count} 个 · 可释放 {bytes}",
        &[
            ("count", count.to_string()),
            ("bytes", crate::video_intake::bytes_label(bytes)),
        ],
    )
}

/// 底部批量主按钮文案。
pub(crate) fn release_selected_label() -> &'static str {
    crate::i18n::t("释放已选")
}

/// 构造右键菜单 / 阅读器内联菜单「删除本地视频」共用的确认态（默认聚焦取消）。
pub(crate) fn direct_video_delete_confirm(
    stamp: String,
    item_id: String,
    video_id: Option<String>,
    bytes: u64,
    single_title: Option<String>,
) -> VideoReleaseConfirm {
    VideoReleaseConfirm {
        stamp,
        request_id: 0,
        targets: vec![VideoReleaseTarget {
            item_id: item_id.clone(),
            video_id: video_id.clone().unwrap_or_default(),
        }],
        bytes,
        single_title,
        confirm_focused: false,
        busy: false,
        error: None,
        direct: Some(DirectVideoReleaseConfirm { item_id, video_id }),
    }
}

/// 直接入口（右键 / 内联菜单）确认后的唯一执行回调：只有确认态带 `direct` 时才调用删除。
/// 返回 `true` 表示已执行删除，`false` 表示该确认并非直接入口（不应删文件）。
pub(crate) fn execute_direct_video_delete(
    confirm: &VideoReleaseConfirm,
    delete: impl FnOnce(String, Option<String>),
) -> bool {
    let Some(direct) = confirm.direct.as_ref() else {
        return false;
    };
    delete(direct.item_id.clone(), direct.video_id.clone());
    true
}

/// 单条/批量释放确认层标题（单条带标题时使用「释放「标题」的本地缓存？」）。
pub(crate) fn release_confirm_title(count: usize, single_title: Option<&str>) -> String {
    if count == 1 {
        if let Some(title) = single_title.map(str::trim).filter(|title| !title.is_empty()) {
            return crate::i18n::tf(
                "释放「{title}」的本地缓存？",
                &[("title", title.to_string())],
            );
        }
        return crate::i18n::t("释放这 1 个视频的本地缓存？").to_string();
    }
    crate::i18n::tf(
        "释放已选 {count} 个视频的本地缓存？",
        &[("count", count.to_string())],
    )
}

/// 单条/批量释放确认层正文：明确可省体积与保留范围。
pub(crate) fn release_confirm_body(bytes: u64) -> String {
    crate::i18n::tf(
        "可省出 {bytes}。仅删除本地离线视频文件，保留封面、网页剪藏正文与原链接，随时可重新下载。",
        &[("bytes", crate::video_intake::bytes_label(bytes))],
    )
}

/// 确认层主按钮文案。
pub(crate) fn release_confirm_ok_label(count: usize) -> String {
    crate::i18n::tf("释放 {count} 个视频", &[("count", count.to_string())])
}

/// 确认层按键裁决（默认聚焦取消，回车不误删）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VideoManagerConfirmKeyAction {
    Ignore,
    Cancel,
    ToggleFocus,
    Confirm,
}

pub(crate) fn video_manager_confirm_key_action(
    key: &str,
    is_held: bool,
    has_modifier: bool,
    confirm: &VideoReleaseConfirm,
) -> VideoManagerConfirmKeyAction {
    if is_held || has_modifier {
        return VideoManagerConfirmKeyAction::Ignore;
    }
    match key {
        "escape" => {
            if confirm.busy {
                VideoManagerConfirmKeyAction::Ignore
            } else {
                VideoManagerConfirmKeyAction::Cancel
            }
        }
        "tab" | "left" | "right" | "shift-tab" => {
            if confirm.busy {
                VideoManagerConfirmKeyAction::Ignore
            } else {
                VideoManagerConfirmKeyAction::ToggleFocus
            }
        }
        "enter" | "return" | "space" => {
            if confirm.busy {
                VideoManagerConfirmKeyAction::Ignore
            } else if confirm.confirm_focused && confirm.can_confirm() {
                VideoManagerConfirmKeyAction::Confirm
            } else {
                VideoManagerConfirmKeyAction::Cancel
            }
        }
        _ => VideoManagerConfirmKeyAction::Ignore,
    }
}

/// 管理弹窗最外层（卡片之外）按下左键时的裁决。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VideoManagerOutsideDownAction {
    /// 在途释放期间不响应（避免丢失回包/焦点错乱）。
    Ignore,
    /// 确认层打开时，点确认层外只取消确认，不关闭管理弹窗。
    CancelConfirm,
    /// 无确认层时，点弹窗外遮罩关闭管理弹窗（保留设置页）。
    CloseManager,
}

pub(crate) fn video_manager_outside_down_action(
    pending: bool,
    confirm_open: bool,
) -> VideoManagerOutsideDownAction {
    if pending {
        VideoManagerOutsideDownAction::Ignore
    } else if confirm_open {
        VideoManagerOutsideDownAction::CancelConfirm
    } else {
        VideoManagerOutsideDownAction::CloseManager
    }
}

/// 管理弹窗顶层（未打开确认层时）按键裁决：Esc 关闭，Tab 留在层内循环，其余吞掉。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VideoManagerKeyAction {
    Ignore,
    CloseManager,
    CycleFocus,
}

pub(crate) fn video_manager_key_action(
    key: &str,
    is_held: bool,
    has_modifier: bool,
) -> VideoManagerKeyAction {
    if is_held || has_modifier {
        return VideoManagerKeyAction::Ignore;
    }
    match key {
        "escape" => VideoManagerKeyAction::CloseManager,
        "tab" | "shift-tab" => VideoManagerKeyAction::CycleFocus,
        _ => VideoManagerKeyAction::Ignore,
    }
}

#[cfg(test)]
#[path = "../../tests/unit/video_manager_state_tests.rs"]
mod tests;
