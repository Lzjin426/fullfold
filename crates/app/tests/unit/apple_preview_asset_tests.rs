//! iCloud 实况静态预览状态语义、预览缓存分辨率校验与 O(1) 白名单回归。

use std::path::PathBuf;

use crate::PreviewAssetState;
use crate::state::quiet::ApplePreviewPhase;
use crate::state::quiet::AppleAllowedIndex;
use crate::platform::apple_photos::ThumbOutcome;
use crate::platform::apple_photos::preview_cache::{
    expected_preview_max_dim, expected_preview_target_max_dim, jpeg_dimensions,
    preview_cache_reusable, reuse_or_discard_preview_cache,
};
use crate::platform::apple_photos::synthetic_preview::preview_jpeg;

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


#[::core::prelude::v1::test]
fn small_original_preview_cache_reuses_original_size_without_rebuild_loop() {
    // 小原图目标边取 min(1024, 原图最长边)：800×600 → 800，640×480 → 640，
    // 1×1 → 1；0 尺寸沿用旧规则；交换宽高仍按最长边。
    assert_eq!(expected_preview_target_max_dim(800, 600), 800);
    assert_eq!(expected_preview_target_max_dim(600, 800), 800);
    assert_eq!(expected_preview_target_max_dim(640, 480), 640);
    assert_eq!(expected_preview_target_max_dim(1, 1), 1);
    assert_eq!(expected_preview_target_max_dim(0, 0), 1024);
    assert_eq!(expected_preview_target_max_dim(800, 0), 1024);
    assert_eq!(expected_preview_target_max_dim(0, 2000), 1024);
    assert_eq!(expected_preview_target_max_dim(0, 8000), 1024);
    assert_eq!(expected_preview_target_max_dim(2000, 0), 1024);
    assert_eq!(expected_preview_target_max_dim(4032, 3024), 4032);
    assert_eq!(expected_preview_target_max_dim(3024, 4032), 4032);
    assert_eq!(expected_preview_target_max_dim(4096, 3024), 4096);
    assert_eq!(expected_preview_target_max_dim(8000, 6000), 4096);

    let base = temp_case("small-original");
    let path = base.join("previews").join("hash.jpg");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();

    // 小原图 800×600 的预览就是原尺寸：必须复用，不删除、不触发重建。
    write_jpeg(&path, 800, 600);
    assert!(preview_cache_reusable(&path, 800, 600));
    assert!(reuse_or_discard_preview_cache(&path, 800, 600));
    assert!(path.is_file(), "小原图同尺寸预览不得被误删");

    // 95% 容许边界：原图 800×600 期望 800，760（95%）复用，759 拒绝重建。
    write_jpeg(&path, 760, 570);
    assert!(preview_cache_reusable(&path, 800, 600));
    write_jpeg(&path, 759, 569);
    assert!(!preview_cache_reusable(&path, 800, 600));
    assert!(!reuse_or_discard_preview_cache(&path, 800, 600));
    assert!(!path.is_file());

    // 小原图相同尺寸与 1×1 极小图复用。
    write_jpeg(&path, 640, 480);
    assert!(reuse_or_discard_preview_cache(&path, 640, 480));
    assert!(path.is_file());
    write_jpeg(&path, 1, 1);
    assert!(preview_cache_reusable(&path, 1, 1));
    assert!(reuse_or_discard_preview_cache(&path, 1, 1));
    assert!(path.is_file());

    // 小原图磁盘低清文件仍拒复用并删除重建（期望 min(1024,800)=800）。
    write_jpeg(&path, 512, 384);
    assert!(!preview_cache_reusable(&path, 800, 600));
    assert!(!reuse_or_discard_preview_cache(&path, 800, 600));
    assert!(!path.is_file());
    write_jpeg(&path, 300, 225);
    assert!(!reuse_or_discard_preview_cache(&path, 800, 600));
    assert!(!path.is_file());

    // 原图尺寸 0/无效：沿用旧规则（下限 1024）。
    write_jpeg(&path, 512, 384);
    assert!(!preview_cache_reusable(&path, 0, 0));
    assert!(!reuse_or_discard_preview_cache(&path, 0, 0));
    assert!(!path.is_file());
    write_jpeg(&path, 1024, 768);
    assert!(preview_cache_reusable(&path, 0, 0));
    assert!(reuse_or_discard_preview_cache(&path, 0, 0));
    assert!(path.is_file());

    // 大图低清仍拒复用；大图达标与宽高交换可复用。
    write_jpeg(&path, 512, 384);
    assert!(!preview_cache_reusable(&path, 4032, 3024));
    assert!(!reuse_or_discard_preview_cache(&path, 4032, 3024));
    assert!(!path.is_file());
    write_jpeg(&path, 1024, 768);
    assert!(reuse_or_discard_preview_cache(&path, 1024, 768));
    assert!(path.is_file());
    write_jpeg(&path, 800, 600);
    assert!(preview_cache_reusable(&path, 600, 800));
    let _ = std::fs::remove_dir_all(base);
}

