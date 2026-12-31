//! 独立阅读窗必红考卷：拖出/归类互斥、同篇去重唤前与多篇并开、
//! 跨窗并发批注零覆盖、外部删除安全态（纯逻辑 + 同步模型，不依赖真窗）。

use super::*;
use crate::api::{Highlight, HighlightOp, ItemKind};
use crate::ui::compare_window::{CompareOpenDecision, CompareOpenTracker};

fn hl(id: &str, start: usize, note: &str) -> Highlight {
    Highlight {
        id: id.to_string(),
        start,
        end: start + 4,
        quote: "选中原文".to_string(),
        color: "yellow".to_string(),
        style: Default::default(),
        note: note.to_string(),
        created_at: 0,
        prefix: String::new(),
        suffix: String::new(),
    }
}

fn doc(id: &str) -> ReaderSessionDoc {
    ReaderSessionDoc {
        id: id.to_string(),
        title: format!("文章 {id}"),
        highlights: Vec::new(),
        safe: PopoutSafeState::Alive,
    }
}

// ① 窗内归类 vs 窗外开窗严格互斥。
#[test]
fn drag_out_mutual_exclusion() {
    // 单篇剪藏拖进侧栏文件夹/标签（未越界）→ 只归类，不开窗。
    assert_eq!(
        drag_out_target(Some(ItemKind::Article), 1, false, false),
        None
    );
    // 单篇剪藏越出主窗口边界松手 → 只开独立阅读窗。
    assert_eq!(
        drag_out_target(Some(ItemKind::Article), 1, true, false),
        Some(DragOutTarget::ReaderPopout)
    );
    // 越界但命中内部投递目标 → 不开窗，绝不重复触发两次动作。
    assert_eq!(
        drag_out_target(Some(ItemKind::Article), 1, true, true),
        None
    );
    // 多选 2 篇剪藏拖出窗外 → 不开窗。
    assert_eq!(
        drag_out_target(Some(ItemKind::Article), 2, true, false),
        None
    );
    // 单张图片仍走既有对照窗，窗内不触发。
    assert_eq!(
        drag_out_target(Some(ItemKind::Image), 1, true, false),
        Some(DragOutTarget::CompareImage)
    );
    assert_eq!(drag_out_target(Some(ItemKind::Image), 1, false, false), None);
    // 视频剪藏同属剪藏空间，拖出也进独立阅读窗。
    assert_eq!(
        drag_out_target(Some(ItemKind::Video), 1, true, false),
        Some(DragOutTarget::ReaderPopout)
    );
    assert!(drag_release_opens_reader_popout(true, false, true));
    assert!(!drag_release_opens_reader_popout(false, false, true));
    assert!(!drag_release_opens_reader_popout(true, true, true));
    assert!(!drag_release_opens_reader_popout(true, false, false));
}

// ② 同 clip 连续打开两次仅 1 个登记并唤前；两不同 clip 并存 2 窗；关闭后可重开。
#[test]
fn tracker_dedupes_same_clip_and_keeps_two_clips() {
    let mut tracker = CompareOpenTracker::default();
    let a = reader_popout_key("clip-a");
    let b = reader_popout_key("clip-b");

    assert_eq!(tracker.begin(&a), CompareOpenDecision::OpenNew);
    // 异步创建尚未完成时重复触发：忽略，不叠加第二个窗口。
    assert_eq!(tracker.begin(&a), CompareOpenDecision::AlreadyOpening);
    assert!(tracker.finish(&a, tracker.generation()));
    // 完成后再次触发同一篇：唤前已有窗口。
    assert_eq!(tracker.decision(&a), CompareOpenDecision::FocusExisting);
    assert_eq!(tracker.begin(&a), CompareOpenDecision::FocusExisting);
    assert_eq!(tracker.keys(), std::slice::from_ref(&a));

    assert_eq!(tracker.begin(&b), CompareOpenDecision::OpenNew);
    assert!(tracker.finish(&b, tracker.generation()));
    assert_eq!(tracker.keys().len(), 2, "两篇不同剪藏可并开两窗");
    assert_ne!(a, b);

    // 用户关闭 A：清理登记后允许再次打开；B 不受影响。
    tracker.release(&a);
    assert_eq!(tracker.decision(&a), CompareOpenDecision::OpenNew);
    assert_eq!(tracker.keys(), std::slice::from_ref(&b));
}

