//! Quiet 图库视图：只读浏览 Quiet 库内的图片，按文档分组；点图看单图灯箱，单张导入图库。
//!
//! 扫描、分组与增量缓存都在 `fullfold_core::quiet_gallery` 与后台线程完成；
//! 这里只负责排版、缩略图请求与交互。不做轮询：启动时与手动刷新触发扫描。

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;

use fullfold_core::quiet_gallery::{QuietGallery, QuietImage};

use crate::api::FolderId;
use crate::bg::Job;
use crate::palette::{alpha_mul, inner_border_radius};
use crate::ui::metrics;
use crate::ui::widgets::*;
use crate::{AppSpace, AppView, ContextMenu, ContextMenuKind, NavSel, GRID_PAD_X};
use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::component::v_virtual_list;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// 图片卡片边长（正方形，Cover 裁切）；列数按可用宽度自动排。
pub(crate) const QUIET_CARD_W: f32 = 168.0;
const QUIET_CARD_GAP: f32 = 12.0;
/// 组头行与卡片行的行高（虚拟列表用固定行高）。
const QUIET_GROUP_H: f32 = 58.0;
const QUIET_ROW_H: f32 = QUIET_CARD_W + 14.0;

/// Quiet 图库入口的加载阶段；`Hidden` 表示入口整个不出现。
#[derive(Clone, Default)]
pub(crate) enum QuietGalleryPhase {
    #[default]
    Hidden,
    Loading,
    Ready(QuietGallery),
    Error(String),
}

impl QuietGalleryPhase {
    pub(crate) fn visible(&self) -> bool {
        !matches!(self, QuietGalleryPhase::Hidden)
    }

    pub(crate) fn total(&self) -> Option<usize> {
        match self {
            QuietGalleryPhase::Ready(g) => Some(g.total_images),
            _ => None,
        }
    }
}

/// Quiet 图片缩略图缓存：键是（绝对路径, px）。路径型缓存可随时重取，条目超限整体清空。
pub(crate) struct QuietThumbCache {
    entries: HashMap<(PathBuf, u32), PathBuf>,
    pending: HashSet<(PathBuf, u32)>,
    failed: HashSet<(PathBuf, u32)>,
}

const QUIET_THUMB_CAP: usize = 1500;

impl QuietThumbCache {
    pub(crate) fn new() -> Self {
        Self {
            entries: HashMap::new(),
            pending: HashSet::new(),
            failed: HashSet::new(),
        }
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.pending.clear();
        self.failed.clear();
    }

    pub(crate) fn get(&mut self, key: &(PathBuf, u32)) -> Option<PathBuf> {
        self.entries.get(key).cloned()
    }

    pub(crate) fn failed(&self, key: &(PathBuf, u32)) -> bool {
        self.failed.contains(key)
    }

    pub(crate) fn insert(&mut self, key: (PathBuf, u32), path: PathBuf) {
        if self.entries.len() >= QUIET_THUMB_CAP {
            self.entries.clear();
        }
        self.pending.remove(&key);
        self.entries.insert(key, path);
    }

    pub(crate) fn mark_failed(&mut self, key: (PathBuf, u32)) {
        self.pending.remove(&key);
        self.failed.insert(key);
    }

    pub(crate) fn request(&mut self, key: &(PathBuf, u32), bg: &crate::bg::Bg) {
        if self.pending.contains(key) || self.failed.contains(key) {
            return;
        }
        self.pending.insert(key.clone());
        bg.send(Job::QuietThumb {
            source: key.0.clone(),
            px: key.1,
        });
    }

    /// 卡片取图：SVG 交给 GPUI 直接栅格化，其余走核心生成/读取的静态缩略图。
    pub(crate) fn card_thumb(
        &mut self,
        image: &QuietImage,
        root: &std::path::Path,
        bg: &crate::bg::Bg,
    ) -> Option<PathBuf> {
        let abs = image.abs_path(root);
        if image.ext() == "svg" {
            return Some(abs);
        }
        let key = (abs, 512u32);
        if let Some(path) = self.get(&key) {
            return Some(path);
        }
        self.request(&key, bg);
        None
    }
}

