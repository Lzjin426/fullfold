//! 验收辅助指令：外部四来源搜索、来源过滤与标签筛选（走真实查询链路）。

use super::*;

pub(super) fn apply_external_command(
    app: &mut AppView,
    key: &str,
    value: &str,
    window: &mut gpui_kit::Window,
    cx: &mut Context<AppView>,
) -> bool {
    match key {
        "search" => {
            let text = value.trim().to_string();
            app.navigation.search_text = text.clone();
            app.navigation.search_open = !text.is_empty();
            let input = app.navigation.search.clone();
            input.update(cx, |state, cx| state.set_value(text.as_str(), window, cx));
            app.request_query(true);
            app.hist_push();
            cx.notify();
            true
        }
        "source" => {
            let mut sources = Vec::new();
            for raw in value.split(',').map(str::trim).filter(|v| !v.is_empty()) {
                let source = match raw.to_ascii_lowercase().as_str() {
                    "internal" | "内部" | "内部图库" => crate::api::ItemSourceKind::Internal,
                    "folder" | "local" | "本机文件夹" => crate::api::ItemSourceKind::Folder,
                    "quiet" => crate::api::ItemSourceKind::Quiet,
                    "obsidian" => crate::api::ItemSourceKind::Obsidian,
                    _ => continue,
                };
                if !sources.contains(&source) {
                    sources.push(source);
                }
            }
            app.navigation.conds.sources = sources;
            app.request_query(true);
            app.hist_push();
            cx.notify();
            true
        }
        "tag_filter" => {
            let tag = value.trim().trim_start_matches('#').trim().to_lowercase();
            if tag.is_empty() {
                return false;
            }
            app.navigation.conds.toggle_tag(&tag);
            app.request_query(true);
            app.hist_push();
            cx.notify();
            true
        }
        _ => false,
    }
}
