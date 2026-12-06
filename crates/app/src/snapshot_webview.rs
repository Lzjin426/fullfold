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
//! - WebView2 的 `WebContext` 显式指向可写目录（`%LOCALAPPDATA%\fullfold\webview2`），
//!   绝不写到只读的安装目录。
//!
//! Linux 未装 `webkit2gtk`，整段编译成安全空桩：`supported()` 返回 false，
//! 阅读区自动退回「在系统浏览器打开离线快照」。

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

/// 自定义协议名。
pub(crate) const CUSTOM_PROTOCOL: &str = "fullfold";

/// 切回「纯净阅读」后，空闲多久彻底释放 WebView 子进程。
pub(crate) const IDLE_REAP_AFTER: Duration = Duration::from_secs(30);

/// 当前挂载的快照：条目 ID + 规范化后的 `files/` 根目录。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MountedSnapshot {
    /// 当前挂载的条目 ID（与请求路径里的第一段比对）。
    pub item_id: String,
    /// `<item_dir>/files`，所有请求只能落在这个目录之下。
    pub files_root: PathBuf,
}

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
}

impl Default for SnapshotFrame {
    fn default() -> Self {
        Self {
            mode_snapshot: false,
            occluded: false,
            destroy: true,
            item_id: String::new(),
            files_root: PathBuf::new(),
            origin: (0.0, 0.0),
            size: (0.0, 0.0),
            scale: 1.0,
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

/// 遮挡矩阵：只有全部「无遮挡」条件成立，才允许显示内嵌 WebView。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct OcclusionInput {
    pub space_clips: bool,
    pub mode_snapshot: bool,
    pub loading: bool,
    pub has_error: bool,
    pub has_snapshot: bool,
    pub is_article: bool,
    pub welcome: bool,
    pub settings: bool,
    pub pair: bool,
    pub quiet_dialog: bool,
    pub dialog: bool,
    pub overlay: bool,
    pub reader: bool,
    pub drag: bool,
    pub context_menu: bool,
    pub popup: bool,
    pub inspector: bool,
    pub typography: bool,
    pub bottom_folder: bool,
    pub notices: bool,
    pub hover_tip: bool,
    pub update_pill: bool,
    /// 划词浮层（高亮/批注气泡）可见时必须隐藏，否则会被原生子窗口盖住。
    pub selection_popover: bool,
}

/// 纯函数版本的「是否显示内嵌快照」：任一遮挡成立立即 false。
pub(crate) fn should_show_webview(input: &OcclusionInput) -> bool {
    if !input.space_clips
        || !input.mode_snapshot
        || input.loading
        || input.has_error
        || !input.has_snapshot
        || !input.is_article
    {
        return false;
    }
    !(input.welcome
        || input.settings
        || input.pair
        || input.quiet_dialog
        || input.dialog
        || input.overlay
        || input.reader
        || input.drag
        || input.context_menu
        || input.popup
        || input.inspector
        || input.typography
        || input.bottom_folder
        || input.notices
        || input.hover_tip
        || input.update_pill
        || input.selection_popover)
}

/// 可选诊断日志：只有设置环境变量 `FULLFOLD_WEBVIEW_LOG` 时才写
/// `%TEMP%\fullfold_webview.log`，正常使用时完全静默、不产生文件；
/// 真机排查自定义协议/导航问题时打开即可。
pub(crate) fn trace(message: impl AsRef<str>) {
    if std::env::var_os("FULLFOLD_WEBVIEW_LOG").is_none() {
        return;
    }
    use std::io::Write;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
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

// ---------------------------------------------------------------- 平台层

#[cfg(any(target_os = "windows", target_os = "macos"))]
mod platform {
    use super::*;

    /// 一个真实存在的 WebView 实例（连同必须与它同寿的 `WebContext`）。
    pub(crate) struct Live {
        webview: wry::WebView,
        /// wry 文档要求：`WebContext` 一旦被 drop，macOS 上的自定义协议会失效。
        _context: wry::WebContext,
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

        pub(crate) fn set_visible(&self, visible: bool) -> Result<(), String> {
            self.webview.set_visible(visible).map_err(|e| e.to_string())
        }

        pub(crate) fn load(&self, url: &str) -> Result<(), String> {
            self.webview.load_url(url).map_err(|e| e.to_string())
        }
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
        let dir = base.join("fullfold").join(name);
        std::fs::create_dir_all(&dir).ok()?;
        // 可写性自检：目录存在但只读（如受管机器）时也要走降级页。
        let probe = dir.join(".writable-probe");
        std::fs::write(&probe, b"ok").ok()?;
        let _ = std::fs::remove_file(&probe);
        Some(dir)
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
        let window = unsafe { raw_window_handle::WindowHandle::borrow_raw(raw) };
        let webview = builder
            .build_as_child(&window)
            .map_err(|err| format!("创建内嵌网页快照失败：{err}"))?;
        crate::snapshot_webview::trace(format!("created url={url} rect={origin:?}/{size:?} scale={scale}"));
        let _ = HasWindowHandle::window_handle(&window);
        Ok(Live {
            webview,
            _context: context,
        })
    }

    /// 自定义协议应答：只读挂载目录里的文件。
    fn respond(
        mount: &SnapshotMount,
        request: wry::http::Request<Vec<u8>>,
    ) -> wry::http::Response<std::borrow::Cow<'static, [u8]>> {
        let uri = request.uri().to_string();
        crate::snapshot_webview::trace(format!("req {uri}"));
        let resolved = {
            let guard = mount.read().ok();
            guard
                .as_ref()
                .and_then(|m| m.as_ref())
                .and_then(|m| resolve_request(m, &uri))
        };
        let Some(path) = resolved else {
            crate::snapshot_webview::trace(format!("req404 {uri}"));
            return plain(404, "not found");
        };
        match std::fs::read(&path) {
            Ok(bytes) => wry::http::Response::builder()
                .status(200)
                .header("Content-Type", mime_for_path(&path))
                .header("Cache-Control", "no-store")
                .body(std::borrow::Cow::Owned(bytes))
                .unwrap_or_else(|_| plain(500, "response error")),
            Err(_) => plain(404, "not found"),
        }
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
        pub(crate) fn set_visible(&self, _visible: bool) -> Result<(), String> {
            Ok(())
        }
        pub(crate) fn load(&self, _url: &str) -> Result<(), String> {
            Ok(())
        }
    }

}

/// 是否支持原生内嵌快照（Linux 为 false，阅读区显示兜底入口）。
pub(crate) fn supported() -> bool {
    cfg!(any(target_os = "windows", target_os = "macos"))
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
}

impl AppliedState {
    /// 算出本帧真正需要下发的动作，并把记录推进到目标值。
    pub(crate) fn plan(
        &mut self,
        physical: (i32, i32, u32, u32),
        visible: bool,
    ) -> (bool, bool) {
        let set_rect = self.rect != Some(physical);
        let set_visible = self.visible != Some(visible);
        if set_rect {
            self.rect = Some(physical);
        }
        if set_visible {
            self.visible = Some(visible);
        }
        (set_rect, set_visible)
    }

    /// 状态未知：下一次必须把尺寸与可见性全部重新下发。
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }

    #[cfg(test)]
    pub(crate) fn visible(&self) -> Option<bool> {
        self.visible
    }
}

/// 阅读区快照宿主：管挂载点、可见性、位置与空闲回收。
pub(crate) struct SnapshotHost {
    mount: SnapshotMount,
    links_tx: async_channel::Sender<String>,
    links_rx: async_channel::Receiver<String>,
    /// 最近一次测量到的画布视口（逻辑坐标 + 尺寸 + scale）。
    viewport: Rc<Cell<(f32, f32, f32, f32, f32)>>,
    live: Option<platform::Live>,
    state: SnapshotState,
    mounted_item: Option<String>,
    /// 原生侧已经生效的尺寸/可见性。
    applied: AppliedState,
    /// 创建代际：发起创建、挂起、换文章、销毁时推进。
    create_gen: u64,
    idle_since: Option<Instant>,
    sheltered: bool,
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
        Self {
            mount: Arc::new(RwLock::new(None)),
            links_tx,
            links_rx,
            viewport: Rc::new(Cell::new((0.0, 0.0, 0.0, 0.0, 0.0))),
            live: None,
            state: SnapshotState::Idle,
            mounted_item: None,
            applied: AppliedState::default(),
            create_gen: 0,
            idle_since: None,
            sheltered: false,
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

    /// 外链通道的接收端：由 `AppView` 起一个常驻异步循环 `recv().await`，
    /// 收到即刻派发 `Job::OpenUrl`——不依赖 `tick_animations`（画面静止时不出帧）。
    pub(crate) fn external_links(&self) -> async_channel::Receiver<String> {
        self.links_rx.clone()
    }

    /// 每帧同步：可见性、位置、目标文档与懒创建/回收。
    pub(crate) fn sync(&mut self, frame: &SnapshotFrame) -> Option<CreateJob> {
        // 1) 必须彻底销毁的情形：切空间、欢迎页、换库、无快照、窗口关闭。
        if frame.destroy {
            self.destroy();
            return None;
        }

        // 2) 切回「纯净阅读」：立即隐藏并卸载，开始计时；满 30 秒再释放。
        if !frame.mode_snapshot {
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
            return None;
        }

        self.idle_since = None;

        // 3) 换文章：更新挂载点，必要时重新导航。
        let mount = MountedSnapshot {
            item_id: frame.item_id.clone(),
            files_root: frame.files_root.clone(),
        };
        let url = load_url(&frame.item_id);
        let item_changed = self.mounted_item.as_deref() != Some(frame.item_id.as_str());
        if item_changed {
            // 换文章：进行中的创建属于旧文章，直接作废，否则会卡在「正在加载」。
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

        let visible = !frame.occluded;
        let rect = (frame.origin.0, frame.origin.1, frame.size.0.max(0.0), frame.size.1.max(0.0));
        let scale = frame.scale;

        // 4) 还没有实例：需要时发起创建（真正创建在 spawn 任务里）。
        if self.live.is_none() {
            if matches!(self.state, SnapshotState::Creating | SnapshotState::Failed(_)) {
                return None;
            }
            // 尺寸还没测量出来就别建，避免 0×0 的 WebView 白耗一个子进程。
            if rect.2 < 2.0 || rect.3 < 2.0 {
                return None;
            }
            self.create_gen += 1;
            self.state = SnapshotState::Creating;
            self.applied.reset();
            // 已经决定重建：不再视为「挂起」，否则这轮创建会被主循环判为过期。
            self.sheltered = false;
            return Some(CreateJob {
                generation: self.create_gen,
                item_id: frame.item_id.clone(),
                mount: self.mount.clone(),
                url,
                origin: (rect.0, rect.1),
                size: (rect.2, rect.3),
                scale,
                links: self.links_tx.clone(),
            });
        }

        // 5) 有实例：按需导航 / 改尺寸 / 开关可见性，全部只在真正变化时调用。
        if let Some(live) = &self.live {
            if item_changed || self.sheltered {
                trace(format!("load {url} item_changed={item_changed} sheltered={}", self.sheltered));
                let _ = live.load(&url);
            }
            self.sheltered = false;
            let physical = physical_rect(rect, scale);
            let (set_rect, set_visible) = self.applied.plan(physical, visible);
            if set_rect {
                let _ = live.set_rect((rect.0, rect.1), (rect.2, rect.3), scale);
            }
            if set_visible {
                let _ = live.set_visible(visible);
            }
        }
        None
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
        self.applied.reset();
        // 画布尺寸随阅读区失效，连同视口一起清零，避免下次创建用旧尺寸。
        self.viewport.set((0.0, 0.0, 0.0, 0.0, 0.0));
        self.idle_since = None;
        self.sheltered = false;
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
        let toggles: [(&str, fn(&mut OcclusionInput)); 17] = [
            ("welcome", |i| i.welcome = true),
            ("settings", |i| i.settings = true),
            ("pair", |i| i.pair = true),
            ("quiet_dialog", |i| i.quiet_dialog = true),
            ("dialog", |i| i.dialog = true),
            ("overlay", |i| i.overlay = true),
            ("reader", |i| i.reader = true),
            ("drag", |i| i.drag = true),
            ("context_menu", |i| i.context_menu = true),
            ("popup", |i| i.popup = true),
            ("inspector", |i| i.inspector = true),
            ("typography", |i| i.typography = true),
            ("bottom_folder", |i| i.bottom_folder = true),
            ("notices", |i| i.notices = true),
            ("hover_tip", |i| i.hover_tip = true),
            ("update_pill", |i| i.update_pill = true),
            ("selection_popover", |i| i.selection_popover = true),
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
            occluded: false,
            destroy: false,
            item_id: item.to_string(),
            files_root: PathBuf::from("C:/tmp/files"),
            origin: (0.0, 0.0),
            size: (640.0, 480.0),
            scale: 1.0,
        }
    }

    #[test]
    fn applied_state_reapplies_visibility_after_suspend() {
        // 回归：挂起后 30 秒内切回，若 `applied` 仍记着 visible=true，
        // 就会跳过 set_visible(true) → 永久白屏。
        let mut applied = AppliedState::default();
        assert_eq!(applied.plan((0, 0, 1120, 840), true), (true, true));
        assert_eq!(applied.plan((0, 0, 1120, 840), true), (false, false));
        // 真正隐藏（挂起）时先下发 false，再清空记录
        assert_eq!(applied.plan((0, 0, 1120, 840), false), (false, true));
        applied.reset();
        assert_eq!(applied.visible(), None);
        // 恢复：必须重新下发尺寸与可见性
        assert_eq!(applied.plan((0, 0, 1120, 840), true), (true, true));
    }

    #[test]
    fn suspend_invalidates_pending_create_and_clears_applied() {
        let mut host = SnapshotHost::new();
        let frame = frame_snapshot("cap_1");
        let job = host.sync(&frame).expect("应请求创建");
        // 模拟「此前已经显示过」
        host.applied.plan((0, 0, 1120, 840), true);
        assert_eq!(host.applied.visible(), Some(true));

        let clean = SnapshotFrame {
            mode_snapshot: false,
            ..frame.clone()
        };
        assert!(host.sync(&clean).is_none());
        // 创建被作废、状态回到 Idle，30 秒内切回可以重新创建
        assert_eq!(host.state(), SnapshotState::Idle);
        assert!(!host.create_is_current(job.generation, "cap_1"));
        assert_eq!(host.applied.visible(), None, "挂起必须清空已下发状态");

        let job2 = host.sync(&frame).expect("切回快照应重新创建");
        assert_ne!(job2.generation, job.generation, "每次创建都要推进代际");
        assert!(host.create_is_current(job2.generation, "cap_1"));
        assert!(!host.create_is_current(job.generation, "cap_1"));
        // 恢复可见：plan 必须要求重新下发 set_visible
        let (_, set_visible) = host.applied.plan((0, 0, 1120, 840), true);
        assert!(set_visible);
    }

    #[test]
    fn switching_item_invalidates_inflight_create() {
        let mut host = SnapshotHost::new();
        let first = frame_snapshot("cap_a");
        let job = host.sync(&first).expect("应请求创建");
        // 创建还没回来就换了文章：旧创建作废，并立刻为新文章发起新的创建
        let second = frame_snapshot("cap_b");
        let job_b = host.sync(&second).expect("换文章后应为新文章创建");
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
        let job = host.sync(&frame).expect("应请求创建");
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
            occluded: false,
            destroy: false,
            item_id: "cap_1".to_string(),
            files_root: PathBuf::from("C:/tmp/files"),
            origin: (0.0, 0.0),
            size: (0.0, 0.0),
            scale: 1.0,
        };
        assert!(host.sync(&frame).is_none(), "0×0 不该创建 WebView");
        assert_eq!(host.state(), SnapshotState::Idle);
        let frame = SnapshotFrame {
            size: (640.0, 480.0),
            ..frame
        };
        let job = host.sync(&frame).expect("测量后应请求创建");
        assert!(job.url.ends_with("/cap_1/snapshot.html"));
        assert_eq!(job.item_id, "cap_1");
        assert_eq!(host.state(), SnapshotState::Creating);
        assert!(host.create_is_current(job.generation, "cap_1"));
        // 创建中不重复发起
        assert!(host.sync(&frame).is_none());
        // 切回纯净阅读（destroy=false/mode=false）不会立刻销毁，留待 30s 回收
        host.fail(job.generation, "测试用失败".to_string());
        assert!(matches!(host.state(), SnapshotState::Failed(_)));
        host.destroy();
        assert_eq!(host.state(), SnapshotState::Idle);
        assert!(host.mounted_item().is_none());
    }
}