// ③ 主窗 + 独立窗并发加批注 A / B → 落库与双窗内存均含 A+B；删除一侧另一侧实时移除。
#[test]
fn concurrent_annotations_merge_and_sync() {
    let mut hub = ReaderSyncHub::default();
    let main = hub.open(Some(0), doc("clip-x"));
    let popout = hub.open(None, doc("clip-x"));
    assert_ne!(main, popout);

    // 主窗新增 A：本地乐观更新，落库后广播权威快照。
    let a = hl("hl_a", 0, "批注 A");
    hub.local_apply_ops(main, &[HighlightOp::Add(a.clone())]);
    let mut delta = doc("clip-x");
    delta.highlights = vec![a.clone()];
    let affected = hub.broadcast(main, &ReaderSyncEvent::ItemUpdated(delta.delta()));
    assert_eq!(affected, vec![(popout, SyncEffect::Updated)]);
    assert_eq!(hub.highlights(popout).unwrap(), &[a.clone()]);

    // 独立窗新增 B（此时本地已同步含 A，落库后广播 A+B）。
    let b = hl("hl_b", 10, "批注 B");
    hub.local_apply_ops(popout, &[HighlightOp::Add(b.clone())]);
    let mut delta = doc("clip-x");
    delta.highlights = vec![a.clone(), b.clone()];
    let affected = hub.broadcast(popout, &ReaderSyncEvent::ItemUpdated(delta.delta()));
    assert_eq!(affected, vec![(main, SyncEffect::Updated)]);
    for window in [main, popout] {
        let ids: Vec<&str> = hub
            .highlights(window)
            .unwrap()
            .iter()
            .map(|h| h.id.as_str())
            .collect();
        assert_eq!(ids, vec!["hl_a", "hl_b"], "双窗内存都必须含 A+B");
    }

    // 独立窗删除 A：另一侧（主窗）实时同步移除 B？——应只剩 B。
    hub.local_apply_ops(popout, &[HighlightOp::Delete("hl_a".into())]);
    let mut delta = doc("clip-x");
    delta.highlights = vec![b.clone()];
    let affected = hub.broadcast(popout, &ReaderSyncEvent::ItemUpdated(delta.delta()));
    assert_eq!(affected, vec![(main, SyncEffect::Updated)]);
    assert_eq!(hub.highlights(main).unwrap(), std::slice::from_ref(&b));
    assert_eq!(hub.highlights(popout).unwrap(), &[b]);
}

// ④ 独立窗打开 X 时主窗回收站 / 彻底删除 → 独立窗进入安全态、不写脏库、不 panic。
#[test]
fn external_delete_enters_safe_state_without_panic() {
    let mut hub = ReaderSyncHub::default();
    let main = hub.open(Some(0), doc("clip-x"));
    let popout = hub.open(None, doc("clip-x"));
    let other = hub.open(None, doc("clip-y"));
    assert_eq!(hub.windows_reading("clip-x"), vec![main, popout]);

    // 主窗移入回收站：独立窗进入柔和安全态，另一篇独立窗不受影响。
    let affected = hub.broadcast(main, &ReaderSyncEvent::Trashed("clip-x".into()));
    assert_eq!(affected, vec![(popout, SyncEffect::SafeChanged)]);
    assert_eq!(hub.safe_state(popout), Some(PopoutSafeState::Trashed));
    assert_eq!(hub.safe_state(other), Some(PopoutSafeState::Alive));
    assert_eq!(hub.safe_state(main), Some(PopoutSafeState::Alive));

    // 安全态期间迟到的批注广播不得复活高亮 / 不得报错。
    let mut delta = doc("clip-x");
    delta.highlights = vec![hl("hl_late", 0, "迟到")];
    let late = hub.broadcast(main, &ReaderSyncEvent::ItemUpdated(delta.delta()));
    assert!(late.iter().all(|(w, _)| *w != popout), "安全态忽略条目更新");
    assert!(hub.highlights(popout).unwrap().is_empty());

    // 回收站恢复：独立窗退出安全态并要求重载正文。
    let restored = hub.broadcast(main, &ReaderSyncEvent::Restored("clip-x".into()));
    assert_eq!(restored, vec![(popout, SyncEffect::Reload)]);
    assert_eq!(hub.safe_state(popout), Some(PopoutSafeState::Alive));

    // 彻底删除：进入 Purged 安全态，仅可关闭窗口，不 panic。
    let purged = hub.broadcast(main, &ReaderSyncEvent::Purged("clip-x".into()));
    assert_eq!(purged, vec![(popout, SyncEffect::SafeChanged)]);
    assert_eq!(hub.safe_state(popout), Some(PopoutSafeState::Purged));
    // 重复彻底删除是幂等无操作。
    assert!(hub
        .broadcast(main, &ReaderSyncEvent::Purged("clip-x".into()))
        .is_empty());

    // 关闭独立窗后登记清理，再次广播不再命中。
    hub.close(popout);
    assert!(hub.session(popout).is_none());
    assert!(hub
        .broadcast(main, &ReaderSyncEvent::Trashed("clip-x".into()))
        .is_empty());
    assert_eq!(hub.windows_reading("clip-x"), vec![main]);
}

