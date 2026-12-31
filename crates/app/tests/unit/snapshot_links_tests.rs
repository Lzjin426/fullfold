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

#[cfg(any(target_os = "windows", target_os = "macos"))]
#[test]
fn respond_snapshot_html_returns_recapture_notice_page_for_unparseable_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("snapshot.html");
    let clean = "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745";
    let mut encoded = String::new();
    for byte in format!("{clean}?xsec_token=SECRET_APP_SNAP_DEEP&foo=1").bytes() {
        encoded.push('%');
        for _ in 1..48 {
            encoded.push_str("25");
        }
        encoded.push_str(&format!("{byte:02X}"));
    }
    let raw = format!("<!doctype html><html><body><p>旧隐私正文</p><pre>{encoded}</pre></body></html>");
    std::fs::write(&path, &raw).unwrap();
    let response = respond_snapshot_html(&path, Some("https://example.com/src"));
    let body = String::from_utf8(response.body().to_vec()).unwrap();
    assert!(body.contains("重新剪藏"), "{body}");
    assert!(body.contains("原件仍保留"), "{body}");
    assert!(!body.contains("SECRET_APP_SNAP_DEEP"), "{body}");
    assert!(!body.contains("旧隐私正文"), "隔离页不得包含旧 snapshot 原文: {body}");
    assert!(!body.contains(BRIDGE_MARKER), "隔离页不注入快照桥");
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
fn sanitized_snapshot_open_path_quarantines_unparseable_snapshot_with_notice() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("snapshot.html");
    let clean = "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745";
    let mut encoded = String::new();
    for byte in format!("{clean}?xsec_token=SECRET_APP_OPEN_DEEP").bytes() {
        encoded.push('%');
        for _ in 1..48 {
            encoded.push_str("25");
        }
        encoded.push_str(&format!("{byte:02X}"));
    }
    let raw = format!("<html><body><p>旧正文不应外开</p><pre>{encoded}</pre></body></html>");
    std::fs::write(&path, &raw).unwrap();
    let opened = sanitized_snapshot_open_path(&path).unwrap();
    assert_ne!(opened, path);
    let page = std::fs::read_to_string(&opened).unwrap();
    assert!(page.contains("重新剪藏"), "{page}");
    assert!(page.contains("原件仍保留"), "{page}");
    assert!(!page.contains("SECRET_APP_OPEN_DEEP"), "{page}");
    assert!(!page.contains("旧正文不应外开"), "{page}");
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
    // Long-running (>10 min) other process directory with a freshly created copy must be kept.
    let active_dir = std::env::temp_dir().join(format!(
        "fullfold-snapshot-open-{}-{}",
        u32::MAX,
        now_ms.saturating_sub(60 * 60 * 1000)
    ));
    let active_file = active_dir.join("fresh-token.html");
    let _ = std::fs::create_dir_all(&active_dir);
    let _ = std::fs::write(&active_file, "SECRET_ACTIVE_LONG_PROCESS");
    let stale_dir = std::env::temp_dir().join(format!(
        "fullfold-snapshot-open-{}-{}",
        u32::MAX - 1,
        now_ms.saturating_sub(25 * 60 * 60 * 1000)
    ));
    let stale = stale_dir.join("stale-token.html");
    let _ = std::fs::create_dir_all(&stale_dir);
    let _ = std::fs::write(&stale, "SECRET_STALE_TOKEN");
    let old_time = std::time::SystemTime::now() - std::time::Duration::from_secs(25 * 60 * 60);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&stale)
        .unwrap()
        .set_modified(old_time)
        .unwrap();
    let fresh_flat = std::env::temp_dir().join(format!("fullfold-snapshot-fresh-{now_ms}.html"));
    let _ = std::fs::write(&fresh_flat, "SECRET_FRESH_FLAT");
    let stale_flat = std::env::temp_dir().join(format!("fullfold-snapshot-old-{now_ms}.html"));
    let _ = std::fs::write(&stale_flat, "SECRET_STALE_FLAT");
    std::fs::OpenOptions::new()
        .write(true)
        .open(&stale_flat)
        .unwrap()
        .set_modified(old_time)
        .unwrap();
    cleanup_snapshot_open_copies();
    assert!(!opened.exists(), "临时副本清理后不得残留");
    assert!(!stale.exists(), "启动/再次外开回收超龄陈旧副本");
    assert!(!stale_dir.exists(), "空的超龄目录应回收");
    assert!(active_file.exists(), "不得删除其他长运行实例刚创建的副本");
    assert!(active_dir.exists(), "不得删除其他长运行实例目录");
    assert!(fresh_flat.exists(), "不得删除新鲜旧式临时文件");
    assert!(!stale_flat.exists(), "应回收超龄旧式临时文件");
    let _ = std::fs::remove_file(&fresh_flat);
    let _ = std::fs::remove_dir_all(&active_dir);
}
