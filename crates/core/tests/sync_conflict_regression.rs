//! 同步冲突回归（只读审查发现的风险复现）：全部在临时隔离 Fullfold 图库与本机目录远端内运行。
//!
//! 覆盖四项：
//! 1. 两台设备在不同时间各自回收同一条目，同步后条目不得复活；
//! 2. 仅正文附件变更（不改 item.json 同步字段）与远端删除相遇时，正文草稿不得被拖进回收站；
//! 3. 三台设备并发改同一正文附件、第三端按两种先后顺序拉取，三端标准正文与附件必须收敛；
//! 4. 共同高亮 h1 各加一条，同步后必须恰好三条唯一标注，不得生成重复副本。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use fullfold_core::sync::LocalDirStorage;
use fullfold_core::{
    Backend, CaptureArticle, CaptureImage, CaptureKind, CapturePayload, CaptureSource, Filter,
    Fullfold, Highlight, Patch, QuietDoc, Sort,
};
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use sha2::{Digest, Sha256};

const MARKER_BODY_ORIGINAL: &str = "原始正文";
const MARKER_DOUBLE_DELETE: &str = "双删条目正文";

fn png_bytes(seed: u8) -> Vec<u8> {
    let mut image = RgbaImage::new(12, 12);
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        *pixel = Rgba([
            seed.wrapping_add(x as u8 * 5),
            seed.wrapping_add(y as u8 * 9),
            150,
            255,
        ]);
    }
    let mut buffer = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image)
        .write_to(&mut buffer, ImageFormat::Png)
        .unwrap();
    buffer.into_inner()
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 63) as usize] as char);
        out.push(TABLE[((triple >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 63) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 63) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn data_url(bytes: &[u8]) -> String {
    format!("data:image/png;base64,{}", base64_encode(bytes))
}

fn article_payload(markdown: &str, image_seed: u8, title: &str) -> CapturePayload {
    let inline_png = png_bytes(image_seed);
    let cover_png = png_bytes(image_seed.wrapping_add(1));
    let html = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>{title}</title></head><body><article><p>{markdown}</p></article></body></html>"
    );
    CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.test/post".to_string(),
            title: title.to_string(),
            site: "example.test".to_string(),
            ..Default::default()
        },
        images: vec![
            CaptureImage {
                url: "https://example.test/inline.png".to_string(),
                alt: "正文配图".to_string(),
                role: "inline".to_string(),
                data_base64: Some(data_url(&inline_png)),
                ..Default::default()
            },
            CaptureImage {
                url: "https://example.test/cover.png".to_string(),
                alt: "封面".to_string(),
                role: "cover".to_string(),
                data_base64: Some(data_url(&cover_png)),
                ..Default::default()
            },
        ],
        article: Some(CaptureArticle {
            markdown: markdown.to_string(),
            html,
            text: markdown.to_string(),
            reading_min: 1,
            template: None,
            chat: None,
        }),
        tags: vec!["article-tag".to_string()],
        note: "文章备注".to_string(),
        ..Default::default()
    }
}

fn quiet_doc() -> QuietDoc {
    QuietDoc {
        library: "doc".into(),
        library_path: "/tmp/fullfold-sync-regression-quiet".into(),
        path: "doc/inbox/regression.xml".into(),
        last_rev: "rev-1".into(),
        last_synced_at: 1_700_000_000_000,
        synced_note_ids: Vec::new(),
        pending: Vec::new(),
        pending_remote_rev: String::new(),
        comment_ids: BTreeMap::new(),
        excluded_note_ids: Vec::new(),
    }
}

