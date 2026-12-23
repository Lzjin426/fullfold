//! 设置页共享视觉令牌（浅色 / 深色）：中性灰桌面感，与全应用 `palette` 同一明暗语言。
//!
//! - 右侧面板：浅色近白微灰、深色中性炭灰；分组是更亮一档的白色 / 炭灰卡片；
//! - 左侧导航底色不在此定义：统一取自 `palette::glass_panel` 和 `translucent_glass` 开关，
//!   与主页、外部图库侧栏共用同一份中性磨砂玻璃，关闭透明后统一回落实底 `palette.sidebar`。

use crate::palette::{Palette, with_alpha};
use gpui_kit::*;

fn hex(v: u32) -> Hsla {
    gpui_kit::rgb(v).into()
}

fn shadow(color: Hsla, x: f32, y: f32, blur: f32, spread: f32) -> BoxShadow {
    BoxShadow {
        color,
        offset: point(px(x), px(y)),
        blur_radius: px(blur),
        spread_radius: px(spread),
        inset: false,
    }
}

#[derive(Clone)]
pub(crate) struct SettingsStyle {
    pub is_dark: bool,
    pub modal_bg: Hsla,
    pub rail_bg: Hsla,
    pub group_bg: Hsla,
    pub control_bg: Hsla,
    pub seg_bg: Hsla,
    pub seg_active: Hsla,
    pub divider: Hsla,
    pub border_soft: Hsla,
    pub border_focus: Hsla,
    pub text_strong: Hsla,
    pub text: Hsla,
    pub text2: Hsla,
    pub text3: Hsla,
    pub hover: Hsla,
    pub nav_active_bg: Hsla,
    pub ink: Hsla,
    pub ink_hover: Hsla,
    pub ink_fg: Hsla,
    pub warn_text: Hsla,
    pub danger: Hsla,
    pub danger_hover: Hsla,
    pub ok_dot: Hsla,
    pub dialog_shadow: Vec<BoxShadow>,
    pub popover_shadow: Vec<BoxShadow>,
    pub group_padding: (f32, f32),
    pub group_shadow: Vec<BoxShadow>,
    pub seg_thumb_shadow: Vec<BoxShadow>,
}

impl SettingsStyle {
    /// 仅设置弹窗使用紧凑平面分组，其他复用控件的窗口仍用原配色与留白。
    pub(crate) fn dialog(is_dark: bool) -> Self {
        let mut s = Self::for_palette(is_dark);
        s.modal_bg = hex(if is_dark { 0x1C1C1E } else { 0xFFFFFF });
        s.rail_bg = super::ambient::settings_rail_ambient_base(is_dark);
        s.group_bg = hex(if is_dark { 0x28282B } else { 0xF7F7F8 });
        s.nav_active_bg = if is_dark {
            with_alpha(0xFFFFFF, 0.075)
        } else {
            with_alpha(0x171922, 0.055)
        };
        s.group_shadow.clear();
        s.group_padding = (12., 0.);
        s
    }

    pub(crate) fn for_palette(is_dark: bool) -> Self {
        if is_dark {
            Self {
                // 中性炭灰：面板比卡片深一档，文字保持中性白不泛蓝。
                is_dark,
                modal_bg: hex(0x1E1E20),
                rail_bg: hex(0x1B1B1D),
                group_bg: hex(0x29292C),
                control_bg: hex(0x333336),
                seg_bg: hex(0x1A1A1C),
                seg_active: hex(0x353538),
                divider: with_alpha(0xFFFFFF, 0.07),
                border_soft: with_alpha(0xFFFFFF, 0.10),
                border_focus: with_alpha(0xFFFFFF, 0.30),
                text_strong: hex(0xF2F2F4),
                text: hex(0xE3E3E6),
                text2: hex(0x9C9CA2),
                text3: hex(0x707077),
                hover: with_alpha(0xFFFFFF, 0.055),
                nav_active_bg: hex(0x2C2C2F),
                ink: hex(0xEEEEF0),
                ink_hover: hex(0xFFFFFF),
                ink_fg: hex(0x18181A),
                warn_text: hex(0xFBBF24),
                danger: hex(0xF87171),
                danger_hover: hex(0xFCA5A5),
                ok_dot: hex(0x4ADE80),
                dialog_shadow: vec![
                    shadow(hsla(0., 0., 0., 0.58), 0., 26., 60., 0.),
                    shadow(with_alpha(0xFFFFFF, 0.09), 0., 0., 0., 1.),
                ],
                popover_shadow: vec![
                    shadow(hsla(0., 0., 0., 0.54), 0., 16., 38., 0.),
                    shadow(with_alpha(0xFFFFFF, 0.10), 0., 0., 0., 1.),
                ],
                group_padding: (15., 2.),
                group_shadow: vec![shadow(with_alpha(0xFFFFFF, 0.07), 0., 0., 0., 1.)],
                seg_thumb_shadow: vec![shadow(hsla(0., 0., 0., 0.42), 0., 1., 3., 0.)],
            }
        } else {
            Self {
                // 中性浅灰：面板近白微灰、分组纯白微浮，边线与投影全部用中性黑透明度。
                is_dark,
                modal_bg: hex(0xF6F6F7),
                rail_bg: hex(0xF4F4F5),
                group_bg: hex(0xFFFFFF),
                control_bg: hex(0xFFFFFF),
                seg_bg: hex(0xEEEEF0),
                seg_active: hex(0xFFFFFF),
                divider: with_alpha(0x000000, 0.065),
                border_soft: with_alpha(0x000000, 0.09),
                border_focus: with_alpha(0x000000, 0.26),
                text_strong: hex(0x1D1D1F),
                text: hex(0x2E2E32),
                text2: hex(0x5E5E65),
                text3: hex(0x8A8A90),
                hover: with_alpha(0x000000, 0.045),
                nav_active_bg: hex(0xFFFFFF),
                ink: hex(0x1D1D1F),
                ink_hover: hex(0x303034),
                ink_fg: hex(0xFFFFFF),
                warn_text: hex(0xB45309),
                danger: hex(0xDC2626),
                danger_hover: hex(0xEF4444),
                ok_dot: hex(0x16A34A),
                dialog_shadow: vec![
                    shadow(with_alpha(0x000000, 0.16), 0., 22., 54., 0.),
                    shadow(with_alpha(0x000000, 0.05), 0., 4., 12., 0.),
                    shadow(with_alpha(0x000000, 0.075), 0., 0., 0., 1.),
                ],
                popover_shadow: vec![
                    shadow(with_alpha(0x000000, 0.14), 0., 12., 30., 0.),
                    shadow(with_alpha(0x000000, 0.06), 0., 2., 6., 0.),
                    shadow(with_alpha(0x000000, 0.08), 0., 0., 0., 1.),
                ],
                group_padding: (15., 2.),
                group_shadow: vec![
                    shadow(with_alpha(0x000000, 0.045), 0., 0., 0., 1.),
                    shadow(with_alpha(0x000000, 0.03), 0., 1., 2., 0.),
                ],
                seg_thumb_shadow: vec![shadow(with_alpha(0x000000, 0.09), 0., 1., 2., 0.)],
            }
        }
    }
}

