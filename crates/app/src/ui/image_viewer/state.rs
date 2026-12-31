//! 图片查看器状态机（全仓唯一真相源）。
//!
//! 统一模型：`scale` 是相对原图像素的绝对倍率（1.0 = 100% 真实像素），
//! 「适应窗口」基准为 `base_scale = min(适应倍率, 1.0)` —— 小图默认 1:1 清晰居中，
//! 大图完整适应窗口；缩小下限锁死在 `base_scale`，上限为 `max(fit*8, 8)`。
//! 缩放始终以指针/捏合中心为锚点，滚轮走对称指数公式 `exp(k * dy)`。

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::*;
use web_time::Instant;

use super::zoom_mode::{ViewerZoomMode, pinch_zoom_factor, wheel_zoom_factor_with_rate};

/// 鼠标滚轮一格折算像素（与旧手感/GPUI `pixel_delta(px(40.))` 一致）。
pub(crate) const WHEEL_LINE_PX: f32 = 40.0;
/// 普通滚轮每像素指数系数（40px ≈ 8.3%）。
pub(crate) const WHEEL_RATE: f32 = 0.08 / WHEEL_LINE_PX;
/// Web `ctrlKey` 捏合（浏览器合成 wheel 的 deltaY 通常只有 ±2..±12）单独校准。
pub(crate) const WEB_CTRL_ZOOM_RATE: f32 = 0.006;
/// 工具栏 +/- 与快捷键步进。
pub(crate) const ZOOM_STEP_IN: f32 = 1.1;
pub(crate) const ZOOM_STEP_OUT: f32 = 0.9;
/// 触控板未放大时左右轻扫切图的方向锁、累积阈值与惯性锁冷却。
pub(crate) const SWIPE_DIRECTION_RATIO: f32 = 1.6;
pub(crate) const SWIPE_THRESHOLD_PX: f32 = 72.0;
pub(crate) const GESTURE_SILENCE_MS: u64 = 220;
pub(crate) const WAYLAND_SILENCE_MS: u64 = 180;
pub(crate) const WEB_SESSION_MS: u64 = 250;
pub(crate) const WEB_FAST_FRAME_MS: f32 = 35.0;
pub(crate) const WEB_MOUSE_MIN_DY: f32 = 48.0;

/// 当前查看器宿主表面（空格快看/详情共用 overlay 状态；阅读器/快照单图灯箱独立）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ViewerSurface {
    Overlay,
    ImagePreview,
}

/// 画布实测矩形（窗口逻辑像素，原点在窗口左上角）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ViewerRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl ViewerRect {
    pub(crate) const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub(crate) fn center(&self) -> (f32, f32) {
        (self.x + self.w * 0.5, self.y + self.h * 0.5)
    }
}

/// 视口几何：实测画布矩形 + 图片天然像素尺寸（未知尺寸按视口等比兜底）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ViewerViewport {
    pub rect: ViewerRect,
    pub img: (f32, f32),
    /// 图片天然尺寸是否已知（SVG 等为 false）。
    pub has_size: bool,
    /// 适应窗口时四周预留的视觉边距（只收窄 fit 基准，不改变画布中心与平移范围）。
    pub fit_inset: (f32, f32),
}

impl ViewerViewport {
    pub(crate) fn new(rect: ViewerRect, img: Option<(f32, f32)>) -> Self {
        let known = img.filter(|(w, h)| *w >= 1.0 && *h >= 1.0);
        let img = known.unwrap_or((rect.w.max(1.0), rect.h.max(1.0)));
        Self {
            rect,
            img,
            has_size: known.is_some(),
            fit_inset: (0.0, 0.0),
        }
    }

    /// 快看整窗版式：图片仍以整窗为中心，只按四周边距收窄「适应」基准。
    pub(crate) fn with_fit_inset(mut self, inset_x: f32, inset_y: f32) -> Self {
        self.fit_inset = (inset_x.max(0.0), inset_y.max(0.0));
        self
    }

    pub(crate) fn center(&self) -> (f32, f32) {
        self.rect.center()
    }

    /// 完整适应视口的倍率（不封顶）。
    pub(crate) fn fit_scale(&self) -> f32 {
        if !self.has_size {
            return 1.0;
        }
        let avail_w = (self.rect.w - self.fit_inset.0 * 2.0).max(1.0);
        let avail_h = (self.rect.h - self.fit_inset.1 * 2.0).max(1.0);
        (avail_w / self.img.0)
            .min(avail_h / self.img.1)
            .max(0.001)
    }