/// 打开 N 个共享同一 library_id、但各有独立 device_id 的真实临时图库（都显式启用同步）。
fn open_devices(root: &Path, count: usize) -> Vec<Fullfold> {
    let base_dir = root.join("lib_0");
    let mut libs = vec![Fullfold::open(&base_dir).unwrap()];
    for idx in 1..count {
        let dir = root.join(format!("lib_{idx}"));
        fs::create_dir_all(dir.join(".fullfold")).unwrap();
        fs::copy(
            base_dir.join(".fullfold").join("library.json"),
            dir.join(".fullfold").join("library.json"),
        )
        .unwrap();
        libs.push(Fullfold::open(&dir).unwrap());
    }
    let mut device_ids = Vec::new();
    for lib in &libs {
        let status = lib.sync_enable().unwrap();
        assert!(status.enabled);
        device_ids.push(status.device_id.expect("sync_enable 必须返回 device_id"));
    }
    device_ids.sort();
    device_ids.dedup();
    assert_eq!(device_ids.len(), count, "每台设备必须有独立 device_id");
    libs
}

fn capture_article(lib: &Fullfold, markdown: &str, seed: u8, title: &str) -> String {
    let report = lib
        .save_capture(&article_payload(markdown, seed, title), &mut |_| {})
        .unwrap();
    assert_eq!(report.items.len(), 1, "应抓取一条文章");
    report.items[0].clone()
}

fn item_dir_of(lib: &Fullfold, id: &str) -> PathBuf {
    let owned = id.to_string();
    let doc = lib
        .article(&owned)
        .unwrap_or_else(|err| panic!("article({id}) 不可读: {err}"));
    let mut dir = doc
        .markdown_path
        .parent()
        .expect("markdown_path 应有父目录")
        .to_path_buf();
    loop {
        if dir.join("item.json").is_file() {
            return dir;
        }
        dir = dir
            .parent()
            .expect("article().markdown_path 向上应能找到 item.json")
            .to_path_buf();
    }
}

fn standard_body(lib: &Fullfold, id: &str) -> String {
    let owned = id.to_string();
    let doc = lib
        .article(&owned)
        .unwrap_or_else(|err| panic!("article({id}) 不可读: {err}"));
    fs::read_to_string(&doc.markdown_path).unwrap_or_else(|err| {
        panic!(
            "读取 article().markdown_path {} 失败: {err}",
            doc.markdown_path.display()
        )
    })
}

/// item.json 去掉本机字段/记账字段（quiet_doc、源路径、本地版本号与更新时间）后的快照，
/// 用于证明“仅正文变更”的构造没有改 item.json 的任何同步字段。
fn item_json_sans_quiet(lib: &Fullfold, id: &str) -> serde_json::Value {
    let dir = item_dir_of(lib, id);
    let mut value: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join("item.json")).unwrap()).unwrap();
    if let Some(object) = value.as_object_mut() {
        for local in [
            "quiet_doc",
            "source_path",
            "video_file",
            "rev",
            "updated_at",
            "added_at",
        ] {
            object.remove(local);
        }
    }
    value
}

/// 当前 item.json 引用的正文配图/封面路径及真实字节。
fn referenced_images(lib: &Fullfold, id: &str) -> BTreeMap<String, Vec<u8>> {
    let owned = id.to_string();
    let item = lib.item(&owned).unwrap();
    let dir = item_dir_of(lib, id);
    let mut images = BTreeMap::new();
    for inline in &item.inline_images {
        let bytes = fs::read(dir.join(&inline.path)).unwrap_or_default();
        images.insert(inline.path.clone(), bytes);
    }
    if let Some(cover) = &item.cover {
        let bytes = fs::read(dir.join(cover)).unwrap_or_default();
        images.insert(cover.clone(), bytes);
    }
    images
}

fn check_images(
    problems: &mut Vec<String>,
    label: &str,
    lib: &Fullfold,
    id: &str,
    initial: &BTreeMap<String, Vec<u8>>,
) {
    let current = referenced_images(lib, id);
    if current.is_empty() {
        problems.push(format!("{label}: item.json 的 inline_images/cover 为空"));
        return;
    }
    if current != *initial {
        let current_keys: Vec<&String> = current.keys().collect();
        let initial_keys: Vec<&String> = initial.keys().collect();
        let changed: Vec<&String> = current
            .iter()
            .filter(|(path, bytes)| initial.get(*path) != Some(*bytes))
            .map(|(path, _)| path)
            .collect();
        problems.push(format!(
            "{label}: item.json 引用的配图/封面与初始抓取不一致；当前路径={current_keys:?} 初始路径={initial_keys:?} 内容不一致={changed:?}"
        ));
    }
}

