use std::path::{Path, PathBuf};

use fullfold_core::apple_photos::{ApplePhotoAsset, apple_photo_rel};
use fullfold_core::quiet_gallery::QuietImage;

use crate::PreviewAssetState;
use crate::ui::compare_window::apple::{
    CompareAppleBlock, CompareAppleCancel, CompareAppleNoticeIcon, CompareApplePhase,
    CompareAppleResult, CompareAppleState, QuietComparePath, apple_compare_open_binding_valid,
    classify_quiet_compare_path, compare_activation_should_recheck_apple, compare_apple_asset,
    compare_apple_gate, compare_apple_notice, resolve_apple_compare_index,
};
use crate::ui::compare_window::logic::{compare_apple_key, compare_quiet_key};

fn apple_image(local_id: &str) -> QuietImage {
    ApplePhotoAsset {
        local_id: local_id.to_string(),
        filename: "IMG_0001.HEIC".to_string(),
        width: 4032,
        height: 3024,
        ..Default::default()
    }
    .into_quiet_image()
}

fn plain_image(rel: &str) -> QuietImage {
    QuietImage {
        rel: rel.to_string(),
        name: "a.png".to_string(),
        ..Default::default()
    }
}

fn valid_virtual(hex: &str) -> PathBuf {
    PathBuf::from(format!("apple-photos://library/apple-photo/{hex}"))
}

#[test]
fn apple_virtual_uri_parsing_is_strict_and_never_reads_local_files() {
    let hex = "0123456789abcdef";
    assert_eq!(
        classify_quiet_compare_path(&valid_virtual(hex)),
        QuietComparePath::AppleVirtualRel(format!("apple-photo/{hex}"))
    );
    // Windows 风格分隔符仅作为同一虚拟路径归一，不改变相对路径形状。
    let backslash = PathBuf::from(format!(r"apple-photos://library\apple-photo\{hex}"));
    assert_eq!(
        classify_quiet_compare_path(&backslash),
        QuietComparePath::AppleVirtualRel(format!("apple-photo/{hex}"))
    );
    assert_eq!(
        classify_quiet_compare_path(Path::new("apple-photo://A/L0/1")),
        QuietComparePath::AppleSourceId("A/L0/1".to_string())
    );

    for bad in [
        "apple-photos://evil/apple-photo/0123456789abcdef",
        "apple-photos://library",
        "apple-photos://library/",
        "apple-photos://library/../secret",
        "apple-photos://library/apple-photo/../../secret",
        "apple-photos://library/apple-photo/0123456789abcdef/../../x",
        "apple-photos://library/apple-photo/0123456789abcde",
        "apple-photos://library/apple-photo/0123456789abcdef0",
        "apple-photos://library/apple-photo/0123456789ABCDEF",
        "apple-photos://library/apple-photo/%2e%2e%2fsecret",
        "apple-photos://library/apple-photo/0123456789abcdef?x=1",
        "APPLE-PHOTOS://library/apple-photo/0123456789abcdef",
        r"apple-photos:\\library\apple-photo\0123456789abcdef",
        "apple-photo://",
        "apple-photo://bad\nid",
        "apple-photo:\\\\evil",
    ] {
        assert_eq!(
            classify_quiet_compare_path(Path::new(bad)),
            QuietComparePath::InvalidAppleUri,
            "必须判为非法 Apple 地址：{bad}"
        );
    }

    for local in ["/tmp/local.png", r"C:\Pictures\a.jpg", ".assets/a.png"] {
        assert_eq!(
            classify_quiet_compare_path(Path::new(local)),
            QuietComparePath::Local,
            "普通本地路径行为保持不变：{local}"
        );
    }
    assert!(QuietComparePath::Local.is_local());
    assert!(!classify_quiet_compare_path(&valid_virtual(hex)).is_local());
}

