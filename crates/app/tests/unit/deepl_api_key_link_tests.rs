//! 设置 › 翻译与 AI › DeepL API Key 官方申请入口回归。

use super::*;
use crate::i18n::{Lang, has_key, translate_for};

#[::core::prelude::v1::test]
fn deepl_api_key_link_points_to_official_pro_api_page() {
    assert_eq!(DEEPL_API_KEY_URL, "https://www.deepl.com/pro-api");
    let (_, url) = deepl_api_key_link();
    assert_eq!(url, "https://www.deepl.com/pro-api");
    assert!(url.starts_with("https://"), "外部链接必须使用 HTTPS");
}

#[::core::prelude::v1::test]
fn deepl_api_key_link_copy_is_localized() {
    assert_eq!(DEEPL_API_KEY_LINK_LABEL, "去 DeepL 申请 API Key");
    assert!(
        has_key(DEEPL_API_KEY_LINK_LABEL),
        "缺少 DeepL 申请入口词典条目"
    );
    assert_eq!(
        translate_for(Lang::ZhCn, DEEPL_API_KEY_LINK_LABEL),
        "去 DeepL 申请 API Key"
    );
    assert_eq!(
        translate_for(Lang::En, DEEPL_API_KEY_LINK_LABEL),
        "Get a DeepL API key"
    );
}

#[::core::prelude::v1::test]
fn deepl_settings_renders_link_via_external_browser_job() {
    let src = include_str!("../../src/ui/settings/translation.rs");
    for needle in [
        "deepl_api_key_link()",
        "crate::bg::Job::OpenUrl",
        "set:tr:deepl:get-key",
        "text_color(p.accent)",
        "cursor_pointer()",
    ] {
        assert!(src.contains(needle), "DeepL 申请入口接线缺失：{needle}");
    }
    // 入口位于 DeepL API Key 表单块内、紧邻 API Key 输入行。
    let key_row = src
        .find("field_line(crate::i18n::t(\"API Key\"), &s, deepl_input_el)")
        .expect("DeepL API Key 行应存在");
    let link_row = src
        .find(".child(deepl_get_key)")
        .expect("DeepL 申请链接行应存在");
    assert!(link_row > key_row, "申请链接应排在 API Key 输入行之后");
    let next_row = src
        .find("field_line(crate::i18n::t(\"接口类型\"), &s, plan_seg)")
        .expect("接口类型行应存在");
    assert!(
        link_row < next_row,
        "申请链接应紧邻 API Key 行、位于接口类型之前"
    );
}

#[::core::prelude::v1::test]
fn translation_field_label_column_width_uses_language_value() {
    assert_eq!(FIELD_GAP, 8.0);
    assert_eq!(field_label_width(Lang::ZhCn), 56.0);
    assert_eq!(field_label_width(Lang::En), 80.0);
    let src = include_str!("../../src/ui/settings/translation.rs");
    for needle in [
        "field_label_width_now()",
        "field_control_inset()",
        ".pl(px(field_control_inset()))",
        "gap(px(FIELD_GAP))",
    ] {
        assert!(src.contains(needle), "标签列对齐接线缺失：{needle}");
    }
    assert!(!src.contains("FIELD_LABEL_W"), "不得保留写死的中文旧标签列宽");
}
