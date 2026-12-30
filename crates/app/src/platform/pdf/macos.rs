//! macOS 原生 A4 PDF 输出：后台导出线程直接使用 CGPDFContext + CoreText CTLineDraw，
//! 不依赖 WKWebView / NSPrintOperation / 隐藏 NSWindow / 主线程，不会与 AppKit 打印互等死锁。
//! 中文文本层由 CoreText 直接写入 PDF，保持正常 Unicode（不经过 AppKit/NSAttributedString.draw）。

use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

use objc2_core_foundation::{CFURL, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGPDFContextBeginPage, CGPDFContextClose, CGPDFContextCreateWithURL, CGPDFContextEndPage,
};

use super::validate_pdf_file;
use crate::pdf_export::native_doc::build_native_document;
use crate::pdf_export::native_layout::{
    CONTENT_H, EXPORT_TIMEOUT_SECS, PAGE_H, PAGE_W, check_page_limit, should_compact_sparse_tail,
};
use crate::pdf_export::{PdfDocument, PdfImageAsset};

mod draw;
mod image;
mod layout;
mod summary;
mod table;
mod text;

pub(super) fn render_document_to_pdf(
    doc: &PdfDocument<'_>,
    images: &HashMap<String, PdfImageAsset>,
    dest: &Path,
) -> Result<(), String> {
    let started = Instant::now();
    let native = build_native_document(doc, images);
    let text_engine = text::TextEngine::new(doc.font_preset, doc.font_family);
    let mut normal = layout::LayoutEngine::new(&text_engine, images, started);
    let mut plan = normal.layout_document(&native)?;
    if plan.pages.len() > 1 {
        let last_used = plan
            .pages
            .last()
            .map(|p| p.used_height)
            .unwrap_or(0.0);
        let has_sparse_page = plan
            .pages
            .iter()
            .any(|p| should_compact_sparse_tail(p.used_height, CONTENT_H));
        if has_sparse_page {
            let mut tight = layout::LayoutEngine::new(&text_engine, images, started);
            tight.set_density(layout::Density::Tight);
            if let Ok(tight_plan) = tight.layout_document(&native) {
                let tight_last = tight_plan
                    .pages
                    .last()
                    .map(|p| p.used_height)
                    .unwrap_or(0.0);
                if tight_plan.pages.len() < plan.pages.len()
                    || (tight_plan.pages.len() == plan.pages.len()
                        && tight_last > last_used + 12.0)
                {
                    plan = tight_plan;
                }
            }
        }
    }
    check_page_limit(plan.pages.len())?;
    if started.elapsed() > Duration::from_secs(EXPORT_TIMEOUT_SECS) {
        return Err(format!(
            "A4 PDF 导出超时（超过 {EXPORT_TIMEOUT_SECS} 秒），已取消"
        ));
    }

    let url = CFURL::from_file_path(dest)
        .ok_or_else(|| "无法创建 PDF 输出路径".to_string())?;
    let media_box = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(PAGE_W, PAGE_H));
    let context = unsafe { CGPDFContextCreateWithURL(Some(&url), &media_box, None) }
        .ok_or_else(|| "无法创建 PDF 输出文件".to_string())?;
    let total = plan.pages.len();
    let draw_result = (|| -> Result<(), String> {
        for (idx, page) in plan.pages.iter().enumerate() {
            if started.elapsed() > Duration::from_secs(EXPORT_TIMEOUT_SECS) {
                return Err(format!(
                    "A4 PDF 导出超时（超过 {EXPORT_TIMEOUT_SECS} 秒），已取消"
                ));
            }
            unsafe {
                CGPDFContextBeginPage(Some(&context), None);
            }
            let result = draw::draw_page(
                &context,
                page,
                &text_engine,
                &native.domain,
                idx + 1,
                total,
            );
            CGPDFContextEndPage(Some(&context));
            result?;
        }
        Ok(())
    })();
    CGPDFContextClose(Some(&context));
    drop(context);
    if let Err(err) = draw_result {
        let _ = std::fs::remove_file(dest);
        return Err(err);
    }
    if let Err(err) = validate_pdf_file(dest) {
        let _ = std::fs::remove_file(dest);
        return Err(err);
    }
    Ok(())
}
