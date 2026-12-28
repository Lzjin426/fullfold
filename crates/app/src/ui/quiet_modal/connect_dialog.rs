//! 外部仓库接入弹窗共享壳：Quiet / Obsidian 自动发现与本地预设挂载复用同一外观。
//!
//! 统一 420px 居中、按内容收高、空态紧凑、长列表在正文内限高滚动；头部固定 Logo、
//! 标题（接入 XX）、说明与关闭键，底栏固定只读声明、取消与接入按钮。

use fullfold_core::config::settings::ExternalRepoKind;
use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use super::fields::{primary_button, secondary_button};
use super::theme::ExportStyle;
use crate::AppView;
use crate::palette::{Palette, RADIUS_DIALOG, alpha_mul};
use crate::ui::widgets::*;

/// 统一外部仓库接入弹窗宽度（Quiet / Obsidian / Logseq / 思源 / 本机文件夹）。
pub(crate) const CONNECT_MODAL_W: f32 = 420.0;
const HEADER_RESERVED_H: f32 = 86.0;
const FOOTER_RESERVED_H: f32 = 70.0;

/// 当前打开的统一接入弹窗所属流程。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ConnectDialogTarget {
    QuietRepo,
    Obsidian,
    ExternalMount,
}

impl ConnectDialogTarget {
    pub(crate) const fn prefix(self) -> &'static str {
        match self {
            Self::QuietRepo => "qrp",
            Self::Obsidian => "obp",
            Self::ExternalMount => "mount",
        }
    }

    pub(crate) const fn close_key(self) -> &'static str {
        match self {
            Self::QuietRepo => "qrp:close",
            Self::Obsidian => "obp:close",
            Self::ExternalMount => "mount:close",
        }
    }

    pub(crate) const fn cancel_key(self) -> &'static str {
        match self {
            Self::QuietRepo => "qrp:cancel",
            Self::Obsidian => "obp:cancel",
            Self::ExternalMount => "mount:cancel",
        }
    }

    pub(crate) const fn confirm_key(self) -> &'static str {
        match self {
            Self::QuietRepo => "qrp:connect",
            Self::Obsidian => "obp:connect",
            Self::ExternalMount => "mount:submit",
        }
    }

    pub(crate) const fn dialog_probe_key(self) -> &'static str {
        match self {
            Self::QuietRepo => "qrp:dialog",
            Self::Obsidian => "obp:dialog",
            Self::ExternalMount => "mount:dialog",
        }
    }

    pub(crate) const fn close_probe_key(self) -> &'static str {
        match self {
            Self::QuietRepo => "qrp:close",
            Self::Obsidian => "obp:close",
            Self::ExternalMount => "mount:close",
        }
    }
}

/// 共享接入壳的文案与状态（正文由各来源自己的业务渲染）。
pub(crate) struct ConnectDialogProps {
    pub target: ConnectDialogTarget,
    pub kind: ExternalRepoKind,
    pub title: String,
    pub hint: String,
    pub readonly_notice: String,
    pub confirm_enabled: bool,
}

fn connect_logo_color(kind: ExternalRepoKind, p: &Palette) -> Hsla {
    if matches!(kind, ExternalRepoKind::Quiet) {
        p.text_secondary
    } else {
        crate::ui::quiet_gallery_view::external_repo_color(kind, None, kind.as_str())
    }
}

/// 共享紧凑空态：高度由内容决定，不预留空白区。
pub(crate) fn connect_empty_block(
    s: &ExportStyle,
    kind: ExternalRepoKind,
    title: &str,
    detail: &str,
) -> Div {
    v_flex()
        .w_full()
        .items_center()
        .justify_center()
        .gap(px(5.))
        .px(px(16.))
        .py(px(16.))
        .child(crate::ui::quiet_gallery_view::external_repo_icon(
            kind,
            24.,
            s.text3,
            1.0,
            s.is_dark,
        ))
        .child(
            div()
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(s.text2)
                .text_center()
                .child(title.to_string()),
        )
        .child(
            div()
                .max_w(px(300.))
                .text_size(px(11.5))
                .line_height(relative(1.45))
                .text_color(s.text3)
                .text_center()
                .child(detail.to_string()),
        )
}

/// 共享错误提示块（浅红底 + 危险色文字），保留既有 `mount:error` 等矩形探针。
pub(crate) fn connect_error_block(p: &Palette, key: &str, message: &str) -> Div {
    let mut block = with_hairline_border(
        h_flex()
            .w_full()
            .gap(px(8.))
            .items_start()
            .p(px(10.))
            .rounded(px(9.))
            .bg(alpha_mul(p.danger, 0.10)),
        alpha_mul(p.danger, 0.28),
    )
    .child(icon_el(IconName::CircleAlert, 14., p.danger))
    .child(
        div()
            .flex_1()
            .min_w(px(0.))
            .text_size(px(11.5))
            .line_height(relative(1.5))
            .text_color(p.danger)
            .child(message.to_string()),
    );
    #[cfg(feature = "devtools")]
    {
        block = block
            .relative()
            .child(crate::devtools::named_rect_probe(key));
    }
    block
}

