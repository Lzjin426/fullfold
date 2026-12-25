//! Resurf 气质视觉色彩系统（全出血纯白画廊 + 轻雾面侧栏/检查器 + 苹果系统蓝）。
//!
//! 核心原则：
//! 1. 所有未选中、未悬停的交互行背景一律透明，彻底避免半透明叠加产生的“方块补丁”。
//! 2. 中间内容画布保持高通透纯白（浅色）/ 深炭黑（深色），最大化衬托摄影与设计素材本身。
//! 3. 侧栏在 macOS 与 Windows 11 22H2+ 上叠加原生毛玻璃（WindowBackgroundAppearance::Blurred），
//!    旧版 Windows / Linux 回退干净纯净的微灰实色，保证跨平台视觉与可读性。

use gpui_kit::{Hsla, hsla, rgb};
#[cfg(target_os = "windows")]
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

/// 用户在「外观与通用」里的「透明玻璃效果」开关（`settings.translucent_glass`）。
///
/// 默认开启以保留 macOS 原生液态玻璃 / Windows 11 22H2+ Acrylic；关闭后 UI 所有玻璃渲染
/// 入口统一退回纯净实色，不再暴露桌面背景。旧版 Windows 与 Linux 上 `glass_enabled()` 恒为 false。
static TRANSLUCENT_GLASS: AtomicBool = AtomicBool::new(true);

/// 写入用户开关（启动时与设置页切换时调用）。
pub fn set_translucent_glass(on: bool) {
    TRANSLUCENT_GLASS.store(on, Ordering::Relaxed);
}

/// 读取用户开关，供设置页展示。
pub fn translucent_glass() -> bool {
    TRANSLUCENT_GLASS.load(Ordering::Relaxed)
}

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
    /// 成功 / 更新就绪柔和绿（亮暗主题自适应）
    pub success: Hsla,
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

/// 未自定义颜色时的文件夹默认色：石板灰（即色盘最后一项）。
///
/// 所有没有自定义颜色的文件夹（含历史库中已有的）统一显示为灰，
/// 不再按 id 哈希从色盘随机取色；槽位与色盘最后一项保持一致。
pub const DEFAULT_FOLDER_COLOR: u32 = 0x64748B;

/// 干净明快的文件夹图标色盘（直接上色到文件夹图标本身，不画泥巴色方块底壳）。
pub const FOLDER_COLORS: [u32; 8] = [
    0xF59E0B,             // 暖琥珀（Dieter Rams 风格）
    0x3B82F6,             // 天空蓝
    0x8B5CF6,             // 紫罗兰
    0x10B981,             // 翡翠绿
    0xF43F5E,             // 玫瑰红
    0x06B6D4,             // 青蓝
    0xEA580C,             // 橘橙
    DEFAULT_FOLDER_COLOR, // 石板灰（默认）
];

// ---------- 递进式同心圆角（004） ----------
//
// 所有嵌套容器按 `内圆角 = max(最小圆角, 外圆角 − 内边距)` 递进（最小 4px）：
// 弹窗 20 + pad 8 → 内卡 12 + pad 4 → 控件 8；侧栏凹槽 10 + pad 2 → 滑块 8。
// 胶囊与圆形使用 999；胶囊内紧贴边缘的子按钮保持与容器等高、全圆角与等距 padding。

/// 大弹窗 / 设置窗外壳。
pub const RADIUS_DIALOG: f32 = 20.0;
/// 卡片、通知卡内层。
pub const RADIUS_CARD: f32 = 12.0;
/// 按钮、输入框、分段滑块等交互控件。
pub const RADIUS_CONTROL: f32 = 8.0;
pub const RADIUS_BUTTON: f32 = 9.0;
/// 小组件、标签、色块。
pub const RADIUS_CHIP: f32 = 6.0;
/// 侧栏空间切换凹槽（与 8px 滑块同心：10 − 2）。
pub const RADIUS_TROUGH: f32 = 10.0;
/// 顶部 Toast。
pub const RADIUS_TOAST: f32 = 14.0;
/// 轻浮层 / 排版弹层外壳。
pub const RADIUS_POPOVER: f32 = 14.0;
/// 右上角持久通知卡。
pub const RADIUS_NOTIFICATION: f32 = 16.0;
/// 胶囊 / 圆形（渲染层按全圆角处理）。
pub const RADIUS_PILL: f32 = 999.0;

