//! Fullfold 统一「设置」弹窗（`⌘,` 或侧栏左下角 ⚙ 按钮打开）：
//! - 浏览器扩展：本地桥状态、6 位配对码、有效倒计时、一键复制/重新生成、打开扩展目录
//! - 外观与通用：浅色 / 深色 / 跟随系统、默认打开空间、重置分栏宽度
//! - 阅读器：字号、行距、版心宽度 + 即时排版预览
//! - 连接：Quiet.md CLI 状态与默认导出偏好 + 当前 Fullfold 库目录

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
    Extension,
    General,
    Reader,
    Connections,
}

impl SettingsTab {
    fn label(self) -> &'static str {
        match self {
            SettingsTab::Extension => "浏览器扩展",
            SettingsTab::General => "外观与通用",
            SettingsTab::Reader => "阅读器",
            SettingsTab::Connections => "连接",
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            SettingsTab::Extension => "连接 Chrome / Edge / Arc 扩展，捕获网页文章与防盗链图片",
            SettingsTab::General => "调整主题外观、默认进入空间与窗口分栏",
            SettingsTab::Reader => "自定义剪藏文章的排版字号、行距与阅读版心宽度",
            SettingsTab::Connections => "管理导出目标（Quiet.md / Notion / Obsidian）、本地库与命令行 AI 接入",
        }
    }

    fn icon(self) -> IconName {
        match self {
            SettingsTab::Extension => IconName::Globe,
            SettingsTab::General => IconName::Sun,
            SettingsTab::Reader => IconName::BookOpen,
            SettingsTab::Connections => IconName::Send,
        }
    }
}

const SETTINGS_TABS: [SettingsTab; 4] = [
    SettingsTab::Extension,
    SettingsTab::General,
    SettingsTab::Reader,
    SettingsTab::Connections,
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

/// 预留扩展位卡片（Notion / Obsidian）：状态「即将支持」，不可配置。
fn reserved_target_card(
    p: &Palette,
    letter: &'static str,
    name: &'static str,
    desc: &'static str,
) -> Div {
    v_flex()
        .min_w(px(0.))
        .rounded(px(crate::palette::RADIUS_CARD))
        .bg(p.subtle)
        .border_1()
        .border_color(p.divider)
        .p(px(13.))
        .gap(px(6.))
        .child(
            h_flex()
                .items_center()
                .justify_between()
                .child(
                    h_flex()
                        .items_center()
                        .gap(px(9.))
                        .child(
                            div()
                                .w(px(22.))
                                .h(px(22.))
                                .rounded(px(6.))
                                .bg(p.hover)
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_secondary)
                                .child(letter),
                        )
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text)
                                .child(name),
                        ),
                )
                .child(
                    div()
                        .px(px(8.))
                        .py(px(2.))
                        .rounded(px(crate::palette::RADIUS_PILL))
                        .bg(p.hover)
                        .text_size(px(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text_tertiary)
                        .child("即将支持"),
                ),
        )
        .child(
            div()
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .text_size(px(11.))
                .text_color(p.text_tertiary)
                .child(desc),
        )
}

mod shell;
mod extension;
mod general;
mod updates_tab;
mod reader;
mod connections;
mod video;
mod proxy;


#[cfg(test)]
mod tests {
    use super::settings_seg_phases;
    use crate::{AppSpace, ThemePref};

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
}