    /// 「适应窗口」基准倍率：小图不放大糊屏（默认 1:1），大图完整适应。
    pub(crate) fn base_scale(&self) -> f32 {
        self.fit_scale().min(1.0)
    }

    /// 缩放上限：适应倍率 × 8 与绝对 8 倍取大，保证 4K 大图可放大超过 100%。
    pub(crate) fn max_scale(&self) -> f32 {
        (self.fit_scale() * 8.0).max(8.0)
    }

    pub(crate) fn clamp_scale(&self, scale: f32) -> f32 {
        let base = self.base_scale();
        let max = self.max_scale().max(base);
        if !scale.is_finite() || scale <= 0.0 {
            base
        } else {
            scale.clamp(base, max)
        }
    }

    /// 指定倍率下的图片渲染尺寸（像素）。
    pub(crate) fn content_size(&self, scale: f32) -> (f32, f32) {
        (
            (self.img.0 * scale).max(1.0),
            (self.img.1 * scale).max(1.0),
        )
    }

    pub(crate) fn is_at_fit(&self, scale: f32) -> bool {
        let base = self.base_scale();
        (scale - base).abs() <= base * 1e-3 + 1e-4
    }

    pub(crate) fn can_pan(&self, scale: f32) -> bool {
        let (w, h) = self.content_size(scale);
        w > self.rect.w + 0.5 || h > self.rect.h + 0.5
    }

    pub(crate) fn pointer_offset(&self, pointer: (f32, f32)) -> (f32, f32) {
        let (cx, cy) = self.center();
        (pointer.0 - cx, pointer.1 - cy)
    }

    /// 平移边界钳制：不足视口的轴居中归零，溢出的轴限制在图片边缘内。
    pub(crate) fn clamp_pan(&self, scale: f32, pan: (f32, f32)) -> (f32, f32) {
        let (w, h) = self.content_size(scale);
        (
            clamp_axis(pan.0, w, self.rect.w),
            clamp_axis(pan.1, h, self.rect.h),
        )
    }

    /// 当前缩放下图片在窗口坐标系中的可见矩形（与画布绝对定位公式一致）。
    pub(crate) fn image_rect(&self, scale: f32, pan: (f32, f32)) -> ViewerRect {
        let (w, h) = self.content_size(scale);
        ViewerRect::new(
            self.rect.x + (self.rect.w - w) * 0.5 + pan.0,
            self.rect.y + (self.rect.h - h) * 0.5 + pan.1,
            w,
            h,
        )
    }

    /// 指针是否按在图片本体上（详情预览拖出窗外判定用）。
    pub(crate) fn contains_image_point(
        &self,
        scale: f32,
        pan: (f32, f32),
        pointer: (f32, f32),
    ) -> bool {
        let rect = self.image_rect(scale, pan);
        pointer.0 >= rect.x
            && pointer.0 <= rect.x + rect.w
            && pointer.1 >= rect.y
            && pointer.1 <= rect.y + rect.h
    }
}

fn clamp_axis(pan: f32, content: f32, viewport: f32) -> f32 {
    let limit = ((content - viewport) * 0.5).max(0.0);
    if !pan.is_finite() {
        0.0
    } else {
        pan.clamp(-limit, limit)
    }
}

/// 手势环境（由平台能力层注入，避免 UI 层写 `target_os`）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ScrollEnv {
    pub is_linux: bool,
    pub is_wasm: bool,
}

impl ScrollEnv {
    pub(crate) fn current() -> Self {
        let caps = crate::platform::caps();
        Self {
            is_linux: caps.is_linux,
            is_wasm: caps.is_wasm,
        }
    }
}

/// Web 像素流单帧分类结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WebScrollKind {
    Mouse,
    Trackpad,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScrollOutcome {
    Handled,
    /// 请求切上一张/下一张（仅多图预览消费）。
    Navigate(isize),
}

