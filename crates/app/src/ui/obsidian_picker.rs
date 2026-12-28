//! 「接入 Obsidian 仓库」选择器：自动列出本机已登记且存在的 Obsidian 库，
//! 点选后确认接入，并保留手动选择库根目录的兜底入口。
//!
//! 只读：仅读取 `obsidian.json`、`.obsidian/app.json` 与目录元数据，绝不写入库内任何文件。
//! 视觉统一复用 `ui::quiet_modal` 的共享接入弹窗组件。

use std::path::{Path, PathBuf};

use fullfold_core::config::settings::ExternalRepoKind;
use fullfold_core::external_source::ObsidianVault;
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::AppView;
use crate::bg::Job;
use crate::palette::alpha_mul;
use crate::ui::quiet_gallery_view::quiet_repo_id;
use crate::ui::quiet_modal::{
    ConnectDialogProps, ConnectDialogTarget, ExportStyle, connect_empty_block,
    connect_error_block, connect_list_card, connect_loading_row, connect_manual_button,
    connect_selected_path_row,
};
use crate::ui::widgets::*;

const ROW_H: f32 = 58.0;

/// 选择器状态：库列表来自后台自动发现，只存本弹窗生命周期内。
pub(crate) struct ObsidianPicker {
    pub loading: bool,
    pub vaults: Vec<ObsidianVault>,
    /// 当前选中的库根路径（自动发现或手动选择的库根）。
    pub selected: Option<String>,
    /// 手动选择并通过 Obsidian 库结构校验的库。
    pub manual: Option<ObsidianVault>,
    /// 手动选择校验失败原因。
    pub manual_error: Option<String>,
}

/// 手动 Obsidian 库目录只读校验：必须是存在、可读且含 `.obsidian` 配置的库根目录；
/// 通过后由 `vault_from_root` 解析真实附件扫描根（不写盘、不当作普通目录）。
pub(crate) fn validate_obsidian_vault_folder(root: &Path) -> Result<ObsidianVault, String> {
    let meta = std::fs::symlink_metadata(root)
        .map_err(|_| crate::i18n::t("所选目录不存在，请重新选择").to_string())?;
    if !meta.is_dir() {
        return Err(crate::i18n::t("所选路径不是文件夹，请重新选择").to_string());
    }
    if std::fs::read_dir(root).is_err() {
        return Err(crate::i18n::t(
            "所选目录当前无法读取（可能权限不足或磁盘未连接），请检查后重试",
        )
        .to_string());
    }
    let canonical = fullfold_core::quiet_gallery::strip_verbatim_path(
        &std::fs::canonicalize(root)
            .map_err(|_| crate::i18n::t("所选目录不存在，请重新选择").to_string())?,
    );
    if !canonical.join(".obsidian").is_dir() {
        return Err(crate::i18n::t(
            "所选目录不是 Obsidian 库：缺少 .obsidian 配置文件夹，请选择库根目录",
        )
        .to_string());
    }
    Ok(fullfold_core::external_source::vault_from_root(canonical))
}

/// 当前选择能否接入：优先手动候选，其次自动发现且已存在的库。
pub(crate) fn obsidian_picker_selection(picker: &ObsidianPicker) -> Option<ObsidianVault> {
    let selected = picker.selected.as_deref()?;
    if let Some(manual) = picker
        .manual
        .as_ref()
        .filter(|vault| vault.root.display().to_string() == selected)
    {
        return Some(manual.clone());
    }
    picker
        .vaults
        .iter()
        .find(|vault| vault.root.display().to_string() == selected)
        .cloned()
}

