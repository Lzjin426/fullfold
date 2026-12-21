//! Quiet 仓库刷新按钮（浮岛工具栏与 iCloud 顶栏复用）。

use super::*;

/// 顶部 Quiet 仓库刷新按钮（浮岛式工具栏右侧复用）。
pub(crate) fn quiet_refresh_button(
    app: &AppView,
    cx: &mut Context<AppView>,
) -> Stateful<Div> {
    let p = app.palette;
    let pending = app.quiet.pending;
    let hover = app.hover_value("qg:refresh");
    crate::ui::shared::pill::pill_icon_btn_shell(
        "qg:refresh",
        IconName::RefreshCw,
        false,
        !pending,
        hover,
        &p,
    )
    .flex_shrink_0()
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("qg:refresh", if *h { 1. } else { 0. });
            if *h {
                this.tip_enter("toolbar", "qg:refresh");
            } else {
                this.tip_leave("toolbar", "qg:refresh");
            }
            cx.notify();
        }))
        .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
            this.tip_press("toolbar", "qg:refresh");
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.refresh_active_external(cx);
        }))
}

impl AppView {
    pub(crate) fn refresh_active_external(&mut self, cx: &mut Context<Self>) {
            if !self.quiet.pending {
                if let crate::NavSel::QuietRepo(id) = self.navigation.nav.clone() {
                    if self.is_apple_repo_active() {
                        self.quiet.thumbs.clear_apple_failures();
                        self.quiet.apple.invalidate_auto_failures();
                    } else {
                        self.quiet.thumbs.clear_cloud();
                    }
                    self.request_quiet_repo_refresh(&id);
                    self.show_notice(crate::i18n::t("正在刷新外部仓库…").into());
                }
            }
        cx.notify();
    }
}
