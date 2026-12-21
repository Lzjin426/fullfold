//! 「切换资料库」视图（对齐 v9 主稿场景 54 `.libCore` 的库卡列表）。
//!
//! 每个资料库一张独立卡片：真实缓存缩略图叠卡（最多 2 张，空库用蓝色文件夹图标）、
//! 名称 + 语义路径（文稿 / Fullfold 等，不显示截断长绝对路径）、当前库蓝胶囊「✓ 当前」
//! 或右侧 chevron。底栏左「打开其他资料库…」、右「+ 新建资料库」；「重新扫描当前资料库」
//! 收进当前库卡右键操作（设置 → 存储 仍保留键盘入口）。

use crate::AppView;
use crate::bg::Job;
use crate::palette::{RADIUS_CARD, alpha_mul, mix};
use crate::ui::metrics::{SPACE_8, TEXT_BODY, TEXT_CAPTION};
use crate::ui::onboarding::is_current_library;
use crate::ui::onboarding_new::concise_place_label_for;
use crate::ui::settings_modal::{SettingsButtonKind, SettingsStyle, button_shell, group_surface};
use crate::ui::widgets::{TipPlacement, asset_img, icon_el, with_icon_tip};
use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// 切换资料库视图的界面临时状态（封面缩略图缓存 + 当前库右键菜单）。
#[derive(Default)]
pub struct SwitchUiState {
    /// `None` 尚未读取；`Some` 为各库已缓存缩略图（最多 2 张，只读）。
    pub covers: Option<HashMap<String, Vec<PathBuf>>>,
    /// 当前库右键操作菜单（「重新扫描当前资料库」）是否展开。
    pub menu_open: bool,
}

/// 资料库卡片的第二行语义路径：`文稿 / Fullfold`、`桌面 / 设计资料` 等（按当前界面语言）。
/// 未知父目录取父目录名（可读、不截断长路径）；根目录只剩文件夹名。
pub(crate) fn semantic_library_path(root: &Path) -> String {
    semantic_library_path_for(root, crate::i18n::lang())
}

/// 指定界面语言的语义路径：常见目录用对应语言标签（如 `Documents / Fullfold`），
/// 未知父目录保持父目录名。
pub(crate) fn semantic_library_path_for(root: &Path, lang: crate::i18n::Lang) -> String {
    let folder = root
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .filter(|n| !n.is_empty());
    match (root.parent(), folder) {
        (Some(parent), Some(folder)) if !parent.as_os_str().is_empty() => {
            let place = concise_place_label_for(parent, lang);
            if place.is_empty() || place == folder {
                folder
            } else {
                format!("{place} / {folder}")
            }
        }
        (_, Some(folder)) => folder,
        _ => crate::i18n::translate_for(lang, "位置").to_string(),
    }
}

impl AppView {
    /// 首次打开切换视图时后台读取各库已缓存的缩略图（只读、不生成、不阻塞首帧）。
    fn ensure_switch_covers(
        &mut self,
        recent: &[String],
        cx: &mut Context<Self>,
    ) -> HashMap<String, Vec<PathBuf>> {
        if let Some(covers) = self.onboarding_switch.covers.clone() {
            return covers;
        }
        self.onboarding_switch.covers = Some(HashMap::new());
        let roots: Vec<String> = recent.to_vec();
        cx.spawn(async move |this, cx| {
            let scan = cx.background_executor().spawn(async move {
                roots
                    .into_iter()
                    .map(|root| {
                        let thumbs = crate::platform::caps::cached_library_thumb_samples(
                            Path::new(&root),
                            2,
                        );
                        (root, thumbs)
                    })
                    .collect::<HashMap<_, _>>()
            });
            let covers = scan.await;
            let _ = this.update(cx, |this, cx| {
                this.onboarding_switch.covers = Some(covers);
                cx.notify();
            });
        })
        .detach();
        HashMap::new()
    }

