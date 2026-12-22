//! 自定义文件夹 / 标签图标与 `tag_styles` 存储预留契约回归。

use std::collections::BTreeMap;
use std::fs;

use fullfold_core::{
    Backend, CoreError, Fullfold, IconKind, IconSpec, ScopeFilter, TagStyleRecord,
    merge_tag_styles, migrate_tag_styles,
};

fn spec(kind: IconKind, value: &str) -> IconSpec {
    IconSpec {
        kind,
        value: value.to_string(),
    }
}

fn folder_of(backend: &Fullfold, id: &str) -> fullfold_core::Folder {
    backend
        .folders()
        .unwrap()
        .into_iter()
        .find(|folder| folder.id == id)
        .unwrap_or_else(|| panic!("找不到文件夹 {id}"))
}

fn tag_of(backend: &Fullfold, name: &str) -> Option<fullfold_core::TagCount> {
    backend
        .tags()
        .unwrap()
        .into_iter()
        .find(|tag| tag.name == name)
}

#[test]
fn folder_icon_and_color_persist_and_reset_to_default() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let folder = backend.create_folder("灵感", None).unwrap();
    assert_eq!(folder.icon, None, "新文件夹默认无自定义图标");
    assert_eq!(folder.color, None);

    let updated = backend
        .set_folder_style(
            &folder.id,
            Some(&spec(IconKind::Line, "sparkle")),
            Some("#3b82f6"),
        )
        .unwrap();
    assert_eq!(updated.icon, Some(spec(IconKind::Line, "sparkle")));
    assert_eq!(updated.color.as_deref(), Some("#3B82F6"));

    let emoji = backend
        .set_folder_style(&folder.id, Some(&spec(IconKind::Emoji, "🎬")), None)
        .unwrap();
    assert_eq!(emoji.icon, Some(spec(IconKind::Emoji, "🎬")));
    assert_eq!(emoji.color, None);

    drop(backend);
    let reopened = Fullfold::open(&library).unwrap();
    let stored = folder_of(&reopened, &folder.id);
    assert_eq!(stored.icon, Some(spec(IconKind::Emoji, "🎬")));
    assert_eq!(stored.color, None);

    // 恢复默认：图标与颜色都清空并落盘。
    reopened.set_folder_style(&folder.id, None, None).unwrap();
    let reset = folder_of(&reopened, &folder.id);
    assert_eq!(reset.icon, None);
    assert_eq!(reset.color, None);
    drop(reopened);
    let raw = fs::read_to_string(library.join(".fullfold/library.json")).unwrap();
    assert!(!raw.contains("🎬"), "恢复默认后不写回旧图标");

    // 旧版 library.json 没有 icon/updated_at/deleted_at 字段仍可读。
    let path = library.join(".fullfold/library.json");
    let mut json: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for record in json["folders"].as_array_mut().unwrap() {
        let obj = record.as_object_mut().unwrap();
        obj.remove("icon");
        obj.remove("updated_at");
        obj.remove("deleted_at");
        obj.insert("legacy_extra".into(), serde_json::json!("keep"));
    }
    fs::write(&path, serde_json::to_vec_pretty(&json).unwrap()).unwrap();
    let reopened = Fullfold::open(&library).unwrap();
    assert_eq!(folder_of(&reopened, &folder.id).icon, None);
    // 未知字段仍保留在 extra 中，写回时不丢。
    reopened
        .set_folder_style(&folder.id, Some(&spec(IconKind::Line, "star")), None)
        .unwrap();
    drop(reopened);
    let raw: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(raw["folders"][0]["legacy_extra"], "keep");
    assert_eq!(
        raw["folders"][0]["icon"],
        serde_json::json!({"kind": "line", "value": "star"})
    );
}

