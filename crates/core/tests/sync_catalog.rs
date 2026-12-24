//! catalog 数据模型/校验/分片/图库构建与 512px 预览生成回归测试。

use std::fs;
use std::path::Path;

use fullfold_core::sync::*;
use image::{DynamicImage, Rgb, RgbImage, Rgba, RgbaImage};
use serde_json::json;
use tempfile::tempdir;

const LIB: &str = "lib_alice";
const SHA_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SHA_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn item(id: &str) -> CatalogItem {
    CatalogItem {
        id: id.to_string(),
        kind: CatalogItemKind::Image,
        title: "标题".to_string(),
        folders: vec!["fld_inbox".to_string()],
        tags: vec!["示例".to_string()],
        status: CatalogItemStatus::Filed,
        deleted: false,
        added_at_ms: 1_700_000_000_000,
        updated_at_ms: 1_700_000_000_000,
        bytes: 0,
        sha256: None,
        content_sha256: None,
        preview: None,
    }
}

fn manifest(item_count: i64, shards: Vec<CatalogShardRef>) -> CatalogManifest {
    CatalogManifest {
        v: CATALOG_VERSION,
        library_id: LIB.to_string(),
        item_count,
        generated_at_ms: 1_700_000_003_000,
        shards,
    }
}

fn shard_ref(sha: &str, bytes: i64) -> CatalogShardRef {
    CatalogShardRef {
        sha256: sha.to_string(),
        bytes,
    }
}

#[test]
fn manifest_validation_matches_worker_rules() {
    let ok = manifest(1, vec![shard_ref(SHA_A, 10)]);
    validate_catalog_manifest(&ok, Some(LIB)).expect("合法 manifest 必须通过");
    validate_catalog_manifest(&manifest(0, vec![]), None).expect("空目录合法");

    let mut bad = ok.clone();
    bad.v = 2;
    assert!(validate_catalog_manifest(&bad, None).is_err(), "v 必须为 1");
    for id in ["", "lib alice", "lib/1", &"a".repeat(129)] {
        let mut bad = ok.clone();
        bad.library_id = id.to_string();
        assert!(validate_catalog_manifest(&bad, None).is_err(), "library_id 非法：{id}");
    }
    assert!(
        validate_catalog_manifest(&ok, Some("lib_bob")).is_err(),
        "library_id 必须绑定期望库"
    );
    for count in [-1, CATALOG_MAX_SAFE_INTEGER + 1] {
        let mut bad = ok.clone();
        bad.item_count = count;
        assert!(validate_catalog_manifest(&bad, None).is_err(), "item_count 非法：{count}");
    }
    for ts in [-1, CATALOG_MAX_SAFE_INTEGER + 1] {
        let mut bad = ok.clone();
        bad.generated_at_ms = ts;
        assert!(validate_catalog_manifest(&bad, None).is_err(), "generated_at_ms 非法：{ts}");
    }
    assert!(validate_catalog_manifest(&manifest(0, vec![shard_ref(SHA_A, 1)]), None).is_err());
    assert!(validate_catalog_manifest(&manifest(1, vec![]), None).is_err());

    let mut dup = ok.clone();
    dup.item_count = 2;
    dup.shards = vec![shard_ref(SHA_A, 1), shard_ref(SHA_A, 2)];
    assert!(validate_catalog_manifest(&dup, None).is_err(), "分片 sha 不得重复");
    for (sha, bytes) in [
        ("ABCD", 10),
        (&"A".repeat(64), 10),
        (SHA_A, 0),
        (SHA_A, -1),
        (SHA_A, CATALOG_SHARD_MAX_BYTES + 1),
    ] {
        let bad = manifest(1, vec![shard_ref(sha, bytes)]);
        assert!(validate_catalog_manifest(&bad, None).is_err(), "分片引用非法：{sha}/{bytes}");
    }
    let max_ok = manifest(1, vec![shard_ref(SHA_A, CATALOG_SHARD_MAX_BYTES)]);
    validate_catalog_manifest(&max_ok, None).expect("32 MiB 边界合法");

    let many: Vec<CatalogShardRef> = (1..=CATALOG_MAX_SHARDS as u64)
        .map(|i| shard_ref(&format!("{i:064x}"), 1))
        .collect();
    validate_catalog_manifest(&manifest(1, many.clone()), None).expect("4096 分片边界合法");
    let mut too_many = many;
    too_many.push(shard_ref(&format!("{:064x}", CATALOG_MAX_SHARDS + 1), 1));
    assert!(validate_catalog_manifest(&manifest(1, too_many), None).is_err());

    // 严格 JSON 解析：未知字段、缺失字段（含 null 可空字段）与 Worker hasExactKeys 一致。
    let valid_text = canonical_manifest_json(&ok);
    assert_eq!(
        parse_catalog_manifest(valid_text.as_bytes(), Some(LIB)).expect("规范 JSON 解析"),
        ok
    );
    let extra = valid_text.replacen("{\"v\":1,", "{\"extra\":1,\"v\":1,", 1);
    assert!(parse_catalog_manifest(extra.as_bytes(), None).is_err(), "未知字段必须拒绝");
    let missing = format!("{{\"v\":1,\"library_id\":\"{LIB}\",\"item_count\":0,\"shards\":[]}}");
    assert!(parse_catalog_manifest(missing.as_bytes(), None).is_err(), "缺失字段必须拒绝");
    let float = format!(
        "{{\"v\":1,\"library_id\":\"{LIB}\",\"item_count\":1.0,\"generated_at_ms\":0,\"shards\":[]}}"
    );
    assert!(parse_catalog_manifest(float.as_bytes(), None).is_err(), "浮点不是安全整数");
}

