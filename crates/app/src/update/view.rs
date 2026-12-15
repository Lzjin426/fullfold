//! 更新界面的纯展示模型与失败分诊（无 GPUI 依赖，便于单测覆盖中英文与各平台）。

use super::*;
use crate::i18n::{translate_for, Lang};

// ---------- 失败分诊 ----------

/// 更新失败的分类：用于把底层错误整理成用户能看懂的人话原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureKind {
    /// 网络 / 代理连接失败或超时。
    Network,
    /// 校验失败 / 文件损坏。
    Verify,
    /// 磁盘空间或写入权限不足。
    DiskPermission,
    /// 安装程序启动失败 / 安装器返回错误。
    InstallLaunch,
    /// 其他兜底。
    Other,
}

/// 把底层错误文本归类为五类人话原因之一（匹配原始中英文关键字）。
pub fn classify_failure(raw: &str) -> FailureKind {
    let text = raw.trim();
    let lower = text.to_ascii_lowercase();
    let has = |keys: &[&str]| {
        keys.iter().any(|k| {
            if k.is_ascii() {
                lower.contains(k)
            } else {
                text.contains(k)
            }
        })
    };
    // 安装阶段优先：安装器未能启动 / 返回错误 / 被拦截（含 failed spawn 的
    // Access is denied，这属于安装程序启动失败而非磁盘写入失败）。
    if has(&[
        "安装程序",
        "安装器",
        "无法启动安装",
        "安装没有完成",
        "安装未完成",
        "被系统拦截",
        "文件被占用",
        // macOS 安装阶段失败（挂载 / 复制 / 替换 .app）：必须归入安装程序失败，
        // 不能因「可能已损坏」被误判校验失败而提示已清理文件，也不能落通用兜底。
        "无法打开更新包",
        "更新包里没有找到",
        "复制新版本失败",
        "替换应用失败",
        "cannot open the update package",
        "no fullfold app found",
        "failed to copy the new version",
        "failed to replace the app",
        "failed spawn",
        "spawn",
        "failed exit",
        "exit=",
        "installer",
        "install failed",
        "launch failed",
    ]) {
        return FailureKind::InstallLaunch;
    }
    // 磁盘 / 写入权限：下载落盘或写入安装包失败。
    if has(&[
        "磁盘",
        "空间不足",
        "不可写",
        "写入权限",
        "权限",
        "no space",
        "disk",
        "denied",
        "permission",
        "access is denied",
        "无法写入",
        "无法创建下载文件",
        "保存更新包失败",
        "writable",
    ]) {
        return FailureKind::DiskPermission;
    }
    // 网络 / 代理 / 服务器错误。
    if has(&[
        "网络",
        "连接",
        "超时",
        "timeout",
        "timed out",
        "dns",
        "resolve",
        "tls",
        "ssl",
        "certificate",
        "证书",
        "代理",
        "proxy",
        "服务器",
        "中断",
        "unexpected eof",
        "connection",
        "network",
        "offline",
        "重定向",
        "redirect",
        "连不上",
    ]) {
        return FailureKind::Network;
    }
    // 校验 / 文件损坏。
    if has(&[
        "校验",
        "损坏",
        "不完整",
        "完整性",
        "缺少校验",
        "checksum",
        "sha256",
        "sha-256",
        "corrupt",
        "integrity",
        "hash mismatch",
    ]) {
        return FailureKind::Verify;
    }
    FailureKind::Other
}

/// 某类失败对应的中文源文案键（固定字面量，供 `translate_for` 查英文词典）。
fn failure_reason_key(kind: FailureKind) -> &'static str {
    match kind {
        FailureKind::Network => "无法连接更新服务器，请检查网络或代理设置",
        FailureKind::Verify => "安装包校验未通过，已自动清理损坏文件",
        FailureKind::DiskPermission => "磁盘空间不足或写入权限受限，请清理后重试",
        FailureKind::InstallLaunch => "安装程序未能正常启动，可手动打开安装包完成升级",
        FailureKind::Other => "更新下载未完成，请稍后重试",
    }
}

/// 按指定语言输出人话失败原因。
pub(crate) fn failure_reason_in(raw: &str, lang: Lang) -> String {
    translate_for(lang, failure_reason_key(classify_failure(raw))).to_string()
}

/// 按当前界面语言输出人话失败原因。
pub fn failure_reason(raw: &str) -> String {
    failure_reason_in(raw, crate::i18n::lang())
}

// ---------- 20px 圆徽模型 ----------

/// 圆徽的视觉形态。
#[derive(Clone, Debug, PartialEq)]
pub enum BadgeVisual {
    /// 发现新版本：柔和绿圆 + 白色下箭头。
    Available,
    /// 下载 / 校验中：柔和绿细进度圆环 + 中心微缩箭头。
    Downloading { fraction: f32, percent: Option<u32> },
    /// 已下载并校验通过（自动安装或手动打开安装包）：同款柔和绿圆。
    Staged,
    /// 正在安装 / 重启：柔绿半透明圆 + 白色旋转弧。
    Installing,
    /// 失败：柔和红圆 + 白色感叹号。
    Failed,
}

