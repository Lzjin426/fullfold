use super::{
    DEFAULT_LIBRARY_FOLDER, WELCOME_CARD_RADIUS, WELCOME_CARD_W, is_current_library,
    onboarding_can_dismiss, onboarding_heading, resolve_new_library_target, welcome_card_rect,
};
use crate::i18n::Lang;
use crate::ui::onboarding_new::{
    concise_place_label, shorten_path_for_display, validate_new_library_name,
    validate_new_library_target_for_create,
};
use crate::ui::onboarding_switch::{semantic_library_path, semantic_library_path_for};
use std::path::Path;

#[test]
fn first_run_mode_cannot_be_dismissed() {
    // 首次建库必须留在引导页：Esc / 返回都不应生效。
    assert!(!onboarding_can_dismiss(false));
    let (tag, title) = onboarding_heading(false);
    assert_eq!(tag, "首次使用 · 创建资料库");
    assert_eq!(title, "新建资料库");
}

#[test]
fn switch_mode_is_dismissable_with_switch_copy() {
    // 应用内换库：Esc / 返回关闭回主界面，文案统一为「资料库」。
    assert!(onboarding_can_dismiss(true));
    let (tag, title) = onboarding_heading(true);
    assert_eq!(tag, "切换或新建资料库");
    assert_eq!(title, "切换资料库");
}

#[test]
fn risky_folders_get_fullfold_subfolder() {
    // 桌面/下载/文稿/主目录（按真实平台能力判定）与非空文件夹都下钻 Fullfold。
    let home = crate::platform::caps::home_dir().expect("测试机应能解析主目录");
    for dir in [
        home.clone(),
        home.join("Desktop"),
        home.join("Downloads"),
        home.join("Documents"),
    ] {
        let target = resolve_new_library_target(&dir, false);
        assert_eq!(
            target,
            dir.join(DEFAULT_LIBRARY_FOLDER),
            "特殊目录不允许原地建库：{}",
            dir.display()
        );
    }
    let ordinary = std::env::temp_dir().join("fullfold-onboarding-empty-check");
    assert_eq!(resolve_new_library_target(&ordinary, false), ordinary);
    assert_eq!(
        resolve_new_library_target(&ordinary, true),
        ordinary.join(DEFAULT_LIBRARY_FOLDER),
        "非空目录必须下钻安全子文件夹"
    );
}

#[test]
fn current_library_badge_matches_same_recent_path() {
    let root = Path::new("/example/libs/main");
    assert!(is_current_library("/example/libs/main", Some(root)));
    assert!(!is_current_library("/example/libs/other", Some(root)));
    assert!(!is_current_library("/example/libs/main", None));
}

#[test]
fn welcome_card_is_centered_with_shared_dialog_radius() {
    assert_eq!(WELCOME_CARD_W, 372.0);
    assert_eq!(WELCOME_CARD_RADIUS, crate::palette::RADIUS_DIALOG);
    let (x, y, w, h) = welcome_card_rect(1360.0, 860.0);
    assert_eq!(w, 372.0, "常规窗口下卡片取 `.libCore` 宽度");
    assert!((x * 2.0 + w - 1360.0).abs() < 0.01, "卡片水平居中");
    assert!((y * 2.0 + h - 860.0).abs() < 0.01, "卡片垂直居中");
    assert!(y + h <= 860.0, "卡片高度不超出视口");
    // 小窗口收窄到视口内，矩形始终合法。
    let (x, y, w, h) = welcome_card_rect(420.0, 320.0);
    assert!(w <= 420.0 && h <= 320.0);
    assert!(x >= 0.0 && y >= 0.0 && x + w <= 420.01 && y + h <= 320.01);
}

#[test]
fn legacy_split_view_hero_layout_is_gone() {
    let (_, _, w, _) = welcome_card_rect(2000.0, 1000.0);
    assert_eq!(w, 372.0, "欢迎层不再是整窗左右分栏");
}

#[test]
fn new_library_name_validation_and_path_shortening() {
    let parent = Path::new("/tmp/fullfold-unit-parent");
    let recent = vec!["/tmp/fullfold-unit-parent/Existing".to_string()];
    assert_eq!(
        validate_new_library_name("Fullfold", parent, &recent).unwrap(),
        parent.join("Fullfold")
    );
    assert_eq!(
        validate_new_library_name("  我的收藏  ", parent, &recent).unwrap(),
        parent.join("我的收藏")
    );
    assert!(validate_new_library_name("   ", parent, &recent).is_err());
    assert!(validate_new_library_name("a/b", parent, &recent).is_err());
    assert!(validate_new_library_name("a\\b", parent, &recent).is_err());
    assert!(validate_new_library_name("a:b", parent, &recent).is_err());
    assert!(validate_new_library_name(".", parent, &recent).is_err());
    assert!(validate_new_library_name("..", parent, &recent).is_err());
    assert!(validate_new_library_name("Existing", parent, &recent).is_err());
    if let Some(home) = crate::platform::caps::home_dir() {
        assert_eq!(
            shorten_path_for_display(&home.join("Documents/Fullfold")),
            "~/Documents/Fullfold"
        );
        assert_eq!(concise_place_label(&home.join("Documents")), "文稿");
        assert_eq!(concise_place_label(&home.join("Desktop")), "桌面");
    }
    assert_eq!(
        concise_place_label(Path::new("/tmp/custom-folder")),
        "custom-folder"
    );
}

