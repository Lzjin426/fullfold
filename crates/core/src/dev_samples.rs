//! 开发版测试样例种子（仅 `fullfold_dev_edition` 编译）。
//!
//! 目的：开发版开箱即有可看可点的样例 —— 知乎式图文剪藏（公式/代码/表格/图片/
//! 离线快照）、一段本地生成的短视频、一组不同尺寸与动图的图片素材。
//! 全部内容在本地生成（合成页面经本机一次性静态服务抓取，图片走与扩展/桥相同的
//! `save_capture` 入库管线），零联网、零第三方版权素材。
//!
//! 规则：
//! - 只在开发库生效：库内 `.fullfold/dev-samples.json` 记录版本与创建的条目 id；
//!   清单齐全时重复启动不重复种；库里有非样例条目时自动模式不写入；
//! - 清单是清理的唯一依据：`reset` 只删除清单里的条目，不碰手动内容；
//! - 视频需要本机已有 ffmpeg（引擎目录）；缺失时跳过并在清单/通知注明，不硬失败。

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::api::{
    Backend, CaptureArticle, CaptureImage, CaptureKind, CapturePayload, CaptureReport,
    CaptureSource, ItemId, Result,
};
use crate::backend::Fullfold;
use crate::util::{atomic_write, atomic_write_json, hex_lower, meta_dir};

/// 样例集内容版本：内容变更时加一，旧版本会自动重建样例。
pub const SAMPLES_VERSION: u32 = 1;
/// 清单文件格式版本。
const MANIFEST_SCHEMA: u32 = 1;
/// 所有样例条目统一打的标签，便于人工识别与精确清理。
pub const SAMPLE_TAG: &str = "dev-samples";
const MANIFEST_NAME: &str = "dev-samples.json";

/// 种子执行结果状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DevSeedStatus {
    /// 本次种入了样例（新建或重建）。
    Seeded,
    /// 清单完整，无需动作。
    UpToDate,
    /// 库里有非样例条目，自动模式不写入。
    SkippedNonEmpty,
}

impl DevSeedStatus {
    /// 供界面 / 状态文件使用的稳定短名。
    pub fn as_str(self) -> &'static str {
        match self {
            DevSeedStatus::Seeded => "seeded",
            DevSeedStatus::UpToDate => "up-to-date",
            DevSeedStatus::SkippedNonEmpty => "skipped-nonempty",
        }
    }
}

/// 视频样例结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DevVideoStatus {
    /// 已生成并入库可离线播放。
    Attached,
    /// 本机没有 ffmpeg，按约定跳过。
    SkippedNoFfmpeg,
}

impl DevVideoStatus {
    /// 稳定短名。
    pub fn as_str(self) -> &'static str {
        match self {
            DevVideoStatus::Attached => "attached",
            DevVideoStatus::SkippedNoFfmpeg => "skipped-no-ffmpeg",
        }
    }
}

/// 一次种子的结果摘要。
#[derive(Debug, Clone)]
pub struct DevSeedOutcome {
    /// 状态。
    pub status: DevSeedStatus,
    /// 本轮实际新增条目数。
    pub seeded: usize,
    /// 视频样例结果。
    pub video: DevVideoStatus,
    /// 跳过的内容说明（如动图 WebP 因缺少 ffmpeg）。
    pub skipped: Vec<String>,
    /// 库内样例条目总数（含历史）。
    pub total_samples: usize,
}

/// 磁盘上的样例清单（`.fullfold/dev-samples.json`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DevSamplesManifest {
    /// 清单格式版本。
    pub schema: u32,
    /// 样例集内容版本。
    pub version: u32,
    /// 创建时间（RFC3339）。
    pub created_at: String,
    /// 创建的条目 id（reset 的唯一清理依据）。
    pub items: Vec<String>,
    /// 视频样例状态（`attached` / `skipped-no-ffmpeg`）。
    pub video: String,
    /// 跳过项说明。
    pub skipped: Vec<String>,
}

/// 清单路径：库根 `.fullfold/dev-samples.json`。
pub fn manifest_path(root: &Path) -> PathBuf {
    meta_dir(root).join(MANIFEST_NAME)
}

/// 读取清单；缺失或损坏按 `None` 处理（损坏时下次种子会重建）。
pub fn read_manifest(root: &Path) -> Option<DevSamplesManifest> {
    let text = std::fs::read_to_string(manifest_path(root)).ok()?;
    serde_json::from_str(&text).ok()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Decision {
    Seed { purge_old: bool },
    UpToDate,
    SkippedNonEmpty,
}

fn decide(
    manifest: Option<&DevSamplesManifest>,
    any_items: usize,
    sample_alive: usize,
) -> Decision {
    match manifest {
        None => {
            if any_items == 0 {
                Decision::Seed { purge_old: false }
            } else {
                Decision::SkippedNonEmpty
            }
        }
        Some(existing) => {
            if existing.version == SAMPLES_VERSION && sample_alive == existing.items.len() {
                return Decision::UpToDate;
            }
            let non_sample = any_items.saturating_sub(sample_alive);
            if non_sample > 0 {
                Decision::SkippedNonEmpty
            } else {
                // 旧版本或样例被删过：只清理清单里的旧样例再整组重建。
                Decision::Seed { purge_old: true }
            }
        }
    }
}

fn sample_alive_count(lib: &Fullfold, manifest: Option<&DevSamplesManifest>) -> usize {
    let Some(manifest) = manifest else {
        return 0;
    };
    manifest
        .items
        .iter()
        .filter(|id| lib.item(id).is_ok())
        .count()
}

fn any_item_count(lib: &Fullfold) -> Result<usize> {
    let counts = lib.counts()?;
    Ok(counts.all + counts.archived + counts.trashed)
}

/// 自动种子：仅在空白（或纯样例）开发库里补齐样例；重复启动零写入。
pub fn seed_if_needed(lib: &Fullfold, ffmpeg: Option<&Path>) -> Result<DevSeedOutcome> {
    let root = lib.info().root;
    let manifest = read_manifest(&root);
    let any = any_item_count(lib)?;
    let alive = sample_alive_count(lib, manifest.as_ref());
    match decide(manifest.as_ref(), any, alive) {
        Decision::UpToDate => Ok(DevSeedOutcome {
            status: DevSeedStatus::UpToDate,
            seeded: 0,
            video: video_status(manifest.as_ref()),
            skipped: Vec::new(),
            total_samples: alive,
        }),
        Decision::SkippedNonEmpty => Ok(DevSeedOutcome {
            status: DevSeedStatus::SkippedNonEmpty,
            seeded: 0,
            video: video_status(manifest.as_ref()),
            skipped: Vec::new(),
            total_samples: alive,
        }),
        Decision::Seed { purge_old } => {
            if purge_old {
                if let Some(old) = manifest.as_ref() {
                    purge_ids(lib, &old.items)?;
                }
            }
            seed_all(lib, &root, ffmpeg)
        }
    }
}

fn video_status(manifest: Option<&DevSamplesManifest>) -> DevVideoStatus {
    match manifest.map(|m| m.video.as_str()) {
        Some("attached") => DevVideoStatus::Attached,
        _ => DevVideoStatus::SkippedNoFfmpeg,
    }
}

fn purge_ids(lib: &Fullfold, ids: &[String]) -> Result<usize> {
    let alive: Vec<ItemId> = ids
        .iter()
        .filter(|id| lib.item(id).is_ok())
        .cloned()
        .collect();
    if alive.is_empty() {
        return Ok(0);
    }
    // `purge` 只处理回收站内条目：先移入回收站再永久删除（与手动删除同语义）。
    lib.trash(&alive)?;
    lib.purge(&alive)
}

/// 手动重置：按清单精确删除样例条目并移除清单；不碰任何手动条目。
pub fn reset(lib: &Fullfold) -> Result<usize> {
    let root = lib.info().root;
    let manifest = read_manifest(&root);
    let mut removed = 0usize;
    if let Some(manifest) = manifest.as_ref() {
        removed = purge_ids(lib, &manifest.items)?;
    }
    let path = manifest_path(&root);
    if path.exists() {
        std::fs::remove_file(&path)?;
    }
    Ok(removed)
}

// ---------------------------------------------------------------- 生成与入库

#[derive(Clone)]
struct SeedImage {
    name: &'static str,
    alt: &'static str,
    bytes: Vec<u8>,
    ext: &'static str,
    width: u32,
    height: u32,
}

fn encode_png(img: &image::RgbaImage) -> Option<Vec<u8>> {
    let mut buf = Vec::new();
    image::DynamicImage::ImageRgba8(img.clone())
        .write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
        .ok()?;
    Some(buf)
}

fn encode_jpeg(img: &image::RgbImage, quality: u8) -> Option<Vec<u8>> {
    let mut buf = Vec::new();
    let mut cursor = std::io::Cursor::new(&mut buf);
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut cursor, quality)
        .encode_image(&image::DynamicImage::ImageRgb8(img.clone()))
        .ok()?;
    Some(buf)
}

