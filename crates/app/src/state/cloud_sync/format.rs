//! 云同步冲突卡 / 撤销条 / 版本历史弹窗的纯展示逻辑与按键裁决（无 GPUI 依赖）。

use fullfold_core::sync::{ConflictChoice, VersionEntry};

/// 撤销过期 / 失效的统一人话提示。
pub const UNDO_EXPIRED_MESSAGE: &str = "撤销已过期，无法恢复。";

/// 版本历史弹窗内的焦点位置。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudHistoryFocus {
    /// 关闭按钮。
    Close,
    /// 「恢复到此版本」主按钮。
    Restore,
    /// 版本时间线列表。
    List,
}

impl CloudHistoryFocus {
    /// 按 Tab（或 Shift+Tab）在弹窗层内循环；无版本时跳过列表项。
    pub fn cycle(self, has_versions: bool, backwards: bool) -> Self {
        let order: &[CloudHistoryFocus] = if has_versions {
            &[
                CloudHistoryFocus::Close,
                CloudHistoryFocus::Restore,
                CloudHistoryFocus::List,
            ]
        } else {
            &[CloudHistoryFocus::Close, CloudHistoryFocus::Restore]
        };
        let index = order.iter().position(|item| *item == self).unwrap_or(0);
        let next = if backwards {
            (index + order.len() - 1) % order.len()
        } else {
            (index + 1) % order.len()
        };
        order[next]
    }
}

/// 版本历史弹窗的按键裁决结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudHistoryKeyAction {
    /// 吞掉按键但不产生界面动作。
    Consume,
    /// 关闭最顶层弹窗。
    Close,
    /// 在弹窗内切换焦点。
    CycleFocus {
        /// 是否反向（Shift+Tab）。
        backwards: bool,
    },
    /// 恢复选中版本。
    Restore,
    /// 选中上一条（更早）版本。
    SelectPrev,
    /// 选中下一条（更新）版本。
    SelectNext,
}

/// 版本历史弹窗按键裁决：模态锁背景，Esc 只关本层，Tab 留在层内。
pub fn cloud_history_key_action(
    key: &str,
    shift: bool,
    has_modifier: bool,
    is_held: bool,
    _focus: CloudHistoryFocus,
    restore_enabled: bool,
) -> CloudHistoryKeyAction {
    if is_held || has_modifier {
        return CloudHistoryKeyAction::Consume;
    }
    match key {
        "escape" => CloudHistoryKeyAction::Close,
        "tab" => CloudHistoryKeyAction::CycleFocus { backwards: shift },
        "up" => CloudHistoryKeyAction::SelectPrev,
        "down" => CloudHistoryKeyAction::SelectNext,
        "enter" | "return" | "space" => match _focus {
            CloudHistoryFocus::Close => CloudHistoryKeyAction::Close,
            CloudHistoryFocus::Restore if restore_enabled => CloudHistoryKeyAction::Restore,
            _ => CloudHistoryKeyAction::Consume,
        },
        _ => CloudHistoryKeyAction::Consume,
    }
}

/// 按上下方向在历史列表中移动选中项（列表按时间倒序）。
pub fn history_step_selection(
    history: &[VersionEntry],
    selected: Option<&str>,
    previous: bool,
) -> Option<String> {
    if history.is_empty() {
        return None;
    }
    let current = selected
        .and_then(|commit| history.iter().position(|entry| entry.commit == commit));
    let target = match (current, previous) {
        (Some(index), true) => index.checked_sub(1),
        (Some(index), false) => (index + 1 < history.len()).then_some(index + 1),
        (None, _) => Some(0),
    }?;
    Some(history[target].commit.clone())
}

/// 历史列表默认选中：首次打开选最近一条旧版本（原型 `idx = 1`），
/// 恢复后刷新则选中新的当前版本；若原选中项仍在列表中则保持不动。
pub fn history_default_selection(
    history: &[VersionEntry],
    previous: Option<&str>,
    select_current: bool,
) -> Option<String> {
    if history.is_empty() {
        return None;
    }
    if select_current {
        return history
            .iter()
            .find(|entry| entry.current)
            .or_else(|| history.first())
            .map(|entry| entry.commit.clone());
    }
    if let Some(previous) = previous {
        if history.iter().any(|entry| entry.commit == previous) {
            return Some(previous.to_string());
        }
    }
    history
        .iter()
        .find(|entry| !entry.current)
        .or_else(|| history.first())
        .map(|entry| entry.commit.clone())
}

/// 「恢复到此版本」是否可点：必须有仍存在的非当前选中版本，且列表已就绪、不在恢复中。
pub fn history_restore_enabled(
    history: &[VersionEntry],
    selected: Option<&str>,
    loading: bool,
    restoring: bool,
) -> bool {
    if loading || restoring || history.len() < 2 {
        return false;
    }
    let Some(selected) = selected else {
        return false;
    };
    history
        .iter()
        .any(|entry| entry.commit == selected && !entry.current)
}

/// 冲突解决后的撤销条文案（与原型三选一一致）。
pub fn conflict_receipt_message(choice: ConflictChoice) -> &'static str {
    match choice {
        ConflictChoice::KeepLocal => "已保留本机内容，对方的修改已存入历史",
        ConflictChoice::UseTheirs => "已采用对方的修改，本机版本已存入历史",
        ConflictChoice::KeepBoth => "已保留本机内容，对方的版本已另存副本",
    }
}

/// 撤销条剩余秒数（向上取整）；到期返回 `None`，界面隐藏且不得伪造可撤销。
pub fn undo_remaining_secs(expires_ms: i64, now_ms: i64) -> Option<u64> {
    if now_ms >= expires_ms {
        return None;
    }
    let remaining = expires_ms.saturating_sub(now_ms).max(1) as u64;
    Some(remaining.div_ceil(1000).max(1))
}

/// 本地时间人话：`今天 HH:MM` / `昨天 HH:MM` / `MM-DD HH:MM`。
pub fn format_cloud_day_time(at_ms: i64, now_ms: i64) -> String {    use chrono::{Datelike, Local, TimeZone};
    let Some(at) = Local.timestamp_millis_opt(at_ms).single() else {
        return String::new();
    };
    let Some(now) = Local.timestamp_millis_opt(now_ms).single() else {
        return at.format("%m-%d %H:%M").to_string();
    };
    let today = now.date_naive();
    let day = at.date_naive();
    let clock = at.format("%H:%M").to_string();
    if day == today {
        return format!("今天 {clock}");
    }
    if let Some(yesterday) = today.pred_opt() {
        if day == yesterday {
            return format!("昨天 {clock}");
        }
    }
    if day.year() == today.year() {
        at.format("%m-%d %H:%M").to_string()
    } else {
        at.format("%Y-%m-%d %H:%M").to_string()
    }
}

/// 本地时刻 `HH:MM`（冲突卡对端来源行用）。
pub fn format_clock_hhmm(at_ms: i64) -> String {
    use chrono::{Local, TimeZone};
    Local
        .timestamp_millis_opt(at_ms)
        .single()
        .map(|at| at.format("%H:%M").to_string())
        .unwrap_or_default()
}
