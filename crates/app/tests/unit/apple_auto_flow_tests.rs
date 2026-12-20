//! 隔离双替身回归：真实开关 → 观察 → 自动判定 → 派发 → 回包 → 可显示状态。
//!
//! 不触真实 PhotoKit/桥/用户数据：仅用真实状态对象、真实布局几何、真实流程函数与
//! 临时缓存根；后台任务由测试替身接收并注入模拟回包。

use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::Ordering;

use fullfold_core::quiet_gallery::QuietImage;

use crate::bg::AppleFetchOutcome;
use crate::platform::apple_photos::{
    CANCELED_ERROR, CLOUD_ONLY_ERROR, ThumbErrorKind, classify_thumb_error, encode_busy_error,
    encode_timeout_error, thumb_cache_path,
};
use crate::state::apple_auto::{
    AppleAutoFailureKind, AppleAutoKey, AppleAutoObserve, AppleAutoScreen, AppleAutoState,
    AppleVisibleCard, APPLE_AUTO_MAX_ATTEMPTS,
};
use crate::state::apple_auto_flow::{
    AppleAutoApplyOutcome, AppleAutoContext, AppleAutoDispatchJob, AppleAutoPumpOutcome,
    AppleAutoRuntime, apple_auto_context_allowed, apply_local_apple_thumb_error,
};
use crate::state::quiet::{ApplePhotosState, ApplePreviewPhase};
use crate::ui::quiet_gallery_view::{AppleLocalAction, QuietThumbCache, apple_card_action_for_state};

fn apple_image(id: &str, width: u32, height: u32) -> QuietImage {
    QuietImage {
        rel: format!("apple-photo/{id}"),
        name: format!("{id}.HEIC"),
        width,
        height,
        source_id: id.to_string(),
        ..Default::default()
    }
}

fn card(id: &str, px: u32, flat_ix: usize) -> AppleVisibleCard {
    AppleVisibleCard {
        flat_ix,
        local_id: id.to_string(),
        px,
    }
}

fn screen(cards: Vec<AppleVisibleCard>) -> AppleAutoScreen {
    AppleAutoScreen {
        layout_key: (0, cards.len(), 1, 0),
        scroll_top_bits: 0f32.to_bits(),
        viewport_h_bits: 600f32.to_bits(),
        cards,
    }
}


fn synthetic_jpeg(width: u32, height: u32) -> Vec<u8> {
    // 生成尺寸/像素都可核对的纯色合成 JPEG（仅测试内存生成，不触磁盘素材）。
    let mut img = image::RgbImage::from_pixel(width, height, image::Rgb([210, 40, 60]));
    img.put_pixel(0, 0, image::Rgb([20, 220, 30]));
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 95)
        .encode_image(&img)
        .unwrap();
    out
}

fn assert_decoded_jpeg(path: &std::path::Path, width: u32, height: u32) {
    let bytes = std::fs::read(path).unwrap();
    let decoded = image::load_from_memory(&bytes).expect("落盘缓存必须是可解码 JPEG");
    assert_eq!(decoded.width(), width);
    assert_eq!(decoded.height(), height);
    let rgb = decoded.to_rgb8();
    let p = rgb.get_pixel(0, 0);
    assert!(p[0] < 100 && p[1] > 150 && p[2] < 120, "像素应来自合成图，实际 {p:?}");
    let q = rgb.get_pixel(width / 2, height / 2);
    assert!(q[0] > 140 && q[1] < 120 && q[2] < 120, "中心像素应为红色底，实际 {q:?}");
}

struct IsolatedFlow {
    now_ms: u64,
    data_saver: bool,
    allowed: bool,
    cache: tempfile::TempDir,
    root: PathBuf,
    flat: Rc<Vec<QuietImage>>,
    thumbs: QuietThumbCache,
    previews: HashMap<String, ApplePreviewPhase>,
    auto: AppleAutoState,
    jobs: Vec<AppleAutoDispatchJob>,
}

impl IsolatedFlow {
    fn new(images: Vec<QuietImage>) -> Self {
        let cache = tempfile::tempdir().unwrap();
        let root = cache.path().join("root");
        std::fs::create_dir_all(&root).unwrap();
        let mut thumbs = QuietThumbCache::new();
        thumbs.set_cache_root(cache.path().to_path_buf());
        Self {
            now_ms: 10_000,
            data_saver: false,
            allowed: true,
            cache,
            root,
            flat: Rc::new(images),
            thumbs,
            previews: HashMap::new(),
            auto: AppleAutoState::default(),
            jobs: Vec::new(),
        }
    }

    fn cache_root(&self) -> PathBuf {
        self.cache.path().to_path_buf()
    }

    fn source(&self, flat_ix: usize) -> PathBuf {
        self.flat[flat_ix].thumb_source(&self.root)
    }

    fn thumb_key(&self, flat_ix: usize, px: u32) -> (PathBuf, u32) {
        (self.source(flat_ix), px)
    }

