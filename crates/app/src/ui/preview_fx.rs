//! 快看/详情共用预览动效原语：只对图片本体做从实际缩略图起落与左右切图，
//! 卡片、工具栏、胶囊与左右箭头保持固定几何，不随动画缩放或位移。

use std::path::{Path, PathBuf};

use gpui_kit::Resource;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use web_time::Instant;

use crate::motion::PREVIEW_ENDPOINT_ALPHA;
use crate::overlay_pos::Rect;
use crate::ui::image_viewer::{ViewerRect, ViewerSurface};
use crate::ui::shared::tile_rects::resolve_close_origin;
use crate::{AppView, PreviewAssetState, PreviewSource, PreviewState};

/// 快看卡片正文区（内容盒）在窗口坐标中的矩形：首帧未实测前与真实布局一致。
/// 卡片有 1px 边框，正文铺满内盒。
pub(crate) fn quicklook_stage_rect(viewport_w: f32, viewport_h: f32) -> ViewerRect {
    let (x, y, w, h) = crate::ui::overlay::quicklook_card_rect(viewport_w, viewport_h);
    ViewerRect::new(x + 1.0, y + 1.0, (w - 2.0).max(1.0), (h - 2.0).max(1.0))
}

/// 主稿 `tracePreview` 的起飞端点：以源缩略图中心为心，按图片自身宽高比等比缩放到
/// 恰好装进源矩形（`ratio = min(r.w / baseW, r.h / baseH)`），不会把缩略图拉伸变形。
pub(crate) fn preview_endpoint_rect(source: Rect, shown: Rect) -> Option<Rect> {
    if shown.w <= 0.0 || shown.h <= 0.0 || source.w <= 0.0 || source.h <= 0.0 {
        return None;
    }
    let ratio = (source.w / shown.w).min(source.h / shown.h);
    if !ratio.is_finite() || ratio <= 0.0 {
        return None;
    }
    let w = shown.w * ratio;
    let h = shown.h * ratio;
    let (cx, cy) = source.center();
    Some(Rect::new(cx - w * 0.5, cy - h * 0.5, w, h))
}

/// `t = 0` 为缩略图端点、`t = 1` 为画布实际图片矩形；进出共用同一连续补间。
/// 无真实缩略图（`source = None`）返回 `None`，调用方不做假位移，直接显示最终图。
pub(crate) fn preview_fly_rect(source: Option<Rect>, shown: Rect, t: f32) -> Option<Rect> {
    let source = source?;
    let start = preview_endpoint_rect(source, shown)?;
    let t = t.clamp(0.0, 1.0);
    let lerp = |a: f32, b: f32| a + (b - a) * t;
    Some(Rect::new(
        lerp(start.x, shown.x),
        lerp(start.y, shown.y),
        lerp(start.w, shown.w),
        lerp(start.h, shown.h),
    ))
}

/// 图片层透明度：缩略图端 `.78`，落位 `1.0`。
pub(crate) fn preview_fly_opacity(has_source: bool, t: f32) -> f32 {
    if !has_source {
        return 1.0;
    }
    let t = t.clamp(0.0, 1.0);
    PREVIEW_ENDPOINT_ALPHA + (1.0 - PREVIEW_ENDPOINT_ALPHA) * t
}

/// 详情关闭回落：详情覆盖了图库网格，真实缩略图不再绘制；若仍是打开时同一条目
/// （未切图、未滚动），使用打开时记录的真实缩略图矩形；否则仍优先当前实测同位置。
pub(crate) fn resolve_detail_close_origin(
    origin_rect: Option<Rect>,
    origin_key: Option<&str>,
    current_key: Option<&str>,
    live_rect: Option<Rect>,
) -> Option<Rect> {
    let orig = origin_rect?;
    let cur = current_key?;
    if origin_key != Some(cur) {
        return None;
    }
    if let Some(live) = live_rect {
        resolve_close_origin(Some(orig), origin_key, current_key, Some(live)).or(Some(live))
    } else {
        Some(orig)
    }
}

/// 纹理释放安全门：当前仍在显示的路径绝不释放；信息栏仍展示同一路径时留给 LRU。
pub(crate) fn preview_texture_releasable(
    path: &Path,
    current_display: Option<&Path>,
    inspector_preview: Option<&Path>,
) -> bool {
    current_display != Some(path) && inspector_preview != Some(path)
}

/// 一帧预览图片动效状态（快看与详情共用）。
pub(crate) struct PreviewImageFx {
    pub index: usize,
    pub progress: f32,
    pub switch_x: f32,
    pub switch_alpha: f32,
    pub prev_fade: Option<(PathBuf, f32)>,
    pub prev_texture: Option<PathBuf>,
    pub fly_source: Option<Rect>,
    pub fly_active: bool,
}

