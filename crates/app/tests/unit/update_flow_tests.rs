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
fn download_verification_enters_ready_badge_without_any_prompt_card() {
    let path = temp_installer("ask");
    let mut ui = UpdateState::new(State::Available(sample_offer()));
    ui.start_download(State::Downloading {
        offer: sample_offer(),
        received: 0,
        total: Some(100),
    });

    // 校验通过：只进入绿色开口重启弧就绪态，绝不再弹出右下角安装询问大卡片。
    ui.on_download_verified(State::Staged {
        version: "0.1.3".to_string(),
        path: path.clone(),
    });
    assert!(!ui.failure_detail_open);
    assert!(matches!(ui.status, State::Staged { .. }));
    let model = badge_model(&ui.status).expect("已就绪状态必须有圆徽");
    assert_eq!(model.visual, BadgeVisual::Staged);
    assert_eq!(model.action, BadgeAction::RestartNow);
    assert_eq!(model.tooltip, "v0.1.3 已就绪 · 点击立即重启");
    assert_eq!(
        state_installer_path(&ui.status),
        Some(path.as_path()),
        "就绪态必须保留已校验好的安装包"
    );
    assert!(path.is_file(), "本地已校验安装包必须保留，不重复下载");

    // 便携 / 非安装形态：同样的开口弧，但点击打开安装包。
    ui.on_download_verified(State::Ready {
        version: "0.1.3".to_string(),
        path: path.clone(),
    });
    let ready = badge_model(&ui.status).unwrap();
    assert_eq!(ready.visual, BadgeVisual::Staged);
    assert_eq!(ready.action, BadgeAction::OpenInstaller);
    assert_eq!(ready.tooltip, "v0.1.3 已就绪 · 点击打开安装包");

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
fn badge_state_machine_covers_all_four_visual_states_and_click_actions() {
    let offer = sample_offer();
    // 静默态（Idle / Checking / Current）零存在感，不渲染圆徽。
    for silent in [State::Idle, State::Checking, State::Current] {
        assert!(badge_model(&silent).is_none());
    }
    // 1. 发现新版：点击开始下载。
    let available = badge_model(&State::Available(offer.clone())).unwrap();
    assert_eq!(available.visual, BadgeVisual::Available);
    assert_eq!(available.action, BadgeAction::Download);
    assert_eq!(available.tooltip, "发现 v0.1.3 · 点击下载");

    // 2. 下载 / 校验中：暂停点击取消，悬停显示百分比。
    let downloading = badge_model(&State::Downloading {
        offer: offer.clone(),
        received: 64,
        total: Some(100),
    })
    .unwrap();
    assert!(matches!(downloading.visual, BadgeVisual::Downloading { .. }));
    assert_eq!(downloading.action, BadgeAction::CancelDownload);
    assert_eq!(downloading.tooltip, "正在下载 v0.1.3 · 64%");
    let verifying = badge_model(&State::Verifying {
        offer: offer.clone(),
    })
    .unwrap();
    assert_eq!(verifying.action, BadgeAction::CancelDownload);

    // 3. 下完待重启（Staged）一点即静默替换并重启；便携版（Ready）打开安装包。
    let installer = PathBuf::from("C:/Users/alice/AppData/Local/Temp/setup.exe");
    let staged = badge_model(&State::Staged {
        version: "0.1.3".into(),
        path: installer.clone(),
    })
    .unwrap();
    assert_eq!(staged.visual, BadgeVisual::Staged);
    assert_eq!(staged.action, BadgeAction::RestartNow);
    assert_eq!(staged.tooltip, "v0.1.3 已就绪 · 点击立即重启");
    let ready = badge_model(&State::Ready {
        version: "0.1.3".into(),
        path: installer.clone(),
    })
    .unwrap();
    assert_eq!(ready.visual, BadgeVisual::Staged);
    assert_eq!(ready.action, BadgeAction::OpenInstaller);
    assert_eq!(ready.tooltip, "v0.1.3 已就绪 · 点击打开安装包");

    // 安装 / 重启中不可点击；4. 失败点击跳设置-关于页展开详情。
    let installing = State::Installing {
        version: "0.1.3".into(),
        path: installer,
    };
    let installing_model = badge_model(&installing).unwrap();
    assert_eq!(installing_model.visual, BadgeVisual::Installing);
    assert_eq!(installing_model.action, BadgeAction::None);
    assert_eq!(
        badge_model(&State::Restarting {
            version: "0.1.3".into()
        })
        .unwrap()
        .action,
        BadgeAction::None
    );
    let failed = State::Failed("连接更新服务器超时".into());
    let failed_model = badge_model(&failed).unwrap();
    assert_eq!(failed_model.visual, BadgeVisual::Failed);
    assert_eq!(failed_model.action, BadgeAction::ShowFailure);
    assert_eq!(failed_model.tooltip, "更新失败 · 点击查看原因与重试");

    // 红圆徽点击闭环：仅失败态展开详情，并由关于页给出人话原因与重试/官网退路。
    let mut ui = UpdateState::new(failed);
    assert!(ui.open_failure_details());
    assert!(ui.failure_detail_open);
    ui.close_failure_details();
    assert!(!ui.failure_detail_open);
    let mut healthy = UpdateState::new(State::Current);
    assert!(!healthy.open_failure_details());
    assert!(!healthy.failure_detail_open);
}

#[test]
fn about_page_links_point_to_official_site_and_project_home() {
    assert_eq!(WEBSITE_URL, "https://fullfold.xyz");
    assert_eq!(PROJECT_URL, "https://github.com/Lzjin426/fullfold");
}

#[test]
fn failure_models_expose_plain_reason_retry_and_raw_details() {
    let raw = "连接更新服务器超时：timed out";
    let failed = State::Failed(raw.to_string());
    let badge = badge_model(&failed).unwrap();
    assert_eq!(badge.visual, BadgeVisual::Failed);
    assert_eq!(badge.tooltip, "更新失败 · 点击查看原因与重试");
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
        (
            "无法打开更新包（超时），请打开安装包位置手动完成更新",
            "Timed out opening the update package. Open the package location to finish manually.",
        ),
        (
            "复制新版本失败（超时），请打开安装包位置手动完成更新",
            "Timed out copying the new version. Open the package location to finish manually.",
        ),
        (
            "替换应用失败：Permission denied；请打开安装包位置手动完成更新",
            "Failed to replace the app: Permission denied. Open the package location to finish manually.",
        ),
        (
            "替换应用失败，已恢复旧版本：target busy；请打开安装包位置手动完成更新",
            "Failed to replace the app; the old version was restored: target busy. Open the package location to finish manually.",
        ),
        (
            "替换应用失败且自动恢复旧版本也失败：换包=busy，回滚=denied；旧版本在 /Applications/Fullfold.app.old-1，新版本在 /Applications/Fullfold.app.new-1，请手动恢复",
            "Failed to replace the app and the automatic rollback also failed: swap=busy, rollback=denied; old version at /Applications/Fullfold.app.old-1, new version at /Applications/Fullfold.app.new-1. Restore manually.",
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
