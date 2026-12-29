//! 云同步无焦点交互与界面态回归（不创建窗口，不访问真实网络/凭据）。

use super::*;
use crate::state::cloud_sync::{
    CloudSyncPrefs, CloudSyncState, cloud_sync_escape_cancels, cloud_sync_unavailable_reason,
    parse_prefs_file, serialize_prefs_file,
};
use fullfold_core::{CloudSyncProvider, CloudSyncTarget};

#[test]
fn reconnect_after_disconnect_restores_profile_key_without_overwriting_existing() {
    let target = CloudSyncTarget {
        provider: CloudSyncProvider::WebDav,
        endpoint: "http://127.0.0.1:9/dav".into(),
        bucket: String::new(),
        region: "auto".into(),
        prefix: String::new(),
        path_style: None,
        username: "alice".into(),
        secret: "secret-value".into(),
        session_token: None,
    };
    let mut state = CloudSyncState::default();
    state.apply_loaded_profile("lib|/a".into(), None);
    state.mark_connected(target.clone());
    state.clear_connection();
    assert!(state.profile_key.is_none());
    state.mark_connected(target);
    state.ensure_profile_key("lib|/a".into());
    assert_eq!(state.profile_key.as_deref(), Some("lib|/a"));
    state.ensure_profile_key("lib|/other".into());
    assert_eq!(state.profile_key.as_deref(), Some("lib|/a"));
}
use std::collections::BTreeMap;

#[test]
fn prefs_roundtrip_never_serializes_credentials() {
    let prefs = CloudSyncPrefs {
        provider: CloudSyncProvider::S3,
        endpoint: "https://s3.example.test".into(),
        bucket: "fullfold-test".into(),
        region: "us-east-1".into(),
        prefix: "team/library".into(),
        auto_sync: true,
        secure_store: true,
        last_success_at: Some(1_700_000_000_000),
        pushed_batches: 2,
        pulled_batches: 1,
        pushed_changes: 5,
        pulled_changes: 3,
        items_created: 1,
        items_updated: 2,
        conflicts: 1,
    };
    let mut map = BTreeMap::new();
    map.insert("lib|/tmp/example".to_string(), prefs.clone());
    let body = serialize_prefs_file(&map);
    for forbidden in [
        "secret",
        "password",
        "token",
        "username",
        "access_key",
        "session",
    ] {
        assert!(
            !body.to_lowercase().contains(forbidden),
            "非敏感偏好不得含 {forbidden}：{body}"
        );
    }
    let parsed = parse_prefs_file(&body);
    assert_eq!(parsed.get("lib|/tmp/example"), Some(&prefs));
}

#[test]
fn loaded_profile_never_rehydrates_credentials_and_target_redacts() {
    let mut state = CloudSyncState::default();
    let target = CloudSyncTarget {
        provider: CloudSyncProvider::S3,
        endpoint: "https://s3.example.test".into(),
        bucket: "bucket".into(),
        region: "auto".into(),
        prefix: "fullfold".into(),
        path_style: None,
        username: "ALICEACCESS".into(),
        secret: "alice-secret-value".into(),
        session_token: Some("alice-session-token".into()),
    };
    let debug = format!("{target:?}");
    assert!(!debug.contains("ALICEACCESS"));
    assert!(!debug.contains("alice-secret-value"));
    assert!(!debug.contains("alice-session-token"));
    assert!(debug.contains("https://s3.example.test"));

    state.mark_connected(target.clone());
    assert!(state.is_connected());
    assert_eq!(state.active_target.as_ref(), Some(&target));
    state.secret = "typed-secret".into();
    state.username = "typed-user".into();
    state.session_token = "typed-token".into();

    let mut prefs = CloudSyncPrefs::default();
    prefs.apply_target_nonsecret(&target);
    prefs.auto_sync = true;
    state.apply_loaded_profile("lib|/tmp/example".into(), Some(prefs.clone()));
    assert!(state.active_target.is_none());
    assert!(!state.is_connected());
    assert!(state.username.is_empty());
    assert!(state.secret.is_empty());
    assert!(state.session_token.is_empty());
    assert_eq!(state.endpoint, target.endpoint);
    assert_eq!(state.profile, Some(prefs));
}

