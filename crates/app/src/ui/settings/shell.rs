//! Settings shell.

use gpui_kit::component::input::Escape;
use super::*;
use crate::palette::{alpha_mul, mix};

impl AppView {
    /// 打开设置弹窗时把全部分段滑块无动画对齐到当前偏好（跨界面改动也能跟上）。
    pub(crate) fn sync_settings_seg_slides(&mut self) {
        let (theme, space, lh, rw) = settings_seg_phases(
            self.theme_pref,
            self.space,
            self.settings.reader_line_height,
            &self.settings.reader_width,
        );
        let font = reader_font_phase(&self.settings.reader_font);
        let proxy = proxy_mode_phase(fullfold_core::net::ProxyMode::from_setting(
            &self.settings.proxy_mode,
        ));
        self.presentation.settings_theme_slide.jump(theme);
        self.presentation.settings_space_slide.jump(space);
        self.presentation.settings_lh_slide.jump(lh);
        self.presentation.settings_rw_slide.jump(rw);
        self.presentation.settings_font_slide.jump(font);
        self.presentation.settings_proxy_slide.jump(proxy);
    }

    pub fn open_settings(&mut self, tab: SettingsTab, cx: &mut Context<Self>) {
        #[cfg(target_family = "wasm")]
        {
            let _ = (tab, cx);
            self.show_notice(
                crate::i18n::t("在线试玩暂不开放设置，下载桌面端体验完整功能").to_string(),
            );
        }
        #[cfg(not(target_family = "wasm"))]
        {
            self.close_apple_menus();
            self.quiet.apple.cancel_auto_requests();
            self.dismiss_transient_overlays();
            self.window_controls.settings_language_open = false;
            if self.window_controls.settings_tab.is_none() {
                // 只从关闭态打开时复位：弹窗内切页签不打断正在进行的滑块动画。
                self.sync_settings_seg_slides();
            }
            #[cfg(feature = "devtools")]
            {
                self.dev_dirty = true;
            }
            let entering_ext = tab == SettingsTab::Extension
                && self.window_controls.settings_tab != Some(SettingsTab::Extension);
            if tab == SettingsTab::Agent && self.window_controls.settings_tab != Some(tab) {
                self.cli_bin_cache = None;
                self.window_controls.agent.advanced_open = false;
                self.window_controls.agent.confirm_write = false;
                self.enter_agent_settings(cx);
            }
            if tab == SettingsTab::Advanced
                && self.window_controls.settings_tab != Some(SettingsTab::Advanced)
            {
                self.request_video_engines_status();
            }
            // 配对码只在自然过期、配对成功或用户点「重新生成」时变化：
            // 打开/关闭设置弹窗绝不作废仍在有效期内的配对码。
            if entering_ext {
                self.pair_conn_at = None;
            }
            if tab == SettingsTab::Storage
                && self.window_controls.settings_tab != Some(SettingsTab::Storage)
            {
                // 进入存储页刷新一次真实磁盘占用（本地只读统计，不联网、不阻塞 UI）。
                self.request_storage_usage(cx);
            }
            if tab == SettingsTab::Connections
                && self.window_controls.settings_tab != Some(SettingsTab::Connections)
            {
                self.quiet_bin_cache = None;
                self.window_controls.settings_conn_manage = None;
            }
            if tab == SettingsTab::CloudSync
                && self.window_controls.settings_tab != Some(SettingsTab::CloudSync)
            {
                self.cloud_sync_enter(cx);
            }
            if tab == SettingsTab::Extension
                && self.window_controls.settings_tab != Some(SettingsTab::Extension)
            {
                self.window_controls.settings_ext_manage = false;
                self.window_controls.settings_ext_disconnect = None;
                self.window_controls.settings_ext_update = None;
            }
            if tab == SettingsTab::Feedback
                && self.window_controls.settings_tab != Some(SettingsTab::Feedback)
            {
                // 进入反馈页才读取本机编号列表并刷新一次远端状态（无常驻轮询）。
                self.feedback_enter(cx);
            }
            self.window_controls.settings_tab = Some(tab);
            cx.notify();
        }
    }