/// 计算与外层同心的内层圆角：`r = max(最小圆角 4px, 外圆角 - 内边距)`。
///
/// 全圆角胶囊保持全圆角；内层不会大于外层，外层小于 4px 时仍取 4px 下限。
pub const fn concentric_radius(outer: f32, pad: f32) -> f32 {
    if outer >= RADIUS_PILL {
        return RADIUS_PILL;
    }
    let raw = outer - pad;
    let floor = if raw < 4.0 { 4.0 } else { raw };
    let cap = if outer > 4.0 { outer } else { 4.0 };
    if floor > cap { cap } else { floor }
}

/// 紧贴 1px 边框的子层内圆角：`outer - border`，不做 4px 网格取整。
///
/// `overflow_hidden()` 只做矩形裁剪，不会替子层裁圆角。贴边的底色块、图片和
/// 输入壳必须用这个值，否则四角会露出直角/抗锯齿渗边；`concentric_radius()`
/// 是给带内边距的卡片用的，两者不要混用。
pub const fn inner_border_radius(outer: f32, border: f32) -> f32 {
    (outer - border).max(0.0)
}

fn c(v: u32) -> Hsla { rgb(v).into() }

/// 阅读器视频的恒定暗色舞台，静息封面和原生播放器下方共用。
pub fn inline_video_stage() -> Hsla { c(0x14161b) }

mod migration;
pub(crate) use migration::*;

pub fn with_alpha(v: u32, alpha: f32) -> Hsla {
    let mut h: Hsla = rgb(v).into();
    h.a = alpha;
    h
}

pub fn transparent() -> Hsla { hsla(0., 0., 0., 0.) }

/// 透明图预览棋盘格单格逻辑边长（px）。
pub const CHECKERBOARD_CELL_PX: f32 = 12.0;

/// 方案 A 锁定棋盘格配色：浅色 #FFFFFF/#ECEEF1 + rgba(24,24,28,0.08)；
/// 深色 #1E1F22/#292B30 + rgba(255,255,255,0.08)。浅底托黑线稿、深底托白线稿。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CheckerboardScheme { pub base: Hsla, pub alt: Hsla, pub border: Hsla }

pub fn checkerboard_scheme(is_dark: bool) -> CheckerboardScheme {
    if is_dark {
        CheckerboardScheme { base: c(0x1E1F22), alt: c(0x292B30), border: with_alpha(0xFFFFFF, 0.08) }
    } else {
        CheckerboardScheme { base: c(0xFFFFFF), alt: c(0xECEEF1), border: with_alpha(0x18181C, 0.08) }
    }
}
/// 网格 / Quiet 外部图库透明图卡片锁定底色：浅 #F4F5F7、深 #232428。
pub fn thumb_grid_surface(is_dark: bool) -> Hsla { if is_dark { c(0x232428) } else { c(0xF4F5F7) } } pub fn chat_ask_bg(is_dark: bool) -> Hsla { if is_dark { c(0x222327) } else { c(0xF5F5F7) } }
/// 透明图网格卡片 1px 极淡边框：浅 rgba(24,24,28,0.06)、深 rgba(255,255,255,0.06)。
pub fn thumb_grid_border(is_dark: bool) -> Hsla {
    if is_dark { with_alpha(0xFFFFFF, 0.06) } else { with_alpha(0x18181C, 0.06) }
}
/// 「切反色底」小图标外环：深底亮环、浅底深环。
pub fn checkerboard_toggle_ring(on_dark_surface: bool) -> Hsla {
    if on_dark_surface { with_alpha(0xFFFFFF, 0.72) } else { with_alpha(0x18181C, 0.72) }
}

/// 独立对照窗：右上角磨砂微胶囊底色（浅：白 86%，暗：#1C1E24 84%）。
pub fn compare_capsule_bg(is_dark: bool) -> Hsla {
    if is_dark {
        with_alpha(0x1C1E24, 0.84)
    } else {
        with_alpha(0xFFFFFF, 0.86)
    }
}

/// 独立对照窗：磨砂微胶囊 1px 描边（浅：深墨 8%，暗：白 12%）。
pub fn compare_capsule_border(is_dark: bool) -> Hsla {
    if is_dark {
        with_alpha(0xFFFFFF, 0.12)
    } else {
        with_alpha(0x0F172A, 0.08)
    }
}

