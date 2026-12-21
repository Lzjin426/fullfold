//! 导入目录遍历错误必须进入失败结果，不能静默跳过。

use fullfold_core::{Backend, Fullfold, ImportSource};
use image::ImageEncoder;
use std::path::Path;

fn tiny_png() -> Vec<u8> {
    let mut bytes = Vec::new();
    image::codecs::png::PngEncoder::new(&mut bytes)
        .write_image(&[200u8, 50, 50, 255], 1, 1, image::ExtendedColorType::Rgba8)
        .unwrap();
    bytes
}

#[test]
fn import_reports_unreadable_subdirectory_in_failed_results() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("photos");
    let readable = root.join("ok");
    let blocked = root.join("blocked");
    std::fs::create_dir_all(&readable).unwrap();
    std::fs::create_dir_all(&blocked).unwrap();
    std::fs::write(readable.join("ok.png"), tiny_png()).unwrap();
    std::fs::write(blocked.join("hidden.png"), tiny_png()).unwrap();

    #[cfg(windows)]
    let _guard = {
        use std::os::windows::fs::OpenOptionsExt;
        // 持有目录句柄且不共享读写：子目录枚举会得到真实的 sharing violation。
        // 少量重试避开临时索引/杀毒扫描持有句柄造成的偶发 sharing violation。
        let mut guard = None;
        for _ in 0..20 {
            if let Ok(file) = std::fs::OpenOptions::new()
                .read(true)
                .access_mode(0x8000_0000)
                .share_mode(0)
                .custom_flags(0x0200_0000)
                .open(&blocked)
            {
                guard = Some(file);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        guard.expect("lock directory handle")
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&blocked, std::fs::Permissions::from_mode(0o000)).unwrap();
    }

    let backend = Fullfold::open(tmp.path().join("library")).unwrap();
    let report = backend
        .import(
            vec![ImportSource::Paths(vec![root.clone()])],
            &mut |_| {},
        )
        .unwrap();

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&blocked, std::fs::Permissions::from_mode(0o755));
    }

    assert_eq!(report.imported, 1, "可读目录仍应正常导入：{:?}", report.failed);
    assert!(
        report.failed.iter().any(|(path, reason)| {
            Path::new(path).ends_with("blocked") && reason.contains("无法访问")
        }),
        "不可读子目录必须进入失败清单：{:?}",
        report.failed
    );
}