/// 虚拟列表行：组头 或 一行卡片（组内起始下标）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum QuietRow {
    GroupHeader { group: usize },
    Cards { group: usize, start: usize },
}

/// 按列数把分组展开成虚拟列表行：每组先一行组头，再按列切卡片行；未归类排在最后。
pub(crate) fn build_quiet_rows(gallery: &QuietGallery, cols: usize) -> Vec<QuietRow> {
    let cols = cols.max(1);
    let mut rows = Vec::new();
    let mut push_group = |group: usize, count: usize, rows: &mut Vec<QuietRow>| {
        if count == 0 {
            return;
        }
        rows.push(QuietRow::GroupHeader { group });
        let mut start = 0;
        while start < count {
            rows.push(QuietRow::Cards { group, start });
            start += cols;
        }
    };
    for (ix, doc) in gallery.groups.iter().enumerate() {
        push_group(ix, doc.images.len(), &mut rows);
    }
    push_group(gallery.groups.len(), gallery.uncategorized.len(), &mut rows);
    rows
}

impl AppView {
    pub(crate) fn quiet_gallery_active(&self) -> bool {
        self.space == AppSpace::Gallery && self.nav == NavSel::QuietGallery
    }

    /// 启动 / 换库 / 手动刷新 / 设置变更后统一走这里：定位 Quiet 库并后台扫描。
    pub(crate) fn request_quiet_gallery(&mut self) {
        if self.lib.is_none() || self.is_fake {
            self.quiet_gallery = QuietGalleryPhase::Hidden;
            self.quiet_gallery_root = None;
            self.quiet_gallery_pending = false;
            return;
        }
        let saved = self
            .settings
            .quiet_gallery_path
            .clone()
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty());
        // 每次请求都重新探一次 CLI 路径（纯文件探测，调用频次极低）：
        // 应用运行中安装/卸载 Quiet 后，手动刷新能立即生效。
        let bin = crate::quiet_cli::find_quiet_bin();
        self.quiet_bin_cache = Some(bin.clone());
        let has_cli = bin.is_some();
        if saved.is_none() && !has_cli {
            self.quiet_gallery = QuietGalleryPhase::Hidden;
            self.quiet_gallery_root = None;
            self.quiet_gallery_pending = false;
            return;
        }
        if !matches!(self.quiet_gallery, QuietGalleryPhase::Ready(_)) {
            self.quiet_gallery = QuietGalleryPhase::Loading;
        }
        self.quiet_gallery_pending = true;
        let Some(lib) = &self.lib else {
            return;
        };
        let cache = fullfold_core::meta_dir(&lib.root)
            .join("cache")
            .join("quiet-gallery.json");
        self.bg.send(Job::QuietGalleryScan {
            saved_path: saved.map(PathBuf::from),
            library_name: self.settings.quiet_library.clone(),
            cache,
        });
    }

    /// 扫描结果落地：重建行模型、复位滚动，入口计数随之更新。
    pub(crate) fn apply_quiet_gallery_scan(
        &mut self,
        result: std::result::Result<Option<crate::bg::QuietGalleryOutcome>, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.quiet_gallery_pending = false;
        match result {
            Ok(Some(outcome)) => {
                self.quiet_gallery_root = Some(outcome.root);
                self.quiet_gallery = QuietGalleryPhase::Ready(outcome.gallery);
                self.quiet_scan_ms = outcome.scan_ms;
                self.quiet_cache_used = outcome.cache_used;
                // 每次扫描落地都清一次缩略图缓存：Quiet 侧图片被替换后手动刷新能立即生效
                //（缓存键不带 mtime，靠清理避免同会话显示旧图）。
                self.quiet_thumbs.clear();
                self.quiet_epoch += 1;
                self.quiet_layout_key = (0, self.quiet_epoch);
                self.quiet_scroll
                    .set_offset(point(px(0.), px(0.)));
            }
            Ok(None) => {
                self.quiet_gallery = QuietGalleryPhase::Hidden;
                self.quiet_gallery_root = None;
                if self.quiet_gallery_active() {
                    self.set_nav(NavSel::All, window, cx);
                }
            }
            Err(message) => {
                self.quiet_gallery_root = None;
                self.quiet_gallery = QuietGalleryPhase::Error(message);
                self.quiet_epoch += 1;
                self.quiet_layout_key = (0, self.quiet_epoch);
            }
        }
        cx.notify();
    }

    /// 缩略图到达 / 失败后重绘。
    pub(crate) fn apply_quiet_thumb(
        &mut self,
        source: PathBuf,
        px: u32,
        path: std::result::Result<PathBuf, String>,
        cx: &mut Context<Self>,
    ) {
        match path {
            Ok(p) => self.quiet_thumbs.insert((source, px), p),
            Err(_) => self.quiet_thumbs.mark_failed((source, px)),
        }
        cx.notify();
    }

    /// 「导入到图库」：走既有外部文件导入管线；`None` 目标 = 收件箱。
    pub(crate) fn import_quiet_image(
        &mut self,
        abs: PathBuf,
        folder: Option<FolderId>,
        cx: &mut Context<Self>,
    ) {
        if self.lib.is_none() {
            return;
        }
        self.start_import_into(vec![crate::api::ImportSource::Paths(vec![abs])], folder);
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    fn quiet_group_len(&self, group: usize) -> usize {
        let QuietGalleryPhase::Ready(g) = &self.quiet_gallery else {
            return 0;
        };
        if group < g.groups.len() {
            g.groups[group].images.len()
        } else {
            g.uncategorized.len()
        }
    }

    fn quiet_rows_for(&self, cols: usize) -> Vec<QuietRow> {
        let QuietGalleryPhase::Ready(gallery) = &self.quiet_gallery else {
            return Vec::new();
        };
        build_quiet_rows(gallery, cols)
    }

    fn sync_quiet_layout(&mut self) {
        let cols = ((((self.content_w - GRID_PAD_X * 2.0) + QUIET_CARD_GAP)
            / (QUIET_CARD_W + QUIET_CARD_GAP))
            .floor() as usize)
            .max(1);
        let key = (cols, self.quiet_epoch);
        if self.quiet_layout_key == key {
            return;
        }
        self.quiet_layout_key = key;
        let rows = self.quiet_rows_for(cols);
        let sizes: Vec<Size<Pixels>> = rows
            .iter()
            .map(|row| match row {
                QuietRow::GroupHeader { .. } => size(px(self.content_w), px(QUIET_GROUP_H)),
                QuietRow::Cards { .. } => size(px(self.content_w), px(QUIET_ROW_H)),
            })
            .collect();
        self.quiet_rows = Rc::new(rows);
        self.quiet_sizes = Rc::new(sizes);
    }

    pub(crate) fn render_quiet_gallery(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        self.sync_quiet_layout();
        let toolbar = self.render_toolbar(window, cx);

        let mut area = v_flex()
            .relative()
            .flex_1()
            .min_w(px(0.))
            .min_h(px(0.))
            .h_full()
            .bg(p.canvas)
            .overflow_hidden();

        let header = self.render_quiet_header(cx);
        let mut body = v_flex()
            .flex_1()
            .min_h(px(0.))
            .pt(px(52.))
            .child(header);

        match &self.quiet_gallery {
            QuietGalleryPhase::Hidden => {
                body = body.child(quiet_center_state(
                    IconName::FolderSearch,
                    "没有可用的 Quiet 库",
                    "安装 Quiet 或在 设置 → 连接 → Quiet 图库 里指定库路径后刷新。",
                    &p,
                ));
            }
            QuietGalleryPhase::Loading => {
                body = body.child(quiet_center_state(
                    IconName::Loader,
                    "正在扫描 Quiet 库…",
                    "只读取库内文档与 .assets 图片，不会写入 Quiet 库。",
                    &p,
                ));
            }
            QuietGalleryPhase::Error(message) => {
                body = body.child(quiet_center_state(
                    IconName::TriangleAlert,
                    "Quiet 图库暂时不可用",
                    message.as_str(),
                    &p,
                ));
            }
            QuietGalleryPhase::Ready(gallery) => {
                if self.quiet_rows.is_empty() {
                    body = body.child(quiet_center_state(
                        IconName::Images,
                        "这个 Quiet 库里还没有图片",
                        "在 Quiet 文档里插入图片后，点右上角刷新。",
                        &p,
                    ));
                } else {
                    let this = cx.entity();
                    let rows = self.quiet_sizes.clone();
                    let list = v_virtual_list(
                        this,
                        "quiet-gallery-list",
                        rows,
                        move |app, range, window, cx| app.render_quiet_row_range(range, window, cx),
                    )
                    .track_scroll(&self.quiet_scroll)
                    .size_full();
                    let scroller = div()
                        .relative()
                        .flex_1()
                        .min_h(px(0.))
                        .px(px(GRID_PAD_X))
                        .child(list)
                        .child(Scrollbar::vertical(&self.quiet_scroll).viewport_from_layout());
                    body = body.child(scroller);
                    let _ = gallery;
                }
            }
        }

        area = area.child(body).child(toolbar);

        // 导入进度细线（与图库一致）。
        if let Some(im) = &self.import {
            let frac = im.progress.clamp(0.0, 1.0);
            let width = (self.content_w.max(60.0)) * frac;
            area = area.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(2.5))
                    .bg(p.subtle)
                    .child(div().h_full().bg(p.accent).w(px(width))),
            );
        }
        area
    }

    /// 页头一行：「Quiet 图库 · N 张」+ 库路径 + 刷新。
    fn render_quiet_header(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let total = self.quiet_gallery.total();
        let truncated = matches!(
            &self.quiet_gallery,
            QuietGalleryPhase::Ready(g) if g.truncated
        );
        let images_found = match &self.quiet_gallery {
            QuietGalleryPhase::Ready(g) => g.images_found,
            _ => 0,
        };
        let root_text = self
            .quiet_gallery_root
            .as_ref()
            .map(|r| r.display().to_string())
            .unwrap_or_default();
        let pending = self.quiet_gallery_pending;
        let refresh_hover = self.hover_value("qg:refresh");

        h_flex()
            .h(px(52.))
            .flex_shrink_0()
            .px(px(GRID_PAD_X))
            .gap(px(8.))
            .items_center()
            .child(quiet_icon_el(18., p.text_secondary))
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(metrics::TEXT_TITLE_M))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child("Quiet 图库"),
            )
            .when_some(total, |d, total| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(metrics::TEXT_CAPTION))
                        .text_color(p.text_tertiary)
                        .child(format!("{total} 张")),
                )
            })
            .when(truncated, |d| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .h(px(18.))
                        .px(px(6.))
                        .rounded(px(6.))
                        .bg(p.accent_soft)
                        .flex()
                        .items_center()
                        .text_size(px(metrics::TEXT_BADGE))
                        .text_color(p.accent)
                        .child(format!("已达上限，仅收录前 {images_found} 张中的 5000 张")),
                )
            })
            .child(div().flex_1().min_w(px(8.)))
            .when(!root_text.is_empty(), |d| {
                d.child(
                    div()
                        .max_w(px(420.))
                        .min_w(px(0.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(metrics::TEXT_CAPTION))
                        .text_color(p.text_tertiary)
                        .child(root_text),
                )
            })
            .child(
                div()
                    .id("qg:refresh")
                    .flex_shrink_0()
                    .w(px(28.))
                    .h(px(28.))
                    .rounded(px(crate::palette::RADIUS_CONTROL))
                    .bg(alpha_mul(p.hover, refresh_hover))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(!pending, |d| d.cursor_pointer())
                    .opacity(if pending { 0.45 } else { 1.0 })
                    .child(icon_el(
                        IconName::RefreshCw,
                        metrics::ICON_TOOLBAR,
                        if pending { p.text_tertiary } else { p.text_secondary },
                    ))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("qg:refresh", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if !this.quiet_gallery_pending {
                            this.request_quiet_gallery();
                            this.show_notice("正在刷新 Quiet 图库…".into());
                        }
                        cx.notify();
                    })),
            )
    }

    fn render_quiet_row_range(
        &mut self,
        range: std::ops::Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let _ = window;
        let cols = self.quiet_layout_key.0.max(1);
        let rows = self.quiet_rows.clone();
        let mut out: Vec<AnyElement> = Vec::with_capacity(range.len());
        for row_ix in range {
            let Some(row) = rows.get(row_ix) else {
                out.push(div().into_any_element());
                continue;
            };
            match row {
                QuietRow::GroupHeader { group } => {
                    out.push(self.render_quiet_group_header(*group).into_any_element());
                }
                QuietRow::Cards { group, start } => {
                    let images = self.quiet_images_slice(*group, *start, cols);
                    out.push(self.render_quiet_cards_row(*group, *start, images, cx).into_any_element());
                }
            }
        }
        out
    }

    fn quiet_images_slice(&self, group: usize, start: usize, cols: usize) -> Vec<QuietImage> {
        let QuietGalleryPhase::Ready(gallery) = &self.quiet_gallery else {
            return Vec::new();
        };
        if group < gallery.groups.len() {
            let images = &gallery.groups[group].images;
            let end = (start + cols).min(images.len());
            images.get(start..end).map(|s| s.to_vec()).unwrap_or_default()
        } else {
            let images = &gallery.uncategorized;
            let end = (start + cols).min(images.len());
            images.get(start..end).map(|s| s.to_vec()).unwrap_or_default()
        }
    }

    /// 组头：文档标题 + 所在 Quiet 文件夹；「未归类」单独一桶。
    fn render_quiet_group_header(&mut self, group: usize) -> Div {
        let p = self.palette;
        let (title, subtitle, count) = {
            let QuietGalleryPhase::Ready(gallery) = &self.quiet_gallery else {
                return v_flex();
            };
            if group < gallery.groups.len() {
                let doc = &gallery.groups[group];
                let folder = if doc.folder.is_empty() {
                    "根目录".to_string()
                } else {
                    doc.folder.clone()
                };
                (doc.title.clone(), folder, doc.images.len())
            } else {
                (
                    "未归类".to_string(),
                    "未被文档引用或解析不到归属".to_string(),
                    gallery.uncategorized.len(),
                )
            }
        };
        let first = group == 0;
        v_flex()
            .h(px(QUIET_GROUP_H))
            .justify_end()
            .gap(px(2.))
            .pb(px(8.))
            .when(!first, |d| d.pt(px(10.)))
            .child(
                h_flex()
                    .gap(px(6.))
                    .items_center()
                    .child(icon_el(
                        if self.quiet_is_uncategorized_group(group) {
                            IconName::FolderOpen
                        } else {
                            IconName::FileText
                        },
                        13.,
                        p.text_tertiary,
                    ))
                    .child(
                        div()
                            .min_w(px(0.))
                            .text_size(px(metrics::TEXT_BODY))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text)
                            .text_ellipsis()
                            .child(title),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(metrics::TEXT_CAPTION))
                            .text_color(p.text_tertiary)
                            .child(format!("{count} 张")),
                    ),
            )
            .child(
                div()
                    .text_size(px(metrics::TEXT_CAPTION))
                    .text_color(p.text_tertiary)
                    .text_ellipsis()
                    .child(subtitle),
            )
    }

    fn quiet_is_uncategorized_group(&self, group: usize) -> bool {
        match &self.quiet_gallery {
            QuietGalleryPhase::Ready(gallery) => group >= gallery.groups.len(),
            _ => false,
        }
    }

    fn render_quiet_cards_row(
        &mut self,
        group: usize,
        start: usize,
        images: Vec<QuietImage>,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut row = h_flex().gap(px(QUIET_CARD_GAP)).items_start();
        for (i, image) in images.iter().enumerate() {
            let first = group == 0 && start == 0 && i == 0;
            row = row.child(self.quiet_card(image, first, cx));
        }
        row
    }

    fn quiet_card(
        &mut self,
        image: &QuietImage,
        first: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let key = format!("qg:{}", image.rel);
        let hover = self.hover_value(&key);
        let root = self
            .quiet_gallery_root
            .clone()
            .unwrap_or_else(|| PathBuf::from("."));
        let abs = image.abs_path(&root);
        let thumb = self.quiet_thumbs.card_thumb(image, &root, &self.bg);
        let has_thumb = thumb.is_some();
        let failed = self.quiet_thumbs.failed(&(abs.clone(), 512));
        let name = image.name.clone();
        let abs_for_menu = abs.clone();
        let name_for_menu = name.clone();
        let image_for_preview = image.clone();

        let mut card = div()
            .id(key.clone())
            .relative()
            .w(px(QUIET_CARD_W))
            .h(px(QUIET_CARD_W))
            .flex_shrink_0()
            .rounded(px(crate::palette::RADIUS_CARD))
            .border_1()
            .border_color(p.card_border)
            .overflow_hidden()
            .cursor_pointer()
            .when(!has_thumb, |d| d.bg(p.subtle))
            .children(thumb.map(|path| {
                img(path.as_path())
                    .absolute()
                    .inset_0()
                    .size_full()
                    .rounded(px(inner_border_radius(crate::palette::RADIUS_CARD, 1.0)))
                    .object_fit(ObjectFit::Cover)
                    .image_cache(&self.image_cache)
            }))
            .when(!has_thumb && failed, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon_el(IconName::ImageOff, 18., p.text_tertiary)),
                )
            })
            .when(hover > 0.02, |d| {
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .h(px(40.))
                        .px(px(9.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .bg(hsla(0., 0., 0., 0.62 * hover.min(1.0)))
                        .rounded_b(px(inner_border_radius(
                            crate::palette::RADIUS_CARD,
                            1.0,
                        )))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(metrics::TEXT_BADGE))
                                .text_color(hsla(0., 0., 1., 0.92))
                                .child(name.clone()),
                        )
                        .child(
                            div()
                                .id(format!("qg:import:{0}", image.rel))
                                .flex_shrink_0()
                                .h(px(22.))
                                .px(px(7.))
                                .rounded(px(6.))
                                .bg(hsla(0., 0., 1., 0.92))
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .cursor_pointer()
                                .child(icon_el(IconName::Download, 11., hsla(0., 0., 0.1, 1.)))
                                .child(
                                    div()
                                        .text_size(px(metrics::TEXT_BADGE))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(hsla(0., 0., 0.1, 1.))
                                        .child("导入"),
                                )
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener({
                                        let abs = abs_for_menu.clone();
                                        let name = name_for_menu.clone();
                                        move |this, ev: &MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            this.open_quiet_import_menu(
                                                abs.clone(),
                                                name.clone(),
                                                ev.position,
                                                cx,
                                            );
                                        }
                                    }),
                                ),
                        ),
                )
            })
            .on_hover(cx.listener({
                let key = key.clone();
                move |this, h: &bool, _, cx| {
                    this.set_hover_target(&key, if *h { 1. } else { 0. });
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    if ev.click_count >= 2 {
                        return;
                    }
                    this.open_quiet_image_preview(&image_for_preview);
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.open_quiet_import_menu(
                        abs_for_menu.clone(),
                        name_for_menu.clone(),
                        ev.position,
                        cx,
                    );
                }),
            );
        #[cfg(feature = "devtools")]
        {
            if first {
                card = card.child(crate::devtools::rect_probe(
                    self.devtools_hub.rects.quiet_card_first.clone(),
                ));
            }
        }
        card
    }

    /// 右键 / 悬停「导入」共用：弹出目标文件夹菜单（默认收件箱）。
    fn open_quiet_import_menu(
        &mut self,
        abs: PathBuf,
        name: String,
        pos: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = Some(ContextMenu {
            kind: ContextMenuKind::QuietImage { abs, name },
            pos,
        });
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }
}

