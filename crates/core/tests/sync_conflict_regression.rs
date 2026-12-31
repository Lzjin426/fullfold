//! 同步冲突回归（只读审查发现的风险复现）：全部在临时隔离 Fullfold 图库与本机目录远端内运行。
//!
//! 覆盖四项：
//! 1. 两台设备在不同时间各自回收同一条目，同步后条目不得复活；
//! 2. 仅正文附件变更（不改 item.json 同步字段）与远端删除相遇时，正文草稿不得被拖进回收站；
//! 3. 三台设备并发改同一正文附件、第三端按两种先后顺序拉取，三端标准正文与附件必须收敛；
//! 4. 共同高亮 h1 各加一条，同步后必须恰好三条唯一标注，不得生成重复副本。

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::thread;
use std::time::Duration;

use fullfold_core::sync::{
    BoundedObject, ChangeBody, ConditionalPut, LocalDirStorage, RemoteBatch, SyncStorage,
};
use fullfold_core::{
    Backend, CaptureArticle, CaptureImage, CaptureKind, CapturePayload, CaptureSource, CoreError,
    CloudSyncAction, Filter, Fullfold, Highlight, Patch, QuietDoc, Sort,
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
            ..Default::default()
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

#[test]
fn repair_purged_item_does_not_block_peer_restore_and_later_clip() {
    reproduce_purged_item_receive(true);
}

#[test]
fn repair_purged_item_does_not_block_offline_article_edit_and_later_clip() {
    reproduce_purged_item_receive(false);
}

fn reproduce_purged_item_receive(restore_on_peer: bool) {
    let root = tempfile::tempdir().unwrap();
    let devices = open_devices(root.path(), 2);
    let [a, b] = devices.as_slice() else {
        panic!("预期两套合成图库");
    };
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let id = capture_article(a, "# 原条目\n\n已同步正文。", 100, "清空冲突");
    a.sync_push(&remote).unwrap();
    assert_eq!(b.sync_pull(&remote).unwrap().items_created, 1);

    a.trash(std::slice::from_ref(&id)).unwrap();
    assert!(a.trash_snapshot().unwrap().contains_key(&id));
    a.sync_push(&remote).unwrap();
    if restore_on_peer {
        b.sync_pull(&remote).unwrap();
        assert!(b.trash_snapshot().unwrap().contains_key(&id));
    }

    let snapshot = a.trash_snapshot().unwrap();
    assert_eq!(
        a.purge_confirmed(&snapshot).unwrap().unwrap().deleted,
        vec![id.clone()]
    );
    a.sync_push(&remote).unwrap();
    assert!(a.trash_snapshot().unwrap().is_empty());
    assert!(a.item(&id).is_err());
    let a_root = a.info().root;
    let state_path = a_root.join(".fullfold/sync/state.db");
    if restore_on_peer {
        // 模拟旧版曾清空：只有已经同步的删除基线，没有新版本本机清空标记。
        let db = rusqlite::Connection::open(&state_path).unwrap();
        assert_eq!(
            db.execute(
                "DELETE FROM meta WHERE key = ?1",
                [format!("local_purge:{id}")]
            )
            .unwrap(),
            1
        );
    }

    if restore_on_peer {
        b.restore(std::slice::from_ref(&id)).unwrap();
        assert!(b.trash_snapshot().unwrap().is_empty());
    } else {
        let draft = "# 对端原稿\n\n离线正文和原始配图。";
        b.apply_article_recapture(
            &id,
            &article_payload(draft, 110, "清空冲突"),
            fullfold_core::recapture::RecaptureChoice::Overwrite,
            &mut |_| {},
        )
        .unwrap();
        assert!(standard_body(b, &id).contains(draft));
    }
    let conflicting = b.sync_push(&remote).unwrap();
    assert!(conflicting.changes > 0);

    let mut later = article_payload("未关联的后续剪藏。", 120, "后续剪藏");
    later.source.url = "https://example.test/later-clip".to_string();
    let later_id = b.save_capture(&later, &mut |_| {}).unwrap().items[0].clone();
    let independent = b.sync_push(&remote).unwrap();
    assert_ne!(independent.seq, conflicting.seq);
    assert!(a.item(&later_id).is_err());

    let peer = b.sync_status().unwrap().device_id.unwrap();
    let before = a.sync_status().unwrap().cursors;
    let key = format!("batches/{peer}/{}.json", conflicting.seq.unwrap());
    let batch: RemoteBatch = serde_json::from_slice(&remote.get(&key).unwrap().unwrap()).unwrap();
    let change = batch
        .changes
        .iter()
        .find(|change| change.item_id == id)
        .unwrap();
    let archive = a_root.join(".fullfold/sync/purge-recovery");
    let manifest_name = format!(
        "{:x}.json",
        Sha256::digest(format!("{id}\n{}", change.change_id))
    );
    let manifest = archive.join("manifests").join(&manifest_name);
    if restore_on_peer {
        let fault = BlocksRecoveryManifest {
            remote: &remote,
            manifest: &manifest,
            fired: Cell::new(false),
        };
        assert!(a.sync_pull(&fault).is_err());
        assert!(fault.fired.get(), "必须在持久化恢复原件后注入清单失败");
        assert!(
            fs::read_dir(archive.join("objects"))
                .unwrap()
                .next()
                .is_some()
        );
        assert!(manifest.is_dir() && !manifest.is_file());
        assert_eq!(
            a.sync_status().unwrap().cursors,
            before,
            "清单写入失败时游标不能前进"
        );
        assert!(a.item(&later_id).is_err());
        fs::remove_dir(&manifest).unwrap();
    }

    let result = a
        .sync_pull(&remote)
        .expect("清空后的旧条目不能挡住同一设备的后续剪藏");
    assert_eq!(result.batches, 2);
    assert!(a.item(&id).is_err());
    assert!(a.trash_snapshot().unwrap().is_empty());
    assert_eq!(standard_body(a, &later_id), standard_body(b, &later_id));
    assert_eq!(a.sync_pull(&remote).unwrap().batches, 0);
    assert_eq!(a.sync_status().unwrap().pending_changes, 0);
    assert_eq!(
        a.sync_push(&remote).unwrap().changes,
        0,
        "本机清空不生成对端操作"
    );
    assert!(b.item(&id).is_ok());
    assert!(
        !a.cloud_sync_conflicts()
            .unwrap()
            .iter()
            .any(|entry| entry.item_id == id)
    );

    // 模拟用户根据持久清单把正文与对应原图复制到图库外，再逐字节核对。
    a.safe_clean().unwrap();
    let manifest_bytes = fs::read(&manifest).unwrap();
    let record: serde_json::Value = serde_json::from_slice(&manifest_bytes).unwrap();
    let attachments = record["attachments"].as_array().unwrap();
    let mut expected = referenced_images(b, &id);
    expected.insert(
        "files/content.md".into(),
        fs::read(b.article(&id).unwrap().markdown_path).unwrap(),
    );
    assert!(expected.keys().any(|path| path.ends_with(".png")));
    let label = if restore_on_peer {
        "restore"
    } else {
        "offline-edit"
    };
    let extracted = root.path().join("restored").join(label);
    for (path, bytes) in expected {
        let entry = attachments
            .iter()
            .find(|entry| entry["path"] == path.as_str())
            .unwrap();
        let digest = entry["sha256"].as_str().unwrap();
        let source = archive.join("objects").join(digest);
        let destination = extracted.join(&path);
        fs::create_dir_all(destination.parent().unwrap()).unwrap();
        fs::copy(&source, &destination).unwrap();
        let recovered = fs::read(destination).unwrap();
        assert_eq!(recovered, bytes, "恢复出的 {path} 字节必须与 B 一致");
        assert_eq!(format!("{:x}", Sha256::digest(&recovered)), digest);
        println!(
            "{label}: recovered {path}, {} bytes, SHA-256 {digest}",
            recovered.len()
        );
    }
    let mut archive_before_replay = BTreeMap::new();
    collect_files(&archive, &archive, &mut archive_before_replay);
    rusqlite::Connection::open(&state_path)
        .unwrap()
        .execute("UPDATE cursors SET seq = 0 WHERE device_id = ?1", [&peer])
        .unwrap();
    drop(devices);
    let reopened = Fullfold::open(&a_root).unwrap();
    assert_eq!(reopened.sync_pull(&remote).unwrap().batches, 2);
    assert!(reopened.item(&id).is_err());
    assert!(reopened.item(&later_id).is_ok());
    let mut archive_after_replay = BTreeMap::new();
    collect_files(&archive, &archive, &mut archive_after_replay);
    assert_eq!(
        archive_after_replay, archive_before_replay,
        "重放不得生成新副本或改写清单"
    );

    if let Some(output) = std::env::var_os("FULLFOLD_TEST_PURGE_RECOVERY_EVIDENCE") {
        let output = PathBuf::from(output).join(label);
        for (path, bytes) in archive_after_replay {
            let to = output
                .join("persistent-sync")
                .join(path.strip_prefix("files/").unwrap());
            fs::create_dir_all(to.parent().unwrap()).unwrap();
            fs::write(to, bytes).unwrap();
        }
        let mut recovered = BTreeMap::new();
        collect_files(&extracted, &extracted, &mut recovered);
        for (path, bytes) in recovered {
            let to = output
                .join("recovered")
                .join(path.strip_prefix("files/").unwrap());
            fs::create_dir_all(to.parent().unwrap()).unwrap();
            fs::write(to, bytes).unwrap();
        }
    }
}

struct BlocksRecoveryManifest<'a> {
    remote: &'a LocalDirStorage,
    manifest: &'a Path,
    fired: Cell<bool>,
}

