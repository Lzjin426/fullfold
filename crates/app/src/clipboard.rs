//! 阅读页「复制」：一次写两种剪贴板格式 —— text/plain（Markdown）与 text/html。
//!
//! Windows 的 gpui 平台层只支持 CF_UNICODETEXT，这里用原始 Win32 在同一把
//! 剪贴板所有权里同时写 CF_UNICODETEXT 与 "HTML Format"（CF_HTML）。
//! 非 Windows 平台返回 false，由调用方回退到纯文本写入。

use std::path::Path;

/// 同时写 text/plain 与 text/html；失败返回 false（调用方回退纯文本）。
pub fn write_text_and_html(plain: &str, html: &str) -> bool {
    #[cfg(windows)]
    {
        win::write(plain, html)
    }
    #[cfg(target_os = "macos")]
    {
        mac::write(plain, html)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (plain, html);
        false
    }
}

/// 把 Markdown 渲染成复制用的 HTML 片段：标题 + 来源行 + 正文。
/// `img_src` 负责把 Markdown 里的图片目标（相对路径或 URL）换成 HTML 里的 src。
pub fn render_html(
    title: &str,
    source_line: &str,
    markdown: &str,
    img_src: impl Fn(&str) -> String,
) -> String {
    use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

    let mut out = String::new();
    out.push_str("<h1>");
    out.push_str(&escape(title));
    out.push_str("</h1>");
    if !source_line.is_empty() {
        out.push_str("<p><small>");
        out.push_str(&escape(source_line));
        out.push_str("</small></p>");
    }

    let mut in_image = false;
    let mut in_table_head = false;
    let mut table_body_open = false;
    for event in Parser::new_ext(markdown, Options::all()) {
        match event {
            Event::Start(Tag::Paragraph) => out.push_str("<p>"),
            Event::End(TagEnd::Paragraph) => out.push_str("</p>"),
            Event::Start(Tag::Heading { level, .. }) => out.push_str(&format!("<{level}>")),
            Event::End(TagEnd::Heading(level)) => out.push_str(&format!("</{level}>")),
            Event::Start(Tag::BlockQuote(_)) => out.push_str("<blockquote>"),
            Event::End(TagEnd::BlockQuote(_)) => out.push_str("</blockquote>"),
            Event::Start(Tag::List(ordered)) => {
                out.push_str(if ordered.is_some() { "<ol>" } else { "<ul>" })
            }
            Event::End(TagEnd::List(ordered)) => {
                out.push_str(if ordered { "</ol>" } else { "</ul>" })
            }
            Event::Start(Tag::Item) => out.push_str("<li>"),
            Event::End(TagEnd::Item) => out.push_str("</li>"),
            Event::TaskListMarker(done) => {
                out.push_str(if done {
                    "<input type=\"checkbox\" disabled checked/>"
                } else {
                    "<input type=\"checkbox\" disabled/>"
                });
            }
            Event::Start(Tag::Table(_)) => {
                table_body_open = false;
                out.push_str("<table>");
            }
            Event::End(TagEnd::Table) => {
                if table_body_open {
                    out.push_str("</tbody>");
                    table_body_open = false;
                }
                out.push_str("</table>");
            }
            Event::Start(Tag::TableHead) => {
                in_table_head = true;
                out.push_str("<thead><tr>");
            }
            Event::End(TagEnd::TableHead) => {
                in_table_head = false;
                table_body_open = true;
                out.push_str("</tr></thead><tbody>");
            }
            Event::Start(Tag::TableRow) => out.push_str("<tr>"),
            Event::End(TagEnd::TableRow) => out.push_str("</tr>"),
            Event::Start(Tag::TableCell) => {
                out.push_str(if in_table_head { "<th>" } else { "<td>" });
            }
            Event::End(TagEnd::TableCell) => {
                out.push_str(if in_table_head { "</th>" } else { "</td>" });
            }
            Event::Start(Tag::Strong) => out.push_str("<strong>"),
            Event::End(TagEnd::Strong) => out.push_str("</strong>"),
            Event::Start(Tag::Emphasis) => out.push_str("<em>"),
            Event::End(TagEnd::Emphasis) => out.push_str("</em>"),
            Event::Start(Tag::Strikethrough) => out.push_str("<s>"),
            Event::End(TagEnd::Strikethrough) => out.push_str("</s>"),
            Event::Start(Tag::CodeBlock(_)) => out.push_str("<pre><code>"),
            Event::End(TagEnd::CodeBlock) => out.push_str("</code></pre>"),
            Event::Start(Tag::Link { dest_url, .. }) => {
                out.push_str(&format!("<a href=\"{}\">", escape(&dest_url)))
            }
            Event::End(TagEnd::Link) => out.push_str("</a>"),
            Event::Start(Tag::Image { dest_url, .. }) => {
                in_image = true;
                out.push_str(&format!("<img src=\"{}\"/>", escape(&img_src(&dest_url))));
            }
            Event::End(TagEnd::Image) => in_image = false,
            Event::Text(text) if !in_image => out.push_str(&escape(&text)),
            Event::Code(code) if !in_image => {
                out.push_str("<code>");
                out.push_str(&escape(&code));
                out.push_str("</code>");
            }
            Event::InlineMath(math) if !in_image => {
                out.push_str("<span class=\"math-inline\">$");
                out.push_str(&escape(&math));
                out.push_str("$</span>");
            }
            Event::DisplayMath(math) if !in_image => {
                out.push_str("<span class=\"math-display\">$$");
                out.push_str(&escape(&math));
                out.push_str("$$</span>");
            }
            Event::SoftBreak => out.push(' '),
            Event::HardBreak => out.push_str("<br/>"),
            Event::Rule => out.push_str("<hr/>"),
            Event::Html(_) | Event::InlineHtml(_) => {}
            _ => {}
        }
    }
    out
}