#[test]
fn create_target_rejects_non_empty_dir_existing_lib_file_and_symlinks() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "fullfold-onb-safety-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();

    // 1. 合法默认名（目录尚不存在）允许创建。
    assert_eq!(
        validate_new_library_target_for_create("Fullfold", &root, &[]).unwrap(),
        root.join("Fullfold")
    );
    // 2. 空目录允许创建。
    let empty_dir = root.join("Empty");
    std::fs::create_dir(&empty_dir).unwrap();
    assert_eq!(
        validate_new_library_target_for_create("Empty", &root, &[]).unwrap(),
        empty_dir
    );
    // 3. 已存在资料库（含 .fullfold）：渲染期纯校验不读盘、显式创建时拒绝。
    let existing_lib = root.join("ExistingLib");
    std::fs::create_dir_all(existing_lib.join(".fullfold")).unwrap();
    assert!(validate_new_library_name("ExistingLib", &root, &[]).is_ok());
    let err = validate_new_library_target_for_create("ExistingLib", &root, &[]).unwrap_err();
    assert!(err.contains("同名资料库"), "{err}");
    // 4. 普通非空目录（无 .fullfold）：拒绝且不写入 .fullfold。
    let non_empty = root.join("Photos");
    std::fs::create_dir(&non_empty).unwrap();
    std::fs::write(non_empty.join("note.txt"), b"keep").unwrap();
    let err = validate_new_library_target_for_create("Photos", &root, &[]).unwrap_err();
    assert!(err.contains("非空文件夹"), "{err}");
    assert!(!non_empty.join(".fullfold").exists());
    // 5. 同名普通文件：拒绝。
    std::fs::write(root.join("PlainFile"), b"x").unwrap();
    let err = validate_new_library_target_for_create("PlainFile", &root, &[]).unwrap_err();
    assert!(err.contains("同名文件"), "{err}");
    // 6. 符号链接（含有效链接与悬空链接）：不跟随、直接拒绝。
    #[cfg(unix)]
    {
        let outside = root.join("OutsideTarget");
        std::fs::create_dir(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("LinkDir")).unwrap();
        let err = validate_new_library_target_for_create("LinkDir", &root, &[]).unwrap_err();
        assert!(err.contains("符号链接"), "{err}");
        assert!(!outside.join(".fullfold").exists());

        std::os::unix::fs::symlink(root.join("NoSuchDir"), root.join("DanglingLink")).unwrap();
        let err = validate_new_library_target_for_create("DanglingLink", &root, &[]).unwrap_err();
        assert!(err.contains("符号链接"), "{err}");
    }

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn extension_guide_only_opens_for_fresh_new_library() {
    use crate::ui::onboarding_guide::should_open_extension_guide;
    assert!(should_open_extension_guide(true, true, false, false));
    // 老用户（非 fresh_install）、打开已有库、性能/演示模式、已连接一律不打扰。
    assert!(!should_open_extension_guide(false, true, false, false));
    assert!(!should_open_extension_guide(true, false, false, false));
    assert!(!should_open_extension_guide(true, true, true, false));
    assert!(!should_open_extension_guide(true, true, false, true));
}

#[test]
fn extension_guide_escape_and_browser_urls() {
    use crate::ui::onboarding_guide::{
        GuideBrowser, GuideStage, format_pair_code_display, guide_escape_next,
    };
    assert_eq!(guide_escape_next(GuideStage::Home), None);
    assert_eq!(
        guide_escape_next(GuideStage::Code),
        Some(GuideStage::Connect)
    );
    assert_eq!(
        guide_escape_next(GuideStage::Install(GuideBrowser::Chrome)),
        Some(GuideStage::Home)
    );
    assert_eq!(
        guide_escape_next(GuideStage::Connect),
        Some(GuideStage::Home)
    );
    assert_eq!(
        guide_escape_next(GuideStage::Denied),
        Some(GuideStage::Home)
    );

    assert_eq!(
        GuideBrowser::Chrome.extensions_url(),
        Some("chrome://extensions")
    );
    assert_eq!(
        GuideBrowser::Edge.extensions_url(),
        Some("edge://extensions")
    );
    assert_eq!(
        GuideBrowser::Brave.extensions_url(),
        Some("brave://extensions")
    );
    assert_eq!(GuideBrowser::Other.extensions_url(), None);

    assert_eq!(format_pair_code_display(Some("368125")), "368 125");
    assert_eq!(format_pair_code_display(None), "------");
}

