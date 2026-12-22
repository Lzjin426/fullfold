//! 多选批量操作（第四版精修稿）：底部操作条、打标签/移动浮层与外部只读拦截。

use std::path::PathBuf;

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::prelude::FluentBuilder;

use crate::api::{Folder, ItemId, ScopeFilter};
use crate::bg::Job;
use crate::ui::widgets::{icon_el, text_button, TextButtonKind};

use super::*;

/// 批量浮层类型（导出沿用统一图片导出浮层，不在此处模拟）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchBatchKind {
    Tag,
    Move,
}

impl SearchBatchKind {
    pub fn title(self) -> &'static str {
        match self {
            Self::Tag => crate::i18n::t("添加标签"),
            Self::Move => crate::i18n::t("添加到文件夹"),
        }
    }
    pub fn placeholder(self) -> &'static str {
        match self {
            Self::Tag => crate::i18n::t("输入标签名称"),
            Self::Move => crate::i18n::t("输入文件夹名称"),
        }
    }
}

/// 批量浮层状态：类型 + 真实输入框（Enter 确认 / Esc 取消）。
#[derive(Clone)]
pub struct BatchPopupState {
    pub kind: SearchBatchKind,
    pub input: Entity<InputState>,
    request_id: u64,
    folders: Option<std::rc::Rc<Vec<(String, String)>>>,
    selected: Option<String>,
    create: Option<String>,
    _observer: std::rc::Rc<gpui_kit::Subscription>,
}

/// 等待「新建文件夹」回包后把所选图片归入；按库根 + 文件夹名严格匹配。
#[derive(Clone, Debug)]
pub struct PendingFolderMove {
    pub ids: Vec<ItemId>,
    pub name: String,
    pub library_root: PathBuf,
}

impl PendingFolderMove {
    pub fn matches_folder(&self, library_root: &std::path::Path, folder_name: &str) -> bool {
        self.library_root == library_root && self.name.trim() == folder_name.trim()
    }
}

impl AppView {
    pub(crate) fn receive_batch_folders(&mut self, stamp: String, request_id: u64,
        result: std::result::Result<Vec<Folder>, String>, cx: &mut Context<Self>) {
        if self.lib.as_ref().map(crate::bg::library_stamp) != Some(stamp) { return; }
        let Some(batch) = self.navigation.search_panel.as_mut().and_then(|p| p.v3.batch_popup.as_mut())
            .filter(|b| b.request_id == request_id) else { return };
        match result {
            Ok(folders) => batch.folders = Some(std::rc::Rc::new(folder_choices(&folders))),
            Err(error) => self.show_notice(error),
        }
        cx.notify();
    }

    /// 多选底栏的「打标签 / 移动 / 导出」入口。
    pub(super) fn search_batch_footer_action(
        &mut self,
        kind: SearchBatchFooterAction,
        ev: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let checked: Vec<String> = match self.navigation.search_panel.as_ref() {
            Some(panel) => panel.v3.checked_ids.clone(),
            None => return,
        };
        if checked.is_empty() {
            self.show_notice(crate::i18n::t("请先选择图片").into());
            cx.notify();
            return;
        }
        if matches!(kind, SearchBatchFooterAction::Export) {
            let export_ids = self
                .navigation
                .search_panel
                .as_ref()
                .map(|panel| search_batch_export_ids(&checked, &panel.title_hits))
                .unwrap_or_default();
            let pos = ev.position();
            let anchor = (pos.x.into(), pos.y.into());
            self.open_image_export_popover(export_ids, anchor, None, cx);
            cx.notify();
            return;
        }
        let (internal, external) = match self.navigation.search_panel.as_ref() {
            Some(panel) => partition_checked_internal(&checked, &panel.title_hits),
            None => return,
        };
        let blocks = internal.is_empty()
            || (external > 0 && matches!(kind, SearchBatchFooterAction::Move));
        if blocks {
            self.show_notice(
                crate::i18n::t("含外部只读图片，仅支持对 Fullfold 图片执行此操作").into(),
            );
            cx.notify();
            return;
        }
        let batch_kind = match kind {
            SearchBatchFooterAction::Tag => SearchBatchKind::Tag,
            SearchBatchFooterAction::Move => SearchBatchKind::Move,
            SearchBatchFooterAction::Export => return,
        };
        self.open_search_batch_popup(batch_kind, window, cx);
    }

