//! 「图库迁移」弹窗外壳：标题、分段、滚动主体与底部操作区。

use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::AppView;
use crate::palette::{RADIUS_DIALOG, alpha_mul, mix};
use crate::state::migration::*;
use crate::ui::migration::style::MigrationStyle;
use crate::ui::migration::widgets::icon_button;
use crate::ui::widgets::icon_el;

const MODAL_MAX_W: f32 = 420.0;

impl AppView {
    pub(crate) fn render_migration_dialog(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if !self.migration.open {
            return None;
        }
        let style = MigrationStyle::for_palette(&self.palette);
        let (mode, stage, result) = {
            let st = &self.migration;
            (st.mode, st.stage, st.result.clone())
        };
        let focused = self.migration.focused_action();
        let busy = self.migration.scanning || self.migration.running;
        let cancel_requested = self.migration.cancel_requested;
        let primary_enabled = self.migration.primary_enabled();
        let dialog_w = MODAL_MAX_W.min((self.viewport_w - 32.0).max(300.0));
        let dialog_h = (self.viewport_h - 64.0).max(260.0);

        // ---- 顶部标题与关闭 ----
        let close_hover = self.hover_value("mig:close");
        let subtitle = match mode {
            MigrationMode::Import => crate::i18n::t("多层文件夹与 Eagle 一键迁入"),
            MigrationMode::Export => crate::i18n::t("原始文件 + 可读 Markdown，整库带走"),
        };
        let header = h_flex()
            .w_full()
            .flex_shrink_0()
            .px(px(18.))
            .pt(px(15.))
            .pb(px(10.))
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(style.text)
                            .child(crate::i18n::t("图库迁移")),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(style.text2)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(subtitle),
                    ),
            )
            .child(
                icon_button(&style, "mig:close", close_hover, true)
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("mig:close", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.run_migration_action(MigrationAction::Close, window, cx);
                    }))
                    .child(icon_el(
                        IconName::X,
                        14.,
                        mix(style.text2, style.text, close_hover),
                    )),
            );

        // ---- 分段：导入素材 / 导出整库 ----
        let mut segment = h_flex()
            .w_full()
            .h(px(32.))
            .p(px(3.))
            .gap(px(2.))
            .rounded(px(9.))
            .bg(style.track);
        for (label, m, action, id) in [
            (
                crate::i18n::t("导入素材"),
                MigrationMode::Import,
                MigrationAction::ModeImport,
                "mig:mode:import",
            ),
            (
                crate::i18n::t("导出整库"),
                MigrationMode::Export,
                MigrationAction::ModeExport,
                "mig:mode:export",
            ),
        ] {
            let active = mode == m;
            let is_focused = focused == Some(action) && !busy;
            let hover = self.hover_value(id);
            let h = hover.clamp(0., 1.);
            let id_owned = id.to_string();
            let row = div()
                .id(id.to_string())
                .flex_1()
                .h_full()
                .rounded(px(7.))
                .flex()
                .items_center()
                .justify_center()
                .bg(if is_focused {
                    style.selected
                } else if active {
                    style.card_bg
                } else {
                    alpha_mul(style.hover, h)
                })
                .text_size(px(12.5))
                .font_weight(if active {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if active {
                    style.text
                } else {
                    mix(style.text2, style.text, h)
                })
                .when(!busy, |d| {
                    d.cursor_pointer()
                        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                            this.set_hover_target(&id_owned, if *hovered { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.run_migration_action(action, window, cx);
                        }))
                })
                .child(label);
            segment = segment.child(row);
        }

        let body = self.render_migration_body(&style, cx);

        // ---- 底部操作区 ----
        let mut footer_actions = h_flex().items_center().gap(px(8.));
        match stage {
            MigrationStage::Scanning | MigrationStage::Running => {
                let label = if cancel_requested {
                    crate::i18n::t("取消中…")
                } else {
                    crate::i18n::t("取消")
                };
                footer_actions = footer_actions.child(self.mig_secondary_action(
                    &style,
                    MigrationAction::Cancel,
                    "mig:cancel",
                    label,
                    !cancel_requested,
                    focused == Some(MigrationAction::Cancel),
                    cx,
                ));
            }
            MigrationStage::Done => {
                let has_dir = result
                    .as_ref()
                    .is_some_and(|r| !r.result_dir.as_os_str().is_empty());
                if has_dir {
                    footer_actions = footer_actions.child(self.mig_secondary_action(
                        &style,
                        MigrationAction::RevealResult,
                        "mig:reveal",
                        crate::i18n::t("打开目录"),
                        true,
                        focused == Some(MigrationAction::RevealResult),
                        cx,
                    ));
                }
                footer_actions = footer_actions.child(self.mig_secondary_action(
                    &style,
                    MigrationAction::Again,
                    "mig:again",
                    if mode == MigrationMode::Import {
                        crate::i18n::t("再迁一次")
                    } else {
                        crate::i18n::t("再导出一次")
                    },
                    true,
                    focused == Some(MigrationAction::Again),
                    cx,
                ));
                footer_actions = footer_actions.child(self.mig_primary_action(
                    &style,
                    MigrationAction::Close,
                    "mig:done",
                    crate::i18n::t("完成"),
                    true,
                    focused == Some(MigrationAction::Close),
                    cx,
                ));
            }
            MigrationStage::Setup | MigrationStage::Ready => {
                footer_actions = footer_actions.child(self.mig_secondary_action(
                    &style,
                    MigrationAction::Close,
                    "mig:close-footer",
                    crate::i18n::t("关闭"),
                    true,
                    focused == Some(MigrationAction::Close),
                    cx,
                ));
                let primary_label = match (mode, self.migration.source) {
                    (MigrationMode::Import, MigrationSource::Eagle) => {
                        crate::i18n::t("开始迁入")
                    }
                    (MigrationMode::Import, MigrationSource::Folder) => {
                        crate::i18n::t("开始导入")
                    }
                    (MigrationMode::Export, _) => crate::i18n::t("导出整库"),
                };
                footer_actions = footer_actions.child(self.mig_primary_action(
                    &style,
                    MigrationAction::Primary,
                    "mig:primary",
                    primary_label,
                    primary_enabled,
                    focused == Some(MigrationAction::Primary),
                    cx,
                ));
            }
        }
        let footer = v_flex()
            .w_full()
            .flex_shrink_0()
            .child(div().w_full().h(px(1.)).bg(style.divider))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_end()
                    .gap(px(8.))
                    .px(px(16.))
                    .py(px(11.))
                    .child(footer_actions),
            );

        let card = v_flex()
            .relative()
            .w(px(dialog_w))
            .max_h(px(dialog_h))
            .rounded(px(RADIUS_DIALOG))
            .bg(style.modal_bg)
            .shadow(style.dialog_shadow.clone())
            .overflow_hidden()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            )
            .child(header)
            .child(
                v_flex()
                    .id("mig:body")
                    .w_full()
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scrollbar()
                    .px(px(16.))
                    .pb(px(12.))
                    .gap(px(12.))
                    .child(segment)
                    .child(body),
            )
            .child(footer);

        Some(
            crate::ui::shared::modal_shell::frame()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_move(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        this.close_migration_modal(window, cx);
                    }),
                )
                .child(crate::ui::shared::modal_shell::backdrop(style.scrim))
                .child(crate::ui::shared::modal_shell::centered().child(card)),
        )
    }
}
