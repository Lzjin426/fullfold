use url::Url;

use super::{Route, bypasses, proxy_route};

#[cfg(target_os = "macos")]
pub(super) fn platform_route(target: &Url) -> Result<Route, ()> {
    let output = crate::util::child_command("scutil")
        .arg("--proxy")
        .output()
        .map_err(|_| ())?;
    if !output.status.success() {
        return Err(());
    }
    route(target, std::str::from_utf8(&output.stdout).map_err(|_| ())?)
}

pub(super) fn route(target: &Url, settings: &str) -> Result<Route, ()> {
    let map = super::super::parse_scutil_map(settings);
    let enabled = |key: &str| match map.get(key).map(String::as_str) {
        None | Some("0") => Ok(false),
        Some("1") => Ok(true),
        _ => Err(()),
    };
    if !settings.trim().starts_with("<dictionary>")
        || enabled("ProxyAutoConfigEnable")?
        || enabled("ProxyAutoDiscoveryEnable")?
        || map.contains_key("ProxyAutoConfigURLString")
        || map.contains_key("__SCOPED__")
        || map.contains_key("__SUPPLEMENTAL__")
    {
        return Err(());
    }
    let http = enabled("HTTPEnable")?;
    let https = enabled("HTTPSEnable")?;
    let socks = enabled("SOCKSEnable")?;
    if !http && !https && !socks {
        return Ok(Route::Direct);
    }
    if let Some(value) = map.get("ExceptionsList") {
        if value != "<array> {" {
            return Err(());
        }
        let mut lines = settings.lines().map(str::trim);
        let start = lines.find(|line| {
            line.split_once(':')
                .is_some_and(|(k, _)| k.trim() == "ExceptionsList")
        });
        if start.is_none() {
            return Err(());
        }
        let mut exceptions = Vec::new();
        loop {
            let line = lines.next().ok_or(())?;
            if line == "}" {
                break;
            }
            let (index, rule) = line.split_once(':').ok_or(())?;
            index.trim().parse::<usize>().map_err(|_| ())?;
            exceptions.push(rule.trim());
        }
        if bypasses(target, exceptions.into_iter(), false)? {
            return Ok(Route::Direct);
        }
    }
    if !https || target.scheme() != "https" {
        return Err(());
    }
    let host = map.get("HTTPSProxy").ok_or(())?;
    let port: u16 = map.get("HTTPSPort").ok_or(())?.parse().map_err(|_| ())?;
    proxy_route(&format!("http://{host}:{port}"), target)
}
