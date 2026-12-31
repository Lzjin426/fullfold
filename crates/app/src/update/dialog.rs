//! 更新结果模态弹窗的纯展示模型与键盘决策（不依赖 GPUI，便于跨平台单测）。
//!
//! 检查中 / 已是最新仍走轻提示；失败、发现新版本、已就绪、待手动安装与安装失败统一
//! 映射到共享 `modal_shell` + `SettingsStyle` + `button_shell` 的居中模态卡片。

use super::*;

/// 弹窗标题区的更新线稿语义（复用 `ui/update_badge.rs` 的 20px 圆徽绘制）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateDialogVisual {
    Available,
    Staged,
    Failed,
}

/// 主按钮动作：全部只在用户点击后执行，绝不自动下载、安装或打开设置。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateDialogAction {
    DownloadUpdate,
    RetryCheck,
    RestartUpdate,
    OpenInstaller,
    RetryInstall,
}

/// 模态弹窗的完整可测试模型。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateDialogModel {
    pub title: String,
    pub subtitle: String,
    pub visual: UpdateDialogVisual,
    /// 发现新版本时的结构化发布说明（空列表渲染为「暂无更新说明」）。
    pub notes: Option<Vec<ReleaseNoteBlock>>,
    /// 失败/就绪等状态的单段说明。
    pub message: Option<String>,
    /// 固定在正文与底部按钮之间的独立提示行（不与 notes 混合）。
    pub hint: Option<String>,
    pub primary_label: String,
    pub secondary_label: String,
    pub action: UpdateDialogAction,
}

/// 弹窗内的按键裁决结果（弹窗打开时所有其他按键一律吞掉，绝不穿透背景）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateDialogKeyCommand {
    Close,
    ToggleFocus,
    ActivateFocused,
    Swallow,
}

/// 计算弹窗内单次按键的命令（纯函数）。
///
/// - Esc：关闭；Shift+Esc 与带修饰键的组合一律吞掉（⌘Q 由外层退出保护先行处理）；
/// - Tab / Shift+Tab / Left / Right：在「稍后」与主按钮之间切换焦点（焦点始终留在层内）；
/// - Enter / Return / Space：激活当前聚焦按钮（默认聚焦安全的「稍后」）；
/// - 其余按键与长按连发：吞掉，背景快捷键、选区与输入框全部锁定。
pub fn update_dialog_key_command(
    key: &str,
    shift: bool,
    cmd_or_ctrl: bool,
    alt: bool,
    is_held: bool,
) -> UpdateDialogKeyCommand {
    if is_held || cmd_or_ctrl || alt {
        return UpdateDialogKeyCommand::Swallow;
    }
    match key {
        "escape" if !shift => UpdateDialogKeyCommand::Close,
        "tab" | "left" | "right" => UpdateDialogKeyCommand::ToggleFocus,
        "enter" | "return" | "space" if !shift => UpdateDialogKeyCommand::ActivateFocused,
        _ => UpdateDialogKeyCommand::Swallow,
    }
}

fn current_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// 把更新状态映射为弹窗模型；仅检查中/静默/进行中的状态返回 `None`。
pub fn update_dialog_model(state: &State) -> Option<UpdateDialogModel> {
    let current = current_version();
    match state {
        State::Available(offer) => Some(UpdateDialogModel {
            title: crate::i18n::tf(
                "发现新版本 v{version}",
                &[("version", offer.version.clone())],
            ),
            subtitle: crate::i18n::tf(
                "当前版本 v{version} · 安装包 {size}",
                &[
                    ("version", current),
                    ("size", offer.asset_size_label()),
                ],
            ),
            visual: UpdateDialogVisual::Available,
            notes: Some(parse_release_notes(offer.notes.as_deref())),
            message: None,
            hint: Some(
                crate::i18n::t("是否更新由你决定，点击『下载更新』后才会开始下载，不会自动安装。")
                    .to_string(),
            ),
            primary_label: crate::i18n::t("下载更新").to_string(),
            secondary_label: crate::i18n::t("稍后").to_string(),
            action: UpdateDialogAction::DownloadUpdate,
        }),
        State::Failed(raw) => Some(UpdateDialogModel {
            title: crate::i18n::t("检查更新失败").to_string(),
            subtitle: crate::i18n::tf(
                "当前版本 v{version}",
                &[("version", current)],
            ),
            visual: UpdateDialogVisual::Failed,
            notes: None,
            message: Some(failure_reason(raw)),
            hint: Some(
                crate::i18n::t("点击「重试」可再次检查；本地资料库不受影响。").to_string(),
            ),
            primary_label: crate::i18n::t("重试").to_string(),
            secondary_label: crate::i18n::t("稍后").to_string(),
            action: UpdateDialogAction::RetryCheck,
        }),
        State::InstallFailed {
            version, message, ..
        } => Some(UpdateDialogModel {
            title: crate::i18n::tf(
                "v{version} 更新未完成",
                &[("version", version.clone())],
            ),
            subtitle: crate::i18n::tf(
                "当前版本 v{version}",
                &[("version", current)],
            ),
            visual: UpdateDialogVisual::Failed,
            notes: None,
            message: Some(failure_reason(message)),
            hint: Some(
                crate::i18n::t("点击「重试安装」可再次尝试；本地资料库不受影响。").to_string(),
            ),
            primary_label: crate::i18n::t("重试安装").to_string(),
            secondary_label: crate::i18n::t("稍后").to_string(),
            action: UpdateDialogAction::RetryInstall,
        }),
        State::Staged { version, .. } => Some(UpdateDialogModel {
            title: crate::i18n::tf(
                "v{version} 已准备好更新",
                &[("version", version.clone())],
            ),
            subtitle: crate::i18n::tf(
                "当前版本 v{version}",
                &[("version", current)],
            ),
            visual: UpdateDialogVisual::Staged,
            notes: None,
            message: Some(
                crate::i18n::t("安装包已下载并通过校验，重启即可完成更新，不会影响本地资料库。")
                    .to_string(),
            ),
            hint: Some(
                crate::i18n::t("点击「立即重启更新」后才会安装并重启，不会自动更新。").to_string(),
            ),
            primary_label: crate::i18n::t("立即重启更新").to_string(),
            secondary_label: crate::i18n::t("稍后").to_string(),
            action: UpdateDialogAction::RestartUpdate,
        }),
        State::Ready { version, .. } => Some(UpdateDialogModel {
            title: crate::i18n::tf(
                "v{version} 已下载完成",
                &[("version", version.clone())],
            ),
            subtitle: crate::i18n::tf(
                "当前版本 v{version}",
                &[("version", current)],
            ),
            visual: UpdateDialogVisual::Staged,
            notes: None,
            message: Some(
                crate::i18n::t("安装包已通过校验，打开安装包完成安装不会影响你的本地资料库。")
                    .to_string(),
            ),
            hint: Some(
                crate::i18n::t("点击「打开安装包」后才会开始安装，不会自动安装。").to_string(),
            ),
            primary_label: crate::i18n::t("打开安装包").to_string(),
            secondary_label: crate::i18n::t("稍后").to_string(),
            action: UpdateDialogAction::OpenInstaller,
        }),
        State::Idle
        | State::Checking
        | State::Current
        | State::Downloading { .. }
        | State::Verifying { .. }
        | State::Installing { .. }
        | State::Restarting { .. } => None,
    }
}
