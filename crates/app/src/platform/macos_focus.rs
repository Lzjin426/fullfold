//! macOS 主窗 firstResponder 守卫与原生子视图焦点归还。
//!
//! 守卫挂在 AppKit 应用级本地鼠标事件监视器上（左/右键按下），不依赖 GPUI
//! hitbox 命中链，因此 `.occlude()` 区域同样有效；回调内用 AppKit `hitTest:`
//! 区分 GPUI 主界面与仍然可见活跃的 WKWebView，点击 WebView 时不抢焦点。

#![allow(unexpected_cfgs)] // objc msg_send 宏内部的 cfg(feature = "cargo-clippy") 不是本 crate 的 feature

/// AppKit 鼠标按下命中目标分类（纯逻辑，可跨平台单测）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HitTarget {
    /// 命中目标 GPUIView：GPUI 主界面（含任意 `.occlude()` 区域，AppKit 层仍返回 GPUIView）。
    GpuiView,
    /// 命中仍然可见且挂在当前窗口上的 WKWebView 或其子视图：让点击自然处理，不抢焦点。
    ActiveWebView,
    /// 命中 GPUI 子树内 `acceptsFirstResponder = NO` 的纯展示原生视图：焦点仍应归 GPUIView。
    VisualOnlyView,
    /// 其它原生视图（标题栏控件、非本窗口）或未命中：不干预。
    OtherNative,
}

/// 由 AppKit 命中结果归类（纯函数）。
pub(crate) fn classify_hit_target(
    hit_is_gpui_view: bool,
    hit_inside_gpui: bool,
    hit_in_webview: bool,
    webview_active_in_window: bool,
    hit_accepts_first_responder: bool,
) -> HitTarget {
    if hit_is_gpui_view {
        return HitTarget::GpuiView;
    }
    if !hit_inside_gpui {
        return HitTarget::OtherNative;
    }
    if hit_in_webview {
        return if webview_active_in_window {
            HitTarget::ActiveWebView
        } else {
            // 隐藏/已卸载 WebView 不参与 AppKit hitTest，正常会落到 GPUIView；
            // 边界上若仍命中它，按 GPUI 主界面归还焦点。
            HitTarget::GpuiView
        };
    }
    if hit_accepts_first_responder {
        HitTarget::OtherNative
    } else {
        HitTarget::VisualOnlyView
    }
}

/// 是否应把事件窗口的 firstResponder 归还给目标 GPUIView（纯函数）。
pub(crate) fn focus_guard_should_return_to_gpui(
    target: HitTarget,
    responder_is_target_gpui: bool,
) -> bool {
    match target {
        HitTarget::GpuiView | HitTarget::VisualOnlyView => !responder_is_target_gpui,
        HitTarget::ActiveWebView | HitTarget::OtherNative => false,
    }
}

/// 应用退出后的守卫移除句柄：Drop 时移除 AppKit 事件监视器并释放令牌/block。
pub(crate) struct FocusMonitorGuard;

impl Drop for FocusMonitorGuard {
    fn drop(&mut self) {
        uninstall_focus_monitor();
    }
}

pub(crate) fn focus_monitor_guard() -> FocusMonitorGuard {
    FocusMonitorGuard
}

#[cfg(target_os = "macos")]
pub(crate) fn install_focus_monitor() {
    mac::install();
}

