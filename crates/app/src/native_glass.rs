//! macOS 原生液态玻璃侧栏（`NSGlassEffectView`，对齐 Quiet.md `native_header.rs`）：
//! 在 GPUI 的 `NSView` 正下方挂载 Apple 原生 `NSGlassEffectView`，宽度比侧栏多延展 12pt
//! 压在纯白实体画布下方（自动隐藏玻璃右缘高光边），随侧栏拖动、收起、全屏与深浅主题实时同步。

#[cfg(target_os = "macos")]
#[allow(unexpected_cfgs)]
mod mac {
    use core_graphics::geometry::{CGRect, CGSize};
    use gpui_kit::Window;
    use objc::runtime::{Class, Object, NO, YES};
    use objc::{msg_send, sel, sel_impl};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::cell::RefCell;

    /// 玻璃向右多延展 12pt，藏进实体主画布底下以消除玻璃自身右缘描边。
    const UNDERLAP: f64 = 12.0;

    pub fn supported() -> bool {
        Class::get("NSGlassEffectView").is_some()
    }

    struct GlassView {
        view: *mut Object,
        frame: CGRect,
        hidden: bool,
        dark: Option<bool>,
    }

    #[derive(Default)]
    pub struct NativeSidebarGlass {
        slot: RefCell<Option<GlassView>>,
    }

    impl NativeSidebarGlass {
        pub fn sync(&self, width: f32, dark: bool, fullscreen: bool, window: &Window) {
            if !supported() {
                return;
            }
            let Ok(handle) = HasWindowHandle::window_handle(window) else {
                return;
            };
            let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
                return;
            };

            let visible_w = if fullscreen || width <= 0.5 {
                0.0
            } else {
                width as f64 + UNDERLAP
            };

            unsafe {
                let gpui = handle.ns_view.as_ptr() as *mut Object;
                let parent: *mut Object = msg_send![gpui, superview];
                if parent.is_null() {
                    return;
                }
                let base: CGRect = msg_send![gpui, frame];
                let frame = CGRect::new(&base.origin, &CGSize::new(visible_w, base.size.height));
                let mut slot = self.slot.borrow_mut();

                if slot.is_none() && visible_w > 0.0 {
                    if let Some(cls) = Class::get("NSGlassEffectView") {
                        let view: *mut Object = msg_send![cls, alloc];
                        let view: *mut Object = msg_send![view, initWithFrame: frame];
                        let _: () = msg_send![view, setCornerRadius: 0.0f64];
                        // NSWindowOrderingMode::NSWindowBelow = -1，把原生液态玻璃放在 GPUI 表面正下方
                        let _: () = msg_send![parent, addSubview: view positioned: -1isize relativeTo: gpui];
                        *slot = Some(GlassView {
                            view,
                            frame,
                            hidden: false,
                            dark: None,
                        });
                    }
                }

                if let Some(glass) = slot.as_mut() {
                    let changed = glass.frame.origin.x != frame.origin.x
                        || glass.frame.origin.y != frame.origin.y
                        || glass.frame.size.width != frame.size.width
                        || glass.frame.size.height != frame.size.height;
                    if changed {
                        let _: () = msg_send![glass.view, setFrame: frame];
                        glass.frame = frame;
                    }

                    if glass.dark != Some(dark) {
                        let name = if dark {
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
                            let _: () = msg_send![glass.view, setAppearance: look];
                            glass.dark = Some(dark);
                        }
                    }

                    let hidden = visible_w <= 0.0;
                    if hidden != glass.hidden {
                        let _: () = msg_send![glass.view, setHidden: if hidden { YES } else { NO }];
                        glass.hidden = hidden;
                    }
                }
            }
        }
    }

    impl Drop for GlassView {
        fn drop(&mut self) {
            unsafe {
                let _: () = msg_send![self.view, removeFromSuperview];
                let _: () = msg_send![self.view, release];
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod mac {
    use gpui_kit::Window;

    pub fn supported() -> bool {
        false
    }

    #[derive(Default)]
    pub struct NativeSidebarGlass;

    impl NativeSidebarGlass {
        pub fn sync(&self, _width: f32, _dark: bool, _fullscreen: bool, _window: &Window) {}
    }
}

pub use mac::{supported, NativeSidebarGlass};
