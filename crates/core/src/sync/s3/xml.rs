//! S3 XML 响应解析：`ListObjectsV2` 与错误码（仅提取结构化字段，不透传正文）。

use quick_xml::Reader;
use quick_xml::events::Event;

use crate::api::{CoreError, Result};

pub(super) struct ListPage {
    pub keys: Vec<String>,
    pub common_prefixes: Vec<String>,
    pub next_token: Option<String>,
    pub is_truncated: bool,
}

fn corrupt(message: &str) -> CoreError {
    CoreError::Corrupt(format!("S3 响应格式异常：{message}"))
}

fn local_name(name: &[u8]) -> String {
    String::from_utf8_lossy(name).into_owned()
}

pub(super) fn parse_list_page(body: &[u8]) -> Result<ListPage> {
    let text = std::str::from_utf8(body).map_err(|_| corrupt("XML 不是 UTF-8"))?;
    let mut reader = Reader::from_str(text);
    reader.config_mut().trim_text(false);
    let mut stack: Vec<String> = Vec::new();
    let mut root: Option<String> = None;
    let mut keys = Vec::new();
    let mut common_prefixes = Vec::new();
    let mut next_token = String::new();
    let mut is_truncated = false;
    let mut text_buf = String::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(start)) => {
                let name = local_name(start.local_name().as_ref());
                if root.is_none() {
                    root = Some(name.clone());
                }
                stack.push(name);
                text_buf.clear();
            }
            Ok(Event::Empty(start)) => {
                let name = local_name(start.local_name().as_ref());
                if root.is_none() {
                    root = Some(name);
                }
            }
            Ok(Event::End(end)) => {
                let name = local_name(end.local_name().as_ref());
                if stack.pop().as_deref() != Some(name.as_str()) {
                    return Err(corrupt("标签未成对闭合"));
                }
                let in_contents = stack.iter().any(|item| item == "Contents");
                let in_common = stack.iter().any(|item| item == "CommonPrefixes");
                match name.as_str() {
                    "Key" if in_contents => keys.push(text_buf.trim().to_string()),
                    "Prefix" if in_common => common_prefixes.push(text_buf.trim().to_string()),
                    "NextContinuationToken" if stack.len() == 1 => {
                        next_token = text_buf.trim().to_string();
                    }
                    "IsTruncated" if stack.len() == 1 => {
                        is_truncated = text_buf.trim().eq_ignore_ascii_case("true");
                    }
                    _ => {}
                }
                text_buf.clear();
            }
            Ok(Event::Text(value)) => {
                if is_capture_field(&stack) {
                    let decoded = value.unescape().map_err(|_| corrupt("XML 转义无法解析"))?;
                    text_buf.push_str(&decoded);
                }
            }
            Ok(Event::CData(value)) => {
                if is_capture_field(&stack) {
                    text_buf.push_str(&String::from_utf8_lossy(value.as_ref()));
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => return Err(corrupt("XML 解析失败")),
        }
    }
    if !stack.is_empty() {
        return Err(corrupt("XML 标签未闭合"));
    }
    if root.as_deref() != Some("ListBucketResult") {
        return Err(corrupt("不是 ListBucketResult 响应"));
    }
    let next_token = (!next_token.is_empty()).then_some(next_token);
    if is_truncated && next_token.is_none() {
        return Err(corrupt("列举被截断但缺少续页令牌"));
    }
    Ok(ListPage {
        keys,
        common_prefixes,
        next_token,
        is_truncated,
    })
}

fn is_capture_field(stack: &[String]) -> bool {
    match stack.last().map(String::as_str) {
        Some("Key") => stack.len() >= 3 && stack[stack.len() - 2] == "Contents",
        Some("Prefix") => stack.len() >= 3 && stack[stack.len() - 2] == "CommonPrefixes",
        Some("NextContinuationToken") | Some("IsTruncated") => stack.len() == 2,
        _ => false,
    }
}

/// 从错误响应 XML 中只提取 `<Code>` 文本；解析失败或缺失返回 `None`。
pub(super) fn parse_error_code(body: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(body).ok()?;
    let mut reader = Reader::from_str(text);
    reader.config_mut().trim_text(false);
    let mut stack: Vec<String> = Vec::new();
    let mut in_code = false;
    let mut buf = String::new();
    loop {
        match reader.read_event().ok()? {
            Event::Start(start) => {
                let name = local_name(start.local_name().as_ref());
                in_code = name == "Code" && stack.len() == 1;
                stack.push(name);
            }
            Event::Empty(_) => {}
            Event::End(_) => {
                stack.pop()?;
                if in_code {
                    let trimmed = buf.trim().to_string();
                    return (!trimmed.is_empty()).then_some(trimmed);
                }
            }
            Event::Text(value) if in_code => {
                if buf.len() < 256 {
                    buf.push_str(&value.unescape().ok()?);
                }
            }
            Event::CData(value) if in_code => {
                if buf.len() < 256 {
                    buf.push_str(&String::from_utf8_lossy(value.as_ref()));
                }
            }
            Event::Eof => return None,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_paginated_list_with_entities_and_namespace() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
        <s3:ListBucketResult xmlns:s3="http://s3.amazonaws.com/doc/2006-03-01/">
          <s3:IsTruncated>true</s3:IsTruncated>
          <s3:NextContinuationToken>tok+/=</s3:NextContinuationToken>
          <s3:Contents><s3:Key>fullfold/a&amp;b.json</s3:Key><s3:Size>1</s3:Size></s3:Contents>
          <s3:Contents><s3:Key>fullfold/第二.json</s3:Key></s3:Contents>
        </s3:ListBucketResult>"#
            .as_bytes();
        let page = parse_list_page(xml).unwrap();
        assert!(page.is_truncated);
        assert_eq!(page.next_token.as_deref(), Some("tok+/="));
        assert_eq!(page.keys, vec!["fullfold/a&b.json", "fullfold/第二.json"]);

        let error = br#"<Error><Code>SlowDown</Code><Message>ignored</Message></Error>"#;
        assert_eq!(parse_error_code(error).as_deref(), Some("SlowDown"));
        assert_eq!(parse_error_code(b"not xml"), None);
    }

    #[test]
    fn rejects_truncated_page_without_token_and_wrong_root() {
        let xml = br#"<ListBucketResult><IsTruncated>true</IsTruncated></ListBucketResult>"#;
        assert!(parse_list_page(xml).is_err());
        assert!(parse_list_page(b"<Error><Code>X</Code></Error>").is_err());
    }
}
