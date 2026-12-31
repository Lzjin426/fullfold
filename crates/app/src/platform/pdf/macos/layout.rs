//! macOS 原生版式引擎：CoreText 实测行宽/行数，按 A4 净内容区逐页排布并产出绘制 ops。
//! 分页安全：页数上限、耗时上限、孤行/寡行控制、尽量保持块完整、尾页稀疏时二次紧排。

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use objc2_core_foundation::CFRetained;
use objc2_core_graphics::CGImage;

use super::draw::{DocumentPlan, DrawOp, PagePlan};
use super::image::decode_image_asset;
use super::text::{FontRole, TextEngine, TextLine, TextSpec, body_spec, mono_spec, ui_spec};
use crate::pdf_export::native_doc::{
    FigureBlock, InlineSpan, NativeBlock, NativeDocument, NoteBlock, VideoCardBlock,
};
use crate::pdf_export::PdfImageAsset;
use crate::pdf_export::native_layout::{
    BODY_LINE_H, BODY_SIZE, CAPTION_LINE_H, CAPTION_SIZE, CODE_LINE_H, CODE_SIZE, CONTENT_H,
    CONTENT_W, EXPORT_TIMEOUT_SECS, MAX_PAGES, MARGIN_SIDE, META_LINE_H, META_SIZE,
    TITLE_LINE_H, TITLE_SIZE, choose_video_link, figure_needs_split, fit_image_within,
    heading_metrics, split_line_count, video_card_needs_split,
};
use crate::pdf_export::palette::{
    CODE_BG, NOTE_BG, NOTE_BORDER, PRINT_BODY, PRINT_CAPTION, PRINT_CODE, PRINT_MUTED,
    PRINT_NOTE, PRINT_TITLE, TABLE_BORDER, VIDEO_BG,
};

pub(super) type SharedImageCache = Rc<RefCell<HashMap<String, Option<CFRetained<CGImage>>>>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Density {
    Normal,
    Tight,
}

impl Density {
    fn line_scale(self) -> f64 {
        match self {
            Density::Normal => 1.0,
            Density::Tight => 0.96,
        }
    }
    fn gap_scale(self) -> f64 {
        match self {
            Density::Normal => 1.0,
            Density::Tight => 0.78,
        }
    }
}

pub(super) struct LayoutEngine<'a> {
    pub(super) text: &'a TextEngine,
    pub(super) images: &'a HashMap<String, PdfImageAsset>,
    pub(super) image_cache: SharedImageCache,
    pub(super) density: Density,
    pages: Vec<PagePlan>,
    pub(super) ops: Vec<DrawOp>,
    pub(super) y: f64,
    pub(super) started: Instant,
}

impl<'a> LayoutEngine<'a> {
    pub(crate) fn new_with_cache(
        text: &'a TextEngine,
        images: &'a HashMap<String, PdfImageAsset>,
        started: Instant,
        image_cache: SharedImageCache,
    ) -> Self {
        Self {
            text,
            images,
            image_cache,
            density: Density::Normal,
            pages: Vec::new(),
            ops: Vec::new(),
            y: 0.0,
            started,
        }
    }

    pub(crate) fn set_density(&mut self, density: Density) {
        self.density = density;
    }

    pub(super) fn lh(&self, spec: &TextSpec) -> f64 {
        spec.line_height * self.density.line_scale()
    }

    pub(super) fn gap(&self, value: f64) -> f64 {
        value * self.density.gap_scale()
    }

    pub(super) fn check_time(&self) -> Result<(), String> {
        if self.started.elapsed() > Duration::from_secs(EXPORT_TIMEOUT_SECS) {
            Err(format!(
                "A4 PDF 导出超时（超过 {EXPORT_TIMEOUT_SECS} 秒），已取消"
            ))
        } else {
            Ok(())
        }
    }

    pub(super) fn new_page(&mut self) -> Result<(), String> {
        self.check_time()?;
        if !self.ops.is_empty() || self.y > 0.0 {
            if self.pages.len() >= MAX_PAGES {
                return Err(format!(
                    "文档过长，超过 A4 PDF 导出上限 {MAX_PAGES} 页"
                ));
            }
            self.pages.push(PagePlan {
                ops: std::mem::take(&mut self.ops),
                used_height: self.y.clamp(0.0, CONTENT_H),
            });
            self.y = 0.0;
        }
        Ok(())
    }

