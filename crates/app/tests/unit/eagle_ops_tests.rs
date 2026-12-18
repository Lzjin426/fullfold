//! Eagle 按需内存目录、搜索映射与缓存失效单元测试（挂载于 `bg/eagle_ops.rs`）。

use super::*;
use crate::bg::external_search_ops::validate_eagle_import_sources;
use crate::state::external_search::validate_quiet_original;
use fullfold_core::external_search::ExternalSearchPage;
use tempfile::tempdir;

fn write_lib(root: &Path) {
    std::fs::create_dir_all(root.join("images")).unwrap();
    std::fs::write(
        root.join("metadata.json"),
        br#"{"folders":[{"id":"F1","name":"Travel","children":[]}],"applicationVersion":"4.0.0"}"#,
    )
    .unwrap();
}

fn write_item(
    root: &Path,
    id: &str,
    name: &str,
    tags: &[&str],
    original: Option<&[u8]>,
) {
    let dir = root.join("images").join(format!("{id}.info"));
    std::fs::create_dir_all(&dir).unwrap();
    let metadata = serde_json::json!({
        "name": name,
        "ext": "png",
        "tags": tags,
        "folders": ["F1"],
        "modificationTime": 100
    });
    std::fs::write(
        dir.join("metadata.json"),
        serde_json::to_vec(&metadata).unwrap(),
    )
    .unwrap();
    match original {
        Some(bytes) => {
            std::fs::write(dir.join(format!("{name}.png")), bytes).unwrap();
        }
        None => {
            std::fs::write(dir.join(format!("{name}_thumbnail.png")), b"thumb").unwrap();
        }
    }
}

fn repo(id: &str, root: &Path) -> ExternalSearchRepo {
    ExternalSearchRepo {
        repo_id: id.to_string(),
        repo_name: "Eagle".to_string(),
        kind: ExternalRepoKind::Eagle,
        scan_root: root.to_path_buf(),
        repo_root: root.to_path_buf(),
    }
}

#[test]
fn cache_reuses_memory_until_explicit_reload_and_isolates_scope() {
    let base = tempdir().unwrap();
    let lib1 = base.path().join("lib1");
    let lib2 = base.path().join("lib2");
    std::fs::create_dir_all(&lib1).unwrap();
    std::fs::create_dir_all(&lib2).unwrap();
    let root = base.path().join("Sample.library");
    write_lib(&root);
    write_item(&root, "ITEM1", "sunset", &["Animal"], Some(b"one"));
    write_item(&root, "ITEM2", "night", &["Night"], Some(b"two"));
    write_item(&root, "MISSING", "gone", &["Animal"], None);
    assert!(eagle_root_available(&root));
    assert!(!eagle_root_available(&base.path().join("missing")));

    let repo = repo("eagle", &root);
    let mut cache = EagleCache::default();
    cache.ensure_loaded(&lib1, &repo).unwrap();
    let entry = cache.entries.get("eagle").unwrap();
    // 缺失原图即使有缩略图也不进浏览列表；已有原图带着只读来源标签/文件夹。
    assert_eq!(entry.gallery.total_images, 2);
    let image = entry
        .gallery
        .uncategorized
        .iter()
        .find(|image| image.rel == "images/ITEM1.info/sunset.png")
        .unwrap();
    assert_eq!(image.source_tags, vec!["Animal"]);
    assert_eq!(image.source_folder, "Travel");

    // 磁盘新增素材后，同一会话查询仍复用内存目录（不在每次请求/输入时重扫）。
    write_item(&root, "ITEM3", "forest", &["Tree"], Some(b"three"));
    cache.ensure_loaded(&lib1, &repo).unwrap();
    assert_eq!(cache.entries.get("eagle").unwrap().catalog.assets().len(), 3);

    // 显式加载（刷新路径）才读取当前磁盘状态。
    let reloaded = load_eagle_entry(lib1.clone(), root.clone(), None, None).unwrap();
    assert_eq!(reloaded.catalog.assets().len(), 4);
    assert_eq!(reloaded.gallery.total_images, 3);

    // 切库 / 撤挂 / 改路径都会清理旧内存目录，绝不跨库或跨路径复用。
    cache.entries.insert("eagle".into(), reloaded);
    cache.prune(&lib2, std::slice::from_ref(&repo));
    assert!(cache.entries.is_empty());
    cache.ensure_loaded(&lib1, &repo).unwrap();
    let mut moved = repo.clone();
    moved.repo_root = base.path().join("Moved.library");
    cache.prune(&lib1, &[moved]);
    assert!(cache.entries.is_empty());
    cache.ensure_loaded(&lib1, &repo).unwrap();
    cache.prune(&lib1, std::slice::from_ref(&repo));
    assert!(cache.entries.contains_key("eagle"));
    cache.drop_repo("eagle");
    assert!(cache.entries.is_empty());
    cache.ensure_loaded(&lib1, &repo).unwrap();
    cache.clear();
    assert!(cache.entries.is_empty());

    // 库头失效/离线：按需加载失败并清掉该仓库旧缓存；浏览列表不会再显示旧快照。
    cache.ensure_loaded(&lib1, &repo).unwrap();
    std::fs::remove_file(root.join("metadata.json")).unwrap();
    assert!(!eagle_root_available(&root));
    assert!(cache.ensure_loaded(&lib1, &repo).is_err());
    assert!(cache.entries.is_empty());
}

