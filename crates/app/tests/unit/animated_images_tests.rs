//! 有界动图解码 / 预算 / 缓存单测。

use super::*;
use crate::media_sniff::png_has_actl;

fn temp_path(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "fullfold-anim-{name}-{}-{}.gif",
        std::process::id(),
        web_time::SystemTime::now()
            .duration_since(web_time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ))
}

fn write_gif(path: &Path, colors: &[[u8; 4]]) {
    let mut bytes = Vec::new();
    {
        let mut encoder = image::codecs::gif::GifEncoder::new_with_speed(&mut bytes, 10);
        for &c in colors {
            let frame = RgbaImage::from_pixel(16, 12, image::Rgba(c));
            encoder
                .encode_frame(image::Frame::from_parts(
                    frame,
                    0,
                    0,
                    image::Delay::from_numer_denom_ms(60, 1),
                ))
                .expect("encode gif");
        }
    }
    std::fs::write(path, bytes).expect("write gif");
}

#[::core::prelude::v1::test]
fn delay_normalization_clamps_zero_and_extremes() {
    assert_eq!(normalize_delay_ms(0), 100);
    assert_eq!(normalize_delay_ms(1), 20);
    assert_eq!(normalize_delay_ms(60), 60);
    assert_eq!(normalize_delay_ms(5000), 1000);
}

#[::core::prelude::v1::test]
fn png_has_actl_detects_apng_only_before_idat() {
    let mut png = Vec::new();
    png.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
    // acTL chunk before IDAT → APNG.
    png.extend_from_slice(&8u32.to_be_bytes());
    png.extend_from_slice(b"acTL");
    png.extend_from_slice(&[0; 8]);
    png.extend_from_slice(&[0, 0, 0, 0]); // crc
    assert!(png_has_actl(&png));
    // 普通 PNG：IHDR → IDAT，acTL 在 IDAT 之后不再算数。
    let mut plain = Vec::new();
    plain.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
    plain.extend_from_slice(&13u32.to_be_bytes());
    plain.extend_from_slice(b"IHDR");
    plain.extend_from_slice(&[0; 13]);
    plain.extend_from_slice(&[0, 0, 0, 0]);
    plain.extend_from_slice(&4u32.to_be_bytes());
    plain.extend_from_slice(b"IDAT");
    plain.extend_from_slice(&[0; 4]);
    plain.extend_from_slice(&[0, 0, 0, 0]);
    assert!(!png_has_actl(&plain));
}

#[::core::prelude::v1::test]
fn animation_budget_reserves_and_releases_hard_bytes() {
    let limiter = AnimationLimiter::new(100, 1);
    let lease = limiter.try_reserve(60).expect("first reserve");
    assert_eq!(limiter.used_bytes(), 60);
    assert!(limiter.try_reserve(50).is_none(), "over hard budget must fail");
    drop(lease);
    assert_eq!(limiter.used_bytes(), 0);
    assert!(limiter.try_reserve(100).is_some());
}

#[::core::prelude::v1::test]
fn active_player_cap_is_enforced() {
    let limiter = AnimationLimiter::new(1024, 2);
    let a = limiter.try_acquire_player().expect("player 1");
    let b = limiter.try_acquire_player().expect("player 2");
    assert!(limiter.try_acquire_player().is_none());
    drop(a);
    assert!(limiter.try_acquire_player().is_some());
    drop(b);
}

#[::core::prelude::v1::test]
fn frame_cache_evicts_by_bytes_and_entry_cap() {
    let limiter = AnimationLimiter::new(10 * 1024 * 1024, 4);
    let make = |color: u8, delay: u32| {
        let frame = RgbaImage::from_pixel(16, 16, image::Rgba([color, 0, 0, 255]));
        Arc::new(AnimatedFrame::new(frame, delay, &limiter).expect("frame"))
    };
    let stamp = FileStamp {
        len: 1,
        modified_ns: 1,
    };
    let path = PathBuf::from("C:/anim/a.gif");
    let mut cache = FrameCache::new(16 * 16 * 4 + 8, 8);
    let f0 = make(1, 50);
    let f1 = make(2, 50);
    let evicted = cache.insert(FrameKey::new(path.clone(), stamp, 0), f0.clone());
    assert!(evicted.is_empty());
    let evicted = cache.insert(FrameKey::new(path.clone(), stamp, 1), f1.clone());
    assert_eq!(evicted.len(), 1, "超过字节预算应淘汰最旧帧");
    assert_eq!(cache.len(), 1);
    assert!(cache.get(&FrameKey::new(path.clone(), stamp, 0)).is_none());
    assert!(cache.get(&FrameKey::new(path, stamp, 1)).is_some());
    assert!(cache.bytes() <= cache.budget);
}

