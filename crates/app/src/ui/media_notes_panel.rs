//! 媒体标注右侧面板与布局避让几何（从 `media_notes` 拆出，单一来源供灯箱 / 预览 / 详情共享）。

use std::cell::Cell;
use std::rc::Rc;

use fullfold_core::media_notes::MEDIA_NOTES_MAX;
use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::palette::{RADIUS_CONTROL, RADIUS_NOTIFICATION};
use crate::state::media_notes::*;
use crate::ui::image_viewer::{ViewerRect, ViewerSurface};
use crate::ui::media_notes::panel_icon_button;
use crate::ui::widgets::{icon_el, popup_shadow, text_button, TextButtonKind};
use crate::AppView;

/// 媒体标注面板宽度上限与顶部安全区（为顶层关闭键等角落按钮让位）。
pub(crate) const MEDIA_NOTES_PANEL_MAX_W: f32 = 292.0;
pub(crate) const MEDIA_NOTES_PANEL_TOP_SAFE: f32 = 60.0;
/// 面板 / 原生 WebView 之间的水平间隔。
pub(crate) const MEDIA_NOTES_PANEL_GAP: f32 = 12.0;

/// 右侧标注面板矩形（含最大高度；渲染与视频布局避让共用同一份几何）。
pub(crate) fn media_notes_panel_rect(
    viewport_w: f32,
    viewport_h: f32,
    area: ViewerRect,
    has_viewer: bool,
) -> ViewerRect {
    let panel_w = MEDIA_NOTES_PANEL_MAX_W.min((viewport_w - 24.0).max(180.0));
    let (x, y) = if has_viewer {
        (
            (area.x + area.w - panel_w - 14.0)
                .clamp(8.0, (viewport_w - panel_w - 8.0).max(8.0)),
            // 统一避让顶部 60px：关闭键 / 放大灯箱顶端按钮 / 预览浮层按钮都落在该带内。
            (area.y + MEDIA_NOTES_PANEL_TOP_SAFE).clamp(8.0, (viewport_h - 160.0).max(8.0)),
        )
    } else {
        (
            (viewport_w - panel_w - 17.0).max(8.0),
            67.0_f32.min((viewport_h - 160.0).max(8.0)),
        )
    };
    let max_h = (viewport_h - y - 12.0).clamp(120.0, 430.0);
    ViewerRect::new(x, y, panel_w, max_h)
}

pub(super) fn append_bounds_probe(
    slot: Rc<Cell<Option<ViewerRect>>>,
    weak: WeakEntity<AppView>,
) -> impl IntoElement {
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
                let notify = weak.clone();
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
}

impl AppView {
    fn media_notes_viewer_area(&self) -> (ViewerRect, bool) {
        if let Some(vp) = self.viewer_viewport(ViewerSurface::Overlay) {
            (vp.rect, true)
        } else {
            (
                ViewerRect::new(0.0, 0.0, self.viewport_w.max(1.0), self.viewport_h.max(1.0)),
                false,
            )
        }
    }

    /// 当前打开目标的标注面板几何（渲染与视频布局避让共用）。
    pub(crate) fn media_notes_panel_geometry(&self) -> Option<ViewerRect> {
        let target = self.media_notes_current_target()?;
        if !self.media_notes.panel_open_for(&target) {
            return None;
        }
        let (area, has_viewer) = self.media_notes_viewer_area();
        Some(media_notes_panel_rect(
            self.viewport_w,
            self.viewport_h,
            area,
            has_viewer,
        ))
    }

    /// 预览舞台可用宽度：标注面板打开时把舞台限制在其左侧（同中心布局下的最大宽度）。
    pub(crate) fn media_notes_video_avail_w(&self, center_x: f32, avail_w: f32) -> f32 {
        let Some(panel) = self.media_notes_panel_geometry() else {
            return avail_w;
        };
        let right_limit = panel.x - MEDIA_NOTES_PANEL_GAP;
        let max_w = ((right_limit - center_x) * 2.0).max(120.0);
        avail_w.min(max_w)
    }

