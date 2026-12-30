//! 原生表格排版：等宽列、单元格内 CoreText 换行、表头底色/网格线，跨页按行拆分不丢内容。

use super::draw::DrawOp;
use super::layout::LayoutEngine;
use super::text::body_spec;
use crate::pdf_export::native_doc::{InlineSpan, TableBlock};
use crate::pdf_export::native_layout::{
    CONTENT_H, CONTENT_W, MARGIN_SIDE, TABLE_BORDER, TABLE_HEAD_BG, TABLE_LINE_H, TABLE_SIZE, TEXT,
};

struct RowData {
    is_head: bool,
    cells: Vec<super::text::BuiltText>,
    height: f64,
}

impl<'a> LayoutEngine<'a> {
    pub(super) fn layout_table(&mut self, table: &TableBlock) -> Result<(), String> {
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
        let col_w = CONTENT_W / cols as f64;
        let cell_w = (col_w - 14.0).max(8.0);
        let spec = body_spec(TABLE_SIZE, TABLE_LINE_H, TEXT);
        let lh = self.lh(&spec);
        let mut rows = Vec::with_capacity(all_rows.len());
        for (is_head, cells) in all_rows {
            let mut built_cells = Vec::with_capacity(cells.len());
            let mut max_h = 0.0f64;
            for cell in cells {
                let mut spans = cell.clone();
                if is_head {
                    for span in &mut spans {
                        span.bold = true;
                    }
                }
                let built = self.text.build_lines(&spans, &spec, cell_w)?;
                max_h = max_h.max(built.height(lh));
                built_cells.push(built);
            }
            rows.push(RowData {
                is_head,
                cells: built_cells,
                height: max_h + 10.0,
            });
        }
        let total_h: f64 = rows.iter().map(|r| r.height).sum();
        if total_h <= CONTENT_H {
            let top_gap = if self.y > 0.0 { self.gap(8.0) } else { 0.0 };
            if self.y > 0.0 && self.y + top_gap + total_h > CONTENT_H + 0.01 {
                self.new_page()?;
            } else {
                self.y += top_gap;
            }
        }
        for row in &rows {
            self.check_time()?;
            if self.y > 0.0 && self.y + row.height > CONTENT_H + 0.01 {
                self.new_page()?;
            }
            self.place_table_row(row, cols, col_w, lh)?;
        }
        self.y = (self.y + self.gap(14.0)).min(CONTENT_H);
        Ok(())
    }

    fn place_table_row(
        &mut self,
        row: &RowData,
        cols: usize,
        col_w: f64,
        lh: f64,
    ) -> Result<(), String> {
        let start_y = self.y;
        let h = row.height;
        if row.is_head {
            for c in 0..cols {
                self.ops.push(DrawOp::RectFill {
                    x: MARGIN_SIDE + c as f64 * col_w,
                    top_y: start_y,
                    w: col_w,
                    h,
                    color: TABLE_HEAD_BG,
                    radius: 0.0,
                });
            }
        }
        for (c, cell) in row.cells.iter().enumerate() {
            let x = MARGIN_SIDE + c as f64 * col_w + 7.0;
            let mut ty = start_y + 5.0;
            for line in &cell.lines {
                self.add_text_line(line, x, ty, lh);
                ty += lh;
            }
        }
        self.ops.push(DrawOp::RectStroke {
            x: MARGIN_SIDE,
            top_y: start_y,
            w: CONTENT_W,
            h,
            color: TABLE_BORDER,
            line_width: 0.6,
            radius: 0.0,
        });
        for c in 1..cols {
            let x = MARGIN_SIDE + c as f64 * col_w;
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
