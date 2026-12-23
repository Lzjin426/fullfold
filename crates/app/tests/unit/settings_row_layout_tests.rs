//! 设置行布局约束回归：左侧说明可完整折行，右侧开关不压缩不遮字。

#[::core::prelude::v1::test]
fn setting_rows_reserve_shrinkable_info_and_fixed_control_column() {
    let src = include_str!("../../src/ui/settings/rows.rs");
    fn block<'a>(src: &'a str, start: &str, end: &str) -> &'a str {
        let (_, tail) = src.split_once(start).unwrap_or_else(|| panic!("缺少 {start}"));
        tail.split_once(end).map(|(body, _)| body).unwrap_or(tail)
    }
    // row_info / row_info_lines / app_row_info 的说明容器：flex_1 + min_w_0 且说明允许折行。
    for (name, start) in [
        ("app_row_info", "pub(super) fn app_row_info("),
        ("row_info_lines", "pub(crate) fn row_info_lines("),
    ] {
        let body = block(src, start, "\n}\n");
        assert!(body.contains(".flex_1()"), "{name} 左侧信息容器必须 flex_1");
        assert!(body.contains(".min_w(px(0.))"), "{name} 左侧信息容器必须 min_w_0");
        let desc = body
            .split("for desc in descs")
            .nth(1)
            .expect("说明循环");
        assert!(desc.contains(".whitespace_normal()"), "{name} 说明必须允许折行");
        assert!(desc.contains(".min_w(px(0.))"), "{name} 说明文本需可收缩");
        assert!(
            !desc.split(".child(desc)").next().unwrap_or("").contains(".text_ellipsis()"),
            "{name} 说明不得用省略号截断"
        );
    }
    // 设置行外壳（普通与可点击）：父级 min_w_0，信息容器强制 flex_1 + min_w_0，控件列固定宽。
    for start in [
        "pub(super) fn setting_row_custom(",
        "pub(super) fn setting_row_clickable_custom(",
    ] {
        let body = block(src, start, "\n}\n");
        assert!(body.contains(".min_w(px(0.))"), "{start} 父级必须 min_w_0");
        assert!(
            body.contains(".child(info.flex_1().min_w(px(0.)))"),
            "{start} 左侧信息容器统一 flex_1 + min_w_0"
        );
        assert!(body.contains(".child(row_control(ctl))"));
    }
    let control = block(src, "fn row_control(", "\n}\n");
    assert!(control.contains(".flex_shrink_0()"), "右侧开关/控件必须 flex_shrink_0");
}
