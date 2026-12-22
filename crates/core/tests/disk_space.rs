//! 设置「磁盘空间」方案 A 的核心回归：扫描分类、安全清理白名单/活跃租约保护、
//! 离线视频释放排除矩阵（本地原片 / 实况伴生 / 共享引用 / 来源不明）。

use std::fs;
use std::path::{Path, PathBuf};

use fullfold_core::{
    Backend, DiskSpaceReport, Fullfold, VideoProtection, VideoReleaseTarget,
};
use serde_json::json;

fn item_id(n: u32) -> String {
    format!("cap_01JTEST{n:018}")
}

fn item_dir(root: &Path, id: &str) -> PathBuf {
    root.join("2026").join("2026-12").join(id)
}

fn write_item(root: &Path, id: &str, mut item: serde_json::Value) -> PathBuf {
    let dir = item_dir(root, id);
    fs::create_dir_all(dir.join("files")).unwrap();
    item["schema_version"] = json!(2);
    item["id"] = json!(id);
    item["added_at"] = json!("2026-12-01T00:00:00Z");
    item["original_filename"] = item
        .get("original_filename")
        .cloned()
        .unwrap_or_else(|| json!("sample.bin"));
    item["ext"] = item.get("ext").cloned().unwrap_or_else(|| json!("bin"));
    item["bytes"] = item.get("bytes").cloned().unwrap_or_else(|| json!(0));
    item["width"] = item.get("width").cloned().unwrap_or_else(|| json!(0));
    item["height"] = item.get("height").cloned().unwrap_or_else(|| json!(0));
    item["sha256"] = json!("a".repeat(64));
    item["title"] = item
        .get("title")
        .cloned()
        .unwrap_or_else(|| json!("测试条目"));
    item["kind"] = item.get("kind").cloned().unwrap_or_else(|| json!("image"));
    fs::write(
        dir.join("item.json"),
        serde_json::to_vec_pretty(&item).unwrap(),
    )
    .unwrap();
    dir
}

fn write_bytes(dir: &Path, rel: &str, bytes: usize) -> PathBuf {
    let path = dir.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(&path, vec![b'x'; bytes]).unwrap();
    path
}

fn video_slot(id: &str, file: &str, bytes: usize) -> serde_json::Value {
    json!({
        "id": id,
        "page_url": "https://example.com/page/1",
        "platform": "x",
        "file": file,
        "bytes": bytes
    })
}

struct Fixture {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    meta: PathBuf,
    article_id: String,
    clip_id: String,
    local_video_id: String,
    live_id: String,
    shared_id: String,
    unknown_id: String,
    hardlink_id: String,
    trash_id: String,
    active_owner: PathBuf,
    lease: fs::File,
}

fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let meta = root.join(".fullfold");
    fs::create_dir_all(&meta).unwrap();

    // 1. 网页剪藏文章：正文/快照/配图 + 非活动残片与旧工作目录。
    let article_id = item_id(1);
    let article = write_item(
        &root,
        &article_id,
        json!({
            "kind": "article",
            "source_url": "https://example.com/article/1",
            "title": "剪藏文章",
            "note": "保留的笔记",
            "cover": "files/cover.jpg"
        }),
    );
    write_bytes(&article, "files/content.md", 20);
    write_bytes(&article, "files/snapshot.html", 30);
    write_bytes(&article, "files/inline/pic.png", 40);
    write_bytes(&article, "files/cover.jpg", 12);
    write_bytes(&article, "files/videos/tmp.mp4.part", 9);
    write_bytes(&article, "files/.download.lock", 5);
    write_bytes(&article, "files/.video-dl/old.bin", 11);

    // 2. 网页剪藏离线视频（唯一可释放目标）。
    let clip_id = item_id(2);
    let clip_bytes = 100usize;
    let clip = write_item(
        &root,
        &clip_id,
        json!({
            "kind": "video",
            "source_url": "https://x.com/alice/status/1",
            "platform": "x",
            "title": "离线视频",
            "duration_ms": 12_500,
            "note": "视频笔记",
            "cover": "files/cover.jpg",
            "highlights": [{ "id": "hl_1", "start": 0, "end": 2, "quote": "重点", "note": "保留", "color": "yellow", "created_at": 1 }],
            "videos": [video_slot("v1", "files/videos/v1.mp4", clip_bytes)]
        }),
    );
    write_bytes(&clip, "files/videos/v1.mp4", clip_bytes);
    write_bytes(&clip, "files/cover.jpg", 12);

    // 3. 本地导入图片。
    let local_image_id = item_id(3);
    let local_image = write_item(
        &root,
        &local_image_id,
        json!({
            "kind": "image",
            "source_path": "/example/alice/photo.png",
            "title": "本地图片"
        }),
    );
    write_bytes(&local_image, "files/original.png", 200);

    // 4. 本地导入视频（source_path 原片）。
    let local_video_id = item_id(4);
    let local_video = write_item(
        &root,
        &local_video_id,
        json!({
            "kind": "video",
            "source_path": "/example/alice/movie.mp4",
            "videos": [video_slot("v1", "files/videos/v1.mp4", 150)]
        }),
    );
    write_bytes(&local_video, "files/videos/v1.mp4", 150);

    // 5. 实况照片伴生视频（生产形状：kind=image、无 videos[]，仅 live_photo_video）。
    let live_id = item_id(5);
    let live = write_item(
        &root,
        &live_id,
        json!({
            "kind": "image",
            "source_url": "https://example.com/live/1",
            "is_live_photo": true,
            "live_photo_video": "files/live.mov"
        }),
    );
    write_bytes(&live, "files/live.mov", 80);

    // 6. 共享引用（sources 非空）。
    let shared_id = item_id(6);
    let shared = write_item(
        &root,
        &shared_id,
        json!({
            "kind": "video",
            "source_url": "https://example.com/shared/1",
            "sources": [{
                "library_id": "lib_example",
                "article_id": article_id,
                "dest": "files/inline/pic.png"
            }],
            "videos": [video_slot("v1", "files/videos/v1.mp4", 70)]
        }),
    );
    write_bytes(&shared, "files/videos/v1.mp4", 70);

    // 7. 来源不明（无任何网页来源字段）。
    let unknown_id = item_id(7);
    let unknown = write_item(
        &root,
        &unknown_id,
        json!({
            "kind": "video",
            "videos": [{
                "id": "v1",
                "page_url": "",
                "media_url": null,
                "platform": "",
                "file": "files/videos/v1.mp4",
                "bytes": 60
            }]
        }),
    );
    write_bytes(&unknown, "files/videos/v1.mp4", 60);

    // 8. 硬链接共享引用（网页来源也不可释放）。
    let hardlink_id = item_id(8);
    let hardlink = write_item(
        &root,
        &hardlink_id,
        json!({
            "kind": "video",
            "source_url": "https://example.com/hardlink/1",
            "videos": [video_slot("v1", "files/videos/v1.mp4", 45)]
        }),
    );
    let hardlink_file = write_bytes(&hardlink, "files/videos/v1.mp4", 45);
    fs::hard_link(&hardlink_file, hardlink.join("files/videos/v1-copy.mp4")).unwrap();

    // 9. 回收站条目（独立统计，不计入顶部总量，也不参与主图库安全清理）。
    let trash_id = item_id(9);
    let trash_dir = meta.join("trash").join(&trash_id);
    fs::create_dir_all(trash_dir.join("files")).unwrap();
    fs::write(trash_dir.join("item.json"), vec![b't'; 50]).unwrap();
    write_bytes(&trash_dir, "files/photo.jpg", 250);

    // 主图库缩略图（只读，不可清理）。
    write_bytes(&meta, "cache/thumbs/t.jpg", 90);
    // 外部图库 / iCloud 可重建临时缓存。
    write_bytes(&meta, "cache/apple-photos/thumbs/a.jpg", 10);
    write_bytes(&meta, "cache/apple-photos/previews/b.jpg", 20);
    write_bytes(&meta, "cache/apple-photos/videos/c.mov", 30);
    write_bytes(&meta, "cache/video-thumbs/e.jpg", 50);
    // 废弃旧实况缓存。
    write_bytes(&meta, "cache/apple-photos/live/d.heic", 40);
    // 非活动下载工作区（冗余，可清）。
    write_bytes(
        &meta,
        &format!(
            "cache/video-downloads/{clip_id}/download_{}/data.bin",
            "B".repeat(26)
        ),
        25,
    );
    // 活跃下载工作区（持锁，不可清）。
    let active_owner = meta.join(format!(
        "cache/video-downloads/{clip_id}/download_{}/owner.lock",
        "A".repeat(26)
    ));
    fs::create_dir_all(active_owner.parent().unwrap()).unwrap();
    fs::write(&active_owner, vec![b'l'; 10]).unwrap();
    let lease = fs::File::options()
        .write(true)
        .open(&active_owner)
        .unwrap();
    lease.try_lock().unwrap();

    Fixture {
        _tmp: tmp,
        root,
        meta,
        article_id,
        clip_id,
        local_video_id,
        live_id,
        shared_id,
        unknown_id,
        hardlink_id,
        trash_id,
        active_owner,
        lease,
    }
}

