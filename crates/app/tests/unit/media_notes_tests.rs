//! 媒体标注状态/几何/时间辅助与视频 IPC 状态回归（纯逻辑，不开窗、不碰真实库）。

use super::*;
use fullfold_core::media_notes::{clean_note_text, normalize_image_notes, normalize_video_notes};
use fullfold_core::{Backend, Filter, ImageNote, Patch, Sort, VideoNote};

#[::core::prelude::v1::test]
fn draft_targets_are_isolated_and_state_resets_cleanly() {
    let img_a = MediaNoteTarget::image("cap_a");
    let img_b = MediaNoteTarget::image("cap_b");
    let vid_a0 = MediaNoteTarget::video("cap_a", " ");
    let vid_a1 = MediaNoteTarget::video("cap_a", "v1");
    assert_eq!(vid_a0, MediaNoteTarget::video("cap_a", "v0"));
    assert_ne!(vid_a0, vid_a1);
    assert_ne!(img_a, vid_a0);
    assert_eq!(vid_a1.video_id(), Some("v1"));
    assert_eq!(img_a.video_id(), None);

    let mut st = MediaNotesState::new();
    st.drafts.insert(img_a.clone(), NoteDraft::new_image(0.2, 0.4, 1));
    st.drafts.insert(img_b.clone(), NoteDraft::new_image(0.8, 0.6, 2));
    st.drafts.insert(vid_a0.clone(), NoteDraft::new_video(1_200, 3));
    assert_eq!(st.draft_for(&img_a).unwrap().x, 0.2);
    assert_eq!(st.draft_for(&img_b).unwrap().y, 0.6);
    assert_eq!(st.draft_for(&vid_a0).unwrap().at_ms, 1_200);
    assert!(st.draft_for(&vid_a1).is_none());

    assert!(st.remove_draft(&img_a).is_some());
    assert!(st.draft_for(&img_a).is_none());
    assert_eq!(st.drafts.len(), 2, "只删除指定目标草稿，不串其他条目/视频");

    st.panel_target = Some(img_b.clone());
    assert!(st.panel_open_for(&img_b));
    assert!(!st.panel_open_for(&vid_a0));
    st.set_selected(&img_b, Some("n1".into()));
    assert_eq!(st.selected_note_id(&img_b), Some("n1"));
    assert_eq!(st.selected_note_id(&img_a), None);

    st.update_clock(&img_a, |clock| clock.current_ms = 99);
    assert!(st.video_clocks.is_empty(), "图片目标不建立视频时钟");
    st.update_clock(&vid_a0, |clock| {
        clock.current_ms = 1_500;
        clock.playing = true;
    });
    st.update_clock(&vid_a1, |clock| clock.current_ms = 42);
    assert_eq!(st.clock(&vid_a0).current_ms, 1_500);
    assert!(st.clock(&vid_a0).playing);
    assert_eq!(st.clock(&vid_a1).current_ms, 42);
    assert_eq!(st.clock(&vid_a1).playing, false, "不同视频槽位时钟互不串");

    let first = st.next_request_id();
    assert_eq!(st.next_request_id(), first + 1);
    let next_before_reset = st.next_request_id;
    st.reset_for_library();
    assert!(st.drafts.is_empty());
    assert!(st.video_clocks.is_empty());
    assert!(st.pending_ops.is_empty());
    assert!(st.panel_target.is_none());
    assert_eq!(st.library_generation, 1, "换库递增资料库代次");
    assert_eq!(st.next_request_id, next_before_reset, "请求号跨库保持单调");
}

#[::core::prelude::v1::test]
fn image_point_and_pins_follow_zoom_and_pan_without_drift() {
    let canvas = ViewerRect::new(0.0, 0.0, 400.0, 300.0);
    let rect = ViewerRect::new(-50.0, 20.0, 800.0, 600.0);
    let point = image_note_point((350.0, 320.0), rect).unwrap();
    assert!((point.0 - 0.5).abs() < 1e-6);
    assert!((point.1 - 0.5).abs() < 1e-6);
    assert_eq!(pin_local_position(rect, canvas, point.0, point.1), (350.0, 320.0));

    // 不同缩放/平移下，同一归一化坐标始终落在原图对应位置。
    let rect2 = ViewerRect::new(10.0, 30.0, 160.0, 120.0);
    let local = pin_local_position(rect2, canvas, point.0, point.1);
    assert!((local.0 - (10.0 + 80.0)).abs() < 1e-5);
    assert!((local.1 - (30.0 + 60.0)).abs() < 1e-5);
    // 点在图外/非有限值返回 None；贴边夹到 0.01..0.99。
    assert_eq!(image_note_point((-60.0, 320.0), rect), None);
    assert_eq!(image_note_point((f32::NAN, 320.0), rect), None);
    assert_eq!(image_note_point((-50.0, 620.0), rect), Some((0.01, 0.99)));
    assert_eq!(image_note_point((750.0, 20.0), rect), Some((0.99, 0.01)));
}