/// 独立对照窗：胶囊内 1px 竖分隔线。
pub fn compare_capsule_separator(is_dark: bool) -> Hsla {
    if is_dark {
        with_alpha(0xFFFFFF, 0.14)
    } else {
        with_alpha(0x0F172A, 0.10)
    }
}

/// 独立对照窗：左下角缩放百分比角标底色。
pub fn compare_zoom_chip_bg(is_dark: bool) -> Hsla {
    if is_dark {
        with_alpha(0x181A20, 0.72)
    } else {
        with_alpha(0xFFFFFF, 0.74)
    }
}

/// 独立对照窗：左下角缩放百分比角标 1px 描边。
pub fn compare_zoom_chip_border(is_dark: bool) -> Hsla {
    if is_dark {
        with_alpha(0xFFFFFF, 0.10)
    } else {
        with_alpha(0x0F172A, 0.07)
    }
}

/// 将任意颜色的透明度按因子缩放（用于悬停从 0 透明平滑过渡到 hover 底色，杜绝色块补丁）。
pub fn alpha_mul(mut color: Hsla, factor: f32) -> Hsla {
    color.a *= factor.clamp(0.0, 1.0);
    color
}
// 告警提示条色（浅深琥珀 / 深亮琥珀）：前景、链接、柔底、图标悬停底。
pub fn warning_fg(is_dark: bool) -> Hsla { if is_dark { c(0xFBBF24) } else { c(0xB45309) } }
pub fn warning_link(is_dark: bool) -> Hsla { if is_dark { c(0xFCD34D) } else { c(0x92400E) } }
pub fn warning_soft(is_dark: bool) -> Hsla { alpha_mul(c(0xF59E0B), if is_dark { 0.16 } else { 0.12 }) }
pub fn warning_hover(is_dark: bool) -> Hsla { alpha_mul(c(0xB45309), if is_dark { 0.24 } else { 0.14 }) }
// 云同步冲突卡/撤销条/历史弹窗令牌：提示卡底、实底、signal 柔底与词级差异高亮（底, 字）。
pub fn cloud_notice_bg(is_dark: bool) -> Hsla { if is_dark { c(0x202023) } else { c(0xF8F8F9) } } pub fn cloud_card_bg(is_dark: bool) -> Hsla { if is_dark { c(0x29292C) } else { c(0xFFFFFF) } } pub fn cloud_signal_bg(is_dark: bool) -> Hsla { alpha_mul(c(0xF59E0B), if is_dark { 0.16 } else { 0.11 }) }
pub fn cloud_mark_ours(is_dark: bool) -> (Hsla, Hsla) { if is_dark { (with_alpha(0x22C55E, 0.165), c(0x9BE9B7)) } else { (with_alpha(0x16A34A, 0.11), c(0x16643B)) } } pub fn cloud_mark_theirs(is_dark: bool) -> (Hsla, Hsla) { if is_dark { (with_alpha(0xFF5A5F, 0.157), c(0xFFB8BA)) } else { (with_alpha(0xE5484D, 0.094), c(0xA2353E)) } }
// ---------- 液态玻璃（Liquid Glass）视觉系统（对齐 Quiet.md 下沉式透明侧栏） ----------

/// Windows 11 22H2（build 22621）起才启用原生 Acrylic 玻璃；
/// 旧版 Win10 / Win11 21H2 回退实色，避开亚克力拖窗卡顿。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn build_supports_glass(build: u32) -> bool {
    build >= 22621
}

/// 当前平台是否支持原生系统毛玻璃。
///
/// - macOS：支持（原生液态玻璃 / Blurred）；
/// - Windows：仅 Windows 11 22H2+（build >= 22621），用 `RtlGetVersion` 真实内核版本判断；
/// - 其他平台：不支持，保持纯净实色。
pub fn platform_glass_supported() -> bool {
    #[cfg(target_os = "macos")]
    {
        true
    }
    #[cfg(target_os = "windows")]
    {
        static SUPPORTED: OnceLock<bool> = OnceLock::new();
        *SUPPORTED.get_or_init(|| build_supports_glass(crate::platform::caps::windows_build_number()))
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        false
    }
}