#[test]
fn popout_size_default_remembered_min_and_clamped_to_narrow_screen() {
    assert_eq!(
        reader_popout_size(None, Some((1920.0, 1080.0))),
        (760.0, 820.0)
    );
    // 窄屏退让：不超出可用区（留 12px 边距）。
    assert_eq!(
        reader_popout_size(None, Some((600.0, 700.0))),
        (576.0, 676.0)
    );
    // 记忆最近尺寸。
    assert_eq!(
        reader_popout_size(Some((900, 700)), Some((1920.0, 1080.0))),
        (900.0, 700.0)
    );
    // 过小记忆值钳到硬下限。
    assert_eq!(
        reader_popout_size(Some((100, 100)), Some((1920.0, 1080.0))),
        (READER_POPOUT_MIN_W, READER_POPOUT_MIN_H)
    );
    assert!(reader_popout_size(None, None).0 >= READER_POPOUT_NARROW_W.min(760.0) - 0.001);
}

#[test]
fn popout_single_row_toolbar_compacts_and_respects_mac_traffic_lights() {
    use crate::ui::reader_pane::header_layout::{plan_reader_header, ReaderHeaderInput};
    let base = vec![
        "rp:find",
        "rp:typo",
        "rp:translate",
        "rp:annotations",
        "rp:archive",
        "rp:more",
        "rp:inspector",
    ];
    // 宽窗：共享阅读工具 + 置顶 + 归档 + 更多 + 信息栏；Mac 不渲染冗余关闭 X。
    let wide = popout_toolbar_tools(base.clone(), false, true);
    assert_eq!(
        wide,
        vec![
            "rp:find",
            "rp:typo",
            "rp:translate",
            "rp:annotations",
            "popout:pin",
            "rp:archive",
            "rp:more",
            "rp:inspector",
        ]
    );
    assert!(!wide.contains(&"popout:close"));
    // 窄窗：次要阅读工具收进更多，置顶 / 归档 / 更多 / 信息栏仍直接可见。
    let compact = popout_toolbar_tools(base.clone(), true, true);
    assert_eq!(
        compact,
        vec!["popout:pin", "rp:archive", "rp:more", "rp:inspector"]
    );
    // 非 macOS 无红绿灯，保留关闭 X；Mac 只能走系统关闭。
    let other_platform = popout_toolbar_tools(base, true, false);
    assert_eq!(other_platform.last(), Some(&"popout:close"));
    assert!(popout_toolbar_compact(420.0));
    assert!(!popout_toolbar_compact(760.0));

    for (pane_w, tools) in [(760.0_f32, &wide[..]), (420.0, &compact[..])] {
        let plan = plan_reader_header(&ReaderHeaderInput {
            pane_w,
            focus_mac: true,
            controls_avoid: 0.0,
            tools,
            annotations_label: "标注 (12)",
            translate_label: None,
            clean_label: "纯净阅读",
            snapshot_label: "网页快照",
            show_view_toggle: true,
            has_update_badge: false,
        });
        assert!(
            plan.total_w <= pane_w + 0.01,
            "独立窗顶栏在 {pane_w}px 溢出：total={} plan={plan:?}",
            plan.total_w
        );
        assert!(plan.pad_l >= crate::MAC_TRAFFIC_LIGHT_SAFE_W - 0.01);
        let rects = plan.right_cluster_rects(pane_w, tools, 0.0);
        let mut prev_right = 0.0_f32;
        for rect in &rects {
            assert!(
                rect.x >= crate::MAC_TRAFFIC_LIGHT_SAFE_W - 0.01,
                "按钮压进 Mac 红绿灯安全区：{rect:?}"
            );
            assert!(rect.x + rect.w <= pane_w + 0.01, "按钮越出窗口：{rect:?}");
            assert!(
                rect.x >= prev_right - 0.01,
                "独立窗单排按钮互相重叠：{rect:?} prev_right={prev_right}"
            );
            prev_right = rect.x + rect.w;
        }
        assert!(!tools.contains(&"rp:focus"), "主窗专注展开/收起不得进入独立窗");
    }
}

