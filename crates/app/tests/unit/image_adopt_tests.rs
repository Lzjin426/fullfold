use crate::api::{ArticleImageState, InlineImage, Item, ItemKind, ItemStatus};
use crate::image_adopt::{
    AdoptFlowState, ArticleImageEntryAction, ImageAdoptState, adopt_entry_label,
    article_image_dests, article_image_entry_action, canonical_dest_key,
    is_local_image_dest, resolve_article_image_dest,
};

fn article(id: &str) -> Item {
    Item {
        id: id.to_string(),
        title: "示例文章".to_string(),
        note: String::new(),
        tags: Vec::new(),
        folders: Vec::new(),
        favorite: false,
        kind: ItemKind::Article,
        status: ItemStatus::Inbox,
        added_at: 0,
        original_filename: "content.md".to_string(),
        ext: "md".to_string(),
        bytes: 0,
        width: 0,
        height: 0,
        sha256: String::new(),
        palette: Vec::new(),
        source_path: None,
        source_url: None,
        source_open_url: None,
        author: None,
        published_at: None,
        excerpt: None,
        reading_min: 1,
        duration_ms: 0,
        expected_bytes: None,
        platform: None,
        video_file: None,
        videos: Vec::new(),
        cover: None,
        inline_images: Vec::new(),
        image_widths: Default::default(),
        site_icon: None,
        author_avatar: None,
        render: None,
        read: false,
        read_progress: 0.0,
        highlights: Vec::new(),
        image_notes: Vec::new(),
        video_notes: Vec::new(),
        failed_images: Vec::new(),
        failed_images_dismissed: false,
        deleted_at: None,
        quiet_doc: None,
        rating: 0,
        sources: Vec::new(),
        template: None,
        is_live_photo: false,
        live_photo_video: None,
        chat: None,
    }
}

#[::core::prelude::v1::test]
fn dest_key_normalizes_percent_encoding_and_separators() {
    assert_eq!(
        canonical_dest_key("  files/inline/a%20b.png  "),
        "files/inline/a b.png"
    );
    assert_eq!(
        canonical_dest_key("files\\inline\\c.png"),
        "files/inline/c.png"
    );
}

#[::core::prelude::v1::test]
fn candidates_cover_inline_cover_and_markdown_without_remote_or_duplicates() {
    let mut item = article("cap_a");
    item.cover = Some("files/cover.png".into());
    item.inline_images = vec![
        InlineImage {
            path: "files/inline/aa.png".into(),
            width: 640,
            height: 480,
        },
        InlineImage {
            path: "files/inline/aa%2Epng".into(),
            width: 640,
            height: 480,
        },
    ];
    let markdown = concat!(
        "![a](files/inline/aa.png)\n",
        "![b](files/inline/bb.png)\n",
        "![remote](https://example.com/x.png)\n",
        "![data](data:image/png;base64,AAAA)\n",
        "![cover](files/cover.png)\n",
    );
    let dests = article_image_dests(&item, Some(markdown));
    assert_eq!(dests, vec!["files/inline/aa.png", "files/cover.png", "files/inline/bb.png"]);
}

#[::core::prelude::v1::test]
fn local_dest_guard_excludes_remote_data_and_anchors() {
    assert!(is_local_image_dest("files/inline/a.png"));
    assert!(!is_local_image_dest("https://example.com/a.png"));
    assert!(!is_local_image_dest("//cdn.example.com/a.png"));
    assert!(!is_local_image_dest("data:image/png;base64,AAAA"));
    assert!(!is_local_image_dest("#section"));
    assert!(!is_local_image_dest("   "));
}

#[::core::prelude::v1::test]
fn entry_label_reflects_in_gallery_state_without_hover_only_ui() {
    let available = ArticleImageState::Available;
    let gallery = ArticleImageState::InGallery {
        id: "img_1".into(),
    };
    let trash = ArticleImageState::InTrash {
        id: "img_2".into(),
    };
    let unlinked = ArticleImageState::InGalleryUnlinked {
        id: "img_3".into(),
    };
    assert_eq!(adopt_entry_label(None), "＋ 加入图库");
    assert_eq!(adopt_entry_label(Some(&available)), "＋ 加入图库");
    assert_eq!(adopt_entry_label(Some(&trash)), "＋ 加入图库");
    assert_eq!(adopt_entry_label(Some(&gallery)), "✓ 已加入图库");
    assert_eq!(
        adopt_entry_label(Some(&unlinked)),
        "补记出处",
        "同图已在库但当前文章出处未记录时必须进入补记路径，而不是显示已加入"
    );
    assert_eq!(
        article_image_entry_action(Some(&gallery)),
        ArticleImageEntryAction::Locate("img_1".into())
    );
    assert_eq!(
        article_image_entry_action(Some(&trash)),
        ArticleImageEntryAction::Restore("img_2".into())
    );
    assert_eq!(
        article_image_entry_action(Some(&unlinked)),
        ArticleImageEntryAction::Adopt,
        "缺出处项单张点击必须重新走采纳补记，不能直接定位跳过"
    );
    assert_eq!(
        article_image_entry_action(Some(&available)),
        ArticleImageEntryAction::Adopt
    );
}

