use super::*;
use crate::ui::metrics::menu as m;

fn summary(total: usize, images: usize, articles: usize) -> SelectionSummary {
    SelectionSummary {
        total,
        images,
        articles,
        videos: 0,
    }
}

fn labels(plan: &[Vec<MenuEntry>]) -> Vec<String> {
    plan.iter()
        .flatten()
        .map(|entry| match entry {
            MenuEntry::Open(kind) => open_label(*kind).to_string(),
            MenuEntry::CompareWindow => "在独立对照窗中打开".into(),
            MenuEntry::OpenUrl => "跳回原网页".into(),
            MenuEntry::QuietExport(label)
            | MenuEntry::ObsidianExport(label)
            | MenuEntry::MediaExport(label) => label.clone(),
            MenuEntry::Copy(label) => label.clone(),
            MenuEntry::CopyUrl => "复制原网页链接".into(),
            MenuEntry::Reveal => "在访达中显示".into(),
            MenuEntry::OpenExternal => "用默认应用打开".into(),
            MenuEntry::FolderPicker(label) => label.clone(),
            MenuEntry::Restore => "恢复到图库".into(),
            MenuEntry::Trash(label) => label.clone(),
            MenuEntry::Purge => "彻底删除…".into(),
            MenuEntry::NewSubfolder => "新建子文件夹…".into(),
            MenuEntry::RenameFolder => "重命名…".into(),
            MenuEntry::FolderColor => "文件夹颜色".into(),
            MenuEntry::MoveToRoot => "移至根目录".into(),
            MenuEntry::DeleteFolder => "删除文件夹…".into(),
            MenuEntry::DeleteTag => "删除标签…".into(),
            MenuEntry::EmptyTrash => "清空回收站…".into(),
            MenuEntry::DownloadVideo => "下载视频".into(),
            MenuEntry::OpenSystemPlayer => "用系统播放器打开".into(),
            MenuEntry::TrimVideoFile => "删除本地视频（仅保留封面）".into(),
        })
        .collect()
}

#[::core::prelude::v1::test]
fn folder_list_is_flat_until_five_rows_then_fixed_134() {
    for rows in 0..=m::FOLDER_MAX_ROWS {
        assert_eq!(
            folder_list_scroll_height(rows),
            None,
            "{rows} 行属于短列表，不该挂滚动容器"
        );
    }
    assert_eq!(folder_list_scroll_height(6), Some(134.0));
    assert_eq!(folder_list_scroll_height(50), Some(134.0));
    assert_eq!(
        m::FOLDER_LIST_H,
        5.0 * m::FOLDER_ROW_H + 4.0 * m::FOLDER_ROW_GAP
    );
    assert_eq!(folder_list_natural_height(1), 26.0, "1 个文件夹只占 26px");
    assert_eq!(folder_list_natural_height(5), 134.0);
}

#[::core::prelude::v1::test]
fn mixed_multi_select_menu_is_independent_of_primary_card() {
    let sel = summary(3, 2, 1);
    let primary_article = item_menu_plan(&sel, Some(ItemKind::Article), None, false, false, true);
    let primary_image = item_menu_plan(&sel, Some(ItemKind::Image), None, false, false, true);
    assert_eq!(
        primary_article, primary_image,
        "右键落在文章或图片上，菜单项必须完全一致"
    );
    assert_eq!(
        labels(&primary_article),
        vec![
            "导出 3 项到 Quiet…",
            "导出 3 项到 Obsidian…",
            "导出 2 张原图…",
            "复制 3 个文件路径",
            "将选中项归入文件夹",
            "移入回收站 (3)",
        ]
    );
}

