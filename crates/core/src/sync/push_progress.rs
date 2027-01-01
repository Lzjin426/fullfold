//! 同步进度只观察已完成的工作，不参与写入或恢复判定。

use std::collections::{HashMap, HashSet};

use crate::api::{CloudSyncProgress, CloudSyncPushPhase, CloudSyncPushProgress};

use super::protocol::{AttachmentRef, ChangeBody, RemoteBatch};

pub(crate) struct PushObserver<'a> {
    notify: &'a mut dyn FnMut(CloudSyncProgress),
    completed_batches: usize,
    committed_items: usize,
    uploaded_bytes: u64,
}

impl<'a> PushObserver<'a> {
    pub(crate) fn new(notify: &'a mut dyn FnMut(CloudSyncProgress)) -> Self {
        Self {
            notify,
            completed_batches: 0,
            committed_items: 0,
            uploaded_bytes: 0,
        }
    }

    pub(crate) fn phase(&mut self, progress: CloudSyncProgress) {
        (self.notify)(progress);
    }

    pub(super) fn preparing(&mut self) {
        self.phase(CloudSyncProgress::PreparingPush {
            batch: self.completed_batches + 1,
        });
    }

    pub(super) fn start<'batch>(
        &self,
        batch: &'batch RemoteBatch,
        attachments: &[AttachmentRef],
    ) -> BatchProgress<'batch> {
        let mut items_by_attachment = HashMap::<_, Vec<_>>::new();
        let mut remaining_by_item = Vec::new();
        for change in &batch.changes {
            if matches!(
                change.body,
                ChangeBody::Library { .. } | ChangeBody::Purge { .. }
            ) {
                continue;
            }
            let hashes: HashSet<_> = change
                .body
                .changed_attachments()
                .iter()
                .map(|file| file.sha256.as_str())
                .collect();
            let item = remaining_by_item.len();
            remaining_by_item.push(hashes.len());
            for hash in hashes {
                items_by_attachment.entry(hash).or_default().push(item);
            }
        }
        let items_total = remaining_by_item.len();
        BatchProgress {
            items_by_attachment,
            remaining_by_item,
            snapshot: CloudSyncPushProgress {
                batch: self.completed_batches + 1,
                phase: CloudSyncPushPhase::Attachments,
                items_total,
                items_ready: 0,
                run_items_committed: self.committed_items,
                attachments_total: attachments.len(),
                attachments_ready: 0,
                attachment_bytes_total: attachments.iter().map(|file| file.bytes).sum(),
                attachment_bytes_ready: 0,
                attachment_bytes_uploaded: 0,
                run_attachment_bytes_uploaded: self.uploaded_bytes,
            },
        }
    }

    pub(super) fn publish(&mut self, batch: &BatchProgress<'_>, phase: CloudSyncPushPhase) {
        let mut snapshot = batch.snapshot;
        snapshot.phase = phase;
        if phase == CloudSyncPushPhase::Complete {
            snapshot.items_ready = snapshot.items_total;
            self.completed_batches += 1;
            self.committed_items += snapshot.items_total;
            self.uploaded_bytes = snapshot.run_attachment_bytes_uploaded;
            snapshot.run_items_committed = self.committed_items;
        }
        self.phase(CloudSyncProgress::Pushing(snapshot));
    }
}

pub(super) struct BatchProgress<'a> {
    items_by_attachment: HashMap<&'a str, Vec<usize>>,
    remaining_by_item: Vec<usize>,
    snapshot: CloudSyncPushProgress,
}

