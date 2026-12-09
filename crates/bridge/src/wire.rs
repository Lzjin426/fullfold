//! 浏览器载荷 JSON → 核心库 `CapturePayload`。

use serde::Deserialize;
use fullfold_core::{
    CaptureArticle, CaptureImage, CaptureKind, CapturePayload, CaptureSource, CaptureVideoMeta,
};

use crate::{MAX_ARTICLE_IMAGES, MAX_HTML_BYTES, MAX_MARKDOWN_BYTES, MAX_PAGE_IMAGES};

#[derive(Debug, Deserialize)]
pub(crate) struct CaptureBody {
    kind: String,
    #[serde(default)]
    source: WireSource,
    #[serde(default)]
    images: Vec<WireImage>,
    #[serde(default)]
    article: Option<WireArticle>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    folders: Vec<String>,
    #[serde(default)]
    note: String,
}

#[derive(Debug, Default, Deserialize)]
struct WireSource {
    #[serde(default)]
    url: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    site: String,
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    excerpt: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct WireImage {
    #[serde(default)]
    url: String,
    #[serde(default)]
    alt: String,
    #[serde(default)]
    caption: String,
    #[serde(default)]
    width: u32,
    #[serde(default)]
    height: u32,
    #[serde(default = "default_role")]
    role: String,
    #[serde(default)]
    data_base64: Option<String>,
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    source_url: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct WireArticle {
    #[serde(default)]
    markdown: String,
    #[serde(default)]
    html: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    reading_min: u32,
}

fn default_role() -> String {
    "inline".to_string()
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum WireError {
    BadRequest(&'static str),
    Unsupported,
    TooLarge(&'static str),
}

pub(crate) fn parse_capture(bytes: &[u8]) -> Result<CapturePayload, WireError> {
    let body: CaptureBody =
        serde_json::from_slice(bytes).map_err(|_| WireError::BadRequest("bad_request"))?;
    let kind = match body.kind.as_str() {
        "images" => CaptureKind::Images,
        "article" => CaptureKind::Article,
        _ => return Err(WireError::Unsupported),
    };
    let max_images = match kind {
        CaptureKind::Images => MAX_PAGE_IMAGES,
        CaptureKind::Article => MAX_ARTICLE_IMAGES,
    };
    if body.images.len() > max_images {
        return Err(WireError::TooLarge("too_many_images"));
    }
    let article = match kind {
        CaptureKind::Images => None,
        CaptureKind::Article => {
            let article = body
                .article
                .ok_or(WireError::BadRequest("missing_article"))?;
            if article.markdown.len() > MAX_MARKDOWN_BYTES {
                return Err(WireError::TooLarge("markdown_too_large"));
            }
            if article.html.len() > MAX_HTML_BYTES {
                return Err(WireError::TooLarge("html_too_large"));
            }
            Some(CaptureArticle {
                markdown: article.markdown,
                html: article.html,
                text: article.text,
                reading_min: article.reading_min,
            })
        }
    };
    Ok(CapturePayload {
        kind,
        source: CaptureSource {
            url: body.source.url,
            title: body.source.title,
            site: body.source.site,
            author: body.source.author,
            published_at: body.source.published_at,
            excerpt: body.source.excerpt,
        },
        images: body
            .images
            .into_iter()
            .map(|image| CaptureImage {
                url: image.url,
                alt: image.alt,
                caption: image.caption,
                width: image.width,
                height: image.height,
                role: image.role,
                data_base64: image.data_base64,
                author: image.author,
                source_url: image.source_url,
            })
            .collect(),
        article,
        tags: body.tags,
        folders: body.folders,
        note: body.note,
    })
}

/// `X-Fullfold-Meta` 解码后的 JSON 结构（协议 v3）。
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct WireVideoMeta {
    page_url: String,
    page_title: String,
    video_url: String,
    tags: Vec<String>,
    folders: Vec<String>,
    note: String,
    /// 要附加到的文章条目 ID。
    attach_to: Option<String>,
    /// 文章正文里第几个视频占位，从 0 起。
    slot: Option<u32>,
    /// 附加进文章时显示的视频名。
    name: String,
}

/// 条目 ID 的最大长度；只用于拒绝明显异常的输入。
const ATTACH_ID_MAX_LEN: usize = 128;

/// `attach_to` 是否像条目 ID：非空、不超长、只含字母数字与 `_`/`-`。
fn is_valid_attach_id(id: &str) -> bool {
    let has_valid_len = !id.is_empty() && id.len() <= ATTACH_ID_MAX_LEN;
    let has_valid_chars = id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    has_valid_len && has_valid_chars
}

/// 解析 `X-Fullfold-Meta`：Base64（标准字母表）编码的 UTF-8 JSON 对象。
///
/// 不是合法 Base64、不是 JSON、不是对象、字段类型不对、`attach_to` 不像条目 ID
/// 或只给了 `slot` 没给 `attach_to` 时返回 `None`；`content_type` 留空由调用方填。
pub(crate) fn parse_video_meta(encoded: &str) -> Option<CaptureVideoMeta> {
    use base64::Engine;

    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded.trim())
        .ok()?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    if !value.is_object() {
        return None;
    }
    let wire: WireVideoMeta = serde_json::from_value(value).ok()?;
    let has_invalid_attach = wire
        .attach_to
        .as_deref()
        .is_some_and(|id| !is_valid_attach_id(id));
    let has_orphan_slot = wire.slot.is_some() && wire.attach_to.is_none();
    if has_invalid_attach || has_orphan_slot {
        return None;
    }
    Some(CaptureVideoMeta {
        page_url: wire.page_url,
        page_title: wire.page_title,
        video_url: wire.video_url,
        content_type: String::new(),
        tags: wire.tags,
        folders: wire.folders,
        note: wire.note,
        attach_to: wire.attach_to,
        slot: wire.slot,
        name: wire.name,
    })
}

#[cfg(test)]
mod tests {
    use super::{parse_video_meta, ATTACH_ID_MAX_LEN};
    use base64::Engine;

    fn encoded(json: &str) -> String {
        base64::engine::general_purpose::STANDARD.encode(json.as_bytes())
    }

    fn meta(value: serde_json::Value) -> Option<super::CaptureVideoMeta> {
        parse_video_meta(&encoded(&value.to_string()))
    }

    #[test]
    fn attach_to_with_slot_is_parsed() {
        let parsed = meta(serde_json::json!({
            "page_url": "https://x.com/a/status/1",
            "video_url": "https://video.twimg.com/a.mp4",
            "attach_to": "cap_01m9bav8ntxgj0rjz2vdxqxp2e",
            "slot": 2,
            "name": "clip.mp4",
        }))
        .expect("合法 attach_to 应通过");
        assert_eq!(
            parsed.attach_to.as_deref(),
            Some("cap_01m9bav8ntxgj0rjz2vdxqxp2e")
        );
        assert_eq!(parsed.slot, Some(2));
    }

    #[test]
    fn invalid_attach_ids_are_rejected() {
        for bad in ["", "cap/../x", "cap id", "cap:1"] {
            let parsed = meta(serde_json::json!({
                "page_url": "https://x.com/a/status/1",
                "video_url": "https://video.twimg.com/a.mp4",
                "attach_to": bad,
            }));
            assert!(parsed.is_none(), "非法 attach_to 应被拒绝：{bad:?}");
        }
        let too_long = "a".repeat(ATTACH_ID_MAX_LEN + 1);
        assert!(meta(serde_json::json!({
            "page_url": "https://x.com/a/status/1",
            "video_url": "https://video.twimg.com/a.mp4",
            "attach_to": too_long,
        }))
        .is_none());
    }

    #[test]
    fn orphan_slot_without_attach_to_is_rejected() {
        assert!(meta(serde_json::json!({
            "page_url": "https://x.com/a/status/1",
            "video_url": "https://video.twimg.com/a.mp4",
            "slot": 1,
        }))
        .is_none());
        // 两者都给才是「挂到文章某一格」。
        assert!(meta(serde_json::json!({
            "page_url": "https://x.com/a/status/1",
            "video_url": "https://video.twimg.com/a.mp4",
            "attach_to": "cap_1",
            "slot": 1,
        }))
        .is_some());
    }
}
