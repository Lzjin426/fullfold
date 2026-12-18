//! 外部图片搜索索引、标签核对与带标签导入的回归测试（隔离临时库与自制样本）。

use std::path::Path;

use fullfold_core::config::settings::ExternalRepoKind;
use fullfold_core::external_search::{
    ExternalSearchIndex, ExternalSearchPage, ExternalSearchQuery, ExternalSearchSource,
};
use fullfold_core::external_tags::{source_id_for_root, ExternalTagStore, ImageTagSnapshot};
use fullfold_core::{Backend, Fullfold, ImportSource};
use tempfile::tempdir;

fn tiny_png(color: [u8; 3]) -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(4, 3, image::Rgba([color[0], color[1], color[2], 255]));
    let mut out = Vec::new();
    image::DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

fn meta_line(path: &Path) -> String {
    let meta = std::fs::metadata(path).unwrap();
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let bytes = std::fs::read(path).unwrap();
    format!(
        "len={} mtime_ms={} bytes_prefix={:02x?}",
        bytes.len(),
        mtime,
        &bytes[..bytes.len().min(8)]
    )
}

fn write_file(root: &Path, rel: &str, bytes: &[u8]) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn source(kind: ExternalRepoKind, repo_id: &str, repo_name: &str, root: &Path) -> ExternalSearchSource {
    ExternalSearchSource {
        source_id: source_id_for_root(root),
        repo_id: repo_id.to_string(),
        repo_name: repo_name.to_string(),
        kind,
        root: root.to_path_buf(),
        display_base: root.to_path_buf(),
    }
}

