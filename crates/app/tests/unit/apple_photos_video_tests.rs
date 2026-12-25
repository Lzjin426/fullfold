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
        count_scans_inflight: HashMap::new(),
        loaded_repo: None,
        scan_generation: 0,
        flat: Rc::new(Vec::new()),
        flat_revision: 0,
        repo_picker: None,
        obsidian_picker: None,
        external_mount: None,
        offline_notice: None,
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
        external_tags: Default::default(),
        folder_filter: Default::default(),
        pending_reveal: None,
        eagle_folders: None,
    }
}

#[test]
fn only_full_authorization_can_adopt_a_previous_scan() {
    use crate::state::quiet::{apple_check_action, AppleCheckAction};
    assert_eq!(
        apple_check_action(true, PhotoPermission::Authorized, true, false),
        AppleCheckAction::Settle,
        "首扫尚无画面/已见 ID 时不得接管前一代扫描，必须重扫"
    );
    assert_eq!(
        apple_check_action(true, PhotoPermission::Authorized, true, true),
        AppleCheckAction::AdoptRunningScan,
        "已有就绪画面且权限未变时可接管运行中的后台刷新扫描"
    );
    assert_eq!(
        apple_check_action(true, PhotoPermission::Limited, true, true),
        AppleCheckAction::CancelScanAndReveal,
        "Limited 只核对过当前画面，在途结果仍属旧代"
    );
    assert_eq!(
        apple_check_action(true, PhotoPermission::Authorized, false, false),
        AppleCheckAction::ResumeScan
    );
    assert_eq!(
        apple_check_action(true, PhotoPermission::Authorized, false, true),
        AppleCheckAction::RevealOnly
    );
    assert_eq!(
        apple_check_action(true, PhotoPermission::Denied, false, true),
        AppleCheckAction::Settle,
        "撤权即使权限枚举未变也不得复用旧画面"
    );
    assert_eq!(
        apple_check_action(false, PhotoPermission::Limited, false, true),
        AppleCheckAction::Settle,
        "权限或范围变化必须清空旧清单重扫"
    );
}

#[test]
fn limited_scope_must_be_proven_unchanged_before_reuse() {
    use crate::bg::apple_ops::apple_check_is_unchanged;
    use crate::state::quiet::{apple_check_action, AppleCheckAction};

    let ids = vec!["A/L0/1".to_string(), "A/L0/2".to_string()];
    // 首扫 / 范围未知：没有已见 ID 绝不能当“未变”，更不能接管前一代扫描。
    assert!(
        !apple_check_is_unchanged(PhotoPermission::Limited, PhotoPermission::Limited, None, |_| {
            panic!("未知范围不得调用匹配或当作未变")
        }),
        "Limited 无已见 ID 时必须视为未知变化"
    );
    assert_eq!(
        apple_check_action(false, PhotoPermission::Limited, true, false),
        AppleCheckAction::Settle,
        "首扫跨代且范围未知必须清空重扫，不能接管旧扫描"
    );
    assert_eq!(
        apple_check_action(true, PhotoPermission::Authorized, true, false),
        AppleCheckAction::Settle,
        "首扫跨代即使授权枚举未变也不得接管前一代扫描"
    );
    // 已证明：总数与逐个已见 ID 都吻合才允许未变。
    assert!(apple_check_is_unchanged(
        PhotoPermission::Limited,
        PhotoPermission::Limited,
        Some(&ids),
        |seen| {
            assert_eq!(seen, ids.as_slice());
            Some(true)
        }
    ));
    // 同数换图（合成集合）：总数仍为 2，但旧已见 ID 少了 A/L0/2 → 不得复用。
    let swapped = ["A/L0/1".to_string(), "A/L0/3".to_string()];
    assert!(!apple_check_is_unchanged(
        PhotoPermission::Limited,
        PhotoPermission::Limited,
        Some(&ids),
        |seen| Some(seen.len() == swapped.len() && seen.iter().all(|id| swapped.contains(id)))
    ));
    // 范围缩小（合成集合）：库内只剩 1 张 → 不得复用。
    let shrunk = ["A/L0/1".to_string()];
    assert!(!apple_check_is_unchanged(
        PhotoPermission::Limited,
        PhotoPermission::Limited,
        Some(&ids),
        |seen| Some(seen.len() == shrunk.len() && seen.iter().all(|id| shrunk.contains(id)))
    ));
    // 匹配查询失败（false/None）同样不得复用。
    assert!(!apple_check_is_unchanged(
        PhotoPermission::Limited,
        PhotoPermission::Limited,
        Some(&ids),
        |_| Some(false)
    ));
    assert!(!apple_check_is_unchanged(
        PhotoPermission::Limited,
        PhotoPermission::Limited,
        Some(&ids),
        |_| None
    ));
    // 权限变化或不可读：即使枚举值相同也不得复用。
    assert!(!apple_check_is_unchanged(
        PhotoPermission::Authorized,
        PhotoPermission::Limited,
        None,
        |_| panic!()
    ));
    assert!(!apple_check_is_unchanged(
        PhotoPermission::Denied,
        PhotoPermission::Denied,
        None,
        |_| panic!()
    ));
    // 全库授权状态未变才允许正常切回复用。
    assert!(apple_check_is_unchanged(
        PhotoPermission::Authorized,
        PhotoPermission::Authorized,
        None,
        |_| panic!()
    ));
}

#[test]
fn limited_scan_validates_its_own_clearance_before_publication() {
    use crate::bg::apple_ops::apple_scan_scope_matches;

    let scanned = QuietGallery {
        total_images: 2,
        uncategorized: ["A", "B"]
            .into_iter()
            .map(|id| QuietImage { source_id: id.into(), ..Default::default() })
            .collect(),
        ..Default::default()
    };
    for (allowed, expected) in [
        (&["A", "B"][..], true),
        (&["A", "C"][..], false),
        (&["A"][..], false),
    ] {
        assert_eq!(
            apple_scan_scope_matches(PhotoPermission::Limited, &scanned, |ids| {
                assert_eq!(ids, ["A", "B"]);
                Some(ids.len() == allowed.len() && ids.iter().all(|id| allowed.contains(&id.as_str())))
            }),
            expected,
        );
    }
    assert!(!apple_scan_scope_matches(PhotoPermission::Limited, &scanned, |_| None));
    assert!(apple_scan_scope_matches(PhotoPermission::Authorized, &scanned, |_| {
        panic!("全库授权无需核对清单")
    }));
}