#[::core::prelude::v1::test]
fn producer_streams_frames_and_loops_within_budget() {
    let path = temp_path("loop");
    write_gif(
        &path,
        &[
            [255, 0, 0, 255],
            [0, 255, 0, 255],
            [0, 0, 255, 255],
        ],
    );
    assert_eq!(probe_animated_format(&path), Some(AnimatedFormat::Gif));
    let limiter = AnimationLimiter::new(48 * 1024 * 1024, 2);
    let (tx, rx) = async_channel::bounded(2);
    spawn_producer(path.clone(), tx, limiter.clone());
    let mut seen = Vec::new();
    for _ in 0..4 {
        match rx.recv_blocking().expect("frame message") {
            ProducerMsg::Frame(frame, index) => {
                assert_eq!(frame.delay_ms, 60);
                let px = frame
                    .image
                    .as_bytes(0)
                    .expect("single frame bytes")
                    .chunks_exact(4)
                    .next()
                    .unwrap()
                    .to_vec();
                seen.push((index, px));
            }
            ProducerMsg::Fallback | ProducerMsg::Deferred => panic!("3 帧 GIF 不应回退/暂缓"),
        }
    }
    assert_eq!(seen.iter().map(|(i, _)| *i).collect::<Vec<_>>(), vec![0, 1, 2, 0]);
    // RenderImage 约定 BGRA：红帧为 [0,0,255,255]，蓝帧为 [255,0,0,255]。
    assert_eq!(seen[0].1, vec![0, 0, 255, 255]);
    assert_eq!(seen[1].1, vec![0, 255, 0, 255]);
    assert_eq!(seen[2].1, vec![255, 0, 0, 255]);
    drop(rx);
    let _ = std::fs::remove_file(&path);
}

#[::core::prelude::v1::test]
fn producer_reports_fallback_when_budget_is_exhausted() {
    let path = temp_path("budget");
    write_gif(&path, &[[255, 0, 0, 255], [0, 0, 255, 255]]);
    let limiter = AnimationLimiter::new(16, 1);
    let (tx, rx) = async_channel::bounded(2);
    spawn_producer(path.clone(), tx, limiter);
    match rx.recv_blocking().expect("budget message") {
        ProducerMsg::Deferred => {}
        ProducerMsg::Fallback | ProducerMsg::Frame(..) => {
            panic!("全局预算暂满应返回 Deferred 以便稍后重试")
        }
    }
    let _ = std::fs::remove_file(&path);
}


#[::core::prelude::v1::test]
fn frame_channels_are_swapped_for_bgra_red_and_blue() {
    let limiter = AnimationLimiter::new(1024 * 1024, 1);
    let red = AnimatedFrame::new(
        RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 255])),
        40,
        &limiter,
    )
    .expect("red frame");
    let blue = AnimatedFrame::new(
        RgbaImage::from_pixel(2, 2, image::Rgba([0, 0, 255, 255])),
        40,
        &limiter,
    )
    .expect("blue frame");
    let red_px = red.image.as_bytes(0).expect("red bytes").chunks_exact(4).next().unwrap().to_vec();
    let blue_px = blue.image.as_bytes(0).expect("blue bytes").chunks_exact(4).next().unwrap().to_vec();
    assert_eq!(red_px[0], 0, "红色像素在 BGRA 中 B=0");
    assert_eq!(red_px[2], 255, "红色像素在 BGRA 中 R=255");
    assert_eq!(blue_px[0], 255, "蓝色像素在 BGRA 中 B=255");
    assert_eq!(blue_px[2], 0, "蓝色像素在 BGRA 中 R=0");
}

