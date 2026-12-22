//! 网页剪藏携带 `videos[]` 时的自动离线下载规划回归（由 `state/video_capture.rs` 挂载）。

use fullfold_core::{
    AttachedVideoPayload, Backend, CaptureArticle, CaptureKind, CapturePayload, CaptureSource,
    Fullfold, ItemVideo,
};

use crate::state::video_capture::{capture_saved_auto_download_plan, unready_video_slot_ids};

#[::core::prelude::v1::test]
fn article_capture_videos_payload_plans_only_unready_slots_when_enabled() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("library")).unwrap();
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/post".into(),
            title: "多视频文章".into(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: "<video data-ff-id=\"v1\"></video>\n<video data-ff-id=\"v2\"></video>"
                .into(),
            text: "多视频文章".into(),
            ..Default::default()
        }),
        videos: vec![
            AttachedVideoPayload {
                id: Some("v1".into()),
                page_url: "https://example.com/post".into(),
                media_url: Some("https://video.example/v1.mp4".into()),
                platform: Some("generic".into()),
                ..Default::default()
            },
            AttachedVideoPayload {
                id: Some("v2".into()),
                page_url: "https://example.com/post".into(),
                media_url: Some("https://video.example/v2.mp4".into()),
                platform: Some("generic".into()),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    let id = report.items[0].clone();
    let item = backend.item(&id).unwrap();
    assert_eq!(item.videos.len(), 2, "文章捕获 payload.videos 必须落入 videos[]");
    let pending = unready_video_slot_ids(&item.effective_videos(), |_| false);
    assert_eq!(pending, vec!["v1".to_string(), "v2".to_string()]);
    let captured = vec![(id.clone(), pending)];
    assert!(
        capture_saved_auto_download_plan(false, &captured).is_empty(),
        "关闭设置时保持只秒存不下载"
    );
    assert_eq!(
        capture_saved_auto_download_plan(true, &captured),
        vec![
            (id.clone(), "v1".to_string()),
            (id.clone(), "v2".to_string()),
        ]
    );
    let duplicated = vec![(id.clone(), vec!["v1".into(), "v1".into(), String::new()])];
    assert_eq!(
        capture_saved_auto_download_plan(true, &duplicated),
        vec![(id.clone(), "v1".to_string())],
        "重复载荷不重复下载"
    );
}

#[::core::prelude::v1::test]
fn unready_slots_skip_ready_files_and_empty_ids() {
    let files = [
        ItemVideo {
            id: "v1".into(),
            file: Some("files/videos/v1.mp4".into()),
            ..Default::default()
        },
        ItemVideo {
            id: "v2".into(),
            file: Some("files/videos/v2.mp4".into()),
            ..Default::default()
        },
        ItemVideo {
            id: "v3".into(),
            file: None,
            ..Default::default()
        },
        ItemVideo {
            id: "v1".into(),
            file: None,
            ..Default::default()
        },
        ItemVideo::default(),
    ];
    let pending = unready_video_slot_ids(&files, |rel| rel == "files/videos/v1.mp4");
    assert_eq!(pending, vec!["v2".to_string(), "v3".to_string()]);
}

#[::core::prelude::v1::test]
fn capture_saved_message_carries_new_video_slots_and_auto_download_wiring() {
    let protocol_msgs = include_str!("../../src/bg/protocol_msgs.rs");
    let video_ops = include_str!("../../src/bg/video_ops.rs");
    let protocol = include_str!("../../src/bg/protocol.rs");
    let activity = include_str!("../../src/app/messages_activity.rs");
    let messages = include_str!("../../src/app/messages_video.rs");
    assert!(protocol_msgs.contains("videos: Vec<(ItemId, Vec<String>)>"));
    assert!(protocol.contains("SaveCapture"));
    assert!(video_ops.contains("capture_saved_pending_videos"));
    assert!(video_ops.contains("videos,"));
    assert!(activity.contains("self.auto_download_captured_videos(videos, cx)"));
    assert!(messages.contains("capture_saved_auto_download_plan"));
    assert!(messages.contains("self.video.pending_download.is_some()"));
}
