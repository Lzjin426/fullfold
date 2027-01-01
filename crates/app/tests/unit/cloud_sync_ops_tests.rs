//! 云同步独立后台线程：合并触发、前台检查、断开取消与断线有界重试。

use super::*;
use std::time::Instant;

use fullfold_core::{Backend, CloudSyncAction, CloudSyncProvider, CloudSyncTarget, Fullfold};
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};

#[path = "../cloud_dav_mock/mod.rs"]
mod mock;

fn test_sink() -> (
    MsgSink,
    async_channel::Receiver<Msg>,
    async_channel::Receiver<()>,
) {
    let (msg_tx, msg_rx) = async_channel::unbounded();
    let (wake_tx, wake_rx) = async_channel::bounded(1);
    (
        MsgSink {
            msgs: msg_tx,
            wake: wake_tx,
        },
        msg_rx,
        wake_rx,
    )
}

fn wait_run_done(
    rx: &async_channel::Receiver<Msg>,
    timeout: Duration,
) -> Option<(
    String,
    bool,
    Option<CloudSyncRetryInfo>,
    std::result::Result<fullfold_core::CloudSyncSummary, String>,
)> {
    let start = Instant::now();
    loop {
        while let Ok(msg) = rx.try_recv() {
            if let Msg::CloudSyncRunDone {
                auto,
                retry,
                result,
                library_stamp,
                ..
            } = msg
            {
                return Some((library_stamp, auto, retry, result));
            }
        }
        if start.elapsed() >= timeout {
            return None;
        }
        thread::sleep(Duration::from_millis(5));
    }
}

fn wait_status_done(
    rx: &async_channel::Receiver<Msg>,
    timeout: Duration,
) -> Option<(
    String,
    u64,
    std::result::Result<fullfold_core::CloudSyncStatus, String>,
)> {
    let start = Instant::now();
    loop {
        while let Ok(msg) = rx.try_recv() {
            if let Msg::CloudSyncStatusDone {
                request_id,
                library_stamp,
                result,
            } = msg
            {
                return Some((library_stamp, request_id, result));
            }
        }
        if start.elapsed() >= timeout {
            return None;
        }
        thread::sleep(Duration::from_millis(5));
    }
}

fn png_bytes() -> Vec<u8> {
    let mut image = RgbaImage::new(4, 4);
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        *pixel = Rgba([x as u8 * 30, y as u8 * 30, 160, 255]);
    }
    let mut buffer = std::io::Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image)
        .write_to(&mut buffer, ImageFormat::Png)
        .unwrap();
    buffer.into_inner()
}

fn target(url: &str) -> CloudSyncTarget {
    CloudSyncTarget {
        provider: CloudSyncProvider::WebDav,
        endpoint: url.to_string(),
        bucket: String::new(),
        region: "auto".into(),
        prefix: String::new(),
        path_style: None,
        username: "alice".into(),
        secret: "secret-value".into(),
        session_token: None,
    }
}

fn no_extra_run_done(rx: &async_channel::Receiver<Msg>, wait: Duration) -> bool {
    let start = Instant::now();
    while start.elapsed() < wait {
        while let Ok(msg) = rx.try_recv() {
            if matches!(msg, Msg::CloudSyncRunDone { .. }) {
                return false;
            }
        }
        thread::sleep(Duration::from_millis(5));
    }
    true
}

#[test]
fn auto_sync_coalesces_changes_checks_on_foreground_and_disconnect_cancels_pending() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Fullfold::open_with_sync_install_id(tmp.path().join("lib"), "install-auto").unwrap();
    let backend: SharedBackend = Arc::new(lib);
    let stamp = backend_library_stamp(&backend);
    let server = mock::MockDav::start();
    let target = target(&server.base_url());
    let cancel = AtomicBool::new(false);
    backend
        .cloud_sync_run(&target, CloudSyncAction::Create, &cancel, &mut |_| {})
        .unwrap();

    let (sink, rx, _wake_rx) = test_sink();
    let timing = CloudSyncTiming {
        debounce: Duration::from_millis(25),
        retry_base: Duration::from_millis(20),
        retry_max: Duration::from_millis(40),
        max_auto_retries: 2,
    };
    let runtime = CloudSyncRuntime::new_with_timing(sink, timing);
    runtime.set_backend(Some(backend.clone()));
    assert!(
        runtime
            .try_handle(Job::CloudSync(CloudJob::UpdateSession {
                library_stamp: stamp.clone(),
                target: Some(target.clone()),
                auto_sync: true,
                trigger: false,
            }))
            .is_ok()
    );

    // 两次实际变更在去抖窗口内合并为一轮自动同步。
    runtime.notify_local_change();
    runtime.notify_local_change();
    let (stamp_done, auto, retry, result) =
        wait_run_done(&rx, Duration::from_secs(2)).expect("自动同步应完成");
    assert_eq!(stamp_done, stamp);
    assert!(auto && retry.is_none() && result.is_ok());
    assert!(
        no_extra_run_done(&rx, Duration::from_millis(120)),
        "不应继续轮询"
    );

    // 回到前台触发一次检查。
    assert!(
        runtime
            .try_handle(Job::CloudSync(CloudJob::Foreground {
                library_stamp: stamp.clone(),
            }))
            .is_ok()
    );
    let (stamp_done, auto, _, result) =
        wait_run_done(&rx, Duration::from_secs(2)).expect("回前台应检查同步");
    assert_eq!(stamp_done, stamp);
    assert!(auto && result.is_ok());

    // 待触发变更在断开后被取消且不再自动重启。
    runtime.notify_local_change();
    assert!(
        runtime
            .try_handle(Job::CloudSync(CloudJob::Disconnect {
                library_stamp: stamp,
            }))
            .is_ok()
    );
    assert!(no_extra_run_done(&rx, Duration::from_millis(150)));
    runtime.wait_shutdown();
}

