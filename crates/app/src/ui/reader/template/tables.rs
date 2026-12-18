//! 选型对比与多级表格的模板渲染（挂在 `template` 模块内，共享状态与折叠原语）。

use super::*;
use fullfold_core::{SelectionModel, SelectionTemplate, TableTemplate};

impl AppView {
    pub(super) fn render_selection_template(
        &mut self,
        item: &Item,
        template: &SelectionTemplate,
        state: &TemplateViewState,
        p: Palette,
        font_size: f32,
        line_height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut col = v_flex().w_full().gap(px(14.));
        if let Some(context) = template
            .context
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            col = col.child(
                div()
                    .w_full()
                    .text_size(px((font_size - 0.5).clamp(13., 15.)))
                    .line_height(relative(line_height.max(1.5)))
                    .text_color(p.text_secondary)
                    .child(context.to_string()),
            );
        }

        let diff_label = crate::i18n::t("只看差异").to_string();
        let diff_toggle = toggle_pill_label("rp:tpl-diff", diff_label, state.diff_only, p)
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if let Some(clip) = &mut this.clip_reader {
                    clip.template_state.diff_only = !clip.template_state.diff_only;
                }
                cx.notify();
            }));
        let model_count = crate::i18n::tf(
            "{n} 款候选型号",
            &[("n", template.models.len().to_string())],
        );
        col = col.child(
            h_flex()
                .w_full()
                .flex_wrap()
                .gap(px(10.))
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .child(model_count),
                )
                .child(diff_toggle),
        );

        let model_total = template.models.len();
        let (model_start, model_end, model_page, model_pages) = page_slice(
            model_total,
            state.selection_model_page,
            SELECTION_MODELS_PER_PAGE,
        );
        let shown_models = &template.models[model_start..model_end];
        let all_visible_rows = visible_selection_rows(&template.rows, model_total, state.diff_only);
        let (row_start, row_end, row_page, row_pages) = page_slice(
            all_visible_rows.len(),
            state.selection_row_page,
            SELECTION_ROWS_PER_PAGE,
        );
        let visible_rows = &all_visible_rows[row_start..row_end];
        let columns = shown_models.len() + 1;
        if model_pages > 1 {
            col = col.child(pager_bar(
                "rp:tpl-pick-models",
                PagerField::SelectionModels,
                model_page,
                model_pages,
                p,
                cx,
            ));
        }
        if columns > 1 {
            let min_w = (columns as f32 * 140.0).max(480.0);
            let mut grid = v_flex()
                .w_full()
                .min_w(px(min_w))
                .grid()
                .grid_cols(columns as u16)
                .gap(px(1.))
                .bg(p.divider);
            grid = grid.child(selection_header_cell(
                crate::i18n::t("参数").to_string(),
                p,
                false,
            ));
            for model in shown_models {
                grid = grid.child(selection_model_cell(model, p));
            }
            for row_index in visible_rows {
                let row = &template.rows[*row_index];
                grid = grid.child(selection_header_cell(
                    row.label.clone(),
                    p,
                    false,
                ));
                for (offset, _) in shown_models.iter().enumerate() {
                    let model_index = model_start + offset;
                    let raw = row
                        .values
                        .get(model_index)
                        .map(String::as_str)
                        .unwrap_or("")
                        .trim();
                    grid = grid.child(selection_value_cell(raw, p));
                }
            }
            let table_box = div()
                .w_full()
                .min_w(px(min_w))
                .rounded(px(RADIUS_CARD))
                .border_1()
                .border_color(p.divider)
                .overflow_hidden()
                .child(grid);
            col = col.child(
                div()
                    .w_full()
                    .overflow_x_scrollbar()
                    .child(table_box),
            );
        }
        if row_pages > 1 {
            col = col.child(pager_bar(
                "rp:tpl-pick-rows",
                PagerField::SelectionRows,
                row_page,
                row_pages,
                p,
                cx,
            ));
        }

        if !item.note.trim().is_empty() {
            col = col.child(
                v_flex()
                    .w_full()
                    .rounded(px(RADIUS_CARD))
                    .border_1()
                    .border_color(p.divider)
                    .bg(p.subtle)
                    .px(px(12.))
                    .py(px(10.))
                    .gap(px(5.))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text_tertiary)
                            .child(crate::i18n::t("我的备注").to_string()),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .line_height(relative(1.6))
                            .text_color(p.text_secondary)
                            .child(item.note.trim().to_string()),
                    ),
            );
        }

        if !template.provenance.is_empty() {
            let paragraphs = into_paragraphs(&template.provenance);
            col = col.child(disclosure_card(
                "rp:tpl-provenance",
                crate::i18n::t("查看参数出处与适用条件").to_string(),
                state.provenance_open,
                TemplateToggle::Provenance,
                paragraphs,
                p,
                cx,
            ));
        }
        col
    }

    pub(super) fn render_table_template(
        &mut self,
        template: &TableTemplate,
        state: &TemplateViewState,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut col = v_flex().w_full().gap(px(14.));
        let heading = template
            .heading
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty());
        if heading.is_some() || template.row_selectable {
            let mut head = h_flex()
                .w_full()
                .flex_wrap()
                .gap(px(10.))
                .items_center()
                .justify_between();
            if let Some(heading) = heading {
                head = head.child(
                    div()
                        .text_size(px(16.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .line_height(relative(1.4))
                        .text_color(p.text)
                        .child(heading.to_string()),
                );
            } else {
                head = head.child(div());
            }
            if template.row_selectable {
                let label = crate::i18n::t("仅看已选行").to_string();
                let toggle = toggle_pill_label("rp:tpl-only-checked", label, state.only_checked, p)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if let Some(clip) = &mut this.clip_reader {
                            clip.template_state.only_checked =
                                !clip.template_state.only_checked;
                        }
                        cx.notify();
                    }));
                head = head.child(toggle);
            }
            col = col.child(head);
        }

        let columns = table_columns(template);
        let header_cells = normalized_header_cells(template, columns);
        let header_rows = header_grid_height(&header_cells);
        let all_visible = visible_table_rows(template, state);
        let (row_start, row_end, page, page_count) = page_slice(
            all_visible.len(),
            state.table_page,
            TABLE_ROWS_PER_PAGE,
        );
        let visible = &all_visible[row_start..row_end];
        let min_w = (columns as f32 * 136.0).max(440.0);

        let mut grid = div()
            .w_full()
            .min_w(px(min_w))
            .grid()
            .grid_cols(columns as u16)
            .gap(px(1.))
            .bg(p.divider);
        for cell in &header_cells {
            let col_ix = cell.col as usize;
            let row_ix = cell.row as usize;
            let colspan = cell.colspan.max(1) as usize;
            let rowspan = cell.rowspan.max(1) as usize;
            let text = cell.text.trim();
            let cell_el = div()
                .col_start((col_ix + 1) as i16)
                .col_end((col_ix + colspan + 1) as i16)
                .row_start((row_ix + 1) as i16)
                .row_end((row_ix + rowspan + 1) as i16)
                .min_h(px(36.))
                .px(px(10.))
                .py(px(7.))
                .bg(p.subtle)
                .flex()
                .items_center()
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .line_height(relative(1.4))
                .text_color(p.text)
                .child(text.to_string());
            grid = grid.child(cell_el);
        }

        let defaults: Vec<bool> = template.rows.iter().map(|row| row.checked).collect();
        for (visible_ix, row_index) in visible.iter().enumerate() {
            let row = &template.rows[*row_index];
            let row_ix = header_rows + visible_ix;
            let checked = table_row_checked(template, state, *row_index);
            for col_ix in 0..columns {
                let raw = row
                    .cells
                    .get(col_ix)
                    .map(String::as_str)
                    .unwrap_or("");
                let mut cell = div()
                    .col_start((col_ix + 1) as i16)
                    .col_end((col_ix + 2) as i16)
                    .row_start((row_ix + 1) as i16)
                    .row_end((row_ix + 2) as i16)
                    .min_h(px(34.))
                    .px(px(10.))
                    .py(px(6.))
                    .bg(p.raised)
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .text_size(px(12.5))
                    .line_height(relative(1.45))
                    .text_color(p.text);
                if col_ix == 0 && template.row_selectable {
                    let row_idx = *row_index;
                    let defaults_for_click = defaults.clone();
                    cell = cell.child(
                        div()
                            .id(format!("rp:tpl-row:{row_idx}"))
                            .cursor_pointer()
                            .child(checkbox_visual(checked, &p))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if let Some(clip) = &mut this.clip_reader {
                                    toggle_table_row(
                                        &mut clip.template_state,
                                        &defaults_for_click,
                                        row_idx,
                                    );
                                }
                                cx.notify();
                            })),
                    );
                }
                cell = cell.child(raw.to_string());
                grid = grid.child(cell);
            }
        }
        let table_box = div()
            .w_full()
            .min_w(px(min_w))
            .rounded(px(RADIUS_CARD))
            .border_1()
            .border_color(p.divider)
            .overflow_hidden()
            .child(grid);
        col = col.child(
            div()
                .w_full()
                .overflow_x_scrollbar()
                .child(table_box),
        );
        if page_count > 1 {
            col = col.child(pager_bar(
                "rp:tpl-table-rows",
                PagerField::TableRows,
                page,
                page_count,
                p,
                cx,
            ));
        }

        if table_selection_empty(template, state) {
            col = col.child(
                h_flex()
                    .w_full()
                    .px(px(12.))
                    .py(px(10.))
                    .rounded(px(RADIUS_CARD))
                    .bg(p.subtle)
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(p.text_tertiary)
                            .child(crate::i18n::t("尚未选择行，请关闭筛选后勾选。").to_string()),
                    ),
            );
        }

        if !template.footnotes.is_empty() {
            let mut notes = v_flex().w_full().gap(px(4.));
            for line in into_paragraphs(&template.footnotes) {
                notes = notes.child(
                    div()
                        .text_size(px(12.))
                        .line_height(relative(1.55))
                        .text_color(p.text_tertiary)
                        .child(line),
                );
            }
            col = col.child(notes);
        }

        let mut original = Vec::new();
        original.extend(into_paragraphs(&template.context_before));
        original.extend(into_paragraphs(&template.context_after));
        if !original.is_empty() {
            col = col.child(disclosure_card(
                "rp:tpl-context",
                crate::i18n::t("展开表格前后的原文").to_string(),
                state.context_open,
                TemplateToggle::Context,
                original,
                p,
                cx,
            ));
        }
        col
    }
}

