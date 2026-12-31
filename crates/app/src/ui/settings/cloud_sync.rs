//! 设置 → 云同步：WebDAV / S3 连接、只读测试、确认后创建/加入、状态、自动同步与冲突原稿。

use fullfold_core::{CloudSyncAction, CloudSyncProgress, CloudSyncProvider};
use gpui_kit::component::input::{Input, InputState};

use super::rows::*;
use super::translation::{field_control_inset, field_line};
use super::*;
use crate::state::cloud_sync::CloudSyncInputs;

fn cloud_page(s: &SettingsStyle, rows: Vec<Div>) -> Div {
    v_flex()
        .gap(px(SECTION_GAP))
        .pt(px(4.))
        .child(group_rows(s, rows))
}

#[derive(Clone, Copy)]
enum CloudField {
    Endpoint,
    Bucket,
    Region,
    Prefix,
    Username,
    Secret,
    Token,
}

fn cloud_field_mut(
    state: &mut crate::state::cloud_sync::CloudSyncState,
    field: CloudField,
) -> &mut String {
    match field {
        CloudField::Endpoint => &mut state.endpoint,
        CloudField::Bucket => &mut state.bucket,
        CloudField::Region => &mut state.region,
        CloudField::Prefix => &mut state.prefix,
        CloudField::Username => &mut state.username,
        CloudField::Secret => &mut state.secret,
        CloudField::Token => &mut state.session_token,
    }
}

fn cloud_input_element(s: &SettingsStyle, input: &gpui_kit::Entity<InputState>) -> AnyElement {
    input_shell(s, ControlWidth::Auto)
        .w_full()
        .child(Input::new(input).appearance(false))
        .into_any_element()
}

pub(super) fn cloud_progress_text(progress: &CloudSyncProgress) -> String {
    match progress {
        CloudSyncProgress::Connecting => crate::i18n::t("正在验证连接并准备同步…").to_string(),
        CloudSyncProgress::Pulling => crate::i18n::t("正在拉取云端变更…").to_string(),
        CloudSyncProgress::Pushing { batch } => crate::i18n::tf(
            "正在上传本地变更（第 {} 批）…",
            &[("0", format!("{}", batch + 1))],
        ),
        CloudSyncProgress::RetryingBlocked => {
            crate::i18n::t("正在重试被隔离的超限条目…").to_string()
        }
    }
}

pub(super) fn cloud_action_label(action: CloudSyncAction) -> String {
    match action {
        CloudSyncAction::Create => crate::i18n::t("创建云端图库").to_string(),
        CloudSyncAction::Join => crate::i18n::t("加入已有云端图库").to_string(),
        CloudSyncAction::SyncNow => crate::i18n::t("连接并同步").to_string(),
        CloudSyncAction::RetryBlocked => crate::i18n::t("重试失败项").to_string(),
    }
}

/// 确认与已连接摘要共用的远端位置描述（含 S3 桶、区域与前缀，避免确认错桶/错前缀）。
pub(super) fn cloud_remote_location(
    provider: CloudSyncProvider,
    endpoint: &str,
    bucket: &str,
    region: &str,
    prefix: &str,
) -> String {
    match provider {
        CloudSyncProvider::WebDav => format!("WebDAV · {endpoint}"),
        CloudSyncProvider::S3 => crate::i18n::tf(
            "S3 · {} · 桶 {} · 区域 {} · 前缀 {}",
            &[
                ("0", endpoint.to_string()),
                ("1", bucket.to_string()),
                ("2", region.to_string()),
                ("3", prefix.to_string()),
            ],
        ),
    }
}

impl AppView {
    pub(super) fn cloud_sync_inputs_composing(&self, cx: &App) -> bool {
        self.cloud_sync.inputs.as_ref().is_some_and(|inputs| {
            [
                &inputs.endpoint,
                &inputs.bucket,
                &inputs.region,
                &inputs.prefix,
                &inputs.username,
                &inputs.secret,
                &inputs.session_token,
            ]
            .into_iter()
            .any(|input| input.read(cx).is_composing())
        })
    }

