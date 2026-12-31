//! 统一导出弹窗的 Obsidian 目标：库列表、子文件夹行内选择/搜索与导出控制。

use super::fields::*;
use super::folder_tree::{
    build_folder_tree_rows, folder_row_indent, obsidian_folder_tree_items, toggle_folder_node,
    FOLDER_TREE_ROOT_INDENT,
};
use super::theme::ExportStyle;
use super::*;
use fullfold_core::external_source::ObsidianVault;

/// 导出目标：Quiet、Obsidian、自选文件夹与 A4 PDF 共用同一套弹窗外壳与状态机。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExportTarget {
    Quiet,
    Obsidian,
    Folder,
    Pdf,
}

impl ExportTarget {
    pub(crate) const ALL: [Self; 4] =
        [Self::Quiet, Self::Obsidian, Self::Folder, Self::Pdf];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            ExportTarget::Quiet => "quiet",
            ExportTarget::Obsidian => "obsidian",
            ExportTarget::Folder => "folder",
            ExportTarget::Pdf => "pdf",
        }
    }

    pub(crate) fn from_str(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "quiet" => Some(ExportTarget::Quiet),
            "obsidian" | "ob" => Some(ExportTarget::Obsidian),
            "folder" | "local" | "dir" => Some(ExportTarget::Folder),
            "pdf" | "a4" | "a4-pdf" => Some(ExportTarget::Pdf),
            _ => None,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            ExportTarget::Quiet => "Quiet",
            ExportTarget::Obsidian => "Obsidian",
            ExportTarget::Folder => crate::i18n::t("自选文件夹"),
            ExportTarget::Pdf => "PDF",
        }
    }

    pub(crate) fn index(self) -> usize {
        match self {
            ExportTarget::Quiet => 0,
            ExportTarget::Obsidian => 1,
            ExportTarget::Folder => 2,
            ExportTarget::Pdf => 3,
        }
    }

    pub(crate) fn step(self, delta: isize) -> Self {
        let len = Self::ALL.len() as isize;
        let next = (self.index() as isize + delta).rem_euclid(len) as usize;
        Self::ALL[next]
    }
}

/// 重名 Obsidian 仓库的次级区分：仅当存在 ≥2 个完全重名库时，追加最后一级父目录名；
/// 唯一名称一律返回 `None`，列表只显示干净库名。
pub(crate) fn obsidian_vault_parent_suffix(
    vaults: &[ObsidianVault],
    vault: &ObsidianVault,
) -> Option<String> {
    let duplicate = vaults.iter().filter(|v| v.name == vault.name).count() > 1;
    if !duplicate {
        return None;
    }
    vault
        .root
        .parent()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
}

/// Obsidian 目标的弹窗内状态（只存弹窗生命周期内）。
pub(crate) struct ObsidianExportState {
    pub loading_vaults: bool,
    pub vaults: Vec<ObsidianVault>,
    pub selected_vault_root: String,
    pub folders: Vec<String>,
    pub selected_folder: String,
    /// 目录树中用户手动翻转默认展开态的节点 key。
    pub folder_toggled: std::collections::HashSet<String>,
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
            folder_toggled: std::collections::HashSet::new(),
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
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn filtered_folders(folders: &[String], query: &str) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    folders
        .iter()
        .enumerate()
        .filter(|(_, f)| q.is_empty() || f.to_lowercase().contains(&q))
        .map(|(i, _)| i)
        .collect()
}

/// 附件目录提示文案：直接复用核心解析，保证与实际落盘目录一致（紧凑单行）。
pub(crate) fn attachment_hint(vault: Option<&ObsidianVault>, note_folder: &str) -> String {
    let Some(vault) = vault else {
        return crate::i18n::t("配图自动存入附件目录/").to_string();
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
            crate::i18n::t("配图自动存入库根目录").to_string()
        } else {
            crate::i18n::tf("配图自动存入 {rel}/", &[("rel", format!("{}", rel))])
        }
    }
    #[cfg(target_family = "wasm")]
    {
        let _ = note_folder;
        if let Some(rel) = vault.attachment_rel() {
            crate::i18n::tf("配图自动存入 {rel}/", &[("rel", format!("{}", rel))])
        } else {
            crate::i18n::t("配图自动存入附件目录/").to_string()
        }
    }
}

