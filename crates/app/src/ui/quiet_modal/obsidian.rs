//! 统一导出弹窗的 Obsidian 目标：库列表、子文件夹选择/搜索/新建与导出控制。

use super::*;
use fullfold_core::external_source::ObsidianVault;

/// 导出目标：Quiet 与 Obsidian 共用同一套弹窗外壳与状态机。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExportTarget {
    Quiet,
    Obsidian,
}

impl ExportTarget {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            ExportTarget::Quiet => "quiet",
            ExportTarget::Obsidian => "obsidian",
        }
    }

    pub(crate) fn from_str(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "quiet" => Some(ExportTarget::Quiet),
            "obsidian" | "ob" => Some(ExportTarget::Obsidian),
            _ => None,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            ExportTarget::Quiet => "Quiet",
            ExportTarget::Obsidian => "Obsidian",
        }
    }
}

/// Obsidian 目标的弹窗内状态（只存弹窗生命周期内）。
pub(crate) struct ObsidianExportState {
    pub loading_vaults: bool,
    pub vaults: Vec<ObsidianVault>,
    pub selected_vault_root: String,
    pub folders: Vec<String>,
    pub selected_folder: String,
    pub loading_folders: bool,
    pub folder_picker_open: bool,
    pub vault_menu_open: bool,
    pub search_input: Entity<InputState>,
    pub search_text: String,
    pub search_focused: bool,
    pub new_folder_input: Option<(Entity<InputState>, Subscription)>,
    pub pending_new_folder_name: Option<String>,
    pub creating_folder: bool,
    pub error: Option<String>,
}

impl ObsidianExportState {
    pub(crate) fn new(search_input: Entity<InputState>) -> Self {
        Self {
            loading_vaults: false,
            vaults: Vec::new(),
            selected_vault_root: String::new(),
            folders: Vec::new(),
            selected_folder: String::new(),
            loading_folders: false,
            folder_picker_open: false,
            vault_menu_open: false,
            search_input,
            search_text: String::new(),
            search_focused: false,
            new_folder_input: None,
            pending_new_folder_name: None,
            creating_folder: false,
            error: None,
        }
    }

    pub(crate) fn selected_vault(&self) -> Option<&ObsidianVault> {
        let want = self.selected_vault_root.trim();
        if want.is_empty() {
            return None;
        }
        self.vaults
            .iter()
            .find(|v| v.root.to_string_lossy() == want)
    }
}

/// 库内子文件夹搜索：大小写不敏感，空词返回全量。
pub(crate) fn filtered_folders(folders: &[String], query: &str) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    folders
        .iter()
        .enumerate()
        .filter(|(_, f)| q.is_empty() || f.to_lowercase().contains(&q))
        .map(|(i, _)| i)
        .collect()
}

/// 附件目录提示文案：直接复用核心解析，保证与实际落盘目录一致。
pub(crate) fn attachment_hint(vault: Option<&ObsidianVault>, note_folder: &str) -> String {
    let Some(vault) = vault else {
        return crate::i18n::t("选择库后将自动解析默认附件目录").to_string();
    };
    #[cfg(not(target_family = "wasm"))]
    {
        let note_dir = fullfold_core::obsidian_export::safe_vault_subdir(&vault.root, note_folder)
            .unwrap_or_else(|_| vault.root.clone());
        let dest = fullfold_core::obsidian_export::resolve_attachment_dir(
            &vault.root,
            &note_dir,
            vault.attachment_raw.as_deref(),
        );
        let rel = dest
            .strip_prefix(&vault.root)
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        if rel.is_empty() {
            crate::i18n::t("配图将放入库根目录").to_string()
        } else if vault.attachment_missing
            && vault.attachment_folder.as_deref() == Some(rel.as_str())
        {
            crate::i18n::tf("配图将放入默认附件目录：{rel}/（尚未创建，导出时自动创建）", &[("rel", format!("{}", rel))])
        } else {
            crate::i18n::tf("配图将自动放入默认附件目录：{rel}/", &[("rel", format!("{}", rel))])
        }
    }
    #[cfg(target_family = "wasm")]
    {
        let _ = note_folder;
        if let Some(rel) = vault.attachment_rel() {
            crate::i18n::tf("配图将自动放入默认附件目录：{rel}/", &[("rel", format!("{}", rel))])
        } else {
            crate::i18n::t("配图将放入库内默认附件位置").to_string()
        }
    }
}


