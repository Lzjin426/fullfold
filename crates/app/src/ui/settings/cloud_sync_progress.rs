//! Shared progress block for connection, upload, and catalog publication.

use std::time::Duration;

use fullfold_core::{CloudSyncProgress, CloudSyncPushPhase, CloudSyncPushProgress};

use super::cloud_sync::{cloud_note, cloud_strong, ct, ctf, format_cloud_bytes};
use super::rows::settings_progress_bar;
use super::*;
use crate::state::cloud_sync::CloudSyncProgressView;

fn format_duration(duration: Duration) -> String {
    let seconds = duration.as_secs();
    let minutes = seconds / 60;
    if minutes >= 60 {
        format!("{}:{:02}:{:02}", minutes / 60, minutes % 60, seconds % 60)
    } else {
        format!("{minutes:02}:{:02}", seconds % 60)
    }
}

fn format_speed(bytes_per_second: f64) -> String {
    const MB: f64 = 1024. * 1024.;
    if bytes_per_second < MB * 0.01 {
        "<0.01 MB/s".to_string()
    } else {
        format!("{:.2} MB/s", bytes_per_second / MB)
    }
}

fn batch_fraction(push: CloudSyncPushProgress) -> Option<f64> {
    let (done, total) = match push.phase {
        CloudSyncPushPhase::PublishingCatalog(Some(progress)) => {
            (progress.written as u64, progress.total as u64)
        }
        CloudSyncPushPhase::PublishingCatalog(None)
        | CloudSyncPushPhase::PublishingBatch
        | CloudSyncPushPhase::Archiving => return None,
        _ if push.attachment_bytes_total > 0 => {
            (push.attachment_bytes_ready, push.attachment_bytes_total)
        }
        _ => (push.items_ready as u64, push.items_total as u64),
    };
    (total > 0).then(|| done.min(total) as f64 / total as f64)
}

fn phase_text(view: &CloudSyncProgressView, now: Instant) -> String {
    let batch = |label, batch: usize| ctf(label, &[("0", batch.to_string())]);
    match view.step {
        CloudSyncProgress::Connecting => ct("正在验证连接并准备同步…"),
        CloudSyncProgress::Pulling => ct("正在拉取云端变更…"),
        CloudSyncProgress::RetryingBlocked => ct("正在重试被隔离的超限条目…"),
        CloudSyncProgress::WaitingForRateLimit { .. } => {
            let duration = view.waiting_for_rate_limit(now).unwrap_or_default();
            let seconds = duration
                .as_secs()
                .saturating_add(u64::from(duration.subsec_nanos() > 0));
            if seconds == 0 {
                ct("正在等待同步任务开始…")
            } else {
                ctf("云端限流，约 {} 秒后继续…", &[("0", seconds.to_string())])
            }
        }
        CloudSyncProgress::CheckingStatus => ct("正在确认同步结果…"),
        CloudSyncProgress::PreparingPush { batch: number } => {
            batch("正在准备上传（第 {} 批）…", number)
        }
        CloudSyncProgress::Pushing(push) => {
            let label = match push.phase {
                CloudSyncPushPhase::Attachments => "正在处理附件（第 {} 批）…",
                CloudSyncPushPhase::PublishingBatch => "正在发布本地变更（第 {} 批）…",
                CloudSyncPushPhase::PublishingCatalog(_) => "正在更新云端目录（第 {} 批）…",
                CloudSyncPushPhase::Archiving => "正在保存同步结果（第 {} 批）…",
                CloudSyncPushPhase::Complete => "第 {} 批已同步",
            };
            batch(label, push.batch)
        }
    }
}

fn batch_details(push: CloudSyncPushProgress) -> Vec<String> {
    let counts = |template, done: usize, total: usize| {
        ctf(
            template,
            &[("0", done.to_string()), ("1", total.to_string())],
        )
    };
    let mut details = Vec::new();
    if push.items_total > 0 {
        let text = if push.phase == CloudSyncPushPhase::Complete {
            "条目已同步 {} / {}"
        } else {
            "条目就绪 {} / {}"
        };
        details.push(counts(text, push.items_ready, push.items_total));
    }
    if push.attachments_total > 0 {
        details.push(counts(
            "附件 {} / {}",
            push.attachments_ready,
            push.attachments_total,
        ));
    }
    if push.attachment_bytes_total > 0 {
        let reused = push.attachment_bytes_ready > push.attachment_bytes_uploaded;
        details.push(ctf(
            if reused {
                "附件字节就绪 {} / {}"
            } else {
                "附件已传 {} / {}"
            },
            &[
                ("0", format_cloud_bytes(push.attachment_bytes_ready)),
                ("1", format_cloud_bytes(push.attachment_bytes_total)),
            ],
        ));
        if reused {
            details.push(ctf(
                "本批新上传 {}",
                &[("0", format_cloud_bytes(push.attachment_bytes_uploaded))],
            ));
        }
    }
    if let CloudSyncPushPhase::PublishingCatalog(Some(progress)) = push.phase {
        details.push(counts("目录对象 {} / {}", progress.written, progress.total));
        if progress.attempt > 1 {
            details.push(ctf(
                "目录发布第 {} 次尝试",
                &[("0", progress.attempt.to_string())],
            ));
        }
    }
    if push.batch > 1 {
        details.push(ctf(
            "本轮已同步 {} 条",
            &[("0", push.run_items_committed.to_string())],
        ));
    }
    details
}