#[test]
fn build_target_requires_required_fields_and_keeps_secret_masked() {
    let mut state = CloudSyncState::default();
    assert_eq!(state.build_target(), Err("请填写服务器地址"));
    state.endpoint = "https://dav.example.test/".into();
    let webdav = state.build_target().unwrap();
    assert_eq!(webdav.provider, CloudSyncProvider::WebDav);
    assert_eq!(webdav.endpoint, "https://dav.example.test/");
    state.provider = CloudSyncProvider::S3;
    assert_eq!(state.build_target(), Err("请填写存储桶名称"));
    state.bucket = "bucket".into();
    assert_eq!(state.build_target(), Err("请填写 Access Key ID"));
    state.username = "ALICEACCESS".into();
    assert_eq!(state.build_target(), Err("请填写 Secret Key"));
    state.secret = "alice-secret-value".into();
    state.region.clear();
    state.prefix.clear();
    let s3 = state.build_target().unwrap();
    assert_eq!(s3.region, "auto");
    assert_eq!(s3.prefix, "fullfold");
    assert_eq!(s3.secret, "alice-secret-value");
}

#[test]
fn escape_cancels_cloud_confirm_before_settings_close_without_stealing_ime() {
    assert!(cloud_sync_escape_cancels(false, true));
    assert!(
        !cloud_sync_escape_cancels(true, true),
        "IME 组字中 Esc 不得取消确认"
    );
    assert!(!cloud_sync_escape_cancels(false, false));
    let shell = include_str!("../../src/ui/settings/shell.rs");
    let handler = shell
        .split_once("pub(crate) fn handle_settings_escape")
        .expect("设置 Esc 处理")
        .1;
    let confirm_at = handler
        .find("cloud_sync_escape_cancels(composing, has_cloud_confirm)")
        .expect("应优先消费云同步确认");
    let close_at = handler
        .find("match settings_esc_action")
        .expect("设置关闭状态机");
    assert!(confirm_at < close_at, "云同步确认必须先于关闭整个设置弹窗");
    let branch = handler
        .get(confirm_at..close_at)
        .expect("Esc 云同步取消分支");
    assert!(branch.contains("self.cloud_sync.confirm_action = None"));
    assert!(branch.contains("self.cloud_sync.confirm_disconnect = false"));
    for forbidden in [
        "self.selection",
        "history",
        "self.bg.send",
        "undo",
        "trash",
        "clip_reader",
    ] {
        assert!(
            !branch.contains(forbidden),
            "取消云同步确认不得改动后台选区/历史/任务：{forbidden}"
        );
    }
}

#[test]
fn cloud_sync_ui_contract_keeps_masking_confirm_scope_and_no_test_autostart() {
    let ui = include_str!("../../src/ui/settings/cloud_sync.rs");
    let connected = include_str!("../../src/ui/settings/cloud_sync_connected.rs");
    let actions = include_str!("../../src/app/cloud_sync_actions.rs");
    assert!(ui.contains("state = state.masked(true)"));
    assert!(ui.contains("secret: make_input!(secret_value, p_secret, true)"));
    assert!(ui.contains("session_token: make_input!(token_value, p_token, true)"));
    for label in [
        "WebDAV",
        "\"S3\"",
        "存储桶",
        "区域",
        "对象前缀",
        "Access Key ID",
        "Secret Key",
        "会话令牌（可选）",
    ] {
        assert!(ui.contains(label), "缺少连接表单项：{label}");
    }
    assert!(ui.contains("cloud_sync_begin_confirm(CloudSyncAction::Create"));
    assert!(ui.contains("cloud_sync_begin_confirm(CloudSyncAction::Join"));
    assert!(ui.contains("cloud_sync_begin_confirm(CloudSyncAction::SyncNow"));
    assert!(ui.contains("范围：当前图库的全部条目元数据"));
    assert!(ui.contains("普通视频原件和实况照片的伴生视频不会上传"));
    assert!(ui.contains("方向：双向同步"));
    assert!(ui.contains("方向：加入已有云端图库"));
    assert!(ui.contains("cloud_sync_confirm_run"));
    assert!(connected.contains("cloud_sync_toggle_auto"));
    assert!(connected.contains("cloud_sync_start_manual(CloudSyncAction::SyncNow"));
    assert!(connected.contains("cloud_sync_disconnect(window, cx)"));
    assert!(connected.contains("cloud_sync_resolve_title"));
    for label in [
        "上次成功",
        "进度与待处理",
        "立即同步",
        "重试失败项",
        "断开连接",
        "冲突原稿",
        "采用此原稿",
        "查看正文原稿",
        "在文件夹中显示",
    ] {
        assert!(connected.contains(label), "已配置面板缺少：{label}");
    }
    let test_fn = actions
        .split_once("pub(crate) fn cloud_sync_test_connection")
        .unwrap()
        .1
        .split_once("pub(crate) fn cloud_sync_begin_confirm")
        .unwrap()
        .0;
    assert!(test_fn.contains("Job::CloudSync(CloudJob::Test"));
    assert!(!test_fn.contains("CloudSyncUpdateSession"));
    assert!(!test_fn.contains("mark_connected"));
    assert!(!test_fn.contains("auto_sync ="));
}