    pub(super) fn ensure_fit(&mut self, height: f64) -> Result<(), String> {
        if self.y > 0.5 && self.y + height > CONTENT_H + 0.01 {
            self.new_page()?;
        }
        Ok(())
    }

    pub(super) fn image_for(&mut self, key: &str) -> Result<Option<CFRetained<CGImage>>, String> {
        if let Some(found) = self.image_cache.borrow().get(key).cloned() {
            return Ok(found);
        }
        self.check_time()?;
        let decoded = self.images.get(key).and_then(decode_image_asset);
        self.check_time()?;
        self.image_cache.borrow_mut().insert(key.to_string(), decoded.clone());
        Ok(decoded)
    }

    pub(super) fn add_text_line(
        &mut self,
        line: &TextLine,
        x: f64,
        top_y: f64,
        line_height: f64,
    ) {
        self.ops.push(DrawOp::Text {
            line: line.clone(),
            x,
            top_y,
            line_height,
        });
    }

    pub(crate) fn layout_document(&mut self, doc: &NativeDocument) -> Result<DocumentPlan, String> {
        for block in &doc.blocks {
            self.check_time()?;
            self.layout_block(block)?;
        }
        self.check_time()?;
        if !self.ops.is_empty() || self.y > 0.0 || self.pages.is_empty() {
            self.pages.push(PagePlan {
                ops: std::mem::take(&mut self.ops),
                used_height: self.y.clamp(0.0, CONTENT_H),
            });
        }
        Ok(DocumentPlan {
            pages: std::mem::take(&mut self.pages),
        })
    }

    fn layout_block(&mut self, block: &NativeBlock) -> Result<(), String> {
        match block {
            NativeBlock::Eyebrow(domain) => {
                let spans = [InlineSpan {
                    text: domain.clone(),
                    ..Default::default()
                }];
                let spec = ui_spec(FontRole::UiRegular, META_SIZE, META_LINE_H, PRINT_MUTED);
                self.layout_text_flow(&spans, &spec, MARGIN_SIDE, CONTENT_W, 0.0, 9.0, 1, 1)
            }
            NativeBlock::Title(title) => {
                let spans = [InlineSpan {
                    text: title.clone(),
                    ..Default::default()
                }];
                let spec = ui_spec(FontRole::UiSemibold, TITLE_SIZE, TITLE_LINE_H, PRINT_TITLE);
                self.layout_text_flow(&spans, &spec, MARGIN_SIDE, CONTENT_W, 0.0, 8.0, 1, 1)
            }
            NativeBlock::Meta(meta) => {
                let spans = [InlineSpan {
                    text: meta.clone(),
                    ..Default::default()
                }];
                let spec = ui_spec(FontRole::UiRegular, META_SIZE, META_LINE_H, PRINT_MUTED);
                self.layout_text_flow(&spans, &spec, MARGIN_SIDE, CONTENT_W, 0.0, 13.0, 1, 1)
            }
            NativeBlock::Note(note) => self.layout_note(note),
            NativeBlock::Heading { level, text } => self.layout_heading(*level, text),
            NativeBlock::Paragraph(spans) => {
                let spec = body_spec(BODY_SIZE, BODY_LINE_H, PRINT_BODY);
                self.layout_text_flow(spans, &spec, MARGIN_SIDE, CONTENT_W, 0.0, 10.0, 2, 2)
            }
            NativeBlock::BlockQuote(spans) => self.layout_quote(spans),
            NativeBlock::List(list) => self.layout_list_block(list),
            NativeBlock::CodeBlock { lang, text } => {
                let _ = lang;
                self.layout_code(text)
            }
            NativeBlock::Figure(fig) => self.layout_figure_in(fig, MARGIN_SIDE, CONTENT_W),
            NativeBlock::VideoCard(card) => self.layout_video_card(card),
            NativeBlock::Table(table) => self.layout_table(table),
            NativeBlock::HorizontalRule => self.layout_rule(),
            NativeBlock::MissingImage(label) => self.layout_missing(label),
            NativeBlock::PageBreak => self.new_page(),
            NativeBlock::Summary(summary) => self.layout_summary(summary),
        }
    }