/// 当前是否启用原生系统毛玻璃：平台支持且用户开关打开。
pub fn glass_enabled() -> bool {
    platform_glass_supported() && translucent_glass()
}

/// 窗口根层背景：macOS / Windows 11 22H2+ 非全屏时完全透明，直接暴露系统
/// `WindowBackgroundAppearance::Blurred`；全屏或非玻璃平台回退纯净实色，避免全屏无壁纸时发黑发脏。
pub fn glass_window(p: &Palette, fullscreen: bool) -> Hsla {
    if glass_enabled() && !fullscreen {
        transparent()
    } else if p.is_dark {
        c(0x161618)
    } else {
        c(0xF3F3F5)
    }
}

/// 原生玻璃与实体画布在同一逻辑坐标交接，分隔线由侧栏独占。
pub fn glass_base_left(sidebar_w: f32) -> f32 {
    sidebar_w.max(0.0)
}

/// 网页演示版侧栏的真半透明玻璃雾面色：浅色通透瓷白、深色深炭雾。
/// 画布本身透明（见 patches/gpui-pre-web），这里的 alpha 直接决定
/// 宿主页毛玻璃背板透出的比例；取值对齐 Mac 真机 `NSGlassEffectView`。
#[cfg(target_family = "wasm")]
pub fn web_glass_panel(p: &Palette) -> Hsla {
    if p.is_dark {
        with_alpha(0x1C1C1E, 0.76)
    } else {
        with_alpha(0xF7F7F8, 0.68)
    }
}

/// 网页演示版侧栏右缘的玻璃内高光：贴着分割线的一线亮边。
#[cfg(target_family = "wasm")]
pub fn web_glass_rim(p: &Palette) -> gpui_kit::Background {
    if p.is_dark {
        gpui_kit::linear_gradient(
            180.0,
            gpui_kit::linear_color_stop(with_alpha(0xFFFFFF, 0.14), 0.0),
            gpui_kit::linear_color_stop(with_alpha(0xFFFFFF, 0.0), 1.0),
        )
    } else {
        gpui_kit::linear_gradient(
            180.0,
            gpui_kit::linear_color_stop(with_alpha(0xFFFFFF, 0.55), 0.0),
            gpui_kit::linear_color_stop(with_alpha(0xFFFFFF, 0.0), 1.0),
        )
    }
}

/// 网页演示版侧栏顶部的玻璃高光（自上而下淡出），模拟弯折面的反光。
/// 保持克制：只留一层很薄的柔光，避免把玻璃糊成白雾。
#[cfg(target_family = "wasm")]
pub fn web_glass_sheen(p: &Palette) -> gpui_kit::Background {
    if p.is_dark {
        gpui_kit::linear_gradient(
            180.0,
            gpui_kit::linear_color_stop(with_alpha(0xFFFFFF, 0.06), 0.0),
            gpui_kit::linear_color_stop(with_alpha(0xFFFFFF, 0.0), 1.0),
        )
    } else {
        gpui_kit::linear_gradient(
            180.0,
            gpui_kit::linear_color_stop(with_alpha(0xFFFFFF, 0.16), 0.0),
            gpui_kit::linear_color_stop(with_alpha(0xFFFFFF, 0.0), 1.0),
        )
    }
}

/// Windows 11 22H2+ Acrylic 侧栏薄雾色。
///
/// 纯函数、不依赖平台与全局开关，便于在任意 CI 平台锁定 Quiet.md 的取值：
/// 浅色 `0xF3F3F5 @ 0.80`、深色 `0x161618 @ 0.82`。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn windows_glass_panel_tint(is_dark: bool) -> Hsla {
    if is_dark {
        with_alpha(0x161618, 0.82)
    } else {
        with_alpha(0xF3F3F5, 0.80)
    }
}

