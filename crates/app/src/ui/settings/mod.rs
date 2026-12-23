//! Fullfold 统一「设置」弹窗（`⌘,` 或侧栏左下角 ⚙ 按钮打开），分为 11 页：
//! - 通用：外观（主题 / 界面语言 / 侧栏透明玻璃）、工作区（启动默认进入 / 分栏宽度）
//! - 快捷键：实时过滤速查与跨平台键帽（支持平台含全局热键开关；按 `?` 直达）
//! - 阅读器：排版（字号 / 行距 / 版心宽度 / 字体 / 首行缩进）与预览
//! - 浏览器插件：连接状态、6 位配对码、安装步骤与管理
//! - 存储与数据：当前储存库、磁盘占用与回收站、日志
//! - 连接：笔记软件导出与系统照片
//! - Agent：本地资料库授权、命令行检测与技能安装
//! - 使用指南：安装与常用操作
//! - 意见反馈：提交反馈（图片，自动附带软件版本与系统版本）与「我的反馈」状态追踪
//! - 高级：隐私、网络代理与视频离线组件
//! - 关于：品牌头、软件更新、相关链接与版本历史

use std::path::{Path, PathBuf};
use web_time::Instant;

use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::ui::widgets::*;
use crate::update::{self, State as UpdateState};
use crate::{AppSpace, AppView, ThemePref};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SettingsTab {
    General,
    Shortcuts,
    Reader,
    Translation,
    Extension,
    Storage,
    CloudSync,
    Migration,
    Connections,
    Agent,
    Advanced,
    Guide,
    Feedback,
    About,
}

pub(crate) fn settings_tab(name: &str) -> Option<SettingsTab> {
    match name.to_ascii_lowercase().as_str() {
        "extension" | "ext" | "browser" | "browsers" => Some(SettingsTab::Extension),
        "general" | "appearance" => Some(SettingsTab::General),
        "shortcuts" | "shortcut" | "keys" => Some(SettingsTab::Shortcuts),
        "reader" | "reading" => Some(SettingsTab::Reader),
        "translation" | "translate" | "ai" => Some(SettingsTab::Translation),
        "connections" | "conn" | "quiet" => Some(SettingsTab::Connections),
        "agent" | "cli" => Some(SettingsTab::Agent),
        "advanced" | "adv" => Some(SettingsTab::Advanced),
        "guide" | "help" | "usage" => Some(SettingsTab::Guide),
        "storage" | "data" => Some(SettingsTab::Storage),
        "cloud" | "cloud-sync" | "sync" => Some(SettingsTab::CloudSync),
        "migration" | "migrate" | "export" | "import" => Some(SettingsTab::Migration),
        "feedback" | "opinion" | "report" => Some(SettingsTab::Feedback),
        "about" | "update" | "updates" => Some(SettingsTab::About),
        _ => None,
    }
}

impl SettingsTab {
    fn label(self) -> &'static str {
        match self {
            SettingsTab::General => crate::i18n::t("通用"),
            SettingsTab::Shortcuts => crate::i18n::t("快捷键"),
            SettingsTab::Reader => crate::i18n::t("阅读器"),
            SettingsTab::Translation => crate::i18n::t("翻译与 AI"),
            SettingsTab::Extension => crate::i18n::t("浏览器插件"),
            SettingsTab::Storage => crate::i18n::t("存储与数据"),
            SettingsTab::CloudSync => crate::i18n::t("云同步"),
            SettingsTab::Migration => crate::i18n::t("导入与导出"),
            SettingsTab::Connections => crate::i18n::t("连接"),
            SettingsTab::Agent => "Agent",
            SettingsTab::Advanced => crate::i18n::t("高级"),
            SettingsTab::Guide => crate::i18n::t("使用指南"),
            SettingsTab::Feedback => crate::i18n::t("意见反馈"),
            SettingsTab::About => crate::i18n::t("关于与更新"),
        }
    }

    fn icon(self) -> IconName {
        match self {
            SettingsTab::General => IconName::SlidersHorizontal,
            SettingsTab::Shortcuts => IconName::Keyboard,
            SettingsTab::Reader => IconName::BookOpen,
            SettingsTab::Translation => IconName::Languages,
            SettingsTab::Extension => IconName::Globe,
            SettingsTab::Storage => IconName::HardDrive,
            SettingsTab::CloudSync => IconName::CloudSync,
            SettingsTab::Migration => IconName::FolderInput,
            SettingsTab::Connections => IconName::Link,
            SettingsTab::Agent => IconName::Terminal,
            SettingsTab::Advanced => IconName::Wrench,
            SettingsTab::Guide => IconName::FileText,
            SettingsTab::Feedback => IconName::Inbox,
            SettingsTab::About => IconName::Info,
        }
    }
}

