use super::*;

fn slices<'a>(hay: &'a str, ranges: &[std::ops::Range<usize>]) -> Vec<&'a str> {
    ranges.iter().map(|range| &hay[range.clone()]).collect()
}

#[::core::prelude::v1::test]
fn find_all_matches_mixes_chinese_english_case_insensitively() {
    // 中英文混排、同一段内多次命中，英文大小写不敏感。
    let hay = "Fullfold 让 FullFOLD 更好用，fullfold 共出现三次。";
    let found = find_all_matches(hay, "FULLFOLD");
    assert_eq!(found.len(), 3);
    assert_eq!(slices(hay, &found), vec!["Fullfold", "FullFOLD", "fullfold"]);
    // 中文查询词按原样命中。
    let found = find_all_matches(hay, "更好用");
    assert_eq!(slices(hay, &found), vec!["更好用"]);
    // 字面量不被当成正则：`.` 只命中真正的点号。
    let hay = "a.b axb";
    assert_eq!(find_all_matches(hay, "a.b").len(), 1);
}

#[::core::prelude::v1::test]
fn find_all_matches_spans_paragraphs_and_repeats() {
    // 多段落正文：命中区间按出现顺序返回，跨段落也连续计数。
    let hay = "第一段提到潮汐。\n\n第二段也提到潮汐，还有潮汐的记录。";
    let found = find_all_matches(hay, "潮汐");
    assert_eq!(found.len(), 3);
    assert_eq!(slices(hay, &found), vec!["潮汐", "潮汐", "潮汐"]);
    // 相邻命中不重叠："aaaaa" 里找 "aa" 只算 2 处。
    let found = find_all_matches("aaaaa", "aa");
    assert_eq!(found.len(), 2);
    assert_eq!(found, vec![0..2, 2..4]);
}

#[::core::prelude::v1::test]
fn find_all_matches_never_slices_inside_utf8() {
    // 多字节字符（中文 / emoji / 拉丁扩展）的命中区间必须落在字符边界上。
    let hay = "中文🌊海洋里的中文与 Äpfel 苹果";
    let found = find_all_matches(hay, "中文");
    assert_eq!(slices(hay, &found), vec!["中文", "中文"]);
    let found = find_all_matches(hay, "🌊海洋");
    assert_eq!(slices(hay, &found), vec!["🌊海洋"]);
    // 拉丁扩展字母大小写不敏感。
    let found = find_all_matches(hay, "äPFEL");
    assert_eq!(slices(hay, &found), vec!["Äpfel"]);
    // 每个区间边界都必须是字符边界，绝不 panic。
    for range in find_all_matches(hay, "的与里") {
        assert!(hay.is_char_boundary(range.start));
        assert!(hay.is_char_boundary(range.end));
    }
}

#[::core::prelude::v1::test]
fn find_all_matches_zero_hit_and_empty_boundaries() {
    assert!(find_all_matches("正文", "ไม่มี").is_empty());
    assert!(find_all_matches("正文", "   ").is_empty());
    assert!(find_all_matches("", "正文").is_empty());
    // 查询词自身的首尾空白按 trim 处理（与既有搜索习惯一致）。
    assert_eq!(find_all_matches("前文 设计系统 后文", "  设计系统 ").len(), 1);
}

#[::core::prelude::v1::test]
fn find_run_step_cycles_at_both_ends() {
    assert_eq!(find_cycle(0, 3, 1), 1);
    assert_eq!(find_cycle(2, 3, 1), 0, "末条的下一条回到首条");
    assert_eq!(find_cycle(0, 3, -1), 2, "首条的上一条回到末条");
    assert_eq!(find_cycle(1, 3, -1), 0);
    assert_eq!(find_cycle(7, 3, 1), 0, "越界下标先夹紧到末条再前进回绕");
    assert_eq!(find_cycle(0, 0, 1), 0, "无命中恒为 0");

    let mut run = FindRun::default();
    run.set_query("潮汐".into());
    run.set_matches(vec![0..3, 10..13, 20..23]);
    assert_eq!(run.active, 0);
    run.step(1);
    run.step(1);
    assert_eq!(run.active, 2);
    run.step(1);
    assert_eq!(run.active, 0);
    run.step(-1);
    assert_eq!(run.active, 2, "⇧Enter 从首条绕回末条");
}

