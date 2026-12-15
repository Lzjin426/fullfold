//! 定制化安静克制 HTML5 本地视频播放页模板与 IPC 解析器。
//!
//! 覆盖场景 4 / 5 / 6 / 7 / 8：
//! - 精细进度条（悬停时间预览气泡 + 拖动顺滑）；
//! - 倍速切换（0.75x / 1.0x / 1.25x / 1.5x / 2.0x）与音量/静音跨会话记忆；
//! - 快捷键（Space / ← → / ↑ ↓ / M / F / Esc）与双击进入/退出放大灯箱；
//! - 右键回传宿主打开统一 GPUI 菜单（「删除本地视频仅留封面」等）；
//! - 独立置顶悬浮小窗（PiP）模式：无边框、移走隐控件、拖动位移、拉右下角等比缩放与「回原文」。

use super::protocol::{VideoPage, url_path_encode};

/// 视频播放页呈现模式。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[doc(hidden)]
pub enum VideoPlayerMode {
    #[default]
    Inline,
    Lightbox,
    Pip,
}

impl VideoPlayerMode {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            VideoPlayerMode::Inline => "inline",
            VideoPlayerMode::Lightbox => "lightbox",
            VideoPlayerMode::Pip => "pip",
        }
    }
}

/// 播放页初始化参数（由宿主从持久化 `AppSettings` 与呈现模式注入）。
#[derive(Clone, Debug, PartialEq, Eq)]
#[doc(hidden)]
pub struct VideoPlayerOptions {
    pub mode: VideoPlayerMode,
    /// 0..=100
    pub volume: u8,
    pub muted: bool,
    /// 75 / 100 / 125 / 150 / 200
    pub playback_rate_x100: u16,
}

