use std::collections::HashMap;

use super::{
    RatingFlowState, RatingRequest, rating_click_value, rating_from_values,
    reconcile_rating_results,
};
use crate::api::{Item, ItemKind, ItemStatus, RatingPatchOutcome};

fn item_with_rating(id: &str, rating: u8) -> Item {
    Item {
        id: id.to_string(),
        title: "示例图片".to_string(),
        note: String::new(),
        tags: Vec::new(),
        folders: Vec::new(),
        favorite: false,
        kind: ItemKind::Image,
        status: ItemStatus::Inbox,
        added_at: 0,
        original_filename: "example.png".to_string(),
        ext: "png".to_string(),
        bytes: 0,
        width: 4,
        height: 3,
        sha256: String::new(),
        palette: Vec::new(),
        source_path: None,
        source_url: None,
        source_open_url: None,
        author: None,
        published_at: None,
        excerpt: None,
        reading_min: 0,
        duration_ms: 0,
        expected_bytes: None,
        platform: None,
        video_file: None,
        videos: Vec::new(),
        cover: None,
        inline_images: Vec::new(),
        image_widths: Default::default(),
        site_icon: None,
        author_avatar: None,
        render: None,
        read: true,
        read_progress: 0.0,
        highlights: Vec::new(),
        image_notes: Vec::new(),
        video_notes: Vec::new(),
        failed_images: Vec::new(),
        failed_images_dismissed: false,
        deleted_at: None,
        quiet_doc: None,
        rating,
        sources: Vec::new(),
        template: None,
        is_live_photo: false,
        live_photo_video: None,
        chat: None,
    }
}

fn success(id: &str, rating: u8) -> RatingPatchOutcome {
    RatingPatchOutcome {
        id: id.into(),
        item: Some(item_with_rating(id, rating)),
        error: None,
    }
}

fn failed_readback(id: &str, readback: u8, error: &str) -> RatingPatchOutcome {
    RatingPatchOutcome {
        id: id.into(),
        item: Some(item_with_rating(id, readback)),
        error: Some(error.into()),
    }
}

fn failed_unknown(id: &str, error: &str) -> RatingPatchOutcome {
    RatingPatchOutcome {
        id: id.into(),
        item: None,
        error: Some(error.into()),
    }
}

#[::core::prelude::v1::test]
fn mixed_and_uniform_rating_states() {
    assert_eq!(rating_from_values(&[]), None);
    assert_eq!(rating_from_values(&[4]), Some((4, false)));
    assert_eq!(rating_from_values(&[0, 0]), Some((0, false)));
    assert_eq!(rating_from_values(&[3, 3, 3]), Some((3, false)));
    assert_eq!(rating_from_values(&[3, 5]), Some((3, true)), "多选混合值必须标为混合");
    assert_eq!(rating_from_values(&[7]), Some((5, false)), "越界历史值按 5 星展示");
}

#[::core::prelude::v1::test]
fn clicking_same_star_clears_and_mixed_sets_all() {
    assert_eq!(rating_click_value(4, false, 4), 0, "再点同一星清除");
    assert_eq!(rating_click_value(4, false, 5), 5);
    assert_eq!(rating_click_value(0, false, 2), 2);
    assert_eq!(rating_click_value(3, true, 3), 3, "混合态点任意星统一设为该星");
    assert_eq!(rating_click_value(3, true, 5), 5);
}

#[::core::prelude::v1::test]
fn rating_flow_ignores_superseded_and_cross_library_responses() {
    let mut flow = RatingFlowState::default();
    flow.reset_for_library(1);
    let r1 = flow.begin(
        &["a".into(), "b".into()],
        5,
        HashMap::from([("a".into(), 0), ("b".into(), 2)]),
    );
    let r2 = flow.begin(&["a".into()], 2, HashMap::from([("a".into(), 5)]));
    assert!(flow.is_pending(&"a".to_string()));
    assert!(flow.is_pending(&"b".to_string()));
    let (req1, latest1) = flow.take_response(1, r1).unwrap();
    assert_eq!(req1.target, 5);
    assert_eq!(
        latest1,
        vec!["b".to_string()],
        "a 已被更新请求覆盖，旧响应只能处理 b"
    );
    assert!(flow.is_pending(&"a".to_string()));
    assert!(!flow.is_pending(&"b".to_string()));
    let (req2, latest2) = flow.take_response(1, r2).unwrap();
    assert_eq!(req2.target, 2);
    assert_eq!(latest2, vec!["a".to_string()]);
    assert!(!flow.is_pending(&"a".to_string()));
    assert!(flow.take_response(1, 99).is_none());

    // 切库后旧库响应即使 request_id 数值碰巧相同也必须丢弃，且不能清掉新库请求。
    flow.reset_for_library(2);
    let r3 = flow.begin(&["cap".into()], 3, HashMap::new());
    assert!(flow.take_response(1, r3).is_none(), "旧库响应不得串进新库");
    assert!(flow.is_pending(&"cap".to_string()));
    let (_, latest3) = flow.take_response(2, r3).unwrap();
    assert_eq!(latest3, vec!["cap".to_string()]);
}

