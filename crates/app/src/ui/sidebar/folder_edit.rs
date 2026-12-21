//! 侧栏文件夹原位输入（对齐第九版主稿场景 18/19 `.editFolder`）。
//!
//! 在 `#rail .scroll` 内直接插入 `31px` 行内输入框，复用 `ui::dialog::dialog_validate`
//! 与 `Job::CreateFolder` / `Job::RenameFolder`，不另造校验或写入路径。

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Enter, Escape, Input, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use crate::bg::Job;
use crate::palette::{alpha_mul, mix};
use crate::ui::dialog::dialog_validate;
use crate::ui::metrics;
use crate::ui::widgets::icon_el;
use crate::{AppView, DialogKind};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum InlineFolderMode {
    New { parent: Option<String> },
    Rename { id: String, old_name: String },
    NewTag,
}

pub(crate) struct InlineFolderEdit {
    pub(crate) mode: InlineFolderMode,
    pub(crate) input: Entity<InputState>,
    pub(crate) ime_esc_consumed: Rc<Cell<bool>>,
    pub(crate) ime_enter_consumed: Rc<Cell<bool>>,
    /// 仅在用户显式按 Enter / 点确认且为空时提示「请填写文件夹名」（对齐主稿 `editFolder`）。
    pub(crate) submitted_empty: bool,
    /// 新建标签后台失败原因：保留原位输入行并原地展示原因。
    pub(crate) server_error: Option<String>,
    pub(crate) anim: crate::motion::Tween,
    pub(crate) _observe: Subscription,
}

/// 新建文件夹回包只认同一真实库（拒绝空根路径与切库后的迟到回包）。
pub(crate) fn folder_reply_same_library(
    current_root: Option<&std::path::Path>,
    reply_root: &std::path::Path,
) -> bool {
    !reply_root.as_os_str().is_empty() && current_root == Some(reply_root)
}

/// 无库时创建失败（后台以空库根返回错误）也必须明确提示，不能静默吞掉。
pub(crate) fn folder_create_failure_without_library(
    reply_root: &std::path::Path,
    is_error: bool,
) -> bool {
    is_error && reply_root.as_os_str().is_empty()
}

/// 原位输入行内错误文案：组字期间不打扰；空名仅在显式提交后提示；其余实时显示校验错误。
pub(crate) fn inline_folder_error_text(
    raw: &str,
    composing: bool,
    submitted_empty: bool,
    validation_error: Option<&str>,
) -> Option<String> {
    if composing {
        None
    } else if raw.trim().is_empty() {
        submitted_empty.then(|| crate::i18n::t("请填写文件夹名").to_string())
    } else {
        validation_error.map(str::to_string)
    }
}

