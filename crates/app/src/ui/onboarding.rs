//! 首次建库引导页（整窗左右对开满幅出血）。
//!
//! 仅在「启动时未选库 / 上次库失效」（`welcome.can_cancel == false`）时使用；
//! 用户在软件内主动「切换/新建库」仍走 `overlay.rs` 里原有的 440px 轻量悬浮弹窗。
//!
//! 左半屏 56%：预渲染的群山云海 ASCII 成品图满幅出血 + 品牌角标 + 双语标语；
//! 右半屏 44%：极简建库操作区（新建 / 打开 / 最近打开 / 加载与错误态）。

use crate::bg::Job;
use crate::palette::{alpha_mul, mix};
use crate::ui::widgets::icon_el;
use crate::AppView;
use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use std::path::Path;
use std::sync::{Arc, OnceLock};

/// 首次建库 / 当前无可用库时，才渲染整窗引导页。
///
/// `can_cancel == true` 表示应用内主动切换/新建库，此时必须保留原轻量弹窗。
pub(crate) fn is_first_run_onboarding(can_cancel: bool) -> bool {
    !can_cancel
}

const HERO_LIGHT_WEBP: &[u8] = include_bytes!("../../assets/onboarding/onboarding-hero-light.webp");
const HERO_DARK_WEBP: &[u8] = include_bytes!("../../assets/onboarding/onboarding-hero-dark.webp");

static HERO_LIGHT: OnceLock<Arc<Image>> = OnceLock::new();
static HERO_DARK: OnceLock<Arc<Image>> = OnceLock::new();

/// 内嵌高清成品图只构造一次，避免每次重绘重复拷贝 190KB 字节与重算哈希。
fn hero_image(dark: bool) -> Arc<Image> {
    let (cell, bytes) = if dark {
        (&HERO_DARK, HERO_DARK_WEBP)
    } else {
        (&HERO_LIGHT, HERO_LIGHT_WEBP)
    };
    cell.get_or_init(|| Arc::new(Image::from_bytes(ImageFormat::Webp, bytes.to_vec())))
        .clone()
}

