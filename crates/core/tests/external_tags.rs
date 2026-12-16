//! 外部文件夹标签数据层隔离与边界回归（仅读外部文件，只写库内元数据）。

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use fullfold_core::external_tags::{
    ExternalTagStore, FolderImageRef, ImageTagResolution, ImageTagSnapshot, SOURCE_ID_PREFIX,
    TAG_STORE_FILE, normalize_tag_name, source_id_for_root, tag_store_path, tags_match_all,
};
use tempfile::tempdir;

fn write_image(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, bytes).unwrap();
}

fn tags_of(resolution: &ImageTagResolution) -> Option<Vec<String>> {
    resolution.visible_tags().map(|tags| tags.to_vec())
}

fn tree_snapshot(root: &Path) -> Vec<PathBuf> {
    fn visit(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            out.push(path.clone());
            if path.is_dir() {
                visit(&path, out);
            }
        }
    }
    let mut out = Vec::new();
    visit(root, &mut out);
    out.sort();
    out
}

#[test]
fn source_id_is_opaque_stable_and_normalizes_path_form() {
    let id = source_id_for_root(Path::new("C:/Users/alice/Pictures/Refs"));
    assert!(id.starts_with(SOURCE_ID_PREFIX));
    assert_eq!(id.len(), SOURCE_ID_PREFIX.len() + 32);
    assert!(!id.contains("alice"));
    assert!(!id.contains("Pictures"));

    // 词法规范化：尾斜杠、反斜杠形式得到同一标识，不需要目录在线。
    assert_eq!(
        id,
        source_id_for_root(Path::new("C:\\Users\\alice\\Pictures\\Refs\\"))
    );
    if cfg!(windows) {
        assert_eq!(
            id,
            source_id_for_root(Path::new("c:/users/ALICE/pictures/refs"))
        );
    }
    assert_ne!(id, source_id_for_root(Path::new("C:/Users/alice/Pictures/Other")));
}

#[test]
fn invalid_relative_paths_and_escapes_are_rejected() {
    let lib = tempdir().unwrap();
    let root = tempdir().unwrap();
    write_image(&root.path().join("ok.png"), b"ok");
    write_image(&root.path().join("sub/ok.png"), b"sub-ok");
    let mut store = ExternalTagStore::open(lib.path()).unwrap();

    // 相对路径分隔符归一，正常图片可打标。
    assert_eq!(
        store
            .set_image_tags(root.path(), "sub\\ok.png", &[" work ".into()])
            .unwrap(),
        vec!["work".to_string()]
    );
    assert_eq!(
        tags_of(&store.resolve_image(root.path(), "sub/ok.png")),
        Some(vec!["work".to_string()])
    );

    for bad in [
        "",
        ".",
        "..",
        "../outside.png",
        "a/../../outside.png",
        "/abs.png",
        "C:/abs.png",
        "C:\\abs.png",
        "//server/share/a.png",
        "a//b.png",
        "./a.png",
        "a/./b.png",
        "a/",
    ] {
        assert!(
            store
                .set_image_tags(root.path(), bad, &["work".into()])
                .is_err(),
            "应拒绝越界/非法相对路径：{bad}"
        );
        assert!(
            matches!(
                store.resolve_image(root.path(), bad),
                ImageTagResolution::Unavailable
            ),
            "非法路径解析必须不可用：{bad}"
        );
    }
}