/// 侧栏的液态玻璃着色层：
/// - macOS 原生 `NSGlassEffectView` 就绪时，浅色模式完全透明（0 遮挡，真实液态玻璃折射直接透出），
///   深色模式铺克制深色压底保证白字在亮壁纸上清晰可读（与 Quiet.md 相同策略）；
/// - 旧版 macOS `Blurred` 铺极轻着色；
/// - Windows 11 22H2+ 的 Acrylic：铺一层克制的薄雾底色，让系统模糊柔和透出且不伤文字可读性；
/// - 全屏、关闭开关或平台不支持时自动切为纯净实色。
pub fn glass_panel(p: &Palette, fullscreen: bool) -> Hsla {
    if !glass_enabled() || fullscreen {
        return p.sidebar;
    }
    #[cfg(target_os = "macos")]
    {
        if crate::native_glass::supported() {
            // 中性雾面：浅色近白提亮压平壁纸、深色中性炭灰，去色柔化背景；
            // 主页、设置与外部图库三处侧栏都经这里取同一份玻璃底色。
            if p.is_dark {
                with_alpha(0x1C1C1E, 0.52)
            } else {
                with_alpha(0xF7F7F8, 0.24)
            }
        } else if p.is_dark {
            with_alpha(0x1C1C1E, 0.32)
        } else {
            with_alpha(0xF7F7F8, 0.22)
        }
    }
    #[cfg(target_os = "windows")]
    {
        windows_glass_panel_tint(p.is_dark)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        p.sidebar
    }
}

/// 侧栏选中项药丸底：浅色液态玻璃态采用微暗中性透明叠层（对齐 Quiet / macOS 原生侧栏，避免发白糊掉玻璃层次），
/// 深色玻璃态采用轻柔亮透叠层。网页演示版没有原生玻璃开关，直接走同一组玻璃取值，
/// 彻底告别实心灰块选中条。
pub fn sidebar_active(p: &Palette, fullscreen: bool) -> Hsla {
    #[cfg(target_family = "wasm")]
    {
        let _ = fullscreen;
        if p.is_dark {
            with_alpha(0xFFFFFF, 0.14)
        } else {
            with_alpha(0x000000, 0.085)
        }
    }
    #[cfg(not(target_family = "wasm"))]
    if glass_enabled() && !fullscreen {
        if p.is_dark {
            with_alpha(0xFFFFFF, 0.14)
        } else {
            with_alpha(0x000000, 0.085)
        }
    } else {
        p.active
    }
}

/// 侧栏内轻质胶囊（顶部 +/- 按钮与空间切换滑块）：
/// 在液态玻璃侧栏上降低白色不透明度，避免出现刺眼的纯白补丁。
pub fn sidebar_pill(p: &Palette, fullscreen: bool) -> Hsla {
    #[cfg(target_family = "wasm")]
    {
        let _ = fullscreen;
        if p.is_dark {
            with_alpha(0xFFFFFF, 0.12)
        } else {
            with_alpha(0xFFFFFF, 0.62)
        }
    }
    #[cfg(not(target_family = "wasm"))]
    if glass_enabled() && !fullscreen {
        if p.is_dark {
            with_alpha(0xFFFFFF, 0.14)
        } else {
            with_alpha(0xFFFFFF, 0.62)
        }
    } else {
        glass_pill(p)
    }
}

/// 侧栏分组标题与弱说明文字：浅色模式比全局 `text_tertiary` 更深一档，
/// 保证在提亮后的玻璃底上不发灰；深色模式保持原样。
pub fn sidebar_section_text(p: &Palette) -> Hsla {
    if p.is_dark {
        p.text_tertiary
    } else {
        c(0x66666E)
    }
}

/// 侧栏未选中标签 / 图标 / 计数：浅色模式加深，深色模式保持原样。
pub fn sidebar_muted_text(p: &Palette) -> Hsla {
    if p.is_dark {
        p.text_secondary
    } else {
        c(0x52525A)
    }
}

/// 侧栏导航 / 文件夹 / 标签行的默认文字：浅色模式更接近主文字，
/// 在提亮后的玻璃底上不发灰；深色模式保持原有层次。
pub fn sidebar_row_text(p: &Palette) -> Hsla {
    if p.is_dark {
        mix(p.text, p.text_secondary, 0.22)
    } else {
        mix(p.text, p.text_secondary, 0.10)
    }
}

/// 通用分段槽与滑块的底色。
pub fn seg_trough(p: &Palette) -> Hsla {
    with_alpha(0x000000, if p.is_dark { 0.34 } else { 0.095 })
}

pub fn seg_thumb(p: &Palette) -> Hsla {
    with_alpha(0xFFFFFF, if p.is_dark { 0.22 } else { 0.92 })
}

