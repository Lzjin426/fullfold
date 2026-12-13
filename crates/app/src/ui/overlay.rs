//! 全窗浮层：
//! - 高清空格预览（优先加载无损原图，ObjectFit::Contain 不裁切长图/宽图，双边视口适配，
//!   顶栏快捷复制/Finder/删除/缩放还原，点背景关闭，双击缩放，翻页同步选区）
//! - 统一右键上下文菜单（卡片/多选、文件夹、回收站）
//! - 统一弹窗（新建根/子文件夹、重命名、删除确认、清空回收站、彻底删除）
//! - 欢迎页与外部拖拽导入蒙层

use crate::api::{Folder, ItemKind};
use crate::bg::Job;
use crate::motion::overlay_frame;
use crate::palette::{
    FOLDER_COLORS, alpha_mul, hex_to_hsla, inner_border_radius, mix, RADIUS_DIALOG,
};
use crate::ui::dialog::{dialog_meta, dialog_validate_for_state, DialogValidation};
use crate::ui::detail_view::zoom_label;
use crate::ui::menu::{
    folder_menu_plan, item_menu_plan, menu_folder_list, menu_item, menu_panel, menu_section,
    open_label, tag_menu_plan, trash_nav_menu_plan, MenuEntry, MenuPanel, SelectionSummary,
};
use crate::ui::metrics::{self, menu as menu_metrics};
use crate::ui::shortcuts::{combo_label, delete_label};
use crate::ui::widgets::*;
use crate::{AppView, ContextMenuKind, NavSel};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Enter, Escape, Input};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::text::TextView;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use web_time::Instant;

/// 空格快看卡片矩形（GPUI 顶左原点、逻辑像素）：渲染与原生虚化背板共用同一份布局。
pub(crate) fn quicklook_card_rect(
    viewport_w: f32,
    viewport_h: f32,
) -> (f32, f32, f32, f32) {
    // 先按视口取 76%×84%，再受 960px 上限和窗口安全边距约束；不用 clamp，
    // 避免极窄/极矮窗口出现 min > max 的 panic。
    let card_w = (viewport_w * 0.76)
        .min(960.0)
        .max(320.0)
        .min((viewport_w - 24.0).max(240.0));
    let card_h = (viewport_h * 0.84)
        .max(200.0)
        .min((viewport_h - 32.0).max(200.0));
    (
        (viewport_w - card_w) * 0.5,
        (viewport_h - card_h) * 0.5,
        card_w,
        card_h,
    )
}

/// 遮罩只允许一层：有定格图时外层透明、内层 tint；无图时外层 scrim、内层透明。
fn scrim_alphas(has_backdrop: bool, is_dark: bool, alpha: f32) -> (f32, f32) {
    if has_backdrop {
        (0.0, (if is_dark { 0.38 } else { 0.08 }) * alpha)
    } else {
        ((if is_dark { 0.50 } else { 0.16 }) * alpha, 0.0)
    }
}

/// 「文件夹颜色」左键浮层在右键菜单槽位里的标记名。
///
/// 左键点侧栏文件夹图标时，复用 `ContextMenuKind::Folder` 槽位打开一个只含色板的浮层；
/// 判定靠这个不可见前缀（不会进入任何渲染文本）。Esc、点外关闭与「单键不穿透」
/// 全部沿用右键菜单的现成机制，浮层状态互斥与状态文件口径也自动一致。
/// 不用 Window keyed state：`use_keyed_state` 只允许在渲染阶段调用，事件处理器里调用会直接 panic。
pub(crate) const FOLDER_COLOR_POPOVER_MARKER: &str = "\u{1}folder-color-popover";

/// 构造「只含色板」的文件夹菜单槽位：`anchor` 为图标点击位置，浮层贴其右侧展开，
/// 越界由 `overlay_pos::clamp_into` 统一收进窗口安全区。
pub(crate) fn folder_color_popover_menu(
    id: crate::api::FolderId,
    anchor: gpui_kit::Point<gpui_kit::Pixels>,
) -> crate::ContextMenu {
    crate::ContextMenu {
        kind: ContextMenuKind::Folder {
            id,
            name: FOLDER_COLOR_POPOVER_MARKER.to_string(),
        },
        pos: gpui_kit::point(
            anchor.x + gpui_kit::px(8.0),
            anchor.y - gpui_kit::px(32.0),
        ),
    }
}

/// 打开中的文件夹菜单是否应渲染成只含色板的浮层。
pub(crate) fn is_folder_color_popover_name(name: &str) -> bool {
    name == FOLDER_COLOR_POPOVER_MARKER
}

impl AppView {
    // ---------- 高清空格大图预览 ----------

