//! Quiet 双向同步总闸的入口级回归：开关关闭时所有同步入口必须保持静默，
//! 只保留单向「导出到 Quiet」与侧栏「外部仓库」只读图库。

use crate::state::quiet_integration::{
    auto_note_push_enabled, quiet_focus_sync_due, QuietIntegrationState, QUIET_TWO_WAY_SYNC_ENABLED,
};
use crate::ui::content::{quiet_more_plan, QuietMorePlan};
use crate::ui::quiet_modal::quiet_linked_status_visible;
use crate::ui::reader_pane::{quiet_banner_kind, QuietBannerKind};

#[::core::prelude::v1::test]
fn two_way_sync_switch_is_off() {
    // 唯一开关默认必须关闭；入口单测以它为关闭态的唯一真相源。
    assert!(!QUIET_TWO_WAY_SYNC_ENABLED);
}

#[::core::prelude::v1::test]
fn reader_banner_never_renders_when_two_way_sync_is_off() {
    // 失联 / 批注待重试 / Quiet 有新改动：关闭态一律不渲染提示条。
    for (lost, pending, remote_visible) in
        [(true, 0usize, false), (false, 3, false), (false, 0, true), (true, 2, true)]
    {
        assert_eq!(
            quiet_banner_kind(false, lost, pending, remote_visible),
            QuietBannerKind::Hidden,
            "单向导出模式不得出现任何双向同步提示条"
        );
    }
    // 开关打开后原有三种提示保持原样，证明门控只受唯一开关影响、底层能力未被删除。
    assert_eq!(
        quiet_banner_kind(true, true, 0, false),
        QuietBannerKind::Lost
    );
    assert_eq!(
        quiet_banner_kind(true, false, 2, false),
        QuietBannerKind::Pending
    );
    assert_eq!(
        quiet_banner_kind(true, false, 0, true),
        QuietBannerKind::Remote
    );
    assert_eq!(
        quiet_banner_kind(true, false, 0, false),
        QuietBannerKind::Hidden
    );
}

#[::core::prelude::v1::test]
fn reader_more_menu_keeps_only_one_way_export() {
    let export = QuietMorePlan {
        title: "导出到 Quiet",
        subtitle: "富文本文档 · 本地知识库",
        show_versions: false,
    };
    assert_eq!(quiet_more_plan(false, false, false), export);
    // 已关联也不得出现「已在 Quiet 中 / 解除关联 / 版本历史」。
    assert_eq!(quiet_more_plan(false, true, false), export);
    // CLI 缺失时只换成指引副标题，仍然没有版本历史。
    let missing = quiet_more_plan(false, true, true);
    assert_eq!(missing.title, "导出到 Quiet");
    assert!(!missing.show_versions);
    // 开关打开后「已关联」与版本历史才恢复。
    let linked = quiet_more_plan(true, true, false);
    assert_eq!(linked.title, "已在 Quiet 中");
    assert!(linked.show_versions);
}

#[::core::prelude::v1::test]
fn auto_scan_and_note_push_stay_silent_when_two_way_sync_is_off() {
    assert!(!auto_note_push_enabled(), "关闭态不得自动回推批注");
    let mut st = QuietIntegrationState::new();
    assert_eq!(
        st.begin_auto_sync(),
        None,
        "启动 / 换库 / 回焦都不得分配同步代次"
    );
    assert_eq!(st.quiet_sync_gen, 0);
    assert!(st.quiet_sync_runs.is_empty());
    assert_eq!(st.quiet_manual_sync_gen, None);
}

#[::core::prelude::v1::test]
fn focus_check_stays_silent_when_two_way_sync_is_off() {
    // 窗口从后台切回、阅读器里有关联文章：本应触发核对，但开关关闭必须拒绝。
    assert!(!quiet_focus_sync_due(false, true, false, false, true, None));
    // 开关打开且条件齐备时才允许。
    assert!(quiet_focus_sync_due(true, true, false, false, true, None));
    // 原有前置条件与 5 秒节流保持原样。
    assert!(!quiet_focus_sync_due(true, false, false, false, true, None));
    assert!(!quiet_focus_sync_due(true, true, true, false, true, None));
    assert!(!quiet_focus_sync_due(true, true, false, true, true, None));
    assert!(!quiet_focus_sync_due(true, true, false, false, false, None));
    assert!(!quiet_focus_sync_due(
        true,
        true,
        false,
        false,
        true,
        Some(std::time::Duration::from_secs(1)),
    ));
}

#[::core::prelude::v1::test]
fn linked_status_card_is_hidden_when_two_way_sync_is_off() {
    // 导出弹窗关闭态一律走普通单向导出表单，不出现「已关联 / 更新到本文 / 版本历史」。
    assert!(!quiet_linked_status_visible(false, true));
    assert!(quiet_linked_status_visible(true, true));
    assert!(!quiet_linked_status_visible(true, false));
}
