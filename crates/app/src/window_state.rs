//! 窗口位置与尺寸的跨启动记忆：纯函数钳制逻辑，便于单测。
//!
//! 规则（与 `main.rs` 的窗口创建/保存共用）：
//! - 宽高不得低于最小窗宽/窗高；
//! - 保存的矩形若完整落在某块屏幕内，原样恢复；
//! - 否则按「矩形中心所在屏幕」收进该屏幕；窗口比屏幕还大时先缩到屏幕大小；
//! - 若保存位置已经不在任何屏幕（拔掉副屏、改分辨率），回到主屏居中，
//!   绝不把窗口恢复到屏幕外看不见的位置。

/// 一块屏幕的可用区域（逻辑像素）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScreenRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl ScreenRect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    fn right(&self) -> f32 {
        self.x + self.w
    }

    fn bottom(&self) -> f32 {
        self.y + self.h
    }

    fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    fn fits(&self, rect: &SavedBounds) -> bool {
        rect.x >= self.x
            && rect.y >= self.y
            && rect.x + rect.w <= self.right()
            && rect.y + rect.h <= self.bottom()
    }
}

/// 保存的窗口矩形（逻辑像素）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SavedBounds {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl SavedBounds {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    /// 四个字段都是有限数、且宽高为正，才算可恢复的保存值。
    pub fn is_valid(&self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.w.is_finite()
            && self.h.is_finite()
            && self.w > 0.0
            && self.h > 0.0
    }

    fn center(&self) -> (f32, f32) {
        (self.x + self.w * 0.5, self.y + self.h * 0.5)
    }
}

/// 同 [`clamp_bounds`]，另外返回命中的屏幕下标（没有屏幕信息时为 `None`）。
///
/// 启动创建窗口时要把这个下标对应的 `DisplayId` 交给 `WindowOptions`：
/// GPUI 在给了 `window_bounds` 却没给 `display_id` 时会用主屏校验，
/// 副屏坐标会被直接丢弃并回退主屏默认大小。
pub fn clamp_bounds_on_screen(
    saved: SavedBounds,
    screens: &[ScreenRect],
    min_w: f32,
    min_h: f32,
) -> (SavedBounds, Option<usize>) {
    let min_w = min_w.max(1.0);
    let min_h = min_h.max(1.0);
    let mut w = saved.w.max(min_w);
    let mut h = saved.h.max(min_h);
    if screens.is_empty() {
        return (SavedBounds::new(saved.x, saved.y, w, h), None);
    }
    // 保存的位置完整落在某块屏幕内：只修正尺寸下限。
    if let Some((ix, screen)) = screens
        .iter()
        .enumerate()
        .find(|(_, s)| s.fits(&SavedBounds { w, h, ..saved }))
    {
        w = w.min(screen.w.max(min_w));
        h = h.min(screen.h.max(min_h));
        return (SavedBounds::new(saved.x, saved.y, w, h), Some(ix));
    }
    // 否则优先收进「矩形中心」所在的屏幕；中心不在任何屏幕内（拔掉副屏、改分辨率）
    // 时回到主屏居中，绝不留在屏幕外。
    let (cx, cy) = saved.center();
    let Some((ix, target)) = screens
        .iter()
        .enumerate()
        .find(|(_, s)| s.contains(cx, cy))
    else {
        return (centered_bounds(screens, w, h, min_w, min_h), Some(0));
    };
    w = w.min(target.w.max(min_w));
    h = h.min(target.h.max(min_h));
    let max_x = target.right() - w;
    let max_y = target.bottom() - h;
    let x = saved.x.clamp(target.x, max_x.max(target.x));
    let y = saved.y.clamp(target.y, max_y.max(target.y));
    (SavedBounds::new(x, y, w, h), Some(ix))
}

