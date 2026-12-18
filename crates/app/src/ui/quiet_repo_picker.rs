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
use crate::palette::{alpha_mul, mix};
use crate::quiet_cli::QuietLibrary;
use crate::ui::metrics;
use crate::ui::settings_modal::{
    button_shell, group_surface, SettingsButtonKind, SettingsStyle,
};
use crate::ui::quiet_gallery_view::{
    quiet_repo_available, quiet_repo_id, QuietGalleryPhase,
};
use crate::ui::widgets::*;
use crate::{AppSpace, AppView, NavSel, PopupKind};

const PICKER_W: f32 = 480.0;
const ROW_H: f32 = 48.0;

fn cli_missing_hint() -> &'static str {
    crate::i18n::t(crate::platform::caps().quiet_cli_missing_hint)
}

/// 选择器状态：库列表来自后台 `quiet folders --json`，只存本弹窗生命周期内。
pub(crate) struct QuietRepoPicker {
    pub loading: bool,
    pub bin: Option<PathBuf>,
    pub libraries: Vec<QuietLibrary>,
    pub error: Option<String>,
}

impl AppView {
    pub fn open_quiet_repo_picker(&mut self, cx: &mut Context<Self>) {
        self.dismiss_transient_overlays();
        self.quiet.obsidian_picker = None;
        self.quiet.repo_picker = Some(QuietRepoPicker {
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
        if self.quiet.repo_picker.take().is_some() {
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
        let Some(picker) = &mut self.quiet.repo_picker else {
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
        let Some(picker) = &mut self.quiet.repo_picker else {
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
        self.import_external_repo(
            fullfold_core::config::settings::ExternalRepoKind::Quiet,
            name,
            path,
            window,
            cx,
        );
        self.quiet.repo_picker = None;
    }

    /// 四类外部仓库共用的挂载入口：只按路径去重，只存引用，不写入源目录。
    pub fn import_external_repo(
        &mut self,
        kind: fullfold_core::config::settings::ExternalRepoKind,
        name: String,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(existing) = crate::state::external_search::repo_path_kind_conflict(
            &self.quiet.repos,
            kind,
            &path,
        ) {
            let existing_label = crate::state::external_search::repo_kind_label(existing);
            let wanted_label = crate::state::external_search::repo_kind_label(kind);
            self.quiet.repo_picker = None;
            self.quiet.obsidian_picker = None;
            self.close_popup();
            self.show_notice(crate::i18n::tf(
                "该路径已作为「{existing}」挂载，未接入为「{wanted}」；请先移除原有挂载",
                &[("existing", existing_label), ("wanted", wanted_label)],
            ));
            cx.notify();
            return;
        }
        let (ix, added) = crate::ui::quiet_gallery_view::push_quiet_repo(
            &mut self.quiet.repos,
            kind,
            &name,
            &path,
        );
        self.persist_quiet_repos();
        self.request_external_tag_counts();
        let id = self.quiet.repos[ix].id.clone();
        let label = self.quiet.repos[ix].name.clone();
        self.quiet.repo_picker = None;
        self.quiet.obsidian_picker = None;
        self.close_popup();
        if added {
            // 首次导入：新仓库行做一次性的淡入 + 轻位移入场（减少动态效果时静置）。
            self.start_quiet_row_entrance(&id, cx);
        }
        if self.space != AppSpace::Gallery {
            self.set_space(AppSpace::Gallery, window, cx);
        }
        self.set_nav(NavSel::QuietRepo(id), window, cx);
        self.show_notice(if added {
            crate::i18n::tf("已接入外部仓库「{label}」（只读，不改原文件）", &[("label", format!("{}", label))])
        } else {
            crate::i18n::tf("「{label}」已在侧栏", &[("label", format!("{}", label))])
        });
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    /// 外部仓库 `+` 菜单：不再直接弹 Quiet 选择，先让用户选来源类型。
    /// `anchor` 是点击处的窗口逻辑坐标，菜单会贴在该按钮下方；None 时退回默认位置。
    pub fn open_external_add_menu_at(
        &mut self,
        anchor: Option<(f32, f32)>,
        cx: &mut Context<Self>,
    ) {
        if self.navigation.popup == Some(PopupKind::ExternalRepoAdd)
            && self.navigation.popup_anchor_left
        {
            self.close_popup();
        } else {
            self.open_popup(PopupKind::ExternalRepoAdd, true);
            self.navigation.popup_anchor = anchor;
        }
        cx.notify();
    }

    /// 「Eagle 图库」：选择已有 `.library` 目录 → 挂载为只读外部仓库（不启动 Eagle、不写库）。
    pub fn pick_eagle_library_and_mount(&mut self, cx: &mut Context<Self>) {
        self.close_popup();
        cx.spawn(async move |this, cx| {
            let Some(path) = crate::pick::folder(crate::i18n::t("选择 Eagle 图库目录（.library）")).await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                let path_text = path.display().to_string();
                if !crate::ui::quiet_gallery_view::eagle_repo_available(&path_text) {
                    this.show_notice(crate::i18n::t(
                        "所选目录不是有效的 Eagle 图库：需要 metadata.json 与 images 目录（只读接入）",
                    ).into());
                    cx.notify();
                    return;
                }
                let raw_name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let lower = raw_name.to_ascii_lowercase();
                let name = if lower.ends_with(".library") && raw_name.len() > ".library".len() {
                    raw_name[..raw_name.len() - ".library".len()].to_string()
                } else if raw_name.trim().is_empty() {
                    crate::i18n::t("Eagle 图库").to_string()
                } else {
                    raw_name
                };
                this.import_external_repo(
                    fullfold_core::config::settings::ExternalRepoKind::Eagle,
                    name,
                    path_text,
                    window,
                    cx,
                );
            });
        })
        .detach();
    }

    /// 「本机文件夹」：系统目录对话框 → 挂载为只读外部仓库。
    pub fn pick_local_folder_and_mount(&mut self, cx: &mut Context<Self>) {
        self.close_popup();
        cx.spawn(async move |this, cx| {
            let Some(path) = crate::pick::folder(crate::i18n::t("选择要只读浏览的文件夹")).await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| crate::i18n::t("本机文件夹").to_string());
                this.import_external_repo(
                    fullfold_core::config::settings::ExternalRepoKind::Folder,
                    name,
                    path.display().to_string(),
                    window,
                    cx,
                );
            });
        })
        .detach();
    }

    /// 右键「移除此仓库」：只移除引用、计数与缓存入口，绝不改动 Quiet 库文件。
    pub fn remove_quiet_repo(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self.quiet.repos.iter().position(|repo| repo.id == id) else {
            return;
        };
        // 移除仓库会使跨文件夹筛选范围失效：先恢复原目录视图并作废旧轮次。
        self.cancel_quiet_folder_filter_restoring();
        let repo = self.quiet.repos.remove(ix);
        self.persist_quiet_repos();
        self.request_external_tag_counts();
        self.quiet.repo_counts.remove(id);
        self.quiet.count_scans_inflight.remove(id);
        // 同步丢弃该仓库的常驻内存快照与后台 Eagle 内存目录，避免之后误命中已移除仓库。
        self.quiet.forget_repo(id);
        self.external_search.synced_repos.remove(id);
        #[cfg(not(target_family = "wasm"))]
        if repo.kind == fullfold_core::config::settings::ExternalRepoKind::Eagle {
            self.bg.send(Job::EagleCatalogDrop {
                repo_id: id.to_string(),
            });
        }
        if self.quiet.external_tags.current_repo_id.as_deref() == Some(id) {
            self.quiet.external_tags.clear();
        }
        self.quiet.hide_if_loaded(id);
        if matches!(&self.navigation.nav, NavSel::QuietRepo(nav_id) if nav_id == id) {
            self.set_nav(NavSel::All, window, cx);
        } else {
            cx.notify();
        }
        // 已展示的外部融合结果可能含被卸载仓库；若仍在外部搜索态则立刻按剩余仓库重查。
        if self.external_search.active {
            self.request_external_search();
        }
        self.show_notice(crate::i18n::tf("已移除外部仓库「{}」（仅断开挂载，磁盘原文件未改动）", &[("0", format!("{}", repo.name))]));
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
    }

    /// 某个库是否已加入侧栏（只按路径 id 判定：同名不同路径允许同时挂载）。
    fn quiet_repo_imported(&self, lib: &QuietLibrary) -> bool {
        let id = quiet_repo_id(&lib.path);
        self.quiet.repos.iter().any(|repo| repo.id == id)
    }

    pub fn render_quiet_repo_picker(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let picker = self.quiet.repo_picker.as_ref()?;
        let p = self.palette;
        let s = SettingsStyle::for_palette(p.is_dark);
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
            .px(px(18.))
            .py(px(14.))
            .gap(px(10.));

        if loading {
            body = body.child(
                h_flex()
                    .h(px(96.))
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .child(icon_el(IconName::LoaderCircle, 16., s.text3))
                    .child(
                        div()
                            .text_size(px(metrics::TEXT_CAPTION))
                            .text_color(s.text2)
                            .child(crate::i18n::t("正在读取 Quiet 库列表…")),
                    ),
            );
        } else if let Some(message) = error {
            let hint = if has_cli {
                message
            } else {
                cli_missing_hint().to_string()
            };
            body = body.child(
                v_flex()
                    .gap(px(8.))
                    .p(px(12.))
                    .rounded(px(10.))
                    .bg(s.group_bg)
                    .child(
                        h_flex()
                            .gap(px(8.))
                            .items_start()
                            .child(icon_el(IconName::TriangleAlert, 14., s.text2))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .text_size(px(metrics::TEXT_CAPTION))
                                    .line_height(relative(metrics::LH_BODY))
                                    .text_color(s.text2)
                                    .child(hint),
                            ),
                    )
                    .child(
                        h_flex().w_full().justify_end().child({
                            let key = "qrp:retry";
                            let hover = self.hover_value(key);
                            button_shell(
                                &s,
                                key,
                                SettingsButtonKind::Secondary,
                                hover,
                                true,
                            )
                            .h(px(26.))
                            .px(px(10.))
                            .child(crate::i18n::t("重新检测"))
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
                            .text_color(s.text3)
                            .child(crate::i18n::t("Quiet 里还没有库：先在 Quiet 中打开或添加一个文件夹。")),
                    ),
            );
        } else {
            let mut list = v_flex().w_full().gap(px(2.));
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
                    .gap(px(10.))
                    .rounded(px(8.))
                    .bg(alpha_mul(s.hover, hover))
                    .items_center()
                    .when(!available, |d| d.opacity(0.55))
                    .child(icon_el(
                        IconName::Folder,
                        15.,
                        if available { s.text2 } else { s.text3 },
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
                                            .text_color(s.text_strong)
                                            .child(name.clone()),
                                    )
                                    .when(lib.is_default, |d| {
                                        d.child(
                                            div()
                                                .h(px(17.))
                                                .px(px(6.))
                                                .rounded(px(5.))
                                                .flex()
                                                .items_center()
                                                .bg(s.group_bg)
                                                .text_size(px(10.))
                                                .text_color(s.text2)
                                                .child(crate::i18n::t("默认")),
                                        )
                                    })
                                    .when(!available, |d| {
                                        d.child(
                                            div()
                                                .text_size(px(metrics::TEXT_BADGE))
                                                .text_color(s.danger)
                                                .child(crate::i18n::t("目录不可用")),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(s.text3)
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(path.clone()),
                            ),
                    )
                    .children(imported.then(|| {
                        div()
                            .flex_shrink_0()
                            .h(px(17.))
                            .px(px(6.))
                            .rounded(px(5.))
                            .flex()
                            .items_center()
                            .bg(s.group_bg)
                            .text_size(px(10.))
                            .text_color(s.text2)
                            .child(crate::i18n::t("已在侧栏"))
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
                list = list.child(row);
            }
            body = body.child(group_surface(&s).p(px(4.)).child(list));
        }

        // ---- 底栏：只读提示 + 取消 ----
        let cancel_hover = self.hover_value("qrp:cancel");
        let footer = h_flex()
            .flex_shrink_0()
            .px(px(18.))
            .pt(px(12.))
            .pb(px(14.))
            .gap(px(10.))
            .items_center()
            .border_t_1()
            .border_color(s.divider)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(px(11.))
                    .text_color(s.text3)
                    .child(crate::i18n::t("只读访问：不写入 Quiet 库，图片取自文档引用的原图。")),
            )
            .child(
                button_shell(
                    &s,
                    "qrp:cancel",
                    SettingsButtonKind::Secondary,
                    cancel_hover,
                    true,
                )
                .px(px(13.))
                .child(crate::i18n::t("取消"))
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
            .px(px(18.))
            .pt(px(14.))
            .pb(px(11.))
            .gap(px(12.))
            .items_center()
            .justify_between()
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(3.))
                    .child(
                        div()
                            .text_size(px(14.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(s.text_strong)
                            .child(crate::i18n::t("导入外部仓库")),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(s.text2)
                            .child(crate::i18n::t("选择一个本机 Quiet 库，作为侧栏的只读图库来源")),
                    ),
            )
            .child(
                div()
                    .id("qrp:close")
                    .w(px(28.))
                    .h(px(28.))
                    .rounded(px(7.))
                    .bg(alpha_mul(s.hover, close_hover))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon_el(
                        IconName::X,
                        15.,
                        mix(s.text3, s.text_strong, close_hover),
                    ))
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
            .rounded(px(14.))
            .overflow_hidden()
            .bg(s.modal_bg)
            .shadow(s.dialog_shadow.clone())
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
            crate::ui::shared::modal_shell::frame()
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
                .child(crate::ui::shared::modal_shell::backdrop(hsla(
                    0.,
                    0.,
                    0.,
                    crate::ui::shared::modal_shell::scrim_alpha(p.is_dark),
                )))
                .child(
                    crate::ui::shared::modal_shell::centered()
                        .child(shell),
                ),
        )
    }
}
