//! CoreText 直接排版/绘制辅助：所有文本（正文、标题、代码、页脚、汇总）都经
//! CTLineDraw 画到 CGPDFContext，避免 AppKit/NSAttributedString 把中文映射成康熙部首。

use std::cell::RefCell;
use std::collections::HashMap;
use std::ptr;
use std::time::Instant;

use objc2_core_foundation::{
    CFAttributedString, CFMutableAttributedString, CFNumber, CFRange, CFRetained, CFString, CFType,
};
use objc2_core_graphics::{
    CGAffineTransformIdentity, CGColor, CGContext, CGTextDrawingMode,
};
use objc2_core_text::{
    CTFont, CTLine, CTTypesetter, CTUnderlineStyle, kCTBackgroundColorAttributeName,
    kCTFontAttributeName, kCTForegroundColorAttributeName, kCTUnderlineColorAttributeName,
    kCTUnderlineStyleAttributeName,
};

use crate::pdf_export::native_doc::InlineSpan;
use crate::pdf_export::native_layout::{
    BodyFontChoice, body_font_choice, body_font_family_keyword, body_postscript,
    body_postscript_candidates, font_name_matches_family, mono_postscript,
    mono_postscript_candidates, ui_postscript, ui_postscript_candidates, underline_rgb,
};
use crate::pdf_export::palette::{
    INLINE_CODE_BG, PRINT_BODY, PRINT_CODE, PRINT_LINK, PRINT_MISSING, Rgb,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FontRole {
    Body,
    UiRegular,
    UiMedium,
    UiSemibold,
    Mono,
}

#[derive(Debug, Clone)]
pub(crate) struct TextSpec {
    pub role: FontRole,
    pub size: f64,
    pub line_height: f64,
    pub color: Rgb,
}

struct FontCache {
    preset: String,
    body: BodyFontChoice,
    fonts: RefCell<HashMap<(String, i32), CFRetained<CTFont>>>,
}

impl FontCache {
    fn new(preset: &str, resolved: Option<&str>) -> Self {
        Self {
            preset: preset.to_string(),
            body: body_font_choice(preset, resolved),
            fonts: RefCell::new(HashMap::new()),
        }
    }

    fn resolve_font(
        &self,
        candidates: &[&str],
        family_keyword: &str,
        size: f64,
        context: &str,
    ) -> CFRetained<CTFont> {
        let mut last: Option<CFRetained<CTFont>> = None;
        for (idx, candidate) in candidates.iter().enumerate() {
            let name = CFString::from_str(candidate);
            let created = unsafe { CTFont::with_name(&name, size, ptr::null()) };
            let ps = unsafe { created.post_script_name() }.to_string();
            let family = unsafe { created.family_name() }.to_string();
            if font_name_matches_family(&ps, &family, family_keyword) {
                if idx > 0 || ps != *candidate {
                    crate::logging::line(
                        "warn",
                        &format!(
                            "PDF 字体回退 {context}: 请求 {candidate} -> {ps} ({family})"
                        ),
                    );
                }
                return created;
            }
            last = Some(created);
        }
        if family_keyword != "pingfang" {
            let name = CFString::from_str("PingFangSC-Regular");
            let created = unsafe { CTFont::with_name(&name, size, ptr::null()) };
            let ps = unsafe { created.post_script_name() }.to_string();
            let family = unsafe { created.family_name() }.to_string();
            if font_name_matches_family(&ps, &family, "pingfang") {
                crate::logging::line(
                    "warn",
                    &format!(
                        "PDF 字体回退 {context}: 未找到 {family_keyword} 候选 {candidates:?}，回退 {ps}"
                    ),
                );
                return created;
            }
            last = Some(created);
        }
        let created = last.expect("font candidate list must not be empty");
        let ps = unsafe { created.post_script_name() }.to_string();
        let family = unsafe { created.family_name() }.to_string();
        crate::logging::line(
            "warn",
            &format!("PDF 字体回退失败 {context}: 候选 {candidates:?} 实际 {ps} ({family})"),
        );
        created
    }

    fn font(
        &self,
        postscript: &str,
        size: f64,
        role: FontRole,
        bold: bool,
        candidates: &[&str],
        family_keyword: &str,
    ) -> CFRetained<CTFont> {
        let size_milli = (size * 100.0).round() as i32;
        let key = format!(
            "{}|{:?}|{:?}|{}|{}",
            self.preset, self.body, role, bold, postscript
        );
        let cache_key = (key, size_milli);
        if let Some(found) = self.fonts.borrow().get(&cache_key).cloned() {
            return found;
        }
        let context = format!("{role:?}/{bold}/{postscript}");
        let created = self.resolve_font(candidates, family_keyword, size, &context);
        self.fonts
            .borrow_mut()
            .insert(cache_key, created.clone());
        created
    }

    fn body_font(&self, size: f64, bold: bool, italic: bool) -> CFRetained<CTFont> {
        let primary = body_postscript(self.body, bold, italic);
        let candidates = body_postscript_candidates(self.body, bold, italic);
        self.font(
            primary,
            size,
            FontRole::Body,
            bold,
            candidates,
            body_font_family_keyword(self.body),
        )
    }

    fn ui_font(&self, size: f64, role: FontRole, bold: bool) -> CFRetained<CTFont> {
        let weight = if bold {
            600
        } else {
            match role {
                FontRole::UiSemibold => 600,
                FontRole::UiMedium => 500,
                _ => 0,
            }
        };
        let primary = ui_postscript(weight);
        let candidates = ui_postscript_candidates(weight);
        self.font(primary, size, role, bold, candidates, "pingfang")
    }

    fn mono_font(&self, size: f64, bold: bool) -> CFRetained<CTFont> {
        let primary = mono_postscript(bold);
        let candidates = mono_postscript_candidates(bold);
        self.font(primary, size, FontRole::Mono, bold, candidates, "menlo")
    }
}

struct ColorCache {
    colors: RefCell<HashMap<(u8, u8, u8), CFRetained<CGColor>>>,
}

impl ColorCache {
    fn new() -> Self {
        Self {
            colors: RefCell::new(HashMap::new()),
        }
    }

    fn color(&self, rgb: Rgb) -> CFRetained<CGColor> {
        let key = (rgb.0, rgb.1, rgb.2);
        if let Some(found) = self.colors.borrow().get(&key) {
            return found.clone();
        }
        let (r, g, b) = rgb.f64_components();
        let created = CGColor::new_generic_rgb(r, g, b, 1.0);
        self.colors.borrow_mut().insert(key, created.clone());
        created
    }
}

pub(crate) struct TextEngine {
    fonts: FontCache,
    colors: ColorCache,
    started: Instant,
}

#[derive(Debug, Clone)]
pub(crate) struct TextLine {
    pub line: CFRetained<CTLine>,
    pub width: f64,
    pub ascent: f64,
    pub descent: f64,
    pub links: Vec<(f64, f64, String)>,
    pub strikes: Vec<(f64, f64)>,
}

impl TextLine {
    pub(crate) fn baseline_from_top(&self, line_height: f64) -> f64 {
        let natural = self.ascent + self.descent;
        if line_height > natural {
            ((line_height - natural) / 2.0 + self.ascent).max(self.ascent)
        } else {
            self.ascent
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct BuiltText {
    pub lines: Vec<TextLine>,
}

impl BuiltText {
    pub(crate) fn height(&self, line_height: f64) -> f64 {
        self.lines.len() as f64 * line_height
    }
}

fn set_attr(attr: &CFMutableAttributedString, range: CFRange, key: &CFString, value: &CFType) {
    unsafe {
        CFMutableAttributedString::set_attribute(Some(attr), range, Some(key), Some(value));
    }
}

impl TextEngine {
    pub(crate) fn new(preset: &str, resolved: Option<&str>, started: Instant) -> Self {
        Self {
            fonts: FontCache::new(preset, resolved),
            colors: ColorCache::new(),
            started,
        }
    }

    pub(crate) fn color(&self, rgb: Rgb) -> CFRetained<CGColor> {
        self.colors.color(rgb)
    }

    fn font_for(&self, span: &InlineSpan, spec: &TextSpec) -> CFRetained<CTFont> {
        if span.code {
            let size = if spec.role == FontRole::Mono {
                spec.size
            } else {
                spec.size * 0.92
            };
            return self.fonts.mono_font(size, span.bold);
        }
        match spec.role {
            FontRole::Body => self.fonts.body_font(spec.size, span.bold, span.italic),
            FontRole::UiRegular => self.fonts.ui_font(spec.size, FontRole::UiRegular, span.bold),
            FontRole::UiMedium => self.fonts.ui_font(spec.size, FontRole::UiMedium, span.bold),
            FontRole::UiSemibold => {
                self.fonts.ui_font(spec.size, FontRole::UiSemibold, true)
            }
            FontRole::Mono => self.fonts.mono_font(spec.size, span.bold),
        }
    }

    fn span_color(&self, span: &InlineSpan, spec: &TextSpec) -> Rgb {
        if span.muted {
            PRINT_MISSING
        } else if span.link.is_some() {
            PRINT_LINK
        } else if span.code || spec.role == FontRole::Mono {
            if spec.role == FontRole::Mono {
                spec.color
            } else {
                PRINT_CODE
            }
        } else {
            spec.color
        }
    }

    pub(crate) fn build_lines(
        &self,
        spans: &[InlineSpan],
        spec: &TextSpec,
        width: f64,
    ) -> Result<BuiltText, String> {
        crate::platform::pdf::check_pdf_elapsed(self.started)?;
        let mut full_text = String::new();
        for span in spans {
            full_text.push_str(&span.text);
        }
        if full_text.is_empty() {
            return Ok(BuiltText::default());
        }
        let cf_text = CFString::from_str(&full_text);
        let Some(mut_attr) = CFMutableAttributedString::new(None, 0) else {
            return Err("无法创建 PDF 文本属性串".to_string());
        };
        unsafe {
            CFMutableAttributedString::replace_string(
                Some(&mut_attr),
                CFRange { location: 0, length: 0 },
                Some(&cf_text),
            );
        }
        let mut links: Vec<(usize, usize, String)> = Vec::new();
        let mut strikes: Vec<(usize, usize)> = Vec::new();
        let mut cursor = 0usize;
        for span in spans {
            let len = span.text.encode_utf16().count();
            if len == 0 {
                continue;
            }
            let range = CFRange {
                location: cursor as isize,
                length: len as isize,
            };
            let font = self.font_for(span, spec);
            let font_cf: &CFType = font.as_ref();
            set_attr(
                &mut_attr,
                range,
                unsafe { kCTFontAttributeName },
                font_cf,
            );
            let color = self.color(self.span_color(span, spec));
            let color_cf: &CFType = color.as_ref();
            set_attr(
                &mut_attr,
                range,
                unsafe { kCTForegroundColorAttributeName },
                color_cf,
            );
            if span.code && spec.role != FontRole::Mono {
                let bg = self.color(INLINE_CODE_BG);
                let bg_cf: &CFType = bg.as_ref();
                set_attr(
                    &mut_attr,
                    range,
                    unsafe { kCTBackgroundColorAttributeName },
                    bg_cf,
                );
            }
            if let Some(key) = span.highlight.as_deref() {
                let underline_style = CFNumber::new_i32(CTUnderlineStyle::Single.0);
                let style_cf: &CFType = underline_style.as_ref();
                set_attr(
                    &mut_attr,
                    range,
                    unsafe { kCTUnderlineStyleAttributeName },
                    style_cf,
                );
                let underline = self.color(underline_rgb(key));
                let underline_cf: &CFType = underline.as_ref();
                set_attr(
                    &mut_attr,
                    range,
                    unsafe { kCTUnderlineColorAttributeName },
                    underline_cf,
                );
            }
            if let Some(url) = span.link.as_deref() {
                if !url.is_empty() {
                    links.push((cursor, cursor + len, url.to_string()));
                }
            }
            if span.strike {
                strikes.push((cursor, cursor + len));
            }
            cursor += len;
        }

        let attr_ref: &CFAttributedString = &mut_attr;
        let typesetter = unsafe { CTTypesetter::with_attributed_string(attr_ref) };
        let total = attr_ref.length();
        let mut lines = Vec::new();
        let mut start = 0isize;
        while start < total {
            crate::platform::pdf::check_pdf_elapsed(self.started)?;
            if lines.len() >= 4000 {
                return Err("PDF 文本行数异常，已取消导出".to_string());
            }
            let mut count = unsafe { typesetter.suggest_line_break(start, width.max(1.0)) };
            if count <= 0 {
                count = 1;
            }
            let count = count.min(total - start);
            let line = unsafe { typesetter.line(CFRange { location: start, length: count }) };
            let mut ascent = 0.0f64;
            let mut descent = 0.0f64;
            let mut leading = 0.0f64;
            let line_width = unsafe {
                line.typographic_bounds(&mut ascent, &mut descent, &mut leading)
            };
            let line_start = start.max(0) as usize;
            let line_end = line_start.saturating_add(count.max(0) as usize);
            let mut line_links = Vec::new();
            for (lstart, lend, url) in &links {
                let a = (*lstart).max(line_start);
                let b = (*lend).min(line_end);
                if b <= a {
                    continue;
                }
                let mut x1 = unsafe {
                    line.offset_for_string_index(a as isize, ptr::null_mut())
                };
                let mut x2 = if b >= line_end {
                    line_width
                } else {
                    unsafe { line.offset_for_string_index(b as isize, ptr::null_mut()) }
                };
                x1 = x1.clamp(0.0, line_width.max(0.0));
                x2 = x2.clamp(x1, line_width.max(0.0));
                if x2 - x1 < 1.0 && line_width > 1.0 {
                    x1 = 0.0;
                    x2 = line_width;
                }
                if x2 > x1 {
                    line_links.push((x1, x2, url.clone()));
                }
            }
            let mut line_strikes = Vec::new();
            for (sstart, send) in &strikes {
                let a = (*sstart).max(line_start);
                let b = (*send).min(line_end);
                if b <= a {
                    continue;
                }
                let mut x1 = unsafe {
                    line.offset_for_string_index(a as isize, ptr::null_mut())
                };
                let mut x2 = if b >= line_end {
                    line_width
                } else {
                    unsafe { line.offset_for_string_index(b as isize, ptr::null_mut()) }
                };
                x1 = x1.clamp(0.0, line_width.max(0.0));
                x2 = x2.clamp(x1, line_width.max(0.0));
                if x2 > x1 {
                    line_strikes.push((x1, x2));
                }
            }
            lines.push(TextLine {
                line,
                width: line_width,
                ascent,
                descent,
                links: line_links,
                strikes: line_strikes,
            });
            start += count;
        }
        Ok(BuiltText { lines })
    }

    pub(crate) fn draw_line(
        &self,
        ctx: &CGContext,
        line: &TextLine,
        x: f64,
        top_y: f64,
        line_height: f64,
    ) {
        let baseline_top = line.baseline_from_top(line_height);
        let y = crate::pdf_export::native_layout::PAGE_H - (top_y + baseline_top);
        unsafe {
            CGContext::set_text_matrix(Some(ctx), CGAffineTransformIdentity);
            CGContext::set_text_drawing_mode(Some(ctx), CGTextDrawingMode::Fill);
            CGContext::set_text_position(Some(ctx), x, y);
            line.line.draw(ctx);
        }
        if !line.strikes.is_empty() {
            let (r, g, b) = PRINT_BODY.f64_components();
            CGContext::set_rgb_stroke_color(Some(ctx), r, g, b, 1.0);
            CGContext::set_line_width(Some(ctx), 0.6);
            let strike_y = y + line.ascent * 0.32;
            for (x1, x2) in &line.strikes {
                CGContext::move_to_point(Some(ctx), x + x1, strike_y);
                CGContext::add_line_to_point(Some(ctx), x + x2, strike_y);
                CGContext::stroke_path(Some(ctx));
            }
        }
    }
}

pub(crate) fn body_spec(size: f64, line_height: f64, color: Rgb) -> TextSpec {
    TextSpec {
        role: FontRole::Body,
        size,
        line_height,
        color,
    }
}

pub(crate) fn ui_spec(weight: FontRole, size: f64, line_height: f64, color: Rgb) -> TextSpec {
    TextSpec {
        role: weight,
        size,
        line_height,
        color,
    }
}

pub(crate) fn mono_spec(size: f64, line_height: f64, color: Rgb) -> TextSpec {
    TextSpec {
        role: FontRole::Mono,
        size,
        line_height,
        color,
    }
}
