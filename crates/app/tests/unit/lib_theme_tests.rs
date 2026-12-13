use super::ThemePref;

fn resolved(pref: ThemePref, system_dark: bool) -> bool {
    match pref {
        ThemePref::Light => false,
        ThemePref::Dark => true,
        ThemePref::System => system_dark,
    }
}

#[test]
fn cycle_skips_system_step_when_it_looks_identical() {
    // 深色系统 + 深色：下一档 System 仍是深色，必须直接切到 Light。
    assert_eq!(ThemePref::Dark.next_visible(true, true), ThemePref::Light);
    // 浅色系统 + 深色：System 变成浅色，正是可见的一次切换。
    assert_eq!(
        ThemePref::Dark.next_visible(true, false),
        ThemePref::System
    );
    assert_eq!(ThemePref::System.next_visible(true, true), ThemePref::Light);
    assert_eq!(
        ThemePref::System.next_visible(false, false),
        ThemePref::Dark
    );
    assert_eq!(ThemePref::Light.next_visible(false, true), ThemePref::Dark);
    assert_eq!(ThemePref::Light.next_visible(false, false), ThemePref::Dark);
}

#[test]
fn every_single_click_changes_appearance() {
    for (current, dark_now) in [
        (ThemePref::Light, false),
        (ThemePref::Dark, true),
        (ThemePref::System, false),
        (ThemePref::System, true),
    ] {
        for system_dark in [false, true] {
            if resolved(current, system_dark) != dark_now {
                continue;
            }
            let next = current.next_visible(dark_now, system_dark);
            assert_ne!(
                resolved(next, system_dark),
                dark_now,
                "{current:?}（system_dark={system_dark}）一次点击必须产生可见变化"
            );
        }
    }
}
