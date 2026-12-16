//! 外部仓库计数持久化与冷启动即显回归（挂载于 `state/quiet.rs`）。

use super::*;
use crate::settings::QuietRepoSettings;
use crate::ui::quiet_gallery_view::{quiet_repo_id, QuietRepo};
use fullfold_core::config::settings::ExternalRepoKind;

fn repo(name: &str, path: &str, kind: ExternalRepoKind) -> QuietRepo {
    QuietRepo {
        id: quiet_repo_id(path),
        name: name.to_string(),
        path: path.to_string(),
        color: None,
        kind,
        available: true,
    }
}

#[::core::prelude::v1::test]
fn cold_start_loads_persisted_counts_immediately() {
    // 模拟上次会话落盘的设置：一个带缓存计数，一个旧配置缺省计数。
    let persisted = vec![
        QuietRepoSettings {
            name: "Pics".into(),
            path: "/tmp/fullfold-repo-pics".into(),
            color: None,
            kind: ExternalRepoKind::Folder,
            cached_item_count: Some(17),
        },
        QuietRepoSettings {
            name: "Old".into(),
            path: "/tmp/fullfold-repo-old".into(),
            color: None,
            kind: ExternalRepoKind::Obsidian,
            cached_item_count: None,
        },
    ];
    let counts = persisted_repo_counts(&persisted);
    assert_eq!(
        counts.get(&quiet_repo_id("/tmp/fullfold-repo-pics")).copied(),
        Some(17),
        "冷启动必须能直接拿到持久化计数"
    );
    assert!(!counts.contains_key(&quiet_repo_id("/tmp/fullfold-repo-old")));
}

#[::core::prelude::v1::test]
fn background_scan_updates_count_and_persists_to_settings() {
    let repos = vec![repo("Pics", "/tmp/fullfold-repo-pics", ExternalRepoKind::Folder)];
    let mut counts = persisted_repo_counts(&[QuietRepoSettings {
        name: "Pics".into(),
        path: "/tmp/fullfold-repo-pics".into(),
        color: None,
        kind: ExternalRepoKind::Folder,
        cached_item_count: Some(5),
    }]);
    // 扫描结果与缓存一致：不触发重写设置。
    assert!(!apply_repo_count(&mut counts, &repos[0].id, 5));
    // 后台扫描发现增删：计数更新并标记需要落盘。
    assert!(apply_repo_count(&mut counts, &repos[0].id, 9));
    assert_eq!(counts.get(&repos[0].id).copied(), Some(9));

    // 落盘结构保留最新计数，序列化往返（settings.json）不丢。
    let saved = repos_to_settings(&repos, &counts);
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].cached_item_count, Some(9));
    let raw = serde_json::to_string(&saved).unwrap();
    let parsed: Vec<QuietRepoSettings> = serde_json::from_str(&raw).unwrap();
    assert_eq!(parsed[0].cached_item_count, Some(9));

    // 新挂载仓库尚无计数：先落盘为 None，等后台扫描后补齐。
    let all = vec![
        repo("Pics", "/tmp/fullfold-repo-pics", ExternalRepoKind::Folder),
        repo("New", "/tmp/fullfold-repo-new", ExternalRepoKind::Obsidian),
    ];
    let saved = repos_to_settings(&all, &counts);
    assert_eq!(saved[1].cached_item_count, None);
    assert!(apply_repo_count(&mut counts, &all[1].id, 3));
    assert_eq!(repos_to_settings(&all, &counts)[1].cached_item_count, Some(3));
}

#[::core::prelude::v1::test]
fn apple_count_requires_a_live_foreground_and_ignores_saved_count() {
    use crate::app::external_counts::apple_count_reply_is_current;
    use fullfold_core::config::settings::APPLE_PHOTOS_REPO_PATH;

    let apple = repo("Photos", APPLE_PHOTOS_REPO_PATH, ExternalRepoKind::ApplePhotos);
    let mut persisted = repos_to_settings(
        std::slice::from_ref(&apple),
        &HashMap::from([(apple.id.clone(), 17)]),
    );
    assert_eq!(persisted[0].cached_item_count, None);
    persisted[0].cached_item_count = Some(17); // 已有旧版本设置。
    assert!(persisted_repo_counts(&persisted).is_empty());

    let mut state = ApplePhotosState { count_epoch: Some(7), ..Default::default() };
    assert!(!state.count_is_current(None));
    assert_eq!(state.count_refresh_stamp(None, 4, Some((7, 4))), None);
    assert!(!state.count_is_current(Some(8)));
    assert!(!apple_count_reply_is_current((8, 4), None, 4));
    assert!(!apple_count_reply_is_current((7, 4), Some(8), 4));
    assert!(!apple_count_reply_is_current((8, 4), Some(8), 5));
    assert!(apple_count_reply_is_current((8, 5), Some(8), 5));
    assert_eq!(state.count_refresh_stamp(Some(8), 4, Some((7, 4))), Some((8, 4)));
    assert_eq!(state.count_refresh_stamp(Some(8), 4, Some((8, 4))), None);
    assert_eq!(state.count_refresh_stamp(Some(8), 5, Some((8, 4))), Some((8, 5)));
    state.count_epoch = Some(8);
    assert!(state.count_is_current(Some(8)));
    assert_eq!(state.count_refresh_stamp(Some(8), 5, None), None);
    state.invalidate_content_verification();
    assert!(!state.count_is_current(Some(8)));
}
