//! 平台能力与语义文案唯一真相源：把 `target_os` / `windows` 分支从 `ui/` 全部收口到此层。

use std::path::PathBuf;

/// 当前运行平台的界面能力、键帽文案与系统惯例。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PlatformCaps {
    /// 是否 macOS（交通灯在左侧、主修饰键为 `⌘`）。
    pub is_macos: bool,
    /// 是否 Windows（大小写不敏感路径、`.exe` 可执行名、`;` 分隔 `PATH`）。
    pub is_windows: bool,
    /// 是否 Linux（Wayland 触控板像素流无 TouchPhase，需要静音间隔分界）。
    pub is_linux: bool,
    /// 是否网页演示（wasm32：鼠标滚轮与触控板同为像素流，需要启发式分类）。
    pub is_wasm: bool,
    /// 窗口控制按钮（最小化/最大化/关闭）是否位于标题栏右侧（Windows / Linux 为 true）。
    pub window_controls_on_right: bool,
    /// 平台主修饰键键帽文字（macOS `"⌘"` / 其他 `"Ctrl"`）。
    pub mod_key_cap: &'static str,
    /// 平台主修饰键组合前缀（macOS `"⌘"` / 其他 `"Ctrl+"`）。
    pub mod_key_prefix: &'static str,
    /// Shift 键帽文字（macOS `"⇧"` / 其他 `"Shift"`）。
    pub shift_key_cap: &'static str,
    /// Alt / Option 键帽文字（macOS `"⌥"` / 其他 `"Alt"`）。
    pub alt_key_cap: &'static str,
    /// 删除 / 退格键键帽文字（macOS `"⌫"` / 其他 `"Backspace"`）。
    pub delete_key_cap: &'static str,
    /// 回车键键帽文字（macOS `"↩"` / 其他 `"Enter"`）。
    pub enter_key_cap: &'static str,
    /// Control 键键帽文字（macOS `"⌃"` / 其他 `"Ctrl"`）。
    pub ctrl_key_cap: &'static str,
    /// 是否支持系统级全局热键。Linux 实际能力取决于当前桌面会话。
    pub supports_global_hotkey: bool,
    /// 是否支持「下次退出时更新」（仅 Windows 安装版支持退出后替换，macOS / Linux 不暴露该入口）。
    pub supports_update_on_quit: bool,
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
        Self::for_target(is_macos, is_windows, false)
    }

    /// 三分平台能力快照（含 Linux / wasm 手势环境标记）。
    pub(crate) const fn for_target_full(
        is_macos: bool,
        is_windows: bool,
        is_linux: bool,
        is_wasm: bool,
    ) -> Self {
        let mut caps = Self::for_target(is_macos, is_windows, is_wasm);
        caps.is_linux = is_linux;
        caps.supports_global_hotkey |= is_linux;
        caps.is_wasm = is_wasm;
        caps
    }

    /// 按给定编译目标构造能力快照。
    ///
    /// 网页演示（wasm）沿用 macOS 的左上角红黄绿圆点外观，右上角没有最小化/关闭
    /// 按钮，因此 `window_controls_on_right` 必须为 `false`；否则收起右侧信息栏后
    /// 顶栏会白让出 124px 空白。
    pub(crate) const fn for_target(is_macos: bool, is_windows: bool, is_wasm: bool) -> Self {
        Self {
            is_macos,
            is_windows,
            is_linux: false,
            is_wasm,
            window_controls_on_right: !is_macos && !is_wasm,
            mod_key_cap: if is_macos { "⌘" } else { "Ctrl" },
            mod_key_prefix: if is_macos { "⌘" } else { "Ctrl+" },
            shift_key_cap: if is_macos { "⇧" } else { "Shift" },
            alt_key_cap: if is_macos { "⌥" } else { "Alt" },
            delete_key_cap: if is_macos { "⌫" } else { "Backspace" },
            enter_key_cap: if is_macos { "↩" } else { "Enter" },
            ctrl_key_cap: if is_macos { "⌃" } else { "Ctrl" },
            supports_global_hotkey: is_windows || is_macos,
            supports_update_on_quit: is_windows,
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
                "未找到 Quiet 连接组件。请先安装 Quiet 桌面版；装好后点「重新检测」，也可以直接手动选择 quiet 程序。"
            } else if is_macos {
                "未找到 Quiet 连接组件。请在 Quiet 的「设置 → 连接 Agent」里安装连接组件，然后点「重新检测」。"
            } else {
                "未找到 Quiet 连接组件。请先安装 Quiet，然后在弹窗里手动选择 quiet 程序。"
            },
            quiet_cli_missing_hint: if is_windows {
                "未找到 Quiet 连接组件。请先安装 Quiet 桌面版；也可以在弹窗里手动选择 quiet 程序。"
            } else if is_macos {
                "未找到 Quiet 连接组件。请在 Quiet 的「设置 → 连接 Agent」里安装后点「重新检测」。"
            } else {
                "未找到 Quiet 连接组件。请先安装 Quiet，也可以在弹窗里手动选择 quiet 程序。"
            },
        }
    }
}