impl AppView {
    pub(super) fn render_obsidian_target_card(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let q = self.quiet_integration.quiet_dialog.as_ref()?;
        let p = self.palette;
        let s = ExportStyle::for_palette(p.is_dark);
        let loading_vaults = q.obsidian.loading_vaults;
        let vaults = q.obsidian.vaults.clone();
        let selected_root = q.obsidian.selected_vault_root.clone();
        let selected_folder = q.obsidian.selected_folder.clone();
        let folders = q.obsidian.folders.clone();
        let loading_folders = q.obsidian.loading_folders;
        let picker_open = q.obsidian.folder_picker_open;
        let vault_menu_open = q.obsidian.vault_menu_open;
        let search_text = q.obsidian.search_text.clone();
        let search_focused = q.obsidian.search_focused;
        let folder_toggled = q.obsidian.folder_toggled.clone();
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

        let mut rows = v_flex().w_full().flex_shrink_0();

        if let Some(err) = ob_error {
            rows = rows.child(
                div()
                    .py(px(8.))
                    .text_size(px(11.5))
                    .line_height(relative(1.5))
                    .text_color(p.danger)
                    .child(err),
            );
        }

        // ---- 第 1 行：目标仓库 ----
        let vault_hover = self.hover_value("oe:vault-select");
        let vault_label = if loading_vaults {
            crate::i18n::t("正在读取本机 Obsidian 库…").to_string()
        } else if selected_name.is_empty() {
            crate::i18n::t("选择 Obsidian 库").to_string()
        } else {
            selected_name.clone()
        };
        let can_open_vault = !loading_vaults && !vaults.is_empty() && !exporting;
        let vault_open = vault_menu_open && !exporting;
        let mut select = trigger_shell(
            &s,
            "oe:vault-select",
            vault_open,
            can_open_vault,
            vault_hover,
        )
        .child(trigger_main(
            &s,
            brand_icon(
                ExportTarget::Obsidian,
                if selected_vault.is_some() && !loading_vaults {
                    s.obsidian
                } else {
                    s.text3
                },
            ),
            vault_label,
            !(selected_vault.is_some() && !loading_vaults),
        ))
        .child(trigger_side().child(trigger_chevron(&s, vault_open)))
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("oe:vault-select", if *h { 1. } else { 0. });
            cx.notify();
        }))
        .when(can_open_vault, |d| {
            d.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if let Some(qd) = &mut this.quiet_integration.quiet_dialog {
                    if qd.exporting {
                        return;
                    }
                    qd.obsidian.vault_menu_open = !qd.obsidian.vault_menu_open;
                    qd.obsidian.folder_picker_open = false;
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
        let mut row1 = form_row(&s, crate::i18n::t("目标仓库"), select);

        if vault_open && can_open_vault {
            let mut list = popover_list();
            for (ix, vault) in vaults.iter().enumerate() {
                let root = vault.root.to_string_lossy().into_owned();
                let active = root == selected_root;
                let key = format!("oe:vault:{ix}");
                let hover = self.hover_value(&key);
                let root2 = root.clone();
                let parent_suffix = obsidian_vault_parent_suffix(&vaults, vault);
                let display = vault.name.clone();
                let key2 = key.clone();
                let row = popover_row(&s, &key, active, hover, false)
                    .child(popover_item_left_with_sub(
                        &s,
                        icon_el(IconName::Folder, 13., s.text2),
                        display,
                        parent_suffix,
                        active,
                    ))
                    .when(active, |d| d.child(popover_check(&s)))
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(&key2, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.select_export_obsidian_vault(root2.clone(), cx);
                    }));
                list = list.child(row);
            }
            row1 = row1.child(deferred(popover_shell(&s).child(list)));
        }

        // ---- 第 2 行：存放目录（行内展开，对齐主稿场景 28） ----
        let folder_hover = self.hover_value("oe:folder-select");
        let can_pick_folder = selected_vault.is_some() && !loading_vaults && !exporting;
        let folder_text = if selected_folder.trim().is_empty() {
            crate::i18n::t("库根目录").to_string()
        } else {
            selected_folder.clone()
        };
        let folder_open = picker_open && !exporting;
        let mut folder_select = trigger_shell(
            &s,
            "oe:folder-select",
            folder_open && can_pick_folder,
            can_pick_folder,
            folder_hover,
        )
        .child(trigger_main(
            &s,
            icon_el(IconName::Folder, 15., s.text3),
            folder_text,
            !can_pick_folder,
        ))
        .child(trigger_side().child(trigger_chevron(&s, folder_open)))
        .on_hover(cx.listener(|this, h: &bool, _, cx| {
            this.set_hover_target("oe:folder-select", if *h { 1. } else { 0. });
            cx.notify();
        }))
        .when(can_pick_folder, |d| {
            d.on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                let focus_input = {
                    let Some(qd) = &mut this.quiet_integration.quiet_dialog else {
                        return;
                    };
                    if qd.exporting {
                        return;
                    }
                    qd.obsidian.folder_picker_open = !qd.obsidian.folder_picker_open;
                    qd.obsidian.vault_menu_open = false;
                    qd.obsidian.new_folder_input = None;
                    qd.obsidian.creating_folder = false;
                    if qd.obsidian.folder_picker_open {
                        qd.obsidian.search_text.clear();
                        Some(qd.obsidian.search_input.clone())
                    } else {
                        qd.obsidian.search_focused = false;
                        None
                    }
                };
                if let Some(input) = focus_input {
                    input.update(cx, |st, cx| st.set_value("", window, cx));
                    let fh = input.read(cx).focus_handle(cx);
                    fh.focus(window, cx);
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
        let row2 = form_row(&s, crate::i18n::t("存放目录"), folder_select);

        let mut panel_slot: Option<Div> = None;
        if picker_open && can_pick_folder {
            let max_h = (self.viewport_h * 0.32).max(140.0);
            let mut list = inline_folder_nodes(max_h);
            let new_hover = self.hover_value("oe:new-folder");
            let mut new_btn = pop_new_button(&s, "oe:new-folder", new_hover, !exporting)
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("oe:new-folder", if *h { 1. } else { 0. });
                    cx.notify();
                }));
            #[cfg(feature = "devtools")]
            {
                new_btn = new_btn.child(crate::devtools::rect_probe(
                    self.devtools_hub.rects.quiet_new_folder.clone(),
                ));
            }
            if !exporting {
                new_btn = new_btn.on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    let input_open = this
                        .quiet_integration
                        .quiet_dialog
                        .as_ref()
                        .is_some_and(|q| q.obsidian.new_folder_input.is_some());
                    match new_folder_entry_action(false, input_open) {
                        Some(NewFolderEntryAction::Cancel) => this.cancel_obsidian_new_folder(),
                        Some(NewFolderEntryAction::Start) => {
                            this.start_obsidian_new_folder_input(window, cx);
                        }
                        None => {}
                    }
                    cx.notify();
                }));
            }
            list = list.child(folder_search_row(
                &s,
                &search_input,
                search_focused || folder_open,
                new_btn,
            ));

            if let Some(nf_inp) = new_folder_inp {
                let confirm_h = self.hover_value("oe:nf-confirm");
                let confirm_label = if creating {
                    crate::i18n::t("创建中…")
                } else {
                    crate::i18n::t("创建")
                };
                let confirm = pop_create_button(
                    &s,
                    "oe:nf-confirm",
                    confirm_label,
                    confirm_h,
                    !creating && !exporting,
                )
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("oe:nf-confirm", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.submit_obsidian_new_folder(cx);
                }));
                list = list.child(
                    h_flex()
                        .w_full()
                        .gap(px(6.))
                        .items_center()
                        .mb(px(6.))
                        .child(pop_new_input_shell(&s, &nf_inp))
                        .child(confirm),
                );
            }

            if loading_folders {
                list = list.child(pop_loading(
                    &s,
                    crate::i18n::t("正在读取库内文件夹…"),
                ));
            } else {
                let root_label = crate::i18n::t("库根目录");
                let root_visible = root_matches(root_label, &search_kw);
                let root_active = selected_folder.trim().is_empty();
                let items = obsidian_folder_tree_items(&folders);
                let tree_rows = build_folder_tree_rows(&items, &search_kw, &folder_toggled);
                let search_active = !search_kw.is_empty();
                if tree_rows.is_empty() && !root_visible {
                    list = list.child(pop_empty(&s, crate::i18n::t("没有匹配的文件夹")));
                } else {
                    if root_visible {
                        let root_key = "oe:fld:root";
                        let root_h = self.hover_value(root_key);
                        list = list.child(
                            folder_row(
                                &s,
                                root_key,
                                root_label,
                                FOLDER_TREE_ROOT_INDENT,
                                root_active,
                                root_h,
                                exporting,
                            )
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target(root_key, if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .when(!exporting, |d| {
                                d.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.pick_obsidian_folder(String::new(), cx);
                                }))
                            }),
                        );
                    }
                    for row in tree_rows {
                        let path = row.key.clone();
                        let active = selected_folder == path;
                        let key = format!("oe:fld:{path}");
                        let h = self.hover_value(&key);
                        let key2 = key.clone();
                        let path2 = path.clone();
                        let indent = folder_row_indent(row.depth);
                        let show_chevron = row.has_children && !search_active;
                        let toggle_listener = if show_chevron {
                            let toggle_key = path.clone();
                            Some(Box::new(cx.listener(
                                move |this, _: &ClickEvent, _, cx| {
                                    cx.stop_propagation();
                                    if let Some(q) = &mut this.quiet_integration.quiet_dialog {
                                        toggle_folder_node(
                                            &mut q.obsidian.folder_toggled,
                                            &toggle_key,
                                        );
                                    }
                                    cx.notify();
                                },
                            ))
                                as Box<dyn Fn(&ClickEvent, &mut gpui_kit::Window, &mut gpui_kit::App)>)
                        } else {
                            None
                        };
                        let muted = search_active && !row.matched;
                        list = list.child(
                            folder_tree_row(
                                &s,
                                &key,
                                &row.name,
                                indent,
                                active,
                                h,
                                exporting,
                                show_chevron.then_some(row.expanded),
                                toggle_listener,
                                muted,
                            )
                            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                this.set_hover_target(&key2, if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .when(!exporting, |d| {
                                d.on_click(cx.listener(
                                    move |this, _: &ClickEvent, _, cx| {
                                        this.pick_obsidian_folder(path2.clone(), cx);
                                    },
                                ))
                            }),
                        );
                    }
                }
            }
            let panel = div()
                .w_full()
                .border_t_1()
                .border_color(s.divider)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(list);
            #[cfg(feature = "devtools")]
            let panel = panel.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.quiet_folder_list.clone(),
            ));
            panel_slot = Some(panel);
        }
        for child in target_card_children(row1, row2, panel_slot) {
            rows = rows.child(child);
        }

        // ---- 加载 / 空库引导（紧凑内联，不再使用卡片嵌套） ----
        if loading_vaults {
            rows = rows.child(
                h_flex()
                    .w_full()
                    .gap(px(6.))
                    .items_center()
                    .border_t_1()
                    .border_color(s.divider)
                    .py(px(10.))
                    .child(icon_el(IconName::LoaderCircle, 13., s.text3))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(s.text3)
                            .child(crate::i18n::t("正在读取本机 Obsidian 库…")),
                    ),
            );
        } else if vaults.is_empty() {
            let manual_h = self.hover_value("oe:manual");
            let retry_h = self.hover_value("oe:retry");
            rows = rows.child(
                v_flex()
                    .w_full()
                    .gap(px(8.))
                    .border_t_1()
                    .border_color(s.divider)
                    .pt(px(10.))
                    .pb(px(10.))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .line_height(relative(1.5))
                            .text_color(s.text3)
                            .child(crate::i18n::t(
                                "没有发现本机 Obsidian 库，可先在 Obsidian 打开一个库，或手动选择库文件夹。",
                            )),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.))
                            .child(
                                secondary_button(&s, "oe:manual", manual_h, true)
                                    .h(px(28.))
                                    .px(px(10.))
                                    .text_size(px(12.))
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
                                secondary_button(&s, "oe:retry", retry_h, true)
                                    .h(px(28.))
                                    .px(px(10.))
                                    .text_size(px(12.))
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

        Some(rows)
    }
}