    pub fn render_overlay(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let mode = self.overlay.as_ref()?.mode;
        if mode == crate::PreviewMode::Detail {
            // 详情是内嵌工作区，由 content.rs 渲染，不是全窗浮层。
            return None;
        }
        let now = Instant::now();
        let (prog, index, zoom, pan, actual) = {
            let ov = self.overlay.as_ref()?;
            (
                ov.anim.value(now).clamp(0.0, 1.0),
                ov.index,
                ov.zoom,
                ov.pan,
                ov.actual,
            )
        };
        let p = self.palette;
        let item = self.items.get(index)?.clone();
        let total = self.items.len();
        let title = item.title.clone();
        let counter = format!("{} / {}", index + 1, total);
        let c0 = item
            .palette
            .first()
            .map(|c| hex_to_hsla(c))
            .unwrap_or(p.subtle);
        let c1 = item.palette.get(2).map(|c| hex_to_hsla(c)).unwrap_or(c0);

        let (_, _, card_w, card_h) = quicklook_card_rect(self.viewport_w, self.viewport_h);
        let header_h = 44.0;
        let body_h = (card_h - header_h).max(120.0);

        let asset = self.preview_asset_state(index);
        let mac = cfg!(target_os = "macos");
        let fit_label = format!(
            "{} ({})",
            if actual { "适应窗口" } else { "实际大小" },
            combo_label("0", mac)
        );
        // 「适应」模式的倍率是相对适配比例，不是真实像素百分比：
        // 药丸在适应态显示「适应」（或真实像素比），1:1 才显示 100%。
        let max_w = (card_w - 24.0).max(120.0);
        let max_h = (body_h - 24.0).max(100.0);
        let img_w = item.width.max(1) as f32;
        let img_h = item.height.max(1) as f32;
        let fit = (max_w / img_w).min(max_h / img_h).max(0.001);
        let zoom_text = zoom_label(actual, zoom, fit);
        let close_key = "ql:close";
        let expand_key = "ql:expand";
        let prev_key = "ql:prev";
        let next_key = "ql:next";
        let close_hover = self.hover_value(close_key);
        let expand_hover = self.hover_value(expand_key);
        let prev_hover = self.hover_value(prev_key);
        let next_hover = self.hover_value(next_key);

        let header = h_flex()
            .flex_shrink_0()
            .h(px(header_h))
            .px(px(12.))
            .gap(px(6.))
            .items_center()
            .border_b_1()
            .border_color(p.divider)
            .child(
                h_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .items_center()
                    .child(
                        div()
                            .min_w(px(0.))
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(title.clone()),
                    ),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap(px(3.))
                    .items_center()
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(p.text_tertiary)
                            .mr(px(3.))
                            .child(counter.clone()),
                    )
                    .child(self.quicklook_icon_button("ql:zoom-out", IconName::ZoomOut, self.hover_value("ql:zoom-out"), cx).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if let Some(ov) = &mut this.overlay {
                            ov.zoom = (ov.zoom * 0.9).clamp(0.25, 4.0);
                        }
                        cx.notify();
                    })))
                    .child(
                        div()
                            .id("ql:zoom-pill")
                            .h(px(28.))
                            .px(px(6.))
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .text_size(px(11.5))
                            .text_color(p.text_secondary)
                            .child(zoom_text)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                if let Some(ov) = &mut this.overlay {
                                    ov.actual = false;
                                    ov.zoom = 1.0;
                                    ov.pan = point(px(0.), px(0.));
                                }
                                cx.notify();
                            })),
                    )
                    .child(self.quicklook_icon_button("ql:zoom-in", IconName::ZoomIn, self.hover_value("ql:zoom-in"), cx).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if let Some(ov) = &mut this.overlay {
                            ov.zoom = (ov.zoom * 1.1).clamp(0.25, 4.0);
                        }
                        cx.notify();
                    })))
                    .child(
                        div()
                            .id("ql:fit")
                            .h(px(28.))
                            .px(px(6.))
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .text_size(px(11.))
                            .text_color(p.text_secondary)
                            .child(fit_label)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.toggle_preview_actual();
                                cx.notify();
                            })),
                    )
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .justify_end()
                    .gap(px(2.))
                    .items_center()
                    .child(
                        self.quicklook_icon_button(expand_key, IconName::Expand, expand_hover, cx)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                if let Some(ix) = this.overlay.as_ref().map(|ov| ov.index) {
                                    this.open_detail(ix, cx);
                                }
                            })),
                    )
                    .child(
                        self.quicklook_icon_button(close_key, IconName::X, close_hover, cx)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.close_preview();
                                cx.notify();
                            })),
                    ),
            );

        let body_bg = if p.is_dark {
            mix(p.canvas, p.raised, 0.55)
        } else {
            p.canvas
        };
        // 只有图片放大溢出时才允许拖拽。
        let can_pan = {
            let scale = if actual { zoom } else { fit * zoom };
            img_w * scale > card_w + 0.5 || img_h * scale > body_h + 0.5
        };
        let mut body = div()
            .relative()
            .flex_1()
            .min_h(px(0.))
            .overflow_hidden()
            .rounded_b(px(inner_border_radius(RADIUS_DIALOG, 1.0)))
            .bg(body_bg)
            .on_scroll(cx.listener(move |this, ev: &ScrollEvent, _, cx| {
                if let Some(ov) = &mut this.overlay {
                    let dy = match ev.delta {
                        ScrollDelta::Lines(d) => d.y,
                        ScrollDelta::Pixels(d) => d.y.as_f32() / 40.0,
                    };
                    ov.zoom = (ov.zoom * (1.0 + dy * 0.08)).clamp(0.25, 4.0);
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    if !can_pan {
                        return;
                    }
                    if let Some(ov) = &mut this.overlay {
                        ov.drag = Some(ev.position);
                        ov.dragged = false;
                    }
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                if !can_pan {
                    return;
                }
                if let Some(ov) = &mut this.overlay {
                    if let Some(last) = ov.drag {
                        let dx = ev.position.x - last.x;
                        let dy = ev.position.y - last.y;
                        if dx.as_f32().abs() > 2.0 || dy.as_f32().abs() > 2.0 {
                            ov.dragged = true;
                        }
                        ov.pan = point(ov.pan.x + dx, ov.pan.y + dy);
                        ov.drag = Some(ev.position);
                        cx.notify();
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    if let Some(ov) = &mut this.overlay {
                        ov.drag = None;
                    }
                    cx.notify();
                }),
            );

        let scale = if actual { zoom } else { fit * zoom };
        let block_w = (img_w * scale).max(40.0);
        let block_h = (img_h * scale).max(40.0);
        // 只有非 Ready 态才铺占位底色；真实图片自己就是整块内容，
        // 外层再垫直角底色会在圆角外缘渗出四角。
        let image_bg = if matches!(&asset, crate::PreviewAssetState::Ready { .. }) {
            crate::palette::transparent()
        } else {
            mix(c0, c1, 0.25)
        };
        let mut image_box = div()
            .id("ql:img")
            .relative()
            .w(px(block_w))
            .h(px(block_h))
            .left(pan.x)
            .top(pan.y)
            .rounded(px(8.))
            .bg(image_bg)
            .overflow_hidden()
            .shadow(popup_shadow(p.is_dark))
            .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                cx.stop_propagation();
                if ev.click_count() >= 2 {
                    if let Some(ov) = &mut this.overlay {
                        ov.zoom = if (ov.zoom - 1.0).abs() < 0.15 {
                            2.0
                        } else {
                            1.0
                        };
                        ov.actual = false;
                        ov.pan = point(px(0.), px(0.));
                    }
                    cx.notify();
                }
            }));
        image_box = image_box.child(self.preview_asset_card(&item, asset, 8.0, cx));
        body = body.child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(image_box),
        );
        body = body
            .child(
                div()
                    .absolute()
                    .left(px(14.))
                    .top(px(0.))
                    .bottom(px(0.))
                    .flex()
                    .items_center()
                    .child(
                        self.quicklook_nav_button(prev_key, IconName::ChevronLeft, prev_hover, cx)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.preview_step(-1, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .right(px(14.))
                    .top(px(0.))
                    .bottom(px(0.))
                    .flex()
                    .items_center()
                    .child(
                        self.quicklook_nav_button(next_key, IconName::ChevronRight, next_hover, cx)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.preview_step(1, cx);
                            })),
                    ),
            );

        let card = v_flex()
            .id("ql:card")
            .w(px(card_w))
            .h(px(card_h))
            .rounded(px(RADIUS_DIALOG))
            .overflow_hidden()
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(header)
            .child(body);

        let alpha = crate::motion::overlay_frame(prog).alpha;
        let backdrop = self.quicklook_backdrop.as_ref().and_then(|b| {
            let same = (b.viewport_w - self.viewport_w).abs() < 1.0
                && (b.viewport_h - self.viewport_h).abs() < 1.0;
            same.then(|| b.image.clone())
        });
        // 中性遮罩，且只允许一层背景：有定格图 → 图 + 中性 tint；
        // 无定格图（抓取失败/尺寸变化）→ 只铺单层 scrim_bg，绝不双叠。
        // macOS 的原生 within-window 虚化层是真实背景，同样按「有背景」走轻 tint。
        let native_blur = crate::quicklook_glass::supported() && crate::palette::glass_enabled();
        let has_backdrop = backdrop.is_some() || native_blur;
        let (scrim_alpha, tint_alpha) = scrim_alphas(has_backdrop, p.is_dark, alpha);
        let scrim_bg = hsla(0., 0., 0.02, scrim_alpha);
        let tint = hsla(0., 0., 0.02, tint_alpha);
        let mut scrim = div()
            .id("ql:scrim")
            .absolute()
            .inset_0()
            .bg(scrim_bg)
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                // 新一次点遮罩开始：清掉上一次拖拽标记，下一次点击即可正常关闭。
                if let Some(ov) = &mut this.overlay {
                    ov.drag = None;
                    ov.dragged = false;
                }
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                // 从图片拖出到遮罩松手时不要误关快看。
                let dragged = this
                    .overlay
                    .as_ref()
                    .map(|ov| ov.dragged)
                    .unwrap_or(false);
                if let Some(ov) = &mut this.overlay {
                    ov.drag = None;
                    ov.dragged = false;
                }
                if !dragged {
                    this.close_preview();
                }
                cx.notify();
            }));
        if let Some(image) = backdrop {
            // 定格画面只作背景；窗口尺寸变化时直接丢弃，回到纯色遮罩，避免拉伸错位。
            scrim = scrim.child(
                img(image)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .opacity(alpha),
            );
        }
        scrim = scrim.child(div().absolute().inset_0().bg(tint)).child(card);
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_mouse_up(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    if let Some(ov) = &mut this.overlay {
                        ov.drag = None;
                    }
                    cx.notify();
                }))
                .child(scrim),
        )
    }

    fn quicklook_icon_button(
        &self,
        key: &'static str,
        icon: IconName,
        hover: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        div()
            .id(key)
            .w(px(28.))
            .h(px(28.))
            .rounded(px(7.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(alpha_mul(p.hover, hover))
            .child(icon_el(icon, 14., p.text_secondary))
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(key, if *h { 1. } else { 0. });
                cx.notify();
            }))
    }

    /// 快看左右切图按钮：自带半透明墨色圆底 + 亮描边，
    /// 无论压在亮图还是暗图上都清晰可见、易点击。
    fn quicklook_nav_button(
        &self,
        key: &'static str,
        icon: IconName,
        hover: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(key)
            .w(px(38.))
            .h(px(38.))
            .rounded(px(19.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(hsla(0., 0., 0.05, 0.5 + 0.2 * hover))
            .border_1()
            .border_color(hsla(0., 0., 1., 0.38 + 0.24 * hover))
            .shadow(vec![BoxShadow {
                color: hsla(0., 0., 0., 0.32),
                offset: point(px(0.), px(4.)),
                blur_radius: px(14.),
                spread_radius: px(0.),
                inset: false,
            }])
            .child(icon_el(icon, 18., hsla(0., 0., 1., 0.96)))
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(key, if *h { 1. } else { 0. });
                cx.notify();
            }))
    }

    pub(crate) fn overlay_icon_button(
        &self,
        key: &str,
        icon: IconName,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.overlay_icon_button_tinted(key, icon, hsla(0., 0., 0.94, 1.), cx)
    }

    fn overlay_icon_button_tinted(
        &self,
        key: &str,
        icon: IconName,
        tint: Hsla,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let hover = self.hover_value(key);
        div()
            .id(key.to_string())
            .w(px(30.))
            .h(px(30.))
            .rounded(px(15.))
            .bg(hsla(0., 0., 1., 0.10 + 0.12 * hover))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(icon_el(icon, 14.5, tint))
            .on_hover(cx.listener({
                let key = key.to_string();
                move |this, h: &bool, _, cx| {
                    this.set_hover_target(&key, if *h { 1. } else { 0. });
                    cx.notify();
                }
            }))
    }

    // ---------- 文章阅读页（叠层） ----------

    pub fn render_reader(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let now = Instant::now();
        let (prog, closing) = {
            let rd = self.reader.as_ref()?;
            (rd.anim.value(now).clamp(0.0, 1.0), rd.closing)
        };
        let frame = overlay_frame(prog);
        let p = self.palette;
        let (title, markdown, error, source_line) = {
            let rd = self.reader.as_ref()?;
            (
                rd.title.clone(),
                rd.markdown.clone(),
                rd.error.clone(),
                self.reader_source_line(),
            )
        };
        let dir = self.reader.as_ref().and_then(|rd| rd.dir.clone());
        let _ = closing;

        let panel_w = (self.viewport_w - 160.0).clamp(420.0, 880.0);
        let panel_h = (self.viewport_h - 120.0).max(360.0);

        let body: AnyElement = if let Some(text) = markdown {
            let image_dir = dir.clone();
            div()
                .flex_1()
                .min_h(px(0.))
                .overflow_y_scrollbar()
                .px(px(36.))
                .pt(px(18.))
                .pb(px(28.))
                .child(
                    TextView::markdown(
                        SharedString::from(format!("rd-md-{title}")),
                        SharedString::from(text),
                    )
                    .selectable(true)
                    .image_source(move |uri: &SharedUri| {
                        let dest = uri.to_string();
                        if dest.contains("://") {
                            return ImageSource::from(dest);
                        }
                        match &image_dir {
                            Some(dir) => ImageSource::from(dir.join(dest)),
                            None => ImageSource::from(dest),
                        }
                    }),
                )
                .into_any_element()
        } else if let Some(err) = error {
            div()
                .flex_1()
                .px(px(36.))
                .pt(px(24.))
                .text_size(px(13.))
                .text_color(p.danger)
                .child(format!("正文加载失败：{err}"))
                .into_any_element()
        } else {
            div()
                .flex_1()
                .px(px(36.))
                .pt(px(24.))
                .text_size(px(13.))
                .text_color(p.text_tertiary)
                .child("正在载入正文…")
                .into_any_element()
        };

        let btn_hover_copy = self.hover_value("rd:copy");
        let btn_hover_export = self.hover_value("rd:export");

        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_move(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        // 点背景关闭（面板自身会 stop_propagation）
                        let _ = ev;
                        this.close_reader();
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(hsla(0., 0., 0.04, 0.92 * frame.alpha)),
                )
                .child(
                    v_flex()
                        .relative()
                        .size_full()
                        .items_center()
                        .justify_center()
                        .opacity(frame.alpha)
                        .pt(px(frame.translate_y))
                        .child(
                            v_flex()
                                .relative()
                                .w(px(panel_w))
                                .h(px(panel_h))
                                .rounded(px(crate::palette::RADIUS_DIALOG))
                                .bg(p.raised)
                                .border_1()
                                .border_color(p.card_border)
                                .overflow_hidden()
                                .shadow(vec![BoxShadow {
                                    color: hsla(0., 0., 0., 0.35),
                                    offset: point(px(0.), px(18.)),
                                    blur_radius: px(48.),
                                    spread_radius: px(0.),
                                    inset: false,
                                }])
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .child(
                                    h_flex()
                                        .h(px(56.))
                                        .px(px(16.))
                                        .gap(px(10.))
                                        .items_center()
                                        .border_b_1()
                                        .border_color(p.divider)
                                        .child(
                                            self.overlay_icon_button_tinted(
                                                "rd:close",
                                                IconName::X,
                                                p.text_secondary,
                                                cx,
                                            )
                                            .on_click(cx.listener(
                                                |this, _: &ClickEvent, _, cx| {
                                                    this.close_reader();
                                                    cx.notify();
                                                },
                                            )),
                                        )
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w(px(0.))
                                                .gap(px(1.))
                                                .child(
                                                    div()
                                                        .text_size(px(14.))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(p.text)
                                                        .text_ellipsis()
                                                        .child(title),
                                                )
                                                .when(!source_line.is_empty(), |d| {
                                                    d.child(
                                                        div()
                                                            .text_size(px(11.5))
                                                            .text_color(p.text_tertiary)
                                                            .text_ellipsis()
                                                            .child(source_line),
                                                    )
                                                }),
                                        )
                                        .child(
                                            div()
                                                .id("rd:copy")
                                                .h(px(30.))
                                                .px(px(12.))
                                                .rounded(px(15.))
                                                .bg(alpha_mul(p.hover, 0.4 + 0.6 * btn_hover_copy))
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .cursor_pointer()
                                                .on_click(cx.listener(
                                                    |this, _: &ClickEvent, _, cx| {
                                                        this.reader_copy(cx);
                                                    },
                                                ))
                                                .on_hover(cx.listener(
                                                    |this, h: &bool, _, cx| {
                                                        this.set_hover_target(
                                                            "rd:copy",
                                                            if *h { 1. } else { 0. },
                                                        );
                                                        cx.notify();
                                                    },
                                                ))
                                                .child(icon_el(IconName::Copy, 13., p.text_secondary))
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .text_color(p.text_secondary)
                                                        .child("复制"),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id("rd:export")
                                                .h(px(30.))
                                                .px(px(12.))
                                                .rounded(px(15.))
                                                .bg(alpha_mul(
                                                    p.hover,
                                                    0.4 + 0.6 * btn_hover_export,
                                                ))
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .cursor_pointer()
                                                .on_click(cx.listener(
                                                    |this, _: &ClickEvent, window, cx| {
                                                        this.reader_export_quiet(window, cx);
                                                    },
                                                ))
                                                .on_hover(cx.listener(
                                                    |this, h: &bool, _, cx| {
                                                        this.set_hover_target(
                                                            "rd:export",
                                                            if *h { 1. } else { 0. },
                                                        );
                                                        cx.notify();
                                                    },
                                                ))
                                                .child(icon_el(
                                                    IconName::Download,
                                                    13.,
                                                    p.text_secondary,
                                                ))
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .text_color(p.text_secondary)
                                                        .child("导出到 Quiet"),
                                                ),
                                        ),
                                )
                                .child(body),
                        ),
                ),
        )
    }

    // ---------- 统一右键上下文菜单 ----------

    /// 统计选中集合里各类型条目的数量（只算当前视图能匹配到的条目）。
    fn selection_summary(&self, ids: &[crate::api::ItemId]) -> SelectionSummary {
        let mut sel = SelectionSummary {
            total: ids.len(),
            ..Default::default()
        };
        for it in self.items.iter() {
            if !ids.iter().any(|id| id == &it.id) {
                continue;
            }
            match it.kind {
                ItemKind::Image => sel.images += 1,
                ItemKind::Article => sel.articles += 1,
                // 历史视频条目不会出现在列表中。
                ItemKind::Video => {}
            }
        }
        sel
    }

    /// 条目右键菜单：顺序与分栏由 `item_menu_plan` 决定，这里只负责换成图标与点击行为。
    fn build_item_context_menu(
        &mut self,
        panel: &mut MenuPanel,
        primary_id: crate::api::ItemId,
        cx: &mut Context<Self>,
    ) {
        let p = self.palette;
        let sel_ids = if self.selection.is_empty() {
            vec![primary_id.clone()]
        } else {
            self.selection.clone()
        };
        let n = sel_ids.len();
        let in_trash = self.nav == NavSel::Trash;
        let primary = self.items.iter().find(|i| i.id == primary_id).cloned();
        let primary_kind = primary.as_ref().map(|i| i.kind);
        // 网址只对单选且非空时可用，跳转与复制链接两个入口共用同一份来源。
        let primary_url = copyable_source_url(
            n,
            primary.as_ref().and_then(|i| i.source_url.as_deref()),
        );
        let sel = self.selection_summary(&sel_ids);
        let plan = item_menu_plan(
            &sel,
            primary_kind,
            primary_url.as_deref(),
            in_trash,
            !self.folders.is_empty(),
        );

        for block in plan {
            panel.block();
            for entry in block {
                match entry {
                    MenuEntry::Open(kind) => {
                        let pid = primary_id.clone();
                        let icon = match kind {
                            ItemKind::Article => IconName::BookOpen,
                            ItemKind::Image | ItemKind::Video => IconName::Eye,
                        };
                        let key = "ctx:preview";
                        let item = menu_item(
                            key,
                            icon,
                            open_label(kind),
                            Some("Space"),
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.context_menu = None;
                            if let Some(ix) = this.items.iter().position(|i| i.id == pid) {
                                this.open_any(ix, window, cx);
                            }
                            cx.notify();
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::OpenUrl => {
                        let Some(url) = primary_url.clone() else {
                            continue;
                        };
                        let key = "ctx:open-url";
                        let item = menu_item(
                            key,
                            IconName::ExternalLink,
                            "跳回原网页",
                            Some("O"),
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.context_menu = None;
                            this.bg.send(Job::OpenUrl(url.clone()));
                            cx.notify();
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::QuietExport(label) => {
                        let ids = sel_ids.clone();
                        let key = "ctx:quiet";
                        let item = menu_item(
                            key,
                            IconName::Send,
                            label,
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, window, cx| {
                                this.context_menu = None;
                                this.open_quiet_export_dialog(ids.clone(), window, cx);
                            },
                        ));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::MediaExport(label) => {
                        let ids = sel_ids.clone();
                        let key = "ctx:export";
                        let item = menu_item(
                            key,
                            IconName::Download,
                            label,
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.context_menu = None;
                            this.export_items(ids.clone(), cx);
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::Copy(label) => {
                        let ids = sel_ids.clone();
                        let copy_article = primary_kind == Some(ItemKind::Article) && n == 1;
                        let key = "ctx:copy";
                        let copy_hint = combo_label("C", cfg!(target_os = "macos"));
                        let item = menu_item(
                            key,
                            IconName::Copy,
                            label,
                            Some(copy_hint.as_str()),
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.context_menu = None;
                            if copy_article {
                                this.clip_reader_copy(cx);
                            } else {
                                this.bg.send(Job::CopyItems(ids.clone()));
                            }
                            cx.notify();
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::CopyUrl => {
                        let Some(url) = primary_url.clone() else {
                            continue;
                        };
                        let key = "ctx:copy-url";
                        let item = menu_item(
                            key,
                            IconName::Link,
                            "复制原网页链接",
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.context_menu = None;
                            cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
                            this.show_notice("已复制链接".into());
                            cx.notify();
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::Reveal => {
                        let pid = primary_id.clone();
                        let key = "ctx:finder";
                        let item = menu_item(
                            key,
                            IconName::FolderOpen,
                            if cfg!(target_os = "macos") {
                                "在访达中显示"
                            } else {
                                "在资源管理器中显示"
                            },
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.context_menu = None;
                            this.bg.send(Job::RevealInFinder(pid.clone()));
                            cx.notify();
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::OpenExternal => {
                        let pid = primary_id.clone();
                        let key = "ctx:open";
                        let item = menu_item(
                            key,
                            IconName::ExternalLink,
                            "用默认应用打开",
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.context_menu = None;
                            this.bg.send(Job::OpenExternal(pid.clone()));
                            cx.notify();
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::FolderPicker(label) => {
                        panel.push(menu_section(label, &p), menu_metrics::SECTION_H);
                        let folders = self.folders.clone();
                        let mut tree: Vec<(String, String, usize)> = Vec::new();
                        fn walk(
                            folders: &[Folder],
                            parent: Option<&str>,
                            depth: usize,
                            out: &mut Vec<(String, String, usize)>,
                        ) {
                            for f in folders.iter().filter(|f| f.parent.as_deref() == parent) {
                                out.push((f.id.clone(), f.name.clone(), depth));
                                walk(folders, Some(f.id.as_str()), depth + 1, out);
                            }
                        }
                        walk(&folders, None, 0, &mut tree);
                        let mut rows: Vec<AnyElement> = Vec::new();
                        for (fid, fname, depth) in tree {
                            let key = format!("ctx:mv:{fid}");
                            let hover = self.hover_value(&key);
                            let tint = crate::folder_tint_for(&folders, &fid);
                            let ids_mv = sel_ids.clone();
                            rows.push(
                                h_flex()
                                    .id(key.clone())
                                    .flex_shrink_0()
                                    .h(px(menu_metrics::FOLDER_ROW_H))
                                    .pl(px(
                                        menu_metrics::ROW_PAD_X + depth as f32 * metrics::SPACE_12
                                    ))
                                    .pr(px(menu_metrics::FOLDER_ROW_RADIUS))
                                    .gap(px(metrics::SPACE_6))
                                    .rounded(px(menu_metrics::FOLDER_ROW_RADIUS))
                                    .bg(alpha_mul(p.hover, hover))
                                    .items_center()
                                    .cursor_pointer()
                                    .child(icon_el(IconName::Folder, 13., tint))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(0.))
                                            .text_size(px(12.))
                                            .text_color(p.text_secondary)
                                            .text_ellipsis()
                                            .child(fname),
                                    )
                                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                        this.set_hover_target(&key, if *h { 1. } else { 0. });
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.context_menu = None;
                                        this.add_items_to_folder(ids_mv.clone(), fid.clone(), cx);
                                    }))
                                    .into_any_element(),
                            );
                        }
                        let (list, h) = menu_folder_list("ctx:folders", rows);
                        panel.push(list, h);
                    }
                    MenuEntry::Restore => {
                        let ids = sel_ids.clone();
                        let key = "ctx:restore";
                        let item = menu_item(
                            key,
                            IconName::RotateCcw,
                            "恢复到图库",
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.context_menu = None;
                            this.bg.send(Job::Restore(ids.clone()));
                            this.show_notice("已恢复到图库".into());
                            cx.notify();
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::Trash(label) => {
                        let ids = sel_ids.clone();
                        let key = "ctx:trash";
                        let item = menu_item(
                            key,
                            IconName::Trash,
                            label,
                            Some(delete_label(cfg!(target_os = "macos"))),
                            true,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.context_menu = None;
                            this.trash_items(ids.clone(), cx);
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::Purge => {
                        let ids = sel_ids.clone();
                        let key = "ctx:purge";
                        let item = menu_item(
                            key,
                            IconName::Trash,
                            "彻底删除…",
                            Some(delete_label(cfg!(target_os = "macos"))),
                            true,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.open_confirm_purge_dialog(ids.clone(), cx);
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    // 文件夹 / 标签 / 回收站导航的条目不会出现在条目菜单里。
                    _ => {}
                }
            }
        }
    }

    /// 文件夹右键菜单：整理操作与危险删除分块。
    fn build_folder_context_menu(
        &mut self,
        panel: &mut MenuPanel,
        id: crate::api::FolderId,
        name: String,
        cx: &mut Context<Self>,
    ) {
        let p = self.palette;
        let is_child = self
            .folders
            .iter()
            .find(|f| f.id == id)
            .and_then(|f| f.parent.as_ref())
            .is_some();

        for block in folder_menu_plan(is_child) {
            panel.block();
            for entry in block {
                match entry {
                    MenuEntry::NewSubfolder => {
                        let id_sub = id.clone();
                        let name_sub = name.clone();
                        let key = "ctx:f:sub";
                        let item = menu_item(
                            key,
                            IconName::FolderPlus,
                            "新建子文件夹…",
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, window, cx| {
                                this.open_new_folder_dialog(
                                    Some(id_sub.clone()),
                                    Some(name_sub.clone()),
                                    window,
                                    cx,
                                );
                            },
                        ));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::RenameFolder => {
                        let id_ren = id.clone();
                        let name_ren = name.clone();
                        let key = "ctx:f:ren";
                        let item = menu_item(
                            key,
                            IconName::Pencil,
                            "重命名…",
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, window, cx| {
                                this.open_rename_folder_dialog(
                                    id_ren.clone(),
                                    name_ren.clone(),
                                    window,
                                    cx,
                                );
                            },
                        ));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::MoveToRoot => {
                        let id_root = id.clone();
                        let name_root = name.clone();
                        let key = "ctx:f:root";
                        let item = menu_item(
                            key,
                            IconName::FolderInput,
                            "移至根目录",
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.context_menu = None;
                            this.bg.send(Job::MoveFolder {
                                id: id_root.clone(),
                                new_parent: None,
                            });
                            this.show_notice(format!("已将「{name_root}」移至根目录"));
                            cx.notify();
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    MenuEntry::FolderColor => {
                        self.push_folder_color_section(&mut *panel, &id, cx);
                    }
                    MenuEntry::DeleteFolder => {
                        let id_del = id.clone();
                        let name_del = name.clone();
                        let key = "ctx:f:del";
                        let item = menu_item(
                            key,
                            IconName::Trash,
                            "删除文件夹…",
                            None,
                            true,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.open_confirm_delete_folder_dialog(
                                id_del.clone(),
                                name_del.clone(),
                                cx,
                            );
                        }));
                        panel.push(item, menu_metrics::ROW_H);
                    }
                    _ => {}
                }
            }
        }
    }

    /// 设置文件夹图标颜色：先本地立即生效，后台落盘后由文件夹刷新统一校正。
    fn apply_folder_color(
        &mut self,
        id: crate::api::FolderId,
        color: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        let color = color.map(|c| c.to_ascii_uppercase());
        if let Some(folder) = self.folders.iter_mut().find(|f| f.id == id) {
            folder.color = color.clone();
        }
        self.bg.send(Job::SetFolderColor { id, color });
        cx.notify();
    }

    /// 「文件夹颜色」区块：标题行（含「恢复默认」）+ 8 色色板。
    ///
    /// 右键菜单的 `MenuEntry::FolderColor` 与左键图标色板浮层共用同一套 UI；
    /// 选中后经 `apply_folder_color` 落盘，若浮层正开着则选色后立即收起。
    fn push_folder_color_section(
        &mut self,
        panel: &mut MenuPanel,
        id: &str,
        cx: &mut Context<Self>,
    ) {
        let p = self.palette;
        let current = self
            .folders
            .iter()
            .find(|f| f.id == id)
            .and_then(|f| f.color.clone());
        // 标题行右侧放「恢复默认」，把整行宽度留给下方 8 个色块。
        let reset_key = "ctx:f:color:default";
        let reset_hover = self.hover_value(reset_key);
        let id_reset = id.to_string();
        panel.push(
            h_flex()
                .flex_shrink_0()
                .h(px(menu_metrics::SECTION_H))
                .px(px(menu_metrics::ROW_PAD_X))
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(menu_metrics::SECTION_FONT))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text_tertiary)
                        .child("文件夹颜色"),
                )
                .child(
                    div()
                        .id(reset_key)
                        .text_size(px(11.))
                        .text_color(mix(p.text_tertiary, p.text, reset_hover))
                        .when(current.is_none(), |d| d.text_color(p.text))
                        .cursor_pointer()
                        .child("恢复默认")
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target(
                                "ctx:f:color:default",
                                if *h { 1. } else { 0. },
                            );
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.apply_folder_color(id_reset.clone(), None, cx);
                        })),
                ),
            menu_metrics::SECTION_H,
        );
        let mut swatches = h_flex()
            .flex_shrink_0()
            .h(px(menu_metrics::ROW_H))
            .px(px(menu_metrics::ROW_PAD_X))
            .gap(px(4.))
            .items_center();
        for hex in FOLDER_COLORS {
            let value = format!("#{hex:06X}");
            let active = current.as_deref() == Some(value.as_str());
            let value_click = value.clone();
            let id_click = id.to_string();
            swatches = swatches.child(
                div()
                    .id(format!("ctx:f:color:{value}"))
                    .w(px(16.))
                    .h(px(16.))
                    .flex_shrink_0()
                    .rounded(px(8.))
                    .bg(hex_to_hsla(&value))
                    .border_2()
                    .border_color(if active {
                        p.text
                    } else {
                        alpha_mul(p.text, 0.0)
                    })
                    .cursor_pointer()
                    .hover(|s| s.border_color(p.text_secondary))
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.apply_folder_color(
                                id_click.clone(),
                                Some(value_click.clone()),
                                cx,
                            );
                        },
                    )),
            );
        }
        panel.push(swatches, menu_metrics::ROW_H);
    }

    // ---------- 文件夹颜色左键浮层 ----------

    pub fn render_context_menu(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let cm = self.context_menu.clone()?;
        let p = self.palette;
        // 先按内容建菜单，再用真实预估高度定位；只有预估高度超过可用高度才限高滚动。
        let mut menu = menu_panel("ctx-menu", menu_metrics::WIDTH);
        match cm.kind {
            ContextMenuKind::Item(primary_id) => {
                self.build_item_context_menu(&mut menu, primary_id, cx);
            }
            ContextMenuKind::Folder { id, name } => {
                if is_folder_color_popover_name(&name) {
                    // 左键图标色板浮层：只有色板区块；锚点已在打开时贴到图标右侧。
                    self.push_folder_color_section(&mut menu, &id, cx);
                } else {
                    self.build_folder_context_menu(&mut menu, id, name, cx);
                }
            }
            ContextMenuKind::Tag(name) => {
                for block in tag_menu_plan() {
                    menu.block();
                    for entry in block {
                        if entry == MenuEntry::DeleteTag {
                            let tag_name = name.clone();
                            let key = "ctx:t:del";
                            let item = menu_item(
                                key,
                                IconName::Trash,
                                "删除标签…",
                                None,
                                true,
                                &p,
                                self.hover_value(key),
                                cx,
                            )
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.open_confirm_delete_tag_dialog(tag_name.clone(), cx);
                            }));
                            menu.push(item, menu_metrics::ROW_H);
                        }
                    }
                }
            }
            ContextMenuKind::TrashNav => {
                for block in trash_nav_menu_plan() {
                    menu.block();
                    for entry in block {
                        if entry == MenuEntry::EmptyTrash {
                            let key = "ctx:empty-trash";
                            let item = menu_item(
                                key,
                                IconName::Trash,
                                "清空回收站…",
                                None,
                                true,
                                &p,
                                self.hover_value(key),
                                cx,
                            )
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.open_confirm_empty_trash_dialog(cx);
                            }));
                            menu.push(item, menu_metrics::ROW_H);
                        }
                    }
                }
            }
            ContextMenuKind::QuietImage { abs, name } => {
                // 文件名一行（弱化标题），下面直接给「导入到图库」的目标文件夹。
                menu.block();
                menu.push(
                    div()
                        .px(px(menu_metrics::ROW_PAD_X))
                        .flex()
                        .items_center()
                        .child(
                            div()
                                .min_w(px(0.))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(metrics::TEXT_CAPTION))
                                .text_color(p.text_tertiary)
                                .child(name),
                        ),
                    menu_metrics::SECTION_H,
                );
                menu.block();
                menu.push(menu_section("导入到图库", &p), menu_metrics::SECTION_H);
                let key = "ctx:qg-inbox";
                let mut inbox = menu_item(
                    key,
                    IconName::Inbox,
                    "收件箱（默认）",
                    None,
                    false,
                    &p,
                    self.hover_value(key),
                    cx,
                )
                .on_click(cx.listener({
                    let abs = abs.clone();
                    move |this, _: &ClickEvent, _, cx| {
                        this.context_menu = None;
                        this.import_quiet_image(abs.clone(), None, cx);
                    }
                }));
                #[cfg(feature = "devtools")]
                {
                    inbox = inbox.child(crate::devtools::rect_probe(
                        self.devtools_hub.rects.quiet_import_inbox_row.clone(),
                    ));
                }
                menu.push(inbox, menu_metrics::ROW_H);
                for (ix, (folder_id, label)) in
                    quiet_import_folder_choices(&self.folders).into_iter().enumerate()
                {
                    let key = format!("ctx:qg-folder:{ix}");
                    let mut item = menu_item(
                        key.as_str(),
                        IconName::Folder,
                        label,
                        None,
                        false,
                        &p,
                        self.hover_value(&key),
                        cx,
                    )
                    .on_click(cx.listener({
                        let abs = abs.clone();
                        move |this, _: &ClickEvent, _, cx| {
                            this.context_menu = None;
                            this.import_quiet_image(abs.clone(), Some(folder_id.clone()), cx);
                        }
                    }));
                    #[cfg(feature = "devtools")]
                    if ix == 0 {
                        item = item.child(crate::devtools::rect_probe(
                            self.devtools_hub.rects.quiet_import_folder_first.clone(),
                        ));
                    }
                    menu.push(item, menu_metrics::ROW_H);
                }
            }
            ContextMenuKind::QuietPreview { abs, name, rel } => {
                // 只读菜单：在文件夹中显示 / 复制图片 / 复制路径 / 打开所属文档位置。
                menu.block();
                menu.push(
                    div()
                        .px(px(menu_metrics::ROW_PAD_X))
                        .flex()
                        .items_center()
                        .child(
                            div()
                                .min_w(px(0.))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(metrics::TEXT_CAPTION))
                                .text_color(p.text_tertiary)
                                .child(name),
                        ),
                    menu_metrics::SECTION_H,
                );
                menu.block();
                let key = "ctx:qg-prev-reveal";
                menu.push(
                    menu_item(
                        key,
                        IconName::FolderOpen,
                        "在文件夹中显示",
                        None,
                        false,
                        &p,
                        self.hover_value(key),
                        cx,
                    )
                    .on_click(cx.listener({
                        let abs = abs.clone();
                        move |this, _: &ClickEvent, _, cx| {
                            this.context_menu = None;
                            this.bg.send(crate::bg::Job::RevealPath { path: abs.clone() });
                            cx.notify();
                        }
                    })),
                    menu_metrics::ROW_H,
                );
                let key = "ctx:qg-prev-copy-img";
                menu.push(
                    menu_item(
                        key,
                        IconName::Copy,
                        "复制图片",
                        None,
                        false,
                        &p,
                        self.hover_value(key),
                        cx,
                    )
                    .on_click(cx.listener({
                        let abs = abs.clone();
                        move |this, _: &ClickEvent, _, cx| {
                            this.context_menu = None;
                            this.bg.send(crate::bg::Job::CopyQuietImage { path: abs.clone() });
                            cx.notify();
                        }
                    })),
                    menu_metrics::ROW_H,
                );
                let key = "ctx:qg-prev-copy-path";
                menu.push(
                    menu_item(
                        key,
                        IconName::Link,
                        "复制路径",
                        None,
                        false,
                        &p,
                        self.hover_value(key),
                        cx,
                    )
                    .on_click(cx.listener({
                        let abs = abs.clone();
                        move |this, _: &ClickEvent, _, cx| {
                            this.context_menu = None;
                            cx.write_to_clipboard(ClipboardItem::new_string(
                                abs.display().to_string(),
                            ));
                            this.show_notice("已复制图片路径".into());
                            cx.notify();
                        }
                    })),
                    menu_metrics::ROW_H,
                );
                if let Some(doc) = self.quiet_owners.get(rel.as_str()).cloned() {
                    let key = "ctx:qg-prev-doc";
                    menu.push(
                        menu_item(
                            key,
                            IconName::FileText,
                            "打开所属文档所在位置",
                            None,
                            false,
                            &p,
                            self.hover_value(key),
                            cx,
                        )
                        .on_click(cx.listener({
                            let doc = doc.clone();
                            move |this, _: &ClickEvent, _, cx| {
                                this.context_menu = None;
                                if let Some(root) = this.quiet_gallery_root.clone() {
                                    let mut path = root;
                                    for part in doc.split('/') {
                                        if !part.is_empty() {
                                            path.push(part);
                                        }
                                    }
                                    this.bg.send(crate::bg::Job::RevealPath { path });
                                }
                                cx.notify();
                            }
                        })),
                        menu_metrics::ROW_H,
                    );
                }
            }
            ContextMenuKind::FolderAdd => {
                // 「文件夹 +」：新建文件夹恒可用；导入 Quiet 仓库需本机 CLI。
                let has_cli = match &self.quiet_bin_cache {
                    Some(bin) => bin.is_some(),
                    None => {
                        let bin = crate::quiet_cli::find_quiet_bin();
                        let has = bin.is_some();
                        self.quiet_bin_cache = Some(bin);
                        has
                    }
                };
                for item in folder_add_menu_items(has_cli) {
                    let (key, icon) = match item.entry {
                        FolderAddEntry::NewFolder => ("ctx:folder-add:new", IconName::FolderPlus),
                        FolderAddEntry::ImportQuiet => {
                            ("ctx:folder-add:quiet", IconName::FolderInput)
                        }
                    };
                    menu.block();
                    let hover = self.hover_value(key);
                    let mut row = div()
                        .id(key)
                        .h(px(40.))
                        .flex_shrink_0()
                        .px(px(menu_metrics::ROW_PAD_X))
                        .rounded(px(menu_metrics::ROW_RADIUS))
                        .bg(alpha_mul(p.hover, if item.enabled { hover } else { 0.0 }))
                        .flex()
                        .items_center()
                        .gap(px(menu_metrics::ROW_PAD_X))
                        .opacity(if item.enabled { 1.0 } else { 0.5 })
                        .child(match item.entry {
                            FolderAddEntry::ImportQuiet => {
                                quiet_icon_el(menu_metrics::ICON, p.text_secondary)
                                    .into_any_element()
                            }
                            FolderAddEntry::NewFolder => {
                                icon_el(icon, menu_metrics::ICON, p.text_secondary)
                                    .into_any_element()
                            }
                        })
                        .child(
                            v_flex()
                                .min_w(px(0.))
                                .gap(px(1.))
                                .child(
                                    div()
                                        .text_size(px(menu_metrics::FONT))
                                        .text_color(p.text)
                                        .child(item.label),
                                )
                                .when_some(item.hint, |d, hint| {
                                    d.child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(p.text_tertiary)
                                            .child(hint),
                                    )
                                }),
                        );
                    if item.enabled {
                        row = row
                            .cursor_pointer()
                            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                this.set_hover_target(key, if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.context_menu = None;
                                match item.entry {
                                    FolderAddEntry::NewFolder => {
                                        this.open_new_folder_dialog(None, None, window, cx);
                                    }
                                    FolderAddEntry::ImportQuiet => {
                                        this.open_quiet_repo_picker(cx);
                                    }
                                }
                                cx.notify();
                            }));
                    }
                    #[cfg(feature = "devtools")]
                    {
                        let probe = match item.entry {
                            FolderAddEntry::NewFolder => {
                                self.devtools_hub.rects.folder_add_new.clone()
                            }
                            FolderAddEntry::ImportQuiet => {
                                self.devtools_hub.rects.folder_add_quiet.clone()
                            }
                        };
                        row = row.child(crate::devtools::rect_probe(probe));
                    }
                    menu.push(row, 40.0);
                }
                if !has_cli {
                    // 禁用行之外再给一条可执行的解释，避免用户只看到灰行不知怎么办。
                    menu.push(
                        div()
                            .px(px(menu_metrics::ROW_PAD_X))
                            .pt(px(2.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(10.5))
                            .text_color(p.text_tertiary)
                            .child("安装 Quiet 桌面版后即可导入"),
                        26.0,
                    );
                }
            }
            ContextMenuKind::QuietRepo { id, name, path } => {
                // 仓库条目右键：只允许移除引用，绝不触碰 Quiet 文件。
                menu.block();
                menu.push(
                    v_flex()
                        .px(px(menu_metrics::ROW_PAD_X))
                        .py(px(4.))
                        .gap(px(1.))
                        .child(
                            div()
                                .text_size(px(menu_metrics::FONT))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text)
                                .child(name.clone()),
                        )
                        .child(
                            div()
                                .max_w(px(200.))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(10.5))
                                .text_color(p.text_tertiary)
                                .child(path.clone()),
                        ),
                    menu_metrics::SECTION_H + 22.0,
                );
                menu.block();
                let key = "ctx:quiet-repo:remove";
                let hover = self.hover_value(key);
                let id_for_click = id.clone();
                let mut remove_item =
                    menu_item(key, IconName::Trash, "移除此仓库", None, true, &p, hover, cx)
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.context_menu = None;
                            this.remove_quiet_repo(&id_for_click, window, cx);
                        }));
                #[cfg(feature = "devtools")]
                {
                    remove_item = remove_item.child(crate::devtools::rect_probe(
                        self.devtools_hub.rects.quiet_repo_remove_item.clone(),
                    ));
                }
                menu.push(remove_item, menu_metrics::ROW_H);
                menu.push(
                    div()
                        .px(px(menu_metrics::ROW_PAD_X))
                        .pt(px(2.))
                        .text_size(px(10.5))
                        .text_color(p.text_tertiary)
                        .child("仅移除侧栏引用，不删除 Quiet 库文件"),
                    26.0,
                );
            }
        }

        let est_h = menu.est_height();
        let view = crate::overlay_pos::Rect::new(0.0, 0.0, self.viewport_w, self.viewport_h);
        let placed = crate::overlay_pos::clamp_into(
            (cm.pos.x.as_f32(), cm.pos.y.as_f32()),
            (menu_metrics::WIDTH, est_h),
            view,
        );
        let max_h = placed.max_height.unwrap_or_else(|| {
            crate::overlay_pos::height_from(view, placed.y).max(80.0)
        });
        menu.set_max_height(Some(max_h));
        let panel = menu.render(&p);

        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.context_menu = None;
                        #[cfg(feature = "devtools")]
                        {
                            this.dev_dirty = true;
                        }
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, _, _, cx| {
                        this.context_menu = None;
                        #[cfg(feature = "devtools")]
                        {
                            this.dev_dirty = true;
                        }
                        cx.notify();
                    }),
                )
                .child(div().absolute().left(px(placed.x)).top(px(placed.y)).child(panel)),
        )
    }

    // ---------- 统一弹窗（新建/重命名/确认删除/回收站） ----------

    pub(crate) fn dialog_validation(&self, cx: &Context<Self>) -> DialogValidation {
        let Some(d) = self.dialog.as_ref() else {
            return DialogValidation {
                error: None,
                can_confirm: false,
                value: String::new(),
            };
        };
        let raw = d
            .input
            .as_ref()
            .map(|input| input.read(cx).value().to_string())
            .unwrap_or_default();
        dialog_validate_for_state(&d.kind, &raw, &self.folders, &self.tags, self.space, d.closing)
    }

    pub fn render_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let d = self.dialog.as_ref()?;
        let p = self.palette;
        let prog = d.anim.value.clamp(0.0, 1.0);
        let input = d.input.clone();
        let input_value = input
            .as_ref()
            .map(|input| input.read(cx).value().to_string())
            .unwrap_or_default();
        let validation = dialog_validate_for_state(
            &d.kind,
            &input_value,
            &self.folders,
            &self.tags,
            self.space,
            d.closing,
        );
        let meta = dialog_meta(&d.kind, self.space);
        let focused = d.input_focused;
        let can_confirm = validation.can_confirm;
        // 确认弹窗没有输入实体可聚焦；把焦点放到弹窗壳，保证 Esc/Enter 不依赖
        // 之前的网格焦点是否还在。关闭动画中不再抢焦点。
        if input.is_none() && !d.closing && !self.dialog_focus.is_focused(window) {
            self.dialog_focus.focus(window, cx);
        }
        let error = validation.error.clone().unwrap_or_default();
        let has_error = !error.is_empty();

        let close_key = "dlg:close";
        let cancel_key = "dlg:cancel";
        let ok_key = "dlg:confirm";
        let clear_key = "dlg:clear";
        let close_hover = self.hover_value(close_key);
        let cancel_hover = self.hover_value(cancel_key);
        let ok_hover = self.hover_value(ok_key);
        let clear_hover = self.hover_value(clear_key);

        let (icon_bg, icon_border, icon_fg) = if meta.danger {
            (alpha_mul(p.danger, 0.10), alpha_mul(p.danger, 0.26), p.danger)
        } else {
            (p.subtle, p.divider, p.text_secondary)
        };
        let icon_badge = div()
            .w(px(30.))
            .h(px(30.))
            .rounded(px(8.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(icon_bg)
            .border_1()
            .border_color(icon_border)
            .child(icon_el(meta.icon, 15., icon_fg));

        let title_block = v_flex()
            .flex_1()
            .min_w(px(0.))
            .gap(px(2.))
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(meta.title.clone()),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(p.text_tertiary)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(meta.subtitle.clone()),
            );

        let close = div()
            .id(close_key)
            .w(px(26.))
            .h(px(26.))
            .rounded(px(7.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(alpha_mul(p.hover, close_hover))
            .child(icon_el(
                IconName::X,
                13.,
                mix(p.text_tertiary, p.text, close_hover),
            ))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.set_hover_target(close_key, if *hovered { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.cancel_dialog(cx);
            }));

        let header = h_flex()
            .flex_shrink_0()
            .pt(px(16.))
            .pb(px(12.))
            .pl(px(18.))
            .pr(px(16.))
            .gap(px(10.))
            .items_center()
            .child(icon_badge)
            .child(title_block)
            .child(close);

        let mut body = v_flex()
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scrollbar()
            .px(px(18.))
            .pt(px(2.))
            .pb(px(16.))
            .gap(px(8.));
        if let Some(desc) = meta.body.clone() {
            body = body.child(
                div()
                    .text_size(px(12.5))
                    .line_height(relative(1.55))
                    .text_color(p.text_secondary)
                    .child(desc),
            );
        }

        if meta.has_input {
            if let Some(input) = input.clone() {
                let shell_bg = if focused || has_error { p.canvas } else { p.subtle };
                let shell_border = if has_error {
                    p.danger
                } else if focused {
                    p.accent
                } else {
                    p.border
                };
                let input_icon = meta.input_icon.unwrap_or(IconName::Folder);
                let mut shell = h_flex()
                    .h(px(36.))
                    .px(px(10.))
                    .gap(px(8.))
                    .rounded(px(crate::palette::RADIUS_CONTROL))
                    .bg(shell_bg)
                    .border_1()
                    .border_color(shell_border)
                    .items_center()
                    .child(icon_el(input_icon, 14., p.text_tertiary))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .child(Input::new(&input).appearance(false)),
                    );
                if !input_value.is_empty() {
                    let clear_input = input.clone();
                    shell = shell.child(
                        div()
                            .id(clear_key)
                            .w(px(18.))
                            .h(px(18.))
                            .rounded(px(5.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .bg(alpha_mul(p.hover, clear_hover))
                            .child(icon_el(IconName::X, 10., p.text_tertiary))
                            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                                this.set_hover_target(clear_key, if *hovered { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |_, _: &ClickEvent, window, cx| {
                                clear_input.update(cx, |state, cx| {
                                    state.set_value("", window, cx);
                                });
                                let focus = clear_input.read(cx).focus_handle(cx);
                                focus.focus(window, cx);
                                cx.notify();
                            })),
                    );
                }
                body = body.child(shell);
                if has_error {
                    body = body.child(
                        h_flex()
                            .gap(px(5.))
                            .items_center()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .child(icon_el(IconName::CircleAlert, 12., p.danger)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .text_size(px(11.5))
                                    .line_height(relative(1.4))
                                    .text_color(p.danger)
                                    .child(error.clone()),
                            ),
                    );
                }
            }
        }

        let keycap = |label: &str| {
            div()
                .h(px(18.))
                .px(px(5.))
                .rounded(px(4.))
                .bg(p.raised)
                .border_1()
                .border_color(p.border)
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(10.))
                .text_color(p.text_secondary)
                .child(label.to_string())
        };
        // Enter 用项目图标而不是 Unicode 字符，避免不同系统字体把它渲染成小方点。
        let enter_keycap = div()
            .h(px(18.))
            .px(px(5.))
            .rounded(px(4.))
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .flex()
            .items_center()
            .justify_center()
            .child(icon_el(IconName::CornerDownLeft, 10., p.text_secondary));
        let hint = h_flex()
            .gap(px(6.))
            .items_center()
            .text_size(px(11.))
            .text_color(p.text_tertiary)
            .child(enter_keycap)
            .child(meta.confirm_label)
            .child(keycap("Esc"))
            .child("取消");

        let cancel = text_button(
            &p,
            cancel_key,
            TextButtonKind::Secondary,
            cancel_hover,
        )
        .cursor_pointer()
        .child("取消")
        .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
            this.set_hover_target(cancel_key, if *hovered { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.cancel_dialog(cx);
        }));

        let confirm = text_button(
            &p,
            ok_key,
            if meta.danger {
                TextButtonKind::Danger
            } else {
                TextButtonKind::Primary
            },
            if can_confirm { ok_hover } else { 0. },
        )
        .opacity(if can_confirm { 1.0 } else { 0.38 })
        .child(meta.confirm_label)
        .when(can_confirm, |button| {
            button
                .cursor_pointer()
                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                    this.set_hover_target(ok_key, if *hovered { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.confirm_dialog(cx);
                }))
        });

        let footer = h_flex()
            .flex_shrink_0()
            .justify_between()
            .items_center()
            .px(px(18.))
            .py(px(11.))
            .bg(p.subtle)
            .border_t_1()
            .border_color(p.divider)
            .rounded_b(px(inner_border_radius(RADIUS_DIALOG, 1.0)))
            .child(hint)
            .child(
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .child(cancel)
                    .child(confirm),
            );

        let shell = v_flex()
            .w(px(384.))
            .max_h(px((self.viewport_h - 32.0).max(180.0)))
            .rounded(px(RADIUS_DIALOG))
            .overflow_hidden()
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark))
            .track_focus(&self.dialog_focus)
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            // GPUI 先派发 KeyBinding Action，再派发 capture_key_down。输入框组合态
            // 下的 Esc 会先被 InputState 的 Escape action unmark 并 propagate，
            // 到 key_down 时 is_composing 已变 false；因此在 action capture 阶段
            // 先记下「本次 Esc/Enter 属于 IME」，key_down 只消费标记、不关窗/提交。
            .capture_action::<Escape>({
                let input = input.clone();
                let consumed = d.ime_key_consumed.clone();
                move |_, _, cx| {
                    if input
                        .as_ref()
                        .map(|input| input.read(cx).is_composing())
                        .unwrap_or(false)
                    {
                        consumed.set(true);
                    }
                }
            })
            .capture_action::<Enter>({
                let input = input.clone();
                let consumed = d.ime_key_consumed.clone();
                move |_, _, cx| {
                    if input
                        .as_ref()
                        .map(|input| input.read(cx).is_composing())
                        .unwrap_or(false)
                    {
                        consumed.set(true);
                    }
                }
            })
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                let key = ev.keystroke.key.as_str();
                if !matches!(key, "escape" | "enter" | "return") {
                    return;
                }
                let consumed = this
                    .dialog
                    .as_ref()
                    .map(|d| d.ime_key_consumed.replace(false))
                    .unwrap_or(false);
                let composing = this
                    .dialog
                    .as_ref()
                    .and_then(|d| d.input.as_ref())
                    .map(|input| input.read(cx).is_composing())
                    .unwrap_or(false);
                let closing = this
                    .dialog
                    .as_ref()
                    .map(|d| d.closing)
                    .unwrap_or(false);
                let mods = ev.keystroke.modifiers;
                if consumed
                    || composing
                    || closing
                    || ev.is_held
                    || mods.shift
                    || mods.control
                    || mods.platform
                    || mods.alt
                {
                    cx.stop_propagation();
                    return;
                }
                match key {
                    "escape" => {
                        this.cancel_dialog(cx);
                        cx.stop_propagation();
                    }
                    "enter" | "return" => {
                        if this.dialog_validation(cx).can_confirm {
                            this.confirm_dialog(cx);
                        }
                        cx.stop_propagation();
                    }
                    _ => {}
                }
            }))
            .opacity(prog)
            .mt(px(8.0 * (1.0 - prog)))
            .child(header)
            .child(body)
            .child(footer);

        // 输入框聚焦时，Enter 只由 shell 的 capture_key_down 提交（InputEvent::PressEnter
        // 不再触发 confirm_dialog）；Esc 组合态由上面的 capture_action 标记后放行给
        // InputState unmark，key_down 只消费标记，绝不关窗或误提交。

        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_move(|_, _, cx| cx.stop_propagation())
                .flex()
                .items_center()
                .justify_center()
                .bg(hsla(
                    0.,
                    0.,
                    0.,
                    if p.is_dark { 0.48 } else { 0.24 } * prog,
                ))
                .child(shell),
        )
    }

    // ---------- 欢迎页 / 库切换 ----------

    /// 首次建库与切换库统一渲染悬浮卡片引导层；`can_cancel` 决定可关闭与切换文案。
    pub fn render_welcome(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        self.welcome.as_ref()?;
        Some(self.render_first_run_onboarding(cx))
    }

    pub fn render_drag_overlay(&mut self, n: usize) -> Option<Div> {
        if n == 0 {
            return None;
        }
        let p = self.palette;
        let msg = if let Some(fid) = self.current_folder_id() {
            let fname = self
                .folders
                .iter()
                .find(|f| f.id == fid)
                .map(|f| f.name.clone())
                .unwrap_or_else(|| "当前文件夹".into());
            format!("松开以导入 {n} 个项目到「{fname}」")
        } else {
            format!("松开以导入 {n} 个项目到图库（或直接拖到左侧任意文件夹）")
        };
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(hsla(0., 0., 0., 0.14))
                .child(
                    div()
                        .px(px(24.))
                        .py(px(16.))
                        .rounded(px(14.))
                        .bg(p.raised)
                        .border_2()
                        .border_color(p.accent)
                        .shadow(popup_shadow(p.is_dark))
                        .text_size(px(13.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text)
                        .child(msg),
                ),
        )
    }
}


