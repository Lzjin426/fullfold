use super::*;

fn root(name: &str) -> PathBuf {
    PathBuf::from(format!("/isolated/{name}"))
}

#[test]
fn name_variants_normalize_and_old_partial_is_replaced() {
    let mut state = TagCleanupState::default();
    let lib = root("a");
    assert_eq!(state.register_partial(&lib, "  #GaMmA  ", 1), None);
    assert!(state.is_current(&lib, "gamma", 1));
    assert!(state.is_current(&lib, " #GAMMA ", 1));
    // 同名新删除替代旧 id，返回旧 id 供撤旧卡。
    assert_eq!(state.register_partial(&lib, "Gamma", 2), Some(1));
    assert!(!state.is_current(&lib, "gamma", 1));
    assert!(state.is_current(&lib, "gamma", 2));
    // 空名无效。
    assert!(!state.is_current(&lib, "###  ", 2));
}

#[test]
fn create_tag_cancel_is_scoped_by_library_and_normalized_name() {
    let mut state = TagCleanupState::default();
    let a = root("a");
    let b = root("b");
    state.register_partial(&a, "shared", 11);
    state.register_partial(&b, "shared", 12);
    // 他库同名不受影响。
    assert_eq!(state.cancel_for_tag(&a, " #SHARED "), Some(11));
    assert!(!state.is_current(&a, "shared", 11));
    assert!(state.is_current(&b, "shared", 12));
    // 再次取消不存在。
    assert_eq!(state.cancel_for_tag(&a, "shared"), None);
    // 剪藏重建不会调用 cancel_for_tag；这里验证不同标签不受影响。
    state.register_partial(&a, "alpha", 13);
    assert_eq!(state.cancel_for_tag(&a, "shared"), None);
    assert!(state.is_current(&a, "alpha", 13));
}

#[test]
fn late_or_duplicate_reply_rejected_after_new_delete_or_create_or_switch() {
    let mut state = TagCleanupState::default();
    let a = root("a");
    let b = root("b");
    state.register_partial(&a, "gamma", 1);
    // 新同名删除 id=2。
    state.register_partial(&a, "gamma", 2);
    // 旧 id 回包/重复点击被拒。
    assert!(!state.reply_is_current(Some(&a), &a, "gamma", 1));
    assert!(!state.complete_if_current(&a, "gamma", 1));
    assert!(state.reply_is_current(Some(&a), &a, "gamma", 2));
    // 切库后即使仍指向 A，也不是当前库；B 的同名 id 不能互相匹配。
    assert!(!state.reply_is_current(Some(&b), &a, "gamma", 2));
    state.register_partial(&b, "gamma", 3);
    assert!(!state.reply_is_current(Some(&b), &a, "gamma", 2));
    assert!(state.reply_is_current(Some(&b), &b, "gamma", 3));
    // 重建后 cancel，迟到的成功回包被拒且新关联不受影响。
    state.cancel_for_tag(&b, "Gamma");
    assert!(!state.reply_is_current(Some(&b), &b, "gamma", 3));
    // 首次成功清掉 id，重复完成返回 false。
    state.register_partial(&a, "delta", 4);
    assert!(state.complete_if_current(&a, "delta", 4));
    assert!(!state.complete_if_current(&a, "delta", 4));
    assert!(!state.reply_is_current(Some(&a), &a, "delta", 4));
    // 切库清空全部。
    state.register_partial(&a, "gamma", 5);
    state.clear();
    assert!(!state.reply_is_current(Some(&a), &a, "gamma", 5));
}