fn gradient_rgba(w: u32, h: u32, from: [u8; 3], to: [u8; 3], alpha: bool) -> image::RgbaImage {
    image::RgbaImage::from_fn(w, h, |x, y| {
        let tx = x as f32 / (w.max(2) - 1) as f32;
        let ty = y as f32 / (h.max(2) - 1) as f32;
        let t = (tx * 0.65 + ty * 0.35).clamp(0.0, 1.0);
        let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
        image::Rgba([
            mix(from[0], to[0]),
            mix(from[1], to[1]),
            mix(from[2], to[2]),
            if alpha { 255 } else { 255 },
        ])
    })
}

/// 12 张画廊素材：不同尺寸/宽高比 + GIF 动图 + WebP 动图（需要 ffmpeg）。
fn gallery_images(ffmpeg: Option<&Path>, skipped: &mut Vec<String>) -> Vec<SeedImage> {
    let mut out = Vec::new();
    let mut push_png = |name: &'static str, alt: &'static str, img: image::RgbaImage| {
        if let Some(bytes) = encode_png(&img) {
            out.push(SeedImage {
                name,
                alt,
                bytes,
                ext: "png",
                width: img.width(),
                height: img.height(),
            });
        }
    };
    push_png("g01-landscape", "样例图片 · 16:9 渐变", gradient_rgba(1600, 900, [38, 84, 168], [255, 170, 90], false));
    push_png("g02-portrait", "样例图片 · 竖版渐变", gradient_rgba(900, 1600, [34, 40, 60], [120, 90, 220], false));
    push_png("g03-square", "样例图片 · 1:1 圆环", rings(1200, 1200, [240, 96, 70], [255, 220, 120]));
    push_png("g04-panorama-stripes", "样例图片 · 超宽条纹", stripes(2000, 800));
    push_png("g05-alpha-shapes", "样例图片 · 透明底图形", shapes(800, 800));
    push_png("g06-hero-wide", "样例图片 · 21:9 晨雾", gradient_rgba(2400, 600, [90, 130, 150], [230, 240, 245], false));
    push_png("g07-portrait-1080", "样例图片 · 9:16 霓虹", gradient_rgba(1080, 1920, [20, 20, 45], [240, 80, 160], false));
    push_png("g08-small", "样例图片 · 512 方图", rings(512, 512, [40, 160, 120], [220, 255, 200]));

    if let Some(jpeg) = encode_jpeg(&gradient_rgb(640, 480, [200, 120, 60], [80, 40, 20]), 86) {
        out.push(SeedImage { name: "g09-jpeg-4x3", alt: "样例图片 · JPEG 4:3", bytes: jpeg, ext: "jpg", width: 640, height: 480 });
    }
    if let Some(jpeg) = encode_jpeg(&gradient_rgb(1600, 1000, [30, 60, 90], [180, 220, 240]), 86) {
        out.push(SeedImage { name: "g10-jpeg-wide", alt: "样例图片 · JPEG 宽幅", bytes: jpeg, ext: "jpg", width: 1600, height: 1000 });
    }

    // GIF 动图：纯 image crate 编码，任何环境都可用。
    if let Some(gif) = animated_gif() {
        out.push(SeedImage { name: "g11-gif-animated", alt: "样例动图 · GIF", bytes: gif, ext: "gif", width: 320, height: 200 });
    } else {
        skipped.push("GIF 动图生成失败".to_string());
    }

    // WebP 动图：本机 ffmpeg 用 libwebp_anim 生成；缺失则跳过不硬失败。
    match ffmpeg {
        Some(ff) => match animated_webp(ff) {
            Some(bytes) => out.push(SeedImage {
                name: "g12-webp-animated",
                alt: "样例动图 · WebP",
                bytes,
                ext: "webp",
                width: 320,
                height: 200,
            }),
            None => skipped.push("WebP 动图生成失败（ffmpeg 缺少 libwebp）".to_string()),
        },
        None => skipped.push("WebP 动图跳过（未安装 ffmpeg）".to_string()),
    }
    out
}

fn gradient_rgb(w: u32, h: u32, from: [u8; 3], to: [u8; 3]) -> image::RgbImage {
    let rgba = gradient_rgba(w, h, from, to, false);
    image::DynamicImage::ImageRgba8(rgba).to_rgb8()
}