#[::core::prelude::v1::test]
fn media_export_counts_images_only_across_the_whole_selection() {
    let sel = summary(3, 2, 1);
    assert_eq!(
        media_export_label(&sel).as_deref(),
        Some("导出 2 张原图…"),
        "混合选择要报出准确图片张数"
    );
    assert_eq!(
        media_export_label(&summary(2, 1, 1)).as_deref(),
        Some("导出 1 张原图…")
    );
    assert_eq!(
        media_export_label(&summary(2, 0, 2)),
        None,
        "纯文章不显示导出媒体"
    );
}

#[::core::prelude::v1::test]
fn item_menu_follows_frozen_section_order() {
    let plan = item_menu_plan(
        &summary(1, 1, 0),
        Some(ItemKind::Image),
        Some("https://example.com/a"),
        false,
        false,
        true,
    );
    assert_eq!(
        labels(&plan),
        vec![
            "预览大图",
            "在独立对照窗中打开",
            "跳回原网页",
            "导出到 Quiet…",
            "导出到 Obsidian…",
            "导出原图…",
            "复制原图",
            "复制原网页链接",
            "在访达中显示",
            "用默认应用打开",
            "归入文件夹",
            "移入回收站",
        ]
    );
    assert_eq!(plan.len(), 4, "四块：打开/导出、复制/定位、整理、危险");
}

#[::core::prelude::v1::test]
fn video_item_menu_has_download_play_and_link_without_image_export() {
    let sel = SelectionSummary {
        total: 1,
        images: 0,
        articles: 0,
        videos: 1,
    };
    let plan = item_menu_plan(
        &sel,
        Some(ItemKind::Video),
        Some("https://x.com/u/status/1"),
        true,
        false,
        true,
    );
    let text = labels(&plan);
    assert_eq!(
        text,
        vec![
            "打开视频",
            "下载视频",
            "用系统播放器打开",
            "跳回原网页",
            "复制原网页链接",
            "归入文件夹",
            "移入回收站",
        ],
        "视频菜单必须是下载/播放/原网页/链接，绝不出现复制原图或导出原图"
    );
    for banned in [
        "复制原图",
        "导出原图…",
        "导出到 Quiet…",
        "导出到 Obsidian…",
    ] {
        assert!(!text.iter().any(|label| label == banned), "不得出现：{banned}");
    }

    // 未下载的视频不给「用系统播放器打开」（没有文件可放）。
    let not_ready = item_menu_plan(
        &sel,
        Some(ItemKind::Video),
        Some("https://x.com/u/status/1"),
        false,
        false,
        false,
    );
    let text = labels(&not_ready);
    assert!(!text.contains(&"用系统播放器打开".to_string()), "{text:?}");
    assert!(text.contains(&"打开视频".to_string()));
    assert!(text.contains(&"复制原网页链接".to_string()));
}

#[::core::prelude::v1::test]
fn folder_menu_offers_color_picker_before_delete() {
    let root = folder_menu_plan(false);
    assert_eq!(root.len(), 3, "整理 / 颜色 / 删除三块");
    assert_eq!(root[1], vec![MenuEntry::FolderColor]);
    let child = folder_menu_plan(true);
    assert_eq!(child[1], vec![MenuEntry::FolderColor]);
    assert!(labels(&child).contains(&"文件夹颜色".to_string()));
}

#[::core::prelude::v1::test]
fn danger_actions_are_last_in_every_menu() {
    let item = item_menu_plan(
        &summary(1, 1, 0),
        Some(ItemKind::Image),
        None,
        false,
        false,
        false,
    );
    assert_eq!(
        item.last().unwrap(),
        &vec![MenuEntry::Trash("移入回收站".into())]
    );
    let trash_item = item_menu_plan(
        &summary(1, 1, 0),
        Some(ItemKind::Image),
        None,
        false,
        true,
        false,
    );
    assert_eq!(trash_item.last().unwrap(), &vec![MenuEntry::Purge]);
    assert_eq!(
        folder_menu_plan(true).last().unwrap(),
        &vec![MenuEntry::DeleteFolder]
    );
    assert_eq!(tag_menu_plan().last().unwrap(), &vec![MenuEntry::DeleteTag]);
    assert_eq!(
        trash_nav_menu_plan().last().unwrap(),
        &vec![MenuEntry::EmptyTrash]
    );
}