/// 条目目录下 files/ 全部文件（正文、配图、冲突副本）的路径 -> 字节。
fn files_tree(lib: &Fullfold, id: &str) -> BTreeMap<String, Vec<u8>> {
    let root = item_dir_of(lib, id).join("files");
    let mut tree = BTreeMap::new();
    collect_files(&root, &root, &mut tree);
    tree
}

fn collect_files(root: &Path, current: &Path, tree: &mut BTreeMap<String, Vec<u8>>) {
    let Ok(entries) = fs::read_dir(current) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_files(root, &path, tree);
        } else if let Ok(rel) = path.strip_prefix(root) {
            let key = format!("files/{}", rel.to_string_lossy().replace('\\', "/"));
            tree.insert(key, fs::read(&path).unwrap_or_default());
        }
    }
}

fn highlight_for(id: &str, body: &str, quote: &str, note: &str, created_at: i64) -> Highlight {
    let start = body
        .find(quote)
        .unwrap_or_else(|| panic!("正文中找不到引文：{quote}"));
    Highlight {
        id: id.to_string(),
        start,
        end: start + quote.len(),
        quote: quote.to_string(),
        color: "yellow".to_string(),
        style: Default::default(),
        note: note.to_string(),
        created_at,
        prefix: String::new(),
        suffix: String::new(),
    }
}

/// 反复互推互拉直到无新增变更；返回变更日志。50 轮不静止直接判定疑似无限回传。
fn pump(devices: &[Fullfold], remote: &LocalDirStorage) -> Vec<String> {
    let mut log = Vec::new();
    for round in 0..50 {
        let mut progressed = false;
        for (idx, device) in devices.iter().enumerate() {
            let push = device.sync_push(remote).unwrap();
            if push.seq.is_some() || push.has_more_pending {
                progressed = true;
                log.push(format!(
                    "r{round} dev{idx} push seq={:?} changes={} more={}",
                    push.seq, push.changes, push.has_more_pending
                ));
            }
            let pull = device.sync_pull(remote).unwrap();
            if pull.batches > 0 || pull.changes > 0 {
                progressed = true;
                log.push(format!(
                    "r{round} dev{idx} pull batches={} changes={} conflicts={}",
                    pull.batches, pull.changes, pull.conflicts
                ));
            }
        }
        if !progressed {
            return log;
        }
    }
    panic!("同步 50 轮内未静止（疑似无限回传）：{log:?}");
}

fn check_quiet(
    problems: &mut Vec<String>,
    label: &str,
    devices: &[Fullfold],
    remote: &LocalDirStorage,
) {
    for (idx, device) in devices.iter().enumerate() {
        match device.sync_push(remote) {
            Ok(report) if report.seq.is_some() || report.has_more_pending => {
                problems.push(format!("{label} 设备 {idx}: 静止后仍有待推变更 {report:?}"))
            }
            Ok(_) => {}
            Err(err) => problems.push(format!("{label} 设备 {idx}: 静止后 push 报错 {err}")),
        }
        match device.sync_pull(remote) {
            Ok(report) if report.batches > 0 || report.changes > 0 => {
                problems.push(format!("{label} 设备 {idx}: 静止后仍拉到新变更 {report:?}"))
            }
            Ok(_) => {}
            Err(err) => problems.push(format!("{label} 设备 {idx}: 静止后 pull 报错 {err}")),
        }
    }
}

