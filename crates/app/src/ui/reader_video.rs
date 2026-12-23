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
use crate::palette::RADIUS_CONTROL;
use crate::platform::webview::{SnapshotState, VideoViewportProbe};
use crate::ui::reader_blocks::{attr_value, outside_text_empty};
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
    for (index, video) in videos.iter().enumerate() {
        let tag = format!("<video data-ff-id=\"{}\"></video>", video.id);
        if index == 0 {
            out.push_str(&tag);
        } else {
            out.push_str(&crate::ui::reader_pane::hidden_blocks::hidden_video_comment(&tag));
        }
        out.push_str("\n\n");
    }
    out
}

/// 计算原位视频块固定高度（防跳动 + 竖屏视频装进一屏 + 物理像素贴合）。
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn video_block_height(
    width: u32,
    height: u32,
    content_w: f32,
    viewport_h: f32,
    scroll_h: Option<f32>,
    scale: f32,
) -> f32 {
    crate::ui::video::inline_video_box(width, height, content_w, viewport_h, scroll_h, scale).1
}

/// 解析视频专属本地封面（绝不串用文章配图 `item.cover`；旧单槽 `v0` 由 `effective_videos()` 自带 `poster`）。
///
/// 按真实文件头嗅探放行静态 `.webp/.avif`；真动图/Unknown 不直连原件（另由
/// [`crate::ui::video::poster::resolve_video_poster_for_item`] 回退静态首帧缩略图）。
pub(crate) fn resolve_video_poster_path(
    dir: Option<&Path>,
    video: Option<&ItemVideo>,
    poster_attr: Option<&str>,
) -> Option<PathBuf> {
    crate::ui::video::poster::resolve_video_specific_poster(dir, video, poster_attr)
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
    let playable = |path: &Path| {
        path.is_file() && std::fs::metadata(path).is_ok_and(|meta| meta.len() > 0)
    };
    if let (Some(d), Some(rel)) = (dir, video.file.as_deref())
        && let Some(abs) = crate::reader_frames::safe_local_join(d, rel)
        && playable(&abs)
    {
        return Some(abs);
    }
    let is_legacy_slot = video.id == "v0" || item.videos.is_empty();
    if is_legacy_slot {
        return clip_video
            .filter(|v| v.ready)
            .and_then(|v| v.file.as_ref())
            .filter(|p| playable(p))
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
    embedded: bool,
}

impl VideoBlockPlugin {
    pub(crate) fn new(weak: WeakEntity<AppView>, content_w: f32) -> Self {
        Self { weak, content_w, embedded: false }
    }

    /// 连续视频组内嵌实例：外层统一 12px 间距，不再叠加单块上下外边距。
    pub(crate) fn for_group(weak: WeakEntity<AppView>, content_w: f32) -> Self {
        Self { weak, content_w, embedded: true }
    }
}

struct LiveVideoSnapshot {
    palette: crate::palette::Palette,
    item_id: ItemId,
    video: ItemVideo,
    poster_path: Option<PathBuf>,
    ready_file: Option<PathBuf>,
    download: Option<(Option<u64>, &'static str, bool, u64, Option<u64>, Option<u64>)>,
    failure: Option<String>,
    play_error: Option<String>,
    is_first_video: bool,
    is_active: bool,
    block_w: f32,
    block_h: f32,
    ratio_tag: &'static str,
    webview_state: SnapshotState,
    video_probe: std::rc::Rc<std::cell::Cell<VideoViewportProbe>>,
    paint_gen: u64,
    notes_bar: crate::ui::media_notes::VideoNotesBarModel,
    bar_bounds: std::rc::Rc<std::cell::Cell<Option<crate::ui::image_viewer::ViewerRect>>>,
    rail_bounds: std::rc::Rc<std::cell::Cell<Option<crate::ui::image_viewer::ViewerRect>>>,
    stopped: bool,
    completed_record: bool,
    source_url_for_error: Option<String>,
    muted: bool,
    volume: u8,
    supported: bool,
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
        let scale = window.scale_factor();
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
            let cached_thumb = app
                .library
                .thumbs
                .peek(&item_id, 1024)
                .or_else(|| app.library.thumbs.peek(&item_id, 512));
            let poster_path = crate::ui::video::poster::resolve_video_poster_for_item(
                dir,
                Some(item),
                Some(&video),
                data.poster_attr.as_deref(),
                cached_thumb.as_deref(),
            );
            let ready_file =
                resolve_playable_video_file(dir, item, &video, clip.video.as_ref());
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
                .map(str::to_string);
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
                scale,
            );
            let ratio_tag = crate::ui::video::aspect_label(eff_w, eff_h);
            let note_target = crate::state::media_notes::MediaNoteTarget::video(
                item_id.clone(),
                video.id.clone(),
            );
            let notes_bar = app.media_notes_video_bar_model(
                &note_target,
                block_w,
                video.duration_ms,
            );
            let stopped = app.video.stopped_for(&item_id, &video.id, is_first_video);
            let completed_record = app.video.done_for(&item_id, &video.id, is_first_video);
            let source_url_for_error = if failure.is_some() {
                app.resolve_video_source_url(&item_id, &video.id)
            } else {
                None
            };
            let muted = app.settings.video_muted;
            let volume = app.settings.video_volume;
            LiveVideoSnapshot {
                palette: app.palette,
                item_id,
                video,
                poster_path,
                ready_file,
                download,
                failure,
                play_error,
                is_first_video,
                is_active,
                block_w,
                block_h,
                ratio_tag,
                webview_state: app.snapshot_webview.state(),
                video_probe: app.video.video_rect_probe.clone(),
                paint_gen: app.video.paint_gen,
                notes_bar,
                bar_bounds: app.media_notes.bar_bounds.clone(),
                rail_bounds: app.media_notes.rail_bounds.clone(),
                stopped,
                completed_record,
                source_url_for_error,
                muted,
                volume,
                supported: crate::snapshot_webview::video_webview_supported(),
            }
        };
        render_video_block(snap, self.weak.clone(), window, self.embedded)
    }
}

