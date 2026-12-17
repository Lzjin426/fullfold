use super::*;
use fullfold_core::external_tags::{ExternalTagStore, ImageTagResolution, tag_store_path};
use fullfold_core::{Backend, Fullfold};
use tempfile::tempdir;

fn write_image(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, bytes).unwrap();
}

fn tags_of(store: &ExternalTagStore, root: &Path, rel: &str) -> Option<Vec<String>> {
    match store.resolve_image(root, rel) {
        ImageTagResolution::Tags(tags) => Some(tags),
        _ => None,
    }
}

fn read_tags(backend: &Fullfold) -> Vec<String> {
    backend
        .tags_for(Some(ScopeFilter::Gallery))
        .unwrap()
        .into_iter()
        .map(|t| t.name)
        .collect()
}

fn apply_decision(decision: TagCleanupDecision, lib: &Path) -> bool {
    match decision {
        TagCleanupDecision::Clean { name } => {
            cleanup_deleted_tag(lib, &name, ScopeFilter::Gallery).unwrap();
            true
        }
        TagCleanupDecision::Stale | TagCleanupDecision::Unverifiable(_) => false,
    }
}

#[test]
fn stale_retry_after_recreate_and_retag_keeps_new_association() {
    let lib = tempdir().unwrap();
    let root = tempdir().unwrap();
    write_image(&root.path().join("a.png"), b"gamma-image");
    let backend = Fullfold::open(lib.path()).unwrap();
    let scope = ScopeFilter::Gallery;
    backend.create_tag("gamma", scope).unwrap();
    let mut store = ExternalTagStore::open(lib.path()).unwrap();
    store.set_image_tags(root.path(), "a.png", &["gamma".into()]).unwrap();
    let valid = std::fs::read(tag_store_path(lib.path())).unwrap();
    drop(store);

    let mut tracker = TagCleanupTracker::default();
    let (normalized, delete_id) = tracker.begin_gallery_delete(lib.path(), "  #GaMmA  ").unwrap();
    assert_eq!(normalized, "gamma");
    backend.delete_tag("gamma", scope).unwrap();
    tracker.register_partial(lib.path(), &normalized, delete_id);

    // 测试方恢复文件并重建同名标签；重建时 purge 旧关联，再重新打标形成新关联。
    std::fs::write(tag_store_path(lib.path()), &valid).unwrap();
    purge_stale_tag_before_create(&backend, "Gamma", scope).unwrap();
    backend.create_tag("Gamma", scope).unwrap();
    assert!(read_tags(&backend).contains(&"gamma".to_string()));
    let mut store = ExternalTagStore::open(lib.path()).unwrap();
    store
        .set_image_tags(root.path(), "a.png", &["gamma".into(), "alpha".into()])
        .unwrap();
    let before = std::fs::read(tag_store_path(lib.path())).unwrap();

    // 即使旧删除 id 仍被提交，只要标签已存在就不得清理新关联或改写文件。
    let decision = decide_tag_cleanup(
        &tracker,
        Some(lib.path()),
        lib.path(),
        "  #GAMMA ",
        delete_id,
        || Ok(read_tags(&backend)),
    );
    assert!(matches!(decision, TagCleanupDecision::Stale));
    assert!(!apply_decision(decision, lib.path()));
    assert_eq!(std::fs::read(tag_store_path(lib.path())).unwrap(), before);
    let reopened = ExternalTagStore::open(lib.path()).unwrap();
    assert_eq!(
        tags_of(&reopened, root.path(), "a.png"),
        Some(vec!["alpha".to_string(), "gamma".to_string()])
    );
}

#[test]
fn backend_rejects_recreated_tag_even_when_ui_did_not_invalidate() {
    let lib = tempdir().unwrap();
    let root = tempdir().unwrap();
    write_image(&root.path().join("a.png"), b"img");
    let backend = Fullfold::open(lib.path()).unwrap();
    let scope = ScopeFilter::Gallery;
    backend.create_tag("gamma", scope).unwrap();
    let mut store = ExternalTagStore::open(lib.path()).unwrap();
    store.set_image_tags(root.path(), "a.png", &["gamma".into()]).unwrap();
    drop(store);
    let mut tracker = TagCleanupTracker::default();
    let (normalized, delete_id) = tracker.begin_gallery_delete(lib.path(), "gamma").unwrap();
    backend.delete_tag("gamma", scope).unwrap();
    tracker.register_partial(lib.path(), &normalized, delete_id);
    backend.create_tag("Gamma", scope).unwrap();
    let before = std::fs::read(tag_store_path(lib.path())).unwrap();
    let decision = decide_tag_cleanup(
        &tracker,
        Some(lib.path()),
        lib.path(),
        "gamma",
        delete_id,
        || Ok(read_tags(&backend)),
    );
    assert!(matches!(decision, TagCleanupDecision::Stale));
    assert_eq!(std::fs::read(tag_store_path(lib.path())).unwrap(), before);
    let reopened = ExternalTagStore::open(lib.path()).unwrap();
    assert_eq!(tags_of(&reopened, root.path(), "a.png"), Some(vec!["gamma".to_string()]));
}