#[::core::prelude::v1::test]
fn editor_placement_respects_edges_and_layout() {
    let view = ViewerRect::new(10.0, 20.0, 500.0, 360.0);
    let (x, y) = place_note_editor((30.0, 40.0), (275.0, 140.0), view, false);
    assert_eq!((x, y), (45.0, 30.0), "顶部越界时钳到安全边距，右侧仍按锚点偏移");
    let (x, y) = place_note_editor((480.0, 350.0), (275.0, 140.0), view, false);
    assert_eq!(x, 480.0 - 275.0 - 15.0);
    assert_eq!(y, 20.0 + 360.0 - 140.0 - 12.0);
    let (x, y) = place_note_editor((30.0, 40.0), (275.0, 140.0), view, true);
    assert_eq!(x, 20.0);
    assert_eq!(y, 30.0);
    let narrow = ViewerRect::new(0.0, 0.0, 120.0, 100.0);
    let (x, y) = place_note_editor((50.0, 50.0), (200.0, 140.0), narrow, false);
    assert_eq!((x, y), (10.0, 10.0));
}

#[::core::prelude::v1::test]
fn timestamps_ratios_and_notes_filter_are_total_and_sorted() {
    assert_eq!(format_note_timestamp(0), "0:00.0");
    assert_eq!(format_note_timestamp(99), "0:00.0");
    assert_eq!(format_note_timestamp(999), "0:00.9");
    assert_eq!(format_note_timestamp(1_999), "0:01.9");
    assert_eq!(format_note_timestamp(3_250), "0:03.2");
    assert_eq!(format_note_timestamp(60_000), "1:00.0");
    assert_eq!(format_note_timestamp(3_600_000), "60:00.0");
    assert_eq!(format_note_duration(999), "0:00");
    assert_eq!(format_note_duration(5_055), "0:05");
    assert_eq!(format_note_duration(65_999), "1:05");
    assert_eq!(video_progress_ratio(0, 5_000), 0.0);
    assert_eq!(video_progress_ratio(7_500, 5_000), 1.0);
    assert_eq!(video_progress_ratio(500, 0), 0.0);
    assert_eq!(rail_x_to_ms(-10.0, 100.0, 5_000), 0);
    assert_eq!(rail_x_to_ms(120.0, 100.0, 5_000), 5_000);
    assert_eq!(rail_x_to_ms(50.0, 0.0, 5_000), 0);
    assert_eq!(rail_x_to_ms(50.0, 100.0, 0), 0);

    let notes = vec![
        VideoNote { id: "b".into(), video_id: "".into(), at_ms: 4_000, text: "后".into(), ..Default::default() },
        VideoNote { id: "x".into(), video_id: "v1".into(), at_ms: 10, text: "另一段".into(), ..Default::default() },
        VideoNote { id: "a".into(), video_id: "v0".into(), at_ms: 500, text: "先".into(), ..Default::default() },
        VideoNote { id: "a".into(), video_id: "v0".into(), at_ms: 900, text: "重号".into(), ..Default::default() },
    ];
    let v0 = notes_for_video(&notes, "v0");
    assert_eq!(v0.len(), 3);
    assert_eq!(v0[0].text, "先");
    assert_eq!(v0[1].text, "重号");
    assert_eq!(v0[2].text, "后");
    assert_eq!(v0[2].video_id, "", "旧数据空 video_id 原样保留，不静默改写");
    assert_eq!(v0[1].id, "a", "读取历史重复 ID 原样保留，不静默改号");
    assert_eq!(notes_for_video(&notes, "v1").len(), 1);
    assert!(normalize_video_notes(&notes).iter().any(|n| n.video_id == "v1"));
    assert_eq!(clean_note_text("  "), "");
    assert!(normalize_image_notes(&[]).is_empty());
}