/// 共享“手动选择文件夹…”入口（Quiet / Obsidian 共用）。
pub(crate) fn connect_manual_button(
    s: &ExportStyle,
    key: &str,
    label: &str,
    hover: f32,
) -> Stateful<Div> {
    let mut button = secondary_button(s, key, hover, true)
        .w_full()
        .justify_center()
        .gap(px(6.))
        .child(icon_el(IconName::Folder, 14., s.text2))
        .child(label.to_string());
    #[cfg(feature = "devtools")]
    {
        button = button
            .relative()
            .child(crate::devtools::named_rect_probe(key));
    }
    button
}

/// 共享列表卡片：与挂载表单同源的卡片表面，仅收窄内边距。
pub(crate) fn connect_list_card(s: &ExportStyle) -> Div {
    super::fields::export_group(s).p(px(4.))
}

/// 共享紧凑加载行：不占固定高度。
pub(crate) fn connect_loading_row(s: &ExportStyle, label: &str) -> Div {
    h_flex()
        .w_full()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .px(px(12.))
        .py(px(18.))
        .child(icon_el(IconName::LoaderCircle, 16., s.text3))
        .child(
            div()
                .text_size(px(11.5))
                .text_color(s.text2)
                .child(label.to_string()),
        )
}

/// 共享小号次按钮（重试等弹窗内辅助动作）。
pub(crate) fn connect_compact_button(
    s: &ExportStyle,
    key: &str,
    label: &str,
    hover: f32,
) -> Stateful<Div> {
    secondary_button(s, key, hover, true)
        .h(px(28.))
        .px(px(10.))
        .child(label.to_string())
}

/// 共享“已手选目录”摘要行，明确选中对象与真实路径。
pub(crate) fn connect_selected_path_row(s: &ExportStyle, name: &str, path: &str) -> Div {
    h_flex()
        .w_full()
        .gap(px(8.))
        .items_center()
        .px(px(10.))
        .py(px(8.))
        .rounded(px(8.))
        .bg(s.tile_bg)
        .child(icon_el(IconName::Folder, 15., s.text2))
        .child(
            v_flex()
                .flex_1()
                .min_w(px(0.))
                .gap(px(1.))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(s.text)
                        .child(name.to_string()),
                )
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(s.text3)
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(path.to_string()),
                ),
        )
        .child(icon_el(IconName::Check, 14., s.accent))
}

impl AppView {
    fn connect_target_open(&self, target: ConnectDialogTarget) -> bool {
        match target {
            ConnectDialogTarget::QuietRepo => self.quiet.repo_picker.is_some(),
            ConnectDialogTarget::Obsidian => self.quiet.obsidian_picker.is_some(),
            ConnectDialogTarget::ExternalMount => self.quiet.external_mount.is_some(),
        }
    }

    fn close_connect_target(
        &mut self,
        target: ConnectDialogTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match target {
            ConnectDialogTarget::QuietRepo => self.close_quiet_repo_picker(window, cx),
            ConnectDialogTarget::Obsidian => self.close_obsidian_picker(window, cx),
            ConnectDialogTarget::ExternalMount => self.close_external_mount_dialog(window, cx),
        }
    }

    fn confirm_connect_target(
        &mut self,
        target: ConnectDialogTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match target {
            ConnectDialogTarget::QuietRepo => self.confirm_quiet_repo_picker(window, cx),
            ConnectDialogTarget::Obsidian => self.confirm_obsidian_picker(window, cx),
            ConnectDialogTarget::ExternalMount => self.submit_external_mount(window, cx),
        }
    }