fn rings(w: u32, h: u32, inner: [u8; 3], outer: [u8; 3]) -> image::RgbaImage {
    let cx = w as f32 / 2.0;
    let cy = h as f32 / 2.0;
    let max_r = (cx * cx + cy * cy).sqrt();
    image::RgbaImage::from_fn(w, h, |x, y| {
        let dx = x as f32 - cx;
        let dy = y as f32 - cy;
        let r = (dx * dx + dy * dy).sqrt() / max_r;
        let band = ((r * 18.0).sin() * 0.5 + 0.5).clamp(0.0, 1.0);
        let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * band) as u8;
        image::Rgba([mix(inner[0], outer[0]), mix(inner[1], outer[1]), mix(inner[2], outer[2]), 255])
    })
}

fn stripes(w: u32, h: u32) -> image::RgbaImage {
    image::RgbaImage::from_fn(w, h, |x, y| {
        let stripe = ((x / 64 + y / 64) % 2) as u8;
        let base = if stripe == 0 { [42, 54, 92, 255] } else { [232, 236, 244, 255] };
        image::Rgba(base)
    })
}

fn shapes(w: u32, h: u32) -> image::RgbaImage {
    let mut img = image::RgbaImage::new(w, h);
    for (cx, cy, r, color) in [
        (w as i32 / 3, h as i32 / 3, (w / 4) as i32, [244u8, 120, 90, 255u8]),
        (2 * w as i32 / 3, h as i32 / 2, (w / 5) as i32, [70, 130, 240, 255]),
        (w as i32 / 2, 2 * h as i32 / 3, (w / 6) as i32, [80, 200, 140, 255]),
    ] {
        for y in (cy - r).max(0)..(cy + r).min(h as i32) {
            for x in (cx - r).max(0)..(cx + r).min(w as i32) {
                let dx = x - cx;
                let dy = y - cy;
                if dx * dx + dy * dy <= r * r {
                    img.put_pixel(x as u32, y as u32, image::Rgba(color));
                }
            }
        }
    }
    img
}

fn gif_frame(t: f32) -> image::RgbaImage {
    let (w, h) = (320u32, 200u32);
    image::RgbaImage::from_fn(w, h, |x, y| {
        let phase = x as f32 / w as f32 + t;
        let r = ((phase * std::f32::consts::TAU).sin() * 0.5 + 0.5) * 255.0;
        let g = ((phase * std::f32::consts::TAU + 2.1).sin() * 0.5 + 0.5) * 255.0;
        let b = ((y as f32 / h as f32) * 255.0) as u8;
        image::Rgba([r as u8, g as u8, b, 255])
    })
}

fn animated_gif() -> Option<Vec<u8>> {
    use image::codecs::gif::{GifEncoder, Repeat};
    use image::Frame;
    let mut buf = Vec::new();
    {
        let mut encoder = GifEncoder::new(&mut buf);
        encoder.set_repeat(Repeat::Infinite).ok()?;
        for i in 0..8 {
            let frame = Frame::from_parts(gif_frame(i as f32 / 8.0), 0, 0, image::Delay::from_numer_denom_ms(120, 1));
            encoder.encode_frame(frame).ok()?;
        }
    }
    Some(buf)
}

