//! 建库引导页（整窗左右对开满幅出血）。
//!
//! 首次建库（`welcome.can_cancel == false`）与软件内主动切换/新建库（`can_cancel == true`）
//! 统一使用本页；切换模式额外提供「返回」、当前库徽章与「重新扫描当前库」。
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

/// 切换模式（应用内主动换库）才允许 Esc / 返回关闭；首次建库必须留在引导页。
pub(crate) fn onboarding_can_dismiss(can_cancel: bool) -> bool {
    can_cancel
}

/// 两种模式的标签与主标题：首次建库是建档引导，切换模式只做换库。
pub(crate) fn onboarding_heading(can_cancel: bool) -> (&'static str, &'static str) {
    if can_cancel {
        ("切换或新建储存库", "切换储存库")
    } else {
        ("首次使用 · 选择储存位置", "选一个文件夹，\n建立你的灵感储存库")
    }
}

/// 最近打开列表里哪一项就是当前库（按路径原样比对）。
pub(crate) fn is_current_library(entry: &str, current_root: Option<&Path>) -> bool {
    current_root.is_some_and(|root| Path::new(entry) == root)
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
        if self.welcome.as_ref().is_some_and(|w| w.busy) {
            return;
        }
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

    /// 轻量次级文字按钮（切换模式下的「重新扫描当前库」等）。
    fn onboarding_text_button(
        &self,
        key: &str,
        label: &str,
        icon: IconName,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let hover = self.hover_value(key);
        let key = key.to_string();
        h_flex()
            .id(key.clone())
            .h(px(32.))
            .px(px(12.))
            .gap(px(7.))
            .items_center()
            .rounded(px(8.))
            .cursor_pointer()
            .text_size(px(12.))
            .text_color(p.text_secondary)
            .bg(alpha_mul(p.subtle, hover))
            .child(icon_el(icon, 14., p.text_secondary))
            .child(label.to_string())
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(&key, if *h { 1. } else { 0. });
                cx.notify();
            }))
    }

    /// 切换模式顶部的「返回」按钮：关闭引导页回到主界面（首次建库不出现）。
    fn onboarding_back_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = self.palette;
        let hover = self.hover_value("onb:back");
        h_flex()
            .id("onb:back")
            .h(px(30.))
            .px(px(11.))
            .gap(px(6.))
            .items_center()
            .rounded(px(8.))
            .bg(mix(p.canvas, p.hover, hover))
            .border_1()
            .border_color(p.border)
            .cursor_pointer()
            .text_size(px(12.5))
            .text_color(p.text_secondary)
            .child(icon_el(IconName::ArrowLeft, 14., p.text_secondary))
            .child("返回")
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("onb:back", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.close_welcome();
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
        let can_cancel = self.welcome.as_ref().is_some_and(|w| w.can_cancel);
        let current = self.lib.as_ref().map(|l| (l.name.clone(), l.root.clone()));
        let current_name = current.as_ref().map(|(name, _)| name.clone());
        let current_root = current.as_ref().map(|(_, root)| root.as_path());
        let (heading_tag, heading_title) = onboarding_heading(can_cancel);
        let recent: Vec<String> = self.settings.recent.clone();

        let mut header = v_flex()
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
                    .child(heading_tag),
            )
            .child(
                div()
                    .text_size(px(24.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .line_height(relative(1.3))
                    .text_color(p.text)
                    .child(heading_title),
            );

        if can_cancel {
            if let Some(name) = &current_name {
                header = header.child(
                    h_flex()
                        .h(px(24.))
                        .px(px(10.))
                        .gap(px(6.))
                        .items_center()
                        .rounded(px(12.))
                        .bg(p.subtle)
                        .child(icon_el(IconName::Folder, 13., p.text_secondary))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(p.text_secondary)
                                .child(format!("当前 · {name}")),
                        ),
                );
            }
        }

        header = header.child(
            div()
                .max_w(px(440.))
                .text_size(px(13.5))
                .line_height(relative(1.6))
                .text_color(p.text_secondary)
                .child(if can_cancel {
                    "选择另一个文件夹作为储存库，或新建一个；当前库会原样保留在你的磁盘上。"
                } else {
                    "每一篇剪藏、离线网页快照、划词批注和图片素材，都会以清晰可读的普通文件留在你自己的硬盘里。"
                }),
        );

        let mut main = v_flex().w_full().max_w(px(440.)).gap(px(22.)).child(header);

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
            let mut buttons = v_flex()
                .w_full()
                .items_center()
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
                );
            if can_cancel {
                buttons = buttons.child(
                    self.onboarding_text_button(
                        "onb:rescan",
                        "重新扫描当前库",
                        IconName::RotateCcw,
                        cx,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.close_welcome();
                        this.show_notice("正在重新扫描图库…".into());
                        this.bg.send(Job::Rescan);
                        cx.notify();
                    })),
                );
            }
            main = main.child(buttons);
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
                let is_current = is_current_library(r, current_root);
                let name = Path::new(r)
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| r.clone());
                let key2 = key.clone();
                let path = r.clone();
                let mut row = h_flex()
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
                    );
                if is_current {
                    row = row.child(
                        div()
                            .h(px(16.))
                            .px(px(7.))
                            .rounded(px(8.))
                            .flex()
                            .items_center()
                            .bg(p.accent_soft)
                            .text_size(px(9.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.accent)
                            .child("当前"),
                    );
                }
                list = list.child(
                    row.on_hover(cx.listener(move |this, h: &bool, _, cx| {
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
            .gap(px(16.))
            .child(
                v_flex()
                    .flex_1()
                    .w_full()
                    .min_h(px(0.))
                    .items_center()
                    .justify_center()
                    .child(main),
            )
            .child(footnote)
    }

    /// 建库引导：整窗左右对开满幅出血页（首次建库与切换库共用）。
    pub(crate) fn render_first_run_onboarding(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let prog = self
            .welcome
            .as_ref()
            .map(|w| w.anim.value.clamp(0.0, 1.0))
            .unwrap_or(1.0);
        let can_cancel = self
            .welcome
            .as_ref()
            .map(|w| w.can_cancel)
            .unwrap_or(false);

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

        let mut root = div()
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
            .child(drag);

        if can_cancel {
            // 返回按钮绘制在拖拽区之上，右侧再避让窗口控制三键。
            let right = if cfg!(target_os = "macos") {
                46.0
            } else {
                crate::WINDOW_CONTROLS_W + 14.0
            };
            root = root.child(
                div()
                    .absolute()
                    .top(px(11.))
                    .right(px(right))
                    .child(self.onboarding_back_button(cx)),
            );
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use super::{
        is_current_library, onboarding_can_dismiss, onboarding_heading, HERO_DARK_WEBP,
        HERO_LIGHT_WEBP,
    };
    use std::path::Path;

    #[test]
    fn first_run_mode_cannot_be_dismissed() {
        // 首次建库必须留在引导页：Esc / 返回都不应生效。
        assert!(!onboarding_can_dismiss(false));
        let (tag, title) = onboarding_heading(false);
        assert_eq!(tag, "首次使用 · 选择储存位置");
        assert_eq!(title, "选一个文件夹，\n建立你的灵感储存库");
    }

    #[test]
    fn switch_mode_is_dismissable_with_switch_copy() {
        // 应用内换库：Esc / 返回关闭回主界面，文案切换为换库语义。
        assert!(onboarding_can_dismiss(true));
        let (tag, title) = onboarding_heading(true);
        assert_eq!(tag, "切换或新建储存库");
        assert_eq!(title, "切换储存库");
    }

    #[test]
    fn current_library_badge_matches_same_recent_path() {
        let root = Path::new("C:/libs/main");
        assert!(is_current_library("C:/libs/main", Some(root)));
        assert!(!is_current_library("C:/libs/other", Some(root)));
        assert!(!is_current_library("C:/libs/main", None));
    }

    #[test]
    fn bundled_hero_assets_are_valid_webp() {
        for bytes in [HERO_LIGHT_WEBP, HERO_DARK_WEBP] {
            let img = image::load_from_memory_with_format(bytes, image::ImageFormat::WebP)
                .expect("内嵌引导页主视觉必须是可解码 WebP");
            // 定稿版「灵感词句成山」1520×1720：浅/深共用同一画幅，随窗口等比裁切。
            assert_eq!(img.width(), 1520);
            assert_eq!(img.height(), 1720);
        }
    }
}
