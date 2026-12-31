//! 原生高亮/批注汇总页：强制新页，编号+章节/文首、引用下划线、批注、第 N 段，条目尽量不拆。

use super::layout::LayoutEngine;
use super::text::{FontRole, body_spec, ui_spec};
use crate::pdf_export::native_doc::{InlineSpan, SummaryBlock};
use crate::pdf_export::native_layout::{
    CONTENT_H, CONTENT_W, MARGIN_SIDE, META_LINE_H, META_SIZE, QUOTE_LINE_H, QUOTE_SIZE,
    SUMMARY_NOTE_LINE_H, SUMMARY_NOTE_SIZE, TITLE_LINE_H, TITLE_SIZE,
};
use crate::pdf_export::palette::{PRINT_BODY, PRINT_MUTED, PRINT_TITLE};

impl<'a> LayoutEngine<'a> {
    pub(super) fn layout_summary(&mut self, summary: &SummaryBlock) -> Result<(), String> {
        if !self.ops.is_empty() || self.y > 0.0 {
            self.new_page()?;
        }
        let eyebrow = [InlineSpan {
            text: summary.domain.clone(),
            ..Default::default()
        }];
        let eyebrow_spec = ui_spec(FontRole::UiRegular, META_SIZE, META_LINE_H, PRINT_MUTED);
        self.layout_text_flow(&eyebrow, &eyebrow_spec, MARGIN_SIDE, CONTENT_W, 0.0, 9.0, 1, 1)?;
        let title = [InlineSpan {
            text: summary.title.clone(),
            ..Default::default()
        }];
        let title_spec = ui_spec(FontRole::UiSemibold, TITLE_SIZE, TITLE_LINE_H, PRINT_TITLE);
        self.layout_text_flow(&title, &title_spec, MARGIN_SIDE, CONTENT_W, 0.0, 8.0, 1, 1)?;
        let meta = [InlineSpan {
            text: summary.meta.clone(),
            ..Default::default()
        }];
        let meta_spec = ui_spec(FontRole::UiRegular, META_SIZE, META_LINE_H, PRINT_MUTED);
        self.layout_text_flow(&meta, &meta_spec, MARGIN_SIDE, CONTENT_W, 0.0, 30.0, 1, 1)?;

        for item in &summary.items {
            self.check_time()?;
            let number = format!("{:02}", item.number);
            let head_spec = ui_spec(FontRole::UiMedium, 12.0, 20.0, PRINT_BODY);
            let number_spec = ui_spec(FontRole::UiMedium, 12.0, 20.0, PRINT_MUTED);
            let quote_spec = body_spec(QUOTE_SIZE, QUOTE_LINE_H, PRINT_BODY);
            let note_spec = body_spec(SUMMARY_NOTE_SIZE, SUMMARY_NOTE_LINE_H, PRINT_BODY);
            let meta_item_spec = ui_spec(FontRole::UiRegular, META_SIZE, META_LINE_H, PRINT_MUTED);
            let label_w = CONTENT_W - 24.0;
            let label_spans = [InlineSpan {
                text: item.label.clone(),
                ..Default::default()
            }];
            let label = self.text.build_lines(&label_spans, &head_spec, label_w)?;
            let number_line = self.text.build_lines(
                &[InlineSpan {
                    text: number.clone(),
                    ..Default::default()
                }],
                &number_spec,
                CONTENT_W,
            )?;
            let quote_spans = [InlineSpan {
                text: item.quote.clone(),
                highlight: Some(item.color.clone()),
                ..Default::default()
            }];
            let quote = self.text.build_lines(&quote_spans, &quote_spec, CONTENT_W)?;
            let note = if item.note.trim().is_empty() {
                super::text::BuiltText::default()
            } else {
                let spans = [InlineSpan {
                    text: item.note.clone(),
                    ..Default::default()
                }];
                self.text.build_lines(&spans, &note_spec, CONTENT_W)?
            };
            let meta_spans = [InlineSpan {
                text: item.meta.clone(),
                ..Default::default()
            }];
            let meta_item = self.text.build_lines(&meta_spans, &meta_item_spec, CONTENT_W)?;

            let head_lh = self.lh(&head_spec);
            let quote_lh = self.lh(&quote_spec);
            let note_lh = self.lh(&note_spec);
            let meta_lh = self.lh(&meta_item_spec);
            let head_h = label.height(head_lh).max(20.0);
            let quote_h = quote.height(quote_lh);
            let note_h = if note.lines.is_empty() {
                0.0
            } else {
                note.height(note_lh) + self.gap(16.0)
            };
            let meta_h = meta_item.height(meta_lh);
            let total = head_h + self.gap(13.0) + quote_h + self.gap(9.0) + note_h + meta_h + self.gap(28.0);
            if self.y > 0.0 && self.y + total > CONTENT_H + 0.01 {
                self.new_page()?;
            }
            if total - self.gap(28.0) > CONTENT_H {
                // 超长条目按普通可拆文本流处理，绝不截断内容。
                let label_spans = [InlineSpan {
                    text: format!("{number} {}", item.label),
                    ..Default::default()
                }];
                self.layout_text_flow(&label_spans, &head_spec, MARGIN_SIDE, CONTENT_W, 0.0, 13.0, 2, 2)?;
                self.layout_text_flow(&quote_spans, &quote_spec, MARGIN_SIDE, CONTENT_W, 0.0, 9.0, 2, 2)?;
                if !note.lines.is_empty() {
                    let spans = [InlineSpan {
                        text: item.note.clone(),
                        ..Default::default()
                    }];
                    self.layout_text_flow(&spans, &note_spec, MARGIN_SIDE, CONTENT_W, 0.0, 16.0, 2, 2)?;
                }
                self.layout_text_flow(&meta_spans, &meta_item_spec, MARGIN_SIDE, CONTENT_W, 0.0, 28.0, 1, 1)?;
                continue;
            }
            let start_y = self.y;
            if let Some(line) = number_line.lines.first() {
                self.add_text_line(line, MARGIN_SIDE, start_y, head_lh);
            }
            let mut ty = start_y;
            for line in &label.lines {
                self.add_text_line(line, MARGIN_SIDE + 24.0, ty, head_lh);
                ty += head_lh;
            }
            ty = start_y + head_h + self.gap(13.0);
            for line in &quote.lines {
                self.add_text_line(line, MARGIN_SIDE, ty, quote_lh);
                ty += quote_lh;
            }
            ty += self.gap(9.0);
            if !note.lines.is_empty() {
                for line in &note.lines {
                    self.add_text_line(line, MARGIN_SIDE, ty, note_lh);
                    ty += note_lh;
                }
                ty += self.gap(16.0);
            }
            for line in &meta_item.lines {
                self.add_text_line(line, MARGIN_SIDE, ty, meta_lh);
                ty += meta_lh;
            }
            self.y = (start_y + total).min(CONTENT_H);
        }
        Ok(())
    }
}
