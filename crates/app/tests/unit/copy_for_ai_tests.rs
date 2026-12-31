//! 黑盒考卷 2（桌面端逻辑侧）：全对象引用格式与真实可读路径、多图库防串库、
//! 输入框聚焦时不劫持 `⇧⌘C`，以及一级右键菜单入口与快捷键声明。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use fullfold_core::ai_ref::{folder_reference, AiReadOnlySource, AiReadOnlyImageRef};
use fullfold_core::{
    Backend, CaptureArticle, CaptureKind, CapturePayload, CaptureSource, ExternalItemOrigin,
    Filter, Fullfold, Highlight, ItemSourceKind, Patch, Sort,
};
use tempfile::TempDir;

use super::*;
use crate::app::key_scope::{
    command_allowed_in, matched_command_in, KeyScope, ScopeInputs, TextEntryOwner,
};
use crate::keymap::{self, KeyMods};
use crate::ui::menu::{
    folder_menu_plan, item_menu_plan, tag_menu_plan, MenuEntry, SelectionSummary,
};

const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

fn import_image(backend: &Fullfold, tmp: &Path, name: &str) -> String {
    let file = tmp.join(name);
    let mut bytes = PNG.to_vec();
    bytes.extend_from_slice(name.as_bytes());
    fs::write(&file, bytes).unwrap();
    let report = backend
        .import(vec![fullfold_core::ImportSource::Paths(vec![file])], &mut |_| {})
        .expect("导入图片");
    report.imported_ids[0].clone()
}

fn summary_for(backend: &Fullfold, id: &str) -> fullfold_core::ItemSummary {
    let page = backend
        .query(&Filter::default(), Sort::AddedDesc, 0, 100)
        .unwrap();
    page.items.into_iter().find(|item| item.id == id).expect("条目摘要")
}

