//! 浏览器载荷 JSON → 核心库 `CapturePayload`。

use serde::Deserialize;
use fullfold_core::{AttachedVideoPayload, CaptureArticle, CaptureImage, CaptureKind, CapturePayload, CaptureSource};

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
            if serde_json::to_vec(&video).map_err(|_| WireError::BadRequest("bad_video"))?.len()
                > crate::video::MAX_VIDEO_BYTES {
                return Err(WireError::TooLarge("video_too_large"));
            }
            crate::video::validate_url("bad_page_url", &video.page_url)
                .map_err(|_| WireError::BadRequest("bad_video_page_url"))?;
            video.media_url = crate::video::normalize_optional_url("bad_media_url", video.media_url)
                .map_err(|_| WireError::BadRequest("bad_video_media_url"))?;
            video.poster = crate::video::normalize_optional_url("bad_poster_url", video.poster)
                .map_err(|_| WireError::BadRequest("bad_video_poster_url"))?;
            if video.platform.as_ref().is_some_and(|s| s.len() > 64 || s.chars().any(char::is_control)) {
                return Err(WireError::BadRequest("bad_video_platform"));
            }
            Some(video)
        }
        None => None,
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
                exif: image.exif.map(WireExif::into_exif),
            })
            .collect(),
        article,
        video,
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