/// 返回当前编译目标的平台能力快照。
/// Windows 真实内核 build 号（RtlGetVersion 不受应用清单兼容层影响）。
#[cfg(target_os = "windows")]
pub(crate) fn windows_build_number() -> u32 {
    #[repr(C)]
    struct RtlOsVersionInfoW {
        dw_os_version_info_size: u32,
        dw_major_version: u32,
        dw_minor_version: u32,
        dw_build_number: u32,
        dw_platform_id: u32,
        sz_csd_version: [u16; 128],
    }

    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn RtlGetVersion(info: *mut RtlOsVersionInfoW) -> i32;
    }

    let mut info = RtlOsVersionInfoW {
        dw_os_version_info_size: std::mem::size_of::<RtlOsVersionInfoW>() as u32,
        dw_major_version: 0,
        dw_minor_version: 0,
        dw_build_number: 0,
        dw_platform_id: 0,
        sz_csd_version: [0; 128],
    };
    let status = unsafe { RtlGetVersion(&mut info) };
    if status == 0 { info.dw_build_number } else { 0 }
}

pub(crate) const fn caps() -> PlatformCaps {
    PlatformCaps::for_target_full(
        cfg!(target_os = "macos"),
        cfg!(target_os = "windows"),
        cfg!(target_os = "linux"),
        cfg!(target_family = "wasm"),
    )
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

/// 用户主目录（`HOME`，Windows 退回 `USERPROFILE`）。
pub(crate) fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()))
        .map(PathBuf::from)
}

/// 文稿目录：macOS / Linux 为 `~/Documents`，Windows 为 `%USERPROFILE%\Documents`。
pub(crate) fn documents_dir() -> Option<PathBuf> {
    home_dir().map(|home| home.join("Documents"))
}

/// 系统「下载」目录：默认直存 PDF 的位置（与 special_user_dirs 的约定一致）。
pub(crate) fn downloads_dir() -> Option<PathBuf> {
    home_dir().map(|home| home.join("Downloads"))
}

/// 一键建库的默认储存库位置：文稿目录下的 `Fullfold`。
pub(crate) fn default_library_root() -> Option<PathBuf> {
    documents_dir().map(|docs| docs.join(crate::ui::onboarding::DEFAULT_LIBRARY_FOLDER))
}

/// 「危险」的新建库落点判定：主目录 / 桌面 / 下载 / 文稿等特殊目录，
/// 或任何非空文件夹都不允许原地建库（否则会往桌面写 `.fullfold/` 并全盘扫描）。
/// 路径比较按平台大小写规则归一；目录可能不存在（如 Linux 无「桌面」）。
pub(crate) fn new_library_needs_subfolder(
    selected: &std::path::Path,
    special_dirs: &[PathBuf],
    dir_non_empty: bool,
) -> bool {
    if dir_non_empty {
        return true;
    }
    let c = caps();
    let norm = |p: &std::path::Path| {
        let text = p.to_string_lossy().replace('\\', "/");
        let text = text.trim_end_matches('/').to_string();
        if c.case_insensitive_fs {
            text.to_lowercase()
        } else {
            text
        }
    };
    let selected = norm(selected);
    special_dirs
        .iter()
        .map(|dir| norm(dir))
        .any(|dir| !dir.is_empty() && dir == selected)
}

