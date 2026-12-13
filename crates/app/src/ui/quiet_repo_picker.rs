//! 「导入 Quiet 仓库」选择器：列举本机 quiet CLI 的所有库（名称 + 路径），
//! 选中即作为只读图库来源加入侧栏；未装 CLI 时给安装引导。
//!
//! 视觉与 Quiet 导出弹窗同源（同一套 RADIUS_* / Palette token），列表行沿用
//! 导出弹窗的库下拉行样式：文件夹图标 + 名称 + 路径 + 「默认 / 目录不可用」标注。

use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::bg::Job;
use crate::palette::{alpha_mul, RADIUS_CARD, RADIUS_CONTROL, RADIUS_DIALOG};
use crate::quiet_cli::QuietLibrary;
use crate::ui::metrics;
use crate::ui::quiet_gallery_view::{
    quiet_repo_available, quiet_repo_id, QuietGalleryPhase,
};
use crate::ui::widgets::*;
use crate::{AppSpace, AppView, NavSel};

const PICKER_W: f32 = 480.0;
const ROW_H: f32 = 48.0;

const CLI_MISSING_HINT: &str = if cfg!(target_os = "windows") {
    "未检测到 quiet 命令。请确认已安装 Quiet 桌面版，并在 Quiet 设置里安装命令行工具后点「重新检测」。"
} else if cfg!(target_os = "macos") {
    "未检测到 quiet 命令。请在 Quiet「设置 → Agent」中安装命令行工具后点「重新检测」。"
} else {
    "未检测到 quiet 命令。请安装 Quiet CLI 并确保它在 PATH 中，然后点「重新检测」。"
};

/// 选择器状态：库列表来自后台 `quiet folders --json`，只存本弹窗生命周期内。
pub(crate) struct QuietRepoPicker {
    pub loading: bool,
    pub bin: Option<PathBuf>,
    pub libraries: Vec<QuietLibrary>,
    pub error: Option<String>,
}