#[test]
fn shard_validation_rejects_invalid_items_and_order() {
    let valid = CatalogShard {
        v: CATALOG_SHARD_VERSION,
        library_id: LIB.to_string(),
        items: vec![item("cap_a"), item("cap_b")],
    };
    validate_catalog_shard(&valid, Some(LIB)).expect("合法分片必须通过");

    let mut wrong_v = valid.clone();
    wrong_v.v = 2;
    assert!(validate_catalog_shard(&wrong_v, None).is_err());
    assert!(validate_catalog_shard(&valid, Some("lib_bob")).is_err());
    let mut bad_lib = valid.clone();
    bad_lib.library_id = String::new();
    assert!(validate_catalog_shard(&bad_lib, None).is_err());

    for ids in [vec!["cap_b", "cap_a"], vec!["cap_a", "cap_a"], vec!["cap_a", ""]] {
        let mut bad = valid.clone();
        bad.items = ids.iter().map(|id| item(id)).collect();
        assert!(validate_catalog_shard(&bad, None).is_err(), "顺序非法：{ids:?}");
    }
    let ordered = CatalogShard {
        v: CATALOG_SHARD_VERSION,
        library_id: LIB.to_string(),
        items: vec![item("cap-a"), item("cap_A"), item("cap_Z"), item("cap_b")],
    };
    validate_catalog_shard(&ordered, None).expect("UTF-8 字节序：- < 大写 < 小写");

    let mut boundary = valid.clone();
    boundary.items = (0..10_000).map(|i| item(&format!("i{i:05}"))).collect();
    validate_catalog_shard(&boundary, None).expect("10000 条边界合法");
    boundary.items.push(item("i99999"));
    assert!(validate_catalog_shard(&boundary, None).is_err(), "10001 条必须拒绝");

    let mut bad = item("cap_x");
    bad.folders = (0..65).map(|i| format!("f{i}")).collect();
    assert!(validate_catalog_shard(&shard_with(bad.clone()), None).is_err());
    bad.folders = vec![String::new()];
    assert!(validate_catalog_shard(&shard_with(bad.clone()), None).is_err());
    bad.folders = vec!["f".repeat(129)];
    assert!(validate_catalog_shard(&shard_with(bad.clone()), None).is_err());
    bad.folders = vec!["f".repeat(128)];
    validate_catalog_shard(&shard_with(bad.clone()), None).expect("128 字符文件夹合法");
    bad.folders = vec!["😀".repeat(64)];
    validate_catalog_shard(&shard_with(bad.clone()), None).expect("128 UTF-16 码元合法");
    bad.folders = vec!["😀".repeat(65)];
    assert!(validate_catalog_shard(&shard_with(bad.clone()), None).is_err());
    bad.folders = vec![];
    bad.tags = (0..129).map(|i| format!("t{i}")).collect();
    assert!(validate_catalog_shard(&shard_with(bad.clone()), None).is_err());
    bad.tags = vec!["t".repeat(129)];
    assert!(validate_catalog_shard(&shard_with(bad.clone()), None).is_err());

    for mutate in [
        |value: &mut CatalogItem| value.added_at_ms = -1,
        |value: &mut CatalogItem| value.updated_at_ms = CATALOG_MAX_SAFE_INTEGER + 1,
        |value: &mut CatalogItem| value.bytes = -1,
        |value: &mut CatalogItem| value.sha256 = Some("A".repeat(64)),
        |value: &mut CatalogItem| value.content_sha256 = Some("abc".to_string()),
        |value: &mut CatalogItem| value.id = "cap a".to_string(),
        |value: &mut CatalogItem| {
            value.preview = Some(CatalogPreview {
                sha256: SHA_A.to_string(),
                bytes: 0,
                w: 1,
                h: 1,
                format: CatalogPreviewFormat::Jpeg,
            })
        },
        |value: &mut CatalogItem| {
            value.preview = Some(CatalogPreview {
                sha256: SHA_A.to_string(),
                bytes: CATALOG_SHARD_MAX_BYTES + 1,
                w: 1,
                h: 1,
                format: CatalogPreviewFormat::Jpeg,
            })
        },
        |value: &mut CatalogItem| {
            value.preview = Some(CatalogPreview {
                sha256: SHA_A.to_string(),
                bytes: 1,
                w: 0,
                h: 1,
                format: CatalogPreviewFormat::Jpeg,
            })
        },
        |value: &mut CatalogItem| {
            value.preview = Some(CatalogPreview {
                sha256: SHA_A.to_string(),
                bytes: 1,
                w: 65_536,
                h: 1,
                format: CatalogPreviewFormat::Jpeg,
            })
        },
    ] {
        let mut bad = item("cap_x");
        mutate(&mut bad);
        assert!(validate_catalog_shard(&shard_with(bad), None).is_err());
    }
    let mut edge = item("cap_x");
    edge.preview = Some(CatalogPreview {
        sha256: SHA_A.to_string(),
        bytes: 1,
        w: 65_535,
        h: 1,
        format: CatalogPreviewFormat::Webp,
    });
    validate_catalog_shard(&shard_with(edge), None).expect("预览边界合法");

    // 严格 JSON 解析：字段集合、类型与未知枚举值。
    let text = canonical_shard_json(&valid);
    assert_eq!(
        parse_catalog_shard(text.as_bytes(), Some(LIB)).expect("规范 JSON 解析"),
        valid
    );
    let with_extra = text.replacen("\"preview\":null", "\"preview\":null,\"extra\":1", 1);
    assert!(
        parse_catalog_shard(with_extra.as_bytes(), None).is_err(),
        "条目未知字段必须拒绝"
    );
    let missing_preview = text.replacen(",\"preview\":null", "", 1);
    assert!(
        parse_catalog_shard(missing_preview.as_bytes(), None).is_err(),
        "缺失 preview 键必须拒绝"
    );
    let unknown_kind = text.replacen("\"kind\":\"image\"", "\"kind\":\"gif\"", 1);
    assert!(parse_catalog_shard(unknown_kind.as_bytes(), None).is_err());
    let unknown_status = text.replacen("\"status\":\"filed\"", "\"status\":\"done\"", 1);
    assert!(parse_catalog_shard(unknown_status.as_bytes(), None).is_err());
    let unknown_format = text.replacen("\"preview\":null", "\"preview\":{\"sha256\":\"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\",\"bytes\":1,\"w\":1,\"h\":1,\"format\":\"gif\"}", 1);
    assert!(parse_catalog_shard(unknown_format.as_bytes(), None).is_err());
    let bad_deleted = text.replacen("\"deleted\":false", "\"deleted\":1", 1);
    assert!(parse_catalog_shard(bad_deleted.as_bytes(), None).is_err());
    let extra_top = text.replacen("{\"v\":1,", "{\"extra\":1,\"v\":1,", 1);
    assert!(parse_catalog_shard(extra_top.as_bytes(), None).is_err());
}