#[derive(Clone, Copy)]
enum PagerField {
    TableRows,
    SelectionModels,
    SelectionRows,
}

fn step_pager(field: PagerField, page: usize, delta: isize, state: &mut TemplateViewState) {
    let target = if delta < 0 {
        page.saturating_sub(1)
    } else {
        page.saturating_add(1)
    };
    match field {
        PagerField::TableRows => state.table_page = target,
        PagerField::SelectionModels => state.selection_model_page = target,
        PagerField::SelectionRows => state.selection_row_page = target,
    }
}

fn pager_bar(
    id: &'static str,
    field: PagerField,
    page: usize,
    pages: usize,
    p: Palette,
    cx: &mut Context<AppView>,
) -> Div {
    let prev_label = crate::i18n::t("上一页").to_string();
    let next_label = crate::i18n::t("下一页").to_string();
    let page_label = crate::i18n::tf(
        "第 {page} / {total} 页",
        &[
            ("page", (page + 1).to_string()),
            ("total", pages.to_string()),
        ],
    );
    let make_button = |suffix: &'static str, label: String, enabled: bool, delta: isize| {
        let base = div()
            .id(format!("{id}:{suffix}"))
            .h(px(26.))
            .px(px(10.))
            .rounded(px(RADIUS_CONTROL))
            .border_1()
            .border_color(p.divider)
            .bg(p.raised)
            .flex()
            .items_center()
            .text_size(px(11.5))
            .text_color(if enabled { p.text_secondary } else { p.text_tertiary })
            .child(label);
        if enabled {
            base.cursor_pointer()
                .hover(move |s| s.bg(p.hover))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if let Some(clip) = &mut this.clip_reader {
                        step_pager(field, page, delta, &mut clip.template_state);
                    }
                    cx.notify();
                }))
        } else {
            base
        }
    };
    h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .child(make_button("prev", prev_label, page > 0, -1))
        .child(
            div()
                .text_size(px(11.5))
                .text_color(p.text_tertiary)
                .child(page_label),
        )
        .child(make_button("next", next_label, page + 1 < pages, 1))
}