#[test]
fn limited_recheck_validates_current_gallery_before_saved_snapshot() {
    use crate::bg::apple_ops::apple_check_is_unchanged;
    use crate::ui::quiet_gallery_view::QuietRepo;

    for (current, allowed) in [
        (&["A", "B", "C"][..], &["A", "B"][..]),
        (&["A", "C"][..], &["A", "B"][..]),
        (&["A", "C"][..], &["A", "C"][..]),
    ] {
        let mut state = quiet_state_for_test();
        state.repos.push(QuietRepo {
            id: "apple".into(),
            name: "Apple".into(),
            path: APPLE_PHOTOS_REPO_PATH.into(),
            color: None,
            kind: ExternalRepoKind::ApplePhotos,
            available: true,
        });
        state.apple.permission = PhotoPermission::Limited;
        state.apple.permission_checked = true;
        state.begin_scan_target("apple", true);
        let gallery = |ids: &[&str]| QuietGallery {
            total_images: ids.len(),
            uncategorized: ids
                .iter()
                .map(|id| QuietImage {
                    rel: id.to_string(),
                    source_id: id.to_string(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let root = PathBuf::from(APPLE_PHOTOS_REPO_PATH);
        state.commit_scan("apple", root.clone(), gallery(&["A", "B"]));
        state.remember_active_snapshot();
        state.commit_scan("apple", root, gallery(current));

        let seen = state.apple_known_limited_ids("apple").unwrap();
        assert_eq!(seen, current);
        let unchanged = apple_check_is_unchanged(
            PhotoPermission::Limited,
            PhotoPermission::Limited,
            Some(&seen),
            |seen| {
                Some(
                    seen.len() == allowed.len()
                        && seen.iter().all(|id| allowed.contains(&id.as_str())),
                )
            },
        );
        assert_eq!(unchanged, current == allowed);

        state.start_loading_repo("apple");
        assert_eq!(state.apple_known_limited_ids("apple").unwrap(), ["A", "B"]);
        assert!(state.restore_snapshot("apple"));
        assert_eq!(
            state.flat.iter().map(|image| image.source_id.as_str()).collect::<Vec<_>>(),
            ["A", "B"]
        );
    }
}

#[test]
fn permission_change_hides_all_old_apple_state_until_new_scan_lands() {
    use crate::state::quiet::{APPLE_UNVERIFIED_EPOCH, ApplePreviewPhase, AppleVideoPhase};
    use crate::ui::quiet_gallery_view::QuietRepo;

    let epoch = 9u64;
    let mut state = quiet_state_for_test();
    state.repos.push(QuietRepo {
        id: "apple".into(),
        name: "Apple".into(),
        path: APPLE_PHOTOS_REPO_PATH.into(),
        color: None,
        kind: ExternalRepoKind::ApplePhotos,
        available: true,
    });
    state.loaded_repo = Some("apple".into());
    state.root = Some(PathBuf::from(APPLE_PHOTOS_REPO_PATH));
    state.phase = QuietGalleryPhase::Ready(Rc::new(QuietGallery {
        groups: Vec::new(),
        total_images: 1,
        uncategorized: vec![QuietImage {
            rel: "apple-photo/old".into(),
            name: "IMG_OLD.HEIC".into(),
            mtime: 1,
            size: 10,
            width: 100,
            height: 100,
            is_video: false, is_screenshot: false, is_live_photo: false,
            duration_ms: 0,
            favorite: false,
            source_id: "A/L0/OLD".into(),
            source_tags: Vec::new(),
            source_folder: String::new(),
        }],
        docs_total: 0,
    }));
    state.flat = Rc::new(vec![QuietImage {
        rel: "apple-photo/old".into(),
        name: "IMG_OLD.HEIC".into(),
        source_id: "A/L0/OLD".into(),
        ..Default::default()
    }]);
    state.owners = Rc::new(HashMap::new());
    state.selection = vec!["apple-photo/old".into()];
    state.apple.active = true;
    state.apple.permission = PhotoPermission::Authorized;
    state.apple.permission_checked = true;
    state.apple.checked_epoch = epoch;
    state.apple.scan_epoch = epoch;
    state.apple.count_epoch = Some(epoch);
    let (preview_gen, _) = state.apple.begin_preview_request();
    let (video_gen, _) = state.apple.begin_video_request();
    state.apple
        .previews
        .insert("A/L0/OLD".into(), ApplePreviewPhase::Ready(PathBuf::from("p.jpg")));
    state
        .apple
        .videos
        .insert("A/L0/OLD".into(), AppleVideoPhase::Preparing);
    state.repo_counts.insert("apple".into(), 1);
    state
        .thumbs
        .insert((PathBuf::from("apple-photo://A/L0/OLD"), 512), PathBuf::from("t.jpg"));
    state.remember_active_snapshot();
    assert!(state.has_snapshot("apple"));
    let old_gen = state.begin_scan_target("apple", true);
    state.apple.scan_epoch = epoch;
    assert!(state.apple_scan_is_current("apple", old_gen, epoch));
    assert!(!state.apple.content_unverified(true, epoch));
    assert!(state.apple.entry_verified(epoch));

    // 重扫尚未返回的中间状态：旧列表 / 快照 / 计数 / 详情来源 / 预览 / 缩略图全部不可见，
    // 且遮挡必须保持关闭到新结果落地。
    state.prepare_apple_rescan("apple");
    assert!(matches!(state.phase, QuietGalleryPhase::Loading));
    assert_eq!(state.phase.total(), None);
    assert!(state.flat.is_empty());
    assert!(state.root.is_none());
    assert!(state.selection.is_empty());
    assert!(state.owners.is_empty());
    assert_eq!(state.pending_scroll_y, None);
    assert!(!state.has_snapshot("apple"));
    assert_eq!(state.apple.count_epoch, None);
    assert!(state.repo_counts.get("apple").is_none());
    assert!(state.apple.previews.is_empty());
    assert!(state.apple.videos.is_empty());
    assert!(!state.apple.preview_result_current(preview_gen), "旧预览回包必须按代际丢弃");
    assert!(!state.apple.video_result_current(video_gen), "旧视频回包必须按代际丢弃");
    assert!(state.thumbs.get(&(PathBuf::from("apple-photo://A/L0/OLD"), 512)).is_none());
    assert_eq!(state.apple.checked_epoch, APPLE_UNVERIFIED_EPOCH);
    assert!(state.apple.content_unverified(true, epoch));
    assert!(!state.apple.entry_verified(epoch));
    assert!(
        !state.scan_result_is_current("apple", old_gen),
        "旧代扫描结果在重扫期间必须作废"
    );
    assert!(!state.apple_scan_is_current("apple", old_gen, epoch));

    // 新代扫描结果落地后才恢复可展示状态，列表只来自新结果。
    let new_gen = state.begin_scan_target("apple", true);
    state.apple.scan_epoch = epoch;
    assert_ne!(new_gen, old_gen);
    assert!(state.apple_scan_is_current("apple", new_gen, epoch));
    state.commit_scan(
        "apple",
        PathBuf::from(APPLE_PHOTOS_REPO_PATH),
        QuietGallery {
            groups: Vec::new(),
            total_images: 1,
            uncategorized: vec![QuietImage {
                rel: "apple-photo/new".into(),
                name: "IMG_NEW.HEIC".into(),
                mtime: 2,
                size: 20,
                width: 200,
                height: 200,
                is_video: false, is_screenshot: false, is_live_photo: false,
                duration_ms: 0,
                favorite: false,
                source_id: "A/L0/NEW".into(),
                source_tags: Vec::new(),
                source_folder: String::new(),
            }],
            docs_total: 0,
        },
    );
    state.apple.checked_epoch = state.apple.scan_epoch;
    assert!(!state.apple.content_unverified(true, epoch));
    assert!(state.apple.entry_verified(epoch));
    assert_eq!(state.flat[0].source_id, "A/L0/NEW");
}

#[test]
fn verified_session_switch_and_unverified_gate_states() {
    use crate::state::quiet::APPLE_UNVERIFIED_EPOCH;
    let mut apple = ApplePhotosState::default();
    apple.permission = PhotoPermission::Authorized;
    apple.permission_checked = true;
    apple.checked_epoch = 4;
    assert!(apple.entry_verified(4));
    assert!(!apple.entry_verified(5));
    assert!(!apple.content_unverified(true, 4));
    assert!(!apple.content_unverified(false, 4));
    // 权限变化 / 未知：哨兵或未核对都必须遮挡，且置回当前代际前不得复用。
    apple.invalidate_content_verification();
    assert_eq!(apple.checked_epoch, APPLE_UNVERIFIED_EPOCH);
    assert!(apple.content_unverified(true, 4));
    assert!(!apple.entry_verified(4));
    apple.permission_checked = false;
    apple.checked_epoch = 4;
    assert!(apple.content_unverified(true, 4));
    assert!(!apple.entry_verified(4));
    // 正常核验通过后恢复可复用。
    apple.permission_checked = true;
    apple.permission = PhotoPermission::Authorized;
    apple.checked_epoch = 4;
    assert!(!apple.content_unverified(true, 4));
    assert!(apple.entry_verified(4));
}

#[test]
fn recheck_hint_delays_only_text_without_weakening_unverified_mask() {
    use crate::state::quiet::APPLE_UNVERIFIED_EPOCH;
    let mut apple = ApplePhotosState::default();
    // 初次连接 / 普通状态：不延迟，保持原即时文案语义。
    apple.permission = PhotoPermission::Authorized;
    apple.permission_checked = true;
    apple.checked_epoch = 3;
    assert!(!apple.check_hint_delayed());
    assert!(!apple.content_unverified(true, 3));

    // 切后恢复：旧前台代际失效、异步核验进行中，遮挡条件必须保持为真。
    apple.checked_epoch = APPLE_UNVERIFIED_EPOCH;
    apple.checking = Some((4, 9));
    assert!(apple.content_unverified(true, 4));
    let token = apple.arm_recheck_hint(4, 9).expect("新复查应排一次提示计时");
    assert!(apple.check_hint_delayed(), "未到提示时间只隐藏文字");
    assert!(apple.content_unverified(true, 4), "延迟文字期间遮挡不得解除");
    assert_eq!(apple.arm_recheck_hint(4, 9), None, "同一检查代次不得重复排计时器");

    // 快速经过 / 离开 / 再切回：旧激活代际、旧检查代次或旧令牌回调都不生效。
    assert!(!apple.reveal_recheck_hint(token, 4, 9, None), "失活回调不得显示提示");
    assert!(!apple.reveal_recheck_hint(token, 4, 9, Some(5)), "激活代际变化后旧回调作废");
    assert!(!apple.reveal_recheck_hint(token, 4, 10, Some(4)), "检查代次变化后旧回调作废");
    assert!(!apple.reveal_recheck_hint(token, 5, 9, Some(5)), "旧前台代际回调作废");
    assert!(apple.check_hint_delayed(), "无效回调不得提前显示文字");

    // 超过提示时间：当前激活与检查代次仍匹配，才恢复显示同一条文案；遮挡仍在。
    assert!(apple.reveal_recheck_hint(token, 4, 9, Some(4)));
    assert!(!apple.check_hint_delayed(), "到时后才允许显示原检查文案");
    assert!(apple.content_unverified(true, 4), "提示呈现不得改变遮挡判定");
    assert!(!apple.reveal_recheck_hint(token, 4, 9, Some(4)), "同一次计时只生效一次");

    // 核验完成（无论快慢）：清除提示状态，旧回调不得闪回，后续原状态语义不变。
    apple.checking = None;
    apple.checked_epoch = 4;
    apple.permission_checked = true;
    apple.reset_recheck_hint();
    assert!(!apple.check_hint_delayed());
    assert!(!apple.content_unverified(true, 4));
    assert!(!apple.reveal_recheck_hint(token, 4, 9, Some(4)), "完成后旧计时回调必须丢弃");

    // 再次切后台回来 / 新检查代次：旧计时回调不得影响新一轮隐藏状态，且只排一次。
    apple.checked_epoch = APPLE_UNVERIFIED_EPOCH;
    apple.checking = Some((5, 11));
    let next = apple.arm_recheck_hint(5, 11).expect("新检查代次应重新排一次计时");
    assert_ne!(next, token);
    assert!(apple.check_hint_delayed());
    assert!(!apple.reveal_recheck_hint(token, 4, 9, Some(4)), "上一轮旧回调不得闪回");
    assert!(apple.check_hint_delayed(), "旧回调不得改变新一轮提示隐藏状态");
    assert_eq!(apple.arm_recheck_hint(5, 11), None, "新检查代次不得重复排计时器");
    assert!(apple.reveal_recheck_hint(next, 5, 11, Some(5)));
    assert!(!apple.check_hint_delayed());
    assert!(apple.content_unverified(true, 5));
}

#[test]
fn apple_scan_cannot_cross_an_app_deactivation_even_before_a_recheck_starts() {
    let mut state = quiet_state_for_test();
    let generation = state.begin_scan_target("apple", true);
    state.apple.scan_epoch = 7;
    assert!(state.apple_scan_is_current("apple", generation, 7));
    assert!(!state.apple_scan_is_current("apple", generation, 8));
    let next = state.begin_scan_target("apple", true);
    state.apple.scan_epoch = 8;
    assert!(!state.apple_scan_is_current("apple", generation, 8));
    assert!(state.apple_scan_is_current("apple", next, 8));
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
            is_screenshot: false,
            is_live_photo: false,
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
            is_screenshot: false,
            is_live_photo: false,
            is_favorite: false,
            created_ms: 1_000,
            bytes: 0,
        },
    ];
    let gallery = apple_photos::gallery_from_assets(assets);
    assert_eq!(apple_photos::view_counts(&gallery.uncategorized), (2, 1));

    let mut state = quiet_state_for_test();
    let generation = state.begin_scan_target("apple-repo", true);
    state.start_loading_repo("apple-repo");
    assert!(state.phase.total().is_none());
    assert!(state.scan_result_is_current("apple-repo", generation));
    state.commit_scan(
        "apple-repo",
        PathBuf::from(APPLE_PHOTOS_REPO_PATH),
        gallery,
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

    // 刷新期间旧结果、旧照片和计数都不能当作本次读取的结果。
    state.start_loading_repo("apple-repo");
    let next = state.begin_scan_target("apple-repo", true);
    assert!(!state.scan_result_is_current("apple-repo", generation));
    assert!(state.scan_result_is_current("apple-repo", next));
    assert!(state.flat.is_empty());
    assert_eq!(state.phase.total(), None);
    state.commit_scan(
        "apple-repo",
        PathBuf::from(APPLE_PHOTOS_REPO_PATH),
        QuietGallery::default(),
    );
    assert_eq!(state.phase.total(), Some(0));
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
        "连接 iCloud 照片",
        "前往系统设置开启",
        "全部照片",
        "个人收藏",
        "iCloud 照片",
        "正在加载高清预览…",
        "正在加载…",
        "点击加载",
        "加载失败，点击重试",
        "已取消，点击重试",
        "加载已取消",
        "等待照片读取超时",
        "等待照片原件超时",
        "照片读取失败：{message}",
        "无法生成照片缩略图",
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

#[test]
fn direct_photo_export_creates_parent_dir_before_export_and_keeps_aligned_name() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use fullfold_core::ImportSource;

    let jpeg = sample_jpeg_bytes();
    let item = crate::bg::AppleImportItem {
        local_id: "A/L0/photo-direct".into(),
        filename: "IMG_1001.PNG".into(),
        is_video: false,
        duration_ms: 0,
        width: 10,
        height: 10,
    };
    let parent_ready = Arc::new(AtomicBool::new(false));
    let fallback_called = Arc::new(AtomicBool::new(false));
    let parent_flag = parent_ready.clone();
    let fallback_flag = fallback_called.clone();
    let exported = jpeg.clone();
    let outcome = crate::bg::apple_ops::prepare_apple_photo_source_with(
        &item,
        Arc::new(AtomicBool::new(false)),
        |local_id, dest, _cancel| {
            assert_eq!(local_id, "A/L0/photo-direct");
            parent_flag.store(
                dest.parent().is_some_and(|parent| parent.is_dir()),
                Ordering::Relaxed,
            );
            std::fs::write(dest, &exported).expect("prepare 必须先创建临时导出父目录");
            crate::platform::apple_photos::ThumbOutcome::Ready(Vec::new())
        },
        |_, _| {
            fallback_flag.store(true, Ordering::Relaxed);
            crate::platform::apple_photos::ThumbOutcome::Failed("unexpected".into())
        },
    );
    assert!(
        parent_ready.load(Ordering::Relaxed),
        "直接导出分支必须在调用 export_original 前创建临时父目录"
    );
    assert!(!fallback_called.load(Ordering::Relaxed), "原件成功时不应回退转码");
    match outcome.expect("原件导出应成功") {
        ImportSource::Bytes { bytes, filename } => {
            assert_eq!(bytes, jpeg);
            assert_eq!(filename, "IMG_1001.jpg", "扩展名必须对齐真实 JPEG 字节");
        }
        _ => panic!("照片导入必须返回字节源"),
    }
}

#[test]
fn direct_photo_export_failure_falls_back_to_transcode_and_preserves_alignment() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use fullfold_core::ImportSource;

    let jpeg = sample_jpeg_bytes();
    let failures = [
        crate::platform::apple_photos::ThumbOutcome::CloudOnly,
        crate::platform::apple_photos::ThumbOutcome::Failed("local write failed".into()),
        crate::platform::apple_photos::ThumbOutcome::Ready(Vec::new()),
    ];
    for failure in failures {
        let item = crate::bg::AppleImportItem {
            local_id: "A/L0/photo-fallback".into(),
            filename: "IMG_2001.PNG".into(),
            is_video: false,
            duration_ms: 0,
            width: 10,
            height: 10,
        };
        let transcode_called = Arc::new(AtomicBool::new(false));
        let transcode_flag = transcode_called.clone();
        let bytes = jpeg.clone();
        let outcome = crate::bg::apple_ops::prepare_apple_photo_source_with(
            &item,
            Arc::new(AtomicBool::new(false)),
            move |_, _, _| failure,
            move |_, _| {
                transcode_flag.store(true, Ordering::Relaxed);
                crate::platform::apple_photos::ThumbOutcome::Ready(bytes.clone())
            },
        );
        assert!(
            transcode_called.load(Ordering::Relaxed),
            "任一非取消的直接导出失败都必须回退到 transcode_photo_jpeg"
        );
        match outcome.expect("转码回退应成功") {
            ImportSource::Bytes { bytes, filename } => {
                assert_eq!(bytes, jpeg);
                assert_eq!(filename, "IMG_2001.jpg", "回退转码后仍需对齐扩展名");
            }
            _ => panic!("回退转码必须返回字节源"),
        }
    }

    // 取消是例外：不得回退转码，直接返回 Canceled。
    let item = crate::bg::AppleImportItem {
        local_id: "A/L0/photo-canceled".into(),
        filename: "IMG_3001.PNG".into(),
        is_video: false,
        duration_ms: 0,
        width: 10,
        height: 10,
    };
    let transcode_called = Arc::new(AtomicBool::new(false));
    let transcode_flag = transcode_called.clone();
    let outcome = crate::bg::apple_ops::prepare_apple_photo_source_with(
        &item,
        Arc::new(AtomicBool::new(false)),
        |_, _, _| crate::platform::apple_photos::ThumbOutcome::Canceled,
        move |_, _| {
            transcode_flag.store(true, Ordering::Relaxed);
            crate::platform::apple_photos::ThumbOutcome::Ready(sample_jpeg_bytes())
        },
    );
    assert!(matches!(
        outcome,
        Err(crate::bg::apple_ops::PrepFailure::Canceled)
    ));
    assert!(!transcode_called.load(Ordering::Relaxed), "取消失败不应回退转码");
}

#[test]
fn export_errors_distinguish_cloud_network_from_local_io() {
    use crate::platform::apple_photos::export_error_is_cloud;
    assert!(export_error_is_cloud("PHPhotosErrorDomain", 3164));
    assert!(export_error_is_cloud("PHPhotosErrorDomain", 3169));
    assert!(export_error_is_cloud("NSURLErrorDomain", -1009));
    assert!(export_error_is_cloud("CloudPhotoLibraryErrorDomain", 1));
    assert!(!export_error_is_cloud("PHPhotosErrorDomain", -1));
    assert!(!export_error_is_cloud("PHPhotosErrorDomain", 3302));
    assert!(!export_error_is_cloud("PHPhotosErrorDomain", 3305));
    assert!(!export_error_is_cloud("NSCocoaErrorDomain", 513));
    assert!(!export_error_is_cloud("NSPOSIXErrorDomain", 28));
}

#[test]
fn occlusion_toggle_keeps_video_page_mount_key_and_progress_syncs_resume_sec() {
    let mut video = VideoState::default();
    video.paint_gen = 7;
    video
        .standalone_resume
        .insert("gallery:item-occ".into(), 4.5);
    video.activate_standalone(StandaloneVideo {
        key: "gallery:item-occ".into(),
        mount_id: "pv-occ".into(),
        video_id: "v0".into(),
        title: "遮挡回归视频".into(),
        file: PathBuf::from("/tmp/demo-occ.mp4"),
        files_root: PathBuf::from("/tmp"),
        poster_cover: None,
        autoplay: true,
        resume_sec: None,
        activated_gen: 0,
        width: 1920,
        height: 1080,
    });
    let standalone = video.standalone.as_ref().expect("应已激活独立视频").clone();
    // occluded: false -> true -> false 的页面规格与挂载键必须完全一致。
    let pages: Vec<_> = [false, true, false]
        .into_iter()
        .map(|occluded| {
            crate::app::standalone_video_page(&standalone, occluded, true, true)
                .expect("探针就绪应生成播放页")
        })
        .collect();
    assert_eq!(pages[0], pages[1], "进入遮挡不得改变 VideoPage");
    assert_eq!(pages[1], pages[2], "解除遮挡不得改变 VideoPage");
    assert!(pages[0].autoplay, "遮挡态不得关闭 autoplay");
    assert_eq!(pages[0].resume_ms, Some(4500));
    assert!(pages[0].native_controls, "遮挡回归默认保留原生控件");
    let mount_id = standalone.mount_id.as_str();
    let host_page = crate::app::standalone_video_page(&standalone, false, true, false).unwrap();
    assert!(!host_page.native_controls, "宿主时间轴分支透传 native_controls=false");
    assert!(
        crate::snapshot_webview::video_mount_changed(
            Some(mount_id),
            Some(&pages[0]),
            None,
            mount_id,
            Some(&host_page),
            None,
        ),
        "快看宿主时间轴与原控件分支切换必须重载页面"
    );
    for page in &pages[1..] {
        assert!(
            !crate::snapshot_webview::video_mount_changed(
                Some(mount_id),
                Some(&pages[0]),
                None,
                mount_id,
                Some(page),
                None,
            ),
            "遮挡切换不得触发 item_changed 整页重载"
        );
    }

    // video-progress 必须同步最新进度到 standalone.resume_sec 与 standalone_resume。
    crate::app::record_standalone_progress(&mut video, "v0", 18.75);
    assert_eq!(
        video.standalone.as_ref().and_then(|video| video.resume_sec),
        Some(18.75)
    );
    assert_eq!(video.standalone_resume.get("gallery:item-occ"), Some(&18.75));
    let page_after = crate::app::standalone_video_page(
        video.standalone.as_ref().unwrap(),
        true,
        true,
        true,
    )
    .unwrap();
    assert_eq!(page_after.resume_ms, Some(18750));
    assert!(
        !crate::snapshot_webview::video_mount_changed(
            Some(mount_id),
            Some(&pages[0]),
            None,
            mount_id,
            Some(&page_after),
            None,
        ),
        "进度同步更新 resume_ms 也不得触发整页重载"
    );
    // 过期 video_id 不污染当前进度；播放结束（0 秒）清空续播。
    crate::app::record_standalone_progress(&mut video, "other", 99.0);
    assert_eq!(
        video.standalone.as_ref().and_then(|video| video.resume_sec),
        Some(18.75)
    );
    crate::app::record_standalone_progress(&mut video, "v0", 0.0);
    assert_eq!(
        video.standalone.as_ref().and_then(|video| video.resume_sec),
        None
    );
    assert!(!video.standalone_resume.contains_key("gallery:item-occ"));
}

#[test]
fn photokit_image_callback_only_reports_cloud_when_explicit() {
    use crate::platform::apple_photos::{
        classify_image_result, photo_read_timeout_outcome, ImageCallbackDecision, ImageResultMeta,
        ThumbOutcome,
    };
    let meta = |degraded: bool,
                cancelled: bool,
                in_cloud: bool,
                error: Option<(&str, i64, &str)>| ImageResultMeta {
        is_degraded: degraded,
        is_cancelled: cancelled,
        is_in_cloud: in_cloud,
        error: error.map(|(domain, code, detail)| (domain.to_string(), code, detail.to_string())),
    };
    // 空图伴随系统明确的云端标记才算云端。
    assert_eq!(
        classify_image_result(false, &meta(false, false, true, None)),
        ImageCallbackDecision::CloudOnly
    );
    // 空图没有云端标记：是失败，不是云端。
    let empty = classify_image_result(false, &meta(false, false, false, None));
    assert!(matches!(empty, ImageCallbackDecision::Failed(ref m) if m == crate::i18n::t("无法读取照片图像")));
    // 超时是独立可恢复超时（不冒充云端/永久失败）。
    match photo_read_timeout_outcome() {
        ThumbOutcome::TimedOut(message) => {
            assert_eq!(message, crate::i18n::t("等待照片读取超时"));
        }
        other => panic!("超时必须是可恢复 TimedOut，实际：{other:?}"),
    }
    // 临时/本地错误不冒充云端；明确要求联网/网络失败才判云端。
    assert!(matches!(
        classify_image_result(
            false,
            &meta(false, false, false, Some(("PHPhotosErrorDomain", 3301, "interrupted")))
        ),
        ImageCallbackDecision::Failed(_)
    ));
    assert!(matches!(
        classify_image_result(
            false,
            &meta(false, false, false, Some(("NSCocoaErrorDomain", 513, "io")))
        ),
        ImageCallbackDecision::Failed(_)
    ));
    assert_eq!(
        classify_image_result(
            false,
            &meta(false, false, false, Some(("PHPhotosErrorDomain", 3164, "")))
        ),
        ImageCallbackDecision::CloudOnly
    );
    assert_eq!(
        classify_image_result(
            false,
            &meta(false, false, false, Some(("NSURLErrorDomain", -1009, "")))
        ),
        ImageCallbackDecision::CloudOnly
    );
    // 取消区分于失败/云端。
    assert_eq!(
        classify_image_result(false, &meta(false, true, false, None)),
        ImageCallbackDecision::Canceled
    );
    assert_eq!(
        classify_image_result(
            false,
            &meta(false, false, false, Some(("PHPhotosErrorDomain", 3072, "")))
        ),
        ImageCallbackDecision::Canceled
    );
    // 降质中间图等待最终回调；最终图直接编码。
    assert_eq!(
        classify_image_result(true, &meta(true, false, false, None)),
        ImageCallbackDecision::WaitDegraded
    );
    assert_eq!(
        classify_image_result(true, &meta(false, false, false, None)),
        ImageCallbackDecision::EncodeImage
    );
    assert_eq!(
        classify_image_result(true, &meta(false, false, true, None)),
        ImageCallbackDecision::EncodeImage
    );
}

#[test]
fn apple_preview_cancel_clears_inflight_and_rejects_wrong_asset_or_stale_generation() {
    use crate::state::quiet::ApplePreviewPhase;
    use std::sync::atomic::Ordering;

    let mut state = ApplePhotosState::default();
    let (gen1, cancel1) = state.begin_preview_request_for("A/L0/001");
    state.preview_active_local_id = Some("A/L0/001".into());
    state.previews.insert("A/L0/001".into(), ApplePreviewPhase::Loading);
    // 同一代次下别的资产结果/错误绝不能污染 A 或写入 B。
    assert!(!state.apply_preview_result(
        "A/L0/002".into(),
        gen1,
        crate::bg::AppleFetchOutcome::Failed("wrong".into()),
    ));
    assert!(!state.previews.contains_key("A/L0/002"));
    assert_eq!(state.previews.get("A/L0/001"), Some(&ApplePreviewPhase::Loading));
    // 系统取消：清在途代次/句柄并撤销取消开关，保留取消终态等待受控重试。
    assert!(state.apply_preview_result(
        "A/L0/001".into(),
        gen1,
        crate::bg::AppleFetchOutcome::Canceled,
    ));
    assert!(cancel1.load(Ordering::Relaxed));
    assert_eq!(state.previews.get("A/L0/001"), Some(&ApplePreviewPhase::Canceled));
    assert!(!state.preview_result_current(gen1), "取消后旧代次在途作废");
    assert!(state.preview_cancel.is_none());
    assert!(!state.apply_preview_result(
        "A/L0/001".into(),
        gen1,
        crate::bg::AppleFetchOutcome::Ready(PathBuf::from("late.jpg")),
    ));
    assert_eq!(state.previews.get("A/L0/001"), Some(&ApplePreviewPhase::Canceled));
    // 显式重试开启新一代，只接受同资产同代次结果。
    let (gen2, cancel2) = state.begin_preview_request_for("A/L0/001");
    assert_ne!(gen2, gen1);
    assert!(!cancel2.load(Ordering::Relaxed));
    assert!(!state.apply_preview_result(
        "A/L0/001".into(),
        gen1,
        crate::bg::AppleFetchOutcome::Failed("stale".into()),
    ));
    assert!(!state.apply_preview_result(
        "A/L0/002".into(),
        gen2,
        crate::bg::AppleFetchOutcome::CloudOnly,
    ));
    assert!(!state.previews.contains_key("A/L0/002"));
    assert!(state.apply_preview_result(
        "A/L0/001".into(),
        gen2,
        crate::bg::AppleFetchOutcome::CloudOnly,
    ));
    assert_eq!(state.previews.get("A/L0/001"), Some(&ApplePreviewPhase::CloudOnly));
    // 切图取消在途并推进代次：迟到成功回包静默丢弃。
    let (gen3, cancel3) = state.begin_preview_request_for("A/L0/003");
    state.previews.insert("A/L0/003".into(), ApplePreviewPhase::Loading);
    state.cancel_preview_requests();
    assert!(cancel3.load(Ordering::Relaxed));
    assert!(!state.preview_result_current(gen3));
    assert!(!state.apply_preview_result(
        "A/L0/003".into(),
        gen3,
        crate::bg::AppleFetchOutcome::Ready(PathBuf::from("late2.jpg")),
    ));
}

#[test]
fn permission_rescan_drops_preview_backfill_and_late_result_before_reveal() {
    use crate::state::quiet::ApplePreviewPhase;
    use crate::ui::quiet_gallery_view::QuietRepo;
    use std::sync::atomic::Ordering;

    let mut state = quiet_state_for_test();
    state.repos.push(QuietRepo {
        id: "apple".into(),
        name: "Apple".into(),
        path: APPLE_PHOTOS_REPO_PATH.into(),
        color: None,
        kind: ExternalRepoKind::ApplePhotos,
        available: true,
    });
    state.loaded_repo = Some("apple".into());
    state.root = Some(PathBuf::from(APPLE_PHOTOS_REPO_PATH));
    state.apple.permission = PhotoPermission::Authorized;
    state.apple.permission_checked = true;
    state.apple.checked_epoch = 9;
    state.apple.scan_epoch = 9;
    state.apple.active = true;
    let old_image = QuietImage {
        rel: "apple-photo/old".into(),
        name: "IMG_OLD.HEIC".into(),
        source_id: "A/L0/OLD".into(),
        ..Default::default()
    };
    state.flat = Rc::new(vec![old_image.clone()]);
    state.phase = QuietGalleryPhase::Ready(Rc::new(QuietGallery {
        total_images: 1,
        uncategorized: vec![old_image],
        ..Default::default()
    }));
    let old_key = (PathBuf::from("apple-photo://A/L0/OLD"), 512u32);
    state
        .apple
        .previews
        .insert("A/L0/OLD".into(), ApplePreviewPhase::Ready(PathBuf::from("preview.jpg")));
    state.thumbs.insert(old_key.clone(), PathBuf::from("old-local-thumb.jpg"));
    assert_eq!(state.thumbs.get(&old_key), Some(PathBuf::from("old-local-thumb.jpg")));
    state.remember_active_snapshot();
    assert!(state.has_snapshot("apple"));
    let (request_gen, cancel) = state
        .apple
        .begin_preview_request_for_entry("A/L0/OLD", true);
    state.apple.previews.insert("A/L0/OLD".into(), ApplePreviewPhase::Loading);

    // 撤权 / 收窄 / 重扫：旧预览、回填缩略图、在途任务与快照一并收回，遮挡保持。
    state.prepare_apple_rescan("apple");
    assert!(cancel.load(Ordering::Relaxed));
    assert!(!state.apple.preview_result_current(request_gen));
    assert!(state.apple.previews.is_empty());
    assert!(state.thumbs.get(&old_key).is_none());
    assert!(
        !state.thumbs.cloud(&old_key)
            && !state.thumbs.failed(&old_key)
            && !state.thumbs.canceled(&old_key)
    );
    assert!(!state.apple.take_preview_backfill("A/L0/OLD"));
    assert!(state.apple.content_unverified(true, 9));
    assert!(!state.apple.entry_verified(9));
    assert!(!state.has_snapshot("apple"));
    assert!(!state.apple.apply_preview_result(
        "A/L0/OLD".into(),
        request_gen,
        crate::bg::AppleFetchOutcome::Ready(PathBuf::from("late.jpg")),
    ));
    assert!(state.apple.previews.is_empty());
}

#[test]
fn library_reset_advances_preview_generation_and_drops_old_library_late_result() {
    use crate::state::quiet::ApplePreviewPhase;
    use std::sync::atomic::Ordering;

    let mut state = quiet_state_for_test();
    let (old_gen, old_cancel) = state.apple.begin_preview_request_for("A/L0/001");
    state.apple.previews.insert("A/L0/001".into(), ApplePreviewPhase::Loading);
    state.reset_for_library();
    assert!(old_cancel.load(Ordering::Relaxed), "换库必须撤销旧库在途请求");
    assert!(!state.apple.preview_result_current(old_gen));
    assert!(state.apple.previews.is_empty());
    // 新库首次请求的代次不会与旧库在途代次相撞；旧库迟到成功回包也绝不落地。
    let (new_gen, _) = state.apple.begin_preview_request_for("A/L0/001");
    assert_ne!(new_gen, old_gen);
    assert!(!state.apple.apply_preview_result(
        "A/L0/001".into(),
        old_gen,
        crate::bg::AppleFetchOutcome::Ready(PathBuf::from("old-library-cache.jpg")),
    ));
    assert!(state.apple.previews.is_empty());
}


#[test]
fn explicit_cloud_entry_arms_small_thumb_backfill_but_auto_preview_does_not() {
    let mut state = ApplePhotosState::default();
    // 普通打开快看 / 详情的自动预览请求不登记回填。
    let (_auto_gen, _auto_cancel) = state.begin_preview_request_for_entry("A/L0/1", false);
    assert!(!state.take_preview_backfill("A/L0/1"));
    assert!(state.preview_backfill_local_id.is_none());
    // 云朵 / 重试显式入口登记当前资产；跨资产不会误触发，取出一次即失效。
    let (_gen, _cancel) = state.begin_preview_request_for_entry("A/L0/1", true);
    assert!(!state.take_preview_backfill("A/L0/2"));
    assert!(state.take_preview_backfill("A/L0/1"));
    assert!(!state.take_preview_backfill("A/L0/1"));
    // 在途请求升级登记、取消 / 切图 / 撤权重扫后清空。
    let _ = state.begin_preview_request_for_entry("A/L0/1", false);
    state.arm_preview_backfill("A/L0/1");
    state.cancel_preview_requests();
    assert!(!state.take_preview_backfill("A/L0/1"));
    let _ = state.begin_preview_request_for_entry("A/L0/1", true);
    state.reset_for_library();
    assert!(!state.take_preview_backfill("A/L0/1"));
}

#[test]
fn apple_small_thumb_derives_real_resized_jpeg_from_cached_preview_and_keeps_existing_local() {
    use crate::bg::apple_thumb::{
        apple_thumb_result, derive_small_thumb_jpeg, preview_path, thumb_path,
    };
    use image::ImageEncoder;

    let mut preview_bytes = Vec::new();
    let pixels = vec![180u8; 1200 * 800 * 3];
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut preview_bytes, 92)
        .write_image(&pixels, 1200, 800, image::ExtendedColorType::Rgb8)
        .unwrap();
    // 纯派生：得到真实缩小后的 JPEG，长边等于目标档且保持宽高比。
    for px in [128u32, 256, 512] {
        let derived = derive_small_thumb_jpeg(&preview_bytes, px).expect("应能从预览派生小图");
        let decoded = image::load_from_memory(&derived).expect("派生结果必须是有效图像");
        assert_eq!(decoded.width().max(decoded.height()), px);
        assert!((decoded.width() as f32 / decoded.height() as f32 - 1.5).abs() < 0.05);
    }
    assert!(derive_small_thumb_jpeg(b"not an image", 256).is_none());

    let tmp = tempfile::tempdir().unwrap();
    let cache_root = tmp.path();
    let local_id = "A/L0/DERIVE";
    let preview = preview_path(cache_root, local_id);
    std::fs::create_dir_all(preview.parent().unwrap()).unwrap();
    std::fs::write(&preview, &preview_bytes).unwrap();
    let dest = thumb_path(cache_root, local_id, 256);
    let returned = apple_thumb_result(local_id, 256, cache_root, None)
        .expect("缺小图时应从成功预览在后台派生");
    assert_eq!(returned, dest);
    let bytes = std::fs::read(&dest).unwrap();
    assert_ne!(bytes, preview_bytes, "小图缓存必须是真实缩小文件而非高清预览原样路径");
    let decoded = image::load_from_memory(&bytes).unwrap();
    assert_eq!(decoded.width().max(decoded.height()), 256);
    assert_eq!(std::fs::read(&preview).unwrap(), preview_bytes, "预览缓存不被改写");

    // 已有本地小图原样保留，不被成功预览替换或重写。
    let local_id = "A/L0/LOCAL";
    let existing_dest = thumb_path(cache_root, local_id, 512);
    std::fs::create_dir_all(existing_dest.parent().unwrap()).unwrap();
    let sentinel = b"existing-local-thumb".to_vec();
    std::fs::write(&existing_dest, &sentinel).unwrap();
    std::fs::write(preview_path(cache_root, local_id), &preview_bytes).unwrap();
    let returned =
        apple_thumb_result(local_id, 512, cache_root, None).expect("已有本地小图应直接复用");
    assert_eq!(returned, existing_dest);
    assert_eq!(std::fs::read(&existing_dest).unwrap(), sentinel);
}

#[test]
fn quiet_rescan_and_library_reset_cancel_auto_thumb_requests() {
    use crate::state::apple_auto::{AppleAutoKey, AppleAutoObserve, AppleAutoScreen, AppleVisibleCard};
    use std::sync::atomic::Ordering;

    let mut state = quiet_state_for_test();
    let screen = AppleAutoScreen {
        layout_key: (0, 3, 1, 0),
        scroll_top_bits: 0,
        viewport_h_bits: 600f32.to_bits(),
        cards: vec![AppleVisibleCard {
            flat_ix: 0,
            local_id: "A/L0/OLD".into(),
            px: 512,
        }],
    };
    let AppleAutoObserve::ArmTimer { token } =
        state.apple.auto.observe(Some(screen.clone()), true, true)
    else {
        panic!("应武装停滚计时");
    };
    assert!(state
        .apple
        .auto
        .after_settle(token, Some(screen), true, true));
    let key = AppleAutoKey::new("A/L0/OLD", 512);
    assert!(state.apple.auto.enqueue(&key));
    let dispatched = state.apple.auto.take_dispatch();
    assert_eq!(dispatched.len(), 1);

    // 权限 / 范围未知或变化走 prepare_apple_rescan：旧自动在途立即取消，迟到回包不再受理。
    state.prepare_apple_rescan("apple");
    assert!(dispatched[0].cancel.load(Ordering::Relaxed));
    assert!(!state.apple.auto.finish_request(&key, dispatched[0].generation));
    assert!(state.apple.auto.queue.is_empty() && state.apple.auto.in_flight.is_empty());
}

#[test]
fn apple_scan_rescan_hide_and_commit_clear_auto_and_thumb_failure_memory() {
    use crate::state::apple_auto::{AppleAutoFailureKind, AppleAutoKey};

    let mut state = quiet_state_for_test();
    let thumb_path = |id: &str| {
        PathBuf::from(format!(
            "{}{id}",
            fullfold_core::quiet_gallery::APPLE_PHOTO_SOURCE_PREFIX
        ))
    };
    let seed = |state: &mut QuietState| {
        let k1 = AppleAutoKey::new("A/L0/INV1", 512);
        let k2 = AppleAutoKey::new("A/L0/INV2", 512);
        state.apple.auto.mark_failed(k1.clone());
        state.apple.auto.record_transient_failure(&k2, AppleAutoFailureKind::Timeout, 1_000);
        state.thumbs.mark_failed((thumb_path("A/L0/INV1"), 512));
        state
            .thumbs
            .mark_retryable_failure((thumb_path("A/L0/INV2"), 512), crate::platform::apple_photos::ThumbErrorKind::Timeout);
    };
    let assert_cleared = |state: &QuietState| {
        assert!(state.apple.auto.failed.is_empty());
        assert_eq!(state.apple.auto.retryable_len(), 0);
        assert!(!state.thumbs.failed(&(thumb_path("A/L0/INV1"), 512)));
        assert!(state.thumbs.failure_kind(&(thumb_path("A/L0/INV2"), 512)).is_none());
    };

    seed(&mut state);
    state.begin_scan_target("apple", true);
    assert_cleared(&state);

    seed(&mut state);
    state.prepare_apple_rescan("apple");
    assert_cleared(&state);

    seed(&mut state);
    state.loaded_repo = Some("apple".into());
    assert!(state.hide_if_loaded("apple"));
    assert_cleared(&state);

    seed(&mut state);
    state.apple.active = true;
    state.loaded_repo = Some("apple".into());
    let gallery = QuietGallery {
        total_images: 1,
        uncategorized: vec![QuietImage {
            rel: "A/L0/INV3".into(),
            source_id: "A/L0/INV3".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    assert!(state.commit_scan("apple", PathBuf::from(APPLE_PHOTOS_REPO_PATH), gallery));
    assert_cleared(&state);
}

#[test]
fn apple_sidebar_section_collapses_all_children_and_keeps_nested_album_state() {
    let mut apple = ApplePhotosState::default();
    assert!(apple.sidebar_expanded);
    assert!(apple.albums_expanded);
    assert!(apple.sidebar_children_visible(true, true, false));
    // 折叠整个「iCloud 照片」分区：我的相簿及其相簿列表全部隐藏。
    apple.sidebar_expanded = false;
    assert!(!apple.sidebar_children_visible(true, true, false));
    assert!(apple.albums_expanded, "整块收起不得改写「我的相簿」二级展开态");
    // 重新展开恢复原来的二级折叠状态；二级收起也不影响整块分区显隐。
    apple.sidebar_expanded = true;
    assert!(apple.sidebar_children_visible(true, true, false));
    apple.albums_expanded = false;
    assert!(apple.sidebar_children_visible(true, true, false));
    // 非选中 / 无权限 / 未核验一律不泄露子项。
    assert!(!apple.sidebar_children_visible(false, true, false));
    assert!(!apple.sidebar_children_visible(true, false, false));
    assert!(!apple.sidebar_children_visible(true, true, true));
}

#[test]
fn apple_activation_plan_prefers_silent_recheck_for_verified_grid() {
    use crate::app::apple_activation::{apple_activation_check_plan, AppleActivationCheck};
    use crate::state::quiet::APPLE_UNVERIFIED_EPOCH;

    // 失焦后切回（前台代际推进）：已核验可读且网格就绪只做后台静默复核。
    assert_eq!(
        apple_activation_check_plan(
            true, false, true, true, true, false, false, false, false
        ),
        AppleActivationCheck::Silent
    );
    // 从系统设置返回（强制复核）同样保留现有网格静默校验，绝不整页重置。
    assert_eq!(
        apple_activation_check_plan(
            true, false, true, true, true, true, false, false, false
        ),
        AppleActivationCheck::Silent
    );
    // 同代已核验 / 已有在途复核 / 同代扫描进行中：不重复派发。
    assert_eq!(
        apple_activation_check_plan(
            true, false, true, true, true, false, true, false, false
        ),
        AppleActivationCheck::Skip
    );
    assert_eq!(
        apple_activation_check_plan(
            true, false, true, true, true, false, false, true, false
        ),
        AppleActivationCheck::Skip
    );
    assert_eq!(
        apple_activation_check_plan(
            true, false, true, true, true, false, false, false, true
        ),
        AppleActivationCheck::Skip
    );
    // 尚无已核验网格：首载/引导沿用原流程；系统设置返回且无网格时清空后核对。
    assert_eq!(
        apple_activation_check_plan(
            true, false, true, false, false, false, false, false, false
        ),
        AppleActivationCheck::Blocking
    );
    assert_eq!(
        apple_activation_check_plan(
            true, false, true, false, false, true, false, false, false
        ),
        AppleActivationCheck::ResetAndCheck
    );
    // 未在 Apple 仓库 / 授权弹窗在途 / 无活动前台会话：不派发。
    for plan in [
        apple_activation_check_plan(
            false, false, true, true, true, false, false, false, false
        ),
        apple_activation_check_plan(
            true, true, true, true, true, false, false, false, false
        ),
        apple_activation_check_plan(
            true, false, false, true, true, false, false, false, false
        ),
    ] {
        assert_eq!(plan, AppleActivationCheck::Skip);
    }

    // 状态层：已核验可读但前台代际滞后时，展示层不被判为「正在检查」遮挡。
    let mut st = ApplePhotosState::default();
    st.permission = PhotoPermission::Authorized;
    st.permission_checked = true;
    st.checked_epoch = 7;
    assert!(st.trusted_readable_content());
    assert!(!st.display_unverified(true));
    // 显式作废（权限/范围变化重扫）后才遮挡，直到新结果落地。
    st.invalidate_content_verification();
    assert_eq!(st.checked_epoch, APPLE_UNVERIFIED_EPOCH);
    assert!(st.display_unverified(true));
    // 已结算的不可读引导同样不因失焦被重置成检查白屏。
    st.permission = PhotoPermission::Denied;
    st.permission_checked = true;
    st.checked_epoch = 7;
    assert!(!st.display_unverified(true));
}

#[test]
fn apple_checked_state_machine_covers_trusted_grid_and_permission_change() {
    use crate::app::apple_activation::{
        AppleCheckedInput, AppleCheckedOutcome, apple_checked_outcome,
        apple_recheck_retry_delay_ms,
    };
    use crate::state::quiet::{AppleCheckAction, APPLE_UNVERIFIED_EPOCH};

    let base = AppleCheckedInput {
        apple_active: true,
        repo_current: true,
        active_foreground_epoch: Some(8),
        epoch: 8,
        checking: Some((8, 3)),
        generation: 3,
        trusted_readable_content: true,
        grid_ready: true,
        scan_running: false,
        has_gallery: true,
        result: Some((PhotoPermission::Authorized, true)),
    };
    // 可信网格 + 权限/范围未变：只刷新代次，不重建画面。
    assert_eq!(
        apple_checked_outcome(&base),
        AppleCheckedOutcome::Action(AppleCheckAction::RevealOnly)
    );
    // 扫描在跑且已有画面：接管；Limited 则取消跨代扫描只展示已核验画面。
    assert_eq!(
        apple_checked_outcome(&AppleCheckedInput {
            scan_running: true,
            ..base
        }),
        AppleCheckedOutcome::Action(AppleCheckAction::AdoptRunningScan)
    );
    assert_eq!(
        apple_checked_outcome(&AppleCheckedInput {
            scan_running: true,
            result: Some((PhotoPermission::Limited, true)),
            ..base
        }),
        AppleCheckedOutcome::Action(AppleCheckAction::CancelScanAndReveal)
    );
    // 权限/范围变化或撤权：必须清空重扫。
    for permission in [PhotoPermission::Limited, PhotoPermission::Denied] {
        assert_eq!(
            apple_checked_outcome(&AppleCheckedInput {
                result: Some((permission, false)),
                ..base
            }),
            AppleCheckedOutcome::Action(AppleCheckAction::Settle)
        );
    }
    // 后台拥塞：可信网格保留旧画面并退避补查；无可信网格才进入错误态。
    assert_eq!(
        apple_checked_outcome(&AppleCheckedInput {
            result: None,
            ..base
        }),
        AppleCheckedOutcome::DeferredRetry
    );
    assert_eq!(
        apple_checked_outcome(&AppleCheckedInput {
            result: None,
            trusted_readable_content: false,
            ..base
        }),
        AppleCheckedOutcome::BusyError
    );
    // 非当前仓库/扫描代次/前台代际/非在途核验：一律忽略。
    for stale in [
        AppleCheckedInput {
            apple_active: false,
            ..base
        },
        AppleCheckedInput {
            repo_current: false,
            ..base
        },
        AppleCheckedInput {
            active_foreground_epoch: None,
            ..base
        },
        AppleCheckedInput {
            active_foreground_epoch: Some(9),
            ..base
        },
        AppleCheckedInput {
            checking: Some((8, 2)),
            ..base
        },
    ] {
        assert_eq!(apple_checked_outcome(&stale), AppleCheckedOutcome::Ignore);
    }

    // 退避毫秒数受控递增并封顶。
    assert_eq!(apple_recheck_retry_delay_ms(1), 1_000);
    assert_eq!(apple_recheck_retry_delay_ms(2), 2_000);
    assert_eq!(apple_recheck_retry_delay_ms(3), 4_000);
    assert_eq!(apple_recheck_retry_delay_ms(6), 30_000);
    assert_eq!(apple_recheck_retry_delay_ms(200), 30_000);

    // 状态层：RevealOnly 只刷新代次与计数，不动选区/锚点/滚动与 Ready 画面指针。
    let mut state = quiet_state_for_test();
    state.apple.active = true;
    state.apple.permission = PhotoPermission::Authorized;
    state.apple.permission_checked = true;
    state.apple.checked_epoch = 7;
    state.apple.count_epoch = Some(7);
    let img = QuietImage {
        rel: "apple-photo/keep".into(),
        name: "IMG_KEEP.HEIC".into(),
        source_id: "A/L0/KEEP".into(),
        ..Default::default()
    };
    state.flat = Rc::new(vec![img.clone()]);
    state.phase = QuietGalleryPhase::Ready(Rc::new(QuietGallery {
        total_images: 1,
        uncategorized: vec![img],
        ..Default::default()
    }));
    let before = match &state.phase {
        QuietGalleryPhase::Ready(gallery) => Rc::clone(gallery),
        _ => panic!("前置状态应为 Ready"),
    };
    state.selection = vec!["apple-photo/keep".into()];
    state.anchor_rel = Some("apple-photo/keep".into());
    state.pending_scroll_y = Some(320.0);
    state.scroll.set_offset(gpui_kit::point(
        gpui_kit::px(0.),
        gpui_kit::px(-320.),
    ));
    let scroll_before = state.scroll_top();
    assert!(scroll_before > 0.0);
    assert!(!state.apple.apply_checked_action(8, AppleCheckAction::RevealOnly, true));
    assert_eq!(state.apple.checked_epoch, 8);
    assert_eq!(state.apple.count_epoch, Some(8));
    assert!(state.apple.live_verified(true, Some(8)));
    assert_eq!(state.selection, vec!["apple-photo/keep".to_string()]);
    assert_eq!(state.anchor_rel.as_deref(), Some("apple-photo/keep"));
    assert_eq!(state.pending_scroll_y, Some(320.0));
    assert_eq!(state.scroll_top(), scroll_before);
    assert!(matches!(
        &state.phase,
        QuietGalleryPhase::Ready(gallery) if Rc::ptr_eq(gallery, &before)
    ));

    // AdoptRunningScan 接管扫描代际与计数，同样不清空选区/滚动。
    assert!(!state.apple.apply_checked_action(8, AppleCheckAction::AdoptRunningScan, true));
    assert_eq!(state.apple.scan_epoch, 8);
    assert_eq!(state.apple.count_epoch, Some(8));
    assert_eq!(state.selection, vec!["apple-photo/keep".to_string()]);
    assert_eq!(state.scroll_top(), scroll_before);
    // CancelScanAndReveal 要求调用方取消在途扫描，但仍保留已验证画面与选区。
    assert!(state.apple.apply_checked_action(8, AppleCheckAction::CancelScanAndReveal, true));
    assert_eq!(state.selection, vec!["apple-photo/keep".to_string()]);
    assert_eq!(state.scroll_top(), scroll_before);

    // 权限变化/撤权：清空列表、选区、锚点、待恢复滚动并进入遮挡重扫。
    state.prepare_apple_rescan("apple");
    assert!(state.selection.is_empty());
    assert!(state.anchor_rel.is_none());
    assert_eq!(state.pending_scroll_y, None);
    assert!(state.flat.is_empty());
    assert!(matches!(state.phase, QuietGalleryPhase::Loading));
    assert_eq!(state.apple.checked_epoch, APPLE_UNVERIFIED_EPOCH);
    assert!(state.apple.display_unverified(true));
    assert!(!state.apple.live_verified(true, Some(8)));
}

#[test]
fn verified_apple_grid_survives_blur_and_silent_unchanged_recheck() {
    use crate::app::apple_activation::{apple_activation_check_plan, AppleActivationCheck};
    use crate::state::quiet::AppleCheckAction;
    use crate::ui::quiet_gallery_view::QuietRepo;

    let mut state = quiet_state_for_test();
    state.repos.push(QuietRepo {
        id: "apple".into(),
        name: "Apple".into(),
        path: APPLE_PHOTOS_REPO_PATH.into(),
        color: None,
        kind: ExternalRepoKind::ApplePhotos,
        available: true,
    });
    state.loaded_repo = Some("apple".into());
    state.root = Some(PathBuf::from(APPLE_PHOTOS_REPO_PATH));
    state.apple.active = true;
    state.apple.permission = PhotoPermission::Authorized;
    state.apple.permission_checked = true;
    state.apple.checked_epoch = 7;
    state.apple.scan_epoch = 7;
    state.apple.count_epoch = Some(7);
    let img = QuietImage {
        rel: "apple-photo/keep".into(),
        name: "IMG_KEEP.HEIC".into(),
        source_id: "A/L0/KEEP".into(),
        ..Default::default()
    };
    state.flat = Rc::new(vec![img.clone()]);
    state.phase = QuietGalleryPhase::Ready(Rc::new(QuietGallery {
        total_images: 1,
        uncategorized: vec![img],
        ..Default::default()
    }));
    let before = match &state.phase {
        QuietGalleryPhase::Ready(gallery) => Rc::clone(gallery),
        _ => panic!("前置状态应为 Ready"),
    };
    state.selection = vec!["apple-photo/keep".into()];
    state.anchor_rel = Some("apple-photo/keep".into());
    state.pending_scroll_y = Some(180.0);

    // 失焦（active_foreground_epoch = None）：展示不白屏，但严格动作门拦截。
    assert!(!state.apple.display_unverified(true));
    assert!(state.apple.trusted_readable_content());
    assert!(!state.apple.live_verified(true, None));
    assert!(!state.apple.live_verified(true, Some(8)));
    assert_eq!(state.phase.total(), Some(1));

    // 切回前台（新前台代际）：静默复核在途时严格门拦截，画面/选区/滚动保持。
    let plan = apple_activation_check_plan(
        true, false, true, true, true, false, false, false, false,
    );
    assert_eq!(plan, AppleActivationCheck::Silent);
    state.apple.checking = Some((8, 3));
    assert!(!state.apple.live_verified(true, Some(8)));
    assert!(!state.apple.display_unverified(true));
    assert_eq!(state.selection, vec!["apple-photo/keep".to_string()]);
    assert_eq!(state.anchor_rel.as_deref(), Some("apple-photo/keep"));
    assert_eq!(state.pending_scroll_y, Some(180.0));
    assert!(matches!(
        &state.phase,
        QuietGalleryPhase::Ready(gallery) if Rc::ptr_eq(gallery, &before)
    ));

    // 核验未变化：只刷新代次与计数，不重建/清空网格、选区或滚动。
    assert!(!state.apple.apply_checked_action(8, AppleCheckAction::RevealOnly, true));
    assert_eq!(state.apple.checked_epoch, 8);
    assert_eq!(state.apple.count_epoch, Some(8));
    assert!(state.apple.live_verified(true, Some(8)));
    assert!(!state.apple.display_unverified(true));
    assert_eq!(state.selection, vec!["apple-photo/keep".to_string()]);
    assert_eq!(state.anchor_rel.as_deref(), Some("apple-photo/keep"));
    assert_eq!(state.pending_scroll_y, Some(180.0));
    assert!(matches!(
        &state.phase,
        QuietGalleryPhase::Ready(gallery) if Rc::ptr_eq(gallery, &before)
    ));

    // 静默复核被后台拥塞拒绝（result=None）：保留旧网格不白屏，但 checked_epoch
    // 不冒充当前前台代际，待补查期间严格门保持拦截并进入受控退避。
    state.apple.checking = Some((9, 4));
    let (attempt, token) = state.apple.defer_recheck_after_congestion();
    assert_eq!(attempt, 1);
    assert!(token > 0);
    assert!(state.apple.checking.is_none());
    assert!(state.apple.recheck_retry_pending());
    assert_eq!(state.apple.checked_epoch, 8);
    assert!(!state.apple.live_verified(true, Some(9)));
    assert!(!state.apple.display_unverified(true));
    assert_eq!(state.phase.total(), Some(1));
    assert_eq!(state.selection, vec!["apple-photo/keep".to_string()]);
    assert_eq!(state.pending_scroll_y, Some(180.0));

    // 权限变化/撤权：清空旧网格、选区与滚动并重新扫描，遮挡立即生效。
    state.prepare_apple_rescan("apple");
    assert!(state.apple.display_unverified(true));
    assert_eq!(state.phase.total(), None);
    assert!(state.selection.is_empty());
    assert_eq!(state.pending_scroll_y, None);
    assert!(!state.apple.recheck_retry_pending());
}
