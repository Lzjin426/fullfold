//! Apple / iCloud 当前屏自动补图回归：真实相交几何、停滚防抖、并发上限、去重、
//! 省流量默认/即时取消、失败不循环、滚走/撤权不回填与手动独立取消对象。

use std::sync::atomic::Ordering;

use gpui_kit::px;

use crate::state::apple_auto::{
    apple_auto_card_decision, apple_visible_cards, apple_visible_cards_for_timeline,
    AppleAutoCardDecision, AppleAutoKey, AppleAutoObserve, AppleAutoScreen, AppleAutoState,
    AppleVisibleCard, APPLE_AUTO_MAX_INFLIGHT,
};
use crate::state::quiet::{ApplePhotosState, ApplePreviewPhase};
use crate::ui::quiet_gallery_view::{
    build_quiet_masonry, build_quiet_rows, quiet_row_tile_h, QuietFlatRow, QUIET_CARD_GAP,
    QUIET_LIST_ROW_H,
};
use fullfold_core::config::settings::{load_from, parse_settings_json, save_to, AppSettings};
use fullfold_core::quiet_gallery::QuietImage;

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

fn folder_image(rel: &str, width: u32, height: u32) -> QuietImage {
    QuietImage {
        rel: rel.to_string(),
        name: rel.rsplit('/').next().unwrap_or(rel).to_string(),
        width,
        height,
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

fn screen(cards: Vec<AppleVisibleCard>, layout_epoch: u64, scroll_top: f32) -> AppleAutoScreen {
    AppleAutoScreen {
        layout_key: (0, 3, layout_epoch, 0),
        scroll_top_bits: scroll_top.to_bits(),
        viewport_h_bits: 600f32.to_bits(),
        cards,
    }
}

fn rows_and_sizes(
    mode: u8,
    cols: usize,
    total: usize,
    tile_scale: f32,
    top_h: f32,
) -> (Vec<QuietFlatRow>, Vec<gpui_kit::Size<gpui_kit::Pixels>>) {
    let plan = build_quiet_rows(total, mode, cols, tile_scale, top_h);
    let mut next = 0usize;
    let mut rows = Vec::new();
    let mut sizes = Vec::new();
    for (h, count) in plan {
        if count == usize::MAX {
            rows.push(QuietFlatRow { start: usize::MAX });
        } else {
            rows.push(QuietFlatRow { start: next });
            next += count;
        }
        sizes.push(gpui_kit::size(px(1000.0), px(h)));
    }
    (rows, sizes)
}

fn settle_screen(auto: &mut AppleAutoState, screen: AppleAutoScreen) {
    let observe = auto.observe(Some(screen.clone()), true, true);
    let AppleAutoObserve::ArmTimer { token } = observe else {
        panic!("新屏应武装停滚计时，实际 {observe:?}");
    };
    assert!(!auto.screen_stable, "停滚计时到期前不得稳定派发");
    assert!(auto.after_settle(token, Some(screen), true, true));
    assert!(auto.screen_stable);
}

#[test]
fn masonry_geometry_intersects_cards_individually_including_long_image_from_previous_band() {
    // 真实 build_quiet_masonry 排版：顶部 700 让长图从 band0 (y=700) 开始，height=1200。
    // 视口从 800 开始（band0 自身已在屏上方），但长图仍真实伸入视口，必须算可见。
    let flat = vec![
        apple_image("A/L0/TALL", 100, 400), // aspect 0.25 → 300/0.25=1200 上限
        apple_image("A/L0/OFFSCREEN", 300, 300),
        apple_image("A/L0/BELOW", 300, 300),
    ];
    let tile_w = 300.0;
    let masonry = build_quiet_masonry(&flat, 1, tile_w, 700.0);
    assert_eq!(masonry.cards[0].y, 700.0);
    assert_eq!(masonry.cards[0].h, 1200.0);
    assert!(masonry.cards[1].y > 1200.0, "后续卡片在屏外/预取带内");
    let got = apple_visible_cards(
        &flat,
        (0, 1, 7, (tile_w * 2.0) as u32),
        &masonry.bands,
        &[],
        &[],
        0.0,
        800.0,
        200.0,
    );
    assert_eq!(
        got,
        vec![AppleVisibleCard {
            flat_ix: 0,
            local_id: "A/L0/TALL".into(),
            px: 512,
        }],
        "上一带伸入视口的长图必须逐个按矩形相交命中；整段带区/预取/屏外卡片不得混入"
    );
    // 整个视口滚到卡片之外：即使虚拟列表回调可能仍带回缓冲行，也不应返回任何卡片。
    let far = apple_visible_cards(
        &flat,
        (0, 1, 7, (tile_w * 2.0) as u32),
        &masonry.bands,
        &[],
        &[],
        0.0,
        9000.0,
        200.0,
    );
    assert!(far.is_empty());
}

#[test]
fn rows_and_list_geometry_exclude_prefetch_and_offscreen_rows() {
    let flat: Vec<QuietImage> = (0..8)
        .map(|i| apple_image(&format!("A/L0/{i}"), 300, 300))
        .collect();
    let cols = 2usize;
    let top_h = 56.0f32;
    let tile_scale = 200.0f32;
    let row_card_h = quiet_row_tile_h(tile_scale);
    let row_step = row_card_h + QUIET_CARD_GAP;
    let (rows, sizes) = rows_and_sizes(1, cols, flat.len(), tile_scale, top_h);
    // 视口 [200, 400)：第 0 行底边 56+row_card_h 跨过 200 下缘；第 1 行完整可见；
    // 第 2 行起点 56+2*row_step > 400，属于预取/缓冲行，不得入自动补图。
    let scroll_top = 200.0f32;
    let viewport_h = 200.0f32;
    let got = apple_visible_cards(
        &flat,
        (1, cols as usize, 1, 0),
        &[],
        &rows,
        &sizes,
        row_card_h,
        scroll_top,
        viewport_h,
    );
    let ids: Vec<String> = got.iter().map(|c| c.local_id.clone()).collect();
    assert_eq!(ids, vec!["A/L0/0", "A/L0/1", "A/L0/2", "A/L0/3"]);
    assert!(got.iter().all(|c| c.px == 512));
    assert!(56.0 + 2.0 * row_step > scroll_top + viewport_h);

    // 列表模式：只取真实相交行，目标尺寸为 256；整屏离屏返回空。
    let (list_rows, list_sizes) =
        rows_and_sizes(2, 1, flat.len(), tile_scale, top_h);
    let list_top = top_h + QUIET_LIST_ROW_H * 2.5;
    let list = apple_visible_cards(
        &flat,
        (2, 1, 1, 0),
        &[],
        &list_rows,
        &list_sizes,
        QUIET_LIST_ROW_H,
        list_top,
        QUIET_LIST_ROW_H,
    );
    assert_eq!(list.len(), 2, "跨半行 + 半行，缓冲行不得混入");
    assert_eq!(list[0].flat_ix, 2);
    assert_eq!(list[1].flat_ix, 3);
    assert!(list.iter().all(|c| c.px == 256));
    let offscreen = apple_visible_cards(
        &flat,
        (2, 1, 1, 0),
        &[],
        &list_rows,
        &list_sizes,
        QUIET_LIST_ROW_H,
        50_000.0,
        QUIET_LIST_ROW_H,
    );
    assert!(offscreen.is_empty());
}

#[test]
fn ordinary_folder_images_never_enter_photo_auto_queue() {
    let flat = vec![
        folder_image("photos/a.jpg", 300, 300),
        folder_image("photos/b.jpg", 300, 300),
    ];
    let masonry = build_quiet_masonry(&flat, 1, 300.0, 0.0);
    let got = apple_visible_cards(
        &flat,
        (0, 1, 1, 600),
        &masonry.bands,
        &[],
        &[],
        0.0,
        0.0,
        600.0,
    );
    assert!(got.is_empty(), "普通外部目录不得进入相册自动联网队列");
    let mut auto = AppleAutoState::default();
    let empty = screen(vec![], 1, 0.0);
    assert_eq!(auto.observe(Some(empty), true, true), AppleAutoObserve::Idle);
    assert!(!auto.screen_stable);
    assert!(!auto.timer_armed);
    assert!(auto.take_dispatch().is_empty());
}

#[test]
fn debounce_only_dispatches_after_stop_and_fast_scroll_stays_zero_requests() {
    let mut auto = AppleAutoState::default();
    let key = AppleAutoKey::new("A/L0/1", 512);
    // 快速滚过多个屏幕：每次都重新计时，旧计时器即使触发也因 token 过期而失败。
    let mut tokens = Vec::new();
    for i in 0..6 {
        let s = screen(vec![card(&format!("A/L0/{i}"), 512, 0)], 1, i as f32 * 120.0);
        let AppleAutoObserve::ArmTimer { token } = auto.observe(Some(s), true, true) else {
            panic!("屏幕变化应武装计时");
        };
        tokens.push(token);
        assert!(auto.enqueue(&key) == false, "停滚稳定前不得入队");
        assert!(auto.take_dispatch().is_empty(), "停滚稳定前零自动请求");
    }
    // 只有最后一次屏幕（scroll_top=600, A/L0/5）可能稳定。
    let latest = screen(vec![card("A/L0/5", 512, 0)], 1, 600.0);
    for token in &tokens[..tokens.len() - 1] {
        assert!(!auto.after_settle(*token, Some(latest.clone()), true, true));
    }
    assert!(!auto.screen_stable);
    assert!(auto.after_settle(*tokens.last().unwrap(), Some(latest.clone()), true, true));
    assert!(auto.screen_stable);
    let latest_key = AppleAutoKey::new("A/L0/5", 512);
    assert!(auto.enqueue(&latest_key));
    assert_eq!(auto.take_dispatch().len(), 1);

    // 停滚计时到期时若布局/滚动/切库已变，即使尚未重新渲染也不得按旧屏派发。
    let mut auto = AppleAutoState::default();
    let observed = screen(vec![card("A/L0/OLD", 512, 0)], 2, 0.0);
    let AppleAutoObserve::ArmTimer { token } = auto.observe(Some(observed), true, true)
    else {
        panic!();
    };
    let changed = screen(vec![card("A/L0/NEW", 512, 0)], 2, 400.0);
    assert!(!auto.after_settle(token, Some(changed), true, true));
    assert!(!auto.screen_stable);
    assert!(auto.in_flight.is_empty());
    assert!(auto.queue.is_empty());
}

#[test]
fn auto_queue_caps_two_inflight_dedupes_by_asset_size_and_keeps_only_current_screen() {
    let mut auto = AppleAutoState::default();
    let cards = vec![
        card("A/L0/1", 512, 0),
        card("A/L0/1", 256, 0), // 同资产不同尺寸允许作为不同键
        card("A/L0/2", 512, 1),
        card("A/L0/3", 512, 2),
    ];
    let s = screen(cards.clone(), 1, 0.0);
    settle_screen(&mut auto, s.clone());
    let k1 = AppleAutoKey::new("A/L0/1", 512);
    let k2 = AppleAutoKey::new("A/L0/2", 512);
    let k3 = AppleAutoKey::new("A/L0/3", 512);
    let k_other_px = AppleAutoKey::new("A/L0/1", 256);
    assert!(auto.enqueue(&k1));
    assert!(!auto.enqueue(&k1), "同资产同尺寸去重");
    assert!(auto.enqueue(&k2));
    assert!(auto.enqueue(&k3));
    assert!(auto.enqueue(&k_other_px));
    // 不在当前屏的键入不了队。
    assert!(!auto.enqueue(&AppleAutoKey::new("A/L0/OFFSCREEN", 512)));
    let first = auto.take_dispatch();
    assert_eq!(first.len(), APPLE_AUTO_MAX_INFLIGHT);
    assert_eq!(first.len(), 2);
    assert!(first.iter().all(|d| auto.in_flight.contains_key(&d.key)));
    assert_ne!(first[0].generation, first[1].generation);
    assert!(auto.take_dispatch().is_empty(), "严格不超过 2 个自动请求在途");
    // 一个回来后才派下一个，仍不超过上限。
    let k_first = first[0].key.clone();
    assert!(!auto.finish_request(&k_first, first[0].generation + 1));
    assert!(auto.finish_request(&k_first, first[0].generation));
    let second = auto.take_dispatch();
    assert_eq!(second.len(), 1);
    assert_eq!(auto.in_flight.len(), 2);
    // 屏变化（滚走）：未完成自动任务全部取消且旧回包无法受理；队列清空。
    let moved = screen(vec![card("A/L0/9", 512, 0)], 1, 600.0);
    let AppleAutoObserve::ArmTimer { .. } = auto.observe(Some(moved), true, true) else {
        panic!();
    };
    assert!(first[1].cancel.load(Ordering::Relaxed));
    assert!(second[0].cancel.load(Ordering::Relaxed));
    assert!(auto.in_flight.is_empty());
    assert!(auto.queue.is_empty());
    assert!(!auto.finish_request(&first[1].key, first[1].generation));
    assert!(!auto.finish_request(&second[0].key, second[0].generation));
    // 回到相同屏幕也不能让已取消回包复活；需要重新停滚后新代次。
    assert!(matches!(
        auto.observe(Some(s), true, true),
        AppleAutoObserve::ArmTimer { .. }
    ));
}

#[test]
fn cancel_asset_uses_separate_cancel_object_and_failed_never_auto_loops() {
    let mut auto = AppleAutoState::default();
    let s = screen(
        vec![
            card("A/L0/1", 512, 0),
            card("A/L0/2", 512, 1),
            card("A/L0/3", 512, 2),
        ],
        1,
        0.0,
    );
    settle_screen(&mut auto, s);
    let k1 = AppleAutoKey::new("A/L0/1", 512);
    let k2 = AppleAutoKey::new("A/L0/2", 512);
    let k3 = AppleAutoKey::new("A/L0/3", 512);
    for k in [&k1, &k2, &k3] {
        assert!(auto.enqueue(k));
    }
    let first = auto.take_dispatch();
    assert_eq!(first.len(), 2);
    // 手动出场资产 1：只取消资产 1 的自动取消对象；资产 2 的在途与手动无关对象不受影响。
    auto.cancel_asset("A/L0/1");
    let a = first.iter().find(|d| d.key == k1).unwrap();
    let b = first.iter().find(|d| d.key == k2).unwrap();
    assert!(a.cancel.load(Ordering::Relaxed));
    assert!(!b.cancel.load(Ordering::Relaxed));
    assert!(!auto.finish_request(&k1, a.generation), "被手动让路的迟到回包必须丢弃");
    assert!(auto.finish_request(&k2, b.generation));
    // 资产 3 的排队项也在 cancel_asset 后清理。
    auto.cancel_asset("A/L0/3");
    assert!(!auto.queue.contains(&k3));
    // 自动失败/超时/系统取消：记录后不自动重入队，换屏回来也不循环。
    auto.mark_failed(k2.clone());
    assert!(!auto.enqueue(&k2));
    assert!(auto.is_failed(&AppleAutoKey::new("A/L0/2", 256)), "换目标尺寸也不自动重试");
    assert!(auto.take_dispatch().is_empty());
    let moved = screen(vec![card("A/L0/2", 512, 0)], 1, 300.0);
    settle_screen(&mut auto, moved);
    assert!(!auto.enqueue(&k2));
    assert!(auto.take_dispatch().is_empty());
    auto.cancel_all();
    assert!(auto.is_failed(&k2), "普通取消不得清掉失败记忆，避免自动循环");
    auto.reset_for_library();
    assert!(!auto.is_failed(&k2), "换库重置后失败记忆清空");
}

#[test]
fn local_hit_and_manual_requests_never_enqueue_auto_network() {
    // 内存命中：不联网。
    assert_eq!(
        apple_auto_card_decision(true, true, false, None),
        AppleAutoCardDecision::Ignore
    );
    // 未确认云端（本地小图仍在查 / 失败 / 取消）：不联网。
    assert_eq!(
        apple_auto_card_decision(false, false, false, Some(&ApplePreviewPhase::Idle)),
        AppleAutoCardDecision::Ignore
    );
    // 自动已失败：不自动循环。
    assert_eq!(
        apple_auto_card_decision(false, true, true, None),
        AppleAutoCardDecision::Ignore
    );
    // 手动请求已出现：加载中 / 离线 / 失败 / 取消都让手动主导，自动不抢也不覆盖。
    for phase in [
        ApplePreviewPhase::Loading,
        ApplePreviewPhase::CloudOnly,
        ApplePreviewPhase::Failed("失败".into()),
        ApplePreviewPhase::Canceled,
    ] {
        assert_eq!(
            apple_auto_card_decision(false, true, false, Some(&phase)),
            AppleAutoCardDecision::Ignore,
            "手动阶段 {phase:?} 时自动必须避让"
        );
    }
    // 已有成功高清预览：只本地派生小图，不联网。
    assert_eq!(
        apple_auto_card_decision(
            false,
            true,
            false,
            Some(&ApplePreviewPhase::Ready(std::path::PathBuf::from("preview.jpg")))
        ),
        AppleAutoCardDecision::DeriveFromPreview
    );
    // 仅“本地确认云端 + 手动空闲”才自动入队。
    assert_eq!(
        apple_auto_card_decision(false, true, false, None),
        AppleAutoCardDecision::Enqueue
    );
    assert_eq!(
        apple_auto_card_decision(false, true, false, Some(&ApplePreviewPhase::Idle)),
        AppleAutoCardDecision::Enqueue
    );
}

#[test]
fn data_saver_defaults_old_config_roundtrip_and_immediate_cancel_drop() {
    // 旧配置缺少字段 / 默认值：省流量关闭，即默认启用当前屏自动补图。
    let default = AppSettings::default();
    assert!(!default.apple_photos_data_saver);
    let old = parse_settings_json(r#"{"theme":"light"}"#);
    assert!(!old.apple_photos_data_saver);
    let enabled = parse_settings_json(r#"{"apple_photos_data_saver":true}"#);
    assert!(enabled.apple_photos_data_saver);
    // 字段类型损坏时宽容解析：其余合法字段保留，省流量回退默认关闭。
    let lenient = parse_settings_json(r#"{"apple_photos_data_saver":"yes","theme":"dark"}"#);
    assert!(!lenient.apple_photos_data_saver);
    assert_eq!(lenient.theme, "dark");
    // 保存后重新读取保持一致。
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("settings.json");
    let mut custom = AppSettings::default();
    custom.apple_photos_data_saver = true;
    save_to(&path, &custom).unwrap();
    assert!(load_from(&path).apple_photos_data_saver);

    // 开启省流量（AppView 调 cancel_apple_auto_requests + observe enabled=false）：
    // 立即取消在途对象并废弃队列，旧回包无法回填，此后不再入队/派发。
    let mut apple = ApplePhotosState::default();
    let s = screen(vec![card("A/L0/1", 512, 0)], 1, 0.0);
    settle_screen(&mut apple.auto, s.clone());
    let key = AppleAutoKey::new("A/L0/1", 512);
    assert!(apple.auto.enqueue(&key));
    let dispatched = apple.auto.take_dispatch();
    assert_eq!(dispatched.len(), 1);
    apple.cancel_auto_requests();
    assert!(dispatched[0].cancel.load(Ordering::Relaxed));
    assert!(!apple.auto.finish_request(&key, dispatched[0].generation));
    assert_eq!(
        apple.auto.observe(Some(s), false, true),
        AppleAutoObserve::Idle
    );
    assert!(apple.auto.queue.is_empty() && apple.auto.in_flight.is_empty());
    assert!(!apple.auto.enqueue(&key));
    assert!(apple.auto.take_dispatch().is_empty());

    // 失败后保留手动重试入口所需的失败占位，但自动队列不再重试该键。
    let mut thumbs = crate::ui::quiet_gallery_view::QuietThumbCache::new();
    let thumb_key = (
        std::path::PathBuf::from(fullfold_core::quiet_gallery::APPLE_PHOTO_SOURCE_PREFIX.to_string() + "A/L0/1"),
        512u32,
    );
    thumbs.insert(thumb_key.clone(), std::path::PathBuf::from("local.jpg"));
    assert!(thumbs.has_entry(&thumb_key));
    thumbs.mark_failed(thumb_key.clone());
    assert!(thumbs.failed(&thumb_key));
    assert!(!thumbs.cloud(&thumb_key));
}

#[test]
fn manual_and_auto_cancel_objects_are_separate_and_resets_keep_generations_apart() {
    let mut apple = ApplePhotosState::default();
    let (preview_gen, preview_cancel) = apple.begin_preview_request_for("A/L0/1");
    assert!(!preview_cancel.load(Ordering::Relaxed));
    let s = screen(vec![card("A/L0/1", 512, 0)], 1, 0.0);
    settle_screen(&mut apple.auto, s.clone());
    let key = AppleAutoKey::new("A/L0/1", 512);
    assert!(apple.auto.enqueue(&key));
    let dispatched = apple.auto.take_dispatch();
    assert_eq!(dispatched.len(), 1);
    assert_eq!(dispatched[0].key, key);
    // 自动取消全部：不触碰手动预览的取消开关与代次。
    apple.cancel_auto_requests();
    assert!(dispatched[0].cancel.load(Ordering::Relaxed));
    assert!(!preview_cancel.load(Ordering::Relaxed));
    assert!(apple.preview_result_current(preview_gen));
    // 手动开始（cancel_asset）：也不触碰手动自己的取消对象；另一资产的自动任务仍在。
    assert!(apple.auto.after_settle(apple.auto.settle_token, None, false, false) == false);
    let s2 = screen(
        vec![card("A/L0/1", 512, 0), card("A/L0/2", 512, 1)],
        1,
        0.0,
    );
    settle_screen(&mut apple.auto, s2);
    let k1 = AppleAutoKey::new("A/L0/1", 512);
    let k2 = AppleAutoKey::new("A/L0/2", 512);
    assert!(apple.auto.enqueue(&k1));
    assert!(apple.auto.enqueue(&k2));
    let dispatched = apple.auto.take_dispatch();
    assert_eq!(dispatched.len(), 2);
    apple.auto.cancel_asset("A/L0/1");
    assert!(dispatched[0].cancel.load(Ordering::Relaxed));
    assert!(!dispatched[1].cancel.load(Ordering::Relaxed));
    assert!(!preview_cancel.load(Ordering::Relaxed));
    assert!(apple.preview_result_current(preview_gen));

    // 换库重置：旧自动请求取消且代次不回退；新库同资产请求代次不同，旧回包不撞新请求。
    apple.cancel_auto_requests();
    let old_s = screen(vec![card("A/L0/OLD", 512, 0)], 1, 0.0);
    settle_screen(&mut apple.auto, old_s);
    let old_key = AppleAutoKey::new("A/L0/OLD", 512);
    assert!(apple.auto.enqueue(&old_key));
    let old_dispatch = apple.auto.take_dispatch();
    assert_eq!(old_dispatch.len(), 1);
    apple.reset_for_library();
    assert!(old_dispatch[0].cancel.load(Ordering::Relaxed));
    assert!(!apple.auto.finish_request(&old_key, old_dispatch[0].generation));
    let new_s = screen(vec![card("A/L0/OLD", 512, 0)], 2, 0.0);
    settle_screen(&mut apple.auto, new_s);
    assert!(apple.auto.enqueue(&old_key));
    let new_dispatch = apple.auto.take_dispatch();
    assert_eq!(new_dispatch.len(), 1);
    assert_ne!(new_dispatch[0].generation, old_dispatch[0].generation);
    assert!(!apple.auto.finish_request(&old_key, old_dispatch[0].generation));
    assert!(apple.auto.finish_request(&old_key, new_dispatch[0].generation));
}

#[test]
fn manual_preview_still_works_when_data_saver_is_on() {
    let settings = AppSettings {
        apple_photos_data_saver: true,
        ..AppSettings::default()
    };
    assert!(settings.apple_photos_data_saver);
    let mut apple = ApplePhotosState::default();
    // 省流量开启只阻断自动补图；手动单张预览仍可发起并按自己的代次/资产落地。
    let (manual_gen, _manual_cancel) = apple.begin_preview_request_for_entry("A/L0/1", true);
    assert!(apple.apply_preview_result(
        "A/L0/1".into(),
        manual_gen,
        crate::bg::AppleFetchOutcome::Ready(std::path::PathBuf::from("preview.jpg")),
    ));
    assert!(matches!(
        apple.previews.get("A/L0/1"),
        Some(ApplePreviewPhase::Ready(_))
    ));
    // 自动观察在省流量下即使传入屏幕也不武装计时、不派发。
    let s = screen(vec![card("A/L0/2", 512, 0)], 1, 0.0);
    assert_eq!(
        apple.auto.observe(Some(s), false, true),
        AppleAutoObserve::Idle
    );
    assert!(apple.auto.take_dispatch().is_empty());
}

#[test]
fn context_cancel_and_blocked_observe_drop_late_auto_delivery() {
    let mut apple = ApplePhotosState::default();
    let s = screen(vec![card("A/L0/1", 512, 0)], 1, 0.0);
    settle_screen(&mut apple.auto, s);
    let key = AppleAutoKey::new("A/L0/1", 512);
    assert!(apple.auto.enqueue(&key));
    let dispatched = apple.auto.take_dispatch();
    assert_eq!(dispatched.len(), 1);
    // 撤权 / 收窄 / 权限未知：现有 lifecycle 调 cancel_auto_requests；这里验证状态先撤销，
    // 即便旧回包迟到也因在途记录/代次消失而被丢弃。
    apple.cancel_auto_requests();
    assert!(dispatched[0].cancel.load(Ordering::Relaxed));
    assert!(!apple.auto.finish_request(&key, dispatched[0].generation));
    assert!(apple.auto.in_flight.is_empty());
    assert!(apple.auto.queue.is_empty());
    // 权限未确认 / 上下文不允许时观察直接取消，绝不武装计时。
    let s2 = screen(vec![card("A/L0/2", 512, 0)], 1, 0.0);
    assert_eq!(
        apple.auto.observe(Some(s2), true, false),
        AppleAutoObserve::Idle
    );
    assert!(!apple.auto.timer_armed && !apple.auto.screen_stable);
}

#[test]
fn masonry_visible_cards_dedupe_multiband_owner_and_exact_intersections() {
    // 两列多带：长图 100x600 跨带 0/1；MID 顶边 792 跨带 0/1；BELOW 顶边 1004 在带 1。
    let flat = vec![
        apple_image("A/L0/SHORT", 100, 390),
        apple_image("A/L0/TALL", 100, 600),
        apple_image("A/L0/MID", 300, 300),
        apple_image("A/L0/BELOW", 300, 300),
    ];
    let masonry = build_quiet_masonry(&flat, 2, 200.0, 0.0);
    assert_eq!((masonry.cards[0].y, masonry.cards[0].h), (0.0, 780.0));
    assert_eq!((masonry.cards[1].y, masonry.cards[1].h), (0.0, 1200.0));
    assert_eq!((masonry.cards[2].y, masonry.cards[2].h), (792.0, 200.0));
    assert_eq!((masonry.cards[3].y, masonry.cards[3].h), (1004.0, 200.0));
    assert!(masonry.bands[0].iter().any(|c| c.ix == 1));
    assert!(masonry.bands[1].iter().any(|c| c.ix == 1));
    assert!(masonry.bands[0].iter().any(|c| c.ix == 2));
    assert!(masonry.bands[1].iter().any(|c| c.ix == 2));
    let key = (0, 2, 3, 400u32);
    let ids = |scroll_top: f32, viewport_h: f32| -> Vec<String> {
        apple_visible_cards(
            &flat,
            key,
            &masonry.bands,
            &[],
            &[],
            0.0,
            scroll_top,
            viewport_h,
        )
        .into_iter()
        .map(|c| c.local_id)
        .collect()
    };

    // 视口 [800, 1000)：长图与 792 起的卡片都从上一带伸入，各只返回一次；1004 起的卡 3 在视口外。
    assert_eq!(ids(800.0, 200.0), vec!["A/L0/TALL", "A/L0/MID"]);
    // 顶边已离屏但底边仍与视口相交：[900, 1000) 两张仍必须命中且不重。
    assert_eq!(ids(900.0, 100.0), vec!["A/L0/TALL", "A/L0/MID"]);
    // MID 底边刚好贴视口顶部（992 == top）且 BELOW 顶边 1004 > bottom：严格不相交，只留长图。
    assert_eq!(ids(992.0, 8.0), vec!["A/L0/TALL"]);
    // 视口 [1000, 1050)：MID 已整张滚走，BELOW 部分相交，长图仍命中。
    assert_eq!(ids(1000.0, 50.0), vec!["A/L0/TALL", "A/L0/BELOW"]);
    // 向上滚回原处：不漏、不重、仍是同一集合。
    assert_eq!(ids(800.0, 200.0), vec!["A/L0/TALL", "A/L0/MID"]);
    // 滚回顶部：多带长图仍只出现一次，BELOW 在视口外。
    assert_eq!(ids(0.0, 1000.0), vec!["A/L0/SHORT", "A/L0/TALL", "A/L0/MID"]);
    // 整屏滚出所有卡片：不因缓冲带残留离屏项。
    assert!(ids(9000.0, 300.0).is_empty());
}

#[test]
fn apple_visible_cards_spanning_three_bands_and_duplicate_callbacks_dedupe_requests() {
    // 单列：第一张 h=780，长图 y=792 覆盖 792..1992，横跨带 0/1/2。
    let flat = vec![
        apple_image("A/L0/LONG", 100, 600),
        apple_image("A/L0/TAIL", 300, 300),
    ];
    let masonry = build_quiet_masonry(&flat, 1, 200.0, 0.0);
    let tall = masonry.cards[0];
    assert_eq!((tall.y, tall.h), (0.0, 1200.0));
    let second = masonry.cards[1];
    assert_eq!((second.y, second.h), (1212.0, 200.0));
    for band in 0..masonry.bands.len() {
        if band <= 2 {
            assert!(masonry.bands[band].iter().any(|c| c.ix == 0));
        }
    }
    let got = apple_visible_cards(
        &flat,
        (0, 1, 7, 400),
        &masonry.bands,
        &[],
        &[],
        0.0,
        0.0,
        1400.0,
    );
    let ids: Vec<&str> = got.iter().map(|c| c.local_id.as_str()).collect();
    assert_eq!(ids, vec!["A/L0/LONG", "A/L0/TAIL"], "跨三带卡片只收一次且按平铺序");
    // 重复可视回调：同一屏再次观察保持 Stable，重复入队被去重，派发次数等于唯一可见卡片数。
    let mut auto = AppleAutoState::default();
    let s = screen(got.clone(), 7, 0.0);
    settle_screen(&mut auto, s.clone());
    assert_eq!(auto.observe(Some(s), true, true), AppleAutoObserve::Stable);
    for _ in 0..2 {
        for card in &got {
            let _ = auto.enqueue(&card.key());
        }
    }
    let mut dispatched = Vec::new();
    loop {
        let batch = auto.take_dispatch();
        if batch.is_empty() {
            break;
        }
        for item in batch {
            dispatched.push(item.key.clone());
            assert!(auto.finish_request(&item.key, item.generation));
        }
    }
    dispatched.sort_by(|a, b| a.local_id.cmp(&b.local_id).then(a.px.cmp(&b.px)));
    let mut expected: Vec<AppleAutoKey> = got.iter().map(|card| card.key()).collect();
    expected.sort_by(|a, b| a.local_id.cmp(&b.local_id).then(a.px.cmp(&b.px)));
    expected.dedup();
    assert_eq!(dispatched, expected);
    assert_eq!(dispatched.len(), 2, "重复回调不会放大请求次数");
}


#[test]
fn timeline_visible_cards_follow_layout_geometry_and_force_observe_is_immediate() {
    use crate::ui::quiet_gallery_view::apple_timeline::{
        build_apple_timeline_layout, group_apple_indices, AppleDateMode, AppleLayoutMode,
        AppleLayoutParams,
    };
    let mut flat = vec![
        apple_image("A/L0/STATIC1", 1200, 800),
        folder_image("local/a.jpg", 1200, 800),
        apple_image("A/L0/VIDEO", 1920, 1080),
        apple_image("A/L0/STATIC2", 800, 1200),
        apple_image("A/L0/STATIC3", 1000, 1000),
    ];
    flat[2].is_video = true;
    flat[1].mtime = 0;
    for (i, img) in flat.iter_mut().enumerate() {
        if img.is_apple_photo() && !img.is_video {
            img.mtime = 1_797_465_600_000 - i as i64 * 1000;
        }
    }
    let params = AppleLayoutParams {
        mode: AppleDateMode::Day,
        layout_mode: AppleLayoutMode::Justified,
        content_w: 1000.0,
        avail_w: 960.0,
        target_h: 160.0,
        tile_scale: 215.0,
        gap: 7.0,
    };
    let groups = group_apple_indices(&flat, AppleDateMode::Day, None, None);
    let layout = build_apple_timeline_layout(&groups, &flat, &params);
    let expected_hits: Vec<usize> = layout
        .visible_hits(0.0, 800.0)
        .into_iter()
        .map(|h| h.flat_ix)
        .collect();
    let cards = apple_visible_cards_for_timeline(&flat, &layout, 0.0, 800.0);
    let got: Vec<usize> = cards.iter().map(|c| c.flat_ix).collect();
    assert_eq!(
        got,
        expected_hits
            .into_iter()
            .filter(|&ix| flat[ix].is_apple_photo() && !flat[ix].is_video)
            .collect::<Vec<_>>(),
        "按时间线可见几何顺序取卡片，排除普通目录与视频"
    );
    assert!(cards.iter().all(|c| c.px == 512));
    assert!(cards.iter().all(|c| c.local_id != "A/L0/VIDEO"));
    assert!(cards.iter().any(|c| c.local_id == "A/L0/STATIC1"));
    assert_eq!(cards.len(), 3);

    let timeline_screen = AppleAutoScreen {
        layout_key: (0, layout.rows.len(), 1, layout.avail_w.to_bits()),
        scroll_top_bits: 0f32.to_bits(),
        viewport_h_bits: 800f32.to_bits(),
        cards: cards.clone(),
    };
    let mut auto = AppleAutoState::default();
    assert!(!auto.force_observe(Some(timeline_screen.clone()), false, true), "省流量开启不得强制观察");
    assert!(!auto.force_observe(Some(timeline_screen.clone()), true, false), "上下文不允许不得观察");
    assert!(!auto.force_observe(Some(screen(vec![], 1, 0.0)), true, true), "空屏不派发");
    assert!(auto.force_observe(Some(timeline_screen.clone()), true, true), "关闭省流量立即稳定当前时间线屏");
    assert!(auto.screen_stable);
    assert_eq!(auto.screen.as_ref(), Some(&timeline_screen));
    let k1 = AppleAutoKey::new("A/L0/STATIC1", 512);
    let k2 = AppleAutoKey::new("A/L0/STATIC2", 512);
    assert!(auto.enqueue(&k1));
    assert!(auto.enqueue(&k2));
    assert!(auto.pending_for("A/L0/STATIC1", 512));
    assert!(auto.pending_for("A/L0/STATIC2", 512));
    let dispatched = auto.take_dispatch();
    assert_eq!(dispatched.len(), 2);
    // 开启省流量：立即取消并清空队列、在途与屏幕；旧回包不能回填。
    assert_eq!(auto.observe(None, false, true), AppleAutoObserve::Idle);
    assert!(dispatched.iter().all(|d| d.cancel.load(Ordering::Relaxed)));
    assert!(auto.queue.is_empty() && auto.in_flight.is_empty());
    assert!(!auto.pending_for("A/L0/STATIC1", 512));
    assert!(!auto.finish_request(&k1, dispatched[0].generation));
    // 重新关闭省流量可按真实当前屏再立即观察一次。
    assert!(auto.force_observe(Some(timeline_screen.clone()), true, true));
    assert!(auto.screen_stable);
    // 在设置页关闭省流量（暂不在图库上下文）：回到图库的首次观察跳过停滚防抖直接稳定。
    auto.observe(None, true, false);
    assert!(!auto.force_observe(Some(timeline_screen.clone()), true, false));
    assert_eq!(
        auto.observe(Some(timeline_screen.clone()), true, true),
        AppleAutoObserve::Stable,
        "关闭省流量后首次回到图库立即稳定"
    );
    assert!(auto.screen_stable);
    assert_eq!(auto.screen.as_ref(), Some(&timeline_screen));
}
