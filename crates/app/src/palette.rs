//! Resurf 气质视觉色彩系统（全出血纯白画廊 + 轻雾面侧栏/检查器 + 苹果系统蓝）。
//!
//! 核心原则：
//! 1. 所有未选中、未悬停的交互行背景一律透明，彻底避免半透明叠加产生的“方块补丁”。
//! 2. 中间内容画布保持高通透纯白（浅色）/ 深炭黑（深色），最大化衬托摄影与设计素材本身。
//! 3. 侧栏与检查器在 macOS 上叠加原生毛玻璃（WindowBackgroundAppearance::Blurred），
//!    在 Windows/Linux 上采用干净纯净的微灰实色，跨平台视觉一致。

use gpui_kit::{hsla, rgb, Hsla};

#[derive(Clone, Copy)]
pub struct Palette {
    /// 中间主画布底（纯白 / 深炭黑）
    pub canvas: Hsla,
    /// 左侧栏与右侧检查器底（macOS 高透白雾面 / 非 macOS 纯净微灰）
    pub sidebar: Hsla,
    /// 悬浮胶囊 / 弹层 / 对话框实色底
    pub raised: Hsla,
    /// 信息卡片 / 标签小药丸的极淡底
    pub subtle: Hsla,
    /// 交互项悬停底（配合 alpha_mul 从完全透明平滑淡入）
    pub hover: Hsla,
    /// 交互项选中 / 激活柔灰底
    pub active: Hsla,
    /// 主文字
    pub text: Hsla,
    /// 次级文字
    pub text_secondary: Hsla,
    /// 弱文字（计数 / 分组标题 / 占位）
    pub text_tertiary: Hsla,
    /// 选中描边 / 勾选徽章 / 焦点强调色（清脆系统蓝）
    pub accent: Hsla,
    /// 极淡强调底
    pub accent_soft: Hsla,
    /// 危险 / 删除色
    pub danger: Hsla,
    /// 三栏 1px 极细分隔线
    pub divider: Hsla,
    /// 悬浮胶囊 / 弹层细腻描边
    pub border: Hsla,
    /// 卡片外缘极淡防融边描边（保护纯白背景图片）
    pub card_border: Hsla,
    /// 缩略图悬浮微徽章底
    pub badge: Hsla,
    pub is_dark: bool,
}

/// 干净明快的文件夹图标色盘（直接上色到文件夹图标本身，不画泥巴色方块底壳）。
pub const FOLDER_COLORS: [u32; 8] = [
    0xF59E0B, // 暖琥珀（Dieter Rams 风格）
    0x3B82F6, // 天空蓝
    0x8B5CF6, // 紫罗兰
    0x10B981, // 翡翠绿
    0xF43F5E, // 玫瑰红
    0x06B6D4, // 青蓝
    0xEA580C, // 橘橙
    0x64748B, // 石板灰
];

fn c(v: u32) -> Hsla {
    rgb(v).into()
}

pub fn with_alpha(v: u32, alpha: f32) -> Hsla {
    let mut h: Hsla = rgb(v).into();
    h.a = alpha;
    h
}

pub fn transparent() -> Hsla {
    hsla(0., 0., 0., 0.)
}

/// 将任意颜色的透明度按因子缩放（用于悬停从 0 透明平滑过渡到 hover 底色，杜绝色块补丁）。
pub fn alpha_mul(mut color: Hsla, factor: f32) -> Hsla {
    color.a *= factor.clamp(0.0, 1.0);
    color
}

// ---------- 液态玻璃叠加层（在现有 token 之上叠加，不改 token 值） ----------

/// 窗口底色层：铺在系统模糊（Acrylic / macOS vibrancy）之上。
pub fn glass_window(p: &Palette) -> Hsla {
    if p.is_dark {
        with_alpha(0x161615, 0.55)
    } else {
        with_alpha(0xF8F8F6, 0.55)
    }
}

/// 面板玻璃层：左右两块面板的半透明磨砂填充。
pub fn glass_panel(p: &Palette) -> Hsla {
    if p.is_dark {
        with_alpha(0x282826, 0.42)
    } else {
        with_alpha(0xFFFFFF, 0.42)
    }
}

/// 玻璃内侧高光：面板顶部 1px 亮边。
pub fn glass_highlight(p: &Palette) -> Hsla {
    if p.is_dark {
        with_alpha(0xFFFFFF, 0.12)
    } else {
        with_alpha(0xFFFFFF, 0.55)
    }
}

impl Palette {
    pub fn light() -> Self {
        let sidebar = if cfg!(target_os = "macos") {
            with_alpha(0xF6F6F7, 0.84)
        } else {
            c(0xF6F6F7)
        };
        Self {
            canvas: c(0xFFFFFF),
            sidebar,
            raised: c(0xFFFFFF),
            subtle: with_alpha(0x000000, 0.038),
            hover: with_alpha(0x000000, 0.052),
            active: with_alpha(0x000000, 0.078),
            text: c(0x1D1D1F),
            text_secondary: c(0x5A5A60),
            text_tertiary: c(0x8E8E93),
            accent: c(0x2F7CF6),
            accent_soft: with_alpha(0x2F7CF6, 0.12),
            danger: c(0xE5484D),
            divider: with_alpha(0x000000, 0.068),
            border: with_alpha(0x000000, 0.085),
            card_border: with_alpha(0x000000, 0.055),
            badge: hsla(0., 0., 0.06, 0.64),
            is_dark: false,
        }
    }

    pub fn dark() -> Self {
        let sidebar = if cfg!(target_os = "macos") {
            with_alpha(0x1C1C1E, 0.86)
        } else {
            c(0x1C1C1E)
        };
        Self {
            canvas: c(0x141416),
            sidebar,
            raised: c(0x252528),
            subtle: with_alpha(0xFFFFFF, 0.055),
            hover: with_alpha(0xFFFFFF, 0.08),
            active: with_alpha(0xFFFFFF, 0.125),
            text: c(0xF5F5F7),
            text_secondary: c(0xA1A1A6),
            text_tertiary: c(0x6E6E73),
            accent: c(0x409CFF),
            accent_soft: with_alpha(0x409CFF, 0.18),
            danger: c(0xFF5A5F),
            divider: with_alpha(0xFFFFFF, 0.08),
            border: with_alpha(0xFFFFFF, 0.12),
            card_border: with_alpha(0xFFFFFF, 0.075),
            badge: hsla(0., 0., 0.05, 0.72),
            is_dark: true,
        }
    }
}

/// 线性混合两个颜色。
pub fn mix(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let t = t.clamp(0., 1.);
    hsla(
        a.h + (b.h - a.h) * t,
        a.s + (b.s - a.s) * t,
        a.l + (b.l - a.l) * t,
        a.a + (b.a - a.a) * t,
    )
}

/// "#RRGGBB" -> Hsla；解析失败返回中性灰。
pub fn hex_to_hsla(hex: &str) -> Hsla {
    let h = hex.trim_start_matches('#');
    if h.len() != 6 {
        return c(0x808080);
    }
    match u32::from_str_radix(h, 16) {
        Ok(v) => c(v),
        Err(_) => c(0x808080),
    }
}

/// 文件夹图标颜色：按 id 哈希取明快 8 色盘。
pub fn folder_color(id: &str) -> Hsla {
    let mut h: u32 = 0;
    for b in id.bytes() {
        h = h.wrapping_mul(131).wrapping_add(b as u32);
    }
    c(FOLDER_COLORS[(h as usize) % FOLDER_COLORS.len()])
}
