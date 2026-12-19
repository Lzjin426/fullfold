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

pub(crate) enum InspectorPopover {
    Tags {
        batch: bool,
        external: bool,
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
        anchor: (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_transient_overlays();
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(crate::i18n::t("搜索或新建标签…"))
        });
        input.read(cx).focus_handle(cx).focus(window, cx);
        let _observe = cx.observe(&input, |_, _, cx| cx.notify());
        let anim = new_anchor_tween((cx.reduce_motion() || !crate::motion::ui_motion_enabled()));
        self.navigation.inspector_popover = Some(InspectorPopover::Tags {
            batch,
            external,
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
                (self.render_tag_popover_card(batch, external, input, w, cx), w, 290.0, anchor, None)
            }
            Kind::SelectionList { external, anchor } => {
                let w = 286.0_f32.min((self.viewport_w - 24.0).max(220.0));
                (self.render_selection_list_card(external, w, cx), w, 310.0, anchor, None)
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
        // 仅信息栏内触发的导出才优先贴信息栏左侧；其余入口（底栏/右键点击点）围绕触发器上下避让。
        let info_panel_left = anchor_key.and_then(|k| {
            if matches!(k, "insp:act:exp" | "multi:exp") {
                let width = self.chrome.inspector_spring.value.max(0.0);
                (width > 0.5).then_some(self.viewport_w - width)
            } else {
                None
            }
        });
        let placed = crate::ui::inspector::export_popover::place_inspector_popover(
            anchor_key.and_then(|k| self.navigation.tile_rects.get_visible(k, self.viewport_w, self.viewport_h)),
            anchor, w, est_h, self.viewport_w, self.viewport_h, info_panel_left,
        );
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
        let p = self.palette;
        let query = input.read(cx).value().to_string();
        let q_trim = query.trim().to_string();
        let q_low = q_trim.to_lowercase();

        let (staged_add, staged_remove, staged_create) = match self.navigation.inspector_popover.as_ref() {
            Some(InspectorPopover::Tags {
                staged_add,
                staged_remove,
                staged_create,
                ..
            }) => (staged_add.clone(), staged_remove.clone(), staged_create.clone()),
            _ => (HashSet::new(), HashSet::new(), Vec::new()),
        };
        let (mut all_tags, sel_items_tags): (Vec<String>, Vec<Vec<String>>) = if external {
            let cur = self.quiet.external_tags.view.visible_tags().to_vec();
            let mut all: Vec<String> =
                self.collection.tags.iter().map(|t| t.name.clone()).collect();
            for t in &cur {
                if !all.iter().any(|x| x.eq_ignore_ascii_case(t)) {
                    all.push(t.clone());
                }
            }
            (all, vec![cur])
        } else if batch {
            (
                self.collection.tags.iter().map(|t| t.name.clone()).collect(),
                self.collection
                    .sel_items
                    .iter()
                    .map(|i| i.tags.clone())
                    .collect(),
            )
        } else {
            let cur = self
                .collection
                .sel_item
                .as_ref()
                .map(|(_, i, _)| i.tags.clone())
                .unwrap_or_default();
            (
                self.collection.tags.iter().map(|t| t.name.clone()).collect(),
                vec![cur],
            )
        };
        for created in &staged_create {
            if !all_tags.iter().any(|t| t.eq_ignore_ascii_case(created)) {
                all_tags.push(created.clone());
            }
        }
        let total_sel = sel_items_tags.len().max(1);
        let exact_exists = !q_trim.is_empty()
            && all_tags.iter().any(|t| t.eq_ignore_ascii_case(&q_trim));

        let mut rows = v_flex().w_full().gap(px(2.));
        if !external && !q_trim.is_empty() && !exact_exists {
            let create_name = q_trim.clone();
            let in_clear = input.clone();
            let h = self.hover_value("tagpop:create");
            rows = rows.child(
                h_flex()
                    .id("tagpop:create")
                    .h(px(28.))
                    .px(px(8.))
                    .gap(px(6.))
                    .items_center()
                    .rounded(px(crate::palette::RADIUS_CHIP))
                    .bg(alpha_mul(p.accent, 0.10 + h * 0.10))
                    .cursor_pointer()
                    .child(icon_el(IconName::Plus, 13., p.accent))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(12.))
                            .text_color(p.accent)
                            .text_ellipsis()
                            .child(crate::i18n::tf(
                                "新建标签「{name}」",
                                &[("name", q_trim.clone())],
                            )),
                    )
                    .on_hover(cx.listener(|this, v: &bool, _, cx| {
                        this.set_hover_target("tagpop:create", if *v { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.stage_create_tag_in_popover(create_name.clone(), cx);
                        in_clear.update(cx, |s, cx| s.set_value(String::new(), window, cx));
                        cx.notify();
                    })),
            );
        }

        let mut selected_count = 0usize;
        for tag in &all_tags {
            let hit_count = sel_items_tags.iter().filter(|ts| ts.contains(tag)).count();
            let base_all = hit_count == total_sel && total_sel > 0;
            let base_some = hit_count > 0 && !base_all;
            let is_all = if staged_add.contains(tag) {
                true
            } else if staged_remove.contains(tag) {
                false
            } else {
                base_all
            };
            let is_some = !staged_add.contains(tag) && !staged_remove.contains(tag) && base_some;
            if is_all {
                selected_count += 1;
            }
            if !q_low.is_empty() && !tag.to_lowercase().contains(&q_low) {
                continue;
            }
            let key = format!("tagpop:row:{tag}");
            let h = self.hover_value(&key);
            let tag_click = tag.clone();
            let key_h = key.clone();
            rows = rows.child(
                h_flex()
                    .id(key)
                    .h(px(28.))
                    .px(px(8.))
                    .gap(px(8.))
                    .items_center()
                    .rounded(px(crate::palette::RADIUS_CHIP))
                    .bg(alpha_mul(p.hover, h))
                    .cursor_pointer()
                    .child(
                        div()
                            .w(px(14.))
                            .h(px(14.))
                            .rounded(px(4.))
                            .border_1()
                            .border_color(if is_all || is_some { p.accent } else { p.border })
                            .bg(if is_all { p.accent } else { transparent() })
                            .flex()
                            .items_center()
                            .justify_center()
                            .children(if is_all {
                                Some(icon_el(IconName::Check, 10., white()).into_any_element())
                            } else if is_some {
                                Some(div().w(px(6.)).h(px(2.)).rounded(px(1.)).bg(p.accent).into_any_element())
                            } else {
                                None
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(12.))
                            .text_color(if is_all { p.text } else { p.text_secondary })
                            .text_ellipsis()
                            .child(format!("#{tag}")),
                    )
                    .on_hover(cx.listener(move |this, v: &bool, _, cx| {
                        this.set_hover_target(&key_h, if *v { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.stage_toggle_tag_in_popover(&tag_click, is_all, base_all, base_some, cx);
                    })),
            );
        }

        let in_esc = input.clone();
        let in_enter = input.clone();
        let ime_esc_consumed = match self.navigation.inspector_popover.as_ref() {
            Some(InspectorPopover::Tags {
                ime_esc_consumed, ..
            }) => ime_esc_consumed.clone(),
            _ => std::rc::Rc::new(std::cell::Cell::new(false)),
        };
        let done_h = self.hover_value("tagpop:done");
        let foot_label = if batch && !external {
            crate::i18n::t("保留各自的其他标签").to_string()
        } else {
            crate::i18n::tf("已选 {} 个", &[("0", selected_count.to_string())])
        };

        v_flex()
            .id("tagpop:card")
            .w(px(w))
            .p(px(10.))
            .gap(px(8.))
            .rounded(px(14.))
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .capture_action::<Escape>(move |_, _, cx| {
                if in_esc.read(cx).is_composing() {
                    ime_esc_consumed.set(true);
                }
            })
            .capture_action::<Enter>(cx.listener(move |this, _, window, cx| {
                if in_enter.read(cx).is_composing() {
                    return;
                }
                let val = in_enter.read(cx).value().to_string();
                if !val.trim().is_empty() {
                    this.stage_create_tag_in_popover(val, cx);
                    in_enter.update(cx, |s, cx| s.set_value(String::new(), window, cx));
                    cx.notify();
                }
            }))
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .px(px(2.))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child(if batch && !external {
                                crate::i18n::tf("共同标签 · {} 张", &[("0", total_sel.to_string())])
                            } else {
                                crate::i18n::t("编辑标签").to_string()
                            }),
                    )
                    .child(
                        div()
                            .id("tagpop:close")
                            .w(px(22.))
                            .h(px(22.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .child(icon_el(IconName::X, 13., p.text_tertiary))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.close_inspector_popover(cx);
                            })),
                    ),
            )
            .child(
                div()
                    .h(px(30.))
                    .px(px(8.))
                    .rounded(px(7.))
                    .bg(p.subtle)
                    .border_1()
                    .border_color(p.border)
                    .flex()
                    .items_center()
                    .child(div().flex_1().min_w(px(0.)).child(Input::new(&input).appearance(false))),
            )
            .child(
                rows.max_h(px(160.))
                    .overflow_y_scrollbar()
                    .id("tagpop:scroll"),
            )
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .pt(px(4.))
                    .border_t_1()
                    .border_color(p.divider)
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(p.text_tertiary)
                            .child(foot_label),
                    )
                    .child(
                        div()
                            .id("tagpop:done")
                            .h(px(26.))
                            .px(px(10.))
                            .rounded(px(7.))
                            .bg(mix(p.subtle, p.hover, done_h))
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .text_size(px(12.))
                            .text_color(p.text)
                            .child(crate::i18n::t("完成"))
                            .on_hover(cx.listener(|this, v: &bool, _, cx| {
                                this.set_hover_target("tagpop:done", if *v { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.commit_tag_popover(cx);
                            })),
                    ),
            )
    }

    fn render_selection_list_card(
        &mut self,
        external: bool,
        w: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let entries: Vec<(String, String, u64)> = if external {
            self.quiet
                .selection
                .iter()
                .filter_map(|key| {
                    let ix = self.quiet.index_by_key(key)?;
                    let img = self.quiet.flat.get(ix)?;
                    Some((key.clone(), img.name.clone(), img.size))
                })
                .collect()
        } else {
            self.collection
                .sel_items
                .iter()
                .map(|i| {
                    let label = if i.title.trim().is_empty() {
                        i.id.clone()
                    } else {
                        i.title.clone()
                    };
                    (i.id.clone(), label, i.bytes)
                })
                .collect()
        };
        let total = entries.len();
        let mut rows = v_flex().w_full().gap(px(2.));
        for (idx, (id, title, bytes)) in entries.into_iter().enumerate() {
            let key = format!("sellist:rm:{idx}");
            let h = self.hover_value(&key);
            let key_h = key.clone();
            rows = rows.child(
                h_flex()
                    .id(format!("sellist:row:{idx}"))
                    .h(px(30.))
                    .px(px(6.))
                    .gap(px(8.))
                    .items_center()
                    .rounded(px(7.))
                    .bg(alpha_mul(p.hover, h * 0.6))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(12.))
                            .text_color(p.text)
                            .text_ellipsis()
                            .child(title),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.))
                            .text_color(p.text_tertiary)
                            .child(fmt_size(bytes)),
                    )
                    .child(
                        div()
                            .id(key)
                            .flex_shrink_0()
                            .w(px(20.))
                            .h(px(20.))
                            .rounded_full()
                            .bg(alpha_mul(p.hover, h))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .child(icon_el(IconName::X, 11., p.text_secondary))
                            .on_hover(cx.listener(move |this, v: &bool, _, cx| {
                                this.set_hover_target(&key_h, if *v { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if external {
                                    this.quiet.selection.retain(|k| k != &id);
                                    if this.quiet.selection.len() <= 1 {
                                        this.close_inspector_popover(cx);
                                    }
                                } else {
                                    this.collection.selection.retain(|k| k != &id);
                                    this.load_selection();
                                    if this.collection.selection.len() <= 1 {
                                        this.close_inspector_popover(cx);
                                    }
                                }
                                cx.notify();
                            })),
                    ),
            );
        }

        v_flex()
            .id("sellist:card")
            .w(px(w))
            .p(px(10.))
            .gap(px(8.))
            .rounded(px(14.))
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .px(px(2.))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child(crate::i18n::tf("已选 {} 张", &[("0", total.to_string())])),
                    )
                    .child(
                        div()
                            .id("sellist:close")
                            .w(px(22.))
                            .h(px(22.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .child(icon_el(IconName::X, 13., p.text_tertiary))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.close_inspector_popover(cx);
                            })),
                    ),
            )
            .child(
                rows.max_h(px(220.))
                    .overflow_y_scrollbar()
                    .id("sellist:scroll"),
            )
    }
}