fn selection_header_cell(label: String, p: Palette, muted: bool) -> Div {
    div()
        .w_full()
        .min_w(px(0.))
        .px(px(10.))
        .py(px(8.))
        .bg(p.subtle)
        .flex()
        .items_center()
        .text_size(px(12.))
        .font_weight(if muted {
            FontWeight::NORMAL
        } else {
            FontWeight::MEDIUM
        })
        .line_height(relative(1.4))
        .text_color(if muted {
            p.text_tertiary
        } else {
            p.text_secondary
        })
        .child(label)
}

fn selection_model_cell(model: &SelectionModel, p: Palette) -> Div {
    let mut cell = v_flex()
        .w_full()
        .min_w(px(0.))
        .px(px(10.))
        .py(px(8.))
        .bg(p.subtle)
        .gap(px(2.))
        .justify_center()
        .child(
            div()
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .line_height(relative(1.35))
                .text_color(p.text)
                .child(model.name.clone()),
        );
    if let Some(note) = model
        .note
        .as_deref()
        .map(str::trim)
        .filter(|note| !note.is_empty())
    {
        cell = cell.child(
            div()
                .text_size(px(10.5))
                .text_color(p.text_tertiary)
                .child(format!("· {note}")),
        );
    }
    cell
}

fn selection_value_cell(raw: &str, p: Palette) -> Div {
    let content = if raw.is_empty() {
        div()
            .text_size(px(12.))
            .text_color(p.text_tertiary)
            .child(crate::i18n::t("原页未列").to_string())
    } else {
        div()
            .text_size(px(12.5))
            .line_height(relative(1.45))
            .text_color(p.text)
            .child(raw.to_string())
    };
    div()
        .w_full()
        .min_w(px(0.))
        .px(px(10.))
        .py(px(8.))
        .bg(p.raised)
        .flex()
        .items_center()
        .child(content)
}