/// 设置弹窗外壳几何：宽度上限、高度上限与右侧页头高度（通知避让共用同一份数值）。
pub(crate) const SETTINGS_MODAL_MAX_W: f32 = 740.0;
pub(crate) const SETTINGS_MODAL_MAX_H: f32 = 560.0;
pub(crate) const SETTINGS_HEADER_H: f32 = 55.0;

/// 矮窗给系统标题栏保留空间，通知与面板共用同一高度。
pub(crate) fn settings_height(viewport_h: f32) -> f32 {
    (viewport_h - 72.).clamp(280., SETTINGS_MODAL_MAX_H)
}

pub(crate) const SETTINGS_TABS: [SettingsTab; 14] = [
    SettingsTab::General,
    SettingsTab::Shortcuts,
    SettingsTab::Reader,
    SettingsTab::Translation,
    SettingsTab::Extension,
    SettingsTab::Storage,
    SettingsTab::CloudSync,
    SettingsTab::Migration,
    SettingsTab::Connections,
    SettingsTab::Agent,
    SettingsTab::Advanced,
    SettingsTab::Guide,
    SettingsTab::Feedback,
    SettingsTab::About,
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
    let ix = presets.iter().position(|(id, _)| *id == font).unwrap_or(0);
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

impl AppView {
    /// 设置页头标题与右侧附加动作（云同步场景随场景变化并可能带「返回当前存储」）。
    pub(crate) fn settings_page_header(
        &mut self,
        tab: SettingsTab,
        cx: &mut Context<Self>,
    ) -> (String, Option<AnyElement>) {
        #[cfg(not(target_family = "wasm"))]
        if tab == SettingsTab::CloudSync {
            return (
                self.cloud_sync_page_title().to_string(),
                self.render_cloud_sync_header_action(cx),
            );
        }
        let _ = cx;
        (tab.label().to_string(), None)
    }

    /// 设置 › 云同步正文（网页演示不开放设置，返回空占位）。
    fn cloud_tab_body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        #[cfg(not(target_family = "wasm"))]
        {
            self.render_settings_cloud_sync(window, cx)
        }
        #[cfg(target_family = "wasm")]
        {
            let _ = (window, cx);
            v_flex()
        }
    }
}

pub(crate) fn reveal_in_file_manager(path: &Path) {
    let _ = crate::platform::shell::open_path(path);
}

