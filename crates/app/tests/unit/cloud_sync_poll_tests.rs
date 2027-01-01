//! 后台收取回归使用推进的时刻和本机 WebDAV，不等待真实的两分钟。

use super::*;
use crate::bg::cloud_sync_helpers::BACKGROUND_RECEIVE_INTERVAL;
use fullfold_core::{
    CaptureArticle, CaptureKind, CapturePayload, CaptureSource, CoreError, ImportSource,
    ScopeFilter,
};

struct Harness {
    runtime: CloudSyncRuntime,
    commands: Receiver<CloudSyncCommand>,
    sink: MsgSink,
    replies: async_channel::Receiver<Msg>,
    schedule: AutoSchedule,
    timing: CloudSyncTiming,
    stamp: String,
    target: CloudSyncTarget,
}

impl Harness {
    fn new(backend: SharedBackend, target: CloudSyncTarget) -> Self {
        let (sink, replies, _) = test_sink();
        let (tx, commands) = mpsc::channel();
        let runtime = CloudSyncRuntime {
            tx,
            shared: Arc::new(CloudSyncShared::new()),
            handle: None,
        };
        let stamp = backend_library_stamp(&backend);
        runtime.set_backend(Some(backend));
        runtime
            .try_handle(Job::CloudSync(CloudJob::UpdateSession {
                library_stamp: stamp.clone(),
                target: Some(target.clone()),
                auto_sync: true,
                trigger: false,
            }))
            .ok()
            .unwrap();
        Self {
            runtime,
            commands,
            sink,
            replies,
            stamp,
            target,
            schedule: AutoSchedule::default(),
            timing: CloudSyncTiming::default(),
        }
    }

    fn bind(&mut self, now: Instant) {
        self.runtime
            .shared
            .state()
            .bind_schedule(&mut self.schedule, now);
    }

    fn tick(&mut self, at: Instant) {
        self.bind(at);
        if let Some(run) = self.schedule.take_due_manual(at) {
            run_manual(
                run,
                &self.sink,
                &self.runtime.shared,
                &mut self.schedule,
                at,
            );
        } else if let Some((epoch, work)) = self.schedule.take_due(at) {
            run_auto_once(
                &self.sink,
                &self.runtime.shared,
                &self.timing,
                &mut self.schedule,
                epoch,
                work,
            );
        }
    }

    fn dispatch(&self, job: CloudJob) {
        assert!(self.runtime.try_handle(Job::CloudSync(job)).is_ok());
    }

    fn drain_commands(&mut self) {
        while let Ok(cmd) = self.commands.try_recv() {
            handle_command(
                cmd,
                &self.sink,
                &self.runtime.shared,
                &self.timing,
                &mut self.schedule,
                Instant::now(),
            );
        }
    }
}