    /// 库卡封面：最多 2 张真实缓存缩略图叠卡（白边圆角），无缩略图时显示蓝色文件夹图标。
    fn library_cover(&self, thumbs: &[PathBuf]) -> Div {
        let mut cover = div().relative().w(px(45.)).h(px(39.)).flex_shrink_0();
        if thumbs.is_empty() {
            return cover.flex().items_center().justify_center().child(icon_el(
                IconName::Folder,
                29.,
                self.palette.accent,
            ));
        }
        let slots = [(0.0_f32, 1.0_f32), (14.0, 4.0)];
        for (ix, path) in thumbs.iter().take(2).enumerate() {
            let (left, top) = slots[ix];
            cover = cover.child(
                asset_img(path)
                    .absolute()
                    .left(px(left))
                    .top(px(top))
                    .w(px(31.))
                    .h(px(34.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(white())
                    .shadow(crate::ui::widgets::card_shadow(self.palette.is_dark))
                    .object_fit(ObjectFit::Cover)
                    .image_cache(&self.library.image_cache),
            );
        }
        cover
    }

    fn library_card(
        &self,
        s: &SettingsStyle,
        key: &str,
        raw: &str,
        thumbs: &[PathBuf],
        is_current: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let hover = self.hover_value(key);
        let name = Path::new(raw)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| raw.to_string());
        let sub = semantic_library_path(Path::new(raw));
        let card_bg = mix(s.group_bg, s.text_strong, 0.04 * hover);
        let key_hover = key.to_string();
        let key_tip = key.to_string();
        let path = raw.to_string();

        let mut card = h_flex()
            .id(key.to_string())
            .relative()
            .w_full()
            .min_h(px(63.))
            .flex_shrink_0()
            .px(px(13.))
            .py(px(9.))
            .gap(px(12.))
            .items_center()
            .rounded(px(RADIUS_CARD))
            .bg(card_bg)
            .border_1()
            .border_color(p.border)
            .cursor_pointer()
            .child(self.library_cover(thumbs))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(TEXT_BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .line_height(relative(1.45))
                            .text_color(s.text_strong)
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(name),
                    )
                    .child(
                        div()
                            .text_size(px(TEXT_CAPTION))
                            .line_height(relative(1.45))
                            .text_color(mix(s.text3, s.text_strong, 0.14))
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(sub),
                    ),
            );
        if is_current {
            card = card.child(
                h_flex()
                    .h(px(21.))
                    .px(px(7.))
                    .gap(px(3.))
                    .rounded_full()
                    .flex_shrink_0()
                    .items_center()
                    .bg(alpha_mul(p.accent, 0.10))
                    .text_size(px(11.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.accent)
                    .child(icon_el(IconName::Check, 11., p.accent))
                    .child(crate::i18n::t("当前")),
            );
        } else {
            card = card.child(icon_el(
                IconName::ChevronRight,
                13.,
                alpha_mul(s.text3, 0.7 + 0.3 * hover),
            ));
        }
        let card = card
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(&key_hover, if *h { 1. } else { 0. });
                if *h {
                    this.tip_enter("welcome", &key_hover);
                } else {
                    this.tip_leave("welcome", &key_hover);
                }
                cx.notify();
            }))
            // 当前库右键：展开/收起「重新扫描当前资料库」操作菜单。
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    if is_current {
                        this.onboarding_switch.menu_open = !this.onboarding_switch.menu_open;
                        cx.notify();
                    }
                }),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if is_current {
                    if this.onboarding_switch.menu_open {
                        this.onboarding_switch.menu_open = false;
                        cx.notify();
                        return;
                    }
                    this.close_welcome();
                    cx.notify();
                } else {
                    this.onboarding_open_path(path.clone(), cx);
                }
            }));
        with_icon_tip(
            card,
            &p,
            self.active_tip(),
            key,
            TipPlacement::BelowLeft,
            raw,
            None,
        )
        .into_any_element()
    }

    /// 渲染「切换资料库」库卡列表 + 右键重扫菜单 + 底部动作栏。
    pub(super) fn render_library_switch_list(
        &mut self,
        s: &SettingsStyle,
        recent: &[String],
        can_cancel: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let current_root = self.lib.as_ref().map(|l| l.root.clone());
        let covers = self.ensure_switch_covers(recent, cx);
        let menu_open = self.onboarding_switch.menu_open;

        let mut col = v_flex().w_full().gap(px(10.));
        if !recent.is_empty() {
            let mut list = v_flex()
                .id("onb:recent-list")
                .w_full()
                .gap(px(SPACE_8))
                .max_h(px(320.))
                .overflow_y_scrollbar();
            for (i, raw) in recent.iter().enumerate() {
                let key = format!("onb:recent:{i}");
                let is_current = is_current_library(raw, current_root.as_deref());
                let thumbs = covers.get(raw).map(Vec::as_slice).unwrap_or(&[]);
                let card = self.library_card(s, &key, raw, thumbs, is_current, cx);
                list = list.child(card);
            }
            col = col.child(list);
        }
        if menu_open {
            let hover = self.hover_value("onb:rescan");
            let rescan = h_flex()
                .id("onb:rescan")
                .w_full()
                .h(px(30.))
                .px(px(8.))
                .gap(px(8.))
                .rounded(px(7.))
                .items_center()
                .cursor_pointer()
                .bg(alpha_mul(s.hover, hover))
                .child(icon_el(IconName::RotateCcw, 13., s.text2))
                .child(
                    div()
                        .flex_1()
                        .text_size(px(12.5))
                        .text_color(s.text)
                        .child(crate::i18n::t("重新扫描当前资料库")),
                )
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("onb:rescan", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.onboarding_switch.menu_open = false;
                    this.close_welcome();
                    this.show_notice(crate::i18n::t("正在重新扫描资料库…").into());
                    this.bg.send(Job::Rescan);
                    cx.notify();
                }));
            col = col.child(group_surface(s).p(px(4.)).child(rescan));
        }

        let open_btn = self
            .onboarding_text_button(
                "onb:open",
                crate::i18n::t("打开其他资料库…"),
                IconName::FolderOpen,
                cx,
            )
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.onboarding_open_picker(
                    crate::i18n::t("选择已有资料库文件夹"),
                    false,
                    window,
                    cx,
                );
            }));
        let new_btn = button_shell(
            s,
            "onb:to-new",
            SettingsButtonKind::Secondary,
            self.hover_value("onb:to-new"),
            true,
        )
        .h(px(30.))
        .px(px(11.))
        .gap(px(5.))
        .text_size(px(12.5))
        .text_color(s.text_strong)
        .cursor_pointer()
        .child(icon_el(IconName::Plus, 13.5, s.text_strong))
        .child(crate::i18n::t("新建资料库"))
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("onb:to-new", if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            if let Some(w) = &mut this.welcome {
                w.mode_new = true;
                w.error = None;
                w.place_menu_open = false;
                w.name_dirty = false;
                w.show_full_path = false;
            }
            this.onboarding_switch.menu_open = false;
            cx.notify();
        }));
        let _ = can_cancel;
        col.child(
            h_flex()
                .w_full()
                .pt(px(2.))
                .justify_between()
                .items_center()
                .gap(px(8.))
                .child(open_btn)
                .child(new_btn),
        )
    }
}