#[::core::prelude::v1::test]
fn request_or_reuse_small_original_preview_stays_ready_without_new_request() {
    use crate::state::quiet::{ApplePhotosState, ApplePreviewRequestAction as Action};

    let base = temp_case("request-small-original");
    let dest = base.join("previews").join("asset.jpg");
    std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
    // 800×600 小原图，预览文件保持 800×600 原尺寸。
    write_jpeg(&dest, 800, 600);
    let local_id = "A/L0/SMALL";
    let mut state = ApplePhotosState::default();
    state
        .previews
        .insert(local_id.to_string(), ApplePreviewPhase::Ready(dest.clone()));

    match state.request_or_reuse_preview(local_id, &dest, 800, 600, false, false) {
        Action::Reuse { path, from_ready } => {
            assert_eq!(path, dest);
            assert!(from_ready);
        }
        other => panic!("小原图同尺寸预览必须复用，不得循环重建：{other:?}"),
    }
    assert!(dest.is_file(), "复用不得删除预览文件");
    assert_eq!(
        state.previews.get(local_id),
        Some(&ApplePreviewPhase::Ready(dest.clone())),
        "复用后必须保持 Ready，不能退回 Loading/占位"
    );
    assert!(
        state.preview_request_local_id.is_none(),
        "复用不得登记新的后台预览请求"
    );
    let generation_after_first = state.preview_generation;
    // 下一帧再次触发（同资产）仍复用且不推进代际。
    match state.request_or_reuse_preview(local_id, &dest, 800, 600, false, false) {
        Action::Reuse { path, from_ready } => {
            assert_eq!(path, dest);
            assert!(from_ready);
        }
        other => panic!("下一帧仍应复用 Ready 预览：{other:?}"),
    }
    assert_eq!(
        state.preview_generation, generation_after_first,
        "稳定复用后不得反复推进请求代际"
    );
    let _ = std::fs::remove_dir_all(base);
}

#[::core::prelude::v1::test]
fn generated_previews_match_target_and_reuse_next_frame_across_dimension_matrix() {
    use crate::state::quiet::{ApplePhotosState, ApplePreviewRequestAction as Action};

    let cases: [(u32, u32); 9] = [
        (0, 0),
        (0, 800),
        (800, 0),
        (0, 2000),
        (0, 8000),
        (2000, 0),
        (1, 1),
        (800, 600),
        (4032, 3024),
    ];
    for (index, (width, height)) in cases.into_iter().enumerate() {
        let expected = expected_preview_target_max_dim(width, height);
        if width == 0 || height == 0 {
            assert_eq!(
                expected, 1024,
                "任一维为 0 必须统一回退默认 1024 目标，不得取另一维大值"
            );
        } else {
            assert_eq!(
                expected,
                expected_preview_max_dim(width, height).min(width.max(height)),
                "正尺寸目标边不得超过原图最长边"
            );
        }

        let base = temp_case(&format!("generated-matrix-{index}"));
        let dest = base.join("previews").join("asset.jpg");
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        let local_id = format!("SYN/LOCAL/{index:04}");

        // 请求路径保留原始 0/无效尺寸（不得改成 1×1）/compare 同源透传。
        let mut send_state = ApplePhotosState::default();
        match send_state.request_or_reuse_preview(&local_id, &dest, width, height, false, false) {
            Action::Send {
                width: sent_w,
                height: sent_h,
                ..
            } => assert_eq!(
                (sent_w, sent_h),
                (width, height),
                "预览请求必须保留原始尺寸，不得悄悄改成 1×1 再生成 16px"
            ),
            other => panic!("无缓存应发起预览请求：{other:?}"),
        }

        // 真实调用合成生成函数落盘，验证输出最长边达成校验期望。
        let bytes = match preview_jpeg(&local_id, width, height, None) {
            ThumbOutcome::Ready(bytes) => bytes,
            other => panic!("合成预览生成必须成功：{other:?}"),
        };
        std::fs::write(&dest, &bytes).expect("write generated preview");
        let (fw, fh) = jpeg_dimensions(&dest).expect("generated preview must be jpeg");
        let long_edge = fw.max(fh);
        assert!(
            long_edge as f64 >= expected as f64 * 0.95,
            "生成文件 {fw}x{fh} 最长边 {long_edge} 未达期望目标 {expected} 的 95%"
        );
        assert!(
            preview_cache_reusable(&dest, width, height),
            "实际生成文件必须能通过复用校验，否则会循环删除重建"
        );

        // 模拟后台 Ready 落态：下一帧复用且不重发请求。
        let mut ready_state = ApplePhotosState::default();
        ready_state
            .previews
            .insert(local_id.clone(), ApplePreviewPhase::Ready(dest.clone()));
        match ready_state.request_or_reuse_preview(&local_id, &dest, width, height, false, false) {
            Action::Reuse { path, from_ready } => {
                assert_eq!(path, dest);
                assert!(from_ready);
            }
            other => panic!("真实生成预览必须复用，不得循环重建：{other:?}"),
        }
        assert!(dest.is_file(), "复用不得删除真实生成的预览文件");
        assert_eq!(
            ready_state.previews.get(&local_id),
            Some(&ApplePreviewPhase::Ready(dest.clone())),
            "复用后必须保持 Ready"
        );
        assert!(
            ready_state.preview_request_local_id.is_none(),
            "复用不得登记新请求"
        );
        let generation = ready_state.preview_generation;
        match ready_state.request_or_reuse_preview(&local_id, &dest, width, height, false, false) {
            Action::Reuse { path, from_ready } => {
                assert_eq!(path, dest);
                assert!(from_ready);
            }
            other => panic!("下一帧仍应复用：{other:?}"),
        }
        assert_eq!(ready_state.preview_generation, generation);
        assert!(dest.is_file());

        // 期望目标 > 538 时，512×384 旧低清文件仍拒复用并删除重建。
        if expected > 538 {
            write_jpeg(&dest, 512, 384);
            assert!(!preview_cache_reusable(&dest, width, height));
            assert!(!reuse_or_discard_preview_cache(&dest, width, height));
            assert!(!dest.is_file());
        }
        let _ = std::fs::remove_dir_all(base);
    }
}
