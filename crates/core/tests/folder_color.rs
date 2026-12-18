use std::fs;

use fullfold_core::{Backend, CoreError, Fullfold};

fn color_of(backend: &Fullfold, id: &str) -> Option<String> {
    backend
        .folders()
        .unwrap()
        .into_iter()
        .find(|folder| folder.id == id)
        .unwrap_or_else(|| panic!("找不到文件夹 {id}"))
        .color
}

#[test]
fn folder_color_round_trips_and_legacy_library_still_reads() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let folder = backend.create_folder("灵感", None).unwrap();
    assert_eq!(folder.color, None, "新文件夹默认回退哈希色");

    let updated = backend
        .set_folder_color(&folder.id, Some("#ff8800"))
        .unwrap();
    assert_eq!(
        updated.color.as_deref(),
        Some("#FF8800"),
        "写入时统一存大写，返回也已是归一后的值"
    );
    drop(backend);

    // 重新打开：颜色随 library.json 持久化。
    let backend = Fullfold::open(&library).unwrap();
    assert_eq!(color_of(&backend, &folder.id).as_deref(), Some("#FF8800"));
    drop(backend);

    // 旧版 library.json 没有 color 字段也必须可读，读回为 None。
    let path = library.join(".fullfold/library.json");
    let mut json: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for record in json["folders"].as_array_mut().unwrap() {
        record.as_object_mut().unwrap().remove("color");
    }
    fs::write(&path, serde_json::to_vec_pretty(&json).unwrap()).unwrap();
    let backend = Fullfold::open(&library).unwrap();
    assert_eq!(
        color_of(&backend, &folder.id),
        None,
        "旧数据没有 color 时按 None 读入"
    );

    // 恢复默认（None）同样落盘。
    backend.set_folder_color(&folder.id, None).unwrap();
    assert_eq!(color_of(&backend, &folder.id), None);
    drop(backend);
    let raw = fs::read_to_string(&path).unwrap();
    assert!(!raw.contains("#FF8800"), "清除颜色后不再写回旧值");
}

#[test]
fn invalid_folder_colors_are_rejected_and_do_not_touch_disk() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let folder = backend.create_folder("灵感", None).unwrap();
    backend.set_folder_color(&folder.id, Some("#123456")).unwrap();

    for bad in [
        "123456",   // 缺 #
        "#12345",   // 位数不足
        "#1234567", // 位数超长
        "#GGGGGG",  // 非十六进制
        "",         // 空串
        "#12 456",  // 含空格
        "+12345",   // 符号不是颜色
    ] {
        let err = backend.set_folder_color(&folder.id, Some(bad)).unwrap_err();
        assert!(
            matches!(err, CoreError::Unsupported(_)),
            "{bad:?} 应被拒绝，实际：{err}"
        );
    }

    assert_eq!(
        color_of(&backend, &folder.id).as_deref(),
        Some("#123456"),
        "非法输入不能改掉已有颜色"
    );

    let missing = "fld_missing".to_string();
    assert!(matches!(
        backend.set_folder_color(&missing, Some("#123456")),
        Err(CoreError::NotFound(_))
    ));

    // 弱证据（只看内存）之外再重开库：磁盘上的原颜色必须原封不动。
    drop(backend);
    let reopened = Fullfold::open(&library).unwrap();
    assert_eq!(
        color_of(&reopened, &folder.id).as_deref(),
        Some("#123456"),
        "非法输入被拒后，重开库磁盘上仍是原颜色"
    );
}

#[test]
fn delete_empty_folder_enforces_empty_no_children_and_exists() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(&tmp.path().join("lib")).unwrap();
    // 1. 空文件夹可原子删除。
    let empty = backend.create_folder("空目录", None).unwrap();
    backend.delete_empty_folder(&empty.id).unwrap();
    assert!(backend.folders().unwrap().iter().all(|f| f.id != empty.id));
    // 2. 不存在的目录返回 NotFound。
    assert!(matches!(backend.delete_empty_folder(&empty.id), Err(CoreError::NotFound(_))));
    // 3. 含子目录拒绝删除。
    let parent = backend.create_folder("父目录", None).unwrap();
    let child = backend.create_folder("子目录", Some(&parent.id)).unwrap();
    assert!(matches!(backend.delete_empty_folder(&parent.id), Err(CoreError::Unsupported(_))));
    backend.delete_empty_folder(&child.id).unwrap();
    backend.delete_empty_folder(&parent.id).unwrap();
    // 4. 含条目拒绝删除。
    let with_item = backend.create_folder("非空", None).unwrap();
    let sample = tmp.path().join("a.png");
    let png_1x1: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08, 0xD7, 0x63, 0xF8,
        0xCF, 0xC0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D, 0xB0, 0x00, 0x00, 0x00,
        0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];
    fs::write(&sample, png_1x1).unwrap();
    let report = backend
        .import(vec![fullfold_core::ImportSource::Paths(vec![sample])], &mut |_| {})
        .unwrap();
    assert_eq!(report.imported, 1);
    let item_id = report.imported_ids.first().cloned().expect("导入应返回条目 ID");
    backend
        .patch(
            &item_id,
            &fullfold_core::Patch {
                add_folders: vec![with_item.id.clone()],
                ..Default::default()
            },
        )
        .unwrap();
    assert!(matches!(backend.delete_empty_folder(&with_item.id), Err(CoreError::Unsupported(_))));
}
