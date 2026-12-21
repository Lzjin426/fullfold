use super::*;
use crate::api::{CapturePayload, Item};
use fullfold_core::Backend;

fn prompt(library_stamp: &str, request_id: u64, item_version: &str) -> RecapturePromptItem {
    RecapturePromptItem {
        library_stamp: library_stamp.to_string(),
        request_id,
        item_version: item_version.to_string(),
        item_id: "cap-1".to_string(),
        item_title: "示例".to_string(),
        payload: CapturePayload::default(),
        preview: Default::default(),
    }
}

#[::core::prelude::v1::test]
fn stale_recapture_prompt_from_old_library_is_dropped() {
    let mut modal = ModalState::default();
    assert!(!modal.accept_recapture_prompt(Some("lib-b|/tmp/b"), prompt("lib-a|/tmp/a", 1, "v1")));
    assert!(modal.recapture_queue.is_empty());
    assert!(modal.accept_recapture_prompt(Some("lib-b|/tmp/b"), prompt("lib-b|/tmp/b", 2, "v1")));
    assert_eq!(modal.recapture_queue.len(), 1);
}

#[::core::prelude::v1::test]
fn stale_recapture_completion_does_not_pop_new_library_queue() {
    let mut modal = ModalState::default();
    modal.recapture_busy = true;
    assert!(modal.accept_recapture_prompt(Some("lib-b|/tmp/b"), prompt("lib-b|/tmp/b", 9, "v1")));
    assert!(!modal.finish_recapture(Some("lib-b|/tmp/b"), "lib-a|/tmp/a", 1));
    assert!(!modal.finish_recapture(Some("lib-b|/tmp/b"), "lib-b|/tmp/b", 8));
    assert!(modal.recapture_busy);
    assert_eq!(modal.recapture_queue.len(), 1);
    assert!(modal.finish_recapture(Some("lib-b|/tmp/b"), "lib-b|/tmp/b", 9));
    assert!(!modal.recapture_busy);
    assert!(modal.recapture_queue.is_empty());
}

fn sample_item() -> Item {
    let backend = crate::fake::FakeBackend::new_seeded(1);
    let page = backend
        .query(&fullfold_core::Filter::default(), fullfold_core::Sort::AddedDesc, 0, 1)
        .unwrap();
    backend.item(&page.items[0].id).unwrap()
}

#[::core::prelude::v1::test]
fn item_version_changes_when_item_content_changes() {
    let item = sample_item();
    let before = crate::bg::item_version_token(&item);
    let mut changed = item.clone();
    changed.title = "新标题".into();
    assert_ne!(before, crate::bg::item_version_token(&changed));
    let mut deleted = item;
    deleted.note = "新备注".into();
    assert_ne!(crate::bg::item_version_token(&deleted), crate::bg::item_version_token(&changed));
}

#[::core::prelude::v1::test]
fn library_stamp_separates_same_id_copied_to_different_roots() {
    let a = crate::bg::library_stamp_parts("lib-1", std::path::Path::new("/tmp/example-a"));
    let b = crate::bg::library_stamp_parts("lib-1", std::path::Path::new("/tmp/example-b"));
    assert_ne!(a, b);
    assert_ne!(
        crate::bg::library_stamp_parts("lib-1", std::path::Path::new("/tmp/example-a")),
        crate::bg::library_stamp_parts("lib-2", std::path::Path::new("/tmp/example-a"))
    );
}
