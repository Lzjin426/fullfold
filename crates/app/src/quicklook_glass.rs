//! macOS 空格快看的原生虚化背板。
//!
//! 不抓屏、不申请屏幕录制权限：在 GPUI 视图（Metal 层）之上叠加一块
//! `NSVisualEffectView`（`.withinWindow` 混合），把本窗口画面真实柔和地虚化；
//! 用 `CAShapeLayer` 在虚化层上按保护区域并集挖空（视频卡片 / 静态图片快看法的主图与控件），
//! 被保护区域仍由 GPUI 正常绘制。视图子类把 `hitTest:` 重写为返回 nil，鼠标事件原样穿透
//! 给 GPUI（遮罩点击关闭、卡片交互都不受影响）。
//!
//! 隐藏时只把视图 `setHidden:`，不销毁；窗口关闭时随 `Drop` 一起移除。

/// 需要保持清晰的原生虚化镂空区域（GPUI 顶左逻辑像素，可重叠）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlurHole {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub radius: f32,
}

impl BlurHole {
    pub const fn rounded(x: f32, y: f32, w: f32, h: f32, radius: f32) -> Self {
        Self { x, y, w, h, radius }
    }
}

/// 静态图片快看跨平台布局保护状态（随预览状态创建/重置，渲染帧回写）。
#[derive(Default)]
pub struct ImageGlassState {
    /// 底部缩放胶囊实测矩形。
    pub ctrl_rect: std::rc::Rc<std::cell::Cell<Option<crate::ui::image_viewer::ViewerRect>>>,
    /// 当前帧主图与控件保护孔。
    pub holes: Vec<BlurHole>,
}

/// 原生窗口内虚化每帧参数：保护孔洞按并集挖空，孔外背景柔化（可降到 80% 饱和度）。
#[derive(Clone, Debug, PartialEq)]
pub struct BlurFrame {
    /// 主图、缩放胶囊、左右切图与关闭按钮等保护区域。
    pub holes: Vec<BlurHole>,
    /// 入场动画透明度：与 GPUI 遮罩同步淡入淡出。
    pub alpha: f32,
    pub dark: bool,
    /// 是否降低背景饱和度（静态图片快看启用；视频卡片保持原样）。
    pub desaturate: bool,
    /// 孔坐标是否已是 GPUI 顶左坐标系（静态图片快看）；视频卡片沿用历史居中卡片映射。
    pub holes_top_left: bool,
}

/// 静态图片快看背景目标饱和度（对齐主稿 `saturate(.8)`）。
pub const IMAGE_BACKDROP_SATURATION: f64 = 0.8;

/// 卡片圆角，与 `palette::RADIUS_DIALOG` 保持一致。
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub const CARD_RADIUS: f64 = 20.0;

/// 虚化遮罩里的镂空矩形（AppKit / CGContext 的左下原点）。
///
/// `view_h` 是虚化视图高度；卡片矩形是 GPUI 的顶左原点，因此需要翻转 y。
/// 返回 `(x, y, w, h)`，并夹紧到视图范围内。
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub fn mask_hole_rect(view_w: f64, view_h: f64, card: (f32, f32, f32, f32)) -> (f64, f64, f64, f64) {
    let (cx, cy, cw, ch) = (
        card.0 as f64,
        card.1 as f64,
        card.2 as f64,
        card.3 as f64,
    );
    let x = cx.clamp(0.0, view_w);
    let w = cw.max(0.0).min(view_w - x);
    let h = ch.max(0.0).min(view_h);
    let y = (view_h - cy - h).clamp(0.0, (view_h - h).max(0.0));
    (x, y, w, h)
}

/// 把保护孔夹紧到当前窗口范围；部分越界的孔退化为直角裁切，避免窗口边缘露出圆角缺口。
pub fn clamp_hole_to_view(view_w: f32, view_h: f32, hole: BlurHole) -> Option<BlurHole> {
    if view_w <= 0.0 || view_h <= 0.0 || hole.w <= 0.0 || hole.h <= 0.0 {
        return None;
    }
    let left = hole.x.max(0.0);
    let top = hole.y.max(0.0);
    let right = (hole.x + hole.w).min(view_w);
    let bottom = (hole.y + hole.h).min(view_h);
    let w = right - left;
    let h = bottom - top;
    if w <= 0.5 || h <= 0.5 {
        return None;
    }
    let fully_inside = hole.x >= -0.5
        && hole.y >= -0.5
        && hole.x + hole.w <= view_w + 0.5
        && hole.y + hole.h <= view_h + 0.5;
    Some(BlurHole::rounded(
        left,
        top,
        w,
        h,
        if fully_inside { hole.radius } else { 0.0 },
    ))
}