#[test]
fn unavailable_guards_cover_demo_no_library_readonly_icloud_and_wasm() {
    assert!(
        cloud_sync_unavailable_reason(false, true, false, true).is_some(),
        "Wasm 不可启用"
    );
    assert!(
        cloud_sync_unavailable_reason(true, true, false, false).is_some(),
        "演示库不可启用"
    );
    assert!(
        cloud_sync_unavailable_reason(false, false, false, false).is_some(),
        "未开库不可启用"
    );
    assert!(
        cloud_sync_unavailable_reason(false, true, true, false).is_some(),
        "外部只读与 iCloud 不可启用"
    );
    assert_eq!(
        cloud_sync_unavailable_reason(false, true, false, false),
        None
    );
}

#[test]
fn confirm_shows_full_s3_target_and_default_auto_off_notice() {
    let ui = include_str!("../../src/ui/settings/cloud_sync.rs");
    assert!(ui.contains("S3 · {} · 桶 {} · 区域 {} · 前缀 {}"));
    assert!(ui.contains("自动同步默认保持关闭；连接成功后不会自动保存凭据，可由你选择允许系统安全保存后再手动开启自动同步。"));
    assert!(ui.contains("cloud_sync_unavailable_reason("));
    let connected = include_str!("../../src/ui/settings/cloud_sync_connected.rs");
    assert!(connected.contains("cloud_remote_location("));
}

#[test]
fn rekey_after_join_keeps_session_credentials_and_moves_profile_key() {
    let mut state = CloudSyncState::default();
    let target = CloudSyncTarget {
        provider: CloudSyncProvider::WebDav,
        endpoint: "https://dav.example.test/".into(),
        bucket: String::new(),
        region: "auto".into(),
        prefix: String::new(),
        path_style: None,
        username: "alice".into(),
        secret: "secret-value".into(),
        session_token: None,
    };
    state.apply_loaded_profile(
        "lib_old|/tmp/example".into(),
        Some(CloudSyncPrefs::default()),
    );
    state.mark_connected(target);
    state.rekey_profile("lib_new|/tmp/example".into());
    assert_eq!(state.profile_key.as_deref(), Some("lib_new|/tmp/example"));
    assert_eq!(
        state.active_target.as_ref().map(|t| t.username.as_str()),
        Some("alice")
    );
    assert!(state.is_connected());
    let actions = include_str!("../../src/app/cloud_sync_actions.rs");
    assert!(actions.contains("summary.status.library_id.as_deref()"));
    assert!(actions.contains("self.cloud_sync.rekey_profile(new_key)"));
}

