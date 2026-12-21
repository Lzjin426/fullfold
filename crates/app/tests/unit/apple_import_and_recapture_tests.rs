use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use fullfold_core::ImportSource;
use fullfold_core::recapture::{
    HighlightRetention, HighlightRetentionEntry, HighlightRetentionSummary, RecapturePreview,
};

use crate::bg::AppleImportItem;
use crate::bg::apple_import::{
    LiveCompanionVideo, PrepFailure, prepare_apple_photo_source_with,
    prepare_live_photo_companion_video_with,
};
use crate::platform::apple_photos::ThumbOutcome;
use crate::platform::media_probe::VideoMeta;
use crate::ui::content::is_animated_tile_ext;
use crate::ui::overlay::recapture_dialog::{recapture_change_chips, recapture_highlight_headline};

fn sample_animated_gif() -> Vec<u8> {
    let mut out = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff".to_vec();
    let frame = b"\x21\xf9\x04\x04\x0a\x00\x00\x00\x2c\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02\x44\x01\x00";
    out.extend_from_slice(frame);
    out.extend_from_slice(frame);
    out.push(b';');
    out
}

fn sample_apng() -> Vec<u8> {
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    // Minimal IHDR + acTL (2 frames, 0 plays + CRC) + IEND chunks; recognized as APNG.
    out.extend_from_slice(&13u32.to_be_bytes());
    out.extend_from_slice(b"IHDR");
    out.extend_from_slice(&[0; 13]);
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&8u32.to_be_bytes());
    out.extend_from_slice(b"acTL");
    out.extend_from_slice(&[0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0]);
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(b"IEND");
    out.extend_from_slice(&[0; 4]);
    out
}

#[test]
fn animated_gif_and_apng_originals_are_preserved_without_jpeg_transcode() {
    let gif = sample_animated_gif();
    let item = AppleImportItem {
        local_id: "A/L0/gif".into(), filename: "IMG_ANIM.GIF".into(), is_video: false,
        duration_ms: 0, width: 1, height: 1,
    };
    let transcoded = Arc::new(AtomicBool::new(false));
    let flag = transcoded.clone();
    let gif_copy = gif.clone();
    let outcome = prepare_apple_photo_source_with(
        &item,
        Arc::new(AtomicBool::new(false)),
        move |_, dest, _| {
            std::fs::write(dest, &gif_copy).expect("write gif");
            ThumbOutcome::Ready(Vec::new())
        },
        move |_, _| {
            flag.store(true, Ordering::Relaxed);
            ThumbOutcome::Failed("should not transcode gif".into())
        },
    )
    .expect("gif should preserve bytes");
    assert!(!transcoded.load(Ordering::Relaxed));
    match outcome {
        ImportSource::Bytes { bytes, filename } => {
            assert_eq!(bytes, gif);
            assert_eq!(filename, "IMG_ANIM.gif");
        }
        _ => panic!("expected bytes"),
    }

    let apng = sample_apng();
    let apng_item = AppleImportItem {
        local_id: "A/L0/apng".into(), filename: "STICKER.APNG".into(), is_video: false,
        duration_ms: 0, width: 1, height: 1,
    };
    let apng_copy = apng.clone();
    let apng_outcome = prepare_apple_photo_source_with(
        &apng_item,
        Arc::new(AtomicBool::new(false)),
        move |_, dest, _| {
            std::fs::write(dest, &apng_copy).expect("write apng");
            ThumbOutcome::Ready(Vec::new())
        },
        |_, _| ThumbOutcome::Failed("should not transcode apng".into()),
    )
    .expect("apng should preserve bytes");
    match apng_outcome {
        ImportSource::Bytes { bytes, filename } => {
            assert_eq!(bytes, apng);
            assert_eq!(filename, "STICKER.png");
        }
        _ => panic!("expected bytes"),
    }
}

