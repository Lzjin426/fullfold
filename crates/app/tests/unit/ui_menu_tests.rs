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
            MenuEntry::OpenDetail => "打开详情".into(),
            MenuEntry::CompareWindow => "独立对照窗".into(),
            MenuEntry::PopoutReader => "在独立窗口中打开".into(),
            MenuEntry::EditTags => "编辑标签".into(),
            MenuEntry::More => "更多".into(),
            MenuEntry::RenameItem => "重命名".into(),
            MenuEntry::Archive(label) => label.clone(),
            MenuEntry::OpenUrl => "跳回原网页".into(),
            MenuEntry::QuietExport(label)
            | MenuEntry::ObsidianExport(label)
            | MenuEntry::MediaExport(label) => label.clone(),
            MenuEntry::Copy(label) => label.clone(),
            MenuEntry::CopyAi => "复制给 Agent".into(),
            MenuEntry::CopyFilePath => "复制文件路径".into(),
            MenuEntry::CopyUrl => "复制原网页链接".into(),
            MenuEntry::Reveal => "在访达中显示".into(),
            MenuEntry::OpenExternal => "用默认应用打开".into(),
            MenuEntry::FolderPicker(label) => label.clone(),
            MenuEntry::Restore => "恢复到图库".into(),
            MenuEntry::RestoreAll => "全部恢复".into(),
            MenuEntry::Trash(label) => label.clone(),
            MenuEntry::Purge => "彻底删除…".into(),
            MenuEntry::NewSubfolder => "新建文件夹".into(),
            MenuEntry::RenameFolder => "重命名".into(),
            MenuEntry::FolderColor => "文件夹颜色".into(),
            MenuEntry::ChangeIcon => "更改图标…".into(),
            MenuEntry::MoveToRoot => "移至根目录".into(),
            MenuEntry::DeleteFolder => "删除文件夹".into(),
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
    let primary_article = item_menu_plan(&sel, Some(ItemKind::Article), None, false, false, true, false);
    let primary_image = item_menu_plan(&sel, Some(ItemKind::Image), None, false, false, true, false);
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
            "复制给 Agent",
            "复制 3 个文件路径",
            "移至文件夹…",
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
fn single_image_menu_follows_v9_hierarchy_and_keeps_legacy_actions() {
    let plan = item_menu_plan(
        &summary(1, 1, 0),
        Some(ItemKind::Image),
        Some("https://example.com/a"),
        false,
        false,
        true,
        false,
    );
    assert_eq!(
        labels(&plan),
        vec![
            "快速查看",
            "打开详情",
            "独立对照窗",
            "复制给 Agent",
            "复制图片",
            "复制文件路径",
            "导出…",
            "编辑标签",
            "重命名",
            "移到文件夹…",
            "归档",
            "更多",
            "移入回收站",
        ]
    );
    assert_eq!(
        plan.iter().map(Vec::len).collect::<Vec<_>>(),
        vec![3, 3, 6, 1],
        "四块：V9 打开 / 一级复制动作 / V9 整理（含更多入口） / 危险"
    );
    assert_eq!(
        plan[3],
        vec![MenuEntry::Trash("移入回收站".into())],
        "危险项永远最底部"
    );
    let more = item_more_menu_plan(&summary(1, 1, 0), Some("https://example.com/a"));
    assert_eq!(
        labels(&more),
        vec![
            "导出到 Quiet…",
            "导出到 Obsidian…",
            "跳回原网页",
            "复制图片",
            "复制原网页链接",
            "在访达中显示",
            "用默认应用打开",
        ],
        "旧辅助操作全部收进「更多」子菜单，不静默删除"
    );
    assert_eq!(more.iter().map(Vec::len).collect::<Vec<_>>(), vec![2, 5]);

    let archived = item_menu_plan(
        &summary(1, 1, 0),
        Some(ItemKind::Image),
        None,
        false,
        false,
        true,
        true,
    );
    assert!(labels(&archived).contains(&"取消归档".to_string()));
    assert!(!labels(&archived).contains(&"归档".to_string()));
    assert_eq!(open_label(ItemKind::Image), "快速查看");
}

