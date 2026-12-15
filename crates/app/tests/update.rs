//! Update behavior and network contract tests.

use fullfold_app::update::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[test]
fn version_parsing_and_ordering() {
    assert!(Version::parse("v0.2.0").unwrap() > Version::parse("0.1.0").unwrap());
    assert!(Version::parse("1.10.0").unwrap() > Version::parse("1.9.9").unwrap());
    assert_eq!(Version::parse("0.2").unwrap(), Version::parse("v0.2.0").unwrap());
    assert_eq!(Version::parse("0.1.0+build7").unwrap(), Version::parse("0.1.0").unwrap());
    assert_eq!(Version::parse("v1.2.3").unwrap().to_string(), "1.2.3");
    // 多段数字版本：按段比较，末尾 0 不改变大小关系。
    assert!(Version::parse("1.2.3.4").unwrap() > Version::parse("1.2.3").unwrap());
    assert_eq!(
        Version::parse("1.2.3.0")
            .unwrap()
            .cmp(&Version::parse("1.2.3").unwrap()),
        std::cmp::Ordering::Equal
    );
    assert_eq!(
        Version::parse("1.2.3.4").unwrap().to_string(),
        "1.2.3.4"
    );
}

#[test]
fn version_prerelease_follows_semver_order() {
    let order = [
        "0.2.0-alpha.1",
        "0.2.0-rc.1",
        "0.2.0-rc.2",
        "0.2.0",
    ];
    for pair in order.windows(2) {
        let low = Version::parse(pair[0]).unwrap();
        let high = Version::parse(pair[1]).unwrap();
        assert!(low < high, "{} 应低于 {}", pair[0], pair[1]);
    }
    // 数字标识低于字母标识，数字间按数值比较。
    assert!(Version::parse("1.0.0-2").unwrap() < Version::parse("1.0.0-alpha").unwrap());
    assert!(Version::parse("1.0.0-9").unwrap() < Version::parse("1.0.0-10").unwrap());
    assert!(Version::parse("1.0.0").unwrap() > Version::parse("1.0.0-beta").unwrap());
}

#[test]
fn version_parsing_rejects_malformed_tags() {
    for bad in [
        "main", "v", "1abc.2.3", "1.2.3foo", "1.2.3.bad", "1..2", "", "1.2.",
        "1.2.3-", "1.2.3-alpha..1", "1.2.3-alpha_1", "1.2.3+", "1.2.3-beta+",
        "1.2.3-01",
    ] {
        assert!(Version::parse(bad).is_none(), "应拒绝非法版本号：{bad:?}");
    }
    // 连字符标识与合法预发布仍被接受。
    assert!(Version::parse("1.2.3-rc-1").is_some());
    assert!(Version::parse("1.2.3-0.3.7").is_some());
}

#[test]
fn update_urls_require_https_except_loopback() {
    assert!(validate_url("https://api.github.com/repos/Lzjin426/fullfold/releases/latest").is_ok());
    assert!(validate_url("https://example.com/path?q=1").is_ok());
    assert!(validate_url("http://127.0.0.1:47832/latest").is_ok());
    assert!(validate_url("http://localhost:47832/latest").is_ok());
    assert!(validate_url("http://[::1]:47832/latest").is_ok());
    for bad in [
        "http://example.com/latest",
        "http://127.0.0.2/latest",
        "ftp://example.com/latest",
        "file:///C:/x.zip",
        "api.github.com/latest",
        "http://localhost.evil.com/latest",
    ] {
        assert!(validate_url(bad).is_err(), "应拒绝更新地址：{bad}");
    }
}

