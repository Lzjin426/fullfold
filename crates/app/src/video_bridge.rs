//! 本地桥视频捕获的 app 侧消费者（`VideoCaptureSink` 实装）。
//!
//! 桥的 HTTP 线程只做协议校验：`submit` 必须立刻返回 `202 {job_id}` 语义，
//! 绝不等待联网（封面下载可能耗时数秒）。真正的入库走 `bg` 任务通道：
//! 后台按「秒存封面 → 创建剪藏栏视频条目」执行，失败只写日志，不上抛桥请求。

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use fullfold_bridge::{VideoCaptureRequest, VideoCaptureSink, VideoPlatform, VideoSubmitOutcome};

use crate::bg::Job;

/// 桥线程 → app 后台线程的视频入库消费者。
pub(crate) struct AppVideoSink {
    jobs: Sender<Job>,
    pending: Arc<AtomicUsize>,
    counter: AtomicU64,
}

impl AppVideoSink {
    pub(crate) fn new(jobs: Sender<Job>, pending: Arc<AtomicUsize>) -> Self {
        Self {
            jobs,
            pending,
            counter: AtomicU64::new(0),
        }
    }
}

impl VideoCaptureSink for AppVideoSink {
    fn submit(&self, request: VideoCaptureRequest) -> Result<VideoSubmitOutcome, String> {
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis())
            .unwrap_or(0);
        let seq = self.counter.fetch_add(1, Ordering::Relaxed);
        let job_id = format!("vjob-{millis}-{seq}");
        // 小红书下载需要登录态：桥据此让扩展转交一次性会话。
        let need_session = matches!(request.platform, VideoPlatform::Xiaohongshu)
            .then(|| fullfold_core::sites::VIDEO_SESSION_PLATFORM.to_string());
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
            return Err("后台任务通道已关闭".to_string());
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

    fn request(platform: VideoPlatform) -> VideoCaptureRequest {
        VideoCaptureRequest {
            page_url: "https://www.xiaohongshu.com/explore/abc".to_string(),
            media_url: None,
            title: "示例视频".to_string(),
            poster: None,
            platform,
            captured_at: "2026-12-13T10:00:00.000Z".to_string(),
        }
    }

    #[test]
    fn submit_enqueues_job_and_returns_receipt() {
        let (tx, rx) = channel();
        let pending = Arc::new(AtomicUsize::new(0));
        let sink = AppVideoSink::new(tx, pending.clone());
        let outcome = sink
            .submit(request(VideoPlatform::Xiaohongshu))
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
    fn submit_reports_channel_failure_without_panicking() {
        let (tx, rx) = channel();
        drop(rx);
        let pending = Arc::new(AtomicUsize::new(0));
        let sink = AppVideoSink::new(tx, pending.clone());
        let error = sink
            .submit(request(VideoPlatform::X))
            .expect_err("通道关闭必须报错而不是 panic");
        assert!(error.contains("通道"));
        assert_eq!(pending.load(Ordering::Relaxed), 0, "失败不能留下计数");
    }

    #[test]
    fn only_xiaohongshu_requests_need_session() {
        let (tx, rx) = channel();
        let sink = AppVideoSink::new(tx, Arc::new(AtomicUsize::new(0)));
        for (platform, expect) in [
            (VideoPlatform::Xiaohongshu, Some("xiaohongshu")),
            (VideoPlatform::X, None),
            (VideoPlatform::Weibo, None),
            (VideoPlatform::Generic, None),
        ] {
            let outcome = sink.submit(request(platform)).expect("入队应成功");
            assert_eq!(outcome.need_session.as_deref(), expect);
            let _ = rx.try_recv();
        }
    }
}