/// 随应用包内置的扩展目录优先；开发环境回退到仓库里构建好的 `extension/dist`。
pub(crate) fn find_extension_dist_dir() -> Option<PathBuf> {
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

mod about;
mod about_more;
mod advanced;
#[cfg(not(target_family = "wasm"))]
mod cloud_sync;
mod agent;
mod ambient;
mod connections;
mod esc_actions;
mod extension;
mod extension_install;
mod extension_overview;
mod extension_sessions;
mod feedback;
mod general;
mod guide;
mod proxy;
mod reader;
pub(crate) mod rows;
mod shell;
mod shortcuts;
mod storage;
mod style;
mod translation;
mod translation_prefs;
mod video;
mod video_manager;
mod video_manager_confirm;
mod video_manager_row;

pub(crate) use rows::{
    CONTROL_H, CONTROL_RADIUS, SECTION_GAP, SettingsButtonKind, button_shell, group_surface,
    ink_switch, muted_note, neutral_seg, neutral_seg_option, row_info, section, setting_row,
    small_button,
};
pub(crate) use esc_actions::*;
pub(crate) use style::SettingsStyle;

#[cfg(test)]
mod tests {
    use super::rows::{
        CONTROL_FONT_SIZE, CONTROL_H, CONTROL_RADIUS, ControlWidth, ROW_MIN_H, SECTION_GAP,
        SEG_PAD, SEG_RADIUS, SEG_THUMB_H, SEG_THUMB_RADIUS,
    };
    use super::esc_actions::{
        SettingsEscAction, SettingsTabFocusAction, clear_settings_close_state, settings_esc_action,
        settings_tab_focus_action,
    };
    use super::{
        SETTINGS_TABS, SettingsTab, proxy_mode_phase, reader_font_phase, settings_seg_phases,
        settings_tab,
    };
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
    fn settings_escape_layers_dropdown_and_shortcut_search_before_dialog() {
        assert_eq!(
            settings_esc_action(true, true, true, true),
            SettingsEscAction::IgnoreIme
        );
        assert_eq!(
            settings_esc_action(true, false, true, false),
            SettingsEscAction::IgnoreIme
        );
        assert_eq!(
            settings_esc_action(false, true, false, false),
            SettingsEscAction::CloseLanguageDropdown
        );
        assert_eq!(
            settings_esc_action(false, true, true, true),
            SettingsEscAction::CloseLanguageDropdown
        );
        assert_eq!(
            settings_esc_action(false, false, true, true),
            SettingsEscAction::ClearShortcutQuery
        );
        assert_eq!(
            settings_esc_action(false, false, true, false),
            SettingsEscAction::CloseSettings
        );
        assert_eq!(
            settings_esc_action(false, false, false, true),
            SettingsEscAction::CloseSettings
        );
    }

    #[test]
    fn settings_tab_switch_restores_focus_when_leaving_input_tabs() {
        assert_eq!(
            settings_tab_focus_action(Some(SettingsTab::General), SettingsTab::Shortcuts),
            SettingsTabFocusAction::FocusShortcutSearch
        );
        assert_eq!(
            settings_tab_focus_action(Some(SettingsTab::Shortcuts), SettingsTab::General),
            SettingsTabFocusAction::RestoreGridFocus
        );
        assert_eq!(
            settings_tab_focus_action(Some(SettingsTab::Advanced), SettingsTab::About),
            SettingsTabFocusAction::RestoreGridFocus
        );
        assert_eq!(
            settings_tab_focus_action(Some(SettingsTab::General), SettingsTab::Reader),
            SettingsTabFocusAction::KeepCurrent
        );
        assert_eq!(
            settings_tab_focus_action(Some(SettingsTab::CloudSync), SettingsTab::General),
            SettingsTabFocusAction::RestoreGridFocus
        );
    }

    #[test]
    fn close_settings_state_clears_tab_dropdown_and_shortcut_query() {
        let mut tab = Some(SettingsTab::Shortcuts);
        let mut lang_open = true;
        let mut query = String::from("archive");
        clear_settings_close_state(&mut tab, &mut lang_open, &mut query);
        assert_eq!(tab, None);
        assert!(!lang_open);
        assert!(query.is_empty());
    }

    #[test]
    fn control_width_tiers_and_visual_metrics_are_unified() {
        assert_eq!(ControlWidth::Auto.px_value(), None);
        assert_eq!(ControlWidth::Compact.px_value(), Some(124.0));
        assert_eq!(ControlWidth::Medium.px_value(), Some(176.0));
        assert_eq!(ControlWidth::Wide.px_value(), Some(236.0));
        assert_eq!(CONTROL_H, 28.0);
        assert_eq!(CONTROL_RADIUS, 8.0);
        assert_eq!(CONTROL_FONT_SIZE, 12.0);
        assert_eq!(SEG_RADIUS, 9.0);
        assert_eq!(SEG_THUMB_RADIUS, 6.0);
        assert_eq!(SEG_THUMB_H, 24.0);
        assert_eq!(SEG_PAD, 3.0);
        assert_eq!(SEG_THUMB_H + SEG_PAD * 2.0, 30.0);
        assert_eq!(ROW_MIN_H, 41.0);
        assert_eq!(SECTION_GAP, 18.0);
    }

    #[test]
    fn shortcuts_tab_sits_between_general_and_reader_with_bilingual_labels() {
        assert_eq!(SETTINGS_TABS[0], SettingsTab::General);
        assert_eq!(SETTINGS_TABS[1], SettingsTab::Shortcuts);
        assert_eq!(SETTINGS_TABS[2], SettingsTab::Reader);
        assert_eq!(SETTINGS_TABS[3], SettingsTab::Translation);
        assert_eq!(SETTINGS_TABS[6], SettingsTab::CloudSync);
        assert_eq!(SETTINGS_TABS[7], SettingsTab::Migration);
        assert_eq!(
            SETTINGS_TABS[8..10],
            [SettingsTab::Connections, SettingsTab::Agent]
        );
        for alias in ["cloud", "cloud-sync", "sync"] {
            assert_eq!(settings_tab(alias), Some(SettingsTab::CloudSync));
        }
        assert_eq!(SettingsTab::CloudSync.label(), "云同步");
        assert_eq!(SettingsTab::Migration.label(), "导入与导出");
        for (i, tab) in SETTINGS_TABS.iter().enumerate() {
            assert!(!SETTINGS_TABS[..i].contains(tab));
        }

        assert_eq!(
            crate::i18n::translate_for(crate::i18n::Lang::ZhCn, "快捷键"),
            "快捷键"
        );
        assert_eq!(
            crate::i18n::translate_for(crate::i18n::Lang::En, "快捷键"),
            "Shortcuts"
        );
        assert_eq!(
            crate::i18n::translate_for(crate::i18n::Lang::En, "全局热键"),
            "Global hotkeys"
        );
    }

    #[test]
    fn shared_switch_off_state_keeps_knob_and_outline_contrast() {
        for dark in [false, true] {
            let s = crate::ui::widgets::SwitchColors::new(dark);
            assert!(
                (s.switch_off_knob.l - s.switch_off.l).abs() > 0.25,
                "关闭态圆点与槽底明度差不足：dark={dark}"
            );
            assert!(
                s.switch_off_border.a > 0.08,
                "关闭态缺少可见轮廓：dark={dark}"
            );
        }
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
