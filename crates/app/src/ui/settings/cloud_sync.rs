//! 设置 → 云同步：页面路由、共享块（同步范围、步骤条、时间/大小格式）、输入框与状态文案。

use fullfold_core::{CloudSyncAction, CloudSyncProvider};
use gpui_kit::component::input::{Input, InputState};

use crate::palette::{Palette, mix};
use crate::state::cloud_sync::{CloudSyncPage, CloudSyncState};

use super::rows::*;
use super::*;
pub(super) use super::cloud_sync_progress::cloud_progress_block;
use crate::state::cloud_sync::{CloudSyncInputs, DEFAULT_CLOUD_PREFIX};

/// 动态中文辅助：新文案不新增静态词典 key。
pub(super) fn ct(text: &'static str) -> String {
    crate::i18n::t(text).to_string()
}

pub(super) fn ctf(template: &'static str, pairs: &[(&'static str, String)]) -> String {
    crate::i18n::tf(template, pairs)
}

pub(super) fn cloud_now_ms() -> i64 {
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

pub(super) fn format_cloud_time(ms: i64) -> String {
    let Some(dt) = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(ms) else {
        return ms.to_string();
    };
    let local = dt.with_timezone(&chrono::Local);
    let today = chrono::Local::now().date_naive();
    if local.date_naive() == today {
        format!("今天 {}", local.format("%H:%M"))
    } else {
        local.format("%Y-%m-%d %H:%M").to_string()
    }
}

pub(super) fn format_cloud_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    let value = bytes as f64;
    if value >= MB {
        format!("{:.1} MB", value / MB)
    } else if value >= KB {
        format!("{:.1} KB", value / KB)
    } else {
        format!("{bytes} 字节")
    }
}

pub(super) fn cloud_action_label(action: CloudSyncAction) -> String {
    match action {
        CloudSyncAction::Create => ct("正在创建云端图库…"),
        CloudSyncAction::Join => ct("正在加入已有云端图库…"),
        CloudSyncAction::SyncNow => ct("正在连接并同步…"),
        CloudSyncAction::RetryBlocked => ct("正在重试失败项…"),
    }
}

pub(super) fn provider_label(provider: CloudSyncProvider) -> String {
    match provider {
        CloudSyncProvider::WebDav => ct("WebDAV 网盘"),
        CloudSyncProvider::S3 => ct("S3 兼容对象存储"),
    }
}

pub(super) fn cloud_library_location_text(
    provider: CloudSyncProvider,
    bucket: &str,
    prefix: &str,
) -> String {
    let prefix = crate::state::cloud_sync::cloud_remote_prefix(provider, prefix);
    match provider {
        CloudSyncProvider::WebDav => {
            if prefix.is_empty() {
                ct("云端目录：服务地址根目录")
            } else {
                ctf("云端目录：{}", &[("0", prefix)])
            }
        }
        CloudSyncProvider::S3 => {
            if prefix.is_empty() {
                ctf("存储桶：{} · 根目录", &[("0", bucket.to_owned())])
            } else {
                ctf(
                    "存储桶：{} · 对象前缀：{}",
                    &[("0", bucket.to_owned()), ("1", prefix)],
                )
            }
        }
    }
}

pub(super) fn cloud_remote_location_line(
    s: &SettingsStyle,
    provider: CloudSyncProvider,
    bucket: &str,
    prefix: &str,
) -> Div {
    cloud_note(s, cloud_library_location_text(provider, bucket, prefix))
}

pub(super) fn cloud_page_stack() -> Div {
    v_flex().w_full().min_w(px(0.)).gap(px(14.)).pt(px(2.))
}

pub(super) fn cloud_stepper(p: &Palette, s: &SettingsStyle, current: u8) -> Div {
    let steps = ["连接云存储", "选择云端图库", "确认同步图库"];
    let mut row = h_flex().items_center().gap(px(6.));
    for (index, label) in steps.into_iter().enumerate() {
        if index > 0 {
            row = row.child(icon_el(IconName::ChevronRight, 11., s.text3));
        }
        let step = (index + 1) as u8;
        let active = step == current;
        row = row.child(
            div()
                .text_size(px(11.5))
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if active { p.accent } else { s.text2 })
                .child(ct(label)),
        );
    }
    h_flex().w_full().justify_end().child(row)
}

pub(super) fn cloud_keyboard_control(
    control: Stateful<Div>,
    accent: Hsla,
    enabled: bool,
) -> Stateful<Div> {
    control.when(enabled, |control| {
        control
            .focusable()
            .tab_index(0)
            .focus_visible(move |style| style.shadow(crate::ui::shared::pill::focus_ring(accent)))
    })
}

