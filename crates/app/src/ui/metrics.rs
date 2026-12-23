//! 全软件共享的间距 / 行高 / 菜单 / 圆角尺度。
//!
//! 约定：
//! - 间距只用 2 / 4 / 6 / 8 / 12 / 16 / 20 / 24 / 32 这几档（菜单分隔块的 3 是冻结规范里的特例）；
//! - 菜单、列表、弹层的行高与字号从这里取，调用点不再写散数；
//! - 全应用排印、图标、控件高度只取下方阶梯；动态字号（阅读器设置、缩放）除外；
//! - 圆角一律引用 `palette` 的同心圆角常量，避免同一种表面在不同文件里
//!   出现 16 与 20 两套写法。

/// 新建资料库与导出表单保持相同的行高。
pub const DIALOG_FORM_ROW_H: f32 = 46.0;

/// 主栏顶栏高度（工具栏 / 阅读顶栏 / 信息栏头共用）：页面级空态据此扣除顶栏带。
pub const TOP_HEADER_H: f32 = 52.0;

/// 间距阶梯（逻辑像素）。
pub const SPACE_2: f32 = 2.0;
/// 分段槽外边框宽度：滑块 / 内段圆角做同心推导时必须与内边距一起扣除。
pub const SEG_TROUGH_BORDER: f32 = 1.0;
pub const SPACE_4: f32 = 4.0;
pub const SPACE_6: f32 = 6.0;
pub const SPACE_8: f32 = 8.0;
pub const SPACE_12: f32 = 12.0;
pub const SPACE_16: f32 = 16.0;
pub const SPACE_20: f32 = 20.0;
pub const SPACE_24: f32 = 24.0;
pub const SPACE_32: f32 = 32.0;

// ---------- 排印 / 图标 / 控件高度阶梯 ----------

/// 展示：阅读器文章标题、引导页大标题。
pub const TEXT_DISPLAY: f32 = 24.0;
/// 页面与弹窗标题。
pub const TEXT_TITLE_L: f32 = 17.0;
/// 对象标题：卡片标题、分区标题。
pub const TEXT_TITLE_M: f32 = 15.0;
/// 正文与控件：侧栏行、按钮、输入框、选项。
pub const TEXT_BODY: f32 = 13.0;
/// 辅助信息：时间、域名、计数、字段标签、快捷键提示。
pub const TEXT_CAPTION: f32 = 12.0;
/// 极小数字徽章（仅计数）。
pub const TEXT_BADGE: f32 = 11.0;

/// 标题行高。
pub const LH_TITLE: f32 = 1.3;
/// 对象标题行高。
pub const LH_OBJECT: f32 = 1.35;
/// 正文行高。
pub const LH_BODY: f32 = 1.45;
/// 辅助信息行高。
pub const LH_CAPTION: f32 = 1.35;

/// 行内小图标。
pub const ICON_INLINE: f32 = 12.0;
/// 行与按钮图标。
pub const ICON_ROW: f32 = 14.0;
/// 工具栏图标。
pub const ICON_TOOLBAR: f32 = 16.0;
/// 侧栏分组行图标（品牌图形有留白，单独放大到与系统导航图标视觉齐平）。
pub const ICON_SIDEBAR_BRAND: f32 = 17.5;
/// 大按钮图标。
pub const ICON_LARGE: f32 = 20.0;
/// 空态图标。
pub const ICON_EMPTY: f32 = 24.0;

/// 胶囊标签高度。
pub const CONTROL_CHIP: f32 = 24.0;
/// 标准按钮 / 输入框高度。
pub const CONTROL_STD: f32 = 31.0;
pub const CONTROL_FONT: f32 = 12.5;
pub const BUTTON_PAD: f32 = 13.0;
/// 顶栏、分段控件高度。
pub const CONTROL_TALL: f32 = 32.0;