fn shard_with(item: CatalogItem) -> CatalogShard {
    CatalogShard {
        v: CATALOG_SHARD_VERSION,
        library_id: LIB.to_string(),
        items: vec![item],
    }
}

#[test]
fn sharding_sorts_splits_and_roundtrips() {
    assert!(build_catalog_shards(LIB, vec![]).expect("空目录").is_empty());
    assert!(build_catalog_shards("lib bad", vec![item("a")]).is_err());
    assert!(build_catalog_shards(LIB, vec![item("a"), item("a")]).is_err());

    let unsorted = vec![item("cap_c"), item("cap_A"), item("cap_b"), item("cap-a")];
    let built = build_catalog_shards(LIB, unsorted).expect("分片");
    assert_eq!(built.len(), 1);
    let ids: Vec<&str> = built[0].0.items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ids, ["cap-a", "cap_A", "cap_b", "cap_c"]);
    let text = canonical_shard_json(&built[0].0);
    assert_eq!(built[0].1.sha256, sha256_hex(text.as_bytes()));
    assert_eq!(built[0].1.bytes, text.len() as i64);
    assert_eq!(catalog_shard_sha256(&built[0].0), built[0].1.sha256);
    let parsed = parse_catalog_shard(text.as_bytes(), Some(LIB)).expect("解析规范分片");
    assert_eq!(parsed, built[0].0);
    validate_catalog_manifest(
        &manifest(4, vec![built[0].1.clone()]),
        Some(LIB),
    )
    .expect("manifest 校验");

    // 512 KiB 目标：大标题触发多分片，单片不超目标且全量有序、可严格解析。
    let mut big: Vec<CatalogItem> = (0..600)
        .map(|i| {
            let mut value = item(&format!("cap_{i:04}"));
            value.title = format!("{:0>4000}", i);
            value
        })
        .collect();
    big.reverse();
    let chunks = build_catalog_shards(LIB, big).expect("大目录分片");
    assert!(chunks.len() >= 2, "应拆成多片");
    let mut all_ids: Vec<String> = Vec::new();
    for (shard, reference) in &chunks {
        let shard_bytes = canonical_shard_json(shard);
        assert!(shard.items.len() <= CATALOG_MAX_ITEMS_PER_SHARD);
        assert!(
            shard_bytes.len() <= CATALOG_SHARD_TARGET_BYTES,
            "单片规范字节 {} 超过 512 KiB 目标",
            shard_bytes.len()
        );
        assert_eq!(reference.bytes, shard_bytes.len() as i64);
        assert_eq!(reference.sha256, sha256_hex(shard_bytes.as_bytes()));
        validate_catalog_shard(shard, Some(LIB)).expect("分片合法");
        parse_catalog_shard(shard_bytes.as_bytes(), Some(LIB)).expect("分片规范 JSON 可解析");
        all_ids.extend(shard.items.iter().map(|i| i.id.clone()));
    }
    let mut expected: Vec<String> = (0..600).map(|i| format!("cap_{i:04}")).collect();
    expected.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
    assert_eq!(all_ids, expected);

    // 极小条目：3000 条仍按目标拆片且可跨片保持全局升序。
    let small: Vec<CatalogItem> = (0..3000)
        .map(|i| {
            let mut value = item(&format!("i{i:05}"));
            value.title.clear();
            value.folders.clear();
            value.tags.clear();
            value
        })
        .collect();
    let chunks = build_catalog_shards(LIB, small).expect("小条目分片");
    assert!(chunks.len() >= 2);
    let mut total = 0usize;
    let mut previous: Option<String> = None;
    for (shard, _) in &chunks {
        assert!(canonical_shard_json(shard).len() <= CATALOG_SHARD_TARGET_BYTES);
        for entry in &shard.items {
            if let Some(prev) = &previous {
                assert!(prev.as_bytes() < entry.id.as_bytes());
            }
            previous = Some(entry.id.clone());
            total += 1;
        }
    }
    assert_eq!(total, 3000);

    // 单条自身超过目标时独占一片（不超过 32 MiB 上限），不与后续条目挤在同一片。
    let mut huge = item("cap_huge");
    huge.title = "x".repeat(600_000);
    let chunks = build_catalog_shards(LIB, vec![huge, item("cap_next")]).expect("超大条目");
    assert_eq!(chunks.len(), 2);
    assert_eq!(chunks[0].0.items.len(), 1);
    assert!(chunks[1].1.bytes <= CATALOG_SHARD_MAX_BYTES);
}