impl BatchProgress<'_> {
    pub(super) fn confirm_attachment(&mut self, attachment: &AttachmentRef, uploaded: bool) {
        self.snapshot.attachments_ready += 1;
        self.snapshot.attachment_bytes_ready += attachment.bytes;
        if uploaded {
            self.snapshot.attachment_bytes_uploaded += attachment.bytes;
            self.snapshot.run_attachment_bytes_uploaded += attachment.bytes;
        }
        for item in self
            .items_by_attachment
            .remove(attachment.sha256.as_str())
            .into_iter()
            .flatten()
        {
            self.remaining_by_item[item] -= 1;
            if self.remaining_by_item[item] == 0 {
                self.snapshot.items_ready += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::CloudSyncCatalogProgress;
    use crate::sync::protocol::{ChangeFields, SyncChange};

    fn attachment(hash: &str, bytes: u64) -> AttachmentRef {
        AttachmentRef {
            path: format!("files/{hash}"),
            sha256: hash.to_string(),
            bytes,
        }
    }

    fn create(id: &str, attachments: Vec<AttachmentRef>) -> SyncChange {
        SyncChange {
            change_id: format!("device-{id}"),
            item_id: id.to_string(),
            device_version: 1,
            body: ChangeBody::Create {
                item: serde_json::json!({}),
                attachments,
            },
        }
    }

    fn pushed(events: &[CloudSyncProgress]) -> Vec<CloudSyncPushProgress> {
        events
            .iter()
            .filter_map(|event| match event {
                CloudSyncProgress::Pushing(snapshot) => Some(*snapshot),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn progress_counts_items_attachments_and_uploaded_bytes_across_batches() {
        let (a, b, c, d) = (
            attachment("a", 100),
            attachment("b", 200),
            attachment("c", 300),
            attachment("d", 400),
        );
        let batch1 = RemoteBatch {
            protocol: 2,
            library_id: "lib".into(),
            device_id: "device".into(),
            seq: 1,
            changes: vec![
                create("item-a", vec![a.clone(), b.clone()]),
                create("item-b", vec![b.clone(), c.clone()]),
                SyncChange {
                    change_id: "device-lib".into(),
                    item_id: "__library__".into(),
                    device_version: 2,
                    body: ChangeBody::Library {
                        config: Default::default(),
                    },
                },
            ],
        };
        let events = std::cell::RefCell::new(Vec::new());
        {
            let mut sink = |event| events.borrow_mut().push(event);
            let mut observer = PushObserver::new(&mut sink);
            observer.preparing();
            let mut progress = observer.start(&batch1, &[a.clone(), b.clone(), c.clone()]);
            assert_eq!(
                (progress.snapshot.batch, progress.snapshot.items_total),
                (1, 2)
            );
            assert_eq!(
                (
                    progress.snapshot.attachments_total,
                    progress.snapshot.attachment_bytes_total,
                    progress.snapshot.attachment_bytes_ready,
                ),
                (3, 600, 0)
            );
            observer.publish(&progress, CloudSyncPushPhase::Attachments);
            progress.confirm_attachment(&a, true);
            observer.publish(&progress, CloudSyncPushPhase::Attachments);
            assert_eq!(progress.snapshot.items_ready, 0);
            progress.confirm_attachment(&b, false);
            observer.publish(&progress, CloudSyncPushPhase::Attachments);
            assert_eq!(progress.snapshot.items_ready, 1);
            assert_eq!(
                (
                    progress.snapshot.attachment_bytes_ready,
                    progress.snapshot.attachment_bytes_uploaded,
                ),
                (300, 100)
            );
            progress.confirm_attachment(&c, true);
            observer.publish(&progress, CloudSyncPushPhase::Attachments);
            assert_eq!(progress.snapshot.items_ready, 2);
            observer.publish(&progress, CloudSyncPushPhase::PublishingBatch);
            observer.publish(
                &progress,
                CloudSyncPushPhase::PublishingCatalog(Some(CloudSyncCatalogProgress {
                    attempt: 1,
                    written: 1,
                    total: 4,
                })),
            );
            observer.publish(&progress, CloudSyncPushPhase::Archiving);
            observer.publish(&progress, CloudSyncPushPhase::Complete);
            let complete = {
                let events = events.borrow();
                let Some(CloudSyncProgress::Pushing(complete)) = events.last() else {
                    panic!("Complete 应发出 Pushing 进度");
                };
                *complete
            };
            assert_eq!(complete.run_items_committed, 2);
            assert_eq!(complete.run_attachment_bytes_uploaded, 400);
            assert_eq!(complete.items_ready, 2);

            observer.preparing();
            let batch2 = RemoteBatch {
                protocol: 2,
                library_id: "lib".into(),
                device_id: "device".into(),
                seq: 2,
                changes: vec![create("item-c", vec![d.clone()])],
            };
            let mut progress = observer.start(&batch2, &[d.clone()]);
            assert_eq!(progress.snapshot.batch, 2);
            assert_eq!(progress.snapshot.run_items_committed, 2);
            assert_eq!(progress.snapshot.run_attachment_bytes_uploaded, 400);
            assert_eq!(progress.snapshot.attachment_bytes_ready, 0);
            progress.confirm_attachment(&d, true);
            observer.publish(&progress, CloudSyncPushPhase::Complete);
            let complete = {
                let events = events.borrow();
                let Some(CloudSyncProgress::Pushing(complete)) = events.last() else {
                    panic!("Complete 应发出 Pushing 进度");
                };
                *complete
            };
            assert_eq!(complete.run_items_committed, 3);
            assert_eq!(complete.run_attachment_bytes_uploaded, 800);
            assert_eq!(complete.items_ready, 1);
        }
        let events = events.into_inner();
        assert!(events.contains(&CloudSyncProgress::PreparingPush { batch: 1 }));
        assert!(events.contains(&CloudSyncProgress::PreparingPush { batch: 2 }));
        let steps = pushed(&events);
        assert_eq!(steps.iter().filter(|s| s.batch == 1).count(), 8);
        let batch1_steps: Vec<_> = steps.iter().filter(|s| s.batch == 1).collect();
        for pair in batch1_steps.windows(2) {
            assert!(pair[1].items_ready >= pair[0].items_ready);
            assert!(pair[1].attachments_ready >= pair[0].attachments_ready);
            assert!(pair[1].attachment_bytes_ready >= pair[0].attachment_bytes_ready);
            assert!(pair[1].attachment_bytes_uploaded >= pair[0].attachment_bytes_uploaded);
            assert!(
                pair[1].run_attachment_bytes_uploaded >= pair[0].run_attachment_bytes_uploaded
            );
        }
        let complete = steps.last().unwrap();
        assert_eq!(complete.phase, CloudSyncPushPhase::Complete);
        assert_eq!(complete.batch, 2);
    }

    #[test]
    fn metadata_and_library_changes_never_invent_attachment_or_byte_totals() {
        let batch = RemoteBatch {
            protocol: 2,
            library_id: "lib".into(),
            device_id: "device".into(),
            seq: 1,
            changes: vec![
                create("item-meta", Vec::new()),
                SyncChange {
                    change_id: "device-update".into(),
                    item_id: "item-meta".into(),
                    device_version: 2,
                    body: ChangeBody::Update {
                        fields: ChangeFields::default(),
                        base: Default::default(),
                        attachments: Vec::new(),
                    },
                },
                SyncChange {
                    change_id: "device-purge".into(),
                    item_id: "__purge__".into(),
                    device_version: 3,
                    body: ChangeBody::Purge {
                        operation_id: "device-purge".into(),
                        item_ids: Vec::new(),
                    },
                },
            ],
        };
        let events = std::cell::RefCell::new(Vec::new());
        {
            let mut sink = |event| events.borrow_mut().push(event);
            let mut observer = PushObserver::new(&mut sink);
            let progress = observer.start(&batch, &[]);
            assert_eq!(progress.snapshot.items_total, 2);
            assert_eq!(progress.snapshot.attachments_total, 0);
            assert_eq!(progress.snapshot.attachment_bytes_total, 0);
            assert_eq!(progress.snapshot.attachment_bytes_ready, 0);
            assert_eq!(progress.snapshot.items_ready, 0);
            observer.publish(&progress, CloudSyncPushPhase::Complete);
            let complete = {
                let events = events.borrow();
                let Some(CloudSyncProgress::Pushing(complete)) = events.last() else {
                    panic!("Complete 应发出 Pushing 进度");
                };
                *complete
            };
            assert_eq!(complete.items_ready, 2);
            assert_eq!(complete.attachment_bytes_uploaded, 0);
        }
        let steps = pushed(&events.into_inner());
        assert!(steps.iter().all(|step| {
            step.attachments_total == 0
                && step.attachment_bytes_total == 0
                && step.attachment_bytes_ready == 0
                && step.attachment_bytes_uploaded == 0
                && step.run_attachment_bytes_uploaded == 0
        }));
    }
}
