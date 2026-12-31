//! T2 增量同步与真实写入口回归：全部在临时隔离图库与本地目录远端内运行。

use std::cell::RefCell;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use fullfold_core::recapture::RecaptureChoice;
use fullfold_core::sync::{BoundedObject, ConditionalPut, LocalDirStorage, SyncStorage};
use fullfold_core::{
    Backend, CaptureArticle, CaptureImage, CaptureKind, CapturePayload, CaptureSource, Filter,
    Fullfold, Highlight, HighlightOp, ImageNote, ImportSource, ItemStatus, Patch, ScopeFilter,
    Sort, VideoNote,
};
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};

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

struct Pair {
    a: Fullfold,
    b: Fullfold,
    lib_b: PathBuf,
    remote: LocalDirStorage,
}

fn open_pair(root: &Path) -> Pair {
    let lib_a = root.join("lib_a");
    let lib_b = root.join("lib_b");
    let a = Fullfold::open(&lib_a).unwrap();
    fs::create_dir_all(lib_b.join(".fullfold")).unwrap();
    fs::copy(
        lib_a.join(".fullfold").join("library.json"),
        lib_b.join(".fullfold").join("library.json"),
    )
    .unwrap();
    let b = Fullfold::open(&lib_b).unwrap();
    let remote = LocalDirStorage::new(root.join("remote"));
    Pair {
        a,
        b,
        lib_b,
        remote,
    }
}

fn enable_pair(pair: &Pair) {
    let sa = pair.a.sync_enable().unwrap();
    let sb = pair.b.sync_enable().unwrap();
    assert!(sa.enabled && sb.enabled);
    assert_ne!(sa.device_id, sb.device_id);
}

fn import_png(library: &Fullfold, name: &str, bytes: Vec<u8>) -> String {
    let report = library
        .import(
            vec![ImportSource::Bytes {
                bytes,
                filename: name.to_string(),
            }],
            &mut |_| {},
        )
        .unwrap();
    report.imported_ids[0].clone()
}

fn item_dir_of(library: &Fullfold, id: &str) -> PathBuf {
    let file = library.original_path(&id.to_string()).unwrap();
    let mut dir = file.parent().unwrap().to_path_buf();
    while !dir.join("item.json").is_file() {
        dir = dir
            .parent()
            .expect("条目目录应包含 item.json")
            .to_path_buf();
    }
    dir
}

fn copy_dir_all(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir_all(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).unwrap();
        }
    }
}

fn item_json(library: &Fullfold, id: &str) -> serde_json::Value {
    let dir = item_dir_of(library, id);
    serde_json::from_slice(&fs::read(dir.join("item.json")).unwrap()).unwrap()
}

struct ProbeStorage<'a> {
    inner: &'a LocalDirStorage,
    gets: RefCell<Vec<String>>,
    puts: RefCell<Vec<String>>,
    lists: RefCell<Vec<String>>,
}

impl<'a> ProbeStorage<'a> {
    fn new(inner: &'a LocalDirStorage) -> Self {
        Self {
            inner,
            gets: RefCell::new(Vec::new()),
            puts: RefCell::new(Vec::new()),
            lists: RefCell::new(Vec::new()),
        }
    }
    fn attachment_ops(&self) -> usize {
        self.gets
            .borrow()
            .iter()
            .chain(self.puts.borrow().iter())
            .filter(|key| key.starts_with("attachments/"))
            .count()
    }
}

impl SyncStorage for ProbeStorage<'_> {
    fn get(&self, key: &str) -> fullfold_core::Result<Option<Vec<u8>>> {
        self.gets.borrow_mut().push(key.to_string());
        self.inner.get(key)
    }
    fn get_bounded(&self, key: &str, max_bytes: u64) -> fullfold_core::Result<BoundedObject> {
        self.gets.borrow_mut().push(key.to_string());
        self.inner.get_bounded(key, max_bytes)
    }
    fn put(&self, key: &str, bytes: &[u8]) -> fullfold_core::Result<()> {
        self.puts.borrow_mut().push(key.to_string());
        self.inner.put(key, bytes)
    }
    fn list(&self, prefix: &str) -> fullfold_core::Result<Vec<String>> {
        self.lists.borrow_mut().push(prefix.to_string());
        self.inner.list(prefix)
    }
    fn put_if_version(
        &self,
        key: &str,
        bytes: &[u8],
        expected_version: Option<&str>,
    ) -> fullfold_core::Result<ConditionalPut> {
        let outcome = self.inner.put_if_version(key, bytes, expected_version)?;
        if matches!(outcome, ConditionalPut::Written { .. }) {
            self.puts.borrow_mut().push(key.to_string());
        }
        Ok(outcome)
    }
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

fn contains_text_in_dir(dir: &Path, needle: &str) -> bool {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        let Ok(entries) = fs::read_dir(&current) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if let Ok(text) = fs::read_to_string(&path)
                && text.contains(needle)
            {
                return true;
            }
        }
    }
    false
}