#[::core::prelude::v1::test]
fn rating_reconcile_uses_readback_and_stays_on_confirmed_when_readback_fails() {
    let request = RatingRequest {
        library_generation: 1,
        ids: vec!["a".into(), "b".into()],
        target: 4,
        before: HashMap::from([("a".into(), 0), ("b".into(), 2)]),
    };
    let latest = vec!["a".to_string(), "b".to_string()];
    let confirmed = HashMap::from([("a".into(), 0), ("b".into(), 2)]);
    let partial = Ok(vec![
        success("a", 4),
        failed_readback("b", 3, "磁盘只读，写入失败"),
    ]);
    let reconciled = reconcile_rating_results(&request, &latest, &partial, &confirmed);
    assert_eq!(reconciled.saved, 1);
    assert_eq!(reconciled.failed, 1);
    assert_eq!(
        reconciled.updates,
        vec![("a".to_string(), 4), ("b".to_string(), 3)],
        "失败项必须采用回读真实值 3，而不是乐观值 4 或旧值 2"
    );
    assert_eq!(
        reconciled.confirmed_updates,
        vec![("a".to_string(), 4), ("b".to_string(), 3)]
    );
    assert!(reconciled.first_error.is_some());

    // 写入失败且回读不到条目：不能回到请求前旧的乐观/中间值，只能回到最后已确认值。
    let unreadable = Ok(vec![
        failed_unknown("a", "磁盘错误"),
        failed_readback("b", 2, "写入失败"),
    ]);
    let reconciled = reconcile_rating_results(&request, &latest, &unreadable, &confirmed);
    assert_eq!(reconciled.saved, 0);
    assert_eq!(reconciled.failed, 2);
    assert_eq!(reconciled.updates, vec![("a".to_string(), 0), ("b".to_string(), 2)]);
    assert_eq!(
        reconciled.uncertain_updates,
        vec![("a".to_string(), true), ("b".to_string(), false)]
    );

    // 整批失败：全部保持最后已确认值并标记不确定。
    let whole = reconcile_rating_results(&request, &latest, &Err("保存失败".into()), &confirmed);
    assert_eq!(whole.saved, 0);
    assert_eq!(whole.failed, 2);
    assert_eq!(whole.updates, vec![("a".to_string(), 0), ("b".to_string(), 2)]);
    assert_eq!(
        whole.uncertain_updates,
        vec![("a".to_string(), true), ("b".to_string(), true)]
    );
    let missing = reconcile_rating_results(
        &request,
        &latest,
        &Ok(vec![success("a", 4)]),
        &confirmed,
    );
    assert_eq!(missing.saved, 1);
    assert_eq!(missing.failed, 1);
    assert_eq!(missing.updates, vec![("a".to_string(), 4), ("b".to_string(), 2)]);
    assert!(missing.first_error.is_some());

    // 已被新请求覆盖的条目不在 updates 中，但成功写入的真实值仍更新确认知识。
    let stale = reconcile_rating_results(
        &request,
        &["b".to_string()],
        &Ok(vec![success("a", 5), success("b", 4)]),
        &confirmed,
    );
    assert_eq!(stale.saved, 1);
    assert_eq!(stale.failed, 0);
    assert_eq!(stale.updates, vec![("b".to_string(), 4)]);
    assert_eq!(
        stale.confirmed_updates,
        vec![("a".to_string(), 5), ("b".to_string(), 4)],
        "早成功的旧请求也必须更新该项最后确认评分"
    );
}