fn write_png(path: &Path, w: u32, h: u32, transparent: bool) -> String {
    fs::create_dir_all(path.parent().expect("父目录")).expect("建目录");
    let image = if transparent {
        let mut img = RgbaImage::from_pixel(w, h, Rgba([200, 100, 50, 255]));
        for y in 0..h {
            for x in 0..(w / 4).max(1) {
                img.put_pixel(x, y, Rgba([0, 0, 0, 0]));
            }
        }
        DynamicImage::ImageRgba8(img)
    } else {
        DynamicImage::ImageRgb8(RgbImage::from_pixel(w, h, Rgb([10, 120, 200])))
    };
    image.save(path).expect("保存测试图");
    sha256_hex(&fs::read(path).expect("读取测试图"))
}

#[test]
fn preview_generation_rules_and_cache() {
    let dir = tempdir().expect("临时目录");
    let root = dir.path();

    // 不透明大图：长边缩至 512，输出 JPEG；缓存第二次读取字节一致。
    let opaque = root.join("src/opaque.png");
    write_png(&opaque, 1024, 512, false);
    let first = generate_preview(root, &opaque, SHA_A, 1000).expect("生成 JPEG 预览");
    assert_eq!(first.format, CatalogPreviewFormat::Jpeg);
    assert_eq!((first.w, first.h), (512, 256));
    assert_eq!(first.sha256, sha256_hex(&first.bytes));
    assert_eq!(first.bytes_len, first.bytes.len());
    assert_eq!(&first.bytes[..2], &[0xFF, 0xD8], "JPEG 魔数");
    let decoded = image::load_from_memory(&first.bytes).expect("解码 JPEG 预览");
    assert_eq!((decoded.width(), decoded.height()), (512, 256));
    let second = generate_preview(root, &opaque, SHA_A, 1000).expect("读取缓存预览");
    assert_eq!(second, first, "缓存命中字节必须与直接生成一致");
    let cache_dir = root.join(".fullfold/cache/thumbs");
    let cached: Vec<_> = fs::read_dir(&cache_dir)
        .expect("缓存目录")
        .map(|entry| entry.expect("缓存项").path())
        .filter(|path| path.to_string_lossy().contains("512"))
        .collect();
    assert_eq!(cached.len(), 1);
    assert_eq!(fs::read(&cached[0]).expect("读取缓存"), first.bytes);

    // 透明大图：输出带 alpha 的 PNG，禁止 JPEG；缩放后仍有透明像素。
    let alpha = root.join("src/alpha.png");
    write_png(&alpha, 800, 400, true);
    let png = generate_preview(root, &alpha, SHA_B, 2000).expect("生成 PNG 预览");
    assert_eq!(png.format, CatalogPreviewFormat::Png);
    assert!(png.format.supports_transparency());
    assert_eq!((png.w, png.h), (512, 256));
    assert_eq!(&png.bytes[..4], b"\x89PNG", "PNG 魔数");
    assert_eq!(png.sha256, sha256_hex(&png.bytes));
    let decoded = image::load_from_memory(&png.bytes).expect("解码 PNG 预览").to_rgba8();
    assert_eq!(decoded.dimensions(), (512, 256));
    assert_eq!(decoded.get_pixel(0, 0).0[3], 0, "透明通道必须保留");

    // 小图不放大。
    let small_opaque = root.join("src/small.png");
    write_png(&small_opaque, 100, 50, false);
    let small = generate_preview(root, &small_opaque, "small-opaque", 3000).expect("小图预览");
    assert_eq!((small.w, small.h), (100, 50));
    assert_eq!(small.format, CatalogPreviewFormat::Jpeg);
    let small_alpha = root.join("src/small-alpha.png");
    write_png(&small_alpha, 80, 40, true);
    let small_png = generate_preview(root, &small_alpha, "small-alpha", 3000).expect("小透明图");
    assert_eq!((small_png.w, small_png.h), (80, 40));
    assert_eq!(small_png.format, CatalogPreviewFormat::Png);

    // 非整数比例等比例缩放：513x300 长边 512 → 512x299。
    let odd = root.join("src/odd.png");
    write_png(&odd, 513, 300, false);
    let odd_preview = generate_preview(root, &odd, "odd", 4000).expect("奇数尺寸预览");
    assert_eq!((odd_preview.w, odd_preview.h), (512, 299));

    // 损坏源：返回错误（由 catalog 构建降级为 preview=null）。
    let broken = root.join("src/broken.png");
    fs::create_dir_all(broken.parent().expect("父目录")).expect("建目录");
    fs::write(&broken, b"not an image").expect("写损坏文件");
    assert!(generate_preview(root, &broken, "broken", 5000).is_err());
}