    /// 设置弹窗内切换页签，并同步衔接输入框与主列表焦点。
    pub(crate) fn switch_settings_tab(
        &mut self,
        tab: SettingsTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prev = self.window_controls.settings_tab;
        if prev != Some(tab) {
            self.window_controls.shortcut_recording = None;
            self.window_controls.shortcut_conflict = None;
            self.window_controls.shortcut_recording_error = None;
            self.window_controls.settings_ext_manage = false;
            self.window_controls.settings_ext_disconnect = None;
            self.window_controls.settings_ext_update = None;
            self.window_controls.settings_conn_manage = None;
            self.cloud_sync.confirm_action = None;
            self.cloud_sync.confirm_disconnect = false;
            self.cloud_sync.confirm_create = false;
            self.cloud_sync.confirm_join = false;
            self.cloud_sync.confirm_change_account = false;
            self.cloud_sync.confirm_disable_secure = false;
            self.cloud_sync.reconnect_confirm_secure = false;
            self.storage.confirm = None; self.storage.video_manager.close();
        }
        self.open_settings(tab, cx);
        if self.window_controls.settings_tab != Some(tab) {
            return;
        }
        match settings_tab_focus_action(prev, tab) {
            SettingsTabFocusAction::FocusShortcutSearch => {
                let handle = self
                    .window_controls
                    .shortcut_search
                    .read(cx)
                    .focus_handle(cx);
                handle.focus(window, cx);
            }
            SettingsTabFocusAction::RestoreGridFocus => {
                self.grid_focus.focus(window, cx);
            }
            SettingsTabFocusAction::KeepCurrent => {}
        }
    }

