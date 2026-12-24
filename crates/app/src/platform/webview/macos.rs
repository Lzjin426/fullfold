//! macOS 原生内嵌 WebView 后端（WKWebView + 异步冻结帧抓取）。

use std::path::PathBuf;
use std::sync::Arc;

use objc::runtime::Object;

use super::freeze::FreezeOutcome;
use super::protocol::{build_wry_webview, trace, verify_writable_dir, SnapshotMount};
use super::NativeWebView;

/// 冻结帧最大允许像素字节数（防极端异常尺寸耗尽内存：64 MB ≈ 4096×4096 BGRA）。
const MAX_FREEZE_BYTES: usize = 64 * 1024 * 1024;

pub(super) fn capture_freeze_supported() -> bool {
    true
}

/// 一个真实存在的 WKWebView 实例（连同必须与它同寿的 `WebContext`）。
pub(crate) struct Live {
    webview: wry::WebView,
    /// wry 文档要求：`WebContext` 一旦被 drop，macOS 上的自定义协议会失效。
    _context: wry::WebContext,
    scale: std::cell::Cell<f32>,
    /// 承载 WKWebView 的透明命中宿主 `NSView`（用于裁剪命中区，0=未挂载）。
    clip_host: std::cell::Cell<usize>,
}

impl NativeWebView for Live {
    fn set_rect(
        &self,
        origin: (f64, f64),
        size: (f64, f64),
        scale: f32,
    ) -> Result<(), String> {
        // wry 的 macOS set_bounds 会把逻辑尺寸截断为整数点（LogicalSize<i32>），
        // 半物理像素会在圆角/边缘露出底色细线；这里直接按精确浮点点坐标设置 NSView frame。
        self.scale.set(if scale.is_finite() && scale > 0.0 { scale } else { 1.0 });
        set_webview_frame(&self.webview, &self.clip_host, origin, size, self.scale.get())
    }

    fn set_clip_rects(&self, rects: Option<&[(i32, i32, u32, u32)]>) -> Result<(), String> {
        set_webview_clip(&self.webview, &self.clip_host, rects, self.scale.get())
    }

    fn set_visible(&self, visible: bool) -> Result<(), String> {
        set_webview_visible(&self.webview, &self.clip_host, visible)
    }

    fn focus_parent(&self) -> Result<(), String> {
        use objc::runtime::{BOOL, NO};
        use objc::{class, msg_send, sel, sel_impl};
        use wry::WebViewExtMacOS;

        let wk = self.webview.webview();
        let wk_ptr: *mut Object = (&*wk as *const _) as *mut Object;
        let host = self.clip_host.get() as *mut Object;
        let anchor = if host.is_null() { wk_ptr } else { host };
        let window: *mut Object = unsafe { msg_send![anchor, window] };
        if window.is_null() {
            return Ok(());
        }
        // 只在 firstResponder 为本 WebView（或其命中宿主）子树或空落到 NSWindow 本身时
        // 归还焦点，避免误抢 GPUI 输入框或其他原生视图的焦点。
        let owns_focus = unsafe {
            let responder: *mut Object = msg_send![window, firstResponder];
            if responder.is_null() || responder == window {
                true
            } else if responder == anchor {
                true
            } else {
                let is_view: BOOL = msg_send![responder, isKindOfClass: class!(NSView)];
                if is_view == NO {
                    false
                } else {
                    let inside: BOOL = msg_send![responder, isDescendantOf: anchor];
                    inside != NO
                }
            }
        };
        if !owns_focus {
            return Ok(());
        }
        self.webview.focus_parent().map_err(|e| e.to_string())
    }

    fn focus_webview(&self) -> Result<(), String> {
        self.webview.focus().map_err(|e| e.to_string())
    }

    fn load(&self, url: &str) -> Result<(), String> {
        self.webview.load_url(url).map_err(|e| e.to_string())
    }

    fn eval(&self, js: &str) -> Result<(), String> {
        self.webview.evaluate_script(js).map_err(|e| e.to_string())
    }

