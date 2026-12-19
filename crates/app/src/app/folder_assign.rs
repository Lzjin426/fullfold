//! 归入文件夹的统一写入口（侧栏拖拽 / 菜单 / 批处理共用）：
//! 文章与视频严格只允许一个文件夹，图片保留既有追加多归属。

use crate::*;

/// 按条目类型决定归类补丁：文章 / 视频整体替换 `folders`（只留一个）；图片继续追加。
pub(crate) fn folder_assign_patch(kind: Option<ItemKind>, folder_id: &str) -> Patch {
    match kind {
        Some(ItemKind::Article | ItemKind::Video) => Patch {
            folders: Some(vec![folder_id.to_string()]),
            ..Default::default()
        },
        _ => Patch {
            add_folders: vec![folder_id.to_string()],
            ..Default::default()
        },
    }
}

fn is_article_like(kind: Option<ItemKind>) -> bool {
    matches!(kind, Some(ItemKind::Article | ItemKind::Video))
}

/// 多选文件夹选择 / 清空的统一计划：文章/视频整组整体替换为唯一目标（或清空），
/// 图片保持既有「全有则移除、否则追加」批量勾选语义；清空时图片不动。
///
/// 返回 `(目标条目 ids, 补丁)` 列表，按类型分组发送，互不影响。
pub(crate) fn batch_folder_assign_plan(
    selection: &[(ItemId, Option<ItemKind>, Vec<String>)],
    folder_id: Option<&str>,
) -> Vec<(Vec<ItemId>, Patch)> {
    let mut articles: Vec<ItemId> = Vec::new();
    let mut images: Vec<(&ItemId, &Vec<String>)> = Vec::new();
    for (id, kind, folders) in selection {
        if is_article_like(*kind) {
            articles.push(id.clone());
        } else {
            images.push((id, folders));
        }
    }
    let mut out = Vec::new();
    match folder_id {
        Some(fid) => {
            if !articles.is_empty() {
                out.push((
                    articles,
                    Patch {
                        folders: Some(vec![fid.to_string()]),
                        ..Default::default()
                    },
                ));
            }
            if !images.is_empty() {
                let all_have = images
                    .iter()
                    .all(|(_, folders)| folders.iter().any(|f| f == fid));
                let patch = if all_have {
                    Patch {
                        remove_folders: vec![fid.to_string()],
                        ..Default::default()
                    }
                } else {
                    Patch {
                        add_folders: vec![fid.to_string()],
                        ..Default::default()
                    }
                };
                out.push((images.into_iter().map(|(id, _)| id.clone()).collect(), patch));
            }
        }
        None => {
            if !articles.is_empty() {
                out.push((
                    articles,
                    folder_clear_article_patch(),
                ));
            }
        }
    }
    out
}

/// 多选点已共享文件夹的 ×：文章/视频整体清空为未分类（绝不只摘掉其中一个留成多归属），
/// 图片仍只移除该文件夹。
pub(crate) fn batch_folder_remove_plan(
    selection: &[(ItemId, Option<ItemKind>, Vec<String>)],
    fid: &str,
) -> Vec<(Vec<ItemId>, Patch)> {
    let mut articles: Vec<ItemId> = Vec::new();
    let mut images: Vec<ItemId> = Vec::new();
    for (id, kind, _) in selection {
        if is_article_like(*kind) {
            articles.push(id.clone());
        } else {
            images.push(id.clone());
        }
    }
    let mut out = Vec::new();
    if !articles.is_empty() {
        out.push((
            articles,
            Patch {
                folders: Some(Vec::new()),
                ..Default::default()
            },
        ));
    }
    if !images.is_empty() {
        out.push((
            images,
            Patch {
                remove_folders: vec![fid.to_string()],
                ..Default::default()
            },
        ));
    }
    out
}

/// 文章 / 视频清空归类（未分类）：整体写空 `folders`。
pub(crate) fn folder_clear_article_patch() -> Patch {
    Patch {
        folders: Some(Vec::new()),
        ..Default::default()
    }
}

