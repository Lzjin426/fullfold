//! CoreGraphics 页面绘制：填充/描边/图片/可点击链接与 native 页脚，全部直接画到 CGPDFContext。

use std::ptr;

use objc2_core_foundation::{CFString, CFURL, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGContext, CGImage, CGInterpolationQuality, CGPath, CGPDFContextSetURLForRect,
};

use super::text::{TextEngine, TextLine};
use crate::pdf_export::native_doc::InlineSpan;
use crate::pdf_export::native_layout::{
    CONTENT_W, FOOTER_BASELINE_Y, FOOTER_SIZE, MARGIN_SIDE, PAGE_H, content_page_top,
};
use crate::pdf_export::palette::{PRINT_FOOTER, Rgb};

pub(crate) enum DrawOp {
    Text {
        line: TextLine,
        x: f64,
        top_y: f64,
        line_height: f64,
    },
    RectFill {
        x: f64,
        top_y: f64,
        w: f64,
        h: f64,
        color: Rgb,
        radius: f64,
    },
    RectStroke {
        x: f64,
        top_y: f64,
        w: f64,
        h: f64,
        color: Rgb,
        line_width: f64,
        radius: f64,
    },
    Line {
        x1: f64,
        y1_top: f64,
        x2: f64,
        y2_top: f64,
        color: Rgb,
        width: f64,
    },
    Image {
        image: objc2_core_foundation::CFRetained<CGImage>,
        x: f64,
        top_y: f64,
        w: f64,
        h: f64,
    },
    LinkRect {
        url: String,
        x: f64,
        top_y: f64,
        w: f64,
        h: f64,
    },
}

#[derive(Default)]
pub(crate) struct PagePlan {
    pub ops: Vec<DrawOp>,
    pub used_height: f64,
}

#[derive(Default)]
pub(crate) struct DocumentPlan {
    pub pages: Vec<PagePlan>,
}

fn pdf_rect(x: f64, top_y: f64, w: f64, h: f64) -> CGRect {
    CGRect::new(
        CGPoint::new(x, PAGE_H - top_y - h),
        CGSize::new(w.max(0.0), h.max(0.0)),
    )
}

fn apply_fill(ctx: &CGContext, color: Rgb) {
    let (r, g, b) = color.f64_components();
    CGContext::set_rgb_fill_color(Some(ctx), r, g, b, 1.0);
}

fn apply_stroke(ctx: &CGContext, color: Rgb, width: f64) {
    let (r, g, b) = color.f64_components();
    CGContext::set_rgb_stroke_color(Some(ctx), r, g, b, 1.0);
    CGContext::set_line_width(Some(ctx), width);
}

fn rounded_path(rect: CGRect, radius: f64) -> objc2_core_foundation::CFRetained<CGPath> {
    unsafe { CGPath::with_rounded_rect(rect, radius, radius, ptr::null()) }
}

fn add_link_rect(ctx: &CGContext, url: &str, x: f64, top_y: f64, w: f64, h: f64) {
    if w <= 0.5 || h <= 0.5 {
        return;
    }
    let ns = CFString::from_str(url);
    let Some(cfurl) = CFURL::from_string(None, &ns, None) else {
        return;
    };
    let rect = pdf_rect(x, top_y, w, h);
    CGPDFContextSetURLForRect(Some(ctx), &cfurl, rect);
}

