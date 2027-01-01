//! 云同步无焦点交互与界面态回归（不创建窗口，不访问真实网络/凭据）。

use super::*;
use crate::state::cloud_sync::{
    CloudSyncErrorCategory, CloudSyncMergeOutcome, CloudSyncPrefs, CloudSyncState,
    cloud_sync_escape_cancels, cloud_sync_unavailable_reason, parse_prefs_file,
    serialize_prefs_file,
};
use fullfold_core::{CloudSyncProvider, CloudSyncTarget};

fn webdav_form(prefix: &str) -> CloudSyncState {
    CloudSyncState {
        provider: CloudSyncProvider::WebDav,
        endpoint: "https://example.test/dav/team/library/".into(),
        username: "alice".into(),
        secret: "example-password".into(),
        prefix: prefix.into(),
        ..Default::default()
    }
}

#[test]
fn webdav_form_defaults_blank_and_preserves_safe_names_under_a_nested_address() {
    use fullfold_core::sync::webdav::webdav_directory_endpoint;

    for (input, expected, encoded) in [
        ("", "Fullfold", "Fullfold"),
        (" 　", "Fullfold", "Fullfold"),
        ("Fullfold", "Fullfold", "Fullfold"),
        (" Team photos ", "Team photos", "Team%20photos"),
        ("图库", "图库", "%E5%9B%BE%E5%BA%93"),
    ] {
        let target = webdav_form(input).build_target().unwrap();
        assert_eq!(target.prefix, expected);
        assert_eq!(
            webdav_directory_endpoint(&target.endpoint, &target.prefix).unwrap(),
            format!("https://example.test/dav/team/library/{encoded}/")
        );
    }
}