    /// 原生 WebView 必须裁掉的 GPUI 顶层标注浮层矩形（绝对逻辑坐标）。
    /// 放大灯箱内标注改为页内 `#ffnote` 毛玻璃浮层，不再裁剪视频原生层。
    pub(crate) fn media_notes_overlay_exclude_rects(
        &self,
    ) -> Vec<crate::platform::webview::LogicalRect> {
        use crate::platform::webview::LogicalRect;
        let mut out = Vec::new();
        if let Some(prompt) = self.clipboard_prompt.prompt.as_ref() {
            let failed = matches!(
                prompt.phase,
                crate::state::clipboard_prompt::ClipboardPromptPhase::Failed(_)
            );
            out.push(crate::ui::clipboard_prompt::clipboard_prompt_exclude_rect(
                self.viewport_w,
                failed,
            ));
        }
        if self.video_overlay_usable() {
            return out;
        }
        let Some(target) = self.media_notes_current_target() else {
            return out;
        };
        if self.media_notes.panel_open_for(&target)
            && let Some(rect) = self.media_notes.panel_bounds.get()
            && rect.w > 0.5
            && rect.h > 0.5
        {
            out.push(LogicalRect::new(rect.x, rect.y, rect.w, rect.h));
        }
        if self
            .media_notes
            .editor
            .as_ref()
            .is_some_and(|editor| editor.target == target)
            && let Some(rect) = self.media_notes.editor_bounds.get()
            && rect.w > 0.5
            && rect.h > 0.5
        {
            out.push(LogicalRect::new(rect.x, rect.y, rect.w, rect.h));
        }
        out
    }

    /// 视频编辑浮卡的允许放置区域：始终落在控制条下方，并在标注面板打开时避开右栏。
    pub(crate) fn media_notes_editor_view(&self, bar: ViewerRect) -> ViewerRect {
        let left = 10.0;
        let right = self
            .media_notes_panel_geometry()
            .map(|panel| (panel.x - MEDIA_NOTES_PANEL_GAP).max(left + 1.0))
            .unwrap_or((self.viewport_w - 10.0).max(left + 1.0));
        let top = (bar.y + bar.h + 6.0).clamp(10.0, (self.viewport_h - 10.0).max(10.0));
        let height = (self.viewport_h - 10.0 - top).max(1.0);
        ViewerRect::new(left, top, (right - left).max(1.0), height)
    }

