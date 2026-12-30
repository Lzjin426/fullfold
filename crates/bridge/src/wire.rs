//! 浏览器载荷 JSON → 核心库 `CapturePayload`。

use serde::Deserialize;
use fullfold_core::{
    AttachedVideoPayload, CaptureArticle, CaptureImage, CaptureKind, CapturePayload, CaptureSource,
    ClipTemplate, MAX_ATTACHED_VIDEOS, MAX_VIDEO_POSTER_BYTES, MAX_VIDEO_POSTER_DATA_CHARS,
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
    video: Option<AttachedVideoPayload>,
    /// 多视频载荷（新首选）；为空时以旧单槽 `video` 兜底。
    #[serde(default)]
    videos: Vec<AttachedVideoPayload>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    folders: Vec<String>,
    #[serde(default)]
    note: String,
    #[serde(default)]
    site_icon: Option<String>,
    #[serde(default)]
    author_avatar: Option<String>,
    #[serde(default)]
    refresh: bool,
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
    #[serde(default)]
    private_url: Option<String>,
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
    preview_data_base64: Option<String>,
    #[serde(default)]
    fallback_urls: Vec<String>,
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    source_url: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    exif: Option<WireExif>,
    #[serde(default)]
    live_video_url: Option<String>,
    #[serde(default)]
    live_video_data_base64: Option<String>,
}

/// 来源页面提取的拍摄参数（Unsplash 等图片站）。
#[derive(Debug, Default, Deserialize)]
struct WireExif {
    #[serde(default)]
    camera: Option<String>,
    #[serde(default)]
    lens: Option<String>,
    #[serde(default)]
    taken_at: Option<String>,
    #[serde(default)]
    iso: Option<u32>,
    #[serde(default)]
    aperture: Option<String>,
    #[serde(default)]
    shutter: Option<String>,
    #[serde(default)]
    focal: Option<String>,
}

impl WireExif {
    fn into_exif(self) -> fullfold_core::Exif {
        fullfold_core::Exif {
            camera: self.camera,
            lens: self.lens,
            taken_at: self.taken_at,
            iso: self.iso,
            aperture: self.aperture,
            shutter: self.shutter,
            focal: self.focal,
        }
    }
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
    /// 可选三类网页剪藏模板（购物 / 选型 / 表格）；旧载荷/缺证据时缺省。
    #[serde(default)]
    template: Option<ClipTemplate>,
    /// 可选 AI 对话结构化归档；普通网页载荷缺省。
    #[serde(default)]
    chat: Option<fullfold_core::ChatArchive>,
    #[serde(default)]
    quote_avatars: Vec<Option<String>>,
    #[serde(default)]
    require_all_images: bool,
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

/// 校验单条视频元数据：URL、平台、ID 与封面截帧；元信息体量沿用 `MAX_VIDEO_BYTES`。
fn validate_attached_video(video: &mut AttachedVideoPayload) -> Result<(), WireError> {
    if let Some(id) = video.id.as_deref()
        && !fullfold_core::valid_video_id(id.trim())
    {
        return Err(WireError::BadRequest("bad_video_id"));
    }
    crate::video::validate_url("bad_page_url", &video.page_url)
        .map_err(|_| WireError::BadRequest("bad_video_page_url"))?;
    video.media_url = crate::video::normalize_optional_url("bad_media_url", video.media_url.take())
        .map_err(|_| WireError::BadRequest("bad_video_media_url"))?;
    video.poster = crate::video::normalize_optional_url("bad_poster_url", video.poster.take())
        .map_err(|_| WireError::BadRequest("bad_video_poster_url"))?;
    if video
        .platform
        .as_ref()
        .is_some_and(|s| s.len() > 64 || s.chars().any(char::is_control))
    {
        return Err(WireError::BadRequest("bad_video_platform"));
    }
    if let Some(raw) = video.poster_data_base64.as_deref() {
        if raw.trim().is_empty() {
            video.poster_data_base64 = None;
        } else {
            validate_poster_data(raw)?;
        }
    }
    // 封面截帧单独计量（见上）；单条视频元信息仍受 16 KiB 上限约束。
    let mut meta = video.clone();
    meta.poster_data_base64 = None;
    if serde_json::to_vec(&meta)
        .map_err(|_| WireError::BadRequest("bad_video"))?
        .len()
        > crate::video::MAX_VIDEO_BYTES
    {
        return Err(WireError::TooLarge("video_too_large"));
    }
    Ok(())
}

/// 封面截帧校验：原串 ≤ 720 KiB、解码 ≤ 512 KiB、必须是有效图片魔数。
fn validate_poster_data(raw: &str) -> Result<(), WireError> {
    let raw = raw.trim();
    if raw.len() > MAX_VIDEO_POSTER_DATA_CHARS {
        return Err(WireError::TooLarge("video_poster_too_large"));
    }
    let payload = raw
        .strip_prefix("data:")
        .and_then(|rest| rest.split_once(";base64,").map(|(_, data)| data))
        .unwrap_or(raw);
    let bytes = decode_base64(payload).ok_or(WireError::BadRequest("bad_video_poster_data"))?;
    if bytes.len() > MAX_VIDEO_POSTER_BYTES {
        return Err(WireError::TooLarge("video_poster_too_large"));
    }
    if !is_image_bytes(&bytes) {
        return Err(WireError::BadRequest("bad_video_poster_data"));
    }
    Ok(())
}

/// 常见图片魔数：PNG / JPEG / GIF / WebP / BMP。
fn is_image_bytes(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0x89, b'P', b'N', b'G'])
        || bytes.starts_with(&[0xFF, 0xD8, 0xFF])
        || bytes.starts_with(b"GIF8")
        || (bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP")
        || bytes.starts_with(b"BM")
}

