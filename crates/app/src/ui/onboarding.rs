//! 建库引导层（悬浮小卡片）。
//!
//! 首次建库（`welcome.can_cancel == false`）与软件内主动切换/新建库（`can_cancel == true`）
//! 统一使用本层：背景露出应用空壳 + 压暗蒙层，居中一张约 440 宽的小卡片。
//! 卡片内是标题、一句说明与建库操作区（新建 / 打开 / 最近打开 / 加载与错误态）；
//! 切换模式额外提供「返回」、当前库徽章与「重新扫描当前库」。
//! 首次建库必须留在引导层（不可 Esc）；切换库可 Esc / 点蒙层关闭。

use crate::bg::Job;
use crate::palette::{alpha_mul, mix};
use crate::ui::settings_modal::{
    button_shell, group_surface, SettingsButtonKind, SettingsStyle,
};
use crate::ui::widgets::icon_el;
use crate::AppView;
use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::path::Path;

/// 卡片宽度（冻结值）：够放下最近库路径，又明显小于常规窗口。
pub(crate) const WELCOME_CARD_W: f32 = 440.0;
/// 卡片圆角（冻结值）：与设置/导出等新弹窗统一的 14px 克制圆角。
pub(crate) const WELCOME_CARD_RADIUS: f32 = 14.0;
/// 欢迎卡顶部固定锚点上限（逻辑像素）：切换内容时卡片顶部绝不上下跳动。
const WELCOME_CARD_TOP_ANCHOR: f32 = 56.0;
/// 默认（及安全兜底）的储存库文件夹名：文稿/Fullfold、桌面/Fullfold…
pub(crate) const DEFAULT_LIBRARY_FOLDER: &str = "Fullfold";

/// 切换模式（应用内主动换库）才允许 Esc / 点蒙层关闭；首次建库必须留在引导层。
pub(crate) fn onboarding_can_dismiss(can_cancel: bool) -> bool {
    can_cancel
}

/// 两种模式的标签与主标题：首次建库是建档引导，切换模式只做换库。
pub(crate) fn onboarding_heading(can_cancel: bool) -> (&'static str, &'static str) {
    if can_cancel {
        (crate::i18n::t("切换或新建储存库"), crate::i18n::t("切换储存库"))
    } else {
        (
            crate::i18n::t("首次使用 · 选择储存位置"),
            crate::i18n::t("一键开始，或自选位置\n建立你的储存库（内含剪藏与图库）"),
        )
    }
}