fn render_video_block(
    snap: LiveVideoSnapshot,
    weak: WeakEntity<AppView>,
    window: &mut Window,
    embedded: bool,
) -> AnyElement {
    let p = snap.palette;
    let item_id = snap.item_id;
    let vid = snap.video.id.clone();
    let ready = snap.ready_file.is_some();
    let supported = snap.supported;

    // 全比例严格贴合容器（零黑边：16:9 / 21:9 贴满列宽，9:16 竖屏限高居中）。
    let (weak_rclick, rcid, rcvid, rc_first) =
        (weak.clone(), item_id.clone(), vid.clone(), snap.is_first_video);

    // 视频承载面统一方角策略：GPUI 舞台与原生 WebView 都不做圆角（单一真相源）。
    // 不给舞台套边框，否则会挤掉两像素宽度，破坏按视频比例算出的尺寸。
    let playing_inline = snap.is_active && ready && supported;
    let mut block = v_flex().w(px(snap.block_w)).max_w_full();

    let mut stage = div()
        .id(ElementId::Name(format!("rv:stage:{item_id}:{vid}").into()))
        .relative()
        .w_full()
        .h(px(snap.block_h))
        // 原生首帧到达前和子像素边缘都露出同一块静息舞台。
        .bg(crate::palette::inline_video_stage())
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

    // 底层：该视频专属高清封面；无封面时用纯深色底。
    if let Some(poster) = snap.poster_path.clone() {
        stage = stage.child(
            img(poster)
                .absolute()
                .inset_0()
                .size_full()
                .object_fit(ObjectFit::Cover),
        );
    }

    if playing_inline {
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
    } else if let Some(msg) = snap.play_error.clone() {
        stage = stage.child(inline_error_overlay(
            &crate::i18n::tf("无法内嵌播放：{msg}", &[("msg", msg)]),
            snap.ready_file.clone(),
            &item_id,
            &vid,
            p.accent,
            weak.clone(),
        ));
    } else {
        // 静息态：居中 46px 圆形播放键（对应主稿 `.movie>button`）；未下载时点击发起真实下载。
        let weak_act = weak.clone();
        let aid = item_id.clone();
        let avid = vid.clone();
        let ready_file_for_fallback = snap.ready_file.clone();
        let stage_group: SharedString = format!("rv:grp:{aid}:{avid}").into();
        let circle_btn = if ready {
            div()
                .w(px(46.)).h(px(46.)).rounded(px(23.))
                .bg(hsla(0., 0., 0., 0.53)).border_1().border_color(hsla(0., 0., 1., 0.20))
                .group_hover(stage_group.clone(), |s| s.bg(hsla(0., 0., 0., 0.74)))
                .flex().items_center().justify_center()
                .child(div().pl(px(2.)).child(icon_el(IconName::Play, 23., hsla(0., 0., 1., 0.96))))
                .into_any_element()
        } else {
            // 按需下载：明确标注「离线下载」，点击才按需落盘。
            crate::ui::video::offline_pill::render_offline_download_pill(stage_group.clone())
        };
        let center = v_flex()
            .absolute().inset_0().items_center().justify_center().child(circle_btn);
        stage = stage
            .cursor_pointer()
            .group(stage_group)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                let _ = weak_act.update(cx, |app, cx| {
                    if ready {
                        if crate::snapshot_webview::video_webview_supported() {
                            app.activate_inline_video(aid.clone(), avid.clone(), cx);
                        } else if let Some(path) = ready_file_for_fallback.clone() {
                            app.bg.send(Job::OpenPath(path));
                            cx.notify();
                        }
                    } else {
                        app.start_video_download_at(aid.clone(), Some(avid.clone()), false, true, cx);
                    }
                });
            })
            .child(center);
    }

    // 播放中：底部整行统一宿主控制条（播放/暂停、时间、进度轨+笔记刻度、音量、放大、记一笔、笔记面板）。
    if playing_inline {
        let host_bar = crate::ui::video::inline_chrome::render_video_host_bar(
            p,
            crate::ui::video::inline_chrome::VideoHostBarModel {
                notes: snap.notes_bar,
                item_id: item_id.clone(),
                video_id: vid.clone(),
                id_prefix: format!("rvctl:{item_id}:{vid}"),
                ready,
                active: snap.is_active,
                in_lightbox: false,
                supported,
                show_maximize: true,
                muted: snap.muted,
                volume: snap.volume,
                skin: crate::ui::video::inline_chrome::VideoBarSkin::Attached,
                bar_bounds: snap.bar_bounds.clone(),
                rail_bounds: snap.rail_bounds.clone(),
            },
            weak.clone(),
        );
        block = block.child(stage).child(host_bar);
    } else {
        block = block.child(stage);
    }

    let mut wrapper = v_flex().w_full().gap(px(2.)).items_center();
    if !embedded {
        // 独立视频块保留紧凑上下间距；组内由 12px 纵向 gap 统一控制。
        wrapper = wrapper.my(px(crate::ui::metrics::SPACE_8));
    }
    wrapper = wrapper.child(block);

    // 原位状态行：正在下载 / 失败（登录、失效、网络）/ 已中断 / 下载完成。
    use crate::ui::video::task_ui::InlineVideoStatusModel;
    let status_model = if let Some((_pct, phase, cancelling, downloaded, total, _speed)) =
        snap.download
    {
        Some(InlineVideoStatusModel::Working {
            downloaded,
            total,
            phase,
            cancelling,
        })
    } else if let Some(reason) = snap.failure.clone() {
        Some(InlineVideoStatusModel::Failed {
            reason,
            source_url: snap.source_url_for_error.clone(),
        })
    } else if snap.stopped {
        Some(InlineVideoStatusModel::Stopped)
    } else if crate::ui::video::labels::done_status_visible(snap.completed_record, ready) {
        Some(InlineVideoStatusModel::Done {
            file: snap.ready_file.clone(),
        })
    } else {
        None
    };
    if let Some(model) = status_model {
        wrapper = wrapper.child(crate::ui::video::task_ui::render_inline_video_status_row(
            p,
            model,
            &item_id,
            &vid,
            snap.is_first_video,
            snap.block_w,
            weak.clone(),
        ));
    }

    // 静息态（未播放）：保留原视频下方的比例/体积/`···` 信息行，绝不叠第二条控制条。
    if ready && !playing_inline {
        wrapper = wrapper.child(crate::ui::video::inline_chrome::render_idle_video_info_bar(
            p,
            &item_id,
            &vid,
            snap.is_first_video,
            snap.video.bytes,
            snap.ratio_tag,
            snap.block_w,
            weak.clone(),
        ));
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