/// 设备手势会话状态（触控板阶段、惯性尾流、轻扫锁与 Web 启发式会话锁）。
#[derive(Clone, Debug, Default)]
pub(crate) struct GestureState {
    /// 桌面端是否处于 Started 开启的触控板会话。
    touchpad_session: bool,
    /// Ended/Cancelled 之后的惯性尾流期（连续 Moved 不冷却就一直视为触控板惯性）。
    momentum_tail: bool,
    last_event_at: Option<Instant>,
    swipe_accum: f32,
    swipe_latched: bool,
    /// Linux Wayland：无 TouchPhase，按 180ms 静音分界。
    wayland_last_at: Option<Instant>,
    /// Web 启发式会话锁类型与最近事件时间。
    web_kind: Option<WebScrollKind>,
    web_locked_at: Option<Instant>,
}

impl GestureState {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn reset_swipe(&mut self) {
        self.swipe_accum = 0.0;
        self.swipe_latched = false;
    }

    /// 切图复位：只清空当前手势的累积位移，保留会话、惯性锁与单手势锁。
    fn clear_swipe_accum(&mut self) {
        self.swipe_accum = 0.0;
    }
}

fn elapsed_ms(older: Option<Instant>, now: Instant) -> Option<f32> {
    older.map(|t| now.saturating_duration_since(t).as_secs_f32() * 1000.0)
}

fn silence_exceeded(older: Option<Instant>, now: Instant, ms: u64) -> bool {
    older.is_none_or(|t| {
        now.saturating_duration_since(t) >= Duration::from_millis(ms)
    })
}

/// 统一图片查看器状态：内嵌进 `PreviewState` 与 `ImagePreview`。
pub(crate) struct ImageViewerState {
    /// 相对原图像素的绝对倍率；0.0 表示尚未同步视口（首帧前）。
    pub scale: f32,
    pub pan: (f32, f32),
    /// 鼠标拖拽上一帧窗口坐标；None = 未拖拽。
    pub drag: Option<(f32, f32)>,
    /// 本次按压是否发生了超过阈值的拖拽（用于拦截遮罩误关闭）。
    pub dragged: bool,
    /// 当前缩放模式：决定「适应 / 1:1」选中态，避免被恰好相同的百分比混淆。
    pub mode: ViewerZoomMode,
    pub gesture: GestureState,
    /// 透明图预览「切反色底」会话状态（默认跟随主题；切图/重开查看器复位）。
    pub checkerboard: crate::ui::checkerboard::CheckerboardToggle,
    /// 画布实测矩形回写槽（canvas prepaint 写入）。
    pub bounds: Rc<Cell<Option<ViewerRect>>>,
}

impl ImageViewerState {
    pub(crate) fn new() -> Self {
        Self {
            scale: 0.0,
            pan: (0.0, 0.0),
            drag: None,
            dragged: false,
            mode: ViewerZoomMode::Fit,
            gesture: GestureState::default(),
            checkerboard: Default::default(),
            bounds: Rc::new(Cell::new(None)),
        }
    }

    fn reset_view_transform(&mut self) {
        self.scale = 0.0;
        self.pan = (0.0, 0.0);
        self.drag = None;
        self.dragged = false;
        self.mode = ViewerZoomMode::Fit;
        self.checkerboard.reset();
    }

    /// 当前透明图预览是否使用深色棋盘格（默认跟随应用主题，点击「切反色底」后反转）。
    pub(crate) fn checkerboard_is_dark(&self, theme_is_dark: bool) -> bool {
        self.checkerboard.scheme_is_dark(theme_is_dark)
    }

    /// 「切反色底」：在浅色清透棋盘格与深色低对比棋盘格之间切换。
    pub(crate) fn toggle_checkerboard(&mut self) {
        self.checkerboard.toggle();
    }

    /// 切图复位（`preview_step`）：清空缩放/平移/拖拽，但保留进行中的 GestureState
    /// 会话、惯性尾流与单手势锁，仅清空当前手势累积位移，杜绝切图后惯性误缩放或连切。
    pub(crate) fn reset_for_step(&mut self) {
        self.reset_view_transform();
        self.gesture.clear_swipe_accum();
    }

    /// 关闭/新开全清：缩放、拖拽与全部手势/惯性状态一起清空，保留实测 bounds 槽。
    pub(crate) fn reset_all(&mut self) {
        self.reset_view_transform();
        self.gesture.reset();
    }

