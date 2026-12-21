//! v0.1.8 老图库升级防炸库基线：永久脱敏历史夹具 → 独立临时库 → 真实打开 / 重建 / 查询 / 幂等。
//!
//! 夹具位于 `tests/fixtures/legacy_libraries/`，`meta/` 在测试复制时映射为 `.fullfold/`。
//! 每次测试只操作临时目录，绝不修改夹具本体，也不会触碰任何真实图库或用户目录。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use fullfold_core::{
    Backend, CoreError, Filter, Fullfold, ItemKind, ItemStatus, ScopeFilter, Sort,
};
use rusqlite::{Connection, OptionalExtension};
use tempfile::TempDir;

/// 与 `crates/core/src/index.rs` 的 `SCHEMA_VERSION` 对齐；升版时只改这一处测试常量并追加新代际夹具。
const CURRENT_SCHEMA_VERSION: &str = "14";
const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/legacy_libraries");

/// 把夹具复制到独立临时目录：`meta/` → `.fullfold/`，其余目录保持库根结构。
fn materialize(fixture: &str) -> (TempDir, PathBuf) {
    fn copy_tree(src: &Path, dst: &Path) {
        fs::create_dir_all(dst).unwrap();
        for entry in fs::read_dir(src).unwrap().flatten() {
            let path = entry.path();
            let target = dst.join(entry.file_name());
            if path.is_dir() {
                copy_tree(&path, &target);
            } else {
                fs::copy(&path, &target).unwrap();
            }
        }
    }

    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let source = Path::new(FIXTURES).join(fixture);
    assert!(source.is_dir(), "缺少夹具目录：{}", source.display());
    for entry in fs::read_dir(&source).unwrap().flatten() {
        let target = if entry.file_name() == "meta" {
            library.join(".fullfold")
        } else {
            library.join(entry.file_name())
        };
        if entry.path().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::create_dir_all(&library).unwrap();
            fs::copy(entry.path(), &target).unwrap();
        }
    }
    (tmp, library)
}

