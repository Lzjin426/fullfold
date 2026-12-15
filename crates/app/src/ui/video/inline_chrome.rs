//! 正文原位视频块的轻量附属组件：
//! - 悬浮窗播放期间的原位占位覆盖层（「正在悬浮窗中播放」+「收回原位」）；
//! - 已下载视频下方的极简控制行（比例/体积信息、浮窗、放大灯箱、收起播放器、`···` 轻菜单）。

use std::path::PathBuf;

use gpui_kit::assets::IconName;
use gpui_kit::component::h_flex;
use gpui_kit::*;

use crate::AppView;
use crate::api::ItemId;
use crate::palette::{Palette, RADIUS_CONTROL};
use crate::ui::shared::modal_shell;
use crate::ui::widgets::icon_el;

/// 视频正在独立置顶悬浮小窗中播放时，正文原位展示的安静克制占位层。
pub(crate) fn pip_hold_overlay(
    item_id: &str,
    vid: &str,
    weak: WeakEntity<AppView>,
) -> Div {
    let recall_id = format!("rv:pip-recall:{item_id}:{vid}");
    div()
        .absolute()
        .inset_0()
        .child(modal_shell::backdrop(hsla(220. / 360., 0.14, 0.08, 0.78)))
        .child(
            modal_shell::centered()
                .gap(px(10.))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(hsla(0., 0., 1., 0.90))
                        .child(crate::i18n::t("正在悬浮窗中播放")),
                )
                .child(
                    div()
                        .id(ElementId::Name(recall_id.into()))
                        .h(px(28.))
                        .px(px(12.))
                        .rounded(px(RADIUS_CONTROL))
                        .bg(hsla(0., 0., 1., 0.14))
                        .border_1()
                        .border_color(hsla(0., 0., 1., 0.24))
                        .hover(|s| s.bg(hsla(0., 0., 1., 0.24)))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .text_size(px(12.))
                        .text_color(hsla(0., 0., 1., 0.94))
                        .child(crate::i18n::t("收回原位"))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_, window, cx| {
                            let _ = weak.update(cx, |app, cx| {
                                app.recall_video_from_pip(window, cx);
                            });
                        }),
                ),
        )
}

/// 已下载视频块下方的轻量控制行（位于原生 WebView 矩形之外，不穿透、不抢戏）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_ready_bar(
    p: Palette,
    item_id: &ItemId,
    vid: &str,
    is_first_video: bool,
    bytes: u64,
    ratio_tag: &'static str,
    is_active: bool,
    in_pip: bool,
    bar_w: f32,
    _file_path: PathBuf,
    weak: WeakEntity<AppView>,
) -> Div {
    let meta = if bytes > 0 {
        crate::i18n::tf(
            "{ratio} · 本地 {}",
            &[
                ("ratio", ratio_tag.to_string()),
                ("0", crate::video_intake::bytes_label(bytes)),
            ],
        )
    } else {
        crate::i18n::tf("{ratio} · 可离线播放", &[("ratio", ratio_tag.to_string())])
    };

    let mut actions = h_flex().items_center().gap(px(10.));

    if is_active {
        let weak_stop = weak.clone();
        actions = actions.child(
            div()
                .id(ElementId::Name(format!("rv:stop:{item_id}:{vid}").into()))
                .cursor_pointer()
                .hover(|s| s.text_color(p.text))
                .child(crate::i18n::t("收起播放器"))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, _, cx| {
                    let _ = weak_stop.update(cx, |app, cx| {
                        app.video.deactivate_video();
                        app.notify_reader_text_view(cx);
                        cx.notify();
                    });
                }),
        );
    }

    if !in_pip && crate::snapshot_webview::video_webview_supported() {
        let (weak_pip, pid, pvid) = (weak.clone(), item_id.clone(), vid.to_string());
        actions = actions.child(
            div()
                .id(ElementId::Name(format!("rv:pip:{item_id}:{vid}").into()))
                .cursor_pointer()
                .hover(|s| s.text_color(p.text))
                .child(crate::i18n::t("浮窗"))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| {
                    let _ = weak_pip.update(cx, |app, cx| {
                        app.open_video_pip(pid.clone(), pvid.clone(), None, true, window, cx);
                    });
                }),
        );

        let (weak_lb, lid, lvid) = (weak.clone(), item_id.clone(), vid.to_string());
        actions = actions.child(
            div()
                .id(ElementId::Name(format!("rv:zoom:{item_id}:{vid}").into()))
                .cursor_pointer()
                .hover(|s| s.text_color(p.text))
                .child(crate::i18n::t("放大"))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, _, cx| {
                    let _ = weak_lb.update(cx, |app, cx| {
                        app.open_video_lightbox(lid.clone(), lvid.clone(), None, cx);
                    });
                }),
        );
    }

    let (weak_menu, mid, mvid) = (weak, item_id.clone(), vid.to_string());
    actions = actions.child(
        div()
            .id(ElementId::Name(format!("rv:more:{item_id}:{vid}").into()))
            .w(px(22.))
            .h(px(20.))
            .rounded(px(5.))
            .hover(|s| s.bg(p.hover).text_color(p.text))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(icon_el(IconName::Ellipsis, 13., p.text_tertiary))
            .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                let pos = ev.position;
                let _ = weak_menu.update(cx, |app, cx| {
                    app.open_inline_video_context_menu(
                        mid.clone(),
                        mvid.clone(),
                        is_first_video,
                        pos,
                        cx,
                    );
                });
            }),
    );

    h_flex()
        .w(px(bar_w))
        .max_w_full()
        .items_center()
        .justify_between()
        .text_size(px(11.5))
        .text_color(p.text_tertiary)
        .child(div().child(meta))
        .child(actions)
}