#[test]
fn popout_single_row_menu_and_focus_wiring() {
    let pane = app_source("ui/reader/pane.rs");
    for marker in [
        "reader_toolbar_tools",
        "reader_focus_button",
        "if is_popout && !mac",
        "popout_pin_button",
        "popout_close_button",
        "reader_hover_tip",
        "window_control_area(WindowControlArea::Drag)",
    ] {
        assert!(pane.contains(marker), "共享阅读顶栏缺少独立窗单排接线：{marker}");
    }
    let popout = app_source("ui/reader_popout/window.rs");
    for marker in [
        "popout_toolbar_tools",
        "toggle_popout_pin(window, cx)",
        "popout_pin_button",
        "popout_close_button",
        "popout:pin",
    ] {
        assert!(popout.contains(marker), "独立窗单排顶栏缺少：{marker}");
    }
    // 共享更多弹层状态与独立窗会话同源：Esc 关闭只退这一层，并由 close_popup 还焦。
    let nav = app_source("app/reader_navigation.rs");
    assert!(nav.contains("pop.menu_open = true"));
    assert!(nav.contains("pop.menu_open = false"));
    let more = app_source("ui/content/reader_more.rs");
    for marker in [
        "if !popout",
        "if popout_compact",
        "if hidden_tools.contains(&\"rp:typo\")",
        "if hidden_tools.contains(&\"rp:translate\")",
        "if hidden_tools.contains(&\"rp:annotations\")",
        "c.typography_open = opening;",
        "pop:popout:locate",
        "pop:popout:snapshot",
        "pop:popout:origin",
        "this.grid_focus.focus(window, cx)",
    ] {
        assert!(more.contains(marker), "独立窗共享更多菜单缺少：{marker}");
    }
    let window = app_source("ui/reader_popout/window.rs");
    assert!(window.contains("close_popout_menu(cx)"));
    assert!(window.contains("render_reader_pane(window, cx)"));
    // 实际显隐由最终工具列表驱动：收起的工具不能仍被真实绘制。
    let visible = crate::ui::reader_pane::visible_reader_tools(false, true, true);
    let video_tools = popout_toolbar_tools(visible, true, true);
    assert_eq!(
        video_tools,
        vec!["popout:pin", "rp:archive", "rp:more", "rp:inspector"]
    );
    for article_only in ["rp:find", "rp:typo", "rp:translate", "rp:annotations"] {
        assert!(!video_tools.contains(&article_only), "视频独立窗不应出现文章工具：{article_only}");
    }
    for marker in [
        "if tools.contains(&\"rp:find\")",
        "if tools.contains(&\"rp:typo\")",
        "if tools.contains(&\"rp:translate\")",
        "if tools.contains(&\"rp:annotations\")",
    ] {
        assert!(pane.contains(marker), "顶栏实际绘制必须消费最终工具列表：{marker}");
    }
}

#[test]
fn sync_event_ignores_other_clips() {
    let mut target = doc("clip-x");
    let mut delta = doc("clip-y");
    delta.highlights = vec![hl("hl_y", 0, "别的文章")];
    assert_eq!(
        apply_sync_event(&mut target, &ReaderSyncEvent::ItemUpdated(delta.delta())),
        SyncEffect::None
    );
    assert_eq!(
        apply_sync_event(&mut target, &ReaderSyncEvent::Trashed("clip-y".into())),
        SyncEffect::None
    );
    assert_eq!(target.safe, PopoutSafeState::Alive);
}

// ---------- 返修补强：接线与生命周期集成级验证 ----------

fn app_source(path: &str) -> String {
    std::fs::read_to_string(format!("{}/src/{path}", env!("CARGO_MANIFEST_DIR")))
        .unwrap_or_else(|err| panic!("读取 {path} 失败：{err}"))
}

// 真实拖拽序列：越界松手没有最后一帧 drag_move（outside 标志可能过期），仍按松手帧开窗。
#[test]
fn rapid_drag_release_opens_without_final_outside_move_frame() {
    use DragOutTarget::*;
    // 单篇剪藏：任意 drag_move 帧资格都为真（与 outside 无关）。
    let article = drag_eligibility(Some(ItemKind::Article), 1);
    assert_eq!(
        article,
        DragEligibility { eligible: true, clip_popout: true, compare_image: false }
    );
    // 松手帧在窗外：即使此前没有 outside 的 drag_move 帧，也必须开独立阅读窗。
    assert_eq!(drag_release_action(article, true, false), Some(ReaderPopout));
    // 窗内松手：只归类，不开窗。
    assert_eq!(drag_release_action(article, false, false), None);
    // 命中内部投递：不重复动作。
    assert_eq!(drag_release_action(article, true, true), None);

    // 单张图片：资格同样只看 kind+count；松手帧在窗外照常打开对照窗（不回归）。
    let image = drag_eligibility(Some(ItemKind::Image), 1);
    assert_eq!(
        image,
        DragEligibility { eligible: true, clip_popout: false, compare_image: true }
    );
    assert_eq!(drag_release_action(image, true, false), Some(CompareImage));
    assert_eq!(drag_release_action(image, false, false), None);

    // 多选 2 篇剪藏：资格即不成立，窗外松手也不会开窗。
    let multi = drag_eligibility(Some(ItemKind::Article), 2);
    assert!(!multi.eligible);
    assert_eq!(drag_release_action(multi, true, false), None);
}

