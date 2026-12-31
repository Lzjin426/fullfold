//! 列表/引用/分隔线/缺失图片布局：列表支持嵌套、任务标记、悬挂缩进、有序起始编号与块子项。

use super::draw::DrawOp;
use super::layout::LayoutEngine;
use super::text::{FontRole, body_spec, ui_spec};
use crate::pdf_export::native_doc::{InlineSpan, ListBlock, ListItemBlock, NativeBlock};
use crate::pdf_export::native_layout::{
    BODY_LINE_H, BODY_SIZE, CAPTION_LINE_H, CONTENT_H, CONTENT_W, MARGIN_SIDE, META_SIZE,
    split_line_count,
};
use crate::pdf_export::palette::{
    NOTE_BORDER, PRINT_BODY, PRINT_MISSING, PRINT_QUOTE, TABLE_BORDER,
};

impl<'a> LayoutEngine<'a> {
    pub(super) fn layout_list_block(&mut self, list: &ListBlock) -> Result<(), String> {
        self.layout_list_at(list, 0.0, false)?;
        self.y = (self.y + self.gap(10.0)).min(CONTENT_H);
        Ok(())
    }

    fn list_marker_width(list: &ListBlock) -> f64 {
        if list.ordered {
            let last = list
                .start
                .saturating_add(list.items.len().saturating_sub(1) as u64);
            let digits = last.to_string().len() as f64;
            (digits * 7.5 + 6.0).clamp(18.0, 48.0)
        } else {
            18.0
        }
    }

    fn flush_marker_only(
        &mut self,
        marker: Option<String>,
        marker_x: f64,
        marker_w: f64,
    ) -> Result<(), String> {
        if let Some(m) = marker {
            let spans = [InlineSpan {
                text: m,
                ..Default::default()
            }];
            self.layout_marker_paragraph(&spans, None, marker_x, marker_x, marker_w, 2.0)?;
        }
        Ok(())
    }

