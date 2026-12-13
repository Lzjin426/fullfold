//! 阅读区「网页快照」原生内嵌 WebView（Windows WebView2 / macOS WKWebView）。
//!
//! 设计要点（见 `docs` 与本模块注释）：
//!
//! - 用自定义协议 `fullfold://localhost/<item_id>/<相对路径>` 提供离线快照，
//!   绝不用 `file:///`：这样页面内相对图片、CSS 都能按挂载目录解析，且能做路径穿越防护。
//! - WebView 懒创建：默认不创建，切到「网页快照」才建；切回「纯净阅读」先隐藏卸载，
//!   空闲满 30 秒再彻底 drop 释放子进程；切空间 / 换库 / 关窗口立即释放。
//! - **Windows 上 `build_as_child` 会同步泵送 Win32 消息**，绝不能在持有 GPUI
//!   `App` 借用时调用：宿主只记录「待创建」，真正的创建在 `cx.spawn` 的任务里、
//!   位于 `this.update(...)` 之外完成，完成后再挂回 `AppView`。
//! - WebView2 的 `WebContext` 显式指向可写目录（`%LOCALAPPDATA%\fullfold\webview2`，
//!   开发版为 `%LOCALAPPDATA%\fullfold-dev\webview2`），
//!   绝不写到只读的安装目录。
//!
//! Linux 未装 `webkit2gtk`，整段编译成安全空桩：`supported()` 返回 false，
//! 阅读区自动退回「在系统浏览器打开离线快照」。

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, RwLock};
use std::time::Duration;
use web_time::Instant;

/// 自定义协议名。
pub(crate) const CUSTOM_PROTOCOL: &str = "fullfold";

/// 图片地址的本地灯箱协议前缀（JS 归属判定与宿主闸门共用这一份清单）。
///
/// Windows 上 WebView2 把自定义协议映射成 `http://fullfold.localhost/…`，
/// macOS 的 WKWebView 直接用 `fullfold://localhost/…`。
pub(crate) const LOCAL_SRC_PREFIXES: [&str; 3] = [
    "fullfold://localhost/",
    "http://fullfold.localhost/",
    "https://fullfold.localhost/",
];

/// 图片地址是否属于本地灯箱协议（大小写不敏感，容忍首尾空白）。
///
/// 只有本地协议内的图片才允许被点击预览：远程未本地化图、`data:`、`blob:`
/// 等一律 false——JS 侧不拦截、外层 `<a>` 保持默认跳转，绝不吞点击。
pub(crate) fn is_local_lightbox_src(src: &str) -> bool {
    let lower = src.trim().to_ascii_lowercase();
    LOCAL_SRC_PREFIXES
        .iter()
        .any(|prefix| lower.starts_with(prefix))
}

/// 快照页正文图片点击 → 宿主单图灯箱的桥接脚本（每次导航前注入）。
///
/// 只在「左键、无修饰键、命中渲染宽高不同时 ≤ 48px 的 `<img>`、地址属于本地
/// 灯箱协议、且 URL 不是动图扩展名」时拦截：取 `currentSrc || src` 原始地址经
/// IPC 交给宿主解析，并阻止外层 `<a>` 默认跳转（图片优先于链接）。远程未本地化
/// 图与 `data:`/`blob:` 直接放行，动图也不拦截——两者都保持链接原有跳转行为。
/// 越权路径由宿主 `preview_path_for` 二次把关。
///
/// `__LOCAL_PREFIXES__` 由 `image_preview_js()` 按 `LOCAL_SRC_PREFIXES` 填充，
/// 保证 JS 判定与宿主闸门同源，不会各维护一份协议清单。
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
    // 动图不开预览（GPUI 会一次性解码全部帧）：不拦截，保持外层链接的原有跳转行为。
    if (/\.(gif|webp|apng|avif)$/.test(path)) { return; }
    try {
      if (!window.ipc || !window.ipc.postMessage) { return; }
      window.ipc.postMessage(JSON.stringify({ type: 'image-preview', src: String(src) }));
    } catch (err) { return; }
    ev.preventDefault();
    ev.stopPropagation();
  }, true);
})();"#;

/// 填充协议清单后的实际注入脚本。
pub(crate) fn image_preview_js() -> String {
    let prefixes = LOCAL_SRC_PREFIXES
        .iter()
        .map(|prefix| format!("'{prefix}'"))
        .collect::<Vec<_>>()
        .join(", ");
    IMAGE_PREVIEW_JS_TEMPLATE.replace("__LOCAL_PREFIXES__", &prefixes)
}

/// 切回「纯净阅读」后，空闲多久彻底释放 WebView 子进程。
pub(crate) const IDLE_REAP_AFTER: Duration = Duration::from_secs(30);

/// 遮挡前异步抓取 WKWebView 冻结帧的超时兜底：超时后必须立刻隐藏 WebView，
/// 绝不能让 GPUI 弹窗或菜单永久被原生子窗口挡住。
pub(crate) const FREEZE_CAPTURE_TIMEOUT: Duration = Duration::from_millis(120);

/// 冻结帧最大允许像素字节数（防极端异常尺寸耗尽内存：64 MB ≈ 4096×4096 BGRA）。
#[cfg(target_os = "macos")]
const MAX_FREEZE_BYTES: usize = 64 * 1024 * 1024;

/// 当前挂载的快照：条目 ID + 规范化后的 `files/` 根目录。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MountedSnapshot {
    /// 当前挂载的条目 ID（与请求路径里的第一段比对）。
    pub item_id: String,
    /// `<item_dir>/files`，所有请求只能落在这个目录之下。
    pub files_root: PathBuf,
    /// 视频播放页规格；`None` 表示当前挂载的是文章快照。
    pub video: Option<VideoPage>,
}

/// 视频播放页规格：由阅读器在「条目已下载可播放」时提供。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct VideoPage {
    /// 相对 `files_root` 的视频文件，例如 `original.mp4`。
    pub file: String,
    /// 相对 `files_root` 的封面帧；没有封面时为 `None`。
    pub poster: Option<String>,
    /// 窗口标题（页面 `<title>`）。
    pub title: String,
}

/// 播放页虚拟路径（不是磁盘文件，由自定义协议动态生成）。
pub(crate) const PLAYER_PATH: &str = "__player__";

/// 自定义协议单次应答体的上限：大视频按 Range 分段返回，绝不整个读进内存。
const MAX_RANGE_CHUNK: u64 = 2 * 1024 * 1024;
/// 无 Range 请求时允许整文件返回的上限（快照静态资源都在此列）。
const MAX_FULL_BODY: u64 = 8 * 1024 * 1024;

/// 跨线程共享的挂载点：自定义协议回调在 WebView 自己的线程读取它。
pub(crate) type SnapshotMount = Arc<RwLock<Option<MountedSnapshot>>>;

/// 内嵌快照的宿主状态。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SnapshotState {
    /// 还没有实例（未创建或已释放）。
    Idle,
    /// 正在后台创建（Windows 上 `build_as_child` 可能耗时数十毫秒）。
    Creating,
    /// 就绪。
    Ready,
    /// 创建失败（多为缺少 WebView2 Runtime），阅读区展示温和降级提示。
    Failed(String),
}

/// 每帧从 `AppView` 推给宿主的目标状态。
#[derive(Clone, Debug)]
pub(crate) struct SnapshotFrame {
    /// 阅读区当前是「网页快照」模式（而非「纯净阅读」）。
    pub mode_snapshot: bool,
    /// 视频播放页规格；`Some` 表示运行在视频播放模式（与快照互斥）。
    pub video: Option<VideoPage>,
    /// 有浮层遮挡（设置/弹窗/选中通知等）：只隐藏，不卸载。
    pub occluded: bool,
    /// 本轮不能显示（切到图库、欢迎页、无快照等）：立即销毁。
    pub destroy: bool,
    /// 文章条目 ID。
    pub item_id: String,
    /// `<item_dir>/files`。
    pub files_root: PathBuf,
    /// 逻辑坐标（相对窗口客户区左上角）。
    pub origin: (f64, f64),
    /// 逻辑尺寸。
    pub size: (f64, f64),
    /// 窗口 scale factor（逻辑 → 物理）。
    pub scale: f32,
    /// 快照图片灯箱打开：WebView 隐藏时必须把键盘焦点交还宿主窗口，
    /// 否则点击过页面后焦点留在原生子窗口里，Esc 无法关闭灯箱。
    pub release_focus: bool,
}

impl Default for SnapshotFrame {
    fn default() -> Self {
        Self {
            mode_snapshot: false,
            video: None,
            occluded: false,
            destroy: true,
            item_id: String::new(),
            files_root: PathBuf::new(),
            origin: (0.0, 0.0),
            size: (0.0, 0.0),
            scale: 1.0,
            release_focus: false,
        }
    }
}

// ---------------------------------------------------------------- 纯函数（可单测）

