//! 原生表格排版：等宽列、单元格 CoreText 换行、超高行跨页拆分、续页重复表头、不丢内容。

use super::draw::DrawOp;
use super::layout::LayoutEngine;
use super::text::{body_spec, BuiltText, TextSpec};
use crate::pdf_export::native_doc::{InlineSpan, TableBlock};
use crate::pdf_export::native_layout::{
    CONTENT_H, CONTENT_W, MARGIN_SIDE, TABLE_LINE_H, TABLE_SIZE,
};
use crate::pdf_export::palette::{PRINT_BODY, TABLE_BORDER, TABLE_HEAD_BG};

struct RowData {
    is_head: bool,
    cells: Vec<BuiltText>,
    lines: usize,
}

impl<'a> LayoutEngine<'a> {
    pub(super) fn layout_table(&mut self, table: &TableBlock) -> Result<(), String> {
        self.layout_table_in(table, MARGIN_SIDE, CONTENT_W)
    }

    pub(super) fn layout_table_in(
        &mut self,
        table: &TableBlock,
        left: f64,
        width: f64,
    ) -> Result<(), String> {
        self.check_time()?;
        let all_rows: Vec<(bool, &Vec<Vec<InlineSpan>>)> = table
            .head
            .iter()
            .map(|r| (true, r))
            .chain(table.rows.iter().map(|r| (false, r)))
            .collect();
        if all_rows.is_empty() {
            return Ok(());
        }
        let cols = all_rows
            .iter()
            .map(|(_, cells)| cells.len())
            .max()
            .unwrap_or(0)
            .max(1);
        let col_w = width / cols as f64;
        let cell_w = (col_w - 14.0).max(8.0);
        let spec: TextSpec = body_spec(TABLE_SIZE, TABLE_LINE_H, PRINT_BODY);
        let lh = self.lh(&spec);
        let mut rows = Vec::with_capacity(all_rows.len());
        for (is_head, cells) in all_rows {
            self.check_time()?;
            let mut built_cells = Vec::with_capacity(cells.len());
            let mut lines = 1usize;
            for cell in cells {
                let mut spans = cell.clone();
                if is_head {
                    for span in &mut spans {
                        span.bold = true;
                    }
                }
                let built = self.text.build_lines(&spans, &spec, cell_w)?;
                lines = lines.max(built.lines.len());
                built_cells.push(built);
            }
            rows.push(RowData {
                is_head,
                cells: built_cells,
                lines,
            });
        }
        let head_count = table.head.len().min(rows.len());
        for (idx, row) in rows.iter().enumerate() {
            self.check_time()?;
            if idx == 0 && self.y > 0.0 {
                let gap = self.gap(8.0);
                let first_line_h = lh + 10.0;
                if self.y + gap + first_line_h > CONTENT_H + 0.01 {
                    self.new_page()?;
                } else {
                    self.y += gap;
                }
            }
            let allow_repeat = idx >= head_count && head_count > 0;
            let head = &rows[..head_count];
            self.emit_row_chunks(row, cols, col_w, lh, head, allow_repeat, &spec, left)?;
        }
        self.y = (self.y + self.gap(14.0)).min(CONTENT_H);
        Ok(())
    }

    fn emit_row_chunks(
        &mut self,
        row: &RowData,
        cols: usize,
        col_w: f64,
        lh: f64,
        head: &[RowData],
        allow_repeat: bool,
        spec: &TextSpec,
        left: f64,
    ) -> Result<(), String> {
        let total_lines = row.lines.max(1);
        let mut start = 0usize;
        while start < total_lines {
            self.check_time()?;
            let cap_f = ((CONTENT_H - self.y - 10.0) / lh).floor();
            if cap_f < 1.0 {
                if self.y > 0.5 {
                    self.new_page()?;
                    if allow_repeat && !head.is_empty() {
                        let head_lines: usize = head.iter().map(|r| r.lines.max(1)).sum();
                        let max_page_lines = ((CONTENT_H - 10.0) / lh).floor().max(1.0) as usize;
                        if head_lines <= (max_page_lines / 2).max(1) {
                            for head_row in head {
                                self.emit_row_chunks(
                                    head_row,
                                    cols,
                                    col_w,
                                    lh,
                                    &[],
                                    false,
                                    spec,
                                    left,
                                )?;
                            }
                        }
                    }
                    continue;
                }
            }
            let cap = (cap_f.max(1.0)) as usize;
            let take = (total_lines - start).min(cap);
            self.place_row_chunk(row, start, take, cols, col_w, lh, spec, left)?;
            start += take;
        }
        Ok(())
    }

    fn place_row_chunk(
        &mut self,
        row: &RowData,
        start_line: usize,
        line_count: usize,
        cols: usize,
        col_w: f64,
        lh: f64,
        _spec: &TextSpec,
        left: f64,
    ) -> Result<(), String> {
        let start_y = self.y;
        let h = line_count as f64 * lh + 10.0;
        if row.is_head {
            for c in 0..cols {
                self.ops.push(DrawOp::RectFill {
                    x: left + c as f64 * col_w,
                    top_y: start_y,
                    w: col_w,
                    h,
                    color: TABLE_HEAD_BG,
                    radius: 0.0,
                });
            }
        }
        for (c, cell) in row.cells.iter().enumerate() {
            let x = left + c as f64 * col_w + 7.0;
            let mut ty = start_y + 5.0;
            for line in cell.lines.iter().skip(start_line).take(line_count) {
                self.add_text_line(line, x, ty, lh);
                ty += lh;
            }
        }
        self.ops.push(DrawOp::RectStroke {
            x: left,
            top_y: start_y,
            w: cols as f64 * col_w,
            h,
            color: TABLE_BORDER,
            line_width: 0.6,
            radius: 0.0,
        });
        for c in 1..cols {
            let x = left + c as f64 * col_w;
            self.ops.push(DrawOp::Line {
                x1: x,
                y1_top: start_y,
                x2: x,
                y2_top: start_y + h,
                color: TABLE_BORDER,
                width: 0.6,
            });
        }
        self.y = start_y + h;
        Ok(())
    }
}
