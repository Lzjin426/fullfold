//! 界面布局宽度、图库密度与纯净阅读排版边界/预设常量（全仓唯一真相源）。

/// 图库缩略图密度下限（逻辑 px）。
pub const TILE_SCALE_MIN: u32 = 140;
/// 图库缩略图密度上限（逻辑 px）。
pub const TILE_SCALE_MAX: u32 = 360;
/// 图库缩略图密度默认值（逻辑 px）。
pub const TILE_SCALE_DEFAULT: u32 = 215;

/// 左侧栏宽度下限（逻辑 px）。
pub const SIDEBAR_WIDTH_MIN: u32 = 180;
/// 左侧栏宽度上限（逻辑 px）。
pub const SIDEBAR_WIDTH_MAX: u32 = 360;
/// 左侧栏默认宽度（逻辑 px）。
pub const SIDEBAR_WIDTH_DEFAULT: u32 = 224;

/// 剪藏中栏宽度下限（逻辑 px）。
pub const CLIP_FEED_WIDTH_MIN: u32 = 240;
/// 剪藏中栏宽度上限（逻辑 px）。
pub const CLIP_FEED_WIDTH_MAX: u32 = 520;
/// 剪藏中栏默认宽度（逻辑 px）。
pub const CLIP_FEED_WIDTH_DEFAULT: u32 = 336;
/// 剪藏中栏左右内边距（逻辑 px）。
pub const CLIP_PAD_X: f32 = 12.0;
/// 剪藏卡片右侧抗锯齿余量（逻辑 px），避免选中态 1px 描边被滚动容器裁掉。
pub const CLIP_CARD_EDGE_GUTTER: f32 = 1.0;

/// 右侧信息栏宽度，图库与剪藏共用。
pub const INSPECTOR_WIDTH_DEFAULT: u32 = 308;
/// 信息栏的最小可用宽度。
pub const INSPECTOR_WIDTH_MIN: u32 = 260;
/// 信息栏的最大可调宽度。
pub const INSPECTOR_WIDTH_MAX: u32 = 400;

/// 阅读区正文字号下限（逻辑 px）。
pub const READER_FONT_SIZE_MIN: u32 = 13;
/// 阅读区正文字号上限（逻辑 px）。
pub const READER_FONT_SIZE_MAX: u32 = 22;
/// 阅读区默认正文字号（逻辑 px）。
pub const READER_FONT_SIZE_DEFAULT: u32 = 15;

/// 阅读区行距下限（百分比整数，145 = 1.45×）。
pub const READER_LINE_HEIGHT_MIN: u32 = 145;
/// 阅读区行距上限（百分比整数，215 = 2.15×）。
pub const READER_LINE_HEIGHT_MAX: u32 = 215;
/// 阅读区默认行距（百分比整数，175 = 1.75×）。
pub const READER_LINE_HEIGHT_DEFAULT: u32 = 175;
/// 设置页三档行距预设（紧凑 / 舒适 / 宽松）。
pub const SETTINGS_LINE_HEIGHT_PRESETS: [u32; 3] = [155, 175, 195];
/// 阅读器排版弹层三档行距预设。
pub const READER_LINE_HEIGHT_PRESETS: [(u32, &str); 3] =
    [(155, "紧凑"), (175, "舒适"), (195, "宽松")];

/// 正文图片宽度比例下限（%，相对 100% 适配宽度）。
pub const IMAGE_WIDTH_PCT_MIN: u8 = 25;
/// 正文图片宽度比例上限（%，即默认适配宽度）。
pub const IMAGE_WIDTH_PCT_MAX: u8 = 100;
/// 导出 Quiet 时换算图片缩放宽度所用的参考正文列宽（px）。
pub const QUIET_IMAGE_BASE_WIDTH: f32 = 740.0;

/// 钳制正文图片宽度比例（%）；非法值回落到默认 100。
pub const fn clamp_image_width_pct(value: i32) -> u8 {
    if value < IMAGE_WIDTH_PCT_MIN as i32 {
        IMAGE_WIDTH_PCT_MIN
    } else if value > IMAGE_WIDTH_PCT_MAX as i32 {
        IMAGE_WIDTH_PCT_MAX
    } else {
        value as u8
    }
}

/// 钳制 u8 宽度比例到合法区间。
pub const fn clamp_image_width_pct_u8(value: u8) -> u8 {
    if value < IMAGE_WIDTH_PCT_MIN {
        IMAGE_WIDTH_PCT_MIN
    } else if value > IMAGE_WIDTH_PCT_MAX {
        IMAGE_WIDTH_PCT_MAX
    } else {
        value
    }
}

