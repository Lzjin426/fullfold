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
/// 自定义协议下 `player.html` 的固定地址（wry 会把协议映射成 `http://<scheme>.localhost/`）。
pub(crate) const PLAYER_URL: &str = "http://fullfoldvideo.localhost/player.html";

/// 一张正在播放的视频：本地文件与扩展名。
#[derive(Debug, Clone)]
pub(crate) struct VideoMount {
    pub path: PathBuf,
    /// 小写、不带点，限 mp4 / mov / m4v。
    pub ext: String,
    /// 文件总字节数。
    pub total: u64,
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
        || input.notices)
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
  var keys={Escape:'Escape',Space:'Space',ArrowLeft:'ArrowLeft',ArrowRight:'ArrowRight',KeyF:'KeyF',Delete:'Delete',Backspace:'Backspace'};
  document.addEventListener('keydown',function(e){
    if(keys[e.code]){send({type:'key',key:keys[e.code]});e.preventDefault();}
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
    pub muted: bool,
    pub events: async_channel::Sender<VideoEvent>,
}

/// 宿主要求本帧执行的动作。
#[derive(Default)]
pub(crate) struct VideoActions {
    pub create: Option<CreateJob>,
    pub request_next_frame: bool,
}

/// 逻辑坐标 → wry Rect；Windows 用物理像素，macOS 用逻辑点。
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
#[allow(dead_code)]
pub(crate) fn respond(
    mount: &VideoMount,
    request: wry::http::Request<Vec<u8>>,
) -> wry::http::Response<std::borrow::Cow<'static, [u8]>> {
    use std::borrow::Cow;
    use std::io::{Read, Seek, SeekFrom};

    let uri = request.uri().to_string();
    trace(format!("req {uri}"));
    let path = uri
        .split('?')
        .next()
        .unwrap_or(&uri)
        .trim_start_matches("http://fullfoldvideo.localhost")
        .trim_start_matches("https://fullfoldvideo.localhost")
        // wry 在 Windows 上把自定义协议请求还原成 `fullfoldvideo://localhost/...`。
        .trim_start_matches("fullfoldvideo://localhost")
        .to_string();
    if path.ends_with("player.html") {
        return wry::http::Response::builder()
            .status(200)
            .header("Content-Type", "text/html; charset=utf-8")
            .header("Cache-Control", "no-store")
            .body(Cow::Borrowed(PLAYER_HTML.as_bytes()))
            .unwrap();
    }
    if path != "/media" && !path.starts_with("/media.") {
        return plain(404, "not found");
    }
    let range_header = request
        .headers()
        .get("range")
        .and_then(|v| v.to_str().ok());
    let Some((start, end)) = parse_range(range_header, mount.total) else {
        return plain(416, "range not satisfiable");
    };
    // 小文件（≤ 2 MiB）一次给全：Chromium 的 mp4 解析器对「开放式 Range 只回一小段」
    // 容易判成格式错误，短视频整段返回最稳。
    let (start, end) = if mount.total <= CHUNK_BYTES {
        (0, mount.total - 1)
    } else {
        chunk_range(start, end)
    };
    let len = end - start + 1;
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
    let status = if range_header.is_some() { 206 } else { 200 };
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
    let dir = base.join("fullfold").join(name);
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
        let muted = job.muted;
        // 只允许播放器自己的页面：其余一律拦下（页面里没有外链，但保持与快照一致的口径）。
        let nav = |url: String| {
            url.starts_with("http://fullfoldvideo.localhost")
                || url.starts_with("fullfoldvideo://")
                || url.starts_with("about:")
                || url.starts_with("data:")
        };
        let new_window = |_url: String, _features: wry::NewWindowFeatures| NewWindowResponse::Deny;

        let html_events = events.clone();
        let builder = wry::WebViewBuilder::new_with_web_context(&mut context)
            // 播放器页面走自定义协议（与媒体同源，相对路径 `media` 可直接解析）。
            .with_url(format!("{}?v=3", super::PLAYER_URL))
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
                if let Some(event) = super::parse_event(message.body()) {
                    let _ = html_events.try_send(event);
                }
            });

        // SAFETY: raw 来自当前存活的 GPUI 窗口，build_as_child 同步返回。
        let window = unsafe { raw_window_handle::WindowHandle::borrow_raw(raw) };
        let webview = builder
            .build_as_child(&window)
            .map_err(|err| format!("创建内嵌视频播放器失败：{err}"))?;
        // 立即写入默认静音，再起播。
        let _ = webview.evaluate_script(&format!(
            "__ffCmd('mute',{});__ffCmd('play');",
            if muted { "true" } else { "false" }
        ));
        let _ = Arc::strong_count(&job.mount);
        Ok(Live {
            webview,
            _context: context,
        })
    }

    pub(crate) fn set_visible(live: &Live, visible: bool) {
        let _ = live.webview.set_visible(visible);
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
    pub(crate) struct Live;
}