/// 风险 #1：两台设备各自回收同一条目（删除时间戳不同），同步后不得复活。
#[test]
fn double_delete_with_different_timestamps_stays_deleted() {
    let root = tempfile::tempdir().unwrap();
    let devices = open_devices(root.path(), 2);
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let a = &devices[0];
    let b = &devices[1];

    let id = capture_article(
        a,
        "# 双删\n\n双删条目正文，保留原始内容。\n",
        20,
        "双删文章",
    );
    a.sync_push(&remote).unwrap();
    b.sync_pull(&remote).unwrap();
    let initial_images = referenced_images(a, &id);
    assert!(!initial_images.is_empty(), "初始抓取应有配图引用");
    assert_eq!(referenced_images(b, &id), initial_images);

    a.trash(std::slice::from_ref(&id)).unwrap();
    thread::sleep(Duration::from_millis(30));
    b.trash(std::slice::from_ref(&id)).unwrap();
    let ta = a.item(&id).unwrap().deleted_at;
    let tb = b.item(&id).unwrap().deleted_at;
    assert!(
        ta.is_some() && tb.is_some() && ta != tb,
        "构造前提：两端各自删除且时间戳不同 ta={ta:?} tb={tb:?}"
    );

    a.sync_push(&remote).unwrap();
    b.sync_push(&remote).unwrap();
    let pump_log = pump(&devices, &remote);

    let mut problems = Vec::new();
    for (idx, device) in devices.iter().enumerate() {
        let item = device.item(&id).unwrap();
        if item.deleted_at.is_none() {
            problems.push(format!(
                "设备 {idx}: 双方都已删除，同步后 deleted_at 却为 None（条目被复活）"
            ));
        }
        let trash = device.trash_snapshot().unwrap();
        if !trash.contains_key(&id) {
            problems.push(format!(
                "设备 {idx}: 回收站里没有该条目（trash keys={:?}）",
                trash.keys().collect::<Vec<_>>()
            ));
        }
        let active = device
            .query(&Filter::default(), Sort::AddedDesc, 0, 20)
            .unwrap();
        if active.items.iter().any(|entry| entry.id == id) {
            problems.push(format!("设备 {idx}: 已删除条目仍出现在普通图库列表"));
        }
        match device.article(&id) {
            Ok(doc) => match fs::read_to_string(&doc.markdown_path) {
                Ok(body) if body.contains(MARKER_DOUBLE_DELETE) => {}
                Ok(body) => problems.push(format!("设备 {idx}: 正文内容异常 {body:?}")),
                Err(err) => problems.push(format!("设备 {idx}: 条目正文不可读 {err}")),
            },
            Err(err) => problems.push(format!("设备 {idx}: 条目在回收站中应仍可读: {err}")),
        }
        check_images(
            &mut problems,
            &format!("双删 设备 {idx}"),
            device,
            &id,
            &initial_images,
        );
    }
    check_quiet(&mut problems, "双删", &devices, &remote);
    assert!(
        problems.is_empty(),
        "双删不同时间戳回归失败（pump_log={pump_log:?}）：\n- {}",
        problems.join("\n- ")
    );
}