#[test]
fn apple_virtual_uri_resolves_only_against_current_quiet_list() {
    let apple = apple_image("A/L0/1");
    let other = apple_image("A/L0/2");
    let flat = vec![plain_image(".assets/a.png"), apple.clone(), other.clone()];

    let rel_class = classify_quiet_compare_path(&valid_virtual(
        apple.rel.strip_prefix("apple-photo/").unwrap(),
    ));
    assert_eq!(resolve_apple_compare_index(&flat, &rel_class), Some(1));
    let id_class = classify_quiet_compare_path(Path::new(&format!(
        "apple-photo://{}",
        other.source_id
    )));
    assert_eq!(resolve_apple_compare_index(&flat, &id_class), Some(2));

    // 不在当前可见清单的虚拟地址：映射失败（不得回退成文件名猜测/本地路径）。
    let missing_rel = classify_quiet_compare_path(&valid_virtual("ffffffffffffffff"));
    assert_eq!(resolve_apple_compare_index(&flat, &missing_rel), None);
    let missing_id = classify_quiet_compare_path(Path::new("apple-photo://A/L9/9"));
    assert_eq!(resolve_apple_compare_index(&flat, &missing_id), None);

    let local_class = classify_quiet_compare_path(Path::new("/tmp/a.png"));
    assert_eq!(resolve_apple_compare_index(&flat, &local_class), None);
    let invalid = classify_quiet_compare_path(Path::new("apple-photos://library/../a.png"));
    assert_eq!(resolve_apple_compare_index(&flat, &invalid), None);

    // 虚拟相对路径必须与核心生成规则一致。
    assert_eq!(apple.rel, apple_photo_rel(&apple.source_id));
}

#[test]
fn apple_preview_cache_path_is_confined_to_previews_dir() {
    use crate::platform::apple_photos::{is_preview_cache_path, preview_cache_path};

    let root = Path::new("/lib/.fullfold/cache");
    let local_id = "A/L0/1";
    let dest = preview_cache_path(root, local_id);
    let previews = root.join("apple-photos").join("previews");
    assert_eq!(dest.parent(), Some(previews.as_path()));
    assert!(dest.starts_with(&previews));
    assert_eq!(dest.extension().and_then(|e| e.to_str()), Some("jpg"));
    assert!(is_preview_cache_path(root, local_id, &dest));

    // 任意本地路径 / 目录穿越 / 其它资产文件都不得当作该照片的缓存结果。
    assert!(!is_preview_cache_path(root, local_id, Path::new("/etc/passwd")));
    assert!(!is_preview_cache_path(
        root,
        local_id,
        &previews.join("../../evil.jpg")
    ));
    assert!(!is_preview_cache_path(root, local_id, &previews.join("other.jpg")));
    assert!(!is_preview_cache_path(
        root,
        "A/L0/2",
        &dest
    ));

    // localIdentifier 只进入哈希文件名，本身不拼进路径；控制字符/空值一律拒绝。
    let traversal_id = "../../../etc/passwd";
    let traversal_dest = preview_cache_path(root, traversal_id);
    assert!(traversal_dest.starts_with(&previews));
    assert_eq!(traversal_dest.parent(), Some(previews.as_path()));
    assert!(is_preview_cache_path(root, traversal_id, &traversal_dest));
    assert!(!is_preview_cache_path(root, "", &preview_cache_path(root, "")));
    assert!(!is_preview_cache_path(
        root,
        "bad\nid",
        &preview_cache_path(root, "bad\nid")
    ));
}

