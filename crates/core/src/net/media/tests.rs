use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

use super::*;

const TARGET: &str = "https://video.example.com/movie.mp4";

fn absent(_key: &str) -> Result<String, std::env::VarError> {
    Err(std::env::VarError::NotPresent)
}

fn addresses(values: &[&str]) -> Vec<SocketAddr> {
    values.iter().map(|value| value.parse().unwrap()).collect()
}

#[test]
fn environment_proxy_and_bypass_are_selected_per_target() {
    let read = |key: &str| match key {
        "HTTPS_PROXY" => Ok("http://127.0.0.1:8090".to_owned()),
        "HTTP_PROXY" => Ok("http://127.0.0.1:8080".to_owned()),
        "NO_PROXY" => Ok("example.net,.other.example,192.168.0.0/16".to_owned()),
        _ => absent(key),
    };
    let routed = environment_route(&Url::parse(TARGET).unwrap(), read).unwrap();
    assert!(matches!(routed, Some(Route::Proxy(_))));
    let bypass = Url::parse("https://video.example.net/movie.mp4").unwrap();
    assert!(matches!(
        environment_route(&bypass, read),
        Ok(Some(Route::Direct))
    ));
    let unsafe_suffix = Url::parse("https://notexample.net/movie.mp4").unwrap();
    assert!(matches!(
        environment_route(&unsafe_suffix, read),
        Ok(Some(Route::Proxy(_)))
    ));
    let unknown = |key: &str| match key {
        "HTTPS_PROXY" => Ok("socks5://127.0.0.1:1080".to_owned()),
        "HTTP_PROXY" => Ok("http://127.0.0.1:8080".to_owned()),
        _ => absent(key),
    };
    assert!(environment_route(&Url::parse(TARGET).unwrap(), unknown).is_err());
    let no_port_match = Url::parse(TARGET).unwrap();
    assert!(!bypasses(&no_port_match, ["video.example.com:80"].into_iter(), true).unwrap());
    assert!(bypasses(&no_port_match, ["*,unsupported"].into_iter(), true).is_err());
}

#[cfg(target_os = "windows")]
#[test]
fn windows_static_proxy_uses_https_entry_and_respects_system_exceptions() {
    let target = Url::parse(TARGET).unwrap();
    let proxy = "http=socks5://127.0.0.1:1080;https=127.0.0.1:8090";
    assert!(matches!(
        windows::static_route(&target, proxy, "*.example.net"),
        Ok(Route::Proxy(_))
    ));
    assert!(matches!(
        windows::static_route(&target, proxy, "*.example.com;<local>"),
        Ok(Route::Direct)
    ));
    assert!(windows::static_route(&target, "http=127.0.0.1:8090", "").is_err());
    assert!(windows::static_route(&target, proxy, "<-loopback>").is_err());
}

#[test]
fn mac_static_proxy_rejects_unresolved_dynamic_rules_and_honors_the_exception_list() {
    let target = Url::parse(TARGET).unwrap();
    let proxy = "<dictionary> {
 HTTPSEnable : 1
 HTTPSProxy : localhost
 HTTPSPort : 8090
 }";
    assert!(matches!(macos::route(&target, proxy), Ok(Route::Proxy(_))));
    let exceptions = proxy.replace(
        " HTTPSPort : 8090",
        " HTTPSPort : 8090
 ExceptionsList : <array> {
 0 : *.example.com
 }",
    );
    assert!(matches!(
        macos::route(&target, &exceptions),
        Ok(Route::Direct)
    ));
    let auto = proxy.replace(
        " HTTPSPort : 8090",
        " HTTPSPort : 8090
 ProxyAutoDiscoveryEnable : 1",
    );
    assert!(macos::route(&target, &auto).is_err());
}

