//! 首次连接「选择同步范围」/「稍后设置」/运行态「同步范围」与「首次同步」进度区块。
//!
//! 视觉按 20261225 定稿原型 1:1（容量条 = 云端已用 + 预计上传、分类列表数量与大小、
//! 未知/不足提示、稍后设置/开始同步）；所有颜色/圆角/按钮/分组取共享原语。

use super::*;
use super::widgets::*;
use crate::palette::alpha_mul;

/// 16×16 勾选框（定稿原型墨黑选中态，取共享 `ink` 令牌）。
fn scope_checkbox(s: &SettingsStyle, checked: bool) -> Div {
    let box_el = div()
        .w(px(16.))
        .h(px(16.))
        .flex_shrink_0()
        .rounded(px(4.))
        .flex()
        .items_center()
        .justify_center()
        .bg(if checked { s.ink } else { s.group_bg });
    let box_el = crate::ui::widgets::with_hairline_border(
        box_el,
        if checked { s.ink } else { s.border_soft },
    );
    if checked {
        box_el.child(icon_el(IconName::Check, 11., s.ink_fg))
    } else {
        box_el
    }
}

/// 分类统计文案（`1,284 张 · 2.3 GB`）；库存未就绪时显示「正在统计…」。
fn scope_stats_label(stats: Option<ScopeCategoryStats>, category: ScopeCategory) -> String {
    let Some(stats) = stats else {
        return "正在统计…".to_string();
    };
    let unit = match category {
        ScopeCategory::Images => "张",
        ScopeCategory::Clips => "篇",
        ScopeCategory::Videos => "个",
    };
    format!(
        "{} {} · {}",
        format_scope_count(stats.count),
        unit,
        format_scope_size(stats.bytes)
    )
}

fn scope_category_row(
    s: &SettingsStyle,
    key: &'static str,
    category: ScopeCategory,
    checked: bool,
    stats: Option<ScopeCategoryStats>,
    desc: Option<&'static str>,
) -> Stateful<Div> {
    let mut text = v_flex().flex_1().min_w(px(0.)).gap(px(2.)).child(
        div()
            .text_size(px(13.))
            .text_color(s.text)
            .child(category.label()),
    );
    if let Some(desc) = desc {
        text = text.child(
            div()
                .text_size(px(11.5))
                .line_height(relative(1.4))
                .text_color(s.text2)
                .child(desc),
        );
    }
    h_flex()
        .id(key)
        .relative()
        .w_full()
        .min_w(px(0.))
        .min_h(px(51.))
        .py(px(9.))
        .px(px(12.))
        .gap(px(10.))
        .items_center()
        .cursor_pointer()
        .child(scope_checkbox(s, checked))
        .child(text)
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(12.))
                .text_color(s.text2)
                .child(scope_stats_label(stats, category)),
        )
}

fn scope_legend_dot(color: Hsla) -> Div {
    div().w(px(7.)).h(px(7.)).rounded(px(4.)).bg(color)
}

/// 容量条卡片（云端已用 + 预计上传；未知态显示斜纹占位、不画填充）。
fn scope_meter_card(
    s: &SettingsStyle,
    accent: Hsla,
    eval: &ScopeEvaluation,
) -> Div {
    let track = div()
        .w_full()
        .h(px(7.))
        .my(px(12.))
        .rounded(px(6.))
        .overflow_hidden()
        .flex()
        .bg(if eval.unknown {
            alpha_mul(s.text3, 0.22)
        } else {
            alpha_mul(s.text3, 0.28)
        });
    let track = if eval.unknown {
        track
    } else {
        track
            .child(
                div()
                    .h_full()
                    .w(relative(eval.used_fraction))
                    .bg(s.text2),
            )
            .child(
                div()
                    .h_full()
                    .w(relative(eval.estimate_fraction))
                    .bg(if eval.warn { s.warn_text } else { accent }),
            )
    };
    let used_key_color = if eval.unknown { s.text3 } else { s.text2 };
    v_flex()
        .w_full()
        .px(px(12.))
        .py(px(14.))
        .child(
            h_flex()
                .w_full()
                .justify_between()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(s.text)
                        .child(eval.total_label.clone()),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(s.text2)
                        .child(eval.count_label.clone()),
                ),
        )
        .child(track)
        .child(
            h_flex()
                .w_full()
                .justify_between()
                .items_center()
                .gap(px(8.))
                .child(
                    h_flex()
                        .items_center()
                        .gap(px(4.))
                        .when(!eval.unknown, |d| d.child(scope_legend_dot(used_key_color)))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(s.text2)
                                .child(eval.used_label.clone()),
                        ),
                )
                .child(
                    h_flex()
                        .items_center()
                        .gap(px(4.))
                        .when(!eval.unknown, |d| {
                            d.child(scope_legend_dot(if eval.warn { s.warn_text } else { accent }))
                        })
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(s.text2)
                                .child(eval.expected_label.clone()),
                        ),
                ),
        )
}