impl AppView {
    fn onboarding_open_picker(&mut self, title: &'static str, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let Some(handle) = rfd::AsyncFileDialog::new()
                .set_title(title)
                .pick_folder()
                .await
            else {
                return;
            };
            let path = handle.path().to_path_buf();
            let _ = this.update(cx, |this, cx| {
                if let Some(w) = &mut this.welcome {
                    w.busy = true;
                    w.error = None;
                }
                this.bg.send(Job::Open { path });
                cx.notify();
            });
        })
        .detach();
    }

    fn onboarding_open_path(&mut self, path: String, cx: &mut Context<Self>) {
        if let Some(w) = &mut self.welcome {
            w.busy = true;
            w.error = None;
        }
        self.bg.send(Job::Open {
            path: std::path::PathBuf::from(path),
        });
        cx.notify();
    }

    /// 左半屏满幅主视觉。
    fn render_onboarding_hero(&self) -> Div {
        let p = self.palette;
        let dark = p.is_dark;

        let brand_bg = if dark {
            hsla(0., 0., 0.08, 0.64)
        } else {
            hsla(0., 0., 1., 0.78)
        };
        let brand_border = if dark {
            hsla(0., 0., 1., 0.12)
        } else {
            hsla(0., 0., 0., 0.06)
        };
        let brand_text = if dark {
            hsla(0., 0., 0.96, 1.0)
        } else {
            hsla(0., 0., 0.11, 1.0)
        };

        // macOS 避开系统红绿灯安全区；Windows 顶部 20px 即可。
        #[cfg(target_os = "macos")]
        let (brand_top, brand_left) = (44.0, 22.0);
        #[cfg(not(target_os = "macos"))]
        let (brand_top, brand_left) = (20.0, 22.0);

        let brand = h_flex()
            .absolute()
            .top(px(brand_top))
            .left(px(brand_left))
            .gap(px(9.))
            .items_center()
            .pl(px(6.))
            .pr(px(11.))
            .py(px(5.))
            .rounded(px(9.))
            .bg(brand_bg)
            .border_1()
            .border_color(brand_border)
            .child(
                div()
                    .size(px(20.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(linear_gradient(
                        135.0,
                        linear_color_stop(p.accent, 0.0),
                        linear_color_stop(rgb(0x64A8FF), 1.0),
                    ))
                    .text_size(px(11.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(white())
                    .child("F"),
            )
            .child(
                div()
                    .text_size(px(13.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(brand_text)
                    .child("Fullfold"),
            );
        let scrim = if dark {
            linear_gradient(
                0.0,
                linear_color_stop(hsla(0., 0., 0.06, 0.96), 0.0),
                linear_color_stop(hsla(0., 0., 0.06, 0.02), 1.0),
            )
        } else {
            linear_gradient(
                0.0,
                linear_color_stop(hsla(0., 0., 1., 0.96), 0.0),
                linear_color_stop(hsla(0., 0., 1., 0.02), 1.0),
            )
        };
        let (title_color, sub_color) = if dark {
            (hsla(0., 0., 0.98, 0.96), hsla(0., 0., 0.92, 0.78))
        } else {
            (hsla(0., 0., 0.08, 0.94), hsla(0., 0., 0.11, 0.74))
        };

        let copy = div()
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .pt(px(120.))
            .px(px(28.))
            .pb(px(26.))
            .bg(scrim)
            .child(
                div()
                    .text_size(px(24.))
                    .font_weight(FontWeight::MEDIUM)
                    .line_height(relative(1.26))
                    .text_color(title_color)
                    .child("Your visual library,\nfolded locally."),
            )
            .child(
                div()
                    .mt(px(7.))
                    .text_size(px(12.5))
                    .text_color(sub_color)
                    .child("文章剪藏 · 高保真快照 · 视觉灵感库"),
            );

        div()
            .relative()
            .h_full()
            .w(px((self.viewport_w * 0.56).max(0.0)))
            .flex_shrink_0()
            .overflow_hidden()
            .child(img(hero_image(dark)).size_full().object_fit(ObjectFit::Cover))
            .child(brand)
            .child(copy)
    }

    fn onboarding_action_button(
        &self,
        key: &str,
        label: &str,
        icon: IconName,
        primary: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let hover = self.hover_value(key);
        let (bg, fg, border) = if primary {
            (
                mix(p.accent, white(), 0.08 * hover),
                white(),
                p.accent,
            )
        } else {
            (
                mix(p.subtle, p.hover, hover),
                p.text,
                p.border,
            )
        };
        let key = key.to_string();
        h_flex()
            .id(key.clone())
            .w_full()
            .h(px(if primary { 42. } else { 40. }))
            .gap(px(8.))
            .items_center()
            .justify_center()
            .rounded(px(10.))
            .bg(bg)
            .border_1()
            .border_color(border)
            .cursor_pointer()
            .text_size(px(13.5))
            .font_weight(if primary {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .text_color(fg)
            .child(icon_el(icon, 16., fg))
            .child(label.to_string())
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(&key, if *h { 1. } else { 0. });
                cx.notify();
            }))
    }

    /// 右半屏建库操作区。
    fn render_onboarding_actions(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let (busy, error) = match self.welcome.as_ref() {
            Some(w) => (w.busy, w.error.clone()),
            None => (false, None),
        };
        let recent: Vec<String> = self.settings.recent.clone();

        let mut main = v_flex()
            .w_full()
            .gap(px(22.))
            .child(
                v_flex()
                    .w_full()
                    .items_start()
                    .gap(px(12.))
                    .child(
                        div()
                            .h(px(24.))
                            .px(px(10.))
                            .rounded(px(12.))
                            .flex()
                            .items_center()
                            .bg(p.accent_soft)
                            .text_size(px(11.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.accent)
                            .child("首次使用 · 选择储存位置"),
                    )
                    .child(
                        div()
                            .text_size(px(24.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .line_height(relative(1.3))
                            .text_color(p.text)
                            .child("选一个文件夹，\n建立你的灵感储存库"),
                    )
                    .child(
                        div()
                            .max_w(px(440.))
                            .text_size(px(13.5))
                            .line_height(relative(1.6))
                            .text_color(p.text_secondary)
                            .child(
                                "每一篇剪藏、离线网页快照、划词批注和图片素材，都会以清晰可读的普通文件留在你自己的硬盘里。",
                            ),
                    ),
            );

        if busy {
            main = main.child(
                h_flex()
                    .w_full()
                    .gap(px(8.))
                    .items_center()
                    .text_size(px(13.))
                    .text_color(p.text_secondary)
                    .child(icon_el(IconName::LoaderCircle, 15., p.text_secondary))
                    .child("正在打开图库…（大库首次建索引需要几秒）"),
            );
        } else {
            main = main.child(
                v_flex()
                    .w_full()
                    .gap(px(10.))
                    .child(
                        self.onboarding_action_button(
                            "onb:new",
                            "新建储存库",
                            IconName::FolderPlus,
                            true,
                            cx,
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.onboarding_open_picker("选择新图库文件夹", cx);
                        })),
                    )
                    .child(
                        self.onboarding_action_button(
                            "onb:open",
                            "打开已有储存库",
                            IconName::FolderOpen,
                            false,
                            cx,
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.onboarding_open_picker("选择已有图库文件夹", cx);
                        })),
                    ),
            );
        }

        if let Some(err) = error {
            main = main.child(
                div()
                    .w_full()
                    .text_size(px(12.))
                    .text_color(p.danger)
                    .child(err),
            );
        }

        if !recent.is_empty() {
            let mut list = v_flex()
                .id("onb:recent-list")
                .w_full()
                .gap(px(2.))
                .max_h(px(150.))
                .overflow_y_scrollbar();
            for (i, r) in recent.iter().enumerate() {
                let key = format!("onb:recent:{i}");
                let hover = self.hover_value(&key);
                let name = Path::new(r)
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| r.clone());
                let key2 = key.clone();
                let path = r.clone();
                list = list.child(
                    h_flex()
                        .id(key.clone())
                        .w_full()
                        .h(px(40.))
                        .px(px(9.))
                        .gap(px(9.))
                        .items_center()
                        .rounded(px(8.))
                        .bg(alpha_mul(p.hover, hover))
                        .cursor_pointer()
                        .child(icon_el(IconName::Folder, 14., p.text_tertiary))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w(px(0.))
                                .gap(px(1.))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .text_color(p.text)
                                        .text_ellipsis()
                                        .child(name),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(p.text_tertiary)
                                        .text_ellipsis()
                                        .child(path.clone()),
                                ),
                        )
                        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                            this.set_hover_target(&key2, if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.onboarding_open_path(path.clone(), cx);
                        })),
                );
            }
            main = main.child(
                v_flex()
                    .w_full()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text_tertiary)
                            .child("最近打开过的储存库"),
                    )
                    .child(list),
            );
        }

        let footnote = v_flex()
            .w_full()
            .gap(px(14.))
            .child(div().h(px(1.)).w_full().bg(p.divider))
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(p.text_tertiary)
                    .child("随时可在主界面左下角切换或新建多个储存库 · 零私有云锁定"),
            );

        // 顶部预留窗口控制三键的高度，右侧内容整体留白避让。
        v_flex()
            .flex_1()
            .h_full()
            .min_w(px(0.))
            .bg(p.canvas)
            .pt(px(52.))
            .pb(px(26.))
            .pl(px(46.))
            .pr(px(46.))
            .child(
                v_flex()
                    .flex_1()
                    .w_full()
                    .min_h(px(0.))
                    .justify_center()
                    .child(main),
            )
            .child(footnote)
    }

    /// 首次建库：整窗左右对开满幅出血引导页。
    pub(crate) fn render_first_run_onboarding(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let prog = self
            .welcome
            .as_ref()
            .map(|w| w.anim.value.clamp(0.0, 1.0))
            .unwrap_or(1.0);

        let hero = self.render_onboarding_hero();
        let actions = self.render_onboarding_actions(cx);

        // 顶部拖拽区：Windows 上右侧避让自绘窗口控制三键，不遮挡其命中区。
        #[allow(unused_mut)]
        let mut drag = div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(52.))
            .window_control_area(WindowControlArea::Drag);
        #[cfg(not(target_os = "macos"))]
        {
            drag = drag.right(px(crate::WINDOW_CONTROLS_W));
        }

        div()
            .absolute()
            .inset_0()
            .size_full()
            .flex()
            .flex_row()
            .bg(p.canvas)
            .opacity(prog)
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .child(hero)
            .child(div().w(px(1.)).h_full().flex_shrink_0().bg(p.divider))
            .child(actions)
            .child(drag)
    }
}

#[cfg(test)]
mod tests {
    use super::{is_first_run_onboarding, HERO_DARK_WEBP, HERO_LIGHT_WEBP};

    #[test]
    fn first_run_without_library_uses_full_window_onboarding() {
        assert!(is_first_run_onboarding(false));
    }

    #[test]
    fn in_app_library_switch_keeps_light_modal() {
        assert!(!is_first_run_onboarding(true));
    }

    #[test]
    fn bundled_hero_assets_are_valid_webp() {
        for bytes in [HERO_LIGHT_WEBP, HERO_DARK_WEBP] {
            let img = image::load_from_memory_with_format(bytes, image::ImageFormat::WebP)
                .expect("内嵌引导页主视觉必须是可解码 WebP");
            assert_eq!(img.width(), 920);
            assert_eq!(img.height(), 1022);
        }
    }
}
