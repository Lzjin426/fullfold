//! 快照与视频内嵌 WebView 的自定义协议、路径安全解析、播放页生成与 wry 协议应答。

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

/// 自定义协议名。
pub(crate) const CUSTOM_PROTOCOL: &str = "fullfold";

/// 图片地址的本地灯箱协议前缀（JS 归属判定与宿主闸门共用这一份清单）。
///
/// Windows 上 WebView2 把自定义协议映射成 `http://fullfold.localhost/…`，
/// macOS 的 WKWebView 直接用 `fullfold://localhost/…`。
#[doc(hidden)]
pub const LOCAL_SRC_PREFIXES: [&str; 3] = [
    "fullfold://localhost/",
    "http://fullfold.localhost/",
    "https://fullfold.localhost/",
];

/// 图片地址是否属于本地灯箱协议（大小写不敏感，容忍首尾空白）。
///
/// 只有本地协议内的图片才允许被点击预览：远程未本地化图、`data:`、`blob:`
/// 等一律 false——JS 侧不拦截、外层 `<a>` 保持默认跳转，绝不吞点击。
#[doc(hidden)]
pub fn is_local_lightbox_src(src: &str) -> bool {
    let lower = src.trim().to_ascii_lowercase();
    LOCAL_SRC_PREFIXES
        .iter()
        .any(|prefix| lower.starts_with(prefix))
}

/// 快照页正文图片点击 → 宿主单图灯箱的桥接脚本（每次导航前注入）。
const IMAGE_PREVIEW_JS_TEMPLATE: &str = r#"(function () {
  if (window.__fullfoldImagePreview) { return; }
  window.__fullfoldImagePreview = true;
  var LOCAL_PREFIXES = [__LOCAL_PREFIXES__];
  function isLocal(src) {
    var lower = String(src).toLowerCase();
    for (var i = 0; i < LOCAL_PREFIXES.length; i++) {
      if (lower.indexOf(LOCAL_PREFIXES[i]) === 0) { return true; }
    }
    return false;
  }
  document.addEventListener('click', function (ev) {
    if (ev.button !== 0 || ev.ctrlKey || ev.metaKey || ev.shiftKey || ev.altKey) { return; }
    var el = ev.target;
    var img = el && el.closest ? el.closest('img') : null;
    if (!img) { return; }
    var rect = img.getBoundingClientRect();
    if (rect.width <= 48 && rect.height <= 48) { return; }
    var src = img.currentSrc || img.src || '';
    if (!src) { return; }
    // 归属判定：远程未本地化图/data:/blob: 不拦截，外层链接照常打开，绝不吞点击。
    if (!isLocal(src)) { return; }
    var path = String(src).split('#')[0].split('?')[0].toLowerCase();
    // 动图不开预览（GPUI 会一次性解码全部帧）；WebP/AVIF 由宿主按文件头判断，
    // 静态的照常打开灯箱，真动图在宿主侧静默忽略。
    if (/\.(gif|apng)$/.test(path)) { return; }
    try {
      if (!window.ipc || !window.ipc.postMessage) { return; }
      window.ipc.postMessage(JSON.stringify({ type: 'image-preview', src: String(src) }));
    } catch (err) { return; }
    ev.preventDefault();
    ev.stopPropagation();
  }, true);
  // 滚动百分比回报：纯净阅读 ⇄ 网页快照切换时按同一相对位置接力。
  var ffLast = -1;
  var ffQueued = false;
  function ffReportScroll() {
    ffQueued = false;
    var doc = document.documentElement;
    var max = doc ? doc.scrollHeight - window.innerHeight : 0;
    var f = max > 0 ? Math.min(1, Math.max(0, window.scrollY / max)) : 0;
    if (Math.abs(f - ffLast) < 0.003) { return; }
    ffLast = f;
    try {
      if (window.ipc && window.ipc.postMessage) {
        window.ipc.postMessage(JSON.stringify({ type: 'scroll', f: f }));
      }
    } catch (err) {}
  }
  window.addEventListener('scroll', function () {
    if (ffQueued) { return; }
    ffQueued = true;
    if (window.requestAnimationFrame) {
      window.requestAnimationFrame(ffReportScroll);
    } else {
      setTimeout(ffReportScroll, 16);
    }
  }, { passive: true });
})();"#;

