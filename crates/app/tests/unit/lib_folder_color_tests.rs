// 不能 `use super::*`：会把 `gpui_kit::*` 里的测试宏带进来遮住 `#[test]`。
use super::{Job, ScopeFilter, folder_resync_job_after_failure};

#[test]
fn failed_ops_only_resync_folders_for_color_changes() {
    assert!(matches!(
        folder_resync_job_after_failure("set_folder_color", ScopeFilter::Gallery),
        Some(Job::Folders(Some(ScopeFilter::Gallery)))
    ));
    assert!(
        folder_resync_job_after_failure("rename_folder", ScopeFilter::Clips).is_none(),
        "其它失败操作没有乐观值，不该重拉文件夹"
    );
    assert!(folder_resync_job_after_failure("trash", ScopeFilter::Clips).is_none());
}

#[test]
fn failed_style_ops_resync_folders_and_tags() {
    assert!(matches!(
        folder_resync_job_after_failure("set_folder_style", ScopeFilter::Gallery),
        Some(Job::Folders(Some(ScopeFilter::Gallery)))
    ));
    assert!(matches!(
        folder_resync_job_after_failure("set_tag_style", ScopeFilter::Clips),
        Some(Job::Tags(Some(ScopeFilter::Clips)))
    ));
}

#[test]
fn folder_tint_for_uses_custom_color_and_hash_fallback() {
    use crate::palette::{folder_color, hex_to_hsla};
    use gpui_kit::Hsla;

    fn folder(id: &str, color: Option<&str>) -> super::Folder {
        super::Folder {
            id: id.to_string(),
            name: id.to_string(),
            parent: None,
            color: color.map(str::to_string),
            icon: None,
            item_count: 0,
        }
    }
    fn assert_same(actual: Hsla, expected: Hsla) {
        assert_eq!(
            (actual.h, actual.s, actual.l, actual.a),
            (expected.h, expected.s, expected.l, expected.a)
        );
    }

    let folders = [
        folder("fld_custom", Some("#3B82F6")),
        folder("fld_plain", None),
    ];
    assert_same(
        super::folder_tint_for(&folders, "fld_custom"),
        hex_to_hsla("#3B82F6"),
    );
    assert_same(
        super::folder_tint_for(&folders, "fld_missing"),
        folder_color("fld_missing"),
    );
    assert_same(
        super::folder_tint_for(&folders, "fld_plain"),
        folder_color("fld_plain"),
    );
}
