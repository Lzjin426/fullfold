//! 软件内视频播放的 Windows WebView2 宿主（其他平台为零尺寸空桩）。
//!
//! 设计目标与 `snapshot_webview.rs` 同源，但更轻：
//! - 懒创建：只有打开视频预览且没有被浮层遮挡时才创建子 WebView；
//! - 自定义协议 `fullfoldvideo` 以 HTTP 206 分段流式返回本地文件（单次 ≤ 2 MiB），
//!   绝不用 `std::fs::read` 把 1GB 视频整体读进内存；
//! - GPUI 负责顶/底控制条，WebView 只承载中间画面，并通过 IPC 同步播放状态、
//!   转发 `Esc` / `Space` / 方向键 / `F` / `Delete`，避免焦点被 WebView 吃掉；
//! - 遮挡矩阵 `VideoOcclusionInput` 可单测：任一浮层出现立即隐藏并暂停。

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(crate) const CUSTOM_PROTOCOL: &str = "fullfoldvideo";
/// 单次 206 响应最多返回 2 MiB。
pub(crate) const CHUNK_BYTES: u64 = 2 * 1024 * 1024;
/// 隐藏满 30 秒回收 WebView2 子进程。
pub(crate) const IDLE_REAP_AFTER: Duration = Duration::from_secs(30);

/// 一张正在播放的视频：本地文件与扩展名。
#[derive(Debug, Clone)]
pub(crate) struct VideoMount {
    pub path: PathBuf,
    /// 小写、不带点，限 mp4 / mov / m4v。
    pub ext: String,
    /// 文件总字节数。
    pub total: u64,
    /// 每次挂载随机生成的路径段：页面、媒体与导航白名单都必须带它，
    /// 防止同协议下其它页面/子资源拼出 `../` 之类的越权读取。
    pub token: String,
    /// 起播时是否静音（写进播放器页面，避免 build 后补脚本的加载竞态）。
    pub muted: bool,
}

impl VideoMount {
    pub(crate) fn new(path: PathBuf, ext: String, total: u64, muted: bool) -> Self {
        Self {
            path,
            ext,
            total,
            token: fresh_token(),
            muted,
        }
    }

    /// 播放器页面地址：带挂载 token，禁止直接访问根路径。
    pub(crate) fn player_url(&self) -> String {
        format!("http://fullfoldvideo.localhost/{}/player.html", self.token)
    }

    /// 播放器页面 HTML：把静音初始态直接写进页面。
    fn player_html(&self) -> String {
        PLAYER_HTML.replace("__MUTED__", if self.muted { "true" } else { "false" })
    }
}

/// 挂载 token：纳秒级时间 + 进程内自增，够随机且不引入新依赖。
fn fresh_token() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    format!("{:016x}{:08x}", nanos, n as u32)
}

/// 遮挡矩阵：只有全部「无遮挡」条件成立，才允许显示视频 WebView。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct VideoOcclusionInput {
    pub overlay_open: bool,
    pub overlay_closing: bool,
    pub is_video: bool,
    pub has_error: bool,
    pub bounds_valid: bool,
    pub settings: bool,
    pub shortcuts: bool,
    pub dialog: bool,
    pub quiet_dialog: bool,
    pub welcome: bool,
    pub context_menu: bool,
    pub popup: bool,
    pub drag: bool,
    pub notices: bool,
    /// 阅读页（文章叠层）打开时视频预览不可能同时存在，但远端触发也要遮挡。
    pub reader: bool,
}

/// 纯函数版本的「是否显示内嵌视频」：任一遮挡成立立即 false。
pub(crate) fn should_show_video_webview(input: &VideoOcclusionInput) -> bool {
    if !input.overlay_open
        || input.overlay_closing
        || !input.is_video
        || input.has_error
        || !input.bounds_valid
    {
        return false;
    }
    !(input.settings
        || input.shortcuts
        || input.dialog
        || input.quiet_dialog
        || input.welcome
        || input.context_menu
        || input.popup
        || input.drag
        || input.notices
        || input.reader)
}