/// 同级工具栏胶囊组共享尺度（桌面端 / Web 共用：外 32px，内按钮 30×28px）。
pub const TOOLBAR_PILL_H: f32 = CONTROL_TALL;
pub const TOOLBAR_PILL_PAD: f32 = SPACE_2;
pub const TOOLBAR_PILL_GAP: f32 = SPACE_2;
pub const TOOLBAR_PILL_BTN_W: f32 = 30.0;
pub const TOOLBAR_PILL_BTN_H: f32 = 28.0;
/// 胶囊内文字按钮左右内边距（与 30×28 图标按钮同高、全圆角，共享悬停语义）。
pub const TOOLBAR_PILL_TEXT_PAD: f32 = SPACE_8;
/// 上下各留出一条 1px 边线，内部按钮在槽中垂直居中。
pub const TOOLBAR_PILL_PAD_Y: f32 = (TOOLBAR_PILL_H - TOOLBAR_PILL_BTN_H) / 2.0 - 1.0;
/// 单按钮胶囊（侧栏收起/展开）：32×32 方形外框，内部 28×28 按钮居中，
/// 四边各 1px 内边距 + 1px 边框，与多按钮胶囊等高且贴合。
pub const TOOLBAR_PILL_SINGLE_W: f32 = TOOLBAR_PILL_H;
pub const TOOLBAR_PILL_SINGLE_PAD: f32 = 1.0;
pub const TOOLBAR_PILL_SINGLE_BTN_W: f32 = 28.0;
pub const TOOLBAR_PILL_SINGLE_BTN_H: f32 = 28.0;

/// 菜单与菜单内列表的统一尺度（对齐 V9 主稿 `#popup` 定稿）。
pub mod menu {
    /// 右键菜单最小宽度（V9 主稿 `min-width:204px`）。
    pub const WIDTH: f32 = 204.0;
    /// 自适应菜单宽度上限：长文案放宽到此为止，窄窗再按视口安全宽夹紧。
    pub const MAX_WIDTH: f32 = 380.0;
    /// 宽度估算容差：抵消中英文混排字体度量误差，避免末字被省略。
    pub const FIT_PAD: f32 = 6.0;
    /// 面板内边距。
    pub const PANEL_PAD: f32 = 5.0;
    /// 组内相邻行距（V9 菜单行连续排列，无额外行距）。
    pub const ITEM_GAP: f32 = 0.0;
    /// 菜单行高。
    pub const ROW_H: f32 = 30.0;
    /// 行左右内边距。
    pub const ROW_PAD_X: f32 = 9.0;
    /// 行内图标尺寸。
    pub const ICON: f32 = 15.0;
    /// 图标与主文案间距（V9 `gap:9px`）。
    pub const ICON_GAP: f32 = 9.0;
    /// 主字号。
    pub const FONT: f32 = 12.5;
    /// 快捷键字号。
    pub const SHORTCUT_FONT: f32 = 12.0;
    /// 行圆角。
    pub const ROW_RADIUS: f32 = 7.0;
    /// 面板圆角（与卡片同一常量）。
    pub const PANEL_RADIUS: f32 = crate::palette::RADIUS_CARD;
    /// 分隔块上下留白（V9 `hr { margin:4px 5px }`）。
    pub const SEP_PAD_Y: f32 = 4.0;
    /// 分隔块左右缩进。
    pub const SEP_PAD_X: f32 = 5.0;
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
    /// 色板行整体高度：上下 4px 留白 + 22px 色块命中区。
    pub const SWATCH_ROW_H: f32 = 30.0;
    /// 单个色块命中区尺寸（V9 `.folderPalette button` 20×22）。
    pub const SWATCH_HIT_W: f32 = 20.0;
    pub const SWATCH_HIT_H: f32 = 22.0;
    /// 色块圆点直径（V9 15px）。
    pub const SWATCH_DOT: f32 = 15.0;
    /// 色块之间最小间距（V9 gap 3px）。
    pub const SWATCH_GAP: f32 = 3.0;
    /// 色板行左右内边距（V9 padding 4px 3px）。
    pub const SWATCH_PAD_X: f32 = 3.0;
    /// 树形菜单子级每级内容缩进（图标与文案一起右移）。
    pub const TREE_INDENT: f32 = 16.0;
    /// 树形菜单引导线宽度。
    pub const TREE_GUIDE_W: f32 = 1.0;
    /// 树形菜单引导线相对该级行左缘的横向偏移（对齐父级 15px 图标中线）。
    pub const TREE_GUIDE_OFFSET: f32 = 7.5;
    /// 树形菜单引导线上下内缩。
    pub const TREE_GUIDE_INSET_Y: f32 = 4.0;
}