#[test]
fn tags_are_normalized_and_matched_with_and_semantics_across_folders() {
    let lib = tempdir().unwrap();
    let first = tempdir().unwrap();
    let second = tempdir().unwrap();
    write_image(&first.path().join("shots/a.png"), b"first-a");
    write_image(&first.path().join("shots/sub/a.png"), b"first-sub-a");
    write_image(&second.path().join("shots/a.png"), b"second-a");
    write_image(&second.path().join("other/a.png"), b"second-other-a");

    let mut store = ExternalTagStore::open(lib.path()).unwrap();
    let work = vec!["work".to_string()];
    let travel = vec!["travel".to_string()];
    let both = vec![
        " Work ".to_string(),
        "TRAVEL".to_string(),
        "work".to_string(),
    ];
    assert_eq!(
        store
            .set_image_tags(first.path(), "shots/a.png", &both)
            .unwrap(),
        vec!["travel".to_string(), "work".to_string()]
    );
    assert_eq!(
        store
            .set_image_tags(first.path(), "shots/sub/a.png", &work)
            .unwrap(),
        vec!["work".to_string()]
    );
    assert_eq!(
        store
            .set_image_tags(second.path(), "shots/a.png", &both)
            .unwrap(),
        vec!["travel".to_string(), "work".to_string()]
    );
    assert_eq!(
        store
            .set_image_tags(second.path(), "other/a.png", &travel)
            .unwrap(),
        vec!["travel".to_string()]
    );

    // 同名文件按来源 + 相对位置各自独立，互不串标签。
    assert_eq!(
        tags_of(&store.resolve_image(first.path(), "shots/a.png")),
        Some(vec!["travel".to_string(), "work".to_string()])
    );
    assert_eq!(
        tags_of(&store.resolve_image(first.path(), "shots/sub/a.png")),
        Some(vec!["work".to_string()])
    );
    assert_eq!(
        tags_of(&store.resolve_image(second.path(), "shots/a.png")),
        Some(vec!["travel".to_string(), "work".to_string()])
    );
    assert_eq!(
        store.resolve_image(second.path(), "missing.png"),
        ImageTagResolution::Untagged
    );

    let candidates = vec![
        FolderImageRef {
            root: first.path(),
            rel: "shots/a.png",
        },
        FolderImageRef {
            root: first.path(),
            rel: "shots/sub/a.png",
        },
        FolderImageRef {
            root: second.path(),
            rel: "shots/a.png",
        },
        FolderImageRef {
            root: second.path(),
            rel: "other/a.png",
        },
    ];
    // 跨文件夹 AND：两张同名 a.png 同时命中，子目录与单标签图片不命中。
    let matched = store.find_matching(&["TRAVEL".into(), "work".into()], &candidates);
    assert_eq!(matched, vec![candidates[0], candidates[2]]);
    let matched_work = store.find_matching(&["work".into()], &candidates);
    assert_eq!(
        matched_work,
        vec![candidates[0], candidates[1], candidates[2]]
    );
    // 空标签筛选不做标签约束。
    assert_eq!(store.find_matching(&[], &candidates), candidates);

    assert!(tags_match_all(
        &["travel".into(), "work".into()],
        &["WORK".into(), "travel".into()]
    ));
    assert!(!tags_match_all(
        &["work".into()],
        &["work".into(), "travel".into()]
    ));

    // 明确的空标签 = 解除该图关联，不影响其它同名图片。
    assert_eq!(
        store
            .set_image_tags(first.path(), "shots/sub/a.png", &[])
            .unwrap(),
        Vec::<String>::new()
    );
    assert_eq!(
        store.resolve_image(first.path(), "shots/sub/a.png"),
        ImageTagResolution::Untagged
    );
    assert_eq!(
        tags_of(&store.resolve_image(first.path(), "shots/a.png")),
        Some(vec!["travel".to_string(), "work".to_string()])
    );
    assert!(store.clear_image_tags(first.path(), "shots/a.png").unwrap());
    assert!(!store.clear_image_tags(first.path(), "shots/a.png").unwrap());
}