/// 视频播放器页面的内联 HTML：暗底、无原生控制条、默认静音自动播放、IPC 上报。
pub(crate) const PLAYER_HTML: &str = r#"<!doctype html>
<html><head><meta charset="utf-8">
<style>
html,body{margin:0;height:100%;background:#09090b;overflow:hidden}
#v{width:100%;height:100%;object-fit:contain;background:#09090b;outline:none}
</style></head><body>
<video id="v" autoplay playsinline muted preload="auto" src="media"></video>
<script>
(function(){
  var v=document.getElementById('v');
  // 初始静音态随页面一起下发（`VideoMount::player_html` 替换占位符），
  // 不再依赖 build_as_child 之后立刻 evaluate_script，避免页面还没加载完就丢命令。
  v.muted = __MUTED__;
  function send(o){try{window.ipc.postMessage(JSON.stringify(o));}catch(e){}}
  function state(){send({type:'state',playing:!v.paused,muted:v.muted,position:v.currentTime||0,duration:isFinite(v.duration)?v.duration:0});}
  var last=0;
  function throttled(){var now=Date.now();if(now-last>150){last=now;state();}}
  v.addEventListener('loadedmetadata',function(){send({type:'ready',duration:isFinite(v.duration)?v.duration:0});state();});
  v.addEventListener('play',state);v.addEventListener('pause',state);v.addEventListener('volumechange',state);
  v.addEventListener('timeupdate',throttled);v.addEventListener('seeked',state);
  v.addEventListener('ended',state);
  v.addEventListener('error',function(){var m=(v.error&&v.error.message)||'decode';send({type:'error',message:m});});
  window.__ffCmd=function(cmd,arg){
    try{
      if(cmd==='toggle'){v.paused?v.play():v.pause();}
      else if(cmd==='play'){if(v.ended){v.currentTime=0;}v.play();}
      else if(cmd==='pause'){v.pause();}
      else if(cmd==='seek'&&typeof arg==='number'){v.currentTime=arg;}
      else if(cmd==='mute'){v.muted=!!arg;}
      state();
    }catch(e){send({type:'error',message:String(e)});}
  };
  // 点画面本身切换播放/暂停（与控制条、空格一致）。
  v.addEventListener('click',function(){window.__ffCmd('toggle');});
  var keys={Escape:'Escape',Space:'Space',ArrowLeft:'ArrowLeft',ArrowRight:'ArrowRight',KeyF:'KeyF',Delete:'Delete',Backspace:'Backspace'};
  document.addEventListener('keydown',function(e){
    // 系统长按连发不重复派发：否则空格会把播放/暂停打成高频抖动。
    if(e.repeat)return;
    // 有 Ctrl/Meta/Alt 时不抢键（否则 Ctrl+F 会被当成静音），只单独转发设置/速查卡。
    if((e.ctrlKey||e.metaKey)&&(e.code==='Comma'||e.key===',')){send({type:'key',key:'Settings'});e.preventDefault();return;}
    if(!e.ctrlKey&&!e.metaKey&&!e.altKey&&e.key==='?'){send({type:'key',key:'Shortcuts'});e.preventDefault();return;}
    if(e.ctrlKey||e.metaKey||e.altKey){return;}
    if(keys[e.code]){send({type:'key',key:keys[e.code]});e.preventDefault();}
  },{capture:true});
  // Space 的 keyup 必须转发：快看长按松手要靠它收口，不能把事件留在 WebView 里。
  document.addEventListener('keyup',function(e){
    if(!e.ctrlKey&&!e.metaKey&&!e.altKey&&e.code==='Space'){
      send({type:'key',key:'SpaceUp'});e.preventDefault();
    }
  },{capture:true});
  document.addEventListener('contextmenu',function(e){e.preventDefault();});
})();
</script></body></html>
"#;

/// 解析 HTTP `Range: bytes=start-end`，返回含端点的 `(start, end)`。
///
/// 支持 `bytes=start-end` / `bytes=start-` / `bytes=-suffix`；越界会夹到文件末尾，
/// 起点超出文件或格式非法返回 `None`（调用方回 416）。
pub(crate) fn parse_range(header: Option<&str>, total: u64) -> Option<(u64, u64)> {
    if total == 0 {
        return None;
    }
    let last = total - 1;
    let Some(value) = header else {
        // 没有 Range：整段（小文件）或从 0 开始的一段。
        return Some((0, last.min(CHUNK_BYTES - 1)));
    };
    let value = value.trim();
    let list = value.strip_prefix("bytes=")?;
    let first = list.split(',').next()?.trim();
    let (start_raw, end_raw) = first.split_once('-')?;
    let start_raw = start_raw.trim();
    let end_raw = end_raw.trim();
    if start_raw.is_empty() {
        // suffix：最后 N 字节。
        let suffix: u64 = end_raw.parse().ok()?;
        if suffix == 0 {
            return None;
        }
        let start = total.saturating_sub(suffix);
        return Some((start, last));
    }
    let start: u64 = start_raw.parse().ok()?;
    if start > last {
        return None;
    }
    let end = if end_raw.is_empty() {
        last
    } else {
        end_raw.parse::<u64>().ok()?.min(last)
    };
    if end < start {
        return None;
    }
    Some((start, end))
}

/// 把请求区间裁成单次 ≤ 2 MiB 的响应块。
pub(crate) fn chunk_range(start: u64, end: u64) -> (u64, u64) {
    let capped = end.min(start.saturating_add(CHUNK_BYTES - 1));
    (start, capped)
}

/// 视频 MIME：按扩展名。
pub(crate) fn mime_for_ext(ext: &str) -> &'static str {
    match ext {
        "mov" => "video/quicktime",
        "m4v" => "video/x-m4v",
        _ => "video/mp4",
    }
}