#[::core::prelude::v1::test]
fn video_state_ipc_and_player_commands_are_wired() {
    use crate::platform::webview::{VideoIpcEvent, VideoPage, VideoPlayerOptions};
    assert_eq!(
        crate::platform::webview::parse_video_ipc_message(
            r#"{"type":"video-state","video_id":"v1","playing":true}"#
        ),
        Some(VideoIpcEvent::State {
            video_id: "v1".into(),
            playing: true,
        })
    );
    assert_eq!(
        crate::platform::webview::parse_video_ipc_message(
            r#"{"type":"video-state","video_id":"../bad","playing":false}"#
        ),
        None
    );
    assert_eq!(
        crate::platform::webview::parse_video_ipc_message(
            r#"{"type":"video-state","video_id":"v1"}"#
        ),
        None
    );
    let html = crate::platform::webview::video_player::render_player_html(
        &VideoPage {
            video_id: "v1".into(),
            file: "videos/v1.mp4".into(),
            poster: None,
            title: "示例".into(),
            autoplay: false,
            resume_ms: None,
            is_gif: false,
            native_controls: true,
        },
        &VideoPlayerOptions::default(),
        7,
        true,
    );
    assert_eq!(
        crate::platform::webview::parse_video_ipc_message(
            r#"{"type":"video-paused","video_id":"v1","capture_id":9,"sec":0}"#
        ),
        Some(VideoIpcEvent::Paused {
            video_id: "v1".into(),
            capture_id: 9,
            sec: 0.0,
        }),
        "真实零点暂停 ACK 必须合法"
    );
    assert_eq!(
        crate::platform::webview::parse_video_ipc_message(
            r#"{"type":"video-paused","video_id":"v1","capture_id":0,"sec":1}"#
        ),
        None
    );
    assert_eq!(
        crate::platform::webview::parse_video_ipc_message(
            r#"{"type":"video-paused","video_id":"v1","capture_id":3,"sec":-1}"#
        ),
        None
    );
    for expected in [
        "video-state",
        "postState",
        "seekms:",
        "pausecap:",
        "video-paused",
        "postPauseCapture(id)",
        "v.addEventListener('play'",
        "v.addEventListener('pause'",
        // 页内 `#ffnote` 浮层：命令通道、权威回填与旧 IPC 并存。
        "id=\"ffnote\"",
        "overlay:1",
        "overlay:0",
        "overlay:add",
        "__ffNoteSync",
        "__ffNoteResult",
        "video-note-add",
        "video-note-update",
        "video-note-delete",
        "video-note-close",
        "video-note-editing",
        "backdrop-filter",
    ] {
        assert!(html.contains(expected), "播放页应包含 {expected}");
    }
    assert!(
        !html.contains("maxlength"),
        "页内标注浮层不得用 HTML maxlength 静默截断"
    );
    assert_eq!(
        crate::platform::webview::parse_video_ipc_message(
            r#"{"type":"video-note-add","video_id":"v1","op_id":"op1","at_ms":1200,"text":"这一刻"}"#
        ),
        Some(VideoIpcEvent::NoteAdd {
            video_id: "v1".into(),
            op_id: "op1".into(),
            at_ms: 1200,
            text: "这一刻".into(),
        })
    );
    assert_eq!(
        crate::platform::webview::parse_video_ipc_message(
            r#"{"type":"video-note-add","video_id":"v1","op_id":"bad id","at_ms":1200,"text":"x"}"#
        ),
        None
    );
    for forbidden in ["pointerdown", "addEventListener('click'", "controls=false"] {
        assert!(!html.contains(forbidden), "不得破坏原生控件语义：{forbidden}");
    }
}