#[test]
fn search_hit_keeps_original_rel_and_source_tags_out_of_local_tags() {
    let base = tempdir().unwrap();
    let lib = base.path().join("lib");
    std::fs::create_dir_all(&lib).unwrap();
    let root = base.path().join("Sample.library");
    write_lib(&root);
    write_item(&root, "ITEM1", "sunset", &["Animal", "Bird"], Some(b"one"));
    write_item(&root, "MISSING", "gone", &["Animal"], None);
    let entry = load_eagle_entry(lib.clone(), root.clone(), None, None).unwrap();
    let visible = entry.catalog.search(
        &EagleSearchQuery {
            text: "animal".into(),
            only_available: true,
            ..Default::default()
        },
        0,
        0,
    );
    assert_eq!(visible.total, 1, "缺失原图不进入统一搜索可用命中");
    let all = entry.catalog.search(
        &EagleSearchQuery {
            text: "animal".into(),
            ..Default::default()
        },
        0,
        0,
    );
    assert_eq!(all.total, 2);

    let repo = repo("eagle", &root);
    let hit = eagle_search_hit(&repo, "fes_eagle", visible.hits[0].clone());
    assert_eq!(hit.kind, ExternalRepoKind::Eagle);
    assert_eq!(hit.repo_id, "eagle");
    assert_eq!(hit.repo_name, "Eagle");
    assert_eq!(hit.root, root);
    assert_eq!(hit.rel, "images/ITEM1.info/sunset.png");
    assert_eq!(hit.name, "sunset.png");
    assert_eq!(hit.title, "sunset");
    assert_eq!(hit.folder, "Travel");
    // 来源标签不冒充 Fullfold 本地标签；text 搜索由 EagleCatalog 覆盖。
    assert!(hit.tags.is_empty());
    assert!(entry.gallery.uncategorized.iter().all(|image| {
        image.rel != "images/MISSING.info/gone.png"
    }));
}

fn hit(rel: &str, mtime_ms: i64) -> ExternalSearchHit {
    ExternalSearchHit {
        source_id: "fes_x".into(),
        repo_id: "repo".into(),
        repo_name: "repo".into(),
        kind: ExternalRepoKind::Eagle,
        root: PathBuf::from("/ext"),
        rel: rel.into(),
        name: rel.into(),
        title: rel.into(),
        folder: String::new(),
        ext: "png".into(),
        tags: Vec::new(),
        mtime_ms,
        bytes: 1,
        width: 0,
        height: 0,
    }
}

