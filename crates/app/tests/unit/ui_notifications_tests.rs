use super::*;

fn at(base: Instant, ms: u64) -> Instant {
    base + Duration::from_millis(ms)
}

#[::core::prelude::v1::test]
fn status_route_uses_three_second_toast() {
    let t0 = Instant::now();
    let mut nc = NoticeCenter::new();
    nc.apply(NoticeRequest::Status("Link copied".into()), t0);
    assert_eq!(nc.toast.as_ref().unwrap().kind, ToastKind::Status);
    assert!(nc.tick(at(t0, 2999)));
    assert!(!nc.toast.as_ref().unwrap().is_expired(at(t0, 2999)));
    assert!(nc.toast.as_ref().unwrap().is_expired(at(t0, 3000)));
    assert!(!nc.tick(at(t0, 3000)));
    assert!(nc.toast.is_none());
}

#[::core::prelude::v1::test]
fn undo_route_uses_five_second_toast_and_resolves_in_place() {
    let t0 = Instant::now();
    let mut nc = NoticeCenter::new();
    nc.apply(NoticeRequest::Undo("已将 2 项移入回收站".into()), t0);
    assert_eq!(nc.toast.as_ref().unwrap().kind, ToastKind::Undo);
    assert!(!nc.toast.as_ref().unwrap().is_expired(at(t0, 4999)));

    assert!(nc.resolve_undo("已恢复", at(t0, 1200)));
    let toast = nc.toast.as_ref().unwrap();
    assert_eq!(toast.kind, ToastKind::Resolved);
    assert_eq!(toast.text, "已恢复");
    assert!(!toast.is_expired(at(t0, 2699)));
    assert!(toast.is_expired(at(t0, 2700)));

    // 已恢复后再次点击不会重复改写。
    assert!(!nc.resolve_undo("已恢复", at(t0, 1400)));
}

#[::core::prelude::v1::test]
fn important_route_creates_persistent_card_not_toast() {
    let t0 = Instant::now();
    let mut nc = NoticeCenter::new();
    nc.apply(
        NoticeRequest::Important {
            key: "hotkey".into(),
            title: "全局捕获快捷键被占用".into(),
            body: "Ctrl+Alt+V 已被其他应用占用".into(),
            tone: Tone::Danger,
            action: None,
        },
        t0,
    );
    assert!(nc.toast.is_none());
    assert_eq!(nc.cards.len(), 1);
    assert_eq!(nc.cards[0].key, "hotkey");
    // 通知永不自动消失。
    assert!(!nc.tick(at(t0, 60_000)));
    assert_eq!(nc.cards.len(), 1);
}

#[::core::prelude::v1::test]
fn cards_dedupe_by_key_and_move_to_front() {
    let t0 = Instant::now();
    let mut nc = NoticeCenter::new();
    nc.push_card("a", "A", "one", Tone::Neutral, None, t0);
    nc.push_card("b", "B", "two", Tone::Neutral, None, at(t0, 10));
    nc.push_card("a", "A2", "updated", Tone::Danger, None, at(t0, 20));
    assert_eq!(nc.cards.len(), 2);
    assert_eq!(nc.cards[0].key, "a");
    assert_eq!(nc.cards[0].body, "updated");
    assert_eq!(nc.cards[0].tone, Tone::Danger);
}

#[::core::prelude::v1::test]
fn cards_cap_at_three_and_keep_newest() {
    let t0 = Instant::now();
    let mut nc = NoticeCenter::new();
    for (i, key) in ["a", "b", "c", "d", "e"].iter().enumerate() {
        nc.push_card(
            *key,
            format!("T{i}"),
            "body",
            Tone::Neutral,
            None,
            at(t0, i as u64),
        );
    }
    assert_eq!(nc.cards.len(), NOTICE_MAX);
    assert_eq!(
        nc.cards.iter().map(|c| c.key.as_str()).collect::<Vec<_>>(),
        vec!["e", "d", "c"]
    );
}

#[::core::prelude::v1::test]
fn hover_pauses_toast_countdown() {
    let t0 = Instant::now();
    let mut nc = NoticeCenter::new();
    nc.push_status("done".into(), t0);
    nc.toast_hover(true, at(t0, 2000));
    let toast = nc.toast.as_ref().unwrap();
    assert!(toast.expires_at.is_none());
    // 悬停 10 秒也不消失；入场结束后不再需要满帧。
    assert!(!nc.tick(at(t0, 12_000)));
    assert!(nc.toast.is_some());
    nc.toast_hover(false, at(t0, 12_000));
    let toast = nc.toast.as_ref().unwrap();
    assert!(!toast.is_expired(at(t0, 12_999)));
    assert!(toast.is_expired(at(t0, 13_000)));
}

#[::core::prelude::v1::test]
fn tick_drives_card_entrance_then_stops() {
    let t0 = Instant::now();
    let mut nc = NoticeCenter::new();
    nc.push_card("hotkey", "Hotkey", "body", Tone::Danger, None, t0);
    assert!(nc.tick(at(t0, 60)), "入场阶段需要帧");
    assert!(nc.tick(at(t0, 219)), "220ms 内仍需驱动淡入");
    assert!(!nc.tick(at(t0, 221)), "淡入结束后应停帧");
    assert!(!nc.tick(at(t0, 5_000)), "静止通知卡不空转");
    assert_eq!(nc.cards.len(), 1);
}

