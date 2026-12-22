//! 启动闪退兜底与可选上报回归（由 `crash_report.rs` 挂载）。

use super::*;
use crate::feedback::{
    CreateFeedbackRequest, CreatedFeedback, FeedbackApi, FeedbackDetail, FeedbackError,
    FeedbackKind, MAX_DESCRIPTION_CHARS,
};
use std::sync::Mutex;

fn sample_record() -> CrashRecord {
    CrashRecord {
        app_version: "0.1.8".to_string(),
        os_version: "Windows 11".to_string(),
        thread: "main".to_string(),
        location: "crates/app/src/ui/foo.rs:12:3".to_string(),
        sanitized_message: "boom".to_string(),
        timestamp: "2026-12-22T00:00:00Z".to_string(),
    }
}

fn scrub_ctx() -> ScrubContext {
    ScrubContext {
        home_paths: vec!["C:\\Users\\alice".to_string(), "/home/alice".to_string()],
        user_names: vec!["alice".to_string()],
        extra_paths: vec!["D:\\Fullfold\\Library".to_string()],
    }
}

struct MockApi {
    mode: MockMode,
    seen: Mutex<Vec<CreateFeedbackRequest>>,
}

enum MockMode {
    Ok,
    Network,
    Rejected,
    NotConfigured,
}

impl FeedbackApi for MockApi {
    fn create(&self, request: &CreateFeedbackRequest) -> std::result::Result<CreatedFeedback, FeedbackError> {
        self.seen.lock().unwrap().push(request.clone());
        match self.mode {
            MockMode::Ok => Ok(CreatedFeedback {
                number: 42,
                token: "tok_example".to_string(),
                tracking_id: Some("trk_example".to_string()),
            }),
            MockMode::Network => Err(FeedbackError::Network),
            MockMode::Rejected => Err(FeedbackError::Rejected("bad".to_string())),
            MockMode::NotConfigured => Err(FeedbackError::NotConfigured),
        }
    }

    fn status(&self, _number: u64, _token: &str) -> std::result::Result<FeedbackDetail, FeedbackError> {
        Err(FeedbackError::Network)
    }

    fn image(&self, _url: &str, _token: &str) -> std::result::Result<Vec<u8>, FeedbackError> {
        Err(FeedbackError::Network)
    }
}

#[::core::prelude::v1::test]
fn sanitize_message_removes_paths_usernames_env_vars_and_filenames() {
    let ctx = scrub_ctx();
    let raw = "读取 C:\\Users\\alice\\Pictures\\holiday.jpg 失败；\
用户 alice 的 /home/alice/notes/secret.md 损坏；\
图库 D:\\Fullfold\\Library\\2026\\cap_1\\item.json 打不开；\
$HOME_SECRET 与 API_TOKEN=abc123 已设置；~/.ssh/id_rsa 与 D:/data/x.pdf 不可读；\
正文 snippet vac_notes.md 泄露";
    let out = sanitize_message(raw, &ctx);
    for leak in [
        "alice",
        "holiday.jpg",
        "secret.md",
        "item.json",
        "vac_notes.md",
        "API_TOKEN",
        "abc123",
        "HOME_SECRET",
        "id_rsa",
        "x.pdf",
        "D:\\Fullfold",
        "D:/data",
        "Pictures",
        "/home/",
        "C:\\Users",
    ] {
        assert!(!out.contains(leak), "脱敏残留 {leak}: {out}");
    }
    assert!(out.contains("<path>"), "out={out}");
    assert!(out.contains("<user>"), "out={out}");
    assert!(out.contains("<file>"), "out={out}");
    assert!(out.contains("<env>"), "out={out}");
}

#[::core::prelude::v1::test]
fn sanitize_message_is_case_insensitive_for_paths_and_caps_length() {
    let ctx = scrub_ctx();
    let out = sanitize_message("load c:\\users\\ALICE\\photo.PNG ok", &ctx);
    assert!(!out.to_ascii_lowercase().contains("alice"));
    assert!(!out.to_ascii_lowercase().contains("photo.png"));

    let long = format!("head {} tail", "字".repeat(5000));
    let capped = sanitize_message(&long, &ctx);
    assert!(capped.chars().count() <= MAX_MESSAGE_CHARS);
    assert!(capped.ends_with('…'));
    assert_eq!(capped.chars().count(), MAX_MESSAGE_CHARS);
}