fn animated_webp(ffmpeg: &Path) -> Option<Vec<u8>> {
    let dir = std::env::temp_dir().join(format!("fullfold-dev-samples-webp-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).ok()?;
    for i in 0..8 {
        let png = encode_png(&gif_frame(i as f32 / 8.0))?;
        std::fs::write(dir.join(format!("f_{i:03}.png")), png).ok()?;
    }
    let out = dir.join("anim.webp");
    let pattern = dir.join("f_%03d.png");
    let status = std::process::Command::new(ffmpeg)
        .args(["-y", "-hide_banner", "-loglevel", "error", "-framerate", "8", "-i"])
        .arg(&pattern)
        .args(["-loop", "0", "-pix_fmt", "yuva420p"])
        .arg(&out)
        .status()
        .ok()?;
    let bytes = status.success().then(|| std::fs::read(&out).ok()).flatten();
    let _ = std::fs::remove_dir_all(&dir);
    bytes
}

/// 生成 10 秒测试视频与封面；需要 ffmpeg（libopenh264 + aac）。
fn render_video(ffmpeg: &Path) -> Option<(Vec<u8>, Vec<u8>)> {
    let dir = std::env::temp_dir().join(format!("fullfold-dev-samples-video-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).ok()?;
    let mp4 = dir.join("sample.mp4");
    let poster = dir.join("poster.jpg");
    let status = std::process::Command::new(ffmpeg)
        .args(["-y", "-hide_banner", "-loglevel", "error",
            "-f", "lavfi", "-i", "testsrc2=size=640x360:rate=24:duration=10",
            "-f", "lavfi", "-i", "sine=frequency=440:duration=10",
            "-c:v", "libopenh264", "-pix_fmt", "yuv420p", "-b:v", "800k",
            "-c:a", "aac", "-shortest", "-movflags", "+faststart"])
        .arg(&mp4)
        .status()
        .ok()?;
    if !status.success() {
        let _ = std::fs::remove_dir_all(&dir);
        return None;
    }
    let poster_status = std::process::Command::new(ffmpeg)
        .args(["-y", "-hide_banner", "-loglevel", "error", "-ss", "1", "-i"])
        .arg(&mp4)
        .args(["-frames:v", "1", "-q:v", "3"])
        .arg(&poster)
        .status()
        .ok()?;
    let result = if poster_status.success() {
        std::fs::read(&mp4).ok().zip(std::fs::read(&poster).ok())
    } else {
        None
    };
    let _ = std::fs::remove_dir_all(&dir);
    result
}

// ---------------------------------------------------------------- 合成页面

struct PageRoute {
    path: String,
    body: Vec<u8>,
    content_type: &'static str,
}

/// 一次性本机静态服务：只监听 127.0.0.1 的随机端口，种子结束即关闭。
struct LocalServer {
    base: String,
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl LocalServer {
    fn start(routes: Vec<PageRoute>) -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;
        let base = format!("http://127.0.0.1:{}", addr.port());
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = stop.clone();
        let map: HashMap<String, PageRoute> = routes
            .into_iter()
            .map(|route| (route.path.clone(), route))
            .collect();
        let handle = std::thread::spawn(move || {
            while !stop_thread.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        // macOS/BSD 上 accept() 出来的连接会继承 listener 的 O_NONBLOCK，
                        // 必须显式切回阻塞态，否则紧接着的 read() 在高并发下立刻 WouldBlock，
                        // 请求行被当成空串回退为 "/" 并返回 404。
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(4)));
                        let mut buf = [0u8; 8192];
                        let mut used = 0usize;
                        while used < buf.len() {
                            match stream.read(&mut buf[used..]) {
                                Ok(0) => break,
                                Ok(n) => {
                                    used += n;
                                    if buf[..used].windows(4).any(|w| w == b"\r\n\r\n") {
                                        break;
                                    }
                                }
                                Err(ref error)
                                    if error.kind() == std::io::ErrorKind::Interrupted =>
                                {
                                    continue;
                                }
                                // 读超时（WouldBlock）或连接异常：按不完整请求收尾，
                                // 继续回到 accept 循环，绝不让服务线程退出。
                                Err(_) => break,
                            }
                        }
                        let request = String::from_utf8_lossy(&buf[..used]);
                        let path = request
                            .lines()
                            .next()
                            .and_then(|line| line.split_whitespace().nth(1))
                            .unwrap_or("/")
                            .to_string();
                        let route = map.get(path.split('?').next().unwrap_or(&path));
                        let (status, content_type, body): (&str, &str, &[u8]) = match route {
                            Some(route) => ("200 OK", route.content_type, &route.body),
                            None => ("404 Not Found", "text/plain; charset=utf-8", b"not found"),
                        };
                        let head = format!(
                            "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(head.as_bytes());
                        let _ = stream.write_all(body);
                    }
                    Err(ref error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    Err(ref error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
        });
        Ok(Self { base, stop, handle: Some(handle) })
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.base, path)
    }
}

impl Drop for LocalServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn fetch_page(url: &str) -> Option<String> {
    let agent = ureq::builder().timeout(Duration::from_secs(5)).build();
    let response = agent.get(url).call().ok()?;
    let mut text = String::new();
    response
        .into_reader()
        .take(4 * 1024 * 1024)
        .read_to_string(&mut text)
        .ok()?;
    Some(text)
}

struct ArticleSpec {
    slug: &'static str,
    page_path: &'static str,
    url: &'static str,
    title: &'static str,
    author: &'static str,
    date: &'static str,
    excerpt: &'static str,
    markdown: String,
    html_body: String,
    images: Vec<SeedImage>,
}

const PAGE_CSS: &str = r#"
:root { color-scheme: light dark; }
body { margin: 0; background: #fff; color: #1f2328; font-family: "Segoe UI", "PingFang SC", "Microsoft YaHei", sans-serif; }
@media (prefers-color-scheme: dark) { body { background: #16181d; color: #e6e8eb; } .meta { color: #9aa0a8; } pre { background: #22262e; } th { background: #22262e; } }
.header { padding: 14px 22px; border-bottom: 1px solid rgba(127,127,127,.25); font-weight: 600; color: #056de8; }
@media (prefers-color-scheme: dark) { .header { color: #6ca8ff; } }
article { max-width: 720px; margin: 0 auto; padding: 24px 22px 48px; line-height: 1.75; }
h1 { font-size: 26px; line-height: 1.35; margin: 8px 0 10px; }
.meta { color: #646a73; font-size: 13px; margin-bottom: 18px; }
p { margin: 14px 0; }
.math { font-family: "Cambria Math", "STIX Two Math", serif; background: rgba(127,127,127,.12); border-radius: 4px; padding: 1px 5px; }
.block-math { display: block; text-align: center; font-family: "Cambria Math", "STIX Two Math", serif; font-size: 18px; margin: 18px 0; }
pre { background: #f3f5f8; border-radius: 8px; padding: 14px; overflow-x: auto; font-size: 13px; }
code { font-family: "Cascadia Code", Consolas, monospace; }
table { border-collapse: collapse; width: 100%; margin: 16px 0; font-size: 14px; }
th, td { border: 1px solid rgba(127,127,127,.35); padding: 7px 10px; text-align: left; }
th { background: #f3f5f8; }
figure { margin: 18px 0; }
figure img { width: 100%; border-radius: 10px; display: block; }
figcaption { color: #646a73; font-size: 12.5px; text-align: center; margin-top: 6px; }
blockquote { margin: 16px 0; padding: 8px 14px; border-left: 3px solid #056de8; background: rgba(5,109,232,.06); }
"#;

fn article_specs(base: &str) -> Vec<ArticleSpec> {
    let mut out = Vec::new();

    // 文章一：瑞利散射（公式 + 代码 + 表格 + 三图，首图做封面）。
    let a1_images = vec![
        SeedImage { name: "a1-hero", alt: "瑞利散射示意 · 大气层", bytes: encode_png(&gradient_rgba(1600, 700, [30, 90, 200], [250, 200, 120], false)).unwrap_or_default(), ext: "png", width: 1600, height: 700 },
        SeedImage { name: "a1-spectrum", alt: "可见光谱强度分布", bytes: encode_png(&spectrum(1200, 400)).unwrap_or_default(), ext: "png", width: 1200, height: 400 },
        SeedImage { name: "a1-sky", alt: "不同太阳高度下的天空颜色", bytes: encode_png(&gradient_rgba(1200, 600, [240, 150, 90], [40, 90, 200], false)).unwrap_or_default(), ext: "png", width: 1200, height: 600 },
    ];
    let a1_url = format!("{base}/img/a1-hero.png");
    let a1_spectrum = format!("{base}/img/a1-spectrum.png");
    let a1_sky = format!("{base}/img/a1-sky.png");
    let a1_markdown = format!(
        "# 从第一性原理理解天空的颜色：瑞利散射的推导\n\n\
         > 样例文章（Fullfold Dev 生成）：内容与配图均为本地合成，用于演示公式、代码块、表格与离线快照渲染。\n\n\
         为什么晴朗的天空是蓝色的？从第一性原理出发，大气分子对入射阳光的散射强度与波长存在强依赖：\n\n\
         行内公式 $I(\\lambda) \\propto \\lambda^{{-4}}$ 表明短波长的蓝光被散射得更充分。把散射截面写成完整形式：\n\n\
         $$\\sigma(\\lambda)=\\frac{{8\\pi}}{{3}}\\left(\\frac{{n^2-1}}{{n^2+2}}\\right)^2\\frac{{d^6}}{{\\lambda^4}}$$\n\n\
         ![大气层示意]({a1_url})\n\n\
         用一段小脚本按波长权重估算散射强度差异：\n\n\
         ```python\n\
         import math\n\n\
         def rayleigh(lmbda_nm: float) -> float:\n\
         \x20   return (550.0 / lmbda_nm) ** 4\n\n\
         for name, nm in ((\"red\", 650), (\"green\", 530), (\"blue\", 450)):\n\
         \x20   print(name, round(rayleigh(nm), 3))\n\
         ```\n\n\
         计算结果与直觉一致：450nm 的蓝光权重约为 650nm 红光的 4.4 倍。\n\n\
         ![光谱强度]({a1_spectrum})\n\n\
         | 波长 (nm) | 颜色 | 相对散射强度 |\n\
         | --- | --- | --- |\n\
         | 450 | 蓝 | 4.44 |\n\
         | 530 | 绿 | 1.16 |\n\
         | 650 | 红 | 0.51 |\n\n\
         日落时阳光穿过更厚的大气层，蓝光几乎被散射殆尽，于是天空与云层被染成橙红——同一原理的另一面：\n\n\
         ![不同太阳高度的天空颜色]({a1_sky})\n\n\
         这就是“天空为什么是蓝的”的第一性原理解释：**散射强度随波长四次方反比**，短波优先被送往你的眼睛。\n",
        a1_url = a1_url, a1_spectrum = a1_spectrum, a1_sky = a1_sky
    );
    let a1_html = format!(
        "<!DOCTYPE html><html lang=\"zh-CN\"><head><meta charset=\"utf-8\"><title>{title}</title><style>{css}</style></head><body>\
         <div class=\"header\">知乎 · 专栏</div><article><h1>{title}</h1>\
         <div class=\"meta\">{author} · 发布于 {date} · 约 6 分钟阅读</div>\
         <blockquote>样例文章（Fullfold Dev 生成）：内容与配图均为本地合成。</blockquote>\
         <p>为什么晴朗的天空是蓝色的？从第一性原理出发，大气分子对入射阳光的散射强度与波长存在强依赖：</p>\
         <p>行内公式 <span class=\"math\">I(λ) ∝ λ<sup>-4</sup></span> 表明短波长的蓝光被散射得更充分。把散射截面写成完整形式：</p>\
         <div class=\"block-math\">σ(λ) = (8π/3) · ((n²−1)/(n²+2))² · d⁶/λ⁴</div>\
         <figure><img src=\"{img1}\" alt=\"大气层示意\"><figcaption>大气层与入射阳光示意</figcaption></figure>\
         <p>用一段小脚本按波长权重估算散射强度差异：</p>\
         <pre><code>import math\n\ndef rayleigh(lmbda_nm: float) -&gt; float:\n    return (550.0 / lmbda_nm) ** 4\n\nfor name, nm in ((\"red\", 650), (\"green\", 530), (\"blue\", 450)):\n    print(name, round(rayleigh(nm), 3))</code></pre>\
         <p>计算结果与直觉一致：450nm 的蓝光权重约为 650nm 红光的 4.4 倍。</p>\
         <figure><img src=\"{img2}\" alt=\"光谱强度\"><figcaption>可见光谱强度分布</figcaption></figure>\
         <table><thead><tr><th>波长 (nm)</th><th>颜色</th><th>相对散射强度</th></tr></thead>\
         <tbody><tr><td>450</td><td>蓝</td><td>4.44</td></tr><tr><td>530</td><td>绿</td><td>1.16</td></tr><tr><td>650</td><td>红</td><td>0.51</td></tr></tbody></table>\
         <p>日落时阳光穿过更厚的大气层，蓝光几乎被散射殆尽，于是天空与云层被染成橙红——同一原理的另一面：</p>\
         <figure><img src=\"{img3}\" alt=\"不同太阳高度下的天空颜色\"><figcaption>不同太阳高度下的天空颜色</figcaption></figure>\
         <p>这就是“天空为什么是蓝的”的第一性原理解释：散射强度随波长四次方反比，短波优先被送往你的眼睛。</p>\
         </article></body></html>",
        title = "从第一性原理理解天空的颜色：瑞利散射的推导",
        author = "样例作者 · 瑞利",
        date = "2026-12-10",
        css = PAGE_CSS,
        img1 = a1_url, img2 = a1_spectrum, img3 = a1_sky
    );
    out.push(ArticleSpec {
        slug: "a1",
        page_path: "/p/a1",
        url: "https://zhuanlan.zhihu.com/p/900000001",
        title: "从第一性原理理解天空的颜色：瑞利散射的推导",
        author: "样例作者 · 瑞利",
        date: "2026-12-10",
        excerpt: "从波长四次方反比出发推导天空为何是蓝色，附公式、代码与光谱表。",
        markdown: a1_markdown,
        html_body: a1_html,
        images: a1_images,
    });

    // 文章二：本地优先同步设计（代码 + 表格 + 两图）。
    let b1 = format!("{base}/img/b1-hero.png");
    let b2 = format!("{base}/img/b1-conflict.png");
    let b2_markdown = format!(
        "# 本地优先应用的同步层设计：冲突、合并与可恢复\n\n\
         > 样例文章（Fullfold Dev 生成）：内容与配图均为本地合成，用于演示长文与离线快照。\n\n\
         本地优先（local-first）应用把磁盘上的纯文件当作真相源，同步只是锦上添花。合并策略必须满足交换律与幂等：\n\n\
         计数器型字段可以用 $u_{{\\text{{new}}}} = \\max(a, b) + 1$ 收敛，文本块则按下标区间取并集：\n\n\
         $$R = A \\cup B,\\quad A \\cap B \\text{{ 按后写入者胜}}$$\n\n\
         ![同步拓扑]({b1})\n\n\
         一个最小的合并循环（Rust 伪代码）：\n\n\
         ```rust\n\
         fn merge(local: &Doc, remote: &Doc) -> Doc {{\n\
         \x20   let mut out = local.clone();\n\
         \x20   for (block_id, block) in &remote.blocks {{\n\
         \x20       out.blocks.entry(block_id.clone())\n\
         \x20           .and_modify(|mine| {{\n\
         \x20               if block.updated_at > mine.updated_at {{ *mine = block.clone(); }}\n\
         \x20           }})\n\
         \x20           .or_insert_with(|| block.clone());\n\
         \x20   }}\n\
         \x20   out\n\
         }}\n\
         ```\n\n\
         工程取舍对照表：\n\n\
         | 策略 | 收敛性 | 实现成本 | 适用对象 |\n\
         | --- | --- | --- | --- |\n\
         | 后写入者胜 | 强 | 低 | 单字段 / 图片元数据 |\n\
         | 块级合并 | 中 | 中 | Markdown 文档 |\n\
         | CRDT | 强 | 高 | 协作编辑 |\n\n\
         ![冲突合并示意]({b2})\n\n\
         最后一条守则：任何同步失败都必须可恢复——保留冲突副本、写清原因、让用户一键重试，而不是静默丢弃数据。\n",
        b1 = b1, b2 = b2
    );
    let b2_html = format!(
        "<!DOCTYPE html><html lang=\"zh-CN\"><head><meta charset=\"utf-8\"><title>{title}</title><style>{css}</style></head><body>\
         <div class=\"header\">知乎 · 专栏</div><article><h1>{title}</h1>\
         <div class=\"meta\">{author} · 发布于 {date} · 约 5 分钟阅读</div>\
         <blockquote>样例文章（Fullfold Dev 生成）：内容与配图均为本地合成。</blockquote>\
         <p>本地优先（local-first）应用把磁盘上的纯文件当作真相源，同步只是锦上添花。合并策略必须满足交换律与幂等：</p>\
         <p>计数器型字段可以用 <span class=\"math\">u′ = max(a, b) + 1</span> 收敛，文本块则按下标区间取并集：</p>\
         <div class=\"block-math\">R = A ∪ B，A ∩ B 按后写入者胜</div>\
         <figure><img src=\"{img1}\" alt=\"同步拓扑\"><figcaption>同步拓扑示意</figcaption></figure>\
         <p>一个最小的合并循环（Rust 伪代码）：</p>\
         <pre><code>fn merge(local: &amp;Doc, remote: &amp;Doc) -&gt; Doc {{\n    let mut out = local.clone();\n    for (block_id, block) in &amp;remote.blocks {{\n        out.blocks.entry(block_id.clone())\n            .and_modify(|mine| {{\n                if block.updated_at &gt; mine.updated_at {{ *mine = block.clone(); }}\n            }})\n            .or_insert_with(|| block.clone());\n    }}\n    out\n}}</code></pre>\
         <table><thead><tr><th>策略</th><th>收敛性</th><th>实现成本</th><th>适用对象</th></tr></thead>\
         <tbody><tr><td>后写入者胜</td><td>强</td><td>低</td><td>单字段 / 图片元数据</td></tr>\
         <tr><td>块级合并</td><td>中</td><td>中</td><td>Markdown 文档</td></tr>\
         <tr><td>CRDT</td><td>强</td><td>高</td><td>协作编辑</td></tr></tbody></table>\
         <figure><img src=\"{img2}\" alt=\"冲突合并示意\"><figcaption>冲突合并示意</figcaption></figure>\
         <p>最后一条守则：任何同步失败都必须可恢复——保留冲突副本、写清原因、让用户一键重试，而不是静默丢弃数据。</p>\
         </article></body></html>",
        title = "本地优先应用的同步层设计：冲突、合并与可恢复",
        author = "样例作者 · 同步",
        date = "2026-12-09",
        css = PAGE_CSS,
        img1 = b1, img2 = b2
    );
    let b_images = vec![
        SeedImage { name: "b1-hero", alt: "同步拓扑", bytes: encode_png(&gradient_rgba(1400, 900, [24, 40, 70], [90, 170, 220], false)).unwrap_or_default(), ext: "png", width: 1400, height: 900 },
        SeedImage { name: "b1-conflict", alt: "冲突合并示意", bytes: encode_png(&rings(1000, 600, [220, 90, 60], [250, 220, 160])).unwrap_or_default(), ext: "png", width: 1000, height: 600 },
    ];
    out.push(ArticleSpec {
        slug: "b1",
        page_path: "/p/b1",
        url: "https://zhuanlan.zhihu.com/p/900000002",
        title: "本地优先应用的同步层设计：冲突、合并与可恢复",
        author: "样例作者 · 同步",
        date: "2026-12-09",
        excerpt: "从交换律与幂等出发，比较后写入者胜、块级合并与 CRDT 的工程取舍。",
        markdown: b2_markdown,
        html_body: b2_html,
        images: b_images,
    });
    out
}

fn spectrum(w: u32, h: u32) -> image::RgbaImage {
    image::RgbaImage::from_fn(w, h, |x, y| {
        let t = x as f32 / w as f32;
        let r = (255.0 * (1.0 - t) * (1.0 - (y as f32 / h as f32) * 0.2)) as u8;
        let b = (255.0 * t) as u8;
        let g = (140.0 * (1.0 - (2.0 * t - 1.0).abs())) as u8;
        image::Rgba([r, g, b, 255])
    })
}

fn base64(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        out.push(TABLE[(b[0] >> 2) as usize] as char);
        out.push(TABLE[(((b[0] & 0x03) << 4) | (b[1] >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(((b[1] & 0x0f) << 2) | (b[2] >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(b[2] & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn data_url(ext: &str, bytes: &[u8]) -> String {
    let mime = match ext {
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        _ => "image/png",
    };
    format!("data:{mime};base64,{}", base64(bytes))
}

/// 站点图标：64×64 PNG（知乎蓝橙小方块）。
fn site_icon() -> Option<String> {
    let mut img = image::RgbaImage::from_fn(64, 64, |x, y| {
        let orange = x < 34 && y < 34;
        let base = if orange { [255u8, 153, 51, 255] } else { [5, 109, 232, 255] };
        let edge = x < 2 || y < 2 || x > 61 || y > 61;
        image::Rgba(if edge { [255, 255, 255, 255] } else { base })
    });
    // 中间的白色圆点，避免纯色块。
    for y in 24..40 {
        for x in 24..40 {
            let dx = x as i32 - 32;
            let dy = y as i32 - 32;
            if dx * dx + dy * dy <= 64 {
                img.put_pixel(x, y, image::Rgba([255, 255, 255, 255]));
            }
        }
    }
    encode_png(&img).map(|bytes| data_url("png", &bytes))
}

fn gallery_payload(images: &[SeedImage]) -> CapturePayload {
    let source = CaptureSource {
        url: "https://www.zhihu.com/pin/dev-samples-gallery".to_string(),
        title: "开发版样例图片集".to_string(),
        site: "知乎".to_string(),
        author: Some("样例作者 · 图片".to_string()),
        published_at: Some("2026-12-09".to_string()),
        excerpt: Some("不同尺寸、宽高比与动图格式的本地合成素材。".to_string()),
        private_url: None,
    };
    let images = images
        .iter()
        .map(|image| CaptureImage {
            url: format!("https://pic.example.com/dev-samples/{}.{}", image.name, image.ext),
            alt: image.alt.to_string(),
            caption: image.alt.to_string(),
            width: image.width,
            height: image.height,
            role: "inline".to_string(),
            data_base64: Some(data_url(image.ext, &image.bytes)),
            ..Default::default()
        })
        .collect();
    CapturePayload {
        video: None,
        videos: Vec::new(),
        refresh: false,
        kind: CaptureKind::Images,
        source,
        images,
        article: None,
        tags: vec![SAMPLE_TAG.to_string()],
        folders: Vec::new(),
        note: String::new(),
        site_icon: None,
        author_avatar: None,
    }
}

fn noop_progress(_: crate::api::ImportProgress) {}

fn seed_all(lib: &Fullfold, root: &Path, ffmpeg: Option<&Path>) -> Result<DevSeedOutcome> {
    let mut skipped: Vec<String> = Vec::new();
    let mut created: Vec<ItemId> = Vec::new();

    // 画廊素材（动图 WebP 需要 ffmpeg，缺失时跳过并注明）。
    let gallery = gallery_images(ffmpeg, &mut skipped);
    let report: CaptureReport = lib.save_capture(&gallery_payload(&gallery), &mut noop_progress)?;
    created.extend(report.items.iter().cloned());

    // 两篇知乎式文章：合成页面由本机一次性静态服务提供，经真实捕获/快照管线入库。
    let specs = article_specs("http://127.0.0.1:0");
    let mut image_routes: Vec<(String, Vec<u8>)> = Vec::new();
    for spec in &specs {
        for image in &spec.images {
            image_routes.push((format!("/img/{}.{}", image.name, image.ext), image.bytes.clone()));
        }
    }
    // 用占位前缀先把页面渲染好，拿到真实端口后再替换正文与快照里的图片地址。
    let server = LocalServer::start({
        let mut placeholder_routes = Vec::new();
        for spec in &specs {
            placeholder_routes.push(PageRoute {
                path: spec.page_path.to_string(),
                body: spec.html_body.clone().into_bytes(),
                content_type: "text/html; charset=utf-8",
            });
        }
        for (path, bytes) in &image_routes {
            placeholder_routes.push(PageRoute {
                path: path.clone(),
                body: bytes.clone(),
                content_type: "image/png",
            });
        }
        placeholder_routes
    })?;
    // 页面里写的是相对地址？不——直接重写为带真实端口的绝对地址，走与扩展一致的内联映射。
    for spec in &specs {
        let page_url = server.url(spec.page_path);
        let html = fetch_page(&page_url).unwrap_or_else(|| spec.html_body.clone());
        let html = html.replace("http://127.0.0.1:0", &server.base);
        let markdown = spec.markdown.replace("http://127.0.0.1:0", &server.base);
        let normalized = ArticleSpec {
            slug: spec.slug,
            page_path: spec.page_path,
            url: spec.url,
            title: spec.title,
            author: spec.author,
            date: spec.date,
            excerpt: spec.excerpt,
            markdown,
            html_body: html,
            images: spec.images.clone(),
        };
        let payload = article_payload_normalized(&normalized, &server.base);
        let report = lib.save_capture(&payload, &mut noop_progress)?;
        created.extend(report.items.iter().cloned());
    }
    drop(server);

    // 视频：本机 ffmpeg 生成 10 秒 mp4，秒存 + 本地挂载，走正常视频条目结构。
    let mut video_status = DevVideoStatus::SkippedNoFfmpeg;
    if let Some(ff) = ffmpeg {
        match render_video(ff) {
            Some((mp4, poster)) => {
                let request = crate::video::VideoClippingRequest {
                    page_url: "https://www.bilibili.com/video/BV1devSAMPLE1".to_string(),
                    media_url: None,
                    title: "开发版样例视频 · 10 秒合成画面".to_string(),
                    poster: Some(data_url("jpg", &poster)),
                    platform: Some("bilibili".to_string()),
                    captured_at: Some("2026-12-09T10:00:00Z".to_string()),
                    duration_ms: Some(10_000),
                    expected_bytes: Some(mp4.len() as u64),
                    tags: Vec::new(),
                    folders: Vec::new(),
                    private_url: None,
                };
                match lib.save_video_clipping(&request) {
                    Ok(outcome) => {
                        if !outcome.duplicate {
                            if let Err(error) = attach_local_video(lib, &outcome.id, &mp4) {
                                skipped.push(format!("视频文件挂载失败：{error}"));
                            } else {
                                let _ = lib.patch(
                                    &outcome.id,
                                    &crate::api::Patch {
                                        add_tags: vec![SAMPLE_TAG.to_string()],
                                        ..Default::default()
                                    },
                                );
                                video_status = DevVideoStatus::Attached;
                            }
                        } else {
                            video_status = DevVideoStatus::Attached;
                        }
                        created.push(outcome.id);
                    }
                    Err(error) => skipped.push(format!("视频入库失败：{error}")),
                }
            }
            None => skipped.push("视频样例跳过（ffmpeg 生成失败）".to_string()),
        }
    } else {
        skipped.push("视频样例跳过（未安装 ffmpeg）".to_string());
    }

    created.sort();
    created.dedup();
    let manifest = DevSamplesManifest {
        schema: MANIFEST_SCHEMA,
        version: SAMPLES_VERSION,
        created_at: crate::util::ms_to_rfc3339(crate::util::now_ms()),
        items: created.clone(),
        video: video_status.as_str().to_string(),
        skipped: skipped.clone(),
    };
    atomic_write_json(&manifest_path(root), &manifest)?;

    Ok(DevSeedOutcome {
        status: DevSeedStatus::Seeded,
        seeded: created.len(),
        video: video_status,
        skipped,
        total_samples: created.len(),
    })
}

fn article_payload_normalized(spec: &ArticleSpec, base: &str) -> CapturePayload {
    let mut images = Vec::new();
    for (index, image) in spec.images.iter().enumerate() {
        images.push(CaptureImage {
            url: format!("{base}/img/{}.{}", image.name, image.ext),
            alt: image.alt.to_string(),
            caption: image.alt.to_string(),
            width: image.width,
            height: image.height,
            role: if index == 0 { "cover".to_string() } else { "inline".to_string() },
            data_base64: Some(data_url(image.ext, &image.bytes)),
            ..Default::default()
        });
    }
    CapturePayload {
        video: None,
        videos: Vec::new(),
        refresh: false,
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: spec.url.to_string(),
            title: spec.title.to_string(),
            site: "知乎".to_string(),
            author: Some(spec.author.to_string()),
            published_at: Some(spec.date.to_string()),
            excerpt: Some(spec.excerpt.to_string()),
            private_url: None,
        },
        images,
        article: Some(CaptureArticle {
            markdown: spec.markdown.clone(),
            html: spec.html_body.clone(),
            text: String::new(),
            reading_min: 0,
            template: None,
            chat: None,
            ..CaptureArticle::default()
        }),
        tags: vec![SAMPLE_TAG.to_string()],
        folders: Vec::new(),
        note: String::new(),
        site_icon: site_icon(),
        author_avatar: None,
    }
}

/// 把本地生成的 mp4 挂到已入库的视频条目上（与视频下载完成后的落盘语义一致）。
fn attach_local_video(lib: &Fullfold, id: &str, mp4: &[u8]) -> Result<()> {
    let _guard = lib.write_guard()?;
    let located = lib.locate(id)?;
    let mut item = crate::model::read_item_json(&located.dir)?;
    let files = located.dir.join("files");
    std::fs::create_dir_all(&files)?;
    let path = files.join("original.mp4");
    let was_dirty = lib.mark_dirty()?;
    atomic_write(&path, mp4)?;
    let sha256 = hex_lower(&Sha256::digest(mp4));
    item.schema_version = crate::model::VIDEO_ITEM_SCHEMA_VERSION.max(item.schema_version);
    item.bytes = mp4.len() as u64;
    item.sha256 = sha256;
    item.ext = "mp4".to_string();
    item.video_file = Some("files/original.mp4".to_string());
    item.duration_ms = 10_000;
    item.width = 640;
    item.height = 360;
    crate::model::write_item_json(&located.dir, &item)?;
    lib.db()?.update_fields(&item, false)?;
    lib.finish_mutation(was_dirty)?;
    Ok(())
}

/// 在引擎目录里找已下载的 ffmpeg（`engines/ffmpeg/<版本>/ffmpeg[.exe]`）。
pub fn find_ffmpeg(engines_dir: &Path) -> Option<PathBuf> {
    let name = if cfg!(target_os = "windows") { "ffmpeg.exe" } else { "ffmpeg" };
    let mut candidates = vec![engines_dir.join(name)];
    if let Ok(entries) = std::fs::read_dir(engines_dir.join("ffmpeg")) {
        for entry in entries.flatten() {
            candidates.push(entry.path().join(name));
        }
    }
    candidates.into_iter().find(|path| path.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(version: u32, items: usize) -> DevSamplesManifest {
        DevSamplesManifest {
            schema: MANIFEST_SCHEMA,
            version,
            created_at: "2026-12-10T00:00:00Z".to_string(),
            items: (0..items).map(|i| format!("cap_{i}")).collect(),
            video: "attached".to_string(),
            skipped: Vec::new(),
        }
    }

    #[test]
    fn empty_library_seeds() {
        assert_eq!(decide(None, 0, 0), Decision::Seed { purge_old: false });
    }

    #[test]
    fn non_empty_library_without_manifest_is_skipped() {
        assert_eq!(decide(None, 3, 0), Decision::SkippedNonEmpty);
    }

    #[test]
    fn complete_manifest_is_up_to_date() {
        let m = manifest(SAMPLES_VERSION, 4);
        assert_eq!(decide(Some(&m), 4, 4), Decision::UpToDate);
        // 用户后来加了内容也不重复种。
        assert_eq!(decide(Some(&m), 9, 4), Decision::UpToDate);
    }

    #[test]
    fn old_version_reseeds_only_pure_sample_libraries() {
        let old = manifest(SAMPLES_VERSION - 1, 4);
        assert_eq!(decide(Some(&old), 4, 4), Decision::Seed { purge_old: true });
        assert_eq!(decide(Some(&old), 6, 4), Decision::SkippedNonEmpty);
    }

    #[test]
    fn deleted_samples_rebuild_in_pure_sample_libraries() {
        let m = manifest(SAMPLES_VERSION, 4);
        assert_eq!(decide(Some(&m), 2, 2), Decision::Seed { purge_old: true });
        assert_eq!(decide(Some(&m), 5, 2), Decision::SkippedNonEmpty);
    }

    #[test]
    fn base64_matches_known_vectors() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foob"), "Zm9vYg==");
    }

    #[test]
    fn local_server_serves_pages_and_404() {
        let server = LocalServer::start(vec![PageRoute {
            path: "/p/x".to_string(),
            body: b"<html>ok</html>".to_vec(),
            content_type: "text/html; charset=utf-8",
        }])
        .expect("server");
        let page = fetch_page(&server.url("/p/x")).expect("page");
        assert!(page.contains("<html>ok</html>"));
        assert!(fetch_page(&server.url("/p/missing")).is_none());
    }

    #[test]
    fn local_server_serves_repeated_concurrent_requests_without_404() {
        // 回归：macOS/BSD 上 accept() 继承 O_NONBLOCK 时，并发请求会有部分 read()
        // 立刻 WouldBlock 导致 path 落回 "/" 误报 404。连发多轮并发请求必须全部 200。
        let server = LocalServer::start(vec![PageRoute {
            path: "/p/x".to_string(),
            body: b"<html>ok</html>".to_vec(),
            content_type: "text/html; charset=utf-8",
        }])
        .expect("server");
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let base = server.base.clone();
                std::thread::spawn(move || {
                    for _ in 0..8 {
                        let url = format!("{base}/p/x");
                        let page = fetch_page(&url).expect("concurrent page");
                        assert!(page.contains("<html>ok</html>"));
                    }
                })
            })
            .collect();
        for handle in handles {
            handle.join().expect("request thread");
        }
        // 串行连发同样稳定 200。
        for _ in 0..8 {
            let page = fetch_page(&server.url("/p/x")).expect("sequential page");
            assert!(page.contains("<html>ok</html>"));
        }
        assert!(fetch_page(&server.url("/p/missing")).is_none());
    }

    #[test]
    fn article_payload_carries_math_code_table_and_local_images() {
        let specs = article_specs("http://127.0.0.1:0");
        assert_eq!(specs.len(), 2);
        for spec in &specs {
            let payload = article_payload_normalized(spec, "http://127.0.0.1:0");
            let article = payload.article.as_ref().expect("article");
            assert!(article.markdown.contains("$"), "需要行内公式：{}", spec.slug);
            assert!(article.markdown.contains("$$"), "需要块级公式：{}", spec.slug);
            assert!(article.markdown.contains("```"), "需要代码块：{}", spec.slug);
            assert!(article.markdown.contains("| --- |"), "需要表格：{}", spec.slug);
            assert!(article.html.contains("<style>"), "快照需内联样式");
            assert!(article.html.contains("@media (prefers-color-scheme: dark)"));
            assert_eq!(payload.tags, vec![SAMPLE_TAG.to_string()]);
            assert!(payload.images.iter().all(|image| image.data_base64.is_some()));
            assert!(payload
                .images
                .iter()
                .all(|image| article.markdown.contains(&image.url) || article.html.contains(&image.url)));
        }
    }

    #[test]
    fn gallery_images_cover_formats_and_aspects() {
        let mut skipped = Vec::new();
        let images = gallery_images(None, &mut skipped);
        // 无 ffmpeg：11 张（WebP 动图跳过并注明）。
        assert_eq!(images.len(), 11);
        assert!(skipped.iter().any(|s| s.contains("WebP")));
        let kinds: Vec<&str> = images.iter().map(|image| image.ext).collect();
        assert!(kinds.contains(&"gif"));
        assert!(kinds.contains(&"jpg"));
        assert!(kinds.iter().filter(|ext| **ext == "png").count() >= 8);
        let mut sizes: Vec<(u32, u32)> = images.iter().map(|i| (i.width, i.height)).collect();
        sizes.sort();
        sizes.dedup();
        assert!(sizes.len() >= 8, "尺寸/宽高比需要有区分度");
    }
}