#[test]
fn apple_state_never_stays_loading_after_matching_results() {
    let mut state = CompareAppleState::default();
    let key = compare_apple_key("A/L0/1");
    let dest = PathBuf::from("/lib/.fullfold/cache/apple-photos/previews/abc.jpg");
    let start = state.begin_loading(&key, "A/L0/1", 100, 80, dest.clone());
    assert_eq!(state.phase(&key), Some(&CompareApplePhase::Loading));

    // 旧代次 / 错资产回包一律丢弃，不得覆盖当前 Loading。
    assert!(state
        .apply_result(
            "A/L0/1",
            start.generation.wrapping_sub(1),
            CompareAppleResult::CloudOnly,
            |_| true
        )
        .is_none());
    assert!(state
        .apply_result("A/L0/2", start.generation, CompareAppleResult::CloudOnly, |_| true)
        .is_none());
    assert_eq!(state.phase(&key), Some(&CompareApplePhase::Loading));

    // Ready 路径必须等于该请求的规范缓存目录且确实落盘，否则明确 Failed。
    let (applied_key, phase) = state
        .apply_result(
            "A/L0/1",
            start.generation,
            CompareAppleResult::Ready(PathBuf::from("/etc/passwd")),
            |_| true,
        )
        .expect("同代回包应落地");
    assert_eq!(applied_key, key);
    assert_eq!(
        phase,
        CompareApplePhase::Failed(crate::i18n::t("无法读取照片图像").to_string())
    );
    assert_eq!(state.phase(&key), Some(&phase));

    let start = state.begin_loading(&key, "A/L0/1", 100, 80, dest.clone());
    let (_, phase) = state
        .apply_result(
            "A/L0/1",
            start.generation,
            CompareAppleResult::Ready(dest.clone()),
            |_| false,
        )
        .unwrap();
    assert!(matches!(phase, CompareApplePhase::Failed(_)));

    let start = state.begin_loading(&key, "A/L0/1", 100, 80, dest.clone());
    let (_, phase) = state
        .apply_result(
            "A/L0/1",
            start.generation,
            CompareAppleResult::Ready(dest.clone()),
            |path| path == dest,
        )
        .unwrap();
    assert_eq!(phase, CompareApplePhase::Ready(dest.clone()));

    let start = state.begin_loading(&key, "A/L0/1", 100, 80, dest.clone());
    let (_, phase) = state
        .apply_result("A/L0/1", start.generation, CompareAppleResult::CloudOnly, |_| true)
        .unwrap();
    assert_eq!(phase, CompareApplePhase::CloudOnly);

    let start = state.begin_loading(&key, "A/L0/1", 100, 80, dest.clone());
    let (_, phase) = state
        .apply_result(
            "A/L0/1",
            start.generation,
            CompareAppleResult::Failed("网络错误".to_string()),
            |_| true,
        )
        .unwrap();
    assert_eq!(phase, CompareApplePhase::Failed("网络错误".to_string()));

    let start = state.begin_loading(&key, "A/L0/1", 100, 80, dest);
    let (_, phase) = state
        .apply_result("A/L0/1", start.generation, CompareAppleResult::Canceled, |_| true)
        .unwrap();
    assert_eq!(phase, CompareApplePhase::Canceled);
}

#[test]
fn apple_cancel_handle_cancels_old_and_current_requests() {
    let mut state = CompareAppleState::default();
    let key = compare_apple_key("A/L0/1");
    let dest = PathBuf::from("/cache/previews/a.jpg");
    let first = state.begin_loading(&key, "A/L0/1", 10, 10, dest.clone());
    assert!(!first.cancel_flag.load(std::sync::atomic::Ordering::Relaxed));
    let second = state.begin_loading(&key, "A/L0/1", 10, 10, dest.clone());
    assert!(
        first.cancel_flag.load(std::sync::atomic::Ordering::Relaxed),
        "新请求必须取消旧一代任务"
    );
    assert!(!second.cancel_flag.load(std::sync::atomic::Ordering::Relaxed));
    let cancel: std::sync::Arc<CompareAppleCancel> = second.cancel.clone();
    cancel.cancel();
    assert!(second.cancel_flag.load(std::sync::atomic::Ordering::Relaxed));

    let third = state.begin_loading(&key, "A/L0/1", 10, 10, dest);
    state.forget(&key);
    assert!(third.cancel_flag.load(std::sync::atomic::Ordering::Relaxed));
    assert!(state.entry(&key).is_none());

    let fourth = state.begin_loading(&key, "A/L0/1", 10, 10, PathBuf::from("/cache/p.jpg"));
    state.clear();
    assert!(fourth.cancel_flag.load(std::sync::atomic::Ordering::Relaxed));
    assert!(state.entry(&key).is_none());
}

#[test]
fn apple_gate_reports_distinct_blocked_reasons() {
    assert_eq!(
        compare_apple_gate(false, true, true, true, true),
        Some(CompareAppleBlock::NotAppleRepo)
    );
    assert_eq!(
        compare_apple_gate(true, true, false, false, true),
        Some(CompareAppleBlock::Permission)
    );
    assert_eq!(
        compare_apple_gate(true, false, false, false, true),
        Some(CompareAppleBlock::Verifying)
    );
    assert_eq!(
        compare_apple_gate(true, true, true, false, true),
        Some(CompareAppleBlock::Verifying)
    );
    assert_eq!(
        compare_apple_gate(true, true, true, true, false),
        Some(CompareAppleBlock::Removed)
    );
    assert_eq!(compare_apple_gate(true, true, true, true, true), None);
}