// 外部删除兜底：正文加载中（item=None）也必须进入安全态，不丢事件。
#[test]
fn sync_transition_handles_trash_and_purge_while_item_loading() {
    let loading = doc("clip-x");
    // 加载中收到移入回收站：立即 Alived→Trashed，SafeChanged。
    let (apply, updated) = apply_reader_sync_for_state(
        "clip-x",
        None,
        PopoutSafeState::Alive,
        &ReaderSyncEvent::Trashed("clip-x".into()),
    );
    assert_eq!(apply.effect, SyncEffect::SafeChanged);
    assert_eq!(apply.safe, PopoutSafeState::Trashed);
    assert!(updated.is_none());

    // 加载中收到彻底删除：立即进入 Purged 安全态。
    let (apply, _) = apply_reader_sync_for_state(
        "clip-x",
        None,
        PopoutSafeState::Alive,
        &ReaderSyncEvent::Purged("clip-x".into()),
    );
    assert_eq!(apply.effect, SyncEffect::SafeChanged);
    assert_eq!(apply.safe, PopoutSafeState::Purged);

    // 加载中恢复：退出安全态并要求重载正文。
    let (apply, _) = apply_reader_sync_for_state(
        "clip-x",
        None,
        PopoutSafeState::Trashed,
        &ReaderSyncEvent::Restored("clip-x".into()),
    );
    assert_eq!(apply.effect, SyncEffect::Reload);
    assert_eq!(apply.safe, PopoutSafeState::Alive);

    // 加载中收到条目更新：不丢弃，标记 pending 由载入后补放。
    let mut delta = doc("clip-x");
    delta.highlights = vec![hl("hl_loading", 0, "加载中到达")];
    let (apply, updated) = apply_reader_sync_for_state(
        "clip-x",
        None,
        PopoutSafeState::Alive,
        &ReaderSyncEvent::ItemUpdated(delta.delta()),
    );
    assert!(apply.pending);
    assert!(updated.is_none());

    // 已载入正文时批注更新照常合入。
    let (apply, updated) = apply_reader_sync_for_state(
        "clip-x",
        Some(&loading),
        PopoutSafeState::Alive,
        &ReaderSyncEvent::ItemUpdated(delta.delta()),
    );
    assert_eq!(apply.effect, SyncEffect::Updated);
    assert_eq!(updated.unwrap().highlights.len(), 1);

    // 别的剪藏的删除/更新不影响本窗。
    let (apply, _) = apply_reader_sync_for_state(
        "clip-x",
        None,
        PopoutSafeState::Alive,
        &ReaderSyncEvent::Trashed("clip-y".into()),
    );
    assert_eq!(apply.effect, SyncEffect::None);
    assert_eq!(apply.safe, PopoutSafeState::Alive);
}

// 翻译缓存更新跨窗分发：同伴阅读同一篇收到 TranslationReload，别的剪藏不受影响。
#[test]
fn translation_event_fans_out_to_peers_reading_same_clip() {
    let mut hub = ReaderSyncHub::default();
    let main = hub.open(Some(0), doc("clip-x"));
    let popout = hub.open(None, doc("clip-x"));
    let other = hub.open(None, doc("clip-y"));

    let affected = hub.broadcast(main, &ReaderSyncEvent::TranslationUpdated("clip-x".into()));
    assert_eq!(affected, vec![(popout, SyncEffect::TranslationReload)]);
    assert!(affected.iter().all(|(w, _)| *w != other));

    // 独立窗发起翻译更新 → 主窗收到重载指令。
    let affected = hub.broadcast(popout, &ReaderSyncEvent::TranslationUpdated("clip-x".into()));
    assert_eq!(affected, vec![(main, SyncEffect::TranslationReload)]);

    // 正文加载中翻译更新也要生效（不需要 item）。
    let (apply, _) = apply_reader_sync_for_state(
        "clip-x",
        None,
        PopoutSafeState::Alive,
        &ReaderSyncEvent::TranslationUpdated("clip-x".into()),
    );
    assert_eq!(apply.effect, SyncEffect::TranslationReload);

    // 接线合同：翻译消息回包必须走跨窗广播，且回环受 sync_echo 抑制。
    let src = app_source("app/translation_messages.rs");
    assert!(src.contains("broadcast_reader_translation_sync"));
    assert!(src.contains("sync_echo"));
    let open = app_source("ui/reader_popout/open.rs");
    assert!(open.contains("TranslationReload"));
    assert!(open.contains("translation.sync_echo = true"));
}