#[::core::prelude::v1::test]
fn multi_image_menu_uses_v9_batch_layout_and_has_edit_tags() {
    let plan = item_menu_plan(
        &summary(3, 3, 0),
        Some(ItemKind::Image),
        None,
        false,
        false,
        true,
        false,
    );
    assert_eq!(
        labels(&plan),
        vec![
            "复制给 Agent",
            "复制 3 张",
            "复制文件路径",
            "导出…",
            "编辑标签",
            "移至文件夹…",
            "移入回收站",
        ]
    );
    assert_eq!(plan.iter().map(Vec::len).collect::<Vec<_>>(), vec![4, 2, 1]);
    let more = item_more_menu_plan(&summary(3, 3, 0), None);
    assert_eq!(labels(&more).len(), 5, "批量旧路径操作全部保留在更多子菜单");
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
        false,
    );
    let text = labels(&plan);
    assert_eq!(
        text,
        vec![
            "打开视频",
            "下载视频",
            "在独立窗口中打开",
            "用系统播放器打开",
            "跳回原网页",
            "复制给 Agent",
            "复制原网页链接",
            "移到文件夹…",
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
        false,
    );
    let text = labels(&not_ready);
    assert!(!text.contains(&"用系统播放器打开".to_string()), "{text:?}");
    assert!(text.contains(&"打开视频".to_string()));
    assert!(text.contains(&"复制原网页链接".to_string()));
}

#[::core::prelude::v1::test]
fn folder_menu_follows_v9_palette_first_then_actions_then_delete() {
    let root = folder_menu_plan(false);
    assert_eq!(
        root,
        vec![
            vec![MenuEntry::CopyAi],
            vec![MenuEntry::FolderColor],
            vec![MenuEntry::ChangeIcon, MenuEntry::RenameFolder, MenuEntry::NewSubfolder],
            vec![MenuEntry::DeleteFolder],
        ],
        "复制给 Agent 一级置顶，色板次之，更改图标在重命名前，删除单独一组"
    );
    let child = folder_menu_plan(true);
    assert_eq!(
        child[2],
        vec![
            MenuEntry::ChangeIcon,
            MenuEntry::RenameFolder,
            MenuEntry::NewSubfolder,
            MenuEntry::MoveToRoot,
        ],
        "子文件夹主层保持 复制给 Agent → 8 色板 → 更改图标/重命名/新建 → 移至根目录 → 删除"
    );
    assert_eq!(
        labels(&child),
        vec!["复制给 Agent", "文件夹颜色", "更改图标…", "重命名", "新建文件夹", "移至根目录", "删除文件夹"]
    );
    assert_eq!(
        labels(&folder_more_menu_plan()),
        vec!["移至根目录"],
        "子文件夹旧「移至根目录」仍可从更多子菜单到达"
    );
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
        &summary(1, 0, 1),
        Some(ItemKind::Article),
        None,
        false,
        false,
        false,
        false,
    );
    let lens: Vec<usize> = plan.iter().map(Vec::len).collect();
    assert_eq!(lens, vec![4, 4, 0, 1], "没有文件夹时整理组为空");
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
    assert_eq!(menu_scroll_viewport(520.0), 510.0);
    assert_eq!(menu_scroll_viewport(14.0), m::ROW_H);
    assert_eq!(
        menu_scroll_viewport(m::PANEL_PAD * 2.0 + 2.0 * m::ROW_H),
        2.0 * m::ROW_H
    );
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
    // V9 尺度：10 上下内边距 + 3 行 ×30 + 1 条分隔线 ×9 + 行距 0
    assert_eq!(panel.est_height(), 10.0 + 90.0 + 9.0);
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

#[::core::prelude::v1::test]
fn quiet_import_folder_choices_are_structured_and_three_entries_share_renderer() {
    use crate::ui::overlay::quiet_import_folder_choices;
    let folders = vec![
        crate::api::Folder {
            id: "root".into(),
            name: "根目录".into(),
            parent: None,
            color: None,
            icon: None,
            item_count: 0,
        },
        crate::api::Folder {
            id: "child".into(),
            name: "子文件夹".into(),
            parent: Some("root".into()),
            color: None,
            icon: None,
            item_count: 0,
        },
        crate::api::Folder {
            id: "grand".into(),
            name: "孙文件夹".into(),
            parent: Some("child".into()),
            color: None,
            icon: None,
            item_count: 0,
        },
    ];
    let choices = quiet_import_folder_choices(&folders);
    assert_eq!(
        choices
            .iter()
            .map(|c| (c.id.as_str(), c.name.as_str(), c.depth))
            .collect::<Vec<_>>(),
        vec![
            ("root", "根目录", 0),
            ("child", "子文件夹", 1),
            ("grand", "孙文件夹", 2),
        ],
        "结构化条目：子级名称与原名完全相等、depth 按层级递增"
    );
    // 三个入口（QuietImage / AppleImage / QuietBatch）共用同一树形渲染 helper。
    let menu_src = include_str!("../../src/ui/overlay/menu.rs");
    assert_eq!(
        menu_src.matches("self.push_quiet_import_folders(").count(),
        3,
        "三个 Quiet 导入入口必须共用同一渲染 helper"
    );
    for prefix in ["\"ctx:qg-folder\"", "\"ctx:apple-folder\"", "\"ctx:qg-batch-folder\""] {
        assert!(menu_src.contains(prefix), "缺少入口：{prefix}");
    }
    assert!(!menu_src.contains("　"), "菜单文案不得再拼全角空格缩进");
    let tree_src = include_str!("../../src/ui/menu.rs");
    assert!(tree_src.contains("pub(crate) fn menu_item_tree"));
    assert!(tree_src.contains("m::TREE_INDENT"));
    assert!(tree_src.contains("m::TREE_GUIDE_W"));
}

