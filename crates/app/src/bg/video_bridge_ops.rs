//! 本地桥视频秒存任务：携带图库身份并在落盘前核对，防止切库后旧请求写进新图库。

use super::*;

/// 处理一条桥视频登记请求：只有请求所属图库与当前后端一致才执行秒存。
pub(super) fn handle_video_bridge_intake(
    backend: Option<&SharedBackend>,
    tx: &MsgSink,
    request: fullfold_bridge::VideoCaptureRequest,
    job_id: String,
    library_stamp: String,
    reply: std::sync::mpsc::SyncSender<std::result::Result<(), String>>,
) {
    match backend {
        Some(b)
            if crate::video_bridge::video_bridge_intake_library_matches(
                &backend_library_stamp(b),
                &library_stamp,
            ) =>
        {
            let backend = b.clone();
            let tx = tx.clone();
            let _ = thread::Builder::new()
                .name("fullfold-video-bridge".into())
                .spawn(move || {
                    let title = request.title.clone();
                    let auto_download = request.auto_download;
                    let core_request = fullfold_core::video::VideoClippingRequest {
                        page_url: request.page_url,
                        media_url: request.media_url,
                        title: request.title,
                        poster: request.poster,
                        platform: Some(request.platform.tag().to_string()),
                        captured_at: Some(request.captured_at),
                        duration_ms: None,
                        expected_bytes: None,
                        tags: request.tags,
                        folders: request.folders,
                        private_url: None,
                    };
                    match backend.save_video_clipping(&core_request) {
                        Ok(outcome) => {
                            // 先告知桥已真正落盘（HTTP 202），随后通知主界面刷新。
                            let _ = reply.send(Ok(()));
                            let _ = tx.send(Msg::VideoIntakeDone {
                                library_stamp: Some(library_stamp),
                                result: Ok(VideoIntakeNotice {
                                    id: outcome.id,
                                    title: core_request.title,
                                    duplicate: outcome.duplicate,
                                    expected_bytes: None,
                                    auto_download,
                                }),
                            });
                        }
                        Err(error) => {
                            let reason = crate::video_intake::download_error_text(&error);
                            eprintln!("[bridge] video intake failed job={job_id}: {error}");
                            let _ = reply.send(Err(reason.clone()));
                            let _ = tx.send(Msg::VideoIntakeFailed { title, reason });
                        }
                    }
                });
        }
        Some(_) => {
            // 切库后迟到的旧请求：拒绝并明确回执，不触碰新图库任何数据；日志不带路径。
            let reason = crate::i18n::t("图库已切换或尚未打开图库").to_string();
            eprintln!("[bridge] video intake rejected job={job_id}: library changed");
            let _ = reply.send(Err(reason.clone()));
            let _ = tx.send(Msg::VideoIntakeFailed {
                title: request.title,
                reason,
            });
        }
        None => {
            let reason = crate::i18n::t(
                "桌面端尚未打开图库：先在 Fullfold 里打开或新建图库，再从浏览器重试。",
            )
            .to_string();
            eprintln!("[bridge] video intake skipped job={job_id}: 尚未打开图库");
            let _ = reply.send(Err(reason.clone()));
            let _ = tx.send(Msg::VideoIntakeFailed {
                title: crate::i18n::t("浏览器「存视频」").to_string(),
                reason,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{channel, sync_channel};
    use std::time::Duration;

    fn request() -> fullfold_bridge::VideoCaptureRequest {
        fullfold_bridge::VideoCaptureRequest {
            page_url: "https://example.com/video/1".to_string(),
            media_url: None,
            title: "示例视频".to_string(),
            poster: None,
            platform: fullfold_bridge::VideoPlatform::Generic,
            captured_at: "2026-12-22T00:00:00.000Z".to_string(),
            tags: Vec::new(),
            folders: Vec::new(),
            auto_download: false,
            private_url: None,
        }
    }

    fn test_backend(tmp: &tempfile::TempDir) -> SharedBackend {
        Arc::new(fullfold_core::Fullfold::open(tmp.path().join("library")).unwrap())
    }

    fn test_sink() -> (MsgSink, async_channel::Receiver<Msg>) {
        let (msgs, rx) = async_channel::unbounded();
        let (wake, _wake_rx) = async_channel::unbounded();
        (MsgSink { msgs, wake }, rx)
    }

    fn recv_msg(rx: &async_channel::Receiver<Msg>) -> Msg {
        for _ in 0..200 {
            if let Ok(msg) = rx.try_recv() {
                return msg;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("等待后台消息超时");
    }

    #[test]
    fn stale_library_request_is_rejected_without_writing_new_library() {
        let tmp = tempfile::tempdir().unwrap();
        let backend = test_backend(&tmp);
        let (tx, rx) = test_sink();
        let (reply_tx, reply_rx) = sync_channel(1);
        handle_video_bridge_intake(
            Some(&backend),
            &tx,
            request(),
            "vjob-stale".to_string(),
            "old-library|/tmp/old-root".to_string(),
            reply_tx,
        );
        let error = reply_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("必须回执拒绝")
            .expect_err("旧库请求不得成功");
        assert!(error.contains("图库已切换"), "{error}");
        match recv_msg(&rx) {
            Msg::VideoIntakeFailed { reason, .. } => assert!(reason.contains("图库已切换"), "{reason}"),
            _ => panic!("应推送 VideoIntakeFailed"),
        }
        let page = backend
            .query(&Filter::default(), Sort::AddedDesc, 0, 10)
            .unwrap();
        assert_eq!(page.total, 0, "旧库请求绝不能写入新图库");
    }

    #[test]
    fn same_library_request_is_processed_and_persists_video_clipping() {
        let tmp = tempfile::tempdir().unwrap();
        let backend = test_backend(&tmp);
        let stamp = backend_library_stamp(&backend);
        let (tx, rx) = test_sink();
        let (reply_tx, reply_rx) = sync_channel(1);
        handle_video_bridge_intake(
            Some(&backend),
            &tx,
            request(),
            "vjob-same".to_string(),
            stamp,
            reply_tx,
        );
        let reply = reply_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("必须回执处理结果");
        assert!(reply.is_ok(), "同库请求应正常落盘：{reply:?}");
        match recv_msg(&rx) {
            Msg::VideoIntakeDone { result: Ok(notice), .. } => {
                assert!(notice.id.starts_with("cap_"));
                assert_eq!(notice.title, "示例视频");
            }
            _ => panic!("同库请求应成功登记"),
        }
        let page = backend
            .query(&Filter::default(), Sort::AddedDesc, 0, 10)
            .unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.items[0].kind, crate::api::ItemKind::Video);
    }
}
