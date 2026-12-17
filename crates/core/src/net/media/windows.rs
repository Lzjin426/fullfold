use std::ffi::c_void;

use url::Url;

use super::{Route, bypasses, proxy_route};

#[repr(C)]
#[derive(Default)]
struct ProxySettings {
    auto_detect: i32,
    pac_url: *mut u16,
    proxy: *mut u16,
    bypass: *mut u16,
}

#[link(name = "winhttp")]
unsafe extern "system" {
    fn WinHttpGetIEProxyConfigForCurrentUser(config: *mut ProxySettings) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GlobalFree(address: *mut c_void) -> *mut c_void;
}

impl Drop for ProxySettings {
    fn drop(&mut self) {
        for address in [self.pac_url, self.proxy, self.bypass] {
            if !address.is_null() {
                // SAFETY: WinHTTP allocated these strings for the caller to release.
                unsafe { GlobalFree(address.cast()) };
            }
        }
    }
}

fn read_setting(address: *mut u16) -> Result<String, ()> {
    if address.is_null() {
        return Ok(String::new());
    }
    // SAFETY: Each non-null field points to a terminated UTF-16 string owned by ProxySettings.
    let data = unsafe {
        let mut len = 0;
        while *address.add(len) != 0 {
            len += 1;
        }
        std::slice::from_raw_parts(address, len)
    };
    String::from_utf16(data).map_err(|_| ())
}

pub(super) fn platform_route(target: &Url) -> Result<Route, ()> {
    let mut settings = ProxySettings::default();
    // SAFETY: The initialized repr(C) structure matches WINHTTP_CURRENT_USER_IE_PROXY_CONFIG.
    if unsafe { WinHttpGetIEProxyConfigForCurrentUser(&mut settings) } == 0
        || settings.auto_detect != 0
        || !read_setting(settings.pac_url)?.is_empty()
    {
        return Err(());
    }
    static_route(
        target,
        &read_setting(settings.proxy)?,
        &read_setting(settings.bypass)?,
    )
}

pub(super) fn static_route(target: &Url, proxies: &str, exceptions: &str) -> Result<Route, ()> {
    let proxies = proxies.trim();
    if proxies.is_empty() || bypasses(target, exceptions.split(';'), false)? {
        return Ok(Route::Direct);
    }
    if !proxies.contains('=') {
        return proxy_route(proxies, target);
    }
    let mut selected = None;
    for entry in proxies.split(';').filter(|entry| !entry.trim().is_empty()) {
        let (scheme, proxy) = entry.split_once('=').ok_or(())?;
        if scheme.trim().eq_ignore_ascii_case(target.scheme())
            && selected.replace(proxy.trim()).is_some()
        {
            return Err(());
        }
    }
    proxy_route(selected.ok_or(())?, target)
}
