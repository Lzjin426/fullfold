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