#[::core::prelude::v1::test]
fn find_run_query_change_resets_and_count_label_follows_matches() {
    let mut run = FindRun::default();
    assert_eq!(run.count_label(), None, "空查询不显示计数");
    run.set_query("玻璃".into());
    run.set_matches(vec![0..3, 8..11, 16..19]);
    run.step(1);
    assert_eq!(run.count_label().as_deref(), Some("2 / 3"));
    // 改词回到第 1 条并清掉旧命中，等下一次同步重算。
    run.set_query("材质".into());
    assert_eq!(run.active, 0);
    assert!(run.matches.is_empty());
    assert!(
        matches!(
            run.count_label().as_deref(),
            Some("无匹配" | "No matches")
        ),
        "输入非空 0 命中显示无匹配"
    );
    // 命中集合缩水时激活下标自动夹紧。
    run.set_query("玻璃".into());
    run.set_matches(vec![0..3, 8..11]);
    run.step(1);
    run.set_matches(vec![0..3]);
    assert_eq!(run.active, 0);
}

#[::core::prelude::v1::test]
fn find_closes_only_when_article_changes() {
    let a: ItemId = "cap_a".to_string();
    let b: ItemId = "cap_b".to_string();
    assert!(find_closes_on_open(Some(&a), &b), "换文章必须关闭查找");
    assert!(!find_closes_on_open(Some(&a), &a), "同一篇重复打开保留查找");
    assert!(!find_closes_on_open(None, &a), "首次打开没有旧查找可关");
}

#[::core::prelude::v1::test]
fn find_all_matches_handles_dotted_i_and_sharp_s_without_panic() {
    // İ（U+0130）的小写展开是 "i + 组合点" 两个字符，ß（U+00DF）的大写展开是 "SS"。
    // 逐字符比较只认「单字符小写展开」：多字符展开必须安全跳过，不 panic、不越界，
    // 也不把 İ 误当成普通 i、把 ß 误当成 SS。
    let hay = "İstanbul 的 ß 与 Straße 都在";
    assert_eq!(slices(hay, &find_all_matches(hay, "İ")), vec!["İ"]);
    assert!(
        find_all_matches(hay, "istanbul").is_empty(),
        "İ 不能折成 i 误命中"
    );
    assert_eq!(find_all_matches(hay, "ß").len(), 2, "ß 与 Straße 各命中一次");
    assert!(
        find_all_matches(hay, "SS").is_empty(),
        "ß 不能大写展开成 SS 误命中"
    );
    // 各种含特殊字符的查询词都不得 panic，命中区间必须落在字符边界内。
    for query in ["İ", "i̇", "istanbul", "ß", "SS", "straße", "都在"] {
        for range in find_all_matches(hay, query) {
            assert!(hay.is_char_boundary(range.start), "{query}: 起点越界");
            assert!(hay.is_char_boundary(range.end), "{query}: 终点越界");
            assert!(range.start < range.end);
        }
    }
}

#[::core::prelude::v1::test]
fn find_bar_layout_keeps_narrow_pane_inside_bounds() {
    // 窄窗（信息栏并排展开后阅读区可窄至 300）：宽度 + 左右边距必须落在面板内，
    // 查找条左缘零裁切；宽窗保持 332 / 16 的既有观感。
    for pane_w in [300.0_f32, 340.0, 360.0, 600.0] {
        let (width, right) = reader_find_bar_layout(pane_w);
        assert!(width >= 220.0, "pane {pane_w}: 条宽 {width} 低于可用下限");
        assert!(
            width + right * 2.0 <= pane_w + 0.01,
            "pane {pane_w}: 宽度 {width} + 2×右边距 {right} 超出面板"
        );
    }
    assert_eq!(reader_find_bar_layout(600.0), (332.0, 16.0), "宽窗几何不变");
    assert_eq!(reader_find_bar_layout(300.0), (284.0, 8.0), "300 窗零裁切");
    assert_eq!(reader_find_bar_layout(340.0), (324.0, 8.0), "340 窗零裁切");
    // 再窄也不能把条宽压到放不下图标、计数与导航按钮。
    let (width, _) = reader_find_bar_layout(200.0);
    assert!(width >= 220.0);
}

#[::core::prelude::v1::test]
fn snapshot_find_bar_hole_tracks_floating_bar() {
    // 关闭查找条时不裁剪原生 WebView；打开时挖洞恰好落在悬浮查找条上。
    assert!(snapshot_find_clip_excludes((100.0, 52.0, 800.0, 600.0), false).is_empty());
    let hole = snapshot_find_clip_excludes((100.0, 52.0, 800.0, 600.0), true);
    assert_eq!(hole.len(), 1);
    let (x, y, w, h) = hole[0];
    assert!((y - 60.0).abs() < 0.01, "查找条顶 = 顶栏 52 + 8：{y}");
    assert!((h - 36.0).abs() < 0.01, "查找条高 36：{h}");
    assert!((x - (100.0 + 800.0 - 16.0 - 332.0)).abs() < 0.01, "宽窗右缘 16：{x}");
    assert!((w - 332.0).abs() < 0.01, "宽窗宽 332：{w}");
    // 窄窗与 reader_find_bar_layout 同源收紧右边距与条宽，挖洞不会越出宿主。
    let narrow = snapshot_find_clip_excludes((100.0, 52.0, 300.0, 600.0), true);
    let (nx, _, nw, _) = narrow[0];
    assert!((nw - 284.0).abs() < 0.01);
    assert!((nx - (100.0 + 300.0 - 8.0 - 284.0)).abs() < 0.01);
    assert!(snapshot_find_clip_excludes((0.0, 0.0, 0.0, 0.0), true).is_empty());
}

