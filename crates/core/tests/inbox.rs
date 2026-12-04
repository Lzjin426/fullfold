use std::fs;
use std::path::{Path, PathBuf};

use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder};
use rusqlite::Connection;
use fullfold_core::{Backend, Filter, ImportSource, ItemId, ItemStatus, Patch, Sort, Fullfold};

fn filter() -> Filter {
    Filter::default()
}

fn png(color: [u8; 4]) -> Vec<u8> {
    let pixels: Vec<u8> = color.iter().copied().cycle().take(3 * 3 * 4).collect();
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(&pixels, 3, 3, ExtendedColorType::Rgba8)
        .expect("编码 PNG");
    bytes
}

fn write_source(dir: &Path, name: &str, color: [u8; 4]) -> PathBuf {
    fs::create_dir_all(dir).unwrap();
    let path = dir.join(name);
    fs::write(&path, png(color)).unwrap();
    path
}

fn item_dirs(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for year in fs::read_dir(root).unwrap().flatten() {
        if !year.file_type().unwrap().is_dir() {
            continue;
        }
        let name = year.file_name();
        if !name.to_string_lossy().chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        for month in fs::read_dir(year.path()).unwrap().flatten() {
            if !month.file_type().unwrap().is_dir() {
                continue;
            }
            for item in fs::read_dir(month.path()).unwrap().flatten() {
                if item.file_name().to_string_lossy().starts_with("cap_")
                    && item.path().join("item.json").is_file()
                {
                    out.push(item.path());
                }
            }
        }
    }
    out.sort();
    out
}

fn id_by_title(backend: &Fullfold, title: &str) -> ItemId {
    backend
        .query(&filter(), Sort::TitleAsc, 0, 100)
        .unwrap()
        .items
        .into_iter()
        .find(|item| item.title == title)
        .unwrap_or_else(|| panic!("找不到标题 {title}"))
        .id
}

fn dir_of(root: &Path, id: &str) -> PathBuf {
    item_dirs(root)
        .into_iter()
        .find(|dir| read_json(dir)["id"] == serde_json::json!(id))
        .unwrap_or_else(|| panic!("找不到条目目录 {id}"))
}

fn read_json(dir: &Path) -> serde_json::Value {
    serde_json::from_slice(&fs::read(dir.join("item.json")).unwrap()).unwrap()
}

fn import_colors(backend: &Fullfold, dir: &Path) -> Vec<ItemId> {
    let colors = [
        ("a", [220, 30, 30, 255]),
        ("b", [30, 180, 30, 255]),
        ("c", [30, 30, 220, 255]),
    ];
    let paths: Vec<PathBuf> = colors
        .into_iter()
        .map(|(name, color)| write_source(dir, &format!("{name}.png"), color))
        .collect();
    let report = backend
        .import(vec![ImportSource::Paths(paths)], &mut |_| {})
        .unwrap();
    assert_eq!(report.imported, 3);
    vec![
        id_by_title(backend, "a"),
        id_by_title(backend, "b"),
        id_by_title(backend, "c"),
    ]
}