#[test]
fn asset_names_must_be_single_safe_file_names() {
    for good in [
        "Fullfold-v0.2.0-windows-x64-setup.exe",
        "Fullfold-v0.2.0-windows-x64.zip",
        "Fullfold-v0.2.0-macos-arm64.dmg",
        "Fullfold-v0.2.0-linux-x86_64.tar.gz",
    ] {
        assert!(validate_asset_name(good).is_ok(), "应接受合法资产名：{good}");
    }
    for bad in [
        "../evil.zip",
        "..\\evil.zip",
        "dir/evil.zip",
        "dir\\evil.zip",
        "C:Fullfold-v1.0.0-windows-x64.zip",
        "C:\\Temp\\evil.zip",
        "evil\u{0}.zip",
        "evil?.zip",
        "evil*.zip",
        "evil|.zip",
        "evil\".zip",
        "evil<.zip",
        "evil>.zip",
        "evil.zip.",
        "evil ",
        "evil .",
        "",
    ] {
        assert!(validate_asset_name(bad).is_err(), "应拒绝非法资产名：{bad:?}");
    }
    // 盘符前缀即便没有分隔符也会被拒（Windows 上 Path 会把它拆成 Prefix + Normal）。
    assert!(validate_asset_name("C:Fullfold-v1.0.0-windows-x64.zip").is_err());
}

#[test]
fn redirects_to_plain_http_are_rejected_before_following() {
    let server = MockServer::start(|port| {
        vec![
            (
                "/latest".to_string(),
                redirect("http://evil.invalid/fullfold/latest"),
            ),
            // 未使用的合法路由，占位便于端口探测
            (format!("/unused-{port}"), ok_body(b"unused")),
        ]
    });
    let api = format!("http://127.0.0.1:{}/latest", server.port);
    let err = check(&api, "0.1.0", Target::WindowsX64).expect_err("HTTP 降级必须被拒绝");
    assert!(err.contains("HTTPS"), "{err}");
}

#[test]
fn platform_assets_match_release_names() {
    let names = [
        "Fullfold-v0.2.0-macos-arm64.dmg",
        "Fullfold-v0.2.0-macos-x86_64.dmg",
        "Fullfold-v0.2.0-windows-x64-setup.exe",
        "Fullfold-v0.2.0-windows-x64.zip",
        "Fullfold-v0.2.0-linux-x86_64.tar.gz",
    ];
    assert!(Target::MacosArm64.matches(names[0]));
    assert!(!Target::MacosX86_64.matches(names[0]));
    assert!(Target::MacosX86_64.matches(names[1]));
    assert!(Target::WindowsX64.matches(names[2]));
    assert!(Target::WindowsX64.matches("Fullfold-v0.2.0-windows-x64-SETUP.EXE"));
    assert!(Target::WindowsX64.matches(names[3]));
    assert!(!Target::WindowsX64.matches("Fullfold-v0.2.0-windows-arm64-setup.exe"));
    assert!(!Target::WindowsX64.matches("fullfold-cli-v0.2.0-windows-x64.exe"));
    assert!(!Target::WindowsX64.matches("fullfold-extension-chromium-v0.2.0.zip"));
    assert!(Target::LinuxX86_64.matches(names[4]));
    assert!(!Target::LinuxX86_64.matches(names[2]));
    assert!(!Target::LinuxX86_64.matches(names[3]));
    for t in [
        Target::MacosArm64,
        Target::MacosX86_64,
        Target::WindowsX64,
        Target::LinuxX86_64,
    ] {
        assert!(!t.matches(SHA256SUMS));
    }
}

#[test]
fn windows_select_asset_prefers_installer_over_portable_zip() {
    let zip = Asset {
        name: "Fullfold-v0.3.0-windows-x64.zip".to_string(),
        url: "https://example.invalid/zip".to_string(),
        size: Some(100),
    };
    let setup = Asset {
        name: "Fullfold-v0.3.0-windows-x64-setup.exe".to_string(),
        url: "https://example.invalid/setup".to_string(),
        size: Some(90),
    };
    // 无论便携 zip 在前还是安装向导在前，都必须优先选中一键安装向导 .exe。
    let zip_first = [zip.clone(), setup.clone()];
    assert_eq!(
        Target::WindowsX64.select_asset(&zip_first).map(|a| a.name.as_str()),
        Some("Fullfold-v0.3.0-windows-x64-setup.exe")
    );
    let setup_first = [setup, zip.clone()];
    assert_eq!(
        Target::WindowsX64.select_asset(&setup_first).map(|a| a.name.as_str()),
        Some("Fullfold-v0.3.0-windows-x64-setup.exe")
    );
    // 仅提供旧版便携 zip 时自动回退，不破坏兼容。
    let zip_only = [zip];
    assert_eq!(
        Target::WindowsX64.select_asset(&zip_only).map(|a| a.name.as_str()),
        Some("Fullfold-v0.3.0-windows-x64.zip")
    );
}