/// 圆徽点击行为。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadgeAction {
    /// 开始下载（发现新版本时；绝不自动触发）。
    Download,
    /// 取消正在进行的下载（保留断点）。
    CancelDownload,
    /// 打开下载完成后的安装确认轻卡。
    ShowInstallPrompt,
    /// 打开失败原因轻卡。
    ShowFailure,
    /// 安装 / 重启中，不可点击。
    None,
}

/// 20px 圆徽的展示数据。
#[derive(Clone, Debug, PartialEq)]
pub struct BadgeModel {
    pub visual: BadgeVisual,
    pub tooltip: String,
    pub action: BadgeAction,
}

/// 把更新状态映射成 20px 圆徽；`None` 表示零存在感（不渲染）。
pub fn badge_model(state: &State) -> Option<BadgeModel> {
    match state {
        State::Idle | State::Checking | State::Current => None,
        State::Available(offer) => Some(BadgeModel {
            visual: BadgeVisual::Available,
            tooltip: crate::i18n::tf(
                "发现新版本 v{version} · 点击更新",
                &[("version", offer.version.clone())],
            ),
            action: BadgeAction::Download,
        }),
        State::Downloading {
            offer,
            received,
            total,
        } => {
            let fraction = download_progress(*received, *total).unwrap_or(0.0);
            let percent = progress_percent(*received, *total);
            let tooltip = match percent {
                Some(p) => crate::i18n::tf(
                    "正在下载 v{version}（{percent}%）· 点击取消",
                    &[
                        ("version", offer.version.clone()),
                        ("percent", p.to_string()),
                    ],
                ),
                None => crate::i18n::tf(
                    "正在下载 v{version} · 点击取消",
                    &[("version", offer.version.clone())],
                ),
            };
            Some(BadgeModel {
                visual: BadgeVisual::Downloading { fraction, percent },
                tooltip,
                action: BadgeAction::CancelDownload,
            })
        }
        State::Verifying { offer } => Some(BadgeModel {
            visual: BadgeVisual::Downloading {
                fraction: 1.0,
                percent: None,
            },
            tooltip: crate::i18n::tf(
                "正在校验 v{version} · 点击取消",
                &[("version", offer.version.clone())],
            ),
            action: BadgeAction::CancelDownload,
        }),
        State::Staged { version, .. } => Some(BadgeModel {
            visual: BadgeVisual::Staged,
            tooltip: crate::i18n::tf(
                "v{version} 已准备好 · 点击安装并重启",
                &[("version", version.clone())],
            ),
            action: BadgeAction::ShowInstallPrompt,
        }),
        State::Ready { version, .. } => Some(BadgeModel {
            visual: BadgeVisual::Staged,
            tooltip: crate::i18n::tf(
                "v{version} 已准备好 · 点击打开安装包",
                &[("version", version.clone())],
            ),
            action: BadgeAction::ShowInstallPrompt,
        }),
        State::Installing { version, .. } => Some(BadgeModel {
            visual: BadgeVisual::Installing,
            tooltip: crate::i18n::tf(
                "正在准备重启安装 v{version}…",
                &[("version", version.clone())],
            ),
            action: BadgeAction::None,
        }),
        State::Restarting { version } => Some(BadgeModel {
            visual: BadgeVisual::Installing,
            tooltip: crate::i18n::tf(
                "正在准备重启安装 v{version}…",
                &[("version", version.clone())],
            ),
            action: BadgeAction::None,
        }),
        State::InstallFailed { message, .. } | State::Failed(message) => {
            let reason = failure_reason(message);
            Some(BadgeModel {
                visual: BadgeVisual::Failed,
                tooltip: crate::i18n::tf("更新失败：{reason}", &[("reason", reason)]),
                action: BadgeAction::ShowFailure,
            })
        }
    }
}

// ---------- 安装确认轻卡模型 ----------

/// 安装确认轻卡的主按钮动作。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AskPrimaryAction {
    /// 确认后立即安装并重启（唯一会退出应用的路径）。
    InstallAndRestart,
    /// 当前形态不支持自动安装：打开安装包手动完成。
    OpenInstaller,
}

/// 下载完成后的轻问询卡片模型。
#[derive(Clone, Debug, PartialEq)]
pub struct AskCardModel {
    pub version: String,
    pub title: String,
    pub body: String,
    pub primary_label: String,
    pub primary_action: AskPrimaryAction,
    pub secondary_label: String,
    /// 仅 Windows 安装版显示「下次退出时更新」。
    pub show_defer: bool,
    pub installer_path: Option<PathBuf>,
}

