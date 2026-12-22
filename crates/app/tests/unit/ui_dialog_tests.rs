use super::{dialog_meta, dialog_validate, dialog_validate_for_state, normalize_new_tag_input, primary_style, validate_new_tag};
use crate::api::{Folder, TagCount};
use crate::palette::Palette;
use crate::{AppSpace, DialogKind};

fn folder(id: &str, name: &str, parent: Option<&str>) -> Folder {
    Folder {
        id: id.to_string(),
        name: name.to_string(),
        parent: parent.map(str::to_string),
        color: None,
        icon: None,
        item_count: 0,
    }
}

fn tag(name: &str) -> TagCount {
    TagCount {
        name: name.to_string(),
        count: 1,
        icon: None,
        color: None,
    }
}

#[::core::prelude::v1::test]
fn eight_scenarios_have_exact_metadata() {
    let cases = [
        (
            DialogKind::NewFolder {
                parent: None,
                parent_name: None,
            },
            AppSpace::Gallery,
            "新建文件夹",
            "将创建在图库根目录",
            "创建",
            false,
        ),
        (
            DialogKind::NewFolder {
                parent: Some("p".into()),
                parent_name: Some("机械设计".into()),
            },
            AppSpace::Gallery,
            "新建子文件夹",
            "位于「机械设计」下",
            "创建",
            false,
        ),
        (
            DialogKind::RenameFolder {
                id: "f1".into(),
                old_name: "旧名字".into(),
            },
            AppSpace::Gallery,
            "重命名文件夹",
            "原名称：旧名字",
            "保存",
            false,
        ),
        (
            DialogKind::ConfirmDeleteFolder {
                id: "f1".into(),
                name: "机械设计".into(),
            },
            AppSpace::Gallery,
            "删除文件夹「机械设计」？",
            "仅移除文件夹结构，不删除素材",
            "确认删除",
            true,
        ),
        (
            DialogKind::ConfirmDeleteTag {
                name: "待读".into(),
            },
            AppSpace::Clips,
            "删除标签「#待读」？",
            "仅移除标签标记，不删除素材",
            "确认删除",
            true,
        ),
        (
            DialogKind::ConfirmEmptyTrash {
                library_name: "示例图库".into(),
                stamp: String::new(), request_id: 1, snapshot: None,
            },
            AppSpace::Gallery,
            "清空回收站？",
            "",
            "清空回收站",
            true,
        ),
        (
            DialogKind::ConfirmPurge {
                ids: vec!["a".into(), "b".into(), "c".into()],
                summary: crate::PurgeSummary {
                    articles: 0,
                    videos: 0,
                    images: 3,
                },
            },
            AppSpace::Gallery,
            "永久删除选中的 3 项？",
            "此操作不可撤销",
            "永久删除",
            true,
        ),
        (
            DialogKind::ConfirmTrash {
                ids: vec!["a".into(), "b".into(), "c".into(), "d".into(), "e".into()],
                noted_highlights: true,
            },
            AppSpace::Clips,
            "把选中的 5 项移入回收站？",
            "之后随时可以从回收站恢复",
            "移入回收站",
            true,
        ),
    ];
    for (kind, space, title, subtitle, confirm, danger) in cases {
        let meta = dialog_meta(&kind, space);
        assert_eq!(meta.title, title);
        assert_eq!(meta.subtitle, subtitle);
        assert_eq!(meta.confirm_label, confirm);
        assert_eq!(meta.danger, danger);
    }
    let root = dialog_meta(
        &DialogKind::NewFolder {
            parent: None,
            parent_name: None,
        },
        AppSpace::Clips,
    );
    assert_eq!(root.subtitle, "将创建在剪藏根目录");
    let blank_parent = dialog_meta(
        &DialogKind::NewFolder {
            parent: Some("p".into()),
            parent_name: Some("   ".into()),
        },
        AppSpace::Gallery,
    );
    assert_eq!(blank_parent.subtitle, "位于「当前文件夹」下");
}

#[::core::prelude::v1::test]
fn purge_copy_names_actual_item_types() {
    // 销毁类弹窗按真实条目类型说明，不再一律写「原图文件」。
    let mixed = crate::PurgeSummary {
        articles: 2,
        videos: 1,
        images: 3,
    };
    let copy = mixed.permanent_delete_copy();
    assert!(copy.contains("文章 2 篇"), "{copy}");
    assert!(copy.contains("视频 1 个"), "{copy}");
    assert!(copy.contains("图片 3 张"), "{copy}");
    assert!(copy.contains("永久删除"), "{copy}");
    assert!(!copy.contains("原图"), "{copy}");
    let only_video = crate::PurgeSummary {
        videos: 2,
        ..Default::default()
    };
    assert!(only_video.permanent_delete_copy().contains("视频 2 个"));
    let unknown = crate::PurgeSummary::default();
    assert!(unknown
        .permanent_delete_copy()
        .contains("文章、视频与图片"));
    assert_eq!(mixed.total(), 6);
}