#[cfg(target_os = "macos")]
pub(crate) fn uninstall_focus_monitor() {
    mac::uninstall();
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn install_focus_monitor() {}

#[cfg(not(target_os = "macos"))]
pub(crate) fn uninstall_focus_monitor() {}

/// macOS 窗口事件级监视器与 AppKit 命中分类实现。
#[cfg(target_os = "macos")]
mod mac {
    use std::cell::{Cell, RefCell};
    use std::ffi::c_void;
    use std::ptr;

    use block2::RcBlock;
    use objc::runtime::{BOOL, Class, Object, NO};
    use objc::{class, msg_send, sel, sel_impl};

    use super::{classify_hit_target, focus_guard_should_return_to_gpui};

    /// `NSEventMaskLeftMouseDown | NSEventMaskRightMouseDown`：
    /// NSEventTypeLeftMouseDown=1、NSEventTypeRightMouseDown=3，掩码为 1<<type。
    const MOUSE_DOWN_EVENT_MASK: usize = (1 << 1) | (1 << 3);

    /// 与 AppKit `NSPoint` 同布局；objc crate 没有内置 CGPoint 编码。
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct NSPoint {
        x: f64,
        y: f64,
    }

    unsafe impl objc::Encode for NSPoint {
        fn encode() -> objc::Encoding {
            // SAFETY: "{CGPoint=dd}" 与 #[repr(C)] 的两个 f64 完全一致。
            unsafe { objc::Encoding::from_str("{CGPoint=dd}") }
        }
    }

    type MonitorBlock = RcBlock<dyn Fn(*mut c_void) -> *mut c_void>;

    struct MonitorState {
        monitor: *mut Object,
        _block: MonitorBlock,
    }

    impl Drop for MonitorState {
        fn drop(&mut self) {
            if self.monitor.is_null() {
                return;
            }
            unsafe {
                let _: () = msg_send![class!(NSEvent), removeMonitor: self.monitor];
                let _: () = msg_send![self.monitor, release];
            }
        }
    }

    thread_local! {
        /// 主线程独占：AppKit 本地事件监视器令牌与必须同寿的 block。
        static MONITOR: RefCell<Option<MonitorState>> = const { RefCell::new(None) };
        /// 防重入：回调内同步 AppKit 调用不再次进入自身逻辑。
        static HANDLING_EVENT: Cell<bool> = const { Cell::new(false) };
    }

    /// 仅主线程、应用级挂一次本地鼠标按下监视器；重复调用幂等。
    pub(super) fn install() {
        let is_main_thread = unsafe {
            let is_main: BOOL = msg_send![class!(NSThread), isMainThread];
            is_main != NO
        };
        if !is_main_thread {
            return;
        }
        if MONITOR.with(|slot| slot.borrow().is_some()) {
            return;
        }
        let block: MonitorBlock = RcBlock::new(move |event: *mut c_void| -> *mut c_void {
            if !event.is_null() {
                if HANDLING_EVENT.with(|busy| busy.replace(true)) {
                    return event;
                }
                // 回调跨 FFI，任何 panic 都不能外泄；始终返回原 event，不吞事件。
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
                    handle_mouse_down(event);
                }));
                HANDLING_EVENT.with(|busy| busy.set(false));
                let _ = outcome;
            }
            event
        });
        let block_ptr = RcBlock::as_ptr(&block) as *mut Object;
        let monitor: *mut Object = unsafe {
            msg_send![
                class!(NSEvent),
                addLocalMonitorForEventsMatchingMask: MOUSE_DOWN_EVENT_MASK
                handler: block_ptr
            ]
        };
        if monitor.is_null() {
            return;
        }
        unsafe {
            // 非 ARC：监视器令牌按 MRR 保留到移除时。
            let _: () = msg_send![monitor, retain];
        }
        MONITOR.with(|slot| {
            *slot.borrow_mut() = Some(MonitorState {
                monitor,
                _block: block,
            });
        });
    }

    pub(super) fn uninstall() {
        let state = MONITOR.with(|slot| slot.borrow_mut().take());
        drop(state);
    }

    unsafe fn is_kind_of(object: *mut Object, class: &Class) -> bool {
        if object.is_null() {
            return false;
        }
        let matched: BOOL = unsafe { msg_send![object, isKindOfClass: class] };
        matched != NO
    }

    /// 按 `event.window` 定位该窗口自己的 GPUIView（支持多个 Fullfold 窗口，不存窗口指针）。
    unsafe fn target_gpui_view(window: *mut Object) -> *mut Object {
        let Some(gpui_class) = Class::get("GPUIView") else {
            return ptr::null_mut();
        };
        let content: *mut Object = unsafe { msg_send![window, contentView] };
        if content.is_null() {
            return ptr::null_mut();
        }
        if unsafe { is_kind_of(content, gpui_class) } {
            return content;
        }
        let subviews: *mut Object = unsafe { msg_send![content, subviews] };
        if subviews.is_null() {
            return ptr::null_mut();
        }
        let count: usize = unsafe { msg_send![subviews, count] };
        for index in 0..count {
            let subview: *mut Object = unsafe { msg_send![subviews, objectAtIndex: index] };
            if unsafe { is_kind_of(subview, gpui_class) } {
                return subview;
            }
        }
        ptr::null_mut()
    }

    /// 与 GPUI 自身命中判定一致：以窗口坐标对 frame view（无则 content view）调用 AppKit `hitTest:`。
    unsafe fn appkit_hit_test(window: *mut Object, event: *mut Object) -> *mut Object {
        let content: *mut Object = unsafe { msg_send![window, contentView] };
        if content.is_null() {
            return ptr::null_mut();
        }
        let frame: *mut Object = unsafe { msg_send![content, superview] };
        let root = if frame.is_null() { content } else { frame };
        let point: NSPoint = unsafe { msg_send![event, locationInWindow] };
        unsafe { msg_send![root, hitTest: point] }
    }

    /// 从命中视图沿 superview 向上查找所属 WKWebView（WryWebView 是 WKWebView 子类）。
    unsafe fn enclosing_webview(view: *mut Object) -> Option<*mut Object> {
        let wk_class = Class::get("WKWebView")?;
        let mut current = view;
        while !current.is_null() {
            if unsafe { is_kind_of(current, wk_class) } {
                return Some(current);
            }
            current = unsafe { msg_send![current, superview] };
        }
        None
    }

    /// WebView 仍可见（自身与祖先均未隐藏）且属于当前事件窗口。
    unsafe fn webview_active_in_window(webview: *mut Object, window: *mut Object) -> bool {
        if webview.is_null() || window.is_null() {
            return false;
        }
        let hidden: BOOL = unsafe { msg_send![webview, isHiddenOrHasHiddenAncestor] };
        if hidden != NO {
            return false;
        }
        let webview_window: *mut Object = unsafe { msg_send![webview, window] };
        webview_window == window
    }

    unsafe fn handle_mouse_down(event: *mut c_void) {
        let event_obj = event as *mut Object;
        let window: *mut Object = unsafe { msg_send![event_obj, window] };
        if window.is_null() {
            return;
        }
        let gpui_view = unsafe { target_gpui_view(window) };
        if gpui_view.is_null() {
            return;
        }
        let hit = unsafe { appkit_hit_test(window, event_obj) };
        let hit_is_gpui = !hit.is_null() && hit == gpui_view;
        let hit_inside_gpui = if hit.is_null() {
            false
        } else if hit_is_gpui {
            true
        } else {
            let inside: BOOL = unsafe { msg_send![hit, isDescendantOf: gpui_view] };
            inside != NO
        };
        let mut hit_in_webview = false;
        let mut webview_active = false;
        if hit_inside_gpui && !hit_is_gpui && !hit.is_null() {
            if let Some(webview) = unsafe { enclosing_webview(hit) } {
                hit_in_webview = true;
                webview_active = unsafe { webview_active_in_window(webview, window) };
            }
        }
        let accepts_first_responder = if hit_inside_gpui && !hit_in_webview && !hit.is_null() {
            let accepts: BOOL = unsafe { msg_send![hit, acceptsFirstResponder] };
            accepts != NO
        } else {
            true
        };
        let target = classify_hit_target(
            hit_is_gpui,
            hit_inside_gpui,
            hit_in_webview,
            webview_active,
            accepts_first_responder,
        );
        let responder: *mut Object = unsafe { msg_send![window, firstResponder] };
        if focus_guard_should_return_to_gpui(target, responder == gpui_view) {
            let _: BOOL = unsafe { msg_send![window, makeFirstResponder: gpui_view] };
        }
    }
}