#[test]
fn same_name_replacement_with_same_size_and_mtime_does_not_inherit_old_tags() {
    let lib = tempdir().unwrap();
    let root = tempdir().unwrap();
    let file = root.path().join("a.png");
    write_image(&file, b"AAAA");
    let before = fs::metadata(&file).unwrap();
    let original_mtime = before.modified().unwrap();

    let mut store = ExternalTagStore::open(lib.path()).unwrap();
    store
        .set_image_tags(root.path(), "a.png", &["keep".into()])
        .unwrap();
    let candidates = vec![FolderImageRef {
        root: root.path(),
        rel: "a.png",
    }];

    // 同名、同大小、同 mtime，但内容已替换：不得套用旧标签。
    write_image(&file, b"BBBB");
    fs::OpenOptions::new()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(original_mtime)
        .unwrap();
    let replaced = fs::metadata(&file).unwrap();
    assert_eq!(replaced.len(), before.len());
    assert_eq!(replaced.modified().unwrap(), original_mtime);

    // 从磁盘重新加载，确认存的是内容摘要判定而不是只比 mtime/size。
    store.reload().unwrap();
    let resolution = store.resolve_image(root.path(), "a.png");
    assert_eq!(resolution, ImageTagResolution::Replaced);
    assert_eq!(resolution.visible_tags(), None);
    assert!(store.find_matching(&["keep".into()], &candidates).is_empty());

    // 内容恢复为打标时的字节（即使 mtime 不同）记录仍可复用，说明替换未清记录。
    write_image(&file, b"AAAA");
    fs::OpenOptions::new()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(SystemTime::now())
        .unwrap();
    assert_eq!(
        tags_of(&store.resolve_image(root.path(), "a.png")),
        Some(vec!["keep".to_string()])
    );
    assert_eq!(
        store.find_matching(&["keep".into()], &candidates),
        candidates
    );
}

#[test]
fn rename_move_is_not_guessed_and_record_survives() {
    let lib = tempdir().unwrap();
    let root = tempdir().unwrap();
    write_image(&root.path().join("a.png"), b"moved-image-content");
    let mut store = ExternalTagStore::open(lib.path()).unwrap();
    store
        .set_image_tags(root.path(), "a.png", &["keep".into()])
        .unwrap();

    fs::create_dir_all(root.path().join("moved")).unwrap();
    fs::rename(root.path().join("a.png"), root.path().join("moved/b.png")).unwrap();
    assert_eq!(
        store.resolve_image(root.path(), "a.png"),
        ImageTagResolution::Missing
    );
    assert_eq!(
        store.resolve_image(root.path(), "moved/b.png"),
        ImageTagResolution::Untagged
    );
    let candidates = vec![FolderImageRef {
        root: root.path(),
        rel: "moved/b.png",
    }];
    assert!(store
        .find_matching(&["keep".into()], &candidates)
        .is_empty());

    // 改回原相对位置且内容一致时才恢复，记录未被删除。
    fs::rename(root.path().join("moved/b.png"), root.path().join("a.png")).unwrap();
    assert_eq!(
        tags_of(&store.resolve_image(root.path(), "a.png")),
        Some(vec!["keep".to_string()])
    );
}

#[test]
fn offline_disconnect_hides_tags_and_reconnect_restores_without_clearing_record() {
    let lib = tempdir().unwrap();
    let parent = tempdir().unwrap();
    let root = parent.path().join("Folder");
    write_image(&root.join("a.png"), b"offline-image");
    let mut store = ExternalTagStore::open(lib.path()).unwrap();
    store
        .set_image_tags(&root, "a.png", &["keep".into()])
        .unwrap();
    let store_path = tag_store_path(lib.path());
    let saved = fs::read(&store_path).unwrap();
    let candidates = vec![FolderImageRef {
        root: &root,
        rel: "a.png",
    }];

    // 断盘 / 目录暂时不可用：不展示旧标签、不改写记录。
    let offline = parent.path().join("Folder-offline");
    fs::rename(&root, &offline).unwrap();
    assert_eq!(
        store.resolve_image(&root, "a.png"),
        ImageTagResolution::Unavailable
    );
    assert!(store
        .find_matching(&["keep".into()], &candidates)
        .is_empty());
    assert_eq!(
        fs::read(&store_path).unwrap(),
        saved,
        "离线核对不得改写或清空记录"
    );

    // 重连（同路径同内容）：来源标识稳定，标签恢复。
    fs::rename(&offline, &root).unwrap();
    assert_eq!(
        tags_of(&store.resolve_image(&root, "a.png")),
        Some(vec!["keep".to_string()])
    );
    assert_eq!(
        store.find_matching(&["keep".into()], &candidates),
        candidates
    );

    // 文件暂时缺失（删除/移动后）：隐藏但不丢记录，放回同内容后恢复。
    let backup = parent.path().join("a-backup.png");
    fs::rename(root.join("a.png"), &backup).unwrap();
    assert_eq!(
        store.resolve_image(&root, "a.png"),
        ImageTagResolution::Missing
    );
    assert_eq!(fs::read(&store_path).unwrap(), saved);
    fs::rename(&backup, root.join("a.png")).unwrap();
    assert_eq!(
        tags_of(&store.resolve_image(&root, "a.png")),
        Some(vec!["keep".to_string()])
    );
}

