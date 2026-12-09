//! 全软件共享的间距 / 行高 / 菜单 / 圆角尺度。
//!
//! 约定：
//! - 间距只用 2 / 4 / 6 / 8 / 12 / 16 / 20 这几档（菜单分隔块的 3 是冻结规范里的特例）；
//! - 菜单、列表、弹层的行高与字号从这里取，调用点不再写散数；
//! - 圆角一律引用 `palette` 的同心圆角常量，避免同一种表面在不同文件里
//!   出现 16 与 20 两套写法。

/// 间距阶梯（逻辑像素）。
pub const SPACE_2: f32 = 2.0;
pub const SPACE_4: f32 = 4.0;
pub const SPACE_6: f32 = 6.0;
pub const SPACE_8: f32 = 8.0;
pub const SPACE_12: f32 = 12.0;
pub const SPACE_16: f32 = 16.0;
pub const SPACE_20: f32 = 20.0;

/// 菜单与菜单内列表的统一尺度（冻结方案）。
pub mod menu {
    /// 右键菜单标准宽度。
    pub const WIDTH: f32 = 224.0;
    /// 面板内边距。
    pub const PANEL_PAD: f32 = 6.0;
    /// 组内相邻行距。
    pub const ITEM_GAP: f32 = 2.0;
    /// 菜单行高。
    pub const ROW_H: f32 = 30.0;
    /// 行左右内边距。
    pub const ROW_PAD_X: f32 = 9.0;
    /// 行内图标尺寸。
    pub const ICON: f32 = 14.0;
    /// 主字号。
    pub const FONT: f32 = 12.5;
    /// 快捷键字号。
    pub const SHORTCUT_FONT: f32 = 11.0;
    /// 行圆角。
    pub const ROW_RADIUS: f32 = 7.0;
    /// 面板圆角（与卡片同一常量）。
    pub const PANEL_RADIUS: f32 = crate::palette::RADIUS_CARD;
    /// 分隔块上下留白。
    pub const SEP_PAD_Y: f32 = 3.0;
    /// 分隔块总高：上下留白 + 1px 细线。
    pub const SEP_H: f32 = SEP_PAD_Y * 2.0 + 1.0;
    /// 分组标题行高。
    pub const SECTION_H: f32 = 20.0;
    /// 分组标题字号。
    pub const SECTION_FONT: f32 = 11.0;
    /// 文件夹列表行高。
    pub const FOLDER_ROW_H: f32 = 26.0;
    /// 文件夹列表行距。
    pub const FOLDER_ROW_GAP: f32 = 1.0;
    /// 文件夹列表行圆角。
    pub const FOLDER_ROW_RADIUS: f32 = 6.0;
    /// 文件夹列表折叠后最多展示的行数。
    pub const FOLDER_MAX_ROWS: usize = 5;
    /// 文件夹列表折叠高度：5 × 26 + 4 × 1 = 134。
    pub const FOLDER_LIST_H: f32 =
        FOLDER_ROW_H * FOLDER_MAX_ROWS as f32 + FOLDER_ROW_GAP * (FOLDER_MAX_ROWS as f32 - 1.0);
}

#[cfg(test)]
mod tests {
    use super::menu;

    #[::core::prelude::v1::test]
    fn folder_list_height_matches_frozen_spec() {
        assert_eq!(menu::FOLDER_LIST_H, 134.0);
        assert_eq!(menu::WIDTH, 224.0);
        assert_eq!(menu::PANEL_PAD, 6.0);
        assert_eq!(menu::ITEM_GAP, 2.0);
        assert_eq!(menu::ROW_H, 30.0);
        assert_eq!(menu::ROW_PAD_X, 9.0);
        assert_eq!(menu::ICON, 14.0);
        assert_eq!(menu::FONT, 12.5);
        assert_eq!(menu::SHORTCUT_FONT, 11.0);
        assert_eq!(menu::ROW_RADIUS, 7.0);
        assert_eq!(menu::PANEL_RADIUS, crate::palette::RADIUS_CARD);
        assert_eq!(menu::SEP_H, 7.0);
        assert_eq!(menu::SECTION_FONT, 11.0);
        assert_eq!(menu::FOLDER_MAX_ROWS, 5);
    }
}
