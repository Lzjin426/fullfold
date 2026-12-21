//! 向播放页内联脚本注入 JSON 字符串/值时的统一安全转义。
//!
//! 转义 `<`、`>`、`&`、U+2028、U+2029，避免 `</script>` 提前截断与 JS 行分隔符注入；
//! 所有宿主→页面脚本拼接共用这一份实现，避免多处漂移。

fn escape_json_for_script(json: String) -> String {
    json.replace('&', "\\u0026")
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

pub(crate) fn safe_json_string(value: &str) -> String {
    escape_json_for_script(serde_json::to_string(value).unwrap_or_else(|_| "\"\"".into()))
}

pub(crate) fn safe_json_value(value: &serde_json::Value) -> String {
    escape_json_for_script(serde_json::to_string(value).unwrap_or_else(|_| "null".into()))
}
