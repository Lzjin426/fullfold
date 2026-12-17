use std::collections::HashMap;

use crate::api::ArticleImageState;
use crate::snapshot_webview::{
    adopt_image_js, adopt_sync_payload, parse_adopt_image_message, SnapshotAdoptMessage,
};

#[::core::prelude::v1::test]
fn injected_script_exposes_sync_and_only_local_prefixes() {
    let js = adopt_image_js();
    assert!(js.contains("window.__ffAdopt"));
    assert!(js.contains("fullfold://localhost/"));
    assert!(js.contains("http://fullfold.localhost/"));
    assert!(js.contains("https://fullfold.localhost/"));
    assert!(js.contains("adopt-image"));
    assert!(js.contains("data-ff-adopt-ui"));
    assert!(!js.contains("__LOCAL_PREFIXES__"));
}

#[::core::prelude::v1::test]
fn parser_accepts_only_local_article_adopt_messages() {
    let raw = r#"{"type":"adopt-image","itemId":"cap_1","dest":"files/inline/a.png"}"#;
    assert_eq!(
        parse_adopt_image_message(raw),
        Some(SnapshotAdoptMessage {
            item_id: "cap_1".into(),
            dest: "files/inline/a.png".into(),
        })
    );
    for bad in [
        r#"{"type":"image-preview","itemId":"cap_1","dest":"files/inline/a.png"}"#,
        r#"{"type":"adopt-image","itemId":"","dest":"files/inline/a.png"}"#,
        r#"{"type":"adopt-image","itemId":"cap_1","dest":"https://example.com/a.png"}"#,
        r#"{"type":"adopt-image","itemId":"cap_1","dest":"../secret.png"}"#,
        r#"{"type":"adopt-image","itemId":"cap_1","dest":"files/../secret.png"}"#,
        r#"{"type":"adopt-image","itemId":"cap_1","dest":"files\\secret.png"}"#,
        r#"{"type":"adopt-image","itemId":"a/b","dest":"files/inline/a.png"}"#,
    ] {
        assert!(parse_adopt_image_message(bad).is_none(), "must reject: {bad}");
    }
}

#[::core::prelude::v1::test]
fn payload_maps_all_states_and_keeps_item_boundary() {
    let statuses = HashMap::from([
        ("files/inline/a.png".to_string(), ArticleImageState::Available),
        (
            "files/inline/b.png".to_string(),
            ArticleImageState::InGallery { id: "img_1".into() },
        ),
        (
            "files/inline/c.png".to_string(),
            ArticleImageState::InTrash { id: "img_2".into() },
        ),
        (
            "files/inline/d.png".to_string(),
            ArticleImageState::Unusable {
                reason: "missing".into(),
            },
        ),
    ]);
    let payload = adopt_sync_payload("cap_1", &statuses, true);
    let value: serde_json::Value = serde_json::from_str(&payload).expect("valid JSON");
    assert_eq!(value["itemId"], "cap_1");
    assert_eq!(value["dark"], true);
    assert_eq!(value["images"]["files/inline/a.png"], "available");
    assert_eq!(value["images"]["files/inline/b.png"], "gallery");
    assert_eq!(value["images"]["files/inline/c.png"], "trash");
    assert_eq!(value["images"]["files/inline/d.png"], "unusable");
    assert!(
        value["labels"]["add"].as_str().is_some_and(|s| !s.is_empty()),
        "add label must be present"
    );
    assert!(value["labels"]["added"].as_str().is_some_and(|s| !s.is_empty()));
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
