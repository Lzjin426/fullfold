//! 「新建资料库」表单（对齐第九版主稿场景 53 `#sheet .libCore`）。
//!
//! 名称与位置在同一分组卡内展示，默认名称为 `Fullfold`、默认位置为「文稿」（与既有
//! `default_library_root()` 落点完全一致）；创建前默认简显路径，悬停气泡或点击提示行
//! 可查看完整目标路径。完全复用既有 `Job::Open` 与 `attach_library`（含首次建库后浏览器引导）。

use super::onboarding::DEFAULT_LIBRARY_FOLDER;
use crate::AppView;
use crate::palette::{RADIUS_CONTROL, alpha_mul};
use crate::ui::metrics::{DIALOG_FORM_ROW_H, SPACE_6};
use crate::ui::settings_modal::{SettingsButtonKind, SettingsStyle, button_shell, group_surface};
use crate::ui::widgets::{TipPlacement, icon_el, with_icon_tip};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::path::{Path, PathBuf};

/// 将位于用户主目录下的路径缩写为 `~/…`，其余路径原样返回。
pub(crate) fn shorten_path_for_display(path: &Path) -> String {
    if let Some(home) = crate::platform::caps::home_dir() {
        if let Ok(rel) = path.strip_prefix(&home) {
            let s = rel.to_string_lossy().replace('\\', "/");
            return if s.is_empty() {
                "~".to_string()
            } else {
                format!("~/{s}")
            };
        }
    }
    path.display().to_string()
}

/// 位置行显示的简洁目录名（常见系统目录按当前界面语言取标签，其余取末级目录名）。
pub(crate) fn concise_place_label(dir: &Path) -> String {
    concise_place_label_for(dir, crate::i18n::lang())
}

/// 指定语言的简洁目录名：常见系统目录映射为对应语言标签，未知目录取末级目录名。
pub(crate) fn concise_place_label_for(dir: &Path, lang: crate::i18n::Lang) -> String {
    if let Some(home) = crate::platform::caps::home_dir() {
        for (folder, label) in [
            ("Documents", "文稿"),
            ("Desktop", "桌面"),
            ("Pictures", "图片"),
            ("Downloads", "下载"),
        ] {
            if dir == home.join(folder) {
                return crate::i18n::translate_for(lang, label).to_string();
            }
        }
    }
    dir.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| shorten_path_for_display(dir))
}

/// 校验新建资料库名称并返回目标目录路径（纯内存函数，渲染期绝不探测磁盘）。
pub(crate) fn validate_new_library_name(
    name: &str,
    parent: &Path,
    recent: &[String],
) -> Result<PathBuf, &'static str> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(crate::i18n::t("请输入资料库名称"));
    }
    if trimmed == "."
        || trimmed == ".."
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains(':')
    {
        return Err(crate::i18n::t("名称不能包含斜杠、反斜杠或冒号"));
    }
    let target = parent.join(trimmed);
    if recent.iter().any(|r| Path::new(r) == target) {
        return Err(crate::i18n::t("已存在同名资料库，请换个名称或位置"));
    }
    Ok(target)
}

/// 仅在显式创建时调用：先做纯内存校验，再用 `symlink_metadata` 探测磁盘落点（不跟随符号链接），
/// 复用 `caps::dir_has_entries` 阻止往既有库、普通非空目录、符号链接或同名文件写入数据。
pub(crate) fn validate_new_library_target_for_create(
    name: &str,
    parent: &Path,
    recent: &[String],
) -> Result<PathBuf, &'static str> {
    let target = validate_new_library_name(name, parent, recent)?;
    match std::fs::symlink_metadata(&target) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(target),
        Err(_) => Err(crate::i18n::t("无法检查目标位置，请换个名称或位置")),
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(crate::i18n::t("目标路径是符号链接，请换个名称或位置"));
            }
            if !meta.is_dir() {
                return Err(crate::i18n::t("已存在同名文件，请换个名称或位置"));
            }
            if std::fs::symlink_metadata(target.join(".fullfold")).is_ok() {
                return Err(crate::i18n::t("已存在同名资料库，请换个名称或位置"));
            }
            if crate::platform::caps::dir_has_entries(&target) {
                return Err(crate::i18n::t(
                    "该位置已存在同名非空文件夹，请换个名称或位置",
                ));
            }
            Ok(target)
        }
    }
}

