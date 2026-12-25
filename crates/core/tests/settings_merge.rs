//! 独立阅读窗保存设置的三方合并：主窗并发改动绝不被独立窗旧快照覆盖。

use fullfold_core::config::settings::{merge_three_way_settings, AppSettings};

#[test]
fn popout_save_preserves_concurrent_main_changes() {
    // 打开独立窗时的基线快照。
    let base = AppSettings::default();
    // 主窗期间改了中栏宽度、主题与排版字号。
    let mut disk = base.clone();
    disk.clip_feed_width = 420;
    disk.theme = "dark".to_string();
    disk.reader_font_size = 19;
    // 独立窗只改了批注颜色与自身尺寸（其余字段仍是旧快照）。
    let mut local = base.clone();
    local.reader_hl_color = "blue".to_string();
    local.reader_popout_w = Some(880);
    local.reader_popout_h = Some(760);

    let merged = merge_three_way_settings(&disk, &base, &local);
    assert_eq!(merged.clip_feed_width, 420, "主窗中栏宽度不得被覆盖");
    assert_eq!(merged.theme, "dark", "主窗主题不得被覆盖");
    assert_eq!(merged.reader_font_size, 19, "主窗排版字号不得被覆盖");
    assert_eq!(merged.reader_hl_color, "blue", "独立窗改过的批注颜色应落盘");
    assert_eq!(merged.reader_popout_w, Some(880));
    assert_eq!(merged.reader_popout_h, Some(760));
}

#[test]
fn popout_recent_size_and_main_reader_changes_both_survive() {
    let base = AppSettings::default();
    let mut disk = base.clone();
    disk.reader_popout_w = Some(700);
    disk.reader_popout_h = Some(640);
    disk.reader_font_size = 18;
    // 独立窗切了版宽与颜色。
    let mut local = base.clone();
    local.reader_width = "wide".to_string();
    local.reader_hl_style = "wavy".to_string();

    let merged = merge_three_way_settings(&disk, &base, &local);
    assert_eq!(merged.reader_popout_w, Some(700), "磁盘上最新的窗口尺寸保留");
    assert_eq!(merged.reader_font_size, 18, "主窗字号保留");
    assert_eq!(merged.reader_width, "wide", "独立窗版宽生效");
    assert_eq!(merged.reader_hl_style, "wavy", "独立窗高亮样式生效");
}