impl AppView {
    /// `+` 菜单 →「Obsidian 仓库」：打开选择器并后台发现本机库。
    pub fn open_obsidian_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_transient_overlays();
        // 菜单行点击后焦点随菜单移除，先交还根层保证 Esc 立即关闭。
        self.grid_focus.focus(window, cx);
        if self.quiet.repo_picker.take().is_some() {
            #[cfg(feature = "devtools")]
            {
                crate::devtools::forget_named_rects_prefix("qrp:");
            }
        }
        #[cfg(feature = "devtools")]
        crate::devtools::forget_named_rects_prefix("obp:");
        self.quiet.obsidian_picker = Some(ObsidianPicker {
            loading: true,
            vaults: Vec::new(),
            selected: None,
            manual: None,
            manual_error: None,
        });
        self.bg.send(Job::ObsidianLoadVaults);
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    pub fn close_obsidian_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.quiet.obsidian_picker.take().is_some() {
            #[cfg(feature = "devtools")]
            {
                self.dev_dirty = true;
                crate::devtools::forget_named_rects_prefix("obp:");
            }
            self.grid_focus.focus(window, cx);
            cx.notify();
        }
    }

    /// 自动发现结果落地。
    pub fn handle_obsidian_vaults(&mut self, vaults: Vec<ObsidianVault>) {
        let Some(picker) = &mut self.quiet.obsidian_picker else {
            return;
        };
        picker.loading = false;
        picker.vaults = vaults;
        if let Some(selected) = picker.selected.clone() {
            let in_auto = picker
                .vaults
                .iter()
                .any(|vault| vault.root.display().to_string() == selected);
            let is_manual = picker
                .manual
                .as_ref()
                .is_some_and(|vault| vault.root.display().to_string() == selected);
            if !in_auto && !is_manual {
                picker.selected = None;
            }
        }
    }

    /// 选中自动发现的一个库（点选后需点「接入」确认）。
    pub(crate) fn select_obsidian_picker(&mut self, selector: &str, cx: &mut Context<Self>) {
        let Some(picker) = &mut self.quiet.obsidian_picker else {
            return;
        };
        let selector = selector.trim();
        let chosen = selector
            .parse::<usize>()
            .ok()
            .and_then(|ix| picker.vaults.get(ix))
            .or_else(|| {
                picker.vaults.iter().find(|vault| {
                    vault.root.display().to_string() == selector || vault.name == selector
                })
            })
            .map(|vault| vault.root.display().to_string());
        if let Some(root) = chosen {
            picker.selected = Some(root);
            picker.manual = None;
            picker.manual_error = None;
            cx.notify();
        }
    }

    /// 确认接入当前选中的 Obsidian 库（自动发现或手选）。
    pub fn confirm_obsidian_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(vault) = self
            .quiet
            .obsidian_picker
            .as_ref()
            .and_then(obsidian_picker_selection)
        else {
            return;
        };
        self.import_obsidian_vault(vault, window, cx);
    }

    /// 选中一个库：挂载库根（扫描时再解析附件目录），去重后切过去。
    pub fn import_obsidian_vault(
        &mut self,
        vault: ObsidianVault,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.import_external_repo(
            ExternalRepoKind::Obsidian,
            vault.name,
            vault.root.display().to_string(),
            window,
            cx,
        );
        self.quiet.obsidian_picker = None;
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
            crate::devtools::forget_named_rects_prefix("obp:");
        }
        self.grid_focus.focus(window, cx);
        cx.notify();
    }

    /// 兜底：手动选择一个 Obsidian 库文件夹（校验 `.obsidian` 结构并解析附件目录）。
    pub fn pick_obsidian_vault_folder(&mut self, cx: &mut Context<Self>) {
        if self.quiet.obsidian_picker.is_none() {
            return;
        }
        cx.spawn(async move |this, cx| {
            let Some(path) = crate::pick::folder(crate::i18n::t("选择 Obsidian 库文件夹")).await else {
                return;
            };
            let _ = this.update_in(cx, |this, _window, cx| {
                this.apply_obsidian_manual_selection(path, cx);
            });
        })
        .detach();
    }

    /// 手动选定 Obsidian 库根：只读校验通过后挂起候选，等待「接入」确认。
    pub fn apply_obsidian_manual_selection(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(picker) = &mut self.quiet.obsidian_picker else {
            return;
        };
        match validate_obsidian_vault_folder(&path) {
            Ok(vault) => {
                picker.selected = Some(vault.root.display().to_string());
                picker.manual = Some(vault);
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

    /// 某个库是否已挂载（按库根路径 id 判定）。
    fn obsidian_vault_imported(&self, vault: &ObsidianVault) -> bool {
        let id = quiet_repo_id(&vault.root.display().to_string());
        self.quiet.repos.iter().any(|repo| repo.id == id)
    }

    pub fn render_obsidian_picker(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let picker = self.quiet.obsidian_picker.as_ref()?;
        let p = self.palette;
        let s = ExportStyle::for_palette(p.is_dark);
        let loading = picker.loading;
        let vaults = picker.vaults.clone();
        let selected = picker.selected.clone();
        let manual = picker.manual.clone();
        let manual_error = picker.manual_error.clone();
        let can_confirm = obsidian_picker_selection(picker).is_some();

        let mut body = v_flex().w_full().gap(px(8.));
        if loading {
            body = body.child(connect_loading_row(
                &s,
                crate::i18n::t("正在读取本机 Obsidian 库…"),
            ));
        } else {
            if vaults.is_empty() {
                body = body.child(connect_empty_block(
                    &s,
                    ExternalRepoKind::Obsidian,
                    crate::i18n::t("未检测到本机 Obsidian 库"),
                    crate::i18n::t("可先在 Obsidian 中打开一个库，也可以手动选择库文件夹。"),
                ));
            } else {
                let mut list = v_flex().w_full().gap(px(2.));
                for (ix, vault) in vaults.iter().enumerate() {
                    let name = vault.name.clone();
                    let root = vault.root.display().to_string();
                    // 自动发现阶段已过滤掉不存在的目录；render 每帧不再同步 is_dir()/读 app.json。
                    let imported = self.obsidian_vault_imported(vault);
                    let active = selected.as_deref() == Some(root.as_str());
                    let attachment = if vault.attachment_missing {
                        vault
                            .attachment_folder
                            .as_deref()
                            .map(|raw| {
                                crate::i18n::tf(
                                    "附件目录「{raw}」未找到 · 将扫描整个库",
                                    &[("raw", format!("{}", raw))],
                                )
                            })
                            .unwrap_or_else(|| crate::i18n::t("整个库").to_string())
                    } else if let Some(rel) = vault.attachment_rel() {
                        crate::i18n::tf("素材/附件目录 · {rel}", &[("rel", format!("{}", rel))])
                    } else {
                        crate::i18n::t("未配置附件目录 · 扫描整个库").to_string()
                    };
                    // 同名库（不同路径）必须各自有独立元素 ID，避免 hover/点击串行。
                    let key = format!("obp:vault:{ix}");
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
                        .child(
                            div()
                                .flex_shrink_0()
                                .w(px(30.))
                                .h(px(30.))
                                .rounded(px(8.))
                                .bg(s.key_bg)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(obsidian_icon(
                                    16.,
                                    if active {
                                        s.accent
                                    } else {
                                        crate::ui::quiet_gallery_view::external_repo_color(
                                            ExternalRepoKind::Obsidian,
                                            None,
                                            &root,
                                        )
                                    },
                                )),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w(px(0.))
                                .gap(px(2.))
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
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(s.text3)
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .child(attachment),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(s.text3)
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .child(root.clone()),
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
                    let root_click = root.clone();
                    row = row
                        .cursor_pointer()
                        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                            this.set_hover_target(&key, if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if let Some(picker) = &mut this.quiet.obsidian_picker {
                                picker.selected = Some(root_click.clone());
                                picker.manual = None;
                                picker.manual_error = None;
                            }
                            cx.notify();
                        }));
                    #[cfg(feature = "devtools")]
                    if ix == 0 {
                        row = row.child(crate::devtools::rect_probe(
                            self.devtools_hub.rects.obsidian_picker_first.clone(),
                        ));
                    }
                    list = list.child(row);
                }
                body = body.child(connect_list_card(&s).child(list));
            }
            let manual_root = manual.as_ref().map(|vault| vault.root.display().to_string());
            if let Some(vault) = manual
                .as_ref()
                .filter(|_| selected.as_deref() == manual_root.as_deref())
            {
                body = body.child(connect_selected_path_row(
                    &s,
                    &vault.name,
                    &vault.root.display().to_string(),
                ));
            }
            if let Some(err) = manual_error {
                body = body.child(connect_error_block(&p, "obp:manual-error", &err));
            }
            let manual_hover = self.hover_value("obp:manual");
            body = body.child(
                connect_manual_button(
                    &s,
                    "obp:manual",
                    crate::i18n::t("手动选择文件夹…"),
                    manual_hover,
                )
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("obp:manual", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.pick_obsidian_vault_folder(cx);
                })),
            );
        }

        Some(self.render_connect_dialog(
            cx,
            ConnectDialogProps {
                target: ConnectDialogTarget::Obsidian,
                kind: ExternalRepoKind::Obsidian,
                title: crate::i18n::t("接入 Obsidian 仓库").to_string(),
                hint: crate::i18n::t("自动定位库内默认素材/附件目录，只读浏览").to_string(),
                readonly_notice: crate::i18n::t(
                    "只读访问：仅读取图片，绝不写入、修改或删除库内原文件。",
                )
                .to_string(),
                confirm_enabled: can_confirm,
            },
            body,
        ))
    }
}
