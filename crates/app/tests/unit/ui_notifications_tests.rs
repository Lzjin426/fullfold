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
fn hover_pause_during_undo_pending_does_not_restart_expired_countdown() {
    let t0 = Instant::now();
    let mut nc = NoticeCenter::new();
    let toast_id = nc.push_undo("已删除".into(), t0);
    // 撤销请求在途：begin_undo_pending 已撤销过期计时。
    assert!(nc.begin_undo_pending(toast_id, at(t0, 1_000)));
    assert!(nc.toast.as_ref().unwrap().expires_at.is_none());
    // 等待期间指针移入再移出，绝不能把过期倒计时重新启动。
    nc.toast_hover(true, at(t0, 2_000));
    nc.toast_hover(false, at(t0, 3_000));
    let toast = nc.toast.as_ref().unwrap();
    assert!(
        toast.expires_at.is_none(),
        "undo_pending 期间移出悬停不得重启过期倒计时"
    );
    assert!(
        !toast.is_expired(at(t0, 60_000)),
        "等待撤销真实结果期间 Toast 不得超时消失"
    );
    assert!(nc.undo_is_pending(toast_id));
    // 失败恢复可重试后，悬停移出仍按新的有效期正常恢复倒计时。
    assert!(nc.fail_undo(
        toast_id,
        String::from("恢复失败，可点击重试"),
        at(t0, 4_000)
    ));
    nc.toast_hover(true, at(t0, 5_000));
    nc.toast_hover(false, at(t0, 6_000));
    let toast = nc.toast.as_ref().unwrap();
    assert!(toast.expires_at.is_some());
    assert!(!toast.is_expired(at(t0, 6_000)));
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
fn pair_prompt_copy_uses_real_library_name() {
    let (title, body) = pair_prompt_copy("我的收藏");
    assert_eq!(title, "允许浏览器插件连接？");
    assert_eq!(body, "Fullfold 捕获将网页和图片保存到「我的收藏」。");

    let (title, body) = pair_prompt_copy("灵感剪藏库");
    assert_eq!(title, "允许浏览器插件连接？");
    assert_eq!(body, "Fullfold 捕获将网页和图片保存到「灵感剪藏库」。");
    assert!(!body.contains("Fullfold Dev"));
}

#[::core::prelude::v1::test]
fn pair_prompt_from_bridge_info_keeps_request_id() {
    let info = fullfold_bridge::PairRequestInfo {
        request_id: "req-12345678".into(),
        browser: "chrome".into(),
        extension_version: Some("0.2.7".into()),
        expires_in: Duration::from_secs(60),
    };
    let prompt = pair_prompt_from_info(&info, "灵感剪藏库");
    assert_eq!(prompt.request_id, "req-12345678");
    assert_eq!(prompt.title, "允许浏览器插件连接？");
    assert_eq!(
        prompt.body,
        "Fullfold 捕获将网页和图片保存到「灵感剪藏库」。"
    );
    assert!(!prompt.accept_focused, "默认焦点停在拒绝，避免误批准");
}

#[::core::prelude::v1::test]
fn pair_prompt_timer_uses_bridge_remaining_time_and_ignores_old_timer() {
    let stale = fullfold_bridge::PairRequestInfo {
        request_id: "req-delayed-01".into(),
        browser: "chrome".into(),
        extension_version: Some("0.2.9".into()),
        expires_in: Duration::from_secs(60),
    };
    let pending = fullfold_bridge::PairRequestInfo {
        expires_in: Duration::from_secs(5),
        ..stale.clone()
    };
    let mut timer = PairPromptTimer::default();
    let deadline = timer.schedule(&pending);
    assert_eq!(
        deadline.wait,
        Duration::from_secs(5),
        "迟到确认条必须按桥 pending 当前剩余时间计时"
    );
    let prompt = pair_prompt_from_info(&pending, "Fullfold");
    assert!(timer.is_current(&deadline, Some(&prompt)));

    // 新请求即使复用同一 request_id，旧计时器也不能误清新请求。
    let newer = fullfold_bridge::PairRequestInfo {
        expires_in: Duration::from_secs(30),
        ..pending.clone()
    };
    let new_deadline = timer.schedule(&newer);
    let new_prompt = pair_prompt_from_info(&newer, "Fullfold");
    assert!(
        !timer.is_current(&deadline, Some(&new_prompt)),
        "旧计时器不得清掉新请求确认条"
    );
    assert!(timer.is_current(&new_deadline, Some(&new_prompt)));
    assert!(
        !timer.is_current(&new_deadline, None),
        "确认条已收起时到点回调无事可做"
    );
}

#[::core::prelude::v1::test]
fn approve_failure_keeps_only_retryable_same_pending_with_remaining_time() {
    let pending = fullfold_bridge::PairRequestInfo {
        request_id: "req-retry-01".into(),
        browser: "safari".into(),
        extension_version: Some("0.2.6".into()),
        expires_in: Duration::from_secs(7),
    };
    let mut timer = PairPromptTimer::default();
    let old_deadline = timer.schedule(&pending);
    let old_prompt = pair_prompt_from_info(&pending, "Fullfold");
    assert!(timer.is_current(&old_deadline, Some(&old_prompt)));

    // 批准写失败后桥恢复 pending：重查同请求并按当前剩余时间重建可重试确认条。
    let refreshed = fullfold_bridge::PairRequestInfo {
        expires_in: Duration::from_secs(3),
        ..pending.clone()
    };
    let retry = pair_request_retry_pending("req-retry-01", Some(&refreshed))
        .expect("同一 pending 请求应可重试");
    assert_eq!(retry.expires_in, Duration::from_secs(3));
    let new_deadline = timer.schedule(retry);
    let new_prompt = pair_prompt_from_info(retry, "Fullfold");
    assert_eq!(
        new_deadline.wait,
        Duration::from_secs(3),
        "剩余时间必须按当前 pending 刷新"
    );
    assert!(timer.is_current(&new_deadline, Some(&new_prompt)));
    assert!(
        !timer.is_current(&old_deadline, Some(&new_prompt)),
        "旧计时器不得误清重试确认条"
    );

    // 失效或被替代时不得复活旧确认条。
    assert!(pair_request_retry_pending("req-retry-01", None).is_none());
    let replacement = fullfold_bridge::PairRequestInfo {
        request_id: "req-new-02".into(),
        ..pending.clone()
    };
    assert!(
        pair_request_retry_pending("req-retry-01", Some(&replacement)).is_none(),
        "已被替代的请求不得复活旧确认条"
    );
}

#[::core::prelude::v1::test]
fn pair_reject_and_approve_feedback_follow_real_results() {
    let rejected = pair_reject_notice(&Ok(()));
    assert!(rejected.contains("已拒绝"));
    let expired = pair_reject_notice(&Err("配对请求已超时".to_string()));
    assert!(expired.contains("超时") && expired.contains("失败"));
    assert!(!expired.contains("已拒绝"), "过期/被清后不得提示已拒绝");
    let cleared = pair_reject_notice(&Err("找不到这条配对请求".to_string()));
    assert!(!cleared.contains("已拒绝"));
    let (approved, notice) = pair_approve_result(&Ok(()));
    assert!(approved && notice.contains("已允许"));
    let (approved, notice) = pair_approve_result(&Err("配对请求已超时".to_string()));
    assert!(!approved && notice.contains("失败") && !notice.contains("已允许"));
}

#[::core::prelude::v1::test]
fn late_pair_request_messages_cannot_show_invalidated_prompt() {
    let request = fullfold_bridge::PairRequestInfo {
        request_id: "req-late-0001".into(),
        browser: "safari".into(),
        extension_version: Some("0.2.6".into()),
        expires_in: Duration::from_secs(60),
    };
    assert!(pair_request_still_pending(Some(&request), &request));
    assert!(
        !pair_request_still_pending(None, &request),
        "清除全部/过期后迟到的消息不得再弹确认条"
    );
    let other = fullfold_bridge::PairRequestInfo {
        request_id: "req-newer-0002".into(),
        ..request.clone()
    };
    assert!(
        !pair_request_still_pending(Some(&other), &request),
        "已被替换的旧请求迟到消息不得覆盖当前确认条"
    );
}

#[::core::prelude::v1::test]
fn notice_stack_moves_below_settings_close_button() {
    use crate::ui::settings_modal::{SETTINGS_HEADER_H, settings_height};
    for (height, expected) in [(860., 560.), (540., 468.)] {
        assert_eq!(settings_height(height), expected);
        let header_bottom = (height - expected) * 0.5 + SETTINGS_HEADER_H;
        assert!(notice_stack_top(height, true) >= header_bottom + 12.);
        assert!(toast_stack_top(height, true) > notice_stack_top(height, true));
        assert_eq!(notice_stack_top(height, false), NOTICE_TOP);
        assert_eq!(
            toast_stack_top(height, false),
            height - TOAST_BOTTOM_GUTTER - TOAST_BOTTOM_RESERVED - TOAST_H
        );
    }
}

#[::core::prelude::v1::test]
fn waiting_status_keeps_pending_undo_toast_and_retry_action_intact() {
    let t0 = Instant::now();
    let mut nc = NoticeCenter::new();
    let toast_id = nc.push_undo("已删除".into(), t0);
    assert!(nc.begin_undo_pending(toast_id, t0));
    assert!(
        !nc.show_status_unless_undo_pending("正在撤回，请稍候".into(), at(t0, 120)),
        "在途撤销不得被等待提示覆盖而丢失原撤销入口"
    );
    let pending = nc.toast.as_ref().expect("撤销 Toast 保留");
    assert_eq!(pending.id, toast_id);
    assert_eq!(pending.kind, ToastKind::Undo);
    assert!(pending.undo_pending);
    assert_eq!(pending.text, "已删除");
    // 失败后恢复可重试状态，用户再次点击同一 Toast 仍能重试。
    assert!(nc.fail_undo(toast_id, "恢复失败，可点击重试", at(t0, 200)));
    let retry = nc.toast.as_ref().expect("失败保留重试 Toast");
    assert_eq!(retry.id, toast_id);
    assert_eq!(retry.kind, ToastKind::Undo);
    assert!(!retry.undo_pending);
    assert_eq!(nc.current_undo_toast_id(at(t0, 240)), Some(toast_id));
    // 没有在途撤销时普通状态提示照常替换。
    let mut plain = NoticeCenter::new();
    plain.apply(NoticeRequest::Undo("可撤销".into()), t0);
    assert!(plain.show_status_unless_undo_pending("正在撤回，请稍候".into(), at(t0, 120)));
    assert_eq!(plain.toast.as_ref().unwrap().kind, ToastKind::Status);
}

#[::core::prelude::v1::test]
fn pair_prompt_timer_invalidate_discards_old_bridge_generation() {
    let pending = fullfold_bridge::PairRequestInfo {
        request_id: "req-reuse-01".into(),
        browser: "safari".into(),
        extension_version: Some("0.2.10".into()),
        expires_in: Duration::from_secs(30),
    };
    let mut timer = PairPromptTimer::default();
    let old_deadline = timer.schedule(&pending);
    let prompt = pair_prompt_from_info(&pending, "Fullfold");
    assert!(timer.is_current(&old_deadline, Some(&prompt)));
    // 桥重启/换库作废旧代次：即使同一 request_id 被新桥复用，旧计时器也不得误清新确认条。
    timer.invalidate();
    assert!(!timer.is_current(&old_deadline, Some(&prompt)));
    let new_deadline = timer.schedule(&pending);
    assert!(timer.is_current(&new_deadline, Some(&prompt)));
    assert!(!timer.is_current(&old_deadline, Some(&prompt)));
}