/// 首次启动（没有保存值）或保存值不可用时的居中矩形。
pub fn centered_bounds(
    screens: &[ScreenRect],
    want_w: f32,
    want_h: f32,
    min_w: f32,
    min_h: f32,
) -> SavedBounds {
    let w = want_w.max(min_w);
    let h = want_h.max(min_h);
    let Some(screen) = screens.first() else {
        return SavedBounds::new(0.0, 0.0, w, h);
    };
    let w = w.min(screen.w.max(min_w));
    let h = h.min(screen.h.max(min_h));
    // 屏幕比最小窗还小时居中会算出负偏移：先夹回屏幕原点，避免窗口跑到屏幕左上外面。
    SavedBounds::new(
        (screen.x + (screen.w - w) * 0.5).max(screen.x),
        (screen.y + (screen.h - h) * 0.5).max(screen.y),
        w,
        h,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN_W: f32 = 1040.0;
    const MIN_H: f32 = 660.0;

    /// 测试里的简写：只要钳制后的矩形。
    fn clamp_bounds(saved: SavedBounds, screens: &[ScreenRect], min_w: f32, min_h: f32) -> SavedBounds {
        clamp_bounds_on_screen(saved, screens, min_w, min_h).0
    }

    fn primary() -> ScreenRect {
        ScreenRect::new(0.0, 0.0, 1920.0, 1040.0)
    }

    fn secondary() -> ScreenRect {
        ScreenRect::new(1920.0, 0.0, 2560.0, 1400.0)
    }

    #[test]
    fn valid_bounds_inside_screen_are_kept() {
        let saved = SavedBounds::new(120.0, 80.0, 1360.0, 860.0);
        assert_eq!(
            clamp_bounds(saved, &[primary(), secondary()], MIN_W, MIN_H),
            saved
        );
    }

    #[test]
    fn too_small_size_is_bumped_to_minimum() {
        let saved = SavedBounds::new(40.0, 40.0, 320.0, 200.0);
        let out = clamp_bounds(saved, &[primary()], MIN_W, MIN_H);
        assert_eq!(out.w, MIN_W);
        assert_eq!(out.h, MIN_H);
        assert_eq!((out.x, out.y), (40.0, 40.0));
    }

    #[test]
    fn bounds_on_second_screen_are_kept() {
        let saved = SavedBounds::new(2000.0, 100.0, 1400.0, 900.0);
        assert_eq!(
            clamp_bounds(saved, &[primary(), secondary()], MIN_W, MIN_H),
            saved
        );
    }

    #[test]
    fn partially_offscreen_bounds_are_pulled_back_inside() {
        // 窗口中心仍在主屏内，但右边和底边超出：贴回屏幕边缘。
        let saved = SavedBounds::new(1000.0, 500.0, 1200.0, 800.0);
        let out = clamp_bounds(saved, &[primary()], MIN_W, MIN_H);
        assert_eq!(out.x + out.w, 1920.0);
        assert_eq!(out.y + out.h, 1040.0);
    }

    #[test]
    fn removed_second_screen_falls_back_to_primary_center() {
        // 保存在已拔掉的副屏上：主屏居中，且绝不留在屏幕外。
        let saved = SavedBounds::new(2400.0, 300.0, 1360.0, 860.0);
        let out = clamp_bounds(saved, &[primary()], MIN_W, MIN_H);
        assert_eq!(out.w, 1360.0);
        assert_eq!(out.h, 860.0);
        assert!((out.x - (1920.0 - 1360.0) * 0.5).abs() < 0.01);
        assert!((out.y - (1040.0 - 860.0) * 0.5).abs() < 0.01);
    }

    #[test]
    fn negative_offscreen_origin_is_pulled_inside() {
        // 左上角被拖出屏幕（副屏在左侧拔掉后的典型残留）。
        let saved = SavedBounds::new(-600.0, -200.0, 1360.0, 860.0);
        let out = clamp_bounds(saved, &[primary()], MIN_W, MIN_H);
        assert_eq!((out.x, out.y), (0.0, 0.0));
        assert!(out.x + out.w <= 1920.0 && out.y + out.h <= 1040.0);
    }

    #[test]
    fn window_larger_than_screen_is_shrunk_to_screen() {
        let saved = SavedBounds::new(0.0, 0.0, 3000.0, 1800.0);
        let out = clamp_bounds(saved, &[primary()], MIN_W, MIN_H);
        assert_eq!(out.w, 1920.0);
        assert_eq!(out.h, 1040.0);
        assert_eq!((out.x, out.y), (0.0, 0.0));
    }

    #[test]
    fn no_screens_only_fixes_size() {
        let saved = SavedBounds::new(10.0, 20.0, 100.0, 100.0);
        let out = clamp_bounds(saved, &[], MIN_W, MIN_H);
        assert_eq!(out, SavedBounds::new(10.0, 20.0, MIN_W, MIN_H));
    }

    #[test]
    fn centered_bounds_center_on_primary() {
        let out = centered_bounds(&[primary()], 1360.0, 860.0, MIN_W, MIN_H);
        assert_eq!(out.w, 1360.0);
        assert_eq!(out.h, 860.0);
        assert!((out.x - 280.0).abs() < 0.01);
        assert!((out.y - 90.0).abs() < 0.01);
    }

    #[test]
    fn centered_bounds_clamp_to_small_screen() {
        let small = ScreenRect::new(0.0, 0.0, 1100.0, 700.0);
        let out = centered_bounds(&[small], 1360.0, 860.0, MIN_W, MIN_H);
        assert_eq!((out.w, out.h), (1100.0, 700.0));
        assert_eq!((out.x, out.y), (0.0, 0.0));
    }

    #[test]
    fn invalid_saved_bounds_are_detected() {
        assert!(!SavedBounds::new(f32::NAN, 0.0, 800.0, 600.0).is_valid());
        assert!(!SavedBounds::new(0.0, 0.0, 0.0, 600.0).is_valid());
        assert!(!SavedBounds::new(0.0, 0.0, 800.0, -1.0).is_valid());
        assert!(SavedBounds::new(-100.0, 0.0, 800.0, 600.0).is_valid());
    }

    #[test]
    fn clamp_reports_the_screen_it_used() {
        let screens = [primary(), secondary()];
        // 完整落在副屏：下标 1，启动时要把副屏的 DisplayId 交给 WindowOptions。
        let on_second = SavedBounds::new(2100.0, 120.0, 1200.0, 800.0);
        assert_eq!(
            clamp_bounds_on_screen(on_second, &screens, MIN_W, MIN_H),
            (on_second, Some(1))
        );
        // 主屏内：下标 0。
        let on_primary = SavedBounds::new(100.0, 100.0, 1200.0, 800.0);
        assert_eq!(
            clamp_bounds_on_screen(on_primary, &screens, MIN_W, MIN_H).1,
            Some(0)
        );
        // 拔掉副屏后回主屏居中：下标 0。
        let removed = SavedBounds::new(2400.0, 300.0, 1360.0, 860.0);
        assert_eq!(
            clamp_bounds_on_screen(removed, &[primary()], MIN_W, MIN_H).1,
            Some(0)
        );
        // 没有屏幕信息：不猜下标。
        assert_eq!(clamp_bounds_on_screen(on_primary, &[], MIN_W, MIN_H).1, None);
    }

    #[test]
    fn tiny_screen_never_centers_into_negative_origin() {
        // 屏幕比最小窗还小：居中会算出负偏移，必须夹回屏幕原点。
        let tiny = ScreenRect::new(0.0, 0.0, 900.0, 500.0);
        let out = centered_bounds(&[tiny], 1360.0, 860.0, MIN_W, MIN_H);
        assert_eq!((out.x, out.y), (0.0, 0.0));
        assert_eq!((out.w, out.h), (MIN_W, MIN_H));
        // 屏幕原点不在 0（副屏）时同样不越界。
        let shifted = ScreenRect::new(1920.0, -200.0, 900.0, 500.0);
        let out = centered_bounds(&[shifted], 1360.0, 860.0, MIN_W, MIN_H);
        assert_eq!((out.x, out.y), (1920.0, -200.0));
    }
}