#[test]
fn exam2_all_objects_format_with_real_readable_paths() {
    let dir = TempDir::new().unwrap();
    let lib_root = dir.path().join("灵感图库");
    let backend = Fullfold::open(&lib_root).unwrap();
    let seed = dir.path().join("seed");
    fs::create_dir_all(&seed).unwrap();

    // 3 张图片。
    let mut refs = Vec::new();
    for ix in 1..=3 {
        let id = import_image(&backend, &seed, &format!("img-{ix}.png"));
        backend
            .patch(
                &id,
                &Patch {
                    title: Some(format!("图片{ix}")),
                    tags: Some(vec!["极简".into()]),
                    ..Default::default()
                },
            )
            .unwrap();
        let summary = summary_for(&backend, &id);
        refs.push(item_ref_from_summary(&summary, false));
    }
    let library = library_ref_with_default(&lib_root, Some(&lib_root));
    assert!(library.is_default);

    // 单图：真实可读文件路径与 CLI ID 线索。
    let single = format_item(&library, &refs[0]);
    assert!(single.starts_with("[Fullfold 图片] 图片1（#极简）\n路径: "));
    assert!(single.contains("ID: cap_"));
    let single_path = single.lines().find_map(|l| l.strip_prefix("路径: ")).unwrap();
    assert!(Path::new(single_path).is_file(), "单图路径必须真实可读：{single_path}");

    // 多选 3 张：紧凑列出每条路径与 ID。
    let multi = format_items(&library, &refs);
    assert_eq!(multi.matches("[Fullfold 图片]").count(), 3);
    for path in multi.lines().filter_map(|l| l.strip_prefix("路径: ")) {
        assert!(Path::new(path).is_file(), "多选路径必须真实可读：{path}");
    }

    // 带批注剪藏。
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://data.nlr.gov/report".into(),
            title: "变速箱可靠性试验".into(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: "# 变速箱可靠性试验\n\n第一段正文。\n".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let article_id = backend
        .save_capture(&payload, &mut |_| {})
        .unwrap()
        .items[0]
        .clone();
    backend
        .patch(
            &article_id,
            &Patch {
                highlights: Some(vec![
                    Highlight {
                        id: "hl_1".into(),
                        start: 0,
                        end: 4,
                        quote: "第一段正".into(),
                        color: "yellow".into(),
                        style: Default::default(),
                        note: "重点".into(),
                        created_at: 1,
                        prefix: String::new(),
                        suffix: String::new(),
                    },
                    Highlight {
                        id: "hl_2".into(),
                        start: 5,
                        end: 8,
                        quote: "第二段".into(),
                        color: "blue".into(),
                        style: Default::default(),
                        note: String::new(),
                        created_at: 2,
                        prefix: String::new(),
                        suffix: String::new(),
                    },
                ]),
                ..Default::default()
            },
        )
        .unwrap();
    let clip_summary = summary_for(&backend, &article_id);
    let clip_ref = format_item(&library, &item_ref_from_summary(&clip_summary, false));
    assert!(
        clip_ref.starts_with("[Fullfold 剪藏] 变速箱可靠性试验（含 2 条高亮批注 · data.nlr.gov）\n正文: "),
        "{clip_ref}"
    );
    let content_path = clip_ref.lines().find_map(|l| l.strip_prefix("正文: ")).unwrap();
    assert!(Path::new(content_path).is_file(), "剪藏正文路径必须真实可读：{content_path}");
    assert!(clip_ref.contains("读取全文与全部批注"));

    // 标签引用。
    let tag_ref = format_tag(&library, "极简", 3);
    assert_eq!(
        tag_ref,
        "[Fullfold 标签] #极简（3 项）\n查询: fullfold-cli list --tag 极简 --json"
    );

    // 外部只读图库（Quiet）：真实只读路径 + 来源说明，不含 CLI 写线索。
    let external_root = dir.path().join("quiet-repo");
    fs::create_dir_all(external_root.join("assets")).unwrap();
    let external_file = external_root.join("assets/readonly.png");
    fs::write(&external_file, PNG).unwrap();
    let mut external_summary = summary_for(&backend, &refs[0].id);
    external_summary.id = "ext:quiet:readonly".into();
    external_summary.title = "只读图".into();
    external_summary.origin = Some(ExternalItemOrigin {
        source: ItemSourceKind::Quiet,
        repo_id: "quiet-repo".into(),
        repo_name: "我的笔记".into(),
        source_id: "quiet-source".into(),
        root: external_root.clone(),
        rel: "assets/readonly.png".into(),
        folder: "assets".into(),
    });
    let readonly = read_only_ref_from_summary(&external_summary).expect("外部只读引用");
    let readonly_text = format_read_only(&readonly);
    assert!(readonly_text.contains("路径: "));
    assert!(readonly_text.contains(&external_file.display().to_string()));
    assert!(readonly_text.contains("只读"));
    assert!(readonly_text.contains("Quiet"));
    assert!(external_file.is_file());
    assert!(!readonly_text.contains("fullfold-cli"));
    // Apple 照片没有普通磁盘路径：保留资源 ID 与来源说明。
    let apple = crate::copy_for_ai::apple_readonly_ref(None, "IMG_0001.HEIC".into(), "UUID/L0/001".into());
    assert_eq!(apple.source, AiReadOnlySource::ApplePhotos);
    let apple_text = format_read_only(&apple);
    assert!(apple_text.contains("资源 ID: UUID/L0/001"));
    assert!(!apple_text.contains("fullfold-cli"));
    let _ = AiReadOnlyImageRef {
        source: AiReadOnlySource::Quiet,
        repo_name: None,
        name: String::new(),
        path: None,
        source_id: None,
    };
}

#[test]
fn exam2_non_default_library_appends_quoted_library_flag() {
    let default_root = PathBuf::from("/Users/alice/Documents/Fullfold");
    let project_root = PathBuf::from("/Users/alice/Pictures/项目 图库");
    assert!(library_is_default(&default_root, Some(&default_root), None));
    assert!(!library_is_default(&project_root, Some(&default_root), None));
    assert!(!library_is_default(
        &default_root,
        Some(&default_root),
        Some("/tmp/another-lib")
    ));
    let project = library_ref_with_default(&project_root, Some(&default_root));
    assert!(!project.is_default);
    let folder = folder_reference(&project, "fld_9", "参考", 4);
    assert!(
        folder.contains("查询: fullfold-cli --library \"/Users/alice/Pictures/项目 图库\" list --folder-id fld_9 --json"),
        "{folder}"
    );
    let default_ref = library_ref_with_default(&default_root, Some(&default_root));
    let default_folder = folder_reference(&default_ref, "fld_9", "参考", 4);
    assert!(default_folder.contains("查询: fullfold-cli list --folder-id fld_9 --json"));
    assert!(!default_folder.contains("--library"));
}

fn chord_mods(mac: bool) -> KeyMods {
    KeyMods {
        control: !mac,
        platform: mac,
        alt: false,
        shift: true,
    }
}

#[test]
fn exam2_text_inputs_do_not_hijack_copy_ai_shortcut() {
    let spec = keymap::find_command("item.copy_ai").expect("item.copy_ai 命令已声明");
    assert_eq!(spec.default_chord, "mod+shift+c");
    let overrides = BTreeMap::new();
    for mac in [true, false] {
        for key in ["c", "C"] {
            // 图库 / 阅读器 / 预览 / 只读外部图库均可触发。
            for scope in [
                KeyScope::Library,
                KeyScope::Reader,
                KeyScope::Preview,
                KeyScope::ReadOnlyGallery(crate::app::key_scope::ReadOnlySource::Quiet),
            ] {
                assert!(command_allowed_in(scope, spec), "{scope:?}");
                assert_eq!(
                    matched_command_in(scope, key, chord_mods(mac), mac, &overrides).map(|s| s.id),
                    Some("item.copy_ai"),
                    "scope={scope:?} mac={mac} key={key}"
                );
            }
            // 搜索框 / 重命名框 / 详情编辑 / 分支输入 / 阅读器输入：绝不劫持。
            for inputs in [
                ScopeInputs { search_focused: true, ..Default::default() },
                ScopeInputs { inline_folder: true, ..Default::default() },
                ScopeInputs { inspector_editing: true, ..Default::default() },
                ScopeInputs { filter_hex_focused: true, ..Default::default() },
                ScopeInputs { reader_tag_input: true, clip_reader_open: true, ..Default::default() },
                ScopeInputs { reader_note_edit: true, clip_reader_open: true, ..Default::default() },
                ScopeInputs { dialog_open: true, dialog_input: true, ..Default::default() },
            ] {
                let scope = inputs.resolve();
                assert!(
                    matches!(scope, KeyScope::TextEntry(_)),
                    "应解析为文本输入作用域：{scope:?}"
                );
                assert!(!command_allowed_in(scope, spec), "scope={scope:?}");
                assert!(
                    matched_command_in(scope, key, chord_mods(mac), mac, &overrides).is_none(),
                    "输入框聚焦时不得匹配 ⇧⌘C：scope={scope:?}"
                );
            }
            // 顶层菜单与设置模态同样不穿透。
            for scope in [
                KeyScope::Overlay(crate::app::key_scope::OverlayKind::Menu),
                KeyScope::Blocked(crate::app::key_scope::BlockKind::Settings),
            ] {
                assert!(matched_command_in(scope, key, chord_mods(mac), mac, &overrides).is_none());
            }
        }
    }
    // 文案与原型一致：macOS ⇧⌘C（keymap 顺序为 ⇧⌘C），Windows Ctrl+Shift+C。
    let label = keymap::command_combo_label("item.copy_ai");
    if crate::platform::caps::caps().is_macos {
        assert_eq!(label, "⇧⌘C");
    } else {
        assert_eq!(label, "Ctrl+Shift+C");
    }
    let _ = TextEntryOwner::TopSearch;
}

#[test]
fn menu_entry_copy_ai_is_first_level_everywhere() {
    let single = item_menu_plan(
        &SelectionSummary { total: 1, images: 1, articles: 0, videos: 0 },
        Some(fullfold_core::ItemKind::Image),
        None,
        false,
        false,
        true,
        false,
    );
    let flat: Vec<&MenuEntry> = single.iter().flatten().collect();
    assert!(flat.contains(&&MenuEntry::CopyAi), "单图一级菜单必须有复制给 Agent");
    assert!(
        flat.contains(&&MenuEntry::Copy("复制图片".into())),
        "单图一级菜单必须有复制图片：{flat:?}"
    );
    assert!(flat.contains(&&MenuEntry::CopyFilePath), "单图一级菜单必须有复制文件路径");
    // 复制类动作在同一一级块内，不藏在二级子菜单。
    let copy_block = single
        .iter()
        .find(|block| block.contains(&MenuEntry::CopyAi))
        .unwrap();
    assert!(copy_block.contains(&MenuEntry::CopyFilePath));

    let multi = item_menu_plan(
        &SelectionSummary { total: 3, images: 3, articles: 0, videos: 0 },
        Some(fullfold_core::ItemKind::Image),
        None,
        false,
        false,
        true,
        false,
    );
    let multi_flat: Vec<&MenuEntry> = multi.iter().flatten().collect();
    assert!(multi_flat.contains(&&MenuEntry::CopyAi));
    assert!(multi_flat.contains(&&MenuEntry::CopyFilePath));

    assert!(folder_menu_plan(false)[0].contains(&MenuEntry::CopyAi));
    assert!(folder_menu_plan(true)[0].contains(&MenuEntry::CopyAi));
    assert!(tag_menu_plan()[0].contains(&MenuEntry::CopyAi));
}


#[test]
fn copy_agent_rename_and_new_buttons_reuse_existing_actions_and_toast() {
    // 快捷键与展示文案统一为 Agent，和弦不变。
    let spec = keymap::find_command("item.copy_ai").expect("item.copy_ai 命令已声明");
    assert_eq!(spec.default_chord, "mod+shift+c");
    assert_eq!(spec.label, "复制给 Agent 引用");
    assert_eq!(
        crate::i18n::translate_for(crate::i18n::Lang::En, "复制给 Agent"),
        "Copy for Agent"
    );
    assert_eq!(
        crate::i18n::translate_for(crate::i18n::Lang::En, "复制给 Agent 引用"),
        "Copy reference for Agent"
    );
    assert_eq!(
        crate::i18n::translate_for(crate::i18n::Lang::En, "更改图标…"),
        "Change Icon…"
    );
    assert_eq!(
        crate::i18n::translate_for(crate::i18n::Lang::En, "更改图标"),
        "Change Icon"
    );

    // 既有 Toast 文案同步为 Agent，新按钮复用同一动作与 Toast。
    let summary = CopyAiSummary {
        images: 1,
        ..Default::default()
    };
    let toast = crate::AppView::copy_ai_notice_for_internal(summary, None);
    assert_eq!(toast, "已复制 1 项图片引用给 Agent");

    // a) 详情沉浸顶栏：「…」左侧 Sparkles 圆钮，同 detail_circle_button 规格，tooltip + 原动作。
    let detail = include_str!("../../src/ui/detail_view.rs");
    assert!(detail.contains("detail:copy-agent"));
    assert!(detail.contains("IconName::Sparkles"));
    assert!(detail.contains("command_combo_label(\"item.copy_ai\")"));
    assert!(detail.contains("this.copy_ai_detail_preview(cx)"));
    assert!(detail.contains("with_icon_tip("));
    assert!(detail.contains("floating_controls.child(ai_btn).child(more_btn)"));

    // b) 空格快看右上角：关闭钮左侧同款 Sparkles 圆钮（间距 8）。
    let quicklook = include_str!("../../src/ui/overlay/quicklook_image.rs");
    assert!(quicklook.contains("ql:copy-agent"));
    assert!(quicklook.contains("IconName::Sparkles"));
    assert!(quicklook.contains("QUICKLOOK_IMAGE_AGENT_GAP"));
    assert!(quicklook.contains("this.copy_ai_detail_preview(cx)"));
    assert!(quicklook.contains("with_icon_tip("));
    let overlay_mod = include_str!("../../src/ui/overlay/mod.rs");
    assert!(overlay_mod.contains("pub(crate) const QUICKLOOK_IMAGE_AGENT_GAP: f32 = 8.0;"));

    // c) 右侧信息栏：复制/导出排下方独占第二行全宽按钮（单选 + 多选）。
    let image_panel = include_str!("../../src/ui/inspector/image_panel.rs");
    assert!(image_panel.contains("insp:act:copy-agent"));
    assert!(image_panel.contains("multi:copy-agent"));
    assert!(image_panel.contains("this.copy_ai_selection(&[id_agent.clone()], cx)"));
    assert!(image_panel.contains("this.copy_ai_selection(&ids_agent, cx)"));
    assert!(image_panel.contains(".child(row)\n            .child(agent_btn)"));
    assert!(image_panel.contains("wrap = wrap.child(agent_btn);"));
    assert!(image_panel.contains("crate::i18n::t(\"复制给 Agent\")"));

    // d) 各处菜单文案保留快捷键显示（读取同一 item.copy_ai 命令）。
    for src in [
        include_str!("../../src/ui/overlay/menu.rs"),
        include_str!("../../src/ui/overlay/menu_items.rs"),
        include_str!("../../src/ui/overlay/menu_folder.rs"),
        include_str!("../../src/ui/overlay/menu_more.rs"),
        include_str!("../../src/ui/content/reader_more.rs"),
    ] {
        assert!(!src.contains(concat!("复制给 ", "AI")));
        assert!(src.contains("复制给 Agent"));
        assert!(src.contains("command_combo_label(\"item.copy_ai\")") || src.contains("\"item.copy_ai\""));
    }
}

#[test]
fn quarantined_article_copy_for_agent_hides_raw_content_path_and_prompts_recapture() {
    let dir = TempDir::new().unwrap();
    let lib_root = dir.path().join("隔离图库");
    let backend = Fullfold::open(&lib_root).unwrap();
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745".into(),
            title: "隔离旧剪藏".into(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: "# 隔离旧剪藏\n\nSECRET_COPY_FOR_AI\n".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let article_id = backend
        .save_capture(&payload, &mut |_| {})
        .unwrap()
        .items[0]
        .clone();
    let item = backend.item(&article_id).unwrap();
    let library = library_ref_with_default(&lib_root, Some(&lib_root));
    let quarantined = item_ref_from_detail(
        &item,
        false,
        Some(fullfold_core::QuarantineReason::OpaqueEncoding),
    );
    let text = format_item(&library, &quarantined);
    assert!(text.contains("隔离旧剪藏"), "{text}");
    assert!(text.contains(&article_id), "{text}");
    assert!(text.contains("已隔离"), "{text}");
    assert!(text.contains("opaque_encoding"), "{text}");
    assert!(text.contains("旧剪藏含无法安全解析内容已隔离，请重新剪藏该页面，原件保留未改"), "{text}");
    assert!(!text.contains("content.md"), "隔离引用不得给出原始正文路径：{text}");
    assert!(!text.contains("正文: "), "{text}");
    assert!(!text.contains("fullfold-cli read"), "隔离引用不得引导直接读 raw：{text}");
    assert!(!text.contains("SECRET_COPY_FOR_AI"), "{text}");

    // 同一详情条目未隔离时仍保留安全文章引用格式。
    let safe_text = format_item(&library, &item_ref_from_detail(&item, false, None));
    assert!(safe_text.contains("正文: "), "{safe_text}");
    assert!(safe_text.contains("content.md"), "{safe_text}");
    assert!(safe_text.contains("读取全文与全部批注"), "{safe_text}");

    // App 复制动作确实把隔离原因传入引用，并给详情/选区两条入口都加隔离字段。
    let actions = include_str!("../../src/app/copy_for_ai_actions.rs");
    assert!(actions.contains("clip.item") && actions.contains(".map(|item| (item, clip.quarantine))"));
    assert!(actions.contains("let item_ref = item_ref_from_detail(&item, false, quarantine);"));
    assert!(actions.contains("item_ref.quarantine = self.copy_ai_quarantine_reason(&item.id, item.kind);"));
}