/// 「新建储存库」选中的文件夹 → 真正写入的落点：
/// 桌面 / 下载 / 文稿 / 主目录或任意非空文件夹自动下钻 `Fullfold` 子文件夹，
/// 绝不原地往这些目录写 `.fullfold/` 并全盘扫描。
pub(crate) fn resolve_new_library_target(selected: &Path, dir_non_empty: bool) -> std::path::PathBuf {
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

/// 欢迎卡顶部锚点：常规窗口固定，小窗口时向下自适应，内容切换不上下跳动。
pub(crate) fn welcome_card_top(viewport_h: f32) -> f32 {
    WELCOME_CARD_TOP_ANCHOR
        .min(((viewport_h - 280.0).max(32.0)) * 0.5)
        .max(12.0)
}

/// 悬浮卡片矩形（逻辑像素，顶左原点）：顶部固定锚点 + 水平居中，高度只向下延伸并受视口安全边距约束。
pub(crate) fn welcome_card_rect(viewport_w: f32, viewport_h: f32) -> (f32, f32, f32, f32) {
    let w = WELCOME_CARD_W.min((viewport_w - 32.0).max(280.0));
    let y = welcome_card_top(viewport_h);
    let h = (viewport_h - y - 16.0).max(200.0);
    let x = ((viewport_w - w) / 2.0).max(0.0);
    (x, y, w, h)
}

impl AppView {
    /// 打开文件夹选择器。`new_library` 为 true 时走防毁盘的安全落点逻辑。
    fn onboarding_open_picker(
        &mut self,
        title: &'static str,
        new_library: bool,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let Some(path) = crate::pick::folder(title).await else {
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
                    w.busy = true;
                    w.error = None;
                }
                this.bg.send(Job::Open { path });
                cx.notify();
            });
        })
        .detach();
    }

    /// 一键默认位置：文稿/Fullfold。无需选目录即可开始，随时可以换地方。
    fn onboarding_default_location(&mut self, cx: &mut Context<Self>) {
        if self.welcome.as_ref().is_some_and(|w| w.busy) {
            return;
        }
        let Some(root) = crate::platform::caps::default_library_root() else {
            if let Some(w) = &mut self.welcome {
                w.error = Some(
                    crate::i18n::t("没能定位到「文稿」文件夹，请点「自定义位置」手动选择一个文件夹").into(),
                );
            }
            cx.notify();
            return;
        };
        if let Some(w) = &mut self.welcome {
            w.busy = true;
            w.error = None;
        }
        self.bg.send(Job::Open { path: root });
        cx.notify();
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

    fn onboarding_action_button(
        &self,
        key: &str,
        label: &str,
        icon: IconName,
        primary: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let s = SettingsStyle::for_palette(self.palette.is_dark);
        let hover = self.hover_value(key);
        let kind = if primary {
            SettingsButtonKind::Primary
        } else {
            SettingsButtonKind::Secondary
        };
        let fg = match kind {
            SettingsButtonKind::Primary => s.ink_fg,
            _ => crate::palette::mix(s.text, s.text_strong, hover),
        };
        let key = key.to_string();
        button_shell(&s, &key, kind, hover, true)
            .w_full()
            .h(px(32.))
            .gap(px(8.))
            .text_size(px(13.))
            .cursor_pointer()
            .child(icon_el(icon, 15., fg))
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

    /// 切换模式卡片头部的「返回」：关闭引导层回到主界面（首次建库不出现）。
    fn onboarding_back_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let s = SettingsStyle::for_palette(self.palette.is_dark);
        let hover = self.hover_value("onb:back");
        let fg = crate::palette::mix(s.text2, s.text_strong, hover);
        button_shell(&s, "onb:back", SettingsButtonKind::Secondary, hover, true)
            .h(px(26.))
            .px(px(9.))
            .gap(px(5.))
            .text_size(px(11.5))
            .child(icon_el(IconName::ArrowLeft, 12., fg))
            .child(crate::i18n::t("返回"))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("onb:back", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.close_welcome();
                cx.notify();
            }))
    }

    /// 卡片内的建库操作区。
    fn render_onboarding_actions(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let s = SettingsStyle::for_palette(p.is_dark);
        let (busy, error) = match self.welcome.as_ref() {
            Some(w) => (w.busy, w.error.clone()),
            None => (false, None),
        };
        let can_cancel = self.welcome.as_ref().is_some_and(|w| w.can_cancel);
        let current = self.lib.as_ref().map(|l| (l.name.clone(), l.root.clone()));
        let current_name = current.as_ref().map(|(name, _)| name.clone());
        let current_root = current.as_ref().map(|(_, root)| root.as_path());
        let recent: Vec<String> = self.settings.recent.clone();

        let mut main = v_flex().w_full().gap(px(18.));

        if busy {
            main = main.child(
                h_flex()
                    .w_full()
                    .gap(px(8.))
                    .items_center()
                    .text_size(px(13.))
                    .text_color(s.text2)
                    .child(icon_el(IconName::LoaderCircle, 15., s.text2))
                    .child(crate::i18n::t("正在打开储存库…（大库首次建索引需要几秒）")),
            );
        } else {
            let default_path = crate::platform::caps::default_library_root()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| crate::i18n::tf("文稿/{DEFAULT_LIBRARY_FOLDER}", &[("DEFAULT_LIBRARY_FOLDER", format!("{}", DEFAULT_LIBRARY_FOLDER))]));
            let mut buttons = v_flex()
                .w_full()
                .items_center()
                .gap(px(10.))
                .child(
                    v_flex()
                        .w_full()
                        .gap(px(5.))
                        .child(
                            self.onboarding_action_button(
                                "onb:default",
                                crate::i18n::t("一键使用默认位置开始"),
                                IconName::FolderPlus,
                                true,
                                cx,
                            )
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.onboarding_default_location(cx);
                            })),
                        )
                        .child(
                            div()
                                .w_full()
                                .text_size(px(10.5))
                                .text_color(s.text3)
                                .text_center()
                                .child(crate::i18n::tf("将建在：{default_path}", &[("default_path", format!("{}", default_path))])),
                        ),
                )
                .child(
                    v_flex()
                        .w_full()
                        .gap(px(8.))
                        .child(
                            self.onboarding_action_button(
                                "onb:new-custom",
                                crate::i18n::t("自定义位置…"),
                                IconName::FolderOpen,
                                false,
                                cx,
                            )
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.onboarding_open_picker(crate::i18n::t("选择新储存库文件夹"), true, cx);
                            })),
                        )
                        .child(
                            self.onboarding_action_button(
                                "onb:open",
                                crate::i18n::t("打开已有储存库…"),
                                IconName::FolderOpen,
                                false,
                                cx,
                            )
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.onboarding_open_picker(crate::i18n::t("选择已有储存库文件夹"), false, cx);
                            })),
                        ),
                );
            if can_cancel {
                buttons = buttons.child(
                    self.onboarding_text_button(
                        "onb:rescan",
                        crate::i18n::t("重新扫描当前储存库"),
                        IconName::RotateCcw,
                        cx,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.close_welcome();
                        this.show_notice(crate::i18n::t("正在重新扫描储存库…").into());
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
                    .text_color(s.danger)
                    .child(err),
            );
        }

        if !recent.is_empty() {
            let mut list = v_flex()
                .id("onb:recent-list")
                .w_full()
                .gap(px(2.))
                .max_h(px(124.))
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
                    .h(px(38.))
                    .px(px(10.))
                    .gap(px(9.))
                    .items_center()
                    .rounded(px(8.))
                    .bg(alpha_mul(s.hover, hover))
                    .cursor_pointer()
                    .child(icon_el(IconName::Folder, 14., s.text3))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(1.))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(s.text_strong)
                                    .text_ellipsis()
                                    .child(name),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(s.text3)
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
                            .bg(s.group_bg)
                            .text_size(px(9.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.text2)
                            .child(crate::i18n::t("当前")),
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
                            .text_color(s.text3)
                            .child(crate::i18n::t("最近打开过的储存库")),
                    )
                    .child(group_surface(&s).p(px(4.)).child(list)),
            );
        }

        main = main.child(
            div()
                .w_full()
                .pt(px(2.))
                .text_size(px(11.5))
                .text_color(s.text3)
                .child(crate::i18n::t("随时可在主界面左下角切换或新建多个储存库 · 随时可导出或整体带走")),
        );

        let mut header = v_flex().w_full().items_start().gap(px(10.)).child(
            h_flex()
                .w_full()
                .justify_between()
                .items_center()
                .child(
                    div()
                        .h(px(22.))
                        .px(px(9.))
                        .rounded(px(11.))
                        .flex()
                        .items_center()
                        .bg(s.group_bg)
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(s.text2)
                        .child(onboarding_heading(can_cancel).0),
                )
                .when(can_cancel, |row| row.child(self.onboarding_back_button(cx))),
        );

        if can_cancel {
            if let Some(name) = &current_name {
                header = header.child(
                    h_flex()
                        .h(px(22.))
                        .px(px(9.))
                        .gap(px(6.))
                        .items_center()
                        .rounded(px(11.))
                        .bg(s.group_bg)
                        .child(icon_el(IconName::Folder, 12., s.text2))
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(s.text2)
                                .child(crate::i18n::tf("当前 · {name}", &[("name", format!("{}", name))])),
                        ),
                );
            }
        }

        header = header
            .child(
                div()
                    .text_size(px(20.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .line_height(relative(1.3))
                    .text_color(s.text_strong)
                    .child(onboarding_heading(can_cancel).1),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .line_height(relative(1.6))
                    .text_color(s.text2)
                    .child(if can_cancel {
                        crate::i18n::t("选择另一个文件夹作为储存库，或新建一个；当前储存库会原样保留在你的磁盘上。")
                    } else {
                        crate::i18n::t("所有图片和文章都以普通文件保存在本地电脑，随时可复制、备份或带走，不绑定云账号。")
                    }),
            );

        v_flex().w_full().gap(px(18.)).child(header).child(main)
    }

    /// 建库引导：背景空壳 + 压暗蒙层 + 居中悬浮卡片（首次建库与切换库共用）。
    pub(crate) fn render_first_run_onboarding(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let s = SettingsStyle::for_palette(p.is_dark);
        let vp_w = self.viewport_w;
        let vp_h = self.viewport_h;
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

        let actions = self.render_onboarding_actions(cx);
        let (_, card_top, card_w, card_max_h) = welcome_card_rect(vp_w, vp_h);

        let card = v_flex()
            .id("welcome-card")
            .w(px(card_w))
            .max_h(px(card_max_h))
            .p(px(24.))
            .rounded(px(WELCOME_CARD_RADIUS))
            .bg(s.modal_bg)
            .shadow(s.dialog_shadow.clone())
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .opacity(prog)
            .mt(px(8.0 * (1.0 - prog)))
            .child(
                v_flex()
                    .w_full()
                    .max_h(px((card_max_h - 48.0).max(160.0)))
                    .overflow_y_scrollbar()
                    .id("welcome-body")
                    .child(actions),
            );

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
        let scrim_alpha =
            crate::ui::shared::modal_shell::scrim_alpha(p.is_dark) * prog;
        // 顶部固定锚点：新建 / 导入 / 已有库内容切换时卡片顶部保持不动，只向下延伸或内部滚动。
        let mut root = div()
            .absolute()
            .inset_0()
            .size_full()
            .bg(hsla(0., 0., 0., scrim_alpha))
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .child(
                crate::ui::shared::modal_shell::top_centered(card_top).child(card),
            )
            .child(drag);
        if can_cancel {
            // 点蒙层空白处取消；卡片自身 occlude 并拦截按下事件，不误关。
            root = root.on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.close_welcome();
                    cx.notify();
                }),
            );
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use super::{
        is_current_library, onboarding_can_dismiss, onboarding_heading, resolve_new_library_target,
        welcome_card_rect, welcome_card_top, DEFAULT_LIBRARY_FOLDER, WELCOME_CARD_RADIUS,
        WELCOME_CARD_W,
    };
    use std::path::Path;

    #[test]
    fn first_run_mode_cannot_be_dismissed() {
        // 首次建库必须留在引导页：Esc / 返回都不应生效。
        assert!(!onboarding_can_dismiss(false));
        let (tag, title) = onboarding_heading(false);
        assert_eq!(tag, "首次使用 · 选择储存位置");
        assert!(title.contains("一键开始"), "{title}");
        assert!(title.contains("储存库（内含剪藏与图库）"), "{title}");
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
    fn risky_folders_get_fullfold_subfolder() {
        // 桌面/下载/文稿/主目录（按真实平台能力判定）与非空文件夹都下钻 Fullfold。
        let home = crate::platform::caps::home_dir().expect("测试机应能解析主目录");
        for dir in [
            home.clone(),
            home.join("Desktop"),
            home.join("Downloads"),
            home.join("Documents"),
        ] {
            let target = resolve_new_library_target(&dir, false);
            assert_eq!(
                target,
                dir.join(DEFAULT_LIBRARY_FOLDER),
                "特殊目录不允许原地建库：{}",
                dir.display()
            );
        }
        let ordinary = std::env::temp_dir().join("fullfold-onboarding-empty-check");
        assert_eq!(resolve_new_library_target(&ordinary, false), ordinary);
        assert_eq!(
            resolve_new_library_target(&ordinary, true),
            ordinary.join(DEFAULT_LIBRARY_FOLDER),
            "非空目录必须下钻安全子文件夹"
        );
    }

    #[test]
    fn current_library_badge_matches_same_recent_path() {
        let root = Path::new("C:/libs/main");
        assert!(is_current_library("C:/libs/main", Some(root)));
        assert!(!is_current_library("C:/libs/other", Some(root)));
        assert!(!is_current_library("C:/libs/main", None));
    }

    #[test]
    fn welcome_card_is_top_anchored_440_wide_and_rounded_14() {
        // 冻结规格：悬浮小卡片约 440 宽、圆角 14；顶部固定锚点、水平居中，内容切换不上下跳动。
        assert_eq!(WELCOME_CARD_W, 440.0);
        assert_eq!(WELCOME_CARD_RADIUS, 14.0);
        let (x, y, w, h) = welcome_card_rect(1360.0, 861.0);
        assert_eq!(w, 440.0, "常规窗口下卡片取冻结宽度");
        assert!((x * 2.0 + w - 1360.0).abs() < 0.01, "卡片水平居中");
        assert_eq!(y, welcome_card_top(861.0), "卡片顶部固定在锚点");
        assert!(y + h <= 861.0, "卡片高度不超出视口");
        // 小窗口收窄到视口内，矩形始终合法。
        let (x, y, w, h) = welcome_card_rect(420.0, 320.0);
        assert!(w <= 420.0 && h <= 320.0);
        assert!(x >= 0.0 && y >= 0.0 && x + w <= 420.01 && y + h <= 320.01);
    }

    #[test]
    fn legacy_split_view_hero_layout_is_gone() {
        // 旧版欢迎层是 56% 左分栏 + 巨幅 hero 图；现在卡片宽度必须是冻结的 440，
        // 而不是随视口 56% 伸缩——这条断言在旧实现（hero 分栏仍存在）下不可能成立。
        let (_, _, w, _) = welcome_card_rect(2000.0, 1000.0);
        assert_eq!(w, 440.0, "欢迎层不再是整窗左右分栏");
    }
}
