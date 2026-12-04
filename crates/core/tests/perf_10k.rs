//! 1 万条假数据的性能基准；默认忽略，手动用 release 跑：
//! `cargo test -p fullfold-core --release --test perf_10k -- --ignored --nocapture`

use std::fs;
use std::path::Path;
use std::time::Instant;

use chrono::{Duration, SecondsFormat, Utc};
use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder};
use fullfold_core::{Backend, Filter, Sort, Fullfold};

const COUNT: usize = 10_000;

fn filter() -> Filter {
    Filter::default()
}

fn png_1x1() -> Vec<u8> {
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(&[128, 128, 128, 255], 1, 1, ExtendedColorType::Rgba8)
        .unwrap();
    bytes
}

fn make_fake_library(root: &Path) {
    let png = png_1x1();
    let palette = [
        "#FF0000", "#FF8000", "#FFFF00", "#00B400", "#00DCDC", "#0000FF", "#8000C8", "#FFFFFF",
    ];
    let base = Utc::now() - Duration::days(900);
    for index in 0..COUNT {
        let added = base + Duration::minutes(index as i64 * 137);
        let id = format!("cap_{index:026}");
        let dir = root
            .join(added.format("%Y").to_string())
            .join(added.format("%Y-%m").to_string())
            .join(&id);
        fs::create_dir_all(dir.join("files")).unwrap();
        fs::write(dir.join("files/original.png"), &png).unwrap();

        let mut tags = Vec::new();
        if index % 2 == 0 {
            tags.push("风景");
        }
        if index % 3 == 0 {
            tags.push("旅行");
        }
        if index % 5 == 0 {
            tags.push("城市");
        }
        let note = if index % 10 == 0 {
            "海边日落，夏日旅行"
        } else {
            ""
        };
        let json = serde_json::json!({
            "schema_version": 1,
            "id": id,
            "title": format!("照片 {index:05} 海边"),
            "note": note,
            "tags": tags,
            "folders": [],
            "favorite": index % 7 == 0,
            "added_at": added.to_rfc3339_opts(SecondsFormat::Millis, true),
            "original_filename": format!("photo_{index:05}.png"),
            "ext": "png",
            "bytes": png.len(),
            "width": 1,
            "height": 1,
            "sha256": format!("{index:064x}"),
            "palette": palette,
            "source_path": null,
            "source_url": null,
            "deleted_at": null
        });
        fs::write(dir.join("item.json"), serde_json::to_vec(&json).unwrap()).unwrap();
    }
}

#[test]
#[ignore = "1 万条性能基准，手动用 release 跑"]
fn perf_10k() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let start = Instant::now();
    make_fake_library(&root);
    println!(
        "造数：{COUNT} 条，耗时 {:.2} s",
        start.elapsed().as_secs_f64()
    );

    let started = Instant::now();
    let backend = Fullfold::open(&root).unwrap();
    let open_elapsed = started.elapsed();
    println!(
        "首次打开（扫描 + 全量重建）：{:.3} s",
        open_elapsed.as_secs_f64()
    );
    assert_eq!(backend.counts().unwrap().all, COUNT);

    let started = Instant::now();
    let mut progress_calls = 0;
    backend
        .rescan(&mut |_| {
            progress_calls += 1;
        })
        .unwrap();
    let rebuild_elapsed = started.elapsed();
    println!(
        "rescan（扫描 + 全量重建）：{:.3} s，进度回调 {progress_calls} 次",
        rebuild_elapsed.as_secs_f64()
    );
    assert_eq!(progress_calls, COUNT);
    assert!(
        rebuild_elapsed.as_secs_f64() < 20.0,
        "索引重建应 < 20s，实际 {:.3}s",
        rebuild_elapsed.as_secs_f64()
    );

    let queries: Vec<(&str, Filter, Sort, usize, usize)> = vec![
        ("空筛选", filter(), Sort::AddedDesc, 0, 100),
        (
            "中文两字 风景",
            Filter {
                text: "风景".to_string(),
                ..filter()
            },
            Sort::AddedDesc,
            0,
            100,
        ),
        (
            "中文四字 海边日落",
            Filter {
                text: "海边日落".to_string(),
                ..filter()
            },
            Sort::AddedDesc,
            0,
            100,
        ),
        (
            "标签 AND",
            Filter {
                tags: vec!["风景".to_string(), "旅行".to_string()],
                ..filter()
            },
            Sort::AddedDesc,
            0,
            100,
        ),
        (
            "颜色筛选",
            Filter {
                colors: vec!["#FF0000".to_string()],
                ..filter()
            },
            Sort::AddedDesc,
            0,
            100,
        ),
        (
            "扩展名",
            Filter {
                exts: vec!["png".to_string()],
                ..filter()
            },
            Sort::AddedDesc,
            0,
            100,
        ),
        (
            "收藏",
            Filter {
                favorite: true,
                ..filter()
            },
            Sort::AddedDesc,
            0,
            100,
        ),
        (
            "未分类",
            Filter {
                uncategorized: true,
                ..filter()
            },
            Sort::AddedDesc,
            0,
            100,
        ),
        ("按标题排序", filter(), Sort::TitleAsc, 0, 100),
        ("按大小排序", filter(), Sort::SizeDesc, 0, 100),
        ("深分页", filter(), Sort::AddedDesc, 5_000, 100),
    ];

    let mut all_micros: Vec<f64> = Vec::new();
    for (name, filter, sort, offset, limit) in queries {
        // 预热一次，再测 10 次。
        let warm = backend.query(&filter, sort, offset, limit).unwrap();
        std::hint::black_box(warm.total);
        let mut samples = Vec::new();
        for _ in 0..10 {
            let started = Instant::now();
            let page = backend.query(&filter, sort, offset, limit).unwrap();
            std::hint::black_box(page.total);
            samples.push(started.elapsed().as_secs_f64() * 1000.0);
        }
        samples.sort_by(f64::total_cmp);
        let p50 = samples[samples.len() / 2];
        let p95 = samples[(samples.len() * 95 / 100).min(samples.len() - 1)];
        let max = samples[samples.len() - 1];
        println!("query {name:<16} p50={p50:6.2}ms p95={p95:6.2}ms max={max:6.2}ms");
        all_micros.extend(samples);
    }
    all_micros.sort_by(f64::total_cmp);
    let overall_p95 = all_micros[(all_micros.len() * 95 / 100).min(all_micros.len() - 1)];
    let overall_max = all_micros[all_micros.len() - 1];
    println!(
        "query 汇总：样本 {}，p95={:.2}ms max={:.2}ms",
        all_micros.len(),
        overall_p95,
        overall_max
    );
    assert!(
        overall_p95 < 30.0,
        "单页查询 p95 应 < 30ms，实际 {overall_p95:.2}ms"
    );

    // 索引已就绪时的正常启动应远低于 3 秒（M5 交互目标）。
    drop(backend);
    let started = Instant::now();
    let backend = Fullfold::open(&root).unwrap();
    let clean_open = started.elapsed();
    println!("索引就绪后启动：{:.3} s", clean_open.as_secs_f64());
    assert_eq!(backend.counts().unwrap().all, COUNT);
    assert!(
        clean_open.as_secs_f64() < 3.0,
        "索引就绪后启动应 < 3s，实际 {:.3}s",
        clean_open.as_secs_f64()
    );
}
