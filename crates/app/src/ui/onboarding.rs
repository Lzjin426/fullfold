//! 建库引导层（悬浮小卡片）。
//!
//! 首次建库（`welcome.can_cancel == false`）与软件内主动切换/新建库（`can_cancel == true`）
//! 统一使用本层：背景露出应用空壳 + 压暗蒙层，居中显示建库卡片。
//! 卡片内是标题、一句说明与建库操作区（新建 / 打开 / 最近打开 / 加载与错误态）；
//! 切换模式为按侧栏库按钮锚定的库卡列表（`onboarding_switch.rs`），当前库右键可重新扫描。
//! 首次建库必须留在引导层（不可 Esc）；切换库可 Esc / 点蒙层关闭。

use crate::AppView;
use crate::bg::Job;
use crate::palette::alpha_mul;
use crate::ui::settings_modal::{SettingsButtonKind, SettingsStyle, button_shell, group_surface};
use crate::ui::widgets::{TipPlacement, icon_el, with_icon_tip};
use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::path::Path;

/// 卡片宽度（对齐第九版主稿 `.libCore` `min(372px, calc(100vw - 36px))`）。
pub(crate) const WELCOME_CARD_W: f32 = 372.0;
/// 浏览器扩展引导卡沿用较宽规格以容纳配对步骤。
const EXTENSION_GUIDE_CARD_W: f32 = 440.0;
pub(crate) use crate::palette::RADIUS_DIALOG as WELCOME_CARD_RADIUS;
/// 默认（及安全兜底）的资料库文件夹名：文稿/Fullfold、桌面/Fullfold…
pub(crate) const DEFAULT_LIBRARY_FOLDER: &str = "Fullfold";

/// 切换模式（应用内主动换库）才允许 Esc / 点蒙层关闭；首次建库必须留在引导层。
pub(crate) fn onboarding_can_dismiss(can_cancel: bool) -> bool {
    can_cancel
}

/// 场景 54 切库弹层按真实 `nav:library` 按钮矩形定位；侧栏折叠或无可见锚点时回退左下安全区。
pub(crate) fn local_switcher_placement(
    anchor: Option<crate::overlay_pos::Rect>,
    card_w: f32,
    base_max_h: f32,
    vp_w: f32,
    vp_h: f32,
) -> (f32, f32, f32) {
    let max_left = (vp_w - card_w - 8.0).max(8.0);
    if let Some(r) = anchor {
        let left = r.x.clamp(8.0, max_left);
        let bottom = (vp_h - r.y + 8.0).clamp(16.0, (vp_h - 160.0).max(16.0));
        let max_h = (r.y - 24.0).clamp(160.0, base_max_h.max(160.0));
        (left, bottom, max_h)
    } else {
        let left = 12.0_f32.min(max_left);
        let bottom = 16.0_f32;
        let max_h = (vp_h - bottom - 20.0).clamp(160.0, base_max_h.max(160.0));
        (left, bottom, max_h)
    }
}

/// 两种模式的标签与主标题：用词统一「资料库」。
pub(crate) fn onboarding_heading(can_cancel: bool) -> (&'static str, &'static str) {
    if can_cancel {
        (
            crate::i18n::t("切换或新建资料库"),
            crate::i18n::t("切换资料库"),
        )
    } else {
        (
            crate::i18n::t("首次使用 · 创建资料库"),
            crate::i18n::t("新建资料库"),
        )
    }
}

/// 「新建储存库」选中的文件夹 → 真正写入的落点：
/// 桌面 / 下载 / 文稿 / 主目录或任意非空文件夹自动下钻 `Fullfold` 子文件夹，
/// 绝不原地往这些目录写 `.fullfold/` 并全盘扫描。
pub(crate) fn resolve_new_library_target(
    selected: &Path,
    dir_non_empty: bool,
) -> std::path::PathBuf {
    crate::platform::caps::safe_new_library_target(
        selected,
        &crate::platform::caps::special_user_dirs(),
        dir_non_empty,
    )
}

/// 最近打开列表里哪一项就是当前库（按路径原样比对）。
pub(crate) fn is_current_library(entry: &str, current_root: Option<&Path>) -> bool {
    current_root.is_some_and(|root| Path::new(entry) == root)
}

fn switcher_width(base: f32, recent_count: usize) -> f32 {
    if recent_count <= 1 {
        base.min(312.)
    } else {
        base
    }
}

/// 悬浮卡片外框矩形（逻辑像素，顶左原点）：水平与垂直居中，受视口安全边距约束。
pub(crate) fn welcome_card_rect(viewport_w: f32, viewport_h: f32) -> (f32, f32, f32, f32) {
    let w = WELCOME_CARD_W.min((viewport_w - 36.0).max(280.0));
    let h = (viewport_h - 48.0).max(200.0);
    let x = ((viewport_w - w) * 0.5).max(0.0);
    let y = ((viewport_h - h) * 0.5).max(16.0);
    (x, y, w, h)
}