#[test]
fn auto_sync_disconnect_retries_are_bounded_and_shutdown_stops_them() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Fullfold::open_with_sync_install_id(tmp.path().join("lib"), "install-retry").unwrap();
    lib.sync_enable().unwrap();
    let backend: SharedBackend = Arc::new(lib);
    let stamp = backend_library_stamp(&backend);
    let server = mock::MockDav::start();
    server.fail_header_until_cleared(503);
    let (sink, rx, _wake_rx) = test_sink();
    let timing = CloudSyncTiming {
        debounce: Duration::from_millis(10),
        retry_base: Duration::from_millis(15),
        retry_max: Duration::from_millis(30),
        max_auto_retries: 2,
    };
    let runtime = CloudSyncRuntime::new_with_timing(sink, timing);
    runtime.set_backend(Some(backend));
    assert!(
        runtime
            .try_handle(Job::CloudSync(CloudJob::UpdateSession {
                library_stamp: stamp,
                target: Some(target(&server.base_url())),
                auto_sync: true,
                trigger: true,
            }))
            .is_ok()
    );

    let (_, _, retry1, result1) = wait_run_done(&rx, Duration::from_secs(5)).expect("首次失败");
    assert!(result1.is_err() && retry1.as_ref().is_some_and(|info| info.attempt == 1));
    let (_, _, retry2, result2) = wait_run_done(&rx, Duration::from_secs(5)).expect("第二次失败");
    assert!(result2.is_err() && retry2.as_ref().is_some_and(|info| info.attempt == 2));
    let (_, _, retry3, result3) = wait_run_done(&rx, Duration::from_secs(5)).expect("最终失败");
    assert!(result3.is_err() && retry3.is_none(), "达到上限后停止重试");
    assert!(
        no_extra_run_done(&rx, Duration::from_millis(150)),
        "有界重试后不忙循环"
    );
    runtime.wait_shutdown();
}

#[test]
fn joining_remote_library_rebinds_runtime_stamp_for_followup_requests() {
    let tmp = tempfile::tempdir().unwrap();
    let lib_a =
        Fullfold::open_with_sync_install_id(tmp.path().join("lib_a"), "install-join-a").unwrap();
    let lib_b =
        Fullfold::open_with_sync_install_id(tmp.path().join("lib_b"), "install-join-b").unwrap();
    let backend_a: SharedBackend = Arc::new(lib_a);
    let backend_b: SharedBackend = Arc::new(lib_b);
    let old_stamp = backend_library_stamp(&backend_b);
    let remote_library_id = backend_a.info().id;
    let server = mock::MockDav::start();
    let target = target(&server.base_url());
    let cancel = AtomicBool::new(false);
    backend_a
        .import(
            vec![fullfold_core::ImportSource::Bytes {
                bytes: png_bytes(),
                filename: "photo.png".to_string(),
            }],
            &mut |_| {},
        )
        .unwrap();
    backend_a
        .cloud_sync_run(&target, CloudSyncAction::Create, &cancel, &mut |_| {})
        .unwrap();
    let (sink, rx, _wake_rx) = test_sink();
    let runtime = CloudSyncRuntime::new(sink);
    runtime.set_backend(Some(backend_b.clone()));
    assert!(
        runtime
            .try_handle(Job::CloudSync(CloudJob::Run {
                request_id: 7,
                library_stamp: old_stamp.clone(),
                action: CloudSyncAction::Join,
                target: target.clone(),
                expected_library_id: None,
            }))
            .is_ok()
    );
    let (done_stamp, auto, _, result) =
        wait_run_done(&rx, Duration::from_secs(3)).expect("加入应完成");
    assert_eq!(done_stamp, old_stamp, "完成回包沿用界面当前代次");
    let summary = result.unwrap();
    assert_eq!(
        summary.status.library_id.as_deref(),
        Some(remote_library_id.as_str())
    );
    assert_eq!(
        backend_b.info().id,
        remote_library_id,
        "本地图库应采用远端身份"
    );
    let new_stamp = backend_library_stamp(&backend_b);
    assert_ne!(new_stamp, old_stamp);

    // 新代次请求可用；旧代次请求在运行时被丢弃，不会串库。
    assert!(
        runtime
            .try_handle(Job::CloudSync(CloudJob::Status {
                request_id: 8,
                library_stamp: old_stamp,
            }))
            .is_ok()
    );
    assert!(
        runtime
            .try_handle(Job::CloudSync(CloudJob::Status {
                request_id: 9,
                library_stamp: new_stamp.clone(),
            }))
            .is_ok()
    );
    let (reply_stamp, request_id, status) =
        wait_status_done(&rx, Duration::from_secs(2)).expect("新代次应收到状态");
    assert_eq!(request_id, 9);
    assert_eq!(reply_stamp, new_stamp);
    assert!(status.unwrap().enabled);
    runtime.wait_shutdown();
}