pub(super) fn cloud_icon_tile(
    p: &Palette,
    _s: &SettingsStyle,
    icon: IconName,
    size: f32,
) -> Div {
    div()
        .w(px(size))
        .h(px(size))
        .flex_shrink_0()
        .rounded(px(10.))
        .bg(p.accent_soft)
        .flex()
        .items_center()
        .justify_center()
        .child(icon_el(icon, (size * 0.52).max(14.), p.accent))
}

pub(super) fn cloud_note(s: &SettingsStyle, text: impl Into<String>) -> Div {
    div()
        .w_full()
        .min_w(px(0.))
        .whitespace_normal()
        .text_size(px(12.))
        .line_height(relative(1.45))
        .text_color(s.text2)
        .child(text.into())
}

pub(super) fn cloud_danger(s: &SettingsStyle, text: impl Into<String>) -> Div {
    div()
        .w_full()
        .min_w(px(0.))
        .whitespace_normal()
        .text_size(px(12.))
        .line_height(relative(1.45))
        .text_color(s.danger)
        .child(text.into())
}

pub(super) fn cloud_good(s: &SettingsStyle, text: impl Into<String>) -> Div {
    div()
        .w_full()
        .min_w(px(0.))
        .whitespace_normal()
        .text_size(px(12.))
        .line_height(relative(1.45))
        .text_color(s.ok_dot)
        .child(text.into())
}

