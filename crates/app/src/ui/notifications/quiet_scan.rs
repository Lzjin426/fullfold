//! 外部仓库扫描的非阻塞进度浮卡：首扫与缓存刷新共用同一套实时状态呈现。

use super::*;
use crate::ui::metrics;
use crate::ui::quiet_gallery_view::QuietGalleryPhase;
use fullfold_core::quiet_gallery::{ScanPhase, ScanProgress};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::{Sizable, Size};
use std::sync::atomic::Ordering;

/// 同一时刻只允许当前仓库、当前代次的真实扫描显示停止入口。
///
/// `pending` 为假、取消开关缺失或已置位、目标仓不匹配（旧任务/已切走）时一律拒绝。
pub(crate) fn quiet_scan_can_cancel(
    pending: bool,
    loaded_repo: Option<&str>,
    scan_cancel: Option<(&str, bool)>,
) -> bool {
    pending
        && scan_cancel.is_some_and(|(repo, canceled)| {
            !canceled && loaded_repo == Some(repo)
        })
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct QuietScanCardModel {
    pub(crate) message: String,
    pub(crate) status: String,
    /// `Some(0..=1)` 为有真实总数的确定进度；`None` 为不确定进度（不伪造百分比）。
    pub(crate) progress: Option<f32>,
    pub(crate) can_cancel: bool,
}

pub(crate) fn quiet_scan_card_model(
    showing_ready: bool,
    displayed: usize,
    progress: Option<ScanProgress>,
    can_cancel: bool,
) -> QuietScanCardModel {
    let message = if showing_ready && displayed > 0 {
        crate::i18n::tf(
            "已显示 {n} 张图片，仍可继续浏览。",
            &[("n", displayed.to_string())],
        )
    } else {
        crate::i18n::t("扫描完成后会显示图片。").to_string()
    };
    let (status, fraction) = match progress {
        Some(ScanProgress {
            phase: ScanPhase::ParsingDocs,
            docs_done,
            docs_total,
            ..
        }) if docs_total > 0 => {
            let done = docs_done.min(docs_total);
            (
                crate::i18n::tf(
                    "正在解析文档 {done}/{total}",
                    &[("done", done.to_string()), ("total", docs_total.to_string())],
                ),
                Some((done as f32 / docs_total as f32).clamp(0.0, 1.0)),
            )
        }
        Some(ScanProgress {
            phase: ScanPhase::Assembling,
            ..
        }) => (crate::i18n::t("正在整理结果…").to_string(), None),
        Some(ScanProgress {
            phase: ScanPhase::Walking,
            images,
            ..
        }) => (
            crate::i18n::tf(
                "正在检查其余文件 · 已发现 {n} 张图片",
                &[("n", images.to_string())],
            ),
            None,
        ),
        _ => (crate::i18n::t("正在检查其余文件").to_string(), None),
    };
    QuietScanCardModel {
        message,
        status,
        progress: fraction,
        can_cancel,
    }
}

impl AppView {
    /// 扫描浮卡只在非 Apple 外部仓库的 Loading / Ready+pending 阶段出现。
    pub(crate) fn quiet_scan_card_active(&self) -> bool {
        self.quiet_gallery_active()
            && !self.is_apple_repo_active()
            && self.quiet.pending
            && matches!(
                self.quiet.phase,
                QuietGalleryPhase::Loading | QuietGalleryPhase::Ready(_)
            )
    }
}

/// 渲染扫描浮卡；复用通知层位置、卡片外壳、关闭与悬停交互。
pub(super) fn render_quiet_scan_card(
    app: &AppView,
    card: &NoticeCard,
    now: Instant,
    cx: &mut Context<AppView>,
) -> Option<AnyElement> {
    if !app.quiet_scan_card_active() {
        return None;
    }
    let p = app.palette;
    let showing_ready = matches!(app.quiet.phase, QuietGalleryPhase::Ready(_));
    let displayed = if showing_ready { app.quiet.flat.len() } else { 0 };
    let can_cancel = quiet_scan_can_cancel(
        app.quiet.pending,
        app.quiet.loaded_repo.as_deref(),
        app.quiet
            .scan_cancel
            .as_ref()
            .map(|(repo, flag)| (repo.as_str(), flag.load(Ordering::Relaxed))),
    );
    let model = quiet_scan_card_model(
        showing_ready,
        displayed,
        app.quiet.scan_progress,
        can_cancel,
    );
    let age = now.saturating_duration_since(card.shown_at).as_secs_f32();
    let enter = super::notice_enter(age, cx.reduce_motion());
    let card_id = card.id;
    let generation = app.quiet.scan_generation;
    #[cfg(feature = "devtools")]
    let is_probe_owner = app
        .notices
        .cards
        .first()
        .is_some_and(|latest| latest.id == card_id);

    #[allow(unused_mut)]
    let mut close_button = div()
        .id(("notice-close", card_id))
        .w(px(24.))
        .h(px(24.))
        .rounded(px(crate::palette::RADIUS_CONTROL))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .relative()
        .hover(|s| s.bg(p.hover))
        .child(icon_el(IconName::X, 12., p.text_tertiary))
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            this.notices.remove_card_id(card_id);
            #[cfg(feature = "devtools")]
            {
                this.dev_dirty = true;
            }
            cx.notify();
        }));
    #[cfg(feature = "devtools")]
    if is_probe_owner {
        close_button = close_button.child(crate::devtools::rect_probe(
            app.devtools_hub.rects.notice_close.clone(),
        ));
    }

    let mut controls = h_flex()
        .items_center()
        .gap(px(8.))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(metrics::TEXT_CAPTION))
                .text_color(p.text_secondary)
                .child(model.status.clone()),
        );
    if model.can_cancel {
        let hover = app.hover_value("qg:scan-stop");
        #[allow(unused_mut)]
        let mut stop_button = text_button(&p, "qg:scan-stop", TextButtonKind::Ghost, hover)
            .cursor_pointer()
            .h(px(26.))
            .px(px(9.))
            .text_size(px(metrics::TEXT_CAPTION))
            .child(crate::i18n::t("停止扫描"))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.set_hover_target("qg:scan-stop", if *hovered { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                // 旧浮卡上的点击绝不取消切换后新库或下一次扫描。
                if this.quiet.pending && this.quiet.scan_generation == generation {
                    this.stop_quiet_scan();
                    cx.notify();
                }
            }));
        #[cfg(feature = "devtools")]
        if is_probe_owner {
            stop_button = stop_button.child(crate::devtools::rect_probe(
                app.devtools_hub.rects.notice_action.clone(),
            ));
        }
        controls = controls.child(stop_button);
    }

    let progress_bar = Progress::new("quiet-scan-progress")
        .w_full()
        .value(model.progress.map(|f| f * 100.0).unwrap_or(0.0))
        .loading(model.progress.is_none() && !cx.reduce_motion() && crate::motion::ui_motion_enabled())
        .color(p.accent)
        .accessibility_label(model.status.clone())
        .with_size(Size::XSmall);

    Some(
        v_flex()
            .id(("notice-card", card_id))
            .w_full()
            .p(px(14.))
            .gap(px(8.))
            .rounded(px(RADIUS_NOTIFICATION))
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark))
            .occlude()
            .opacity(enter)
            .mt(px(-6.0 * (1.0 - enter)))
            .child(
                h_flex()
                    .items_center()
                    .gap(px(7.))
                    .child(icon_el(IconName::RefreshCw, 16., p.text_secondary))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .text_ellipsis()
                            .child(crate::i18n::t("正在扫描图库")),
                    )
                    .child(close_button),
            )
            .child(
                div()
                    .text_size(px(metrics::TEXT_CAPTION))
                    .line_height(relative(metrics::LH_BODY))
                    .text_color(p.text_secondary)
                    .child(model.message),
            )
            .child(progress_bar)
            .child(controls)
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{translate_for, Lang};

    fn progress(phase: ScanPhase, images: usize, docs_done: usize, docs_total: usize) -> ScanProgress {
        ScanProgress {
            phase,
            images,
            docs_done,
            docs_total,
        }
    }

    #[::core::prelude::v1::test]
    fn walking_without_total_stays_indeterminate() {
        let model = quiet_scan_card_model(
            true,
            8,
            Some(progress(ScanPhase::Walking, 12, 0, 3)),
            true,
        );
        assert_eq!(model.progress, None, "遍历阶段没有精确总数，不得伪造百分比");
        assert!(model.status.contains("12"));
        assert!(model.message.contains('8'));
        assert!(model.can_cancel);
        // 无进度快照（刚派发）同样是真实的不确定进度。
        let early = quiet_scan_card_model(false, 0, None, false);
        assert_eq!(early.progress, None);
        assert!(!early.can_cancel);
        assert_ne!(early.message, model.message);
    }

    #[::core::prelude::v1::test]
    fn parsing_docs_reports_real_fraction_and_clamps() {
        let model = quiet_scan_card_model(
            true,
            8,
            Some(progress(ScanPhase::ParsingDocs, 8, 3, 12)),
            false,
        );
        assert_eq!(model.progress, Some(0.25));
        assert!(model.status.contains('3'));
        assert!(model.status.contains("12"));
        assert!(!model.can_cancel);
        let overshoot = quiet_scan_card_model(
            false,
            0,
            Some(progress(ScanPhase::ParsingDocs, 1, 20, 12)),
            true,
        );
        assert_eq!(overshoot.progress, Some(1.0));
        // 总数缺失时退回不确定进度，而不是 0/0 造成 NaN 或假 100%。
        let missing_total = quiet_scan_card_model(
            false,
            0,
            Some(progress(ScanPhase::ParsingDocs, 1, 2, 0)),
            true,
        );
        assert_eq!(missing_total.progress, None);
        let assembling =
            quiet_scan_card_model(false, 0, Some(progress(ScanPhase::Assembling, 3, 0, 0)), true);
        assert_eq!(assembling.progress, None);
    }

    #[::core::prelude::v1::test]
    fn cancel_requires_current_stoppable_scan_only() {
        assert!(quiet_scan_can_cancel(
            true,
            Some("repo-a"),
            Some(("repo-a", false))
        ));
        assert!(!quiet_scan_can_cancel(
            false,
            Some("repo-a"),
            Some(("repo-a", false))
        ));
        assert!(!quiet_scan_can_cancel(true, Some("repo-a"), None));
        assert!(!quiet_scan_can_cancel(
            true,
            Some("repo-a"),
            Some(("repo-a", true))
        ));
        assert!(!quiet_scan_can_cancel(
            true,
            Some("repo-b"),
            Some(("repo-a", false))
        ));
    }

    #[::core::prelude::v1::test]
    fn scan_card_uses_fresh_id_and_never_removes_other_notices() {
        let t0 = Instant::now();
        let mut nc = NoticeCenter::new();
        nc.push_card("other", "Other", "body", Tone::Neutral, None, t0);
        nc.show_quiet_scan();
        let first_id = nc
            .cards
            .iter()
            .find(|c| c.key == QUIET_SCAN_NOTICE_KEY)
            .expect("scan card")
            .id;
        // 下一次扫描必须拿新 id：旧卡残留的关闭回调不能把新扫描卡关掉。
        nc.show_quiet_scan();
        let second_id = nc
            .cards
            .iter()
            .find(|c| c.key == QUIET_SCAN_NOTICE_KEY)
            .expect("scan card")
            .id;
        assert_ne!(first_id, second_id);
        nc.remove_card_id(first_id);
        assert!(
            nc.cards.iter().any(|c| c.key == QUIET_SCAN_NOTICE_KEY),
            "旧 id 的关闭不得移除新扫描卡"
        );
        nc.remove_quiet_scan();
        assert_eq!(nc.cards.len(), 1);
        assert_eq!(nc.cards[0].key, "other");
    }

    #[::core::prelude::v1::test]
    fn scan_copy_has_english_translations() {
        for key in [
            "正在扫描图库",
            "正在检查其余文件",
            "正在检查其余文件 · 已发现 {n} 张图片",
            "正在解析文档 {done}/{total}",
            "已显示 {n} 张图片，仍可继续浏览。",
            "扫描完成后会显示图片。",
            "停止扫描",
            "已停止扫描，保留当前结果",
        ] {
            assert!(crate::i18n::has_key(key), "缺少词典条目：{key}");
            assert_ne!(translate_for(Lang::En, key), key);
        }
    }
}