    pub(crate) fn ensure_cloud_sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cloud_sync.inputs.is_some() {
            return;
        }
        let endpoint_value = self.cloud_sync.endpoint.clone();
        let bucket_value = self.cloud_sync.bucket.clone();
        let region_value = self.cloud_sync.region.clone();
        let prefix_value = self.cloud_sync.prefix.clone();
        let username_value = self.cloud_sync.username.clone();
        let secret_value = self.cloud_sync.secret.clone();
        let token_value = self.cloud_sync.session_token.clone();
        let p_endpoint = crate::i18n::t("https://example.com/");
        let p_bucket = crate::i18n::t("存储桶名称");
        let p_region = "auto";
        let p_prefix = "fullfold";
        let p_username = crate::i18n::t("用户名 / Access Key ID");
        let p_secret = crate::i18n::t("密码 / Secret Key");
        let p_token = crate::i18n::t("会话令牌（可选）");
        macro_rules! make_input {
            ($value:expr, $placeholder:expr, $masked:expr) => {{
                let initial = $value;
                let placeholder = $placeholder;
                let masked = $masked;
                let w = &mut *window;
                cx.new(|cx| {
                    let mut state = InputState::new(w, cx).placeholder(placeholder);
                    if masked {
                        state = state.masked(true);
                    }
                    state.set_value(initial, w, cx);
                    state
                })
            }};
        }
        let inputs = CloudSyncInputs {
            endpoint: make_input!(endpoint_value, p_endpoint, false),
            bucket: make_input!(bucket_value, p_bucket, false),
            region: make_input!(region_value, p_region, false),
            prefix: make_input!(prefix_value, p_prefix, false),
            username: make_input!(username_value, p_username, false),
            secret: make_input!(secret_value, p_secret, true),
            session_token: make_input!(token_value, p_token, true),
        };
        let bindings = [
            (CloudField::Endpoint, inputs.endpoint.clone()),
            (CloudField::Bucket, inputs.bucket.clone()),
            (CloudField::Region, inputs.region.clone()),
            (CloudField::Prefix, inputs.prefix.clone()),
            (CloudField::Username, inputs.username.clone()),
            (CloudField::Secret, inputs.secret.clone()),
            (CloudField::Token, inputs.session_token.clone()),
        ];
        for (field, input) in bindings {
            let subscription = cx.observe(&input, move |this, input, cx| {
                let value = input.read(cx).value().to_string();
                let slot = cloud_field_mut(&mut this.cloud_sync, field);
                if *slot != value {
                    *slot = value;
                    this.cloud_sync.test.result = None;
                    this.cloud_sync.confirm_action = None;
                    this.cloud_sync.confirm_disconnect = false;
                    cx.notify();
                }
            });
            self.subscriptions.push(subscription);
        }
        self.cloud_sync.inputs = Some(inputs);
    }

    pub(crate) fn sync_cloud_sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(inputs) = self.cloud_sync.inputs.clone() else {
            return;
        };
        let values = [
            (inputs.endpoint, self.cloud_sync.endpoint.clone()),
            (inputs.bucket, self.cloud_sync.bucket.clone()),
            (inputs.region, self.cloud_sync.region.clone()),
            (inputs.prefix, self.cloud_sync.prefix.clone()),
            (inputs.username, self.cloud_sync.username.clone()),
            (inputs.secret, self.cloud_sync.secret.clone()),
            (inputs.session_token, self.cloud_sync.session_token.clone()),
        ];
        for (input, value) in values {
            if input.read(cx).value() != value {
                input.update(cx, |state, cx| state.set_value(value, window, cx));
            }
        }
    }

    pub(super) fn cloud_hover_button(
        &self,
        s: &SettingsStyle,
        id: &'static str,
        kind: SettingsButtonKind,
        label: String,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let hover = if enabled { self.hover_value(id) } else { 0.0 };
        button_shell(s, id, kind, hover, enabled)
            .child(label)
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                this.set_hover_target(id, if *hovered { 1. } else { 0. });
                cx.notify();
            }))
    }

    fn cloud_confirm_block(
        &self,
        s: &SettingsStyle,
        action: CloudSyncAction,
        cx: &mut Context<Self>,
    ) -> Div {
        let lib = self.lib.as_ref();
        let name = lib.map(|info| info.name.clone()).unwrap_or_default();
        let id = lib.map(|info| info.id.clone()).unwrap_or_default();
        let root = lib
            .map(|info| info.root.display().to_string())
            .unwrap_or_default();
        let remote = cloud_remote_location(
            self.cloud_sync.provider,
            self.cloud_sync.endpoint.trim(),
            self.cloud_sync.bucket.trim(),
            self.cloud_sync.region.trim(),
            self.cloud_sync.prefix.trim(),
        );
        let title = match action {
            CloudSyncAction::Create => crate::i18n::t("确认创建云端图库"),
            CloudSyncAction::Join => crate::i18n::t("确认加入已有云端图库"),
            CloudSyncAction::SyncNow => crate::i18n::t("确认连接并同步"),
            CloudSyncAction::RetryBlocked => crate::i18n::t("确认重试失败项"),
        };
        let scope = crate::i18n::t(
            "范围：当前图库的全部条目元数据（标题、标签、文件夹/收藏夹等）、文章正文，以及条目目录内的非视频附件（封面、图片、配图与离线页面等）。普通视频原件和实况照片的伴生视频不会上传（视频仅同步元数据，实况静图按普通图片同步）。不包含只读外部图库、iCloud 照片、本机设置、凭据或同步缓存。",
        );
        let direction = match action {
            CloudSyncAction::Create => crate::i18n::t(
                "方向：双向同步。先合入云端已有内容，再把本机变更分批上传；若远端属于其他图库会拒绝，不覆盖。",
            ),
            CloudSyncAction::Join => crate::i18n::t(
                "方向：加入已有云端图库并把云端内容拉取到当前空图库，不覆盖云端已有内容；若当前图库已有内容，会保留原图库并改用新建入口选择新的空位置下载云端图库；之后双向同步。",
            ),
            _ => crate::i18n::t(
                "方向：双向同步。先拉取云端变更，再分批上传本机变更；冲突会保留双方原稿。",
            ),
        };
        let cancel_id = "set:conn:cloud:confirm-cancel";
        let confirm_id = "set:conn:cloud:confirm-ok";
        let confirm_label = match action {
            CloudSyncAction::Create => crate::i18n::t("确认创建").to_string(),
            CloudSyncAction::Join => crate::i18n::t("确认加入").to_string(),
            _ => crate::i18n::t("确认连接并同步").to_string(),
        };
        let text = |text: String| {
            div()
                .w_full()
                .min_w(px(0.))
                .whitespace_normal()
                .text_size(px(11.5))
                .line_height(relative(1.4))
                .text_color(s.text2)
                .child(text)
        };
        let mut block = v_flex()
            .w_full()
            .rounded(px(CONTROL_RADIUS))
            .bg(s.control_bg)
            .p(px(10.))
            .gap(px(5.))
            .child(
                div()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(s.text_strong)
                    .child(title),
            )
            .child(text(crate::i18n::tf(
                "图库：{}（ID {}）",
                &[("0", name), ("1", id)],
            )))
            .child(text(crate::i18n::tf("位置：{}", &[("0", root)])))
            .child(text(crate::i18n::tf("远端：{}", &[("0", remote)])))
            .child(text(scope.to_string()))
            .child(text(direction.to_string()));
        if !self
            .cloud_sync
            .profile
            .as_ref()
            .is_some_and(|profile| profile.auto_sync)
        {
            block = block.child(text(
                crate::i18n::t("自动同步默认保持关闭；连接成功后不会自动保存凭据，可由你选择允许系统安全保存后再手动开启自动同步。").to_string(),
            ));
        }
        block.child(
            h_flex()
                .w_full()
                .justify_end()
                .gap(px(8.))
                .child(
                    self.cloud_hover_button(
                        s,
                        cancel_id,
                        SettingsButtonKind::Ghost,
                        crate::i18n::t("取消").to_string(),
                        true,
                        cx,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.cloud_sync_cancel_confirm(cx);
                    })),
                )
                .child(
                    self.cloud_hover_button(
                        s,
                        confirm_id,
                        SettingsButtonKind::Primary,
                        confirm_label,
                        true,
                        cx,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.cloud_sync_confirm_run(cx);
                    })),
                ),
        )
    }

    fn cloud_test_row(&mut self, s: &SettingsStyle, cx: &mut Context<Self>) -> Div {
        let can_test = self.cloud_sync.build_target().is_ok();
        let pending = self.cloud_sync.test.pending;
        let busy = self.cloud_sync.run.pending;
        let id = "set:conn:cloud:test";
        let label = if pending {
            crate::i18n::t("测试中…").to_string()
        } else {
            crate::i18n::t("测试连接").to_string()
        };
        let mut row = h_flex()
            .w_full()
            .items_center()
            .gap(px(8.))
            .pl(px(field_control_inset()))
            .pt(px(4.))
            .child(
                self.cloud_hover_button(
                    s,
                    id,
                    SettingsButtonKind::Secondary,
                    label,
                    can_test && !pending && !busy,
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.cloud_sync_test_connection(cx);
                })),
            );
        let result = self.cloud_sync.test.result.clone();
        let text = if pending {
            Some((crate::i18n::t("正在只读测试连接…").to_string(), s.text2))
        } else {
            match result {
                Some(Ok(())) => Some((
                    crate::i18n::t("连接成功（只读检查，未写入云端，未开启自动同步）").to_string(),
                    s.ok_dot,
                )),
                Some(Err(error)) => Some((error, self.palette.danger)),
                None => None,
            }
        };
        if let Some((text, color)) = text {
            row = row.child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .whitespace_normal()
                    .text_size(px(11.5))
                    .line_height(relative(1.4))
                    .text_color(color)
                    .child(text),
            );
        }
        row
    }

    fn cloud_form_rows(
        &mut self,
        window: &mut Window,
        s: &SettingsStyle,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        self.ensure_cloud_sync_inputs(window, cx);
        let inputs = self.cloud_sync.inputs.clone().expect("云同步输入框已创建");
        let provider = self.cloud_sync.provider;
        let locked_provider = self.cloud_sync.profile.is_some();
        let mut rows = Vec::new();
        let mut seg = neutral_seg(s);
        for (option, label, id) in [
            (CloudSyncProvider::WebDav, "WebDAV", "set:conn:cloud:webdav"),
            (CloudSyncProvider::S3, "S3", "set:conn:cloud:s3"),
        ] {
            let active = provider == option;
            let hover = self.hover_value(id);
            let mut control = neutral_seg_option(s, id, label, active, hover).on_hover(
                cx.listener(move |this, hovered: &bool, _, cx| {
                    this.set_hover_target(id, if *hovered { 1. } else { 0. });
                    cx.notify();
                }),
            );
            if !locked_provider {
                control = control.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if this.cloud_sync.provider != option {
                        this.cloud_sync.provider = option;
                        this.cloud_sync.test.result = None;
                        this.cloud_sync.confirm_action = None;
                        this.cloud_sync.confirm_disconnect = false;
                        cx.notify();
                    }
                }));
            }
            seg = seg.child(control);
        }
        rows.push(div().child(field_line(crate::i18n::t("同步方式"), s, seg)));
        if locked_provider {
            rows.push(div().pt(px(2.)).child(muted_note(
                s,
                crate::i18n::t("凭据默认仅保存在本次会话内存，不写入磁盘、图库或日志；关闭应用后需重新输入。连接成功后可由你选择允许系统安全保存，用于重启后自动同步。"),
            )));
        }
        let endpoint_el = cloud_input_element(s, &inputs.endpoint);
        rows.push(div().child(field_line(crate::i18n::t("服务地址"), s, endpoint_el)));
        match provider {
            CloudSyncProvider::WebDav => {
                let user_el = cloud_input_element(s, &inputs.username);
                let secret_el = cloud_input_element(s, &inputs.secret);
                rows.push(div().child(field_line(crate::i18n::t("用户名（可选）"), s, user_el)));
                rows.push(div().child(field_line(crate::i18n::t("密码"), s, secret_el)));
            }
            CloudSyncProvider::S3 => {
                let bucket_el = cloud_input_element(s, &inputs.bucket);
                let region_el = cloud_input_element(s, &inputs.region);
                let prefix_el = cloud_input_element(s, &inputs.prefix);
                let key_el = cloud_input_element(s, &inputs.username);
                let secret_el = cloud_input_element(s, &inputs.secret);
                let token_el = cloud_input_element(s, &inputs.session_token);
                rows.push(div().child(field_line(crate::i18n::t("存储桶"), s, bucket_el)));
                rows.push(div().child(field_line(crate::i18n::t("区域"), s, region_el)));
                rows.push(div().child(field_line(crate::i18n::t("对象前缀"), s, prefix_el)));
                rows.push(div().child(field_line("Access Key ID", s, key_el)));
                rows.push(div().child(field_line("Secret Key", s, secret_el)));
                rows.push(div().child(field_line(crate::i18n::t("会话令牌（可选）"), s, token_el)));
            }
        }
        if !locked_provider {
            rows.push(div().pt(px(2.)).child(muted_note(
                s,
                crate::i18n::t("凭据默认仅保存在本次会话内存，不写入磁盘、图库或日志；关闭应用后需重新输入。连接成功后可由你选择允许系统安全保存，用于重启后自动同步。"),
            )));
        }
        rows.push(self.cloud_test_row(s, cx));
        rows
    }

    pub(crate) fn render_settings_cloud_sync(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let s = SettingsStyle::dialog(p.is_dark);
        let disabled = crate::state::cloud_sync::cloud_sync_unavailable_reason(
            self.is_fake,
            self.lib.is_some(),
            self.quiet_gallery_active(),
            crate::state::cloud_sync::cloud_sync_is_web_demo(),
        )
        .map(crate::i18n::t);
        if let Some(reason) = disabled {
            return cloud_page(&s, vec![div().py(px(8.)).child(muted_note(&s, reason))]);
        }
        let connected = self.cloud_sync.is_connected();
        let mut rows = Vec::new();
        if connected {
            rows.extend(self.cloud_connected_rows(&s, window, cx));
        } else {
            let profile = self.cloud_sync.profile.clone();
            let active_none_with_profile = profile.is_some();
            if !active_none_with_profile {
                if self.cloud_sync.credential_deleting {
                    rows.push(div().py(px(4.)).child(muted_note(
                        &s,
                        crate::i18n::t("正在移除系统安全存储中的本机凭据…"),
                    )));
                }
                if let Some(error) = self.cloud_sync.credential_error.clone() {
                    rows.push(
                        div()
                            .py(px(4.))
                            .w_full()
                            .min_w(px(0.))
                            .whitespace_normal()
                            .text_size(px(11.5))
                            .line_height(relative(1.4))
                            .text_color(p.danger)
                            .child(error),
                    );
                }
            }
            if active_none_with_profile && self.cloud_sync.credential_restoring {
                rows.push(div().py(px(4.)).child(muted_note(
                    &s,
                    crate::i18n::t("正在从系统安全存储读取本图库凭据…"),
                )));
                return cloud_page(&s, rows);
            }
            if active_none_with_profile {
                if let Some(notice) = self.cloud_sync.credential_notice.clone() {
                    rows.push(
                        div()
                            .py(px(4.))
                            .w_full()
                            .min_w(px(0.))
                            .whitespace_normal()
                            .text_size(px(11.5))
                            .line_height(relative(1.4))
                            .text_color(p.danger)
                            .child(notice),
                    );
                }
                rows.push(div().py(px(4.)).child(muted_note(
                    &s,
                    crate::i18n::t("凭据默认仅保存在本次会话内存，重新输入后才能继续同步。已保存的连接范围与图库不会改变。"),
                )));
                if profile.as_ref().is_some_and(|profile| profile.auto_sync) {
                    rows.push(div().py(px(4.)).child(muted_note(
                        &s,
                        crate::i18n::t(
                            "自动同步已保存为开启；本会话重新连接前不会联网，连接成功后恢复。",
                        ),
                    )));
                }
                if let Some(error) = self.cloud_sync.credential_error.clone() {
                    rows.push(
                        div()
                            .py(px(4.))
                            .w_full()
                            .min_w(px(0.))
                            .whitespace_normal()
                            .text_size(px(11.5))
                            .line_height(relative(1.4))
                            .text_color(p.danger)
                            .child(error),
                    );
                }
            }
            rows.extend(self.cloud_form_rows(window, &s, cx));
            let op = self.cloud_sync.provider;
            let display = match op {
                CloudSyncProvider::WebDav => "WebDAV",
                CloudSyncProvider::S3 => "S3",
            };
            let mut intro = crate::i18n::tf(
                "尚未连接 · 将使用 {} 创建或加入云端图库",
                &[("0", display.to_string())],
            );
            if profile.is_some() {
                intro = crate::i18n::t("已保存连接配置 · 等待本次会话凭据").to_string();
            }
            rows.push(div().py(px(4.)).child(muted_note(&s, intro)));
            let busy = self.cloud_sync.run.pending || self.cloud_sync.test.pending;
            if self.cloud_sync.status.enabled {
                let id = "set:conn:cloud:connect-existing";
                let label = if profile.is_some() {
                    crate::i18n::t("重新连接并同步").to_string()
                } else {
                    crate::i18n::t("连接并同步").to_string()
                };
                rows.push(
                    div().py(px(4.)).child(
                        self.cloud_hover_button(
                            &s,
                            id,
                            SettingsButtonKind::Primary,
                            label,
                            !busy,
                            cx,
                        )
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.cloud_sync_begin_confirm(CloudSyncAction::SyncNow, cx);
                            },
                        )),
                    ),
                );
            } else {
                let create_id = "set:conn:cloud:create";
                let join_id = "set:conn:cloud:join";
                rows.push(
                    h_flex()
                        .py(px(4.))
                        .gap(px(8.))
                        .child(
                            self.cloud_hover_button(
                                &s,
                                create_id,
                                SettingsButtonKind::Primary,
                                crate::i18n::t("创建云端图库").to_string(),
                                !busy,
                                cx,
                            )
                            .on_click(cx.listener(
                                |this, _: &ClickEvent, _, cx| {
                                    this.cloud_sync_begin_confirm(CloudSyncAction::Create, cx);
                                },
                            )),
                        )
                        .child(
                            self.cloud_hover_button(
                                &s,
                                join_id,
                                SettingsButtonKind::Secondary,
                                crate::i18n::t("加入已有云端图库").to_string(),
                                !busy,
                                cx,
                            )
                            .on_click(cx.listener(
                                |this, _: &ClickEvent, _, cx| {
                                    this.cloud_sync_begin_confirm(CloudSyncAction::Join, cx);
                                },
                            )),
                        ),
                );
                rows.push(div().child(muted_note(
                    &s,
                    crate::i18n::t("只有空图库可以加入已有云端图库；非空图库会被安全拒绝，不写入云端。错库或损坏库头同样拒绝。"),
                )));
            }
            if let Some(action) = self.cloud_sync.confirm_action {
                rows.push(
                    div()
                        .py(px(4.))
                        .child(self.cloud_confirm_block(&s, action, cx)),
                );
            }
            if self.cloud_sync.run.pending {
                let progress = self
                    .cloud_sync
                    .run
                    .progress
                    .as_ref()
                    .map(cloud_progress_text)
                    .unwrap_or_else(|| {
                        cloud_action_label(
                            self.cloud_sync
                                .run
                                .action
                                .unwrap_or(CloudSyncAction::SyncNow),
                        )
                    });
                rows.push(div().py(px(4.)).child(muted_note(&s, progress)));
            }
            if let Some(error) = &self.cloud_sync.run.error {
                rows.push(
                    div()
                        .py(px(4.))
                        .w_full()
                        .min_w(px(0.))
                        .whitespace_normal()
                        .text_size(px(11.5))
                        .text_color(p.danger)
                        .child(error.clone()),
                );
            }
            if profile.is_some() {
                rows.push(
                    div()
                        .w_full()
                        .py(px(4.))
                        .child(self.cloud_conflicts_block(&s, window, cx)),
                );
            }
        }
        cloud_page(&s, rows)
    }
}
