//! Devtools-only external mount dialog / preset repo commands.
//!
//! 入口全部复用真实产品路径：按指定类型打开 420px 挂载弹窗（不直接 import）、在弹窗内注入
//! 目录选择结果（替代系统 rfd 原生框）、提交/取消、断开/重连/重试。

use super::*;
use fullfold_core::external_presets::FolderPreset;

/// 解析预设短名/别名；未知返回 `None`（调用方保持动作错误可见）。
pub(super) fn parse_preset(text: &str) -> Option<FolderPreset> {
    match text.trim().to_ascii_lowercase().as_str() {
        "" | "any" | "folder" | "任意" | "任意文件夹" => Some(FolderPreset::Any),
        "logseq" | "assets" => Some(FolderPreset::Logseq),
        "siyuan" | "思源" => Some(FolderPreset::SiYuan),
        "screenshots" | "screenshot" | "shots" | "截图" => Some(FolderPreset::Screenshots),
        "telegram" | "tg" | "已另存" => Some(FolderPreset::Telegram),
        _ => None,
    }
}

/// 把 `action:arg` / `action=arg` / `action` 拆成 `(动作, 参数)`。
pub(super) fn split_action(value: &str) -> (&str, &str) {
    let value = value.trim();
    if let Some((action, arg)) = value.split_once(':') {
        (action.trim(), arg.trim())
    } else if let Some((action, arg)) = value.split_once('=') {
        (action.trim(), arg.trim())
    } else {
        (value, "")
    }
}

fn find_repo(app: &AppView, needle: &str) -> Option<crate::ui::quiet_gallery_view::QuietRepo> {
    let needle = needle.trim();
    if needle.is_empty() {
        if let crate::NavSel::QuietRepo(id) = &app.navigation.nav {
            return app.quiet.repos.iter().find(|repo| &repo.id == id).cloned();
        }
        return None;
    }
    app.quiet
        .repos
        .iter()
        .find(|repo| repo.id == needle || repo.name.eq_ignore_ascii_case(needle))
        .cloned()
}

fn apply_ext_repo(
    app: &mut AppView,
    value: &str,
    window: &mut gpui_kit::Window,
    cx: &mut Context<AppView>,
) -> bool {
    let (action, arg) = split_action(value);
    let Some(repo) = find_repo(app, arg) else {
        app.devtools_hub.action_error = Some(format!("repo-not-found:{arg}"));
        return false;
    };
    match action.to_ascii_lowercase().as_str() {
        "select" | "open" | "activate" => {
            if app.space != AppSpace::Gallery {
                app.set_space(AppSpace::Gallery, window, cx);
            }
            app.set_nav(crate::NavSel::QuietRepo(repo.id), window, cx);
            true
        }
        "retry" | "refresh" | "reconnect" => {
            if app.space != AppSpace::Gallery {
                app.set_space(AppSpace::Gallery, window, cx);
            }
            if !matches!(&app.navigation.nav, crate::NavSel::QuietRepo(id) if id == &repo.id) {
                app.set_nav(crate::NavSel::QuietRepo(repo.id.clone()), window, cx);
            }
            app.request_quiet_repo_refresh(&repo.id);
            true
        }
        "remove" | "disconnect" => {
            app.remove_quiet_repo(&repo.id, window, cx);
            true
        }
        _ => {
            app.devtools_hub.action_error = Some(format!("unknown-ext-repo-action:{action}"));
            false
        }
    }
}

fn apply_mount(
    app: &mut AppView,
    value: &str,
    window: &mut gpui_kit::Window,
    cx: &mut Context<AppView>,
) -> bool {
    let (action, arg) = split_action(value);
    match action.to_ascii_lowercase().as_str() {
        "open" => {
            let Some(preset) = parse_preset(arg) else {
                app.devtools_hub.action_error = Some(format!("unknown-preset:{arg}"));
                return false;
            };
            app.open_external_mount_dialog(preset, window, cx);
            cx.notify();
            true
        }
        "inject" => {
            if arg.is_empty() {
                app.devtools_hub.action_error = Some("mount-inject-empty".into());
                return false;
            }
            app.devtools_hub.pending_mount_pick = Some(arg.to_string());
            true
        }
        // `pick[:<path>]`：先写入替换 rfd 的目录结果，再走真实 `pick_external_mount_dir`
        // （弹窗内点「选择」也是同一路径消费注入值）。
        "pick" => {
            if !arg.is_empty() {
                app.devtools_hub.pending_mount_pick = Some(arg.to_string());
            }
            if app.quiet.external_mount.is_none() {
                app.devtools_hub.action_error = Some("mount-dialog-not-open".into());
                return false;
            }
            if app.devtools_hub.pending_mount_pick.is_none() {
                app.devtools_hub.action_error = Some("mount-pick-no-injected-path".into());
                return false;
            }
            app.pick_external_mount_dir(window, cx);
            true
        }
        "submit" => {
            if app.quiet.external_mount.is_none() {
                app.devtools_hub.action_error = Some("mount-dialog-not-open".into());
                return false;
            }
            app.submit_external_mount(window, cx);
            true
        }
        "select" => {
            if !app.select_external_mount_candidate(arg, window, cx) {
                app.devtools_hub.action_error = Some(format!("mount-candidate-not-found:{arg}"));
                return false;
            }
            true
        }
        "cancel" | "close" => {
            let was_open = app.quiet.external_mount.is_some();
            app.close_external_mount_dialog(window, cx);
            cx.notify();
            was_open
        }
        "name" => {
            let Some(dialog) = app.quiet.external_mount.as_ref() else {
                app.devtools_hub.action_error = Some("mount-dialog-not-open".into());
                return false;
            };
            let input = dialog.name_input.clone();
            input.update(cx, |state, cx| state.set_value(arg, window, cx));
            cx.notify();
            true
        }
        _ => {
            app.devtools_hub.action_error = Some(format!("unknown-mount-action:{action}"));
            false
        }
    }
}


