//! 后台标签批次写入：逐条回读现行标签后写入最小差集并分别回报成功/失败。

use super::*;

impl Worker {
    pub(super) fn run_patch_tag_batch(
        &mut self,
        batch_id: u64,
        library_root: PathBuf,
        entries: Vec<(ItemId, Vec<String>, Vec<String>)>,
    ) {
        let mut succeeded = Vec::new();
        let mut failed = Vec::new();
        match &self.backend {
            None => {
                let msg: String = crate::i18n::t("尚未打开储存库").into();
                for (id, add, remove) in entries {
                    failed.push((id, add, remove, msg.clone()));
                }
            }
            Some(b) if b.info().root != library_root => {
                let msg: String = crate::i18n::t("已切换资料库，取消标签写入").into();
                for (id, add, remove) in entries {
                    failed.push((id, add, remove, msg.clone()));
                }
            }
            Some(b) => {
                for (id, add, remove) in entries {
                    match b.item(&id) {
                        Err(e) => failed.push((id, add, remove, err(e))),
                        Ok(cur) => {
                            let real_add: Vec<String> = add
                                .iter()
                                .filter(|t| !cur.tags.contains(t))
                                .cloned()
                                .collect();
                            let real_remove: Vec<String> = remove
                                .iter()
                                .filter(|t| cur.tags.contains(t))
                                .cloned()
                                .collect();
                            if real_add.is_empty() && real_remove.is_empty() {
                                continue;
                            }
                            let patch = Patch {
                                add_tags: real_add.clone(),
                                remove_tags: real_remove.clone(),
                                ..Default::default()
                            };
                            match b.patch(&id, &patch) {
                                Ok(_) => succeeded.push((id, real_add, real_remove)),
                                Err(e) => failed.push((id, add, remove, err(e))),
                            }
                        }
                    }
                }
            }
        }
        let _ = self.tx.send(Msg::TagBatchDone {
            batch_id,
            library_root,
            succeeded,
            failed,
        });
    }
}