fn preset_places() -> Vec<(&'static str, PathBuf)> {
    let Some(home) = crate::platform::caps::home_dir() else {
        return Vec::new();
    };
    vec![
        (crate::i18n::t("文稿"), home.join("Documents")),
        (crate::i18n::t("桌面"), home.join("Desktop")),
        (crate::i18n::t("图片"), home.join("Pictures")),
        (crate::i18n::t("下载"), home.join("Downloads")),
    ]
}

impl AppView {
    /// 确保「新建资料库」的名称输入框已创建并订阅变更；首次创建时自动聚焦。
    fn ensure_welcome_name_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<InputState>> {
        if let Some(existing) = self.welcome.as_ref().and_then(|w| w.name_input.clone()) {
            return Some(existing);
        }
        let initial = self
            .welcome
            .as_ref()
            .map(|w| w.name_text.clone())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_LIBRARY_FOLDER.to_string());
        let input = cx.new(|cx| {
            let mut st = InputState::new(window, cx).placeholder(crate::i18n::t("输入资料库名称"));
            st.set_value(initial.clone(), window, cx);
            st
        });
        let sub = cx.subscribe_in(&input, window, {
            let input = input.clone();
            move |this, _, ev: &InputEvent, _, cx| {
                match ev {
                    InputEvent::Change => {
                        let next = input.read(cx).value().to_string();
                        if let Some(w) = &mut this.welcome {
                            w.name_text = next;
                            w.name_dirty = true;
                            w.error = None;
                        }
                        cx.notify();
                    }
                    // 聚焦 / 失焦只触发重绘；焦点框直接读输入实体的真实焦点态。
                    InputEvent::Focus | InputEvent::Blur => cx.notify(),
                    _ => {}
                }
            }
        });
        if let Some(w) = &mut self.welcome {
            w.name_text = initial;
            w.name_input = Some(input.clone());
            w.name_sub = Some(sub);
        }
        let fh = input.read(cx).focus_handle(cx);
        fh.focus(window, cx);
        Some(input)
    }

    /// 打开系统文件夹选择器以指定新建资料库的父目录。
    fn onboarding_pick_parent_dir(&mut self, window: &Window, cx: &mut Context<Self>) {
        let picker = crate::pick::library_folder(window, crate::i18n::t("选择资料库存放位置"));
        cx.spawn(async move |this, cx| {
            let Some(path) = picker.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if let Some(w) = &mut this.welcome {
                    w.parent_dir = Some(path);
                    w.place_menu_open = false;
                    w.error = None;
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 校验并提交新建资料库（走既有 `Job::Open`，首次建库完成后触发浏览器扩展引导）。
    pub(crate) fn onboarding_submit_new_library(&mut self, cx: &mut Context<Self>) {
        if self.welcome.as_ref().is_some_and(|w| w.busy) {
            return;
        }
        let Some(parent) = self
            .welcome
            .as_ref()
            .and_then(|w| w.parent_dir.clone())
            .or_else(crate::platform::caps::documents_dir)
        else {
            if let Some(w) = &mut self.welcome {
                w.error = Some(crate::i18n::t("请先选择保存位置").to_string());
            }
            cx.notify();
            return;
        };
        let raw_name = self
            .welcome
            .as_ref()
            .and_then(|w| {
                w.name_input
                    .as_ref()
                    .map(|i| i.read(cx).value().to_string())
            })
            .or_else(|| self.welcome.as_ref().map(|w| w.name_text.clone()))
            .unwrap_or_else(|| DEFAULT_LIBRARY_FOLDER.to_string());
        if validate_new_library_name(&raw_name, &parent, &self.settings.recent).is_err() {
            if let Some(w) = &mut self.welcome {
                w.name_text = raw_name;
                w.name_dirty = true;
                w.error = None;
            }
            cx.notify();
            return;
        }
        match validate_new_library_target_for_create(&raw_name, &parent, &self.settings.recent) {
            Err(msg) => {
                if let Some(w) = &mut self.welcome {
                    w.name_text = raw_name;
                    w.error = Some(msg.to_string());
                }
                cx.notify();
            }
            Ok(target) => {
                if self.pending_cloud_join.is_some() {
                    self.pending_cloud_join_root = Some(target.clone());
                }
                if let Some(w) = &mut self.welcome {
                    w.created_new = true;
                    w.place_menu_open = false;
                }
                let _ = self.request_library_switch(target, cx);
            }
        }
    }

    /// 渲染「新建资料库」表单主体（`.lfBox` 分组卡 + 位置菜单 + 路径预览 + 底部操作栏）。
    pub(super) fn render_onboarding_new_form(
        &mut self,
        s: &SettingsStyle,
        can_cancel: bool,
        recent: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let name_input = self.ensure_welcome_name_input(window, cx);
        let (name_text, name_dirty, parent_dir, menu_open, show_full) = self
            .welcome
            .as_ref()
            .map(|w| {
                (
                    w.name_text.clone(),
                    w.name_dirty,
                    w.parent_dir.clone(),
                    w.place_menu_open,
                    w.show_full_path,
                )
            })
            .unwrap_or_else(|| {
                (
                    DEFAULT_LIBRARY_FOLDER.to_string(),
                    false,
                    None,
                    false,
                    false,
                )
            });
        let name_focused = name_input
            .as_ref()
            .is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(window));

        let effective_parent = parent_dir.or_else(crate::platform::caps::documents_dir);
        let place_label = effective_parent
            .as_deref()
            .map(concise_place_label)
            .unwrap_or_else(|| crate::i18n::t("请先选择保存位置").to_string());

        let name_field: AnyElement = match &name_input {
            Some(input) => {
                let input_for_key = input.clone();
                h_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .h(px(31.))
                    .px(px(SPACE_6))
                    .rounded(px(RADIUS_CONTROL))
                    .border_1()
                    .border_color(if name_focused {
                        alpha_mul(p.accent, 0.58)
                    } else {
                        alpha_mul(p.accent, 0.0)
                    })
                    .bg(if name_focused {
                        s.modal_bg
                    } else {
                        alpha_mul(s.modal_bg, 0.0)
                    })
                    .gap(px(8.))
                    .items_center()
                    .when(!name_focused, |d| {
                        d.hover(|h| h.bg(alpha_mul(s.hover, 0.7)))
                    })
                    .capture_key_down(cx.listener(move |this, ev: &KeyDownEvent, _, cx| {
                        let k = ev.keystroke.key.as_str();
                        let composing = input_for_key.read(cx).is_composing();
                        if !composing && matches!(k, "enter" | "return") && !ev.is_held {
                            this.onboarding_submit_new_library(cx);
                            cx.stop_propagation();
                        }
                    }))
                    .child(
                        div().flex_1().min_w(px(0.)).child(
                            Input::new(input)
                                .appearance(false)
                                .px(px(0.))
                                .text_size(px(13.)),
                        ),
                    )
                    .when(!name_focused, |d| {
                        d.child(icon_el(IconName::Pencil, 13., s.text3))
                    })
                    .into_any_element()
            }
            None => div().flex_1().into_any_element(),
        };

        let place_hover = self.hover_value("onb:place");
        let place_btn = h_flex()
            .id("onb:place")
            .flex_1()
            .min_w(px(0.))
            .h(px(31.))
            .px(px(SPACE_6))
            .rounded(px(RADIUS_CONTROL))
            .gap(px(6.))
            .items_center()
            .cursor_pointer()
            .bg(if menu_open {
                s.hover
            } else {
                alpha_mul(s.hover, place_hover)
            })
            .child(icon_el(IconName::Folder, 14., p.accent))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(px(13.))
                    .text_color(s.text_strong)
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(place_label.clone()),
            )
            .child(icon_el(IconName::ChevronDown, 13., s.text3))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("onb:place", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if let Some(w) = &mut this.welcome {
                    w.place_menu_open = !w.place_menu_open;
                }
                cx.notify();
            }));

        let form_box = group_surface(s)
            .px(px(13.))
            .child(
                h_flex()
                    .w_full()
                    .min_h(px(DIALOG_FORM_ROW_H))
                    .gap(px(12.))
                    .items_center()
                    .child(
                        div()
                            .w(px(49.))
                            .flex_shrink_0()
                            .text_size(px(12.))
                            .text_color(s.text2)
                            .child(crate::i18n::t("名称")),
                    )
                    .child(name_field),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_h(px(DIALOG_FORM_ROW_H))
                    .gap(px(12.))
                    .items_center()
                    .border_t_1()
                    .border_color(p.divider)
                    .child(
                        div()
                            .w(px(49.))
                            .flex_shrink_0()
                            .text_size(px(12.))
                            .text_color(s.text2)
                            .child(crate::i18n::t("位置")),
                    )
                    .child(place_btn),
            );

        let mut col = v_flex().w_full().gap(px(10.)).child(form_box);
        if self.pending_cloud_join.is_some() {
            col = col.child(
                div()
                    .w_full()
                    .px(px(6.))
                    .text_size(px(12.))
                    .line_height(relative(1.5))
                    .text_color(s.text3)
                    .child(crate::i18n::t(
                        "已确认远端图库：请为本机选择新的空位置下载，原图库保持不动；两个同名但内容不同的非空图库不会自动合并。",
                    )),
            );
        }

        if menu_open {
            let mut menu = group_surface(s).p(px(4.)).gap(px(2.));
            for (idx, (label, dir)) in preset_places().into_iter().enumerate() {
                let selected = effective_parent.as_ref() == Some(&dir);
                let key = format!("onb:loc:{idx}");
                let hv = self.hover_value(&key);
                let key2 = key.clone();
                let dir2 = dir.clone();
                menu = menu.child(
                    h_flex()
                        .id(key)
                        .w_full()
                        .h(px(30.))
                        .px(px(8.))
                        .gap(px(8.))
                        .rounded(px(7.))
                        .items_center()
                        .cursor_pointer()
                        .bg(if selected {
                            alpha_mul(s.hover, 0.7 + 0.3 * hv)
                        } else {
                            alpha_mul(s.hover, hv)
                        })
                        .child(icon_el(IconName::Folder, 13.5, p.accent))
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(12.5))
                                .text_color(s.text_strong)
                                .child(label),
                        )
                        .when(selected, |d| {
                            d.child(icon_el(IconName::Check, 13., s.text2))
                        })
                        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                            this.set_hover_target(&key2, if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if let Some(w) = &mut this.welcome {
                                w.parent_dir = Some(dir2.clone());
                                w.place_menu_open = false;
                                w.error = None;
                            }
                            cx.notify();
                        })),
                );
            }
            let other_hv = self.hover_value("onb:loc:other");
            menu = menu.child(
                h_flex()
                    .id("onb:loc:other")
                    .w_full()
                    .h(px(30.))
                    .px(px(8.))
                    .gap(px(8.))
                    .rounded(px(7.))
                    .items_center()
                    .cursor_pointer()
                    .border_t_1()
                    .border_color(p.divider)
                    .bg(alpha_mul(s.hover, other_hv))
                    .child(icon_el(IconName::FolderOpen, 13.5, s.text2))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(12.5))
                            .text_color(s.text)
                            .child(crate::i18n::t("其他位置…")),
                    )
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("onb:loc:other", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.onboarding_pick_parent_dir(window, cx);
                    })),
            );
            col = col.child(menu);
        }

        // 路径预览 / 实时校验提示（默认简显；点击或悬停查看完整目标路径）。
        let validation_err = effective_parent
            .as_deref()
            .and_then(|dir| validate_new_library_name(&name_text, dir, recent).err());
        if let (true, Some(msg)) = (name_dirty, validation_err) {
            col = col.child(
                div()
                    .w_full()
                    .px(px(6.))
                    .text_size(px(12.))
                    .line_height(relative(1.5))
                    .text_color(s.danger)
                    .child(msg),
            );
        } else {
            let trimmed = name_text.trim();
            let shown_name = if trimmed.is_empty() {
                DEFAULT_LIBRARY_FOLDER
            } else {
                trimmed
            };
            let concise = format!("{place_label} / {shown_name}");
            let full = effective_parent
                .as_ref()
                .map(|dir| dir.join(shown_name).display().to_string())
                .unwrap_or_else(|| concise.clone());
            let has_longer = full != concise;
            let display = if show_full && has_longer {
                full.clone()
            } else {
                concise
            };
            let hint = div()
                .id("onb:path-hint")
                .relative()
                .w_full()
                .px(px(6.))
                .text_size(px(12.))
                .line_height(relative(1.55))
                .text_color(s.text3)
                .when(has_longer, |d| {
                    d.cursor_pointer().hover(|h| h.text_color(s.text2))
                })
                .child(crate::i18n::tf(
                    "剪藏和图片将保存在「{default_path}」",
                    &[("default_path", display)],
                ))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    if *h {
                        this.tip_enter("welcome", "onb:path-hint");
                    } else {
                        this.tip_leave("welcome", "onb:path-hint");
                    }
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if has_longer {
                        if let Some(w) = &mut this.welcome {
                            w.show_full_path = !w.show_full_path;
                        }
                        cx.notify();
                    }
                }));
            let hint = if has_longer && !show_full {
                with_icon_tip(
                    hint,
                    &p,
                    self.active_tip(),
                    "onb:path-hint",
                    TipPlacement::BelowLeft,
                    &full,
                    None,
                )
            } else {
                hint
            };
            col = col.child(hint);
        }

        // 底部操作栏：左「打开已有资料库…」或「返回」，右主按钮「创建资料库 ↵」。
        let left_btn = if can_cancel {
            self.onboarding_back_button(cx)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.pending_cloud_join = None;
                    this.pending_cloud_join_root = None;
                    this.pending_cloud_join_expected = None;
                    if let Some(w) = &mut this.welcome {
                        w.mode_new = false;
                        w.error = None;
                        w.place_menu_open = false;
                    }
                    cx.notify();
                }))
                .into_any_element()
        } else {
            self.onboarding_text_button(
                "onb:open",
                crate::i18n::t("打开已有资料库…"),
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
            }))
            .into_any_element()
        };
        let create_hover = self.hover_value("onb:create");
        let create_btn = button_shell(
            s,
            "onb:create",
            SettingsButtonKind::Primary,
            create_hover,
            true,
        )
        .h(px(31.))
        .px(px(12.))
        .gap(px(7.))
        .text_size(px(12.5))
        .cursor_pointer()
        .child(crate::i18n::t("创建资料库"))
        .child(icon_el(
            IconName::CornerDownLeft,
            13.,
            alpha_mul(s.ink_fg, 0.72),
        ))
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("onb:create", if *h { 1. } else { 0. });
            cx.notify();
        }))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.onboarding_submit_new_library(cx);
        }));

        col.child(
            h_flex()
                .w_full()
                .pt(px(4.))
                .justify_between()
                .items_center()
                .gap(px(8.))
                .child(left_btn)
                .child(create_btn),
        )
    }
}