/// 移除原生子视图前：若 `view`（或其子视图）正握着键盘焦点，先交还给 `gpui`。
///
/// # Safety
///
/// `view` 与 `gpui` 必须是主线程上仍然存活的 `NSView` 指针。
#[cfg(target_os = "macos")]
pub(crate) unsafe fn give_up_focus_from_view(
    view: *mut objc::runtime::Object,
    gpui: *mut objc::runtime::Object,
) {
    use objc::runtime::{BOOL, NO, Object};
    use objc::{class, msg_send, sel, sel_impl};

    if view.is_null() || gpui.is_null() {
        return;
    }
    unsafe {
        let ns_window: *mut Object = msg_send![view, window];
        if ns_window.is_null() {
            return;
        }
        let responder: *mut Object = msg_send![ns_window, firstResponder];
        if responder.is_null() {
            return;
        }
        let holds_focus = if responder == view {
            true
        } else {
            let is_view: BOOL = msg_send![responder, isKindOfClass: class!(NSView)];
            if is_view == NO {
                false
            } else {
                let inside: BOOL = msg_send![responder, isDescendantOf: view];
                inside != NO
            }
        };
        if holds_focus {
            let _: BOOL = msg_send![ns_window, makeFirstResponder: gpui];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{HitTarget, classify_hit_target, focus_guard_should_return_to_gpui};

    #[test]
    fn gpui_surface_including_occluded_area_returns_focus_once() {
        // `.occlude()` 只是 GPUI 内部 hitbox，AppKit hitTest 仍返回目标 GPUIView。
        let target = classify_hit_target(true, true, false, false, true);
        assert_eq!(target, HitTarget::GpuiView);
        assert!(focus_guard_should_return_to_gpui(target, false), "NSWindow/非 GPUIView 持有焦点必须归还");
        assert!(!focus_guard_should_return_to_gpui(target, true), "已是目标 GPUIView 不重复调用");
    }

    #[test]
    fn visible_active_webview_keeps_focus() {
        let target = classify_hit_target(false, true, true, true, true);
        assert_eq!(target, HitTarget::ActiveWebView);
        assert!(!focus_guard_should_return_to_gpui(target, false));
        assert!(!focus_guard_should_return_to_gpui(target, true));
    }

    #[test]
    fn hidden_or_unloaded_webview_falls_back_to_gpui() {
        // 隐藏 WebView 祖先被命中：按 GPUI 主界面归还焦点。
        let hidden = classify_hit_target(false, true, true, false, true);
        assert_eq!(hidden, HitTarget::GpuiView);
        assert!(focus_guard_should_return_to_gpui(hidden, false));
        // 隐藏/卸载后 AppKit hitTest 自然返回 GPUIView。
        let unloaded = classify_hit_target(true, true, false, false, true);
        assert_eq!(unloaded, HitTarget::GpuiView);
        assert!(focus_guard_should_return_to_gpui(unloaded, false));
    }

    #[test]
    fn visual_only_native_view_declines_focus_and_restores_gpui() {
        let visual = classify_hit_target(false, true, false, false, false);
        assert_eq!(visual, HitTarget::VisualOnlyView);
        // 视图自身不接收焦点；若焦点已落在 GPUIView 则不重复调用。
        assert!(!focus_guard_should_return_to_gpui(visual, true));
        // 若此前焦点停在 NSWindow/失活 WebView，仍归还 GPUIView。
        assert!(focus_guard_should_return_to_gpui(visual, false));
        // 活跃 WebView 内点击绝不被抢走。
        assert!(!focus_guard_should_return_to_gpui(HitTarget::ActiveWebView, false));
    }

    #[test]
    fn other_native_or_outside_gpui_is_untouched() {
        let outside = classify_hit_target(false, false, false, false, true);
        assert_eq!(outside, HitTarget::OtherNative);
        assert!(!focus_guard_should_return_to_gpui(outside, false));
        let focusable = classify_hit_target(false, true, false, false, true);
        assert_eq!(focusable, HitTarget::OtherNative);
        assert!(!focus_guard_should_return_to_gpui(focusable, false));
    }

}