    fn layout_list_at(
        &mut self,
        list: &ListBlock,
        indent: f64,
        nested: bool,
    ) -> Result<(), String> {
        let marker_w = Self::list_marker_width(list);
        let indent = indent.min((CONTENT_W - marker_w - 60.0).max(0.0));
        for (idx, item) in list.items.iter().enumerate() {
            self.check_time()?;
            let marker_text = if let Some(done) = item.task {
                if done { "☑".to_string() } else { "☐".to_string() }
            } else if list.ordered {
                format!("{}.", list.start.saturating_add(idx as u64))
            } else {
                "•".to_string()
            };
            let marker_x = MARGIN_SIDE + indent;
            let content_x = marker_x + marker_w;
            let content_w = (CONTENT_W - indent - marker_w).max(60.0);
            let mut marker_pending = Some(marker_text);
            for block in &item.blocks {
                self.check_time()?;
                match block {
                    ListItemBlock::Paragraph(spans) => {
                        let marker = marker_pending.take();
                        self.layout_marker_paragraph(
                            spans,
                            marker.as_deref(),
                            marker_x,
                            content_x,
                            content_w,
                            4.0,
                        )?;
                    }
                    ListItemBlock::List(child) => {
                        self.flush_marker_only(marker_pending.take(), marker_x, marker_w)?;
                        self.layout_list_at(child, indent + marker_w, true)?;
                    }
                    ListItemBlock::Figure(fig) => {
                        self.flush_marker_only(marker_pending.take(), marker_x, marker_w)?;
                        self.layout_figure_in(fig, content_x, content_w)?;
                    }
                    ListItemBlock::Block(block) => match block.as_ref() {
                        NativeBlock::Paragraph(spans) => {
                            let marker = marker_pending.take();
                            self.layout_marker_paragraph(
                                spans,
                                marker.as_deref(),
                                marker_x,
                                content_x,
                                content_w,
                                4.0,
                            )?;
                        }
                        NativeBlock::List(child) => {
                            self.flush_marker_only(marker_pending.take(), marker_x, marker_w)?;
                            self.layout_list_at(child, indent + marker_w, true)?;
                        }
                        NativeBlock::Figure(fig) => {
                            self.flush_marker_only(marker_pending.take(), marker_x, marker_w)?;
                            self.layout_figure_in(fig, content_x, content_w)?;
                        }
                        NativeBlock::CodeBlock { text, .. } => {
                            self.flush_marker_only(marker_pending.take(), marker_x, marker_w)?;
                            self.layout_code_in(text, content_x, content_w)?;
                        }
                        NativeBlock::Table(table) => {
                            self.flush_marker_only(marker_pending.take(), marker_x, marker_w)?;
                            self.layout_table_in(table, content_x, content_w)?;
                        }
                        NativeBlock::VideoCard(card) => {
                            self.flush_marker_only(marker_pending.take(), marker_x, marker_w)?;
                            self.layout_video_card_in(card, content_x, content_w)?;
                        }
                        NativeBlock::Heading { level, text } => {
                            self.flush_marker_only(marker_pending.take(), marker_x, marker_w)?;
                            self.layout_heading_in(*level, text, content_x, content_w)?;
                        }
                        NativeBlock::BlockQuote(spans) => {
                            self.flush_marker_only(marker_pending.take(), marker_x, marker_w)?;
                            self.layout_quote_in(spans, content_x, content_w)?;
                        }
                        NativeBlock::HorizontalRule => {
                            self.flush_marker_only(marker_pending.take(), marker_x, marker_w)?;
                            self.layout_rule_in(content_x, content_w)?;
                        }
                        NativeBlock::MissingImage(label) => {
                            let text = if label.trim().is_empty() {
                                crate::i18n::t("图片未保存到本地").to_string()
                            } else {
                                label.clone()
                            };
                            let spans = [InlineSpan {
                                text,
                                muted: true,
                                ..Default::default()
                            }];
                            let marker = marker_pending.take();
                            self.layout_marker_paragraph(
                                &spans,
                                marker.as_deref(),
                                marker_x,
                                content_x,
                                content_w,
                                4.0,
                            )?;
                        }
                        NativeBlock::Note(note) => {
                            self.flush_marker_only(marker_pending.take(), marker_x, marker_w)?;
                            self.layout_note(note)?;
                        }
                        NativeBlock::Summary(summary) => {
                            self.flush_marker_only(marker_pending.take(), marker_x, marker_w)?;
                            self.layout_summary(summary)?;
                        }
                        NativeBlock::PageBreak => {
                            self.flush_marker_only(marker_pending.take(), marker_x, marker_w)?;
                            self.new_page()?;
                        }
                        NativeBlock::Eyebrow(text)
                        | NativeBlock::Title(text)
                        | NativeBlock::Meta(text) => {
                            let spans = [InlineSpan {
                                text: text.clone(),
                                ..Default::default()
                            }];
                            let marker = marker_pending.take();
                            self.layout_marker_paragraph(
                                &spans,
                                marker.as_deref(),
                                marker_x,
                                content_x,
                                content_w,
                                4.0,
                            )?;
                        }
                    },
                }
            }
            if let Some(m) = marker_pending.take() {
                let spans = [InlineSpan {
                    text: m,
                    ..Default::default()
                }];
                self.layout_marker_paragraph(&spans, None, marker_x, marker_x, marker_w, 4.0)?;
            }
        }
        if nested {
            self.y = (self.y + self.gap(4.0)).min(CONTENT_H);
        }
        Ok(())
    }

    fn layout_marker_paragraph(
        &mut self,
        spans: &[InlineSpan],
        marker: Option<&str>,
        marker_x: f64,
        x: f64,
        width: f64,
        margin_bottom: f64,
    ) -> Result<(), String> {
        let spec = body_spec(BODY_SIZE, BODY_LINE_H, PRINT_BODY);
        let built = self.text.build_lines(spans, &spec, width)?;
        if built.lines.is_empty() {
            return Ok(());
        }
        let lh = self.lh(&spec);
        let marker_w = (x - marker_x).max(8.0);
        let mut marker_built = match marker {
            Some(m) if !m.trim().is_empty() => {
                let ms = [InlineSpan {
                    text: m.to_string(),
                    ..Default::default()
                }];
                Some(self.text.build_lines(&ms, &spec, marker_w)?)
            }
            _ => None,
        };
        let total = built.lines.len();
        let mut idx = 0usize;
        let mut first = true;
        while idx < total {
            self.check_time()?;
            if self.y > 0.0 && self.y + lh > CONTENT_H + 0.01 {
                self.new_page()?;
            }
            let available = (CONTENT_H - self.y).max(0.0);
            let max_fit = (available / lh).floor() as usize;
            let max_fit = if max_fit == 0 {
                if self.y > 0.0 {
                    self.new_page()?;
                    ((CONTENT_H - self.y).max(0.0) / lh).floor().max(1.0) as usize
                } else {
                    1
                }
            } else {
                max_fit
            };
            let remaining = total - idx;
            let mut count = if max_fit >= remaining {
                remaining
            } else {
                split_line_count(remaining, max_fit, 2, 2)
            };
            if count == 0 {
                if self.y > 0.0 {
                    self.new_page()?;
                    continue;
                }
                count = max_fit.max(1).min(remaining);
            }
            let top_y = self.y;
            if first {
                if let Some(mb) = marker_built.take() {
                    if let Some(line) = mb.lines.first() {
                        self.add_text_line(line, marker_x, top_y, lh);
                    }
                }
            }
            let mut ty = top_y;
            for line in &built.lines[idx..idx + count] {
                self.add_text_line(line, x, ty, lh);
                ty += lh;
            }
            self.y = ty;
            idx += count;
            first = false;
            if idx < total {
                self.new_page()?;
            }
        }
        self.y = (self.y + self.gap(margin_bottom)).min(CONTENT_H);
        Ok(())
    }

