//! 跨语言协议向量对齐：直接读取 `services/cloud-sync-worker/shared/vectors.json`，
//! 逐条校验 Rust 协议类型、对象键映射、规范 JSON 字节/哈希与 SelfHosted 错误分类，
//! 防止客户端与服务端契约漂移。

use fullfold_core::sync::{
    classify_selfhost_error, sha256_hex, verify_object_for_key, Commit, FileIndex, Head, ObjectKey,
    RemoteError, RemoteErrorKind, SyncBackend, Tree, SELFHOST_PROTOCOL,
};

const VECTORS_JSON: &str = include_str!("../../../services/cloud-sync-worker/shared/vectors.json");

fn vectors() -> serde_json::Value {
    serde_json::from_str(VECTORS_JSON).expect("解析 shared/vectors.json")
}

fn decode_hex(hex: &str) -> Vec<u8> {
    assert!(hex.len() % 2 == 0, "hex 长度必须为偶数");
    (0..hex.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&hex[index..index + 2], 16).expect("合法 hex"))
        .collect()
}

fn field<'a>(value: &'a serde_json::Value, key: &str, context: &str) -> &'a serde_json::Value {
    value
        .get(key)
        .unwrap_or_else(|| panic!("{context} 缺少字段 {key}"))
}

fn str_field<'a>(value: &'a serde_json::Value, key: &str, context: &str) -> &'a str {
    field(value, key, context)
        .as_str()
        .unwrap_or_else(|| panic!("{context} 的 {key} 必须是字符串"))
}

#[test]
fn sync_vectors_sha256_matches_rust_helper() {
    let data = vectors();
    assert_eq!(
        field(&data, "protocol", "vectors").as_str(),
        Some(SELFHOST_PROTOCOL)
    );
    let entries = field(&data, "sha256", "vectors")
        .as_array()
        .expect("sha256 必须是数组");
    assert!(entries.len() >= 3, "sha256 向量至少 3 条");
    for entry in entries {
        let name = str_field(entry, "name", "sha256 向量");
        let input = str_field(entry, "input_utf8", name);
        let expected = str_field(entry, "sha256", name);
        assert_eq!(
            sha256_hex(input.as_bytes()),
            expected,
            "sha256 向量 {name} 不一致"
        );
    }
}

#[test]
fn sync_vectors_object_keys_match_rust_object_key() {
    let data = vectors();
    let entries = field(&data, "object_keys", "vectors")
        .as_array()
        .expect("object_keys 必须是数组");
    assert!(entries.len() >= 5, "object_keys 向量至少 5 条");
    for entry in entries {
        let kind = str_field(entry, "kind", "object_keys 向量");
        let prefix = str_field(entry, "prefix", kind);
        let sha = str_field(entry, "key_sha256", kind);
        let path = str_field(entry, "path", kind);
        assert_eq!(kind, prefix, "object_keys 向量 {kind} 前缀不一致");
        let key = match kind {
            "o" => ObjectKey::Blob(sha.to_string()),
            "c" => ObjectKey::Chunk(sha.to_string()),
            "i" => ObjectKey::FileIndex(sha.to_string()),
            "t" => ObjectKey::Tree(sha.to_string()),
            "m" => ObjectKey::Commit(sha.to_string()),
            other => panic!("未知对象键前缀：{other}"),
        };
        assert!(key.validate().is_ok(), "合法对象键必须通过 validate：{path}");
        assert_eq!(key.sha(), sha, "对象键 {path} 的 sha 不一致");
        assert_eq!(key.relative_path(), path, "对象键 {path} 的路径不一致");
        assert_eq!(ObjectKey::parse_relative(path).unwrap(), key);
    }
}