pub(super) fn cloud_progress_block(
    style: &SettingsStyle,
    accent: Hsla,
    view: Option<&CloudSyncProgressView>,
    fallback: String,
) -> Div {
    let Some(view) = view else {
        return cloud_note(style, fallback);
    };
    let now = Instant::now();
    let mut root = v_flex()
        .w_full()
        .min_w(px(0.))
        .gap(px(4.))
        .child(cloud_strong(style, phase_text(view, now)));
    let mut timing = vec![ctf(
        "已用 {}",
        &[(
            "0",
            format_duration(now.saturating_duration_since(view.started_at)),
        )],
    )];
    if let CloudSyncProgress::Pushing(push) = view.step {
        let details = batch_details(push);
        if !details.is_empty() {
            root = root.child(cloud_note(style, details.join(" · ")));
        }
        if let Some(fraction) = batch_fraction(push) {
            let percent = (fraction * 100.).floor() as u32;
            root = root.child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(8.))
                    .child(div().min_w(px(0.)).flex_1().child(settings_progress_bar(
                        style.divider,
                        accent,
                        fraction as f32,
                    )))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(crate::ui::metrics::TEXT_CAPTION))
                            .text_color(style.text2)
                            .child(format!("{percent}%")),
                    ),
            );
        }
        if let Some(rate) = view.rate(now) {
            timing.push(format_speed(rate));
        }
        if push.phase == CloudSyncPushPhase::Attachments
            && push.attachments_ready < push.attachments_total
        {
            timing.push(view.eta(now).map_or_else(
                || ct("剩余时间估算中"),
                |remaining| {
                    ctf(
                        "预计剩余 {}",
                        &[("0", format_duration(remaining.max(Duration::from_secs(1))))],
                    )
                },
            ));
        }
    }
    root.child(cloud_note(style, timing.join(" · ")))
}