#[test]
fn untagged_images_are_not_read_or_opened() {
    let lib = tempdir().unwrap();
    let root = tempdir().unwrap();
    let store = ExternalTagStore::open(lib.path()).unwrap();
    // 未打标：即使文件不存在也直接 Untagged，证明解析不触碰文件。
    assert_eq!(
        store.resolve_image(root.path(), "missing.png"),
        ImageTagResolution::Untagged
    );
    let candidates = vec![FolderImageRef {
        root: root.path(),
        rel: "missing.png",
    }];
    assert!(store
        .find_matching(&["keep".into()], &candidates)
        .is_empty());
    assert_eq!(store.find_matching(&[], &candidates), candidates);
}

#[test]
fn external_files_stay_byte_identical_and_store_hides_absolute_paths() {
    let lib = tempdir().unwrap();
    let root = tempdir().unwrap();
    let folder = root.path().join("Projects/Refs");
    let file = folder.join("shot.png");
    write_image(&file, b"unchanged-external-bytes");
    let before_meta = fs::metadata(&file).unwrap();
    let before_mtime = before_meta.modified().unwrap();
    let before_tree = tree_snapshot(root.path());

    let mut store = ExternalTagStore::open(lib.path()).unwrap();
    store
        .set_image_tags(&folder, "shot.png", &["keep".into()])
        .unwrap();
    let _ = store.resolve_image(&folder, "shot.png");
    let _ = store.find_matching(
        &["keep".into()],
        &[FolderImageRef {
            root: &folder,
            rel: "shot.png",
        }],
    );

    let after_meta = fs::metadata(&file).unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"unchanged-external-bytes");
    assert_eq!(after_meta.len(), before_meta.len());
    assert_eq!(after_meta.modified().unwrap(), before_mtime);
    assert_eq!(tree_snapshot(root.path()), before_tree);

    // 元数据只落在当前库 `.fullfold` 下，不含外部绝对路径或目录名。
    let store_file = tag_store_path(lib.path());
    assert!(store_file.ends_with(format!(".fullfold{TAG_STORE_FILE}")) || store_file.ends_with(".fullfold\\external-tags.json"));
    let raw = fs::read_to_string(&store_file).unwrap();
    assert!(!raw.contains(&folder.to_string_lossy().to_string()));
    assert!(!raw.contains("Projects"));
    assert!(!raw.contains("Refs"));
    assert!(raw.contains(SOURCE_ID_PREFIX));

    // 原子写入后目录内只剩目标文件，没有残留临时文件。
    let entries: Vec<_> = fs::read_dir(store_file.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(entries.len(), 1);
}