#[test]
fn apple_notice_assets_and_retry_flags_cover_all_states() {
    assert!(compare_apple_notice(&CompareApplePhase::Ready(PathBuf::from("/a.jpg"))).is_none());

    let loading = compare_apple_notice(&CompareApplePhase::Loading).unwrap();
    assert!(!loading.retry);
    assert_eq!(loading.icon, CompareAppleNoticeIcon::Refresh);

    let cloud = compare_apple_notice(&CompareApplePhase::CloudOnly).unwrap();
    assert!(cloud.retry);
    assert_eq!(cloud.title_key, crate::app::CLOUD_OFFLINE_MESSAGE);
    assert_eq!(cloud.icon, CompareAppleNoticeIcon::Cloud);

    for phase in [
        CompareApplePhase::Canceled,
        CompareApplePhase::Failed("失败原因".to_string()),
        CompareApplePhase::Blocked(CompareAppleBlock::Permission),
        CompareApplePhase::Blocked(CompareAppleBlock::Verifying),
        CompareApplePhase::Blocked(CompareAppleBlock::Removed),
        CompareApplePhase::Blocked(CompareAppleBlock::NotAppleRepo),
    ] {
        let notice = compare_apple_notice(&phase).unwrap();
        assert!(notice.retry, "失败/阻塞态必须可重试：{phase:?}");
    }
    let no_lib = compare_apple_notice(&CompareApplePhase::Blocked(CompareAppleBlock::NoLibrary)).unwrap();
    assert!(!no_lib.retry, "尚未打开图库时重试无意义");
    let permission =
        compare_apple_notice(&CompareApplePhase::Blocked(CompareAppleBlock::Permission)).unwrap();
    assert_eq!(permission.title_key, "需要照片访问权限");
    assert!(permission.detail.is_some());

    let dest = PathBuf::from("/cache/apple-photos/previews/hash.jpg");
    let thumb = PathBuf::from("/cache/apple-photos/thumbs/hash-512.jpg");
    match compare_apple_asset(&CompareApplePhase::Ready(dest.clone()), Some(thumb.clone())) {
        PreviewAssetState::Ready { path, underlay } => {
            assert_eq!(path, dest);
            assert_eq!(underlay, Some(thumb.clone()));
        }
        other => panic!("Ready 应直接显示缓存原图：{other:?}"),
    }
    assert!(matches!(
        compare_apple_asset(&CompareApplePhase::Loading, None),
        PreviewAssetState::Loading
    ));
    match compare_apple_asset(&CompareApplePhase::Loading, Some(thumb.clone())) {
        PreviewAssetState::Ready { path, underlay } => {
            assert_eq!(path, thumb);
            assert!(underlay.is_none());
        }
        other => panic!("加载中有缩略图应先铺缩略图：{other:?}"),
    }
    match compare_apple_asset(&CompareApplePhase::CloudOnly, None) {
        PreviewAssetState::Missing(message) => {
            assert_eq!(
                message,
                crate::i18n::t(crate::app::CLOUD_OFFLINE_MESSAGE).to_string()
            );
        }
        other => panic!("离线且无缩略图应给明确状态：{other:?}"),
    }
    match compare_apple_asset(
        &CompareApplePhase::Blocked(CompareAppleBlock::Removed),
        Some(thumb.clone()),
    ) {
        PreviewAssetState::Missing(_) => {}
        other => panic!("已移除照片不得继续显示旧缩略图：{other:?}"),
    }
    match compare_apple_asset(
        &CompareApplePhase::Blocked(CompareAppleBlock::Permission),
        Some(thumb.clone()),
    ) {
        PreviewAssetState::Missing(_) => {}
        other => panic!("无照片权限时不得继续显示旧缩略图：{other:?}"),
    }
    match compare_apple_asset(
        &CompareApplePhase::Blocked(CompareAppleBlock::Verifying),
        Some(thumb.clone()),
    ) {
        PreviewAssetState::Missing(_) => {}
        other => panic!("权限复核中不得继续显示旧缩略图：{other:?}"),
    }
    match compare_apple_asset(
        &CompareApplePhase::Failed("boom".to_string()),
        Some(thumb.clone()),
    ) {
        PreviewAssetState::Ready { path, .. } => assert_eq!(path, thumb),
        other => panic!("失败时保留已有缩略图作底：{other:?}"),
    }
}

#[test]
fn apple_compare_key_is_separate_from_local_file_key() {
    let apple = compare_apple_key("A/L0/1");
    assert_eq!(apple, "apple:A/L0/1");
    let local = compare_quiet_key(Path::new("/tmp/a.jpg"));
    assert!(local.starts_with("file:"));
    assert_ne!(apple, local);
    assert_ne!(
        compare_quiet_key(Path::new("apple-photos://library/apple-photo/0123456789abcdef")),
        apple
    );
}

