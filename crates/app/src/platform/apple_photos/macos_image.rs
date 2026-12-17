//! macOS PhotoKit 图片回调 info 解析与单张 JPEG 编码。

use std::ffi::c_void;

use objc::runtime::{BOOL, Object, YES};
use objc::{msg_send, sel, sel_impl};
use objc2_app_kit::NSImage;
use objc2_foundation::{NSDictionary, NSString};

use super::macos::nsstring_to_string;
use super::ThumbOutcome;
use crate::platform::macos_cg::encode_cg_image_jpeg_quality;

const IMAGE_INFO_DEGRADED_KEY: &str = "PHImageResultIsDegradedKey";
const IMAGE_INFO_CANCELLED_KEY: &str = "PHImageCancelledKey";
const IMAGE_INFO_ERROR_KEY: &str = "PHImageErrorKey";
const IMAGE_INFO_IN_CLOUD_KEY: &str = "PHImageResultIsInCloudKey";

unsafe fn info_flag(info: *mut NSDictionary, key: &str) -> bool {
    if info.is_null() {
        return false;
    }
    let key = NSString::from_str(key);
    let key_ptr = &*key as *const NSString as *mut Object;
    let dict = info.cast::<Object>();
    let obj: *mut Object = unsafe { msg_send![dict, objectForKey: key_ptr] };
    if obj.is_null() {
        false
    } else {
        let value: BOOL = unsafe { msg_send![obj, boolValue] };
        value == YES
    }
}

unsafe fn info_object(info: *mut NSDictionary, key: &str) -> *mut Object {
    if info.is_null() {
        return std::ptr::null_mut();
    }
    let key = NSString::from_str(key);
    let key_ptr = &*key as *const NSString as *mut Object;
    let dict = info.cast::<Object>();
    unsafe { msg_send![dict, objectForKey: key_ptr] }
}

pub(super) unsafe fn parse_image_result_meta(info: *mut NSDictionary) -> super::ImageResultMeta {
    let error_obj = unsafe { info_object(info, IMAGE_INFO_ERROR_KEY) };
    let error = if error_obj.is_null() {
        None
    } else {
        let (domain, code, detail) = unsafe {
            let domain: *mut Object = msg_send![error_obj, domain];
            let code: isize = msg_send![error_obj, code];
            let detail: *mut Object = msg_send![error_obj, localizedDescription];
            (nsstring_to_string(domain), code as i64, nsstring_to_string(detail))
        };
        Some((domain, code, detail))
    };
    super::ImageResultMeta {
        is_degraded: unsafe { info_flag(info, IMAGE_INFO_DEGRADED_KEY) },
        is_cancelled: unsafe { info_flag(info, IMAGE_INFO_CANCELLED_KEY) },
        is_in_cloud: unsafe { info_flag(info, IMAGE_INFO_IN_CLOUD_KEY) },
        error,
    }
}

pub(super) fn encode_photo_image(image: *mut NSImage, jpeg_quality: f64) -> ThumbOutcome {
    let ns_image = unsafe { &*image };
    let cg = unsafe {
        ns_image.CGImageForProposedRect_context_hints(std::ptr::null_mut(), None, None)
    };
    let Some(cg) = cg else {
        return ThumbOutcome::Failed(crate::i18n::t("无法读取照片图像").to_string());
    };
    let ptr = &*cg as *const objc2_core_graphics::CGImage as *mut c_void;
    match encode_cg_image_jpeg_quality(ptr, jpeg_quality) {
        Ok(bytes) => ThumbOutcome::Ready(bytes),
        Err(err) => ThumbOutcome::Failed(err),
    }
}
