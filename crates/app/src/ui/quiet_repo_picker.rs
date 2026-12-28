//! 「接入 Quiet 仓库」选择器：自动发现本机 quiet CLI 的库（点选后确认接入），
//! 同时允许手动选择 Quiet 库文件夹；只读挂载为 `ExternalRepoKind::Quiet`，绝不写入源库。
//!
//! 视觉统一复用 `ui::quiet_modal` 的共享接入弹窗组件（420px 居中、按内容收高、长列表滚动）。

use std::path::{Path, PathBuf};

use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::AppView;
use crate::bg::Job;
use crate::palette::alpha_mul;
use crate::quiet_cli::QuietLibrary;
use crate::ui::metrics;
use crate::ui::quiet_gallery_view::{quiet_repo_available, quiet_repo_id};
use crate::ui::quiet_modal::{
    ConnectDialogProps, ConnectDialogTarget, ExportStyle, connect_compact_button,
    connect_empty_block, connect_error_block, connect_list_card, connect_loading_row,
    connect_manual_button, connect_selected_path_row,
};
use crate::ui::widgets::*;
use crate::{AppSpace, NavSel, PopupKind};

const ROW_H: f32 = 48.0;

fn cli_missing_hint() -> &'static str {
    crate::i18n::t(crate::platform::caps().quiet_cli_missing_hint)
}

/// 手动选择的 Quiet 库候选（已通过 Quiet 库结构校验的只读目录）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct QuietManualSelection {
    pub name: String,
    pub path: String,
}

/// 选择器状态：库列表来自后台 `quiet folders --json`，只存本弹窗生命周期内。
pub(crate) struct QuietRepoPicker {
    pub loading: bool,
    pub bin: Option<PathBuf>,
    pub libraries: Vec<QuietLibrary>,
    pub error: Option<String>,
    /// 当前选中项路径（自动发现库或手动选择的库根）。
    pub selected: Option<String>,
    /// 手动选择的合法 Quiet 库。
    pub manual: Option<QuietManualSelection>,
    /// 手动选择校验失败的本地化原因。
    pub manual_error: Option<String>,
}

/// 手动 Quiet 库目录只读校验：必须是存在、可读且具备 Quiet 结构（`.quiet`、`.assets`
/// 或 Markdown/XML 文档）的目录；绝不写入源目录。
pub(crate) fn validate_quiet_library_dir(selected: &Path) -> Result<QuietManualSelection, String> {
    let meta = std::fs::symlink_metadata(selected)
        .map_err(|_| crate::i18n::t("所选目录不存在，请重新选择").to_string())?;
    if !meta.is_dir() {
        return Err(crate::i18n::t("所选路径不是文件夹，请重新选择").to_string());
    }
    if std::fs::read_dir(selected).is_err() {
        return Err(crate::i18n::t(
            "所选目录当前无法读取（可能权限不足或磁盘未连接），请检查后重试",
        )
        .to_string());
    }
    let canonical = fullfold_core::quiet_gallery::strip_verbatim_path(
        &std::fs::canonicalize(selected)
            .map_err(|_| crate::i18n::t("所选目录不存在，请重新选择").to_string())?,
    );
    let has_doc = std::fs::read_dir(&canonical).is_ok_and(|entries| {
        entries.flatten().any(|entry| {
            entry.file_type().is_ok_and(|ft| ft.is_file())
                && entry
                    .path()
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "md" | "xml"))
        })
    });
    let looks_quiet = canonical.join(".quiet").is_dir()
        || canonical.join(".assets").is_dir()
        || has_doc;
    if !looks_quiet {
        return Err(crate::i18n::t(
            "所选目录不是 Quiet 库：缺少 .quiet、.assets 或 Markdown/XML 文档",
        )
        .to_string());
    }
    let name = canonical
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| crate::i18n::t("Quiet 库").to_string());
    Ok(QuietManualSelection {
        name,
        path: canonical.display().to_string(),
    })
}

/// 当前选择能否接入：优先手动候选，其次自动发现且目录可用的库。
pub(crate) fn quiet_picker_selection(picker: &QuietRepoPicker) -> Option<(String, String)> {
    let selected = picker.selected.as_deref()?;
    if let Some(manual) = picker.manual.as_ref().filter(|manual| manual.path == selected) {
        return Some((manual.name.clone(), manual.path.clone()));
    }
    picker
        .libraries
        .iter()
        .find(|lib| lib.path == selected && lib.available && quiet_repo_available(&lib.path))
        .map(|lib| (lib.name.clone(), lib.path.clone()))
}

