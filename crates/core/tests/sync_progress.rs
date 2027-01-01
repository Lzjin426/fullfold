//! 隔离多条目同步进度回归：失败/续传只计已确认工作，不产生假进度。
use std::cell::Cell;
use std::io::Cursor;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use fullfold_core::sync::{
    BoundedObject, ConditionalPut, LocalDirStorage, SyncStorage, VersionedBytes,
};
use fullfold_core::{
    Backend, CloudSyncAction, CloudSyncProgress, CloudSyncPushPhase, CloudSyncPushProgress,
    CoreError, Fullfold, ImportSource, Patch, Result,
};

struct MeasuredStorage {
    inner: LocalDirStorage,
    latency: Duration,
    attachment_puts: Cell<usize>,
    fail_attachment_at: Option<usize>,
    catalog_conflicts: Cell<usize>,
}

impl MeasuredStorage {
    fn new(root: &std::path::Path, delay_ms: u64) -> Self {
        Self {
            inner: LocalDirStorage::new(root.join("remote")),
            latency: Duration::from_millis(delay_ms),
            attachment_puts: Cell::new(0),
            fail_attachment_at: None,
            catalog_conflicts: Cell::new(0),
        }
    }

    fn measured<T>(&self, call: impl FnOnce() -> Result<T>) -> Result<T> {
        if !self.latency.is_zero() {
            std::thread::sleep(self.latency);
        }
        call()
    }
}

impl SyncStorage for MeasuredStorage {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        self.measured(|| self.inner.get(key))
    }

    fn get_bounded(&self, key: &str, max_bytes: u64) -> Result<BoundedObject> {
        self.measured(|| self.inner.get_bounded(key, max_bytes))
    }

    fn put(&self, key: &str, bytes: &[u8]) -> Result<()> {
        if key.starts_with("attachments/") {
            let attempt = self.attachment_puts.get() + 1;
            self.attachment_puts.set(attempt);
            if self.fail_attachment_at == Some(attempt) {
                return Err(CoreError::Io(std::io::Error::other(
                    "injected attachment write error",
                )));
            }
        }
        self.measured(|| self.inner.put(key, bytes))
    }

    fn list(&self, prefix: &str) -> Result<Vec<String>> {
        self.measured(|| self.inner.list(prefix))
    }

    fn get_with_version(&self, key: &str) -> Result<Option<VersionedBytes>> {
        self.measured(|| self.inner.get_with_version(key))
    }

    fn put_if_version(
        &self,
        key: &str,
        bytes: &[u8],
        expected_version: Option<&str>,
    ) -> Result<ConditionalPut> {
        if key.starts_with("catalog/") && self.catalog_conflicts.get() > 0 {
            self.catalog_conflicts.set(self.catalog_conflicts.get() - 1);
            return Ok(ConditionalPut::Conflict);
        }
        self.measured(|| self.inner.put_if_version(key, bytes, expected_version))
    }
}

fn library_with_images(root: &std::path::Path, count: u8) -> (Fullfold, Vec<String>) {
    let lib = Fullfold::open_with_sync_install_id(&root.join("lib"), "progress-test").unwrap();
    let sources = (0..count)
        .map(|index| {
            let image = image::RgbImage::from_fn(64, 64, |x, y| {
                image::Rgb([
                    (x as u8).wrapping_add(index),
                    (y as u8).wrapping_mul(index),
                    (x as u8).wrapping_mul(y as u8),
                ])
            });
            let mut bytes = Cursor::new(Vec::new());
            image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
            ImportSource::Bytes {
                bytes: bytes.into_inner(),
                filename: format!("photo-{index:03}.png"),
            }
        })
        .collect();
    let imported = lib.import(sources, &mut |_| {}).unwrap();
    assert_eq!(imported.imported_ids.len(), usize::from(count));
    (lib, imported.imported_ids)
}

fn snapshots(events: &[CloudSyncProgress]) -> impl Iterator<Item = CloudSyncPushProgress> + '_ {
    events.iter().filter_map(|event| match *event {
        CloudSyncProgress::Pushing(snapshot) => Some(snapshot),
        _ => None,
    })
}