    fn capture_snapshot(
        &self,
    ) -> Option<(
        async_channel::Sender<FreezeOutcome>,
        async_channel::Receiver<FreezeOutcome>,
    )> {
        use block2::RcBlock;
        use objc2_app_kit::NSImage;
        use objc2_foundation::NSError;
        use wry::WebViewExtMacOS;

        let (tx, rx) = async_channel::bounded::<FreezeOutcome>(1);
        let timeout_tx = tx.clone();
        let wk = self.webview.webview();
        let block = RcBlock::new(move |image: *mut NSImage, error: *mut NSError| {
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if !error.is_null() {
                    // SAFETY: `error` 由 WebKit 在主线程 completionHandler 传入，非空且在本回调内有效。
                    let desc = unsafe { (&*error).localizedDescription().to_string() };
                    FreezeOutcome::Failed(format!("WKWebView 快照回调返回错误：{desc}"))
                } else if image.is_null() {
                    FreezeOutcome::Failed("WKWebView 快照回调图像为空".to_string())
                } else {
                    // SAFETY: `image` 由 AppKit/WebKit 在主线程 completionHandler 传入，
                    // 非空且在回调作用域内有效；回调内同步转为独立字节缓冲，不延长生命周期。
                    let ns_image = unsafe { &*image };
                    match ns_image_to_render_image(ns_image) {
                        Ok(render_img) => FreezeOutcome::Ready(render_img),
                        Err(err) => FreezeOutcome::Failed(err),
                    }
                }
            }))
            .unwrap_or_else(|_| FreezeOutcome::Failed("WKWebView 快照回调发生内部异常".to_string()));
            let _ = tx.try_send(outcome);
        });
        // SAFETY: 传 `None` 表示按 WKWebView 当前可见 bounds 与默认屏幕分辨率截取。
        unsafe {
            wk.takeSnapshotWithConfiguration_completionHandler(None, &block);
        }
        Some((timeout_tx, rx))
    }
}

fn ns_image_to_render_image(
    ns_image: &objc2_app_kit::NSImage,
) -> Result<Arc<gpui_kit::RenderImage>, String> {
    // SAFETY: `proposed_dest_rect = null` 与 `hints = None` 按 Apple 文档返回原生分辨率 CGImage。
    let cg_image = unsafe {
        ns_image.CGImageForProposedRect_context_hints(std::ptr::null_mut(), None, None)
    }
    .ok_or_else(|| "无法从 NSImage 提取 CGImage".to_string())?;
    cg_image_to_render_image(&cg_image)
}

/// 把 `CGImage` 光栅化为 GPUI 期望的 **straight BGRA8** `RenderImage`。
pub(super) fn cg_image_to_render_image(
    cg_image: &objc2_core_graphics::CGImage,
) -> Result<Arc<gpui_kit::RenderImage>, String> {
    use objc2_core_foundation::{CGPoint, CGRect, CGSize};
    use objc2_core_graphics::{
        kCGColorSpaceSRGB, CGBitmapContextCreate, CGColorSpace, CGContext, CGImage,
        CGImageAlphaInfo, CGImageByteOrderInfo,
    };

    let width = CGImage::width(Some(cg_image));
    let height = CGImage::height(Some(cg_image));
    if width == 0 || height == 0 {
        return Err("WKWebView 快照尺寸为 0".to_string());
    }
    let bytes_per_row = width
        .checked_mul(4)
        .ok_or_else(|| "快照行字节数溢出".to_string())?;
    let total_bytes = bytes_per_row
        .checked_mul(height)
        .ok_or_else(|| "快照总字节数溢出".to_string())?;
    if total_bytes > MAX_FREEZE_BYTES {
        return Err(format!("快照像素过大（{width}x{height}），跳过冻结帧"));
    }

    let mut buf = vec![255u8; total_bytes];
    let space = CGColorSpace::with_name(unsafe { Some(kCGColorSpaceSRGB) })
        .or_else(CGColorSpace::new_device_rgb)
        .ok_or_else(|| "无法创建 sRGB 色彩空间".to_string())?;
    let bitmap_info =
        CGImageByteOrderInfo::Order32Little.0 | CGImageAlphaInfo::PremultipliedFirst.0;

    {
        // SAFETY: `buf` 长度为 `bytes_per_row * height`，且 `ctx` 在本块结束时立刻 drop。
        let ctx = unsafe {
            CGBitmapContextCreate(
                buf.as_mut_ptr().cast(),
                width,
                height,
                8,
                bytes_per_row,
                Some(&space),
                bitmap_info,
            )
        }
        .ok_or_else(|| "无法创建 CGBitmapContext".to_string())?;
        let rect = CGRect::new(
            CGPoint::new(0.0, 0.0),
            CGSize::new(width as f64, height as f64),
        );
        CGContext::draw_image(Some(&ctx), rect, Some(cg_image));
    }

    for px in buf.chunks_exact_mut(4) {
        let a = px[3] as u32;
        if a > 0 && a < 255 {
            px[0] = ((px[0] as u32 * 255 + a / 2) / a).min(255) as u8;
            px[1] = ((px[1] as u32 * 255 + a / 2) / a).min(255) as u8;
            px[2] = ((px[2] as u32 * 255 + a / 2) / a).min(255) as u8;
        }
    }

    let rgba_buf = image::RgbaImage::from_raw(width as u32, height as u32, buf)
        .ok_or_else(|| "构造冻结帧图像缓冲失败".to_string())?;
    Ok(Arc::new(gpui_kit::RenderImage::new(vec![
        image::Frame::new(rgba_buf),
    ])))
}

