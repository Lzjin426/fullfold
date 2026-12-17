//! 正文点播的单跳选路。代理地址只来自应用、环境或平台配置。

use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use url::{Host, Url};

use super::{ProxyConfig, ProxyMode, is_public_ip_addr};

/// 正文点播准备单跳传输时的拒绝原因。
#[derive(Debug)]
pub enum RemoteMediaHopError {
    /// 未确认可用路由，或当前配置超出匿名 HTTPS 隧道的支持范围。
    NetworkRoute,
    /// 目标的 URL 或解析结果未通过安全验证。
    Target,
}

enum Route {
    Direct,
    Proxy(TrustedHttpProxy),
}

struct TrustedHttpProxy {
    config: ureq::Proxy,
    endpoint: String,
}

/// 按进程配置准备单跳匿名传输，不自动跟随跳转。
pub fn remote_media_hop_agent(raw: &str) -> Result<ureq::Agent, RemoteMediaHopError> {
    media_hop(
        &super::proxy_config(),
        raw,
        |key| std::env::var(key),
        platform_route,
        &|netloc| Ok(netloc.to_socket_addrs()?.collect()),
    )
}

fn media_hop(
    config: &ProxyConfig,
    raw: &str,
    env: impl Fn(&str) -> Result<String, std::env::VarError>,
    platform: impl FnOnce(&Url) -> Result<Route, ()>,
    resolve: &dyn Fn(&str) -> std::io::Result<Vec<SocketAddr>>,
) -> Result<ureq::Agent, RemoteMediaHopError> {
    use RemoteMediaHopError::{NetworkRoute, Target};

    let target = super::parse_media_url(raw).ok_or(Target)?;
    let route = match config.mode {
        ProxyMode::Direct => Route::Direct,
        ProxyMode::Manual => {
            proxy_route(config.manual_url.trim(), &target).map_err(|()| NetworkRoute)?
        }
        ProxyMode::System => match environment_route(&target, env).map_err(|()| NetworkRoute)? {
            Some(route) => route,
            None => platform(&target).map_err(|()| NetworkRoute)?,
        },
    };
    let host = target.host_str().ok_or(Target)?;
    let port = target.port_or_known_default().ok_or(Target)?;
    let netloc = format!("{host}:{port}");
    let addrs = resolve(&netloc).map_err(|_| Target)?;
    let builder = ureq::AgentBuilder::new()
        .try_proxy_from_env(false)
        .timeout_connect(super::CONNECT_TIMEOUT)
        .timeout_read(super::READ_TIMEOUT)
        .timeout_write(super::READ_TIMEOUT)
        .redirects(0);

    match route {
        Route::Direct => {
            if addrs.iter().any(|addr| addr.port() != port) {
                return Err(Target);
            }
            let addrs = super::filter_public_socket_addrs(addrs).map_err(|_| Target)?;
            Ok(builder
                .resolver(move |requested: &str| {
                    if requested != netloc {
                        return Err(std::io::ErrorKind::PermissionDenied.into());
                    }
                    Ok(addrs.clone())
                })
                .build())
        }
        Route::Proxy(TrustedHttpProxy { config, endpoint }) => {
            // 本机解析只用于发现实际内网/特殊地址；已知基准测试代用地址不作拨号依据。
            // CONNECT 发送原域名，受信代理负责解析与实际出站，客户端按原域名验证 TLS。
            if addrs.is_empty()
                || addrs.iter().any(|addr| {
                    !is_public_ip_addr(addr.ip()) && !super::is_benchmark_addr(addr.ip())
                })
            {
                return Err(Target);
            }
            Ok(builder
                .resolver(move |requested: &str| {
                    if requested != endpoint {
                        return Err(std::io::ErrorKind::PermissionDenied.into());
                    }
                    Ok(requested.to_socket_addrs()?.collect())
                })
                .proxy(config)
                .build())
        }
    }
}

fn proxy_route(raw: &str, target: &Url) -> Result<Route, ()> {
    // 当前支持匿名 HTTP CONNECT。含凭据的地址在建立连接前拒绝。
    if target.scheme() != "https"
        || !matches!(target.host(), Some(Host::Domain(_)))
        || raw.is_empty()
        || raw.contains(['@', '\\', '%'])
        || raw.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(());
    }
    let normalized = if raw.contains("://") {
        raw.to_owned()
    } else {
        format!("http://{raw}")
    };
    let proxy = Url::parse(&normalized).map_err(|_| ())?;
    if proxy.scheme() != "http"
        || proxy.path() != "/"
        || proxy.query().is_some()
        || proxy.fragment().is_some()
        || proxy.port() == Some(0)
    {
        return Err(());
    }
    let host = proxy.host_str().ok_or(())?;
    // ureq 2.12 的代理地址解析器不支持 IPv6 authority。
    if host.contains(':') || !raw.is_ascii() {
        return Err(());
    }
    let port = proxy.port_or_known_default().ok_or(())?;
    let authority = normalized
        .split_once("://")
        .ok_or(())?
        .1
        .trim_end_matches('/');
    if !authority.eq_ignore_ascii_case(host)
        && !authority.eq_ignore_ascii_case(&format!("{host}:{port}"))
    {
        return Err(());
    }
    let endpoint = format!("{host}:{port}");
    let config = ureq::Proxy::new(format!("http://{endpoint}")).map_err(|_| ())?;
    Ok(Route::Proxy(TrustedHttpProxy { config, endpoint }))
}

