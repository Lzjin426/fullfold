//! A4 PDF 导出入口、完成回包与右下角轻提示动作。

use crate::api::ItemKind;
use crate::bg::Job;
use crate::state::pdf_export::{PdfExportRequest, PdfToastTone};
use crate::*;

impl AppView {
    /// 当前阅读字体（实际命中字族）解析，与阅读器正文共用同一真相源。
    pub(crate) fn current_pdf_font_family(&self, cx: &App) -> Option<String> {
        crate::ui::reader_pane::current_reader_font_family(&self.settings.reader_font, cx)
    }

    pub(crate) fn build_pdf_request(
        &self,
        ids: Vec<ItemId>,
        include_highlights: bool,
        title_override: Option<String>,
        cx: &App,
    ) -> PdfExportRequest {
        PdfExportRequest {
            ids,
            include_highlights,
            title_override,
            font_family: self.current_pdf_font_family(cx),
            font_preset: self.settings.reader_font.clone(),
        }
    }

    pub(crate) fn start_pdf_export(
        &mut self,
        request: PdfExportRequest,
        cx: &mut Context<Self>,
    ) {
        if self.pdf_export.in_flight || request.ids.is_empty() {
            return;
        }
        if !crate::platform::pdf::supported() {
            let message = if let Some(q) = &mut self.quiet_integration.quiet_dialog
                && q.target == crate::ui::quiet_modal::ExportTarget::Pdf
            {
                crate::state::pdf_export::gate_pdf_export_platform(
                    false,
                    &mut q.exporting,
                    &mut q.error,
                )
                .expect_err("当前平台不支持 PDF 导出")
            } else {
                crate::i18n::t("当前平台暂未支持 A4 PDF 导出").to_string()
            };
            self.pdf_export.finish_failure(message, Instant::now());
            cx.notify();
            return;
        }
        self.pdf_export.begin(request.clone());
        self.bg.send(Job::PdfExport {
            ids: request.ids,
            include_highlights: request.include_highlights,
            title_override: request.title_override,
            font_family: request.font_family,
            font_preset: request.font_preset,
        });
        cx.notify();
    }

    /// 阅读器「… → 导出为 A4 PDF」：零弹窗直达下载文件夹，默认附带高亮与批注。
    pub(crate) fn export_reader_pdf_direct(&mut self, cx: &mut Context<Self>) {
        if self.pdf_export.in_flight {
            return;
        }
        self.flush_highlight_note(cx);
        let item = self
            .clip_reader
            .as_ref()
            .and_then(|clip| clip.item.as_ref())
            .cloned();
        let Some(item) = item else {
            return;
        };
        let request = self.build_pdf_request(vec![item.id.clone()], true, None, cx);
        self.start_pdf_export(request, cx);
    }

    /// 统一导出弹窗「PDF」目标的提交入口。
    pub(crate) fn submit_pdf_export(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.flush_highlight_note(cx);
        let Some(q) = &self.quiet_integration.quiet_dialog else {
            return;
        };
        if q.exporting || q.target != crate::ui::quiet_modal::ExportTarget::Pdf {
            return;
        }
        let ids = q.ids.clone();
        let include_highlights = q.include_highlights;
        let title_val = q.title_input.read(cx).value().trim().to_string();
        let kinds: Vec<ItemKind> = ids
            .iter()
            .map(|id| {
                self.collection
                    .items
                    .iter()
                    .find(|item| &item.id == id)
                    .map(|item| item.kind)
                    .or_else(|| {
                        self.clip_reader
                            .as_ref()
                            .filter(|clip| clip.item.as_ref().is_some_and(|item| &item.id == id))
                            .and_then(|clip| clip.item.as_ref())
                            .map(|item| item.kind)
                    })
                    .unwrap_or(ItemKind::Article)
            })
            .collect();
        if kinds
            .iter()
            .any(|kind| !matches!(kind, ItemKind::Article | ItemKind::Video))
        {
            if let Some(q) = &mut self.quiet_integration.quiet_dialog {
                q.error = Some(crate::i18n::t("PDF 仅支持文章与视频剪藏").to_string());
            }
            cx.notify();
            return;
        }
        let title_override = (!title_val.is_empty()).then_some(title_val);
        let request = self.build_pdf_request(ids, include_highlights, title_override, cx);
        if let Some(q) = &mut self.quiet_integration.quiet_dialog {
            q.exporting = true;
            q.error = None;
        }
        self.start_pdf_export(request, cx);
        cx.notify();
    }

