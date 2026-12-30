//! macOS 本地图片解码：PNG/JPEG 走 CoreGraphics/ImageIO 数据提供器，其余位图用 image 兜底。

use std::ptr;

use objc2_core_foundation::{CFData, CFRetained};
use objc2_core_graphics::{
    CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGDataProvider, CGImage, CGImageAlphaInfo,
    CGImageByteOrderInfo,
};

use crate::pdf_export::PdfImageAsset;
use crate::pdf_export::native_layout::decode_data_url;

pub(crate) fn decode_image_asset(asset: &PdfImageAsset) -> Option<CFRetained<CGImage>> {
    let (mime, bytes) = decode_data_url(&asset.data_url)?;
    if bytes.is_empty() {
        return None;
    }
    let is_png = mime.contains("png") || bytes.starts_with(b"\x89PNG\r\n\x1a\n");
    let is_jpeg = mime.contains("jpeg")
        || mime.contains("jpg")
        || (bytes.len() >= 2 && bytes[0] == 0xff && bytes[1] == 0xd8);
    let data = CFData::from_bytes(&bytes);
    let provider = CGDataProvider::with_cf_data(Some(&data))?;
    if is_png {
        if let Some(image) = unsafe {
            CGImage::with_png_data_provider(
                Some(&provider),
                ptr::null(),
                true,
                CGColorRenderingIntent::RenderingIntentDefault,
            )
        } {
            return Some(image);
        }
    }
    if is_jpeg {
        if let Some(image) = unsafe {
            CGImage::with_jpeg_data_provider(
                Some(&provider),
                ptr::null(),
                true,
                CGColorRenderingIntent::RenderingIntentDefault,
            )
        } {
            return Some(image);
        }
    }
    decode_with_image_crate(&bytes)
}

fn decode_with_image_crate(bytes: &[u8]) -> Option<CFRetained<CGImage>> {
    let decoded = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (width, height) = decoded.dimensions();
    if width == 0 || height == 0 {
        return None;
    }
    let data = CFData::from_bytes(decoded.as_raw());
    let provider = CGDataProvider::with_cf_data(Some(&data))?;
    let space = CGColorSpace::new_device_rgb()?;
    let bitmap_info = CGBitmapInfo(
        CGImageAlphaInfo::Last.0 | CGImageByteOrderInfo::Order32Big.0,
    );
    unsafe {
        CGImage::new(
            width as usize,
            height as usize,
            8,
            32,
            width as usize * 4,
            Some(&space),
            bitmap_info,
            Some(&provider),
            ptr::null(),
            true,
            CGColorRenderingIntent::RenderingIntentDefault,
        )
    }
}
