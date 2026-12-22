//! 迁移弹窗共享动作按钮与开关行（复用共享按钮与开关原语）。

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::AppView;
use crate::state::migration::MigrationAction;
use crate::ui::migration::style::MigrationStyle;
use crate::ui::migration::widgets::{primary_button, secondary_button, toggle_row};

impl AppView {
    pub(crate) fn mig_primary_action(
        &mut self,
        style: &MigrationStyle,
        action: MigrationAction,
        id: &'static str,
        label: impl Into<String>,
        enabled: bool,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let hover = self.hover_value(id);
        let label = label.into();
        let id_for_hover = id.to_string();
        primary_button(style, id, label, hover, enabled, focused)
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(&id_for_hover, if *h { 1. } else { 0. });
                cx.notify();
            }))
            .when(enabled, |d| {
                d.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.run_migration_action(action, window, cx);
                }))
            })
    }

    pub(crate) fn mig_secondary_action(
        &mut self,
        style: &MigrationStyle,
        action: MigrationAction,
        id: &'static str,
        label: impl Into<String>,
        enabled: bool,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let hover = self.hover_value(id);
        let label = label.into();
        let id_for_hover = id.to_string();
        secondary_button(style, id, label, hover, enabled, focused)
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(&id_for_hover, if *h { 1. } else { 0. });
                cx.notify();
            }))
            .when(enabled, |d| {
                d.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.run_migration_action(action, window, cx);
                }))
            })
    }

    pub(crate) fn mig_toggle(
        &mut self,
        style: &MigrationStyle,
        action: MigrationAction,
        id: &'static str,
        label: impl Into<String>,
        desc: impl Into<String>,
        on: bool,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let hover = self.hover_value(id);
        let id_for_hover = id.to_string();
        toggle_row(style, id, label, desc, on, hover, focused)
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(&id_for_hover, if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.run_migration_action(action, window, cx);
            }))
    }

}