/// 侧栏和阅读器共用的底槽、滑块与单层投影。
pub(crate) fn space_switch_surfaces(p: &Palette, press: f32) -> (Hsla, Hsla, Hsla) {
    if p.is_dark {
        (
            with_alpha(0, 0.2),
            c(0x494A51),
            with_alpha(0, 0.2 - 0.09 * press),
        )
    } else {
        (
            with_alpha(0x181925, 10. / 255.),
            with_alpha(0xFFFFFF, 0.78),
            with_alpha(0x141727, (18. - 8. * press) / 255.),
        )
    }
}

/// 空间切换槽选中滑块描边。
pub fn seg_thumb_border(p: &Palette) -> Hsla {
    if p.is_dark {
        with_alpha(0xFFFFFF, 0.18)
    } else {
        with_alpha(0x000000, 0.08)
    }
}

/// 空间切换槽凹槽描边。
pub fn seg_trough_border(p: &Palette) -> Hsla {
    if p.is_dark {
        with_alpha(0xFFFFFF, 0.09)
    } else {
        with_alpha(0x000000, 0.08)
    }
}

/// 悬浮胶囊 / 工具栏的微透瓷感玻璃底。
pub fn glass_pill(p: &Palette) -> Hsla {
    if p.is_dark {
        with_alpha(0x28282C, 0.78)
    } else {
        with_alpha(0xFFFFFF, 0.80)
    }
}

/// 玻璃内侧高光：面板顶部 1px 亮边。
pub fn glass_highlight(p: &Palette) -> Hsla {
    if p.is_dark {
        with_alpha(0xFFFFFF, 0.12)
    } else {
        with_alpha(0xFFFFFF, 0.58)
    }
}

impl Palette {
    pub fn light() -> Self {
        Self {
            canvas: c(0xFFFFFF),
            sidebar: c(0xF4F4F6),
            raised: c(0xFFFFFF),
            subtle: with_alpha(0x000000, 0.042),
            hover: with_alpha(0x000000, 0.056),
            active: with_alpha(0x000000, 0.082),
            text: c(0x1D1D1F),
            text_secondary: c(0x4E4E55),
            text_tertiary: c(0x707078),
            accent: c(0x2F7CF6),
            accent_soft: with_alpha(0x2F7CF6, 0.13),
            danger: c(0xE5484D),
            success: c(0x16A34A),
            divider: with_alpha(0x000000, 0.075),
            border: with_alpha(0x000000, 0.095),
            card_border: with_alpha(0x000000, 0.055),
            badge: hsla(0., 0., 0.06, 0.64),
            is_dark: false,
        }
    }

    pub fn dark() -> Self {
        Self {
            canvas: c(0x141416),
            sidebar: c(0x1C1C1E),
            raised: c(0x252528),
            subtle: with_alpha(0xFFFFFF, 0.06),
            hover: with_alpha(0xFFFFFF, 0.085),
            active: with_alpha(0xFFFFFF, 0.13),
            text: c(0xF5F5F7),
            text_secondary: c(0xA6A6AD),
            text_tertiary: c(0x8A8A92),
            accent: c(0x409CFF),
            accent_soft: with_alpha(0x409CFF, 0.18),
            danger: c(0xFF5A5F),
            success: c(0x22C55E),
            divider: with_alpha(0xFFFFFF, 0.085),
            border: with_alpha(0xFFFFFF, 0.13),
            card_border: with_alpha(0xFFFFFF, 0.075),
            badge: hsla(0., 0., 0.05, 0.72),
            is_dark: true,
        }
    }
}