#[test]
fn external_search_matches_name_tag_folder_repo_and_keeps_external_untouched() {
    let lib = tempdir().unwrap();
    let ext = tempdir().unwrap();
    let root = ext.path().join("素材盘");
    let png_a = tiny_png([10, 120, 220]);
    let png_b = tiny_png([220, 120, 10]);
    write_file(&root, "旅行/海边.png", &png_a);
    write_file(&root, "其他/山间.png", &png_b);
    let before_a = std::fs::read(root.join("旅行/海边.png")).unwrap();
    let before_b = std::fs::read(root.join("其他/山间.png")).unwrap();
    let before_meta_a = std::fs::metadata(root.join("旅行/海边.png")).unwrap();
    let before_meta_b = std::fs::metadata(root.join("其他/山间.png")).unwrap();
    let before_dir_mtime = std::fs::metadata(&root).unwrap().modified().unwrap();
    println!("外部样本目录: {}", root.display());
    println!("同步前 海边.png: {}", meta_line(&root.join("旅行/海边.png")));
    println!("同步前 山间.png: {}", meta_line(&root.join("其他/山间.png")));

    let mut store = ExternalTagStore::open(lib.path()).unwrap();
    store
        .set_image_tags(&root, "旅行/海边.png", &["旅行".into(), "夏天".into()])
        .unwrap();
    drop(store);

    let mut index = ExternalSearchIndex::open(lib.path()).unwrap();
    let src = source(ExternalRepoKind::Folder, "repo-folder", "素材盘", &root);
    assert_eq!(index.sync_source(&src, &ExternalTagStore::open(lib.path()).unwrap()).unwrap(), 2);
    let active = vec![src.source_id.clone()];

    // 文件名、标签、所属文件夹名、仓库名都能命中。
    let hit_name = index.search(
        &ExternalSearchQuery { text: "海边".into(), ..Default::default() },
        &active,
        600,
        0,
    ).unwrap();
    assert_eq!(hit_name.total, 1);
    assert_eq!(hit_name.hits[0].rel, "旅行/海边.png");
    assert_eq!(hit_name.hits[0].kind, ExternalRepoKind::Folder);
    assert_eq!(hit_name.hits[0].repo_name, "素材盘");
    assert_eq!(hit_name.hits[0].tags, vec!["夏天", "旅行"]);

    let hit_tag = index.search(
        &ExternalSearchQuery { tags: vec!["旅行".into(), "夏天".into()], ..Default::default() },
        &active,
        600,
        0,
    ).unwrap();
    assert_eq!(hit_tag.total, 1);
    assert_eq!(hit_tag.hits[0].rel, "旅行/海边.png");
    // 页偏移越界时结果为空但总数仍准确（窗口计数空页回退路径）。
    let beyond = index.search(
        &ExternalSearchQuery { tags: vec!["旅行".into()], ..Default::default() },
        &active,
        1,
        5,
    ).unwrap();
    assert_eq!(beyond.total, 1);
    assert!(beyond.hits.is_empty());

    let hit_folder = index.search(
        &ExternalSearchQuery { text: "旅行".into(), ..Default::default() },
        &active,
        600,
        0,
    ).unwrap();
    assert_eq!(hit_folder.total, 1);

    let hit_repo = index.search(
        &ExternalSearchQuery { text: "素材盘".into(), ..Default::default() },
        &active,
        600,
        0,
    ).unwrap();
    assert_eq!(hit_repo.total, 2);

    let no_hit = index.search(
        &ExternalSearchQuery { text: "不存在的词".into(), ..Default::default() },
        &active,
        600,
        0,
    ).unwrap();
    assert_eq!(no_hit.total, 0);
    println!(
        "搜索结果: 文件名海边={} 标签旅行+夏天={} 文件夹旅行={} 仓库素材盘={} 无命中={}",
        hit_name.total, hit_tag.total, hit_folder.total, hit_repo.total, no_hit.total
    );

    // 外部文件内容与元信息（含修改时间）及外部目录均全程只读未变。
    assert_eq!(std::fs::read(root.join("旅行/海边.png")).unwrap(), before_a);
    assert_eq!(std::fs::read(root.join("其他/山间.png")).unwrap(), before_b);
    let after_meta_a = std::fs::metadata(root.join("旅行/海边.png")).unwrap();
    let after_meta_b = std::fs::metadata(root.join("其他/山间.png")).unwrap();
    assert_eq!(before_meta_a.modified().unwrap(), after_meta_a.modified().unwrap());
    assert_eq!(before_meta_b.modified().unwrap(), after_meta_b.modified().unwrap());
    assert_eq!(before_meta_a.len(), after_meta_a.len());
    assert_eq!(before_meta_b.len(), after_meta_b.len());
    assert_eq!(before_dir_mtime, std::fs::metadata(&root).unwrap().modified().unwrap());
    println!("同步后 海边.png: {}", meta_line(&root.join("旅行/海边.png")));
    println!("同步后 山间.png: {}", meta_line(&root.join("其他/山间.png")));
    println!(
        "同步后目录 mtime_ms 未变: {}",
        std::fs::metadata(&root)
            .unwrap()
            .modified()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis()
    );
    assert!(!root.join("external-tags.json").exists());
    assert!(!root.join("external-search.db").exists());

    // 索引可删重建：关掉重开后仍能搜到。
    drop(index);
    let reopened = ExternalSearchIndex::open(lib.path()).unwrap();
    let again = reopened.search(
        &ExternalSearchQuery { tags: vec!["旅行".into()], ..Default::default() },
        &active,
        600,
        0,
    ).unwrap();
    assert_eq!(again.total, 1);
    println!("关闭重开索引后按标签旅行命中={}", again.total);
    // 标签计数复用索引：只统计活跃来源的已验证标签，不读盘。
    let counts = reopened.tag_counts(&active).unwrap();
    assert_eq!(counts.get("旅行").copied(), Some(1));
    assert_eq!(counts.get("夏天").copied(), Some(1));
    assert!(reopened.tag_counts(&[]).unwrap().is_empty());
}

