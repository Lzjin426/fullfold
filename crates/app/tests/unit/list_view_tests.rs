//! 图库列表视图日期列宽与列头回归（单行不折行、列头与数据列同源对齐、空列表不渲染列头）。

use crate::ui::content::{
    LIST_COL_GAP, LIST_DATE_W, LIST_DIMS_W, LIST_HEADER_H, LIST_PAD_X, LIST_SIZE_W, LIST_THUMB_W,
    list_columns, list_header_row_height, list_header_visible,
};
use crate::{AppSpace, ViewMode};

#[::core::prelude::v1::test]
fn list_date_column_is_wide_enough_for_full_chinese_date_without_wrapping() {
    // 日期列扩至 116–124px，保证「2026年12月22日」单行完整显示。
    assert!(
        (116.0..=124.0).contains(&LIST_DATE_W),
        "日期列宽必须在 116–124px 之间：{LIST_DATE_W}"
    );
    let estimated = crate::ui::menu::est_text_width("2026年12月22日", 12.0);
    assert!(
        LIST_DATE_W >= estimated,
        "日期列宽 {LIST_DATE_W} 不足以容纳单行日期（估算 {estimated}）"
    );
    assert!(
        crate::ui::menu::est_text_width("2026-12-22", 12.0) <= LIST_DATE_W,
        "英文日期格式也必须单行完整显示"
    );
}

#[::core::prelude::v1::test]
fn list_header_columns_align_with_data_row_order_and_widths() {
    let cols = list_columns();
    assert_eq!(cols.len(), 4, "列头必须为 名称 / 尺寸 / 大小 / 日期 四列");
    assert!(cols.iter().all(|(label, _)| !label.is_empty()));
    let source = include_str!("../../src/ui/content/mod.rs");
    for label in ["名称", "尺寸", "大小", "日期"] {
        assert!(
            source.contains(&format!("crate::i18n::t(\"{label}\")")),
            "列头缺少固定中文键：{label}"
        );
    }
    assert_eq!(cols[0].1, None, "名称列占满标题剩余宽度");
    assert_eq!(cols[1].1, Some(LIST_DIMS_W));
    assert_eq!(cols[2].1, Some(LIST_SIZE_W));
    assert_eq!(cols[3].1, Some(LIST_DATE_W));

    // 数据行与列头共用同一组几何 token，列宽对齐。
    assert!(LIST_PAD_X > 0.0 && LIST_COL_GAP > 0.0 && LIST_HEADER_H > 0.0);
    assert!(LIST_THUMB_W > 0.0);
    let row = include_str!("../../src/ui/content/tiles.rs");
    assert!(row.contains("w(px(LIST_DATE_W))"));
    assert!(row.contains("list_columns()"));
    // 日期单元必须单行不折行且不被挤压。
    let date_pos = row
        .find(".w(px(LIST_DATE_W))")
        .expect("list_row 必须有日期列");
    let date_end = row[date_pos..]
        .find("fmt_date_cn(item.added_at)")
        .map(|offset| date_pos + offset)
        .expect("日期列必须渲染 fmt_date_cn");
    let date_cell = &row[date_pos.saturating_sub(120)..date_end];
    assert!(
        date_cell.contains("whitespace_nowrap()"),
        "日期列必须禁止折行，避免「日」字掉到第二行"
    );
    assert!(date_cell.contains("flex_shrink_0()"));
}

#[::core::prelude::v1::test]
fn list_header_hidden_for_empty_list_and_other_modes() {
    assert!(!list_header_visible(0, ViewMode::List, AppSpace::Gallery));
    assert!(list_header_visible(1, ViewMode::List, AppSpace::Gallery));
    assert!(!list_header_visible(5, ViewMode::Rows, AppSpace::Gallery));
    assert!(!list_header_visible(5, ViewMode::Waterfall, AppSpace::Gallery));
    assert!(!list_header_visible(5, ViewMode::List, AppSpace::Clips));
    // 首行必须为「顶部安全区 + 列头」分配高度，列头才不会被悬浮顶栏遮住；数据行槽仍为 48px。
    assert_eq!(list_header_row_height(56.0, true), 56.0 + LIST_HEADER_H);
    assert_eq!(list_header_row_height(56.0, false), 56.0);
    let rows = include_str!("../../src/app/layout.rs");
    assert!(rows.contains("px(48.0)"), "列表数据行槽高度保持 48px 不变");
    assert!(
        rows.contains("list_header_row_height"),
        "虚拟列表必须按 list_header_row_height 为首行/列头分配高度"
    );
}