    pub(super) fn layout_quote(&mut self, spans: &[InlineSpan]) -> Result<(), String> {
        self.layout_quote_in(spans, MARGIN_SIDE, CONTENT_W)
    }

    pub(super) fn layout_quote_in(
        &mut self,
        spans: &[InlineSpan],
        left: f64,
        width: f64,
    ) -> Result<(), String> {
        let spec = body_spec(BODY_SIZE, BODY_LINE_H, PRINT_QUOTE);
        let inner_w = (width - 12.0).max(40.0);
        let built = self.text.build_lines(spans, &spec, inner_w)?;
        if built.lines.is_empty() {
            return Ok(());
        }
        let lh = self.lh(&spec);
        let total = built.lines.len();
        let mut idx = 0usize;
        let mut first = true;
        while idx < total {
            self.check_time()?;
            let mut top_gap = if first && self.y > 0.0 { self.gap(10.0) } else { 0.0 };
            if self.y > 0.0 && self.y + top_gap + lh > CONTENT_H + 0.01 {
                self.new_page()?;
                top_gap = 0.0;
            }
            let available = (CONTENT_H - self.y - top_gap).max(0.0);
            let mut max_fit = (available / lh).floor() as usize;
            if max_fit == 0 {
                if self.y > 0.0 {
                    self.new_page()?;
                    first = false;
                    continue;
                }
                max_fit = 1;
            }
            let remaining = total - idx;
            let mut count = if max_fit >= remaining {
                remaining
            } else {
                split_line_count(remaining, max_fit, 2, 2)
            };
            if count == 0 {
                if self.y > 0.0 {
                    self.new_page()?;
                    first = false;
                    continue;
                }
                count = max_fit.max(1).min(remaining);
            }
            if top_gap > 0.0 {
                self.y += top_gap;
            }
            let chunk_top = self.y;
            let mut top_y = chunk_top;
            for line in &built.lines[idx..idx + count] {
                self.add_text_line(line, left + 12.0, top_y, lh);
                top_y += lh;
            }
            self.ops.push(DrawOp::RectFill {
                x: left,
                top_y: chunk_top,
                w: 2.0,
                h: top_y - chunk_top,
                color: NOTE_BORDER,
                radius: 0.0,
            });
            self.y = top_y;
            idx += count;
            first = false;
            if idx < total {
                self.new_page()?;
            }
        }
        self.y = (self.y + self.gap(12.0)).min(CONTENT_H);
        Ok(())
    }

    pub(super) fn layout_rule(&mut self) -> Result<(), String> {
        self.layout_rule_in(MARGIN_SIDE, CONTENT_W)
    }

    pub(super) fn layout_rule_in(&mut self, left: f64, width: f64) -> Result<(), String> {
        self.check_time()?;
        if self.y > 0.0 && self.y + self.gap(28.0) > CONTENT_H + 0.01 {
            self.new_page()?;
        }
        let y = self.y + self.gap(14.0);
        if y < CONTENT_H {
            self.ops.push(DrawOp::Line {
                x1: left,
                y1_top: y,
                x2: left + width,
                y2_top: y,
                color: TABLE_BORDER,
                width: 0.6,
            });
        }
        self.y = (self.y + self.gap(28.0)).min(CONTENT_H);
        Ok(())
    }

    pub(super) fn layout_missing(&mut self, label: &str) -> Result<(), String> {
        let text = if label.trim().is_empty() {
            crate::i18n::t("图片未保存到本地").to_string()
        } else {
            label.trim().to_string()
        };
        let spans = [InlineSpan {
            text,
            muted: true,
            ..Default::default()
        }];
        let spec = ui_spec(FontRole::UiRegular, META_SIZE, CAPTION_LINE_H, PRINT_MISSING);
        self.layout_text_flow(&spans, &spec, MARGIN_SIDE, CONTENT_W, 8.0, 8.0, 1, 1)
    }
}
