//! ⌘J 全局快捷跳转回归：三道黑盒考卷（拼音直达 / 跨模式真实落地零副作用 / 最近去过）+
//! 全作用域目录数据源、快捷键作用域、多音字、换库隔离与 500 文件夹 + 500 标签性能红线。

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use fullfold_core::{
    Backend, CaptureArticle, CaptureImage, CaptureKind, CapturePayload, CaptureSource, Filter,
    Fullfold, ScopeFilter, Sort,
};

use crate::api::Folder;
use crate::app::key_scope::{KeyScope, ReadOnlySource, TextEntryOwner};
use crate::app::quick_jump::{
    build_quick_jump_catalog, quick_jump_library_key_for, quick_jump_shortcut_action,
};
use crate::keymap::{self, Chord, KeyMods};
use crate::state::navigation::{Conditions, NavSel};
use crate::state::quick_jump::{
    JumpCatalog, JumpDestinations, JumpKind, JumpRepo, JumpSectionKind, JumpTarget,
    JumpWorkspaceState, QuickJumpController, QuickJumpDestinationState, QuickJumpRecents,
    ScopeFolder, ScopeTag, collect_jump_destinations,
};
use crate::AppSpace;

fn folder(id: &str, name: &str, parent: Option<&str>) -> Folder {
    Folder {
        id: id.to_string(),
        name: name.to_string(),
        parent: parent.map(str::to_string),
        color: None,
        icon: None,
        item_count: 0,
    }
}

fn scoped_folder(space: AppSpace, folder: Folder) -> ScopeFolder {
    ScopeFolder { space, folder }
}

fn scoped_tag(space: AppSpace, name: &str) -> ScopeTag {
    ScopeTag {
        space,
        name: name.to_string(),
    }
}

fn destinations(folders: Vec<ScopeFolder>, tags: Vec<ScopeTag>) -> JumpDestinations {
    JumpDestinations { folders, tags }
}

fn folder_target(id: &str, space: AppSpace) -> JumpTarget {
    JumpTarget::Folder {
        id: id.to_string(),
        space,
    }
}

fn tag_target(name: &str, space: AppSpace) -> JumpTarget {
    JumpTarget::Tag {
        name: name.to_string(),
        space,
    }
}

fn exam1_destinations() -> JumpDestinations {
    destinations(
        vec![
            scoped_folder(AppSpace::Gallery, folder("fld_paper", "论文", None)),
            scoped_folder(
                AppSpace::Gallery,
                folder("fld_paper_child", "科研绘图参照", Some("fld_paper")),
            ),
            scoped_folder(AppSpace::Gallery, folder("fld_misc", "素材", None)),
        ],
        vec![
            scoped_tag(AppSpace::Gallery, "架构设计"),
            scoped_tag(AppSpace::Gallery, "灵感"),
        ],
    )
}

fn build_catalog(destinations: &JumpDestinations, repos: &[JumpRepo]) -> JumpCatalog {
    build_quick_jump_catalog(destinations, repos)
}

fn target_view(
    catalog: &JumpCatalog,
    query: &str,
    recent_keys: Vec<String>,
) -> QuickJumpController {
    let mut controller = QuickJumpController::new(catalog.clone(), recent_keys);
    controller.set_query(query);
    controller
}

fn select_in(catalog: &JumpCatalog, query: &str, wanted: &JumpTarget) -> JumpTarget {
    let mut controller = QuickJumpController::new(catalog.clone(), Vec::new());
    controller.set_query(query);
    let index = controller
        .view()
        .rows
        .iter()
        .position(|row| &row.target == wanted)
        .unwrap_or_else(|| {
            panic!(
                "查询 {query} 未找到目标 {wanted:?}: {:?}",
                controller
                    .view()
                    .rows
                    .iter()
                    .map(|row| (&row.label, &row.target))
                    .collect::<Vec<_>>()
            )
        });
    controller.move_selection(index as i32);
    assert_eq!(controller.selected_target(), Some(wanted));
    controller.confirm().expect("回车确认必须拿到选中目的地")
}