/// 弹出菜单统一底色（V9 主稿 `--glass`：浅色近白、深色中性炭灰，略带通透）。
///
/// 菜单本身沿用 GPUI 实层渲染，不依赖原生窗口毛玻璃；浅/深都取同一份半透明白/炭灰，
/// 与 `popup_shadow`、1px 边框一起还原主稿的浮层层次。
pub fn menu_surface(p: &Palette) -> Hsla {
    if p.is_dark {
        with_alpha(0x2A2B2D, 0.96)
    } else {
        with_alpha(0xFFFFFF, 0.96)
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
    parse_hex_rgb(hex).unwrap_or_else(|| c(0x808080))
}

fn parse_hex_rgb(hex: &str) -> Option<Hsla> {
    crate::color_space::parse_hex(hex)
        .map(|[r, g, b]| c(((r as u32) << 16) | ((g as u32) << 8) | b as u32))
}

/// 文件夹图标颜色：统一默认石板灰。
///
/// 历史实现按 id 哈希从 8 色盘取色，会让未自定义颜色的文件夹五颜六色；
/// 现统一为 `DEFAULT_FOLDER_COLOR`。`id` 参数保留（阅读区等调用点沿用旧签名）。
pub fn folder_color(_id: &str) -> Hsla {
    c(DEFAULT_FOLDER_COLOR)
}

/// 文件夹图标颜色：自定义合法 `#RRGGBB` 优先，否则回退默认石板灰。
pub fn folder_tint(custom: Option<&str>, id: &str) -> Hsla {
    custom
        .and_then(parse_hex_rgb)
        .unwrap_or_else(|| folder_color(id))
}

#[cfg(test)]
mod tests {
    use super::{build_supports_glass, concentric_radius, inner_border_radius};

    #[test]
    fn windows_build_gate_matches_win11_22h2() {
        assert!(!build_supports_glass(22000)); // Windows 11 21H2
        assert!(!build_supports_glass(22620)); // 22H2 前一个 build
        assert!(build_supports_glass(22621)); // Windows 11 22H2 起
        assert!(build_supports_glass(26100)); // Windows 11 24H2
    }

    mod folder_colors {
        use super::super::{
            DEFAULT_FOLDER_COLOR, FOLDER_COLORS, Hsla, c, folder_color, folder_tint, hex_to_hsla,
        };

        fn assert_same(actual: Hsla, expected: Hsla) {
            assert_eq!(
                (actual.h, actual.s, actual.l, actual.a),
                (expected.h, expected.s, expected.l, expected.a)
            );
        }

        #[test]
        fn default_folder_color_is_slate_gray() {
            // 默认灰 = 石板灰 #64748B，且就是色盘最后一项；不同 id 不再哈希取色。
            assert_eq!(DEFAULT_FOLDER_COLOR, 0x64748B);
            assert_eq!(FOLDER_COLORS[FOLDER_COLORS.len() - 1], DEFAULT_FOLDER_COLOR);
            let gray = hex_to_hsla("#64748B");
            assert_same(folder_color("fld_01"), gray);
            assert_same(folder_color("fld_02"), gray);
            assert_same(folder_tint(None, "fld_01"), gray);
            assert_same(folder_tint(None, "fld_zz"), gray);
        }

        #[test]
        fn custom_color_wins_and_invalid_falls_back_to_default_gray() {
            assert_same(
                folder_tint(Some("#3B82F6"), "fld_01"),
                hex_to_hsla("#3B82F6"),
            );
            assert_same(
                folder_tint(Some("not-a-color"), "fld_01"),
                hex_to_hsla("#64748B"),
            );
            assert_same(folder_tint(None, "fld_01"), c(DEFAULT_FOLDER_COLOR));
        }

        #[test]
        fn hex_parser_rejects_non_hex_digits() {
            assert_same(hex_to_hsla("+FFFFF"), c(0x808080));
            assert_same(hex_to_hsla("#GGGGGG"), c(0x808080));
            assert_same(hex_to_hsla(" #ff8800 "), hex_to_hsla("#FF8800"));
        }
    }

    mod glass {
        use super::super::{
            Palette, glass_base_left, glass_enabled, glass_panel, platform_glass_supported,
            set_translucent_glass, translucent_glass, windows_glass_panel_tint, with_alpha,
        };
        use std::sync::{Mutex, MutexGuard};

        // 玻璃开关是进程级 AtomicBool，测试必须串行切换并恢复现场。
        static LOCK: Mutex<()> = Mutex::new(());

        fn lock() -> MutexGuard<'static, ()> {
            LOCK.lock().unwrap_or_else(|e| e.into_inner())
        }

        #[test]
        fn glass_base_left_matches_sidebar_and_never_goes_negative() {
            assert_eq!(glass_base_left(0.0), 0.0);
            assert_eq!(glass_base_left(0.5), 0.5);
            assert_eq!(glass_base_left(1.0), 1.0);
            assert_eq!(glass_base_left(224.0), 224.0);
        }

        #[test]
        fn glass_enabled_tracks_platform_and_switch() {
            let _guard = lock();
            let previous = translucent_glass();
            set_translucent_glass(true);
            assert_eq!(glass_enabled(), platform_glass_supported());
            set_translucent_glass(false);
            assert!(!glass_enabled());
            set_translucent_glass(previous);
        }

        #[test]
        fn panel_falls_back_to_solid_when_off_or_fullscreen() {
            let _guard = lock();
            let previous = translucent_glass();
            let light = Palette::light();
            let dark = Palette::dark();
            set_translucent_glass(true);
            assert_eq!(glass_panel(&light, true), light.sidebar);
            assert_eq!(glass_panel(&dark, true), dark.sidebar);
            set_translucent_glass(false);
            assert_eq!(glass_panel(&light, false), light.sidebar);
            assert_eq!(glass_panel(&dark, false), dark.sidebar);
            set_translucent_glass(previous);
        }

        #[test]
        fn panel_falls_back_on_unsupported_platform() {
            let _guard = lock();
            if platform_glass_supported() {
                return;
            }
            let previous = translucent_glass();
            let light = Palette::light();
            set_translucent_glass(true);
            assert_eq!(glass_panel(&light, false), light.sidebar);
            set_translucent_glass(previous);
        }

        #[test]
        fn windows_tint_values_are_stable() {
            // 纯函数在任意平台都能锁定 Quiet.md 取值，不依赖 build 与全局开关。
            assert_eq!(windows_glass_panel_tint(false), with_alpha(0xF3F3F5, 0.80));
            assert_eq!(windows_glass_panel_tint(true), with_alpha(0x161618, 0.82));
            assert!((windows_glass_panel_tint(false).a - 0.80).abs() < 1e-3);
            assert!((windows_glass_panel_tint(true).a - 0.82).abs() < 1e-3);
        }

        #[cfg(target_os = "windows")]
        #[test]
        fn windows_panel_uses_quiet_mist_tint() {
            let _guard = lock();
            let previous = translucent_glass();
            set_translucent_glass(true);
            let light = Palette::light();
            let dark = Palette::dark();
            if platform_glass_supported() {
                assert_eq!(glass_panel(&light, false), windows_glass_panel_tint(false));
                assert_eq!(glass_panel(&dark, false), windows_glass_panel_tint(true));
            } else {
                // Win10 / Win11 21H2 / CI windows-2022：必须回退纯实色。
                assert_eq!(glass_panel(&light, false), light.sidebar);
                assert_eq!(glass_panel(&dark, false), dark.sidebar);
            }
            set_translucent_glass(previous);
        }
    }

    #[test]
    fn concentric_radius_follows_outer_minus_padding() {
        // 弹窗 20 + pad 8 → 内卡 12；内卡 12 + pad 4 → 控件 8。
        assert_eq!(concentric_radius(20.0, 8.0), 12.0);
        assert_eq!(concentric_radius(12.0, 4.0), 8.0);
        // 侧栏凹槽 10 + pad 2 → 滑块 8。
        assert_eq!(concentric_radius(10.0, 2.0), 8.0);
        // 下限 4：内层不出现 0/负圆角；胶囊保持全圆角。
        assert_eq!(concentric_radius(16.0, 16.0), 4.0);
        assert_eq!(concentric_radius(8.0, 20.0), 4.0);
        assert_eq!(concentric_radius(crate::palette::RADIUS_PILL, 2.0), crate::palette::RADIUS_PILL);
    }

    #[test]
    fn inner_border_radius_is_exact_and_never_negative() {
        assert_eq!(inner_border_radius(16.0, 1.0), 15.0);
        assert_eq!(inner_border_radius(10.0, 1.0), 9.0);
        assert_eq!(inner_border_radius(7.0, 2.0), 5.0);
        // 边框比外圆角还厚时不能出现负圆角。
        assert_eq!(inner_border_radius(0.5, 1.0), 0.0);
    }

    #[test]
    fn concentric_radius_is_exact_and_never_exceeds_outer() {
        for outer in [9.0f32, 12.0, 14.0, 16.0, 20.0] {
            for pad in [0.0f32, 2.0, 3.0, 4.0, 6.0, 8.0] {
                let r = concentric_radius(outer, pad);
                assert!((r - (outer - pad).max(4.0)).abs() < 0.01);
                assert!(r <= outer.max(4.0));
            }
        }
    }
}