#[test]
fn switching_library_or_shutdown_never_runs_stale_auto_tasks() {
    let tmp = tempfile::tempdir().unwrap();
    let lib_a =
        Fullfold::open_with_sync_install_id(tmp.path().join("lib_a"), "install-switch-a").unwrap();
    let lib_b =
        Fullfold::open_with_sync_install_id(tmp.path().join("lib_b"), "install-switch-b").unwrap();
    let backend_a: SharedBackend = Arc::new(lib_a);
    let backend_b: SharedBackend = Arc::new(lib_b);
    let stamp_b = backend_library_stamp(&backend_b);
    let server_a = mock::MockDav::start();
    let server_b = mock::MockDav::start();
    let target_a = target(&server_a.base_url());
    let target_b = target(&server_b.base_url());
    let cancel = AtomicBool::new(false);
    backend_a
        .cloud_sync_run(&target_a, CloudSyncAction::Create, &cancel, &mut |_| {})
        .unwrap();
    backend_b
        .cloud_sync_run(&target_b, CloudSyncAction::Create, &cancel, &mut |_| {})
        .unwrap();
    let (sink, rx, _wake_rx) = test_sink();
    let timing = CloudSyncTiming {
        debounce: Duration::from_millis(25),
        retry_base: Duration::from_millis(20),
        retry_max: Duration::from_millis(40),
        max_auto_retries: 1,
    };
    let runtime = CloudSyncRuntime::new_with_timing(sink, timing);
    runtime.set_backend(Some(backend_a.clone()));
    let stamp_a = backend_library_stamp(&backend_a);
    assert!(
        runtime
            .try_handle(Job::CloudSync(CloudJob::UpdateSession {
                library_stamp: stamp_a,
                target: Some(target_a.clone()),
                auto_sync: true,
                trigger: false,
            }))
            .is_ok()
    );
    runtime.notify_local_change();
    let requests_a_before_switch = server_a.requests().len();

    // 切库后旧库待触发任务取消，旧回环服务不再收到写入。
    runtime.set_backend(Some(backend_b.clone()));
    assert!(
        runtime
            .try_handle(Job::CloudSync(CloudJob::UpdateSession {
                library_stamp: stamp_b.clone(),
                target: Some(target_b.clone()),
                auto_sync: true,
                trigger: false,
            }))
            .is_ok()
    );
    runtime.notify_local_change();
    let (stamp_done, auto, _, result) =
        wait_run_done(&rx, Duration::from_secs(2)).expect("新库自动同步应完成");
    assert_eq!(stamp_done, stamp_b);
    assert!(auto && result.is_ok());
    thread::sleep(Duration::from_millis(120));
    assert_eq!(server_a.requests().len(), requests_a_before_switch);
    assert!(
        no_extra_run_done(&rx, Duration::from_millis(40)),
        "旧库不应再回调界面"
    );

    // 关闭后即使有变更也不再自动启动。
    let requests_b_before_shutdown = server_b.requests().len();
    runtime.notify_local_change();
    assert!(
        runtime
            .try_handle(Job::CloudSync(CloudJob::Shutdown))
            .is_ok()
    );
    assert!(no_extra_run_done(&rx, Duration::from_millis(150)));
    assert_eq!(server_b.requests().len(), requests_b_before_shutdown);
    runtime.wait_shutdown();
}