/// 填充协议清单后的实际注入脚本。
#[doc(hidden)]
pub fn image_preview_js() -> String {
    let prefixes = LOCAL_SRC_PREFIXES
        .iter()
        .map(|prefix| format!("'{prefix}'"))
        .collect::<Vec<_>>()
        .join(", ");
    IMAGE_PREVIEW_JS_TEMPLATE.replace("__LOCAL_PREFIXES__", &prefixes)
}

/// 加载期主题底色脚本：空文档期把页面根背景设成应用画布色，内容就绪
/// （DOMContentLoaded / load）后立即移除，还原存档页自身配色。
#[cfg(any(target_os = "windows", target_os = "macos"))]
fn theme_backdrop_js(bg: (u8, u8, u8)) -> String {
    format!(
        r#"(() => {{
  const root = document.documentElement;
  if (!root) return;
  root.style.setProperty('background-color', 'rgb({r}, {g}, {b})', 'important');
  const restore = () => root.style.removeProperty('background-color');
  document.addEventListener('DOMContentLoaded', restore, {{ once: true }});
  window.addEventListener('load', restore, {{ once: true }});
}})();"#,
        r = bg.0,
        g = bg.1,
        b = bg.2
    )
}

/// 当前挂载的快照：条目 ID + 规范化后的 `files/` 根目录。
#[derive(Clone, Debug, PartialEq, Eq)]
#[doc(hidden)]
pub struct MountedSnapshot {
    /// 当前挂载的条目 ID（与请求路径里的第一段比对）。
    pub item_id: String,
    /// `<item_dir>/files`，所有请求只能落在这个目录之下。
    pub files_root: PathBuf,
    /// 视频播放页规格；`None` 表示当前挂载的是文章快照。
    pub video: Option<VideoPage>,
}

/// 视频播放页规格：由阅读器在「条目已下载可播放」时提供。
#[derive(Clone, Debug, PartialEq, Eq)]
#[doc(hidden)]
pub struct VideoPage {
    /// 条目内视频 ID（`v1`、`v2`…；旧单槽条目为 `v0`）。
    pub video_id: String,
    /// 相对 `files_root` 的视频文件，例如 `videos/v1.mp4` 或 `original.mp4`。
    pub file: String,
    /// 相对 `files_root` 的封面帧；没有封面时为 `None`。
    pub poster: Option<String>,
    /// 窗口标题（页面 `<title>`）。
    pub title: String,
    /// 打开后是否自动开播。
    pub autoplay: bool,
    /// 续播时间点（毫秒）；`None` 或 0 表示从头播放。
    pub resume_ms: Option<u64>,
    /// 是否为 GIF 循环短片。
    pub is_gif: bool,
}

/// 播放页虚拟路径（不是磁盘文件，由自定义协议动态生成）。
pub(crate) const PLAYER_PATH: &str = "__player__";

/// 自定义协议单次应答体的上限：大视频按 Range 分段返回，绝不整个读进内存。
#[cfg(any(target_os = "windows", target_os = "macos"))]
const MAX_RANGE_CHUNK: u64 = 2 * 1024 * 1024;
/// 无 Range 请求时允许整文件返回的上限（快照静态资源都在此列）。
#[cfg(any(target_os = "windows", target_os = "macos"))]
const MAX_FULL_BODY: u64 = 8 * 1024 * 1024;

/// 跨线程共享的挂载点：自定义协议回调在 WebView 自己的线程读取它。
#[doc(hidden)]
pub type SnapshotMount = Arc<RwLock<Option<MountedSnapshot>>>;

/// 快照入口 URL：`fullfold://localhost/<item_id>/snapshot.html`。
#[cfg_attr(target_os = "windows", allow(dead_code))]
#[doc(hidden)]
pub fn snapshot_url(item_id: &str) -> String {
    format!("{CUSTOM_PROTOCOL}://localhost/{item_id}/snapshot.html")
}