/// 右键菜单「复制原网页链接」可用的来源网址：仅单选、且去空白后非空时才显示。
pub(crate) fn copyable_source_url(n: usize, source_url: Option<&str>) -> Option<String> {
    if n != 1 {
        return None;
    }
    let url = source_url?.trim();
    if url.is_empty() {
        None
    } else {
        Some(url.to_string())
    }
}

/// Quiet 图库「导入到图库」菜单的文件夹清单：按父子树展开，层级用全角空格缩进。
pub(crate) fn quiet_import_folder_choices(
    folders: &[crate::api::Folder],
) -> Vec<(crate::api::FolderId, String)> {
    fn walk(
        folders: &[crate::api::Folder],
        parent: Option<&str>,
        depth: usize,
        out: &mut Vec<(crate::api::FolderId, String)>,
    ) {
        let mut children: Vec<&crate::api::Folder> = folders
            .iter()
            .filter(|f| f.parent.as_deref() == parent)
            .collect();
        children.sort_by(|a, b| crate::ui::widgets::nat_cmp(&a.name, &b.name));
        for folder in children {
            out.push((
                folder.id.clone(),
                format!("{}{}", "　".repeat(depth), folder.name),
            ));
            walk(folders, Some(folder.id.as_str()), depth + 1, out);
        }
    }
    let mut out = Vec::new();
    walk(folders, None, 0, &mut out);
    out
}

