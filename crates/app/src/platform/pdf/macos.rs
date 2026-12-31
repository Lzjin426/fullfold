//! macOS 原生 A4 PDF 输出：后台导出线程直接使用 CGPDFContext + CoreText CTLineDraw，
//! 不依赖 WKWebView / NSPrintOperation / 隐藏 NSWindow / 主线程。
//! 写入阶段通过 CGDataConsumer 回调硬限制 64MB，超时覆盖文档构建/排版/绘制/关闭全过程。

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::ptr::NonNull;
use std::rc::Rc;
use std::time::Instant;

use objc2_core_foundation::{CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGDataConsumer, CGDataConsumerCallbacks, CGPDFContextBeginPage, CGPDFContextClose,
    CGPDFContextCreate, CGPDFContextEndPage,
};

use super::{
    check_pdf_elapsed, validate_pdf_file, PDF_EXPORT_TIMEOUT_SECS, PDF_IMAGE_PREBUDGET_BYTES,
    PDF_MAX_BYTES,
};
use crate::pdf_export::native_doc::build_native_document_at;
use crate::pdf_export::native_layout::{
    CONTENT_H, PAGE_H, PAGE_W, check_page_limit, prepare_image_budget, should_attempt_tight,
    should_compact_sparse_tail,
};
use crate::pdf_export::{PdfDocument, PdfImageAsset};

mod draw;
mod image;
mod layout;
mod list;
mod summary;
mod table;
mod text;

const TIGHT_ELAPSED_RESERVE_SECS: u64 = 8;

struct BoundedState {
    file: File,
    written: usize,
    error: Option<String>,
}

struct BoundedOutput {
    state: Rc<RefCell<BoundedState>>,
    consumer: Option<CFRetained<CGDataConsumer>>,
}

unsafe extern "C-unwind" fn bounded_put_bytes(
    info: *mut c_void,
    buffer: NonNull<c_void>,
    count: usize,
) -> usize {
    if count == 0 || info.is_null() {
        return 0;
    }
    let state = unsafe { &*(info as *const RefCell<BoundedState>) };
    let Ok(mut st) = state.try_borrow_mut() else {
        return 0;
    };
    // 超限后丢弃后续字节但回报已消费，避免 CoreGraphics 因短写重试/卡住；关闭后按 error 拒绝。
    if st.error.is_some() {
        return count;
    }
    if !crate::pdf_export::native_layout::bounded_write_fits(st.written, count, PDF_MAX_BYTES) {
        st.error = Some(format!(
            "PDF 输出超过大小上限（{} MB），已取消导出",
            PDF_MAX_BYTES / (1024 * 1024)
        ));
        return count;
    }
    let bytes = unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), count) };
    match st.file.write_all(bytes) {
        Ok(()) => {
            st.written += count;
            count
        }
        Err(e) => {
            st.error = Some(format!("写入 PDF 失败：{e}"));
            count
        }
    }
}

unsafe extern "C-unwind" fn bounded_release(info: *mut c_void) {
    if !info.is_null() {
        let _ = unsafe { Rc::from_raw(info as *const RefCell<BoundedState>) };
    }
}

impl BoundedOutput {
    fn create(path: &Path) -> Result<Self, String> {
        let file =
            File::create(path).map_err(|e| format!("无法创建 PDF 输出文件：{e}"))?;
        let state = Rc::new(RefCell::new(BoundedState {
            file,
            written: 0,
            error: None,
        }));
        let raw = Rc::into_raw(state.clone());
        let callbacks = CGDataConsumerCallbacks {
            putBytes: Some(bounded_put_bytes),
            releaseConsumer: Some(bounded_release),
        };
        let consumer =
            unsafe { CGDataConsumer::new(raw as *mut c_void, &callbacks) };
        match consumer {
            Some(consumer) => Ok(Self {
                state,
                consumer: Some(consumer),
            }),
            None => {
                let _ = unsafe { Rc::from_raw(raw as *const RefCell<BoundedState>) };
                Err("无法创建 PDF 输出数据流".to_string())
            }
        }
    }

