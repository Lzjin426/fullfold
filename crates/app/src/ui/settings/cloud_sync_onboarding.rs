//! 设置 → 云同步：入口首屏与连接表单（WebDAV / S3）。

use fullfold_core::CloudSyncProvider;
use gpui_kit::component::input::{Input, InputState};

use crate::bg::Job;
use crate::palette::mix;

use super::cloud_sync::*;
use crate::state::cloud_sync::{DEFAULT_CLOUD_PREFIX, apply_form_example};
use super::rows::*;
use super::*;

const WEBDAV_PRESETS: [(&str, &str); 4] = [
    ("坚果云", "https://dav.jianguoyun.com/dav/"),
    ("Nextcloud", "https://cloud.example.com/remote.php/dav/files/alice/"),
    ("群晖", "https://nas.example.com:5006/"),
    ("AList", "https://files.example.com/dav/"),
];

const S3_PRESETS: [(&str, &str, &str); 2] = [
    ("Cloudflare R2", "", "auto"),
    ("MinIO", "https://storage.example.com:9000", "us-east-1"),
];

const CLOUD_FORM_VIEWPORT_H: f32 = 460.0;

impl AppView {
    /// 首页服务商卡片点击后进入连接表单；清空本轮密钥显示状态。
    pub(super) fn cloud_start_provider(
        &mut self,
        provider: CloudSyncProvider,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cloud_sync.show_secret = false;
        self.cloud_sync_start_provider(provider, window, cx);
    }

