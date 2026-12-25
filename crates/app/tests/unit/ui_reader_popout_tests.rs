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
fn popout_menu_entries_conditions() {
    use PopoutMenuEntry::*;
    assert_eq!(popout_menu_entries(false, false), vec![LocateInMain]);
    assert_eq!(
        popout_menu_entries(true, true),
        vec![LocateInMain, ViewSnapshot, OpenOriginal]
    );
    assert_eq!(
        popout_menu_entries(true, false),
        vec![LocateInMain, OpenOriginal]
    );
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