/// 快照入口 URL：`fullfold://localhost/<item_id>/snapshot.html`。
#[cfg_attr(target_os = "windows", allow(dead_code))] // macOS 与单测使用，Windows 走 `load_url`
pub(crate) fn snapshot_url(item_id: &str) -> String {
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

/// 视频播放页 URL：`<id>/__player__`，与快照共用同一套自定义协议与挂载根。
pub(crate) fn video_load_url(item_id: &str) -> String {
    #[cfg(target_os = "windows")]
    {
        format!("http://{CUSTOM_PROTOCOL}.localhost/{item_id}/{PLAYER_PATH}")
    }
    #[cfg(not(target_os = "windows"))]
    {
        format!("{CUSTOM_PROTOCOL}://localhost/{item_id}/{PLAYER_PATH}")
    }
}

/// 请求 URI → (item_id, 相对路径)。同时接受 Windows 上被映射成的
/// `http://fullfold.localhost/<id>/<rel>` 与 macOS 的 `fullfold://localhost/<id>/<rel>`。
pub(crate) fn split_request(uri: &str) -> Option<(String, String)> {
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
///
/// 全程按 `u8` 处理：`%` 后面可能是中文（`增长50%图.png`、`foo%a中.jpg`），
/// 对 `&str` 做 `[i+1..i+3]` 裸切片会落在多字节字符中间直接 panic。
pub(crate) fn percent_decode(text: &str) -> String {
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

/// 单个 ASCII 十六进制字符的值。
fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// 把一次协议请求解析成磁盘文件，含严格路径穿越防护。
///
/// 只允许当前挂载 `item_id` 之下、`files_root` 之内、确实存在的文件。
pub(crate) fn resolve_request(mount: &MountedSnapshot, uri: &str) -> Option<PathBuf> {
    let (item_id, rel) = split_request(uri)?;
    if item_id != mount.item_id {
        return None;
    }
    let rel = percent_decode(&rel);
    let rel = rel.trim_start_matches('/');
    if rel.is_empty() || rel.contains('\0') {
        return None;
    }
    // 绝对路径、盘符、UNC 与任何 `..` 段一律拒绝。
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

/// 扩展名 → MIME（Quiet 快照里可能出现的一切静态资源）。
pub(crate) fn mime_for_path(path: &Path) -> &'static str {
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
pub(crate) fn navigation_allowed(url: &str) -> bool {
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

/// 本地视频播放页（自定义协议动态返回）：原生 `<video controls>`，
/// 起播由用户点击，不做自动播放；封面与视频都走同一挂载根。
pub(crate) fn player_html(video: &VideoPage) -> String {
    let title = escape_html(&video.title);
    let src = url_path_encode(&video.file);
    let poster = video
        .poster
        .as_deref()
        .map(url_path_encode)
        .map(|path| format!(" poster=\"{path}\""))
        .unwrap_or_default();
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
<body><div id="wrap"><video id="v" controls playsinline preload="metadata"{poster} src="{src}"></video></div>
<div id="err">本地视频加载失败：文件可能已被移动或删除</div>
<script>
var v=document.getElementById('v'),err=document.getElementById('err');
v.addEventListener('error',function(){{err.style.display='block'}});
</script></body></html>"#
    )
}

/// 解析 `Range: bytes=…`（单段）；非法或无法满足时返回 `None`（按整段处理）。
///
/// 返回闭区间 `(start, end)`，已按文件长度收敛。
pub(crate) fn parse_range(header: &str, len: u64) -> Option<(u64, u64)> {
    let spec = header.trim().strip_prefix("bytes=")?.split(',').next()?.trim();
    if len == 0 {
        return None;
    }
    let (start_text, end_text) = spec.split_once('-')?;
    let (start, end) = if start_text.is_empty() {
        // 后缀形式 `bytes=-N`：取末尾 N 字节。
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
///
/// 裸 `www.` 补成 `https://`，保证交给系统的永远是可打开的完整 URL。
pub(crate) fn external_link(url: &str) -> Option<String> {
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
pub(crate) fn new_window_action(url: &str) -> NewWindowAction {
    if navigation_allowed(url) {
        NewWindowAction::Allow
    } else if let Some(link) = external_link(url) {
        NewWindowAction::OpenExternal(link)
    } else {
        NewWindowAction::Deny
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NewWindowAction {
    /// 允许默认实现（站内）。
    Allow,
    /// 交给系统浏览器。
    OpenExternal(String),
    /// 其他协议直接拒绝。
    Deny,
}

/// 快照页图片地址 → 可预览的本地文件（灯箱入口闸门）。
///
/// 只解析当前条目 `files/` 之内的图片（复用 `resolve_request` 的路径穿越防护），
/// 拒绝动图扩展名（GPUI 会把全部帧一次性解码）与非图片文件；远程 URL、`data:`/
/// `blob:` 在归属判定这一步就被拒绝（与 JS 注入脚本共用 `LOCAL_SRC_PREFIXES`）。
pub(crate) fn preview_path_for(mount: &MountedSnapshot, uri: &str) -> Option<PathBuf> {
    if !is_local_lightbox_src(uri) {
        return None;
    }
    let path = resolve_request(mount, uri)?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if crate::is_animated_ext(&ext) {
        return None;
    }
    if !mime_for_path(&path).starts_with("image/") {
        return None;
    }
    Some(path)
}

/// 宿主收到的 IPC 原始消息 → 图片原始地址。
///
/// 仅认 `{"type":"image-preview","src":"…"}`；其余消息（未知类型/坏 JSON/空地址）
/// 一律忽略，绝不猜测。
pub(crate) fn parse_image_preview_message(message: &str) -> Option<String> {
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

/// 遮挡矩阵：只有全部「无遮挡」条件成立，才允许显示内嵌 WebView。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct OcclusionInput {
    pub space_clips: bool,
    pub mode_snapshot: bool,
    /// 阅读区当前是视频播放模式（已下载的可播放视频条目）。
    pub mode_video: bool,
    pub loading: bool,
    pub has_error: bool,
    pub has_snapshot: bool,
    pub is_article: bool,
    /// 当前阅读条目是视频。
    pub is_video: bool,
    pub welcome: bool,
    pub settings: bool,
    /// 「?」键盘快捷键速查浮层。
    pub shortcuts: bool,
    pub quiet_dialog: bool,
    pub dialog: bool,
    pub overlay: bool,
    pub reader: bool,
    pub drag: bool,
    pub context_menu: bool,
    pub popup: bool,
    pub typography: bool,
    pub bottom_folder: bool,
    pub notices: bool,
    pub hover_tip: bool,
    /// 划词浮层（高亮/批注气泡）可见时必须隐藏，否则会被原生子窗口盖住。
    pub selection_popover: bool,
    /// 快照正文图片灯箱（点图打开的 GPUI 浮层）。
    pub image_preview: bool,
}

/// 纯函数版本的「是否显示内嵌快照」：任一遮挡成立立即 false。
pub(crate) fn should_show_webview(input: &OcclusionInput) -> bool {
    if !input.space_clips || input.loading || input.has_error {
        return false;
    }
    let content_ok = if input.mode_video {
        input.is_video
    } else {
        input.mode_snapshot && input.has_snapshot && input.is_article
    };
    if !content_ok {
        return false;
    }
    !(input.welcome
        || input.settings
        || input.shortcuts
        || input.quiet_dialog
        || input.dialog
        || input.overlay
        || input.reader
        || input.drag
        || input.context_menu
        || input.popup
        || input.typography
        || input.bottom_folder
        || input.notices
        || input.hover_tip
        || input.selection_popover
        || input.image_preview)
}

/// 顶栏纯图标按钮的向下悬停气泡是否应当渲染（单一真相源，同时供 `reader_pane` 与遮挡判定复用）。
///
/// 网页快照模式下气泡向下弹出位置（`top: 54px`）会伸入快照区：此前因此隐藏整块 WebView，
/// 导致鼠标仅仅停在顶栏按钮上 500ms 就会整页闪白。快照模式下直接抑制该向下气泡，
/// 让鼠标滑过顶栏所有按钮时快照纹丝不动、零闪白。
pub(crate) fn should_render_reader_hover_tip(
    mode_snapshot: bool,
    typography_open: bool,
    popup_open: bool,
) -> bool {
    !mode_snapshot && !typography_open && !popup_open
}

/// 可选诊断日志：只有设置环境变量 `FULLFOLD_WEBVIEW_LOG` 时才写
/// `%TEMP%\fullfold_webview.log`，正常使用时完全静默、不产生文件；
/// 真机排查自定义协议/导航问题时打开即可。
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

/// 空闲回收：隐藏满 `IDLE_REAP_AFTER` 就释放。
pub(crate) fn idle_expired(idle_since: Instant, now: Instant) -> bool {
    now.duration_since(idle_since) >= IDLE_REAP_AFTER
}

/// 遮挡期间冻结帧的展示载荷（供阅读区在底层铺图，消除打开浮层时的白屏）。
#[derive(Clone)]
pub(crate) enum FrozenBackdrop {
    /// 无需垫底（未遮挡或尚未进入冻结绘制阶段）。
    None,
    /// 已截取的当前 WebView 可见画面（straight BGRA8 `RenderImage`）及抓取时的逻辑宽高。
    /// 绘制时按左上角 1:1 逻辑尺寸锚定，避免浮层期间缩放窗口或拖分栏拉伸压扁网页文字。
    Image {
        image: Arc<gpui_kit::RenderImage>,
        size: (f32, f32),
    },
    /// 截图失败/超时或当前平台未支持截图时的温和降级占位。
    Fallback,
}

/// 异步冻结帧抓取结果。
pub(crate) enum FreezeOutcome {
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Ready(Arc<gpui_kit::RenderImage>),
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Failed(String),
    TimedOut,
}

/// 发起一次异步冻结帧抓取后的句柄（交由 `AppView` 等待回调或超时兜底）。
pub(crate) struct FreezeJob {
    pub generation: u64,
    pub item_id: String,
    pub timeout_tx: async_channel::Sender<FreezeOutcome>,
    pub rx: async_channel::Receiver<FreezeOutcome>,
}

/// `SnapshotHost::sync` 返回给 `AppView` 的同步动作。
#[derive(Default)]
pub(crate) struct SyncActions {
    /// 需要异步创建 WebView。
    pub create: Option<CreateJob>,
    /// 需要异步等待冻结帧回调（带超时兜底）。
    pub freeze: Option<FreezeJob>,
    /// 冻结帧刚进入绘制帧，需要请求紧接着的下一帧把原生 WebView 隐藏。
    pub request_next_frame: bool,
}

// ---------------------------------------------------------------- 平台层

#[cfg(any(target_os = "windows", target_os = "macos"))]
mod platform {
    use super::*;

    /// 当前平台是否支持把可见 WebView 视口异步抓取为冻结帧。
    pub(crate) fn capture_freeze_supported() -> bool {
        cfg!(target_os = "macos")
    }

    /// 一个真实存在的 WebView 实例（连同必须与它同寿的 `WebContext`）。
    pub(crate) struct Live {
        webview: wry::WebView,
        /// wry 文档要求：`WebContext` 一旦被 drop，macOS 上的自定义协议会失效。
        _context: wry::WebContext,
        /// wry 创建的 `WRY_WEBVIEW` 子窗口 HWND（Windows）；0 = 未找到，圆角跳过。
        #[cfg(target_os = "windows")]
        child_hwnd: isize,
    }

    impl Live {
        pub(crate) fn set_rect(
            &self,
            origin: (f64, f64),
            size: (f64, f64),
            scale: f32,
        ) -> Result<(), String> {
            self.webview
                .set_bounds(wry_rect(origin, size, scale))
                .map_err(|e| e.to_string())
        }

        /// 给原生子窗口裁圆角（物理像素半径；`None` 还原方角）。
        ///
        /// WebView2 子窗口是方的，会盖住 GPUI 播放框的圆角与描边弧；
        /// 视频模式下用窗口区域把子窗口剪成同半径圆角，切回快照模式时清除区域。
        #[cfg(target_os = "windows")]
        pub(crate) fn set_corner_radius(&self, radius: Option<u32>) -> Result<(), String> {
            set_child_round_region(self.child_hwnd, radius)
        }

        #[cfg(not(target_os = "windows"))]
        pub(crate) fn set_corner_radius(&self, _radius: Option<u32>) -> Result<(), String> {
            Ok(())
        }

        pub(crate) fn set_visible(&self, visible: bool) -> Result<(), String> {
            self.webview.set_visible(visible).map_err(|e| e.to_string())
        }

        /// 把键盘焦点交还宿主窗口（Windows=SetFocus 父窗口 / macOS=收回 first responder）。
        pub(crate) fn focus_parent(&self) -> Result<(), String> {
            self.webview.focus_parent().map_err(|e| e.to_string())
        }

        /// 把键盘焦点还给页面内容（灯箱关闭、WebView 复显时滚轮/键盘才能继续作用于快照）。
        pub(crate) fn focus_webview(&self) -> Result<(), String> {
            self.webview.focus().map_err(|e| e.to_string())
        }

        pub(crate) fn load(&self, url: &str) -> Result<(), String> {
            self.webview.load_url(url).map_err(|e| e.to_string())
        }

        /// 异步抓取当前 WKWebView 可见视口为 GPUI `RenderImage`（无需录屏权限）。
        #[cfg(target_os = "macos")]
        pub(crate) fn capture_snapshot(
            &self,
        ) -> Option<(
            async_channel::Sender<FreezeOutcome>,
            async_channel::Receiver<FreezeOutcome>,
        )> {
            use block2::RcBlock;
            use objc2_app_kit::NSImage;
            use objc2_foundation::NSError;
            use wry::WebViewExtMacOS;

            let (tx, rx) = async_channel::bounded::<FreezeOutcome>(1);
            let timeout_tx = tx.clone();
            let wk = self.webview.webview();
            let block = RcBlock::new(move |image: *mut NSImage, error: *mut NSError| {
                // ObjC FFI 边界禁止 Rust unwind：兜底捕获任何意外 panic 并降级为 Failed。
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    if !error.is_null() {
                        // SAFETY: `error` 由 WebKit 在主线程 completionHandler 传入，非空且在本回调内有效。
                        let desc = unsafe { (&*error).localizedDescription().to_string() };
                        FreezeOutcome::Failed(format!("WKWebView 快照回调返回错误：{desc}"))
                    } else if image.is_null() {
                        FreezeOutcome::Failed("WKWebView 快照回调图像为空".to_string())
                    } else {
                        // SAFETY: `image` 由 AppKit/WebKit 在主线程 completionHandler 传入，
                        // 非空且在回调作用域内有效；我们在回调内同步转为独立字节缓冲，不延长其生命周期。
                        let ns_image = unsafe { &*image };
                        match ns_image_to_render_image(ns_image) {
                            Ok(render_img) => FreezeOutcome::Ready(render_img),
                            Err(err) => FreezeOutcome::Failed(err),
                        }
                    }
                }))
                .unwrap_or_else(|_| {
                    FreezeOutcome::Failed("WKWebView 快照回调发生内部异常".to_string())
                });
                let _ = tx.try_send(outcome);
            });
            // SAFETY: 传 `None` 表示按 WKWebView 当前可见 bounds 与默认屏幕分辨率截取。
            unsafe {
                wk.takeSnapshotWithConfiguration_completionHandler(None, &block);
            }
            Some((timeout_tx, rx))
        }

        #[cfg(not(target_os = "macos"))]
        pub(crate) fn capture_snapshot(
            &self,
        ) -> Option<(
            async_channel::Sender<FreezeOutcome>,
            async_channel::Receiver<FreezeOutcome>,
        )> {
            None
        }
    }

    #[cfg(target_os = "macos")]
    fn ns_image_to_render_image(
        ns_image: &objc2_app_kit::NSImage,
    ) -> Result<Arc<gpui_kit::RenderImage>, String> {
        // SAFETY: `proposed_dest_rect = null` 与 `hints = None` 按 Apple 文档返回原生分辨率 CGImage。
        let cg_image = unsafe {
            ns_image.CGImageForProposedRect_context_hints(std::ptr::null_mut(), None, None)
        }
        .ok_or_else(|| "无法从 NSImage 提取 CGImage".to_string())?;
        cg_image_to_render_image(&cg_image)
    }

    /// 把 `CGImage` 光栅化为 GPUI 期望的 **straight BGRA8** `RenderImage`。
    ///
    /// 注意：
    /// - `CGBitmapContext` 使用 `Order32Little | PremultipliedFirst`，在小端序机器上每像素字节序
    ///   天然为 `[B, G, R, A]`，与 GPUI `RenderImage` 一致（不会红蓝颠倒）。
    /// - `CGContext::draw_image` 会将图像顶部写入缓冲区第 0 行（top-down），与 `image::RgbaImage` 一致。
    /// - 预填不透明白底并与网页快照背景一致，半透明像素若有残留则兜底反预乘。
    #[cfg(target_os = "macos")]
    pub(crate) fn cg_image_to_render_image(
        cg_image: &objc2_core_graphics::CGImage,
    ) -> Result<Arc<gpui_kit::RenderImage>, String> {
        use objc2_core_foundation::{CGPoint, CGRect, CGSize};
        use objc2_core_graphics::{
            kCGColorSpaceSRGB, CGBitmapContextCreate, CGColorSpace, CGContext, CGImage,
            CGImageAlphaInfo, CGImageByteOrderInfo,
        };

        let width = CGImage::width(Some(cg_image));
        let height = CGImage::height(Some(cg_image));
        if width == 0 || height == 0 {
            return Err("WKWebView 快照尺寸为 0".to_string());
        }
        let bytes_per_row = width
            .checked_mul(4)
            .ok_or_else(|| "快照行字节数溢出".to_string())?;
        let total_bytes = bytes_per_row
            .checked_mul(height)
            .ok_or_else(|| "快照总字节数溢出".to_string())?;
        if total_bytes > MAX_FREEZE_BYTES {
            return Err(format!("快照像素过大（{width}x{height}），跳过冻结帧"));
        }

        // 预填纯白不透明 [255, 255, 255, 255]，避免网页边缘存在透明像素时透黑。
        let mut buf = vec![255u8; total_bytes];
        let space = CGColorSpace::with_name(unsafe { Some(kCGColorSpaceSRGB) })
            .or_else(CGColorSpace::new_device_rgb)
            .ok_or_else(|| "无法创建 sRGB 色彩空间".to_string())?;
        let bitmap_info =
            CGImageByteOrderInfo::Order32Little.0 | CGImageAlphaInfo::PremultipliedFirst.0;

        {
            // SAFETY: `buf` 长度为 `bytes_per_row * height`，且 `ctx` 在本块结束时立刻 drop，
            // 绝不会在 `buf` 移动后继续访问其内存。
            let ctx = unsafe {
                CGBitmapContextCreate(
                    buf.as_mut_ptr().cast(),
                    width,
                    height,
                    8,
                    bytes_per_row,
                    Some(&space),
                    bitmap_info,
                )
            }
            .ok_or_else(|| "无法创建 CGBitmapContext".to_string())?;
            let rect = CGRect::new(
                CGPoint::new(0.0, 0.0),
                CGSize::new(width as f64, height as f64),
            );
            CGContext::draw_image(Some(&ctx), rect, Some(cg_image));
        }

        // 兜底反预乘：白底合成后通常全为 a == 255，几乎零开销。
        for px in buf.chunks_exact_mut(4) {
            let a = px[3] as u32;
            if a > 0 && a < 255 {
                px[0] = ((px[0] as u32 * 255 + a / 2) / a).min(255) as u8;
                px[1] = ((px[1] as u32 * 255 + a / 2) / a).min(255) as u8;
                px[2] = ((px[2] as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }

        let rgba_buf = image::RgbaImage::from_raw(width as u32, height as u32, buf)
            .ok_or_else(|| "构造冻结帧图像缓冲失败".to_string())?;
        Ok(Arc::new(gpui_kit::RenderImage::new(vec![
            image::Frame::new(rgba_buf),
        ])))
    }

    /// 逻辑坐标 → wry Rect；Windows 用物理像素，macOS 用逻辑点。
    fn wry_rect(origin: (f64, f64), size: (f64, f64), scale: f32) -> wry::Rect {
        let scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
        #[cfg(target_os = "windows")]
        {
            use wry::dpi::{PhysicalPosition, PhysicalSize, Position, Size};
            wry::Rect {
                position: Position::Physical(PhysicalPosition::new(
                    (origin.0 * scale as f64).round() as i32,
                    (origin.1 * scale as f64).round() as i32,
                )),
                size: Size::Physical(PhysicalSize::new(
                    (size.0 * scale as f64).round().max(0.0) as u32,
                    (size.1 * scale as f64).round().max(0.0) as u32,
                )),
            }
        }
        #[cfg(target_os = "macos")]
        {
            use wry::dpi::{LogicalPosition, LogicalSize, Position, Size};
            let _ = scale;
            wry::Rect {
                position: Position::Logical(LogicalPosition::new(origin.0, origin.1)),
                size: Size::Logical(LogicalSize::new(size.0.max(0.0), size.1.max(0.0))),
            }
        }
    }

    /// WebView 数据目录：必须在可写位置，绝不落在只读的 exe 同级目录。
    ///
    /// 目录名跟随身份：正式版 `fullfold`、开发版 `fullfold-dev`，避免开发版
    /// 复用（并写脏）正式版的 WebView 缓存。
    pub(crate) fn user_data_dir() -> Option<PathBuf> {
        #[cfg(target_os = "windows")]
        let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
        #[cfg(target_os = "macos")]
        let base = std::env::var_os("HOME")
            .map(|home| PathBuf::from(home).join("Library").join("Application Support"))?;
        // Windows 沿用 WebView2 的惯例目录名，macOS 用通用的 webview。
        #[cfg(target_os = "windows")]
        let name = "webview2";
        #[cfg(target_os = "macos")]
        let name = "webview";
        let dir = base
            .join(crate::edition::current().app_dir())
            .join(name);
        std::fs::create_dir_all(&dir).ok()?;
        // 可写性自检：目录存在但只读（如受管机器）时也要走降级页。
        let probe = dir.join(".writable-probe");
        std::fs::write(&probe, b"ok").ok()?;
        let _ = std::fs::remove_file(&probe);
        Some(dir)
    }

    /// 在父窗口里找到 wry 创建的 `WRY_WEBVIEW` 子窗口（圆角区域的对象）。
    #[cfg(target_os = "windows")]
    fn find_webview_child(parent_hwnd: isize) -> isize {
        use windows::core::w;
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::FindWindowExW;
        if parent_hwnd == 0 {
            return 0;
        }
        let parent = HWND(parent_hwnd as *mut core::ffi::c_void);
        match unsafe { FindWindowExW(Some(parent), None, w!("WRY_WEBVIEW"), None) } {
            Ok(child) => child.0 as isize,
            Err(_) => 0,
        }
    }

    /// 用窗口区域把原生子窗口剪成圆角（物理像素），`None` 时清除区域恢复方角。
    ///
    /// `SetWindowRgn` 的区域坐标按子窗口自身客户区计算，成功后系统接管区域句柄。
    #[cfg(target_os = "windows")]
    fn set_child_round_region(hwnd: isize, radius: Option<u32>) -> Result<(), String> {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::Graphics::Gdi::{
            CreateRoundRectRgn, DeleteObject, SetWindowRgn, HGDIOBJ,
        };
        use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
        if hwnd == 0 {
            return Ok(());
        }
        let hwnd = HWND(hwnd as *mut core::ffi::c_void);
        unsafe {
            if let Some(radius) = radius.filter(|value| *value > 0) {
                let mut client = windows::Win32::Foundation::RECT::default();
                GetClientRect(hwnd, &mut client).map_err(|e| e.to_string())?;
                if client.right <= 0 || client.bottom <= 0 {
                    return Ok(());
                }
                // 右下角端点不含在区域内，+1 才能盖住整窗；椭圆直径 = 半径×2。
                let diameter = (radius as i32).saturating_mul(2);
                let region =
                    CreateRoundRectRgn(0, 0, client.right + 1, client.bottom + 1, diameter, diameter);
                if region.is_invalid() {
                    return Err("CreateRoundRectRgn 失败".to_string());
                }
                if SetWindowRgn(hwnd, Some(region), true) == 0 {
                    let _ = DeleteObject(HGDIOBJ(region.0));
                    return Err("SetWindowRgn 失败".to_string());
                }
            } else {
                // 空区域 = 还原方角。
                let _ = SetWindowRgn(hwnd, None, true);
            }
        }
        Ok(())
    }

    /// 在**未持有 GPUI App 借用**的上下文里创建 WebView（Windows 关键避坑）。
    pub(crate) fn create(
        raw: raw_window_handle::RawWindowHandle,
        mount: SnapshotMount,
        url: &str,
        origin: (f64, f64),
        size: (f64, f64),
        scale: f32,
        visible: bool,
        links: async_channel::Sender<String>,
        ipc: async_channel::Sender<String>,
    ) -> Result<Live, String> {
        use raw_window_handle::HasWindowHandle;
        use wry::NewWindowResponse;

        // 绝不把 `None` 传给 wry：那会回退到 exe 同级的只读目录，WebView2 起不来或写坏安装目录。
        let Some(data_dir) = user_data_dir() else {
            return Err("无法创建 WebView 数据目录（用户数据目录不可写），已退回浏览器打开".to_string());
        };
        let mut context = wry::WebContext::new(Some(data_dir));
        let mount_for_protocol = mount.clone();
        let links_nav = links.clone();
        let links_new = links;

        let navigation = move |target: String| -> bool {
            crate::snapshot_webview::trace(format!("nav {target}"));
            if navigation_allowed(&target) {
                true
            } else {
                if let Some(link) = external_link(&target) {
                    let _ = links_nav.try_send(link);
                }
                false
            }
        };
        let new_window = move |target: String, _features: wry::NewWindowFeatures| -> NewWindowResponse {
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
            .with_bounds(wry_rect(origin, size, scale))
            .with_visible(visible)
            .with_background_color((255, 255, 255, 255))
            .with_initialization_script(image_preview_js())
            .with_ipc_handler(move |request: wry::http::Request<String>| {
                // 平台线程回调：只做转发，解析与落盘判定全部留给 UI 线程。
                let _ = ipc.try_send(request.body().clone());
            })
            .with_custom_protocol(
                CUSTOM_PROTOCOL.to_string(),
                move |_id, request| respond(&mount_for_protocol, request),
            )
            .with_navigation_handler(navigation)
            .with_new_window_req_handler(new_window);

        // `build_as_child` 在 Windows 上会同步泵送 Win32 消息：调用点必须不在
        // `this.update(...)` 里，否则 GPUI 的 `RefCell already borrowed` 会崩。
        //
        // SAFETY: `raw` 由调用方取自当前仍然存活的 GPUI 窗口，且 `window` 只在本函数
        // 内使用、`build_as_child` 同步返回，窗口不会在此期间被销毁。
        #[cfg(target_os = "windows")]
        let parent_hwnd = match raw {
            raw_window_handle::RawWindowHandle::Win32(handle) => handle.hwnd.get(),
            _ => 0,
        };
        let window = unsafe { raw_window_handle::WindowHandle::borrow_raw(raw) };
        let webview = builder
            .build_as_child(&window)
            .map_err(|err| format!("创建内嵌网页快照失败：{err}"))?;
        crate::snapshot_webview::trace(format!("created url={url} rect={origin:?}/{size:?} scale={scale}"));
        let _ = HasWindowHandle::window_handle(&window);
        Ok(Live {
            webview,
            _context: context,
            #[cfg(target_os = "windows")]
            child_hwnd: find_webview_child(parent_hwnd),
        })
    }

    /// 自定义协议应答：播放页动态生成；文件按 Range 分段读取（大视频不进内存）。
    fn respond(
        mount: &SnapshotMount,
        request: wry::http::Request<Vec<u8>>,
    ) -> wry::http::Response<std::borrow::Cow<'static, [u8]>> {
        let uri = request.uri().to_string();
        crate::snapshot_webview::trace(format!("req {uri}"));
        let current = match mount.read() {
            Ok(guard) => guard.clone(),
            Err(_) => None,
        };
        let Some(current) = current else {
            crate::snapshot_webview::trace(format!("req404 {uri}"));
            return plain(404, "not found");
        };
        // 播放页是虚拟路径，不对应磁盘文件；只认当前挂载的视频条目。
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
            crate::snapshot_webview::trace(format!("req404 {uri}"));
            return plain(404, "not found");
        };
        serve_file(&path, &request)
    }

    /// 读盘并按 `Range` 分段返回；无 Range 时小文件整段、大文件自动降级为首段 206。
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
            // 非媒体静态资源维持整段返回（与原行为一致，避免 206 破坏图片/样式加载）。
            None if !is_media || len <= MAX_FULL_BODY => (0, len - 1, 200),
            None => (0, (MAX_RANGE_CHUNK - 1).min(len - 1), 206),
        };
        let body = if len == 0 {
            Vec::new()
        } else {
            match read_file_range(path, start, end.saturating_sub(start) + 1) {
                Ok(bytes) => bytes,
                Err(_) => return plain(404, "not found"),
            }
        };
        let mut builder = wry::http::Response::builder()
            .status(status)
            .header("Content-Type", mime)
            .header("Accept-Ranges", "bytes")
            .header("Cache-Control", "no-store")
            .header("Content-Length", body.len().to_string());
        if status == 206 && len > 0 {
            builder = builder.header("Content-Range", format!("bytes {start}-{end}/{len}"));
        }
        builder
            .body(std::borrow::Cow::Owned(body))
            .unwrap_or_else(|_| plain(500, "response error"))
    }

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

    fn html_response(body: String) -> wry::http::Response<std::borrow::Cow<'static, [u8]>> {
        wry::http::Response::builder()
            .status(200)
            .header("Content-Type", "text/html; charset=utf-8")
            .header("Cache-Control", "no-store")
            .body(std::borrow::Cow::Owned(body.into_bytes()))
            .unwrap_or_else(|_| plain(500, "response error"))
    }

    fn plain(status: u16, text: &'static str) -> wry::http::Response<std::borrow::Cow<'static, [u8]>> {
        wry::http::Response::builder()
            .status(status)
            .header("Content-Type", "text/plain; charset=utf-8")
            .body(std::borrow::Cow::Borrowed(text.as_bytes()))
            .expect("静态应答构造")
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
mod platform {
    use super::*;

    pub(crate) fn capture_freeze_supported() -> bool {
        false
    }

    /// Linux 等平台的空桩：不创建任何 WebView，阅读区退回「在浏览器打开」。
    #[allow(dead_code)] // 桩平台永远不会真的构造它，只在类型上存在。
    pub(crate) struct Live;

    impl Live {
        pub(crate) fn set_rect(
            &self,
            _origin: (f64, f64),
            _size: (f64, f64),
            _scale: f32,
        ) -> Result<(), String> {
            Ok(())
        }
        pub(crate) fn set_corner_radius(&self, _radius: Option<u32>) -> Result<(), String> {
            Ok(())
        }
        pub(crate) fn set_visible(&self, _visible: bool) -> Result<(), String> {
            Ok(())
        }
        #[allow(dead_code)] // 桩平台永远不会真的构造它，只在类型上存在。
        pub(crate) fn focus_parent(&self) -> Result<(), String> {
            Ok(())
        }
        #[allow(dead_code)]
        pub(crate) fn focus_webview(&self) -> Result<(), String> {
            Ok(())
        }
        pub(crate) fn load(&self, _url: &str) -> Result<(), String> {
            Ok(())
        }
        pub(crate) fn capture_snapshot(
            &self,
        ) -> Option<(
            async_channel::Sender<FreezeOutcome>,
            async_channel::Receiver<FreezeOutcome>,
        )> {
            None
        }
    }

}

/// 是否支持原生内嵌快照（Linux 为 false，阅读区显示兜底入口）。
pub(crate) fn supported() -> bool {
    cfg!(any(target_os = "windows", target_os = "macos"))
}

/// 视频播放是否走内嵌 WebView2：只有 Windows；macOS 预留 AVPlayer 宿主（桩）。
pub(crate) fn video_webview_supported() -> bool {
    cfg!(target_os = "windows")
}

/// 视频播放框的圆角（逻辑像素，与阅读区播放容器的 `.rounded()` 同源）。
pub(crate) const PLAYER_CORNER_RADIUS: f32 = 12.0;

/// 由条目封面与可播放文件推导播放页规格；文件必须真实落在 `files/` 内。
pub(crate) fn video_page_for(
    title: &str,
    cover: Option<&str>,
    file: &Path,
    files_root: &Path,
) -> Option<VideoPage> {
    let rel = file.strip_prefix(files_root).ok()?;
    if rel.as_os_str().is_empty() {
        return None;
    }
    let rel = rel.to_string_lossy().replace('\\', "/");
    let poster = cover
        .and_then(|cover| {
            cover
                .strip_prefix("files/")
                .or_else(|| cover.strip_prefix("files\\"))
        })
        .map(|path| path.replace('\\', "/"))
        .filter(|path| files_root.join(path).is_file());
    Some(VideoPage {
        file: rel,
        poster,
        title: title.to_string(),
    })
}

// ---------------------------------------------------------------- 宿主

/// 待创建任务的参数（由 `AppView` 在 `cx.spawn_in` 里使用）。
pub(crate) struct CreateJob {
    /// 发起创建时的代际；晚到的 `install`/`fail` 靠它识别自己已经过期。
    pub generation: u64,
    /// 目标条目，用于确认创建期间没有换文章。
    pub item_id: String,
    pub mount: SnapshotMount,
    pub url: String,
    pub origin: (f64, f64),
    pub size: (f64, f64),
    pub scale: f32,
    pub links: async_channel::Sender<String>,
    /// WebView → 宿主的 IPC 原始消息（正文图片点击）。
    pub ipc: async_channel::Sender<String>,
}

/// `install` 的代际裁决结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InstallVerdict {
    /// 代际一致、文章一致：可以挂回。
    Accept,
    /// 旧任务晚到（期间已挂起/换文章/销毁）：丢弃，不改当前状态。
    Stale,
    /// 当前代际但这篇文章已经不在：丢弃并把状态复位。
    Abandoned,
}

/// 纯函数裁决：避免为过期任务破坏更新一轮的状态。
pub(crate) fn install_verdict(
    generation: u64,
    current: u64,
    mounted_item: Option<&str>,
    item_id: &str,
) -> InstallVerdict {
    if generation != current {
        InstallVerdict::Stale
    } else if mounted_item != Some(item_id) {
        InstallVerdict::Abandoned
    } else {
        InstallVerdict::Accept
    }
}

/// 已经下发给原生 WebView 的状态：避免每帧重复 `set_bounds`/`set_visible`。
///
/// 挂起/销毁/新建时必须 `reset()`：否则「隐藏后 30 秒内切回」会因为
/// `visible` 仍记为 `true` 而跳过 `set_visible(true)`，画面永久空白。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct AppliedState {
    rect: Option<(i32, i32, u32, u32)>,
    visible: Option<bool>,
    /// 已下发的原生子窗口圆角（物理像素）：外层 `None` = 尚未下发，内层 `None` = 方角。
    radius: Option<Option<u32>>,
}

impl AppliedState {
    /// 算出本帧真正需要下发的动作，并把记录推进到目标值。
    pub(crate) fn plan(
        &mut self,
        physical: (i32, i32, u32, u32),
        visible: bool,
        radius: Option<u32>,
    ) -> (bool, bool, bool) {
        let set_rect = self.rect != Some(physical);
        let set_visible = self.visible != Some(visible);
        // 圆角窗口区域绑定子窗口尺寸：尺寸变了即使半径不变也要重建区域。
        let set_radius = self.radius != Some(radius) || (radius.is_some() && set_rect);
        if set_rect {
            self.rect = Some(physical);
        }
        if set_visible {
            self.visible = Some(visible);
        }
        if set_radius {
            self.radius = Some(radius);
        }
        (set_rect, set_visible, set_radius)
    }

    /// 状态未知：下一次必须把尺寸与可见性全部重新下发。
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }

    pub(crate) fn visible(&self) -> Option<bool> {
        self.visible
    }
}

/// 已抓取的冻结帧及其捕获时的逻辑尺寸（px）。
struct FrozenFrame {
    image: Arc<gpui_kit::RenderImage>,
    size: (f32, f32),
}

/// 冻结帧内部阶段：保证「先异步抓图 → 再由 GPUI 画 1 帧冻结图 → 下一帧再隐藏原生 WebView」，
/// 肉眼零白屏闪烁；解除遮挡/换文章/销毁时立即回收纹理。
enum FreezeState {
    /// 未冻结（WebView 正常显示或不需要垫底）。
    None,
    /// 正在异步截取当前 WebView 画面（期间原生 WebView 保持可见）。
    Capturing {
        generation: u64,
        item_id: String,
        size: (f32, f32),
    },
    /// 截图或超时降级刚就绪，等待 GPUI 渲染 1 帧到 Metal layer。
    ReadyToPaint { frame: Option<FrozenFrame> },
    /// GPUI 本帧已绘制冻结帧，下一帧把原生 WebView 隐藏。
    PaintedPendingHide { frame: Option<FrozenFrame> },
    /// 原生 WebView 已隐藏，底层稳定显示冻结帧（或柔和降级占位）。
    Frozen { frame: Option<FrozenFrame> },
}

impl Default for FreezeState {
    fn default() -> Self {
        Self::None
    }
}

/// `FreezeController::step` 返回的单步决策。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FreezeStep {
    /// 本帧应下发给原生 WebView 的可见性。
    pub effective_visible: bool,
    /// 需要立刻发起异步抓取的代际号。
    pub start_capture: Option<u64>,
    /// 需要请求紧接着的下一帧以完成隐藏切换。
    pub request_next_frame: bool,
}

/// 与平台无关的冻结帧状态机（可完全脱离真实 WebView 单测）。
#[derive(Default)]
pub(crate) struct FreezeController {
    state: FreezeState,
    generation: u64,
    /// 待通过 `cx.drop_image(..., Some(window))` 释放的旧冻结帧纹理。
    retired_images: Vec<Arc<gpui_kit::RenderImage>>,
}

impl FreezeController {
    /// 按当前遮挡状态推进一帧。
    ///
    /// - `can_capture_live`：此刻是否可以从屏幕上正在显示的真实 WebView 截取一帧
    ///   （平台支持 + 当前非重载 + 原生侧确实可见）。
    /// - `logical_size`：当前视口逻辑宽高（px），抓取成功后用于左上角 1:1 锚定绘制。
    pub(crate) fn step(
        &mut self,
        occluded: bool,
        can_capture_live: bool,
        item_id: &str,
        logical_size: (f32, f32),
    ) -> FreezeStep {
        if !occluded {
            self.clear();
            return FreezeStep {
                effective_visible: true,
                start_capture: None,
                request_next_frame: false,
            };
        }

        match std::mem::replace(&mut self.state, FreezeState::None) {
            FreezeState::None => {
                if can_capture_live {
                    self.generation += 1;
                    let generation = self.generation;
                    self.state = FreezeState::Capturing {
                        generation,
                        item_id: item_id.to_string(),
                        size: logical_size,
                    };
                    FreezeStep {
                        effective_visible: true,
                        start_capture: Some(generation),
                        request_next_frame: false,
                    }
                } else {
                    self.state = FreezeState::Frozen { frame: None };
                    FreezeStep {
                        effective_visible: false,
                        start_capture: None,
                        request_next_frame: false,
                    }
                }
            }
            FreezeState::Capturing {
                generation,
                item_id,
                size,
            } => {
                self.state = FreezeState::Capturing {
                    generation,
                    item_id,
                    size,
                };
                FreezeStep {
                    effective_visible: true,
                    start_capture: None,
                    request_next_frame: false,
                }
            }
            FreezeState::ReadyToPaint { frame } => {
                self.state = FreezeState::PaintedPendingHide { frame };
                FreezeStep {
                    effective_visible: true,
                    start_capture: None,
                    request_next_frame: true,
                }
            }
            FreezeState::PaintedPendingHide { frame } => {
                self.state = FreezeState::Frozen { frame };
                FreezeStep {
                    effective_visible: false,
                    start_capture: None,
                    request_next_frame: false,
                }
            }
            FreezeState::Frozen { frame } => {
                self.state = FreezeState::Frozen { frame };
                FreezeStep {
                    effective_visible: false,
                    start_capture: None,
                    request_next_frame: false,
                }
            }
        }
    }

    /// 发起平台截图失败时立刻降级，避免弹窗被原生 WebView 挡住。
    pub(crate) fn abort_capture_to_fallback(&mut self, generation: u64) {
        if matches!(self.state, FreezeState::Capturing { generation: cur, .. } if cur == generation)
        {
            self.generation += 1;
            self.state = FreezeState::Frozen { frame: None };
        }
    }

    /// 异步截图回调（或超时兜底）到达；过期代际安全丢弃，返回是否触发了有效状态推进。
    pub(crate) fn finish(
        &mut self,
        generation: u64,
        item_id: &str,
        outcome: FreezeOutcome,
    ) -> bool {
        let captured_size = match &self.state {
            FreezeState::Capturing {
                generation: cur_gen,
                item_id: cur_item,
                size,
            } if *cur_gen == generation && cur_item == item_id => *size,
            _ => {
                // 晚到结果从未被画到窗口，直接 drop 即可释放内存。
                drop(outcome);
                return false;
            }
        };
        let frame = match outcome {
            FreezeOutcome::Ready(image) => Some(FrozenFrame {
                image,
                size: captured_size,
            }),
            FreezeOutcome::Failed(err) => {
                trace(format!("freeze capture failed: {err}"));
                None
            }
            FreezeOutcome::TimedOut => {
                trace("freeze capture timed out; falling back to hide");
                None
            }
        };
        self.state = FreezeState::ReadyToPaint { frame };
        true
    }

    /// 供阅读区底层 `render_snapshot_body` 读取当前冻结帧垫图。
    pub(crate) fn backdrop(&self) -> FrozenBackdrop {
        match &self.state {
            FreezeState::None | FreezeState::Capturing { .. } => FrozenBackdrop::None,
            FreezeState::ReadyToPaint { frame }
            | FreezeState::PaintedPendingHide { frame }
            | FreezeState::Frozen { frame } => match frame {
                Some(frozen) => FrozenBackdrop::Image {
                    image: frozen.image.clone(),
                    size: frozen.size,
                },
                None => FrozenBackdrop::Fallback,
            },
        }
    }

    /// 清理冻结帧并推进代际：任何曾持有过的纹理全部转入 `retired_images` 供 `drop_image` 释放。
    pub(crate) fn clear(&mut self) {
        let had_state = !matches!(self.state, FreezeState::None);
        if had_state {
            self.generation += 1;
        }
        let prev = std::mem::replace(&mut self.state, FreezeState::None);
        match prev {
            FreezeState::ReadyToPaint { frame: Some(f) }
            | FreezeState::PaintedPendingHide { frame: Some(f) }
            | FreezeState::Frozen { frame: Some(f) } => {
                self.retired_images.push(f.image);
            }
            _ => {}
        }
    }

    /// 取出全部待释放的旧冻结帧纹理。
    pub(crate) fn drain_retired(&mut self) -> Vec<Arc<gpui_kit::RenderImage>> {
        std::mem::take(&mut self.retired_images)
    }
}

/// 阅读区快照宿主：管挂载点、可见性、位置、冻结帧与空闲回收。
pub(crate) struct SnapshotHost {
    mount: SnapshotMount,
    links_tx: async_channel::Sender<String>,
    links_rx: async_channel::Receiver<String>,
    /// WebView IPC（正文图片点击原始消息）。
    ipc_tx: async_channel::Sender<String>,
    ipc_rx: async_channel::Receiver<String>,
    /// 最近一次测量到的画布视口（逻辑坐标 + 尺寸 + scale）。
    viewport: Rc<Cell<(f32, f32, f32, f32, f32)>>,
    live: Option<platform::Live>,
    state: SnapshotState,
    mounted_item: Option<String>,
    /// 当前挂载的视频页规格（与 `mounted_item` 一起判定是否需要重新导航）。
    mounted_video: Option<VideoPage>,
    /// 原生侧已经生效的尺寸/可见性。
    applied: AppliedState,
    /// 遮挡期间的冻结帧状态机。
    freeze: FreezeController,
    /// 创建代际：发起创建、挂起、换文章、销毁时推进。
    create_gen: u64,
    idle_since: Option<Instant>,
    sheltered: bool,
    /// 因灯箱隐藏过 WebView：复显帧要把键盘焦点还给页面。
    focus_return_pending: bool,
    /// 刚挂起，需要一次 30 秒后的定时唤醒来做空闲回收。
    reap_wakeup_due: bool,
}

impl Default for SnapshotHost {
    fn default() -> Self {
        Self::new()
    }
}

impl SnapshotHost {
    pub(crate) fn new() -> Self {
        let (links_tx, links_rx) = async_channel::unbounded();
        let (ipc_tx, ipc_rx) = async_channel::unbounded();
        Self {
            mount: Arc::new(RwLock::new(None)),
            links_tx,
            links_rx,
            ipc_tx,
            ipc_rx,
            viewport: Rc::new(Cell::new((0.0, 0.0, 0.0, 0.0, 0.0))),
            live: None,
            state: SnapshotState::Idle,
            mounted_item: None,
            mounted_video: None,
            applied: AppliedState::default(),
            freeze: FreezeController::default(),
            create_gen: 0,
            idle_since: None,
            sheltered: false,
            focus_return_pending: false,
            reap_wakeup_due: false,
        }
    }

    /// 画布探针写入口：`(x, y, w, h, scale)`，全 0 表示还没测量。
    pub(crate) fn viewport_sink(&self) -> Rc<Cell<(f32, f32, f32, f32, f32)>> {
        self.viewport.clone()
    }

    pub(crate) fn state(&self) -> SnapshotState {
        self.state.clone()
    }

    /// 供阅读区底层 `render_snapshot_body` 铺冻结帧或柔和降级占位。
    pub(crate) fn frozen_backdrop(&self) -> FrozenBackdrop {
        self.freeze.backdrop()
    }

    /// 异步冻结帧回调到达（或超时）：交给内部状态机按代际裁决。
    pub(crate) fn finish_freeze(
        &mut self,
        generation: u64,
        item_id: &str,
        outcome: FreezeOutcome,
    ) -> bool {
        self.freeze.finish(generation, item_id, outcome)
    }

    /// 释放所有已淘汰的冻结帧 GPU 纹理，防止反复打开/关闭菜单导致显存泄漏。
    pub(crate) fn flush_retired_images(
        &mut self,
        window: &mut gpui_kit::Window,
        cx: &mut gpui_kit::App,
    ) {
        for image in self.freeze.drain_retired() {
            cx.drop_image(image, Some(window));
        }
    }

    /// 外链通道的接收端：由 `AppView` 起一个常驻异步循环 `recv().await`，
    /// 收到即刻派发 `Job::OpenUrl`——不依赖 `tick_animations`（画面静止时不出帧）。
    pub(crate) fn external_links(&self) -> async_channel::Receiver<String> {
        self.links_rx.clone()
    }

    /// 正文图片点击 IPC 的接收端：由 `AppView` 起常驻循环，收到即尝试打开单图灯箱。
    pub(crate) fn image_previews(&self) -> async_channel::Receiver<String> {
        self.ipc_rx.clone()
    }

    /// 每帧同步：可见性、位置、目标文档、冻结帧与懒创建/回收。
    pub(crate) fn sync(&mut self, frame: &SnapshotFrame) -> SyncActions {
        let mut actions = SyncActions::default();

        // 1) 必须彻底销毁的情形：切空间、欢迎页、换库、无快照、窗口关闭。
        if frame.destroy {
            self.destroy();
            return actions;
        }

        // 2) 切回「纯净阅读」：立即隐藏并卸载，开始计时；满 30 秒再释放。
        let video_mode = frame.video.is_some();
        if !frame.mode_snapshot && !video_mode {
            self.freeze.clear();
            if !self.sheltered {
                trace("suspend (mode=clean)");
                if let Some(live) = &self.live {
                    let _ = live.set_visible(false);
                    let _ = live.load("about:blank");
                    self.idle_since = Some(Instant::now());
                    // 界面静止时 GPUI 不再出帧，这里标记「需要一次回收唤醒」，
                    // 由宿主安排 30 秒后的一次定时任务，而不是等下一帧。
                    self.reap_wakeup_due = true;
                }
                // 挂起即作废进行中的创建，并清掉「已下发状态」：
                // 30 秒内切回时必须重新 set_visible(true)，否则永久白屏。
                self.create_gen += 1;
                if matches!(self.state, SnapshotState::Creating) {
                    self.state = SnapshotState::Idle;
                }
                self.applied.reset();
                self.sheltered = true;
            }
            return actions;
        }

        self.idle_since = None;

        // 3) 换文章 / 换视频：更新挂载点，必要时重新导航。
        let mount = MountedSnapshot {
            item_id: frame.item_id.clone(),
            files_root: frame.files_root.clone(),
            video: frame.video.clone(),
        };
        let url = if video_mode {
            video_load_url(&frame.item_id)
        } else {
            load_url(&frame.item_id)
        };
        let item_changed = self.mounted_item.as_deref() != Some(frame.item_id.as_str())
            || self.mounted_video.as_ref() != frame.video.as_ref();
        if item_changed {
            // 换文章 / 视频文件变化：进行中的创建与冻结帧都属于旧目标，直接作废。
            self.freeze.clear();
            self.create_gen += 1;
            if matches!(self.state, SnapshotState::Creating) {
                self.state = SnapshotState::Idle;
            }
        }
        if let Ok(mut guard) = self.mount.write() {
            let needs_write = guard.as_ref() != Some(&mount);
            if needs_write {
                *guard = Some(mount.clone());
            }
        }
        self.mounted_item = Some(frame.item_id.clone());
        self.mounted_video = frame.video.clone();

        let rect = (frame.origin.0, frame.origin.1, frame.size.0.max(0.0), frame.size.1.max(0.0));
        let scale = frame.scale;

        // 4) 还没有实例：需要时发起创建（真正创建在 spawn 任务里）。
        if self.live.is_none() {
            self.freeze.clear();
            if matches!(self.state, SnapshotState::Creating | SnapshotState::Failed(_)) {
                return actions;
            }
            // 尺寸还没测量出来就别建，避免 0×0 的 WebView 白耗一个子进程。
            if rect.2 < 2.0 || rect.3 < 2.0 {
                return actions;
            }
            self.create_gen += 1;
            self.state = SnapshotState::Creating;
            self.applied.reset();
            // 已经决定重建：不再视为「挂起」，否则这轮创建会被主循环判为过期。
            self.sheltered = false;
            actions.create = Some(CreateJob {
                generation: self.create_gen,
                item_id: frame.item_id.clone(),
                mount: self.mount.clone(),
                url,
                origin: (rect.0, rect.1),
                size: (rect.2, rect.3),
                scale,
                links: self.links_tx.clone(),
                ipc: self.ipc_tx.clone(),
            });
            return actions;
        }

        // 5) 有实例：按需导航 / 冻结帧状态推进 / 改尺寸 / 开关可见性。
        if let Some(live) = &self.live {
            let reload = item_changed || self.sheltered;
            if reload {
                trace(format!(
                    "load {url} item_changed={item_changed} sheltered={}",
                    self.sheltered
                ));
                let _ = live.load(&url);
                self.freeze.clear();
            }
            self.sheltered = false;

            let can_capture_live = !reload
                && self.applied.visible() == Some(true)
                && platform::capture_freeze_supported();
            let step = self.freeze.step(
                frame.occluded,
                can_capture_live,
                &frame.item_id,
                (rect.2 as f32, rect.3 as f32),
            );
            let mut effective_visible = step.effective_visible;
            actions.request_next_frame = step.request_next_frame;

            if let Some(generation) = step.start_capture {
                if let Some((timeout_tx, rx)) = live.capture_snapshot() {
                    trace(format!("freeze capture start gen={generation}"));
                    actions.freeze = Some(FreezeJob {
                        generation,
                        item_id: frame.item_id.clone(),
                        timeout_tx,
                        rx,
                    });
                } else {
                    self.freeze.abort_capture_to_fallback(generation);
                    effective_visible = false;
                }
            }

            let physical = physical_rect(rect, scale);
            // 视频播放框在 GPUI 里是圆角，原生子窗口是方的：视频模式给子窗口
            // 裁同半径圆角区域，快照/阅读模式恢复方角（阅读区是贴边内容）。
            let radius = video_mode
                .then(|| (PLAYER_CORNER_RADIUS * scale).round().max(0.0) as u32);
            let (set_rect, set_visible, set_radius) =
                self.applied.plan(physical, effective_visible, radius);
            if set_rect {
                let _ = live.set_rect((rect.0, rect.1), (rect.2, rect.3), scale);
            }
            if set_radius {
                let _ = live.set_corner_radius(radius);
            }
            if set_visible {
                trace(format!(
                    "set_visible({effective_visible}) occluded={}",
                    frame.occluded
                ));
                let _ = live.set_visible(effective_visible);
                // 灯箱把 WebView 隐去后，键盘焦点必须立刻回到宿主窗口；
                // 否则点击过页面后焦点留在被隐藏的原生子窗口里，Esc 到不了 GPUI。
                if !effective_visible && frame.release_focus {
                    let _ = live.focus_parent();
                    self.focus_return_pending = true;
                } else if effective_visible && self.focus_return_pending {
                    // 灯箱关闭、WebView 复显：焦点还给页面，滚轮/键盘继续作用于快照。
                    self.focus_return_pending = false;
                    let _ = live.focus_webview();
                }
            }
        }
        actions
    }

    /// 创建任务是否仍然有效：代际一致、仍在该文章的快照模式、还没实例。
    ///
    /// 宿主在 `create` 之前用它做最后确认，避免为已切走/已关窗的状态创建原生子窗口。
    pub(crate) fn create_is_current(&self, generation: u64, item_id: &str) -> bool {
        generation == self.create_gen
            && self.state == SnapshotState::Creating
            && self.mounted_item.as_deref() == Some(item_id)
            && !self.sheltered
            && self.live.is_none()
    }

    /// 创建完成：代际仍有效才挂回；晚到的旧任务直接丢弃（drop 即释放子进程）。
    pub(crate) fn install(&mut self, generation: u64, live: platform::Live, item_id: &str) {
        trace(format!(
            "install generation={generation} current={} id={item_id}",
            self.create_gen
        ));
        match install_verdict(
            generation,
            self.create_gen,
            self.mounted_item.as_deref(),
            item_id,
        ) {
            InstallVerdict::Stale => {
                // 旧任务晚到：不动当前状态（可能已有更新的创建在跑）。
                drop(live);
                return;
            }
            InstallVerdict::Abandoned => {
                drop(live);
                self.state = SnapshotState::Idle;
                return;
            }
            InstallVerdict::Accept => {}
        }
        self.live = Some(live);
        self.state = SnapshotState::Ready;
        // 新实例以「隐藏」创建，尺寸/可见性交给下一次 sync 按最新遮挡状态下发。
        self.applied.reset();
        self.sheltered = false;
    }

    /// 创建失败：过期错误直接忽略，只有当前代际才记录温和提示。
    pub(crate) fn fail(&mut self, generation: u64, message: String) {
        if generation != self.create_gen {
            return;
        }
        self.state = SnapshotState::Failed(message);
    }

    /// 空闲满 30 秒就释放子进程。
    pub(crate) fn maybe_reap_idle(&mut self, now: Instant) {
        if let Some(since) = self.idle_since {
            if idle_expired(since, now) {
                self.destroy();
            }
        }
    }

    /// 刚进入挂起状态、需要宿主安排一次 30 秒后的回收唤醒时返回 true（只报一次）。
    pub(crate) fn take_reap_wakeup(&mut self) -> bool {
        std::mem::take(&mut self.reap_wakeup_due)
    }

    /// 立即释放 WebView（drop 会关掉 WebView2 控制器并结束 msedgewebview2 子进程）。
    pub(crate) fn destroy(&mut self) {
        if let Some(live) = self.live.take() {
            drop(live);
        }
        if let Ok(mut guard) = self.mount.write() {
            *guard = None;
        }
        self.create_gen += 1;
        self.state = SnapshotState::Idle;
        self.mounted_item = None;
        self.mounted_video = None;
        self.applied.reset();
        self.freeze.clear();
        // 画布尺寸随阅读区失效，连同视口一起清零，避免下次创建用旧尺寸。
        self.viewport.set((0.0, 0.0, 0.0, 0.0, 0.0));
        self.idle_since = None;
        self.sheltered = false;
        self.focus_return_pending = false;
    }

    /// 测试/诊断用：当前挂载的条目。
    #[cfg(test)]
    pub(crate) fn mounted_item(&self) -> Option<&str> {
        self.mounted_item.as_deref()
    }
}

fn physical_rect(rect: (f64, f64, f64, f64), scale: f32) -> (i32, i32, u32, u32) {
    let scale = if scale.is_finite() && scale > 0.0 { scale as f64 } else { 1.0 };
    (
        (rect.0 * scale).round() as i32,
        (rect.1 * scale).round() as i32,
        (rect.2 * scale).round().max(0.0) as u32,
        (rect.3 * scale).round().max(0.0) as u32,
    )
}

/// 供 `AppView` 创建任务使用：把 `CreateJob` 变成真实实例。
/// 句柄类型随平台变化：Windows/macOS 用 `raw_window_handle`，其余平台拿不到句柄。
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(crate) fn create(
    raw: raw_window_handle::RawWindowHandle,
    job: &CreateJob,
) -> Result<platform::Live, String> {
    platform::create(
        raw,
        job.mount.clone(),
        &job.url,
        job.origin,
        job.size,
        job.scale,
        // 先以隐藏创建：install 后由下一次 sync 按最新遮挡状态显式设可见，
        // 杜绝「创建中切回纯净阅读/弹出弹窗」时的闪现穿透。
        false,
        job.links.clone(),
        job.ipc.clone(),
    )
}

/// 取当前存活窗口的原生句柄：由异步创建任务在 `update_in` 里调用，
/// 窗口已关闭时这里会拿不到（`update_in` 本身就返回 Err）。
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(crate) fn current_raw(
    window: &gpui_kit::Window,
) -> Option<raw_window_handle::RawWindowHandle> {
    // 注意：`Window` 自带同名 `window_handle()`（返回 GPUI 的 AnyWindowHandle），
    // 这里必须走 trait 的全限定调用才能拿到原生句柄。
    use raw_window_handle::HasWindowHandle;
    HasWindowHandle::window_handle(window)
        .ok()
        .map(|handle| handle.as_raw())
}

/// 不支持内嵌快照的平台：没有原生句柄，创建必然走降级。
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub(crate) fn current_raw(_window: &gpui_kit::Window) -> Option<()> {
    Some(())
}

/// Linux 等平台：没有可用的原生 WebView，直接给出可读的降级原因。
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub(crate) fn create(_raw: (), _job: &CreateJob) -> Result<platform::Live, String> {
    Err("当前平台未启用内嵌网页快照".to_string())
}


#[cfg(test)]
mod tests {
    use super::*;

    fn mount() -> (tempfile::TempDir, MountedSnapshot) {
        let dir = tempfile::tempdir().unwrap();
        let files = dir.path().join("files");
        std::fs::create_dir_all(files.join("inline")).unwrap();
        std::fs::write(files.join("snapshot.html"), b"<html></html>").unwrap();
        std::fs::write(files.join("inline").join("a 图.png"), b"png").unwrap();
        let mount = MountedSnapshot {
            item_id: "cap_123".to_string(),
            files_root: files,
            video: None,
        };
        (dir, mount)
    }

    #[test]
    fn builds_snapshot_url_inside_custom_protocol() {
        assert_eq!(
            snapshot_url("cap_123"),
            "fullfold://localhost/cap_123/snapshot.html"
        );
    }

    #[test]
    fn splits_requests_from_both_platform_schemes() {
        assert_eq!(
            split_request("fullfold://localhost/cap_123/snapshot.html"),
            Some(("cap_123".to_string(), "snapshot.html".to_string()))
        );
        assert_eq!(
            split_request("http://fullfold.localhost/cap_123/inline/a.png?x=1#y"),
            Some(("cap_123".to_string(), "inline/a.png".to_string()))
        );
        assert_eq!(split_request("https://evil.example/cap_123/x"), None);
        assert_eq!(split_request("fullfold://localhost/"), None);
    }

    #[test]
    fn resolves_files_inside_the_mount_only() {
        let (_dir, mount) = mount();
        let ok = resolve_request(&mount, "fullfold://localhost/cap_123/snapshot.html")
            .expect("合法文件应放行");
        assert!(ok.ends_with("snapshot.html"));
        let spaced = resolve_request(&mount, "fullfold://localhost/cap_123/inline/a%20%E5%9B%BE.png")
            .expect("percent-encoded 相对路径应放行");
        assert!(spaced.is_file());

        // 路径穿越的各种写法
        for uri in [
            "fullfold://localhost/cap_123/../secret.txt",
            "fullfold://localhost/cap_123/%2e%2e/secret.txt",
            "fullfold://localhost/cap_123/inline/../../secret.txt",
            "fullfold://localhost/cap_123/%2E%2E%2Fsecret.txt",
        ] {
            assert!(resolve_request(&mount, uri).is_none(), "应拒绝穿越：{uri}");
        }
        // 绝对路径 / 盘符 / 其他条目
        assert!(resolve_request(&mount, "fullfold://localhost/cap_123//etc/passwd").is_none());
        assert!(resolve_request(&mount, "fullfold://localhost/cap_123/C%3A%5CWindows").is_none());
        assert!(resolve_request(&mount, "fullfold://localhost/other/snapshot.html").is_none());
        // 不存在的文件
        assert!(resolve_request(&mount, "fullfold://localhost/cap_123/nope.png").is_none());
    }

    #[test]
    fn serves_libraries_whose_path_has_spaces() {
        // 真实场景：库目录含空格（甚至中文），WebView2 仍必须按 UTF-8 路径读盘。
        let dir = tempfile::tempdir().unwrap();
        let lib = dir.path().join("Snapshot 验证库").join("2026-12");
        let files = lib.join("cap space 9").join("files");
        std::fs::create_dir_all(files.join("inline 图")).unwrap();
        std::fs::write(files.join("snapshot.html"), b"<html></html>").unwrap();
        std::fs::write(files.join("inline 图").join("a b.png"), b"png").unwrap();
        let mount = MountedSnapshot {
            item_id: "cap_space_9".to_string(),
            files_root: files.clone(),
            video: None,
        };
        let html = resolve_request(&mount, "fullfold://localhost/cap_space_9/snapshot.html")
            .expect("含空格的库路径应解析成功");
        assert_eq!(html.canonicalize().unwrap(), files.join("snapshot.html").canonicalize().unwrap());
        let img = resolve_request(
            &mount,
            "fullfold://localhost/cap_space_9/inline%20%E5%9B%BE/a%20b.png",
        )
            .expect("含空格与中文的相对路径应解析成功");
        assert!(img.is_file());
        // 含空格也不能让 `..` 逃逸
        assert!(resolve_request(&mount, "fullfold://localhost/cap_space_9/../secret.txt").is_none());
    }

    #[test]
    fn maps_content_types_for_snapshot_assets() {
        assert_eq!(
            mime_for_path(Path::new("snapshot.html")),
            "text/html; charset=utf-8"
        );
        assert_eq!(mime_for_path(Path::new("a.JPG")), "image/jpeg");
        assert_eq!(mime_for_path(Path::new("a.png")), "image/png");
        assert_eq!(mime_for_path(Path::new("a.webp")), "image/webp");
        assert_eq!(mime_for_path(Path::new("a.svg")), "image/svg+xml");
        assert_eq!(mime_for_path(Path::new("a.css")), "text/css; charset=utf-8");
        assert_eq!(mime_for_path(Path::new("f.woff2")), "font/woff2");
        assert_eq!(
            mime_for_path(Path::new("blob.bin")),
            "application/octet-stream"
        );
    }

    #[test]
    fn allows_only_internal_navigation() {
        assert!(navigation_allowed(
            "fullfold://localhost/cap_123/snapshot.html"
        ));
        assert!(navigation_allowed(
            "http://fullfold.localhost/cap_123/snapshot.html"
        ));
        assert!(navigation_allowed("about:blank"));
        assert!(!navigation_allowed("https://example.com/a"));
        assert!(!navigation_allowed("mailto:a@b.com"));
        assert_eq!(
            external_link("https://example.com/a?b=1#c").as_deref(),
            Some("https://example.com/a?b=1#c")
        );
        assert_eq!(external_link("mailto:a@b.com").as_deref(), Some("mailto:a@b.com"));
        assert_eq!(
            external_link("www.example.com/a?b=1").as_deref(),
            Some("https://www.example.com/a?b=1")
        );
        assert!(external_link("fullfold://localhost/cap/x.html").is_none());
        assert!(external_link("about:blank").is_none());
        assert_eq!(
            new_window_action("https://example.com/x"),
            NewWindowAction::OpenExternal("https://example.com/x".to_string())
        );
        assert_eq!(
            new_window_action("fullfold://localhost/cap_1/x.html"),
            NewWindowAction::Allow
        );
        assert_eq!(new_window_action("javascript:void(0)"), NewWindowAction::Deny);
    }

    #[test]
    fn parses_only_image_preview_ipc_messages() {
        assert_eq!(
            parse_image_preview_message(
                r#"{"type":"image-preview","src":"fullfold://localhost/cap_123/inline/a.png"}"#
            )
            .as_deref(),
            Some("fullfold://localhost/cap_123/inline/a.png")
        );
        assert_eq!(
            parse_image_preview_message(
                r#"{"src":" http://fullfold.localhost/cap_123/a.png ","type":"image-preview"}"#
            )
            .as_deref(),
            Some("http://fullfold.localhost/cap_123/a.png"),
            "字段顺序无关，地址两侧空白要裁掉"
        );
        assert_eq!(parse_image_preview_message(r#"{"type":"other","src":"x"}"#), None);
        assert_eq!(parse_image_preview_message(r#"{"type":"image-preview","src":"   "}"#), None);
        assert_eq!(parse_image_preview_message(r#"{"type":"image-preview"}"#), None);
        assert_eq!(parse_image_preview_message("not json"), None);
        assert_eq!(parse_image_preview_message(""), None);
    }

    #[test]
    fn preview_gate_resolves_snapshot_images_and_blocks_animated() {
        let (_dir, mount) = mount();
        std::fs::write(mount.files_root.join("inline").join("anim.gif"), b"gif").unwrap();
        std::fs::write(mount.files_root.join("inline").join("anim.webp"), b"webp").unwrap();
        std::fs::write(mount.files_root.join("inline").join("pic.svg"), b"<svg/>").unwrap();
        std::fs::write(mount.files_root.join("inline").join("doc.pdf"), b"%PDF").unwrap();

        // 两种 scheme、query/fragment 与百分号路径都归一
        let ok = preview_path_for(
            &mount,
            "http://fullfold.localhost/cap_123/inline/a%20%E5%9B%BE.png?x=1#y",
        )
        .expect("静态图应放行");
        assert!(ok.is_file());
        assert!(preview_path_for(&mount, "fullfold://localhost/cap_123/inline/pic.svg").is_some());

        // 动图扩展名（大小写不敏感）与非图片文件一律拒绝
        assert!(preview_path_for(&mount, "fullfold://localhost/cap_123/inline/anim.gif").is_none());
        assert!(
            preview_path_for(&mount, "http://fullfold.localhost/cap_123/inline/anim.WEBP").is_none()
        );
        assert!(preview_path_for(&mount, "fullfold://localhost/cap_123/inline/doc.pdf").is_none());

        // data:/外链/越权/其他条目：绝不解析
        assert!(preview_path_for(&mount, "data:image/png;base64,AAAA").is_none());
        assert!(preview_path_for(&mount, "blob:http://fullfold.localhost/deadbeef").is_none());
        assert!(preview_path_for(&mount, "https://example.com/a.png").is_none());
        assert!(preview_path_for(&mount, "http://127.0.0.1:8931/img/a.png").is_none());
        assert!(preview_path_for(&mount, "fullfold://localhost/cap_123/../secret.png").is_none());
        assert!(preview_path_for(
            &mount,
            "http://fullfold.localhost/other/inline/a%20%E5%9B%BE.png"
        )
        .is_none());
    }

    #[test]
    fn local_lightbox_source_gate_accepts_only_snapshot_schemes() {
        // 两种平台形态都放行（大小写不敏感，容忍首尾空白）
        assert!(is_local_lightbox_src(
            "fullfold://localhost/cap_123/inline/a.png"
        ));
        assert!(is_local_lightbox_src(
            "http://fullfold.localhost/cap_123/inline/a.png"
        ));
        assert!(is_local_lightbox_src(
            "https://fullfold.localhost/cap_123/inline/a.png"
        ));
        assert!(is_local_lightbox_src(
            "  HTTP://FULLFOLD.LOCALHOST/cap_123/a.png "
        ));

        // 远程未本地化图 / data: / blob: / 站外协议一律不归灯箱管
        for src in [
            "https://example.com/a.png",
            "http://127.0.0.1:8931/img/a.png",
            "data:image/png;base64,AAAA",
            "blob:http://fullfold.localhost/deadbeef",
            "file:///C:/Windows/web/a.png",
            "//127.0.0.1/a.png",
            // 前缀钓鱼域名绝不能放行
            "fullfold://localhost.evil.example/cap_123/a.png",
            "http://fullfold.localhost.evil.example/cap_123/a.png",
            "http://evilfullfold.localhost/cap_123/a.png",
        ] {
            assert!(!is_local_lightbox_src(src), "不应放行：{src}");
        }
    }

    #[test]
    fn injected_script_gates_url_ownership_before_swallowing_clicks() {
        // 回归网（A 线补审缺陷）：注入脚本必须内嵌与宿主同源的本地协议清单，
        // 且在 preventDefault 之前判定归属——否则远程未本地化图被外层 <a> 包裹时
        // 点击会被吞掉：链接打不开、灯箱也解不出路径。
        let js = image_preview_js();
        assert!(
            !js.contains("__LOCAL_PREFIXES__"),
            "占位符必须已被协议清单替换"
        );
        for prefix in LOCAL_SRC_PREFIXES {
            assert!(
                js.contains(&format!("'{prefix}'")),
                "JS 缺少本地协议前缀：{prefix}"
            );
        }
        let gate = js
            .find("if (!isLocal(src)) { return; }")
            .expect("JS 必须在拦截前做归属判定");
        let prevent = js
            .find("ev.preventDefault();")
            .expect("JS 仍须拦截本地图点击");
        assert!(gate < prevent, "归属判定必须位于 preventDefault 之前");
        // 既有规则不回归：动图放行仍在拦截之前。
        let animated = js
            .find("(gif|webp|apng|avif)")
            .expect("动图放行规则必须保留");
        assert!(animated < prevent, "动图放行必须位于 preventDefault 之前");
    }

    #[test]
    fn occlusion_matrix_hides_on_any_overlay() {
        let base = OcclusionInput {
            space_clips: true,
            mode_snapshot: true,
            has_snapshot: true,
            is_article: true,
            ..Default::default()
        };
        assert!(should_show_webview(&base));
        // 每个遮挡开关单独打开都必须隐藏
        let toggles: [(&str, fn(&mut OcclusionInput)); 16] = [
            ("welcome", |i| i.welcome = true),
            ("settings", |i| i.settings = true),
            ("shortcuts", |i| i.shortcuts = true),
            ("quiet_dialog", |i| i.quiet_dialog = true),
            ("dialog", |i| i.dialog = true),
            ("overlay", |i| i.overlay = true),
            ("reader", |i| i.reader = true),
            ("drag", |i| i.drag = true),
            ("context_menu", |i| i.context_menu = true),
            ("popup", |i| i.popup = true),
            ("typography", |i| i.typography = true),
            ("bottom_folder", |i| i.bottom_folder = true),
            ("notices", |i| i.notices = true),
            ("hover_tip", |i| i.hover_tip = true),
            ("selection_popover", |i| i.selection_popover = true),
            ("image_preview", |i| i.image_preview = true),
        ];
        for (label, set) in toggles {
            let mut input = base.clone();
            set(&mut input);
            assert!(!should_show_webview(&input), "{label} 必须隐藏内嵌快照");
        }
        // 前置条件不满足也一律隐藏
        for (label, set) in [
            ("space", (|i: &mut OcclusionInput| i.space_clips = false) as fn(&mut OcclusionInput)),
            ("mode", |i: &mut OcclusionInput| i.mode_snapshot = false),
            ("loading", |i: &mut OcclusionInput| i.loading = true),
            ("error", |i: &mut OcclusionInput| i.has_error = true),
            ("no_snapshot", |i: &mut OcclusionInput| i.has_snapshot = false),
            ("not_article", |i: &mut OcclusionInput| i.is_article = false),
        ] {
            let mut input = base.clone();
            set(&mut input);
            assert!(!should_show_webview(&input), "{label} 必须隐藏内嵌快照");
        }
    }

    #[test]
    fn video_mode_visibility_and_player_page() {
        // 视频播放模式：与快照互斥，只要求「剪藏空间 + 视频条目 + 无遮挡」。
        let mut input = OcclusionInput {
            space_clips: true,
            mode_video: true,
            is_video: true,
            ..Default::default()
        };
        assert!(should_show_webview(&input), "已下载视频应显示内嵌播放器");
        input.settings = true;
        assert!(!should_show_webview(&input), "设置遮挡时必须隐藏播放器");
        let mut input = OcclusionInput {
            space_clips: true,
            mode_video: true,
            is_video: false,
            ..Default::default()
        };
        assert!(!should_show_webview(&input), "非视频条目不能进入播放模式");

        // 宿主：视频帧走 __player__ 导航，不加载 snapshot.html。
        let mut host = SnapshotHost::new();
        let frame = SnapshotFrame {
            mode_snapshot: false,
            video: Some(VideoPage {
                file: "original.mp4".to_string(),
                poster: Some("poster.jpg".to_string()),
                title: "示例视频".to_string(),
            }),
            occluded: false,
            destroy: false,
            item_id: "cap_v1".to_string(),
            files_root: PathBuf::from("C:/tmp/files"),
            origin: (0.0, 0.0),
            size: (640.0, 360.0),
            scale: 1.0,
            release_focus: false,
        };
        let job = host.sync(&frame).create.expect("视频模式应请求创建");
        assert!(
            job.url.ends_with("/cap_v1/__player__"),
            "视频必须加载播放页：{}",
            job.url
        );
        // 创建在飞时不重复创建；代际仍对当前条目有效。
        assert!(host.sync(&frame).create.is_none());
        assert!(host.create_is_current(job.generation, "cap_v1"));
    }

    #[test]
    fn range_parsing_covers_media_requests() {
        assert_eq!(parse_range("bytes=0-", 100), Some((0, 99)));
        assert_eq!(parse_range("bytes=10-19", 100), Some((10, 19)));
        assert_eq!(parse_range("bytes=90-500", 100), Some((90, 99)));
        assert_eq!(parse_range("bytes=-10", 100), Some((90, 99)));
        assert_eq!(parse_range("bytes=-500", 100), Some((0, 99)));
        assert_eq!(parse_range("bytes=100-", 100), None, "起点越界视为无效");
        assert_eq!(parse_range("bytes=5-2", 100), None);
        assert_eq!(parse_range("bytes=-0", 100), None);
        assert_eq!(parse_range("items=0-1", 100), None);
        assert_eq!(parse_range("bytes=0-", 0), None);
        assert_eq!(parse_range("bytes=0-9, 20-29", 100), Some((0, 9)), "只取单段");
    }

    #[test]
    fn player_html_escapes_and_encodes() {
        let html = player_html(&VideoPage {
            file: "files or 目录/视频 1.mp4".to_string(),
            poster: Some("封面.jpg".to_string()),
            title: "<script>alert('x')</script>".to_string(),
        });
        assert!(!html.contains("<script>alert"), "标题必须转义");
        assert!(html.contains("&lt;script&gt;"), "标题必须转义为实体");
        assert!(
            html.contains("files%20or%20%E7%9B%AE%E5%BD%95/%E8%A7%86%E9%A2%91%201.mp4"),
            "视频路径必须百分号编码"
        );
        assert!(html.contains("poster=\"%E5%B0%81%E9%9D%A2.jpg\""));
        assert!(html.contains("<video"), "播放页必须是原生 video 元素");
        assert!(html.contains("controls"), "必须带系统原生控制条");
    }

    #[test]
    fn reaps_only_after_thirty_idle_seconds() {
        let now = Instant::now();
        assert!(!idle_expired(now, now));
        assert!(!idle_expired(now, now + Duration::from_secs(29)));
        assert!(idle_expired(now, now + Duration::from_secs(30)));
        assert!(idle_expired(now, now + Duration::from_secs(90)));
    }

    #[test]
    fn percent_decoding_keeps_unknown_escapes() {
        assert_eq!(percent_decode("a%20b"), "a b");
        assert_eq!(percent_decode("a%2Fb"), "a/b");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("a%zzb"), "a%zzb");
        // 末尾只剩一个十六进制字符
        assert_eq!(percent_decode("a%2"), "a%2");
        assert_eq!(percent_decode("%"), "%");
    }

    #[test]
    fn percent_decoding_never_slices_multibyte_chars() {
        // 用户真实文件名：`%` 紧跟中文，旧实现会 `[i+1..i+3]` 切在多字节字符中间 panic。
        assert_eq!(percent_decode("增长50%图.png"), "增长50%图.png");
        assert_eq!(percent_decode("foo%a中.jpg"), "foo%a中.jpg");
        assert_eq!(percent_decode("%中"), "%中");
        assert_eq!(percent_decode("100%图%20a.png"), "100%图 a.png");
        // 合法转义与中文混排仍然正确解码
        assert_eq!(percent_decode("%E5%9B%BE%20a"), "图 a");
    }

    fn frame_snapshot(item: &str) -> SnapshotFrame {
        SnapshotFrame {
            mode_snapshot: true,
            video: None,
            occluded: false,
            destroy: false,
            item_id: item.to_string(),
            files_root: PathBuf::from("C:/tmp/files"),
            origin: (0.0, 0.0),
            size: (640.0, 480.0),
            scale: 1.0,
            release_focus: false,
        }
    }

    #[test]
    fn applied_state_reapplies_visibility_after_suspend() {
        // 回归：挂起后 30 秒内切回，若 `applied` 仍记着 visible=true，
        // 就会跳过 set_visible(true) → 永久白屏。
        let mut applied = AppliedState::default();
        assert_eq!(applied.plan((0, 0, 1120, 840), true, None), (true, true, true));
        assert_eq!(applied.plan((0, 0, 1120, 840), true, None), (false, false, false));
        // 真正隐藏（挂起）时先下发 false，再清空记录
        assert_eq!(applied.plan((0, 0, 1120, 840), false, None), (false, true, false));
        applied.reset();
        assert_eq!(applied.visible(), None);
        // 恢复：必须重新下发尺寸与可见性
        assert_eq!(applied.plan((0, 0, 1120, 840), true, None), (true, true, true));
    }

    #[test]
    fn applied_state_rounds_player_child_and_tracks_size() {
        let mut applied = AppliedState::default();
        // 视频模式首帧：尺寸、可见、圆角一起下发。
        assert_eq!(applied.plan((0, 0, 1120, 840), true, Some(18)), (true, true, true));
        // 状态稳定：什么都不发。
        assert_eq!(applied.plan((0, 0, 1120, 840), true, Some(18)), (false, false, false));
        // 视频模式尺寸变化：圆角区域绑定窗口尺寸，必须随尺寸重建。
        assert_eq!(applied.plan((0, 0, 1120, 700), true, Some(18)), (true, false, true));
        // 切回快照模式：清除圆角区域，之后不再下发。
        assert_eq!(applied.plan((0, 0, 1120, 700), true, None), (false, false, true));
        assert_eq!(applied.plan((0, 0, 1120, 700), true, None), (false, false, false));
        // 再切回视频模式：重新下发圆角。
        assert_eq!(applied.plan((0, 0, 1120, 700), true, Some(18)), (false, false, true));
    }

    #[test]
    fn suspend_invalidates_pending_create_and_clears_applied() {
        let mut host = SnapshotHost::new();
        let frame = frame_snapshot("cap_1");
        let job = host.sync(&frame).create.expect("应请求创建");
        // 模拟「此前已经显示过」
        host.applied.plan((0, 0, 1120, 840), true, None);
        assert_eq!(host.applied.visible(), Some(true));

        let clean = SnapshotFrame {
            mode_snapshot: false,
            ..frame.clone()
        };
        assert!(host.sync(&clean).create.is_none());
        // 创建被作废、状态回到 Idle，30 秒内切回可以重新创建
        assert_eq!(host.state(), SnapshotState::Idle);
        assert!(!host.create_is_current(job.generation, "cap_1"));
        assert_eq!(host.applied.visible(), None, "挂起必须清空已下发状态");

        let job2 = host.sync(&frame).create.expect("切回快照应重新创建");
        assert_ne!(job2.generation, job.generation, "每次创建都要推进代际");
        assert!(host.create_is_current(job2.generation, "cap_1"));
        assert!(!host.create_is_current(job.generation, "cap_1"));
        // 恢复可见：plan 必须要求重新下发 set_visible
        let (_, set_visible, _) = host.applied.plan((0, 0, 1120, 840), true, None);
        assert!(set_visible);
    }

    #[test]
    fn switching_item_invalidates_inflight_create() {
        let mut host = SnapshotHost::new();
        let first = frame_snapshot("cap_a");
        let job = host.sync(&first).create.expect("应请求创建");
        // 创建还没回来就换了文章：旧创建作废，并立刻为新文章发起新的创建
        let second = frame_snapshot("cap_b");
        let job_b = host.sync(&second).create.expect("换文章后应为新文章创建");
        assert_eq!(job_b.item_id, "cap_b");
        assert_ne!(job_b.generation, job.generation);
        assert!(!host.create_is_current(job.generation, "cap_a"));
        assert!(!host.create_is_current(job_b.generation, "cap_a"));
        assert!(host.create_is_current(job_b.generation, "cap_b"));
    }

    #[test]
    fn stale_generation_is_ignored() {
        // 旧任务晚到：不动当前状态、不记录过期错误。
        assert_eq!(install_verdict(1, 2, Some("cap_1"), "cap_1"), InstallVerdict::Stale);
        assert_eq!(
            install_verdict(2, 2, Some("cap_other"), "cap_1"),
            InstallVerdict::Abandoned
        );
        assert_eq!(install_verdict(2, 2, Some("cap_1"), "cap_1"), InstallVerdict::Accept);

        let mut host = SnapshotHost::new();
        let frame = frame_snapshot("cap_1");
        let job = host.sync(&frame).create.expect("应请求创建");
        host.destroy();
        assert_eq!(host.state(), SnapshotState::Idle);
        // 销毁后旧任务到达：既不能装上实例，也不能把状态改成 Failed
        host.fail(job.generation, "旧任务失败".to_string());
        assert_eq!(host.state(), SnapshotState::Idle);
        assert!(!host.create_is_current(job.generation, "cap_1"));
    }

    #[test]
    fn host_never_creates_before_measuring() {
        let mut host = SnapshotHost::new();
        let frame = SnapshotFrame {
            mode_snapshot: true,
            video: None,
            occluded: false,
            destroy: false,
            item_id: "cap_1".to_string(),
            files_root: PathBuf::from("C:/tmp/files"),
            origin: (0.0, 0.0),
            size: (0.0, 0.0),
            scale: 1.0,
            release_focus: false,
        };
        assert!(host.sync(&frame).create.is_none(), "0×0 不该创建 WebView");
        assert_eq!(host.state(), SnapshotState::Idle);
        let frame = SnapshotFrame {
            size: (640.0, 480.0),
            ..frame
        };
        let job = host.sync(&frame).create.expect("测量后应请求创建");
        assert!(job.url.ends_with("/cap_1/snapshot.html"));
        assert_eq!(job.item_id, "cap_1");
        assert_eq!(host.state(), SnapshotState::Creating);
        assert!(host.create_is_current(job.generation, "cap_1"));
        // 创建中不重复发起
        assert!(host.sync(&frame).create.is_none());
        // 切回纯净阅读（destroy=false/mode=false）不会立刻销毁，留待 30s 回收
        host.fail(job.generation, "测试用失败".to_string());
        assert!(matches!(host.state(), SnapshotState::Failed(_)));
        host.destroy();
        assert_eq!(host.state(), SnapshotState::Idle);
        assert!(host.mounted_item().is_none());
    }

    fn dummy_render_image(width: u32, height: u32) -> Arc<gpui_kit::RenderImage> {
        let buf = image::RgbaImage::from_pixel(width, height, image::Rgba([0, 0, 255, 255]));
        Arc::new(gpui_kit::RenderImage::new(vec![image::Frame::new(buf)]))
    }

    #[test]
    fn hover_tip_is_suppressed_in_snapshot_mode() {
        // 顶栏向下悬停气泡在快照模式下必须被抑制，避免鼠标移过顶栏图标时整页闪白。
        assert!(should_render_reader_hover_tip(false, false, false));
        assert!(!should_render_reader_hover_tip(true, false, false));
        assert!(!should_render_reader_hover_tip(false, true, false));
        assert!(!should_render_reader_hover_tip(false, false, true));
    }

    #[test]
    fn freeze_lifecycle_paints_before_hiding_and_restores_on_unocclude() {
        let mut fc = FreezeController::default();
        let captured_size = (720.0, 540.0);

        // 1) 未遮挡：保持可见，无冻结帧。
        let s0 = fc.step(false, true, "cap_1", captured_size);
        assert_eq!(
            s0,
            FreezeStep {
                effective_visible: true,
                start_capture: None,
                request_next_frame: false,
            }
        );
        assert!(matches!(fc.backdrop(), FrozenBackdrop::None));

        // 2) 打开浮层（occluded=true）：先发起异步截图，暂保持 WebView 可见避免闪白。
        let s1 = fc.step(true, true, "cap_1", captured_size);
        let generation = s1.start_capture.expect("应发起异步截图");
        assert!(s1.effective_visible, "抓取期间 WebView 必须保持可见");
        assert!(!s1.request_next_frame);
        assert!(matches!(fc.backdrop(), FrozenBackdrop::None));

        // 等待期间重复 step 不重复抓图、仍保持可见。
        let s1b = fc.step(true, true, "cap_1", captured_size);
        assert!(s1b.effective_visible);
        assert!(s1b.start_capture.is_none());

        // 3) 截图回调到达：进入 ReadyToPaint，底层垫图立即可供渲染并锁定抓取时的逻辑宽高。
        let img = dummy_render_image(4, 4);
        let img_id = img.id;
        assert!(fc.finish(generation, "cap_1", FreezeOutcome::Ready(img)));
        assert!(matches!(
            fc.backdrop(),
            FrozenBackdrop::Image { ref image, size } if image.id == img_id && size == captured_size
        ));

        // 4) 帧 N：GPUI 本帧绘制冻结帧，仍保持 WebView 可见 1 帧并请求下一帧。
        let s2 = fc.step(true, true, "cap_1", captured_size);
        assert!(s2.effective_visible, "画冻结帧的同一帧先保持 WebView 可见");
        assert!(s2.request_next_frame, "必须请求下一帧完成隐藏切换");
        assert!(matches!(
            fc.backdrop(),
            FrozenBackdrop::Image { ref image, size } if image.id == img_id && size == captured_size
        ));

        // 5) 帧 N+1：即便此时窗口缩放或拖分栏，冻结帧仍锁定抓取时的 1:1 逻辑宽高防拉伸。
        let resized = (960.0, 620.0);
        let s3 = fc.step(true, true, "cap_1", resized);
        assert!(!s3.effective_visible, "冻结帧落地后必须隐藏原生 WebView");
        assert!(!s3.request_next_frame);
        assert!(matches!(
            fc.backdrop(),
            FrozenBackdrop::Image { ref image, size } if image.id == img_id && size == captured_size
        ));

        // 6) 关闭浮层（occluded=false）：同一帧立刻恢复 WebView 可见并释放冻结帧纹理！
        let s4 = fc.step(false, true, "cap_1", resized);
        assert!(s4.effective_visible, "遮挡解除后必须立即恢复可见");
        assert!(matches!(fc.backdrop(), FrozenBackdrop::None));
        let retired = fc.drain_retired();
        assert_eq!(retired.len(), 1, "旧冻结帧必须进入待释放队列以 drop_image");
        assert_eq!(retired[0].id, img_id);
        assert!(fc.drain_retired().is_empty());
    }

    #[test]
    fn freeze_timeout_and_failure_always_hide_webview_with_fallback() {
        for outcome_kind in ["timeout", "failed"] {
            let mut fc = FreezeController::default();
            let sz = (640.0, 480.0);
            let s1 = fc.step(true, true, "cap_1", sz);
            let generation = s1.start_capture.expect("应发起异步截图");
            assert!(s1.effective_visible);

            let outcome = if outcome_kind == "timeout" {
                FreezeOutcome::TimedOut
            } else {
                FreezeOutcome::Failed("模拟失败".to_string())
            };
            assert!(fc.finish(generation, "cap_1", outcome));
            assert!(matches!(fc.backdrop(), FrozenBackdrop::Fallback));

            // 帧 N 先画柔和兜底提示并请求下一帧，帧 N+1 必定隐藏 WebView（绝不挡住弹窗）。
            let s2 = fc.step(true, true, "cap_1", sz);
            assert!(s2.request_next_frame);
            let s3 = fc.step(true, true, "cap_1", sz);
            assert!(!s3.effective_visible, "{outcome_kind} 后必须隐藏 WebView");
            assert!(matches!(fc.backdrop(), FrozenBackdrop::Fallback));
        }
    }

    #[test]
    fn fast_unocclude_during_capture_discards_stale_callback_without_hiding() {
        let mut fc = FreezeController::default();
        let sz = (640.0, 480.0);
        let s1 = fc.step(true, true, "cap_1", sz);
        let generation = s1.start_capture.expect("应发起异步截图");
        assert!(s1.effective_visible);

        // 回调尚未到达，用户就关掉了菜单（occluded=false）。
        let s2 = fc.step(false, true, "cap_1", sz);
        assert!(s2.effective_visible);
        assert!(matches!(fc.backdrop(), FrozenBackdrop::None));

        // 晚到的回调必须被代际判定丢弃，不能隐藏 WebView，也不能留下纹理。
        let stale_img = dummy_render_image(2, 2);
        assert!(!fc.finish(generation, "cap_1", FreezeOutcome::Ready(stale_img)));
        assert!(matches!(fc.backdrop(), FrozenBackdrop::None));
        assert!(fc.drain_retired().is_empty());

        // 再次保持未遮挡，持续可见。
        let s3 = fc.step(false, true, "cap_1", sz);
        assert!(s3.effective_visible);
    }

    #[test]
    fn freeze_without_live_capture_hides_immediately_with_fallback() {
        // 非 macOS 平台或 WebView 尚不可见时：不等待截图，立刻隐藏并提供柔和占位。
        let mut fc = FreezeController::default();
        let sz = (640.0, 480.0);
        let s1 = fc.step(true, false, "cap_1", sz);
        assert!(!s1.effective_visible);
        assert!(s1.start_capture.is_none());
        assert!(!s1.request_next_frame);
        assert!(matches!(fc.backdrop(), FrozenBackdrop::Fallback));

        // 解除遮挡恢复可见。
        let s2 = fc.step(false, false, "cap_1", sz);
        assert!(s2.effective_visible);
        assert!(matches!(fc.backdrop(), FrozenBackdrop::None));
    }

    #[test]
    fn clearing_freeze_on_item_switch_or_destroy_retires_texture_and_invalidates_gen() {
        let mut fc = FreezeController::default();
        let sz = (640.0, 480.0);
        let generation = fc.step(true, true, "cap_a", sz).start_capture.unwrap();
        let img = dummy_render_image(4, 4);
        assert!(fc.finish(generation, "cap_a", FreezeOutcome::Ready(img)));
        let _ = fc.step(true, true, "cap_a", sz);
        let _ = fc.step(true, true, "cap_a", sz);
        assert!(matches!(fc.backdrop(), FrozenBackdrop::Image { .. }));

        // 换文章 / 切回纯净阅读 / 销毁时调用 clear()
        fc.clear();
        assert!(matches!(fc.backdrop(), FrozenBackdrop::None));
        assert_eq!(fc.drain_retired().len(), 1);

        // 旧文章回调不会污染新状态
        let late = dummy_render_image(4, 4);
        assert!(!fc.finish(generation, "cap_a", FreezeOutcome::Ready(late)));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_cg_image_converts_to_top_down_bgra_render_image() {
        use objc2_core_foundation::{CGPoint, CGRect, CGSize};
        use objc2_core_graphics::{
            kCGColorSpaceSRGB, CGBitmapContextCreate, CGBitmapContextCreateImage, CGColorSpace,
            CGContext, CGImageAlphaInfo, CGImageByteOrderInfo,
        };

        // 用 CoreGraphics 创建 2x2 RGBA 图像：
        // 在 CG 用户坐标系中 y=1 是顶行（红、绿），y=0 是底行（蓝、白）。
        let space = CGColorSpace::with_name(unsafe { Some(kCGColorSpaceSRGB) })
            .or_else(CGColorSpace::new_device_rgb)
            .expect("sRGB color space");
        let mut raw = vec![0u8; 2 * 2 * 4];
        let bitmap_info =
            CGImageByteOrderInfo::Order32Big.0 | CGImageAlphaInfo::PremultipliedLast.0;
        let cg_image = {
            let ctx = unsafe {
                CGBitmapContextCreate(
                    raw.as_mut_ptr().cast(),
                    2,
                    2,
                    8,
                    8,
                    Some(&space),
                    bitmap_info,
                )
            }
            .expect("source bitmap context");
            // 顶行左 (0,1): 纯红 RGBA(255, 0, 0, 255)
            CGContext::set_rgb_fill_color(Some(&ctx), 1.0, 0.0, 0.0, 1.0);
            CGContext::fill_rect(
                Some(&ctx),
                CGRect::new(CGPoint::new(0.0, 1.0), CGSize::new(1.0, 1.0)),
            );
            // 顶行右 (1,1): 纯绿 RGBA(0, 255, 0, 255)
            CGContext::set_rgb_fill_color(Some(&ctx), 0.0, 1.0, 0.0, 1.0);
            CGContext::fill_rect(
                Some(&ctx),
                CGRect::new(CGPoint::new(1.0, 1.0), CGSize::new(1.0, 1.0)),
            );
            // 底行左 (0,0): 纯蓝 RGBA(0, 0, 255, 255)
            CGContext::set_rgb_fill_color(Some(&ctx), 0.0, 0.0, 1.0, 1.0);
            CGContext::fill_rect(
                Some(&ctx),
                CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(1.0, 1.0)),
            );
            // 底行右 (1,0): 纯白 RGBA(255, 255, 255, 255)
            CGContext::set_rgb_fill_color(Some(&ctx), 1.0, 1.0, 1.0, 1.0);
            CGContext::fill_rect(
                Some(&ctx),
                CGRect::new(CGPoint::new(1.0, 0.0), CGSize::new(1.0, 1.0)),
            );
            CGBitmapContextCreateImage(Some(&ctx)).expect("source CGImage")
        };

        let render = platform::cg_image_to_render_image(&cg_image).expect("转换 RenderImage 成功");
        let bytes = render.as_bytes(0).expect("首帧像素存在");
        assert_eq!(bytes.len(), 16);

        // GPUI RenderImage 是 top-down BGRA8：
        // 第 0 行 (top): 左=红 [B=0, G=0, R=255, A=255]，右=绿 [0, 255, 0, 255]
        // 第 1 行 (bottom): 左=蓝 [B=255, G=0, R=0, A=255]，右=白 [255, 255, 255, 255]
        assert_eq!(&bytes[0..4], &[0, 0, 255, 255], "顶行左应为 BGRA 纯红（红蓝未颠倒、未倒立）");
        assert_eq!(&bytes[4..8], &[0, 255, 0, 255], "顶行右应为 BGRA 纯绿");
        assert_eq!(&bytes[8..12], &[255, 0, 0, 255], "底行左应为 BGRA 纯蓝");
        assert_eq!(&bytes[12..16], &[255, 255, 255, 255], "底行右应为 BGRA 纯白");
    }
}
