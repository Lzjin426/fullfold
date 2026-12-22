//! 图库迁移与整库导出的专用调色板 token（单一真相源，外部 ui 文件不写裸色值）。

use gpui_kit::{Hsla, hsla, rgb};

/// 图库迁移 / 导出弹窗底色（原型浅色 #F6F7F9、深色 #292C32）。
pub(crate) fn migration_modal_bg(is_dark: bool) -> Hsla {
    if is_dark {
        rgb(0x292C32).into()
    } else {
        rgb(0xF6F7F9).into()
    }
}

/// 图库迁移 / 导出卡片底色。
pub(crate) fn migration_card_bg(is_dark: bool) -> Hsla {
    if is_dark {
        rgb(0x32363D).into()
    } else {
        rgb(0xFFFFFF).into()
    }
}

/// 图库迁移弹窗遮罩（浅色 28%、深色 48%）。
pub(crate) fn migration_scrim(is_dark: bool) -> Hsla {
    hsla(0., 0., 0., if is_dark { 0.48 } else { 0.28 })
}

/// 图库迁移强调色（原型 #2F7CF6 / #409CFF）。
pub(crate) fn migration_accent(is_dark: bool) -> Hsla {
    if is_dark {
        rgb(0x409CFF).into()
    } else {
        rgb(0x2F7CF6).into()
    }
}

/// Eagle 品牌色（原型 #8957EE / #A78BFA）。
pub(crate) fn migration_eagle_brand(is_dark: bool) -> Hsla {
    if is_dark {
        rgb(0xA78BFA).into()
    } else {
        rgb(0x8957EE).into()
    }
}

/// 文件夹来源品牌色（原型 #368FEE / #38BDF8）。
pub(crate) fn migration_folder_brand(is_dark: bool) -> Hsla {
    if is_dark {
        rgb(0x38BDF8).into()
    } else {
        rgb(0x368FEE).into()
    }
}