/// 常见特殊目录集合（主目录 / 桌面 / 下载 / 文稿）；不存在的目录也保留，
/// 便于纯函数单测覆盖三端差异。
pub(crate) fn special_user_dirs() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(home) = home_dir() {
        out.push(home.join("Desktop"));
        out.push(home.join("Downloads"));
        out.push(home.join("Documents"));
        out.push(home);
    }
    out
}

/// 新建储存库的安全落点：选中特殊目录或非空文件夹时自动改用其下 `Fullfold`
/// 子文件夹；普通空文件夹则原地使用。
pub(crate) fn safe_new_library_target(
    selected: &std::path::Path,
    special_dirs: &[PathBuf],
    dir_non_empty: bool,
) -> PathBuf {
    if new_library_needs_subfolder(selected, special_dirs, dir_non_empty) {
        selected.join(crate::ui::onboarding::DEFAULT_LIBRARY_FOLDER)
    } else {
        selected.to_path_buf()
    }
}

/// 目录是否非空（只有 `.DS_Store` 视为空）；读不了目录按非空处理，走安全子文件夹。
pub(crate) fn dir_has_entries(dir: &std::path::Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return true;
    };
    entries.flatten().any(|entry| {
        entry.file_name().to_string_lossy() != ".DS_Store"
    })
}

