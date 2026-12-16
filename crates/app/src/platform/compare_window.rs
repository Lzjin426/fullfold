//! 独立对照窗的平台窗口能力：真正把窗口设为系统级置顶（Always-on-Top）。
//!
//! UI 层只调用本模块，不出现任何 `target_os` 分支：
//! - Windows：`SetWindowPos(HWND_TOPMOST / HWND_NOTOPMOST)`，保留尺寸与激活态；
//! - macOS：`-[NSWindow setLevel:]`，置顶用 `NSFloatingWindowLevel`，复原用 `NSNormalWindowLevel`；
//! - Linux / wasm：没有可用的原生窗口句柄依赖，优雅退化为无操作（返回 `false`）。

use gpui_kit::Window;

/// 光标当前是否真实位于窗口范围内（含 Windows 拖动标题区等非客户区）。
///
/// Windows 的 HTCAPTION 区域会让 `Window::is_window_hovered()` 误报为 false，
/// 对照窗顶栏热区需要平台级坐标兜底，避免移入顶部时顶栏闪隐。
pub(crate) fn pointer_inside_window(window: &Window) -> bool {
    #[cfg(target_os = "windows")]
    {
        windows_impl::pointer_inside_window(window)
    }
    #[cfg(not(target_os = "windows"))]
    {
        window.is_window_hovered()
    }
}

pub(crate) const fn supports_original_drag() -> bool {
    cfg!(target_os = "macos")
}

pub(crate) fn start_original_drag(
    window: &Window,
    original: &std::path::Path,
    thumbnail: Option<&std::path::Path>,
) -> bool {
    #[cfg(target_os = "macos")]
    {
        macos_impl::start_original_drag(window, original, thumbnail)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (window, original, thumbnail);
        false
    }
}

/// 设置或取消系统级窗口置顶；返回平台是否成功执行。
///
/// 失败时保持窗口现状，由调用方决定 UI 是否退回原状态。
pub(crate) fn set_always_on_top(window: &Window, pinned: bool) -> bool {
    #[cfg(target_os = "windows")]
    {
        windows_impl::set_always_on_top(window, pinned)
    }
    #[cfg(target_os = "macos")]
    {
        macos_impl::set_always_on_top(window, pinned)
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = (window, pinned);
        false
    }
}

/// Conversion between GPUI viewport coordinates and global logical screen coordinates.
pub(crate) fn global_point(window: &Window, local: (f32, f32)) -> (f32, f32) {
    #[cfg(target_os = "macos")]
    if let Some(point) = macos_impl::global_point(window, local) {
        return point;
    }
    let bounds = window.bounds();
    (
        bounds.origin.x.as_f32() + local.0,
        bounds.origin.y.as_f32() + local.1,
    )
}

/// GPUI's macOS display bounds and window creation positions are display-relative.
pub(crate) fn screen_coordinates(id: gpui_kit::DisplayId) -> ((f32, f32), (f32, f32)) {
    #[cfg(target_os = "macos")]
    {
        macos_impl::screen_coordinates(id)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = id;
        ((0., 0.), (0., 0.))
    }
}

pub(crate) fn show_pinned_first_frame(window: &mut Window) {
    #[cfg(target_os = "macos")]
    if let Some(native) = macos_impl::native_window(window) {
        unsafe {
            use objc::{msg_send, sel, sel_impl};
            let _: () = msg_send![native, orderFrontRegardless];
        }
    }
    window.refresh();
}

#[cfg(target_os = "macos")]
use super::compare_window_motion as preview_motion;
use super::compare_window_motion::PreviewFrame;
#[path = "compare_window_preview.rs"]
mod preview;
pub(crate) use preview::DragPreview;

#[cfg(any(target_os = "macos", test))]
pub(crate) fn anchored_preview_origin(pointer: (f32, f32), grab: (f32, f32)) -> (f32, f32) {
    (pointer.0 - grab.0, pointer.1 - grab.1)
}

