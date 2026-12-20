    use super::{
        Hsla, TextButtonKind, ghost_seg_option_colors, mix, nat_cmp, seg_label_tint,
        seg_thumb_offset, text_button_style,
    };
    use crate::palette::Palette;

    #[test]
    fn natural_sort_orders_numbers_like_finder() {
        let mut names = vec!["Chapter 10", "Chapter 2", "Chapter 1", "chapter 3"];
        names.sort_by(|a, b| nat_cmp(a, b));
        assert_eq!(
            names,
            vec!["Chapter 1", "Chapter 2", "chapter 3", "Chapter 10"]
        );
    }

    #[test]
    fn text_button_kinds_share_the_dialog_primary_style() {
        for palette in [Palette::light(), Palette::dark()] {
            let primary = crate::ui::dialog::primary_style(&palette, false, 0.);
            let (bg, fg, border) = text_button_style(&palette, TextButtonKind::Primary, 0.);
            assert_eq!((bg, fg), (primary.bg, primary.fg));
            assert_eq!(border, Some(primary.bg));

            // 次按钮必须带 1px 描边；危险浅底与强调浅底靠浅色块表达，不描边。
            assert!(
                text_button_style(&palette, TextButtonKind::Secondary, 0.)
                    .2
                    .is_some()
            );
            assert!(
                text_button_style(&palette, TextButtonKind::DangerSoft, 0.)
                    .2
                    .is_none()
            );
            assert!(
                text_button_style(&palette, TextButtonKind::AccentSoft, 0.)
                    .2
                    .is_none()
            );
        }
    }

    #[test]
    fn ghost_seg_option_keeps_idle_transparent_and_active_accented() {
        for p in [Palette::light(), Palette::dark()] {
            // 选中项：极轻 accent 底 + accent 字，不依赖悬停。
            let (bg, fg) = ghost_seg_option_colors(&p, true, 0.0);
            assert_eq!((bg, fg), (p.accent_soft, p.accent));

            // 未选中且未悬停：完全透明、弱文字。
            let (bg, fg) = ghost_seg_option_colors(&p, false, 0.0);
            assert_eq!(bg.a, 0.0);
            assert_eq!(fg, p.text_tertiary);

            // 悬停：淡入 hover 底并提亮到正文色，不出现白块或强阴影。
            let (bg, fg) = ghost_seg_option_colors(&p, false, 1.0);
            assert!((bg.a - p.hover.a).abs() < 1e-6);
            assert!(
                (fg.h - p.text.h).abs() < 1e-3
                    && (fg.s - p.text.s).abs() < 1e-3
                    && (fg.l - p.text.l).abs() < 1e-3
                    && (fg.a - p.text.a).abs() < 1e-3
            );
        }
    }

    #[test]
    fn space_switch_moves_without_overshoot_and_respects_reduced_motion() {
        let now = web_time::Instant::now();
        let mut slide = crate::motion::Tween::new(0.);
        slide.switch_to(1., false, now);
        let mut last = 0.;
        for ms in 0..=180 {
            let t = now + std::time::Duration::from_millis(ms);
            let value = slide.value(t);
            assert!((last..=1.).contains(&value));
            assert_eq!(slide.done(t), ms == 180);
            last = value;
        }
        assert_eq!(last, 1.);
        slide.switch_to(0., true, now);
        assert_eq!(slide.value(now), 0.);
    }

    #[test]
    fn space_switch_has_solid_tile_and_soft_press_in_both_themes() {
        for p in [Palette::light(), Palette::dark()] {
            let (track, tile, shadow) = crate::palette::space_switch_surfaces(&p, 0.);
            let (base, pressed, soft) = crate::palette::space_switch_surfaces(&p, 1.);
            assert_eq!((track, tile), (base, pressed));
            let expected_tile_alpha = if p.is_dark { 1. } else { 0.78 };
            assert!((tile.a - expected_tile_alpha).abs() < 1e-3);
            assert!(track.a <= 0.2 && shadow.a <= 0.2);
            assert!(soft.a > 0. && soft.a < shadow.a);
        }
    }

    #[test]
    fn seg_thumb_offset_tracks_equal_segments() {
        // 两段（剪藏 | 图像、纯净 | 快照）：终点恰好越过段间 gap。
        assert_eq!(seg_thumb_offset(0.0, 2, 2.0), (0.0, 0.0));
        assert_eq!(seg_thumb_offset(1.0, 2, 2.0), (1.0, 2.0));
        let (left, ml) = seg_thumb_offset(0.5, 2, 2.0);
        assert!((left - 0.5).abs() < 1e-6 && (ml - 1.0).abs() < 1e-6);
        // 三段：全局位置 = k*(段宽+gap)，换算为单段百分比 + gap 补偿。
        assert_eq!(seg_thumb_offset(1.0, 3, 3.0), (2.0, 6.0));
        // 单段与越界输入都安全收敛，不会除零或跑出槽底。
        assert_eq!(seg_thumb_offset(0.7, 1, 2.0), (0.0, 0.0));
        assert_eq!(seg_thumb_offset(5.0, 2, 2.0), (1.0, 2.0));
        assert_eq!(seg_thumb_offset(-4.0, 2, 2.0), (0.0, 0.0));
    }

    fn assert_tint_eq(got: Hsla, want: Hsla, ctx: &str) {
        // 容差比较：不锁调色板逐位相等，调色板微调不会误红。
        assert!(
            (got.h - want.h).abs() < 1e-3
                && (got.s - want.s).abs() < 1e-3
                && (got.l - want.l).abs() < 1e-3
                && (got.a - want.a).abs() < 1e-3,
            "{ctx}: got {got:?} want {want:?}"
        );
    }

    #[test]
    fn seg_label_tint_tracks_thumb_in_segment_units() {
        let p = Palette::light();
        let (active, inactive) = (p.text, p.text_secondary);
        // 三段：静止在首段时只有首段是激活色，其余两段都是未激活色。
        assert_tint_eq(
            seg_label_tint(active, inactive, 0, 0.0, 3),
            active,
            "t0/ix0",
        );
        assert_tint_eq(
            seg_label_tint(active, inactive, 1, 0.0, 3),
            inactive,
            "t0/ix1",
        );
        assert_tint_eq(
            seg_label_tint(active, inactive, 2, 0.0, 3),
            inactive,
            "t0/ix2",
        );
        // 静止在末段：末段激活，前两段未激活。
        assert_tint_eq(
            seg_label_tint(active, inactive, 2, 1.0, 3),
            active,
            "t1/ix2",
        );
        assert_tint_eq(
            seg_label_tint(active, inactive, 0, 1.0, 3),
            inactive,
            "t1/ix0",
        );
        // 滑块在中段：中段激活，左右未激活。
        assert_tint_eq(
            seg_label_tint(active, inactive, 1, 0.5, 3),
            active,
            "t.5/ix1",
        );
        assert_tint_eq(
            seg_label_tint(active, inactive, 0, 0.5, 3),
            inactive,
            "t.5/ix0",
        );
        // 两段中点：两标签各取一半（与侧栏/阅读器既有 mix 行为一致）。
        let mid = seg_label_tint(active, inactive, 0, 0.5, 2);
        assert_tint_eq(mid, mix(active, inactive, 0.5), "mid2");
        // 越界 slide 钳制。
        assert_tint_eq(
            seg_label_tint(active, inactive, 0, 9.0, 3),
            inactive,
            "oob-hi",
        );
        assert_tint_eq(
            seg_label_tint(active, inactive, 2, -3.0, 3),
            inactive,
            "oob-lo",
        );
    }
