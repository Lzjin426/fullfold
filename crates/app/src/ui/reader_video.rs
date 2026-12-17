//! 阅读器正文原位交互视频块（`VideoBlockPlugin`）。
//!
//! 支持顶层与引用块内（`> <video data-ff-id="vN"></video>`）的视频占位升级为原位交互块：
//! - 静息态：100% 纯 GPUI 绘制，用该视频专属封面（绝不串用文章配图 `item.cover`）、居中操作钮、右下角时长/GIF 角标；
//! - 下载态：原位叠加平滑进度条 + 四阶段/网速文案 + 取消按钮，完成后停留本篇自动就地开播；
//! - 播放态：全局单例原生 WebView 原位贴合（全平台干脆直角、零圆角），带每帧 `canvas` 探针防越界穿透。

use std::path::{Path, PathBuf};

use gpui_kit::assets::IconName;
use gpui_kit::component::text::{MarkdownNode, MarkdownParseContext, MarkdownPlugin, markdown_ast};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use crate::AppView;
use crate::api::{Item, ItemId, ItemVideo};
use crate::bg::Job;
use crate::palette::{RADIUS_CONTROL, alpha_mul};
use crate::platform::webview::{SnapshotState, VideoViewportProbe};
use crate::ui::reader_blocks::{attr_value, outside_text_empty};
use crate::ui::reader_video_online::{
    InlineBlockAction, failure_row_offers_source_page, failure_source_page_url, inline_block_action,
};
use crate::ui::widgets::icon_el;

/// 原位视频块的 Markdown 扩展名。
pub(crate) const VIDEO_BLOCK_NAME: &str = "fullfold-video-block";

/// 解析自 `<video data-ff-id="…">` 的静态块载荷；动态状态在 render 期实时读取 `AppView`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct VideoBlockData {
    pub video_id: String,
    pub poster_attr: Option<String>,
    pub src_attr: Option<String>,
}

/// 判断一段 HTML 片段是否是以 `<video` 开头的合法原位视频块（排除 `<videoplayer>` 等伪标签）。
pub(crate) fn parse_video_block_html(html: &str) -> Option<VideoBlockData> {
    let trimmed = html.trim();
    let lower = trimmed.to_ascii_lowercase();
    let after = lower.strip_prefix("<video")?;
    let next_ch = after.chars().next()?;
    if !(next_ch.is_whitespace() || next_ch == '>' || next_ch == '/') {
        return None;
    }
    if !outside_text_empty(trimmed) {
        return None;
    }
    let video_id = attr_value(trimmed, "data-ff-id")
        .map(|s| s.trim().to_string())
        .filter(|s| fullfold_core::valid_video_id(s))?;
    let poster_attr = attr_value(trimmed, "poster")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let src_attr = attr_value(trimmed, "src")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    Some(VideoBlockData {
        video_id,
        poster_attr,
        src_attr,
    })
}

/// 从 mdast 节点识别顶层或引用块内的 `<video data-ff-id="…">`（`mdast` 对引用块内 HTML 已剥掉 `> `）。
pub(crate) fn parse_video_block_node(node: &markdown_ast::Node) -> Option<VideoBlockData> {
    match node {
        markdown_ast::Node::Html(val) => parse_video_block_html(&val.value),
        markdown_ast::Node::Paragraph(para) => {
            let mut combined = String::new();
            let mut has_html = false;
            for child in &para.children {
                match child {
                    markdown_ast::Node::Html(h) => {
                        has_html = true;
                        combined.push_str(&h.value);
                    }
                    markdown_ast::Node::Text(t) if t.value.trim().is_empty() => {
                        combined.push_str(&t.value);
                    }
                    markdown_ast::Node::Break(_) => combined.push('\n'),
                    _ => return None,
                }
            }
            if !has_html {
                return None;
            }
            parse_video_block_html(&combined)
        }
        _ => None,
    }
}