/// 精确设置原生 WebView（或命中宿主）在父视图中的 frame，绕过 wry 的整数逻辑点截断。
fn set_webview_frame(
    webview: &wry::WebView,
    clip_host: &std::cell::Cell<usize>,
    origin: (f64, f64),
    size: (f64, f64),
    _scale: f32,
) -> Result<(), String> {
    use objc::runtime::BOOL;
    use objc::{msg_send, sel, sel_impl};
    use wry::WebViewExtMacOS;

    let wk = webview.webview();
    let wk_ptr: *mut Object = (&*wk as *const _) as *mut Object;
    let host = clip_host.get() as *mut Object;
    let container = if host.is_null() { wk_ptr } else { host };
    let parent: *mut Object = unsafe { msg_send![container, superview] };
    if parent.is_null() {
        return Err("WKWebView 尚未挂载父视图".to_string());
    }
    let parent_frame: CgRect = unsafe { msg_send![parent, frame] };
    let flipped: BOOL = unsafe { msg_send![parent, isFlipped] };
    let w = size.0.max(0.0);
    let h = size.1.max(0.0);
    let y = super::clip::parent_frame_origin_y(
        origin.1,
        h,
        parent_frame.size.height,
        flipped == objc::runtime::YES,
    );
    let frame = CgRect {
        origin: CgPoint { x: origin.0, y },
        size: CgSize { width: w, height: h },
    };
    unsafe {
        let _: () = msg_send![container, setFrame: frame];
        if !host.is_null() {
            let local = CgRect {
                origin: CgPoint { x: 0.0, y: 0.0 },
                size: CgSize { width: w, height: h },
            };
            let _: () = msg_send![wk_ptr, setFrame: local];
        }
    }
    Ok(())
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CgPoint {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CgSize {
    width: f64,
    height: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CgRect {
    origin: CgPoint,
    size: CgSize,
}

unsafe impl objc::Encode for CgPoint {
    fn encode() -> objc::Encoding {
        // SAFETY: CgPoint 为 repr(C) 的两个 f64 字段，与 CGPoint 编码一致。
        unsafe { objc::Encoding::from_str("{CGPoint=dd}") }
    }
}

unsafe impl objc::Encode for CgSize {
    fn encode() -> objc::Encoding {
        // SAFETY: CgSize 为 repr(C) 的两个 f64 字段，与 CGSize 编码一致。
        unsafe { objc::Encoding::from_str("{CGSize=dd}") }
    }
}

unsafe impl objc::Encode for CgRect {
    fn encode() -> objc::Encoding {
        // SAFETY: CgRect 为 repr(C) 的两个点/尺寸结构，与 CGRect 编码一致。
        unsafe { objc::Encoding::from_str("{CGRect={CGPoint=dd}{CGSize=dd}}") }
    }
}

/// 命中区状态：`All` 不裁剪（整块可点）；`Rects` 仅这些逻辑矩形可命中，其余穿透给 GPUI。
enum HitRegion {
    All,
    Rects(Vec<super::freeze::LogicalRect>),
}

/// 挂在 GPUI 父视图上的透明命中宿主：视觉仍由 WKWebView 层 mask 裁剪，命中区在根因处同步裁剪。
fn clip_host_class() -> Option<&'static objc::runtime::Class> {
    use objc::declare::ClassDecl;
    use objc::runtime::{Class, Object};
    use objc::{sel, sel_impl};
    use std::sync::OnceLock;

    static CLASS: OnceLock<Option<&'static Class>> = OnceLock::new();
    *CLASS.get_or_init(|| {
        let superclass = Class::get("NSView")?;
        if let Some(existing) = Class::get("FullfoldWebViewClipHost") {
            return Some(existing);
        }
        let mut decl = ClassDecl::new("FullfoldWebViewClipHost", superclass)?;
        decl.add_ivar::<usize>("ff_hits");
        unsafe {
            decl.add_method(
                sel!(hitTest:),
                clip_host_hit_test as extern "C" fn(&Object, objc::runtime::Sel, CgPoint) -> *mut Object,
            );
            decl.add_method(
                sel!(isFlipped),
                clip_host_is_flipped
                    as extern "C" fn(&Object, objc::runtime::Sel) -> objc::runtime::BOOL,
            );
        }
        Some(decl.register())
    })
}

/// 宿主坐标翻转成左上角原点，便于直接比较逻辑裁剪矩形（0,0 在左上）。
extern "C" fn clip_host_is_flipped(_: &Object, _: objc::runtime::Sel) -> objc::runtime::BOOL {
    objc::runtime::YES
}

/// 被裁掉的区域返回 nil：AppKit 继续向下命中 GPUI 层，点击/滚轮不再被隐藏的 WebView 吞掉。
extern "C" fn clip_host_hit_test(this: &Object, _: objc::runtime::Sel, point: CgPoint) -> *mut Object {
    use objc::{class, msg_send, sel, sel_impl};

    unsafe {
        let raw = *this.get_ivar::<usize>("ff_hits");
        if raw == 0 {
            let hit: *mut Object = msg_send![super(this, class!(NSView)), hitTest: point];
            return hit;
        }
        let region = &*(raw as *const HitRegion);
        match region {
            HitRegion::All => {
                let hit: *mut Object = msg_send![super(this, class!(NSView)), hitTest: point];
                hit
            }
            HitRegion::Rects(rects) => {
                let superview: *mut Object = msg_send![this, superview];
                if superview.is_null() {
                    return std::ptr::null_mut();
                }
                let local: CgPoint = msg_send![this, convertPoint: point fromView: superview];
                if super::clip::hit_region_contains(rects, (local.x as f32, local.y as f32)) {
                    let hit: *mut Object = msg_send![super(this, class!(NSView)), hitTest: point];
                    hit
                } else {
                    std::ptr::null_mut()
                }
            }
        }
    }
}

/// 在 WKWebView 外再包一层命中宿主，并保留其在原父视图中的位置与尺寸。
fn install_clip_host(
    webview: &wry::WebView,
    clip_host: &std::cell::Cell<usize>,
) -> Result<(), String> {
    use objc::{msg_send, sel, sel_impl};
    use objc2_app_kit::NSView;
    use wry::WebViewExtMacOS;

    if clip_host.get() != 0 {
        return Ok(());
    }
    let wk = webview.webview();
    let view: &NSView = &wk;
    let parent = unsafe { view.superview() }
        .ok_or_else(|| "WKWebView 尚未挂载父视图".to_string())?;
    let frame = view.frame();
    let Some(cls) = clip_host_class() else {
        return Err("无法注册 WebView 命中宿主视图".to_string());
    };
    let objc_frame = CgRect {
        origin: CgPoint {
            x: frame.origin.x,
            y: frame.origin.y,
        },
        size: CgSize {
            width: frame.size.width,
            height: frame.size.height,
        },
    };
    let wk_ptr: *mut Object = (&*wk as *const _) as *mut Object;
    let parent_ptr: *mut Object = (&*parent as *const _) as *mut Object;
    unsafe {
        let alloc: *mut Object = msg_send![cls, alloc];
        let host: *mut Object = msg_send![alloc, initWithFrame: objc_frame];
        if host.is_null() {
            return Err("创建 WebView 命中宿主失败".to_string());
        }
        let _: () = msg_send![wk_ptr, removeFromSuperview];
        let _: () = msg_send![host, addSubview: wk_ptr];
        let local = CgRect {
            origin: CgPoint { x: 0.0, y: 0.0 },
            size: CgSize {
                width: frame.size.width,
                height: frame.size.height,
            },
        };
        let _: () = msg_send![wk_ptr, setFrame: local];
        let _: () = msg_send![parent_ptr, addSubview: host];
        // 保留 initWithFrame 的 +1 所有权到 Live::drop；addSubview 由父视图另外持有。
        let obj = &mut *(host as *const Object as *mut Object);
        *obj.get_mut_ivar::<usize>("ff_hits") = 0;
        clip_host.set(host as usize);
    }
    Ok(())
}

/// 同时显式隐藏/显示命中宿主与 WKWebView 本体：只改其一都会留下原生层遮挡。
fn set_webview_visible(
    webview: &wry::WebView,
    clip_host: &std::cell::Cell<usize>,
    visible: bool,
) -> Result<(), String> {
    use objc::runtime::{Object, NO, YES};
    use objc::{msg_send, sel, sel_impl};
    use wry::WebViewExtMacOS;

    let wk = webview.webview();
    let wk_ptr: *mut Object = (&*wk as *const _) as *mut Object;
    let host = clip_host.get() as *mut Object;
    let hidden = if visible { NO } else { YES };
    unsafe {
        if !host.is_null() {
            let _: () = msg_send![host, setHidden: hidden];
        }
        let _: () = msg_send![wk_ptr, setHidden: hidden];
    }
    Ok(())
}

fn replace_hit_region(clip_host: &std::cell::Cell<usize>, region: HitRegion) {
    let host = clip_host.get() as *mut Object;
    if host.is_null() {
        return;
    }
    let new_ptr = Box::into_raw(Box::new(region)) as usize;
    unsafe {
        let obj = &mut *(host as *const Object as *mut Object);
        let old = std::mem::replace(obj.get_mut_ivar::<usize>("ff_hits"), new_ptr);
        if old != 0 {
            drop(Box::from_raw(old as *mut HitRegion));
        }
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        use objc::{msg_send, sel, sel_impl};
        use wry::WebViewExtMacOS;

        let host = self.clip_host.get() as *mut Object;
        let wk = self.webview.webview();
        let wk_ptr: *mut Object = (&*wk as *const _) as *mut Object;
        if host.is_null() {
            let gpui: *mut Object = unsafe { msg_send![wk_ptr, superview] };
            unsafe {
                crate::platform::give_up_focus_from_view(wk_ptr, gpui);
            }
            return;
        }
        let gpui: *mut Object = unsafe { msg_send![host, superview] };
        unsafe {
            // 移除视图前归还焦点：AppKit 不会替被移除的第一响应者找回 GPUIView。
            crate::platform::give_up_focus_from_view(host, gpui);
            let obj = &mut *(host as *const Object as *mut Object);
            let old = std::mem::replace(obj.get_mut_ivar::<usize>("ff_hits"), 0);
            if old != 0 {
                drop(Box::from_raw(old as *mut HitRegion));
            }
            let _: () = msg_send![wk_ptr, removeFromSuperview];
            let _: () = msg_send![host, removeFromSuperview];
            let _: () = msg_send![host, release];
        }
        self.clip_host.set(0);
    }
}

/// 用 CALayer mask 裁剪命中宿主层视觉（WKWebView 为其子层，避免 WebKit 重建自身层时丢 mask），
/// 同步命中宿主裁剪区域；`None` 清除裁剪。
fn set_webview_clip(
    webview: &wry::WebView,
    clip_host: &std::cell::Cell<usize>,
    rects: Option<&[(i32, i32, u32, u32)]>,
    scale: f32,
) -> Result<(), String> {
    use objc::runtime::{BOOL, NO, YES};
    use objc::{class, msg_send, sel, sel_impl};
    use objc2_app_kit::{NSColor, NSView};
    use wry::WebViewExtMacOS;

    let scale = if scale.is_finite() && scale > 0.0 {
        scale as f64
    } else {
        1.0
    };
    // 命中区与视觉 mask 同步更新：被裁掉的区域必须让点击穿透给 GPUI。
    let hit_region = match rects {
        None => HitRegion::All,
        Some(list) => HitRegion::Rects(super::clip::local_hit_rects(list, scale as f32)),
    };
    replace_hit_region(clip_host, hit_region);
    let wk = webview.webview();
    let wk_ptr: *mut Object = (&*wk as *const _) as *mut Object;
    let view: &NSView = &wk;
    let host = clip_host.get() as *mut Object;
    let (layer_ptr, bounds, flipped) = unsafe {
        let mut ptr: *mut Object = std::ptr::null_mut();
        if !host.is_null() {
            let _: () = msg_send![host, setWantsLayer: YES];
            ptr = msg_send![host, layer];
        } else {
            view.setWantsLayer(true);
            if let Some(layer) = view.layer() {
                ptr = (&*layer as *const _) as *mut Object;
            }
        }
        if ptr.is_null() {
            return Ok(());
        }
        // 无论是否还有 mask，宿主层都必须把子层裁在自身 frame 内，防止边缘泄漏。
        let _: () = msg_send![ptr, setMasksToBounds: YES];
        let bounds: CgRect = msg_send![ptr, bounds];
        // 真窗实测（macOS）：等价翻转视图的 isFlipped 与 layer.isGeometryFlipped 均为 true，
        // 但 mask.geometryFlipped=YES 下 piece.y=0 仍落到底部——mask 子层按 bottom-up 解释。
        // 保留现有 setGeometryFlipped 调用；子层 frame 固定走 layer_mask_piece_frame(..., false)，
        // 用 y = layer_height - local_y - h 显式把「相对 WebView 顶部」的物理矩形翻成 bottom-up。
        let anchor = if host.is_null() { wk_ptr } else { host };
        let view_flipped: BOOL = msg_send![anchor, isFlipped];
        (ptr, bounds, view_flipped == YES)
    };
    unsafe {
        let _: () = msg_send![class!(CATransaction), begin];
        let _: () = msg_send![class!(CATransaction), setDisableActions: YES];
        if let Some(list) = rects {
            let mask: *mut Object = msg_send![class!(CALayer), layer];
            if !mask.is_null() {
                let cg = NSColor::blackColor().CGColor();
                let cg_ptr: *mut Object = (&*cg as *const _) as *mut Object;
                let flipped_bool: BOOL = if flipped { YES } else { NO };
                let _: () = msg_send![mask, setGeometryFlipped: flipped_bool];
                for &rect in list {
                    let piece: *mut Object = msg_send![class!(CALayer), layer];
                    if piece.is_null() {
                        continue;
                    }
                    // 实测 AppKit mask 子层按 bottom-up 解释（即使宿主层 isGeometryFlipped /
                    // 视图 isFlipped 为 true），统一传 false 把「相对 WebView 顶部」的物理矩形
                    // 换算成 bottom-up 子层 frame。
                    let (x, y, w, h) = super::clip::layer_mask_piece_frame(
                        rect,
                        scale as f32,
                        bounds.size.height,
                        false,
                    );
                    let frame = CgRect {
                        origin: CgPoint { x, y },
                        size: CgSize { width: w, height: h },
                    };
                    let _: () = msg_send![piece, setFrame: frame];
                    let _: () = msg_send![piece, setBackgroundColor: cg_ptr];
                    let _: () = msg_send![mask, addSublayer: piece];
                }
                let mask_frame = CgRect {
                    origin: CgPoint { x: 0.0, y: 0.0 },
                    size: CgSize {
                        width: bounds.size.width,
                        height: bounds.size.height,
                    },
                };
                let _: () = msg_send![mask, setFrame: mask_frame];
                let _: () = msg_send![layer_ptr, setMask: mask];
            }
        } else {
            let _: () = msg_send![layer_ptr, setMask: std::ptr::null_mut::<Object>()];
        }
        let _: () = msg_send![class!(CATransaction), commit];
    }
    Ok(())
}

fn wry_rect(origin: (f64, f64), size: (f64, f64), _scale: f32) -> wry::Rect {
    use wry::dpi::{LogicalPosition, LogicalSize, Position, Size};
    wry::Rect {
        position: Position::Logical(LogicalPosition::new(origin.0, origin.1)),
        size: Size::Logical(LogicalSize::new(size.0.max(0.0), size.1.max(0.0))),
    }
}

fn user_data_dir() -> Option<PathBuf> {
    let base = std::env::var_os("HOME")
        .map(|home| PathBuf::from(home).join("Library").join("Application Support"))?;
    let dir = base
        .join(crate::edition::current().app_dir())
        .join("webview");
    verify_writable_dir(dir)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn create(
    raw: raw_window_handle::RawWindowHandle,
    mount: SnapshotMount,
    video_options: std::sync::Arc<std::sync::RwLock<super::video_player::VideoPlayerOptions>>,
    url: &str,
    origin: (f64, f64),
    size: (f64, f64),
    scale: f32,
    visible: bool,
    bg: (u8, u8, u8),
    links: async_channel::Sender<String>,
    ipc: async_channel::Sender<String>,
) -> Result<Live, String> {
    let Some(data_dir) = user_data_dir() else {
        return Err("无法创建 WebView 数据目录（用户数据目录不可写），已退回浏览器打开".to_string());
    };
    let (webview, context) = build_wry_webview(
        raw,
        data_dir,
        mount,
        video_options,
        url,
        wry_rect(origin, size, scale),
        visible,
        bg,
        links,
        ipc,
    )?;
    trace(format!(
        "created url={url} rect={origin:?}/{size:?} scale={scale}"
    ));
    let live = Live {
        webview,
        _context: context,
        scale: std::cell::Cell::new(if scale.is_finite() && scale > 0.0 { scale } else { 1.0 }),
        clip_host: std::cell::Cell::new(0),
    };
    if let Err(err) = install_clip_host(&live.webview, &live.clip_host) {
        trace(format!("clip host install skipped: {err}"));
    }
    let _ = set_webview_frame(&live.webview, &live.clip_host, origin, size, live.scale.get());
    let _ = set_webview_visible(&live.webview, &live.clip_host, visible);
    Ok(live)
}

#[cfg(test)]
mod tests {
    use super::cg_image_to_render_image;

    #[test]
    fn macos_cg_image_converts_to_top_down_bgra_render_image() {
        use objc2_core_foundation::{CGPoint, CGRect, CGSize};
        use objc2_core_graphics::{
            kCGColorSpaceSRGB, CGBitmapContextCreate, CGBitmapContextCreateImage, CGColorSpace,
            CGContext, CGImageAlphaInfo, CGImageByteOrderInfo,
        };

        let space = CGColorSpace::with_name(unsafe { Some(kCGColorSpaceSRGB) })
            .or_else(CGColorSpace::new_device_rgb)
            .expect("sRGB color space");
        let mut raw = vec![0u8; 2 * 2 * 4];
        let bitmap_info =
            CGImageByteOrderInfo::Order32Big.0 | CGImageAlphaInfo::PremultipliedLast.0;
        let cg_image = {
            let ctx = unsafe {
                CGBitmapContextCreate(
                    raw.as_mut_ptr().cast(),
                    2,
                    2,
                    8,
                    8,
                    Some(&space),
                    bitmap_info,
                )
            }
            .expect("source bitmap context");
            CGContext::set_rgb_fill_color(Some(&ctx), 1.0, 0.0, 0.0, 1.0);
            CGContext::fill_rect(
                Some(&ctx),
                CGRect::new(CGPoint::new(0.0, 1.0), CGSize::new(1.0, 1.0)),
            );
            CGContext::set_rgb_fill_color(Some(&ctx), 0.0, 1.0, 0.0, 1.0);
            CGContext::fill_rect(
                Some(&ctx),
                CGRect::new(CGPoint::new(1.0, 1.0), CGSize::new(1.0, 1.0)),
            );
            CGContext::set_rgb_fill_color(Some(&ctx), 0.0, 0.0, 1.0, 1.0);
            CGContext::fill_rect(
                Some(&ctx),
                CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(1.0, 1.0)),
            );
            CGContext::set_rgb_fill_color(Some(&ctx), 1.0, 1.0, 1.0, 1.0);
            CGContext::fill_rect(
                Some(&ctx),
                CGRect::new(CGPoint::new(1.0, 0.0), CGSize::new(1.0, 1.0)),
            );
            CGBitmapContextCreateImage(Some(&ctx)).expect("source CGImage")
        };

        let render = cg_image_to_render_image(&cg_image).expect("转换 RenderImage 成功");
        let bytes = render.as_bytes(0).expect("首帧像素存在");
        assert_eq!(bytes.len(), 16);
        assert_eq!(&bytes[0..4], &[0, 0, 255, 255]);
        assert_eq!(&bytes[4..8], &[0, 255, 0, 255]);
        assert_eq!(&bytes[8..12], &[255, 0, 0, 255]);
        assert_eq!(&bytes[12..16], &[255, 255, 255, 255]);
    }
}
