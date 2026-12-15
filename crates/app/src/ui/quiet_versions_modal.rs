//! Quiet 版本历史弹窗：列出条目目录 `versions/` 下的快照（时间 / rev / 大小 / 来源），
//! 点开只读查看完整正文快照与批注清单。视觉与「导出到 Quiet」弹窗同源。

use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::text::TextView;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use crate::api::{ItemId, QuietVersion};
use crate::bg::Job;
use crate::palette::{alpha_mul, Palette, RADIUS_CARD, RADIUS_CHIP, RADIUS_CONTROL, RADIUS_DIALOG};
use crate::ui::widgets::*;
use crate::AppView;

const DIALOG_W: f32 = 640.0;
const DIALOG_H: f32 = 620.0;
const LIST_H: f32 = 372.0;
const ROW_H: f32 = 44.0;

pub(crate) struct QuietVersionsDialog {
    pub id: ItemId,
    pub title: String,
    pub loading: bool,
    pub error: Option<String>,
    pub versions: Vec<QuietVersion>,
    pub selected: Option<QuietVersionView>,
    /// 已点「用此版本恢复正文」，等待二次确认。
    pub confirm_restore: bool,
    /// 恢复请求进行中。
    pub restoring: bool,
    /// 本弹窗发起的手动同步代次；用于屏蔽并发自动扫描回包。
    pub sync_gen: Option<u64>,
}

impl QuietVersionsDialog {
    /// 同步结束时收掉「读取版本列表」转圈：无论有没有新版本、还是报错，loading 必须归零。
    pub(crate) fn settle_sync(&mut self, error: Option<&str>) {
        self.loading = false;
        self.restoring = false;
        if let Some(err) = error {
            self.error = Some(err.to_string());
        }
    }

    /// 判断某条同步消息是否归属本弹窗发起的手动同步。
    pub(crate) fn matches_sync(&self, sync_gen: u64, manual: bool) -> bool {
        match self.sync_gen {
            Some(want) => manual && sync_gen == want,
            None => manual,
        }
    }

    /// 只响应对应手动同步代次的回包；并发自动扫描绝不提前关掉 loading。
    pub(crate) fn settle_sync_for(&mut self, sync_gen: u64, manual: bool, error: Option<&str>) -> bool {
        if !self.matches_sync(sync_gen, manual) {
            return false;
        }
        self.sync_gen = None;
        self.settle_sync(error);
        true
    }
}

pub(crate) struct QuietVersionView {
    pub file: String,
    pub rev: String,
    /// 版本序号（1 = 最早），列表与查看页统一用「版本 #N」。
    pub number: usize,
    pub synced_at: i64,
    pub loading: bool,
    pub error: Option<String>,
    pub content: String,
}

/// 版本列表时间：`2026-12-12 21:56:07`；只用于版本卡，不做相对时间。
pub(crate) fn fmt_stamp(ms: i64) -> String {
    use chrono::{Local, TimeZone};
    Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|dt| dt.format("%Y-%m-%d %H:%M:%S").to_string())
        .unwrap_or_default()
}

/// 版本序号文案：1 = 最早一版；列表与查看页统一格式。
pub(crate) fn version_label(number: usize) -> String {
    crate::i18n::tf("版本 #{number}", &[("number", format!("{}", number))])
}

fn version_action_button(
    p: &Palette,
    key: &str,
    label: &str,
    primary: bool,
    hover: f32,
) -> Stateful<Div> {
    text_button(
        p,
        key,
        if primary {
            TextButtonKind::Primary
        } else {
            TextButtonKind::Secondary
        },
        hover,
    )
    .cursor_pointer()
    .child(label.to_string())
}

impl AppView {
    pub fn open_quiet_versions(&mut self, id: ItemId, cx: &mut Context<Self>) {
        // 双向同步关闭：版本历史属于双向同步入口，任何路径都不得打开。
        if !crate::state::quiet_integration::QUIET_TWO_WAY_SYNC_ENABLED {
            return;
        }
        self.dismiss_transient_overlays();
        let title = self
            .clip_reader
            .as_ref()
            .filter(|clip| clip.id == id)
            .and_then(|clip| clip.item.as_ref().map(|item| item.title.clone()))
            .or_else(|| {
                self.collection.items
                    .iter()
                    .find(|item| item.id == id)
                    .map(|item| item.title.clone())
            })
            .unwrap_or_else(|| crate::i18n::t("Quiet 版本").to_string());
        self.quiet_integration.quiet_versions = Some(QuietVersionsDialog {
            id: id.clone(),
            title,
            loading: true,
            error: None,
            versions: Vec::new(),
            selected: None,
            confirm_restore: false,
            restoring: false,
            sync_gen: None,
        });
        self.bg.send(Job::QuietVersions(id));
        cx.notify();
    }

