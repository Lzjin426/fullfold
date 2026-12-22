//! ⌘J 全局快捷跳转回归：三道黑盒考卷（拼音直达 / 纯跳转零副作用 / 最近去过）+
//! 快捷键作用域、多音字、换库隔离与 500 文件夹 + 500 标签性能红线。

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use crate::api::Folder;
use crate::app::key_scope::{KeyScope, ReadOnlySource, TextEntryOwner};
use crate::app::quick_jump::quick_jump_shortcut_action;
use crate::keymap::{self, Chord, KeyMods};
use crate::state::navigation::{Conditions, NavSel};
use crate::state::quick_jump::{
    JumpCatalog, JumpKind, JumpRepo, JumpSectionKind, JumpSources, JumpTarget,
    QuickJumpController, QuickJumpRecents, resolve_jump_view,
};
use crate::AppSpace;

fn folder(id: &str, name: &str, parent: Option<&str>) -> Folder {
    Folder {
        id: id.to_string(),
        name: name.to_string(),
        parent: parent.map(str::to_string),
        color: None,
        item_count: 0,
    }
}

fn exam1_sources() -> (Vec<Folder>, Vec<String>, Vec<JumpRepo>) {
    let folders = vec![
        folder("fld_paper", "论文", None),
        folder("fld_paper_child", "科研绘图参照", Some("fld_paper")),
        folder("fld_misc", "素材", None),
    ];
    let tags = vec!["架构设计".to_string(), "灵感".to_string()];
    let repos = vec![JumpRepo {
        id: "repo_obsidian".to_string(),
        label: "Obsidian 仓库".to_string(),
        aliases: vec!["Obsidian".to_string()],
    }];
    (folders, tags, repos)
}

fn build_catalog(
    folders: &[Folder],
    tags: &[String],
    repos: &[JumpRepo],
) -> JumpCatalog {
    JumpCatalog::build(&JumpSources {
        folders,
        tags,
        repos,
    })
}

fn target_view(catalog: &JumpCatalog, query: &str, recent_keys: Vec<String>) -> QuickJumpController {
    let mut controller = QuickJumpController::new(catalog.clone(), recent_keys);
    controller.set_query(query);
    controller
}

// ---------- 考卷 1：中文拼音全拼与首字母精准匹配 ----------

#[test]
fn exam1_pinyin_full_and_initials_reach_expected_targets() {
    let (folders, tags, repos) = exam1_sources();
    let catalog = build_catalog(&folders, &tags, &repos);
    let paper = JumpTarget::Folder("fld_paper".to_string());
    let child = JumpTarget::Folder("fld_paper_child".to_string());
    let tag = JumpTarget::Tag("架构设计".to_string());
    let repo = JumpTarget::Repo("repo_obsidian".to_string());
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
    assert_eq!(literal_multi.view().rows.first().map(|r| &r.target), Some(&child));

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
            Some(&repo),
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
        sx.view().rows.iter().map(|r| (&r.label, &r.target)).collect::<Vec<_>>()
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
    assert!(view.sections.iter().all(|s| s.kind != JumpSectionKind::Recent));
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
    assert_eq!(repos_rows, vec![repo.clone()]);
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
    let mut folders = vec![
        folder("fld_old", "旧名字", None),
        folder("fld_child", "子目录", Some("fld_old")),
    ];
    let mut tags = vec!["旧标签".to_string()];
    let mut repos = vec![JumpRepo {
        id: "repo_qi".to_string(),
        label: "Quiet 仓库".to_string(),
        aliases: vec!["Quiet".to_string()],
    }];
    let paper_id = "fld_old".to_string();
    let mut recents = QuickJumpRecents::default();
    recents.record("lib", &JumpTarget::Repo("repo_qi".to_string()).record_key());
    recents.record("lib", &JumpTarget::Folder(paper_id.clone()).record_key());

    // 重命名文件夹/标签：按 id 记录的最近去过仍命中，并显示新名称。
    folders[0].name = "新名称".to_string();
    tags[0] = "新标签".to_string();
    let renamed = build_catalog(&folders, &tags, &repos);
    let recent_recent = QuickJumpController::new(renamed.clone(), recents.keys("lib").to_vec());
    let recent_rows = &recent_recent.view().sections[0].rows;
    assert_eq!(
        recent_rows[0].target,
        JumpTarget::Folder(paper_id.clone()),
        "文件夹 id 稳定，重命名后最近去过仍有效"
    );
    assert_eq!(recent_rows[0].label, "新名称");
    let hit = target_view(&renamed, "xmc", Vec::new());
    assert_eq!(
        hit.view().rows.first().map(|r| &r.target),
        Some(&JumpTarget::Folder(paper_id.clone()))
    );
    let old = target_view(&renamed, "旧名字", Vec::new());
    assert!(old.view().rows.iter().all(|r| r.target != JumpTarget::Folder(paper_id.clone())));
    let tag_hit = target_view(&renamed, "xbq", Vec::new());
    assert_eq!(
        tag_hit.view().rows.first().map(|r| &r.target),
        Some(&JumpTarget::Tag("新标签".to_string()))
    );

    // 卸载外部仓库：目录同步移除，最近去过自动裁剪且不 panic。
    repos.clear();
    let unmounted = build_catalog(&folders, &tags, &repos);
    assert!(recents.prune("lib", |key| unmounted.contains_key(key)));
    let visible = QuickJumpController::new(unmounted, recents.keys("lib").to_vec());
    assert!(visible
        .view()
        .rows
        .iter()
        .all(|row| row.target != JumpTarget::Repo("repo_qi".to_string())));
    assert_eq!(
        visible.view().sections[0].rows[0].target,
        JumpTarget::Folder(paper_id)
    );
}