    /// 首次布局/视口变化时同步：适应态跟随新基准；1:1 保持原始像素，不被相同百分比改写。
    pub(crate) fn sync_viewport(&mut self, vp: &ViewerViewport) {
        if !self.scale.is_finite() || self.scale <= 0.0 {
            self.lock_fit(vp);
        } else {
            match self.mode {
                ViewerZoomMode::Fit => self.lock_fit(vp),
                ViewerZoomMode::Actual => {
                    self.scale = vp.clamp_scale(1.0);
                    self.pan = vp.clamp_pan(self.scale, self.pan);
                }
                ViewerZoomMode::Manual => {
                    self.scale = vp.clamp_scale(self.scale);
                    self.pan = vp.clamp_pan(self.scale, self.pan);
                    if vp.is_at_fit(self.scale) {
                        self.lock_fit(vp);
                    }
                }
            }
        }
        if !vp.can_pan(self.scale) {
            self.drag = None;
        }
    }

    /// 回到适应基准倍率并居中（视口同步与复位共用）。
    fn lock_fit(&mut self, vp: &ViewerViewport) {
        self.scale = vp.base_scale();
        self.pan = (0.0, 0.0);
        self.mode = ViewerZoomMode::Fit;
    }

    fn ensure_ready(&mut self, vp: &ViewerViewport) {
        self.sync_viewport(vp);
    }

    /// 「适应」选中态：按用户当前处于适应模式判定。
    pub(crate) fn is_fit(&self, _vp: &ViewerViewport) -> bool {
        self.mode == ViewerZoomMode::Fit
    }

    /// 「1:1」选中态：与适应互斥，按用户选择而非数值巧合判定。
    pub(crate) fn is_actual(&self, _vp: &ViewerViewport) -> bool {
        self.mode == ViewerZoomMode::Actual
    }

    /// 缩放以 `pointer` 为锚点：指针下的图像内容保持不动，结果含边界钳制。
    pub(crate) fn zoom_to_about(
        &mut self,
        vp: &ViewerViewport,
        new_scale: f32,
        pointer: (f32, f32),
    ) {
        self.ensure_ready(vp);
        let old = self.scale;
        let new = vp.clamp_scale(new_scale);
        if (new - old).abs() <= f32::EPSILON * old.max(1.0) {
            // 到达上限/下限：倍率停住，pan 纹丝不动（顶到上限继续上滚零平移）。
            self.scale = new;
            if vp.is_at_fit(new) && self.mode == ViewerZoomMode::Manual {
                self.mode = ViewerZoomMode::Fit;
            }
            return;
        }
        let offset = vp.pointer_offset(pointer);
        let k = if old > f32::EPSILON { new / old } else { 1.0 };
        let pan = (
            offset.0 - (offset.0 - self.pan.0) * k,
            offset.1 - (offset.1 - self.pan.1) * k,
        );
        self.scale = new;
        self.pan = vp.clamp_pan(new, pan);
        self.mode = if vp.is_at_fit(new) {
            ViewerZoomMode::Fit
        } else {
            ViewerZoomMode::Manual
        };
    }

    pub(crate) fn zoom_by_factor_about(
        &mut self,
        vp: &ViewerViewport,
        factor: f32,
        pointer: (f32, f32),
    ) {
        self.ensure_ready(vp);
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        self.zoom_to_about(vp, self.scale * factor, pointer);
    }

    pub(crate) fn zoom_wheel_px(
        &mut self,
        vp: &ViewerViewport,
        dy_px: f32,
        pointer: (f32, f32),
        rate: f32,
    ) {
        let factor = wheel_zoom_factor_with_rate(dy_px, rate);
        self.zoom_by_factor_about(vp, factor, pointer);
    }

    /// 触控板捏合：始终以捏合中心为锚点缩放。
    pub(crate) fn pinch(
        &mut self,
        vp: &ViewerViewport,
        delta: f32,
        pointer: (f32, f32),
        is_linux: bool,
    ) {
        let factor = pinch_zoom_factor(delta, is_linux);
        self.zoom_by_factor_about(vp, factor, pointer);
    }

    /// +/- 步进缩放，视口中心锚定。
    pub(crate) fn zoom_step(&mut self, vp: &ViewerViewport, zoom_in: bool) {
        let factor = if zoom_in { ZOOM_STEP_IN } else { ZOOM_STEP_OUT };
        self.zoom_by_factor_about(vp, factor, vp.center());
    }