impl SyncStorage for BlocksRecoveryManifest<'_> {
    fn get(&self, key: &str) -> fullfold_core::Result<Option<Vec<u8>>> {
        if key.starts_with("attachments/") && !self.fired.replace(true) {
            // 恢复预检已经确认清单路径不存在，但原件写盘后清单的改名会失败。
            fs::create_dir(self.manifest)?;
        }
        self.remote.get(key)
    }

    fn get_bounded(&self, key: &str, max_bytes: u64) -> fullfold_core::Result<BoundedObject> {
        if key.starts_with("attachments/") && !self.fired.replace(true) {
            fs::create_dir(self.manifest)?;
        }
        self.remote.get_bounded(key, max_bytes)
    }

    fn put(&self, key: &str, bytes: &[u8]) -> fullfold_core::Result<()> {
        self.remote.put(key, bytes)
    }

    fn list(&self, prefix: &str) -> fullfold_core::Result<Vec<String>> {
        self.remote.list(prefix)
    }
}

#[test]
fn repair_missing_item_without_delete_evidence_still_blocks_its_peer_batch() {
    let root = tempfile::tempdir().unwrap();
    let devices = open_devices(root.path(), 2);
    let [a, b] = devices.as_slice() else {
        panic!("预期两套合成图库")
    };
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let id = capture_article(a, "# 原文\n\n仍然活跃。", 130, "普通缺件");
    a.sync_push(&remote).unwrap();
    b.sync_pull(&remote).unwrap();
    let missing = item_dir_of(a, &id);
    fs::rename(&missing, root.path().join("missing-outside-library")).unwrap();
    b.patch(
        &id,
        &Patch {
            title: Some("正常更新".into()),
            ..Default::default()
        },
    )
    .unwrap();
    b.sync_push(&remote).unwrap();
    let before = a.sync_status().unwrap().cursors;
    assert!(matches!(a.sync_pull(&remote), Err(CoreError::NotFound(_))));
    assert_eq!(a.sync_status().unwrap().cursors, before);
    assert!(!a.info().root.join(".fullfold/sync/purge-recovery").exists());
}

#[test]
fn repair_replayed_create_does_not_resurrect_locally_purged_article() {
    let root = tempfile::tempdir().unwrap();
    let devices = open_devices(root.path(), 2);
    let [a, b] = devices.as_slice() else {
        panic!("预期两套合成图库")
    };
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let id = capture_article(b, "# 原始创建信息\n\n可恢复的对端条目。", 141, "重放旧创建");
    b.sync_push(&remote).unwrap();
    a.sync_pull(&remote).unwrap();
    a.trash(std::slice::from_ref(&id)).unwrap();
    a.sync_push(&remote).unwrap();
    assert_eq!(a.empty_trash().unwrap(), vec![id.clone()]);
    a.sync_push(&remote).unwrap();
    let peer = b.sync_status().unwrap().device_id.unwrap();
    let state_path = a.info().root.join(".fullfold/sync/state.db");
    rusqlite::Connection::open(state_path)
        .unwrap()
        .execute("UPDATE cursors SET seq = 0 WHERE device_id = ?1", [&peer])
        .unwrap();

    assert_eq!(a.sync_pull(&remote).unwrap().batches, 1);
    assert!(a.item(&id).is_err());
    assert!(a.trash_snapshot().unwrap().is_empty());
    assert_eq!(a.sync_status().unwrap().pending_changes, 0);
    assert_eq!(a.sync_pull(&remote).unwrap().batches, 0);
}

#[test]
fn repair_purge_pairing_carries_body_across_image_only_batch() {
    paired_purge_recovery(false);
}

#[test]
fn repair_purge_pairing_can_use_existing_legacy_predecessor() {
    paired_purge_recovery(true);
}