#[test]
fn valid_retry_cleans_only_old_association_and_duplicate_is_stale() {
    let lib = tempdir().unwrap();
    let root = tempdir().unwrap();
    write_image(&root.path().join("a.png"), b"img");
    let backend = Fullfold::open(lib.path()).unwrap();
    let scope = ScopeFilter::Gallery;
    backend.create_tag("gamma", scope).unwrap();
    let mut store = ExternalTagStore::open(lib.path()).unwrap();
    store.set_image_tags(root.path(), "a.png", &["gamma".into()]).unwrap();
    drop(store);
    let mut tracker = TagCleanupTracker::default();
    let (normalized, delete_id) = tracker.begin_gallery_delete(lib.path(), " #GAMMA ").unwrap();
    backend.delete_tag("gamma", scope).unwrap();
    tracker.register_partial(lib.path(), &normalized, delete_id);
    let decision = decide_tag_cleanup(
        &tracker,
        Some(lib.path()),
        lib.path(),
        "Gamma ",
        delete_id,
        || Ok(read_tags(&backend)),
    );
    let TagCleanupDecision::Clean { name } = decision else {
        panic!("valid retry must be allowed");
    };
    assert_eq!(name, "gamma");
    cleanup_deleted_tag(lib.path(), &name, scope).unwrap();
    assert!(tracker.finish_if_current(lib.path(), &name, delete_id));
    let reopened = ExternalTagStore::open(lib.path()).unwrap();
    assert_eq!(tags_of(&reopened, root.path(), "a.png"), None);
    assert!(read_tags(&backend).is_empty());

    // 重复点击/迟到回包：同一 id 已完结，再次提交被拒。
    let again = decide_tag_cleanup(
        &tracker,
        Some(lib.path()),
        lib.path(),
        "gamma",
        delete_id,
        || Ok(read_tags(&backend)),
    );
    assert!(matches!(again, TagCleanupDecision::Stale));
    assert!(!tracker.finish_if_current(lib.path(), &name, delete_id));
}

#[test]
fn later_delete_same_name_makes_old_retry_stale_while_new_id_remains_valid() {
    let lib = tempdir().unwrap();
    let backend = Fullfold::open(lib.path()).unwrap();
    let scope = ScopeFilter::Gallery;
    let mut tracker = TagCleanupTracker::default();
    let (n1, id1) = tracker.begin_gallery_delete(lib.path(), "gamma").unwrap();
    tracker.register_partial(lib.path(), &n1, id1);
    let (n2, id2) = tracker.begin_gallery_delete(lib.path(), "gamma").unwrap();
    assert!(id2 > id1);
    // 旧 id 因新删除开始而失效。
    assert!(!tracker.is_active(lib.path(), &n1, id1));
    tracker.register_partial(lib.path(), &n2, id2);
    let old = decide_tag_cleanup(
        &tracker,
        Some(lib.path()),
        lib.path(),
        "gamma",
        id1,
        || panic!("stale retry must not even read tag list"),
    );
    assert!(matches!(old, TagCleanupDecision::Stale));
    let cur = decide_tag_cleanup(
        &tracker,
        Some(lib.path()),
        lib.path(),
        "gamma",
        id2,
        || Ok(read_tags(&backend)),
    );
    assert!(matches!(cur, TagCleanupDecision::Clean { name } if name == "gamma"));
}

#[test]
fn library_switch_and_unverifiable_tag_state_never_write() {
    let lib_a = tempdir().unwrap();
    let lib_b = tempdir().unwrap();
    let mut tracker = TagCleanupTracker::default();
    let (name, id) = tracker.begin_gallery_delete(lib_a.path(), "gamma").unwrap();
    tracker.register_partial(lib_a.path(), &name, id);
    // 当前已切到 B：旧库清理直接判过期，不读取标签列表/不写盘。
    let switched = decide_tag_cleanup(
        &tracker,
        Some(lib_b.path()),
        lib_a.path(),
        "gamma",
        id,
        || panic!("switched library must not read tags"),
    );
    assert!(matches!(switched, TagCleanupDecision::Stale));
    // 切库后 clear 让旧 id 即使回到原库也不再有效。
    tracker.clear();
    assert!(!tracker.is_active(lib_a.path(), &name, id));

    // 无法确认标签状态：不写，返回 Unverifiable。
    let (name, id) = tracker.begin_gallery_delete(lib_a.path(), "gamma").unwrap();
    tracker.register_partial(lib_a.path(), &name, id);
    let unknown = decide_tag_cleanup(
        &tracker,
        Some(lib_a.path()),
        lib_a.path(),
        "gamma",
        id,
        || Err("tags unavailable".to_string()),
    );
    assert!(matches!(unknown, TagCleanupDecision::Unverifiable(_)));
    assert!(tracker.is_active(lib_a.path(), &name, id));
}

#[test]
fn clips_scope_create_does_not_cancel_gallery_cleanup() {
    let lib = tempdir().unwrap();
    let mut tracker = TagCleanupTracker::default();
    let (name, id) = tracker.begin_gallery_delete(lib.path(), "Shared").unwrap();
    assert_eq!(name, "shared");
    tracker.register_partial(lib.path(), &name, id);
    // 图库重建同名才撤销；剪藏同名不影响（调用方只对 Gallery 调 cancel_for_tag）。
    assert_eq!(tracker.cancel_for_tag(lib.path(), "shared"), Some(id));
    assert!(!tracker.is_active(lib.path(), &name, id));
}