/// 正文是否已包含带 `data-ff-id` 的 `<video>` 标签（忽略围栏代码块内的示例代码）。
pub(crate) fn has_inline_ff_video(markdown: &str) -> bool {
    let mut fence: Option<(char, usize)> = None;
    for raw in markdown.lines() {
        let line = raw.strip_suffix('\r').unwrap_or(raw).trim_start();
        if let Some((fch, flen)) = fence {
            let trimmed = line.trim_end();
            if trimmed.len() >= flen && trimmed.chars().all(|c| c == fch) {
                fence = None;
            }
            continue;
        }
        if let Some(ch) = line.chars().next().filter(|c| *c == '`' || *c == '~') {
            let count = line.chars().take_while(|c| *c == ch).count();
            if count >= 3 {
                fence = Some((ch, count));
                continue;
            }
        }
        let body = line.trim_start_matches(['>', ' ', '\t']);
        let lower = body.to_ascii_lowercase();
        if let Some(at) = lower.find("<video") {
            let rest = &body[at..];
            let next_ok = rest
                .as_bytes()
                .get(6)
                .is_some_and(|b| b.is_ascii_whitespace() || *b == b'>' || *b == b'/');
            if next_ok && attr_value(rest, "data-ff-id").is_some_and(|v| !v.trim().is_empty()) {
                return true;
            }
        }
    }
    false
}

/// 旧条目零迁移兼容：当条目有 `effective_videos()` 但正文未包含 `<video data-ff-id=` 时，
/// 生成自动前置的 `<video data-ff-id="v0"></video>\n\n`（仅用于展示串，不改动磁盘正文）。
pub(crate) fn legacy_video_prefix(item: &Item, markdown: &str) -> String {
    let videos = item.effective_videos();
    if videos.is_empty() || has_inline_ff_video(markdown) {
        return String::new();
    }
    let mut out = String::new();
    for video in &videos {
        out.push_str("<video data-ff-id=\"");
        out.push_str(&video.id);
        out.push_str("\"></video>\n\n");
    }
    out
}

/// 计算原位视频块固定高度（防跳动 + 竖屏视频装进一屏 + 全比例零黑边）。
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn video_block_height(
    width: u32,
    height: u32,
    content_w: f32,
    viewport_h: f32,
    scroll_h: Option<f32>,
) -> f32 {
    crate::ui::video::inline_video_box(width, height, content_w, viewport_h, scroll_h).1
}

/// 解析视频专属本地封面（绝不串用文章配图 `item.cover`；旧单槽 `v0` 由 `effective_videos()` 自带 `poster`）。
pub(crate) fn resolve_video_poster_path(
    dir: Option<&Path>,
    video: Option<&ItemVideo>,
    poster_attr: Option<&str>,
) -> Option<PathBuf> {
    let dir = dir?;
    let rel = video
        .and_then(|v| v.poster.as_deref())
        .or(poster_attr)
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.contains("://") && !s.starts_with("//"))?;
    let path = crate::reader_frames::safe_local_join(dir, rel)?;
    if !path.is_file() {
        return None;
    }
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    if crate::is_animated_ext(ext) {
        return None;
    }
    Some(path)
}

/// 从条目内任意文件路径向上查找含 `item.json` 的条目根目录（供无封面纯视频补齐 `clip.dir`）。
pub(crate) fn item_dir_from_file(path: &Path) -> Option<PathBuf> {
    let mut cur = path.parent();
    while let Some(dir) = cur {
        if dir.join("item.json").is_file() {
            return Some(dir.to_path_buf());
        }
        cur = dir.parent();
    }
    None
}

/// 推导视频播放协议挂载根 `files/` 目录：优先用 `dir/files`，`clip.dir` 缺失时从视频路径反推。
pub(crate) fn files_root_for_video_file(dir: Option<&Path>, abs_file: &Path) -> Option<PathBuf> {
    if let Some(files) = dir.map(|d| d.join("files")).filter(|p| p.is_dir()) {
        return Some(files);
    }
    if let Some(derived) = item_dir_from_file(abs_file) {
        let files = derived.join("files");
        if files.is_dir() {
            return Some(files);
        }
    }
    abs_file
        .parent()
        .filter(|p| p.is_dir())
        .map(Path::to_path_buf)
}

/// 解析视频块对应的本地可播绝对路径：
/// 优先按 `dir + video.file` 解析；旧单槽 `v0`（或无 `item.videos` 的历史条目）在 `dir`/`video.file`
/// 缺失时回退兼容 `clip.video.file`，确保无封面纯视频与历史缺字段条目下完即可原位播放。
pub(crate) fn resolve_playable_video_file(
    dir: Option<&Path>,
    item: &Item,
    video: &ItemVideo,
    clip_video: Option<&crate::bg::ReaderVideoState>,
) -> Option<PathBuf> {
    if let (Some(d), Some(rel)) = (dir, video.file.as_deref())
        && let Some(abs) = crate::reader_frames::safe_local_join(d, rel)
        && abs.is_file()
    {
        return Some(abs);
    }
    let is_legacy_slot = video.id == "v0" || item.videos.is_empty();
    if is_legacy_slot {
        return clip_video
            .filter(|v| v.ready)
            .and_then(|v| v.file.as_ref())
            .filter(|p| p.is_file())
            .cloned();
    }
    None
}