/// 本帧请求：要不要显示、在哪、播放哪种视频。
#[derive(Clone)]
pub(crate) struct HostRequest {
    pub mount: Arc<VideoMount>,
    pub rect: (f64, f64, f64, f64),
    pub scale: f32,
    pub muted: bool,
    pub show: bool,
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
#[derive(Default)]
pub(crate) struct VideoHost {
    live: Option<platform::Live>,
    generation: u64,
    creating: bool,
    visible: bool,
    applied_rect: (f64, f64, f64, f64),
    idle_since: Option<Instant>,
    error: Option<String>,
    /// 30 秒回收的唤醒是否已安排（避免重复起任务）。
    reap_wakeup_sent: bool,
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
        self.idle_since = None;
        self.error = None;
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
        events: async_channel::Sender<VideoEvent>,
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
                        muted: req.muted,
                        events,
                    };
                    self.creating = true;
                    actions.create = Some(job);
                }
                if let Some(live) = &self.live {
                    if req.show && bounds_valid {
                        if self.applied_rect != req.rect {
                            self.applied_rect = req.rect;
                            platform::set_bounds(live, req.rect, req.scale);
                        }
                        if !self.visible {
                            platform::set_visible(live, true);
                            platform::eval(live, "__ffCmd('play');");
                            self.visible = true;
                        }
                        self.idle_since = None;
                        self.reap_wakeup_sent = false;
                    } else {
                        if self.visible {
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

    fn mount_with(bytes: &[u8], ext: &str) -> (tempfile::TempDir, VideoMount) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(format!("clip.{ext}"));
        std::fs::write(&path, bytes).unwrap();
        (
            dir,
            VideoMount {
                path,
                ext: ext.to_string(),
                total: bytes.len() as u64,
            },
        )
    }

    fn get(uri: &str, range: Option<&str>) -> wry::http::Request<Vec<u8>> {
        let mut builder = wry::http::Request::builder().uri(uri);
        if let Some(range) = range {
            builder = builder.header("range", range);
        }
        builder.body(Vec::new()).unwrap()
    }

    #[test]
    fn player_page_is_served_over_custom_protocol() {
        let (_dir, mount) = mount_with(&[0u8; 16], "mp4");
        for uri in [
            "fullfoldvideo://localhost/player.html?v=3",
            "http://fullfoldvideo.localhost/player.html",
        ] {
            let response = respond(&mount, get(uri, None));
            assert_eq!(response.status(), 200, "{uri}");
            assert!(response
                .headers()
                .get("content-type")
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("text/html"));
            assert!(String::from_utf8_lossy(response.body()).contains("video"));
        }
    }

    #[test]
    fn small_media_is_returned_in_one_range_response() {
        // 短视频整段返回：Chromium 对「开放式 Range 只回一小段」会判格式错误。
        let bytes: Vec<u8> = (0..=255u8).cycle().take(3000).collect();
        let (dir, mount) = mount_with(&bytes, "mp4");
        let response = respond(&mount, get("fullfoldvideo://localhost/media", Some("bytes=0-")));
        assert_eq!(response.status(), 206);
        assert_eq!(
            response.headers().get("content-range").unwrap(),
            "bytes 0-2999/3000"
        );
        assert_eq!(response.body().as_ref(), bytes.as_slice());
        let _ = dir;
    }

    #[test]
    fn unsupported_paths_are_rejected() {
        let (_dir, mount) = mount_with(&[0u8; 8], "mp4");
        assert_eq!(
            respond(&mount, get("fullfoldvideo://localhost/../secret", None)).status(),
            404
        );
        assert_eq!(
            respond(&mount, get("fullfoldvideo://localhost/favicon.ico", None)).status(),
            404
        );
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
    }
}
