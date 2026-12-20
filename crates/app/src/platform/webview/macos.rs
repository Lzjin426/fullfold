//! macOS 原生内嵌 WebView 后端（WKWebView + 异步冻结帧抓取）。

use std::path::PathBuf;
use std::sync::Arc;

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
        set_webview_frame(&self.webview, origin, size, self.scale.get())
    }

    fn set_clip_rects(&self, rects: Option<&[(i32, i32, u32, u32)]>) -> Result<(), String> {
        set_webview_clip(&self.webview, rects, self.scale.get())
    }

    fn set_visible(&self, visible: bool) -> Result<(), String> {
        self.webview.set_visible(visible).map_err(|e| e.to_string())
    }

    fn focus_parent(&self) -> Result<(), String> {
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

/// 精确设置 WKWebView 在父视图中的 frame（保留浮点点坐标，绕过 wry 的整数逻辑点截断）。
fn set_webview_frame(
    webview: &wry::WebView,
    origin: (f64, f64),
    size: (f64, f64),
    _scale: f32,
) -> Result<(), String> {
    use objc2_app_kit::NSView;
    use objc2_core_foundation::{CGPoint, CGRect, CGSize};
    use wry::WebViewExtMacOS;

    let wk = webview.webview();
    let view: &NSView = &wk;
    let parent = view
        .superview()
        .ok_or_else(|| "WKWebView 尚未挂载父视图".to_string())?;
    let parent_frame = parent.frame();
    let w = size.0.max(0.0);
    let h = size.1.max(0.0);
    let y = if parent.isFlipped() {
        origin.1
    } else {
        parent_frame.size.height - origin.1 - h
    };
    let frame = CGRect::new(CGPoint::new(origin.0, y), CGSize::new(w, h));
    view.setFrame(frame);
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

/// 用 CALayer mask 把 WKWebView 裁剪到物理像素对应的可见矩形集合；`None` 清除裁剪。
fn set_webview_clip(
    webview: &wry::WebView,
    rects: Option<&[(i32, i32, u32, u32)]>,
    scale: f32,
) -> Result<(), String> {
    use objc::runtime::{Object, YES};
    use objc::{class, msg_send, sel, sel_impl};
    use objc2_app_kit::{NSColor, NSView};
    use wry::WebViewExtMacOS;

    let scale = if scale.is_finite() && scale > 0.0 {
        scale as f64
    } else {
        1.0
    };
    let wk = webview.webview();
    let view: &NSView = &wk;
    let layer = unsafe {
        view.setWantsLayer(true);
        view.layer()
    };
    let Some(layer) = layer else {
        return Ok(());
    };
    let layer_ptr: *mut Object = (&*layer as *const _) as *mut Object;
    let bounds = view.bounds();
    unsafe {
        let _: () = msg_send![class!(CATransaction), begin];
        let _: () = msg_send![class!(CATransaction), setDisableActions: YES];
        if let Some(list) = rects {
            let mask: *mut Object = msg_send![class!(CALayer), layer];
            if !mask.is_null() {
                let cg = NSColor::blackColor().CGColor();
                let cg_ptr: *mut Object = (&*cg as *const _) as *mut Object;
                let h_pt = bounds.size.height;
                for &(x, y, w, h) in list {
                    let piece: *mut Object = msg_send![class!(CALayer), layer];
                    if piece.is_null() {
                        continue;
                    }
                    let frame = CgRect {
                        origin: CgPoint {
                            x: x as f64 / scale,
                            y: h_pt - (y as f64 + h as f64) / scale,
                        },
                        size: CgSize {
                            width: w as f64 / scale,
                            height: h as f64 / scale,
                        },
                    };
                    let _: () = msg_send![piece, setFrame: frame];
                    let _: () = msg_send![piece, setBackgroundColor: cg_ptr];
                    let _: () = msg_send![mask, addSublayer: piece];
                }
                let mask_frame = CgRect {
                    origin: CgPoint { x: 0.0, y: 0.0 },
                    size: CgSize {
                        width: bounds.size.width,
                        height: h_pt,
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
    };
    let _ = set_webview_frame(&live.webview, origin, size, live.scale.get());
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
