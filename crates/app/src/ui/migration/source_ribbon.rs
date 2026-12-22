//! 迁移来源切换轨：复用 quiet_modal 的堆叠图标状态机（2 枚 36px 圆角图标，悬停展开 7px 间隙，
//! 点击收拢并保留短标签 文件夹 / Eagle，绝不显示 `.library`）。

use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::AppView;
use crate::state::migration::{
    MIGRATION_RIBBON_TILE, MigrationSource, migration_ribbon_layout,
};
use crate::ui::migration::style::MigrationStyle;
use crate::ui::quiet_modal::{
    export_ribbon_on_hover, export_ribbon_on_leave_timer, export_ribbon_on_select,
};
use crate::ui::widgets::{eagle_icon, icon_el, pill_shadow};

impl AppView {
    pub(super) fn render_migration_source_ribbon(
        &mut self,
        style: &MigrationStyle,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let now = web_time::Instant::now();
        let st = &self.migration;
        let selected = st.source;
        let busy = st.scanning || st.running;
        let expanded = !busy && st.ribbon_open && !st.ribbon_locked;
        let w = st.ribbon_w.value(now);
        let xs = [st.ribbon_x[0].value(now), st.ribbon_x[1].value(now)];
        let _ = migration_ribbon_layout(expanded);

        let mut ribbon = div()
            .id("mig:ribbon")
            .relative()
            .flex_shrink_0()
            .w(px(w))
            .h(px(MIGRATION_RIBBON_TILE))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                let rm = cx.reduce_motion() || !crate::motion::ui_motion_enabled();
                let now = web_time::Instant::now();
                let leave_seq = {
                    let st = &mut this.migration;
                    let busy = st.scanning || st.running;
                    let (need_retarget, seq) = export_ribbon_on_hover(
                        &mut st.ribbon_open,
                        &mut st.ribbon_locked,
                        &mut st.ribbon_leave_seq,
                        busy,
                        *hovered,
                    );
                    if need_retarget {
                        st.retarget_ribbon(rm, now);
                    }
                    seq
                };
                if let Some(seq) = leave_seq {
                    cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(
                                crate::motion::EXPORT_RIBBON_FOLD_DELAY_MS,
                            ))
                            .await;
                        let _ = this.update(cx, |this, cx| {
                            let rm = cx.reduce_motion() || !crate::motion::ui_motion_enabled();
                            let st = &mut this.migration;
                            if export_ribbon_on_leave_timer(
                                &mut st.ribbon_open,
                                st.ribbon_leave_seq,
                                seq,
                            ) {
                                st.retarget_ribbon(rm, web_time::Instant::now());
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                }
                cx.notify();
            }));

        let order = if selected == MigrationSource::Folder {
            [MigrationSource::Eagle, MigrationSource::Folder]
        } else {
            [MigrationSource::Folder, MigrationSource::Eagle]
        };
        for src in order {
            let ix = match src {
                MigrationSource::Folder => 0usize,
                MigrationSource::Eagle => 1usize,
            };
            let is_selected = src == selected;
            let key = format!("mig:src:{}", ix);
            let hover = self.hover_value(&key);
            let brand = match src {
                MigrationSource::Folder => style.folder_brand,
                MigrationSource::Eagle => style.eagle_brand,
            };
            let icon_color = if is_selected || expanded {
                brand
            } else {
                crate::palette::mix(crate::palette::alpha_mul(brand, 0.72), brand, hover)
            };
            let label = src.label();
            let tile = div()
                .id(key.clone())
                .absolute()
                .left(px(xs[ix]))
                .top(px(if expanded { -2. * hover } else { 0. }))
                .w(px(MIGRATION_RIBBON_TILE))
                .h(px(MIGRATION_RIBBON_TILE))
                .rounded(px(10.))
                .bg(if is_selected {
                    style.selected
                } else {
                    style.card_bg
                })
                .flex()
                .items_center()
                .justify_center()
                .when(is_selected, |d| d.shadow(pill_shadow(style.is_dark)))
                .when(!busy, |d| {
                    let key_s = key.clone();
                    d.cursor_pointer()
                        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                            this.set_hover_target(&key_s, if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if this.migration.scanning || this.migration.running {
                                return;
                            }
                            let rm = cx.reduce_motion() || !crate::motion::ui_motion_enabled();
                            let now = web_time::Instant::now();
                            let st = &mut this.migration;
                            export_ribbon_on_select(
                                &mut st.ribbon_open,
                                &mut st.ribbon_locked,
                                &mut st.ribbon_leave_seq,
                            );
                            st.set_source(src);
                            st.retarget_ribbon(rm, now);
                            cx.notify();
                        }))
                })
                .child(if src == MigrationSource::Eagle {
                    eagle_icon(15., icon_color).into_any_element()
                } else {
                    icon_el(IconName::Folder, 15., icon_color).into_any_element()
                });
            let _ = label;
            ribbon = ribbon.child(tile);
        }
        ribbon
    }
}