#[cfg(target_os = "windows")]
mod windows_impl {
    use gpui_kit::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::{HWND, POINT, RECT};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, GetWindowRect, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOSIZE, SetWindowPos,
    };

    pub(super) fn pointer_inside_window(window: &Window) -> bool {
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return window.is_window_hovered();
        };
        let RawWindowHandle::Win32(raw) = handle.as_raw() else {
            return window.is_window_hovered();
        };
        let hwnd = HWND(raw.hwnd.get() as *mut core::ffi::c_void);
        let mut cursor = POINT::default();
        let mut rect = RECT::default();
        unsafe {
            if GetCursorPos(&mut cursor).is_err() || GetWindowRect(hwnd, &mut rect).is_err() {
                return window.is_window_hovered();
            }
        }
        cursor.x >= rect.left
            && cursor.x < rect.right
            && cursor.y >= rect.top
            && cursor.y < rect.bottom
    }

    pub(super) fn set_always_on_top(window: &Window, pinned: bool) -> bool {
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return false;
        };
        let RawWindowHandle::Win32(raw) = handle.as_raw() else {
            return false;
        };
        let hwnd = HWND(raw.hwnd.get() as *mut core::ffi::c_void);
        let insert_after = if pinned { HWND_TOPMOST } else { HWND_NOTOPMOST };
        // 只改 Z 序层级：不移动、不改尺寸、不抢焦点，保持对照窗原有位置与激活态。
        unsafe {
            SetWindowPos(
                hwnd,
                Some(insert_after),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
            .is_ok()
        }
    }
}

#[cfg(target_os = "macos")]
#[allow(unexpected_cfgs)] // objc 宏内部的 `cfg(feature = "cargo-clippy")` 不是本 crate 的 feature
mod macos_impl {
    use super::PreviewFrame;
    use gpui_kit::Window;
    use objc::runtime::Object;
    use objc::{msg_send, sel, sel_impl};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    /// AppKit `NSWindowLevel`：普通窗口 0，浮动置顶 3（高于普通窗口、低于弹窗/屏保）。
    const NS_NORMAL_WINDOW_LEVEL: isize = 0;
    const NS_FLOATING_WINDOW_LEVEL: isize = 3;