/// 本地绝对路径 → `file:///` URL（空格等做百分号编码，保留 `/` 与 `:`）。
pub fn file_url(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let text = raw.strip_prefix('/').unwrap_or(&raw);
    let mut url = String::from("file:///");
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b':' | b'-' | b'_' | b'.' | b'~'
            | b'%' => url.push(byte as char),
            _ => url.push_str(&format!("%{byte:02X}")),
        }
    }
    url
}

/// 标题 → 文件名 slug；保证非空、去非法字符、限长。
pub fn slugify(title: &str) -> String {
    let mut out = String::new();
    for ch in title.trim().chars() {
        if ch.is_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch);
        } else if ch.is_whitespace() || matches!(ch, '.' | ',' | '·' | ':' | '：' | '|' | '/') {
            if !out.is_empty() && !out.ends_with('-') {
                out.push('-');
            }
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    let mut out: String = out.chars().take(60).collect();
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() || out.chars().all(|c| c == '-' || c == '_') {
        // 纯 Emoji / 纯标点标题也要有可读文件名。
        return "article".to_string();
    }
    if is_windows_reserved(&out) {
        // Windows 保留设备名（CON/NUL/COM1…）不能作文件名。
        out.push('_');
    }
    out
}

/// Windows 保留设备名（大小写不敏感，带扩展名也算）。
fn is_windows_reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CLOCK$"
    ) || (stem.len() == 4
        && (stem.starts_with("COM") || stem.starts_with("LPT"))
        && stem.as_bytes()[3].is_ascii_digit()
        && stem.as_bytes()[3] != b'0')
}

fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

