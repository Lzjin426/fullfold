//! Apple / iCloud 照片只读源与图库视频播放的单元回归。

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;

use fullfold_core::apple_photos::{
    self, ApplePhotoAsset, ApplePhotosView, PermissionPlan, PhotoPermission,
};
use fullfold_core::config::settings::{
    parse_settings_json, ExternalRepoKind, APPLE_PHOTOS_REPO_PATH,
};
use fullfold_core::quiet_gallery::{QuietGallery, QuietImage};

use crate::platform::apple_photos::{
    align_import_filename_with_bytes, asset_count_if_readable, source_local_id, CLOUD_ONLY_ERROR,
};
use crate::state::quiet::{ApplePhotosState, QuietEntry, QuietState};
use crate::state::video::{StandaloneVideo, VideoState};
use crate::ui::quiet_gallery_view::{QuietGalleryPhase, QuietThumbCache};

fn quiet_state_for_test() -> QuietState {
    QuietState {
        phase: QuietGalleryPhase::Hidden,
        root: None,
        pending: false,
        repos: Vec::new(),
        repo_counts: HashMap::new(),
        count_scans_inflight: HashSet::new(),
        loaded_repo: None,
        scan_generation: 0,
        flat: Rc::new(Vec::new()),
        repo_picker: None,
        obsidian_picker: None,
        scan_ms: 0,
        cache_used: false,
        scan_cancel: None,
        cancel_auto: false,
        scan_progress: None,
        owners: Rc::new(HashMap::new()),
        memory: HashMap::new(),
        pending_scroll_y: None,
        epoch: 0,
        layout_key: (0, 0, 0, 0),
        masonry: Rc::new(Vec::new()),
        bands: Rc::new(Vec::new()),
        rows: Rc::new(Vec::new()),
        sizes: Rc::new(Vec::new()),
        scroll: crate::VirtualListScrollHandle::new(),
        thumbs: QuietThumbCache::new(),
        selection: Vec::new(),
        anchor_rel: None,
        hovered: None,
        marquee: None,
        marquee_anchor: None,
        apple: ApplePhotosState::default(),
    }
}

