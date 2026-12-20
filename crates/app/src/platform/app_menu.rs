//! macOS 顶部应用菜单模型与原生注册：关于 / 检查更新 / 设置 / 隐藏 / 退出。
//!
//! - 纯菜单模型（顺序、中英文文案、快捷键）跨平台可单测；
//! - 原生菜单只在 macOS 上通过 GPUI `App::set_menus` 注册，并把动作挂到
//!   `App::on_action` 全局监听，窗口关闭到 Dock 后菜单仍可用；
//! - Windows / Linux / wasm 的 `install` / `refresh` 为空操作，不注册 GPUI 快捷键，
//!   避免影响这些平台既有的键盘分发。

#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use crate::i18n::{self, Lang};
use crate::keymap::{self, Chord};

/// 菜单项动作标识（与平台动作类型一一对应）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AppMenuAction {
    About,
    CheckUpdates,
    Settings,
    Hide,
    HideOthers,
    ShowAll,
    Quit,
}

/// 菜单项的纯数据描述（便于测试顺序、文案与快捷键一致性）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AppMenuEntry {
    Separator,
    Item {
        id: AppMenuAction,
        label: String,
        /// GPUI keymap 语法（如 `cmd-,`、`cmd-q`）；`None` 表示无快捷键。
        keystroke: Option<String>,
    },
}

pub(crate) const HIDE_KEYSTROKE: &str = "cmd-h";
pub(crate) const HIDE_OTHERS_KEYSTROKE: &str = "alt-cmd-h";
pub(crate) const QUIT_KEYSTROKE: &str = "cmd-q";

/// 生成 macOS 顶部「Fullfold」应用菜单的完整条目（`关于 / 检查更新 / 设置 / 隐藏 / 退出`）。
pub(crate) fn menu_entries(
    lang: Lang,
    app_name: &str,
    settings_keystroke: Option<&str>,
) -> Vec<AppMenuEntry> {
    let localized = |zh: &'static str| {
        i18n::translate_for(lang, zh).replace("{app}", app_name)
    };
    vec![
        AppMenuEntry::Item {
            id: AppMenuAction::About,
            label: localized("关于 {app}"),
            keystroke: None,
        },
        AppMenuEntry::Item {
            id: AppMenuAction::CheckUpdates,
            label: i18n::translate_for(lang, "检查更新…").to_string(),
            keystroke: None,
        },
        AppMenuEntry::Separator,
        AppMenuEntry::Item {
            id: AppMenuAction::Settings,
            label: i18n::translate_for(lang, "设置…").to_string(),
            keystroke: settings_keystroke.map(str::to_string),
        },
        AppMenuEntry::Separator,
        AppMenuEntry::Item {
            id: AppMenuAction::Hide,
            label: localized("隐藏 {app}"),
            keystroke: Some(HIDE_KEYSTROKE.to_string()),
        },
        AppMenuEntry::Item {
            id: AppMenuAction::HideOthers,
            label: i18n::translate_for(lang, "隐藏其他").to_string(),
            keystroke: Some(HIDE_OTHERS_KEYSTROKE.to_string()),
        },
        AppMenuEntry::Item {
            id: AppMenuAction::ShowAll,
            label: i18n::translate_for(lang, "全部显示").to_string(),
            keystroke: None,
        },
        AppMenuEntry::Separator,
        AppMenuEntry::Item {
            id: AppMenuAction::Quit,
            label: localized("退出 {app}"),
            keystroke: Some(QUIT_KEYSTROKE.to_string()),
        },
    ]
}