/// 风险 #2：仅正文附件变更（不改 item.json 同步字段）与远端删除相遇，草稿不得被拖进回收站。
#[test]
fn body_only_edit_meets_remote_delete_keeps_readable_draft() {
    let root = tempfile::tempdir().unwrap();
    let devices = open_devices(root.path(), 2);
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let a = &devices[0];
    let b = &devices[1];

    let id = capture_article(a, "# 文章\n\n原始正文。\n", 30, "删改文章");
    a.sync_push(&remote).unwrap();
    b.sync_pull(&remote).unwrap();
    let initial_images = referenced_images(a, &id);
    assert!(!initial_images.is_empty(), "初始抓取应有配图引用");
    assert_eq!(referenced_images(b, &id), initial_images);

    // 用真实 Quiet 正文写回入口只改 files/content.md；先确认同步字段不变。
    b.quiet_link(&id, quiet_doc()).unwrap();
    let before_edit = item_json_sans_quiet(b, &id);
    assert!(
        standard_body(b, &id).contains(MARKER_BODY_ORIGINAL),
        "B 初始应拿到原始正文"
    );
    let draft = "# 文章\n\n仅正文编辑的离线草稿，删除冲突不能丢掉这段。\n";
    b.quiet_apply_remote(&id, draft, "rev-b-2", 1_700_000_000_100)
        .unwrap();
    assert_eq!(
        standard_body(b, &id),
        draft,
        "B 草稿应写到 article().markdown_path"
    );
    assert_eq!(
        item_json_sans_quiet(b, &id),
        before_edit,
        "构造前提：Quiet 正文写回只改了 content.md，item.json 同步字段应完全不变"
    );
    assert_eq!(b.item(&id).unwrap().title, "删改文章");
    assert_eq!(b.item(&id).unwrap().note, "文章备注");

    // A 没看到 B 的正文改动，直接回收并推送。
    a.trash(std::slice::from_ref(&id)).unwrap();
    a.sync_push(&remote).unwrap();
    let pulled_b = b.sync_pull(&remote).unwrap();

    let mut problems = Vec::new();
    let item_b = b.item(&id).unwrap();
    if item_b.deleted_at.is_some() {
        problems.push(format!(
            "B 拉取后 deleted_at={:?}（仅正文草稿未同步，不应被当成可删除）",
            item_b.deleted_at
        ));
    }
    let trash_b = b.trash_snapshot().unwrap();
    if !trash_b.is_empty() {
        problems.push(format!(
            "B 回收站不应出现该条目，实际 keys={:?}",
            trash_b.keys().collect::<Vec<_>>()
        ));
    }
    if pulled_b.conflicts == 0 {
        problems.push(format!(
            "仅正文变更遇删除应报告冲突，实际 pull={pulled_b:?}"
        ));
    }
    match b.article(&id) {
        Ok(doc) => match fs::read_to_string(&doc.markdown_path) {
            Ok(body) if body == draft => {}
            Ok(body) => problems.push(format!(
                "B article().markdown_path 的正文不是 B 草稿: {body:?}"
            )),
            Err(err) => problems.push(format!("B 草稿正文不可读: {err}")),
        },
        Err(err) => problems.push(format!("B 应仍能打开文章并读到草稿: {err}")),
    }
    check_images(&mut problems, "仅正文变更 B", b, &id, &initial_images);

    // 后续推拉：草稿应保留为可读正文，且 A 最终也不能处于删除态。
    let pump_log = pump(&devices, &remote);
    for (idx, device) in devices.iter().enumerate() {
        let item = device.item(&id).unwrap();
        if item.deleted_at.is_some() {
            problems.push(format!(
                "后续推拉后设备 {idx} 仍为已删除态 deleted_at={:?}",
                item.deleted_at
            ));
        }
        if device.trash_snapshot().unwrap().contains_key(&id) {
            problems.push(format!("后续推拉后设备 {idx} 回收站仍含该条目"));
        }
        match device.article(&id) {
            Ok(doc) => match fs::read_to_string(&doc.markdown_path) {
                Ok(body) if body == draft => {}
                Ok(body) => problems.push(format!(
                    "后续推拉后设备 {idx} 的 article().markdown_path 不是保留草稿: {body:?}"
                )),
                Err(err) => problems.push(format!("后续推拉后设备 {idx} 正文不可读: {err}")),
            },
            Err(err) => problems.push(format!("后续推拉后设备 {idx} 打不开文章: {err}")),
        }
        check_images(
            &mut problems,
            &format!("仅正文变更 设备 {idx}"),
            device,
            &id,
            &initial_images,
        );
    }
    check_quiet(&mut problems, "仅正文变更", &devices, &remote);
    assert!(
        problems.is_empty(),
        "仅正文变更遇删除回归失败（pulled_b={pulled_b:?}, pump_log={pump_log:?}）：\n- {}",
        problems.join("\n- ")
    );
}