/// 阅读区默认版宽档位。
pub const READER_WIDTH_DEFAULT: &str = "medium";
/// 阅读区合法版宽档位。
pub const READER_WIDTH_PRESETS: [&str; 3] = ["narrow", "medium", "wide"];

/// 阅读区默认字体预设。
pub const READER_FONT_DEFAULT: &str = "system";
/// 阅读区合法字体预设（跨平台名，实际字体族在渲染侧按系统可用字体解析）。
pub const READER_FONT_PRESETS: [&str; 4] = ["system", "serif", "kai", "round"];

/// 钳制图库缩略图密度到合法区间。
pub const fn clamp_tile_scale(value: u32) -> u32 {
    if value < TILE_SCALE_MIN {
        TILE_SCALE_MIN
    } else if value > TILE_SCALE_MAX {
        TILE_SCALE_MAX
    } else {
        value
    }
}

/// 钳制侧栏宽度到合法区间。
pub const fn clamp_sidebar_width(value: u32) -> u32 {
    if value < SIDEBAR_WIDTH_MIN {
        SIDEBAR_WIDTH_MIN
    } else if value > SIDEBAR_WIDTH_MAX {
        SIDEBAR_WIDTH_MAX
    } else {
        value
    }
}

/// 钳制剪藏中栏宽度到合法区间。
pub const fn clamp_clip_feed_width(value: u32) -> u32 {
    if value < CLIP_FEED_WIDTH_MIN {
        CLIP_FEED_WIDTH_MIN
    } else if value > CLIP_FEED_WIDTH_MAX {
        CLIP_FEED_WIDTH_MAX
    } else {
        value
    }
}

/// 钳制阅读区字号到合法区间。
pub const fn clamp_reader_font_size(value: u32) -> u32 {
    if value < READER_FONT_SIZE_MIN {
        READER_FONT_SIZE_MIN
    } else if value > READER_FONT_SIZE_MAX {
        READER_FONT_SIZE_MAX
    } else {
        value
    }
}

/// 钳制阅读区行距（百分比整数）到合法区间。
pub const fn clamp_reader_line_height(value: u32) -> u32 {
    if value < READER_LINE_HEIGHT_MIN {
        READER_LINE_HEIGHT_MIN
    } else if value > READER_LINE_HEIGHT_MAX {
        READER_LINE_HEIGHT_MAX
    } else {
        value
    }
}

/// 校验版宽档位名是否合法。
pub fn is_valid_reader_width(value: &str) -> bool {
    READER_WIDTH_PRESETS.contains(&value)
}

/// 校验阅读字体预设名是否合法。
pub fn is_valid_reader_font(value: &str) -> bool {
    READER_FONT_PRESETS.contains(&value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typography_clamps_and_presets_enforce_boundaries() {
        assert_eq!(clamp_reader_font_size(8), READER_FONT_SIZE_MIN);
        assert_eq!(clamp_reader_font_size(99), READER_FONT_SIZE_MAX);
        assert_eq!(clamp_reader_font_size(16), 16);

        assert_eq!(clamp_reader_line_height(100), READER_LINE_HEIGHT_MIN);
        assert_eq!(clamp_reader_line_height(300), READER_LINE_HEIGHT_MAX);
        assert_eq!(clamp_reader_line_height(175), 175);

        assert_eq!(clamp_tile_scale(50), TILE_SCALE_MIN);
        assert_eq!(clamp_tile_scale(500), TILE_SCALE_MAX);
        assert_eq!(clamp_sidebar_width(50), SIDEBAR_WIDTH_MIN);
        assert_eq!(clamp_sidebar_width(500), SIDEBAR_WIDTH_MAX);
        assert_eq!(clamp_clip_feed_width(100), CLIP_FEED_WIDTH_MIN);
        assert_eq!(clamp_clip_feed_width(900), CLIP_FEED_WIDTH_MAX);

        assert!(is_valid_reader_width("narrow"));
        assert!(is_valid_reader_width("medium"));
        assert!(is_valid_reader_width("wide"));
        assert!(!is_valid_reader_width("huge"));

        assert!(is_valid_reader_font("system"));
        assert!(is_valid_reader_font("serif"));
        assert!(is_valid_reader_font("kai"));
        assert!(is_valid_reader_font("round"));
        assert!(!is_valid_reader_font("bogus"));
    }
}
