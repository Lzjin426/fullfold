//! 侧栏底部云同步状态指示：极轻云图标 + 阻塞状态警示点（由 `cloud_sidebar_indicator()` 驱动）。
//!
//! 正常已同步仅极弱显示云图标并在悬停时提示「已同步 · 刚刚」；同步中/待同步轻提示；
//! 空间已满、凭据失效、离线冲突等需要处理的阻塞状态才在右上角出 6px 警示圆点。
//! 复用共享悬停气泡（`with_icon_tip`）与共享悬停意图，不改变底部按钮尺寸。

use super::*;

impl AppView {
    /// 侧栏底部云同步指示按钮；未连接时不占位（返回 `None`）。
    pub(super) fn render_cloud_sidebar_indicator(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        #[cfg(target_family = "wasm")]
        {
            let _ = cx;
            None
        }
        #[cfg(not(target_family = "wasm"))]
        {
            if !self.cloud_sync.connected() {
                return None;
            }
            let p = self.palette;
            let indicator = self.cloud_sidebar_indicator();
            let status = self.cloud_sync.status.clone();
            let label = if !self.cloud_sync.enabled {
                "自动同步已关闭"
            } else if self.cloud_sync.paused {
                "同步已暂停"
            } else {
                crate::state::cloud_sync::sidebar_tooltip(&status)
            };
            let key = "nav:cloud";
            let hover = self.hover_value(key);
            let icon = match &status {
                crate::state::cloud_sync::CloudSyncStatus::Syncing => IconName::RefreshCw,
                crate::state::cloud_sync::CloudSyncStatus::QuotaFull
                | crate::state::cloud_sync::CloudSyncStatus::Conflict
                | crate::state::cloud_sync::CloudSyncStatus::AuthExpired
                | crate::state::cloud_sync::CloudSyncStatus::Error(_)
                | crate::state::cloud_sync::CloudSyncStatus::PartialUpload => IconName::CloudAlert,
                crate::state::cloud_sync::CloudSyncStatus::Synced => IconName::Cloud,
                _ => IconName::CloudOff,
            };
            let base = if indicator.needs_attention {
                p.text_secondary
            } else if matches!(&status, crate::state::cloud_sync::CloudSyncStatus::Synced) {
                alpha_mul(p.text_tertiary, 0.55)
            } else if matches!(&status, crate::state::cloud_sync::CloudSyncStatus::Syncing) {
                p.text_secondary
            } else {
                p.text_tertiary
            };
            let icon_color = mix(base, p.text_secondary, hover);
            let warn = crate::palette::warning_fg(p.is_dark);
            let mut btn = div()
                .id(key)
                .relative()
                .w(px(28.))
                .h(px(28.))
                .rounded(px(crate::palette::RADIUS_CONTROL))
                .bg(alpha_mul(p.hover, hover))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child(icon_el(icon, metrics::ICON_TOOLBAR, icon_color))
                .when(indicator.needs_attention, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top(px(4.))
                            .right(px(3.))
                            .w(px(6.))
                            .h(px(6.))
                            .rounded(px(3.))
                            .bg(warn),
                    )
                })
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("nav:cloud", if *h { 1. } else { 0. });
                    if *h {
                        this.tip_enter("sidebar", "nav:cloud");
                    } else {
                        this.tip_leave("sidebar", "nav:cloud");
                    }
                    cx.notify();
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, _, cx| {
                        this.tip_press("sidebar", "nav:cloud");
                        cx.notify();
                    }),
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                    this.open_settings(
                        crate::ui::settings_modal::SettingsTab::CloudSync,
                        cx,
                    );
                    this.tip_leave("sidebar", "nav:cloud");
                    cx.notify();
                }));
            btn = with_icon_tip(
                btn,
                &p,
                self.active_tip(),
                key,
                TipPlacement::AboveRight,
                label,
                None,
            );
            Some(btn.into_any_element())
        }
    }
}
