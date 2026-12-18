//! 可见缩略图窗口矩形登记表（对齐 `devtools::rects::rect_probe` 与 `video.paint_gen` 惯例）。
//!
//! 供场景 15 快看飞入/飞出读取真实缩略图窗口逻辑像素矩形；切库清空，滚出虚拟列表自动失效。

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::*;

use crate::overlay_pos::Rect;

#[derive(Clone, Default)]
pub(crate) struct TileRectRegistry {
    paint_gen: Rc<Cell<u64>>,
    entries: Rc<RefCell<HashMap<String, (Rect, u64)>>>,
}

impl TileRectRegistry {
    /// 每帧 `render` 开始递增帧号，并定期清理已滚出屏幕的陈旧条目。
    pub(crate) fn begin_frame(&self) {
        let next = self.paint_gen.get().wrapping_add(1);
        self.paint_gen.set(next);
        if next % 16 == 0 {
            self.entries
                .borrow_mut()
                .retain(|_, &mut (_, g)| next.saturating_sub(g) <= 2);
        }
    }

    pub(crate) fn clear(&self) {
        self.entries.borrow_mut().clear();
    }

    pub(crate) fn record(&self, key: String, rect: Rect) {
        let g = self.paint_gen.get();
        let mut map = self.entries.borrow_mut();
        if map.len() > 256 && !map.contains_key(&key) {
            map.retain(|_, &mut (_, eg)| g.saturating_sub(eg) <= 1);
        }
        map.insert(key, (rect, g));
    }

    /// 读取仍在当前/上一渲染帧可见且落在视口内的缩略图矩形。
    pub(crate) fn get_visible(&self, key: &str, vp_w: f32, vp_h: f32) -> Option<Rect> {
        let cur = self.paint_gen.get();
        let (r, g) = *self.entries.borrow().get(key)?;
        if cur.saturating_sub(g) > 1 {
            return None;
        }
        if r.w >= 16.0
            && r.h >= 16.0
            && r.x + r.w > 8.0
            && r.x < vp_w - 8.0
            && r.y + r.h > 8.0
            && r.y < vp_h - 8.0
        {
            Some(r)
        } else {
            None
        }
    }
}

/// 关闭回落安全核验：确认仍为同一条目的同一位置（容差 `tol` px）。
pub(crate) fn same_rect_within(a: Rect, b: Rect, tol: f32) -> bool {
    (a.x - b.x).abs() <= tol
        && (a.y - b.y).abs() <= tol
        && (a.w - b.w).abs() <= tol
        && (a.h - b.h).abs() <= tol
}

/// 关闭回落安全核验：仅当仍是同一条目、缩略图仍可见且位置未移动（容差 2px）才使用真实缩略图矩形；
/// 否则返回 `None` 走卡片居中回落，避免切图/滚动后飞向错误位置。
pub(crate) fn resolve_close_origin(
    origin_rect: Option<Rect>,
    origin_key: Option<&str>,
    current_key: Option<&str>,
    live_rect: Option<Rect>,
) -> Option<Rect> {
    let orig = origin_rect?;
    let live = live_rect?;
    let cur = current_key?;
    let same_item = origin_key == Some(cur);
    (same_item && same_rect_within(orig, live, 2.0)).then_some(orig)
}

/// 不可见 prepaint 矩形探针：铺满 `.relative()` 父元素，零绘制、不拦截输入。
pub(crate) fn tile_rect_probe(reg: &TileRectRegistry, key: String) -> impl IntoElement {
    let reg = reg.clone();
    canvas(
        move |bounds, _window, _cx| {
            reg.record(
                key.clone(),
                Rect::new(
                    bounds.origin.x.as_f32(),
                    bounds.origin.y.as_f32(),
                    bounds.size.width.as_f32(),
                    bounds.size.height.as_f32(),
                ),
            );
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn registry_tracks_visible_expires_stale_and_clears() {
        let reg = TileRectRegistry::default();
        let r = Rect::new(40.0, 80.0, 180.0, 140.0);
        reg.begin_frame();
        reg.record("g:1".into(), r);
        assert!(reg.get_visible("g:1", 1200.0, 800.0).is_some());
        // 下一帧 prepaint 前仍可读（saturating_sub <= 1）。
        reg.begin_frame();
        assert!(reg.get_visible("g:1", 1200.0, 800.0).is_some());
        // 再过一帧未重绘（滚出虚拟列表）自动失效。
        reg.begin_frame();
        assert!(reg.get_visible("g:1", 1200.0, 800.0).is_none());
        // 视口外或过小拒绝返回。
        reg.record("g:off".into(), Rect::new(1300.0, 80.0, 180.0, 140.0));
        reg.record("g:tiny".into(), Rect::new(40.0, 80.0, 8.0, 8.0));
        assert!(reg.get_visible("g:off", 1200.0, 800.0).is_none());
        assert!(reg.get_visible("g:tiny", 1200.0, 800.0).is_none());
        reg.record("g:2".into(), r);
        reg.clear();
        assert!(reg.get_visible("g:2", 1200.0, 800.0).is_none());
    }

    #[::core::prelude::v1::test]
    fn same_rect_within_enforces_tolerance() {
        let a = Rect::new(100.0, 200.0, 160.0, 120.0);
        assert!(same_rect_within(a, Rect::new(101.5, 198.5, 160.0, 121.0), 2.0));
        assert!(!same_rect_within(a, Rect::new(102.5, 200.0, 160.0, 120.0), 2.0));
        assert!(!same_rect_within(a, Rect::new(100.0, 200.0, 163.0, 120.0), 2.0));
    }

    #[::core::prelude::v1::test]
    fn close_origin_only_reuses_same_item_live_rect() {
        let r = Rect::new(100.0, 200.0, 160.0, 120.0);
        assert_eq!(
            resolve_close_origin(Some(r), Some("g:1"), Some("g:1"), Some(Rect::new(101.0, 199.0, 160.0, 121.0))),
            Some(r)
        );
        // 切图后不再是旧条目：禁止飞回旧缩略图。
        assert_eq!(resolve_close_origin(Some(r), Some("g:1"), Some("g:2"), Some(r)), None);
        // 滚动/重排导致矩形位置改变：失效回落。
        assert_eq!(
            resolve_close_origin(Some(r), Some("g:1"), Some("g:1"), Some(Rect::new(100.0, 203.0, 160.0, 120.0))),
            None
        );
        // 缩略图已滚出视口或缺失：失效回落。
        assert_eq!(resolve_close_origin(Some(r), Some("g:1"), Some("g:1"), None), None);
        assert_eq!(resolve_close_origin(None, Some("g:1"), Some("g:1"), Some(r)), None);
    }
}