/// 标签原位输入行内错误：空名显式提交后提示，重名等实时校验，后台失败保留原因。
pub(crate) fn inline_tag_error_text(
    raw: &str,
    composing: bool,
    submitted_empty: bool,
    validation_error: Option<&str>,
    server_error: Option<&str>,
) -> Option<String> {
    if composing {
        None
    } else if crate::ui::dialog::normalize_new_tag_input(raw).is_empty() {
        submitted_empty.then(|| crate::i18n::t("请填写标签名").to_string())
    } else {
        server_error
            .or(validation_error)
            .map(str::to_string)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InlineFolderCommitStep {
    WaitComposing,
    EmptyError,
    Unchanged,
    Continue,
}

/// 原位提交前置判定：组字不提交；空串仅提示不写盘；重命名原名静默关闭。
pub(crate) fn inline_folder_commit_step(
    raw: &str,
    composing: bool,
    rename_unchanged: bool,
) -> InlineFolderCommitStep {
    if composing {
        InlineFolderCommitStep::WaitComposing
    } else if raw.trim().is_empty() {
        InlineFolderCommitStep::EmptyError
    } else if rename_unchanged {
        InlineFolderCommitStep::Unchanged
    } else {
        InlineFolderCommitStep::Continue
    }
}

impl AppView {
    fn open_inline_tag_input(
        &mut self,
        initial: Option<(String, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_transient_overlays();
        if self.chrome.sidebar_collapsed {
            self.chrome.sidebar_collapsed = false;
            self.chrome.sidebar_spring.set(self.chrome.sidebar_w);
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(crate::i18n::t("标签名称")));
        let mut server_error = None;
        if let Some((name, error)) = initial {
            input.update(cx, |state, cx| state.set_value(name, window, cx));
            server_error = Some(error);
        }
        input.read(cx).focus_handle(cx).focus(window, cx);
        let _observe = cx.observe(&input, |this, _, cx| {
            if let Some(e) = &mut this.navigation.inline_folder {
                e.server_error = None;
            }
            cx.notify();
        });
        let mut anim = crate::motion::Tween::new(0.0);
        if cx.reduce_motion() || !crate::motion::ui_motion_enabled() {
            anim.jump(1.0);
        } else {
            anim.retarget(1.0, crate::motion::SHORT_APPEAR_MS, crate::motion::Curve::EaseOut, web_time::Instant::now());
        }
        self.navigation.inline_folder = Some(InlineFolderEdit {
            mode: InlineFolderMode::NewTag,
            input,
            ime_esc_consumed: Rc::new(Cell::new(false)),
            ime_enter_consumed: Rc::new(Cell::new(false)),
            submitted_empty: false,
            server_error,
            anim,
            _observe,
        });
        cx.notify();
    }

    /// 侧栏「标签 +」原位输入（与新建文件夹同一行内交互，不打开居中弹窗）。
    pub(crate) fn start_inline_new_tag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_inline_tag_input(None, window, cx);
    }

    /// 新建标签失败：保留输入行并展示后台原因，用户可修改后重试或 Esc 取消。
    pub(crate) fn restore_inline_new_tag_after_failure(
        &mut self,
        name: String,
        error: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_inline_tag_input(Some((name, error)), window, cx);
    }

    /// 启动侧栏原位新建文件夹；若侧栏当前收起，先展开以免输入框不可见。
    pub(crate) fn start_inline_new_folder(
        &mut self,
        parent: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_transient_overlays();
        if self.chrome.sidebar_collapsed {
            self.chrome.sidebar_collapsed = false;
            self.chrome.sidebar_spring.set(self.chrome.sidebar_w);
        }
        if let Some(pid) = &parent {
            self.navigation.collapsed_folders.remove(pid);
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(crate::i18n::t("文件夹名称")));
        input.read(cx).focus_handle(cx).focus(window, cx);
        let _observe = cx.observe(&input, |_, _, cx| cx.notify());
        let mut anim = crate::motion::Tween::new(0.0);
        if (cx.reduce_motion() || !crate::motion::ui_motion_enabled()) {
            anim.jump(1.0);
        } else {
            anim.retarget(1.0, crate::motion::SHORT_APPEAR_MS, crate::motion::Curve::EaseOut, web_time::Instant::now());
        }
        self.navigation.inline_folder = Some(InlineFolderEdit {
            mode: InlineFolderMode::New { parent },
            input,
            ime_esc_consumed: Rc::new(Cell::new(false)),
            ime_enter_consumed: Rc::new(Cell::new(false)),
            submitted_empty: false,
            server_error: None,
            anim,
            _observe,
        });
        cx.notify();
    }

    /// 启动侧栏原位重命名文件夹。
    pub(crate) fn start_inline_rename_folder(
        &mut self,
        id: String,
        current_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_transient_overlays();
        if self.chrome.sidebar_collapsed {
            self.chrome.sidebar_collapsed = false;
            self.chrome.sidebar_spring.set(self.chrome.sidebar_w);
        }
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(crate::i18n::t("文件夹名称"))
        });
        let old_name = current_name.clone();
        input.update(cx, |state, cx| {
            state.set_value(current_name, window, cx);
        });
        input.read(cx).focus_handle(cx).focus(window, cx);
        let _observe = cx.observe(&input, |_, _, cx| cx.notify());
        let mut anim = crate::motion::Tween::new(0.0);
        if (cx.reduce_motion() || !crate::motion::ui_motion_enabled()) {
            anim.jump(1.0);
        } else {
            anim.retarget(1.0, crate::motion::SHORT_APPEAR_MS, crate::motion::Curve::EaseOut, web_time::Instant::now());
        }
        self.navigation.inline_folder = Some(InlineFolderEdit {
            mode: InlineFolderMode::Rename { id, old_name },
            input,
            ime_esc_consumed: Rc::new(Cell::new(false)),
            ime_enter_consumed: Rc::new(Cell::new(false)),
            submitted_empty: false,
            server_error: None,
            anim,
            _observe,
        });
        cx.notify();
    }

    pub(crate) fn handle_folder_created(
        &mut self,
        library_root: std::path::PathBuf,
        result: std::result::Result<crate::api::Folder, String>,
        cx: &mut Context<Self>,
    ) {
        if let Err(e) = result {
            self.navigation.panel_move_pending = None;
            if folder_create_failure_without_library(&library_root, true) {
                self.notify_important(
                    "create-folder-failed",
                    crate::i18n::t("新建文件夹失败"),
                    e,
                    true,
                    None,
                );
                cx.notify();
                return;
            }
            if !folder_reply_same_library(
                self.lib.as_ref().map(|l| l.root.as_path()),
                &library_root,
            ) {
                return;
            }
            self.notify_important(
                "create-folder-failed",
                crate::i18n::t("新建文件夹失败"),
                e,
                true,
                None,
            );
            cx.notify();
            return;
        }
        let Ok(folder) = result else {
            return;
        };
        if !folder_reply_same_library(
            self.lib.as_ref().map(|l| l.root.as_path()),
            &library_root,
        ) {
            return;
        }
        self.refresh_stats();
        self.load_selection();
        self.request_query(false);
        // 搜索面板批量「移动」触发的建夹：回包后把所选图片归入新文件夹。
        let pending_move = self
            .navigation
            .panel_move_pending
            .clone()
            .filter(|pending| pending.matches_folder(&library_root, &folder.name));
        if let Some(pending) = pending_move {
            self.navigation.panel_move_pending = None;
            self.add_items_to_folder(pending.ids, folder.id.clone(), cx);
            cx.notify();
            return;
        }
        let name = folder.name.clone();
        self.push_undo_action(crate::UndoAction::CreatedFolder {
            id: folder.id,
            name: name.clone(),
            library_root,
        });
        self.notices.push_undo(
            crate::i18n::tf("已创建文件夹「{name}」", &[("name", name)]),
            web_time::Instant::now(),
        );
        cx.notify();
    }

    pub(crate) fn cancel_inline_folder(&mut self, cx: &mut Context<Self>) {
        if self.navigation.inline_folder.take().is_some() {
            cx.notify();
        }
    }

    fn inline_folder_dialog_kind(mode: &InlineFolderMode) -> Option<DialogKind> {
        match mode {
            InlineFolderMode::New { parent } => Some(DialogKind::NewFolder {
                parent: parent.clone(),
                parent_name: None,
            }),
            InlineFolderMode::Rename { id, old_name } => Some(DialogKind::RenameFolder {
                id: id.clone(),
                old_name: old_name.clone(),
            }),
            InlineFolderMode::NewTag => None,
        }
    }

    pub(crate) fn commit_inline_folder(&mut self, cx: &mut Context<Self>) {
        let Some((mode, raw, composing)) = self.navigation.inline_folder.as_ref().map(|e| {
            let st = e.input.read(cx);
            (e.mode.clone(), st.value().to_string(), st.is_composing())
        }) else {
            return;
        };
        let rename_unchanged = matches!(
            &mode,
            InlineFolderMode::Rename { old_name, .. } if raw.trim() == old_name.trim()
        );
        let is_tag = matches!(mode, InlineFolderMode::NewTag);
        let effective_raw = if is_tag {
            crate::ui::dialog::normalize_new_tag_input(&raw).to_string()
        } else {
            raw.clone()
        };
        match inline_folder_commit_step(&effective_raw, composing, rename_unchanged) {
            InlineFolderCommitStep::WaitComposing => return,
            InlineFolderCommitStep::EmptyError => {
                if let Some(e) = &mut self.navigation.inline_folder {
                    e.submitted_empty = true;
                }
                cx.notify();
                return;
            }
            // 对齐主稿 `editFolder`：重命名未改动原名时静默关闭，不报错也不发多余 Job。
            InlineFolderCommitStep::Unchanged => {
                self.cancel_inline_folder(cx);
                return;
            }
            InlineFolderCommitStep::Continue => {}
        }
        let validation = if is_tag {
            crate::ui::dialog::validate_new_tag(&raw, &self.collection.tags)
        } else {
            let Some(kind) = Self::inline_folder_dialog_kind(&mode) else {
                return;
            };
            dialog_validate(
                &kind,
                &raw,
                &self.collection.folders,
                &self.collection.tags,
                self.space,
            )
        };
        if !validation.can_confirm {
            cx.notify();
            return;
        }
        let text = validation.value;
        let scope = self.space.scope();
        if is_tag {
            self.dismiss_transient_overlays();
            self.pending_created_tag = Some(text.clone());
            self.pending_created_tag_scope = scope;
        }
        self.navigation.inline_folder = None;
        match mode {
            InlineFolderMode::New { parent } => {
                if !text.is_empty() {
                    if let Some(pid) = &parent {
                        self.navigation.collapsed_folders.remove(pid);
                    }
                    self.bg.send(Job::CreateFolder {
                        name: text,
                        parent,
                        scope,
                    });
                }
            }
            InlineFolderMode::Rename { id, .. } => {
                if !text.is_empty() {
                    self.bg.send(Job::RenameFolder { id, name: text });
                }
            }
            InlineFolderMode::NewTag => {
                if !text.is_empty() {
                    self.bg.send(Job::CreateTag {
                        name: text,
                        scope,
                    });
                }
            }
        }
        cx.notify();
    }

    /// 渲染 `31px` 原位 `.editFolder` 行及可选行内错误提示。
    pub(super) fn render_inline_folder_row(
        &mut self,
        depth: usize,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let (mode, input, esc_flag, enter_flag, mut submitted_empty, server_error) = {
            let e = self.navigation.inline_folder.as_ref()?;
            (
                e.mode.clone(),
                e.input.clone(),
                e.ime_esc_consumed.clone(),
                e.ime_enter_consumed.clone(),
                e.submitted_empty,
                e.server_error.clone(),
            )
        };
        let is_tag = matches!(mode, InlineFolderMode::NewTag);
        let (raw, composing) = {
            let st = input.read(cx);
            (st.value().to_string(), st.is_composing())
        };
        if !raw.trim().is_empty() && submitted_empty {
            submitted_empty = false;
            if let Some(e) = &mut self.navigation.inline_folder {
                e.submitted_empty = false;
            }
        }
        let validation = if is_tag {
            crate::ui::dialog::validate_new_tag(&raw, &self.collection.tags)
        } else {
            let Some(kind) = Self::inline_folder_dialog_kind(&mode) else {
                return None;
            };
            dialog_validate(
                &kind,
                &raw,
                &self.collection.folders,
                &self.collection.tags,
                self.space,
            )
        };
        let err_text = if is_tag {
            inline_tag_error_text(
                &raw,
                composing,
                submitted_empty,
                validation.error.as_deref(),
                server_error.as_deref(),
            )
        } else {
            inline_folder_error_text(
                &raw,
                composing,
                submitted_empty,
                validation.error.as_deref(),
            )
        };
        let has_err = err_text.is_some();
        let p = self.palette;
        let indent = super::folder_indent(depth, self.presented_sidebar_width());
        let row_id = if is_tag { "nav:inline-tag" } else { "nav:inline-folder" };
        let ok_id = if is_tag { "nav:inline-tag:ok" } else { "nav:inline-folder:ok" };
        let ok_hover = self.hover_value(ok_id);

        let in_esc = input.clone();
        let esc_set = esc_flag.clone();
        let in_enter = input.clone();
        let enter_set = enter_flag.clone();

        let row = h_flex()
            .id(row_id)
            .h(px(31.))
            .ml(px(indent))
            .pl(px(9.))
            .pr(px(4.))
            .gap(px(6.))
            .items_center()
            .rounded(px(crate::palette::RADIUS_CONTROL))
            .bg(p.raised)
            .border_1()
            .border_color(if has_err { p.danger } else { p.accent })
            .shadow(crate::ui::widgets::pill_shadow(p.is_dark))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.cancel_inline_folder(cx);
            }))
            .capture_action::<Escape>(move |_, _, cx| {
                if in_esc.read(cx).is_composing() {
                    esc_set.set(true);
                }
            })
            .capture_action::<Enter>(move |_, _, cx| {
                if in_enter.read(cx).is_composing() {
                    enter_set.set(true);
                }
            })
            .capture_key_down(cx.listener(move |this, ev: &KeyDownEvent, _, cx| {
                let key = ev.keystroke.key.as_str();
                if !matches!(key, "escape" | "enter" | "return") {
                    return;
                }
                let is_escape = key == "escape";
                let consumed = if is_escape {
                    esc_flag.replace(false)
                } else {
                    enter_flag.replace(false)
                };
                let composing = this
                    .navigation
                    .inline_folder
                    .as_ref()
                    .is_some_and(|e| e.input.read(cx).is_composing());
                // 组字态 Esc 先由输入法/InputState 消费（取消候选），这里只挡冒泡；
                // 同时吞掉长按重复，绝不冒泡到全局 Esc 清选区或触发提交。
                if consumed || composing || ev.is_held {
                    cx.stop_propagation();
                    return;
                }
                if is_escape {
                    this.cancel_inline_folder(cx);
                } else {
                    this.commit_inline_folder(cx);
                }
                cx.stop_propagation();
            }))
            .child(icon_el(
                if is_tag { IconName::Hash } else { IconName::Folder },
                metrics::ICON_ROW,
                if has_err { p.danger } else { p.text_secondary },
            ))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .child(Input::new(&input).appearance(false)),
            )
            .child(
                div()
                    .id(ok_id)
                    .flex_shrink_0()
                    .w(px(22.))
                    .h(px(22.))
                    .rounded(px(crate::palette::RADIUS_CHIP))
                    .bg(if validation.can_confirm {
                        alpha_mul(p.accent, 0.14 + ok_hover * 0.14)
                    } else {
                        alpha_mul(p.hover, ok_hover)
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon_el(
                        IconName::Check,
                        13.,
                        if validation.can_confirm {
                            p.accent
                        } else {
                            mix(p.text_tertiary, p.text_secondary, ok_hover)
                        },
                    ))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target(ok_id, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.commit_inline_folder(cx);
                    })),
            );

        let appear = self
            .navigation
            .inline_folder
            .as_ref()
            .map(|e| e.anim.value(web_time::Instant::now()).clamp(0.0, 1.0))
            .unwrap_or(1.0);
        let mut wrap = v_flex()
            .my(px(2.))
            .mt(px(2.0 - 4.0 * (1.0 - appear)))
            .opacity(appear)
            .gap(px(2.))
            .child(row);
        if let Some(err) = err_text {
            wrap = wrap.child(
                div()
                    .ml(px(indent + 6.))
                    .text_size(px(11.))
                    .text_color(p.danger)
                    .child(err),
            );
        }
        Some(wrap)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn inline_folder_error_only_shows_empty_after_submit_and_hides_while_composing() {
        assert_eq!(inline_folder_error_text("", false, false, None), None);
        assert_eq!(
            inline_folder_error_text("", false, true, None).as_deref(),
            Some("请填写文件夹名")
        );
        assert_eq!(inline_folder_error_text("", true, true, None), None);
        assert_eq!(inline_folder_error_text("a/b", false, false, Some("名称不能含斜杠")).as_deref(), Some("名称不能含斜杠"));
        assert_eq!(inline_folder_error_text("a/b", true, false, Some("名称不能含斜杠")), None);
        assert_eq!(inline_folder_error_text("   ", true, true, None), None);
    }

    #[::core::prelude::v1::test]
    fn inline_folder_commit_step_guards_ime_empty_and_unchanged_rename() {
        assert_eq!(inline_folder_commit_step("计划", true, false), InlineFolderCommitStep::WaitComposing);
        assert_eq!(inline_folder_commit_step("   ", false, false), InlineFolderCommitStep::EmptyError);
        assert_eq!(inline_folder_commit_step("原名", false, true), InlineFolderCommitStep::Unchanged);
        assert_eq!(inline_folder_commit_step("新名", false, false), InlineFolderCommitStep::Continue);
    }

    #[::core::prelude::v1::test]
    fn inline_tag_error_text_handles_empty_duplicate_server_error_and_composing() {
        assert_eq!(inline_tag_error_text("", false, false, None, None), None);
        assert_eq!(
            inline_tag_error_text("   ", false, true, None, None).as_deref(),
            Some("请填写标签名")
        );
        assert_eq!(inline_tag_error_text("#", false, true, None, None).as_deref(), Some("请填写标签名"));
        assert_eq!(inline_tag_error_text("## #", true, true, None, None), None);
        assert_eq!(
            inline_tag_error_text("#待读", false, false, Some("标签「#待读」已存在"), None).as_deref(),
            Some("标签「#待读」已存在")
        );
        assert_eq!(
            inline_tag_error_text("新标签", false, false, None, Some("旧标签关联清理未完成")).as_deref(),
            Some("旧标签关联清理未完成")
        );
        assert_eq!(inline_tag_error_text("新标签", false, false, None, None), None);
    }

    #[::core::prelude::v1::test]
    fn inline_tag_hash_only_is_empty_before_commit() {
        use crate::ui::dialog::normalize_new_tag_input;
        assert_eq!(normalize_new_tag_input(" ## # "), "");
        assert_eq!(
            inline_folder_commit_step(normalize_new_tag_input(" ## # "), false, false),
            InlineFolderCommitStep::EmptyError
        );
        assert_eq!(
            inline_folder_commit_step(normalize_new_tag_input(" #设计 "), false, false),
            InlineFolderCommitStep::Continue
        );
    }

    #[::core::prelude::v1::test]
    fn folder_reply_requires_real_same_library_root() {
        use std::path::Path;
        assert!(folder_reply_same_library(Some(Path::new("/lib/a")), Path::new("/lib/a")));
        assert!(!folder_reply_same_library(Some(Path::new("/lib/a")), Path::new("/lib/b")));
        assert!(!folder_reply_same_library(None, Path::new("/lib/a")));
        assert!(!folder_reply_same_library(Some(Path::new("/lib/a")), Path::new("")));
        // 无库时后台以空库根返回失败：必须被识别为需要明确提示。
        assert!(folder_create_failure_without_library(Path::new(""), true));
        assert!(!folder_create_failure_without_library(Path::new(""), false));
        assert!(!folder_create_failure_without_library(Path::new("/lib/a"), true));
    }
}
