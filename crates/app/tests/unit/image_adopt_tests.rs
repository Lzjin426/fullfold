use crate::api::{ArticleImageState, InlineImage, Item, ItemKind, ItemStatus};
use crate::image_adopt::{
    AdoptFlowState, ImageAdoptState, adopt_button_visible, article_image_dests,
    canonical_dest_key, is_local_image_dest,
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
        render: None,
        read: false,
        read_progress: 0.0,
        highlights: Vec::new(),
        failed_images: Vec::new(),
        failed_images_dismissed: false,
        deleted_at: None,
        quiet_doc: None,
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
fn button_visibility_requires_loaded_status_and_enough_area() {
    let available = ArticleImageState::Available;
    let gallery = ArticleImageState::InGallery {
        id: "img_1".into(),
    };
    assert!(adopt_button_visible(320.0, 200.0, Some(&available)));
    assert!(adopt_button_visible(96.0, 40.0, Some(&gallery)));
    assert!(!adopt_button_visible(95.0, 200.0, Some(&available)));
    assert!(!adopt_button_visible(320.0, 39.0, Some(&available)));
    assert!(!adopt_button_visible(320.0, 200.0, None));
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