    pub(super) fn layout_text_flow(
        &mut self,
        spans: &[InlineSpan],
        spec: &TextSpec,
        x: f64,
        width: f64,
        margin_top: f64,
        margin_bottom: f64,
        min_first: usize,
        min_last: usize,
    ) -> Result<(), String> {
        let built = self.text.build_lines(spans, spec, width)?;
        if built.lines.is_empty() {
            return Ok(());
        }
        let lh = self.lh(spec);
        let total = built.lines.len();
        let mut idx = 0usize;
        let mut first = true;
        while idx < total {
            self.check_time()?;
            let mut top_gap = if first && self.y > 0.0 {
                self.gap(margin_top)
            } else {
                0.0
            };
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
                split_line_count(remaining, max_fit, min_first, min_last)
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
            let mut top_y = self.y;
            for line in &built.lines[idx..idx + count] {
                self.add_text_line(line, x, top_y, lh);
                top_y += lh;
            }
            self.y = top_y;
            idx += count;
            first = false;
            if idx < total {
                self.new_page()?;
            }
        }
        if !built.lines.is_empty() {
            self.y = (self.y + self.gap(margin_bottom)).min(CONTENT_H);
        }
        Ok(())
    }

    fn layout_heading(&mut self, level: u8, text: &str) -> Result<(), String> {
        self.layout_heading_in(level, text, MARGIN_SIDE, CONTENT_W)
    }

    pub(super) fn layout_heading_in(
        &mut self,
        level: u8,
        text: &str,
        left: f64,
        width: f64,
    ) -> Result<(), String> {
        let (size, line_h, margin_top, margin_bottom) = heading_metrics(level);
        let spec = ui_spec(FontRole::UiSemibold, size, line_h, PRINT_TITLE);
        let spans = [InlineSpan {
            text: text.to_string(),
            ..Default::default()
        }];
        let built = self.text.build_lines(&spans, &spec, width)?;
        if built.lines.is_empty() {
            return Ok(());
        }
        let lh = self.lh(&spec);
        let reserve = self.gap(margin_bottom) + self.lh(&body_spec(BODY_SIZE, BODY_LINE_H, PRINT_BODY)) * 2.0;
        let need = built.height(lh) + reserve + if self.y > 0.0 { self.gap(margin_top) } else { 0.0 };
        if self.y > 0.0 && self.y + need > CONTENT_H + 0.01 {
            self.new_page()?;
        }
        let top_gap = if self.y > 0.0 { self.gap(margin_top) } else { 0.0 };
        self.y += top_gap;
        let mut top_y = self.y;
        for line in &built.lines {
            self.add_text_line(line, left, top_y, lh);
            top_y += lh;
        }
        self.y = (top_y + self.gap(margin_bottom)).min(CONTENT_H);
        Ok(())
    }