#[test]
fn apple_photos_repo_kind_serializes_and_normalizes_sentinel_path() {
    let parsed = parse_settings_json(
        r#"{"quiet_repos":[{"name":"Apple / iCloud 照片","path":"/tmp/ignored","kind":"apple-photos"}]}"#,
    );
    assert_eq!(parsed.quiet_repos.len(), 1);
    assert_eq!(parsed.quiet_repos[0].kind, ExternalRepoKind::ApplePhotos);
    assert_eq!(parsed.quiet_repos[0].path, APPLE_PHOTOS_REPO_PATH);
    assert_eq!(ExternalRepoKind::ApplePhotos.as_str(), "apple-photos");
    assert_eq!(
        ExternalRepoKind::from_wire("icloud-photos"),
        ExternalRepoKind::ApplePhotos
    );
    // 旧配置没有 kind 仍然按 Quiet 兼容读取。
    let old = parse_settings_json(r#"{"quiet_repos":[{"name":"Quiet","path":"/tmp/q"}]}"#);
    assert_eq!(old.quiet_repos[0].kind, ExternalRepoKind::Quiet);
}

#[test]
fn apple_all_and_favorites_views_switch_and_count_from_full_gallery() {
    let assets = vec![
        ApplePhotoAsset {
            local_id: "A/L0/001".into(),
            filename: "IMG_0001.HEIC".into(),
            width: 4032,
            height: 3024,
            duration_ms: 0,
            is_video: false,
            is_favorite: true,
            created_ms: 2_000,
            bytes: 0,
        },
        ApplePhotoAsset {
            local_id: "A/L0/002".into(),
            filename: "IMG_0002.MOV".into(),
            width: 1920,
            height: 1080,
            duration_ms: 12_000,
            is_video: true,
            is_favorite: false,
            created_ms: 1_000,
            bytes: 0,
        },
    ];
    let gallery = apple_photos::gallery_from_assets(assets);
    assert_eq!(apple_photos::view_counts(&gallery.uncategorized), (2, 1));

    let mut state = quiet_state_for_test();
    state.apple.active = true;
    state.root = Some(PathBuf::from(APPLE_PHOTOS_REPO_PATH));
    state.show_cached_gallery(
        "apple-repo",
        PathBuf::from(APPLE_PHOTOS_REPO_PATH),
        gallery.clone(),
    );
    assert_eq!(state.flat.len(), 2);
    assert_eq!(state.apple_view_counts(), (2, 1));
    assert!(state.flat[0].favorite);

    assert!(state.set_apple_view(ApplePhotosView::Favorites));
    assert_eq!(state.apple.view, ApplePhotosView::Favorites);
    assert_eq!(state.flat.len(), 1);
    assert_eq!(state.flat[0].source_id, "A/L0/001");
    // 切回全部照片：完整列表与真实计数恢复。
    assert!(state.set_apple_view(ApplePhotosView::All));
    assert_eq!(state.flat.len(), 2);

    // Apple 视频条目保留视频标记、时长与收藏属性，并带可复现的合成缩略图键。
    let video = state
        .flat
        .iter()
        .find(|img| img.is_video)
        .expect("应有视频条目");
    assert!(video.is_apple_photo());
    assert_eq!(video.duration_ms, 12_000);
    assert_eq!(
        source_local_id(&video.thumb_source(std::path::Path::new(APPLE_PHOTOS_REPO_PATH))).as_deref(),
        Some("A/L0/002")
    );
    let _ = QuietEntry::Skeleton;
}

#[test]
fn apple_permission_four_states_map_to_distinct_plans() {
    assert_eq!(PhotoPermission::from_raw(0), PhotoPermission::NotDetermined);
    assert_eq!(PhotoPermission::from_raw(1), PhotoPermission::Restricted);
    assert_eq!(PhotoPermission::from_raw(2), PhotoPermission::Denied);
    assert_eq!(PhotoPermission::from_raw(3), PhotoPermission::Authorized);
    assert_eq!(PhotoPermission::from_raw(4), PhotoPermission::Limited);
    assert_eq!(
        apple_photos::permission_plan(PhotoPermission::NotDetermined),
        PermissionPlan::RequestAccess
    );
    assert_eq!(
        apple_photos::permission_plan(PhotoPermission::Authorized),
        PermissionPlan::Browse
    );
    assert_eq!(
        apple_photos::permission_plan(PhotoPermission::Limited),
        PermissionPlan::BrowseLimited
    );
    assert_eq!(
        apple_photos::permission_plan(PhotoPermission::Denied),
        PermissionPlan::OpenSystemSettings
    );
    assert!(!PhotoPermission::NotDetermined.can_read());
    assert!(PhotoPermission::Authorized.can_read());
    assert!(PhotoPermission::Limited.can_read());
    assert!(PhotoPermission::Limited.is_limited());
    assert!(PhotoPermission::Denied.is_blocked());
}

#[test]
fn cloud_placeholder_and_offline_fallback_copy_and_cache_state() {
    // 离线 / 云端文案与权限引导的中英文案都在词典里。
    for key in [
        crate::app::CLOUD_OFFLINE_MESSAGE,
        "原件在 iCloud 云端，联网后重试",
        "iCloud 云端",
        "正在从 iCloud 下载视频…",
        "连接 Apple 照片",
        "前往系统设置开启",
        "全部照片",
        "个人收藏",
        "Apple / iCloud 照片",
        "正在加载高清预览…",
    ] {
        assert!(crate::i18n::has_key(key), "双语词典缺少：{key}");
    }
    assert_eq!(CLOUD_ONLY_ERROR, "ICLOUD_ONLY");
    // 本地缩略图未下载：云朵占位状态与失败态互斥，重试前不反复请求。
    let mut cache = QuietThumbCache::new();
    let key = (PathBuf::from("apple-photo://A/L0/004"), 512u32);
    cache.mark_cloud(key.clone());
    assert!(cache.cloud(&key));
    assert!(!cache.failed(&key));
    assert!(cache.get(&key).is_none());
    cache.mark_failed(key.clone());
    assert!(!cache.cloud(&key));
    assert!(cache.failed(&key));
}

#[test]
fn video_items_duration_and_playback_state_machine() {
    for ext in ["mp4", "mov", "m4v", "webm", "mkv", "avi"] {
        assert!(fullfold_core::quiet_gallery::is_video_ext(ext), "{ext}");
    }
    for ext in ["jpg", "png", "heic", "pdf"] {
        assert!(!fullfold_core::quiet_gallery::is_video_ext(ext), "{ext}");
    }
    assert_eq!(
        fullfold_core::quiet_gallery::format_duration_ms(65_000).as_deref(),
        Some("1:05")
    );
    assert_eq!(
        fullfold_core::quiet_gallery::format_duration_ms(3_725_000).as_deref(),
        Some("1:02:05")
    );
    assert_eq!(fullfold_core::quiet_gallery::format_duration_ms(0), None);
    assert_eq!(
        crate::ui::quiet_gallery_view::quiet_video_duration_label_for_test(65_000),
        "1:05"
    );

    let mut video = VideoState::default();
    video.paint_gen = 42;
    video.standalone_resume.insert("gallery:item-1".into(), 12.5);
    let sample = StandaloneVideo {
        key: "gallery:item-1".into(),
        mount_id: "pv-test".into(),
        video_id: "v0".into(),
        title: "本地视频".into(),
        file: PathBuf::from("/tmp/demo.mp4"),
        files_root: PathBuf::from("/tmp"),
        poster_cover: None,
        autoplay: true,
        resume_sec: None,
        activated_gen: 0,
        width: 1920,
        height: 1080,
    };
    video.activate_standalone(sample.clone());
    let active = video.standalone.as_ref().expect("激活后应有独立播放器");
    assert_eq!(active.resume_sec, Some(12.5));
    assert_eq!(active.activated_gen, 42);
    assert!(active.autoplay);
    assert!(video.active_video.is_none(), "独立播放与阅读器原位视频互斥");
    video.deactivate_standalone();
    assert!(video.standalone.is_none());
    assert_eq!(video.standalone_resume.get("gallery:item-1"), Some(&12.5));
    // 再次打开同一视频自动续播。
    video.activate_standalone(sample);
    assert_eq!(
        video.standalone.as_ref().and_then(|v| v.resume_sec),
        Some(12.5)
    );
    video.reset_for_library();
    assert!(video.standalone.is_none());
    assert!(video.standalone_resume.is_empty());
}

#[test]
fn quiet_gallery_image_defaults_keep_old_serialized_cache_compatible() {
    let old = r#"{"rel":".assets/a.png","name":"a.png","mtime":1,"size":2,"width":10,"height":20}"#;
    let parsed: QuietImage = serde_json::from_str(old).unwrap();
    assert!(!parsed.is_video);
    assert!(!parsed.favorite);
    assert_eq!(parsed.duration_ms, 0);
    assert!(parsed.source_id.is_empty());
    let gallery = QuietGallery::default();
    assert_eq!(gallery.total_images, 0);
}


fn sample_jpeg_bytes() -> Vec<u8> {
    use image::ImageEncoder;
    let mut bytes = Vec::new();
    let pixels = [10u8, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120];
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 90)
        .write_image(&pixels, 2, 2, image::ExtendedColorType::Rgb8)
        .unwrap();
    bytes
}

