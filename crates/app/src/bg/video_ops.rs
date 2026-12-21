//! Background video ops.

use super::*;
use std::sync::Condvar;
use std::time::{Duration, Instant};

/// 「中断并退出」在后台等待活跃下载线程收尾与清理临时文件的上限。
pub(crate) const VIDEO_ABORT_CLEANUP_TIMEOUT: Duration = Duration::from_millis(1500);

/// 跟踪后台视频下载线程：线程启动前登记 guard，退出时 Drop 递减并唤醒等待方。
#[derive(Default)]
pub(crate) struct VideoDownloadTracker {
    active: Mutex<usize>,
    idle: Condvar,
}

pub(crate) struct VideoDownloadGuard(Arc<VideoDownloadTracker>);

impl VideoDownloadTracker {
    pub(crate) fn begin(self: &Arc<Self>) -> VideoDownloadGuard {
        let mut active = self
            .active
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *active += 1;
        VideoDownloadGuard(Arc::clone(self))
    }

    /// 有界等待全部下载线程退出；返回 `true` 表示在时限内已全部停止。
    pub(crate) fn wait_idle(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut active = self
            .active
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        while *active > 0 {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return false;
            }
            let (guard, wait) = self
                .idle
                .wait_timeout(active, remaining)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            active = guard;
            if wait.timed_out() && *active > 0 {
                return false;
            }
        }
        true
    }
}

impl Drop for VideoDownloadGuard {
    fn drop(&mut self) {
        let mut active = self
            .0
            .active
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *active = (*active).saturating_sub(1);
        if *active == 0 {
            self.0.idle.notify_all();
        }
    }
}