impl AppView {
    fn batch_selection_snapshot(&self) -> Option<Vec<(ItemId, Option<ItemKind>, Vec<String>)>> {
        if self.collection.selection.is_empty()
            || crate::state::external_search::selection_has_external_ids(&self.collection.selection)
        {
            return None;
        }
        let sel: Vec<(ItemId, Option<ItemKind>, Vec<String>)> = self
            .collection
            .sel_items
            .iter()
            .map(|i| (i.id.clone(), Some(i.kind), i.folders.clone()))
            .collect();
        if sel.is_empty() { None } else { Some(sel) }
    }

    /// 多选选一个目标文件夹：文章/视频整体归入（只保留该文件夹），图片保持既有追加/移除语义。
    pub(crate) fn batch_assign_folder(&mut self, fid: &str, cx: &mut Context<Self>) {
        let Some(sel) = self.batch_selection_snapshot() else {
            return;
        };
        for (ids, patch) in batch_folder_assign_plan(&sel, Some(fid)) {
            self.bg.send(Job::PatchMany { ids, patch });
        }
        cx.notify();
    }

    /// 多选「未分类」：只清空所选文章/视频的文件夹；图片归属保持不变。
    pub(crate) fn batch_clear_article_folders(&mut self, cx: &mut Context<Self>) {
        let Some(sel) = self.batch_selection_snapshot() else {
            return;
        };
        for (ids, patch) in batch_folder_assign_plan(&sel, None) {
            self.bg.send(Job::PatchMany { ids, patch });
        }
        cx.notify();
    }

    /// 多选点共享文件夹的 ×：文章/视频整体清空、图片只移除该文件夹。
    pub(crate) fn batch_remove_shared_folder(&mut self, fid: &str, cx: &mut Context<Self>) {
        let Some(sel) = self.batch_selection_snapshot() else {
            return;
        };
        for (ids, patch) in batch_folder_remove_plan(&sel, fid) {
            self.bg.send(Job::PatchMany { ids, patch });
        }
        cx.notify();
    }