#[test]
fn invalid_folder_icons_are_rejected_without_touching_disk() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let folder = backend.create_folder("灵感", None).unwrap();
    backend
        .set_folder_style(&folder.id, Some(&spec(IconKind::Line, "star")), Some("#123456"))
        .unwrap();
    for bad in [
        spec(IconKind::Line, "hash"),
        spec(IconKind::Line, "../etc/passwd"),
        spec(IconKind::Line, ""),
        spec(IconKind::Emoji, "abc"),
        spec(IconKind::Emoji, "😀😀"),
        spec(IconKind::Emoji, "/tmp/icon.png"),
        spec(IconKind::Emoji, "data:image/png;base64,AAAA"),
    ] {
        let err = backend.set_folder_style(&folder.id, Some(&bad), None).unwrap_err();
        assert!(
            matches!(err, CoreError::Unsupported(_)),
            "{bad:?} 应被拒绝，实际：{err}"
        );
    }
    assert_eq!(
        folder_of(&backend, &folder.id).icon,
        Some(spec(IconKind::Line, "star")),
        "非法输入不能改掉已有图标"
    );
    assert_eq!(
        folder_of(&backend, &folder.id).color.as_deref(),
        Some("#123456")
    );
    let missing = "fld_missing".to_string();
    assert!(matches!(
        backend.set_folder_style(&missing, Some(&spec(IconKind::Line, "star")), None),
        Err(CoreError::NotFound(_))
    ));
}

#[test]
fn tag_style_persists_with_reserved_sync_fields_and_tombstone() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    backend.create_tag("设计", ScopeFilter::Gallery).unwrap();
    backend
        .set_tag_style(
            "设计",
            ScopeFilter::Gallery,
            Some(&spec(IconKind::Line, "pen")),
            Some("#8b5cf6"),
        )
        .unwrap();
    let tag = tag_of(&backend, "设计").unwrap();
    assert_eq!(tag.icon, Some(spec(IconKind::Line, "pen")));
    assert_eq!(tag.color.as_deref(), Some("#8B5CF6"));

    // 组合 Emoji 与自定义 Emoji 同样可存。
    backend
        .set_tag_style(
            "设计",
            ScopeFilter::Gallery,
            Some(&spec(IconKind::Emoji, "👨‍👩‍👧")),
            None,
        )
        .unwrap();
    let tag = tag_of(&backend, "设计").unwrap();
    assert_eq!(tag.icon, Some(spec(IconKind::Emoji, "👨‍👩‍👧")));
    assert_eq!(tag.color, None);

    let path = library.join(".fullfold/library.json");
    let raw: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let record = &raw["tag_styles"]["设计"];
    assert!(
        record["id"]
            .as_str()
            .is_some_and(|id| id.starts_with("tag_") && id.len() == 30),
        "应预留 tag_<ULID> 稳定 ID：{record}"
    );
    assert!(record["updated_at"].as_i64().is_some());
    assert_eq!(
        record["icon"],
        serde_json::json!({"kind": "emoji", "value": "👨‍👩‍👧"})
    );
    assert!(
        record.get("deleted_at").is_none() || record["deleted_at"].is_null(),
        "有效样式不应带墓碑"
    );

    // 重开持久化保留。
    drop(backend);
    let reopened = Fullfold::open(&library).unwrap();
    assert_eq!(
        tag_of(&reopened, "设计").unwrap().icon,
        Some(spec(IconKind::Emoji, "👨‍👩‍👧"))
    );

    // 恢复默认清空图标与颜色，但记录仍保留。
    reopened
        .set_tag_style("设计", ScopeFilter::Gallery, None, None)
        .unwrap();
    let tag = tag_of(&reopened, "设计").unwrap();
    assert_eq!(tag.icon, None);
    assert_eq!(tag.color, None);

    // 删除标签保留墓碑而不物理丢记录。
    reopened
        .set_tag_style(
            "设计",
            ScopeFilter::Gallery,
            Some(&spec(IconKind::Line, "heart")),
            None,
        )
        .unwrap();
    reopened.delete_tag("设计", ScopeFilter::Gallery).unwrap();
    assert!(tag_of(&reopened, "设计").is_none(), "删除后标签不再出现");
    drop(reopened);
    let raw: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let record = &raw["tag_styles"]["设计"];
    assert!(record["deleted_at"].as_i64().is_some(), "删除必须留墓碑：{record}");
    assert!(record["updated_at"].as_i64().is_some());
}