#[test]
fn replaced_same_name_image_hides_old_tag_without_deleting_record() {
    let lib = tempdir().unwrap();
    let ext = tempdir().unwrap();
    let root = ext.path().join("pics");
    write_file(&root, "a.png", &tiny_png([1, 2, 3]));
    let mut store = ExternalTagStore::open(lib.path()).unwrap();
    store
        .set_image_tags(&root, "a.png", &["旧标签".into()])
        .unwrap();

    let index_path = fullfold_core::external_search::search_index_path(lib.path());
    let mut index = ExternalSearchIndex::open(lib.path()).unwrap();
    let src = source(ExternalRepoKind::Folder, "r1", "Pics", &root);
    index
        .sync_source(&src, &ExternalTagStore::open(lib.path()).unwrap())
        .unwrap();
    let active = vec![src.source_id.clone()];
    assert_eq!(
        index
            .search(
                &ExternalSearchQuery { tags: vec!["旧标签".into()], ..Default::default() },
                &active,
                600,
                0,
            )
            .unwrap()
            .total,
        1
    );

    // 同名换图（不同字节）：重新同步后旧标签不再进入搜索结果，但文件名搜索仍在。
    write_file(&root, "a.png", &tiny_png([200, 100, 50]));
    index
        .sync_source(&src, &ExternalTagStore::open(lib.path()).unwrap())
        .unwrap();
    assert_eq!(
        index
            .search(
                &ExternalSearchQuery { tags: vec!["旧标签".into()], ..Default::default() },
                &active,
                600,
                0,
            )
            .unwrap()
            .total,
        0
    );
    assert_eq!(
        index
            .search(
                &ExternalSearchQuery { text: "a.png".into(), ..Default::default() },
                &active,
                600,
                0,
            )
            .unwrap()
            .total,
        1
    );
    // 持久标签记录仍在，只按当前内容核对为 Replaced（隐藏旧标签、不删记录）。
    let snapshot = ExternalTagStore::open(lib.path())
        .unwrap()
        .resolve_snapshot(&root, "a.png");
    assert!(matches!(snapshot, ImageTagSnapshot::Replaced { .. }));
    assert!(index_path.is_file());
}