#[test]
fn release_json_is_parsed_into_offer() {
    let release = parse_release(&release_json(4242, "v9.9.9")).unwrap();
    assert_eq!(release.tag, "v9.9.9");
    let offer = offer_from(&release, Target::WindowsX64).expect("应匹配 Windows 安装包");
    assert_eq!(offer.version, "9.9.9");
    assert_eq!(offer.asset.name, "Fullfold-v9.9.9-windows-x64.zip");
    assert_eq!(offer.sums_url, "http://127.0.0.1:4242/SHA256SUMS.txt");

    // 当前平台没有对应资产时要给出明确原因。
    let err = offer_from(&release, Target::MacosArm64).unwrap_err();
    assert!(err.contains("macOS Apple Silicon"), "{err}");
}

#[test]
fn sha256sums_lookup_supports_star_and_paths() {
    let h = "a".repeat(64);
    // 单列杂行在前，扫描不应提前终止。
    let sums = format!("just-one-column\n\n{h}  dist/Fullfold-v1.0.0-windows-x64.zip\n");
    assert_eq!(
        find_sha256(&sums, "Fullfold-v1.0.0-windows-x64.zip").as_deref(),
        Some(h.as_str())
    );
    let star = format!("{} *Other.zip\n", "b".repeat(64));
    assert_eq!(
        find_sha256(&star, "Other.zip").as_deref(),
        Some("b".repeat(64).as_str())
    );
    assert!(find_sha256(&sums, "missing.zip").is_none());
    assert!(find_sha256("not-a-hash  file.zip", "file.zip").is_none());
    assert!(find_sha256("only-one-column\nalso-only", "file.zip").is_none());
}

#[test]
fn auto_download_gating_never_starts_from_discovery() {
    // 正常检查发现新版本绝不自动下载；只有显式重试才允许立刻续下。
    assert!(!auto_download_on_offer(false));
    assert!(auto_download_on_offer(true));
    // 同版本已下好安装包仍存在：手动 / 自动检查都保留原状态，不打回 Available。
    let staged = State::Staged {
        version: "0.1.3".to_string(),
        path: PathBuf::from("C:/Users/alice/AppData/Local/Temp/setup.exe"),
    };
    assert_eq!(
        preserve_same_version_state(Some(&staged), "0.1.3", false, true),
        Some(staged.clone())
    );
    assert!(preserve_same_version_state(Some(&staged), "0.1.3", false, false).is_none());
    assert!(preserve_same_version_state(Some(&staged), "0.1.3", true, true).is_none());
    assert!(preserve_same_version_state(Some(&staged), "0.1.4", false, true).is_none());
}

