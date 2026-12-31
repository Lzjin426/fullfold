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

    fn sample_dib(width: u32, height: u32) -> Vec<u8> {
        let mut dib = Vec::new();
        dib.extend_from_slice(&40u32.to_le_bytes());
        dib.extend_from_slice(&width.to_le_bytes());
        dib.extend_from_slice(&height.to_le_bytes());
        dib.extend_from_slice(&1u16.to_le_bytes());
        dib.extend_from_slice(&32u16.to_le_bytes());
        dib.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
        dib.extend_from_slice(&(width * height * 4).to_le_bytes());
        dib.extend_from_slice(&[0u8; 16]);
        for _ in 0..(width * height) {
            dib.extend_from_slice(&[0, 0, 255, 255]); // BGRA 红色
        }
        dib
    }

    // V5 转换失败（损坏/过短）后必须回退读取 CF_DIB。
    let calls = std::cell::RefCell::new(Vec::new());
    let fallback_bmp = super::win::decode_dib_candidates(|format| {
        calls.borrow_mut().push(format);
        match format {
            17 => Some(vec![0u8; 16]),
            8 => Some(sample_dib(2, 1)),
            _ => None,
        }
    })
    .expect("CF_DIBV5 转换失败后应回退 CF_DIB");
    assert_eq!(&*calls.borrow(), &[17, 8]);
    let decoded = image::load_from_memory(&fallback_bmp).expect("回退得到的 BMP 应可解码");
    assert_eq!((decoded.width(), decoded.height()), (2, 1));

    // V5 可转换时不应继续读取 CF_DIB。
    let calls = std::cell::RefCell::new(Vec::new());
    let v5_bmp = super::win::decode_dib_candidates(|format| {
        calls.borrow_mut().push(format);
        match format {
            17 => Some(sample_dib(3, 1)),
            _ => None,
        }
    })
    .expect("CF_DIBV5 可用时应优先转换");
    assert_eq!(&*calls.borrow(), &[17]);
    let decoded = image::load_from_memory(&v5_bmp).expect("V5 优先得到的 BMP 应可解码");
    assert_eq!((decoded.width(), decoded.height()), (3, 1));

    // 两种格式都不可用或都缺失时返回 None。
    assert!(super::win::decode_dib_candidates(|_| None).is_none());
    assert!(super::win::decode_dib_candidates(|_| Some(vec![0u8; 8])).is_none());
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

#[test]
fn render_html_preserves_table_task_list_and_math() {
    let md = "| A | B |\n| --- | --- |\n| 1 | **2** |\n\n- [x] done\n- [ ] open\n\nMath $x^2$ and [link](https://example.com).\n";
    let html = super::render_html("Title", "src", md, |dest| dest.to_string());
    assert!(html.contains("<table>"), "{html}");
    assert!(html.contains("<thead><tr><th>A</th><th>B</th></tr></thead>"), "{html}");
    assert!(html.contains("<tbody><tr><td>1</td><td><strong>2</strong></td></tr></tbody></table>"), "{html}");
    assert!(html.contains("type=\"checkbox\" disabled checked"), "{html}");
    assert!(html.contains("type=\"checkbox\" disabled/>"), "{html}");
    assert!(html.contains("<span class=\"math-inline\">$x^2$</span>"), "{html}");
    assert!(html.contains("<a href=\"https://example.com\">link</a>"), "{html}");
}