#[::core::prelude::v1::test]
fn empty_organize_block_does_not_draw_an_extra_separator() {
    let plan = item_menu_plan(
        &summary(1, 1, 0),
        Some(ItemKind::Image),
        None,
        false,
        false,
        false,
    );
    let lens: Vec<usize> = plan.iter().map(Vec::len).collect();
    assert_eq!(lens, vec![5, 3, 0, 1], "没有文件夹时整理组为空");
    assert_eq!(
        panel_slots(&lens),
        vec![
            PanelSlot::Block(0),
            PanelSlot::Sep,
            PanelSlot::Block(1),
            PanelSlot::Sep,
            PanelSlot::Block(3),
        ],
        "空整理组只跳过，不额外画线，危险操作前仍只有一条分隔线"
    );
}

#[::core::prelude::v1::test]
fn panel_slots_skip_empty_blocks_and_never_draw_edge_or_duplicate_separators() {
    assert_eq!(
        panel_slots(&[2, 0, 1]),
        vec![PanelSlot::Block(0), PanelSlot::Sep, PanelSlot::Block(2),],
        "空块跳过，只保留一条分隔线"
    );
    assert_eq!(
        panel_slots(&[0, 3]),
        vec![PanelSlot::Block(1)],
        "首块为空不画线"
    );
    assert_eq!(
        panel_slots(&[3, 0]),
        vec![PanelSlot::Block(0)],
        "尾块为空不画线"
    );
    assert_eq!(panel_slots(&[0, 0]), Vec::new());
    let slots = panel_slots(&[1, 1, 1, 1]);
    assert_eq!(slots.first(), Some(&PanelSlot::Block(0)));
    assert_eq!(slots.last(), Some(&PanelSlot::Block(3)));
    assert_eq!(slots.iter().filter(|s| **s == PanelSlot::Sep).count(), 3);
    assert!(
        !slots
            .windows(2)
            .any(|w| w == [PanelSlot::Sep, PanelSlot::Sep])
    );
}

#[::core::prelude::v1::test]
fn scroll_shell_keeps_padding_outside_the_viewport() {
    // 内层滚动视口必须给外壳上下内边距让位，否则底部圆角/阴影仍会被裁平。
    assert_eq!(menu_scroll_viewport(520.0), 508.0);
    assert_eq!(menu_scroll_viewport(14.0), m::ROW_H);
    assert_eq!(menu_scroll_viewport(12.0 + 2.0 * m::ROW_H), 2.0 * m::ROW_H);
}

#[::core::prelude::v1::test]
fn menu_height_counts_padding_gaps_and_separators() {
    let mut panel = menu_panel("test-menu", m::WIDTH);
    panel.block();
    panel.push(div(), m::ROW_H);
    panel.push(div(), m::ROW_H);
    panel.block();
    panel.block();
    panel.push(div(), m::ROW_H);
    // 12 上下内边距 + 3 行 ×30 + 1 条分隔线 ×7 + 4 个子元素之间的 3 条行距 ×2
    assert_eq!(panel.est_height(), 12.0 + 90.0 + 7.0 + 6.0);
}

#[::core::prelude::v1::test]
fn short_lists_report_natural_height() {
    assert_eq!(list_natural_height(0, 26.0, 1.0), 0.0);
    assert_eq!(list_natural_height(1, 26.0, 1.0), 26.0);
    assert_eq!(list_natural_height(5, 26.0, 1.0), 134.0);
    assert_eq!(
        wrapped_height([100.0, 100.0, 100.0], 250.0, 24.0, 5.0, 5.0),
        53.0,
        "第三枚换行：两行 24 + 5 行距"
    );
}