fn png_data_uri(seed: u8) -> String {
    use image::codecs::png::PngEncoder;
    use image::{ExtendedColorType, ImageEncoder};
    let pixels = [seed, 120, 200, 255].repeat(64);
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(&pixels, 8, 8, ExtendedColorType::Rgba8)
        .unwrap();
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        let b2 = *chunk.get(2).unwrap_or(&0);
        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(b2 & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    format!("data:image/png;base64,{out}")
}

type FolderSnapshot = Vec<(String, String, Option<String>, Option<String>, usize)>;

fn scope_folder_snapshot(backend: &Fullfold, scope: ScopeFilter) -> FolderSnapshot {
    backend
        .folders_for(Some(scope))
        .unwrap()
        .into_iter()
        .map(|f| (f.id, f.name, f.parent, f.color, f.item_count))
        .collect()
}

// ---------- 考卷 1：中文拼音全拼与首字母精准匹配 ----------

#[test]
fn exam1_pinyin_full_and_initials_reach_expected_targets() {
    let dests = exam1_destinations();
    let repo = JumpRepo {
        id: "repo_obsidian".to_string(),
        label: "Obsidian 仓库".to_string(),
        aliases: vec!["Obsidian".to_string()],
    };
    let repos = vec![repo.clone()];
    let catalog = build_catalog(&dests, &repos);
    let paper = folder_target("fld_paper", AppSpace::Gallery);
    let child = folder_target("fld_paper_child", AppSpace::Gallery);
    let tag = tag_target("架构设计", AppSpace::Gallery);
    let repo_target = JumpTarget::Repo("repo_obsidian".to_string());
    let inbox = JumpTarget::Inbox;

    // 目的地列表绝不混入单张图片 / 单篇剪藏。
    assert!(
        catalog
            .entries()
            .iter()
            .all(|entry| matches!(
                entry.kind,
                JumpKind::View | JumpKind::Folder | JumpKind::Tag | JumpKind::Repo | JumpKind::Space
            )),
        "⌘J 只能包含目的地类型"
    );

    // lw：命中「论文」与其子文件夹路径「论文 / 科研绘图参照」，论文排首位、子文件夹在前列。
    let lw = target_view(&catalog, "lw", Vec::new());
    let rows = &lw.view().rows;
    let paper_ix = rows.iter().position(|row| row.target == paper);
    let child_ix = rows.iter().position(|row| row.target == child);
    assert!(
        paper_ix.is_some_and(|ix| ix < 2),
        "lw 应命中论文且位于前列: {:?}",
        rows.iter().map(|r| (&r.label, &r.target)).collect::<Vec<_>>()
    );
    assert!(paper_ix == Some(0), "lw 时论文应排首位");
    assert!(
        child_ix.is_some_and(|ix| ix < 3),
        "lw 应命中论文 / 科研绘图参照且位于前列: {:?}",
        rows.iter().map(|r| (&r.label, &r.target)).collect::<Vec<_>>()
    );
    assert_eq!(rows[child_ix.unwrap()].label, "论文 / 科研绘图参照");

    // kyht / 全拼：直达子文件夹。
    let kyht = target_view(&catalog, "kyht", Vec::new());
    assert_eq!(kyht.view().rows.first().map(|r| &r.target), Some(&child));
    let keyan = target_view(&catalog, "keyanhuitu", Vec::new());
    assert_eq!(keyan.view().rows.first().map(|r| &r.target), Some(&child));
    // lw 的多层路径可按斜杠/空格拆分多词匹配。
    let multi = target_view(&catalog, "lw / kyht", Vec::new());
    assert_eq!(multi.view().rows.first().map(|r| &r.target), Some(&child));
    let literal_multi = target_view(&catalog, "论文 / 科研绘图参照", Vec::new());
    assert_eq!(
        literal_multi.view().rows.first().map(|r| &r.target),
        Some(&child)
    );

    // jgsj / 全拼 / 中文原文：直达标签。
    for query in ["jgsj", "jiagousheji", "架构设计", "JG SJ"] {
        let hit = target_view(&catalog, query, Vec::new());
        assert_eq!(
            hit.view().rows.first().map(|r| &r.target),
            Some(&tag),
            "查询 {query} 应命中架构设计标签"
        );
    }

    // ob / obsidian：直达外部仓库。
    for query in ["ob", "obsidian", "Obsidian 仓库", "OB"] {
        let hit = target_view(&catalog, query, Vec::new());
        assert_eq!(
            hit.view().rows.first().map(|r| &r.target),
            Some(&repo_target),
            "查询 {query} 应命中 Obsidian 仓库"
        );
    }

    // 全拼：lunwen 命中论文。
    let lunwen = target_view(&catalog, "lunwen", Vec::new());
    assert_eq!(lunwen.view().rows.first().map(|r| &r.target), Some(&paper));

    // sx：收件箱（首字母 sjx 的常用简写 sx 走首字母子序列匹配）。
    let sx = target_view(&catalog, "sx", Vec::new());
    assert_eq!(
        sx.view().rows.first().map(|r| &r.target),
        Some(&inbox),
        "sx 应命中收件箱: {:?}",
        sx.view()
            .rows
            .iter()
            .map(|r| (&r.label, &r.target))
            .collect::<Vec<_>>()
    );
    let sjx = target_view(&catalog, "sjx", Vec::new());
    assert_eq!(sjx.view().rows.first().map(|r| &r.target), Some(&inbox));

    // 图像 / 剪藏模式切换同样可被拼音首字母直达。
    let image_mode = target_view(&catalog, "txms", Vec::new());
    assert_eq!(
        image_mode.view().rows.first().map(|r| &r.target),
        Some(&JumpTarget::Space(AppSpace::Gallery))
    );
    let clip_mode = target_view(&catalog, "jzms", Vec::new());
    assert_eq!(
        clip_mode.view().rows.first().map(|r| &r.target),
        Some(&JumpTarget::Space(AppSpace::Clips))
    );

    // 空输入默认列表：无最近时顶部是常用核心视图（收件箱/全部/归档）与外部仓库，不混入模式切换。
    let empty = QuickJumpController::new(catalog.clone(), Vec::new());
    let view = empty.view();
    assert!(view
        .sections
        .iter()
        .all(|s| s.kind != JumpSectionKind::Recent));
    let core: Vec<JumpTarget> = view
        .sections
        .iter()
        .filter(|s| s.kind == JumpSectionKind::Core)
        .flat_map(|s| s.rows.iter().map(|r| r.target.clone()))
        .collect();
    assert_eq!(
        core,
        vec![
            JumpTarget::Inbox,
            JumpTarget::All,
            JumpTarget::Archived,
        ]
    );
    let repos_rows: Vec<JumpTarget> = view
        .sections
        .iter()
        .filter(|s| s.kind == JumpSectionKind::Repos)
        .flat_map(|s| s.rows.iter().map(|r| r.target.clone()))
        .collect();
    assert_eq!(repos_rows, vec![repo_target]);
    assert!(
        !view
            .rows
            .iter()
            .any(|row| matches!(row.target, JumpTarget::Space(_))),
        "模式切换可检索但不占空输入默认列表"
    );
}

#[test]
fn name_changes_and_repo_mounts_sync_on_next_open() {
    let mut dests = destinations(
        vec![
            scoped_folder(AppSpace::Gallery, folder("fld_old", "旧名字", None)),
            scoped_folder(
                AppSpace::Gallery,
                folder("fld_child", "子目录", Some("fld_old")),
            ),
        ],
        vec![scoped_tag(AppSpace::Gallery, "旧标签")],
    );
    let mut repos = vec![JumpRepo {
        id: "repo_qi".to_string(),
        label: "Quiet 仓库".to_string(),
        aliases: vec!["Quiet".to_string()],
    }];
    let paper_id = "fld_old";
    let mut recents = QuickJumpRecents::default();
    recents.record(
        "lib",
        &JumpTarget::Repo("repo_qi".to_string()).record_key(),
    );
    recents.record("lib", &folder_target(paper_id, AppSpace::Gallery).record_key());

    // 重命名文件夹/标签：按 id 记录的最近去过仍命中，并显示新名称。
    dests.folders[0].folder.name = "新名称".to_string();
    dests.tags[0].name = "新标签".to_string();
    let renamed = build_catalog(&dests, &repos);
    let recent_recent = QuickJumpController::new(renamed.clone(), recents.keys("lib").to_vec());
    let recent_rows = &recent_recent.view().sections[0].rows;
    assert_eq!(
        recent_rows[0].target,
        folder_target(paper_id, AppSpace::Gallery),
        "文件夹 id 稳定，重命名后最近去过仍有效"
    );
    assert_eq!(recent_rows[0].label, "新名称");
    let hit = target_view(&renamed, "xmc", Vec::new());
    assert_eq!(
        hit.view().rows.first().map(|r| &r.target),
        Some(&folder_target(paper_id, AppSpace::Gallery))
    );
    let old = target_view(&renamed, "旧名字", Vec::new());
    assert!(old
        .view()
        .rows
        .iter()
        .all(|r| r.target != folder_target(paper_id, AppSpace::Gallery)));
    let tag_hit = target_view(&renamed, "xbq", Vec::new());
    assert_eq!(
        tag_hit.view().rows.first().map(|r| &r.target),
        Some(&tag_target("新标签", AppSpace::Gallery))
    );

    // 卸载外部仓库：目录同步移除，最近去过自动裁剪且不 panic。
    repos.clear();
    let unmounted = build_catalog(&dests, &repos);
    assert!(recents.prune("lib", |key| unmounted.contains_key(key)));
    let visible = QuickJumpController::new(unmounted, recents.keys("lib").to_vec());
    assert!(visible
        .view()
        .rows
        .iter()
        .all(|row| row.target != JumpTarget::Repo("repo_qi".to_string())));
    assert_eq!(
        visible.view().sections[0].rows[0].target,
        folder_target(paper_id, AppSpace::Gallery)
    );
}

// ---------- 考卷 2：真实作用域后端 → 真实落地状态机 → 零写副作用 ----------

#[test]
fn exam2_cmd_j_cross_space_jump_uses_real_backend_scopes_and_never_writes() {
    let tmp = tempfile::tempdir().expect("临时目录");
    let backend = Fullfold::open(tmp.path().join("lib")).expect("打开临时图库");
    let paper = backend
        .create_folder_in("论文", None, ScopeFilter::Gallery)
        .unwrap();
    let child = backend
        .create_folder_in("科研绘图参照", Some(&paper.id), ScopeFilter::Gallery)
        .unwrap();
    let clip_folder = backend
        .create_folder_in("剪藏归档", None, ScopeFilter::Clips)
        .unwrap();
    backend
        .create_tag("架构设计", ScopeFilter::Gallery)
        .unwrap();
    backend
        .create_tag("剪藏标签", ScopeFilter::Clips)
        .unwrap();

    let image_payload = CapturePayload {
        kind: CaptureKind::Images,
        source: CaptureSource {
            url: "https://example.com/scene".into(),
            title: "科研图像".into(),
            site: "example.com".into(),
            ..Default::default()
        },
        images: vec![CaptureImage {
            url: "https://example.com/scene.png".into(),
            alt: "科研图像".into(),
            data_base64: Some(png_data_uri(7)),
            role: "cover".into(),
            ..Default::default()
        }],
        tags: vec!["架构设计".into()],
        folders: vec![child.id.clone()],
        ..Default::default()
    };
    let image_report = backend.save_capture(&image_payload, &mut |_| {}).unwrap();
    assert_eq!(image_report.accepted, 1);
    let image_id = image_report.items[0].clone();

    let clip_payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/clip".into(),
            title: "剪藏条目".into(),
            site: "example.com".into(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: "# 剪藏条目\n\n正文。".into(),
            html: "<p>正文。</p>".into(),
            ..Default::default()
        }),
        tags: vec!["剪藏标签".into()],
        folders: vec![clip_folder.id.clone()],
        ..Default::default()
    };
    let clip_report = backend.save_capture(&clip_payload, &mut |_| {}).unwrap();
    assert_eq!(clip_report.accepted, 1);
    let clip_id = clip_report.items[0].clone();

    let before_clip = backend.item(&clip_id).unwrap();
    assert_eq!(before_clip.folders, vec![clip_folder.id.clone()]);
    assert_eq!(before_clip.tags, vec!["剪藏标签".to_string()]);
    let before_image = backend.item(&image_id).unwrap();
    assert_eq!(before_image.folders, vec![child.id.clone()]);
    assert_eq!(before_image.tags, vec!["架构设计".to_string()]);
    let before_gallery_folders = scope_folder_snapshot(&backend, ScopeFilter::Gallery);
    let before_clips_folders = scope_folder_snapshot(&backend, ScopeFilter::Clips);

    // 与后台任务使用同一生产收集函数：一次覆盖 Gallery + Clips 两个作用域。
    let dests = collect_jump_destinations(&backend).expect("收集全作用域目录");
    assert!(dests
        .folders
        .iter()
        .any(|entry| entry.space == AppSpace::Gallery && entry.folder.id == child.id));
    assert!(dests
        .folders
        .iter()
        .any(|entry| entry.space == AppSpace::Clips && entry.folder.id == clip_folder.id));
    assert!(dests
        .folders
        .iter()
        .all(|entry| !(entry.space == AppSpace::Gallery && entry.folder.id == clip_folder.id)));
    assert!(dests
        .folders
        .iter()
        .all(|entry| !(entry.space == AppSpace::Clips && entry.folder.id == child.id)));
    assert!(dests
        .tags
        .iter()
        .any(|tag| tag.space == AppSpace::Gallery && tag.name == "架构设计"));
    assert!(dests
        .tags
        .iter()
        .any(|tag| tag.space == AppSpace::Clips && tag.name == "剪藏标签"));
    assert!(dests
        .tags
        .iter()
        .all(|tag| !(tag.space == AppSpace::Clips && tag.name == "架构设计")));

    // 最近去过按库稳定 id 记录。
    let info = backend.info();
    assert!(!info.id.trim().is_empty());
    assert_eq!(quick_jump_library_key_for(&info), info.id);

    // ⌘J（Windows Ctrl+J）是真实注册的全局快捷键；macOS 用 ⌘、Win/Linux 用 Ctrl。
    let spec = keymap::find_command("quick_jump.open").expect("缺少 quick_jump.open 命令");
    assert_eq!(spec.default_chord, "mod+j");
    let ctrl = KeyMods {
        control: true,
        ..Default::default()
    };
    let platform = KeyMods {
        platform: true,
        ..Default::default()
    };
    let empty = BTreeMap::new();
    assert!(keymap::command_matches_with(
        "quick_jump.open",
        "j",
        ctrl,
        false,
        &empty
    ));
    assert!(keymap::command_matches_with(
        "quick_jump.open",
        "j",
        platform,
        true,
        &empty
    ));

    let repo = JumpRepo {
        id: "repo_obsidian".to_string(),
        label: "Obsidian 仓库".to_string(),
        aliases: vec!["Obsidian".to_string()],
    };
    let catalog = build_catalog(&dests, std::slice::from_ref(&repo));

    // 剪藏空间选中剪藏条目（带文件夹与标签条件），⌘J 输入 lw 选「论文 / 科研绘图参照」回车。
    let mut conds = Conditions::default();
    conds.tags.push("剪藏标签".to_string());
    let mut workspace = JumpWorkspaceState::new(AppSpace::Clips, NavSel::Inbox, conds);
    let image_folder = select_in(&catalog, "lw", &folder_target(&child.id, AppSpace::Gallery));
    assert_eq!(
        image_folder,
        JumpTarget::Folder {
            id: child.id.clone(),
            space: AppSpace::Gallery
        }
    );
    assert!(workspace.apply(&image_folder).is_some());
    assert_eq!(
        workspace.space,
        AppSpace::Gallery,
        "跨模式跳转必须切到图像空间"
    );
    assert_eq!(workspace.nav, NavSel::Folder(child.id.clone()));
    assert!(workspace.conds.is_empty(), "跨空间跳转后筛选条件保持干净");
    let gallery_folders = backend.folders_for(Some(ScopeFilter::Gallery)).unwrap();
    assert!(gallery_folders.iter().any(|f| f.id == child.id));
    let page = backend
        .query(
            &Filter {
                folders: vec![child.id.clone()],
                scope: Some(ScopeFilter::Gallery),
                ..Default::default()
            },
            Sort::AddedDesc,
            0,
            10,
        )
        .unwrap();
    assert_eq!(page.items.len(), 1, "落地后的目标文件夹查询不得为空");
    assert_eq!(page.items[0].id, image_id);

    // 反向用例：图像空间选 Clips 文件夹跳转能切到剪藏空间并激活对应文件夹。
    let clips_folder = select_in(
        &catalog,
        "剪藏归档",
        &folder_target(&clip_folder.id, AppSpace::Clips),
    );
    assert!(workspace.apply(&clips_folder).is_some());
    assert_eq!(workspace.space, AppSpace::Clips);
    assert_eq!(workspace.nav, NavSel::Folder(clip_folder.id.clone()));
    assert!(workspace.conds.is_empty());
    let page = backend
        .query(
            &Filter {
                folders: vec![clip_folder.id.clone()],
                scope: Some(ScopeFilter::Clips),
                ..Default::default()
            },
            Sort::AddedDesc,
            0,
            10,
        )
        .unwrap();
    assert_eq!(page.items.len(), 1, "剪藏文件夹落地后查询不得为空");
    assert_eq!(page.items[0].id, clip_id);

    // 标签按自身所属空间落地：剪藏标签 → Clips，图像标签 → Gallery。
    let clip_tag = select_in(
        &catalog,
        "剪藏标签",
        &tag_target("剪藏标签", AppSpace::Clips),
    );
    assert!(workspace.apply(&clip_tag).is_some());
    assert_eq!(workspace.space, AppSpace::Clips);
    assert_eq!(workspace.nav, NavSel::All);
    assert_eq!(workspace.conds.tags, vec!["剪藏标签".to_string()]);
    let gallery_tag = select_in(
        &catalog,
        "架构设计",
        &tag_target("架构设计", AppSpace::Gallery),
    );
    assert!(workspace.apply(&gallery_tag).is_some());
    assert_eq!(workspace.space, AppSpace::Gallery);
    assert_eq!(workspace.nav, NavSel::All);
    assert_eq!(workspace.conds.tags, vec!["架构设计".to_string()]);

    // 同一空间核心视图保留条件；模式切换清空旧筛选；外部仓库固定落图像空间。
    let inbox = JumpTarget::Inbox;
    assert!(workspace.apply(&inbox).is_some());
    assert_eq!(workspace.space, AppSpace::Gallery);
    assert_eq!(workspace.nav, NavSel::Inbox);
    assert_eq!(workspace.conds.tags, vec!["架构设计".to_string()]);
    let switch = JumpTarget::Space(AppSpace::Clips);
    assert!(workspace.apply(&switch).is_some());
    assert_eq!(workspace.space, AppSpace::Clips);
    assert_eq!(workspace.nav, NavSel::All);
    assert!(workspace.conds.is_empty());
    let repo_target = select_in(&catalog, "ob", &JumpTarget::Repo("repo_obsidian".into()));
    assert!(workspace.apply(&repo_target).is_some());
    assert_eq!(workspace.space, AppSpace::Gallery);
    assert_eq!(
        workspace.nav,
        NavSel::QuietRepo("repo_obsidian".to_string())
    );
    assert!(workspace.conds.is_empty());

    // 零写副作用：真实后端里的剪藏条目与图像条目的文件夹/标签与目录完全未变。
    let after_clip = backend.item(&clip_id).unwrap();
    assert_eq!(after_clip.folders, before_clip.folders);
    assert_eq!(after_clip.tags, before_clip.tags);
    assert_eq!(after_clip.folders, vec![clip_folder.id.clone()]);
    assert_eq!(after_clip.tags, vec!["剪藏标签".to_string()]);
    let after_image = backend.item(&image_id).unwrap();
    assert_eq!(after_image.folders, before_image.folders);
    assert_eq!(after_image.tags, before_image.tags);
    assert_eq!(
        scope_folder_snapshot(&backend, ScopeFilter::Gallery),
        before_gallery_folders
    );
    assert_eq!(
        scope_folder_snapshot(&backend, ScopeFilter::Clips),
        before_clips_folders
    );
}

