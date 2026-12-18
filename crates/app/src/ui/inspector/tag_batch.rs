//! 标签浮层暂存状态机、批次提交与失败恢复（场景 20 / 64）。
//!
//! - 暂存勾选按真实基础态生成最小差集，反选不产生空操作、不误建空标签。
//! - 每次提交递增 `batch_id` 并绑定 `library_root`，防止切库或迟到回包污染当前状态。
//! - 后端逐条读取真实当前标签后再写入最小差集，仅将实际成功条目压入 `UndoAction::TagsRestore`。
//! - 部分或全部失败时触发真实回读（`load_selection` + `request_query`）并挂出可重试通知卡，
//!   重试仅重发失败条目，保留原批次是否为撤回的语义，不影响已成功项或后来对其他标签的编辑。

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};

use gpui_kit::*;

use crate::bg::Job;
use crate::state::quiet_external_tags::ExternalTagKey;
use crate::ui::inspector::popovers::InspectorPopover;
use crate::ui::notifications::NoticeAction;
use crate::{AppView, ItemId, UndoAction};

#[derive(Clone, Debug)]
pub(crate) struct PendingTagBatch {
    pub(crate) batch_id: u64,
    pub(crate) library_root: PathBuf,
    pub(crate) is_undo: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct FailedTagBatch {
    pub(crate) batch_id: u64,
    pub(crate) library_root: PathBuf,
    pub(crate) is_undo: bool,
    pub(crate) entries: Vec<(ItemId, Vec<String>, Vec<String>, String)>,
}

/// 外部本地标签失败队列：保留失败项及其后的剩余操作，重试时从断点继续；
/// 与内部标签失败按 (library_root, batch_id) 分开存放，连续失败互不覆盖。
#[derive(Clone, Debug)]
pub(crate) struct FailedExternalTagBatch {
    pub(crate) batch_id: u64,
    pub(crate) library_root: PathBuf,
    pub(crate) key: ExternalTagKey,
    pub(crate) repo_id: String,
    pub(crate) is_undo: bool,
    pub(crate) remaining: VecDeque<(String, bool)>,
}

pub(crate) const TAG_BATCH_FAILURE_PREFIX: &str = "tag-batch-failed:";
pub(crate) const EXTERNAL_TAG_BATCH_FAILURE_PREFIX: &str = "external-tag-batch-failed:";

/// 通知卡 key 同时绑定所属库与批次号，连续两批失败各自保留一张卡。
pub(crate) fn tag_batch_notice_key(library_root: &Path, batch_id: u64) -> String {
    format!("{TAG_BATCH_FAILURE_PREFIX}{}:{}", library_root.display(), batch_id)
}

pub(crate) fn external_tag_batch_notice_key(library_root: &Path, batch_id: u64) -> String {
    format!(
        "{EXTERNAL_TAG_BATCH_FAILURE_PREFIX}{}:{}",
        library_root.display(),
        batch_id
    )
}

pub(crate) fn upsert_failed_tag_batch(
    failed: &mut Vec<FailedTagBatch>,
    batch: FailedTagBatch,
) {
    if let Some(slot) = failed.iter_mut().find(|f| {
        f.batch_id == batch.batch_id && f.library_root == batch.library_root
    }) {
        *slot = batch;
    } else {
        failed.push(batch);
    }
}

pub(crate) fn take_failed_tag_batch(
    failed: &mut Vec<FailedTagBatch>,
    library_root: &Path,
    batch_id: u64,
) -> Option<FailedTagBatch> {
    let pos = failed
        .iter()
        .position(|f| f.batch_id == batch_id && f.library_root.as_path() == library_root)?;
    Some(failed.remove(pos))
}

pub(crate) fn upsert_failed_external_tag_batch(
    failed: &mut Vec<FailedExternalTagBatch>,
    batch: FailedExternalTagBatch,
) {
    if let Some(slot) = failed.iter_mut().find(|f| {
        f.batch_id == batch.batch_id && f.library_root == batch.library_root
    }) {
        *slot = batch;
    } else {
        failed.push(batch);
    }
}

pub(crate) fn take_failed_external_tag_batch(
    failed: &mut Vec<FailedExternalTagBatch>,
    library_root: &Path,
    batch_id: u64,
) -> Option<FailedExternalTagBatch> {
    let pos = failed
        .iter()
        .position(|f| f.batch_id == batch_id && f.library_root.as_path() == library_root)?;
    Some(failed.remove(pos))
}

/// 外部批次部分成功时只把已成功项纳入撤销（撤回批次本身不反向生成新撤销项）。
pub(crate) fn external_partial_undo_ops(
    succeeded: &[(String, bool)],
    is_undo: bool,
) -> Option<Vec<(String, bool)>> {
    (!is_undo && !succeeded.is_empty()).then(|| succeeded.to_vec())
}

/// 外部批次中途失败时保留断点：失败项排首位，其后是尚未发送的队列项，原顺序不变。
pub(crate) fn external_remaining_ops(
    failed: (String, bool),
    queued: impl IntoIterator<Item = (String, bool)>,
) -> VecDeque<(String, bool)> {
    let mut remaining = VecDeque::new();
    remaining.push_back(failed);
    remaining.extend(queued);
    remaining
}

/// 暂存勾选状态机：`displayed_all` 为当前行展示的是否全选，`base_all/base_some` 为真实基础态。
/// 点已全选 → 取消全部（仅当基础态本来存在该标签时才生成移除，新建标签反选直接撤销创建）；
/// 点未全选 → 设为全选（仅当基础态并非本来就有该标签时才生成新增，避免重复写入）。
pub(crate) fn toggle_staged_tag(
    staged_add: &mut HashSet<String>,
    staged_remove: &mut HashSet<String>,
    staged_create: &mut Vec<String>,
    tag: &str,
    displayed_all: bool,
    base_all: bool,
    base_some: bool,
) {
    if displayed_all {
        staged_add.remove(tag);
        if base_all || base_some {
            staged_remove.insert(tag.to_string());
        } else {
            staged_remove.remove(tag);
            staged_create.retain(|t| !t.eq_ignore_ascii_case(tag));
        }
    } else {
        staged_remove.remove(tag);
        if !base_all {
            staged_add.insert(tag.to_string());
        }
    }
}

/// 按当前真实标签过滤暂存增删，输出确定性（排序）的真实写入差集。
pub(crate) fn staged_tag_ops(
    staged_add: &HashSet<String>,
    staged_remove: &HashSet<String>,
    base_tags: &[String],
) -> (Vec<String>, Vec<String>) {
    let mut adds: Vec<String> = staged_add
        .iter()
        .filter(|t| !base_tags.contains(*t))
        .cloned()
        .collect();
    adds.sort();
    let mut removes: Vec<String> = staged_remove
        .iter()
        .filter(|t| base_tags.contains(*t))
        .cloned()
        .collect();
    removes.sort();
    (adds, removes)
}

impl AppView {
    /// 全局单调递增批次号：内部与外部标签批次共用，避免跨类型撞号。
    pub(crate) fn next_tag_batch_id(&mut self) -> u64 {
        let batch_id = self.navigation.tag_batch_seq.wrapping_add(1).max(1);
        self.navigation.tag_batch_seq = batch_id;
        batch_id
    }