/// 视频右下角时长 / GIF 角标文案。
pub(crate) fn video_duration_badge(video: &ItemVideo) -> Option<String> {
    if video.is_gif {
        return Some("GIF".to_string());
    }
    if video.duration_ms == 0 {
        return None;
    }
    let total = video.duration_ms / 1000;
    let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
    if h > 0 {
        Some(format!("{h}:{m:02}:{s:02}"))
    } else {
        Some(format!("{m}:{s:02}"))
    }
}

/// 正文原位交互视频块插件：静态解析 `<video data-ff-id="…">`，渲染期读取实时 `AppView` 状态。
pub(crate) struct VideoBlockPlugin {
    weak: WeakEntity<AppView>,
    content_w: f32,
}

impl VideoBlockPlugin {
    pub(crate) fn new(weak: WeakEntity<AppView>, content_w: f32) -> Self {
        Self { weak, content_w }
    }
}

struct LiveVideoSnapshot {
    palette: crate::palette::Palette,
    item_id: ItemId,
    video: ItemVideo,
    source_url: Option<String>,
    failure_source_url: Option<String>,
    poster_path: Option<PathBuf>,
    ready_file: Option<PathBuf>,
    download: Option<(Option<u64>, &'static str, bool, u64, Option<u64>, Option<u64>)>,
    failure: Option<String>,
    play_error: Option<crate::state::video::InlinePlayError>,
    action: InlineBlockAction,
    is_first_video: bool,
    is_active: bool,
    block_w: f32,
    block_h: f32,
    ratio_tag: &'static str,
    webview_state: SnapshotState,
    video_probe: std::rc::Rc<std::cell::Cell<VideoViewportProbe>>,
    paint_gen: u64,
}

impl MarkdownPlugin for VideoBlockPlugin {
    fn name(&self) -> &str {
        VIDEO_BLOCK_NAME
    }

    fn is_block(&self) -> bool {
        true
    }

    fn parse(
        &self,
        node: &markdown_ast::Node,
        cx: &MarkdownParseContext<'_>,
    ) -> Option<MarkdownNode> {
        let data = parse_video_block_node(node)?;
        let source = cx.node_source(node)?.to_string();
        Some(
            MarkdownNode::new(VIDEO_BLOCK_NAME, data)
                .text(crate::i18n::t("[视频]").to_string())
                .markdown(source),
        )
    }