#[test]
fn recents_prune_keeps_other_scope_and_deleted_targets_are_scoped() {
    use AppSpace::{Clips, Gallery};
    let mut dests = destinations(
        vec![
            scoped_folder(Gallery, folder("fld_g", "图像资料", None)),
            scoped_folder(Clips, folder("fld_c", "剪藏资料", None)),
        ],
        vec![
            scoped_tag(Gallery, "架构设计"),
            scoped_tag(Clips, "剪藏标签"),
        ],
    );
    let catalog = build_catalog(&dests, &[]);
    let library = "lib_stable_id";
    let mut recents = QuickJumpRecents::default();
    for target in [
        folder_target("fld_g", Gallery),
        folder_target("fld_c", Clips),
        tag_target("架构设计", Gallery),
        tag_target("剪藏标签", Clips),
    ] {
        assert!(recents.record(library, &target.record_key()));
    }
    // 在任一空间打开都用同一份全作用域目录裁剪，不误删另一空间的合法目标。
    assert!(!recents.prune(library, |key| catalog.contains_key(key)));
    assert_eq!(recents.keys(library).len(), 4);
    let controller = QuickJumpController::new(catalog.clone(), recents.keys(library).to_vec());
    let recent_targets: Vec<JumpTarget> = controller
        .view()
        .sections
        .iter()
        .filter(|section| section.kind == JumpSectionKind::Recent)
        .flat_map(|section| section.rows.iter().map(|row| row.target.clone()))
        .collect();
    assert_eq!(
        recent_targets,
        vec![
            tag_target("剪藏标签", Clips),
            tag_target("架构设计", Gallery),
            folder_target("fld_c", Clips),
            folder_target("fld_g", Gallery),
        ]
    );

    // 只删除剪藏文件夹：仅裁剪它自己的最近去过，图像文件夹与两个标签仍保留。
    dests.folders.retain(|entry| entry.folder.id != "fld_c");
    let after = build_catalog(&dests, &[]);
    assert!(recents.prune(library, |key| after.contains_key(key)));
    assert_eq!(
        recents.keys(library),
        &[
            tag_target("剪藏标签", Clips).record_key(),
            tag_target("架构设计", Gallery).record_key(),
            folder_target("fld_g", Gallery).record_key(),
        ]
    );
    // 另一个图库的键不串台、不被当前库裁剪触碰。
    recents.record("lib_other", &folder_target("fld_c", Clips).record_key());
    assert!(!recents.prune(library, |key| after.contains_key(key)));
    assert_eq!(recents.keys(library).len(), 3);
    assert_eq!(recents.keys("lib_other").len(), 1);
}