// 独立窗 patch 回包 → 主窗 Quiet 待推 / 统计钩子接线。
#[test]
fn popout_patch_delivery_runs_main_quiet_stats_hooks() {
    let window = app_source("ui/reader_popout/window.rs");
    assert!(window.contains("sync_popout_patch_to_main(&item, &prev_highlights, delta, cx)"));
    assert!(window.contains("maybe_queue_quiet_notes") == false);
    let ops = app_source("app/reader_popout_ops.rs");
    assert!(ops.contains("fn sync_popout_patch_to_main"));
    assert!(ops.contains("main.apply_external_reader_patch_hooks(item, prev_highlights, cx)"));
    assert!(ops.contains("fn apply_external_reader_patch_hooks"));
    for hook in ["maybe_queue_quiet_notes", "refresh_stats", "refresh_clip_images_if_active"] {
        assert!(ops.contains(hook), "独立窗写入交付主窗缺少钩子：{hook}");
    }
    assert!(ops.contains("main.broadcast_reader_event(event.clone(), skip.as_deref(), cx)"));
    // 主窗自己的 patch 路径同样保留三段钩子。
    let patched = app_source("app/messages_patched.rs");
    for hook in ["maybe_queue_quiet_notes", "refresh_stats"] {
        assert!(patched.contains(hook), "主窗补丁回包缺少钩子：{hook}");
    }
}

// 生命周期接线：独立窗接通 bg 唤醒、关窗与退出回调；不依赖主窗初始化块。
#[test]
fn popout_window_lifecycle_and_bg_wake_wired() {
    let ops = app_source("app/reader_popout_ops.rs");
    assert!(ops.contains("spawn_bg_wake_listener(cx, self.bg.wake_rx.clone())"));
    assert!(ops.contains("window.on_window_should_close(cx"));
    assert!(ops.contains("cx.on_app_quit("));
    assert!(ops.contains("fn spawn_bg_wake_listener"));
    assert!(ops.contains("finish_popout_window_close"));
    let startup = app_source("app/startup.rs");
    assert!(startup.contains("spawn_bg_wake_listener(cx, app.bg.wake_rx.clone())"));
    assert!(startup.contains("setup_reader_popout(window, cx, clip_id, subs)"));
    // 主窗与独立窗共用同一根键盘/IME 绑定，防止漂移。
    let root_keys = app_source("app/root_keys.rs");
    for marker in [
        "capture_action::<Escape>",
        "capture_action::<Enter>",
        "capture_key_down",
        "this.handle_key(ev, window, cx)",
        "consume_ime_keydown",
    ] {
        assert!(root_keys.contains(marker), "根键盘绑定缺少：{marker}");
    }
    let render = app_source("app/window_render.rs");
    assert!(render.contains("bind_root_keys(outer, &focus, cx)"));
    assert!(window_renders_popout_with_shared_keys(&app_source("ui/reader_popout/window.rs")));
}

fn window_renders_popout_with_shared_keys(window: &str) -> bool {
    window.contains("bind_root_keys(base, &focus, cx)")
        && window.contains("render_root_popup(window, cx)")
        && window.contains("render_quiet_export_dialog(window, cx)")
        && window.contains("render_dialog(window, cx)")
        && window.contains("flush_pending_reader_sync(window, cx)")
        && window.contains("render_reader_pane(window, cx)")
        && !window.contains("render_popout_top_bar")
        && !window.contains("render_popout_menu")
        && !window.contains("popout:more")
        && !window.contains("popout_icon_btn")
}

// 同步入口不依赖正文已载入；安全态/翻译/待开放置齐全。
#[test]
fn apply_reader_sync_event_does_not_gate_on_item() {
    let open = app_source("ui/reader_popout/open.rs");
    assert!(open.contains("apply_reader_sync_for_state(&clip_id, current.as_ref(), safe, &event)"));
    assert!(!open.contains("let Some(item) = clip.item.as_ref() else"));
    assert!(open.contains("apply.pending"));
    assert!(open.contains("pop.pending_event = Some(event)"));
    // 独立窗内再触发打开：交给主窗去重唤前，绝不用空 tracker 重复开。
    assert!(open.contains("if self.reader_popout.is_some()"));
    assert!(open.contains("main.open_reader_popout(&id, anchor, cx)"));
}