#[::core::prelude::v1::test]
fn folder_validation_matrix() {
    let folders = vec![
        folder("root", "灵感", None),
        folder("child", "机械", Some("root")),
        folder("sibling", "机械 2", Some("root")),
        folder("other", "灵感", Some("child")),
    ];
    let tags = vec![tag("待读")];
    let root = DialogKind::NewFolder {
        parent: None,
        parent_name: None,
    };
    assert!(!dialog_validate(&root, "   ", &folders, &tags, AppSpace::Gallery).can_confirm);
    assert_eq!(
        dialog_validate(&root, "a/b", &folders, &tags, AppSpace::Gallery).error.as_deref(),
        Some("名称不能包含斜杠")
    );
    let dup = dialog_validate(&root, "灵感", &folders, &tags, AppSpace::Gallery);
    assert!(!dup.can_confirm);
    assert_eq!(dup.error.as_deref(), Some("已存在同名文件夹「灵感」"));
    // 不同父目录允许同名。
    let child = DialogKind::NewFolder {
        parent: Some("root".into()),
        parent_name: Some("灵感".into()),
    };
    assert!(dialog_validate(&child, "灵感", &folders, &tags, AppSpace::Gallery).can_confirm);
    assert_eq!(
        dialog_validate(&child, "机械", &folders, &tags, AppSpace::Gallery)
            .error
            .as_deref(),
        Some("该目录下已有同名子文件夹")
    );
    // 重命名排除自身，但保持原名时禁用提交。
    let rename = DialogKind::RenameFolder {
        id: "child".into(),
        old_name: "机械".into(),
    };
    let same = dialog_validate(&rename, "机械", &folders, &tags, AppSpace::Gallery);
    assert!(!same.can_confirm);
    assert!(same.error.is_none());
    let same_spaced = dialog_validate(&rename, "  机械  ", &folders, &tags, AppSpace::Gallery);
    assert!(!same_spaced.can_confirm, "首尾空格仍应视为保持原名");
    assert!(same_spaced.error.is_none());
    let renamed = dialog_validate(&rename, "灵感", &folders, &tags, AppSpace::Gallery);
    assert!(renamed.can_confirm, "根目录已有同名，但父目录不同应允许");
    let sibling_dup = dialog_validate(&rename, "机械 2", &folders, &tags, AppSpace::Gallery);
    assert!(!sibling_dup.can_confirm);
    assert_eq!(
        sibling_dup.error.as_deref(),
        Some("该目录下已有同名子文件夹")
    );
    let backslash = dialog_validate(&root, "a\\b", &folders, &tags, AppSpace::Gallery);
    assert_eq!(backslash.error.as_deref(), Some("名称不能包含斜杠"));
}

#[::core::prelude::v1::test]
fn inline_tag_validation_reuses_hash_normalization_and_duplicate_rules() {
    let tags = vec![tag("待读")];
    assert_eq!(normalize_new_tag_input("  ## #新标签  "), "新标签");
    let result = validate_new_tag("  #待读  ", &tags);
    assert!(!result.can_confirm);
    assert_eq!(result.error.as_deref(), Some("标签「#待读」已存在"));
    let fresh = validate_new_tag("  ## #新标签  ", &tags);
    assert!(fresh.can_confirm);
    assert_eq!(fresh.value, "新标签");
    assert!(!validate_new_tag(" # ", &tags).can_confirm);
    let bypass = validate_new_tag("## #foo", &[tag("foo")]);
    assert!(!bypass.can_confirm, "连续 # 与空格不能绕过查重");
    assert_eq!(bypass.error.as_deref(), Some("标签「#foo」已存在"));
}

#[::core::prelude::v1::test]
fn closing_dialog_rejects_resubmit() {
    let folders = vec![folder("root", "灵感", None)];
    let tags = vec![tag("待读")];
    let kind = DialogKind::NewFolder {
        parent: None,
        parent_name: None,
    };
    let open = dialog_validate_for_state(
        &kind,
        "回车唯一性验证",
        &folders,
        &tags,
        AppSpace::Gallery,
        false,
    );
    assert!(open.can_confirm);
    let closed = dialog_validate_for_state(
        &kind,
        "回车唯一性验证",
        &folders,
        &tags,
        AppSpace::Gallery,
        true,
    );
    assert!(!closed.can_confirm, "closing 后第二次提交必须被丢弃");
}

#[::core::prelude::v1::test]
fn ink_primary_contrast_light_and_dark() {
    let light = primary_style(&Palette::light(), false, 0.);
    let dark = primary_style(&Palette::dark(), false, 0.);
    assert!(light.bg.l < 0.25 && light.fg.l > 0.9, "浅色应为深墨底白字");
    assert!(dark.bg.l > 0.8 && dark.fg.l < 0.2, "深色应为浅墨底深色字");
    assert!(primary_style(&Palette::light(), false, 1.).bg.l > light.bg.l);
    assert!(primary_style(&Palette::dark(), false, 1.).bg.l < dark.bg.l);
    let danger = primary_style(&Palette::light(), true, 0.);
    assert!(danger.bg.l < danger.fg.l);
}

#[::core::prelude::v1::test]
fn whole_library_review_counts_each_id_once_and_requires_nonempty_snapshot() {
    use crate::api::{ItemKind, TrashSnapshot};
    let mut items = TrashSnapshot::new();
    for n in 0..11 {
        items.insert(n.to_string(), (if n < 8 { ItemKind::Image } else { ItemKind::Article }, 1));
    }
    let make = |items| DialogKind::ConfirmEmptyTrash {
        library_name: "example".into(), stamp: "library".into(), request_id: 1,
        snapshot: Some(std::sync::Arc::new(items)),
    };
    let body = dialog_meta(&make(items.clone()), AppSpace::Clips).body.unwrap();
    for part in ["11 项", "图片 8 张", "文章 3 篇", "不受当前筛选限制"] { assert!(body.contains(part)); }
    for _ in 0..2 { items.insert("video".into(), (ItemKind::Video, 1)); }
    let meta = dialog_meta(&make(items), AppSpace::Gallery);
    assert!(meta.danger && meta.body.unwrap().contains("12 项"));
    assert!(!super::dialog_validate_for_state(&make(TrashSnapshot::new()), "", &[], &[], AppSpace::Gallery, false).can_confirm);
}
