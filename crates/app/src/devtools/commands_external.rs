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
                    "eagle" | "eagle-library" | "eagle.library" => crate::api::ItemSourceKind::Eagle,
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
        "panel_source" => {
            if app.navigation.search_panel.is_none() {
                return false;
            }
            let filter = match value.trim().to_ascii_lowercase().as_str() {
                "all" | "全部" => crate::ui::search_panel::PanelSourceFilter::All,
                "local" | "internal" | "fullfold" => crate::ui::search_panel::PanelSourceFilter::Local,
                "quiet" => crate::ui::search_panel::PanelSourceFilter::Quiet,
                "obsidian" => crate::ui::search_panel::PanelSourceFilter::Obsidian,
                "folder" | "local-folder" | "本机" => crate::ui::search_panel::PanelSourceFilter::Folder,
                "eagle" => crate::ui::search_panel::PanelSourceFilter::Eagle,
                _ => return false,
            };
            app.set_search_panel_source_filter(filter, window, cx);
            true
        }
        // 隔离验收：Eagle 挂载 / 撤挂 / 可见文件夹切换（均走真实仓库路径）。
        "eagle_repo" => {
            let path = value.trim().to_string();
            if path.is_empty() {
                return false;
            }
            if !crate::ui::quiet_gallery_view::eagle_repo_available(&path) {
                app.devtools_hub.action_error = Some(format!("invalid-eagle-library:{path}"));
                return false;
            }
            let raw_name = std::path::Path::new(&path)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            let lower = raw_name.to_ascii_lowercase();
            let name = if lower.ends_with(".library") && raw_name.len() > ".library".len() {
                raw_name[..raw_name.len() - ".library".len()].to_string()
            } else if raw_name.trim().is_empty() {
                crate::i18n::t("Eagle 图库").to_string()
            } else {
                raw_name
            };
            app.import_external_repo(
                fullfold_core::config::settings::ExternalRepoKind::Eagle,
                name,
                path,
                window,
                cx,
            );
            true
        }
        "repo_remove" => {
            let needle = value.trim();
            if let Some(repo) = app
                .quiet
                .repos
                .iter()
                .find(|repo| repo.id == needle || repo.name.eq_ignore_ascii_case(needle))
                .cloned()
            {
                app.remove_quiet_repo(&repo.id, window, cx);
                true
            } else {
                app.devtools_hub.action_error = Some(format!("repo-not-found:{needle}"));
                false
            }
        }
        "eagle_folder" => {
            let raw = value.trim();
            if raw.is_empty() || raw.eq_ignore_ascii_case("all") {
                app.select_eagle_folder(None, cx);
            } else {
                app.select_eagle_folder(Some(raw.to_string()), cx);
            }
            true
        }
        _ => false,
    }
}
