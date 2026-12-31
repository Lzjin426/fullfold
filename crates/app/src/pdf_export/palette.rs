//! A4 PDF 打印调色板（单一真相源）。
//!
//! 仅供导出 PDF 使用，固定面向白色纸张/打印，不读取阅读器浅色/深色主题。
//! Windows（HTML/CSS）与 macOS（CoreGraphics/CoreText）共用同一组常量：
//! - 正文/标题/各级标题/列表/引用/表格/代码/汇总/批注/图注：近黑，白底对比度 ≥ 18.8:1；
//! - 页脚/眉题/meta/辅助编号/缺失占位：中性深灰 #404040，白底对比度 ≈ 10.4:1；
//! - 链接：深青 #145C55，白底对比度 ≈ 7.8:1（仍保持与正文可辨的强调）；
//! - 浅底/边框等图形色保持克制，不改变既有版式和强调层级。

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub(crate) fn f64_components(self) -> (f64, f64, f64) {
        (
            self.0 as f64 / 255.0,
            self.1 as f64 / 255.0,
            self.2 as f64 / 255.0,
        )
    }

    pub(crate) fn css_hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }
}

/// 打印主墨色：正文、列表、引用、表格单元格、代码、汇总、批注、图注。
pub(crate) const PRINT_INK: Rgb = Rgb(0x11, 0x11, 0x11);
pub(crate) const PRINT_BODY: Rgb = PRINT_INK;

/// 文档/章节/汇总标题：比正文略深但非纯黑，配合既有字号/字重保持层级不刺眼。
pub(crate) const PRINT_TITLE: Rgb = Rgb(0x0d, 0x0d, 0x0d);

/// 中性次级信息：页脚、眉题、meta、辅助标签、汇总编号。
pub(crate) const PRINT_MUTED: Rgb = Rgb(0x40, 0x40, 0x40);
pub(crate) const PRINT_FOOTER: Rgb = PRINT_MUTED;

/// 链接强调色：深青，白底对比度足够且不依赖浅色/下划线可辨。
pub(crate) const PRINT_LINK: Rgb = Rgb(0x14, 0x5c, 0x55);

/// 缺失图片/嵌入占位说明：中性深灰高对比，可读但不抢正文层级。
pub(crate) const PRINT_MISSING: Rgb = PRINT_MUTED;

/// 主体文字的语义别名（全部指向同一近黑主墨色，避免各角色再次漂移）。
pub(crate) const PRINT_CAPTION: Rgb = PRINT_BODY;
pub(crate) const PRINT_QUOTE: Rgb = PRINT_BODY;
pub(crate) const PRINT_CODE: Rgb = PRINT_BODY;
pub(crate) const PRINT_NOTE: Rgb = PRINT_BODY;

pub(crate) const PAPER_WHITE: Rgb = Rgb(0xff, 0xff, 0xff);
pub(crate) const NOTE_BG: Rgb = Rgb(0xf6, 0xf8, 0xf7);
pub(crate) const NOTE_BORDER: Rgb = Rgb(0xb8, 0xc7, 0xc1);
pub(crate) const CODE_BG: Rgb = Rgb(0xf1, 0xf4, 0xf2);
pub(crate) const INLINE_CODE_BG: Rgb = Rgb(0xee, 0xf1, 0xf0);
pub(crate) const TABLE_BORDER: Rgb = Rgb(0xd5, 0xdd, 0xd9);
pub(crate) const TABLE_HEAD_BG: Rgb = Rgb(0xf1, 0xf4, 0xf2);
pub(crate) const VIDEO_BG: Rgb = Rgb(0xf6, 0xf8, 0xf7);
