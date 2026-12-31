//! macOS 原生菜单命令映射与更新结果模态弹窗的跨平台回归（不启动窗口/GUI）。

use super::{
    MainMenuCommand, MainMenuDispatchPlan, MainMenuEffect, main_menu_effect,
    plan_main_menu_dispatch,
};
use crate::app::update::{
    UpdateCheckGate, manual_update_check_notice, update_check_gate,
};
use crate::state::update::{UpdateDialogFocus, UpdateDialogState};
use crate::ui::settings_modal::SettingsTab;
use crate::update::{
    MenuUpdateFeedback, Offer, ReleaseNoteBlock, ReleaseNoteSpan, State, UpdateDialogAction, UpdateDialogKeyCommand,
    UpdateDialogModel, UpdateDialogVisual, menu_update_feedback, menu_update_started_feedback,
    parse_release_notes, release_notes_plain_text, update_dialog_key_command,
};

fn sample_offer(notes: Option<&str>) -> Offer {
    Offer {
        version: "0.9.9".to_string(),
        tag: "v0.9.9".to_string(),
        asset: crate::update::Asset {
            name: "Fullfold-v0.9.9-windows-x64-setup.exe".to_string(),
            url: "https://example.invalid/setup.exe".to_string(),
            size: Some(1024),
        },
        sums_url: "https://example.invalid/SHA256SUMS.txt".to_string(),
        notes: notes.map(str::to_string),
        page_url: None,
    }
}

fn dialog_model(model: MenuUpdateFeedback) -> UpdateDialogModel {
    match model {
        MenuUpdateFeedback::Dialog(model) => model,
        other => panic!("expected dialog, got {other:?}"),
    }
}

fn assert_clean_plain_text(text: &str) {
    assert!(!text.contains("**"), "raw bold marker leaked: {text}");
    assert!(!text.contains("__"), "raw bold marker leaked: {text}");
    assert!(!text.contains('`'), "raw backtick leaked: {text}");
    assert!(!text.contains("<!--"), "raw HTML comment leaked: {text}");
    for line in text.lines() {
        let trimmed = line.trim_start();
        assert!(!trimmed.starts_with("# "), "raw heading marker leaked: {line}");
        assert!(!trimmed.starts_with("## "), "raw heading marker leaked: {line}");
        assert!(!trimmed.starts_with("- "), "raw bullet marker leaked: {line}");
        assert!(!trimmed.starts_with("* "), "raw bullet marker leaked: {line}");
        assert!(!trimmed.starts_with("+ "), "raw bullet marker leaked: {line}");
    }
}

const RICH_NOTES: &str = r#"<!-- internal draft -->
## 亮点
- 支持 **粗体** 与 `行内代码`
* 查看 [发布说明](https://example.com/releases)
+ 修复 __下划线粗体__ 解析
  - 二级缩进项

### 修复
1. 修复菜单跳转
2) 保留页面与滚动

段落一
段落一续行

段落二含裸链接 https://example.com/changelog。
> 引用段落
```rust
fn update() {}
```
<div>HTML 行</div>
"#;

#[::core::prelude::v1::test]
fn check_updates_menu_command_checks_directly_without_opening_settings() {
    // 原生菜单「检查更新…」必须直接发起手动检查，并保持当前页面（不自动跳设置/关于页）。
    assert_eq!(
        main_menu_effect(MainMenuCommand::CheckUpdates),
        MainMenuEffect {
            open_settings: None,
            manual_update_check: true,
        }
    );
    // 「设置…」/「关于」菜单只打开对应设置页，不触发更新检查。
    for tab in [SettingsTab::General, SettingsTab::About] {
        assert_eq!(
            main_menu_effect(MainMenuCommand::OpenSettings(tab)),
            MainMenuEffect {
                open_settings: Some(tab),
                manual_update_check: false,
            }
        );
    }
    // 直接检查入口与菜单派发同源，不再走设置页检查入口。
    let run_src = include_str!("../../src/app/run.rs");
    assert!(
        run_src.contains("view.check_updates_from_menu(cx);"),
        "菜单检查必须走 check_updates_from_menu"
    );
    let update_src = include_str!("../../src/app/update.rs");
    let menu_fn = update_src
        .split_once("pub(crate) fn show_menu_update_feedback")
        .map(|(_, tail)| {
            tail.split_once("/// 启动时静默检查一次新版本")
                .map(|(body, _)| body)
                .unwrap_or(tail)
        })
        .unwrap_or("");
    assert!(!menu_fn.trim().is_empty());
    for forbidden in [
        "open_settings",
        "set_nav",
        "navigation.",
        "collection.",
        "clip_reader",
        "window_controls",
    ] {
        assert!(
            !menu_fn.contains(forbidden),
            "菜单更新反馈不得改动页面上下文：{forbidden}"
        );
    }
    let dialog_src = include_str!("../../src/ui/update_dialog.rs");
    assert!(
        !dialog_src.contains("open_settings"),
        "更新结果弹窗交互不得打开设置页"
    );
    assert!(
        dialog_src.contains("close_update_dialog_without_window")
            || update_src.contains("close_update_dialog_without_window"),
        "菜单重新检查替换弹窗时保留外层焦点上下文"
    );
}

#[::core::prelude::v1::test]
fn active_window_menu_command_defers_until_window_is_restored() {
    // 旧行为：窗口活跃时在全局 action 监听里同步 handle.update，窗口正被 GPUI 取出 →
    // "window not found" 被静默吞掉；修复后必须先 defer 到 effect flush 之后。
    assert_eq!(
        plan_main_menu_dispatch(true),
        MainMenuDispatchPlan::DeferThenApplyToWindow
    );
    // 无主窗（关窗到 Dock）走重建后执行，重建后同样由 apply_main_menu_command 给出反馈。
    assert_eq!(
        plan_main_menu_dispatch(false),
        MainMenuDispatchPlan::ReopenThenApply
    );
}