fn base_item_json(id: &str, kind: &str, title: &str) -> serde_json::Value {
    json!({
        "schema_version": 2,
        "id": id,
        "title": title,
        "note": "",
        "tags": [],
        "folders": [],
        "favorite": false,
        "kind": kind,
        "status": "filed",
        "added_at": "2026-12-01T00:00:00Z",
        "original_filename": "original.png",
        "ext": "png",
        "bytes": 0,
        "width": 0,
        "height": 0,
        "sha256": "",
        "deleted_at": null
    })
}

fn write_json(root: &Path, dir_rel: &str, value: &serde_json::Value) -> String {
    let path = root.join(dir_rel).join("item.json");
    fs::create_dir_all(path.parent().expect("父目录")).expect("建目录");
    let text = serde_json::to_string_pretty(value).expect("序列化 item.json");
    fs::write(&path, &text).expect("写 item.json");
    text
}

#[test]
fn build_catalog_maps_fields_previews_and_is_deterministic() {
    let dir = tempdir().expect("临时库");
    let root = dir.path();

    let img_dir = "2026/2026-12/cap_img";
    let img_sha = write_png(&root.join(img_dir).join("files/original.png"), 320, 240, false);
    let img_len = fs::metadata(root.join(img_dir).join("files/original.png"))
        .expect("元数据")
        .len();
    let mut img = base_item_json("cap_img", "image", "示例图片");
    img["folders"] = json!(["fld_inbox"]);
    img["tags"] = json!(["示例", ""]);
    img["status"] = json!("inbox");
    img["sha256"] = json!(img_sha);
    img["bytes"] = json!(img_len);
    let img_json_before = write_json(root, img_dir, &img);

    let tr_dir = "2026/2026-12/cap_tr";
    let tr_sha = write_png(&root.join(tr_dir).join("files/original.png"), 800, 400, true);
    let mut tr = base_item_json("cap_tr", "image", "透明图");
    tr["sha256"] = json!(tr_sha);
    tr["updated_at"] = json!("2026-12-01T00:00:05Z");
    tr["deleted_at"] = json!("2026-12-02T00:00:00Z");
    write_json(root, tr_dir, &tr);

    let art_dir = "2026/2026-12/cap_art";
    write_png(&root.join(art_dir).join("files/cover.png"), 200, 100, false);
    let mut art = base_item_json("cap_art", "article", "示例剪藏");
    art["original_filename"] = json!("content.md");
    art["ext"] = json!("md");
    art["sha256"] = json!(SHA_A);
    art["bytes"] = json!(123);
    art["cover"] = json!("files/cover.png");
    write_json(root, art_dir, &art);

    let vid_dir = "2026/2026-12/cap_vid";
    write_png(&root.join(vid_dir).join("files/poster.png"), 640, 480, false);
    let mut vid = base_item_json("cap_vid", "video", "示例视频");
    vid["videos"] = json!([{
        "id": "v0",
        "page_url": "https://example.com/v",
        "platform": "generic",
        "poster": "files/poster.png",
        "duration_ms": 1000,
        "width": 640,
        "height": 480,
        "bytes": 0,
        "content_sha256": SHA_B,
        "content_bytes": 5555
    }]);
    vid["cover"] = json!("files/poster.png");
    write_json(root, vid_dir, &vid);

    let render_dir = "2026/2026-12/cap_render";
    write_png(&root.join(render_dir).join("files/render.png"), 100, 50, false);
    let mut render = base_item_json("cap_render", "image", "派生显示图");
    render["ext"] = json!("svg");
    render["render"] = json!("files/render.png");
    render["sha256"] = json!(SHA_A);
    write_json(root, render_dir, &render);

    let bad_dir = "2026/2026-12/cap_bad";
    fs::create_dir_all(root.join(bad_dir).join("files")).expect("建目录");
    fs::write(root.join(bad_dir).join("files/original.png"), b"broken").expect("写坏图");
    let mut bad = base_item_json("cap_bad", "image", "坏图");
    bad["sha256"] = json!(SHA_A);
    write_json(root, bad_dir, &bad);

    let legacy_dir = "2026/2026-12/cap_vlegacy";
    let mut legacy = base_item_json("cap_vlegacy", "video", "旧单槽视频");
    legacy["sha256"] = json!(SHA_B);
    write_json(root, legacy_dir, &legacy);

    // 被排除目录中的 item.json 不进入目录。
    let mut excluded = base_item_json("cap_hidden", "image", "隐藏");
    excluded["sha256"] = json!(SHA_A);
    write_json(root, ".fullfold/hidden/cap_hidden", &excluded);

    let generated = 1_700_000_003_000;
    let first = build_catalog(root, LIB, generated).expect("构建 catalog");
    let second = build_catalog(root, LIB, generated).expect("再次构建 catalog");

    validate_catalog_manifest(&first.manifest, Some(LIB)).expect("manifest 合法");
    assert_eq!(first.manifest.v, CATALOG_VERSION);
    assert_eq!(first.manifest.library_id, LIB);
    assert_eq!(first.manifest.generated_at_ms, generated);
    assert_eq!(first.manifest.item_count, 7);
    assert_eq!(first.manifest.shards.len(), first.shards.len());
    assert_eq!(first.manifest.shards.len(), 1);
    assert_eq!(first.manifest, second.manifest, "相同输入必须生成相同 manifest");
    assert_eq!(
        canonical_shard_json(&first.shards[0]),
        canonical_shard_json(&second.shards[0]),
        "分片字节必须确定"
    );
    assert_eq!(first.previews, second.previews, "预览字节必须确定");
    for (index, shard) in first.shards.iter().enumerate() {
        validate_catalog_shard(shard, Some(LIB)).expect("分片合法");
        let text = canonical_shard_json(shard);
        assert_eq!(first.manifest.shards[index].sha256, sha256_hex(text.as_bytes()));
        assert_eq!(first.manifest.shards[index].bytes, text.len() as i64);
        parse_catalog_shard(text.as_bytes(), Some(LIB)).expect("分片严格解析");
    }
    let ids: Vec<&str> = first.shards[0]
        .items
        .iter()
        .map(|value| value.id.as_str())
        .collect();
    assert_eq!(
        ids,
        [
            "cap_art", "cap_bad", "cap_img", "cap_render", "cap_tr", "cap_vid", "cap_vlegacy"
        ]
    );

    let get = |id: &str| -> &CatalogItem {
        first
            .shards
            .iter()
            .flat_map(|shard| shard.items.iter())
            .find(|value| value.id == id)
            .unwrap_or_else(|| panic!("缺少条目 {id}"))
    };

    let image = get("cap_img");
    assert_eq!(image.kind, CatalogItemKind::Image);
    assert_eq!(image.status, CatalogItemStatus::Inbox);
    assert_eq!(image.added_at_ms, 1_796_083_200_000);
    assert_eq!(image.updated_at_ms, image.added_at_ms, "updated_at 缺失回退 added_at");
    assert_eq!(image.bytes, img_len as i64);
    assert_eq!(image.sha256.as_deref(), Some(img_sha.as_str()));
    assert_eq!(image.content_sha256, None);
    assert_eq!(image.tags, ["示例"], "空标签被过滤");
    let preview = image.preview.as_ref().expect("图片应有预览");
    assert_eq!(preview.format, CatalogPreviewFormat::Jpeg);
    assert_eq!((preview.w, preview.h), (320, 240), "小图不放大");
    let preview_bytes = first.previews.get(&preview.sha256).expect("预览字节");
    assert_eq!(preview.bytes, preview_bytes.len() as i64);
    assert_eq!(sha256_hex(preview_bytes), preview.sha256);

    let transparent = get("cap_tr");
    assert!(transparent.deleted, "deleted_at 非空即回收站");
    assert_eq!(transparent.updated_at_ms, transparent.added_at_ms + 5_000);
    let preview = transparent.preview.as_ref().expect("透明图应有预览");
    assert_eq!(preview.format, CatalogPreviewFormat::Png);
    assert_eq!((preview.w, preview.h), (512, 256));

    let article = get("cap_art");
    assert_eq!(article.kind, CatalogItemKind::Article);
    assert!(article.preview.is_none(), "文章条目 preview 必须为 null");
    assert_eq!(article.sha256.as_deref(), Some(SHA_A));

    let video = get("cap_vid");
    assert_eq!(video.kind, CatalogItemKind::Video);
    assert!(video.sha256.is_none());
    assert_eq!(video.content_sha256.as_deref(), Some(SHA_B));
    assert_eq!(video.bytes, 5555, "video 条目 bytes 优先取 videos[].content_bytes");
    let preview = video.preview.as_ref().expect("视频封面应有预览");
    assert_eq!(preview.format, CatalogPreviewFormat::Jpeg);
    assert_eq!((preview.w, preview.h), (512, 384));

    let render_item = get("cap_render");
    let preview = render_item.preview.as_ref().expect("render 派生图预览");
    assert_eq!((preview.w, preview.h), (100, 50));

    assert!(get("cap_bad").preview.is_none(), "坏图预览降级为 null");
    let legacy_item = get("cap_vlegacy");
    assert_eq!(legacy_item.content_sha256.as_deref(), Some(SHA_B));
    assert_eq!(legacy_item.bytes, 0, "无 videos[].content_bytes 时回退 item.bytes");
    assert!(legacy_item.preview.is_none(), "无封面视频 preview 为 null");

    let referenced: std::collections::BTreeSet<&str> = first
        .shards
        .iter()
        .flat_map(|shard| shard.items.iter())
        .filter_map(|value| value.preview.as_ref())
        .map(|value| value.sha256.as_str())
        .collect();
    assert_eq!(
        first.previews.keys().map(String::as_str).collect::<std::collections::BTreeSet<_>>(),
        referenced,
        "previews 映射仅包含被引用的预览"
    );

    // 只读扫描：不写 Truth、不改 item.json。
    assert_eq!(
        fs::read_to_string(root.join(img_dir).join("item.json")).expect("读 item.json"),
        img_json_before
    );

    assert!(build_catalog(root, "lib bad", generated).is_err());
    assert!(build_catalog(root, LIB, -1).is_err());
    let empty = tempdir().expect("空库");
    let built = build_catalog(empty.path(), LIB, 0).expect("空库构建");
    assert_eq!(built.manifest.item_count, 0);
    assert!(built.manifest.shards.is_empty());
    assert!(built.shards.is_empty());
    assert!(built.previews.is_empty());
}