#[test]
fn store_is_isolated_per_library_and_supports_legacy_meta_dir() {
    let lib_a = tempdir().unwrap();
    let lib_b = tempdir().unwrap();
    let root = tempdir().unwrap();
    write_image(&root.path().join("a.png"), b"shared-folder-image");

    let mut store_a = ExternalTagStore::open(lib_a.path()).unwrap();
    store_a
        .set_image_tags(root.path(), "a.png", &["keep".into()])
        .unwrap();

    // 另一个库看不到这批标签，也不会生成元数据文件。
    let store_b = ExternalTagStore::open(lib_b.path()).unwrap();
    assert_eq!(
        store_b.resolve_image(root.path(), "a.png"),
        ImageTagResolution::Untagged
    );
    assert!(!tag_store_path(lib_b.path()).exists());

    // 重新打开库 A 仍能按需核对得到标签。
    let reopened_a = ExternalTagStore::open(lib_a.path()).unwrap();
    assert_eq!(
        tags_of(&reopened_a.resolve_image(root.path(), "a.png")),
        Some(vec!["keep".to_string()])
    );

    // 旧库已有 `.tuxia`：沿用现有 meta_dir 迁移规则，不另建 `.fullfold`。
    let legacy = tempdir().unwrap();
    fs::create_dir_all(legacy.path().join(".tuxia")).unwrap();
    let legacy_path = tag_store_path(legacy.path());
    assert!(legacy_path.starts_with(legacy.path().join(".tuxia")));
    let mut legacy_store = ExternalTagStore::open(legacy.path()).unwrap();
    legacy_store
        .set_image_tags(root.path(), "a.png", &["legacy".into()])
        .unwrap();
    assert!(legacy_path.is_file());
    assert!(!legacy.path().join(".fullfold").exists());
}

#[test]
fn corrupt_or_future_store_is_reported_without_rewriting() {
    let lib = tempdir().unwrap();
    let path = tag_store_path(lib.path());
    fs::create_dir_all(path.parent().unwrap()).unwrap();

    let broken = b"{not-json";
    fs::write(&path, broken).unwrap();
    assert!(ExternalTagStore::open(lib.path()).is_err());
    assert_eq!(fs::read(&path).unwrap(), broken);

    let future = br#"{"schema_version":99,"sources":{}}"#;
    fs::write(&path, future).unwrap();
    assert!(ExternalTagStore::open(lib.path()).is_err());
    assert_eq!(fs::read(&path).unwrap(), future);
}

#[cfg(unix)]
#[test]
fn symlink_escape_is_rejected_and_outside_file_untouched() {
    use std::os::unix::fs::symlink;

    let lib = tempdir().unwrap();
    let root = tempdir().unwrap();
    let outside = tempdir().unwrap();
    let outside_file = outside.path().join("secret.png");
    write_image(&outside_file, b"outside-secret");
    write_image(&root.path().join("inside.png"), b"inside");
    symlink(&outside_file, root.path().join("link.png")).unwrap();
    symlink(outside.path(), root.path().join("escape")).unwrap();
    symlink(root.path().join("inside.png"), root.path().join("inner-link.png")).unwrap();

    let mut store = ExternalTagStore::open(lib.path()).unwrap();
    assert!(store
        .set_image_tags(root.path(), "link.png", &["x".into()])
        .is_err());
    assert!(store
        .set_image_tags(root.path(), "escape/secret.png", &["x".into()])
        .is_err());
    assert!(store
        .set_image_tags(root.path(), "inner-link.png", &["x".into()])
        .is_err());
    assert_eq!(fs::read(&outside_file).unwrap(), b"outside-secret");
}

#[cfg(unix)]
#[test]
fn unreadable_tagged_file_hides_tags_and_keeps_record() {
    use std::os::unix::fs::PermissionsExt;

    let lib = tempdir().unwrap();
    let root = tempdir().unwrap();
    let file = root.path().join("a.png");
    write_image(&file, b"permission-image");
    let mut store = ExternalTagStore::open(lib.path()).unwrap();
    store
        .set_image_tags(root.path(), "a.png", &["keep".into()])
        .unwrap();

    fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();
    assert_eq!(
        store.resolve_image(root.path(), "a.png"),
        ImageTagResolution::Unavailable
    );
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(
        tags_of(&store.resolve_image(root.path(), "a.png")),
        Some(vec!["keep".to_string()])
    );
}