#[::core::prelude::v1::test]
fn menu_update_feedback_maps_all_outcomes_to_toast_or_shared_dialog() {
    // 检查中 / 已是最新：仍用轻提示，不弹模态层。
    assert_eq!(
        menu_update_started_feedback(),
        MenuUpdateFeedback::Toast("正在检查更新…".to_string())
    );
    assert_eq!(
        menu_update_feedback(&State::Current),
        Some(MenuUpdateFeedback::Toast("已是最新版本".to_string()))
    );

    // 失败：居中弹窗说明人话原因，主按钮重试、次按钮稍后，默认聚焦稍后。
    let failed = dialog_model(
        menu_update_feedback(&State::Failed(
            "Network Error: timed out connecting to update server".to_string(),
        ))
        .expect("失败必须给出可见反馈"),
    );
    assert_eq!(failed.title, "检查更新失败");
    assert_eq!(failed.visual, UpdateDialogVisual::Failed);
    assert!(failed.subtitle.contains(env!("CARGO_PKG_VERSION")), "{}", failed.subtitle);
    assert!(failed.message.as_deref().unwrap_or("").contains("无法连接更新服务器"));
    assert!(failed.hint.as_deref().unwrap_or("").contains("本地资料库"));
    assert_eq!(failed.primary_label, "重试");
    assert_eq!(failed.secondary_label, "稍后");
    assert_eq!(failed.action, UpdateDialogAction::RetryCheck);
    assert!(failed.notes.is_none());

    // 发现新版本：标题只放版本，副标题放当前版本 + 安装包大小；
    // 更新说明是结构化块，提示语独立成行，绝不混入 notes。
    let available = dialog_model(
        menu_update_feedback(&State::Available(sample_offer(Some(
            "  - 修复菜单跳转\n- 新增更新反馈卡片  ",
        ))))
        .expect("发现新版本必须给出可见反馈"),
    );
    assert_eq!(available.title, "发现新版本 v0.9.9");
    assert_eq!(
        available.subtitle,
        format!("当前版本 v{} · 安装包 1 KB", env!("CARGO_PKG_VERSION"))
    );
    assert_eq!(available.visual, UpdateDialogVisual::Available);
    assert_eq!(available.action, UpdateDialogAction::DownloadUpdate);
    assert_eq!(available.primary_label, "下载更新");
    assert_eq!(available.secondary_label, "稍后");
    assert_eq!(
        available.hint.as_deref(),
        Some("是否更新由你决定，点击『下载更新』后才会开始下载，不会自动安装。")
    );
    let notes = available.notes.expect("available 必须携带 notes 列表");
    assert_eq!(notes.len(), 2);
    let plain = release_notes_plain_text(&notes);
    assert_eq!(plain, "• 修复菜单跳转\n• 新增更新反馈卡片");

    // 无更新说明：空列表由组件渲染为「暂无更新说明」，不编造文案。
    let empty = dialog_model(menu_update_feedback(&State::Available(sample_offer(None))).unwrap());
    assert_eq!(empty.notes.as_deref(), Some(&[][..]));
    assert_eq!(release_notes_plain_text(empty.notes.as_deref().unwrap()), "");

    // 已就绪 / 待手动安装 / 安装失败：统一同一套弹窗样式与明确动作。
    let installer = std::path::PathBuf::from("/tmp/Fullfold-v0.9.9.dmg");
    let staged = dialog_model(
        menu_update_feedback(&State::Staged {
            version: "0.9.9".to_string(),
            path: installer.clone(),
        })
        .unwrap(),
    );
    assert_eq!(staged.visual, UpdateDialogVisual::Staged);
    assert_eq!(staged.action, UpdateDialogAction::RestartUpdate);
    assert_eq!(staged.primary_label, "立即重启更新");
    assert!(staged.title.contains("0.9.9"));
    assert!(staged.hint.as_deref().unwrap_or("").contains("不会自动更新"));

    let ready = dialog_model(
        menu_update_feedback(&State::Ready {
            version: "0.9.9".to_string(),
            path: installer.clone(),
        })
        .unwrap(),
    );
    assert_eq!(ready.visual, UpdateDialogVisual::Staged);
    assert_eq!(ready.action, UpdateDialogAction::OpenInstaller);
    assert_eq!(ready.primary_label, "打开安装包");
    assert!(ready.hint.as_deref().unwrap_or("").contains("不会自动安装"));

    let install_failed = dialog_model(
        menu_update_feedback(&State::InstallFailed {
            version: "0.9.9".to_string(),
            path: installer,
            message: "无法启动安装程序（可能被系统拦截）".to_string(),
        })
        .unwrap(),
    );
    assert_eq!(install_failed.visual, UpdateDialogVisual::Failed);
    assert_eq!(install_failed.action, UpdateDialogAction::RetryInstall);
    assert_eq!(install_failed.primary_label, "重试安装");
    assert!(install_failed.message.as_deref().unwrap_or("").contains("安装程序"));
    assert!(install_failed.hint.as_deref().unwrap_or("").contains("本地资料库"));

    // 进行中/静默状态不额外打扰（Current 走轻提示，其余返回 None）。
    for state in [
        State::Idle,
        State::Checking,
        State::Downloading {
            offer: sample_offer(None),
            received: 1,
            total: Some(2),
        },
        State::Verifying {
            offer: sample_offer(None),
        },
        State::Installing {
            version: "0.9.9".to_string(),
            path: std::path::PathBuf::from("/tmp/Fullfold-v0.9.9.dmg"),
        },
        State::Restarting {
            version: "0.9.9".to_string(),
        },
    ] {
        assert_eq!(menu_update_feedback(&state), None, "state={state:?}");
    }
}

