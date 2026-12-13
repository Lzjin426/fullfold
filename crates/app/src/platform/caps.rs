//! 平台能力与语义文案唯一真相源：把 `target_os` / `windows` 分支从 `ui/` 全部收口到此层。

use std::path::PathBuf;

/// 当前运行平台的界面能力、键帽文案与系统惯例。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PlatformCaps {
    /// 是否 macOS（交通灯在左侧、主修饰键为 `⌘`）。
    pub is_macos: bool,
    /// 是否 Windows（大小写不敏感路径、`.exe` 可执行名、`;` 分隔 `PATH`）。
    pub is_windows: bool,
    /// 窗口控制按钮（最小化/最大化/关闭）是否位于标题栏右侧（Windows / Linux 为 true）。
    pub window_controls_on_right: bool,
    /// 平台主修饰键键帽文字（macOS `"⌘"` / 其他 `"Ctrl"`）。
    pub mod_key_cap: &'static str,
    /// 平台主修饰键组合前缀（macOS `"⌘"` / 其他 `"Ctrl+"`）。
    pub mod_key_prefix: &'static str,
    /// 删除键键帽文字（macOS `"⌫"` / 其他 `"Del"`）。
    pub delete_key_cap: &'static str,
    /// 文件系统路径是否按大小写不敏感做键值归一化。
    pub case_insensitive_fs: bool,
    /// `PATH` 环境变量分隔符。
    pub path_env_sep: char,
    /// 随应用分发的 `fullfold-cli` 文件名。
    pub fullfold_cli_exe: &'static str,
    /// 右键菜单「在系统文件管理器中显示」文案。
    pub reveal_in_file_manager_label: &'static str,
    /// Quiet 同步弹窗缺少 `quiet` CLI 时的指引文案。
    pub quiet_cli_missing_help: &'static str,
    /// Quiet 仓库选择器缺少 `quiet` CLI 时的指引文案。
    pub quiet_cli_missing_hint: &'static str,
}

impl PlatformCaps {
    /// 按给定平台构造能力快照（便于在任意平台单测跨端文案）。
    pub(crate) const fn for_platform(is_macos: bool, is_windows: bool) -> Self {
        Self {
            is_macos,
            is_windows,
            window_controls_on_right: !is_macos,
            mod_key_cap: if is_macos { "⌘" } else { "Ctrl" },
            mod_key_prefix: if is_macos { "⌘" } else { "Ctrl+" },
            delete_key_cap: if is_macos { "⌫" } else { "Del" },
            case_insensitive_fs: is_windows,
            path_env_sep: if is_windows { ';' } else { ':' },
            fullfold_cli_exe: if is_windows {
                "fullfold-cli.exe"
            } else {
                "fullfold-cli"
            },
            reveal_in_file_manager_label: if is_macos {
                "在访达中显示"
            } else {
                "在资源管理器中显示"
            },
            quiet_cli_missing_help: if is_windows {
                "未检测到 quiet 命令。请确认已安装 Quiet 桌面版，且命令行已加入系统 PATH，然后重新检测。"
            } else if is_macos {
                "未检测到 quiet 命令。请在 Quiet「设置 → Agent」中安装命令行工具，然后重新检测。"
            } else {
                "未检测到 quiet 命令。请安装 Quiet CLI 并确保它在 PATH 中，然后重新检测。"
            },
            quiet_cli_missing_hint: if is_windows {
                "未检测到 quiet 命令。请确认已安装 Quiet 桌面版，并在 Quiet 设置里安装命令行工具后点「重新检测」。"
            } else if is_macos {
                "未检测到 quiet 命令。请在 Quiet「设置 → Agent」中安装命令行工具后点「重新检测」。"
            } else {
                "未检测到 quiet 命令。请安装 Quiet CLI 并确保它在 PATH 中，然后点「重新检测」。"
            },
        }
    }
}

/// 返回当前编译目标的平台能力快照。
pub(crate) const fn caps() -> PlatformCaps {
    PlatformCaps::for_platform(cfg!(target_os = "macos"), cfg!(target_os = "windows"))
}

/// 顶栏右侧为窗口控制按钮预留的水平偏移（macOS 交通灯在左侧，直接返回 `base`）。
pub(crate) fn topbar_right_inset(base: f32) -> f32 {
    if caps().window_controls_on_right {
        base + crate::WINDOW_CONTROLS_W
    } else {
        base
    }
}

/// 阅读器预设字体在当前平台上的候选字族列表（按顺序匹配第一个已安装字体）。
///
/// Windows 中文环境的字体族名会被 DirectWrite 本地化（“宋体/楷体/幼圆”），
/// 因此英文族名与本地化族名都需列出。
pub(crate) fn reader_font_candidates(preset: &str) -> &'static [&'static str] {
    if caps().is_macos {
        match preset {
            "serif" => &["Songti SC", "STSong", "SimSun", "宋体"],
            "kai" => &["Kaiti SC", "STKaiti", "KaiTi", "楷体"],
            "round" => &["Yuanti SC", "STYuanti", "YouYuan", "幼圆"],
            _ => &[],
        }
    } else {
        match preset {
            "serif" => &["SimSun", "宋体", "NSimSun", "新宋体", "Songti SC"],
            "kai" => &["KaiTi", "楷体", "STKaiti", "Kaiti SC"],
            "round" => &["YouYuan", "幼圆", "Yuanti SC", "STYuanti"],
            _ => &[],
        }
    }
}

/// 探测随应用分发的 `fullfold-cli`（PATH 或当前可执行文件同级目录）。
pub(crate) fn find_fullfold_cli() -> Option<PathBuf> {
    let c = caps();
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in path_var.split(c.path_env_sep) {
            if !dir.is_empty() {
                candidates.push(PathBuf::from(dir).join(c.fullfold_cli_exe));
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join(c.fullfold_cli_exe));
        }
    }
    candidates.into_iter().find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::PlatformCaps;

    #[test]
    fn macos_and_windows_caps_expose_expected_keys_and_labels() {
        let mac = PlatformCaps::for_platform(true, false);
        assert!(mac.is_macos && !mac.is_windows);
        assert!(!mac.window_controls_on_right);
        assert_eq!(mac.mod_key_cap, "⌘");
        assert_eq!(mac.mod_key_prefix, "⌘");
        assert_eq!(mac.delete_key_cap, "⌫");
        assert_eq!(mac.reveal_in_file_manager_label, "在访达中显示");
        assert_eq!(mac.fullfold_cli_exe, "fullfold-cli");
        assert_eq!(mac.path_env_sep, ':');

        let win = PlatformCaps::for_platform(false, true);
        assert!(!win.is_macos && win.is_windows);
        assert!(win.window_controls_on_right);
        assert_eq!(win.mod_key_cap, "Ctrl");
        assert_eq!(win.mod_key_prefix, "Ctrl+");
        assert_eq!(win.delete_key_cap, "Del");
        assert_eq!(win.reveal_in_file_manager_label, "在资源管理器中显示");
        assert_eq!(win.fullfold_cli_exe, "fullfold-cli.exe");
        assert_eq!(win.path_env_sep, ';');
        assert!(win.case_insensitive_fs);

        let linux = PlatformCaps::for_platform(false, false);
        assert!(linux.window_controls_on_right);
        assert_eq!(linux.mod_key_prefix, "Ctrl+");
        assert!(!linux.case_insensitive_fs);
    }
}