fn paired_purge_recovery(legacy_predecessor: bool) {
    fn sha(bytes: &[u8]) -> String {
        format!("{:x}", Sha256::digest(bytes))
    }
    let tmp = tempfile::tempdir().unwrap();
    let devices = open_devices(tmp.path(), 2);
    let (a, b) = (&devices[0], &devices[1]);
    let remote = LocalDirStorage::new(tmp.path().join("remote"));
    let id = capture_article(a, "# 初版正文", 100, "Two peer batches");
    a.sync_push(&remote).unwrap();
    assert_eq!(b.sync_pull(&remote).unwrap().items_created, 1);
    let b_dir = item_dir_of(b, &id);
    let (png, first_png) = referenced_images(b, &id)
        .into_iter()
        .find(|(p, bytes)| p.starts_with("files/inline/") && !bytes.is_empty())
        .unwrap();
    let body = "files/content.md";
    let original_body = fs::read(b_dir.join(body)).unwrap();
    assert_eq!(
        fs::read(item_dir_of(a, &id).join(body)).unwrap(),
        original_body
    );
    assert_eq!(fs::read(item_dir_of(a, &id).join(&png)).unwrap(), first_png);
    a.trash(std::slice::from_ref(&id)).unwrap();
    a.sync_push(&remote).unwrap();
    assert_eq!(a.empty_trash().unwrap(), vec![id.clone()]);
    assert!(b.trash_snapshot().unwrap().is_empty());
    let b_before = b.sync_status().unwrap().cursors;
    let peer = b.sync_status().unwrap().device_id.unwrap();
    let archive = a.info().root.join(".fullfold/sync/purge-recovery");
    let label = if legacy_predecessor {
        "legacy-predecessor"
    } else {
        "tracked-predecessor"
    };
    let evidence = std::env::var_os("FULLFOLD_TEST_PURGE_PAIRING_EVIDENCE")
        .map_or_else(|| tmp.path().join("extracted"), PathBuf::from)
        .join(label);
    let a_state = a.info().root.join(".fullfold/sync/state.db");
    let relative_png = png.strip_prefix("files/").unwrap();
    let new_body = format!("# 对端第一批新正文\n\n![对应原图]({relative_png})\n").into_bytes();
    let new_png = png_bytes(179);
    assert_ne!(first_png, new_png);

    let publish = |only_path: &str| {
        // 用生产的脏项恢复路径发现已落盘的附件变化，保留图片原路径。
        rusqlite::Connection::open(b.info().root.join(".fullfold/sync/state.db"))
            .unwrap()
            .execute("INSERT OR IGNORE INTO dirty(item_id) VALUES(?1)", [&id])
            .unwrap();
        let push = b.sync_push(&remote).unwrap();
        let seq = push.seq.unwrap();
        let key = format!("batches/{peer}/{seq}.json");
        let batch: RemoteBatch =
            serde_json::from_slice(&remote.get(&key).unwrap().unwrap()).unwrap();
        assert_eq!(batch.changes.len(), 1);
        let change = &batch.changes[0];
        assert_eq!(change.item_id, id);
        let ChangeBody::Update { attachments, .. } = &change.body else {
            panic!("expected update")
        };
        let delta: Vec<_> = attachments.iter().map(|a| a.path.as_str()).collect();
        assert_eq!(
            delta,
            vec![only_path],
            "each batch must carry only the intended changed attachment"
        );
        println!(
            "B batch {seq}: only {only_path}, change {}",
            change.change_id
        );
        if only_path == png && !legacy_predecessor {
            // 原件与清单已经写好，但模拟本机确认前中断。旧游标必须还能重拉这批。
            let cursor = a.sync_status().unwrap().cursors;
            let conn = rusqlite::Connection::open(&a_state).unwrap();
            conn.execute_batch(
                "CREATE TRIGGER reject_purge_head BEFORE INSERT ON meta
                WHEN NEW.key LIKE 'purged_recovery_head:%'
                BEGIN SELECT RAISE(FAIL, 'injected recovery head failure'); END;",
            )
            .unwrap();
            assert!(a.sync_pull(&remote).is_err());
            assert_eq!(a.sync_status().unwrap().cursors, cursor);
            conn.execute_batch("DROP TRIGGER reject_purge_head")
                .unwrap();
        }
        assert_eq!(a.sync_pull(&remote).unwrap().batches, 1);
        assert!(a.item(&id).is_err());
        assert!(a.trash_snapshot().unwrap().is_empty());
        let key = sha(format!("{id}\n{}", change.change_id).as_bytes());
        archive.join("manifests").join(format!("{key}.json"))
    };

    let restore = |label: &str, manifest: &Path, expected_body: &[u8], expected_png: &[u8]| {
        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(manifest).unwrap()).unwrap();
        let attachments = manifest["attachments"].as_array().unwrap();
        let mut matches = Vec::new();
        for (relative, expected) in [(body, expected_body), (png.as_str(), expected_png)] {
            let entry = attachments.iter().find(|v| v["path"] == relative).unwrap();
            let digest = entry["sha256"].as_str().unwrap();
            let object = archive.join("objects").join(digest);
            let file = evidence.join(label).join(relative);
            let peer_file = evidence.join(format!("{label}-peer")).join(relative);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::create_dir_all(peer_file.parent().unwrap()).unwrap();
            fs::write(&peer_file, expected).unwrap();
            fs::copy(&object, &file).unwrap();
            let recovered = fs::read(&file).unwrap();
            assert_eq!(sha(&recovered), digest);
            assert_eq!(recovered.len() as u64, entry["bytes"].as_u64().unwrap());
            let equal = recovered == fs::read(&peer_file).unwrap();
            println!(
                "{label} {relative}: recovered SHA-256 {digest}, B SHA-256 {}, cmp={equal}",
                sha(expected)
            );
            assert!(equal, "恢复出的 {label} {relative} 字节必须与 B 一致");
            matches.push(equal);
        }
        let restored_markdown = fs::read_to_string(evidence.join(label).join(body)).unwrap();
        let links = restored_markdown.contains(&format!("]({relative_png})"))
            && evidence
                .join(label)
                .join("files")
                .join(relative_png)
                .is_file();
        println!("{label} relative link points to extracted PNG={links}");
        (matches, links)
    };

    fs::write(b_dir.join(body), &new_body).unwrap();
    let first = publish(body);
    let first_bytes = fs::read(&first).unwrap();
    let before = restore("first", &first, &new_body, &first_png);
    assert_eq!(before, (vec![true, true], true));
    if legacy_predecessor {
        let key = format!("purged_recovery_head:{id}:{peer}");
        assert_eq!(
            rusqlite::Connection::open(&a_state)
                .unwrap()
                .execute("DELETE FROM meta WHERE key = ?1", [&key],)
                .unwrap(),
            1
        );
    }

    fs::write(b_dir.join(&png), &new_png).unwrap();
    assert_eq!(fs::read(b_dir.join(body)).unwrap(), new_body);
    let last = publish(&png);
    assert_ne!(last, first);
    assert_eq!(fs::read(&first).unwrap(), first_bytes);
    assert_eq!(
        b.sync_status()
            .unwrap()
            .cursors
            .get(&a.sync_status().unwrap().device_id.unwrap()),
        b_before.get(&a.sync_status().unwrap().device_id.unwrap())
    );
    let later = restore("latest", &last, &new_body, &new_png);
    let old = restore("first-after-second", &first, &new_body, &first_png);
    assert_eq!(old, (vec![true, true], true));
    assert_eq!(a.sync_pull(&remote).unwrap().batches, 0);
    assert_eq!(
        later,
        (vec![true, true], true),
        "最新归档必须保存未再次改动的正文和此次替换的同路径原图"
    );

    let mut before_replay = BTreeMap::new();
    collect_files(&archive, &archive, &mut before_replay);
    rusqlite::Connection::open(&a_state)
        .unwrap()
        .execute("UPDATE cursors SET seq = 0 WHERE device_id = ?1", [&peer])
        .unwrap();
    assert_eq!(a.sync_pull(&remote).unwrap().batches, 2);
    assert!(a.item(&id).is_err());
    assert!(a.trash_snapshot().unwrap().is_empty());
    let mut after_replay = BTreeMap::new();
    collect_files(&archive, &archive, &mut after_replay);
    assert_eq!(before_replay, after_replay);
    fs::copy(first, evidence.join("first-manifest.json")).unwrap();
    fs::copy(last, evidence.join("latest-manifest.json")).unwrap();
}