impl AppView {
    fn preview_overlay_key(&self, ov: &PreviewState) -> Option<String> {
        match ov.source {
            PreviewSource::Gallery => ov.item_id.as_ref().map(|id| format!("g:{id}")),
            PreviewSource::Quiet => self
                .quiet
                .flat
                .get(ov.index)
                .map(|image| format!("q:{}", image.rel)),
        }
    }

    /// 读取当前覆盖层动效快照；`detail=true` 时用带真实缩略图兜底的详情回落规则。
    pub(crate) fn preview_image_fx(
        &self,
        detail: bool,
        rm: bool,
        now: Instant,
    ) -> Option<PreviewImageFx> {
        let ov = self.modal.overlay.as_ref()?;
        let closing = ov.closing;
        let progress = if rm {
            if closing { 0.0 } else { 1.0 }
        } else {
            ov.anim.value(now).clamp(0.0, 1.0)
        };
        let anim_done = rm || ov.anim.done(now);
        let mut origin = ov.origin_rect;
        if closing {
            let cur_key = self.preview_overlay_key(ov);
            let live = cur_key.as_deref().and_then(|key| {
                self.navigation
                    .tile_rects
                    .get_visible(key, self.viewport_w, self.viewport_h)
            });
            origin = if detail {
                resolve_detail_close_origin(
                    origin,
                    ov.origin_item_key.as_deref(),
                    cur_key.as_deref(),
                    live,
                )
            } else {
                resolve_close_origin(
                    origin,
                    ov.origin_item_key.as_deref(),
                    cur_key.as_deref(),
                    live,
                )
            };
        }
        let fly_source = if rm || anim_done { None } else { origin };
        let fly_active = fly_source.is_some() && !rm && !ov.anim.done(now);
        let (switch_x, switch_alpha, prev_fade, prev_texture) = if rm {
            (0.0, 1.0, None, None)
        } else {
            let fade = ov
                .prev_asset
                .as_ref()
                .map(|(p, tw)| (p.clone(), tw.value(now).clamp(0.0, 1.0)))
                .filter(|(_, alpha)| *alpha > 0.005);
            let tex = ov
                .prev_asset
                .as_ref()
                .filter(|(_, tw)| !tw.done(now))
                .map(|(p, _)| p.clone());
            (
                ov.switch_x.value(now),
                ov.switch_alpha.value(now).clamp(0.0, 1.0),
                fade,
                tex,
            )
        };
        Some(PreviewImageFx {
            index: ov.index,
            progress,
            switch_x,
            switch_alpha,
            prev_fade,
            prev_texture,
            fly_source,
            fly_active,
        })
    }

    /// 目标图片在窗口坐标系中的实际绘制矩形（与画布绝对定位同源）。
    pub(crate) fn preview_shown_image_rect(&self) -> Option<Rect> {
        let vp = self.viewer_viewport(ViewerSurface::Overlay)?;
        let scale = self.viewer_scale(ViewerSurface::Overlay, &vp);
        let pan = self.viewer_pan(ViewerSurface::Overlay);
        let rect = vp.image_rect(scale, pan);
        Some(Rect::new(rect.x, rect.y, rect.w, rect.h))
    }

    /// 暂留切图淡出中的旧图纹理，直到 97ms 淡出完成前不参与 LRU 淘汰。
    pub(crate) fn hold_preview_prev_texture(&self, path: Option<&Path>, cx: &mut Context<Self>) {
        let resource = path.map(|p| Resource::Path(p.to_path_buf().into()));
        self.library
            .reader_image_cache
            .update(cx, |cache, _| cache.retain_transient(resource.as_ref()));
    }

    /// 当前覆盖层真实显示的图片路径（用于释放安全门，绝不释放当前图）。
    pub(crate) fn preview_current_display_path(&mut self, cx: &App) -> Option<PathBuf> {
        let index = self.modal.overlay.as_ref()?.index;
        match self.preview_asset_state(index, cx) {
            PreviewAssetState::Ready { path, .. } | PreviewAssetState::Underlay(path) => Some(path),
            _ => None,
        }
    }

    /// 把不再需要显示的预览纹理送入待释放队列：当前显示路径与信息栏仍在用的路径跳过。
    pub(crate) fn retire_preview_texture(&mut self, path: PathBuf, cx: &App) {
        let current = self.preview_current_display_path(cx);
        let mode_after = self.modal.overlay.as_ref().map(|ov| ov.mode);
        let sel_id = self.collection.sel_item.as_ref().map(|(id, _, _)| id.as_str());
        let shown_by_inspector = self
            .collection
            .selection
            .first()
            .filter(|id| crate::inspector_shows_after_action(mode_after, id, sel_id))
            .and_then(|id| self.library.thumbs.peek(id, 1024));
        if preview_texture_releasable(
            &path,
            current.as_deref(),
            shown_by_inspector.as_deref(),
        ) {
            self.library.pending_image_releases.push(path);
        }
    }

