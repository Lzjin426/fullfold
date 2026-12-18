use std::collections::HashMap;

use crate::api::ArticleImageState;
use crate::snapshot_webview::{
    adopt_image_js, adopt_sync_payload, parse_adopt_image_message,
    parse_snapshot_menu_state_message, SnapshotAdoptMessage, SnapshotMenuStateMessage,
};

#[::core::prelude::v1::test]
fn injected_script_only_creates_menu_on_actual_right_click_without_persistent_markers() {
    let js = adopt_image_js();
    assert!(js.contains("window.__ffAdopt"));
    assert!(js.contains("fullfold://localhost/"));
    assert!(js.contains("http://fullfold.localhost/"));
    assert!(js.contains("https://fullfold.localhost/"));
    assert!(js.contains("adopt-image"));
    assert!(js.contains("adopt-image-menu-state"));
    assert!(js.contains("contextmenu"));
    assert!(js.contains("closeMenu"));
    assert!(!js.contains("__LOCAL_PREFIXES__"));
    // 旧版持久悬浮按钮/宿主与悬停热区已彻底移除；菜单只在右键回调里临时创建并在关闭时移除。
    assert!(!js.contains("data-ff-adopt"));
    assert!(!js.contains("ff-adopt"));
    assert!(!js.contains("onmouseover"));
    assert!(!js.contains("mousemove"));
    assert!(!js.contains("mouseenter"));
    assert!(!js.contains("MutationObserver"));
    assert!(!js.contains("requestAnimationFrame"));
}

#[::core::prelude::v1::test]
fn parser_accepts_only_valid_local_adopt_and_menu_state_messages() {
    assert_eq!(
        parse_adopt_image_message(r#"{"type":"adopt-image","itemId":"cap_1","dest":"files/inline/a.png"}"#),
        Some(SnapshotAdoptMessage {
            item_id: "cap_1".into(),
            dest: "files/inline/a.png".into(),
        })
    );
    assert_eq!(
        parse_snapshot_menu_state_message(
            r#"{"type":"adopt-image-menu-state","open":true,"itemId":"cap_1","dest":"files/inline/a.png"}"#
        ),
        Some(SnapshotMenuStateMessage {
            open: true,
            item_id: "cap_1".into(),
            dest: "files/inline/a.png".into(),
        })
    );
    assert_eq!(
        parse_snapshot_menu_state_message(
            r#"{"type":"adopt-image-menu-state","open":false,"itemId":"cap_1","dest":"files/inline/a.png"}"#
        )
        .map(|m| m.open),
        Some(false)
    );
    for bad in [
        r#"{"type":"adopt-image-menu","itemId":"cap_1","dest":"files/inline/a.png"}"#,
        r#"{"type":"adopt-image","itemId":"","dest":"files/inline/a.png"}"#,
        r#"{"type":"adopt-image","itemId":"cap_1","dest":"https://example.com/a.png"}"#,
        r#"{"type":"adopt-image","itemId":"cap_1","dest":"../secret.png"}"#,
        r#"{"type":"adopt-image","itemId":"cap_1","dest":"files/../secret.png"}"#,
        r#"{"type":"adopt-image","itemId":"cap_1","dest":"files\\secret.png"}"#,
        r#"{"type":"adopt-image","itemId":"a/b","dest":"files/inline/a.png"}"#,
        r#"{"type":"adopt-image-menu-state","itemId":"cap_1","dest":"files/inline/a.png"}"#,
        r#"{"type":"adopt-image-menu-state","open":"true","itemId":"cap_1","dest":"files/inline/a.png"}"#,
        r#"{"type":"adopt-image-menu-state","open":true,"itemId":"cap_1","dest":"files/../secret.png"}"#,
    ] {
        let parsed = parse_adopt_image_message(bad).is_some()
            || parse_snapshot_menu_state_message(bad).is_some();
        assert!(!parsed, "must reject: {bad}");
    }
}

#[::core::prelude::v1::test]
fn payload_whitelists_candidates_with_state_labels_and_theme() {
    let dests = vec![
        "files/inline/a.png".to_string(),
        "files/inline/a%20b.png".to_string(),
        "files/inline/c.png".to_string(),
        "   ".to_string(),
    ];
    let statuses = HashMap::from([
        (
            "files/inline/a.png".to_string(),
            ArticleImageState::InGallery {
                id: "img_1".into(),
            },
        ),
        (
            "files/inline/a b.png".to_string(),
            ArticleImageState::InTrash {
                id: "img_2".into(),
            },
        ),
        (
            "files/inline/c.png".to_string(),
            ArticleImageState::InGalleryUnlinked {
                id: "img_3".into(),
            },
        ),
    ]);
    let payload = adopt_sync_payload("cap_1", &dests, &statuses, true);
    let value: serde_json::Value = serde_json::from_str(&payload).expect("valid JSON");
    assert_eq!(value["itemId"], "cap_1");
    assert_eq!(value["dark"], true);
    assert_eq!(value["images"]["files/inline/a.png"], "gallery");
    assert_eq!(value["images"]["files/inline/a b.png"], "trash");
    assert_eq!(value["images"]["files/inline/c.png"], "unlinked");
    assert_eq!(value["images"].as_object().map(|o| o.len()), Some(3));
    assert!(value["labels"]["add"].as_str().is_some_and(|s| !s.is_empty()));
    assert!(value["labels"]["added"].as_str().is_some_and(|s| !s.is_empty()));
    assert!(value["labels"]["unlinked"].as_str().is_some_and(|s| !s.is_empty()));
}

#[::core::prelude::v1::test]
fn adopt_script_dom_behaviour_with_node() {
    let tmp = tempfile::tempdir().unwrap();
    let script_path = tmp.path().join("adopt_image.js");
    std::fs::write(&script_path, adopt_image_js()).unwrap();
    let harness = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/js/adopt_image_dom_test.cjs");
    let output = match std::process::Command::new("node")
        .arg(&harness)
        .arg(&script_path)
        .output()
    {
        Ok(out) => out,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("skip node DOM harness: node not found");
            return;
        }
        Err(err) => panic!("failed to launch node DOM harness: {err}"),
    };
    assert!(
        output.status.success(),
        "adopt image JS DOM harness failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
