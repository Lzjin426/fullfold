//! 回归：库位于 iCloud Drive（File Provider）目录时导入必须成功。
//!
//! iCloud 会按文件名把 `tmp` 目录排除出同步；把目录从被排除区 rename 进同步区会得到
//! `EDEADLK`（Resource deadlock avoided），导致导入 / 剪藏全部失败。
//!
//! 需要真实的 iCloud 目录，默认忽略。手动运行：
//! `FULLFOLD_ICLOUD_TEST_DIR=~/Documents/fullfold-test cargo test -p fullfold-core --test cloud_sync_dir -- --ignored`

use std::fs;
use std::path::PathBuf;

use fullfold_core::{Backend, Fullfold, ImportSource};
use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder};

fn png(color: [u8; 4]) -> Vec<u8> {
    let pixels: Vec<u8> = color.iter().copied().cycle().take(3 * 3 * 4).collect();
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(&pixels, 3, 3, ExtendedColorType::Rgba8)
        .expect("编码 PNG");
    bytes
}

#[test]
#[ignore = "需要 FULLFOLD_ICLOUD_TEST_DIR 指向 iCloud Drive 内的目录"]
fn import_into_icloud_library_succeeds() {
    let base = PathBuf::from(
        std::env::var("FULLFOLD_ICLOUD_TEST_DIR").expect("请设置 FULLFOLD_ICLOUD_TEST_DIR"),
    );
    let root = base.join(format!("fullfold-cloud-test-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);

    let report = {
        let backend = Fullfold::open(&root).expect("打开库");
        // iCloud 对新建目录的同步排除判定是异步的（实测 1–2 秒），等它生效再导入。
        std::thread::sleep(std::time::Duration::from_secs(3));
        backend
            .import(
                vec![ImportSource::Bytes {
                    bytes: png([12, 34, 56, 255]),
                    filename: "粘贴.png".to_string(),
                }],
                &mut |_| {},
            )
            .expect("导入")
    };
    let _ = fs::remove_dir_all(&root);

    assert!(report.failed.is_empty(), "导入失败：{:?}", report.failed);
    assert_eq!(report.imported, 1);
}