#[test]
fn purged_article_first_peer_image_update_keeps_the_peers_unchanged_body() {
    let root = tempfile::tempdir().unwrap();
    let devices = open_devices(root.path(), 2);
    let (a, b) = (&devices[0], &devices[1]);
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let id = capture_article(a, "# 共用旧正文", 100, "首次来源配对");
    let body = "files/content.md";
    let (png, initial_png) = referenced_images(a, &id)
        .into_iter()
        .find(|(path, _)| path.starts_with("files/inline/"))
        .unwrap();
    let relative_png = png.strip_prefix("files/").unwrap();
    let markdown = |title| format!("# {title}\n\n![对应原图]({relative_png})\n").into_bytes();
    let mark_dirty = |library: &Fullfold| {
        rusqlite::Connection::open(library.info().root.join(".fullfold/sync/state.db"))
            .unwrap()
            .execute("INSERT OR IGNORE INTO dirty(item_id) VALUES(?1)", [&id])
            .unwrap();
    };
    let a_dir = item_dir_of(a, &id);
    let old_body = markdown("共用旧正文");
    fs::write(a_dir.join(body), &old_body).unwrap();
    mark_dirty(a);
    a.sync_push(&remote).unwrap();
    assert_eq!(b.sync_pull(&remote).unwrap().items_created, 1);

    let a_device = a.sync_status().unwrap().device_id.unwrap();
    let peer = b.sync_status().unwrap().device_id.unwrap();
    let original_peer_cursor = b.sync_status().unwrap().cursors[&a_device];
    assert_eq!(original_peer_cursor, 1);
    let b_dir = item_dir_of(b, &id);
    assert_eq!(fs::read(b_dir.join(body)).unwrap(), old_body);
    assert_eq!(fs::read(b_dir.join(&png)).unwrap(), initial_png);

    let a_body = markdown("仅 A 改过的新正文");
    fs::write(a_dir.join(body), &a_body).unwrap();
    mark_dirty(a);
    let published_a = a.sync_push(&remote).unwrap();
    let a_batch: RemoteBatch = serde_json::from_slice(
        &remote
            .get(&format!(
                "batches/{a_device}/{}.json",
                published_a.seq.unwrap()
            ))
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    let ChangeBody::Update { attachments, .. } = &a_batch.changes[0].body else {
        panic!("A 应只推送正文更新");
    };
    assert_eq!(
        attachments
            .iter()
            .map(|file| file.path.as_str())
            .collect::<Vec<_>>(),
        vec![body]
    );
    a.trash(std::slice::from_ref(&id)).unwrap();
    a.sync_push(&remote).unwrap();
    assert_eq!(a.empty_trash().unwrap(), vec![id.clone()]);

    let new_png = png_bytes(179);
    assert_ne!(new_png, initial_png);
    fs::write(b_dir.join(&png), &new_png).unwrap();
    let b_body_before_push = fs::read(b_dir.join(body)).unwrap();
    let b_png_before_push = fs::read(b_dir.join(&png)).unwrap();
    assert_eq!(b_body_before_push, old_body);
    assert_eq!(b_png_before_push, new_png);
    mark_dirty(b);
    let published_b = b.sync_push(&remote).unwrap();
    assert_eq!(published_b.seq, Some(1));
    assert_eq!(
        b.sync_status().unwrap().cursors[&a_device],
        original_peer_cursor
    );
    let b_batch: RemoteBatch = serde_json::from_slice(
        &remote
            .get(&format!("batches/{peer}/1.json"))
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(b_batch.changes.len(), 1);
    let change = &b_batch.changes[0];
    assert_eq!(change.item_id, id);
    let ChangeBody::Update { attachments, .. } = &change.body else {
        panic!("B 应只推送同路径的图片更新");
    };
    assert_eq!(
        attachments
            .iter()
            .map(|file| file.path.as_str())
            .collect::<Vec<_>>(),
        vec![png.as_str()]
    );
    println!("B 第一次推送只含图片变化；A 在 B 上的游标仍是 {original_peer_cursor}");

    assert_eq!(a.sync_pull(&remote).unwrap().batches, 1);
    let not_revived = a.item(&id).is_err() && a.trash_snapshot().unwrap().is_empty();
    let archive = a.info().root.join(".fullfold/sync/purge-recovery");
    let key = format!(
        "{:x}",
        Sha256::digest(format!("{id}\n{}", change.change_id))
    );
    let manifest = fs::read(archive.join("manifests").join(format!("{key}.json"))).unwrap();
    let entries: serde_json::Value = serde_json::from_slice(&manifest).unwrap();

    let evidence = std::env::var_os("FULLFOLD_TEST_PURGE_PAIRING_EVIDENCE")
        .map_or_else(|| root.path().join("retrieved"), PathBuf::from);
    fs::create_dir_all(&evidence).unwrap();
    fs::write(evidence.join("manifest.json"), manifest).unwrap();
    println!("A 推送时的正文 SHA-256 {:x}", Sha256::digest(&a_body));
    let mut pairs_match = true;
    for (relative, before) in [(body, b_body_before_push), (&png, b_png_before_push)] {
        let entry = entries["attachments"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["path"] == relative)
            .unwrap();
        let hash = entry["sha256"].as_str().unwrap();
        let from_b = evidence.join("b-before").join(relative);
        let from_archive = evidence.join("a-restored").join(relative);
        fs::create_dir_all(from_b.parent().unwrap()).unwrap();
        fs::create_dir_all(from_archive.parent().unwrap()).unwrap();
        fs::write(&from_b, &before).unwrap();
        fs::copy(archive.join("objects").join(hash), &from_archive).unwrap();
        let restored = fs::read(from_archive).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(&restored)), hash);
        assert_eq!(restored.len() as u64, entry["bytes"].as_u64().unwrap());
        let equal = restored == before;
        pairs_match &= equal;
        println!(
            "{relative}: B SHA-256 {:x}, A 归档 SHA-256 {hash}, 逐字节一致 {equal}",
            Sha256::digest(&before)
        );
    }
    let restored_md = fs::read_to_string(evidence.join("a-restored").join(body)).unwrap();
    let link_matches = restored_md.contains(&format!("]({relative_png})"))
        && evidence
            .join("a-restored")
            .join("files")
            .join(relative_png)
            .is_file();
    println!("相对图链指向取回 PNG {link_matches}；A 条目未复活 {not_revived}");
    assert!(
        pairs_match && link_matches && not_revived,
        "A 的清单必须取回 B 推送前的正文和同版原图，且不复活条目"
    );
}

struct AttachmentOpsStorage<'a> {
    remote: &'a LocalDirStorage,
    gets: RefCell<Vec<String>>,
    puts: RefCell<Vec<String>>,
    lists: RefCell<Vec<String>>,
}

impl<'a> AttachmentOpsStorage<'a> {
    fn new(remote: &'a LocalDirStorage) -> Self {
        Self {
            remote,
            gets: RefCell::new(Vec::new()),
            puts: RefCell::new(Vec::new()),
            lists: RefCell::new(Vec::new()),
        }
    }

    fn attachment_gets(&self) -> Vec<String> {
        self.gets
            .borrow()
            .iter()
            .filter(|key| key.starts_with("attachments/"))
            .cloned()
            .collect()
    }

    fn attachment_puts(&self) -> Vec<String> {
        self.puts
            .borrow()
            .iter()
            .filter(|key| key.starts_with("attachments/"))
            .cloned()
            .collect()
    }
}

impl SyncStorage for AttachmentOpsStorage<'_> {
    fn get(&self, key: &str) -> fullfold_core::Result<Option<Vec<u8>>> {
        self.gets.borrow_mut().push(key.to_string());
        self.remote.get(key)
    }

    fn get_bounded(&self, key: &str, max_bytes: u64) -> fullfold_core::Result<BoundedObject> {
        self.gets.borrow_mut().push(key.to_string());
        self.remote.get_bounded(key, max_bytes)
    }

    fn put(&self, key: &str, bytes: &[u8]) -> fullfold_core::Result<()> {
        self.puts.borrow_mut().push(key.to_string());
        self.remote.put(key, bytes)
    }

    fn list(&self, prefix: &str) -> fullfold_core::Result<Vec<String>> {
        self.lists.borrow_mut().push(prefix.to_string());
        self.remote.list(prefix)
    }

    fn put_if_version(
        &self,
        key: &str,
        bytes: &[u8],
        expected_version: Option<&str>,
    ) -> fullfold_core::Result<ConditionalPut> {
        let outcome = self.remote.put_if_version(key, bytes, expected_version)?;
        if matches!(outcome, ConditionalPut::Written { .. }) {
            self.puts.borrow_mut().push(key.to_string());
        }
        Ok(outcome)
    }
}

fn mark_item_dirty(library: &Fullfold, id: &str) {
    rusqlite::Connection::open(library.info().root.join(".fullfold/sync/state.db"))
        .unwrap()
        .execute(
            "INSERT OR IGNORE INTO dirty(item_id) VALUES(?1)",
            [id],
        )
        .unwrap();
}

