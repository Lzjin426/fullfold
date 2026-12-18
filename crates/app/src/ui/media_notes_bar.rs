//! 共享视频笔记控制条（预览舞台 / 正文原位视频 / 放大灯箱共用）。

use gpui_kit::assets::IconName;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::palette::{Palette, RADIUS_CARD, RADIUS_PILL};
use crate::state::media_notes::*;
use crate::ui::image_viewer::ViewerRect;
use crate::ui::media_notes::VideoNotesBarModel;
use crate::ui::widgets::icon_el;
use crate::AppView;
use std::cell::Cell;
use std::rc::Rc;

fn video_bar_icon_button(
    p: &Palette,
    id: String,
    icon: IconName,
    active: bool,
    has_dot: bool,
) -> Stateful<Div> {
    let fg = hsla(0., 0., 1., 0.95);
    let bg = if active {
        hsla(0., 0., 1., 0.22)
    } else {
        hsla(0., 0., 1., 0.0)
    };
    div()
        .id(id)
        .relative()
        .w(px(28.))
        .h(px(28.))
        .rounded(px(7.))
        .bg(bg)
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .occlude()
        .hover(|style| style.bg(hsla(0., 0., 1., 0.16)))
        .child(icon_el(icon, 15., fg))
        .when(has_dot, |d| {
            d.child(
                div()
                    .absolute()
                    .top(px(5.))
                    .right(px(5.))
                    .w(px(4.))
                    .h(px(4.))
                    .rounded(px(RADIUS_PILL))
                    .bg(p.accent),
            )
        })
}

