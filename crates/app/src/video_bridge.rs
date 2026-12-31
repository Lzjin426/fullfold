//! 本地桥视频捕获的 app 侧消费者（`VideoCaptureSink` 实装）。
//!
//! 桥的 HTTP 线程只做协议校验；`submit` 等待后台把条目真正写入图库与索引后才允许
//! 返回 `202 {job_id}`（封面下载有界，通常数秒内）。失败或超时会返回明确错误，
//! 桥据此回 503 让扩展保留离线队列重试；后台仍会执行并回推桌面端可见通知。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use fullfold_bridge::{
    BridgeStatus, VideoCaptureRequest, VideoCaptureSink, VideoSubmitOutcome,
};

use crate::bg::Job;

/// 等待后台完成登记落盘的上限：小于扩展请求超时（45s），避免请求已超时桥还在等。
pub(crate) const VIDEO_SUBMIT_WAIT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// 桥线程 → app 后台线程的视频入库消费者。
pub(crate) struct AppVideoSink {
    jobs: Sender<Job>,
    pending: Arc<AtomicUsize>,
    /// 桥共享的库状态：未开库时 submit 直接返回明确错误（扩展保留离线队列）。
    status: Arc<Mutex<BridgeStatus>>,
    /// 库根随桥句柄固定。同目录采用新库 ID 时，下一条请求读取更新后的 ID。
    library_root: PathBuf,
    counter: AtomicU64,
}

impl AppVideoSink {
    pub(crate) fn new(
        jobs: Sender<Job>,
        pending: Arc<AtomicUsize>,
        status: Arc<Mutex<BridgeStatus>>,
        library_root: PathBuf,
    ) -> Self {
        Self {
            jobs,
            pending,
            status,
            library_root,
            counter: AtomicU64::new(0),
        }
    }
}

/// 在请求入队时读取本桥的图库 ID，并与该桥固定的库根绑定。
pub(crate) fn bridge_library_stamp(status: &Mutex<BridgeStatus>, root: &Path) -> Option<String> {
    let status = status.lock().ok()?;
    Some(crate::bg::library_stamp_parts(status.library.as_deref()?, root))
}

/// 视频桥任务身份校验：请求必须携带非空且与当前后端一致的图库身份。
pub(crate) fn video_bridge_intake_library_matches(
    current_stamp: &str,
    request_stamp: &str,
) -> bool {
    !request_stamp.trim().is_empty() && current_stamp == request_stamp
}

