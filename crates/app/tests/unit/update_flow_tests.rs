//! 更新交互流程与展示模型的回归单测（由 `crates/app/src/update.rs` 内嵌挂载）。

use super::*;
use crate::i18n::Lang;
use crate::state::update::UpdateState;
use std::fs;

fn sample_offer() -> Offer {
    Offer {
        version: "0.1.3".to_string(),
        tag: "v0.1.3".to_string(),
        asset: Asset {
            name: "Fullfold-v0.1.3-windows-x64-setup.exe".to_string(),
            url: "https://example.invalid/setup.exe".to_string(),
            size: Some(41_943_040),
        },
        sums_url: "https://example.invalid/SHA256SUMS.txt".to_string(),
        notes: None,
        page_url: None,
    }
}

fn temp_installer(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "fullfold_update_flow_{tag}_{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Fullfold-v0.1.3-windows-x64-setup.exe");
    fs::write(&path, b"verified installer payload").unwrap();
    path
}

#[test]
fn discovered_update_never_auto_downloads_until_clicked() {
    // 正常检查发现新版本绝不自动下载；只有显式「重试」才允许续下。
    assert!(!auto_download_on_offer(false));
    assert!(auto_download_on_offer(true));

    let offer = sample_offer();
    let available = State::Available(offer.clone());
    assert_eq!(
        downloadable_offer(&available).map(|o| o.version),
        Some("0.1.3".to_string())
    );
    assert!(downloadable_offer(&State::Downloading {
        offer: offer.clone(),
        received: 0,
        total: Some(100),
    })
    .is_none());
    assert!(downloadable_offer(&State::Staged {
        version: "0.1.3".to_string(),
        path: PathBuf::from("/tmp/Fullfold.exe"),
    })
    .is_none());

    // 点击绿圆徽：从 Available 进入下载；下载中圆徽变为可取消的进度环。
    let mut ui = UpdateState::new(available);
    let badge = badge_model(&ui.status).unwrap();
    assert_eq!(badge.action, BadgeAction::Download);
    let clicked = downloadable_offer(&ui.status).expect("点击后应拿到可下载版本");
    ui.start_download(State::Downloading {
        offer: clicked,
        received: 0,
        total: Some(4096),
    });
    let downloading = badge_model(&ui.status).unwrap();
    assert_eq!(downloading.action, BadgeAction::CancelDownload);
    assert!(matches!(
        downloading.visual,
        BadgeVisual::Downloading { .. }
    ));
}