fn write_jpeg(path: &Path, w: u32, h: u32) -> String {
    fs::create_dir_all(path.parent().expect("父目录")).expect("建目录");
    DynamicImage::ImageRgb8(RgbImage::from_pixel(w, h, Rgb([30, 160, 90])))
        .save(path)
        .expect("保存测试 JPEG");
    sha256_hex(&fs::read(path).expect("读取测试图"))
}

fn catalog_item<'a>(built: &'a BuiltCatalog, id: &str) -> &'a CatalogItem {
    built
        .shards
        .iter()
        .flat_map(|shard| shard.items.iter())
        .find(|value| value.id == id)
        .unwrap_or_else(|| panic!("缺少条目 {id}"))
}

#[test]
fn build_catalog_reads_real_trash_entries_with_preview() {
    let dir = tempdir().expect("临时库");
    let root = dir.path();

    let live_dir = "2026/2026-12/cap_live";
    let live_sha = write_png(&root.join(live_dir).join("files/original.png"), 160, 120, false);
    let mut live = base_item_json("cap_live", "image", "正常条目");
    live["sha256"] = json!(live_sha);
    write_json(root, live_dir, &live);

    // 真实回收站布局：<meta>/trash/<id>/{item.json,files/...}
    let trash_rel = ".fullfold/trash/cap_trash";
    let trash_source = root.join(trash_rel).join("files/original.jpg");
    let trash_sha = write_jpeg(&trash_source, 1024, 512);
    let trash_len = fs::metadata(&trash_source).expect("元数据").len();
    let mut trashed = base_item_json("cap_trash", "image", "回收站图片");
    trashed["folders"] = json!(["fld_inbox"]);
    trashed["tags"] = json!(["回收站"]);
    trashed["status"] = json!("archived");
    trashed["ext"] = json!("jpg");
    trashed["sha256"] = json!(trash_sha);
    trashed["bytes"] = json!(trash_len);
    trashed["deleted_at"] = json!("2026-12-02T00:00:00Z");
    let trashed_json_before = write_json(root, trash_rel, &trashed);

    let render_rel = ".fullfold/trash/cap_trash_render";
    write_png(&root.join(render_rel).join("files/render.png"), 100, 50, false);
    let mut render = base_item_json("cap_trash_render", "image", "回收站派生图");
    render["ext"] = json!("svg");
    render["render"] = json!("files/render.png");
    render["deleted_at"] = json!("2026-12-03T00:00:00Z");
    write_json(root, render_rel, &render);

    let generated = 1_700_000_003_000;
    let first = build_catalog(root, LIB, generated).expect("构建 catalog");
    let second = build_catalog(root, LIB, generated).expect("再次构建 catalog");
    assert_eq!(first.manifest.item_count, 3, "item_count 必须含回收站条目");
    assert_eq!(first.manifest, second.manifest, "输出确定");
    assert_eq!(first.previews, second.previews, "预览字节确定");
    let mut ids: Vec<&str> = first
        .shards
        .iter()
        .flat_map(|shard| shard.items.iter())
        .map(|value| value.id.as_str())
        .collect();
    ids.sort();
    assert_eq!(ids, ["cap_live", "cap_trash", "cap_trash_render"]);
    validate_catalog_manifest(&first.manifest, Some(LIB)).expect("manifest 合法");
    for (index, shard) in first.shards.iter().enumerate() {
        let text = canonical_shard_json(shard);
        validate_catalog_shard(shard, Some(LIB)).expect("分片合法");
        assert_eq!(first.manifest.shards[index].sha256, sha256_hex(text.as_bytes()));
        assert_eq!(first.manifest.shards[index].bytes, text.len() as i64);
    }

    assert!(!catalog_item(&first, "cap_live").deleted);
    let trash = catalog_item(&first, "cap_trash");
    assert!(trash.deleted, "回收站条目 deleted 恒为 true");
    assert_eq!(trash.kind, CatalogItemKind::Image);
    assert_eq!(trash.title, "回收站图片");
    assert_eq!(trash.folders, ["fld_inbox"]);
    assert_eq!(trash.tags, ["回收站"]);
    assert_eq!(trash.status, CatalogItemStatus::Archived);
    assert_eq!(trash.bytes, trash_len as i64);
    assert_eq!(trash.sha256.as_deref(), Some(trash_sha.as_str()));
    let preview = trash.preview.as_ref().expect("回收站图片应有预览");
    let expected = generate_preview(root, &trash_source, "expected-trash-key", 0).expect("对照预览");
    assert_eq!(preview.format, CatalogPreviewFormat::Jpeg);
    assert_eq!((preview.w, preview.h), (512, 256));
    assert_eq!(preview.sha256, expected.sha256);
    assert_eq!(preview.bytes, expected.bytes_len as i64);
    assert_eq!(preview.format, expected.format);
    assert_eq!(preview.w, expected.w);
    assert_eq!(preview.h, expected.h);
    assert_eq!(
        first.previews.get(&preview.sha256).expect("预览字节入表"),
        &expected.bytes
    );

    let render_item = catalog_item(&first, "cap_trash_render");
    assert!(render_item.deleted);
    let render_preview = render_item.preview.as_ref().expect("回收站 render 预览");
    assert_eq!((render_preview.w, render_preview.h), (100, 50));
    assert_eq!(render_preview.format, CatalogPreviewFormat::Jpeg);
    assert!(first.previews.contains_key(&render_preview.sha256));

    // 只读扫描：不写 Truth、不改回收站 item.json。
    assert_eq!(
        fs::read_to_string(root.join(trash_rel).join("item.json")).expect("读 item.json"),
        trashed_json_before
    );
}

