//! Eagle `.library` 只读链路集成测试：隔离临时样本，不触碰真实图库/正式设置。
//!
//! 样本结构依据公开许可样本（Eagle 4.0.0 `metadata.json` +
//! `images/<id>.info/metadata.json` + `<name>.<ext>` + `<name>_thumbnail.*`）构造，
//! 覆盖文件夹层次、多文件夹、同名素材、缩略图识别、隐藏/受保护跳过、搜索、
//! 选中导入去重、源标签隔离、缺失原图拒绝、符号链接/越界/损坏与离线。

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use fullfold_core::eagle_library::{EagleLibrary, EagleSearchQuery};
use fullfold_core::{Backend, Filter, Fullfold, Sort};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tempfile::tempdir;

const ID_A: &str = "MGMYDH18YSIS1";
const ID_B: &str = "MGMYDH18YSIS2";
const ID_C: &str = "MGMYDH18YSIS3";
const ID_DUP: &str = "MGMYDH18YSIS4";
const ID_DELETED: &str = "MGMYDH18YSIS5";
const ID_PROTECTED: &str = "MGMYDH18YSIS6";
const ID_PROTECTED_INNER: &str = "MGMYDH18YSIS7";
const ID_MIXED: &str = "MGMYDH18YSIS8";
const ID_MISSING: &str = "MGMYDH18YSIS9";
const ID_TRAVERSAL: &str = "MGMYDH18YSISA";
const ID_HIDDEN: &str = "MGMYDH18YSISB";
const ID_UNSUPPORTED: &str = "MGMYDH18YSISC";
const ID_CORRUPT: &str = "MGMYDH18YSISD";

const F_TRAVEL: &str = "MGH4XZ1OQCGZD";
const F_JAPAN: &str = "MGMYHH92HHXFJ";
const F_WORK: &str = "MGH4XR6AZBGR7";
const F_VAULT: &str = "MGH4XVAULT001";
const F_VAULT_INNER: &str = "MGH4XVAULT002";
const F_EMPTY: &str = "MGH4XEMPTY001";

fn tiny_png(color: [u8; 3]) -> Vec<u8> {
    let image =
        image::RgbaImage::from_pixel(8, 6, image::Rgba([color[0], color[1], color[2], 255]));
    let mut out = Vec::new();
    image::DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

fn write_file(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, bytes).unwrap();
}

fn write_item(root: &Path, dir_id: &str, metadata: &Value, files: &[(&str, &[u8])]) {
    let dir = root.join("images").join(format!("{dir_id}.info"));
    fs::create_dir_all(&dir).unwrap();
    write_file(
        &dir.join("metadata.json"),
        &serde_json::to_vec_pretty(metadata).unwrap(),
    );
    for (name, bytes) in files {
        write_file(&dir.join(name), bytes);
    }
}

struct MainSample {
    lib_root: PathBuf,
    _base: tempfile::TempDir,
    png_a: Vec<u8>,
    png_b: Vec<u8>,
    png_c: Vec<u8>,
    thumb_a: Vec<u8>,
    thumb_b: Vec<u8>,
}

