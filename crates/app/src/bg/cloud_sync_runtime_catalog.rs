//! `CancellableRemote` 的 `SyncRemote` 实现（含 catalog 能力透传）。
//!
//! 全部操作前后检查取消标记；catalog 方法必须转发到内层远端，否则桌面端
//! catalog 发布会落到 trait 默认实现而被误判为不支持（旧 Worker 才应跳过）。

use std::sync::atomic::Ordering;

use fullfold_core::sync::remote::{CatalogManifestRemote, CatalogPutOutcome};
use fullfold_core::sync::{
    Head, HeadRef, ObjectKey, RemoteError, SyncRemote,
};

use super::super::cloud_sync_cancellable::CancellableRemote;

impl SyncRemote for CancellableRemote {
    fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    fn is_paused(&self) -> bool {
        self.pause.load(Ordering::SeqCst)
    }

    fn test_connection(&self) -> Result<(), RemoteError> {
        self.run(|remote| remote.test_connection())
    }

    fn get_head(&self) -> Result<Option<HeadRef>, RemoteError> {
        self.run(|remote| remote.get_head())
    }

    fn put_head(&self, expected: Option<&HeadRef>, new: &Head) -> Result<HeadRef, RemoteError> {
        self.run(|remote| remote.put_head(expected, new))
    }

    fn object_exists(&self, key: &ObjectKey) -> Result<bool, RemoteError> {
        self.run(|remote| remote.object_exists(key))
    }

    fn get_object(&self, key: &ObjectKey) -> Result<Option<Vec<u8>>, RemoteError> {
        self.run(|remote| remote.get_object(key))
    }

    fn put_object(&self, key: &ObjectKey, bytes: &[u8]) -> Result<(), RemoteError> {
        self.run(|remote| remote.put_object(key, bytes))
    }

    fn delete_object(&self, key: &ObjectKey) -> Result<(), RemoteError> {
        self.run(|remote| remote.delete_object(key))
    }

    fn get_catalog_manifest(&self) -> Result<Option<CatalogManifestRemote>, RemoteError> {
        self.run(|remote| remote.get_catalog_manifest())
    }

    fn put_catalog_manifest(
        &self,
        manifest_bytes: &[u8],
        expected_etag: Option<&str>,
    ) -> Result<CatalogPutOutcome, RemoteError> {
        self.run(|remote| remote.put_catalog_manifest(manifest_bytes, expected_etag))
    }

    fn catalog_library_id(&self, local_library_id: &str) -> Result<String, RemoteError> {
        self.run(|remote| remote.catalog_library_id(local_library_id))
    }

    fn catalog_remote_fingerprint(&self) -> String {
        self.inner.catalog_remote_fingerprint()
    }
}