/// 播放器事件（WebView → GPUI）。
#[derive(Debug, Clone)]
pub(crate) enum VideoEvent {
    Ready { duration: f64 },
    State {
        playing: bool,
        muted: bool,
        position: f64,
        duration: f64,
    },
    Key(String),
    Error(String),
}

/// 解析页面通过 IPC 上报的一条 JSON。
pub(crate) fn parse_event(message: &str) -> Option<VideoEvent> {
    let value: serde_json::Value = serde_json::from_str(message).ok()?;
    let kind = value.get("type")?.as_str()?;
    match kind {
        "ready" => Some(VideoEvent::Ready {
            duration: value.get("duration").and_then(|v| v.as_f64()).unwrap_or(0.0),
        }),
        "state" => Some(VideoEvent::State {
            playing: value.get("playing").and_then(|v| v.as_bool()).unwrap_or(false),
            muted: value.get("muted").and_then(|v| v.as_bool()).unwrap_or(true),
            position: value.get("position").and_then(|v| v.as_f64()).unwrap_or(0.0),
            duration: value.get("duration").and_then(|v| v.as_f64()).unwrap_or(0.0),
        }),
        "key" => Some(VideoEvent::Key(value.get("key")?.as_str()?.to_string())),
        "error" => Some(VideoEvent::Error(
            value
                .get("message")
                .and_then(|v| v.as_str())
                .unwrap_or("decode")
                .to_string(),
        )),
        _ => None,
    }
}

/// 请求创建 WebView 的任务（Windows）。
#[derive(Clone)]
pub(crate) struct CreateJob {
    pub generation: u64,
    pub mount: Arc<VideoMount>,
    pub rect: (f64, f64, f64, f64),
    pub scale: f32,
    pub events: async_channel::Sender<(u64, VideoEvent)>,
}

/// 宿主要求本帧执行的动作。
#[derive(Default)]
pub(crate) struct VideoActions {
    pub create: Option<CreateJob>,
    pub request_next_frame: bool,
}

/// 逻辑坐标 → wry Rect；Windows 用物理像素，macOS 用逻辑点。
/// Linux 不装 webkit2gtk、也不链接 wry，相关函数整体不参与编译。
#[cfg(any(target_os = "windows", target_os = "macos"))]
#[allow(dead_code)]
pub(crate) fn wry_rect(origin: (f64, f64), size: (f64, f64), scale: f32) -> wry::Rect {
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

/// 协议应答：`player.html` 或分段媒体流。
#[cfg(any(target_os = "windows", target_os = "macos"))]
#[allow(dead_code)]
pub(crate) fn respond(
    mount: &VideoMount,
    request: wry::http::Request<Vec<u8>>,
) -> wry::http::Response<std::borrow::Cow<'static, [u8]>> {
    use std::borrow::Cow;
    use std::io::{Read, Seek, SeekFrom};

    let uri = request.uri().to_string();
    trace(format!("req {uri}"));
    let Some(path) = request_path(&uri) else {
        return plain(404, "not found");
    };
    let Some(rel) = path.strip_prefix(&format!("{}/", mount.token)) else {
        return plain(404, "not found");
    };
    let player = rel == "player.html";
    let media = rel == "media" || rel.starts_with("media.");
    if player {
        return wry::http::Response::builder()
            .status(200)
            .header("Content-Type", "text/html; charset=utf-8")
            .header("Cache-Control", "no-store")
            .body(Cow::Owned(mount.player_html().into_bytes()))
            .unwrap();
    }
    if !media {
        return plain(404, "not found");
    }
    let range_header = request
        .headers()
        .get("range")
        .and_then(|v| v.to_str().ok());
    let Some((start, end)) = parse_range(range_header, mount.total) else {
        // 416 必须带上总长度，Chromium 据此判断是可 seek 的容器。
        return wry::http::Response::builder()
            .status(416)
            .header("Content-Type", "text/plain; charset=utf-8")
            .header("Content-Range", format!("bytes */{}", mount.total))
            .body(Cow::Borrowed(&b"range not satisfiable"[..]))
            .unwrap();
    };
    let (start, end) = chunk_range(start, end);
    let len = end - start + 1;
    let last = mount.total.saturating_sub(1);
    trace(format!(
        "media range={range_header:?} -> {start}-{end} len={len} total={}",
        mount.total
    ));
    let Ok(mut file) = std::fs::File::open(&mount.path) else {
        return plain(404, "not found");
    };
    if file.seek(SeekFrom::Start(start)).is_err() {
        return plain(500, "seek failed");
    }
    let mut body = vec![0u8; len as usize];
    if file.read_exact(&mut body).is_err() {
        return plain(500, "read failed");
    }
    // 无 Range 但只返回了一段（大文件）时也必须回 206 + Content-Range，
    // 不能拿截断的 body 冒充 200 全量。
    let status = if range_header.is_some() || end < last { 206 } else { 200 };
    let content_range = format!("bytes {start}-{end}/{}", mount.total);
    let mut builder = wry::http::Response::builder()
        .status(status)
        .header("Content-Type", mime_for_ext(&mount.ext))
        .header("Accept-Ranges", "bytes")
        .header("Content-Length", len.to_string())
        .header("Cache-Control", "no-store");
    if status == 206 {
        builder = builder.header("Content-Range", content_range);
    }
    builder.body(Cow::Owned(body)).unwrap()
}