/// 极简 Base64 解码（桥侧只用于封面大小/魔数校验，不做图片解码）。
fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf = [0u8; 4];
    let mut n = 0usize;
    let mut pad = 0usize;
    for byte in input.bytes() {
        if byte.is_ascii_whitespace() {
            continue;
        }
        if byte == b'=' {
            buf[n] = 0;
            n += 1;
            pad += 1;
        } else {
            if pad > 0 {
                return None;
            }
            buf[n] = match byte {
                b'A'..=b'Z' => byte - b'A',
                b'a'..=b'z' => byte - b'a' + 26,
                b'0'..=b'9' => byte - b'0' + 52,
                b'+' | b'-' => 62,
                b'/' | b'_' => 63,
                _ => return None,
            };
            n += 1;
        }
        if n == 4 {
            out.push((buf[0] << 2) | (buf[1] >> 4));
            if pad < 2 {
                out.push((buf[1] << 4) | (buf[2] >> 2));
            }
            if pad == 0 {
                out.push((buf[2] << 6) | buf[3]);
            }
            n = 0;
            pad = 0;
        }
    }
    if n == 1 {
        return None;
    }
    if n == 2 {
        out.push((buf[0] << 2) | (buf[1] >> 4));
    } else if n == 3 {
        out.push((buf[0] << 2) | (buf[1] >> 4));
        out.push((buf[1] << 4) | (buf[2] >> 2));
    }
    Some(out)
}