    fn render(&self, node: &MarkdownNode, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(data) = node.data::<VideoBlockData>() else {
            return div().into_any_element();
        };
        let Some(app_entity) = self.weak.upgrade() else {
            return div().into_any_element();
        };
        let snap = {
            let app = app_entity.read(cx);
            let Some(clip) = app.clip_reader.as_ref() else {
                return div().into_any_element();
            };
            let Some(item) = clip.item.as_ref() else {
                return div().into_any_element();
            };
            let item_id = item.id.clone();
            let dir = clip.dir.as_deref();
            let videos = item.effective_videos();
            let first_video_id = videos.first().map(|v| v.id.clone());
            let video = videos
                .into_iter()
                .find(|v| v.id == data.video_id)
                .unwrap_or_else(|| ItemVideo {
                    id: data.video_id.clone(),
                    page_url: item.source_url.clone().unwrap_or_default(),
                    ..Default::default()
                });
            let is_first_video = first_video_id.as_deref() == Some(video.id.as_str());
            let poster_path =
                resolve_video_poster_path(dir, Some(&video), data.poster_attr.as_deref());
            let ready_file =
                resolve_playable_video_file(dir, item, &video, clip.video.as_ref());
            let action = inline_block_action(ready_file.is_some(), &video);
            let source_url = crate::ui::reader_video_online::open_page_url(
                &video.page_url,
                item.source_url.as_deref(),
            );
            let failure_source_url = failure_source_page_url(
                &video.page_url, video.media_url.as_deref(), item.source_url.as_deref());
            let download = app
                .video
                .download_for(&item_id, &video.id, is_first_video)
                .map(|dl| {
                    (
                        dl.percent(),
                        dl.phase,
                        dl.cancelling,
                        dl.downloaded,
                        dl.total,
                        dl.speed_bps,
                    )
                });
            let failure = app
                .video
                .failure_for(&item_id, &video.id, is_first_video)
                .map(str::to_string);
            let play_error = app
                .video
                .inline_play_error_for(&item_id, &video.id)
                .filter(|error| !(error.online && ready_file.is_some()))
                .cloned();
            let is_active = app.video.lightbox.is_none()
                && app
                    .video
                    .active_video
                    .as_ref()
                    .is_some_and(|(aid, vid)| aid == &item_id && vid == &video.id);
            let scroll_h = {
                let s = app.video.scroll_rect_probe.get();
                (s.size.1 > 220.0).then_some(s.size.1)
            };
            let (mut eff_w, mut eff_h) = app
                .video
                .probed_dims
                .get(&(item_id.clone(), video.id.clone()))
                .copied()
                .unwrap_or((video.width, video.height));
            if (eff_w == 0 || eff_h == 0)
                && let Some(p_path) = poster_path.as_deref()
                && let Some((pw, ph)) = crate::ui::video::probe_poster_dimensions(p_path)
            {
                eff_w = pw;
                eff_h = ph;
            }
            let (block_w, block_h) = crate::ui::video::inline_video_box(
                eff_w,
                eff_h,
                self.content_w,
                app.viewport_h,
                scroll_h,
            );
            let ratio_tag = crate::ui::video::aspect_label(eff_w, eff_h);
            LiveVideoSnapshot {
                palette: app.palette,
                item_id,
                video,
                source_url,
                failure_source_url,
                poster_path,
                ready_file,
                download,
                failure,
                play_error,
                action,
                is_first_video,
                is_active,
                block_w,
                block_h,
                ratio_tag,
                webview_state: app.snapshot_webview.state(),
                video_probe: app.video.video_rect_probe.clone(),
                paint_gen: app.video.paint_gen,
            }
        };
        render_video_block(snap, self.weak.clone(), window)
    }
}

fn render_video_block(
    snap: LiveVideoSnapshot,
    weak: WeakEntity<AppView>,
    window: &mut Window,
) -> AnyElement {
    let p = snap.palette;
    let item_id = snap.item_id;
    let vid = snap.video.id.clone();
    let ready = snap.ready_file.is_some();
    let playable = ready || matches!(snap.action, InlineBlockAction::OnlinePlay);
    let badge = video_duration_badge(&snap.video);

    // 全比例严格贴合容器（零黑边：16:9 / 21:9 贴满列宽，9:16 竖屏限高居中），全平台干脆直角。
    let (weak_rclick, rcid, rcvid, rc_first) =
        (weak.clone(), item_id.clone(), vid.clone(), snap.is_first_video);
    let mut stage = div()
        .id(ElementId::Name(format!("rv:stage:{item_id}:{vid}").into()))
        .w(px(snap.block_w))
        .max_w_full()
        .h(px(snap.block_h))
        .relative()
        .bg(rgb(0x0E1014))
        .border_1()
        .border_color(p.card_border)
        .overflow_hidden()
        .on_mouse_down(MouseButton::Right, move |ev: &MouseDownEvent, _, cx| {
            cx.stop_propagation();
            let pos = ev.position;
            let _ = weak_rclick.update(cx, |app, cx| {
                app.open_inline_video_context_menu(
                    rcid.clone(),
                    rcvid.clone(),
                    rc_first,
                    pos,
                    cx,
                );
            });
        });

    // 底层：该视频专属高清封面；无封面时用纯深色底（绝对定位且不画居中摄像机图标，避免与播放圆圈重叠或挤飞探针）。
    if let Some(poster) = snap.poster_path.clone() {
        stage = stage.child(
            img(poster)
                .absolute()
                .inset_0()
                .size_full()
                .object_fit(ObjectFit::Contain),
        );
    } else {
        stage = stage.child(div().absolute().inset_0().size_full().bg(rgb(0x14161B)));
    }

    if snap.is_active && playable && crate::snapshot_webview::video_webview_supported() {
        // 播放态：绝对定位 canvas 探针每帧上报活跃视频矩形 + 帧号，宿主原位对齐原生 WebView。
        let probe_sink = snap.video_probe;
        let paint_gen = snap.paint_gen;
        let scale = window.scale_factor();
        let probe = canvas(
            move |bounds, window, _cx| {
                let prev = probe_sink.get();
                let next = VideoViewportProbe {
                    origin: (bounds.origin.x.as_f32(), bounds.origin.y.as_f32()),
                    size: (bounds.size.width.as_f32(), bounds.size.height.as_f32()),
                    scale,
                    paint_gen,
                };
                let geom_changed = prev.origin != next.origin
                    || prev.size != next.size
                    || prev.scale != next.scale
                    || prev.paint_gen == 0;
                probe_sink.set(next);
                if geom_changed {
                    window.request_animation_frame();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
        .size_full();
        stage = stage.child(probe);
        match snap.webview_state {
            SnapshotState::Ready => {}
            SnapshotState::Creating | SnapshotState::Idle => {
                stage = stage.child(scrim_pill(crate::i18n::t("正在准备播放器…")));
            }
            SnapshotState::Failed(msg) => {
                stage = stage.child(inline_error_overlay(
                    &crate::i18n::tf("无法内嵌播放：{msg}", &[("msg", format!("{}", msg))]),
                    snap.ready_file.clone(),
                    &item_id,
                    &vid,
                    p.accent,
                    weak.clone(),
                ));
            }
        }
    } else if let Some(error) = snap.play_error.clone() {
        if error.online {
            stage = stage.child(
                crate::ui::reader_video_online::render_online_error_overlay(
                    &error,
                    &item_id,
                    &vid,
                    snap.source_url.clone(),
                    p.accent,
                    weak.clone(),
                ),
            );
        } else {
            stage = stage.child(inline_error_overlay(
                &crate::i18n::tf("无法内嵌播放：{msg}", &[("msg", error.message)]),
                snap.ready_file.clone(),
                &item_id,
                &vid,
                p.accent,
                weak.clone(),
            ));
        }
    } else if let Some((pct, phase, cancelling, downloaded, total, speed_bps)) = snap.download {
        // 下载态：原位封面叠加平滑进度条 + 四阶段/网速文案 + 取消按钮。
        let status = crate::video_intake::video_download_status_text(
            phase,
            cancelling,
            downloaded,
            total,
            speed_bps,
        );
        let fill_w = match pct {
            Some(v) => (220.0 * (v as f32 / 100.0)).clamp(6.0, 220.0),
            None => 44.0,
        };
        let mut card = v_flex()
            .px(px(18.)).py(px(14.)).bg(hsla(0., 0., 0., 0.72))
            .items_center().justify_center().gap(px(10.))
            .child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(hsla(0., 0., 1., 0.95)).child(status))
            .child(div().w(px(220.)).h(px(4.)).bg(hsla(0., 0., 1., 0.22)).overflow_hidden()
                .child(div().h_full().w(px(fill_w)).bg(p.accent)));
        if !cancelling {
            let (weak_cancel, cid, cvid, is_first) = (weak.clone(), item_id.clone(), vid.clone(), snap.is_first_video);
            card = card.child(
                div().id(ElementId::Name(format!("rv:cancel:{cid}:{cvid}").into()))
                    .px(px(12.)).h(px(26.)).rounded(px(RADIUS_CONTROL))
                    .bg(hsla(0., 0., 1., 0.14)).border_1().border_color(hsla(0., 0., 1., 0.22))
                    .hover(|s| s.bg(hsla(0., 0., 1., 0.24)))
                    .flex().items_center().justify_center().cursor_pointer()
                    .text_size(px(11.5)).text_color(hsla(0., 0., 1., 0.92)).child(crate::i18n::t("取消"))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, _, cx| {
                        let _ = weak_cancel.update(cx, |app, cx| app.cancel_video_download_at(&cid, &cvid, is_first, cx));
                    }),
            );
        }
        stage = stage.child(v_flex().absolute().inset_0().items_center().justify_center().child(card));
    } else {
        // 静息态：点击居中按钮或整个视频画面均可激活；本地优先，其次点播在线，无直链保留原下载入口。
        let weak_act = weak.clone();
        let aid = item_id.clone();
        let avid = vid.clone();
        let ready_file_for_fallback = snap.ready_file.clone();
        let action = snap.action.clone();
        let online = matches!(action, InlineBlockAction::OnlinePlay);
        let stage_group: SharedString = format!("rv:grp:{aid}:{avid}").into();
        let hint_text = if ready {
            None
        } else if online {
            Some(crate::i18n::t("在线播放").to_string())
        } else {
            let size_part = snap
                .video
                .expected_bytes
                .filter(|b| *b > 0)
                .map(|b| format!(" · {}", crate::video_intake::bytes_label(b)))
                .unwrap_or_default();
            Some(crate::i18n::tf("下载并播放{size_part}", &[("size_part", format!("{}", size_part))]))
        };
        let circle_btn = div()
            .w(px(56.)).h(px(56.)).rounded(px(28.))
            .bg(hsla(0., 0., 0., 0.64)).border_1().border_color(hsla(0., 0., 1., 0.24))
            .group_hover(stage_group.clone(), |s| s.bg(hsla(0., 0., 0., 0.82)))
            .flex().items_center().justify_center()
            .child(if ready || online {
                div().pl(px(2.)).child(icon_el(IconName::Play, 22., hsla(0., 0., 1., 0.96)))
            } else {
                div().child(icon_el(IconName::Download, 21., hsla(0., 0., 1., 0.96)))
            });
        let mut center = v_flex().absolute().inset_0().items_center().justify_center().gap(px(8.)).child(circle_btn);
        if let Some(hint) = hint_text {
            center = center.child(
                div().px(px(10.)).py(px(3.)).bg(hsla(0., 0., 0., 0.60))
                    .text_size(px(11.5)).text_color(hsla(0., 0., 1., 0.92)).child(hint),
            );
        }
        stage = stage
            .cursor_pointer()
            .group(stage_group)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                let click_action = action.clone();
                let _ = weak_act.update(cx, |app, cx| match click_action {
                    InlineBlockAction::LocalPlay => {
                        if crate::snapshot_webview::video_webview_supported() {
                            app.activate_inline_video(aid.clone(), avid.clone(), cx);
                        } else if let Some(path) = ready_file_for_fallback.clone() {
                            app.bg.send(Job::OpenPath(path));
                            cx.notify();
                        }
                    }
                    InlineBlockAction::OnlinePlay => {
                        app.activate_inline_video(aid.clone(), avid.clone(), cx);
                    }
                    InlineBlockAction::DownloadOnly => {
                        app.start_video_download_at(aid.clone(), Some(avid.clone()), false, true, cx);
                    }
                });
            })
            .child(center);
        if let Some(badge_text) = badge {
            stage = stage.child(
                div().absolute().right(px(8.)).bottom(px(8.)).px(px(6.)).py(px(2.))
                    .bg(hsla(0., 0., 0., 0.68)).text_size(px(11.)).font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(0., 0., 1., 0.94)).child(badge_text),
            );
        }
    }

    let mut wrapper = v_flex().w_full().my(px(6.)).gap(px(6.)).items_center().child(stage);

    match &snap.action {
        InlineBlockAction::OnlinePlay if snap.download.is_none() => {
            wrapper = wrapper.child(crate::ui::reader_video_online::render_online_download_row(
                p, weak.clone(), item_id.clone(), vid.clone(), snap.is_first_video, snap.video.expected_bytes,
            ));
        }
        InlineBlockAction::DownloadOnly => {
            wrapper = wrapper.child(crate::ui::reader_video_online::render_no_direct_link_row(
                p, weak.clone(), item_id.clone(), vid.clone(),
                crate::ui::reader_video_online::no_direct_link_hint(&snap.video), snap.source_url.clone(),
            ));
        }
        _ => {}
    }

    // 已下载时在视频下方提供轻量控制行（放大 / 菜单，位于原生 WebView 矩形之外，不穿透、不抢戏）。
    if let Some(file_path) = snap.ready_file {
        wrapper = wrapper.child(crate::ui::video::inline_chrome::render_ready_bar(
            p,
            &item_id,
            &vid,
            snap.is_first_video,
            snap.video.bytes,
            snap.ratio_tag,
            snap.is_active,
            snap.block_w,
            file_path,
            weak.clone(),
        ));
    }

    // 失败提示留在视频块下方并附带一键重试。
    if let Some(reason) = snap.failure {
        let weak_retry = weak.clone();
        let rid = item_id.clone();
        let rvid = vid.clone();
        let mut err_row = h_flex()
            .w_full().px(px(10.)).py(px(7.)).gap(px(8.)).items_center().justify_between()
            .bg(alpha_mul(p.danger, if p.is_dark { 0.14 } else { 0.08 }))
            .text_size(px(12.)).text_color(p.danger)
            .child(div().flex_1().min_w(px(0.)).child(reason.clone()))
            .child(
                div().id(ElementId::Name(format!("rv:retry:{rid}:{rvid}").into()))
                    .flex_shrink_0().cursor_pointer().font_weight(FontWeight::MEDIUM)
                    .hover(|s| s.underline()).child(crate::i18n::t("重试"))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, _, cx| {
                        let _ = weak_retry.update(cx, |app, cx| {
                            app.start_video_download_at(rid.clone(), Some(rvid.clone()), false, true, cx);
                        });
                    }),
            );
        if failure_row_offers_source_page(&reason) && let Some(url) = snap.failure_source_url {
            let weak_open = weak;
            err_row = err_row.child(
                div().id(ElementId::Name(format!("rv:src:{item_id}:{vid}").into()))
                    .flex_shrink_0().cursor_pointer().hover(|s| s.underline()).child(crate::i18n::t("打开原网页"))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, _, cx| {
                        let _ = weak_open.update(cx, |app, cx| {
                            app.bg.send(Job::OpenUrl(url.clone()));
                            cx.notify();
                        });
                    }),
            );
        }
        wrapper = wrapper.child(err_row);
    }

    wrapper.into_any_element()
}

