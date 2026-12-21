//! 媒体标注界面原语：快看/详情轻入口、图上编号定位、右侧记录面板、
//! 浮动编辑卡与视频进度条笔记控制条。


use fullfold_core::media_notes::{note_char_count, MEDIA_NOTE_MAX_CHARS, MEDIA_NOTES_MAX};
use fullfold_core::{ImageNote, VideoNote};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Textarea;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::palette::{alpha_mul, Palette, RADIUS_CHIP, RADIUS_CONTROL, RADIUS_NOTIFICATION, RADIUS_PILL};
use crate::ui::media_notes_panel::append_bounds_probe;
use crate::state::media_notes::*;
use crate::state::media_notes_queue::{draft_save_issue, MediaNotesDraftIssue};
use crate::ui::image_viewer::{ViewerSurface, ViewerRect, ViewerViewport};
use crate::ui::tooltip::{with_icon_tip, TipPlacement};
use crate::ui::widgets::{icon_el, popup_shadow, text_button, TextButtonKind};
use crate::AppView;

/// 视频笔记控制条渲染所需的只读快照（来自已加载条目 + 播放页时钟）。
#[derive(Clone, Debug)]
pub(crate) struct VideoNotesBarModel {
    pub target: MediaNoteTarget,
    pub width: f32,
    pub duration_ms: u64,
    pub current_ms: u64,
    pub playing: bool,
    pub panel_open: bool,
    pub notes: Vec<VideoNote>,
    pub has_draft: bool,
    pub can_edit: bool,
    /// 视频宿主 Ready 且挂载目标视频；未就绪时新建/跳转将被明确拒绝。
    pub playback_ready: bool,
    /// 进度轨拖动中的预览毫秒（仅用于显示，松手后才真正 seek）。
    pub drag_ms: Option<u64>,
}

impl VideoNotesBarModel {
    /// 控制条显示的当前毫秒：拖动预览优先，其次宿主时钟。
    pub(crate) fn display_ms(&self) -> u64 {
        self.drag_ms.unwrap_or(self.current_ms)
    }
}

fn note_display_count(notes: &[ImageNote]) -> usize {
    notes.len()
}

pub(super) fn panel_icon_button(
    p: &Palette,
    id: String,
    icon: IconName,
    color: Hsla,
    danger: bool,
) -> Stateful<Div> {
    let probe_key = id.clone();
    div()
        .id(id)
        .relative()
        .when_some(crate::ui::video::dev_probe(&probe_key), |d, probe| d.child(probe))
        .w(px(22.))
        .h(px(22.))
        .rounded(px(RADIUS_CHIP))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(move |style| {
            let hover_bg = if danger {
                alpha_mul(p.danger, 0.12)
            } else {
                p.hover
            };
            let hover_fg = if danger { p.danger } else { p.text };
            style.bg(hover_bg).text_color(hover_fg)
        })
        .child(icon_el(icon, 12.5, color))
}