/// 把保护孔纵向位置映射到原生遮罩层坐标。
///
/// - `flipped=true` 时层为顶左原点；`holes_top_left=true` 保持原 y，不上下镜像。
/// - 视频卡片保留历史 `flipped` 映射（卡片本身居中，镜像前后一致）。
pub(crate) fn layer_hole_y(view_h: f64, y: f64, h: f64, flipped: bool, holes_top_left: bool) -> f64 {
    let flipped_y = view_h - y - h;
    match (holes_top_left, flipped) {
        (true, true) => y,
        (true, false) => flipped_y,
        (false, true) => flipped_y,
        (false, false) => y,
    }
}

#[cfg(target_os = "macos")]
#[allow(unexpected_cfgs)] // objc 宏内部的 `cfg(feature = "cargo-clippy")` 不是本 crate 的 feature
mod imp {
    use super::BlurFrame;
    use core_graphics::geometry::{CGPoint, CGRect, CGSize};
    use gpui_kit::Window;
    use objc::declare::ClassDecl;
    use objc::runtime::{Class, Object, Sel, NO, YES};
    use objc::{msg_send, sel, sel_impl};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::ptr;
    use std::sync::OnceLock;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGPathCreateMutable() -> *mut c_void;
        fn CGPathAddRect(path: *mut c_void, transform: *const c_void, rect: CGRect);
        fn CGPathAddRoundedRect(
            path: *mut c_void,
            transform: *const c_void,
            rect: CGRect,
            corner_width: f64,
            corner_height: f64,
        );
        fn CGPathRelease(path: *mut c_void);
        fn CGPathCreateCopyByUnioningPath(
            path: *mut c_void,
            mask_path: *mut c_void,
            even_odd_fill_rule: bool,
        ) -> *mut c_void;
        fn CGPathCreateCopyBySubtractingPath(
            path: *mut c_void,
            mask_path: *mut c_void,
            even_odd_fill_rule: bool,
        ) -> *mut c_void;
        #[cfg(test)]
        fn CGPathContainsPoint(
            path: *mut c_void,
            transform: *const c_void,
            point: CGPoint,
            even_odd_fill_rule: bool,
        ) -> bool;
    }

    /// 与 AppKit 的 `NSPoint` 同布局；`objc` crate 没有内置 CGPoint 的编码。
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct NSPoint {
        x: f64,
        y: f64,
    }

    unsafe impl objc::Encode for NSPoint {
        fn encode() -> objc::Encoding {
            // SAFETY: "{CGPoint=dd}" 与上面 #[repr(C)] 的两个 f64 完全一致。
            unsafe { objc::Encoding::from_str("{CGPoint=dd}") }
        }
    }

    /// 虚化层永远不参与命中测试：鼠标事件直接落到下面的 GPUI 视图。
    extern "C" fn blur_hit_test(_: &Object, _: Sel, _: NSPoint) -> *mut Object {
        ptr::null_mut()
    }

    /// 纯展示虚化层绝不接收键盘焦点，避免遮挡隐藏时 firstResponder 被原生层占走。
    extern "C" fn blur_accepts_first_responder(_: &Object, _: Sel) -> objc::runtime::BOOL {
        NO
    }

    fn blur_view_class() -> Option<&'static Class> {
        static CLASS: OnceLock<Option<&'static Class>> = OnceLock::new();
        *CLASS.get_or_init(|| {
            let superclass = Class::get("NSVisualEffectView")?;
            if let Some(existing) = Class::get("FullfoldQuicklookBlurView") {
                return Some(existing);
            }
            let mut decl = ClassDecl::new("FullfoldQuicklookBlurView", superclass)?;
            // SAFETY: 签名与 `NSView.hitTest:` / `NSResponder.acceptsFirstResponder` 一致。
            unsafe {
                decl.add_method(
                    sel!(hitTest:),
                    blur_hit_test as extern "C" fn(&Object, Sel, NSPoint) -> *mut Object,
                );
                decl.add_method(
                    sel!(acceptsFirstResponder),
                    blur_accepts_first_responder
                        as extern "C" fn(&Object, Sel) -> objc::runtime::BOOL,
                );
            }
            Some(decl.register())
        })
    }

    #[derive(Clone, Debug, PartialEq)]
    struct MaskKey {
        view_w: u32,
        view_h: u32,
        holes_top_left: bool,
        holes: Vec<(u32, u32, u32, u32, u32)>,
    }

    fn mask_key(view_w: f64, view_h: f64, frame: &super::BlurFrame) -> MaskKey {
        MaskKey {
            view_w: (view_w as f32).to_bits(),
            view_h: (view_h as f32).to_bits(),
            holes_top_left: frame.holes_top_left,
            holes: frame
                .holes
                .iter()
                .map(|h| {
                    (
                        h.x.to_bits(),
                        h.y.to_bits(),
                        h.w.to_bits(),
                        h.h.to_bits(),
                        h.radius.to_bits(),
                    )
                })
                .collect(),
        }
    }

    struct Views {
        view: *mut Object,
        /// 所属 GPUI 视图：移除前若焦点在虚化层内则归还给它。
        gpui: *mut Object,
        frame: (f64, f64, f64, f64),
        /// 最近一次应用到原生遮罩的视图尺寸与保护孔。
        mask_key: Option<MaskKey>,
        alpha: f64,
        dark: Option<bool>,
        desaturate: Option<bool>,
        hidden: bool,
        /// GPUI Metal 层的透明合成/帧缓冲读取属性是否已设置：只在首次创建或
        /// 从隐藏恢复可见时写一次，避免每帧重复 CoreAnimation 属性写入。
        layer_configured: bool,
    }

    impl Drop for Views {
        fn drop(&mut self) {
            unsafe {
                crate::platform::give_up_focus_from_view(self.view, self.gpui);
                let _: () = msg_send![self.view, removeFromSuperview];
                let _: () = msg_send![self.view, release];
            }
        }
    }

    /// 把 GPUI 顶左坐标的保护孔转换为 CAShapeLayer 坐标，并夹紧到视图内。
    fn layer_hole_rect(
        view_w: f64,
        view_h: f64,
        hole: super::BlurHole,
        flipped: bool,
        holes_top_left: bool,
    ) -> Option<(f64, f64, f64, f64, f64)> {
        let clamped = super::clamp_hole_to_view(view_w as f32, view_h as f32, hole)?;
        let (hx, _, hw, hh) = super::mask_hole_rect(
            view_w,
            view_h,
            (clamped.x, clamped.y, clamped.w, clamped.h),
        );
        let y = super::layer_hole_y(
            view_h,
            clamped.y as f64,
            clamped.h as f64,
            flipped,
            holes_top_left,
        );
        Some((hx, y, hw, hh, clamped.radius as f64))
    }

    /// 对多个保护区域先求并集，再从整窗遮罩中减去，重叠处不会反复反相把主图重新糊掉。
    #[allow(unsafe_op_in_unsafe_fn, unused_unsafe)]
    unsafe fn build_mask_path(
        view_w: f64,
        view_h: f64,
        holes: &[(f64, f64, f64, f64, f64)],
    ) -> *mut c_void {
        let outer = CGPathCreateMutable();
        if outer.is_null() {
            return ptr::null_mut();
        }
        CGPathAddRect(
            outer,
            ptr::null(),
            CGRect::new(&CGPoint::new(0.0, 0.0), &CGSize::new(view_w, view_h)),
        );
        let mut union: *mut c_void = ptr::null_mut();
        for &(hx, hy, hw, hh, radius) in holes {
            if hw <= 0.0 || hh <= 0.0 {
                continue;
            }
            let single = CGPathCreateMutable();
            if single.is_null() {
                continue;
            }
            let radius = radius.clamp(0.0, hw.min(hh) * 0.5);
            CGPathAddRoundedRect(
                single,
                ptr::null(),
                CGRect::new(&CGPoint::new(hx, hy), &CGSize::new(hw, hh)),
                radius,
                radius,
            );
            if union.is_null() {
                union = single;
            } else {
                let merged = CGPathCreateCopyByUnioningPath(union, single, false);
                CGPathRelease(union);
                CGPathRelease(single);
                if merged.is_null() {
                    CGPathRelease(outer);
                    return ptr::null_mut();
                }
                union = merged;
            }
        }
        if union.is_null() {
            return outer;
        }
        let cut = CGPathCreateCopyBySubtractingPath(outer, union, false);
        CGPathRelease(outer);
        CGPathRelease(union);
        cut
    }

    #[allow(unsafe_op_in_unsafe_fn, unused_unsafe)]
    unsafe fn apply_mask(
        view: *mut Object,
        w: f64,
        h: f64,
        holes: &[super::BlurHole],
        holes_top_left: bool,
    ) -> *mut Object {
        let layer: *mut Object = msg_send![view, layer];
        if layer.is_null() {
            return ptr::null_mut();
        }
        let flipped: bool = msg_send![layer, isGeometryFlipped];
        let layer_holes: Vec<(f64, f64, f64, f64, f64)> = holes
            .iter()
            .filter_map(|hole| layer_hole_rect(w, h, *hole, flipped, holes_top_left))
            .collect();
        let path = build_mask_path(w, h, &layer_holes);
        if path.is_null() {
            return ptr::null_mut();
        }
        let Some(shape_class) = Class::get("CAShapeLayer") else {
            CGPathRelease(path);
            return ptr::null_mut();
        };
        let shape: *mut Object = msg_send![shape_class, layer];
        let _: () = msg_send![shape, setFrame: CGRect::new(
            &CGPoint::new(0.0, 0.0),
            &CGSize::new(w, h),
        )];
        let _: () = msg_send![shape, setPath: path];
        CGPathRelease(path);
        let _: () = msg_send![layer, setMask: shape];
        // shape 来自 +layer（autorelease），setMask 会 retain，切勿再手动 release。
        layer
    }

    /// Core Image 可能在进程启动时尚未加载；仅在首次启用去饱和时按需加载一次。
    #[allow(unsafe_op_in_unsafe_fn)]
    unsafe fn ensure_core_image_loaded() -> bool {
        static LOADED: OnceLock<bool> = OnceLock::new();
        *LOADED.get_or_init(|| {
            if Class::get("CIFilter").is_some() {
                return true;
            }
            unsafe extern "C" {
                fn dlopen(path: *const i8, mode: i32) -> *mut c_void;
            }
            let handle = dlopen(
                c"/System/Library/Frameworks/CoreImage.framework/CoreImage".as_ptr(),
                1,
            );
            !handle.is_null() && Class::get("CIFilter").is_some()
        })
    }

    /// 创建 `CIColorControls(saturation = .8)`；滤镜创建失败只退化为无去饱和，不影响柔化。
    #[allow(unsafe_op_in_unsafe_fn, unused_unsafe)]
    unsafe fn make_desaturation_filter() -> *mut Object {
        if !ensure_core_image_loaded() {
            return ptr::null_mut();
        }
        let (Some(ci_cls), Some(ns_string), Some(ns_number)) = (
            Class::get("CIFilter"),
            Class::get("NSString"),
            Class::get("NSNumber"),
        ) else {
            return ptr::null_mut();
        };
        let filter_name: *mut Object = msg_send![
            ns_string,
            stringWithUTF8String: c"CIColorControls".as_ptr()
        ];
        let filter: *mut Object = msg_send![ci_cls, filterWithName: filter_name];
        if filter.is_null() {
            return ptr::null_mut();
        }
        let saturation: *mut Object = msg_send![
            ns_number,
            numberWithDouble: super::IMAGE_BACKDROP_SATURATION
        ];
        let key: *mut Object = msg_send![
            ns_string,
            stringWithUTF8String: c"inputSaturation".as_ptr()
        ];
        let _: () = msg_send![filter, setValue: saturation forKey: key];
        filter
    }

    /// 静态图片快看给原生背景柔化层加 `saturate(.8)`；视频卡片恢复无滤镜状态。
    #[allow(unsafe_op_in_unsafe_fn, unused_unsafe)]
    unsafe fn set_layer_desaturation(view: *mut Object, enabled: bool) {
        let layer: *mut Object = msg_send![view, layer];
        if layer.is_null() {
            return;
        }
        let _: () = msg_send![view, setLayerUsesCoreImageFilters: if enabled { YES } else { NO }];
        if !enabled {
            if let Some(array_cls) = Class::get("NSArray") {
                let empty: *mut Object = msg_send![array_cls, array];
                let _: () = msg_send![layer, setFilters: empty];
            }
            return;
        }
        let Some(ns_array) = Class::get("NSArray") else {
            return;
        };
        let filter = make_desaturation_filter();
        if filter.is_null() {
            return;
        }
        let filters: *mut Object = msg_send![ns_array, arrayWithObject: filter];
        let _: () = msg_send![layer, setFilters: filters];
    }

    #[cfg(test)]
    pub(crate) fn test_desaturation_filter_available() -> bool {
        unsafe { !make_desaturation_filter().is_null() }
    }

    #[cfg(test)]
    pub(crate) fn test_mask_path_contains(
        view_w: f64,
        view_h: f64,
        holes: &[(f64, f64, f64, f64, f64)],
        x: f64,
        y: f64,
    ) -> bool {
        unsafe {
            let path = build_mask_path(view_w, view_h, holes);
            if path.is_null() {
                return false;
            }
            let hit = CGPathContainsPoint(path, ptr::null(), CGPoint::new(x, y), false);
            CGPathRelease(path);
            hit
        }
    }

    /// 关闭 GPUI Metal 背层的 opaque/framebufferOnly，让同窗虚化层能读到其画面。
    fn configure_layer(layer: *mut Object) {
        if layer.is_null() {
            return;
        }
        unsafe {
            let _: () = msg_send![layer, setOpaque: NO];
            let _: () = msg_send![layer, setFramebufferOnly: NO];
        }
    }

    #[derive(Default)]
    pub struct NativeQuicklookBlur {
        views: RefCell<Option<Views>>,
    }

    impl NativeQuicklookBlur {
        /// 每帧同步：`None` 表示当前不需要原生虚化（关闭 / 非快看 / 动画结束）。
        pub fn sync(&self, frame: Option<BlurFrame>, window: &Window) {
            let Some(class) = blur_view_class() else {
                return;
            };
            let mut slot = self.views.borrow_mut();

            let Some(frame) = frame.filter(|f| f.alpha > 0.001) else {
                if let Some(views) = slot.as_mut() {
                    if !views.hidden {
                        unsafe {
                            let _: () = msg_send![views.view, setHidden: YES];
                        }
                        views.hidden = true;
                        // 下次隐藏→可见切换时重新写一次 Metal 层属性。
                        views.layer_configured = false;
                    }
                }
                return;
            };

            let Ok(handle) = HasWindowHandle::window_handle(window) else {
                return;
            };
            let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
                return;
            };

            unsafe {
                let gpui = handle.ns_view.as_ptr() as *mut Object;
                let parent: *mut Object = msg_send![gpui, superview];
                if parent.is_null() {
                    return;
                }
                // GPUI 的 Metal 背层默认 opaque + framebufferOnly，窗口合成器读不到它的画面，
                // within-window 虚化就只剩一层死白；属性只在首次创建或隐藏→可见切换时设置一次。
                let layer: *mut Object = msg_send![gpui, layer];
                let base: CGRect = msg_send![gpui, frame];
                let base_tuple = (
                    base.origin.x as f64,
                    base.origin.y as f64,
                    base.size.width as f64,
                    base.size.height as f64,
                );

                if slot.is_none() {
                    let view: *mut Object = msg_send![class, alloc];
                    let view: *mut Object = msg_send![view, initWithFrame: base];
                    // withinWindow 混合要求视图自身开启 layer-backing，否则只剩材质底色。
                    let _: () = msg_send![view, setWantsLayer: YES];
                    // Sidebar：为「窗口内叠加、虚化下层内容」设计的半透明材质。
                    let _: () = msg_send![view, setMaterial: 7isize];
                    // NSVisualEffectBlendingModeWithinWindow：虚化同一窗口里位于其下方的画面。
                    let _: () = msg_send![view, setBlendingMode: 1isize];
                    let _: () = msg_send![view, setState: 1isize];
                    let _: () = msg_send![parent, addSubview: view positioned: 1isize relativeTo: gpui];
                    configure_layer(layer);
                    *slot = Some(Views {
                        view,
                        gpui,
                        frame: (0.0, 0.0, 0.0, 0.0),
                        mask_key: None,
                        alpha: -1.0,
                        dark: None,
                        desaturate: None,
                        hidden: false,
                        layer_configured: true,
                    });
                }

                if let Some(views) = slot.as_mut() {
                    if views.frame != base_tuple {
                        let _: () = msg_send![views.view, setFrame: base];
                        views.frame = base_tuple;
                    }

                    let next_mask_key = mask_key(base_tuple.2, base_tuple.3, &frame);
                    if views.mask_key.as_ref() != Some(&next_mask_key) {
                        let applied = apply_mask(
                            views.view,
                            base_tuple.2,
                            base_tuple.3,
                            &frame.holes,
                            frame.holes_top_left,
                        );
                        if applied.is_null() {
                            // 保护孔构建失败时宁可退回无虚化的普通遮罩，也不盖住主图/控件。
                            if !views.hidden {
                                let _: () = msg_send![views.view, setHidden: YES];
                                views.hidden = true;
                                views.layer_configured = false;
                            }
                            return;
                        }
                        views.mask_key = Some(next_mask_key);
                    }

                    if views.dark != Some(frame.dark) {
                        let name = if frame.dark {
                            c"NSAppearanceNameDarkAqua"
                        } else {
                            c"NSAppearanceNameAqua"
                        };
                        if let (Some(ns_str), Some(ns_app)) =
                            (Class::get("NSString"), Class::get("NSAppearance"))
                        {
                            let s: *mut Object =
                                msg_send![ns_str, stringWithUTF8String: name.as_ptr()];
                            let look: *mut Object = msg_send![ns_app, appearanceNamed: s];
                            let _: () = msg_send![views.view, setAppearance: look];
                        }
                        views.dark = Some(frame.dark);
                    }

                    if views.desaturate != Some(frame.desaturate) {
                        set_layer_desaturation(views.view, frame.desaturate);
                        views.desaturate = Some(frame.desaturate);
                    }

                    if views.hidden {
                        if !views.layer_configured {
                            configure_layer(layer);
                            views.layer_configured = true;
                        }
                        let _: () = msg_send![views.view, setHidden: NO];
                        views.hidden = false;
                    }

                    let alpha = frame.alpha.clamp(0.0, 1.0) as f64;
                    if (views.alpha - alpha).abs() > 0.001 {
                        let _: () = msg_send![views.view, setAlphaValue: alpha];
                        views.alpha = alpha;
                    }
                }
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use super::BlurFrame;
    use gpui_kit::Window;

    #[derive(Default)]
    pub struct NativeQuicklookBlur;

    impl NativeQuicklookBlur {
        pub fn sync(&self, _frame: Option<BlurFrame>, _window: &Window) {}
    }
}

pub use imp::NativeQuicklookBlur;

/// 当前平台是否具备原生窗口内虚化（macOS 且系统提供 `NSVisualEffectView`）。
pub fn supported() -> bool {
    #[cfg(target_os = "macos")]
    {
        objc::runtime::Class::get("NSVisualEffectView").is_some()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn mask_hole_flips_gpui_top_left_into_appkit_bottom_left() {
        let (x, y, w, h) = mask_hole_rect(1000.0, 800.0, (200.0, 100.0, 600.0, 500.0));
        assert_eq!((x, y, w, h), (200.0, 200.0, 600.0, 500.0));
        // 卡片居中的常见情况：上下留白相等时翻转前后 y 相同。
        let (_, y, _, _) = mask_hole_rect(1000.0, 800.0, (200.0, 150.0, 600.0, 500.0));
        assert_eq!(y, 150.0);
    }

    #[::core::prelude::v1::test]
    fn clamp_hole_clips_partial_and_drops_tiny() {
        let partial = clamp_hole_to_view(
            400.0,
            300.0,
            BlurHole::rounded(-20.0, 100.0, 100.0, 80.0, 5.0),
        )
        .unwrap();
        assert_eq!((partial.x, partial.y, partial.w, partial.h), (0.0, 100.0, 80.0, 80.0));
        assert_eq!(partial.radius, 0.0, "越界裁切后不能保留圆角");
        let inside =
            clamp_hole_to_view(400.0, 300.0, BlurHole::rounded(20.0, 30.0, 40.0, 50.0, 8.0))
                .unwrap();
        assert_eq!(inside, BlurHole::rounded(20.0, 30.0, 40.0, 50.0, 8.0));
        assert!(clamp_hole_to_view(400.0, 300.0, BlurHole::rounded(400.0, 0.0, 10.0, 10.0, 5.0)).is_none());
        assert!(clamp_hole_to_view(0.0, 300.0, BlurHole::rounded(0.0, 0.0, 10.0, 10.0, 5.0)).is_none());
    }

    #[::core::prelude::v1::test]
    fn image_holes_keep_top_and_bottom_orientation_without_mirroring() {
        // 非对称静态图孔：右上关闭(top=20) 与底部胶囊(top=1023, h=40) 在 flipped 原生层都必须不镜像。
        assert_eq!(layer_hole_y(1080.0, 20.0, 34.0, true, true), 20.0);
        assert_eq!(layer_hole_y(1080.0, 1023.0, 40.0, true, true), 1023.0);
        // 非 flipped 层转换为 AppKit 左下坐标。
        assert_eq!(layer_hole_y(1080.0, 20.0, 34.0, false, true), 1026.0);
        assert_eq!(layer_hole_y(1080.0, 1023.0, 40.0, false, true), 17.0);
        // 视频卡片保留历史映射；卡片居中时镜像前后相等，不影响既有视频快看。
        assert_eq!(layer_hole_y(1080.0, 20.0, 34.0, true, false), 1026.0);
        assert_eq!(layer_hole_y(1080.0, 240.0, 600.0, true, false), 240.0);
        assert_eq!(layer_hole_y(1080.0, 240.0, 600.0, false, false), 240.0);
    }

    #[cfg(target_os = "macos")]
    #[::core::prelude::v1::test]
    fn core_image_desaturation_filter_builds_on_this_os() {
        assert!(
            imp::test_desaturation_filter_available(),
            "CIColorControls 滤镜必须可创建，否则图片快看去饱和会静默退化"
        );
    }

    #[cfg(target_os = "macos")]
    #[::core::prelude::v1::test]
    fn overlapping_protection_holes_are_unioned_before_subtraction() {
        // 两个重叠孔在层坐标中并集后统一扣除：重叠处仍挖空，不能二次反相把画面重新糊掉。
        let holes = [
            (50.0, 50.0, 100.0, 100.0, 10.0),
            (100.0, 100.0, 100.0, 100.0, 10.0),
        ];
        assert!(imp::test_mask_path_contains(400.0, 300.0, &holes, 10.0, 10.0), "孔外保留虚化");
        assert!(!imp::test_mask_path_contains(400.0, 300.0, &holes, 70.0, 70.0), "孔 A 内清晰");
        assert!(
            !imp::test_mask_path_contains(400.0, 300.0, &holes, 120.0, 120.0),
            "重叠区取并集后仍应清晰"
        );
        assert!(!imp::test_mask_path_contains(400.0, 300.0, &holes, 180.0, 180.0), "孔 B 内清晰");
        assert!(imp::test_mask_path_contains(400.0, 300.0, &holes, 350.0, 20.0), "孔外背景柔化");
    }

    #[::core::prelude::v1::test]
    fn mask_hole_is_clamped_inside_the_view() {
        let (x, y, w, h) = mask_hole_rect(800.0, 600.0, (-20.0, -30.0, 900.0, 700.0));
        assert_eq!(x, 0.0);
        assert_eq!(y, 0.0);
        assert!(w <= 800.0 && h <= 600.0);
        assert!(x + w <= 800.0 + 0.01 && y + h <= 600.0 + 0.01);
        assert_eq!(mask_hole_rect(0.0, 0.0, (10.0, 10.0, 0.0, 0.0)).2, 0.0);
    }
}