    /// 右侧记录面板（根层绝对定位，避免被预览/滚动容器裁切）。
    pub(crate) fn render_media_notes_panel(&mut self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        // 视频放大灯箱仅在页内 `#ffnote` 真正就绪时接管；未就绪/失败保留 GPUI 面板兜底。
        if self.video_overlay_usable() {
            return None;
        }
        let target = self.media_notes_current_target()?;
        if !self.media_notes.panel_open_for(&target) {
            return None;
        }
        let p = self.palette;
        let is_video = target.is_video();
        let notes: Vec<(String, Option<u64>, String)> = match &target {
            MediaNoteTarget::Image { item_id } => self
                .media_notes_item(item_id)
                .map(|item| {
                    item.image_notes
                        .iter()
                        .map(|note| (note.id.clone(), None, note.text.clone()))
                        .collect()
                })
                .unwrap_or_default(),
            MediaNoteTarget::Video { item_id, video_id } => self
                .media_notes_item(item_id)
                .map(|item| {
                    notes_for_video(&item.video_notes, video_id)
                        .into_iter()
                        .map(|note| (note.id, Some(note.at_ms), note.text))
                        .collect()
                })
                .unwrap_or_default(),
        };
        let total_count = self
            .media_notes_item(target.item_id())
            .map(|item| match target {
                MediaNoteTarget::Image { .. } => item.image_notes.len(),
                MediaNoteTarget::Video { .. } => item.video_notes.len(),
            })
            .unwrap_or_else(|| notes.len());
        let count_over_limit = total_count > MEDIA_NOTES_MAX;
        let has_draft = self.media_notes.drafts.contains_key(&target);
        let selected = self.media_notes.selected_note_id(&target).map(str::to_string);
        let (area, has_viewer) = self.media_notes_viewer_area();
        let panel_rect = media_notes_panel_rect(self.viewport_w, self.viewport_h, area, has_viewer);
        let panel_w = panel_rect.w;
        let (x, y) = (panel_rect.x, panel_rect.y);
        let max_h = panel_rect.h;
        let panel_probe = append_bounds_probe(
            self.media_notes.panel_bounds.clone(),
            cx.weak_entity(),
        );

        let title = if is_video {
            crate::i18n::t("视频笔记")
        } else {
            crate::i18n::t("图片标注")
        };
        let mut list = v_flex().w_full().gap(px(6.));
        for (ix, (note_id, at_ms, text)) in notes.into_iter().enumerate() {
            let chosen = selected.as_deref() == Some(note_id.as_str());
            let label = match at_ms {
                Some(ms) => format_note_timestamp(ms),
                None => crate::i18n::tf("标注 {n}", &[("n", format!("{}", ix + 1))]),
            };
            let click_target = target.clone();
            let click_id = note_id.clone();
            let edit_target = target.clone();
            let edit_id = note_id.clone();
            let del_target = target.clone();
            let del_id = note_id.clone();
            let card_id = format!("media-record:{}:{}", note_id, ix);
            let probe_key = card_id.clone();
            let card = v_flex()
                .id(card_id)
                .relative()
                .when_some(crate::ui::video::dev_probe(&probe_key), |d, probe| d.child(probe))
                .w_full()
                .p(px(8.))
                .gap(px(4.))
                .rounded(px(RADIUS_CONTROL))
                .bg(p.subtle)
                .border_1()
                .border_color(if chosen { p.accent } else { crate::palette::transparent() })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.media_notes_select_record(
                        click_target.clone(),
                        click_id.clone(),
                        at_ms,
                        cx,
                    );
                }))
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .gap(px(2.))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px(11.))
                                .text_color(p.text_tertiary)
                                .child(label),
                        )
                        .child(
                            panel_icon_button(
                                &p,
                                format!("media-edit:{}:{}", note_id, ix),
                                IconName::Pencil,
                                p.text_tertiary,
                                false,
                            )
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                cx.stop_propagation();
                                this.media_notes_edit_note(
                                    edit_target.clone(),
                                    &edit_id,
                                    window,
                                    cx,
                                );
                            })),
                        )
                        .child(
                            panel_icon_button(
                                &p,
                                format!("media-delete:{}:{}", note_id, ix),
                                IconName::Trash,
                                p.text_tertiary,
                                true,
                            )
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.delete_media_note(del_target.clone(), del_id.clone(), cx);
                            })),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .text_size(px(12.5))
                        .line_height(relative(1.5))
                        .text_color(p.text)
                        .child(text),
                );
            list = list.child(card);
        }

        let footer = if has_draft {
            let action_target = target.clone();
            div().w_full().child(
                text_button(
                    &p,
                    "media-panel-add",
                    TextButtonKind::Ghost,
                    self.hover_value("media-panel-add"),
                )
                .relative()
                .when_some(crate::ui::video::dev_probe("media-panel-add"), |d, probe| {
                    d.child(probe)
                })
                .w_full()
                .justify_start()
                .cursor_pointer()
                .child(icon_el(IconName::PenLine, 13., p.text_secondary))
                .child(crate::i18n::t("继续编辑草稿"))
                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                    this.set_hover_target("media-panel-add", if *hovered { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.media_notes_pen_or_resume(action_target.clone(), window, cx);
                })),
            )
        } else if is_video {
            let action_target = target.clone();
            div().w_full().child(
                text_button(
                    &p,
                    "media-panel-add",
                    TextButtonKind::Ghost,
                    self.hover_value("media-panel-add"),
                )
                .relative()
                .when_some(crate::ui::video::dev_probe("media-panel-add"), |d, probe| {
                    d.child(probe)
                })
                .w_full()
                .justify_start()
                .cursor_pointer()
                .child(icon_el(IconName::Plus, 13., p.text_secondary))
                .child(crate::i18n::t("记下当前画面"))
                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                    this.set_hover_target("media-panel-add", if *hovered { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.media_notes_pen_or_resume(action_target.clone(), window, cx);
                })),
            )
        } else {
            div()
                .w_full()
                .text_size(px(12.))
                .line_height(relative(1.5))
                .text_color(p.text_tertiary)
                .child(crate::i18n::t("点击图片上的位置，写下标注。"))
        };

        let header = h_flex()
            .w_full()
            .items_center()
            .gap(px(6.))
            .child(
                div()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child(title),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(if count_over_limit { p.danger } else { p.text_tertiary })
                    .child(format!("{total_count}/{MEDIA_NOTES_MAX}")),
            )
            .child(div().flex_1())
            .child(
                panel_icon_button(
                    &p,
                    "media-panel-close".to_string(),
                    IconName::X,
                    p.text_tertiary,
                    false,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.close_media_note_editor_stash(cx);
                    this.media_notes.panel_target = None;
                    this.media_notes.panel_bounds.set(None);
                    cx.notify();
                })),
            );

        let inner = v_flex()
            .id("media-panel-scroll")
            .w_full()
            .max_h(px((max_h - 18.0).max(80.0)))
            .gap(px(6.))
            .child(header)
            .child(list)
            .child(footer)
            .overflow_y_scrollbar();

        Some(
            div()
                .id("media-notes-panel")
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(panel_w))
                .p(px(9.))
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
                .child(panel_probe)
                .child(inner),
        )
    }

}