fn create_local_library(
    name: &str,
    root: &std::path::Path,
    target: &CloudSyncTarget,
) -> SharedBackend {
    let backend: SharedBackend =
        Arc::new(Fullfold::open_with_sync_install_id(root.join(name), name).unwrap());
    backend
        .cloud_sync_run(
            target,
            CloudSyncAction::Create,
            &AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    backend
}

#[test]
fn due_time_is_staggered_but_never_later_than_two_minutes() {
    let now = Instant::now();
    let mut schedule = AutoSchedule::default();
    assert_eq!(schedule.wait(now), None);
    let target = target("http://127.0.0.1:1/dav/");
    schedule.bind(Some((1, "library|path-a", &target)), now);
    let wait = schedule.wait(now).unwrap();
    assert!((Duration::from_secs(112)..=BACKGROUND_RECEIVE_INTERVAL).contains(&wait));
    assert_eq!(
        schedule.take_due(now + wait - Duration::from_millis(1)),
        None
    );
    assert_eq!(schedule.take_due(now + wait), Some((1, AutoWork::Probe)));
    assert_eq!(schedule.wait(now + wait), Some(BACKGROUND_RECEIVE_INTERVAL));
    let due = now + wait + BACKGROUND_RECEIVE_INTERVAL;
    schedule.request_sync(due);
    assert_eq!(schedule.take_due(due), Some((1, AutoWork::Sync)));
    assert_eq!(schedule.take_due(due), None);
    schedule.bind(None, due);
    assert_eq!(schedule.take_due(due + Duration::from_secs(600)), None);
}

#[test]
fn periodic_probe_is_quiet_and_downloads_only_after_remote_progress_advances() {
    let root = tempfile::tempdir().unwrap();
    let server = mock::MockDav::start();
    let target = target(&server.base_url());
    let sender = create_local_library("sender", root.path(), &target);
    let recipient: SharedBackend = Arc::new(
        Fullfold::open_with_sync_install_id(root.path().join("recipient"), "recipient").unwrap(),
    );
    let cancel = AtomicBool::new(false);
    recipient
        .cloud_sync_run(&target, CloudSyncAction::Join, &cancel, &mut |_| {})
        .unwrap();
    sender.create_tag("sender", ScopeFilter::Gallery).unwrap();
    sender
        .cloud_sync_run(&target, CloudSyncAction::SyncNow, &cancel, &mut |_| {})
        .unwrap();
    recipient
        .create_tag("recipient", ScopeFilter::Gallery)
        .unwrap();
    recipient
        .cloud_sync_run(&target, CloudSyncAction::SyncNow, &cancel, &mut |_| {})
        .unwrap();

    let mut harness = Harness::new(recipient.clone(), target.clone());
    let start = Instant::now();
    harness.bind(start);
    let due = start + harness.schedule.wait(start).unwrap();
    let before = server.requests().len();
    harness.tick(due - Duration::from_millis(1));
    assert_eq!(server.requests().len(), before);
    harness.tick(due);
    let requests = server.requests();
    let probe = &requests[before..];
    // 夹具会平铺列出子资源，真实分层 WebDAV 最多再列两次设备目录。
    assert!((3..=5).contains(&probe.len()), "{probe:?}");
    assert_eq!(
        probe
            .iter()
            .filter(|(method, path)| method == "GET" && path.ends_with("/progress.json"))
            .count(),
        1,
    );
    assert!(probe.iter().all(|(method, path)| {
        matches!(method.as_str(), "GET" | "PROPFIND")
            && (path.ends_with("/library.json") || path.contains("/devices"))
            && !path.contains("attachments/")
    }));
    assert!(harness.replies.try_recv().is_err());

    let picture = png_bytes();
    let image = sender
        .import(
            vec![ImportSource::Bytes {
                bytes: picture.clone(),
                filename: "image.png".into(),
            }],
            &mut |_| {},
        )
        .unwrap();
    let article = sender
        .save_capture(
            &CapturePayload {
                kind: CaptureKind::Article,
                source: CaptureSource {
                    url: "https://example.test/background-receive".into(),
                    title: "后台收取正文".into(),
                    ..Default::default()
                },
                article: Some(CaptureArticle {
                    markdown: "隔离测试正文".into(),
                    text: "隔离测试正文".into(),
                    ..Default::default()
                }),
                ..Default::default()
            },
            &mut |_| {},
        )
        .unwrap();
    sender
        .cloud_sync_run(&target, CloudSyncAction::SyncNow, &cancel, &mut |_| {})
        .unwrap();
    let next = due + BACKGROUND_RECEIVE_INTERVAL;
    assert!(recipient.item(&article.items[0]).is_err());
    harness.tick(next);
    let original = sender.article(&article.items[0]).unwrap();
    let loaded = recipient.article(&article.items[0]).unwrap();
    assert_eq!(
        std::fs::read(loaded.markdown_path).unwrap(),
        std::fs::read(original.markdown_path).unwrap()
    );
    assert_eq!(
        std::fs::read(recipient.original_path(&image.imported_ids[0]).unwrap()).unwrap(),
        picture
    );
    let summary = wait_run_done(&harness.replies, Duration::ZERO)
        .unwrap()
        .3
        .unwrap();
    assert_eq!(summary.items_created, 2);
}

#[test]
fn lightweight_retry_obeys_server_delay_and_does_not_stack_with_kicks() {
    let root = tempfile::tempdir().unwrap();
    let server = mock::MockDav::start();
    let target = target(&server.base_url());
    let backend = create_local_library("rate", root.path(), &target);
    let mut harness = Harness::new(backend, target);
    let now = Instant::now();
    harness.bind(now);
    let ready = now + harness.schedule.wait(now).unwrap();
    server.fail_next_header(429, Some(240));
    let before = server.requests().len();
    harness.tick(ready);
    assert_eq!(server.requests().len(), before + 1);
    let completed = Instant::now();
    assert!(harness.schedule.wait(completed).unwrap() >= Duration::from_secs(239));
    harness.schedule.request_sync(completed);
    harness.tick(completed + Duration::from_secs(120));
    assert_eq!(server.requests().len(), before + 1);

    let mut retry = AutoSchedule::default();
    let retry_target = super::target("http://127.0.0.1:1/dav/");
    retry.bind(Some((1, "backoff", &retry_target)), now);
    let timing = CloudSyncTiming::default();
    let network = CoreError::Io(std::io::Error::other("synthetic network failure"));
    let mut at = now + retry.wait(now).unwrap();
    for attempt in 1..=timing.max_auto_retries {
        assert_eq!(retry.take_due(at), Some((1, AutoWork::Probe)));
        assert_eq!(
            retry
                .failed(AutoWork::Probe, at, &timing, &network)
                .unwrap()
                .0,
            attempt
        );
        at += retry.wait(at).unwrap();
    }
    assert_eq!(retry.take_due(at), Some((1, AutoWork::Probe)));
    assert!(
        retry
            .failed(AutoWork::Probe, at, &timing, &network)
            .is_none()
    );
    assert_eq!(retry.wait(at), Some(BACKGROUND_RECEIVE_INTERVAL));
}

#[test]
fn rejected_authorization_stops_periodic_and_foreground_requests_until_reauthorized() {
    let root = tempfile::tempdir().unwrap();
    let server = mock::MockDav::start();
    let target = target(&server.base_url());
    let backend = create_local_library("auth", root.path(), &target);
    let mut harness = Harness::new(backend, target);
    let now = Instant::now();
    harness.bind(now);
    let due = now + harness.schedule.wait(now).unwrap();
    server.fail_next_header(401, None);
    let before = server.requests().len();
    harness.tick(due);
    assert_eq!(server.requests().len(), before + 1);
    assert!(
        wait_run_done(&harness.replies, Duration::ZERO)
            .unwrap()
            .3
            .is_err()
    );
    harness.dispatch(CloudJob::Foreground {
        library_stamp: harness.stamp.clone(),
    });
    harness.drain_commands();
    harness.tick(due + BACKGROUND_RECEIVE_INTERVAL * 3);
    assert_eq!(server.requests().len(), before + 1);

    harness.dispatch(CloudJob::UpdateSession {
        library_stamp: harness.stamp.clone(),
        target: Some(harness.target.clone()),
        auto_sync: true,
        trigger: true,
    });
    harness.drain_commands();
    harness.tick(Instant::now());
    assert!(
        wait_run_done(&harness.replies, Duration::ZERO)
            .unwrap()
            .3
            .is_ok()
    );
}

#[test]
fn in_progress_probe_yields_to_manual_disable_disconnect_switch_and_exit() {
    for action in [
        "manual",
        "disable",
        "disconnect",
        "switch",
        "reconnect",
        "exit",
    ] {
        let root = tempfile::tempdir().unwrap();
        let server = mock::MockDav::start();
        let target = target(&server.base_url());
        let backend = create_local_library(action, root.path(), &target);
        let mut harness = Harness::new(backend, target);
        harness.drain_commands();
        let before = server.requests().len();
        let (heard, unblock) = server.hold_next_header();
        let epoch = harness.runtime.shared.state().auto_epoch;
        let second = (action == "switch").then(|| {
            Arc::new(
                Fullfold::open_with_sync_install_id(root.path().join("second"), "second").unwrap(),
            ) as SharedBackend
        });
        thread::scope(|scope| {
            let shared = &harness.runtime.shared;
            let sink = &harness.sink;
            let timing = &harness.timing;
            let probe = scope.spawn(move || {
                let mut schedule = AutoSchedule::default();
                run_auto_once(sink, shared, timing, &mut schedule, epoch, AutoWork::Probe);
            });
            heard.recv_timeout(Duration::from_secs(2)).unwrap();
            match action {
                "manual" => harness.dispatch(CloudJob::Run {
                    request_id: 17,
                    library_stamp: harness.stamp.clone(),
                    action: CloudSyncAction::SyncNow,
                    target: harness.target.clone(),
                    expected_library_id: None,
                }),
                "disable" | "reconnect" => harness.dispatch(CloudJob::UpdateSession {
                    library_stamp: harness.stamp.clone(),
                    target: if action == "disable" {
                        None
                    } else {
                        Some(harness.target.clone())
                    },
                    auto_sync: action != "disable",
                    trigger: action == "reconnect",
                }),
                "disconnect" => harness.dispatch(CloudJob::Disconnect {
                    library_stamp: harness.stamp.clone(),
                }),
                "switch" => harness.runtime.set_backend(second),
                "exit" => harness.runtime.shutdown(),
                _ => unreachable!(),
            }
            unblock.send(()).unwrap();
            probe.join().unwrap();
        });
        assert_eq!(server.requests().len(), before + 1, "{action}");
        assert!(harness.replies.try_recv().is_err(), "{action}");
        if action == "manual" {
            harness.drain_commands();
            let (_, auto, _, result) = wait_run_done(&harness.replies, Duration::ZERO).unwrap();
            assert!(!auto && result.is_ok());
        }
    }
}

#[test]
fn foreground_is_covered_by_a_full_sync_already_in_progress() {
    let root = tempfile::tempdir().unwrap();
    let server = mock::MockDav::start();
    let target = target(&server.base_url());
    let backend = create_local_library("foreground", root.path(), &target);
    let mut harness = Harness::new(backend, target);
    harness.drain_commands();
    let task = {
        let mut state = harness.runtime.shared.state();
        harness
            .runtime
            .shared
            .begin_task(&mut state, true, false)
            .unwrap()
    };
    harness.dispatch(CloudJob::Foreground {
        library_stamp: harness.stamp.clone(),
    });
    assert!(harness.commands.try_recv().is_err());
    harness.runtime.shared.finish_task(task.0);
    harness.dispatch(CloudJob::Foreground {
        library_stamp: harness.stamp.clone(),
    });
    assert!(matches!(
        harness.commands.try_recv(),
        Ok(CloudSyncCommand::Foreground { .. })
    ));
}

fn start_rate_limited_probe() -> (tempfile::TempDir, mock::MockDav, Harness, Instant, usize) {
    let root = tempfile::tempdir().unwrap();
    let server = mock::MockDav::start();
    let target = target(&server.base_url());
    let backend = create_local_library("shared-rate", root.path(), &target);
    let mut harness = Harness::new(backend, target);
    let now = Instant::now();
    harness.bind(now);
    let due = now + harness.schedule.wait(now).unwrap();
    server.fail_next_header(429, Some(240));
    harness.tick(due);
    // Probe 失败必须上报一次错误回包；这里先消费，后续断言只关注截止时间内的新运行。
    let first = wait_run_done(&harness.replies, Duration::ZERO).expect("上限流探测应回报失败");
    assert!(first.3.is_err());
    let count = server.requests().len();
    (root, server, harness, Instant::now(), count)
}

#[test]
fn retry_after_is_shared_with_manual_sync() {
    let (_root, server, mut harness, completed, count) = start_rate_limited_probe();
    let deadline = completed + harness.schedule.retry_wait(&harness.target, completed);
    let mut normalized = harness.target.clone();
    normalized.endpoint = normalized.endpoint.trim_end_matches('/').to_string();
    normalized.secret = "synthetic-updated-value".into();
    harness.dispatch(CloudJob::Run {
        request_id: 41,
        library_stamp: harness.stamp.clone(),
        action: CloudSyncAction::SyncNow,
        target: normalized,
        expected_library_id: None,
    });
    harness.drain_commands();
    assert!(matches!(
        harness.replies.try_recv(),
        Ok(Msg::CloudSyncProgress {
            request_id: Some(41),
            auto: false,
            progress: fullfold_core::CloudSyncProgress::WaitingForRateLimit { .. },
            ..
        })
    ));
    harness.tick(deadline - Duration::from_millis(1));
    assert_eq!(server.requests().len(), count);
    assert!(harness.replies.try_recv().is_err());

    harness.dispatch(CloudJob::Foreground {
        library_stamp: harness.stamp.clone(),
    });
    harness.drain_commands();
    harness.tick(deadline);
    let (_, auto, _, result) = wait_run_done(&harness.replies, Duration::ZERO).unwrap();
    assert!(!auto && result.is_ok());
    let after = server.requests().len();
    assert!(after > count);
    harness.tick(deadline + Duration::from_secs(1));
    assert_eq!(server.requests().len(), after);
    assert!(harness.replies.try_recv().is_err());
}

#[test]
fn retry_after_survives_reenabling_the_same_service() {
    let (_root, server, mut harness, completed, count) = start_rate_limited_probe();
    harness.dispatch(CloudJob::UpdateSession {
        library_stamp: harness.stamp.clone(),
        target: None,
        auto_sync: false,
        trigger: false,
    });
    harness.drain_commands();
    harness.dispatch(CloudJob::UpdateSession {
        library_stamp: harness.stamp.clone(),
        target: Some(harness.target.clone()),
        auto_sync: true,
        trigger: true,
    });
    harness.drain_commands();
    harness.tick(completed + Duration::from_secs(60));
    assert_eq!(server.requests().len(), count);
}

#[test]
fn retry_after_does_not_block_another_service_or_forget_the_first() {
    let (_root, server_a, mut harness, completed, count_a) = start_rate_limited_probe();
    let server_b = mock::MockDav::start();
    let another = target(&server_b.base_url());
    let backend = harness.runtime.shared.state().backend.clone().unwrap();
    backend
        .cloud_sync_run(
            &another,
            CloudSyncAction::Create,
            &AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    let count_b = server_b.requests().len();
    harness.dispatch(CloudJob::Disconnect {
        library_stamp: harness.stamp.clone(),
    });
    harness.dispatch(CloudJob::UpdateSession {
        library_stamp: harness.stamp.clone(),
        target: Some(another),
        auto_sync: true,
        trigger: true,
    });
    harness.drain_commands();
    harness.tick(Instant::now());
    let (_, auto, _, result) = wait_run_done(&harness.replies, Duration::ZERO).unwrap();
    assert!(auto && result.is_ok());
    assert!(server_b.requests().len() > count_b);
    assert_eq!(server_a.requests().len(), count_a);

    harness.dispatch(CloudJob::Disconnect {
        library_stamp: harness.stamp.clone(),
    });
    harness.dispatch(CloudJob::UpdateSession {
        library_stamp: harness.stamp.clone(),
        target: Some(harness.target.clone()),
        auto_sync: true,
        trigger: true,
    });
    harness.drain_commands();
    harness.tick(completed + Duration::from_secs(60));
    assert_eq!(server_a.requests().len(), count_a);
}

#[test]
fn manual_preemption_does_not_discard_a_retry_after_response() {
    let root = tempfile::tempdir().unwrap();
    let server = mock::MockDav::start();
    let target = target(&server.base_url());
    let backend = create_local_library("rate-preempt", root.path(), &target);
    let mut harness = Harness::new(backend, target);
    harness.drain_commands();
    let count = server.requests().len();
    let (heard, resume) = server.hold_next_header();
    server.fail_next_header(429, Some(240));
    let epoch = harness.runtime.shared.state().auto_epoch;
    thread::scope(|scope| {
        let shared = &harness.runtime.shared;
        let sink = &harness.sink;
        let timing = &harness.timing;
        let schedule = &mut harness.schedule;
        let probe = scope
            .spawn(move || run_auto_once(sink, shared, timing, schedule, epoch, AutoWork::Probe));
        heard.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(
            harness
                .runtime
                .try_handle(Job::CloudSync(CloudJob::Run {
                    request_id: 42,
                    library_stamp: harness.stamp.clone(),
                    action: CloudSyncAction::SyncNow,
                    target: harness.target.clone(),
                    expected_library_id: None,
                }))
                .is_ok()
        );
        resume.send(()).unwrap();
        probe.join().unwrap();
    });
    harness.drain_commands();
    assert_eq!(server.requests().len(), count + 1);
    assert!(
        !harness
            .schedule
            .retry_wait(&harness.target, Instant::now())
            .is_zero()
    );
    assert!(matches!(
        harness.replies.try_recv(),
        Ok(Msg::CloudSyncProgress {
            request_id: Some(42),
            auto: false,
            progress: fullfold_core::CloudSyncProgress::WaitingForRateLimit { .. },
            ..
        })
    ));
    assert!(harness.replies.try_recv().is_err());
}

#[test]
fn disconnect_discards_the_manual_request_waiting_for_retry_after() {
    let (_root, server, mut harness, completed, count) = start_rate_limited_probe();
    harness.dispatch(CloudJob::Run {
        request_id: 43,
        library_stamp: harness.stamp.clone(),
        action: CloudSyncAction::SyncNow,
        target: harness.target.clone(),
        expected_library_id: None,
    });
    harness.drain_commands();
    assert!(matches!(
        harness.replies.try_recv(),
        Ok(Msg::CloudSyncProgress {
            request_id: Some(43),
            auto: false,
            progress: fullfold_core::CloudSyncProgress::WaitingForRateLimit { .. },
            ..
        })
    ));
    assert!(harness.schedule.wait(completed).is_some());
    harness.dispatch(CloudJob::Disconnect {
        library_stamp: harness.stamp.clone(),
    });
    harness.drain_commands();
    harness.tick(completed + Duration::from_secs(300));
    assert_eq!(server.requests().len(), count);
    assert!(harness.replies.try_recv().is_err());
}

#[test]
fn blocked_only_probe_uses_retry_blocked_and_probe_failure_reports_error_kind() {
    let status_enabled = fullfold_core::CloudSyncStatus {
        enabled: true,
        blocked_changes: 2,
        pending_changes: 2,
        ..Default::default()
    };
    assert_eq!(
        auto_action_after_probe(true, None),
        Some(CloudSyncAction::SyncNow)
    );
    assert_eq!(
        auto_action_after_probe(false, Some(&status_enabled)),
        Some(CloudSyncAction::RetryBlocked)
    );
    let no_blocked = fullfold_core::CloudSyncStatus {
        enabled: true,
        blocked_changes: 0,
        pending_changes: 2,
        ..Default::default()
    };
    assert_eq!(auto_action_after_probe(false, Some(&no_blocked)), None);
    let disabled = fullfold_core::CloudSyncStatus {
        enabled: false,
        blocked_changes: 2,
        pending_changes: 2,
        ..Default::default()
    };
    assert_eq!(auto_action_after_probe(false, Some(&disabled)), None);
    assert_eq!(auto_action_after_probe(false, None), None);

    let root = tempfile::tempdir().unwrap();
    let server = mock::MockDav::start();
    let target = target(&server.base_url());
    let backend = create_local_library("probe-report", root.path(), &target);
    let mut harness = Harness::new(backend, target);
    let start = Instant::now();
    harness.bind(start);
    let due = start + harness.schedule.wait(start).unwrap();
    server.fail_next_header(500, None);
    harness.tick(due);
    let mut reported = None;
    let deadline = Instant::now() + Duration::from_secs(1);
    while Instant::now() < deadline {
        if let Ok(Msg::CloudSyncRunDone {
            auto,
            error_kind,
            result,
            ..
        }) = harness.replies.try_recv()
        {
            reported = Some((auto, error_kind, result));
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    let (auto, kind, result) = reported.expect("Probe 失败也必须上报 RunDone");
    assert!(auto && result.is_err());
    assert!(kind.is_some(), "失败回包必须带稳定错误分类");
}

#[test]
fn persisted_retry_floor_job_defers_runs_until_deadline() {
    let root = tempfile::tempdir().unwrap();
    let server = mock::MockDav::start();
    let target = target(&server.base_url());
    let backend = create_local_library("floor-job", root.path(), &target);
    let mut harness = Harness::new(backend, target);
    harness.drain_commands();
    let until_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
        + 120;
    harness.dispatch(CloudJob::RetryFloor {
        library_stamp: harness.stamp.clone(),
        target: harness.target.clone(),
        retry_after_until_ms: until_ms,
    });
    harness.drain_commands();
    let before = server.requests().len();
    harness.dispatch(CloudJob::Run {
        request_id: 71,
        library_stamp: harness.stamp.clone(),
        action: CloudSyncAction::SyncNow,
        target: harness.target.clone(),
        expected_library_id: None,
    });
    harness.drain_commands();
    assert!(matches!(
        harness.replies.try_recv(),
        Ok(Msg::CloudSyncProgress {
            request_id: Some(71),
            auto: false,
            progress: fullfold_core::CloudSyncProgress::WaitingForRateLimit { .. },
            ..
        })
    ));
    harness.tick(Instant::now());
    assert_eq!(server.requests().len(), before, "截止前不得发起同步");
    assert!(harness.replies.try_recv().is_err());
    thread::sleep(Duration::from_millis(140));
    harness.tick(Instant::now());
    let (_, auto, _, result) = wait_run_done(&harness.replies, Duration::from_secs(1))
        .expect("截止后手动运行应执行");
    assert!(!auto && result.is_ok());
}