#[test]
fn scan_breaks_down_categories_and_excludes_trash_from_total() {
    let f = fixture();
    let backend = Fullfold::open(&f.root).unwrap();
    let report: DiskSpaceReport = backend.disk_space_report().unwrap();

    // 网页剪藏文章：content.md 20 + snapshot 30 + inline 40 + cover 12 = 102；
    // 离线视频条目的封面 12；硬链接条目里非槽位视频副本 45。
    assert_eq!(report.web_clip_bytes, 102 + 12 + 45);
    // 网页离线视频 100 + 实况槽位 80 + 共享槽位 70 + 硬链接槽位 45。
    assert_eq!(report.clipped_video_bytes, 100 + 80 + 70 + 45);
    // 本地图片 200 + 本地导入视频 150 + 来源不明视频 60。
    assert_eq!(report.local_images_bytes, 200 + 150 + 60);
    // 外部临时缓存：thumbs 10 + previews 20 + videos 30 + video-thumbs 50。
    assert_eq!(report.external_cache_bytes, 110);
    // 冗余：废弃 live 40 + 非活动下载工作区 25 + 文章残片 9+5+11 = 90。
    assert_eq!(report.redundant_cache_bytes, 40 + 25 + 9 + 5 + 11);
    // 主图库缩略图只读统计。
    assert_eq!(report.library_thumbs_bytes, 90);
    // 回收站独立统计。
    assert_eq!(report.trash_count, 1);
    assert_eq!(report.trash_bytes, 300);
    // 顶部总量 = 七类之和，不含回收站。
    assert_eq!(
        report.total_bytes,
        report.clipped_video_bytes
            + report.web_clip_bytes
            + report.local_images_bytes
            + report.external_cache_bytes
            + report.redundant_cache_bytes
            + report.library_thumbs_bytes
            + report.library_records_bytes
    );
    assert!(report.total_bytes > 0);
    assert!(report.library_records_bytes > 0, "item.json/活跃下载租约不丢");
    assert_eq!(report.safe_cleanable_bytes, 110 + 90);
    assert!(!report.truncated);

    // 可释放列表只包含网页剪藏离线视频。
    let releasable: Vec<_> = report
        .releasable_videos
        .iter()
        .map(|v| (v.item_id.as_str(), v.video_id.as_str(), v.bytes))
        .collect();
    assert_eq!(releasable, vec![(f.clip_id.as_str(), "v1", 100)]);
    assert_eq!(report.releasable_video_bytes(), 100);
    assert!(report.releasable_videos.iter().all(|v| {
        v.item_id != f.local_video_id
            && v.item_id != f.live_id
            && v.item_id != f.shared_id
            && v.item_id != f.unknown_id
            && v.item_id != f.hardlink_id
    }));

    // 管理弹窗数据：本机视频全部列出，并给出保护分类（可释放为 None）。
    let protection_of = |id: &str| {
        report
            .offline_videos
            .iter()
            .find(|entry| entry.item_id == id)
            .and_then(|entry| entry.protection)
    };
    assert_eq!(report.offline_videos.len(), 6);
    assert_eq!(protection_of(&f.clip_id), None);
    assert_eq!(
        protection_of(&f.local_video_id),
        Some(VideoProtection::LocalOriginal)
    );
    assert_eq!(
        protection_of(&f.live_id),
        Some(VideoProtection::LiveCompanion)
    );
    assert_eq!(
        protection_of(&f.shared_id),
        Some(VideoProtection::SharedReference)
    );
    assert_eq!(
        protection_of(&f.unknown_id),
        Some(VideoProtection::UnknownOrigin)
    );
    assert_eq!(
        protection_of(&f.hardlink_id),
        Some(VideoProtection::SharedReference)
    );
    assert_eq!(report.offline_video_bytes(), 100 + 150 + 80 + 70 + 60 + 45);
    let live_entry = report
        .offline_videos
        .iter()
        .find(|entry| entry.item_id == f.live_id)
        .expect("真实形态实况伴生视频必须进入离线视频管理列表");
    assert_eq!(live_entry.video_id, "live");
    assert_eq!(live_entry.protection, Some(VideoProtection::LiveCompanion));
    assert_eq!(live_entry.bytes, 80);
    let clip_entry = report
        .offline_videos
        .iter()
        .find(|entry| entry.item_id == f.clip_id)
        .unwrap();
    assert_eq!(clip_entry.title, "离线视频");
    assert_eq!(clip_entry.platform, "x");
    assert_eq!(clip_entry.bytes, 100);
    assert_eq!(clip_entry.duration_ms, 12_500);
    assert_eq!(clip_entry.added_at_ms, 1_796_083_200_000);
}

