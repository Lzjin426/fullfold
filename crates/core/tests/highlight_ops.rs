//! 高亮 / 批注按 ID 增量写（Add / Update / Delete）合并语义回归：
//! 两个窗口基于各自旧快照并发写批注时，落库绝不互相覆盖丢数据。

use std::sync::Arc;

use fullfold_core::{highlight_ops_between, HighlightOp};
use fullfold_core::{
    Backend, CaptureArticle, CaptureKind, CapturePayload, CaptureSource, Fullfold, Highlight,
    Patch,
};

fn hl(id: &str, start: usize, quote: &str, note: &str) -> Highlight {
    Highlight {
        id: id.to_string(),
        start,
        end: start + quote.len(),
        quote: quote.to_string(),
        color: "yellow".to_string(),
        style: Default::default(),
        note: note.to_string(),
        created_at: 0,
        prefix: String::new(),
        suffix: String::new(),
    }
}

fn fresh_article() -> (tempfile::TempDir, Arc<Fullfold>, String) {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Arc::new(Fullfold::open(tmp.path().join("library")).unwrap());
    let payload = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/hl-ops".to_string(),
            title: "并发批注测试".to_string(),
            site: "example.com".to_string(),
            author: Some("alice".to_string()),
            published_at: Some("2026-12-25".to_string()),
            excerpt: None,
            private_url: None,
        },
        tags: Vec::new(),
        images: Vec::new(),
        article: Some(CaptureArticle {
            markdown: "# 并发批注\n\n第一段文字。\n\n第二段文字。\n".to_string(),
            html: "<h1>并发批注</h1><p>第一段文字。</p>".to_string(),
            text: String::new(),
            reading_min: 0,
            ..CaptureArticle::default()
        }),
        ..Default::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    let id = report.items[0].clone();
    (tmp, backend, id)
}

#[test]
fn concurrent_adds_from_two_windows_keep_both() {
    let (_tmp, backend, id) = fresh_article();
    let a = hl("hl_a", 0, "第一段", "批注 A");
    let b = hl("hl_b", 10, "第二段", "批注 B");

    // 两个窗口各自基于空列表发起增量写，模拟真实并发（同一条读写锁内逐条合并）。
    let left = {
        let backend = backend.clone();
        let id = id.clone();
        let a = a.clone();
        std::thread::spawn(move || {
            backend.patch(
                &id,
                &Patch {
                    highlight_ops: vec![HighlightOp::Add(a)],
                    ..Default::default()
                },
            )
        })
    };
    let right = {
        let backend = backend.clone();
        let id = id.clone();
        let b = b.clone();
        std::thread::spawn(move || {
            backend.patch(
                &id,
                &Patch {
                    highlight_ops: vec![HighlightOp::Add(b)],
                    ..Default::default()
                },
            )
        })
    };
    left.join().unwrap().unwrap();
    right.join().unwrap().unwrap();

    let stored = backend.item(&id).unwrap();
    let ids: Vec<&str> = stored.highlights.iter().map(|h| h.id.as_str()).collect();
    assert!(ids.contains(&"hl_a"), "批注 A 不得被覆盖：{ids:?}");
    assert!(ids.contains(&"hl_b"), "批注 B 不得被覆盖：{ids:?}");
    assert_eq!(stored.highlights.len(), 2);
}

#[test]
fn update_and_delete_apply_by_id_across_stale_snapshots() {
    let (_tmp, backend, id) = fresh_article();
    let a = hl("hl_a", 0, "第一段", "批注 A");
    let b = hl("hl_b", 10, "第二段", "批注 B");
    backend
        .patch(
            &id,
            &Patch {
                highlight_ops: vec![HighlightOp::Add(a.clone()), HighlightOp::Add(b.clone())],
                ..Default::default()
            },
        )
        .unwrap();

    // 窗口 1 只改 A 的批注（携带旧快照里 B 的数据也无所谓：Update 只按 ID 替换 A）。
    let mut a_edited = a.clone();
    a_edited.note = "A 改".to_string();
    // 窗口 2 同时删 B（只发 Delete(B)，不携带旧列表）。
    backend
        .patch(
            &id,
            &Patch {
                highlight_ops: vec![
                    HighlightOp::Update(a_edited.clone()),
                    HighlightOp::Delete("hl_b".to_string()),
                ],
                ..Default::default()
            },
        )
        .unwrap();

    let stored = backend.item(&id).unwrap();
    assert_eq!(stored.highlights, vec![a_edited]);
    // 重复删除不存在的 ID 是安全无操作。
    backend
        .patch(
            &id,
            &Patch {
                highlight_ops: vec![HighlightOp::Delete("hl_b".to_string())],
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(backend.item(&id).unwrap().highlights.len(), 1);
}

#[test]
fn ops_between_diff_drives_undo_and_redo() {
    let a = hl("hl_a", 0, "第一段", "批注 A");
    let b = hl("hl_b", 10, "第二段", "批注 B");
    let mut a2 = a.clone();
    a2.color = "blue".to_string();
    let current = vec![a.clone(), b.clone()];
    let target = vec![a2.clone()];

    let ops = highlight_ops_between(&current, &target);
    assert_eq!(
        ops,
        vec![
            HighlightOp::Delete("hl_b".to_string()),
            HighlightOp::Update(a2),
        ]
    );
    assert!(highlight_ops_between(&current, &current).is_empty());
}
