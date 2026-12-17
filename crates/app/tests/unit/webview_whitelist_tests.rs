//! B4 安全回归：独立/外部视频自定义协议只放行当前播放的单文件，兄弟敏感文件一律拒绝。

#![cfg(any(target_os = "windows", target_os = "macos"))]

use std::sync::{Arc, RwLock};

use super::{resolve_request, respond, MountedSnapshot, VideoPage};
use crate::snapshot_webview::VideoPlayerOptions;

fn test_mount(root: &std::path::Path, allowed: std::path::PathBuf) -> MountedSnapshot {
    MountedSnapshot {
        item_id: "pv-whitelist".to_string(),
        files_root: root.to_path_buf(),
        source_url: None,
        video: Some(VideoPage {
            video_id: "v0".to_string(),
            file: "clip.mp4".to_string(),
            poster: None,
            title: "隔离测试视频".to_string(),
            autoplay: true,
            resume_ms: None,
            is_gif: false,
            remote_url: None,
            attempt: 0,
        }),
        video_generation: 7,
        allowed_file: Some(allowed),
    }
}

#[test]
fn standalone_video_mount_serves_only_the_whitelisted_single_file() {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("external-folder");
    std::fs::create_dir_all(&folder).unwrap();
    let clip = folder.join("clip.mp4");
    std::fs::write(&clip, b"video-bytes").unwrap();
    std::fs::write(folder.join("secret.txt"), b"top-secret").unwrap();
    std::fs::write(folder.join("other.mp4"), b"other-video").unwrap();

    let mount = test_mount(&folder, clip.clone());
    assert!(
        resolve_request(&mount, "fullfold://localhost/pv-whitelist/clip.mp4").is_some(),
        "精确当前播放文件应放行"
    );
    for denied in [
        "fullfold://localhost/pv-whitelist/secret.txt",
        "fullfold://localhost/pv-whitelist/other.mp4",
        "fullfold://localhost/pv-whitelist/%73ecret.txt",
        "fullfold://localhost/pv-whitelist/./clip.mp4",
        "fullfold://localhost/pv-whitelist/inline/clip.mp4",
        "fullfold://localhost/other-id/clip.mp4",
    ] {
        assert!(
            resolve_request(&mount, denied).is_none(),
            "兄弟敏感文件/相对路径必须拒绝：{denied}"
        );
    }

    // 协议应答层：当前视频返回 200，兄弟敏感文件返回 403/404。
    let shared_mount = Arc::new(RwLock::new(Some(mount)));
    let options = Arc::new(RwLock::new(VideoPlayerOptions::default()));
    let request = |uri: &str| {
        wry::http::Request::builder()
            .uri(uri)
            .body(Vec::new())
            .unwrap()
    };
    for generation in [6, 7] {
        let url = format!("fullfold://localhost/pv-whitelist/__player__?v=v0&g={generation}");
        let player = respond(&shared_mount, &options, request(&url));
        assert_eq!(player.status().as_u16(), if generation == 7 { 200 } else { 404 });
    }
    let ok = respond(
        &shared_mount,
        &options,
        request("fullfold://localhost/pv-whitelist/clip.mp4"),
    );
    assert_eq!(ok.status().as_u16(), 200);
    assert_eq!(ok.body().as_ref(), b"video-bytes");
    let secret = respond(
        &shared_mount,
        &options,
        request("fullfold://localhost/pv-whitelist/secret.txt"),
    );
    assert!(
        matches!(secret.status().as_u16(), 403 | 404),
        "兄弟敏感文件必须被拒绝：{}",
        secret.status()
    );
    let sibling_video = respond(
        &shared_mount,
        &options,
        request("fullfold://localhost/pv-whitelist/other.mp4"),
    );
    assert!(
        matches!(sibling_video.status().as_u16(), 403 | 404),
        "同目录另一视频必须被拒绝：{}",
        sibling_video.status()
    );
}