#[test]
fn switch_card_semantic_path_uses_place_and_folder() {
    // 常见系统目录按隔离 HOME 映射为对应语言标签；未知路径给可读的
    // 「父目录 / 文件夹名」，不展示截断长绝对路径。中英文结果显式覆盖，不依赖运行期全局语言。
    let home = crate::platform::caps::home_dir().expect("测试机应能解析主目录");
    let docs = home.join("Documents/Fullfold");
    let desktop = home.join("Desktop/设计资料");
    let downloads = home.join("Downloads/素材库");
    let unknown = Path::new("/Volumes/Backup/我的图库");

    assert_eq!(
        semantic_library_path_for(&docs, Lang::ZhCn),
        "文稿 / Fullfold"
    );
    assert_eq!(
        semantic_library_path_for(&desktop, Lang::ZhCn),
        "桌面 / 设计资料"
    );
    assert_eq!(
        semantic_library_path_for(&downloads, Lang::ZhCn),
        "下载 / 素材库"
    );
    assert_eq!(
        semantic_library_path_for(unknown, Lang::ZhCn),
        "Backup / 我的图库"
    );

    assert_eq!(
        semantic_library_path_for(&docs, Lang::En),
        "Documents / Fullfold"
    );
    assert_eq!(
        semantic_library_path_for(&desktop, Lang::En),
        "Desktop / 设计资料"
    );
    assert_eq!(
        semantic_library_path_for(&downloads, Lang::En),
        "Downloads / 素材库"
    );
    // 未知父目录中英文都只取可读目录名，不截断路径。
    assert_eq!(
        semantic_library_path_for(unknown, Lang::En),
        "Backup / 我的图库"
    );

    // 默认入口跟随当前生效语言，与显式语言结果一致。
    let current = crate::i18n::lang();
    assert_eq!(
        semantic_library_path(&docs),
        semantic_library_path_for(&docs, current)
    );
}

#[test]
fn switch_cover_reads_only_cached_thumbs_and_dedupes_sizes() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("fullfold-cover-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(root.join(".fullfold/cache/thumbs")).unwrap();
    // 空库（或未生成缓存）只读返回空，且不会创建缺失目录。
    assert!(crate::platform::caps::cached_library_thumb_samples(&root, 2).is_empty());
    let cache = root.join(".fullfold/cache/thumbs");
    for name in [
        "v2-aaa-100-256.jpg",
        "v2-aaa-100-512.png",
        "v2-bbb-200-256.jpg",
        "v2-ccc-300-512.jpg",
        "legacy-ddd-400-512.jpg",
    ] {
        std::fs::write(cache.join(name), b"x").unwrap();
    }
    let picked = crate::platform::caps::cached_library_thumb_samples(&root, 2);
    assert_eq!(picked.len(), 2);
    let names: Vec<String> = picked
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().to_string())
        .collect();
    // 同一源键 `aaa` 的两个尺寸和 png/jpg 扩展最多出现一次；旧版黑底缓存不参与封面。
    assert!(names.iter().filter(|n| n.starts_with("v2-aaa-")).count() <= 1);
    assert!(names.iter().all(|n| n.starts_with("v2-")));
    assert!(names.iter().all(|n| !n.contains("legacy-")));
    let missing = root.join("never-created");
    assert!(crate::platform::caps::cached_library_thumb_samples(&missing, 2).is_empty());
    assert!(!missing.exists(), "只读不写：不得创建目录");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn switch_cover_picks_transparent_png_when_only_png_cache_exists() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "fullfold-cover-png-{}-{stamp}",
        std::process::id()
    ));
    let cache = root.join(".fullfold/cache/thumbs");
    std::fs::create_dir_all(&cache).unwrap();
    std::fs::write(cache.join("v2-eee-500-512.png"), b"png").unwrap();
    std::fs::write(cache.join("legacy-fff-600-512.jpg"), b"old").unwrap();
    let picked = crate::platform::caps::cached_library_thumb_samples(&root, 2);
    assert_eq!(picked.len(), 1);
    assert_eq!(
        picked[0].file_name().and_then(|n| n.to_str()),
        Some("v2-eee-500-512.png"),
        "纯透明 PNG 缩略图必须被选中，且旧版黑底 JPG 不得参与"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn empty_and_single_library_switchers_fit_the_viewport() {
    assert_eq!(super::switcher_width(WELCOME_CARD_W, 0), 312.);
    assert_eq!(super::switcher_width(WELCOME_CARD_W, 1), 312.);
    assert_eq!(super::switcher_width(WELCOME_CARD_W, 2), WELCOME_CARD_W);
    assert_eq!(super::switcher_width(280., 1), 280.);
}
