//! 信息栏局部锚定弹层（对齐第九版主稿 `attachLocal`：透明无蒙层）。
//!
//! - 场景 20 / 64：`tagPopover`（`222–280px`，搜索或新建输入、多选勾选、完成按钮）。
//! - 场景 13：`miniList`（`286px`，已选列表与逐行 `×` 剔除）。
use std::collections::HashSet;
use std::path::PathBuf;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Enter, Escape, Input, InputState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use super::*;

mod legacy_external_tag_card;
mod local_tag_card;
mod selection_list;

pub(crate) enum InspectorPopover {
    Tags {
        batch: bool,
        external: bool,
        anchor_key: Option<&'static str>,
        input: Entity<InputState>,
        anchor: (f32, f32),
        anim: crate::motion::Tween,
        staged_add: HashSet<String>,
        staged_remove: HashSet<String>,
        staged_create: Vec<String>,
        ime_esc_consumed: std::rc::Rc<std::cell::Cell<bool>>,
        _observe: Subscription,
    },
    SelectionList {
        external: bool,
        anchor: (f32, f32),
        anim: crate::motion::Tween,
    },
    ImageExport {
        ids: Vec<ItemId>,
        skipped_external: usize,
        dest_dir: Option<PathBuf>,
        anchor: (f32, f32),
        anchor_key: Option<&'static str>,
        anim: crate::motion::Tween,
    },
}

impl InspectorPopover {
    pub(crate) fn anim_value(&self, now: web_time::Instant) -> f32 {
        match self {
            Self::Tags { anim, .. }
            | Self::SelectionList { anim, .. }
            | Self::ImageExport { anim, .. } => anim.value(now).clamp(0.0, 1.0),
        }
    }

    pub(crate) fn anim_done(&self, now: web_time::Instant) -> bool {
        match self {
            Self::Tags { anim, .. }
            | Self::SelectionList { anim, .. }
            | Self::ImageExport { anim, .. } => anim.done(now),
        }
    }
}

pub(super) fn new_anchor_tween(reduce_motion: bool) -> crate::motion::Tween {
    let mut t = crate::motion::Tween::new(0.0);
    if reduce_motion {
        t.jump(1.0);
    } else {
        t.retarget(1.0, crate::motion::ANCHOR_MOTION_MS, crate::motion::Curve::EaseOut, web_time::Instant::now());
    }
    t
}