#[test]
fn live_photo_companion_video_imports_mov_and_degrades_gracefully() {
    let item = AppleImportItem {
        local_id: "A/L0/live-1".into(), filename: "IMG_8899.HEIC".into(), is_video: false,
        duration_ms: 0, width: 4032, height: 3024,
    };
    let prepared = prepare_live_photo_companion_video_with(
        &item,
        Arc::new(AtomicBool::new(false)),
        |_, dest, _| {
            std::fs::write(dest, b"fake-mov-data").expect("write mov");
            ThumbOutcome::Ready(Vec::new())
        },
        |_| {
            Some(VideoMeta {
                duration_ms: 2400,
                width: 1440,
                height: 1080,
            })
        },
        |_, _| Some(vec![0xFF, 0xD8, 0xFF, 0xD9]),
    )
    .expect("live photo companion should succeed");
    let (source, tmp_dir) = match prepared {
        LiveCompanionVideo::Ready(source, tmp_dir) => (source, tmp_dir),
        LiveCompanionVideo::Unavailable(reason) => panic!("companion should be ready: {reason}"),
    };
    match source {
        ImportSource::LocalVideo {
            filename,
            duration_ms,
            width,
            height,
            poster,
            ..
        } => {
            assert_eq!(filename, "IMG_8899.mov");
            assert_eq!(duration_ms, 2400);
            assert_eq!((width, height), (1440, 1080));
            assert!(poster.is_some());
        }
        _ => panic!("expected LocalVideo"),
    }
    let _ = std::fs::remove_dir_all(tmp_dir);

    // CloudOnly keeps the still photo import possible but surfaces an explicit retryable reason.
    let cloud = prepare_live_photo_companion_video_with(
        &item,
        Arc::new(AtomicBool::new(false)),
        |_, _, _| ThumbOutcome::CloudOnly,
        |_| None,
        |_, _| None,
    )
    .expect("cloud only should return an explicit unavailable result");
    match cloud {
        LiveCompanionVideo::Unavailable(reason) => {
            assert!(reason.contains("iCloud"), "reason={reason}");
        }
        LiveCompanionVideo::Ready(..) => panic!("cloud-only companion must not be ready"),
    }

    // Failed export also reports the underlying reason instead of silently succeeding.
    let failed = prepare_live_photo_companion_video_with(
        &item,
        Arc::new(AtomicBool::new(false)),
        |_, _, _| ThumbOutcome::Failed("照片库读取被拒绝".into()),
        |_| None,
        |_, _| None,
    )
    .expect("failed companion should return an unavailable result");
    match failed {
        LiveCompanionVideo::Unavailable(reason) => {
            assert_eq!(reason, "照片库读取被拒绝");
        }
        LiveCompanionVideo::Ready(..) => panic!("failed companion must not be ready"),
    }

    // Canceled returns Err(PrepFailure::Canceled).
    let canceled = prepare_live_photo_companion_video_with(
        &item,
        Arc::new(AtomicBool::new(false)),
        |_, _, _| ThumbOutcome::Canceled,
        |_| None,
        |_, _| None,
    );
    assert!(matches!(canceled, Err(PrepFailure::Canceled)));
}

#[test]
fn live_photo_companion_over_24mb_reports_unavailable_before_import() {
    let item = AppleImportItem {
        local_id: "A/L0/live-huge".into(),
        filename: "IMG_HUGE.HEIC".into(),
        is_video: false,
        duration_ms: 0,
        width: 4032,
        height: 3024,
    };
    let prepared = prepare_live_photo_companion_video_with(
        &item,
        Arc::new(AtomicBool::new(false)),
        |_, dest, _| {
            let file = std::fs::File::create(dest).expect("create oversized mov");
            file.set_len(fullfold_core::MAX_LIVE_VIDEO_BYTES + 1)
                .expect("size oversized mov");
            ThumbOutcome::Ready(Vec::new())
        },
        |_| Some(VideoMeta { duration_ms: 1000, width: 1920, height: 1080 }),
        |_, _| None,
    )
    .expect("oversized companion returns explicit unavailable instead of error");
    match prepared {
        LiveCompanionVideo::Unavailable(reason) => {
            assert!(
                reason.contains("上限") && reason.contains("24MB"),
                "reason={reason}"
            );
        }
        LiveCompanionVideo::Ready(..) => panic!("超限伴生视频不得作为 Ready 交给导入"),
    }
}

#[test]
fn recapture_dialog_summaries_and_animated_tile_ext_work() {
    let preview = RecapturePreview {
        content_changed: true,
        title_changed: true,
        old_chars: 100,
        new_chars: 138,
        highlights: HighlightRetentionSummary {
            total: 3,
            exact_preserved: 2,
            normalized_preserved: 0,
            detached: 1,
            entries: vec![HighlightRetentionEntry {
                highlight_id: "hl_1".into(),
                quote: "已改写段落".into(),
                has_note: true,
                status: HighlightRetention::Detached,
            }],
        },
        ..Default::default()
    };
    let chips = recapture_change_chips(&preview);
    assert!(chips.iter().any(|c| c.contains("+38 字")));
    assert!(chips.iter().any(|c| c == "标题更新"));
    let (headline, all_ok) = recapture_highlight_headline(&preview);
    assert!(!all_ok);
    assert!(headline.contains("2 条原位保留") && headline.contains("1 条转为独立批注"));

    assert!(is_animated_tile_ext("gif"));
    assert!(is_animated_tile_ext("GIF"));
    assert!(is_animated_tile_ext("apng"));
    assert!(!is_animated_tile_ext("jpg"));
}
