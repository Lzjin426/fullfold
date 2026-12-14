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
    assert_eq!(run.count_label().as_deref(), Some("0 / 0"), "输入非空 0 命中显示 0 / 0");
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
fn dismiss_find_clears_open_query_and_matches() {
    // 切文章 / 切空间 / 进快照都走同一个 dismiss_find：关闭并清空全部运行态。
    let mut clip = ClipReaderState::loading("cap_find".to_string());
    assert!(!clip.find.open, "默认没有查找条");
    assert!(!clip.dismiss_find(), "没有打开时无需刷新高亮");
    clip.find.open = true;
    clip.find.focused = true;
    clip.find.tip = Some("下一条（Enter）");
    clip.find.run.set_query("玻璃".into());
    clip.find.run.set_matches(vec![0..3, 8..11]);
    assert!(clip.dismiss_find());
    assert!(!clip.find.open);
    assert!(!clip.find.focused);
    assert_eq!(clip.find.tip, None);
    assert!(clip.find.run.query.is_empty());
    assert!(clip.find.run.matches.is_empty());
    assert_eq!(clip.find.run.active, 0);
    assert!(!clip.dismiss_find(), "重复关闭是幂等的");
}
