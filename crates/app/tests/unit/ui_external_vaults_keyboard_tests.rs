use super::*;

#[::core::prelude::v1::test]
fn obsidian_picker_modal_closes_on_escape_and_swallows_delete_keys() {
    // Esc：Obsidian 选择器被置为关闭，且按键被消费。
    let (mut repo, mut obsidian) = (false, true);
    assert!(apply_quiet_picker_key(&mut repo, &mut obsidian, "escape"));
    assert!(!obsidian, "Esc 必须关闭 Obsidian 选择器");
    assert!(!repo);

    // 删除键、空格、回车、翻页与普通字符都必须被吞掉，弹窗保持打开。
    for key in [
        "delete",
        "backspace",
        "space",
        "enter",
        "pagedown",
        "home",
        "z",
    ] {
        let (mut repo, mut obsidian) = (false, true);
        assert!(
            apply_quiet_picker_key(&mut repo, &mut obsidian, key),
            "key={key} 不得穿透"
        );
        assert!(obsidian, "key={key} 不应关闭弹窗");
    }

    // 两个选择器都未打开时才放行正常快捷键。
    let (mut repo, mut obsidian) = (false, false);
    assert!(!apply_quiet_picker_key(&mut repo, &mut obsidian, "delete"));

    // 旧的 Quiet 仓库选择器仍保持 Esc 关闭、其余吞掉。
    let (mut repo, mut obsidian) = (true, false);
    assert!(apply_quiet_picker_key(&mut repo, &mut obsidian, "escape"));
    assert!(!repo);
    let (mut repo, mut obsidian) = (true, false);
    assert!(apply_quiet_picker_key(&mut repo, &mut obsidian, "delete"));
    assert!(repo);
}

#[::core::prelude::v1::test]
fn global_search_shortcut_opens_from_every_view_with_cmd_or_ctrl() {
    use super::{
        GlobalSearchShortcut, GlobalKeyMods, SearchShortcutView,
        global_search_shortcut_for_view,
    };
    let cmd = GlobalKeyMods {
        platform: true,
        ..Default::default()
    };
    let ctrl = GlobalKeyMods {
        control: true,
        ..Default::default()
    };
    for view in [
        SearchShortcutView::StartupNoFocus,
        SearchShortcutView::List,
        SearchShortcutView::Gallery,
        SearchShortcutView::Reader,
        SearchShortcutView::ExternalRepo,
    ] {
        for mods in [cmd, ctrl] {
            // 无子控件聚焦 / 各主视图：未打开时稳定拉起。
            assert_eq!(
                global_search_shortcut_for_view(view, "k", mods, false, false, false),
                GlobalSearchShortcut::Open,
                "view={view:?} mods={mods:?}"
            );
            // 已打开时再按一次立即关闭（不吞搜索框自己的关闭快捷键）。
            assert_eq!(
                global_search_shortcut_for_view(view, "k", mods, true, false, false),
                GlobalSearchShortcut::Close,
                "view={view:?} mods={mods:?}"
            );
        }
        // 大写 Key 名（部分平台修饰键下会传大写）同样识别。
        assert_eq!(
            global_search_shortcut_for_view(view, "K", cmd, false, false, false),
            GlobalSearchShortcut::Open
        );
    }
}

#[::core::prelude::v1::test]
fn global_search_shortcut_yields_only_to_settings_modal_and_ime_composition() {
    use super::{GlobalSearchShortcut, GlobalKeyMods, global_search_shortcut_action};
    let cmd = GlobalKeyMods {
        platform: true,
        ..Default::default()
    };
    let ctrl = GlobalKeyMods {
        control: true,
        ..Default::default()
    };
    for mods in [cmd, ctrl] {
        // 独立设置大弹窗打开：避让。
        assert_eq!(
            global_search_shortcut_action("k", mods, false, true, false),
            GlobalSearchShortcut::Ignore
        );
        // 系统输入法组字中：避让，不抢候选键。
        assert_eq!(
            global_search_shortcut_action("k", mods, false, false, true),
            GlobalSearchShortcut::Ignore
        );
        // 面板已打开时仍关闭（输入法组字也不吞关闭快捷键）。
        assert_eq!(
            global_search_shortcut_action("k", mods, true, false, true),
            GlobalSearchShortcut::Close
        );
        // 修饰键组合不符：忽略。
        let alt = GlobalKeyMods { alt: true, ..mods };
        let shift = GlobalKeyMods { shift: true, ..mods };
        let bare = GlobalKeyMods::default();
        for bad in [alt, shift, bare] {
            assert_eq!(
                global_search_shortcut_action("k", bad, false, false, false),
                GlobalSearchShortcut::Ignore
            );
        }
        assert_eq!(
            global_search_shortcut_action("j", mods, false, false, false),
            GlobalSearchShortcut::Ignore
        );
    }
}

#[path = "shortcut_boundary.rs"]
mod shortcut_boundary;
