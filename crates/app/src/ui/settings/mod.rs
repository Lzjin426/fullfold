//! Fullfold 统一「设置」弹窗（`⌘,` 或侧栏左下角 ⚙ 按钮打开），固定 6 栏：
//! - 通用：主题 / 透明效果 / 工作空间 / 分栏 / 快捷键速查 / 全局粘贴热键 / 软件更新
//! - 阅读器：字体（黑体/宋体/楷体/圆体）、首行缩进、字号、行距、版心宽度
//! - 浏览器插件：本地桥状态、6 位配对码、各浏览器版本
//! - 存储与数据：当前储存库、打开文件夹、切换/新建、重新扫描、缓存占用与清理、日志
//! - 连接：Quiet 可选联动与 AI 工具接入
//! - 高级：网络代理与视频下载引擎

use std::path::{Path, PathBuf};
use web_time::Instant;

use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::palette::{alpha_mul, inner_border_radius, transparent, Palette};
use crate::ui::shortcuts::current_combo_label;
use crate::ui::widgets::*;
use crate::update::{self, State as UpdateState};
use crate::{AppSpace, AppView, ThemePref};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SettingsTab {
    General,
    Reader,
    Extension,
    Storage,
    Connections,
    Advanced,
}

impl SettingsTab {
    fn label(self) -> &'static str {
        match self {
            SettingsTab::General => "通用",
            SettingsTab::Reader => "阅读器",
            SettingsTab::Extension => "浏览器插件",
            SettingsTab::Storage => "存储与数据",
            SettingsTab::Connections => "连接",
            SettingsTab::Advanced => "高级",
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            SettingsTab::General => "主题外观、工作空间、快捷键与软件更新",
            SettingsTab::Reader => "字体、字号、行距与版心宽度",
            SettingsTab::Extension => "连接 Chrome / Edge / Arc 插件，捕获网页文章与防盗链图片",
            SettingsTab::Storage => "当前储存库位置、缓存占用与本地文件安心承诺",
            SettingsTab::Connections => "Quiet.md 联动、AI 工具与其他外部连接",
            SettingsTab::Advanced => "网络代理与视频离线下载组件",
        }
    }

    fn icon(self) -> IconName {
        match self {
            SettingsTab::General => IconName::SlidersHorizontal,
            SettingsTab::Reader => IconName::BookOpen,
            SettingsTab::Extension => IconName::Globe,
            SettingsTab::Storage => IconName::HardDrive,
            SettingsTab::Connections => IconName::Link,
            SettingsTab::Advanced => IconName::Wrench,
        }
    }
}

const SETTINGS_TABS: [SettingsTab; 6] = [
    SettingsTab::General,
    SettingsTab::Reader,
    SettingsTab::Extension,
    SettingsTab::Storage,
    SettingsTab::Connections,
    SettingsTab::Advanced,
];

/// 设置弹窗四处分段共享滑块的相位（段单位 `idx/(N-1)`，0..=1）：
/// 主题 浅色/深色/跟随系统 → 0/0.5/1；默认空间 剪藏/图像 → 0/1；
/// 行距/版心按三段取值换算（行距取最近档）。构造与打开设置时据此无动画落位。
pub(crate) fn settings_seg_phases(
    theme: ThemePref,
    space: AppSpace,
    line_height: u32,
    reader_width: &str,
) -> (f32, f32, f32, f32) {
    let theme = match theme {
        ThemePref::Light => 0.0,
        ThemePref::Dark => 0.5,
        ThemePref::System => 1.0,
    };
    let space = if space == AppSpace::Clips { 0.0 } else { 1.0 };
    let lh_val = fullfold_core::config::typography::clamp_reader_line_height(line_height) as i32;
    let lh_ix = fullfold_core::config::typography::SETTINGS_LINE_HEIGHT_PRESETS
        .iter()
        .enumerate()
        .min_by_key(|(_, v)| (lh_val - **v as i32).abs())
        .map(|(i, _)| i)
        .unwrap_or(0);
    let rw_ix = match reader_width {
        "narrow" => 0,
        "wide" => 2,
        _ => 1,
    };
    (theme, space, lh_ix as f32 / 2.0, rw_ix as f32 / 2.0)
}