#[test]
fn heic_filename_with_converted_jpeg_bytes_imports_through_backend() {
    use fullfold_core::{Backend, Fullfold, ImportSource};
    let jpeg = sample_jpeg_bytes();
    // 扩展名必须对齐真实字节格式：HEIC 名称 → jpg。
    assert_eq!(
        align_import_filename_with_bytes("IMG_0001.HEIC", &jpeg).as_deref(),
        Some("IMG_0001.jpg")
    );
    assert_eq!(
        align_import_filename_with_bytes("IMG_0002.jpeg", &jpeg).as_deref(),
        Some("IMG_0002.jpeg"),
        "已是兼容 JPEG 扩展名时保持原名"
    );
    assert!(align_import_filename_with_bytes("notes.txt", b"not an image").is_none());

    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    // 旧缺陷复现：把转换后的 JPEG 字节配 .HEIC 文件名会被核心按扩展名直接拒绝。
    let raw_heic = backend
        .import(
            vec![ImportSource::Bytes {
                bytes: jpeg.clone(),
                filename: "IMG_0001.HEIC".to_string(),
            }],
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(raw_heic.imported, 0);
    assert_eq!(raw_heic.failed.len(), 1, "未对齐扩展名必须失败（回归保护）");

    // 修复后：文件名对齐 .jpg，一键导入 100% 成功落盘且可读取显示。
    let filename = align_import_filename_with_bytes("IMG_0001.HEIC", &jpeg).unwrap();
    let report = backend
        .import(
            vec![ImportSource::Bytes {
                bytes: jpeg,
                filename,
            }],
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(report.imported, 1, "对齐后的 JPEG 必须成功导入：{:?}", report.failed);
    let id = report.imported_ids.first().cloned().unwrap();
    let item = backend.item(&id).unwrap();
    assert_eq!(item.kind, fullfold_core::ItemKind::Image);
    assert_eq!(item.ext, "jpg");
    assert_eq!(item.original_filename, "IMG_0001.jpg");
    let original = backend.original_path(&id).unwrap();
    assert!(original.is_file());
    assert!(image::open(&original).is_ok(), "落盘原件必须可解码显示");
    let thumb = backend.thumbnail(&id, 256).unwrap();
    assert!(thumb.is_file(), "缩略图必须可生成");
    assert!(image::open(&thumb).is_ok(), "缩略图必须可显示");
}

#[test]
fn startup_lightweight_count_never_enumerates_when_unauthorized() {
    let mut called = 0usize;
    for status in [
        PhotoPermission::NotDetermined,
        PhotoPermission::Denied,
        PhotoPermission::Restricted,
    ] {
        let value = asset_count_if_readable(status, true, || {
            called += 1;
            Some(999)
        });
        assert_eq!(value, None, "{status:?} 未授权必须返回 None");
    }
    assert_eq!(called, 0, "未授权路径绝不能触发全库枚举/计数");
    // 平台不支持时即使状态显示已授权也不能调用。
    assert_eq!(
        asset_count_if_readable(PhotoPermission::Authorized, false, || {
            called += 1;
            Some(1)
        }),
        None
    );
    assert_eq!(called, 0);
    // 已授权 / 部分授权：只调用一次 O(1) 计数，不枚举 asset 元数据。
    for status in [PhotoPermission::Authorized, PhotoPermission::Limited] {
        assert_eq!(
            asset_count_if_readable(status, true, || {
                called += 1;
                Some(42)
            }),
            Some(42)
        );
    }
    assert_eq!(called, 2);
}

#[test]
fn stale_apple_preview_and_video_generations_are_discarded() {
    let mut state = ApplePhotosState::default();
    let (gen1, cancel1) = state.begin_preview_request();
    assert!(state.preview_result_current(gen1));
    let (gen2, cancel2) = state.begin_preview_request();
    assert_ne!(gen1, gen2);
    assert!(cancel1.load(std::sync::atomic::Ordering::Relaxed), "旧请求必须被取消");
    assert!(!cancel2.load(std::sync::atomic::Ordering::Relaxed));
    assert!(!state.preview_result_current(gen1));
    assert!(
        !state.apply_preview_result(
            "A/L0/001".into(),
            gen1,
            crate::bg::AppleFetchOutcome::Ready(PathBuf::from("/tmp/stale.jpg")),
        ),
        "过期代际的预览结果必须丢弃"
    );
    assert!(state.previews.is_empty());
    assert!(state.apply_preview_result(
        "A/L0/004".into(),
        gen2,
        crate::bg::AppleFetchOutcome::CloudOnly,
    ));
    state.cancel_preview_requests();
    assert!(!state.preview_result_current(gen2));
    assert!(cancel2.load(std::sync::atomic::Ordering::Relaxed));

    let (vgen1, vcancel1) = state.begin_video_request();
    let (vgen2, vcancel2) = state.begin_video_request();
    assert_ne!(vgen1, vgen2);
    assert!(vcancel1.load(std::sync::atomic::Ordering::Relaxed));
    assert!(!vcancel2.load(std::sync::atomic::Ordering::Relaxed));
    assert!(
        !state.apply_video_result(
            "A/L0/002".into(),
            vgen1,
            crate::bg::AppleFetchOutcome::Failed("stale".into()),
        ),
        "过期代际的视频准备结果必须丢弃"
    );
    assert!(state.videos.is_empty());
    state.video_active_local_id = Some("A/L0/002".into());
    state
        .videos
        .insert("A/L0/002".into(), crate::state::quiet::AppleVideoPhase::Preparing);
    state.cancel_video_request();
    assert!(state.videos.is_empty(), "取消后清掉 Preparing 允许重试");
    assert!(!state.video_result_current(vgen2));
}

#[test]
fn switching_repo_while_old_scan_pending_advances_generation_and_drops_stale_result() {
    // 旧仓 pending 时切新仓：必须照常发起扫描，不能因 !pending 跳过。
    assert!(crate::state::quiet::repo_nav_needs_scan(
        Some("old-repo"),
        "new-repo",
        true
    ));
    // 仍停留同一仓且已有扫描在跑才跳过。
    assert!(!crate::state::quiet::repo_nav_needs_scan(
        Some("old-repo"),
        "old-repo",
        true
    ));
    assert!(crate::state::quiet::repo_nav_needs_scan(
        Some("old-repo"),
        "old-repo",
        false
    ));

    let mut state = quiet_state_for_test();
    state.apple.active = true;
    state.loaded_repo = Some("old-apple".into());
    state.pending = true;
    let old_gen = state.begin_scan_target("old-apple", true);
    assert!(state.pending);
    assert!(state.apple.active);
    assert!(state.scan_result_is_current("old-apple", old_gen));

    // 模拟旧仓仍在 pending 中切换到新仓：立刻对齐 apple.active 并递增代际。
    state.begin_repo("new-folder", None);
    let new_gen = state.begin_scan_target("new-folder", false);
    assert_ne!(old_gen, new_gen);
    assert!(new_gen > old_gen);
    assert_eq!(state.loaded_repo.as_deref(), Some("new-folder"));
    assert!(!state.apple.active, "切到非 Apple 仓后 apple.active 必须立刻为 false");
    assert!(state.pending, "新仓必须照常进入待扫描态");
    assert!(state.scan_result_is_current("new-folder", new_gen));
    assert!(
        !state.scan_result_is_current("old-apple", old_gen),
        "旧仓迟到扫描结果必须按代际丢弃"
    );
    assert!(!state.scan_result_is_current("new-folder", old_gen));
    assert!(!state.scan_result_is_current("old-apple", new_gen));
}