/// 磁盘真相源快照：库根下的条目文件、`.fullfold/library.json` 与 `.fullfold/trash/`；
/// 可删重建的 `index.db`、`cache/`、`staging/` 不计入。
fn truth_snapshot(library: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            let rel = path
                .strip_prefix(base)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if path.is_dir() {
                walk(base, &path, out);
            } else if rel != ".fullfold/index.db"
                && !rel.starts_with(".fullfold/index.db-")
                && !rel.starts_with(".fullfold/cache/")
                && !rel.starts_with(".fullfold/staging/")
            {
                out.insert(rel, fs::read(&path).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(library, library, &mut out);
    out
}

fn meta_value(library: &Path, key: &str) -> Option<String> {
    Connection::open(library.join(".fullfold/index.db"))
        .unwrap()
        .query_row(
            "SELECT value FROM meta WHERE key=?1",
            [key],
            |row| row.get(0),
        )
        .optional()
        .unwrap()
}

fn pragma_columns(conn: &Connection, table: &str) -> Vec<String> {
    conn.prepare(&format!("PRAGMA table_info({table})"))
        .unwrap()
        .query_map([], |row| row.get::<_, String>(1))
        .unwrap()
        .map(|name| name.unwrap())
        .collect()
}

fn assert_schema_current(library: &Path) {
    let version = meta_value(library, "schema_version");
    assert_eq!(
        version.as_deref(),
        Some(CURRENT_SCHEMA_VERSION),
        "打开旧库后索引必须升到当前 SCHEMA_VERSION"
    );
    let conn = Connection::open(library.join(".fullfold/index.db")).unwrap();
    let item_columns = pragma_columns(&conn, "items");
    for required in [
        "status",
        "kind",
        "palette_version",
        "is_live_photo",
        "live_photo_video",
        "article_text",
        "source_url_norm",
    ] {
        assert!(
            item_columns.iter().any(|name| name == required),
            "items 表缺少 {required}: {item_columns:?}"
        );
    }
    let color_columns = pragma_columns(&conn, "item_colors");
    for required in ["item_id", "r", "g", "b", "kind", "family", "l"] {
        assert!(
            color_columns.iter().any(|name| name == required),
            "item_colors 表缺少 {required}: {color_columns:?}"
        );
    }
    let index_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name='idx_colors_match'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(index_count, 1, "重建后必须补齐 idx_colors_match");
}

/// 热启动幂等：正文回填标记保持完成且索引不脏，说明第二次打开没有再次全量重建。
fn assert_clean_hot_start(library: &Path) {
    assert_eq!(
        meta_value(library, "dirty").as_deref(),
        Some("0"),
        "索引应为干净状态"
    );
    assert_eq!(
        meta_value(library, "body_backfill_done").as_deref(),
        Some("1"),
        "热启动不得重置正文回填标记（否则发生了重复全量重建）"
    );
}

fn ids_with_filter(backend: &Fullfold, filter: Filter) -> Vec<String> {
    backend
        .query(&filter, Sort::AddedDesc, 0, 100)
        .unwrap()
        .items
        .into_iter()
        .map(|item| item.id)
        .collect()
}

fn color_ids(backend: &Fullfold, hex: &str) -> Vec<String> {
    ids_with_filter(
        backend,
        Filter {
            colors: vec![hex.to_string()],
            ..Default::default()
        },
    )
}

fn text_ids(backend: &Fullfold, text: &str) -> Vec<String> {
    ids_with_filter(
        backend,
        Filter {
            text: text.to_string(),
            ..Default::default()
        },
    )
}

fn assert_all_sorts(backend: &Fullfold, expected_total: usize) {
    for sort in [
        Sort::AddedDesc,
        Sort::AddedAsc,
        Sort::TitleAsc,
        Sort::TitleDesc,
        Sort::SizeDesc,
        Sort::SizeAsc,
    ] {
        let page = backend.query(&Filter::default(), sort, 0, 100).unwrap();
        assert_eq!(page.total, expected_total, "排序 {sort:?} 应可正常执行");
        assert_eq!(page.items.len(), expected_total);
    }
}

fn drain_body_backfill(backend: &Fullfold) {
    let mut guard = 0;
    loop {
        let done = backend.backfill_body_step(8).unwrap();
        if done == 0 {
            break;
        }
        guard += 1;
        assert!(guard < 1000, "正文回填应有限步收敛");
    }
}

fn tag_counts(backend: &Fullfold, scope: Option<ScopeFilter>) -> BTreeMap<String, usize> {
    backend
        .tags_for(scope)
        .unwrap()
        .into_iter()
        .map(|tag| (tag.name, tag.count))
        .collect()
}

fn folder_counts(backend: &Fullfold) -> BTreeMap<String, usize> {
    backend
        .folders()
        .unwrap()
        .into_iter()
        .map(|folder| (folder.id, folder.item_count))
        .collect()
}

fn assert_body_hit(backend: &Fullfold, text: &str, scope: Option<ScopeFilter>, expected: &str) {
    let groups = backend.search_groups(text, scope, 10).unwrap();
    assert_eq!(groups.body_total, 1, "正文组应命中「{text}」");
    assert_eq!(groups.body_hits[0].id, expected);
    let snippet = &groups.body_hits[0].snippet;
    assert!(
        snippet.contains('\u{1}') && snippet.contains('\u{2}'),
        "正文摘要必须带命中标记：{snippet}"
    );
}

#[test]
fn generation_a_v6_missing_status_and_modern_columns_upgrade() {
    let (_tmp, library) = materialize("generation_a_v6");
    let truth_before = truth_snapshot(&library);
    let active = "cap_a_v6_image_0001";
    let trashed = "cap_a_v6_trash_0001";
    let backend = Fullfold::open(&library).unwrap();
    assert_schema_current(&library);
    assert_eq!(truth_snapshot(&library), truth_before, "打开旧库只应重建派生索引，不得改写真相源");
    let counts = backend.counts().unwrap();
    assert_eq!(
        (counts.all, counts.favorite, counts.trashed, counts.inbox),
        (1, 1, 1, 0),
        "缺 status 的旧条目不进收件箱，回收站条目只计 trashed"
    );
    assert_eq!((counts.uncategorized, counts.untagged), (0, 0));
    assert_all_sorts(&backend, 1);
    let default_ids = ids_with_filter(&backend, Filter::default());
    assert_eq!(default_ids, vec![active.to_string()], "默认视图排除回收站");
    let trashed_ids = ids_with_filter(&backend, Filter { trashed: true, ..Default::default() });
    assert_eq!(trashed_ids, vec![trashed.to_string()]);
    assert!(text_ids(&backend, "只应出现在回收站").is_empty());
    assert_eq!(color_ids(&backend, "#E5484D"), vec![active.to_string()]);
    assert!(text_ids(&backend, "早期版本红图").contains(&active.to_string()));
    let folders = backend.folders().unwrap();
    assert_eq!(folders.len(), 1);
    assert_eq!(folders[0].id, "fld_a_v6");
    assert_eq!(folders[0].name, "旧图归档");
    assert_eq!(folders[0].item_count, 1);
    let tags = tag_counts(&backend, None);
    assert_eq!(tags.get("legacy"), Some(&1));
    assert_eq!(tags.get("red"), Some(&1));
    assert!(!tags.contains_key("trashedlegacy"), "回收站标签不参与标签云");
    let item = backend.item(&active.to_string()).unwrap();
    assert_eq!(item.kind, ItemKind::Image, "缺 kind 默认图片");
    assert_eq!(item.status, ItemStatus::Filed, "缺 status 默认已整理");
    assert!(item.favorite);
    assert_eq!(item.note, "旧版备注：缺 status 和现代字段");
    assert_eq!(item.tags, vec!["legacy".to_string(), "red".to_string()]);
    assert_eq!(item.folders, vec!["fld_a_v6".to_string()]);
    assert_eq!(item.palette, vec!["#D9483B".to_string()]);
    assert_eq!(backend.original_path(&active.to_string()).unwrap().file_name().and_then(|n| n.to_str()), Some("original.png"));
    drain_body_backfill(&backend);
    drop(backend);
    assert_clean_hot_start(&library);
    let reopened = Fullfold::open(&library).unwrap();
    assert_schema_current(&library);
    assert_eq!(reopened.counts().unwrap().all, 1);
    assert_eq!(reopened.counts().unwrap().trashed, 1);
    assert_eq!(reopened.item(&active.to_string()).unwrap().status, ItemStatus::Filed);
    assert_eq!(
        truth_snapshot(&library),
        truth_before,
        "升级与二次热启动均不得改写旧真相源"
    );
    drop(reopened);
    assert_clean_hot_start(&library);
}

#[test]
fn generation_b_v9_old_colors_and_body_fts_upgrade() {
    let (_tmp, library) = materialize("generation_b_v9");
    let truth_before = truth_snapshot(&library);
    let image = "cap_b_v9_image_0001";
    let article = "cap_b_v9_article_0001";
    let backend = Fullfold::open(&library).unwrap();
    assert_schema_current(&library);
    assert_eq!(truth_snapshot(&library), truth_before);
    assert_all_sorts(&backend, 2);
    let counts = backend.counts().unwrap();
    assert_eq!((counts.all, counts.inbox, counts.trashed), (2, 1, 0));
    assert_eq!(backend.counts_for(Some(ScopeFilter::Gallery)).unwrap().all, 1);
    assert_eq!(backend.counts_for(Some(ScopeFilter::Clips)).unwrap().all, 1);
    assert_eq!(folder_counts(&backend).get("fld_b_v9"), Some(&1));
    let tags = tag_counts(&backend, None);
    assert_eq!(tags.get("legacy"), Some(&2));
    assert_eq!(tags.get("green"), Some(&1));
    assert_eq!(tags.get("harbor"), Some(&1));
    assert_eq!(tags.get("收藏期刊"), Some(&0), "旧 library.json 的空间标签必须保留");
    let added_desc = backend
        .query(&Filter::default(), Sort::AddedDesc, 0, 10)
        .unwrap();
    assert_eq!(
        added_desc.items.iter().map(|item| item.id.as_str()).collect::<Vec<_>>(),
        vec![article, image]
    );
    let added_asc = backend
        .query(&Filter::default(), Sort::AddedAsc, 0, 10)
        .unwrap();
    assert_eq!(
        added_asc.items.iter().map(|item| item.id.as_str()).collect::<Vec<_>>(),
        vec![image, article]
    );
    assert_eq!(color_ids(&backend, "#26A66C"), vec![image.to_string()]);
    assert!(text_ids(&backend, "泊位安排").contains(&article.to_string()));
    let doc = backend.article(&article.to_string()).unwrap();
    assert!(doc.markdown_path.is_file());
    assert!(doc.text.contains("泊位安排"), "文章正文必须完整可读");
    let stored = backend.item(&article.to_string()).unwrap();
    assert_eq!(stored.kind, ItemKind::Article);
    assert_eq!(stored.status, ItemStatus::Inbox);
    assert_eq!(stored.author.as_deref(), Some("示例作者"));
    assert_eq!(
        stored.source_url.as_deref(),
        Some("https://example.com/legacy/harbor")
    );
    assert_eq!(stored.excerpt.as_deref(), Some("港口潮汐观测摘要"));
    assert_eq!(stored.reading_min, 2);
    let stored_image = backend.item(&image.to_string()).unwrap();
    assert_eq!(stored_image.palette, vec!["#26A66C".to_string()]);
    // 重建后正文副表待后台回填：回填前正文组为空，回填后摘要带标记命中。
    assert_eq!(
        backend.search_groups("泊位安排", Some(ScopeFilter::Clips), 10).unwrap().body_total,
        0,
        "正文副表回填前正文组为空"
    );
    drain_body_backfill(&backend);
    assert_body_hit(&backend, "泊位安排", Some(ScopeFilter::Clips), article);
    drop(backend);
    assert_clean_hot_start(&library);
    let reopened = Fullfold::open(&library).unwrap();
    assert_schema_current(&library);
    assert_eq!(reopened.counts().unwrap().all, 2);
    assert_body_hit(&reopened, "泊位安排", Some(ScopeFilter::Clips), article);
    assert_eq!(color_ids(&reopened, "#26A66C"), vec![image.to_string()]);
    assert_eq!(truth_snapshot(&library), truth_before);
    drop(reopened);
    assert_clean_hot_start(&library);
}

#[test]
fn generation_c_v12_annotations_external_links_and_palette_backfill() {
    let (_tmp, library) = materialize("generation_c_v12");
    let truth_before = truth_snapshot(&library);
    let article = "cap_c_v12_article_0001";
    let image = "cap_c_v12_image_0001";
    let backend = Fullfold::open(&library).unwrap();
    assert_schema_current(&library);
    assert_eq!(truth_snapshot(&library), truth_before);
    assert_all_sorts(&backend, 2);
    let counts = backend.counts().unwrap();
    assert_eq!((counts.all, counts.highlighted, counts.trashed), (2, 1, 0));
    assert_eq!(
        folder_counts(&backend),
        BTreeMap::from([
            ("fld_c_v12".to_string(), 1),
            ("fld_c_v12_child".to_string(), 1),
        ]),
        "父文件夹统计必须包含子文件夹内条目"
    );
    let folders = backend.folders().unwrap();
    let child = folders
        .iter()
        .find(|folder| folder.id == "fld_c_v12_child")
        .unwrap();
    assert_eq!(child.parent.as_deref(), Some("fld_c_v12"));
    assert_eq!(child.name, "维护子目录");
    let tags = tag_counts(&backend, None);
    assert_eq!(tags.get("legacy"), Some(&2));
    assert_eq!(tags.get("harbor"), Some(&1));
    assert_eq!(tags.get("green"), Some(&1));
    assert_eq!(tags.get("期刊剪藏"), Some(&0));
    assert_eq!(tags.get("手动图库标签"), Some(&0));
    assert!(tag_counts(&backend, Some(ScopeFilter::Clips)).contains_key("期刊剪藏"));
    assert!(!tag_counts(&backend, Some(ScopeFilter::Clips)).contains_key("手动图库标签"));
    let stored_article = backend.item(&article.to_string()).unwrap();
    assert_eq!(stored_article.kind, ItemKind::Article);
    assert_eq!(stored_article.status, ItemStatus::Filed);
    assert_eq!(stored_article.source_url.as_deref(), Some("https://example.com/notes/vessel"));
    assert_eq!(stored_article.published_at.as_deref(), Some("2025-04-30T12:00:00Z"));
    assert_eq!(stored_article.excerpt.as_deref(), Some("维护记录摘要"));
    assert_eq!(stored_article.reading_min, 3);
    assert_eq!(stored_article.highlights.len(), 2);
    assert_eq!(stored_article.highlights[0].id, "hl_c_v12_001");
    assert_eq!(stored_article.highlights[0].quote, "船舶维护");
    assert_eq!(stored_article.highlights[0].note, "季度核对润滑油");
    assert_eq!(stored_article.folders, vec!["fld_c_v12_child".to_string()]);
    let doc = backend.article(&article.to_string()).unwrap();
    assert!(doc.text.contains("锚链磨损检查"));
    assert!(doc.text.contains("季度核对润滑油"));
    let (annotations, total) = backend.all_annotations(Some(ScopeFilter::Clips), 10).unwrap();
    assert_eq!(total, 2);
    assert_eq!(annotations.len(), 2);
    let groups = backend.search_groups("季度核对润滑油", None, 10).unwrap();
    assert_eq!(groups.annotation_total, 1);
    assert_eq!(groups.annotation_hits[0].item_id, article);
    assert_eq!(groups.annotation_hits[0].highlight_id, "hl_c_v12_001");
    assert_eq!(groups.annotation_hits[0].quote, "船舶维护");
    assert_eq!(groups.annotation_hits[0].note, "季度核对润滑油");
    assert_eq!(groups.title_total, 0, "批注词不得冒充标题命中");
    assert!(text_ids(&backend, "vessel").contains(&article.to_string()));
    let stored_image = backend.item(&image.to_string()).unwrap();
    assert_eq!(stored_image.image_notes.len(), 1);
    assert_eq!(stored_image.image_notes[0].text, "旧版自由标注：甲板细节");
    assert!(text_ids(&backend, "甲板细节").contains(&image.to_string()));
    // 旧色板版本：重建后仍按旧色板命中红；后台回填重算后改为命中原图绿色。
    assert_eq!(color_ids(&backend, "#E5484D"), vec![image.to_string()]);
    assert!(color_ids(&backend, "#26A66C").is_empty());
    let item_dir = backend
        .original_path(&image.to_string())
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    assert_eq!(backend.backfill_palette_step(10).unwrap(), 1);
    assert_eq!(backend.backfill_palette_step(10).unwrap(), 0, "完成后不得重复扫描");
    assert_eq!(color_ids(&backend, "#26A66C"), vec![image.to_string()]);
    assert!(!color_ids(&backend, "#E5484D").contains(&image.to_string()));
    let stored_json: serde_json::Value =
        serde_json::from_slice(&fs::read(item_dir.join("item.json")).unwrap()).unwrap();
    assert_eq!(stored_json["palette_version"].as_u64(), Some(2));
    assert_eq!(stored_json["title"], "旧版旧色板图");
    assert_eq!(stored_json["image_notes"][0]["text"], "旧版自由标注：甲板细节");
    let migrated = backend.item(&image.to_string()).unwrap();
    assert_eq!(migrated.tags, vec!["green".to_string(), "legacy".to_string()]);
    assert_ne!(migrated.palette, vec!["#D9483B".to_string()]);
    assert_eq!(migrated.image_notes.len(), 1);
    // 正文：重建后旧搜索立即可用；正文组需回填后命中且不冒充标题命中。
    let before = backend.search_groups("锚链磨损检查", Some(ScopeFilter::Clips), 10).unwrap();
    assert_eq!(before.body_total, 0);
    assert!(text_ids(&backend, "锚链磨损检查").contains(&article.to_string()));
    drain_body_backfill(&backend);
    assert_body_hit(&backend, "锚链磨损检查", Some(ScopeFilter::Clips), article);
    drop(backend);
    assert_clean_hot_start(&library);
    let truth_after_migration = truth_snapshot(&library);
    let reopened = Fullfold::open(&library).unwrap();
    assert_schema_current(&library);
    assert_eq!(color_ids(&reopened, "#26A66C"), vec![image.to_string()]);
    assert_body_hit(&reopened, "锚链磨损检查", Some(ScopeFilter::Clips), article);
    assert_eq!(
        reopened.search_groups("季度核对润滑油", None, 10).unwrap().annotation_total,
        1
    );
    assert_eq!(reopened.counts().unwrap().all, 2);
    assert_eq!(
        truth_snapshot(&library),
        truth_after_migration,
        "热启动不得再次改写已迁移的正文/色板"
    );
    drop(reopened);
    assert_clean_hot_start(&library);
}

#[test]
fn generation_d_v13_live_photo_and_video_upgrade() {
    let (_tmp, library) = materialize("generation_d_v13");
    let truth_before = truth_snapshot(&library);
    let live = "cap_d_v13_live_0001";
    let video = "cap_d_v13_video_0001";
    let backend = Fullfold::open(&library).unwrap();
    assert_schema_current(&library);
    assert_eq!(truth_snapshot(&library), truth_before);
    assert_all_sorts(&backend, 2);
    let counts = backend.counts().unwrap();
    assert_eq!(counts.all, 2);
    assert_eq!(counts.trashed, 0);
    assert_eq!(backend.counts_for(Some(ScopeFilter::Gallery)).unwrap().all, 1);
    assert_eq!(backend.counts_for(Some(ScopeFilter::Clips)).unwrap().all, 1);
    assert_eq!(folder_counts(&backend).get("fld_d_v13_gallery"), Some(&1));
    let tags = tag_counts(&backend, None);
    assert_eq!(tags.get("legacy"), Some(&2));
    assert_eq!(tags.get("live"), Some(&1));
    assert_eq!(tags.get("video"), Some(&1));
    let live_item = backend.item(&live.to_string()).unwrap();
    assert_eq!(live_item.kind, ItemKind::Image);
    assert!(live_item.is_live_photo);
    assert_eq!(live_item.live_photo_video.as_deref(), Some("files/live.mov"));
    assert_eq!(live_item.palette, vec!["#2563EB".to_string()]);
    assert_eq!(color_ids(&backend, "#2563EB"), vec![live.to_string()]);
    let live_dir = backend
        .original_path(&live.to_string())
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    assert_eq!(fs::read(live_dir.join("files/live.mov")).unwrap(), b"FAKE-MOV-LEGACY");
    let video_item = backend.item(&video.to_string()).unwrap();
    assert_eq!(video_item.kind, ItemKind::Video);
    assert_eq!(video_item.duration_ms, 4200);
    assert_eq!(video_item.platform.as_deref(), Some("x"));
    assert_eq!(video_item.expected_bytes, Some(1_048_576));
    assert!(video_item.video_file.is_none());
    assert!(video_item.videos.is_empty(), "旧条目无 videos 字段");
    let synthesized = video_item.effective_videos();
    assert_eq!(synthesized.len(), 1);
    assert_eq!(synthesized[0].id, "v0");
    assert_eq!(synthesized[0].duration_ms, 4200);
    assert_eq!(synthesized[0].platform, "x");
    let video_page = backend
        .query(
            &Filter {
                kind: Some(ItemKind::Video),
                ..Default::default()
            },
            Sort::AddedDesc,
            0,
            10,
        )
        .unwrap();
    assert_eq!(video_page.total, 1);
    assert_eq!(video_page.items[0].id, video);
    assert!(!video_page.items[0].video_ready);
    assert_eq!(video_page.items[0].duration_ms, 4200);
    let live_row = backend
        .query(&Filter::default(), Sort::AddedDesc, 0, 10)
        .unwrap()
        .items
        .into_iter()
        .find(|summary| summary.id == live)
        .unwrap();
    assert!(live_row.is_live_photo);
    assert_eq!(live_row.live_photo_video.as_deref(), Some("files/live.mov"));
    let original = backend.original_path(&video.to_string()).unwrap();
    assert_eq!(original.file_name().and_then(|name| name.to_str()), Some("original.mp4"));
    assert!(original.parent().unwrap().join("poster.png").is_file());
    drain_body_backfill(&backend);
    drop(backend);
    assert_clean_hot_start(&library);
    let reopened = Fullfold::open(&library).unwrap();
    assert_schema_current(&library);
    assert_eq!(reopened.item(&live.to_string()).unwrap().is_live_photo, true);
    assert_eq!(reopened.item(&video.to_string()).unwrap().kind, ItemKind::Video);
    assert_eq!(color_ids(&reopened, "#2563EB"), vec![live.to_string()]);
    assert_eq!(
        reopened
            .query(
                &Filter {
                    kind: Some(ItemKind::Video),
                    ..Default::default()
                },
                Sort::AddedDesc,
                0,
                10,
            )
            .unwrap()
            .total,
        1
    );
    assert_eq!(truth_snapshot(&library), truth_before);
    drop(reopened);
    assert_clean_hot_start(&library);
}

#[test]
fn generation_d_v14_current_schema_hot_open_is_idempotent() {
    let (_tmp, library) = materialize("generation_d_v14");
    let truth_before = truth_snapshot(&library);
    let live = "cap_d_v14_live_0001";
    let article = "cap_d_v14_article_0001";
    let backend = Fullfold::open(&library).unwrap();
    assert_schema_current(&library);
    // 夹具已是当前 schema 且干净：打开不得重建（重建会把回填标记与游标归零）。
    assert_eq!(meta_value(&library, "dirty").as_deref(), Some("0"));
    assert_eq!(meta_value(&library, "body_backfill_done").as_deref(), Some("1"));
    assert_eq!(meta_value(&library, "body_backfill_cursor").as_deref(), Some("2"));
    assert_eq!(truth_snapshot(&library), truth_before);
    assert_all_sorts(&backend, 2);
    let counts = backend.counts().unwrap();
    assert_eq!((counts.all, counts.highlighted, counts.trashed), (2, 1, 0));
    assert_eq!(backend.counts_for(Some(ScopeFilter::Gallery)).unwrap().all, 1);
    assert_eq!(backend.counts_for(Some(ScopeFilter::Clips)).unwrap().all, 1);
    assert_eq!(
        folder_counts(&backend),
        BTreeMap::from([
            ("fld_d_v14_gallery".to_string(), 1),
            ("fld_d_v14_clips".to_string(), 1),
        ])
    );
    let tags = tag_counts(&backend, None);
    assert_eq!(tags.get("modern"), Some(&2));
    assert_eq!(tags.get("live"), Some(&1));
    assert_eq!(tags.get("article"), Some(&1));
    assert_eq!(tags.get("现代图库标签"), Some(&0));
    assert_eq!(tags.get("现代剪藏标签"), Some(&0));
    let live_item = backend.item(&live.to_string()).unwrap();
    assert!(live_item.is_live_photo);
    assert_eq!(live_item.live_photo_video.as_deref(), Some("files/live.mov"));
    assert_eq!(live_item.image_notes.len(), 1);
    assert_eq!(live_item.image_notes[0].text, "现代自由标注：镜头边缘");
    assert_eq!(color_ids(&backend, "#2563EB"), vec![live.to_string()]);
    let live_dir = backend
        .original_path(&live.to_string())
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    let live_json: serde_json::Value =
        serde_json::from_slice(&fs::read(live_dir.join("item.json")).unwrap()).unwrap();
    assert_eq!(live_json["palette_version"].as_u64(), Some(2));
    assert_eq!(fs::read(live_dir.join("files/live.mov")).unwrap(), b"FAKE-MOV-MODERN");
    let stored_article = backend.item(&article.to_string()).unwrap();
    assert_eq!(stored_article.kind, ItemKind::Article);
    assert_eq!(stored_article.highlights.len(), 1);
    assert_eq!(stored_article.highlights[0].quote, "现代标注");
    assert_eq!(stored_article.highlights[0].note, "当前格式批注");
    let groups = backend.search_groups("当前格式批注", None, 10).unwrap();
    assert_eq!(groups.annotation_total, 1);
    assert_eq!(groups.annotation_hits[0].item_id, article);
    assert!(text_ids(&backend, "当前格式正文").contains(&article.to_string()));
    assert_body_hit(&backend, "快速搜索", Some(ScopeFilter::Clips), article);
    drain_body_backfill(&backend);
    drop(backend);
    assert_clean_hot_start(&library);
    assert_eq!(meta_value(&library, "body_backfill_cursor").as_deref(), Some("2"));
    let reopened = Fullfold::open(&library).unwrap();
    assert_schema_current(&library);
    assert_eq!(meta_value(&library, "body_backfill_cursor").as_deref(), Some("2"));
    assert_body_hit(&reopened, "快速搜索", Some(ScopeFilter::Clips), article);
    assert_eq!(color_ids(&reopened, "#2563EB"), vec![live.to_string()]);
    assert_eq!(reopened.counts().unwrap().all, 2);
    assert_eq!(truth_snapshot(&library), truth_before);
    drop(reopened);
    assert_clean_hot_start(&library);
}

#[test]
fn anomaly_meta_missing_schema_version_self_heals_without_touching_truth() {
    let (_tmp, library) = materialize("anomaly_meta_missing_version");
    let truth_before = truth_snapshot(&library);
    assert_eq!(meta_value(&library, "schema_version"), None);
    let backend = Fullfold::open(&library).unwrap();
    assert_schema_current(&library);
    assert_eq!(backend.counts().unwrap().all, 1);
    let item = backend.item(&"cap_anomaly_meta_0001".to_string()).unwrap();
    assert_eq!(item.title, "缺少版本号的旧索引图");
    assert_eq!(item.tags, vec!["anomaly".to_string()]);
    drain_body_backfill(&backend);
    drop(backend);
    assert_clean_hot_start(&library);
    assert_eq!(
        truth_snapshot(&library),
        truth_before,
        "缺失 schema_version 时只能重建索引，不得改写真相源"
    );
}

#[test]
fn anomaly_meta_table_corrupt_returns_graceful_error_and_preserves_truth() {
    let (_tmp, library) = materialize("anomaly_meta_corrupt");
    let truth_before = truth_snapshot(&library);
    let error = match Fullfold::open(&library) {
        Ok(_) => panic!("损坏的 meta 表必须优雅报错而不是假装打开成功"),
        Err(error) => error,
    };
    assert!(
        matches!(error, CoreError::Corrupt(_)),
        "应返回可读的 Corrupt 错误：{error}"
    );
    assert_eq!(
        truth_snapshot(&library),
        truth_before,
        "损坏索引时绝不能覆盖或破坏磁盘真相源"
    );
}

#[test]
fn anomaly_zero_byte_index_rebuilds_from_truth() {
    let (_tmp, library) = materialize("anomaly_index_zero");
    let truth_before = truth_snapshot(&library);
    assert_eq!(fs::metadata(library.join(".fullfold/index.db")).unwrap().len(), 0);
    let backend = Fullfold::open(&library).unwrap();
    assert_schema_current(&library);
    assert_eq!(backend.counts().unwrap().all, 1);
    assert_eq!(
        backend.item(&"cap_anomaly_zero_0001".to_string()).unwrap().title,
        "零字节索引恢复图"
    );
    drain_body_backfill(&backend);
    drop(backend);
    assert_clean_hot_start(&library);
    assert_eq!(
        truth_snapshot(&library),
        truth_before,
        "0 字节索引应按磁盘真相源重建且不改写数据"
    );
}

#[test]
fn anomaly_garbage_index_returns_graceful_error_and_preserves_truth() {
    let (_tmp, library) = materialize("anomaly_index_garbage");
    let truth_before = truth_snapshot(&library);
    let error = match Fullfold::open(&library) {
        Ok(_) => panic!("损坏的 index.db 必须优雅报错"),
        Err(error) => error,
    };
    assert!(
        matches!(error, CoreError::Corrupt(_)),
        "应返回可读的 Corrupt 错误：{error}"
    );
    assert_eq!(
        truth_snapshot(&library),
        truth_before,
        "损坏索引时绝不能覆盖或破坏磁盘真相源"
    );
}

#[test]
fn anomaly_future_library_schema_is_rejected_without_touching_truth() {
    let (_tmp, library) = materialize("anomaly_future_library_schema");
    let truth_before = truth_snapshot(&library);
    let error = match Fullfold::open(&library) {
        Ok(_) => panic!("未来版本 library.json 必须拒读并优雅报错"),
        Err(error) => error,
    };
    assert!(
        matches!(error, CoreError::Unsupported(_)),
        "应返回 Unsupported 错误：{error}"
    );
    assert!(
        !library.join(".fullfold/index.db").exists(),
        "在读取资料库版本失败前不得创建/覆盖索引"
    );
    assert_eq!(
        truth_snapshot(&library),
        truth_before,
        "未来版本资料库的磁盘真相源必须原封不动"
    );
}

#[test]
fn anomaly_future_item_schema_is_not_misread_or_destroyed() {
    let (_tmp, library) = materialize("anomaly_future_item_schema");
    let truth_before = truth_snapshot(&library);
    let id = "cap_anomaly_futureitem_0001";
    let error = match Fullfold::open(&library) {
        Ok(backend) => {
            // 若打开返回成功，也绝不允许把未来版本条目误当低版本条目展示。
            assert_eq!(backend.counts().unwrap().all, 0, "未来版本条目不得被误读入索引");
            panic!("未来版本 item.json 必须拒读并优雅报错");
        }
        Err(error) => error,
    };
    assert!(matches!(error, CoreError::Unsupported(_)), "应返回 Unsupported 错误：{error}");
    assert!(library.join(".fullfold").exists());
    let _ = id;
    assert_eq!(
        truth_snapshot(&library),
        truth_before,
        "未来版本条目的 item.json 与文件必须原封不动"
    );
}