#[::core::prelude::v1::test]
fn folder_and_tag_menus_place_change_icon_after_palette_before_rename() {
    let folder = folder_menu_plan(true);
    let folder_labels = labels(&folder);
    let color_ix = folder_labels.iter().position(|l| l == "文件夹颜色").unwrap();
    let icon_ix = folder_labels.iter().position(|l| l == "更改图标…").unwrap();
    let rename_ix = folder_labels.iter().position(|l| l == "重命名").unwrap();
    assert!(color_ix < icon_ix && icon_ix < rename_ix, "{folder_labels:?}");

    let tag = tag_menu_plan();
    assert_eq!(
        tag,
        vec![
            vec![MenuEntry::CopyAi],
            vec![MenuEntry::ChangeIcon],
            vec![MenuEntry::DeleteTag],
        ]
    );
    assert_eq!(
        labels(&tag),
        vec!["复制给 Agent", "更改图标…", "删除标签…"]
    );

    // 右键入口：关闭菜单并打开原图标浮层，Folder / Tag 映射正确。
    let folder_src = include_str!("../../src/ui/overlay/menu_folder.rs");
    assert!(folder_src.contains("MenuEntry::ChangeIcon"));
    assert!(folder_src.contains("IconName::Palette"));
    assert!(folder_src.contains("crate::i18n::t(\"更改图标…\")"));
    assert!(folder_src.contains("this.close_context_menu();"));
    assert!(folder_src.contains("IconPickerTarget::Folder("));
    assert!(folder_src.contains("this.open_icon_picker("));
    let menu_src = include_str!("../../src/ui/overlay/menu.rs");
    assert!(menu_src.contains("MenuEntry::ChangeIcon"));
    assert!(menu_src.contains("IconName::Palette"));
    assert!(menu_src.contains("IconPickerTarget::Tag("));
    // 只读外部库菜单不受影响：QuietRepo 分支不提供图标修改入口。
    let quiet_repo = menu_src
        .split_once("ContextMenuKind::QuietRepo")
        .map(|(_, rest)| rest)
        .unwrap_or("");
    assert!(!quiet_repo.contains("open_icon_picker"));
    assert!(!quiet_repo.contains("ChangeIcon"));
}

#[::core::prelude::v1::test]
fn copy_agent_menu_rename_and_decorative_menu_lines_removed() {
    for (name, src) in [
        ("overlay/menu.rs", include_str!("../../src/ui/overlay/menu.rs")),
        ("overlay/menu_items.rs", include_str!("../../src/ui/overlay/menu_items.rs")),
        ("overlay/menu_folder.rs", include_str!("../../src/ui/overlay/menu_folder.rs")),
        ("overlay/menu_more.rs", include_str!("../../src/ui/overlay/menu_more.rs")),
        ("content/reader_more.rs", include_str!("../../src/ui/content/reader_more.rs")),
    ] {
        assert!(!src.contains(concat!("复制给 ", "AI")), "{name} 仍残留旧文案");
        assert!(src.contains("复制给 Agent"), "{name} 缺少新文案");
    }
    let menu_src = include_str!("../../src/ui/overlay/menu.rs");
    for banned in [
        "iCloud 照片视频 · {name}",
        "iCloud 照片 · {name}",
        "只复制到 Fullfold 图库，不会改动系统相册",
        "已选 {} 张",
    ] {
        assert!(!menu_src.contains(banned), "装饰性弱化小字应删除：{banned}");
    }
    for kept in ["导入到图库", "收件箱（默认）", "批量导入到图库", "复制给 Agent"] {
        assert!(menu_src.contains(kept), "正常菜单项必须保留：{kept}");
    }
    assert!(!crate::i18n::has_key("只复制到 Fullfold 图库，不会改动系统相册"));
    assert!(!crate::i18n::has_key("iCloud 照片 · {name}"));
}