impl AppView {
    pub(crate) fn open_tag_popover(
        &mut self,
        batch: bool,
        external: bool,
        anchor_key: Option<&'static str>,
        anchor: (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_transient_overlays();
        let placeholder = if external {
            crate::i18n::t("搜索或新建标签…")
        } else {
            crate::i18n::t("搜索或添加标签")
        };
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(placeholder)
        });
        input.read(cx).focus_handle(cx).focus(window, cx);
        let _observe = cx.observe(&input, |_, _, cx| cx.notify());
        let anim = new_anchor_tween((cx.reduce_motion() || !crate::motion::ui_motion_enabled()));
        self.navigation.inspector_popover = Some(InspectorPopover::Tags {
            batch,
            external,
            anchor_key,
            input,
            anchor,
            anim,
            staged_add: HashSet::new(),
            staged_remove: HashSet::new(),
            staged_create: Vec::new(),
            ime_esc_consumed: std::rc::Rc::new(std::cell::Cell::new(false)),
            _observe,
        });
        cx.notify();
    }

    pub(crate) fn open_selection_list_popover(
        &mut self,
        external: bool,
        anchor: (f32, f32),
        cx: &mut Context<Self>,
    ) {
        self.dismiss_transient_overlays();
        let anim = new_anchor_tween((cx.reduce_motion() || !crate::motion::ui_motion_enabled()));
        self.navigation.inspector_popover = Some(InspectorPopover::SelectionList { external, anchor, anim });
        cx.notify();
    }

    pub(crate) fn close_inspector_popover(&mut self, cx: &mut Context<Self>) {
        if self.navigation.inspector_popover.take().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn render_inspector_popover(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        enum Kind {
            Tags {
                batch: bool,
                external: bool,
                input: Entity<InputState>,
                anchor: (f32, f32),
            },
            SelectionList {
                external: bool,
                anchor: (f32, f32),
            },
            ImageExport {
                ids: Vec<ItemId>,
                skipped_external: usize,
                dest_dir: Option<PathBuf>,
                anchor: (f32, f32),
                anchor_key: Option<&'static str>,
            },
        }
        let tag_key = match self.navigation.inspector_popover.as_ref()? {
            InspectorPopover::Tags { anchor_key, .. } => *anchor_key,
            _ => None,
        };
        let kind = match self.navigation.inspector_popover.as_ref()? {
            InspectorPopover::Tags {
                batch,
                external,
                input,
                anchor,
                ..
            } => Kind::Tags {
                batch: *batch,
                external: *external,
                input: input.clone(),
                anchor: *anchor,
            },
            InspectorPopover::SelectionList { external, anchor, .. } => Kind::SelectionList {
                external: *external,
                anchor: *anchor,
            },
            InspectorPopover::ImageExport {
                ids,
                skipped_external,
                dest_dir,
                anchor,
                anchor_key,
                ..
            } => Kind::ImageExport {
                ids: ids.clone(),
                skipped_external: *skipped_external,
                dest_dir: dest_dir.clone(),
                anchor: *anchor,
                anchor_key: *anchor_key,
            },
        };
        let (panel, w, est_h, anchor, anchor_key) = match kind {
            Kind::Tags {
                batch,
                external,
                input,
                anchor,
            } => {
                let w = 264.0_f32.min((self.viewport_w - 24.0).max(222.0));
                (self.render_tag_popover_card(batch, external, input, w, cx), w, 290.0, anchor, tag_key)
            }
            Kind::SelectionList { external, anchor } => {
                let w = 286.0_f32.min((self.viewport_w - 24.0).max(220.0));
                (self.render_selection_list_card(external, w, cx), w, 310.0, anchor, Some(if external { "qi:view-selected" } else { "insp:view-selected" }))
            }
            Kind::ImageExport {
                ids,
                skipped_external,
                dest_dir,
                anchor,
                anchor_key,
            } => {
                let safe_w = (self.viewport_w - 2.0 * crate::ui::inspector::export_popover::EXPORT_POPOVER_SAFE_MARGIN).max(120.0);
                let w = 354.0_f32.min((self.viewport_w * 0.94).max(120.0)).min(safe_w);
                let est_h = crate::ui::inspector::export_popover::estimate_export_popover_height_with_banner(
                    ids.len(),
                    self.viewport_h,
                    skipped_external > 0,
                );
                let safe_h = (self.viewport_h
                    - 2.0 * crate::ui::inspector::export_popover::EXPORT_POPOVER_SAFE_MARGIN)
                    .max(0.0);
                let height_cap = est_h.min(safe_h);
                (
                    self.render_image_export_card(
                        ids, skipped_external, dest_dir, w, height_cap, cx,
                    ),
                    w, est_h, anchor, anchor_key,
                )
            }
        };
        let Some(placed) = resolve_popover_position(
            &self.navigation.tile_rects,
            anchor_key,
            anchor,
            (w, est_h),
            (self.viewport_w, self.viewport_h),
            self.chrome.inspector_spring.value,
        ) else {
            self.close_inspector_popover(cx);
            return None;
        };
        let prog = self
            .navigation
            .inspector_popover
            .as_ref()
            .map(|p| p.anim_value(web_time::Instant::now()))
            .unwrap_or(1.0);
        let shift_y = if placed.y < anchor.1 { 5.0 * (1.0 - prog) } else { -5.0 * (1.0 - prog) };
        Some(
            crate::ui::shared::modal_shell::local_frame()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, _, cx| {
                        this.close_inspector_popover(cx);
                    }),
                )
                .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                    if ev.keystroke.key != "escape" {
                        return;
                    }
                    let (consumed, composing) = match &this.navigation.inspector_popover {
                        Some(InspectorPopover::Tags {
                            input,
                            ime_esc_consumed,
                            ..
                        }) => (
                            ime_esc_consumed.replace(false),
                            input.read(cx).is_composing(),
                        ),
                        _ => (false, false),
                    };
                    // 组字态的 Esc 先由输入法/InputState 消费（取消候选），只挡冒泡，不关闭浮层。
                    if consumed || composing {
                        cx.stop_propagation();
                        return;
                    }
                    this.close_inspector_popover(cx);
                    cx.stop_propagation();
                }))
                .child(
                    crate::ui::shared::modal_shell::anchored_top_left(placed.x, placed.y)
                        .mt(px(shift_y))
                        .opacity(prog)
                        .child(panel),
                ),
        )
    }

    fn commit_tag_popover(&mut self, cx: &mut Context<Self>) {
        let Some(InspectorPopover::Tags {
            batch,
            external,
            staged_add,
            staged_remove,
            staged_create,
            ..
        }) = self.navigation.inspector_popover.take()
        else {
            return;
        };
        if staged_add.is_empty() && staged_remove.is_empty() && staged_create.is_empty() {
            cx.notify();
            return;
        }
        if external {
            // 外部只读图库：仅把与真实已有标签不同的增删顺序入队写入本地外部标签，回包后统一确认并支持撤回，绝不写源库。
            let base = self.quiet.external_tags.view.visible_tags().to_vec();
            let (adds, removes) =
                super::tag_batch::staged_tag_ops(&staged_add, &staged_remove, &base);
            let mut ops: Vec<(String, bool)> = Vec::new();
            for tag in adds {
                ops.push((tag, false));
            }
            for tag in removes {
                ops.push((tag, true));
            }
            if !ops.is_empty() {
                self.start_quiet_external_tag_batch(ops, false, cx);
            }
            cx.notify();
            return;
        }
        let scope = self.space.scope();
        for name in staged_create {
            if staged_add.iter().any(|t| t.eq_ignore_ascii_case(&name)) {
                self.bg.send(Job::CreateTag { name, scope });
            }
        }
        let targets: Vec<(ItemId, Vec<String>)> = if batch {
            self.collection
                .sel_items
                .iter()
                .filter(|i| !crate::state::external_search::is_external_item_id(&i.id))
                .map(|i| (i.id.clone(), i.tags.clone()))
                .collect()
        } else {
            self.collection
                .sel_item
                .as_ref()
                .filter(|(_, i, _)| !crate::state::external_search::is_external_item_id(&i.id))
                .map(|(id, i, _)| vec![(id.clone(), i.tags.clone())])
                .unwrap_or_default()
        };
        let mut entries: Vec<(ItemId, Vec<String>, Vec<String>)> = Vec::new();
        for (id, existing) in targets {
            let (add, remove) =
                super::tag_batch::staged_tag_ops(&staged_add, &staged_remove, &existing);
            if add.is_empty() && remove.is_empty() {
                continue;
            }
            entries.push((id, add, remove));
        }
        if !self.dispatch_tag_batch(entries, cx) {
            cx.notify();
        }
    }

    fn render_tag_popover_card(
        &mut self,
        batch: bool,
        external: bool,
        input: Entity<InputState>,
        w: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        if external {
            self.render_legacy_external_tag_popover_card(batch, external, input, w, cx)
        } else {
            self.render_local_tag_popover_card(batch, false, input, w, cx)
        }
    }
}