#[test]
fn credential_state_generation_invalidates_on_switch_disconnect_and_keeps_queue() {
    use crate::state::cloud_sync::{
        CloudCredentialAction, CloudCredentialReason, CloudCredentialTask,
    };
    let mut state = CloudSyncState::default();
    let mut prefs = CloudSyncPrefs::default();
    prefs.secure_store = true;
    state.apply_loaded_profile("lib-a|/a".into(), Some(prefs.clone()));
    let generation_a = state.credential_generation;
    state.credential_restoring = true;
    state.credential_queue.push_back(CloudCredentialTask {
        id: 1,
        generation: generation_a,
        library_stamp: "lib-a|/a".into(),
        profile_key: "lib-a|/a".into(),
        reason: CloudCredentialReason::Disconnect,
        action: CloudCredentialAction::Delete {
            key: "key-a".into(),
        },
    });
    state.apply_loaded_profile("lib-b|/b".into(), Some(prefs));
    assert_ne!(state.credential_generation, generation_a);
    assert!(!state.credential_restoring);
    assert_eq!(
        state.credential_queue.len(),
        1,
        "切库不丢弃已入队的删除任务，串行队列保证顺序"
    );
    assert_eq!(state.credential_queue[0].generation, generation_a);
    let generation_b = state.credential_generation;
    state.clear_connection();
    assert_ne!(state.credential_generation, generation_b);
    assert!(!state.can_use_secure_store(false, true, false));
    state.mark_connected(CloudSyncTarget {
        provider: CloudSyncProvider::WebDav,
        endpoint: "https://dav.example.test/".into(),
        bucket: String::new(),
        region: "auto".into(),
        prefix: String::new(),
        path_style: None,
        username: "alice".into(),
        secret: "secret-value".into(),
        session_token: None,
    });
    assert!(!state.can_use_secure_store(true, true, false));
    assert!(!state.can_use_secure_store(false, true, true));
    assert!(state.can_use_secure_store(false, true, false));
}

#[test]
fn conflicts_refresh_is_on_demand_and_not_reenumerated_on_foreground_or_sync() {
    let actions = include_str!("../../src/app/cloud_sync_actions.rs");
    let on_query = actions
        .split_once("pub(crate) fn cloud_sync_on_app_query")
        .unwrap()
        .1
        .split_once("pub(crate) fn cloud_sync_shutdown")
        .unwrap()
        .0;
    assert!(
        !on_query.contains("cloud_sync_request_conflicts"),
        "回到前台不得枚举冲突"
    );
    assert!(
        !actions.contains("summary.conflicts > 0 || self.cloud_sync.conflicts_loaded"),
        "已加载状态不能触发每次同步重新枚举冲突"
    );
    assert!(actions.contains("if summary.conflicts > 0 {"));
    let enter = actions
        .split_once("pub(crate) fn cloud_sync_enter")
        .unwrap()
        .1
        .split_once("pub(crate) fn cloud_sync_request_status")
        .unwrap()
        .0;
    assert!(enter.contains("!self.cloud_sync.conflicts_loaded"));
    assert!(enter.contains("!self.cloud_sync.conflicts_pending"));
    let reset = actions
        .split_once("pub(crate) fn cloud_sync_reset_for_library")
        .unwrap()
        .1
        .split_once("pub(crate) fn cloud_sync_enter")
        .unwrap()
        .0;
    assert!(reset.contains("self.cloud_sync_begin_restore(cx)"));
    assert!(
        !reset.contains("cloud_sync_request_conflicts(cx);")
            || reset.contains("settings_tab == Some(SettingsTab::CloudSync)")
    );
}

#[test]
fn secure_credential_flow_guards_are_wired_to_actions_and_ui() {
    let flow = include_str!("../../src/app/cloud_sync_credentials.rs");
    let actions = include_str!("../../src/app/cloud_sync_actions.rs");
    let ui = include_str!("../../src/ui/settings/cloud_sync_connected.rs");
    assert!(
        !flow.contains("app.read_credentials"),
        "App 调用在 vault 模块"
    );
    let vault = include_str!("../../src/state/cloud_credentials.rs");
    for call in [
        "app.read_credentials(key)",
        "app.write_credentials(key, account, data)",
        "app.delete_credentials(key)",
    ] {
        assert!(vault.contains(call), "缺少 gpui 凭据接口调用：{call}");
    }
    assert!(vault.contains("feature = \"devtools\""));
    assert!(vault.contains("Self::system()"));
    assert!(flow.contains("profile.secure_store = false"));
    assert!(flow.contains("CloudCredentialReason::CleanupInvalid"));
    assert!(flow.contains("queue_stale_write_cleanup"));
    assert!(flow.contains("refresh_credential_busy_flags"));
    assert!(actions.contains("ensure_profile_key"));
    assert!(actions.contains("let delete_key = self.cloud_sync_disconnect_delete_key();"));
    assert!(actions.contains("cloud_sync_queue_detached_delete"));
    assert!(actions.contains("profile.auto_sync && profile.secure_store"));
    assert!(ui.contains("cloud_sync_toggle_secure_store"));
    assert!(ui.contains("需先允许系统安全保存凭据"));
    // 测试连接只读路径不得触发凭据写入/安全存储。
    let test_fn = actions
        .split_once("pub(crate) fn cloud_sync_test_connection")
        .unwrap()
        .1
        .split_once("pub(crate) fn cloud_sync_begin_confirm")
        .unwrap()
        .0;
    for forbidden in ["credential", "secure_store", "active_target"] {
        assert!(
            !test_fn.contains(forbidden),
            "测试连接不得触及凭据或连接态：{forbidden}"
        );
    }
}