/// 严格解析自定义协议地址：只认本协议的两个等价 host，其余（含 `..`）一律拒绝。
#[cfg(any(target_os = "windows", target_os = "macos"))]
fn request_path(uri: &str) -> Option<&str> {
    let uri = uri.split(['?', '#']).next().unwrap_or(uri);
    let (scheme, rest) = uri.split_once("://")?;
    let (host, path) = rest.split_once('/')?;
    let host_ok = match scheme {
        "http" | "https" => host == "fullfoldvideo.localhost",
        "fullfoldvideo" => host == "localhost",
        _ => false,
    };
    host_ok.then_some(path)
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn plain(status: u16, message: &'static str) -> wry::http::Response<std::borrow::Cow<'static, [u8]>> {
    use std::borrow::Cow;
    wry::http::Response::builder()
        .status(status)
        .header("Content-Type", "text/plain; charset=utf-8")
        .body(Cow::Borrowed(message.as_bytes()))
        .unwrap()
}

/// 可选诊断日志（`FULLFOLD_WEBVIEW_LOG`）。
pub(crate) fn trace(message: impl AsRef<str>) {
    if std::env::var_os("FULLFOLD_WEBVIEW_LOG").is_none() {
        return;
    }
    use std::io::Write;
    let path = std::env::temp_dir().join("fullfold_video_webview.log");
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(file, "{}", message.as_ref());
    }
}

/// 视频 WebView 数据目录：必须可写（与网页快照的 `webview2` 隔离）。
///
/// 目录名跟随身份：正式版 `fullfold`、开发版 `fullfold-dev`。
#[cfg(any(target_os = "windows", target_os = "macos"))]
#[allow(dead_code)]
pub(crate) fn user_data_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
    #[cfg(target_os = "macos")]
    let base = std::env::var_os("HOME")
        .map(|home| PathBuf::from(home).join("Library").join("Application Support"))?;
    #[cfg(target_os = "windows")]
    let name = "webview2-video";
    #[cfg(target_os = "macos")]
    let name = "webview-video";
    let dir = base
        .join(crate::edition::current().app_dir())
        .join(name);
    std::fs::create_dir_all(&dir).ok()?;
    let probe = dir.join(".writable-probe");
    std::fs::write(&probe, b"ok").ok()?;
    let _ = std::fs::remove_file(&probe);
    Some(dir)
}

#[cfg(target_os = "windows")]
mod platform {
    use super::CreateJob;
    use std::sync::Arc;

    pub(crate) struct Live {
        pub webview: wry::WebView,
        _context: wry::WebContext,
    }

    pub(crate) fn create(
        raw: raw_window_handle::RawWindowHandle,
        job: &CreateJob,
    ) -> Result<Live, String> {
        use wry::NewWindowResponse;

        let Some(data_dir) = super::user_data_dir() else {
            return Err("WebView2 数据目录不可写".to_string());
        };
        let mut context = wry::WebContext::new(Some(data_dir));
        let mount = job.mount.clone();
        let events = job.events.clone();
        let generation = job.generation;
        // 只允许本挂载的播放器页：前缀带 token 和尾斜杠，`fullfoldvideo.localhost.evil.com` 绕不过去。
        let allowed = [
            format!("http://fullfoldvideo.localhost/{}/", mount.token),
            format!("fullfoldvideo://localhost/{}/", mount.token),
        ];
        let nav = move |url: String| allowed.iter().any(|prefix| url.starts_with(prefix));
        let new_window = |_url: String, _features: wry::NewWindowFeatures| NewWindowResponse::Deny;

        let html_events = events.clone();
        let builder = wry::WebViewBuilder::new_with_web_context(&mut context)
            // 播放器页面走自定义协议（与媒体同源，相对路径 `media` 可直接解析）。
            .with_url(mount.player_url())
            .with_bounds(super::wry_rect(
                (job.rect.0, job.rect.1),
                (job.rect.2, job.rect.3),
                job.scale,
            ))
            .with_visible(false)
            .with_background_color((9, 9, 11, 255))
            .with_custom_protocol(
                super::CUSTOM_PROTOCOL.to_string(),
                move |_id, request| super::respond(&mount, request),
            )
            .with_navigation_handler(nav)
            .with_new_window_req_handler(new_window)
            .with_ipc_handler(move |message| {
                super::trace(format!("ipc {}", message.body()));
                if let Some(event) = super::parse_event(message.body()) {
                    // 带上代际：切视频后旧页面晚到的事件由宿主丢弃。
                    let _ = html_events.try_send((generation, event));
                }
            });

        // SAFETY: raw 来自当前存活的 GPUI 窗口，build_as_child 同步返回。
        let window = unsafe { raw_window_handle::WindowHandle::borrow_raw(raw) };
        let webview = builder
            .build_as_child(&window)
            .map_err(|err| format!("创建内嵌视频播放器失败：{err}"))?;
        let _ = Arc::strong_count(&job.mount);
        Ok(Live {
            webview,
            _context: context,
        })
    }