#[::core::prelude::v1::test]
fn quicklook_host_timeline_hides_native_controls_only_in_gallery_quicklook() {
    use crate::platform::webview::{VideoPage, VideoPlayerOptions};
    use crate::state::media_notes::quicklook_host_timeline_branch;

    // 仅主图库 · 快看 · 可编辑时间点笔记目标 · 支持内嵌视频时由宿主笔记条接管。
    assert!(quicklook_host_timeline_branch(
        true,
        false,
        Some(crate::PreviewMode::QuickLook),
        Some(crate::PreviewSource::Gallery),
        true,
        true,
    ));
    for (supported, closing, mode, source, has_target, current) in [
        (false, false, Some(crate::PreviewMode::QuickLook), Some(crate::PreviewSource::Gallery), true, true),
        (true, true, Some(crate::PreviewMode::QuickLook), Some(crate::PreviewSource::Gallery), true, true),
        (true, false, Some(crate::PreviewMode::Detail), Some(crate::PreviewSource::Gallery), true, true),
        (true, false, Some(crate::PreviewMode::QuickLook), Some(crate::PreviewSource::Quiet), true, true),
        (true, false, Some(crate::PreviewMode::QuickLook), Some(crate::PreviewSource::Gallery), false, true),
        (true, false, Some(crate::PreviewMode::QuickLook), Some(crate::PreviewSource::Gallery), true, false),
        (true, false, None, None, false, false),
    ] {
        assert!(
            !quicklook_host_timeline_branch(supported, closing, mode, source, has_target, current),
            "非主图库快看可编辑分支必须保留原生 controls"
        );
    }

    // 宿主时间轴分支：不输出原生 controls，也不新增自绘按钮/点击拖动接口；既有命令与 IPC 全部保留。
    let host_page = VideoPage {
        video_id: "v0".into(),
        file: "original.mp4".into(),
        poster: None,
        title: "快看视频".into(),
        autoplay: true,
        resume_ms: Some(1_250),
        is_gif: false,
        native_controls: false,
    };
    let html = crate::platform::webview::video_player::render_player_html(
        &host_page,
        &VideoPlayerOptions::default(),
        3,
        false,
    );
    assert!(
        html.contains("<video id=\"v\" playsinline"),
        "快看分支必须省略原生 controls"
    );
    let video_tag = html
        .split_once("<video ")
        .and_then(|(_, rest)| rest.split_once('>'))
        .map(|(tag, _)| tag)
        .expect("播放页应含 <video> 标签");
    assert!(
        !video_tag.contains("controls"),
        "快看分支不得残留原生 controls 属性"
    );
    assert!(!html.contains("controls=false"), "不得用脚本禁用 controls 属性");
    assert!(!html.contains("v.controls"), "不得由脚本改写 controls 属性");
    assert!(html.contains("autoplay") && html.contains("resumeSec=1.250"));
    // `#ffnote` 浮层在宿主时间轴分支同样存在（默认隐藏，不改原生 controls 契约）。
    assert!(
        html.contains("id=\"ffnote\"") && html.contains("overlay:1"),
        "快看宿主时间轴页应保留页内标注浮层入口"
    );
    for expected in [
        "video-ready",
        "video-state",
        "video-progress",
        "video-meta",
        "video-paused",
        "__ffVideoCmd",
        "togglePlay()",
        "seekms:",
        "pausecap:",
        "v.addEventListener('play'",
        "v.addEventListener('pause'",
        "v.addEventListener('seeked'",
    ] {
        assert!(
            html.contains(expected),
            "宿主时间轴分支应保留既有播放/seek/笔记入口：{expected}"
        );
    }
    for forbidden in [
        "addEventListener('click'",
        "pointerdown",
        "pointermove",
        "setPointerCapture",
        "<button",
        "type=\"range\"",
    ] {
        assert!(
            !html.contains(forbidden),
            "不得扩展键鼠接口或自绘控制条：{forbidden}"
        );
    }

    // 同一页面规格在原生控件分支（如详情/外部/Apple/文章原位）仍输出 controls。
    let mut native_page = host_page.clone();
    native_page.native_controls = true;
    let native_html = crate::platform::webview::video_player::render_player_html(
        &native_page,
        &VideoPlayerOptions::default(),
        3,
        false,
    );
    assert!(native_html.contains("<video id=\"v\" controls playsinline"));
    assert!(!native_html.contains("controls=false"));
}

