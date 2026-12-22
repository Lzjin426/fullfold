//! iCloud 实况静态预览状态语义、预览缓存分辨率校验与 O(1) 白名单回归。

use std::path::PathBuf;

use crate::PreviewAssetState;
use crate::state::quiet::ApplePreviewPhase;
use crate::state::quiet::AppleAllowedIndex;
use crate::platform::apple_photos::{
    expected_preview_max_dim, jpeg_dimensions, preview_cache_reusable,
    reuse_or_discard_preview_cache,
};

fn temp_case(name: &str) -> PathBuf {
    let unique = format!(
        "fullfold-apple-preview-{name}-{}-{}",
        std::process::id(),
        web_time::SystemTime::now()
            .duration_since(web_time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    let dir = std::env::temp_dir().join(unique);
    std::fs::create_dir_all(&dir).expect("mkdir");
    dir
}

fn write_jpeg(path: &std::path::Path, width: u32, height: u32) {
    let image = image::RgbImage::from_pixel(width, height, image::Rgb([120, 140, 160]));
    image.save(path).expect("write jpeg");
}

#[::core::prelude::v1::test]
fn apple_loading_and_error_states_use_underlay_not_ready_thumbnail() {
    let thumb = PathBuf::from("/cache/apple-photos/thumbs/hash-512.jpg");
    let preview = PathBuf::from("/cache/apple-photos/previews/hash.jpg");

    // 高清就绪：Ready 主图是 previews/<hash>.jpg，512 只做 underlay。
    match super::apple_preview_asset_state(
        Some(ApplePreviewPhase::Ready(preview.clone())),
        Some(thumb.clone()),
    ) {
        PreviewAssetState::Ready { path, underlay } => {
            assert_eq!(path, preview);
            assert_eq!(underlay, Some(thumb.clone()));
        }
        other => panic!("Ready 应使用高清预览: {other:?}"),
    }

    for phase in [
        None,
        Some(ApplePreviewPhase::Loading),
        Some(ApplePreviewPhase::CloudOnly),
        Some(ApplePreviewPhase::Failed("boom".to_string())),
        Some(ApplePreviewPhase::Canceled),
        Some(ApplePreviewPhase::Idle),
    ] {
        let state = super::apple_preview_asset_state(phase.clone(), Some(thumb.clone()));
        match state {
            PreviewAssetState::Underlay(path) => assert_eq!(path, thumb),
            other => panic!("{phase:?} 有 512 时不得冒充 Ready.path：{other:?}"),
        }
    }

    // 无缩略图时保持明确加载/缺失状态与可读提示。
    assert!(matches!(
        super::apple_preview_asset_state(Some(ApplePreviewPhase::Loading), None),
        PreviewAssetState::Loading
    ));
    match super::apple_preview_asset_state(Some(ApplePreviewPhase::CloudOnly), None) {
        PreviewAssetState::Missing(msg) => {
            assert_eq!(msg, crate::i18n::t(crate::app::CLOUD_OFFLINE_MESSAGE).to_string());
        }
        other => panic!("离线且无缩略图必须有明确提示: {other:?}"),
    }
    match super::apple_preview_asset_state(
        Some(ApplePreviewPhase::Failed("网络错误".to_string())),
        None,
    ) {
        PreviewAssetState::Missing(msg) => assert_eq!(msg, "网络错误"),
        other => panic!("失败且无缩略图应透出原因: {other:?}"),
    }
}

#[::core::prelude::v1::test]
fn expected_dim_and_jpeg_dimensions_match_photokit_rule() {
    assert_eq!(expected_preview_max_dim(4032, 3024), 4032);
    assert_eq!(expected_preview_max_dim(512, 384), 1024);
    assert_eq!(expected_preview_max_dim(8000, 6000), 4096);
    assert_eq!(expected_preview_max_dim(0, 0), 1024);

    let base = temp_case("dims");
    let file = base.join("sample.jpg");
    write_jpeg(&file, 640, 480);
    assert_eq!(jpeg_dimensions(&file), Some((640, 480)));
    // 非 JPEG 必须拒绝。
    let bad = base.join("bad.jpg");
    std::fs::write(&bad, b"not a jpeg at all").unwrap();
    assert_eq!(jpeg_dimensions(&bad), None);
    let _ = std::fs::remove_dir_all(base);
}

#[::core::prelude::v1::test]
fn low_res_preview_cache_is_rejected_and_rebuilt_while_valid_file_is_reused() {
    let base = temp_case("reuse");
    let path = base.join("previews").join("hash.jpg");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    // 旧低清预览 512×384：原图 1024×768 要求最长边 ≥ 1024*0.95，必须拒绝并删除。
    write_jpeg(&path, 512, 384);
    assert!(!preview_cache_reusable(&path, 1024, 768));
    assert!(!reuse_or_discard_preview_cache(&path, 1024, 768));
    assert!(!path.is_file(), "低清旧预览必须自动删除以触发重建");

    // 达标预览 1024×768：可直接复用且文件保留。
    write_jpeg(&path, 1024, 768);
    assert!(preview_cache_reusable(&path, 1024, 768));
    assert!(reuse_or_discard_preview_cache(&path, 1024, 768));
    assert!(path.is_file());

    // 损坏文件：拒绝并删除。
    std::fs::write(&path, b"corrupt").unwrap();
    assert!(!reuse_or_discard_preview_cache(&path, 1024, 768));
    assert!(!path.is_file());
    let _ = std::fs::remove_dir_all(base);
}

#[::core::prelude::v1::test]
fn apple_allowed_index_is_o1_after_single_build_and_invalidates_on_revision() {
    let make = |source_id: &str, is_video: bool| fullfold_core::quiet_gallery::QuietImage {
        source_id: source_id.to_string(),
        is_video,
        ..Default::default()
    };
    let mut flat = Vec::new();
    flat.push(make("A/L0/1", false));
    flat.push(make("A/L0/2", false));
    flat.push(make("A/L0/3", true));
    flat.push(fullfold_core::quiet_gallery::QuietImage {
        rel: "local.png".to_string(),
        ..Default::default()
    });
    let mut index = AppleAllowedIndex::default();
    index.refresh(5, &flat);
    assert_eq!(index.rebuilds, 1);
    for _ in 0..1_000 {
        index.refresh(5, &flat);
        assert!(index.contains("A/L0/1"));
        assert!(index.contains("A/L0/2"));
        assert!(!index.contains("A/L0/3"), "Apple 视频不进入静态预览白名单");
        assert!(!index.contains("local.png"));
    }
    assert_eq!(index.rebuilds, 1, "同 revision 重复查询不得重建索引");

    flat.pop();
    flat.push(make("A/L0/4", false));
    index.refresh(6, &flat);
    assert_eq!(index.rebuilds, 2, "切换库/Repo/筛选后 revision 变化只重建一次");
    assert!(index.contains("A/L0/4"));
}

#[::core::prelude::v1::test]
fn request_or_reuse_preview_discards_low_res_cache_and_triggers_rebuild() {
    use crate::state::quiet::{ApplePhotosState, ApplePreviewRequestAction as Action};

    let base = temp_case("request-lowres");
    let dest = base.join("previews").join("asset.jpg");
    std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
    // 旧版本/降级留下的 512×384 低清预览（原图 1024×768）。
    write_jpeg(&dest, 512, 384);
    let local_id = "A/L0/1";
    let mut state = ApplePhotosState::default();
    state
        .previews
        .insert(local_id.to_string(), ApplePreviewPhase::Ready(dest.clone()));

    match state.request_or_reuse_preview(local_id, &dest, 1024, 768, false, false) {
        Action::Send {
            generation,
            width,
            height,
            dest: sent_dest,
            cancel,
        } => {
            assert!(generation > 0);
            assert_eq!(generation, state.preview_generation);
            assert_eq!((width, height), (1024, 768));
            assert_eq!(sent_dest, dest);
            assert!(!cancel.load(std::sync::atomic::Ordering::Relaxed));
        }
        other => panic!("低清旧缓存必须被拒绝并触发重建任务：{other:?}"),
    }
    assert!(!dest.is_file(), "低清旧预览文件必须自动删除");
    assert_eq!(
        state.previews.get(local_id),
        Some(&ApplePreviewPhase::Loading),
        "拒绝复用后状态必须进入新代次 Loading"
    );
    assert_eq!(state.preview_active_local_id.as_deref(), Some(local_id));
    assert_eq!(state.preview_request_local_id.as_deref(), Some(local_id));

    // 达标旧缓存直接复用，不发起新请求。
    let base_ok = temp_case("request-valid");
    let dest_ok = base_ok.join("previews").join("asset.jpg");
    std::fs::create_dir_all(dest_ok.parent().unwrap()).unwrap();
    write_jpeg(&dest_ok, 1024, 768);
    let mut ok_state = ApplePhotosState::default();
    ok_state
        .previews
        .insert(local_id.to_string(), ApplePreviewPhase::Ready(dest_ok.clone()));
    match ok_state.request_or_reuse_preview(local_id, &dest_ok, 1024, 768, false, false) {
        Action::Reuse { path, from_ready } => {
            assert_eq!(path, dest_ok);
            assert!(from_ready);
        }
        other => panic!("达标预览应复用而非重建：{other:?}"),
    }
    assert_eq!(
        ok_state.previews.get(local_id),
        Some(&ApplePreviewPhase::Ready(dest_ok.clone())),
        "复用达标缓存不得把状态改成 Loading"
    );
    let generation_after_reuse = ok_state.preview_generation;
    assert!(dest_ok.is_file());
    // 磁盘上已达标但内存未登记：认领为 Ready 并复用，且不发起新请求。
    ok_state.previews.clear();
    match ok_state.request_or_reuse_preview(local_id, &dest_ok, 1024, 768, false, false) {
        Action::Reuse { path, from_ready } => {
            assert_eq!(path, dest_ok);
            assert!(!from_ready);
        }
        other => panic!("磁盘达标预览应被认领复用：{other:?}"),
    }
    assert_eq!(
        ok_state.preview_generation, generation_after_reuse,
        "复用不得推进请求代际"
    );
    assert_eq!(
        ok_state.previews.get(local_id),
        Some(&ApplePreviewPhase::Ready(dest_ok.clone()))
    );
    let _ = std::fs::remove_dir_all(base);
    let _ = std::fs::remove_dir_all(base_ok);
}