pub(crate) fn render_video_notes_bar(
    p: crate::palette::Palette,
    model: &VideoNotesBarModel,
    bar_slot: Rc<Cell<Option<ViewerRect>>>,
    rail_slot: Rc<Cell<Option<ViewerRect>>>,
    weak: WeakEntity<AppView>,
) -> Stateful<Div> {
    let width = model.width.clamp(220.0, 485.0);
    let target = model.target.clone();
    let duration_ms = model.duration_ms;
    let progress = video_progress_ratio(model.current_ms, duration_ms);
    let white = hsla(0., 0., 1., 0.95);
    let weak_dim = hsla(0., 0., 1., 0.58);

    let bar_id: SharedString = format!("media-vbar:{:?}", target).into();
    let bar_probe = {
        let slot = bar_slot.clone();
        let notify = weak.clone();
        canvas(
            move |bounds, _, cx| {
                let rect = ViewerRect::new(
                    bounds.origin.x.as_f32(),
                    bounds.origin.y.as_f32(),
                    bounds.size.width.as_f32(),
                    bounds.size.height.as_f32(),
                );
                if slot.get() != Some(rect) {
                    slot.set(Some(rect));
                    let notify = notify.clone();
                    cx.defer(move |cx| {
                        let _ = notify.update(cx, |_app, cx| cx.notify());
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
        .size_full()
    };

    let (play_weak, play_target) = (weak.clone(), target.clone());
    let mut play_btn = video_bar_icon_button(
        &p,
        "media-vbar:play".to_string(),
        if model.playing {
            IconName::Pause
        } else {
            IconName::Play
        },
        false,
        false,
    )
    .on_click(move |_: &ClickEvent, _, cx| {
        let (weak, target) = (play_weak.clone(), play_target.clone());
        let _ = weak.update(cx, |app, cx| app.media_notes_toggle_play(target, cx));
    });

    if !model.playback_ready {
        play_btn = play_btn.opacity(0.5);
    }

    let clock_now = div()
        .text_size(px(11.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(white)
        .child(format_note_timestamp(model.current_ms));
    let clock_total = div()
        .text_size(px(11.))
        .text_color(weak_dim)
        .child(format_note_duration(duration_ms));

    let rail = {
        let rail_id: SharedString = format!("media-vbar:rail:{:?}", target).into();
        let trace_slot = rail_slot.clone();
        let click_slot = rail_slot.clone();
        let trace_weak = weak.clone();
        let trace = canvas(
            move |bounds, _, cx| {
                let rect = ViewerRect::new(
                    bounds.origin.x.as_f32(),
                    bounds.origin.y.as_f32(),
                    bounds.size.width.as_f32(),
                    bounds.size.height.as_f32(),
                );
                if trace_slot.get() != Some(rect) {
                    trace_slot.set(Some(rect));
                    let notify = trace_weak.clone();
                    cx.defer(move |cx| {
                        let _ = notify.update(cx, |_app, cx| cx.notify());
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
        .size_full();

        let (rail_weak, rail_target) = (weak.clone(), target.clone());
        let mut rail_el = div()
            .id(rail_id)
            .relative()
            .flex_1()
            .min_w(px(80.))
            .h(px(26.))
            .cursor_pointer()
            .on_click(move |ev: &ClickEvent, _, cx| {
                let Some(rect) = click_slot.get() else {
                    return;
                };
                // 点击换算与填充/刻度/滑块共用左右 4.5px 内缩后的实际轨道。
                let (track_x, track_w) = rail_track_bounds(rect);
                let offset = ev.position().x.as_f32() - track_x;
                let (weak, target) = (rail_weak.clone(), rail_target.clone());
                let _ = weak.update(cx, |app, cx| {
                    app.media_notes_rail_click(target, offset, track_w, duration_ms, cx);
                });
            })
            .child(trace)
            .child(
                div()
                    .absolute()
                    .left(px(VIDEO_RAIL_INSET_X))
                    .right(px(VIDEO_RAIL_INSET_X))
                    .top(px(11.5))
                    .h(px(3.))
                    .rounded(px(2.))
                    .bg(hsla(0., 0., 1., 0.26))
                    .child(
                        div()
                            .absolute()
                            .left(px(0.))
                            .top(px(0.))
                            .h_full()
                            .w(relative(progress))
                            .max_w(relative(1.))
                            .rounded(px(2.))
                            .bg(white),
                    ),
            );
        // 笔记刻度与进度填充、滑块共用同一条 4.5px 内缩轨道，缩放/改变宽度时比例一致。
        let mut markers = div()
            .absolute()
            .left(px(VIDEO_RAIL_INSET_X))
            .right(px(VIDEO_RAIL_INSET_X))
            .top(px(0.))
            .bottom(px(0.));
        for (ix, note) in model.notes.iter().enumerate() {
            let ratio = video_progress_ratio(note.at_ms, duration_ms);
            let (dot_weak, dot_target) = (weak.clone(), target.clone());
            let note_id = note.id.clone();
            let at_ms = note.at_ms;
            let dot = div()
                .id(ElementId::Name(format!("media-vbar:dot:{}:{}", note.id, ix).into()))
                .absolute()
                .left(relative(ratio))
                .top(px(9.))
                .w(px(3.))
                .h(px(9.))
                .ml(px(-1.5))
                .rounded(px(2.))
                .bg(crate::palette::hex_to_hsla("#EBC186"))
                .cursor_pointer()
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    let (weak, target, note_id) =
                        (dot_weak.clone(), dot_target.clone(), note_id.clone());
                    let _ = weak.update(cx, |app, cx| {
                        app.media_notes_jump_record(target, note_id, at_ms, cx);
                    });
                });
            markers = markers.child(dot);
        }
        rail_el = rail_el.child(markers);
        // 顶轨与滑块（独立绝对定位，按 4.5px 内缩精确对齐）。
        let thumb = div()
            .absolute()
            .left(relative(progress))
            .top(px(8.5))
            .ml(px(-4.5))
            .w(px(9.))
            .h(px(9.))
            .rounded(px(RADIUS_PILL))
            .bg(hsla(0., 0., 1., 0.98))
            .shadow(vec![BoxShadow {
                color: hsla(0., 0., 0., 0.35),
                offset: point(px(0.), px(1.)),
                blur_radius: px(3.),
                spread_radius: px(0.),
                inset: false,
            }]);
        rail_el.child(
            div()
                .absolute()
                .left(px(VIDEO_RAIL_INSET_X))
                .right(px(VIDEO_RAIL_INSET_X))
                .top(px(0.))
                .bottom(px(0.))
                .child(thumb),
        )
    };

    let separator = div().w(px(1.)).h(px(14.)).bg(hsla(0., 0., 1., 0.18));

    let pen_btn = {
        let (pen_weak, pen_target) = (weak.clone(), target.clone());
        let mut pen = video_bar_icon_button(
            &p,
            "media-vbar:write".to_string(),
            IconName::PenLine,
            false,
            false,
        )
        .on_click(move |_: &ClickEvent, _, cx| {
            let (weak, target) = (pen_weak.clone(), pen_target.clone());
            let _ = weak.update_in(cx, |app, window, cx| {
                app.media_notes_pen_or_resume(target, window, cx);
            });
        });
        if !model.playback_ready {
            pen = pen.opacity(0.55);
        }
        pen
    };

    let notes_btn = {
        let (notes_weak, notes_target) = (weak.clone(), target.clone());
        video_bar_icon_button(
            &p,
            "media-vbar:list".to_string(),
            IconName::MessageSquareText,
            model.panel_open,
            !model.notes.is_empty() || model.has_draft,
        )
        .on_click(move |_: &ClickEvent, _, cx| {
            let (weak, target) = (notes_weak.clone(), notes_target.clone());
            let _ = weak.update(cx, |app, cx| app.toggle_media_notes_panel(target, cx));
        })
    };

    let mut bar = h_flex()
        .id(bar_id)
        .relative()
        .w(px(width))
        .h(px(38.))
        .px(px(6.))
        .gap(px(6.))
        .items_center()
        .rounded(px(RADIUS_CARD))
        .bg(hsla(0., 0., 0.08, 0.78))
        .border_1()
        .border_color(hsla(0., 0., 1., 0.14))
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(|_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .child(bar_probe)
        .child(play_btn)
        .child(clock_now)
        .child(rail)
        .child(clock_total)
        .child(separator)
        .child(pen_btn)
        .child(notes_btn);
    if !model.can_edit {
        bar = bar.opacity(0.7);
    }
    bar
}