#[::core::prelude::v1::test]
fn fake_backend_patch_validates_media_notes_without_touching_other_fields() {
    let backend = crate::fake::FakeBackend::new_seeded(3);
    let page = backend
        .query(&Filter::default(), Sort::AddedDesc, 0, 1)
        .unwrap();
    let id = page.items[0].id.clone();
    let before = backend.item(&id).unwrap();
    let updated = backend
        .patch(
            &id,
            &Patch {
                image_notes: Some(vec![
                    ImageNote {
                        id: "i1".into(),
                        x: 2.0,
                        y: -1.0,
                        text: "  假库标注  ".into(),
                        created_at: 10,
                        updated_at: 0,
                    },
                    ImageNote {
                        id: "i2".into(),
                        x: 0.4,
                        y: 0.6,
                        text: "第二条".into(),
                        ..Default::default()
                    },
                ]),
                video_notes: Some(vec![
                    VideoNote {
                        id: "v2".into(),
                        video_id: "".into(),
                        at_ms: 2_000,
                        text: "稍后".into(),
                        ..Default::default()
                    },
                    VideoNote {
                        id: "v1".into(),
                        video_id: "v0".into(),
                        at_ms: 500,
                        text: "先".into(),
                        ..Default::default()
                    },
                ]),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(updated.title, before.title);
    assert_eq!(updated.tags, before.tags);
    assert_eq!(updated.highlights, before.highlights);
    assert_eq!(updated.image_notes.len(), 2);
    assert_eq!(updated.image_notes[0].text, "假库标注");
    assert_eq!((updated.image_notes[0].x, updated.image_notes[0].y), (0.99, 0.01));
    assert_eq!(updated.video_notes.len(), 2);
    assert_eq!(updated.video_notes[0].text, "先");
    assert_eq!(updated.video_notes[1].video_id, "v0");
    // 空白/超限新输入与无关字段一起提交时整个补丁失败，原记录不动。
    let rejected = backend.patch(
        &id,
        &Patch {
            favorite: Some(!before.favorite),
            image_notes: Some(vec![ImageNote {
                id: "bad".into(),
                x: 0.5,
                y: 0.5,
                text: "  ".into(),
                ..Default::default()
            }]),
            ..Default::default()
        },
    );
    assert!(rejected.is_err());
    assert_eq!(backend.item(&id).unwrap().favorite, before.favorite);
    assert_eq!(backend.item(&id).unwrap().image_notes, updated.image_notes);
    assert_eq!(backend.item(&id).unwrap().video_notes, updated.video_notes);
}


#[::core::prelude::v1::test]
fn video_pause_capture_js_acknowledges_zero_and_paused_with_node() {
    let page = crate::platform::webview::VideoPage {
        video_id: "v1".into(),
        file: "videos/v1.mp4".into(),
        poster: None,
        title: "示例".into(),
        autoplay: false,
        resume_ms: None,
        is_gif: false,
        native_controls: true,
    };
    let html = crate::platform::webview::video_player::render_player_html(
        &page,
        &crate::platform::webview::VideoPlayerOptions::default(),
        7,
        true,
    );
    let script = html
        .split_once("<script>")
        .and_then(|(_, rest)| rest.split_once("</script>"))
        .map(|(body, _)| body)
        .expect("播放页应含内联脚本");
    let tmp = tempfile::tempdir().unwrap();
    let script_path = tmp.path().join("video_player.js");
    std::fs::write(&script_path, script).unwrap();
    let harness = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/js/video_pause_capture_test.cjs");
    let output = match std::process::Command::new("node")
        .arg(&harness)
        .arg(&script_path)
        .output()
    {
        Ok(out) => out,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("skip node video pause-capture harness: node not found");
            return;
        }
        Err(err) => panic!("failed to launch node video harness: {err}"),
    };
    assert!(
        output.status.success(),
        "video pause-capture JS harness failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}


#[::core::prelude::v1::test]
fn media_notes_panel_geometry_reserves_top_safe_band() {
    use crate::ui::image_viewer::ViewerRect;
    use crate::ui::media_notes_panel::{MEDIA_NOTES_PANEL_TOP_SAFE, media_notes_panel_rect};

    let area = ViewerRect::new(0.0, 0.0, 1280.0, 800.0);
    let panel = media_notes_panel_rect(1280.0, 800.0, area, true);
    assert!(
        panel.y >= area.y + MEDIA_NOTES_PANEL_TOP_SAFE,
        "右侧标注面板必须避开顶部关闭键/角落按钮安全带"
    );
    assert!(panel.x + panel.w <= 1280.0 - 8.0);
    assert!(panel.y + panel.h <= 800.0 - 12.0);

    let small = media_notes_panel_rect(420.0, 300.0, ViewerRect::new(0.0, 0.0, 420.0, 300.0), true);
    assert!(small.w >= 180.0 && small.h >= 120.0);
    assert!(small.y >= 60.0, "小视口下仍优先避让顶部安全带");
    assert!(small.y + small.h <= 300.0);
}