impl AppView {
    pub(super) fn render_obsidian_target_card(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let q = self.quiet_integration.quiet_dialog.as_ref()?;
        let p = self.palette;
        let loading_vaults = q.obsidian.loading_vaults;
        let vaults = q.obsidian.vaults.clone();
        let selected_root = q.obsidian.selected_vault_root.clone();
        let selected_folder = q.obsidian.selected_folder.clone();
        let folders = q.obsidian.folders.clone();
        let loading_folders = q.obsidian.loading_folders;
        let picker_open = q.obsidian.folder_picker_open;
        let vault_menu_open = q.obsidian.vault_menu_open;
        let search_text = q.obsidian.search_text.clone();
        let search_input = q.obsidian.search_input.clone();
        let new_folder_inp = q.obsidian.new_folder_input.as_ref().map(|(i, _)| i.clone());
        let creating = q.obsidian.creating_folder;
        let ob_error = q.obsidian.error.clone();
        let exporting = q.exporting;

        let selected_vault = vaults
            .iter()
            .find(|v| !selected_root.is_empty() && v.root.to_string_lossy() == selected_root)
            .cloned();
        let selected_name = selected_vault
            .as_ref()
            .map(|v| v.name.clone())
            .unwrap_or_default();
        let search_kw = normalize_query(&search_text);
        let indices = filtered_folders(&folders, &search_kw);

        let mut card = v_flex()
            .flex_shrink_0()
            .rounded(px(RADIUS_CARD))
            .bg(p.subtle)
            .border_1()
            .border_color(p.divider)
            .p(px(11.))
            .gap(px(8.));

        if let Some(err) = ob_error {
            card = card.child(
                div()
                    .text_size(px(11.5))
                    .line_height(relative(1.5))
                    .text_color(p.danger)
                    .child(err),
            );
        }

        // ---- 目标仓库行 ----
        let vault_hover = self.hover_value("oe:vault-select");
        let vault_label = if loading_vaults {
            crate::i18n::t("正在读取本机 Obsidian 库…").to_string()
        } else if selected_name.is_empty() {
            crate::i18n::t("选择 Obsidian 库").to_string()
        } else {
            selected_name.clone()
        };
        let can_open_vault = !loading_vaults && !vaults.is_empty() && !exporting;
        let mut vault_row = h_flex()
            .items_center()
            .gap(px(10.))
            .child(
                div()
                    .flex_shrink_0()
                    .w(px(62.))
                    .text_size(px(12.))
                    .text_color(p.text_secondary)
                    .child(crate::i18n::t("目标仓库")),
            );
        #[allow(unused_mut)]
        let mut select = h_flex()
            .id("oe:vault-select")
            .flex_1()
            .min_w(px(0.))
            .h(px(30.))
            .px(px(9.))
            .gap(px(6.))
            .rounded(px(RADIUS_CONTROL))
            .bg(if vault_hover > 0.01 && can_open_vault {
                alpha_mul(p.hover, vault_hover)
            } else {
                p.canvas
            })
            .border_1()
            .border_color(p.border)
            .items_center()
            .when(can_open_vault, |d| d.cursor_pointer())
            .child(obsidian_icon(
                13.,
                if selected_vault.is_some() {
                    gpui_kit::rgb(0x8b5cf6).into()
                } else {
                    p.text_tertiary
                },
            ))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if selected_vault.is_some() && !loading_vaults {
                        p.text
                    } else {
                        p.text_tertiary
                    })
                    .child(vault_label),
            )
            .child(icon_el(IconName::ChevronDown, 12., p.text_tertiary))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("oe:vault-select", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .when(can_open_vault, |d| {
                d.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    if let Some(q) = &mut this.quiet_integration.quiet_dialog {
                        if q.exporting {
                            return;
                        }
                        q.obsidian.vault_menu_open = !q.obsidian.vault_menu_open;
                        q.obsidian.folder_picker_open = false;
                    }
                    cx.notify();
                }))
            });
        #[cfg(feature = "devtools")]
        {
            select = select.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.quiet_lib_select.clone(),
            ));
        }
        vault_row = vault_row.child(select);
        card = card.child(vault_row);

        if vault_menu_open && can_open_vault {
            let mut menu = v_flex()
                .w_full()
                .p(px(4.))
                .gap(px(2.))
                .max_h(px(150.))
                .overflow_y_scrollbar()
                .rounded(px(RADIUS_CONTROL))
                .bg(p.raised)
                .border_1()
                .border_color(p.border);
            for (ix, vault) in vaults.iter().enumerate() {
                let root = vault.root.to_string_lossy().into_owned();
                let active = root == selected_root;
                let key = format!("oe:vault:{ix}");
                let hover = self.hover_value(&key);
                let root2 = root.clone();
                let row = h_flex()
                    .id(key.clone())
                    .h(px(30.))
                    .px(px(8.))
                    .gap(px(6.))
                    .rounded(px(RADIUS_CHIP))
                    .bg(if active {
                        p.accent_soft
                    } else {
                        alpha_mul(p.hover, hover)
                    })
                    .items_center()
                    .cursor_pointer()
                    .child(icon_el(IconName::Folder, 13., p.text_secondary))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(12.5))
                            .text_color(p.text)
                            .child(format!("{} · {}", vault.name, root)),
                    )
                    .when(active, |d| d.child(icon_el(IconName::Check, 12., p.accent)))
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(&key, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.select_export_obsidian_vault(root2.clone(), cx);
                    }));
                menu = menu.child(row);
            }
            card = card.child(menu);
        }

        if loading_vaults {
            card = card.child(
                h_flex()
                    .gap(px(6.))
                    .items_center()
                    .child(icon_el(IconName::LoaderCircle, 13., p.text_tertiary))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(p.text_tertiary)
                            .child(crate::i18n::t("正在读取本机 Obsidian 库…")),
                    ),
            );
        } else if vaults.is_empty() {
            let manual_h = self.hover_value("oe:manual");
            let retry_h = self.hover_value("oe:retry");
            card = card.child(
                v_flex()
                    .w_full()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .line_height(relative(1.5))
                            .text_color(p.text_tertiary)
                            .child(crate::i18n::t("没有发现本机 Obsidian 库，可先在 Obsidian 打开一个库，或手动选择库文件夹。")),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.))
                            .child(
                                text_button(&p, "oe:manual", TextButtonKind::Secondary, manual_h)
                                    .h(px(28.))
                                    .px(px(10.))
                                    .cursor_pointer()
                                    .child(crate::i18n::t("手动选择文件夹…"))
                                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                        this.set_hover_target("oe:manual", if *h { 1. } else { 0. });
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.pick_obsidian_vault_for_export(cx);
                                    })),
                            )
                            .child(
                                text_button(&p, "oe:retry", TextButtonKind::Secondary, retry_h)
                                    .h(px(28.))
                                    .px(px(10.))
                                    .cursor_pointer()
                                    .child(crate::i18n::t("重新检测"))
                                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                        this.set_hover_target("oe:retry", if *h { 1. } else { 0. });
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.reload_obsidian_vaults(cx);
                                    })),
                            ),
                    ),
            );
        }

        // ---- 存放目录行 ----
        let folder_hover = self.hover_value("oe:folder-select");
        let can_pick_folder =
            selected_vault.is_some() && !loading_vaults && !exporting;
        let folder_text = if selected_folder.trim().is_empty() {
            crate::i18n::t("库根目录").to_string()
        } else {
            selected_folder.clone()
        };
        #[allow(unused_mut)]
        let mut folder_select = h_flex()
            .id("oe:folder-select")
            .flex_1()
            .min_w(px(0.))
            .h(px(30.))
            .px(px(9.))
            .gap(px(6.))
            .rounded(px(RADIUS_CONTROL))
            .bg(if folder_hover > 0.01 && can_pick_folder {
                alpha_mul(p.hover, folder_hover)
            } else {
                p.canvas
            })
            .border_1()
            .border_color(p.border)
            .items_center()
            .when(can_pick_folder, |d| d.cursor_pointer())
            .child(icon_el(IconName::Folder, 13., p.text_secondary))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if can_pick_folder { p.text } else { p.text_tertiary })
                    .child(folder_text),
            )
            .child(icon_el(IconName::ChevronDown, 12., p.text_tertiary))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("oe:folder-select", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .when(can_pick_folder, |d| {
                d.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    if let Some(q) = &mut this.quiet_integration.quiet_dialog {
                        if q.exporting {
                            return;
                        }
                        q.obsidian.folder_picker_open = !q.obsidian.folder_picker_open;
                        q.obsidian.vault_menu_open = false;
                    }
                    cx.notify();
                }))
            });
        #[cfg(feature = "devtools")]
        {
            folder_select = folder_select.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.quiet_search.clone(),
            ));
        }
        card = card.child(
            h_flex()
                .items_center()
                .gap(px(10.))
                .child(
                    div()
                        .flex_shrink_0()
                        .w(px(62.))
                        .text_size(px(12.))
                        .text_color(p.text_secondary)
                        .child(crate::i18n::t("存放目录")),
                )
                .child(folder_select),
        );

        // ---- 展开的存放目录选择 / 搜索 / 新建 ----
        if picker_open && can_pick_folder {
            let mut panel = v_flex()
                .w_full()
                .gap(px(6.))
                .p(px(8.))
                .rounded(px(RADIUS_CONTROL))
                .bg(p.canvas)
                .border_1()
                .border_color(p.border);

            let clear_h = self.hover_value("oe:search-clear");
            let new_h = self.hover_value("oe:new-folder");
            let mut search_row = h_flex()
                .relative()
                .flex_1()
                .min_w(px(0.))
                .h(px(30.))
                .px(px(8.))
                .gap(px(6.))
                .rounded(px(RADIUS_CONTROL))
                .bg(p.subtle)
                .border_1()
                .border_color(p.divider)
                .items_center()
                .child(icon_el(IconName::Search, 12., p.text_tertiary))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .child(Input::new(&search_input).appearance(false)),
                );
            if !search_kw.is_empty() {
                search_row = search_row.child(
                    div()
                        .id("oe:search-clear")
                        .w(px(18.))
                        .h(px(18.))
                        .rounded(px(RADIUS_CHIP))
                        .bg(alpha_mul(p.hover, clear_h))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .child(icon_el(IconName::X, 10., p.text_tertiary))
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("oe:search-clear", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            if let Some(q) = &mut this.quiet_integration.quiet_dialog {
                                if q.exporting {
                                    return;
                                }
                                q.obsidian.search_text.clear();
                                let input = q.obsidian.search_input.clone();
                                input.update(cx, |st, cx| st.set_value("", window, cx));
                            }
                            cx.notify();
                        })),
                );
            }
            let new_btn = div()
                .id("oe:new-folder")
                .flex_shrink_0()
                .h(px(30.))
                .px(px(9.))
                .gap(px(4.))
                .rounded(px(RADIUS_CONTROL))
                .bg(alpha_mul(p.hover, new_h))
                .flex()
                .items_center()
                .gap(px(4.))
                .cursor_pointer()
                .text_size(px(11.5))
                .text_color(p.text_secondary)
                .child(icon_el(IconName::FolderPlus, 12., p.text_secondary))
                .child(crate::i18n::t("新建子文件夹"))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("oe:new-folder", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.start_obsidian_new_folder_input(window, cx);
                }));
            panel = panel.child(
                h_flex()
                    .gap(px(6.))
                    .items_center()
                    .child(search_row)
                    .child(new_btn),
            );

            if let Some(nf_inp) = new_folder_inp {
                let parent_ctx = if selected_folder.trim().is_empty() {
                    crate::i18n::t("在库根目录新建子文件夹").to_string()
                } else {
                    crate::i18n::tf("在「{}」下新建子文件夹", &[("0", format!("{}", selected_folder))])
                };
                let confirm_h = self.hover_value("oe:nf-confirm");
                let cancel_h = self.hover_value("oe:nf-cancel");
                let confirm_label = if creating { crate::i18n::t("创建中…") } else { crate::i18n::t("确认") };
                let confirm = text_button(&p, "oe:nf-confirm", TextButtonKind::Secondary, confirm_h)
                    .h(px(28.))
                    .px(px(10.))
                    .when(!creating && !exporting, |d| d.cursor_pointer())
                    .when(creating || exporting, |d| {
                        d.bg(p.hover).border_color(p.border).text_color(p.text_tertiary)
                    })
                    .child(confirm_label)
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("oe:nf-confirm", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.submit_obsidian_new_folder(cx);
                    }));
                let cancel = text_button(&p, "oe:nf-cancel", TextButtonKind::Secondary, cancel_h)
                    .h(px(28.))
                    .px(px(10.))
                    .cursor_pointer()
                    .child(crate::i18n::t("取消"))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("oe:nf-cancel", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.cancel_obsidian_new_folder();
                        cx.notify();
                    }));
                panel = panel.child(
                    v_flex()
                        .w_full()
                        .gap(px(6.))
                        .p(px(8.))
                        .rounded(px(RADIUS_CONTROL))
                        .bg(p.subtle)
                        .border_1()
                        .border_color(p.divider)
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(p.text_tertiary)
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(parent_ctx),
                        )
                        .child(
                            h_flex()
                                .gap(px(6.))
                                .items_center()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .child(Input::new(&nf_inp).small()),
                                )
                                .child(confirm)
                                .child(cancel),
                        ),
                );
            }

            if loading_folders {
                panel = panel.child(
                    h_flex()
                        .h(px(84.))
                        .w_full()
                        .items_center()
                        .justify_center()
                        .gap(px(6.))
                        .child(icon_el(IconName::LoaderCircle, 13., p.text_tertiary))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(p.text_tertiary)
                                .child(crate::i18n::t("正在读取库内文件夹…")),
                        ),
                );
            } else {
                let mut list = v_flex()
                    .w_full()
                    .max_h(px(168.))
                    .gap(px(1.))
                    .overflow_y_scrollbar();
                let root_active = selected_folder.trim().is_empty();
                let root_key = "oe:fld:root".to_string();
                let root_h = self.hover_value(&root_key);
                list = list.child(
                    h_flex()
                        .id(root_key.clone())
                        .h(px(28.))
                        .px(px(8.))
                        .gap(px(6.))
                        .rounded(px(RADIUS_CHIP))
                        .bg(if root_active {
                            p.accent_soft
                        } else {
                            alpha_mul(p.hover, root_h)
                        })
                        .items_center()
                        .cursor_pointer()
                        .child(icon_el(
                            IconName::Folders,
                            12.,
                            if root_active { p.accent } else { p.text_secondary },
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px(12.))
                                .text_color(p.text)
                                .child(crate::i18n::t("库根目录")),
                        )
                        .when(root_active, |d| d.child(icon_el(IconName::Check, 12., p.accent)))
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("oe:fld:root", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.pick_obsidian_folder(String::new(), cx);
                        })),
                );
                if indices.is_empty() {
                    list = list.child(
                        div()
                            .h(px(56.))
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(11.5))
                            .text_color(p.text_tertiary)
                            .child(crate::i18n::t("未找到匹配的子文件夹")),
                    );
                }
                for ix in indices {
                    let path = folders[ix].clone();
                    let active = selected_folder == path;
                    let key = format!("oe:fld:{path}");
                    let h = self.hover_value(&key);
                    let path2 = path.clone();
                    list = list.child(
                        h_flex()
                            .id(key.clone())
                            .h(px(28.))
                            .px(px(8.))
                            .gap(px(6.))
                            .rounded(px(RADIUS_CHIP))
                            .bg(if active {
                                p.accent_soft
                            } else {
                                alpha_mul(p.hover, h)
                            })
                            .items_center()
                            .cursor_pointer()
                            .child(icon_el(
                                IconName::Folder,
                                12.,
                                if active { p.accent } else { p.text_secondary },
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_size(px(12.))
                                    .text_color(p.text)
                                    .child(path.clone()),
                            )
                            .when(active, |d| d.child(icon_el(IconName::Check, 12., p.accent)))
                            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                this.set_hover_target(&key, if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.pick_obsidian_folder(path2.clone(), cx);
                            })),
                    );
                }
                panel = panel.child(list);
            }
            card = card.child(panel);
        }

        // ---- 附件目录提示 ----
        card = card.child(
            div()
                .text_size(px(11.))
                .text_color(p.text_tertiary)
                .child(attachment_hint(
                    selected_vault.as_ref(),
                    &selected_folder,
                )),
        );

        Some(card)
    }
}
