//! 可中断的远端适配器：取消令牌（切库/断开/退出）与暂停令牌（安全边界续传）相互独立。

#![cfg(not(target_family = "wasm"))]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use fullfold_core::sync::{RemoteError, RemoteErrorKind, SyncRemote};

fn cancelled_remote_error() -> RemoteError {
    RemoteError::new(RemoteErrorKind::Cancelled)
}

/// 每次操作前后检查取消标记；一旦取消立即返回 [`RemoteErrorKind::Cancelled`]，
/// 不改变正常远端错误语义。暂停只经 [`SyncRemote::is_paused`] 暴露给引擎边界检查。
pub(super) struct CancellableRemote {
    pub(super) inner: Box<dyn SyncRemote>,
    pub(super) cancel: Arc<AtomicBool>,
    pub(super) pause: Arc<AtomicBool>,
}

impl CancellableRemote {
    fn check(&self) -> Result<(), RemoteError> {
        if self.cancel.load(Ordering::SeqCst) {
            Err(cancelled_remote_error())
        } else {
            Ok(())
        }
    }

    pub(super) fn run<T>(
        &self,
        op: impl FnOnce(&dyn SyncRemote) -> Result<T, RemoteError>,
    ) -> Result<T, RemoteError> {
        self.check()?;
        let result = op(self.inner.as_ref());
        if self.cancel.load(Ordering::SeqCst) {
            return Err(cancelled_remote_error());
        }
        result
    }
}

/// 为远端套上取消/暂停检查适配器（两个令牌相互独立）。
pub(super) fn wrap_cancellable(
    inner: Box<dyn SyncRemote>,
    cancel: Arc<AtomicBool>,
    pause: Arc<AtomicBool>,
) -> Box<dyn SyncRemote> {
    Box::new(CancellableRemote { inner, cancel, pause })
}