    pub fn close_quiet_versions(&mut self) {
        self.quiet_integration.quiet_versions = None;
    }

    /// Esc：先退出只读查看，再关弹窗。
    pub fn quiet_versions_escape(&mut self) {
        let viewing = self
            .quiet_integration.quiet_versions
            .as_ref()
            .map(|dlg| dlg.selected.is_some())
            .unwrap_or(false);
        if viewing {
            self.quiet_versions_back();
        } else {
            self.close_quiet_versions();
        }
    }

    pub fn quiet_versions_back(&mut self) {
        if let Some(dlg) = &mut self.quiet_integration.quiet_versions {
            dlg.selected = None;
            dlg.confirm_restore = false;
        }
    }

    pub fn handle_quiet_versions(
        &mut self,
        id: ItemId,
        result: std::result::Result<Vec<QuietVersion>, String>,
    ) {
        let Some(dlg) = &mut self.quiet_integration.quiet_versions else {
            return;
        };
        if dlg.id != id {
            return;
        }
        dlg.loading = false;
        dlg.restoring = false;
        dlg.confirm_restore = false;
        dlg.sync_gen = None;
        match result {
            Ok(versions) => {
                dlg.error = None;
                dlg.versions = versions;
            }
            Err(e) => dlg.error = Some(e),
        }
    }

    pub fn select_quiet_version(&mut self, file: String) {
        let Some(dlg) = &mut self.quiet_integration.quiet_versions else {
            return;
        };
        let Some((ix, meta)) = dlg
            .versions
            .iter()
            .enumerate()
            .find(|(_, v)| v.file == file)
        else {
            return;
        };
        let id = dlg.id.clone();
        dlg.selected = Some(QuietVersionView {
            file: file.clone(),
            rev: meta.rev.clone(),
            number: dlg.versions.len() - ix,
            synced_at: meta.synced_at,
            loading: true,
            error: None,
            content: String::new(),
        });
        self.bg.send(Job::QuietVersionRead { id, file });
    }

    pub fn handle_quiet_version_content(
        &mut self,
        id: ItemId,
        file: String,
        result: std::result::Result<String, String>,
    ) {
        let Some(dlg) = &mut self.quiet_integration.quiet_versions else {
            return;
        };
        if dlg.id != id {
            return;
        }
        let Some(view) = dlg.selected.as_mut().filter(|view| view.file == file) else {
            return;
        };
        view.loading = false;
        match result {
            Ok(content) => view.content = content,
            Err(e) => view.error = Some(e),
        }
    }

