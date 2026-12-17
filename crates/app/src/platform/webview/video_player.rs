//! 原生 HTML5 本地视频播放页模板与 IPC 解析器。
//!
//! 播放控制条完全使用系统原生 `<video controls>`（进度拖拽/悬停表现随系统）；
//! 页面只保留续播与进度回报、音量/静音/倍速跨会话记忆、右键菜单回传与宿主快捷键命令桥。

use super::protocol::{VideoPage, url_path_encode, video_query};
use super::remote_media::REMOTE_MEDIA_PATH;

/// 遮挡冻结 / 卸载时下发给内嵌播放器的暂停脚本：先走页面命令保存进度，再直接暂停 `<video>`。
#[doc(hidden)]
pub fn pause_video_js() -> &'static str {
    "try{if(window.__ffVideoCmd){window.__ffVideoCmd('pause');}}catch(e){}var video=document.querySelector('video');if(video){video.pause();}"
}

/// 播放页初始化参数（由宿主从持久化 `AppSettings` 注入）。
#[derive(Clone, Debug, PartialEq, Eq)]
#[doc(hidden)]
pub struct VideoPlayerOptions {
    /// 0..=100
    pub volume: u8,
    pub muted: bool,
    /// 50 / 75 / 100 / 125 / 150 / 200（0.5x..2.0x，75 兼容旧设置）
    pub playback_rate_x100: u16,
}

impl Default for VideoPlayerOptions {
    fn default() -> Self {
        Self {
            volume: 75,
            muted: false,
            playback_rate_x100: 100,
        }
    }
}

/// 视频播放页发往宿主的全部 IPC 事件。
#[derive(Clone, Debug, PartialEq)]
#[doc(hidden)]
pub enum VideoIpcEvent {
    Progress {
        video_id: String,
        sec: f64,
    },
    Meta {
        video_id: String,
        width: u32,
        height: u32,
        duration_ms: u64,
    },
    Prefs {
        volume: u8,
        muted: bool,
        rate_x100: u16,
    },
    ToggleLightbox {
        video_id: String,
        sec: f64,
    },
    CloseLightbox {
        video_id: String,
        sec: f64,
    },
    ContextMenu {
        video_id: String,
        x: f32,
        y: f32,
    },
    /// 在线播放页加载失败（仅远程来源发送；本地播放保持原行为）。
    Error {
        video_id: String,
        code: u8,
    },
    /// 播放/暂停状态变化（用于在线转本地时保留暂停态）。
    PlaybackState {
        video_id: String,
        paused: bool,
    },
}

fn valid_sec(v: &serde_json::Value) -> Option<f64> {
    let sec = v.as_f64()?;
    (sec.is_finite() && sec >= 0.0).then_some(sec)
}

fn valid_vid(v: &serde_json::Value) -> Option<String> {
    let vid = v.as_str()?.trim();
    fullfold_core::valid_video_id(vid).then(|| vid.to_string())
}

/// 解析视频播放页发来的结构化 IPC JSON；非法或未知消息返回 `None`。
#[doc(hidden)]
pub fn parse_video_ipc_message(message: &str) -> Option<VideoIpcEvent> {
    let value: serde_json::Value = serde_json::from_str(message).ok()?;
    parse_video_event(&value)
}

pub(super) fn parse_mounted_video_event(
    message: &str,
    video_id: &str,
    generation: u64,
    expected_attempt: Option<u64>,
) -> Option<VideoIpcEvent> {
    let value: serde_json::Value = serde_json::from_str(message).ok()?;
    if value.get("video_id")?.as_str()? != video_id
        || value.get("generation")?.as_u64()? != generation
    {
        return None;
    }
    if let Some(expected) = expected_attempt
        && value.get("attempt").and_then(|v| v.as_u64()) != Some(expected)
    {
        return None;
    }
    parse_video_event(&value)
}