    /// 切库后移除所有标签失败重试卡，旧库卡片绝不留在新库或误触新库写入。
    pub(crate) fn clear_tag_batch_failure_cards(&mut self) {
        self.notices.cards.retain(|card| {
            !matches!(
                card.action,
                Some(NoticeAction::RetryTagBatch { .. })
                    | Some(NoticeAction::RetryExternalTagBatch { .. })
            )
        });
    }

    pub(crate) fn stage_create_tag_in_popover(&mut self, raw: String, cx: &mut Context<Self>) {
        let name = raw.trim().to_string();
        if name.is_empty() || name.len() > 64 {
            return;
        }
        let existing_name = self
            .collection
            .tags
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case(&name))
            .map(|t| t.name.clone());
        if let Some(InspectorPopover::Tags {
            staged_add,
            staged_remove,
            staged_create,
            external,
            ..
        }) = &mut self.navigation.inspector_popover
        {
            if *external {
                return;
            }
            let canonical = existing_name
                .or_else(|| {
                    staged_create
                        .iter()
                        .find(|t| t.eq_ignore_ascii_case(&name))
                        .cloned()
                })
                .unwrap_or_else(|| {
                    staged_create.push(name.clone());
                    name
                });
            staged_remove.retain(|t| !t.eq_ignore_ascii_case(&canonical));
            staged_add.insert(canonical);
            cx.notify();
        }
    }