fn build_main_sample() -> MainSample {
    let base = tempdir().unwrap();
    let root = base.path().join("Sample.library");
    fs::create_dir_all(root.join("images")).unwrap();
    let png_a = tiny_png([220, 40, 40]);
    let png_b = tiny_png([40, 180, 60]);
    let png_c = tiny_png([40, 80, 220]);
    let thumb_a = tiny_png([250, 230, 120]);
    let thumb_b = tiny_png([120, 230, 250]);

    let metadata = json!({
        "folders": [
            {
                "id": F_TRAVEL,
                "name": "Travel",
                "description": "",
                "children": [
                    {
                        "id": F_JAPAN,
                        "name": "Japan",
                        "description": "",
                        "children": [],
                        "modificationTime": 1760228305814_i64,
                        "tags": [],
                        "password": "",
                        "passwordTips": ""
                    }
                ],
                "modificationTime": 1759876356012_i64,
                "tags": [],
                "password": "",
                "passwordTips": ""
            },
            {
                "id": F_WORK,
                "name": "Work",
                "description": "",
                "children": [],
                "modificationTime": 1759876345810_i64,
                "tags": [],
                "password": "",
                "passwordTips": ""
            },
            {
                "id": F_EMPTY,
                "name": "Empty",
                "description": "",
                "children": [],
                "modificationTime": 1759876345811_i64,
                "tags": [],
                "password": "",
                "passwordTips": ""
            },
            {
                "id": F_VAULT,
                "name": "Vault",
                "description": "",
                "children": [
                    {
                        "id": F_VAULT_INNER,
                        "name": "VaultInner",
                        "description": "",
                        "children": [],
                        "modificationTime": 1759876345812_i64,
                        "tags": [],
                        "password": "",
                        "passwordTips": ""
                    }
                ],
                "modificationTime": 1759876345813_i64,
                "tags": [],
                "password": "c2VjcmV0",
                "passwordTips": "hint"
            }
        ],
        "smartFolders": [],
        "quickAccess": [],
        "tagsGroups": [],
        "modificationTime": 1760231728179_i64,
        "applicationVersion": "4.0.0"
    });
    write_file(
        &root.join("metadata.json"),
        &serde_json::to_vec_pretty(&metadata).unwrap(),
    );
    write_file(
        &root.join("mtime.json"),
        &serde_json::to_vec_pretty(&json!({ ID_A: 1760228119055_i64, "all": 13 })).unwrap(),
    );

    write_item(
        &root,
        ID_A,
        &json!({
            "id": "WRONGJSONID",
            "name": "sunset",
            "size": png_a.len(),
            "ext": "png",
            "tags": ["Animal", "Bird", "animal"],
            "folders": [F_JAPAN, F_WORK],
            "isDeleted": false,
            "url": "https://example.com/a",
            "annotation": "beach trip",
            "modificationTime": 3000_i64,
            "mtime": 2500_i64,
            "width": 640,
            "height": 480
        }),
        &[("sunset.png", &png_a), ("sunset_thumbnail.png", &thumb_a)],
    );
    write_item(
        &root,
        ID_B,
        &json!({
            "id": ID_B,
            "name": "sunset",
            "size": png_b.len(),
            "ext": "png",
            "tags": ["Night"],
            "folders": [F_WORK],
            "isDeleted": false,
            "modificationTime": 2000_i64,
            "mtime": 2000_i64,
            "width": 8,
            "height": 6
        }),
        &[("sunset.png", &png_b), ("sunset_thumbnail.png", &thumb_b)],
    );
    write_item(
        &root,
        ID_C,
        &json!({
            "name": "forest",
            "ext": "png",
            "tags": [],
            "folders": [F_TRAVEL],
            "isDeleted": false,
            "modificationTime": 1500_i64,
            "width": 8,
            "height": 6
        }),
        &[("forest.png", &png_c)],
    );
    write_item(
        &root,
        ID_DUP,
        &json!({
            "name": "sunset-copy",
            "ext": "png",
            "tags": ["Animal"],
            "folders": [F_TRAVEL],
            "isDeleted": false,
            "modificationTime": 1800_i64,
            "width": 8,
            "height": 6
        }),
        &[("sunset-copy.png", &png_a)],
    );
    let secret_png = tiny_png([9, 9, 9]);
    write_item(
        &root,
        ID_DELETED,
        &json!({
            "name": "deleted-secret",
            "ext": "png",
            "tags": ["SecretDeleted"],
            "folders": [F_TRAVEL],
            "isDeleted": true,
            "modificationTime": 900_i64
        }),
        &[("deleted-secret.png", &secret_png)],
    );
    write_item(
        &root,
        ID_PROTECTED,
        &json!({
            "name": "vault-secret",
            "ext": "png",
            "tags": ["VaultTag"],
            "folders": [F_VAULT],
            "isDeleted": false,
            "modificationTime": 800_i64
        }),
        &[("vault-secret.png", &secret_png)],
    );
    write_item(
        &root,
        ID_PROTECTED_INNER,
        &json!({
            "name": "inner-secret",
            "ext": "png",
            "tags": ["InnerTag"],
            "folders": [F_VAULT_INNER],
            "isDeleted": false,
            "modificationTime": 790_i64
        }),
        &[("inner-secret.png", &secret_png)],
    );
    write_item(
        &root,
        ID_MIXED,
        &json!({
            "name": "mixed-secret",
            "ext": "png",
            "tags": ["MixedTag"],
            "folders": [F_TRAVEL, F_VAULT],
            "isDeleted": false,
            "modificationTime": 780_i64
        }),
        &[("mixed-secret.png", &secret_png)],
    );
    write_item(
        &root,
        ID_MISSING,
        &json!({
            "name": "gone",
            "ext": "png",
            "tags": ["MissingTag"],
            "folders": [F_WORK],
            "isDeleted": false,
            "modificationTime": 1000_i64
        }),
        &[("gone_thumbnail.png", &thumb_a)],
    );
    write_item(
        &root,
        ID_TRAVERSAL,
        &json!({
            "name": "../../outside",
            "ext": "png",
            "tags": ["TraversalTag"],
            "folders": [F_TRAVEL],
            "isDeleted": false,
            "modificationTime": 700_i64
        }),
        &[],
    );
    write_file(&base.path().join("outside.png"), &tiny_png([1, 2, 3]));
    write_item(
        &root,
        ID_HIDDEN,
        &json!({
            "name": ".secret",
            "ext": "png",
            "tags": ["HiddenTag"],
            "folders": [F_TRAVEL],
            "isDeleted": false,
            "modificationTime": 600_i64
        }),
        &[(".secret.png", &secret_png)],
    );
    write_item(
        &root,
        ID_UNSUPPORTED,
        &json!({
            "name": "notes",
            "ext": "txt",
            "tags": ["UnsupportedTag"],
            "folders": [F_TRAVEL],
            "isDeleted": false,
            "modificationTime": 500_i64
        }),
        &[("notes.txt", b"plain text")],
    );
    let corrupt_dir = root.join("images").join(format!("{ID_CORRUPT}.info"));
    fs::create_dir_all(&corrupt_dir).unwrap();
    write_file(&corrupt_dir.join("metadata.json"), b"{not json");

    MainSample {
        lib_root: root,
        _base: base,
        png_a,
        png_b,
        png_c,
        thumb_a,
        thumb_b,
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// 源库完整快照：文件清单、大小、mtime、内容 SHA-256、符号链接标记。
fn tree_snapshot(root: &Path) -> Vec<(String, u64, i64, String)> {
    fn visit(base: &Path, dir: &Path, out: &mut Vec<(String, u64, i64, String)>) {
        let mut entries: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap())
            .collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let path = entry.path();
            let rel = path
                .strip_prefix(base)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            let meta = fs::symlink_metadata(&path).unwrap();
            if meta.file_type().is_symlink() {
                out.push((rel, 0, 0, "symlink".to_string()));
            } else if meta.is_dir() {
                out.push((rel, 0, 0, "dir".to_string()));
                visit(base, &path, out);
            } else {
                let bytes = fs::read(&path).unwrap();
                let mtime = meta
                    .modified()
                    .ok()
                    .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|duration| duration.as_millis() as i64)
                    .unwrap_or(0);
                out.push((rel, meta.len(), mtime, sha256_hex(&bytes)));
            }
        }
    }
    let mut out = Vec::new();
    visit(root, root, &mut out);
    out
}