#[test]
fn verified_write_rejects_changed_content_and_keeps_old_record() {
    let lib = tempdir().unwrap();
    let root = tempdir().unwrap();
    let file = root.path().join("a.png");
    write_image(&file, b"original");
    let mut store = ExternalTagStore::open(lib.path()).unwrap();
    store
        .set_image_tags(root.path(), "a.png", &["keep".into()])
        .unwrap();
    let snapshot = store.resolve_snapshot(root.path(), "a.png");
    let ImageTagSnapshot::Verified(verified) = snapshot else {
        panic!("应核对通过：{snapshot:?}");
    };
    assert_eq!(verified.tags, vec!["keep".to_string()]);
    let raw_before = fs::read(tag_store_path(lib.path())).unwrap();

    // 内容替换后，用旧摘要写入必须被拒绝，旧记录字节不变，新内容不继承旧标签。
    write_image(&file, b"replaced");
    let err = store
        .set_image_tags_verified(root.path(), "a.png", &verified.sha256, &["new".into()])
        .unwrap_err();
    assert!(err.to_string().contains("原图内容已变化"));
    assert_eq!(fs::read(tag_store_path(lib.path())).unwrap(), raw_before);
    assert_eq!(
        store.resolve_image(root.path(), "a.png"),
        ImageTagResolution::Replaced
    );

    // 重新核对新内容后可显式覆盖，且不夹带旧标签。
    let ImageTagSnapshot::Replaced { sha256 } = store.resolve_snapshot(root.path(), "a.png") else {
        panic!("应识别为已替换");
    };
    let written = store
        .set_image_tags_verified(root.path(), "a.png", &sha256, &["new".into()])
        .unwrap();
    assert_eq!(written.tags, vec!["new".to_string()]);
    assert_eq!(written.sha256, sha256);
    assert_eq!(
        tags_of(&store.resolve_image(root.path(), "a.png")),
        Some(vec!["new".to_string()])
    );

    // 使用当前摘要移除单图标签；再次移除为空操作。
    let cleared = store
        .set_image_tags_verified(root.path(), "a.png", &sha256, &[])
        .unwrap();
    assert!(cleared.tags.is_empty());
    assert_eq!(cleared.sha256, sha256);
    assert_eq!(
        store.resolve_image(root.path(), "a.png"),
        ImageTagResolution::Untagged
    );
    let cleared = store
        .set_image_tags_verified(root.path(), "a.png", &sha256, &[])
        .unwrap();
    assert!(cleared.tags.is_empty());
    assert_eq!(cleared.sha256, sha256);
}

#[test]
fn remove_tag_from_all_cleans_only_that_tag_and_keeps_other_records() {
    let lib = tempdir().unwrap();
    let root = tempdir().unwrap();
    write_image(&root.path().join("a.png"), b"a");
    write_image(&root.path().join("b.png"), b"b");
    let mut store = ExternalTagStore::open(lib.path()).unwrap();
    store
        .set_image_tags(root.path(), "a.png", &["work".into(), "travel".into()])
        .unwrap();
    store
        .set_image_tags(root.path(), "b.png", &["travel".into()])
        .unwrap();
    assert_eq!(
        normalize_tag_name("  #Work "),
        Some("work".to_string())
    );

    // 全局删除 work：a 保留 travel，b 不受影响；再次清理无变更。
    assert_eq!(store.remove_tag_from_all("#WORK").unwrap(), 1);
    assert_eq!(
        tags_of(&store.resolve_image(root.path(), "a.png")),
        Some(vec!["travel".to_string()])
    );
    assert_eq!(
        tags_of(&store.resolve_image(root.path(), "b.png")),
        Some(vec!["travel".to_string()])
    );
    assert_eq!(store.remove_tag_from_all("work").unwrap(), 0);

    // 删除 travel 会清掉两条记录（仅剩空标签，不再保留记录，避免同名重建回挂）。
    assert_eq!(store.remove_tag_from_all("travel").unwrap(), 2);
    assert_eq!(
        store.resolve_image(root.path(), "a.png"),
        ImageTagResolution::Untagged
    );
    let raw = fs::read_to_string(tag_store_path(lib.path())).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(parsed["sources"], serde_json::json!({}));

    // 重建同名标签后的新关联从干净状态开始。
    let mut reopened = ExternalTagStore::open(lib.path()).unwrap();
    reopened
        .set_image_tags(root.path(), "a.png", &["travel".into()])
        .unwrap();
    assert_eq!(
        tags_of(&reopened.resolve_image(root.path(), "a.png")),
        Some(vec!["travel".to_string()])
    );
    assert_eq!(
        reopened.resolve_image(root.path(), "b.png"),
        ImageTagResolution::Untagged
    );
}