#[::core::prelude::v1::test]
fn release_notes_parser_sanitizes_markdown_variants_and_junk() {
    assert!(parse_release_notes(None).is_empty());
    assert!(parse_release_notes(Some("  \n\t ")).is_empty());
    assert!(parse_release_notes(Some("<!-- only comment -->\n\n")).is_empty());
    assert!(parse_release_notes(Some("---\n***\n___\n")).is_empty());

    let blocks = parse_release_notes(Some(RICH_NOTES));
    assert!(blocks.iter().any(|b| matches!(b, ReleaseNoteBlock::Heading { level: 2, .. })));
    assert!(blocks.iter().any(|b| matches!(b, ReleaseNoteBlock::Heading { level: 3, .. })));
    let unordered: Vec<_> = blocks
        .iter()
        .filter_map(|b| match b {
            ReleaseNoteBlock::ListItem { ordered: false, indent, .. } => Some(*indent),
            _ => None,
        })
        .collect();
    assert!(unordered.len() >= 4, "unordered bullets: {unordered:?}");
    assert!(unordered.contains(&1), "nested bullet indent must be preserved");
    let ordered: Vec<_> = blocks
        .iter()
        .filter_map(|b| match b {
            ReleaseNoteBlock::ListItem { ordered: true, marker, .. } => Some(marker.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(ordered, vec!["1.", "2."]);
    assert!(blocks.iter().any(|b| matches!(b, ReleaseNoteBlock::Code { text } if text.contains("fn update"))));
    assert!(blocks.iter().any(|b| matches!(b, ReleaseNoteBlock::Paragraph { .. })));
    assert!(blocks.iter().any(|b| matches!(
        b,
        ReleaseNoteBlock::Paragraph { spans }
            if spans.iter().any(|s| s.text.contains("段落一 段落一续行"))
    )));

    // 行内格式：粗体 / 行内代码 / 链接都有真实 span 标记，符号不进入文本。
    let all_spans: Vec<_> = blocks
        .iter()
        .flat_map(|b| match b {
            ReleaseNoteBlock::Heading { spans, .. }
            | ReleaseNoteBlock::Paragraph { spans }
            | ReleaseNoteBlock::ListItem { spans, .. } => spans.as_slice(),
            ReleaseNoteBlock::Code { .. } | ReleaseNoteBlock::Table { .. } => &[],
        })
        .collect();
    assert!(all_spans.iter().any(|s| s.strong && s.text == "粗体"));
    assert!(all_spans.iter().any(|s| s.strong && s.text == "下划线粗体"));
    assert!(all_spans.iter().any(|s| s.code && s.text == "行内代码"));
    assert!(all_spans.iter().any(|s| s.link.as_deref() == Some("https://example.com/releases") && s.text == "发布说明"));
    assert!(all_spans.iter().any(|s| s.link.as_deref() == Some("https://example.com/changelog") && s.text == "https://example.com/changelog"));
    assert!(all_spans.iter().any(|s| s.text.contains("HTML 行")));

    let plain = release_notes_plain_text(&blocks);
    assert_clean_plain_text(&plain);
    assert!(plain.contains("• 支持 粗体 与 行内代码"));
    assert!(plain.contains("1. 修复菜单跳转"));
    assert!(plain.contains("2. 保留页面与滚动"));
    assert!(!plain.contains("internal draft"));
    assert!(!plain.contains("<div>"));

    // 未闭合的内联符号也会被清理，不把原始 Markdown 漏给用户。
    let broken = parse_release_notes(Some("修复 **未闭合 与 `未闭合 与 2 * 3"));
    let broken_plain = release_notes_plain_text(&broken);
    assert!(!broken_plain.contains("**"));
    assert!(!broken_plain.contains('`'));
    assert!(broken_plain.contains("修复"));
    assert!(broken_plain.contains("2 * 3"));
}

#[::core::prelude::v1::test]
fn release_notes_parser_handles_very_long_notes_without_truncation() {
    let mut raw = String::from("## 长更新说明\n");
    for i in 1..=80 {
        raw.push_str(&format!("{i}. 第 {i} 条更新，包含 **重点** 与 `code`\n"));
    }
    raw.push_str("\n```\n");
    for i in 0..30 {
        raw.push_str(&format!("line {i}\n"));
    }
    raw.push_str("```\n");
    let blocks = parse_release_notes(Some(&raw));
    let items = blocks
        .iter()
        .filter(|b| matches!(b, ReleaseNoteBlock::ListItem { ordered: true, .. }))
        .count();
    assert_eq!(items, 80);
    assert!(blocks.iter().any(|b| matches!(b, ReleaseNoteBlock::Code { text } if text.lines().count() == 30)));
    let plain = release_notes_plain_text(&blocks);
    assert!(plain.len() > 2_000);
    assert_clean_plain_text(&plain);
    // 组件必须把长正文限制在弹窗内部滚动，而不是截断或撑破卡片。
    let dialog_src = include_str!("../../src/ui/update_dialog.rs");
    assert!(dialog_src.contains("UPDATE_NOTES_MAX_H"));
    assert!(dialog_src.contains(".max_h(px(UPDATE_NOTES_MAX_H))"));
    assert!(dialog_src.contains(".overflow_y_scroll()"));
    assert!(dialog_src.contains(".track_scroll(&scroll)"));
    assert!(dialog_src.contains(".vertical_scrollbar(&scroll)"));
    assert!(dialog_src.contains("暂无更新说明"));
}

#[::core::prelude::v1::test]
fn update_dialog_keyboard_trap_defaults_to_safe_secondary_and_esc_only_closes() {
    use UpdateDialogKeyCommand::*;
    // Esc 只关闭；Shift+Esc 与带修饰键组合全部吞掉（⌘Q 由外层退出保护先行处理）。
    assert_eq!(update_dialog_key_command("escape", false, false, false, false), Close);
    assert_eq!(update_dialog_key_command("escape", true, false, false, false), Swallow);
    assert_eq!(update_dialog_key_command("escape", false, true, false, false), Swallow);
    assert_eq!(update_dialog_key_command("escape", false, false, true, false), Swallow);
    // Tab / Shift+Tab / 左右只在「稍后」与主按钮之间切换焦点，始终留在层内。
    for key in ["tab", "left", "right"] {
        assert_eq!(update_dialog_key_command(key, false, false, false, false), ToggleFocus);
        assert_eq!(update_dialog_key_command(key, true, false, false, false), ToggleFocus);
    }
    // Enter/Space 激活当前聚焦按钮；Shift+Enter 不触发；长按连发与其余按键一律吞掉。
    for key in ["enter", "return", "space"] {
        assert_eq!(update_dialog_key_command(key, false, false, false, false), ActivateFocused);
        assert_eq!(update_dialog_key_command(key, true, false, false, false), Swallow);
    }
    assert_eq!(update_dialog_key_command("enter", false, false, false, true), Swallow);
    for key in ["a", "backspace", "delete", "down", "up", "f", "1"] {
        assert_eq!(update_dialog_key_command(key, false, false, false, false), Swallow);
    }

    // 默认焦点是安全的「稍后」，避免回车误触下载/重启/打开安装包。
    let model = UpdateDialogModel {
        title: "t".into(),
        subtitle: "s".into(),
        visual: UpdateDialogVisual::Available,
        notes: None,
        message: None,
        hint: None,
        primary_label: "下载更新".into(),
        secondary_label: "稍后".into(),
        action: UpdateDialogAction::DownloadUpdate,
    };
    let state = UpdateDialogState::new(model, None);
    assert_eq!(state.focus, UpdateDialogFocus::Secondary);

    // 根捕获与作用域都必须在模态打开时独占按键，不能穿透背景快捷键。
    let run_src = include_str!("../../src/app/run.rs");
    assert!(run_src.contains("crate::ui::update_dialog::install_key_bindings(cx);"));
    let dialog_src = include_str!("../../src/ui/update_dialog.rs");
    assert!(dialog_src.contains(".key_context(\"UpdateDialog\")"));
    assert!(dialog_src.contains("KeyBinding::new(\"tab\", UpdateDialogTab, Some(\"UpdateDialog\"))"));
    assert!(dialog_src.contains("KeyBinding::new(\"shift-tab\", UpdateDialogTabPrev, Some(\"UpdateDialog\"))"));
    assert!(dialog_src.contains("fn install_key_bindings"));
    let root_src = include_str!("../../src/app/root_keys.rs");
    assert!(root_src.contains("this.updates.update_dialog.is_some()"));
    assert!(root_src.contains("this.handle_key(ev, window, cx);"));
    let scope_src = include_str!("../../src/app/key_scope.rs");
    assert!(scope_src.contains("UpdateDialog"));
    assert!(scope_src.contains("if self.update_dialog_open {"));
    assert!(scope_src.contains("return KeyScope::Blocked(UpdateDialog);"));
}

#[::core::prelude::v1::test]
fn update_dialog_reuses_shared_primitives_and_action_wiring() {
    let src = include_str!("../../src/ui/update_dialog.rs");
    for required in [
        "modal_shell::frame()",
        "modal_shell::backdrop",
        "modal_shell::scrim_alpha",
        "SettingsStyle::dialog",
        "button_shell",
        "SettingsButtonKind::Primary",
        "SettingsButtonKind::Secondary",
        "update_dialog_disc",
        "track_focus(&dialog_focus)",
        "close_update_dialog",
        "activate_update_dialog_primary",
        "download_update(cx)",
        "retry_update_from_menu(cx)",
        "restart_update_now(window, cx)",
        "open_ready_installer(cx)",
        "close_update_dialog_without_window",
    ] {
        assert!(src.contains(required), "缺少共享原语或动作接线：{required}");
    }
    for forbidden in ["rgb(0x", "BoxShadow {", ".bg(hsla("] {
        assert!(!src.contains(forbidden), "禁止私有样式/颜色：{forbidden}");
    }
    assert!(src.contains("RADIUS_DIALOG"));
    assert!(src.contains("UPDATE_DIALOG_W: f32 = 432.0"));
    let badge_src = include_str!("../../src/ui/update_badge.rs");
    assert!(badge_src.contains("pub(crate) fn update_dialog_disc(p: &Palette, visual: update::UpdateDialogVisual)"));
    // 下载/重试/重启/打开安装包都只在用户点击（激活聚焦的主按钮）后执行，绝不自动触发。
    let update_src = include_str!("../../src/app/update.rs");
    assert!(!update_src.contains("auto_download_on_offer(true) && menu"));
    let modal_open = update_src
        .split_once("pub(crate) fn show_menu_update_feedback")
        .map(|(_, tail)| tail.split_once("/// 菜单结果弹窗里的「重试」").map(|(body, _)| body).unwrap_or(tail))
        .unwrap_or("");
    assert!(!modal_open.contains("download_update("));
    assert!(!modal_open.contains("restart_update_now("));
    assert!(!modal_open.contains("open_ready_installer("));
}

#[::core::prelude::v1::test]
fn menu_result_close_and_retry_preserve_context_and_focus_contract() {
    let mut updates = crate::state::update::UpdateState::new(State::Available(sample_offer(None)));
    let model = dialog_model(menu_update_feedback(&updates.status).unwrap());
    updates.open_update_dialog(model.clone());
    assert!(updates.update_dialog.is_some());
    assert!(updates.update_dialog_focus_pending);
    assert!(updates.close_update_dialog());
    assert!(updates.update_dialog.is_none());
    assert!(!updates.close_update_dialog());

    // 菜单再次检查/关闭弹窗只动弹窗状态；页面、选区、滚动、搜索、设置页签不在状态机里被改写。
    let retry_src = include_str!("../../src/app/update.rs")
        .split_once("pub(crate) fn retry_update_from_menu")
        .map(|(_, tail)| tail.split_once("/// 启动时静默检查一次新版本").map(|(body, _)| body).unwrap_or(tail))
        .unwrap_or("");
    for forbidden in ["open_settings", "set_nav", "collection.", "clip_reader", "window_controls", "navigation."] {
        assert!(!retry_src.contains(forbidden), "重试不得改动页面上下文：{forbidden}");
    }
    let close_src = include_str!("../../src/ui/update_dialog.rs")
        .split_once("pub(crate) fn close_update_dialog(")
        .map(|(_, tail)| tail.split_once("pub(crate) fn close_update_dialog_without_window").map(|(body, _)| body).unwrap_or(tail))
        .unwrap_or("");
    assert!(close_src.contains("restore_update_dialog_focus"));
    assert!(!close_src.contains("close_settings"));
    let restore_src = include_str!("../../src/ui/update_dialog.rs")
        .split_once("fn restore_update_dialog_focus(")
        .map(|(_, tail)| tail.split_once("/// 弹窗打开时下一帧抓焦").map(|(body, _)| body).unwrap_or(tail))
        .unwrap_or("");
    assert!(restore_src.contains("update_dialog_return_focus"));
    assert!(restore_src.contains("unwrap_or_else(|| self.grid_focus.clone())"));
    assert!(restore_src.contains("target.focus(window, cx)"));
}

#[::core::prelude::v1::test]
fn manual_update_check_every_blocked_gate_gives_visible_feedback() {
    // 开发版：明确可见提示（设置页关于与更新状态 + 顶部通知）。
    let dev = update_check_gate(true, false, false, false);
    assert_eq!(dev, UpdateCheckGate::DevDisabled);
    assert_eq!(
        manual_update_check_notice(dev),
        Some(crate::edition::DEV_UPDATE_DISABLED)
    );

    // 正在检查/下载/安装中：不再静默 return，给出等待提示；设置页同时展示当前状态。
    let busy = update_check_gate(false, true, false, false);
    assert_eq!(busy, UpdateCheckGate::AlreadyBusy);
    assert!(manual_update_check_notice(busy).is_some_and(|t| !t.is_empty()));

    // 退出等待会话期间、更新安装/重启期间：不静默吞掉手动点击。
    let exiting = update_check_gate(false, false, true, false);
    assert_eq!(exiting, UpdateCheckGate::ExitPending);
    assert!(manual_update_check_notice(exiting).is_some_and(|t| !t.is_empty()));
    let restarting = update_check_gate(false, false, false, true);
    assert_eq!(restarting, UpdateCheckGate::RestartActive);
    assert!(manual_update_check_notice(restarting).is_some_and(|t| !t.is_empty()));

    // 正常正式版：放行真实检查且不弹拦截提示。
    let proceed = update_check_gate(false, false, false, false);
    assert_eq!(proceed, UpdateCheckGate::Proceed);
    assert_eq!(manual_update_check_notice(proceed), None);

    // 优先级：开发版永远优先于忙碌/退出/重启状态。
    assert_eq!(
        update_check_gate(true, true, true, true),
        UpdateCheckGate::DevDisabled
    );
}

#[::core::prelude::v1::test]
fn native_menu_dispatch_defers_out_of_window_update_and_reports_dropped_commands() {
    let src = include_str!("../../src/app/run.rs");
    assert!(
        src.contains("MainMenuDispatchPlan::DeferThenApplyToWindow =>"),
        "有主窗时必须走延后派发分支"
    );
    assert!(src.contains("cx.defer(move |cx|"));
    assert!(
        src.contains("main menu command dropped"),
        "不再用 let _ 静默丢弃菜单命令失败"
    );
    // 退出菜单同样先 defer，避免在窗口 action 派发栈内套娃 update。
    let quit = src
        .split_once("pub(crate) fn request_app_quit_from_menu")
        .map(|(_, tail)| tail.split_once("pub(crate) enum MainMenuCommand").map(|(body, _)| body).unwrap_or(tail))
        .unwrap_or("");
    assert!(quit.contains("cx.defer("));
}


#[::core::prelude::v1::test]
fn release_notes_parser_handles_emphasis_strike_images_quotes_tables_autolinks_and_entities() {
    // 单星/下划线斜体、删除线：标记不泄露，底层文字与样式保留。
    let inline = parse_release_notes(Some(
        "这是 *斜体* 与 _下划线斜体_ 文本，~~已删除~~ 保留，2 * 3 与 snake_case_name",
    ));
    let inline_plain = release_notes_plain_text(&inline);
    assert_eq!(
        inline_plain,
        "这是 斜体 与 下划线斜体 文本，已删除 保留，2 * 3 与 snake_case_name"
    );
    let inline_spans: Vec<_> = inline
        .iter()
        .flat_map(|b| match b {
            ReleaseNoteBlock::Paragraph { spans } => spans.as_slice(),
            _ => &[],
        })
        .collect();
    assert!(inline_spans.iter().any(|s| s.italic && s.text == "斜体"));
    assert!(inline_spans.iter().any(|s| s.italic && s.text == "下划线斜体"));
    assert!(inline_spans.iter().any(|s| s.strike && s.text == "已删除"));
    assert!(inline_spans.iter().any(|s| !s.italic && s.text.contains("snake_case_name")));

    // 图片：保留 alt 文本，去掉 `!` 与图片语法。
    let image = parse_release_notes(Some("预览 ![截图说明](https://example.com/a.png) 结束"));
    let image_plain = release_notes_plain_text(&image);
    assert_eq!(image_plain, "预览 截图说明 结束");
    assert!(!image_plain.contains("!["));
    assert!(!image_plain.contains("a.png"));

    // 引用块内的列表：拆掉 `>` 后按列表项渲染，不漏裸 `-`；普通引用仍成段。
    let quote = parse_release_notes(Some("> - 引用里的列表项\n> 引用段落\n\n正常段落"));
    assert!(quote.iter().any(|b| matches!(
        b,
        ReleaseNoteBlock::ListItem { ordered: false, spans, .. }
            if spans.iter().map(|s| s.text.as_str()).collect::<String>() == "引用里的列表项"
    )));
    let quote_plain = release_notes_plain_text(&quote);
    assert!(quote_plain.contains("• 引用里的列表项"));
    assert!(!quote_plain.lines().any(|l| l.trim_start().starts_with("- ")));
    assert!(quote_plain.contains("引用段落"));
    assert!(quote_plain.contains("正常段落"));

    // GFM 表格：结构化表头/行，不漏管道符与 `---`；表内行内格式照常解析。
    let table = parse_release_notes(Some(
        "| 列1 | 列2 |\n| --- | :---: |\n| 值1 | **值2** |\n| 值3 | `code` |",
    ));
    let Some(ReleaseNoteBlock::Table { headers, rows }) = table.first() else {
        panic!("必须解析为 Table 块：{table:?}");
    };
    assert_eq!(headers.len(), 2);
    assert_eq!(rows.len(), 2);
    assert!(rows[0][1].iter().any(|s| s.strong && s.text == "值2"));
    assert!(rows[1][1].iter().any(|s| s.code && s.text == "code"));
    let table_plain = release_notes_plain_text(&table);
    assert_eq!(table_plain, "列1：值1；列2：值2\n列1：值3；列2：code");
    assert!(!table_plain.contains('|'));
    assert!(!table_plain.contains("---"));

    // 尖括号自动链接：在 HTML 标签清理前保护，URL 不丢失且成为链接 span。
    let auto = parse_release_notes(Some("see <https://example.com/docs> and <http://example.com/a> now"));
    let auto_plain = release_notes_plain_text(&auto);
    assert_eq!(auto_plain, "see https://example.com/docs and http://example.com/a now");
    let auto_spans: Vec<_> = auto
        .iter()
        .flat_map(|b| match b {
            ReleaseNoteBlock::Paragraph { spans } => spans.as_slice(),
            _ => &[],
        })
        .collect();
    assert!(auto_spans.iter().any(|s| s.link.as_deref() == Some("https://example.com/docs")));
    assert!(auto_spans.iter().any(|s| s.link.as_deref() == Some("http://example.com/a")));

    // 带括号属性的 HTML 标签清理；十六进制实体解码；脚本标签只留安全文本。
    let html = parse_release_notes(Some(
        "<a href=\"https://example.com/a(b)\" title=\"x(y)\">链接文字</a> Tom&#x27;s &#x2F;path <script>alert(1)</script>",
    ));
    let html_plain = release_notes_plain_text(&html);
    assert!(html_plain.contains("链接文字"));
    assert!(html_plain.contains("Tom's /path"));
    assert!(!html_plain.contains("<a"));
    assert!(!html_plain.contains("href"));
    assert!(!html_plain.contains("<script"));
    assert!(!html_plain.contains("</script"));
    assert!(html_plain.contains("alert(1)"));

    // 异常/未闭合输入不得 panic，也不得泄漏原始 Markdown 粗体/删除线标记。
    let broken = parse_release_notes(Some(
        "![未闭合 \n<!-- 未闭合注释\n<a href=\"未闭合\n&#xZZ; &#0; &#x27;\n||||\n| --- |",
    ));
    let broken_plain = release_notes_plain_text(&broken);
    assert!(!broken_plain.contains("<!--"));
    assert!(!broken_plain.contains("**"));
    assert!(broken_plain.contains("未闭合"));
}

#[::core::prelude::v1::test]
fn download_primary_action_and_install_failed_reuse_branch_are_testable() {
    // DownloadUpdate 主按钮：模型动作、安全默认焦点与激活接线契约。
    let available = menu_update_feedback(&State::Available(sample_offer(Some(
        "- 一条更新说明",
    ))))
    .expect("available feedback");
    let model = dialog_model(available);
    assert_eq!(model.action, UpdateDialogAction::DownloadUpdate);
    assert_eq!(model.primary_label, "下载更新");
    let state = UpdateDialogState::new(model, None);
    assert_eq!(state.focus, UpdateDialogFocus::Secondary);
    let dialog_src = include_str!("../../src/ui/update_dialog.rs");
    let primary_fn = dialog_src
        .split_once("pub(crate) fn activate_update_dialog_primary(")
        .map(|(_, tail)| {
            tail.split_once("pub(crate) fn render_update_dialog(")
                .map(|(body, _)| body)
                .unwrap_or(tail)
        })
        .unwrap_or("");
    assert!(!primary_fn.is_empty());
    assert!(primary_fn.contains("UpdateDialogAction::DownloadUpdate => self.download_update(cx)"));
    assert!(primary_fn.contains("self.close_update_dialog(window, cx);"));
    let dry_run = primary_fn
        .split_once("FULLFOLD_UPDATE_DIALOG_DRY_RUN")
        .map(|(_, tail)| tail)
        .unwrap_or("");
    assert!(
        dry_run.contains("return;"),
        "dry-run 必须在动作分发前直接返回，避免验收时真的触发下载/重启/打开安装包"
    );

    // 安装失败重试纯分支：安装包存在 → 复用已校验安装包；移除 → 强制续下；普通失败 → 重查。
    let installer = std::path::PathBuf::from("/tmp/Fullfold-v0.9.9.dmg");
    let install_failed = State::InstallFailed {
        version: "0.9.9".to_string(),
        path: installer,
        message: "无法启动安装程序".to_string(),
    };
    assert_eq!(
        crate::app::update::menu_retry_action(&install_failed, true),
        Some(crate::app::update::MenuRetryAction::ReuseInstaller)
    );
    assert_eq!(
        crate::app::update::menu_retry_action(&install_failed, false),
        Some(crate::app::update::MenuRetryAction::ForceRedownload)
    );
    assert_eq!(
        crate::app::update::menu_retry_action(&State::Failed("timeout".to_string()), false),
        Some(crate::app::update::MenuRetryAction::Recheck)
    );
    assert_eq!(
        crate::app::update::menu_retry_action(&State::Available(sample_offer(None)), true),
        None
    );
    let app_update_src = include_str!("../../src/app/update.rs");
    let retry_fn = app_update_src
        .split_once("pub(crate) fn retry_update_from_menu(")
        .map(|(_, tail)| tail.split_once("/// 启动时静默检查一次新版本").map(|(body, _)| body).unwrap_or(tail))
        .unwrap_or("");
    assert!(retry_fn.contains("Some(MenuRetryAction::ReuseInstaller) =>"));
    assert!(retry_fn.contains("self.retry_update_install(cx);"));
    assert!(retry_fn.contains("self.show_menu_update_feedback(cx);"));
    assert!(app_update_src.contains("path.is_file()"));
}


#[::core::prelude::v1::test]
fn release_notes_preserve_fenced_code_and_nested_emphasis_edges() {
    // 围栏代码块内的 HTML 标签/注释/实体/尖括号/缩进逐字保留；块外文本仍清理。
    let raw = "前文 &amp; <b>清</b>\n\n```html\n<div class=\"x\">hi &amp; bye</div>\n<!-- keep comment -->\n<https://example.com/raw>\n  indented &lt;tag&gt; &#x27;\n```\n\n后文 &amp; 完成";
    let blocks = parse_release_notes(Some(raw));
    let expected_code = "<div class=\"x\">hi &amp; bye</div>\n<!-- keep comment -->\n<https://example.com/raw>\n  indented &lt;tag&gt; &#x27;";
    assert!(blocks.iter().any(|b| matches!(b, ReleaseNoteBlock::Code { text } if text == expected_code)));
    let plain = release_notes_plain_text(&blocks);
    assert!(plain.contains("前文 & 清"));
    assert!(plain.contains("后文 & 完成"));
    assert!(plain.contains(expected_code));
    assert!(!plain.contains("<b>"));
    let unclosed = parse_release_notes(Some("```html\n<div>&amp;"));
    assert!(unclosed.iter().any(|b| matches!(b, ReleaseNoteBlock::Code { text } if text == "<div>&amp;")));

    let one_line = |raw: &str| {
        let blocks = parse_release_notes(Some(raw));
        let plain = release_notes_plain_text(&blocks);
        let spans = match blocks.as_slice() {
            [ReleaseNoteBlock::Paragraph { spans }] => spans.clone(),
            other => panic!("expected one paragraph: {other:?}"),
        };
        (plain, spans)
    };

    // 三连星/下划线强调 → strong+italic，纯文本不留标记。
    let (triple_plain, triple_spans) = one_line("***粗斜体*** 与 ___粗斜体___");
    assert_eq!(triple_plain, "粗斜体 与 粗斜体");
    assert_eq!(
        triple_spans
            .iter()
            .filter(|s| s.strong && s.italic && s.text == "粗斜体")
            .count(),
        2
    );
    assert!(!triple_plain.contains('*') && !triple_plain.contains('_'));

    // 既有带空格嵌套不回归。
    let (nested_plain, nested_spans) = one_line("**粗 *斜* 体** 与 *斜 **粗** 体*");
    assert_eq!(nested_plain, "粗 斜 体 与 斜 粗 体");
    assert!(nested_spans.iter().any(|s| s.strong && s.italic && s.text == "斜"));
    assert!(nested_spans.iter().any(|s| s.strong && s.italic && s.text == "粗"));

    // 内词双下划线保留字面量；词首 __init__ 仍可加粗。
    let (intra_plain, intra_spans) = one_line("foo__bar__baz 与 __init__");
    assert_eq!(intra_plain, "foo__bar__baz 与 init");
    assert!(intra_spans.iter().any(|s| s.strong && s.text == "init"));
    assert!(intra_spans.iter().any(|s| !s.strong && s.text.contains("foo__bar__baz")));

    // 裸 URL 的平衡括号完整进入 link span 与下划线；不平衡尾括号仍裁剪。
    let url = "https://en.wikipedia.org/wiki/Rust_(programming_language)";
    let wrapped = format!("见 {url} 完");
    let (url_plain, url_spans) = one_line(&wrapped);
    assert_eq!(url_plain, wrapped);
    assert!(url_spans.iter().any(|s| s.text == url && s.link.as_deref() == Some(url)));
    let trailing = parse_release_notes(Some("see https://example.com/a) now"));
    let trailing_plain = release_notes_plain_text(&trailing);
    assert!(trailing_plain.contains("see https://example.com/a) now"));
    assert!(matches!(
        trailing.as_slice(),
        [ReleaseNoteBlock::Paragraph { spans }]
            if spans.iter().any(|s| s.link.as_deref() == Some("https://example.com/a"))
    ));
}


#[::core::prelude::v1::test]
fn release_notes_preserve_inline_code_spans() {
    let one_line = |raw: &str| {
        let blocks = parse_release_notes(Some(raw));
        let plain = release_notes_plain_text(&blocks);
        let spans = match blocks.as_slice() {
            [ReleaseNoteBlock::Paragraph { spans }] => spans.clone(),
            other => panic!("expected one paragraph: {other:?}"),
        };
        (plain, spans)
    };

    // HTML 标签/注释/实体/字面 URL 原样保留；代码内 autolink 不改写；块外普通文本仍清理。
    let raw = "修复 `Vec<T>` 与 `<!-- c -->` 及 `&amp;` 和 `<div>` 与 `https&#58;//example.com/x`，代码 `<https://example.com/x>` 完，普通 &amp; <b>文本</b>";
    let (plain, spans) = one_line(raw);
    let code: Vec<_> = spans.iter().filter(|s| s.code).map(|s| s.text.as_str()).collect();
    assert_eq!(code, [
        "Vec<T>", "<!-- c -->", "&amp;", "<div>",
        "https&#58;//example.com/x", "<https://example.com/x>",
    ]);
    assert_eq!(plain, "修复 Vec<T> 与 <!-- c --> 及 &amp; 和 <div> 与 https&#58;//example.com/x，代码 <https://example.com/x> 完，普通 & 文本");
    assert!(spans.iter().all(|s| !s.code || s.link.is_none()));

    // 复合输入：相邻隔离的 code span 不得错配吞掉正文，也不得误转链接。
    let composite = "使用 `<div class=\"x\">&amp;</div>` 与 `<T>` 以及 `&lt;tag&gt;` 与 `<https://e.com/x>`";
    let (plain, spans) = one_line(composite);
    let code: Vec<_> = spans.iter().filter(|s| s.code).map(|s| s.text.as_str()).collect();
    assert_eq!(code, [
        "<div class=\"x\">&amp;</div>", "<T>", "&lt;tag&gt;", "<https://e.com/x>",
    ]);
    assert_eq!(plain, "使用 <div class=\"x\">&amp;</div> 与 <T> 以及 &lt;tag&gt; 与 <https://e.com/x>");
    assert!(!spans.iter().any(|s| s.link.is_some()));

    // 多反引号外层 run 匹配，内部单反引号/HTML/实体原样保留。
    let (plain, spans) = one_line("前 `` `a <T> &amp;` `` 与 ```x``` 后");
    let code: Vec<_> = spans.iter().filter(|s| s.code).map(|s| s.text.as_str()).collect();
    assert_eq!(code, [" `a <T> &amp;` ", "x"]);
    assert!(plain.contains("`a <T> &amp;`"));
    assert!(plain.contains("x 后"));

    // 空/未闭合反引号安全降级，不吞邻近正文；后续独立 code span 仍正常。
    let (plain, spans) = one_line("前 `` 后 `代码` 完");
    assert!(plain.contains("前 后"));
    assert!(plain.contains("代码 完"));
    assert_eq!(spans.iter().filter(|s| s.code).map(|s| s.text.as_str()).collect::<Vec<_>>(), ["代码"]);
    let (plain, spans) = one_line("前 `` 后");
    assert_eq!(plain, "前 后");
    assert_eq!(spans.iter().filter(|s| s.code).count(), 0);
    let (plain, spans) = one_line("a ` b ` c");
    assert_eq!(spans.iter().filter(|s| s.code).map(|s| s.text.as_str()).collect::<Vec<_>>(), [" b "]);
    assert!(plain.starts_with('a') && plain.ends_with('c'));
    let (plain, spans) = one_line("前 ` ` 后 `code`");
    assert_eq!(spans.iter().filter(|s| s.code).map(|s| s.text.as_str()).collect::<Vec<_>>(), [" ", "code"]);
    assert!(plain.contains("前") && plain.contains("后") && plain.ends_with("code"));
    let (plain, spans) = one_line("前 `未闭合 后 **粗** 完");
    assert_eq!(plain, "前 未闭合 后 粗 完");
    assert!(spans.iter().any(|s| s.strong && s.text == "粗"));
    assert_eq!(spans.iter().filter(|s| s.code).count(), 0);

    // 代码 span 位于粗体/链接文字内也走同一 token 还原。
    let (plain, spans) = one_line("**粗 `Vec<T>` 体** [链接 `&amp;`](https://example.com)");
    assert_eq!(plain, "粗 Vec<T> 体 链接 &amp;");
    assert!(spans.iter().any(|s| s.code && s.strong && s.text == "Vec<T>"));
    assert!(spans.iter().any(|s| s.code && s.link.as_deref() == Some("https://example.com") && s.text == "&amp;"));

    // 转义反引号仍是字面量，不被当作 code span 开头。
    let (plain, spans) = one_line("\\`not code\\`");
    assert_eq!(plain, "`not code`");
    assert_eq!(spans.iter().filter(|s| s.code).count(), 0);
}
