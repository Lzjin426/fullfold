//! Inspector actions.

use super::*;

impl AppView {
    pub fn backend_copy_color(&mut self, hex: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(hex.to_string()));
        self.interaction.clipboard_hint = Some((hex.to_string(), Instant::now()));
        cx.notify();
    }

    pub fn begin_edit(&mut self, field: EditField, window: &mut Window, cx: &mut Context<Self>) {
        if self.interaction.editing.is_some() {
            return;
        }
        let is_tag = matches!(field, EditField::Tag);
        if self.collection.sel_item.is_none() && !(is_tag && !self.collection.selection.is_empty()) {
            return;
        }
        let current = match (&self.collection.sel_item, field) {
            (Some((_, item, _)), EditField::Title) => item.title.clone(),
            (Some((_, item, _)), EditField::Note) => item.note.clone(),
            (Some((_, item, _)), EditField::SourceUrl) => {
                item.source_url.clone().unwrap_or_default()
            }
            _ => String::new(),
        };

        if matches!(field, EditField::Note) {
            let ta = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .placeholder("输入多行备注…")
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
                    if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                        this.commit_edit(window, cx);
                        cx.notify();
                    }
                });
            self.interaction.editing = Some(Editing {
                field,
                input: EditInput::Single(input),
                _sub: sub,
            });
        }
        cx.notify();
    }

    pub fn commit_edit(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(ed) = self.interaction.editing.take() else {
            return;
        };
        let value = match &ed.input {
            EditInput::Single(st) => st.read(cx).value().to_string(),
            EditInput::Multi(ta) => ta.read(cx).value().to_string(),
        };
        if matches!(ed.field, EditField::Tag) {
            self.interaction.tag_picker_open = false;
            let tag_val = value.trim().to_string();
            if tag_val.is_empty() {
                return;
            }
            let patch = Patch {
                add_tags: vec![tag_val],
                ..Default::default()
            };
            if self.collection.selection.len() > 1 {
                let ids = self.collection.selection.clone();
                self.bg.send(Job::PatchMany { ids, patch });
            } else if let Some((id, _, _)) = self.collection.sel_item.clone() {
                self.bg.send(Job::Patch { id, patch });
            }
            return;
        }
        let Some((id, _, _)) = self.collection.sel_item.clone() else {
            return;
        };
        let patch = match ed.field {
            EditField::Title => Patch {
                title: Some(value),
                ..Default::default()
            },
            EditField::Note => Patch {
                note: Some(value),
                ..Default::default()
            },
            EditField::SourceUrl => Patch {
                source_url: Some(value),
                ..Default::default()
            },
            EditField::Tag => return,
        };
        self.bg.send(Job::Patch { id, patch });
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

    pub(super) fn batch_toggle_tag(&mut self, tag: &str, cx: &mut Context<Self>) {
        let ids: Vec<String> = self.collection.selection.clone();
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

    /// 原子批量更新文件夹（使用新增的 add_folders / remove_folders，彻底修掉旧版 UI 不同步 Bug）
    pub(super) fn batch_toggle_folder(&mut self, fid: &str, cx: &mut Context<Self>) {
        let ids: Vec<String> = self.collection.selection.clone();
        let all_have = !self.collection.sel_items.is_empty()
            && self
                .collection.sel_items
                .iter()
                .all(|i| i.folders.iter().any(|f| f == fid));
        let patch = if all_have {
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
        self.navigation.context_menu = None;
        let placeholder = if parent.is_some() {
            "输入子文件夹名称…"
        } else {
            "输入文件夹名称…"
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
        self.navigation.context_menu = None;
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("输入新名称…"));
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
        });
        cx.notify();
    }

    pub fn open_confirm_delete_folder_dialog(
        &mut self,
        id: String,
        name: String,
        cx: &mut Context<Self>,
    ) {
        self.navigation.context_menu = None;
        let mut anim = Spring::new(0.0);
        anim.set(1.0);
        self.modal.dialog = Some(DialogState {
            kind: DialogKind::ConfirmDeleteFolder { id, name },
            input: None,
            _sub: None,
            _observe: None,
            input_focused: false,
            ime_key_consumed: Rc::new(Cell::new(false)),
            anim,
            closing: false,
        });
        cx.notify();
    }

    pub fn open_new_tag_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.navigation.context_menu = None;
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("输入标签名（无需 #）…")
        });
        let fh = input.read(cx).focus_handle(cx);
        fh.focus(window, cx);
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, _, cx| {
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
            kind: DialogKind::NewTag,
            input: Some(input),
            _sub: Some(sub),
            _observe: Some(observe),
            input_focused: true,
            ime_key_consumed: Rc::new(Cell::new(false)),
            anim,
            closing: false,
        });
        cx.notify();
    }

    pub fn open_confirm_delete_tag_dialog(&mut self, name: String, cx: &mut Context<Self>) {
        self.navigation.context_menu = None;
        let mut anim = Spring::new(0.0);
        anim.set(1.0);
        self.modal.dialog = Some(DialogState {
            kind: DialogKind::ConfirmDeleteTag { name },
            input: None,
            _sub: None,
            _observe: None,
            input_focused: false,
            ime_key_consumed: Rc::new(Cell::new(false)),
            anim,
            closing: false,
        });
        cx.notify();
    }

    pub fn open_confirm_empty_trash_dialog(&mut self, cx: &mut Context<Self>) {
        self.navigation.context_menu = None;
        let mut anim = Spring::new(0.0);
        anim.set(1.0);
        self.modal.dialog = Some(DialogState {
            kind: DialogKind::ConfirmEmptyTrash,
            input: None,
            _sub: None,
            _observe: None,
            input_focused: false,
            ime_key_consumed: Rc::new(Cell::new(false)),
            anim,
            closing: false,
        });
        cx.notify();
    }

    pub fn open_confirm_purge_dialog(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        if ids.is_empty() {
            return;
        }
        self.navigation.context_menu = None;
        let mut anim = Spring::new(0.0);
        anim.set(1.0);
        self.modal.dialog = Some(DialogState {
            kind: DialogKind::ConfirmPurge(ids),
            input: None,
            _sub: None,
            _observe: None,
            input_focused: false,
            ime_key_consumed: Rc::new(Cell::new(false)),
            anim,
            closing: false,
        });
        cx.notify();
    }

    pub(super) fn close_dialog(&mut self) {
        if let Some(d) = &mut self.modal.dialog {
            d.closing = true;
            d.anim.set(0.0);
        }
    }

    pub(crate) fn cancel_dialog(&mut self, cx: &mut Context<Self>) {
        self.close_dialog();
        cx.notify();
    }

    pub(crate) fn confirm_dialog(&mut self, cx: &mut Context<Self>) {
        let Some(d) = &self.modal.dialog else { return };
        // 关闭动画已经开始：重复按键或点击即使同帧到达，也只允许第一次提交，
        // 第二次直接丢弃，避免后端建出两个同名文件夹。
        if d.closing {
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
            DialogKind::NewTag => {
                if !text.is_empty() {
                    self.bg.send(Job::CreateTag {
                        name: text.clone(),
                        scope,
                    });
                    self.show_notice(format!("已新建标签 #{text}"));
                }
            }
            DialogKind::ConfirmDeleteTag { name } => {
                if self.navigation.nav == NavSel::Tag(name.clone()) {
                    self.navigation.nav = NavSel::All;
                    self.collection.reset_scroll_pending = true;
                }
                self.navigation.conds.tags.retain(|t| t != &name);
                self.bg.send(Job::DeleteTag {
                    name: name.clone(),
                    scope,
                });
                self.show_notice(format!("已删除标签 #{name}"));
            }
            DialogKind::RenameFolder { id, .. } => {
                self.bg.send(Job::RenameFolder { id, name: text });
            }
            DialogKind::ConfirmDeleteFolder { id, name } => {
                self.pending_deleted_folder = Some(id.clone());
                self.bg.send(Job::DeleteFolder(id));
                self.show_notice(format!("已删除文件夹「{name}」（图片保留在图库中）"));
            }
            DialogKind::ConfirmEmptyTrash => {
                self.bg.send(Job::EmptyTrash);
                self.show_notice("已清空回收站".into());
            }
            DialogKind::ConfirmPurge(ids) => {
                let n = ids.len();
                self.bg.send(Job::Purge(ids));
                self.show_notice(format!("已彻底删除 {n} 项素材"));
            }
        }
        self.close_dialog();
        cx.notify();
    }
}
