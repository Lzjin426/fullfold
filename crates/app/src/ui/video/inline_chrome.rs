//! 视频宿主控制条（正文原位视频 / 放大灯箱 / 图库视频快看共用同一条）与静息态信息行。
//!
//! 一条控制条同时承载两类能力：
//! - 常规播放：播放/暂停、当前/总时长、可点击可拖动进度轨、音量/静音、放大/退出放大；
//! - 视频笔记：进度轨上的笔记刻度可点击跳转、记一笔、笔记面板入口/未保存/有笔记状态。
//!
//! 所有状态来自真实播放页 IPC（进度/播放态/元数据/偏好）与媒体标注时钟；不依赖原生
//! `<video controls>`，也绝不与第二条笔记时间轴并存。

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::AppView;
use crate::api::ItemId;
use crate::palette::{Palette, RADIUS_CARD, RADIUS_CHIP, RADIUS_PILL};
use crate::state::media_notes::{
    MediaNoteTarget, VIDEO_RAIL_INSET_X, rail_track_bounds, video_progress_ratio,
};
use crate::ui::image_viewer::ViewerRect;
use crate::ui::media_notes::VideoNotesBarModel;
use crate::ui::video::labels::{clock, clock_ms};
use crate::ui::widgets::icon_el;

/// 控制条外框风格：Attached 贴住正文视频块/灯箱底边；Floating 沿用图库快看悬浮圆角卡。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VideoBarSkin {
    Attached,
    Floating,
}

/// 统一宿主控制条只读快照（三个入口共用）。
pub(crate) struct VideoHostBarModel {
    /// 播放时钟、时长、笔记刻度、面板/草稿与编辑权限（来自媒体标注只读模型）。
    pub notes: VideoNotesBarModel,
    pub item_id: ItemId,
    pub video_id: String,
    pub id_prefix: String,
    pub ready: bool,
    pub active: bool,
    pub in_lightbox: bool,
    pub supported: bool,
    pub show_maximize: bool,
    pub muted: bool,
    pub volume: u8,
    pub skin: VideoBarSkin,
    pub bar_bounds: Rc<Cell<Option<ViewerRect>>>,
    pub rail_bounds: Rc<Cell<Option<ViewerRect>>>,
}

/// 原位正文里的滚轮必须继续交给 reader，灯箱内则沿用现有的滚轮锁定契约。
pub(crate) const fn video_bar_stops_scroll(in_lightbox: bool) -> bool {
    in_lightbox
}

fn bar_icon_button(
    id: String,
    size: f32,
    icon: IconName,
    active: bool,
    has_dot: bool,
    dot_color: Hsla,
) -> Stateful<Div> {
    let fg = hsla(0., 0., 1., 0.95);
    let probe_key = id.clone();
    let bg = if active {
        hsla(0., 0., 1., 0.22)
    } else {
        hsla(0., 0., 1., 0.0)
    };
    div()
        .id(id)
        .relative()
        .flex_shrink_0()
        .w(px(size))
        .h(px(size))
        .rounded(px(RADIUS_CHIP))
        .bg(bg)
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .occlude()
        .hover(|style| style.bg(hsla(0., 0., 1., 0.16)))
        .child(icon_el(icon, if size >= 28. { 15. } else { 14. }, fg))
        .when_some(super::dev_probe(&probe_key), |d, probe| d.child(probe))
        .when(has_dot, |d| {
            d.child(
                div()
                    .absolute()
                    .top(px(5.))
                    .right(px(5.))
                    .w(px(4.))
                    .h(px(4.))
                    .rounded(px(RADIUS_PILL))
                    .bg(dot_color),
            )
        })
}