    pub(crate) fn stage_toggle_tag_in_popover(
        &mut self,
        tag: &str,
        displayed_all: bool,
        base_all: bool,
        base_some: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(InspectorPopover::Tags {
            staged_add,
            staged_remove,
            staged_create,
            ..
        }) = &mut self.navigation.inspector_popover
        {
            toggle_staged_tag(
                staged_add,
                staged_remove,
                staged_create,
                tag,
                displayed_all,
                base_all,
                base_some,
            );
            cx.notify();
        }
    }

    /// 派发一批内部条目标签修改；返回是否已发出。
    pub(crate) fn dispatch_tag_batch(
        &mut self,
        entries: Vec<(ItemId, Vec<String>, Vec<String>)>,
        cx: &mut Context<Self>,
    ) -> bool {
        self.dispatch_tag_batch_with_kind(entries, false, cx)
    }

    pub(crate) fn dispatch_tag_batch_with_kind(
        &mut self,
        entries: Vec<(ItemId, Vec<String>, Vec<String>)>,
        is_undo: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if entries.is_empty() {
            return false;
        }
        let Some(library_root) = self.lib.as_ref().map(|l| l.root.clone()) else {
            return false;
        };
        let batch_id = self.next_tag_batch_id();
        self.navigation.pending_tag_batch.push(PendingTagBatch {
            batch_id,
            library_root: library_root.clone(),
            is_undo,
        });
        self.bg.send(Job::PatchTagBatch {
            batch_id,
            library_root,
            entries,
        });
        cx.notify();
        true
    }

    /// 处理后端标签批次完成回包：防迟到、防错库、仅撤回成功项、失败真实回读并可重试。
    pub(crate) fn handle_tag_batch_done(
        &mut self,
        batch_id: u64,
        library_root: PathBuf,
        succeeded: Vec<(ItemId, Vec<String>, Vec<String>)>,
        failed: Vec<(ItemId, Vec<String>, Vec<String>, String)>,
        cx: &mut Context<Self>,
    ) {
        let same_lib = self
            .lib
            .as_ref()
            .is_some_and(|l| l.root == library_root);
        if !same_lib {
            return;
        }
        let Some(pos) = self
            .navigation
            .pending_tag_batch
            .iter()
            .position(|p| p.batch_id == batch_id && p.library_root == library_root)
        else {
            return;
        };
        let pending = self.navigation.pending_tag_batch.remove(pos);
        let is_undo = pending.is_undo;
        self.refresh_stats();
        self.load_selection();
        self.request_query(false);

        let notice_key = tag_batch_notice_key(&library_root, batch_id);
        let ok_count = succeeded.len();
        let now = web_time::Instant::now();
        if ok_count > 0 && !is_undo {
            self.push_undo_action(UndoAction::TagsRestore {
                library_root: library_root.clone(),
                entries: succeeded,
            });
        }
        if failed.is_empty() {
            // 同一批次重试成功/已被后续编辑满足时清掉旧失败状态与旧卡，但不动其它批次。
            self.navigation
                .failed_tag_batches
                .retain(|f| !(f.batch_id == batch_id && f.library_root == library_root));
            self.notices.remove_card(&notice_key);
            if is_undo {
                self.notices.resolve_undo(crate::i18n::t("已撤销标签修改"), now);
                self.show_notice(crate::i18n::t("已撤销标签修改").into());
            } else if ok_count > 0 {
                self.notices.push_undo(crate::i18n::t("已更新标签").to_string(), now);
            } else {
                // 重试条目已被后续手动编辑满足：无实际写入，但按真实回包给出明确反馈。
                self.show_notice(crate::i18n::t("标签已是最新").into());
            }
        } else {
            let fail_count = failed.len();
            let first_err = failed
                .first()
                .map(|(_, _, _, e)| e.clone())
                .unwrap_or_default();
            upsert_failed_tag_batch(
                &mut self.navigation.failed_tag_batches,
                FailedTagBatch {
                    batch_id,
                    library_root: library_root.clone(),
                    is_undo,
                    entries: failed,
                },
            );
            let title = if is_undo {
                if ok_count > 0 {
                    crate::i18n::t("部分标签未撤回")
                } else {
                    crate::i18n::t("标签修改未撤回")
                }
            } else if ok_count > 0 {
                crate::i18n::t("部分标签未保存")
            } else {
                crate::i18n::t("标签未保存")
            };
            let body = if is_undo && ok_count > 0 {
                crate::i18n::tf(
                    "已撤回 {ok} 项，{fail} 项失败：{err}",
                    &[
                        ("ok", ok_count.to_string()),
                        ("fail", fail_count.to_string()),
                        ("err", first_err),
                    ],
                )
            } else if !is_undo && ok_count > 0 {
                crate::i18n::tf(
                    "已保存 {ok} 项（可撤销），{fail} 项失败：{err}",
                    &[
                        ("ok", ok_count.to_string()),
                        ("fail", fail_count.to_string()),
                        ("err", first_err),
                    ],
                )
            } else {
                crate::i18n::tf(
                    "{fail} 项失败：{err}",
                    &[("fail", fail_count.to_string()), ("err", first_err)],
                )
            };
            self.notify_important(
                notice_key,
                title,
                body,
                true,
                Some(NoticeAction::RetryTagBatch {
                    batch_id,
                    library_root,
                }),
            );
        }
        cx.notify();
    }

