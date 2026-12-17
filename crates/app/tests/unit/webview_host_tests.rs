//! `SnapshotHost` 宿主桩契约与共享视觉参数回归。

use super::{stub, video_corner_radius, CreateJob, NativeWebView};
use std::sync::{Arc, RwLock};

#[test]
fn stub_backend_satisfies_native_webview_contract() {
    let live: &dyn NativeWebView = &stub::Live;
    assert!(live.set_rect((0.0, 0.0), (800.0, 600.0), 2.0).is_ok());
    assert!(live.set_corner_radius(Some(12)).is_ok());
    assert!(live.set_corner_radius(None).is_ok());
    assert!(live.set_visible(true).is_ok());
    assert!(live.set_visible(false).is_ok());
    assert!(live.focus_parent().is_ok());
    assert!(live.focus_webview().is_ok());
    assert!(live.load("about:blank").is_ok());
    assert!(live.capture_snapshot().is_none());
    assert!(!stub::capture_freeze_supported());

    let (links, _) = async_channel::unbounded();
    let (ipc, _) = async_channel::unbounded();
    let job = CreateJob {
        generation: 1,
        item_id: "item-1".to_string(),
        mount: Arc::new(RwLock::new(None)),
        video_options: Arc::new(RwLock::new(super::VideoPlayerOptions::default())),
        remote_failure: super::remote_media::new_remote_media_failure_slot(),
        url: "fullfold://localhost/item-1/snapshot.html".to_string(),
        origin: (0.0, 0.0),
        size: (640.0, 480.0),
        scale: 1.0,
        bg: (255, 255, 255),
        links,
        ipc,
    };
    assert!(stub::create_stub(&job).is_err());
}

#[test]
fn video_player_never_requests_native_rounding() {
    // 视频播放区统一干脆直角：Windows CreateRoundRectRgn 与 macOS CALayer
    // 圆角都不再参与，双端不会出现「圆角叠直角」。
    assert_eq!(video_corner_radius(), None);
}
