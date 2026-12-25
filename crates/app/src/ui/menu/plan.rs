//! Context menu entries and selection behavior.

use super::*;

// ---------- 右键菜单模型（纯逻辑，可单测） ----------

/// 右键选中集合的统计。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SelectionSummary {
    pub total: usize,
    pub images: usize,
    pub articles: usize,
    /// 视频条目：走专用「下载/播放」菜单，不带图片导出项。
    pub videos: usize,
}

/// 右键菜单的语义条目；渲染层负责换成图标、快捷键与点击行为。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MenuEntry {
    Open(ItemKind),
    /// 在详情灯箱中打开当前图片（V9 图片右键「打开详情」）。
    OpenDetail,
    /// 在独立单图对照窗中打开（仅单张图片）。
    CompareWindow,
    /// 在独立阅读窗中打开（仅单篇剪藏：文章 / 视频）。
    PopoutReader,
    /// 打开标签编辑浮卡（单/多选共用）。
    EditTags,
    /// 展开「更多」二级菜单（保留主层未列出的全部旧操作）。
    More,
    /// 原位重命名当前图片标题（复用信息栏标题编辑）。
    RenameItem,
    /// 归档 / 取消归档当前选中项（复用 E 快捷键语义）。
    Archive(String),
    OpenUrl,
    QuietExport(String),
    ObsidianExport(String),
    MediaExport(String),
    /// 一键复制 AI 引用（图片 / 剪藏 / 文件夹 / 标签 / 外部只读图库）。
    CopyAi,
    /// 复制真实文件路径（单图 / 多选）。
    CopyFilePath,
    Copy(String),
    CopyUrl,
    Reveal,
    OpenExternal,
    FolderPicker(String),
    Restore,
    RestoreAll,
    Trash(String),
    Purge,
    NewSubfolder,
    RenameFolder,
    FolderColor,
    /// 打开文件夹 / 标签图标浮层（右键菜单：色板之后、重命名之前）。
    ChangeIcon,
    MoveToRoot,
    DeleteFolder,
    DeleteTag,
    EmptyTrash,
    /// 下载/重新下载视频本体。
    DownloadVideo,
    /// 用系统播放器打开已下载的视频。
    OpenSystemPlayer,
    /// 删除已下载的本地视频文件但保留封面与正文（释放磁盘空间）。
    TrimVideoFile,
}

/// 打开类菜单项文案：文章打开阅读、图片预览、视频进播放面板。
pub(crate) fn open_label(kind: ItemKind) -> &'static str {
    match kind {
        ItemKind::Article => crate::i18n::t("打开阅读"),
        ItemKind::Image => crate::i18n::t("快速查看"),
        ItemKind::Video => crate::i18n::t("打开视频"),
    }
}

fn quiet_export_label(total: usize) -> String {
    if total > 1 {
        crate::i18n::tf("导出 {total} 项到 Quiet…", &[("total", format!("{}", total))])
    } else {
        crate::i18n::t("导出到 Quiet…").into()
    }
}

fn obsidian_export_label(total: usize) -> String {
    if total > 1 {
        crate::i18n::tf("导出 {total} 项到 Obsidian…", &[("total", format!("{}", total))])
    } else {
        crate::i18n::t("导出到 Obsidian…").into()
    }
}

fn copy_label(sel: &SelectionSummary) -> String {
    if sel.total > 1 {
        crate::i18n::tf("复制 {} 个文件路径", &[("0", format!("{}", sel.total))])
    } else if sel.articles == 1 {
        crate::i18n::t("复制正文").into()
    } else {
        crate::i18n::t("复制图片").into()
    }
}

/// 导出媒体文案：基于整个选中集合判断，报出准确图片张数。
///
/// - 有图片：`导出原图…` / `导出 N 张原图…`
/// - 集合里没有图片（纯文章）时不显示。
pub(crate) fn media_export_label(sel: &SelectionSummary) -> Option<String> {
    match sel.images {
        0 => None,
        images => Some(if sel.total == 1 {
            crate::i18n::t("导出原图…").into()
        } else {
            crate::i18n::tf("导出 {images} 张原图…", &[("images", format!("{}", images))])
        }),
    }
}

fn folder_picker_label(total: usize) -> String {
    if total > 1 {
        crate::i18n::t("移至文件夹…").into()
    } else {
        crate::i18n::t("移到文件夹…").into()
    }
}