/// 文件夹 / 标签图标浮层（方案 A 紧凑锚定浮层）共享几何。
pub mod icon_picker {
    /// 浮层标准宽度（窄窗按视口安全宽收缩）。
    pub const WIDTH: f32 = 288.0;
    /// 浮层内边距。
    pub const PAD: f32 = 12.0;
    /// 顶部 `[ 图标 | Emoji ]` + 「恢复默认」控制行高度。
    pub const TOP_ROW_H: f32 = 30.0;
    /// 搜索框高度与上间距。
    pub const SEARCH_H: f32 = 30.0;
    pub const SEARCH_MT: f32 = 10.0;
    /// 线性图标页签的 8 色色点行高度与上间距。
    pub const COLOR_ROW_H: f32 = 34.0;
    pub const COLOR_ROW_MT: f32 = 4.0;
    /// 色点命中区与圆点直径。
    pub const DOT_HIT: f32 = 22.0;
    pub const DOT: f32 = 15.0;
    /// 图标格尺寸（与侧栏行高 31px 对齐）。
    pub const PICK_W: f32 = 32.0;
    pub const PICK_H: f32 = 31.0;
    /// 图标行距。
    pub const PICK_ROW_GAP: f32 = 2.0;
    /// 分组标题高度与上、下间距。
    pub const GROUP_LABEL_H: f32 = 22.0;
    pub const GROUP_TOP_GAP: f32 = 8.0;
    pub const GROUP_BOTTOM_GAP: f32 = 3.0;
    /// 浮层内图标与 Emoji 的字号。
    pub const ICON_SIZE: f32 = 18.0;
    pub const EMOJI_SIZE: f32 = 18.0;
    /// 侧栏行内 Emoji 字号（在 31px 行高内与 16px 线性图标光学对齐）。
    pub const SIDEBAR_EMOJI_SIZE: f32 = 15.0;
    /// 自定义 Emoji 输入区。
    pub const CUSTOM_TOP_GAP: f32 = 8.0;
    pub const CUSTOM_ROW_H: f32 = 30.0;
    pub const CUSTOM_ERROR_H: f32 = 16.0;
}

#[cfg(test)]
mod tests {
    use super::menu;

    #[::core::prelude::v1::test]
    fn folder_list_height_matches_v9_menu_spec() {
        assert_eq!(menu::FOLDER_LIST_H, 134.0);
        assert_eq!(menu::WIDTH, 204.0);
        assert_eq!(menu::PANEL_PAD, 5.0);
        assert_eq!(menu::ITEM_GAP, 0.0);
        assert_eq!(menu::ROW_H, 30.0);
        assert_eq!(menu::ROW_PAD_X, 9.0);
        assert_eq!(menu::ICON, 15.0);
        assert_eq!(menu::ICON_GAP, 9.0);
        assert_eq!(menu::FONT, 12.5);
        assert_eq!(menu::SHORTCUT_FONT, 12.0);
        assert_eq!(menu::ROW_RADIUS, 7.0);
        assert_eq!(menu::PANEL_RADIUS, crate::palette::RADIUS_CARD);
        assert_eq!(menu::SEP_H, 9.0);
        assert_eq!(menu::SEP_PAD_X, 5.0);
        assert_eq!(menu::SECTION_FONT, 11.0);
        assert_eq!(menu::FOLDER_MAX_ROWS, 5);
        assert_eq!(menu::SWATCH_ROW_H, 30.0);
        assert_eq!(menu::SWATCH_DOT, 15.0);
        assert_eq!(menu::TREE_INDENT, 16.0);
        assert_eq!(menu::TREE_GUIDE_W, 1.0);
    }
}