#[test]
fn cross_folder_tag_search_uses_allowed_tagged_records_and_same_rel_stays_distinct() {
    let lib = tempdir().unwrap();
    let first = tempdir().unwrap();
    let second = tempdir().unwrap();
    let unmounted = tempdir().unwrap();
    write_image(&first.path().join("shots/a.png"), b"first-a");
    write_image(&first.path().join("other/b.png"), b"first-b");
    write_image(&second.path().join("shots/a.png"), b"second-a");
    write_image(&second.path().join("shots/c.png"), b"second-c");
    write_image(&unmounted.path().join("shots/a.png"), b"unmounted-a");

    let mut store = ExternalTagStore::open(lib.path()).unwrap();
    store
        .set_image_tags(first.path(), "shots/a.png", &["work".into(), "travel".into()])
        .unwrap();
    store
        .set_image_tags(first.path(), "other/b.png", &["work".into()])
        .unwrap();
    store
        .set_image_tags(second.path(), "shots/a.png", &["travel".into(), "work".into()])
        .unwrap();
    store
        .set_image_tags(second.path(), "shots/c.png", &["travel".into()])
        .unwrap();
    store
        .set_image_tags(unmounted.path(), "shots/a.png", &["work".into(), "travel".into()])
        .unwrap();
    // 标记为已打标但内容被替换：筛选不得返回旧标签。
    write_image(&first.path().join("other/b.png"), b"replaced-b");

    let first_id = source_id_for_root(first.path());
    let second_id = source_id_for_root(second.path());
    let sources = [(&first_id[..], first.path()), (&second_id[..], second.path())];

    // AND：同名不同根都命中，各自按来源+相对路径区分；未挂载/未授权来源与替换内容不出现。
    let both = store.find_matching_in_sources(&["WORK".into(), "travel".into()], &sources);
    assert_eq!(both.len(), 2);
    assert_eq!(
        (&both[0].source_id[..], &both[0].rel[..], &both[0].name[..], both[0].bytes),
        (&first_id[..], "shots/a.png", "a.png", 7)
    );
    assert_eq!(
        (&both[1].source_id[..], &both[1].rel[..]),
        (&second_id[..], "shots/a.png")
    );
    assert_ne!(both[0].source_id, both[1].source_id);
    let single = store.find_matching_in_sources(&["work".into()], &sources);
    assert_eq!(single.len(), 2, "替换内容的记录不得返回，只剩两张 a.png");
    assert!(single.iter().all(|hit| hit.rel == "shots/a.png"));

    // 只给第一个来源时绝不返回第二个来源的同名图片。
    let only_first = store.find_matching_in_sources(&["work".into()], &[(&first_id[..], first.path())]);
    assert_eq!(only_first.len(), 1);
    assert_eq!(only_first[0].source_id, first_id);

    // 无匹配标签：返回空结果而不是回落成全部记录。
    assert!(store
        .find_matching_in_sources(&["missing-tag".into()], &sources)
        .is_empty());

    // 空所选标签不做标签约束，但仍只返回已授权来源内已打标且核对通过的记录。
    let all = store.find_matching_in_sources(&[], &sources);
    assert_eq!(all.len(), 3);
    assert!(all.iter().all(|hit| hit.rel != "other/b.png"));

    // 外部文件保持只读不变。
    assert_eq!(fs::read(first.path().join("shots/a.png")).unwrap(), b"first-a");
    assert_eq!(fs::read(second.path().join("shots/a.png")).unwrap(), b"second-a");
}