impl Default for VideoPlayerOptions {
    fn default() -> Self {
        Self {
            mode: VideoPlayerMode::Inline,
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
    OpenPip {
        video_id: String,
        sec: f64,
        playing: bool,
    },
    PipReturn {
        video_id: String,
        sec: f64,
        playing: bool,
    },
    PipClose {
        video_id: String,
        sec: f64,
    },
    PipMove {
        dx: f64,
        dy: f64,
    },
    PipResize {
        dw: f64,
    },
    ContextMenu {
        video_id: String,
        x: f32,
        y: f32,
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
        "video-open-pip" => Some(VideoIpcEvent::OpenPip {
            video_id: valid_vid(value.get("video_id")?)?,
            sec: value.get("sec").and_then(valid_sec).unwrap_or(0.0),
            playing: value.get("playing").and_then(|v| v.as_bool()).unwrap_or(true),
        }),
        "pip-return" => Some(VideoIpcEvent::PipReturn {
            video_id: valid_vid(value.get("video_id")?)?,
            sec: value.get("sec").and_then(valid_sec).unwrap_or(0.0),
            playing: value.get("playing").and_then(|v| v.as_bool()).unwrap_or(true),
        }),
        "pip-close" => Some(VideoIpcEvent::PipClose {
            video_id: valid_vid(value.get("video_id")?)?,
            sec: value.get("sec").and_then(valid_sec).unwrap_or(0.0),
        }),
        "pip-move" => {
            let dx = value.get("dx")?.as_f64()?;
            let dy = value.get("dy")?.as_f64()?;
            (dx.is_finite() && dy.is_finite()).then_some(VideoIpcEvent::PipMove { dx, dy })
        }
        "pip-resize" => {
            let dw = value.get("dw")?.as_f64()?;
            dw.is_finite().then_some(VideoIpcEvent::PipResize { dw })
        }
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

/// 生成安静克制的自定义 HTML5 本地视频播放页（支持内联 / 灯箱 / 独立悬浮窗三态）。
pub(crate) fn render_player_html(video: &VideoPage, opts: &VideoPlayerOptions) -> String {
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
    let vid_json = safe_json_string(&video.video_id);
    let mode_str = opts.mode.as_str();
    let want_play = if video.autoplay { "true" } else { "false" };
    let init_vol = opts.volume.min(100);
    let init_muted = if opts.muted { "true" } else { "false" };
    let init_rate = fullfold_core::config::settings::normalize_video_playback_rate(
        opts.playback_rate_x100,
    );

    format!(
        r#"<!doctype html>
<html lang="zh-CN"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>{title}</title>
<style>
*{{box-sizing:border-box;margin:0;padding:0;user-select:none;-webkit-user-select:none}}
html,body{{width:100%;height:100%;background:#0e1014;overflow:hidden;font-family:-apple-system,BlinkMacSystemFont,"Segoe UI","PingFang SC","Microsoft YaHei UI",sans-serif}}
#wrap{{position:fixed;inset:0;display:flex;align-items:center;justify-content:center;background:#0e1014}}
video{{width:100%;height:100%;object-fit:contain;background:#0e1014;outline:none;display:block}}
.hud{{position:fixed;inset:0;z-index:4;display:flex;flex-direction:column;justify-content:space-between;padding:10px 11px;background:linear-gradient(rgba(0,0,0,0.34),transparent 26%,transparent 58%,rgba(0,0,0,0.74));opacity:1;transition:opacity 150ms ease;pointer-events:none}}
#wrap.idle .hud{{opacity:0}}
#wrap.pip .hud{{padding:7px 8px;opacity:0;background:linear-gradient(rgba(0,0,0,0.46),transparent 36%,transparent 62%,rgba(0,0,0,0.70))}}
#wrap.pip:hover .hud,#wrap.pip.paused .hud{{opacity:1}}
.hud-top,.hud-bot{{pointer-events:auto}}
.hud-top{{display:flex;align-items:center;justify-content:space-between;gap:6px}}
.chip{{height:21px;padding:0 7px;border-radius:6px;background:rgba(16,18,22,0.58);backdrop-filter:blur(10px);color:rgba(255,255,255,0.88);font-size:10.5px;font-weight:500;display:inline-flex;align-items:center;gap:4px;font-variant-numeric:tabular-nums}}
.btn{{height:24px;padding:0 7px;border-radius:6px;border:none;background:transparent;color:rgba(255,255,255,0.92);font-size:11.5px;cursor:pointer;display:inline-flex;align-items:center;justify-content:center;gap:4px;transition:background 120ms ease;font-variant-numeric:tabular-nums}}
.btn:hover{{background:rgba(255,255,255,0.16)}}
.btn.pill{{background:rgba(16,18,22,0.52);backdrop-filter:blur(8px)}}
.btn.pill:hover{{background:rgba(255,255,255,0.20)}}
.scrub{{position:relative;height:14px;display:flex;align-items:center;cursor:pointer}}
.scrub-rail{{width:100%;height:3px;border-radius:99px;background:rgba(255,255,255,0.26);overflow:hidden;transition:height 120ms ease}}
.scrub:hover .scrub-rail,.scrub.drag .scrub-rail{{height:4.5px}}
.scrub-fill{{height:100%;width:0%;background:#fff;border-radius:99px}}
.scrub-tip{{position:absolute;bottom:16px;transform:translateX(-50%);padding:2px 6px;border-radius:5px;background:rgba(14,16,20,0.92);color:#fff;font-size:10.5px;font-variant-numeric:tabular-nums;opacity:0;pointer-events:none;transition:opacity 110ms ease;white-space:nowrap}}
.scrub:hover .scrub-tip,.scrub.drag .scrub-tip{{opacity:1}}
.bar{{display:flex;align-items:center;justify-content:space-between;margin-top:3px;gap:6px}}
.grp{{display:flex;align-items:center;gap:3px}}
.tm{{font-size:11px;color:rgba(255,255,255,0.78);font-variant-numeric:tabular-nums;padding-left:3px}}
.vol{{width:52px;height:3px;accent-color:#fff;cursor:pointer}}
#pipGrip{{position:fixed;right:2px;bottom:2px;z-index:8;width:16px;height:16px;display:none;align-items:flex-end;justify-content:flex-end;padding:2px;cursor:nwse-resize;color:rgba(255,255,255,0.72);font-size:10px;line-height:1}}
#wrap.pip #pipGrip{{display:flex}}
#err{{position:fixed;left:0;right:0;bottom:18px;z-index:9;text-align:center;font-size:12px;color:#9b9b9f;display:none}}
@media (prefers-reduced-motion:reduce){{.hud,.btn,.scrub-rail,.scrub-tip{{transition:none}}}}
</style></head>
<body>
<div id="wrap" class="{mode_str}">
  <video id="v" controls playsinline{attrs}{poster} src="{src}"></video>
  <div class="hud" id="hud">
    <div class="hud-top">
      <span class="chip" id="topChip">本地高清</span>
      <div class="grp" id="topRight">
        <button class="btn pill" id="bPip" title="悬浮小窗">❏ 浮窗</button>
        <button class="btn pill" id="bZoom" title="放大灯箱">⤢</button>
        <button class="btn pill" id="bPipClose" style="display:none" title="关闭浮窗">✕</button>
      </div>
    </div>
    <div class="hud-bot">
      <div class="scrub" id="scrub">
        <div class="scrub-tip" id="tip">00:00</div>
        <div class="scrub-rail"><div class="scrub-fill" id="fill"></div></div>
      </div>
      <div class="bar" id="mainBar">
        <div class="grp">
          <button class="btn" id="bPlay" title="播放/暂停 (Space)">▶</button>
          <button class="btn" id="bBack" title="快退 5 秒 (←)">-5s</button>
          <button class="btn" id="bFwd" title="快进 5 秒 (→)">+5s</button>
          <span class="tm" id="tm">00:00 / 00:00</span>
        </div>
        <div class="grp">
          <button class="btn" id="bMute" title="静音 (M)">🔊</button>
          <input class="vol" id="vol" type="range" min="0" max="100" value="{init_vol}" />
          <button class="btn" id="bSpd" title="倍速">1.0x</button>
        </div>
      </div>
      <div class="bar" id="pipBar" style="display:none;margin-top:0">
        <button class="btn" id="bPipPlay" style="height:22px">❚❚</button>
        <button class="btn pill" id="bPipBack" style="height:22px">回原文 ↗</button>
      </div>
    </div>
  </div>
  <div id="pipGrip" title="拖动等比缩放">◢</div>
</div>
<div id="err">本地视频加载失败：文件可能已被移动或删除</div>
<script>
(function(){{
var v=document.getElementById('v'),wrap=document.getElementById('wrap'),err=document.getElementById('err');
var vid={vid_json},mode='{mode_str}',resumeSec={resume_sec:.3},sought=false,lastSent=-1,idleTm=null;
var spds=[75,100,125,150,200],spdIdx=Math.max(0,spds.indexOf({init_rate}));
var curVol={init_vol},curMuted={init_muted};
v.controls=false;
v.volume=Math.max(0,Math.min(1,curVol/100));
v.muted=curMuted;
v.playbackRate=spds[spdIdx]/100;
function ipc(obj){{try{{if(window.ipc&&window.ipc.postMessage){{window.ipc.postMessage(JSON.stringify(obj));}}}}catch(e){{}}}}
function fmt(s){{if(!isFinite(s)||s<0)s=0;var h=Math.floor(s/3600),m=Math.floor((s%3600)/60),ss=Math.floor(s%60);var mm=String(m).padStart(2,'0'),sc=String(ss).padStart(2,'0');return h>0?(h+':'+mm+':'+sc):(mm+':'+sc);}}
function ratioTag(w,h){{if(!w||!h)return'本地高清';var r=w/h;if(Math.abs(r-16/9)<=0.14)return'16:9 · 本地高清';if(Math.abs(r-9/16)<=0.08)return'9:16 竖屏 · 零黑边';if(r>=2.15)return'21:9 超宽 · 零黑边';if(Math.abs(r-1)<=0.08)return'1:1 · 本地高清';return w+'×'+h;}}
function postSec(t){{ipc({{type:'video-progress',video_id:vid,sec:t}});}}
function sendProg(force){{var t=v.currentTime;if(!isFinite(t)||t<0)return;if(!force&&Math.abs(t-lastSent)<0.45)return;lastSent=t;postSec(t);}}
function savePrefs(){{ipc({{type:'video-prefs',volume:curVol,muted:curMuted,rate_x100:spds[spdIdx]}});}}
var bPlay=document.getElementById('bPlay'),bPipPlay=document.getElementById('bPipPlay'),bMute=document.getElementById('bMute'),volEl=document.getElementById('vol'),bSpd=document.getElementById('bSpd'),tmEl=document.getElementById('tm'),fillEl=document.getElementById('fill'),topChip=document.getElementById('topChip'),scrub=document.getElementById('scrub'),tip=document.getElementById('tip'),bZoom=document.getElementById('bZoom'),bPip=document.getElementById('bPip'),bPipClose=document.getElementById('bPipClose'),mainBar=document.getElementById('mainBar'),pipBar=document.getElementById('pipBar');
if(mode==='lightbox'){{bZoom.textContent='✕ Esc';bZoom.title='退出灯箱 (Esc)';}}
if(mode==='pip'){{bPip.style.display='none';bZoom.style.display='none';bPipClose.style.display='inline-flex';mainBar.style.display='none';pipBar.style.display='flex';scrub.style.marginBottom='2px';}}
function syncUi(){{
  var paused=v.paused;
  wrap.classList.toggle('paused',paused);
  bPlay.textContent=paused?'▶':'❚❚';
  bPipPlay.textContent=paused?'▶':'❚❚';
  var dur=isFinite(v.duration)&&v.duration>0?v.duration:0;
  var cur=isFinite(v.currentTime)?v.currentTime:0;
  fillEl.style.width=(dur>0?(cur/dur)*100:0).toFixed(2)+'%';
  tmEl.textContent=fmt(cur)+' / '+fmt(dur);
  if(mode==='pip')topChip.textContent=fmt(cur);
  bMute.textContent=(v.muted||curVol===0)?'🔇':'🔊';
  volEl.value=v.muted?0:curVol;
  bSpd.textContent=(spds[spdIdx]/100).toFixed(spds[spdIdx]%100===0?1:(spds[spdIdx]%10===0?1:2))+'x';
}}
function wakeHud(){{wrap.classList.remove('idle');clearTimeout(idleTm);if(mode!=='pip'&&!v.paused){{idleTm=setTimeout(function(){{if(!v.paused)wrap.classList.add('idle');}},2200);}}}}
function togglePlay(){{if(v.paused){{v.play().catch(function(){{}});}}else{{v.pause();}}wakeHud();}}
function seekBy(d){{if(!isFinite(v.duration))return;v.currentTime=Math.max(0,Math.min(v.duration,v.currentTime+d));sendProg(true);syncUi();wakeHud();}}
function adjustVol(d){{curVol=Math.max(0,Math.min(100,curVol+d));curMuted=curVol===0;v.volume=curVol/100;v.muted=curMuted;syncUi();savePrefs();wakeHud();}}
function toggleMute(){{curMuted=!curMuted;if(!curMuted&&curVol===0)curVol=50;v.volume=curVol/100;v.muted=curMuted;syncUi();savePrefs();wakeHud();}}
function cycleSpd(){{spdIdx=(spdIdx+1)%spds.length;v.playbackRate=spds[spdIdx]/100;syncUi();savePrefs();wakeHud();}}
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
bPlay.onclick=function(e){{e.stopPropagation();togglePlay();}};
bPipPlay.onclick=function(e){{e.stopPropagation();togglePlay();}};
document.getElementById('bBack').onclick=function(e){{e.stopPropagation();seekBy(-5);}};
document.getElementById('bFwd').onclick=function(e){{e.stopPropagation();seekBy(5);}};
bMute.onclick=function(e){{e.stopPropagation();toggleMute();}};
volEl.oninput=function(e){{e.stopPropagation();curVol=Number(volEl.value);curMuted=curVol===0;v.volume=curVol/100;v.muted=curMuted;syncUi();savePrefs();}};
bSpd.onclick=function(e){{e.stopPropagation();cycleSpd();}};
bZoom.onclick=function(e){{e.stopPropagation();sendProg(true);ipc({{type:mode==='lightbox'?'video-close-lightbox':'video-toggle-lightbox',video_id:vid,sec:v.currentTime||0}});}};
bPip.onclick=function(e){{e.stopPropagation();var wasPlaying=!v.paused;v.pause();sendProg(true);ipc({{type:'video-open-pip',video_id:vid,sec:v.currentTime||0,playing:wasPlaying}});}};
bPipClose.onclick=function(e){{e.stopPropagation();v.pause();sendProg(true);ipc({{type:'pip-close',video_id:vid,sec:v.currentTime||0}});}};
document.getElementById('bPipBack').onclick=function(e){{e.stopPropagation();var wasPlaying=!v.paused;v.pause();sendProg(true);ipc({{type:'pip-return',video_id:vid,sec:v.currentTime||0,playing:wasPlaying}});}};
v.addEventListener('click',function(){{if(mode!=='pip')togglePlay();}});
v.addEventListener('dblclick',function(e){{if(mode==='pip')return;e.preventDefault();sendProg(true);ipc({{type:mode==='lightbox'?'video-close-lightbox':'video-toggle-lightbox',video_id:vid,sec:v.currentTime||0}});}});
wrap.addEventListener('contextmenu',function(e){{e.preventDefault();ipc({{type:'video-contextmenu',video_id:vid,x:e.clientX,y:e.clientY}});}});
var scrubbing=false;
function scrubAt(clientX,apply){{
  var r=scrub.getBoundingClientRect();if(r.width<=0)return;
  var p=Math.max(0,Math.min(1,(clientX-r.left)/r.width));
  var dur=isFinite(v.duration)&&v.duration>0?v.duration:0;
  tip.style.left=(p*100).toFixed(2)+'%';tip.textContent=fmt(p*dur);
  if(apply&&dur>0){{v.currentTime=p*dur;syncUi();}}
}}
scrub.addEventListener('pointermove',function(e){{scrubAt(e.clientX,scrubbing);}});
scrub.addEventListener('pointerdown',function(e){{e.stopPropagation();scrubbing=true;scrub.classList.add('drag');scrub.setPointerCapture(e.pointerId);scrubAt(e.clientX,true);}});
scrub.addEventListener('pointerup',function(e){{if(!scrubbing)return;scrubbing=false;scrub.classList.remove('drag');sendProg(true);}});
if(mode==='pip'){{
  var dragging=false,lx=0,ly=0,resizing=false,rx=0;
  var grip=document.getElementById('pipGrip');
  grip.addEventListener('pointerdown',function(e){{e.stopPropagation();resizing=true;rx=e.screenX;grip.setPointerCapture(e.pointerId);}});
  grip.addEventListener('pointermove',function(e){{if(!resizing)return;var dw=e.screenX-rx;if(Math.abs(dw)>=2){{rx=e.screenX;ipc({{type:'pip-resize',dw:dw}});}}}});
  grip.addEventListener('pointerup',function(){{resizing=false;}});
  wrap.addEventListener('pointerdown',function(e){{if(e.target.closest('button')||e.target.closest('#scrub')||e.target.closest('#pipGrip'))return;dragging=true;lx=e.screenX;ly=e.screenY;wrap.setPointerCapture(e.pointerId);}});
  wrap.addEventListener('pointermove',function(e){{if(!dragging)return;var dx=e.screenX-lx,dy=e.screenY-ly;if(Math.abs(dx)>=1||Math.abs(dy)>=1){{lx=e.screenX;ly=e.screenY;ipc({{type:'pip-move',dx:dx,dy:dy}});}}}});
  wrap.addEventListener('pointerup',function(){{dragging=false;}});
}}
window.addEventListener('mousemove',wakeHud,{{passive:true}});
window.addEventListener('keydown',function(e){{
  if(e.ctrlKey||e.metaKey||e.altKey)return;
  if(e.key===' '){{e.preventDefault();togglePlay();}}
  else if(e.key==='ArrowLeft'){{e.preventDefault();seekBy(-5);}}
  else if(e.key==='ArrowRight'){{e.preventDefault();seekBy(5);}}
  else if(e.key==='ArrowUp'){{e.preventDefault();adjustVol(5);}}
  else if(e.key==='ArrowDown'){{e.preventDefault();adjustVol(-5);}}
  else if(e.key==='m'||e.key==='M'){{e.preventDefault();toggleMute();}}
  else if(e.key==='f'||e.key==='F'){{if(mode!=='pip'){{e.preventDefault();sendProg(true);ipc({{type:mode==='lightbox'?'video-close-lightbox':'video-toggle-lightbox',video_id:vid,sec:v.currentTime||0}});}}}}
  else if(e.key==='Escape'){{if(mode==='lightbox'){{e.preventDefault();sendProg(true);ipc({{type:'video-close-lightbox',video_id:vid,sec:v.currentTime||0}});}}else if(mode==='pip'){{e.preventDefault();v.pause();sendProg(true);ipc({{type:'pip-close',video_id:vid,sec:v.currentTime||0}});}}}}
}});
function applyResume(){{if(sought||!(resumeSec>0.05))return;sought=true;try{{if(!isFinite(v.duration)||resumeSec<Math.max(0,v.duration-0.5))v.currentTime=resumeSec;}}catch(e){{}}}}
v.addEventListener('error',function(){{err.style.display='block';}});
v.addEventListener('loadedmetadata',function(){{
  applyResume();
  if(mode!=='pip')topChip.textContent=ratioTag(v.videoWidth,v.videoHeight);
  if(v.videoWidth>0&&v.videoHeight>0){{ipc({{type:'video-meta',video_id:vid,width:v.videoWidth,height:v.videoHeight,duration_ms:isFinite(v.duration)?Math.round(v.duration*1000):0}});}}
  syncUi();
  if({want_play})v.play().catch(function(){{}});
}},{{once:true}});
if(v.readyState>=1){{applyResume();if(mode!=='pip')topChip.textContent=ratioTag(v.videoWidth,v.videoHeight);}}
if({want_play})v.play().catch(function(){{}});
v.addEventListener('play',function(){{syncUi();wakeHud();}});
v.addEventListener('pause',function(){{sendProg(true);syncUi();wrap.classList.remove('idle');}});
v.addEventListener('timeupdate',function(){{sendProg(false);syncUi();}});
v.addEventListener('ended',function(){{lastSent=0;postSec(0);syncUi();wrap.classList.remove('idle');}});
window.addEventListener('pagehide',function(){{sendProg(true);}});
window.addEventListener('beforeunload',function(){{sendProg(true);}});
syncUi();
}})();
</script></body></html>"#
    )
}