#[::core::prelude::v1::test]
fn sanitize_location_keeps_only_relative_source_locations() {
    assert_eq!(
        sanitize_location("crates/app/src/ui/foo.rs:12:3"),
        "crates/app/src/ui/foo.rs:12:3"
    );
    assert_eq!(
        sanitize_location("C:\\Users\\alice\\project\\crates\\app\\src\\foo.rs:1:2"),
        "crates/app/src/foo.rs:1:2"
    );
    assert_eq!(sanitize_location("C:\\Users\\alice\\Pictures\\a.jpg"), "<redacted>");
    assert_eq!(sanitize_location("/home/alice/notes/secret.md"), "<redacted>");
    assert_eq!(sanitize_location("/tmp/example/file.rs"), "<redacted>");
    assert_eq!(sanitize_location("../private/key.txt"), "<redacted>");
    assert_eq!(sanitize_location("<unknown>"), "<unknown>");
    assert_eq!(sanitize_location(""), "<unknown>");
}

#[::core::prelude::v1::test]
fn sanitize_thread_keeps_safe_chars_and_limits() {
    assert_eq!(sanitize_thread("main"), "main");
    assert_eq!(sanitize_thread("worker 1"), "worker_1");
    assert_eq!(sanitize_thread(""), "<unnamed>");
    let long = "a".repeat(200);
    assert_eq!(sanitize_thread(&long).chars().count(), MAX_THREAD_CHARS);
}

#[::core::prelude::v1::test]
fn crash_json_contains_only_six_fields_and_keeps_latest_on_overwrite() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("logs");
    let first = sample_record();
    write_last_crash_at(&dir, &first).unwrap();

    let json: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join(CRASH_FILE)).unwrap()).unwrap();
    let keys: Vec<&str> = json.as_object().unwrap().keys().map(String::as_str).collect();
    let mut sorted = keys.clone();
    sorted.sort_unstable();
    assert_eq!(
        sorted,
        vec![
            "app_version",
            "location",
            "os_version",
            "sanitized_message",
            "thread",
            "timestamp"
        ]
    );
    let loaded = read_last_crash_at(&dir).unwrap();
    assert_eq!(loaded, first);

    // 连续崩溃只保留最近一次（Windows 覆盖已有文件也必须成功）。
    let second = CrashRecord {
        sanitized_message: "second".to_string(),
        ..first.clone()
    };
    write_last_crash_at(&dir, &second).unwrap();
    let json: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join(CRASH_FILE)).unwrap()).unwrap();
    assert_eq!(json["sanitized_message"], "second");
    assert_eq!(read_last_crash_at(&dir).unwrap().sanitized_message, "second");
}

#[::core::prelude::v1::test]
fn normal_session_has_no_false_positive_and_removes_sentinel() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("logs");

    // 首次启动：没有残留标记，零误报；写入本次哨兵。
    assert!(begin_session_with(&dir, "0.1.8", "Windows 11", "T1").is_none());
    assert!(dir.join(SENTINEL_FILE).is_file());
    // 正常退出删除哨兵。
    end_session(&dir);
    assert!(!dir.join(SENTINEL_FILE).exists());
    // 下次启动：上次正常退出，零误报。
    assert!(begin_session_with(&dir, "0.1.8", "Windows 11", "T2").is_none());
    end_session(&dir);

    // 再次幂等删除不报错，残留哨兵/崩溃文件会触发下次启动提示。
    end_session(&dir);
    fs::write(dir.join(SENTINEL_FILE), b"pid=1").unwrap();
    let residual = begin_session_with(&dir, "0.1.8", "Windows 11", "T3").unwrap();
    assert_eq!(residual.location, "<unknown>");
    assert!(!dir.join(CRASH_FILE).exists(), "残留哨兵消费后清理");
    assert!(dir.join(SENTINEL_FILE).is_file(), "开始新会话重新写哨兵");
    end_session(&dir);
}