    fn runtime<R>(&mut self, f: impl FnOnce(&mut AppleAutoRuntime<'_>) -> R) -> R {
        let cache_root = self.cache.path().to_path_buf();
        let root = self.root.clone();
        let flat = Rc::clone(&self.flat);
        let mut rt = AppleAutoRuntime {
            now_ms: self.now_ms,
            enabled: !self.data_saver,
            allowed: self.allowed,
            cache_root: Some(&cache_root),
            root: &root,
            flat: flat.as_slice(),
            thumbs: &mut self.thumbs,
            previews: &mut self.previews,
            auto: &mut self.auto,
        };
        f(&mut rt)
    }

    fn record(&mut self, outcome: AppleAutoPumpOutcome) -> usize {
        assert!(
            outcome.derive_from_preview.is_empty() && outcome.derive_from_disk.is_empty(),
            "替身流程不应触发本地派生"
        );
        let count = outcome.jobs.len();
        self.jobs.extend(outcome.jobs);
        count
    }

    fn observe(&mut self, screen: Option<AppleAutoScreen>) -> AppleAutoObserve {
        self.runtime(|rt| rt.observe(screen))
    }

    fn settle(&mut self, token: u64, screen: &AppleAutoScreen) -> bool {
        self.runtime(|rt| rt.after_settle(token, Some(screen.clone())))
    }

    fn pump(&mut self, screen: &AppleAutoScreen) -> usize {
        let outcome = self.runtime(|rt| rt.pump(Some(screen)));
        self.record(outcome)
    }

    fn switch(&mut self, on: bool, screen: Option<AppleAutoScreen>) -> usize {
        self.data_saver = on;
        let outcome = self.runtime(|rt| rt.apply_data_saver_switch(on, screen));
        self.record(outcome)
    }

    fn refresh(&mut self, screen: Option<AppleAutoScreen>) -> usize {
        let outcome = self.runtime(|rt| rt.refresh_now(screen));
        self.record(outcome)
    }

    fn deliver(
        &mut self,
        job: &AppleAutoDispatchJob,
        result: AppleFetchOutcome,
        screen: &AppleAutoScreen,
    ) -> AppleAutoApplyOutcome {
        self.runtime(|rt| {
            rt.apply_result(
                job.local_id.clone(),
                job.px,
                job.generation,
                result,
                Some(screen),
            )
        })
    }

    fn local_error(&mut self, flat_ix: usize, px: u32, message: &str) -> Option<u64> {
        let source = self.source(flat_ix);
        apply_local_apple_thumb_error(
            &mut self.thumbs,
            &mut self.auto,
            &source,
            px,
            message,
            self.now_ms,
        )
    }

    fn display_action(
        &self,
        flat_ix: usize,
        px: u32,
        preview: Option<&ApplePreviewPhase>,
    ) -> AppleLocalAction {
        let image = &self.flat[flat_ix];
        let key = self.thumb_key(flat_ix, px);
        let has_thumb = self.thumbs.has_entry(&key);
        let cloud = self.thumbs.cloud(&key);
        let failed = self.thumbs.failed(&key);
        let preview_map = preview
            .cloned()
            .map(|phase| (image.source_id.clone(), phase))
            .into_iter()
            .collect();
        apple_card_action_for_state(
            image,
            &key.0,
            px,
            has_thumb,
            cloud,
            failed,
            &self.thumbs,
            &self.auto,
            &preview_map,
        )
    }

    fn disk_has(&self, job: &AppleAutoDispatchJob) -> bool {
        thumb_cache_path(&self.cache_root(), &job.local_id, job.px).is_file()
    }

    /// 与真实卡片路径同源：`thumbs.thumb` 从内存缓存取到实际展示文件。
    fn displayed_thumb(&mut self, flat_ix: usize, px: u32) -> Option<PathBuf> {
        let image = self.flat[flat_ix].clone();
        let root = self.root.clone();
        let bg = crate::bg::Bg::start();
        self.thumbs.thumb(&image, flat_ix, &root, &bg, px, false)
    }
}

fn settle_flow(h: &mut IsolatedFlow, s: &AppleAutoScreen) {
    let observe = h.observe(Some(s.clone()));
    let AppleAutoObserve::ArmTimer { token } = observe else {
        panic!("expected timer arm, got {observe:?}");
    };
    assert!(h.settle(token, s));
}

#[test]
fn first_local_timeout_then_explicit_off_dispatches_controlled_retry_and_shows_ready_thumb() {
    let mut h = IsolatedFlow::new(vec![apple_image("A/L0/1", 400, 300)]);
    h.data_saver = true;
    let s = screen(vec![card("A/L0/1", 512, 0)]);

    // 本地禁网/读取超时：独立可恢复状态，绝不是云端/永久失败。
    let delay = h
        .local_error(0, 512, &encode_timeout_error("等待照片读取超时"))
        .expect("超时应记录可恢复退避");
    assert!(delay > 0);
    assert_eq!(
        h.thumbs.failure_kind(&h.thumb_key(0, 512)),
        Some(ThumbErrorKind::Timeout)
    );
    assert!(!h.thumbs.cloud(&h.thumb_key(0, 512)));
    assert!(h.auto.failed.is_empty());
    assert_eq!(
        h.display_action(0, 512, None),
        AppleLocalAction::Retry
    );

    // 省流量开启时不出任何自动请求，即使传入当前屏。
    assert_eq!(h.observe(Some(s.clone())), AppleAutoObserve::Idle);
    assert_eq!(h.pump(&s), 0);
    assert_eq!(h.jobs.len(), 0);

    // 明确关闭省流量：force observe + 受控重试，不依赖 confirmed_cloud。
    assert_eq!(h.switch(false, Some(s.clone())), 1);
    let job = h.jobs[0].clone();
    assert!(!job.cancel.load(Ordering::Relaxed));
    assert_eq!(
        h.display_action(0, 512, None),
        AppleLocalAction::Loading,
        "在途应显示加载而不是云端"
    );

    // 第一次自动回包超时：仍是可恢复状态，不标永久失败、不冒充云端。
    let out = h.deliver(&job, AppleFetchOutcome::TimedOut("超时".into()), &s);
    assert!(!out.discarded && !out.permanent_failure);
    assert!(out.next_retry_delay_ms.is_some());
    assert!(h.auto.failed.is_empty());
    assert!(!h.thumbs.cloud(&h.thumb_key(0, 512)));
    assert_eq!(
        h.thumbs.failure_kind(&h.thumb_key(0, 512)),
        Some(ThumbErrorKind::Timeout)
    );
    assert_eq!(h.display_action(0, 512, None), AppleLocalAction::Retry);

    // 退避未到不派发；退避到期后受控重试一次。
    assert_eq!(h.pump(&s), 0);
    let wait = h
        .auto
        .next_retry_delay_ms(h.now_ms)
        .expect("应记录下一次重试时间");
    h.now_ms += wait + 1;
    assert_eq!(h.pump(&s), 1);
    let job2 = h.jobs[1].clone();
    assert_ne!(job2.generation, job.generation);
    assert!(job2.generation > job.generation);

    // 成功字节只在 UI 校验通过后落盘：有效合成 JPEG 解码尺寸/像素均正确，卡片恢复真实缩略图。
    let bytes = synthetic_jpeg(24, 16);
    let out = h.deliver(&job2, AppleFetchOutcome::ReadyBytes(bytes), &s);
    let (_, path) = out.applied.expect("有效回包应落地小图");
    assert!(path.is_file());
    assert_decoded_jpeg(&path, 24, 16);
    assert!(h.thumbs.has_entry(&h.thumb_key(0, 512)));
    assert_eq!(
        h.displayed_thumb(0, 512),
        Some(path.clone()),
        "可见卡片必须通过真实缩略图读取路径拿到落盘小图"
    );
    assert_decoded_jpeg(&h.displayed_thumb(0, 512).unwrap(), 24, 16);
    assert!(h.thumbs.failure_kind(&h.thumb_key(0, 512)).is_none());
    assert!(h.auto.failed.is_empty());
    assert_eq!(h.display_action(0, 512, None), AppleLocalAction::None);
}

#[test]
fn turning_saver_on_in_flight_cancels_and_late_bytes_never_write_cache_then_off_retries() {
    let mut h = IsolatedFlow::new(vec![apple_image("A/L0/2", 300, 300)]);
    h.local_error(0, 512, &encode_timeout_error("等待照片读取超时"));
    let s = screen(vec![card("A/L0/2", 512, 0)]);
    assert_eq!(h.switch(false, Some(s.clone())), 1);
    let first = h.jobs[0].clone();

    // 在途开启省流量：立即取消在途，迟到的旧图绝不写缓存。
    assert_eq!(h.switch(true, Some(s.clone())), 0);
    assert!(first.cancel.load(Ordering::Relaxed));
    assert!(h.auto.in_flight.is_empty() && h.auto.queue.is_empty());
    let out = h.deliver(&first, AppleFetchOutcome::ReadyBytes(vec![9, 9, 9]), &s);
    assert!(out.discarded);
    assert!(!h.disk_has(&first));
    assert!(!h.thumbs.has_entry(&h.thumb_key(0, 512)));

    // 再关闭省流量：重新受控派发，旧代次仍被拒绝，新代次可落地。
    assert_eq!(h.switch(false, Some(s.clone())), 1);
    let second = h.jobs[1].clone();
    assert_ne!(second.generation, first.generation);
    let late = h.deliver(&first, AppleFetchOutcome::ReadyBytes(vec![7]), &s);
    assert!(late.discarded);
    assert!(!h.disk_has(&first));
    let ok = h.deliver(&second, AppleFetchOutcome::ReadyBytes(synthetic_jpeg(16, 16)), &s);
    assert!(ok.applied.is_some());
    assert!(h.disk_has(&second));
    assert_decoded_jpeg(&second.dest, 16, 16);
    assert_eq!(h.display_action(0, 512, None), AppleLocalAction::None);
}

#[test]
fn confirmed_cloud_local_placeholder_promotes_to_auto_fetch_and_never_misreports_timeout_as_cloud() {
    let mut h = IsolatedFlow::new(vec![apple_image("A/L0/3", 320, 240)]);
    h.local_error(0, 512, CLOUD_ONLY_ERROR);
    let key = h.thumb_key(0, 512);
    assert!(h.thumbs.cloud(&key));
    assert!(h.thumbs.failure_kind(&key).is_none());
    assert_eq!(h.display_action(0, 512, None), AppleLocalAction::Cloud);
    let s = screen(vec![card("A/L0/3", 512, 0)]);
    settle_flow(&mut h, &s);
    assert_eq!(h.pump(&s), 1);
    let job = h.jobs[0].clone();
    assert_eq!(h.display_action(0, 512, None), AppleLocalAction::Loading);
    let out = h.deliver(&job, AppleFetchOutcome::ReadyBytes(synthetic_jpeg(20, 12)), &s);
    assert!(out.applied.is_some());
    assert!(!h.thumbs.cloud(&key));
    assert_eq!(h.display_action(0, 512, None), AppleLocalAction::None);

    // 自动回包明确 CloudOnly：保持云朵占位且永久失败不自动循环；手动可重试。
    let mut h2 = IsolatedFlow::new(vec![apple_image("A/L0/4", 320, 240)]);
    h2.thumbs.mark_cloud(h2.thumb_key(0, 512));
    let s2 = screen(vec![card("A/L0/4", 512, 0)]);
    settle_flow(&mut h2, &s2);
    assert_eq!(h2.pump(&s2), 1);
    let job2 = h2.jobs[0].clone();
    let out2 = h2.deliver(&job2, AppleFetchOutcome::CloudOnly, &s2);
    assert!(out2.permanent_failure);
    assert!(h2.thumbs.cloud(&h2.thumb_key(0, 512)));
    assert_eq!(h2.display_action(0, 512, None), AppleLocalAction::Cloud);
    h2.now_ms += 60_000;
    assert_eq!(h2.pump(&s2), 0, "CloudOnly 应走手动入口，不自动循环");
}

#[test]
fn worker_queue_busy_distinguishes_from_permanent_failure_limits_concurrency_and_backs_off() {
    let mut h = IsolatedFlow::new(vec![
        apple_image("A/L0/B1", 300, 300),
        apple_image("A/L0/B2", 300, 300),
        apple_image("A/L0/B3", 300, 300),
    ]);
    for ix in 0..3 {
        h.thumbs.mark_cloud(h.thumb_key(ix, 512));
    }
    let s = screen(vec![
        card("A/L0/B1", 512, 0),
        card("A/L0/B2", 512, 1),
        card("A/L0/B3", 512, 2),
    ]);
    settle_flow(&mut h, &s);
    assert_eq!(h.pump(&s), 2, "并发上限严格不超过 2");
    let first = h.jobs[0].clone();
    let second = h.jobs[1].clone();

    // 队列满回包：可恢复 Busy，不是永久失败/云端，并触发全局冷却防止立即风暴。
    let out = h.deliver(
        &first,
        AppleFetchOutcome::Busy("后台任务过多，请稍后重试".into()),
        &s,
    );
    assert!(!out.discarded && !out.permanent_failure);
    assert!(out.next_retry_delay_ms.is_some());
    assert!(h.auto.failed.is_empty());
    assert!(!h.thumbs.cloud(&h.thumb_key(0, 512)));
    assert_eq!(
        h.thumbs.failure_kind(&h.thumb_key(0, 512)),
        Some(ThumbErrorKind::Busy)
    );
    assert_eq!(h.display_action(0, 512, None), AppleLocalAction::Retry);
    assert_eq!(h.pump(&s), 0, "冷却期内即使有空槽也不能立即再派发");
    // 在途仍保持 <=2：第二个尚未返回，冷却后重试继续受并发上限约束。
    let wait = h.auto.next_retry_delay_ms(h.now_ms).unwrap();
    h.now_ms += wait + 1;
    assert_eq!(h.pump(&s), 1);
    assert!(h.auto.in_flight.len() <= 2);
    let retry = h.jobs[2].clone();
    assert_eq!(retry.local_id, "A/L0/B3", "先前已入队的可见项按 FIFO 先派发");
    assert_ne!(retry.generation, first.generation);
    // 下一次结果回来 / 冷却后 B1 的可恢复项仍在公平队列中继续补齐。
    let wait2 = h.auto.next_retry_delay_ms(h.now_ms).unwrap_or(0);
    assert!(wait2 <= 500, "已到期项不应被重新拉长退避");

    // 第二次 Busy 退避更长；永久 Failed 与 Busy 分类互不混淆。
    let out2 = h.deliver(
        &second,
        AppleFetchOutcome::Busy("后台队列满".into()),
        &s,
    );
    assert!(out2.next_retry_delay_ms.is_some());
    let attempts = h
        .auto
        .retry_entry(&AppleAutoKey::new("A/L0/B2", 512))
        .unwrap()
        .attempts;
    assert_eq!(attempts, 1);
    let out3 = h.deliver(
        &retry,
        AppleFetchOutcome::Failed("照片读取失败：本地损坏".into()),
        &s,
    );
    assert!(out3.permanent_failure);
    assert!(h.auto.is_failed(&AppleAutoKey::new("A/L0/B3", 512)));
    assert_eq!(
        h.thumbs.failure_kind(&h.thumb_key(2, 512)),
        Some(ThumbErrorKind::Permanent)
    );
    assert_eq!(h.display_action(2, 512, None), AppleLocalAction::Retry);
    // B1 的本地 Busy 仍是独立可恢复状态，不会因别的资产永久失败而被冒充。
    assert_eq!(
        h.thumbs.failure_kind(&h.thumb_key(0, 512)),
        Some(ThumbErrorKind::Busy)
    );
    assert!(!h.auto.is_failed(&AppleAutoKey::new("A/L0/B1", 512)));
}

#[test]
fn saver_off_on_off_and_explicit_off_reset_retries_after_max_attempts() {
    let mut h = IsolatedFlow::new(vec![apple_image("A/L0/R1", 300, 300)]);
    h.local_error(0, 512, &encode_timeout_error("等待照片读取超时"));
    let s = screen(vec![card("A/L0/R1", 512, 0)]);

    // off → 派发；on → 取消；off → 重新派发。
    assert_eq!(h.switch(false, Some(s.clone())), 1);
    let j1 = h.jobs[0].clone();
    assert_eq!(h.switch(true, None), 0);
    assert!(j1.cancel.load(Ordering::Relaxed));
    assert_eq!(h.observe(Some(s.clone())), AppleAutoObserve::Idle);
    assert_eq!(h.switch(false, Some(s.clone())), 1);
    let mut job = h.jobs[1].clone();

    // 连续超时达到上限：退避指数增长且最多 2 个在途，不风暴；达上限后不再自动重试。
    let mut delays = Vec::new();
    for attempt in 1..=APPLE_AUTO_MAX_ATTEMPTS {
        let out = h.deliver(&job, AppleFetchOutcome::TimedOut("超时".into()), &s);
        let wait = out.next_retry_delay_ms.unwrap_or_else(|| {
            h.auto
                .next_retry_delay_ms(h.now_ms)
                .unwrap_or(0)
        });
        let entry = h
            .auto
            .retry_entry(&AppleAutoKey::new("A/L0/R1", 512))
            .unwrap()
            .clone();
        assert_eq!(entry.attempts, attempt);
        if attempt < APPLE_AUTO_MAX_ATTEMPTS {
            assert!(wait > 0);
            delays.push(wait);
            h.now_ms += wait + 1;
            assert_eq!(h.pump(&s), 1, "attempt={attempt}");
            job = h.jobs.last().unwrap().clone();
        } else {
            assert_eq!(entry.attempts, APPLE_AUTO_MAX_ATTEMPTS);
            assert_eq!(wait, 0);
        }
    }
    assert!(
        delays.windows(2).all(|w| w[1] >= w[0]),
        "退避应单调不降: {delays:?}"
    );
    h.now_ms += 3_600_000;
    assert_eq!(h.pump(&s), 0, "达到自动尝试上限后不无限重试");
    assert_eq!(h.display_action(0, 512, None), AppleLocalAction::Retry);

    // 显式关闭省流量重置尝试次数，允许受控再试。
    assert_eq!(h.switch(true, None), 0);
    h.data_saver = true;
    assert_eq!(h.switch(false, Some(s.clone())), 1);
    let entry = h
        .auto
        .retry_entry(&AppleAutoKey::new("A/L0/R1", 512))
        .unwrap();
    assert_eq!(entry.attempts, 0);
}

#[test]
fn manual_link_priority_blocks_auto_dispatch_and_rejects_late_auto_cache_write() {
    let mut h = IsolatedFlow::new(vec![apple_image("A/L0/M1", 300, 300)]);
    h.thumbs.mark_cloud(h.thumb_key(0, 512));
    let s = screen(vec![card("A/L0/M1", 512, 0)]);
    settle_flow(&mut h, &s);
    h.previews
        .insert("A/L0/M1".into(), ApplePreviewPhase::Loading);
    assert_eq!(h.pump(&s), 0, "手动请求在场时自动必须让路");
    assert!(h.auto.queue.is_empty() && h.auto.in_flight.is_empty());

    // 自动先派发后在途出现手动请求：迟到回包不写缓存、不覆盖手动状态。
    h.previews.clear();
    assert_eq!(h.pump(&s), 1);
    let job = h.jobs[0].clone();
    h.previews
        .insert("A/L0/M1".into(), ApplePreviewPhase::Loading);
    let out = h.deliver(&job, AppleFetchOutcome::ReadyBytes(vec![8, 8]), &s);
    assert!(out.discarded);
    assert!(!h.disk_has(&job));
    assert!(!h.thumbs.has_entry(&h.thumb_key(0, 512)));
    assert_eq!(
        h.previews.get("A/L0/M1"),
        Some(&ApplePreviewPhase::Loading)
    );
    assert_eq!(
        h.display_action(0, 512, h.previews.get("A/L0/M1")),
        AppleLocalAction::Loading
    );
}

#[test]
fn revoke_clear_cache_and_late_result_are_rejected_without_writing_old_bytes() {
    let mut h = IsolatedFlow::new(vec![apple_image("A/L0/V1", 300, 300)]);
    h.thumbs.mark_cloud(h.thumb_key(0, 512));
    let s = screen(vec![card("A/L0/V1", 512, 0)]);
    settle_flow(&mut h, &s);
    assert_eq!(h.pump(&s), 1);
    let job = h.jobs[0].clone();

    // 权限撤销（上下文不再允许）：停止自动并丢弃迟到回包，不落盘。
    h.allowed = false;
    assert_eq!(h.observe(Some(s.clone())), AppleAutoObserve::Idle);
    assert!(job.cancel.load(Ordering::Relaxed));
    assert!(h.pump(&s) == 0);
    let out = h.deliver(&job, AppleFetchOutcome::ReadyBytes(vec![1, 1, 1]), &s);
    assert!(out.discarded);
    assert!(!h.disk_has(&job));
    assert!(!h.thumbs.has_entry(&h.thumb_key(0, 512)));

    // 恢复授权后重新派发；模拟清缓存竞态（取消 + 清内存 + 推进代次）后迟到旧图不写回。
    h.allowed = true;
    assert_eq!(h.refresh(Some(s.clone())), 1);
    let job2 = h.jobs[1].clone();
    let stale_generation = job2.generation;
    h.auto.cancel_all();
    h.thumbs.clear();
    h.local_error(0, 512, CLOUD_ONLY_ERROR);
    assert_eq!(h.refresh(Some(s.clone())), 1);
    let job3 = h.jobs[2].clone();
    assert!(job3.generation > stale_generation);
    let late = h.deliver(
        &job2,
        AppleFetchOutcome::ReadyBytes(vec![2, 2, 2]),
        &s,
    );
    assert!(late.discarded);
    assert!(!h.disk_has(&job2));
    assert!(!h.thumbs.has_entry(&h.thumb_key(0, 512)));
    let ok = h.deliver(&job3, AppleFetchOutcome::ReadyBytes(synthetic_jpeg(12, 12)), &s);
    assert!(ok.applied.is_some());
    assert!(h.disk_has(&job3));
}

#[test]
fn settings_dialog_cache_pause_context_and_inflight_cancel_are_enforced() {
    let base = AppleAutoContext {
        data_saver: false,
        cache_pending: false,
        settings_open: false,
        modal_blocked: false,
        search_overlay: false,
        gallery_active: true,
        apple_active: true,
        phase_ready: true,
        permission_can_read: true,
        live_verified: true,
    };
    assert!(apple_auto_context_allowed(&base));
    assert!(!apple_auto_context_allowed(&AppleAutoContext {
        live_verified: false,
        ..base
    }));
    assert!(!apple_auto_context_allowed(&AppleAutoContext {
        settings_open: true,
        ..base
    }));
    assert!(!apple_auto_context_allowed(&AppleAutoContext {
        modal_blocked: true,
        ..base
    }));
    assert!(!apple_auto_context_allowed(&AppleAutoContext {
        cache_pending: true,
        ..base
    }));
    assert!(!apple_auto_context_allowed(&AppleAutoContext {
        data_saver: true,
        ..base
    }));

    // 设置/弹窗打开：allowed=false → 观察立即取消在途/队列，迟到回包丢弃。
    let mut h = IsolatedFlow::new(vec![apple_image("A/L0/S1", 300, 300)]);
    h.thumbs.mark_cloud(h.thumb_key(0, 512));
    let s = screen(vec![card("A/L0/S1", 512, 0)]);
    settle_flow(&mut h, &s);
    assert_eq!(h.pump(&s), 1);
    let job = h.jobs[0].clone();
    h.allowed = apple_auto_context_allowed(&AppleAutoContext {
        settings_open: true,
        ..base
    });
    assert!(!h.allowed);
    assert_eq!(h.observe(Some(s.clone())), AppleAutoObserve::Idle);
    assert!(job.cancel.load(Ordering::Relaxed));
    assert!(h.auto.in_flight.is_empty() && h.auto.queue.is_empty());
    let late = h.deliver(&job, AppleFetchOutcome::ReadyBytes(vec![4, 4]), &s);
    assert!(late.discarded && !h.disk_has(&job));

    // 关闭设置后恢复：重新观察稳定并派发，允许成功落地。
    h.allowed = true;
    settle_flow(&mut h, &s);
    assert_eq!(h.pump(&s), 1);
    let job2 = h.jobs[1].clone();
    assert!(h
        .deliver(&job2, AppleFetchOutcome::ReadyBytes(synthetic_jpeg(14, 14)), &s)
        .applied
        .is_some());
}

#[test]
fn blur_epoch_mismatch_and_inflight_recheck_block_auto_without_blanking_display() {
    use fullfold_core::apple_photos::PhotoPermission;

    let mut st = ApplePhotosState::default();
    st.permission = PhotoPermission::Authorized;
    st.permission_checked = true;
    st.checked_epoch = 7;
    let ctx = |live_verified: bool| AppleAutoContext {
        data_saver: false,
        cache_pending: false,
        settings_open: false,
        modal_blocked: false,
        search_overlay: false,
        gallery_active: true,
        apple_active: true,
        phase_ready: true,
        permission_can_read: true,
        live_verified,
    };
    assert!(st.live_verified(true, Some(7)));
    assert!(apple_auto_context_allowed(&ctx(st.live_verified(true, Some(7)))));
    assert!(!st.display_unverified(true));

    // App 失焦（active_foreground_epoch = None）：严格动作门拦截，但展示不白屏。
    assert!(!st.live_verified(true, None));
    assert!(!apple_auto_context_allowed(&ctx(st.live_verified(true, None))));
    assert!(!st.display_unverified(true));

    // 前台代际推进但尚未核验：同样拦截，不自动联网。
    assert!(!st.live_verified(true, Some(8)));
    assert!(!apple_auto_context_allowed(&ctx(st.live_verified(true, Some(8)))));
    assert!(!st.display_unverified(true));

    // 静默复核在途（同代际）：拦截，展示保留旧网格。
    st.checking = Some((7, 3));
    assert!(!st.live_verified(true, Some(7)));
    assert!(!apple_auto_context_allowed(&ctx(st.live_verified(true, Some(7)))));
    assert!(!st.display_unverified(true));

    // 后台拥塞待补查：仍拦截且不白屏；退避次数递增。
    st.checking = None;
    let (attempt, token) = st.defer_recheck_after_congestion();
    assert_eq!(attempt, 1);
    assert!(st.recheck_retry_pending());
    assert_eq!(st.recheck_retry_token(), token);
    assert!(!st.live_verified(true, Some(7)));
    assert!(!apple_auto_context_allowed(&ctx(st.live_verified(true, Some(7)))));
    assert!(!st.display_unverified(true));
    let (attempt2, token2) = st.defer_recheck_after_congestion();
    assert_eq!(attempt2, 2);
    assert_ne!(token2, token);

    // 复核成功清零退避后恢复放行；权限不可读仍拒绝。
    st.clear_recheck_retry();
    assert!(!st.recheck_retry_pending());
    assert!(st.live_verified(true, Some(7)));
    assert!(apple_auto_context_allowed(&ctx(st.live_verified(true, Some(7)))));
    st.permission = PhotoPermission::Denied;
    assert!(!st.live_verified(true, Some(7)));
}

#[test]
fn canceled_and_busy_local_error_sentinels_map_to_independent_retryable_states() {
    let mut h = IsolatedFlow::new(vec![apple_image("A/L0/C1", 300, 300)]);
    h.local_error(0, 512, CANCELED_ERROR);
    let key = h.thumb_key(0, 512);
    assert!(h.thumbs.canceled(&key));
    assert_eq!(h.thumbs.failure_kind(&key), Some(ThumbErrorKind::Canceled));
    assert!(h.auto.retry_entry(&AppleAutoKey::new("A/L0/C1", 512)).is_some());
    assert_eq!(h.display_action(0, 512, None), AppleLocalAction::RetryCanceled);

    // 已取消/可恢复键不被 request 重复入队，显式清缓存/刷新后恢复。
    let mut h2 = IsolatedFlow::new(vec![apple_image("A/L0/C2", 300, 300)]);
    let busy = encode_busy_error("后台任务过多，请稍后重试");
    assert_eq!(classify_thumb_error(&busy), ThumbErrorKind::Busy);
    h2.local_error(0, 512, &busy);
    let key2 = h2.thumb_key(0, 512);
    assert_eq!(
        h2.thumbs.failure_kind(&key2),
        Some(ThumbErrorKind::Busy)
    );
    assert!(!h2.thumbs.cloud(&key2));
    h2.thumbs.clear_apple_failures();
    assert!(h2.thumbs.failure_kind(&key2).is_none());
    h2.auto.invalidate_failures();
    assert_eq!(h2.auto.retryable_len(), 0);
}

#[test]
fn corrupted_auto_jpeg_is_not_cached_and_recovers_with_valid_synthetic_jpeg() {
    let mut h = IsolatedFlow::new(vec![apple_image("A/L0/J1", 320, 240)]);
    h.thumbs.mark_cloud(h.thumb_key(0, 512));
    let s = screen(vec![card("A/L0/J1", 512, 0)]);
    settle_flow(&mut h, &s);
    assert_eq!(h.pump(&s), 1);
    let bad = h.jobs[0].clone();

    // 损坏数据：视为可恢复 InvalidData，不落盘、不冒充云端/永久失败，可受控重试。
    let out = h.deliver(
        &bad,
        AppleFetchOutcome::ReadyBytes(vec![0xff, 0xd8, 0x00, 0x01, 0x02]),
        &s,
    );
    assert!(!out.discarded && !out.permanent_failure);
    assert!(out.applied.is_none());
    assert!(out.next_retry_delay_ms.is_some());
    assert!(!h.disk_has(&bad), "损坏字节绝不能写入最终缓存");
    assert!(!h.thumbs.has_entry(&h.thumb_key(0, 512)));
    assert!(!h.thumbs.cloud(&h.thumb_key(0, 512)));
    assert_eq!(
        h.thumbs.failure_kind(&h.thumb_key(0, 512)),
        Some(ThumbErrorKind::InvalidData)
    );
    assert!(h.auto.failed.is_empty());
    assert_eq!(h.display_action(0, 512, None), AppleLocalAction::Retry);

    // 退避后受控重试，返回有效合成 JPEG：解码尺寸与像素正确并显示为真实缩略图。
    let wait = h.auto.next_retry_delay_ms(h.now_ms).unwrap();
    h.now_ms += wait + 1;
    assert_eq!(h.pump(&s), 1);
    let good = h.jobs[1].clone();
    assert!(good.generation > bad.generation);
    let jpeg = synthetic_jpeg(32, 20);
    let ok = h.deliver(&good, AppleFetchOutcome::ReadyBytes(jpeg), &s);
    let (_, path) = ok.applied.expect("有效 JPEG 应落地");
    assert!(h.disk_has(&good));
    assert_decoded_jpeg(&path, 32, 20);
    assert_eq!(
        h.displayed_thumb(0, 512),
        Some(path.clone()),
        "损坏恢复后卡片必须显示有效合成 JPEG"
    );
    assert_decoded_jpeg(&h.displayed_thumb(0, 512).unwrap(), 32, 20);
    assert!(h.thumbs.has_entry(&h.thumb_key(0, 512)));
    assert!(h.thumbs.failure_kind(&h.thumb_key(0, 512)).is_none());
    assert_eq!(h.display_action(0, 512, None), AppleLocalAction::None);
    // 已成功后的旧损坏回包迟到：不再回退卡片或写回缓存。
    let late = h.deliver(
        &bad,
        AppleFetchOutcome::ReadyBytes(vec![0xff, 0xd8, 0x00, 0x02]),
        &s,
    );
    assert!(late.discarded);
    assert_decoded_jpeg(&path, 32, 20);
    assert_eq!(h.display_action(0, 512, None), AppleLocalAction::None);
}

#[test]
fn invalidation_clears_permanent_and_retryable_state_without_touching_other_assets() {
    let mut auto = AppleAutoState::default();
    let k1 = AppleAutoKey::new("A/L0/X1", 512);
    let k2 = AppleAutoKey::new("A/L0/X2", 512);
    auto.mark_failed(k1.clone());
    auto.record_transient_failure(&k2, AppleAutoFailureKind::Busy, 1000);
    assert!(auto.is_failed(&k1));
    assert!(auto.retry_entry(&k2).is_some());
    auto.invalidate_failures();
    assert!(!auto.is_failed(&k1));
    assert_eq!(auto.retryable_len(), 0);
}

#[test]
fn header_menu_state_closes_all_menus_for_outside_click_escape_nav_and_settings() {
    let mut apple = ApplePhotosState::default();
    for (arrange, filter, date, album) in [
        (true, false, false, false),
        (false, true, false, false),
        (false, false, true, false),
        (false, false, false, true),
    ] {
        apple.arrange_menu_open = arrange;
        apple.filter_menu_open = filter;
        apple.date_jump_open = date;
        apple.album_picker_open = album;
        apple.date_range_error = Some("bad".into());
        apple.rail_hover_month = Some((2026, 12));
        assert!(apple.any_header_menu_open());
        apple.close_header_menus();
        assert!(!apple.any_header_menu_open());
        assert!(apple.date_range_error.is_none());
        assert!(apple.rail_hover_month.is_none());
    }
}