    pub(crate) fn set_visible(live: &Live, visible: bool) {
        let _ = live.webview.set_visible(visible);
    }

    pub(crate) fn focus(live: &Live) {
        let _ = live.webview.focus();
    }

    pub(crate) fn set_bounds(live: &Live, rect: (f64, f64, f64, f64), scale: f32) {
        let _ = live
            .webview
            .set_bounds(super::wry_rect((rect.0, rect.1), (rect.2, rect.3), scale));
    }

    pub(crate) fn eval(live: &Live, script: &str) {
        let _ = live.webview.evaluate_script(script);
    }
}

#[cfg(not(target_os = "windows"))]
mod platform {
    /// 非 Windows 平台不创建 WebView；保留同名 API 让宿主状态机两端共用一份代码。
    pub(crate) struct Live;

    pub(crate) fn set_visible(_live: &Live, _visible: bool) {}
    pub(crate) fn focus(_live: &Live) {}
    pub(crate) fn set_bounds(_live: &Live, _rect: (f64, f64, f64, f64), _scale: f32) {}
    pub(crate) fn eval(_live: &Live, _script: &str) {}
}

/// 本帧请求：要不要显示、在哪、播放哪种视频。
#[derive(Clone)]
pub(crate) struct HostRequest {
    pub mount: Arc<VideoMount>,
    pub rect: (f64, f64, f64, f64),
    pub scale: f32,
    pub show: bool,
    /// 当前是否在播：被遮挡时记住，解除遮挡后只恢复原本在播的视频。
    pub playing: bool,
}

/// Windows 下是真实 WebView2；其他平台是空类型（预览走各自的原生方案）。
pub(crate) type Live = platform::Live;

/// 在 GPUI 借用之外创建内嵌视频 WebView（Windows 必须这样调用）。
#[cfg(target_os = "windows")]
pub(crate) fn create(
    raw: raw_window_handle::RawWindowHandle,
    job: &CreateJob,
) -> Result<Live, String> {
    platform::create(raw, job)
}

/// 其他平台不使用 WebView 播放（macOS 走 AVPlayer）。
#[cfg(not(target_os = "windows"))]
pub(crate) fn create(_raw: (), _job: &CreateJob) -> Result<Live, String> {
    Err("当前平台未启用内嵌视频播放".to_string())
}

/// 宿主状态：懒创建、代际裁决、遮挡隐藏与空闲回收。
pub(crate) struct VideoHost {
    live: Option<platform::Live>,
    generation: u64,
    creating: bool,
    visible: bool,
    applied_rect: (f64, f64, f64, f64),
    applied_scale: f32,
    /// 尺寸/缩放刚变过：主循环据此再排一帧，避免子窗口停在上一个尺寸。
    geometry_dirty: bool,
    idle_since: Option<Instant>,
    error: Option<String>,
    /// 30 秒回收的唤醒是否已安排（避免重复起任务）。
    reap_wakeup_sent: bool,
    /// 被遮挡前是否在播（遮挡解除后据此决定续播还是保持暂停）。
    resume_on_show: bool,
}

impl Default for VideoHost {
    /// 与 `destroy()` 结束态一致：刚建好的宿主默认可续播（还没被遮挡过）。
    fn default() -> Self {
        Self {
            live: None,
            generation: 0,
            creating: false,
            visible: false,
            applied_rect: (0.0, 0.0, 0.0, 0.0),
            applied_scale: 0.0,
            geometry_dirty: false,
            idle_since: None,
            error: None,
            reap_wakeup_sent: false,
            resume_on_show: true,
        }
    }
}

