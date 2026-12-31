//! Inspector actions.

use super::*;
use crate::api::ScopeFilter;

/// 标签相关后台失败的提示标题：旧关联清理失败与普通失败分开说明。
pub(crate) fn tag_op_error_title(what: &str) -> &'static str {
    if what == "create_tag_cleanup" {
        crate::i18n::t("新建标签失败：旧标签关联清理未完成")
    } else {
        crate::i18n::t("操作未完成")
    }
}

impl AppView {
    pub fn backend_copy_color(&mut self, hex: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(hex.to_string()));
        self.interaction.clipboard_hint = Some((hex.to_string(), Instant::now()));
        cx.notify();
    }

    pub fn begin_edit(&mut self, field: EditField, window: &mut Window, cx: &mut Context<Self>) {
        if self.interaction.editing.is_some() || self.selection_has_external() {
            return;
        }
        let is_tag = matches!(field, EditField::Tag);
        if self.collection.sel_item.is_none() && !(is_tag && !self.collection.selection.is_empty()) {
            return;
        }
        // 绑定的写回目标：后面切卡片 / 切空间 / 换库都不影响这次提交落到哪个条目。
        let Some(target_item_id) = self
            .collection
            .sel_item
            .as_ref()
            .map(|(id, _, _)| id.clone())
            .or_else(|| self.collection.selection.first().cloned())
        else {
            return;
        };
        let target_ids = if self.collection.selection.is_empty() {
            vec![target_item_id.clone()]
        } else {
            self.collection.selection.clone()
        };
        let current = match (&self.collection.sel_item, field) {
            (Some((_, item, _)), EditField::Title) => item.title.clone(),
            (Some((_, item, _)), EditField::Note) => item.note.clone(),
            (Some((_, item, _)), EditField::SourceUrl) => {
                item.source_url.clone().unwrap_or_default()
            }
            _ => String::new(),
        };
        let original_value = current.clone();

        if matches!(field, EditField::Note) {
            let ta = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .placeholder(crate::i18n::t("输入多行备注…"))
                    .auto_grow(3, 8)
            });
            ta.update(cx, |state, cx| {
                state.set_value(current, window, cx);
            });
            let focus = ta.read(cx).focus_handle(cx);
            focus.focus(window, cx);
            let sub = cx.subscribe_in(&ta, window, move |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::Blur) {
                    this.commit_edit(window, cx);
                    cx.notify();
                }
            });
            self.interaction.editing = Some(Editing {
                field,
                input: EditInput::Multi(ta),
                original_value,
                target_item_id,
                target_ids,
                _sub: sub,
            });
        } else {
            let input = cx.new(|cx| InputState::new(window, cx));
            input.update(cx, |state, cx| {
                state.set_value(current, window, cx);
            });
            let focus = input.read(cx).focus_handle(cx);
            focus.focus(window, cx);
            let sub =
                cx.subscribe_in(&input, window, move |this, _, ev: &InputEvent, window, cx| {
                    if matches!(ev, InputEvent::PressEnter { .. })
                        && this.window_controls.ime_key_consumed.get()
                    {
                        return;
                    }
                    if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                        this.commit_edit(window, cx);
                        cx.notify();
                    }
                });
            self.interaction.editing = Some(Editing {
                field,
                input: EditInput::Single(input),
                original_value,
                target_item_id,
                target_ids,
                _sub: sub,
            });
        }
        cx.notify();
    }

    pub fn commit_edit(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.commit_edit_impl(cx);
    }

    /// 切换卡片 / 导航 / 空间 / 储存库前调用：未提交的标题与备注先安全刷盘到
    /// 开始编辑时绑定的条目，绝不因为切换丢掉用户刚敲的字。
    pub(crate) fn flush_editing(&mut self, cx: &mut Context<Self>) {
        if self.interaction.editing.is_some() {
            self.commit_edit_impl(cx);
        }
    }

    fn commit_edit_impl(&mut self, cx: &mut Context<Self>) {
        let Some(ed) = self.interaction.editing.take() else {
            return;
        };
        let value = match &ed.input {
            EditInput::Single(st) => st.read(cx).value().to_string(),
            EditInput::Multi(ta) => ta.read(cx).value().to_string(),
        };
        if matches!(ed.field, EditField::Tag) {
            self.interaction.tag_picker_open = false;
        }
        match edit_commit_plan(ed.field, &value, &ed.original_value, &ed.target_item_id, &ed.target_ids) {
            EditCommit::Patch { id, patch } => {
                self.bg.send(Job::Patch { id, patch });
            }
            EditCommit::PatchMany { ids, patch } => {
                self.bg.send(Job::PatchMany { ids, patch });
            }
            EditCommit::Skip => {}
        }
    }

    pub(super) fn toggle_tag(&mut self, tag: &str, cx: &mut Context<Self>) {
        let Some((id, item, _)) = self.collection.sel_item.clone() else {
            return;
        };
        let has = item.tags.iter().any(|t| t == tag);
        let patch = if has {
            Patch {
                remove_tags: vec![tag.to_string()],
                ..Default::default()
            }
        } else {
            Patch {
                add_tags: vec![tag.to_string()],
                ..Default::default()
            }
        };
        self.bg.send(Job::Patch { id, patch });
        cx.notify();
    }

    pub(super) fn toggle_folder(&mut self, fid: &str, cx: &mut Context<Self>) {
        let Some((id, item, _)) = self.collection.sel_item.clone() else {
            return;
        };
        let has = item.folders.iter().any(|f| f == fid);
        let patch = if has {
            Patch {
                remove_folders: vec![fid.to_string()],
                ..Default::default()
            }
        } else {
            Patch {
                add_folders: vec![fid.to_string()],
                ..Default::default()
            }
        };
        self.bg.send(Job::Patch { id, patch });
        cx.notify();
    }

    /// 文章 / 视频只允许一个文件夹：整体替换（`folders: Some(...)`），传 None 清空为未分类。
    /// 旧数据若带多个文件夹，在用户明确选择前保持原样，不做静默迁移。
    pub(super) fn set_article_folder(&mut self, fid: Option<&str>, cx: &mut Context<Self>) {
        let Some((id, item, _)) = self.collection.sel_item.clone() else {
            return;
        };
        let next: Vec<String> = fid.map(|f| vec![f.to_string()]).unwrap_or_default();
        if item.folders == next {
            cx.notify();
            return;
        }
        let patch = match fid {
            Some(f) => crate::app::folder_assign::folder_assign_patch(Some(ItemKind::Article), f),
            None => crate::app::folder_assign::folder_clear_article_patch(),
        };
        self.bg.send(Job::Patch { id, patch });
        cx.notify();
    }

    pub(super) fn batch_toggle_tag(&mut self, tag: &str, cx: &mut Context<Self>) {
        let ids: Vec<String> = self.collection.selection.clone();
        if ids.is_empty() || crate::state::external_search::selection_has_external_ids(&ids) {
            return;
        }
        let all_have = !self.collection.sel_items.is_empty()
            && self
                .collection.sel_items
                .iter()
                .all(|i| i.tags.iter().any(|t| t == tag));
        let patch = if all_have {
            Patch {
                remove_tags: vec![tag.to_string()],
                ..Default::default()
            }
        } else {
            Patch {
                add_tags: vec![tag.to_string()],
                ..Default::default()
            }
        };
        self.bg.send(Job::PatchMany { ids, patch });
        cx.notify();
    }

    // ---------- 统一弹窗（新建/重命名/删除确认/回收站确认） ----------

    pub fn open_new_folder_dialog(
        &mut self,
        parent: Option<String>,
        parent_name: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_transient_overlays();
        let placeholder = if parent.is_some() {
            crate::i18n::t("输入子文件夹名称…")
        } else {
            crate::i18n::t("输入文件夹名称…")
        };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let fh = input.read(cx).focus_handle(cx);
        fh.focus(window, cx);
        let sub = cx.subscribe_in(&input, window, move |this, _, ev: &InputEvent, _, cx| {
            match ev {
                InputEvent::Focus => {
                    if let Some(d) = &mut this.modal.dialog {
                        d.input_focused = true;
                    }
                    cx.notify();
                }
                InputEvent::Blur => {
                    if let Some(d) = &mut this.modal.dialog {
                        d.input_focused = false;
                    }
                    cx.notify();
                }
                _ => {}
            }
        });
        let observe = cx.observe(&input, |_, _, cx| cx.notify());
        let mut anim = Spring::new(0.0);
        anim.set(1.0);
        self.modal.dialog = Some(DialogState {
            confirm_selected: false,
            kind: DialogKind::NewFolder {
                parent,
                parent_name,
            },
            input: Some(input),
            _sub: Some(sub),
            _observe: Some(observe),
            input_focused: true,
            ime_key_consumed: Rc::new(Cell::new(false)),
            anim,
            closing: false,
            busy: false,
            error: None,
        });
        cx.notify();
    }

    pub fn open_rename_folder_dialog(
        &mut self,
        id: String,
        old_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_transient_overlays();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(crate::i18n::t("输入新名称…")));
        input.update(cx, |state, cx| {
            state.set_value(old_name.clone(), window, cx);
        });
        let fh = input.read(cx).focus_handle(cx);
        fh.focus(window, cx);
        let sub = cx.subscribe_in(&input, window, move |this, _, ev: &InputEvent, _, cx| {
            match ev {
                InputEvent::Focus => {
                    if let Some(d) = &mut this.modal.dialog {
                        d.input_focused = true;
                    }
                    cx.notify();
                }
                InputEvent::Blur => {
                    if let Some(d) = &mut this.modal.dialog {
                        d.input_focused = false;
                    }
                    cx.notify();
                }
                _ => {}
            }
        });
        let observe = cx.observe(&input, |_, _, cx| cx.notify());
        let mut anim = Spring::new(0.0);
        anim.set(1.0);
        self.modal.dialog = Some(DialogState {
            confirm_selected: false,
            kind: DialogKind::RenameFolder {
                id,
                old_name,
            },
            input: Some(input),
            _sub: Some(sub),
            _observe: Some(observe),
            input_focused: true,
            ime_key_consumed: Rc::new(Cell::new(false)),
            anim,
            closing: false,
            busy: false,
            error: None,
        });
        cx.notify();
    }

    fn dismiss_overlays_for_delete_confirmation(&mut self) {
        let menu_owned_focus = self.navigation.context_menu.is_some()
            || self.navigation.context_menu_focus_restore;
        self.dismiss_transient_overlays();
        if menu_owned_focus {
            // 菜单即将从窗口移除，沿用菜单关闭时的网格焦点。
            self.modal.return_focus = Some(self.grid_focus.clone());
        }
    }

    pub fn open_confirm_delete_folder_dialog(
        &mut self,
        id: String,
        name: String,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_overlays_for_delete_confirmation();
        let mut anim = Spring::new(0.0);
        anim.set(1.0);
        self.modal.dialog = Some(DialogState {
            confirm_selected: false,
            kind: DialogKind::ConfirmDeleteFolder { id, name },
            input: None,
            _sub: None,
            _observe: None,
            input_focused: false,
            ime_key_consumed: Rc::new(Cell::new(false)),
            anim,
            closing: false,
            busy: false,
            error: None,
        });
        cx.notify();
    }

    pub fn open_confirm_delete_tag_dialog(&mut self, name: String, cx: &mut Context<Self>) {
        self.dismiss_overlays_for_delete_confirmation();
        let mut anim = Spring::new(0.0);
        anim.set(1.0);
        self.modal.dialog = Some(DialogState {
            confirm_selected: false,
            kind: DialogKind::ConfirmDeleteTag { name },
            input: None,
            _sub: None,
            _observe: None,
            input_focused: false,
            ime_key_consumed: Rc::new(Cell::new(false)),
            anim,
            closing: false,
            busy: false,
            error: None,
        });
        cx.notify();
    }

    pub fn open_confirm_empty_trash_dialog(&mut self, cx: &mut Context<Self>) {
        let Some(stamp) = self.lib.as_ref().map(crate::bg::library_stamp) else { return };
        let request_id = crate::bg::next_recapture_request_id();
        self.bg.send(Job::EmptyTrash { stamp: stamp.clone(), request_id, expected: None });
        self.dismiss_overlays_for_delete_confirmation();
        let library_name = self
            .lib
            .as_ref()
            .map(|l| l.name.clone())
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| crate::edition::current().app_name().to_string());
        let mut anim = Spring::new(0.0);
        anim.set(1.0);
        self.modal.dialog = Some(DialogState {
            confirm_selected: false,
            kind: DialogKind::ConfirmEmptyTrash { library_name, stamp, request_id, snapshot: None },
            input: None,
            _sub: None,
            _observe: None,
            input_focused: false,
            ime_key_consumed: Rc::new(Cell::new(false)),
            anim,
            closing: false,
            busy: false,
            error: None,
        });
        cx.notify();
    }

    /// 批量删除确认（≥5 项或含带文字批注的高亮）。
    pub fn open_confirm_trash_dialog(&mut self, ids: Vec<ItemId>, cx: &mut Context<Self>) {
        if ids.is_empty() {
            return;
        }
        self.flush_editing(cx);
        let noted_highlights = self.selection_has_noted_highlights(&ids);
        self.dismiss_overlays_for_delete_confirmation();
        let mut anim = Spring::new(0.0);
        anim.set(1.0);
        self.modal.dialog = Some(DialogState {
            confirm_selected: false,
            kind: DialogKind::ConfirmTrash {
                ids,
                noted_highlights,
            },
            input: None,
            _sub: None,
            _observe: None,
            input_focused: false,
            ime_key_consumed: Rc::new(Cell::new(false)),
            anim,
            closing: false,
            busy: false,
            error: None,
        });
        cx.notify();
    }

    pub fn open_confirm_purge_dialog(&mut self, ids: Vec<ItemId>, cx: &mut Context<Self>) {
        if ids.is_empty() {
            return;
        }
        let summary = self.purge_summary_for(&ids);
        self.dismiss_overlays_for_delete_confirmation();
        let mut anim = Spring::new(0.0);
        anim.set(1.0);
        self.modal.dialog = Some(DialogState {
            confirm_selected: false,
            kind: DialogKind::ConfirmPurge { ids, summary },
            input: None,
            _sub: None,
            _observe: None,
            input_focused: false,
            ime_key_consumed: Rc::new(Cell::new(false)),
            anim,
            closing: false,
            busy: false,
            error: None,
        });
        cx.notify();
    }

    /// 按稳定 ID 汇总条目类型（跨列表 / 选中 / 阅读区去重）。
    fn purge_summary_for(&self, ids: &[ItemId]) -> PurgeSummary {
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut summary = PurgeSummary::default();
        let mut add = |id: &str, kind: ItemKind| {
            if ids.iter().any(|want| want == id) && seen.insert(id.to_string()) {
                match kind {
                    ItemKind::Article => summary.articles += 1,
                    ItemKind::Video => summary.videos += 1,
                    _ => summary.images += 1,
                }
            }
        };
        for item in self.collection.items.iter() {
            add(&item.id, item.kind);
        }
        for item in self.collection.sel_items.iter() {
            add(&item.id, item.kind);
        }
        if let Some((id, item, _)) = &self.collection.sel_item {
            add(id, item.kind);
        }
        if let Some(item) = self.clip_reader.as_ref().and_then(|clip| clip.item.as_ref()) {
            add(&item.id, item.kind);
        }
        summary
    }

    pub(crate) fn close_dialog(&mut self) {
        if let Some(d) = &mut self.modal.dialog {
            d.closing = true;
            d.anim.set(0.0);
        }
    }

    pub(crate) fn cancel_dialog(&mut self, cx: &mut Context<Self>) {
        if self.modal.dialog.as_ref().is_some_and(|d| d.busy) {
            return;
        }
        self.close_dialog();
        cx.notify();
    }

    pub(crate) fn confirm_dialog(&mut self, cx: &mut Context<Self>) {
        let Some(d) = &self.modal.dialog else { return };
        // 关闭动画已经开始：重复按键或点击即使同帧到达，也只允许第一次提交，
        // 第二次直接丢弃，避免后端建出两个同名文件夹。
        if d.closing || d.busy {
            return;
        }
        let validation = self.dialog_validation(cx);
        // 空输入、重名、含斜杠或保持原名：Enter/点击都不关闭弹窗。
        if !validation.can_confirm {
            return;
        }
        let kind = d.kind.clone();
        let text = validation.value;

        let scope = self.space.scope();
        match kind {
            DialogKind::NewFolder { parent, .. } => {
                if !text.is_empty() {
                    if let Some(p) = &parent {
                        self.navigation.collapsed_folders.remove(p);
                    }
                    self.bg.send(Job::CreateFolder {
                        name: text,
                        parent,
                        scope,
                    });
                }
            }
            DialogKind::ConfirmDeleteTag { name } => {
                if scope == ScopeFilter::Gallery {
                    self.cancel_tag_cleanup_for_tag(&name);
                }
                if self.navigation.nav == NavSel::Tag(name.clone()) {
                    self.navigation.nav = NavSel::All;
                    self.collection.reset_scroll_pending = true;
                }
                self.navigation.conds.tags.retain(|t| t != &name);
                self.pending_deleted_tag = Some(name.clone());
                self.bg.send(Job::DeleteTag {
                    name: name.clone(),
                    scope,
                });
            }
            DialogKind::RenameFolder { id, .. } => {
                self.bg.send(Job::RenameFolder { id, name: text });
            }
            DialogKind::ConfirmDeleteFolder { id, name } => {
                self.pending_deleted_folder = Some(id.clone());
                self.bg.send(Job::DeleteFolder(id));
                self.show_notice(crate::i18n::tf("已删除文件夹「{name}」（图片保留在图库中）", &[("name", format!("{}", name))]));
            }
            DialogKind::ConfirmTrash { ids, .. } => {
                self.trash_items(ids, cx);
            }
            DialogKind::ConfirmEmptyTrash { stamp, request_id, snapshot, .. } => {
                let Some(expected) = snapshot else { return };
                if self.lib.as_ref().map(crate::bg::library_stamp).as_ref() != Some(&stamp) {
                    self.cancel_dialog(cx);
                    return;
                }
                self.video.clear_pending_if_in(&expected.keys().cloned().collect::<Vec<_>>());
                self.bg.send(Job::EmptyTrash { stamp, request_id, expected: Some(expected) });
                if let Some(d) = self.modal.dialog.as_mut() {
                    d.busy = true;
                    d.error = None;
                }
                cx.notify();
                return;
            }
            DialogKind::ConfirmPurge { ids, .. } => {
                // 彻底删除命中挂起条目时，自动续下的意图同步作废。
                self.video.clear_pending_if_in(&ids);
                self.bg.send(Job::Purge(ids));
                if let Some(d) = self.modal.dialog.as_mut() {
                    d.busy = true;
                    d.error = None;
                }
                cx.notify();
                return;
            }
            DialogKind::AdoptRestoreImage {
                article_id,
                dest,
                existing_id,
            } => {
                self.send_restore_adopted_image(article_id, dest, existing_id, cx);
            }
            DialogKind::AdoptSaveCopy {
                article_id, dest, ..
            } => {
                self.send_save_article_image_copy(article_id, dest, cx);
            }
        }
        self.close_dialog();
        cx.notify();
    }

    /// 标签创建/删除成功回执后才提示，写入失败不假报成功。
    pub(crate) fn notify_tag_op_done(&mut self, what: &str) {
        match what {
            "create_tag" => {
                if let Some(text) = self.pending_created_tag.take() {
                    if self.pending_created_tag_scope == ScopeFilter::Gallery {
                        self.cancel_tag_cleanup_for_tag(&text);
                    }
                    self.pending_created_tag_scope = ScopeFilter::Clips;
                    self.show_notice(crate::i18n::tf(
                        "已新建标签 #{text}",
                        &[("text", format!("{text}"))],
                    ));
                }
            }
            "delete_tag" => {
                // 全局删标会清理外部关联；未启用筛选时也要清空当前信息栏核对结果并推进代次，
                // 让选中图重新核对，旧回包不会把已删标签再显示出来。
                self.cancel_quiet_folder_filter_restoring();
                self.quiet.external_tags.clear();
                if let Some(name) = self.pending_deleted_tag.take() {
                    self.show_notice(crate::i18n::tf(
                        "已删除标签 #{name}",
                        &[("name", format!("{name}"))],
                    ));
                }
            }
            _ => {}
        }
    }

    pub(crate) fn clear_pending_tag_notice(
        &mut self,
        what: &str,
        error: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match what {
            "create_tag" | "create_tag_cleanup" => {
                let failed = self.pending_created_tag.take();
                let failed_scope = self.pending_created_tag_scope;
                self.pending_created_tag_scope = ScopeFilter::Clips;
                if let Some(name) = failed
                    && failed_scope == self.space.scope()
                {
                    self.restore_inline_new_tag_after_failure(
                        name,
                        error.unwrap_or_default().to_string(),
                        window,
                        cx,
                    );
                }
            }
            "delete_tag" => {
                self.pending_deleted_tag = None;
                self.cancel_quiet_folder_filter_restoring();
                self.quiet.external_tags.clear();
            }
            _ => {}
        }
    }
}