impl AppView {
    /// 打开文件夹选择器。`new_library` 为 true 时走防毁盘的安全落点逻辑。
    pub(super) fn onboarding_open_picker(
        &mut self,
        title: &'static str,
        new_library: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let picker = crate::pick::library_folder(window, title);
        cx.spawn(async move |this, cx| {
            let Some(path) = picker.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let path = if new_library {
                    let non_empty = crate::platform::caps::dir_has_entries(&path);
                    resolve_new_library_target(&path, non_empty)
                } else {
                    path
                };
                if let Some(w) = &mut this.welcome {
                    w.created_new = new_library;
                }
                this.request_library_switch(path, cx);
            });
        })
        .detach();
    }

    pub(super) fn onboarding_open_path(&mut self, path: String, cx: &mut Context<Self>) {
        if self.welcome.as_ref().is_some_and(|w| w.busy) {
            return;
        }
        if let Some(w) = &mut self.welcome {
            w.created_new = false;
        }
        let _ = self.request_library_switch(std::path::PathBuf::from(path), cx);
    }

    /// 轻量次级文字按钮（切换模式下的「重新扫描当前库」等）。
    pub(super) fn onboarding_text_button(
        &self,
        key: &str,
        label: &str,
        icon: IconName,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let s = SettingsStyle::for_palette(self.palette.is_dark);
        let hover = self.hover_value(key);
        let key = key.to_string();
        let fg = crate::palette::mix(s.text2, s.text_strong, hover);
        button_shell(&s, &key, SettingsButtonKind::Ghost, hover, true)
            .h(px(30.))
            .px(px(10.))
            .gap(px(7.))
            .text_size(px(12.))
            .child(icon_el(icon, 14., fg))
            .child(label.to_string())
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(&key, if *h { 1. } else { 0. });
                cx.notify();
            }))
    }

    /// 返回切库列表的轻量按钮。
    pub(super) fn onboarding_back_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let s = SettingsStyle::for_palette(self.palette.is_dark);
        let hover = self.hover_value("onb:back");
        let fg = crate::palette::mix(s.text2, s.text_strong, hover);
        button_shell(&s, "onb:back", SettingsButtonKind::Secondary, hover, true)
            .h(px(28.))
            .px(px(10.))
            .gap(px(5.))
            .text_size(px(12.))
            .child(icon_el(IconName::ArrowLeft, 12.5, fg))
            .child(crate::i18n::t("返回"))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("onb:back", if *h { 1. } else { 0. });
                cx.notify();
            }))
    }

    /// 卡片内的建库 / 切库操作区（对齐 v9 `.libCore`：切库态最近列表置顶，新建态名称与位置同组）。
    fn render_onboarding_actions(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let s = SettingsStyle::for_palette(p.is_dark);
        let (busy, error, can_cancel, mode_new) = match self.welcome.as_ref() {
            Some(w) => (w.busy, w.error.clone(), w.can_cancel, w.mode_new),
            None => (false, None, false, true),
        };
        let recent: Vec<String> = self.settings.recent.clone();

        // ---- 顶栏（v9 `.lfTop`：左图标+标题，右圆形关闭按钮；首次建库不可关闭） ----
        let close_hover = self.hover_value("onb:close");
        let close_btn = div()
            .id("onb:close")
            .w(px(24.))
            .h(px(24.))
            .rounded_full()
            .bg(if close_hover > 0.01 {
                s.hover
            } else {
                s.group_bg
            })
            .border_1()
            .border_color(p.divider)
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(icon_el(
                IconName::X,
                13.,
                crate::palette::mix(s.text3, s.text_strong, close_hover),
            ))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("onb:close", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.close_welcome();
                cx.notify();
            }));

        let header = h_flex()
            .w_full()
            .px(px(4.))
            .justify_between()
            .items_center()
            .gap(px(8.))
            .child(
                h_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .items_center()
                    .gap(px(7.))
                    .child(icon_el(
                        if mode_new {
                            IconName::FolderPlus
                        } else {
                            IconName::Library
                        },
                        15.5,
                        s.text_strong,
                    ))
                    .child(
                        div()
                            .text_size(px(14.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(s.text_strong)
                            .child(if mode_new {
                                onboarding_heading(false).1
                            } else {
                                onboarding_heading(true).1
                            }),
                    ),
            )
            .when(can_cancel, |row| row.child(close_btn));

        let mut main = v_flex().w_full().gap(px(10.));
        if busy {
            main = main.child(
                h_flex()
                    .w_full()
                    .py(px(12.))
                    .gap(px(8.))
                    .items_center()
                    .text_size(px(13.))
                    .text_color(s.text2)
                    .child(icon_el(IconName::LoaderCircle, 15., s.text2))
                    .child(crate::i18n::t("正在打开资料库…（大库首次建索引需要几秒）")),
            );
        } else if mode_new {
            main = main.child(self.render_onboarding_new_form(&s, can_cancel, &recent, window, cx));
        } else {
            main = main.child(self.render_library_switch_list(&s, &recent, can_cancel, cx));
        }

        if let Some(err) = error {
            main = main.child(
                div()
                    .w_full()
                    .px(px(4.))
                    .text_size(px(12.))
                    .text_color(s.danger)
                    .child(err),
            );
        }

        v_flex().w_full().gap(px(14.)).child(header).child(main)
    }

    /// 建库引导：背景空壳 + 压暗蒙层 + 居中悬浮卡片（首次建库与切换库共用）。
    pub(crate) fn render_first_run_onboarding(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let s = SettingsStyle::for_palette(p.is_dark);
        let vp_w = self.viewport_w;
        let vp_h = self.viewport_h;
        let prog = self
            .welcome
            .as_ref()
            .map(|w| w.anim.value.clamp(0.0, 1.0))
            .unwrap_or(1.0);
        let can_cancel = self.welcome.as_ref().map(|w| w.can_cancel).unwrap_or(false);

        let guide_state = self.welcome.as_ref().and_then(|w| w.ext_guide.clone());
        let is_guide = guide_state.is_some();
        let actions = match guide_state {
            Some(guide) => self.render_extension_guide(guide, cx),
            None => self.render_onboarding_actions(window, cx),
        };
        let (_, _, base_card_w, base_card_max_h) = welcome_card_rect(vp_w, vp_h);
        // 仅切库列表跟随侧栏入口。新建表单与扩展引导始终居中。
        let is_local_switcher = self
            .welcome
            .as_ref()
            .is_some_and(|w| w.can_cancel && !w.mode_new && w.ext_guide.is_none());
        let card_w = if is_guide {
            EXTENSION_GUIDE_CARD_W.min((vp_w - 32.0).max(280.0))
        } else if is_local_switcher {
            switcher_width(base_card_w, self.settings.recent.len())
        } else {
            base_card_w
        };
        let switcher_anchor = if is_local_switcher && !self.chrome.sidebar_collapsed {
            self.navigation
                .tile_rects
                .get_visible("nav:library", vp_w, vp_h)
        } else {
            None
        };
        let (switcher_left, switcher_bottom, switcher_max_h) =
            local_switcher_placement(switcher_anchor, card_w, base_card_max_h, vp_w, vp_h);
        let card_max_h = if is_local_switcher {
            switcher_max_h
        } else {
            base_card_max_h
        };

        let mut card = v_flex()
            .id("welcome-card")
            .w(px(card_w))
            .max_h(px(card_max_h))
            .p(px(8.))
            .rounded(px(WELCOME_CARD_RADIUS))
            .bg(s.modal_bg)
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .opacity(prog)
            .child(
                v_flex()
                    .w_full()
                    .max_h(px((card_max_h - 48.0).max(160.0)))
                    .overflow_y_scrollbar()
                    .id("welcome-body")
                    // 让按钮阴影留在滚动裁剪范围内。
                    .p(px(4.))
                    .child(actions),
            );
        if is_local_switcher {
            card = card
                .border_1()
                .border_color(p.border)
                .shadow(crate::ui::widgets::popup_shadow(p.is_dark))
                .mb(px(-5.0 * (1.0 - prog)));
            return crate::ui::shared::modal_shell::local_frame()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, _, cx| {
                        this.close_welcome();
                        cx.notify();
                    }),
                )
                .child(
                    crate::ui::shared::modal_shell::anchored_bottom_left(
                        switcher_left,
                        switcher_bottom,
                    )
                    .child(card),
                );
        }
        card = card
            .shadow(s.dialog_shadow.clone())
            .mt(px(8.0 * (1.0 - prog)));

        // 顶部拖拽区：Windows 上右侧避让自绘窗口控制三键，不遮挡其命中区。
        #[allow(unused_mut)]
        let mut drag = div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(52.))
            .window_control_area(WindowControlArea::Drag);
        if crate::platform::caps().window_controls_on_right {
            drag = drag.right(px(crate::WINDOW_CONTROLS_W));
        }

        // 蒙层直接做根背景（与灯箱/对话框同一套压暗材质）。根必须自带绘制内容：
        // 只有绝对定位子级、没有背景的容器在 GPUI 里不会绘制子树。
        let scrim_alpha = crate::ui::shared::modal_shell::scrim_alpha(p.is_dark) * prog;
        // 新建表单居中，长内容在卡片内部滚动。
        let mut root = div()
            .absolute()
            .inset_0()
            .size_full()
            .bg(hsla(0., 0., 0., scrim_alpha))
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .child(crate::ui::shared::modal_shell::centered().child(card))
            .child(drag);
        if can_cancel {
            // 点蒙层空白处取消；卡片自身 occlude 并拦截按下事件，不误关。
            root = root.on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    if is_guide {
                        this.finish_extension_guide(true);
                    } else {
                        this.close_welcome();
                    }
                    cx.notify();
                }),
            );
        }
        root
    }
}

#[cfg(test)]
#[path = "../../tests/unit/ui_onboarding_tests.rs"]
mod tests;