impl VideoHost {
    /// 安装一次成功创建；代际不一致的晚到结果直接丢弃（子 WebView 随 drop 销毁）。
    pub(crate) fn install(&mut self, generation: u64, live: platform::Live) {
        if generation != self.generation {
            return;
        }
        self.creating = false;
        self.live = Some(live);
        self.error = None;
    }

    pub(crate) fn fail(&mut self, generation: u64, message: String) {
        if generation != self.generation {
            return;
        }
        self.creating = false;
        self.error = Some(message);
    }

    /// 立即销毁并清空错误（关闭预览 / 退出）。
    pub(crate) fn destroy(&mut self) {
        self.generation += 1;
        self.live = None;
        self.creating = false;
        self.visible = false;
        self.applied_rect = (0.0, 0.0, 0.0, 0.0);
        self.applied_scale = 0.0;
        self.geometry_dirty = false;
        self.resume_on_show = true;
        self.idle_since = None;
        self.error = None;
    }

    /// 本帧几何是否变化（消费一次）：变化后主循环要再排一帧。
    pub(crate) fn take_geometry_dirty(&mut self) -> bool {
        std::mem::take(&mut self.geometry_dirty)
    }

    /// 当前代际：IPC 事件带上它，切视频后旧页面的事件直接丢弃。
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// 晚到的创建结果是否仍属于当前代际。
    pub(crate) fn create_is_current(&self, generation: u64) -> bool {
        self.creating && self.generation == generation
    }

    /// 隐藏后是否还需要一次唤醒去做 30 秒回收（只返回一次 true）。
    pub(crate) fn take_idle_wakeup(&mut self) -> bool {
        if self.live.is_some() && !self.visible && self.idle_since.is_some() && !self.reap_wakeup_sent {
            self.reap_wakeup_sent = true;
            return true;
        }
        false
    }

    /// 计时唤醒后调用：到点就销毁。
    pub(crate) fn reap_if_idle(&mut self, now: Instant) {
        self.reap_wakeup_sent = false;
        if let Some(since) = self.idle_since {
            if now.duration_since(since) >= IDLE_REAP_AFTER {
                self.destroy();
            }
        }
    }

    /// 纯状态同步：visible/rect/暂停/回收，返回需要执行的动作。
    pub(crate) fn sync(
        &mut self,
        request: Option<HostRequest>,
        events: async_channel::Sender<(u64, VideoEvent)>,
        now: Instant,
    ) -> VideoActions {
        let mut actions = VideoActions::default();
        match request {
            Some(req) => {
                let width = req.rect.2.max(1.0);
                let height = req.rect.3.max(1.0);
                let bounds_valid = width > 24.0 && height > 24.0;
                if req.show
                    && bounds_valid
                    && self.live.is_none()
                    && !self.creating
                    && self.error.is_none()
                {
                    self.generation += 1;
                    let job = CreateJob {
                        generation: self.generation,
                        mount: req.mount.clone(),
                        rect: req.rect,
                        scale: req.scale,
                        events,
                    };
                    self.creating = true;
                    actions.create = Some(job);
                }
                if let Some(live) = &self.live {
                    if req.show && bounds_valid {
                        if self.applied_rect != req.rect || self.applied_scale != req.scale {
                            self.applied_rect = req.rect;
                            self.applied_scale = req.scale;
                            self.geometry_dirty = true;
                            platform::set_bounds(live, req.rect, req.scale);
                        }
                        if !self.visible {
                            platform::set_visible(live, true);
                            // 让画面层接住键盘：播放器页面会转发 Esc/空格/方向键/F 与 Ctrl+,、?。
                            platform::focus(live);
                            // 只恢复遮挡前在播的视频；用户主动暂停的不要被「续播」。
                            if self.resume_on_show {
                                platform::eval(live, "__ffCmd('play');");
                            }
                            self.visible = true;
                        }
                        self.idle_since = None;
                        self.reap_wakeup_sent = false;
                    } else {
                        if self.visible {
                            self.resume_on_show = req.playing;
                            platform::set_visible(live, false);
                            platform::eval(live, "__ffCmd('pause');");
                            self.visible = false;
                        }
                        self.idle_since.get_or_insert(now);
                    }
                }
            }
            None => self.destroy(),
        }
        if self.creating {
            actions.request_next_frame = true;
        }
        actions
    }