#[test]
fn check_download_and_verify_end_to_end() {
    let payload = b"fullfold fake installer payload for sha256 e2e test".to_vec();
    let hash = hex_sha256(&payload);
    let server = MockServer::start(|port| {
        vec![
            (
                "/latest".to_string(),
                ok_body(release_json(port, "v9.9.9")),
            ),
            (
                "/SHA256SUMS.txt".to_string(),
                ok_body(format!("{hash}  Fullfold-v9.9.9-windows-x64.zip\n")),
            ),
            (
                "/download/Fullfold-v9.9.9-windows-x64.zip".to_string(),
                ok_body(payload.clone()),
            ),
        ]
    });
    let api = format!("http://127.0.0.1:{}/latest", server.port);
    let offer = check(&api, "0.1.0", Target::WindowsX64)
        .expect("检查更新应成功")
        .expect("应发现新版本");
    assert_eq!(offer.version, "9.9.9");

    let dir = std::env::temp_dir().join(format!("fullfold_update_e2e_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let path = download(&offer, &dir).expect("下载与校验应通过");
    assert!(path.is_file());
    assert_eq!(sha256_file(&path).unwrap(), hash);
    assert_eq!(fs::read(&path).unwrap(), payload);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn oversized_declared_package_is_rejected_and_cleaned() {
    let server = MockServer::start(|port| {
        vec![
            (
                "/latest".to_string(),
                ok_body(release_json(port, "v9.9.9")),
            ),
            (
                "/SHA256SUMS.txt".to_string(),
                ok_body(format!("{}  Fullfold-v9.9.9-windows-x64.zip\n", "0".repeat(64))),
            ),
            (
                "/download/Fullfold-v9.9.9-windows-x64.zip".to_string(),
                Route {
                    status: 200,
                    location: None,
                    // 声明体积超过上限，应在读取前即被拒绝。
                    declared: Some(MAX_DOWNLOAD_BYTES + 1),
                    body: b"tiny body that must not be trusted".to_vec(),
                    ..Route::default()
                },
            ),
        ]
    });
    let api = format!("http://127.0.0.1:{}/latest", server.port);
    let offer = check(&api, "0.1.0", Target::WindowsX64).unwrap().unwrap();
    let dir = std::env::temp_dir().join(format!("fullfold_update_cap_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let err = download(&offer, &dir).expect_err("超过上限的安装包必须被拒绝");
    assert!(err.contains("上限"), "{err}");
    assert!(!dir.join("Fullfold-v9.9.9-windows-x64.zip").exists());
    assert!(!dir.join("Fullfold-v9.9.9-windows-x64.zip.part").exists());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn tampered_package_is_rejected_and_deleted() {
    let payload = b"fullfold fake installer payload".to_vec();
    let wrong = "0".repeat(64);
    let server = MockServer::start(|port| {
        vec![
            (
                "/latest".to_string(),
                ok_body(release_json(port, "v9.9.9")),
            ),
            (
                "/SHA256SUMS.txt".to_string(),
                ok_body(format!("{wrong}  Fullfold-v9.9.9-windows-x64.zip\n")),
            ),
            (
                "/download/Fullfold-v9.9.9-windows-x64.zip".to_string(),
                ok_body(payload.clone()),
            ),
        ]
    });
    let api = format!("http://127.0.0.1:{}/latest", server.port);
    let offer = check(&api, "0.1.0", Target::WindowsX64)
        .unwrap()
        .unwrap();
    let dir = std::env::temp_dir().join(format!("fullfold_update_bad_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let err = download(&offer, &dir).expect_err("篡改的安装包必须被拒绝");
    assert!(err.contains("已损坏"), "错误文案应说明安装包损坏：{err}");
    // 损坏文件（含 .part 中间文件）必须被清理。
    assert!(!dir.join("Fullfold-v9.9.9-windows-x64.zip").exists());
    assert!(!dir.join("Fullfold-v9.9.9-windows-x64.zip.part").exists());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn missing_checksum_entry_is_rejected() {
    let payload = b"whatever".to_vec();
    let server = MockServer::start(|port| {
        vec![
            (
                "/latest".to_string(),
                ok_body(release_json(port, "v9.9.9")),
            ),
            ("/SHA256SUMS.txt".to_string(), ok_body(b"# empty sums\n".to_vec())),
            (
                "/download/Fullfold-v9.9.9-windows-x64.zip".to_string(),
                ok_body(payload.clone()),
            ),
        ]
    });
    let api = format!("http://127.0.0.1:{}/latest", server.port);
    let offer = check(&api, "0.1.0", Target::WindowsX64).unwrap().unwrap();
    let dir = std::env::temp_dir().join(format!("fullfold_update_nosum_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let err = download(&offer, &dir).expect_err("缺少校验和必须拒绝");
    assert!(err.contains("校验"), "错误文案应说明缺少校验信息：{err}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn badge_and_ask_models_cover_every_installer_state() {
    let offer = Offer {
        version: "0.1.3".to_string(),
        tag: "v0.1.3".to_string(),
        asset: Asset {
            name: "Fullfold-v0.1.3-windows-x64-setup.exe".to_string(),
            url: "https://example.invalid/setup".to_string(),
            size: Some(10_000),
        },
        sums_url: "https://example.invalid/SHA256SUMS.txt".to_string(),
        notes: None,
        page_url: None,
    };
    // 静默状态零存在感。
    for state in [State::Idle, State::Checking, State::Current] {
        assert!(badge_model(&state).is_none());
    }

    let available = State::Available(offer.clone());
    let model = badge_model(&available).unwrap();
    assert_eq!(model.visual, BadgeVisual::Available);
    assert_eq!(model.action, BadgeAction::Download);
    assert_eq!(model.tooltip, "发现新版本 v0.1.3 · 点击更新");

    let downloading = State::Downloading {
        offer: offer.clone(),
        received: 6_400,
        total: Some(10_000),
    };
    let model = badge_model(&downloading).unwrap();
    assert_eq!(model.action, BadgeAction::CancelDownload);
    assert_eq!(model.tooltip, "正在下载 v0.1.3（64%）· 点击取消");
    match model.visual {
        BadgeVisual::Downloading { fraction, percent } => {
            assert!((fraction - 0.64).abs() < 0.001);
            assert_eq!(percent, Some(64));
        }
        other => panic!("下载中应为进度环：{other:?}"),
    }

    let verifying = State::Verifying {
        offer: offer.clone(),
    };
    let model = badge_model(&verifying).unwrap();
    assert_eq!(model.action, BadgeAction::CancelDownload);
    assert!(matches!(model.visual, BadgeVisual::Downloading { .. }));

    let installer = PathBuf::from("C:/Users/alice/AppData/Local/Temp/setup.exe");
    let staged = State::Staged {
        version: "0.1.3".to_string(),
        path: installer.clone(),
    };
    let model = badge_model(&staged).unwrap();
    // 统一柔和绿圆：不再区分蓝/绿或单独的「就绪待装」配色。
    assert_eq!(model.visual, BadgeVisual::Staged);
    assert_eq!(model.action, BadgeAction::ShowInstallPrompt);
    assert_eq!(model.tooltip, "v0.1.3 已准备好 · 点击安装并重启");
    let ask = install_ask_card(&staged, true).unwrap();
    assert_eq!(ask.primary_action, AskPrimaryAction::InstallAndRestart);
    assert_eq!(ask.primary_label, "立即安装并重启");
    assert_eq!(ask.secondary_label, "稍后再说");
    assert!(ask.show_defer);
    assert!(ask.title.contains("是否立即安装"));
    assert!(ask.body.contains("本地资料库"));
    // macOS / Linux：彻底隐藏退出时更新入口。
    assert!(!install_ask_card(&staged, false).unwrap().show_defer);

    let ready = State::Ready {
        version: "0.1.3".to_string(),
        path: installer.clone(),
    };
    let model = badge_model(&ready).unwrap();
    assert_eq!(model.visual, BadgeVisual::Staged);
    let ask = install_ask_card(&ready, true).unwrap();
    assert_eq!(ask.primary_action, AskPrimaryAction::OpenInstaller);
    assert_eq!(ask.primary_label, "打开安装包");
    assert!(!ask.show_defer);

    let installing = State::Installing {
        version: "0.1.3".to_string(),
        path: installer.clone(),
    };
    assert_eq!(badge_model(&installing).unwrap().visual, BadgeVisual::Installing);
    assert_eq!(badge_model(&installing).unwrap().action, BadgeAction::None);
    let restarting = State::Restarting {
        version: "0.1.3".to_string(),
    };
    assert_eq!(badge_model(&restarting).unwrap().visual, BadgeVisual::Installing);

    let failed = State::InstallFailed {
        version: "0.1.3".to_string(),
        path: installer.clone(),
        message: "被拦截".to_string(),
    };
    let model = badge_model(&failed).unwrap();
    assert_eq!(model.visual, BadgeVisual::Failed);
    assert_eq!(model.action, BadgeAction::ShowFailure);
    let view = failure_view(&failed, true).unwrap();
    assert_eq!(view.retry_label, "重试安装");
    assert!(view.can_open_installer);

    let download_failed = State::Failed("网络连接中断".to_string());
    let model = badge_model(&download_failed).unwrap();
    assert_eq!(model.visual, BadgeVisual::Failed);
    let view = failure_view(&download_failed, false).unwrap();
    assert_eq!(view.reason, "无法连接更新服务器，请检查网络或代理设置");
    assert_eq!(view.retry_label, "重试下载");
    assert!(!view.can_open_installer);

    assert!(installing.is_busy());
    assert!(!available.is_busy());
    assert!(!staged.is_busy());
}

#[test]
fn progress_percent_never_reports_done_early() {
    assert_eq!(download_progress(0, Some(100)), Some(0.0));
    assert_eq!(download_progress(50, Some(100)), Some(0.5));
    assert_eq!(download_progress(100, Some(100)), Some(1.0));
    // 超出声明大小（分块下载 / 服务端长度不准）仍钳制在 100%。
    assert_eq!(download_progress(200, Some(100)), Some(1.0));
    assert_eq!(download_progress(10, None), None);
    assert_eq!(download_progress(10, Some(0)), None);

    assert_eq!(progress_percent(0, Some(100)), Some(0));
    assert_eq!(progress_percent(1, Some(3)), Some(33));
    assert_eq!(progress_percent(99, Some(100)), Some(99));
    // 未收满时四舍五入也不许显示 100%。
    assert_eq!(progress_percent(999, Some(1000)), Some(99));
    assert_eq!(progress_percent(1000, Some(1000)), Some(100));
    assert_eq!(progress_percent(1, None), None);
}

#[test]
fn download_reports_progress_and_verifying_in_order() {
    let payload = vec![7u8; 200 * 1024];
    let hash = hex_sha256(&payload);
    let server = MockServer::start(|port| {
        vec![
            (
                "/latest".to_string(),
                ok_body(release_json(port, "v9.9.9")),
            ),
            (
                "/SHA256SUMS.txt".to_string(),
                ok_body(format!("{hash}  Fullfold-v9.9.9-windows-x64.zip\n")),
            ),
            (
                "/download/Fullfold-v9.9.9-windows-x64.zip".to_string(),
                ok_body(payload.clone()),
            ),
        ]
    });
    let api = format!("http://127.0.0.1:{}/latest", server.port);
    let offer = check(&api, "0.1.0", Target::WindowsX64).unwrap().unwrap();
    let dir = std::env::temp_dir().join(format!("fullfold_update_progress_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let mut events = Vec::new();
    let path = download_with_progress(&offer, &dir, &CancelFlag::new(), &mut |ev| {
        events.push(ev)
    })
    .expect("带进度的下载应成功");
    assert!(path.is_file());
    let first = events.first().expect("至少应有初始进度事件");
    assert_eq!(
        *first,
        DownloadEvent::Progress {
            received: 0,
            total: Some(payload.len() as u64)
        }
    );
    let last_progress = events
        .iter()
        .rev()
        .find_map(|ev| match ev {
            DownloadEvent::Progress { received, .. } => Some(*received),
            _ => None,
        })
        .unwrap();
    assert_eq!(last_progress, payload.len() as u64);
    assert!(
        matches!(events.last(), Some(DownloadEvent::Verifying)),
        "校验事件应在所有进度事件之后：{events:?}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cancelled_download_stops_and_cleans_partial_file() {
    let payload = vec![3u8; 512 * 1024];
    let hash = hex_sha256(&payload);
    let server = MockServer::start(|port| {
        vec![
            (
                "/latest".to_string(),
                ok_body(release_json(port, "v9.9.9")),
            ),
            (
                "/SHA256SUMS.txt".to_string(),
                ok_body(format!("{hash}  Fullfold-v9.9.9-windows-x64.zip\n")),
            ),
            (
                "/download/Fullfold-v9.9.9-windows-x64.zip".to_string(),
                ok_body(payload.clone()),
            ),
        ]
    });
    let api = format!("http://127.0.0.1:{}/latest", server.port);
    let offer = check(&api, "0.1.0", Target::WindowsX64).unwrap().unwrap();
    let dir = std::env::temp_dir().join(format!("fullfold_update_cancel_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    // 下载开始前就置位：即使数据已在路上也必须立刻中止。
    let cancel = CancelFlag::new();
    cancel.cancel();
    let err = download_with_progress(&offer, &dir, &cancel, &mut |_| {})
        .expect_err("取消后不得完成下载");
    assert_eq!(err.message, CANCELLED);
    assert!(!dir.join("Fullfold-v9.9.9-windows-x64.zip").exists());
    assert!(!dir.join("Fullfold-v9.9.9-windows-x64.zip.part").exists());
    let _ = fs::remove_dir_all(&dir);
}



// ---------- 测试辅助 ----------

fn offer_from(release: &Release, target: Target) -> Result<Offer, String> {
    let latest = Version::parse(&release.tag).ok_or("bad tag")?;
    let asset = target
        .select_asset(&release.assets)
        .cloned()
        .ok_or_else(|| {
            format!(
                "新版本 {} 未提供当前平台（{}）的安装包",
                display_version(&release.tag),
                target.label()
            )
        })?;
    let sums = release
        .assets
        .iter()
        .find(|a| a.name == SHA256SUMS)
        .ok_or_else(|| format!("缺少 {SHA256SUMS}"))?;
    Ok(Offer {
        version: latest.to_string(),
        tag: release.tag.clone(),
        asset,
        sums_url: sums.url.clone(),
        notes: release.notes.clone(),
        page_url: release.page_url.clone(),
    })
}

fn release_json(port: u16, tag: &str) -> String {
    format!(
        r#"{{"tag_name":"{tag}","name":"Fullfold {tag}","body":"测试版本说明","html_url":"https://example.invalid/releases/{tag}","assets":[{{"name":"Fullfold-{tag}-windows-x64.zip","browser_download_url":"http://127.0.0.1:{port}/download/Fullfold-{tag}-windows-x64.zip","size":43}},{{"name":"SHA256SUMS.txt","browser_download_url":"http://127.0.0.1:{port}/SHA256SUMS.txt","size":80}}]}}"#
    )
}

fn hex_sha256(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

/// 极简 HTTP/1.1 mock 服务器（仅测试用，零额外依赖）。
struct MockServer {
    port: u16,
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl MockServer {
    fn start<F>(build: F) -> MockServer
    where
        F: FnOnce(u16) -> Vec<(String, Route)>,
    {
        let listener = TcpListener::bind("127.0.0.1:0").expect("mock 服务器绑定端口失败");
        let port = listener.local_addr().unwrap().port();
        let routes = build(port);
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = stop.clone();
        let handle = std::thread::spawn(move || {
            while !stop_thread.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        // macOS/BSD 上 accept() 出来的连接会继承 listener 的 O_NONBLOCK，
                        // 不切回阻塞态会导致 read_line 立刻 WouldBlock 断连。
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
                        serve(&mut stream, &routes);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        MockServer {
            port,
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

#[derive(Default)]
struct Route {
    body: Vec<u8>,
    status: u16,
    location: Option<String>,
    declared: Option<u64>,
}

fn ok_body(body: impl Into<Vec<u8>>) -> Route {
    Route {
        body: body.into(),
        status: 200,
        ..Route::default()
    }
}

fn redirect(location: &str) -> Route {
    Route {
        body: Vec::new(),
        status: 302,
        location: Some(location.to_string()),
        ..Route::default()
    }
}

fn serve(stream: &mut std::net::TcpStream, routes: &[(String, Route)]) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut request = String::new();
    if reader.read_line(&mut request).is_err() {
        return;
    }
    // 读完请求头。
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) if line == "\r\n" || line == "\n" => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }
    let path = request
        .split_whitespace()
        .nth(1)
        .unwrap_or("/")
        .to_string();
    let route = routes.iter().find(|(p, _)| *p == path).map(|(_, r)| r);
    let (status, body, location, declared) = match route {
        Some(route) => (
            route.status,
            route.body.as_slice(),
            route.location.as_deref(),
            route.declared,
        ),
        None => (404, b"not found".as_slice(), None, None),
    };
    let status_text = match status {
        200 => "200 OK",
        302 => "302 Found",
        _ => "404 Not Found",
    };
    let mut head = format!(
        "HTTP/1.1 {status_text}\r\nContent-Length: {}\r\nContent-Type: application/octet-stream\r\nConnection: close\r\n",
        declared.unwrap_or(body.len() as u64)
    );
    if let Some(loc) = location {
        head.push_str(&format!("Location: {loc}\r\n"));
    }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

fn download(offer: &Offer, dir: &Path) -> Result<PathBuf, String> {
    download_with_progress(offer, dir, &CancelFlag::new(), &mut |_| {})
        .map_err(|e| e.message)
}