#[test]
fn trash_duplicate_id_prefers_canonical_and_trash_path_order() {
    let dir = tempdir().expect("临时库");
    let root = dir.path();

    let dual_dir = "2026/cap_dual";
    let mut canonical = base_item_json("cap_dual", "image", "规范条目");
    canonical["deleted_at"] = json!(null);
    write_json(root, dual_dir, &canonical);
    let mut residue = base_item_json("cap_dual", "image", "残留回收站副本");
    residue["deleted_at"] = json!("2026-12-04T00:00:00Z");
    write_json(root, ".fullfold/trash/cap_dual", &residue);

    // 回收站内部重复 id：按目录相对路径字节序保留首个（a_* < z_*）。
    let mut dup_a = base_item_json("cap_dup", "image", "首个");
    dup_a["deleted_at"] = json!("2026-12-05T00:00:00Z");
    write_json(root, ".fullfold/trash/a_dup", &dup_a);
    let mut dup_z = base_item_json("cap_dup", "image", "次个");
    dup_z["deleted_at"] = json!("2026-12-06T00:00:00Z");
    write_json(root, ".fullfold/trash/z_dup", &dup_z);

    let built = build_catalog(root, LIB, 1_700_000_003_000).expect("构建 catalog");
    assert_eq!(built.manifest.item_count, 2);
    assert_eq!(
        built.shards.iter().map(|shard| shard.items.len()).sum::<usize>(),
        2
    );
    let dual = catalog_item(&built, "cap_dual");
    assert!(!dual.deleted, "规范目录条目优先，deleted 按 item.json");
    assert_eq!(dual.title, "规范条目");
    let dup = catalog_item(&built, "cap_dup");
    assert!(dup.deleted);
    assert_eq!(dup.title, "首个", "回收站内部重复保留路径序首个");
}

