//! 日志单次轮转回归（由 `logging.rs` 挂载）：超过 5MB 转 `fullfold.log.1`，只留一份旧日志。

use super::*;

#[::core::prelude::v1::test]
fn log_rotation_caps_at_five_megabytes_and_keeps_single_old_file() {
    assert_eq!(LOG_MAX_BYTES, 5 * 1024 * 1024);
    let tmp = tempfile::tempdir().unwrap();
    let log = tmp.path().join("fullfold.log");
    fs::write(&log, vec![b'a'; 10]).unwrap();
    assert!(!rotate_log_at(&log, 10).unwrap(), "未超过上限不轮转");
    assert!(!tmp.path().join("fullfold.log.1").exists());

    fs::write(&log, vec![b'b'; 11]).unwrap();
    assert!(rotate_log_at(&log, 10).unwrap());
    assert!(!log.exists(), "轮转后当前日志由写入方重新打开");
    assert_eq!(fs::read(tmp.path().join("fullfold.log.1")).unwrap().len(), 11);

    fs::write(&log, vec![b'c'; 12]).unwrap();
    assert!(rotate_log_at(&log, 10).unwrap());
    assert_eq!(
        fs::read(tmp.path().join("fullfold.log.1")).unwrap(),
        vec![b'c'; 12],
        "只保留一份旧日志，旧的 .1 被替换"
    );
    assert_eq!(
        fs::read_dir(tmp.path()).unwrap().count(),
        1 + usize::from(log.exists()),
        "不产生额外轮转文件"
    );

    // 正好等于上限不轮转，避免每次启动误轮转。
    fs::write(&log, vec![b'd'; 10]).unwrap();
    assert!(!rotate_log_at(&log, 10).unwrap());
}
