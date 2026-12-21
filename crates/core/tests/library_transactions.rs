use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::Barrier;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use fullfold_core::{Backend, CoreError, Fullfold, ScopeFilter, meta_dir, staging_dir};
use serde_json::{Value, json};
use tempfile::tempdir;

fn metadata(root: &Path) -> PathBuf {
    meta_dir(root).join("library.json")
}

fn read_metadata(root: &Path) -> Value {
    serde_json::from_slice(&fs::read(metadata(root)).unwrap()).unwrap()
}

#[test]
fn independent_instances_replay_disjoint_folder_and_tag_edits() {
    let root = tempdir().unwrap();
    let first = Fullfold::open(root.path()).unwrap();
    let second = Fullfold::open(root.path()).unwrap();
    let first_folder = first.create_folder("First", None).unwrap();
    let second_folder = second.create_folder("Second", None).unwrap();
    first
        .rename_folder(&first_folder.id, "First renamed")
        .unwrap();
    second
        .rename_folder(&second_folder.id, "Second renamed")
        .unwrap();
    first
        .create_tag("gallery-tag", ScopeFilter::Gallery)
        .unwrap();
    second.create_tag("clip-tag", ScopeFilter::Clips).unwrap();
    first
        .set_folder_color(&first_folder.id, Some("#123456"))
        .unwrap();

    let disk = Fullfold::open_read_only(root.path()).unwrap();
    let folder_fields = |backend: &Fullfold| {
        backend
            .folders()
            .unwrap()
            .into_iter()
            .map(|folder| {
                (
                    folder.id,
                    folder.name,
                    folder.parent,
                    folder.color,
                    folder.item_count,
                )
            })
            .collect::<Vec<_>>()
    };
    let tag_fields = |backend: &Fullfold| {
        backend
            .tags()
            .unwrap()
            .into_iter()
            .map(|tag| (tag.name, tag.count))
            .collect::<Vec<_>>()
    };
    assert_eq!(folder_fields(&first), folder_fields(&disk));
    assert_eq!(tag_fields(&first), tag_fields(&disk));
    let raw = read_metadata(root.path());
    assert_eq!(raw["revision"], 7);
    assert_eq!(raw["folders"][0]["name"], "First renamed");
    assert_eq!(raw["folders"][0]["color"], "#123456");
    assert_eq!(raw["folders"][1]["name"], "Second renamed");
    assert_eq!(raw["clip_tags"], json!(["clip-tag"]));
    assert_eq!(raw["gallery_tags"], json!(["gallery-tag"]));
}

#[test]
fn conflicting_folder_edits_leave_disk_intact_and_refresh_for_retry() {
    let root = tempdir().unwrap();
    let first = Fullfold::open(root.path()).unwrap();
    let folder = first.create_folder("Original", None).unwrap();
    let second = Fullfold::open(root.path()).unwrap();
    first.rename_folder(&folder.id, "First edit").unwrap();
    let before = fs::read(metadata(root.path())).unwrap();
    let result = second.rename_folder(&folder.id, "Stale edit");
    assert!(matches!(result, Err(CoreError::Locked(message)) if message.contains("同一字段")));
    assert_eq!(fs::read(metadata(root.path())).unwrap(), before);
    assert_eq!(second.folders().unwrap()[0].name, "First edit");

    second.rename_folder(&folder.id, "Revised edit").unwrap();
    second.create_folder("New child", Some(&folder.id)).unwrap();
    let before = fs::read(metadata(root.path())).unwrap();
    let result = first.delete_folder(&folder.id);
    assert!(matches!(result, Err(CoreError::Locked(message)) if message.contains("子树")));
    assert_eq!(fs::read(metadata(root.path())).unwrap(), before);
}

#[test]
fn saved_tag_conflicts_are_scoped_and_idempotent_edits_do_not_commit() {
    let root = tempdir().unwrap();
    let first = Fullfold::open(root.path()).unwrap();
    let stale = Fullfold::open(root.path()).unwrap();
    first.create_tag("shared", ScopeFilter::Clips).unwrap();
    let result = stale.delete_tag("shared", ScopeFilter::Clips);
    assert!(matches!(result, Err(CoreError::Locked(message)) if message.contains("标签")));
    stale.create_tag("shared", ScopeFilter::Clips).unwrap();
    assert_eq!(read_metadata(root.path())["revision"], 1);
    stale.create_tag("shared", ScopeFilter::Gallery).unwrap();
    stale.delete_tag("shared", ScopeFilter::Clips).unwrap();
    let disk = read_metadata(root.path());
    assert_eq!(disk["revision"], 3);
    assert_eq!(disk["gallery_tags"], json!(["shared"]));
    assert_eq!(disk["clip_tags"], json!([]));
}