#[test]
fn destination_cache_accepts_only_latest_success_for_current_library() {
    let dests = exam1_destinations();
    let mut cache = QuickJumpDestinationState::default();
    let first = cache.next_request("stamp_a");
    let second = cache.next_request("stamp_a");
    assert_eq!(second, first + 1);
    assert!(cache.for_library("stamp_a").is_none());
    // 迟到回包（旧请求号）必须丢弃，不能把刚落地后的目录覆盖回旧快照。
    assert!(!cache.accept("stamp_a", first, Ok(dests.clone())));
    assert!(cache.for_library("stamp_a").is_none());
    // 当前最新请求成功才落地；换库后旧资料库缓存不可见。
    assert!(cache.accept("stamp_a", second, Ok(dests)));
    assert!(cache.for_library("stamp_a").is_some());
    assert!(cache.for_library("stamp_b").is_none());
    assert!(!cache.accept("stamp_b", second, Ok(exam1_destinations())));
    cache.reset();
    assert!(cache.for_library("stamp_a").is_none());
}

// ---------- 考卷 3：最近去过排序与已删目标清理 ----------

#[test]
fn exam3_recents_order_and_deleted_folder_cleanup() {
    let mut dests = destinations(
        vec![
            scoped_folder(AppSpace::Gallery, folder("fld_a", "目的地 A", None)),
            scoped_folder(AppSpace::Gallery, folder("fld_b", "目的地 B", None)),
            scoped_folder(AppSpace::Gallery, folder("fld_c", "目的地 C", None)),
        ],
        Vec::new(),
    );
    let catalog = build_catalog(&dests, &[]);
    let library = "C:/libraries/alpha";
    let mut recents = QuickJumpRecents::default();
    let mut workspace =
        JumpWorkspaceState::new(AppSpace::Clips, NavSel::All, Conditions::default());

    // 连续通过 ⌘J 跳转 A → B → C（每次回车确认并记录最近去过）。
    for (id, query) in [
        ("fld_a", "目的地 A"),
        ("fld_b", "目的地 B"),
        ("fld_c", "目的地 C"),
    ] {
        let target = select_in(&catalog, query, &folder_target(id, AppSpace::Gallery));
        assert_eq!(target, folder_target(id, AppSpace::Gallery));
        let resolution = workspace.apply(&target).expect("文件夹有效");
        assert_eq!(workspace.space, AppSpace::Gallery);
        assert!(matches!(&resolution.nav, NavSel::Folder(found) if found == id));
        assert!(recents.record(library, &target.record_key()));
    }

    // 空输入打开：顶部「最近去过」严格按 C → B → A 倒序，最多 5 条。
    let reopened = QuickJumpController::new(catalog.clone(), recents.keys(library).to_vec());
    let view = reopened.view();
    let recent = view
        .sections
        .first()
        .filter(|section| section.kind == JumpSectionKind::Recent)
        .expect("空输入顶部必须有最近去过分组");
    let recent_targets: Vec<JumpTarget> =
        recent.rows.iter().map(|row| row.target.clone()).collect();
    assert_eq!(
        recent_targets,
        vec![
            folder_target("fld_c", AppSpace::Gallery),
            folder_target("fld_b", AppSpace::Gallery),
            folder_target("fld_a", AppSpace::Gallery),
        ]
    );
    assert!(recent.rows.len() <= 5);
    for (index, row) in recent.rows.iter().enumerate() {
        assert_eq!(view.rows[index].target, row.target, "最近去过必须排在最顶部");
    }
    // 下方紧跟常用核心视图。
    assert!(view
        .sections
        .iter()
        .any(|s| s.kind == JumpSectionKind::Core));
    assert!(view
        .sections
        .iter()
        .filter(|s| s.kind == JumpSectionKind::Core)
        .flat_map(|s| s.rows.iter())
        .any(|row| row.target == JumpTarget::Inbox));

    // 删除文件夹 B：重建目录后裁剪最近去过，空输入打开 B 已消失且不 panic。
    dests.folders.retain(|entry| entry.folder.id != "fld_b");
    let catalog_after = build_catalog(&dests, &[]);
    assert!(
        recents.prune(library, |key| catalog_after.contains_key(key)),
        "删除目标后最近列表应发生裁剪"
    );
    let reopened_after =
        QuickJumpController::new(catalog_after.clone(), recents.keys(library).to_vec());
    let view = reopened_after.view();
    let recent_targets: Vec<JumpTarget> = view
        .sections
        .iter()
        .filter(|s| s.kind == JumpSectionKind::Recent)
        .flat_map(|s| s.rows.iter())
        .map(|row| row.target.clone())
        .collect();
    assert_eq!(
        recent_targets,
        vec![
            folder_target("fld_c", AppSpace::Gallery),
            folder_target("fld_a", AppSpace::Gallery),
        ]
    );
    assert!(
        view.rows
            .iter()
            .all(|row| row.target != folder_target("fld_b", AppSpace::Gallery)),
        "已删文件夹不得再出现在空输入结果或最近去过"
    );
    let mut controller = QuickJumpController::new(catalog_after, recents.keys(library).to_vec());
    controller.set_query("目的地 B");
    assert!(controller
        .view()
        .rows
        .iter()
        .all(|row| row.target != folder_target("fld_b", AppSpace::Gallery)));
}