#[test]
fn invalid_tag_icons_and_colors_are_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(&tmp.path().join("library")).unwrap();
    backend.create_tag("待读", ScopeFilter::Gallery).unwrap();
    backend
        .set_tag_style(
            "待读",
            ScopeFilter::Gallery,
            Some(&spec(IconKind::Line, "book")),
            Some("#10b981"),
        )
        .unwrap();
    for bad in [
        spec(IconKind::Line, "not-an-icon"),
        spec(IconKind::Emoji, "x"),
        spec(IconKind::Emoji, "📚📚"),
    ] {
        assert!(matches!(
            backend.set_tag_style("待读", ScopeFilter::Gallery, Some(&bad), None),
            Err(CoreError::Unsupported(_))
        ));
    }
    assert!(matches!(
        backend.set_tag_style("待读", ScopeFilter::Gallery, None, Some("green")),
        Err(CoreError::Unsupported(_))
    ));
    let tag = tag_of(&backend, "待读").unwrap();
    assert_eq!(tag.icon, Some(spec(IconKind::Line, "book")));
    assert_eq!(tag.color.as_deref(), Some("#10B981"));
}

#[test]
fn legacy_library_without_tag_styles_reads_and_tag_style_round_trips() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    backend.create_tag("旧标签", ScopeFilter::Gallery).unwrap();
    drop(backend);
    let path = library.join(".fullfold/library.json");
    let mut json: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    json.as_object_mut().unwrap().remove("tag_styles");
    fs::write(&path, serde_json::to_vec_pretty(&json).unwrap()).unwrap();
    let reopened = Fullfold::open(&library).unwrap();
    let tag = tag_of(&reopened, "旧标签").unwrap();
    assert_eq!(tag.icon, None);
    assert_eq!(tag.color, None);
    reopened
        .set_tag_style(
            "旧标签",
            ScopeFilter::Gallery,
            Some(&spec(IconKind::Line, "tag")),
            None,
        )
        .unwrap();
    drop(reopened);
    let reopened = Fullfold::open(&library).unwrap();
    assert_eq!(
        tag_of(&reopened, "旧标签").unwrap().icon,
        Some(spec(IconKind::Line, "tag"))
    );
}

fn record(icon: Option<IconSpec>, color: Option<&str>, updated_at: i64, deleted_at: Option<i64>) -> TagStyleRecord {
    TagStyleRecord {
        id: Some("tag_test".into()),
        icon,
        color: color.map(str::to_string),
        updated_at: Some(updated_at),
        deleted_at,
        extra: Default::default(),
    }
}

#[test]
fn tag_style_merge_and_migration_are_pure_and_keep_tombstones() {
    let mut local = BTreeMap::new();
    local.insert("a".to_string(), record(Some(spec(IconKind::Line, "star")), None, 100, None));
    local.insert("gone".to_string(), record(None, None, 50, None));
    let mut remote = BTreeMap::new();
    remote.insert("#a".to_string(), record(Some(spec(IconKind::Emoji, "⭐")), Some("#f59e0b"), 200, None));
    remote.insert("gone".to_string(), record(None, None, 300, Some(300)));
    remote.insert("b".to_string(), record(Some(spec(IconKind::Line, "heart")), None, 10, None));

    let merged = merge_tag_styles(&local, &remote);
    assert_eq!(merged["a"].icon, Some(spec(IconKind::Emoji, "⭐")));
    assert_eq!(merged["a"].color.as_deref(), Some("#F59E0B"));
    assert_eq!(merged["gone"].deleted_at, Some(300));
    assert!(merged.contains_key("gone"), "墓碑不得被物理丢弃");
    assert_eq!(merged["b"].icon, Some(spec(IconKind::Line, "heart")));
    assert_eq!(merged, merge_tag_styles(&remote, &local), "合并必须可交换");

    let mut dirty = BTreeMap::new();
    dirty.insert("# 设计 ".to_string(), record(Some(spec(IconKind::Line, "bogus")), Some("red"), 1, None));
    dirty.insert("墓碑".to_string(), record(None, None, 2, Some(2)));
    let migrated = migrate_tag_styles(&dirty);
    assert_eq!(migrated["设计"].icon, None);
    assert_eq!(migrated["设计"].color, None);
    assert_eq!(migrated["墓碑"].deleted_at, Some(2));
}