impl VideoCaptureSink for AppVideoSink {
    fn submit(&self, request: VideoCaptureRequest) -> Result<VideoSubmitOutcome, String> {
        let Some(library_stamp) = bridge_library_stamp(&self.status, &self.library_root) else {
            return Err(crate::i18n::t("桌面端尚未打开图库").to_string());
        };
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis())
            .unwrap_or(0);
        let seq = self.counter.fetch_add(1, Ordering::Relaxed);
        let job_id = format!("vjob-{millis}-{seq}");
        // 需要登录态的平台（X / 微博 / 小红书 / B 站）：桥据此让扩展转交一次性会话。
        let need_session = request
            .platform
            .needs_session()
            .then(|| request.platform.tag().to_string());
        // 与 `Bg::forwarder` 相同的记账口径：入队即计数，转派给工作线程时自减。
        self.pending.fetch_add(1, Ordering::Relaxed);
        let (reply_tx, reply_rx) = std::sync::mpsc::sync_channel::<Result<(), String>>(1);
        if self
            .jobs
            .send(Job::VideoBridgeIntake {
                request,
                job_id: job_id.clone(),
                library_stamp,
                reply: reply_tx,
            })
            .is_err()
        {
            self.pending.fetch_sub(1, Ordering::Relaxed);
            return Err(crate::i18n::t("后台任务通道已关闭").to_string());
        }
        // 202 只能在条目已持久化后返回；失败/超时让扩展保留任务并在稍后重试。
        match reply_rx.recv_timeout(VIDEO_SUBMIT_WAIT_TIMEOUT) {
            Ok(Ok(())) => Ok(VideoSubmitOutcome {
                job_id,
                need_session,
            }),
            Ok(Err(reason)) if !reason.trim().is_empty() => Err(reason),
            Ok(Err(_)) => Err(crate::i18n::t("视频登记失败，请稍后重试").to_string()),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                Err(crate::i18n::t("视频登记耗时较长，扩展稍后会自动重试").to_string())
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                Err(crate::i18n::t("后台任务通道已关闭").to_string())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    const SAMPLE_LIBRARY_STAMP: &str = "lib-test|C:/example-library";

    fn request(platform: fullfold_bridge::VideoPlatform) -> VideoCaptureRequest {
        VideoCaptureRequest {
            page_url: "https://www.xiaohongshu.com/explore/abc".to_string(),
            media_url: None,
            title: "示例视频".to_string(),
            poster: None,
            platform,
            captured_at: "2026-12-13T10:00:00.000Z".to_string(),
            tags: Vec::new(),
            folders: Vec::new(),
            auto_download: false,
            private_url: None,
        }
    }

    fn open_status() -> Arc<Mutex<BridgeStatus>> {
        Arc::new(Mutex::new(BridgeStatus {
            library: Some("lib-test".to_string()),
            ..BridgeStatus::default()
        }))
    }

    #[test]
    fn desktop_sync_regression_adopted_library_is_used_by_existing_video_sink() {
        let (tx, rx) = channel();
        let status = open_status();
        let sink = AppVideoSink::new(
            tx,
            Arc::new(AtomicUsize::new(0)),
            status.clone(),
            PathBuf::from("C:/example-library"),
        );
        status.lock().unwrap().library = Some("lib-adopted".into());
        let worker = std::thread::spawn(move || {
            sink.submit(request(fullfold_bridge::VideoPlatform::X))
        });
        let Job::VideoBridgeIntake { library_stamp, reply, .. } =
            rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap()
        else {
            panic!("expected a video intake job");
        };
        reply.send(Ok(())).unwrap();
        worker.join().unwrap().unwrap();
        assert_eq!(library_stamp, "lib-adopted|C:/example-library");
    }

    #[test]
    fn submit_waits_for_persisted_reply_before_returning_receipt() {
        let (tx, rx) = channel();
        let pending = Arc::new(AtomicUsize::new(0));
        let sink = Arc::new(AppVideoSink::new(tx, pending.clone(), open_status(), PathBuf::from("C:/example-library")));
        let worker = {
            let sink = sink.clone();
            std::thread::spawn(move || sink.submit(request(fullfold_bridge::VideoPlatform::Xiaohongshu)))
        };
        let Job::VideoBridgeIntake {
            job_id,
            library_stamp,
            reply,
            ..
        } = rx.recv().expect("必须收到入队任务")
        else {
            panic!("视频桥只能入队 VideoBridgeIntake");
        };
        assert!(job_id.starts_with("vjob-"));
        assert_eq!(library_stamp, SAMPLE_LIBRARY_STAMP, "桥请求必须携带所属图库身份");
        assert_eq!(pending.load(Ordering::Relaxed), 1);
        reply.send(Ok(())).expect("回复落盘成功");
        let outcome = worker.join().unwrap().expect("落盘成功才返回回执");
        assert_eq!(outcome.job_id, job_id);
        assert_eq!(outcome.need_session.as_deref(), Some("xiaohongshu"));
    }

    #[test]
    fn submit_surfaces_background_failure_without_returning_202() {
        let (tx, rx) = channel();
        let pending = Arc::new(AtomicUsize::new(0));
        let sink = Arc::new(AppVideoSink::new(tx, pending.clone(), open_status(), PathBuf::from("C:/example-library")));
        let worker = {
            let sink = sink.clone();
            std::thread::spawn(move || sink.submit(request(fullfold_bridge::VideoPlatform::X)))
        };
        let Job::VideoBridgeIntake { reply, .. } = rx.recv().expect("必须收到入队任务") else {
            panic!("必须收到入队任务");
        };
        reply.send(Err("磁盘写入失败".into())).unwrap();
        let error = worker.join().unwrap().expect_err("后台失败不得返回成功回执");
        assert!(error.contains("磁盘写入失败"), "{error}");
    }

    #[test]
    fn submit_without_library_returns_explicit_error() {
        let (tx, _rx) = channel();
        let status = Arc::new(Mutex::new(BridgeStatus::default()));
        let sink = AppVideoSink::new(tx, Arc::new(AtomicUsize::new(0)), status, PathBuf::from("C:/example-library"));
        let error = sink
            .submit(request(fullfold_bridge::VideoPlatform::X))
            .expect_err("未开库必须明确报错，不能静默入队");
        assert!(error.contains("图库"), "{error}");
    }

    #[test]
    fn submit_reports_channel_failure_without_panicking() {
        let (tx, rx) = channel();
        drop(rx);
        let pending = Arc::new(AtomicUsize::new(0));
        let sink = AppVideoSink::new(tx, pending.clone(), open_status(), PathBuf::from("C:/example-library"));
        let error = sink
            .submit(request(fullfold_bridge::VideoPlatform::X))
            .expect_err("通道关闭必须报错而不是 panic");
        assert!(error.contains("通道"));
        assert_eq!(pending.load(Ordering::Relaxed), 0, "失败不能留下计数");
    }

    #[test]
    fn library_stamp_guard_rejects_empty_or_old_library_and_accepts_same() {
        assert!(video_bridge_intake_library_matches("lib-a|/tmp/a", "lib-a|/tmp/a"));
        assert!(!video_bridge_intake_library_matches("lib-b|/tmp/b", "lib-a|/tmp/a"));
        assert!(!video_bridge_intake_library_matches("lib-a|/tmp/a", ""));
        assert!(!video_bridge_intake_library_matches("lib-a|/tmp/a", "   "));
    }

    #[test]
    fn session_platforms_cover_all_supported_video_sites() {
        let (tx, rx) = channel();
        let sink = AppVideoSink::new(tx, Arc::new(AtomicUsize::new(0)), open_status(), PathBuf::from("C:/example-library"));
        let sink = Arc::new(sink);
        for (platform, expect) in [
            (fullfold_bridge::VideoPlatform::Xiaohongshu, Some("xiaohongshu")),
            (fullfold_bridge::VideoPlatform::X, Some("x")),
            (fullfold_bridge::VideoPlatform::Weibo, Some("weibo")),
            (fullfold_bridge::VideoPlatform::Bilibili, Some("bilibili")),
            (fullfold_bridge::VideoPlatform::Generic, None),
        ] {
            let worker = {
                let sink = sink.clone();
                std::thread::spawn(move || sink.submit(request(platform)))
            };
            let Job::VideoBridgeIntake { reply, .. } = rx.recv().expect("收到入队任务") else {
                panic!("必须收到入队任务");
            };
            reply.send(Ok(())).unwrap();
            let outcome = worker.join().unwrap().expect("入队应成功");
            assert_eq!(outcome.need_session.as_deref(), expect);
        }
    }
}