fn run_three_device_body_order(order: [usize; 2]) -> Vec<String> {
    let root = tempfile::tempdir().unwrap();
    let devices = open_devices(root.path(), 3);
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let id = capture_article(&devices[0], "# 三端\n\n初始正文。\n", 40, "三端文章");
    devices[0].sync_push(&remote).unwrap();
    devices[1].sync_pull(&remote).unwrap();
    devices[2].sync_pull(&remote).unwrap();
    let initial_images = referenced_images(&devices[0], &id);
    assert!(!initial_images.is_empty(), "初始抓取应有配图引用");
    for (idx, device) in devices.iter().enumerate() {
        assert_eq!(
            referenced_images(device, &id),
            initial_images,
            "设备 {idx} 初始配图应与 A 一致"
        );
        device.quiet_link(&id, quiet_doc()).unwrap();
    }

    let draft_a = "# 三端\n\nA 端离线改写的正文稿。\n";
    let draft_c = "# 三端\n\nC 端离线改写的正文稿。\n";
    let before_a = item_json_sans_quiet(&devices[0], &id);
    let before_c = item_json_sans_quiet(&devices[2], &id);
    // A、C 都基于同一 v0 基线离线改正文（Quiet 写回只改 content.md 附件），互不拉取。
    devices[0]
        .quiet_apply_remote(&id, draft_a, "rev-a", 1_700_000_000_200)
        .unwrap();
    devices[2]
        .quiet_apply_remote(&id, draft_c, "rev-c", 1_700_000_000_300)
        .unwrap();
    assert_eq!(standard_body(&devices[0], &id), draft_a);
    assert_eq!(standard_body(&devices[2], &id), draft_c);
    assert_eq!(
        item_json_sans_quiet(&devices[0], &id),
        before_a,
        "构造前提：A 仅改了正文附件，item.json 同步字段不变"
    );
    assert_eq!(
        item_json_sans_quiet(&devices[2], &id),
        before_c,
        "构造前提：C 仅改了正文附件，item.json 同步字段不变"
    );

    // 第三端 B 按给定顺序逐次拉取：先拉 order[0] 推的稿，再拉 order[1] 推的稿。
    devices[order[0]].sync_push(&remote).unwrap();
    devices[1].sync_pull(&remote).unwrap();
    devices[order[1]].sync_push(&remote).unwrap();
    devices[1].sync_pull(&remote).unwrap();
    let _pump_log = pump(&devices, &remote);

    let mut problems = Vec::new();
    let bodies: Vec<String> = devices.iter().map(|d| standard_body(d, &id)).collect();
    if !bodies.iter().all(|body| body == &bodies[0]) {
        problems.push(format!(
            "三端 article().markdown_path 标准正文未收敛（第三端拉取顺序 {order:?}）：{bodies:?}"
        ));
    }
    // 不假定哪一稿是主稿：只要求每端 files/ 中仍能读到两份原稿，且三端附件路径/字节一致。
    for (idx, device) in devices.iter().enumerate() {
        let tree = files_tree(device, &id);
        let texts: Vec<String> = tree
            .values()
            .filter_map(|bytes| String::from_utf8(bytes.clone()).ok())
            .collect();
        let has_a = texts.iter().any(|text| text.contains("A 端离线改写"));
        let has_c = texts.iter().any(|text| text.contains("C 端离线改写"));
        if !has_a || !has_c {
            problems.push(format!(
                "设备 {idx}: files/ 未同时保留 A/C 两份原稿（has_a={has_a} has_c={has_c}）路径={:?}",
                tree.keys().collect::<Vec<_>>()
            ));
        }
    }
    let trees: Vec<BTreeMap<String, Vec<u8>>> = devices
        .iter()
        .map(|device| files_tree(device, &id))
        .collect();
    if !trees.iter().all(|tree| tree == &trees[0]) {
        let keys: Vec<Vec<&String>> = trees.iter().map(|tree| tree.keys().collect()).collect();
        problems.push(format!(
            "三端 files/ 附件路径或字节不一致（冲突副本未同步到其它设备，标准正文各端不同）：{keys:?}"
        ));
    }
    for (idx, device) in devices.iter().enumerate() {
        check_images(
            &mut problems,
            &format!("三端顺序{order:?} 设备 {idx}"),
            device,
            &id,
            &initial_images,
        );
    }
    check_quiet(
        &mut problems,
        &format!("三端顺序{order:?}"),
        &devices,
        &remote,
    );
    problems
}