    pub(super) fn native_window(window: &Window) -> Option<*mut Object> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::AppKit(raw) = handle.as_raw() else {
            return None;
        };
        let native: *mut Object =
            unsafe { msg_send![raw.ns_view.as_ptr().cast::<Object>(), window] };
        (!native.is_null()).then_some(native)
    }

    pub(super) fn set_always_on_top(window: &Window, pinned: bool) -> bool {
        let Some(native) = native_window(window) else {
            return false;
        };
        let level = if pinned {
            NS_FLOATING_WINDOW_LEVEL
        } else {
            NS_NORMAL_WINDOW_LEVEL
        };
        unsafe {
            let _: () = msg_send![native, setLevel: level];
            // Pinned comparisons can accompany a fullscreen source window.
            let behavior: usize = msg_send![native, collectionBehavior];
            let auxiliary = 1usize << 8; // NSWindowCollectionBehaviorFullScreenAuxiliary
            let behavior = if pinned {
                behavior | auxiliary
            } else {
                behavior & !auxiliary
            };
            let _: () = msg_send![native, setCollectionBehavior: behavior];
            let current: isize = msg_send![native, level];
            current == level
        }
    }

    // These are the 64-bit AppKit geometry ABI types used by the selectors below.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Point {
        x: f64,
        y: f64,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Size {
        w: f64,
        h: f64,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Rect {
        origin: Point,
        size: Size,
    }

    unsafe impl objc::Encode for Point {
        fn encode() -> objc::Encoding {
            unsafe { objc::Encoding::from_str("{CGPoint=dd}") }
        }
    }
    unsafe impl objc::Encode for Size {
        fn encode() -> objc::Encoding {
            unsafe { objc::Encoding::from_str("{CGSize=dd}") }
        }
    }
    unsafe impl objc::Encode for Rect {
        fn encode() -> objc::Encoding {
            unsafe { objc::Encoding::from_str("{CGRect={CGPoint=dd}{CGSize=dd}}") }
        }
    }

    use core_graphics::display::CGDisplay;
    use objc::{
        class,
        runtime::{NO, YES},
    };
    use std::{path::Path, ptr::null_mut};

    fn primary_height() -> f64 {
        CGDisplay::main().bounds().size.height
    }

    pub(super) fn screen_coordinates(id: gpui_kit::DisplayId) -> ((f32, f32), (f32, f32)) {
        let frame = CGDisplay::new(u64::from(id) as u32).bounds();
        let x = frame.origin.x as f32;
        let y = frame.origin.y as f32;
        let appkit_y = (primary_height() - frame.origin.y - frame.size.height) as f32;
        // GPUI's visible_bounds x is screen-relative, while its y includes AppKit's screen origin.
        ((x, y - appkit_y), (x, y))
    }

    pub(super) fn global_point(window: &Window, local: (f32, f32)) -> Option<(f32, f32)> {
        let native = native_window(window)?;
        let view: *mut Object = unsafe { msg_send![native, contentView] };
        if view.is_null() {
            return None;
        }
        unsafe {
            let bounds: Rect = msg_send![view, bounds];
            let flipped: objc::runtime::BOOL = msg_send![view, isFlipped];
            let y = f64::from(local.1);
            let point = Point {
                x: bounds.origin.x + f64::from(local.0),
                y: bounds.origin.y + if flipped == YES { y } else { bounds.size.h - y },
            };
            let base: Point = msg_send![view, convertPoint: point toView: null_mut::<Object>()];
            let screen: Point = msg_send![native, convertPointToScreen: base];
            Some((screen.x as f32, (primary_height() - screen.y) as f32))
        }
    }

    // Unlike GPUI's in-app drag, the explicit Option gesture gives AppKit one
    // original file URL. The source supports Copy only and never modifies the file.
    pub(super) fn start_original_drag(
        window: &Window,
        original: &Path,
        thumb: Option<&Path>,
    ) -> bool {
        use std::os::unix::ffi::OsStrExt;
        let Some(native) = native_window(window) else {
            return false;
        };
        let Ok(bytes) = std::ffi::CString::new(original.as_os_str().as_bytes()) else {
            return false;
        };
        if !original.is_absolute() || !original.is_file() {
            return false;
        }
        unsafe {
            let app: *mut Object = msg_send![class!(NSApplication), sharedApplication];
            let event: *mut Object = msg_send![app, currentEvent];
            if event.is_null() {
                return false;
            }
            let event_type: usize = msg_send![event, type];
            let event_window: *mut Object = msg_send![event, window];
            if event_type != 6 || event_window != native {
                return false;
            } // NSEventTypeLeftMouseDragged
            let view: *mut Object = msg_send![native, contentView];
            if view.is_null() {
                return false;
            }
            let url: *mut Object = msg_send![class!(NSURL),
                fileURLWithFileSystemRepresentation: bytes.as_ptr() isDirectory: NO relativeToURL: null_mut::<Object>()];
            let item: *mut Object = msg_send![class!(NSDraggingItem), alloc];
            let item: *mut Object = msg_send![item, initWithPasteboardWriter: url];
            if item.is_null() {
                return false;
            }
            let point: Point = msg_send![event, locationInWindow];
            let point: Point = msg_send![view, convertPoint: point fromView: null_mut::<Object>()];
            let thumbnail = thumb
                .and_then(Path::to_str)
                .map(objc2_foundation::NSString::from_str);
            let mut image: *mut Object = null_mut();
            if let Some(thumb) = &thumbnail {
                let path = (&**thumb as *const objc2_foundation::NSString).cast::<Object>();
                let allocated: *mut Object = msg_send![class!(NSImage), alloc];
                image = msg_send![allocated, initWithContentsOfFile: path];
            }
            if image.is_null() {
                let workspace: *mut Object = msg_send![class!(NSWorkspace), sharedWorkspace];
                let file_type: *mut Object =
                    msg_send![class!(NSString), stringWithUTF8String: c"public.image".as_ptr()];
                image = msg_send![workspace, iconForFileType: file_type];
                let _: *mut Object = msg_send![image, retain];
            }
            if image.is_null() {
                let _: () = msg_send![item, release];
                return false;
            }
            let dims: Size = msg_send![image, size];
            let scale = 80.0 / dims.w.max(dims.h).max(1.);
            let size = Size {
                w: dims.w * scale,
                h: dims.h * scale,
            };
            let frame = Rect {
                origin: Point {
                    x: point.x - size.w * 0.5,
                    y: point.y - size.h * 0.5,
                },
                size,
            };
            let _: () = msg_send![item, setDraggingFrame: frame contents: image];
            let items: *mut Object = msg_send![class!(NSArray), arrayWithObject: item];
            let source: *mut Object = msg_send![copy_drag_source(), new];
            let session: *mut Object =
                msg_send![view, beginDraggingSessionWithItems: items event: event source: source];
            let _: () = msg_send![item, release];
            let _: () = msg_send![image, release];
            if session.is_null() {
                let _: () = msg_send![source, release];
                return false;
            }
            true
        }
    }

    fn copy_drag_source() -> &'static objc::runtime::Class {
        use objc::{
            declare::ClassDecl,
            runtime::{Class, Protocol, Sel},
        };
        use std::sync::OnceLock;
        extern "C" fn copy_only(_: &Object, _: Sel, _: *mut Object, _: isize) -> usize {
            1
        }
        extern "C" fn ended(source: &Object, _: Sel, _: *mut Object, _: Point, _: usize) {
            // Balances the ownership created when the session started. AppKit
            // may still be unwinding this callback, so release via autorelease.
            unsafe {
                let _: *mut Object = msg_send![source, autorelease];
            }
        }
        static SOURCE: OnceLock<&'static Class> = OnceLock::new();
        SOURCE.get_or_init(|| {
            let mut decl = ClassDecl::new("FullfoldCopyImageDragSource", class!(NSObject))
                .expect("unique image drag source class");
            if let Some(protocol) = Protocol::get("NSDraggingSource") {
                decl.add_protocol(protocol);
            }
            unsafe {
                decl.add_method(
                    sel!(draggingSession:sourceOperationMaskForDraggingContext:),
                    copy_only as extern "C" fn(&Object, Sel, *mut Object, isize) -> usize,
                );
                decl.add_method(
                    sel!(draggingSession:endedAtPoint:operation:),
                    ended as extern "C" fn(&Object, Sel, *mut Object, Point, usize),
                );
            }
            decl.register()
        })
    }

    pub(super) struct DragPanel {
        window: *mut Object,
        layer: *mut Object,
        pending: Option<std::path::PathBuf>,
        thumbnail: Option<std::path::PathBuf>,
        displayed: std::cell::Cell<Option<PreviewFrame>>,
    }

    impl DragPanel {
        pub(super) fn new(
            path: Option<&Path>,
            (w, h): (f32, f32),
            radius: f32,
            fallback: Option<(&Path, gpui_kit::Hsla)>,
        ) -> Option<Self> {
            let frame = Rect {
                origin: Point { x: 0., y: 0. },
                size: Size {
                    w: w.into(),
                    h: h.into(),
                },
            };
            // AppKit calls are confined to the owning drag's main-thread window events.
            unsafe {
                let layer: *mut Object = msg_send![class!(CALayer), layer];
                if layer.is_null() {
                    return None;
                }
                let fill = objc2_foundation::NSString::from_str("resizeAspectFill");
                let fill = (&*fill as *const objc2_foundation::NSString).cast::<Object>();
                let _: () = msg_send![layer, setFrame: frame];
                let _: () = msg_send![layer, setContentsGravity: fill];
                let _: () = msg_send![layer, setCornerRadius: f64::from(radius)];
                let _: () = msg_send![layer, setMasksToBounds: YES];
                let thumbnail = path.filter(|path| Self::set_thumbnail(layer, path));
                let pending = if thumbnail.is_some() {
                    None
                } else {
                    let (source, color) = fallback?;
                    let color = gpui_kit::Rgba::from(color);
                    let background: *mut Object = msg_send![class!(NSColor),
                        colorWithSRGBRed: f64::from(color.r) green: f64::from(color.g)
                        blue: f64::from(color.b) alpha: f64::from(color.a)];
                    let background: *mut Object = msg_send![background, CGColor];
                    let _: () = msg_send![layer, setBackgroundColor: background];
                    Some(source.to_path_buf())
                };
                let view: *mut Object = msg_send![class!(NSView), alloc];
                let view: *mut Object = msg_send![view, initWithFrame: frame];
                if view.is_null() {
                    return None;
                }
                // Host this layer explicitly so AppKit doesn't replace its image on display.
                let _: () = msg_send![view, setLayer: layer];
                let _: () = msg_send![view, setWantsLayer: YES];
                let panel: *mut Object = msg_send![class!(NSPanel), alloc];
                // NSWindowStyleMaskNonactivatingPanel, NSBackingStoreBuffered.
                let panel: *mut Object = msg_send![panel, initWithContentRect: frame
                    styleMask: (1usize << 7) backing: 2usize defer: NO];
                if panel.is_null() {
                    let _: () = msg_send![view, release];
                    return None;
                }
                let _: () = msg_send![panel, setContentView: view];
                let _: () = msg_send![view, release];
                let clear: *mut Object = msg_send![class!(NSColor), clearColor];
                let _: () = msg_send![panel, setBackgroundColor: clear];
                let _: () = msg_send![panel, setOpaque: NO];
                let _: () = msg_send![panel, setIgnoresMouseEvents: YES];
                let _: () = msg_send![panel, setHidesOnDeactivate: NO];
                let _: () = msg_send![panel, setHasShadow: YES];
                let _: () = msg_send![panel, setLevel: 101isize]; // NSPopUpMenuWindowLevel
                let _: () = msg_send![panel, setCollectionBehavior: (1usize | (1usize << 8))];
                Some(Self {
                    window: panel,
                    layer,
                    pending,
                    thumbnail: thumbnail.map(Path::to_path_buf),
                    displayed: std::cell::Cell::new(None),
                })
            }
        }

        fn set_thumbnail(layer: *mut Object, path: &Path) -> bool {
            let Some(path) = path.to_str() else {
                return false;
            };
            let path = objc2_foundation::NSString::from_str(path);
            let path = (&*path as *const objc2_foundation::NSString).cast::<Object>();
            unsafe {
                let image: *mut Object = msg_send![class!(NSImage), alloc];
                let image: *mut Object = msg_send![image, initWithContentsOfFile: path];
                if image.is_null() {
                    return false;
                }
                let bitmap: *mut Object = msg_send![image, CGImageForProposedRect: null_mut::<Rect>()
                    context: null_mut::<Object>() hints: null_mut::<Object>()];
                if !bitmap.is_null() {
                    let _: () = msg_send![layer, setContents: bitmap];
                    let _: () = msg_send![layer, setBackgroundColor: null_mut::<Object>()];
                }
                let _: () = msg_send![image, release];
                !bitmap.is_null()
            }
        }

        pub(super) fn apply_thumbnail(&mut self, source: &Path, path: &Path) {
            if self.pending.as_deref() == Some(source) && Self::set_thumbnail(self.layer, path) {
                self.pending = None;
                self.thumbnail = Some(path.to_path_buf());
            }
        }

        pub(super) fn thumbnail(&self) -> Option<&Path> {
            self.thumbnail.as_deref()
        }

        pub(super) fn attach_to(&self, window: &Window) {
            unsafe {
                let _: () = msg_send![self.window, setHidesOnDeactivate: YES];
                if let Some(parent) = native_window(window) {
                    let rect: Rect = msg_send![parent, frame];
                    self.show_frame(screen_frame(rect));
                    let level: isize = msg_send![parent, level];
                    let _: () = msg_send![self.window, setLevel: level];
                    let _: () = msg_send![parent, addChildWindow: self.window ordered: 1isize];
                } else {
                    let _: () = msg_send![self.window, orderOut: null_mut::<Object>()];
                }
            }
        }

        pub(super) fn frame(&self) -> PreviewFrame {
            let rect: Rect = unsafe { msg_send![self.window, frame] };
            screen_frame(rect)
        }

        pub(super) fn show_frame(&self, frame: PreviewFrame) {
            if self.displayed.replace(Some(frame)) == Some(frame) {
                return;
            }
            unsafe {
                let size = Size {
                    w: frame.size.0.into(),
                    h: frame.size.1.into(),
                };
                let origin = Point {
                    x: frame.origin.0.into(),
                    y: primary_height() - f64::from(frame.origin.1) - size.h,
                };
                let rect = Rect { origin, size };
                let display: objc::runtime::BOOL = NO;
                let _: () = msg_send![class!(CATransaction), begin];
                let _: () = msg_send![class!(CATransaction), setDisableActions: YES];
                let _: () = msg_send![self.window, setFrame: rect display: display];
                let bounds = Rect {
                    origin: Point { x: 0., y: 0. },
                    size,
                };
                let _: () = msg_send![self.layer, setFrame: bounds];
                let _: () = msg_send![class!(CATransaction), commit];
                let visible: objc::runtime::BOOL = msg_send![self.window, isVisible];
                if visible == NO {
                    let _: () = msg_send![self.window, orderFrontRegardless];
                }
            }
        }
    }

    fn screen_frame(rect: Rect) -> PreviewFrame {
        PreviewFrame {
            origin: (
                rect.origin.x as f32,
                (primary_height() - rect.origin.y - rect.size.h) as f32,
            ),
            size: (rect.size.w as f32, rect.size.h as f32),
        }
    }

    pub(super) fn visible_screen(point: (f32, f32)) -> Option<PreviewFrame> {
        unsafe {
            let screens: *mut Object = msg_send![class!(NSScreen), screens];
            let count: usize = msg_send![screens, count];
            let mut fallback = None;
            for index in 0..count {
                let screen: *mut Object = msg_send![screens, objectAtIndex: index];
                let frame: Rect = msg_send![screen, frame];
                let full = screen_frame(frame);
                let visible: Rect = msg_send![screen, visibleFrame];
                let visible = screen_frame(visible);
                if point.0 >= full.origin.0
                    && point.0 <= full.origin.0 + full.size.0
                    && point.1 >= full.origin.1
                    && point.1 <= full.origin.1 + full.size.1
                {
                    return Some(visible);
                }
                fallback = fallback.or(Some(visible));
            }
            fallback
        }
    }

    impl Drop for DragPanel {
        fn drop(&mut self) {
            unsafe {
                let parent: *mut Object = msg_send![self.window, parentWindow];
                if !parent.is_null() {
                    let _: () = msg_send![parent, removeChildWindow: self.window];
                }
                let _: () = msg_send![self.window, orderOut: null_mut::<Object>()];
                let _: () = msg_send![self.window, release];
            }
        }
    }
}