impl AppView {
    pub fn open_quiet_repo_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_transient_overlays();
        // 菜单行点击后焦点随菜单移除，先交还根层保证 Esc 立即关闭。
        self.grid_focus.focus(window, cx);
        if self.quiet.obsidian_picker.take().is_some() {
            #[cfg(feature = "devtools")]
            {
                crate::devtools::forget_named_rects_prefix("obp:");
            }
        }
        #[cfg(feature = "devtools")]
        crate::devtools::forget_named_rects_prefix("qrp:");
        self.quiet.repo_picker = Some(QuietRepoPicker {
            loading: true,
            bin: None,
            libraries: Vec::new(),
            error: None,
            selected: None,
            manual: None,
            manual_error: None,
        });
        self.bg.send(Job::QuietLoadLibraries);
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    pub fn close_quiet_repo_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.quiet.repo_picker.take().is_some() {
            #[cfg(feature = "devtools")]
            {
                self.dev_dirty = true;
                crate::devtools::forget_named_rects_prefix("qrp:");
            }
            self.grid_focus.focus(window, cx);
            cx.notify();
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
        if let Some(selected) = picker.selected.clone() {
            let in_auto = picker
                .libraries
                .iter()
                .any(|lib| lib.path == selected && lib.available && quiet_repo_available(&lib.path));
            let is_manual = picker.manual.as_ref().is_some_and(|manual| manual.path == selected);
            if !in_auto && !is_manual {
                picker.selected = None;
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

    /// 选中自动发现的一个 Quiet 库（点选后需点「接入」确认）。
    pub(crate) fn select_quiet_repo_picker(&mut self, selector: &str, cx: &mut Context<Self>) {
        let Some(picker) = &mut self.quiet.repo_picker else {
            return;
        };
        let selector = selector.trim();
        let chosen = selector
            .parse::<usize>()
            .ok()
            .and_then(|ix| picker.libraries.get(ix))
            .or_else(|| {
                picker
                    .libraries
                    .iter()
                    .find(|lib| lib.path == selector || lib.name == selector)
            })
            .filter(|lib| lib.available && quiet_repo_available(&lib.path))
            .map(|lib| lib.path.clone());
        if let Some(path) = chosen {
            picker.selected = Some(path);
            picker.manual = None;
            picker.manual_error = None;
            cx.notify();
        }
    }

    pub fn pick_quiet_repo_folder(&mut self, cx: &mut Context<Self>) {
        if self.quiet.repo_picker.is_none() {
            return;
        }
        cx.spawn(async move |this, cx| {
            let Some(path) = crate::pick::folder(crate::i18n::t("选择 Quiet 库文件夹")).await else {
                return;
            };
            let _ = this.update_in(cx, |this, _window, cx| {
                this.apply_quiet_repo_manual_selection(path, cx);
            });
        })
        .detach();
    }

    /// 手动选定 Quiet 库目录：只读校验真实 Quiet 结构，通过后才允许确认接入。
    pub fn apply_quiet_repo_manual_selection(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(picker) = &mut self.quiet.repo_picker else {
            return;
        };
        match validate_quiet_library_dir(&path) {
            Ok(selection) => {
                picker.selected = Some(selection.path.clone());
                picker.manual = Some(selection);
                picker.manual_error = None;
            }
            Err(message) => {
                picker.selected = None;
                picker.manual = None;
                picker.manual_error = Some(message);
            }
        }
        cx.notify();
    }

    /// 确认接入当前选中的 Quiet 库（自动发现或手选）；未选中或不可用时拒绝执行。
    pub fn confirm_quiet_repo_picker(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((name, path)) = self.quiet.repo_picker.as_ref().and_then(quiet_picker_selection)
        else {
            return;
        };
        self.import_quiet_repo(name, path, window, cx);
        self.quiet.repo_picker = None;
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
            crate::devtools::forget_named_rects_prefix("qrp:");
        }
        self.grid_focus.focus(window, cx);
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
        if let Some(existing) =
            crate::state::external_search::repo_path_kind_conflict(&self.quiet.repos, kind, &path)
        {
            let existing_label = crate::state::external_search::repo_kind_label(existing);
            let wanted_label = crate::state::external_search::repo_kind_label(kind);
            self.quiet.repo_picker = None;
            self.quiet.obsidian_picker = None;
            #[cfg(feature = "devtools")]
            {
                crate::devtools::forget_named_rects_prefix("qrp:");
                crate::devtools::forget_named_rects_prefix("obp:");
            }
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
        #[cfg(feature = "devtools")]
        {
            crate::devtools::forget_named_rects_prefix("qrp:");
            crate::devtools::forget_named_rects_prefix("obp:");
        }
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
            crate::i18n::tf(
                "已接入外部仓库「{label}」（只读，不改原文件）",
                &[("label", format!("{}", label))],
            )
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
            let Some(path) = crate::pick::folder(crate::i18n::t("选择要只读浏览的文件夹")).await
            else {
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
    pub fn remove_quiet_repo(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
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
        self.show_notice(crate::i18n::tf(
            "已移除外部仓库「{}」（仅断开挂载，磁盘原文件未改动）",
            &[("0", format!("{}", repo.name))],
        ));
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
        let s = ExportStyle::for_palette(p.is_dark);
        let loading = picker.loading;
        let has_cli = picker.bin.is_some();
        let error = picker.error.clone();
        let libraries = picker.libraries.clone();
        let selected = picker.selected.clone();
        let manual = picker.manual.clone();
        let manual_error = picker.manual_error.clone();
        let can_confirm = quiet_picker_selection(picker).is_some();

        let mut body = v_flex().w_full().gap(px(8.));
        if loading {
            body = body.child(connect_loading_row(
                &s,
                crate::i18n::t("正在读取 Quiet 库列表…"),
            ));
        } else {
            if let Some(message) = error {
                let hint = if has_cli {
                    message
                } else {
                    cli_missing_hint().to_string()
                };
                body = body.child(connect_error_block(&p, "qrp:error", &hint));
                let hover = self.hover_value("qrp:retry");
                let retry = connect_compact_button(
                    &s,
                    "qrp:retry",
                    crate::i18n::t("重新检测"),
                    hover,
                )
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("qrp:retry", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.retry_quiet_repo_picker(cx);
                }));
                body = body.child(h_flex().w_full().justify_end().child(retry));
            }
            if libraries.is_empty() {
                body = body.child(connect_empty_block(
                    &s,
                    fullfold_core::config::settings::ExternalRepoKind::Quiet,
                    crate::i18n::t("未检测到本机 Quiet 库"),
                    crate::i18n::t("可先在 Quiet 中打开或添加库，也可以手动选择库文件夹。"),
                ));
            } else {
                let mut list = v_flex().w_full().gap(px(2.));
                for (ix, lib) in libraries.iter().enumerate() {
                    let name = lib.name.clone();
                    let path = lib.path.clone();
                    let available = lib.available && quiet_repo_available(&path);
                    let imported = self.quiet_repo_imported(lib);
                    let active = selected.as_deref() == Some(path.as_str());
                    let key = format!("qrp:lib:{ix}");
                    let hover = self.hover_value(&key);
                    let mut row = h_flex()
                        .id(key.clone())
                        .h(px(ROW_H))
                        .px(px(10.))
                        .gap(px(10.))
                        .rounded(px(8.))
                        .bg(if active {
                            s.sel_bg
                        } else {
                            alpha_mul(s.hover, hover)
                        })
                        .items_center()
                        .when(!available, |d| d.opacity(0.55))
                        .child(icon_el(
                            IconName::Folder,
                            15.,
                            if active { s.accent } else if available { s.text2 } else { s.text3 },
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
                                                .text_color(s.text)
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
                                                    .bg(s.key_bg)
                                                    .text_size(px(10.))
                                                    .text_color(s.text2)
                                                    .child(crate::i18n::t("默认")),
                                            )
                                        })
                                        .when(!available, |d| {
                                            d.child(
                                                div()
                                                    .text_size(px(metrics::TEXT_BADGE))
                                                    .text_color(p.danger)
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
                                .bg(s.key_bg)
                                .text_size(px(10.))
                                .text_color(s.text2)
                                .child(crate::i18n::t("已在侧栏"))
                        }))
                        .when(active, |d| d.child(icon_el(IconName::Check, 14., s.accent)));
                    if available {
                        let path_click = path.clone();
                        row = row
                            .cursor_pointer()
                            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                this.set_hover_target(&key, if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if let Some(picker) = &mut this.quiet.repo_picker {
                                    picker.selected = Some(path_click.clone());
                                    picker.manual = None;
                                    picker.manual_error = None;
                                }
                                cx.notify();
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
                body = body.child(connect_list_card(&s).child(list));
            }
            if let Some(manual) = manual.as_ref().filter(|manual| {
                selected.as_deref() == Some(manual.path.as_str())
            }) {
                body = body.child(connect_selected_path_row(&s, &manual.name, &manual.path));
            }
            if let Some(err) = manual_error {
                body = body.child(connect_error_block(&p, "qrp:manual-error", &err));
            }
            let manual_hover = self.hover_value("qrp:manual");
            body = body.child(
                connect_manual_button(
                    &s,
                    "qrp:manual",
                    crate::i18n::t("手动选择文件夹…"),
                    manual_hover,
                )
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("qrp:manual", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.pick_quiet_repo_folder(cx);
                })),
            );
        }

        Some(self.render_connect_dialog(
            cx,
            ConnectDialogProps {
                target: ConnectDialogTarget::QuietRepo,
                kind: fullfold_core::config::settings::ExternalRepoKind::Quiet,
                title: crate::i18n::t("接入 Quiet 仓库").to_string(),
                hint: crate::i18n::t("选择一个本机 Quiet 库，作为侧栏的只读图库来源").to_string(),
                readonly_notice: crate::i18n::t(
                    "只读访问：不写入 Quiet 库，图片取自文档引用的原图。",
                )
                .to_string(),
                confirm_enabled: can_confirm,
            },
            body,
        ))
    }
}
