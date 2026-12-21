//! macOS 应用菜单快捷键路由与展示谓词的跨平台单测（由 `platform::app_menu` 挂载）。

use crate::keymap::KeyMods;
use crate::platform::app_menu::{
    AppMenuShortcut, MENU_DISPLAY_ONLY_CONTEXT, classify_app_menu_shortcut,
};

#[test]
fn menu_shortcut_classifier_respects_macos_settings_chord_and_modifiers() {
    let mods = |platform, control, alt, shift| KeyMods {
        control,
        platform,
        alt,
        shift,
    };
    let cmd = mods(true, false, false, false);
    let cmd_alt = mods(true, false, true, false);
    // 设置快捷键跟随 settings.open 命中结果（含自定义改键），设置已打开时由路由关闭。
    assert_eq!(
        classify_app_menu_shortcut(",", cmd, true, false, true),
        Some(AppMenuShortcut::ToggleSettings)
    );
    assert_eq!(
        classify_app_menu_shortcut("p", cmd_alt, true, false, true),
        Some(AppMenuShortcut::ToggleSettings)
    );
    assert_eq!(
        classify_app_menu_shortcut(",", cmd, true, false, false),
        None
    );
    assert_eq!(
        classify_app_menu_shortcut("h", cmd, true, false, false),
        Some(AppMenuShortcut::Hide)
    );
    assert_eq!(
        classify_app_menu_shortcut("H", cmd, true, false, false),
        Some(AppMenuShortcut::Hide)
    );
    assert_eq!(
        classify_app_menu_shortcut("h", cmd_alt, true, false, false),
        Some(AppMenuShortcut::HideOthers)
    );
    // 非 macOS、长按连发与多余修饰键均不触发。
    assert_eq!(
        classify_app_menu_shortcut("h", cmd, false, false, false),
        None
    );
    assert_eq!(
        classify_app_menu_shortcut("h", cmd, true, true, false),
        None
    );
    assert_eq!(
        classify_app_menu_shortcut("h", mods(false, true, false, false), true, false, false),
        None
    );
    assert_eq!(
        classify_app_menu_shortcut("h", mods(true, true, false, false), true, false, false),
        None
    );
    assert_eq!(
        classify_app_menu_shortcut("h", mods(true, false, false, true), true, false, false),
        None
    );
    assert_eq!(
        classify_app_menu_shortcut("q", cmd, true, false, false),
        None,
        "⌘Q 必须由 exit_shortcut 退出保护路径单独处理"
    );
}

#[test]
fn menu_display_only_context_matches_menu_defaults_but_not_app_runtime_context() {
    use gpui_kit::{KeyBindingContextPredicate, KeyContext, OperatingSystem};
    let predicate =
        KeyBindingContextPredicate::parse(MENU_DISPLAY_ONLY_CONTEXT).expect("菜单展示谓词可解析");
    // macOS 原生菜单创建时用 Workspace/Pane/Editor 默认上下文匹配展示快捷键。
    let mut menu_context = KeyContext::new_with_defaults(OperatingSystem::Mac);
    menu_context.add("Workspace");
    menu_context.add("Pane");
    menu_context.add("Editor");
    assert!(predicate.eval(&[menu_context]));
    // 应用主窗口运行期只有 OS 默认上下文（不设置 Workspace），绑定永不参与分发。
    let runtime_context = KeyContext::new_with_defaults(OperatingSystem::Mac);
    assert!(!predicate.eval(&[runtime_context]));
}