#[::core::prelude::v1::test]
fn consecutive_double_failure_and_early_success_late_failure_keep_confirmed_truth() {
    let mut flow = RatingFlowState::default();
    flow.reset_for_library(1);
    let r1 = flow.begin(&["a".into()], 4, HashMap::from([("a".into(), 0)]));
    let r2 = flow.begin(&["a".into()], 5, HashMap::from([("a".into(), 4)]));
    assert_eq!(flow.confirmed_rating(&"a".to_string()), Some(0), "首次点击前的值为确认种子");

    // 连续双失败：两次写入与回读均失败，中间乐观值 4/5 都不能成为兜底。
    let (req1, latest1) = flow.take_response(1, r1).unwrap();
    assert!(latest1.is_empty());
    let first = reconcile_rating_results(
        &req1,
        &latest1,
        &Ok(vec![failed_unknown("a", "写入失败")]),
        flow.confirmed_map(),
    );
    assert_eq!(first.updates, Vec::new());
    assert_eq!(first.uncertain_updates, vec![("a".to_string(), true)]);
    for (id, rating) in &first.confirmed_updates {
        flow.set_confirmed(id, *rating);
    }
    for (id, uncertain) in &first.uncertain_updates {
        flow.set_uncertain(id, *uncertain);
    }
    let (req2, latest2) = flow.take_response(1, r2).unwrap();
    let second = reconcile_rating_results(
        &req2,
        &latest2,
        &Ok(vec![failed_unknown("a", "写入失败")]),
        flow.confirmed_map(),
    );
    assert_eq!(
        second.updates,
        vec![("a".to_string(), 0)],
        "不能回到未落盘的乐观中间值 4 或目标值 5"
    );
    assert_eq!(second.uncertain_updates, vec![("a".to_string(), true)]);
    for (id, uncertain) in &second.uncertain_updates {
        flow.set_uncertain(id, *uncertain);
    }
    assert_eq!(flow.confirmed_rating(&"a".to_string()), Some(0));
    assert!(flow.is_uncertain(&"a".to_string()));

    // 早成功晚失败：旧请求成功先更新确认值，新请求随后失败并回读失败时回到确认值。
    let mut flow = RatingFlowState::default();
    flow.reset_for_library(1);
    let r1 = flow.begin(&["a".into()], 3, HashMap::from([("a".into(), 0)]));
    let r2 = flow.begin(&["a".into()], 5, HashMap::from([("a".into(), 3)]));
    let (req1, latest1) = flow.take_response(1, r1).unwrap();
    let first = reconcile_rating_results(
        &req1,
        &latest1,
        &Ok(vec![success("a", 3)]),
        flow.confirmed_map(),
    );
    assert!(first.updates.is_empty(), "被覆盖的旧响应不回写乐观界面");
    for (id, rating) in &first.confirmed_updates {
        flow.set_confirmed(id, *rating);
    }
    assert_eq!(flow.confirmed_rating(&"a".to_string()), Some(3));
    let (req2, latest2) = flow.take_response(1, r2).unwrap();
    let second = reconcile_rating_results(
        &req2,
        &latest2,
        &Ok(vec![failed_unknown("a", "写入失败")]),
        flow.confirmed_map(),
    );
    assert_eq!(
        second.updates,
        vec![("a".to_string(), 3)],
        "晚失败回读失败时采用早先已确认的 3"
    );
    assert_eq!(second.uncertain_updates, vec![("a".to_string(), true)]);
}

