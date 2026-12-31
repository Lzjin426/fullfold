//! 设置 → 云同步：冲突原稿只读查看与标题原稿采用（保留原有能力）。

use fullfold_core::CloudSyncConflictKind;
use gpui_kit::component::input::{Textarea, TextareaState};

use super::rows::*;
use super::*;
use crate::Job;
use crate::state::cloud_credentials::is_body_conflict_path;

impl AppView {
    fn ensure_cloud_conflict_body_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        text: &str,
    ) -> Entity<TextareaState> {
        if let Some(input) = self.cloud_sync.conflict_body.input.clone() {
            if input.read(cx).value() != text {
                input.update(cx, |state, cx| state.set_value(text, window, cx));
            }
            return input;
        }
        let text = text.to_string();
        let w = &mut *window;
        let input = cx.new(move |cx| {
            let mut state = TextareaState::new(w, cx);
            state.set_value(text, w, cx);
            state
        });
        self.cloud_sync.conflict_body.input = Some(input.clone());
        input
    }

    pub(super) fn cloud_conflicts_block(
        &mut self,
        s: &SettingsStyle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let conflicts = self.cloud_sync.conflicts.clone();
        let pending = self.cloud_sync.conflicts_pending;
        let error = self.cloud_sync.conflicts_error.clone();
        let resolve_pending = self.cloud_sync.resolve_pending.clone();
        let body_loading = self.cloud_sync.conflict_body.loading_id.clone();
        let body_loaded = self.cloud_sync.conflict_body.loaded_id.clone();
        let body_error = self.cloud_sync.conflict_body.error.clone();
        let body_text = self.cloud_sync.conflict_body.text.clone();
        let refresh_id = "set:conn:cloud:conflicts-refresh";
        let mut block = v_flex().w_full().gap(px(5.)).child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(s.text_strong)
                        .child(crate::i18n::t("冲突原稿")),
                )
                .child(
                    self.cloud_hover_button(
                        s,
                        refresh_id,
                        SettingsButtonKind::Ghost,
                        crate::i18n::t("刷新").to_string(),
                        !pending,
                        cx,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.cloud_sync_request_conflicts(cx);
                    })),
                ),
        );
        if pending {
            block = block.child(muted_note(s, crate::i18n::t("正在读取冲突原稿…")));
            return block;
        }
        if let Some(error) = error {
            block = block.child(
                div()
                    .text_size(px(11.5))
                    .text_color(self.palette.danger)
                    .child(error),
            );
            return block;
        }
        if conflicts.is_empty() {
            block = block.child(muted_note(s, crate::i18n::t("没有待处理的冲突原稿")));
            return block;
        }
        for (conflict_index, conflict) in conflicts.into_iter().enumerate() {
            let item_id = conflict.item_id.clone();
            let mut card = v_flex()
                .w_full()
                .rounded(px(CONTROL_RADIUS))
                .bg(s.control_bg)
                .p(px(9.))
                .gap(px(4.));
            match conflict.kind {
                CloudSyncConflictKind::Title => {
                    card = card.child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.text_strong)
                            .child(crate::i18n::tf(
                                "标题冲突：{}",
                                &[("0", conflict.item_title.clone())],
                            )),
                    );
                    if let Some(current) = conflict.current_title.clone() {
                        card = card.child(
                            div()
                                .w_full()
                                .min_w(px(0.))
                                .whitespace_normal()
                                .text_size(px(11.5))
                                .text_color(s.text2)
                                .child(crate::i18n::tf("当前展示：{}", &[("0", current)])),
                        );
                    }
                    for (index, original) in conflict.original_titles.iter().enumerate() {
                        let original = original.clone();
                        let item_id = item_id.clone();
                        let id = format!(
                            "set:conn:cloud:use-title-{}-{conflict_index}-{index}",
                            conflict.id
                        );
                        let hover = self.hover_value(&id);
                        let hover_id = id.clone();
                        let row = h_flex()
                            .w_full()
                            .min_w(px(0.))
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .whitespace_normal()
                                    .text_size(px(11.5))
                                    .text_color(s.text2)
                                    .child(crate::i18n::tf(
                                        "原稿 {}：{}",
                                        &[("0", format!("{}", index + 1)), ("1", original.clone())],
                                    )),
                            )
                            .child(
                                small_button(s, &id, crate::i18n::t("采用此原稿"), hover)
                                    .when(resolve_pending.is_some(), |d| d.opacity(0.55))
                                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                                        this.set_hover_target(
                                            &hover_id,
                                            if *hovered { 1. } else { 0. },
                                        );
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        if this.cloud_sync.resolve_pending.is_none() {
                                            this.cloud_sync_resolve_title(&item_id, &original, cx);
                                        }
                                    })),
                            );
                        card = card.child(row);
                    }
                    card = card.child(muted_note(
                        s,
                        crate::i18n::t("采用后会作为新的本地标题变更，在下次同步上传并清除冲突。"),
                    ));
                }
                CloudSyncConflictKind::Attachment => {
                    let relative = conflict.relative_path.clone().unwrap_or_default();
                    let is_body = is_body_conflict_path(&relative);
                    let heading = if is_body {
                        crate::i18n::tf("正文冲突副本：{}", &[("0", relative.clone())])
                    } else {
                        crate::i18n::tf("附件冲突副本：{}", &[("0", relative.clone())])
                    };
                    card = card.child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(s.text_strong)
                            .child(heading),
                    );
                    card = card.child(
                        div()
                            .w_full()
                            .min_w(px(0.))
                            .whitespace_normal()
                            .text_size(px(11.5))
                            .text_color(s.text2)
                            .child(crate::i18n::tf(
                                "{} · {} · {} 字节",
                                &[
                                    ("0", conflict.item_title.clone()),
                                    ("1", relative.clone()),
                                    ("2", format!("{}", conflict.bytes)),
                                ],
                            )),
                    );
                    if let Some(path) = conflict.file_path.clone() {
                        card = card.child(
                            div()
                                .w_full()
                                .min_w(px(0.))
                                .whitespace_normal()
                                .text_size(px(11.5))
                                .text_color(s.text2)
                                .child(crate::i18n::tf(
                                    "所在位置：{}",
                                    &[("0", path.display().to_string())],
                                )),
                        );
                        let mut buttons = h_flex().w_full().flex_wrap().gap(px(8.));
                        if is_body {
                            let view_id = format!("set:conn:cloud:conflict-body-{conflict_index}");
                            let hover = self.hover_value(&view_id);
                            let hover_id = view_id.clone();
                            let conflict_id = conflict.id.clone();
                            let path_for_view = path.clone();
                            let loading = body_loading.as_deref() == Some(conflict.id.as_str());
                            let label = if loading {
                                crate::i18n::t("正在读取正文原稿…").to_string()
                            } else {
                                crate::i18n::t("查看正文原稿").to_string()
                            };
                            buttons = buttons.child(
                                small_button(s, &view_id, label, hover)
                                    .when(loading, |d| d.opacity(0.55))
                                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                                        this.set_hover_target(
                                            &hover_id,
                                            if *hovered { 1. } else { 0. },
                                        );
                                        cx.notify();
                                    }))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.cloud_sync_request_conflict_body(
                                            &conflict_id,
                                            &path_for_view,
                                            cx,
                                        );
                                    })),
                            );
                        }
                        let reveal_id = format!("set:conn:cloud:conflict-reveal-{conflict_index}");
                        let hover = self.hover_value(&reveal_id);
                        let hover_id = reveal_id.clone();
                        let path_reveal = path.clone();
                        buttons = buttons.child(
                            ghost_button(s, &reveal_id, crate::i18n::t("在文件夹中显示"), hover)
                                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                                    this.set_hover_target(
                                        &hover_id,
                                        if *hovered { 1. } else { 0. },
                                    );
                                    cx.notify();
                                }))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.bg.send(Job::RevealPath {
                                        path: path_reveal.clone(),
                                    });
                                    cx.notify();
                                })),
                        );
                        card = card.child(buttons);
                    }
                    if is_body {
                        if let Some(error) = body_error.clone() {
                            card = card.child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(self.palette.danger)
                                    .child(error),
                            );
                        }
                        if body_loaded.as_deref() == Some(conflict.id.as_str())
                            && let Some(text) = body_text.clone()
                        {
                            let input = self.ensure_cloud_conflict_body_input(window, cx, &text);
                            card = card.child(
                                v_flex()
                                    .id(format!(
                                        "set:conn:cloud:conflict-body-view-{conflict_index}"
                                    ))
                                    .w_full()
                                    .rounded(px(CONTROL_RADIUS))
                                    .bg(s.group_bg)
                                    .p(px(8.))
                                    .child(
                                        Textarea::new(&input)
                                            .appearance(false)
                                            .bordered(false)
                                            .readonly(true)
                                            .h(px(180.))
                                            .w_full()
                                            .text_size(px(11.5))
                                            .text_color(s.text),
                                    ),
                            );
                        }
                        card = card.child(muted_note(
                            s,
                            crate::i18n::t(
                                "正文原稿只在应用内以只读方式显示并保留原文，不会自动用系统程序打开；可在文件夹中定位后手动整理。",
                            ),
                        ));
                    } else {
                        card = card.child(muted_note(
                            s,
                            crate::i18n::t(
                                "两份原稿均已保留，不会自动覆盖，也不会自动用系统程序打开云端附件；可在文件夹中定位后手动整理。",
                            ),
                        ));
                    }
                }
            }
            block = block.child(card);
        }
        block
    }
}