/// 读取当前剪贴板图片候选（仅 Windows；其他平台由应用层走 GPUI 剪贴板条目）。
///
/// 覆盖用户实际会遇到的格式：Explorer 复制图片文件（CF_HDROP，优先原文件）、
/// 注册格式 PNG / JFIF / GIF / WebP / TIFF、CF_DIBV5、CF_DIB 与仅提供 CF_BITMAP 的旧程序；
/// 字节候选的 `source_id` 在 Windows 上取剪贴板序列号，同一次复制内容在会话内稳定、
/// 新复制自动变化。调用方应在后台线程/异步任务中执行，避免阻塞 UI 线程。
#[cfg(windows)]
pub(crate) fn read_clipboard_image_candidate()
-> Option<(u64, crate::clipboard_image::ClipboardImageInput)> {
    win::read_image_candidate()
}

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::null_mut;
    use std::time::Duration;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn OpenClipboard(owner: *mut c_void) -> i32;
        fn EmptyClipboard() -> i32;
        fn CloseClipboard() -> i32;
        fn SetClipboardData(format: u32, mem: *mut c_void) -> *mut c_void;
        fn GetClipboardData(format: u32) -> *mut c_void;
        fn EnumClipboardFormats(format: u32) -> u32;
        fn CountClipboardFormats() -> i32;
        fn GetClipboardSequenceNumber() -> u32;
        fn RegisterClipboardFormatW(name: *const u16) -> u32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalAlloc(flags: u32, bytes: usize) -> *mut c_void;
        fn GlobalLock(mem: *mut c_void) -> *mut c_void;
        fn GlobalUnlock(mem: *mut c_void) -> i32;
        fn GlobalSize(mem: *mut c_void) -> usize;
        fn GlobalFree(mem: *mut c_void) -> *mut c_void;
    }

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn DragQueryFileW(hdrop: *mut c_void, file: u32, buf: *mut u16, cch: u32) -> u32;
    }

    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn GetDC(hwnd: *mut c_void) -> *mut c_void;
        fn ReleaseDC(hwnd: *mut c_void, hdc: *mut c_void) -> i32;
        fn CreateCompatibleDC(hdc: *mut c_void) -> *mut c_void;
        fn DeleteDC(hdc: *mut c_void) -> i32;
        fn GetObjectW(h: *mut c_void, c: i32, pv: *mut c_void) -> i32;
        fn GetDIBits(
            hdc: *mut c_void,
            hbm: *mut c_void,
            start: u32,
            lines: u32,
            bits: *mut c_void,
            bmi: *mut BitmapInfoHeader,
            usage: u32,
        ) -> i32;
    }

    const CF_BITMAP: u32 = 2;
    const CF_DIB: u32 = 8;
    const CF_HDROP: u32 = 15;
    const CF_DIBV5: u32 = 17;
    /// 同时存在两种 DIB 时优先 CF_DIBV5（保留 alpha），转换失败再回退 CF_DIB。
    pub(super) const DIB_FORMAT_PRIORITY: [u32; 2] = [CF_DIBV5, CF_DIB];
    const DIB_RGB_COLORS: u32 = 0;
    const MAX_CLIPBOARD_IMAGE_BYTES: usize = 512 * 1024 * 1024;

    #[repr(C)]
    struct BitmapInfoHeader {
        size: u32,
        width: i32,
        height: i32,
        planes: u16,
        bit_count: u16,
        compression: u32,
        size_image: u32,
        x_ppm: i32,
        y_ppm: i32,
        clr_used: u32,
        clr_important: u32,
    }

    #[repr(C)]
    struct Bitmap {
        bm_type: i32,
        bm_width: i32,
        bm_height: i32,
        bm_width_bytes: i32,
        bm_planes: u16,
        bm_bits_pixel: u16,
        bm_bits: *mut c_void,
    }

    struct ClipboardOpen;

    impl Drop for ClipboardOpen {
        fn drop(&mut self) {
            unsafe {
                CloseClipboard();
            }
        }
    }

    /// RAII：任意失败路径都会释放屏幕 DC（与 `GetDC(NULL)` 配对）。
    struct ScreenDc(*mut c_void);

    impl Drop for ScreenDc {
        fn drop(&mut self) {
            unsafe {
                ReleaseDC(null_mut(), self.0);
            }
        }
    }

    /// RAII：任意失败路径都会删除内存 DC，不在位图仍被选中时泄漏。
    struct MemDc(*mut c_void);

    impl Drop for MemDc {
        fn drop(&mut self) {
            unsafe {
                DeleteDC(self.0);
            }
        }
    }

    fn open_clipboard() -> Option<ClipboardOpen> {
        // 激活事件可能撞上系统剪贴板管理器/来源程序尚未释放剪贴板：短暂重试再放弃。
        for attempt in 0..8 {
            if unsafe { OpenClipboard(null_mut()) } != 0 {
                return Some(ClipboardOpen);
            }
            if attempt < 7 {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        None
    }

    fn enumerate_formats() -> Vec<u32> {
        let count = unsafe { CountClipboardFormats() };
        let mut formats = Vec::with_capacity(count.max(0) as usize);
        let mut format = 0u32;
        for _ in 0..count.max(0) {
            format = unsafe { EnumClipboardFormats(format) };
            if format == 0 {
                break;
            }
            formats.push(format);
        }
        formats
    }

    fn format_id(name: &str) -> u32 {
        let wide: Vec<u16> = std::ffi::OsStr::new(name)
            .encode_wide()
            .chain(Some(0))
            .collect();
        unsafe { RegisterClipboardFormatW(wide.as_ptr()) }
    }

    fn format_bytes(formats: &[u32], format: u32) -> Option<Vec<u8>> {
        if format == 0 || !formats.contains(&format) {
            return None;
        }
        let handle = unsafe { GetClipboardData(format) };
        if handle.is_null() {
            return None;
        }
        let size = unsafe { GlobalSize(handle) };
        if size == 0 || size > MAX_CLIPBOARD_IMAGE_BYTES {
            return None;
        }
        let ptr = unsafe { GlobalLock(handle) };
        if ptr.is_null() {
            return None;
        }
        let bytes = unsafe { std::slice::from_raw_parts(ptr as *const u8, size).to_vec() };
        unsafe {
            GlobalUnlock(handle);
        }
        Some(bytes)
    }

    /// CF_HDROP 路径列表：Explorer「复制图片文件」走这里；句柄仅在剪贴板打开期间有效，
    /// 因此立即取出路径，后续由后台按路径读原文件。
    unsafe fn hdrop_paths(handle: *mut c_void) -> Vec<std::path::PathBuf> {
        let count = unsafe { DragQueryFileW(handle, u32::MAX, null_mut(), 0) };
        let mut paths = Vec::with_capacity(count.min(64) as usize);
        for index in 0..count {
            let len = unsafe { DragQueryFileW(handle, index, null_mut(), 0) } as usize;
            if len == 0 {
                continue;
            }
            let mut buf = vec![0u16; len + 1];
            let got = unsafe {
                DragQueryFileW(handle, index, buf.as_mut_ptr(), (len + 1) as u32)
            } as usize;
            if got == 0 {
                continue;
            }
            buf.truncate(got);
            paths.push(std::path::PathBuf::from(String::from_utf16_lossy(&buf)));
        }
        paths
    }

    /// 按优先级尝试 DIB 剪贴板格式并转 BMP：CF_DIBV5 失败时继续回退 CF_DIB。
    pub(super) fn decode_dib_candidates(
        mut read_format: impl FnMut(u32) -> Option<Vec<u8>>,
    ) -> Option<Vec<u8>> {
        for format in DIB_FORMAT_PRIORITY {
            let Some(dib) = read_format(format) else {
                continue;
            };
            if let Some(bmp) = crate::clipboard_image::dib_to_bmp(&dib) {
                return Some(bmp);
            }
        }
        None
    }

    /// 仅提供 CF_BITMAP 的旧程序：借 GDI 读成 DIB，再转 BMP。
    ///
    /// Win32 契约要求 `GetDIBits` 调用时位图不得被任何 DC 选中：这里创建不选入位图的
    /// 兼容 DC，先查询头信息再取像素；所有 GDI 对象由 RAII 守卫在失败路径释放。
    pub(super) unsafe fn bitmap_to_dib(handle: *mut c_void) -> Option<Vec<u8>> {
        let mut bitmap: Bitmap = unsafe { std::mem::zeroed() };
        let got = unsafe {
            GetObjectW(
                handle,
                std::mem::size_of::<Bitmap>() as i32,
                &mut bitmap as *mut Bitmap as *mut c_void,
            )
        };
        if got == 0 || bitmap.bm_width <= 0 || bitmap.bm_height == 0 {
            return None;
        }
        let screen_dc = unsafe { GetDC(null_mut()) };
        if screen_dc.is_null() {
            return None;
        }
        let _screen = ScreenDc(screen_dc);
        let mem_dc = unsafe { CreateCompatibleDC(screen_dc) };
        if mem_dc.is_null() {
            return None;
        }
        let _mem = MemDc(mem_dc);

        let mut bmi = BitmapInfoHeader {
            size: std::mem::size_of::<BitmapInfoHeader>() as u32,
            width: bitmap.bm_width,
            height: bitmap.bm_height.unsigned_abs() as i32,
            planes: 1,
            bit_count: 32,
            compression: 0,
            size_image: 0,
            x_ppm: 0,
            y_ppm: 0,
            clr_used: 0,
            clr_important: 0,
        };
        // 阶段一：lpvBits 为空、cLines 为 0，让系统按位图补全 BITMAPINFOHEADER。
        let _header_lines = unsafe {
            GetDIBits(
                mem_dc,
                handle,
                0,
                0,
                null_mut(),
                &mut bmi,
                DIB_RGB_COLORS,
            )
        };
        if bmi.width <= 0
            || bmi.height == 0
            || bmi.planes != 1
            || bmi.bit_count == 0
            || bmi.bit_count > 32
        {
            return None;
        }
        let width = bmi.width as u64;
        let height = bmi.height.unsigned_abs() as u64;
        let stride = width
            .checked_mul(bmi.bit_count as u64)?
            .checked_add(31)?
            / 32
            * 4;
        let byte_len = usize::try_from(stride.checked_mul(height)?).ok()?;
        if byte_len == 0 || byte_len > MAX_CLIPBOARD_IMAGE_BYTES {
            return None;
        }
        bmi.size_image = u32::try_from(byte_len).ok()?;
        let mut pixels = vec![0u8; byte_len];
        // 阶段二：位图未被任何 DC 选中，直接读取像素。
        let lines = unsafe {
            GetDIBits(
                mem_dc,
                handle,
                0,
                bmi.height.unsigned_abs(),
                pixels.as_mut_ptr() as *mut c_void,
                &mut bmi,
                DIB_RGB_COLORS,
            )
        };
        if lines == 0 {
            return None;
        }
        bmi.size = std::mem::size_of::<BitmapInfoHeader>() as u32;
        let mut dib = Vec::with_capacity(40 + pixels.len());
        dib.extend_from_slice(&bmi.size.to_le_bytes());
        dib.extend_from_slice(&bmi.width.to_le_bytes());
        dib.extend_from_slice(&bmi.height.to_le_bytes());
        dib.extend_from_slice(&bmi.planes.to_le_bytes());
        dib.extend_from_slice(&bmi.bit_count.to_le_bytes());
        dib.extend_from_slice(&bmi.compression.to_le_bytes());
        dib.extend_from_slice(&bmi.size_image.to_le_bytes());
        dib.extend_from_slice(&bmi.x_ppm.to_le_bytes());
        dib.extend_from_slice(&bmi.y_ppm.to_le_bytes());
        dib.extend_from_slice(&bmi.clr_used.to_le_bytes());
        dib.extend_from_slice(&bmi.clr_important.to_le_bytes());
        dib.extend_from_slice(&pixels);
        Some(dib)
    }

    pub fn read_image_candidate()
    -> Option<(u64, crate::clipboard_image::ClipboardImageInput)> {
        let _clip = open_clipboard()?;
        let sequence = unsafe { GetClipboardSequenceNumber() } as u64;
        let formats = enumerate_formats();

        // 复制图片文件优先导入原文件，而不是剪贴板中可能附带的低清预览位图。
        if formats.contains(&CF_HDROP) {
            let handle = unsafe { GetClipboardData(CF_HDROP) };
            if !handle.is_null() {
                let paths = unsafe { hdrop_paths(handle) };
                if let Some(path) = crate::clipboard_image::pick_image_file(&paths) {
                    let source_id = crate::clipboard_image::source_id_file(&path);
                    return Some((source_id, crate::clipboard_image::ClipboardImageInput::File(path)));
                }
            }
        }

        let mut chosen: Option<Vec<u8>> = None;
        // 优先使用原始编码字节（无重编码损失，且 PNG/JPEG/GIF/WebP 自带完整头）。
        for name in ["PNG", "JFIF", "GIF", "image/webp", "image/tiff"] {
            let id = format_id(name);
            if let Some(bytes) = format_bytes(&formats, id)
                && !bytes.is_empty()
            {
                chosen = Some(bytes);
                break;
            }
        }
        if chosen.is_none() {
            chosen = decode_dib_candidates(|format| format_bytes(&formats, format));
        }
        if chosen.is_none() && formats.contains(&CF_BITMAP) {
            let handle = unsafe { GetClipboardData(CF_BITMAP) };
            if !handle.is_null()
                && let Some(dib) = unsafe { bitmap_to_dib(handle) }
                && let Some(bmp) = crate::clipboard_image::dib_to_bmp(&dib)
            {
                chosen = Some(bmp);
            }
        }
        let bytes = chosen?;
        let source_id = if sequence != 0 {
            sequence
        } else {
            crate::clipboard_image::source_id_bytes(&bytes)
        };
        Some((source_id, crate::clipboard_image::ClipboardImageInput::Bytes(bytes)))
    }

    const GMEM_MOVEABLE: u32 = 0x0002;
    const CF_UNICODETEXT: u32 = 13;

    fn set_bytes(format: u32, bytes: &[u8]) -> bool {
        unsafe {
            let handle = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
            if handle.is_null() {
                return false;
            }
            let src = GlobalLock(handle);
            if src.is_null() {
                GlobalFree(handle);
                return false;
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), src as *mut u8, bytes.len());
            GlobalUnlock(handle);
            if SetClipboardData(format, handle).is_null() {
                GlobalFree(handle);
                return false;
            }
        }
        true
    }

    /// CF_HTML 载荷：头部按规范写十进制字节偏移（10 位补齐，偏移长度恒定）。
    /// 正文由 `<!--StartFragment-->` / `<!--EndFragment-->` 注释界定，
    /// StartFragment 指向首个注释之后（含 charset 声明），EndFragment 指向第二个注释之前。
    fn html_payload(fragment: &str) -> Vec<u8> {
        let doc_open = "<html><body>";
        let frag_open = "<!--StartFragment-->";
        let meta = "<meta charset=\"utf-8\">";
        let frag_close = "<!--EndFragment-->";
        let doc_close = "</body></html>";
        let make_head = |start_html: usize,
                         end_html: usize,
                         start_fragment: usize,
                         end_fragment: usize| {
            format!(
                "Version:0.9\r\nStartHTML:{start_html:010}\r\nEndHTML:{end_html:010}\r\nStartFragment:{start_fragment:010}\r\nEndFragment:{end_fragment:010}\r\n"
            )
        };
        let probe = make_head(0, 0, 0, 0);
        let start_html = probe.len();
        let start_fragment = start_html + doc_open.len() + frag_open.len();
        let end_fragment = start_fragment + meta.len() + fragment.len();
        let end_html = end_fragment + frag_close.len() + doc_close.len();
        let head = make_head(start_html, end_html, start_fragment, end_fragment);
        debug_assert_eq!(head.len(), start_html);
        let mut out = Vec::with_capacity(end_html);
        out.extend_from_slice(head.as_bytes());
        out.extend_from_slice(doc_open.as_bytes());
        out.extend_from_slice(frag_open.as_bytes());
        out.extend_from_slice(meta.as_bytes());
        out.extend_from_slice(fragment.as_bytes());
        out.extend_from_slice(frag_close.as_bytes());
        out.extend_from_slice(doc_close.as_bytes());
        out
    }

    pub fn write(plain: &str, html: &str) -> bool {
        unsafe {
            if OpenClipboard(null_mut()) == 0 {
                return false;
            }
            let mut ok = false;
            if EmptyClipboard() != 0 {
                let text = plain.replace('\0', " ").replace("\r\n", "\n");
                let wide: Vec<u16> = text
                    .replace('\n', "\r\n")
                    .encode_utf16()
                    .chain(Some(0))
                    .collect();
                let mut utf16 = Vec::with_capacity(wide.len() * 2);
                for unit in &wide {
                    utf16.extend_from_slice(&unit.to_le_bytes());
                }
                let name: Vec<u16> = std::ffi::OsStr::new("HTML Format")
                    .encode_wide()
                    .chain(Some(0))
                    .collect();
                let html_format = RegisterClipboardFormatW(name.as_ptr());
                let mut all_ok = set_bytes(CF_UNICODETEXT, &utf16);
                if html_format != 0 {
                    all_ok = set_bytes(html_format, &html_payload(html)) && all_ok;
                }
                ok = all_ok;
            }
            CloseClipboard();
            ok
        }
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use std::fs;

    use crate::platform::process;

    pub fn write(plain: &str, html: &str) -> bool {
        let dir = std::env::temp_dir().join(format!("fullfold-cb-{}", std::process::id()));
        if fs::create_dir_all(&dir).is_err() {
            return false;
        }
        let plain_path = dir.join("plain.txt");
        let html_path = dir.join("rich.html");
        let full_html = format!("<!doctype html><html><head><meta charset=\"utf-8\"></head><body>{html}</body></html>");
        let ok = fs::write(&plain_path, plain.as_bytes()).is_ok()
            && fs::write(&html_path, full_html.as_bytes()).is_ok()
            && process::new_command("osascript")
                .args([
                    "-l",
                    "JavaScript",
                    "-e",
                    r#"
ObjC.import('AppKit');
ObjC.import('Foundation');
var env = $.NSProcessInfo.processInfo.environment;
var plainPath = ObjC.unwrap(env.objectForKey('FULLFOLD_CB_PLAIN'));
var htmlPath = ObjC.unwrap(env.objectForKey('FULLFOLD_CB_HTML'));
var plainStr = $.NSString.stringWithContentsOfFileEncodingError(plainPath, $.NSUTF8StringEncoding, null);
var htmlData = $.NSData.dataWithContentsOfFile(htmlPath);
var pb = $.NSPasteboard.generalPasteboard;
pb.clearContents;
pb.declareTypesOwner(['public.html', 'public.utf8-plain-text'], null);
if (htmlData) pb.setDataForType(htmlData, 'public.html');
if (plainStr) pb.setStringForType(plainStr, 'public.utf8-plain-text');
"#,
                ])
                .env("FULLFOLD_CB_PLAIN", &plain_path)
                .env("FULLFOLD_CB_HTML", &html_path)
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
        let _ = fs::remove_dir_all(&dir);
        ok
    }
}

#[cfg(test)]
#[path = "../tests/unit/clipboard_tests.rs"]
mod tests;
