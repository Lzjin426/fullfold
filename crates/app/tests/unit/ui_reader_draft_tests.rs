//! 阅读器未提交批注草稿隔离与复制计数纯逻辑回归（不触碰 GUI 与系统剪贴板）。

use std::path::Path;

use fullfold_core::highlight::HighlightStyle;
use fullfold_core::Highlight;

use super::{
    copy_annotations_notice, format_highlights_markdown, format_scoped_selection_copy,
    format_single_highlight_copy, AnnotationDraftStore,
};

fn mk_hl(id: &str, start: usize, end: usize, quote: &str, note: &str) -> Highlight {
    Highlight {
        id: id.into(),
        start,
        end,
        quote: quote.into(),
        color: "yellow".into(),
        style: HighlightStyle::Highlight,
        note: note.into(),
        created_at: 1,
        prefix: String::new(),
        suffix: String::new(),
    }
}

#[::core::prelude::v1::test]
fn drafts_isolate_across_library_article_and_highlight() {
    let mut store = AnnotationDraftStore::default();
    let lib_a = Path::new("/example/lib-a");
    let lib_b = Path::new("/example/lib-b");

    store.set(lib_a, "art_1", "hl_1", "A库草稿".into(), "已保存");
    store.set(lib_b, "art_1", "hl_1", "B库草稿".into(), "已保存");
    store.set(lib_a, "art_2", "hl_1", "文章2草稿".into(), "");
    store.set(lib_a, "art_1", "hl_2", "选段2草稿".into(), "");

    assert_eq!(store.get(lib_a, "art_1", "hl_1"), Some("A库草稿"));
    assert_eq!(store.get(lib_b, "art_1", "hl_1"), Some("B库草稿"));
    assert_eq!(store.get(lib_a, "art_2", "hl_1"), Some("文章2草稿"));
    assert_eq!(store.get(lib_a, "art_1", "hl_2"), Some("选段2草稿"));

    // 取消 A 库 art_1 hl_1 只清这一条，不影响同库其他选段、其他文章或 B 库。
    assert!(store.remove(lib_a, "art_1", "hl_1"));
    assert_eq!(store.get(lib_a, "art_1", "hl_1"), None);
    assert_eq!(store.get(lib_b, "art_1", "hl_1"), Some("B库草稿"));
    assert_eq!(store.get(lib_a, "art_2", "hl_1"), Some("文章2草稿"));
    assert_eq!(store.get(lib_a, "art_1", "hl_2"), Some("选段2草稿"));
}

#[::core::prelude::v1::test]
fn draft_matching_saved_is_removed_and_clearing_draft_is_kept() {
    let mut store = AnnotationDraftStore::default();
    let lib = Path::new("/example/lib");

    store.set(lib, "art_1", "hl_1", "  旧批注 \n".into(), "旧批注");
    assert_eq!(store.get(lib, "art_1", "hl_1"), None);

    // 清空已有批注但未提交：保留为空草稿，不修改已保存值。
    store.set(lib, "art_1", "hl_1", "".into(), "旧批注");
    assert_eq!(store.get(lib, "art_1", "hl_1"), Some(""));

    let hl = mk_hl("hl_1", 0, 10, "引文", "旧批注");
    assert_eq!(store.resolve_with_live(lib, "art_1", &hl, None), ("", true));

    // 实时改回原值：不再视为草稿。
    assert_eq!(
        store.resolve_with_live(lib, "art_1", &hl, Some(("hl_1", "旧批注"))),
        ("旧批注", false)
    );
    // 实时输入优先于已存草稿。
    assert_eq!(
        store.resolve_with_live(lib, "art_1", &hl, Some(("hl_1", "最新输入"))),
        ("最新输入", true)
    );
}

