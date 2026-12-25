//! 设置 › 云同步：按原型 1:1 复刻的接入/表单/部署向导/运行态页面与弹层。
//!
//! 纯状态与映射在 `state/cloud_sync/ui.rs`；本模块只做 GPUI 渲染与事件转发，
//! 输入框实体统一走 `inputs.rs`，所有颜色/字号/圆角/按钮/开关/弹窗外壳取共享原语。

use super::rows::*;
use super::*;
use crate::state::cloud_sync::*;

mod actions;
mod forms;
mod inputs;
mod overlays;
mod running;
mod scope;
mod scope_actions;
mod start;
mod widgets;

impl AppView {
    /// 设置 › 云同步内容区入口。
    pub(crate) fn render_settings_cloud_sync(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let s = SettingsStyle::dialog(p.is_dark);
        let page = match self.window_controls.cloud_sync_ui.scene {
            CloudSyncScene::Start => self.render_cloud_start(&s, cx),
            CloudSyncScene::S3Form
            | CloudSyncScene::WebDavForm
            | CloudSyncScene::SelfHostedKeyForm
            | CloudSyncScene::SelfHostedPairForm => self.render_cloud_form(window, &s, cx),
            CloudSyncScene::DeployWizard => self.render_cloud_deploy_wizard(window, &s, cx),
            CloudSyncScene::Running | CloudSyncScene::DevicesPairing => {
                self.render_cloud_running(&s, cx)
            }
            CloudSyncScene::ScopeChoose => self.render_cloud_scope_choose(&s, cx),
            CloudSyncScene::ScopeDeferred => self.render_cloud_scope_deferred(&s, cx),
        };
        #[cfg(feature = "devtools")]
        let page = page.relative().child(crate::devtools::rect_probe(
            self.devtools_hub.rects.cloud_page.clone(),
        ));
        page
    }

    /// 云同步各场景的页头标题。
    pub(crate) fn cloud_sync_page_title(&self) -> &'static str {
        self.window_controls.cloud_sync_ui.scene.page_title()
    }

    /// 页头右侧「返回当前存储」（连接态从运行态进入 Start 及其子页时显示）。
    pub(crate) fn render_cloud_sync_header_action(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self
            .window_controls
            .cloud_sync_ui
            .can_back_to_current(self.cloud_sync.connected())
        {
            return None;
        }
        let p = self.palette;
        let s = SettingsStyle::dialog(p.is_dark);
        let key = "set:cloud:back-current";
        let hover = self.hover_value(key);
        let btn = ghost_button(&s, key, "返回当前存储", hover)
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("set:cloud:back-current", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.cloud_sync_go_back(cx);
            }));
        Some(btn.into_any_element())
    }

    /// 设置弹窗 Esc 顶层裁决：云同步弹层/返回栈优先，未消费时返回 false 交给关闭设置。
    pub(crate) fn handle_cloud_sync_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.window_controls.settings_tab != Some(SettingsTab::CloudSync) {
            return false;
        }
        match self.window_controls.cloud_sync_ui.escape_target() {
            CloudEscapeTarget::CancelDisconnect => {
                self.cloud_sync_cancel_disconnect(window, cx);
                true
            }
            CloudEscapeTarget::CloseDevices => {
                self.cloud_sync_close_devices(window, cx);
                true
            }
            CloudEscapeTarget::CloseHistory => {
                self.cloud_sync_close_history(window, cx);
                true
            }
            CloudEscapeTarget::BackScene => {
                self.cloud_sync_go_back(cx);
                true
            }
            CloudEscapeTarget::CloseSettings => false,
        }
    }

    /// 云同步弹层（断开确认/设备配对码/版本历史）按键拦截；弹层打开时吞掉全部按键。
    pub(crate) fn handle_cloud_sync_modal_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.window_controls.settings_tab != Some(SettingsTab::CloudSync) {
            return false;
        }
        let key = ev.keystroke.key.as_str();
        if self.window_controls.cloud_sync_ui.confirm_disconnect {
            let mods = ev.keystroke.modifiers;
            let has_modifier = mods.shift || mods.control || mods.platform || mods.alt;
            let focused = self.window_controls.cloud_sync_ui.confirm_focused;
            match cloud_confirm_key_action(key, ev.is_held, has_modifier, focused) {
                CloudConfirmKeyAction::Ignore => {}
                CloudConfirmKeyAction::Cancel => {
                    self.cloud_sync_cancel_disconnect(window, cx);
                }
                CloudConfirmKeyAction::ToggleFocus => {
                    self.window_controls.cloud_sync_ui.confirm_focused = !focused;
                    cx.notify();
                }
                CloudConfirmKeyAction::Confirm => {
                    self.cloud_sync_confirm_disconnect(cx);
                }
            }
            return true;
        }
        let devices = self.window_controls.cloud_sync_ui.devices_open();
        let history = self.window_controls.cloud_sync_ui.history_open;
        if devices || history {
            if key == "escape" && !ev.is_held {
                if devices {
                    self.cloud_sync_close_devices(window, cx);
                } else {
                    self.cloud_sync_close_history(window, cx);
                }
            }
            return true;
        }
        false
    }
}
