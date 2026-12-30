//! devtools 外链拦截与最近点击目标记录。

/// 最近一次真实链接点击目标（仅 devtools），供徽章链接回归脚本读取。
static LAST_OPENED_URL: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// 记录链接点击；`FULLFOLD_DEVTOOLS_INTERCEPT_URLS=1` 时拦截外链弹起。
pub(crate) fn intercept_open_url(url: &str) -> bool {
    if let Ok(mut slot) = LAST_OPENED_URL.lock() { *slot = Some(url.to_string()); }
    std::env::var("FULLFOLD_DEVTOOLS_INTERCEPT_URLS").ok().is_some_and(|v| super::truthy(&v))
}

pub(crate) fn last_opened_url() -> Option<String> {
    LAST_OPENED_URL.lock().ok().and_then(|slot| slot.clone())
}