    /// 渲染统一接入弹窗：居中、同宽、按内容收高、正文限高滚动。
    pub(crate) fn render_connect_dialog(
        &mut self,
        cx: &mut Context<Self>,
        props: ConnectDialogProps,
        body: Div,
    ) -> Div {
        let p = self.palette;
        let s = ExportStyle::for_palette(p.is_dark);
        let target = props.target;
        let close_key = target.close_key();
        let cancel_key = target.cancel_key();
        let confirm_key = target.confirm_key();
        let close_hover = self.hover_value(close_key);
        let cancel_hover = self.hover_value(cancel_key);
        let confirm_hover = self.hover_value(confirm_key);
        let shell_w = CONNECT_MODAL_W.min((self.viewport_w - 32.0).max(320.0));
        let max_shell_h = (self.viewport_h - 80.0).max(280.0);
        let body_max_h =
            (max_shell_h - HEADER_RESERVED_H - FOOTER_RESERVED_H).max(104.0);

        let logo_color = connect_logo_color(props.kind, &p);
        let logo = crate::ui::quiet_gallery_view::external_repo_icon(
            props.kind,
            17.,
            logo_color,
            1.0,
            p.is_dark,
        );
        let mut close_btn = with_hairline_border_stateful(
            div()
                .id(close_key)
                .w(px(24.))
                .h(px(24.))
                .rounded(px(12.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child(icon_el(IconName::X, 13., s.text2)),
            s.border_soft,
        )
        .bg(alpha_mul(s.hover, close_hover))
        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
            this.set_hover_target(target.close_key(), if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
            this.close_connect_target(target, window, cx);
            cx.notify();
        }));
        #[cfg(feature = "devtools")]
        {
            close_btn = close_btn
                .relative()
                .child(crate::devtools::named_rect_probe(target.close_probe_key()));
        }

        let mut title_block = v_flex().flex_1().min_w(px(0.)).gap(px(3.)).child(
            div()
                .text_size(px(14.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(s.text)
                .child(props.title),
        );
        if !props.hint.trim().is_empty() {
            title_block = title_block.child(
                div()
                    .text_size(px(11.5))
                    .line_height(relative(1.35))
                    .text_color(s.text2)
                    .child(props.hint),
            );
        }
        let mut logo_box = div()
            .flex_shrink_0()
            .w(px(28.))
            .h(px(28.))
            .rounded(px(8.))
            .bg(s.tile_bg)
            .flex()
            .items_center()
            .justify_center()
            .child(logo);
        #[cfg(feature = "devtools")]
        {
            logo_box = logo_box
                .relative()
                .child(crate::devtools::named_rect_probe(&format!(
                    "{}:logo",
                    target.prefix()
                )));
        }
        let header = h_flex()
            .flex_shrink_0()
            .px(px(16.))
            .pt(px(14.))
            .pb(px(10.))
            .gap(px(10.))
            .items_start()
            .child(logo_box)
            .child(title_block)
            .child(close_btn);

        let body_scroll = div()
            .id(format!("{}:body", target.prefix()))
            .min_h(px(0.))
            .max_h(px(body_max_h))
            .overflow_y_scrollbar()
            .child(div().w_full().px(px(10.)).pb(px(8.)).child(body));

        let mut cancel = secondary_button(&s, cancel_key, cancel_hover, true)
            .child(crate::i18n::t("取消"))
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(target.cancel_key(), if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.close_connect_target(target, window, cx);
                cx.notify();
            }));
        #[cfg(feature = "devtools")]
        {
            cancel = cancel
                .relative()
                .child(crate::devtools::named_rect_probe(cancel_key));
        }
        let mut confirm = primary_button(&s, confirm_key, confirm_hover, props.confirm_enabled)
            .child(crate::i18n::t("接入"));
        if props.confirm_enabled {
            confirm = confirm
                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                    this.set_hover_target(target.confirm_key(), if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.confirm_connect_target(target, window, cx);
                    cx.notify();
                }));
        }
        #[cfg(feature = "devtools")]
        {
            confirm = confirm
                .relative()
                .child(crate::devtools::named_rect_probe(confirm_key));
        }
        let footer = h_flex()
            .flex_shrink_0()
            .px(px(16.))
            .pt(px(12.))
            .pb(px(14.))
            .gap(px(10.))
            .items_center()
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(px(11.))
                    .line_height(relative(1.35))
                    .text_color(s.text3)
                    .child(props.readonly_notice),
            )
            .child(cancel)
            .child(confirm);

        let mut shell = v_flex()
            .relative()
            .w(px(shell_w))
            .max_h(px(max_shell_h))
            .rounded(px(RADIUS_DIALOG))
            .bg(s.modal_bg)
            .shadow(s.dialog_shadow.clone())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .capture_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                if !this.connect_target_open(target) {
                    return;
                }
                let composing = this.any_input_composing(cx);
                if super::external_mount::mount_escape_closes(
                    ev.keystroke.key.as_str(),
                    ev.is_held,
                    composing,
                ) {
                    cx.stop_propagation();
                    this.close_connect_target(target, window, cx);
                    cx.notify();
                }
            }))
            .child(header)
            .child(body_scroll)
            .child(footer);
        #[cfg(feature = "devtools")]
        {
            shell = shell.child(crate::devtools::named_rect_probe(target.dialog_probe_key()));
            if target == ConnectDialogTarget::QuietRepo {
                shell = shell.child(crate::devtools::rect_probe(
                    self.devtools_hub.rects.quiet_repo_picker.clone(),
                ));
            }
        }

        crate::ui::shared::modal_shell::frame()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.close_connect_target(target, window, cx);
                    cx.notify();
                }),
            )
            .child(crate::ui::shared::modal_shell::backdrop(s.scrim))
            .child(crate::ui::shared::modal_shell::centered().child(shell))
    }
}