// ---------- 考卷 2：纯跳转零副作用 + 跨模式直达 ----------

#[derive(Clone, Debug, PartialEq, Eq)]
struct SelectedSnapshot {
    id: String,
    folder_id: Option<String>,
    tags: Vec<String>,
}

struct JumpWorkspace {
    space: AppSpace,
    nav: NavSel,
    conds: Conditions,
    folders: Vec<Folder>,
    tags: Vec<String>,
    repos: Vec<JumpRepo>,
    selection: Vec<SelectedSnapshot>,
}

impl JumpWorkspace {
    fn open_controller(&self, recent_keys: Vec<String>) -> QuickJumpController {
        QuickJumpController::new(
            build_catalog(&self.folders, &self.tags, &self.repos),
            recent_keys,
        )
    }

    /// 与 AppView 相同的落地顺序：先按纯函数求最终视图，再写空间 / 导航 / 条件；
    /// 选区条目属于后台数据，任何跳转路径都不触碰。
    fn apply(&mut self, target: &JumpTarget) -> bool {
        let Some(resolution) = resolve_jump_view(target, self.space, &self.conds, &self.folders)
        else {
            return false;
        };
        self.space = resolution.space;
        self.nav = resolution.nav;
        self.conds = resolution.conds;
        true
    }
}

#[test]
fn exam2_cmd_j_cross_space_jump_is_pure_and_reaches_image_folder() {
    let (folders, tags, repos) = exam1_sources();
    let selection = vec![
        SelectedSnapshot {
            id: "cap_1".to_string(),
            folder_id: Some("fld_paper".to_string()),
            tags: vec!["架构设计".to_string()],
        },
        SelectedSnapshot {
            id: "cap_2".to_string(),
            folder_id: None,
            tags: vec!["灵感".to_string()],
        },
    ];
    let mut workspace = JumpWorkspace {
        space: AppSpace::Clips,
        nav: NavSel::Inbox,
        conds: Conditions::default(),
        folders,
        tags,
        repos,
        selection: selection.clone(),
    };
    let before = workspace.selection.clone();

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

    // 剪藏模式：⌘J 输入 lw，方向键移到「论文 / 科研绘图参照」，回车确认。
    let mut controller = workspace.open_controller(Vec::new());
    controller.set_query("lw");
    assert_eq!(
        controller.selected_target(),
        Some(&JumpTarget::Folder("fld_paper".to_string()))
    );
    controller.move_selection(1);
    let target = controller.confirm().expect("回车确认必须拿到选中目的地");
    assert_eq!(target, JumpTarget::Folder("fld_paper_child".to_string()));

    assert!(workspace.apply(&target), "有效文件夹跳转必须落地");
    assert!(workspace.space == AppSpace::Gallery, "跨模式跳转必须切到图像空间");
    assert!(
        matches!(&workspace.nav, NavSel::Folder(id) if id == "fld_paper_child"),
        "必须激活目标文件夹视图"
    );
    assert!(workspace.conds.is_empty(), "跨空间跳转后筛选条件保持干净");
    assert_eq!(
        workspace.selection, before,
        "⌘J 只跳转，选中条目的所属文件夹与标签绝不能被修改"
    );
    assert_eq!(workspace.selection[0].folder_id.as_deref(), Some("fld_paper"));
    assert_eq!(workspace.selection[0].tags, vec!["架构设计".to_string()]);
    assert_eq!(workspace.selection[1].folder_id, None);
    assert_eq!(workspace.selection[1].tags, vec!["灵感".to_string()]);

    // 已在图像空间时跳标签 / 外部仓库 / 核心视图也只改视图，不碰后台选区。
    for query in ["jgsj", "ob", "sx"] {
        let hit = workspace
            .open_controller(Vec::new())
            .view()
            .rows
            .first()
            .cloned()
            .expect("空输入至少应有核心视图")
            .target;
        let _ = hit;
        let mut controller = workspace.open_controller(Vec::new());
        controller.set_query(query);
        let target = controller.confirm().expect("查询应命中目的地");
        assert!(workspace.apply(&target), "查询 {query} 应可落地");
        assert_eq!(workspace.selection, before, "跳转 {query} 不得改选中条目");
    }
}

// ---------- 考卷 3：最近去过排序与已删目标清理 ----------

