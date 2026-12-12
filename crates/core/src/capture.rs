//! 捕获图片下载：阻塞 HTTP、15s 超时、最多 3 次重定向、单图 20MB。

use std::io::Read;
use std::time::Duration;

use image::ImageFormat;
use sha2::{Digest, Sha256};
use url::Url;

use crate::api::CaptureImage;
use crate::meta;
use crate::palette;
use crate::util::hex_lower;

const BROWSER_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

/// 单张图片上限。
pub(crate) const MAX_IMAGE_BYTES: u64 = 20 * 1024 * 1024;
/// 页面批量存图数量上限（既有契约，不能随文章快照放宽）。
pub(crate) const MAX_PAGE_IMAGES: usize = 50;
/// 文章/整页快照图片数量上限。
pub(crate) const MAX_ARTICLE_IMAGES: usize = 500;
/// 文章 Markdown 上限。
pub(crate) const MAX_MARKDOWN_BYTES: usize = 1024 * 1024;
/// 文章 HTML 上限。
pub(crate) const MAX_HTML_BYTES: usize = 16 * 1024 * 1024;
/// 站点图标上限：扩展已压成 64×64 PNG，这里只防御异常载荷。
pub(crate) const MAX_SITE_ICON_BYTES: usize = 256 * 1024;
/// 单张内联 data 图片上限（解码后字节）：扩展栅格化的内联 SVG 走这条通道。
pub(crate) const MAX_INLINE_DATA_IMAGE_BYTES: usize = 2 * 1024 * 1024;
/// 单页内联 data 图片数量上限。
pub(crate) const MAX_INLINE_DATA_IMAGES: usize = 20;
/// 仅快照样式背景图使用的角色：仍尝试下载以保快照外观，失败不算「正文未本地化」。
pub(crate) const SNAPSHOT_IMAGE_ROLE: &str = "snapshot";

/// 从失败列表里剔除「只在快照背景图角色中出现」的 URL。
///
/// 快照会为外观收集样式表 `background-image`（loading 动画、图标、背景纹理），
/// 站点自身都可能缺失这些资源；它们不在正文里，失败不该触发阅读器
/// 「有 N 张外链图片未能本地化（正文以占位图显示）」的提示。
/// 同一 URL 只要还以其他角色（cover / inline）出现过，就仍按内容图失败上报。
pub(crate) fn drop_snapshot_only_failures(
    images: &[CaptureImage],
    failed: &mut Vec<(String, String)>,
) {
    use std::collections::HashSet;
    let mut content: HashSet<&str> = HashSet::new();
    let mut snapshot: HashSet<&str> = HashSet::new();
    for image in images {
        let url = image.url.trim();
        if url.is_empty() {
            continue;
        }
        if image.role.eq_ignore_ascii_case(SNAPSHOT_IMAGE_ROLE) {
            snapshot.insert(url);
        } else {
            content.insert(url);
        }
    }
    if snapshot.is_empty() {
        return;
    }
    failed.retain(|(url, _)| {
        let url = url.trim();
        !snapshot.contains(url) || content.contains(url)
    });
}

/// 下载或解码后的图片。
#[derive(Clone)]
pub(crate) struct DownloadedImage {
    pub bytes: Vec<u8>,
    pub ext: &'static str,
    pub sha256: String,
    pub width: u32,
    pub height: u32,
    pub palette: Vec<String>,
    /// 派生 PNG（SVG/TIFF/BMP/ICO）：字节与展示尺寸，原文件仍按 `bytes` 保留。
    pub render: Option<RenderedPng>,
    /// 解码后 alpha 通道全为 0：没有可见内容的透明占位图，落库时按无效图处理。
    pub fully_transparent: bool,
}

/// 派生 PNG 及其展示尺寸。
#[derive(Clone)]
pub(crate) struct RenderedPng {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// 优先使用扩展直接上传的图片字节，缺失时回退为桌面端带 Referer 下载。
pub(crate) fn resolve_image(
    image: &CaptureImage,
    referer: Option<&str>,
) -> std::result::Result<DownloadedImage, String> {
    if let Some(raw) = image.data_base64.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        match decode_inline_base64(raw) {
            Ok(decoded) => return Ok(decoded),
            Err(err) => {
                if image.url.trim().is_empty() {
                    return Err(err);
                }
            }
        }
    }
    // 扩展把内联 <svg> 栅格化成 data URL 后作为图片地址传回；直接就地解码。
    if image.url.trim().starts_with("data:") {
        return decode_inline_base64(image.url.trim());
    }
    let referer = effective_referer(&image.url, referer);
    download_image(&image.url, referer.as_deref())
}

/// 域名后缀必须落在点边界上，`evil-hdslb.com` 不能被当成 B 站图床。
fn host_matches(host: &str, domain: &str) -> bool {
    host == domain || host.ends_with(&format!(".{domain}"))
}