fn relative_files(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        let Ok(entries) = fs::read_dir(&current) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if let Ok(rel) = path.strip_prefix(dir) {
                out.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn empty_library_joins_remote_and_rejects_non_empty_or_bad_header() {
    let root = tempfile::tempdir().unwrap();
    let lib_a = root.path().join("lib_a");
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let a = Fullfold::open(&lib_a).unwrap();
    a.sync_enable().unwrap();
    let id = import_png(&a, "sample.png", png_bytes(20));
    assert_eq!(a.sync_push(&remote).unwrap().changes, 1);
    let remote_library_id = a.info().id;

    // 全新空库（默认自己生成的图库 ID）加入远端后采用远端身份并拉取条目。
    let lib_b = root.path().join("lib_empty");
    let mut b = Fullfold::open(&lib_b).unwrap();
    assert_ne!(b.info().id, remote_library_id);
    let status = b.sync_join(&remote).unwrap();
    assert_eq!(
        status.library_id.as_deref(),
        Some(remote_library_id.as_str())
    );
    assert_eq!(b.info().id, remote_library_id);
    assert_ne!(status.device_id, a.sync_status().unwrap().device_id);
    let pulled = b.sync_pull(&remote).unwrap();
    assert_eq!(pulled.items_created, 1);
    assert!(b.item(&id).is_ok());

    // 非空图库拒绝加入且不改变身份。
    let lib_c = root.path().join("lib_nonempty");
    let c = Fullfold::open(&lib_c).unwrap();
    import_png(&c, "c.png", png_bytes(21));
    let c_id = c.info().id;
    let err = c.sync_join(&remote).unwrap_err().to_string();
    assert!(err.contains("空图库"), "{err}");
    assert_eq!(c.info().id, c_id);
    assert!(!c.sync_status().unwrap().enabled);

    // 协议过高拒绝加入；缺少远端库头也明确拒绝。
    let raw_path = root.path().join("remote").join("library.json");
    let backup = fs::read(&raw_path).unwrap();
    let mut header: serde_json::Value = serde_json::from_slice(&backup).unwrap();
    header["protocol"] = serde_json::json!(99);
    fs::write(&raw_path, serde_json::to_vec(&header).unwrap()).unwrap();
    let lib_d = root.path().join("lib_bad_proto");
    let d = Fullfold::open(&lib_d).unwrap();
    let err = d.sync_join(&remote).unwrap_err().to_string();
    assert!(err.contains("协议版本过高"), "{err}");
    let d_id = d.info().id;
    assert_eq!(d.info().id, d_id);
    fs::write(&raw_path, &backup).unwrap();
    fs::remove_file(&raw_path).unwrap();
    let err = d.sync_join(&remote).unwrap_err().to_string();
    assert!(err.contains("不存在"), "{err}");
    let _ = &mut b;
}

#[test]
fn copied_full_library_rebinds_device_without_reusing_batches_or_progress() {
    let root = tempfile::tempdir().unwrap();
    let lib_a = root.path().join("lib_a");
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let a = Fullfold::open(&lib_a).unwrap();
    a.sync_enable().unwrap();
    let _first = import_png(&a, "first.png", png_bytes(30));
    assert_eq!(a.sync_push(&remote).unwrap().seq, Some(1));
    let second = import_png(&a, "second.png", png_bytes(31));
    let original_status = a.sync_status().unwrap();
    assert_eq!(original_status.pending_changes, 1);
    let original_device = original_status.device_id.unwrap();
    drop(a);

    // 完整复制图库目录（含 .fullfold/sync/state.db）到另一路径。
    let lib_copy = root.path().join("lib_copy");
    copy_dir_all(&lib_a, &lib_copy);
    let a = Fullfold::open(&lib_a).unwrap();
    let copied = Fullfold::open(&lib_copy).unwrap();
    let copy_status = copied.sync_status().unwrap();
    let copy_device = copy_status.device_id.clone().unwrap();
    assert_ne!(copy_device, original_device, "复制库必须分配新设备 ID");
    assert_eq!(copy_status.next_batch_seq, 1, "复制库批次序号必须重置");
    assert_eq!(copy_status.pending_changes, 1);

    let clone_push = copied.sync_push(&remote).unwrap();
    assert_eq!(clone_push.seq, Some(1));
    assert_eq!(clone_push.changes, 1);
    // 克隆的批次必须在新设备目录，不能覆盖原设备批次或进度。
    let remote_keys = remote.list("batches/").unwrap();
    assert!(remote_keys.contains(&format!("batches/{original_device}/1.json")));
    assert!(remote_keys.contains(&format!("batches/{copy_device}/1.json")));
    assert_eq!(remote_keys.len(), 2);
    let original_progress = remote
        .get(&format!("devices/{original_device}/progress.json"))
        .unwrap()
        .unwrap();
    let original_progress: serde_json::Value = serde_json::from_slice(&original_progress).unwrap();
    assert_eq!(original_progress["latest_seq"], 1);
    let clone_progress = remote
        .get(&format!("devices/{copy_device}/progress.json"))
        .unwrap()
        .unwrap();
    let clone_progress: serde_json::Value = serde_json::from_slice(&clone_progress).unwrap();
    assert_eq!(clone_progress["latest_seq"], 1);

    // 原设备继续用自己的下一批次序号推送，不冒用克隆批次。
    let original_push = a.sync_push(&remote).unwrap();
    assert_eq!(original_push.seq, Some(2));
    assert_eq!(original_push.changes, 1);
    assert!(
        remote
            .list("batches/")
            .unwrap()
            .contains(&format!("batches/{original_device}/2.json"))
    );
    let batch = remote
        .get(&format!("batches/{original_device}/2.json"))
        .unwrap()
        .unwrap();
    let batch: serde_json::Value = serde_json::from_slice(&batch).unwrap();
    assert!(batch["changes"].as_array().unwrap().iter().all(|change| {
        change["item_id"] == second
            && change["change_id"]
                .as_str()
                .unwrap()
                .starts_with(&original_device)
    }));
}

#[test]
fn metadata_fields_roundtrip_conflict_merge_and_local_only_fields_survive() {
    let root = tempfile::tempdir().unwrap();
    let mut pair = open_pair(root.path());
    enable_pair(&pair);
    let id = import_png(&pair.a, "meta.png", png_bytes(40));
    pair.a.sync_push(&pair.remote).unwrap();
    pair.b.sync_pull(&pair.remote).unwrap();

    // B 侧仅本机字段：Quiet 关联、来源路径和未识别 extra 字段，远端更新不得覆盖。
    pair.b
        .patch(
            &id,
            &Patch {
                source_path: Some("/tmp/local-only-source.png".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
    let item_dir_b = item_dir_of(&pair.b, &id);
    let mut raw_b = item_json(&pair.b, &id);
    raw_b["quiet_doc"] = serde_json::json!({
        "library": "local",
        "library_path": "/tmp/local-quiet",
        "path": "doc/inbox/local.xml"
    });
    raw_b["future_extra_field"] = serde_json::json!({"keep": 42, "nested": ["a"]});
    fs::write(
        item_dir_b.join("item.json"),
        serde_json::to_vec_pretty(&raw_b).unwrap(),
    )
    .unwrap();
    pair.b = Fullfold::open(&pair.lib_b).unwrap();

    // A 侧修改全部可同步字段（包括增量批注/标注），并保留自己的本机来源路径。
    let highlight = Highlight {
        id: "hl_sync_1".to_string(),
        start: 0,
        end: 4,
        quote: "正文片段".to_string(),
        note: "A 批注".to_string(),
        ..Default::default()
    };
    let image_note = ImageNote {
        id: "mn_sync_1".to_string(),
        x: 0.4,
        y: 0.6,
        text: "图片标注".to_string(),
        ..Default::default()
    };
    let video_note = VideoNote {
        id: "vn_sync_1".to_string(),
        video_id: "v0".to_string(),
        at_ms: 1500,
        text: "视频笔记".to_string(),
        ..Default::default()
    };
    pair.a
        .patch(
            &id,
            &Patch {
                note: Some("新的笔记".to_string()),
                tags: Some(vec!["tag-b".to_string(), "tag-a".to_string()]),
                rating: Some(4),
                read: Some(true),
                read_progress: Some(0.5),
                favorite: Some(true),
                status: Some(ItemStatus::Archived),
                source_path: Some("/tmp/a-source-should-not-sync.png".to_string()),
                highlight_ops: vec![HighlightOp::Add(highlight.clone())],
                image_notes: Some(vec![image_note.clone()]),
                video_notes: Some(vec![video_note.clone()]),
                ..Default::default()
            },
        )
        .unwrap();

    // 改元数据不读原件：把原件临时设为不可读，推送仍必须成功且无附件读写。
    let original = pair.a.original_path(&id).unwrap();
    let permissions = fs::metadata(&original).unwrap().permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut locked = permissions.clone();
        locked.set_mode(0o000);
        fs::set_permissions(&original, locked).unwrap();
    }
    let push_probe = ProbeStorage::new(&pair.remote);
    let pushed = pair.a.sync_push(&push_probe).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut restored = permissions.clone();
        restored.set_mode(0o600);
        fs::set_permissions(&original, restored).unwrap();
    }
    assert_eq!(
        pushed.changes, 1,
        "应只发这一条条目增量更新（不含未变的图库配置）"
    );
    assert_eq!(pushed.attachments_total, 0);
    assert_eq!(
        push_probe.attachment_ops(),
        0,
        "元数据编辑不得读取或上传原件"
    );

    let pull_probe = ProbeStorage::new(&pair.remote);
    let pulled = pair.b.sync_pull(&pull_probe).unwrap();
    assert_eq!(pulled.items_updated, 1);
    assert_eq!(pull_probe.attachment_ops(), 0, "纯元数据增量拉取不得读附件");
    assert_eq!(*pull_probe.lists.borrow(), vec!["devices/".to_string()]);

    let item_b = pair.b.item(&id).unwrap();
    assert_eq!(item_b.note, "新的笔记");
    assert_eq!(item_b.tags, vec!["tag-a".to_string(), "tag-b".to_string()]);
    assert_eq!(item_b.rating, 4);
    assert!(item_b.read);
    assert!((item_b.read_progress - 0.5).abs() < f32::EPSILON);
    assert!(item_b.favorite);
    assert_eq!(item_b.status, ItemStatus::Archived);
    assert_eq!(item_b.highlights, vec![highlight.clone()]);
    assert_eq!(item_b.image_notes, vec![image_note]);
    assert_eq!(item_b.video_notes, vec![video_note]);
    // 本机字段保持 B 的值，不被 A 的 source_path 覆盖，也不丢 quiet_doc/unknown extra。
    assert_eq!(
        item_b.source_path.as_deref(),
        Some("/tmp/local-only-source.png")
    );
    assert_eq!(
        item_b.quiet_doc.as_ref().map(|doc| doc.path.as_str()),
        Some("doc/inbox/local.xml")
    );
    let raw_after = item_json(&pair.b, &id);
    assert_eq!(raw_after["future_extra_field"], raw_b["future_extra_field"]);

    // 离线并发改同一批增量字段：笔记保留双方原文、评分取高、同 ID 批注都保留。
    pair.a
        .patch(
            &id,
            &Patch {
                note: Some("离线 A 笔记".to_string()),
                rating: Some(3),
                highlight_ops: vec![HighlightOp::Update(Highlight {
                    id: "hl_sync_1".to_string(),
                    note: "A 修改批注".to_string(),
                    ..highlight.clone()
                })],
                ..Default::default()
            },
        )
        .unwrap();
    pair.b
        .patch(
            &id,
            &Patch {
                note: Some("离线 B 笔记".to_string()),
                rating: Some(5),
                highlight_ops: vec![HighlightOp::Update(Highlight {
                    id: "hl_sync_1".to_string(),
                    note: "B 修改批注".to_string(),
                    ..highlight.clone()
                })],
                ..Default::default()
            },
        )
        .unwrap();
    pair.a.sync_push(&pair.remote).unwrap();
    let pulled_b = pair.b.sync_pull(&pair.remote).unwrap();
    assert!(pulled_b.conflicts >= 1, "并发笔记/批注应报告冲突");
    let item_b = pair.b.item(&id).unwrap();
    assert!(
        item_b.note.contains("离线 A 笔记") && item_b.note.contains("离线 B 笔记"),
        "双方笔记原稿都要保留：{}",
        item_b.note
    );
    assert_eq!(item_b.rating, 5);
    assert_eq!(item_b.highlights.len(), 2, "同 ID 不同批注应保留两条");
    let notes: Vec<&str> = item_b
        .highlights
        .iter()
        .map(|hl| hl.note.as_str())
        .collect();
    assert!(notes.contains(&"A 修改批注") && notes.contains(&"B 修改批注"));
    assert!(notes.contains(&"A 修改批注") && notes.contains(&"B 修改批注"));

    pair.b.sync_push(&pair.remote).unwrap();
    pair.a.sync_pull(&pair.remote).unwrap();
    for item in [pair.a.item(&id).unwrap(), pair.b.item(&id).unwrap()] {
        assert!(item.note.contains("离线 A 笔记") && item.note.contains("离线 B 笔记"));
        assert_eq!(item.rating, 5);
        assert_eq!(item.highlights.len(), 2);
    }
}

#[test]
fn folders_membership_roundtrip_and_local_cleanup_never_propagates_deletion() {
    let root = tempfile::tempdir().unwrap();
    let pair = open_pair(root.path());
    let id = import_png(&pair.a, "folder-item.png", png_bytes(50));
    let ephemeral = item_dir_of(&pair.a, &id)
        .join("files")
        .join("ephemeral.bin");
    fs::write(&ephemeral, b"local value to keep").unwrap();
    let local_video = item_dir_of(&pair.a, &id).join("files").join("clip.mp4");
    fs::write(&local_video, b"on-demand video original").unwrap();
    enable_pair(&pair);
    assert_eq!(pair.a.sync_push(&pair.remote).unwrap().changes, 1);
    assert_eq!(
        pair.remote.list("attachments/").unwrap().len(),
        2,
        "视频原件按需，不应随初始同步上传"
    );
    pair.b.sync_pull(&pair.remote).unwrap();
    let ephemeral_b = item_dir_of(&pair.b, &id)
        .join("files")
        .join("ephemeral.bin");
    assert_eq!(fs::read(&ephemeral_b).unwrap(), b"local value to keep");

    let parent = pair.a.create_folder("父文件夹", None).unwrap();
    let child = pair
        .a
        .create_folder_in("子文件夹", Some(&parent.id), ScopeFilter::Gallery)
        .unwrap();
    let renamed = pair.a.rename_folder(&parent.id, "改名父文件夹").unwrap();
    assert_eq!(renamed.name, "改名父文件夹");
    let styled = pair
        .a
        .set_folder_style(&child.id, None, Some("#123456"))
        .unwrap();
    assert_eq!(styled.color.as_deref(), Some("#123456"));
    pair.a
        .patch(
            &id,
            &Patch {
                folders: Some(vec![child.id.clone()]),
                ..Default::default()
            },
        )
        .unwrap();
    pair.a.sync_push(&pair.remote).unwrap();
    let pulled = pair.b.sync_pull(&pair.remote).unwrap();
    assert!(pulled.items_updated >= 1);
    let folders_b = pair.b.folders().unwrap();
    let parent_b = folders_b
        .iter()
        .find(|folder| folder.id == parent.id)
        .expect("父文件夹应同步");
    assert_eq!(parent_b.name, "改名父文件夹");
    let child_b = folders_b
        .iter()
        .find(|folder| folder.id == child.id)
        .expect("子文件夹应同步");
    assert_eq!(child_b.parent.as_deref(), Some(parent.id.as_str()));
    assert_eq!(child_b.color.as_deref(), Some("#123456"));
    assert_eq!(pair.b.item(&id).unwrap().folders, vec![child.id.clone()]);

    // 删除子文件夹：结构和条目归属一起往返。
    pair.a.delete_folder(&child.id).unwrap();
    pair.a.sync_push(&pair.remote).unwrap();
    pair.b.sync_pull(&pair.remote).unwrap();
    assert!(
        !pair
            .b
            .folders()
            .unwrap()
            .iter()
            .any(|folder| folder.id == child.id)
    );
    assert!(pair.b.item(&id).unwrap().folders.is_empty());

    // 本机清理删除已同步附件：不得传播删除，远端附件和另一台设备文件仍在。
    let remote_attachments_before = pair.remote.list("attachments/").unwrap();
    fs::remove_file(&ephemeral).unwrap();
    fs::remove_file(&local_video).unwrap();
    assert!(!ephemeral.exists());
    pair.a
        .patch(
            &id,
            &Patch {
                title: Some("清理后改名".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
    let pushed = pair.a.sync_push(&pair.remote).unwrap();
    assert_eq!(pushed.attachments_total, 0, "本机删除不得作为附件变更上传");
    pair.b.sync_pull(&pair.remote).unwrap();
    assert_eq!(
        pair.remote.list("attachments/").unwrap(),
        remote_attachments_before
    );
    assert_eq!(fs::read(&ephemeral_b).unwrap(), b"local value to keep");
    assert_eq!(pair.b.item(&id).unwrap().title, "清理后改名");
}

#[test]
fn article_body_and_image_changes_roundtrip_and_offline_concurrent_body_keeps_both_drafts() {
    let root = tempfile::tempdir().unwrap();
    let pair = open_pair(root.path());
    enable_pair(&pair);
    let payload = article_payload("# 初始文章\n\n初始正文独有内容。", 60, "同步文章");
    let report = pair.a.save_capture(&payload, &mut |_| {}).unwrap();
    let id = report.items[0].clone();
    pair.a.sync_push(&pair.remote).unwrap();
    pair.b.sync_pull(&pair.remote).unwrap();
    let doc_b = pair.b.article(&id).unwrap();
    assert!(
        fs::read_to_string(&doc_b.markdown_path)
            .unwrap()
            .contains("初始正文独有内容")
    );

    // A 通过真实重抓写入口更新正文与配图内容。
    let updated = article_payload("# 更新文章\n\n新版正文甲独有内容。", 61, "同步文章");
    pair.a
        .apply_article_recapture(&id, &updated, RecaptureChoice::Overwrite, &mut |_| {})
        .unwrap();
    let push_probe = ProbeStorage::new(&pair.remote);
    let pushed = pair.a.sync_push(&push_probe).unwrap();
    assert_eq!(pushed.changes, 1);
    assert!(
        pushed.attachments_total >= 2,
        "正文和配图变化应上传变更附件：{pushed:?}"
    );
    let pull_probe = ProbeStorage::new(&pair.remote);
    let pulled = pair.b.sync_pull(&pull_probe).unwrap();
    assert_eq!(pulled.items_updated, 1);
    assert!(pull_probe.attachment_ops() >= 2);
    let doc_b = pair.b.article(&id).unwrap();
    let body_b = fs::read_to_string(&doc_b.markdown_path).unwrap();
    assert!(body_b.contains("新版正文甲独有内容"), "{body_b}");
    let found = pair
        .b
        .query(
            &Filter {
                text: "新版正文甲独有内容".to_string(),
                ..Default::default()
            },
            Sort::AddedDesc,
            0,
            10,
        )
        .unwrap();
    assert_eq!(found.items.len(), 1, "新正文应刷新搜索索引");
    assert!(
        pair.a.item(&id).unwrap().inline_images.len()
            == pair.b.item(&id).unwrap().inline_images.len(),
        "正文配图清单应随正文同步"
    );
    let inline_path_a = pair.a.item(&id).unwrap().inline_images[0].path.clone();
    let inline_path_b = pair.b.item(&id).unwrap().inline_images[0].path.clone();
    let inline_a =
        fs::read(item_dir_of(&pair.a, &id).join(&inline_path_a)).unwrap_or_else(|error| {
            panic!(
                "A read {inline_path_a} failed: {error}; files={:?}",
                relative_files(&item_dir_of(&pair.a, &id))
            )
        });
    let inline_b =
        fs::read(item_dir_of(&pair.b, &id).join(&inline_path_b)).unwrap_or_else(|error| {
            panic!(
                "B read {inline_path_b} failed: {error}; files={:?}",
                relative_files(&item_dir_of(&pair.b, &id))
            )
        });
    assert_eq!(inline_a, inline_b, "同步后的配图字节应一致");

    // 离线并发改正文：A/B 各自通过重抓写入口改出不同正文，先后同步必须保全两份原稿。
    let draft_a = article_payload("# 并发\n\n离线正文甲稿。", 62, "同步文章");
    let draft_b = article_payload("# 并发\n\n离线正文乙稿。", 63, "同步文章");
    pair.a
        .apply_article_recapture(&id, &draft_a, RecaptureChoice::Overwrite, &mut |_| {})
        .unwrap();
    pair.b
        .apply_article_recapture(&id, &draft_b, RecaptureChoice::Overwrite, &mut |_| {})
        .unwrap();
    let dir_a = item_dir_of(&pair.a, &id);
    let dir_b = item_dir_of(&pair.b, &id);
    assert!(contains_text_in_dir(&dir_a, "离线正文甲稿"));
    assert!(contains_text_in_dir(&dir_b, "离线正文乙稿"));

    pair.a.sync_push(&pair.remote).unwrap();
    let pulled_b = pair.b.sync_pull(&pair.remote).unwrap();
    assert!(pulled_b.conflicts >= 1, "并发正文应报告冲突并保留双方原稿");
    assert!(
        contains_text_in_dir(&dir_b, "离线正文甲稿"),
        "B 应收到 A 的原稿（标准正文或冲突副本）"
    );
    assert!(
        contains_text_in_dir(&dir_b, "离线正文乙稿"),
        "B 自己的原稿必须保留"
    );

    pair.b.sync_push(&pair.remote).unwrap();
    pair.a.sync_pull(&pair.remote).unwrap();
    for dir in [&dir_a, &dir_b] {
        assert!(contains_text_in_dir(dir, "离线正文甲稿"), "缺甲稿：{dir:?}");
        assert!(contains_text_in_dir(dir, "离线正文乙稿"), "缺乙稿：{dir:?}");
    }
    // 两份原稿对应的附件对象都应在远端保留（本机清理/冲突不删对象）。
    let final_b = pair.b.item(&id).unwrap();
    assert!(final_b.inline_images.len() >= 1);
    let inline_a: Vec<String> = relative_files(&dir_a.join("files").join("inline"));
    let inline_b: Vec<String> = relative_files(&dir_b.join("files").join("inline"));
    assert_eq!(inline_a, inline_b, "并发正文引用的配图应双边保全");
    assert!(
        inline_a.len() >= 4,
        "初始/更新/双方离线稿的配图对象都应保留：{inline_a:?}"
    );
}

#[test]
fn offline_article_delete_and_body_edit_keeps_draft_and_images() {
    let root = tempfile::tempdir().unwrap();
    let pair = open_pair(root.path());
    enable_pair(&pair);
    let payload = article_payload(
        "# 文章

原始正文。",
        70,
        "删改文章",
    );
    let report = pair.a.save_capture(&payload, &mut |_| {}).unwrap();
    let id = report.items[0].clone();
    pair.a.sync_push(&pair.remote).unwrap();
    pair.b.sync_pull(&pair.remote).unwrap();

    pair.a.trash(std::slice::from_ref(&id)).unwrap();
    let draft = article_payload(
        "# 文章

删除与修改冲突保留稿。",
        71,
        "删改文章",
    );
    pair.b
        .apply_article_recapture(&id, &draft, RecaptureChoice::Overwrite, &mut |_| {})
        .unwrap();
    pair.a.sync_push(&pair.remote).unwrap();
    let pulled_b = pair.b.sync_pull(&pair.remote).unwrap();
    assert!(pulled_b.conflicts >= 1, "删改冲突应报告");
    assert_eq!(
        pair.b.item(&id).unwrap().deleted_at,
        None,
        "删改冲突保留稿件"
    );
    pair.b.sync_push(&pair.remote).unwrap();
    pair.a.sync_pull(&pair.remote).unwrap();
    for library in [&pair.a, &pair.b] {
        let item = library.item(&id).unwrap();
        assert_eq!(item.deleted_at, None);
        assert!(library.trash_snapshot().unwrap().is_empty());
        let doc = library.article(&id).unwrap();
        let body = fs::read_to_string(&doc.markdown_path).unwrap();
        assert!(body.contains("删除与修改冲突保留稿"), "{body}");
        let dir = item_dir_of(library, &id);
        assert!(contains_text_in_dir(&dir, "删除与修改冲突保留稿"));
        let inline_path = item.inline_images.first().expect("正文配图清单应保留");
        assert!(
            dir.join(&inline_path.path).is_file(),
            "配图文件应保留：{}",
            inline_path.path
        );
    }
    let inline_a: Vec<String> =
        relative_files(&item_dir_of(&pair.a, &id).join("files").join("inline"));
    let inline_b: Vec<String> =
        relative_files(&item_dir_of(&pair.b, &id).join("files").join("inline"));
    assert_eq!(inline_a, inline_b, "双方配图附件应一致保留");
}

#[test]
fn initial_library_config_and_tag_folder_mutations_sync() {
    let root = tempfile::tempdir().unwrap();
    let pair = open_pair(root.path());
    let id = import_png(&pair.a, "config-item.png", png_bytes(80));
    // 启用同步前已有的文件夹结构与标签定义也要纳入首次同步。
    let folder = pair.a.create_folder("初始文件夹", None).unwrap();
    let styled = pair
        .a
        .set_folder_style(&folder.id, None, Some("#223344"))
        .unwrap();
    assert_eq!(styled.color.as_deref(), Some("#223344"));
    let tag = pair.a.create_tag("电影", ScopeFilter::Gallery).unwrap();
    pair.a
        .set_tag_style(&tag, ScopeFilter::Gallery, None, Some("#DD3300"))
        .unwrap();
    pair.a
        .patch(
            &id,
            &Patch {
                folders: Some(vec![folder.id.clone()]),
                tags: Some(vec![tag.clone()]),
                ..Default::default()
            },
        )
        .unwrap();
    enable_pair(&pair);
    pair.a.sync_push(&pair.remote).unwrap();
    pair.b.sync_pull(&pair.remote).unwrap();

    let folders_b = pair.b.folders().unwrap();
    assert_eq!(
        folders_b
            .iter()
            .find(|entry| entry.id == folder.id)
            .and_then(|entry| entry.color.as_deref()),
        Some("#223344")
    );
    assert_eq!(pair.b.item(&id).unwrap().folders, vec![folder.id.clone()]);
    assert_eq!(pair.b.item(&id).unwrap().tags, vec![tag.clone()]);
    let tag_b = pair.b.tags().unwrap();
    let found = tag_b
        .iter()
        .find(|entry| entry.name == tag)
        .expect("标签定义应同步");
    assert!(found.color.is_some(), "标签样式颜色应同步");

    // 删除标签定义（同时清理条目标签）与文件夹（同时清理归属）。
    pair.a.delete_tag(&tag, ScopeFilter::Gallery).unwrap();
    pair.a.delete_folder(&folder.id).unwrap();
    pair.a.sync_push(&pair.remote).unwrap();
    pair.b.sync_pull(&pair.remote).unwrap();
    let item_b = pair.b.item(&id).unwrap();
    assert!(
        item_b.tags.is_empty(),
        "删除标签应同步到条目：{:?}",
        item_b.tags
    );
    assert!(item_b.folders.is_empty(), "删除文件夹应清理条目归属");
    assert!(
        !pair
            .b
            .folders()
            .unwrap()
            .iter()
            .any(|entry| entry.id == folder.id),
        "文件夹删除应同步"
    );
    assert!(
        !pair.b.tags().unwrap().iter().any(|entry| entry.name == tag),
        "标签定义删除应同步"
    );
}

#[test]
fn dirty_content_recovery_after_reopen_records_attachment_change() {
    let root = tempfile::tempdir().unwrap();
    let lib_a = root.path().join("lib_a");
    let lib_b = root.path().join("lib_b");
    let remote = LocalDirStorage::new(root.path().join("remote"));
    let a = Fullfold::open(&lib_a).unwrap();
    fs::create_dir_all(lib_b.join(".fullfold")).unwrap();
    fs::copy(
        lib_a.join(".fullfold").join("library.json"),
        lib_b.join(".fullfold").join("library.json"),
    )
    .unwrap();
    let b = Fullfold::open(&lib_b).unwrap();
    a.sync_enable().unwrap();
    b.sync_enable().unwrap();
    let payload = article_payload(
        "# 崩溃恢复

崩溃前正文。",
        88,
        "恢复文章",
    );
    let id = a.save_capture(&payload, &mut |_| {}).unwrap().items[0].clone();
    a.sync_push(&remote).unwrap();
    b.sync_pull(&remote).unwrap();
    let dir_a = item_dir_of(&a, &id);
    // 模拟正文已经落盘、待发变更尚未归档时崩溃：直接改正文并留下脏 ID。
    fs::write(
        dir_a.join("files").join("content.md"),
        "# 崩溃恢复\n\n崩溃后重开应补记的新正文。\n",
    )
    .unwrap();
    let db =
        rusqlite::Connection::open(lib_a.join(".fullfold").join("sync").join("state.db")).unwrap();
    db.execute("INSERT OR IGNORE INTO dirty(item_id) VALUES(?1)", [&id])
        .unwrap();
    drop(db);
    drop(a);
    drop(b);

    let a = Fullfold::open(&lib_a).unwrap();
    let b = Fullfold::open(&lib_b).unwrap();
    let probe = ProbeStorage::new(&remote);
    let pushed = a.sync_push(&probe).unwrap();
    assert_eq!(pushed.changes, 1);
    assert!(
        pushed.attachments_total >= 1,
        "重开恢复应识别新正文附件：{pushed:?}"
    );
    let pulled = b.sync_pull(&remote).unwrap();
    assert_eq!(pulled.items_updated, 1);
    let doc_b = b.article(&id).unwrap();
    let body = fs::read_to_string(&doc_b.markdown_path).unwrap();
    assert!(body.contains("崩溃后重开应补记的新正文"), "{body}");
}

#[test]
fn repair_library_config_keeps_pending_tag_changes_when_pulling_folder_rename() {
    let root = tempfile::tempdir().unwrap();
    let pair = open_pair(root.path());
    enable_pair(&pair);
    let folder = pair.a.create_folder("共同文件夹", None).unwrap();
    let removed = pair.a.create_tag("应删除", ScopeFilter::Gallery).unwrap();
    let kept_in_clips = pair.a.create_tag(&removed, ScopeFilter::Clips).unwrap();
    pair.a.sync_push(&pair.remote).unwrap();
    pair.b.sync_pull(&pair.remote).unwrap();

    let tag_a = pair.a.create_tag("新增未挂条目", ScopeFilter::Gallery).unwrap();
    pair.a.delete_tag(&removed, ScopeFilter::Gallery).unwrap();
    pair.b.rename_folder(&folder.id, "远端改名").unwrap();
    let pushed = pair.b.sync_push(&pair.remote).unwrap();
    let device = pair.b.sync_status().unwrap().device_id.unwrap();
    let batch_key = format!("batches/{device}/{}.json", pushed.seq.unwrap());
    let mut legacy: serde_json::Value = serde_json::from_slice(&pair.remote.get(&batch_key).unwrap().unwrap()).unwrap();
    legacy["changes"][0]["config"].as_object_mut().unwrap().remove("tag_base");
    pair.remote.put(&batch_key, &serde_json::to_vec(&legacy).unwrap()).unwrap();

    // 用户入口先拉后推；过期的远端列表不能吃掉本机待发标签。
    for _ in 0..2 {
        pair.a.sync_pull(&pair.remote).unwrap();
        let tags = pair.a.tags_for(Some(ScopeFilter::Gallery)).unwrap();
        assert!(tags.iter().any(|tag| tag.name == tag_a && tag.count == 0));
        assert!(!tags.iter().any(|tag| tag.name == removed));
        assert_eq!(pair.a.sync_status().unwrap().pending_changes, 1);
    }
    pair.a.sync_push(&pair.remote).unwrap();
    pair.b.sync_pull(&pair.remote).unwrap();
    for device in [&pair.a, &pair.b] {
        assert_eq!(device.folders().unwrap()[0].name, "远端改名");
        let names = |scope| device.tags_for(Some(scope)).unwrap().into_iter()
            .map(|tag| tag.name).collect::<Vec<_>>();
        assert_eq!(names(ScopeFilter::Gallery), vec![tag_a.clone()]);
        assert_eq!(names(ScopeFilter::Clips), vec![kept_in_clips.clone()]);
        assert_eq!(device.sync_push(&pair.remote).unwrap().changes, 0);
    }
}

#[test]
fn repair_library_config_merges_independent_published_tags_without_echo() {
    let root = tempfile::tempdir().unwrap();
    let pair = open_pair(root.path());
    enable_pair(&pair);
    let old = pair.a.create_tag("旧标签", ScopeFilter::Gallery).unwrap();
    pair.a.sync_push(&pair.remote).unwrap();
    pair.b.sync_pull(&pair.remote).unwrap();

    let tag_a = pair.a.create_tag("甲新增", ScopeFilter::Gallery).unwrap();
    pair.a.delete_tag(&old, ScopeFilter::Gallery).unwrap();
    let tag_b = pair.b.create_tag("乙新增", ScopeFilter::Gallery).unwrap();
    pair.a.sync_push(&pair.remote).unwrap();
    pair.b.sync_push(&pair.remote).unwrap();

    let mut expected = vec![tag_a, tag_b];
    expected.sort();
    for device in [&pair.a, &pair.b] {
        device.sync_pull(&pair.remote).unwrap();
        let actual: Vec<_> = device.tags_for(Some(ScopeFilter::Gallery)).unwrap()
            .into_iter().map(|tag| tag.name).collect();
        assert_eq!(actual, expected);
        assert_eq!(device.sync_push(&pair.remote).unwrap().changes, 0);
    }
}