#[test]
fn safe_clean_only_touches_whitelisted_caches_and_skips_active_leases() {
    let f = fixture();
    let backend = Fullfold::open(&f.root).unwrap();
    let outcome = backend.safe_clean().unwrap();

    // 外部缓存 110 + live 40 + 非活动下载工作区 25 + 文章残片 9+5+11 = 200。
    assert_eq!(outcome.freed_bytes, 200);
    assert_eq!(outcome.failed, 0, "err={:?}", outcome.error);
    assert!(outcome.skipped_active >= 1, "活跃下载租约必须跳过");

    // 可清理缓存已清空。
    assert!(!f.meta.join("cache/apple-photos/thumbs/a.jpg").exists());
    assert!(!f.meta.join("cache/apple-photos/previews/b.jpg").exists());
    assert!(!f.meta.join("cache/apple-photos/videos/c.mov").exists());
    assert!(!f.meta.join("cache/video-thumbs/e.jpg").exists());
    assert!(!f.meta.join("cache/apple-photos/live/d.heic").exists());
    assert!(!f
        .meta
        .join(format!(
            "cache/video-downloads/{}/download_{}/data.bin",
            f.clip_id,
            "B".repeat(26)
        ))
        .exists());
    assert!(!f.root.join("2026/2026-12").join(&f.article_id).join("files/videos/tmp.mp4.part").exists());
    assert!(!f.root.join("2026/2026-12").join(&f.article_id).join("files/.download.lock").exists());
    assert!(!f.root.join("2026/2026-12").join(&f.article_id).join("files/.video-dl").exists());

    // 主图库缩略图、活跃租约、源文件与回收站绝不被清理入口删除。
    assert!(f.meta.join("cache/thumbs/t.jpg").is_file());
    assert!(f.active_owner.is_file());
    assert_eq!(fs::metadata(&f.active_owner).unwrap().len(), 10);
    assert!(item_dir(&f.root, &f.clip_id).join("files/videos/v1.mp4").is_file());
    assert!(item_dir(&f.root, &f.local_video_id).join("files/videos/v1.mp4").is_file());
    assert!(item_dir(&f.root, &f.live_id).join("files/live.mov").is_file());
    assert!(item_dir(&f.root, &f.shared_id).join("files/videos/v1.mp4").is_file());
    assert!(item_dir(&f.root, &f.unknown_id).join("files/videos/v1.mp4").is_file());
    assert!(f.meta.join("trash").join(&f.trash_id).join("item.json").is_file());
    assert!(f.meta.join("trash").join(&f.trash_id).join("files/photo.jpg").is_file());

    // 清理后重新扫描：可清理两类归零，主缩略图与回收站保持不变。
    let after = backend.disk_space_report().unwrap();
    assert_eq!(after.external_cache_bytes, 0);
    assert_eq!(after.redundant_cache_bytes, 0);
    assert_eq!(after.library_thumbs_bytes, 90);
    assert_eq!(after.trash_count, 1);
    assert_eq!(after.trash_bytes, 300);
    assert_eq!(after.clipped_video_bytes, 100 + 80 + 70 + 45);
    drop(f.lease);
}

