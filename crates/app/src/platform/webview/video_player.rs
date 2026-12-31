//! 原生 HTML5 本地视频播放页模板与 IPC 解析器。
//!
//! 播放控制条默认使用系统原生 `<video controls>`（进度拖拽/悬停表现随系统）；
//! 仅主图库视频快看分支在宿主笔记时间轴可承担播放/暂停/seek 时省略 `controls` 属性
//! （时间轴与时间点笔记共用宿主底栏，避免双时间轴），其余入口一律保留原生控件。
//! 页面只保留续播与进度回报、音量/静音/倍速跨会话记忆、右键菜单回传与宿主快捷键命令桥。

use super::js_escape::safe_json_string;
use super::protocol::{VideoPage, url_path_encode};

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
    /// 播放/暂停状态变化（驱动宿主进度条播放按钮与暂停记时间）。
    State {
        video_id: String,
        playing: bool,
    },
    /// 暂停捕获专用 ACK：只由 `pausecap:<id>` 命令触发，带回请求号与精确秒数（含真实 0）。
    Paused {
        video_id: String,
        capture_id: u64,
        sec: f64,
    },
    /// 播放自然结束（触发宿主播完回调，如实况原位播放自动切回静态主图）。
    Ended { video_id: String },
    /// 指针停在视频区域时的纵向滚动接力增量（逻辑像素，正值向下）。
    Scroll { video_id: String, delta_y: f32 },
    /// 播放页脚本已完整执行并安装命令桥（带页面目标与代次，由宿主按挂载/代次校验）。
    Ready { video_id: String },
    /// 页内标注浮层新增一条视频笔记（进入宿主串行保存队列）。
    NoteAdd {
        video_id: String,
        op_id: String,
        at_ms: u64,
        text: String,
    },
    /// 页内标注浮层编辑一条已有视频笔记。
    NoteUpdate {
        video_id: String,
        op_id: String,
        note_id: String,
        text: String,
    },
    /// 页内标注浮层删除一条视频笔记。
    NoteDelete {
        video_id: String,
        op_id: String,
        note_id: String,
    },
    /// 页内标注浮层收起编辑框时暂存/丢弃草稿（不落盘）。
    NoteStash {
        video_id: String,
        note_id: Option<String>,
        at_ms: u64,
        text: String,
    },
    /// 宿主退出/切库前请求的同步冲刷 ACK：携带当前编辑态、待保存态与最新输入。
    NoteFlush {
        video_id: String,
        flush_id: u64,
        editing: bool,
        pending_save: bool,
        note_id: Option<String>,
        at_ms: u64,
        text: String,
    },
    /// 页内标注浮层关闭（只关浮层，不关灯箱、不打断视频）。
    NoteClose { video_id: String },
    /// 页内标注浮层点击记录：宿主暂停并跳回该时间点。
    NoteJump { video_id: String, note_id: String },
    /// 页内输入框编辑态：宿主据此避免播放快捷键抢占输入按键。
    NoteEditing { video_id: String, editing: bool },
}

fn valid_sec(v: &serde_json::Value) -> Option<f64> {
    let sec = v.as_f64()?;
    (sec.is_finite() && sec >= 0.0).then_some(sec)
}

fn valid_vid(v: &serde_json::Value) -> Option<String> {
    let vid = v.as_str()?.trim();
    fullfold_core::valid_video_id(vid).then(|| vid.to_string())
}

fn valid_op_id(v: &serde_json::Value) -> Option<String> {
    let id = v.as_str()?.trim();
    if id.is_empty()
        || id.len() > 64
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return None;
    }
    Some(id.to_string())
}

fn valid_note_id(v: &serde_json::Value) -> Option<String> {
    let id = v.as_str()?.trim();
    if id.is_empty() || id.chars().count() > 256 || id.chars().any(char::is_control) {
        return None;
    }
    Some(id.to_string())
}

fn optional_note_id(value: &serde_json::Value) -> Option<Option<String>> {
    match value.get("note_id") {
        None => Some(None),
        Some(serde_json::Value::Null) => Some(None),
        Some(v) => valid_note_id(v).map(Some),
    }
}