#[test]
fn only_actual_write_jobs_trigger_local_change_sync() {
    assert!(job_marks_local_change(&Job::Patch {
        id: "item-1".into(),
        patch: fullfold_core::Patch::default(),
    }));
    assert!(job_marks_local_change(&Job::ImportInto {
        sources: Vec::new(),
        folder: None,
        cancel: Arc::new(AtomicBool::new(false)),
        external_tags: None,
        eagle_checks: Vec::new(),
    }));
    assert!(!job_marks_local_change(&Job::Query {
        generation: 1,
        filter: fullfold_core::Filter::default(),
        sort: fullfold_core::Sort::AddedDesc,
    }));
    assert!(!job_marks_local_change(&Job::CloudSync(CloudJob::Status {
        request_id: 1,
        library_stamp: "lib".into(),
    })));
    assert!(!job_marks_local_change(&Job::CloudSync(
        CloudJob::Foreground {
            library_stamp: "lib".into(),
        }
    )));
}

#[test]
fn auto_sync_off_or_insecure_session_never_contacts_remote() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Fullfold::open_with_sync_install_id(tmp.path().join("lib"), "install-gate").unwrap();
    let backend: SharedBackend = Arc::new(lib);
    let stamp = backend_library_stamp(&backend);
    let server = mock::MockDav::start();
    let target = target(&server.base_url());
    let cancel = AtomicBool::new(false);
    backend
        .cloud_sync_run(&target, CloudSyncAction::Create, &cancel, &mut |_| {})
        .unwrap();
    let requests_before = server.requests().len();
    let (sink, rx, _wake_rx) = test_sink();
    let runtime = CloudSyncRuntime::new(sink);
    runtime.set_backend(Some(backend.clone()));
    // 关闭自动同步（目标为空）即使带 trigger 也不联网。
    assert!(
        runtime
            .try_handle(Job::CloudSync(CloudJob::UpdateSession {
                library_stamp: stamp.clone(),
                target: None,
                auto_sync: false,
                trigger: true,
            }))
            .is_ok()
    );
    assert!(
        runtime
            .try_handle(Job::CloudSync(CloudJob::Foreground {
                library_stamp: stamp.clone(),
            }))
            .is_ok()
    );
    runtime.notify_local_change();
    assert!(
        no_extra_run_done(&rx, Duration::from_millis(180)),
        "自动同步关闭时不得自动运行"
    );
    assert_eq!(server.requests().len(), requests_before);
    // 关闭后再切换回显式开启并触发一次，才会真正联网。
    assert!(
        runtime
            .try_handle(Job::CloudSync(CloudJob::UpdateSession {
                library_stamp: stamp.clone(),
                target: Some(target.clone()),
                auto_sync: true,
                trigger: true,
            }))
            .is_ok()
    );
    let (_, auto, _, result) =
        wait_run_done(&rx, Duration::from_secs(2)).expect("显式开启并触发后才同步");
    assert!(auto && result.is_ok());
    assert!(server.requests().len() > requests_before);
    runtime.wait_shutdown();
}