    /// 只重试匹配 (library_root, batch_id) 的失败批次；其它失败批次与通知卡保持不变。
    pub(crate) fn retry_failed_tag_batch(
        &mut self,
        batch_id: u64,
        library_root: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let same_lib = self
            .lib
            .as_ref()
            .is_some_and(|l| l.root == library_root);
        if !same_lib {
            self.show_notice(crate::i18n::t("已切换资料库，无法重试该标签修改").into());
            cx.notify();
            return;
        }
        let Some(failed) =
            take_failed_tag_batch(&mut self.navigation.failed_tag_batches, &library_root, batch_id)
        else {
            return;
        };
        self.notices
            .remove_card(&tag_batch_notice_key(&library_root, batch_id));
        let retry_entries: Vec<(ItemId, Vec<String>, Vec<String>)> = failed
            .entries
            .into_iter()
            .map(|(id, add, remove, _)| (id, add, remove))
            .collect();
        self.dispatch_tag_batch_with_kind(retry_entries, failed.is_undo, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sets(
        add: &[&str],
        remove: &[&str],
        create: &[&str],
    ) -> (HashSet<String>, HashSet<String>, Vec<String>) {
        (
            add.iter().map(|s| s.to_string()).collect(),
            remove.iter().map(|s| s.to_string()).collect(),
            create.iter().map(|s| s.to_string()).collect(),
        )
    }

    #[::core::prelude::v1::test]
    fn toggle_respects_base_all_some_none_and_never_emits_noop_ops() {
        // 基础全部已选：取消→移除覆盖；重新勾选→回到干净状态，不产生多余新增。
        let (mut a, mut r, mut c) = sets(&[], &[], &[]);
        toggle_staged_tag(&mut a, &mut r, &mut c, "work", true, true, false);
        assert!(a.is_empty() && r.contains("work"));
        toggle_staged_tag(&mut a, &mut r, &mut c, "work", false, true, false);
        assert!(a.is_empty() && r.is_empty());

        // 基础全部没有：勾选→新增；反选→完全撤销，不产生空移除。
        let (mut a, mut r, mut c) = sets(&[], &[], &[]);
        toggle_staged_tag(&mut a, &mut r, &mut c, "new", false, false, false);
        assert!(a.contains("new") && r.is_empty());
        toggle_staged_tag(&mut a, &mut r, &mut c, "new", true, false, false);
        assert!(a.is_empty() && r.is_empty());

        // 基础部分拥有：从部分→全选生成新增；再取消→全部取消生成移除；再勾选→恢复全选。
        let (mut a, mut r, mut c) = sets(&[], &[], &[]);
        toggle_staged_tag(&mut a, &mut r, &mut c, "mixed", false, false, true);
        assert!(a.contains("mixed") && r.is_empty());
        toggle_staged_tag(&mut a, &mut r, &mut c, "mixed", true, false, true);
        assert!(a.is_empty() && r.contains("mixed"));
        toggle_staged_tag(&mut a, &mut r, &mut c, "mixed", false, false, true);
        assert!(a.contains("mixed") && r.is_empty());
    }

    #[::core::prelude::v1::test]
    fn staged_create_tag_deselect_removes_pending_create() {
        let (mut a, mut r, mut c) = sets(&["brand-new"], &[], &["brand-new"]);
        toggle_staged_tag(&mut a, &mut r, &mut c, "brand-new", true, false, false);
        assert!(a.is_empty() && r.is_empty() && c.is_empty());
    }

    #[::core::prelude::v1::test]
    fn staged_ops_filter_against_current_tags_and_preserve_order() {
        let (a, r, _) = sets(
            &["already", "zeta", "alpha"],
            &["kept", "missing", "beta"],
            &[],
        );
        let base = vec![
            "already".to_string(),
            "kept".to_string(),
            "beta".to_string(),
        ];
        let (adds, removes) = staged_tag_ops(&a, &r, &base);
        assert_eq!(adds, vec!["alpha".to_string(), "zeta".to_string()]);
        assert_eq!(removes, vec!["beta".to_string(), "kept".to_string()]);
    }

    #[::core::prelude::v1::test]
    fn failure_queues_are_keyed_by_library_and_batch_without_overwrite() {
        let root_a = PathBuf::from("/lib/a");
        let root_b = PathBuf::from("/lib/b");
        let batch = |id: u64, root: &str, is_undo: bool| FailedTagBatch {
            batch_id: id,
            library_root: PathBuf::from(root),
            is_undo,
            entries: vec![(format!("item-{id}"), vec![], vec!["x".into()], "err".into())],
        };
        let mut failed = Vec::new();
        upsert_failed_tag_batch(&mut failed, batch(1, "/lib/a", false));
        upsert_failed_tag_batch(&mut failed, batch(2, "/lib/a", true));
        // 连续两批失败各自保留，不被覆盖；同库同批次才更新。
        assert_eq!(failed.len(), 2);
        assert_eq!(failed[0].batch_id, 1);
        assert_eq!(failed[1].batch_id, 2);
        upsert_failed_tag_batch(&mut failed, batch(1, "/lib/a", true));
        assert_eq!(failed.len(), 2);
        assert!(failed[0].is_undo);
        // 跨库即使批次号相同也隔离。
        upsert_failed_tag_batch(&mut failed, batch(1, "/lib/b", false));
        assert_eq!(failed.len(), 3);
        assert_ne!(
            tag_batch_notice_key(&root_a, 1),
            tag_batch_notice_key(&root_a, 2)
        );
        assert_ne!(
            tag_batch_notice_key(&root_a, 1),
            tag_batch_notice_key(&root_b, 1)
        );
        // 重试只取 (root,batch_id) 对应项。
        let taken = take_failed_tag_batch(&mut failed, &root_b, 1).expect("root b");
        assert_eq!(taken.library_root, root_b);
        assert!(take_failed_tag_batch(&mut failed, &root_b, 1).is_none());
        assert_eq!(failed.len(), 2);
        assert_ne!(
            external_tag_batch_notice_key(&root_a, 1),
            tag_batch_notice_key(&root_a, 1)
        );
    }

    #[::core::prelude::v1::test]
    fn external_failure_keeps_remaining_queue_and_partial_undo() {
        let remaining = external_remaining_ops(
            ("b".into(), false),
            vec![("c".into(), true), ("d".into(), false)],
        );
        assert_eq!(
            remaining.into_iter().collect::<Vec<_>>(),
            vec![
                ("b".to_string(), false),
                ("c".to_string(), true),
                ("d".to_string(), false)
            ]
        );
        // 部分成功只撤销已成功项；撤回批次失败不生成新撤销项。
        let ok = vec![("a".to_string(), false)];
        assert_eq!(external_partial_undo_ops(&ok, false), Some(ok.clone()));
        assert_eq!(external_partial_undo_ops(&ok, true), None);
        assert_eq!(external_partial_undo_ops(&[], false), None);
    }
}