/// 侧栏「文件夹 +」菜单项：新建文件夹恒可用；导入 Quiet 仓库按 CLI 是否就绪启用。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FolderAddEntry {
    NewFolder,
    ImportQuiet,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FolderAddItem {
    pub entry: FolderAddEntry,
    pub label: &'static str,
    /// 副标题：导入项给出「可用 / 未安装」引导。
    pub hint: Option<&'static str>,
    pub enabled: bool,
}

pub(crate) fn folder_add_menu_items(quiet_cli_present: bool) -> Vec<FolderAddItem> {
    vec![
        FolderAddItem {
            entry: FolderAddEntry::NewFolder,
            label: "新建文件夹",
            hint: None,
            enabled: true,
        },
        FolderAddItem {
            entry: FolderAddEntry::ImportQuiet,
            label: "导入 Quiet 仓库…",
            hint: Some(if quiet_cli_present {
                "把本机 Quiet 库作为只读图库来源"
            } else {
                "未检测到 quiet CLI · 安装后可用"
            }),
            enabled: quiet_cli_present,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::{
        copyable_source_url, folder_add_menu_items, folder_color_popover_menu,
        is_folder_color_popover_name, quicklook_card_rect, scrim_alphas, FolderAddEntry,
    };
    use gpui_kit::{point, px};

    #[::core::prelude::v1::test]
    fn folder_add_menu_disables_quiet_import_without_cli() {
        // CLI 就绪：两项都可点，导入项带一句可用说明。
        let ready = folder_add_menu_items(true);
        assert_eq!(ready.len(), 2);
        assert!(ready.iter().all(|item| item.enabled));
        let quiet_ready = ready
            .iter()
            .find(|item| item.entry == FolderAddEntry::ImportQuiet)
            .expect("必须提供导入 Quiet 仓库项");
        assert!(quiet_ready.hint.unwrap().contains("只读"));

        // CLI 缺失：导入项禁用并附安装引导；新建文件夹不受影响。
        let missing = folder_add_menu_items(false);
        let quiet_missing = missing
            .iter()
            .find(|item| item.entry == FolderAddEntry::ImportQuiet)
            .unwrap();
        assert!(!quiet_missing.enabled, "未装 CLI 时导入项必须禁用");
        assert!(quiet_missing.hint.unwrap().contains("未检测到 quiet CLI"));
        let new_folder = missing
            .iter()
            .find(|item| item.entry == FolderAddEntry::NewFolder)
            .unwrap();
        assert!(new_folder.enabled, "新建文件夹不受 quiet CLI 影响");
        assert_eq!(new_folder.label, "新建文件夹");
    }

    #[::core::prelude::v1::test]
    fn quicklook_card_is_centered_and_inside_safe_margins() {
        let (x, y, w, h) = quicklook_card_rect(1360.0, 861.0);
        assert!((x * 2.0 + w - 1360.0).abs() < 0.01, "卡片水平居中");
        assert!((y * 2.0 + h - 861.0).abs() < 0.01, "卡片垂直居中");
        assert!(w >= 320.0 && h >= 200.0);
        // 小窗口也必须是合法矩形，供原生虚化层直接使用。
        let (x, y, w, h) = quicklook_card_rect(400.0, 300.0);
        assert!(w > 0.0 && h > 0.0 && x >= 0.0 && y >= 0.0);
        assert!(x + w <= 400.0 + 0.01 && y + h <= 300.0 + 0.01);
    }

    #[::core::prelude::v1::test]
    fn copy_url_only_for_single_selection_with_real_source() {
        assert_eq!(
            copyable_source_url(1, Some(" https://x.com/alice/status/1 \n")),
            Some("https://x.com/alice/status/1".to_string())
        );
        assert_eq!(copyable_source_url(1, None), None, "本地素材无来源网址");
        assert_eq!(copyable_source_url(1, Some("   ")), None, "空白网址不显示");
        assert_eq!(
            copyable_source_url(2, Some("https://example.com/a")),
            None,
            "多选不显示复制链接"
        );
    }

    #[::core::prelude::v1::test]
    fn quiet_import_folder_choices_walk_tree_and_indent() {
        // 「导入到图库」菜单：按父子树展开、同级按名称排序、子级用全角空格缩进。
        let folders = vec![
            crate::api::Folder {
                id: "b".into(),
                name: "B 项目".into(),
                parent: None,
                color: None,
                item_count: 0,
            },
            crate::api::Folder {
                id: "a".into(),
                name: "A 目录".into(),
                parent: None,
                color: None,
                item_count: 0,
            },
            crate::api::Folder {
                id: "b1".into(),
                name: "子文件夹".into(),
                parent: Some("b".into()),
                color: None,
                item_count: 0,
            },
        ];
        let choices = super::quiet_import_folder_choices(&folders);
        let labels: Vec<String> = choices.iter().map(|(_, l)| l.clone()).collect();
        assert_eq!(
            labels,
            vec!["A 目录".to_string(), "B 项目".to_string(), "　子文件夹".to_string()]
        );
        assert_eq!(choices[2].0, "b1");
    }

    #[::core::prelude::v1::test]
    fn scrim_never_double_layers() {
        let (outer, inner) = scrim_alphas(true, true, 1.0);
        assert_eq!(outer, 0.0);
        assert_eq!(inner, 0.38);
        let (outer, inner) = scrim_alphas(false, true, 1.0);
        assert_eq!(outer, 0.50);
        assert_eq!(inner, 0.0);
    }

    #[::core::prelude::v1::test]
    fn folder_color_popover_menu_is_marked_and_anchored_next_to_icon() {
        // 左键图标入口复用右键菜单槽位：kind 保持 Folder，但 name 是专用标记。
        let anchor = point(px(40.0), px(300.0));
        let menu = folder_color_popover_menu("fld_a".to_string(), anchor);
        match &menu.kind {
            crate::ContextMenuKind::Folder { id, name } => {
                assert_eq!(id, "fld_a");
                assert!(
                    is_folder_color_popover_name(name),
                    "左键入口必须带色板浮层标记：{name:?}"
                );
            }
            _ => panic!("色板浮层必须复用 Folder 槽位"),
        }
        // 锚点 = 图标右侧 8px、纵向以图标为中线的面板左上角（越界由 clamp_into 收口）。
        assert_eq!(menu.pos.x.as_f32(), 48.0);
        assert_eq!(menu.pos.y.as_f32(), 268.0);
        // 普通右键菜单不受影响。
        assert!(!is_folder_color_popover_name("alpha"));
        assert!(!is_folder_color_popover_name("文件夹颜色"));
    }

}
