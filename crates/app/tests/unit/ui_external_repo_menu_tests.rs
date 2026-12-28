//! 外部仓库 `+` 一级菜单的顺序、分组、高度与小窗布局回归（挂载于 ui/content/popup）。

use super::{
    external_popup_position, external_repo_add_entries, external_repo_menu_est_height,
    popup_max_height, EXTERNAL_REPO_GROUP_DIRECTORY, EXTERNAL_REPO_GROUP_MAIN,
    EXTERNAL_REPO_PANEL_W,
};
use fullfold_core::config::settings::ExternalRepoKind;
use fullfold_core::external_presets::FolderPreset;

#[::core::prelude::v1::test]
fn external_repo_add_entries_are_compact_icon_name_only() {
    let entries = external_repo_add_entries(true);
    let keys: Vec<&str> = entries.iter().map(|entry| entry.key).collect();
    assert_eq!(
        keys,
        [
            "ext:add:quiet",
            "ext:add:obsidian",
            "ext:add:logseq",
            "ext:add:siyuan",
            "ext:add:apple",
            "ext:add:eagle",
            "ext:add:folder",
        ]
    );
    let groups: Vec<u8> = entries.iter().map(|entry| entry.group).collect();
    assert_eq!(
        groups,
        [
            EXTERNAL_REPO_GROUP_MAIN,
            EXTERNAL_REPO_GROUP_MAIN,
            EXTERNAL_REPO_GROUP_MAIN,
            EXTERNAL_REPO_GROUP_MAIN,
            EXTERNAL_REPO_GROUP_MAIN,
            EXTERNAL_REPO_GROUP_MAIN,
            EXTERNAL_REPO_GROUP_DIRECTORY,
        ]
    );
    for entry in &entries {
        assert!(!entry.title.is_empty());
        assert!(
            !entry.title.contains("只读") && !entry.title.contains("自动") && !entry.title.contains("选择"),
            "选项只留名称，不带旧解释副标题：{}",
            entry.title
        );
    }
    let preset_entries = [
        ("ext:add:logseq", ExternalRepoKind::Logseq, FolderPreset::Logseq),
        ("ext:add:siyuan", ExternalRepoKind::SiYuan, FolderPreset::SiYuan),
        ("ext:add:folder", ExternalRepoKind::Folder, FolderPreset::Any),
    ];
    for (key, kind, preset) in preset_entries {
        let entry = entries.iter().find(|entry| entry.key == key).expect(key);
        assert_eq!(entry.kind, kind);
        assert_eq!(FolderPreset::from_repo_kind(entry.kind), Some(preset));
    }

    assert!(
        entries.iter().all(|entry| entry.kind != ExternalRepoKind::Screenshots
            && entry.kind != ExternalRepoKind::Telegram),
        "截图目录与 Telegram 已另存不再提供新增入口"
    );

    let no_apple = external_repo_add_entries(false);
    assert_eq!(no_apple.len(), 6);
    assert!(no_apple.iter().all(|entry| entry.kind != ExternalRepoKind::ApplePhotos));
    let no_apple_keys: Vec<&str> = no_apple.iter().map(|entry| entry.key).collect();
    assert_eq!(
        no_apple_keys,
        [
            "ext:add:quiet",
            "ext:add:obsidian",
            "ext:add:logseq",
            "ext:add:siyuan",
            "ext:add:eagle",
            "ext:add:folder",
        ]
    );
}

#[::core::prelude::v1::test]
fn external_repo_popup_expands_right_down_from_plus_button() {
    // 图像页「外部仓库 +」：从按钮右下角往右下方展开，不再向左压住侧栏列表。
    let est_h = external_repo_menu_est_height(true);
    let (x, y) = external_popup_position(200.0, 120.0, est_h, 1200.0, 800.0, EXTERNAL_REPO_PANEL_W);
    assert!(x >= 200.0, "弹出块左缘必须 >= 触发点 x（向右展开），实际 {x}");
    assert_eq!(x, 204.0);
    assert!(y > 120.0, "弹出块顶部必须位于触发点下方（向下展开），实际 {y}");
    assert_eq!(y, 126.0);
    // 常规窗口右侧余量充足时不被夹紧。
    assert!(x + EXTERNAL_REPO_PANEL_W <= 1200.0);
    assert_eq!(EXTERNAL_REPO_PANEL_W, 204.0);
    assert_eq!(est_h, 259.0, "7 项 + 标题 + 面板内边距 + 一条分隔线");
    assert_eq!(external_repo_menu_est_height(false), 229.0);
}

#[::core::prelude::v1::test]
fn external_repo_popup_clamps_inside_narrow_or_short_window() {
    let est_h = external_repo_menu_est_height(true);
    // 窄窗：右侧不足时回夹到窗口内，不越右界。
    let (vw, panel_w) = (520.0, EXTERNAL_REPO_PANEL_W);
    let (x, _) = external_popup_position(480.0, 100.0, est_h, vw, 800.0, panel_w);
    assert_eq!(x, vw - panel_w - 10.0);
    assert!(x + panel_w <= vw - 10.0 + 0.01);
    assert!(x >= 10.0);
    // 矮窗：底部不足时上收夹紧，并按最终位置限高滚动，整块仍落在窗口内。
    for (vw, vh, ay) in [(520.0, 300.0, 280.0), (620.0, 400.0, 280.0), (1040.0, 660.0, 100.0)] {
        let (x, y) = external_popup_position(480.0, ay, est_h, vw, vh, panel_w);
        let max_h = popup_max_height(vh, y);
        assert!(x >= 10.0 && x + panel_w <= vw - 10.0 + 0.01, "横向越界：vw={vw} x={x}");
        assert!(y >= 10.0, "顶部越界：vh={vh} y={y}");
        assert!(
            y + max_h <= vh - 10.0 + 0.01,
            "纵向越界：vh={vh} y={y} max_h={max_h}"
        );
        if est_h > max_h {
            assert!(max_h >= 80.0, "滚动区必须有可点击高度");
        }
    }
    // 极窄/极矮窗口：安全下限仍为 10，绝不出现非法夹紧。
    let (x, y) = external_popup_position(0.0, 0.0, 999.0, 100.0, 100.0, EXTERNAL_REPO_PANEL_W);
    assert_eq!((x, y), (10.0, 10.0));
}