/// 右键直接使用指针。按钮入口必须能找到自身的真实可见矩形，不借用其它入口。
fn resolve_popover_position(
    rects: &crate::ui::shared::tile_rects::TileRectRegistry,
    anchor_key: Option<&str>,
    anchor: (f32, f32),
    (w, h): (f32, f32),
    (vw, vh): (f32, f32),
    inspector_width: f32,
) -> Option<crate::overlay_pos::Placed> {
    let measured = anchor_key.and_then(|key| rects.get_visible(key, vw, vh));
    if anchor_key.is_some() && measured.is_none() {
        return None;
    }
    let info_panel_left = (matches!(anchor_key, Some("insp:act:exp" | "multi:exp"))
        && inspector_width > 0.5)
        .then_some(vw - inspector_width);
    Some(super::export_popover::place_inspector_popover(
        measured,
        anchor,
        w,
        h,
        vw,
        vh,
        info_panel_left,
    ))
}

#[cfg(test)]
mod export_anchor_tests {
    use super::resolve_popover_position;
    use crate::overlay_pos::{Rect, Side};
    use crate::ui::shared::tile_rects::TileRectRegistry;

    #[test]
    fn right_click_and_dock_export_work_without_the_hidden_inspector_action() {
        let rects = TileRectRegistry::default();
        let panel = (354., 240.);
        for width in [1040., 1440.] {
            rects.begin_frame();
            let view = (width, 800.);
            let dock = Rect::new(480., 747., 64., 28.);
            rects.record("dock:batch:exp".into(), dock);
            let place =
                |key, point| resolve_popover_position(&rects, key, point, panel, view, 300.);
            assert!(place(Some("multi:exp"), (0., 0.)).is_none());
            let menu = place(None, (390., 220.)).unwrap();
            assert_eq!(menu.side, Side::Bottom);
            assert_eq!(menu.x + panel.0 / 2., 390.);
            let from_dock = place(Some("dock:batch:exp"), (481., 750.)).unwrap();
            assert_eq!(from_dock.side, Side::Top);
            assert_eq!(from_dock.x + panel.0 / 2., dock.center().0);
            assert_eq!(
                place(Some("dock:batch:exp"), (543., 750.)).unwrap().x,
                from_dock.x
            );
            rects.clear();
            assert!(place(Some("dock:batch:exp"), (481., 750.)).is_none());
            assert!(place(None, (390., 220.)).is_some());
        }
    }

    #[test]
    fn media_export_wiring_uses_pointer_for_menu_and_current_probe_for_both_dock_widths() {
        let items = include_str!("../overlay/menu_items.rs");
        let export = items
            .split_once("MenuEntry::MediaExport(label) =>")
            .unwrap()
            .1
            .split_once("MenuEntry::Copy(label) =>")
            .unwrap()
            .0;
        assert!(export.contains("menu.pos"));
        assert!(export.contains("open_image_export_popover(ids.clone(), anchor, None, cx)"));
        assert!(!export.contains("inspector_spring") && !export.contains("multi:exp"));
        let dock = include_str!("../content/workspace.rs");
        assert_eq!(dock.matches("Some(\"dock:batch:exp\")").count(), 2);
        assert_eq!(dock.matches("\"dock:batch:exp\".into()").count(), 2);
        assert!(include_str!("image_panel.rs").contains("self.batch_dock_visible()"));
    }
}