#[test]
fn exam3_recents_order_and_deleted_folder_cleanup() {
    let folders = vec![
        folder("fld_a", "目的地 A", None),
        folder("fld_b", "目的地 B", None),
        folder("fld_c", "目的地 C", None),
    ];
    let tags: Vec<String> = Vec::new();
    let repos: Vec<JumpRepo> = Vec::new();
    let catalog = build_catalog(&folders, &tags, &repos);
    let library = "C:/libraries/alpha";
    let mut recents = QuickJumpRecents::default();
    let mut space = AppSpace::Clips;

    // 连续通过 ⌘J 跳转 A → B → C（每次回车确认并记录最近去过）。
    for (id, query) in [
        ("fld_a", "目的地 A"),
        ("fld_b", "目的地 B"),
        ("fld_c", "目的地 C"),
    ] {
        let mut controller = QuickJumpController::new(catalog.clone(), recents.keys(library).to_vec());
        controller.set_query(query);
        let target = controller.confirm().expect("应选中目标文件夹");
        assert_eq!(target, JumpTarget::Folder(id.to_string()));
        let resolution =
            resolve_jump_view(&target, space, &Conditions::default(), &folders).expect("文件夹有效");
        space = resolution.space;
        assert!(space == AppSpace::Gallery);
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
    let recent_targets: Vec<JumpTarget> = recent.rows.iter().map(|row| row.target.clone()).collect();
    assert_eq!(
        recent_targets,
        vec![
            JumpTarget::Folder("fld_c".to_string()),
            JumpTarget::Folder("fld_b".to_string()),
            JumpTarget::Folder("fld_a".to_string()),
        ]
    );
    assert!(recent.rows.len() <= 5);
    for (index, row) in recent.rows.iter().enumerate() {
        assert_eq!(view.rows[index].target, row.target, "最近去过必须排在最顶部");
    }
    // 下方紧跟常用核心视图与外部仓库。
    assert!(view.sections.iter().any(|s| s.kind == JumpSectionKind::Core));
    assert!(view
        .sections
        .iter()
        .filter(|s| s.kind == JumpSectionKind::Core)
        .flat_map(|s| s.rows.iter())
        .any(|row| row.target == JumpTarget::Inbox));

    // 删除文件夹 B：重建目录后裁剪最近去过，空输入打开 B 已消失且不 panic。
    let folders_after: Vec<Folder> = folders
        .into_iter()
        .filter(|folder| folder.id != "fld_b")
        .collect();
    let catalog_after = build_catalog(&folders_after, &tags, &repos);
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
            JumpTarget::Folder("fld_c".to_string()),
            JumpTarget::Folder("fld_a".to_string()),
        ]
    );
    assert!(
        view.rows
            .iter()
            .all(|row| row.target != JumpTarget::Folder("fld_b".to_string())),
        "已删文件夹不得再出现在空输入结果或最近去过"
    );
    // 再次查询 lw 等也不会因缺失目标报错。
    let mut controller = QuickJumpController::new(catalog_after, recents.keys(library).to_vec());
    controller.set_query("目的地 B");
    assert!(controller.view().rows.iter().all(|row| row.target != JumpTarget::Folder("fld_b".to_string())));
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
    assert!(recents.record(library_b, "tag:架构设计"));
    assert_eq!(recents.keys(library_a)[0], "folder:a4");
    assert_eq!(recents.keys(library_b), &["tag:架构设计".to_string()]);

    // 持久化往返：按图库隔离保留。
    let dir = tempfile::tempdir().expect("临时目录");
    let path = dir.path().join("quick-jump-recents.json");
    recents.save_to_path(&path).expect("写入最近去过");
    let mut loaded = QuickJumpRecents::load_from_path(&path);
    assert_eq!(loaded, recents);
    // 清理 A 不影响 B。
    assert!(loaded.prune(library_a, |_| false));
    assert!(loaded.keys(library_a).is_empty());
    assert_eq!(loaded.keys(library_b), &["tag:架构设计".to_string()]);

    // 损坏文件安静回退为空，不 panic、不影响主流程。
    std::fs::write(&path, "{ not json").expect("写损坏文件");
    assert_eq!(QuickJumpRecents::load_from_path(&path), QuickJumpRecents::default());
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
    let folders = vec![
        folder("fld_cqyh", "重庆银行", None),
        folder("fld_lv", "绿野仙踪", None),
        folder("fld_mix", "Design 灵感", None),
    ];
    let catalog = build_catalog(&folders, &[], &[]);
    let chongqing = JumpTarget::Folder("fld_cqyh".to_string());
    let lv = JumpTarget::Folder("fld_lv".to_string());
    let mix = JumpTarget::Folder("fld_mix".to_string());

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
            folders.push(folder(&format!("fld_{index}"), &format!("{root}{leaf}{index}"), None));
        }
    }
    folders.truncate(500);
    let tags: Vec<String> = (0..500)
        .map(|index| format!("{}{index}", common[(index * 5) % common.len()]))
        .collect();
    let repos = vec![JumpRepo {
        id: "repo_obsidian".to_string(),
        label: "Obsidian 仓库".to_string(),
        aliases: vec!["Obsidian".to_string()],
    }];

    let started = Instant::now();
    let catalog = build_catalog(&folders, &tags, &repos);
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