    /// 双击：适应态智能放大到 1:1（大图）或 2×（小图）并以双击点为锚点；
    /// 放大/平移态再次双击一键复位适应并居中。
    pub(crate) fn double_click(&mut self, vp: &ViewerViewport, pointer: (f32, f32)) {
        self.ensure_ready(vp);
        if self.is_fit(vp) {
            let base = vp.base_scale();
            let target = if base < 1.0 - 1e-4 { 1.0 } else { base * 2.0 };
            self.zoom_to_about(vp, target, pointer);
            // 大图双击直达 1:1 高亮原倍；小图双击 2× 仍属手动缩放。
            if base < 1.0 - 1e-4 {
                self.mode = ViewerZoomMode::Actual;
            }
        } else {
            self.reset_fit(vp);
        }
    }

    /// 回到「适应窗口」基准倍率并居中（倍率胶囊 / 裸 0）。
    pub(crate) fn reset_fit(&mut self, vp: &ViewerViewport) {
        self.lock_fit(vp);
        self.cancel_drag();
        self.gesture.reset_swipe();
    }

    /// `1` 键/「1:1」按钮：切到 1:1 真实像素并居中（显式选择，覆盖恰好 100% 的适应倍率）。
    pub(crate) fn set_actual(&mut self, vp: &ViewerViewport) {
        self.scale = vp.clamp_scale(1.0);
        self.pan = (0.0, 0.0);
        self.mode = ViewerZoomMode::Actual;
        self.cancel_drag();
    }

    /// `Cmd/Ctrl+0`：适应 ↔ 1:1 切换并居中。
    pub(crate) fn toggle_actual(&mut self, vp: &ViewerViewport) {
        if self.is_actual(vp) {
            self.reset_fit(vp);
        } else {
            self.set_actual(vp);
        }
    }

    pub(crate) fn pan_by(&mut self, vp: &ViewerViewport, delta: (f32, f32)) {
        self.ensure_ready(vp);
        if !delta.0.is_finite() || !delta.1.is_finite() {
            return;
        }
        self.pan = vp.clamp_pan(self.scale, (self.pan.0 + delta.0, self.pan.1 + delta.1));
    }

    // ---------- 拖拽 ----------

    /// 画布内按下左键：仅图片溢出可平移时开始拖拽。
    pub(crate) fn drag_start(&mut self, vp: &ViewerViewport, pointer: (f32, f32)) -> bool {
        self.ensure_ready(vp);
        self.dragged = false;
        if !vp.can_pan(self.scale) {
            self.drag = None;
            return false;
        }
        self.drag = Some(pointer);
        true
    }

    /// 窗口级移动：返回是否产生状态变化（需要重绘）。
    /// `pressed_left == false` 时立刻自愈取消拖拽，杜绝粘手。
    pub(crate) fn drag_move(
        &mut self,
        vp: &ViewerViewport,
        pointer: (f32, f32),
        pressed_left: bool,
    ) -> bool {
        if !pressed_left {
            let had = self.drag.take().is_some();
            return had;
        }
        let Some(last) = self.drag else {
            return false;
        };
        let dx = pointer.0 - last.0;
        let dy = pointer.1 - last.1;
        if dx.abs() > 2.0 || dy.abs() > 2.0 {
            self.dragged = true;
        }
        self.drag = Some(pointer);
        if vp.can_pan(self.scale) {
            self.pan = vp.clamp_pan(self.scale, (self.pan.0 + dx, self.pan.1 + dy));
        }
        true
    }

    pub(crate) fn drag_end(&mut self) {
        self.drag = None;
    }

    pub(crate) fn cancel_drag(&mut self) {
        self.drag = None;
        self.dragged = false;
    }

    /// 切图/关闭/窗口失活：全量清空拖拽与手势状态。
    pub(crate) fn cancel_interaction(&mut self) {
        self.drag = None;
        self.dragged = false;
        self.gesture.reset();
    }

    // ---------- 滚轮 / 触控板统一分类器 ----------

