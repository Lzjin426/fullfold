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
                AppSpace::Gallery => crate::i18n::t("图库根目录"),
                AppSpace::Clips => crate::i18n::t("剪藏根目录"),
            };
            DialogMeta {
                title: if child {
                    crate::i18n::t("新建子文件夹").to_string()
                } else {
                    crate::i18n::t("新建文件夹").to_string()
                },
                subtitle: if child {
                    crate::i18n::tf("位于「{}」下", &[("0", format!("{}", parent_name
                            .as_deref()
                            .map(str::trim)
                            .filter(|name| !name.is_empty())
                            .unwrap_or(crate::i18n::t("当前文件夹"))))])
                } else {
                    crate::i18n::tf("将创建在{root}", &[("root", format!("{}", root))])
                },
                body: None,
                confirm_label: crate::i18n::t("创建"),
                danger: false,
                icon: IconName::FolderPlus,
                input_icon: Some(IconName::Folder),
                has_input: true,
                placeholder: if child {
                    crate::i18n::t("输入子文件夹名称…")
                } else {
                    crate::i18n::t("输入文件夹名称…")
                },
            }
        }
        DialogKind::RenameFolder { old_name, .. } => DialogMeta {
            title: crate::i18n::t("重命名文件夹").to_string(),
            subtitle: crate::i18n::tf("原名称：{old_name}", &[("old_name", format!("{}", old_name))]),
            body: None,
            confirm_label: crate::i18n::t("保存"),
            danger: false,
            icon: IconName::Pencil,
            input_icon: Some(IconName::Folder),
            has_input: true,
            placeholder: crate::i18n::t("输入新名称…"),
        },
        DialogKind::ConfirmDeleteFolder { name, .. } => DialogMeta {
            title: crate::i18n::tf("删除文件夹「{name}」？", &[("name", format!("{}", name))]),
            subtitle: crate::i18n::t("仅移除文件夹结构，不删除素材").to_string(),
            body: Some(
                crate::i18n::t("文件夹及其子文件夹结构会被移除，里面的原图与文章仍保留在「全部」中。")
                    .to_string(),
            ),
            confirm_label: crate::i18n::t("确认删除"),
            danger: true,
            icon: IconName::Trash,
            input_icon: None,
            has_input: false,
            placeholder: "",
        },
        DialogKind::ConfirmDeleteTag { name } => DialogMeta {
            title: crate::i18n::tf("删除标签「#{name}」？", &[("name", format!("{}", name))]),
            subtitle: crate::i18n::t("仅移除标签标记，不删除素材").to_string(),
            body: Some(
                crate::i18n::t("该标签会从当前空间及对应条目中移除，不会删除任何文章或图片。").to_string(),
            ),
            confirm_label: crate::i18n::t("确认删除"),
            danger: true,
            icon: IconName::Trash,
            input_icon: None,
            has_input: false,
            placeholder: "",
        },
        DialogKind::ConfirmEmptyTrash { library_name, snapshot, .. } => DialogMeta {
            title: crate::i18n::t("清空回收站？").into(),
            subtitle: String::new(),
            body: Some(match snapshot {
                None => crate::i18n::t("正在核对整库回收站…").into(),
                Some(items) if items.is_empty() => crate::i18n::t("回收站为空").into(),
                Some(items) => {
                    let mut counts = crate::PurgeSummary::default();
                    for (kind, _) in items.values() {
                        match kind {
                            crate::api::ItemKind::Article => counts.articles += 1,
                            crate::api::ItemKind::Image => counts.images += 1,
                            crate::api::ItemKind::Video => counts.videos += 1,
                        }
                    }
                    crate::i18n::tf(
                        "将从「{lib}」永久删除 {n} 项（图片 {i} 张、文章 {a} 篇、视频 {v} 个）。包含图库和剪藏两个空间，不受当前筛选限制。此操作无法撤销。",
                        &[("lib", library_name.clone()), ("n", items.len().to_string()),
                          ("i", counts.images.to_string()), ("a", counts.articles.to_string()),
                          ("v", counts.videos.to_string())],
                    )
                }
            }),
            confirm_label: crate::i18n::t("清空回收站"),
            danger: true,
            icon: IconName::Trash,
            input_icon: None,
            has_input: false,
            placeholder: "",
        },
        DialogKind::ConfirmTrash {
            ids,
            noted_highlights,
        } => DialogMeta {
            title: crate::i18n::tf("把选中的 {} 项移入回收站？", &[("0", format!("{}", ids.len()))]),
            subtitle: crate::i18n::t("之后随时可以从回收站恢复").to_string(),
            body: Some(if *noted_highlights {
                crate::i18n::t("其中有带文字批注的高亮，会连同文章一起进回收站；需要的话删完还能撤销。")
                    .to_string()
            } else {
                crate::i18n::t("内容会先放进回收站，不会立即从磁盘删除。").to_string()
            }),
            confirm_label: crate::i18n::t("移入回收站"),
            danger: true,
            icon: IconName::Trash,
            input_icon: None,
            has_input: false,
            placeholder: "",
        },
        DialogKind::ConfirmPurge { ids, summary } => DialogMeta {
            title: crate::i18n::tf("永久删除选中的 {} 项？", &[("0", format!("{}", ids.len()))]),
            subtitle: crate::i18n::t("此操作不可撤销").to_string(),
            body: Some(summary.permanent_delete_copy()),
            confirm_label: crate::i18n::t("永久删除"),
            danger: true,
            icon: IconName::Trash,
            input_icon: None,
            has_input: false,
            placeholder: "",
        },
        DialogKind::AdoptRestoreImage { .. } => DialogMeta {
            title: crate::i18n::t("图片已在回收站").to_string(),
            subtitle: crate::i18n::t("需要先恢复，才能回到图库查看").to_string(),
            body: Some(
                crate::i18n::t("这张图片对应的图库条目目前在回收站中。只有点击「恢复并定位」才会恢复它；点「取消」不会改动回收站。")
                    .to_string(),
            ),
            confirm_label: crate::i18n::t("恢复并定位"),
            danger: false,
            icon: IconName::RotateCcw,
            input_icon: None,
            has_input: false,
            placeholder: "",
        },
        DialogKind::AdoptSaveCopy { reason, .. } => DialogMeta {
            title: crate::i18n::t("无法共用原文件").to_string(),
            subtitle: crate::i18n::t("可以保存一份独立副本").to_string(),
            body: Some(format!(
                "{reason}\n\n{}",
                crate::i18n::t("只有点击「保存副本」才会复制一份独立文件到图库收件箱；点「取消」不会复制任何文件。")
            )),
            confirm_label: crate::i18n::t("保存副本"),
            danger: false,
            icon: IconName::Copy,
            input_icon: None,
            has_input: false,
            placeholder: "",
        },
    }
}