impl AppView {
    /// 只在同步进度可见时更新时间与速率的新鲜度，计数始终来自后台事件。
    pub(super) fn cloud_sync_refresh_progress_clock(&mut self, cx: &mut Context<Self>) {
        let run = &mut self.cloud_sync.run;
        let Some(started_at) = run.progress.as_ref().map(|view| view.started_at) else {
            return;
        };
        if !run.pending || run.clock_scheduled {
            return;
        }
        run.clock_scheduled = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let _ = this.update(cx, |this, cx| {
                let run = &mut this.cloud_sync.run;
                if run
                    .progress
                    .as_ref()
                    .is_some_and(|view| view.started_at == started_at)
                {
                    run.clock_scheduled = false;
                    if this.window_controls.settings_tab == Some(SettingsTab::CloudSync) {
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
}


#[cfg(test)]
mod tests {
    use super::{batch_details, batch_fraction, format_duration, format_speed, phase_text};
    use crate::state::cloud_sync::CloudSyncProgressView;
    use fullfold_core::{
        CloudSyncCatalogProgress, CloudSyncProgress, CloudSyncPushPhase, CloudSyncPushProgress,
    };
    use std::time::Duration;
    use web_time::Instant;

    fn snapshot(phase: CloudSyncPushPhase) -> CloudSyncPushProgress {
        CloudSyncPushProgress {
            batch: 1,
            phase,
            items_total: 2,
            items_ready: 1,
            run_items_committed: 0,
            attachments_total: 3,
            attachments_ready: 1,
            attachment_bytes_total: 2048,
            attachment_bytes_ready: 1024,
            attachment_bytes_uploaded: 1024,
            run_attachment_bytes_uploaded: 1024,
        }
    }

    #[test]
    fn duration_and_speed_format_boundaries() {
        assert_eq!(format_duration(Duration::ZERO), "00:00");
        assert_eq!(format_duration(Duration::from_secs(65)), "01:05");
        assert_eq!(format_duration(Duration::from_secs(3661)), "1:01:01");
        assert_eq!(format_speed(0.), "<0.01 MB/s");
        assert_eq!(format_speed(1024. * 1024. * 0.01 - 1.), "<0.01 MB/s");
        assert_eq!(format_speed(1024. * 1024. * 0.01), "0.01 MB/s");
        assert_eq!(format_speed(2.5 * 1024. * 1024.), "2.50 MB/s");
    }

    #[test]
    fn fraction_uses_bytes_then_items_and_never_invents_zero_totals() {
        let mut push = snapshot(CloudSyncPushPhase::Attachments);
        assert_eq!(batch_fraction(push), Some(0.5));
        push.attachment_bytes_total = 0;
        push.attachment_bytes_ready = 0;
        assert_eq!(batch_fraction(push), Some(0.5));
        push.items_total = 0;
        assert_eq!(batch_fraction(push), None, "无总量不显示假百分比");
        push.phase = CloudSyncPushPhase::PublishingCatalog(None);
        push.attachments_total = 2;
        assert_eq!(batch_fraction(push), None);
        push.phase = CloudSyncPushPhase::PublishingBatch;
        assert_eq!(batch_fraction(push), None, "批次提交前不把附件就绪显示为整批 100%");
        push.phase = CloudSyncPushPhase::Archiving;
        assert_eq!(batch_fraction(push), None, "归档前不把附件就绪显示为整批 100%");
        push.phase = CloudSyncPushPhase::PublishingCatalog(Some(CloudSyncCatalogProgress {
            attempt: 2,
            written: 3,
            total: 4,
        }));
        assert_eq!(batch_fraction(push), Some(0.75));
        push.attachment_bytes_total = 100;
        push.attachment_bytes_ready = 200;
        push.phase = CloudSyncPushPhase::Attachments;
        assert_eq!(batch_fraction(push), Some(1.0));
    }

    #[test]
    fn phase_and_details_show_real_counts_without_fake_attachment_data() {
        let view = CloudSyncProgressView::new(CloudSyncProgress::Connecting, Instant::now());
        assert!(phase_text(&view, Instant::now()).contains("正在验证连接"));
        let view = CloudSyncProgressView::new(
            CloudSyncProgress::PreparingPush { batch: 2 },
            Instant::now(),
        );
        assert!(phase_text(&view, Instant::now()).contains("第 2 批"));
        let t0 = Instant::now();
        let view = CloudSyncProgressView::new(
            CloudSyncProgress::WaitingForRateLimit {
                delay: Duration::from_secs(5),
            },
            t0,
        );
        assert!(phase_text(&view, t0 + Duration::from_secs(1)).contains("约 4 秒"));
        assert!(phase_text(&view, t0 + Duration::from_secs(9)).contains("等待同步任务开始"));

        let details = batch_details(snapshot(CloudSyncPushPhase::Attachments)).join(" · ");
        assert!(details.contains("条目就绪 1 / 2"));
        assert!(details.contains("附件 1 / 3"));
        assert!(details.contains("附件已传 1.0 KB / 2.0 KB"));

        let mut metadata = snapshot(CloudSyncPushPhase::Attachments);
        metadata.attachments_total = 0;
        metadata.attachments_ready = 0;
        metadata.attachment_bytes_total = 0;
        metadata.attachment_bytes_ready = 0;
        metadata.attachment_bytes_uploaded = 0;
        let details = batch_details(metadata).join(" · ");
        assert!(details.contains("条目就绪 1 / 2"));
        assert!(!details.contains("附件") && !details.contains("字节"));

        let mut complete = snapshot(CloudSyncPushPhase::Complete);
        complete.batch = 2;
        complete.run_items_committed = 5;
        let details = batch_details(complete).join(" · ");
        assert!(details.contains("条目已同步 1 / 2"));
        assert!(details.contains("本轮已同步 5 条"));
        let mut catalog = snapshot(CloudSyncPushPhase::PublishingCatalog(Some(
            CloudSyncCatalogProgress {
                attempt: 2,
                written: 3,
                total: 4,
            },
        )));
        catalog.attachments_total = 0;
        catalog.attachment_bytes_total = 0;
        let details = batch_details(catalog).join(" · ");
        assert!(details.contains("目录对象 3 / 4"));
        assert!(details.contains("第 2 次尝试"));
    }
}