#[test]
fn transactions_preserve_unknown_fields_and_report_existing_schema_errors() {
    let root = tempdir().unwrap();
    let backend = Fullfold::open(root.path()).unwrap();
    let folder = backend.create_folder("Folder", None).unwrap();
    drop(backend);
    let path = metadata(root.path());
    let mut legacy = read_metadata(root.path());
    legacy.as_object_mut().unwrap().remove("revision");
    legacy["future_option"] = json!({"enabled": true});
    legacy["folders"][0]["future_style"] = json!(["test"]);
    legacy["folders"][0]["parent"] = json!("missing-folder");
    fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();
    let backend = Fullfold::open(root.path()).unwrap();
    backend.rename_folder(&folder.id, "Repaired").unwrap();
    let mut disk = read_metadata(root.path());
    assert_eq!(disk["revision"], 1);
    assert_eq!(disk["future_option"], legacy["future_option"]);
    assert_eq!(
        disk["folders"][0]["future_style"],
        legacy["folders"][0]["future_style"]
    );
    assert_eq!(disk["folders"][0]["parent"], Value::Null);

    fs::write(&path, b"{broken").unwrap();
    assert!(matches!(
        backend.create_folder("Rejected", None),
        Err(CoreError::Corrupt(_))
    ));
    assert!(matches!(
        Fullfold::open_read_only(root.path()),
        Err(CoreError::Corrupt(_))
    ));
    assert_eq!(fs::read(&path).unwrap(), b"{broken");

    disk["schema_version"] = json!(u32::MAX);
    let future = serde_json::to_vec(&disk).unwrap();
    fs::write(&path, &future).unwrap();
    assert!(matches!(
        backend.create_folder("Rejected", None),
        Err(CoreError::Unsupported(_))
    ));
    assert!(matches!(
        Fullfold::open(root.path()),
        Err(CoreError::Unsupported(_))
    ));
    assert_eq!(fs::read(&path).unwrap(), future);

    disk["schema_version"] = legacy["schema_version"].clone();
    disk["revision"] = json!(0);
    fs::write(&path, serde_json::to_vec(&disk).unwrap()).unwrap();
    assert!(matches!(
        backend.create_folder("Rejected", None),
        Err(CoreError::Locked(_))
    ));
    assert_eq!(read_metadata(root.path()), disk);
}

#[test]
fn simultaneous_initialization_and_writes_publish_complete_json() {
    let root = tempdir().unwrap();
    let path = root.path();
    let start = Barrier::new(3);
    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let run = |label| {
            start.wait();
            let backend = Fullfold::open_named(path, Some(label)).unwrap();
            for i in 0..12 {
                backend
                    .create_folder(&format!("{label}-{i}"), None)
                    .unwrap();
            }
            backend.info().id
        };
        let first = scope.spawn(move || run("first"));
        let second = scope.spawn(move || run("second"));
        let reader = scope.spawn(|| {
            start.wait();
            let mut revision = 0;
            while !done.load(Ordering::Acquire) {
                match fs::read(metadata(path)) {
                    Ok(bytes) => {
                        let disk: Value = serde_json::from_slice(&bytes).unwrap();
                        let current = disk["revision"].as_u64().unwrap();
                        assert!(current >= revision);
                        assert_eq!(disk["folders"].as_array().unwrap().len() as u64, current);
                        revision = current;
                    }
                    Err(error) if revision == 0 && error.kind() == std::io::ErrorKind::NotFound => {
                    }
                    Err(error) => panic!("{error}"),
                }
                std::thread::yield_now();
            }
        });
        let first = first.join();
        let second = second.join();
        done.store(true, Ordering::Release);
        reader.join().unwrap();
        assert_eq!(first.unwrap(), second.unwrap());
    });
    assert_eq!(read_metadata(path)["revision"], 24);
}

#[test]
fn read_only_preserves_staging_and_maintenance_requires_evidence() {
    let root = tempdir().unwrap();
    let path = root.path();
    drop(Fullfold::open(path).unwrap());
    let staging = staging_dir(path);
    let active = staging.join("active");
    let abandoned = staging.join("abandoned");
    let fresh = staging.join("fresh-legacy");
    let old = staging.join("old-legacy");
    let old_time = SystemTime::now() - Duration::from_secs(8 * 24 * 60 * 60);
    for dir in [&active, &abandoned, &fresh] {
        fs::create_dir(dir).unwrap();
    }
    let lease = File::create(active.join("owner.lock")).unwrap();
    lease.set_modified(old_time).unwrap();
    lease.lock().unwrap();
    fs::write(abandoned.join("owner.lock"), b"{}").unwrap();
    File::create(&old).unwrap().set_modified(old_time).unwrap();
    let index = meta_dir(path).join("index.db");
    fs::remove_file(&index).unwrap();

    let reader = Fullfold::open_read_only(path).unwrap();
    assert!(reader.folders().unwrap().is_empty());
    assert!(matches!(
        reader.create_folder("Rejected", None),
        Err(CoreError::Unsupported(_))
    ));
    assert!(!index.exists());
    for dir in [&active, &abandoned, &fresh, &old] {
        assert!(dir.exists());
    }
    drop(reader);
    drop(Fullfold::open(path).unwrap());
    assert!(active.exists());
    assert!(fresh.exists());
    assert!(!abandoned.exists());
    assert!(!old.exists());

    lease.unlock().unwrap();
    drop(lease);
    drop(Fullfold::open(path).unwrap());
    assert!(!active.exists());
}