#[::core::prelude::v1::test]
fn copy_ai_menu_width_fits_windows_long_shortcut_and_clamps_narrow_viewport() {
    let label = crate::i18n::t("复制给 Agent");
    let shortcut = "Ctrl+Shift+C";
    let content = menu_item_content_width(label, Some(shortcut));
    let width = copy_ai_menu_width(shortcut, 1280.0);
    assert!(
        width > m::WIDTH,
        "Windows 长快捷键必须放宽菜单，不能停在 204: {width} vs {content}"
    );
    assert!(
        width >= content + m::PANEL_PAD * 2.0 + m::FIT_PAD - 0.01,
        "菜单宽度必须完整容纳文案 + 快捷键 + 内边距: {width} vs {content}"
    );
    assert!(
        width - m::PANEL_PAD * 2.0 >= content,
        "面板内行宽必须容纳整行内容，不得省略成「复制给 A...」"
    );
    // Mac 短快捷键仍保持 V9 最小宽度 204，不破坏 Quiet 导入树形缩进原型。
    for short in ["⌘⇧C", "⇧⌘C"] {
        assert_eq!(
            copy_ai_menu_width(short, 1280.0),
            m::WIDTH,
            "短快捷键 {short} 不应撑宽最小宽度"
        );
    }
    // 窄视口按安全宽夹紧，绝不溢出两侧。
    for viewport_w in [360.0, 300.0, 200.0, 120.0] {
        let clamped = copy_ai_menu_width(shortcut, viewport_w);
        let safe_w = (viewport_w - crate::overlay_pos::SAFE_MARGIN * 2.0).max(1.0);
        assert!(
            clamped <= safe_w + 0.01,
            "窄视口 {viewport_w}: {clamped} > {safe_w}"
        );
        assert!(clamped <= m::MAX_WIDTH);
    }
}

#[::core::prelude::v1::test]
fn only_copy_ai_context_menus_use_fitted_width() {
    use crate::ContextMenuKind;
    assert!(context_menu_has_copy_ai(&ContextMenuKind::Item("a".into())));
    assert!(context_menu_has_copy_ai(&ContextMenuKind::DetailMore));
    assert!(context_menu_has_copy_ai(&ContextMenuKind::Folder {
        id: "f".into(),
        name: "文件夹".into(),
    }));
    assert!(context_menu_has_copy_ai(&ContextMenuKind::Tag("t".into())));
    assert!(context_menu_has_copy_ai(&ContextMenuKind::QuietImage {
        abs: std::path::PathBuf::from("demo-assets/a.webp"),
        name: "a".into(),
    }));
    assert!(context_menu_has_copy_ai(&ContextMenuKind::AppleImage {
        local_id: "l".into(),
        name: "a".into(),
        is_video: false,
    }));
    assert!(context_menu_has_copy_ai(&ContextMenuKind::QuietBatch { keys: vec![] }));
    // 实际 builder 不含 CopyAi 的菜单不应用 fit 宽度。
    assert!(!context_menu_has_copy_ai(&ContextMenuKind::ItemMore("a".into())));
    assert!(!context_menu_has_copy_ai(&ContextMenuKind::FolderMore {
        id: "f".into(),
        name: "文件夹".into(),
    }));
    assert!(!context_menu_has_copy_ai(&ContextMenuKind::TrashNav));
    let menu_src = include_str!("../../src/ui/overlay/menu.rs");
    assert!(
        menu_src.contains("copy_ai_menu_width(") && menu_src.contains("context_menu_has_copy_ai("),
        "右键菜单渲染必须按 CopyAi 真实内容 fit 宽度"
    );
}

#[::core::prelude::v1::test]
fn long_legacy_label_widens_copy_ai_menu_via_same_fit_rule() {
    let label = crate::i18n::t("删除本地视频（仅保留封面）");
    let content = menu_item_content_width(label, None);
    let mut panel = menu_panel("ctx-test", m::WIDTH);
    panel.note_content_width(content);
    panel.fit_content_width(1280.0);
    assert!(
        panel.width() > m::WIDTH,
        "长文案应自然放宽菜单，不改文案: {label}"
    );
    assert!(
        panel.width() >= content + m::PANEL_PAD * 2.0 + m::FIT_PAD - 0.01,
        "放宽后的面板宽度必须容纳完整长文案"
    );
    let mut narrow = menu_panel("ctx-narrow", m::WIDTH);
    narrow.note_content_width(1000.0);
    narrow.fit_content_width(220.0);
    let safe_w = 220.0 - crate::overlay_pos::SAFE_MARGIN * 2.0;
    assert!(
        narrow.width() <= safe_w + 0.01,
        "窄视口必须夹紧到安全宽: {} > {safe_w}",
        narrow.width()
    );
}