    pub fn render_quiet_versions_dialog(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let dlg = self.quiet_integration.quiet_versions.as_ref()?;
        let p = self.palette;
        let title = dlg.title.clone();
        let loading = dlg.loading;
        let dlg_id = dlg.id.clone();
        let error = dlg.error.clone();
        let versions = dlg.versions.clone();
        let selected = dlg.selected.as_ref().map(|view| {
            (
                view.file.clone(),
                view.rev.clone(),
                view.number,
                view.synced_at,
                view.loading,
                view.error.clone(),
                view.content.clone(),
            )
        });
        let confirm_restore = dlg.confirm_restore;
        let restoring = dlg.restoring;

        // ---- 顶栏 ----
        let subtitle = if selected.is_some() {
            crate::i18n::t("版本快照 · 只读查看").to_string()
        } else {
            crate::i18n::t("每次 Quiet 正文或批注变化都会存一份快照").to_string()
        };
        let header = h_flex()
            .flex_shrink_0()
            .px(px(24.))
            .pt(px(16.))
            .pb(px(12.))
            .gap(px(12.))
            .items_start()
            .justify_between()
            .border_b_1()
            .border_color(p.divider)
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(3.))
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child(crate::i18n::t("Quiet 版本历史")),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(p.text_tertiary)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(format!("{title} · {subtitle}")),
                    ),
            )
            .child(
                h_flex()
                    .gap(px(6.))
                    .items_center()
                    .child({
                        let hover = self.hover_value("qv:sync");
                        version_action_button(&p, "qv:sync", crate::i18n::t("立即同步"), false, hover)
                            .h(px(26.))
                            .px(px(10.))
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("qv:sync", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener({
                                let id = dlg_id.clone();
                                move |this, _: &ClickEvent, _, cx| {
                                    let sync_gen = this.quiet_integration.begin_sync(true);
                                    if let Some(dlg) = &mut this.quiet_integration.quiet_versions {
                                        if dlg.id == id {
                                            dlg.loading = true;
                                            dlg.sync_gen = Some(sync_gen);
                                        }
                                    }
                                    this.bg.send(Job::QuietSyncDoc {
                                        id: id.clone(),
                                        manual: true,
                                        sync_gen,
                                    });
                                    this.show_notice(crate::i18n::t("正在与 Quiet 同步…").to_string());
                                    cx.notify();
                                }
                            }))
                    })
                    .child({
                let hover = self.hover_value("qv:close");
                div()
                    .id("qv:close")
                    .w(px(26.))
                    .h(px(26.))
                    .rounded(px(RADIUS_CONTROL))
                    .bg(alpha_mul(p.hover, hover))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon_el(IconName::X, 14., p.text_secondary))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("qv:close", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.close_quiet_versions();
                        cx.notify();
                    }))
                    }),
            );

        // ---- 正文：列表 / 只读快照 ----
        let mut body = v_flex()
            .id("qv:body")
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scrollbar()
            .px(px(24.))
            .py(px(14.))
            .gap(px(10.));

        if let Some(err) = error {
            body = body.child(
                h_flex()
                    .w_full()
                    .gap(px(8.))
                    .items_start()
                    .p(px(10.))
                    .rounded(px(RADIUS_CARD))
                    .bg(alpha_mul(p.danger, 0.10))
                    .border_1()
                    .border_color(alpha_mul(p.danger, 0.32))
                    .child(icon_el(IconName::CircleAlert, 14., p.danger))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(11.5))
                            .line_height(relative(1.5))
                            .text_color(p.danger)
                            .child(err),
                    ),
            );
        }

        if let Some((file, _rev, number, synced_at, view_loading, view_error, content)) = selected {
            // 返回行
            let back_hover = self.hover_value("qv:back");
            body = body.child(
                h_flex()
                    .id("qv:back")
                    .gap(px(6.))
                    .items_center()
                    .h(px(26.))
                    .px(px(8.))
                    .rounded(px(RADIUS_CHIP))
                    .bg(alpha_mul(p.hover, back_hover))
                    .cursor_pointer()
                    .text_size(px(12.))
                    .text_color(p.text_secondary)
                    .child(icon_el(IconName::ChevronLeft, 13., p.text_secondary))
                    .child(crate::i18n::t("返回版本列表"))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("qv:back", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.quiet_versions_back();
                        cx.notify();
                    })),
            );
            body = body.child(
                h_flex()
                    .gap(px(8.))
                    .items_baseline()
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text)
                            .child(fmt_stamp(synced_at)),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(p.text_tertiary)
                            .child(version_label(number)),
                    ),
            );
            // 查看页操作：复制全文 / 用此版本恢复正文（二次确认）。
            let copy_h = self.hover_value("qv:copy");
            let restore_h = self.hover_value("qv:restore");
            let restore_file = file.clone();
            let mut actions = h_flex().gap(px(8.)).items_center().child(
                version_action_button(&p, "qv:copy", crate::i18n::t("复制全文"), false, copy_h)
                    .h(px(26.))
                    .px(px(10.))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("qv:copy", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        let Some(dlg) = &this.quiet_integration.quiet_versions else {
                            return;
                        };
                        let Some(view) = dlg.selected.as_ref() else {
                            return;
                        };
                        if view.content.is_empty() {
                            return;
                        }
                        cx.write_to_clipboard(ClipboardItem::new_string(view.content.clone()));
                        this.show_notice(crate::i18n::t("已复制版本全文").to_string());
                        cx.notify();
                    })),
            );
            if !view_loading && view_error.is_none() && !content.is_empty() {
                if restoring {
                    actions = actions.child(
                        h_flex()
                            .gap(px(6.))
                            .items_center()
                            .child(icon_el(IconName::LoaderCircle, 12., p.text_tertiary))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(p.text_tertiary)
                                    .child(crate::i18n::t("正在恢复 Quiet 正文…")),
                            ),
                    );
                } else {
                    actions = actions.child(
                        version_action_button(&p, "qv:restore", crate::i18n::t("用此版本恢复正文"), false, restore_h)
                            .h(px(26.))
                            .px(px(10.))
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("qv:restore", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                if let Some(dlg) = &mut this.quiet_integration.quiet_versions {
                                    dlg.confirm_restore = true;
                                }
                                cx.notify();
                            })),
                    );
                }
            }
            body = body.child(actions);
            if confirm_restore {
                let confirm_h = self.hover_value("qv:restore-confirm");
                let cancel_h = self.hover_value("qv:restore-cancel");
                body = body.child(
                    v_flex()
                        .w_full()
                        .gap(px(8.))
                        .p(px(10.))
                        .rounded(px(RADIUS_CARD))
                        .bg(alpha_mul(p.danger, 0.08))
                        .border_1()
                        .border_color(alpha_mul(p.danger, 0.28))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .line_height(relative(1.5))
                                .text_color(p.text_secondary)
                                .child(crate::i18n::t("将把 Quiet 里的正文整体替换为这个版本；Quiet 会保留当前内容的历史记录，可再从「版本历史」找回。")),
                        )
                        .child(
                            h_flex()
                                .justify_end()
                                .gap(px(8.))
                                .child(
                                    version_action_button(&p, "qv:restore-cancel", crate::i18n::t("取消"), false, cancel_h)
                                        .h(px(26.))
                                        .px(px(10.))
                                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                            this.set_hover_target("qv:restore-cancel", if *h { 1. } else { 0. });
                                            cx.notify();
                                        }))
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                            if let Some(dlg) = &mut this.quiet_integration.quiet_versions {
                                                dlg.confirm_restore = false;
                                            }
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    version_action_button(&p, "qv:restore-confirm", crate::i18n::t("确认恢复"), true, confirm_h)
                                        .h(px(26.))
                                        .px(px(10.))
                                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                            this.set_hover_target("qv:restore-confirm", if *h { 1. } else { 0. });
                                            cx.notify();
                                        }))
                                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                            let Some(dlg) = &mut this.quiet_integration.quiet_versions else {
                                                return;
                                            };
                                            if dlg.restoring {
                                                return;
                                            }
                                            let id = dlg.id.clone();
                                            dlg.restoring = true;
                                            dlg.confirm_restore = false;
                                            this.bg.send(Job::QuietVersionRestore {
                                                id,
                                                file: restore_file.clone(),
                                            });
                                            cx.notify();
                                        })),
                                ),
                        ),
                );
            }
            let view_box = v_flex()
                .w_full()
                .rounded(px(RADIUS_CARD))
                .bg(p.canvas)
                .border_1()
                .border_color(p.divider)
                .p(px(14.))
                .gap(px(4.));
            let view_box = if view_loading {
                view_box
                    .h(px(180.))
                    .items_center()
                    .justify_center()
                    .child(icon_el(IconName::LoaderCircle, 15., p.text_tertiary))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(p.text_tertiary)
                            .child(crate::i18n::t("正在读取快照…")),
                    )
            } else if let Some(err) = view_error {
                view_box.child(
                    div()
                        .text_size(px(11.5))
                        .line_height(relative(1.5))
                        .text_color(p.danger)
                        .child(err),
                )
            } else {
                view_box.h(px(300.)).child(
                    TextView::markdown(
                        SharedString::from(format!("qv:content:{file}")),
                        SharedString::from(content),
                    )
                    .selectable(true)
                    .scrollable(true)
                    .size_full(),
                )
            };
            let _ = file;
            body = body.child(view_box);
        } else if loading {
            body = body.child(
                v_flex()
                    .w_full()
                    .h(px(160.))
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .child(icon_el(IconName::LoaderCircle, 15., p.text_tertiary))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(p.text_tertiary)
                            .child(crate::i18n::t("正在读取版本列表…")),
                    ),
            );
        } else if versions.is_empty() {
            body = body.child(
                v_flex()
                    .w_full().h(px(160.)).items_center().justify_center().gap(px(6.))
                    .child(icon_el(IconName::FileClock, 16., p.text_tertiary))
                    .child(div().text_size(px(12.)).text_color(p.text_tertiary).child(crate::i18n::t("还没有版本快照")))
                    .child(
                        div()
                            .text_size(px(11.)).text_color(p.text_tertiary)
                            .child(crate::i18n::t("点「立即同步」检查 Quiet 新改动；更新到本文前会自动备份旧正文")),
                    ),
            );
        } else {
            let mut list = v_flex()
                .id("qv:list")
                .max_h(px(LIST_H))
                .w_full()
                .rounded(px(RADIUS_CARD))
                .bg(p.canvas)
                .border_1()
                .border_color(p.divider)
                .p(px(4.))
                .gap(px(2.))
                .overflow_y_scrollbar();
            for (ix, version) in versions.iter().enumerate() {
                let key = format!("qv:row:{}", version.file);
                let hover = self.hover_value(&key);
                let file = version.file.clone();
                let row = h_flex()
                    .id(key.clone())
                    .h(px(ROW_H))
                    .flex_shrink_0()
                    .px(px(10.))
                    .gap(px(10.))
                    .rounded(px(crate::palette::concentric_radius(RADIUS_CARD, 4.)))
                    .bg(alpha_mul(p.hover, hover))
                    .items_center()
                    .cursor_pointer()
                    .child(
                        div()
                            .flex_shrink_0().w(px(24.)).h(px(24.))
                            .rounded(px(RADIUS_CHIP)).bg(p.accent_soft)
                            .flex().items_center().justify_center()
                            .child(div().text_size(px(10.5)).font_weight(FontWeight::SEMIBOLD).text_color(p.accent).child(format!("{}", versions.len() - ix))),
                    )
                    .child(
                        v_flex()
                            .flex_1().min_w(px(0.)).gap(px(1.))
                            .child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(p.text).child(fmt_stamp(version.synced_at)))
                            .child(
                                div()
                                    .text_size(px(11.)).text_color(p.text_tertiary)
                                    .overflow_hidden().whitespace_nowrap().text_ellipsis()
                                    .child(format!("{} · {}", version_label(versions.len() - ix), crate::video_intake::bytes_label(version.bytes))),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0().max_w(px(180.))
                            .overflow_hidden().whitespace_nowrap().text_ellipsis()
                            .text_size(px(11.)).text_color(p.text_tertiary)
                            .child(version.doc.clone()),
                    )
                    .child(icon_el(IconName::ChevronRight, 12., p.text_tertiary))
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(&key, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.select_quiet_version(file.clone());
                        cx.notify();
                    }));
                list = list.child(row);
            }
            body = body.child(list);
        }

        // ---- 壳层 ----
        let shell_w = DIALOG_W.min((self.viewport_w - 32.0).max(320.0));
        let shell_h = (self.viewport_h - 48.0).clamp(360.0, DIALOG_H);
        let mut shell = v_flex()
            .relative()
            .w(px(shell_w))
            .h(px(shell_h))
            .rounded(px(RADIUS_DIALOG))
            .overflow_hidden()
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    this.quiet_versions_escape();
                    cx.stop_propagation();
                    cx.notify();
                }
            }));
        shell = shell.child(header).child(body);

        Some(
            crate::ui::shared::modal_shell::frame()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_move(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.close_quiet_versions();
                        cx.notify();
                    }),
                )
                .child(crate::ui::shared::modal_shell::backdrop(hsla(0., 0., 0.04, 0.48)))
                .child(
                    crate::ui::shared::modal_shell::centered()
                        .child(shell),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{fmt_stamp, version_label, QuietVersionsDialog};

    #[test]
    fn version_label_uses_readable_ordinal() {
        assert_eq!(version_label(1), "版本 #1");
        assert_eq!(version_label(12), "版本 #12");
    }

    #[test]
    fn fmt_stamp_renders_local_datetime() {
        let text = fmt_stamp(1_700_000_000_000);
        assert_eq!(text.len(), "2023-11-15 06:13:20".len(), "{text}");
        assert!(text.contains('-') && text.contains(':'), "{text}");
    }

    #[test]
    fn settle_sync_always_clears_loading() {
        let dialog = |loading: bool, sync_gen: Option<u64>| QuietVersionsDialog {
            id: "item".into(),
            title: "t".into(),
            loading,
            error: None,
            versions: Vec::new(),
            selected: None,
            confirm_restore: false,
            restoring: loading,
            sync_gen,
        };
        // 没有新版本：loading 归零，不报错。
        let mut dlg = dialog(true, Some(2));
        // 并发自动扫描（manual=false, gen=1）绝不能提前关掉手动同步转圈！
        assert!(!dlg.settle_sync_for(1, false, Some("自动扫描错误")));
        assert!(dlg.loading && dlg.error.is_none() && dlg.sync_gen == Some(2));
        // 旧代次手动同步也不能关掉新代次。
        assert!(!dlg.settle_sync_for(1, true, None));
        assert!(dlg.loading);
        // 对应代次手动同步回包才收掉 loading。
        assert!(dlg.settle_sync_for(2, true, None));
        assert!(!dlg.loading && !dlg.restoring && dlg.sync_gen.is_none());
        assert!(dlg.error.is_none());
        // 同步失败：同样结束转圈，并把可读错误放进弹窗。
        let mut dlg = dialog(true, Some(3));
        assert!(dlg.settle_sync_for(3, true, Some("Quiet 连接组件不可用")));
        assert!(!dlg.loading && !dlg.restoring);
        assert_eq!(dlg.error.as_deref(), Some("Quiet 连接组件不可用"));
    }
}