    /// 四级设备分类：
    /// L1 Ctrl/Cmd+滚轮 与 Pinch 永远光标锚点缩放；
    /// L2 Lines 永远鼠标缩放（不叛变平移、不意外横向平移）；
    /// L3 桌面 Pixels 按 TouchPhase 会话区分触控板与 macOS 平滑鼠标（Mos/LinearMouse）；
    /// L4 Web Pixels 轻量启发式 + 250ms 会话锁。
    pub(crate) fn handle_scroll(
        &mut self,
        vp: &ViewerViewport,
        ev: &ScrollEvent,
        now: Instant,
        env: ScrollEnv,
        allow_swipe_nav: bool,
    ) -> ScrollOutcome {
        self.ensure_ready(vp);
        let pointer = (ev.position.x.as_f32(), ev.position.y.as_f32());
        let zoom_modifier = ev.modifiers.control || ev.modifiers.platform;
        let idle_ms = elapsed_ms(self.gesture.last_event_at, now);
        if idle_ms.is_none_or(|ms| ms > GESTURE_SILENCE_MS as f32) {
            // 静默超过冷却期：解锁轻扫单次锁并结束惯性尾流；手指仍按着的触控板会话
            // 在更长的超时前保持，避免中途停顿把后续 Moved 误判成平滑鼠标。
            self.gesture.reset_swipe();
            if self.gesture.momentum_tail {
                self.gesture.touchpad_session = false;
                self.gesture.momentum_tail = false;
            }
            if idle_ms.is_some_and(|ms| ms > 500.0) {
                self.gesture.touchpad_session = false;
            }
        }
        self.gesture.last_event_at = Some(now);

        match ev.delta {
            ScrollDelta::Lines(lines) => {
                let dy_px = lines.y * WHEEL_LINE_PX;
                if dy_px.abs() < 0.001 {
                    // Shift+滚轮 被系统改投到 delta.x：不误响应、不意外平移。
                    return ScrollOutcome::Handled;
                }
                let rate = if zoom_modifier && env.is_wasm {
                    WEB_CTRL_ZOOM_RATE
                } else {
                    WHEEL_RATE
                };
                self.zoom_wheel_px(vp, dy_px, pointer, rate);
                ScrollOutcome::Handled
            }
            ScrollDelta::Pixels(pixels) => {
                let dx = pixels.x.as_f32();
                let dy = pixels.y.as_f32();
                if zoom_modifier {
                    let rate = if env.is_wasm {
                        WEB_CTRL_ZOOM_RATE
                    } else {
                        WHEEL_RATE
                    };
                    self.zoom_wheel_px(vp, dy, pointer, rate);
                    return ScrollOutcome::Handled;
                }
                if env.is_wasm {
                    self.handle_web_pixels(vp, dx, dy, pointer, now, allow_swipe_nav)
                } else if env.is_linux {
                    self.handle_wayland_pixels(vp, dx, dy, now, allow_swipe_nav)
                } else {
                    self.handle_desktop_pixels(
                        vp,
                        dx,
                        dy,
                        ev.touch_phase,
                        pointer,
                        allow_swipe_nav,
                    )
                }
            }
            ScrollDelta::Pages(pages) => {
                let dy = pages.y * 600.0;
                if dy.abs() < 0.001 {
                    return ScrollOutcome::Handled;
                }
                let rate = if env.is_wasm {
                    WEB_CTRL_ZOOM_RATE
                } else {
                    WHEEL_RATE
                };
                if zoom_modifier {
                    self.zoom_wheel_px(vp, dy, pointer, rate);
                    ScrollOutcome::Handled
                } else {
                    self.handle_desktop_pixels(vp, 0.0, dy, ev.touch_phase, pointer, allow_swipe_nav)
                }
            }
        }
    }

    fn handle_desktop_pixels(
        &mut self,
        vp: &ViewerViewport,
        dx: f32,
        dy: f32,
        phase: TouchPhase,
        pointer: (f32, f32),
        allow_swipe_nav: bool,
    ) -> ScrollOutcome {
        match phase {
            TouchPhase::Started => {
                self.gesture.touchpad_session = true;
                self.gesture.momentum_tail = false;
                self.gesture.reset_swipe();
                self.trackpad_pixels(vp, dx, dy, allow_swipe_nav)
            }
            TouchPhase::Moved => {
                if self.gesture.touchpad_session || self.gesture.momentum_tail {
                    self.trackpad_pixels(vp, dx, dy, allow_swipe_nav)
                } else {
                    // 从未收到 Started 的平滑像素流 = macOS Mos/LinearMouse 平滑鼠标 → 缩放。
                    self.zoom_wheel_px(vp, dy, pointer, WHEEL_RATE);
                    ScrollOutcome::Handled
                }
            }
            TouchPhase::Ended | TouchPhase::Cancelled => {
                if self.gesture.touchpad_session {
                    self.gesture.touchpad_session = false;
                    self.gesture.momentum_tail = true;
                }
                ScrollOutcome::Handled
            }
        }
    }