fn quiet_center_state(icon: IconName, title: &str, hint: &str, p: &crate::palette::Palette) -> Div {
    v_flex()
        .flex_1()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .child(icon_el(icon, 28., p.text_tertiary))
        .child(
            div()
                .text_size(px(metrics::TEXT_TITLE_M))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.text)
                .child(title.to_string()),
        )
        .child(
            div()
                .max_w(px(420.))
                .text_center()
                .text_size(px(metrics::TEXT_CAPTION))
                .line_height(relative(metrics::LH_BODY))
                .text_color(p.text_tertiary)
                .child(hint.to_string()),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use fullfold_core::quiet_gallery::{QuietDocGroup, QuietImage};

    fn image(rel: &str) -> QuietImage {
        QuietImage {
            rel: rel.to_string(),
            name: rel.rsplit('/').next().unwrap_or(rel).to_string(),
            mtime: 0,
            size: 1,
        }
    }

    fn doc(title: &str, count: usize) -> QuietDocGroup {
        QuietDocGroup {
            doc_rel: format!("{title}.xml"),
            title: title.to_string(),
            folder: String::new(),
            images: (0..count)
                .map(|i| image(&format!(".assets/{title}-{i}.png")))
                .collect(),
        }
    }

    #[::core::prelude::v1::test]
    fn rows_put_group_headers_before_column_chunks_and_uncategorized_last() {
        let gallery = QuietGallery {
            groups: vec![doc("a", 5), doc("b", 2)],
            uncategorized: vec![image(".assets/u.png")],
            total_images: 8,
            truncated: false,
            images_found: 8,
            docs_total: 2,
        };
        let rows = build_quiet_rows(&gallery, 3);
        assert_eq!(
            rows,
            vec![
                QuietRow::GroupHeader { group: 0 },
                QuietRow::Cards { group: 0, start: 0 },
                QuietRow::Cards { group: 0, start: 3 },
                QuietRow::GroupHeader { group: 1 },
                QuietRow::Cards { group: 1, start: 0 },
                QuietRow::GroupHeader { group: 2 },
                QuietRow::Cards { group: 2, start: 0 },
            ],
            "每组先组头再按列切卡片行，未归类桶紧随其后"
        );
        // 空库没有任何行；零列按 1 列兜底（每张卡片各占一行）。
        assert!(build_quiet_rows(&QuietGallery::default(), 4).is_empty());
        assert_eq!(build_quiet_rows(&gallery, 0).len(), 3 + 5 + 2 + 1);
    }

    #[::core::prelude::v1::test]
    fn thumb_cache_keeps_hits_and_remembers_failures() {
        let mut cache = QuietThumbCache::new();
        let key = (PathBuf::from(".assets/a.png"), 512u32);
        assert!(cache.get(&key).is_none());
        cache.insert(key.clone(), PathBuf::from("cache/a.jpg"));
        assert_eq!(cache.get(&key), Some(PathBuf::from("cache/a.jpg")));
        let failed = (PathBuf::from(".assets/b.png"), 512u32);
        cache.mark_failed(failed.clone());
        assert!(cache.failed(&failed));
        assert!(cache.get(&failed).is_none());
        // SVG 直接给原图路径，不排队缩略图任务。
        let svg = QuietImage {
            rel: ".assets/logo.svg".into(),
            name: "logo.svg".into(),
            mtime: 0,
            size: 1,
        };
        let bg = crate::bg::Bg::start();
        let thumb = cache.card_thumb(&svg, std::path::Path::new("C:/quiet"), &bg);
        assert_eq!(thumb, Some(PathBuf::from("C:/quiet/.assets/logo.svg")));
    }
}
