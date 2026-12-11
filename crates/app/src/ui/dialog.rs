//! 统一小弹窗的纯函数层：场景元数据、输入校验与主按钮配色。
//!
//! 这里不依赖 GPUI 的实体或渲染上下文，方便单测锁定文案、危险标记与重名规则；
//! `overlay.rs` 只负责把结果画成方案 A 的分层卡片。

use crate::api::{Folder, TagCount};
use crate::palette::{mix, Palette};
use crate::{AppSpace, DialogKind};
use gpui_kit::assets::IconName;
use gpui_kit::{white, Hsla};

/// 一个弹窗场景的固定文案与视觉标记。
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DialogMeta {
    pub title: String,
    pub subtitle: String,
    pub body: Option<String>,
    pub confirm_label: &'static str,
    pub danger: bool,
    pub icon: IconName,
    pub input_icon: Option<IconName>,
    pub has_input: bool,
    pub placeholder: &'static str,
}

/// 当前输入对应的校验结果；`value` 是提交时真正使用的规范化文本。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DialogValidation {
    pub error: Option<String>,
    pub can_confirm: bool,
    pub value: String,
}

impl DialogValidation {
    fn valid(value: String) -> Self {
        Self {
            error: None,
            can_confirm: true,
            value,
        }
    }

    fn invalid(error: impl Into<String>) -> Self {
        Self {
            error: Some(error.into()),
            can_confirm: false,
            value: String::new(),
        }
    }

    /// 空输入/保持原名：禁用提交，但不显示刺眼红字。
    fn blocked() -> Self {
        Self {
            error: None,
            can_confirm: false,
            value: String::new(),
        }
    }
}

/// 8 个场景共用的标题、副文本、正文、主按钮与图标。
pub(crate) fn dialog_meta(kind: &DialogKind, space: AppSpace) -> DialogMeta {
    match kind {
        DialogKind::NewFolder {
            parent,
            parent_name,
        } => {
            let child = parent.is_some();
            let root = match space {
                AppSpace::Gallery => "图库根目录",
                AppSpace::Clips => "剪藏根目录",
            };
            DialogMeta {
                title: if child {
                    "新建子文件夹".to_string()
                } else {
                    "新建文件夹".to_string()
                },
                subtitle: if child {
                    format!(
                        "位于「{}」下",
                        parent_name
                            .as_deref()
                            .map(str::trim)
                            .filter(|name| !name.is_empty())
                            .unwrap_or("当前文件夹")
                    )
                } else {
                    format!("将创建在{root}")
                },
                body: None,
                confirm_label: "创建",
                danger: false,
                icon: IconName::FolderPlus,
                input_icon: Some(IconName::Folder),
                has_input: true,
                placeholder: if child {
                    "输入子文件夹名称…"
                } else {
                    "输入文件夹名称…"
                },
            }
        }
        DialogKind::RenameFolder { old_name, .. } => DialogMeta {
            title: "重命名文件夹".to_string(),
            subtitle: format!("原名称：{old_name}"),
            body: None,
            confirm_label: "保存",
            danger: false,
            icon: IconName::Pencil,
            input_icon: Some(IconName::Folder),
            has_input: true,
            placeholder: "输入新名称…",
        },
        DialogKind::NewTag => DialogMeta {
            title: "新建标签".to_string(),
            subtitle: match space {
                AppSpace::Gallery => "将添加到当前图库标签列表".to_string(),
                AppSpace::Clips => "将添加到当前剪藏标签列表".to_string(),
            },
            body: None,
            confirm_label: "创建",
            danger: false,
            icon: IconName::Hash,
            input_icon: Some(IconName::Hash),
            has_input: true,
            placeholder: "输入标签名（无需 #）…",
        },
        DialogKind::ConfirmDeleteFolder { name, .. } => DialogMeta {
            title: format!("删除文件夹「{name}」？"),
            subtitle: "仅移除文件夹结构，不删除素材".to_string(),
            body: Some(
                "文件夹及其子文件夹结构会被移除，里面的原图与文章仍保留在「全部」中。"
                    .to_string(),
            ),
            confirm_label: "确认删除",
            danger: true,
            icon: IconName::Trash,
            input_icon: None,
            has_input: false,
            placeholder: "",
        },
        DialogKind::ConfirmDeleteTag { name } => DialogMeta {
            title: format!("删除标签「#{name}」？"),
            subtitle: "仅移除标签标记，不删除素材".to_string(),
            body: Some(
                "该标签会从当前空间及对应条目中移除，不会删除任何文章或图片。".to_string(),
            ),
            confirm_label: "确认删除",
            danger: true,
            icon: IconName::Trash,
            input_icon: None,
            has_input: false,
            placeholder: "",
        },
        DialogKind::ConfirmEmptyTrash => DialogMeta {
            title: "确认清空回收站？".to_string(),
            subtitle: "此操作不可撤销".to_string(),
            body: Some("回收站内的所有素材原图将被永久删除，无法恢复。".to_string()),
            confirm_label: "永久清空",
            danger: true,
            icon: IconName::Trash,
            input_icon: None,
            has_input: false,
            placeholder: "",
        },
        DialogKind::ConfirmPurge(ids) => DialogMeta {
            title: format!("永久删除选中的 {} 项素材？", ids.len()),
            subtitle: "此操作不可撤销".to_string(),
            body: Some("所选原图文件将从磁盘彻底移除，无法恢复。".to_string()),
            confirm_label: "永久删除",
            danger: true,
            icon: IconName::Trash,
            input_icon: None,
            has_input: false,
            placeholder: "",
        },
    }
}