    pub(super) fn render_cloud_home(
        &mut self,
        s: &SettingsStyle,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let hero = h_flex()
            .w_full()
            .items_start()
            .gap(px(16.))
            .pt(px(6.))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(5.))
                    .child(cloud_heading(s, ct("连接云存储")))
                    .child(cloud_note(
                        s,
                        ct("连接后确认要同步的图库。第二台电脑请使用第一台的云存储位置，包括相同的同步目录或对象前缀。"),
                    )),
            )
            .child(cloud_icon_tile(&p, s, IconName::Cloud, 42.));
        let cards = h_flex()
            .w_full()
            .items_stretch()
            .gap(px(12.))
            .child(self.cloud_service_card(
                &p,
                s,
                "set:conn:cloud:pick-webdav",
                CloudSyncProvider::WebDav,
                IconName::Cloud,
                ct("WebDAV 网盘"),
                ct("用网盘地址和账号连接"),
                cx,
            ))
            .child(self.cloud_service_card(
                &p,
                s,
                "set:conn:cloud:pick-s3",
                CloudSyncProvider::S3,
                IconName::Grid2x2,
                ct("S3 兼容对象存储"),
                ct("用存储桶和访问密钥连接"),
                cx,
            ));
        cloud_page_stack()
            .child(hero)
            .child(self.cloud_local_library_block(s))
            .child(cards)
            .child(self.cloud_scope_block(s, cx))
    }

    fn cloud_fill_example(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let provider = self.cloud_sync.provider;
        apply_form_example(
            provider,
            &mut self.cloud_sync.endpoint,
            &mut self.cloud_sync.bucket,
            &mut self.cloud_sync.region,
            &mut self.cloud_sync.username,
            &mut self.cloud_sync.secret,
            &mut self.cloud_sync.prefix,
        );
        self.cloud_sync_invalidate_form_checks();
        self.sync_cloud_sync_inputs(window, cx);
        cx.notify();
    }

    fn cloud_presets_block(
        &mut self,
        s: &SettingsStyle,
        allow_fill: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let open = self.cloud_sync.presets_open;
        let provider = self.cloud_sync.provider;
        let id = "set:conn:cloud:presets";
        let hover = self.hover_value(id);
        let header = h_flex()
            .id(id)
            .w_full()
            .items_center()
            .gap(px(9.))
            .py(px(10.))
            .cursor_pointer()
            .child(icon_el(IconName::Info, 15., s.text2))
            .child(
                div()
                    .flex_1()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.text_strong)
                    .child(ct("常见服务填法")),
            )
            .child(icon_el(
                if open {
                    IconName::ChevronUp
                } else {
                    IconName::ChevronDown
                },
                13.,
                s.text3,
            ));
        let header = cloud_keyboard_control(header, self.palette.accent, true)
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                this.set_hover_target(id, if *hovered { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.cloud_sync.presets_open = !this.cloud_sync.presets_open;
                cx.notify();
            }));
        let mut surface = v_flex()
            .w_full()
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(mix(s.group_bg, s.control_bg, hover))
            .px(px(14.))
            .child(header);
        if open {
            let desc = if provider == CloudSyncProvider::S3 {
                ct("「使用示例」只填区域；R2 端点留空，请从 Dashboard 复制实际 S3 API 地址；「填入占位示例」只补空白字段，不覆盖已填内容。")
            } else {
                ct("「使用示例」只填服务地址；「填入占位示例」只补空白字段，不覆盖已填内容。账号和应用密码请按实际服务修改。")
            };
            let mut body = v_flex()
                .w_full()
                .gap(px(4.))
                .pb(px(10.))
                .child(cloud_note(s, desc));
            if allow_fill {
                let fill_id = "set:conn:cloud:fill-example";
                let fill_enabled = !self.cloud_sync.test.pending
                    && !self.cloud_sync.run.pending
                    && !self.cloud_sync.inspect_pending;
                body = body.child(
                    h_flex().w_full().flex_wrap().justify_end().gap(px(8.)).child(
                        self.cloud_hover_button(
                            s,
                            fill_id,
                            SettingsButtonKind::Ghost,
                            ct("填入占位示例"),
                            fill_enabled,
                            cx,
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            if this.cloud_sync.test.pending
                                || this.cloud_sync.run.pending
                                || this.cloud_sync.inspect_pending
                            {
                                return;
                            }
                            this.cloud_fill_example(window, cx);
                        })),
                    ).child(
                        self.cloud_hover_button(
                            s,
                            "set:conn:cloud:test-only",
                            SettingsButtonKind::Ghost,
                            ct("仅检查连接"),
                            fill_enabled,
                            cx,
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.cloud_sync_test_connection(false, cx);
                        })),
                    ),
                );
            }
            match provider {
                CloudSyncProvider::WebDav => {
                    for (index, (name, url)) in WEBDAV_PRESETS.into_iter().enumerate() {
                        let btn_id = format!("set:conn:cloud:sample-webdav-{index}");
                        let hover_id = btn_id.clone();
                        let hover = self.hover_value(&btn_id);
                        let url_owned = url.to_string();
                        body = body.child(
                            h_flex()
                                .w_full()
                                .items_center()
                                .gap(px(10.))
                                .py(px(4.))
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .child(
                                            div()
                                                .text_size(px(12.5))
                                                .text_color(s.text_strong)
                                                .child(ct(name)),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w(px(0.))
                                                .whitespace_normal()
                                                .text_size(px(11.5))
                                                .text_color(s.text2)
                                                .child(url_owned.clone()),
                                        ),
                                )
                                .child(
                                    ghost_button(s, &btn_id, ct("使用示例"), hover)
                                        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                                            this.set_hover_target(
                                                &hover_id,
                                                if *hovered { 1. } else { 0. },
                                            );
                                            cx.notify();
                                        }))
                                        .on_click(cx.listener(
                                            move |this, _: &ClickEvent, window, cx| {
                                                this.cloud_sync_apply_provider_preset(
                                                    &url_owned,
                                                    None,
                                                    window,
                                                    cx,
                                                );
                                            },
                                        )),
                                ),
                        );
                    }
                }
                CloudSyncProvider::S3 => {
                    for (index, (name, endpoint, region)) in S3_PRESETS.into_iter().enumerate() {
                        let btn_id = format!("set:conn:cloud:sample-s3-{index}");
                        let hover_id = btn_id.clone();
                        let hover = self.hover_value(&btn_id);
                        let endpoint_owned = endpoint.to_string();
                        let region_owned = region.to_string();
                        body = body.child(
                            h_flex()
                                .w_full()
                                .items_center()
                                .gap(px(10.))
                                .py(px(4.))
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .child(
                                            div()
                                                .text_size(px(12.5))
                                                .text_color(s.text_strong)
                                                .child(ct(name)),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w(px(0.))
                                                .whitespace_normal()
                                                .text_size(px(11.5))
                                                .text_color(s.text2)
                                                .child(format!("{endpoint} · {region}")),
                                        ),
                                )
                                .child(
                                    ghost_button(s, &btn_id, ct("使用示例"), hover)
                                        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                                            this.set_hover_target(
                                                &hover_id,
                                                if *hovered { 1. } else { 0. },
                                            );
                                            cx.notify();
                                        }))
                                        .on_click(cx.listener(
                                            move |this, _: &ClickEvent, window, cx| {
                                                this.cloud_sync_apply_provider_preset(
                                                    &endpoint_owned,
                                                    Some(&region_owned),
                                                    window,
                                                    cx,
                                                );
                                            },
                                        )),
                                ),
                        );
                    }
                }
            }
            surface = surface.child(cloud_divider(s)).child(body);
        }
        surface
    }

    fn cloud_advanced_location_block(
        &mut self,
        s: &SettingsStyle,
        provider: CloudSyncProvider,
        input: &gpui_kit::Entity<InputState>,
        busy: bool,
        reconnect: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let open = self.cloud_sync.advanced_open || reconnect;
        let id = "set:conn:cloud:advanced-toggle";
        let hover = self.hover_value(id);
        let bg = mix(s.group_bg, s.control_bg, hover);
        let summary = h_flex()
            .id(id)
            .w_full()
            .items_center()
            .gap(px(9.))
            .py(px(10.))
            .cursor_pointer()
            .child(icon_el(IconName::Wrench, 14., s.text2))
            .child(
                div()
                    .flex_1()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(s.text_strong)
                    .child(ct("高级 / 手动指定云端位置")),
            )
            .child(icon_el(
                if open {
                    IconName::ChevronUp
                } else {
                    IconName::ChevronDown
                },
                13.,
                s.text3,
            ));
        let summary = cloud_keyboard_control(summary, self.palette.accent, true)
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                this.set_hover_target(id, if *hovered { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.cloud_sync.advanced_open = !this.cloud_sync.advanced_open;
                cx.notify();
            }));
        let mut surface = v_flex()
            .w_full()
            .min_w(px(0.))
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(bg)
            .px(px(14.))
            .child(summary);
        if open {
            let label = match provider {
                CloudSyncProvider::WebDav => ct("同步目录"),
                CloudSyncProvider::S3 => ct("对象前缀 · Prefix"),
            };
            let note = match provider {
                CloudSyncProvider::WebDav => ct("这里的同步目录是云端存这个图库的文件夹名，不是本机图库名，不要求和图库同名；只在需要精确目录或权限范围较窄时填写。同一账号多个图库请填不同目录；已连接后修改它不会搬家。"),
                CloudSyncProvider::S3 => ct("这里的对象前缀是云端存这个图库的路径，不是本机图库名，不要求和图库同名；只在需要精确前缀或权限范围较窄时填写。同一账号多个图库请填不同前缀；已连接后修改它不会搬家。"),
            };
            let input_el = cloud_input_element(s, input, busy);
            let mut panel = v_flex()
                .w_full()
                .min_w(px(0.))
                .gap(px(5.))
                .py(px(10.))
                .child(
                    div()
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(s.text)
                        .child(label),
                )
                .child(input_el)
                .child(cloud_note(s, note));
            if provider == CloudSyncProvider::WebDav {
                let checked = self.cloud_sync.manual_exact_root;
                let root_id = "set:conn:cloud:advanced-root";
                let hover = self.hover_value(root_id);
                let row = h_flex()
                    .id(root_id)
                    .w_full()
                    .min_w(px(0.))
                    .items_start()
                    .gap(px(9.))
                    .py(px(8.))
                    .px(px(8.))
                    .rounded(px(8.))
                    .bg(mix(s.group_bg, s.control_bg, hover))
                    .cursor_pointer()
                    .child(crate::ui::widgets::checkbox_visual(checked, &self.palette))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(s.text)
                                    .child(ct("使用服务地址根目录")),
                            )
                            .child(cloud_note(
                                s,
                                ct("服务地址本身就是一份 Fullfold 云端图库（旧版直接放在根目录）时勾选；不必填写同步目录名。"),
                            )),
                    );
                let row = cloud_keyboard_control(row, self.palette.accent, !busy)
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        this.set_hover_target(root_id, if *hovered { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        if this.cloud_sync.test.pending
                            || this.cloud_sync.inspect_pending
                            || this.cloud_sync.run.pending
                        {
                            return;
                        }
                        let next = !this.cloud_sync.manual_exact_root;
                        this.cloud_sync.manual_exact_root = next;
                        if next {
                            this.cloud_sync.manual_location = true;
                            this.cloud_sync.prefix.clear();
                        } else {
                            this.cloud_sync.manual_location = this.cloud_sync.reconnect_mode;
                        }
                        this.cloud_sync_invalidate_form_checks();
                        this.sync_cloud_sync_inputs(window, cx);
                        cx.notify();
                    }));
                panel = panel.child(row);
            }
            surface = surface.child(cloud_divider(s)).child(panel);
        }
        surface
    }

    pub(super) fn render_cloud_form(
        &mut self,
        s: &SettingsStyle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        self.ensure_cloud_sync_inputs(window, cx);
        let p = self.palette;
        let inputs = self.cloud_sync.inputs.clone().expect("云同步输入框已创建");
        let provider = self.cloud_sync.provider;
        let reconnect = self.cloud_sync.reconnect_mode;
        let test_pending = self.cloud_sync.test.pending;
        let inspect_pending = self.cloud_sync.inspect_pending;
        let run_pending = self.cloud_sync.run.pending;
        let busy = test_pending || inspect_pending || run_pending;
        let test_result = self.cloud_sync.test.result.clone();
        let inspect_error = self.cloud_sync.inspect_error.clone();
        let run_error = self.cloud_sync.run.error.clone();
        let credential_notice = self.cloud_sync.credential_notice.clone();
        let credential_error = self.cloud_sync.credential_error.clone();
        let reconnect_confirm = self.cloud_sync.reconnect_confirm_secure;
        let progress = self.cloud_sync.run.progress.clone();

        let title = if reconnect {
            ct("重新连接云端图库")
        } else {
            match provider {
                CloudSyncProvider::WebDav => ct("连接 WebDAV 网盘"),
                CloudSyncProvider::S3 => ct("连接 S3 兼容对象存储"),
            }
        };
        let subtitle = if reconnect {
            ctf(
                "服务商已锁定为 {}；测试只读取云端，不会修改已有图库。",
                &[("0", provider_label(provider))],
            )
        } else {
            ct("继续后会只读检查连接和同步位置，再确认这台电脑要同步哪份图库。")
        };
        let icon = match provider {
            CloudSyncProvider::WebDav => IconName::Cloud,
            CloudSyncProvider::S3 => IconName::Grid2x2,
        };
        let header = h_flex()
            .w_full()
            .items_center()
            .gap(px(11.))
            .child(cloud_icon_tile(&p, s, icon, 38.))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(2.))
                    .child(cloud_heading(s, title))
                    .child(cloud_note(s, subtitle)),
            );

        let mut fields = v_flex().w_full().gap(px(10.));
        match provider {
            CloudSyncProvider::WebDav => {
                let endpoint = self.cloud_form_field(
                    s,
                    ct("服务地址"),
                    cloud_input_element(s, &inputs.endpoint, busy),
                );
                let username = self.cloud_form_field(
                    s,
                    ct("账号"),
                    cloud_input_element(s, &inputs.username, busy),
                );
                let secret = self.cloud_secret_field(
                    s,
                    ct("密码 / 应用密码"),
                    &inputs.secret,
                    busy,
                    cx,
                );
                fields = fields
                    .child(endpoint)
                    .child(h_flex().w_full().items_start().gap(px(12.)).child(username).child(secret));
            }
            CloudSyncProvider::S3 => {
                let endpoint = self.cloud_form_field(
                    s,
                    ct("服务端点 · Endpoint"),
                    cloud_input_element(s, &inputs.endpoint, busy),
                );
                let bucket = self.cloud_form_field(
                    s,
                    ct("存储桶 · Bucket"),
                    cloud_input_element(s, &inputs.bucket, busy),
                );
                let region = self.cloud_form_field(
                    s,
                    ct("区域 · Region"),
                    cloud_input_element(s, &inputs.region, busy),
                );
                let key = self.cloud_form_field(
                    s,
                    ct("访问密钥 ID · Access Key"),
                    cloud_input_element(s, &inputs.username, busy),
                );
                let secret = self.cloud_secret_field(
                    s,
                    ct("访问密钥 · Secret Key"),
                    &inputs.secret,
                    busy,
                    cx,
                );
                fields = fields
                    .child(endpoint)
                    .child(h_flex().w_full().items_start().gap(px(12.)).child(bucket).child(region))
                    .child(h_flex().w_full().items_start().gap(px(12.)).child(key).child(secret));
            }
        }

        let provider_help = self.cloud_provider_help_block(s, provider, cx);
        let advanced = self.cloud_advanced_location_block(
            s,
            provider,
            &inputs.prefix,
            busy,
            reconnect,
            window,
            cx,
        );
        let mut content = v_flex()
            .w_full()
            .gap(px(10.))
            .child(header)
            .children((!reconnect).then(|| self.cloud_paste_connection_button(s, !busy, cx)))
            .child(fields)
            .child(provider_help)
            .child(advanced)
            .child(self.cloud_presets_block(s, !reconnect, cx));
        if reconnect_confirm {
            let cancel_id = "set:conn:cloud:reconnect-secure-cancel";
            let confirm_id = "set:conn:cloud:reconnect-secure-confirm";
            content = content.child(
                cloud_confirm_card(s)
                    .child(cloud_strong(s, ct("更新系统保存的凭据？")))
                    .child(cloud_note(
                        s,
                        ct("确认后使用新凭据重连，并替换本机保存的旧凭据。"),
                    ))
                    .child(
                        h_flex()
                            .w_full()
                            .justify_end()
                            .gap(px(8.))
                            .child(
                                self.cloud_hover_button(
                                    s,
                                    cancel_id,
                                    SettingsButtonKind::Ghost,
                                    ct("取消"),
                                    true,
                                    cx,
                                )
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.cloud_sync_cancel_reconnect_confirm(cx);
                                })),
                            )
                            .child(
                                self.cloud_hover_button(
                                    s,
                                    confirm_id,
                                    SettingsButtonKind::Primary,
                                    ct("更新并重连"),
                                    !run_pending,
                                    cx,
                                )
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.cloud_sync_confirm_reconnect_submit(cx);
                                })),
                            ),
                    ),
            );
        }

        let status_line: Option<(String, Hsla)> = if test_pending {
            Some((ct("正在只读测试连接…"), s.text2))
        } else if inspect_pending {
            Some((ct("正在检查云端位置…"), s.text2))
        } else if let Some(error) = test_result.clone().and_then(|result| result.err()) {
            Some((error, s.danger))
        } else if let Some(error) = inspect_error {
            Some((error, s.danger))
        } else if let Some(error) = run_error {
            Some((error, s.danger))
        } else if let Some(notice) = credential_notice {
            Some((notice, s.danger))
        } else if let Some(error) = credential_error {
            Some((error, s.danger))
        } else if matches!(test_result, Some(Ok(()))) {
            Some((ct("连接测试通过（只读，未写入云端）"), s.ok_dot))
        } else {
            None
        };
        let status_slot = h_flex()
            .flex_1()
            .min_w(px(0.))
            .h(px(40.))
            .items_center()
            .overflow_hidden()
            .child(
                div()
                    .w_full()
                    .min_w(px(0.))
                    .whitespace_normal()
                    .text_size(px(12.))
                    .line_height(relative(1.4))
                    .text_color(status_line.as_ref().map(|(_, color)| *color).unwrap_or(s.text2))
                    .child(status_line.map(|(text, _)| text).unwrap_or_default()),
            );
        let passed = matches!(test_result, Some(Ok(())));
        let primary_label = if reconnect {
            if test_pending {
                ct("测试中…")
            } else if run_pending {
                ct("正在重新连接…")
            } else if passed {
                ct("重新连接")
            } else if matches!(test_result, Some(Err(_))) {
                ct("重新测试")
            } else {
                ct("测试连接")
            }
        } else if busy {
            ct("正在检查…")
        } else if self.cloud_sync.manual_location {
            ct("连接并检查指定位置")
        } else {
            ct("连接并继续")
        };
        let primary_enabled = !busy && !reconnect_confirm;
        let back_id = "set:conn:cloud:form-back";
        let primary_id = "set:conn:cloud:form-primary";
        let footer = v_flex()
            .id("set:conn:cloud:form-footer")
            .w_full()
            .flex_shrink_0()
            .gap(px(8.))
            .child(cloud_divider(s))
            .children((run_pending && reconnect).then(|| {
                cloud_progress_block(s, p.accent, progress.as_ref(), ct("正在重新连接…"))
                    .flex_shrink_0()
            }))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(8.))
                    .child(status_slot)
                    .child(
                        self.cloud_hover_button(
                            s,
                            back_id,
                            SettingsButtonKind::Secondary,
                            if reconnect { ct("取消") } else { ct("上一步") },
                            !run_pending,
                            cx,
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.cloud_sync_back_from_form(window, cx);
                        })),
                    )
                    .child(
                        self.cloud_hover_button(
                            s,
                            primary_id,
                            SettingsButtonKind::Primary,
                            primary_label,
                            primary_enabled,
                            cx,
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.cloud_sync_primary_form_action(cx);
                        })),
                    ),
            );

        let scroll_body = v_flex()
            .id("set:conn:cloud:form-scroll")
            .w_full()
            .min_w(px(0.))
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scrollbar()
            .pr(px(4.))
            .child(content);
        v_flex()
            .w_full()
            .min_w(px(0.))
            .h(px(CLOUD_FORM_VIEWPORT_H))
            .gap(px(10.))
            .pt(px(2.))
            .children((!reconnect).then(|| cloud_stepper(&p, s, 1)))
            .child(scroll_body)
            .child(footer)
    }
}
