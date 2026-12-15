//! macOS 上把 `CGImage` 编码为 JPEG 字节的共享辅助（ImageIO + CoreFoundation 最小 FFI）。

use std::ffi::c_void;

use objc2_foundation::NSString;

/// `kCFNumberFloat64Type`（CoreFoundation 枚举值，CFNumberType 为 CFIndex）。
const CF_NUMBER_FLOAT64_TYPE: isize = 6;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFDataCreateMutable(allocator: *const c_void, capacity: isize) -> *mut c_void;
    fn CFDataGetBytePtr(data: *const c_void) -> *const u8;
    fn CFDataGetLength(data: *const c_void) -> isize;
    fn CFRelease(cf: *const c_void);
    fn CFNumberCreate(
        allocator: *const c_void,
        the_type: isize,
        value_ptr: *const c_void,
    ) -> *mut c_void;
    fn CFDictionaryCreate(
        allocator: *const c_void,
        keys: *const *const c_void,
        values: *const *const c_void,
        num_values: isize,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> *mut c_void;
}

#[link(name = "ImageIO", kind = "framework")]
unsafe extern "C" {
    static kCGImageDestinationLossyCompressionQuality: *const c_void;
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

/// 将 `CGImageRef` 默认以高画质 JPEG 编码（缩略图 / 预览 / 视频封面）。
pub(crate) fn encode_cg_image_jpeg(image: *mut c_void) -> Result<Vec<u8>, String> {
    encode_cg_image_jpeg_quality(image, 0.92)
}

/// 以指定 JPEG 压缩质量（0.0..=1.0）编码；照片转存导入使用 1.0 避免二次降质。
pub(crate) fn encode_cg_image_jpeg_quality(
    image: *mut c_void,
    quality: f64,
) -> Result<Vec<u8>, String> {
    if image.is_null() {
        return Err("CGImage 为空".to_string());
    }
    let uti = NSString::from_str("public.jpeg");
    let uti_ptr = &*uti as *const NSString as *const c_void;
    let quality = if quality.is_finite() {
        quality.clamp(0.0, 1.0)
    } else {
        0.92
    };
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
        let number = CFNumberCreate(
            std::ptr::null(),
            CF_NUMBER_FLOAT64_TYPE,
            &quality as *const f64 as *const c_void,
        );
        let mut props: *mut c_void = std::ptr::null_mut();
        if !number.is_null() {
            let key = kCGImageDestinationLossyCompressionQuality;
            let keys = [key];
            let values = [number as *const c_void];
            props = CFDictionaryCreate(
                std::ptr::null(),
                keys.as_ptr(),
                values.as_ptr(),
                1,
                std::ptr::null(),
                std::ptr::null(),
            );
        }
        CGImageDestinationAddImage(dest, image, props);
        if !props.is_null() {
            CFRelease(props);
        }
        if !number.is_null() {
            CFRelease(number);
        }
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