/// 校验输入弹窗；确认类弹窗永远可提交。
///
/// 规则：
/// - 空/纯空白不可提交，但不显示红字；
/// - 文件夹名不能含 `/` 或 `\`；
/// - 同一父目录下不能重名（重命名排除自身）；
/// - 标签自动去掉前导 `#`，按后端的小写口径查重；
/// - 重命名保持原名时禁用「保存」，不发送多余 Job。
pub(crate) fn dialog_validate(
    kind: &DialogKind,
    raw: &str,
    folders: &[Folder],
    tags: &[TagCount],
    _space: AppSpace,
) -> DialogValidation {
    match kind {
        DialogKind::NewFolder { parent, .. } => {
            let name = raw.trim();
            if name.is_empty() {
                return DialogValidation::blocked();
            }
            if name.contains('/') || name.contains('\\') {
                return DialogValidation::invalid("名称不能包含斜杠");
            }
            let duplicate = folders
                .iter()
                .any(|folder| folder.parent.as_ref() == parent.as_ref() && folder.name == name);
            if duplicate {
                return DialogValidation::invalid(if parent.is_some() {
                    "该目录下已有同名子文件夹".to_string()
                } else {
                    format!("已存在同名文件夹「{name}」")
                });
            }
            DialogValidation::valid(name.to_string())
        }
        DialogKind::RenameFolder { id, old_name } => {
            let name = raw.trim();
            if name.is_empty() {
                return DialogValidation::blocked();
            }
            if name.contains('/') || name.contains('\\') {
                return DialogValidation::invalid("名称不能包含斜杠");
            }
            // 与原名完全一致：保持「保存」禁用，绝不发多余 Job。
            if name == old_name.trim() {
                return DialogValidation::blocked();
            }
            let parent = folders
                .iter()
                .find(|folder| folder.id.as_str() == id.as_str())
                .and_then(|folder| folder.parent.clone());
            let duplicate = folders
                .iter()
                .any(|folder| folder.id.as_str() != id.as_str() && folder.parent == parent && folder.name == name);
            if duplicate {
                return DialogValidation::invalid(if parent.is_some() {
                    "该目录下已有同名子文件夹".to_string()
                } else {
                    format!("已存在同名文件夹「{name}」")
                });
            }
            DialogValidation::valid(name.to_string())
        }
        DialogKind::NewTag => {
            // 与后端一致：先剥掉前导空白和连续的 #，再去尾部空白；
            // 这样 `"## #foo"` 也会归一成 `foo`，不能绕过前端查重。
            let name = raw
                .trim_start_matches(|c: char| c.is_whitespace() || c == '#')
                .trim_end();
            if name.is_empty() {
                return DialogValidation::blocked();
            }
            let duplicate = tags
                .iter()
                .any(|tag| tag.name.eq_ignore_ascii_case(name));
            if duplicate {
                return DialogValidation::invalid(format!("标签「#{name}」已存在"));
            }
            DialogValidation::valid(name.to_string())
        }
        _ => DialogValidation::valid(String::new()),
    }
}

