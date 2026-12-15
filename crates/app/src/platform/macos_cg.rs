//! macOS 上把 `CGImage` 编码为 JPEG 字节的共享辅助（ImageIO + CoreFoundation 最小 FFI）。

use std::ffi::c_void;

use objc2_foundation::NSString;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFDataCreateMutable(allocator: *const c_void, capacity: isize) -> *mut c_void;
    fn CFDataGetBytePtr(data: *const c_void) -> *const u8;
    fn CFDataGetLength(data: *const c_void) -> isize;
    fn CFRelease(cf: *const c_void);
}

#[link(name = "ImageIO", kind = "framework")]
unsafe extern "C" {
    fn CGImageDestinationCreateWithData(
        data: *mut c_void,
        uti: *const c_void,
        count: usize,
        options: *const c_void,
    ) -> *mut c_void;
    fn CGImageDestinationAddImage(
        dest: *mut c_void,
        image: *mut c_void,
        properties: *const c_void,
    );
    fn CGImageDestinationFinalize(dest: *mut c_void) -> bool;
}

/// 将 `CGImageRef`（`*mut c_void`）编码为 JPEG 字节；调用方负责释放传入的 CGImage。
pub(crate) fn encode_cg_image_jpeg(image: *mut c_void) -> Result<Vec<u8>, String> {
    if image.is_null() {
        return Err("CGImage 为空".to_string());
    }
    let uti = NSString::from_str("public.jpeg");
    let uti_ptr = &*uti as *const NSString as *const c_void;
    unsafe {
        let data = CFDataCreateMutable(std::ptr::null(), 0);
        if data.is_null() {
            return Err("无法创建 JPEG 数据缓冲".to_string());
        }
        let dest = CGImageDestinationCreateWithData(data, uti_ptr, 1, std::ptr::null());
        if dest.is_null() {
            CFRelease(data);
            return Err("无法创建 JPEG 编码器".to_string());
        }
        CGImageDestinationAddImage(dest, image, std::ptr::null());
        let ok = CGImageDestinationFinalize(dest);
        let result = if !ok {
            Err("JPEG 编码失败".to_string())
        } else {
            let len = CFDataGetLength(data);
            let ptr = CFDataGetBytePtr(data);
            if ptr.is_null() || len <= 0 {
                Err("JPEG 数据为空".to_string())
            } else {
                let slice = std::slice::from_raw_parts(ptr, len as usize);
                Ok(slice.to_vec())
            }
        };
        CFRelease(dest);
        CFRelease(data);
        result
    }
}