/// 新建标签输入的规范名：与后端一致，剥掉前导空白和连续 `#` 后再去尾部空白。
pub(crate) fn normalize_new_tag_input(raw: &str) -> &str {
    raw.trim_start_matches(|c: char| c.is_whitespace() || c == '#')
        .trim_end()
}

/// 侧栏原位新建标签与旧入口共用的真实校验：空名禁用、按后端小写口径查重。
pub(crate) fn validate_new_tag(raw: &str, tags: &[TagCount]) -> DialogValidation {
    let name = normalize_new_tag_input(raw);
    if name.is_empty() {
        return DialogValidation::blocked();
    }
    let duplicate = tags
        .iter()
        .any(|tag| tag.name.eq_ignore_ascii_case(name));
    if duplicate {
        return DialogValidation::invalid(crate::i18n::tf(
            "标签「#{name}」已存在",
            &[("name", format!("{}", name))],
        ));
    }
    DialogValidation::valid(name.to_string())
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
                return DialogValidation::invalid(crate::i18n::t("名称不能包含斜杠"));
            }
            let duplicate = folders
                .iter()
                .any(|folder| folder.parent.as_ref() == parent.as_ref() && folder.name == name);
            if duplicate {
                return DialogValidation::invalid(if parent.is_some() {
                    crate::i18n::t("该目录下已有同名子文件夹").to_string()
                } else {
                    crate::i18n::tf("已存在同名文件夹「{name}」", &[("name", format!("{}", name))])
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
                return DialogValidation::invalid(crate::i18n::t("名称不能包含斜杠"));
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
                    crate::i18n::t("该目录下已有同名子文件夹").to_string()
                } else {
                    crate::i18n::tf("已存在同名文件夹「{name}」", &[("name", format!("{}", name))])
                });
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
    if closing || matches!(kind, DialogKind::ConfirmEmptyTrash { snapshot, .. }
        if snapshot.as_ref().is_none_or(|items| items.is_empty())) {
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
#[path = "../../tests/unit/ui_dialog_tests.rs"]
mod tests;