fn environment_route(
    target: &Url,
    read: impl Fn(&str) -> Result<String, std::env::VarError>,
) -> Result<Option<Route>, ()> {
    let value = |keys: &[&str]| {
        for key in keys {
            match read(key) {
                Ok(raw) if !raw.trim().is_empty() => return Ok(Some(raw.trim().to_owned())),
                Ok(_) | Err(std::env::VarError::NotPresent) => {}
                Err(std::env::VarError::NotUnicode(_)) => return Err(()),
            }
        }
        Ok(None)
    };
    let https = value(&["HTTPS_PROXY", "https_proxy"])?;
    let http = value(&["HTTP_PROXY", "http_proxy"])?;
    let all = value(&["ALL_PROXY", "all_proxy"])?;
    let selected = match target.scheme() {
        "https" => https.as_deref().or(http.as_deref()).or(all.as_deref()),
        _ => http.as_deref().or(all.as_deref()),
    };
    let Some(proxy) = selected else {
        // 已有环境代理但当前协议未明确配置，不能由缺省值改走直连。
        return if https.is_some() || http.is_some() || all.is_some() {
            Err(())
        } else {
            Ok(None)
        };
    };
    if let Some(exceptions) = value(&["NO_PROXY", "no_proxy"])?
        && bypasses(target, exceptions.split(','), true)?
    {
        return Ok(Some(Route::Direct));
    }
    proxy_route(proxy, target).map(Some)
}

// curl/NO_PROXY 的域名项匹配本域及子域。系统列表的裸域名只匹配本域，
// 子域需要明确的通配符。CIDR 与 IP 项只比对 URL 中的字面量。
fn bypasses<'a>(
    target: &Url,
    rules: impl Iterator<Item = &'a str>,
    env_suffix: bool,
) -> Result<bool, ()> {
    let host = target.host_str().ok_or(())?;
    let ip = host.trim_matches(['[', ']']).parse::<IpAddr>().ok();
    let rules: Vec<_> = rules
        .map(str::trim)
        .filter(|rule| !rule.is_empty())
        .collect();
    if rules == ["*"] {
        return Ok(true);
    }
    let mut matched = false;
    for rule in rules {
        if !env_suffix && rule.eq_ignore_ascii_case("<local>") {
            continue; // 公网媒体 URL 已拒绝单标签主机。
        }
        if let Some((network, prefix)) = rule.split_once('/') {
            let network: IpAddr = network.parse().map_err(|_| ())?;
            let prefix: u32 = prefix.parse().map_err(|_| ())?;
            matched |= match network {
                IpAddr::V4(network) if prefix <= 32 => {
                    matches!(ip, Some(IpAddr::V4(ip)) if (u32::from(ip) ^ u32::from(network)).leading_zeros() >= prefix)
                }
                IpAddr::V6(network) if prefix <= 128 => {
                    matches!(ip, Some(IpAddr::V6(ip)) if (u128::from(ip) ^ u128::from(network)).leading_zeros() >= prefix)
                }
                _ => return Err(()),
            };
            continue;
        }
        let (rule, port) = bypass_authority(rule)?;
        let applies = port.is_none_or(|port| target.port_or_known_default() == Some(port));
        if let Ok(rule_ip) = rule.parse::<IpAddr>() {
            matched |= applies && ip == Some(rule_ip);
            continue;
        }
        let wildcard = rule.starts_with("*.");
        let rule = rule
            .strip_prefix("*.")
            .or_else(|| rule.strip_prefix('.'))
            .unwrap_or(rule);
        let rule = rule.strip_suffix('.').unwrap_or(rule);
        if rule.split('.').any(|label| {
            label.is_empty()
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        }) {
            return Err(());
        }
        let rule = rule.to_ascii_lowercase();
        matched |= applies
            && ip.is_none()
            && ((!wildcard && host == rule)
                || ((env_suffix || wildcard)
                    && host.strip_suffix(&rule).is_some_and(|p| p.ends_with('.'))));
    }
    Ok(matched)
}

fn bypass_authority(rule: &str) -> Result<(&str, Option<u16>), ()> {
    let port = |value: &str| {
        value
            .parse::<u16>()
            .ok()
            .filter(|port| *port != 0)
            .ok_or(())
    };
    if let Some(literal) = rule.strip_prefix('[') {
        let (address, tail) = literal.split_once(']').ok_or(())?;
        address.parse::<std::net::Ipv6Addr>().map_err(|_| ())?;
        let port = if tail.is_empty() {
            None
        } else {
            Some(port(tail.strip_prefix(':').ok_or(())?)?)
        };
        return Ok((address, port));
    }
    if rule.parse::<IpAddr>().is_ok() {
        return Ok((rule, None));
    }
    match rule.rsplit_once(':') {
        Some((host, value)) => Ok((host, Some(port(value)?))),
        None => Ok((rule, None)),
    }
}

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
use windows::platform_route;

#[cfg(any(test, target_os = "macos"))]
mod macos;
#[cfg(target_os = "macos")]
use macos::platform_route;

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn platform_route(_target: &Url) -> Result<Route, ()> {
    Err(())
}

#[cfg(test)]
mod tests;