#[test]
fn sync_vectors_objects_match_rust_protocol_types() {
    let data = vectors();
    let entries = field(&data, "objects", "vectors")
        .as_array()
        .expect("objects 必须是数组");
    assert!(entries.len() >= 6, "objects 向量至少 6 条");
    for entry in entries {
        let name = str_field(entry, "name", "objects 向量");
        let kind = str_field(entry, "kind", name);
        let expected_hex = decode_hex(str_field(entry, "canonical_bytes_hex", name));
        let expected_canonical_sha = str_field(entry, "canonical_sha256", name);
        let expected_json = field(entry, "canonical_json", name);
        let object_key = field(entry, "object_key", name);
        let key_sha = field(entry, "key_sha256", name);

        // 用 Rust 协议类型重建规范字节与对象键。
        let (bytes, built_key) = match kind {
            "o" | "c" => {
                assert!(expected_json.is_null(), "{name} 原始字节对象不应有 canonical_json");
                let bytes = str_field(entry, "bytes_utf8", name).as_bytes().to_vec();
                let sha = str_field(entry, "key_sha256", name);
                let key = if kind == "o" {
                    ObjectKey::Blob(sha.to_string())
                } else {
                    ObjectKey::Chunk(sha.to_string())
                };
                (bytes, key)
            }
            "i" => {
                let index: FileIndex = serde_json::from_value(field(entry, "value", name).clone())
                    .unwrap_or_else(|error| panic!("{name} 反序列化 FileIndex 失败：{error}"));
                index
                    .validate()
                    .unwrap_or_else(|error| panic!("{name} FileIndex 校验失败：{error}"));
                let bytes = index.canonical_bytes();
                assert_eq!(
                    str_field(entry, "key_sha256", name),
                    index.sha256,
                    "{name} FileIndex 对象键必须是整文件 sha256"
                );
                // FileIndex 以整文件 sha 为键，规范字节哈希可与键不同。
                assert_eq!(index.sha256, str_field(entry, "key_sha256", name));
                (bytes, ObjectKey::FileIndex(index.sha256.clone()))
            }
            "t" => {
                let tree: Tree = serde_json::from_value(field(entry, "value", name).clone())
                    .unwrap_or_else(|error| panic!("{name} 反序列化 Tree 失败：{error}"));
                tree.validate()
                    .unwrap_or_else(|error| panic!("{name} Tree 校验失败：{error}"));
                let bytes = tree.canonical_bytes();
                (bytes, ObjectKey::Tree(tree.sha()))
            }
            "m" => {
                let commit: Commit = serde_json::from_value(field(entry, "value", name).clone())
                    .unwrap_or_else(|error| panic!("{name} 反序列化 Commit 失败：{error}"));
                commit
                    .validate()
                    .unwrap_or_else(|error| panic!("{name} Commit 校验失败：{error}"));
                let bytes = commit.canonical_bytes();
                (bytes, ObjectKey::Commit(commit.sha()))
            }
            "head" => {
                let head: Head = serde_json::from_value(field(entry, "value", name).clone())
                    .unwrap_or_else(|error| panic!("{name} 反序列化 Head 失败：{error}"));
                head.validate()
                    .unwrap_or_else(|error| panic!("{name} Head 校验失败：{error}"));
                assert!(object_key.is_null(), "{name} Head 不应有 object_key");
                assert!(key_sha.is_null(), "{name} Head 不应有 key_sha256");
                let bytes = head.to_json_bytes();
                assert_eq!(decode_hex(str_field(entry, "canonical_bytes_hex", name)), bytes);
                assert_eq!(
                    str_field(entry, "canonical_json", name),
                    String::from_utf8(bytes.clone()).unwrap(),
                    "{name} Head 规范 JSON 文本不一致"
                );
                assert_eq!(
                    sha256_hex(&bytes),
                    expected_canonical_sha,
                    "{name} Head 规范字节哈希不一致"
                );
                continue;
            }
            other => panic!("{name} 未知对象类型：{other}"),
        };

        assert_eq!(bytes, expected_hex, "{name} 规范字节不一致");
        assert_eq!(
            sha256_hex(&bytes),
            expected_canonical_sha,
            "{name} canonical_sha256 不一致"
        );
        if let Some(json) = expected_json.as_str() {
            assert_eq!(
                json,
                String::from_utf8(bytes.clone()).unwrap(),
                "{name} canonical_json 文本不一致"
            );
        }
        let key_sha = str_field(entry, "key_sha256", name);
        assert_eq!(built_key.sha(), key_sha, "{name} key_sha256 不一致");
        assert_eq!(
            object_key.as_str().expect("非 Head 对象必须有 object_key"),
            built_key.relative_path(),
            "{name} object_key 不一致"
        );
        verify_object_for_key(&built_key, &bytes)
            .unwrap_or_else(|error| panic!("{name} verify_object_for_key 失败：{error}"));
        if kind == "i" {
            assert_ne!(
                expected_canonical_sha, key_sha,
                "{name} 向量应证明 FileIndex 键哈希与规范字节哈希可不同"
            );
            assert_eq!(
                object_key.as_str().unwrap(),
                format!("i/{key_sha}"),
                "{name} FileIndex 键路径不一致"
            );
        }
    }
}