#[::core::prelude::v1::test]
fn copy_all_highlights_includes_drafts_and_reports_exact_counts() {
    let mut store = AnnotationDraftStore::default();
    let lib = Path::new("/example/lib");
    let h1 = mk_hl("h1", 0, 6, "第一句", "已存");
    let h2 = mk_hl("h2", 10, 16, "第二句", "旧注");
    let h3 = mk_hl("h3", 20, 26, "第三句", "将被清空");
    let list = [h1, h2, h3];

    let no_draft = format_highlights_markdown("测试文", None, &list, |hl| {
        store.resolve_with_live(lib, "art_1", hl, None)
    });
    assert_eq!(no_draft.total, 3);
    assert_eq!(no_draft.draft_count, 0);
    assert_eq!(copy_annotations_notice(no_draft.total, no_draft.draft_count), "已复制 3 条标注");

    store.set(lib, "art_1", "h2", "新草稿".into(), "旧注");
    store.set(lib, "art_1", "h3", "   ".into(), "将被清空");
    // 另一文章与另一库的草稿不得被计入或复制。
    store.set(lib, "art_2", "h1", "串台草稿".into(), "");
    store.set(Path::new("/example/other"), "art_1", "h1", "别库草稿".into(), "");

    let with_draft = format_highlights_markdown(
        "测试文",
        Some("https://example.com/a"),
        &list,
        |hl| store.resolve_with_live(lib, "art_1", hl, Some(("h1", "实时草稿"))),
    );
    assert_eq!(with_draft.total, 3);
    assert_eq!(with_draft.draft_count, 3);
    assert!(with_draft.markdown.contains("批注：实时草稿"));
    assert!(with_draft.markdown.contains("批注：新草稿"));
    assert!(!with_draft.markdown.contains("将被清空"));
    assert!(!with_draft.markdown.contains("串台草稿"));
    assert!(!with_draft.markdown.contains("别库草稿"));
    assert_eq!(
        copy_annotations_notice(with_draft.total, with_draft.draft_count),
        "已复制 3 条标注，含 3 条草稿"
    );
}

#[::core::prelude::v1::test]
fn scoped_selection_and_single_copy_only_attach_in_range_drafts() {
    let mut store = AnnotationDraftStore::default();
    let lib = Path::new("/example/lib");
    let list = [
        mk_hl("h1", 0, 10, "开头", "原注1"),
        mk_hl("h2", 20, 30, "中段", "原注2"),
        mk_hl("h3", 40, 50, "结尾", "原注3"),
    ];
    store.set(lib, "art_1", "h2", "中段草稿".into(), "原注2");
    store.set(lib, "art_1", "h3", "结尾草稿".into(), "原注3");

    // 选区仅覆盖无草稿的 h1：保持纯文本，不附带草稿。
    let (plain, count) = format_scoped_selection_copy("开头", 0..10, &list, |hl| {
        store.resolve_with_live(lib, "art_1", hl, None)
    });
    assert_eq!(plain, "开头");
    assert_eq!(count, 0);

    // 选区覆盖 h1 与 h2：只附带 h2 的草稿，不附带选区外的 h3。
    let (scoped, count) = format_scoped_selection_copy("开头到中段", 0..25, &list, |hl| {
        store.resolve_with_live(lib, "art_1", hl, None)
    });
    assert_eq!(count, 1);
    assert!(scoped.contains("中段草稿"));
    assert!(!scoped.contains("结尾草稿"));

    // 单条标注复制：无草稿返回原引文，有草稿附带并计数 1。
    assert_eq!(format_single_highlight_copy("引文", "已存", false), ("引文".into(), 0));
    assert_eq!(
        format_single_highlight_copy("引文", "草稿内容", true),
        ("引文\n批注：草稿内容".into(), 1)
    );
    assert_eq!(format_single_highlight_copy("引文", "  ", true), ("引文".into(), 1));

    // count_for_article 仅统计本库本文存在的标注。
    assert_eq!(store.count_for_article(lib, "art_1", &list, None), 2);
    assert_eq!(store.count_for_article(lib, "art_1", &list[..1], None), 0);
}
