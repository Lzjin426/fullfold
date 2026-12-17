//! 本地桥视频捕获的 app 侧消费者（`VideoCaptureSink` 实装）。
//!
//! 桥的 HTTP 线程只做协议校验：`submit` 必须立刻返回 `202 {job_id}` 语义，
//! 绝不等待联网（封面下载可能耗时数秒）。真正的入库走 `bg` 任务通道：
//! 后台按「秒存封面 → 创建剪藏栏视频条目」执行；失败会回推桌面端可见通知。

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use fullfold_bridge::{
    BridgeStatus, VideoCaptureRequest, VideoCaptureSink, VideoSubmitOutcome,
};

use crate::bg::Job;

/// 桥线程 → app 后台线程的视频入库消费者。
pub(crate) struct AppVideoSink {
    jobs: Sender<Job>,
    pending: Arc<AtomicUsize>,
    /// 桥共享的库状态：未开库时 submit 直接返回明确错误（扩展保留离线队列）。
    status: Arc<Mutex<BridgeStatus>>,
    counter: AtomicU64,
}

impl AppVideoSink {
    pub(crate) fn new(
        jobs: Sender<Job>,
        pending: Arc<AtomicUsize>,
        status: Arc<Mutex<BridgeStatus>>,
    ) -> Self {
        Self {
            jobs,
            pending,
            status,
            counter: AtomicU64::new(0),
        }
    }
}

impl VideoCaptureSink for AppVideoSink {
    fn submit(&self, request: VideoCaptureRequest) -> Result<VideoSubmitOutcome, String> {
        if self
            .status
            .lock()
            .map(|status| status.library.is_none())
            .unwrap_or(true)
        {
            return Err(crate::i18n::t("桌面端尚未打开图库").to_string());
        }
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
        if self
            .jobs
            .send(Job::VideoBridgeIntake {
                request,
                job_id: job_id.clone(),
            })
            .is_err()
        {
            self.pending.fetch_sub(1, Ordering::Relaxed);
            return Err(crate::i18n::t("后台任务通道已关闭").to_string());
        }
        Ok(VideoSubmitOutcome {
            job_id,
            need_session,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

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
        }
    }

    fn open_status() -> Arc<Mutex<BridgeStatus>> {
        Arc::new(Mutex::new(BridgeStatus {
            library: Some("lib-test".to_string()),
            ..BridgeStatus::default()
        }))
    }

    #[test]
    fn submit_enqueues_job_and_returns_receipt() {
        let (tx, rx) = channel();
        let pending = Arc::new(AtomicUsize::new(0));
        let sink = AppVideoSink::new(tx, pending.clone(), open_status());
        let outcome = sink
            .submit(request(fullfold_bridge::VideoPlatform::Xiaohongshu))
            .expect("入队应成功");
        assert!(outcome.job_id.starts_with("vjob-"));
        assert_eq!(outcome.need_session.as_deref(), Some("xiaohongshu"));
        assert_eq!(pending.load(Ordering::Relaxed), 1);
        match rx.recv().expect("必须收到入队任务") {
            Job::VideoBridgeIntake { job_id, .. } => assert_eq!(job_id, outcome.job_id),
            _ => panic!("视频桥只能入队 VideoBridgeIntake"),
        }
    }

    #[test]
    fn submit_without_library_returns_explicit_error() {
        let (tx, _rx) = channel();
        let status = Arc::new(Mutex::new(BridgeStatus::default()));
        let sink = AppVideoSink::new(tx, Arc::new(AtomicUsize::new(0)), status);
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
        let sink = AppVideoSink::new(tx, pending.clone(), open_status());
        let error = sink
            .submit(request(fullfold_bridge::VideoPlatform::X))
            .expect_err("通道关闭必须报错而不是 panic");
        assert!(error.contains("通道"));
        assert_eq!(pending.load(Ordering::Relaxed), 0, "失败不能留下计数");
    }

    #[test]
    fn session_platforms_cover_all_supported_video_sites() {
        let (tx, rx) = channel();
        let sink = AppVideoSink::new(tx, Arc::new(AtomicUsize::new(0)), open_status());
        for (platform, expect) in [
            (fullfold_bridge::VideoPlatform::Xiaohongshu, Some("xiaohongshu")),
            (fullfold_bridge::VideoPlatform::X, Some("x")),
            (fullfold_bridge::VideoPlatform::Weibo, Some("weibo")),
            (fullfold_bridge::VideoPlatform::Bilibili, Some("bilibili")),
            (fullfold_bridge::VideoPlatform::Generic, None),
        ] {
            let outcome = sink.submit(request(platform)).expect("入队应成功");
            assert_eq!(outcome.need_session.as_deref(), expect);
            let _ = rx.try_recv();
        }
    }
}