#[test]
fn old_item_json_without_status_and_v1_index_upgrade() {
    assert_eq!(ItemStatus::default(), ItemStatus::Filed);

    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let ids = import_colors(&backend, &tmp.path().join("src"));
    drop(backend);

    // a 模拟旧文件缺 status；b 模拟无法识别的值；c 保留新写入的 inbox。
    let a_dir = dir_of(&library, &ids[0]);
    let mut a_json = read_json(&a_dir);
    a_json.as_object_mut().unwrap().remove("status");
    fs::write(
        a_dir.join("item.json"),
        serde_json::to_vec_pretty(&a_json).unwrap(),
    )
    .unwrap();

    let b_dir = dir_of(&library, &ids[1]);
    let mut b_json = read_json(&b_dir);
    b_json["status"] = serde_json::json!("not-a-status");
    fs::write(
        b_dir.join("item.json"),
        serde_json::to_vec_pretty(&b_json).unwrap(),
    )
    .unwrap();

    // 把索引退化成 v1 形状：没有 status 列、schema_version=1。
    let conn = Connection::open(library.join(".fullfold/index.db")).unwrap();
    conn.execute_batch(
        "DROP INDEX IF EXISTS idx_items_status;
         ALTER TABLE items DROP COLUMN status;
         UPDATE meta SET value='1' WHERE key='schema_version';",
    )
    .unwrap();
    drop(conn);

    let backend = Fullfold::open(&library).unwrap();
    assert_eq!(backend.item(&ids[0]).unwrap().status, ItemStatus::Filed);
    assert_eq!(backend.item(&ids[1]).unwrap().status, ItemStatus::Filed);
    assert_eq!(backend.item(&ids[2]).unwrap().status, ItemStatus::Inbox);

    // 读旧文件只影响内存解释，不批量改写真相源。
    assert!(read_json(&a_dir).get("status").is_none());
    assert_eq!(read_json(&b_dir)["status"], "not-a-status");

    let counts = backend.counts().unwrap();
    assert_eq!(counts.all, 3);
    assert_eq!(counts.inbox, 1);
    assert_eq!(counts.archived, 0);
    assert_eq!(counts.trashed, 0);

    let conn = Connection::open(library.join(".fullfold/index.db")).unwrap();
    let version: String = conn
        .query_row(
            "SELECT value FROM meta WHERE key='schema_version'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(version, "4");
    let mut has_status = false;
    let mut stmt = conn.prepare("PRAGMA table_info(items)").unwrap();
    let rows = stmt.query_map([], |row| row.get::<_, String>(1)).unwrap();
    for name in rows {
        if name.unwrap() == "status" {
            has_status = true;
        }
    }
    assert!(has_status, "重建后的 items 表应有 status 列");
}

#[test]
fn import_writes_inbox_and_patch_status_single_and_batch() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let ids = import_colors(&backend, &tmp.path().join("src"));

    for id in &ids {
        assert_eq!(backend.item(id).unwrap().status, ItemStatus::Inbox);
        assert_eq!(read_json(&dir_of(&library, id))["status"], "inbox");
    }
    let counts = backend.counts().unwrap();
    assert_eq!((counts.all, counts.inbox, counts.archived), (3, 3, 0));

    let a = &ids[0];
    let b = &ids[1];
    let c = &ids[2];

    let item = backend
        .patch(
            a,
            &Patch {
                status: Some(ItemStatus::Filed),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(item.status, ItemStatus::Filed);
    assert_eq!(read_json(&dir_of(&library, a))["status"], "filed");
    assert_eq!(backend.counts().unwrap().inbox, 2);

    backend
        .patch(
            b,
            &Patch {
                status: Some(ItemStatus::Archived),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(read_json(&dir_of(&library, b))["status"], "archived");
    let counts = backend.counts().unwrap();
    assert_eq!((counts.all, counts.inbox, counts.archived), (2, 1, 1));
    assert_eq!(
        backend
            .query(&filter(), Sort::AddedDesc, 0, 10)
            .unwrap()
            .total,
        2
    );

    let inbox_filter = Filter {
        inbox: true,
        ..filter()
    };
    let archived_filter = Filter {
        archived: true,
        ..filter()
    };
    let inbox_page = backend
        .query(&inbox_filter, Sort::AddedDesc, 0, 10)
        .unwrap();
    assert_eq!(inbox_page.total, 1);
    assert_eq!(inbox_page.items[0].id, *c);
    let archived_page = backend
        .query(&archived_filter, Sort::AddedDesc, 0, 10)
        .unwrap();
    assert_eq!(archived_page.total, 1);
    assert_eq!(archived_page.items[0].id, *b);

    // archived 优先于 inbox。
    let both = Filter {
        inbox: true,
        archived: true,
        ..filter()
    };
    assert_eq!(
        backend.query(&both, Sort::AddedDesc, 0, 10).unwrap().total,
        1
    );

    backend
        .patch_many(
            &[a.clone(), c.clone()],
            &Patch {
                status: Some(ItemStatus::Archived),
                ..Default::default()
            },
        )
        .unwrap();
    let counts = backend.counts().unwrap();
    assert_eq!((counts.all, counts.inbox, counts.archived), (0, 0, 3));
    assert_eq!(read_json(&dir_of(&library, c))["status"], "archived");

    backend
        .patch_many(
            &[a.clone(), c.clone()],
            &Patch {
                status: Some(ItemStatus::Filed),
                ..Default::default()
            },
        )
        .unwrap();
    let counts = backend.counts().unwrap();
    assert_eq!((counts.all, counts.inbox, counts.archived), (2, 0, 1));
}

#[test]
fn trash_and_restore_keep_status_and_trashed_has_priority() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let ids = import_colors(&backend, &tmp.path().join("src"));
    let a = &ids[0];
    let b = &ids[1];
    backend
        .patch(
            a,
            &Patch {
                status: Some(ItemStatus::Archived),
                ..Default::default()
            },
        )
        .unwrap();
    backend.trash(&[a.clone(), b.clone()]).unwrap();

    assert_eq!(backend.item(a).unwrap().status, ItemStatus::Archived);
    assert_eq!(backend.item(b).unwrap().status, ItemStatus::Inbox);
    let counts = backend.counts().unwrap();
    assert_eq!(
        (counts.all, counts.inbox, counts.archived, counts.trashed),
        (1, 1, 0, 2),
        "回收站里的归档不再计入 archived"
    );

    let mut trashed = filter();
    trashed.trashed = true;
    assert_eq!(
        backend
            .query(&trashed, Sort::AddedDesc, 0, 10)
            .unwrap()
            .total,
        2
    );

    let mut trashed_archived = filter();
    trashed_archived.trashed = true;
    trashed_archived.archived = true;
    assert_eq!(
        backend
            .query(&trashed_archived, Sort::AddedDesc, 0, 10)
            .unwrap()
            .total,
        2,
        "trashed 优先于 archived"
    );

    let mut trashed_inbox = filter();
    trashed_inbox.trashed = true;
    trashed_inbox.inbox = true;
    assert_eq!(
        backend
            .query(&trashed_inbox, Sort::AddedDesc, 0, 10)
            .unwrap()
            .total,
        2,
        "trashed 优先于 inbox"
    );

    backend.restore(&[a.clone()]).unwrap();
    assert_eq!(backend.item(a).unwrap().status, ItemStatus::Archived);
    let counts = backend.counts().unwrap();
    assert_eq!(
        (counts.all, counts.inbox, counts.archived, counts.trashed),
        (1, 1, 1, 1)
    );
    // 归档项恢复后仍不在默认视图。
    assert_eq!(
        backend
            .query(&filter(), Sort::AddedDesc, 0, 10)
            .unwrap()
            .total,
        1
    );

    backend.restore(&[b.clone()]).unwrap();
    assert_eq!(backend.item(b).unwrap().status, ItemStatus::Inbox);
    let counts = backend.counts().unwrap();
    assert_eq!(
        (counts.all, counts.inbox, counts.archived, counts.trashed),
        (2, 2, 1, 0)
    );
    assert_eq!(
        backend
            .query(&filter(), Sort::AddedDesc, 0, 10)
            .unwrap()
            .total,
        2
    );
    assert_eq!(
        backend
            .query(
                &Filter {
                    archived: true,
                    ..filter()
                },
                Sort::AddedDesc,
                0,
                10
            )
            .unwrap()
            .total,
        1
    );
}

#[test]
fn counts_tags_and_folders_exclude_archived() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let ids = import_colors(&backend, &tmp.path().join("src"));
    let a = &ids[0];
    let b = &ids[1];
    let c = &ids[2];

    let folder = backend.create_folder("旅行", None).unwrap();
    backend
        .patch_many(
            &[b.clone(), c.clone()],
            &Patch {
                tags: Some(vec!["风景".to_string()]),
                folders: Some(vec![folder.id.clone()]),
                favorite: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
    backend
        .patch(
            a,
            &Patch {
                status: Some(ItemStatus::Archived),
                ..Default::default()
            },
        )
        .unwrap();

    let counts = backend.counts().unwrap();
    assert_eq!(counts.all, 2);
    assert_eq!(counts.inbox, 2);
    assert_eq!(counts.archived, 1);
    assert_eq!(counts.favorite, 2);
    assert_eq!(counts.uncategorized, 0, "归档项不应计入未分类");
    assert_eq!(counts.untagged, 0, "归档项不应计入未打标签");
    assert_eq!(counts.trashed, 0);

    let tags = backend.tags().unwrap();
    assert_eq!(tags.len(), 1);
    assert_eq!(tags[0].name, "风景");
    assert_eq!(tags[0].count, 2);

    let folders = backend.folders().unwrap();
    let folder = folders.iter().find(|f| f.id == folder.id).unwrap();
    assert_eq!(folder.item_count, 2);

    // 全部归档后，元数据计数归零。
    backend
        .patch_many(
            &[b.clone(), c.clone()],
            &Patch {
                status: Some(ItemStatus::Archived),
                ..Default::default()
            },
        )
        .unwrap();
    let counts = backend.counts().unwrap();
    assert_eq!(
        (counts.all, counts.inbox, counts.archived, counts.favorite),
        (0, 0, 3, 0)
    );
    assert!(backend.tags().unwrap().is_empty());
    assert_eq!(backend.folders().unwrap()[0].item_count, 0);
}
