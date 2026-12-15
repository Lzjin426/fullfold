use super::{fmt_stamp, version_label, QuietVersionsDialog};

#[::core::prelude::v1::test]
fn version_label_uses_readable_ordinal() {
    assert_eq!(version_label(1), "版本 #1");
    assert_eq!(version_label(12), "版本 #12");
}

#[::core::prelude::v1::test]
fn fmt_stamp_renders_local_datetime() {
    let text = fmt_stamp(1_700_000_000_000);
    assert_eq!(text.len(), "2023-11-15 06:13:20".len(), "{text}");
    assert!(text.contains('-') && text.contains(':'), "{text}");
}

#[::core::prelude::v1::test]
fn settle_sync_always_clears_loading() {
    let dialog = |loading: bool, sync_gen: Option<u64>| QuietVersionsDialog {
        id: "item".into(),
        title: "t".into(),
        loading,
        error: None,
        versions: Vec::new(),
        selected: None,
        confirm_restore: false,
        restoring: loading,
        sync_gen,
    };
    let mut dlg = dialog(true, Some(2));
    assert!(!dlg.settle_sync_for(1, false, Some("自动扫描错误")));
    assert!(dlg.loading && dlg.error.is_none() && dlg.sync_gen == Some(2));
    assert!(!dlg.settle_sync_for(1, true, None));
    assert!(dlg.loading);
    assert!(dlg.settle_sync_for(2, true, None));
    assert!(!dlg.loading && !dlg.restoring && dlg.sync_gen.is_none());
    assert!(dlg.error.is_none());
    let mut dlg = dialog(true, Some(3));
    assert!(dlg.settle_sync_for(3, true, Some("Quiet 连接组件不可用")));
    assert!(!dlg.loading && !dlg.restoring);
    assert_eq!(dlg.error.as_deref(), Some("Quiet 连接组件不可用"));
}
