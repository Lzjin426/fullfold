//! Apple PhotoKit / 视频封面独立后台工作池（非 wasm）。
//!
//! 主 `bg` 线程只处理轻量本地查询与剪藏；可能走 iCloud 网络的 PhotoKit 操作、全库枚举、
//! 视频转码/封面生成全部转到固定线程数的有界队列，绝不锁死全软件后台。

use super::*;
use std::collections::VecDeque;
use std::sync::atomic::AtomicUsize;
use std::sync::Condvar;

/// 独立 Apple 工作线程数上限（有界，不与主 bg 线程共用）。
pub(super) const APPLE_WORKER_THREADS: usize = 4;
/// 等待队列上限（有界，满时拒绝并返回失败，不无限堆积）。
pub(super) const APPLE_QUEUE_CAPACITY: usize = 96;

struct QueueState {
    jobs: VecDeque<Job>,
    shutdown: bool,
}

struct PoolInner {
    queue: Mutex<QueueState>,
    available: Condvar,
    tx: MsgSink,
    shared: Arc<Mutex<Option<SharedBackend>>>,
    pending: Arc<AtomicUsize>,
    capacity: usize,
    /// 权限核验专用单线程通道：不排在缩略图 / 预览 / 下载任务后面。
    check: std::sync::OnceLock<std::sync::mpsc::Sender<Job>>,
}

/// 有界 Apple 工作池；首次提交任务时才懒启动固定数量线程。
pub(super) struct ApplePool {
    inner: Arc<PoolInner>,
    started: std::sync::Once,
}

impl ApplePool {
    pub(super) fn new(
        tx: MsgSink,
        shared: Arc<Mutex<Option<SharedBackend>>>,
        pending: Arc<AtomicUsize>,
    ) -> Self {
        Self {
            inner: Arc::new(PoolInner {
                queue: Mutex::new(QueueState {
                    jobs: VecDeque::new(),
                    shutdown: false,
                }),
                available: Condvar::new(),
                tx,
                shared,
                pending,
                capacity: APPLE_QUEUE_CAPACITY,
                check: std::sync::OnceLock::new(),
            }),
            started: std::sync::Once::new(),
        }
    }

    fn ensure_started(&self) {
        let inner = self.inner.clone();
        self.started.call_once(move || spawn_workers(inner));
    }

    /// 提交一个 Apple 后台任务；队列满时立即回退失败消息并结算 pending。
    pub(super) fn submit(&self, job: Job) {
        self.ensure_started();
        // 权限核验必须快速返回：走独立单线程，不被 4 个工作线程上的阻塞 PhotoKit 请求拖住。
        let job = if matches!(&job, Job::ApplePhotosCheck { .. }) {
            match self.inner.check.get().map(|tx| tx.send(job)) {
                Some(Ok(())) => return,
                Some(Err(err)) => err.0,
                None => return,
            }
        } else {
            job
        };
        let mut queue = match self.inner.queue.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        if queue.jobs.len() >= self.inner.capacity {
            drop(queue);
            reject_job(&self.inner.tx, job);
            self.inner.pending.fetch_sub(1, Ordering::Relaxed);
            return;
        }
        queue.jobs.push_back(job);
        drop(queue);
        self.inner.available.notify_one();
    }
}

fn spawn_workers(inner: Arc<PoolInner>) {
    // 独立的权限核验线程：只处理轻量授权状态 / Limited 已见集合核对。
    let (check_tx, check_rx) = std::sync::mpsc::channel::<Job>();
    if inner.check.set(check_tx).is_ok() {
        let check_inner = inner.clone();
        let _ = std::thread::Builder::new()
            .name("fullfold-apple-check".into())
            .spawn(move || {
                while let Ok(job) = check_rx.recv() {
                    let tx = check_inner.tx.clone();
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        super::apple_ops::run_job(&tx, None, job);
                    }));
                    check_inner.pending.fetch_sub(1, Ordering::Relaxed);
                }
            });
    }
    for index in 0..APPLE_WORKER_THREADS {
        let inner = inner.clone();
        let spawned = std::thread::Builder::new()
            .name(format!("fullfold-apple-{index}"))
            .spawn(move || loop {
                let job = {
                    let mut queue = match inner.queue.lock() {
                        Ok(guard) => guard,
                        Err(poisoned) => poisoned.into_inner(),
                    };
                    loop {
                        if let Some(job) = queue.jobs.pop_front() {
                            break job;
                        }
                        if queue.shutdown {
                            return;
                        }
                        queue = match inner.available.wait(queue) {
                            Ok(guard) => guard,
                            Err(poisoned) => poisoned.into_inner(),
                        };
                    }
                };
                let backend = inner
                    .shared
                    .lock()
                    .ok()
                    .and_then(|guard| guard.clone());
                let tx = inner.tx.clone();
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    super::apple_ops::run_job(&tx, backend.as_ref(), job);
                }));
                inner.pending.fetch_sub(1, Ordering::Relaxed);
            });
        if spawned.is_err() {
            // 线程创建失败属于极端环境错误：交给主 bg 的后续任务不受影响。
            let _ = index;
        }
    }
}