#[test]
fn repair_title_only_update_recovers_peer_body_and_images_and_accepts_old_batch_field() {
    let root = tempfile::tempdir().unwrap();
    let devices = open_devices(root.path(), 2);
    let (a, b) = (&devices[0], &devices[1]);
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let id = capture_article(a, "# 原文\n\n标题修改不改正文。", 150, "标题原稿");
    a.sync_push(&remote).unwrap();
    assert_eq!(b.sync_pull(&remote).unwrap().items_created, 1);

    // 清空 A 的条目；B 只改标题，应携带并保全 B 当时完整的正文与原图。
    a.trash(std::slice::from_ref(&id)).unwrap();
    a.sync_push(&remote).unwrap();
    assert_eq!(a.empty_trash().unwrap(), vec![id.clone()]);

    b.patch(
        &id,
        &fullfold_core::Patch {
            title: Some("仅改标题".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    let expected_refs = files_tree(b, &id);
    let push_probe = AttachmentOpsStorage::new(&remote);
    let pushed = b.sync_push(&push_probe).unwrap();
    assert_eq!(pushed.seq, Some(1));
    assert_eq!(pushed.attachments_total, 0);
    assert_eq!(pushed.attachments_uploaded, 0);
    assert!(push_probe.attachment_gets().is_empty());
    assert!(push_probe.attachment_puts().is_empty());

    let peer = b.sync_status().unwrap().device_id.unwrap();
    let batch_key = format!("batches/{peer}/1.json");
    let batch: serde_json::Value =
        serde_json::from_slice(&remote.get(&batch_key).unwrap().unwrap()).unwrap();
    assert!(
        batch["changes"][0]["base"]
            .get("recovery_attachments")
            .is_some_and(|value| value.is_array()),
        "标题更新也必须携带同版恢复引用：{batch}"
    );
    let pull_probe = AttachmentOpsStorage::new(&remote);
    assert_eq!(a.sync_pull(&pull_probe).unwrap().batches, 1);
    assert!(!pull_probe.attachment_gets().is_empty(), "清空恢复应取回标题更新携带的原件");
    assert!(a.item(&id).is_err() && a.trash_snapshot().unwrap().is_empty());
    let change_id = batch["changes"][0]["change_id"].as_str().unwrap();
    let manifest = a
        .info()
        .root
        .join(".fullfold/sync/purge-recovery/manifests")
        .join(format!("{:x}.json", Sha256::digest(format!("{id}\n{change_id}"))));
    let record: serde_json::Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    assert_eq!(record["complete"], true);
    let archive = a.info().root.join(".fullfold/sync/purge-recovery");
    let attachments = record["attachments"].as_array().unwrap();
    assert_eq!(attachments.len(), expected_refs.len());
    let readme = fs::read_to_string(archive.join("README.txt")).unwrap();
    assert!(readme.contains("manifests/") && readme.contains("objects/<sha256>"));
    let retrieved = root.path().join("retrieved-by-readme");
    for (path, bytes) in &expected_refs {
        let entry = attachments
            .iter()
            .find(|entry| entry["path"] == path.as_str())
            .unwrap_or_else(|| panic!("恢复清单缺少 {path}"));
        let sha = format!("{:x}", Sha256::digest(bytes));
        assert_eq!(entry["sha256"], sha.as_str(), "{path}");
        let object = archive.join("objects").join(&sha);
        assert_eq!(
            fs::read(&object).unwrap(),
            *bytes,
            "恢复原件必须与 B 当时字节一致：{path}"
        );
        // 按 README/清单实际复制到新目录，确认正文与配图能直接取回。
        let target = retrieved.join(path);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::copy(&object, &target).unwrap();
        assert_eq!(fs::read(&target).unwrap(), *bytes);
    }
    assert_eq!(
        fs::read(retrieved.join("files/content.md")).unwrap(),
        expected_refs["files/content.md"],
        "按恢复说明复制后应能直接打开当时正文并找到同版配图"
    );

    // 旧候选批次已经带了恢复字段：兼容读取并同样按完整同版引用恢复。
    let root2 = tempfile::tempdir().unwrap();
    let devices2 = open_devices(root2.path(), 2);
    let (a2, b2) = (&devices2[0], &devices2[1]);
    let remote2 = LocalDirStorage::new(root2.path().join("remote2"));
    let id2 = capture_article(a2, "# 旧候选正文\n\n字段兼容。", 151, "旧候选标题");
    a2.sync_push(&remote2).unwrap();
    b2.sync_pull(&remote2).unwrap();
    a2.trash(std::slice::from_ref(&id2)).unwrap();
    a2.sync_push(&remote2).unwrap();
    assert_eq!(a2.empty_trash().unwrap(), vec![id2.clone()]);
    b2.patch(
        &id2,
        &fullfold_core::Patch {
            title: Some("旧候选改名".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    let expected_old_refs = files_tree(b2, &id2);
    let pushed2 = b2.sync_push(&remote2).unwrap();
    let peer2 = b2.sync_status().unwrap().device_id.unwrap();
    let key2 = format!("batches/{peer2}/{}.json", pushed2.seq.unwrap());
    let mut old_batch: serde_json::Value =
        serde_json::from_slice(&remote2.get(&key2).unwrap().unwrap()).unwrap();
    let refs: Vec<serde_json::Value> = expected_old_refs
        .iter()
        .map(|(path, bytes)| {
            serde_json::json!({
                "path": path,
                "sha256": format!("{:x}", Sha256::digest(bytes)),
                "bytes": bytes.len() as u64,
            })
        })
        .collect();
    old_batch["changes"][0]["base"]["recovery_attachments"] = serde_json::json!(refs);
    remote2
        .put(&key2, &serde_json::to_vec(&old_batch).unwrap())
        .unwrap();
    let old_parsed: RemoteBatch =
        serde_json::from_slice(&remote2.get(&key2).unwrap().unwrap()).unwrap();
    assert!(matches!(
        &old_parsed.changes[0].body,
        ChangeBody::Update { base, .. } if base.recovery_attachments.is_some()
    ));
    let pull_probe2 = AttachmentOpsStorage::new(&remote2);
    assert_eq!(a2.sync_pull(&pull_probe2).unwrap().batches, 1);
    assert!(!pull_probe2.attachment_gets().is_empty());
    assert!(a2.item(&id2).is_err() && a2.trash_snapshot().unwrap().is_empty());
    let change_id2 = old_batch["changes"][0]["change_id"].as_str().unwrap();
    let manifest2 = a2
        .info()
        .root
        .join(".fullfold/sync/purge-recovery/manifests")
        .join(format!("{:x}.json", Sha256::digest(format!("{id2}\n{change_id2}"))));
    let record2: serde_json::Value = serde_json::from_slice(&fs::read(&manifest2).unwrap()).unwrap();
    assert_eq!(record2["complete"], true);
    assert_eq!(record2["attachments"].as_array().unwrap().len(), expected_old_refs.len());
}

#[test]
fn legacy_batch_omitting_recovery_field_keeps_only_provable_change_and_later_clip() {
    let root = tempfile::tempdir().unwrap();
    let devices = open_devices(root.path(), 2);
    let (a, b) = (&devices[0], &devices[1]);
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let id = capture_article(a, "# 旧正文\n\n旧批次的证实范围。", 152, "省略字段旧批次");
    a.sync_push(&remote).unwrap();
    b.sync_pull(&remote).unwrap();
    a.trash(std::slice::from_ref(&id)).unwrap();
    a.sync_push(&remote).unwrap();
    assert_eq!(a.empty_trash().unwrap(), vec![id.clone()]);

    let b_dir = item_dir_of(b, &id);
    let (png, old_png) = referenced_images(b, &id)
        .into_iter()
        .find(|(path, _)| path.starts_with("files/inline/"))
        .unwrap();
    let new_png = png_bytes(182);
    assert_ne!(new_png, old_png);
    fs::write(b_dir.join(&png), &new_png).unwrap();
    mark_item_dirty(b, &id);
    let pushed = b.sync_push(&remote).unwrap();
    let peer = b.sync_status().unwrap().device_id.unwrap();
    let key = format!("batches/{peer}/{}.json", pushed.seq.unwrap());
    let mut old_batch: serde_json::Value =
        serde_json::from_slice(&remote.get(&key).unwrap().unwrap()).unwrap();
    old_batch["changes"][0]["base"]
        .as_object_mut()
        .unwrap()
        .remove("recovery_attachments");
    remote
        .put(&key, &serde_json::to_vec(&old_batch).unwrap())
        .unwrap();
    let parsed: RemoteBatch =
        serde_json::from_slice(&remote.get(&key).unwrap().unwrap()).unwrap();
    assert!(matches!(
        &parsed.changes[0].body,
        ChangeBody::Update { base, .. } if base.recovery_attachments.is_none()
    ));
    let probe = AttachmentOpsStorage::new(&remote);
    assert_eq!(a.sync_pull(&probe).unwrap().batches, 1);
    assert!(a.item(&id).is_err() && a.trash_snapshot().unwrap().is_empty());
    assert_eq!(
        probe.attachment_gets(),
        vec![format!("attachments/{:x}", Sha256::digest(&new_png))],
        "旧批次只能取本次明确变化的文件"
    );
    let change_id = &parsed.changes[0].change_id;
    let manifest = a
        .info()
        .root
        .join(".fullfold/sync/purge-recovery/manifests")
        .join(format!("{:x}.json", Sha256::digest(format!("{id}\n{change_id}"))));
    let record: serde_json::Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    assert_eq!(record["complete"], false);
    let entries = record["attachments"].as_array().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["path"], png.as_str());
    assert_eq!(
        entries[0]["sha256"],
        format!("{:x}", Sha256::digest(&new_png))
    );

    let mut later = article_payload("后续无关剪藏。", 183, "后续剪藏");
    later.source.url = "https://example.test/later-old-batch".to_string();
    let later_id = b.save_capture(&later, &mut |_| {}).unwrap().items[0].clone();
    assert!(b.sync_push(&remote).unwrap().seq.is_some());
    assert!(a.sync_pull(&remote).unwrap().batches >= 1);
    assert!(a.item(&later_id).is_ok());
    assert!(a.item(&id).is_err());
}

#[test]
fn purged_recovery_records_unavailable_object_and_keeps_later_clips_moving() {
    let root = tempfile::tempdir().unwrap();
    let devices = open_devices(root.path(), 2);
    let (a, b) = (&devices[0], &devices[1]);
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let id = capture_article(a, "# 原始正文\n\n缺少一个未改配图。", 153, "不可用原件");
    a.sync_push(&remote).unwrap();
    b.sync_pull(&remote).unwrap();
    a.trash(std::slice::from_ref(&id)).unwrap();
    a.sync_push(&remote).unwrap();
    assert_eq!(a.empty_trash().unwrap(), vec![id.clone()]);

    let b_dir = item_dir_of(b, &id);
    let body = "files/content.md";
    let new_body = "# 修改后的正文\n\n未改配图缺失。\n".as_bytes();
    fs::write(b_dir.join(body), new_body).unwrap();
    mark_item_dirty(b, &id);
    let pushed = b.sync_push(&remote).unwrap();
    let peer = b.sync_status().unwrap().device_id.unwrap();
    let key = format!("batches/{peer}/{}.json", pushed.seq.unwrap());
    let parsed: RemoteBatch =
        serde_json::from_slice(&remote.get(&key).unwrap().unwrap()).unwrap();
    let ChangeBody::Update {
        base, attachments, ..
    } = &parsed.changes[0].body
    else {
        panic!("expected update");
    };
    let recovery = base.recovery_attachments.as_ref().expect("可证明原稿引用");
    let delta_paths: BTreeSet<&str> = attachments.iter().map(|f| f.path.as_str()).collect();
    let missing_ref = recovery
        .iter()
        .find(|file| file.path.ends_with(".png") && !delta_paths.contains(file.path.as_str()))
        .unwrap()
        .clone();
    let remote_object = remote.root().join("attachments").join(&missing_ref.sha256);
    assert!(remote_object.is_file());
    let parked = root.path().join("parked-unavailable-object");
    fs::rename(&remote_object, &parked).unwrap();

    let pull = a.sync_pull(&remote).unwrap();
    assert_eq!(pull.batches, 1);
    assert!(a.item(&id).is_err() && a.trash_snapshot().unwrap().is_empty());
    let change_id = &parsed.changes[0].change_id;
    let archive = a.info().root.join(".fullfold/sync/purge-recovery");
    let manifest = archive
        .join("manifests")
        .join(format!("{:x}.json", Sha256::digest(format!("{id}\n{change_id}"))));
    let record: serde_json::Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    assert_eq!(record["complete"], false);
    let missing = record["missing"].as_array().expect("缺失对象必须可定位");
    assert!(missing.iter().any(|entry| {
        entry["path"] == missing_ref.path.as_str()
            && entry["sha256"] == missing_ref.sha256.as_str()
    }));
    let available = record["attachments"].as_array().unwrap();
    assert!(available.iter().any(|entry| entry["path"] == body));
    assert!(available.iter().all(|entry| entry["sha256"] != missing_ref.sha256.as_str()));
    for entry in available {
        let sha = entry["sha256"].as_str().unwrap();
        assert!(archive.join("objects").join(sha).is_file());
    }

    let mut later = article_payload("不可用原件后的无关剪藏。", 184, "后续剪藏");
    later.source.url = "https://example.test/later-unavailable".to_string();
    let later_id = b.save_capture(&later, &mut |_| {}).unwrap().items[0].clone();
    assert!(b.sync_push(&remote).unwrap().seq.is_some());
    assert!(a.sync_pull(&remote).unwrap().batches >= 1);
    assert!(a.item(&later_id).is_ok());
    assert!(a.item(&id).is_err());
}

fn run_production_sync(lib: &Fullfold, remote: &LocalDirStorage) {
    let cancel = AtomicBool::new(false);
    let summary = lib
        .cloud_sync_run_with_storage(remote, CloudSyncAction::SyncNow, &cancel, &mut |_| {})
        .unwrap_or_else(|error| panic!("生产同步路径失败：{error}"));
    assert!(summary.status.enabled);
}

fn manifest_path_for(lib: &Fullfold, id: &str, change_id: &str) -> PathBuf {
    lib.info()
        .root
        .join(".fullfold/sync/purge-recovery/manifests")
        .join(format!("{:x}.json", Sha256::digest(format!("{id}\n{change_id}"))))
}

fn assert_manifest_matches_tree(
    lib: &Fullfold,
    id: &str,
    change_id: &str,
    expected: &BTreeMap<String, Vec<u8>>,
) {
    let manifest = manifest_path_for(lib, id, change_id);
    let record: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    assert_eq!(record["complete"], true, "恢复清单必须完整：{}", manifest.display());
    let entries = record["attachments"].as_array().unwrap();
    assert_eq!(entries.len(), expected.len(), "恢复清单文件数应与当时版本一致");
    let archive = lib.info().root.join(".fullfold/sync/purge-recovery/objects");
    for (path, bytes) in expected {
        let entry = entries
            .iter()
            .find(|entry| entry["path"] == path.as_str())
            .unwrap_or_else(|| panic!("恢复清单缺少 {path}"));
        let sha = format!("{:x}", Sha256::digest(bytes));
        assert_eq!(entry["sha256"], sha.as_str(), "恢复哈希不一致：{path}");
        assert_eq!(entry["bytes"], bytes.len() as u64, "恢复字节数不一致：{path}");
        assert_eq!(
            fs::read(archive.join(&sha)).unwrap(),
            *bytes,
            "恢复原件必须与当时字节逐字节一致：{path}"
        );
    }
}

fn read_pending_json(lib: &Fullfold, id: &str) -> serde_json::Value {
    let conn = rusqlite::Connection::open(lib.info().root.join(".fullfold/sync/state.db")).unwrap();
    let body: String = conn
        .query_row("SELECT body FROM pending WHERE item_id = ?1", [id], |row| row.get(0))
        .unwrap();
    serde_json::from_str(&body).unwrap()
}

fn overwrite_pending_json(lib: &Fullfold, id: &str, body: &serde_json::Value) {
    let conn = rusqlite::Connection::open(lib.info().root.join(".fullfold/sync/state.db")).unwrap();
    conn.execute(
        "UPDATE pending SET body = ?2 WHERE item_id = ?1",
        rusqlite::params![id, serde_json::to_string(body).unwrap()],
    )
    .unwrap();
}

#[test]
fn production_pull_first_purge_recovery_keeps_peer_old_body_with_new_image() {
    let root = tempfile::tempdir().unwrap();
    let devices = open_devices(root.path(), 2);
    let (a, b) = (&devices[0], &devices[1]);
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let id = capture_article(a, "# 共用旧正文\n\n图片配对。", 100, "首次来源配对");
    run_production_sync(a, &remote);
    run_production_sync(b, &remote);

    let body_path = "files/content.md";
    let b_dir = item_dir_of(b, &id);
    let a_dir = item_dir_of(a, &id);
    let old_body = fs::read(b_dir.join(body_path)).unwrap();
    let old_tree = files_tree(b, &id);
    let png_path = old_tree
        .keys()
        .find(|path| path.starts_with("files/inline/"))
        .cloned()
        .expect("文章应含正文配图");
    let old_png = old_tree[&png_path].clone();

    // 甲上传新正文后清空本地条目（生产先收后发）。
    let new_body = "# 甲的新正文\n\n旧图不跟随甲正文。\n".as_bytes().to_vec();
    assert_ne!(new_body, old_body);
    fs::write(a_dir.join(body_path), &new_body).unwrap();
    mark_item_dirty(a, &id);
    run_production_sync(a, &remote);
    a.trash(std::slice::from_ref(&id)).unwrap();
    run_production_sync(a, &remote);
    assert_eq!(a.empty_trash().unwrap(), vec![id.clone()]);
    // 保留本机待发 Purge 不推送，模拟对端尚未看到清空操作时先上传离线修改。

    // 乙离线只换图；生产路径先拉取甲的正文更新与移入回收站，再推送图片更新。
    let new_png = png_bytes(179);
    assert_ne!(new_png, old_png);
    fs::write(b_dir.join(&png_path), &new_png).unwrap();
    mark_item_dirty(b, &id);
    run_production_sync(b, &remote);

    let b_device = b.sync_status().unwrap().device_id.unwrap();
    let b_batch: RemoteBatch = serde_json::from_slice(
        &remote
            .get(&format!("batches/{b_device}/1.json"))
            .unwrap()
            .expect("乙应发布图片更新批次"),
    )
    .unwrap();
    let ChangeBody::Update { attachments, .. } = &b_batch.changes[0].body else {
        panic!("乙应推送更新");
    };
    assert_eq!(
        attachments.iter().map(|file| file.path.as_str()).collect::<Vec<_>>(),
        vec![png_path.as_str()],
        "乙只应上传换掉的图片，不重传正文"
    );

    // 甲先拉取对端批次，应完整保稿，条目不复活（待发 Purge 仍保留）。
    a.sync_pull(&remote).unwrap();
    assert!(a.item(&id).is_err());
    assert!(a.trash_snapshot().unwrap().is_empty());
    let change_id = &b_batch.changes[0].change_id;
    let manifest = manifest_path_for(a, &id, change_id);
    let record: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    assert_eq!(record["complete"], true);
    let entries = record["attachments"].as_array().unwrap();
    let body_entry = entries
        .iter()
        .find(|entry| entry["path"] == body_path)
        .expect("恢复清单应有正文");
    assert_eq!(
        body_entry["sha256"],
        format!("{:x}", Sha256::digest(&old_body)).as_str(),
        "必须保留乙的旧正文而不是甲的新正文"
    );
    assert_ne!(
        body_entry["sha256"],
        format!("{:x}", Sha256::digest(&new_body)).as_str()
    );
    let png_entry = entries
        .iter()
        .find(|entry| entry["path"] == png_path.as_str())
        .expect("恢复清单应有换后的图片");
    assert_eq!(
        png_entry["sha256"],
        format!("{:x}", Sha256::digest(&new_png)).as_str()
    );
    let archive = a.info().root.join(".fullfold/sync/purge-recovery/objects");
    assert_eq!(
        fs::read(archive.join(body_entry["sha256"].as_str().unwrap())).unwrap(),
        old_body
    );
    assert_eq!(
        fs::read(archive.join(png_entry["sha256"].as_str().unwrap())).unwrap(),
        new_png
    );
}

#[test]
fn production_pull_first_title_only_recovers_peer_body_and_images() {
    let root = tempfile::tempdir().unwrap();
    let devices = open_devices(root.path(), 2);
    let (a, b) = (&devices[0], &devices[1]);
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let id = capture_article(a, "# 共用旧正文\n\n只改标题测试。", 150, "标题原稿");
    run_production_sync(a, &remote);
    run_production_sync(b, &remote);

    let old_body = fs::read(item_dir_of(b, &id).join("files/content.md")).unwrap();
    let a_dir = item_dir_of(a, &id);
    let new_body = "# 甲先改的新正文\n\n标题不改正文。\n".as_bytes().to_vec();
    assert_ne!(new_body, old_body);
    fs::write(a_dir.join("files/content.md"), &new_body).unwrap();
    mark_item_dirty(a, &id);
    run_production_sync(a, &remote);
    a.trash(std::slice::from_ref(&id)).unwrap();
    run_production_sync(a, &remote);
    assert_eq!(a.empty_trash().unwrap(), vec![id.clone()]);
    // 保留本机待发 Purge 不推送，模拟对端尚未看到清空操作时先上传离线修改。

    // 乙只改标题；同步前乙完整图文（旧正文+旧图）应作为找回原稿。
    b.patch(
        &id,
        &fullfold_core::Patch {
            title: Some("乙只改标题".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    let expected_peer = files_tree(b, &id);
    assert_eq!(expected_peer["files/content.md"], old_body);

    run_production_sync(b, &remote);
    let b_device = b.sync_status().unwrap().device_id.unwrap();
    let b_batch: RemoteBatch = serde_json::from_slice(
        &remote
            .get(&format!("batches/{b_device}/1.json"))
            .unwrap()
            .expect("乙应发布标题更新批次"),
    )
    .unwrap();
    assert!(matches!(
        &b_batch.changes[0].body,
        ChangeBody::Update { attachments, base, .. }
            if attachments.is_empty() && base.recovery_attachments.is_some()
    ));

    a.sync_pull(&remote).unwrap();
    assert!(a.item(&id).is_err());
    assert!(a.trash_snapshot().unwrap().is_empty());
    let change_id = &b_batch.changes[0].change_id;
    assert_manifest_matches_tree(a, &id, change_id, &expected_peer);
    let manifest = manifest_path_for(a, &id, change_id);
    let record: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    let body_entry = record["attachments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["path"] == "files/content.md")
        .unwrap();
    assert_eq!(
        body_entry["sha256"],
        format!("{:x}", Sha256::digest(&old_body)).as_str(),
        "只改标题也必须找回乙当时的旧正文"
    );
    assert_ne!(
        body_entry["sha256"],
        format!("{:x}", Sha256::digest(&new_body)).as_str()
    );
}

#[test]
fn production_pull_first_same_device_body_then_image_keeps_two_complete_versions() {
    let root = tempfile::tempdir().unwrap();
    let devices = open_devices(root.path(), 2);
    let (a, b) = (&devices[0], &devices[1]);
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let id = capture_article(a, "# 初版正文\n\n同端两版。", 160, "同端两版");
    run_production_sync(a, &remote);
    run_production_sync(b, &remote);

    // 甲先清空，乙随后在同一条目上先更新正文，再只换图片。
    a.trash(std::slice::from_ref(&id)).unwrap();
    run_production_sync(a, &remote);
    assert_eq!(a.empty_trash().unwrap(), vec![id.clone()]);
    // 保留本机待发 Purge 不推送，模拟对端尚未看到清空操作时先上传离线修改。

    let b_dir = item_dir_of(b, &id);
    let old_image_path = files_tree(b, &id)
        .keys()
        .find(|path| path.starts_with("files/inline/"))
        .cloned()
        .unwrap();
    let old_image = fs::read(b_dir.join(&old_image_path)).unwrap();
    let new_body = "# 乙改后的正文\n\n配图也对应。
".as_bytes().to_vec();
    fs::write(b_dir.join("files/content.md"), &new_body).unwrap();
    mark_item_dirty(b, &id);
    let expected_v1 = files_tree(b, &id);
    run_production_sync(b, &remote);

    let b_device = b.sync_status().unwrap().device_id.unwrap();
    let batch_v1: RemoteBatch = serde_json::from_slice(
        &remote
            .get(&format!("batches/{b_device}/1.json"))
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    let change_v1 = &batch_v1.changes[0].change_id;
    a.sync_pull(&remote).unwrap();
    assert!(a.item(&id).is_err());
    assert_manifest_matches_tree(a, &id, change_v1, &expected_v1);
    let manifest_v1 = manifest_path_for(a, &id, change_v1);
    let first_bytes = fs::read(&manifest_v1).unwrap();

    let new_image = png_bytes(199);
    assert_ne!(new_image, old_image);
    fs::write(b_dir.join(&old_image_path), &new_image).unwrap();
    mark_item_dirty(b, &id);
    let expected_v2 = files_tree(b, &id);
    assert_eq!(expected_v2["files/content.md"], new_body);
    run_production_sync(b, &remote);

    let batch_v2: RemoteBatch = serde_json::from_slice(
        &remote
            .get(&format!("batches/{b_device}/2.json"))
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    let change_v2 = &batch_v2.changes[0].change_id;
    assert_ne!(change_v1, change_v2);
    a.sync_pull(&remote).unwrap();
    assert!(a.item(&id).is_err());
    assert_eq!(
        fs::read(&manifest_v1).unwrap(),
        first_bytes,
        "两次版本各自保留，后一版不得覆盖前一版清单"
    );
    assert_manifest_matches_tree(a, &id, change_v1, &expected_v1);
    assert_manifest_matches_tree(a, &id, change_v2, &expected_v2);
    assert_eq!(
        expected_v1[&old_image_path].len(),
        old_image.len(),
        "第一版保存换图前的旧图"
    );
    assert_eq!(expected_v2[&old_image_path], new_image, "第二版保存新图");
}

#[test]
fn protection_failure_keeps_local_edit_and_retry_reuses_same_stamp() {
    let root = tempfile::tempdir().unwrap();
    let devices = open_devices(root.path(), 2);
    let (a, b) = (&devices[0], &devices[1]);
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let id = capture_article(a, "# 保护失败旧正文\n\n仍应保留。", 170, "保护失败");
    run_production_sync(a, &remote);
    run_production_sync(b, &remote);

    let body_path = "files/content.md";
    let b_dir = item_dir_of(b, &id);
    let old_body = fs::read(b_dir.join(body_path)).unwrap();
    let png_path = files_tree(b, &id)
        .keys()
        .find(|path| path.starts_with("files/inline/"))
        .cloned()
        .unwrap();
    let old_png = fs::read(b_dir.join(&png_path)).unwrap();

    // 乙先有离线换图待发，再模拟旧状态缺少保护引用。
    let new_png = png_bytes(189);
    assert_ne!(new_png, old_png);
    fs::write(b_dir.join(&png_path), &new_png).unwrap();
    mark_item_dirty(b, &id);
    b.sync_pull(&remote).unwrap();
    let mut pending = read_pending_json(b, &id);
    let stamp = pending["stamp"].as_str().unwrap().to_string();
    pending["body"]["base"]
        .as_object_mut()
        .unwrap()
        .remove("recovery_attachments");
    overwrite_pending_json(b, &id, &pending);

    // 甲上传新正文。
    let new_body = "# 甲的新正文\n\n不能被覆盖丢失乙离线稿。\n".as_bytes().to_vec();
    fs::write(item_dir_of(a, &id).join(body_path), &new_body).unwrap();
    mark_item_dirty(a, &id);
    run_production_sync(a, &remote);
    a.trash(std::slice::from_ref(&id)).unwrap();
    run_production_sync(a, &remote);
    assert_eq!(a.empty_trash().unwrap(), vec![id.clone()]);
    // 保留本机待发 Purge 不推送，模拟对端尚未看到清空操作时先上传离线修改。

    // 注入保护写入失败：拉取必须先报错并保留乙离线正文与图片文件。
    let state = b.info().root.join(".fullfold/sync/state.db");
    {
        let conn = rusqlite::Connection::open(&state).unwrap();
        conn.execute_batch(
            "CREATE TRIGGER reject_pending_update BEFORE UPDATE ON pending
             BEGIN SELECT RAISE(FAIL, 'injected protect failure'); END;
             CREATE TRIGGER reject_pending_insert BEFORE INSERT ON pending
             BEGIN SELECT RAISE(FAIL, 'injected protect failure'); END;",
        )
        .unwrap();
    }
    let cancel = AtomicBool::new(false);
    let failed = b.cloud_sync_run_with_storage(
        &remote,
        CloudSyncAction::SyncNow,
        &cancel,
        &mut |_| {},
    );
    assert!(failed.is_err(), "保护离线稿写入失败时同步必须报错重试");
    assert_eq!(fs::read(b_dir.join(body_path)).unwrap(), old_body);
    assert_eq!(fs::read(b_dir.join(&png_path)).unwrap(), new_png);
    assert_eq!(
        read_pending_json(b, &id)["stamp"].as_str().unwrap(),
        stamp,
        "失败后待发稳定标识不变"
    );
    {
        let conn = rusqlite::Connection::open(&state).unwrap();
        conn.execute_batch(
            "DROP TRIGGER reject_pending_update;
             DROP TRIGGER reject_pending_insert;",
        )
        .unwrap();
    }

    // 去除故障后重试：先补齐保护再覆盖并推送，批次沿用同一变更标识。
    run_production_sync(b, &remote);
    let b_device = b.sync_status().unwrap().device_id.unwrap();
    let b_batch: RemoteBatch = serde_json::from_slice(
        &remote
            .get(&format!("batches/{b_device}/1.json"))
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(b_batch.changes[0].change_id, stamp);
    a.sync_pull(&remote).unwrap();
    assert!(a.item(&id).is_err());
    let manifest = manifest_path_for(a, &id, &stamp);
    let record: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    assert_eq!(record["complete"], true);
    let entries = record["attachments"].as_array().unwrap();
    assert_eq!(
        entries
            .iter()
            .find(|entry| entry["path"] == body_path)
            .unwrap()["sha256"],
        format!("{:x}", Sha256::digest(&old_body)).as_str()
    );
    assert_eq!(
        entries
            .iter()
            .find(|entry| entry["path"] == png_path.as_str())
            .unwrap()["sha256"],
        format!("{:x}", Sha256::digest(&new_png)).as_str()
    );
    let manifests = fs::read_dir(manifest.parent().unwrap())
        .unwrap()
        .filter_map(|entry| entry.ok())
        .count();
    assert_eq!(manifests, 1, "重试同一稳定标识不得生成重复清单");
}