    pub(super) fn layout_note(&mut self, note: &NoteBlock) -> Result<(), String> {
        let label_spec = ui_spec(FontRole::UiRegular, 8.5, 12.0, PRINT_MUTED);
        let body_spec = body_spec(11.0, 19.0, PRINT_NOTE);
        let inner_w = CONTENT_W - 20.0;
        let label_spans = [InlineSpan {
            text: note.label.clone(),
            ..Default::default()
        }];
        let body_spans: Vec<InlineSpan> = note
            .text
            .split('\n')
            .enumerate()
            .flat_map(|(i, line)| {
                let mut v = Vec::new();
                if i > 0 {
                    v.push(InlineSpan {
                        text: "\n".to_string(),
                        ..Default::default()
                    });
                }
                v.push(InlineSpan {
                    text: line.to_string(),
                    ..Default::default()
                });
                v
            })
            .collect();
        let label = self.text.build_lines(&label_spans, &label_spec, inner_w)?;
        let body = self.text.build_lines(&body_spans, &body_spec, inner_w)?;
        let label_h = label.height(self.lh(&label_spec)).max(12.0);
        let body_lh = self.lh(&body_spec);
        let mut body_idx = 0usize;
        let total_pad = 14.0;
        while body_idx < body.lines.len() || (body.lines.is_empty() && body_idx == 0) {
            self.check_time()?;
            let remaining_lines = body.lines.len().saturating_sub(body_idx);
            let reserve = 10.0 + label_h + 3.0 + total_pad;
            let avail = (CONTENT_H - self.y).max(0.0);
            let mut max_lines = ((avail - reserve) / body_lh).floor().max(0.0) as usize;
            if self.y > 0.0 && (max_lines == 0 || self.y + reserve + body_lh > CONTENT_H + 0.01) {
                self.new_page()?;
                max_lines = ((CONTENT_H - reserve) / body_lh).floor().max(0.0) as usize;
            }
            let take = if remaining_lines <= max_lines {
                remaining_lines
            } else {
                split_line_count(remaining_lines, max_lines.max(1), 2, 2).max(1)
            };
            let take = take.min(remaining_lines);
            let body_h = take as f64 * body_lh;
            let block_h = 7.0 + label_h + 3.0 + body_h + 7.0;
            let start_y = self.y;
            self.ops.push(DrawOp::RectFill {
                x: MARGIN_SIDE,
                top_y: start_y,
                w: CONTENT_W,
                h: block_h,
                color: NOTE_BG,
                radius: 0.0,
            });
            self.ops.push(DrawOp::RectFill {
                x: MARGIN_SIDE,
                top_y: start_y,
                w: 2.0,
                h: block_h,
                color: NOTE_BORDER,
                radius: 0.0,
            });
            let label_lh = self.lh(&label_spec);
            let mut ty = start_y + 7.0;
            for line in &label.lines {
                self.add_text_line(line, MARGIN_SIDE + 10.0, ty, label_lh);
                ty += label_lh;
            }
            ty = start_y + 7.0 + label_h + 3.0;
            for line in body.lines.iter().skip(body_idx).take(take) {
                self.add_text_line(line, MARGIN_SIDE + 10.0, ty, body_lh);
                ty += body_lh;
            }
            self.y = start_y + block_h;
            body_idx += take;
            if body.lines.is_empty() {
                break;
            }
            if body_idx < body.lines.len() {
                self.new_page()?;
            }
        }
        self.y = (self.y + self.gap(13.0)).min(CONTENT_H);
        Ok(())
    }


    fn layout_code(&mut self, text: &str) -> Result<(), String> {
        self.layout_code_in(text, MARGIN_SIDE, CONTENT_W)
    }

    pub(super) fn layout_code_in(
        &mut self,
        text: &str,
        left: f64,
        width: f64,
    ) -> Result<(), String> {
        let spec = mono_spec(CODE_SIZE, CODE_LINE_H, PRINT_CODE);
        let spans = [InlineSpan {
            text: text.to_string(),
            ..Default::default()
        }];
        let inner_w = width - 22.0;
        let built = self.text.build_lines(&spans, &spec, inner_w)?;
        let lh = self.lh(&spec);
        let lines_count = built.lines.len().max(1);
        let total_h = 20.0 + lines_count as f64 * lh;
        if total_h <= CONTENT_H {
            let top_gap = if self.y > 0.0 { self.gap(8.0) } else { 0.0 };
            if self.y > 0.0 && self.y + top_gap + total_h > CONTENT_H + 0.01 {
                self.new_page()?;
            } else {
                self.y += top_gap;
            }
            let start_y = self.y;
            self.ops.push(DrawOp::RectFill {
                x: left,
                top_y: start_y,
                w: width,
                h: total_h,
                color: CODE_BG,
                radius: 4.0,
            });
            let mut ty = start_y + 10.0;
            for line in &built.lines {
                self.add_text_line(line, left + 11.0, ty, lh);
                ty += lh;
            }
            self.y = start_y + total_h;
            self.y = (self.y + self.gap(15.0)).min(CONTENT_H);
            return Ok(());
        }
        if self.y > 0.0 {
            let top_gap = self.gap(8.0);
            if self.y + top_gap + 20.0 + lh > CONTENT_H + 0.01 {
                self.new_page()?;
            } else {
                self.y += top_gap;
            }
        }
        let mut idx = 0usize;
        while idx < built.lines.len() {
            self.check_time()?;
            let start_y = self.y;
            let avail = (CONTENT_H - start_y).max(0.0);
            let max_fit = ((avail - 20.0) / lh).floor();
            if max_fit < 1.0 {
                if self.y > 0.5 {
                    self.new_page()?;
                    continue;
                }
            }
            let max_lines = max_fit.max(1.0) as usize;
            let take = (built.lines.len() - idx).min(max_lines);
            let block_h = 20.0 + take as f64 * lh;
            self.ops.push(DrawOp::RectFill {
                x: left,
                top_y: start_y,
                w: width,
                h: block_h,
                color: CODE_BG,
                radius: 4.0,
            });
            let mut ty = start_y + 10.0;
            for line in built.lines.iter().skip(idx).take(take) {
                self.add_text_line(line, left + 11.0, ty, lh);
                ty += lh;
            }
            self.y = start_y + block_h;
            idx += take;
            if idx < built.lines.len() {
                self.new_page()?;
            }
        }
        self.y = (self.y + self.gap(15.0)).min(CONTENT_H);
        Ok(())
    }