// 回收站安全态往返：真实条目视图（from_item 的 safe 恒为 Alive）不得覆盖独立窗显式
// Trashed 态；Trashed 下拦条目更新；Restored 必须给出 Reload 回到正文。
#[test]
fn trashed_explicit_safe_state_is_not_overwritten_by_current_item_view() {
    let current = doc("clip-x"); // 等价 ReaderSessionDoc::from_item：safe = Alive
    let (apply, _) = apply_reader_sync_for_state(
        "clip-x",
        Some(&current),
        PopoutSafeState::Alive,
        &ReaderSyncEvent::Trashed("clip-x".into()),
    );
    assert_eq!(apply.effect, SyncEffect::SafeChanged);
    assert_eq!(apply.safe, PopoutSafeState::Trashed);

    // 已处于 Trashed 且 current 仍为 from_item(Alive)：迟到 ItemUpdated 必须被拦。
    let mut delta = doc("clip-x");
    delta.highlights = vec![hl("hl_late", 0, "迟到")];
    let (apply, updated) = apply_reader_sync_for_state(
        "clip-x",
        Some(&current),
        PopoutSafeState::Trashed,
        &ReaderSyncEvent::ItemUpdated(delta.delta()),
    );
    assert_eq!(apply.effect, SyncEffect::None);
    assert_eq!(apply.safe, PopoutSafeState::Trashed);
    assert!(updated.unwrap().highlights.is_empty(), "安全态不得合入迟到高亮");

    // 从 Trashed 恢复：current 仍是 Alive 条目视图，但必须识别显式 Trashed 并 Reload。
    let (apply, _) = apply_reader_sync_for_state(
        "clip-x",
        Some(&current),
        PopoutSafeState::Trashed,
        &ReaderSyncEvent::Restored("clip-x".into()),
    );
    assert_eq!(apply.effect, SyncEffect::Reload);
    assert_eq!(apply.safe, PopoutSafeState::Alive);

    // 恢复后常规条目更新重新生效。
    let (apply, updated) = apply_reader_sync_for_state(
        "clip-x",
        Some(&current),
        PopoutSafeState::Alive,
        &ReaderSyncEvent::ItemUpdated(delta.delta()),
    );
    assert_eq!(apply.effect, SyncEffect::Updated);
    assert_eq!(updated.unwrap().highlights.len(), 1);
}

// 顶栏关闭按钮/安全态关闭窗口必须立刻通知主窗释放登记；系统关窗复用同一释放入口。
#[test]
fn close_reader_popout_releases_main_registration() {
    let open = app_source("ui/reader_popout/open.rs");
    assert!(open.contains("pub(crate) fn release_reader_popout_entry_in_main"));
    assert!(open.contains("main.release_reader_popout_key(&key, window, cx)"));
    let start = open
        .find("pub(crate) fn close_reader_popout(")
        .expect("close_reader_popout");
    let end = open[start..]
        .find("pub(crate) fn close_all_reader_popouts(")
        .map(|offset| start + offset)
        .unwrap_or(open.len());
    let close = &open[start..end];
    let release_at = close
        .find("release_reader_popout_entry_in_main(&pop.key, cx)")
        .expect("内窗关闭必须释放主窗登记");
    let remove_at = close.find("window.remove_window()").expect("remove_window");
    assert!(release_at < remove_at, "先释放主窗登记再移除窗口");
    assert!(close.contains("self.reader_popout.take()"), "取走会话避免系统关窗重复释放");
    let ops = app_source("app/reader_popout_ops.rs");
    assert!(ops.contains("self.release_reader_popout_entry_in_main(&key, cx)"));
    assert!(!ops.contains("main.release_reader_popout_key(&key, window, cx)"));

    // 主窗释放幂等：重复释放不 panic 且可重新打开同一篇。
    let mut tracker = CompareOpenTracker::default();
    let key = reader_popout_key("clip-x");
    assert_eq!(tracker.begin(&key), CompareOpenDecision::OpenNew);
    assert!(tracker.finish(&key, tracker.generation()));
    tracker.release(&key);
    tracker.release(&key);
    assert_eq!(tracker.decision(&key), CompareOpenDecision::OpenNew);
}

// 设置并发保存接线：popout 走三方合并，尺寸单独读最新磁盘设置。
#[test]
fn popout_settings_saves_merge_with_disk_instead_of_overwrite() {
    let window_state = app_source("app/window_state.rs");
    assert!(window_state.contains("if self.reader_popout.is_some()"));
    assert!(window_state.contains("self.sync_popout_settings()"));
    let ops = app_source("app/reader_popout_ops.rs");
    assert!(ops.contains("merge_three_way_settings"));
    assert!(ops.contains("let disk = crate::settings::load();"));
    assert!(ops.contains("fn sync_popout_settings"));
    assert!(ops.contains("fn persist_reader_popout_size"));
}