#[test]
fn release_offline_videos_skips_excluded_and_preserves_item_metadata() {
    let f = fixture();
    let clip_dir = item_dir(&f.root, &f.clip_id);
    let mut clip_json: serde_json::Value =
        serde_json::from_slice(&fs::read(clip_dir.join("item.json")).unwrap()).unwrap();
    clip_json["videos"][0]["content_sha256"] = json!("c".repeat(64));
    clip_json["videos"][0]["content_bytes"] = json!(100);
    fs::write(
        clip_dir.join("item.json"),
        serde_json::to_vec_pretty(&clip_json).unwrap(),
    )
    .unwrap();
    let backend = Fullfold::open(&f.root).unwrap();
    let mut targets: Vec<VideoReleaseTarget> = [
        &f.clip_id,
        &f.local_video_id,
        &f.shared_id,
        &f.unknown_id,
        &f.hardlink_id,
    ]
    .into_iter()
    .map(|id| VideoReleaseTarget {
        item_id: id.clone(),
        video_id: "v1".to_string(),
    })
    .collect();
    // 实况伴生视频用专属不可释放的 video_id 尝试释放，必须被跳过且文件保留。
    targets.push(VideoReleaseTarget {
        item_id: f.live_id.clone(),
        video_id: "live".to_string(),
    });
    let outcome = backend.release_offline_videos(&targets).unwrap();
    assert_eq!(outcome.released_count, 1);
    assert_eq!(outcome.released_bytes, 100);
    assert_eq!(outcome.skipped_ineligible, 5);
    assert_eq!(outcome.failed, 0, "err={:?}", outcome.error);
    assert_eq!(
        outcome.released_targets,
        vec![VideoReleaseTarget {
            item_id: f.clip_id.clone(),
            video_id: "v1".to_string(),
        }]
    );

    // 合格网页剪藏视频文件已删除，但条目、封面、正文、高亮、笔记、原链接全部保留。
    let clip_dir = item_dir(&f.root, &f.clip_id);
    assert!(!clip_dir.join("files/videos/v1.mp4").exists());
    assert!(clip_dir.join("files/cover.jpg").is_file());
    let item = backend.item(&f.clip_id).unwrap();
    assert_eq!(item.title, "离线视频");
    assert_eq!(item.note, "视频笔记");
    assert_eq!(item.cover.as_deref(), Some("files/cover.jpg"));
    assert_eq!(item.source_url.as_deref(), Some("https://x.com/alice/status/1"));
    assert_eq!(item.highlights.len(), 1);
    assert_eq!(item.videos[0].file, None);
    assert_eq!(item.videos[0].bytes, 0);
    // 存储预留：释放只清本地文件与本地字节，内容身份（完整 SHA-256 / 字节数）永不清空。
    assert_eq!(item.videos[0].content_sha256, Some("c".repeat(64)));
    assert_eq!(item.videos[0].content_bytes, Some(100));
    assert_eq!(item.sha256, "a".repeat(64), "条目级内容摘要同样保留");

    // 所有被排除的本地原片/实况/共享/来源不明文件必须原样保留。
    assert!(item_dir(&f.root, &f.local_video_id).join("files/videos/v1.mp4").is_file());
    assert!(item_dir(&f.root, &f.live_id).join("files/live.mov").is_file());
    assert!(item_dir(&f.root, &f.shared_id).join("files/videos/v1.mp4").is_file());
    assert!(item_dir(&f.root, &f.unknown_id).join("files/videos/v1.mp4").is_file());
    assert!(item_dir(&f.root, &f.hardlink_id).join("files/videos/v1.mp4").is_file());
    assert!(item_dir(&f.root, &f.hardlink_id).join("files/videos/v1-copy.mp4").is_file());

    // 释放后扫描不再列出该视频。
    let report = backend.disk_space_report().unwrap();
    assert!(report.releasable_videos.is_empty());
    assert_eq!(report.clipped_video_bytes, 80 + 70 + 45);
}