#[test]
fn recents_cap_at_five_and_are_isolated_per_library_with_persistence() {
    let library_a = "C:/libraries/alpha";
    let library_b = "C:/libraries/beta";
    let mut recents = QuickJumpRecents::default();
    for index in 0..7 {
        assert!(recents.record(library_a, &format!("folder:a{index}")));
    }
    assert_eq!(recents.keys(library_a).len(), 5);
    assert_eq!(
        recents.keys(library_a),
        &[
            "folder:a6".to_string(),
            "folder:a5".to_string(),
            "folder:a4".to_string(),
            "folder:a3".to_string(),
            "folder:a2".to_string(),
        ]
    );
    // 重复跳转去重并置顶。
    assert!(recents.record(library_a, "folder:a4"));
    assert_eq!(recents.keys(library_a)[0], "folder:a4");
    assert_eq!(
        recents
            .keys(library_a)
            .iter()
            .filter(|key| key.as_str() == "folder:a4")
            .count(),
        1
    );
    // 另一个图库有自己的维度，不串台。
    assert!(recents.keys(library_b).is_empty());
    assert!(recents.record(library_b, "tag:gallery:架构设计"));
    assert_eq!(recents.keys(library_a)[0], "folder:a4");
    assert_eq!(recents.keys(library_b), &["tag:gallery:架构设计".to_string()]);

    // 持久化往返：按图库隔离保留。
    let dir = tempfile::tempdir().expect("临时目录");
    let path = dir.path().join("quick-jump-recents.json");
    recents.save_to_path(&path).expect("写入最近去过");
    let mut loaded = QuickJumpRecents::load_from_path(&path);
    assert_eq!(loaded, recents);
    // 清理 A 不影响 B。
    assert!(loaded.prune(library_a, |_| false));
    assert!(loaded.keys(library_a).is_empty());
    assert_eq!(loaded.keys(library_b), &["tag:gallery:架构设计".to_string()]);

    // 损坏文件安静回退为空，不 panic、不影响主流程。
    std::fs::write(&path, "{ not json").expect("写损坏文件");
    assert_eq!(
        QuickJumpRecents::load_from_path(&path),
        QuickJumpRecents::default()
    );
}