/// 二次导航用的 URL：Windows 的 WebView2 只支持 `http://<scheme>.localhost/…`，
/// wry 只在初始化 `with_url` 时做这层改写，`load_url` 必须自己给对形式。
pub(crate) fn load_url(item_id: &str) -> String {
    #[cfg(target_os = "windows")]
    {
        format!("http://{CUSTOM_PROTOCOL}.localhost/{item_id}/snapshot.html")
    }
    #[cfg(not(target_os = "windows"))]
    {
        snapshot_url(item_id)
    }
}

/// 视频播放页 URL：`<id>/__player__?v=<video_id>`，与快照共用同一套自定义协议与挂载根。
pub(crate) fn video_load_url(item_id: &str, video_id: &str) -> String {
    let q = url_path_encode(video_id);
    #[cfg(target_os = "windows")]
    {
        format!("http://{CUSTOM_PROTOCOL}.localhost/{item_id}/{PLAYER_PATH}?v={q}")
    }
    #[cfg(not(target_os = "windows"))]
    {
        format!("{CUSTOM_PROTOCOL}://localhost/{item_id}/{PLAYER_PATH}?v={q}")
    }
}

/// 请求 URI → (item_id, 相对路径)。同时接受 Windows 上被映射成的
/// `http://fullfold.localhost/<id>/<rel>` 与 macOS 的 `fullfold://localhost/<id>/<rel>`。
#[doc(hidden)]
pub fn split_request(uri: &str) -> Option<(String, String)> {
    let rest = uri.split_once("://")?.1;
    let (host, path) = rest.split_once('/')?;
    let host = host.split(':').next().unwrap_or(host);
    if !host.eq_ignore_ascii_case("localhost") && !host.eq_ignore_ascii_case("fullfold.localhost") {
        return None;
    }
    let path = path.split(['?', '#']).next().unwrap_or("");
    let mut parts = path.splitn(2, '/');
    let item = parts.next().unwrap_or("").trim();
    let rel = parts.next().unwrap_or("").trim_start_matches('/');
    if item.is_empty() || rel.is_empty() {
        return None;
    }
    Some((item.to_string(), rel.to_string()))
}

