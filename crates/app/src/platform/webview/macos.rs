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
}

impl NativeWebView for Live {
    fn set_rect(
        &self,
        origin: (f64, f64),
        size: (f64, f64),
        scale: f32,
    ) -> Result<(), String> {
        self.webview
            .set_bounds(wry_rect(origin, size, scale))
            .map_err(|e| e.to_string())
    }

    #[allow(unexpected_cfgs)] // objc 宏内部的 `cfg(feature = "cargo-clippy")` 不是本 crate 的 feature
    fn set_corner_radius(&self, radius: Option<f32>, _scale: f32) -> Result<(), String> {
        use objc::runtime::{Object, BOOL, YES};
        use objc::{class, msg_send, sel, sel_impl};
        use wry::WebViewExtMacOS;

        // `CALayer.cornerRadius` 的单位是逻辑点：这里直接使用逻辑圆角，绝不乘 scale。
        let points = super::freeze::macos_layer_radius(radius).unwrap_or(0.0);
        let wk = self.webview.webview();
        // SAFETY: `wk` 是本实例持有、当前正挂在窗口上的 WKWebView，生命周期覆盖本调用；
        // 下面全是 NSView / CALayer 的标准消息，且本方法只在 UI 线程被调用。
        unsafe {
            let view: *mut Object = &*wk as *const _ as *mut _;
            let _: () = msg_send![view, setWantsLayer: YES];
            let layer: *mut Object = msg_send![view, layer];
            if layer.is_null() {
                trace("set_corner_radius: WKWebView layer 尚未就绪");
                return Err("WKWebView 图层尚未就绪，无法应用圆角".to_string());
            }
            let _: () = msg_send![layer, setMasksToBounds: YES];
            let _: () = msg_send![layer, setCornerRadius: points];
            // 连续圆角曲线（macOS 10.12.2+）：老系统没有该方法就保持默认曲线。
            let set_curve = sel!(setCornerCurve:);
            let responds: BOOL = msg_send![layer, respondsToSelector: set_curve];
            if responds == YES {
                let name = b"continuous\0";
                let curve: *mut Object =
                    msg_send![class!(NSString), stringWithUTF8String: name.as_ptr()];
                let _: () = msg_send![layer, setCornerCurve: curve];
            }
        }
        trace(format!("set_corner_radius points={points}"));
        Ok(())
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
    Ok(Live {
        webview,
        _context: context,
    })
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