#[test]
fn apple_block_all_blocks_pending_and_open_windows_without_losing_retry() {
    let mut state = CompareAppleState::default();
    let loading_key = compare_apple_key("A/L0/1");
    let ready_key = compare_apple_key("A/L0/2");
    let dest = PathBuf::from("/cache/apple-photos/previews/hash.jpg");
    let start = state.begin_loading(&loading_key, "A/L0/1", 100, 80, dest.clone());
    let old_generation = start.generation;
    let _ = state.put_phase(
        &ready_key,
        "A/L0/2",
        50,
        40,
        dest.clone(),
        CompareApplePhase::Ready(dest.clone()),
    );

    // 异步开窗途中权限变化：所有状态项（含未登记窗口的 Loading 项）切入同一终态并取消在途。
    let changed = state.block_all(CompareAppleBlock::Permission);
    assert_eq!(changed.len(), 2);
    assert!(changed
        .iter()
        .any(|(key, phase)| key == &loading_key && phase == &CompareApplePhase::Blocked(CompareAppleBlock::Permission)));
    assert!(changed
        .iter()
        .any(|(key, phase)| key == &ready_key && phase == &CompareApplePhase::Blocked(CompareAppleBlock::Permission)));
    assert!(start.cancel_flag.load(std::sync::atomic::Ordering::Relaxed));
    assert_eq!(
        state.phase(&loading_key),
        Some(&CompareApplePhase::Blocked(CompareAppleBlock::Permission))
    );
    let blocked = state.keys_blocked(CompareAppleBlock::Permission);
    assert_eq!(blocked.len(), 2);
    assert!(blocked.contains(&loading_key) && blocked.contains(&ready_key));

    // 终态保留条目：仍属当前仓库时迟到窗口可安全登记为权限终态，旧代次回包一律丢弃。
    assert!(apple_compare_open_binding_valid(&state, &loading_key, "A/L0/1", true));
    assert!(!apple_compare_open_binding_valid(&state, &loading_key, "A/L0/2", true));
    assert!(!apple_compare_open_binding_valid(&state, &loading_key, "A/L0/1", false));
    assert!(state
        .apply_result("A/L0/1", old_generation, CompareAppleResult::CloudOnly, |_| true)
        .is_none());
    assert_eq!(
        state.phase(&loading_key),
        Some(&CompareApplePhase::Blocked(CompareAppleBlock::Permission))
    );

    // 重试推进新代次可进入有效状态；清空后迟到窗口校验失败（必须移除窗口）。
    let retry = state.begin_loading(&loading_key, "A/L0/1", 100, 80, dest.clone());
    assert_eq!(state.phase(&loading_key), Some(&CompareApplePhase::Loading));
    assert!(apple_compare_open_binding_valid(&state, &loading_key, "A/L0/1", true));
    let (_, phase) = state
        .apply_result(
            "A/L0/1",
            retry.generation,
            CompareAppleResult::Ready(dest.clone()),
            |path| path == dest,
        )
        .expect("重试新代次应可落地");
    assert_eq!(phase, CompareApplePhase::Ready(dest));

    state.clear();
    assert!(!apple_compare_open_binding_valid(&state, &loading_key, "A/L0/1", true));
    assert!(state.entry(&loading_key).is_none());
}

#[test]
fn apple_block_all_verifying_keys_auto_retry_set_only_lists_waiting_entries() {
    let mut state = CompareAppleState::default();
    let key = compare_apple_key("A/L0/1");
    let dest = PathBuf::from("/cache/apple-photos/previews/hash.jpg");
    let start = state.begin_loading(&key, "A/L0/1", 100, 80, dest.clone());
    state.block_all(CompareAppleBlock::Verifying);
    assert_eq!(state.keys_blocked(CompareAppleBlock::Verifying), vec![key.clone()]);
    assert!(state.keys_blocked(CompareAppleBlock::Permission).is_empty());
    assert!(start.cancel_flag.load(std::sync::atomic::Ordering::Relaxed));
}

#[test]
fn apple_compare_activation_only_triggers_recheck_for_active_apple_windows() {
    // 普通主图库 / 外部图片对照窗激活：不触发 Apple 权限复核。
    assert!(!compare_activation_should_recheck_apple(true, false));
    // 失活不触发（失焦仍按原逻辑收起控件与实况）。
    assert!(!compare_activation_should_recheck_apple(false, true));
    assert!(!compare_activation_should_recheck_apple(false, false));
    // Apple 对照窗成为 key：异步触发权限复核。
    assert!(compare_activation_should_recheck_apple(true, true));
}