#[test]
fn sync_completion_refreshes_selected_item_in_place_and_edit_guard_skips_unchanged() {
    let actions = include_str!("../../src/app/cloud_sync_actions.rs");
    let run_done = actions
        .split_once("Msg::CloudSyncRunDone")
        .expect("CloudSyncRunDone handler")
        .1
        .split_once("Msg::CloudSyncConflictsDone")
        .expect("CloudSyncRunDone block end")
        .0;
    assert!(
        run_done.contains("self.cloud_sync_refresh_selected_item();"),
        "同步完成后必须原地刷新选中项"
    );
    let resolve_done = actions
        .split_once("Msg::CloudSyncResolveTitleDone")
        .expect("CloudSyncResolveTitleDone handler")
        .1;
    assert!(
        resolve_done.contains("self.cloud_sync_refresh_selected_item();"),
        "采用冲突原稿后同样必须原地刷新选中项"
    );
    let helper = actions
        .split_once("fn cloud_sync_refresh_selected_item(&mut self)")
        .expect("in-place selected item refresh helper")
        .1
        .split_once("pub(crate) fn cloud_sync_request_conflict_body")
        .expect("helper end")
        .0;
    assert!(helper.contains("Job::Item") && helper.contains("Job::Items"));
    assert!(!helper.contains("load_selection"), "不得清空 sel_item 打断当前编辑");
    assert!(!helper.contains("request_query"), "不得新增整库查询");

    let inspector = include_str!("../../src/ui/inspector/actions.rs");
    assert!(inspector.contains("let original_value = current.clone();"));
    assert!(inspector.contains(
        "edit_commit_plan(ed.field, &value, &ed.original_value, &ed.target_item_id, &ed.target_ids)"
    ));
    let models = include_str!("../../src/state/models.rs");
    assert!(models.contains("if value == original_value"));
    assert!(models.contains("return EditCommit::Skip"));
}

#[test]
fn settings_cloud_sync_tab_is_adjacent_to_connections_and_has_aliases() {
    use crate::ui::settings_modal::{SETTINGS_TABS, SettingsTab, settings_tab};
    let idx = SETTINGS_TABS
        .iter()
        .position(|tab| *tab == SettingsTab::CloudSync)
        .expect("云同步应为独立设置页");
    assert_eq!(SETTINGS_TABS[idx - 1], SettingsTab::Connections);
    assert_eq!(SETTINGS_TABS[idx + 1], SettingsTab::Agent);
    for alias in ["cloud_sync", "cloud-sync", "cloudsync", "cloud", "sync"] {
        assert_eq!(settings_tab(alias), Some(SettingsTab::CloudSync), "缺少页签别名：{alias}");
    }
    assert_eq!(
        crate::i18n::translate_for(crate::i18n::Lang::En, "云同步"),
        "Cloud sync"
    );
    let shell = include_str!("../../src/ui/settings/shell.rs");
    assert!(shell.contains("SettingsTab::CloudSync => \"set:tab:cloud\""));
    let devtools = include_str!("../../src/devtools.rs");
    assert!(devtools.contains("SettingsTab::CloudSync => \"cloud_sync\""));
}