#[test]
fn upload_failure_and_resume_count_only_confirmed_work() {
    let tmp = tempfile::tempdir().unwrap();
    let (lib, ids) = library_with_images(tmp.path(), 4);
    let bytes_total: u64 = ids
        .iter()
        .map(|id| {
            std::fs::metadata(lib.original_path(id).unwrap())
                .unwrap()
                .len()
        })
        .sum();
    let mut store = MeasuredStorage::new(tmp.path(), 1);
    store.fail_attachment_at = Some(2);
    let cancel = AtomicBool::new(false);
    let mut events = Vec::new();
    let error = lib
        .cloud_sync_run_with_storage(&store, CloudSyncAction::Create, &cancel, &mut |event| {
            events.push(event)
        })
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("injected attachment write error")
    );
    let failed = snapshots(&events).last().unwrap();
    assert_eq!(failed.phase, CloudSyncPushPhase::Attachments);
    assert_eq!((failed.attachments_ready, failed.attachments_total), (1, 4));
    assert_eq!((failed.items_ready, failed.items_total), (1, 4));
    assert_eq!(failed.run_items_committed, 0);
    assert_eq!(failed.attachment_bytes_total, bytes_total);
    assert_eq!(
        failed.attachment_bytes_ready,
        failed.attachment_bytes_uploaded
    );
    assert_eq!(lib.sync_status().unwrap().inflight_seq, Some(1));

    events.clear();
    store.catalog_conflicts.set(1);
    let summary = lib
        .cloud_sync_run_with_storage(&store, CloudSyncAction::SyncNow, &cancel, &mut |event| {
            events.push(event)
        })
        .unwrap();
    assert_eq!(summary.pushed_changes, 4);
    assert_eq!(summary.uploaded_attachments, 3);
    assert_eq!(summary.status.inflight_seq, None);
    assert!(events.contains(&CloudSyncProgress::PreparingPush { batch: 1 }));
    assert_eq!(
        events.last(),
        Some(&CloudSyncProgress::CheckingStatus),
        "成功收尾必须发出最终检查状态"
    );
    let steps: Vec<_> = snapshots(&events).collect();
    let transfers: Vec<_> = steps
        .iter()
        .filter(|p| p.phase == CloudSyncPushPhase::Attachments)
        .collect();
    assert_eq!(transfers.len(), 5);
    assert_eq!(transfers[0].attachment_bytes_ready, 0);
    assert_eq!(
        transfers[1].attachment_bytes_ready,
        failed.attachment_bytes_ready
    );
    assert_eq!(transfers[1].attachment_bytes_uploaded, 0);
    for (index, step) in transfers.iter().enumerate() {
        assert_eq!(step.batch, 1);
        assert_eq!(step.items_ready, index);
        assert_eq!(step.attachments_ready, index);
        assert_eq!(step.attachment_bytes_total, bytes_total);
        assert_eq!(step.run_items_committed, 0);
        assert_eq!(
            step.run_attachment_bytes_uploaded,
            step.attachment_bytes_uploaded
        );
    }
    assert!(transfers.windows(2).all(|pair| {
        pair[0].attachment_bytes_ready < pair[1].attachment_bytes_ready
            && pair[0].attachment_bytes_uploaded <= pair[1].attachment_bytes_uploaded
    }));
    let catalog: Vec<_> = steps
        .iter()
        .filter_map(|p| match p.phase {
            CloudSyncPushPhase::PublishingCatalog(Some(counts)) => Some(counts),
            _ => None,
        })
        .collect();
    assert!(catalog.iter().any(|p| p.attempt == 1 && p.written == 0));
    assert!(
        catalog
            .iter()
            .all(|p| p.attempt != 1 || p.written < p.total)
    );
    assert!(catalog.iter().any(|p| p.attempt == 2 && p.written == 0));
    let catalog_committed = catalog.last().unwrap();
    assert_eq!(catalog_committed.attempt, 2);
    assert_eq!(catalog_committed.written, catalog_committed.total);
    let complete = steps.last().unwrap();
    assert_eq!(complete.phase, CloudSyncPushPhase::Complete);
    assert_eq!(complete.run_items_committed, 4);
    assert_eq!(complete.attachment_bytes_ready, bytes_total);
    assert_eq!(
        complete.attachment_bytes_uploaded,
        bytes_total - failed.attachment_bytes_uploaded
    );
    assert!(steps.iter().any(|p| p.phase == CloudSyncPushPhase::Archiving));
}

#[test]
fn metadata_only_push_commits_items_without_uploading_attachments() {
    let tmp = tempfile::tempdir().unwrap();
    let (lib, ids) = library_with_images(tmp.path(), 1);
    let store = MeasuredStorage::new(tmp.path(), 0);
    let cancel = AtomicBool::new(false);
    lib.cloud_sync_run_with_storage(&store, CloudSyncAction::Create, &cancel, &mut |_| {})
        .unwrap();
    lib.patch(
        &ids[0],
        &Patch {
            title: Some("renamed".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let mut events = Vec::new();
    lib.cloud_sync_run_with_storage(&store, CloudSyncAction::SyncNow, &cancel, &mut |event| {
        events.push(event)
    })
    .unwrap();
    let steps: Vec<_> = snapshots(&events).collect();
    for step in &steps {
        assert_eq!(step.items_total, 1);
        assert_eq!(step.attachments_total, 0);
        assert_eq!(step.attachment_bytes_total, 0);
        assert_eq!(step.run_attachment_bytes_uploaded, 0);
        assert_eq!(
            step.items_ready,
            usize::from(step.phase == CloudSyncPushPhase::Complete)
        );
    }
    assert_eq!(steps.last().unwrap().run_items_committed, 1);
}