/// 带关闭态守卫的校验入口：关闭动画开始后一律不可再提交，重复按键/点击
/// 不会发送第二个 Job。
pub(crate) fn dialog_validate_for_state(
    kind: &DialogKind,
    raw: &str,
    folders: &[Folder],
    tags: &[TagCount],
    space: AppSpace,
    closing: bool,
) -> DialogValidation {
    if closing {
        DialogValidation::blocked()
    } else {
        dialog_validate(kind, raw, folders, tags, space)
    }
}

/// 主按钮配色：浅色墨黑、深色高对比浅墨；危险场景使用项目 danger 色。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PrimaryStyle {
    pub bg: Hsla,
    pub fg: Hsla,
}

pub(crate) fn primary_style(p: &Palette, danger: bool, hover: f32) -> PrimaryStyle {
    if danger {
        return PrimaryStyle {
            bg: mix(p.danger, white(), 0.08 * hover.clamp(0., 1.)),
            fg: white(),
        };
    }
    if p.is_dark {
        PrimaryStyle {
            // 深色模式：浅墨底 + 深色字，悬停微暗。
            bg: mix(p.text, p.canvas, 0.08 * hover.clamp(0., 1.)),
            fg: p.canvas,
        }
    } else {
        PrimaryStyle {
            // 浅色模式：深墨底 + 白字，悬停微亮。
            bg: mix(p.text, white(), 0.08 * hover.clamp(0., 1.)),
            fg: white(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{dialog_meta, dialog_validate, dialog_validate_for_state, primary_style};
    use crate::api::{Folder, TagCount};
    use crate::palette::Palette;
    use crate::{AppSpace, DialogKind};

    fn folder(id: &str, name: &str, parent: Option<&str>) -> Folder {
        Folder {
            id: id.to_string(),
            name: name.to_string(),
            parent: parent.map(str::to_string),
            color: None,
            item_count: 0,
        }
    }

    fn tag(name: &str) -> TagCount {
        TagCount {
            name: name.to_string(),
            count: 1,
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
                DialogKind::NewTag,
                AppSpace::Clips,
                "新建标签",
                "将添加到当前剪藏标签列表",
                "创建",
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
                DialogKind::ConfirmEmptyTrash,
                AppSpace::Gallery,
                "确认清空回收站？",
                "此操作不可撤销",
                "永久清空",
                true,
            ),
            (
                DialogKind::ConfirmPurge(vec!["a".into(), "b".into(), "c".into()]),
                AppSpace::Gallery,
                "永久删除选中的 3 项素材？",
                "此操作不可撤销",
                "永久删除",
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
        let tag = dialog_meta(&DialogKind::NewTag, AppSpace::Gallery);
        assert_eq!(tag.subtitle, "将添加到当前图库标签列表");
        assert_eq!(tag.input_icon, Some(gpui_kit::assets::IconName::Hash));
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
    fn tag_validation_strips_hash_and_rejects_duplicate() {
        let folders = vec![];
        let tags = vec![tag("待读")];
        let kind = DialogKind::NewTag;
        let result = dialog_validate(&kind, "  #待读  ", &folders, &tags, AppSpace::Gallery);
        assert!(!result.can_confirm);
        assert_eq!(result.error.as_deref(), Some("标签「#待读」已存在"));
        let fresh = dialog_validate(&kind, "  ## #新标签  ", &folders, &tags, AppSpace::Clips);
        assert!(fresh.can_confirm);
        assert_eq!(fresh.value, "新标签");
        assert!(!dialog_validate(&kind, " # ", &folders, &tags, AppSpace::Clips).can_confirm);
        let bypass = dialog_validate(
            &kind,
            "## #foo",
            &folders,
            &[tag("foo")],
            AppSpace::Clips,
        );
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
}