    pub(super) fn layout_figure_in(
        &mut self,
        fig: &FigureBlock,
        left: f64,
        width: f64,
    ) -> Result<(), String> {
        self.check_time()?;
        let Some(image) = self.image_for(&fig.image.key)? else {
            let label = if fig.alt.trim().is_empty() {
                crate::i18n::t("图片未保存到本地").to_string()
            } else {
                fig.alt.clone()
            };
            return self.layout_missing(&label);
        };
        let (img_w, img_h) = if fig.portrait {
            fit_image_within(fig.image.width, fig.image.height, width, 265.0)
        } else {
            fit_image_within(fig.image.width, fig.image.height, width, 430.0)
        };
        if img_w <= 0.0 || img_h <= 0.0 {
            return self.layout_missing(&fig.alt);
        }
        let caption_spec = ui_spec(FontRole::UiRegular, CAPTION_SIZE, CAPTION_LINE_H, PRINT_CAPTION);
        let caption_spans = if fig.alt.trim().is_empty() {
            Vec::new()
        } else {
            vec![InlineSpan {
                text: fig.alt.clone(),
                ..Default::default()
            }]
        };
        let caption = self
            .text
            .build_lines(&caption_spans, &caption_spec, width)?;
        let cap_lh = self.lh(&caption_spec);
        let cap_h = if caption.lines.is_empty() {
            0.0
        } else {
            7.0 + caption.height(cap_lh)
        };
        let total = img_h + cap_h;
        let img_x = if fig.portrait {
            left + (width - img_w) / 2.0
        } else {
            left
        };
        if figure_needs_split(img_h, cap_h, CONTENT_H) {
            if self.y > 0.0 && self.y + img_h > CONTENT_H + 0.01 {
                self.new_page()?;
            }
            let start_y = self.y;
            self.ops.push(DrawOp::Image {
                image,
                x: img_x,
                top_y: start_y,
                w: img_w,
                h: img_h,
            });
            if let Some(link) = fig.link.as_deref() {
                let url = choose_video_link(&[link]);
                if !url.is_empty() {
                    self.ops.push(DrawOp::LinkRect {
                        url,
                        x: img_x,
                        top_y: start_y,
                        w: img_w,
                        h: img_h,
                    });
                }
            }
            self.y = start_y + img_h;
            if !caption.lines.is_empty() {
                self.y += 7.0;
                self.layout_text_flow(
                    &caption_spans,
                    &caption_spec,
                    left,
                    width,
                    0.0,
                    19.0,
                    1,
                    1,
                )?;
            } else {
                self.y = (self.y + self.gap(19.0)).min(CONTENT_H);
            }
            return Ok(());
        }
        self.ensure_fit(total)?;
        let start_y = self.y;
        self.ops.push(DrawOp::Image {
            image,
            x: img_x,
            top_y: start_y,
            w: img_w,
            h: img_h,
        });
        if let Some(link) = fig.link.as_deref() {
            let url = choose_video_link(&[link]);
            if !url.is_empty() {
                self.ops.push(DrawOp::LinkRect {
                    url,
                    x: img_x,
                    top_y: start_y,
                    w: img_w,
                    h: img_h,
                });
            }
        }
        let mut cy = start_y + img_h + 7.0;
        for line in &caption.lines {
            let x = if fig.portrait {
                left + (width - line.width) / 2.0
            } else {
                left
            };
            self.add_text_line(line, x.max(left), cy, cap_lh);
            cy += cap_lh;
        }
        self.y = start_y + total;
        self.y = (self.y + self.gap(19.0)).min(CONTENT_H);
        Ok(())
    }