#[::core::prelude::v1::test]
fn last_crash_file_takes_priority_over_sentinel_and_is_consumed() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("logs");
    write_last_crash_at(&dir, &sample_record()).unwrap();
    fs::write(dir.join(SENTINEL_FILE), b"pid=1").unwrap();

    let pending = begin_session_with(&dir, "0.1.8", "Windows 11", "T1").unwrap();
    assert_eq!(pending.location, "crates/app/src/ui/foo.rs:12:3");
    assert!(!dir.join(CRASH_FILE).exists(), "已展示的崩溃摘要从待报标记清除");
    assert!(dir.join(SENTINEL_FILE).is_file());
    // 下一次正常启动不再重复弹。
    end_session(&dir);
    assert!(begin_session_with(&dir, "0.1.8", "Windows 11", "T2").is_none());

    // 损坏的崩溃文件仍给温和通用摘要，而不是崩溃或误报路径。
    fs::write(dir.join(CRASH_FILE), b"{not json").unwrap();
    let generic = begin_session_with(&dir, "0.1.8", "Windows 11", "T3").unwrap();
    assert_eq!(generic.app_version, "0.1.8");
    assert!(generic.sanitized_message.contains("内容不可读"));
    end_session(&dir);
}

#[::core::prelude::v1::test]
fn pending_roundtrip_and_clear_last_crash() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("logs");
    store_pending(Some(sample_record()));
    assert_eq!(take_pending(), Some(sample_record()));
    assert_eq!(take_pending(), None, "取走后不重复弹卡");
    store_pending(None);
    assert_eq!(take_pending(), None);

    write_last_crash_at(&dir, &sample_record()).unwrap();
    clear_last_crash(&dir);
    assert!(!dir.join(CRASH_FILE).exists());
}

#[::core::prelude::v1::test]
fn route_b_description_uses_bug_kind_crash_prefix_and_empty_screenshots() {
    let record = sample_record();
    let request = build_feedback_request(&record);
    assert_eq!(request.kind, FeedbackKind::Bug);
    assert_eq!(request.kind.as_str(), "bug");
    assert!(request.screenshots.is_empty(), "崩溃上报不带截图");
    let first_line = request.description.lines().next().unwrap();
    assert!(first_line.starts_with("[Crash]"), "first_line={first_line}");
    assert!(first_line.len() <= 72 + 32, "Worker 标题取首行：{first_line}");
    assert!(request.description.contains("软件版本：0.1.8"));
    assert!(request.description.contains("系统版本：Windows 11"));
    assert!(request.description.contains("crates/app/src/ui/foo.rs:12:3"));
    validate_request(&request).unwrap();
    assert!(crash_description(&record).chars().count() <= MAX_DESCRIPTION_CHARS);
}

#[::core::prelude::v1::test]
fn submit_crash_success_failure_and_offline_are_reported_without_local_tracking() {
    let record = sample_record();
    let ok = MockApi {
        mode: MockMode::Ok,
        seen: Mutex::new(Vec::new()),
    };
    let created = submit_crash_via(&ok, &record).unwrap();
    assert_eq!(created.number, 42);
    let seen = ok.seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].kind, FeedbackKind::Bug);
    assert!(seen[0].description.starts_with("[Crash]"));
    assert!(seen[0].screenshots.is_empty());
    drop(seen);

    for (mode, expected_key) in [
        (MockMode::Network, FeedbackError::Network.message_key()),
        (MockMode::NotConfigured, FeedbackError::NotConfigured.message_key()),
        (MockMode::Rejected, FeedbackError::Rejected(String::new()).message_key()),
    ] {
        let api = MockApi {
            mode,
            seen: Mutex::new(Vec::new()),
        };
        let err = submit_crash_via(&api, &record).unwrap_err();
        assert_eq!(err.message_key(), expected_key);
    }

    // 提交路径不写入本地「我的反馈」追踪列表（只走 feedback API）。
    let actions = include_str!("../../src/app/crash_actions.rs");
    for forbidden in [
        "FeedbackStore",
        "feedback_store",
        "save_record",
        "STORE_FILE",
        "feedback.json",
    ] {
        assert!(!actions.contains(forbidden), "崩溃上报不得污染本地反馈列表：{forbidden}");
    }
    assert!(actions.contains("default_feedback_api"));
    assert!(actions.contains("crash_notice_send"));
}