#[test]
fn webdav_form_keeps_the_specific_core_reason_for_unsafe_names() {
    use fullfold_core::sync::webdav::validate_webdav_directory;

    for name in [".", "..", "other/child", "other\\child", "../outside", "bad?", "bad#", "%2e%2e", "bad.", &"a".repeat(129)] {
        let Err(fullfold_core::CoreError::Unsupported(reason)) = validate_webdav_directory(name) else {
            panic!("core accepted invalid test folder {name:?}");
        };
        assert_eq!(webdav_form(name).build_target().unwrap_err(), reason, "{name:?}");
        assert!(crate::i18n::has_key(&reason), "{reason}");
    }
    for name in ["x\u{7f}y", "\t", "Trailing\n"] {
        let reason = webdav_form(name).build_target().unwrap_err();
        assert_eq!(reason, "WebDAV 同步目录名不能包含控制字符");
        assert!(crate::i18n::has_key(&reason));
    }
}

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
        last_attempt_at: Some(1_700_000_100_000),
        last_error: Some(CloudSyncErrorCategory::Offline),
        last_error_message: Some("timeout".into()),
        last_error_at: Some(1_700_000_100_000),
        retry_after_until_ms: Some(1_700_000_160_000),
        last_merge: Some(CloudSyncMergeOutcome {
            source_library_name: "source-lib".into(),
            imported_items: 33,
            skipped_identical: 3,
            same_id_conflict_rekey: 2,
            purged_rekey: 1,
            source_trash_skipped: 4,
        }),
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
    assert_eq!(state.build_target().unwrap_err(), "请填写 WebDAV 服务地址");
    state.endpoint = "https://dav.example.test/".into();
    assert_eq!(state.build_target().unwrap_err(), "请填写 WebDAV 账号");
    state.username = "alice".into();
    assert_eq!(state.build_target().unwrap_err(), "请填写 WebDAV 密码或应用密码");
    state.secret = "alice-secret-value".into();
    let webdav = state.build_target().unwrap();
    assert_eq!(webdav.provider, CloudSyncProvider::WebDav);
    assert_eq!(webdav.endpoint, "https://dav.example.test/");
    assert_eq!(webdav.secret, "alice-secret-value");
    state.provider = CloudSyncProvider::S3;
    assert_eq!(state.build_target().unwrap_err(), "请填写存储桶 Bucket");
    state.bucket = "bucket".into();
    state.region.clear();
    state.prefix.clear();
    let defaulted = state.build_target().unwrap();
    assert_eq!(defaulted.prefix, "Fullfold");
    assert_eq!(defaulted.region, "auto");
    state.prefix = "   ".into();
    assert_eq!(state.build_target().unwrap().prefix, "Fullfold");
    state.prefix = "Fullfold".into();
    let s3 = state.build_target().unwrap();
    assert_eq!(s3.region, "auto");
    assert_eq!(s3.prefix, "Fullfold");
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
    for field in [
        "confirm_create",
        "confirm_join",
        "confirm_change_account",
        "confirm_disable_secure",
        "reconnect_confirm_secure",
    ] {
        assert!(
            handler.contains(&format!("self.cloud_sync.{field}")),
            "云同步确认链缺少 {field}"
        );
        assert!(
            branch.contains(&format!("self.cloud_sync.{field} = false")),
            "Esc 取消确认未清掉 {field}"
        );
    }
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
fn cloud_sync_ui_contract_covers_onboarding_form_and_scope_facts() {
    let ui = include_str!("../../src/ui/settings/cloud_sync.rs");
    let onboarding = include_str!("../../src/ui/settings/cloud_sync_onboarding.rs");
    let choose = include_str!("../../src/ui/settings/cloud_sync_choose.rs");
    let actions = include_str!("../../src/app/cloud_sync_actions.rs");
    let flow_actions = include_str!("../../src/app/cloud_sync_flow_actions.rs");
    let flow_connection = include_str!("../../src/app/cloud_sync_flow_connection.rs");

    assert!(ui.contains("state = state.masked(true)"));
    assert!(ui.contains("secret: make_input!(secret_value, p_secret, true)"));
    assert!(ui.contains("session_token: make_input!(token_value, p_token, true)"));
    assert!(ui.contains(".appearance(false)"));
    assert!(ui.contains("CloudSyncPage::Home => self.render_cloud_home"));
    assert!(ui.contains("CloudSyncPage::Form => self.render_cloud_form"));
    assert!(ui.contains("CloudSyncPage::ChooseLibrary => self.render_cloud_choose_library"));
    assert!(ui.contains("CloudSyncPage::LocalChoice => self.render_cloud_local_choice"));
    assert!(ui.contains("CloudSyncPage::JoinConfirm => self.render_cloud_join_confirm"));
    assert!(ui.contains("CloudSyncPage::MergePreview => self.render_cloud_merge_preview"));
    assert!(ui.contains("CloudSyncPage::MergePreparing => self.render_cloud_merge_preparing"));
    assert!(ui.contains("CloudSyncPage::SyncChoice => self.render_cloud_sync_choice"));
    assert!(ui.contains("CloudSyncPage::Connected => self.render_cloud_connected"));
    assert!(ui.contains("CloudSyncPage::Disconnected => self.render_cloud_disconnected"));
    for fact in [
        "标题、正文、标签、文件夹、收藏、图片、封面、配图、离线网页和其他非视频附件。",
        "普通视频原件与实况照片的伴生视频留在本机，实况静图按普通图片同步。",
        "来源有效时，另一台电脑可按需下载视频。",
        "不包含外部只读图库、iCloud 照片、本机设置、凭据和缓存。",
    ] {
        assert!(ui.contains(fact), "同步范围缺少事实说明：{fact}");
    }

    for label in [
        "连接云存储",
        "连接并继续",
        "仅检查连接",
        "WebDAV 网盘",
        "S3 兼容对象存储",
        "用网盘地址和账号连接",
        "用存储桶和访问密钥连接",
        "连接 WebDAV 网盘",
        "连接 S3 兼容对象存储",
        "重新连接云端图库",
        "服务地址",
        "账号",
        "密码 / 应用密码",
        "同步目录",
        "服务端点 · Endpoint",
        "存储桶 · Bucket",
        "区域 · Region",
        "访问密钥 ID · Access Key",
        "访问密钥 · Secret Key",
        "对象前缀 · Prefix",
        "常见服务填法",
        "坚果云",
        "Nextcloud",
        "群晖",
        "AList",
        "Cloudflare R2",
        "MinIO",
        "连接测试通过（只读，未写入云端）",
        "正在检查…",
        "测试中…",
        "cloud_sync_start_provider",
        "cloud_sync_primary_form_action",
    ] {
        assert!(
            onboarding.contains(label) || ui.contains(label),
            "缺少连接入口/表单项：{label}"
        );
    }
    assert!(onboarding.contains("cloud_sync_primary_form_action"));
    assert!(onboarding.contains("cloud_sync_cancel_reconnect_confirm"));
    assert!(onboarding.contains("cloud_sync_confirm_reconnect_submit"));
    assert!(flow_actions.contains("cloud_sync_begin_reconnect_submit"));
    assert!(onboarding.contains("cloud_sync_apply_provider_preset("));
    assert!(!onboarding.contains("会话令牌（可选）"));
    for placeholder in [
        "https://example.com/dav/",
        "https://s3.example.com",
        "example-bucket",
        "example-region",
        "example-key",
        "example-secret",
        "example@example.com",
        "example-password",
    ] {
        assert!(ui.contains(placeholder), "云同步表单缺少占位文案：{placeholder}");
    }
    assert!(onboarding.contains("CLOUD_FORM_VIEWPORT_H"));
    assert!(onboarding.contains("set:conn:cloud:form-scroll"));
    assert!(onboarding.contains("set:conn:cloud:form-footer"));
    assert!(onboarding.contains(".overflow_y_scrollbar()"));
    assert!(onboarding.contains(".child(scroll_body)"));
    assert!(onboarding.contains(".child(footer)"));
    assert!(!onboarding.contains("cloud_sync_test_connection(cx);\n                            this.cloud_sync_apply_sync_mode"));

    for label in [
        "确认同步图库",
        "加入已有云端图库",
        "新建云端图库",
        "cloud_sync_choose_join",
        "cloud_sync_choose_create_begin",
        "cloud_sync_confirm_create_run",
        "cloud_sync_cancel_create_confirm",
        "cloud_sync_choose_back",
        "新建云端图库？",
    ] {
        assert!(choose.contains(label), "选择图库页缺少：{label}");
    }
    assert!(choose.contains("云端位置已被占用"));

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
fn cloud_sync_ui_contract_covers_library_merge_connected_and_errors() {
    let library = include_str!("../../src/ui/settings/cloud_sync_library.rs");
    let merge = include_str!("../../src/ui/settings/cloud_sync_merge.rs");
    let connected = include_str!("../../src/ui/settings/cloud_sync_connected.rs");
    let status = include_str!("../../src/ui/settings/cloud_sync_status.rs");
    let conflicts = include_str!("../../src/ui/settings/cloud_sync_conflicts.rs");
    let onboarding = include_str!("../../src/ui/settings/cloud_sync_onboarding.rs");

    for label in [
        "把本机内容也同步过去",
        "只下载云端图库",
        "接下来同步「{}」",
        "本机合并完成。原图库「{}」完整保留。",
        "{} 条新增内容待上传",
        "cloud_sync_start_merge_preview",
        "cloud_sync_choose_no_merge",
        "cloud_sync_confirm_join_run",
        "cloud_sync_cancel_join_confirm",
        "cloud_sync_apply_sync_mode(CloudSyncSyncMode::Manual",
        "cloud_sync_apply_sync_mode(CloudSyncSyncMode::AutoSession",
        "cloud_sync_apply_sync_mode(CloudSyncSyncMode::AutoWithSecure",
        "选择自动同步会立即上传新增的",
        "仅本次自动同步和手动模式均不保存凭据，重启需重输。手动模式需点击「立即同步」。",
        "系统安全保存",
        "自动同步",
        "cloud_sync_choose_other_connection",
        "cloud_sync_begin_reconnect",
        "重新连接后将恢复自动同步。",
        "重新连接后仍为手动同步。",
    ] {
        assert!(library.contains(label), "图库/同步方式流程缺少：{label}");
    }

    for label in [
        "合并预览",
        "直接新增",
        "同一条目内容不同",
        "云端曾清空，本机仍保留",
        "完全相同，跳过",
        "留在原库，不并入",
        "疑似同内容但编号不同",
        "文件夹：同路径复用",
        "标签：并集新增",
        "预计上传",
        "先在本机合并，下一步再选择上传方式",
        "首次需下载完整云端图库",
        "已上传的内容不会自动撤回，云端无法一键回滚",
        "cloud_sync_cancel_merge",
        "cloud_sync_start_merge_apply",
        "下载云端图库",
        "读本机内容",
        "生成合并图库",
        "准备完成",
        "可继续使用。准备期间不会写入云端。",
        "cloud_sync_start_merge_preview",
        "CLOUD_MERGE_VIEWPORT_H",
        "set:conn:cloud:merge-scroll",
        "set:conn:cloud:merge-footer",
        ".overflow_y_scrollbar()",
        "merge_preview_shell(header, body, footer)",
    ] {
        assert!(merge.contains(label), "合并界面缺少：{label}");
    }
    assert!(
        merge.matches("merge_preview_shell(header, body, footer)").count() >= 3,
        "合并预览加载/错误/就绪态都应使用固定头尾+主体滚动布局"
    );
    assert!(merge.contains("fn merge_preview_shell("));
    assert!(merge.contains(".child(header)"));
    assert!(merge.contains(".child(footer)"));

    for label in [
        "cloud_sync_toggle_auto",
        "cloud_sync_toggle_secure_store",
        "cloud_sync_start_manual(CloudSyncAction::SyncNow",
        "cloud_sync_start_manual(CloudSyncAction::RetryBlocked",
        "cloud_sync_begin_reconnect",
        "cloud_sync_disconnect_from_panel",
        "cloud_sync_change_account_confirm",
        "cloud_sync_cancel_change_account",
        "cloud_sync_disable_secure_store_now(cx)",
        "cloud_sync_enable_secure_store_now",
        "cloud_connection_summary",
        "上次成功 · {}",
        "上次尝试 · {}",
        "管理连接",
        "更换连接账号",
        "断开连接",
        "系统安全保存",
        "自动同步",
        "允许系统保存凭据，重启后可自动重连。",
        "本机改动自动上传；启动或切回应用会立即核对；应用后台运行时约每 2 分钟自动核对云端更新。",
        "0 条待上传",
        "cloud_sync_request_pending",
        "cloud_scope_block",
        "cloud_conflicts_block",
        "本机合并完成，新增",
        "原图库「{}」完整保留。",
        "关闭系统安全保存？",
    ] {
        assert!(connected.contains(label), "已连接面板缺少：{label}");
    }
    assert!(connected.contains("cloud_sync_enable_secure_store_now"));
    assert!(connected.contains("cloud_sync_cancel_confirm"));
    assert!(library.contains("cloud_sync_choose_other_connection"));

    for label in [
        "正在恢复凭据",
        "RestartNeedsCreds",
        "重启后需要凭据",
        "重启后需要重新输入凭据",
        "重新填写凭据",
        "原自动同步意愿已保留",
        "last_error_message",
        "授权已失效",
        "云端空间不足",
        "释放空间后重试",
        "没有写入权限",
        "重新检查权限",
        "当前离线",
        "已联网，重试",
        "请求过于频繁",
        "等待 {} 秒",
        "继续同步",
        "条目超限",
        "重试失败项",
        "RetryBlocked",
        "blocked_status",
        "self.cloud_sync.status.blocked_changes",
        "blocked_changes > 0",
        "系统安全保存失败",
        "重试保存",
        "创建云端图库中断",
        "同步失败",
        "正在同步",
        "立即同步",
        "待上传 · {} 条",
        "CloudSyncPendingState::Blocked",
        "sort_by_key",
        ".min(5)",
        "set:conn:cloud:pending-scroll",
        ".max_h(px(200.))",
        "另有 {} 条未显示",
        "等待联网",
        "等待重新授权",
        "等待限流结束",
        "等待手动同步",
    ] {
        assert!(status.contains(label), "状态/待上传界面缺少：{label}");
    }

    for label in [
        "冲突原稿",
        "采用此原稿",
        "查看正文原稿",
        "在文件夹中显示",
        "cloud_sync_resolve_title",
    ] {
        assert!(conflicts.contains(label), "冲突面板缺少：{label}");
    }

    for source in [
        onboarding,
        library,
        merge,
        connected,
        status,
        conflicts,
    ] {
        let source_without_required_label = source.replace("填入占位示例", "");
        for forbidden in ["可选上传", "提案框", "占位", "待定"] {
            assert!(
                !source_without_required_label.contains(forbidden),
                "界面不得出现未决/提案文案：{forbidden}"
            );
        }
    }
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
fn connection_summary_is_shared_and_sync_mode_copy_is_preserved() {
    let ui = include_str!("../../src/ui/settings/cloud_sync.rs");
    assert!(ui.contains("cloud_sync_unavailable_reason("));
    let choose = include_str!("../../src/ui/settings/cloud_sync_choose.rs");
    assert!(choose.contains("CloudConnectionSummary::from_target(target)"));
    let connected = include_str!("../../src/ui/settings/cloud_sync_connected.rs");
    assert!(connected.contains("CloudConnectionSummary::from_profile(&profile)"));
    let library = include_str!("../../src/ui/settings/cloud_sync_library.rs");
    assert!(library.contains("CloudConnectionStatus::MergeReady"));
    assert!(library.contains("允许系统在本机保存凭据，重启后仍能自动连接。"));
    assert!(library.contains("本机改动自动上传；启动或切回应用会立即核对；应用后台运行时约每 2 分钟自动核对云端更新。"));
    assert!(!library.contains("记住密码"));
    let onboarding = include_str!("../../src/ui/settings/cloud_sync_onboarding.rs");
    assert!(onboarding.contains("cloud_local_library_block"));
    let choose = include_str!("../../src/ui/settings/cloud_sync_choose.rs");
    assert!(choose.contains("cloud_local_library_block"));
    assert!(ui.contains("本机图库：『{}』（{} 条内容）"));
    assert!(crate::i18n::has_key("本机图库：『{}』（{} 条内容）"));
    assert!(crate::i18n::has_key("云同步只作用于当前打开的本机图库；需同步其他图库时，请先在应用左下角切换本机图库，再进入云同步。"));
}

#[test]
fn local_library_context_prefers_scanned_summary_and_falls_back_to_active_counts() {
    use crate::state::cloud_sync::local_active_items_for_display;
    use fullfold_core::CloudSyncLocalSummary;

    assert_eq!(local_active_items_for_display(None, 3, 2), 5);
    let summary = CloudSyncLocalSummary {
        active_items: 7,
        trashed_items: 1,
        has_config: false,
    };
    assert_eq!(local_active_items_for_display(Some(&summary), 3, 2), 7);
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
    let messages = include_str!("../../src/app/cloud_sync_messages.rs");
    assert!(messages.contains("summary.status.library_id.as_deref()"));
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
    let messages = include_str!("../../src/app/cloud_sync_messages.rs");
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
    assert!(messages.contains("if summary.conflicts > 0 {"));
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
    let flow_tasks = include_str!("../../src/app/cloud_sync_credentials_tasks.rs");
    let flow_actions = include_str!("../../src/app/cloud_sync_flow_actions.rs");
    let flow_connection = include_str!("../../src/app/cloud_sync_flow_connection.rs");
    let messages = include_str!("../../src/app/cloud_sync_messages.rs");
    let actions = include_str!("../../src/app/cloud_sync_actions.rs");
    let state_src = include_str!("../../src/state/cloud_sync_state.rs");
    let ui = include_str!("../../src/ui/settings/cloud_sync_connected.rs");
    let status = include_str!("../../src/ui/settings/cloud_sync_status.rs");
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
    assert!(state_src.contains("profile.secure_store = false"));
    assert!(flow_tasks.contains("CloudCredentialReason::CleanupInvalid"));
    assert!(flow_tasks.contains("queue_stale_write_cleanup"));
    assert!(flow_tasks.contains("refresh_credential_busy_flags"));
    assert!(messages.contains("ensure_profile_key"));
    assert!(
        flow_connection.contains("let delete_key = self.cloud_sync_disconnect_delete_key();")
    );
    assert!(flow_connection.contains("cloud_sync_queue_detached_delete"));
    assert!(ui.contains("cloud_sync_toggle_secure_store"));
    assert!(ui.contains("cloud_sync_disable_secure_store_now(cx)"));
    assert!(!ui.contains("cloud_sync_disable_secure_store_now(info"));
    assert!(ui.contains("允许系统保存凭据，重启后可自动重连。"));
    assert!(ui.contains("cloud_sync_enable_secure_store_now"));
    assert!(status.contains("重试保存"));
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
    let messages = include_str!("../../src/app/cloud_sync_messages.rs");
    let run_done = messages
        .split_once("fn cloud_sync_handle_run_success")
        .expect("run success handler")
        .1
        .split_once("fn cloud_sync_handle_run_failure")
        .expect("run success block end")
        .0;
    assert!(
        run_done.contains("self.cloud_sync_refresh_selected_item();"),
        "同步完成后必须原地刷新选中项"
    );
    let resolve_done = messages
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

#[test]
fn cloud_sync_ui_copy_has_english_dictionary_entries() {
    for source in [
        include_str!("../../src/ui/settings/cloud_sync.rs"),
        include_str!("../../src/ui/settings/cloud_sync_onboarding.rs"),
        include_str!("../../src/ui/settings/cloud_sync_choose.rs"),
        include_str!("../../src/ui/settings/cloud_sync_library.rs"),
        include_str!("../../src/ui/settings/cloud_sync_merge.rs"),
        include_str!("../../src/ui/settings/cloud_sync_connected.rs"),
        include_str!("../../src/ui/settings/cloud_sync_status.rs"),
        include_str!("../../src/ui/settings/cloud_sync_conflicts.rs"),
    ] {
        for marker in ["ct(\"", "ctf(\"", "crate::i18n::t(\"", "crate::i18n::tf(\""] {
            let mut rest = source;
            while let Some(pos) = rest.find(marker) {
                let prev = rest[..pos].chars().next_back();
                rest = &rest[pos + marker.len()..];
                if matches!(prev, Some(ch) if ch.is_alphanumeric() || ch == '_') {
                    continue;
                }
                let Some(end) = rest.find('"') else { break };
                let key = &rest[..end];
                assert!(
                    crate::i18n::has_key(key),
                    "云同步 UI 文案缺少英文词典：{key}"
                );
                rest = &rest[end + 1..];
            }
        }
    }
}

#[test]
fn blocked_status_card_is_shown_whenever_status_has_blocked_changes_and_busy_disables_retry() {
    let status = include_str!("../../src/ui/settings/cloud_sync_status.rs");
    assert!(status.contains("let blocked_changes = self.cloud_sync.status.blocked_changes;"));
    assert!(status.contains(
        "if blocked_changes > 0 || profile.last_error == Some(CloudSyncErrorCategory::Blocked)"
    ));
    assert!(status.contains("fn blocked_status(blocked: usize, busy: bool)"));
    assert!(status.contains("enabled: !busy"));
    assert!(status.contains("action: Some(CloudStatusAction::RetryBlocked)"));
    let needs_auth_at = status
        .find("last_error == Some(CloudSyncErrorCategory::NeedsAuth)")
        .expect("授权失效优先分支");
    let blocked_at = status
        .find("if blocked_changes > 0 || profile.last_error == Some(CloudSyncErrorCategory::Blocked)")
        .expect("超限卡分支");
    assert!(needs_auth_at < blocked_at, "授权失效优先于超限卡");
    let onboarding = include_str!("../../src/ui/settings/cloud_sync_onboarding.rs");
    assert!(onboarding.contains(".h(px(CLOUD_FORM_VIEWPORT_H))"));
    assert!(onboarding.contains(".flex_1()"));
    assert!(onboarding.contains(".min_h(px(0.))"));
    assert!(onboarding.contains("cloud_stepper(&p, s, 1)"));
    assert!(onboarding.contains(".child(scroll_body)"));
    assert!(onboarding.contains(".child(footer)"));
}

#[test]
fn restart_needs_creds_route_has_priority_for_every_persisted_error_without_active_target() {
    use crate::state::cloud_sync::CloudSyncErrorCategory::*;
    use crate::ui::settings_modal::cloud_sync_status::{
        CloudStatusRoute, cloud_status_route,
    };
    let restart_cases = [
        None,
        Some(Offline),
        Some(RateLimited),
        Some(Unknown),
        Some(PermissionDenied),
        Some(SpaceFull),
        Some(Blocked),
        Some(CreateInterrupted),
        Some(SecureStoreFailed),
        Some(RestartNeedsCreds),
    ];
    for category in restart_cases {
        assert_eq!(
            cloud_status_route(false, false, category),
            CloudStatusRoute::RestartNeedsCreds,
            "无 active_target 时 {category:?} 必须显示重启需凭据卡"
        );
    }
    assert_eq!(
        cloud_status_route(false, false, Some(NeedsAuth)),
        CloudStatusRoute::NeedsAuth,
        "授权失效保留独立卡片"
    );
    for category in [None, Some(NeedsAuth), Some(Offline)] {
        assert_eq!(
            cloud_status_route(true, false, category),
            CloudStatusRoute::Restoring,
            "恢复凭据优先于其它状态"
        );
        assert_eq!(
            cloud_status_route(true, true, category),
            CloudStatusRoute::Restoring,
            "恢复凭据优先于已连接状态"
        );
    }
    assert_eq!(
        cloud_status_route(false, true, Some(NeedsAuth)),
        CloudStatusRoute::NeedsAuth
    );
    for category in [
        None,
        Some(Offline),
        Some(RateLimited),
        Some(Unknown),
        Some(PermissionDenied),
        Some(SpaceFull),
        Some(Blocked),
        Some(CreateInterrupted),
        Some(SecureStoreFailed),
        Some(RestartNeedsCreds),
    ] {
        assert_eq!(
            cloud_status_route(false, true, category),
            CloudStatusRoute::Active,
            "有 active_target 时 {category:?} 仍走已连接状态机"
        );
    }
    let status = include_str!("../../src/ui/settings/cloud_sync_status.rs");
    let restart_fn = status
        .split_once("fn restart_needs_creds_status")
        .expect("重启需凭据卡")
        .1
        .split_once("fn needs_auth_status")
        .expect("重启需凭据卡结束")
        .0;
    assert!(restart_fn.contains("CloudStatusAction::Reconnect"));
    assert!(restart_fn.contains("重新填写凭据"));
    assert!(restart_fn.contains("本机内容与上次同步记录仍保留"));
    for forbidden in [
        "CloudStatusAction::SyncNow",
        "CloudStatusAction::RetryBlocked",
        "CloudStatusAction::RetrySecure",
        "立即同步",
        "已联网，重试",
        "继续同步",
        "重试失败项",
        "释放空间后重试",
        "重新检查权限",
    ] {
        assert!(
            !restart_fn.contains(forbidden),
            "重启需凭据卡不得提供无效重试入口：{forbidden}"
        );
    }
    assert!(status.contains("CloudStatusRoute::RestartNeedsCreds =>"));
    assert!(status.contains("match cloud_status_route("));
}

#[test]
fn cloud_progress_is_wired_into_manual_auto_and_all_pending_pages() {
    let choose = include_str!("../../src/ui/settings/cloud_sync_choose.rs");
    let connected = include_str!("../../src/ui/settings/cloud_sync_connected.rs");
    let library = include_str!("../../src/ui/settings/cloud_sync_library.rs");
    let onboarding = include_str!("../../src/ui/settings/cloud_sync_onboarding.rs");
    let progress = include_str!("../../src/ui/settings/cloud_sync_progress.rs");
    let messages = include_str!("../../src/app/cloud_sync_messages.rs");
    let runner = include_str!("../../src/bg/cloud_sync_runner.rs");
    let auto = include_str!("../../src/bg/cloud_sync_auto.rs");

    for (name, source) in [
        ("choose", choose),
        ("connected", connected),
        ("library", library),
        ("onboarding", onboarding),
    ] {
        assert!(
            source.contains("cloud_progress_block("),
            "进度块必须显示在 {name} 页"
        );
    }
    assert!(progress.contains("settings_progress_bar("));
    assert!(progress.contains("format_speed("));
    assert!(progress.contains("已用 {}"));
    assert!(progress.contains("预计剩余 {}"));
    assert!(messages.contains("receive_progress(request_id, auto, progress, at)"));
    assert_eq!(runner.matches("Msg::CloudSyncProgress").count(), 2);
    assert!(runner.contains("auto: false"));
    assert!(runner.contains("WaitingForRateLimit { delay }"));
    assert!(auto.contains("auto: true"));
    assert!(auto.contains("ProgressThrottle"));
}


#[test]
fn app_mount_and_library_switch_never_auto_seed_dev_samples() {
    let library = include_str!("../../src/app/library.rs");
    for forbidden in ["SeedDevSamples", "dev_samples", "dev-samples"] {
        assert!(
            !library.contains(forbidden),
            "库挂载/切库路径不得引用自动样例种子：{forbidden}"
        );
    }
    for (name, source) in [
        ("bg protocol", include_str!("../../src/bg/protocol.rs")),
        ("bg protocol msgs", include_str!("../../src/bg/protocol_msgs.rs")),
        ("bg library ops", include_str!("../../src/bg/library_ops.rs")),
        ("bg mod", include_str!("../../src/bg/mod.rs")),
        ("bg web ops", include_str!("../../src/bg/web_ops.rs")),
        ("bg cloud triggers", include_str!("../../src/bg/cloud_sync_triggers.rs")),
        ("app messages library", include_str!("../../src/app/messages_library.rs")),
        ("app startup", include_str!("../../src/app/startup.rs")),
        ("app lib", include_str!("../../src/lib.rs")),
        ("devtools state", include_str!("../../src/devtools/state.rs")),
    ] {
        for forbidden in ["SeedDevSamples", "DevSamples", "dev_samples_state", "dev_samples_seed"] {
            assert!(
                !source.contains(forbidden),
                "{name} 仍残留自动样例种子管道：{forbidden}"
            );
        }
    }
    // core API 与 CLI 显式命令保留。
    let core_api = include_str!("../../../core/src/api.rs");
    assert!(core_api.contains("fn dev_samples_seed("));
    let cli = include_str!("../../../cli/src/dev_samples_command.rs");
    assert!(cli.contains("dev-samples"));
    assert!(cli.contains("dev_samples_seed"));

    // 真实后台打开空库：保持 0 条且不生成样例清单。
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("empty-library");
    let bg = crate::bg::Bg::start();
    bg.send(crate::bg::Job::Open { path: root.clone() });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let info = loop {
        match bg.rx.try_recv() {
            Ok(crate::bg::Msg::Opened(Ok(info))) => break info,
            Ok(crate::bg::Msg::Opened(Err(error))) => panic!("打开空库失败：{error}"),
            Ok(_) => {}
            Err(_) => {
                assert!(std::time::Instant::now() < deadline, "打开空库超时");
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
    };
    let backend = bg.shared_backend.lock().unwrap().clone().expect("已打开后端");
    assert_eq!(backend.counts().unwrap().all, 0);
    std::thread::sleep(std::time::Duration::from_millis(120));
    assert_eq!(backend.counts().unwrap().all, 0, "挂载后不得自动补种样例");
    assert!(!fullfold_core::meta_dir(&info.root).join("dev-samples.json").exists());
}

#[test]
fn library_exists_zero_item_directory_disables_create_and_keeps_existing_guard() {
    use crate::state::cloud_sync::cloud_library_choice_availability;
    use fullfold_core::{CloudSyncDirectoryState, CloudSyncTargetInspection};

    let inspection = CloudSyncTargetInspection {
        directory: CloudSyncDirectoryState::LibraryExists,
        library_id: Some("remote_lib".into()),
        active_items: Some(0),
        trashed_items: Some(0),
    };
    let availability = cloud_library_choice_availability(inspection.directory);
    assert!(availability.join, "既有云库只允许加入/合并");
    assert!(!availability.create, "即使 0 条也是既有云库，不能覆盖新建");
    for state in [CloudSyncDirectoryState::Missing, CloudSyncDirectoryState::Empty] {
        let a = cloud_library_choice_availability(state);
        assert!(a.create && !a.join);
    }
    let occupied = cloud_library_choice_availability(CloudSyncDirectoryState::Occupied);
    assert!(!occupied.create && !occupied.join);

    let choose = include_str!("../../src/ui/settings/cloud_sync_choose.rs");
    assert!(choose.contains("directory.map(cloud_library_choice_availability)"));
    assert!(choose.contains("if can_join"));
    assert!(choose.contains("else if can_create && !confirm_create"));
    assert!(choose.contains("if confirm_create"));
    for key in [
        "找到了云端图库 · {} 条",
        "未找到云端图库",
        "云端位置已被占用",
        "返回修改连接",
    ] {
        assert!(crate::i18n::has_key(key), "缺少词典：{key}");
    }
    let flow = include_str!("../../src/app/cloud_sync_flow_actions.rs");
    assert!(flow.contains("if directory_allows_create(inspection.directory)"));
    assert!(flow.contains("当前目录已有云端图库（即使 0 条也是既有云库），不能覆盖新建；请返回上一步更换同步目录/前缀。"));
}

#[test]
fn join_nonempty_library_error_maps_to_friendly_choice_without_masking_real_errors() {
    use crate::state::cloud_sync::{
        CloudSyncPage, JOIN_NONEMPTY_LIBRARY_GUIDANCE, join_nonempty_library_guidance,
        join_nonempty_library_page,
    };

    assert_eq!(
        join_nonempty_library_guidance("只有空图库可以加入已有远端图库"),
        Some(JOIN_NONEMPTY_LIBRARY_GUIDANCE)
    );
    assert_eq!(
        join_nonempty_library_guidance("不支持：只有空图库可以加入已有远端图库"),
        Some(JOIN_NONEMPTY_LIBRARY_GUIDANCE)
    );
    for real in [
        "远端协议版本过高：3",
        "网络请求超时",
        "只有空图库可以加入已有远端图库（附带其他上下文）",
    ] {
        assert_eq!(
            join_nonempty_library_guidance(real),
            None,
            "不得掩盖真正错误：{real}"
        );
    }
    assert_eq!(
        JOIN_NONEMPTY_LIBRARY_GUIDANCE,
        "本机已有内容，请选择合并或另建空图库下载"
    );
    assert!(crate::i18n::has_key(JOIN_NONEMPTY_LIBRARY_GUIDANCE));
    assert_eq!(join_nonempty_library_page(true), CloudSyncPage::LocalChoice);
    assert_eq!(join_nonempty_library_page(false), CloudSyncPage::Form);

    let messages = include_str!("../../src/app/cloud_sync_messages.rs");
    assert!(messages.contains("join_nonempty_library_guidance(&error)"));
    assert!(!messages.contains("join_nonempty_library_guidance(&sanitized_error)"));
    assert!(messages.contains("join_nonempty_library_page(join_context_ok)"));
    assert!(messages.contains("self.cloud_sync.merge_error = Some(message.clone());"));
    assert!(messages.contains("self.cloud_sync_request_local_summary(cx);"));
}

#[test]
fn placeholder_example_fills_only_empty_fields_without_seed_or_library_writes() {
    use crate::state::cloud_sync::apply_form_example;
    use fullfold_core::CloudSyncProvider;

    let mut endpoint = String::new();
    let mut bucket = "keep-bucket".into();
    let mut region = "keep-region".into();
    let mut username = String::new();
    let mut secret = "typed-secret".into();
    let mut prefix = String::new();
    apply_form_example(
        CloudSyncProvider::WebDav,
        &mut endpoint,
        &mut bucket,
        &mut region,
        &mut username,
        &mut secret,
        &mut prefix,
    );
    assert_eq!(endpoint, "https://example.com/dav/");
    assert_eq!(username, "example@example.com");
    assert_eq!(secret, "typed-secret", "已有密码不得被覆盖");
    assert_eq!(prefix, "Fullfold");
    assert_eq!(bucket, "keep-bucket");
    assert_eq!(region, "keep-region");

    let mut endpoint = "https://s3.example.test".into();
    let mut bucket = String::new();
    let mut region = String::new();
    let mut username = String::new();
    let mut secret = String::new();
    let mut prefix = "Team".into();
    apply_form_example(
        CloudSyncProvider::S3,
        &mut endpoint,
        &mut bucket,
        &mut region,
        &mut username,
        &mut secret,
        &mut prefix,
    );
    assert_eq!(endpoint, "https://s3.example.test", "已有地址不得被覆盖");
    assert_eq!(bucket, "example-bucket");
    assert_eq!(region, "example-region");
    assert_eq!(username, "example-key");
    assert_eq!(secret, "example-secret");
    assert_eq!(prefix, "Team", "已有前缀不得被覆盖");

    let onboarding = include_str!("../../src/ui/settings/cloud_sync_onboarding.rs");
    let fill = onboarding
        .split_once("fn cloud_fill_example")
        .expect("填入占位示例实现")
        .1
        .split_once("fn cloud_presets_block")
        .expect("实现边界")
        .0;
    assert!(fill.contains("apply_form_example("));
    for forbidden in [
        "SeedDevSamples",
        "dev_samples",
        "dev-samples",
        "cloud_sync_start_run",
        "cloud_sync_test_connection",
        "save_prefs_for",
        "Job::CloudSync",
    ] {
        assert!(
            !fill.contains(forbidden),
            "填入占位示例不得触发连接/种子/写库：{forbidden}"
        );
    }
    let form = onboarding
        .split_once("pub(super) fn render_cloud_form")
        .expect("连接表单")
        .1;
    let header = form
        .split_once("let header = h_flex()")
        .expect("表单标题")
        .1
        .split_once("let mut fields =")
        .expect("表单字段")
        .0;
    assert!(!header.contains("fill-example"), "填示例按钮不得留在主流程标题栏");
    let presets = onboarding
        .split_once("fn cloud_presets_block")
        .expect("常见服务填法")
        .1;
    assert!(presets.contains("ct(\"填入占位示例\")"));
    assert!(presets.contains("if allow_fill {"));
    assert!(onboarding.contains("self.cloud_presets_block(s, !reconnect, cx)"));
    assert!(crate::i18n::has_key("填入占位示例"));
    assert!(!crate::i18n::has_key("填入示例"));
    for key in [
        "下列常见服务点「使用示例」只填端点和区域；「填入占位示例」只补空白字段，不覆盖已填内容。请按实际服务修改。",
        "下列常见服务点「使用示例」只填地址；「填入占位示例」只补空白字段，不覆盖已填内容。账号和应用密码请按实际服务修改。",
    ] {
        assert!(crate::i18n::has_key(key), "缺少词典：{key}");
    }
}

#[test]
fn cloud_ui_uses_plain_item_counts_and_explains_sync_directory_semantics() {
    for (name, source) in [
        ("cloud_sync", include_str!("../../src/ui/settings/cloud_sync.rs")),
        ("choose", include_str!("../../src/ui/settings/cloud_sync_choose.rs")),
        ("library", include_str!("../../src/ui/settings/cloud_sync_library.rs")),
        ("merge", include_str!("../../src/ui/settings/cloud_sync_merge.rs")),
        ("connected", include_str!("../../src/ui/settings/cloud_sync_connected.rs")),
        ("onboarding", include_str!("../../src/ui/settings/cloud_sync_onboarding.rs")),
        ("summary", include_str!("../../src/ui/settings/cloud_sync_summary.rs")),
    ] {
        assert!(!source.contains("\"活跃"), "{name} 不得再把内部「活跃」词展示给用户");
        assert!(!source.contains("条活跃内容"), "{name} 仍含「条活跃内容」");
    }
    let key = "本机图库：『{}』（{} 条内容）";
    assert!(crate::i18n::has_key(key));
    assert!(!crate::i18n::has_key("本机图库：『{}』（活跃 {} 条）"));
    assert!(!crate::i18n::has_key("本机「{}」已有 {} 条活跃内容{}。可合并或单独下载，原图库保留。"));
    assert!(!crate::i18n::has_key("云端图库有 {} 条{}。本机「{}」有 {} 条活跃内容，回收站 {} 条留在原库。"));
    let choose = include_str!("../../src/ui/settings/cloud_sync_choose.rs");
    assert!(choose.contains("cloud_local_library_block"));
    let library = include_str!("../../src/ui/settings/cloud_sync_library.rs");
    assert!(library.contains("本机「{}」有 {} 条内容"));
    let merge = include_str!("../../src/ui/settings/cloud_sync_merge.rs");
    assert!(merge.contains("不会计入内容"));
    for source in [
        include_str!("../../src/ui/settings/cloud_sync_onboarding.rs"),
        include_str!("../../src/ui/settings/cloud_sync_summary.rs"),
    ] {
        assert!(source.contains("不是本机图库名"));
        assert!(source.contains("不要求和图库同名"));
        assert!(source.contains("已连接后修改它不会搬家"));
    }
    for key in [
        "这是云端存这个图库的文件夹名，不是本机图库名，不要求和图库同名；留空默认 {}。同一账号多个图库请填不同目录；已连接后修改它不会搬家。",
        "这是云端存这个图库的路径前缀，不是本机图库名，不要求和图库同名；留空默认 {}。同一账号多个图库请填不同前缀；已连接后修改它不会搬家。",
        "这里的「同步目录 / 对象前缀」是云端存这个图库的文件夹/路径，不是本机图库名，不要求和图库同名；同一账号多个图库使用不同目录/前缀；已连接后修改它不会搬家。",
    ] {
        assert!(crate::i18n::has_key(key), "缺少词典：{key}");
    }
}

#[test]
fn auto_sync_toggle_and_copy_match_real_behavior() {
    use crate::state::cloud_sync::{auto_toggle_triggers_sync, cloud_idle_status_key};

    assert!(auto_toggle_triggers_sync(true, true));
    assert!(!auto_toggle_triggers_sync(true, false));
    assert!(!auto_toggle_triggers_sync(false, true));
    assert!(!auto_toggle_triggers_sync(false, false));

    let actions = include_str!("../../src/app/cloud_sync_actions.rs");
    let toggle = actions
        .split_once("pub(crate) fn cloud_sync_toggle_auto")
        .expect("自动同步开关")
        .1
        .split_once("pub(crate) fn cloud_sync_push_session")
        .expect("推送会话")
        .0;
    assert!(toggle.contains("let trigger = auto_toggle_triggers_sync(next, active);"));
    assert!(toggle.contains("self.cloud_sync_push_session(trigger, cx);"));
    assert!(!toggle.contains("self.cloud_sync_push_session(false, cx);"));
    assert!(toggle.contains(
        "已开启自动同步：本机改动自动上传；启动或切回应用会立即核对；应用后台运行时约每 2 分钟自动核对云端更新"
    ));

    let auto_idle = "自动同步已开启：本机改动自动上传；启动或切回应用会立即核对；应用后台运行时约每 2 分钟自动核对云端更新";
    assert_eq!(cloud_idle_status_key(true, true, true), auto_idle);
    assert_eq!(cloud_idle_status_key(true, true, false), auto_idle);
    assert_eq!(cloud_idle_status_key(false, true, true), "这台电脑与云端图库已完成最近一轮同步。");
    assert_eq!(cloud_idle_status_key(false, true, false), "当前图库没有待上传的内容。");
    assert_eq!(cloud_idle_status_key(true, false, true), "这台电脑与云端图库已完成最近一轮同步。");

    let status = include_str!("../../src/ui/settings/cloud_sync_status.rs");
    assert!(status.contains("cloud_idle_status_key("));
    assert!(status.contains("label: ct(\"立即同步\")"));
    assert!(status.contains("action: Some(CloudStatusAction::SyncNow)"));
    assert!(status.contains(
        "自动同步已开启；离线期间会保留改动并按有界重试自动续传，回到应用时立即核对。"
    ));
    assert!(!status.contains("联网后会续传"));

    let accurate = "本机改动自动上传；启动或切回应用会立即核对；应用后台运行时约每 2 分钟自动核对云端更新。";
    let connected = include_str!("../../src/ui/settings/cloud_sync_connected.rs");
    let library = include_str!("../../src/ui/settings/cloud_sync_library.rs");
    assert!(connected.contains(accurate));
    assert!(library.contains(accurate));
    let dict = include_str!("../../src/i18n/dict_cloud.rs");
    for key in [
        accurate,
        auto_idle,
        "已开启自动同步：本机改动自动上传；启动或切回应用会立即核对；应用后台运行时约每 2 分钟自动核对云端更新",
        "自动同步已开启；离线期间会保留改动并按有界重试自动续传，回到应用时立即核对。",
    ] {
        assert!(crate::i18n::has_key(key), "缺少词典：{key}");
    }
    for stale in [
        "已开启自动同步：运行期间每两分钟轻查云端",
        "应用运行且电脑唤醒时，每 2 分钟检查当前图库。",
        "应用运行、电脑唤醒时，每 2 分钟检查当前图库的更新。",
        "自动同步已开启，联网后会续传。",
        "需先允许系统安全保存凭据。开启后合并本机改动，启动或切回时检查，运行期间每两分钟轻查云端；断线有界重试。",
        "开启后合并本机改动，启动或切回时检查，运行期间每两分钟轻查云端；断线有界重试。",
    ] {
        assert!(!crate::i18n::has_key(stale), "旧误导文案仍在词典：{stale}");
        assert!(!dict.contains(stale), "旧误导文案仍在词典源码：{stale}");
        assert!(
            !actions.contains(stale)
                && !connected.contains(stale)
                && !library.contains(stale)
                && !status.contains(stale)
        );
    }
}

#[test]
fn cloud_picker_name_generation_and_location_target_are_safe_and_distinct() {
    use crate::state::cloud_sync::{
        MAX_NEW_CLOUD_NAME_BYTES, cloud_new_library_location, sanitize_cloud_library_name,
        target_with_cloud_location,
    };

    assert_eq!(sanitize_cloud_library_name("  My / Library?  "), "My Library");
    assert_eq!(sanitize_cloud_library_name("a\\b:c*d\"e<f>g|h"), "a b c d e f g h");
    assert_eq!(sanitize_cloud_library_name(" .hidden. "), "hidden");
    assert_eq!(sanitize_cloud_library_name(".."), "Fullfold");
    assert_eq!(sanitize_cloud_library_name("\n\t"), "Fullfold");
    let long = "图".repeat(120);
    let cleaned = sanitize_cloud_library_name(&long);
    assert!(cleaned.len() <= MAX_NEW_CLOUD_NAME_BYTES, "{}", cleaned.len());
    assert!(cleaned.len() <= 96);
    assert_eq!(cloud_new_library_location("Archive", 0), "Archive");
    assert_eq!(cloud_new_library_location("Archive", 1), "Archive-2");
    assert_eq!(cloud_new_library_location("  bad/name  ", 2), "bad name-3");
    let long_with_suffix = cloud_new_library_location(&long, 20);
    assert!(long_with_suffix.len() <= 128, "WebDAV 128 字节上限内");

    let base = CloudSyncTarget {
        provider: CloudSyncProvider::WebDav,
        endpoint: "https://example.test/dav/".into(),
        bucket: String::new(),
        region: "auto".into(),
        prefix: "Fullfold".into(),
        path_style: None,
        username: "alice".into(),
        secret: "example-secret".into(),
        session_token: Some("token".into()),
    };
    let picked = target_with_cloud_location(&base, "团队库");
    assert_eq!(picked.prefix, "团队库");
    assert_eq!(picked.endpoint, base.endpoint, "WebDAV 服务地址保持根路径，由核心拼目录");
    assert_eq!(picked.username, base.username);
    assert_eq!(picked.secret, base.secret);
    assert_eq!(picked.session_token, base.session_token);
    let root = target_with_cloud_location(&base, "");
    assert_eq!(root.prefix, "");
}

#[test]
fn cloud_sync_picker_and_provider_hints_contract() {
    let ui = include_str!("../../src/ui/settings/cloud_sync.rs");
    let onboarding = include_str!("../../src/ui/settings/cloud_sync_onboarding.rs");
    let picker = include_str!("../../src/ui/settings/cloud_sync_picker.rs");
    let choose = include_str!("../../src/ui/settings/cloud_sync_choose.rs");
    let flow_picker = include_str!("../../src/app/cloud_sync_flow_picker.rs");
    let messages = include_str!("../../src/app/cloud_sync_messages_picker.rs");
    let messages_parent = include_str!("../../src/app/cloud_sync_messages.rs");

    assert!(ui.contains("CloudSyncPage::PickLibrary => self.render_cloud_pick_library"));
    assert!(ui.contains("云端目录：服务地址根目录"));
    assert!(ui.contains("存储桶：{} · 根目录"));
    assert!(picker.contains("cloud_sync_pick_library"));
    assert!(picker.contains("cloud_sync_choose_new_library"));
    assert!(picker.contains("library_list_pending"));
    assert!(picker.contains("library_list_error"));
    assert!(picker.contains("cloud_sync_retry_list"));
    assert!(picker.contains("list.truncated"));
    assert!(picker.contains("云端图库列表未列全"));
    assert!(picker.contains("不直接新建"));
    assert!(picker.contains("看不到列表不代表没有云端图库"));
    assert!(picker.contains("只读查看服务地址或存储桶下一层"));
    assert!(picker.contains("不会递归，也不会写入云端"));
    assert!(picker.contains("cloud_sync_cancel_list_pending"));
    assert!(picker.contains("set:conn:cloud:pick-lib:"));
    assert!(picker.contains("set:conn:cloud:pick-new"));
    assert!(choose.contains("cloud_library_location_text"));
    assert!(choose.contains("selected_library"));
    assert!(choose.contains("generated_location"));
    assert!(choose.contains("cloud_sync_choose_back"));
    assert!(flow_picker.contains("cloud_sync_verified_target"));
    assert!(flow_picker.contains("cloud_sync_connection_base_matches"));
    let flow_actions = include_str!("../../src/app/cloud_sync_flow_actions.rs");
    let flow_merge = include_str!("../../src/app/cloud_sync_flow_merge.rs");
    let download = include_str!("../../src/app/cloud_sync_download.rs");
    assert!(flow_actions.contains("cloud_sync_start_run_expected("));
    assert!(flow_actions.contains("pending_cloud_join_expected"));
    assert!(flow_merge.contains("expected_library_id"));
    assert!(download.contains("pending_cloud_join_expected"));
    assert!(messages.contains("cloud_sync_handle_inspect_done"));
    let shell = include_str!("../../src/ui/settings/shell.rs");
    assert!(shell.contains("cloud_sync_picker_back(window, cx)"));
    assert!(picker.contains("cloud_sync_cancel_list_pending"));
    let runner = include_str!("../../src/bg/cloud_sync_runner.rs");
    assert!(runner.contains("cloud_sync_run_expected_library"));
    assert!(runner.contains("cloud_sync_merge_preview_expected_library"));
    assert!(messages.contains("CloudInspectPurpose::PickExisting"));
    assert!(messages.contains("CloudInspectPurpose::CreateGenerated"));
    assert!(messages_parent.contains("CloudSyncLibraryListDone"));
    assert!(messages.contains("cloud_sync_retry_create_candidate"));
    assert!(messages.contains("云端图库已变化，请返回重新选择"));

    assert!(onboarding.contains("高级 / 手动指定云端位置"));
    assert!(onboarding.contains("cloud_provider_help_block"));
    assert!(onboarding.contains("cloud_advanced_location_block"));
    let hints = include_str!("../../src/ui/settings/cloud_sync_provider_hints.rs");
    assert!(hints.contains("JIANGGUOYUN_HELP_URL"));
    assert!(hints.contains("https://help.jianguoyun.com/?p=2064"));
    assert!(hints.contains("https://developers.cloudflare.com/r2/get-started/s3/"));
    assert!(hints.contains("账号与安全选项 → 第三方应用管理 → 添加应用密码"));
    assert!(hints.contains("Object Read & Write"));
    assert!(hints.contains("不需要 Session Token"));
    assert!(onboarding.contains("坚果云"));
    assert!(onboarding.contains("https://dav.jianguoyun.com/dav/"));
    assert!(onboarding.contains("Cloudflare R2"));
    assert!(onboarding.contains("\"auto\""));
    assert!(
        !onboarding.contains("r2.cloudflarestorage.com"),
        "R2 预设只带 auto 区域，不把占位端点当真实地址"
    );
    for key in [
        "「使用示例」只填区域；R2 端点留空，请从 Dashboard 复制实际 S3 API 地址；「填入占位示例」只补空白字段，不覆盖已填内容。",
        "用 Cloudflare R2？按 Dashboard → R2 → 存储桶 → S3 API 地址 复制实际端点；再到「管理 API 令牌 → Object Read & Write」新建令牌，复制 Access Key ID 与 Secret Access Key。区域保持 auto。通用 S3 的区域按服务商提供填写；不需要 Session Token 或额外的 Fullfold ID。",
    ] {
        assert!(crate::i18n::has_key(key), "缺少词典：{key}");
    }
    let mut endpoint = "https://old.example.test".to_string();
    let mut region = String::new();
    crate::state::cloud_sync::apply_form_provider_preset(&mut endpoint, &mut region, "", Some("auto"));
    assert_eq!(endpoint, "https://old.example.test", "R2 预设不覆盖端点");
    assert_eq!(region, "auto");
    assert!(!onboarding.contains("会话令牌（可选）"));

    for key in [
        "云端目录：服务地址根目录",
        "存储桶：{} · 根目录",
        "高级 / 手动指定云端位置",
        "正在读取云端图库列表…",
        "只读查看服务地址或存储桶下一层；不会递归，也不会写入云端。",
        "无法读取云端图库列表",
        "看不到列表不代表没有云端图库。请检查账号权限或连接；也可以展开高级手动指定已知位置。",
        "云端图库列表未列全",
        "只显示了一部分结果，可能还有未列出的云端图库。为避免重复建库，这里不直接新建；可重试，或用高级手动指定云端位置。",
        "连接并检查指定位置",
        "返回重新选择",
        "已选择云端图库「{}」",
        "正在只读确认云端位置…",
        "用坚果云？账号填登录邮箱；应用密码在网页端「账号与安全选项 → 第三方应用管理 → 添加应用密码」生成。",
        "查看坚果云应用密码说明",
        "查看 R2 S3 接入说明",
    ] {
        assert!(crate::i18n::has_key(key), "缺少词典：{key}");
    }
}

#[test]
fn webdav_root_location_copy_paste_and_explicit_root_option_preserve_legacy_default() {
    use crate::state::cloud_sync::CloudSyncLocation;

    let location = CloudSyncLocation::new(
        CloudSyncProvider::WebDav,
        "https://example.test/dav/",
        "",
        "",
        "",
    );
    let copied = location.encode().expect("WebDAV 根库位置必须可复制");
    assert!(
        copied.contains(r#"["webdav","https://example.test/dav/",""]"#),
        "复制内容应明确保留空 directory：{copied}"
    );
    let decoded = CloudSyncLocation::decode(&copied).expect("显式空 directory 应可粘贴");
    let mut state = CloudSyncState::default();
    state.username = "old-user".into();
    state.secret = "old-secret".into();
    decoded.apply_to(&mut state);
    assert_eq!(state.provider, CloudSyncProvider::WebDav);
    assert_eq!(state.prefix, "");
    assert!(state.manual_exact_root, "空 directory 粘贴必须进入显式根目录模式");
    assert!(state.manual_location);
    assert!(state.advanced_open);
    assert!(state.username.is_empty() && state.secret.is_empty());
    state.endpoint = "https://example.test/dav/".into();
    state.username = "alice".into();
    state.secret = "example-password".into();
    assert_eq!(
        state.build_target().unwrap().prefix,
        "",
        "显式根目录模式构建空前缀目标"
    );
    state.manual_exact_root = false;
    assert_eq!(
        state.build_target().unwrap().prefix,
        "Fullfold",
        "取消显式根目录后，旧空字段默认 Fullfold 保持不变"
    );
    // 普通空字段（未显式勾选/粘贴）仍是历史默认 Fullfold。
    let mut legacy = CloudSyncState::default();
    legacy.endpoint = "https://example.test/dav/".into();
    legacy.username = "alice".into();
    legacy.secret = "example-password".into();
    legacy.prefix.clear();
    assert_eq!(legacy.build_target().unwrap().prefix, "Fullfold");

    let onboarding = include_str!("../../src/ui/settings/cloud_sync_onboarding.rs");
    let hints = include_str!("../../src/ui/settings/cloud_sync_provider_hints.rs");
    assert!(onboarding.contains("cloud_provider_help_block"));
    assert!(hints.contains("https://help.jianguoyun.com/?p=2064"));
    assert!(hints.contains("https://developers.cloudflare.com/r2/get-started/s3/"));
    assert!(hints.contains("账号与安全选项 → 第三方应用管理 → 添加应用密码"));
    assert!(hints.contains("Object Read & Write"));
    assert!(hints.contains("不需要 Session Token"));
    assert!(onboarding.contains("set:conn:cloud:advanced-root"));
    assert!(onboarding.contains("使用服务地址根目录"));
    assert!(onboarding.contains("cloud_sync.manual_exact_root = next"));
    assert!(onboarding.contains("this.cloud_sync.prefix.clear()"));
    for key in [
        "使用服务地址根目录",
        "服务地址本身就是一份 Fullfold 云端图库（旧版直接放在根目录）时勾选；不必填写同步目录名。",
    ] {
        assert!(crate::i18n::has_key(key), "缺少词典：{key}");
    }
}
