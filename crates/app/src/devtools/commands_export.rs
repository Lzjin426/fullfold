//! Unified export dialog devtools commands (never compiled into release builds).

use super::*;
use crate::ui::quiet_modal::ExportTarget;

/// 处理统一导出弹窗相关指令（`export` / `export_target` / `export_folder` /
/// `export_submit`）；返回是否实际执行了动作。
pub(super) fn apply_export_command(
    app: &mut AppView,
    key: &str,
    value: &str,
    window: &mut gpui_kit::Window,
    cx: &mut Context<AppView>,
) -> bool {
    let mut acted = false;
    match key {
        // 视觉巡检：直接打开统一导出弹窗并预设目标（`export=obsidian|quiet`），
        // 用于截取弹窗顶部与仓库下拉里的目标图标；取当前选中条目或首条。
        "export" => {
            let ids = if app.collection.selection.is_empty() {
                app.collection
                    .items
                    .first()
                    .map(|item| vec![item.id.clone()])
                    .unwrap_or_default()
            } else {
                app.collection.selection.clone()
            };
            if !ids.is_empty() {
                match value.trim().to_ascii_lowercase().as_str() {
                    "obsidian" | "ob" => {
                        app.open_obsidian_export_dialog(ids, window, cx);
                        acted = true;
                    }
                    "quiet" => {
                        app.open_quiet_export_dialog(ids, window, cx);
                        acted = true;
                    }
                    "pdf" | "a4" | "a4-pdf" => {
                        app.open_export_dialog(ids, ExportTarget::Pdf, window, cx);
                        acted = true;
                    }
                    "close" | "off" | "0" | "false" => {
                        app.close_quiet_export_dialog();
                        cx.notify();
                        acted = true;
                    }
                    _ => {}
                }
            }
        }
        // 隔离验收：`pdf_export=direct` 走阅读器「导出为 A4 PDF」同一快捷入口。
        "pdf_export" => {
            if matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on" | "direct"
            ) {
                app.export_reader_pdf_direct(cx);
                cx.notify();
                acted = true;
            }
        }
        // 统一导出弹窗验证：`export_highlights=0|1|toggle` 与点击「文末附带…」开关同一条状态路径。
        "export_highlights" => {
            if let Some(q) = &mut app.quiet_integration.quiet_dialog {
                let want = match value.trim().to_ascii_lowercase().as_str() {
                    "1" | "true" | "yes" | "on" => Some(true),
                    "0" | "false" | "no" | "off" => Some(false),
                    "toggle" => Some(!q.include_highlights),
                    _ => None,
                };
                if let Some(want) = want {
                    if !q.exporting && q.include_highlights != want {
                        q.include_highlights = want;
                        cx.notify();
                        acted = true;
                    }
                }
            }
        }
        // 隔离验收：`pdf_retry=1` 走失败轻提示「重试」按钮同一动作。
        "pdf_retry" => {
            if matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on") {
                app.retry_pdf_export(cx);
                cx.notify();
                acted = true;
            }
        }
        // 统一导出弹窗验证：`export_target=obsidian|quiet` 走真实目标切换路径。
        "export_target" => {
            if let Some(target) = ExportTarget::from_str(value) {
                app.switch_export_target(target, window, cx);
                acted = true;
            }
        }
        // 统一导出弹窗验证：`export_folder=open|close|toggle` 展开当前目标的存放目录浮层。
        "export_folder" => {
            let Some(q) = &mut app.quiet_integration.quiet_dialog else {
                return false;
            };
            let current = match q.target {
                ExportTarget::Quiet => q.folder_picker_open,
                ExportTarget::Obsidian => q.obsidian.folder_picker_open,
                ExportTarget::Folder | ExportTarget::Pdf => false,
            };
            let want = match value.trim().to_ascii_lowercase().as_str() {
                "open" | "1" | "true" => Some(true),
                "close" | "0" | "false" => Some(false),
                "toggle" => Some(!current),
                _ => None,
            };
            let Some(want) = want else {
                return false;
            };
            match q.target {
                ExportTarget::Quiet => {
                    q.folder_picker_open = want;
                    q.lib_menu_open = false;
                    if !want {
                        q.new_folder_input = None;
                        q.creating_folder = false;
                    }
                }
                ExportTarget::Obsidian => {
                    q.obsidian.folder_picker_open = want;
                    q.obsidian.vault_menu_open = false;
                    if !want {
                        q.obsidian.new_folder_input = None;
                        q.obsidian.creating_folder = false;
                    }
                }
                ExportTarget::Folder | ExportTarget::Pdf => {}
            }
            cx.notify();
            acted = true;
        }
        // 统一导出弹窗验证：`export_dir=<path>` 设置「自选文件夹」导出目标目录（仅隔离目录验收）。
        "export_dir" => {
            if let Some(q) = &mut app.quiet_integration.quiet_dialog {
                let p = std::path::PathBuf::from(value.trim());
                if !value.trim().is_empty() {
                    q.folder_dir = Some(p);
                    q.obsidian.error = None;
                    cx.notify();
                    acted = true;
                }
            }
        }
        // 隔离验收：图片导出浮层的上次存放目录（仅 devtools 构建，指向隔离目录）。
        "imgexp_dir" => {
            if !value.trim().is_empty() {
                app.quiet_integration.last_export_folder =
                    Some(std::path::PathBuf::from(value.trim()));
                cx.notify();
                acted = true;
            }
        }
        // 统一导出弹窗验证：`export_submit=1` 走真实提交入口（隔离环境可关掉打开后）。
        "export_submit" => {
            if matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            ) && app.quiet_integration.quiet_dialog.is_some()
            {
                if let Some(q) = &mut app.quiet_integration.quiet_dialog {
                    q.open_after = false;
                }
                app.submit_active_export(window, cx);
                acted = true;
            }
        }
        _ => {}
    }
    acted
}