#[::core::prelude::v1::test]
fn find_bar_uses_full_pane_and_margin_layer_yields_to_find() {
    use super::annotations::layout::margin_layer_should_render;
    // 随文边注不占独立列：查找条始终按整块阅读面板定位，不扣任何抽屉宽度。
    for pane_w in [700.0_f32, 800.0, 1000.0, 1200.0] {
        let (width, right) = reader_find_bar_layout(pane_w);
        assert!(width >= 220.0 && width <= 332.0 + 0.01);
        assert!(pane_w - right - width >= 0.0, "pane {pane_w}: 查找条左缘越界");
    }
    assert_eq!(reader_find_bar_layout(800.0), (332.0, 16.0));
    assert_eq!(reader_find_bar_layout(360.0), (328.0, 16.0));
    // 查找条打开时边注层让位；关闭后恢复。排版弹层同理。
    assert!(margin_layer_should_render(true, false, false));
    assert!(!margin_layer_should_render(true, true, false), "查找条打开时边注层必须让位");
    assert!(!margin_layer_should_render(true, false, true), "排版弹层打开时边注层让位");
    assert!(!margin_layer_should_render(false, false, false));
}

#[::core::prelude::v1::test]
fn find_bar_pane_width_matches_three_column_layout() {
    // 信息栏并排展开：面板下限放宽到 300，剩余宽度不足时按 300 算，查找条随之内收。
    let pane_w = reader_find_pane_width(1100.0, 220.0, 380.0, 300.0);
    assert_eq!(pane_w, 300.0);
    let (width, right) = reader_find_bar_layout(pane_w);
    assert!(width + right * 2.0 <= pane_w + 0.01);
    // 信息栏收起：面板下限 360。
    assert_eq!(reader_find_pane_width(700.0, 220.0, 380.0, 0.0), 360.0);
    assert_eq!(reader_find_pane_width(700.0, 220.0, 380.0, 0.4), 360.0);
    // 宽窗按真实剩余宽度算，保持宽窗几何。
    assert_eq!(reader_find_pane_width(1600.0, 240.0, 380.0, 0.0), 980.0);
}

#[::core::prelude::v1::test]
fn dismiss_find_clears_open_query_and_matches() {
    // 切文章 / 切空间走同一个 dismiss_find：关闭并清空全部运行态。
    let mut clip = ClipReaderState::loading("cap_find".to_string());
    assert!(!clip.find.open, "默认没有查找条");
    assert!(!clip.dismiss_find(), "没有打开时无需刷新高亮");
    clip.find.open = true;
    clip.find.focused = true;
    clip.find.run.set_query("玻璃".into());
    clip.find.run.set_matches(vec![0..3, 8..11]);
    assert!(clip.dismiss_find());
    assert!(!clip.find.open);
    assert!(!clip.find.focused);
    assert!(clip.find.run.query.is_empty());
    assert!(clip.find.run.matches.is_empty());
    assert_eq!(clip.find.run.active, 0);
    assert!(!clip.dismiss_find(), "重复关闭是幂等的");
}

#[::core::prelude::v1::test]
fn find_run_view_switch_keeps_query_and_drops_stale_counts() {
    let mut run = FindRun::default();
    run.set_query("潮汐".into());
    run.set_matches(vec![0..3, 10..13]);
    run.step(1);
    run.reset_for_view_switch();
    assert_eq!(run.query, "潮汐", "切换呈现保留关键词与输入框");
    assert_eq!(run.active, 0);
    assert!(run.matches.is_empty());
    assert_eq!(run.external_total, None);
    assert_eq!(run.total(), 0);

    run.set_snapshot_matches(5, 3);
    assert_eq!(run.total(), 5);
    assert_eq!(run.count_label().as_deref(), Some("4 / 5"));
    run.reset_for_view_switch();
    assert_eq!(run.query, "潮汐");
    assert_eq!(run.total(), 0, "快照外部计数不泄漏到纯净阅读");
    assert_eq!(run.external_total, None);
}