#[test]
fn merge_external_pages_adds_totals_sorts_and_truncates() {
    let base = ExternalSearchPage {
        hits: vec![hit("a.png", 100)],
        total: 5,
    };
    let unchanged = merge_external_pages(base.clone(), ExternalSearchPage::default(), 10);
    assert_eq!(unchanged.total, 5);
    assert_eq!(unchanged.hits.len(), 1);

    let extra = ExternalSearchPage {
        hits: vec![hit("b.png", 300), hit("c.png", 200)],
        total: 2,
    };
    let merged = merge_external_pages(base, extra, 2);
    assert_eq!(merged.total, 7);
    assert_eq!(
        merged
            .hits
            .iter()
            .map(|hit| hit.rel.as_str())
            .collect::<Vec<_>>(),
        vec!["b.png", "c.png"]
    );
}

fn write_nav_library(root: &Path) {
    std::fs::create_dir_all(root.join("images")).unwrap();
    let metadata = serde_json::json!({
        "folders": [
            {
                "id": "F1",
                "name": "Travel",
                "children": [
                    {"id": "F2", "name": "Japan", "children": []}
                ]
            },
            {
                "id": "FV",
                "name": "Vault",
                "password": "secret",
                "passwordTips": "hint",
                "children": []
            }
        ],
        "applicationVersion": "4.0.0"
    });
    std::fs::write(
        root.join("metadata.json"),
        serde_json::to_vec(&metadata).unwrap(),
    )
    .unwrap();
}

fn write_item_in(root: &Path, id: &str, name: &str, folders: &[&str], original: Option<&[u8]>) {
    let dir = root.join("images").join(format!("{id}.info"));
    std::fs::create_dir_all(&dir).unwrap();
    let metadata = serde_json::json!({
        "name": name,
        "ext": "png",
        "tags": ["SourceTag"],
        "folders": folders,
        "modificationTime": 100
    });
    std::fs::write(
        dir.join("metadata.json"),
        serde_json::to_vec(&metadata).unwrap(),
    )
    .unwrap();
    match original {
        Some(bytes) => {
            std::fs::write(dir.join(format!("{name}.png")), bytes).unwrap();
        }
        None => {
            std::fs::write(dir.join(format!("{name}_thumbnail.png")), b"thumb").unwrap();
        }
    }
}

#[test]
fn folder_nav_exposes_visible_hierarchy_and_multi_folder_images_once_per_view() {
    let base = tempdir().unwrap();
    let lib = base.path().join("lib");
    std::fs::create_dir_all(&lib).unwrap();
    let root = base.path().join("Nav.library");
    write_nav_library(&root);
    write_item_in(&root, "ITEM_A", "alpha", &["F1", "F2"], Some(b"a"));
    write_item_in(&root, "ITEM_B", "beta", &["F1"], Some(b"b"));
    write_item_in(&root, "ITEM_P", "secret", &["FV"], Some(b"p"));
    write_item_in(&root, "MISSING", "gone", &["F2"], None);

    let entry = load_eagle_entry(lib, root.clone(), None, None).unwrap();
    let nav = &entry.folder_nav;
    let rows = nav.flatten();
    assert_eq!(
        rows.iter().map(|(depth, scope)| (*depth, scope.id.as_str(), scope.path.as_str())).collect::<Vec<_>>(),
        vec![(0, "F1", "Travel"), (1, "F2", "Travel/Japan")],
        "可见文件夹按上下级先序展开，受保护树不进入导航"
    );
    assert!(!nav.visible_ids().contains("FV"));
    let debug = format!("{nav:?}");
    assert!(!debug.contains("Vault") && !debug.contains("FV"));

    let all = &entry.gallery.uncategorized;
    assert_eq!(all.iter().filter(|img| img.rel == "images/ITEM_A.info/alpha.png").count(), 1);
    assert!(all.iter().all(|img| !img.rel.contains("ITEM_P") && !img.rel.contains("MISSING")));
    let f1 = nav.images_in_folder(all, "F1").expect("visible folder");
    let f2 = nav.images_in_folder(all, "F2").expect("visible child folder");
    assert_eq!(
        f1.iter().map(|img| img.rel.clone()).collect::<Vec<_>>(),
        vec!["images/ITEM_A.info/alpha.png".to_string(), "images/ITEM_B.info/beta.png".to_string()]
    );
    assert_eq!(
        f2.iter().map(|img| img.rel.clone()).collect::<Vec<_>>(),
        vec!["images/ITEM_A.info/alpha.png".to_string()],
        "同图多文件夹在各文件夹视图分别出现一次"
    );
    assert!(nav.images_in_folder(all, "FV").is_none(), "受保护文件夹不可被筛选");
    assert!(nav.images_in_folder(all, "UNKNOWN").is_none());
}