/// 风险 #3：三台设备并发改同一正文附件，第三端先后顺序不同。
#[test]
fn three_devices_concurrent_body_edits_converge_in_both_pull_orders() {
    let mut problems = Vec::new();
    for order in [[0usize, 2], [2, 0]] {
        for problem in run_three_device_body_order(order) {
            problems.push(format!("第三端拉取顺序 {order:?}: {problem}"));
        }
    }
    assert!(
        problems.is_empty(),
        "三端并发改正文/附件回归失败：\n- {}",
        problems.join("\n- ")
    );
}

/// 风险 #4：双端共享高亮 h1，各再加一条，同步后标注必须唯一且收敛。
#[test]
fn shared_highlight_plus_one_each_stays_unique() {
    let root = tempfile::tempdir().unwrap();
    let devices = open_devices(root.path(), 2);
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let a = &devices[0];
    let b = &devices[1];

    let id = capture_article(
        a,
        "# 标注\n\n共同高亮段落。\n\n甲端新增标注段落。\n\n乙端新增标注段落。\n",
        50,
        "标注文章",
    );
    a.sync_push(&remote).unwrap();
    b.sync_pull(&remote).unwrap();
    let body = standard_body(a, &id);
    let initial_images = referenced_images(a, &id);
    assert!(!initial_images.is_empty(), "初始抓取应有配图引用");

    let h1 = highlight_for("h1", &body, "共同高亮段落。", "共享高亮", 1);
    a.patch(
        &id,
        &Patch {
            highlights: Some(vec![h1.clone()]),
            ..Default::default()
        },
    )
    .unwrap();
    a.sync_push(&remote).unwrap();
    b.sync_pull(&remote).unwrap();
    for (idx, device) in devices.iter().enumerate() {
        assert_eq!(
            device.item(&id).unwrap().highlights.len(),
            1,
            "构造前提：设备 {idx} 已有共同高亮 h1"
        );
    }

    let h2 = highlight_for("h2", &body, "甲端新增标注段落。", "甲端批注", 2);
    let h3 = highlight_for("h3", &body, "乙端新增标注段落。", "乙端批注", 3);
    a.patch(
        &id,
        &Patch {
            highlights: Some(vec![h1.clone(), h2.clone()]),
            ..Default::default()
        },
    )
    .unwrap();
    b.patch(
        &id,
        &Patch {
            highlights: Some(vec![h1.clone(), h3.clone()]),
            ..Default::default()
        },
    )
    .unwrap();
    a.sync_push(&remote).unwrap();
    b.sync_push(&remote).unwrap();
    let pump_log = pump(&devices, &remote);

    let mut problems = Vec::new();
    let expected_ids = ["h1", "h2", "h3"];
    for (idx, device) in devices.iter().enumerate() {
        let item = device.item(&id).unwrap();
        let ids: Vec<&str> = item.highlights.iter().map(|h| h.id.as_str()).collect();
        if ids.len() != 3 {
            problems.push(format!(
                "设备 {idx}: 最终高亮应为 3 条（h1/h2/h3 各一条），实测 {} 条 ids={ids:?}",
                ids.len()
            ));
        }
        for wanted in expected_ids {
            if !ids.contains(&wanted) {
                problems.push(format!("设备 {idx}: 缺少高亮 {wanted}，ids={ids:?}"));
            }
        }
        let unique_ids: BTreeSet<&str> = ids.iter().copied().collect();
        if unique_ids.len() != ids.len() {
            problems.push(format!("设备 {idx}: 高亮 id 重复，ids={ids:?}"));
        }
        if ids.iter().any(|value| value.contains("-sync-")) {
            problems.push(format!(
                "设备 {idx}: 合并生成了重复副本标注 id（含 -sync-），ids={ids:?}"
            ));
        }
        let mut content_counts: BTreeMap<(String, String, usize, usize), usize> = BTreeMap::new();
        for highlight in &item.highlights {
            *content_counts
                .entry((
                    highlight.quote.clone(),
                    highlight.note.clone(),
                    highlight.start,
                    highlight.end,
                ))
                .or_default() += 1;
        }
        for (content, count) in &content_counts {
            if *count > 1 {
                problems.push(format!(
                    "设备 {idx}: 同一标注内容出现 {count} 次（未保持唯一）：{content:?}"
                ));
            }
        }
        if content_counts.len() != 3 && item.highlights.len() == 3 {
            problems.push(format!(
                "设备 {idx}: 三条高亮的标注内容不是 h1/h2/h3 各一条：{content_counts:?}"
            ));
        }
        if standard_body(device, &id) != body {
            problems.push(format!("设备 {idx}: 正文被改动，应保持原样"));
        }
        check_images(
            &mut problems,
            &format!("标注 设备 {idx}"),
            device,
            &id,
            &initial_images,
        );
    }
    let details = |device: &Fullfold| -> Vec<(String, String, String, usize, usize)> {
        device
            .item(&id)
            .unwrap()
            .highlights
            .iter()
            .map(|h| {
                (
                    h.id.clone(),
                    h.quote.clone(),
                    h.note.clone(),
                    h.start,
                    h.end,
                )
            })
            .collect()
    };
    if details(a) != details(b) {
        problems.push(format!(
            "两端标注未收敛：A={:?} B={:?}",
            details(a),
            details(b)
        ));
    }
    check_quiet(&mut problems, "标注", &devices, &remote);
    assert!(
        problems.is_empty(),
        "共享高亮各加一条回归失败（pump_log={pump_log:?}）：\n- {}",
        problems.join("\n- ")
    );
}