#[test]
fn release_legacy_single_slot_video_works_and_rejects_duplicate_targets() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let id = item_id(42);
    let dir = write_item(
        &root,
        &id,
        json!({
            "kind": "video",
            "source_url": "https://example.com/legacy-video",
            "platform": "generic",
            "title": "旧单槽",
            "bytes": 55,
            "cover": "files/poster.jpg",
            "note": "保留笔记"
        }),
    );
    write_bytes(&dir, "files/original.mp4", 55);
    write_bytes(&dir, "files/poster.jpg", 8);
    let backend = Fullfold::open(&root).unwrap();

    let report = backend.disk_space_report().unwrap();
    assert_eq!(report.releasable_videos.len(), 1);
    assert_eq!(report.releasable_videos[0].video_id, "v0");
    assert_eq!(report.releasable_videos[0].bytes, 55);
    let before = backend.item(&id).unwrap();
    let synthesized = before.effective_videos();
    assert_eq!(synthesized[0].id, "v0");
    assert_eq!(synthesized[0].content_sha256, Some("a".repeat(64)));
    assert_eq!(synthesized[0].content_bytes, Some(55));

    let target = VideoReleaseTarget {
        item_id: id.clone(),
        video_id: "v0".to_string(),
    };
    let outcome = backend
        .release_offline_videos(&[target.clone(), target])
        .unwrap();
    assert_eq!(outcome.released_count, 1);
    assert_eq!(outcome.released_bytes, 55);
    assert_eq!(outcome.skipped_ineligible, 1, "重复目标跳过");
    assert!(!dir.join("files/original.mp4").exists());
    assert!(dir.join("files/poster.jpg").is_file());
    let item = backend.item(&id).unwrap();
    assert_eq!(item.note, "保留笔记");
    assert_eq!(item.cover.as_deref(), Some("files/poster.jpg"));
    let released = item.effective_videos();
    assert_eq!(released[0].id, "v0");
    assert_eq!(released[0].file, None);
    assert_eq!(released[0].bytes, 0);
    assert_eq!(released[0].content_sha256, Some("a".repeat(64)));
    assert_eq!(released[0].content_bytes, Some(55), "旧单槽释放后内容字节数保留");
}

#[test]
fn safe_clean_skips_item_partials_while_download_lease_is_active() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let meta = root.join(".fullfold");
    let id = item_id(77);
    let dir = write_item(
        &root,
        &id,
        json!({
            "kind": "video",
            "source_url": "https://example.com/video/77",
            "videos": [video_slot("v1", "files/videos/v1.mp4.part", 12)]
        }),
    );
    let partial = write_bytes(&dir, "files/videos/v1.mp4.part", 12);
    let owner = meta.join(format!(
        "cache/video-downloads/{id}/download_{}/owner.lock",
        "C".repeat(26)
    ));
    fs::create_dir_all(owner.parent().unwrap()).unwrap();
    fs::write(&owner, b"lock").unwrap();
    let lease = fs::File::options().write(true).open(&owner).unwrap();
    lease.try_lock().unwrap();

    let backend = Fullfold::open(&root).unwrap();
    let report = backend.disk_space_report().unwrap();
    // 活跃租约下残片计入资料库记录而非冗余缓存。
    assert_eq!(report.redundant_cache_bytes, 0);

    let outcome = backend.safe_clean().unwrap();
    assert!(outcome.skipped_active >= 1);
    assert!(partial.is_file(), "活跃下载的 .part 残片不得删除");
    assert!(owner.is_file());
    drop(lease);
}

