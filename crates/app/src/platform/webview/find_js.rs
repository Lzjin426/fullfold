//! 网页快照页内查找桥接：注入脚本、搜索/步进脚本拼接与 IPC 解析。
//!
//! 快照页是原生子窗口，页内查找必须在 WebView 内部做 DOM 命中并高亮；
//! 宿主只负责下发查询词 / 上下条指令并把页面回报的命中数回填到查找条。

use super::find_js_script::FIND_JS;

/// 注入到快照页的查找脚本（`window.__ffFind.{search,step,clear}`）。
pub fn find_js() -> String {
    FIND_JS.to_string()
}

/// 快照页 → 宿主的查找回报 IPC（命中总数与 0 起激活下标）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnapshotFindMessage {
    pub query: String,
    pub total: usize,
    pub active: usize,
}

/// 解析 `{"type":"snapshot-find","query":..,"total":..,"active":..}`；非法消息返回 None。
pub fn parse_snapshot_find_message(raw: &str) -> Option<SnapshotFindMessage> {
    let value: serde_json::Value = serde_json::from_str(raw).ok()?;
    if value.get("type")?.as_str()? != "snapshot-find" {
        return None;
    }
    let query = value
        .get("query")
        .and_then(|v| v.as_str())
        .map(|s| s.chars().take(512).collect::<String>())
        .unwrap_or_default();
    let total = value
        .get("total")
        .and_then(|v| v.as_u64())
        .unwrap_or(0)
        .min(1_000_000) as usize;
    let raw_active = value.get("active").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    let active = if total == 0 {
        0
    } else {
        raw_active.min(total - 1)
    };
    Some(SnapshotFindMessage {
        query,
        total,
        active,
    })
}

/// 宿主下发搜索的脚本片段：查询词经 JSON 转义，绝不拼接页面原始输入。
pub fn find_search_js(query: &str) -> String {
    let quoted = serde_json::to_string(query).unwrap_or_else(|_| "\"\"".to_string());
    format!("if (window.__ffFind) {{ window.__ffFind.search({quoted}); }}")
}

/// 宿主下发清除高亮的脚本片段。
pub fn find_clear_js() -> &'static str {
    "if (window.__ffFind) { window.__ffFind.clear(); }"
}

/// 宿主下发上一条 / 下一条步进（delta = -1 / 1）的脚本片段。
pub fn find_step_js(delta: i32) -> String {
    format!("if (window.__ffFind) {{ window.__ffFind.step({delta}); }}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn find_js_exposes_search_step_and_clear() {
        let js = find_js();
        assert!(js.contains("window.__ffFind"));
        assert!(js.contains("snapshot-find"));
        assert!(js.contains("scrollIntoView"));
        assert!(js.contains("ff-find-mark"));
    }

    #[::core::prelude::v1::test]
    fn parse_find_message_validates_type_and_clamps_active() {
        assert_eq!(parse_snapshot_find_message("{}"), None);
        assert_eq!(parse_snapshot_find_message("not json"), None);
        let parsed =
            parse_snapshot_find_message(r#"{"type":"snapshot-find","query":"楼梯","total":4,"active":2}"#)
                .expect("valid report");
        assert_eq!(parsed.query, "楼梯");
        assert_eq!(parsed.total, 4);
        assert_eq!(parsed.active, 2);
        let clamped =
            parse_snapshot_find_message(r#"{"type":"snapshot-find","query":"x","total":1,"active":9}"#)
                .expect("clamped");
        assert_eq!(clamped.active, 0);
        let zero = parse_snapshot_find_message(
            r#"{"type":"snapshot-find","query":"x","total":0,"active":5}"#,
        )
        .expect("zero");
        assert_eq!((zero.total, zero.active), (0, 0));
    }

    #[::core::prelude::v1::test]
    fn search_script_escapes_query_json() {
        let js = find_search_js("a\"b\\c\n");
        assert!(js.contains(r#"a\"b\\c\n"#), "must JSON-escape query: {js}");
        assert!(js.starts_with("if (window.__ffFind)"));
        assert!(find_step_js(-1).contains(".step(-1)"));
        assert!(find_clear_js().contains(".clear()"));
    }
}