#[test]
fn unavailable_source_and_apple_are_hidden_and_four_sources_join_search() {
    let lib = tempdir().unwrap();
    let folder_root = tempdir().unwrap().path().join("本地素材");
    let quiet_root = tempdir().unwrap().path().join("Quiet库");
    let obs_vault = tempdir().unwrap().path().join("Vault");
    let obs_scan = obs_vault.join("附件");
    write_file(&folder_root, "设计/海报.png", &tiny_png([10, 10, 10]));
    write_file(&quiet_root, ".assets/guide/图.png", &tiny_png([20, 20, 20]));
    write_file(&obs_scan, "日记/图2.png", &tiny_png([30, 30, 30]));

    let mut store = ExternalTagStore::open(lib.path()).unwrap();
    store
        .set_image_tags(&folder_root, "设计/海报.png", &["共享标签".into()])
        .unwrap();
    store
        .set_image_tags(&quiet_root, ".assets/guide/图.png", &["共享标签".into()])
        .unwrap();
    store
        .set_image_tags(&obs_scan, "日记/图2.png", &["共享标签".into()])
        .unwrap();

    let mut index = ExternalSearchIndex::open(lib.path()).unwrap();
    let folder_src = source(ExternalRepoKind::Folder, "f", "本地素材", &folder_root);
    let quiet_src = source(ExternalRepoKind::Quiet, "q", "Quiet库", &quiet_root);
    let mut obs_src = source(ExternalRepoKind::Obsidian, "o", "Vault", &obs_scan);
    obs_src.display_base = obs_vault.clone();
    let store_now = ExternalTagStore::open(lib.path()).unwrap();
    index.sync_source(&folder_src, &store_now).unwrap();
    index.sync_source(&quiet_src, &store_now).unwrap();
    index.sync_source(&obs_src, &store_now).unwrap();
    let active = vec![
        folder_src.source_id.clone(),
        quiet_src.source_id.clone(),
        obs_src.source_id.clone(),
    ];
    let all = index
        .search(
            &ExternalSearchQuery { tags: vec!["共享标签".into()], ..Default::default() },
            &active,
            600,
            0,
        )
        .unwrap();
    assert_eq!(all.total, 3);
    let mut kinds: Vec<ExternalRepoKind> = all.hits.iter().map(|h| h.kind).collect();
    kinds.sort_by_key(|k| k.as_str());
    assert_eq!(
        kinds,
        vec![
            ExternalRepoKind::Folder,
            ExternalRepoKind::Obsidian,
            ExternalRepoKind::Quiet
        ]
    );
    // Obsidian 所属文件夹含库内前缀。
    let obs_hit = all
        .hits
        .iter()
        .find(|h| h.kind == ExternalRepoKind::Obsidian)
        .unwrap();
    assert_eq!(obs_hit.folder, "附件/日记");
    // 仓库名 / 文件夹名搜索。
    assert_eq!(
        index
            .search(
                &ExternalSearchQuery { text: "Vault".into(), ..Default::default() },
                &active,
                600,
                0,
            )
            .unwrap()
            .total,
        1
    );

    // 来源类型过滤与 Apple 排除。
    let only_quiet = index
        .search(
            &ExternalSearchQuery {
                tags: vec!["共享标签".into()],
                kinds: vec![ExternalRepoKind::Quiet],
                ..Default::default()
            },
            &active,
            600,
            0,
        )
        .unwrap();
    assert_eq!(only_quiet.total, 1);
    assert_eq!(only_quiet.hits[0].kind, ExternalRepoKind::Quiet);
    assert_eq!(
        index
            .search(
                &ExternalSearchQuery {
                    kinds: vec![ExternalRepoKind::ApplePhotos],
                    ..Default::default()
                },
                &active,
                600,
                0,
            )
            .unwrap()
            .total,
        0
    );

    // 撤挂 / 断盘：调用方把来源从活跃列表剔除后结果隐藏；索引与标签记录不删。
    let only_folder = index
        .search(
            &ExternalSearchQuery { tags: vec!["共享标签".into()], ..Default::default() },
            &[folder_src.source_id.clone()],
            600,
            0,
        )
        .unwrap();
    assert_eq!(only_folder.total, 1);
    assert_eq!(
        index
            .search(
                &ExternalSearchQuery { tags: vec!["共享标签".into()], ..Default::default() },
                &[],
                600,
                0,
            )
            .unwrap()
            .total,
        0
    );
    // 根目录不可读/不存在：同步失败且不清空旧索引行。
    let missing_root = tempdir().unwrap().path().join("gone");
    let missing_src = source(ExternalRepoKind::Folder, "gone", "失联", &missing_root);
    assert!(index.sync_source(&missing_src, &store_now).is_err());
    // 读失败 / 根路径不是目录：同样失败且保留旧索引行与标签记录。
    let not_dir_parent = tempdir().unwrap();
    let not_dir_root = not_dir_parent.path().join("not-a-dir");
    std::fs::write(&not_dir_root, b"x").unwrap();
    let not_dir_src = source(ExternalRepoKind::Folder, "bad", "不是目录", &not_dir_root);
    assert!(index.sync_source(&not_dir_src, &store_now).is_err());
    assert_eq!(
        index
            .search(
                &ExternalSearchQuery { tags: vec!["共享标签".into()], ..Default::default() },
                &active,
                600,
                0,
            )
            .unwrap()
            .total,
        3
    );
    // 标签记录仍完整存在。
    assert!(visible(
        &ExternalTagStore::open(lib.path())
            .unwrap()
            .resolve_snapshot(&quiet_root, ".assets/guide/图.png")
    ));
}

#[test]
fn tag_updates_reflect_in_search_and_libraries_are_isolated() {
    let lib_a = tempdir().unwrap();
    let lib_b = tempdir().unwrap();
    let ext = tempdir().unwrap();
    let root = ext.path().join("pics");
    write_file(&root, "x.png", &tiny_png([5, 6, 7]));
    let src = source(ExternalRepoKind::Folder, "r", "Repo", &root);
    let mut store = ExternalTagStore::open(lib_a.path()).unwrap();
    store.set_image_tags(&root, "x.png", &["标签一".into()]).unwrap();
    let mut index_a = ExternalSearchIndex::open(lib_a.path()).unwrap();
    index_a.sync_source(&src, &store).unwrap();
    let active = vec![src.source_id.clone()];
    assert_eq!(
        index_a
            .search(
                &ExternalSearchQuery { tags: vec!["标签二".into()], ..Default::default() },
                &active,
                600,
                0,
            )
            .unwrap()
            .total,
        0
    );
    index_a
        .update_item_tags(&src.source_id, "x.png", &["标签一".into(), "标签二".into()])
        .unwrap();
    assert_eq!(
        index_a
            .search(
                &ExternalSearchQuery { tags: vec!["标签二".into()], ..Default::default() },
                &active,
                600,
                0,
            )
            .unwrap()
            .total,
        1
    );
    index_a.remove_tag_everywhere("标签二").unwrap();
    assert_eq!(
        index_a
            .search(
                &ExternalSearchQuery { tags: vec!["标签二".into()], ..Default::default() },
                &active,
                600,
                0,
            )
            .unwrap()
            .total,
        0
    );
    // 另一资料库的索引独立为空。
    let index_b = ExternalSearchIndex::open(lib_b.path()).unwrap();
    assert_eq!(
        index_b
            .search(
                &ExternalSearchQuery { tags: vec!["标签一".into()], ..Default::default() },
                &active,
                600,
                0,
            )
            .unwrap()
            .total,
        0
    );
}