#[::core::prelude::v1::test]
fn resolves_only_real_local_article_image_targets() {
    let mut item = article("cap_a");
    item.cover = Some("files/cover.png".into());
    item.inline_images = vec![InlineImage {
        path: "files/inline/aa.png".into(),
        width: 640,
        height: 480,
    }];
    let markdown = "![a](files/inline/aa.png)\n![b](files/inline/bb.png)\n![远程](https://example.com/x.png)";
    assert_eq!(
        resolve_article_image_dest(&item, Some(markdown), "files/inline/aa.png").as_deref(),
        Some("files/inline/aa.png")
    );
    assert_eq!(
        resolve_article_image_dest(&item, Some(markdown), "files/inline/bb.png").as_deref(),
        Some("files/inline/bb.png")
    );
    assert_eq!(
        resolve_article_image_dest(&item, Some(markdown), "files/cover.png").as_deref(),
        Some("files/cover.png")
    );
    assert!(
        resolve_article_image_dest(&item, Some(markdown), "files/inline/missing.png").is_none()
    );
    assert!(resolve_article_image_dest(&item, Some(markdown), "https://example.com/x.png").is_none());
    assert!(resolve_article_image_dest(&item, Some(markdown), "../secret.png").is_none());
    let mut non_article = item.clone();
    non_article.kind = ItemKind::Image;
    assert!(resolve_article_image_dest(&non_article, Some(markdown), "files/inline/aa.png").is_none());
}

#[::core::prelude::v1::test]
fn adopt_state_looks_up_decoded_keys_and_tracks_pending() {
    let mut state = ImageAdoptState::default();
    state
        .statuses
        .insert("files/inline/a b.png".into(), ArticleImageState::Available);
    state.pending.insert("files/inline/a b.png".into(), 7);
    assert!(matches!(
        state.status_for("files/inline/a%20b.png"),
        Some(ArticleImageState::Available)
    ));
    assert!(state.is_pending("files/inline/a%20b.png"));
    assert!(!state.is_pending("files/inline/other.png"));

    let mut flow = AdoptFlowState::default();
    assert_eq!(flow.library_generation, 0);
    assert!(flow.pending_gallery_locate.is_none());
}

#[::core::prelude::v1::test]
fn saved_item_locate_requires_matching_library_root() {
    let lib_a = std::path::Path::new("/example/lib-a");
    let lib_b = std::path::Path::new("/example/lib-b");
    assert!(super::saved_item_matches_library(Some(lib_a), lib_a));
    assert!(!super::saved_item_matches_library(Some(lib_b), lib_a));
    assert!(!super::saved_item_matches_library(None, lib_a));

    let mut flow = AdoptFlowState {
        pending_gallery_locate: Some((lib_a.to_path_buf(), "img_1".into(), true)),
        ..Default::default()
    };
    let (bound_root, bound_id, started) = flow.pending_gallery_locate.as_ref().unwrap();
    assert_eq!(bound_root.as_path(), lib_a);
    assert_eq!(bound_id, "img_1");
    assert!(*started);
    assert!(!super::saved_item_matches_library(Some(lib_b), bound_root));
    flow.pending_gallery_locate = None;
    assert!(flow.pending_gallery_locate.is_none());
}

#[::core::prelude::v1::test]
fn restore_failure_requery_distinguishes_partial_success_from_true_failure() {
    use crate::app::image_restore_feedback::{
        PendingRestoreFeedback, RestoreOutcomeNotice, classify_restore_failure_state,
    };
    let unlinked = ArticleImageState::InGalleryUnlinked {
        id: "img_partial".into(),
    };
    let gallery = ArticleImageState::InGallery {
        id: "img_ok".into(),
    };
    let trash = ArticleImageState::InTrash {
        id: "img_fail".into(),
    };
    assert_eq!(
        classify_restore_failure_state(Some(&unlinked)),
        RestoreOutcomeNotice::RestoredSourcePending,
        "恢复已成功但补出处失败必须提示待补记，不得报恢复失败或成功"
    );
    assert_eq!(
        classify_restore_failure_state(Some(&gallery)),
        RestoreOutcomeNotice::Restored
    );
    assert_eq!(
        classify_restore_failure_state(Some(&trash)),
        RestoreOutcomeNotice::Failed,
        "真正恢复失败（仍在回收站）不得误报成功"
    );
    assert_eq!(
        classify_restore_failure_state(Some(&ArticleImageState::Available)),
        RestoreOutcomeNotice::Failed
    );
    assert_eq!(classify_restore_failure_state(None), RestoreOutcomeNotice::Failed);
    let mut state = ImageAdoptState::default();
    assert!(state.restore_feedback.is_none());
    state.restore_feedback = Some(PendingRestoreFeedback {
        key: "files/inline/a.png".into(),
        item_id: "img_partial".into(),
        error: "测试注入：补出处写入失败".into(),
    });
    assert_eq!(
        state.restore_feedback.as_ref().map(|item| item.key.as_str()),
        Some("files/inline/a.png")
    );
}