/// 渲染全软件唯一的宿主播放控制条（正文原位 / 放大灯箱 / 图库快看共用）。
pub(crate) fn render_video_host_bar(
    p: Palette,
    m: VideoHostBarModel,
    weak: WeakEntity<AppView>,
) -> Stateful<Div> {
    let notes = m.notes;
    let floating = m.skin == VideoBarSkin::Floating;
    let compact = !floating && notes.width < 320.0;
    let width = if floating {
        notes.width.clamp(220.0, 485.0)
    } else {
        notes.width
    };
    let btn_size = if compact { 24.0 } else { 28.0 };
    let gap = if compact { 4.0 } else { 6.0 };
    let pad_x = if floating { 6.0 } else { 10.0 };
    let target = notes.target.clone();
    let duration_ms = notes.duration_ms;
    let display_ms = notes.display_ms();
    let playing = notes.playing;
    let panel_open = notes.panel_open;
    let has_notes_dot = !notes.notes.is_empty() || notes.has_draft;
    let can_edit = notes.can_edit;
    let playback_ready = notes.playback_ready;
    let ready = m.ready;
    let active = m.active;
    let supported = m.supported;
    let in_lightbox = m.in_lightbox;
    let show_maximize = m.show_maximize;
    let item_id = m.item_id;
    let vid = m.video_id;
    let prefix = m.id_prefix;
    let white = hsla(0., 0., 1., 0.95);
    let playable = ready && active && supported;
    let current_sec = display_ms as f64 / 1000.0;

    // 进度轨矩形探针（点击/拖动换算与编辑浮卡锚定共用同一实测矩形）。
    let rail_slot = m.rail_bounds.clone();
    let rail_notify = weak.clone();
    let rail_probe = canvas(
        move |bounds, _, cx| {
            let rect = ViewerRect::new(
                bounds.origin.x.as_f32(),
                bounds.origin.y.as_f32(),
                bounds.size.width.as_f32(),
                bounds.size.height.as_f32(),
            );
            if rail_slot.get() != Some(rect) {
                rail_slot.set(Some(rect));
                let notify = rail_notify.clone();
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

    // 控制条整条矩形探针（编辑草稿浮卡定位兜底）。
    let bar_slot = m.bar_bounds.clone();
    let bar_notify = weak.clone();
    let bar_probe = canvas(
        move |bounds, _, cx| {
            let rect = ViewerRect::new(
                bounds.origin.x.as_f32(),
                bounds.origin.y.as_f32(),
                bounds.size.width.as_f32(),
                bounds.size.height.as_f32(),
            );
            if bar_slot.get() != Some(rect) {
                bar_slot.set(Some(rect));
                let notify = bar_notify.clone();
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

    // 播放 / 暂停：宿主命令桥（媒体标注目标走统一入口，保持时钟与状态联动）。
    let play_icon = if playing {
        IconName::Pause
    } else if ready {
        IconName::Play
    } else {
        IconName::Download
    };
    let (play_weak, play_target) = (weak.clone(), target.clone());
    let (play_item, play_vid) = (item_id.clone(), vid.clone());
    let play_btn = bar_icon_button(
        format!("{prefix}:play"),
        btn_size,
        play_icon,
        false,
        false,
        p.accent,
    )
    .on_click(move |_, _, cx| {
        let (weak, target) = (play_weak.clone(), play_target.clone());
        let (item, video) = (play_item.clone(), play_vid.clone());
        let _ = weak.update(cx, |app, cx| {
            if ready && active && supported {
                if app.media_notes_current_target().as_ref() == Some(&target) {
                    app.media_notes_toggle_play(target.clone(), cx);
                } else {
                    app.snapshot_webview.eval_video_cmd("toggle");
                    cx.notify();
                }
            } else if ready && !active && supported {
                app.activate_inline_video(item.clone(), video.clone(), cx);
            } else if !ready {
                let maybe = (!video.is_empty()).then_some(video.clone());
                app.start_video_download_at(item.clone(), maybe, false, true, cx);
            } else {
                app.notify_reader_text_view(cx);
            }
        });
    });
    let play_btn = if ready && active && supported && !playback_ready {
        play_btn.opacity(0.55)
    } else {
        play_btn
    };

    let total_text = if duration_ms > 0 {
        clock_ms(duration_ms)
    } else {
        "--:--".to_string()
    };
    let time_label = div()
        .flex_shrink_0()
        .text_size(px(if compact { 10. } else { 11. }))
        .font_weight(FontWeight::MEDIUM)
        .text_color(white)
        .child(format!(
            "{} / {}",
            clock(display_ms as f64 / 1000.0),
            total_text
        ));

    let progress = video_progress_ratio(display_ms, duration_ms);
    let can_seek = can_edit && duration_ms > 0;
    let rail = {
        let track = div()
            .absolute()
            .left(px(VIDEO_RAIL_INSET_X))
            .right(px(VIDEO_RAIL_INSET_X))
            .top(px(11.5))
            .h(px(3.))
            .rounded(px(RADIUS_PILL))
            .bg(hsla(0., 0., 1., 0.26))
            .child(
                div()
                    .absolute()
                    .left(px(0.))
                    .top(px(0.))
                    .h_full()
                    .w(relative(progress))
                    .max_w(relative(1.))
                    .rounded(px(RADIUS_PILL))
                    .bg(white),
            );
        let mut markers = div()
            .absolute()
            .left(px(VIDEO_RAIL_INSET_X))
            .right(px(VIDEO_RAIL_INSET_X))
            .top(px(0.))
            .bottom(px(0.));
        for (ix, note) in notes.notes.iter().enumerate() {
            let ratio = video_progress_ratio(note.at_ms, duration_ms);
            let (dot_weak, dot_target) = (weak.clone(), target.clone());
            let note_id = note.id.clone();
            let at_ms = note.at_ms;
            let dot_key = format!("{prefix}:dot:{}:{}", note.id, ix);
            let dot = div()
                .id(ElementId::Name(dot_key.clone().into()))
                .relative()
                .when_some(super::dev_probe(&dot_key), |d, probe| d.child(probe))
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
        let track_inset = div()
            .absolute()
            .left(px(VIDEO_RAIL_INSET_X))
            .right(px(VIDEO_RAIL_INSET_X))
            .top(px(0.))
            .bottom(px(0.))
            .child(thumb);
        let mut rail = div()
            .id(format!("{prefix}:rail"))
            .relative()
            .flex_1()
            .min_w(px(if compact { 16. } else { 24. }))
            .h(px(26.))
            .flex()
            .items_center()
            .child(rail_probe)
            .when_some(super::dev_probe(&format!("{prefix}:rail")), |d, probe| {
                d.child(probe)
            })
            .child(track)
            .child(markers)
            .child(track_inset);
        if can_seek {
            let hit = m.rail_bounds.clone();
            let (w_down, t_down) = (weak.clone(), target.clone());
            let hit_down = hit.clone();
            rail = rail.cursor_pointer().on_mouse_down(
                MouseButton::Left,
                move |ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    let Some(rect) = hit_down.get() else {
                        return;
                    };
                    let (track_x, track_w) = rail_track_bounds(rect);
                    let offset = ev.position.x.as_f32() - track_x;
                    let (weak, target) = (w_down.clone(), t_down.clone());
                    let _ = weak.update(cx, |app, cx| {
                        app.video_rail_begin_drag(target, offset, track_w, duration_ms, cx);
                    });
                },
            );
            let (w_move, target_move) = (weak.clone(), target.clone());
            let hit_move = hit.clone();
            rail = rail.on_mouse_move(move |ev: &MouseMoveEvent, _, cx| {
                if ev.pressed_button != Some(MouseButton::Left) {
                    return;
                }
                let Some(rect) = hit_move.get() else {
                    return;
                };
                let (track_x, track_w) = rail_track_bounds(rect);
                let offset = ev.position.x.as_f32() - track_x;
                let _ = target_move;
                let weak = w_move.clone();
                let _ = weak.update(cx, |app, cx| {
                    app.video_rail_drag_to(offset, track_w, duration_ms, true, cx);
                });
            });
            let w_up = weak.clone();
            let w_up_out = weak.clone();
            rail = rail
                .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                    let _ = w_up.update(cx, |app, cx| app.video_rail_finish_drag(cx));
                })
                .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
                    let _ = w_up_out.update(cx, |app, cx| app.video_rail_finish_drag(cx));
                });
        }
        rail
    };

    // 音量 / 静音：播放中走真实命令桥，未播放时直接持久化偏好供下次沿用。
    let muted = m.muted || m.volume == 0;
    let (w_vol, volume, current_muted) = (weak.clone(), m.volume, m.muted);
    let vol_btn = bar_icon_button(
        format!("{prefix}:volume"),
        btn_size,
        if muted {
            IconName::VolumeX
        } else {
            IconName::Volume2
        },
        false,
        false,
        p.accent,
    )
    .on_click(move |_, _, cx| {
        let _ = w_vol.update(cx, |app, cx| {
            if playable {
                app.snapshot_webview.eval_video_cmd("mute");
                cx.notify();
            } else {
                let rate = app.settings.video_playback_rate_x100;
                app.apply_video_playback_prefs(volume, !current_muted, rate);
                app.refresh_video_ui(cx);
            }
        });
    });

    // 放大 / 退出放大：正文原位 → 打开灯箱；灯箱内 → 退出放大回到正文续播。
    let max_btn = if show_maximize {
        let (w_max, mid, mvid) = (weak.clone(), item_id.clone(), vid.clone());
        let max_enabled = if in_lightbox {
            true
        } else {
            ready && supported
        };
        let mut btn = bar_icon_button(
            format!("{prefix}:maximize"),
            btn_size,
            if in_lightbox {
                IconName::Minimize2
            } else {
                IconName::Maximize2
            },
            false,
            false,
            p.accent,
        );
        if max_enabled {
            btn = btn.on_click(move |_, _, cx| {
                let (weak, mid, mvid) = (w_max.clone(), mid.clone(), mvid.clone());
                let _ = weak.update(cx, |app, cx| {
                    if in_lightbox {
                        app.close_video_lightbox(Some(current_sec), cx);
                    } else {
                        app.open_video_lightbox(mid.clone(), mvid.clone(), Some(current_sec), cx);
                    }
                });
            });
        } else {
            btn = btn.opacity(0.45);
        }
        Some(btn)
    } else {
        None
    };

    let separator = div().w(px(1.)).h(px(14.)).bg(hsla(0., 0., 1., 0.18));

    // 记一笔：暂停并在当前时间点新建/继续草稿（只读或宿主未就绪时明确拒绝并视觉降权）。
    let pen_btn = {
        let (pen_weak, pen_target) = (weak.clone(), target.clone());
        let mut pen = bar_icon_button(
            format!("{prefix}:write"),
            btn_size,
            IconName::PenLine,
            false,
            false,
            p.accent,
        )
        .on_click(move |_, window, cx| {
            let (weak, target) = (pen_weak.clone(), pen_target.clone());
            let _ = weak.update(cx, |app, cx| {
                app.media_notes_pen_or_resume(target.clone(), window, cx);
            });
        });
        if !playback_ready || !can_edit {
            pen = pen.opacity(0.5);
        }
        pen
    };

    // 视频笔记面板入口：面板打开高亮，有笔记或未保存草稿显示小圆点。
    let notes_btn = {
        let (notes_weak, notes_target) = (weak.clone(), target.clone());
        let mut btn = bar_icon_button(
            format!("{prefix}:list"),
            btn_size,
            IconName::MessageSquareText,
            panel_open,
            has_notes_dot,
            p.accent,
        )
        .on_click(move |_, _, cx| {
            let (weak, target) = (notes_weak.clone(), notes_target.clone());
            let _ = weak.update(cx, |app, cx| app.toggle_media_notes_panel(target, cx));
        });
        if !can_edit {
            btn = btn.opacity(0.5);
        }
        btn
    };

    // 播放态可见入口：收起播放器 + 更多菜单（不新增第二条控制条；灯箱/快看栏已有各自的退出入口）。
    let show_stop_menu = !floating && !in_lightbox && ready && active && supported;
    let stop_btn = if show_stop_menu {
        let (w_stop, stop_key) = (weak.clone(), format!("rv:stop:{item_id}:{vid}"));
        let stop_probe = stop_key.clone();
        Some(
            div()
                .id(ElementId::Name(stop_key.into()))
                .relative()
                .when_some(super::dev_probe(&stop_probe), |d, probe| d.child(probe))
                .flex_shrink_0()
                .h(px(28.))
                .px(px(6.))
                .rounded(px(RADIUS_CHIP))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .occlude()
                .text_size(px(11.5))
                .text_color(hsla(0., 0., 1., 0.9))
                .hover(|s| s.bg(hsla(0., 0., 1., 0.16)).text_color(white))
                .child(crate::i18n::t("收起播放器"))
                .on_click(move |_, _, cx| {
                    let _ = w_stop.update(cx, |app, cx| {
                        app.video.deactivate_video();
                        app.refresh_video_ui(cx);
                    });
                }),
        )
    } else {
        None
    };
    let more_btn = if show_stop_menu {
        let (w_more, mid, mvid) = (weak.clone(), item_id.clone(), vid.clone());
        Some(
            bar_icon_button(
                format!("rv:more:{item_id}:{vid}"),
                btn_size,
                IconName::Ellipsis,
                false,
                false,
                p.accent,
            )
            .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                let pos = ev.position;
                let (weak, mid, mvid) = (w_more.clone(), mid.clone(), mvid.clone());
                let _ = weak.update(cx, |app, cx| {
                    let is_first = app
                        .clip_reader
                        .as_ref()
                        .and_then(|c| c.item.as_ref())
                        .and_then(|i| i.effective_videos().into_iter().next())
                        .is_some_and(|v| v.id == mvid);
                    app.open_inline_video_context_menu(
                        mid.clone(),
                        mvid.clone(),
                        is_first,
                        pos,
                        cx,
                    );
                });
            }),
        )
    } else {
        None
    };

    let mut bar = h_flex()
        .id(format!("{prefix}:bar"))
        .relative()
        .flex_shrink_0()
        .w(px(width))
        .max_w_full()
        .h(px(38.))
        .px(px(pad_x))
        .gap(px(gap))
        .items_center()
        .text_color(white)
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(|_, _, cx| cx.stop_propagation())
        .when(video_bar_stops_scroll(in_lightbox), |d| {
            d.on_scroll(|_, _, cx| cx.stop_propagation())
        })
        .child(bar_probe)
        .child(play_btn)
        .child(time_label)
        .child(rail)
        .child(vol_btn);
    if let Some(btn) = max_btn {
        bar = bar.child(btn);
    }
    bar = bar.child(separator).child(pen_btn).child(notes_btn);
    if let Some(stop) = stop_btn {
        bar = bar
            .child(div().w(px(1.)).h(px(14.)).bg(hsla(0., 0., 1., 0.18)))
            .child(stop);
    }
    if let Some(more) = more_btn {
        bar = bar.child(more);
    }
    if floating {
        bar = bar
            .rounded(px(RADIUS_CARD))
            .bg(hsla(0., 0., 0.08, 0.78))
            .border_1()
            .border_color(hsla(0., 0., 1., 0.14));
    } else {
        bar = bar
            .when(!in_lightbox, |d| {
                d.rounded_b(px(crate::palette::RADIUS_CONTROL))
            })
            .bg(rgb(0x181920));
    }
    bar
}

/// 正文静态封面态下方的信息行（沿用既有比例/体积/放大/`···` 入口；不叠第二条控制条）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_idle_video_info_bar(
    p: Palette,
    item_id: &ItemId,
    vid: &str,
    is_first_video: bool,
    bytes: u64,
    ratio_tag: &'static str,
    supported: bool,
    bar_w: f32,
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

    if supported {
        let (weak_lb, lid, lvid) = (weak.clone(), item_id.clone(), vid.to_string());
        actions = actions.child(
            div()
                .id(ElementId::Name(format!("rv:zoom:{item_id}:{vid}").into()))
                .relative()
                .when_some(
                    super::dev_probe(&format!("rv:zoom:{item_id}:{vid}")),
                    |d, probe| d.child(probe),
                )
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
            .relative()
            .when_some(
                super::dev_probe(&format!("rv:more:{item_id}:{vid}")),
                |d, probe| d.child(probe),
            )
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
