//! 轻量 AWS Signature Version 4（S3）与路径/查询编码。
//!
//! 只实现 S3 同步所需的 `Authorization` 计算，不引入通用 AWS SDK；
//! 密钥只参与 HMAC 派生，绝不写入返回值或错误文本。

use ring::hmac;
use sha2::{Digest, Sha256};

use crate::util::hex_lower;

const ALGORITHM: &str = "AWS4-HMAC-SHA256";
const SERVICE: &str = "s3";

pub(super) fn sha256_hex(bytes: &[u8]) -> String {
    hex_lower(&Sha256::digest(bytes))
}

pub(super) struct SignRequest<'a> {
    pub method: &'a str,
    pub canonical_uri: &'a str,
    pub canonical_query: &'a str,
    pub host: &'a str,
    pub payload_sha256: &'a str,
    pub amz_date: &'a str,
    pub region: &'a str,
    pub access_key_id: &'a str,
    pub secret_key: &'a str,
    pub extra_headers: &'a [(&'a str, &'a str)],
}

/// 生成 `Authorization` 头值；调用方负责把 `extra_headers` 原样发送出去。
pub(super) fn authorization(input: &SignRequest<'_>) -> String {
    let mut headers: Vec<(String, String)> = vec![
        ("host".to_string(), normalize_header_value(input.host)),
        (
            "x-amz-content-sha256".to_string(),
            input.payload_sha256.to_string(),
        ),
        ("x-amz-date".to_string(), input.amz_date.to_string()),
    ];
    for (name, value) in input.extra_headers {
        let name = name.trim().to_ascii_lowercase();
        if name.is_empty() || name == "authorization" || name == "host" {
            continue;
        }
        headers.push((name, normalize_header_value(value)));
    }
    headers.sort();
    let mut merged: Vec<(String, String)> = Vec::with_capacity(headers.len());
    for (name, value) in headers {
        if let Some(last) = merged.last_mut()
            && last.0 == name
        {
            last.1.push(',');
            last.1.push_str(&value);
        } else {
            merged.push((name, value));
        }
    }
    let canonical_headers: String = merged
        .iter()
        .map(|(name, value)| format!("{name}:{value}\n"))
        .collect();
    let signed_headers = merged
        .iter()
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>()
        .join(";");
    let canonical_request = format!(
        "{}\n{}\n{}\n{}\n{}\n{}",
        input.method,
        input.canonical_uri,
        input.canonical_query,
        canonical_headers,
        signed_headers,
        input.payload_sha256
    );
    let date = input.amz_date.get(..8).unwrap_or(input.amz_date);
    let scope = format!("{date}/{}/{SERVICE}/aws4_request", input.region);
    let string_to_sign = format!(
        "{ALGORITHM}\n{}\n{scope}\n{}",
        input.amz_date,
        sha256_hex(canonical_request.as_bytes())
    );
    let k_date = hmac_sha256(
        format!("AWS4{}", input.secret_key).as_bytes(),
        date.as_bytes(),
    );
    let k_region = hmac_sha256(&k_date, input.region.as_bytes());
    let k_service = hmac_sha256(&k_region, SERVICE.as_bytes());
    let k_signing = hmac_sha256(&k_service, b"aws4_request");
    let signature = hex_lower(&hmac_sha256(&k_signing, string_to_sign.as_bytes()));
    format!(
        "{ALGORITHM} Credential={}/{scope}, SignedHeaders={signed_headers}, Signature={signature}",
        input.access_key_id
    )
}

fn normalize_header_value(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let key = hmac::Key::new(hmac::HMAC_SHA256, key);
    let tag = hmac::sign(&key, data);
    let mut out = [0u8; 32];
    out.copy_from_slice(tag.as_ref());
    out
}

/// S3 路径段编码：仅保留 RFC 3986 非保留字符，十六进制大写。
pub(super) fn encode_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.as_bytes() {
        match *byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char);
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

pub(super) fn encode_path(path: &str) -> String {
    path.split('/')
        .map(encode_segment)
        .collect::<Vec<_>>()
        .join("/")
}

/// S3 规范查询串：按编码后的名称/值排序，空格编码为 `%20` 而非 `+`。
pub(super) fn canonical_query(params: &[(&str, &str)]) -> String {
    let mut encoded: Vec<(String, String)> = params
        .iter()
        .map(|(name, value)| (encode_segment(name), encode_segment(value)))
        .collect();
    encoded.sort();
    encoded
        .into_iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect::<Vec<_>>()
        .join("&")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoding_and_query_are_rfc3986_with_sorted_parameters() {
        assert_eq!(
            encode_path("fullfold/my prefix/中文/文件 名.txt"),
            "fullfold/my%20prefix/%E4%B8%AD%E6%96%87/%E6%96%87%E4%BB%B6%20%E5%90%8D.txt"
        );
        let query = canonical_query(&[
            ("prefix", "a b/中"),
            ("continuation-token", "tok+/="),
            ("list-type", "2"),
        ]);
        assert_eq!(
            query,
            "continuation-token=tok%2B%2F%3D&list-type=2&prefix=a%20b%2F%E4%B8%AD"
        );
    }

    #[test]
    fn authorization_signs_extra_headers_without_leaking_secret() {
        fn sign(payload: &str, secret: &str, headers: &[(&str, &str)]) -> String {
            authorization(&SignRequest {
                method: "GET",
                canonical_uri: "/example-bucket/library.json",
                canonical_query: "list-type=2",
                host: "127.0.0.1:9000",
                payload_sha256: payload,
                amz_date: "20260102T030405Z",
                region: "us-east-1",
                access_key_id: "example-access",
                secret_key: secret,
                extra_headers: headers,
            })
        }
        let empty = sha256_hex(b"");
        let token_headers = [("x-amz-security-token", "example-token")];
        let auth = sign(&empty, "example-secret", &token_headers);
        assert!(auth.starts_with(
            "AWS4-HMAC-SHA256 Credential=example-access/20260102/us-east-1/s3/aws4_request,"
        ));
        assert!(
            auth.contains(
                "SignedHeaders=host;x-amz-content-sha256;x-amz-date;x-amz-security-token,"
            )
        );
        assert!(!auth.contains("example-secret"));
        let signature = auth.rsplit("Signature=").next().unwrap();
        assert_eq!(signature.len(), 64);
        assert!(signature.bytes().all(|b| b.is_ascii_hexdigit()));

        let changed_payload = sign(&sha256_hex(b"x"), "example-secret", &token_headers);
        assert_ne!(auth, changed_payload);
        let changed_secret = sign(&empty, "other-secret", &token_headers);
        assert_ne!(auth, changed_secret);
        let with_condition = sign(
            &empty,
            "example-secret",
            &[
                ("if-none-match", "*"),
                ("content-type", "application/octet-stream"),
            ],
        );
        assert!(with_condition.contains(
            "SignedHeaders=content-type;host;if-none-match;x-amz-content-sha256;x-amz-date,"
        ));
    }
}