impl AppView {
    fn scope_provider_name(&self) -> &'static str {
        self.cloud_sync
            .connection
            .as_ref()
            .map(|conn| cloud_provider_name(conn.kind()))
            .unwrap_or("云端")
    }

    /// 首次连接「选择同步范围」页（scene ScopeChoose）。
    pub(super) fn render_cloud_scope_choose(
        &mut self,
        s: &SettingsStyle,
        cx: &mut Context<Self>,
    ) -> Div {
        let accent = self.palette.accent;
        let provider = self.scope_provider_name();
        let scope = self.cloud_sync.scope_view();
        let eval = scope.evaluation();
        let inventory = scope.inventory;
        let intro = format!("已连接 {provider}。点击「开始同步」后才会上传所选内容。");

        let mut content_rows: Vec<Div> = Vec::new();
        for (index, category) in ScopeCategory::ALL.iter().copied().enumerate() {
            let key: &'static str = match category {
                ScopeCategory::Images => "set:cloud:scope:images",
                ScopeCategory::Clips => "set:cloud:scope:clips",
                ScopeCategory::Videos => "set:cloud:scope:videos",
            };
            let desc = (category == ScopeCategory::Videos).then_some(SCOPE_NOTE_VIDEO);
            let stats = inventory.map(|inv| inv.get(category));
            let row = scope_category_row(
                s,
                key,
                category,
                scope.selection.get(category),
                stats,
                desc,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.cloud_sync_scope_toggle(category, cx);
            }));
            if index > 0 {
                content_rows.push(div().flex_shrink_0().h(px(1.)).bg(s.divider));
            }
            content_rows.push(row.into_any_element().into_div());
        }

        let meter = group_surface(s).child(scope_meter_card(s, accent, &eval));
        let hint_color = if eval.empty || eval.warn {
            s.warn_text
        } else {
            s.text2
        };
        let hint_row = h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .mt(px(6.))
            .px(px(3.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(px(12.))
                    .text_color(hint_color)
                    .child(eval.hint.clone()),
            )
            .when(eval.show_fix, |d| {
                let key = "set:cloud:scope:fix";
                d.child(cloud_button(
                    s,
                    key,
                    eval.fix_label,
                    SettingsButtonKind::Secondary,
                    !scope.loading_quota,
                    self.hover_value(key),
                    |this, _, _, cx| this.cloud_sync_scope_fix(cx),
                    cx,
                ))
            });

        let later_key = "set:cloud:scope:later";
        let later = cloud_button(
            s,
            later_key,
            "稍后设置",
            SettingsButtonKind::Secondary,
            true,
            self.hover_value(later_key),
            |this, _, _, cx| this.cloud_sync_scope_later(cx),
            cx,
        );
        let start_key = "set:cloud:scope:start";
        let start = cloud_button(
            s,
            start_key,
            "开始同步",
            SettingsButtonKind::Primary,
            eval.can_start,
            self.hover_value(start_key),
            |this, _, _, cx| this.cloud_sync_scope_start(cx),
            cx,
        );

        v_flex()
            .child(cloud_intro(s, &intro))
            .child(div().mb(px(6.)).child(group_label(SCOPE_CONTENT_LABEL, s)))
            .child(group_surface(s).children(content_rows))
            .child(
                div()
                    .mt(px(18.))
                    .mb(px(6.))
                    .child(group_label(SCOPE_QUOTA_LABEL, s)),
            )
            .child(meter)
            .child(hint_row)
            .child(cloud_actionbar(
                s,
                vec![later.into_any_element(), start.into_any_element()],
            ))
    }

    /// 稍后设置页（scene ScopeDeferred）：保留连接与勾选，重启不自动传。
    pub(super) fn render_cloud_scope_deferred(
        &mut self,
        s: &SettingsStyle,
        cx: &mut Context<Self>,
    ) -> Div {
        let provider = self.scope_provider_name();
        let intro = format!("已连接 {provider}。{SCOPE_DEFERRED_NOTE}");
        let reopen_key = "set:cloud:scope:reopen";
        let reopen = cloud_button(
            s,
            reopen_key,
            "选择同步范围",
            SettingsButtonKind::Secondary,
            true,
            self.hover_value(reopen_key),
            |this, _, _, cx| this.cloud_sync_scope_reopen(cx),
            cx,
        );
        let row = setting_row_custom(
            s,
            row_info(s, SCOPE_NOT_STARTED_LABEL, None),
            reopen,
        );
        v_flex()
            .child(cloud_intro(s, &intro))
            .child(section("我的图库", s, vec![row]))
    }

    /// 运行态「同步范围」分组：回看/调整已选分类（视频附原说明）。
    pub(super) fn scope_running_section(&mut self, s: &SettingsStyle, cx: &mut Context<Self>) -> Div {
        let scope = self.cloud_sync.scope_view();
        let inventory = scope.inventory;
        let selection = scope.selection;
        let mut rows: Vec<Div> = Vec::new();
        for (index, category) in ScopeCategory::ALL.iter().copied().enumerate() {
            let key: &'static str = match category {
                ScopeCategory::Images => "set:cloud:scope:run:images",
                ScopeCategory::Clips => "set:cloud:scope:run:clips",
                ScopeCategory::Videos => "set:cloud:scope:run:videos",
            };
            let desc = match category {
                ScopeCategory::Videos => Some(sync_videos_note(selection.videos)),
                _ => None,
            };
            let stats = inventory.map(|inv| inv.get(category));
            let checked = selection.get(category);
            let row = scope_category_row(s, key, category, checked, stats, desc).on_click(
                cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.cloud_sync_scope_adjust_started(category, !checked, cx);
                }),
            );
            if index > 0 {
                rows.push(div().flex_shrink_0().h(px(1.)).bg(s.divider));
            }
            rows.push(row.into_any_element().into_div());
        }
        section("同步范围", s, rows)
    }

    /// 运行态「首次同步」进度区块（真实 `SyncProgress` 驱动；无假进度/假速度）。
    pub(super) fn scope_first_sync_section(
        &mut self,
        s: &SettingsStyle,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let scope = self.cloud_sync.scope_view();
        if !scope.started() || scope.first_sync_completed {
            return None;
        }
        let provider = self.scope_provider_name();
        let quota_blocked = self.cloud_sync.status == CloudSyncStatus::QuotaFull;
        let view = scope_run_view(
            scope.selection,
            scope.inventory,
            self.cloud_sync.progress.as_ref(),
            self.cloud_sync.paused,
            false,
            quota_blocked,
            provider,
            self.cloud_sync.skipped_oversize.len(),
        );
        let accent = self.palette.accent;
        let range = scope.selection.label();
        let range_row = setting_row_custom(
            s,
            row_info(s, "同步范围", None),
            div()
                .text_size(px(12.))
                .text_color(s.text2)
                .child(if range.is_empty() {
                    "未选择".to_string()
                } else {
                    range
                }),
        );
        let scanned_row = setting_row_custom(
            s,
            row_info(s, "已扫描", None),
            div()
                .text_size(px(12.))
                .text_color(s.text2)
                .child(view.scanned_label.clone()),
        );
        let uploaded_row = setting_row_custom(
            s,
            row_info(s, "已上传", None),
            div()
                .text_size(px(12.))
                .text_color(s.text2)
                .child(view.uploaded_label.clone()),
        );
        let summary = section("我的图库", s, vec![range_row, scanned_row, uploaded_row]);

        let progress_header = h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(s.text)
                    .child(view.phase.clone()),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(s.text)
                    .child(format!("{}%", view.percent)),
            );
        let bar = div()
            .w_full()
            .h(px(7.))
            .my(px(12.))
            .rounded(px(6.))
            .overflow_hidden()
            .bg(alpha_mul(s.text3, 0.28))
            .child(
                div()
                    .h_full()
                    .w(relative(view.fraction.clamp(0.0, 1.0)))
                    .rounded(px(6.))
                    .bg(if view.blocked { s.warn_text } else { accent }),
            );
        let bytes_row = h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(s.text2)
                    .child(view.bytes_label.clone()),
            );
        let meter = group_surface(s).child(
            v_flex()
                .w_full()
                .px(px(12.))
                .py(px(14.))
                .child(progress_header)
                .child(bar)
                .child(bytes_row),
        );
        let status_color = if view.blocked { s.warn_text } else { s.text2 };
        let status_row = div()
            .mt(px(6.))
            .px(px(3.))
            .text_size(px(12.))
            .text_color(status_color)
            .child(view.status.clone());
        let oversize_row = view.oversize_note.clone().map(|note| {
            div()
                .mt(px(4.))
                .px(px(3.))
                .text_size(px(11.5))
                .text_color(s.text2)
                .child(note)
        });

        let mut buttons: Vec<AnyElement> = Vec::new();
        if let Some(label) = view.pause_label {
            let key = "set:cloud:scope:pause";
            let kind = if view.pause_primary {
                SettingsButtonKind::Primary
            } else {
                SettingsButtonKind::Secondary
            };
            let btn = cloud_button(
                s,
                key,
                label,
                kind,
                true,
                self.hover_value(key),
                |this, _, _, cx| this.cloud_sync_scope_pause_resume(cx),
                cx,
            );
            buttons.push(btn.into_any_element());
        }

        Some(
            v_flex()
                .gap(px(15.))
                .child(summary)
                .child(
                    v_flex()
                        .gap(px(5.))
                        .child(group_label(SCOPE_FIRST_SYNC_LABEL, s))
                        .child(meter)
                        .child(status_row)
                        .when(!buttons.is_empty(), |d| {
                            d.child(cloud_actionbar(s, buttons))
                        })
                        .when(oversize_row.is_some(), |d| {
                            d.child(oversize_row.unwrap_or_else(|| div()))
                        }),
                ),
        )
    }
}

/// 让 `AnyElement` 重新进入 `Vec<Div>` 的小转换（保持行分隔顺序）。
trait IntoDivExt {
    fn into_div(self) -> Div;
}

impl IntoDivExt for AnyElement {
    fn into_div(self) -> Div {
        div().child(self)
    }
}
