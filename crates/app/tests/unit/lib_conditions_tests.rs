// 条件状态唯一性：所有入口共用一份 Conditions；清空只有一个语义。
use super::{Conditions, ItemKind};

#[test]
fn toggle_is_dedupe_and_removable() {
    let mut c = Conditions::default();
    assert!(c.toggle_tag("灵感"));
    assert!(c.has_tag("灵感"));
    assert!(!c.toggle_tag("灵感"));
    assert!(!c.has_tag("灵感"));

    assert!(c.toggle_folder("fld_1"));
    assert!(c.has_folder("fld_1"));
    assert!(!c.toggle_folder("fld_1"));

    assert!(c.toggle_color("#123456"));
    assert!(!c.toggle_color("#123456"));
    assert!(c.toggle_ext("png"));
    assert!(!c.toggle_ext("png"));
}

#[test]
fn count_covers_every_chip_kind_and_clear_removes_all() {
    let mut c = Conditions::default();
    c.toggle_tag("a");
    c.toggle_folder("f");
    c.toggle_kind(ItemKind::Image);
    c.toggle_color("#000000");
    c.toggle_ext("jpg");
    c.uncategorized = true;
    c.untagged = true;
    assert_eq!(c.count(), 7);
    assert!(!c.is_empty());
    c.clear();
    assert_eq!(c.count(), 0);
    assert!(c.is_empty());
}

#[test]
fn toggling_same_kind_twice_returns_to_unrestricted() {
    let mut c = Conditions::default();
    assert!(c.toggle_kind(ItemKind::Image));
    assert_eq!(c.kinds, vec![ItemKind::Image]);
    assert!(!c.toggle_kind(ItemKind::Image));
    assert!(c.kinds.is_empty());
}

#[test]
fn toggle_color_matches_case_insensitively() {
    // 色带 / 芯片条 / HEX 输入可能给出不同大小写，同一色号只能存在一枚。
    let mut c = Conditions::default();
    assert!(c.toggle_color("#4a7c9b"));
    assert_eq!(c.colors, vec!["#4A7C9B".to_string()], "统一存大写");
    assert!(!c.toggle_color("#4A7C9B"));
    assert!(c.colors.is_empty());
    assert!(c.toggle_color("#4A7C9B"));
    assert!(!c.toggle_color("4a7c9b"));
    assert!(c.colors.is_empty());
}