    /// 后台回包：统一处理弹窗态、成功/失败轻提示与关闭弹窗。
    pub(crate) fn handle_pdf_export_done(
        &mut self,
        result: std::result::Result<Vec<PathBuf>, String>,
        cx: &mut Context<Self>,
    ) {
        let now = Instant::now();
        let target_is_pdf = self
            .quiet_integration
            .quiet_dialog
            .as_ref()
            .is_some_and(|q| q.target == crate::ui::quiet_modal::ExportTarget::Pdf);
        match result {
            Ok(paths) => {
                if let Some(q) = &mut self.quiet_integration.quiet_dialog {
                    q.exporting = false;
                }
                if target_is_pdf {
                    self.close_quiet_export_dialog();
                }
                if let Some(last) = paths.last().cloned() {
                    crate::telemetry::increment("export_pdf");
                    self.pdf_export.finish_success(last, paths.len(), now);
                } else {
                    self.pdf_export.finish_failure(
                        crate::i18n::t("PDF 导出未生成文件").to_string(),
                        now,
                    );
                }
            }
            Err(err) => {
                if let Some(q) = &mut self.quiet_integration.quiet_dialog {
                    q.exporting = false;
                    q.error = Some(err.clone());
                }
                self.pdf_export.finish_failure(err, now);
            }
        }
        cx.notify();
    }

    pub(crate) fn retry_pdf_export(&mut self, cx: &mut Context<Self>) {
        if self.pdf_export.in_flight {
            return;
        }
        let Some(request) = self.pdf_export.last_request.clone() else {
            return;
        };
        if let Some(q) = &mut self.quiet_integration.quiet_dialog
            && q.target == crate::ui::quiet_modal::ExportTarget::Pdf
        {
            q.exporting = true;
            q.error = None;
        }
        self.start_pdf_export(request, cx);
    }

    pub(crate) fn open_pdf_toast_file(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self
            .pdf_export
            .toast
            .as_ref()
            .and_then(|toast| toast.path.clone())
        else {
            return;
        };
        if let Err(err) = crate::platform::shell::open_path(&path) {
            self.pdf_export.finish_failure(
                crate::i18n::tf("无法打开文件：{e}", &[("e", err.to_string())]),
                Instant::now(),
            );
            cx.notify();
        }
    }

    pub(crate) fn reveal_pdf_toast_file(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self
            .pdf_export
            .toast
            .as_ref()
            .and_then(|toast| toast.path.clone())
        else {
            return;
        };
        if let Err(err) = crate::platform::shell::reveal_in_file_manager(&path) {
            self.pdf_export.finish_failure(
                crate::i18n::tf("无法定位文件：{e}", &[("e", err.to_string())]),
                Instant::now(),
            );
            cx.notify();
        }
    }

    /// devtools / 自动化：当前导出状态探针。
    #[cfg(feature = "devtools")]
    pub(crate) fn pdf_export_probe(
        &self,
    ) -> (bool, Option<&'static str>, Option<String>, u64) {
        let tone = self.pdf_export.toast.as_ref().map(|toast| match toast.tone {
            PdfToastTone::Success => "success",
            PdfToastTone::Failure => "failure",
        });
        let path = self
            .pdf_export
            .toast
            .as_ref()
            .and_then(|toast| toast.path.as_ref())
            .map(|p| p.display().to_string());
        (
            self.pdf_export.in_flight,
            tone,
            path,
            self.pdf_export.attempts,
        )
    }
}