/// 微信图床/头像白名单：只认明确子域，`evil-mmbiz.qpic.cn` 之类冒名域名不借公众号 Referer。
const WECHAT_IMAGE_HOSTS: &[&str] = &[
    "mmbiz.qpic.cn",
    "mmecoa.qpic.cn",
    "mmsns.qpic.cn",
    "mmbiz.qlogo.cn",
    "wx.qlogo.cn",
    "res.wx.qq.com",
];

fn is_wechat_image_host(host: &str) -> bool {
    WECHAT_IMAGE_HOSTS.iter().any(|domain| host == *domain)
}

/// 防盗链图床的 Referer 兜底：来源页是 b23.tv / t.bilibili.com / 空值时，
/// 仍给图床一个可用的主站 Referer，避免回退下载 403。
pub(crate) fn effective_referer(image_url: &str, page_referer: Option<&str>) -> Option<String> {
    let host = Url::parse(image_url)
        .ok()
        .and_then(|url| url.host_str().map(|host| host.to_ascii_lowercase()));
    if let Some(host) = host {
        let fixed = if host_matches(&host, "hdslb.com")
            || host_matches(&host, "biliimg.com")
            || host_matches(&host, "bilivideo.com")
        {
            Some("https://www.bilibili.com/")
        } else if host_matches(&host, "xhscdn.com") || host_matches(&host, "xiaohongshu.com") {
            Some("https://www.xiaohongshu.com/")
        } else if is_wechat_image_host(&host) {
            Some("https://mp.weixin.qq.com/")
        } else if host_matches(&host, "zhimg.com") {
            Some("https://www.zhihu.com/")
        } else if host_matches(&host, "twimg.com") {
            Some("https://x.com/")
        } else if host_matches(&host, "unsplash.com") {
            Some("https://unsplash.com/")
        } else {
            None
        };
        if let Some(referer) = fixed {
            return Some(referer.to_string());
        }
    }
    page_referer
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .filter(|value| {
            Url::parse(value)
                .map(|url| matches!(url.scheme(), "http" | "https"))
                .unwrap_or(false)
        })
        .map(ToOwned::to_owned)
}

/// 解码扩展传来的 Base64（支持裸 Base64 或 `data:image/...;base64,...`）。
pub(crate) fn decode_inline_base64(raw: &str) -> std::result::Result<DownloadedImage, String> {
    let payload = if let Some(rest) = raw.strip_prefix("data:") {
        let Some((_meta, data)) = rest.split_once(";base64,") else {
            return Err("bad_data_url".to_string());
        };
        data
    } else {
        raw
    };
    let bytes = decode_base64(payload).ok_or_else(|| "bad_base64".to_string())?;
    decode_image_bytes(bytes)
}

/// 下载图片；失败返回简短原因，供 `CaptureReport.failed` 使用。
pub(crate) fn download_image(
    url: &str,
    referer: Option<&str>,
) -> std::result::Result<DownloadedImage, String> {
    let parsed = Url::parse(url).map_err(|_| "bad_url".to_string())?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("unsupported_scheme".to_string());
    }

    let agent = ureq::builder()
        .timeout(Duration::from_secs(15))
        .redirects(3)
        .build();
    let mut req = agent
        .get(url)
        .set("User-Agent", BROWSER_UA)
        .set(
            "Accept",
            "image/webp,image/apng,image/png,image/jpeg,image/*,*/*;q=0.8",
        );
    if let Some(referer) = referer.map(str::trim).filter(|r| !r.is_empty()) {
        if let Ok(ref_url) = Url::parse(referer) {
            if matches!(ref_url.scheme(), "http" | "https") {
                req = req.set("Referer", referer);
            }
        }
    }
    let response = req.call().map_err(|error| match error {
        ureq::Error::Status(code, _) => format!("http_{code}"),
        ureq::Error::Transport(_) => "network_error".to_string(),
    })?;

    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(MAX_IMAGE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "read_error".to_string())?;
    decode_image_bytes(bytes)
}