fn visible(snapshot: &ImageTagSnapshot) -> bool {
    matches!(snapshot, ImageTagSnapshot::Verified(_))
}

fn tags_of(store: &ExternalTagStore, root: &Path, rel: &str) -> Vec<String> {
    match store.resolve_snapshot(root, rel) {
        ImageTagSnapshot::Verified(verified) => verified.tags,
        _ => Vec::new(),
    }
}

#[test]
fn tagged_import_keeps_tags_first_time_and_only_adds_missing_on_duplicate() {
    let lib = tempdir().unwrap();
    let ext = tempdir().unwrap();
    let root = ext.path().join("pics");
    let png = tiny_png([30, 60, 90]);
    write_file(&root, "photo.png", &png);
    let source_path = root.join("photo.png");

    let backend = Fullfold::open(lib.path()).unwrap();
    let mut store = ExternalTagStore::open(lib.path()).unwrap();
    store
        .set_image_tags(&root, "photo.png", &["旅行".into(), "夏天".into()])
        .unwrap();
    drop(store);
    let mut progress = |_: fullfold_core::ImportProgress| {};
    let first = backend
        .import(
            vec![ImportSource::TaggedPath {
                path: source_path.clone(),
                tags: vec!["旅行".into(), "夏天".into()],
            }],
            &mut progress,
        )
        .unwrap();
    assert_eq!(first.imported, 1);
    let id = first.imported_ids[0].clone();
    let item = backend.item(&id).unwrap();
    let mut tags = item.tags.clone();
    tags.sort();
    assert_eq!(tags, vec!["夏天", "旅行"]);
    // 原件复制入库，外部源文件不动。
    assert_eq!(std::fs::read(&source_path).unwrap(), png);

    // 之后两边各自修改互不联动：主库改标签不动外部记录；外部记录改标签不动主库条目。
    backend
        .patch(
            &id,
            &fullfold_core::Patch {
                tags: Some(vec!["保留".into()]),
                ..Default::default()
            },
        )
        .unwrap();
    let mut store = ExternalTagStore::open(lib.path()).unwrap();
    assert_eq!(
        tags_of(&store, &root, "photo.png"),
        vec!["夏天".to_string(), "旅行".to_string()]
    );
    store
        .set_image_tags(&root, "photo.png", &["外部改".into()])
        .unwrap();
    assert_eq!(backend.item(&id).unwrap().tags, vec!["保留".to_string()]);

    // 重复导入只补缺少的标签，不覆盖已有标签。
    let dup = backend
        .import(
            vec![ImportSource::TaggedPath {
                path: source_path.clone(),
                tags: vec!["保留".into(), "夏天".into(), "新标签".into()],
            }],
            &mut progress,
        )
        .unwrap();
    assert_eq!(dup.imported, 0);
    assert_eq!(dup.duplicates, 1);
    assert!(dup.imported_ids.is_empty());
    let mut tags = backend.item(&id).unwrap().tags;
    tags.sort();
    assert_eq!(tags, vec!["保留", "夏天", "新标签"]);
    // 外部标签记录保持独立，不被导入合并改写。
    assert_eq!(
        tags_of(&store, &root, "photo.png"),
        vec!["外部改".to_string()]
    );
}