/// 阅读器正文字体预设的四段滑块相位（0..=1）：黑体/宋体/楷体/圆体 → 0 / 1/3 / 2/3 / 1。
pub(crate) fn reader_font_phase(font: &str) -> f32 {
    let presets = crate::ui::reader_pane::READER_FONT_PRESETS;
    let ix = presets
        .iter()
        .position(|(id, _)| *id == font)
        .unwrap_or(0);
    ix as f32 / presets.len().saturating_sub(1).max(1) as f32
}

/// 网络代理模式的三段滑块相位（0..=1）：跟随系统 / 手动 / 直连 → 0 / 0.5 / 1。
pub(crate) fn proxy_mode_phase(mode: fullfold_core::net::ProxyMode) -> f32 {
    match mode {
        fullfold_core::net::ProxyMode::System => 0.0,
        fullfold_core::net::ProxyMode::Manual => 0.5,
        fullfold_core::net::ProxyMode::Direct => 1.0,
    }
}

fn reveal_in_file_manager(path: &Path) {
    let _ = crate::platform::shell::open_path(path);
}

/// 随应用包内置的扩展目录优先；开发环境回退到仓库里构建好的 `extension/dist`。
fn find_extension_dist_dir() -> Option<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        for anc in exe.ancestors().take(6) {
            roots.push(anc.to_path_buf());
        }
    }
    // macOS：<App>.app/Contents/MacOS/<exe> → Contents/Resources/extension
    // Windows：安装目录旁 resources/extension。
    for root in &roots {
        for rel in [
            "Contents/Resources/extension",
            "Resources/extension",
            "resources/extension",
        ] {
            let dir = root.join(rel);
            if dir.join("manifest.json").is_file() {
                return Some(dir);
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        roots.push(cwd);
    }
    // 开发环境：仓库里已构建好的扩展目录。
    for root in &roots {
        let dist = root.join("extension").join("dist");
        if dist.join("manifest.json").is_file() {
            return Some(dist);
        }
    }
    None
}

/// 探测随应用分发的 `fullfold-cli`（安装包同级目录或 PATH）。
fn find_fullfold_cli() -> Option<PathBuf> {
    crate::platform::caps::find_fullfold_cli()
}

mod shell;
mod extension;
mod general;
mod updates_tab;
mod reader;
mod connections;
mod storage;
mod video;
mod proxy;


#[cfg(test)]
mod tests {
    use super::{proxy_mode_phase, reader_font_phase, settings_seg_phases};
    use crate::{AppSpace, ThemePref};
    use fullfold_core::net::ProxyMode;

    #[test]
    fn settings_seg_phases_map_preferences() {
        assert_eq!(
            settings_seg_phases(ThemePref::Light, AppSpace::Clips, 155, "narrow"),
            (0.0, 0.0, 0.0, 0.0)
        );
        assert_eq!(
            settings_seg_phases(ThemePref::Dark, AppSpace::Gallery, 175, "medium"),
            (0.5, 1.0, 0.5, 0.5)
        );
        assert_eq!(
            settings_seg_phases(ThemePref::System, AppSpace::Clips, 195, "wide"),
            (1.0, 0.0, 1.0, 1.0)
        );
        // 自定义行距取最近档（160→紧凑、190→宽松）；未知宽度按「适中」。
        assert_eq!(
            settings_seg_phases(ThemePref::Light, AppSpace::Clips, 160, "x").2,
            0.0
        );
        assert_eq!(
            settings_seg_phases(ThemePref::Light, AppSpace::Clips, 190, "x").2,
            1.0
        );
        assert_eq!(
            settings_seg_phases(ThemePref::Light, AppSpace::Clips, 175, "").3,
            0.5
        );
    }

    #[test]
    fn reader_font_and_proxy_mode_phases_map_all_presets() {
        assert!((reader_font_phase("system") - 0.0).abs() < 1e-6);
        assert!((reader_font_phase("serif") - (1.0 / 3.0)).abs() < 1e-6);
        assert!((reader_font_phase("kai") - (2.0 / 3.0)).abs() < 1e-6);
        assert!((reader_font_phase("round") - 1.0).abs() < 1e-6);
        assert!((reader_font_phase("unknown") - 0.0).abs() < 1e-6);

        assert_eq!(proxy_mode_phase(ProxyMode::System), 0.0);
        assert_eq!(proxy_mode_phase(ProxyMode::Manual), 0.5);
        assert_eq!(proxy_mode_phase(ProxyMode::Direct), 1.0);
    }
}