/// 哪些任务必须离开主 `bg` 线程：所有可能阻塞等待 PhotoKit / 视频探测的任务。
pub(super) fn should_offload(job: &Job) -> bool {
    match job {
        Job::ApplePhotosRequestPermission
        | Job::ApplePhotosCheck { .. }
        | Job::ApplePhotosAlbums { .. }
        | Job::ApplePhotosAutoThumb { .. }
        | Job::ApplePhotosPreview { .. }
        | Job::ApplePhotosVideoPrepare { .. }
        | Job::ApplePhotosLiveVideo { .. }
        | Job::ApplePhotosImport { .. } => true,
        Job::QuietGalleryScan { kind, .. } | Job::ExternalRepoCountScan { kind, .. } => {
            *kind == fullfold_core::config::settings::ExternalRepoKind::ApplePhotos
        }
        // 所有缩略图（含普通本地文件）都走独立工作池，不排在主后台扫描之后。
        Job::QuietThumb { .. } => true,
        _ => false,
    }
}

fn reject_job(tx: &MsgSink, job: Job) {
    let busy = crate::i18n::t("后台任务过多，请稍后重试").to_string();
    match job {
        Job::ApplePhotosCheck { repo_id, generation, epoch, .. } => {
            let _ = tx.send(Msg::ApplePhotosChecked { repo_id, generation, epoch, result: None });
        }
        Job::ApplePhotosAlbums { repo_id, generation, epoch, .. } => {
            let _ = tx.send(Msg::ApplePhotosAlbums { repo_id, generation, epoch, result: Err(busy) });
        }
        Job::ApplePhotosRequestPermission => {
            let _ = tx.send(Msg::ApplePhotosStatus(
                crate::platform::apple_photos::authorization_status(),
            ));
        }
        Job::QuietGalleryScan {
            repo_id, generation, ..
        } => {
            let _ = tx.send(Msg::QuietGalleryScanned {
                repo_id,
                generation,
                result: Err(busy),
            });
        }
        Job::ExternalRepoCountScan { repo_id, apple_stamp, .. } => {
            let _ = tx.send(Msg::ExternalRepoCountScanned {
                repo_id,
                apple_stamp,
                result: Ok(None),
            });
        }
        Job::QuietThumb {
            source,
            px,
            generation,
            ..
        } => {
            // 队列满属于暂时拥塞：返回可重试的 busy 分类，避免缩略图缓存被永久标失败。
            let _ = tx.send(Msg::QuietThumb {
                source,
                px,
                generation,
                path: Err(crate::platform::apple_photos::encode_busy_error(&busy)),
            });
        }
        Job::ApplePhotosAutoThumb {
            local_id, px, generation, ..
        } => {
            let _ = tx.send(Msg::ApplePhotosAutoThumb {
                local_id,
                px,
                generation,
                result: AppleFetchOutcome::Busy(busy),
            });
        }
        Job::ApplePhotosPreview {
            local_id, generation, ..
        } => {
            let _ = tx.send(Msg::ApplePhotosPreview {
                local_id,
                generation,
                result: AppleFetchOutcome::Failed(busy),
            });
        }
        Job::ApplePhotosVideoPrepare {
            local_id, generation, ..
        } => {
            let _ = tx.send(Msg::ApplePhotosVideoPrepared {
                local_id,
                generation,
                result: AppleFetchOutcome::Failed(busy),
            });
        }
        Job::ApplePhotosLiveVideo {
            local_id, generation, ..
        } => {
            let _ = tx.send(Msg::ApplePhotosLiveVideoPrepared {
                local_id,
                generation,
                result: AppleFetchOutcome::Failed(busy),
            });
        }
        Job::ApplePhotosImport { .. } => {
            let _ = tx.send(Msg::ImportDone(Err(busy)));
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cancel() -> Arc<AtomicBool> {
        Arc::new(AtomicBool::new(false))
    }

    #[test]
    fn apple_network_and_photo_jobs_run_on_dedicated_worker() {
        assert!(should_offload(&Job::ApplePhotosRequestPermission));
        assert!(should_offload(&Job::ApplePhotosCheck {
            repo_id: "apple".into(),
            generation: 1,
            epoch: 1,
            previous: fullfold_core::apple_photos::PhotoPermission::Authorized,
            limited_ids: None,
        }));
        assert!(should_offload(&Job::ApplePhotosAutoThumb {
            local_id: "A/L0/1".into(),
            px: 512,
            generation: 1,
            cancel: cancel(),
        }));
        assert!(should_offload(&Job::ApplePhotosPreview {
            local_id: "A/L0/1".into(),
            width: 512,
            height: 512,
            dest: PathBuf::from("/tmp/p.jpg"),
            generation: 1,
            cancel: cancel(),
        }));
        assert!(should_offload(&Job::ApplePhotosVideoPrepare {
            local_id: "A/L0/2".into(),
            filename: "clip.mov".into(),
            dest: PathBuf::from("/tmp/v.mov"),
            generation: 1,
            cancel: cancel(),
        }));
        assert!(should_offload(&Job::QuietGalleryScan {
            repo_id: "apple".into(),
            generation: 1,
            root: PathBuf::from("apple-photos://library"),
            cache: PathBuf::from("/tmp/cache.json"),
            kind: fullfold_core::config::settings::ExternalRepoKind::ApplePhotos,
            force_reload: false,
            cancel: cancel(),
        }));
        assert!(should_offload(&Job::QuietThumb {
            source: PathBuf::from("apple-photo://A/L0/1"),
            px: 512,
            cache_root: PathBuf::from("/tmp/cache"),
            generation: 1,
            cancel: cancel(),
        }));
        assert!(should_offload(&Job::QuietThumb {
            source: PathBuf::from("/tmp/external/clip.mp4"),
            px: 512,
            cache_root: PathBuf::from("/tmp/cache"),
            generation: 1,
            cancel: cancel(),
        }));
        // 普通本地查询仍留在主 bg 线程；普通图片缩略图也分流，避免被主后台扫描堵住。
        assert!(!should_offload(&Job::Counts(None)));
        assert!(should_offload(&Job::QuietThumb {
            source: PathBuf::from("/tmp/quiet/a.png"),
            px: 512,
            cache_root: PathBuf::from("/tmp/cache"),
            generation: 1,
            cancel: cancel(),
        }));
    }

    #[test]
    fn queue_full_quiet_thumb_rejects_with_retryable_canceled_sentinel() {
        let (msgs_tx, msgs_rx) = async_channel::unbounded();
        let (wake_tx, _wake_rx) = async_channel::unbounded();
        let tx = MsgSink {
            msgs: msgs_tx,
            wake: wake_tx,
        };
        reject_job(
            &tx,
            Job::QuietThumb {
                source: PathBuf::from("apple-photo://A/L0/1"),
                px: 512,
                cache_root: PathBuf::from("/tmp/cache"),
                generation: 9,
                cancel: cancel(),
            },
        );
        match msgs_rx.recv_blocking().unwrap() {
            Msg::QuietThumb {
                generation, path, ..
            } => {
                assert_eq!(generation, 9);
                assert_eq!(
                    path,
                    Err(crate::platform::apple_photos::encode_busy_error(&crate::i18n::t("后台任务过多，请稍后重试").to_string())),
                    "队列满应返回可重试 busy 分类而不是永久失败"
                );
            }
            _ => panic!("必须回发 QuietThumb 消息"),
        }
    }
}
