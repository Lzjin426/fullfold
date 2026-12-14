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
