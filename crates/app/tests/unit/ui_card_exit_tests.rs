// 父模块 `use gpui_kit::*` 会引入 gpui 的 `test` 宏，测试模块改用显式导入。
    use super::{
        spring_settle, CardExitTracker, ExitMode, ExitVisual, EXIT_HARD_TIMEOUT_MS, EXIT_MAX_CONCURRENT,
        EXIT_SHRINK_MS,
    };
    use std::time::Duration;
use web_time::Instant;

    fn at(base: Instant, ms: u64) -> Instant {
        base + Duration::from_millis(ms)
    }

    fn ids(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("item-{i}")).collect()
    }

    #[test]
    fn begin_tracks_and_dedupes() {
        let t0 = Instant::now();
        let mut tr = CardExitTracker::new();
        assert_eq!(tr.begin(vec!["a".into(), "b".into()], t0), 2);
        assert_eq!(tr.begin(vec!["a".into()], t0), 0);
        assert_eq!(tr.active_count(), 2);
        assert!(tr.is_active("a"));
        assert!(!tr.is_active("c"));
    }

    #[test]
    fn concurrency_caps_standard_exits_at_three() {
        let t0 = Instant::now();
        let mut tr = CardExitTracker::new();
        tr.begin(ids(5), t0);
        assert_eq!(tr.active_count(), 5);
        let standard = tr
            .entries
            .iter()
            .filter(|e| e.mode == ExitMode::Standard)
            .count();
        let fast = tr
            .entries
            .iter()
            .filter(|e| e.mode == ExitMode::Fast)
            .count();
        assert_eq!(standard, EXIT_MAX_CONCURRENT);
        assert_eq!(fast, 2);
    }

    #[test]
    fn standard_visual_shrinks_moves_and_fades() {
        let t0 = Instant::now();
        let mut tr = CardExitTracker::new();
        tr.begin(vec!["a".into()], t0);
        let start = tr.visual("a", t0).unwrap();
        assert_eq!(start, ExitVisual::NONE);
        let mid = tr.visual("a", at(t0, 110)).unwrap();
        assert!(mid.opacity < 1.0 && mid.opacity > 0.0);
        assert!(mid.scale < 1.0);
        assert!(mid.shift_y < 0.0);
        let end = tr.visual("a", at(t0, EXIT_SHRINK_MS as u64)).unwrap();
        assert!(end.opacity <= 0.001);
        assert!((end.scale - 0.86).abs() < 0.01);
    }

    #[test]
    fn fast_visual_fades_but_does_not_scale() {
        let t0 = Instant::now();
        let mut tr = CardExitTracker::new();
        tr.begin(ids(4), t0);
        // 第 4 个超出并发上限，走快速淡出。
        let v = tr.visual("item-3", at(t0, 60)).unwrap();
        assert!((v.scale - 1.0).abs() < f32::EPSILON);
        assert!(v.opacity < 0.6);
    }

    #[test]
    fn fast_faded_card_stays_hidden_until_list_refresh() {
        let t0 = Instant::now();
        let mut tr = CardExitTracker::new();
        tr.begin(ids(4), t0);
        // 120ms 后已完全淡出，但条目不能提前释放，否则 120–244ms 会满透明度复活。
        let v = tr.visual("item-3", at(t0, 300)).unwrap();
        assert!(v.opacity <= 0.001);
        assert!(!tr.step(at(t0, 300))); // 不再驱动帧
        assert!(tr.is_active("item-3")); // 但保持隐藏
        // 新列表真正移除它之后才释放。
        tr.retain_present(["item-0", "item-1", "item-2"], at(t0, 230));
        assert!(!tr.is_active("item-3"));
    }

    #[test]
    fn burst_deletes_never_revive_before_refresh() {
        let t0 = Instant::now();
        let mut tr = CardExitTracker::new();
        tr.begin(ids(4), t0);
        // 连续快删：第二波在 100ms 后入队。
        tr.begin(vec!["late".into()], at(t0, 100));
        // 500ms 时所有卡片都已淡出，但任何一张都不能以满透明度复活。
        for id in ["item-0", "item-1", "item-2", "item-3", "late"] {
            let v = tr.visual(id, at(t0, 500)).unwrap();
            assert!(v.opacity <= 0.001, "{id} 不应复活");
        }
        assert!(!tr.step(at(t0, 500)));
        assert_eq!(tr.active_count(), 5);
        // 新列表一次性移除全部条目后才释放。
        tr.retain_present(std::iter::empty(), at(t0, 520));
        assert_eq!(tr.active_count(), 0);
    }

    #[test]
    fn standard_faded_card_stays_hidden_until_list_refresh() {
        let t0 = Instant::now();
        let mut tr = CardExitTracker::new();
        tr.begin(vec!["a".into()], t0);
        assert!(!tr.step(at(t0, 300)));
        assert!(tr.is_active("a"));
        assert!(tr.visual("a", at(t0, 300)).unwrap().opacity <= 0.001);
        tr.retain_present(["b"], at(t0, 260));
        assert!(!tr.is_active("a"));
    }

    #[test]
    fn step_cleans_hard_timeout_entries() {
        let t0 = Instant::now();
        let mut tr = CardExitTracker::new();
        tr.begin(ids(4), t0);
        assert!(tr.step(at(t0, 100)));
        assert_eq!(tr.active_count(), 4);
        assert!(!tr.step(at(t0, EXIT_HARD_TIMEOUT_MS + 1)));
        assert_eq!(tr.active_count(), 0);
    }

    #[test]
    fn hard_timeout_releases_even_if_still_present() {
        let t0 = Instant::now();
        let mut tr = CardExitTracker::new();
        tr.begin(vec!["a".into()], t0);
        tr.retain_present(["a"], at(t0, EXIT_HARD_TIMEOUT_MS + 1));
        assert_eq!(tr.active_count(), 0);
    }

    #[test]
    fn retain_present_keeps_entries_that_are_still_listed() {
        let t0 = Instant::now();
        let mut tr = CardExitTracker::new();
        tr.begin(vec!["a".into(), "b".into()], t0);
        tr.retain_present(["a"], at(t0, 100));
        assert!(tr.is_active("a"));
        assert!(!tr.is_active("b"));
        // a 仍在列表里：保持隐藏，等后续查询/硬超时再释放。
        assert!(tr.visual("a", at(t0, 150)).unwrap().opacity < 1.0);
    }

    #[test]
    fn cancel_removes_only_requested_ids() {
        let t0 = Instant::now();
        let mut tr = CardExitTracker::new();
        let all = ids(3);
        tr.begin(all.clone(), t0);
        assert_eq!(tr.cancel(&[all[1].clone()]), 1);
        assert!(!tr.is_active(&all[1]));
        assert!(tr.is_active(&all[0]));
        assert_eq!(tr.cancel(&all), 2);
        assert_eq!(tr.active_count(), 0);
        assert!(tr.visual(&all[0], t0).is_none());
    }

    #[test]
    fn spring_settle_curve_is_bounded_and_overshoots_gently() {
        assert!((spring_settle(0.0)).abs() < 1e-5);
        assert!((spring_settle(1.0) - 1.0).abs() < 0.05);
        let peak = (1..100)
            .map(|i| spring_settle(i as f32 / 100.0))
            .fold(0.0f32, f32::max);
        assert!(peak > 1.0, "弹簧应有轻微过冲");
        assert!(peak < 1.2, "过冲必须克制");
    }

    #[test]
    fn settle_progress_starts_after_shrink() {
        let t0 = Instant::now();
        let mut tr = CardExitTracker::new();
        tr.begin(vec!["a".into()], t0);
        assert_eq!(tr.settle_progress("a", at(t0, 100)), Some(0.0));
        let mid = tr.settle_progress("a", at(t0, 460)).unwrap();
        assert!(mid > 0.0 && mid <= 1.2);
    }

    #[test]
    fn repeated_begin_does_not_restart_animation() {
        let t0 = Instant::now();
        let mut tr = CardExitTracker::new();
        tr.begin(vec!["a".into()], t0);
        let first = tr.visual("a", at(t0, 100)).unwrap();
        tr.begin(vec!["a".into()], at(t0, 100));
        let second = tr.visual("a", at(t0, 110)).unwrap();
        assert!(second.opacity < first.opacity);
    }

    #[test]
    fn visual_is_none_after_hard_timeout() {
        let t0 = Instant::now();
        let mut tr = CardExitTracker::new();
        tr.begin(vec!["a".into()], t0);
        let _ = tr.step(at(t0, EXIT_HARD_TIMEOUT_MS + 1));
        assert!(tr.visual("a", at(t0, EXIT_HARD_TIMEOUT_MS + 2)).is_none());
    }

    #[test]
    fn empty_ids_are_ignored() {
        let t0 = Instant::now();
        let mut tr = CardExitTracker::new();
        assert_eq!(tr.begin(vec![String::new()], t0), 0);
        assert_eq!(tr.active_count(), 0);
    }