/// 把快捷键真相源的 [`Chord`] 转为 GPUI `KeyBinding` 接受的 macOS 语法。
pub(crate) fn chord_to_gpui_keystroke(chord: &Chord) -> Option<String> {
    if chord.key.is_empty() || chord.key.contains('-') {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    if chord.ctrl {
        parts.push("ctrl");
    }
    if chord.alt {
        parts.push("alt");
    }
    if chord.shift {
        parts.push("shift");
    }
    if chord.mod_key {
        parts.push("cmd");
    }
    parts.push(chord.key.as_str());
    Some(parts.join("-"))
}

/// 当前生效的「设置…」快捷键（跟随 `settings.open` 自定义改键，展示与触发同源）。
pub(crate) fn settings_keystroke_from_overrides(
    overrides: &std::collections::BTreeMap<String, String>,
) -> Option<String> {
    keymap::effective_chord_with("settings.open", overrides)
        .and_then(|chord| chord_to_gpui_keystroke(&chord))
}

#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn current_settings_keystroke() -> Option<String> {
    keymap::effective_chord("settings.open").and_then(|chord| chord_to_gpui_keystroke(&chord))
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;
    use std::any::TypeId;

    use gpui_kit::{Action, App, KeyBinding, Menu, MenuItem};

    use crate::app::run::{MainMenuCommand, dispatch_main_menu_command};
    use crate::edition;
    use crate::ui::settings_modal::SettingsTab;

    gpui_kit::actions!(
        fullfold_app_menu,
        [
            AboutFullfold,
            CheckUpdates,
            OpenSettings,
            HideFullfold,
            HideOthers,
            ShowAllApps,
            QuitFullfold
        ]
    );

    fn menu_item_for(id: AppMenuAction, label: String) -> MenuItem {
        match id {
            AppMenuAction::About => MenuItem::action(label, AboutFullfold),
            AppMenuAction::CheckUpdates => MenuItem::action(label, CheckUpdates),
            AppMenuAction::Settings => MenuItem::action(label, OpenSettings),
            AppMenuAction::Hide => MenuItem::action(label, HideFullfold),
            AppMenuAction::HideOthers => MenuItem::action(label, HideOthers),
            AppMenuAction::ShowAll => MenuItem::action(label, ShowAllApps),
            AppMenuAction::Quit => MenuItem::action(label, QuitFullfold),
        }
    }

    fn menu_entries_now() -> Vec<AppMenuEntry> {
        let settings_keystroke = current_settings_keystroke();
        menu_entries(
            crate::i18n::lang(),
            edition::current().app_name(),
            settings_keystroke.as_deref(),
        )
    }

    fn build_menu() -> Menu {
        let items = menu_entries_now()
            .into_iter()
            .map(|entry| match entry {
                AppMenuEntry::Separator => MenuItem::separator(),
                AppMenuEntry::Item { id, label, .. } => menu_item_for(id, label),
            })
            .collect::<Vec<_>>();
        Menu::new(edition::current().app_name()).items(items)
    }

    fn is_menu_action(action: &dyn Action) -> bool {
        let id = action.as_any().type_id();
        [
            TypeId::of::<AboutFullfold>(),
            TypeId::of::<CheckUpdates>(),
            TypeId::of::<OpenSettings>(),
            TypeId::of::<HideFullfold>(),
            TypeId::of::<HideOthers>(),
            TypeId::of::<ShowAllApps>(),
            TypeId::of::<QuitFullfold>(),
        ]
        .contains(&id)
    }

    fn menu_bindings(cx: &App) -> Vec<KeyBinding> {
        let mut bindings = Vec::new();
        for entry in menu_entries_now() {
            let AppMenuEntry::Item {
                id,
                keystroke: Some(keystroke),
                ..
            } = entry
            else {
                continue;
            };
            let loaded = match id {
                AppMenuAction::Settings => {
                    KeyBinding::load(&keystroke, Box::new(OpenSettings), None, false, None, cx)
                }
                AppMenuAction::Hide => {
                    KeyBinding::load(&keystroke, Box::new(HideFullfold), None, false, None, cx)
                }
                AppMenuAction::HideOthers => {
                    KeyBinding::load(&keystroke, Box::new(HideOthers), None, false, None, cx)
                }
                AppMenuAction::Quit => {
                    KeyBinding::load(&keystroke, Box::new(QuitFullfold), None, false, None, cx)
                }
                AppMenuAction::About | AppMenuAction::CheckUpdates | AppMenuAction::ShowAll => {
                    continue;
                }
            };
            if let Ok(binding) = loaded {
                bindings.push(binding);
            }
        }
        bindings
    }

    /// 启动时注册全局菜单动作监听（窗口关闭后仍存活）并设置初始菜单。
    pub(super) fn install(cx: &mut App) {
        cx.on_action(|_: &AboutFullfold, cx| {
            dispatch_main_menu_command(cx, MainMenuCommand::OpenSettings(SettingsTab::About));
        });
        cx.on_action(|_: &CheckUpdates, cx| {
            dispatch_main_menu_command(cx, MainMenuCommand::CheckUpdates);
        });
        cx.on_action(|_: &OpenSettings, cx| {
            dispatch_main_menu_command(cx, MainMenuCommand::OpenSettings(SettingsTab::General));
        });
        cx.on_action(|_: &HideFullfold, cx| cx.hide());
        cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
        cx.on_action(|_: &ShowAllApps, cx| cx.unhide_other_apps());
        cx.on_action(|_: &QuitFullfold, cx| cx.quit());
        refresh(cx);
    }

    /// 语言、改键或窗口重建后刷新菜单与 GPUI 键位（只替换本菜单自己注册的绑定，
    /// 保留 gpui-component 等既有键位）。
    pub(super) fn refresh(cx: &mut App) {
        let existing: Vec<KeyBinding> =
            cx.key_bindings().borrow().bindings().cloned().collect();
        let kept: Vec<KeyBinding> = existing
            .into_iter()
            .filter(|binding| !is_menu_action(binding.action()))
            .collect();
        let bindings = menu_bindings(cx);
        cx.clear_key_bindings();
        cx.bind_keys(kept.into_iter().chain(bindings));
        cx.set_menus(vec![build_menu()]);
    }
}