// ---------- 快捷键作用域：文本输入不误抢，主窗 / 阅读器 / 只读全局响应 ----------

#[test]
fn quick_jump_shortcut_respects_text_entry_and_global_scopes() {
    let chord = Chord::parse("mod+j").expect("mod+j 合法");
    let ctrl = KeyMods {
        control: true,
        ..Default::default()
    };
    let platform = KeyMods {
        platform: true,
        ..Default::default()
    };
    let empty = BTreeMap::new();

    // 主窗口 / 阅读器 / 预览 / 只读图库可命中。
    for (scope, mods, mac) in [
        (KeyScope::Library, ctrl, false),
        (KeyScope::Reader, ctrl, false),
        (KeyScope::Preview, ctrl, false),
        (KeyScope::ReadOnlyGallery(ReadOnlySource::Quiet), ctrl, false),
        (KeyScope::Library, platform, true),
        (KeyScope::Reader, platform, true),
    ] {
        let hit = crate::app::key_scope::matched_command_in(scope, "j", mods, mac, &empty)
            .map(|spec| spec.id);
        assert_eq!(hit, Some("quick_jump.open"), "scope={scope:?}");
    }

    // 任意文本输入 / 阻塞模态 / 顶层浮层内不误抢焦点。
    for scope in [
        KeyScope::TextEntry(TextEntryOwner::TopSearch),
        KeyScope::TextEntry(TextEntryOwner::SearchPanel),
        KeyScope::TextEntry(TextEntryOwner::ReaderNoteEdit),
        KeyScope::TextEntry(TextEntryOwner::InspectorTags),
        KeyScope::TextEntry(TextEntryOwner::SidebarInlineEdit),
        KeyScope::Blocked(crate::app::key_scope::BlockKind::Dialog),
        KeyScope::Overlay(crate::app::key_scope::OverlayKind::Menu),
    ] {
        let hit = crate::app::key_scope::matched_command_in(scope, "j", ctrl, false, &empty);
        assert!(hit.is_none(), "作用域 {scope:?} 不得命中 ⌘J");
        assert_eq!(
            quick_jump_shortcut_action(&chord, "j", ctrl, false, false, false, scope),
            crate::app::quick_jump::QuickJumpShortcut::Ignore,
            "作用域 {scope:?} 不得打开跳转浮层"
        );
    }
    assert_eq!(
        quick_jump_shortcut_action(&chord, "j", ctrl, false, false, false, KeyScope::Library),
        crate::app::quick_jump::QuickJumpShortcut::Open
    );
    assert_eq!(
        quick_jump_shortcut_action(&chord, "j", platform, true, false, false, KeyScope::Reader),
        crate::app::quick_jump::QuickJumpShortcut::Open
    );
    assert_eq!(
        quick_jump_shortcut_action(&chord, "j", ctrl, false, true, false, KeyScope::Library),
        crate::app::quick_jump::QuickJumpShortcut::Close
    );
    // IME 组字期间不抢开。
    assert_eq!(
        quick_jump_shortcut_action(&chord, "j", ctrl, false, false, true, KeyScope::Library),
        crate::app::quick_jump::QuickJumpShortcut::Ignore
    );
    // 非 ⌘J 按键不命中。
    assert_eq!(
        quick_jump_shortcut_action(&chord, "k", ctrl, false, false, false, KeyScope::Library),
        crate::app::quick_jump::QuickJumpShortcut::Ignore
    );
}