/// `%XX` 解码（只在合法十六进制处解码，其余原样保留）。
#[doc(hidden)]
pub fn percent_decode(text: &str) -> String {
    if !text.contains('%') {
        return text.to_string();
    }
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_value(bytes[i + 1]), hex_value(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// 把一次协议请求解析成磁盘文件，含严格路径穿越防护。
#[doc(hidden)]
pub fn resolve_request(mount: &MountedSnapshot, uri: &str) -> Option<PathBuf> {
    let (item_id, rel) = split_request(uri)?;
    if item_id != mount.item_id {
        return None;
    }
    let rel = percent_decode(&rel);
    let rel = rel.trim_start_matches('/');
    if rel.is_empty() || rel.contains('\0') {
        return None;
    }
    if rel.contains(':') || rel.starts_with('\\') {
        return None;
    }
    if rel
        .split(['/', '\\'])
        .any(|segment| segment == ".." || segment == ".")
    {
        return None;
    }
    let joined = mount.files_root.join(rel);
    let canonical = joined.canonicalize().ok()?;
    let root = mount.files_root.canonicalize().ok()?;
    canonical.starts_with(&root).then_some(canonical)
}

/// 扩展名 → MIME（快照里可能出现的一切静态资源）。
#[doc(hidden)]
pub fn mime_for_path(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "html" | "htm" | "xhtml" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "avif" => "image/avif",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "eot" => "application/vnd.ms-fontobject",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "txt" | "md" => "text/plain; charset=utf-8",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

/// 站内允许导航的 URL：自定义协议、被映射的 http(s) 站内域名与 about:blank。
#[doc(hidden)]
pub fn navigation_allowed(url: &str) -> bool {
    let url = url.trim();
    if url.is_empty() || url == "about:blank" {
        return true;
    }
    let lower = url.to_ascii_lowercase();
    lower.starts_with("fullfold://localhost/")
        || lower == "fullfold://localhost"
        || lower.starts_with("http://fullfold.localhost/")
        || lower == "http://fullfold.localhost"
        || lower.starts_with("https://fullfold.localhost/")
        || lower == "https://fullfold.localhost"
}

/// `files/` 内的相对路径 → URL 路径段（保留 `/`，其余按百分号编码）。
pub(crate) fn url_path_encode(rel: &str) -> String {
    let raw = rel.replace('\\', "/");
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn escape_html(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

/// 本地视频播放页（自定义协议动态返回）：支持 `autoplay`、`resume_sec` 续播与播放进度 IPC 回传。
#[doc(hidden)]
pub fn player_html(video: &VideoPage) -> String {
    let title = escape_html(&video.title);
    let src = url_path_encode(&video.file);
    let poster = video
        .poster
        .as_deref()
        .map(url_path_encode)
        .map(|path| format!(" poster=\"{path}\""))
        .unwrap_or_default();
    let attrs = format!(
        "{}{}{}",
        if video.autoplay { " autoplay" } else { "" },
        if video.is_gif { " loop" } else { "" },
        if video.autoplay { " preload=\"auto\"" } else { " preload=\"metadata\"" }
    );
    let resume_sec = video.resume_ms.unwrap_or(0) as f64 / 1000.0;
    let vid_json = serde_json::to_string(&video.video_id)
        .unwrap_or_else(|_| "\"v0\"".into())
        .replace('&', "\\u0026")
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029");
    let want_play = if video.autoplay { "true" } else { "false" };
    format!(
        r#"<!doctype html>
<html lang="zh-CN"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>{title}</title>
<style>
html,body{{margin:0;height:100%;background:#0b0b0c;overflow:hidden}}
#wrap{{position:fixed;inset:0;display:flex;align-items:center;justify-content:center}}
video{{width:100%;height:100%;max-width:100%;max-height:100%;object-fit:contain;background:#000;outline:none}}
#err{{position:fixed;left:0;right:0;bottom:18px;text-align:center;font:12px/1.4 system-ui,sans-serif;color:#9b9b9f;display:none}}
</style></head>
<body><div id="wrap"><video id="v" controls playsinline{attrs}{poster} src="{src}"></video></div>
<div id="err">本地视频加载失败：文件可能已被移动或删除</div>
<script>
var v=document.getElementById('v'),err=document.getElementById('err'),vid={vid_json},resumeSec={resume_sec:.3},sought=false,lastSent=-1;
function postSec(t){{try{{if(window.ipc&&window.ipc.postMessage){{window.ipc.postMessage(JSON.stringify({{type:'video-progress',video_id:vid,sec:t}}));}}}}catch(e){{}}}}
function send(force){{var t=v.currentTime;if(!isFinite(t)||t<0)return;if(!force&&Math.abs(t-lastSent)<0.5)return;lastSent=t;postSec(t);}}
function applyResume(){{if(sought||!(resumeSec>0.05))return;sought=true;try{{if(!isFinite(v.duration)||resumeSec<Math.max(0,v.duration-0.5))v.currentTime=resumeSec;}}catch(e){{}}}}
v.addEventListener('error',function(){{err.style.display='block'}});
v.addEventListener('loadedmetadata',function(){{applyResume();if({want_play})v.play().catch(function(){{}});}},{{once:true}});
if(v.readyState>=1)applyResume();
if({want_play})v.play().catch(function(){{}});
v.addEventListener('timeupdate',function(){{send(false)}});
v.addEventListener('pause',function(){{send(true)}});
v.addEventListener('ended',function(){{lastSent=0;postSec(0)}});
window.addEventListener('pagehide',function(){{send(true)}});
window.addEventListener('beforeunload',function(){{send(true)}});
</script></body></html>"#
    )
}

/// 解析 `Range: bytes=…`（单段）；非法或无法满足时返回 `None`（按整段处理）。
#[doc(hidden)]
pub fn parse_range(header: &str, len: u64) -> Option<(u64, u64)> {
    let spec = header.trim().strip_prefix("bytes=")?.split(',').next()?.trim();
    if len == 0 {
        return None;
    }
    let (start_text, end_text) = spec.split_once('-')?;
    let (start, end) = if start_text.is_empty() {
        let suffix: u64 = end_text.trim().parse().ok()?;
        if suffix == 0 {
            return None;
        }
        (len.saturating_sub(suffix), len - 1)
    } else {
        let start: u64 = start_text.trim().parse().ok()?;
        let end = if end_text.trim().is_empty() {
            len - 1
        } else {
            end_text.trim().parse::<u64>().ok()?.min(len - 1)
        };
        if start >= len || start > end {
            return None;
        }
        (start, end)
    };
    Some((start, end))
}

/// 需要交给系统浏览器打开的站外链接（http/https/mailto）；站内与其他协议返回 None。
#[doc(hidden)]
pub fn external_link(url: &str) -> Option<String> {
    let url = url.trim();
    if url.is_empty() || navigation_allowed(url) {
        return None;
    }
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")
    {
        return Some(url.to_string());
    }
    if lower.starts_with("www.") {
        return Some(format!("https://{url}"));
    }
    None
}

/// 首页导航请求是否需要额外拦截（`target="_blank"` 与脚本跳转都走这里）。
#[doc(hidden)]
pub fn new_window_action(url: &str) -> NewWindowAction {
    if navigation_allowed(url) {
        NewWindowAction::Allow
    } else if let Some(link) = external_link(url) {
        NewWindowAction::OpenExternal(link)
    } else {
        NewWindowAction::Deny
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[doc(hidden)]
pub enum NewWindowAction {
    /// 允许默认实现（站内）。
    Allow,
    /// 交给系统浏览器。
    OpenExternal(String),
    /// 其他协议直接拒绝。
    Deny,
}

/// 快照页图片地址 → 可预览的本地文件（灯箱入口闸门）。
#[doc(hidden)]
pub fn preview_path_for(mount: &MountedSnapshot, uri: &str) -> Option<PathBuf> {
    if !is_local_lightbox_src(uri) {
        return None;
    }
    let path = resolve_request(mount, uri)?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    // 按文件头判断真动图：静态 WebP / AVIF 允许进入灯箱。
    if crate::media_sniff::is_animated_image_file(&path, &ext) {
        return None;
    }
    if !mime_for_path(&path).starts_with("image/") {
        return None;
    }
    Some(path)
}

/// 宿主收到的 IPC 原始消息 → 图片原始地址。
#[doc(hidden)]
pub fn parse_image_preview_message(message: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(message).ok()?;
    if value.get("type")?.as_str()? != "image-preview" {
        return None;
    }
    let src = value.get("src")?.as_str()?.trim();
    if src.is_empty() {
        return None;
    }
    Some(src.to_string())
}

/// 快照页滚动百分比回报（0..1）；非法值直接忽略。
#[doc(hidden)]
pub fn parse_scroll_message(message: &str) -> Option<f32> {
    let value: serde_json::Value = serde_json::from_str(message).ok()?;
    if value.get("type")?.as_str()? != "scroll" {
        return None;
    }
    let f = value.get("f")?.as_f64()? as f32;
    f.is_finite().then(|| f.clamp(0.0, 1.0))
}

/// 视频播放页进度回报 `(video_id, seconds)`；非法值直接忽略。
#[doc(hidden)]
pub fn parse_video_progress_message(message: &str) -> Option<(String, f64)> {
    let value: serde_json::Value = serde_json::from_str(message).ok()?;
    if value.get("type")?.as_str()? != "video-progress" {
        return None;
    }
    let vid = value.get("video_id")?.as_str()?.trim();
    let sec = value.get("sec")?.as_f64()?;
    (fullfold_core::valid_video_id(vid) && sec.is_finite() && sec >= 0.0)
        .then(|| (vid.to_string(), sec))
}

/// 由条目封面与可播放文件推导播放页规格；文件必须真实落在 `files/` 内。
pub(crate) fn video_page_for(
    video_id: &str,
    title: &str,
    cover: Option<&str>,
    file: &Path,
    files_root: &Path,
    autoplay: bool,
    resume_sec: Option<f64>,
    is_gif: bool,
) -> Option<VideoPage> {
    let rel = file.strip_prefix(files_root).map(Path::to_path_buf).ok().or_else(|| {
        file.canonicalize().ok()?.strip_prefix(files_root.canonicalize().ok()?).ok().map(Path::to_path_buf)
    })?;
    if rel.as_os_str().is_empty() { return None; }
    let rel = rel.to_string_lossy().replace('\\', "/");
    let poster = cover
        .and_then(|cover| {
            cover
                .strip_prefix("files/")
                .or_else(|| cover.strip_prefix("files\\"))
        })
        .map(|path| path.replace('\\', "/"))
        .filter(|path| files_root.join(path).is_file());
    let resume_ms = resume_sec
        .filter(|s| s.is_finite() && *s > 0.0)
        .map(|s| (s * 1000.0).round() as u64);
    Some(VideoPage {
        video_id: video_id.to_string(),
        file: rel,
        poster,
        title: title.to_string(),
        autoplay,
        resume_ms,
        is_gif,
    })
}

/// 可选诊断日志：只有设置环境变量 `FULLFOLD_WEBVIEW_LOG` 时才写临时日志文件。
pub(crate) fn trace(message: impl AsRef<str>) {
    if std::env::var_os("FULLFOLD_WEBVIEW_LOG").is_none() {
        return;
    }
    use std::io::Write;
    let stamp = web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map(|d| d.as_millis() % 100_000)
        .unwrap_or(0);
    let message = format!("[{stamp:05}] {}", message.as_ref());
    let path = std::env::temp_dir().join("fullfold_webview.log");
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(file, "{message}");
    }
}

/// macOS 与 Windows 共用的 wry 构造与自定义协议文件应答。
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(super) fn build_wry_webview(
    raw: raw_window_handle::RawWindowHandle,
    data_dir: PathBuf,
    mount: SnapshotMount,
    url: &str,
    bounds: wry::Rect,
    visible: bool,
    bg: (u8, u8, u8),
    links: async_channel::Sender<String>,
    ipc: async_channel::Sender<String>,
) -> Result<(wry::WebView, wry::WebContext), String> {
    use raw_window_handle::HasWindowHandle;
    use wry::NewWindowResponse;

    let mut context = wry::WebContext::new(Some(data_dir));
    let mount_for_protocol = mount.clone();
    let links_nav = links.clone();
    let links_new = links;

    let navigation = move |target: String| -> bool {
        trace(format!("nav {target}"));
        if navigation_allowed(&target) {
            true
        } else {
            if let Some(link) = external_link(&target) {
                let _ = links_nav.try_send(link);
            }
            false
        }
    };
    let new_window =
        move |target: String, _features: wry::NewWindowFeatures| -> NewWindowResponse {
            match new_window_action(&target) {
                NewWindowAction::Allow => NewWindowResponse::Allow,
                NewWindowAction::OpenExternal(link) => {
                    let _ = links_new.try_send(link);
                    NewWindowResponse::Deny
                }
                NewWindowAction::Deny => NewWindowResponse::Deny,
            }
        };

    let builder = wry::WebViewBuilder::new_with_web_context(&mut context)
        .with_url(url)
        .with_bounds(bounds)
        .with_visible(visible)
        .with_background_color((bg.0, bg.1, bg.2, 255))
        .with_initialization_script(theme_backdrop_js(bg))
        .with_initialization_script(image_preview_js())
        .with_initialization_script(super::annotations_js::annotations_js())
        .with_ipc_handler(move |request: wry::http::Request<String>| {
            let _ = ipc.try_send(request.body().clone());
        })
        .with_custom_protocol(CUSTOM_PROTOCOL.to_string(), move |_id, request| {
            respond(&mount_for_protocol, request)
        })
        .with_navigation_handler(navigation)
        .with_new_window_req_handler(new_window);

    // SAFETY: `raw` 由调用方取自当前仍然存活的 GPUI 窗口，且 `window` 只在本函数内使用、
    // `build_as_child` 同步返回，窗口不会在此期间被销毁。
    let window = unsafe { raw_window_handle::WindowHandle::borrow_raw(raw) };
    let webview = builder
        .build_as_child(&window)
        .map_err(|err| format!("创建内嵌网页快照失败：{err}"))?;
    let _ = HasWindowHandle::window_handle(&window);
    Ok((webview, context))
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(super) fn verify_writable_dir(dir: PathBuf) -> Option<PathBuf> {
    std::fs::create_dir_all(&dir).ok()?;
    let probe = dir.join(".writable-probe");
    std::fs::write(&probe, b"ok").ok()?;
    let _ = std::fs::remove_file(&probe);
    Some(dir)
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn respond(
    mount: &SnapshotMount,
    request: wry::http::Request<Vec<u8>>,
) -> wry::http::Response<std::borrow::Cow<'static, [u8]>> {
    let uri = request.uri().to_string();
    trace(format!("req {uri}"));
    let current = match mount.read() {
        Ok(guard) => guard.clone(),
        Err(_) => None,
    };
    let Some(current) = current else {
        trace(format!("req404 {uri}"));
        return plain(404, "not found");
    };
    if let Some((item_id, rel)) = split_request(&uri)
        && item_id == current.item_id
        && percent_decode(&rel).trim_matches('/') == PLAYER_PATH
    {
        if let Some(video) = current.video.as_ref() {
            return html_response(player_html(video));
        }
        return plain(404, "not found");
    }
    let Some(path) = resolve_request(&current, &uri) else {
        trace(format!("req404 {uri}"));
        return plain(404, "not found");
    };
    serve_file(&path, &request)
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn serve_file(
    path: &Path,
    request: &wry::http::Request<Vec<u8>>,
) -> wry::http::Response<std::borrow::Cow<'static, [u8]>> {
    let Ok(len) = std::fs::metadata(path).map(|meta| meta.len()) else {
        return plain(404, "not found");
    };
    let requested = request
        .headers()
        .get("range")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| parse_range(value, len));
    let mime = mime_for_path(path);
    let is_media = mime.starts_with("video/") || mime.starts_with("audio/");
    let (start, end, status) = match requested {
        Some((start, end)) => (start, end.min(start + MAX_RANGE_CHUNK - 1), 206),
        None if len == 0 => (0, 0, 200),
        None if !is_media || len <= MAX_FULL_BODY => (0, len - 1, 200),
        None => (0, (MAX_RANGE_CHUNK - 1).min(len - 1), 206),
    };
    let is_head = request.method() == wry::http::Method::HEAD;
    let body = if len == 0 || is_head { Vec::new() } else {
        match read_file_range(path, start, end.saturating_sub(start) + 1) {
            Ok(bytes) => bytes,
            Err(_) => return plain(404, "not found"),
        }
    };
    let content_len = if is_head && len > 0 { end.saturating_sub(start) + 1 } else { body.len() as u64 };
    let mut builder = wry::http::Response::builder()
        .status(status)
        .header("Content-Type", mime)
        .header("Accept-Ranges", "bytes")
        .header("Cache-Control", "no-store")
        .header("Content-Length", content_len.to_string());
    if status == 206 && len > 0 {
        builder = builder.header("Content-Range", format!("bytes {start}-{end}/{len}"));
    }
    builder
        .body(std::borrow::Cow::Owned(body))
        .unwrap_or_else(|_| plain(500, "response error"))
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn read_file_range(path: &Path, start: u64, count: u64) -> std::io::Result<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path)?;
    if start > 0 {
        file.seek(SeekFrom::Start(start))?;
    }
    let mut buf = vec![0u8; count as usize];
    let mut filled = 0usize;
    while filled < buf.len() {
        let read = file.read(&mut buf[filled..])?;
        if read == 0 {
            break;
        }
        filled += read;
    }
    buf.truncate(filled);
    Ok(buf)
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn html_response(body: String) -> wry::http::Response<std::borrow::Cow<'static, [u8]>> {
    wry::http::Response::builder()
        .status(200)
        .header("Content-Type", "text/html; charset=utf-8")
        .header("Cache-Control", "no-store")
        .body(std::borrow::Cow::Owned(body.into_bytes()))
        .unwrap_or_else(|_| plain(500, "response error"))
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn plain(status: u16, text: &'static str) -> wry::http::Response<std::borrow::Cow<'static, [u8]>> {
    wry::http::Response::builder()
        .status(status)
        .header("Content-Type", "text/plain; charset=utf-8")
        .body(std::borrow::Cow::Borrowed(text.as_bytes()))
        .expect("静态应答构造")
}