#[::core::prelude::v1::test]
fn partial_success_and_refresh_clear_uncertain_per_item() {
    let mut flow = RatingFlowState::default();
    flow.reset_for_library(1);
    let request_id = flow.begin(
        &["a".into(), "b".into(), "c".into()],
        4,
        HashMap::from([("a".into(), 0), ("b".into(), 1), ("c".into(), 2)]),
    );
    let (request, latest) = flow.take_response(1, request_id).unwrap();
    let reconciled = reconcile_rating_results(
        &request,
        &latest,
        &Ok(vec![
            success("a", 4),
            failed_readback("b", 3, "写入失败"),
            failed_unknown("c", "写入与回读均失败"),
        ]),
        flow.confirmed_map(),
    );
    assert_eq!((reconciled.saved, reconciled.failed), (1, 2));
    assert_eq!(
        reconciled.updates,
        vec![
            ("a".to_string(), 4),
            ("b".to_string(), 3),
            ("c".to_string(), 2)
        ]
    );
    for (id, rating) in &reconciled.confirmed_updates {
        flow.set_confirmed(id, *rating);
    }
    for (id, uncertain) in &reconciled.uncertain_updates {
        flow.set_uncertain(id, *uncertain);
    }
    assert_eq!(flow.confirmed_rating(&"a".to_string()), Some(4));
    assert_eq!(flow.confirmed_rating(&"b".to_string()), Some(3));
    assert_eq!(flow.confirmed_rating(&"c".to_string()), Some(2));
    assert!(!flow.is_uncertain(&"a".to_string()));
    assert!(!flow.is_uncertain(&"b".to_string()));
    assert!(flow.is_uncertain(&"c".to_string()));

    // 刷新只读读取真实条目：清除不确定并更新确认值；旧库/过期刷新回包丢弃。
    let refresh = flow.begin_refresh(&["a".into(), "c".into()]);
    assert!(flow.is_refreshing(&"a".to_string()));
    assert!(flow.take_refresh(2, refresh).is_none(), "换库后旧刷新回包不得采用");
    let ids = flow.take_refresh(1, refresh).unwrap();
    assert_eq!(ids, vec!["a".to_string(), "c".to_string()]);
    assert_eq!(flow.apply_refresh_value(&"a".to_string(), Some(4)), Some(4));
    assert_eq!(
        flow.apply_refresh_value(&"c".to_string(), Some(1)),
        Some(1),
        "刷新以磁盘真实值覆盖已确认评分"
    );
    assert!(!flow.is_uncertain(&"c".to_string()));
    assert_eq!(flow.confirmed_rating(&"c".to_string()), Some(1));
    assert!(!flow.is_refreshing(&"a".to_string()));

    // 刷新读取失败保持不确定；刷新期间若有新保存请求在飞，不让旧读取覆盖。
    let refresh_fail = flow.begin_refresh(&["c".into()]);
    assert_eq!(flow.apply_refresh_value(&"c".to_string(), None), None);
    assert!(flow.is_uncertain(&"c".to_string()));
    assert_eq!(flow.take_refresh(1, refresh_fail).unwrap(), vec!["c".to_string()]);
    let refresh_pending = flow.begin_refresh(&["c".into()]);
    let _save = flow.begin(&["c".into()], 5, HashMap::from([("c".into(), 1)]));
    assert_eq!(flow.apply_refresh_value(&"c".to_string(), Some(9)), None);
    assert_eq!(flow.confirmed_rating(&"c".to_string()), Some(1));
    assert_eq!(flow.take_refresh(1, refresh_pending).unwrap(), vec!["c".to_string()]);
}

#[::core::prelude::v1::test]
fn rating_flow_resets_confirmed_and_uncertain_on_library_switch() {
    let mut flow = RatingFlowState::default();
    flow.reset_for_library(1);
    flow.set_confirmed(&"a".to_string(), 4);
    flow.set_uncertain(&"b".to_string(), true);
    let refresh = flow.begin_refresh(&["b".into()]);
    flow.reset_for_library(2);
    assert_eq!(flow.confirmed_rating(&"a".to_string()), None);
    assert!(!flow.is_uncertain(&"b".to_string()));
    assert!(!flow.is_refreshing(&"b".to_string()));
    assert!(flow.take_refresh(1, refresh).is_none());
    let request = flow.begin(&["a".into()], 5, HashMap::from([("a".into(), 2)]));
    assert_eq!(flow.confirmed_rating(&"a".to_string()), Some(2), "新库首次请求重新种子");
    assert!(flow.take_response(1, request).is_none(), "旧库保存回包不得影响新库");
    let (_, latest) = flow.take_response(2, request).unwrap();
    assert_eq!(latest, vec!["a".to_string()]);
}