pub(crate) fn decode_image_bytes(bytes: Vec<u8>) -> std::result::Result<DownloadedImage, String> {
    if bytes.len() as u64 > MAX_IMAGE_BYTES {
        return Err("too_large".to_string());
    }
    if bytes.is_empty() {
        return Err("empty_body".to_string());
    }

    let sha256 = hex_lower(&Sha256::digest(&bytes));
    let format = match image::guess_format(&bytes) {
        Ok(format) => Some(format),
        // SVG 没有魔数：扩展已确认类型时按文档头再嗅一次。
        Err(_) if crate::render::looks_like_svg(&bytes) => None,
        Err(_) => return Err("unsupported_image".to_string()),
    };
    let Some(format) = format else {
        let raster = crate::render::rasterize_svg(&bytes).map_err(|_| "svg_render_failed".to_string())?;
        return Ok(DownloadedImage {
            bytes,
            ext: "svg",
            sha256,
            width: raster.width,
            height: raster.height,
            palette: raster.palette,
            render: Some(RenderedPng {
                png: raster.png,
                width: raster.width,
                height: raster.height,
            }),
            fully_transparent: false,
        });
    };
    let ext = image_ext(format).ok_or_else(|| "unsupported_image".to_string())?;
    let decoded = image::load_from_memory_with_format(&bytes, format)
        .map_err(|_| "unsupported_image".to_string())?;
    let orientation = meta::orientation_bytes(&bytes);
    let image = meta::apply_orientation(decoded, orientation);
    let width = image.width();
    let height = image.height();
    let fully_transparent = is_fully_transparent(&image);
    let palette = palette::extract(&image);
    let render = if crate::render::needs_render(ext) {
        let png = crate::render::render_image(&image).map_err(|_| "render_failed".to_string())?;
        Some(RenderedPng {
            png: png.png,
            width: png.width,
            height: png.height,
        })
    } else {
        None
    };
    drop(image);

    Ok(DownloadedImage {
        bytes,
        ext,
        sha256,
        width,
        height,
        palette,
        render,
        fully_transparent,
    })
}