impl AppView {
    pub fn open_quiet_repo_picker(&mut self, cx: &mut Context<Self>) {
        self.context_menu = None;
        self.popup = None;
        self.quiet_repo_picker = Some(QuietRepoPicker {
            loading: true,
            bin: None,
            libraries: Vec::new(),
            error: None,
        });
        self.bg.send(Job::QuietLoadLibraries);
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    pub fn close_quiet_repo_picker(&mut self) {
        if self.quiet_repo_picker.take().is_some() {
            #[cfg(feature = "devtools")]
            {
                self.dev_dirty = true;
            }
        }
    }

    /// 库列表结果落地：只填选择器（导出弹窗的库列表由 `handle_quiet_libraries` 处理）。
    pub fn handle_quiet_repo_picker_libraries(
        &mut self,
        result: std::result::Result<(PathBuf, Vec<QuietLibrary>), String>,
    ) {
        let Some(picker) = &mut self.quiet_repo_picker else {
            return;
        };
        picker.loading = false;
        match result {
            Ok((bin, libraries)) => {
                picker.bin = Some(bin);
                picker.libraries = libraries;
                picker.error = None;
            }
            Err(message) => {
                // 失败后复探一次：区分「未安装」引导与列库错误。
                picker.bin = crate::quiet_cli::find_quiet_bin();
                picker.error = Some(message);
            }
        }
    }

    pub fn retry_quiet_repo_picker(&mut self, cx: &mut Context<Self>) {
        let Some(picker) = &mut self.quiet_repo_picker else {
            return;
        };
        picker.loading = true;
        picker.error = None;
        self.bg.send(Job::QuietLoadLibraries);
        cx.notify();
    }

    /// 选中一个 Quiet 库：去重加入侧栏、持久化、切到该仓库。
    pub fn import_quiet_repo(
        &mut self,
        name: String,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (ix, added) =
            crate::ui::quiet_gallery_view::push_quiet_repo(&mut self.quiet_repos, &name, &path);
        self.persist_quiet_repos();
        let id = self.quiet_repos[ix].id.clone();
        let label = self.quiet_repos[ix].name.clone();
        self.quiet_repo_picker = None;
        if added {
            // 首次导入：新仓库行做一次性的淡入 + 轻位移入场（减少动态效果时静置）。
            self.start_quiet_row_entrance(&id, cx);
        }
        if self.space != AppSpace::Gallery {
            self.set_space(AppSpace::Gallery, window, cx);
        }
        self.set_nav(NavSel::QuietRepo(id), window, cx);
        self.show_notice(if added {
            format!("已导入 Quiet 仓库「{label}」")
        } else {
            format!("「{label}」已在侧栏")
        });
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    /// 右键「移除此仓库」：只移除引用、计数与缓存入口，绝不改动 Quiet 库文件。
    pub fn remove_quiet_repo(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self.quiet_repos.iter().position(|repo| repo.id == id) else {
            return;
        };
        let repo = self.quiet_repos.remove(ix);
        self.persist_quiet_repos();
        self.quiet_repo_counts.remove(id);
        if self.quiet_loaded_repo.as_deref() == Some(id) {
            self.quiet_loaded_repo = None;
            self.quiet_gallery_pending = false;
            self.quiet_gallery = QuietGalleryPhase::Hidden;
            self.quiet_gallery_root = None;
            self.quiet_flat = Rc::new(Vec::new());
            self.quiet_thumbs.clear();
            self.quiet_epoch += 1;
            self.quiet_layout_key = (0, 0, self.quiet_epoch, 0);
        }
        if matches!(&self.nav, NavSel::QuietRepo(nav_id) if nav_id == id) {
            self.set_nav(NavSel::All, window, cx);
        } else {
            cx.notify();
        }
        self.show_notice(format!(
            "已移除 Quiet 仓库「{}」（仅移除引用，Quiet 文件未改动）",
            repo.name
        ));
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
    }

    /// 某个库是否已加入侧栏（按 id 或同名判定，与去重规则一致）。
    fn quiet_repo_imported(&self, lib: &QuietLibrary) -> bool {
        let id = quiet_repo_id(&lib.path);
        self.quiet_repos
            .iter()
            .any(|repo| repo.id == id || repo.name == lib.name)
    }

    pub fn render_quiet_repo_picker(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let picker = self.quiet_repo_picker.as_ref()?;
        let p = self.palette;
        let loading = picker.loading;
        let has_cli = picker.bin.is_some();
        let error = picker.error.clone();
        let libraries = picker.libraries.clone();
        let close_hover = self.hover_value("qrp:close");

        // ---- 正文：加载 / 错误 / 空 / 库列表 ----
        let mut body = v_flex()
            .id("qrp:body")
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scrollbar()
            .px(px(20.))
            .py(px(14.))
            .gap(px(10.));

        if loading {
            body = body.child(
                h_flex()
                    .h(px(96.))
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .child(icon_el(IconName::LoaderCircle, 16., p.text_tertiary))
                    .child(
                        div()
                            .text_size(px(metrics::TEXT_CAPTION))
                            .text_color(p.text_secondary)
                            .child("正在读取 Quiet 库列表…"),
                    ),
            );
        } else if let Some(message) = error {
            let hint = if has_cli {
                message
            } else {
                CLI_MISSING_HINT.to_string()
            };
            body = body.child(
                v_flex()
                    .gap(px(8.))
                    .p(px(12.))
                    .rounded(px(RADIUS_CARD))
                    .bg(p.subtle)
                    .border_1()
                    .border_color(p.divider)
                    .child(
                        h_flex()
                            .gap(px(8.))
                            .items_start()
                            .child(icon_el(IconName::TriangleAlert, 14., p.text_tertiary))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .text_size(px(metrics::TEXT_CAPTION))
                                    .line_height(relative(metrics::LH_BODY))
                                    .text_color(p.text_secondary)
                                    .child(hint),
                            ),
                    )
                    .child(
                        h_flex().w_full().justify_end().child({
                            let key = "qrp:retry";
                            let hover = self.hover_value(key);
                            div()
                                .id(key)
                                .h(px(26.))
                                .px(px(12.))
                                .rounded(px(RADIUS_CONTROL))
                                .bg(alpha_mul(p.hover, hover))
                                .border_1()
                                .border_color(p.border)
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .text_size(px(11.5))
                                .text_color(p.text_secondary)
                                .child("重新检测")
                                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                    this.set_hover_target("qrp:retry", if *h { 1. } else { 0. });
                                    cx.notify();
                                }))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.retry_quiet_repo_picker(cx);
                                }))
                        }),
                    ),
            );
        } else if libraries.is_empty() {
            body = body.child(
                h_flex()
                    .h(px(96.))
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .text_size(px(metrics::TEXT_CAPTION))
                            .text_color(p.text_tertiary)
                            .child("Quiet 里还没有库：先在 Quiet 中打开或添加一个文件夹。"),
                    ),
            );
        } else {
            for (ix, lib) in libraries.iter().enumerate() {
                let name = lib.name.clone();
                let path = lib.path.clone();
                let available = lib.available && quiet_repo_available(&path);
                let imported = self.quiet_repo_imported(lib);
                let key = format!("qrp:lib:{name}");
                let hover = self.hover_value(&key);
                let mut row = h_flex()
                    .id(key.clone())
                    .h(px(ROW_H))
                    .px(px(10.))
                    .gap(px(8.))
                    .rounded(px(RADIUS_CARD))
                    .bg(alpha_mul(p.hover, hover))
                    .items_center()
                    .when(!available, |d| d.opacity(0.55))
                    .child(icon_el(
                        IconName::Folder,
                        15.,
                        if available { p.text_secondary } else { p.text_tertiary },
                    ))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(1.))
                            .child(
                                h_flex()
                                    .gap(px(6.))
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(p.text)
                                            .child(name.clone()),
                                    )
                                    .when(lib.is_default, |d| {
                                        d.child(
                                            div()
                                                .text_size(px(metrics::TEXT_BADGE))
                                                .text_color(p.text_tertiary)
                                                .child("默认"),
                                        )
                                    })
                                    .when(!available, |d| {
                                        d.child(
                                            div()
                                                .text_size(px(metrics::TEXT_BADGE))
                                                .text_color(p.danger)
                                                .child("目录不可用"),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.text_tertiary)
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(path.clone()),
                            ),
                    )
                    .children(imported.then(|| {
                        div()
                            .flex_shrink_0()
                            .text_size(px(metrics::TEXT_BADGE))
                            .text_color(p.accent)
                            .child("已在侧栏")
                    }));
                if available {
                    row = row
                        .cursor_pointer()
                        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                            this.set_hover_target(&key, if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener({
                            let name = name.clone();
                            let path = path.clone();
                            move |this, _: &ClickEvent, window, cx| {
                                this.import_quiet_repo(name.clone(), path.clone(), window, cx);
                            }
                        }));
                }
                #[cfg(feature = "devtools")]
                if ix == 0 {
                    row = row.child(crate::devtools::rect_probe(
                        self.devtools_hub.rects.quiet_repo_picker_first.clone(),
                    ));
                }
                body = body.child(row);
            }
        }

        // ---- 底栏：只读提示 + 取消 ----
        let cancel_hover = self.hover_value("qrp:cancel");
        let footer = h_flex()
            .flex_shrink_0()
            .h(px(52.))
            .px(px(20.))
            .gap(px(10.))
            .items_center()
            .border_t_1()
            .border_color(p.divider)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(px(11.))
                    .text_color(p.text_tertiary)
                    .child("只读访问：不写入 Quiet 库，图片取自 .assets 原图。"),
            )
            .child(
                div()
                    .id("qrp:cancel")
                    .h(px(28.))
                    .px(px(14.))
                    .rounded(px(RADIUS_CONTROL))
                    .bg(alpha_mul(p.hover, cancel_hover))
                    .border_1()
                    .border_color(p.border)
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(12.))
                    .text_color(p.text_secondary)
                    .child("取消")
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("qrp:cancel", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.close_quiet_repo_picker();
                        cx.notify();
                    })),
            );

        // ---- 壳层 ----
        let shell_w = PICKER_W.min((self.viewport_w - 32.0).max(320.0));
        let shell_h = (self.viewport_h - 120.0).clamp(260.0, 560.0);
        let header = h_flex()
            .flex_shrink_0()
            .px(px(20.))
            .pt(px(16.))
            .pb(px(12.))
            .gap(px(12.))
            .items_start()
            .justify_between()
            .border_b_1()
            .border_color(p.divider)
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(3.))
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child("导入 Quiet 仓库"),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(p.text_tertiary)
                            .child("选择一个本机 Quiet 库，作为侧栏的只读图库来源"),
                    ),
            )
            .child(
                div()
                    .id("qrp:close")
                    .w(px(26.))
                    .h(px(26.))
                    .rounded(px(RADIUS_CONTROL))
                    .bg(alpha_mul(p.hover, close_hover))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon_el(IconName::X, 14., p.text_secondary))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("qrp:close", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.close_quiet_repo_picker();
                        cx.notify();
                    })),
            );

        let mut shell = v_flex()
            .relative()
            .w(px(shell_w))
            .h(px(shell_h))
            .rounded(px(RADIUS_DIALOG))
            .overflow_hidden()
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation());
        #[cfg(feature = "devtools")]
        {
            shell = shell.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.quiet_repo_picker.clone(),
            ));
        }
        shell = shell.child(header).child(body).child(footer);

        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_move(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.close_quiet_repo_picker();
                        cx.notify();
                    }),
                )
                .child(div().absolute().inset_0().bg(hsla(0., 0., 0.04, 0.48)))
                .child(
                    v_flex()
                        .relative()
                        .size_full()
                        .items_center()
                        .justify_center()
                        .child(shell),
                ),
        )
    }
}
