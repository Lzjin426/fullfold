//! macOS 空格快看的原生虚化背板。
//!
//! 不抓屏、不申请屏幕录制权限：在 GPUI 视图（Metal 层）之上叠加一块
//! `NSVisualEffectView`（`.withinWindow` 混合），把本窗口画面真实柔和地虚化；
//! 用 `CAShapeLayer` 在虚化层上挖出一个**圆角**卡片孔，卡片仍由 GPUI 正常绘制。
//! 视图子类把 `hitTest:` 重写为返回 nil，鼠标事件原样穿透给 GPUI
//! （遮罩点击关闭、卡片交互都不受影响）。
//!
//! 隐藏时只把视图 `setHidden:`，不销毁；窗口关闭时随 `Drop` 一起移除。

/// GPUI 顶左原点的卡片矩形与入场透明度（逻辑像素）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlurFrame {
    pub card: (f32, f32, f32, f32),
    /// 入场动画透明度：与 GPUI 遮罩同步淡入淡出。
    pub alpha: f32,
    pub dark: bool,
}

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
        fn CGPathAddPath(path: *mut c_void, transform: *const c_void, other: *mut c_void);
        fn CGPathCreateCopyByTransformingPath(
            path: *mut c_void,
            transform: *const core_graphics::geometry::CGAffineTransform,
        ) -> *mut c_void;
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

    fn blur_view_class() -> Option<&'static Class> {
        static CLASS: OnceLock<Option<&'static Class>> = OnceLock::new();
        *CLASS.get_or_init(|| {
            let superclass = Class::get("NSVisualEffectView")?;
            if let Some(existing) = Class::get("FullfoldQuicklookBlurView") {
                return Some(existing);
            }
            let mut decl = ClassDecl::new("FullfoldQuicklookBlurView", superclass)?;
            // SAFETY: 签名与 `NSView.hitTest:` 一致（NSPoint 为两个 CGFloat）。
            unsafe {
                decl.add_method(
                    sel!(hitTest:),
                    blur_hit_test as extern "C" fn(&Object, Sel, NSPoint) -> *mut Object,
                );
            }
            Some(decl.register())
        })
    }

    struct Views {
        view: *mut Object,
        frame: (f64, f64, f64, f64),
        /// 遮罩生成参数：视图宽高 + 卡片 x/y/w/h。
        mask_key: (f64, f64, f64, f64, f64, f64),
        alpha: f64,
        dark: Option<bool>,
        hidden: bool,
    }

    impl Drop for Views {
        fn drop(&mut self) {
            unsafe {
                let _: () = msg_send![self.view, removeFromSuperview];
                let _: () = msg_send![self.view, release];
            }
        }
    }

    /// 用 `CAShapeLayer` + 反向绕序路径做「整块可见、卡片圆角镂空」的遮罩。
    ///
    /// 图层坐标由 `isGeometryFlipped` 决定：翻转时用 GPUI 顶左 y，否则翻转成左下 y。
    #[allow(unsafe_op_in_unsafe_fn)]
    unsafe fn apply_hole_mask(
        view: *mut Object,
        w: f64,
        h: f64,
        card: (f32, f32, f32, f32),
    ) -> *mut Object {
        let layer: *mut Object = msg_send![view, layer];
        if layer.is_null() {
            return ptr::null_mut();
        }
        let flipped: bool = msg_send![layer, isGeometryFlipped];
        let (hx, hy, hw, hh) = if flipped {
            super::mask_hole_rect(w, h, card)
        } else {
            let (hx, hy, hw, hh) = super::mask_hole_rect(w, h, card);
            (hx, h - hy - hh, hw, hh)
        };
        let path = CGPathCreateMutable();
        if path.is_null() {
            return ptr::null_mut();
        }
        CGPathAddRect(
            path,
            ptr::null(),
            CGRect::new(&CGPoint::new(0.0, 0.0), &CGSize::new(w, h)),
        );
        let radius = super::CARD_RADIUS.min(hw * 0.5).min(hh * 0.5);
        let hole_rect = CGRect::new(&CGPoint::new(hx, hy), &CGSize::new(hw, hh));
        // 反向绕序的圆角孔：镜像后的子路径与外墙绕序相反，nonzero 填充即挖空。
        // （同一绕序的 even-odd 规则在 NSVisualEffectView 的 backing layer 上不生效。）
        let hole = CGPathCreateMutable();
        CGPathAddRoundedRect(hole, ptr::null(), hole_rect, radius, radius);
        let transform = core_graphics::geometry::CGAffineTransform {
            a: -1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            tx: hx * 2.0 + hw,
            ty: 0.0,
        };
        let reversed = CGPathCreateCopyByTransformingPath(hole, &transform);
        if !reversed.is_null() {
            CGPathAddPath(path, ptr::null(), reversed);
            CGPathRelease(reversed);
        }
        CGPathRelease(hole);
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
                // within-window 虚化就只剩一层死白；这里放开透明合成与帧缓冲读取。
                let layer: *mut Object = msg_send![gpui, layer];
                if !layer.is_null() {
                    let _: () = msg_send![layer, setOpaque: NO];
                    let _: () = msg_send![layer, setFramebufferOnly: NO];
                }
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
                    *slot = Some(Views {
                        view,
                        frame: (0.0, 0.0, 0.0, 0.0),
                        mask_key: (0.0, 0.0, 0.0, 0.0, 0.0, 0.0),
                        alpha: -1.0,
                        dark: None,
                        hidden: false,
                    });
                }

                if let Some(views) = slot.as_mut() {
                    if views.frame != base_tuple {
                        let _: () = msg_send![views.view, setFrame: base];
                        views.frame = base_tuple;
                    }

                    let hole = super::mask_hole_rect(base_tuple.2, base_tuple.3, frame.card);
                    let mask_key = (base_tuple.2, base_tuple.3, hole.0, hole.1, hole.2, hole.3);
                    if views.mask_key != mask_key {
                        apply_hole_mask(views.view, base_tuple.2, base_tuple.3, frame.card);
                        views.mask_key = mask_key;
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

                    if views.hidden {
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
    fn mask_hole_is_clamped_inside_the_view() {
        let (x, y, w, h) = mask_hole_rect(800.0, 600.0, (-20.0, -30.0, 900.0, 700.0));
        assert_eq!(x, 0.0);
        assert_eq!(y, 0.0);
        assert!(w <= 800.0 && h <= 600.0);
        assert!(x + w <= 800.0 + 0.01 && y + h <= 600.0 + 0.01);
        assert_eq!(mask_hole_rect(0.0, 0.0, (10.0, 10.0, 0.0, 0.0)).2, 0.0);
    }
}