fn ids(items: &[fullfold_core::eagle_library::EagleAsset]) -> BTreeSet<String> {
    items.iter().map(|item| item.id.clone()).collect()
}

#[test]
fn public_format_load_browse_search_preview_and_read_only() {
    let sample = build_main_sample();
    let before = tree_snapshot(&sample.lib_root);

    let library = EagleLibrary::open(&sample.lib_root).unwrap();
    assert_eq!(library.info().name, "Sample");
    assert_eq!(library.info().application_version.as_deref(), Some("4.0.0"));
    assert_eq!(library.info().protected_folders, 2);

    // 带进度/取消的回调：先验证取消不会产出半成品目录，再正常加载。
    let canceled = library.load_catalog_with_progress(|progress| progress.scanned < 2);
    assert!(matches!(canceled, Err(fullfold_core::CoreError::Canceled)));

    let mut saw_progress = false;
    let catalog = library
        .load_catalog_with_progress(|progress| {
            if progress.visible > 0 {
                saw_progress = true;
            }
            true
        })
        .unwrap();
    assert!(saw_progress, "加载过程应回报可见素材进度");

    // 文件夹树：Vault 整棵子树隐藏；Travel 下保留 Japan。
    let root_names: Vec<&str> = catalog
        .folders()
        .iter()
        .map(|node| node.name.as_str())
        .collect();
    assert_eq!(root_names, vec!["Travel", "Work", "Empty"]);
    let travel = catalog.folder(F_TRAVEL).unwrap();
    assert_eq!(travel.children.len(), 1);
    assert_eq!(travel.children[0].path, "Travel/Japan");
    assert!(catalog.folder(F_VAULT).is_none());
    assert!(catalog.folder(F_VAULT_INNER).is_none());

    // 可见素材只有 A/B/C/DUP/MISSING；删除、受保护、混合归属、隐藏、不支持、损坏都不可见。
    let visible_ids = ids(catalog.assets());
    assert_eq!(visible_ids.len(), 5);
    for id in [ID_A, ID_B, ID_C, ID_DUP, ID_MISSING] {
        assert!(visible_ids.contains(id), "{id} 应可见");
    }
    for hidden in [
        ID_DELETED,
        ID_PROTECTED,
        ID_PROTECTED_INNER,
        ID_MIXED,
        ID_TRAVERSAL,
        ID_HIDDEN,
        ID_UNSUPPORTED,
        ID_CORRUPT,
    ] {
        assert!(catalog.asset(hidden).is_none(), "{hidden} 不得可见");
    }

    let stats = catalog.stats();
    assert_eq!(stats.visible_assets, 5);
    assert_eq!(stats.skipped_deleted, 1);
    assert_eq!(stats.skipped_protected, 3);
    assert_eq!(stats.skipped_hidden, 1);
    assert_eq!(stats.skipped_unsupported, 1);
    assert_eq!(stats.skipped_invalid, 2);
    let issues = catalog.issues();
    assert_eq!(issues.len(), 2);
    assert!(
        issues.iter().all(|issue| !issue
            .reason
            .contains(&sample.lib_root.to_string_lossy().to_string())),
        "问题记录不应泄露绝对路径"
    );

    // 目录名优先于 JSON 里的 id；多文件夹归属完整保留。
    let a = catalog.asset(ID_A).unwrap();
    assert!(catalog.asset("WRONGJSONID").is_none());
    assert_eq!(a.name, "sunset");
    assert_eq!(a.ext, "png");
    assert_eq!(a.width, 640);
    assert_eq!(a.height, 480);
    assert_eq!(a.modified_ms, 3000);
    assert_eq!(a.mtime_ms, 2500);
    assert_eq!(a.tags, vec!["Animal", "Bird"]);
    assert_eq!(a.folder_ids, vec![F_JAPAN, F_WORK]);
    assert_eq!(a.folder_paths, vec!["Travel/Japan", "Work"]);
    assert_eq!(a.annotation, "beach trip");
    assert_eq!(a.url.as_deref(), Some("https://example.com/a"));
    assert!(a.original_available && a.thumbnail_available);
    let a_original = catalog.original_path(ID_A).unwrap();
    let a_thumb = catalog.thumbnail_path(ID_A).unwrap().unwrap();
    assert_eq!(a_original.file_name().unwrap(), "sunset.png");
    assert_eq!(a_thumb.file_name().unwrap(), "sunset_thumbnail.png");
    assert_eq!(fs::read(&a_original).unwrap(), sample.png_a);
    assert_eq!(fs::read(&a_thumb).unwrap(), sample.thumb_a);
    assert_eq!(a.bytes, sample.png_a.len() as u64);

    let c = catalog.asset(ID_C).unwrap();
    assert_eq!(c.folder_paths, vec!["Travel"]);
    assert_eq!(
        fs::read(catalog.original_path(ID_C).unwrap()).unwrap(),
        sample.png_c
    );

    // 同名素材：A 与 B 名称都是 sunset，但各自指向自己的目录/原图/缩略图。
    let b = catalog.asset(ID_B).unwrap();
    assert_eq!(b.name, "sunset");
    assert_eq!(b.original_filename, "sunset.png");
    let b_original = catalog.original_path(ID_B).unwrap();
    let b_thumb = catalog.thumbnail_path(ID_B).unwrap().unwrap();
    assert_ne!(a_original, b_original);
    assert_ne!(a_thumb, b_thumb);
    assert_eq!(fs::read(&b_original).unwrap(), sample.png_b);
    assert_eq!(fs::read(&b_thumb).unwrap(), sample.thumb_b);

    // 缺失原图：可见但明确标记不可用；缩略图只走缩略图接口；预览/原图路径必须报错。
    let missing = catalog.asset(ID_MISSING).unwrap();
    assert!(!missing.original_available);
    assert!(missing.thumbnail_available);
    assert!(missing.original_path.is_none());
    assert_eq!(missing.bytes, 0);
    let missing_thumb = catalog.thumbnail_path(ID_MISSING).unwrap().unwrap();
    assert_eq!(missing_thumb.file_name().unwrap(), "gone_thumbnail.png");
    assert_eq!(fs::read(&missing_thumb).unwrap(), sample.thumb_a);
    assert!(catalog.original_path(ID_MISSING).is_err());
    assert!(
        catalog.preview(ID_MISSING).is_err(),
        "缺失原图不得拿缩略图顶替"
    );

    // 最终读取点复核：合法主文件路径通过并复用当前可见性/普通文件校验；缺失原图、受保护/隐藏条目、缩略图路径均拒绝。
    let validated_a = library.validate_original_rel(&format!("images/{ID_A}.info/sunset.png")).unwrap();
    assert_eq!(fs::read(&validated_a).unwrap(), sample.png_a);
    assert!(library
        .validate_original_rel(&format!("images/{ID_MISSING}.info/gone.png"))
        .is_err());
    assert!(library
        .validate_original_rel(&format!("images/{ID_A}.info/sunset_thumbnail.png"))
        .is_err());
    assert!(library
        .validate_original_rel(&format!("images/{ID_PROTECTED}.info/secret.png"))
        .is_err());
    assert!(library
        .validate_original_rel("../outside.png")
        .is_err());

    // 既有外部图库浏览模型：只映射原图可用素材；来源标签/文件夹放只读字段，不写本地标签。
    let gallery = catalog.browse_gallery();
    assert_eq!(gallery.total_images, 4, "缺失原图素材不进入浏览列表");
    assert!(gallery.uncategorized.iter().all(|image| image.rel != format!("images/{ID_MISSING}.info/gone.png")));
    let browse_a = gallery
        .uncategorized
        .iter()
        .find(|image| image.rel == format!("images/{ID_A}.info/sunset.png"))
        .expect("Eagle 主文件应映射为相对原图路径");
    assert_eq!(browse_a.name, "sunset.png");
    assert_eq!(fs::read(browse_a.abs_path(&sample.lib_root)).unwrap(), sample.png_a);
    assert_eq!(browse_a.source_tags, vec!["Animal", "Bird"]);
    assert_eq!(browse_a.source_folder, "Travel/Japan / Work");
    let available_only = catalog.search(
        &EagleSearchQuery {
            only_available: true,
            ..Default::default()
        },
        0,
        0,
    );
    assert_eq!(available_only.total, 4);
    assert!(available_only.hits.iter().all(|hit| hit.id != ID_MISSING));

    let preview_a = catalog.preview(ID_A).unwrap();
    assert_eq!(preview_a.original_path, a_original);
    assert_eq!(preview_a.thumbnail_path.as_ref(), Some(&a_thumb));
    assert_eq!(preview_a.asset.id, ID_A);

    // 标签计数只来自可见素材，且 A 的多文件夹不重复计数。
    let tag_counts = catalog.tag_counts();
    let count_of = |name: &str| {
        tag_counts
            .iter()
            .find(|tag| tag.name.eq_ignore_ascii_case(name))
            .map(|tag| tag.count)
    };
    assert_eq!(count_of("Animal"), Some(2));
    assert_eq!(count_of("Bird"), Some(1));
    assert_eq!(count_of("Night"), Some(1));
    assert_eq!(count_of("MissingTag"), Some(1));
    for hidden_tag in [
        "SecretDeleted",
        "VaultTag",
        "InnerTag",
        "MixedTag",
        "HiddenTag",
        "UnsupportedTag",
        "TraversalTag",
    ] {
        assert_eq!(count_of(hidden_tag), None, "{hidden_tag} 不得泄露");
    }

    // 搜索：名称、标签、文件夹层次、备注、URL、扩展名、分页。
    let all = catalog.search(&EagleSearchQuery::default(), 0, 0);
    assert_eq!(all.total, 5);
    let sunset = catalog.search(
        &EagleSearchQuery {
            text: "sunset".into(),
            ..Default::default()
        },
        0,
        0,
    );
    assert_eq!(sunset.total, 3);
    assert_eq!(
        sunset
            .hits
            .iter()
            .map(|hit| hit.id.as_str())
            .collect::<Vec<_>>(),
        vec![ID_A, ID_B, ID_DUP],
        "结果按入库时间倒序"
    );
    let by_tag = catalog.search(
        &EagleSearchQuery {
            tags: vec!["animal".into(), "BIRD".into()],
            ..Default::default()
        },
        0,
        0,
    );
    assert_eq!(by_tag.total, 1);
    assert_eq!(by_tag.hits[0].id, ID_A);
    let multi_token = catalog.search(
        &EagleSearchQuery {
            text: "bird work".into(),
            ..Default::default()
        },
        0,
        0,
    );
    assert_eq!(multi_token.total, 1);
    assert_eq!(multi_token.hits[0].id, ID_A);
    let by_folder = catalog.search(
        &EagleSearchQuery {
            text: "beach".into(),
            ..Default::default()
        },
        0,
        0,
    );
    assert_eq!(by_folder.total, 1);
    assert_eq!(by_folder.hits[0].id, ID_A);
    let by_url = catalog.search(
        &EagleSearchQuery {
            text: "example.com/a".into(),
            ..Default::default()
        },
        0,
        0,
    );
    assert_eq!(by_url.total, 1);
    let by_folder_path = catalog.search(
        &EagleSearchQuery {
            text: "Travel/Japan".into(),
            ..Default::default()
        },
        0,
        0,
    );
    assert_eq!(by_folder_path.total, 1);
    assert_eq!(by_folder_path.hits[0].id, ID_A);

    // 文件夹筛选：不含子文件夹只命中直接归属；含子文件夹包含后代；多文件夹不重复出现。
    let direct_japan = catalog.search(
        &EagleSearchQuery {
            folder_id: Some(F_JAPAN.into()),
            ..Default::default()
        },
        0,
        0,
    );
    assert_eq!(ids(&direct_japan.hits), BTreeSet::from([ID_A.to_string()]));
    assert_eq!(
        ids(&catalog.assets_in_folder(F_TRAVEL, true)),
        BTreeSet::from([ID_A.to_string(), ID_C.to_string(), ID_DUP.to_string()])
    );
    assert_eq!(
        ids(&catalog.assets_in_folder(F_TRAVEL, false)),
        BTreeSet::from([ID_C.to_string(), ID_DUP.to_string()])
    );
    let protected_folder = catalog.search(
        &EagleSearchQuery {
            folder_id: Some(F_VAULT.into()),
            include_subfolders: true,
            ..Default::default()
        },
        0,
        0,
    );
    assert_eq!(protected_folder.total, 0);
    assert!(protected_folder.hits.is_empty());

    // 受保护/隐藏/删除内容及标签搜不到。
    for secret in [
        "secret",
        "vaulttag",
        "innertag",
        "mixedtag",
        "secretdeleted",
        "missingtagx",
    ] {
        let page = catalog.search(
            &EagleSearchQuery {
                text: secret.into(),
                ..Default::default()
            },
            0,
            0,
        );
        if secret == "secret" {
            assert_eq!(page.total, 0, "隐藏/删除/受保护名称不得被搜到");
        } else {
            assert_eq!(page.total, 0, "{secret} 不得被搜到");
        }
    }
    let ext_filter = catalog.search(
        &EagleSearchQuery {
            exts: vec!["PNG".into()],
            ..Default::default()
        },
        0,
        0,
    );
    assert_eq!(ext_filter.total, 5);
    let ext_none = catalog.search(
        &EagleSearchQuery {
            exts: vec!["jpg".into()],
            ..Default::default()
        },
        0,
        0,
    );
    assert_eq!(ext_none.total, 0);
    let paged = catalog.search(&EagleSearchQuery::default(), 1, 2);
    assert_eq!(paged.total, 5);
    assert_eq!(paged.hits.len(), 2);
    assert_eq!(
        paged
            .hits
            .iter()
            .map(|hit| hit.id.as_str())
            .collect::<Vec<_>>(),
        vec![ID_B, ID_DUP]
    );

    // 全部只读操作完成后，源库文件清单、大小、mtime 与内容摘要逐字节不变。
    let after = tree_snapshot(&sample.lib_root);
    assert_eq!(before, after, "读取/搜索/预览不得改动 Eagle 源库任何文件");
}