fn parse_video_event(value: &serde_json::Value) -> Option<VideoIpcEvent> {
    let kind = value.get("type")?.as_str()?;
    match kind {
        "video-progress" => Some(VideoIpcEvent::Progress {
            video_id: valid_vid(value.get("video_id")?)?,
            sec: valid_sec(value.get("sec")?)?,
        }),
        "video-meta" => {
            let video_id = valid_vid(value.get("video_id")?)?;
            let width = value.get("width")?.as_u64()?.min(16384) as u32;
            let height = value.get("height")?.as_u64()?.min(16384) as u32;
            let duration_ms = value.get("duration_ms").and_then(|v| v.as_u64()).unwrap_or(0);
            (width > 0 && height > 0).then_some(VideoIpcEvent::Meta {
                video_id,
                width,
                height,
                duration_ms,
            })
        }
        "video-prefs" => {
            let volume = value.get("volume")?.as_u64()?.min(100) as u8;
            let muted = value.get("muted")?.as_bool()?;
            let raw_rate = value.get("rate_x100")?.as_u64()?.min(400) as u16;
            let rate_x100 = fullfold_core::config::settings::normalize_video_playback_rate(raw_rate);
            Some(VideoIpcEvent::Prefs {
                volume,
                muted,
                rate_x100,
            })
        }
        "video-toggle-lightbox" => Some(VideoIpcEvent::ToggleLightbox {
            video_id: valid_vid(value.get("video_id")?)?,
            sec: value.get("sec").and_then(valid_sec).unwrap_or(0.0),
        }),
        "video-close-lightbox" => Some(VideoIpcEvent::CloseLightbox {
            video_id: valid_vid(value.get("video_id")?)?,
            sec: value.get("sec").and_then(valid_sec).unwrap_or(0.0),
        }),
        "video-contextmenu" => {
            let video_id = valid_vid(value.get("video_id")?)?;
            let x = value.get("x")?.as_f64()? as f32;
            let y = value.get("y")?.as_f64()? as f32;
            (x.is_finite() && y.is_finite()).then_some(VideoIpcEvent::ContextMenu {
                video_id,
                x,
                y,
            })
        }
        "video-error" => {
            let video_id = valid_vid(value.get("video_id")?)?;
            let code = value.get("code").and_then(|v| v.as_u64()).unwrap_or(0).min(4) as u8;
            Some(VideoIpcEvent::Error { video_id, code })
        }
        "video-state" => Some(VideoIpcEvent::PlaybackState {
            video_id: valid_vid(value.get("video_id")?)?,
            paused: value.get("paused")?.as_bool()?,
        }),
        _ => None,
    }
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

fn safe_json_string(value: &str) -> String {
    serde_json::to_string(value)
        .unwrap_or_else(|_| "\"v0\"".into())
        .replace('&', "\\u0026")
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

/// 生成使用原生 `<video controls>` 的本地视频播放页（文章原位 / 放大查看 / 图库与外部视频共用）。
///
/// 播放控制条完全交给系统原生控件（不设置 `controls=false`、不绘制自绘播放栏或遮挡层），
/// 页面只负责初始化持久化的音量/静音/倍速、续播与进度回报、右键菜单及宿主快捷键命令桥。
pub(crate) fn render_player_html(
    video: &VideoPage,
    opts: &VideoPlayerOptions,
    generation: u64,
    article: bool,
) -> String {
    let title = escape_html(&video.title);
    let is_remote = video.remote_url.is_some();
    let src = if is_remote {
        escape_html(&format!("{REMOTE_MEDIA_PATH}?{}", video_query(&video.video_id, generation)))
    } else {
        url_path_encode(&video.file)
    };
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
        if video.autoplay {
            " preload=\"auto\""
        } else {
            " preload=\"metadata\""
        }
    );
    let resume_sec = video.resume_ms.unwrap_or(0) as f64 / 1000.0;
    let vid_json = safe_json_string(&video.video_id);
    let attempt = video.attempt;
    let is_remote_js = if is_remote { "true" } else { "false" };
    let want_play = if video.autoplay { "true" } else { "false" };
    let init_vol = opts.volume.min(100);
    let init_muted = if opts.muted { "true" } else { "false" };
    let init_rate = fullfold_core::config::settings::normalize_video_playback_rate(
        opts.playback_rate_x100,
    );
    let err_text = if is_remote {
        "在线视频加载失败：可能是链接已过期、需要登录、站点受限或格式不支持。可打开原网页查看，或下载到本地。"
    } else {
        "本地视频加载失败：文件可能已被移动或删除"
    };

    format!(
        r#"<!doctype html>
<html lang="zh-CN"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>{title}</title>
<style>
*{{box-sizing:border-box;margin:0;padding:0}}
html,body{{width:100%;height:100%;background:#0e1014;overflow:hidden}}
#wrap{{position:fixed;inset:0;display:flex;align-items:center;justify-content:center;background:#0e1014}}
video{{width:100%;height:100%;max-width:100%;max-height:100%;object-fit:contain;background:#0e1014;outline:none;display:block}}
#err{{position:fixed;left:0;right:0;bottom:18px;z-index:9;text-align:center;font:12px/1.4 -apple-system,BlinkMacSystemFont,"Segoe UI","PingFang SC","Microsoft YaHei UI",sans-serif;color:#9b9b9f;display:none}}
</style></head>
<body>
<div id="wrap"><video id="v" controls playsinline{attrs}{poster} src="{src}"></video></div>
<div id="err">{err_text}</div>
<script>
(function(){{
var v=document.getElementById('v'),wrap=document.getElementById('wrap'),err=document.getElementById('err');
var vid={vid_json},attempt={attempt},isRemote={is_remote_js},resumeSec={resume_sec:.3},sought=false,lastSent=-1,lastPrefs='';
var initVol={init_vol},initRate={init_rate},spds=[50,75,100,125,150,200];
v.volume=Math.max(0,Math.min(1,initVol/100));
v.muted={init_muted};
v.playbackRate=initRate/100;
function ipc(obj){{obj.video_id=vid;obj.generation={generation};obj.attempt=attempt;try{{if(window.ipc&&window.ipc.postMessage){{window.ipc.postMessage(JSON.stringify(obj));}}}}catch(e){{}}}}
function postState(){{ipc({{type:'video-state',paused:!!v.paused}});}}
function postSec(t){{ipc({{type:'video-progress',sec:t}});}}
function progressTime(){{return v.ended?0:v.currentTime;}}
function sendProg(force){{var t=progressTime();if(!isFinite(t)||t<0)return;if(!force&&Math.abs(t-lastSent)<0.45)return;lastSent=t;postSec(t);}}
function savePrefs(){{
  var vol=Math.max(0,Math.min(100,Math.round(v.volume*100)));
  var muted=!!v.muted;
  var rate=Math.round(v.playbackRate*100);
  var key=vol+'|'+muted+'|'+rate;
  if(key===lastPrefs)return;
  lastPrefs=key;
  ipc({{type:'video-prefs',volume:vol,muted:muted,rate_x100:rate}});
}}
function applyResume(){{if(sought||!(resumeSec>0.05))return;sought=true;try{{if(!isFinite(v.duration)||resumeSec<Math.max(0,v.duration-0.5))v.currentTime=resumeSec;}}catch(e){{}}}}
function togglePlay(){{if(v.paused){{v.play().catch(function(){{}});}}else{{v.pause();}}}}
function seekBy(d){{if(!isFinite(v.duration))return;v.currentTime=Math.max(0,Math.min(v.duration,v.currentTime+d));sendProg(true);}}
function adjustVol(d){{var nv=Math.max(0,Math.min(100,Math.round(v.volume*100)+d));v.volume=nv/100;v.muted=nv===0;savePrefs();}}
function toggleMute(){{if(v.muted){{v.muted=false;if(v.volume===0)v.volume=0.5;}}else{{v.muted=true;}}savePrefs();}}
function cycleSpd(){{
  var cur=Math.round(v.playbackRate*100),ix=0,best=1e9;
  for(var i=0;i<spds.length;i++){{var diff=Math.abs(spds[i]-cur);if(diff<best){{best=diff;ix=i;}}}}
  v.playbackRate=spds[(ix+1)%spds.length]/100;
  savePrefs();
}}
window.__ffVideoCmd=function(cmd){{
  if(cmd==='toggle')togglePlay();
  else if(cmd==='pause'){{v.pause();sendProg(true);}}
  else if(cmd==='seek:-5')seekBy(-5);
  else if(cmd==='seek:+5')seekBy(5);
  else if(cmd==='vol:+5')adjustVol(5);
  else if(cmd==='vol:-5')adjustVol(-5);
  else if(cmd==='mute')toggleMute();
  else if(cmd==='speed')cycleSpd();
}};
function lightbox(type){{sendProg(true);ipc({{type:type,sec:progressTime()||0}});}}
function nativePresentation(){{return document.fullscreenElement||v.webkitDisplayingFullscreen
  ||(v.webkitPresentationMode&&v.webkitPresentationMode!=='inline');}}
if({article}){{
  wrap.addEventListener('contextmenu',function(e){{
    if(e.defaultPrevented||nativePresentation())return;
    e.preventDefault();ipc({{type:'video-contextmenu',x:e.clientX,y:e.clientY}});
  }});
  v.addEventListener('dblclick',function(e){{
    if(e.defaultPrevented||e.button!==0||nativePresentation())return;
    var r=v.getBoundingClientRect(),y=e.clientY-r.top;
    // Native shadow controls can retarget events to <video>. Leave their top
    // and bottom strips, including the macOS volume popover, to the browser.
    if(y<80||r.height-y<100)return;
    e.preventDefault();lightbox('video-toggle-lightbox');
  }});
}}
window.addEventListener('keydown',function(e){{
  if(e.defaultPrevented||e.ctrlKey||e.metaKey||e.altKey||nativePresentation())return;
  if(e.key==='m'||e.key==='M')toggleMute();
  else if({article}&&!e.repeat&&(e.key==='f'||e.key==='F'))lightbox('video-toggle-lightbox');
  else if({article}&&e.key==='Escape')lightbox('video-close-lightbox');
  else if(e.target!==v&&document.activeElement!==v){{
    if(e.key===' '){{e.preventDefault();togglePlay();}}
    else if(e.key==='ArrowLeft'){{e.preventDefault();seekBy(-5);}}
    else if(e.key==='ArrowRight'){{e.preventDefault();seekBy(5);}}
    else if(e.key==='ArrowUp'){{e.preventDefault();adjustVol(5);}}
    else if(e.key==='ArrowDown'){{e.preventDefault();adjustVol(-5);}}
  }}
}});
v.addEventListener('error',function(){{err.style.display='block';if(isRemote){{ipc({{type:'video-error',code:(v.error&&v.error.code)||0}});}}}});
v.addEventListener('loadedmetadata',function(){{
  applyResume();
  if(v.videoWidth>0&&v.videoHeight>0){{ipc({{type:'video-meta',width:v.videoWidth,height:v.videoHeight,duration_ms:isFinite(v.duration)?Math.round(v.duration*1000):0}});}}
  if({want_play})v.play().catch(function(){{}});
}},{{once:true}});
if(v.readyState>=1){{
  applyResume();
  if(v.videoWidth>0&&v.videoHeight>0){{ipc({{type:'video-meta',width:v.videoWidth,height:v.videoHeight,duration_ms:isFinite(v.duration)?Math.round(v.duration*1000):0}});}}
}}
if({want_play})v.play().catch(function(){{}});
v.addEventListener('pause',function(){{sendProg(true);postState();}});
v.addEventListener('play',function(){{postState();}});
v.addEventListener('timeupdate',function(){{sendProg(false);}});
v.addEventListener('seeked',function(){{sendProg(true);}});
v.addEventListener('volumechange',function(){{savePrefs();}});
v.addEventListener('ratechange',function(){{savePrefs();}});
v.addEventListener('ended',function(){{lastSent=0;postSec(0);postState();}});
window.addEventListener('pagehide',function(){{sendProg(true);}});
window.addEventListener('beforeunload',function(){{sendProg(true);}});
}})();
</script></body></html>"#
    )
}