#[test]
fn repair_conflict_backup_failure_preserves_local_bytes_until_retry() {
    let root = tempfile::tempdir().unwrap();
    let devices = open_devices(root.path(), 2);
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let id = capture_article(&devices[0], "# 原文\n\n共同基线。", 90, "冲突文章");
    devices[0].sync_push(&remote).unwrap();
    devices[1].sync_pull(&remote).unwrap();
    for device in &devices {
        device.quiet_link(&id, quiet_doc()).unwrap();
    }

    let mut drafts = ["# 原文\n\n独立甲稿。\n", "# 原文\n\n独立乙稿。\n"];
    drafts.sort_by_key(|draft| Sha256::digest(draft.as_bytes()));
    let [winner, local] = drafts;
    for (index, draft) in [winner, local].into_iter().enumerate() {
        devices[index]
            .quiet_apply_remote(&id, draft, "rev-draft", 1_700_000_000_200)
            .unwrap();
        assert_eq!(standard_body(&devices[index], &id), draft);
    }
    devices[0].sync_push(&remote).unwrap();

    let local_hash = format!("{:x}", Sha256::digest(local.as_bytes()));
    let backup = item_dir_of(&devices[1], &id)
        .join("files")
        .join(format!("conflict-{}-content.md", &local_hash[..12]));
    // 真实文件系统故障：已占用的目录使候选备份路径不能被当作文件读取/写入。
    fs::create_dir(&backup).unwrap();
    for _ in 0..2 {
        assert!(devices[1].sync_pull(&remote).is_err());
        assert_eq!(standard_body(&devices[1], &id), local, "备份失败不得覆盖本机稿");
    }
    fs::remove_dir(&backup).unwrap();
    // 模拟进程已落盘备份、还没来得及替换标准正文便退出。
    fs::write(&backup, local.as_bytes()).unwrap();
    assert!(devices[1].sync_pull(&remote).unwrap().conflicts > 0);
    assert_eq!(standard_body(&devices[1], &id), winner);
    assert_eq!(fs::read(&backup).unwrap(), local.as_bytes());
    let after = files_tree(&devices[1], &id);
    assert_eq!(devices[1].sync_pull(&remote).unwrap().batches, 0);
    assert_eq!(files_tree(&devices[1], &id), after);
}
