//! Background video ops.

use super::*;

impl Worker {
    pub(super) fn run_video_ops(&mut self, job: Job) {
        match job {
            #[cfg(not(target_family = "wasm"))]
            Job::SaveCapture { payload, reply } => {
                // 在独立线程执行捕获（避免偶发外链下载阻塞主后台查询队列）
                match &self.backend {
                    Some(b) => {
                        let backend = b.clone();
                        let tx = self.tx.clone();
                        let _ = thread::Builder::new()
                            .name("fullfold-capture".into())
                            .spawn(move || {
                                let mut noop = |_: ImportProgress| {};
                                let result = backend.save_capture(&payload, &mut noop).map_err(err);
                                if let Ok(report) = &result {
                                    let _ = tx.send(Msg::CaptureSaved {
                                        accepted: report.accepted,
                                        duplicates: report.duplicates,
                                    });
                                }
                                let _ = reply.send(result);
                            });
                    }
                    None => {
                        let _ = reply.send(Err("尚未打开图库".into()));
                    }
                }
            }
            Job::VideoProbeAndSave { url } => match &self.backend {
                Some(b) => {
                    let backend = b.clone();
                    let tx = self.tx.clone();
                    let _ = thread::Builder::new()
                        .name("fullfold-video-intake".into())
                        .spawn(move || {
                            let result = (|| -> std::result::Result<VideoIntakeNotice, String> {
                                let tools = crate::video_extras::installed_probe_toolset()?;
                                let probe = fullfold_core::video::probe_url(&tools, &url, None)
                                    .map_err(|error| error.to_string())?;
                                let request = fullfold_core::video::VideoClippingRequest {
                                    page_url: probe.webpage_url.clone().unwrap_or(url),
                                    media_url: None,
                                    title: probe.title.clone(),
                                    poster: probe.thumbnail_url.clone(),
                                    platform: probe.platform.clone(),
                                    captured_at: None,
                                    duration_ms: Some(probe.duration_ms),
                                    expected_bytes: probe.expected_bytes,
                                };
                                let outcome = backend
                                    .save_video_clipping(&request)
                                    .map_err(|error| error.to_string())?;
                                Ok(VideoIntakeNotice {
                                    id: outcome.id,
                                    title: probe.title,
                                    duplicate: outcome.duplicate,
                                    expected_bytes: probe.expected_bytes,
                                })
                            })();
                            let _ = tx.send(Msg::VideoIntakeDone { result });
                        });
                }
                None => {
                    let _ = self.tx.send(Msg::VideoIntakeDone {
                        result: Err("尚未打开图库".into()),
                    });
                }
            },
            Job::VideoBridgeIntake { request, job_id } => match &self.backend {
                Some(b) => {
                    let backend = b.clone();
                    let tx = self.tx.clone();
                    let _ = thread::Builder::new()
                        .name("fullfold-video-bridge".into())
                        .spawn(move || {
                            let platform = match request.platform {
                                fullfold_bridge::VideoPlatform::X => "x",
                                fullfold_bridge::VideoPlatform::Weibo => "weibo",
                                fullfold_bridge::VideoPlatform::Xiaohongshu => "xiaohongshu",
                                fullfold_bridge::VideoPlatform::Generic => "generic",
                            };
                            let core_request = fullfold_core::video::VideoClippingRequest {
                                page_url: request.page_url,
                                media_url: request.media_url,
                                title: request.title,
                                poster: request.poster,
                                platform: Some(platform.to_string()),
                                captured_at: Some(request.captured_at),
                                duration_ms: None,
                                expected_bytes: None,
                            };
                            match backend.save_video_clipping(&core_request) {
                                Ok(outcome) => {
                                    let _ = tx.send(Msg::VideoIntakeDone {
                                        result: Ok(VideoIntakeNotice {
                                            id: outcome.id,
                                            title: core_request.title,
                                            duplicate: outcome.duplicate,
                                            expected_bytes: None,
                                        }),
                                    });
                                }
                                // 契约：桥「存视频」入库失败只写日志，不回显给扩展。
                                Err(error) => {
                                    eprintln!("[bridge] video intake failed job={job_id}: {error}");
                                }
                            }
                        });
                }
                None => {
                    eprintln!("[bridge] video intake skipped job={job_id}: 尚未打开图库");
                }
            },
            Job::VideoDownload { id, cancel, cookie } => match &self.backend {
                Some(b) => {
                    let backend = b.clone();
                    let tx = self.tx.clone();
                    let _ = thread::Builder::new()
                        .name("fullfold-video-download".into())
                        .spawn(move || {
                            let result = (|| -> std::result::Result<
                                fullfold_core::video::VideoDownloadSummary,
                                String,
                            > {
                                let tools = crate::video_extras::installed_toolset()?;
                                let options = fullfold_core::video::VideoDownloadOptions {
                                    cookie_header: cookie,
                                };
                                let mut last_sent = 0u64;
                                backend
                                    .download_video(&id, &tools, &options, &cancel, &mut |event| {
                                        use fullfold_core::video::{
                                            VideoDownloadEvent, VideoPhase,
                                        };
                                        let (phase, downloaded, total) = match event {
                                            VideoDownloadEvent::Phase(VideoPhase::Downloading) => {
                                                ("download", last_sent, None)
                                            }
                                            VideoDownloadEvent::Phase(VideoPhase::Remuxing) => {
                                                ("remux", last_sent, None)
                                            }
                                            VideoDownloadEvent::Progress {
                                                downloaded,
                                                total,
                                            } => ("download", downloaded, total),
                                            // 重试提示走 CLI / 日志；卡片进度不因重试刷新。
                                            VideoDownloadEvent::Retry { .. } => return,
                                        };
                                        // 进度回执节流到 1MB 粒度，避免大文件刷爆消息通道。
                                        let big_step =
                                            downloaded.saturating_sub(last_sent) >= 1024 * 1024;
                                        let phase_change = matches!(phase, "remux");
                                        if big_step || phase_change {
                                            last_sent = downloaded;
                                            let _ = tx.send(Msg::VideoDownloadProgress {
                                                id: id.clone(),
                                                phase,
                                                downloaded,
                                                total,
                                            });
                                        }
                                    })
                                    .map_err(|error| {
                                        // 原始错误只进日志；界面给中文人话与重试指引。
                                        eprintln!(
                                            "[video] download failed id={id}: {error}"
                                        );
                                        crate::video_intake::download_error_text(&error)
                                    })
                            })();
                            let _ = tx.send(Msg::VideoDownloadDone { id, result });
                        });
                }
                None => {
                    let _ = self.tx.send(Msg::VideoDownloadDone {
                        id,
                        result: Err("尚未打开图库".into()),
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
                    let installed = fullfold_core::video::is_installed(tool, &dir);
                    let path = if installed {
                        let mut skip = |_: fullfold_core::video::EngineInstallEvent| {};
                        fullfold_core::video::ensure_engine(
                            tool,
                            &dir,
                            &fullfold_core::video::EngineInstallOptions::default(),
                            &mut skip,
                        )
                        .ok()
                    } else {
                        None
                    };
                    rows.push(VideoEngineRow {
                        tool,
                        installed,
                        path,
                        version: preview.as_ref().map(|p| p.version.clone()),
                        bytes: preview.and_then(|p| p.bytes),
                    });
                }
                let _ = self.tx.send(Msg::VideoEnginesReport {
                    result: Ok(VideoEnginesReport { dir, rows }),
                });
            }
            Job::VideoEnginesInstall { tool } => {
                let dir = crate::video_extras::engines_dir();
                let tx = self.tx.clone();
                let _ = thread::Builder::new()
                    .name("fullfold-video-engine-install".into())
                    .spawn(move || {
                        let mut last_sent = 0u64;
                        let result = fullfold_core::video::ensure_engine(
                            tool,
                            &dir,
                            &fullfold_core::video::EngineInstallOptions::default(),
                            &mut |event| {
                                use fullfold_core::video::EngineInstallEvent as E;
                                let (stage, downloaded, total) = match event {
                                    E::Downloading { downloaded, total } => {
                                        ("download", downloaded, total)
                                    }
                                    E::Verifying => ("verify", last_sent, None),
                                    E::Extracting => ("extract", last_sent, None),
                                    E::Retry { .. } => ("retry", last_sent, None),
                                };
                                let big_step =
                                    downloaded.saturating_sub(last_sent) >= 1024 * 1024;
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
                        .map_err(|error| error.to_string());
                        let _ = tx.send(Msg::VideoEngineInstalled { tool, result });
                    });
            },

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
            Job::Rescan => {
                let result = match &self.backend {
                    Some(b) => {
                        let mut noop = |_: ImportProgress| {};
                        b.rescan(&mut noop).map_err(err)
                    }
                    None => Err("尚未打开图库".into()),
                };
                let _ = self.tx.send(Msg::Rescanned(result));
            }
            _ => unreachable!("job dispatched to wrong worker"),
        }
    }
}