// ---------- 多音字、大小写、英文混合与性能 ----------

#[test]
fn pinyin_handles_polyphones_umlaut_and_mixed_english() {
    let dests = destinations(
        vec![
            scoped_folder(AppSpace::Gallery, folder("fld_cqyh", "重庆银行", None)),
            scoped_folder(AppSpace::Gallery, folder("fld_lv", "绿野仙踪", None)),
            scoped_folder(AppSpace::Gallery, folder("fld_mix", "Design 灵感", None)),
        ],
        Vec::new(),
    );
    let catalog = build_catalog(&dests, &[]);
    let chongqing = folder_target("fld_cqyh", AppSpace::Gallery);
    let lv = folder_target("fld_lv", AppSpace::Gallery);
    let mix = folder_target("fld_mix", AppSpace::Gallery);

    for query in ["cqyh", "zqyh", "chongqing", "chongqingyinhang", "重庆银行"] {
        let hit = target_view(&catalog, query, Vec::new());
        assert_eq!(
            hit.view().rows.first().map(|r| &r.target),
            Some(&chongqing),
            "多音字查询 {query}"
        );
    }
    for query in ["lv", "lvye", "LY", "lvyexianzong", "绿野仙踪"] {
        let hit = target_view(&catalog, query, Vec::new());
        assert_eq!(
            hit.view().rows.first().map(|r| &r.target),
            Some(&lv),
            "ü→v 查询 {query}"
        );
    }
    for query in ["design", "Design 灵感", "des", "灵感"] {
        let hit = target_view(&catalog, query, Vec::new());
        assert_eq!(
            hit.view().rows.first().map(|r| &r.target),
            Some(&mix),
            "英文混合查询 {query}"
        );
    }
}