/// 安装 macOS 顶部应用菜单（其它平台为空操作）。
pub(crate) fn install(cx: &mut gpui_kit::App) {
    #[cfg(target_os = "macos")]
    macos::install(cx);
    #[cfg(not(target_os = "macos"))]
    let _ = cx;
}

/// 刷新菜单文案与快捷键（语言切换、改键后调用；其它平台为空操作）。
pub(crate) fn refresh(cx: &mut gpui_kit::App) {
    #[cfg(target_os = "macos")]
    macos::refresh(cx);
    #[cfg(not(target_os = "macos"))]
    let _ = cx;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn zh_cn_menu_matches_confirmed_structure_and_order() {
        let entries = menu_entries(Lang::ZhCn, "Fullfold", Some("cmd-,"));
        let labels: Vec<_> = entries
            .iter()
            .map(|entry| match entry {
                AppMenuEntry::Separator => "---".to_string(),
                AppMenuEntry::Item { label, .. } => label.clone(),
            })
            .collect();
        assert_eq!(
            labels,
            vec![
                "关于 Fullfold",
                "检查更新…",
                "---",
                "设置…",
                "---",
                "隐藏 Fullfold",
                "隐藏其他",
                "全部显示",
                "---",
                "退出 Fullfold",
            ]
        );
        let shortcuts: Vec<_> = entries
            .iter()
            .filter_map(|entry| match entry {
                AppMenuEntry::Item {
                    id, keystroke, ..
                } => Some((*id, keystroke.clone())),
                AppMenuEntry::Separator => None,
            })
            .collect();
        assert_eq!(
            shortcuts,
            vec![
                (AppMenuAction::About, None),
                (AppMenuAction::CheckUpdates, None),
                (AppMenuAction::Settings, Some("cmd-,".to_string())),
                (AppMenuAction::Hide, Some("cmd-h".to_string())),
                (
                    AppMenuAction::HideOthers,
                    Some("alt-cmd-h".to_string())
                ),
                (AppMenuAction::ShowAll, None),
                (AppMenuAction::Quit, Some("cmd-q".to_string())),
            ]
        );
    }

    #[test]
    fn english_menu_tracks_app_name_and_language() {
        let entries = menu_entries(Lang::En, "Fullfold", Some("cmd-,"));
        let labels: Vec<_> = entries
            .iter()
            .filter_map(|entry| match entry {
                AppMenuEntry::Item { label, .. } => Some(label.as_str()),
                AppMenuEntry::Separator => None,
            })
            .collect();
        assert_eq!(
            labels,
            vec![
                "About Fullfold",
                "Check for Updates…",
                "Settings…",
                "Hide Fullfold",
                "Hide Others",
                "Show All",
                "Quit Fullfold",
            ]
        );
        let dev = menu_entries(Lang::ZhCn, "Fullfold Dev", Some("cmd-,"));
        assert_eq!(
            match &dev[0] {
                AppMenuEntry::Item { label, .. } => label.as_str(),
                _ => "",
            },
            "关于 Fullfold Dev"
        );
    }

    #[test]
    fn settings_shortcut_follows_keymap_default_and_overrides() {
        let empty = BTreeMap::new();
        assert_eq!(
            settings_keystroke_from_overrides(&empty).as_deref(),
            Some("cmd-,")
        );

        let mut custom = BTreeMap::new();
        custom.insert("settings.open".to_string(), "mod+alt+p".to_string());
        assert_eq!(
            settings_keystroke_from_overrides(&custom).as_deref(),
            Some("alt-cmd-p")
        );

        // 自定义快捷键后菜单展示与真实触发都使用同一转换结果。
        let entries = menu_entries(
            Lang::ZhCn,
            "Fullfold",
            settings_keystroke_from_overrides(&custom).as_deref(),
        );
        let settings_item = entries
            .iter()
            .find(|entry| matches!(entry, AppMenuEntry::Item { id: AppMenuAction::Settings, .. }))
            .expect("菜单包含设置项");
        match settings_item {
            AppMenuEntry::Item { keystroke, .. } => {
                assert_eq!(keystroke.as_deref(), Some("alt-cmd-p"));
            }
            _ => unreachable!(),
        }
    }

    #[test]
    fn chord_conversion_handles_modifiers_and_rejects_invalid_keys() {
        let chord = Chord::parse("mod+shift+,").expect("解析快捷键");
        assert_eq!(
            chord_to_gpui_keystroke(&chord).as_deref(),
            Some("shift-cmd-,")
        );
        let chord = Chord::parse("ctrl+mod+q").expect("解析快捷键");
        assert_eq!(chord_to_gpui_keystroke(&chord).as_deref(), Some("ctrl-cmd-q"));
        let impossible = Chord::parse("mod+-").expect("解析快捷键");
        assert_eq!(chord_to_gpui_keystroke(&impossible), None);
        let empty = Chord {
            mod_key: true,
            ctrl: false,
            alt: false,
            shift: false,
            key: String::new(),
        };
        assert_eq!(chord_to_gpui_keystroke(&empty), None);
    }
}