fn required_text(value: &serde_json::Value) -> Option<String> {
    // 不做 maxlength/截断；长度与空白约束统一交给核心校验并在浮层给出明确错误。
    Some(value.get("text")?.as_str()?.to_string())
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
) -> Option<VideoIpcEvent> {
    let value: serde_json::Value = serde_json::from_str(message).ok()?;
    if value.get("video_id")?.as_str()? != video_id
        || value.get("generation")?.as_u64()? != generation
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
        "video-state" => Some(VideoIpcEvent::State {
            video_id: valid_vid(value.get("video_id")?)?,
            playing: value.get("playing")?.as_bool()?,
        }),
        "video-paused" => {
            let capture_id = value.get("capture_id")?.as_u64()?;
            if capture_id == 0 {
                return None;
            }
            Some(VideoIpcEvent::Paused {
                video_id: valid_vid(value.get("video_id")?)?,
                capture_id,
                sec: valid_sec(value.get("sec")?)?,
            })
        }
        "video-scroll" => {
            let video_id = valid_vid(value.get("video_id")?)?;
            let dy = value.get("dy")?.as_f64()?;
            if !dy.is_finite() {
                return None;
            }
            // 单次事件限幅，防止异常页面输入把正文甩飞。
            let delta_y = dy.clamp(-2000.0, 2000.0) as f32;
            Some(VideoIpcEvent::Scroll { video_id, delta_y })
        }
        "video-ended" => Some(VideoIpcEvent::Ended {
            video_id: valid_vid(value.get("video_id")?)?,
        }),
        "video-ready" => Some(VideoIpcEvent::Ready {
            video_id: valid_vid(value.get("video_id")?)?,
        }),
        "video-note-add" => Some(VideoIpcEvent::NoteAdd {
            video_id: valid_vid(value.get("video_id")?)?,
            op_id: valid_op_id(value.get("op_id")?)?,
            at_ms: value.get("at_ms")?.as_u64()?,
            text: required_text(value)?,
        }),
        "video-note-update" => Some(VideoIpcEvent::NoteUpdate {
            video_id: valid_vid(value.get("video_id")?)?,
            op_id: valid_op_id(value.get("op_id")?)?,
            note_id: valid_note_id(value.get("note_id")?)?,
            text: required_text(value)?,
        }),
        "video-note-delete" => Some(VideoIpcEvent::NoteDelete {
            video_id: valid_vid(value.get("video_id")?)?,
            op_id: valid_op_id(value.get("op_id")?)?,
            note_id: valid_note_id(value.get("note_id")?)?,
        }),
        "video-note-stash" => Some(VideoIpcEvent::NoteStash {
            video_id: valid_vid(value.get("video_id")?)?,
            note_id: optional_note_id(value)?,
            at_ms: value.get("at_ms")?.as_u64()?,
            text: required_text(value)?,
        }),
        "video-note-flush" => {
            let flush_id = value.get("flush_id")?.as_u64()?;
            if flush_id == 0 {
                return None;
            }
            Some(VideoIpcEvent::NoteFlush {
                video_id: valid_vid(value.get("video_id")?)?,
                flush_id,
                editing: value.get("editing")?.as_bool()?,
                pending_save: value.get("pending_save")?.as_bool()?,
                note_id: optional_note_id(value)?,
                at_ms: value.get("at_ms")?.as_u64()?,
                text: required_text(value)?,
            })
        }
        "video-note-close" => Some(VideoIpcEvent::NoteClose {
            video_id: valid_vid(value.get("video_id")?)?,
        }),
        "video-note-jump" => Some(VideoIpcEvent::NoteJump {
            video_id: valid_vid(value.get("video_id")?)?,
            note_id: valid_note_id(value.get("note_id")?)?,
        }),
        "video-note-editing" => Some(VideoIpcEvent::NoteEditing {
            video_id: valid_vid(value.get("video_id")?)?,
            editing: value.get("editing")?.as_bool()?,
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

/// 生成本地视频播放页（文章原位 / 放大查看 / 图库与外部视频共用）。
///
/// `video.native_controls` 为真时输出原生 `<video controls>`；为假（正文原位 / 放大灯箱 /
/// 主图库视频快看由宿主控制条承担唯一控制体系）时直接不输出 `controls` 属性，仍绝不写
/// `controls=false` 或自绘播放栏；此时仅补一个不干扰双击的单击播放/暂停手势。
/// 页面负责初始化持久化的音量/静音/倍速、续播与进度回报、右键菜单及宿主命令桥。
pub(crate) fn render_player_html(
    video: &VideoPage,
    opts: &VideoPlayerOptions,
    generation: u64,
    article: bool,
) -> String {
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
        if video.autoplay {
            " preload=\"auto\""
        } else {
            " preload=\"metadata\""
        }
    );
    let resume_sec = video.resume_ms.unwrap_or(0) as f64 / 1000.0;
    let controls_attr = if video.native_controls { " controls" } else { "" };
    // 宿主控制条模式（无原生 controls）下：单击画面切换播放/暂停，短暂延迟避让双击放大。
    let host_click_js = if video.native_controls || !article {
        ""
    } else {
        r#"var clickTimer=0;
v.addEventListener('click',function(e){{
  if(e.defaultPrevented||e.button!==0||nativePresentation())return;
  clearTimeout(clickTimer);
  clickTimer=setTimeout(function(){{togglePlay();}},220);
}});
v.addEventListener('dblclick',function(){{clearTimeout(clickTimer);}});"#
    };
    let vid_json = safe_json_string(&video.video_id);
    let want_play = if video.autoplay { "true" } else { "false" };
    let init_vol = opts.volume.min(100);
    let init_muted = if opts.muted { "true" } else { "false" };
    let init_rate = fullfold_core::config::settings::normalize_video_playback_rate(
        opts.playback_rate_x100,
    );
    let overlay_css = super::video_overlay_page::OVERLAY_CSS;
    let overlay_html = super::video_overlay_page::OVERLAY_HTML;
    let overlay_js = super::video_overlay_page::OVERLAY_JS;

    format!(
        r#"<!doctype html>
<html lang="zh-CN"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>{title}</title>
<style>
*{{box-sizing:border-box;margin:0;padding:0}}
html,body{{width:100%;height:100%;background:transparent;overflow:hidden}}
#wrap{{position:fixed;left:0;top:0;width:100%;height:100%;display:flex;align-items:center;justify-content:center;background:transparent}}
video{{width:100%;height:100%;max-width:100%;max-height:100%;object-fit:contain;object-position:center;background:transparent;outline:none;display:block}}
#err{{position:fixed;left:0;right:0;bottom:18px;z-index:9;text-align:center;font:12px/1.4 -apple-system,BlinkMacSystemFont,"Segoe UI","PingFang SC","Microsoft YaHei UI",sans-serif;color:#9b9b9f;display:none}}
{overlay_css}
</style></head>
<body>
<div id="wrap"><video id="v"{controls_attr} playsinline{attrs}{poster} src="{src}"></video></div>
<div id="err">本地视频加载失败：文件可能已被移动或删除</div>
{overlay_html}
<script>
(function(){{
var v=document.getElementById('v'),wrap=document.getElementById('wrap'),err=document.getElementById('err');
var vid={vid_json},resumeSec={resume_sec:.3},sought=false,lastSent=-1,lastPrefs='';
var initVol={init_vol},initRate={init_rate},spds=[50,75,100,125,150,200];
v.volume=Math.max(0,Math.min(1,initVol/100));
v.muted={init_muted};
v.playbackRate=initRate/100;
function ipc(obj){{obj.video_id=vid;obj.generation={generation};try{{if(window.ipc&&window.ipc.postMessage){{window.ipc.postMessage(JSON.stringify(obj));}}}}catch(e){{}}}}
function postSec(t){{ipc({{type:'video-progress',sec:t}});}}
function postState(){{ipc({{type:'video-state',playing:!v.paused&&!v.ended}});}}
function progressTime(){{return v.ended?0:v.currentTime;}}
function postPauseCapture(id){{var t=progressTime();if(!isFinite(t)||t<0)return;ipc({{type:'video-paused',capture_id:id,sec:t}});}}
function sendProg(force){{var t=progressTime();if(!isFinite(t)||t<0)return;if(!force&&Math.abs(t-lastSent)<0.10)return;lastSent=t;postSec(t);}}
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
function togglePlay(){{if(typeof ffnClearEditPause==='function')ffnClearEditPause();if(v.paused){{v.play().catch(function(){{}});}}else{{v.pause();}}}}
// 容器已按物理像素围绕真实比例贴合；仅剩亚像素取整误差时直接铺满避免 contain 留出底色细线，
// 极端比例（例如元数据钳制）仍保留 contain 不裁切真实画面。
function syncFit(){{
  if(!v.style||!v.videoWidth||!v.videoHeight)return;
  var cw=v.clientWidth,ch=v.clientHeight;
  if(cw<1||ch<1)return;
  var ca=cw/ch,va=v.videoWidth/v.videoHeight;
  var close=Math.abs(ca-va)<=Math.max(0.01,va*0.02);
  v.style.objectFit=close?'fill':'contain';
}}
window.addEventListener('resize',syncFit);
// 宿主按滚动可见交集收敛 native surface bounds 后，把完整视频块尺寸与上移量下发到页面；
// 原生 surface 自身负责裁剪，页面内固定浮层不受影响。
window.__ffSetGeometry=function(fw,fh,hiddenTop,scale){{
  if(!isFinite(fw)||!isFinite(fh)||fw<=0||fh<=0){{
    wrap.style.left='0px';wrap.style.top='0px';wrap.style.width='100%';wrap.style.height='100%';
    syncFit();
    return;
  }}
  var hidden=isFinite(hiddenTop)?Math.max(0,hiddenTop):0;
  wrap.style.left='0px';
  wrap.style.top=(-hidden)+'px';
  // CSS 像素按逻辑尺寸书写；WebView2 的 rasterization scale 已把逻辑像素换算为物理像素。
  wrap.style.width=fw+'px';
  wrap.style.height=fh+'px';
  syncFit();
}};
// 原生 WebView 盖在 GPUI 正文之上时，指针停在视频区域的滚轮/触控板滚动改为回传宿主，
// 由宿主驱动正文滚动；视频页自身不滚动、不暂停、不重载。
// 浮层内的列表/长文本使用原生滚动，不参与宿主滚轮接力。
function fnWheelInOverlay(target){{
  return !!(typeof ffn!=='undefined'&&ffn&&ffn.open&&ffnInNote(target));
}}
var wheelAccum=0,wheelQueued=false;
function flushWheel(){{
  wheelQueued=false;
  var dy=wheelAccum;wheelAccum=0;
  if(!isFinite(dy)||Math.abs(dy)<0.1)return;
  ipc({{type:'video-scroll',dy:Math.max(-600,Math.min(600,dy))}});
}}
window.addEventListener('wheel',function(e){{
  if(fnWheelInOverlay(e.target))return;
  if(e.ctrlKey)return;
  var dy=e.deltaY||0;
  if(e.deltaMode===1)dy*=33;
  else if(e.deltaMode===2)dy*=Math.max(120,window.innerHeight||600);
  if(!isFinite(dy)||dy===0)return;
  e.preventDefault();
  wheelAccum=Math.max(-1200,Math.min(1200,wheelAccum+dy));
  if(!wheelQueued){{
    wheelQueued=true;
    if(window.requestAnimationFrame)window.requestAnimationFrame(flushWheel);
    else setTimeout(flushWheel,16);
  }}
}},{{passive:false}});
function seekBy(d){{if(!isFinite(v.duration))return;v.currentTime=Math.max(0,Math.min(v.duration,v.currentTime+d));sendProg(true);}}
function adjustVol(d){{var nv=Math.max(0,Math.min(100,Math.round(v.volume*100)+d));v.volume=nv/100;v.muted=nv===0;savePrefs();}}
function toggleMute(){{if(v.muted){{v.muted=false;if(v.volume===0)v.volume=0.5;}}else{{v.muted=true;}}savePrefs();}}
function cycleSpd(){{
  var cur=Math.round(v.playbackRate*100),ix=0,best=1e9;
  for(var i=0;i<spds.length;i++){{var diff=Math.abs(spds[i]-cur);if(diff<best){{best=diff;ix=i;}}}}
  v.playbackRate=spds[(ix+1)%spds.length]/100;
  savePrefs();
}}
var ffnGen={generation};
{overlay_js}
window.__ffVideoCmd=function(cmd){{
  if(cmd==='toggle')togglePlay();
  else if(cmd==='pause'){{if(typeof ffnClearEditPause==='function')ffnClearEditPause();v.pause();sendProg(true);}}
  else if(cmd.indexOf('pausecap:')===0){{
    var id=parseFloat(cmd.slice(9));
    if(isFinite(id)&&id>=0&&Math.floor(id)===id){{
      // 无论此前是否已暂停都立即回传精确 currentTime；真实 0 秒同样有效。
      if(typeof ffnClearEditPause==='function')ffnClearEditPause();
      v.pause();
      postPauseCapture(id);
    }}
  }}
  else if(cmd==='seek:-5')seekBy(-5);
  else if(cmd==='seek:+5')seekBy(5);
  else if(cmd==='vol:+5')adjustVol(5);
  else if(cmd==='vol:-5')adjustVol(-5);
  else if(cmd==='mute')toggleMute();
  else if(cmd==='speed')cycleSpd();
  else if(cmd==='overlay:1')ffnOpen();
  else if(cmd==='overlay:0')ffnClose(false);
  else if(cmd==='overlay:teardown')ffnClose(true);
  else if(cmd==='overlay:add')ffnAddClick();
  else if(cmd.indexOf('overlay:flush:')===0){{
    var fid=parseFloat(cmd.slice(14));
    if(isFinite(fid)&&fid>0&&Math.floor(fid)===fid)ffnFlush(fid);
  }}
  else if(cmd.indexOf('seekms:')===0){{
    var ms=parseFloat(cmd.slice(7));
    if(isFinite(ms)&&ms>=0){{
      var sec=ms/1000;
      if(isFinite(v.duration)&&v.duration>0)sec=Math.min(v.duration,sec);
      v.currentTime=sec;sendProg(true);
    }}
  }}
}};
function lightbox(type){{sendProg(true);ipc({{type:type,sec:progressTime()}});}}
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
  if(ffn.open&&e.key==='Escape'&&!e.isComposing){{
    e.preventDefault();e.stopPropagation();
    if(ffn.editing)ffnEscEditor();else ffnRequestClose();
    return;
  }}
  if(ffn.open&&(ffn.editing||ffnInInput(e.target)))return;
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
v.addEventListener('error',function(){{err.style.display='block';}});
{host_click_js}
v.addEventListener('play',function(){{postState();}});
v.addEventListener('loadedmetadata',function(){{
  applyResume();
  syncFit();
  if(v.videoWidth>0&&v.videoHeight>0){{ipc({{type:'video-meta',width:v.videoWidth,height:v.videoHeight,duration_ms:isFinite(v.duration)?Math.round(v.duration*1000):0}});}}
  postState();
  if({want_play})v.play().catch(function(){{}});
}},{{once:true}});
if(v.readyState>=1){{
  applyResume();
  syncFit();
  if(v.videoWidth>0&&v.videoHeight>0){{ipc({{type:'video-meta',width:v.videoWidth,height:v.videoHeight,duration_ms:isFinite(v.duration)?Math.round(v.duration*1000):0}});}}
  postState();
}}
if({want_play})v.play().catch(function(){{}});
v.addEventListener('pause',function(){{sendProg(true);postState();}});
v.addEventListener('timeupdate',function(){{sendProg(false);}});
v.addEventListener('seeked',function(){{sendProg(true);}});
v.addEventListener('volumechange',function(){{savePrefs();}});
v.addEventListener('ratechange',function(){{savePrefs();}});
v.addEventListener('ended',function(){{lastSent=0;postState();postSec(0);ipc({{type:'video-ended'}});}});
window.addEventListener('pagehide',function(){{sendProg(true);}});
window.addEventListener('beforeunload',function(){{sendProg(true);}});
ipc({{type:'video-ready'}});
}})();
</script></body></html>"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mounted_pause_ack_binds_video_generation_and_request_id() {
        let message = r#"{"type":"video-paused","video_id":"v1","capture_id":9,"sec":0,"generation":7}"#;
        assert_eq!(
            parse_mounted_video_event(message, "v1", 7),
            Some(VideoIpcEvent::Paused {
                video_id: "v1".into(),
                capture_id: 9,
                sec: 0.0,
            })
        );
        assert_eq!(
            parse_mounted_video_event(message, "v1", 8),
            None,
            "旧页面代次的迟到暂停 ACK 必须忽略"
        );
        assert_eq!(parse_mounted_video_event(message, "v2", 7), None);
        let missing_id = r#"{"type":"video-paused","video_id":"v1","sec":0,"generation":7}"#;
        assert_eq!(parse_mounted_video_event(missing_id, "v1", 7), None);
        let ready = r#"{"type":"video-ready","video_id":"v1","generation":7}"#;
        assert_eq!(
            parse_mounted_video_event(ready, "v1", 7),
            Some(VideoIpcEvent::Ready {
                video_id: "v1".into(),
            })
        );
        assert_eq!(parse_mounted_video_event(ready, "v1", 8), None);
        assert_eq!(parse_mounted_video_event(ready, "v2", 7), None);
        let add = r#"{"type":"video-note-add","video_id":"v1","op_id":"op1","at_ms":1200,"text":"x","generation":7}"#;
        assert_eq!(
            parse_mounted_video_event(add, "v1", 7),
            Some(VideoIpcEvent::NoteAdd {
                video_id: "v1".into(),
                op_id: "op1".into(),
                at_ms: 1200,
                text: "x".into(),
            })
        );
        assert_eq!(parse_mounted_video_event(add, "v1", 8), None);
        assert_eq!(parse_mounted_video_event(add, "v2", 7), None);
    }
}