fn png_data_uri(seed: u8) -> String {
    use image::codecs::png::PngEncoder;
    use image::{ExtendedColorType, ImageEncoder};
    let pixels = [seed, 120, 200, 255].repeat(64);
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(&pixels, 8, 8, ExtendedColorType::Rgba8)
        .unwrap();
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        let b2 = *chunk.get(2).unwrap_or(&0);
        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(b2 & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    format!("data:image/png;base64,{out}")
}

fn capture_rating_item(backend: &fullfold_core::Fullfold, title: &str) -> String {
    use fullfold_core::{
        Backend, CaptureImage, CaptureKind, CapturePayload, CaptureSource,
    };
    let payload = CapturePayload {
        kind: CaptureKind::Images,
        source: CaptureSource {
            url: format!("https://example.com/rating-gen/{title}"),
            title: title.into(),
            site: "example.com".into(),
            ..Default::default()
        },
        images: vec![CaptureImage {
            url: format!("https://example.com/rating-gen/{title}.png"),
            alt: "示例".into(),
            data_base64: Some(png_data_uri(7)),
            role: "cover".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    report.items[0].clone()
}

fn copy_tree(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let dest = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &dest);
        } else {
            std::fs::copy(entry.path(), dest).unwrap();
        }
    }
}

#[::core::prelude::v1::test]
fn worker_rate_and_refresh_reject_stale_library_generation_without_writing_other_library() {
    use crate::bg::{Bg, Job, Msg};
    use fullfold_core::{Backend, Fullfold, Patch};
    let tmp = tempfile::tempdir().unwrap();
    let root_a = tmp.path().join("lib_a");
    let seed = Fullfold::open(&root_a).unwrap();
    let id = capture_rating_item(&seed, "评分代次隔离");
    drop(seed);
    let root_b = tmp.path().join("lib_b");
    copy_tree(&root_a, &root_b);
    std::fs::remove_dir_all(root_b.join(".fullfold")).unwrap();
    let seed_b = Fullfold::open(&root_b).unwrap();
    assert_eq!(
        seed_b
            .patch(
                &id,
                &Patch {
                    rating: Some(5),
                    ..Default::default()
                },
            )
            .unwrap()
            .rating,
        5
    );
    drop(seed_b);

    let bg = Bg::start();
    let wait = |check: &mut dyn FnMut(&Msg) -> bool| -> Msg {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            while let Ok(msg) = bg.rx.try_recv() {
                if check(&msg) {
                    return msg;
                }
            }
            assert!(std::time::Instant::now() < deadline, "等待后台回包超时");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    let open = |path: std::path::PathBuf| {
        bg.send(Job::Open { path });
        match wait(&mut |msg| matches!(msg, Msg::Opened(_))) {
            Msg::Opened(Ok(_)) => {}
            Msg::Opened(Err(error)) => panic!("打开临时库失败：{error}"),
            _ => unreachable!(),
        }
    };
    // 首次打开后后台代次为 1，与界面 attach_library 推进到 1 对齐。
    open(root_a);
    bg.send(Job::RateSelection {
        library_gen: 1,
        request_id: 1,
        ids: vec![id.clone()],
        rating: 3,
    });
    match wait(&mut |msg| matches!(msg, Msg::RatingSaved { request_id: 1, .. })) {
        Msg::RatingSaved { result, .. } => {
            let outcomes = result.unwrap();
            assert_eq!(outcomes[0].item.as_ref().unwrap().rating, 3);
        }
        _ => unreachable!(),
    }
    // 第二次打开后后台代次为 2，与界面第二次 attach_library 对齐。
    open(root_b);
    bg.send(Job::RateSelection {
        library_gen: 1,
        request_id: 2,
        ids: vec![id.clone()],
        rating: 2,
    });
    match wait(&mut |msg| matches!(msg, Msg::RatingSaved { request_id: 2, .. })) {
        Msg::RatingSaved { result, .. } => assert!(result.is_err(), "旧库评分写入必须先被拒绝"),
        _ => unreachable!(),
    }
    bg.send(Job::RefreshRatings {
        library_gen: 1,
        request_id: 3,
        ids: vec![id.clone()],
    });
    match wait(&mut |msg| matches!(msg, Msg::RatingsRefreshed { request_id: 3, .. })) {
        Msg::RatingsRefreshed { result, .. } => assert!(result.is_err(), "旧库评分刷新必须先被拒绝"),
        _ => unreachable!(),
    }
    // 当前库读取必须仍是 B 原来的 5：旧库请求没有写入同 ID 条目。
    bg.send(Job::RefreshRatings {
        library_gen: 2,
        request_id: 4,
        ids: vec![id.clone()],
    });
    match wait(&mut |msg| matches!(msg, Msg::RatingsRefreshed { request_id: 4, .. })) {
        Msg::RatingsRefreshed { result, .. } => {
            let entries = result.unwrap();
            let (got_id, item) = entries.iter().find(|(got, _)| got == &id).unwrap();
            assert_eq!(got_id, &id);
            assert_eq!(item.as_ref().unwrap().rating, 5, "B 库评分不得被旧库请求改写");
        }
        _ => unreachable!(),
    }
    bg.send(Job::RateSelection {
        library_gen: 2,
        request_id: 5,
        ids: vec![id.clone()],
        rating: 2,
    });
    match wait(&mut |msg| matches!(msg, Msg::RatingSaved { request_id: 5, .. })) {
        Msg::RatingSaved { result, .. } => {
            assert_eq!(result.unwrap()[0].item.as_ref().unwrap().rating, 2);
        }
        _ => unreachable!(),
    }
    drop(bg);
}