    /// 构造飞行中的图片层（实图保持自身宽高比，控件不在该节点内）。
    /// 透明图（含 Loading/Placeholder 候选透明）与画布同源判定，先垫方案 A 棋盘格
    /// 与外沿描边，飞入期间透明像素不露暗底。
    pub(crate) fn render_preview_fly_layer(
        &mut self,
        asset: PreviewAssetState,
        fly_rect: Rect,
        opacity: f32,
        parent_origin: (f32, f32),
        radius: f32,
        border: Option<Hsla>,
        shadow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let transparent = self.preview_asset_transparent(&asset);
        let checkerboard_dark =
            self.viewer_checkerboard_dark(ViewerSurface::Overlay, p.is_dark);
        let border = if transparent { None } else { border };
        let content = self.preview_asset_card(asset, radius, None, "preview_fly", window, cx);
        div()
            .absolute()
            .left(px(fly_rect.x - parent_origin.0))
            .top(px(fly_rect.y - parent_origin.1))
            .w(px(fly_rect.w.max(1.0)))
            .h(px(fly_rect.h.max(1.0)))
            .rounded(px(radius))
            .opacity(opacity.clamp(0.0, 1.0))
            .when(shadow, |d| d.shadow(crate::ui::widgets::popup_shadow(p.is_dark)))
            .when_some(border, |d, color| d.border_1().border_color(color))
            .when(transparent, |d| {
                d.child(crate::ui::widgets::checkerboard_backdrop(
                    checkerboard_dark,
                    radius,
                ))
            })
            .child(content)
            .when(transparent, |d| {
                d.child(crate::ui::widgets::checkerboard_edge_overlay(
                    checkerboard_dark,
                    radius,
                ))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn fly_endpoint_keeps_aspect_and_starts_from_actual_thumbnail_center() {
        let shown = Rect::new(400.0, 200.0, 300.0, 200.0);
        let source = Rect::new(50.0, 60.0, 100.0, 40.0);
        let start = preview_endpoint_rect(source, shown).expect("endpoint");
        // 源矩形宽 100 高 40，图片宽 300 高 200：ratio = min(1/3, 1/5) = 0.2。
        assert!((start.w - 60.0).abs() < 0.01);
        assert!((start.h - 40.0).abs() < 0.01);
        assert!((start.x + start.w * 0.5 - source.center().0).abs() < 0.01);
        assert!((start.y + start.h * 0.5 - source.center().1).abs() < 0.01);
        let mid = preview_fly_rect(Some(source), shown, 0.5).unwrap();
        assert!((mid.w - 180.0).abs() < 0.01);
        assert!((mid.h - 120.0).abs() < 0.01);
        let end = preview_fly_rect(Some(source), shown, 1.0).unwrap();
        assert!((end.x - shown.x).abs() < 0.01 && (end.w - shown.w).abs() < 0.01);
        assert!(preview_fly_rect(None, shown, 0.5).is_none(), "无真实缩略图不做假位移");
    }

    #[::core::prelude::v1::test]
    fn fly_opacity_and_quicklook_stage_bounds_match_spec() {
        assert!((preview_fly_opacity(true, 0.0) - 0.78).abs() < 1e-4);
        assert!((preview_fly_opacity(true, 1.0) - 1.0).abs() < 1e-4);
        assert_eq!(preview_fly_opacity(false, 0.0), 1.0);
        let stage = quicklook_stage_rect(1360.0, 861.0);
        let (cx, cy, cw, ch) = crate::ui::overlay::quicklook_card_rect(1360.0, 861.0);
        assert_eq!(stage.x, cx + 1.0);
        assert_eq!(stage.y, cy + 1.0);
        assert_eq!(stage.w, cw - 2.0);
        assert_eq!(stage.h, ch - 2.0);
    }

    #[::core::prelude::v1::test]
    fn detail_close_origin_uses_actual_thumbnail_only_for_same_item() {
        let orig = Rect::new(120.0, 140.0, 160.0, 120.0);
        assert_eq!(
            resolve_detail_close_origin(Some(orig), Some("g:a"), Some("g:a"), None),
            Some(orig)
        );
        assert_eq!(
            resolve_detail_close_origin(Some(orig), Some("g:a"), Some("g:b"), None),
            None
        );
        let moved = Rect::new(140.0, 160.0, 160.0, 120.0);
        assert_eq!(
            resolve_detail_close_origin(Some(orig), Some("g:a"), Some("g:a"), Some(moved)),
            Some(moved),
            "详情关闭优先使用当前实际缩略图位置"
        );
        assert_eq!(resolve_detail_close_origin(None, Some("g:a"), Some("g:a"), None), None);
    }

    #[::core::prelude::v1::test]
    fn texture_release_never_drops_current_or_inspector_path() {
        let p = PathBuf::from("/tmp/a.png");
        let q = PathBuf::from("/tmp/b.png");
        assert!(preview_texture_releasable(&p, Some(&q), None));
        assert!(!preview_texture_releasable(&p, Some(&p), None));
        assert!(!preview_texture_releasable(&p, Some(&q), Some(&p)));
        assert!(preview_texture_releasable(&p, None, Some(&q)));
    }

    #[::core::prelude::v1::test]
    fn fly_layer_lays_checkerboard_backdrop_and_edge_overlay_for_transparent_assets() {
        let src = include_str!("preview_fx.rs");
        let prod = src.split("\n#[cfg(test)]").next().unwrap();
        let fly = prod
            .split_once("pub(crate) fn render_preview_fly_layer")
            .expect("render_preview_fly_layer")
            .1;
        assert!(fly.contains("checkerboard_backdrop("), "飞入层必须垫棋盘格衬底");
        assert!(fly.contains("checkerboard_edge_overlay("), "飞入层必须叠加棋盘格外沿描边");
        assert!(
            fly.contains("preview_asset_transparent("),
            "飞入层必须按与画布一致的透明判定决定棋盘格"
        );
    }

    #[::core::prelude::v1::test]
    fn fly_backdrop_decision_is_same_source_as_canvas_and_keeps_locked_colors() {
        use crate::transparency::preview_asset_has_transparency_with_source;
        use image::codecs::png::PngEncoder;
        use image::{ExtendedColorType, ImageEncoder, Rgb, RgbImage, Rgba, RgbaImage};
        let dir = tempfile::tempdir().unwrap();
        let transparent = dir.path().join("fly-t.png");
        let opaque = dir.path().join("fly-o.png");
        let mut rgba_bytes = Vec::new();
        let rgba = RgbaImage::from_pixel(4, 4, Rgba([255, 0, 0, 0]));
        PngEncoder::new(&mut rgba_bytes)
            .write_image(rgba.as_raw(), 4, 4, ExtendedColorType::Rgba8)
            .unwrap();
        crate::transparency::write_test_file(&transparent, &rgba_bytes);
        let mut rgb_bytes = Vec::new();
        let rgb = RgbImage::from_pixel(4, 4, Rgb([10, 20, 30]));
        PngEncoder::new(&mut rgb_bytes)
            .write_image(rgb.as_raw(), 4, 4, ExtendedColorType::Rgb8)
            .unwrap();
        crate::transparency::write_test_file(&opaque, &rgb_bytes);
        assert!(preview_asset_has_transparency_with_source(
            &PreviewAssetState::Loading,
            Some(&transparent)
        ));
        assert!(preview_asset_has_transparency_with_source(
            &PreviewAssetState::Placeholder,
            Some(&transparent)
        ));
        assert!(!preview_asset_has_transparency_with_source(
            &PreviewAssetState::Loading,
            Some(&opaque)
        ));
        assert!(!preview_asset_has_transparency_with_source(
            &PreviewAssetState::Placeholder,
            Some(&opaque)
        ));
        assert!(!preview_asset_has_transparency_with_source(
            &PreviewAssetState::Loading,
            None
        ));
        // 飞入层调用的 `preview_asset_transparent` 必须与画布同源传入真实源路径。
        let preview_assets = include_str!("../app/preview_assets.rs");
        let prod = preview_assets
            .split_once("pub(crate) fn preview_asset_transparent")
            .expect("preview_asset_transparent")
            .1;
        assert!(prod.contains("preview_source_path()"));
        assert!(prod.contains("preview_asset_has_transparency_with_source("));
        // 方案 A 锁定棋盘格色值回归：浅 #FFFFFF/#ECEEF1，深 #1E1F22/#292B30。
        let light = crate::palette::checkerboard_scheme(false);
        assert_eq!(light.base, crate::palette::hex_to_hsla("#FFFFFF"));
        assert_eq!(light.alt, crate::palette::hex_to_hsla("#ECEEF1"));
        let dark = crate::palette::checkerboard_scheme(true);
        assert_eq!(dark.base, crate::palette::hex_to_hsla("#1E1F22"));
        assert_eq!(dark.alt, crate::palette::hex_to_hsla("#292B30"));
    }
}