/// 校验实况伴生视频内联字节：去空白后不超过上限，且必须是合法 Base64。
fn validate_live_video_data(raw: Option<String>) -> Result<Option<String>, WireError> {
    let Some(raw) = raw.map(|value| value.trim().to_string()).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let max_chars = (fullfold_core::MAX_LIVE_VIDEO_BYTES as usize).saturating_mul(2);
    if raw.len() > max_chars {
        return Err(WireError::TooLarge("live_video_too_large"));
    }
    let payload = raw
        .strip_prefix("data:")
        .and_then(|rest| rest.split_once(";base64,").map(|(_, data)| data))
        .unwrap_or(&raw);
    let bytes = decode_base64(payload).ok_or(WireError::BadRequest("bad_live_video_data"))?;
    if bytes.is_empty() || bytes.len() as u64 > fullfold_core::MAX_LIVE_VIDEO_BYTES {
        return Err(if bytes.is_empty() {
            WireError::BadRequest("bad_live_video_data")
        } else {
            WireError::TooLarge("live_video_too_large")
        });
    }
    Ok(Some(raw))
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
            if let Some(template) = article.template.as_ref() {
                template.validate_limits().map_err(|error| match error {
                    fullfold_core::TemplateLimitError::TooLarge(code) => WireError::TooLarge(code),
                    fullfold_core::TemplateLimitError::Invalid(code) => {
                        WireError::BadRequest(code)
                    }
                })?;
            }
            if let Some(chat) = article.chat.as_ref() {
                chat.validate()
                    .map_err(|code| WireError::BadRequest(code))?;
            }
            Some(CaptureArticle {
                markdown: article.markdown,
                html: article.html,
                text: article.text,
                reading_min: article.reading_min,
                template: article.template,
                chat: article.chat,
                quote_avatars: article.quote_avatars,
                require_all_images: article.require_all_images,
            })
        }
    };
    let video = match body.video {
        Some(mut video) => {
            if kind != CaptureKind::Article {
                return Err(WireError::BadRequest("video_requires_article"));
            }
            validate_attached_video(&mut video)?;
            // 旧单槽没有 ID：按契约归一化为 `v1`。
            if video.id.is_none() {
                video.id = Some("v1".to_string());
            }
            Some(video)
        }
        None => None,
    };
    let mut videos: Vec<AttachedVideoPayload> = Vec::new();
    if !body.videos.is_empty() {
        if kind != CaptureKind::Article {
            return Err(WireError::BadRequest("video_requires_article"));
        }
        if body.videos.len() > MAX_ATTACHED_VIDEOS {
            return Err(WireError::TooLarge("too_many_videos"));
        }
        let mut validated = Vec::with_capacity(body.videos.len());
        for mut video in body.videos {
            validate_attached_video(&mut video)?;
            validated.push(video);
        }
        // 显式 ID 去重；缺省 ID 跳过已被占用的编号，绝不因撞号丢视频。
        videos = fullfold_core::normalize_attached_videos(validated);
    }
    let mut images = Vec::with_capacity(body.images.len());
    for image in body.images {
        let live_video_url = crate::video::normalize_optional_url(
            "bad_live_video_url",
            image.live_video_url,
        )
        .map_err(|_| WireError::BadRequest("bad_live_video_url"))?;
        let live_video_data_base64 = validate_live_video_data(image.live_video_data_base64)?;
        images.push(CaptureImage {
            url: image.url,
            alt: image.alt,
            caption: image.caption,
            width: image.width,
            height: image.height,
            role: image.role,
            data_base64: image.data_base64,
            preview_data_base64: image.preview_data_base64,
            fallback_urls: image.fallback_urls,
            author: image.author,
            source_url: image.source_url,
            published_at: image.published_at,
            exif: image.exif.map(WireExif::into_exif),
            live_video_url,
            live_video_data_base64,
        });
    }
    Ok(CapturePayload {
        kind,
        source: CaptureSource {
            url: body.source.url,
            title: body.source.title,
            site: body.source.site,
            author: body.source.author,
            published_at: body.source.published_at,
            excerpt: body.source.excerpt,
            private_url: body.source.private_url,
        },
        images,
        article,
        video,
        videos,
        tags: body.tags,
        folders: body.folders,
        note: body.note,
        site_icon: body.site_icon,
        author_avatar: body.author_avatar,
        refresh: body.refresh,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn article_body(images: usize) -> Vec<u8> {
        let images: Vec<serde_json::Value> = (0..images)
            .map(|index| serde_json::json!({"url": format!("https://example.com/{index}.jpg")}))
            .collect();
        serde_json::to_vec(&serde_json::json!({
            "kind": "article",
            "source": {"url": "https://example.com/post"},
            "article": {"markdown": "# x", "html": "", "text": "", "reading_min": 1},
            "images": images
        }))
        .unwrap()
    }

    #[test]
    fn article_template_is_optional_and_preserved_when_present() {
        // 旧扩展载荷没有 template：照常通过，模板为空。
        let legacy = serde_json::json!({
            "kind": "article",
            "source": {"url": "https://example.com/post"},
            "article": {"markdown": "正文"}
        });
        let parsed = parse_capture(&serde_json::to_vec(&legacy).unwrap()).unwrap();
        assert!(parsed.article.unwrap().template.is_none());

        // 新扩展载荷带三类模板之一：原样进入核心 CaptureArticle。
        let with_template = serde_json::json!({
            "kind": "article",
            "source": {"url": "https://shop.example.com/p/1"},
            "article": {
                "markdown": "正文",
                "template": {
                    "kind": "product",
                    "title": "台灯",
                    "price": "¥ 369",
                    "price_conditions": ["优惠条件"],
                    "images": [{"url": "https://shop.example.com/a.jpg", "alt": "正面"}],
                    "selected_variant": [{"label": "已选款式", "value": "插电款"}],
                    "attributes": []
                }
            }
        });
        let parsed = parse_capture(&serde_json::to_vec(&with_template).unwrap()).unwrap();
        let template = parsed.article.unwrap().template.expect("模板应保留");
        assert_eq!(template.title(), "台灯");
        assert!(matches!(template, ClipTemplate::Product(_)));

        // 结构非法/未知 kind 不能被悄悄吞掉，直接按坏请求拒绝。
        let bad = serde_json::json!({
            "kind": "article",
            "source": {"url": "https://example.com/post"},
            "article": {"markdown": "正文", "template": {"kind": "unknown"}}
        });
        assert_eq!(
            parse_capture(&serde_json::to_vec(&bad).unwrap()).unwrap_err(),
            WireError::BadRequest("bad_request")
        );
    }

    #[test]
    fn template_limits_are_enforced_and_missing_price_is_preserved_as_null() {
        let mut body = serde_json::json!({
            "kind": "article",
            "source": {"url": "https://shop.example.com/p/1"},
            "article": {
                "markdown": "正文",
                "template": {
                    "kind": "product",
                    "title": "台灯",
                    "price": null,
                    "images": [{"url": "https://shop.example.com/a.jpg"}]
                }
            }
        });
        let parsed = parse_capture(&serde_json::to_vec(&body).unwrap()).unwrap();
        let template = parsed.article.unwrap().template.expect("模板应保留");
        let fullfold_core::ClipTemplate::Product(product) = template else {
            panic!("expected product");
        };
        assert!(product.price.is_none());

        body["article"]["template"]["title"] = serde_json::Value::String("x".repeat(4001));
        assert_eq!(
            parse_capture(&serde_json::to_vec(&body).unwrap()).unwrap_err(),
            WireError::TooLarge("template_text_too_large")
        );

        body["article"]["template"] = serde_json::json!({
            "kind": "product",
            "title": "台灯",
            "source_line": "x".repeat(4001),
            "price": null,
            "images": []
        });
        assert_eq!(
            parse_capture(&serde_json::to_vec(&body).unwrap()).unwrap_err(),
            WireError::TooLarge("template_text_too_large")
        );

        body["article"]["template"] = serde_json::json!({
            "kind": "product",
            "title": "台灯",
            "price": null,
            "images": [{"url": "https://shop.example.com/a.jpg", "alt": "x".repeat(4001)}]
        });
        assert_eq!(
            parse_capture(&serde_json::to_vec(&body).unwrap()).unwrap_err(),
            WireError::TooLarge("template_text_too_large")
        );

        body["article"]["template"] = serde_json::json!({
            "kind": "table",
            "title": "报告",
            "columns": 65,
            "rows": []
        });
        assert_eq!(
            parse_capture(&serde_json::to_vec(&body).unwrap()).unwrap_err(),
            WireError::TooLarge("template_too_many_columns")
        );

        body["article"]["template"] = serde_json::json!({
            "kind": "table",
            "title": "报告",
            "columns": 2,
            "header_cells": [{"text": "列", "row": 0, "col": 1, "colspan": 2, "rowspan": 1}],
            "rows": []
        });
        assert_eq!(
            parse_capture(&serde_json::to_vec(&body).unwrap()).unwrap_err(),
            WireError::BadRequest("bad_template_grid")
        );
    }

    #[test]
    fn article_accepts_exactly_500_images_and_rejects_501() {
        // 字面量边界：恰好 500 张必须通过，501 张必须拒绝（不能只依赖常量循环）。
        let payload = parse_capture(&article_body(500)).expect("恰好 500 张必须通过");
        assert_eq!(payload.images.len(), 500);
        assert!(matches!(
            parse_capture(&article_body(501)),
            Err(WireError::TooLarge("too_many_images"))
        ));
    }

    #[test]
    fn article_accepts_multiple_videos_with_ids_and_dedupes() {
        let body = serde_json::json!({
            "kind": "article",
            "source": {"url": "https://example.com/post"},
            "article": {"markdown": "正文"},
            "videos": [
                {"id": "v1", "page_url": "https://x.com/a/status/1", "media_url": "https://video.twimg.com/a.mp4", "platform": "x"},
                {"page_url": "https://x.com/a/status/2", "platform": "x"},
                {"id": "v1", "page_url": "https://x.com/a/status/3", "platform": "x"}
            ]
        });
        let parsed = parse_capture(&serde_json::to_vec(&body).unwrap()).unwrap();
        assert_eq!(parsed.videos.len(), 2, "ID 去重后只剩两条");
        assert_eq!(parsed.videos[0].id.as_deref(), Some("v1"));
        assert_eq!(parsed.videos[1].id.as_deref(), Some("v2"), "缺省 ID 按序号补");
        assert!(parsed.video.is_none(), "旧单槽为空");

        // 缺省 ID 必须跳过已被显式占用的编号，绝不因撞号把视频丢掉。
        let collision = serde_json::json!({
            "kind": "article",
            "source": {"url": "https://example.com/post"},
            "article": {"markdown": "正文"},
            "videos": [
                {"id": "v2", "page_url": "https://x.com/a/status/2"},
                {"page_url": "https://x.com/a/status/1"}
            ]
        });
        let parsed = parse_capture(&serde_json::to_vec(&collision).unwrap()).unwrap();
        assert_eq!(parsed.videos.len(), 2, "撞号时缺省视频必须改号保留");
        assert_eq!(parsed.videos[0].id.as_deref(), Some("v2"));
        assert_eq!(parsed.videos[1].id.as_deref(), Some("v1"));

        // 旧单槽自动归一化为 1 条（id 缺省给 v1）。
        let legacy = serde_json::json!({
            "kind": "article",
            "source": {"url": "https://example.com/post"},
            "article": {"markdown": "正文"},
            "video": {"page_url": "https://example.com/post", "platform": "generic"}
        });
        let parsed = parse_capture(&serde_json::to_vec(&legacy).unwrap()).unwrap();
        assert_eq!(parsed.videos.len(), 0, "旧字段不复制进 videos");
        assert_eq!(parsed.video.unwrap().id.as_deref(), Some("v1"));

        // 超过 24 条直接拒绝。
        let videos: Vec<serde_json::Value> = (0..25)
            .map(|index| serde_json::json!({"page_url": format!("https://example.com/{index}")}))
            .collect();
        let too_many = serde_json::json!({
            "kind": "article",
            "source": {"url": "https://example.com/post"},
            "article": {"markdown": "正文"},
            "videos": videos
        });
        assert!(matches!(
            parse_capture(&serde_json::to_vec(&too_many).unwrap()),
            Err(WireError::TooLarge("too_many_videos"))
        ));
    }

    #[test]
    fn video_ids_and_poster_data_are_validated() {
        let body = serde_json::json!({
            "kind": "article",
            "source": {"url": "https://example.com/post"},
            "article": {"markdown": "正文"},
            "videos": [{"id": "../evil", "page_url": "https://example.com/post"}]
        });
        assert_eq!(
            parse_capture(&serde_json::to_vec(&body).unwrap()).unwrap_err(),
            WireError::BadRequest("bad_video_id")
        );

        // 裸 base64 的 1×1 PNG：合法。
        let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
        let good = serde_json::json!({
            "kind": "article",
            "source": {"url": "https://example.com/post"},
            "article": {"markdown": "正文"},
            "videos": [{"page_url": "https://example.com/post", "poster_data_base64": format!("data:image/png;base64,{png}")}]
        });
        let parsed = parse_capture(&serde_json::to_vec(&good).unwrap()).unwrap();
        assert!(parsed.videos[0].poster_data_base64.is_some());

        // 不是图片魔数的 base64 必须拒绝。
        let bad = serde_json::json!({
            "kind": "article",
            "source": {"url": "https://example.com/post"},
            "article": {"markdown": "正文"},
            "videos": [{"page_url": "https://example.com/post", "poster_data_base64": "aGVsbG8="}]
        });
        assert_eq!(
            parse_capture(&serde_json::to_vec(&bad).unwrap()).unwrap_err(),
            WireError::BadRequest("bad_video_poster_data")
        );
    }

    #[test]
    fn images_accept_optional_preview_and_fallback_urls_without_breaking_old_payloads() {
        let preview = "data:image/webp;base64,UklGRg==";
        let payload = serde_json::json!({
            "kind": "images",
            "source": {"url": "https://example.com/post"},
            "images": [
                {
                    "url": "https://example.com/photo.avif",
                    "role": "cover",
                    "data_base64": "data:image/avif;base64,AAAA",
                    "preview_data_base64": preview,
                    "fallback_urls": ["https://example.com/small.jpg"]
                },
                {"url": "https://example.com/old.png", "role": "cover"}
            ]
        });
        let parsed = parse_capture(&serde_json::to_vec(&payload).unwrap()).unwrap();
        assert_eq!(parsed.images[0].preview_data_base64.as_deref(), Some(preview));
        assert_eq!(parsed.images[0].fallback_urls, vec!["https://example.com/small.jpg"]);
        // 旧载荷（没有新字段）默认空，不改变旧客户端兼容路径。
        assert!(parsed.images[1].preview_data_base64.is_none());
        assert!(parsed.images[1].fallback_urls.is_empty());
    }

    #[test]
    fn article_accepts_video_and_rejects_non_http_media() {
        let body = serde_json::json!({
            "kind": "article",
            "source": {"url": "https://example.com/page"},
            "article": {"markdown": "正文"},
            "video": {"page_url": "https://example.com/page", "media_url": "https://example.com/a.mp4", "platform": "generic", "duration_ms": 1234}
        });
        let parsed = parse_capture(&serde_json::to_vec(&body).unwrap()).unwrap();
        assert_eq!(parsed.video.unwrap().duration_ms, Some(1234));
        let mut bad = body;
        bad["video"]["media_url"] = "file:///etc/passwd".into();
        assert_eq!(parse_capture(&serde_json::to_vec(&bad).unwrap()).unwrap_err(), WireError::BadRequest("bad_video_media_url"));
    }

    #[test]
    fn images_accept_live_video_fields_and_validate_them() {
        let body = serde_json::json!({
            "kind": "images",
            "source": {"url": "https://www.xiaohongshu.com/explore/example"},
            "images": [{
                "url": "https://example.com/live.png",
                "data_base64": "data:image/png;base64,AAAA",
                "live_video_url": "https://example.com/live.mov",
                "live_video_data_base64": "data:video/quicktime;base64,TU9W"
            }]
        });
        let parsed = parse_capture(&serde_json::to_vec(&body).unwrap()).unwrap();
        assert_eq!(parsed.images[0].live_video_url.as_deref(), Some("https://example.com/live.mov"));
        assert_eq!(
            parsed.images[0].live_video_data_base64.as_deref(),
            Some("data:video/quicktime;base64,TU9W")
        );

        let legacy = serde_json::json!({
            "kind": "images",
            "source": {"url": "https://example.com/post"},
            "images": [{"url": "https://example.com/static.png"}]
        });
        let parsed = parse_capture(&serde_json::to_vec(&legacy).unwrap()).unwrap();
        assert!(parsed.images[0].live_video_url.is_none());
        assert!(parsed.images[0].live_video_data_base64.is_none());

        let mut bad_url = body.clone();
        bad_url["images"][0]["live_video_url"] = "file:///tmp/live.mov".into();
        assert_eq!(
            parse_capture(&serde_json::to_vec(&bad_url).unwrap()).unwrap_err(),
            WireError::BadRequest("bad_live_video_url")
        );

        let mut bad_data = body.clone();
        bad_data["images"][0]["live_video_data_base64"] = "!!!not-base64!!!".into();
        assert_eq!(
            parse_capture(&serde_json::to_vec(&bad_data).unwrap()).unwrap_err(),
            WireError::BadRequest("bad_live_video_data")
        );

        let mut huge = body;
        huge["images"][0]["live_video_data_base64"] =
            "A".repeat((fullfold_core::MAX_LIVE_VIDEO_BYTES as usize) * 2 + 8).into();
        assert_eq!(
            parse_capture(&serde_json::to_vec(&huge).unwrap()).unwrap_err(),
            WireError::TooLarge("live_video_too_large")
        );
    }

    #[test]
    fn article_chat_archive_is_parsed_and_validated() {
        let with_chat = serde_json::json!({
            "kind": "article",
            "source": {"url": "https://chat.deepseek.com/a/chat/s/abc", "title": "海岸拱廊"},
            "article": {
                "markdown": "# 海岸拱廊",
                "chat": {
                    "platform": "deepseek",
                    "platform_label": "DeepSeek",
                    "model": "DeepSeek V3",
                    "title": "海岸拱廊",
                    "source_url": "https://chat.deepseek.com/a/chat/s/abc",
                    "scope": "whole",
                    "rounds": [{
                        "index": 0,
                        "question": "画一座海边拱廊。",
                        "answer": [
                            {"kind": "thinking", "text": "先确定海平线。", "collapsed": true},
                            {"kind": "code", "text": "print(1)", "lang": "python"},
                            {"kind": "image", "text": "", "url": "https://images.example.test/arcade.png", "prompt": "暖砂岩拱廊"}
                        ]
                    }],
                    "captured_at": "2026-12-25T13:00:00.000Z",
                    "updated_at": "2026-12-25T13:00:00.000Z"
                }
            }
        });
        let parsed = parse_capture(&serde_json::to_vec(&with_chat).unwrap()).unwrap();
        let chat = parsed.article.unwrap().chat.expect("chat 归档应保留");
        assert_eq!(chat.platform, "deepseek");
        assert_eq!(chat.rounds[0].answer.len(), 3);
        assert_eq!(chat.rounds[0].answer[1].lang.as_deref(), Some("python"));
        assert_eq!(chat.rounds[0].answer[2].prompt.as_deref(), Some("暖砂岩拱廊"));

        // 旧载荷没有 chat：照常通过（向后兼容）。
        let legacy = parse_capture(&article_body(0)).unwrap();
        assert!(legacy.article.unwrap().chat.is_none());

        // 非法块类型：拒绝而不是静默吞掉。
        let mut bad = with_chat.clone();
        bad["article"]["chat"]["rounds"][0]["answer"][0]["kind"] = serde_json::json!("bogus");
        assert_eq!(
            parse_capture(&serde_json::to_vec(&bad).unwrap()).unwrap_err(),
            WireError::BadRequest("bad_chat_block_kind")
        );
    }
}