#[::core::prelude::v1::test]
fn hover_paused_toast_stops_frames_after_entrance() {
    let t0 = Instant::now();
    let mut nc = NoticeCenter::new();
    nc.push_status("done".into(), t0);
    nc.toast_hover(true, at(t0, 200));
    assert!(!nc.tick(at(t0, 200)), "入场已完成且悬停暂停时不再满帧");

    let mut fresh = NoticeCenter::new();
    fresh.push_status("done".into(), t0);
    fresh.toast_hover(true, t0);
    assert!(fresh.tick(at(t0, 100)), "入场未完成时仍需帧");
}

#[::core::prelude::v1::test]
fn undo_active_tracks_undo_toast_lifetime() {
    let t0 = Instant::now();
    let mut nc = NoticeCenter::new();
    nc.push_undo("trash".into(), t0);
    assert!(nc.undo_active());
    // 悬停暂停超过 8 秒：Toast 与撤销数据都仍然有效。
    nc.toast_hover(true, at(t0, 1_000));
    assert!(nc.undo_active());
    assert!(!nc.tick(at(t0, 9_000)));
    assert!(nc.undo_active());
    // 被新的状态 Toast 覆盖后，撤销自然失效。
    nc.push_status("copied".into(), at(t0, 10_000));
    assert!(!nc.undo_active());
}

#[::core::prelude::v1::test]
fn progress_card_updates_in_place() {
    let t0 = Instant::now();
    let mut nc = NoticeCenter::new();
    nc.update_card("import", "已完成 3 / 20", at(t0, 0));
    nc.update_card("import", "已完成 9 / 20", at(t0, 50));
    assert_eq!(nc.cards.len(), 1);
    assert_eq!(nc.cards[0].body, "已完成 9 / 20");
    nc.remove_card("import");
    assert!(nc.cards.is_empty());
}

#[::core::prelude::v1::test]
fn notice_probe_follows_newest_card_of_any_key() {
    let t0 = Instant::now();

    // 没有卡片：探针必须为空（关闭后回读 null 的数据依据）。
    let empty = NoticeCenter::new();
    assert_eq!(notice_probe_owner(&empty.cards), None);

    // 回归：旧实现只认 extension-update；快捷键冲突等任意 key 也必须可被探针取到。
    let mut nc = NoticeCenter::new();
    let hotkey = nc.push_card("hotkey", "快捷键冲突", "body", Tone::Danger, None, t0);
    assert_eq!(
        notice_probe_owner(&nc.cards),
        Some((hotkey, false)),
        "非 extension-update 卡同样要承载关闭探针"
    );

    // 带动作按钮的卡要同时报告 has_action（动作探针的挂载依据）。
    let mut action = NoticeCenter::new();
    let id = action.push_card(
        "extension-update",
        "插件更新",
        "body",
        Tone::Neutral,
        Some(NoticeAction::OpenExtension),
        t0,
    );
    assert_eq!(notice_probe_owner(&action.cards), Some((id, true)));

    // 多张卡：探针跟随最新一张；关闭后改挂下一张，全部关闭后回到空。
    let mut stack = NoticeCenter::new();
    let older = stack.push_card("a", "A", "one", Tone::Neutral, None, t0);
    let newer = stack.push_card("b", "B", "two", Tone::Neutral, None, at(t0, 1));
    assert_eq!(notice_probe_owner(&stack.cards), Some((newer, false)));
    stack.remove_card_id(newer);
    assert_eq!(notice_probe_owner(&stack.cards), Some((older, false)));
    stack.remove_card_id(older);
    assert_eq!(notice_probe_owner(&stack.cards), None, "关闭后探针必须为空");
}

#[::core::prelude::v1::test]
fn pair_prompt_copy_uses_browser_and_edition_names() {
    let (title, body) = pair_prompt_copy("chrome", "Fullfold", Some("0.2.7"));
    assert_eq!(title, "Chrome 浏览器插件请求连接 Fullfold");
    assert!(body.contains("v0.2.7"));
    assert!(body.contains("允许后自动记住本浏览器"));

    let (title, body) = pair_prompt_copy("edge", "Fullfold Dev", None);
    assert_eq!(title, "Edge 浏览器插件请求连接 Fullfold Dev");
    assert!(!body.contains("v0."));
}

#[::core::prelude::v1::test]
fn pair_prompt_from_bridge_info_keeps_request_id() {
    let info = fullfold_bridge::PairRequestInfo {
        request_id: "req-12345678".into(),
        browser: "chrome".into(),
        extension_version: Some("0.2.7".into()),
        expires_in: Duration::from_secs(60),
    };
    let prompt = pair_prompt_from_info(&info, "Fullfold Dev");
    assert_eq!(prompt.request_id, "req-12345678");
    assert_eq!(prompt.title, "Chrome 浏览器插件请求连接 Fullfold Dev");
}