pub(super) fn cloud_strong(s: &SettingsStyle, text: impl Into<String>) -> Div {
    div()
        .text_size(px(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(s.text_strong)
        .child(text.into())
}

pub(super) fn cloud_heading(s: &SettingsStyle, text: impl Into<String>) -> Div {
    div()
        .text_size(px(15.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(s.text_strong)
        .child(text.into())
}

pub(super) fn cloud_surface(s: &SettingsStyle) -> Div {
    group_surface(s).w_full().min_w(px(0.))
}

pub(super) fn cloud_divider(s: &SettingsStyle) -> Div {
    div().w_full().h(px(1.)).flex_shrink_0().bg(s.divider)
}

pub(super) fn cloud_confirm_card(s: &SettingsStyle) -> Div {
    v_flex()
        .w_full()
        .min_w(px(0.))
        .rounded(px(CONTROL_RADIUS))
        .bg(s.control_bg)
        .p(px(10.))
        .gap(px(6.))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CloudField {
    Endpoint,
    Bucket,
    Region,
    Prefix,
    Username,
    Secret,
    Token,
}

fn cloud_field_mut(state: &mut CloudSyncState, field: CloudField) -> &mut String {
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

pub(super) fn cloud_input_element(
    s: &SettingsStyle,
    input: &gpui_kit::Entity<InputState>,
    disabled: bool,
) -> AnyElement {
    input_shell(s, ControlWidth::Auto)
        .w_full()
        .child(Input::new(input).appearance(false).disabled(disabled))
        .into_any_element()
}

pub(super) struct CloudInputPlaceholders {
    pub endpoint: &'static str,
    pub bucket: &'static str,
    pub region: &'static str,
    pub username: &'static str,
    pub secret: &'static str,
    pub prefix: &'static str,
}

pub(super) fn cloud_input_placeholders(provider: CloudSyncProvider) -> CloudInputPlaceholders {
    match provider {
        CloudSyncProvider::WebDav => CloudInputPlaceholders {
            endpoint: "https://example.com/dav/",
            bucket: "example-bucket",
            region: "auto",
            username: "example@example.com",
            secret: "example-password",
            prefix: DEFAULT_CLOUD_PREFIX,
        },
        CloudSyncProvider::S3 => CloudInputPlaceholders {
            endpoint: "https://s3.example.com",
            bucket: "example-bucket",
            region: "example-region",
            username: "example-key",
            secret: "example-secret",
            prefix: DEFAULT_CLOUD_PREFIX,
        },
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
        let placeholders = cloud_input_placeholders(self.cloud_sync.provider);
        let p_endpoint = placeholders.endpoint;
        let p_bucket = placeholders.bucket;
        let p_region = placeholders.region;
        let p_prefix = placeholders.prefix;
        let p_username = placeholders.username;
        let p_secret = placeholders.secret;
        let p_token = "";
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
                    let trimmed = value.trim().to_string();
                    *slot = value;
                    if field == CloudField::Prefix {
                        if !trimmed.is_empty() {
                            this.cloud_sync.manual_location = true;
                            this.cloud_sync.manual_exact_root = false;
                        } else if !this.cloud_sync.reconnect_mode {
                            this.cloud_sync.manual_location =
                                this.cloud_sync.manual_exact_root;
                        } else {
                            this.cloud_sync.manual_location = true;
                            this.cloud_sync.manual_exact_root = false;
                        }
                        this.cloud_sync.advanced_open = true;
                    }
                    this.cloud_sync_invalidate_form_checks();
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
            (inputs.endpoint.clone(), self.cloud_sync.endpoint.clone()),
            (inputs.bucket.clone(), self.cloud_sync.bucket.clone()),
            (inputs.region.clone(), self.cloud_sync.region.clone()),
            (inputs.prefix.clone(), self.cloud_sync.prefix.clone()),
            (inputs.username.clone(), self.cloud_sync.username.clone()),
            (inputs.secret.clone(), self.cloud_sync.secret.clone()),
            (inputs.session_token.clone(), self.cloud_sync.session_token.clone()),
        ];
        for (input, value) in values {
            if input.read(cx).value() != value {
                input.update(cx, |state, cx| state.set_value(value, window, cx));
            }
        }
        let placeholders = cloud_input_placeholders(self.cloud_sync.provider);
        let updates = [
            (inputs.endpoint, placeholders.endpoint),
            (inputs.bucket, placeholders.bucket),
            (inputs.region, placeholders.region),
            (inputs.prefix, placeholders.prefix),
            (inputs.username, placeholders.username),
            (inputs.secret, placeholders.secret),
        ];
        for (input, placeholder) in updates {
            input.update(cx, |state, cx| {
                state.set_placeholder(placeholder, window, cx)
            });
        }
        let masked = !self.cloud_sync.show_secret;
        if let Some(inputs) = self.cloud_sync.inputs.clone() {
            inputs
                .secret
                .update(cx, |state, cx| state.set_masked(masked, window, cx));
        }
    }

    pub(crate) fn cloud_toggle_secret_visibility(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cloud_sync.show_secret = !self.cloud_sync.show_secret;
        let masked = !self.cloud_sync.show_secret;
        if let Some(inputs) = self.cloud_sync.inputs.clone() {
            inputs
                .secret
                .update(cx, |state, cx| state.set_masked(masked, window, cx));
        }
        cx.notify();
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
        cloud_keyboard_control(
            button_shell(s, id, kind, hover, enabled),
            self.palette.accent,
            enabled,
        )
            .child(label)
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                this.set_hover_target(id, if *hovered { 1. } else { 0. });
                cx.notify();
            }))
    }

    /// 同步范围折叠块（Home、SyncChoice 与已连接页共用同一事实说明，绝不出现提案或未决项）。
    pub(super) fn cloud_scope_block(
        &mut self,
        s: &SettingsStyle,
        cx: &mut Context<Self>,
    ) -> Div {
        let open = self.cloud_sync.scope_open;
        let id = "set:conn:cloud:scope";
        let hover = self.hover_value(id);
        let bg = mix(s.group_bg, s.control_bg, hover);
        let summary = h_flex()
            .id(id)
            .w_full()
            .min_w(px(0.))
            .items_center()
            .gap(px(10.))
            .py(px(11.))
            .cursor_pointer()
            .child(icon_el(IconName::Folder, 16., s.text2))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.text_strong)
                            .child(ct("同步范围")),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .line_height(relative(1.4))
                            .text_color(s.text2)
                            .child(ct("正文、图片和非视频附件会同步。")),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .line_height(relative(1.4))
                            .text_color(s.text2)
                            .child(ct("视频只同步标题、封面和配图等信息，原件不同步。")),
                    ),
            )
            .child(icon_el(
                if open {
                    IconName::ChevronUp
                } else {
                    IconName::ChevronDown
                },
                13.,
                s.text3,
            ))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                this.set_hover_target(id, if *hovered { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.cloud_sync.scope_open = !this.cloud_sync.scope_open;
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
            surface = surface
                .child(cloud_divider(s))
                .child(
                    v_flex()
                        .w_full()
                        .gap(px(6.))
                        .py(px(11.))
                        .child(cloud_strong(s, ct("双向同步")))
                        .child(cloud_note(
                            s,
                            ct("标题、正文、标签、文件夹、收藏、图片、封面、配图、离线网页和其他非视频附件。"),
                        ))
                        .child(cloud_strong(s, ct("视频")))
                        .child(cloud_note(
                            s,
                            ct("仅同步标题、封面、配图和附件元信息；普通视频原件与实况照片的伴生视频留在本机，实况静图按普通图片同步。来源有效时，另一台电脑可按需下载视频。"),
                        ))
                        .child(cloud_note(
                            s,
                            ct("不包含外部只读图库、iCloud 照片、本机设置、凭据和缓存。"),
                        )),
                );
        }
        surface
    }

    pub(super) fn cloud_option_card(
        &mut self,
        s: &SettingsStyle,
        id: &'static str,
        icon: IconName,
        title: String,
        desc: String,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let hover = if enabled { self.hover_value(id) } else { 0.0 };
        let bg = mix(s.group_bg, s.control_bg, hover);
        let card = h_flex()
            .id(id)
            .w_full()
            .min_w(px(0.))
            .items_center()
            .gap(px(12.))
            .p(px(15.))
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(bg)
            .when(enabled, |d| d.cursor_pointer())
            .when(!enabled, |d| d.opacity(0.55))
            .child(icon_el(icon, 20., s.text2))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(3.))
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(s.text_strong)
                            .child(title),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w(px(0.))
                            .whitespace_normal()
                            .text_size(px(11.5))
                            .line_height(relative(1.45))
                            .text_color(s.text2)
                            .child(desc),
                    ),
            )
            .child(icon_el(IconName::ChevronRight, 15., s.text3));
        cloud_keyboard_control(card, self.palette.accent, enabled).on_hover(cx.listener(
            move |this, hovered: &bool, _, cx| {
                if enabled {
                    this.set_hover_target(id, if *hovered { 1. } else { 0. });
                    cx.notify();
                }
            },
        ))
    }

    pub(super) fn cloud_info_surface(&self, s: &SettingsStyle, lines: Vec<Div>) -> Div {
        let mut surface = cloud_surface(s).px(px(12.)).py(px(10.)).gap(px(4.));
        for line in lines {
            surface = surface.child(line);
        }
        surface
    }

    pub(crate) fn cloud_local_names(&self) -> (String, String) {
        match self.lib.as_ref() {
            Some(info) => (info.name.clone(), info.id.clone()),
            None => (ct("当前图库"), String::new()),
        }
    }

    /// 当前同步对象：只绑定当前打开的本机图库，按库独立配置。
    pub(super) fn cloud_local_library_block(&self, s: &SettingsStyle) -> Div {
        let (lib_name, _) = self.cloud_local_names();
        let active = crate::state::cloud_sync::local_active_items_for_display(
            self.cloud_sync.local_summary.as_ref(),
            self.collection.counts.all,
            self.collection.counts.archived,
        );
        cloud_confirm_card(s)
            .child(
                h_flex()
                    .w_full()
                    .min_w(px(0.))
                    .items_center()
                    .gap(px(8.))
                    .child(icon_el(IconName::Folder, 15., s.text2))
                    .child(cloud_strong(
                        s,
                        ctf(
                            "本机图库：『{}』（{} 条内容）",
                            &[("0", lib_name), ("1", format!("{active}"))],
                        ),
                    )),
            )
            .child(cloud_note(
                s,
                ct("要同步其他本机图库，请先在应用左下角切换。"),
            ))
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
            return cloud_page_stack().child(cloud_note(&s, reason));
        }
        self.cloud_sync_refresh_progress_clock(cx);
        let page = self.cloud_sync.page;
        match page {
            CloudSyncPage::Home => self.render_cloud_home(&s, window, cx),
            CloudSyncPage::Form => self.render_cloud_form(&s, window, cx),
            CloudSyncPage::PickLibrary => self.render_cloud_pick_library(&s, window, cx),
            CloudSyncPage::ChooseLibrary => self.render_cloud_choose_library(&s, window, cx),
            CloudSyncPage::LocalChoice => self.render_cloud_local_choice(&s, window, cx),
            CloudSyncPage::JoinConfirm => self.render_cloud_join_confirm(&s, cx),
            CloudSyncPage::MergePreview => self.render_cloud_merge_preview(&s, cx),
            CloudSyncPage::MergePreparing => self.render_cloud_merge_preparing(&s, cx),
            CloudSyncPage::SyncChoice => self.render_cloud_sync_choice(&s, cx),
            CloudSyncPage::Connected => self.render_cloud_connected(&s, window, cx),
            CloudSyncPage::Disconnected => self.render_cloud_disconnected(&s, window, cx),
        }
    }
}