/// 解码后是否 alpha 通道全为 0（完全透明的占位图）。
///
/// 判断刻意收窄：只有「全部像素都完全透明」才成立，半透明、白色、单色图
/// （真实内容里常见的白底 logo）都算有效图。没有 alpha 通道的格式（JPEG / RGB）
/// 天然不可能全透明，直接跳过额外转换。
fn is_fully_transparent(image: &image::DynamicImage) -> bool {
    if !image.color().has_alpha() {
        return false;
    }
    let all_clear = |buf: &image::RgbaImage| buf.pixels().all(|pixel| pixel.0[3] == 0);
    if let Some(buf) = image.as_rgba8() {
        return all_clear(buf);
    }
    // 灰度+alpha、16 位 alpha 等少见色彩类型统一转 RGBA8 再判定。
    all_clear(&image.to_rgba8())
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf = [0u8; 4];
    let mut n = 0usize;
    let mut pad = 0usize;

    for b in input.bytes() {
        if b.is_ascii_whitespace() {
            continue;
        }
        if b == b'=' {
            buf[n] = 0;
            n += 1;
            pad += 1;
        } else {
            if pad > 0 {
                return None;
            }
            let val = match b {
                b'A'..=b'Z' => b - b'A',
                b'a'..=b'z' => b - b'a' + 26,
                b'0'..=b'9' => b - b'0' + 52,
                b'+' | b'-' => 62,
                b'/' | b'_' => 63,
                _ => return None,
            };
            buf[n] = val;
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
            if out.len() as u64 > MAX_IMAGE_BYTES + 1 {
                return Some(out);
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

fn image_ext(format: ImageFormat) -> Option<&'static str> {
    match format {
        ImageFormat::Jpeg => Some("jpg"),
        ImageFormat::Png => Some("png"),
        ImageFormat::Gif => Some("gif"),
        ImageFormat::WebP => Some("webp"),
        ImageFormat::Bmp => Some("bmp"),
        ImageFormat::Tiff => Some("tiff"),
        ImageFormat::Ico => Some("ico"),
        _ => None,
    }
}

/// 解码扩展上传的站点图标（PNG data URL 或裸 Base64）；任何异常都返回 `None`。
/// 只接受能正常解码的 PNG，避免把任意字节写进 `files/site-icon.png`。
pub(crate) fn decode_site_icon(raw: &str) -> Option<Vec<u8>> {
    let payload = raw.trim();
    let data = if let Some(rest) = payload.strip_prefix("data:") {
        let (meta, data) = rest.split_once(";base64,")?;
        if !meta.to_ascii_lowercase().starts_with("image/png") {
            return None;
        }
        data
    } else {
        payload
    };
    let bytes = decode_base64(data)?;
    if bytes.is_empty() || bytes.len() > MAX_SITE_ICON_BYTES {
        return None;
    }
    let format = image::guess_format(&bytes).ok()?;
    if format != ImageFormat::Png {
        return None;
    }
    image::load_from_memory_with_format(&bytes, format).ok()?;
    Some(bytes)
}

#[cfg(test)]
mod snapshot_role_tests {
    use super::{drop_snapshot_only_failures, CaptureImage, SNAPSHOT_IMAGE_ROLE};

    fn image(url: &str, role: &str) -> CaptureImage {
        CaptureImage {
            url: url.to_string(),
            role: role.to_string(),
            ..Default::default()
        }
    }

    fn failed(url: &str) -> (String, String) {
        (url.to_string(), "http_404".to_string())
    }

    #[test]
    fn snapshot_only_failures_do_not_reach_the_body_hint() {
        // 真实样本：zhanghaowg.com 的 layui 主题在样式表里引用缺失的
        // loading/icon 背景图，站点自身 404；它们进入快照下载清单后
        // 曾导致阅读器误报「有 6 张外链图片未能本地化」。
        let images = vec![
            image("https://zhanghaowg.com/assets/common/css/loading-1.gif", SNAPSHOT_IMAGE_ROLE),
            image("https://zhanghaowg.com/assets/common/css/icon.png", SNAPSHOT_IMAGE_ROLE),
            image("https://zhanghaowg.com/photo.png", "inline"),
        ];
        let mut failures = vec![
            failed("https://zhanghaowg.com/assets/common/css/loading-1.gif"),
            failed("https://zhanghaowg.com/assets/common/css/icon.png"),
            failed("https://zhanghaowg.com/photo.png"),
        ];
        drop_snapshot_only_failures(&images, &mut failures);
        assert_eq!(failures, vec![failed("https://zhanghaowg.com/photo.png")]);
    }

    #[test]
    fn mixed_role_url_keeps_the_content_failure() {
        // 同一 URL 既是正文图又是样式背景：正文会显示占位，失败必须保留。
        let url = "https://example.com/bg-and-body.png";
        let images = vec![image(url, "inline"), image(url, SNAPSHOT_IMAGE_ROLE)];
        let mut failures = vec![failed(url)];
        drop_snapshot_only_failures(&images, &mut failures);
        assert_eq!(failures, vec![failed(url)]);

        // 角色大小写不敏感（桥载荷是自由字符串）。
        let images = vec![image(url, "Snapshot")];
        let mut failures = vec![failed(url)];
        drop_snapshot_only_failures(&images, &mut failures);
        assert!(failures.is_empty());
    }

    #[test]
    fn other_failures_and_duplicates_survive() {
        let images = vec![
            image("https://example.com/a.png", SNAPSHOT_IMAGE_ROLE),
            image("https://example.com/b.png", "cover"),
        ];
        let mut failures = vec![failed("https://example.com/never-listed.png"), failed("https://example.com/b.png")];
        drop_snapshot_only_failures(&images, &mut failures);
        assert_eq!(failures.len(), 2);
    }
}


#[cfg(test)]
mod referer_tests {
    use super::effective_referer;

    #[test]
    fn hotlink_hosts_get_a_stable_primary_referer() {
        assert_eq!(
            effective_referer("https://i0.hdslb.com/bfs/archive/a.jpg", Some("https://b23.tv/x"))
                .as_deref(),
            Some("https://www.bilibili.com/")
        );
        assert_eq!(
            effective_referer("https://sns-img-qc.xhscdn.com/a.jpg", None).as_deref(),
            Some("https://www.xiaohongshu.com/")
        );
    }

    #[test]
    fn wechat_image_hosts_use_the_public_account_referer() {
        for url in [
            "https://mmbiz.qpic.cn/mmbiz_jpg/a/0?wx_fmt=jpeg",
            "https://mmecoa.qpic.cn/mmbiz_png/b/0",
            "https://mmsns.qpic.cn/mmsns/c/0",
            "https://mmbiz.qlogo.cn/mmbiz/d/0",
            "https://wx.qlogo.cn/mmhead/e/0",
            "https://res.wx.qq.com/zh_CN/htmledition/images/f.png",
        ] {
            assert_eq!(
                effective_referer(url, None).as_deref(),
                Some("https://mp.weixin.qq.com/"),
                "{url}"
            );
        }
        // 冒名子域不享受公众号 Referer
        assert_eq!(
            effective_referer("https://evil-mmbiz.qpic.cn/a.jpg", Some("https://example.com/post"))
                .as_deref(),
            Some("https://example.com/post")
        );
        assert_eq!(effective_referer("https://evil-qlogo.cn/a.jpg", None), None);
    }

    #[test]
    fn lookalike_hosts_do_not_get_a_hotlink_referer() {
        assert_eq!(
            effective_referer("https://evil-hdslb.com/a.jpg", Some("https://example.com/post"))
                .as_deref(),
            Some("https://example.com/post")
        );
        assert_eq!(
            effective_referer("https://fake-xhscdn.com/a.jpg", None),
            None
        );
    }

    #[test]
    fn other_hosts_keep_a_valid_page_referer() {
        assert_eq!(
            effective_referer("https://example.com/a.jpg", Some("https://example.com/post"))
                .as_deref(),
            Some("https://example.com/post")
        );
        assert_eq!(
            effective_referer("https://example.com/a.jpg", Some("not a url")),
            None
        );
        assert_eq!(effective_referer("https://example.com/a.jpg", Some("  ")), None);
    }
}