impl AppView {
    /// 快看/详情顶栏的轻入口按钮：图标 + 悬停提示，不增加任何图库常驻入口。
    pub(crate) fn render_media_notes_entry_button(
        &mut self,
        key: &'static str,
        placement: TipPlacement,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let target = self.media_notes_current_target()?;
        let (count, is_video) = match &target {
            MediaNoteTarget::Image { item_id } => {
                let count = self
                    .media_notes_item(item_id)
                    .map(|item| note_display_count(&item.image_notes))
                    .unwrap_or(0);
                (count, false)
            }
            MediaNoteTarget::Video { item_id, video_id } => {
                let count = self
                    .media_notes_item(item_id)
                    .map(|item| notes_for_video(&item.video_notes, video_id).len())
                    .unwrap_or(0);
                (count, true)
            }
        };
        let active = self.media_notes.panel_open_for(&target);
        let has_dot = count > 0 || self.media_notes.drafts.contains_key(&target);
        let hover = self.hover_value(key);
        let p = self.palette;
        let fg = if active { p.accent } else { p.text_secondary };
        let btn = div()
            .id(key)
            .relative()
            .w(px(28.))
            .h(px(28.))
            .rounded(px(7.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(if active {
                p.accent_soft
            } else {
                alpha_mul(p.hover, hover)
            })
            .child(icon_el(IconName::MessageSquareText, 14.5, fg))
            .when(has_dot, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(4.5))
                        .right(px(4.5))
                        .w(px(4.))
                        .h(px(4.))
                        .rounded(px(RADIUS_PILL))
                        .bg(fg),
                )
            })
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                this.set_hover_target(key, if *hovered { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.toggle_media_notes_panel(target.clone(), cx);
            }));
        let base = if is_video {
            crate::i18n::t("视频笔记")
        } else {
            crate::i18n::t("图片标注")
        };
        let label = if count > 0 {
            format!("{base} · {count}")
        } else {
            base.to_string()
        };
        Some(with_icon_tip(
            btn,
            &self.palette,
            self.active_tip(),
            key,
            placement,
            &label,
            None,
        ))
    }

    /// 画布内的编号标注层：按当前缩放/平移后的原图矩形定位，裁切由画布承担。
    pub(crate) fn render_media_note_pins(
        &mut self,
        surface: ViewerSurface,
        vp: &ViewerViewport,
        scale: f32,
        pan: (f32, f32),
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if surface != ViewerSurface::Overlay {
            return None;
        }
        let target = self.media_notes_image_target()?;
        let MediaNoteTarget::Image { item_id } = &target else {
            return None;
        };
        let panel_open = self.media_notes.panel_open_for(&target);
        let editor_here = self
            .media_notes
            .editor
            .as_ref()
            .is_some_and(|editor| editor.target == target);
        let draft_pin = if editor_here {
            self.media_notes
                .draft_for(&target)
                .filter(|draft| draft.is_new())
                .map(|draft| (draft.x, draft.y))
        } else {
            None
        };
        if !panel_open && draft_pin.is_none() {
            return None;
        }
        let notes = if panel_open {
            self.media_notes_item(item_id)
                .map(|item| item.image_notes.clone())
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let image_rect = vp.image_rect(scale, pan);
        let canvas_rect = vp.rect;
        let p = self.palette;
        let mut layer = div().absolute().inset_0().size_full();
        if panel_open {
            let selected = self.media_notes.selected_note_id(&target).map(str::to_string);
            for (ix, note) in notes.into_iter().enumerate() {
                let (local_x, local_y) = pin_local_position(image_rect, canvas_rect, note.x, note.y);
                let (center_x, center_y) = clamp_pin_center(
                    (local_x, local_y),
                    canvas_rect,
                    MEDIA_NOTE_PIN_RADIUS,
                );
                let chosen = selected.as_deref() == Some(note.id.as_str());
                let click_target = target.clone();
                let note_id = note.id.clone();
                let pin = div()
                    .id(ElementId::Name(format!("media:pin:{}:{}", note.id, ix).into()))
                    .absolute()
                    .left(px(center_x - MEDIA_NOTE_PIN_RADIUS))
                    .top(px(center_y - MEDIA_NOTE_PIN_RADIUS))
                    .w(px(21.))
                    .h(px(21.))
                    .rounded(px(RADIUS_PILL))
                    .flex()
                    .items_center()
                    .justify_center()
                    .border_1()
                    .border_color(hsla(0., 0., 1., 0.95))
                    .bg(if chosen {
                        p.accent
                    } else {
                        hsla(0., 0., 0., 0.68)
                    })
                    .text_size(px(11.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(0., 0., 1., 0.98))
                    .cursor_pointer()
                    .occlude()
                    .child(format!("{}", ix + 1))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.media_notes_select_record(click_target.clone(), note_id.clone(), None, cx);
                    }));
                layer = layer.child(pin);
            }
        }
        if let Some((x, y)) = draft_pin {
            let (local_x, local_y) = pin_local_position(image_rect, canvas_rect, x, y);
            let (center_x, center_y) = clamp_pin_center(
                (local_x, local_y),
                canvas_rect,
                MEDIA_NOTE_DRAFT_PIN_RADIUS,
            );
            layer = layer.child(
                div()
                    .absolute()
                    .left(px(center_x - MEDIA_NOTE_DRAFT_PIN_RADIUS))
                    .top(px(center_y - MEDIA_NOTE_DRAFT_PIN_RADIUS))
                    .w(px(13.))
                    .h(px(13.))
                    .rounded(px(RADIUS_PILL))
                    .border_1()
                    .border_color(hsla(0., 0., 1., 0.9))
                    .bg(p.accent),
            );
        }
        Some(layer)
    }

    /// 浮动编辑卡：图片锚定原图点击点，视频锚定进度轨当前时间上方。
    pub(crate) fn render_media_notes_editor(&mut self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        // 视频放大灯箱仅在页内 `#ffnote` 真正就绪时接管；未就绪/失败保留 GPUI 编辑卡兜底。
        if self.video_overlay_usable() {
            return None;
        }
        let (target, input) = self
            .media_notes
            .editor
            .as_ref()
            .map(|editor| (editor.target.clone(), editor.input.clone()))?;
        if self.media_notes_current_target().as_ref() != Some(&target) {
            return None;
        }
        let draft = self.media_notes.draft_for(&target)?.clone();
        let p = self.palette;
        let is_video = target.is_video();
        let width = 275.0_f32.min((self.viewport_w - 24.0).max(180.0));
        let full_view = ViewerRect::new(0.0, 0.0, self.viewport_w.max(1.0), self.viewport_h.max(1.0));
        let rail_bounds = self.media_notes.rail_bounds.get();
        let bar_bounds = self.media_notes.bar_bounds.get();
        let anchor = if is_video {
            let duration = self.media_notes_effective_video_duration(&target);
            let ratio = video_progress_ratio(draft.at_ms, duration);
            if let Some(rail) = rail_bounds {
                let (track_x, inner_w) = rail_track_bounds(rail);
                // 浮卡落在控制条下方，避免被内嵌 WebView 原生子窗口遮挡。
                (track_x + inner_w * ratio, rail.y + rail.h + 34.0)
            } else if let Some(bar) = bar_bounds {
                (bar.x + bar.w * ratio, bar.y + bar.h + 34.0)
            } else {
                (
                    self.viewport_w * 0.5 - 242.5 + 485.0 * ratio,
                    (self.viewport_h - 86.0).max(12.0),
                )
            }
        } else if let Some(vp) = self.viewer_viewport(ViewerSurface::Overlay) {
            let scale = self.viewer_scale(ViewerSurface::Overlay, &vp);
            let pan = self.viewer_pan(ViewerSurface::Overlay);
            let rect = vp.image_rect(scale, pan);
            (
                rect.x + rect.w * draft.x.clamp(0.01, 0.99),
                rect.y + rect.h * draft.y.clamp(0.01, 0.99),
            )
        } else {
            (self.viewport_w * 0.5, self.viewport_h * 0.5)
        };
        let save_issue = self
            .media_notes_item(target.item_id())
            .and_then(|item| draft_save_issue(&target, &draft, item));
        let editor_h = if save_issue.is_some() { 168.0 } else { 140.0 };
        let up = is_video && rail_bounds.is_none();
        let view = if is_video {
            bar_bounds
                .or_else(|| {
                    rail_bounds.map(|rail| {
                        ViewerRect::new(rail.x, rail.y, rail.w, rail.h + 12.0)
                    })
                })
                .map(|bar| self.media_notes_editor_view(bar))
                .unwrap_or(full_view)
        } else {
            full_view
        };
        let (x, y) = place_note_editor(anchor, (width, editor_h), view, up);
        let editor_probe = append_bounds_probe(
            self.media_notes.editor_bounds.clone(),
            cx.weak_entity(),
        );

        let shell = div()
            .w_full()
            .rounded(px(RADIUS_CONTROL))
            .border_1()
            .border_color(p.border)
            .bg(p.subtle)
            .overflow_hidden()
            .child(Textarea::new(&input).appearance(false).h(px(88.)));

        let label = if is_video {
            format_note_timestamp(draft.at_ms)
        } else {
            crate::i18n::t("图片标注").to_string()
        };
        let text_count = note_char_count(&draft.text);
        let too_long = text_count > MEDIA_NOTE_MAX_CHARS;
        let can_save = save_issue.is_none();
        let issue_text: Option<String> = match &save_issue {
            Some(MediaNotesDraftIssue::TooLong { count }) => Some(crate::i18n::tf(
                "已超出 {max} 字（当前 {count} 字），请删减后再保存",
                &[
                    ("max", format!("{MEDIA_NOTE_MAX_CHARS}")),
                    ("count", format!("{count}")),
                ],
            )),
            Some(MediaNotesDraftIssue::TooMany { existing }) => Some(crate::i18n::tf(
                "最多保存 {max} 条标注（当前 {count} 条），请先删除不需要的标注",
                &[
                    ("max", format!("{MEDIA_NOTES_MAX}")),
                    ("count", format!("{existing}")),
                ],
            )),
            Some(MediaNotesDraftIssue::MissingEdit) => {
                Some(crate::i18n::t("要编辑的标注已不存在，请复制内容后重新添加").to_string())
            }
            _ => None,
        };
        let save_hover = self.hover_value("media-editor-save");
        let cancel_hover = self.hover_value("media-editor-cancel");
        let mut save_btn = text_button(
            &p,
            "media-editor-save",
            TextButtonKind::Primary,
            save_hover,
        )
        .relative()
        .when_some(crate::ui::video::dev_probe("media-editor-save"), |d, probe| {
            d.child(probe)
        })
        .h(px(24.))
        .px(px(9.))
        .text_size(px(11.5))
        .rounded(px(RADIUS_CHIP));
        if can_save {
            save_btn = save_btn
                .cursor_pointer()
                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                    this.set_hover_target("media-editor-save", if *hovered { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.save_media_note_editor(cx);
                }));
        } else {
            save_btn = save_btn.opacity(0.45);
        }
        let cancel_btn = text_button(
            &p,
            "media-editor-cancel",
            TextButtonKind::Secondary,
            cancel_hover,
        )
        .relative()
        .when_some(crate::ui::video::dev_probe("media-editor-cancel"), |d, probe| {
            d.child(probe)
        })
        .h(px(24.))
        .px(px(9.))
        .text_size(px(11.5))
        .rounded(px(RADIUS_CHIP))
        .cursor_pointer()
        .child(crate::i18n::t("取消"))
        .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
            this.set_hover_target("media-editor-cancel", if *hovered { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.discard_media_note_editor(cx);
        }));

        Some(
            v_flex()
                .id("media-notes-editor")
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(width))
                .p(px(8.))
                .gap(px(6.))
                .rounded(px(RADIUS_NOTIFICATION))
                .bg(p.raised)
                .border_1()
                .border_color(p.border)
                .shadow(popup_shadow(p.is_dark))
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .child(editor_probe)
                .child(shell)
                .when_some(issue_text, |card, message| {
                    card.child(
                        div()
                            .w_full()
                            .text_size(px(11.))
                            .line_height(relative(1.35))
                            .text_color(p.danger)
                            .child(message),
                    )
                })
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            h_flex()
                                .flex_1()
                                .min_w(px(0.))
                                .items_center()
                                .gap(px(5.))
                                .child(
                                    div()
                                        .min_w(px(0.))
                                        .text_size(px(11.))
                                        .text_color(p.text_tertiary)
                                        .child(label),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(if too_long { p.danger } else { p.text_tertiary })
                                        .child(format!("{text_count}/{MEDIA_NOTE_MAX_CHARS}")),
                                ),
                        )
                        .child(cancel_btn)
                        .child(save_btn),
                ),
        )
    }

    /// 当前视频目标的稳定时长（优先实测播放页 Meta，其次条目元数据）。
    pub(crate) fn media_notes_effective_video_duration(&self, target: &MediaNoteTarget) -> u64 {
        let clock = self.media_notes.clock(target);
        if clock.duration_ms > 0 {
            return clock.duration_ms;
        }
        let Some(video_id) = target.video_id() else {
            return 0;
        };
        self.media_notes_item(target.item_id())
            .and_then(|item| {
                item.effective_videos()
                    .into_iter()
                    .find(|video| video.id == video_id)
                    .map(|video| video.duration_ms)
            })
            .unwrap_or(0)
    }

}