    /// 唯一关闭设置入口：同步清空快捷键搜索框 `InputState` 与镜像词，并归还 `grid_focus`。
    pub fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // 关闭设置绝不能刷新配对码：用户常常只是回来拿一次码/看一眼状态，
        // 一开一关就让浏览器里还没填的码失效，是过去配对反复失败的主因。
        self.storage.confirm = None; self.storage.video_manager.close();
        clear_settings_close_state(
            &mut self.window_controls.settings_tab,
            &mut self.window_controls.settings_language_open,
            &mut self.window_controls.shortcut_query,
        );
        self.window_controls.shortcut_recording = None;
        self.window_controls.shortcut_conflict = None;
        self.window_controls.shortcut_recording_error = None;
        self.window_controls.settings_ext_manage = false;
        self.window_controls.settings_ext_disconnect = None;
        self.window_controls.settings_ext_update = None;
        self.window_controls.settings_conn_manage = None;
        self.cloud_sync.confirm_action = None;
        self.cloud_sync.confirm_disconnect = false;
        self.cloud_sync.confirm_create = false;
        self.cloud_sync.confirm_join = false;
        self.cloud_sync.confirm_change_account = false;
        self.cloud_sync.confirm_disable_secure = false;
        self.cloud_sync.reconnect_confirm_secure = false;
        if self.cloud_sync.library_list_pending { self.cloud_sync_picker_back(window, cx); }
        self.window_controls.settings_ime_esc_consumed.set(false);
        self.window_controls
            .shortcut_search
            .update(cx, |state, cx| state.set_value("", window, cx));
        // 统一归还主列表焦点，避免关闭后主界面快捷键失灵直到鼠标再点窗口。
        self.grid_focus.focus(window, cx);
    }

    /// 设置内任一输入框是否正在 IME 组字。
    fn settings_input_composing(&self, cx: &App) -> bool {
        self.window_controls.shortcut_search.read(cx).is_composing()
            || self
                .proxy_host_input
                .as_ref()
                .is_some_and(|input| input.read(cx).is_composing())
            || self
                .proxy_port_input
                .as_ref()
                .is_some_and(|input| input.read(cx).is_composing())
            || self
                .feedback
                .description_input
                .as_ref()
                .is_some_and(|input| input.read(cx).is_composing())
            || self.translation_inputs_composing(cx)
            || self.cloud_sync_inputs_composing(cx)
    }

    /// 设置弹窗内统一处理 Esc：供弹窗焦点链（如快捷键搜索框）与根 `handle_key` 共用。
    pub(crate) fn handle_settings_escape(
        &mut self,
        ime_consumed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let composing = ime_consumed || self.settings_input_composing(cx);
        if !composing && self.storage.video_manager.open {
            self.close_video_manager(window, cx);
            return;
        }
        if !composing && self.handle_translation_settings_escape(cx) {
            return;
        }
        if !composing && self.storage.confirm.is_some() {
            self.cancel_storage_confirm(window, cx);
            return;
        }
        let has_cloud_confirm = self.cloud_sync.confirm_action.is_some()
            || self.cloud_sync.confirm_disconnect
            || self.cloud_sync.confirm_create
            || self.cloud_sync.confirm_join
            || self.cloud_sync.confirm_change_account
            || self.cloud_sync.confirm_disable_secure
            || self.cloud_sync.reconnect_confirm_secure;
        if crate::state::cloud_sync::cloud_sync_escape_cancels(composing, has_cloud_confirm) {
            self.cloud_sync.confirm_action = None;
            self.cloud_sync.confirm_disconnect = false;
            self.cloud_sync.confirm_create = false;
            self.cloud_sync.confirm_join = false;
            self.cloud_sync.confirm_change_account = false;
            self.cloud_sync.confirm_disable_secure = false;
            self.cloud_sync.reconnect_confirm_secure = false;
            cx.notify();
            return;
        }
        if !composing && self.window_controls.settings_ext_disconnect.take().is_some() {
            if let Some((_, trigger)) = &self.window_controls.disconnect_trigger {
                trigger.focus(window, cx);
            }
            cx.notify();
            return;
        }
        let in_shortcuts = self.window_controls.settings_tab == Some(SettingsTab::Shortcuts);
        let typed = self
            .window_controls
            .shortcut_search
            .read(cx)
            .value()
            .to_string();
        match settings_esc_action(
            composing,
            self.window_controls.settings_language_open,
            in_shortcuts,
            !typed.trim().is_empty(),
        ) {
            SettingsEscAction::IgnoreIme => return,
            SettingsEscAction::CloseLanguageDropdown => {
                self.window_controls.settings_language_open = false;
            }
            SettingsEscAction::ClearShortcutQuery => {
                self.window_controls.shortcut_query.clear();
                self.window_controls
                    .shortcut_search
                    .update(cx, |state, cx| state.set_value("", window, cx));
            }
            SettingsEscAction::CloseSettings => {
                self.close_settings(window, cx);
            }
        }
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    fn settings_nav_item(
        &mut self,
        s: &SettingsStyle,
        tab: SettingsTab,
        active: SettingsTab,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let is_active = tab == active;
        let key = match tab {
            SettingsTab::General => "set:tab:gen",
            SettingsTab::Shortcuts => "set:tab:shortcuts",
            SettingsTab::Reader => "set:tab:reader",
            SettingsTab::Translation => "set:tab:translation",
            SettingsTab::Extension => "set:tab:ext",
            SettingsTab::Storage => "set:tab:storage",
            SettingsTab::Migration => "set:tab:migration",
            SettingsTab::Connections => "set:tab:conn",
            SettingsTab::CloudSync => "set:tab:cloud",
            SettingsTab::Agent => "set:tab:agent",
            SettingsTab::Advanced => "set:tab:adv",
            SettingsTab::Guide => "set:tab:guide",
            SettingsTab::Feedback => "set:tab:feedback",
            SettingsTab::About => "set:tab:about",
        };
        let hover = self.hover_value(key);
        // 选中项只加一层中性色底。
        let bg = if is_active {
            s.nav_active_bg
        } else {
            alpha_mul(s.hover, hover)
        };
        let fg = if is_active {
            s.text_strong
        } else {
            mix(s.text, s.text_strong, hover)
        };
        let ic = if is_active {
            s.text_strong
        } else {
            mix(s.text2, s.text_strong, hover)
        };

        let row = h_flex()
            .id(key)
            .relative()
            .h(px(29.))
            .flex_shrink_0()
            .px(px(9.))
            .rounded(px(crate::palette::RADIUS_CONTROL))
            .bg(bg)
            .items_center()
            .gap(px(10.))
            .cursor_pointer()
            .child(icon_el(tab.icon(), 15., ic))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(13.))
                    .font_weight(if is_active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(fg)
                    .child(tab.label()),
            );

        row.on_hover(cx.listener(move |this, h: &bool, _, cx| {
            this.set_hover_target(key, if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
            this.switch_settings_tab(tab, window, cx);
        }))
    }

    pub fn render_settings_modal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let active_tab = self.window_controls.settings_tab?;
        let p = self.palette;
        let s = SettingsStyle::dialog(p.is_dark);

        // 定期刷新扩展连接状态（每 800ms）
        let now = Instant::now();
        let stale = self
            .pair_conn_at
            .map(|at| now.duration_since(at).as_millis() > 800)
            .unwrap_or(true);
        if stale {
            self.pair_connected = self.pair_connected_now();
            self.pair_conn_at = Some(now);
        }

        // 左侧导航栏：平铺（含独立「使用指南」与底部「关于与更新」）。
        let mut nav_list = v_flex().gap(px(1.)).flex_shrink_0();
        for tab in SETTINGS_TABS {
            nav_list = nav_list.child(self.settings_nav_item(&s, tab, active_tab, cx));
        }
        // 侧栏底色沿用 `translucent_glass` 开关：关闭时回落到与主页/外部图库一致的中性实底；
        // 打开时按侧栏实际覆盖的可见卡片坐标、滚动与侧栏偏移取局部调色板主色，
        // 降饱和后以三段连续纵向渐变铺在不透明中性底上（不抓屏、不遍历全库、不透出底图边界）。
        let glass_on = crate::palette::glass_enabled() && !window.is_fullscreen();
        let dialog_w = SETTINGS_MODAL_MAX_W.min((self.viewport_w - 32.0).max(320.0));
        let dialog_h = settings_height(self.viewport_h);
        let rail_radius = crate::palette::inner_border_radius(crate::palette::RADIUS_DIALOG, 1.0);
        let rail_w = (dialog_w * 0.25).clamp(148., 168.);
        let ambient: Option<Div> = if glass_on {
            let stops = self.sample_settings_rail_ambient(dialog_w, dialog_h, rail_w, p.is_dark);
            Some(
                v_flex()
                    .absolute()
                    .inset_0()
                    .child(div().flex_1().w_full().rounded_tl(px(rail_radius)).bg(
                        gpui_kit::linear_gradient(
                            180.0,
                            gpui_kit::linear_color_stop(stops[0], 0.0),
                            gpui_kit::linear_color_stop(stops[1], 1.0),
                        ),
                    ))
                    .child(div().flex_1().w_full().bg(gpui_kit::linear_gradient(
                        180.0,
                        gpui_kit::linear_color_stop(stops[1], 0.0),
                        gpui_kit::linear_color_stop(stops[2], 1.0),
                    )))
                    .child(div().flex_1().w_full().rounded_bl(px(rail_radius)).bg(
                        gpui_kit::linear_gradient(
                            180.0,
                            gpui_kit::linear_color_stop(stops[2], 0.0),
                            gpui_kit::linear_color_stop(stops[3], 1.0),
                        ),
                    )),
            )
        } else {
            None
        };
        let nav_col = v_flex()
            .relative()
            .overflow_hidden()
            .w(px(rail_w))
            .h_full()
            .flex_shrink_0()
            .bg(s.rail_bg)
            .border_r_1()
            .border_color(s.divider)
            .rounded_l(px(rail_radius))
            .children(ambient)
            .child(
                v_flex()
                    .size_full()
                    .px(px(9.))
                    .pb(px(10.))
                    .child(
                        h_flex()
                            .h(px(SETTINGS_HEADER_H))
                            .flex_shrink_0()
                            .px(px(8.))
                            .items_center()
                            .child(
                                div()
                                    .text_size(px(15.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(s.text_strong)
                                    .child(crate::i18n::t("设置")),
                            ),
                    )
                    .child(
                        v_flex()
                            .id("set:nav")
                            .flex_1()
                            .min_h(px(0.))
                            .overflow_y_scrollbar()
                            .child(nav_list),
                    ),
            );

        // 右侧正文区
        let body = match active_tab {
            SettingsTab::Extension => self.render_settings_extension(cx),
            SettingsTab::General => self.render_settings_general(window, cx),
            SettingsTab::Shortcuts => self.render_settings_shortcuts(cx),
            SettingsTab::Reader => self.render_settings_reader(cx),
            SettingsTab::Translation => self.render_settings_translation(window, cx),
            SettingsTab::Storage => self.render_settings_storage(window, cx),
            SettingsTab::Migration => self.render_settings_migration(window, cx),
            SettingsTab::Connections => self.render_settings_connections(cx),
            SettingsTab::CloudSync => self.render_settings_cloud_sync(window, cx),
            SettingsTab::Agent => self.render_settings_agent(cx),
            SettingsTab::Advanced => self.render_settings_advanced(window, cx),
            SettingsTab::Guide => self.render_settings_guide(window, cx),
            SettingsTab::Feedback => self.render_settings_feedback(window, cx),
            SettingsTab::About => self.render_settings_about(cx),
        };

        let close_hover = self.hover_value("set:close");
        let right_pane = v_flex()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .bg(s.modal_bg)
            .rounded_r(px(crate::palette::inner_border_radius(
                crate::palette::RADIUS_DIALOG,
                1.0,
            )))
            .child(
                h_flex()
                    .h(px(SETTINGS_HEADER_H))
                    .flex_shrink_0()
                    .pr(px(18.))
                    .pl(px(24.))
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(s.text_strong)
                            .child(active_tab.label()),
                    )
                    .child(
                        div()
                            .id("set:close")
                            .flex_shrink_0()
                            .w(px(26.))
                            .h(px(26.))
                            .rounded(px(crate::palette::RADIUS_CONTROL))
                            .bg(alpha_mul(s.hover, close_hover))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .child(icon_el(
                                IconName::X,
                                14.,
                                mix(s.text2, s.text_strong, close_hover),
                            ))
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("set:close", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.close_settings(window, cx);
                                cx.notify();
                            })),
                    ),
            )
            .child(
                v_flex()
                    .id(("set:body-scroll", active_tab as usize))
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scrollbar()
                    .px(px(24.))
                    .pb(px(22.))
                    .child(body.flex_shrink_0()),
            );

        // 语言下拉展开时，点设置弹窗内其他区域只收起下拉，不关弹窗。
        let dialog = h_flex()
            .relative()
            .w(px(dialog_w))
            .h(px(dialog_h))
            .rounded(px(crate::palette::RADIUS_DIALOG))
            .overflow_hidden()
            .shadow(s.dialog_shadow.clone())
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, window, cx| {
                use crate::state::storage::{
                    SettingsOutsideDownAction, settings_outside_down_action,
                };
                match settings_outside_down_action(
                    event.button == MouseButton::Left,
                    this.storage.video_manager.open,
                    this.window_controls.settings_language_open,
                ) {
                    SettingsOutsideDownAction::Ignore
                    | SettingsOutsideDownAction::DelegateToVideoManager => return,
                    SettingsOutsideDownAction::CloseLanguageDropdown => {
                        cx.stop_propagation();
                        this.window_controls.settings_language_open = false;
                    }
                    SettingsOutsideDownAction::CloseSettingsOrOverlay => {
                        cx.stop_propagation();
                        if !this.dismiss_translation_settings_overlays() {
                            this.close_settings(window, cx);
                        }
                    }
                }
                cx.notify();
            }))
            .child(nav_col)
            .child(right_pane);

        let shortcut_input = self.window_controls.shortcut_search.clone();
        let proxy_host_input = self.proxy_host_input.clone();
        let proxy_port_input = self.proxy_port_input.clone();
        let feedback_input = self.feedback.description_input.clone();
        let ime_esc_consumed = self.window_controls.settings_ime_esc_consumed.clone();
        let mut overlay = crate::ui::shared::modal_shell::frame()
            // GPUI 先派发 Escape action，再派发 key_down：输入框组字态下的 Esc
            // 会先被 InputState unmark，到 key_down 时 is_composing 已变 false，
            // 因此在 action capture 阶段提前记下，避免误清搜索词或误关设置。
            .capture_action::<Escape>(move |_, _, cx| {
                let composing = shortcut_input.read(cx).is_composing()
                    || proxy_host_input
                        .as_ref()
                        .is_some_and(|input| input.read(cx).is_composing())
                    || proxy_port_input
                        .as_ref()
                        .is_some_and(|input| input.read(cx).is_composing())
                    || feedback_input
                        .as_ref()
                        .is_some_and(|input| input.read(cx).is_composing());
                if composing {
                    ime_esc_consumed.set(true);
                }
            })
            // 设置内搜索框或代理输入框拿到焦点时，Esc / ⌘, 沿焦点链先到这一层：
            // 吞掉事件避免与根 handle_key 双重触发，并复用同一套关闭逻辑。
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if this.storage.video_manager.open {
                    cx.stop_propagation();
                    this.handle_video_manager_key(ev, window, cx);
                    return;
                }
                if this.storage.confirm.is_some() {
                    cx.stop_propagation();
                    this.handle_storage_confirm_key(ev, window, cx);
                    return;
                }
                if this.window_controls.shortcut_recording.is_some()
                    || this.window_controls.shortcut_conflict.is_some()
                    || this.window_controls.shortcut_recording_error.is_some()
                {
                    return;
                }
                let key = ev.keystroke.key.as_str();
                if key == "escape" {
                    cx.stop_propagation();
                    let ime_consumed = this
                        .window_controls
                        .settings_ime_esc_consumed
                        .replace(false);
                    if !ev.is_held {
                        this.handle_settings_escape(ime_consumed, window, cx);
                    }
                } else if this.shortcut_matches("settings.open", key, ev.keystroke.modifiers) {
                    cx.stop_propagation();
                    this.close_settings(window, cx);
                    cx.notify();
                }
            }))
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .child(crate::ui::shared::modal_shell::backdrop(hsla(
                0.,
                0.,
                0.04,
                if p.is_dark { 0.42 } else { 0.30 },
            )))
            .child(crate::ui::shared::modal_shell::centered().child(dialog));
        // 语言下拉是脱离文档流的顶层浮层：归一化遮罩盖住整个设置窗，点其他任何
        // 位置（含触发框、页头、选项卡）都只收起下拉；浮层本身由 deferred 画在其上。
        if self.window_controls.settings_language_open {
            overlay = overlay.child(div().absolute().inset_0().occlude().on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    #[cfg(feature = "devtools")]
                    {
                        this.dev_dirty = true;
                    }
                    this.window_controls.settings_language_open = false;
                    cx.notify();
                }),
            ));
        }
        if active_tab == SettingsTab::Shortcuts
            && let Some(conflict) = self.window_controls.shortcut_conflict.clone()
        {
            overlay = overlay.child(self.render_shortcut_conflict_modal(&s, &conflict, cx));
        }
        if self.storage.confirm.is_some() {
            overlay = overlay.child(self.render_storage_confirm_modal(&s, cx));
        }
        if self.storage.video_manager.open { overlay = overlay.child(self.render_video_manager_modal(window, cx)); }
        Some(overlay)
    }

    /// 改键冲突确认窗（场景 52）：居中确认卡，Esc / 点外取消，Enter / 主按钮「替换」。
    fn render_shortcut_conflict_modal(
        &mut self,
        s: &SettingsStyle,
        conflict: &crate::keymap::PendingConflict,
        cx: &mut Context<Self>,
    ) -> Div {
        let platform = crate::platform::caps();
        let keys = conflict.chord.label(platform);
        let old_label = crate::keymap::find_command(conflict.conflict_id)
            .map(|spec| crate::i18n::t(spec.label).to_string())
            .unwrap_or_default();
        let new_label = crate::keymap::find_command(conflict.command_id)
            .map(|spec| crate::i18n::t(spec.label).to_string())
            .unwrap_or_default();
        let body = crate::i18n::tf(
            "{keys} 正用于「{old}」。替换后将用于「{new}」。",
            &[("keys", keys), ("old", old_label), ("new", new_label)],
        );
        let cancel_key = "set:conflict:cancel";
        let replace_key = "set:conflict:replace";
        let cancel_hover = self.hover_value(cancel_key);
        let replace_hover = self.hover_value(replace_key);
        let cancel_btn = button_shell(
            s,
            cancel_key,
            SettingsButtonKind::Secondary,
            cancel_hover,
            true,
        )
        .child(crate::i18n::t("取消"))
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target(cancel_key, if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            cx.stop_propagation();
            this.dismiss_shortcut_conflict(cx);
            this.grid_focus.focus(window, cx);
            cx.notify();
        }));
        let replace_btn = button_shell(
            s,
            replace_key,
            SettingsButtonKind::Primary,
            replace_hover,
            true,
        )
        .child(crate::i18n::t("替换"))
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target(replace_key, if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            cx.stop_propagation();
            this.confirm_shortcut_conflict(cx);
            this.grid_focus.focus(window, cx);
            cx.notify();
        }));
        let card = v_flex()
            .w(px(380.))
            .rounded(px(14.))
            .bg(s.modal_bg)
            .shadow(s.dialog_shadow.clone())
            .border_1()
            .border_color(s.border_soft)
            .px(px(18.))
            .pt(px(16.))
            .pb(px(14.))
            .gap(px(8.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(s.text_strong)
                    .child(crate::i18n::t("替换已有快捷键？")),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .line_height(relative(1.5))
                    .text_color(s.text2)
                    .child(body),
            )
            .child(
                h_flex()
                    .w_full()
                    .pt(px(6.))
                    .items_center()
                    .justify_end()
                    .gap(px(8.))
                    .child(cancel_btn)
                    .child(replace_btn),
            );
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(hsla(
                0.,
                0.,
                0.,
                if self.palette.is_dark { 0.34 } else { 0.18 },
            ))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.dismiss_shortcut_conflict(cx);
                    this.grid_focus.focus(window, cx);
                    cx.notify();
                }),
            )
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(card)
    }
}
