use crate::snapshot_webview::{
    adopt_image_js, adopt_sync_payload, parse_adopt_image_message, SnapshotAdoptMessage,
};

#[::core::prelude::v1::test]
fn injected_script_only_listens_for_context_menu_without_any_overlay_ui() {
    let js = adopt_image_js();
    assert!(js.contains("window.__ffAdopt"));
    assert!(js.contains("fullfold://localhost/"));
    assert!(js.contains("http://fullfold.localhost/"));
    assert!(js.contains("https://fullfold.localhost/"));
    assert!(js.contains("adopt-image-menu"));
    assert!(js.contains("contextmenu"));
    assert!(!js.contains("__LOCAL_PREFIXES__"));
    // 彻底去掉悬浮按钮/宿主/阴影 DOM 与悬停热区：脚本不得创建任何元素或样式。
    assert!(!js.contains("createElement"));
    assert!(!js.contains("attachShadow"));
    assert!(!js.contains("data-ff-adopt"));
    assert!(!js.contains("ff-adopt"));
    assert!(!js.contains("onmouseover"));
    assert!(!js.contains("mousemove"));
    assert!(!js.contains("mouseenter"));
}

#[::core::prelude::v1::test]
fn parser_accepts_only_local_article_context_menu_messages() {
    let raw = r#"{"type":"adopt-image-menu","itemId":"cap_1","dest":"files/inline/a.png","x":12.5,"y":34}"#;
    assert_eq!(
        parse_adopt_image_message(raw),
        Some(SnapshotAdoptMessage {
            item_id: "cap_1".into(),
            dest: "files/inline/a.png".into(),
            x: 12.5,
            y: 34.0,
        })
    );
    for bad in [
        r#"{"type":"adopt-image","itemId":"cap_1","dest":"files/inline/a.png","x":1,"y":2}"#,
        r#"{"type":"adopt-image-menu","itemId":"","dest":"files/inline/a.png","x":1,"y":2}"#,
        r#"{"type":"adopt-image-menu","itemId":"cap_1","dest":"https://example.com/a.png","x":1,"y":2}"#,
        r#"{"type":"adopt-image-menu","itemId":"cap_1","dest":"../secret.png","x":1,"y":2}"#,
        r#"{"type":"adopt-image-menu","itemId":"cap_1","dest":"files/../secret.png","x":1,"y":2}"#,
        r#"{"type":"adopt-image-menu","itemId":"cap_1","dest":"files\\secret.png","x":1,"y":2}"#,
        r#"{"type":"adopt-image-menu","itemId":"a/b","dest":"files/inline/a.png","x":1,"y":2}"#,
        r#"{"type":"adopt-image-menu","itemId":"cap_1","dest":"files/inline/a.png","x":"1","y":2}"#,
        r#"{"type":"adopt-image-menu","itemId":"cap_1","dest":"files/inline/a.png","x":1e12,"y":2}"#,
        r#"{"type":"adopt-image-menu","itemId":"cap_1","dest":"files/inline/a.png"}"#,
    ] {
        assert!(parse_adopt_image_message(bad).is_none(), "must reject: {bad}");
    }
}

#[::core::prelude::v1::test]
fn payload_whitelists_only_current_article_local_candidates() {
    let dests = vec![
        "files/inline/a.png".to_string(),
        "files/inline/a%20b.png".to_string(),
        "   ".to_string(),
    ];
    let payload = adopt_sync_payload("cap_1", &dests);
    let value: serde_json::Value = serde_json::from_str(&payload).expect("valid JSON");
    assert_eq!(value["itemId"], "cap_1");
    assert_eq!(value["images"]["files/inline/a.png"], true);
    assert_eq!(value["images"]["files/inline/a b.png"], true);
    assert_eq!(value["images"].as_object().map(|o| o.len()), Some(2));
    assert!(value.get("labels").is_none(), "快照页不再渲染任何按钮文案");
    assert!(value.get("dark").is_none());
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
