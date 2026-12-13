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
            Event::InlineMath(math) | Event::DisplayMath(math) if !in_image => {
                out.push_str(&escape(&math));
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

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::null_mut;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn OpenClipboard(owner: *mut c_void) -> i32;
        fn EmptyClipboard() -> i32;
        fn CloseClipboard() -> i32;
        fn SetClipboardData(format: u32, mem: *mut c_void) -> *mut c_void;
        fn RegisterClipboardFormatW(name: *const u16) -> u32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalAlloc(flags: u32, bytes: usize) -> *mut c_void;
        fn GlobalLock(mem: *mut c_void) -> *mut c_void;
        fn GlobalUnlock(mem: *mut c_void) -> i32;
        fn GlobalFree(mem: *mut c_void) -> *mut c_void;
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
mod tests {
    use super::slugify;

    #[test]
    fn slugify_defends_windows_reserved_names() {
        // Windows 保留设备名不能作文件名
        assert_eq!(slugify("CON"), "CON_");
        assert_eq!(slugify("con"), "con_");
        assert_eq!(slugify("NUL"), "NUL_");
        assert_eq!(slugify("com1"), "com1_");
        assert_eq!(slugify("LPT9"), "LPT9_");
        // 扩展名里的点本来就变分隔符，slug 已不是保留名
        assert_eq!(slugify("AUX.txt"), "AUX-txt");
        // 正常名字不动
        assert_eq!(slugify("COM10"), "COM10");
        assert_eq!(slugify("console"), "console");
    }

    #[test]
    fn slugify_keeps_emoji_only_titles_usable() {
        assert_eq!(slugify("🙂🙂"), "article");
        assert_eq!(slugify("！！？"), "article");
        assert_eq!(slugify("-_-"), "article");
        assert_ne!(slugify("标题 🙂"), "article");
    }
}