/// Quiet / Obsidian 接入弹窗验证命令：open / close / retry / select:<ix|path> /
/// manual:<path> / confirm；全部走真实选择与校验路径，仅用于 --features devtools。
fn apply_picker_command(
    app: &mut AppView,
    key: &str,
    value: &str,
    window: &mut gpui_kit::Window,
    cx: &mut Context<AppView>,
) -> bool {
    let raw = value.trim();
    let (action, arg) = raw.split_once(':').unwrap_or((raw, ""));
    match (key, action.trim().to_ascii_lowercase().as_str()) {
        ("quiet_picker", "open" | "1" | "true" | "show") => {
            app.open_quiet_repo_picker(window, cx)
        }
        ("quiet_picker", "close" | "0" | "false" | "hide") => {
            app.close_quiet_repo_picker(window, cx)
        }
        ("quiet_picker", "retry") => app.retry_quiet_repo_picker(cx),
        ("quiet_picker", "confirm" | "connect" | "submit") => {
            app.confirm_quiet_repo_picker(window, cx)
        }
        ("quiet_picker", "select") => app.select_quiet_repo_picker(arg, cx),
        ("quiet_picker", "manual") if !arg.trim().is_empty() => {
            app.apply_quiet_repo_manual_selection(PathBuf::from(arg.trim()), cx)
        }
        ("obsidian_picker", "open" | "1" | "true" | "show") => {
            app.open_obsidian_picker(window, cx)
        }
        ("obsidian_picker", "close" | "0" | "false" | "hide") => {
            app.close_obsidian_picker(window, cx)
        }
        ("obsidian_picker", "confirm" | "connect" | "submit") => {
            app.confirm_obsidian_picker(window, cx)
        }
        ("obsidian_picker", "select") => app.select_obsidian_picker(arg, cx),
        ("obsidian_picker", "manual") if !arg.trim().is_empty() => {
            app.apply_obsidian_manual_selection(PathBuf::from(arg.trim()), cx)
        }
        _ => {
            app.devtools_hub.action_error = Some(format!("unknown-picker-action:{key}:{raw}"));
            return false;
        }
    }
    true
}

pub(super) fn apply_mount_command(
    app: &mut AppView,
    key: &str,
    value: &str,
    window: &mut gpui_kit::Window,
    cx: &mut Context<AppView>,
) -> bool {
    match key {
        "mount" | "ext_mount" => apply_mount(app, value, window, cx),
        "ext_repo" => apply_ext_repo(app, value, window, cx),
        "quiet_picker" | "obsidian_picker" => apply_picker_command(app, key, value, window, cx),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn parses_all_presets_and_aliases() {
        assert_eq!(parse_preset(""), Some(FolderPreset::Any));
        assert_eq!(parse_preset("folder"), Some(FolderPreset::Any));
        assert_eq!(parse_preset("LOGSEQ"), Some(FolderPreset::Logseq));
        assert_eq!(parse_preset("siyuan"), Some(FolderPreset::SiYuan));
        assert_eq!(parse_preset("screenshots"), Some(FolderPreset::Screenshots));
        assert_eq!(parse_preset("telegram"), Some(FolderPreset::Telegram));
        assert_eq!(parse_preset("未知"), None);
        assert_eq!(parse_preset("思源"), Some(FolderPreset::SiYuan));
        assert_eq!(parse_preset("截图"), Some(FolderPreset::Screenshots));
        assert_eq!(parse_preset("已另存"), Some(FolderPreset::Telegram));
    }

    #[::core::prelude::v1::test]
    fn splits_action_arg_with_colon_or_equals() {
        assert_eq!(split_action("open:logseq"), ("open", "logseq"));
        assert_eq!(split_action("preset=telegram"), ("preset", "telegram"));
        assert_eq!(split_action("submit"), ("submit", ""));
        assert_eq!(split_action("inject:/tmp/a:b"), ("inject", "/tmp/a:b"));
    }
}