#[test]
fn download_verification_opens_install_ask_and_later_keeps_package() {
    let path = temp_installer("ask");
    let mut ui = UpdateState::new(State::Available(sample_offer()));
    ui.start_download(State::Downloading {
        offer: sample_offer(),
        received: 0,
        total: Some(100),
    });

    // 校验通过：立刻弹出安装确认轻卡，绝不自动安装重启。
    ui.on_download_verified(State::Staged {
        version: "0.1.3".to_string(),
        path: path.clone(),
    });
    assert!(ui.install_prompt_open, "下载校验完成必须弹出安装确认轻卡");
    assert!(!ui.failure_card_open);
    assert!(matches!(ui.status, State::Staged { .. }));
    let card = install_ask_card(&ui.status, true).expect("已下载状态必须有询问卡模型");
    assert_eq!(card.primary_action, AskPrimaryAction::InstallAndRestart);
    assert_eq!(card.primary_label, "立即安装并重启");
    assert_eq!(card.secondary_label, "稍后再说");
    assert!(card.show_defer, "Windows 安装版显示退出时更新入口");
    assert!(card.title.contains("0.1.3") && card.title.contains("是否立即安装"));

    // 稍后再说：只收起询问卡，保留已校验安装包与已下载状态，下次点击再次询问。
    ui.dismiss_install_prompt();
    assert!(!ui.install_prompt_open);
    assert_eq!(
        state_installer_path(&ui.status),
        Some(path.as_path()),
        "稍后再说不得丢弃已下好安装包"
    );
    assert!(path.is_file(), "本地已校验安装包必须保留，不重复下载");
    assert!(matches!(ui.status, State::Staged { .. }));
    assert_eq!(
        badge_model(&ui.status).unwrap().action,
        BadgeAction::ShowInstallPrompt
    );
    assert!(ui.open_install_prompt(), "再次点击绿圆徽应重新弹出确认询问");
    assert!(ui.install_prompt_open);

    let _ = fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn manual_check_of_same_downloaded_version_preserves_cached_package() {
    let path = temp_installer("same_version");
    let staged = State::Staged {
        version: "0.1.3".to_string(),
        path: path.clone(),
    };
    // 手动 / 自动再次检查到同版本：安装包仍在 → 保留已下好状态，绝不打回 Available。
    let kept = preserve_same_version_state(Some(&staged), "0.1.3", false, true)
        .expect("同版本已下好状态必须保留");
    assert_eq!(kept, staged);
    assert!(matches!(kept, State::Staged { .. }));

    // 已下好的安装包被清理后，才允许重新发现并下载。
    assert!(preserve_same_version_state(Some(&staged), "0.1.3", false, false).is_none());
    // 显式强制重下（重试）不受保留逻辑拦截。
    assert!(preserve_same_version_state(Some(&staged), "0.1.3", true, true).is_none());
    // 更新版本号不同：旧状态不保留。
    assert!(preserve_same_version_state(Some(&staged), "0.1.4", false, true).is_none());

    // 安装失败状态同样不冲掉已保留的安装包。
    let failed = State::InstallFailed {
        version: "0.1.3".to_string(),
        path: path.clone(),
        message: "无法启动安装程序".to_string(),
    };
    assert_eq!(
        preserve_same_version_state(Some(&failed), "0.1.3", false, true),
        Some(failed)
    );

    let _ = fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn startup_restore_keeps_auto_installable_state_consistent() {
    use crate::update_install::{
        plan_is_auto_install, restored_ready_state, state_from_persisted_ready, AutoInstallPlan,
        ReadyInstall,
    };
    let path = PathBuf::from("C:/Users/alice/AppData/Local/Temp/Fullfold-v0.1.3-setup.exe");

    // 可自动安装形态（Windows 安装版 / macOS .app）必须恢复为待确认安装的 Staged，
    // 不再退化为手动 Ready；不支持自动安装时才退回 Ready。
    assert!(plan_is_auto_install(&AutoInstallPlan::WindowsInstaller));
    assert!(plan_is_auto_install(&AutoInstallPlan::MacDmg));
    assert!(!plan_is_auto_install(&AutoInstallPlan::Unsupported(
        "便携版".to_string()
    )));
    assert_eq!(
        restored_ready_state("0.1.3".to_string(), path.clone(), true),
        State::Staged {
            version: "0.1.3".to_string(),
            path: path.clone(),
        }
    );
    assert_eq!(
        restored_ready_state("0.1.3".to_string(), path.clone(), false),
        State::Ready {
            version: "0.1.3".to_string(),
            path: path.clone(),
        }
    );

    let ready = ReadyInstall {
        version: "0.1.3".to_string(),
        installer: path.clone(),
    };
    assert_eq!(
        state_from_persisted_ready(&ready, true, true),
        Some(State::Staged {
            version: "0.1.3".to_string(),
            path: path.clone(),
        })
    );
    assert_eq!(
        state_from_persisted_ready(&ready, true, false),
        Some(State::Ready {
            version: "0.1.3".to_string(),
            path: path.clone(),
        })
    );
    assert_eq!(state_from_persisted_ready(&ready, false, true), None);
}

#[test]
fn common_failures_map_to_plain_language_reasons_in_both_languages() {
    let cases = [
        (
            "下载更新包失败：连接更新服务器超时 (timed out)",
            FailureKind::Network,
            "无法连接更新服务器，请检查网络或代理设置",
            "Can't reach the update server. Check your network or proxy settings",
        ),
        (
            "更新包下载不完整或已损坏，请重试",
            FailureKind::Verify,
            "安装包校验未通过，已自动清理损坏文件",
            "Installer verification failed. The corrupted file has been removed",
        ),
        (
            "无法写入下载文件，请检查磁盘空间后重试",
            FailureKind::DiskPermission,
            "磁盘空间不足或写入权限受限，请清理后重试",
            "Not enough disk space or write permission. Free up space and try again",
        ),
        (
            "无法启动安装程序（可能被系统拦截）",
            FailureKind::InstallLaunch,
            "安装程序未能正常启动，可手动打开安装包完成升级",
            "The installer couldn't start. You can open the installer manually to finish updating",
        ),
        (
            "failed spawn: Access is denied",
            FailureKind::InstallLaunch,
            "安装程序未能正常启动，可手动打开安装包完成升级",
            "The installer couldn't start. You can open the installer manually to finish updating",
        ),
        (
            "unexpected custom failure",
            FailureKind::Other,
            "更新下载未完成，请稍后重试",
            "The update download didn't finish. Please try again later",
        ),
    ];
    for (raw, kind, zh, en) in cases {
        assert_eq!(classify_failure(raw), kind, "raw={raw}");
        assert_eq!(failure_reason_in(raw, Lang::ZhCn), zh, "raw={raw}");
        assert_eq!(failure_reason_in(raw, Lang::En), en, "raw={raw}");
        // 绝不把原始英文堆栈直接甩给用户。
        assert_eq!(failure_reason_in(raw, Lang::ZhCn), zh);
    }
}

#[test]
fn macos_and_linux_never_expose_update_on_quit() {
    use crate::platform::PlatformCaps;
    let mac = PlatformCaps::for_platform(true, false);
    let win = PlatformCaps::for_platform(false, true);
    let linux = PlatformCaps::for_target_full(false, false, true, false);
    assert!(!mac.supports_update_on_quit);
    assert!(win.supports_update_on_quit);
    assert!(!linux.supports_update_on_quit);

    let staged = State::Staged {
        version: "0.1.3".to_string(),
        path: PathBuf::from("C:/Users/alice/AppData/Local/Temp/setup.exe"),
    };
    // macOS / Linux 传入平台能力 false 时，询问卡彻底隐藏「下次退出时更新」。
    assert!(!install_ask_card(&staged, mac.supports_update_on_quit)
        .unwrap()
        .show_defer);
    assert!(!install_ask_card(&staged, linux.supports_update_on_quit)
        .unwrap()
        .show_defer);
    assert!(install_ask_card(&staged, win.supports_update_on_quit)
        .unwrap()
        .show_defer);

    // 非自动安装形态（Ready）即使 Windows 也不展示退出时更新。
    let ready = State::Ready {
        version: "0.1.3".to_string(),
        path: PathBuf::from("C:/Users/alice/AppData/Local/Temp/setup.exe"),
    };
    assert!(!install_ask_card(&ready, true).unwrap().show_defer);
}

#[test]
fn failure_models_expose_plain_reason_retry_and_raw_details() {
    let raw = "连接更新服务器超时：timed out";
    let failed = State::Failed(raw.to_string());
    let badge = badge_model(&failed).unwrap();
    assert_eq!(badge.visual, BadgeVisual::Failed);
    assert!(badge.tooltip.contains("无法连接更新服务器"), "{}", badge.tooltip);
    assert_eq!(badge.action, BadgeAction::ShowFailure);

    let view = failure_view(&failed, false).unwrap();
    assert_eq!(view.title, "更新未完成");
    assert_eq!(view.reason, "无法连接更新服务器，请检查网络或代理设置");
    assert_eq!(view.raw, raw);
    assert_eq!(view.retry_label, "重试下载");
    assert!(!view.can_open_installer);
    assert!(!view.is_install_failed);

    let installer = PathBuf::from("C:/Users/alice/AppData/Local/Temp/setup.exe");
    let install_failed = State::InstallFailed {
        version: "0.1.3".to_string(),
        path: installer.clone(),
        message: "无法启动安装程序（可能被系统拦截）".to_string(),
    };
    let view = failure_view(&install_failed, true).unwrap();
    assert!(view.title.contains("0.1.3") && view.title.contains("更新未完成"));
    assert_eq!(
        view.reason,
        "安装程序未能正常启动，可手动打开安装包完成升级"
    );
    assert_eq!(view.retry_label, "重试安装");
    assert!(view.can_open_installer);
    assert_eq!(view.installer_path, Some(installer));
    assert!(view.is_install_failed);
}

#[test]
fn macos_install_failures_classify_as_install_launch() {
    // update_install/macos.rs 挂载 / 复制 / 替换 .app 的失败必须归入安装失败，
    // 不能被「可能已损坏」误判为校验失败（提示已清理文件），也不能落通用下载兜底。
    let zh_reason = "安装程序未能正常启动，可手动打开安装包完成升级";
    let en_reason = "The installer couldn't start. You can open the installer manually to finish updating";
    let cases = [
        (
            "无法打开更新包，请打开安装包位置手动完成更新",
            "Cannot open the update package. Open the package location to finish manually.",
        ),
        (
            "无法打开更新包（可能已损坏），请打开安装包位置手动完成更新",
            "Cannot open the update package (it may be corrupt). Open the package location to finish manually.",
        ),
        (
            "更新包里没有找到 Fullfold 应用，已取消安装；请打开安装包位置手动完成更新",
            "No Fullfold app found in the package; install cancelled. Open the package location to finish manually.",
        ),
        (
            "复制新版本失败，请打开安装包位置手动完成更新",
            "Failed to copy the new version. Open the package location to finish updating manually.",
        ),
        (
            "替换应用失败，请打开安装包位置手动完成更新",
            "Failed to replace the app. Open the package location to finish manually.",
        ),
        (
            "替换应用失败，已保留旧版本；请打开安装包位置手动完成更新",
            "Failed to replace the app; the old version is kept. Open the package location to finish manually.",
        ),
    ];
    for (zh, en) in cases {
        for raw in [zh, en] {
            assert_eq!(
                classify_failure(raw),
                FailureKind::InstallLaunch,
                "raw={raw}"
            );
            assert_eq!(failure_reason_in(raw, Lang::ZhCn), zh_reason, "raw={raw}");
            assert_eq!(failure_reason_in(raw, Lang::En), en_reason, "raw={raw}");
            assert_ne!(failure_reason_in(raw, Lang::ZhCn), "安装包校验未通过，已自动清理损坏文件");
            assert_ne!(failure_reason_in(raw, Lang::ZhCn), "更新下载未完成，请稍后重试");
        }
    }
}