#[test]
fn legacy_item_without_content_identity_fields_reads_as_none() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let id = item_id(77);
    let dir = write_item(
        &root,
        &id,
        json!({
            "kind": "video",
            "source_url": "https://example.com/legacy/77",
            "platform": "generic",
            "title": "旧库视频",
            "videos": [video_slot("v1", "files/videos/v1.mp4", 42)]
        }),
    );
    write_bytes(&dir, "files/videos/v1.mp4", 42);
    let backend = Fullfold::open(&root).unwrap();
    let item = backend.item(&id).unwrap();
    assert_eq!(item.videos.len(), 1);
    assert_eq!(item.videos[0].content_sha256, None);
    assert_eq!(item.videos[0].content_bytes, None);
    // 旧条目仍可正常扫描并释放（按可释放缓存归类）。
    let report = backend.disk_space_report().unwrap();
    assert_eq!(report.offline_videos.len(), 1);
    assert_eq!(report.offline_videos[0].protection, None);
    let outcome = backend
        .release_offline_videos(&[VideoReleaseTarget {
            item_id: id.clone(),
            video_id: "v1".to_string(),
        }])
        .unwrap();
    assert_eq!(outcome.released_count, 1);
    assert_eq!(outcome.released_bytes, 42);
    assert!(!dir.join("files/videos/v1.mp4").exists());
}


#[test]
fn single_delete_reuses_protection_for_original_shared_and_live_videos() {
    let f = fixture();
    let backend = Fullfold::open(&f.root).unwrap();
    for id in [&f.local_video_id, &f.shared_id, &f.hardlink_id, &f.live_id] {
        let error = backend
            .delete_video_file(id, None)
            .expect_err("受保护视频不得经旧单条删除路径清理");
        assert!(error.to_string().contains("拒绝"), "{id}: {error}");
    }
    assert!(item_dir(&f.root, &f.local_video_id).join("files/videos/v1.mp4").is_file());
    assert!(item_dir(&f.root, &f.shared_id).join("files/videos/v1.mp4").is_file());
    assert!(item_dir(&f.root, &f.hardlink_id).join("files/videos/v1.mp4").is_file());
    assert!(item_dir(&f.root, &f.live_id).join("files/live.mov").is_file());
    // 网页剪藏离线视频仍可按旧单条路径释放。
    let deleted = backend.delete_video_file(&f.clip_id, None).unwrap();
    assert_eq!(deleted.video_id, "v1");
    assert!(!item_dir(&f.root, &f.clip_id).join("files/videos/v1.mp4").exists());
}

#[test]
fn scan_rejects_malicious_video_paths_before_statting_outside_files() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("library");
    let outside = root.join("2026/2026-12/outside.mp4");
    std::fs::create_dir_all(outside.parent().unwrap()).unwrap();
    std::fs::write(&outside, vec![b'x'; 48]).unwrap();
    let id = item_id(88);
    let dir = write_item(
        &root,
        &id,
        json!({
            "kind": "video",
            "source_url": "https://example.com/traversal",
            "platform": "generic",
            "videos": [video_slot("v1", "../outside.mp4", 48)]
        }),
    );
    let backend = Fullfold::open(&root).unwrap();
    let report = backend.disk_space_report().unwrap();
    assert!(
        report.offline_videos.is_empty(),
        "越界视频路径不得进入离线视频列表：{:?}",
        report.offline_videos
    );
    assert!(outside.is_file(), "库外文件绝不能被扫描删除或改写");
    assert_eq!(std::fs::metadata(&outside).unwrap().len(), 48);
    // 目录内不存在的伪装路径也不应被误认为槽位。
    let _ = dir;
}