#[test]
fn catalog_build_and_each_filter_stay_under_16ms_at_scale() {
    let common = [
        "项目", "论文", "资料", "灵感", "设计", "架构", "素材", "参考", "归档", "研究", "笔记",
        "图片", "视频", "教程", "会议", "计划", "总结", "实验", "数据", "报告", "测试", "发布",
        "日常", "随笔", "旅行", "摄影", "音乐", "电影", "阅读", "收藏", "草图", "配色", "排版",
        "品牌", "产品", "运营", "财务", "招聘", "合同", "客户", "团队", "年度", "季度", "月度",
        "周报", "复盘", "灵感库", "素材库", "模板库", "临时",
    ];
    let mut folders = Vec::with_capacity(500);
    for index in 0..500 {
        let root = &common[index % common.len()];
        let leaf = &common[(index * 7 + 3) % common.len()];
        if index % 3 == 0 {
            let parent = format!("fld_{index}_p");
            folders.push(folder(&parent, &format!("{root}{index}"), None));
            folders.push(folder(
                &format!("fld_{index}_c"),
                &format!("{leaf}{index}"),
                Some(&parent),
            ));
        } else {
            folders.push(folder(
                &format!("fld_{index}"),
                &format!("{root}{leaf}{index}"),
                None,
            ));
        }
    }
    folders.truncate(500);
    let dests = destinations(
        folders
            .into_iter()
            .map(|folder| scoped_folder(AppSpace::Gallery, folder))
            .collect(),
        (0..500)
            .map(|index| {
                scoped_tag(
                    AppSpace::Gallery,
                    &format!("{}{index}", common[(index * 5) % common.len()]),
                )
            })
            .collect(),
    );
    let repos = vec![JumpRepo {
        id: "repo_obsidian".to_string(),
        label: "Obsidian 仓库".to_string(),
        aliases: vec!["Obsidian".to_string()],
    }];

    let started = Instant::now();
    let catalog = build_catalog(&dests, &repos);
    let build_elapsed = started.elapsed();
    assert!(
        build_elapsed <= Duration::from_millis(16),
        "500 文件夹 + 500 标签打开构建耗时 {:?} 超过 16ms",
        build_elapsed
    );

    let mut controller = QuickJumpController::new(catalog, Vec::new());
    for query in ["lw", "ob", "sx", "xiangmu", "sheji", "设计", "baogao", "lunwen", "测试"] {
        let started = Instant::now();
        controller.set_query(query);
        let elapsed = started.elapsed();
        assert!(
            elapsed <= Duration::from_millis(16),
            "查询 {query} 过滤耗时 {:?} 超过 16ms",
            elapsed
        );
        assert!(!controller.view().rows.is_empty(), "查询 {query} 应有结果");
    }
}