/// 离线视频管理弹窗（方案 A「原生清单」）专用视觉令牌：色值与原型 1:1 对齐，
/// 其他设置页继续使用 `SettingsStyle`，互不影响。
#[derive(Clone)]
pub(crate) struct VideoManagerStyle {
    pub is_dark: bool,
    /// 弹窗外壳底：浅 #F6F6F7 / 深 #1E1E20。
    pub shell: Hsla,
    /// 列表卡与确认层内小卡：浅 #FFFFFF / 深 #29292C。
    pub card: Hsla,
    /// 主文字：浅 #1D1D1F / 深 #F5F5F7。
    pub primary: Hsla,
    /// 副文字：浅 #707078 / 深 #A6A6AD。
    pub sub: Hsla,
    /// 次文字：浅 #4E4E55 / 深 #C4C4CA。
    pub secondary: Hsla,
    pub divider: Hsla,
    pub hover: Hsla,
    pub accent: Hsla,
    pub accent_border: Hsla,
    pub danger: Hsla,
    pub danger_hover: Hsla,
    pub selected_bg: Hsla,
    pub ink: Hsla,
    pub ink_hover: Hsla,
    pub ink_fg: Hsla,
    pub thumb_bg: Hsla,
    pub badge_bg: Hsla,
    pub badge_fg: Hsla,
    pub dialog_shadow: Vec<BoxShadow>,
    pub popover_shadow: Vec<BoxShadow>,
    pub segment_shadow: Vec<BoxShadow>,
}

impl VideoManagerStyle {
    pub(crate) fn new(p: &Palette) -> Self {
        let base = SettingsStyle::dialog(p.is_dark);
        if p.is_dark {
            Self {
                is_dark: true,
                shell: hex(0x1E1E20),
                card: hex(0x29292C),
                primary: hex(0xF5F5F7),
                sub: hex(0xA6A6AD),
                secondary: hex(0xC4C4CA),
                divider: p.divider,
                hover: p.hover,
                accent: p.accent,
                accent_border: with_alpha(0x409CFF, 0.23),
                danger: p.danger,
                danger_hover: hex(0xFF7075),
                selected_bg: with_alpha(0x409CFF, 0.15),
                ink: hex(0xF5F5F7),
                ink_hover: hex(0xFFFFFF),
                ink_fg: hex(0x29292C),
                thumb_bg: hex(0x343437),
                badge_bg: with_alpha(0x101014, 0.72),
                badge_fg: white(),
                dialog_shadow: base.dialog_shadow.clone(),
                popover_shadow: base.popover_shadow.clone(),
                segment_shadow: base.seg_thumb_shadow.clone(),
            }
        } else {
            Self {
                is_dark: false,
                shell: hex(0xF6F6F7),
                card: hex(0xFFFFFF),
                primary: hex(0x1D1D1F),
                sub: hex(0x707078),
                secondary: hex(0x4E4E55),
                divider: p.divider,
                hover: p.hover,
                accent: p.accent,
                accent_border: with_alpha(0x2F7CF6, 0.23),
                danger: p.danger,
                danger_hover: hex(0xF05A5E),
                selected_bg: with_alpha(0x2F7CF6, 0.083),
                ink: hex(0x1D1D1F),
                ink_hover: hex(0x303034),
                ink_fg: hex(0xFFFFFF),
                thumb_bg: hex(0xF0F0F2),
                badge_bg: with_alpha(0x101014, 0.72),
                badge_fg: white(),
                dialog_shadow: base.dialog_shadow.clone(),
                popover_shadow: base.popover_shadow.clone(),
                segment_shadow: base.seg_thumb_shadow.clone(),
            }
        }
    }
}