#[test]
fn thumbnail_source_guard_rejects_missing_protected_and_symlink() {
    let base = tempdir().unwrap();
    let lib = base.path().join("lib");
    std::fs::create_dir_all(&lib).unwrap();
    let root = base.path().join("Thumb.library");
    write_nav_library(&root);
    write_item_in(&root, "ITEM_A", "alpha", &["F1"], Some(b"a"));
    write_item_in(&root, "ITEM_P", "secret", &["FV"], Some(b"p"));
    write_item_in(&root, "MISSING", "gone", &["F1"], None);
    let mut cache = EagleCache::default();
    cache.ensure_loaded(&lib, &repo("eagle", &root)).unwrap();
    let converted = cache
        .validate_thumb_source(&root.join("images/ITEM_A.info/alpha.png"))
        .expect("Eagle 路径被测")
        .expect("合法可见原图通过");
    assert!(converted.is_file());
    let canonical = cache
        .entries
        .get("eagle")
        .unwrap()
        .catalog
        .info()
        .root
        .clone();
    assert!(
        cache
            .validate_thumb_source(&canonical.join("images/ITEM_A.info/alpha.png"))
            .unwrap()
            .is_ok(),
        "实时校验后的规范化路径同样匹配同一仓库"
    );
    assert!(
        cache
            .validate_thumb_source(&root.join("images/ITEM_P.info/secret.png"))
            .unwrap()
            .is_err()
    );
    assert!(
        cache
            .validate_thumb_source(&root.join("images/MISSING.info/gone.png"))
            .unwrap()
            .is_err()
    );
    assert!(
        cache
            .validate_thumb_source(&root.join("images/ITEM_A.info/alpha_thumbnail.png"))
            .unwrap()
            .is_err()
    );
    assert!(cache.validate_thumb_source(&base.path().join("other.png")).is_none());
    #[cfg(unix)]
    {
        let outside = base.path().join("outside.png");
        std::fs::write(&outside, b"outside").unwrap();
        let original = root.join("images/ITEM_A.info/alpha.png");
        std::fs::remove_file(&original).unwrap();
        std::os::unix::fs::symlink(&outside, &original).unwrap();
        assert!(cache.validate_thumb_source(&original).unwrap().is_err());
    }
}