/// 已下载并校验通过时生成轻问询卡片；其他状态不展示。
///
/// `defer_available` 由平台能力决定：macOS / Linux 恒为 false，
/// 卡片彻底隐藏「下次退出时更新」入口。
pub fn install_ask_card(state: &State, defer_available: bool) -> Option<AskCardModel> {
    match state {
        State::Staged { version, path } => Some(AskCardModel {
            version: version.clone(),
            title: crate::i18n::tf(
                "v{version} 已下载完成，是否立即安装？",
                &[("version", version.clone())],
            ),
            body: crate::i18n::t("安装包已通过校验，安装并重启不会影响你的本地资料库。")
                .to_string(),
            primary_label: crate::i18n::t("立即安装并重启").to_string(),
            primary_action: AskPrimaryAction::InstallAndRestart,
            secondary_label: crate::i18n::t("稍后再说").to_string(),
            show_defer: defer_available,
            installer_path: Some(path.clone()),
        }),
        State::Ready { version, path } => Some(AskCardModel {
            version: version.clone(),
            title: crate::i18n::tf(
                "v{version} 已下载完成",
                &[("version", version.clone())],
            ),
            body: crate::i18n::t(
                "安装包已通过校验，打开安装包完成安装不会影响你的本地资料库。",
            )
            .to_string(),
            primary_label: crate::i18n::t("打开安装包").to_string(),
            primary_action: AskPrimaryAction::OpenInstaller,
            secondary_label: crate::i18n::t("稍后再说").to_string(),
            show_defer: false,
            installer_path: Some(path.clone()),
        }),
        _ => None,
    }
}

// ---------- 失败卡片模型 ----------

/// 失败轻卡的展示数据。
#[derive(Clone, Debug, PartialEq)]
pub struct FailureView {
    pub title: String,
    /// 人话失败原因（中英文按当前语言）。
    pub reason: String,
    /// 原始技术细节（供展开 / 复制）。
    pub raw: String,
    pub can_open_installer: bool,
    pub installer_path: Option<PathBuf>,
    pub retry_label: String,
    pub is_install_failed: bool,
}

/// 状态中关联的安装包路径。
pub fn state_installer_path(state: &State) -> Option<&Path> {
    match state {
        State::Staged { path, .. }
        | State::Ready { path, .. }
        | State::Installing { path, .. }
        | State::InstallFailed { path, .. } => Some(path),
        _ => None,
    }
}

/// 状态关联的安装包当前是否仍在磁盘上。
pub fn installer_file_exists(state: &State) -> bool {
    state_installer_path(state).is_some_and(|path| path.is_file())
}

/// 失败状态的展示模型；非失败状态返回 `None`。
pub fn failure_view(state: &State, installer_exists: bool) -> Option<FailureView> {
    match state {
        State::Failed(message) => Some(FailureView {
            title: crate::i18n::t("更新未完成").to_string(),
            reason: failure_reason(message),
            raw: message.clone(),
            can_open_installer: false,
            installer_path: None,
            retry_label: crate::i18n::t("重试下载").to_string(),
            is_install_failed: false,
        }),
        State::InstallFailed {
            version,
            path,
            message,
        } => Some(FailureView {
            title: crate::i18n::tf(
                "v{version} 更新未完成",
                &[("version", version.clone())],
            ),
            reason: failure_reason(message),
            raw: message.clone(),
            can_open_installer: installer_exists,
            installer_path: Some(path.clone()),
            retry_label: crate::i18n::t("重试安装").to_string(),
            is_install_failed: true,
        }),
        _ => None,
    }
}

// ---------- 检查结果与下载入口决策 ----------

/// 发现新版本后是否立刻开始下载：只有用户显式「重试」（`force_download`）才允许；
/// 正常检查（手动或自动）发现新版本绝不自动后台下载。
pub fn auto_download_on_offer(force_download: bool) -> bool {
    force_download
}

/// 当前状态是否允许点击更新开始下载（只有发现新版本时可开始）。
pub fn downloadable_offer(state: &State) -> Option<Offer> {
    match state {
        State::Available(offer) => Some(offer.clone()),
        _ => None,
    }
}

/// 同版本已下好 / 安装失败状态是否保留。
///
/// 手动或自动再次检查到同一版本时，只要安装包还在本地就保留原状态，
/// 绝不冲掉已校验好的安装包迫使重新下载整包；只有显式 `force_download`
/// 或安装包已被清理时才放行重新下载。
pub fn preserve_same_version_state(
    blocked: Option<&State>,
    offered_version: &str,
    force_download: bool,
    installer_exists: bool,
) -> Option<State> {
    if force_download || !installer_exists {
        return None;
    }
    let state = blocked?;
    let version = match state {
        State::Staged { version, .. }
        | State::Ready { version, .. }
        | State::InstallFailed { version, .. } => version,
        _ => return None,
    };
    (version == offered_version).then(|| state.clone())
}