fn scrim_pill(text: &str) -> Div {
    div()
        .absolute().inset_0().flex().items_center().justify_center().p(px(16.))
        .child(
            div().px(px(12.)).py(px(6.)).bg(hsla(0., 0., 0., 0.56))
                .text_size(px(12.5)).text_color(hsla(0., 0., 1., 0.94)).child(text.to_string()),
        )
}

fn inline_error_overlay(
    text: &str,
    file_path: Option<PathBuf>,
    item_id: &str,
    vid: &str,
    accent: Hsla,
    weak: WeakEntity<AppView>,
) -> Div {
    let mut actions = h_flex().items_center().gap(px(8.));
    if let Some(path) = file_path {
        let weak_sys = weak.clone();
        actions = actions.child(
            div()
                .id(ElementId::Name(format!("rv:errsys:{item_id}:{vid}").into()))
                .px(px(12.)).h(px(28.)).rounded(px(RADIUS_CONTROL)).bg(accent)
                .hover(|s| s.opacity(0.9)).flex().items_center().justify_center()
                .cursor_pointer().text_size(px(12.)).font_weight(FontWeight::MEDIUM)
                .text_color(white()).child(crate::i18n::t("用系统播放器打开"))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, _, cx| {
                    let _ = weak_sys.update(cx, |app, cx| {
                        app.bg.send(Job::OpenPath(path.clone()));
                        cx.notify();
                    });
                }),
        );
    }
    actions = actions.child(
        div()
            .id(ElementId::Name(format!("rv:errclose:{item_id}:{vid}").into()))
            .px(px(10.)).h(px(28.)).rounded(px(RADIUS_CONTROL))
            .bg(hsla(0., 0., 1., 0.14)).hover(|s| s.bg(hsla(0., 0., 1., 0.24)))
            .flex().items_center().justify_center().cursor_pointer()
            .text_size(px(12.)).text_color(hsla(0., 0., 1., 0.90)).child(crate::i18n::t("关闭"))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, cx| {
                let _ = weak.update(cx, |app, cx| {
                    app.video.deactivate_video();
                    app.video.clear_inline_play_error();
                    app.notify_reader_text_view(cx);
                    cx.notify();
                });
            }),
    );
    v_flex()
        .absolute().inset_0().items_center().justify_center().p(px(16.))
        .child(
            v_flex().max_w(px(360.)).px(px(16.)).py(px(12.)).gap(px(10.))
                .items_center().bg(hsla(0., 0., 0., 0.78))
                .child(div().text_size(px(12.5)).text_color(hsla(0., 0., 1., 0.95)).child(text.to_string()))
                .child(actions),
        )
}

#[cfg(test)]
#[path = "../../tests/unit/reader_inline_video_tests.rs"]
mod tests;