#[test]
fn fresh_library_protected_tag_write_updates_known_record_count_without_scan() {
    let lib = tempdir().unwrap();
    let ext = tempdir().unwrap();
    let root = ext.path().join("素材");
    write_file(&root, "a.png", &tiny_png([1, 2, 3]));
    let mut store = ExternalTagStore::open(lib.path()).unwrap();
    store
        .set_image_tags(&root, "a.png", &["蓝调".into()])
        .unwrap();
    let sid = source_id_for_root(&root);
    // 全新库首次直接打标：索引里尚无该来源/条目行；只更新这一条已知记录，
    // 统一计数立即为 1，不请求全库扫描，也不让未同步条目伪装成搜索结果。
    let mut index = ExternalSearchIndex::open(lib.path()).unwrap();
    assert!(index.tag_counts(std::slice::from_ref(&sid)).unwrap().is_empty());
    index
        .update_item_tags(&sid, "a.png", &["蓝调".into()])
        .unwrap();
    assert_eq!(
        index.tag_counts(std::slice::from_ref(&sid)).unwrap().get("蓝调"),
        Some(&1)
    );
    let page = index
        .search(
            &ExternalSearchQuery { tags: vec!["蓝调".into()], ..Default::default() },
            &[sid.clone()],
            600,
            0,
        )
        .unwrap();
    assert_eq!(page.total, 0, "未同步条目不应伪装成搜索结果");

    // 全局删标同时清理未同步已知记录的标签计数。
    index.remove_tag_everywhere("蓝调").unwrap();
    assert!(index.tag_counts(std::slice::from_ref(&sid)).unwrap().is_empty());

    // 正常同步后搜索与计数一致；页上限只截断命中列表，total 仍为真实总数。
    index
        .update_item_tags(&sid, "a.png", &["蓝调".into()])
        .unwrap();
    let src = source(ExternalRepoKind::Folder, "r", "素材", &root);
    index.sync_source(&src, &store).unwrap();
    let page = index
        .search(
            &ExternalSearchQuery { tags: vec!["蓝调".into()], ..Default::default() },
            &[sid.clone()],
            600,
            0,
        )
        .unwrap();
    assert_eq!(page.total, 1);
    let limited = index
        .search(
            &ExternalSearchQuery { tags: vec!["蓝调".into()], ..Default::default() },
            &[sid.clone()],
            0,
            0,
        )
        .unwrap();
    assert_eq!(limited.total, 1);
    assert_eq!(index.tag_counts(&[sid]).unwrap().get("蓝调"), Some(&1));
}

#[test]
fn eagle_source_is_never_written_to_external_search_index() {
    use fullfold_core::CoreError;

    let lib = tempdir().unwrap();
    let eagle_base = tempdir().unwrap();
    let root = eagle_base.path().join("Sample.library");
    std::fs::create_dir_all(root.join("images")).unwrap();
    let metadata = br#"{"folders":[],"applicationVersion":"4.0.0"}"#;
    std::fs::write(root.join("metadata.json"), metadata).unwrap();

    let store = ExternalTagStore::open(lib.path()).unwrap();
    let mut index = ExternalSearchIndex::open(lib.path()).unwrap();
    let src = source(ExternalRepoKind::Eagle, "repo-eagle", "Sample", &root);
    // Eagle 只走按需内存目录：磁盘外部搜索索引拒绝写入，Eagle 库本身保持零写入。
    assert!(matches!(
        index.sync_source(&src, &store),
        Err(CoreError::Unsupported(_))
    ));
    let page = index
        .search(
            &ExternalSearchQuery {
                kinds: vec![ExternalRepoKind::Eagle],
                ..Default::default()
            },
            std::slice::from_ref(&src.source_id),
            600,
            0,
        )
        .unwrap();
    assert_eq!(page.total, 0);
    assert!(index.tag_counts(&[src.source_id.clone()]).unwrap().is_empty());
    assert_eq!(std::fs::read(root.join("metadata.json")).unwrap(), metadata);
    assert!(root.join("images").is_dir());
}