    /// Linux Wayland 的触控板像素流没有 TouchPhase：按 180ms 静音分界识别新手势。
    fn handle_wayland_pixels(
        &mut self,
        vp: &ViewerViewport,
        dx: f32,
        dy: f32,
        now: Instant,
        allow_swipe_nav: bool,
    ) -> ScrollOutcome {
        let new_gesture = silence_exceeded(
            self.gesture.wayland_last_at,
            now,
            WAYLAND_SILENCE_MS,
        );
        if new_gesture {
            self.gesture.reset_swipe();
        }
        self.gesture.wayland_last_at = Some(now);
        self.trackpad_pixels(vp, dx, dy, allow_swipe_nav)
    }

    /// Web 像素流：会话锁（250ms）内沿用首次判定，避免流中反复横跳。
    fn handle_web_pixels(
        &mut self,
        vp: &ViewerViewport,
        dx: f32,
        dy: f32,
        pointer: (f32, f32),
        now: Instant,
        allow_swipe_nav: bool,
    ) -> ScrollOutcome {
        let previous = self.gesture.web_locked_at;
        let dt_ms = elapsed_ms(previous, now);
        let lock_expired = dt_ms.is_none_or(|ms| ms > WEB_SESSION_MS as f32);
        let kind = if lock_expired {
            self.gesture.reset_swipe();
            let kind = classify_web_pixels(dx, dy, dt_ms);
            self.gesture.web_kind = Some(kind);
            kind
        } else {
            self.gesture.web_kind.unwrap_or_else(|| classify_web_pixels(dx, dy, dt_ms))
        };
        self.gesture.web_locked_at = Some(now);
        match kind {
            WebScrollKind::Mouse => {
                self.zoom_wheel_px(vp, dy, pointer, WHEEL_RATE);
                ScrollOutcome::Handled
            }
            WebScrollKind::Trackpad => self.trackpad_pixels(vp, dx, dy, allow_swipe_nav),
        }
    }

    /// 触控板像素流：放大态 2D 平滑平移并钳制（绝不穿透切图）；未放大态竖滑忽略，
    /// 横滑按方向锁 + 累积阈值 + 单手势单次触发切换图片。
    fn trackpad_pixels(
        &mut self,
        vp: &ViewerViewport,
        dx: f32,
        dy: f32,
        allow_swipe_nav: bool,
    ) -> ScrollOutcome {
        if !vp.is_at_fit(self.scale) {
            self.pan = vp.clamp_pan(self.scale, (self.pan.0 + dx, self.pan.1 + dy));
            return ScrollOutcome::Handled;
        }
        let ax = dx.abs();
        let ay = dy.abs();
        if self.gesture.swipe_latched || ax <= 0.0 || ax < ay * SWIPE_DIRECTION_RATIO {
            return ScrollOutcome::Handled;
        }
        self.gesture.swipe_accum += dx;
        if self.gesture.swipe_accum.abs() < SWIPE_THRESHOLD_PX {
            return ScrollOutcome::Handled;
        }
        let direction = if self.gesture.swipe_accum > 0.0 { 1 } else { -1 };
        self.gesture.swipe_latched = true;
        self.gesture.swipe_accum = 0.0;
        if allow_swipe_nav {
            ScrollOutcome::Navigate(direction)
        } else {
            ScrollOutcome::Handled
        }
    }
}

/// Web 物理鼠标（大步长纯 Y）与触控板（带 X 分量 / 高频小脉冲）的轻量启发式。
pub(crate) fn classify_web_pixels(dx: f32, dy: f32, dt_ms: Option<f32>) -> WebScrollKind {
    if dx.abs() > 0.5 {
        return WebScrollKind::Trackpad;
    }
    if dy.abs() >= WEB_MOUSE_MIN_DY {
        return WebScrollKind::Mouse;
    }
    if dt_ms.is_some_and(|ms| ms < WEB_FAST_FRAME_MS) {
        return WebScrollKind::Trackpad;
    }
    WebScrollKind::Trackpad
}

#[cfg(test)]
#[path = "../../../tests/unit/ui_image_zoom_tests.rs"]
mod tests;
