//! 浏览器载荷 JSON → 核心库 `CapturePayload`。

use serde::Deserialize;
use fullfold_core::{
    AttachedVideoPayload, CaptureArticle, CaptureImage, CaptureKind, CapturePayload, CaptureSource,
    MAX_ATTACHED_VIDEOS, MAX_VIDEO_POSTER_BYTES, MAX_VIDEO_POSTER_DATA_CHARS,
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
    #[serde(default)]
    exif: Option<WireExif>,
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
                exif: image.exif.map(WireExif::into_exif),
            })
            .collect(),
        article,
        video,
        videos,
        tags: body.tags,
        folders: body.folders,
        note: body.note,
        site_icon: body.site_icon,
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
}