impl Worker {
    pub(super) fn run_video_ops(&mut self, job: Job) {
        match job {
            #[cfg(not(target_family = "wasm"))]
            Job::SaveCapture {
                library_stamp,
                payload,
                reply,
            } => {
                // 在独立线程执行捕获（避免偶发外链下载阻塞主后台查询队列）
                match &self.backend {
                    Some(b) => {
                        let backend_stamp = backend_library_stamp(b);
                        if backend_stamp != library_stamp {
                            let _ = reply.send(Err("图库已切换，捕获请求已取消".into()));
                            return;
                        }
                        let backend = b.clone();
                        let tx = self.tx.clone();
                        let _ = thread::Builder::new()
                            .name("fullfold-capture".into())
                            .spawn(move || {
                                // 若为文章剪藏且命中已有同来源旧条目，先运行差异与批注保留评估算法：
                                // 检测到新变化（或显式重抓）时，弹出询问弹窗由用户决定「覆盖当前剪藏」或「新建一个剪藏」。
                                if payload.kind == CaptureKind::Article
                                    && let Ok(Some(existing_id)) =
                                        backend.find_article_by_source_url(&payload.source.url)
                                    && let Ok(preview) =
                                        backend.preview_article_recapture(&existing_id, &payload)
                                    && (preview.has_any_changes() || payload.refresh)
                                {
                                    let Ok(item) = backend.item(&existing_id) else {
                                        let _ = reply.send(Err(
                                            "读取旧剪藏失败，无法确认重新抓取".into(),
                                        ));
                                        return;
                                    };
                                    let item_title = item.title.clone();
                                    let item_version = item_version_token(&item);
                                    let request_id = next_recapture_request_id();
                                    crate::logging::line(
                                        "info",
                                        &format!(
                                            "[recapture] prompt item={} request={} refresh={} changed={}",
                                            existing_id,
                                            request_id,
                                            payload.refresh,
                                            preview.has_any_changes()
                                        ),
                                    );
                                    let _ = tx.send(Msg::RecapturePrompt {
                                        library_stamp: backend_stamp.clone(),
                                        request_id,
                                        item_version,
                                        item_id: existing_id.clone(),
                                        item_title,
                                        payload,
                                        preview,
                                    });
                                    let _ =
                                        reply.send(Ok(recapture_ops::recapture_prompt_report(existing_id)));
                                    return;
                                }
                                let mut noop = |_: ImportProgress| {};
                                let result = backend.save_capture(&payload, &mut noop).map_err(err);
                                if let Ok(report) = &result {
                                    let _ = tx.send(Msg::CaptureSaved {
                                        library_stamp: backend_stamp,
                                        accepted: report.accepted,
                                        duplicates: report.duplicates,
                                        kind: payload.kind,
                                    });
                                }
                                let _ = reply.send(result);
                            });
                    }
                    None => {
                        let _ = reply.send(Err(crate::i18n::t("尚未打开图库").into()));
                    }
                }
            }
            #[cfg(not(target_family = "wasm"))]
            Job::ApplyRecapture {
                library_stamp,
                request_id,
                item_version,
                item_id,
                payload,
                choice,
            } => recapture_ops::spawn_apply_recapture(
                &self.backend,
                &self.tx,
                library_stamp,
                request_id,
                item_version,
                item_id,
                payload,
                choice,
            ),
            Job::VideoProbeAndSave { url } => match &self.backend {
                Some(b) => {
                    let backend = b.clone();
                    let tx = self.tx.clone();
                    let _ = thread::Builder::new()
                        .name("fullfold-video-intake".into())
                        .spawn(move || {
                            enum ProbeFailure {
                                EngineMissing,
                                Failed(String),
                            }
                            let result = (|| -> std::result::Result<
                                VideoIntakeNotice,
                                ProbeFailure,
                            > {
                                use fullfold_core::video::VideoError as V;
                                let tools =
                                    crate::video_extras::resolved_probe_toolset().map_err(
                                        |_| ProbeFailure::EngineMissing,
                                    )?;
                                let probe = fullfold_core::video::probe_url(&tools, &url, None)
                                    .map_err(|error| {
                                        // 原始 stderr 只进日志，界面只给人话。
                                        eprintln!("[video] probe failed url={url}: {error}");
                                        if matches!(error, V::EngineMissing(_)) {
                                            ProbeFailure::EngineMissing
                                        } else {
                                            ProbeFailure::Failed(
                                                crate::video_intake::download_error_text(&error),
                                            )
                                        }
                                    })?;
                                let request = fullfold_core::video::VideoClippingRequest {
                                    page_url: probe.webpage_url.clone().unwrap_or(url),
                                    media_url: None,
                                    title: probe.title.clone(),
                                    poster: probe.thumbnail_url.clone(),
                                    platform: probe.platform.clone(),
                                    captured_at: None,
                                    duration_ms: Some(probe.duration_ms),
                                    expected_bytes: probe.expected_bytes,
                                    tags: Vec::new(),
                                    folders: Vec::new(),
                                };
                                let outcome = backend
                                    .save_video_clipping(&request)
                                    .map_err(|error| ProbeFailure::Failed(error.to_string()))?;
                                Ok(VideoIntakeNotice {
                                    id: outcome.id,
                                    title: probe.title,
                                    duplicate: outcome.duplicate,
                                    expected_bytes: probe.expected_bytes,
                                    auto_download: false,
                                })
                            })();
                            match result {
                                Ok(notice) => {
                                    let _ = tx.send(Msg::VideoIntakeDone { result: Ok(notice) });
                                }
                                Err(ProbeFailure::EngineMissing) => {
                                    let _ = tx.send(Msg::VideoEngineRequired {
                                        message: crate::i18n::t("粘贴视频链接需要视频引擎：安装后即可自动解析标题、封面并入库。").to_string(),
                                    });
                                }
                                Err(ProbeFailure::Failed(reason)) => {
                                    let _ = tx.send(Msg::VideoIntakeDone { result: Err(reason) });
                                }
                            }
                        });
                }
                None => {
                    let _ = self.tx.send(Msg::VideoIntakeDone {
                        result: Err(crate::i18n::t("尚未打开图库").into()),
                    });
                }
            },
            Job::VideoBridgeIntake {
                request,
                job_id,
                reply,
            } => match &self.backend {
                Some(b) => {
                    let backend = b.clone();
                    let tx = self.tx.clone();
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
                            };
                            match backend.save_video_clipping(&core_request) {
                                Ok(outcome) => {
                                    // 先告知桥已真正落盘（HTTP 202），随后通知主界面刷新。
                                    let _ = reply.send(Ok(()));
                                    let _ = tx.send(Msg::VideoIntakeDone {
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
                                    let reason =
                                        crate::video_intake::download_error_text(&error);
                                    eprintln!(
                                        "[bridge] video intake failed job={job_id}: {error}"
                                    );
                                    let _ = reply.send(Err(reason.clone()));
                                    let _ = tx.send(Msg::VideoIntakeFailed { title, reason });
                                }
                            }
                        });
                }
                None => {
                    let reason = crate::i18n::t("桌面端尚未打开图库：先在 Fullfold 里打开或新建图库，再从浏览器重试。").to_string();
                    eprintln!("[bridge] video intake skipped job={job_id}: 尚未打开图库");
                    let _ = reply.send(Err(reason.clone()));
                    let _ = self.tx.send(Msg::VideoIntakeFailed {
                        title: crate::i18n::t("浏览器「存视频」").to_string(),
                        reason,
                    });
                }
            },
            Job::VideoDownload {
                id,
                video_id,
                key_video_id,
                cancel,
                cookie,
                cookies,
                force,
            } => match &self.backend {
                Some(b) => {
                    let backend = b.clone();
                    let tx = self.tx.clone();
                    let tracker_guard = self.video_downloads.begin();
                    let _ = thread::Builder::new()
                        .name("fullfold-video-download".into())
                        .spawn(move || {
                            let _tracker_guard = tracker_guard;
                            let outcome = (|| -> std::result::Result<
                                fullfold_core::video::VideoDownloadSummary,
                                (String, bool),
                            > {
                                let tools = crate::video_extras::resolved_toolset_for_worker()
                                    .map_err(|error| {
                                        let cancelled = matches!(
                                            error,
                                            fullfold_core::video::VideoError::Cancelled
                                        );
                                        (
                                            crate::video_intake::download_error_text(&error),
                                            cancelled,
                                        )
                                    })?;
                                let options = fullfold_core::video::VideoDownloadOptions {
                                    cookie_header: cookie,
                                    cookies,
                                    force,
                                };
                                let mut last_sent = 0u64;
                                let mut last_phase = "";
                                let mut last_emit = std::time::Instant::now()
                                    - std::time::Duration::from_secs(1);
                                let mut on_event = |event: fullfold_core::video::VideoDownloadEvent| {
                                    use fullfold_core::video::{
                                        VideoDownloadEvent, VideoPhase,
                                    };
                                    let (phase, downloaded, total, speed_bps) = match event {
                                        VideoDownloadEvent::Phase(VideoPhase::Resolving) => {
                                            ("resolve", last_sent, None, None)
                                        }
                                        VideoDownloadEvent::Phase(VideoPhase::Downloading) => {
                                            ("download", last_sent, None, None)
                                        }
                                        VideoDownloadEvent::Phase(VideoPhase::Finalizing) => {
                                            ("finalize", last_sent, None, None)
                                        }
                                        VideoDownloadEvent::Progress {
                                            downloaded,
                                            total,
                                            speed_bps,
                                        } => ("download", downloaded, total, speed_bps),
                                        VideoDownloadEvent::Retry { .. } => {
                                            ("retry", last_sent, None, None)
                                        }
                                    };
                                    // 进度回执节流：每 128KB、每 200ms 或阶段切换立刻推送。
                                    let big_step =
                                        downloaded.saturating_sub(last_sent) >= 128 * 1024;
                                    let phase_change = phase != last_phase;
                                    let time_step = last_emit.elapsed()
                                        >= std::time::Duration::from_millis(200);
                                    if big_step
                                        || phase_change
                                        || time_step
                                        || (last_sent == 0 && downloaded > 0)
                                    {
                                        last_sent = downloaded;
                                        last_phase = phase;
                                        last_emit = std::time::Instant::now();
                                        let _ = tx.send(Msg::VideoDownloadProgress {
                                            id: id.clone(),
                                            video_id: key_video_id.clone(),
                                            phase,
                                            downloaded,
                                            total,
                                            speed_bps,
                                        });
                                    }
                                };
                                let download_res = match video_id.as_deref() {
                                    Some(vid) if !vid.is_empty() => backend.download_video_at(
                                        &id,
                                        vid,
                                        &tools,
                                        &options,
                                        &cancel,
                                        &mut on_event,
                                    ),
                                    _ => backend.download_video(
                                        &id,
                                        &tools,
                                        &options,
                                        &cancel,
                                        &mut on_event,
                                    ),
                                };
                                match download_res {
                                    Ok(summary) => Ok(summary),
                                    Err(error) => {
                                        // 原始错误只进日志；界面给中文人话与重试指引。
                                        eprintln!(
                                            "[video] download failed id={id} vid={:?}: {error}",
                                            video_id
                                        );
                                        let cancelled = matches!(
                                            error,
                                            fullfold_core::video::VideoError::Cancelled
                                        );
                                        Err((
                                            crate::video_intake::download_error_text(&error),
                                            cancelled,
                                        ))
                                    }
                                }
                            })();
                            let (result, cancelled) = match outcome {
                                Ok(summary) => (Ok(summary), false),
                                Err((message, cancelled)) => (Err(message), cancelled),
                            };
                            let _ = tx.send(Msg::VideoDownloadDone {
                                id,
                                video_id: key_video_id,
                                result,
                                cancelled,
                            });
                        });
                }
                None => {
                    let _ = self.tx.send(Msg::VideoDownloadDone {
                        id,
                        video_id: key_video_id,
                        result: Err(crate::i18n::t("尚未打开图库").into()),
                        cancelled: false,
                    });
                }
            },
            Job::VideoEnginesStatus => {
                let dir = crate::video_extras::engines_dir();
                let mut rows = Vec::new();
                for tool in [
                    fullfold_core::video::EngineTool::YtDlp,
                    fullfold_core::video::EngineTool::Ffmpeg,
                ] {
                    let preview = fullfold_core::video::engine_preview(tool);
                    let installed = fullfold_core::video::installed_engine(tool, &dir);
                    let system_path = if installed.is_none() {
                        crate::video_extras::system_tool(tool)
                    } else {
                        None
                    };
                    rows.push(VideoEngineRow {
                        tool,
                        installed: installed.is_some(),
                        kind: installed.as_ref().map(|(_, kind)| *kind),
                        path: installed.map(|(path, _)| path),
                        system_path,
                        version: preview.as_ref().map(|p| p.version.clone()),
                        bytes: preview.and_then(|p| p.bytes),
                    });
                }
                let _ = self.tx.send(Msg::VideoEnginesReport {
                    result: Ok(VideoEnginesReport { dir, rows }),
                });
            }
            Job::VideoEnginesInstall { tool, cancel } => {
                let dir = crate::video_extras::engines_dir();
                let tx = self.tx.clone();
                // 磁盘空间预检：引擎包体积已知时先确认放得下，避免下到一半写满盘。
                if let Some(preview) = fullfold_core::video::engine_preview(tool)
                    && let Some(bytes) = preview.bytes
                    && let Some(free) = crate::video_extras::free_bytes(&dir)
                {
                    let margin = 256 * 1024 * 1024u64;
                    if free < bytes.saturating_add(margin) {
                        let _ = tx.send(Msg::VideoEngineInstalled {
                            tool,
                            result: Err(crate::i18n::tf("磁盘空间不足：安装{}约需 {}，当前可用 {}。清理磁盘后重试。", &[("0", format!("{}", tool.label())), ("1", format!("{}", crate::video_intake::bytes_label(
                                    bytes.saturating_add(margin)
                                ))), ("2", format!("{}", crate::video_intake::bytes_label(free)))])),
                        });
                        return;
                    }
                }
                let _ = thread::Builder::new()
                    .name("fullfold-video-engine-install".into())
                    .spawn(move || {
                        let mut last_sent = 0u64;
                        let result = fullfold_core::video::ensure_engine_with_cancel(
                            tool,
                            &dir,
                            &fullfold_core::video::EngineInstallOptions::default(),
                            &cancel,
                            &mut |event| {
                                use fullfold_core::video::EngineInstallEvent as E;
                                let (stage, downloaded, total) = match event {
                                    E::Downloading {
                                        downloaded, total, ..
                                    } => ("download", downloaded, total),
                                    E::Verifying => ("verify", last_sent, None),
                                    E::Extracting => ("extract", last_sent, None),
                                    E::Retry { .. } => ("retry", last_sent, None),
                                };
                                let big_step =
                                    downloaded.saturating_sub(last_sent) >= 128 * 1024;
                                let phase_change = !matches!(stage, "download");
                                if big_step || phase_change {
                                    last_sent = downloaded;
                                    let _ = tx.send(Msg::VideoEngineProgress {
                                        tool,
                                        stage,
                                        downloaded,
                                        total,
                                    });
                                }
                            },
                        )
                        .map_err(|error| {
                            crate::video_intake::engine_error_text(&error)
                        });
                        let _ = tx.send(Msg::VideoEngineInstalled { tool, result });
                    });
            }
            Job::VideoEngineImport { tool, path } => {
                let dir = crate::video_extras::engines_dir();
                let tx = self.tx.clone();
                let _ = thread::Builder::new()
                    .name("fullfold-video-engine-import".into())
                    .spawn(move || {
                        let result = fullfold_core::video::install_from_file(tool, &path, &dir)
                            .map_err(|error| crate::video_intake::engine_error_text(&error));
                        let _ = tx.send(Msg::VideoEngineImported { tool, result });
                    });
            }
            Job::ProxyTest { config } => {
                let tx = self.tx.clone();
                let _ = thread::Builder::new()
                    .name("fullfold-proxy-test".into())
                    .spawn(move || {
                        // 校验通过后立刻生效：测试按钮本身就是「保存并验证」。
                        fullfold_core::net::set_proxy_config(config);
                        let result =
                            fullfold_core::net::probe_connectivity().map(|status| {
                                crate::i18n::tf("网络连接正常（HTTP {status}）", &[("status", format!("{}", status))])
                            });
                        let _ = tx.send(Msg::ProxyTestResult { result });
                    });
            }
            Job::OpenItemFromBridge { id } => {
                let _ = self.tx.send(Msg::BridgeOpenItem { id });
            }
            Job::DeleteVideoFile { id, video_id } => {
                let result = match &self.backend {
                    Some(b) => b
                        .delete_video_file(&id, video_id.as_deref())
                        .map_err(err),
                    None => Err(crate::i18n::t("尚未打开图库").into()),
                };
                let _ = self.tx.send(Msg::VideoFileDeleted {
                    id,
                    video_id,
                    result,
                });
            }
            Job::CleanupVideoPartials(ids) => {
                let backend = self.backend.clone();
                let (all_stopped, cleaned) = recapture_ops::wait_for_video_downloads_and_cleanup(
                    &self.video_downloads,
                    VIDEO_ABORT_CLEANUP_TIMEOUT,
                    || {
                        backend
                            .as_ref()
                            .map(|b| b.cleanup_video_partials(&ids))
                            .unwrap_or(0)
                    },
                );
                let _ = self.tx.send(Msg::VideoCloseCleanupDone {
                    all_stopped,
                    cleaned,
                });
            }
            Job::BridgePairRequest { request } => {
                let _ = self.tx.send(Msg::BridgePairRequest { request });
            }

            Job::BodyBackfill => {
                if let Some(b) = &self.backend {
                    let backend = b.clone();
                    let tx = self.tx.clone();
                    // 独立线程：与查询/列表并行，批间让出，不占后台查询队列。
                    let _ = thread::Builder::new()
                        .name("fullfold-body-backfill".into())
                        .spawn(move || {
                            let started = std::time::Instant::now();
                            let mut indexed = 0usize;
                            let mut batch = 0usize;
                            loop {
                                batch += 1;
                                // 每批 64 条：单次持有索引锁约 0.1–0.3s，回填期间查询不被长批卡住；
                                // 批间让出 20ms，可随时被进程退出打断（游标与内容落库即续跑）。
                                match backend.backfill_body_step(64) {
                                    Ok(0) => break,
                                    Ok(n) => {
                                        indexed += n;
                                        crate::logging::line(
                                            "info",
                                            &format!(
                                                "body-backfill batch={batch} indexed={n} total={indexed} elapsed={}ms",
                                                started.elapsed().as_millis()
                                            ),
                                        );
                                        // 批间让出磁盘与索引锁，回填期间界面查询不受挤占。
                                        std::thread::sleep(std::time::Duration::from_millis(20));
                                    }
                                    Err(e) => {
                                        crate::logging::line(
                                            "warn",
                                            &format!("body-backfill failed at batch={batch}: {e}"),
                                        );
                                        break;
                                    }
                                }
                            }
                            let _ = tx.send(Msg::BodyBackfillDone {
                                indexed,
                                ms: started.elapsed().as_millis() as u64,
                            });
                        });
                } else {
                    let _ = self.tx.send(Msg::BodyBackfillDone { indexed: 0, ms: 0 });
                }
            }
            Job::PaletteBackfill => {
                if let Some(b) = &self.backend {
                    let backend = b.clone();
                    let tx = self.tx.clone();
                    // 独立线程：逐条解码与写入不占用后台查询队列，批间让出磁盘与索引锁。
                    let _ = thread::Builder::new()
                        .name("fullfold-palette-backfill".into())
                        .spawn(move || {
                            let started = std::time::Instant::now();
                            let mut updated = 0usize;
                            let mut batch = 0usize;
                            loop {
                                batch += 1;
                                // 每批 8 条：单批解码 / 写盘耗时短，前台查询最多短暂等待单条索引写。
                                match backend.backfill_palette_step(8) {
                                    Ok(0) => break,
                                    Ok(n) => {
                                        updated += n;
                                        crate::logging::line(
                                            "info",
                                            &format!(
                                                "palette-backfill batch={batch} updated={n} total={updated} elapsed={}ms",
                                                started.elapsed().as_millis()
                                            ),
                                        );
                                        std::thread::sleep(std::time::Duration::from_millis(25));
                                    }
                                    Err(e) => {
                                        crate::logging::line(
                                            "warn",
                                            &format!("palette-backfill failed at batch={batch}: {e}"),
                                        );
                                        break;
                                    }
                                }
                            }
                            let _ = tx.send(Msg::PaletteBackfillDone {
                                updated,
                                ms: started.elapsed().as_millis() as u64,
                            });
                        });
                } else {
                    let _ = self.tx.send(Msg::PaletteBackfillDone { updated: 0, ms: 0 });
                }
            }
            Job::Rescan => {
                let result = match &self.backend {
                    Some(b) => {
                        let mut noop = |_: ImportProgress| {};
                        b.rescan(&mut noop).map_err(err)
                    }
                    None => Err(crate::i18n::t("尚未打开图库").into()),
                };
                let _ = self.tx.send(Msg::Rescanned(result));
            }
            _ => unreachable!("job dispatched to wrong worker"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recapture_prompt_reply_is_non_blocking_duplicate_report() {
        let report = recapture_ops::recapture_prompt_report("cap_old".into());
        assert_eq!(report.accepted, 0);
        assert_eq!(report.duplicates, 1);
        assert_eq!(report.items, vec!["cap_old".to_string()]);
    }

    #[test]
    fn abort_waits_for_active_download_to_stop_then_cleans_partials() {
        let dir = tempfile::tempdir().unwrap();
        let files = dir.path().join("files");
        std::fs::create_dir_all(files.join(".video-dl")).unwrap();
        std::fs::write(files.join(".video-dl/dl.mp4.part"), b"partial").unwrap();
        std::fs::write(files.join(".download.lock"), b"lock").unwrap();
        std::fs::write(files.join("v1.mp4.part"), b"partial").unwrap();

        let tracker = Arc::new(VideoDownloadTracker::default());
        let guard = tracker.begin();
        let cancel = Arc::new(AtomicBool::new(false));
        let events = Arc::new(Mutex::new(Vec::<&'static str>::new()));
        let cancel_thread = cancel.clone();
        let events_thread = events.clone();
        let handle = thread::spawn(move || {
            // 模拟在飞下载线程：取消旗标置位前后都持有 guard，直到收尾完成才释放。
            while !cancel_thread.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(2));
            }
            std::thread::sleep(Duration::from_millis(30));
            events_thread.lock().unwrap().push("download-stopped");
            drop(guard);
        });

        cancel.store(true, Ordering::Relaxed);
        let events_cleanup = events.clone();
        let (all_stopped, cleaned) = recapture_ops::wait_for_video_downloads_and_cleanup(
            &tracker,
            Duration::from_millis(1000),
            || {
                events_cleanup.lock().unwrap().push("cleanup");
                fullfold_core::video::cleanup_partials_in_files_dir(&files)
            },
        );
        handle.join().unwrap();

        assert!(all_stopped, "活跃下载线程必须在时限内停稳");
        assert_eq!(cleaned, 3);
        assert!(!files.join(".video-dl").exists());
        assert!(!files.join(".download.lock").exists());
        assert!(!files.join("v1.mp4.part").exists());
        assert_eq!(&*events.lock().unwrap(), &["download-stopped", "cleanup"]);
    }

    #[test]
    fn abort_timeout_leaves_active_artifacts_for_next_open_recovery() {
        let tracker = Arc::new(VideoDownloadTracker::default());
        let _guard = tracker.begin();
        let cleanup_ran = Arc::new(AtomicBool::new(false));
        let flag = cleanup_ran.clone();
        let started = Instant::now();
        let (all_stopped, cleaned) =
            recapture_ops::wait_for_video_downloads_and_cleanup(&tracker, Duration::from_millis(100), || {
                flag.store(true, Ordering::Relaxed);
                7
            });
        let elapsed = started.elapsed();
        assert!(!all_stopped, "超时应明确回报未全部停稳");
        assert_eq!(cleaned, 0, "未停稳时不得清理仍在使用的目录或锁");
        assert!(
            !cleanup_ran.load(Ordering::Relaxed),
            "超时必须保留可恢复的下载租约，由下次启动维护回收"
        );
        // Windows 条件变量超时受系统时钟粒度影响可能略早返回，只断言「确实等待过」与「有界」，
        // 不把下限卡在 25ms 这类贴近系统 tick 的数值上。
        assert!(elapsed >= Duration::from_millis(5), "应等待而不是立即返回：{elapsed:?}");
        assert!(
            elapsed < Duration::from_millis(1000),
            "超时兜底不得无限阻塞退出：{elapsed:?}"
        );
    }
}