#[test]
fn benchmark_dns_is_never_direct_and_private_answers_are_never_allowed() {
    for resolver in [
        addresses(&["198.18.0.113:443"]),
        addresses(&["[2001:2::70]:443"]),
        addresses(&["[::ffff:198.19.1.2]:443"]),
    ] {
        let dns = |_: &str| Ok(resolver.clone());
        assert!(matches!(
            media_hop(
                &ProxyConfig::direct(),
                TARGET,
                absent,
                |_| panic!("no system lookup"),
                &dns
            ),
            Err(RemoteMediaHopError::Target)
        ));
        let config = ProxyConfig::from_settings("manual", "http://127.0.0.1:8090");
        assert!(
            media_hop(
                &config,
                TARGET,
                absent,
                |_| panic!("no system lookup"),
                &dns
            )
            .is_ok()
        );
    }
    let config = ProxyConfig::from_settings("manual", "http://127.0.0.1:8090");
    let mixed_dns = |_: &str| Ok(addresses(&["198.18.0.113:443", "10.0.0.8:443"]));
    assert!(matches!(
        media_hop(
            &config,
            TARGET,
            absent,
            |_| panic!("no system lookup"),
            &mixed_dns
        ),
        Err(RemoteMediaHopError::Target)
    ));
    assert!(matches!(
        media_hop(
            &ProxyConfig::default(),
            TARGET,
            absent,
            |_| Err(()),
            &|_| panic!("no DNS")
        ),
        Err(RemoteMediaHopError::NetworkRoute)
    ));
    for raw in [
        "",
        "socks5://127.0.0.1:1080",
        "http://name:secret@proxy.example.com",
        "http://[::1]:8080",
    ] {
        let config = ProxyConfig::from_settings("manual", raw);
        assert!(matches!(
            media_hop(
                &config,
                TARGET,
                absent,
                |_| panic!("no system lookup"),
                &|_| panic!("no DNS")
            ),
            Err(RemoteMediaHopError::NetworkRoute)
        ));
    }
}

#[test]
fn configured_proxy_connect_uses_original_domain_and_sends_no_credentials() {
    let proxy = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let config =
        ProxyConfig::from_settings("manual", &format!("http://{}", proxy.local_addr().unwrap()));
    proxy.set_nonblocking(true).unwrap();
    let request = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        let (mut stream, _) = loop {
            match proxy.accept() {
                Ok(stream) => break stream,
                Err(err)
                    if err.kind() == std::io::ErrorKind::WouldBlock
                        && Instant::now() < deadline =>
                {
                    std::thread::sleep(Duration::from_millis(10));
                }
                other => panic!("mock proxy received no tunnel: {other:?}"),
            }
        };
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut headers = String::new();
        let mut reader = BufReader::new(&mut stream);
        loop {
            let mut line = String::new();
            let count = reader.read_line(&mut line).unwrap();
            if count == 0 || line.trim().is_empty() {
                break;
            }
            headers.push_str(&line);
        }
        stream.write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
        headers
    });
    let dns = |netloc: &str| {
        assert_eq!(netloc, "video.example.com:443");
        Ok(addresses(&["198.18.0.113:443", "[2001:2::70]:443"]))
    };
    let agent = media_hop(
        &config,
        TARGET,
        absent,
        |_| panic!("no system lookup"),
        &dns,
    )
    .unwrap();
    assert!(agent.get(TARGET).set("Range", "bytes=0-9").call().is_err());
    let request = request.join().unwrap().to_ascii_lowercase();
    assert!(request.starts_with("connect video.example.com:443 http/1.1"));
    assert!(request.contains("host: video.example.com:443"));
    for header in ["authorization:", "cookie:", "referer:", "range:"] {
        assert!(!request.contains(header), "{request}");
    }
}

#[test]
fn invalid_media_targets_and_https_downgrades_are_rejected() {
    use super::super::{is_public_media_url, resolve_public_media_redirect};
    for target in [
        "https://198.18.0.113/movie.mp4",
        "https://[2001:2::70]/movie.mp4",
        "https://[2001:db8::1]/movie.mp4",
        "https://127.1/movie.mp4",
        "https://010.0.0.1/movie.mp4",
        "https://169.254.169.254/movie.mp4",
        "https://video.example.com:0443/movie.mp4",
        "https://video.example.com:25/movie.mp4",
        "https://video.internal/movie.mp4",
        "https://printer/movie.mp4",
        "https://printer.home.arpa/movie.mp4",
        "https:///video.example.com/movie.mp4",
        "https://@video.example.com/movie.mp4",
        "https://user:secret@video.example.com/movie.mp4",
        "https://video%2eexample.com/movie.mp4",
        "https://video.example.com./movie.mp4",
    ] {
        assert!(!is_public_media_url(target), "{target}");
    }
    for location in [
        "http://video.example.com/movie.mp4",
        "///video.example.com/movie.mp4",
        "//127.0.0.1/file",
        "//[2001:2::70]/file",
        "//video.example.com:444/file",
        " https://video.example.com/movie.mp4 ",
    ] {
        assert!(
            resolve_public_media_redirect(TARGET, location).is_none(),
            "{location}"
        );
    }
    assert_eq!(
        resolve_public_media_redirect(TARGET, "/next.mp4").as_deref(),
        Some("https://video.example.com/next.mp4")
    );
}