fn draw_footer(
    ctx: &CGContext,
    text: &TextEngine,
    domain: &str,
    page_no: usize,
    total: usize,
) -> Result<(), String> {
    let text_spec = super::text::ui_spec(
        super::text::FontRole::UiRegular,
        FOOTER_SIZE,
        12.0,
        PRINT_FOOTER,
    );
    let left_spans = [InlineSpan {
        text: domain.to_string(),
        ..Default::default()
    }];
    let left = text.build_lines(&left_spans, &text_spec, CONTENT_W)?;
    if let Some(line) = left.lines.first() {
        let baseline_offset = line.baseline_from_top(12.0);
        let top_y = PAGE_H - FOOTER_BASELINE_Y - baseline_offset;
        text.draw_line(ctx, line, MARGIN_SIDE, top_y, 12.0);
    }
    let label = crate::pdf_export::native_layout::footer_page_label(page_no, total);
    let right_spans = [InlineSpan {
        text: label,
        ..Default::default()
    }];
    let right = text.build_lines(&right_spans, &text_spec, CONTENT_W)?;
    if let Some(line) = right.lines.first() {
        let baseline_offset = line.baseline_from_top(12.0);
        let top_y = PAGE_H - FOOTER_BASELINE_Y - baseline_offset;
        let x = MARGIN_SIDE + CONTENT_W - line.width;
        text.draw_line(ctx, line, x, top_y, 12.0);
    }
    Ok(())
}

pub(crate) fn draw_page(
    ctx: &CGContext,
    page: &PagePlan,
    text: &TextEngine,
    domain: &str,
    page_no: usize,
    total: usize,
) -> Result<(), String> {
    for op in &page.ops {
        match op {
            DrawOp::Text {
                line,
                x,
                top_y,
                line_height,
            } => {
                let page_top_y = content_page_top(*top_y);
                text.draw_line(ctx, line, *x, page_top_y, *line_height);
                for (x1, x2, url) in &line.links {
                    add_link_rect(
                        ctx,
                        url,
                        x + x1,
                        page_top_y + 1.0,
                        (x2 - x1).max(1.0),
                        (*line_height - 2.0).max(8.0),
                    );
                }
            }
            DrawOp::RectFill {
                x,
                top_y,
                w,
                h,
                color,
                radius,
            } => {
                let rect = pdf_rect(*x, content_page_top(*top_y), *w, *h);
                apply_fill(ctx, *color);
                if *radius > 0.0 {
                    let path = rounded_path(rect, *radius);
                    CGContext::begin_path(Some(ctx));
                    CGContext::add_path(Some(ctx), Some(&path));
                    CGContext::fill_path(Some(ctx));
                } else {
                    CGContext::fill_rect(Some(ctx), rect);
                }
            }
            DrawOp::RectStroke {
                x,
                top_y,
                w,
                h,
                color,
                line_width,
                radius,
            } => {
                let rect = pdf_rect(*x, content_page_top(*top_y), *w, *h);
                apply_stroke(ctx, *color, *line_width);
                CGContext::begin_path(Some(ctx));
                if *radius > 0.0 {
                    let path = rounded_path(rect, *radius);
                    CGContext::add_path(Some(ctx), Some(&path));
                } else {
                    CGContext::add_rect(Some(ctx), rect);
                }
                CGContext::stroke_path(Some(ctx));
            }
            DrawOp::Line {
                x1,
                y1_top,
                x2,
                y2_top,
                color,
                width,
            } => {
                apply_stroke(ctx, *color, *width);
                let y1 = PAGE_H - content_page_top(*y1_top);
                let y2 = PAGE_H - content_page_top(*y2_top);
                CGContext::begin_path(Some(ctx));
                CGContext::move_to_point(Some(ctx), *x1, y1);
                CGContext::add_line_to_point(Some(ctx), *x2, y2);
                CGContext::stroke_path(Some(ctx));
            }
            DrawOp::Image {
                image,
                x,
                top_y,
                w,
                h,
            } => {
                let rect = pdf_rect(*x, content_page_top(*top_y), *w, *h);
                CGContext::set_interpolation_quality(
                    Some(ctx),
                    CGInterpolationQuality::High,
                );
                CGContext::draw_image(Some(ctx), rect, Some(image));
            }
            DrawOp::LinkRect {
                url,
                x,
                top_y,
                w,
                h,
            } => add_link_rect(ctx, url, *x, content_page_top(*top_y), *w, *h),
        }
    }
    draw_footer(ctx, text, domain, page_no, total)
}