#[::core::prelude::v1::test]
fn sanitize_message_scrubs_unknown_extensions_space_dirs_uris_and_tilde_paths() {
    let ctx = scrub_ctx();
    let cases = [
        (
            "读取 C:\\Users\\alice\\Pictures\\secret.db 失败",
            vec!["alice", "Users", "Pictures", "secret.db"],
        ),
        (
            "读取 C:\\Users\\alice\\My Secret Folder\\unknown.xyz 失败",
            vec!["alice", "My Secret Folder", "unknown.xyz"],
        ),
        (
            "读取 C:\\Users\\alice\\my secret folder\\file.bin 失败",
            vec!["alice", "my secret", "folder", "file.bin"],
        ),
        (
            "打开 /Users/alice/Library/Application Support/Fullfold/My Vault/secret.db 失败",
            vec!["alice", "Application Support", "My Vault", "secret.db"],
        ),
        (
            "读取 /home/alice/Downloads/archive.tar.gz 失败",
            vec!["alice", "Downloads", "archive.tar.gz"],
        ),
        (
            "读取 /private/var/folders/ab/cd/My Private File.weird 失败",
            vec!["private/var", "My Private File", "File.weird"],
        ),
        (
            "读取 ~/Documents/Secret Files/notes.unknown 失败",
            vec!["Documents", "Secret Files", "notes.unknown"],
        ),
        (
            "读取 at~/.ssh/id_rsa 失败",
            vec!["id_rsa", ".ssh"],
        ),
        (
            "打开 file:///Users/alice/My%20Vault/secret.db 失败",
            vec!["alice", "Users", "My%20Vault", "secret.db", "file://"],
        ),
        (
            "读取 <path>\\Pictures\\secret.db 失败",
            vec!["Pictures", "secret.db", "\\\\"],
        ),
        (
            "图库 D:\\Fullfold\\Library\\2026\\cap_1\\item.json 无法打开",
            vec!["Fullfold", "Library", "item.json", "cap_1"],
        ),
        (
            "失败：/Users/alice/a.xyz，/home/alice/b.unknown；~/c.weird。",
            vec!["alice", "a.xyz", "b.unknown", "c.weird"],
        ),
    ];
    for (raw, leaks) in cases {
        let out = sanitize_message(raw, &ctx);
        assert!(out.contains("<path>"), "必须产生路径占位：raw={raw} out={out}");
        assert!(out.contains("失败") || out.contains("打开") || out.contains("无法打开"), "应保留非敏感正文：out={out}");
        for leak in leaks {
            assert!(!out.contains(leak), "脱敏残留 {leak}: raw={raw} out={out}");
        }
        assert!(!out.contains("alice"), "用户名不得残留：out={out}");
    }
}

#[::core::prelude::v1::test]
fn sanitize_message_scrubs_chinese_usernames_titles_and_keeps_relative_source() {
    let ctx = ScrubContext {
        home_paths: vec!["D:\\Data\\王小美".to_string()],
        user_names: vec!["王小美".to_string(), "私密图库".to_string()],
        extra_paths: Vec::new(),
    };
    let raw = "用户 王小美 读取 D:\\Data\\王小美\\图片\\秘密.db 失败；\
打开图库 私密图库 失败；源码 crates/app/src/ui/foo.rs:12:3 仍保留；独立 secret.db 也清理";
    let out = sanitize_message(raw, &ctx);
    for leak in ["王小美", "图片", "秘密.db", "私密图库", "secret.db", "Data"] {
        assert!(!out.contains(leak), "脱敏残留 {leak}: {out}");
    }
    assert!(out.contains("<user>"), "out={out}");
    assert!(out.contains("<path>"), "out={out}");
    assert!(out.contains("crates/app/src/ui/foo.rs:12:3"), "必须保留相对源码位置：{out}");
    let standalone = sanitize_message("文件 secret.db 无法读取", &ctx);
    assert!(!standalone.contains("secret.db"), "out={standalone}");
    assert!(standalone.contains("<file>"), "out={standalone}");
}

#[::core::prelude::v1::test]
fn library_title_registration_is_scrubbed_from_runtime_context() {
    set_library_path(Some(std::path::PathBuf::from("/example/private-vault-root")));
    set_library_title(Some("Private Vault Title".to_string()));
    let ctx = current_scrub_context();
    let out = sanitize_message(
        "打开图库 Private Vault Title 失败 /example/private-vault-root/2026/a.unknown",
        &ctx,
    );
    assert!(!out.contains("Private Vault Title"), "out={out}");
    assert!(!out.contains("private-vault-root"), "out={out}");
    assert!(!out.contains("a.unknown"), "out={out}");
    set_library_title(None);
    set_library_path(None);
}