#[test]
fn selected_import_dedupes_keeps_source_tags_out_and_never_uses_thumbnail() {
    let sample = build_main_sample();
    let before_eagle = tree_snapshot(&sample.lib_root);
    let library = EagleLibrary::open(&sample.lib_root).unwrap();
    let catalog = library.load_catalog().unwrap();

    let fullfold_base = tempdir().unwrap();
    let backend = Fullfold::open(fullfold_base.path()).unwrap();

    let import_ids = vec![
        ID_A.to_string(),
        ID_A.to_string(),
        ID_DUP.to_string(),
        ID_MISSING.to_string(),
        ID_PROTECTED.to_string(),
        ID_DELETED.to_string(),
        "UNKNOWN_ITEM_1".to_string(),
        ID_B.to_string(),
    ];
    let plan = catalog.import_plan(&[ID_A.to_string(), ID_MISSING.to_string()]);
    assert_eq!(plan.selected, 2);
    assert_eq!(plan.sources.len(), 1);
    assert_eq!(plan.rejected.len(), 1);
    assert_eq!(plan.rejected[0].item_id, ID_MISSING);

    let mut progress_events = 0usize;
    let outcome = catalog
        .import_selected(&backend, &import_ids, None, &mut |_| {
            progress_events += 1;
        })
        .unwrap();
    assert!(progress_events >= 1);
    assert_eq!(outcome.report.imported, 2);
    assert_eq!(outcome.report.duplicates, 1);
    assert!(outcome.report.failed.is_empty());
    assert_eq!(outcome.report.imported_ids.len(), 2);
    let rejected_ids: BTreeSet<&str> = outcome
        .rejected
        .iter()
        .map(|rejection| rejection.item_id.as_str())
        .collect();
    assert_eq!(
        rejected_ids,
        BTreeSet::from([ID_MISSING, ID_PROTECTED, ID_DELETED, "UNKNOWN_ITEM_1"])
    );

    // 导入后的 Fullfold 条目：原件等于 Eagle 原图，本地标签为空，来源标签未污染本地标签。
    let page = backend
        .query(&Filter::default(), Sort::AddedDesc, 0, 100)
        .unwrap();
    assert_eq!(page.total, 2);
    let mut found_names = BTreeSet::new();
    for summary in &page.items {
        let item = backend.item(&summary.id).unwrap();
        assert!(
            item.tags.is_empty(),
            "Eagle 来源标签不得变成 Fullfold 本地标签"
        );
        found_names.insert(item.original_filename.clone());
        let original = backend.original_path(&summary.id).unwrap();
        let bytes = fs::read(&original).unwrap();
        let item_dir = original.parent().unwrap().parent().unwrap();
        let item_json: Value =
            serde_json::from_slice(&fs::read(item_dir.join("item.json")).unwrap()).unwrap();
        assert_eq!(item_json["tags"], json!([]));
        assert_eq!(
            item_json["schema_version"],
            json!(1),
            "图片条目 item.json 既有 schema_version 不得漂移"
        );
        if item.original_filename == "sunset.png" {
            assert!(bytes == sample.png_a || bytes == sample.png_b);
            assert_ne!(bytes, sample.thumb_a, "不得把缩略图当成原图导入");
        }
    }
    assert_eq!(found_names, BTreeSet::from(["sunset.png".to_string()]));
    assert!(
        backend.tags().unwrap().is_empty(),
        "本地标签表不得出现来源标签"
    );
    assert!(
        !fullfold_base
            .path()
            .join(".fullfold/external-tags.json")
            .exists(),
        "来源标签/外部标签文件不得被写入"
    );
    // 缺失原图的条目绝不回退缩略图：其缩略图颜色（thumb_a）不在图库中。
    let all_items = backend
        .query(&Filter::default(), Sort::AddedDesc, 0, 100)
        .unwrap();
    for summary in &all_items.items {
        let original = backend.original_path(&summary.id).unwrap();
        assert_ne!(fs::read(&original).unwrap(), sample.thumb_a);
    }

    // 重复导入：全部按内容去重，不新增条目，不覆盖已有标签。
    let item_dirs_before = count_item_dirs(fullfold_base.path());
    let again = catalog
        .import_selected(
            &backend,
            &[ID_A.to_string(), ID_DUP.to_string(), ID_B.to_string()],
            None,
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(again.report.imported, 0);
    assert_eq!(again.report.duplicates, 3);
    assert!(again.report.failed.is_empty());
    assert!(again.rejected.is_empty());
    assert_eq!(count_item_dirs(fullfold_base.path()), item_dirs_before);
    assert_eq!(
        backend
            .query(&Filter::default(), Sort::AddedDesc, 0, 100)
            .unwrap()
            .total,
        2
    );

    // 失败安全：一个损坏原图不影响同批其它素材与既有图库数据。
    let broken_dir = sample.lib_root.join("images").join("MGMYDH18YSISE.info");
    const ID_BROKEN: &str = "MGMYDH18YSISE";
    fs::create_dir_all(&broken_dir).unwrap();
    write_file(
        &broken_dir.join("metadata.json"),
        &serde_json::to_vec_pretty(&json!({
            "name": "broken",
            "ext": "png",
            "tags": ["BrokenTag"],
            "folders": [F_TRAVEL],
            "isDeleted": false,
            "modificationTime": 400_i64
        }))
        .unwrap(),
    );
    write_file(&broken_dir.join("broken.png"), b"this-is-not-a-png");
    let before_broken = tree_snapshot(&sample.lib_root);
    let catalog2 = library.load_catalog().unwrap();
    let outcome2 = catalog2
        .import_selected(
            &backend,
            &[ID_BROKEN.to_string(), ID_C.to_string()],
            None,
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(outcome2.report.imported, 1);
    assert_eq!(outcome2.report.duplicates, 0);
    assert_eq!(outcome2.report.failed.len(), 1);
    assert_eq!(outcome2.report.failed[0].0, "broken.png");
    assert_eq!(
        backend
            .query(&Filter::default(), Sort::AddedDesc, 0, 100)
            .unwrap()
            .total,
        3
    );
    assert!(backend.item(&outcome.report.imported_ids[0]).is_ok());
    assert!(backend.item(&outcome.report.imported_ids[1]).is_ok());
    assert_eq!(
        fs::read_dir(fullfold_base.path().join(".fullfold/staging"))
            .unwrap()
            .count(),
        0,
        "导入失败后不得残留暂存目录"
    );
    let after_failure = backend
        .query(&Filter::default(), Sort::AddedDesc, 0, 100)
        .unwrap();
    let imported_c = after_failure
        .items
        .iter()
        .find(|summary| summary.title == "forest")
        .expect("损坏条目不应影响同批正常素材入库");
    assert_eq!(
        fs::read(backend.original_path(&imported_c.id).unwrap()).unwrap(),
        sample.png_c
    );
    // 重新打开同一图库仍可用，索引没有因失败损坏。
    drop(backend);
    let reopened = Fullfold::open(fullfold_base.path()).unwrap();
    assert_eq!(
        reopened
            .query(&Filter::default(), Sort::AddedDesc, 0, 100)
            .unwrap()
            .total,
        3
    );
    assert_eq!(tree_snapshot(&sample.lib_root), before_broken);
    assert_ne!(
        before_eagle,
        tree_snapshot(&sample.lib_root),
        "仅新增了测试用损坏条目"
    );

    // 清理测试新增条目后，还原到最初的 Eagle 源库快照并再次核对完全一致。
    fs::remove_dir_all(&broken_dir).unwrap();
    assert_eq!(tree_snapshot(&sample.lib_root), before_eagle);
}

fn count_item_dirs(lib_root: &Path) -> usize {
    fn visit(dir: &Path) -> usize {
        let mut count = 0;
        let Ok(entries) = fs::read_dir(dir) else {
            return 0;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if path.join("item.json").is_file() {
                    count += 1;
                } else {
                    count += visit(&path);
                }
            }
        }
        count
    }
    visit(lib_root)
}

#[test]
fn corrupt_roots_and_missing_paths_fail_closed() {
    let base = tempdir().unwrap();
    assert!(matches!(
        EagleLibrary::open(&base.path().join("missing.library")),
        Err(fullfold_core::CoreError::NotFound(_))
    ));

    let empty = base.path().join("Empty.library");
    fs::create_dir_all(&empty).unwrap();
    assert!(matches!(
        EagleLibrary::open(&empty),
        Err(fullfold_core::CoreError::NotFound(_))
    ));

    let no_images = base.path().join("NoImages.library");
    fs::create_dir_all(&no_images).unwrap();
    write_file(&no_images.join("metadata.json"), br#"{"folders":[]}"#);
    assert!(matches!(
        EagleLibrary::open(&no_images),
        Err(fullfold_core::CoreError::NotFound(_))
    ));

    let corrupt = base.path().join("Corrupt.library");
    fs::create_dir_all(corrupt.join("images")).unwrap();
    write_file(&corrupt.join("metadata.json"), b"{not json");
    assert!(matches!(
        EagleLibrary::open(&corrupt),
        Err(fullfold_core::CoreError::Corrupt(_))
    ));

    let bad_folders = base.path().join("BadFolders.library");
    fs::create_dir_all(bad_folders.join("images")).unwrap();
    write_file(&bad_folders.join("metadata.json"), br#"{"folders":"nope"}"#);
    assert!(matches!(
        EagleLibrary::open(&bad_folders),
        Err(fullfold_core::CoreError::Corrupt(_))
    ));

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let target = base.path().join("Real.library");
        fs::create_dir_all(target.join("images")).unwrap();
        write_file(&target.join("metadata.json"), br#"{"folders":[]}"#);
        let link = base.path().join("Link.library");
        symlink(&target, &link).unwrap();
        // 用户显式选择的库根符号链接可解析到真实目录；images 本身是符号链接则拒绝。
        assert!(EagleLibrary::open(&link).is_ok());

        let evil = base.path().join("EvilImages.library");
        fs::create_dir_all(&evil).unwrap();
        write_file(&evil.join("metadata.json"), br#"{"folders":[]}"#);
        symlink(target.join("images"), evil.join("images")).unwrap();
        assert!(matches!(
            EagleLibrary::open(&evil),
            Err(fullfold_core::CoreError::Corrupt(_))
        ));
    }
}

#[test]
fn offline_library_fails_cleanly_without_touching_fullfold() {
    let sample = build_main_sample();
    let library = EagleLibrary::open(&sample.lib_root).unwrap();
    let catalog = library.load_catalog().unwrap();

    let fullfold_base = tempdir().unwrap();
    let backend = Fullfold::open(fullfold_base.path()).unwrap();
    let offline_path = sample._base.path().join("Offline.library");
    fs::rename(&sample.lib_root, &offline_path).unwrap();

    assert!(catalog.original_path(ID_A).is_err());
    assert!(catalog.preview(ID_A).is_err());
    assert!(catalog.thumbnail_path(ID_A).is_err());
    assert!(library.load_catalog().is_err());

    let outcome = catalog
        .import_selected(&backend, &[ID_A.to_string()], None, &mut |_| {})
        .unwrap();
    assert_eq!(outcome.report.imported, 0);
    assert_eq!(outcome.report.duplicates, 0);
    assert!(outcome.report.failed.is_empty());
    assert_eq!(outcome.rejected.len(), 1);
    assert_eq!(outcome.rejected[0].item_id, ID_A);
    assert_eq!(
        backend
            .query(&Filter::default(), Sort::AddedDesc, 0, 100)
            .unwrap()
            .total,
        0
    );
    // 恢复后同一快照可重新定位已校验路径（快照只存元数据，不缓存不可信句柄）。
    fs::rename(&offline_path, &sample.lib_root).unwrap();
    assert!(catalog.original_path(ID_A).is_ok());
}

#[cfg(unix)]
#[test]
fn symlinked_items_or_originals_are_rejected_and_thumb_symlink_is_ignored() {
    use std::os::unix::fs::symlink;

    let base = tempdir().unwrap();
    let root = base.path().join("Sym.library");
    fs::create_dir_all(root.join("images")).unwrap();
    write_file(
        &root.join("metadata.json"),
        &serde_json::to_vec_pretty(&json!({
            "folders": [],
            "applicationVersion": "4.0.0"
        }))
        .unwrap(),
    );
    let outside = base.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    let outside_png = tiny_png([250, 0, 250]);
    write_file(&outside.join("secret.png"), &outside_png);
    write_file(
        &outside.join("metadata.json"),
        &serde_json::to_vec_pretty(&json!({
            "name": "outside-secret",
            "ext": "png",
            "folders": []
        }))
        .unwrap(),
    );

    // 1) 条目目录本身是指向外部的符号链接。
    symlink(&outside, root.join("images").join("SYMLINKITEM1.info")).unwrap();

    // 2) 条目目录正常，但原图是指向外部的符号链接。
    let bad_orig = root.join("images").join("SYMLINKITEM2.info");
    fs::create_dir_all(&bad_orig).unwrap();
    write_file(
        &bad_orig.join("metadata.json"),
        &serde_json::to_vec_pretty(&json!({
            "name": "linked-original",
            "ext": "png",
            "tags": ["SymlinkTag"],
            "folders": []
        }))
        .unwrap(),
    );
    symlink(
        &outside.join("secret.png"),
        bad_orig.join("linked-original.png"),
    )
    .unwrap();

    // 3) 原图正常，但缩略图是指向外部的符号链接：只忽略缩略图，不跟随链接。
    let good = root.join("images").join("SYMLINKITEM3.info");
    fs::create_dir_all(&good).unwrap();
    let good_png = tiny_png([10, 200, 10]);
    write_file(
        &good.join("metadata.json"),
        &serde_json::to_vec_pretty(&json!({
            "name": "good",
            "ext": "png",
            "tags": ["GoodTag"],
            "folders": [],
            "modificationTime": 100
        }))
        .unwrap(),
    );
    write_file(&good.join("good.png"), &good_png);
    symlink(&outside.join("secret.png"), good.join("good_thumbnail.png")).unwrap();

    let before = tree_snapshot(&root);
    let library = EagleLibrary::open(&root).unwrap();
    let catalog = library.load_catalog().unwrap();
    assert_eq!(
        ids(catalog.assets()),
        BTreeSet::from(["SYMLINKITEM3".to_string()])
    );
    let good_asset = catalog.asset("SYMLINKITEM3").unwrap();
    assert!(good_asset.original_available);
    assert!(!good_asset.thumbnail_available);
    assert!(catalog.thumbnail_path("SYMLINKITEM3").unwrap().is_none());
    assert!(catalog.asset("SYMLINKITEM1").is_none());
    assert!(catalog.asset("SYMLINKITEM2").is_none());
    assert!(catalog.original_path("SYMLINKITEM1").is_err());
    assert!(catalog.original_path("SYMLINKITEM2").is_err());
    assert!(
        !catalog
            .tag_counts()
            .iter()
            .any(|tag| tag.name == "SymlinkTag")
    );

    let fullfold_base = tempdir().unwrap();
    let backend = Fullfold::open(fullfold_base.path()).unwrap();
    let outcome = catalog
        .import_selected(
            &backend,
            &[
                "SYMLINKITEM1".to_string(),
                "SYMLINKITEM2".to_string(),
                "SYMLINKITEM3".to_string(),
            ],
            None,
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(outcome.report.imported, 1);
    assert_eq!(outcome.rejected.len(), 2);
    let page = backend
        .query(&Filter::default(), Sort::AddedDesc, 0, 100)
        .unwrap();
    assert_eq!(page.total, 1);
    let original = backend.original_path(&page.items[0].id).unwrap();
    assert_eq!(fs::read(&original).unwrap(), good_png);
    assert_ne!(fs::read(&original).unwrap(), outside_png);
    assert_eq!(tree_snapshot(&root), before);
}

#[test]
fn root_metadata_changes_apply_to_same_handle_catalog_and_validation() {
    let sample = build_main_sample();
    let library = EagleLibrary::open(&sample.lib_root).unwrap();
    let before = library.load_catalog().unwrap();
    assert!(before.asset(ID_A).is_some());
    assert!(before.folder(F_TRAVEL).is_some());
    assert_eq!(before.info().protected_folders, 2);
    assert!(library
        .validate_original_rel(&format!("images/{ID_A}.info/sunset.png"))
        .is_ok());

    // 同一句柄存活期间给 Travel 设置密码：后续重读与路径复核都必须立刻生效。
    let meta_path = sample.lib_root.join("metadata.json");
    let mut value: Value = serde_json::from_slice(&fs::read(&meta_path).unwrap()).unwrap();
    for folder in value["folders"].as_array_mut().unwrap() {
        if folder["id"] == F_TRAVEL {
            folder["password"] = json!("secret");
        }
    }
    fs::write(&meta_path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();

    let after = library.load_catalog().unwrap();
    for id in [ID_A, ID_C, ID_DUP] {
        assert!(after.asset(id).is_none(), "新受保护文件夹下素材 {id} 不得出现");
    }
    assert!(after.folder(F_TRAVEL).is_none());
    assert!(after.folder(F_JAPAN).is_none());
    assert!(after.asset(ID_B).is_some(), "未受保护文件夹素材仍可见");
    assert_eq!(after.info().protected_folders, 4);
    assert!(library
        .validate_original_rel(&format!("images/{ID_A}.info/sunset.png"))
        .is_err());
    assert!(library
        .validate_original_rel(&format!("images/{ID_B}.info/sunset.png"))
        .is_ok());
}