#[test]
fn import_validation_reuses_core_checks_and_never_substitutes_thumbnail() {
    use crate::bg::{EagleOriginalCheck, ImportSource};

    let base = tempdir().unwrap();
    let lib = base.path().join("lib");
    std::fs::create_dir_all(&lib).unwrap();
    let root = base.path().join("Guard.library");
    write_nav_library(&root);
    write_item_in(&root, "ITEM_A", "alpha", &["F1"], Some(b"a"));
    write_item_in(&root, "ITEM_P", "secret", &["FV"], Some(b"p"));
    write_item_in(&root, "MISSING", "gone", &["F1"], None);
    let original = root.join("images/ITEM_A.info/alpha.png");
    let rel = "images/ITEM_A.info/alpha.png";
    let check = EagleOriginalCheck {
        path: original.clone(),
        root: root.clone(),
        rel: rel.to_string(),
    };
    let mapped = validate_eagle_import_sources(
        vec![ImportSource::Paths(vec![original.clone()])],
        std::slice::from_ref(&check),
    )
    .unwrap();
    let ImportSource::Paths(paths) = &mapped[0] else {
        panic!("应为路径导入");
    };
    assert_eq!(std::fs::read(&paths[0]).unwrap(), b"a");
    // 预览/导入共用校验：非 Eagle 保持原路径，Eagle 合法路径可读。
    assert_eq!(validate_quiet_original(ExternalRepoKind::Folder, &root, rel, original.clone()).unwrap(), original);
    let preview = validate_quiet_original(ExternalRepoKind::Eagle, &root, rel, original.clone()).unwrap();
    assert_eq!(std::fs::read(preview).unwrap(), b"a");

    // 缺失原图、仅剩缩略图路径、受保护素材、非法路径全部失败，绝不回退缩略图。
    let missing = EagleOriginalCheck {
        path: root.join("images/MISSING.info/gone.png"),
        root: root.clone(),
        rel: "images/MISSING.info/gone.png".into(),
    };
    assert!(validate_eagle_import_sources(vec![ImportSource::Paths(vec![missing.path.clone()])], std::slice::from_ref(&missing)).is_err());
    assert!(validate_quiet_original(ExternalRepoKind::Eagle, &root, "images/MISSING.info/gone.png", missing.path.clone()).is_err());
    assert!(validate_quiet_original(ExternalRepoKind::Eagle, &root, "images/ITEM_A.info/alpha_thumbnail.png", original.clone()).is_err());
    assert!(validate_quiet_original(ExternalRepoKind::Eagle, &root, "images/ITEM_P.info/secret.png", root.join("images/ITEM_P.info/secret.png")).is_err());
    assert!(validate_quiet_original(ExternalRepoKind::Eagle, &root, "../outside.png", original.clone()).is_err());

    // 扫描后原图被删除：最终读取点校验失败。
    std::fs::remove_file(&original).unwrap();
    assert!(validate_eagle_import_sources(vec![ImportSource::Paths(vec![original.clone()])], std::slice::from_ref(&check)).is_err());
    assert!(validate_quiet_original(ExternalRepoKind::Eagle, &root, rel, original.clone()).is_err());
}

#[cfg(unix)]
#[test]
fn final_read_validation_rejects_original_replaced_by_symlink_after_scan() {
    use crate::bg::EagleOriginalCheck;
    use crate::bg::ImportSource;
    use std::os::unix::fs::symlink;

    let base = tempdir().unwrap();
    let lib = base.path().join("lib");
    std::fs::create_dir_all(&lib).unwrap();
    let root = base.path().join("Swap.library");
    write_nav_library(&root);
    write_item_in(&root, "ITEM_A", "alpha", &["F1"], Some(b"a"));
    let entry = load_eagle_entry(lib, root.clone(), None, None).unwrap();
    assert_eq!(entry.gallery.total_images, 1);
    let original = root.join("images/ITEM_A.info/alpha.png");
    let outside = base.path().join("outside.png");
    std::fs::write(&outside, b"outside").unwrap();
    std::fs::remove_file(&original).unwrap();
    symlink(&outside, &original).unwrap();
    let rel = "images/ITEM_A.info/alpha.png";
    let check = EagleOriginalCheck {
        path: original.clone(),
        root: root.clone(),
        rel: rel.into(),
    };
    assert!(validate_eagle_import_sources(
        vec![ImportSource::Paths(vec![original.clone()])],
        &[check],
    )
    .is_err());
    assert!(validate_quiet_original(ExternalRepoKind::Eagle, &root, rel, original).is_err());
}