// 主题跨窗同步：任一窗口切主题都要落到主窗与全部已开独立窗，关闭独立窗只还焦应用内主窗根层。
#[test]
fn theme_switch_fans_out_to_open_popouts_and_close_returns_main_root_focus() {
    let theme = app_source("app/theme_sync.rs");
    for marker in [
        "apply_theme_pref_local",
        "apply_theme_pref_from_peer",
        "broadcast_theme_pref_to_popouts",
        "main.broadcast_theme_pref_to_popouts(pref, Some(&pop_key), cx)",
        "popout.apply_theme_pref_from_peer(pref, cx)",
        "self.settings.theme = pref.as_str().to_string()",
    ] {
        assert!(theme.contains(marker), "主题跨窗同步缺少：{marker}");
    }
    let nav = app_source("app/reader_navigation.rs");
    assert!(nav.contains("self.apply_theme_pref_local(pref, cx)"));
    assert!(nav.contains("self.broadcast_theme_pref(pref, cx)"));
    let open = app_source("ui/reader_popout/open.rs");
    assert!(open.contains("Self::restore_main_focus_after_popout_close(cx)"));
    let ops = app_source("app/reader_popout_ops.rs");
    assert!(ops.contains("restore_main_focus_after_popout_close"));
    assert!(ops.contains("main.grid_focus.focus(window, cx)"));
    let close_fn = ops
        .split("fn restore_main_focus_after_popout_close")
        .nth(1)
        .and_then(|rest| rest.split("\n    }").next())
        .unwrap_or("");
    assert!(
        !close_fn.contains("activate_window"),
        "关闭还焦只还应用内根焦点，不请求宿主强制前台激活"
    );
}

#[test]
fn recaptured_event_targets_same_clip_and_requests_reload() {
    let current = doc("clip-x");
    let (apply, updated) = apply_reader_sync_for_state(
        "clip-x",
        Some(&current),
        PopoutSafeState::Alive,
        &ReaderSyncEvent::Recaptured("clip-x".into()),
    );
    assert_eq!(apply.effect, SyncEffect::Recaptured);
    assert_eq!(apply.safe, PopoutSafeState::Alive);
    assert!(updated.is_some());

    // 别的剪藏不受重抓广播影响。
    let other = doc("clip-y");
    let (apply, _) = apply_reader_sync_for_state(
        "clip-y",
        Some(&other),
        PopoutSafeState::Alive,
        &ReaderSyncEvent::Recaptured("clip-x".into()),
    );
    assert_eq!(apply.effect, SyncEffect::None);

    // 主窗 + 独立窗并读同篇：广播只命中同篇窗口，且不改变安全态。
    let mut hub = ReaderSyncHub::default();
    let main = hub.open(Some(0), doc("clip-x"));
    let popout = hub.open(None, doc("clip-x"));
    let unrelated = hub.open(None, doc("clip-y"));
    let affected = hub.broadcast(main, &ReaderSyncEvent::Recaptured("clip-x".into()));
    assert_eq!(affected, vec![(popout, SyncEffect::Recaptured)]);
    assert!(affected.iter().all(|(window, _)| *window != unrelated));
    assert_eq!(hub.safe_state(popout), Some(PopoutSafeState::Alive));
}

#[test]
fn recapture_wiring_invalidates_avatar_cache_for_current_and_popout_windows() {
    let ws = app_source("app/window_state.rs");
    assert!(ws.contains("pub(crate) fn release_reader_avatar_cache"));
    assert!(ws.contains("cache.release(&Resource::Path(path.into()), window, cx)"));
    assert!(ws.contains("pub(crate) fn refresh_recaptured_reader"));
    assert!(ws.contains("self.release_reader_avatar_cache(window, cx)"));
    assert!(ws.contains("self.bg.send(Job::ArticleFull(item_id.to_string()))"));
    assert!(ws.contains("collect_reader_image_release_paths_with_avatars"));
    assert!(ws.contains("queue_reader_image_releases_without_avatars"));

    let dialog = app_source("ui/overlay/recapture_dialog.rs");
    assert!(dialog.contains("self.refresh_recaptured_reader(&item_id, window, cx)"));
    assert!(dialog.contains("ReaderSyncEvent::Recaptured(item_id)"));

    let open = app_source("ui/reader_popout/open.rs");
    assert!(open.contains("SyncEffect::Recaptured =>"));
    assert!(open.contains("self.refresh_recaptured_reader(&clip_id, window, cx)"));

    let loading = app_source("ui/reader/loading.rs");
    assert!(loading.contains("same_item_refresh"));
    assert!(loading.contains("queue_reader_image_releases_without_avatars()"));

    let activity = app_source("app/messages_activity.rs");
    assert!(activity.contains("refresh && duplicates > 0"));
    assert!(activity.contains("refresh_recaptured_reader(id, window, cx)"));
}