    fn consumer(&self) -> &CGDataConsumer {
        self.consumer
            .as_deref()
            .expect("BoundedOutput consumer must exist")
    }

    fn take_error(&self) -> Option<String> {
        self.state.borrow().error.clone()
    }

    fn flush_file(&self) -> Result<(), String> {
        self.state
            .borrow_mut()
            .file
            .flush()
            .map_err(|e| format!("写入 PDF 失败：{e}"))
    }
}

pub(super) fn render_document_to_pdf(
    doc: &PdfDocument<'_>,
    images: &HashMap<String, PdfImageAsset>,
    dest: &Path,
    started: Instant,
) -> Result<(), String> {
    check_pdf_elapsed(started)?;
    let native = build_native_document_at(doc, images, started)?;
    check_pdf_elapsed(started)?;
    prepare_image_budget(images, PDF_IMAGE_PREBUDGET_BYTES)?;
    check_pdf_elapsed(started)?;

    let text_engine = text::TextEngine::new(doc.font_preset, doc.font_family, started);
    let image_cache: layout::SharedImageCache = Rc::new(RefCell::new(HashMap::new()));
    let mut normal =
        layout::LayoutEngine::new_with_cache(&text_engine, images, started, image_cache.clone());
    let mut plan = normal.layout_document(&native)?;
    check_pdf_elapsed(started)?;
    if plan.pages.len() > 1 {
        let has_sparse_page = plan
            .pages
            .iter()
            .any(|p| should_compact_sparse_tail(p.used_height, CONTENT_H));
        if has_sparse_page
            && should_attempt_tight(
                started.elapsed(),
                PDF_EXPORT_TIMEOUT_SECS,
                TIGHT_ELAPSED_RESERVE_SECS,
            )
        {
            let mut tight =
                layout::LayoutEngine::new_with_cache(&text_engine, images, started, image_cache);
            tight.set_density(layout::Density::Tight);
            if let Ok(tight_plan) = tight.layout_document(&native) {
                check_pdf_elapsed(started)?;
                let normal_last = plan.pages.last().map(|p| p.used_height).unwrap_or(0.0);
                let tight_last = tight_plan.pages.last().map(|p| p.used_height).unwrap_or(0.0);
                if tight_plan.pages.len() < plan.pages.len()
                    || (tight_plan.pages.len() == plan.pages.len()
                        && tight_last > normal_last + 12.0)
                {
                    plan = tight_plan;
                }
            }
        }
    }
    check_page_limit(plan.pages.len())?;
    check_pdf_elapsed(started)?;

    let media_box = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(PAGE_W, PAGE_H));
    let output = BoundedOutput::create(dest)?;
    let context = match unsafe {
        CGPDFContextCreate(Some(output.consumer()), &media_box, None)
    } {
        Some(context) => context,
        None => {
            let _ = std::fs::remove_file(dest);
            return Err("无法创建 PDF 输出文件".to_string());
        }
    };
    let total = plan.pages.len();
    let draw_result = (|| -> Result<(), String> {
        for (idx, page) in plan.pages.iter().enumerate() {
            check_pdf_elapsed(started)?;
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
        check_pdf_elapsed(started)?;
        Ok(())
    })();
    CGPDFContextClose(Some(&context));
    drop(context);
    let write_err = output.take_error();
    let flush_err = output.flush_file();
    drop(output);
    if let Some(err) = write_err {
        let _ = std::fs::remove_file(dest);
        return Err(err);
    }
    if let Err(err) = flush_err {
        let _ = std::fs::remove_file(dest);
        return Err(err);
    }
    if let Err(err) = draw_result {
        let _ = std::fs::remove_file(dest);
        return Err(err);
    }
    if let Err(err) = check_pdf_elapsed(started) {
        let _ = std::fs::remove_file(dest);
        return Err(err);
    }
    if let Err(err) = validate_pdf_file(dest) {
        let _ = std::fs::remove_file(dest);
        return Err(err);
    }
    if let Err(err) = check_pdf_elapsed(started) {
        let _ = std::fs::remove_file(dest);
        return Err(err);
    }
    Ok(())
}
