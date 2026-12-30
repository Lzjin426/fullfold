//! 快照外链注入脚本的 Node DOM 行为回归（无 node 环境时温和跳过）。

use super::*;

#[::core::prelude::v1::test]
fn snapshot_link_script_dom_behaviour_with_node() {
    let tmp = tempfile::tempdir().unwrap();
    let script_path = tmp.path().join("snapshot_links.js");
    std::fs::write(
        &script_path,
        snapshot_links_js(Some("https://example.com/post")),
    )
    .unwrap();
    let harness = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/js/snapshot_links_dom_test.cjs");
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
        "snapshot links JS DOM harness failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
#[test]
fn respond_snapshot_html_scrubs_legacy_snapshot_without_touching_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("snapshot.html");
    let raw = r#"<!doctype html><html><body><a href="https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_APP_SNAP">x</a><p>保留正文</p></body></html>"#.to_string();
    std::fs::write(&path, &raw).unwrap();
    let response = respond_snapshot_html(&path, Some("https://example.com/src"));
    let body = String::from_utf8(response.body().to_vec()).unwrap();
    assert!(!body.contains("SECRET_APP_SNAP"), "{body}");
    assert!(!body.to_lowercase().contains("xsec_token"), "{body}");
    assert!(body.contains("保留正文"), "{body}");
    assert!(body.contains(BRIDGE_MARKER), "{body}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), raw, "旧 snapshot.html 不得改写");
}

#[cfg(not(target_family = "wasm"))]
#[test]
fn sanitized_snapshot_open_path_uses_clean_temp_copy() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("snapshot.html");
    let raw = r#"<html><body>https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_APP_OPEN</body></html>"#;
    std::fs::write(&path, raw).unwrap();
    let opened = sanitized_snapshot_open_path(&path).unwrap();
    assert_ne!(opened, path);
    let cleaned = std::fs::read_to_string(&opened).unwrap();
    assert!(!cleaned.contains("SECRET_APP_OPEN"), "{cleaned}");
    assert!(cleaned.contains("https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), raw, "旧 snapshot.html 不得改写");
    let _ = std::fs::remove_file(&opened);
}

#[cfg(not(target_family = "wasm"))]
#[test]
fn sanitized_snapshot_open_path_refuses_read_failure() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("snapshot.html");
    std::fs::write(&path, [0xFFu8, 0xFE, 0x00]).unwrap();
    let result = sanitized_snapshot_open_path(&path);
    assert!(result.is_err());
    assert_eq!(std::fs::read(&path).unwrap(), [0xFF, 0xFE, 0x00]);
}

#[cfg(not(target_family = "wasm"))]
#[test]
fn sanitized_snapshot_open_path_always_uses_temp_copy_and_cleans_lifecycle() {
    cleanup_snapshot_open_copies();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("snapshot.html");
    let raw = "<html><body><p>clean snapshot</p></body></html>";
    std::fs::write(&path, raw).unwrap();
    let opened = sanitized_snapshot_open_path(&path).unwrap();
    assert_ne!(opened, path);
    assert_eq!(std::fs::read_to_string(&opened).unwrap(), raw);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), raw);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let dir_meta = std::fs::metadata(opened.parent().unwrap()).unwrap();
        assert_eq!(dir_meta.permissions().mode() & 0o777, 0o700);
        let file_meta = std::fs::metadata(&opened).unwrap();
        assert_eq!(file_meta.permissions().mode() & 0o777, 0o600);
    }
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis();
    let fresh_other = std::env::temp_dir().join(format!(
        "fullfold-snapshot-open-{}-{now_ms}/fresh-token.html",
        u32::MAX
    ));
    let _ = std::fs::create_dir_all(fresh_other.parent().unwrap());
    let _ = std::fs::write(&fresh_other, "SECRET_FRESH_OTHER");
    let stale = std::env::temp_dir().join(format!(
        "fullfold-snapshot-open-{}-{}/stale-token.html",
        u32::MAX - 1,
        now_ms.saturating_sub(20 * 60 * 1000)
    ));
    let _ = std::fs::create_dir_all(stale.parent().unwrap());
    let _ = std::fs::write(&stale, "SECRET_STALE_TOKEN");
    cleanup_snapshot_open_copies();
    assert!(!opened.exists(), "临时副本清理后不得残留");
    assert!(!stale.exists(), "启动/再次外开回收超龄陈旧副本");
    assert!(fresh_other.exists(), "不得删除其他并发实例刚创建的临时副本");
    let _ = std::fs::remove_dir_all(fresh_other.parent().unwrap());
}