fn trash_label(total: usize) -> String {
    if total > 1 {
        crate::i18n::tf("移入回收站 ({total})", &[("total", format!("{}", total))])
    } else {
        crate::i18n::t("移入回收站").into()
    }
}

/// 条目右键菜单分栏顺序：
/// - 单张图片对齐 V9 交互样例：① 快速查看/打开详情/独立对照窗 →
///   ② 导出…/编辑标签/重命名/移到文件夹…/归档 → ③ 既有辅助操作（原网页/复制/定位/笔记库导出）→
///   ④ 移入回收站（永远最底部）。
/// - 其余条目沿用 ① 打开 → ② 跳回原网页 → ③ 导出/分享 ｜ ④ 复制 → ⑤ 系统定位 ｜
///   ⑥ 整理 ｜ ⑦ 危险操作。
///
/// 空组保留为空 Vec，由 `panel_slots` 在渲染时跳过，绝不画线。
pub(crate) fn item_menu_plan(
    sel: &SelectionSummary,
    primary: Option<ItemKind>,
    primary_url: Option<&str>,
    primary_video_ready: bool,
    in_trash: bool,
    has_folders: bool,
    archived: bool,
) -> Vec<Vec<MenuEntry>> {
    let single = sel.total == 1;

    // 回收站条目：只给 恢复 / 彻底删除（文案无省略号，危险色只在彻底删除）。
    if in_trash && sel.total > 0 {
        return vec![vec![MenuEntry::Restore], vec![MenuEntry::Purge]];
    }

    // 多选图片：全部复制动作一级直出 ─ 导出… ─ 编辑标签 / 移至文件夹… ─ 移入回收站。
    if !single && sel.images == sel.total && primary == Some(ItemKind::Image) && !in_trash {
        return vec![
            vec![
                MenuEntry::CopyAi,
                MenuEntry::Copy(crate::i18n::tf("复制 {} 张", &[("0", format!("{}", sel.total))])),
                MenuEntry::CopyFilePath,
                MenuEntry::MediaExport(crate::i18n::t("导出…").into()),
            ],
            vec![
                MenuEntry::EditTags,
                MenuEntry::FolderPicker(crate::i18n::t("移至文件夹…").into()),
            ],
            vec![MenuEntry::Trash(crate::i18n::t("移入回收站").into())],
        ];
    }

    // 单张图片（非回收站）：① 快速查看 / 打开详情 / 独立对照窗
    // ② 复制给 Agent / 复制图片 / 复制文件路径（一级直出）
    // ③ 导出… / 编辑标签 / 重命名 / 移到文件夹… / 归档 / 更多… ④ 移入回收站。
    if single && primary == Some(ItemKind::Image) && !in_trash {
        let open = vec![
            MenuEntry::Open(ItemKind::Image),
            MenuEntry::OpenDetail,
            MenuEntry::CompareWindow,
        ];
        let copy = vec![
            MenuEntry::CopyAi,
            MenuEntry::Copy(copy_label(sel)),
            MenuEntry::CopyFilePath,
        ];
        let organize = vec![
            MenuEntry::MediaExport(crate::i18n::t("导出…").into()),
            MenuEntry::EditTags,
            MenuEntry::RenameItem,
            MenuEntry::FolderPicker(folder_picker_label(sel.total)),
            MenuEntry::Archive(
                if archived {
                    crate::i18n::t("取消归档")
                } else {
                    crate::i18n::t("归档")
                }
                .into(),
            ),
            MenuEntry::More,
        ];
        let danger = vec![MenuEntry::Trash(trash_label(sel.total))];
        return vec![open, copy, organize, danger];
    }

    // 视频条目专用菜单：下载 / 系统播放器 / 原网页 / 复制链接，绝不出现图片类导出。
    if single && primary == Some(ItemKind::Video) {
        let mut open = vec![MenuEntry::Open(ItemKind::Video), MenuEntry::DownloadVideo];
        if !in_trash {
            open.push(MenuEntry::PopoutReader);
        }
        if primary_video_ready {
            open.push(MenuEntry::OpenSystemPlayer);
        }
        if primary_url.is_some() {
            open.push(MenuEntry::OpenUrl);
        }
        let mut copy = vec![MenuEntry::CopyAi];
        if primary_url.is_some() {
            copy.push(MenuEntry::CopyUrl);
        }
        let mut organize = Vec::new();
        if in_trash {
            organize.push(MenuEntry::Restore);
        } else if has_folders {
            organize.push(MenuEntry::FolderPicker(folder_picker_label(sel.total)));
        }
        let danger = if in_trash {
            vec![MenuEntry::Purge]
        } else {
            vec![MenuEntry::Trash(trash_label(sel.total))]
        };
        return vec![open, copy, organize, danger];
    }

    // ① 打开 → ② 跳回原网页 → ③ 导出 / 分享
    let mut open = Vec::new();
    if single {
        if let Some(kind) = primary {
            open.push(MenuEntry::Open(kind));
            if kind == ItemKind::Image {
                open.push(MenuEntry::CompareWindow);
            }
        }
        if !in_trash && primary == Some(ItemKind::Article) {
            open.push(MenuEntry::PopoutReader);
        }
        if primary_url.is_some() {
            open.push(MenuEntry::OpenUrl);
        }
    }
    if !in_trash {
        open.push(MenuEntry::QuietExport(quiet_export_label(sel.total)));
        open.push(MenuEntry::ObsidianExport(obsidian_export_label(sel.total)));
    }
    if let Some(label) = media_export_label(sel) {
        open.push(MenuEntry::MediaExport(label));
    }

    // ④ 复制（CopyAi / 复制 / 路径）→ ⑤ 系统定位
    let mut copy = vec![MenuEntry::CopyAi, MenuEntry::Copy(copy_label(sel))];
    if single && primary_url.is_some() {
        copy.push(MenuEntry::CopyUrl);
    }
    if single {
        copy.push(MenuEntry::Reveal);
        copy.push(MenuEntry::OpenExternal);
    }

    // ⑥ 整理
    let mut organize = Vec::new();
    if in_trash {
        organize.push(MenuEntry::Restore);
    } else if has_folders {
        organize.push(MenuEntry::FolderPicker(folder_picker_label(sel.total)));
    }

    // ⑦ 危险操作
    let danger = if in_trash {
        vec![MenuEntry::Purge]
    } else {
        vec![MenuEntry::Trash(trash_label(sel.total))]
    };

    vec![open, copy, organize, danger]
}

