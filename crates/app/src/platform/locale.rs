//! 系统 / 浏览器界面语言探测（跨端收口在平台层，`ui/` 不出现平台分支）。
//!
//! 返回 BCP-47 风格 locale（如 `zh-CN`、`en-US`）；探测失败返回 `None`，
//! 由 `fullfold_core::config::language::resolve` 回退简体中文。

/// 探测当前系统 / 浏览器首选 locale。
#[cfg(target_family = "wasm")]
pub(crate) fn detect_locale() -> Option<String> {
    web_sys::window()
        .and_then(|w| w.navigator().language())
        .filter(|s| !s.trim().is_empty())
}

/// 探测当前系统首选 locale。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn detect_locale() -> Option<String> {
    if let Some(loc) = env_locale() {
        return Some(loc);
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(loc) = windows_ui_locale() {
            return Some(loc);
        }
    }
    None
}

#[cfg(not(target_family = "wasm"))]
fn env_locale() -> Option<String> {
    for key in ["LC_ALL", "LC_MESSAGES", "LANG", "LANGUAGE"] {
        if let Ok(value) = std::env::var(key) {
            let first = value.split([':', '.', '@']).next().unwrap_or("").trim();
            if !first.is_empty() && !first.eq_ignore_ascii_case("c") && !first.eq_ignore_ascii_case("posix") {
                return Some(first.replace('_', "-"));
            }
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn windows_ui_locale() -> Option<String> {
    use windows::Win32::Globalization::GetUserDefaultLocaleName;
    // Windows 文档保证 LOCALE_NAME_MAX_LENGTH = 85。
    let mut buf = [0u16; 85];
    let len = unsafe { GetUserDefaultLocaleName(&mut buf) };
    if len <= 1 {
        return None;
    }
    let end = (len as usize - 1).min(buf.len());
    let name = String::from_utf16_lossy(&buf[..end]);
    (!name.trim().is_empty()).then_some(name)
}