/// 只读列出资料库已缓存缩略图里最近的 `limit` 张（供切库卡片封面，最多叠 2 张）。
///
/// 只读取 `<图库>/.fullfold/cache/thumbs/v2-*.jpg|png`，绝不创建目录或生成缩略图；
/// 旧版无版本段的黑底缓存不参与；同一源文件的不同尺寸/格式只取一张；
/// 目录不存在 / 不可读或网页演示环境返回空。
pub(crate) fn cached_library_thumb_samples(
    root: &std::path::Path,
    limit: usize,
) -> Vec<PathBuf> {
    #[cfg(target_family = "wasm")]
    {
        let _ = (root, limit);
        Vec::new()
    }
    #[cfg(not(target_family = "wasm"))]
    {
        if limit == 0 {
            return Vec::new();
        }
        let dir = fullfold_core::meta_dir(root).join("cache").join("thumbs");
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return Vec::new();
        };
        let mut files: Vec<(std::time::SystemTime, String, PathBuf)> = entries
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                let file_name = path.file_name().and_then(|name| name.to_str())?;
                let parsed = fullfold_core::thumb_names::decode(file_name)?;
                let meta = entry.metadata().ok()?;
                if !meta.is_file() {
                    return None;
                }
                Some((
                    meta.modified().unwrap_or(std::time::UNIX_EPOCH),
                    parsed.key,
                    path,
                ))
            })
            .collect();
        files.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.2.cmp(&b.2)));
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::with_capacity(limit.min(files.len()));
        for (_, key, path) in files {
            // 同一源键不同尺寸 / jpg 与 png 只取一张，避免同图重复入封面。
            if !seen.insert(key) {
                continue;
            }
            out.push(path);
            if out.len() >= limit {
                break;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::{new_library_needs_subfolder, safe_new_library_target, PlatformCaps};
    use std::path::{Path, PathBuf};

    fn specials() -> Vec<PathBuf> {
        vec![
            PathBuf::from("/home/alice/Desktop"),
            PathBuf::from("/home/alice/Downloads"),
            PathBuf::from("/home/alice/Documents"),
            PathBuf::from("/home/alice"),
        ]
    }

    #[test]
    fn desktop_documents_downloads_and_home_always_get_subfolder() {
        for dir in [
            "/home/alice/Desktop",
            "/home/alice/Downloads",
            "/home/alice/Documents",
            "/home/alice",
        ] {
            let selected = Path::new(dir);
            let target = safe_new_library_target(selected, &specials(), false);
            assert_eq!(
                target,
                selected.join("Fullfold"),
                "{dir} 不允许原地建库"
            );
        }
        // 尾部分隔符不影响判定。
        assert!(new_library_needs_subfolder(
            Path::new("/home/alice/Desktop/"),
            &specials(),
            false
        ));
    }

    #[test]
    fn non_empty_or_unreadable_dirs_also_get_subfolder() {
        let ordinary = Path::new("/home/alice/Pictures/Inbox");
        assert!(!new_library_needs_subfolder(ordinary, &specials(), false));
        assert_eq!(
            safe_new_library_target(ordinary, &specials(), false),
            ordinary
        );
        // 非空目录：即便不是特殊目录也不原地建库。
        assert!(new_library_needs_subfolder(ordinary, &specials(), true));
        assert_eq!(
            safe_new_library_target(ordinary, &specials(), true),
            ordinary.join("Fullfold")
        );
    }

    #[test]
    fn macos_and_windows_caps_expose_expected_keys_and_labels() {
        let mac = PlatformCaps::for_platform(true, false);
        assert!(mac.is_macos && !mac.is_windows);
        assert!(!mac.window_controls_on_right);
        assert_eq!(mac.mod_key_cap, "⌘");
        assert_eq!(mac.mod_key_prefix, "⌘");
        assert_eq!(mac.shift_key_cap, "⇧");
        assert_eq!(mac.alt_key_cap, "⌥");
        assert_eq!(mac.delete_key_cap, "⌫");
        assert_eq!(mac.enter_key_cap, "↩");
        assert_eq!(mac.ctrl_key_cap, "⌃");
        assert!(mac.supports_global_hotkey);
        assert!(!mac.supports_update_on_quit);
        assert_eq!(mac.reveal_in_file_manager_label, "在访达中显示");
        assert_eq!(mac.fullfold_cli_exe, "fullfold-cli");
        assert_eq!(mac.path_env_sep, ':');

        let win = PlatformCaps::for_platform(false, true);
        assert!(!win.is_macos && win.is_windows);
        assert!(win.window_controls_on_right);
        assert_eq!(win.mod_key_cap, "Ctrl");
        assert_eq!(win.mod_key_prefix, "Ctrl+");
        assert_eq!(win.shift_key_cap, "Shift");
        assert_eq!(win.alt_key_cap, "Alt");
        assert_eq!(win.delete_key_cap, "Backspace");
        assert_eq!(win.enter_key_cap, "Enter");
        assert_eq!(win.ctrl_key_cap, "Ctrl");
        assert!(win.supports_global_hotkey);
        assert!(win.supports_update_on_quit);
        assert_eq!(win.reveal_in_file_manager_label, "在资源管理器中显示");
        assert_eq!(win.fullfold_cli_exe, "fullfold-cli.exe");
        assert_eq!(win.path_env_sep, ';');
        assert!(win.case_insensitive_fs);

        let linux = PlatformCaps::for_platform(false, false);
        assert!(linux.window_controls_on_right);
        assert_eq!(linux.mod_key_prefix, "Ctrl+");
        assert!(!linux.case_insensitive_fs);
        assert!(!linux.supports_global_hotkey);
        assert!(!linux.supports_update_on_quit);

        // 网页演示：沿用 macOS 左上角圆点，右上角无窗口控制按钮，因此不避让。
        let wasm = PlatformCaps::for_target(false, false, true);
        assert!(!wasm.is_macos && !wasm.is_windows);
        assert!(!wasm.window_controls_on_right);
        assert!(wasm.is_wasm);
        assert!(!wasm.supports_global_hotkey);
        assert_eq!(wasm.mod_key_prefix, "Ctrl+");

        let linux_full = PlatformCaps::for_target_full(false, false, true, false);
        assert!(linux_full.is_linux && !linux_full.is_wasm);
        assert!(linux_full.supports_global_hotkey);
        assert!(!linux_full.supports_update_on_quit);
    }
}