    pub fn add_items_to_folder(&mut self, ids: Vec<ItemId>, folder_id: FolderId, cx: &mut Context<Self>) {
        if ids.is_empty() {
            return;
        }
        let folder_name = self
            .collection
            .folders
            .iter()
            .find(|f| f.id == folder_id)
            .map(|f| f.name.clone())
            .unwrap_or_else(|| crate::i18n::t("文件夹").into());
        let count = ids.len();
        let mut article_ids: Vec<ItemId> = Vec::new();
        let mut other_ids: Vec<ItemId> = Vec::new();
        for id in ids {
            let kind = self
                .collection
                .items
                .iter()
                .find(|i| i.id == id)
                .map(|i| i.kind);
            if matches!(kind, Some(ItemKind::Article | ItemKind::Video)) {
                article_ids.push(id);
            } else {
                other_ids.push(id);
            }
        }
        // 文章 / 视频：单篇或批量都整体替换为该文件夹；旧多归属条目也在用户明确归入时收敛为一个。
        if !article_ids.is_empty() {
            let patch = folder_assign_patch(Some(ItemKind::Article), &folder_id);
            if article_ids.len() == 1 {
                self.bg.send(Job::Patch {
                    id: article_ids[0].clone(),
                    patch,
                });
            } else {
                self.bg.send(Job::PatchMany {
                    ids: article_ids,
                    patch,
                });
            }
        }
        // 图片：保留追加多归属。
        if !other_ids.is_empty() {
            let patch = folder_assign_patch(None, &folder_id);
            if other_ids.len() == 1 {
                self.bg.send(Job::Patch {
                    id: other_ids[0].clone(),
                    patch,
                });
            } else {
                self.bg.send(Job::PatchMany {
                    ids: other_ids,
                    patch,
                });
            }
        }
        self.show_notice(crate::i18n::tf(
            "已将 {count} 项归入「{folder_name}」",
            &[("count", format!("{}", count)), ("folder_name", format!("{}", folder_name))],
        ));
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn article_and_video_assignment_replaces_while_images_append() {
        for kind in [Some(ItemKind::Article), Some(ItemKind::Video)] {
            let patch = folder_assign_patch(kind, "fld_a");
            assert_eq!(patch.folders, Some(vec!["fld_a".to_string()]));
            assert!(patch.add_folders.is_empty() && patch.remove_folders.is_empty());
        }
        for kind in [Some(ItemKind::Image), None] {
            let patch = folder_assign_patch(kind, "fld_b");
            assert_eq!(patch.folders, None);
            assert_eq!(patch.add_folders, vec!["fld_b".to_string()]);
        }
    }

    #[::core::prelude::v1::test]
    fn batch_article_assign_replaces_legacy_multi_and_clear_leaves_images_alone() {
        let sel = vec![
            ("a1".to_string(), Some(ItemKind::Article), vec!["f1".into(), "f2".into()]),
            ("a2".to_string(), Some(ItemKind::Video), vec!["f2".into()]),
        ];
        let plan = batch_folder_assign_plan(&sel, Some("f_target"));
        assert_eq!(plan.len(), 1);
        assert_eq!(plan[0].0, vec!["a1".to_string(), "a2".to_string()]);
        assert_eq!(plan[0].1.folders, Some(vec!["f_target".to_string()]));
        assert!(plan[0].1.add_folders.is_empty() && plan[0].1.remove_folders.is_empty(), "文章多选绝不追加或单独移除");
        let clear = batch_folder_assign_plan(&sel, None);
        assert_eq!(clear.len(), 1);
        assert_eq!(clear[0].1.folders, Some(Vec::<String>::new()));
        assert!(clear[0].1.add_folders.is_empty() && clear[0].1.remove_folders.is_empty());
        let rm = batch_folder_remove_plan(&sel, "f1");
        assert_eq!(rm.len(), 1);
        assert_eq!(rm[0].1.folders, Some(Vec::<String>::new()), "旧多归属点×整体清空，不留下 f2");
    }

    #[::core::prelude::v1::test]
    fn mixed_selection_keeps_image_append_semantics_while_articles_replace() {
        let sel = vec![
            ("a1".to_string(), Some(ItemKind::Article), vec!["f1".into(), "f2".into()]),
            ("i1".to_string(), Some(ItemKind::Image), vec!["f1".into()]),
            ("i2".to_string(), Some(ItemKind::Image), vec!["f1".into()]),
        ];
        // 文章整体替换为目标；图片全有 f1 → 保持既有勾选移除；未全有 f3 → 追加。
        let plan = batch_folder_assign_plan(&sel, Some("f1"));
        assert_eq!(plan.len(), 2);
        assert_eq!(plan[0].0, vec!["a1".to_string()]);
        assert_eq!(plan[0].1.folders, Some(vec!["f1".to_string()]));
        assert_eq!(plan[1].0, vec!["i1".to_string(), "i2".to_string()]);
        assert_eq!(plan[1].1.remove_folders, vec!["f1".to_string()]);
        assert!(plan[1].1.folders.is_none());
        let add = batch_folder_assign_plan(&sel, Some("f3"));
        assert_eq!(add[1].1.add_folders, vec!["f3".to_string()]);
        // 清空只动文章，图片 id 不在任何补丁里。
        let clear = batch_folder_assign_plan(&sel, None);
        assert_eq!(clear.len(), 1);
        assert_eq!(clear[0].0, vec!["a1".to_string()]);
        assert_eq!(clear[0].1.folders, Some(Vec::<String>::new()));
        // 点共享文件夹 ×：文章清空 + 图片只移除该文件夹。
        let rm = batch_folder_remove_plan(&sel, "f1");
        assert_eq!(rm.len(), 2);
        assert_eq!(rm[0].0, vec!["a1".to_string()]);
        assert_eq!(rm[0].1.folders, Some(Vec::<String>::new()));
        assert_eq!(rm[1].0, vec!["i1".to_string(), "i2".to_string()]);
        assert_eq!(rm[1].1.remove_folders, vec!["f1".to_string()]);
    }
}