#[test]
fn desktop_sync_regression_discard_queued_manual_run_after_disconnect() {
    let tmp = tempfile::tempdir().unwrap();
    let backend: SharedBackend = Arc::new(
        Fullfold::open_with_sync_install_id(tmp.path().join("lib"), "install-queued").unwrap(),
    );
    let stamp = backend_library_stamp(&backend);
    let server = mock::MockDav::start();
    let target = target(&server.base_url());
    backend
        .cloud_sync_run(
            &target,
            CloudSyncAction::Create,
            &AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    let requests_before = server.requests().len();
    let (sink, replies, _wake) = test_sink();
    let (tx, commands) = mpsc::channel();
    let runtime = CloudSyncRuntime {
        tx,
        shared: Arc::new(CloudSyncShared::new()),
        handle: None,
    };
    runtime.set_backend(Some(backend));
    assert!(runtime.try_handle(Job::CloudSync(CloudJob::Run {
        request_id: 1,
        library_stamp: stamp.clone(),
        action: CloudSyncAction::SyncNow,
        target: target.clone(),
        expected_library_id: None,
    })).is_ok());
    assert!(runtime.try_handle(Job::CloudSync(CloudJob::Disconnect {
        library_stamp: stamp.clone(),
    })).is_ok());
    let mut schedule = AutoSchedule::default();
    let timing = CloudSyncTiming::default();
    while let Ok(command) = commands.try_recv() {
        handle_command(command, &sink, &runtime.shared, &timing, &mut schedule, Instant::now());
    }
    assert_eq!(server.requests().len(), requests_before);
    assert!(replies.try_recv().is_err());
    assert!(runtime.try_handle(Job::CloudSync(CloudJob::Run {
        request_id: 2,
        library_stamp: stamp,
        action: CloudSyncAction::SyncNow,
        target,
        expected_library_id: None,
    })).is_ok());
    handle_command(commands.try_recv().unwrap(), &sink, &runtime.shared, &timing, &mut schedule, Instant::now());
    assert!(wait_run_done(&replies, Duration::from_secs(1)).unwrap().3.is_ok());
    assert!(server.requests().len() > requests_before);
}

#[test]
fn desktop_sync_regression_capture_dispatch_does_not_schedule_sync() {
    let (reply, _) = mpsc::sync_channel(1);
    let payload = fullfold_core::CapturePayload {
        source: fullfold_core::CaptureSource {
            url: "https://example.test/capture".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(!job_marks_local_change(&Job::SaveCapture {
        library_stamp: "library|/example".into(),
        payload,
        reply,
    }));
}

#[test]
fn desktop_sync_regression_discard_old_auto_timer_after_reconnect() {
    let tmp = tempfile::tempdir().unwrap();
    let backend: SharedBackend = Arc::new(
        Fullfold::open_with_sync_install_id(tmp.path().join("lib"), "install-auto-epoch").unwrap(),
    );
    let stamp = backend_library_stamp(&backend);
    let old_server = mock::MockDav::start();
    let new_server = mock::MockDav::start();
    let old_target = target(&old_server.base_url());
    let new_target = target(&new_server.base_url());
    backend
        .cloud_sync_run(
            &new_target,
            CloudSyncAction::Create,
            &AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    let new_requests = new_server.requests().len();
    let (sink, replies, _wake) = test_sink();
    let (tx, _commands) = mpsc::channel();
    let runtime = CloudSyncRuntime {
        tx,
        shared: Arc::new(CloudSyncShared::new()),
        handle: None,
    };
    runtime.set_backend(Some(backend));
    assert!(runtime.try_handle(Job::CloudSync(CloudJob::UpdateSession {
        library_stamp: stamp.clone(),
        target: Some(old_target),
        auto_sync: true,
        trigger: false,
    })).is_ok());
    let old_epoch = runtime.shared.state().auto_epoch;
    assert!(runtime.try_handle(Job::CloudSync(CloudJob::Disconnect {
        library_stamp: stamp.clone(),
    })).is_ok());
    assert!(runtime.try_handle(Job::CloudSync(CloudJob::UpdateSession {
        library_stamp: stamp,
        target: Some(new_target),
        auto_sync: true,
        trigger: false,
    })).is_ok());

    let mut schedule = AutoSchedule::default();
    let timing = CloudSyncTiming::default();
    run_auto_once(&sink, &runtime.shared, &timing, &mut schedule, old_epoch, AutoWork::Sync);
    assert!(old_server.requests().is_empty());
    assert_eq!(new_server.requests().len(), new_requests);
    assert!(replies.try_recv().is_err());

    let current_epoch = runtime.shared.state().auto_epoch;
    run_auto_once(&sink, &runtime.shared, &timing, &mut schedule, current_epoch, AutoWork::Sync);
    assert!(wait_run_done(&replies, Duration::from_secs(1)).unwrap().3.is_ok());
    assert!(new_server.requests().len() > new_requests);
}

#[test]
fn desktop_sync_regression_only_matching_capture_completion_schedules_sync() {
    let tmp = tempfile::tempdir().unwrap();
    let backend: SharedBackend = Arc::new(
        Fullfold::open_with_sync_install_id(tmp.path().join("lib"), "install-capture-complete").unwrap(),
    );
    let stamp = backend_library_stamp(&backend);
    let server = mock::MockDav::start();
    let target = target(&server.base_url());
    backend
        .cloud_sync_run(
            &target,
            CloudSyncAction::Create,
            &AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();

    let (sink, replies, _wake) = test_sink();
    let runtime = CloudSyncRuntime::new(sink);
    runtime.set_backend(Some(backend.clone()));
    assert!(runtime.try_handle(Job::CloudSync(CloudJob::UpdateSession {
        library_stamp: stamp.clone(),
        target: Some(target),
        auto_sync: true,
        trigger: false,
    })).is_ok());
    let before = server.requests().len();
    assert!(runtime.try_handle(Job::CloudSync(CloudJob::LocalChange {
        library_stamp: "old-library|/old-library".into(),
    })).is_ok());
    assert!(no_extra_run_done(&replies, Duration::from_millis(750)));
    assert_eq!(server.requests().len(), before);

    let body = "# Synthetic bridge capture";
    let payload = fullfold_core::CapturePayload {
        kind: fullfold_core::CaptureKind::Article,
        source: fullfold_core::CaptureSource {
            url: "https://example.test/new-capture".into(),
            title: "Synthetic bridge capture".into(),
            ..Default::default()
        },
        article: Some(fullfold_core::CaptureArticle {
            markdown: body.into(),
            html: String::new(),
            text: body.into(),
            reading_min: 1,
            template: None,
            chat: None,
            quote_avatars: Vec::new(),
            require_all_images: false,
        }),
        ..Default::default()
    };
    assert_eq!(backend.save_capture(&payload, &mut |_| {}).unwrap().accepted, 1);
    assert!(runtime.try_handle(Job::CloudSync(CloudJob::LocalChange {
        library_stamp: stamp,
    })).is_ok());
    let (_, auto, _, result) = wait_run_done(&replies, Duration::from_secs(5)).unwrap();
    assert!(auto && result.is_ok());
    assert!(server.requests()[before..].iter().any(|(method, _)| method == "PUT"));
    runtime.wait_shutdown();
}

#[test]
fn capture_completion_regression_recapture_dispatch_does_not_sync() {
    assert!(!job_marks_local_change(&Job::ApplyRecapture {
        library_stamp: "example|/example".into(),
        request_id: 1,
        item_version: "test-version".into(),
        item_id: "item-1".into(),
        payload: fullfold_core::CapturePayload::default(),
        choice: fullfold_core::recapture::RecaptureChoice::Overwrite,
    }));
}

#[test]
fn capture_completion_regression_bridge_video_dispatch_does_not_sync() {
    let (reply, _) = mpsc::sync_channel(1);
    assert!(!job_marks_local_change(&Job::VideoBridgeIntake {
        request: fullfold_bridge::VideoCaptureRequest {
            page_url: "https://example.test/video".into(),
            media_url: None,
            title: "Synthetic video".into(),
            poster: None,
            platform: fullfold_bridge::VideoPlatform::Generic,
            captured_at: "2026-12-29T00:00:00Z".into(),
            tags: Vec::new(),
            folders: Vec::new(),
            auto_download: false,
            private_url: None,
        },
        job_id: "video-job".into(),
        library_stamp: "example|/example".into(),
        reply,
    }));
}

#[path = "cloud_sync_poll_tests.rs"]
mod poll;

#[test]
fn auto_sync_emits_real_progress_events_through_the_ui_channel() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Fullfold::open_with_sync_install_id(tmp.path().join("lib"), "install-progress")
        .unwrap();
    let backend: SharedBackend = Arc::new(lib);
    let stamp = backend_library_stamp(&backend);
    let server = mock::MockDav::start();
    let target = target(&server.base_url());
    let cancel = AtomicBool::new(false);
    backend
        .cloud_sync_run(&target, CloudSyncAction::Create, &cancel, &mut |_| {})
        .unwrap();
    backend
        .import(
            vec![fullfold_core::ImportSource::Bytes {
                bytes: png_bytes(),
                filename: "photo.png".to_string(),
            }],
            &mut |_| {},
        )
        .unwrap();

    let (sink, rx, _wake_rx) = test_sink();
    let timing = CloudSyncTiming {
        debounce: Duration::from_millis(10),
        retry_base: Duration::from_millis(20),
        retry_max: Duration::from_millis(40),
        max_auto_retries: 2,
    };
    let runtime = CloudSyncRuntime::new_with_timing(sink, timing);
    runtime.set_backend(Some(backend));
    assert!(
        runtime
            .try_handle(Job::CloudSync(CloudJob::UpdateSession {
                library_stamp: stamp,
                target: Some(target),
                auto_sync: true,
                trigger: true,
            }))
            .is_ok()
    );

    let started = Instant::now();
    let mut progress = Vec::new();
    let mut done = None;
    while started.elapsed() < Duration::from_secs(5) {
        while let Ok(msg) = rx.try_recv() {
            match msg {
                Msg::CloudSyncProgress {
                    auto,
                    request_id,
                    progress: step,
                    ..
                } => {
                    assert!(auto, "自动同步进度必须标记 auto");
                    assert_eq!(request_id, None);
                    progress.push(step);
                }
                Msg::CloudSyncRunDone { auto, result, .. } => {
                    assert!(auto);
                    done = Some(result);
                }
                _ => {}
            }
        }
        if done.is_some() {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    runtime.wait_shutdown();
    let result = done.expect("自动同步应完成");
    assert!(result.is_ok(), "自动同步失败：{result:?}");
    assert!(progress.contains(&fullfold_core::CloudSyncProgress::PreparingPush { batch: 1 }));
    assert!(progress.iter().any(|step| matches!(
        step,
        fullfold_core::CloudSyncProgress::Pushing(push)
            if push.phase == fullfold_core::CloudSyncPushPhase::Attachments
                && push.attachments_ready == 1
                && push.attachments_total == 1
                && push.attachment_bytes_uploaded == png_bytes().len() as u64
    )));
    assert!(progress.iter().any(|step| matches!(
        step,
        fullfold_core::CloudSyncProgress::Pushing(push)
            if push.phase == fullfold_core::CloudSyncPushPhase::Complete
                && push.run_items_committed == 1
    )));
    assert_eq!(
        progress.last(),
        Some(&fullfold_core::CloudSyncProgress::CheckingStatus)
    );
}


#[test]
fn new_empty_library_after_no_merge_reaches_join_and_non_empty_error_is_friendly() {
    let tmp = tempfile::tempdir().unwrap();
    let server = mock::MockDav::start();
    let target = target(&server.base_url());

    // 第一台电脑的远端图库（1 条内容）。
    let sender = Fullfold::open_with_sync_install_id(tmp.path().join("sender"), "install-sender")
        .unwrap();
    sender
        .import(
            vec![fullfold_core::ImportSource::Bytes {
                bytes: png_bytes(),
                filename: "photo.png".to_string(),
            }],
            &mut |_| {},
        )
        .unwrap();
    sender
        .cloud_sync_run(&target, CloudSyncAction::Create, &AtomicBool::new(false), &mut |_| {})
        .unwrap();
    let remote_library_id = sender.info().id;

    // 本机已有内容的原图库：对应「不合并，另建空图库」前的非空库。
    let nonempty =
        Fullfold::open_with_sync_install_id(tmp.path().join("nonempty"), "install-nonempty")
            .unwrap();
    nonempty
        .import(
            vec![fullfold_core::ImportSource::Bytes {
                bytes: png_bytes(),
                filename: "local.png".to_string(),
            }],
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(nonempty.cloud_sync_local_summary().unwrap().active_items, 1);

    // 另建的新空库保持 0 条、无样例清单，并能直接走到 Join 成功下载远端内容。
    let new_root = tmp.path().join("new_empty");
    let empty = Fullfold::open_with_sync_install_id(new_root.clone(), "install-new-empty").unwrap();
    assert_eq!(empty.counts().unwrap().all, 0);
    assert!(!fullfold_core::meta_dir(&new_root).join("dev-samples.json").exists());
    let empty_backend: SharedBackend = Arc::new(empty);
    let stamp = backend_library_stamp(&empty_backend);
    let (sink, rx, _wake_rx) = test_sink();
    let runtime = CloudSyncRuntime::new(sink);
    runtime.set_backend(Some(empty_backend.clone()));
    assert!(
        runtime
            .try_handle(Job::CloudSync(CloudJob::Run {
                request_id: 41,
                library_stamp: stamp,
                action: CloudSyncAction::Join,
                target: target.clone(),
                expected_library_id: None,
            }))
            .is_ok()
    );
    let (_, _, _, result) = wait_run_done(&rx, Duration::from_secs(3)).expect("空库应能成功加入");
    let summary = result.unwrap();
    assert_eq!(
        summary.status.library_id.as_deref(),
        Some(remote_library_id.as_str())
    );
    assert_eq!(empty_backend.counts().unwrap().all, 1, "应拉取云端 1 条内容");
    assert!(
        !fullfold_core::meta_dir(&new_root).join("dev-samples.json").exists(),
        "加入流程不得生成样例清单"
    );
    runtime.wait_shutdown();

    // 非空图库直接 Join 仍由 core 安全拒绝，并精确映射到友好引导而非内部限制红字。
    let error = nonempty
        .cloud_sync_run(&target, CloudSyncAction::Join, &AtomicBool::new(false), &mut |_| {})
        .unwrap_err();
    assert_eq!(error.to_string(), "不支持：只有空图库可以加入已有远端图库");
    assert_eq!(nonempty.counts().unwrap().all, 1, "拒绝时不得写坏本机图库");
    assert_eq!(
        crate::state::cloud_sync::join_nonempty_library_guidance(&error.to_string()),
        Some(crate::state::cloud_sync::JOIN_NONEMPTY_LIBRARY_GUIDANCE)
    );
}

#[test]
fn auto_sync_trigger_runs_immediately_and_disable_does_not_trigger() {
    let tmp = tempfile::tempdir().unwrap();
    let lib =
        Fullfold::open_with_sync_install_id(tmp.path().join("lib"), "install-trigger").unwrap();
    let backend: SharedBackend = Arc::new(lib);
    let stamp = backend_library_stamp(&backend);
    let server = mock::MockDav::start();
    let target = target(&server.base_url());
    backend
        .cloud_sync_run(
            &target,
            CloudSyncAction::Create,
            &AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();

    let (sink, rx, _wake_rx) = test_sink();
    let runtime = CloudSyncRuntime::new(sink);
    runtime.set_backend(Some(backend));
    // 开启但无 trigger：不应用本地变更/前台事件，不应立即同步（要等后台 Probe）。
    assert!(
        runtime
            .try_handle(Job::CloudSync(CloudJob::UpdateSession {
                library_stamp: stamp.clone(),
                target: Some(target.clone()),
                auto_sync: true,
                trigger: false,
            }))
            .is_ok()
    );
    assert!(
        no_extra_run_done(&rx, Duration::from_millis(150)),
        "trigger=false 不应立即同步"
    );

    // 开启自动同步（trigger=true）：立即触发一轮自动同步，不等 Probe。
    assert!(
        runtime
            .try_handle(Job::CloudSync(CloudJob::UpdateSession {
                library_stamp: stamp.clone(),
                target: Some(target),
                auto_sync: true,
                trigger: true,
            }))
            .is_ok()
    );
    let (_, auto, _, result) =
        wait_run_done(&rx, Duration::from_secs(2)).expect("trigger=true 应立即同步");
    assert!(auto && result.is_ok());

    // 关闭自动同步即使带 trigger 也不联网。
    assert!(
        runtime
            .try_handle(Job::CloudSync(CloudJob::UpdateSession {
                library_stamp: stamp,
                target: None,
                auto_sync: false,
                trigger: true,
            }))
            .is_ok()
    );
    assert!(
        no_extra_run_done(&rx, Duration::from_millis(150)),
        "关闭自动同步不得触发同步"
    );
    runtime.wait_shutdown();
}

#[test]
fn cancel_library_list_only_cancels_matching_list_task_and_not_running_sync() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = Fullfold::open_with_sync_install_id(tmp.path().join("lib"), "install-cancel-list")
        .unwrap();
    let backend: SharedBackend = Arc::new(lib);
    let stamp = backend_library_stamp(&backend);
    let (sink, rx, _wake_rx) = test_sink();
    let runtime = CloudSyncRuntime::new(sink);
    runtime.set_backend(Some(backend));

    // 活动任务是同步任务（非列表）：取消列表不得触碰它的取消位。
    let run_cancel = Arc::new(AtomicBool::new(false));
    {
        let mut state = runtime.shared.state();
        state.active = Some(ActiveTask {
            id: 100,
            cancel: run_cancel.clone(),
            auto: false,
            probe: false,
            listing: None,
        });
    }
    assert!(runtime
        .try_handle(Job::CloudSync(CloudJob::CancelLibraryList {
            library_stamp: stamp.clone(),
            request_id: 7,
        }))
        .is_ok());
    assert!(
        !run_cancel.load(Ordering::SeqCst),
        "取消列表请求绝不能停掉正在进行的同步任务"
    );
    {
        let state = runtime.shared.state();
        assert_eq!(state.canceled_lists.get(&stamp), Some(&7));
    }

    // 图库 stamp 不匹配：不记录也不取消活动任务。
    assert!(runtime
        .try_handle(Job::CloudSync(CloudJob::CancelLibraryList {
            library_stamp: "other-stamp".into(),
            request_id: 99,
        }))
        .is_ok());
    {
        let state = runtime.shared.state();
        assert_eq!(state.canceled_lists.get(&stamp), Some(&7));
        assert!(!state.canceled_lists.contains_key("other-stamp"));
        assert!(!run_cancel.load(Ordering::SeqCst));
    }

    // 匹配图库与请求号的列表任务才会被置位。
    let list_cancel = Arc::new(AtomicBool::new(false));
    {
        let mut state = runtime.shared.state();
        state.active = Some(ActiveTask {
            id: 101,
            cancel: list_cancel.clone(),
            auto: false,
            probe: false,
            listing: Some((stamp.clone(), 8)),
        });
    }
    assert!(runtime
        .try_handle(Job::CloudSync(CloudJob::CancelLibraryList {
            library_stamp: stamp.clone(),
            request_id: 8,
        }))
        .is_ok());
    assert!(list_cancel.load(Ordering::SeqCst));
    {
        let state = runtime.shared.state();
        assert_eq!(state.canceled_lists.get(&stamp), Some(&8));
    }

    // 同图库但不同请求号的列表任务不应被误取消。
    let mismatch_cancel = Arc::new(AtomicBool::new(false));
    {
        let mut state = runtime.shared.state();
        state.active = Some(ActiveTask {
            id: 102,
            cancel: mismatch_cancel.clone(),
            auto: false,
            probe: false,
            listing: Some((stamp.clone(), 9)),
        });
    }
    assert!(runtime
        .try_handle(Job::CloudSync(CloudJob::CancelLibraryList {
            library_stamp: stamp.clone(),
            request_id: 10,
        }))
        .is_ok());
    assert!(!mismatch_cancel.load(Ordering::SeqCst));

    // 尚未开始的列表请求已作废：ListLibraries 不应发出任务或回包。
    assert!(runtime
        .try_handle(Job::CloudSync(CloudJob::ListLibraries {
            request_id: 10,
            library_stamp: stamp.clone(),
            target: target("http://127.0.0.1:9/"),
            scope: String::new(),
        }))
        .is_ok());
    thread::sleep(Duration::from_millis(60));
    while let Ok(msg) = rx.try_recv() {
        assert!(
            !matches!(msg, Msg::CloudSyncLibraryListDone { .. }),
            "已作废的未开始列表请求不得回包"
        );
    }
    runtime.wait_shutdown();
}