    fn layout_video_card(&mut self, card: &VideoCardBlock) -> Result<(), String> {
        self.layout_video_card_in(card, MARGIN_SIDE, CONTENT_W)
    }

    pub(super) fn layout_video_card_in(
        &mut self,
        card: &VideoCardBlock,
        left: f64,
        width: f64,
    ) -> Result<(), String> {
        self.check_time()?;
        let inner_x = left + 11.0;
        let inner_w = width - 22.0;
        let mut caption_spans: Vec<InlineSpan> = Vec::new();
        if !card.prefix.is_empty() {
            caption_spans.push(InlineSpan {
                text: card.prefix.clone(),
                ..Default::default()
            });
        }
        if let Some(url) = card.link.as_deref() {
            let url = choose_video_link(&[url]);
            if !url.is_empty() {
                caption_spans.push(InlineSpan {
                    text: url.clone(),
                    link: Some(url),
                    ..Default::default()
                });
            }
        }
        let cap_spec = ui_spec(FontRole::UiRegular, CAPTION_SIZE, META_LINE_H, PRINT_CAPTION);
        let caption = self.text.build_lines(&caption_spans, &cap_spec, inner_w)?;
        let cap_lh = self.lh(&cap_spec);
        let cap_h = caption.height(cap_lh);
        let poster = match card.poster.as_ref() {
            Some(p) => match self.image_for(&p.key)? {
                Some(img) => {
                    let (w, h) = fit_image_within(p.width, p.height, inner_w, 265.0);
                    Some((img, w, h))
                }
                None => None,
            },
            None => None,
        };
        let poster_h = poster
            .as_ref()
            .map(|(_, _, h)| *h + 8.0)
            .unwrap_or(0.0);
        let total = 10.0 + poster_h + cap_h + 9.0;
        if video_card_needs_split(poster_h, cap_h, CONTENT_H) {
            if let Some((img, w, h)) = poster {
                if self.y > 0.0 && self.y + h > CONTENT_H + 0.01 {
                    self.new_page()?;
                }
                let x = left + (width - w) / 2.0;
                let start_y = self.y;
                self.ops.push(DrawOp::Image {
                    image: img,
                    x,
                    top_y: start_y,
                    w,
                    h,
                });
                self.y = start_y + h + 8.0;
            }
            self.layout_text_flow(
                &caption_spans,
                &cap_spec,
                inner_x,
                inner_w,
                0.0,
                16.0,
                1,
                2,
            )?;
            return Ok(());
        }
        self.ensure_fit(total)?;
        let start_y = self.y;
        self.ops.push(DrawOp::RectFill {
            x: left,
            top_y: start_y,
            w: width,
            h: total,
            color: VIDEO_BG,
            radius: 4.0,
        });
        self.ops.push(DrawOp::RectStroke {
            x: left,
            top_y: start_y,
            w: width,
            h: total,
            color: TABLE_BORDER,
            line_width: 0.6,
            radius: 4.0,
        });
        let mut y = start_y + 10.0;
        if let Some((img, w, h)) = poster {
            let x = left + (width - w) / 2.0;
            self.ops.push(DrawOp::Image {
                image: img,
                x,
                top_y: y,
                w,
                h,
            });
            y += h + 8.0;
        }
        for line in &caption.lines {
            let x = inner_x + (inner_w - line.width).max(0.0) / 2.0;
            self.add_text_line(line, x, y, cap_lh);
            y += cap_lh;
        }
        self.y = start_y + total;
        self.y = (self.y + self.gap(16.0)).min(CONTENT_H);
        Ok(())
    }
}