#[test]
fn panel_page_fills_missing_local_dimensions_from_headers_without_touching_index() {
    fn hit_dims(page: &ExternalSearchPage, kind: ExternalRepoKind, rel: &str) -> Option<(u32, u32)> {
        page.hits
            .iter()
            .find(|hit| hit.kind == kind && hit.rel == rel)
            .map(|hit| (hit.width, hit.height))
    }

    let lib = tempdir().unwrap();
    let ext = tempdir().unwrap();
    let root = ext.path().join("素材盘");
    let good = tiny_png([12, 34, 56]);
    write_file(&root, "好图.png", &good);
    write_file(&root, "坏图.png", b"not an image header");
    write_file(&root, "稍后缺失.png", &tiny_png([1, 47, 255]));
    let before_good = std::fs::read(root.join("好图.png")).unwrap();

    let store = ExternalTagStore::open(lib.path()).unwrap();
    let mut index = ExternalSearchIndex::open(lib.path()).unwrap();
    let src = source(ExternalRepoKind::Folder, "repo-folder", "素材盘", &root);
    assert_eq!(index.sync_source(&src, &store).unwrap(), 3);
    let active = vec![src.source_id.clone()];

    // 既有索引同步结果宽高仍是 0；查询本身不打开图片文件。
    let mut page = index
        .search(&ExternalSearchQuery::default(), &active, 60, 0)
        .unwrap();
    assert_eq!(page.total, 3);
    assert_eq!(page.hits.len(), 3);
    assert!(page.hits.iter().all(|hit| hit.width == 0 && hit.height == 0));

    // 同步后删除一张；再手工加入越界相对路径、逃逸符号链接、非本地来源与已带尺寸条目。
    std::fs::remove_file(root.join("稍后缺失.png")).unwrap();
    let outside = ext.path().join("outside.png");
    std::fs::write(&outside, &good).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, root.join("逃逸.png")).unwrap();
    let base = page.hits[0].clone();
    let mut outside_hit = base.clone();
    outside_hit.rel = "../outside.png".into();
    outside_hit.name = "outside.png".into();
    let mut eagle_hit = base.clone();
    eagle_hit.kind = ExternalRepoKind::Eagle;
    eagle_hit.rel = "好图.png".into();
    let mut known_hit = base.clone();
    known_hit.rel = "已知尺寸.png".into();
    known_hit.width = 99;
    known_hit.height = 88;
    page.hits.extend([outside_hit, eagle_hit, known_hit]);
    #[cfg(unix)]
    {
        let mut symlink_hit = base.clone();
        symlink_hit.rel = "逃逸.png".into();
        symlink_hit.name = "逃逸.png".into();
        page.hits.push(symlink_hit);
    }
    let before_order: Vec<(String, ExternalRepoKind)> = page
        .hits
        .iter()
        .map(|hit| (hit.rel.clone(), hit.kind))
        .collect();

    page.fill_missing_local_dimensions();

    // 只填当前页缺失宽高：顺序、总数、既有尺寸与本地不可用项语义全部保持。
    assert_eq!(page.total, 3);
    let after_order: Vec<(String, ExternalRepoKind)> = page
        .hits
        .iter()
        .map(|hit| (hit.rel.clone(), hit.kind))
        .collect();
    assert_eq!(after_order, before_order);
    assert_eq!(
        hit_dims(&page, ExternalRepoKind::Folder, "好图.png"),
        Some((4, 3))
    );
    assert_eq!(
        hit_dims(&page, ExternalRepoKind::Folder, "坏图.png"),
        Some((0, 0))
    );
    assert_eq!(
        hit_dims(&page, ExternalRepoKind::Folder, "稍后缺失.png"),
        Some((0, 0))
    );
    assert_eq!(
        hit_dims(&page, ExternalRepoKind::Folder, "../outside.png"),
        Some((0, 0))
    );
    assert_eq!(
        hit_dims(&page, ExternalRepoKind::Eagle, "好图.png"),
        Some((0, 0))
    );
    assert_eq!(
        hit_dims(&page, ExternalRepoKind::Folder, "已知尺寸.png"),
        Some((99, 88))
    );
    #[cfg(unix)]
    assert_eq!(
        hit_dims(&page, ExternalRepoKind::Folder, "逃逸.png"),
        Some((0, 0))
    );

    // 回填只作用于当前页命中；索引同步结果、来源文件与总数语义保持原样。
    assert_eq!(std::fs::read(root.join("好图.png")).unwrap(), before_good);
    let stored = index
        .search(&ExternalSearchQuery::default(), &active, 60, 0)
        .unwrap();
    assert_eq!(stored.total, 3);
    assert!(stored.hits.iter().all(|hit| hit.width == 0 && hit.height == 0));
}
