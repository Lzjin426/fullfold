//! 图库迁移与整库导出的共享样式（浅色 / 深色）。

use gpui_kit::*;

use crate::palette::{self, Palette};
use crate::ui::quiet_modal::ExportStyle;

#[derive(Clone)]
pub(crate) struct MigrationStyle {
    pub p: Palette,
    pub is_dark: bool,
    pub modal_bg: Hsla,
    pub card_bg: Hsla,
    pub scrim: Hsla,
    pub accent: Hsla,
    pub folder_brand: Hsla,
    pub eagle_brand: Hsla,
    pub text: Hsla,
    pub text2: Hsla,
    pub text3: Hsla,
    pub ink: Hsla,
    pub ink_hover: Hsla,
    pub ink_fg: Hsla,
    pub hover: Hsla,
    pub selected: Hsla,
    pub track: Hsla,
    pub divider: Hsla,
    pub danger: Hsla,
    pub ok: Hsla,
    pub dialog_shadow: Vec<BoxShadow>,
}

impl MigrationStyle {
    pub(crate) fn for_palette(p: &Palette) -> Self {
        let export = ExportStyle::for_palette(p.is_dark);
        Self {
            p: *p,
            is_dark: p.is_dark,
            modal_bg: palette::migration_modal_bg(p.is_dark),
            card_bg: palette::migration_card_bg(p.is_dark),
            scrim: palette::migration_scrim(p.is_dark),
            accent: palette::migration_accent(p.is_dark),
            folder_brand: palette::migration_folder_brand(p.is_dark),
            eagle_brand: palette::migration_eagle_brand(p.is_dark),
            text: export.text,
            text2: export.text2,
            text3: export.text3,
            ink: export.ink,
            ink_hover: export.ink_hover,
            ink_fg: export.ink_fg,
            hover: export.hover,
            selected: export.selected,
            track: export.key_bg,
            divider: export.divider,
            danger: p.danger,
            ok: p.success,
            dialog_shadow: export.dialog_shadow,
        }
    }
}