#[::core::prelude::v1::test]
fn quota_shortage_is_deferred_and_recovers_after_release() {
    let path = temp_path("quota");
    write_gif(&path, &[[10, 20, 30, 255], [40, 50, 60, 255]]);
    let limiter = AnimationLimiter::new(48 * 1024 * 1024, 1);
    let guard = limiter.try_acquire_player().expect("hold only slot");
    let (tx, rx) = async_channel::bounded(1);
    spawn_producer(path.clone(), tx, limiter.clone());
    match rx.recv_blocking().expect("quota message") {
        ProducerMsg::Deferred => {}
        ProducerMsg::Fallback | ProducerMsg::Frame(..) => {
            panic!("并发名额不足应返回 Deferred 而非永久失败")
        }
    }
    drop(guard);
    let (tx2, rx2) = async_channel::bounded(1);
    spawn_producer(path.clone(), tx2, limiter);
    match rx2.recv_blocking().expect("recovered message") {
        ProducerMsg::Frame(frame, 0) => {
            assert_eq!(frame.delay_ms, 60);
        }
        ProducerMsg::Frame(_, _) | ProducerMsg::Fallback | ProducerMsg::Deferred => {
            panic!("释放名额后应恢复解码")
        }
    }
    let _ = std::fs::remove_file(&path);
}

#[::core::prelude::v1::test]
fn shared_evicted_frame_stays_usable_and_drops_cleanly() {
    let limiter = AnimationLimiter::new(10 * 1024 * 1024, 2);
    let stamp = FileStamp { len: 2, modified_ns: 2 };
    let path = PathBuf::from("C:/anim/shared.gif");
    let make = |color: u8| {
        Arc::new(
            AnimatedFrame::new(
                RgbaImage::from_pixel(8, 8, image::Rgba([color, 0, 0, 255])),
                50,
                &limiter,
            )
            .expect("frame"),
        )
    };
    let mut cache = FrameCache::new(8 * 8 * 4, 1);
    let held = make(9);
    assert!(cache.insert(FrameKey::new(path.clone(), stamp, 0), held.clone()).is_empty());
    let evicted = cache.insert(FrameKey::new(path.clone(), stamp, 1), make(10));
    assert_eq!(evicted.len(), 1, "共享缓存超出条目上限应淘汰旧帧");
    assert_eq!(Arc::strong_count(&held), 2, "调用方仍持有被淘汰帧");
    assert!(held.image.as_bytes(0).is_some(), "被淘汰帧在最后引用释放前仍有效");
    drop(evicted);
    drop(held);
    crate::animated_images::clear_pending_image_drops();
}

fn webp_with_chunks(chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let mut body = b"WEBP".to_vec();
    for (tag, payload) in chunks {
        body.extend_from_slice(*tag);
        body.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        body.extend_from_slice(payload);
        if payload.len() % 2 == 1 {
            body.push(0);
        }
    }
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

#[::core::prelude::v1::test]
fn cached_probe_invalidates_when_same_path_file_is_replaced() {
    use crate::media_sniff::{AnimatedKind, AnimationState};
    let path = temp_path("probe-replace").with_extension("webp");
    let static_webp = webp_with_chunks(&[(b"VP8 ", &[0u8; 32])]);
    let animated_webp = webp_with_chunks(&[
        (b"VP8X", &[0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
        (b"ANIM", &[0u8; 6]),
    ]);
    std::fs::write(&path, &static_webp).expect("write static webp");
    assert_eq!(
        cached_animated_probe(&path).expect("probe").state,
        AnimationState::Static
    );
    // 同路径文件内容与长度被替换后，缓存必须失效并重新嗅探。
    std::fs::write(&path, &animated_webp).expect("write animated webp");
    assert_eq!(
        cached_animated_probe(&path).expect("probe").state,
        AnimationState::Animated(AnimatedKind::WebP)
    );
    let _ = std::fs::remove_file(&path);
}