    /// 命令转发（静音/进度/播放）。
    pub(crate) fn command(&self, script: &str) {
        if let Some(live) = &self.live {
            platform::eval(live, script);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_forms_are_parsed() {
        assert_eq!(parse_range(Some("bytes=0-99"), 1000), Some((0, 99)));
        assert_eq!(parse_range(Some("bytes=500-"), 1000), Some((500, 999)));
        assert_eq!(parse_range(Some("bytes=-100"), 1000), Some((900, 999)));
        assert_eq!(parse_range(Some("bytes=900-5000"), 1000), Some((900, 999)));
        assert_eq!(parse_range(Some("bytes=0-1,5-9"), 1000), Some((0, 1)));
        assert_eq!(parse_range(Some("bytes=1000-"), 1000), None);
        assert_eq!(parse_range(Some("bytes=abc"), 1000), None);
        assert_eq!(parse_range(Some("items=0-1"), 1000), None);
        assert_eq!(parse_range(None, 0), None);
    }

    #[test]
    fn chunk_is_capped_at_two_mib() {
        let (start, end) = chunk_range(0, 10 * 1024 * 1024);
        assert_eq!((start, end), (0, CHUNK_BYTES - 1));
        let (start, end) = chunk_range(1000, 2000);
        assert_eq!((start, end), (1000, 2000));
        // 最后一块可以短一些。
        let (start, end) = chunk_range(CHUNK_BYTES, CHUNK_BYTES + 7);
        assert_eq!((start, end), (CHUNK_BYTES, CHUNK_BYTES + 7));
    }

    #[test]
    fn occlusion_matrix_hides_on_any_layer() {
        let mut input = VideoOcclusionInput {
            overlay_open: true,
            is_video: true,
            bounds_valid: true,
            ..Default::default()
        };
        assert!(should_show_video_webview(&input));
        for flag in [
            "settings",
            "shortcuts",
            "dialog",
            "quiet_dialog",
            "welcome",
            "context_menu",
            "popup",
            "drag",
            "notices",
            "reader",
        ] {
            let mut hit = input.clone();
            match flag {
                "settings" => hit.settings = true,
                "shortcuts" => hit.shortcuts = true,
                "dialog" => hit.dialog = true,
                "quiet_dialog" => hit.quiet_dialog = true,
                "welcome" => hit.welcome = true,
                "context_menu" => hit.context_menu = true,
                "popup" => hit.popup = true,
                "drag" => hit.drag = true,
                "notices" => hit.notices = true,
                "reader" => hit.reader = true,
                _ => unreachable!(),
            }
            assert!(!should_show_video_webview(&hit), "{flag} 应遮挡视频");
        }
        input.overlay_closing = true;
        assert!(!should_show_video_webview(&input));
        input.overlay_closing = false;
        input.has_error = true;
        assert!(!should_show_video_webview(&input));
        input.has_error = false;
        input.bounds_valid = false;
        assert!(!should_show_video_webview(&input));
    }

    #[test]
    fn ipc_events_are_parsed() {
        assert!(matches!(
            parse_event(r#"{"type":"ready","duration":12.5}"#),
            Some(VideoEvent::Ready { duration }) if (duration - 12.5).abs() < 0.01
        ));
        assert!(matches!(
            parse_event(r#"{"type":"state","playing":true,"muted":true,"position":3.5,"duration":10.0}"#),
            Some(VideoEvent::State { playing: true, muted: true, position, duration }) if (position - 3.5).abs() < 0.01 && (duration - 10.0).abs() < 0.01
        ));
        assert!(matches!(
            parse_event(r#"{"type":"key","key":"Space"}"#),
            Some(VideoEvent::Key(key)) if key == "Space"
        ));
        assert!(matches!(
            parse_event(r#"{"type":"error","message":"bad"}"#),
            Some(VideoEvent::Error(message)) if message == "bad"
        ));
        assert!(parse_event("not json").is_none());
        assert!(parse_event(r#"{"type":"other"}"#).is_none());
    }

#[cfg(any(target_os = "windows", target_os = "macos"))]
    fn mount_with(bytes: &[u8], ext: &str) -> (tempfile::TempDir, VideoMount) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(format!("clip.{ext}"));
        std::fs::write(&path, bytes).unwrap();
        (
            dir,
            VideoMount::new(path, ext.to_string(), bytes.len() as u64, true),
        )
    }

#[cfg(any(target_os = "windows", target_os = "macos"))]
    fn token_uri(mount: &VideoMount, rel: &str) -> String {
        format!("fullfoldvideo://localhost/{}/{rel}", mount.token)
    }

#[cfg(any(target_os = "windows", target_os = "macos"))]
    fn get(uri: &str, range: Option<&str>) -> wry::http::Request<Vec<u8>> {
        let mut builder = wry::http::Request::builder().uri(uri);
        if let Some(range) = range {
            builder = builder.header("range", range);
        }
        builder.body(Vec::new()).unwrap()
    }

#[cfg(any(target_os = "windows", target_os = "macos"))]
    #[test]
    fn player_page_is_served_over_custom_protocol() {
        let (_dir, mount) = mount_with(&[0u8; 16], "mp4");
        for uri in [
            token_uri(&mount, "player.html"),
            format!("http://fullfoldvideo.localhost/{}/player.html", mount.token),
        ] {
            let response = respond(&mount, get(&uri, None));
            assert_eq!(response.status(), 200, "{uri}");
            assert!(response
                .headers()
                .get("content-type")
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("text/html"));
            let body = String::from_utf8_lossy(response.body());
            assert!(body.contains("video"));
            // 静音初始态随页面下发，不再依赖 build 后补脚本。
            assert!(body.contains("v.muted = true"));
        }
    }

#[cfg(any(target_os = "windows", target_os = "macos"))]
    #[test]
    fn small_media_honours_non_zero_range_start() {
        let bytes: Vec<u8> = (0..=255u8).cycle().take(3000).collect();
        let (_dir, mount) = mount_with(&bytes, "mp4");
        let response = respond(
            &mount,
            get(&token_uri(&mount, "media"), Some("bytes=1000-1999")),
        );
        assert_eq!(response.status(), 206);
        assert_eq!(
            response.headers().get("content-range").unwrap(),
            "bytes 1000-1999/3000"
        );
        assert_eq!(response.body().as_ref(), &bytes[1000..2000]);
    }

#[cfg(any(target_os = "windows", target_os = "macos"))]
    #[test]
    fn large_media_is_truncated_with_honest_206() {
        let bytes = vec![7u8; (CHUNK_BYTES + 10) as usize];
        let (_dir, mount) = mount_with(&bytes, "mp4");
        // 开放式 Range：只回 2 MiB，但必须声明 206 + Content-Range，不能冒充 200 全量。
        let response = respond(&mount, get(&token_uri(&mount, "media"), Some("bytes=0-")));
        assert_eq!(response.status(), 206);
        assert_eq!(
            response.headers().get("content-range").unwrap().to_str().unwrap(),
            format!("bytes 0-{}/{}", CHUNK_BYTES - 1, mount.total)
        );
        // 完全没有 Range 的大文件同样只回第一段，并带 206。
        let response = respond(&mount, get(&token_uri(&mount, "media"), None));
        assert_eq!(response.status(), 206);
        assert_eq!(response.body().as_ref().len() as u64, CHUNK_BYTES);
    }

#[cfg(any(target_os = "windows", target_os = "macos"))]
    #[test]
    fn unsatisfiable_range_reports_total() {
        let (_dir, mount) = mount_with(&[0u8; 8], "mp4");
        let response = respond(
            &mount,
            get(&token_uri(&mount, "media"), Some("bytes=99-100")),
        );
        assert_eq!(response.status(), 416);
        assert_eq!(
            response.headers().get("content-range").unwrap(),
            "bytes */8"
        );
    }

#[cfg(any(target_os = "windows", target_os = "macos"))]
    #[test]
    fn foreign_hosts_and_missing_token_are_rejected() {
        let (_dir, mount) = mount_with(&[0u8; 8], "mp4");
        for uri in [
            "fullfoldvideo://localhost/player.html".to_string(),
            "fullfoldvideo://localhost/../secret".to_string(),
            "http://fullfoldvideo.localhost.evil.com/player.html".to_string(),
            "http://evil.com/player.html".to_string(),
            token_uri(&mount, "favicon.ico"),
            token_uri(&mount, "../player.html"),
        ] {
            assert_eq!(respond(&mount, get(&uri, None)).status(), 404, "{uri}");
        }
        // 严格前缀：别的 token 也不行。
        let other = mount.token.clone() + "0";
        assert_eq!(
            respond(
                &mount,
                get(&format!("fullfoldvideo://localhost/{other}/player.html"), None)
            )
            .status(),
            404
        );
    }

    #[test]
    fn fresh_host_resumes_like_destroyed_one() {
        // 新建与 destroy 后应一致：还没被遮挡过，解除遮挡时按原本在播续播。
        let fresh = VideoHost::default();
        let mut destroyed = VideoHost::default();
        destroyed.destroy();
        assert_eq!(fresh.resume_on_show, destroyed.resume_on_show);
        assert!(fresh.resume_on_show);
    }

    #[test]
    fn mime_and_player_html_are_ready() {
        assert_eq!(mime_for_ext("mov"), "video/quicktime");
        assert_eq!(mime_for_ext("m4v"), "video/x-m4v");
        assert_eq!(mime_for_ext("mp4"), "video/mp4");
        assert!(PLAYER_HTML.contains("autoplay"));
        assert!(PLAYER_HTML.contains("playsinline"));
        assert!(PLAYER_HTML.contains("__ffCmd"));
        assert!(PLAYER_HTML.contains("Escape"));
        // 长按空格连发不重复派发，keyup 必须回传 SpaceUp 给 GPUI 收口。
        assert!(PLAYER_HTML.contains("e.repeat"));
        assert!(PLAYER_HTML.contains("SpaceUp"));
    }
}
