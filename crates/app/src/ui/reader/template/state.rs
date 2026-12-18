//! 三类网页模板的视图状态与纯逻辑（差异过滤 / 行勾选 / 网格跨度归一）。

use fullfold_core::{ClipTemplate, SelectionRow, TableHeaderCell, TableTemplate};

#[derive(Clone, Debug, Default)]
pub(crate) struct TemplateViewState {
    /// 选型：只看差异（隐藏各型号取值相同的参数行）。
    pub diff_only: bool,
    /// 表格：仅看已选行。
    pub only_checked: bool,
    /// 大表分页页码（0 起，渲染时按当前筛选行数夹紧）。
    pub table_page: usize,
    /// 选型大表：型号分页页码（0 起）。
    pub selection_model_page: usize,
    /// 选型大表：参数行分页页码（0 起）。
    pub selection_row_page: usize,
    /// 表格每行复选框当前状态；表格可勾选时在提交文章时按原页初态初始化。
    pub checked_rows: Vec<bool>,
    /// 购物：当前展示的商品图下标。
    pub image_index: usize,
    /// 购物：价格条件折叠块是否展开。
    pub conditions_open: bool,
    /// 选型：出处/适用条件折叠块是否展开。
    pub provenance_open: bool,
    /// 表格：表前后原文折叠块是否展开。
    pub context_open: bool,
}

impl TemplateViewState {
    pub(crate) fn for_template(template: Option<&ClipTemplate>) -> Self {
        let mut state = Self::default();
        if let Some(ClipTemplate::Table(table)) = template
            && table.row_selectable
        {
            state.checked_rows = table.rows.iter().map(|row| row.checked).collect();
        }
        state
    }
}


/// 桌面渲染每页上限：大表/多型号只在单页内铺网格，避免一次生成数万单元格。
pub(crate) const TABLE_ROWS_PER_PAGE: usize = 50;
pub(crate) const SELECTION_MODELS_PER_PAGE: usize = 16;
pub(crate) const SELECTION_ROWS_PER_PAGE: usize = 60;

/// 按筛选后的可见总数计算当前页切片与夹紧后的页码（0 起）。空结果返回空切片、页码 0。
pub(crate) fn page_slice(total: usize, page: usize, per_page: usize) -> (usize, usize, usize, usize) {
    let per_page = per_page.max(1);
    if total == 0 {
        return (0, 0, 0, 1);
    }
    let pages = total.div_ceil(per_page);
    let page = page.min(pages - 1);
    let start = page * per_page;
    let end = (start + per_page).min(total);
    (start, end, page, pages)
}

/// 单元格比较前只归一空白；不做大小写、单位或语义猜测。
pub(crate) fn normalize_diff_value(value: &str) -> String {
    value
        .replace('\u{00a0}', " ")
        .replace('\u{3000}', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// 只看差异：全空行隐藏；模型列数缺失按空串补齐，一边有值一边缺失仍保留。
pub(crate) fn selection_row_differs(row: &SelectionRow, model_count: usize) -> bool {
    let columns = model_count.max(row.values.len());
    if columns == 0 {
        return false;
    }
    let value_at = |index: usize| normalize_diff_value(row.values.get(index).map(String::as_str).unwrap_or(""));
    let first = value_at(0);
    (1..columns).any(|index| value_at(index) != first)
}

pub(crate) fn visible_selection_rows(
    rows: &[SelectionRow],
    model_count: usize,
    diff_only: bool,
) -> Vec<usize> {
    rows.iter()
        .enumerate()
        .filter_map(|(index, row)| {
            (!diff_only || selection_row_differs(row, model_count)).then_some(index)
        })
        .collect()
}

pub(crate) fn table_row_checked(table: &TableTemplate, state: &TemplateViewState, index: usize) -> bool {
    state
        .checked_rows
        .get(index)
        .copied()
        .unwrap_or_else(|| table.rows.get(index).is_some_and(|row| row.checked))
}

pub(crate) fn visible_table_rows(table: &TableTemplate, state: &TemplateViewState) -> Vec<usize> {
    table
        .rows
        .iter()
        .enumerate()
        .filter_map(|(index, _)| {
            (!state.only_checked || !table.row_selectable || table_row_checked(table, state, index))
                .then_some(index)
        })
        .collect()
}

pub(crate) fn table_selection_empty(table: &TableTemplate, state: &TemplateViewState) -> bool {
    table.row_selectable
        && state.only_checked
        && (0..table.rows.len()).all(|index| !table_row_checked(table, state, index))
}

pub(crate) fn toggle_table_row(state: &mut TemplateViewState, defaults: &[bool], index: usize) {
    if state.checked_rows.len() != defaults.len() {
        state.checked_rows = defaults.to_vec();
    }
    if let Some(slot) = state.checked_rows.get_mut(index) {
        *slot = !*slot;
    }
}

pub(crate) fn table_columns(template: &TableTemplate) -> usize {
    let mut columns = template.columns.max(1) as usize;
    for cell in &template.header_cells {
        columns = columns.max(cell.col as usize + cell.colspan.max(1) as usize);
    }
    for row in &template.rows {
        columns = columns.max(row.cells.len());
    }
    // 防异常大列数把网格布局撑爆；正常报表/对比表远低于此。
    columns.clamp(1, 64)
}

pub(crate) fn normalized_header_cells(template: &TableTemplate, columns: usize) -> Vec<TableHeaderCell> {
    let mut out = Vec::new();
    for cell in &template.header_cells {
        let col = (cell.col as usize).min(columns.saturating_sub(1));
        let colspan = (cell.colspan.max(1) as usize).min(columns - col);
        let row = (cell.row as usize).min(24);
        let rowspan = (cell.rowspan.max(1) as usize).clamp(1, 12);
        out.push(TableHeaderCell {
            text: cell.text.clone(),
            row: row as u32,
            col: col as u32,
            colspan: colspan as u32,
            rowspan: rowspan as u32,
        });
    }
    out
}

pub(crate) fn header_grid_height(cells: &[TableHeaderCell]) -> usize {
    cells
        .iter()
        .map(|cell| cell.row as usize + cell.rowspan.max(1) as usize)
        .max()
        .unwrap_or(1)
        .max(1)
}

pub(crate) fn template_source_line(template: &ClipTemplate) -> Option<&str> {
    match template {
        ClipTemplate::Product(product) => product.source_line.as_deref(),
        ClipTemplate::Selection(selection) => selection.source_line.as_deref(),
        ClipTemplate::Table(table) => table.source_line.as_deref(),
    }
}

pub(crate) fn into_paragraphs(items: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for item in items {
        for line in item.lines() {
            let text = line.trim();
            if !text.is_empty() {
                out.push(text.to_string());
            }
        }
    }
    out
}
