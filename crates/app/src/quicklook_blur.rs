//! QuickLook 定格背景：Windows 下用 GDI 抓当前窗口真实画面，降采样后做轻量模糊；
//! 其它平台或抓取失败返回 None，由调用方降级为加深半透明遮罩。

use std::sync::Arc;

use gpui_kit::RenderImage;
use image::{Frame, RgbaImage};

/// 打开 QuickLook 时冻结的背景图与抓取时的逻辑视口尺寸。
pub struct Backdrop {
    pub image: Arc<RenderImage>,
    pub viewport_w: f32,
    pub viewport_h: f32,
}

#[cfg(target_os = "windows")]
pub fn capture(window: &gpui_kit::Window) -> Option<Backdrop> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::time::Instant;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{
        BitBlt, ClientToScreen, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC,
        DeleteObject, GetDC, GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER,
        BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, HGDIOBJ, SRCCOPY,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetClientRect;

    let started = Instant::now();
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return None;
    };
    let hwnd = HWND(handle.hwnd.get() as *mut core::ffi::c_void);
    let mut client = windows::Win32::Foundation::RECT::default();
    unsafe { GetClientRect(hwnd, &mut client).ok()? };
    let width = client.right.saturating_sub(client.left);
    let height = client.bottom.saturating_sub(client.top);
    if width <= 0 || height <= 0 || width > 8192 || height > 8192 {
        return None;
    }
    let mut origin = windows::Win32::Foundation::POINT { x: 0, y: 0 };
    if !unsafe { ClientToScreen(hwnd, &mut origin) }.as_bool() {
        return None;
    }

    let screen = unsafe { GetDC(None) };
    if screen.is_invalid() {
        return None;
    }
    let mem = unsafe { CreateCompatibleDC(Some(screen)) };
    if mem.is_invalid() {
        unsafe { ReleaseDC(None, screen) };
        return None;
    }
    let bmp = unsafe { CreateCompatibleBitmap(screen, width, height) };
    if bmp.is_invalid() {
        unsafe {
            let _ = DeleteDC(mem);
            ReleaseDC(None, screen);
        }
        return None;
    }
    let old = unsafe { SelectObject(mem, HGDIOBJ::from(bmp)) };
    let blt = unsafe {
        BitBlt(
            mem,
            0,
            0,
            width,
            height,
            Some(screen),
            origin.x,
            origin.y,
            SRCCOPY | CAPTUREBLT,
        )
    };

    let mut bgra = vec![0u8; (width as usize) * (height as usize) * 4];
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: core::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let lines = if blt.is_ok() {
        unsafe {
            GetDIBits(
                screen,
                bmp,
                0,
                height as u32,
                Some(bgra.as_mut_ptr() as *mut core::ffi::c_void),
                &mut info,
                DIB_RGB_COLORS,
            )
        }
    } else {
        0
    };

    unsafe {
        let _ = SelectObject(mem, old);
        let _ = DeleteObject(HGDIOBJ::from(bmp));
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
    }
    if lines <= 0 {
        return None;
    }

    let rgba = downsample_blur(&bgra, width as u32, height as u32)?;
    let mut avg = [0u64; 3];
    let mut count = 0u64;
    for px in bgra.chunks_exact(4).step_by(97) {
        avg[0] += px[2] as u64;
        avg[1] += px[1] as u64;
        avg[2] += px[0] as u64;
        count += 1;
    }
    let n = count.max(1);
    if std::env::var("FULLFOLD_QUICKLOOK_DEBUG").is_ok() {
        let out = crate::logging::resolve_dir(std::env::var_os("FULLFOLD_LOG_DIR"))
            .join("quicklook-backdrop.png");
        let _ = image::save_buffer(
            &out,
            rgba.as_raw(),
            rgba.width(),
            rgba.height(),
            image::ColorType::Rgba8,
        );
    }
    let image = Arc::new(RenderImage::new(vec![Frame::new(rgba)]));
    let elapsed = started.elapsed().as_secs_f64() * 1000.0;
    crate::logging::line(
        "INFO",
        &format!(
            "quicklook backdrop capture+blur {:.1} ms ({}x{}, avg {} {} {})",
            elapsed,
            width,
            height,
            avg[0] / n,
            avg[1] / n,
            avg[2] / n
        ),
    );
    Some(Backdrop {
        image,
        viewport_w: window.viewport_size().width.as_f32(),
        viewport_h: window.viewport_size().height.as_f32(),
    })
}

#[cfg(not(target_os = "windows"))]
pub fn capture(_window: &gpui_kit::Window) -> Option<Backdrop> {
    None
}