    fn open_search_batch_popup(
        &mut self,
        kind: SearchBatchKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(kind.placeholder())
        });
        input.read(cx).focus_handle(cx).focus(window, cx);
        if let Some(panel) = self.navigation.search_panel.as_mut() {
            let request_id = crate::bg::next_recapture_request_id();
            if kind == SearchBatchKind::Move && let Some(lib) = self.lib.as_ref() {
                self.bg.send(Job::GalleryDestinations { request_id, stamp: crate::bg::library_stamp(lib) });
            }
            let observer = cx.observe(&input, |_, _, cx| cx.notify());
            panel.v3.batch_popup = Some(BatchPopupState {
                kind, input, request_id, folders: None, selected: None, create: None,
                _observer: std::rc::Rc::new(observer),
            });
            panel.v3.filters_open = false;
            panel.v3.source_menu_open = false;
        }
        cx.notify();
    }

    pub(super) fn close_search_batch_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(panel) = self.navigation.search_panel.as_mut() {
            panel.v3.batch_popup = None;
            let fh = panel.input.read(cx).focus_handle(cx);
            fh.focus(window, cx);
        }
        cx.notify();
    }

    pub(super) fn confirm_search_batch_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((kind, raw, selected, create)) = self.navigation.search_panel.as_ref().and_then(|panel| {
            panel.v3.batch_popup.as_ref().map(|b| {
                (b.kind, b.input.read(cx).value().trim().to_string(), b.selected.clone(), b.create.clone())
            })
        }) else {
            return;
        };
        if kind == SearchBatchKind::Move && selected.is_none() && create.as_deref() != Some(raw.as_str()) {
            self.show_notice(crate::i18n::t("请选择文件夹").into());
            cx.notify();
            return;
        }
        if selected.is_none() && (raw.is_empty() || (create.is_some() && (raw.contains(['/', '\\']) || self.navigation.panel_move_pending.is_some()))) {
            self.show_notice(crate::i18n::t("请输入名称").into());
            cx.notify();
            return;
        }
        let Some(panel) = self.navigation.search_panel.as_mut() else { return; };
        let checked = panel.v3.checked_ids.clone();
        let (internal, external) = partition_checked_internal(&checked, &panel.title_hits);
        let blocks = internal.is_empty()
            || (external > 0 && matches!(kind, SearchBatchKind::Move));
        if blocks {
            panel.v3.batch_popup = None;
            self.show_notice(
                crate::i18n::t("含外部只读图片，仅支持对 Fullfold 图片执行此操作").into(),
            );
            cx.notify();
            return;
        }
        panel.v3.batch_popup = None;
        panel.v3.multi_mode = false;
        panel.v3.checked_ids.clear();
        let fh = panel.input.read(cx).focus_handle(cx);
        fh.focus(window, cx);
        match kind {
            SearchBatchKind::Tag => {
                let applied = internal.len();
                self.add_tag_to_items(internal.into_iter().collect(), raw.clone(), cx);
                if external > 0 {
                    self.show_notice(crate::i18n::tf(
                        "已为 {count} 张 Fullfold 图片添加标签 #{tag}，跳过 {skipped} 张外部只读图片",
                        &[
                            ("count", applied.to_string()),
                            ("tag", raw),
                            ("skipped", external.to_string()),
                        ],
                    ));
                }
            }
            SearchBatchKind::Move => {
                let ids: Vec<ItemId> = internal.into_iter().collect();
                if let Some(id) = selected {
                    self.add_items_to_folder(ids, id, cx);
                } else if create.is_some() {
                    let library_root = self.lib.as_ref().map(|l| l.root.clone()).unwrap_or_default();
                    self.navigation.panel_move_pending = Some(PendingFolderMove {
                        ids,
                        name: raw.clone(),
                        library_root,
                    });
                    self.bg.send(Job::CreateFolder {
                        name: raw,
                        parent: None,
                        scope: ScopeFilter::Gallery,
                    });
                }
            }
        }
        cx.notify();
    }

    /// 多选底栏：已选 N 张 / 全选当前图片 / 打标签 / 移动 / 导出 / 完成。
    pub(super) fn render_search_multi_footer(
        &self,
        p: &crate::palette::Palette,
        checked_count: usize,
        cx: &mut Context<Self>,
    ) -> Div {
        let action_btn = |id: &'static str, icon: IconName, label: String, hover: f32| {
            h_flex()
                .id(id)
                .h(px(29.))
                .px(px(11.))
                .gap(px(5.))
                .rounded(px(7.))
                .bg(if hover > 0.01 { p.subtle } else { p.raised })
                .border_1()
                .border_color(p.divider)
                .items_center()
                .cursor_pointer()
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.text)
                .child(icon_el(icon, 14., p.text_secondary))
                .child(label)
        };
        h_flex()
            .w_full()
            .h(px(38.))
            .px(px(20.))
            .gap(px(10.))
            .items_center()
            .border_t_1()
            .border_color(p.divider)
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child(crate::i18n::tf("已选 {n} 张", &[("n", checked_count.to_string())])),
            )
            .child(
                div()
                    .id("sp:multi:select-all")
                    .cursor_pointer()
                    .text_size(px(11.5))
                    .text_color(p.text_secondary)
                    .hover(|h| h.text_color(p.text))
                    .child(crate::i18n::t("全选当前图片"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.select_all_search_images(cx);
                    })),
            )
            .child(div().flex_1())
            .child(
                action_btn(
                    "sp:multi:tag",
                    IconName::Tag,
                    crate::i18n::t("打标签").to_string(),
                    self.hover_value("sp:multi:tag"),
                )
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("sp:multi:tag", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                    this.search_batch_footer_action(SearchBatchFooterAction::Tag, ev, window, cx);
                })),
            )
            .child(
                action_btn(
                    "sp:multi:move",
                    IconName::FolderInput,
                    crate::i18n::t("添加到文件夹").to_string(),
                    self.hover_value("sp:multi:move"),
                )
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("sp:multi:move", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                    this.search_batch_footer_action(SearchBatchFooterAction::Move, ev, window, cx);
                })),
            )
            .child(
                action_btn(
                    "sp:multi:export",
                    IconName::Download,
                    crate::i18n::t("导出").to_string(),
                    self.hover_value("sp:multi:export"),
                )
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("sp:multi:export", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                    this.search_batch_footer_action(SearchBatchFooterAction::Export, ev, window, cx);
                })),
            )
            .child(
                div()
                    .id("sp:multi:done")
                    .cursor_pointer()
                    .text_size(px(11.5))
                    .text_color(p.text_secondary)
                    .hover(|h| h.text_color(p.text))
                    .child(crate::i18n::t("完成"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if let Some(panel) = this.navigation.search_panel.as_mut() {
                            panel.v3.multi_mode = false;
                            panel.v3.checked_ids.clear();
                        }
                        cx.notify();
                    })),
            )
    }

    fn select_all_search_images(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = self.navigation.search_panel.as_mut() {
            let ids: Vec<String> = panel
                .visible_group_slices()
                .into_iter()
                .flat_map(|g| g.rows)
                .filter_map(|row| match row {
                    model::PanelRowRef::Title(ix) => {
                        let item = &panel.title_hits[ix];
                        (item.kind == ItemKind::Image).then(|| item.id.clone())
                    }
                    _ => None,
                })
                .collect();
            panel.v3.checked_ids = ids;
        }
        cx.notify();
    }

    /// 批量输入浮层（添加标签 / 添加到文件夹）。
    pub(super) fn render_search_batch_popup(
        &self,
        p: &crate::palette::Palette,
        state: &BatchPopupState,
        checked_count: usize,
        cx: &mut Context<Self>,
    ) -> Div {
        let kind = state.kind;
        let input = state.input.clone();
        let hint = match kind {
            SearchBatchKind::Tag => crate::i18n::t("仅对所选 Fullfold 图片生效。"),
            SearchBatchKind::Move => crate::i18n::t("仅对所选 Fullfold 图片生效。"),
        };
        let choices = if kind == SearchBatchKind::Move {
            let text = input.read(cx).value().trim().to_lowercase();
            let mut list = v_flex().id("batch-folders").max_h(px(132.)).overflow_y_scroll();
            if let Some(folders) = &state.folders {
                for (id, path) in folders.iter().filter(|(_, p)| p.to_lowercase().contains(&text)) {
                    let target = id.clone();
                    list = list.child(div().id(format!("batch-folder:{id}")).px(px(8.)).py(px(5.))
                        .text_size(px(crate::ui::metrics::TEXT_CAPTION)).text_color(p.text)
                        .hover(|d| d.bg(p.hover)).cursor_pointer().child(path.clone())
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            if let Some(b) = this.navigation.search_panel.as_mut().and_then(|p| p.v3.batch_popup.as_mut()) {
                                b.selected = Some(target.clone());
                                this.confirm_search_batch_popup(window, cx);
                            }
                        })));
                }
                if !text.is_empty() && !folders.iter().any(|(_, path)| path.to_lowercase() == text) {
                    list = list.child(div().id("batch-new-folder").cursor_pointer().text_color(p.accent)
                        .child(format!("{}「{}」", crate::i18n::t("新建根文件夹"), input.read(cx).value().trim()))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            if let Some(b) = this.navigation.search_panel.as_mut().and_then(|p| p.v3.batch_popup.as_mut()) {
                                b.create = Some(b.input.read(cx).value().trim().to_string());
                                cx.notify();
                            }
                        })));
                }
            }
            Some(list)
        } else { None };
        let cancel_hover = self.hover_value("sp:batch:cancel");
        let cancel_key = "sp:batch:cancel";
        let cancel = text_button(p, cancel_key, TextButtonKind::Secondary, cancel_hover)
            .h(px(29.))
            .px(px(10.))
            .cursor_pointer()
            .child(crate::i18n::t("取消"));
        v_flex()
            .w_full()
            .gap(px(8.))
            .child(
                h_flex()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child(kind.title()),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(p.text_tertiary)
                            .child(format!(
                                "· {}",
                                crate::i18n::tf("已选 {n} 张", &[("n", checked_count.to_string())])
                            )),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(8.))
                    .bg(p.subtle)
                    .text_size(px(11.5))
                    .text_color(p.text_tertiary)
                    .child(hint),
            )
            .child(
                div()
                    .w_full()
                    .h(px(36.))
                    .px(px(9.))
                    .rounded(px(8.))
                    .bg(p.subtle)
                    .border_1()
                    .border_color(p.divider)
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .child(Input::new(&input).appearance(false).px(px(0.)).text_size(px(13.))),
                    ),
            )
            .children(choices)
            .child(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap(px(6.))
                    .items_center()
                    .child(
                        div()
                            .id("sp:batch-cancel")
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("sp:batch:cancel", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.close_search_batch_popup(window, cx);
                            }))
                            .child(cancel),
                    )
                    .when(kind == SearchBatchKind::Tag || state.create.as_deref() == Some(input.read(cx).value().trim()), |row| row.child(
                        h_flex()
                            .id("sp:batch-confirm")
                            .h(px(30.))
                            .px(px(12.))
                            .gap(px(5.))
                            .rounded(px(8.))
                            .bg(p.text)
                            .items_center()
                            .cursor_pointer()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.canvas)
                            .hover(|h| h.opacity(0.88))
                            .child(icon_el(IconName::Check, 13., p.canvas))
                            .child(if state.create.is_some() { crate::i18n::t("确认新建并添加") } else { crate::i18n::t("确认") })
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.confirm_search_batch_popup(window, cx);
                            })),
                    )),
            )
    }
}

/// 多选批量导出的选中 ID：按勾选顺序仅保留仍在命中列表内的项；
/// 外部只读 ID 原样保留，交给统一导出浮层的 `partition_export_ids` 跳过并提示。
pub fn search_batch_export_ids(checked: &[String], hits: &[ItemSummary]) -> Vec<String> {
    checked
        .iter()
        .filter(|id| hits.iter().any(|h| &h.id == *id))
        .cloned()
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SearchBatchFooterAction {
    Tag,
    Move,
    Export,
}

fn folder_choices(folders: &[Folder]) -> Vec<(String, String)> {
    let lookup = crate::ui::shared::folder_lookup(folders);
    folders.iter().map(|f| (f.id.clone(), crate::ui::shared::path_from_lookup(&lookup, &f.id))).collect()
}

#[cfg(test)]
mod destination_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn same_name_destinations_remain_id_bound() {
        let make = |id: &str, parent: Option<&str>| Folder {
            id: id.into(), name: "A".into(), parent: parent.map(String::from), color: None, icon: None, item_count: 0,
        };
        let choices = folder_choices(&[make("root", None), make("child", Some("root"))]);
        assert_eq!(choices[1], ("child".into(), "A / A".into()));
    }
}