#[test]
fn trash_item_without_usable_preview_degrades_to_null() {
    let dir = tempdir().expect("临时库");
    let root = dir.path();

    let mut no_src = base_item_json("cap_nosrc", "image", "无预览源");
    no_src["ext"] = json!("jpg");
    no_src["render"] = json!("files/missing.jpg");
    // 即使 deleted_at 缺失，位于 trash 下也强制 deleted=true。
    write_json(root, ".fullfold/trash/cap_nosrc", &no_src);

    let built = build_catalog(root, LIB, 1_700_000_003_000).expect("构建 catalog");
    assert_eq!(built.manifest.item_count, 1);
    let entry = catalog_item(&built, "cap_nosrc");
    assert!(entry.deleted, "trash 下条目即使缺 deleted_at 也强制 deleted=true");
    assert!(entry.preview.is_none(), "无可用预览源降级为 null");
    assert!(built.previews.is_empty());
}

#[test]
fn trash_preview_rejects_outside_absolute_and_non_files_paths() {
    let dir = tempdir().expect("临时库");
    let root = dir.path().join("lib");
    fs::create_dir_all(&root).expect("建库目录");
    let outside = dir.path().join("outside.jpg");
    write_jpeg(&outside, 1024, 512);
    let abs = outside.to_string_lossy().replace('\\', "/");

    let mut escape = base_item_json("cap_escape", "image", "越界相对路径");
    escape["ext"] = json!("jpg");
    escape["render"] = json!("../../../outside.jpg");
    write_json(&root, ".fullfold/trash/cap_escape", &escape);

    let mut absolute = base_item_json("cap_abs", "image", "绝对路径");
    absolute["ext"] = json!("jpg");
    absolute["render"] = json!(abs);
    write_json(&root, ".fullfold/trash/cap_abs", &absolute);

    let mut non_files = base_item_json("cap_nonfiles", "image", "非 files 路径");
    non_files["ext"] = json!("jpg");
    non_files["render"] = json!("other/x.jpg");
    write_png(
        &root.join(".fullfold/trash/cap_nonfiles/other/x.jpg"),
        100,
        50,
        false,
    );
    write_json(&root, ".fullfold/trash/cap_nonfiles", &non_files);

    let built = build_catalog(&root, LIB, 1_700_000_003_000).expect("构建 catalog 不崩溃");
    assert_eq!(built.manifest.item_count, 3);
    for id in ["cap_escape", "cap_abs", "cap_nonfiles"] {
        let entry = catalog_item(&built, id);
        assert!(entry.deleted, "{id} 应为已删除");
        assert!(entry.preview.is_none(), "{id} 的越界预览源必须被拒绝");
    }
    assert!(built.previews.is_empty(), "未读取库外或 files/ 之外的文件");
}

#[test]
fn build_catalog_reads_legacy_tuxia_trash() {
    let dir = tempdir().expect("临时库");
    let root = dir.path();
    let trash_rel = ".tuxia/trash/cap_legacy";
    write_png(&root.join(trash_rel).join("files/original.png"), 200, 120, false);
    let mut legacy = base_item_json("cap_legacy", "image", "旧库回收站");
    legacy["deleted_at"] = json!("2026-12-07T00:00:00Z");
    write_json(root, trash_rel, &legacy);

    let built = build_catalog(root, LIB, 1_700_000_003_000).expect("构建 catalog");
    assert_eq!(built.manifest.item_count, 1);
    let entry = catalog_item(&built, "cap_legacy");
    assert!(entry.deleted);
    let preview = entry.preview.as_ref().expect("旧库回收站预览");
    assert_eq!((preview.w, preview.h), (200, 120));
}