/// BGRA 屏幕像素 → 1/6 降采样、三次盒式模糊的 RGBA；耗时留在个位数毫秒级。
fn downsample_blur(bgra: &[u8], width: u32, height: u32) -> Option<RgbaImage> {
    let factor = 6u32;
    let sw = (width / factor).max(1);
    let sh = (height / factor).max(1);
    let mut small = vec![0f32; (sw as usize) * (sh as usize) * 3];
    let mut counts = vec![0u32; (sw as usize) * (sh as usize)];
    for y in 0..height as usize {
        let sy = (y / factor as usize).min(sh as usize - 1);
        for x in 0..width as usize {
            let sx = (x / factor as usize).min(sw as usize - 1);
            let src = (y * width as usize + x) * 4;
            let dst = (sy * sw as usize + sx) * 3;
            // GDI 给的是 BGRA；GPUI RenderImage 纹理也按 BGRA 解释，保持原序。
            small[dst] += bgra[src] as f32;
            small[dst + 1] += bgra[src + 1] as f32;
            small[dst + 2] += bgra[src + 2] as f32;
            counts[sy * sw as usize + sx] += 1;
        }
    }
    for i in 0..counts.len() {
        let inv = 1.0 / counts[i].max(1) as f32;
        small[i * 3] *= inv;
        small[i * 3 + 1] *= inv;
        small[i * 3 + 2] *= inv;
    }
    box_blur(&mut small, sw as usize, sh as usize, 2);
    box_blur(&mut small, sw as usize, sh as usize, 2);

    let mut out = vec![0u8; (sw as usize) * (sh as usize) * 4];
    for i in 0..(sw as usize) * (sh as usize) {
        out[i * 4] = small[i * 3].clamp(0.0, 255.0) as u8;
        out[i * 4 + 1] = small[i * 3 + 1].clamp(0.0, 255.0) as u8;
        out[i * 4 + 2] = small[i * 3 + 2].clamp(0.0, 255.0) as u8;
        out[i * 4 + 3] = 255;
    }
    RgbaImage::from_raw(sw, sh, out)
}

fn box_blur(buf: &mut [f32], w: usize, h: usize, radius: usize) {
    if w == 0 || h == 0 || radius == 0 {
        return;
    }
    let mut tmp = vec![0f32; buf.len()];
    let span = (radius * 2 + 1) as f32;
    for y in 0..h {
        for c in 0..3 {
            // 边缘复制：x=0 的窗口应包含 radius 个左边界像素 + 0..=radius。
            let mut sum = buf[(y * w) * 3 + c] * radius as f32;
            for dx in 0..=radius {
                let x = dx.min(w - 1);
                sum += buf[(y * w + x) * 3 + c];
            }
            for x in 0..w {
                tmp[(y * w + x) * 3 + c] = sum / span;
                let add = (x + radius + 1).min(w - 1);
                let sub = x.saturating_sub(radius);
                sum += buf[(y * w + add) * 3 + c] - buf[(y * w + sub) * 3 + c];
            }
        }
    }
    for x in 0..w {
        for c in 0..3 {
            // 纵向同样先补上边界 radius 份，避免滑动窗口总和少 2 份导致变暗。
            let mut sum = tmp[x * 3 + c] * radius as f32;
            for dy in 0..=radius {
                let y = dy.min(h - 1);
                sum += tmp[(y * w + x) * 3 + c];
            }
            for y in 0..h {
                buf[(y * w + x) * 3 + c] = sum / span;
                let add = (y + radius + 1).min(h - 1);
                let sub = y.saturating_sub(radius);
                sum += tmp[(add * w + x) * 3 + c] - tmp[(sub * w + x) * 3 + c];
            }
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blur_keeps_white_and_channel_order() {
        let width = 64u32;
        let height = 48u32;
        let solid = |b: u8, g: u8, r: u8| {
            let mut bgra = vec![0u8; (width * height * 4) as usize];
            for px in bgra.chunks_exact_mut(4) {
                px[0] = b;
                px[1] = g;
                px[2] = r;
                px[3] = 255;
            }
            downsample_blur(&bgra, width, height).unwrap()
        };
        let white = solid(255, 255, 255);
        assert_eq!(&white.as_raw()[..4], &[255, 255, 255, 255], "白底变暗/偏色");
        // 纯红 BGRA [0,0,255,255]：输出仍是 B=0,G=0,R=255，不能红蓝互换。
        let red = solid(0, 0, 255);
        assert_eq!(&red.as_raw()[..4], &[0, 0, 255, 255], "红蓝通道被交换");
    }
}