#[test]
fn sync_vectors_error_classification_matches_selfhost_mapping() {
    let data = vectors();
    let classification = field(&data, "error_classification", "vectors");
    assert_eq!(
        field(classification, "backend", "error_classification").as_str(),
        Some("self_hosted")
    );
    let samples = field(classification, "samples", "error_classification")
        .as_array()
        .expect("samples 必须是数组");
    assert!(samples.len() >= 6, "错误分类向量至少 6 条");
    for sample in samples {
        let scenario = str_field(sample, "scenario", "error sample");
        let status = field(sample, "http_status", scenario)
            .as_u64()
            .unwrap_or_else(|| panic!("{scenario} http_status 非法")) as u16;
        let code = str_field(sample, "code", scenario);
        let expected_kind = str_field(sample, "expected_kind", scenario);
        let expected_retryable = field(sample, "retryable", scenario)
            .as_bool()
            .unwrap_or_else(|| panic!("{scenario} retryable 非法"));
        let expected_message = str_field(sample, "message", scenario);

        let error: RemoteError = classify_selfhost_error(status, code);
        match expected_kind {
            "Auth" => assert!(
                matches!(error.kind, RemoteErrorKind::Auth),
                "{scenario} 应分类为 Auth，实际 {:?}",
                error.kind
            ),
            "Permission" => assert!(
                matches!(error.kind, RemoteErrorKind::Permission),
                "{scenario} 应分类为 Permission，实际 {:?}",
                error.kind
            ),
            "Conflict" => assert!(
                matches!(error.kind, RemoteErrorKind::Conflict { .. }),
                "{scenario} 应分类为 Conflict，实际 {:?}",
                error.kind
            ),
            "RateLimited" => assert!(
                matches!(error.kind, RemoteErrorKind::RateLimited { .. }),
                "{scenario} 应分类为 RateLimited，实际 {:?}",
                error.kind
            ),
            "QuotaExceeded" => assert!(
                matches!(error.kind, RemoteErrorKind::QuotaExceeded),
                "{scenario} 应分类为 QuotaExceeded，实际 {:?}",
                error.kind
            ),
            "Server" => assert!(
                matches!(error.kind, RemoteErrorKind::Server { status: 503 }),
                "{scenario} 应分类为 Server{{503}}，实际 {:?}",
                error.kind
            ),
            other => panic!("{scenario} 未知期望分类：{other}"),
        }
        assert_eq!(
            error.is_retryable(),
            expected_retryable,
            "{scenario} 可重试标记不一致"
        );
        assert_eq!(
            error.human_message_for(SyncBackend::SelfHosted),
            expected_message,
            "{scenario} 人话文案不一致"
        );
    }
}
