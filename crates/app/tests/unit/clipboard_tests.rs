//! 剪贴板文本/路径工具与 Windows HBITMAP 转换单测（由 `clipboard/mod` 挂载）。

use super::slugify;

#[test]
fn slugify_defends_windows_reserved_names() {
    // Windows 保留设备名不能作文件名
    assert_eq!(slugify("CON"), "CON_");
    assert_eq!(slugify("con"), "con_");
    assert_eq!(slugify("NUL"), "NUL_");
    assert_eq!(slugify("com1"), "com1_");
    assert_eq!(slugify("LPT9"), "LPT9_");
    // 扩展名里的点本来就变分隔符，slug 已不是保留名
    assert_eq!(slugify("AUX.txt"), "AUX-txt");
    // 正常名字不动
    assert_eq!(slugify("COM10"), "COM10");
    assert_eq!(slugify("console"), "console");
}

#[cfg(windows)]
#[test]
fn dib_clipboard_prefers_v5_and_falls_back_to_dib() {
    assert_eq!(super::win::DIB_FORMAT_PRIORITY, [17, 8]);
}

#[cfg(windows)]
#[test]
fn cf_bitmap_gdi_reader_reads_hbitmap_without_selecting_it_into_dc() {
    use std::ffi::c_void;

    #[repr(C)]
    struct BitmapInfoHeader {
        size: u32,
        width: i32,
        height: i32,
        planes: u16,
        bit_count: u16,
        compression: u32,
        size_image: u32,
        x_ppm: i32,
        y_ppm: i32,
        clr_used: u32,
        clr_important: u32,
    }

    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn CreateDIBSection(
            hdc: *mut c_void,
            bmi: *const BitmapInfoHeader,
            usage: u32,
            bits: *mut *mut c_void,
            section: *mut c_void,
            offset: u32,
        ) -> *mut c_void;
        fn DeleteObject(obj: *mut c_void) -> i32;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetDC(hwnd: *mut c_void) -> *mut c_void;
        fn ReleaseDC(hwnd: *mut c_void, hdc: *mut c_void) -> i32;
    }

    const WIDTH: i32 = 4;
    const HEIGHT: i32 = 4;
    const DIB_RGB_COLORS: u32 = 0;
    let bmi = BitmapInfoHeader {
        size: std::mem::size_of::<BitmapInfoHeader>() as u32,
        width: WIDTH,
        height: HEIGHT,
        planes: 1,
        bit_count: 32,
        compression: 0,
        size_image: (WIDTH * HEIGHT * 4) as u32,
        x_ppm: 0,
        y_ppm: 0,
        clr_used: 0,
        clr_important: 0,
    };
    let screen_dc = unsafe { GetDC(std::ptr::null_mut()) };
    assert!(!screen_dc.is_null(), "应能取得屏幕 DC");
    let mut bits: *mut c_void = std::ptr::null_mut();
    let hbm = unsafe {
        CreateDIBSection(
            screen_dc,
            &bmi,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        )
    };
    unsafe {
        ReleaseDC(std::ptr::null_mut(), screen_dc);
    }
    assert!(!hbm.is_null() && !bits.is_null(), "应能创建测试 HBITMAP");
    let pixels = unsafe {
        std::slice::from_raw_parts_mut(bits as *mut u8, (WIDTH * HEIGHT * 4) as usize)
    };
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.copy_from_slice(&[0, 0, 255, 255]); // BGRA 红色
    }

    let dib = unsafe { super::win::bitmap_to_dib(hbm) }
        .expect("位图未被任何 DC 选中时 GetDIBits 应成功");
    unsafe {
        DeleteObject(hbm);
    }
    let bmp = crate::clipboard_image::dib_to_bmp(&dib).expect("DIB 应可转 BMP");
    let decoded = image::load_from_memory(&bmp).expect("转换后的 BMP 应可解码");
    assert_eq!(
        (decoded.width(), decoded.height()),
        (WIDTH as u32, HEIGHT as u32)
    );
    let rgba = decoded.to_rgba8();
    let pixel = rgba.get_pixel(0, 0).0;
    assert!(
        pixel[0] > 200 && pixel[1] < 50 && pixel[2] < 50,
        "红色像素解码异常：{pixel:?}"
    );
}

#[test]
fn slugify_keeps_emoji_only_titles_usable() {
    assert_eq!(slugify("🙂🙂"), "article");
    assert_eq!(slugify("！！？"), "article");
    assert_eq!(slugify("-_-"), "article");
    assert_ne!(slugify("标题 🙂"), "article");
}