/// 单张图片右键「更多」二级菜单：导出到笔记库 / 原网页 / 复制 / 定位 / 外部打开。
pub(crate) fn item_more_menu_plan(
    sel: &SelectionSummary,
    primary_url: Option<&str>,
) -> Vec<Vec<MenuEntry>> {
    let exports = vec![
        MenuEntry::QuietExport(quiet_export_label(sel.total)),
        MenuEntry::ObsidianExport(obsidian_export_label(sel.total)),
    ];
    let mut links = Vec::new();
    if primary_url.is_some() {
        links.push(MenuEntry::OpenUrl);
    }
    links.push(MenuEntry::Copy(copy_label(sel)));
    if primary_url.is_some() {
        links.push(MenuEntry::CopyUrl);
    }
    links.push(MenuEntry::Reveal);
    links.push(MenuEntry::OpenExternal);
    vec![exports, links]
}

/// 文件夹右键菜单（V9 文件夹稿）：顶部色板 → 更改图标 / 重命名 / 新建文件夹（子文件夹可移至根目录）
/// → 删除文件夹（单独一组并用 danger 色）。
pub(crate) fn folder_menu_plan(is_child: bool) -> Vec<Vec<MenuEntry>> {
    let mut actions = vec![MenuEntry::ChangeIcon, MenuEntry::RenameFolder, MenuEntry::NewSubfolder];
    if is_child {
        actions.push(MenuEntry::MoveToRoot);
    }
    vec![
        vec![MenuEntry::CopyAi],
        vec![MenuEntry::FolderColor],
        actions,
        vec![MenuEntry::DeleteFolder],
    ]
}

/// 子文件夹「更多」子菜单：保留原「移至根目录」低频能力，不挤占主菜单。
pub(crate) fn folder_more_menu_plan() -> Vec<Vec<MenuEntry>> {
    vec![vec![MenuEntry::MoveToRoot]]
}

pub(crate) fn tag_menu_plan() -> Vec<Vec<MenuEntry>> {
    vec![
        vec![MenuEntry::CopyAi],
        vec![MenuEntry::ChangeIcon],
        vec![MenuEntry::DeleteTag],
    ]
}

pub(crate) fn trash_nav_menu_plan() -> Vec<Vec<MenuEntry>> {
    vec![vec![MenuEntry::RestoreAll], vec![MenuEntry::EmptyTrash]]
}
